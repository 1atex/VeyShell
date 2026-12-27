import 'dart:async';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:xterm/xterm.dart';

import '../models.dart';
import '../ssh.dart';
import 'editor.dart';
import 'files.dart';
import 'style.dart';

TerminalTheme terminalPalette(ColorScheme colors) => TerminalTheme(
  cursor: colors.brightness == Brightness.dark
      ? colors.primary
      : const Color(0xffadc5dc),
  selection: colors.secondary.withAlpha(94),
  background: colors.brightness == Brightness.dark
      ? Color.lerp(colors.surface, Colors.black, .16)!
      : const Color(0xff101621),
  foreground: Color(0xffd9dfe6),
  black: Color(0xff171b20),
  red: Color(0xffefa8a5),
  green: Color(0xffb6c9aa),
  yellow: Color(0xffdcc89f),
  blue: Color(0xff9bc7ec),
  magenta: Color(0xffc7b2e8),
  cyan: Color(0xff9ecacb),
  white: Color(0xffd9dfe6),
  brightBlack: Color(0xff909da7),
  brightRed: Color(0xffffb3ac),
  brightGreen: Color(0xffc4efc6),
  brightYellow: Color(0xffffdfb0),
  brightBlue: Color(0xffb2ddff),
  brightMagenta: Color(0xffe6cbff),
  brightCyan: Color(0xffa5f2e7),
  brightWhite: Color(0xffffffff),
  searchHitBackground: Color(0xff324559),
  searchHitBackgroundCurrent: Color(0xff704a2a),
  searchHitForeground: Color(0xffffffff),
);

class Workspace extends StatefulWidget {
  const Workspace({
    super.key,
    required this.session,
    required this.host,
    required this.files,
    required this.toggle,
    required this.disconnect,
  });
  final SshSession session;
  final Host host;
  final bool files;
  final VoidCallback toggle, disconnect;

  @override
  State<Workspace> createState() => _WorkspaceState();
}

class _WorkspaceState extends State<Workspace> {
  final view = GlobalKey<TerminalViewState>();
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
    final text = widget.session.terminal.buffer.getText(selection);
    await Clipboard.setData(ClipboardData(text: text));
    if (mounted) controller.clearSelection();
  }

  Future<void> paste() async {
    final data = (await Clipboard.getData(Clipboard.kTextPlain))?.text;
    if (data == null || data.isEmpty || !mounted) return;
    if (data.length > 65536 ||
        RegExp(r'[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]').hasMatch(data)) {
      context.notify(
        context.tr(
          'Clipboard too large or contains control codes.',
          'В буфере слишком много текста или есть управляющие коды.',
        ),
      );
      return;
    }
    if (RegExp(r'[\r\n]').hasMatch(data)) {
      final ok = await confirm(
        context,
        context.tr(
          'Pasting can run commands',
          'Вставка может запустить команды',
        ),
        data,
        context.tr('Paste', 'Вставить'),
        destructive: true,
      );
      if (!ok || !mounted) return;
    }
    widget.session.terminal.paste(data);
  }

  KeyEventResult intercept(FocusNode _, KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (event.logicalKey == LogicalKeyboardKey.keyV &&
        (keyboard.isControlPressed || keyboard.isMetaPressed)) {
      if (event is KeyDownEvent) unawaited(paste());
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Widget keys() {
    const rows = <String, String>{
      'Esc': '\x1b',
      'Tab': '\t',
      'Ctrl C': '\x03',
      'Ctrl D': '\x04',
      'Ctrl L': '\x0c',
      '←': '\x1b[D',
      '↑': '\x1b[A',
      '↓': '\x1b[B',
      '→': '\x1b[C',
      'Home': '\x1b[H',
      'End': '\x1b[F',
      'PgUp': '\x1b[5~',
      'PgDn': '\x1b[6~',
    };
    return SizedBox(
      height: 48,
      child: ListView(
        scrollDirection: Axis.horizontal,
        children: [
          for (final entry in rows.entries)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 2),
              child: TextButton(
                style: TextButton.styleFrom(
                  minimumSize: const Size(44, 40),
                  backgroundColor: context.colors.surfaceContainerHigh,
                ),
                onPressed: () => widget.session.send(entry.value),
                child: Text(entry.key),
              ),
            ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (c, box) {
      final wide = box.maxWidth >= 790;
      final showFiles = widget.files;
      final visible = wide || !showFiles;
      final mobile = Platform.isIOS || Platform.isAndroid;
      final short = box.maxHeight < 218;
      final t = c.tr;
      final showKeys = visible && (mobile || !wide) && box.maxHeight > 110;
      final terminal = ClipRRect(
        borderRadius: BorderRadius.circular(18),
        child: TerminalView(
          widget.session.terminal,
          key: view,
          controller: controller,
          onKeyEvent: intercept,
          theme: terminalPalette(c.colors),
          padding: const EdgeInsets.all(8),
          autofocus: !mobile,
          textStyle: TerminalStyle(fontSize: wide ? 15 : 13),
        ),
      );
      return Padding(
        padding: EdgeInsets.all(wide ? 12 : 5),
        child: Column(
          children: [
            if (!short || (showFiles && box.maxHeight >= 100))
              Row(
                children: [
                  if (wide)
                    Padding(
                      padding: const EdgeInsets.only(left: 4, right: 4),
                      child: CircleAvatar(
                        radius: 20,
                        backgroundColor: c.colors.primaryContainer,
                        child: Icon(
                          Icons.terminal,
                          size: 20,
                          color: c.colors.primary,
                        ),
                      ),
                    ),
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            widget.host.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(c).textTheme.titleMedium,
                          ),
                          Text(
                            address(widget.host),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(c).textTheme.bodySmall,
                          ),
                        ],
                      ),
                    ),
                  ),
                  if (visible && wide) ...[
                    IconButton(
                      onPressed: copy,
                      tooltip: t('Copy', 'Копировать'),
                      icon: const Icon(Icons.copy_outlined),
                    ),
                    IconButton(
                      onPressed: paste,
                      tooltip: t('Paste', 'Вставить'),
                      icon: const Icon(Icons.content_paste),
                    ),
                  ],
                  FilledButton.tonalIcon(
                    onPressed: () {
                      if (!wide && !widget.files)
                        view.currentState?.closeKeyboard();
                      widget.toggle();
                    },
                    icon: Icon(
                      widget.files ? Icons.terminal : Icons.folder_outlined,
                    ),
                    label: Text(
                      widget.files
                          ? (wide ? t('Hide', 'Скрыть') : 'SSH')
                          : 'SFTP',
                    ),
                  ),
                  PopupMenuButton<String>(
                    onSelected: (key) {
                      switch (key) {
                        case 'copy':
                          unawaited(copy());
                        case 'paste':
                          unawaited(paste());
                        case 'disconnect':
                          widget.disconnect();
                      }
                    },
                    itemBuilder: (_) => [
                      if (visible && !wide) ...[
                        PopupMenuItem(
                          value: 'copy',
                          child: Text(t('Copy', 'Копировать')),
                        ),
                        PopupMenuItem(
                          value: 'paste',
                          child: Text(t('Paste', 'Вставить')),
                        ),
                      ],
                      PopupMenuItem(
                        value: 'disconnect',
                        child: Text(t('Disconnect', 'Отключить')),
                      ),
                    ],
                  ),
                ],
              ),
            if (!short) const SizedBox(height: 8),
            Expanded(
              child: Row(
                children: [
                  if (visible) Expanded(child: terminal),
                  if (showFiles && wide) const SizedBox(width: 8),
                  if (showFiles)
                    SizedBox(
                      width: wide ? 320 : box.maxWidth - 10,
                      child: FilesPane(widget.session),
                    ),
                ],
              ),
            ),
            if (showKeys) keys(),
          ],
        ),
      );
    },
  );
}
