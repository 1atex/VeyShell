import 'package:flutter/material.dart';

import '../library.dart';
import 'style.dart';
import 'workspace.dart' show terminalPalette;

class AppearancePage extends StatelessWidget {
  const AppearancePage(this.book, {super.key});
  final HostLibrary book;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: book,
    builder: (c, _) {
      final t = c.tr;
      final dark = c.colors.brightness == Brightness.dark;
      Future<void> save({
        String? palette,
        String? mode,
        bool? compact,
        int? size,
        String? terminal,
      }) async {
        try {
          await book.theme(
            palette ?? book.palette,
            appearance: mode,
            compact: compact,
            terminalFont: size,
            terminalPalette: terminal,
          );
        } catch (e) {
          if (c.mounted) c.notify(c.error(e));
        }
      }

      Widget heading(IconData icon, String name) => Padding(
        padding: const EdgeInsets.only(bottom: 16),
        child: Row(
          children: [
            Icon(icon, size: 22, color: c.colors.primary),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                name,
                style: Theme.of(
                  c,
                ).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700),
              ),
            ),
          ],
        ),
      );

      final interface = Panel(
        padding: 16,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            heading(Icons.palette_outlined, t('Interface', 'Интерфейс')),
            _Options(
              count: 3,
              minWidth: 78,
              children: [
                for (final (mode, icon, name) in [
                  (
                    'system',
                    Icons.brightness_auto_outlined,
                    t('System', 'Система'),
                  ),
                  ('light', Icons.light_mode_outlined, t('Light', 'Светлая')),
                  ('dark', Icons.dark_mode_outlined, t('Dark', 'Тёмная')),
                ])
                  _Choice(
                    selected: book.appearance == mode,
                    onTap: () => save(mode: mode),
                    name: name,
                    child: Icon(
                      icon,
                      color: book.appearance == mode
                          ? c.colors.primary
                          : c.colors.onSurfaceVariant,
                      size: 22,
                    ),
                  ),
              ],
            ),
            const SizedBox(height: 20),
            _Options(
              count: 3,
              minWidth: 78,
              children: [
                for (final (id, label) in [
                  ('mint', t('Mint', 'Мята')),
                  ('ocean', t('Ocean', 'Океан')),
                  ('violet', t('Violet', 'Фиалка')),
                  ('amber', t('Amber', 'Янтарь')),
                  ('rose', t('Rose', 'Роза')),
                  ('graphite', t('Graphite', 'Графит')),
                ])
                  _Choice(
                    name: label,
                    selected: id == book.palette,
                    onTap: () => save(palette: id),
                    child: _PaletteSample(
                      veyTheme(dark, id).colorScheme,
                      id == book.palette,
                    ),
                  ),
              ],
            ),
            const SizedBox(height: 10),
            SwitchListTile.adaptive(
              contentPadding: EdgeInsets.zero,
              value: book.compact,
              onChanged: (v) => save(compact: v),
              title: Text(t('Compact lists', 'Компактные списки')),
              subtitle: Text(t('Servers and SFTP', 'Серверы и SFTP')),
            ),
          ],
        ),
      );

      final scheme = terminalPalette(c.colors, book.terminalPalette);
      final terminal = Panel(
        padding: 16,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            heading(Icons.terminal_rounded, t('Terminal', 'Терминал')),
            Container(
              padding: const EdgeInsets.all(14),
              decoration: BoxDecoration(
                color: scheme.background,
                borderRadius: BorderRadius.circular(16),
                border: Border.all(color: c.colors.outlineVariant),
              ),
              child: ExcludeSemantics(
                child: Text.rich(
                  TextSpan(
                    children: [
                      TextSpan(
                        text: 'dev@edge ',
                        style: TextStyle(color: scheme.cursor),
                      ),
                      TextSpan(
                        text: '~ ',
                        style: TextStyle(color: scheme.blue),
                      ),
                      const TextSpan(text: 'ls\n'),
                      TextSpan(
                        text: 'bin  src  ',
                        style: TextStyle(color: scheme.blue),
                      ),
                      const TextSpan(text: 'test.sh\n'),
                      TextSpan(
                        text: '> _',
                        style: TextStyle(color: scheme.cursor),
                      ),
                    ],
                  ),
                  style: TextStyle(
                    fontFamily: 'monospace',
                    fontSize: book.terminalFont.toDouble(),
                    color: scheme.foreground,
                    height: 1.55,
                  ),
                ),
              ),
            ),
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(child: Text(t('Font size', 'Шрифт'))),
                IconButton.filledTonal(
                  onPressed: book.terminalFont > 11
                      ? () => save(size: book.terminalFont - 1)
                      : null,
                  icon: const Icon(Icons.remove),
                  tooltip: t('Decrease font size', 'Уменьшить шрифт'),
                ),
                Semantics(
                  liveRegion: true,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                    child: Text(
                      '${book.terminalFont}',
                      style: Theme.of(c).textTheme.titleMedium,
                    ),
                  ),
                ),
                IconButton.filledTonal(
                  onPressed: book.terminalFont < 22
                      ? () => save(size: book.terminalFont + 1)
                      : null,
                  icon: const Icon(Icons.add),
                  tooltip: t('Increase font size', 'Увеличить шрифт'),
                ),
              ],
            ),
            const SizedBox(height: 16),
            _Options(
              count: 2,
              minWidth: 106,
              children: [
                for (final (id, label) in [
                  ('match', t('Match app', 'Как в приложении')),
                  ('carbon', t('Carbon', 'Уголь')),
                  ('solar', t('Lagoon', 'Лагуна')),
                  ('paper', t('Paper', 'Бумага')),
                ])
                  _Choice(
                    name: label,
                    selected: book.terminalPalette == id,
                    onTap: () => save(terminal: id),
                    child: _ShellSample(id),
                  ),
              ],
            ),
          ],
        ),
      );
      return Scaffold(
        appBar: AppBar(
          title: Text(t('Appearance', 'Оформление')),
          actions: [
            IconButton(
              tooltip: t('Reset appearance', 'Сбросить оформление'),
              icon: const Icon(Icons.restart_alt),
              onPressed: () async {
                if (await confirm(
                      c,
                      t('Reset appearance?', 'Сбросить оформление?'),
                      t(
                        'Restore the dark Mint theme, regular lists and a 14 pt terminal.',
                        'Вернуть тёмную тему «Мята», обычные списки и шрифт терминала 14 пт.',
                      ),
                      t('Reset', 'Сбросить'),
                    ) &&
                    c.mounted) {
                  await save(
                    palette: 'mint',
                    mode: 'dark',
                    compact: false,
                    size: 14,
                    terminal: 'match',
                  );
                }
              },
            ),
          ],
        ),
        body: SafeArea(
          child: LayoutBuilder(
            builder: (c, box) {
              final wide = box.maxWidth >= 780;
              return SingleChildScrollView(
                padding: EdgeInsets.all(wide ? 24 : 12),
                child: Center(
                  child: ConstrainedBox(
                    constraints: BoxConstraints(maxWidth: wide ? 940 : 500),
                    child: wide
                        ? Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Expanded(child: interface),
                              const SizedBox(width: 18),
                              Expanded(child: terminal),
                            ],
                          )
                        : Column(
                            children: [
                              interface,
                              const SizedBox(height: 12),
                              terminal,
                            ],
                          ),
                  ),
                ),
              );
            },
          ),
        ),
      );
    },
  );
}

class _Options extends StatelessWidget {
  const _Options({
    required this.count,
    required this.minWidth,
    required this.children,
  });
  final int count;
  final double minWidth;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (c, box) {
      final n =
          ((box.maxWidth + 6) /
                  (MediaQuery.textScalerOf(c).scale(minWidth) + 6))
              .floor()
              .clamp(1, count);
      final width = (box.maxWidth - 6 * (n - 1)) / n;
      return Wrap(
        spacing: 6,
        runSpacing: 6,
        children: [
          for (final option in children) SizedBox(width: width, child: option),
        ],
      );
    },
  );
}

class _Choice extends StatelessWidget {
  const _Choice({
    required this.name,
    required this.selected,
    required this.onTap,
    required this.child,
  });
  final String name;
  final Widget child;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return Semantics(
      selected: selected,
      button: true,
      child: Material(
        clipBehavior: Clip.antiAlias,
        color: selected ? colors.primaryContainer : colors.surfaceContainerHigh,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(16),
          side: selected
              ? BorderSide(color: colors.primary, width: 1.5)
              : BorderSide.none,
        ),
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 9),
            child: Column(
              children: [
                ExcludeSemantics(child: child),
                const SizedBox(height: 6),
                Text(
                  name,
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                    color: selected ? colors.primary : colors.onSurface,
                    fontWeight: selected ? FontWeight.bold : FontWeight.w500,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _ShellSample extends StatelessWidget {
  const _ShellSample(this.id);
  final String id;
  @override
  Widget build(BuildContext context) {
    final theme = terminalPalette(context.colors, id);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: theme.background,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          Icon(Icons.chevron_right, size: 18, color: theme.cursor),
          Container(height: 11, width: 6, color: theme.foreground),
          const Spacer(),
          for (final color in [theme.green, theme.blue, theme.magenta])
            Icon(Icons.circle, size: 10, color: color),
        ],
      ),
    );
  }
}

class _PaletteSample extends StatelessWidget {
  const _PaletteSample(this.colors, this.selected);
  final ColorScheme colors;
  final bool selected;
  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.all(7),
    decoration: BoxDecoration(
      borderRadius: BorderRadius.circular(10),
      color: colors.surface,
    ),
    child: Column(
      children: [
        Row(
          children: [
            Icon(Icons.terminal_rounded, size: 17, color: colors.primary),
            const Spacer(),
            Icon(
              selected ? Icons.check_circle : Icons.circle,
              size: selected ? 17 : 10,
              color: colors.primary,
            ),
          ],
        ),
        const SizedBox(height: 6),
        for (final color in [colors.primary, colors.secondary])
          Padding(
            padding: const EdgeInsets.only(bottom: 3),
            child: Row(
              children: [
                Icon(Icons.circle, color: color, size: 7),
                const SizedBox(width: 5),
                Expanded(
                  child: Container(
                    height: 5,
                    decoration: BoxDecoration(
                      color: color.withAlpha(95),
                      borderRadius: BorderRadius.circular(8),
                    ),
                  ),
                ),
              ],
            ),
          ),
      ],
    ),
  );
}
