import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:cryptography/cryptography.dart';
import 'package:flutter/widgets.dart';
import 'package:url_launcher/url_launcher.dart';

import 'vault.dart';

final googleAccount = GoogleAccount();
final _id = RegExp(r'^[A-Za-z0-9_-]{43}$');
final _key = RegExp(r'^(?:vs1|vs2\.[A-Za-z0-9_-]{43})\.[A-Za-z0-9_-]{43}$');

// Shared with desk/sync/google.rs. Account authentication and vault
// decryption stay independent. The master password never goes on the wire.
Future<String> accountBox(
  String password,
  String value, {
  required bool open,
}) => Isolate.run(() async {
  if (password.runes.length < 12 || utf8.encode(password).length > 1024) {
    throw const FormatException();
  }
  final bytes = open ? base64Url.decode(base64Url.normalize(value)) : null;
  if (open ? !const {91, 135}.contains(bytes!.length) : !_key.hasMatch(value)) {
    throw const FormatException();
  }
  final salt = bytes?.sublist(0, 16) ?? randomBytes(16);
  final key = await Pbkdf2(
    macAlgorithm: Hmac.sha256(),
    iterations: 600000,
    bits: 256,
  ).deriveKey(secretKey: SecretKey(utf8.encode(password)), nonce: salt);
  final cipher = AesGcm.with256bits();
  final aad = utf8.encode('VeyShell account v1');
  try {
    if (bytes != null) {
      final box = SecretBox.fromConcatenation(
        bytes.sublist(16),
        nonceLength: 12,
        macLength: 16,
      );
      final code = utf8.decode(
        await cipher.decrypt(box, secretKey: key, aad: aad),
      );
      if (!_key.hasMatch(code)) throw const FormatException();
      return code;
    }
    final box = await cipher.encrypt(
      utf8.encode(value),
      secretKey: key,
      aad: aad,
    );
    return encodeKey([...salt, ...box.concatenation()]);
  } finally {
    key.destroy();
  }
});

typedef _Json = Map<String, dynamic>;

class _Failure implements Exception {
  final String code;
  const _Failure(this.code);
}

Future<_Json> _request(String path, _Json args) async {
  final client = HttpClient()..connectionTimeout = const Duration(seconds: 8);
  Future<_Json> send() async {
    final req = await client.postUrl(
      Uri.https('veyshell.tech', '/account/$path'),
    );
    req.followRedirects = false;
    req.headers.contentType = ContentType.json;
    req.add(utf8.encode(jsonEncode(args)));
    final res = await req.close();
    if (res.statusCode == 202 && path == 'poll') return {};
    if (res.statusCode != 200) {
      throw _Failure(switch (res.statusCode) {
        401 || 410 => 'expired',
        409 => 'conflict',
        503 => 'unavailable',
        _ => 'offline',
      });
    }
    final data = <int>[];
    await for (final chunk in res) {
      if (data.length + chunk.length > 4096) throw const _Failure('offline');
      data.addAll(chunk);
    }
    return jsonDecode(utf8.decode(data)) as _Json;
  }

  try {
    return await send().timeout(const Duration(seconds: 16));
  } finally {
    client.close(force: true);
  }
}

// A short session authorizes one device to manage the encrypted backup.
// Only the public request ID reaches the browser. No bearer tokens on disk.
class GoogleAccount extends ChangeNotifier {
  GoogleAccount({
    Future<_Json> Function(String, _Json)? post,
    Future<bool> Function(Uri)? launch,
  }) : _post = post ?? _request,
       _launch =
           launch ??
           ((url) => launchUrl(url, mode: LaunchMode.externalApplication));
  final Future<_Json> Function(String, _Json) _post;
  final Future<bool> Function(Uri) _launch;
  String email = '', _token = '', _box = '';
  String? error;
  bool pending = false, busy = false;
  bool get hasBackup => _box.isNotEmpty;
  int _epoch = 0;
  Timer? _timer;

  void _clear() {
    _timer?.cancel();
    _epoch++;
    email = _token = _box = '';
    pending = busy = false;
    error = null;
    notifyListeners();
  }

  void cancel() {
    if (pending) _clear();
  }

  void _expire() {
    _clear();
    error = 'expired';
    notifyListeners();
  }

  Future<void> start() async {
    if (busy || pending || email.isNotEmpty) return;
    final epoch = ++_epoch;
    pending = true;
    error = null;
    notifyListeners();
    try {
      final reply = await _post('start', {});
      if (_epoch != epoch) return;
      final id = reply['id'] as String, secret = reply['secret'] as String;
      if (!_id.hasMatch(id) || !_id.hasMatch(secret))
        throw const _Failure('offline');
      _timer = Timer(const Duration(minutes: 5), _expire);
      if (!await _launch(
        Uri.https('veyshell.tech', '/account/').replace(fragment: id),
      )) {
        throw const _Failure('offline');
      }
      while (_epoch == epoch) {
        await Future<void>.delayed(const Duration(milliseconds: 2500));
        if (_epoch != epoch) return;
        // Don't consume a single-use login while a mobile OS can suspend
        // the HTTP request in the background. The browser stays external.
        final lifecycle = WidgetsBinding.instance.lifecycleState;
        if (lifecycle == AppLifecycleState.hidden ||
            lifecycle == AppLifecycleState.paused)
          continue;
        final data = await _post('poll', {'id': id, 'secret': secret});
        if (_epoch != epoch) return;
        if (data.isEmpty) continue;
        final address = data['email'] as String,
            token = data['token'] as String;
        final box = data['box'] as String;
        if (!_id.hasMatch(token) ||
            !address.contains('@') ||
            address.length > 320 ||
            (box.isNotEmpty && !const {122, 180}.contains(box.length)))
          throw const _Failure('offline');
        _token = token;
        _box = box;
        email = address;
        _timer?.cancel();
        _timer = Timer(const Duration(minutes: 15), _expire);
        break;
      }
    } catch (e) {
      if (_epoch == epoch) {
        _timer?.cancel();
        error = e is _Failure ? e.code : 'offline';
      }
    } finally {
      if (_epoch == epoch) {
        pending = false;
        notifyListeners();
      }
    }
  }

  Future<void> logout() async {
    if (busy) return;
    final token = _token;
    _clear();
    if (token.isNotEmpty) {
      try {
        await _post('logout', {'token': token});
      } catch (_) {
        // Already cleared locally. Remote sessions also expire independently.
      }
    }
  }

  Future<String?> _run(Future<String?> Function(String) action) async {
    if (busy || _token.isEmpty) return null;
    final epoch = _epoch;
    busy = true;
    error = null;
    notifyListeners();
    try {
      final result = await action(_token);
      if (_epoch == epoch) return result;
    } catch (e) {
      if (_epoch == epoch) {
        error = e is _Failure ? e.code : 'offline';
        if (error == 'expired') _expire();
      }
    } finally {
      if (_epoch == epoch) {
        busy = false;
        notifyListeners();
      }
    }
    return null;
  }

  Future<void> save(String passphrase, String recoveryKey) async {
    await _run((token) async {
      if (hasBackup) throw const _Failure('conflict');
      final box = await accountBox(passphrase, recoveryKey, open: false);
      if (token == _token) await _post('save', {'token': token, 'box': box});
      if (token == _token) _box = box;
      return null;
    });
  }

  Future<String?> restore(String passphrase) => _run((_) async {
    try {
      return await accountBox(passphrase, _box, open: true);
    } catch (_) {
      throw const _Failure('wrongPassword');
    }
  });

  Future<void> remove() async {
    await _run((token) async {
      await _post('remove', {'token': token, 'box': _box});
      if (token == _token) _box = '';
      return null;
    });
  }
}
