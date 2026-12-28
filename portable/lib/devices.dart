part of 'vault.dart';

typedef DeviceEntry = ({String tag, String label});
typedef _ManagedCode = ({String? host, String id, String tag, String seed});

const _ownerTag = 'AAAAAAAAAAAAAAAAAAAAAA';
const _recordSize = 224;
const _invalid = LibraryError('invalid');
const _ownerOnly = LibraryError('ownerOnly');
final _tagPattern = RegExp(r'^[A-Za-z0-9_-]{21}[AQgw]$');
final _deviceControl = RegExp(
  r'[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]',
);

bool isOwnerKey(String code) =>
    code.startsWith('vs2.') || code.startsWith('vsh2.');
bool isManagedKey(String code) =>
    isOwnerKey(code) || code.startsWith('vd2.') || code.startsWith('vdh2.');

String? memberTag(String code) =>
    isManagedKey(code) && !isOwnerKey(code) ? _parseManaged(code).tag : null;

_ManagedCode _parseManaged(String code) {
  if (!isManagedKey(code) || code.length > 242) throw _invalid;
  final parts = code.split('.');
  final type = parts.removeAt(0);
  final member = type.startsWith('vd');
  if (parts.length < (member ? 3 : 2)) throw _invalid;
  final seed = parts.removeLast();
  final tag = member ? parts.removeLast() : _ownerTag;
  final id = parts.removeLast();
  if (!_encoded32.hasMatch(id) ||
      !_encoded32.hasMatch(seed) ||
      !_tagPattern.hasMatch(tag) ||
      (member && tag == _ownerTag))
    throw _invalid;
  String? host;
  if (type.endsWith('h2')) {
    host = parts.join('.');
    if (_authority(host) != host) throw _hostError;
  } else if (parts.isNotEmpty) {
    throw _invalid;
  }
  return (host: host, id: id, tag: tag, seed: seed);
}

String deviceLabel(String text) {
  final clean = text.trim();
  if (clean.isEmpty ||
      utf8.encode(clean).length > 64 ||
      _deviceControl.hasMatch(clean))
    throw const LibraryError('deviceLabel');
  return clean;
}

List<int> _decoded(String encoded) =>
    base64Url.decode(base64Url.normalize(encoded));

Future<String> _digest(List<int> data) async =>
    encodeKey((await Sha256().hash(data)).bytes);

// Each operation starts from a fresh authenticated GET. Keep the sealed header
// only; the per-revision content key is wiped after reading or writing a book.
class _DeviceKeys {
  final String? host;
  final String id, tag, salt;
  final SecretKey seed;
  bool get owner => tag == _ownerTag;
  final _kdf = Hkdf(hmac: Hmac.sha256(), outputLength: 32);
  Uint8List? _header;
  int _revision = 0;
  List<DeviceEntry>? _list;

  _DeviceKeys(_ManagedCode code)
    : host = code.host,
      id = code.id,
      tag = code.tag,
      salt =
          'VeyShell sync v2|https://${code.host ?? "veyshell.tech"}|${code.id}',
      seed = SecretKeyData(_decoded(code.seed), overwriteWhenDestroyed: true);

  Future<SecretKey> _derive(String info, [SecretKey? source]) => _kdf.deriveKey(
    secretKey: source ?? seed,
    nonce: utf8.encode(salt),
    info: utf8.encode(info),
  );

  Future<String> bearer([SecretKey? source]) async {
    final auth = await _derive('auth', source);
    try {
      return encodeKey(await auth.extractBytes());
    } finally {
      auth.destroy();
    }
  }

  List<DeviceEntry> get devices {
    if (!owner) throw _ownerOnly;
    return _list ?? (throw _invalid);
  }

  Future<String> deviceCode(String target) async {
    if (!devices.any((e) => e.tag == target))
      throw const LibraryError('missing');
    final derived = await _derive('device|$target');
    try {
      final scope = host == null ? 'vd2' : 'vdh2.$host';
      return '$scope.$id.$target.' + encodeKey(await derived.extractBytes());
    } finally {
      derived.destroy();
    }
  }

  Future<String> _aad(int revision, Uint8List header) async =>
      '$salt|book|$revision|${await _digest(header)}';

  Future<Uint8List> _sealBook(
    List<int> data,
    int revision,
    Uint8List header,
    SecretKey key,
  ) async {
    if (header.length + data.length + 40 > maxBlob) {
      throw const LibraryError('tooLarge');
    }
    final encrypted = await seal(data, key, await _aad(revision, header));
    return (BytesBuilder(copy: false)
          ..add(header)
          ..add(encrypted))
        .takeBytes();
  }

  Future<Uint8List> rotate(
    List<int> data,
    int revision,
    List<DeviceEntry> list,
  ) async {
    if (!owner) throw _ownerOnly;
    if (list.length > 15) throw const LibraryError('deviceLimit');
    if (_revision != 0 && _revision + 1 != revision)
      throw const LibraryError('conflict');
    final seen = {_ownerTag};
    for (final item in list) {
      if (!_tagPattern.hasMatch(item.tag) ||
          !seen.add(item.tag) ||
          deviceLabel(item.label) != item.label)
        throw _invalid;
    }
    final header = BytesBuilder()
      ..add(ascii.encode('VSD2'))
      ..addByte(1 + list.length);
    final content = SecretKeyData(
      randomBytes(32),
      overwriteWhenDestroyed: true,
    );
    final labels = await _derive('label');
    try {
      for (final item in [const (tag: _ownerTag, label: 'Owner'), ...list]) {
        final t = item.tag;
        final device = t == _ownerTag ? seed : await _derive('device|$t');
        final wrap = await _derive('wrap', device);
        final name = Uint8List(64)..setAll(0, utf8.encode(item.label));
        try {
          header.add(_decoded(t));
          header.add(
            (await Sha256().hash(_decoded(await bearer(device)))).bytes,
          );
          header.add(
            await seal(await content.extractBytes(), wrap, '$salt|wrap|$t'),
          );
          header.add(await seal(name, labels, '$salt|label|$t'));
        } finally {
          name.fillRange(0, name.length, 0);
          wrap.destroy();
          if (!identical(device, seed)) device.destroy();
        }
      }
      final prefix = header.takeBytes();
      final result = await _sealBook(data, revision, prefix, content);
      _list = List.unmodifiable(list);
      _header = prefix;
      _revision = revision;
      return result;
    } finally {
      content.destroy();
      labels.destroy();
    }
  }

  Future<String> _name(
    Uint8List header,
    int start,
    String t,
    SecretKey labels,
  ) async {
    final plain = await unseal(
      header.sublist(start + 120, start + _recordSize),
      labels,
      '$salt|label|$t',
    );
    try {
      final zero = plain.indexOf(0);
      if (zero >= 0 && plain.skip(zero).any((b) => b != 0)) throw _invalid;
      final name = utf8.decode(plain, allowMalformed: false);
      final value = zero < 0 ? name : name.substring(0, name.indexOf('\x00'));
      if (deviceLabel(value) != value || (t == _ownerTag && value != 'Owner'))
        throw _invalid;
      return value;
    } on FormatException {
      throw _invalid;
    } finally {
      plain.fillRange(0, plain.length, 0);
    }
  }

  Future<SecretKey> _unwrap(Uint8List header) async {
    for (int i = 5; i < header.length; i += _recordSize) {
      if (encodeKey(header.sublist(i, i + 16)) != tag) continue;
      if (encodeKey(header.sublist(i + 16, i + 48)) !=
          await _digest(_decoded(await bearer()))) {
        throw const LibraryError('auth');
      }
      final wrap = await _derive('wrap');
      try {
        final bytes = await unseal(
          header.sublist(i + 48, i + 120),
          wrap,
          '$salt|wrap|$tag',
        );
        return SecretKeyData(bytes, overwriteWhenDestroyed: true);
      } finally {
        wrap.destroy();
      }
    }
    throw const LibraryError('auth');
  }

  Future<List<int>> open(Uint8List bytes, int revision) async {
    _header = null;
    _list = null;
    _revision = 0;
    if (bytes.length < 5 ||
        latin1.decode(bytes.sublist(0, 4)) != 'VSD2' ||
        bytes[4] < 1 ||
        bytes[4] > 16 ||
        revision < 2)
      throw _invalid;
    final size = 5 + _recordSize * bytes[4];
    if (bytes.length < size + 40) throw _invalid;
    final header = bytes.sublist(0, size);
    final tags = <String>{};
    final digests = <String>{};
    final result = <DeviceEntry>[];
    final labels = owner ? await _derive('label') : null;
    try {
      for (var i = 5; i < size; i += _recordSize) {
        final t = encodeKey(header.sublist(i, i + 16));
        final digest = encodeKey(header.sublist(i + 16, i + 48));
        if (!tags.add(t) ||
            !digests.add(digest) ||
            ((i == 5) != (t == _ownerTag)))
          throw _invalid;
        if (labels != null) {
          final name = await _name(header, i, t, labels);
          if (t != _ownerTag) {
            final device = await _derive('device|$t');
            try {
              if (digest != await _digest(_decoded(await bearer(device))))
                throw const LibraryError('auth');
            } finally {
              device.destroy();
            }
            result.add((tag: t, label: name));
          }
        }
      }
    } finally {
      labels?.destroy();
    }
    final key = await _unwrap(header);
    try {
      final clear = await unseal(
        bytes.sublist(size),
        key,
        await _aad(revision, header),
      );
      _header = header;
      _list = List.unmodifiable(result);
      _revision = revision;
      return clear;
    } finally {
      key.destroy();
    }
  }

  Future<Uint8List> encrypt(List<int> data, int revision) async {
    final header = _header;
    if (header == null || revision != _revision + 1)
      throw const LibraryError('conflict');
    final key = await _unwrap(header);
    try {
      return await _sealBook(data, revision, header, key);
    } finally {
      key.destroy();
    }
  }
}
