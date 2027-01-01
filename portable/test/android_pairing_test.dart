import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/ui/pairing.dart';
import 'package:veyshell/ui/sync.dart';
import 'package:veyshell/vault.dart';
import 'vault_test.dart' show Memory, Remote;

const _channel = MethodChannel('tech.veyshell.client/pairing');
const _seed = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const _member = '$_seed.AAECAwQFBgcICQoLDA0ODw.$_seed';

class _Book extends HostLibrary {
  _Book() : super(local: Memory(), transport: Remote());
  String? key, host;
  bool? shared;

  @override
  Future<void> joinVault(
    String value, {
    bool replaceDetached = false,
    String? approvedHost,
    bool share = false,
  }) async {
    key = value;
    host = approvedHost;
    shared = share;
  }
}

Future<_Book> start(
  WidgetTester tester,
  Future<String?> Function() scan,
) async {
  tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
  final messenger = tester.binding.defaultBinaryMessenger;
  messenger.setMockMethodCallHandler(_channel, (call) async {
    expect(call.method, 'scan');
    expect(call.arguments, isNull);
    return scan();
  });
  addTearDown(() => messenger.setMockMethodCallHandler(_channel, null));
  final book = _Book();
  await tester.pumpWidget(MaterialApp(home: Scaffold(body: SyncPage(book))));
  await tester.pumpAndSettle();
  return book;
}

Future<void> tap(WidgetTester tester, String label) async {
  final button = find.text(label);
  await tester.ensureVisible(button);
  await tester.pumpAndSettle();
  await tester.tap(button);
  await tester.pumpAndSettle();
}

void main() {
  test('QR accepts only canonical legacy or delegated device codes', () {
    for (final key in [
      'vs1.$_seed',
      'vsh1.sync.example:8443.$_seed',
      'vd2.$_member',
      'vdh2.sync.example.$_member',
    ]) {
      expect(pairingKey('veyshell:link:$key'), key);
    }
    for (final text in [
      'vs1.$_seed',
      'https://example.test/veyshell:link:vs1.$_seed',
      'veyshell:link:vs2.$_seed.$_seed',
      'veyshell:link:vsh2.sync.example.$_seed.$_seed',
      'veyshell:link:vsh1.sync.example:443.$_seed',
      'veyshell:link:vs1.$_seed ',
      'veyshell:link:vs1.$_seed\n',
      'veyshell:link:vs1.%41${_seed.substring(1)}',
      'veyshell:link:vd2.$_seed.AAAAAAAAAAAAAAAAAAAAAA.$_seed',
      'veyshell:link:${'a' * 243}',
    ]) {
      expect(() => pairingKey(text), throwsA(isA<LibraryError>()));
    }
  });

  testWidgets('scan waits for foreground and confirms key sharing and host', (
    tester,
  ) async {
    const key = 'vdh2.sync.example:8443.$_member';
    var scans = 0;
    final book = await start(tester, () async {
      scans++;
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      return 'veyshell:link:$key';
    });
    expect(scans, 0);
    final button = find.text('Scan QR code');
    await tester.ensureVisible(button);
    await tester.pumpAndSettle();
    await tester.tap(button);
    await tester.pump();
    expect(scans, 1);
    expect(find.byType(AlertDialog), findsNothing);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpAndSettle();
    expect(find.textContaining(_seed), findsNothing);
    expect(book.key, isNull);
    await tap(tester, 'Download list');
    expect(find.text('https://sync.example:8443'), findsOneWidget);
    expect(book.key, isNull);
    await tap(tester, 'Connect');
    expect(book.key, key);
    expect(book.host, 'sync.example:8443');
    expect(book.shared, isFalse);
  });

  testWidgets(
    'cancel, unrelated QR and missing Play services preserve manual entry',
    (tester) async {
      var scans = 0;
      final book = await start(tester, () async {
        if (++scans == 1) return null;
        if (scans == 2) return 'unrelated QR';
        throw PlatformException(code: 'unavailable', message: _seed);
      });
      await tap(tester, 'Scan QR code');
      expect(find.byType(AlertDialog), findsNothing);
      await tap(tester, 'Scan QR code');
      expect(find.textContaining('VeyShell pairing QR'), findsOneWidget);
      await tap(tester, 'Scan QR code');
      expect(find.textContaining('Google Play services'), findsOneWidget);
      expect(find.textContaining(_seed), findsNothing);
      expect(book.key, isNull);
      await tap(tester, 'Link with key');
      await tester.enterText(find.byType(TextField), newRecoveryKey());
      await tap(tester, 'Download list');
      expect(book.key, isNotNull);
    },
  );
}
