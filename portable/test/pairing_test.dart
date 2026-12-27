import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/ui/sync.dart';
import 'vault_test.dart' show Memory, Remote;

void main() {
  testWidgets('pairing code requires consent, hides after 60s or focus loss', (
    tester,
  ) async {
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    tester.view.physicalSize = const Size(360, 780);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final book = HostLibrary(local: Memory(), transport: Remote());
    await book.load();
    final key = await book.createVault();
    await tester.pumpWidget(MaterialApp(home: Scaffold(body: SyncPage(book))));
    final qr = find.byKey(const ValueKey('pairing-qr'));
    Future<void> show() async {
      final button = find.text('Show pairing QR');
      await tester.ensureVisible(button);
      await tester.tap(button);
      await tester.pumpAndSettle();
      expect(find.textContaining('permanent recovery key'), findsOneWidget);
      expect(qr, findsNothing);
      await tester.tap(find.widgetWithText(FilledButton, 'Show pairing QR'));
      await tester.pumpAndSettle();
      expect(qr, findsOneWidget);
      expect(find.text(key), findsNothing);
    }

    await show();
    final painter = tester.widget<CustomPaint>(qr).painter!;
    final size = tester.getSize(qr);
    expect(size.width, equals(size.height));
    await tester.runAsync(() async {
      final recorder = ui.PictureRecorder();
      painter.paint(ui.Canvas(recorder), size);
      final picture = recorder.endRecording();
      final image = await picture.toImage(
        size.width.toInt(),
        size.height.toInt(),
      );
      final pixels = (await image.toByteData())!;
      // A 61-byte pairing URI at ECC M uses 33 modules plus a four-module
      // quiet zone on each side.
      final margin = (image.width / 41).floor() * 4;
      var first = image.width;
      for (var y = 0; y < image.height; y++) {
        for (var x = 0; x < image.width; x++) {
          if (pixels.getUint8(4 * (y * image.width + x)) == 0) {
            for (final distance in [
              x,
              y,
              image.width - 1 - x,
              image.height - 1 - y,
            ]) {
              if (distance < first) first = distance;
            }
          }
        }
      }
      expect(first, greaterThanOrEqualTo(margin));
      expect(first, lessThan(image.width ~/ 4));
      image.dispose();
      picture.dispose();
    });
    await tester.pump(const Duration(seconds: 59));
    expect(qr, findsOneWidget);
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(qr, findsNothing);

    await show();
    tester.binding.handleViewFocusChanged(
      ui.ViewFocusEvent(
        viewId: tester.view.viewId,
        state: ui.ViewFocusState.unfocused,
        direction: ui.ViewFocusDirection.undefined,
      ),
    );
    await tester.pumpAndSettle();
    expect(qr, findsNothing);

    await show();
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    await tester.pumpAndSettle();
    expect(qr, findsNothing);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
  });
}
