import 'monitor.dart';
import 'monitor_probes.dart';
import 'ssh.dart';

// Pin Docker operations to the host's default local socket, regardless of
// the selected Docker context. Keep all probes non-interactive.
const _docker =
    'env -u DOCKER_CONTEXT -u DOCKER_TLS_VERIFY -u DOCKER_TLS '
    '-u DOCKER_CERT_PATH DOCKER_HOST=unix:///var/run/docker.sock LC_ALL=C docker';
const _journal =
    'env SYSTEMD_COLORS=0 LC_ALL=C journalctl --no-pager '
    '--quiet --utc --output=short-iso --lines=150';
const _rc = r'''
export LC_ALL=C PATH=/sbin:/bin:/usr/sbin:/usr/bin
paths=$(/usr/sbin/service -e) || exit 1
printf "%s\n" "$paths" | grep -E '^(/usr/local)?/etc/rc[.]d/[A-Za-z0-9_][A-Za-z0-9_.-]*$' |
head -n 512 | while IFS= read -r path; do
    if reply=$(/usr/bin/timeout -k 1 1 /usr/sbin/service "${path##*/}" status </dev/null 2>/dev/null); then
        state=running
    else
        case "$reply" in *"not running"*) state=stopped;; *) state=unknown;; esac
    fi
    printf "%s\t%s\n" "$path" "$state"
done
''';

String monitorCommand(MonitorTarget target, MonitorAction action) {
  final id = MonitorTarget(target.kind, target.id).id;
  final verb = action.name;
  return switch (target.kind) {
    TargetKind.service =>
      "exec env LC_ALL=C systemctl $verb --no-ask-password --no-pager -- '$id'",
    TargetKind.rc =>
      "exec /usr/bin/env PATH=/sbin:/bin:/usr/sbin:/usr/bin LC_ALL=C /usr/sbin/service '$id' $verb",
    TargetKind.container => "exec $_docker $verb '$id'",
  };
}

class MonitorQueries {
  final SshSession session;
  const MonitorQueries(this.session);

  Future<String> _read(
    String command, {
    String? input,
    int limit = 131072,
  }) async {
    final result = await session.execute(command, input: input, limit: limit);
    if (result.truncated) throw MonitorError.tooLarge;
    if (result.exitCode != 0) throw MonitorError.unavailable;
    return result.stdout;
  }

  Future<MonitorPlatform> platform() async =>
      MonitorPlatform.parse(await _read('uname -s', limit: 1024));

  Future<MonitorSample> overview(MonitorPlatform os) async =>
      MonitorSample.parse(
        await _read(
          'exec /bin/sh -s',
          limit: 4096,
          input: os == MonitorPlatform.linux ? linuxMetrics : bsdMetrics,
        ),
      );

  Future<List<MonitorRow>> processes(MonitorPlatform os) async =>
      parseProcesses(
        await _read(
          'exec /bin/sh -s',
          limit: 32768,
          input: os == MonitorPlatform.linux ? linuxProcesses : bsdProcesses,
        ),
      );

  Future<List<MonitorRow>> services(MonitorPlatform os) async => parseServices(
    os == MonitorPlatform.linux
        ? await _read(
            'exec env LC_ALL=C SYSTEMD_COLORS=0 systemctl list-units --plain --type=service --all --no-pager --no-legend --full',
          )
        : await _read('exec /bin/sh -s', input: _rc),
    os,
  );

  Future<List<MonitorRow>> docker() async => parseContainers(
    await _read(
      "exec $_docker ps -a --last 256 --no-trunc --format "
      r"'{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}'",
    ),
  );

  // Never send a query to a different cluster if kubeconfig's current-context
  // changes between viewing the cluster name and requesting pods.
  static String _context(String value) {
    if (value.length > 255 ||
        !RegExp(r'^[A-Za-z0-9_][A-Za-z0-9_:./@-]*$').hasMatch(value)) {
      throw MonitorError.malformed;
    }
    return value;
  }

  Future<String> cluster() async => _context(
    (await _read('exec kubectl config current-context', limit: 1024)).trim(),
  );

  Future<List<MonitorRow>> pods(String cluster) async => parsePods(
    await _read(
      "exec kubectl --context='${_context(cluster)}' "
      "--request-timeout=10s get pods --all-namespaces "
      r"""-o jsonpath='{range .items[*]}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{.status.phase}{"\t"}{.spec.nodeName}{"\t"}{.spec.containers[*].name}{"\t"}{.status.containerStatuses[*].ready}{"\n"}{end}'""",
    ),
  );

  Future<List<String>> podLogs(
    String cluster,
    Pod pod,
    String container,
  ) async {
    final safe = Pod(pod.namespace, pod.name, [container]);
    if (!pod.containers.contains(container)) throw MonitorError.malformed;
    return monitorLines(
      await _read(
        "exec kubectl --context='${_context(cluster)}' "
        "--request-timeout=10s logs -n '${safe.namespace}' '${safe.name}' "
        "-c '${safe.containers.single}' --tail=150 --limit-bytes=98304 --timestamps",
      ),
    );
  }

  Future<List<String>> systemLogs(
    MonitorPlatform os, {
    bool auth = false,
  }) async {
    if (os == MonitorPlatform.freeBSD) {
      return monitorLines(
        await _read(
          auth
              ? 'exec /usr/bin/tail -n 150 /var/log/auth.log'
              : 'exec /usr/bin/tail -n 150 /var/log/messages',
        ),
      );
    }
    return monitorLines(
      await _read('exec $_journal${auth ? " --priority=err" : ""}'),
    );
  }

  Future<List<String>> targetLogs(MonitorTarget target) async {
    final id = MonitorTarget(target.kind, target.id).id;
    final lines = switch (target.kind) {
      TargetKind.service => await _read("exec $_journal --unit='$id'"),
      // Combine both streams before SSH buffers them separately, otherwise
      // older stderr entries appear newer than every stdout entry.
      TargetKind.container => await _read(
        'exec /bin/sh -s',
        input: "exec $_docker logs --tail 150 --timestamps '$id' 2>&1\n",
      ),
      TargetKind.rc => throw MonitorError.unavailable,
    };
    return monitorLines(lines);
  }

  Future<void> change(MonitorTarget target, MonitorAction action) async {
    final command = monitorCommand(target, action);
    CommandResult result;
    try {
      result = await session.execute(
        command,
        limit: 8192,
        timeout: const Duration(seconds: 30),
      );
    } catch (_) {
      // A timeout or disconnect does not imply the server rolled back.
      throw MonitorError.unknown;
    }
    if (result.exitCode == null) throw MonitorError.unknown;
    if (result.exitCode != 0) throw MonitorError.failed;
  }
}
