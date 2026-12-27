import 'dart:convert';
import 'dart:io';
import 'package:cryptography/cryptography.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';
import 'models.dart';
import 'vault.dart';
export 'models.dart' show LibraryError;

abstract interface class LocalStore {
  Future<Map<String, dynamic>?> read();
  Future<void> write(Map<String, dynamic> data);
}

// Only a random device key is stored in the OS key store. No fallback to a
// plaintext file, including on Linux when the keyring is locked or missing.
class DeviceStore implements LocalStore {
  static const _slot = 'tech.veyshell.local.v1';
  static const _storage = FlutterSecureStorage(
    iOptions: IOSOptions(
      accessibility: KeychainAccessibility.unlocked_this_device,
      synchronizable: false,
    ),
  );
  Future<File> file() async {
    final parent = await getApplicationSupportDirectory();
    await parent.create(recursive: true);
    return File(parent.path + '/profiles.v1');
  }

  Future<SecretKey> key(bool existing) async {
    var text = await _storage.read(key: _slot);
    if (text == null) {
      if (existing) throw const LibraryError('storage');
      text = encodeKey(randomBytes(32));
      await _storage.write(key: _slot, value: text);
      if (await _storage.read(key: _slot) != text)
        throw const LibraryError('storage');
    }
    return SecretKey(base64Url.decode(text + '='));
  }

  String? _last;
  // Keep the process lock across a remote request and its local commit.
  // Closing a second descriptor on Linux would drop the process lock.
  RandomAccessFile? _lease;
  Future<T> locked<T>(Future<T> Function(File) op) async {
    final f = await file();
    if (_lease != null) return op(f);
    final lk = await File(f.path + '.lock').open(mode: FileMode.append);
    try {
      await lk.lock();
      if (Platform.isLinux) _lease = lk;
      return await op(f);
    } finally {
      if (_lease == null) await lk.close();
    }
  }

  @override
  Future<Map<String, dynamic>?> read() => locked((f) async {
    if (!await f.exists()) {
      _last = null;
      return null;
    }
    if (await f.length() > 16 * maxBlob) throw const LibraryError('storage');
    final bytes = await f.readAsBytes();
    final clear = await unseal(bytes, await key(true), _slot);
    _last = encodeKey(bytes.take(24).toList());
    return jsonDecode(utf8.decode(clear)) as Map<String, dynamic>;
  });
  @override
  Future<void> write(Map<String, dynamic> data) => locked((f) async {
    final exists = await f.exists();
    final disk = exists
        ? encodeKey(await f.openRead(0, 24).expand((chunk) => chunk).toList())
        : null;
    if (_last != disk) throw const LibraryError('storage');
    final clear = utf8.encode(jsonEncode(data));
    if (clear.length + 40 > 16 * maxBlob) throw const LibraryError('tooLarge');
    final blob = await seal(clear, await key(exists), _slot);
    final tmp = File(f.path + '.' + encodeKey(randomBytes(12)));
    await tmp.create(exclusive: true);
    try {
      await tmp.writeAsBytes(blob, flush: true);
      await tmp.rename(f.path);
      _last = encodeKey(blob.take(24).toList());
    } finally {
      if (await tmp.exists()) await tmp.delete();
    }
  });
}

typedef _Entry = ({Host host, Credentials credentials});

class HostLibrary extends ChangeNotifier {
  final LocalStore _local;
  final VaultTransport _transport;
  HostLibrary({LocalStore? local, VaultTransport? transport})
    : _local = local ?? DeviceStore(),
      _transport = transport ?? SyncTransport();
  Map<String, _Entry> _entries = {};
  String? _code;
  String? _detachedId;
  int _lastRevision = 0;
  bool get canJoin => !linked && (_entries.isEmpty || _detachedId != null);
  int _revision = 0;
  bool _dirty = false, _busy = false, _ready = false;
  bool get dirty => _dirty;
  bool get linked => _code != null;
  int get revision => _revision;
  List<Host> get hosts => [for (final e in _entries.values) e.host];
  String newId() => encodeKey(randomBytes(16));

  Future<T> _run<T>(Future<T> Function() action, {bool init = false}) async {
    if (_busy) throw const LibraryError('busy');
    if (!init && !_ready) throw const LibraryError('storage');
    _busy = true;
    try {
      return await action();
    } on LibraryError {
      rethrow;
    } catch (_) {
      throw const LibraryError('storage');
    } finally {
      _busy = false;
    }
  }

  Future<void> load() => _run(() async {
    final data = await _local.read();
    final records = <String, _Entry>{};
    if (data != null) {
      if (data['schema'] != 1) throw const LibraryError('storage');
      for (final item in data['entries'] as List) {
        final h = Host.fromProfile(item).copyWith(fingerprint: item['pin']);
        if (records.containsKey(h.id)) throw const LibraryError('storage');
        records[h.id] = (
          host: h,
          credentials: Credentials(
            password: item['password'],
            privateKey: item['privateKey'],
            passphrase: item['passphrase'],
          ),
        );
      }
      validateHosts(records.values.map((e) => e.host).toList());
    }
    _entries = records;
    _code = data?['code'];
    _detachedId = data?['detachedId'];
    _lastRevision = data?['lastRevision'] ?? 0;
    _revision = data?['revision'] ?? 0;
    _dirty = data?['dirty'] ?? false;
    _ready = true;
    notifyListeners();
  }, init: true);

  Future<void> _commit(
    Map<String, _Entry> entries,
    String? code,
    int rev,
    bool changed, {
    String? detach,
  }) async {
    final previous = code != null ? null : detach ?? _detachedId;
    final floor = previous == null
        ? 0
        : detach == null
        ? _lastRevision
        : revision;
    validateHosts(entries.values.map((e) => e.host).toList());
    await _local.write({
      'schema': 1,
      'code': code,
      'detachedId': previous,
      'lastRevision': floor,
      'revision': rev,
      'dirty': changed,
      'entries': [
        for (final e in entries.values)
          {
            ...e.host.profile(),
            'pin': e.host.fingerprint,
            'password': e.credentials.password,
            'privateKey': e.credentials.privateKey,
            'passphrase': e.credentials.passphrase,
          },
      ],
    });
    _entries = entries;
    _code = code;
    _detachedId = previous;
    _lastRevision = floor;
    _revision = rev;
    _dirty = changed;
    notifyListeners();
  }

  Future<Credentials> credentials(String id) async =>
      _entries[id]?.credentials ?? const Credentials();
  Future<void> save(Host host, Credentials credentials) => _run(() async {
    final old = _entries[host.id];
    final same = old != null && old.host.sameEndpoint(host);
    final h = Host.fromProfile(
      host.profile(),
    ).copyWith(fingerprint: same ? old.host.fingerprint : null);
    final profileChanged =
        !same || old.host.name != host.name || old.host.group != host.group;
    final entry = (
      host: h,
      credentials: old != null && !same ? const Credentials() : credentials,
    );
    await _commit(
      {..._entries, h.id: entry},
      _code,
      revision,
      dirty || (linked && profileChanged),
    );
  });
  Future<void> remove(String id) =>
      _run(() => _commit({..._entries}..remove(id), _code, revision, linked));

  Future<void> pin(String id, String fingerprint) => _run(() async {
    final e = _entries[id];
    if (e == null ||
        fingerprint.isEmpty ||
        (e.host.fingerprint != null && e.host.fingerprint != fingerprint))
      throw const LibraryError('auth');
    await _commit(
      {
        ..._entries,
        id: (
          host: e.host.copyWith(fingerprint: fingerprint),
          credentials: e.credentials,
        ),
      },
      _code,
      revision,
      dirty,
    );
  });

  String get _linkedCode => _code ?? (throw const LibraryError('missing'));
  Future<String> recoveryKey() async => _linkedCode;
  Future<String> createVault() => _run(() async {
    if (linked) throw const LibraryError('conflict');
    final code = newRecoveryKey();
    final k = await VaultKeys.derive(code);
    final blob = await k.encrypt(hosts, 1);
    // Persist the only recovery key before starting the network write. A
    // lost reply is recoverable via pull, or retry create with the same id.
    await _commit(_entries, code, 0, true);
    await _transport.request(k, 'PUT', expected: 0, bytes: blob);
    await _commit(_entries, code, 1, false);
    return code;
  });

  Future<void> joinVault(String key, {bool replaceDetached = false}) =>
      _run(() async {
        if (!canJoin || (_entries.isNotEmpty && !replaceDetached))
          throw const LibraryError('notEmpty');
        await _download(key.trim());
      });

  Future<void> _download(String code) async {
    final keys = await VaultKeys.derive(code);
    if (!linked && _entries.isNotEmpty && keys.id != _detachedId) {
      throw const LibraryError('notEmpty');
    }
    final (rev, blob) = await _transport.request(keys, 'GET');
    if (rev < revision ||
        rev < 1 ||
        (keys.id == _detachedId && rev < _lastRevision))
      throw const LibraryError('conflict');
    final list = await keys.decrypt(blob, rev);
    final updated = <String, _Entry>{};
    for (final h in list) {
      final old = _entries[h.id];
      final trusted = old != null && old.host.sameEndpoint(h);
      updated[h.id] = (
        host: h.copyWith(fingerprint: trusted ? old.host.fingerprint : null),
        credentials: trusted ? old.credentials : const Credentials(),
      );
    }
    await _commit(updated, code, rev, false);
  }

  Future<void> pull({bool discardLocal = false}) => _run(() async {
    if (dirty && !discardLocal) throw const LibraryError('dirty');
    await _download(_linkedCode);
  });
  Future<void> push() => _run(() async {
    final keys = await VaultKeys.derive(_linkedCode);
    final bytes = await keys.encrypt(hosts, revision + 1);
    await _transport.request(keys, 'PUT', expected: revision, bytes: bytes);
    await _commit(_entries, _code, revision + 1, false);
  });
  Future<void> unlink() => _run(() async {
    final keys = await VaultKeys.derive(_linkedCode);
    await _commit(_entries, null, 0, false, detach: keys.id);
  });
  Future<void> deleteVault() => _run(() async {
    if (revision == 0) throw const LibraryError('conflict');
    await _transport.request(
      await VaultKeys.derive(_linkedCode),
      'DELETE',
      expected: revision,
    );
    await _commit(_entries, null, 0, false);
  });
}
