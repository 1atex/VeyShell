import 'dart:io';
import 'vault_test.dart' show Memory, Remote;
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
import 'package:xterm/xterm.dart' show TerminalView;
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

class _File implements RemoteEntry {
  _File(this.path, [this.isDirectory = false]);
  @override
  final String path;
  @override
  final bool isDirectory;
  @override
  String get name => path.split('/').last;
  @override
  bool get isLink => false;
  @override
  int? get size => isDirectory ? null : 1872;
  @override
  DateTime? get modified => null;
}

class _Files extends SshSession {
  @override
  Future<String> home() async => '/srv/web';
  @override
  Future<List<RemoteEntry>> list(String path) async => path == '/srv/web'
      ? [
          _File('/srv/web/assets', true),
          _File('/srv/web/public', true),
          _File('/srv/web/src', true),
          _File('/srv/web/compose.yaml'),
          _File('/srv/web/nginx.conf'),
        ]
      : [_File('$path/index.html')];
}

class DemoBook extends HostLibrary {
  DemoBook(this.hosts) : super(local: Memory(), transport: Remote());
  @override
  final List<Host> hosts;
  @override
  String newId() => 'demo';
  @override
  bool get linked => false;
  @override
  bool get canJoin => hosts.isEmpty;
  @override
  Future<Credentials> credentials(String id) async => const Credentials();
  @override
  Future<void> save(
    Host host,
    Credentials credentials, {
    Host? expected,
  }) async {
    hosts.removeWhere((h) => h.id == host.id);
    hosts.add(host);
    notifyListeners();
  }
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

  testWidgets(
    'appearance responds to phone, desktop and system theme changes',
    (tester) async {
      final book = DemoBook([...hosts]);
      await start(tester, const Size(360, 780), VeyShell(library: book));
      Future<void> tap(Finder item) async {
        await tester.ensureVisible(item);
        await tester.pumpAndSettle();
        await tester.tap(item);
        await tester.pumpAndSettle();
      }

      await tap(find.byIcon(Icons.settings_outlined));
      await tap(find.text('Appearance'));
      await tap(find.text('Rose'));
      expect(book.palette, 'rose');
      await tester.drag(find.text('Rose'), const Offset(0, 280));
      await tester.pumpAndSettle();
      await snapshot(tester, 'appearance');
      await tap(find.text('Compact lists'));
      expect(book.compact, true);
      await tap(find.byTooltip('Increase font size'));
      expect(book.terminalFont, 15);
      await tap(find.text('Paper'));
      expect(book.terminalPalette, 'paper');
      tester.view.physicalSize = const Size(1240, 780);
      await tester.pumpAndSettle();
      await tap(find.text('System'));
      expect(book.appearance, 'system');
      addTearDown(tester.platformDispatcher.clearPlatformBrightnessTestValue);
      tester.platformDispatcher.platformBrightnessTestValue = Brightness.light;
      await tester.pumpAndSettle();
      expect(
        tester.element(find.text('System')).colors.brightness,
        Brightness.light,
      );
      await snapshot(tester, 'appearance-wide');
      tester.platformDispatcher.platformBrightnessTestValue = Brightness.dark;
      await tester.pumpAndSettle();
      expect(
        tester.element(find.text('System')).colors.brightness,
        Brightness.dark,
      );
      await tester.tap(find.byType(BackButton));
      await tester.pumpAndSettle();
      await snapshot(tester, 'compact');
      await tap(find.byIcon(Icons.settings_outlined));
      await tap(find.text('Appearance'));
      await tap(find.byTooltip('Reset appearance'));
      await tap(find.text('Reset'));
      expect(book.compact, false);
      expect(book.terminalFont, 14);
      expect(book.terminalPalette, 'match');
      expect(book.appearance, 'dark');
      expect(book.palette, 'mint');
    },
  );

  testWidgets('Russian settings and account menu on a narrow phone', (
    tester,
  ) async {
    final book = DemoBook([]);
    await start(tester, const Size(320, 680), VeyShell(library: book));
    await book.theme('ocean', russian: true);
    await tester.pumpAndSettle();
    await tester.tap(find.byIcon(Icons.settings_outlined));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Оформление'));
    await tester.pumpAndSettle();
    expect(find.text('Светлая'), findsOneWidget);
    await tester.tap(find.text('Светлая'));
    await tester.pumpAndSettle();
    expect(book.appearance, 'light');
    await snapshot(tester, 'appearance-ru');
    await tester.tap(find.byType(BackButton));
    await tester.pumpAndSettle();
    await tester.tap(find.byIcon(Icons.settings_outlined));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Аккаунт и синхронизация'));
    await tester.pumpAndSettle();
    expect(find.text('Войти через Google'), findsOneWidget);
    await snapshot(tester, 'sync-ru');
  });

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

  testWidgets('SFTP browse and desktop split keep the active directory', (
    tester,
  ) async {
    final session = _Files();
    session.terminal.write(
      'deployer@atlas:/srv/web \$ docker compose ps\r\n\r\nNAME       STATUS       PORTS\r\natlas-web  Up 4 days    443/tcp\r\natlas-api  Up 4 days    8080/tcp\r\n\r\ndeployer@atlas:/srv/web \$ ',
    );
    await start(
      tester,
      const Size(1050, 600),
      MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: veyTheme(true),
        home: Scaffold(
          body: Workspace(
            session: session,
            host: hosts.first,
            files: true,
            toggle: () {},
            disconnect: () {},
          ),
        ),
      ),
    );
    expect(find.text('assets'), findsOneWidget);
    await snapshot(tester, 'split');
    await tester.tap(find.text('public'));
    await tester.pumpAndSettle();
    expect(find.text('index.html'), findsOneWidget);
    tester.view.physicalSize = const Size(320, 600);
    await tester.pumpAndSettle();
    expect(find.text('index.html'), findsOneWidget);
    await tester.tap(find.byTooltip('Parent folder'));
    await tester.pumpAndSettle();
    expect(find.text('compose.yaml'), findsOneWidget);
    await tester.tap(find.text('public'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('web'));
    await tester.pumpAndSettle();
    expect(find.text('compose.yaml'), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
    session.close();
  });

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
        builder: (_, child) => DisplayScope(
          options: (compact: true, terminalFont: 16, terminalPalette: 'solar'),
          child: child!,
        ),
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
    final terminal = tester.widget<TerminalView>(find.byType(TerminalView));
    expect(terminal.textStyle.fontSize, 16);
    expect(terminal.theme.background, const Color(0xff002b36));
    await snapshot(tester, 'terminal');
    tester.view.physicalSize = const Size(1024, 680);
    await tester.pumpAndSettle();
    expect(find.text('Esc'), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
    session.close();
  });
}
