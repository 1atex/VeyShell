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

TerminalTheme terminalPalette(ColorScheme colors, [String name = 'match']) {
  final (bg, fg, accent, blue) = switch (name) {
    'carbon' => (
      const Color(0xff101216),
      const Color(0xffe0e5ef),
      const Color(0xff6de2be),
      const Color(0xff91baff),
    ),
    'solar' => (
      const Color(0xff002b36),
      const Color(0xffb1c7c9),
      const Color(0xff4bd6bb),
      const Color(0xff82cbfc),
    ),
    'paper' => (
      const Color(0xfff7f4ec),
      const Color(0xff272c37),
      const Color(0xff08635d),
      const Color(0xff1d5698),
    ),
    _ => (colors.surface, colors.onSurface, colors.primary, colors.secondary),
  };
  final light = ThemeData.estimateBrightnessForColor(bg) == Brightness.light;
  Color shade(int dark, int white) =>
      Color(0xff000000 | (light ? white : dark));
  return TerminalTheme(
    cursor: accent,
    selection: blue.withAlpha(76),
    background: bg,
    foreground: fg,
    black: const Color(0xff171b20),
    red: shade(0xff9689, 0xa13430),
    green: shade(0x9fe5b0, 0x23662d),
    yellow: shade(0xffcf78, 0x89510a),
    blue: blue,
    magenta: shade(0xe4acf5, 0x76308c),
    cyan: shade(0x8dded9, 0x036873),
    white: shade(0xd9dfe6, 0x454954),
    brightBlack: shade(0x909da7, 0x636a75),
    brightRed: shade(0xffb3ac, 0xb21611),
    brightGreen: shade(0xc4efc6, 0x19720b),
    brightYellow: shade(0xffdfb0, 0x975e0a),
    brightBlue: shade(0xb2ddff, 0x164bbe),
    brightMagenta: shade(0xe6cbff, 0x8029a5),
    brightCyan: shade(0xa5f2e7, 0x00636a),
    brightWhite: shade(0xffffff, 0x2a2b33),
    searchHitBackground: const Color(0xff324559),
    searchHitBackgroundCurrent: const Color(0xff704a2a),
    searchHitForeground: const Color(0xffffffff),
  );
}

class Workspace extends StatefulWidget {
  const Workspace({
    super.key,
    required this.session,
    required this.host,
    required this.files,
    required this.toggle,
    required this.disconnect,
    this.tool,
    this.opening = false,
  });
  final SshSession session;
  final Host host;
  final bool files;
  final bool opening;
  final ValueChanged<String>? tool;
  final VoidCallback toggle, disconnect;

  @override
  State<Workspace> createState() => _WorkspaceState();
}

class _WorkspaceState extends State<Workspace> {
  Future<void> tools() async {
    view.currentState?.closeKeyboard();
    FocusScope.of(context).unfocus();
    final t = context.tr;
    final choice = await showModalBottomSheet<String>(
      context: context,
      showDragHandle: true,
      useSafeArea: true,
      isScrollControlled: true,
      builder: (c) => SafeArea(
        child: SingleChildScrollView(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 18),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                ListTile(
                  title: Text(
                    widget.host.name,
                    style: Theme.of(c).textTheme.titleLarge,
                  ),
                  subtitle: Text(address(widget.host)),
                ),
                const SizedBox(height: 8),
                for (final (id, icon, title, detail) in [
                  (
                    'monitor',
                    Icons.monitor_heart_outlined,
                    t('Overview', 'Обзор'),
                    t(
                      'Resources, services, containers and logs',
                      'Ресурсы, службы, контейнеры и журналы',
                    ),
                  ),
                  (
                    'commands',
                    Icons.terminal,
                    t('Commands', 'Команды'),
                    t(
                      'Snippets and selected SSH sessions',
                      'Сниппеты и выбранные SSH-сессии',
                    ),
                  ),
                  (
                    'tunnels',
                    Icons.swap_horiz_rounded,
                    t('SSH tunnels', 'SSH-туннели'),
                    t(
                      'Forward ports or start a local SOCKS proxy',
                      'Проброс портов и локальный SOCKS-прокси',
                    ),
                  ),
                  (
                    'agent',
                    Icons.auto_awesome_outlined,
                    t('Desktop agent', 'Агент на ПК'),
                    t(
                      'Review a Codex proposal before running it',
                      'Проверить предложение Codex перед запуском',
                    ),
                  ),
                ])
                  Padding(
                    padding: const EdgeInsets.only(bottom: 6),
                    child: Material(
                      color: c.colors.surfaceContainerHigh,
                      borderRadius: BorderRadius.circular(20),
                      clipBehavior: Clip.antiAlias,
                      child: ListTile(
                        leading: Icon(icon, color: c.colors.primary),
                        title: Text(title),
                        subtitle: Text(detail),
                        trailing: const Icon(Icons.chevron_right),
                        onTap: () => Navigator.pop(c, id),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
    if (mounted && choice != null) widget.tool?.call(choice);
  }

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

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (c, box) {
      final wide = box.maxWidth >= 790 && !widget.session.fileOnly;
      final showFiles = widget.files || widget.session.fileOnly;
      final visible = wide || !showFiles;
      final mobile = Platform.isIOS || Platform.isAndroid;
      final short = box.maxHeight < 218;
      final t = c.tr;
      final showKeys = visible && (mobile || !wide) && box.maxHeight > 110;
      final terminal = Container(
        clipBehavior: Clip.antiAlias,
        foregroundDecoration: BoxDecoration(
          borderRadius: BorderRadius.circular(18),
          border: Border.all(color: c.colors.outlineVariant),
        ),
        decoration: BoxDecoration(borderRadius: BorderRadius.circular(18)),
        child: TerminalView(
          widget.session.terminal,
          key: view,
          controller: controller,
          onKeyEvent: intercept,
          theme: terminalPalette(c.colors, c.display.terminalPalette),
          padding: const EdgeInsets.all(8),
          autofocus: !mobile,
          textStyle: TerminalStyle(fontSize: c.display.terminalFont.toDouble()),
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
                          Icons.terminal_rounded,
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
                            style: Theme.of(c).textTheme.titleMedium?.copyWith(
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                          Text(
                            address(widget.host),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(c).textTheme.bodySmall?.copyWith(
                              color: c.colors.onSurfaceVariant,
                            ),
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
                  if (widget.tool != null && !widget.session.fileOnly)
                    IconButton.filledTonal(
                      tooltip: t('Server tools', 'Инструменты сервера'),
                      onPressed: tools,
                      icon: const Icon(Icons.grid_view_rounded),
                    ),
                  FilledButton.tonalIcon(
                    onPressed: widget.opening
                        ? null
                        : () {
                            if (!wide && !widget.files)
                              view.currentState?.closeKeyboard();
                            widget.toggle();
                          },
                    icon: widget.opening
                        ? const SizedBox.square(
                            dimension: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : Icon(
                            showFiles ? Icons.terminal : Icons.folder_outlined,
                          ),
                    label: Text(
                      showFiles ? (wide ? t('Hide', 'Скрыть') : 'SSH') : 'SFTP',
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
                      child: FilesPane(widget.session, host: widget.host),
                    ),
                ],
              ),
            ),
            if (showKeys) _TerminalKeys(widget.session.terminal),
          ],
        ),
      );
    },
  );
}

enum _KeyRow { navigation, control, function }

class _TerminalKeys extends StatefulWidget {
  const _TerminalKeys(this.terminal);
  final Terminal terminal;

  @override
  State<_TerminalKeys> createState() => _TerminalKeysState();
}

class _TerminalKeysState extends State<_TerminalKeys> {
  _KeyRow row = _KeyRow.navigation;

  static const navigation = {
    'Esc': TerminalKey.escape,
    'Tab': TerminalKey.tab,
    'Ctrl C': TerminalKey.keyC,
    '←': TerminalKey.arrowLeft,
    '↑': TerminalKey.arrowUp,
    '↓': TerminalKey.arrowDown,
    '→': TerminalKey.arrowRight,
    'Home': TerminalKey.home,
    'End': TerminalKey.end,
    'PgUp': TerminalKey.pageUp,
    'PgDn': TerminalKey.pageDown,
    'Ins': TerminalKey.insert,
    'Del': TerminalKey.delete,
  };
  static const control = {
    'Ctrl O': TerminalKey.keyO,
    'Ctrl R': TerminalKey.keyR,
    'Ctrl W': TerminalKey.keyW,
    'Ctrl D': TerminalKey.keyD,
    'Ctrl L': TerminalKey.keyL,
    'Ctrl A': TerminalKey.keyA,
    'Ctrl E': TerminalKey.keyE,
    'Ctrl U': TerminalKey.keyU,
    'Ctrl K': TerminalKey.keyK,
    'Ctrl Z': TerminalKey.keyZ,
    'Ctrl X': TerminalKey.keyX,
    'Ctrl C': TerminalKey.keyC,
  };
  static const function = {
    'F1': TerminalKey.f1,
    'F2': TerminalKey.f2,
    'F3': TerminalKey.f3,
    'F4': TerminalKey.f4,
    'F5': TerminalKey.f5,
    'F6': TerminalKey.f6,
    'F7': TerminalKey.f7,
    'F8': TerminalKey.f8,
    'F9': TerminalKey.f9,
    'F10': TerminalKey.f10,
    'F11': TerminalKey.f11,
    'F12': TerminalKey.f12,
  };

  @override
  Widget build(BuildContext context) {
    final keys = switch (row) {
      _KeyRow.navigation => navigation,
      _KeyRow.control => control,
      _KeyRow.function => function,
    };
    final colors = context.colors;
    final style = TextButton.styleFrom(
      minimumSize: const Size(44, 44),
      padding: const EdgeInsets.symmetric(horizontal: 8),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(11)),
      backgroundColor: colors.surfaceContainerHigh,
      foregroundColor: colors.onSurface,
    );

    Widget selector(_KeyRow target, String label, String hint) {
      final selected = row == target;
      return Semantics(
        selected: selected,
        child: Tooltip(
          message: hint,
          child: TextButton(
            style: style.copyWith(
              backgroundColor: WidgetStatePropertyAll(
                selected ? colors.primary : colors.primaryContainer,
              ),
              foregroundColor: WidgetStatePropertyAll(
                selected ? colors.onPrimary : colors.onPrimaryContainer,
              ),
            ),
            onPressed: () => setState(() {
              row = selected ? _KeyRow.navigation : target;
            }),
            child: Text(label),
          ),
        ),
      );
    }

    // Keep the selectors reachable even after scrolling to F12. The system
    // keyboard stays in its normal mode, only these shortcuts send Ctrl.
    return SizedBox(
      height: 48,
      child: Row(
        spacing: 4,
        children: [
          selector(
            _KeyRow.control,
            'Ctrl',
            context.tr('Ctrl shortcuts', 'Сочетания с Ctrl'),
          ),
          selector(
            _KeyRow.function,
            'Fn',
            context.tr('Function keys', 'Функциональные клавиши'),
          ),
          Expanded(
            child: SingleChildScrollView(
              key: ValueKey(row),
              scrollDirection: Axis.horizontal,
              child: Row(
                spacing: 4,
                children: [
                  for (final entry in keys.entries)
                    TextButton(
                      style: style,
                      onPressed: () => widget.terminal.keyInput(
                        entry.value,
                        ctrl:
                            row == _KeyRow.control ||
                            entry.value == TerminalKey.keyC,
                      ),
                      child: Text(entry.key),
                    ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
