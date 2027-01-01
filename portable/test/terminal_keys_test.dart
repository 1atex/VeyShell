import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/ui/workspace.dart';

void main() {
  testWidgets(
    'phone shortcuts send one key to the PTY and keep selectors visible',
    (tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(320, 560);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPhysicalSize);
      final session = SshSession();
      addTearDown(session.close);
      final output = <String>[];
      session.terminal.onOutput = output.add;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Workspace(
              host: const Host(
                id: 'a',
                name: 'Test',
                host: 'localhost',
                user: 'test',
              ),
              session: session,
              files: false,
              toggle: () {},
              disconnect: () {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      Future<void> press(String label, [String? expected]) async {
        final button = find.widgetWithText(TextButton, label);
        if (expected != null) {
          await tester.ensureVisible(button);
          await tester.pumpAndSettle();
        }
        await tester.tap(button);
        await tester.pumpAndSettle();
        expect(output, [if (expected != null) expected], reason: label);
        output.clear();
      }

      await press('Esc', '\x1b');
      await press('Tab', '\t');
      await press('Ctrl C', '\x03');
      await press('Ctrl');
      await press('Ctrl O', '\x0f');
      await press('Ctrl R', '\x12');
      await press('Ctrl W', '\x17');
      await press('Ctrl D', '\x04');
      await press('Ctrl L', '\x0c');
      await press('Fn');
      const functionKeys = [
        '\x1bOP',
        '\x1bOQ',
        '\x1bOR',
        '\x1bOS',
        '\x1b[15~',
        '\x1b[17~',
        '\x1b[18~',
        '\x1b[19~',
        '\x1b[20~',
        '\x1b[21~',
        '\x1b[23~',
        '\x1b[24~',
      ];
      for (final (index, code) in functionKeys.indexed) {
        await press('F${index + 1}', code);
      }
      await press('Fn');
      expect(find.text('Esc').hitTestable(), findsOneWidget);
      await press('↑', '\x1b[A');
      await press('Ins', '\x1b[2~');
      await press('Del', '\x1b[3~');
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );
}
