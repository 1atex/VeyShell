// End-to-end test for the disposable Compose stack in selfhost.yml.
// No trust store or DNS changes. Only a loopback socket can be opened.
import 'dart:io';
import 'dart:convert';
import 'package:veyshell/models.dart';
import 'package:veyshell/vault.dart';

const authority = 'sync.example.test:18443';

class _LocalTLS extends HttpOverrides {
  final SecurityContext testRoot;
  _LocalTLS(this.testRoot);

  @override
  HttpClient createHttpClient(SecurityContext? context) {
    return super.createHttpClient(testRoot)
      ..findProxy = ((_) => 'DIRECT')
      ..connectionFactory = (uri, _, _) async {
        if (uri.scheme != 'https' || uri.authority != authority) {
          throw StateError('Unexpected destination');
        }
        final task = await Socket.startConnect(
          InternetAddress.loopbackIPv4,
          uri.port,
        );
        final secure = task.socket.then(
          (socket) =>
              SecureSocket.secure(socket, host: uri.host, context: testRoot),
        );
        return ConnectionTask.fromSocket(secure, task.cancel);
      };
  }
}

Future<void> expectFailure(String code, Future<dynamic> operation) async {
  try {
    await operation;
  } on LibraryError catch (e) {
    if (e.code == code) return;
    rethrow;
  }
  throw StateError('Expected rejection: $code');
}

Future<void> main(List<String> args) async {
  final root = SecurityContext(withTrustedRoots: false)
    ..setTrustedCertificates(args.single);
  final setup = parseSetup((await stdin.transform(utf8.decoder).join()).trim());
  if (setup.authority != 'sync.example.test')
    throw StateError('Wrong test server');
  await HttpOverrides.runWithHttpOverrides(() async {
    final client = SyncTransport();
    final recovery = 'vsh1.$authority.' + encodeKey(randomBytes(32));
    final first = await VaultKeys.derive(recovery);
    const profile = Host(
      id: 'a',
      name: 'Fixture',
      host: 'demo.invalid',
      user: 'dev',
      fingerprint: 'local',
    );
    const credentials = Credentials(password: 'synthetic-fixture-only');
    final blob = await first.encrypt([profile], 1, secrets: {'a': credentials});
    await expectFailure(
      'selfHost',
      client.request(
        first,
        'PUT',
        expected: 0,
        bytes: blob,
        creationToken: encodeKey(randomBytes(32)),
      ),
    );
    await client.request(
      first,
      'PUT',
      expected: 0,
      bytes: blob,
      creationToken: setup.token,
    );
    final second = await VaultKeys.derive(recovery);
    final (rev, body) = await client.request(second, 'GET');
    final snapshot = await second.open(body, rev);
    if (rev != 1 ||
        snapshot.hosts.single.host != profile.host ||
        snapshot.hosts.single.fingerprint != null ||
        snapshot.secrets?['a']?.password != credentials.password) {
      throw StateError('Restored data mismatch');
    }
    final next = await second.encrypt([profile.copyWith(name: 'Updated')], 2);
    await client.request(second, 'PUT', expected: rev, bytes: next);
    await expectFailure(
      'conflict',
      client.request(first, 'PUT', expected: 1, bytes: next),
    );
    final (newRev, latest) = await client.request(first, 'GET');
    final updated = await first.open(latest, newRev);
    if (newRev != 2 ||
        updated.secrets != null ||
        updated.hosts.single.name != 'Updated') {
      throw StateError('Update mismatch');
    }
    await client.request(first, 'DELETE', expected: newRev);
    await expectFailure('missing', client.request(second, 'GET'));
    print(
      'Self-hosted TLS sync passed: create, restore, update, conflict, delete',
    );
  }, _LocalTLS(root));
}
