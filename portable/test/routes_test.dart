import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/routes.dart';
import 'package:veyshell/ui/routes.dart';
import 'package:veyshell/ssh.dart';

import 'vault_test.dart' show Memory, Remote, demo, code;

Future<HostLibrary> library(Memory local) async {
  final b = HostLibrary(local: local, transport: Remote());
  await b.load();
  addTearDown(b.dispose);
  return b;
}

const login = Credentials(password: 'login');
const proxy = RouteSpec(
  RouteKind.http,
  host: 'proxy.test',
  port: 3128,
  user: 'demo',
  password: 'fake',
);

void main() {
  test(
    'encrypted device records keep routes private and fail closed after endpoint changes',
    () async {
      final local = Memory();
      final book = await library(local);
      await book.save(demo, login);
      final server = book.hosts.single;
      await book.saveRoute(server, proxy, expected: RouteSpec.direct);
      expect(book.dirty, isFalse);
      expect(server.profile().toString(), isNot(contains('proxy.test')));
      expect(await book.credentials(server.id), same(login));
      final next = await library(local);
      final h = next.hosts.single;
      expect(next.routeFor(h).password, 'fake');
      local.locked = true;
      await expectLater(
        next.saveRoute(h, RouteSpec.direct, expected: next.routeFor(h)),
        code('storage'),
      );
      expect(next.routeFor(h).password, 'fake');
      local.locked = false;
      await next.save(h.copyWith(host: 'example.invalid'), login);
      expect(() => next.routeChain(next.hosts.single), code('route'));
      expect(local.state.toString(), isNot(contains('proxy.test')));
      await next.remove(h.id);
      expect(local.state.toString(), isNot(contains('localRoute')));
    },
  );

  test(
    'jump credentials, loop protection, pin binding and stale edits',
    () async {
      final book = await library(Memory());
      const gateway = Host(
        id: 'g',
        name: 'Jump',
        host: 'jump.invalid',
        user: 'fixture',
      );
      await book.save(demo, login);
      await book.save(gateway, const Credentials());
      await book.pin(demo.id, 'trusted-a');
      await book.pin(gateway.id, 'trusted-b');
      Host h(String id) => book.hosts.firstWhere((e) => e.id == id);
      final first = h(demo.id);
      await expectLater(
        book.saveRoute(
          first,
          RouteSpec.jump(h('g')),
          expected: RouteSpec.direct,
        ),
        code('jumpLogin'),
      );
      await book.save(gateway, login);
      await book.saveRoute(h('g'), proxy, expected: RouteSpec.direct);
      await book.saveRoute(
        first,
        RouteSpec.jump(h('g')),
        expected: RouteSpec.direct,
      );
      await expectLater(
        book.saveRoute(first, RouteSpec.direct, expected: RouteSpec.direct),
        code('staleEditor'),
      );
      expect(book.routeChain(first).map((hop) => hop.route.kind), [
        RouteKind.http,
        RouteKind.jump,
      ]);
      await expectLater(
        book.saveRoute(h('g'), RouteSpec.jump(first), expected: proxy),
        code('routeLoop'),
      );
      await book.save(gateway.copyWith(port: 2222), login);
      expect(() => book.routeChain(first), code('route'));
    },
  );

  test('validation rejects malformed proxy requests', () {
    expect(routeHostValid('192.0.2.1:8080'), isFalse);
    expect(routeHostValid('2001:db8::1'), isTrue);
    expect(routeHostValid('host\r\nProxy: value'), isFalse);
    expect(RouteSpec.fromLocal({'kind': 'unknown'}).kind, RouteKind.stale);
    expect(
      const RouteSpec(
        RouteKind.socks5,
        host: 'test',
        port: 1080,
        user: 'a',
      ).valid,
      isFalse,
    );
  });

  for (final kind in [RouteKind.http, RouteKind.socks5]) {
    test(
      '$kind transports the banner with no byte loss and resolves the host remotely',
      () async {
        final listener = await ServerSocket.bind(
          InternetAddress.loopbackIPv4,
          0,
        );
        addTearDown(listener.close);
        final port = listener.port;
        const banner = 'SSH-2.0-Loopback\r\n';
        final server = listener.first.then((s) async {
          final bytes = StreamIterator(s.expand((part) => part));
          Future<List<int>> read(int n) async {
            final out = <int>[];
            for (var i = 0; i < n; i++) {
              expect(await bytes.moveNext(), isTrue);
              out.add(bytes.current);
            }
            return out;
          }

          try {
            if (kind == RouteKind.http) {
              final request =
                  'CONNECT demo.invalid:22 HTTP/1.1\r\nHost: demo.invalid:22\r\n'
                      'Proxy-Authorization: Basic ' +
                  base64.encode(utf8.encode('u:p')) +
                  '\r\n\r\n';
              expect(await read(request.length), ascii.encode(request));
              s.add(ascii.encode('HTTP/1.1 200 OK\r\n'));
              await s.flush();
              s.add(ascii.encode('\r\n$banner'));
            } else {
              expect(await read(3), [5, 1, 2]);
              s.add([5, 2]);
              expect(await read(5), [1, 1, 117, 1, 112]);
              s.add([1, 0]);
              expect(await read(19), [
                5,
                1,
                0,
                3,
                12,
                ...ascii.encode('demo.invalid'),
                0,
                22,
              ]);
              s.add([5, 0, 0, 1, 127, 0, 0, 1, 0, 22, ...ascii.encode(banner)]);
            }
            await s.flush();
            expect(await read(4), ascii.encode('test'));
          } finally {
            s.destroy();
            await bytes.cancel();
          }
        });
        final socket = await proxySocket(
          RouteSpec(
            kind,
            host: '127.0.0.1',
            port: port,
            user: 'u',
            password: 'p',
          ),
          demo,
          cancelled: () => false,
        );
        try {
          expect(
            ascii.decode(
              await socket.stream.expand((v) => v).take(banner.length).toList(),
            ),
            banner,
          );
          socket.sink.add(ascii.encode('test'));
          await socket.flush();
          await server;
        } finally {
          socket.destroy();
        }
      },
    );
  }

  testWidgets('small phone route editor and tunnel consent', (tester) async {
    tester.view.physicalSize = const Size(320, 600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final book = await library(Memory());
    await book.save(demo, login);
    final h = book.hosts.single;
    await tester.pumpWidget(
      MaterialApp(
        home: RoutePage(book: book, host: h),
      ),
    );
    await tester.tap(find.text('SOCKS5'));
    await tester.pumpAndSettle();
    expect(find.text('1080'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, 'host.invalid');
    await tester.tap(find.text('HTTP CONNECT'));
    await tester.pumpAndSettle();
    expect(find.text('host.invalid'), findsNothing);
    final session = _Probe();
    addTearDown(session.close);
    await tester.pumpWidget(
      MaterialApp(
        home: TunnelsPage(session: session, host: h),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('SOCKS5'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '1080');
    await tester.ensureVisible(find.text('Start tunnel'));
    await tester.tap(find.text('Start tunnel'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    expect(find.text('Start tunnel?'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.textContaining('demo@demo.invalid:22'),
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(session.tunnels, isEmpty);
    await tester.pumpWidget(const SizedBox.shrink());
  });
}

class _Probe extends SshSession {
  @override
  bool get connected => true;
}
