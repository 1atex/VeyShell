// Typed, bounded decoding. Server-provided display strings are never used as
// control identifiers. Only exact, validated IDs can reach an action.
enum MonitorSection { overview, processes, services, docker, pods, logs }

enum MonitorPlatform {
  linux,
  freeBSD;

  static MonitorPlatform parse(String text) => switch (text.trim()) {
    'Linux' => linux,
    'FreeBSD' => freeBSD,
    _ => throw MonitorError.platform,
  };
}

enum MonitorError {
  platform,
  unavailable,
  malformed,
  tooLarge,
  unknown,
  failed,
}

final _controls = RegExp(
  r'[\x00-\x1f\x7f-\x9f\u061c\u200b-\u200f\u2028-\u202e\u2066-\u2069\ufeff]',
);

String cleanMonitorText(String value, [int limit = 220]) {
  final safe = value.replaceAll(_controls, ' ');
  if (safe.length <= limit) return safe;
  return '${String.fromCharCodes(safe.runes.take(limit))}…';
}

List<String> monitorLines(String text) => text
    .split('\n')
    .where((s) => s.isNotEmpty)
    .take(200)
    .map((s) => cleanMonitorText(s, 1024))
    .toList();

class MonitorSample {
  final double uptime;
  final int cores;
  final List<double> load;
  final int busy, ticks, memory, available, swap, swapFree, disk, diskUsed;
  final int? rx, tx, read, written;

  MonitorSample._(
    this.uptime,
    this.cores,
    this.load,
    this.busy,
    this.ticks,
    this.memory,
    this.available,
    this.swap,
    this.swapFree,
    this.disk,
    this.diskUsed,
    this.rx,
    this.tx,
    this.read,
    this.written,
  );

  factory MonitorSample.parse(String raw) {
    if (raw.length > 4096) throw MonitorError.tooLarge;
    final line = raw.split('\n').where((s) => s.startsWith('V1 ')).firstOrNull;
    final fields = line?.trim().split(RegExp(r'\s+'));
    if (fields == null || fields.length != 18) throw MonitorError.malformed;
    int integer(int i) {
      final n = int.tryParse(fields[i], radix: 10);
      if (n == null || n < 0) throw MonitorError.malformed;
      return n;
    }

    double positive(int i) {
      final n = double.tryParse(fields[i]);
      if (n == null || !n.isFinite || n < 0) throw MonitorError.malformed;
      return n;
    }

    int? counter(int i) => fields[i] == '-1' ? null : integer(i);
    final s = MonitorSample._(
      positive(1),
      integer(2),
      [positive(3), positive(4), positive(5)],
      integer(6),
      integer(7),
      integer(8),
      integer(9),
      integer(10),
      integer(11),
      integer(12),
      integer(13),
      counter(14),
      counter(15),
      counter(16),
      counter(17),
    );
    if (s.uptime == 0 ||
        s.cores == 0 ||
        s.ticks == 0 ||
        s.busy > s.ticks ||
        s.memory == 0 ||
        s.available > s.memory ||
        s.swapFree > s.swap ||
        s.diskUsed > s.disk)
      throw MonitorError.malformed;
    return s;
  }

  MonitorPoint point(MonitorSample? previous) {
    final elapsed = uptime - (previous?.uptime ?? uptime);
    double? rate(int? now, int? before) {
      if (elapsed <= 0 || before == null || now == null || now < before)
        return null;
      return (now - before) / elapsed;
    }

    double? cpu;
    if (previous != null && elapsed > 0 && cores == previous.cores) {
      final delta = ticks - previous.ticks, active = busy - previous.busy;
      if (delta > 0 && active >= 0 && active <= delta)
        cpu = active * 100 / delta;
    }
    return MonitorPoint(
      this,
      cpu,
      rate(rx, previous?.rx),
      rate(tx, previous?.tx),
      rate(read, previous?.read),
      rate(written, previous?.written),
    );
  }
}

class MonitorPoint {
  final MonitorSample sample;
  final double? cpu, rx, tx, read, written;
  MonitorPoint(
    this.sample,
    this.cpu,
    this.rx,
    this.tx,
    this.read,
    this.written,
  );
  double get ram => 100 * (sample.memory - sample.available) / sample.memory;
  double? get disk =>
      sample.disk == 0 ? null : 100 * sample.diskUsed / sample.disk;
}

enum TargetKind { service, rc, container }

enum MonitorAction { start, restart, stop }

class MonitorTarget {
  final TargetKind kind;
  final String id;

  MonitorTarget(this.kind, this.id) {
    final pattern = switch (kind) {
      TargetKind.service => r'^[A-Za-z0-9_][a-zA-Z0-9_.@:-]*\.service$',
      TargetKind.rc => r'^[A-Za-z0-9_][A-Za-z0-9_.-]*$',
      TargetKind.container => r'^[0-9a-f]{64}$',
    };
    if (id.length > 255 ||
        !RegExp(pattern).hasMatch(id) ||
        id.endsWith('@.service')) {
      throw MonitorError.malformed;
    }
  }
}

class MonitorRow {
  final String name, detail, state;
  final MonitorTarget? target;
  final double? cpu;
  final int? bytes;
  final Pod? pod;
  MonitorRow(
    this.name,
    this.detail,
    this.state, {
    this.target,
    this.cpu,
    this.bytes,
    this.pod,
  });
}

class Pod {
  final String namespace, name;
  final List<String> containers;
  Pod(this.namespace, this.name, List<String> names)
    : containers = List.unmodifiable(names) {
    if (containers.isEmpty ||
        containers.length > 64 ||
        [namespace, name, ...containers].any(
          (s) =>
              s.length > 253 || !RegExp(r'^[a-z0-9][a-z0-9.-]*$').hasMatch(s),
        ))
      throw MonitorError.malformed;
  }
}

List<MonitorRow> parseProcesses(String s) {
  final rows = <MonitorRow>[];
  for (final line in s.split('\n').where((l) => l.contains('\t')).take(128)) {
    final f = line.split('\t');
    if (f.length != 5 && f.length != 7) continue;
    final pid = int.tryParse(f[0], radix: 10);
    final cpu = double.tryParse(f[2]);
    final rss = int.tryParse(f[3], radix: 10);
    if (pid == null ||
        pid <= 0 ||
        cpu == null ||
        !cpu.isFinite ||
        cpu < 0 ||
        rss == null ||
        rss < 0 ||
        !RegExp(r'^[A-Za-z]$').hasMatch(f[1]))
      continue;
    final owner = f.length == 7 ? ' · ${cleanMonitorText(f[5], 64)}' : '';
    rows.add(
      MonitorRow(
        cleanMonitorText(f[4], 64),
        'PID $pid$owner',
        f[1],
        cpu: cpu,
        bytes: rss,
      ),
    );
  }
  if (rows.isEmpty) throw MonitorError.unavailable;
  return rows;
}

List<MonitorRow> parseServices(String s, MonitorPlatform platform) {
  final rows = <MonitorRow>[];
  for (final line in s.split('\n').where((s) => s.isNotEmpty).take(512)) {
    if (platform == MonitorPlatform.freeBSD) {
      final f = line.split('\t');
      if (f.length != 2 || !{'running', 'stopped', 'unknown'}.contains(f[1]))
        continue;
      final match = RegExp(
        r'^(/usr/local)?/etc/rc\.d/([A-Za-z0-9_][A-Za-z0-9_.-]*)$',
      ).firstMatch(f[0]);
      if (match == null) continue;
      final id = match[2]!;
      rows.add(
        MonitorRow(id, f[0], f[1], target: MonitorTarget(TargetKind.rc, id)),
      );
    } else {
      final f = line.trim().split(RegExp(r'\s+'));
      if (f.length < 4 || !f.first.endsWith('.service')) continue;
      MonitorTarget? target;
      try {
        target = MonitorTarget(TargetKind.service, f.first);
      } on MonitorError {
        // Escaped or templated units are still useful for inspection.
      }
      rows.add(
        MonitorRow(
          cleanMonitorText(f.first, 255),
          cleanMonitorText('${f[3]} · ${f.skip(4).join(" ")}'),
          cleanMonitorText(f[2], 32),
          target: target,
        ),
      );
    }
  }
  return rows;
}

List<MonitorRow> parseContainers(String s) {
  final rows = <MonitorRow>[];
  for (final line in s.split('\n').where((s) => s.isNotEmpty).take(256)) {
    final f = line.split('\t');
    if (f.length != 5 || !RegExp(r'^[0-9a-f]{64}$').hasMatch(f[0])) continue;
    rows.add(
      MonitorRow(
        cleanMonitorText(f[1]),
        cleanMonitorText('${f[2]} · ${f[4]}'),
        cleanMonitorText(f[3], 32),
        target: MonitorTarget(TargetKind.container, f[0]),
      ),
    );
  }
  return rows;
}

List<MonitorRow> parsePods(String s) {
  final rows = <MonitorRow>[];
  for (final line in s.split('\n').where((s) => s.isNotEmpty).take(256)) {
    final f = line.split('\t');
    if (f.length != 6) continue;
    final containers = f[4].trim().split(RegExp(r'\s+'));
    final pod = Pod(f[0], f[1], containers);
    final ready = f[5].split(' ').where((s) => s == 'true').length;
    rows.add(
      MonitorRow(
        pod.name,
        cleanMonitorText(
          '${pod.namespace} · ${f[3]} · $ready/${containers.length}',
        ),
        cleanMonitorText(f[2], 32),
        pod: pod,
      ),
    );
  }
  return rows;
}
