import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:xterm/xterm.dart';

import '../models.dart';
import '../ssh.dart';
import 'editor.dart';
import 'style.dart';
import 'workspace.dart';

/// The stopped terminal has no input handlers. Reconnect creates a fresh PTY.
class Disconnected extends StatefulWidget {
  const Disconnected({
    this.error,
    required this.host,
    required this.session,
    required this.reconnect,
    required this.close,
    super.key,
  });

  final Host host;
  final Object? error;
  final SshSession session;
  final VoidCallback reconnect, close;

  @override
  State<Disconnected> createState() => _DisconnectedState();
}

class _DisconnectedState extends State<Disconnected> {
  final controller = TerminalController();

  @override
  void dispose() {
    controller.dispose();
    super.dispose();
  }

  Future<void> copy() async {
    final selection = controller.selection;
    if (selection == null) {
      context.notify(
        context.tr(
          'Select terminal text first.',
          'Сначала выделите текст в терминале.',
        ),
      );
      return;
    }
    await Clipboard.setData(
      ClipboardData(text: widget.session.terminal.buffer.getText(selection)),
    );
    if (mounted) controller.clearSelection();
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    return Padding(
      padding: const EdgeInsets.all(8),
      child: LayoutBuilder(
        builder: (context, box) {
          final short = box.maxHeight < 250;
          return Column(
            children: [
              ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: box.maxHeight * (short ? 0.65 : 0.55),
                ),
                child: SingleChildScrollView(
                  child: Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              t('SSH disconnected', 'SSH отключён'),
                              style: Theme.of(context).textTheme.titleMedium
                                  ?.copyWith(color: context.colors.error),
                            ),
                            Text(
                              address(widget.host),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                            if (widget.error case final error?)
                              Text(
                                context.error(error),
                                style: Theme.of(context).textTheme.bodySmall
                                    ?.copyWith(color: context.colors.error),
                              ),
                          ],
                        ),
                      ),
                      IconButton(
                        onPressed: copy,
                        icon: const Icon(Icons.copy_rounded),
                        tooltip: t('Copy', 'Копировать'),
                      ),
                      if (short)
                        IconButton(
                          onPressed: widget.reconnect,
                          icon: const Icon(Icons.refresh),
                          tooltip: t('Reconnect', 'Переподключиться'),
                        ),
                      IconButton(
                        onPressed: widget.close,
                        icon: const Icon(Icons.close),
                        tooltip: t('Close tab', 'Закрыть вкладку'),
                      ),
                    ],
                  ),
                ),
              ),
              Expanded(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(14),
                  child: TerminalView(
                    widget.session.terminal,
                    controller: controller,
                    readOnly: true,
                    hardwareKeyboardOnly: true,
                    theme: terminalPalette(
                      context.colors,
                      context.display.terminalPalette,
                    ),
                    textStyle: TerminalStyle(
                      fontSize: context.display.terminalFont.toDouble(),
                    ),
                    padding: const EdgeInsets.all(8),
                  ),
                ),
              ),
              if (!short)
                ConstrainedBox(
                  constraints: BoxConstraints(maxHeight: box.maxHeight * 0.42),
                  child: SingleChildScrollView(
                    child: Column(
                      children: [
                        Padding(
                          padding: const EdgeInsets.symmetric(vertical: 8),
                          child: Text(
                            t(
                              'Read-only. Reconnecting opens a new shell without replaying commands.',
                              'Только просмотр. Откроется новая оболочка без повтора команд.',
                            ),
                            style: Theme.of(context).textTheme.bodySmall,
                          ),
                        ),
                        SizedBox(
                          width: double.infinity,
                          child: FilledButton.icon(
                            onPressed: widget.reconnect,
                            icon: const Icon(Icons.refresh),
                            label: Text(t('Reconnect', 'Переподключиться')),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}
