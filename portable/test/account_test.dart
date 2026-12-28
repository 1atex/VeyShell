import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/google.dart';

void main() {
  test(
    'Google backup accepts cloud owner and rejects member and private codes',
    () async {
      final field = 'A' * 43;
      final owner = 'vs2.$field.$field';
      final box = await accountBox('demo-passphrase', owner, open: false);
      expect(box.length, 180);
      expect(await accountBox('demo-passphrase', box, open: true), owner);
      for (final value in [
        'vd2.$field.${'B' * 21}Q.$field',
        'vsh2.sync.example.org.$field.$field',
      ]) {
        await expectLater(
          accountBox('demo-passphrase', value, open: false),
          throwsA(isA<FormatException>()),
        );
      }
    },
    timeout: const Timeout(Duration(minutes: 2)),
  );

  test('Windows account backup fixture, tamper rejection', () async {
    const box =
        'AAECAwQFBgcICQoLDA0ODwABAgMEBQYHCAkKC2whJd6lDZQUo3oPpzYjt9B2zVB5Y73ae4YFOqcw7BFeWhWaY6EgwO8O5WQeCoViZM3ryGFK0dOPjWjf28sbRQ';
    expect(
      await accountBox('demo-passphrase', box, open: true),
      'vs1.' + 'A' * 43,
    );
    await expectLater(
      accountBox('demo-passphrase', box.replaceRange(44, 45, '_'), open: true),
      throwsA(anything),
    );
  }, timeout: const Timeout(Duration(minutes: 2)));
  testWidgets('browser receives only public id, cancel invalidates poll', (
    tester,
  ) async {
    final id = 'a' * 43, secret = 'b' * 43;
    final calls = <String>[];
    Uri? opened;
    final account = GoogleAccount(
      post: (path, args) async {
        calls.add(path);
        return {'id': id, 'secret': secret};
      },
      launch: (url) async {
        opened = url;
        return true;
      },
    );
    final login = account.start();
    await tester.pump();
    expect(opened.toString(), 'https://veyshell.tech/account/#' + id);
    account.cancel();
    await tester.pump(const Duration(seconds: 3));
    await login;
    expect(calls, ['start']);
    expect(account.email, isEmpty);
    expect(account.pending, isFalse);
  });
  testWidgets('pending polls do not grant access and sessions expire', (
    tester,
  ) async {
    var polls = 0;
    final account = GoogleAccount(
      post: (path, args) async {
        if (path == 'start') return {'id': 'a' * 43, 'secret': 'b' * 43};
        if (args['secret'] != 'b' * 43) throw StateError('wrong secret');
        if (++polls == 1) return {};
        return {'token': 'c' * 43, 'box': '', 'email': 'test@example.invalid'};
      },
      launch: (_) async => true,
    );
    final login = account.start();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 2500));
    expect(account.pending, isTrue);
    expect(account.email, isEmpty);
    await tester.pump(const Duration(milliseconds: 2500));
    await login;
    expect(account.email, 'test@example.invalid');
    await tester.pump(const Duration(minutes: 15));
    expect(account.email, isEmpty);
    expect(account.error, 'expired');
  });
}
