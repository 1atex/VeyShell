import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/google.dart';

void main() {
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
}
