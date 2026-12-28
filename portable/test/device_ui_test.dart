import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ui/devices.dart';
import 'vault_test.dart' show Memory, Remote, demo, code;

void main() {
  test('a stale profile cannot overwrite or delete a newer entry', () async {
    final book = HostLibrary(local: Memory(), transport: Remote());
    await book.load();
    await book.save(demo, const Credentials());
    final old = book.hosts.single;
    await book.save(old.copyWith(host: 'updated.invalid'), const Credentials());
    await expectLater(
      book.save(old, const Credentials(), expected: old),
      code('staleEditor'),
    );
    await expectLater(book.remove(old.id, expected: old), code('staleEditor'));
    expect(book.hosts.single.host, 'updated.invalid');
    book.dispose();
  });
  testWidgets(
    'enable, pair, cancel then confirm revocation on a narrow phone',
    (tester) async {
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      tester.view.physicalSize = const Size(360, 780);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final book = HostLibrary(local: Memory(), transport: Remote());
      await book.load();
      await book.createVault();
      await tester.pumpWidget(MaterialApp(home: DeviceAccess(book)));
      Future<void> tap(String text) async {
        await tester.ensureVisible(find.text(text).last);
        await tester.tap(find.text(text).last);
        await tester.pumpAndSettle();
      }

      await tap('Set up device access');
      expect(find.byKey(const ValueKey('pairing-qr')), findsNothing);
      await tap('Key saved, enable');
      expect(book.owner, isTrue);
      await tap('Add device');
      await tester.enterText(find.byType(TextField), 'Laptop');
      await tap('Create code');
      expect(find.byKey(const ValueKey('pairing-qr')), findsOneWidget);
      await tap('Hide');
      expect(find.text('Laptop'), findsOneWidget);
      for (final confirm in [false, true]) {
        await tester.tap(find.byTooltip('Revoke access'));
        await tester.pumpAndSettle();
        await tap(confirm ? 'Revoke access' : 'Cancel');
        expect(find.text('Laptop'), confirm ? findsNothing : findsOneWidget);
      }
      expect((await book.devices()), isEmpty);
      book.dispose();
    },
  );
}
