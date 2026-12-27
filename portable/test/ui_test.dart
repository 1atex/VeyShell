import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/main.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/ui/workspace.dart';
import 'package:veyshell/ui/style.dart';

const hosts = [
  Host(
    id: 'a',
    name: 'Build runner',
    host: '192.0.2.13',
    user: 'deployer',
    group: 'Development',
  ),
  Host(
    id: 'b',
    name: 'Preview',
    host: '192.0.2.14',
    user: 'deployer',
    group: 'Development',
  ),
  Host(
    id: 'c',
    name: 'API gateway',
    host: '192.0.2.10',
    user: 'deployer',
    group: 'Production',
  ),
  Host(
    id: 'd',
    name: 'PostgreSQL',
    host: '192.0.2.12',
    user: 'deployer',
    group: 'Production',
  ),
  Host(
    id: 'e',
    name: 'Web server',
    host: '192.0.2.11',
    user: 'deployer',
    group: 'Production',
  ),
  Host(
    id: 'f',
    name: 'Database',
    host: '192.0.2.15',
    user: 'deployer',
    group: 'Staging',
  ),
  Host(
    id: 'g',
    name: 'Worker',
    host: '192.0.2.16',
    user: 'deployer',
    group: 'Staging',
  ),
];

class DemoBook extends ChangeNotifier implements HostLibrary {
  DemoBook(this.hosts);
  @override
  final List<Host> hosts;
  @override
  Future<void> load() async {}
  @override
  String newId() => 'demo';
  @override
  bool get linked => false;
  @override
  Future<Credentials> credentials(String id) async => const Credentials();
  @override
  Future<void> save(Host host, Credentials credentials) async {
    hosts.removeWhere((h) => h.id == host.id);
    hosts.add(host);
    notifyListeners();
  }

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

const snapshots = String.fromEnvironment('VEY_PREVIEW');
final boundary = GlobalKey();

Future<void> snapshot(WidgetTester tester, String name) async {
  if (snapshots.isEmpty) return;
  await tester.runAsync(() async {
    final box =
        boundary.currentContext!.findRenderObject()! as RenderRepaintBoundary;
    final image = await box.toImage();
    final data = await image.toByteData(format: ui.ImageByteFormat.png);
    await File('$snapshots/$name.png').writeAsBytes(data!.buffer.asUint8List());
    image.dispose();
  });
}

Future<void> start(WidgetTester tester, Size size, Widget app) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(RepaintBoundary(key: boundary, child: app));
  await tester.pumpAndSettle();
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  if (snapshots.isNotEmpty && Platform.isWindows) {
    setUpAll(() async {
      final icons = FontLoader('MaterialIcons');
      icons.addFont(rootBundle.load('fonts/MaterialIcons-Regular.otf'));
      await icons.load();
      for (final name in ['Roboto', 'monospace', 'RobotoMono']) {
        final loader = FontLoader(name);
        final data = await File(
          'C:/Windows/Fonts/${name == "Roboto" ? "segoeui" : "consola"}.ttf',
        ).readAsBytes();
        loader.addFont(Future.value(ByteData.view(data.buffer)));
        await loader.load();
      }
    });
  }

  testWidgets('phone: create profile, group, SSH prompt and cancel', (
    tester,
  ) async {
    final book = DemoBook([]);
    await start(tester, const Size(390, 844), VeyShell(library: book));
    await snapshot(tester, 'first');
    await tester.tap(find.text('New server'));
    await tester.pumpAndSettle();
    final fields = find.byType(TextFormField);
    await tester.enterText(fields.at(0), 'Atlas');
    await tester.enterText(fields.at(1), 'atlas.test');
    await tester.enterText(fields.at(3), 'dev');
    await tester.enterText(fields.at(4), 'QA');
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(book.hosts.single.host, 'atlas.test');
    expect(find.text('QA'), findsOneWidget);
    await tester.tap(find.text('Atlas'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('SSH'));
    // The cancellable connection spinner stays mounted behind this modal.
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('SSH login'), findsOneWidget);
    await tester.tap(find.text('Key'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Open key file'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('Atlas'), findsOneWidget);
  });

  testWidgets('compact sync requires consent and empty library for recovery', (
    tester,
  ) async {
    await start(
      tester,
      const Size(360, 720),
      VeyShell(library: DemoBook([...hosts])),
    );
    await snapshot(tester, 'phone');
    await tester.tap(find.text('Sync'));
    await tester.pumpAndSettle();
    await snapshot(tester, 'sync');
    await tester.tap(find.text('Link with key'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
    await tester.tap(find.text('Create vault'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
  });

  testWidgets(
    'desktop displays SSH and SFTP, allows search and locale switch',
    (tester) async {
      await start(
        tester,
        const Size(1280, 840),
        VeyShell(library: DemoBook([...hosts])),
      );
      expect(find.text('SFTP'), findsOneWidget);
      await snapshot(tester, 'linux');
      await tester.enterText(find.byType(TextField), 'PostgreSQL');
      await tester.pumpAndSettle();
      expect(find.text('Build runner'), findsNothing);
      expect(find.text('PostgreSQL'), findsNWidgets(3));
      await tester.tap(find.byIcon(Icons.settings_outlined));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Русский'));
      await tester.pumpAndSettle();
      expect(find.text('Новый сервер'), findsOneWidget);
    },
  );

  testWidgets('terminal adapts between desktop and phone with command strip', (
    tester,
  ) async {
    final session = SshSession();
    session.terminal.write(
      'deployer@atlas:~\$ docker compose ps\r\nNAME       STATUS\r\natlas-api  Up 4 days\r\ndeployer@atlas:~\$ ',
    );
    await start(
      tester,
      const Size(390, 760),
      MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: veyTheme(true),
        home: Scaffold(
          body: Workspace(
            session: session,
            host: hosts.first,
            files: false,
            toggle: () {},
            disconnect: () {},
          ),
        ),
      ),
    );
    expect(find.text('Esc'), findsOneWidget);
    await snapshot(tester, 'terminal');
    tester.view.physicalSize = const Size(1024, 680);
    await tester.pumpAndSettle();
    expect(find.text('Esc'), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
    session.close();
  });
}
