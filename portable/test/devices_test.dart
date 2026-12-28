import 'dart:convert';
import 'dart:typed_data';

import 'package:cryptography/cryptography.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/vault.dart';

import 'vault_test.dart' show Memory, Remote, demo, code;

// A model of the server contract for access lifecycle tests. For the HTTPS
// implementation see selfhost_loopback.dart and the Go tests.
class _Server extends Remote {
  bool upgraded = false, conflict = false;
  String? legacy;
  int calls = 0;
  @override
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  }) async {
    calls++;
    if (upgraded) {
      if (!keys.managed || keys.migrating) throw const LibraryError('missing');
      final digest = (await Sha256().hash(
        base64Url.decode(keys.token + '='),
      )).bytes;
      final slots = data![4];
      final pos = List.generate(slots, (i) => i * 224 + 5).indexWhere(
        (i) => encodeKey(data!.sublist(i + 16, i + 48)) == encodeKey(digest),
      );
      if (pos == -1) throw const LibraryError('revoked');
      if (pos > 0) {
        expect(method, isNot('DELETE'));
        if (method == 'PUT')
          expect(bytes!.take(5 + 224 * slots), data!.take(5 + 224 * slots));
      }
    } else {
      legacy ??= keys.token;
      if (keys.token != legacy) throw const LibraryError('missing');
      if (keys.managed) {
        expect(keys.migrating, isTrue);
        expect(method, 'PUT');
        expect(expected, n);
        expect(creationToken, isNull);
        upgraded = true;
      }
    }
    if (method == 'PUT' && conflict) throw const LibraryError('conflict');
    return super.request(
      keys,
      method,
      bytes: bytes,
      creationToken: creationToken,
      expected: expected,
    );
  }
}

const ownerCode =
    'vs2.AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE.AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI';
const memberCode =
    'vd2.AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE.AwMDAwMDAwMDAwMDAwMDAw.fwUS6iuMxZv8Xy5dUYET0T4pmkwCs90atmlV7er7dIM';
const fixture =
    'VlNEMgIAAAAAAAAAAAAAAAAAAAAArTXrxqDw_pTNyimDTbJeEuUtnOPeTOefAfAx5oYWQc9bYEhmycvUQW8-nWAasEfwylbIjNYp2_HY_uABx6XBspEAzA19vdG_9EZwCkMqKZ7Yb9_qrX02Feu5GTvfvYOg0jz-yACQzvvL2NhLha7gfYGZWA_V68oi-e_7xiWmCN3F5YOvyQ5KfGD03zC2gROpGg1bxcNeam50_FsRIVTaolxChwiWntdr4hI-5jsnx37PkrwkiYfG8TX9VxCOoRXOzFgXam4c4w-l4RZt9y8dNgMDAwMDAwMDAwMDAwMDAwM061AuELhENYtCziha0eaFKCxrCNMmZt7MTl8M203r-Qnom2Jqp7lbkpUivMzHg2fTzAObmrbYPoDv2b19gRnukau6WvG8ni6hKvToSaFJjSm78jv5dWG-XSnxQKsR0CxHmowXfkjEANh1C9yHQGo6iUw-6MGwEsXio1fWDXi7-Z7cXzZyLvmMzq2RC259q5LRw9ChUzkyn8MVXOV3zLDRBFmmGmuONNRkdq-6b3l4ZtbuM5czvrN6uNdfYYoMXmr3iK6DMoeg6zZ45vC3DRyOxuR-cJvs4iiZK_mHzCIt1BzdByrTHeq4aIk2jiaDRd2TzEFM6B-tHkXeV7L-Rx1OvsgtiJmng8yB8F_PLPgigOVupqw4koiwHs9aiyV__zwxhpv9eh_e-el1abgAjVeohZTmGpG9ChRZQxMtLk1q4FC9IirVq3KIBGCXwqlKVfPW05HE9ekncZMQd9YUsxyDHTeI';

void main() {
  test('Rust VSD2 owner and member fixture and record binding', () async {
    final owner = await VaultKeys.derive(ownerCode);
    final member = await VaultKeys.derive(memberCode);
    final data = base64Url.decode(base64Url.normalize(fixture));
    expect((await owner.open(data, 2)).hosts.single.name, 'Test');
    expect(owner.devices.single.label, 'Office');
    expect(await owner.deviceCode(owner.devices.single.tag), memberCode);
    expect((await member.open(data, 2)).hosts.single.host, 'demo.invalid');
    expect(() => member.devices, code('ownerOnly'));
    final updated = await member.encrypt([demo], 3);
    expect(updated.take(453), data.take(453));
    expect((await owner.open(updated, 3)).hosts.single.host, 'demo.invalid');
    await expectLater(member.open(data, 3), code('auth'));
    final changed = Uint8List.fromList(data)..[200] ^= 1;
    await expectLater(member.open(changed, 2), code('auth'));
    await expectLater(member.encrypt([demo], 3), code('conflict'));
    await expectLater(member.open(data.sublist(0, 200), 2), code('invalid'));
  });

  test('Only canonical keys, scopes, tags and labels are accepted', () async {
    for (final bad in [
      ownerCode + '=',
      memberCode.replaceAll('AwMDAwMDAwMDAwMDAwMDAw', 'AAAAAAAAAAAAAAAAAAAAAA'),
      memberCode.replaceFirst('vd2.', 'vd2.somewhere.'),
      'vdh2.veyshell.tech.' + memberCode.substring(4),
      'vsh2.X.Y.' + ownerCode.substring(4),
    ]) {
      expect(() => recoveryHost(bad), throwsA(isA<LibraryError>()));
    }
    for (final invalid in ['', '   ', '☁' * 22, 'A\u202eB', 'Q\x00R']) {
      expect(() => deviceLabel(invalid), code('deviceLabel'));
    }
    final keys = await VaultKeys.derive(ownerCode);
    await expectLater(
      keys.replaceDevices(
        (hosts: [demo], secrets: null),
        2,
        List.generate(
          16,
          (i) => (tag: encodeKey(randomBytes(16)), label: '$i'),
        ),
      ),
      code('deviceLimit'),
    );
  });

  for (final private in [false, true]) {
    test(
      'Migrate, add two members, revoke one and preserve book (self-host $private)',
      () async {
        final server = _Server();
        HostLibrary device([Memory? m]) =>
            HostLibrary(local: m ?? Memory(), transport: server);
        final a = device();
        const host = 'sync.example.org:8443';
        final authority = private ? host : null;
        await a.load();
        await a.save(demo, const Credentials(password: 'test-secret'));
        final old = await a.createVault(
          share: true,
          setup: private ? '$host#' + encodeKey(randomBytes(32)) : null,
          approvedHost: authority,
        );
        await a.setSecrets(false);
        final owner = await a.prepareOwnerKey();
        expect(recoveryHost(owner), authority);
        await expectLater(a.enableDevices(ownerCode), code('ownerOnly'));
        await a.enableDevices(owner);
        expect(a.owner, isTrue);
        expect(a.managed, isTrue);
        expect(a.revision, 2);
        final stale = device();
        await stale.load();
        await expectLater(
          stale.joinVault(old, approvedHost: authority),
          code('missing'),
        );
        final one = await a.addDevice('Office');
        final two = await a.addDevice('Дома');
        expect(recoveryHost(one), authority);
        expect((await a.devices()).map((d) => d.label), ['Office', 'Дома']);
        expect(latin1.decode(server.data!), isNot(contains('Office')));
        expect(latin1.decode(server.data!), isNot(contains('test-secret')));
        await expectLater(a.addDevice('office'), code('deviceLabel'));
        final local = Memory();
        final b = device(local), c = device();
        await b.load();
        await c.load();
        if (private) await expectLater(b.joinVault(one), code('selfHost'));
        await b.joinVault(one, share: true, approvedHost: authority);
        await c.joinVault(two, share: true, approvedHost: authority);
        expect(await a.deviceCode(b.deviceTag!), one);
        expect((await b.credentials(demo.id)).password, 'test-secret');
        expect(b.owner, isFalse);
        final calls = server.calls;
        await expectLater(b.recoveryKey(), code('ownerOnly'));
        await expectLater(b.deleteVault(), code('ownerOnly'));
        await expectLater(b.devices(), code('ownerOnly'));
        await expectLater(b.addDevice('Other'), code('ownerOnly'));
        await expectLater(b.revokeDevice(c.deviceTag!), code('ownerOnly'));
        expect(server.calls, calls);
        await c.save(
          demo.copyWith(name: 'Latest'),
          const Credentials(password: 'remote-update'),
        );
        await c.push();
        server.conflict = true;
        await expectLater(a.revokeDevice(b.deviceTag!), code('conflict'));
        server.conflict = false;
        await a.revokeDevice(b.deviceTag!);
        expect((await a.devices()).single.label, 'Дома');
        await expectLater(a.deviceCode(b.deviceTag!), code('missing'));
        final revoked = await VaultKeys.derive(one);
        await expectLater(revoked.open(server.data!, server.n), code('auth'));
        await c.pull();
        expect(c.hosts.single.name, 'Latest');
        expect((await c.credentials(demo.id)).password, 'remote-update');
        await c.save(
          demo.copyWith(name: 'After'),
          const Credentials(password: 'post-revoke'),
        );
        await c.push();
        await a.pull();
        expect(a.hosts.single.name, 'After');
        b.watch(true);
        await b.syncNow();
        b.watch(false);
        expect(b.syncError?.code, 'revoked');
        expect(b.autoSync, isFalse);
        expect(b.hosts.single.name, 'Test');
        final restart = device(local);
        await restart.load();
        expect(restart.revoked, isTrue);
        expect(restart.autoSync, isFalse);
        await expectLater(restart.push(), code('revoked'));
        await restart.unlink();
        expect(restart.linked, isFalse);
        await expectLater(
          restart.joinVault(
            one,
            replaceDetached: true,
            approvedHost: authority,
          ),
          code('revoked'),
        );
        await a.deleteVault();
      },
    );
  }
  test(
    'Lost migration response can be recovered with the saved owner key',
    () async {
      final remote = _Server();
      final a = HostLibrary(local: Memory(), transport: remote);
      await a.load();
      await a.save(demo, const Credentials());
      await a.createVault();
      final owner = await a.prepareOwnerKey();
      remote.drop = true;
      await expectLater(a.enableDevices(owner), code('offline'));
      remote.drop = false;
      expect(remote.n, 2);
      await a.enableDevices(owner);
      expect(await a.recoveryKey(), owner);
      expect(remote.n, 2);
      expect(a.revision, 2);
    },
  );
}
