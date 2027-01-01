import 'dart:math' as math;
import 'package:flutter/material.dart';
import '../monitor.dart';
import 'style.dart';

String monitorBytes(BuildContext c, num? bytes, {bool rate = false}) {
  if (bytes == null) return '—';
  final units = c.ru
      ? const ['Б', 'КиБ', 'МиБ', 'ГиБ', 'ТиБ', 'ПиБ']
      : const ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
  var remaining = bytes.toDouble();
  var i = 0;
  while (remaining >= 1024 && i < units.length - 1) {
    remaining /= 1024;
    i++;
  }
  return '${remaining.toStringAsFixed(i == 0 || remaining >= 100 ? 0 : 1)} ${units[i]}${rate ? c.tr("/s", "/с") : ""}';
}

String _percent(double? v) => v == null ? '—' : '${v.toStringAsFixed(1)}%';

class MonitorCharts extends StatelessWidget {
  final MonitorPlatform platform;
  final List<MonitorPoint> points;
  const MonitorCharts({
    required this.platform,
    required this.points,
    super.key,
  });

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final colors = context.colors;
    final point = points.last;
    final s = point.sample;
    String bytes(num? value) => monitorBytes(context, value);
    String rate(num? value) => monitorBytes(context, value, rate: true);
    final duration = Duration(seconds: s.uptime.floor().clamp(0, 3155760000));
    final days = duration.inDays;
    final uptime = [
      if (days > 0) '$days${t("d", "д")}',
      '${duration.inHours % 24}${t("h", "ч")}',
      '${duration.inMinutes % 60}${t("m", "м")}',
    ].join(' ');
    Widget metric(
      IconData icon,
      String name,
      String value,
      String detail,
      double? Function(MonitorPoint) data, {
      bool percent = false,
      bool accent = false,
    }) {
      final color = accent ? colors.secondary : colors.primary;
      return Panel(
        padding: 14,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(icon, size: 18, color: color),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    name,
                    style: Theme.of(context).textTheme.labelLarge,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              value,
              style: Theme.of(context).textTheme.titleLarge?.copyWith(
                letterSpacing: -.6,
                fontWeight: FontWeight.w700,
              ),
            ),
            const SizedBox(height: 3),
            Text(
              detail,
              style: Theme.of(
                context,
              ).textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
            ),
            const SizedBox(height: 10),
            SizedBox(
              width: double.infinity,
              height: 40,
              child: CustomPaint(
                painter: _Spark(
                  [for (final p in points) data(p)],
                  color,
                  percent,
                ),
              ),
            ),
          ],
        ),
      );
    }

    final widgets = [
      metric(
        Icons.memory,
        'CPU',
        _percent(point.cpu),
        t('${s.cores} logical CPUs', 'Логических ядер · ${s.cores}'),
        (p) => p.cpu,
        percent: true,
      ),
      metric(
        Icons.storage,
        'RAM',
        _percent(point.ram),
        '${bytes(s.memory - s.available)} / ${bytes(s.memory)}',
        (p) => p.ram,
        percent: true,
        accent: true,
      ),
      metric(
        Icons.pie_chart_outline,
        t('Root /', 'Корень /'),
        _percent(point.disk),
        s.disk == 0
            ? t('No data', 'Нет данных')
            : '${bytes(s.diskUsed)} / ${bytes(s.disk)}',
        (p) => p.disk,
        percent: true,
      ),
      metric(
        Icons.swap_horiz,
        'Swap',
        s.swap == 0 ? '—' : _percent(100 * (s.swap - s.swapFree) / s.swap),
        s.swap == 0
            ? t('Not detected', 'Не обнаружен')
            : '${bytes(s.swap - s.swapFree)} / ${bytes(s.swap)}',
        (p) => p.sample.swap == 0
            ? null
            : 100 * (p.sample.swap - p.sample.swapFree) / p.sample.swap,
        percent: true,
        accent: true,
      ),
      metric(
        Icons.south_rounded,
        t('Receive', 'Приём'),
        rate(point.rx),
        t('Network', 'Сеть'),
        (p) => p.rx,
      ),
      metric(
        Icons.north_rounded,
        t('Send', 'Отправка'),
        rate(point.tx),
        t('Network', 'Сеть'),
        (p) => p.tx,
        accent: true,
      ),
      metric(
        Icons.file_open_outlined,
        t('Read', 'Чтение'),
        rate(point.read),
        t('Disk I/O', 'Диски'),
        (p) => p.read,
      ),
      metric(
        Icons.edit_outlined,
        t('Write', 'Запись'),
        rate(point.written),
        t('Disk I/O', 'Диски'),
        (p) => p.written,
        accent: true,
      ),
    ];
    return LayoutBuilder(
      builder: (c, box) {
        final scale = MediaQuery.textScalerOf(c).scale(14) / 14;
        final cols = (box.maxWidth / (148 * scale)).floor().clamp(1, 4);
        final width = (box.maxWidth - 10 * (cols - 1)) / cols;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Panel(
              padding: 16,
              color: colors.primaryContainer,
              child: DefaultTextStyle.merge(
                style: TextStyle(color: colors.onPrimaryContainer),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Wrap(
                      spacing: 16,
                      runSpacing: 4,
                      children: [
                        Text(
                          platform == MonitorPlatform.linux
                              ? 'Linux'
                              : 'FreeBSD',
                          style: const TextStyle(fontWeight: FontWeight.bold),
                        ),
                        Text('${t("Uptime", "В работе")} · $uptime'),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Text(
                      '${t("Load", "Нагрузка")} 1 / 5 / 15 ${t("min", "мин")}     ${s.load.map((n) => n.toStringAsFixed(2)).join("   ")}',
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 10),
            if (points.length == 1)
              Padding(
                padding: const EdgeInsets.fromLTRB(6, 0, 6, 10),
                child: Text(
                  t(
                    'CPU and transfer rates need two samples.',
                    'Для CPU и скоростей нужны два замера.',
                  ),
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            Wrap(
              spacing: 10,
              runSpacing: 10,
              children: [
                for (final w in widgets) SizedBox(width: width, child: w),
              ],
            ),
            Padding(
              padding: const EdgeInsets.all(8),
              child: Text(
                t(
                  'Samples · ${points.length} of 60. Rates use host uptime.',
                  'Замеры · ${points.length} из 60. Скорость рассчитана по времени работы хоста.',
                ),
                style: Theme.of(
                  context,
                ).textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
              ),
            ),
          ],
        );
      },
    );
  }
}

// A gap in a counter is unknown, never a zero sample.
class _Spark extends CustomPainter {
  final List<double?> values;
  final Color color;
  final bool percent;
  const _Spark(this.values, this.color, this.percent);
  @override
  void paint(Canvas canvas, Size size) {
    final bottom = size.height - 3;
    final range = percent
        ? 100.0
        : values.whereType<double>().fold<double>(1.0, math.max);
    final line = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;
    final faint = Paint()
      ..color = color.withValues(alpha: .17)
      ..strokeWidth = 1;
    for (final y in [3.0, bottom]) {
      canvas.drawLine(Offset(0, y), Offset(size.width, y), faint);
    }
    Offset? last;
    final dx = (size.width - 6) / math.max(11, values.length - 1);
    for (var i = 0; i < values.length; i++) {
      final value = values[i];
      if (value == null) {
        last = null;
        continue;
      }
      final x = size.width - 3 - (values.length - 1 - i) * dx;
      final point = Offset(
        x,
        bottom - (bottom - 3) * (value / range).clamp(0, 1),
      );
      if (last != null) {
        canvas.drawPath(
          Path()
            ..moveTo(last.dx, bottom)
            ..lineTo(last.dx, last.dy)
            ..lineTo(x, point.dy)
            ..lineTo(x, bottom)
            ..close(),
          faint,
        );
        canvas.drawLine(last, point, line);
      }
      if (i == values.length - 1 || last == null)
        canvas.drawCircle(
          point,
          i == values.length - 1 ? 2.8 : 1.5,
          Paint()..color = color,
        );
      last = point;
    }
  }

  @override
  bool shouldRepaint(_Spark old) =>
      old.values != values || old.color != color || old.percent != percent;
}
