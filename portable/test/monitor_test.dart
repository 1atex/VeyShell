import 'dart:io';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/monitor.dart';
import 'package:veyshell/monitor_probes.dart';
import 'package:veyshell/monitor_queries.dart';
import 'package:veyshell/ssh.dart';

const first =
    'V1 42.12 4 0.19 0.35 0.03 200 300 8192 4096 0 0 0 0 1024 256 5120 2048';
const second =
    'V1 44.12 4 0.21 0.37 0.05 210 340 8192 2048 0 0 1024 256 3072 512 5120 3072';

class FakeMonitor extends SshSession {
  final String os;
  FakeMonitor([this.os = 'Linux']);
  final inputs = <String?>[];
  final commands = <String>[];
  bool closed = false, clip = false, unknown = false;
  String? reply;
  @override
  bool get connected => !closed;
  @override
  void close() {
    closed = true;
    super.close();
  }

  @override
  Future<CommandResult> execute(
    String command, {
    Duration timeout = const Duration(seconds: 15),
    int limit = 131072,
    String? input,
  }) async {
    commands.add(command);
    inputs.add(input);
    final data =
        reply ??
        switch (command) {
          'uname -s' => os,
          _ when input == linuxMetrics || input == bsdMetrics =>
            inputs.where((i) => i == input).length == 1 ? first : second,
          _ when input == linuxProcesses || input == bsdProcesses =>
            '2\tR\t2.3\t8192\tcron\n3\tS\t0.1\t16384\tsshd\tdemo\t1.2\n',
          _ when command.contains('list-units') =>
            'sshd.service loaded active running OpenSSH\n',
          _ when input?.contains('/usr/sbin/service -e') == true =>
            '/etc/rc.d/sshd\trunning\n',
          _ when command.contains('docker ps') =>
            '${"f" * 64}\tweb\tnginx\trunning\tUp 1h\n',
          _ when command.contains('current-context') => 'team/staging',
          _ when command.contains('get pods') =>
            'apps\tapi-1\tRunning\tnode-1\tmain proxy\ttrue false\n',
          _ => 'Server log\n',
        };
    return CommandResult(
      stdout: data,
      stderr: '',
      exitCode: unknown ? null : 0,
      truncated: clip,
    );
  }
}

void main() {
  test('portable probes match desktop within a full source checkout', () {
    final path = Directory('../crates/ssh/src/monitor');
    if (!path.existsSync()) return;
    for (final e in {
      'metrics': linuxMetrics,
      'freebsd_metrics': bsdMetrics,
      'processes': linuxProcesses,
      'freebsd_processes': bsdProcesses,
    }.entries) {
      expect(
        e.value.trim(),
        File(
          '${path.path}/${e.key}.sh',
        ).readAsStringSync().replaceAll('\r\n', '\n').trim(),
      );
    }
  });

  test('real read-only Linux resource and process probes', () async {
    for (final input in [linuxMetrics, linuxProcesses]) {
      final result = await Process.run('/bin/sh', ['-c', input]);
      expect(result.exitCode, 0);
      if (input == linuxMetrics) {
        expect(
          MonitorSample.parse(result.stdout as String).memory,
          greaterThan(0),
        );
      } else {
        expect(parseProcesses(result.stdout as String), isNotEmpty);
      }
    }
  }, skip: !Platform.isLinux);

  test(
    'CPU, network and disk rates use host uptime and never invent counters',
    () {
      final prev = MonitorSample.parse(first);
      final next = MonitorSample.parse(second);
      expect(prev.point(null).cpu, isNull);
      expect(prev.point(null).disk, isNull);
      final p = next.point(prev);
      expect(p.cpu, 25);
      expect(p.ram, 75);
      expect(p.disk, 25);
      expect(p.rx, 1024);
      expect(p.tx, 128);
      expect(p.read, 0);
      expect(p.written, 512);
      expect(prev.point(next).rx, isNull);
      expect(
        MonitorSample.parse(second.replaceFirst('3072', '-1')).point(prev).rx,
        isNull,
      );
      expect(
        MonitorSample.parse(second.replaceFirst('3072', '5')).point(prev).rx,
        isNull,
      );
      expect(
        MonitorSample.parse(second.replaceFirst('210', '180')).point(prev).cpu,
        isNull,
      );
      for (final bad in [
        first.replaceFirst('42.12', 'NaN'),
        first.replaceFirst('4096', '9900'),
        '$first 4',
        'V1',
        '',
      ]) {
        expect(() => MonitorSample.parse(bad), throwsA(MonitorError.malformed));
      }
    },
  );
  test('only exact targets can be changed', () {
    for (final bad in [
      'bad;test',
      'bad\n',
      '*.service',
      '-evil',
      'foo/bar',
      'a b',
      'a\'b',
      'x&&y',
      r'$USER',
      'sshd.service;id',
    ]) {
      expect(
        () => MonitorTarget(TargetKind.rc, bad),
        throwsA(MonitorError.malformed),
      );
      expect(
        () => MonitorTarget(TargetKind.service, '$bad.service'),
        throwsA(MonitorError.malformed),
      );
    }
    for (final bad in ['web', 'a' * 63, 'f' * 65, 'F' * 64, '0' * 63 + ';']) {
      expect(
        () => MonitorTarget(TargetKind.container, bad),
        throwsA(MonitorError.malformed),
      );
    }
    expect(
      parseServices(
        '/tmp/nginx\trunning\n/etc/rc.d/../../x\trunning\n',
        MonitorPlatform.freeBSD,
      ),
      isEmpty,
    );
    expect(
      parseServices(
        'test@.service loaded active running No\n',
        MonitorPlatform.linux,
      ).single.target,
      isNull,
    );
    expect(parseContainers('bad\tname\timage\tstate\tstatus'), isEmpty);
    expect(monitorLines('\u202eno\x1b\x00\n').single.trim(), 'no');
  });

  test(
    'FreeBSD and Linux use their own inventory commands, no silent fallback',
    () async {
      for (final name in ['Linux', 'FreeBSD']) {
        final session = FakeMonitor(name);
        addTearDown(session.close);
        final query = MonitorQueries(session);
        final os = await query.platform();
        await query.overview(os);
        expect(
          session.inputs.last,
          name == 'Linux' ? linuxMetrics : bsdMetrics,
        );
        final processes = await query.processes(os);
        expect(processes.last.cpu, 0.1);
        expect(processes.last.detail, contains('demo'));
        expect(processes.first.bytes, 8192);
        final service = (await query.services(os)).single;
        final command = monitorCommand(service.target!, MonitorAction.restart);
        expect(
          command,
          contains(
            name == 'Linux'
                ? "-- 'sshd.service'"
                : "/usr/sbin/service 'sshd' restart",
          ),
        );
        await query.systemLogs(os, auth: true);
        expect(
          session.commands.last,
          contains(name == 'Linux' ? '--priority=err' : '/var/log/auth.log'),
        );
        final container = (await query.docker()).single;
        expect(
          monitorCommand(container.target!, MonitorAction.stop),
          contains('DOCKER_HOST=unix:///var/run/docker.sock'),
        );
        session.unknown = true;
        final count = session.commands.length;
        await expectLater(
          query.change(container.target!, MonitorAction.restart),
          throwsA(MonitorError.unknown),
        );
        expect(session.commands, hasLength(count + 1));
        session.clip = true;
        await expectLater(query.services(os), throwsA(MonitorError.tooLarge));
      }
      expect(
        () => MonitorPlatform.parse('Other'),
        throwsA(MonitorError.platform),
      );
    },
  );
  test(
    'pods and logs retain the requested context and validate identifiers',
    () async {
      final session = FakeMonitor();
      addTearDown(session.close);
      final query = MonitorQueries(session);
      final cluster = await query.cluster();
      final row = (await query.pods(cluster)).single;
      expect(row.detail, contains('1/2'));
      expect(session.commands.last, contains("--context='team/staging'"));
      await query.podLogs(cluster, row.pod!, 'proxy');
      expect(
        session.commands.last,
        contains("logs -n 'apps' 'api-1' -c 'proxy'"),
      );
      final n = session.commands.length;
      await expectLater(
        query.pods("ctx'unsafe"),
        throwsA(MonitorError.malformed),
      );
      await expectLater(
        query.podLogs(cluster, row.pod!, 'other'),
        throwsA(MonitorError.malformed),
      );
      expect(
        () => Pod('name', '-exec', ['main']),
        throwsA(MonitorError.malformed),
      );
      expect(session.commands, hasLength(n));
    },
  );
}
