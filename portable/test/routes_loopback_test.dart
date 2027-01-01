import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/routes.dart';
import 'vault_test.dart' show Memory, Remote;

Future<int> localPort() async {
  final s = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
  final port = s.port;
  await s.close();
  return port;
}

void main() {
  final env = Platform.environment;
  test('pinned jump, local, remote and dynamic SSH tunnel lifecycle', () async {
    const ip = '127.0.0.1';
    final port = int.parse(env['VEY_ROUTE_PORT']!);
    final creds = Credentials(password: env['VEY_ROUTE_PASS']!);
    final b = HostLibrary(local: Memory(), transport: Remote());
    addTearDown(b.dispose);
    await b.load();
    for (final id in ['jump', 'fixture']) {
      await b.save(
        Host(id: id, name: id, user: id, host: ip, port: port),
        creds,
      );
      await b.pin(id, env['VEY_ROUTE_KEY']!);
    }
    final target = b.hosts.last;
    await b.saveRoute(
      target,
      RouteSpec.jump(b.hosts.first),
      expected: RouteSpec.direct,
    );
    final s = SshSession()..routes = b;
    addTearDown(s.close);
    await s.connect(target, creds, confirmHostKey: (_) async => false);
    expect(s.connected, isTrue);
    for (final kind in TunnelKind.values) {
      final bind = await localPort();
      final t = await s.startTunnel(kind, bind, ip, port);
      expect(t.handle.port, bind);
      final tcp = await Socket.connect(
        ip,
        bind,
        timeout: const Duration(seconds: 5),
      );
      final bytes = StreamIterator(tcp.expand((part) => part));
      Future<List<int>> read(int n) async {
        final out = <int>[];
        for (var i = 0; i < n; i++) {
          expect(
            await bytes.moveNext().timeout(const Duration(seconds: 5)),
            isTrue,
          );
          out.add(bytes.current);
        }
        return out;
      }

      try {
        if (kind == TunnelKind.dynamic) {
          tcp.add([5, 1, 0]);
          expect(await read(2), [5, 0]);
          tcp.add([5, 1, 0, 1, 127, 0, 0, 1, port >> 8, port & 255]);
          expect((await read(10)).take(2), [5, 0]);
        }
        expect(ascii.decode(await read(4)), 'SSH-');
      } finally {
        tcp.destroy();
        await bytes.cancel();
      }
      if (kind != TunnelKind.dynamic) await t.handle.close();
    }
    expect(s.tunnels.length, 1);
    final handle = s.tunnels.single.handle;
    s.close();
    await handle.done.timeout(const Duration(seconds: 5));
    expect(s.tunnels, isEmpty);
  }, skip: !env.containsKey('VEY_ROUTE_PORT'));
}
