import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:dartssh2/dartssh2.dart' show SSHSocket;

import 'models.dart';

enum RouteKind { direct, jump, socks5, http, stale }

bool routeHostValid(String value) =>
    value.length <= 253 &&
    (value.contains(':')
        ? !value.contains('%') &&
              InternetAddress.tryParse(value)?.type == InternetAddressType.IPv6
        : RegExp(r'^[a-zA-Z0-9._-]+$').hasMatch(value));

bool routePortValid(int value) => value >= 1 && value <= 65535;

String routeAddress(String host, int port) =>
    host.contains(':') ? '[$host]:$port' : '$host:$port';

/// Device-only data in the encrypted profile file. Never sent to a vault or
/// a native home snapshot. An edited endpoint needs explicit route review.
class RouteSpec {
  const RouteSpec(
    this.kind, {
    this.host = '',
    this.port = 0,
    this.user = '',
    this.password = '',
    this.jumpId = '',
    this.pin = '',
  });

  final RouteKind kind;
  final String host, user, password, jumpId, pin;
  final int port;
  static const direct = RouteSpec(RouteKind.direct);
  static const stale = RouteSpec(RouteKind.stale);

  factory RouteSpec.jump(Host h) => RouteSpec(
    RouteKind.jump,
    host: h.host,
    port: h.port,
    user: h.user,
    jumpId: h.id,
    pin: h.fingerprint ?? '',
  );

  bool matches(Host h) =>
      h.id == jumpId &&
      h.host == host &&
      h.port == port &&
      h.user == user &&
      pin.isNotEmpty &&
      h.fingerprint == pin;

  bool get valid {
    if (kind == RouteKind.direct) return true;
    if (kind == RouteKind.stale ||
        !routeHostValid(host) ||
        !routePortValid(port))
      return false;
    if (kind == RouteKind.jump) return jumpId.isNotEmpty && pin.isNotEmpty;
    if (user.isEmpty && password.isEmpty) return true;
    return user.isNotEmpty &&
        password.isNotEmpty &&
        (kind != RouteKind.http || !user.contains(':')) &&
        utf8.encode(user).length <= 255 &&
        utf8.encode(password).length <= 255 &&
        !RegExp(r'[\x00-\x1f\x7f]').hasMatch(user + password);
  }

  Map<String, Object> localFields() => {
    'kind': kind.name,
    'host': host,
    'port': port,
    'user': user,
    'password': password,
    'jump': jumpId,
    'pin': pin,
  };

  static RouteSpec fromLocal(Object? data) {
    if (data == null) return direct;
    try {
      final o = data as Map;
      final r = RouteSpec(
        RouteKind.values.byName(o['kind']),
        host: o['host'],
        port: o['port'],
        user: o['user'],
        password: o['password'],
        jumpId: o['jump'],
        pin: o['pin'],
      );
      return r.valid ? r : stale;
    } catch (_) {
      return stale;
    }
  }
}

class ProxyFailure implements Exception {
  const ProxyFailure({this.auth = false});
  final bool auth;
}

/// Negotiate a single proxy connection. Resolve the destination on the proxy.
/// Reuse the same stream for SSH, even if its banner arrived with the reply.
Future<SSHSocket> proxySocket(
  RouteSpec route,
  Host target, {
  required bool Function() cancelled,
}) async {
  if (!route.valid ||
      !routeHostValid(target.host) ||
      !routePortValid(target.port) ||
      (route.kind != RouteKind.http && route.kind != RouteKind.socks5)) {
    throw const ProxyFailure();
  }
  const timeout = Duration(seconds: 15);
  final s = await Socket.connect(route.host, route.port, timeout: timeout);
  s.done.ignore();
  final proxy = _ProxySocket(s);
  try {
    if (cancelled()) throw const ProxyFailure();
    s.setOption(SocketOption.tcpNoDelay, true);
    await (route.kind == RouteKind.http
            ? proxy.http(route, target)
            : proxy.socks(route, target, cancelled))
        .timeout(timeout);
    if (cancelled()) throw const ProxyFailure();
    return proxy;
  } catch (_) {
    proxy.destroy();
    rethrow;
  }
}

class _ProxySocket implements SSHSocket {
  _ProxySocket(this.socket) : input = StreamIterator(socket);
  final Socket socket;
  final StreamIterator<Uint8List> input;
  Uint8List chunk = Uint8List(0);
  int offset = 0;

  Future<int> byte() async {
    while (offset == chunk.length) {
      if (!await input.moveNext()) throw const ProxyFailure();
      chunk = input.current;
      offset = 0;
    }
    return chunk[offset++];
  }

  Future<void> http(RouteSpec r, Host h) async {
    final dest = routeAddress(h.host, h.port);
    final auth = r.user.isEmpty
        ? ''
        : 'Proxy-Authorization: Basic ' +
              base64.encode(utf8.encode(r.user + ':' + r.password)) +
              '\r\n';
    socket.add(
      ascii.encode('CONNECT $dest HTTP/1.1\r\nHost: $dest\r\n$auth\r\n'),
    );
    await socket.flush();
    var last = 0;
    final line = <int>[];
    var statusRead = false;
    for (var i = 0; i < 16384; i++) {
      final n = await byte();
      last = ((last << 8) | n) & 0xffffffff;
      if (!statusRead) {
        if (n == 10) {
          final status = RegExp(
            r'^HTTP/1\.[01] ([0-9]{3})(?: .*)?\r$',
          ).firstMatch(latin1.decode(line))?.group(1);
          if (status == '407') throw const ProxyFailure(auth: true);
          if (status == null || !status.startsWith('2'))
            throw const ProxyFailure();
          statusRead = true;
        } else {
          line.add(n);
        }
      }
      if (last == 0x0d0a0d0a) return;
    }
    throw const ProxyFailure();
  }

  Future<void> socks(RouteSpec r, Host h, bool Function() cancelled) async {
    final method = r.user.isEmpty ? 0 : 2;
    socket.add([5, 1, method]);
    await socket.flush();
    if (await byte() != 5 || await byte() != method)
      throw const ProxyFailure(auth: true);
    if (cancelled()) throw const ProxyFailure();
    if (method == 2) {
      final u = utf8.encode(r.user);
      final p = utf8.encode(r.password);
      socket.add([1, u.length, ...u, p.length, ...p]);
      await socket.flush();
      if (await byte() != 1 || await byte() != 0)
        throw const ProxyFailure(auth: true);
      if (cancelled()) throw const ProxyFailure();
    }
    final ip = InternetAddress.tryParse(h.host);
    final addr = ip == null
        ? [3, h.host.length, ...ascii.encode(h.host)]
        : [ip.rawAddress.length == 4 ? 1 : 4, ...ip.rawAddress];
    socket.add([5, 1, 0, ...addr, h.port >> 8, h.port & 255]);
    await socket.flush();
    if (await byte() != 5 || await byte() != 0 || await byte() != 0)
      throw const ProxyFailure();
    final count = switch (await byte()) {
      1 => 4,
      4 => 16,
      3 => await byte(),
      _ => throw const ProxyFailure(),
    };
    if (count == 0) throw const ProxyFailure();
    for (var i = 0; i < count + 2; i++) {
      await byte();
    }
  }

  @override
  Stream<Uint8List> get stream async* {
    try {
      if (offset < chunk.length) yield Uint8List.sublistView(chunk, offset);
      while (await input.moveNext()) {
        yield input.current;
      }
    } finally {
      await input.cancel();
    }
  }

  @override
  StreamSink<List<int>> get sink => socket;
  @override
  Future<void> get done => socket.done;
  @override
  Future<void> flush() => socket.flush();
  @override
  Future<void> close() async {
    await socket.close();
  }

  @override
  void destroy() {
    input.cancel().ignore();
    socket.destroy();
  }
}
