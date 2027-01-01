import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:cryptography/cryptography.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';
import 'models.dart';
import 'routes.dart';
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
    try {
      _last = encodeKey(bytes.take(24).toList());
      return jsonDecode(utf8.decode(clear)) as Map<String, dynamic>;
    } finally {
      clear.fillRange(0, clear.length, 0);
    }
  });
  @override
  Future<void> write(Map<String, dynamic> data) => locked((f) async {
    final exists = await f.exists();
    final disk = exists
        ? encodeKey(await f.openRead(0, 24).expand((chunk) => chunk).toList())
        : null;
    if (_last != disk) throw const LibraryError('storage');
    final clear = utf8.encode(jsonEncode(data));
    final List<int> blob;
    try {
      if (clear.length + 40 > 16 * maxBlob)
        throw const LibraryError('tooLarge');
      blob = await seal(clear, await key(exists), _slot);
    } finally {
      clear.fillRange(0, clear.length, 0);
    }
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
  Map<String, RouteSpec> _routes = {};

  RouteSpec routeFor(Host host) {
    final actual = _entries[host.id]?.host;
    if (!_ready || actual == null || !actual.sameEndpoint(host)) {
      throw const LibraryError('staleEditor');
    }
    return _routes[host.id] ?? RouteSpec.direct;
  }

  /// Follow only previously verified jump profiles. Reject loops and changes
  /// before any network call. The last entry is the final SSH destination.
  List<({Host host, RouteSpec route, Credentials login})> routeChain(
    Host host, {
    RouteSpec? replacing,
  }) {
    final hops = <({Host host, RouteSpec route, Credentials login})>[];
    final seen = <String>{};
    var h = host;
    while (true) {
      if (!seen.add(h.id) || seen.length > 6)
        throw const LibraryError('routeLoop');
      final stored = routeFor(h);
      final route = hops.isEmpty ? replacing ?? stored : stored;
      if (!route.valid) throw const LibraryError('route');
      final login = _entries[h.id]!.credentials;
      if (hops.isNotEmpty && login.empty) throw const LibraryError('jumpLogin');
      hops.add((host: h, route: route, login: login));
      if (route.kind != RouteKind.jump) return hops.reversed.toList();
      final next = _entries[route.jumpId]?.host;
      if (next == null || !route.matches(next))
        throw const LibraryError('route');
      h = next;
    }
  }

  Future<void> saveRoute(
    Host host,
    RouteSpec value, {
    required RouteSpec expected,
  }) => _run(() async {
    if (!identical(_entries[host.id]?.host, host) ||
        !identical(routeFor(host), expected)) {
      throw const LibraryError('staleEditor');
    }
    routeChain(host, replacing: value);
    final next = {..._routes, host.id: value};
    if (value.kind == RouteKind.direct) next.remove(host.id);
    await _commit(_entries, _code, revision, dirty, routes: next);
  });
  String? _code;
  String? _preparedOwner;
  bool _revoked = false;
  String? _detachedId;
  int _lastRevision = 0;
  bool get canJoin => !linked && (_entries.isEmpty || _detachedId != null);
  int _revision = 0;
  bool _dirty = false, _busy = false, _ready = false;
  bool get dirty => _dirty;
  bool get linked => _code != null;
  bool get managed => _code != null && isManagedKey(_code!);
  bool get owner => _code != null && isOwnerKey(_code!);
  String? get deviceTag => _code != null ? memberTag(_code!) : null;
  bool get revoked => _revoked;
  String? get selfHost => _code == null ? null : recoveryHost(_code!);
  int get revision => _revision;
  String _palette = 'mint';
  String get palette => _palette;
  String _appearance = 'dark';
  String get appearance => _appearance;
  bool get dark => appearance == 'dark';
  bool _compact = false;
  bool get compact => _compact;
  int _terminalFont = 14;
  int get terminalFont => _terminalFont;
  String _terminalPalette = 'match';
  String get terminalPalette => _terminalPalette;
  static const appearances = ['system', 'light', 'dark'];
  static const terminalPalettes = ['match', 'carbon', 'solar', 'paper'];
  bool? _russian;
  bool? get russian => _russian;
  static const palettes = [
    'mint',
    'ocean',
    'violet',
    'amber',
    'rose',
    'graphite',
  ];
  bool _autoSync = false, _syncSecrets = false, _remoteSecrets = false;
  bool _autoBusy = false, _foreground = false, _secretReview = false;
  int _generation = 0;
  int? _against;
  LibraryError? _syncError;
  Timer? _timer;
  bool get autoSync => _autoSync;
  bool get syncSecrets => _syncSecrets;
  bool get remoteSecrets => _remoteSecrets;
  bool get autoBusy => _autoBusy;
  bool get syncConflict => _against != null;
  LibraryError? get syncError => _syncError;
  bool get _watching => _ready && linked && autoSync && _foreground;

  void watch(bool foreground) {
    _foreground = foreground;
    _schedule(immediate: true);
  }

  void _schedule({bool immediate = false, bool periodic = false}) {
    _timer?.cancel();
    _timer = null;
    if (!_watching || syncConflict) return;
    _timer = Timer(
      immediate
          ? Duration.zero
          : periodic
          ? const Duration(seconds: 60)
          : const Duration(seconds: 2),
      () {
        _timer = null;
        unawaited(syncNow());
      },
    );
  }

  @override
  void dispose() {
    watch(false);
    super.dispose();
  }

  List<Host> get hosts => [for (final e in _entries.values) e.host];
  String newId() => encodeKey(randomBytes(16));

  Future<T> _run<T>(Future<T> Function() action, {bool init = false}) async {
    if (_busy) throw const LibraryError('busy');
    if (!init && !_ready) throw const LibraryError('storage');
    _busy = true;
    try {
      return await action();
    } on LibraryError catch (error) {
      if (error.code == 'revoked' && deviceTag != null && !revoked) {
        await _stopRevoked();
      }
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
    final routes = <String, RouteSpec>{};
    if (data != null) {
      if (data['schema'] != 1) throw const LibraryError('storage');
      for (final item in data['entries'] as List) {
        final h = Host.fromProfile(item).copyWith(fingerprint: item['pin']);
        if (item['localRoute'] != null) {
          routes[h.id] = RouteSpec.fromLocal(item['localRoute']);
        }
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
    final storedCode = data?['code'] as String?;
    if (storedCode != null) recoveryHost(storedCode);
    _entries = records;
    _routes = routes;
    _code = storedCode;
    _preparedOwner = null;
    _revoked = deviceTag != null && data?['revoked'] == true;
    _detachedId = data?['detachedId'];
    _lastRevision = data?['lastRevision'] ?? 0;
    _revision = data?['revision'] ?? 0;
    _dirty = data?['dirty'] ?? false;
    _appearance = appearances.contains(data?['appearance'])
        ? data!['appearance']
        : data?['dark'] == false
        ? 'light'
        : 'dark';
    _compact = data?['compact'] == true;
    final size = data?['terminalFont'];
    _terminalFont = size is int && size >= 11 && size <= 22 ? size : 14;
    _terminalPalette = terminalPalettes.contains(data?['terminalPalette'])
        ? data!['terminalPalette']
        : 'match';
    _russian = data?['russian'] as bool?;
    _palette = palettes.contains(data?['palette']) ? data!['palette'] : 'mint';
    _autoSync = linked && !revoked && data?['autoSync'] == true;
    _syncSecrets = linked && data?['syncSecrets'] == true;
    _remoteSecrets = linked && data?['remoteSecrets'] == true;
    _secretReview = linked && data?['secretReview'] == true;
    _generation++;
    _against = null;
    _syncError = revoked ? const LibraryError('revoked') : null;
    _ready = true;
    _schedule(immediate: true);
    notifyListeners();
  }, init: true);

  Future<void> _commit(
    Map<String, _Entry> entries,
    String? code,
    int rev,
    bool changed, {
    String? detach,
    int? detachRevision,
    String? color,
    String? appearance,
    bool? compact,
    int? terminalFont,
    String? terminalPalette,
    bool? russian,
    bool? automatic,
    bool? share,
    bool? hasSecrets,
    bool? pending,
    bool? accessLost,
    bool reset = false,
    bool schedule = false,
    Map<String, RouteSpec>? routes,
  }) async {
    final nextRoutes = <String, RouteSpec>{
      for (final item in (routes ?? _routes).entries)
        if (entries.containsKey(item.key))
          item.key:
              _entries[item.key]?.host.sameEndpoint(entries[item.key]!.host) ==
                  true
              ? item.value
              : RouteSpec.stale,
    };
    final previous = code != null ? null : detach ?? _detachedId;
    final disconnected =
        code != null && code == _code && (accessLost ?? revoked);
    final floor = previous == null
        ? 0
        : detach == null
        ? _lastRevision
        : detachRevision ?? revision;
    validateHosts(entries.values.map((e) => e.host).toList());
    final settings = (
      palette: color ?? palette,
      appearance: appearance ?? _appearance,
      compact: compact ?? _compact,
      terminalFont: terminalFont ?? _terminalFont,
      terminalPalette: terminalPalette ?? _terminalPalette,
      russian: russian ?? _russian,
      auto: code != null && !disconnected && (automatic ?? autoSync),
      secrets: code != null && (share ?? syncSecrets),
      remote: code != null && (hasSecrets ?? remoteSecrets),
      pending: code != null && (pending ?? _secretReview),
    );
    await _local.write({
      'schema': 1,
      'palette': settings.palette,
      'dark': settings.appearance == 'dark',
      'appearance': settings.appearance,
      'compact': settings.compact,
      'terminalFont': settings.terminalFont,
      'terminalPalette': settings.terminalPalette,
      'russian': settings.russian,
      'autoSync': settings.auto,
      'revoked': disconnected,
      'syncSecrets': settings.secrets,
      'remoteSecrets': settings.remote,
      'secretReview': settings.pending,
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
            if (nextRoutes[e.host.id] case final route?)
              'localRoute': route.localFields(),
          },
      ],
    });
    _entries = entries;
    _routes = nextRoutes;
    _generation++;
    _palette = settings.palette;
    _appearance = settings.appearance;
    _compact = settings.compact;
    _terminalFont = settings.terminalFont;
    _terminalPalette = settings.terminalPalette;
    _russian = settings.russian;
    _autoSync = settings.auto;
    _syncSecrets = settings.secrets;
    _remoteSecrets = settings.remote;
    _secretReview = settings.pending;
    if (reset || code == null) {
      _against = null;
      _syncError = null;
    }
    if (_code != code) _preparedOwner = null;
    _revoked = disconnected;
    if (_revoked) _syncError = const LibraryError('revoked');
    _code = code;
    _detachedId = previous;
    _lastRevision = floor;
    _revision = rev;
    _dirty = changed;
    if (schedule || !_watching) _schedule();
    notifyListeners();
  }

  Future<Credentials> credentials(String id) async =>
      _entries[id]?.credentials ?? const Credentials();
  Future<void> save(Host host, Credentials credentials, {Host? expected}) =>
      _run(() async {
        final old = _entries[host.id];
        if (expected != null && !identical(old?.host, expected)) {
          throw const LibraryError('staleEditor');
        }
        final same = old != null && old.host.sameEndpoint(host);
        final h = Host.fromProfile(
          host.profile(),
        ).copyWith(fingerprint: same ? old.host.fingerprint : null);
        final profileChanged =
            !same ||
            old.host.name != host.name ||
            old.host.group != host.group ||
            (syncSecrets && !old.credentials.sameAs(credentials));
        final entry = (
          host: h,
          credentials: old != null && !same ? const Credentials() : credentials,
        );
        await _commit(
          {..._entries, h.id: entry},
          _code,
          revision,
          dirty || (linked && profileChanged),
          schedule: profileChanged,
        );
      });
  Future<void> remove(String id, {Host? expected}) => _run(() {
    if (expected != null && !identical(_entries[id]?.host, expected)) {
      throw const LibraryError('staleEditor');
    }
    return _commit(
      {..._entries}..remove(id),
      _code,
      revision,
      linked,
      schedule: true,
    );
  });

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
  Future<String> recoveryKey() async {
    if (deviceTag != null) throw const LibraryError('ownerOnly');
    return _linkedCode;
  }

  Future<void> _stopRevoked() async {
    _autoSync = false;
    _revoked = true;
    _against = null;
    _syncError = const LibraryError('revoked');
    _schedule();
    await _commit(_entries, _code, revision, dirty);
  }

  Future<String> prepareOwnerKey() => _run(() async {
    if (managed || !linked || revision < 1)
      throw const LibraryError('ownerOnly');
    final old = await VaultKeys.derive(_linkedCode);
    return _preparedOwner ??= old.newOwnerKey();
  });

  // The user saves the newly generated owner key *before* this call.
  // Re-read the remote book instead of publishing local, possibly unsent
  // edits. This also preserves secrets omitted on this device.
  Future<void> enableDevices(String ownerKey) => _run(() async {
    if (autoBusy) throw const LibraryError('busy');
    if (managed || ownerKey != _preparedOwner)
      throw const LibraryError('ownerOnly');
    if (syncConflict || revision < 1) throw const LibraryError('conflict');
    final old = await VaultKeys.derive(_linkedCode);
    final next = await VaultKeys.derive(ownerKey);
    final migration = next.migrationFrom(old);
    late final (int, VaultSnapshot) remote;
    try {
      remote = await _read(old);
    } on LibraryError catch (error) {
      if (error.code != 'missing') rethrow;
      // Lost PUT acknowledgement: prove that the prepared key opens the
      // migrated book before replacing the local credential. Never retry PUT.
      final (rev, snapshot) = await _read(next);
      if (rev != revision + 1) throw const LibraryError('conflict');
      await _commit(
        _entries,
        ownerKey,
        rev,
        dirty,
        reset: true,
        schedule: true,
        hasSecrets: snapshot.secrets != null,
      );
      return;
    }
    final (rev, snapshot) = remote;
    if (rev != revision) _conflict(rev);
    final body = await next.replaceDevices(snapshot, rev + 1, []);
    await _transport.request(migration, 'PUT', expected: rev, bytes: body);
    await _commit(
      _entries,
      ownerKey,
      rev + 1,
      dirty,
      reset: true,
      schedule: true,
      hasSecrets: snapshot.secrets != null,
    );
  });

  Future<(VaultKeys, int, VaultSnapshot)> _deviceState() async {
    if (!owner) throw const LibraryError('ownerOnly');
    if (autoBusy) throw const LibraryError('busy');
    final keys = await VaultKeys.derive(_linkedCode);
    final (rev, snapshot) = await _read(keys);
    return (keys, rev, snapshot);
  }

  Future<List<DeviceEntry>> devices() => _run(() async {
    final (keys, _, _) = await _deviceState();
    return keys.devices;
  });

  Future<String> deviceCode(String tag) => _run(() async {
    final (keys, _, _) = await _deviceState();
    return keys.deviceCode(tag);
  });

  Future<String> addDevice(String label) => _run(() async {
    final (keys, rev, snapshot) = await _deviceState();
    final name = deviceLabel(label);
    if (keys.devices.length >= 15) throw const LibraryError('deviceLimit');
    if (keys.devices.any((d) => d.label.toLowerCase() == name.toLowerCase())) {
      throw const LibraryError('deviceLabel');
    }
    final tag = newId();
    await _changeDevices(keys, rev, snapshot, [
      ...keys.devices,
      (tag: tag, label: name),
    ]);
    return keys.deviceCode(tag);
  });

  Future<void> revokeDevice(String tag) => _run(() async {
    final (keys, rev, snapshot) = await _deviceState();
    final remaining = keys.devices.where((d) => d.tag != tag).toList();
    if (remaining.length == keys.devices.length)
      throw const LibraryError('missing');
    await _changeDevices(keys, rev, snapshot, remaining);
  });

  Future<void> _changeDevices(
    VaultKeys keys,
    int rev,
    VaultSnapshot snapshot,
    List<DeviceEntry> list,
  ) async {
    // A revoke should still work when local edits conflict with the book:
    // change only the ACL of the latest authenticated revision, use CAS, and
    // leave the local revision behind until the book has actually been merged.
    final bytes = await keys.replaceDevices(snapshot, rev + 1, list);
    await _transport.request(keys, 'PUT', expected: rev, bytes: bytes);
    if (rev == revision && !syncConflict) {
      await _commit(
        _entries,
        _code,
        rev + 1,
        dirty,
        reset: true,
        hasSecrets: snapshot.secrets != null,
        schedule: true,
      );
    } else {
      if (dirty || syncConflict) {
        _against = rev + 1;
        _syncError = const LibraryError('conflict');
        notifyListeners();
      }
      _schedule(immediate: true);
    }
  }

  Future<void> theme(
    String value, {
    bool? dark,
    bool? russian,
    String? appearance,
    bool? compact,
    int? terminalFont,
    String? terminalPalette,
  }) => _run(() async {
    if (!palettes.contains(value) ||
        appearance != null && !appearances.contains(appearance) ||
        terminalFont != null && (terminalFont < 11 || terminalFont > 22) ||
        terminalPalette != null &&
            !terminalPalettes.contains(terminalPalette)) {
      throw const LibraryError('invalid');
    }
    await _commit(
      _entries,
      _code,
      revision,
      dirty,
      color: value,
      appearance:
          appearance ??
          (dark == null
              ? null
              : dark
              ? 'dark'
              : 'light'),
      compact: compact,
      terminalFont: terminalFont,
      terminalPalette: terminalPalette,
      russian: russian,
    );
  });

  Future<void> setAuto(bool enabled) => _run(() async {
    if (!linked) throw const LibraryError('missing');
    await _commit(
      _entries,
      _code,
      revision,
      dirty,
      automatic: enabled,
      accessLost: enabled ? false : null,
      reset: revoked && enabled,
      schedule: true,
    );
  });

  Future<void> setSecrets(bool enabled) => _run(() async {
    if (!linked) throw const LibraryError('missing');
    if (enabled == syncSecrets) return;
    // Never push empty local credentials over a v2 vault on first opt-in.
    await _commit(
      _entries,
      _code,
      revision,
      dirty || (enabled && !remoteSecrets),
      share: enabled,
      pending: enabled && remoteSecrets,
      schedule: true,
      reset: true,
    );
  });

  Map<String, Credentials> get _credentials =>
      _entries.map((id, e) => MapEntry(id, e.credentials));

  Future<String> createVault({
    bool share = false,
    String? setup,
    String? approvedHost,
  }) => _run(() async {
    if (linked) throw const LibraryError('conflict');
    final private = setup == null ? null : parseSetup(setup);
    if (private?.authority != approvedHost)
      throw const LibraryError('selfHost');
    final code = private == null
        ? newRecoveryKey()
        : 'vsh1.$approvedHost.' + encodeKey(randomBytes(32));
    final k = await VaultKeys.derive(code);
    final blob = await k.encrypt(
      hosts,
      1,
      secrets: share ? _credentials : null,
    );
    // Persist the only recovery key before starting the network write.
    final previous = _detachedId;
    final previousRevision = _lastRevision;
    await _commit(
      _entries,
      code,
      0,
      true,
      automatic: true,
      share: share,
      hasSecrets: false,
      reset: true,
    );
    try {
      await _transport.request(
        k,
        'PUT',
        expected: 0,
        bytes: blob,
        creationToken: private?.token,
      );
      await _commit(_entries, code, 1, false, hasSecrets: share);
    } on LibraryError catch (err) {
      // These responses explicitly reject the creation. On ambiguous failures,
      // keep the recovery key so a completed PUT can still be fetched.
      if (private != null &&
          const {'selfHost', 'rateLimit', 'tooLarge'}.contains(err.code)) {
        await _commit(
          _entries,
          null,
          0,
          false,
          detach: previous,
          detachRevision: previousRevision,
        );
      }
      rethrow;
    } finally {
      _schedule(periodic: true);
    }
    return code;
  });

  Future<void> joinVault(
    String key, {
    bool replaceDetached = false,
    bool share = false,
    String? approvedHost,
  }) => _run(() async {
    if (!canJoin || (_entries.isNotEmpty && !replaceDetached))
      throw const LibraryError('notEmpty');
    final code = key.trim();
    if (recoveryHost(code) != approvedHost)
      throw const LibraryError('selfHost');
    final keys = await VaultKeys.derive(code);
    if (_entries.isNotEmpty && keys.id != _detachedId) {
      throw const LibraryError('notEmpty');
    }
    final (rev, snapshot) = await _read(keys);
    await _accept(code, rev, snapshot, share: share, joining: true);
  });

  Future<(int, VaultSnapshot)> _read(VaultKeys keys) async {
    final (rev, blob) = await _transport.request(keys, 'GET');
    if (rev < revision ||
        rev < 1 ||
        (keys.id == _detachedId && rev < _lastRevision)) {
      throw const LibraryError('conflict');
    }
    final snapshot = await keys.open(blob, rev);
    if (remoteSecrets && snapshot.secrets == null)
      throw const LibraryError('invalid');
    return (rev, snapshot);
  }

  Never _conflict(int rev) {
    _against = rev;
    _syncError = const LibraryError('conflict');
    _schedule();
    notifyListeners();
    throw _syncError!;
  }

  Future<void> _accept(
    String code,
    int rev,
    VaultSnapshot snapshot, {
    required bool share,
    bool joining = false,
    bool automatic = false,
  }) async {
    final updated = <String, _Entry>{};
    for (final h in snapshot.hosts) {
      final old = _entries[h.id];
      final trusted = old != null && old.host.sameEndpoint(h);
      final received = share ? (snapshot.secrets?[h.id]) : null;
      updated[h.id] = (
        host: h.copyWith(fingerprint: trusted ? old.host.fingerprint : null),
        credentials:
            received ?? (trusted ? old.credentials : const Credentials()),
      );
    }
    if (automatic) {
      for (final e in _entries.values) {
        final next = updated[e.host.id];
        if (!e.credentials.empty &&
            (next == null ||
                !next.host.sameEndpoint(e.host) ||
                !e.credentials.sameAs(next.credentials))) {
          _conflict(rev);
        }
      }
    }
    await _commit(
      updated,
      code,
      rev,
      false,
      automatic: joining ? true : autoSync,
      share: share,
      hasSecrets: snapshot.secrets != null,
      accessLost: false,
      pending: false,
      reset: true,
    );
    if (!automatic) _schedule(periodic: true);
  }

  Future<void> pull({bool discardLocal = false}) => _run(() async {
    if (autoBusy) throw const LibraryError('busy');
    if (dirty && !discardLocal) throw const LibraryError('dirty');
    final keys = await VaultKeys.derive(_linkedCode);
    final (rev, snapshot) = await _read(keys);
    if (_against != null && rev != _against) _conflict(rev);
    await _accept(_linkedCode, rev, snapshot, share: syncSecrets);
  });

  Future<void> push({bool force = false}) => _run(() async {
    if (autoBusy) throw const LibraryError('busy');
    final keys = await VaultKeys.derive(_linkedCode);
    var expected = revision;
    if (revision > 0 || syncConflict || keys.selfHost != null) {
      final (rev, snapshot) = await _read(keys);
      if (snapshot.secrets != null && !syncSecrets) {
        throw const LibraryError('secretsRequired');
      }
      if ((rev != revision || _secretReview || syncConflict) &&
          (!force || rev != _against))
        _conflict(rev);
      expected = rev;
    }
    final bytes = await keys.encrypt(
      hosts,
      expected + 1,
      secrets: syncSecrets ? _credentials : null,
    );
    await _transport.request(keys, 'PUT', expected: expected, bytes: bytes);
    await _commit(
      _entries,
      _code,
      expected + 1,
      false,
      hasSecrets: syncSecrets,
      accessLost: false,
      pending: false,
      reset: true,
    );
    _schedule(periodic: true);
  });

  // Poll without locking local edits. Discard a stale GET and retain changes
  // made while a conditional PUT was in flight for the next revision.
  Future<void> syncNow() async {
    if (!_watching || syncConflict) return;
    if (_busy || autoBusy) {
      _schedule();
      return;
    }
    final code = _linkedCode;
    final start = _generation;
    final expected = revision;
    final share = syncSecrets;
    bool stale() => _busy || !_watching || start != _generation;
    _autoBusy = true;
    notifyListeners();
    try {
      final keys = await VaultKeys.derive(code);
      if (stale()) return;
      // The setup token is never saved or replayed. A lost initial response
      // can only be resolved by checking for the existing encrypted vault.
      if (expected > 0 || keys.selfHost != null) {
        final (rev, snapshot) = await _read(keys);
        if (stale()) return;
        if (rev != expected || _secretReview) {
          if (dirty) _conflict(rev);
          await _run(
            () => _accept(code, rev, snapshot, share: share, automatic: true),
          );
          return;
        }
        if (!dirty) {
          _syncError = null;
          return;
        }
        if (snapshot.secrets != null && !share) {
          throw const LibraryError('secretsRequired');
        }
      }
      final bytes = await keys.encrypt(
        hosts,
        expected + 1,
        secrets: share ? _credentials : null,
      );
      if (stale()) return;
      await _transport.request(keys, 'PUT', expected: expected, bytes: bytes);
      if (_busy || _code != code || expected != revision) return;
      await _run(
        () => _commit(
          _entries,
          code,
          expected + 1,
          _generation != start && dirty,
          hasSecrets: share,
          reset: true,
        ),
      );
    } catch (e) {
      if (_code != code || start != _generation) return;
      _syncError = e is LibraryError ? e : const LibraryError('offline');
      if (_syncError?.code == 'revoked' && deviceTag != null && !_busy) {
        try {
          await _run(_stopRevoked);
        } catch (_) {
          _syncError = const LibraryError('storage');
        }
        return;
      }
      if (_syncError?.code == 'conflict' && _against == null) {
        // A competing PUT (or a lost first reply) needs a fresh authenticated
        // revision before the user may choose which copy wins.
        try {
          final (rev, _) = await _read(await VaultKeys.derive(code));
          if (!stale()) _against = rev;
        } catch (_) {
          // Unavailable/rolled-back storage: retry without forcing a write.
        }
      }
    } finally {
      _autoBusy = false;
      if (_timer == null) _schedule(periodic: true);
      notifyListeners();
    }
  }

  Future<void> unlink() => _run(() async {
    if (autoBusy) throw const LibraryError('busy');
    final keys = await VaultKeys.derive(_linkedCode);
    await _commit(_entries, null, 0, false, detach: keys.id);
  });
  Future<void> deleteVault() => _run(() async {
    if (deviceTag != null) throw const LibraryError('ownerOnly');
    if (autoBusy) throw const LibraryError('busy');
    if (revision == 0) throw const LibraryError('conflict');
    await _transport.request(
      await VaultKeys.derive(_linkedCode),
      'DELETE',
      expected: revision,
    );
    await _commit(_entries, null, 0, false);
  });
}
