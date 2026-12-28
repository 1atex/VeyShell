import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/google.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ui/pairing.dart';
import 'package:veyshell/ui/sync.dart';
import 'package:veyshell/vault.dart';
import 'vault_test.dart' show Memory, Remote, demo, code;

const host = 'sync.example.org:8443';
const token = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const setup = '$host#$token';
const vsh = 'vsh1.$host.$token';

class Private extends Remote {
  final calls = <(String, Uri, String?, int?)>[];
  bool reject = false;
  @override
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  }) async {
    calls.add((method, keys.uri, creationToken, expected));
    if (reject) throw const LibraryError('selfHost');
    return super.request(keys, method, expected: expected, bytes: bytes);
  }
}

void main() {
  test('Windows fixture and separation of self-hosted destinations', () async {
    final keys = await VaultKeys.derive(vsh);
    expect(keys.id, 'D0HLjJsJFGSDj6PybO4c7m9GwntWyS1CvEyLKqKgLeM');
    expect(keys.token, 'Jybb56jQtTzfpWADa6F1_nbXFIimWTBWO9kLR_-isIc');
    expect(keys.uri.toString(), 'https://$host/sync/v1/vault/' + keys.id);
    final ciphertext = await keys.encrypt([demo], 1);
    for (final other in ['vs1.$token', 'vsh1.sync.example.org.$token']) {
      final alt = await VaultKeys.derive(other);
      expect(alt.id, isNot(keys.id));
      expect(alt.token, isNot(keys.token));
      await expectLater(alt.open(ciphertext, 1), code('auth'));
    }
    await expectLater(
      accountBox('example passphrase', vsh, open: false),
      throwsA(isA<FormatException>()),
    );
  });

  test('Setup normalizes authority only, recovery codes are canonical', () {
    final parsed = parseSetup(' https://Sync.EXAMPLE.org:443#$token ');
    expect(parsed.authority, 'sync.example.org');
    expect(parsed.token, token);
    expect(parsed.toString(), isNot(contains(token)));
    for (final bad in [
      'http://sync.org',
      'https://sync.org/path',
      'sync.org:65536',
      'sync.org:0',
      'sync.org:0443',
      'sync.org:',
      'sync.org:4:5',
      'sync.org?tag',
      'sync.org#alt',
      'sync.org@alt.org',
      'sync.org.',
      'sync..org',
      'sync.org/',
      'bad%.org',
      'localhost',
      '127.0.0.1',
      '[::1]',
      'bad-.com',
      '-bad.test',
      'a.b\u0000',
      'tëst.org',
      'a_b.c',
      'x.org\n',
      'veyshell.tech',
      'veyshell.tech:444',
      'a.' + 'x' * 64,
      'a' * 60 + '.' + 'b' * 60,
    ]) {
      expect(() => parseSetup('$bad#$token'), throwsA(isA<LibraryError>()));
      expect(
        () => recoveryHost('vsh1.$bad.$token'),
        throwsA(isA<LibraryError>()),
      );
    }
    for (final bad in [
      'vsh1.sync.org:443.$token',
      'vsh1.Sync.org.$token',
      'vsh1.sync.org.$token=',
      'vsh1.sync.org.' + 'A' * 42 + 'B',
      'vs1.' + 'A' * 42 + 'B',
    ]) {
      expect(() => recoveryHost(bad), throwsA(isA<LibraryError>()));
    }
  });

  test(
    'Private vault requires explicit matching host before any request',
    () async {
      final remote = Private();
      final book = HostLibrary(local: Memory(), transport: remote);
      await book.load();
      for (final approval in [null, 'other.example.org']) {
        await expectLater(
          book.createVault(setup: setup, approvedHost: approval),
          code('selfHost'),
        );
        await expectLater(
          book.joinVault(vsh, approvedHost: approval),
          code('selfHost'),
        );
      }
      expect(remote.calls, isEmpty);
      expect(book.linked, isFalse);
      remote.reject = true;
      await expectLater(
        book.createVault(setup: setup, approvedHost: host),
        code('selfHost'),
      );
      expect(book.linked, isFalse);
      expect(book.autoSync, isFalse);
    },
  );

  test(
    'Private vault stays private after restart, auto sync and delete',
    () async {
      final remote = Private();
      final local = Memory();
      final book = HostLibrary(local: local, transport: remote);
      await book.load();
      await book.save(demo, const Credentials(password: 'local'));
      final key = await book.createVault(
        setup: setup,
        approvedHost: host,
        share: true,
      );
      expect(key, startsWith('vsh1.$host.'));
      expect(jsonEncode(local.state), isNot(contains(token)));
      expect(remote.calls.single, (
        'PUT',
        (await VaultKeys.derive(key)).uri,
        token,
        0,
      ));
      final next = HostLibrary(local: local, transport: remote);
      await next.load();
      expect(next.selfHost, host);
      final peer = HostLibrary(local: Memory(), transport: remote);
      await peer.load();
      await peer.joinVault(key, approvedHost: host, share: true);
      expect((await peer.credentials('a')).password, 'local');
      await next.save(demo, const Credentials(password: 'changed'));
      next.watch(true);
      await next.syncNow();
      next.watch(false);
      expect(next.revision, 2);
      await next.deleteVault();
      expect(next.selfHost, isNull);
      expect(remote.calls.last.$1, 'DELETE');
      for (final call in remote.calls.skip(1)) {
        expect(call.$2, remote.calls.first.$2);
        expect(call.$3, isNull);
      }
    },
  );

  test('A lost private creation reply never replays the setup code', () async {
    final remote = Private()..drop = true;
    final local = Memory();
    final a = HostLibrary(local: local, transport: remote);
    await a.load();
    await expectLater(
      a.createVault(setup: setup, approvedHost: host),
      code('offline'),
    );
    expect(jsonEncode(local.state), isNot(contains(token)));
    final b = HostLibrary(local: local, transport: remote);
    await b.load();
    remote.drop = false;
    await b.pull(discardLocal: true);
    expect(b.revision, 1);
    expect(remote.calls.last.$1, 'GET');
    expect(remote.calls.last.$3, isNull);
  });

  testWidgets('Private setup and manual import show destination first', (
    tester,
  ) async {
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    tester.view.physicalSize = const Size(320, 680);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final remote = Private();
    Future<HostLibrary> show() async {
      final book = HostLibrary(local: Memory(), transport: remote);
      await book.load();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: SyncPage(book, key: UniqueKey())),
        ),
      );
      await tester.pumpAndSettle();
      return book;
    }

    Future<void> tap(String label) async {
      final item = find.text(label);
      await tester.ensureVisible(item);
      await tester.pumpAndSettle();
      await tester.tap(item);
      await tester.pumpAndSettle();
    }

    final a = await show();
    await tap('Create on my server');
    expect(
      tester.widget<TextField>(find.byType(TextField)).obscureText,
      isTrue,
    );
    await tester.enterText(find.byType(TextField), setup);
    await tap('Continue');
    expect(find.text('https://$host'), findsOneWidget);
    expect(remote.calls, isEmpty);
    await tap('Create');
    await tap('Close');
    expect(a.selfHost, host);
    expect(find.text('Sign in with Google'), findsNothing);
    final b = await show();
    await tap('Link with key');
    await tester.enterText(find.byType(TextField), await a.recoveryKey());
    await tap('Download list');
    expect(find.text('https://$host'), findsOneWidget);
    expect(remote.calls, hasLength(1));
    await tap('Connect');
    expect(b.selfHost, host);
    expect(find.text('Sign in with Google'), findsNothing);
  });

  testWidgets('Largest private pairing QR fits a narrow screen', (
    tester,
  ) async {
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    tester.view.physicalSize = const Size(320, 680);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final authority = 'a' * 60 + '.' + 'b' * 59 + ':65535';
    final key = 'vsh1.$authority.$token';
    expect(key.length, 175);
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: Text('home'))),
    );
    final dialog = showPairingCode(tester.element(find.text('home')), key);
    await tester.pumpAndSettle();
    final qr = find.byKey(const ValueKey('pairing-qr'));
    expect(tester.getSize(qr).width, greaterThan(140));
    expect(find.text(key), findsNothing);
    await tester.tap(find.text('Hide'));
    await tester.pumpAndSettle();
    await dialog;
  });
}
