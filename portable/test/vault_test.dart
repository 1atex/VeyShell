import 'dart:convert';
import 'dart:typed_data';

import 'package:cryptography/cryptography.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/vault.dart';

class Memory implements LocalStore {
  Map<String, dynamic>? state;
  bool locked = false;
  @override
  Future<Map<String, dynamic>?> read() async => state;
  @override
  Future<void> write(Map<String, dynamic> data) async {
    if (locked) throw const LibraryError('storage');
    state = data;
  }
}

class Remote implements VaultTransport {
  int n = 0;
  Uint8List? data;
  bool drop = false;
  String? id;
  @override
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  }) async {
    if (id != null && keys.id != id) throw const LibraryError('missing');
    if (method == 'GET') {
      if (data == null) throw const LibraryError('missing');
      return (n, data!);
    }
    if (expected != n) throw const LibraryError('conflict');
    if (method == 'DELETE') {
      data = null;
      n = 0;
      id = null;
    } else {
      id = keys.id;
      n++;
      data = bytes;
    }
    if (drop) throw const LibraryError('offline');
    return (n, Uint8List(0));
  }
}

Matcher code(String code) =>
    throwsA(isA<LibraryError>().having((e) => e.code, 'code', code));
const demo = Host(
  id: 'a',
  name: 'Test',
  group: 'Lab',
  host: 'demo.invalid',
  user: 'demo',
);
const fake = Credentials(
  password: 'LOCAL_TEST_NOT_SYNCED',
  privateKey: 'local-only',
  passphrase: 'not-shared',
);
void main() {
  test(
    'Go and libsodium interoperability vector, corrupted data and revision substitution',
    () async {
      final keys = await VaultKeys.derive(
        'vs1.' + encodeKey(List.generate(32, (i) => i)),
      );
      expect((await Sha256().hash(utf8.encode(keys.id))).bytes, [
        206,
        229,
        250,
        142,
        80,
        37,
        38,
        95,
        26,
        124,
        143,
        242,
        231,
        203,
        32,
        28,
        216,
        67,
        73,
        150,
        238,
        197,
        56,
        226,
        118,
        57,
        138,
        148,
        40,
        160,
        168,
        7,
      ]);
      expect((await Sha256().hash(utf8.encode(keys.token))).bytes, [
        194,
        11,
        159,
        255,
        228,
        88,
        38,
        6,
        206,
        244,
        133,
        23,
        73,
        35,
        98,
        222,
        95,
        66,
        130,
        209,
        120,
        92,
        183,
        253,
        7,
        61,
        93,
        152,
        43,
        171,
        105,
        154,
      ]);
      const vector =
          'AAECAwQFBgcICQoLDA0ODxAREhMUFRYX6RHxty6GP6RSr6UZQuyiaBV9vQwowTUwf_ZdlQ8WLIO1c_Z_hWKtB5eO2I3U5mI3xJafVRbavSqWED6f2RlIZuoV4BbIEpFfKcazjIj8gOXLtCXLYgYfNARRst3J6oHahFPZEoggdMiE222ngpf9lJIp7ah5EoDdv71179a9MpjYf6vq3xRyYJy8A-QzraQwO_0';
      final bytes = base64Url.decode(base64Url.normalize(vector));
      expect((await keys.decrypt(bytes, 1)).single.host, 'server.example');
      await expectLater(keys.decrypt(bytes, 2), code('auth'));
      final other = await VaultKeys.derive(newRecoveryKey());
      await expectLater(other.decrypt(bytes, 1), code('auth'));
      for (final i in [0, 24, bytes.length - 1]) {
        final altered = Uint8List.fromList(bytes);
        altered[i] ^= 1;
        await expectLater(keys.decrypt(altered, 1), code('auth'));
      }
      expect(
        await keys.encrypt([demo], 1),
        isNot(orderedEquals(await keys.encrypt([demo], 1))),
      );
      await expectLater(VaultKeys.derive('password'), code('invalid'));
    },
  );
  late HostLibrary a, b;
  late Remote remote;
  late Memory local;
  setUp(() async {
    remote = Remote();
    local = Memory();
    a = HostLibrary(local: local, transport: remote);
    b = HostLibrary(local: Memory(), transport: remote);
    await a.load();
    await b.load();
    await a.save(demo, fake);
    await a.pin('a', 'fixture');
  });
  test(
    'two devices, local trust and credentials stay local, endpoint edit clears them',
    () async {
      final key = await a.createVault();
      expect(latin1.decode(remote.data!), isNot(contains('demo.invalid')));
      expect(
        demo.profile().keys,
        unorderedEquals(['id', 'name', 'group', 'host', 'user', 'port']),
      );
      await b.joinVault(key);
      expect(b.hosts.single.fingerprint, isNull);
      expect((await b.credentials('a')).password, isEmpty);
      await b.save(demo.copyWith(name: 'New'), const Credentials());
      await b.push();
      await a.pull();
      expect(a.hosts.single.fingerprint, 'fixture');
      expect((await a.credentials('a')).privateKey, 'local-only');
      await b.save(demo.copyWith(host: 'other.invalid'), const Credentials());
      await b.push();
      await a.pull();
      expect(a.hosts.single.fingerprint, isNull);
      expect((await a.credentials('a')).password, isEmpty);
      await a.deleteVault();
      expect(a.hosts, isNotEmpty);
      await expectLater(b.pull(), code('missing'));
    },
  );
  test('concurrent changes never silently override a newer book', () async {
    await b.joinVault(await a.createVault());
    final saved = remote.data;
    await a.save(demo.copyWith(group: 'QA'), fake);
    await a.push();
    await b.remove('a');
    await expectLater(b.push(), code('conflict'));
    await expectLater(b.pull(), code('dirty'));
    expect(b.hosts, isEmpty);
    await b.pull(discardLocal: true);
    expect(b.hosts.single.group, 'QA');
    remote.n = 1;
    remote.data = saved;
    await expectLater(b.pull(), code('conflict'));
    expect(b.revision, 2);
  });
  test(
    'opt-in shares encrypted logins only, opt-out cannot downgrade a vault',
    () async {
      const secret = Credentials(password: 'synthetic-0-code');
      await a.save(demo, secret);
      final key = await a.createVault(share: true);
      final keys = await VaultKeys.derive(key);
      expect(latin1.decode(remote.data!), isNot(contains(secret.password)));
      final copy = await keys.open(remote.data!, 1);
      expect(copy.hosts.single.fingerprint, isNull);
      expect(copy.secrets!['a']!.password, secret.password);
      await b.joinVault(key);
      expect(b.syncSecrets, isFalse);
      expect(b.remoteSecrets, isTrue);
      expect((await b.credentials('a')).empty, isTrue);
      await expectLater(b.push(force: true), code('secretsRequired'));
      await b.setSecrets(true);
      await expectLater(b.push(), code('conflict'));
      await b.pull(discardLocal: true);
      expect((await b.credentials('a')).password, secret.password);
      await b.setSecrets(false);
      await expectLater(b.push(), code('secretsRequired'));
      expect(remote.n, 1);
      expect((await b.credentials('a')).password, secret.password);
      await a.theme('amber', dark: false, russian: true);
      final restarted = HostLibrary(local: local, transport: remote);
      await restarted.load();
      expect(restarted.palette, 'amber');
      expect(restarted.dark, isFalse);
      expect(restarted.russian, isTrue);
      expect(restarted.autoSync, isTrue);
      expect(restarted.syncSecrets, isTrue);
      expect(restarted.remoteSecrets, isTrue);
      await expectLater(restarted.theme('other'), code('invalid'));
    },
  );

  test(
    'foreground poll: concurrent edits pause, resolution is revision bound',
    () async {
      await b.joinVault(await a.createVault());
      await a.save(demo.copyWith(name: 'Desktop'), fake);
      await b.save(demo.copyWith(name: 'Mobile'), const Credentials());
      await b.syncNow();
      expect(remote.n, 1);
      await a.push();
      b.watch(true);
      addTearDown(b.dispose);
      await b.syncNow();
      expect(b.syncConflict, isTrue);
      expect(b.hosts.single.name, 'Mobile');
      expect(remote.n, 2);
      await a.push();
      await expectLater(b.push(force: true), code('conflict'));
      expect(remote.n, 3);
      await b.push(force: true);
      expect(remote.n, 4);
      expect(b.syncConflict, isFalse);
      await a.pull();
      expect(a.hosts.single.name, 'Mobile');
      await b.setAuto(false);
      await b.remove('a');
      await b.syncNow();
      expect(remote.n, 4);
      await b.setAuto(true);
      await b.syncNow();
      expect(remote.n, 5);
      expect(b.dirty, isFalse);
    },
  );

  test('automatic pull does not discard local credentials or pins', () async {
    await b.joinVault(await a.createVault());
    await b.save(demo.copyWith(name: 'Renamed'), const Credentials());
    await b.push();
    a.watch(true);
    addTearDown(a.dispose);
    await a.syncNow();
    expect(a.revision, 2);
    expect(a.hosts.single.name, 'Renamed');
    expect(a.hosts.single.fingerprint, 'fixture');
    await b.remove('a');
    await b.push();
    await a.syncNow();
    expect(a.syncConflict, isTrue);
    expect((await a.credentials('a')).sameAs(fake), isTrue);
    await a.pull(discardLocal: true);
    expect(a.hosts, isEmpty);
    expect(a.syncConflict, isFalse);
  });

  testWidgets(
    'automatic sync resumes, debounces edits and pauses when hidden',
    (tester) async {
      await b.joinVault(await a.createVault());
      await b.save(demo.copyWith(name: 'Initial sync'), const Credentials());
      await b.push();
      a.watch(true);
      try {
        await tester.pump(Duration.zero);
        expect(a.hosts.single.name, 'Initial sync');
        await a.save(demo.copyWith(name: 'First'), fake);
        await tester.pump(const Duration(seconds: 1));
        await a.save(demo.copyWith(name: 'Second'), fake);
        await tester.pump(const Duration(seconds: 1));
        expect(remote.n, 2);
        await tester.pump(const Duration(seconds: 1));
        expect(remote.n, 3);
        await b.pull();
        expect(b.hosts.single.name, 'Second');
        await b.save(demo.copyWith(name: 'Periodic'), const Credentials());
        await b.push();
        await tester.pump(const Duration(seconds: 60));
        expect(a.hosts.single.name, 'Periodic');
        a.watch(false);
        await a.save(demo, fake);
        await tester.pump(const Duration(minutes: 2));
        expect(remote.n, 4);
        a.watch(true);
        await tester.pump(Duration.zero);
        expect(remote.n, 5);
      } finally {
        a.watch(false);
      }
    },
  );
  test('v1 metadata stays secret-free, malformed v2 is rejected', () async {
    final keys = await VaultKeys.derive(newRecoveryKey());
    expect((await keys.open(await keys.encrypt([demo], 1), 1)).secrets, isNull);
    for (final c in [
      fake,
      const Credentials(passphrase: 'orphan'),
      const Credentials(password: 'bad\x00value'),
      Credentials(password: 'x' * 2561),
    ]) {
      await expectLater(
        keys.encrypt([demo], 2, secrets: {'a': c}),
        code('secretFormat'),
      );
    }
    await expectLater(keys.encrypt([demo], 2, secrets: {}), code('invalid'));
  });
  test(
    'storage failure, duplicate names, lost create acknowledgement and recovery',
    () async {
      local.locked = true;
      await expectLater(a.remove('a'), code('storage'));
      expect(a.hosts.length, 1);
      local.locked = false;
      await expectLater(
        a.save(
          const Host(
            id: 'b',
            name: 'test',
            group: 'lab',
            host: 'd.invalid',
            user: 'u',
          ),
          fake,
        ),
        code('duplicate'),
      );
      remote.drop = true;
      await expectLater(a.createVault(), code('offline'));
      remote.drop = false;
      final restart = HostLibrary(local: local, transport: remote);
      await restart.load();
      expect(restart.linked, isTrue);
      await restart.pull(discardLocal: true);
      expect(restart.revision, 1);
      expect((await restart.credentials('a')).password, fake.password);
      await restart.unlink();
      expect(restart.hosts.length, 1);
      await expectLater(
        restart.joinVault(await a.recoveryKey()),
        code('notEmpty'),
      );
      final again = HostLibrary(local: local, transport: remote);
      await again.load();
      expect(again.canJoin, isTrue);
      await expectLater(again.recoveryKey(), code('missing'));
      await expectLater(
        again.joinVault(newRecoveryKey(), replaceDetached: true),
        code('notEmpty'),
      );
      final key = await a.recoveryKey();
      await again.joinVault(key, replaceDetached: true);
      expect((await again.credentials('a')).password, fake.password);
      final old = remote.data;
      await again.push();
      await again.unlink();
      remote.n = 1;
      remote.data = old;
      await expectLater(
        again.joinVault(key, replaceDetached: true),
        code('conflict'),
      );
      expect(again.linked, isFalse);
    },
  );
}
