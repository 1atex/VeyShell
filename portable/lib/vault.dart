import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'package:dartssh2/dartssh2.dart' show SSHKeyPair;
import 'models.dart';

const maxBlob = 1 << 20;
const _domain = 'VeyShell sync v1';
final _rng = Random.secure();
Uint8List randomBytes(int n) =>
    Uint8List.fromList(List.generate(n, (_) => _rng.nextInt(256)));
String encodeKey(List<int> bytes) =>
    base64Url.encode(bytes).replaceAll('=', '');
String newRecoveryKey() => 'vs1.' + encodeKey(randomBytes(32));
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
  final SecretKey _content;
  VaultKeys._(this.id, this.token, this._content);
  static Future<VaultKeys> derive(String code) async {
    if (!RegExp(r'^vs1\.[A-Za-z0-9_-]{43}$').hasMatch(code))
      throw const LibraryError('invalid');
    final raw = base64Url.decode(code.substring(4) + '=');
    if (encodeKey(raw) != code.substring(4))
      throw const LibraryError('invalid');
    final ikm = SecretKey(raw);
    final kdf = Hkdf(hmac: Hmac.sha256(), outputLength: 32);
    Future<SecretKey> deriveKey(String purpose) => kdf.deriveKey(
      secretKey: ikm,
      nonce: utf8.encode(_domain),
      info: utf8.encode(purpose),
    );
    Future<String> encoded(String purpose) async =>
        encodeKey(await (await deriveKey(purpose)).extractBytes());
    try {
      return VaultKeys._(
        await encoded('id'),
        await encoded('auth'),
        await deriveKey('content'),
      );
    } finally {
      raw.fillRange(0, raw.length, 0);
    }
  }

  Future<Uint8List> encrypt(
    List<Host> hosts,
    int revision, {
    Map<String, Credentials>? secrets,
  }) async {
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
    try {
      if (data.length + 40 > maxBlob) throw const LibraryError('tooLarge');
      return await seal(data, _content, '$_domain|$id|$revision');
    } finally {
      data.fillRange(0, data.length, 0);
    }
  }

  Future<List<Host>> decrypt(List<int> bytes, int revision) async =>
      (await open(bytes, revision)).hosts;

  Future<VaultSnapshot> open(List<int> bytes, int revision) async {
    if (bytes.length > maxBlob) throw const LibraryError('tooLarge');
    final data = await unseal(bytes, _content, '$_domain|$id|$revision');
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
  });
}

class SyncTransport implements VaultTransport {
  @override
  Future<(int, Uint8List)> request(
    VaultKeys keys,
    String method, {
    int? expected,
    Uint8List? bytes,
  }) async {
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
  ) async {
    final req = await client.openUrl(
      method,
      Uri.https('veyshell.tech', '/sync/v1/vault/' + keys.id),
    );
    req.followRedirects = false;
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
