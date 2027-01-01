import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ui/monitor.dart';
import 'package:veyshell/ui/style.dart';
import 'monitor_test.dart' show FakeMonitor;

const host = Host(id: 'test', name: 'Atlas', host: 'demo.invalid', user: 'ops');

Future<FakeMonitor> open(
  WidgetTester tester, {
  String os = 'Linux',
  double width = 360,
}) async {
  tester.view.devicePixelRatio = 1;
  tester.view.physicalSize = Size(width, 720);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(tester.view.resetPhysicalSize);
  final s = FakeMonitor(os);
  addTearDown(s.close);
  await tester.pumpWidget(
    MaterialApp(
      theme: veyTheme(true),
      home: MonitorPage(host: host, session: s),
    ),
  );
  await tester.pumpAndSettle();
  return s;
}

Future<void> tap(WidgetTester t, String label) async {
  final text = find.text(label).last;
  await t.ensureVisible(text);
  await t.pumpAndSettle();
  await t.tap(text);
  await t.pumpAndSettle();
}

void main() {
  testWidgets(
    'phone graphs and polling stop for background, hidden route and disconnect',
    (t) async {
      final s = await open(t, width: 320);
      expect(find.text('Linux'), findsOneWidget);
      expect(s.commands, hasLength(2));
      await t.pump(const Duration(seconds: 5));
      await t.pumpAndSettle();
      expect(find.text('25.0%'), findsWidgets);
      final count = s.commands.length;
      t.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      await t.pump(const Duration(seconds: 30));
      expect(s.commands, hasLength(count));
      t.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await t.pumpAndSettle();
      expect(s.commands, hasLength(count + 1));
      final navigator = Navigator.of(t.element(find.byType(MonitorPage)));
      navigator.push(MaterialPageRoute<void>(builder: (_) => const Scaffold()));
      await t.pumpAndSettle();
      await t.pump(const Duration(seconds: 30));
      expect(s.commands, hasLength(count + 1));
      navigator.pop();
      await t.pumpAndSettle();
      s.close();
      await t.pumpAndSettle();
      await t.pump(const Duration(seconds: 30));
      expect(s.commands, hasLength(count + 1));
      expect(find.text('Session closed'), findsOneWidget);
      await t.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'service control requires explicit target confirmation and never retries',
    (t) async {
      final s = await open(t);
      await tap(t, 'Services');
      expect(find.text('sshd.service'), findsOneWidget);
      final count = s.commands.length;
      await tap(t, 'sshd.service');
      await tap(t, 'Restart');
      expect(find.textContaining("ops@demo.invalid:22"), findsWidgets);
      expect(find.textContaining("systemctl restart"), findsOneWidget);
      await tap(t, 'Cancel');
      expect(s.commands, hasLength(count));
      await tap(t, 'sshd.service');
      await tap(t, 'Restart');
      s.unknown = true;
      await tap(t, 'Restart');
      expect(s.commands, hasLength(count + 1));
      expect(find.textContaining('Result unknown'), findsOneWidget);
      s.unknown = false;
      await tap(t, 'OK');
      expect(
        s.commands.where((c) => c.contains('systemctl restart')),
        hasLength(1),
      );
      await t.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'FreeBSD inventory and logs, docker and explicit Kubernetes context approval',
    (t) async {
      final s = await open(t, os: 'FreeBSD');
      expect(find.text('FreeBSD'), findsOneWidget);
      await tap(t, 'Processes');
      expect(find.text('cron'), findsOneWidget);
      await tap(t, 'Services');
      expect(find.text('sshd'), findsOneWidget);
      await tap(t, 'Docker');
      await tap(t, 'web');
      await tap(t, 'Logs');
      expect(s.commands.last, 'exec /bin/sh -s');
      expect(s.inputs.last, contains('docker logs --tail 150'));
      expect(s.inputs.last, endsWith("'${'f' * 64}' 2>&1\n"));
      Navigator.of(t.element(find.text('Server log'))).pop();
      await t.pumpAndSettle();
      await tap(t, 'Kubernetes');
      expect(s.commands.last, contains('current-context'));
      expect(s.commands.any((s) => s.contains('get pods')), isFalse);
      await tap(t, 'Show pods');
      await tap(t, 'api-1');
      await tap(t, 'proxy');
      expect(s.commands.last, contains("logs -n 'apps' 'api-1' -c 'proxy'"));
      Navigator.of(t.element(find.text('Server log'))).pop();
      await t.pumpAndSettle();
      await tap(t, 'Logs');
      await tap(t, 'auth.log');
      expect(s.commands.last, contains('/var/log/auth.log'));
      await t.pumpWidget(const SizedBox.shrink());
    },
  );
}
