import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/operations.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/ui/operations.dart';

class Fake extends SshSession {
  final calls = <String>[];
  String? prompt;
  int? code = 0;
  bool live = true;
  Future<void>? gate;
  @override
  bool get connected => live;
  @override
  Future<CommandResult> execute(
    String command, {
    Duration timeout = const Duration(seconds: 15),
    int limit = 131072,
    String? input,
  }) async {
    calls.add(command);
    prompt = input;
    if (gate != null) await gate;
    return CommandResult(
      stdout: command == agentCommand
          ? 'Inspect disks.\n\x60\x60\x60sh\ndf -h\n\x60\x60\x60'
          : 'ok',
      stderr: '',
      exitCode: code,
    );
  }
}

Host host(int n) => Host(
  id: 'h$n',
  name: 'Lab $n',
  host: '192.0.2.$n',
  user: 'dev',
  group: 'Lab',
);

void main() {
  test('only single visible commands are eligible for review', () {
    expect(suggestion('Run:\n\x60\x60\x60sh\ndf -h\n\x60\x60\x60'), 'df -h');
    for (final cmd in [
      'a\nb',
      'x\rtest',
      'x\u202eabc',
      '\x1b[0m',
      '\u200b',
      'x' * 520,
    ]) {
      expect(suggestion('\x60\x60\x60sh\n$cmd\n\x60\x60\x60'), isNull);
    }
    expect(
      suggestion(
        '\x60\x60\x60\na\n\x60\x60\x60\n\x60\x60\x60\nb\n\x60\x60\x60',
      ),
      isNull,
    );
    expect(validCommand('rm\npwd'), isFalse);
  });
  test(
    'three channels at a time; replaced sessions skipped, no exit code remains unknown',
    () async {
      final gate = Completer<void>();
      final all = List.generate(
        5,
        (i) => (host(i), Fake()..gate = gate.future),
      );
      all[0].$2.code = null;
      all[1].$2.code = 42;
      final current = List<Target>.of(all);
      final outcomes = <String, Outcome>{};
      final done = executeSelection(
        List.of(all),
        'uptime',
        current: () => current,
        cancelled: () => false,
        update: (p, r) => outcomes[p.$1.id] = r.outcome,
      );
      expect(all.where((p) => p.$2.calls.isNotEmpty), hasLength(3));
      current[3] = (host(3), Fake());
      gate.complete();
      await done;
      expect(outcomes, {
        'h0': Outcome.unknown,
        'h1': Outcome.failed,
        'h2': Outcome.success,
        'h3': Outcome.skipped,
        'h4': Outcome.success,
      });
      expect(all[3].$2.calls, isEmpty);
      for (final p in all) p.$2.close();
    },
  );
  testWidgets(
    'phone: desktop request, editable proposal and separate execution approval',
    (tester) async {
      tester.view.physicalSize = const Size(320, 680);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final target = Fake(), pc = Fake();
      final hosts = [(host(1), target), (host(2), pc)];
      await tester.pumpWidget(
        MaterialApp(
          home: OperationsPage(
            host: hosts.first.$1,
            session: target,
            targets: () => hosts,
            agent: true,
          ),
        ),
      );
      await tester.pumpAndSettle();
      Future<void> tap(Finder item) async {
        await tester.ensureVisible(item);
        await tester.pumpAndSettle();
        await tester.tap(item);
        await tester.pumpAndSettle();
      }

      await tap(find.byType(DropdownButtonFormField<Target>));
      await tap(find.textContaining('192.0.2.2').last);
      await tester.enterText(find.byType(TextField).first, 'Check disk space');
      await tap(find.text('Ask Codex'));
      expect(pc.calls, isEmpty);
      await tap(find.text('Send'));
      expect(pc.calls, [agentCommand]);
      expect(pc.prompt, contains('Check disk space'));
      expect(pc.prompt, isNot(contains('192.0.2.1')));
      expect(target.calls, isEmpty);
      await tap(find.text('Review command'));
      expect(target.calls, isEmpty);
      await tap(find.text('Review and run'));
      expect(target.calls, isEmpty);
      await tap(find.text('Cancel'));
      expect(target.calls, isEmpty);
      await tap(find.text('Review and run'));
      await tap(find.text('Run'));
      expect(target.calls, ['df -h']);
      expect(pc.calls, [agentCommand]);
      await tester.pumpWidget(const SizedBox.shrink());
      target.close();
      pc.close();
    },
  );
}
