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
    // Retire the shared credential, add a member, then remove it while
    // preserving its latest edit. All requests cross the loopback TLS proxy.
    final owner = await VaultKeys.derive(first.newOwnerKey());
    await client.request(
      owner.migrationFrom(first),
      'PUT',
      expected: newRev,
      bytes: await owner.replaceDevices(updated, 3, []),
    );
    await expectFailure('missing', client.request(second, 'GET'));
    final (migratedRev, migratedBody) = await client.request(owner, 'GET');
    final migrated = await owner.open(migratedBody, migratedRev);
    final tag = encodeKey(randomBytes(16));
    await client.request(
      owner,
      'PUT',
      expected: migratedRev,
      bytes: await owner.replaceDevices(migrated, 4, [
        (tag: tag, label: 'iPhone'),
      ]),
    );
    final member = await VaultKeys.derive(await owner.deviceCode(tag));
    final (memberRev, memberBody) = await client.request(member, 'GET');
    final shared = await member.open(memberBody, memberRev);
    final edited = await member.encrypt([
      shared.hosts.single.copyWith(name: 'Mobile'),
    ], 5);
    await client.request(member, 'PUT', expected: memberRev, bytes: edited);
    final (latestRev, latestBody) = await client.request(owner, 'GET');
    final book = await owner.open(latestBody, latestRev);
    if (book.hosts.single.name != 'Mobile' || owner.devices.single.tag != tag) {
      throw StateError('Member edit mismatch');
    }
    await client.request(
      owner,
      'PUT',
      expected: latestRev,
      bytes: await owner.replaceDevices(book, 6, []),
    );
    await expectFailure('revoked', client.request(member, 'GET'));
    await expectFailure(
      'revoked',
      client.request(member, 'PUT', expected: 5, bytes: edited),
    );
    final (remainingRev, remainingBody) = await client.request(owner, 'GET');
    final remaining = await owner.open(remainingBody, remainingRev);
    if (remainingRev != 6 ||
        remaining.hosts.single.name != 'Mobile' ||
        owner.devices.isNotEmpty) {
      throw StateError('Revocation mismatch');
    }
    await client.request(owner, 'DELETE', expected: remainingRev);
    await expectFailure('missing', client.request(owner, 'GET'));
    print(
      'Self-hosted TLS sync passed: create, restore, update, conflict, migrate, pair, revoke, delete',
    );
  }, _LocalTLS(root));
}
