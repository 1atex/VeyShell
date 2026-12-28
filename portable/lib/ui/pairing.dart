import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:qr/qr.dart';

import '../vault.dart';
import 'style.dart';

Future<void> showPrivateDialog(
  BuildContext context,
  WidgetBuilder content,
) async {
  final state = WidgetsBinding.instance.lifecycleState;
  if (state != null && state != AppLifecycleState.resumed) return;
  await showDialog<void>(
    context: context,
    barrierDismissible: false,
    animationStyle: AnimationStyle.noAnimation,
    builder: (_) => _PrivateDialog(content),
  );
}

class _PrivateDialog extends StatefulWidget {
  const _PrivateDialog(this.content);
  final WidgetBuilder content;
  @override
  State<_PrivateDialog> createState() => _PrivateDialogState();
}

class _PrivateDialogState extends State<_PrivateDialog>
    with WidgetsBindingObserver {
  late final Timer timer;
  bool hidden = false;
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    timer = Timer(const Duration(minutes: 1), hide);
  }

  void hide() {
    if (!mounted || hidden) return;
    setState(() => hidden = true);
    final dialog = ModalRoute.of(context);
    if (dialog != null && dialog.isActive) {
      Navigator.of(context).removeRoute(dialog);
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) hide();
  }

  @override
  void didChangeViewFocus(ui.ViewFocusEvent event) {
    if (event.state == ui.ViewFocusState.unfocused) hide();
  }

  @override
  void dispose() {
    timer.cancel();
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      hidden ? const SizedBox.shrink() : widget.content(context);
}

Future<void> showPairingCode(
  BuildContext context,
  String key, {
  String? device,
}) {
  recoveryHost(key);
  // Match apple/Scanner.swift. Never use a web view, URL or cloud image service.
  final qr = QrImage(
    QrCode(
      payload: QrPayload.fromString('veyshell:link:$key'),
      errorCorrectLevel: QrErrorCorrectLevel.medium,
    ),
  );
  return showPrivateDialog(
    context,
    (c) => AlertDialog(
      scrollable: true,
      insetPadding: const EdgeInsets.all(16),
      title: Text(
        device ?? c.tr('Link another device', 'Подключить устройство'),
      ),
      content: SizedBox(
        width: 300,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (device != null) ...[
              Text(
                c.tr(
                  'This code gives access to all data in the vault until revoked. Show it only to the intended device.',
                  'Код открывает доступ ко всей книге до отзыва. Покажите его только выбранному устройству.',
                ),
              ),
              const SizedBox(height: 12),
            ],
            Semantics(
              image: true,
              label: c.tr('Private VeyShell QR code', 'Личный QR-код VeyShell'),
              child: AspectRatio(
                aspectRatio: 1,
                child: CustomPaint(
                  key: const ValueKey('pairing-qr'),
                  painter: _QrPainter(qr, MediaQuery.devicePixelRatioOf(c)),
                  willChange: true,
                ),
              ),
            ),
            if (device != null)
              SelectableText(
                key,
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
              ),
            const SizedBox(height: 16),
            Text(
              c.tr(
                'In VeyShell on your iPhone, open Sync and scan the code. It hides after 60 seconds or when this window loses focus.',
                'На iPhone откройте синхронизацию VeyShell и отсканируйте код. Он скроется через 60 секунд или при смене окна.',
              ),
            ),
          ],
        ),
      ),
      actions: [
        FilledButton(
          onPressed: () => Navigator.pop(c),
          child: Text(c.tr('Hide', 'Скрыть')),
        ),
      ],
    ),
  );
}

class _QrPainter extends CustomPainter {
  const _QrPainter(this.qr, this.scale);
  final QrImage qr;
  final double scale;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..isAntiAlias = false
      ..color = Colors.white;
    canvas.drawRect(Offset.zero & size, paint);
    final count = qr.moduleCount;
    // Keep at least four white modules on all sides and use whole pixels.
    final step = (size.shortestSide * scale / (count + 8)).floor() / scale;
    final origin = (size.shortestSide - count * step) / 2;
    paint.color = Colors.black;
    for (var y = 0; y < count; y++) {
      for (var x = 0; x < count; x++) {
        if (qr.isDark(y, x)) {
          canvas.drawRect(
            Rect.fromLTWH(origin + x * step, origin + y * step, step, step),
            paint,
          );
        }
      }
    }
  }

  @override
  bool shouldRepaint(_QrPainter old) => qr != old.qr || scale != old.scale;
}
