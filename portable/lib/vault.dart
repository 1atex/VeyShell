import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'package:dartssh2/dartssh2.dart' show SSHKeyPair;
import 'models.dart';

part 'devices.dart';

const maxBlob = 1 << 20;
const _domain = 'VeyShell sync v1';
final _rng = Random.secure();
Uint8List randomBytes(int n) =>
    Uint8List.fromList(List.generate(n, (_) => _rng.nextInt(256)));
String encodeKey(List<int> bytes) =>
    base64Url.encode(bytes).replaceAll('=', '');
String newRecoveryKey() => 'vs1.' + encodeKey(randomBytes(32));

// The only allowed destination is a canonical DNS authority. In particular,
// never parse the setup code as a URL; its secret is not a URI component.
const _hostError = LibraryError('selfHost');
final _label = RegExp(r'^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$');
final _encoded32 = RegExp(r'^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]$');

String _authority(String input) {
  if (input.length > 126 || input.codeUnits.any((c) => c > 127)) {
    throw _hostError;
  }
  final parts = input.toLowerCase().split(':');
  final host = parts.first;
  final labels = host.split('.');
  if (host == 'veyshell.tech' ||
      host.length > 120 ||
      labels.length < 2 ||
      labels.any((label) => !_label.hasMatch(label)) ||
      !labels.last.contains(RegExp('[a-z]'))) {
    throw _hostError;
  }
  if (parts.length == 1) return host;
  final port = parts.last;
  if (parts.length != 2 ||
      !RegExp(r'^[1-9][0-9]{0,4}$').hasMatch(port) ||
      int.parse(port) > 65535) {
    throw _hostError;
  }
  return port == '443' ? host : '$host:$port';
}

class VaultSetup {
  final String authority, token;
  const VaultSetup._(this.authority, this.token);
}

VaultSetup parseSetup(String input) {
  var code = input.trim();
  if (code.startsWith('https://')) code = code.substring(8);
  if (code.length > 170) throw _hostError;
  final parts = code.split('#');
  if (parts.length != 2 || !_encoded32.hasMatch(parts.last)) throw _hostError;
  return VaultSetup._(_authority(parts.first), parts.last);
}

// null always means a valid legacy cloud key. A malformed private key must
// fail closed, never retry against the cloud.
String? recoveryHost(String code) {
  if (isManagedKey(code)) return _parseManaged(code).host;
  if (code.length == 47 &&
      code.startsWith('vs1.') &&
      _encoded32.hasMatch(code.substring(4)))
    return null;
  if (!code.startsWith('vsh1.') || code.length > 175 || code.length < 52) {
    throw const LibraryError('invalid');
  }
  final separator = code.lastIndexOf('.');
  if (separator <= 5 || !_encoded32.hasMatch(code.substring(separator + 1))) {
    throw const LibraryError('invalid');
  }
  final host = code.substring(5, separator);
  if (_authority(host) != host) throw _hostError;
  return host;
}

final _cipher = Xchacha20.poly1305Aead();

Future<Uint8List> seal(List<int> data, SecretKey key, String aad) async {
  final box = await _cipher.encrypt(
    data,
    secretKey: key,
    nonce: randomBytes(24),
    aad: utf8.encode(aad),
  );
  return Uint8List.fromList(box.concatenation());
}

Future<List<int>> unseal(List<int> blob, SecretKey key, String aad) async {
  if (blob.length < 40) throw const LibraryError('invalid');
  try {
    return await _cipher.decrypt(
      SecretBox.fromConcatenation(blob, nonceLength: 24, macLength: 16),
      secretKey: key,
      aad: utf8.encode(aad),
    );
  } on SecretBoxAuthenticationError {
    throw const LibraryError('auth');
  }
}

typedef VaultSnapshot = ({List<Host> hosts, Map<String, Credentials>? secrets});

const _openSshLabel = 'OPENSSH PRIVATE KEY';

void checkSecrets(List<Host> hosts, Map<String, Credentials> secrets) {
  final accounts = <(String, int, String), Credentials>{};
  if (secrets.length != hosts.length) throw const LibraryError('invalid');
  for (final h in hosts) {
    final c = secrets[h.id] ?? (throw const LibraryError('invalid'));
    if (c.fields().values.any((text) => text.contains('\x00')) ||
        utf8.encode(c.password).length > 2560 ||
        utf8.encode(c.passphrase).length > 2560 ||
        utf8.encode(c.privateKey).length > 65536 ||
        (c.privateKey.isEmpty && c.passphrase.isNotEmpty) ||
        (c.privateKey.isNotEmpty &&
            (!c.privateKey.trim().startsWith(
                  '-----BEGIN $_openSshLabel-----',
                ) ||
                !c.privateKey.trim().endsWith(
                  '-----END $_openSshLabel-----',
                )))) {
      throw const LibraryError('secretFormat');
    }
    final account = (h.host.toLowerCase(), h.port, h.user);
    if (c.privateKey.isNotEmpty) {
      try {
        if (!SSHKeyPair.isEncryptedPem(c.privateKey) &&
            c.passphrase.isNotEmpty) {
          throw const LibraryError('secretFormat');
        }
      } catch (_) {
        throw const LibraryError('secretFormat');
      }
    }
    if (!(accounts[account] ?? c).sameAs(c))
      throw const LibraryError('secretAlias');
    accounts[account] = c;
  }
}

class VaultKeys {
  final String id, token;
  final String? selfHost;
  final _DeviceKeys? _device;
  final bool migrating;
  bool get managed => _device != null;
  bool get owner => _device?.owner ?? false;
  String? get deviceTag => owner ? null : _device?.tag;
  Uri get uri => Uri.https(
    selfHost ?? 'veyshell.tech',
    '/sync/${managed ? "v2" : "v1"}/vault/$id',
  );
  final SecretKey _content;
  VaultKeys._(
    this.id,
    this.token,
    this._content,
    this.selfHost, {
    _DeviceKeys? device,
    this.migrating = false,
  }) : _device = device;
  static Future<VaultKeys> derive(String code) async {
    if (isManagedKey(code)) {
      final parsed = _parseManaged(code);
      final device = _DeviceKeys(parsed);
      final bearer = await device.bearer();
      return VaultKeys._(
        parsed.id,
        bearer,
        device.seed,
        parsed.host,
        device: device,
      );
    }
    final host = recoveryHost(code);
    final raw = base64Url.decode(code.substring(code.length - 43) + '=');
    final ikm = SecretKey(raw);
    final kdf = Hkdf(hmac: Hmac.sha256(), outputLength: 32);
    Future<SecretKey> deriveKey(String purpose) => kdf.deriveKey(
      secretKey: ikm,
      nonce: utf8.encode(host == null ? _domain : '$_domain|https://$host'),
      info: utf8.encode(purpose),
    );
    Future<String> encoded(String purpose) async =>
        encodeKey(await (await deriveKey(purpose)).extractBytes());
    try {
      return VaultKeys._(
        await encoded('id'),
        await encoded('auth'),
        await deriveKey('content'),
        host,
      );
    } finally {
      raw.fillRange(0, raw.length, 0);
    }
  }

  String newOwnerKey() {
    if (managed) throw const LibraryError('ownerOnly');
    final scope = selfHost == null ? 'vs2' : 'vsh2.$selfHost';
    return '$scope.$id.' + encodeKey(randomBytes(32));
  }

  // Only for the conditional PUT that retires the legacy credentials.
  VaultKeys migrationFrom(VaultKeys old) {
    if (!owner || old.managed || old.id != id || old.selfHost != selfHost) {
      throw const LibraryError('invalid');
    }
    return VaultKeys._(
      id,
      old.token,
      _content,
      selfHost,
      device: _device,
      migrating: true,
    );
  }

  List<DeviceEntry> get devices =>
      _device?.devices ?? (throw const LibraryError('ownerOnly'));

  Future<String> deviceCode(String tag) async {
    if (!owner) throw const LibraryError('ownerOnly');
    return _device!.deviceCode(tag);
  }

  Future<Uint8List> replaceDevices(
    VaultSnapshot snapshot,
    int revision,
    List<DeviceEntry> list,
  ) async {
    if (!owner) throw const LibraryError('ownerOnly');
    final data = _encode(snapshot.hosts, snapshot.secrets);
    try {
      return await _device!.rotate(data, revision, list);
    } finally {
      data.fillRange(0, data.length, 0);
    }
  }

  Future<Uint8List> encrypt(
    List<Host> hosts,
    int revision, {
    Map<String, Credentials>? secrets,
  }) async {
    final data = _encode(hosts, secrets);
    try {
      if (managed) return await _device!.encrypt(data, revision);
      if (data.length + 40 > maxBlob) throw const LibraryError('tooLarge');
      return await seal(data, _content, '$_domain|$id|$revision');
    } finally {
      data.fillRange(0, data.length, 0);
    }
  }

  Uint8List _encode(List<Host> hosts, Map<String, Credentials>? secrets) {
    validateHosts(hosts);
    if (secrets != null) checkSecrets(hosts, secrets);
    final data = utf8.encode(
      jsonEncode({
        'schema': secrets == null ? 1 : 2,
        'hosts': [
          for (final h in hosts)
            {
              ...h.profile(),
              if (secrets != null) 'credentials': secrets[h.id]!.fields(),
            },
        ],
      }),
    );
    return data;
  }

  Future<List<Host>> decrypt(List<int> bytes, int revision) async =>
      (await open(bytes, revision)).hosts;

  Future<VaultSnapshot> open(List<int> bytes, int revision) async {
    if (bytes.length > maxBlob) throw const LibraryError('tooLarge');
    final data = managed
        ? await _device!.open(
            bytes is Uint8List ? bytes : Uint8List.fromList(bytes),
            revision,
          )
        : await unseal(bytes, _content, '$_domain|$id|$revision');
    try {
      final o = jsonDecode(utf8.decode(data)) as Map<String, dynamic>;
      final schema = o['schema'] as int;
      if (o.length != 2 || (schema != 1 && schema != 2)) {
        throw const LibraryError('invalid');
      }
      final hosts = <Host>[];
      final secrets = schema == 2 ? <String, Credentials>{} : null;
      for (final row in (o['hosts'] as List).cast<Map<String, dynamic>>()) {
        if (row.length != (schema == 2 ? 7 : 6))
          throw const LibraryError('invalid');
        final h = Host.fromProfile(row);
        hosts.add(h);
        if (secrets != null) {
          final fields = row['credentials'] as Map<String, dynamic>;
          if (fields.length != 3) throw const LibraryError('invalid');
          secrets[h.id] = Credentials.fromFields(fields);
        }
      }
      validateHosts(hosts);
      if (secrets != null) checkSecrets(hosts, secrets);
      return (hosts: hosts, secrets: secrets);
    } catch (_) {
      throw const LibraryError('invalid');
    } finally {
      data.fillRange(0, data.length, 0);
    }
  }
}

void validateHosts(List<Host> hosts) {
  if (hosts.length > 4096) throw const LibraryError('tooLarge');
  final ids = <String>{};
  final names = <(String, String)>{};
  for (final h in hosts) {
    h.validate();
    if (!ids.add(h.id) ||
        !names.add((h.group.toLowerCase(), h.name.toLowerCase())))
      throw const LibraryError('duplicate');
  }
}

abstract interface class VaultTransport {
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  });
}

class SyncTransport implements VaultTransport {
  @override
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  }) async {
    if (keys.managed &&
        (expected == 0 ||
            (keys.migrating && (method != 'PUT' || expected == null)))) {
      throw const LibraryError('invalid');
    }
    if (keys.managed && method == 'DELETE' && !keys.owner) {
      throw const LibraryError('ownerOnly');
    }
    final privateCreate =
        keys.selfHost != null && method == 'PUT' && expected == 0;
    if (privateCreate != (creationToken != null) ||
        (creationToken != null && !_encoded32.hasMatch(creationToken))) {
      throw _hostError;
    }
    final client = HttpClient()
      ..autoUncompress = false
      ..connectionTimeout = const Duration(seconds: 10);
    try {
      return await _send(
        client,
        keys,
        method,
        expected,
        bytes,
        creationToken,
      ).timeout(const Duration(seconds: 35));
    } on LibraryError {
      rethrow;
    } catch (_) {
      throw const LibraryError('offline');
    } finally {
      client.close(force: true);
    }
  }

  Future<(int, Uint8List)> _send(
    HttpClient client,
    VaultKeys keys,
    String method,
    int? expected,
    Uint8List? bytes,
    String? creationToken,
  ) async {
    final req = await client.openUrl(method, keys.uri);
    req.followRedirects = false;
    if (creationToken != null)
      req.headers.set('X-VeyShell-Create', creationToken);
    req.headers.set('Authorization', 'Bearer ' + keys.token);
    req.headers.set('Cache-Control', 'no-store');
    if (expected != null)
      req.headers.set(
        expected == 0 ? 'If-None-Match' : 'If-Match',
        expected == 0 ? '*' : '"$expected"',
      );
    if (bytes != null) {
      req.headers.contentType = ContentType.binary;
      req.contentLength = bytes.length;
      req.add(bytes);
    }
    final res = await req.close();
    if (keys.migrating && const {404, 405, 501}.contains(res.statusCode)) {
      throw const LibraryError('deviceServer');
    }
    if (keys.deviceTag != null && res.statusCode == 404) {
      throw const LibraryError('revoked');
    }
    if (creationToken != null &&
        (res.statusCode == 401 || res.statusCode == 403)) {
      throw _hostError;
    }
    if (res.statusCode == 429) throw const LibraryError('rateLimit');
    if (res.statusCode == 404) throw const LibraryError('missing');
    if (res.statusCode == 412) throw const LibraryError('conflict');
    if (res.statusCode == 413) throw const LibraryError('tooLarge');
    if (res.statusCode == 401) throw const LibraryError('auth');
    if (method == 'DELETE' && res.statusCode == 204) return (0, Uint8List(0));
    if (res.statusCode != (expected == 0 ? 201 : 200) || method == 'DELETE')
      throw const LibraryError('offline');
    final etag = res.headers.value('etag') ?? '';
    if (!RegExp(r'^"[1-9][0-9]{0,15}"$').hasMatch(etag))
      throw const LibraryError('invalid');
    final revision = int.parse(etag.substring(1, etag.length - 1));
    if (expected != null && revision != expected + 1)
      throw const LibraryError('conflict');
    final content = BytesBuilder(copy: false);
    await for (final part in res) {
      if (content.length + part.length > maxBlob)
        throw const LibraryError('tooLarge');
      content.add(part);
    }
    return (revision, content.takeBytes());
  }
}
