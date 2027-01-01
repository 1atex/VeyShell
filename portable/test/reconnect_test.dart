import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/main.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/ui/workspace.dart';
import 'package:veyshell/ui/files.dart';
import 'package:xterm/xterm.dart' show TerminalView;

import 'ui_test.dart' show DemoBook, hosts;

class _Book extends DemoBook {
  _Book() : super(hostsForTest);
  static List<Host> get hostsForTest => hosts.take(2).toList();
  @override
  Future<Credentials> credentials(String id) async =>
      const Credentials(password: 'test-login');
}

class _Session extends SshSession {
  bool live = false;
  final sent = <String>[];
  final bool fail;
  _Session(this.fail);

  @override
  bool get connected => live;
  @override
  Future<void> connect(
    Host host,
    Credentials credentials, {
    required Future<bool> Function(String fingerprint) confirmHostKey,
  }) async {
    if (fail) throw SshFailure.network;
    live = true;
    terminal.write('Output from ${host.name}');
    terminal.onOutput = sent.add;
  }

  @override
  Future<String> home() async => '/home/demo';
  @override
  Future<List<RemoteEntry>> list(String path) async => [];
  @override
  void close() {
    live = false;
    super.close();
  }
}

void main() {
  testWidgets(
    'a closed SSH tab never redirects input, and retry does not replay commands',
    (tester) async {
      tester.view.physicalSize = const Size(360, 720);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final book = _Book();
      final attempts = <_Session>[];
      await tester.pumpWidget(
        VeyShell(
          library: book,
          newSession: () {
            attempts.add(_Session(attempts.length == 2));
            return attempts.last;
          },
        ),
      );
      await tester.pumpAndSettle();
      Future<void> tap(Finder item) async {
        await tester.ensureVisible(item);
        await tester.pumpAndSettle();
        await tester.tap(item);
        await tester.pumpAndSettle();
      }

      await tap(find.byTooltip('Connect over SSH').first);
      await tap(find.text('SFTP'));
      await tap(find.byType(BackButton));
      await tap(find.text('Preview'));
      await tap(find.text('SSH'));
      expect(attempts, hasLength(2));
      await tap(find.widgetWithText(ChoiceChip, 'Build runner'));
      expect(find.byType(FilesPane), findsOneWidget);
      await tester.drag(find.byType(ChoiceChip).first, const Offset(-210, 0));
      await tester.pumpAndSettle();
      await tap(find.widgetWithText(ChoiceChip, 'Preview'));
      expect(find.byType(FilesPane), findsNothing);
      final old = attempts.last;
      old.terminal.onOutput!('command');
      old.close();
      await tester.pumpAndSettle();
      void checkOffline() {
        expect(find.byType(Workspace), findsNothing);
        final view = tester.widget<TerminalView>(find.byType(TerminalView));
        expect(view.readOnly, isTrue);
        expect(view.terminal, same(old.terminal));
        expect(view.terminal.buffer.getText(), contains('Output from Preview'));
        expect(view.terminal.onOutput, isNull);
        expect(attempts.first.connected, isTrue);
        expect(attempts.first.sent, isEmpty);
      }

      checkOffline();
      await tap(find.text('Reconnect'));
      checkOffline();
      expect(find.text('Cannot reach the SSH server'), findsOneWidget);
      await tap(find.text('Reconnect'));
      expect(attempts, hasLength(4));
      expect(
        tester.widget<Workspace>(find.byType(Workspace)).session,
        same(attempts.last),
      );
      expect(attempts.last.sent, isEmpty);
      expect(old.sent, ['command']);
      attempts.last.close();
      await tester.pumpAndSettle();
      await tap(find.byTooltip('Close tab'));
      expect(find.byType(Workspace), findsNothing);
      expect(attempts.first.connected, isTrue);
      await tester.pumpWidget(const SizedBox.shrink());
      book.dispose();
    },
  );
}
