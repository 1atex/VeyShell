import 'package:flutter/material.dart';

import '../library.dart';
import '../models.dart';
import 'editor.dart';
import 'style.dart';

class Servers extends StatefulWidget {
  const Servers(
    this.book, {
    required this.connected,
    required this.offline,
    required this.review,
    required this.route,
    required this.connect,
    required this.sync,
    super.key,
  });
  final HostLibrary book;
  final Set<String> connected;
  final Set<String> offline;
  final ValueChanged<Host> review;
  final ValueChanged<Host> route;
  final void Function(Host, bool) connect;
  final VoidCallback sync;
  @override
  State<Servers> createState() => _ServersState();
}

class _ServersState extends State<Servers> {
  final search = TextEditingController();
  final closed = <String>{};
  String? selected;
  bool live = false;

  @override
  void dispose() {
    search.dispose();
    super.dispose();
  }

  Future<void> edit([Host? h]) async {
    final saved = await Navigator.push<Host>(
      context,
      MaterialPageRoute(builder: (_) => ProfileEditor(widget.book, host: h)),
    );
    if (mounted && saved != null) {
      setState(() {
        search.clear();
        live = false;
        selected = saved.id;
        closed.remove(saved.group);
      });
    }
  }

  Future<void> change(Host host, bool remove) async {
    final t = context.tr;
    final action = remove
        ? t('Delete server', 'Удалить сервер')
        : t('Forget credentials', 'Забыть данные входа');
    final detail = remove
        ? t(
            'Remove this profile and its saved credentials?',
            'Удалить профиль и сохранённые данные входа?',
          )
        : t(
            'Keep the server and its trusted fingerprint. Ask for credentials next time.',
            'Профиль и отпечаток сохранятся. При следующем входе потребуется пароль или ключ.',
          );
    if (!await confirm(
      context,
      action,
      '${address(host)}\n\n$detail' +
          (widget.book.linked && (remove || widget.book.syncSecrets)
              ? t(
                  '\n\nSync may also remove this data on other devices.',
                  '\n\nПри синхронизации эти данные могут удалиться и на других устройствах.',
                )
              : ''),
      action,
      destructive: true,
    ))
      return;
    if (!mounted) return;
    try {
      if (!widget.book.hosts.contains(host)) {
        throw const LibraryError('staleEditor');
      }
      if (remove) {
        await widget.book.remove(host.id, expected: host);
      } else {
        await widget.book.save(host, const Credentials(), expected: host);
      }
      if (mounted) context.notify(t('Done', 'Готово'));
    } catch (e) {
      if (mounted) context.notify(context.error(e));
    }
  }

  Widget badge(Host h) {
    final active = widget.connected.contains(h.id);
    final colors = context.colors;
    return Badge(
      isLabelVisible: active,
      backgroundColor: colors.primary,
      smallSize: 10,
      child: Container(
        width: context.display.compact ? 34 : 42,
        height: context.display.compact ? 34 : 42,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(
            context.display.compact ? 10 : 14,
          ),
          color: active ? colors.primaryContainer : colors.surfaceContainerHigh,
        ),
        child: Icon(
          active ? Icons.terminal_rounded : Icons.dns_outlined,
          semanticLabel: active ? context.tr('Connected', 'Подключён') : null,
          color: active ? colors.primary : colors.onSurfaceVariant,
          size: 21,
        ),
      ),
    );
  }

  Widget details(Host h, {bool sheet = false}) {
    final t = context.tr;
    final busy = widget.connected.contains(h.id);
    final disconnected = widget.offline.contains(h.id);
    void launch(VoidCallback action) {
      if (sheet) Navigator.pop(context);
      action();
    }

    return Panel(
      color: context.colors.surfaceContainer,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              badge(h),
              const Spacer(),
              IconButton(
                onPressed: () => launch(() => edit(h)),
                tooltip: t('Edit', 'Изменить'),
                icon: const Icon(Icons.edit_outlined),
              ),
              PopupMenuButton<bool>(
                onSelected: (remove) => launch(() => change(h, remove)),
                itemBuilder: (_) => [
                  PopupMenuItem(
                    value: false,
                    child: Text(t('Forget credentials', 'Забыть данные входа')),
                  ),
                  PopupMenuItem(
                    value: true,
                    child: Text(t('Delete server', 'Удалить сервер')),
                  ),
                ],
              ),
            ],
          ),
          const SizedBox(height: 12),
          Text(
            h.name,
            style: Theme.of(
              context,
            ).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
          ),
          const SizedBox(height: 4),
          SelectableText(
            address(h),
            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: context.colors.onSurfaceVariant,
            ),
          ),
          const SizedBox(height: 14),
          Wrap(
            spacing: 8,
            runSpacing: 4,
            children: [
              FilledButton.icon(
                onPressed: () => launch(() => widget.connect(h, false)),
                icon: const Icon(Icons.terminal),
                label: Text(
                  disconnected
                      ? t('Reconnect', 'Переподключиться')
                      : busy
                      ? t('Resume', 'Вернуться')
                      : 'SSH',
                ),
              ),
              FilledButton.tonalIcon(
                onPressed: () => launch(() => widget.connect(h, true)),
                icon: const Icon(Icons.folder_outlined),
                label: const Text('SFTP'),
              ),
              if (disconnected)
                TextButton.icon(
                  onPressed: () => launch(() => widget.review(h)),
                  icon: const Icon(Icons.history),
                  label: Text(
                    t('Last terminal output', 'Последний вывод терминала'),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 14),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton.icon(
              icon: const Icon(Icons.alt_route_rounded),
              label: Text(t('Proxy & jump hosts', 'Прокси и переходы SSH')),
              onPressed: () => launch(() => widget.route(h)),
            ),
          ),
          Divider(color: context.colors.outlineVariant),
          const SizedBox(height: 8),
          Row(
            children: [
              Icon(
                h.fingerprint == null
                    ? Icons.shield_outlined
                    : Icons.verified_user_outlined,
                size: 19,
                color: context.colors.secondary,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  h.fingerprint == null
                      ? t(
                          'Fingerprint requested on first connection',
                          'Отпечаток при первом входе',
                        )
                      : t('Trusted host key', 'Доверенный ключ сервера'),
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            ],
          ),
          if (h.fingerprint != null)
            SelectableText(
              h.fingerprint!,
              style: const TextStyle(fontFamily: 'monospace', fontSize: 13),
            ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (c, box) {
      final t = c.tr;
      final wide = box.maxWidth >= 820;
      final hosts = widget.book.hosts;
      final compact = c.display.compact;
      final query = search.text.trim().toLowerCase();
      final groups = <String, List<Host>>{};
      for (final h in hosts) {
        if (live && !widget.connected.contains(h.id)) continue;
        if (!'${h.name} ${address(h)} ${h.group}'.toLowerCase().contains(query))
          continue;
        (groups[h.group] ??= []).add(h);
      }
      final shown = groups.values.expand((g) => g);
      final current =
          shown.where((h) => h.id == selected).firstOrNull ?? shown.firstOrNull;
      final add = FilledButton.icon(
        onPressed: () => edit(),
        icon: const Icon(Icons.add),
        label: Text(t('New server', 'Новый сервер')),
      );
      if (hosts.isEmpty) {
        return Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(20),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 460),
              child: Panel(
                padding: 26,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    ExcludeSemantics(
                      child: SizedBox(
                        width: 160,
                        height: 96,
                        child: Stack(
                          alignment: Alignment.center,
                          children: [
                            Transform.rotate(
                              angle: -.14,
                              child: Container(
                                width: 108,
                                height: 75,
                                decoration: BoxDecoration(
                                  color: c.colors.secondaryContainer,
                                  borderRadius: BorderRadius.circular(20),
                                ),
                              ),
                            ),
                            Container(
                              width: 104,
                              height: 68,
                              padding: const EdgeInsets.all(14),
                              decoration: BoxDecoration(
                                color: c.colors.primaryContainer,
                                borderRadius: BorderRadius.circular(18),
                              ),
                              child: Icon(
                                Icons.terminal_rounded,
                                size: 40,
                                color: c.colors.primary,
                              ),
                            ),
                            Positioned(
                              right: 8,
                              bottom: 3,
                              child: CircleAvatar(
                                radius: 19,
                                backgroundColor: c.colors.primary,
                                child: Icon(
                                  Icons.dns_rounded,
                                  size: 21,
                                  color: c.colors.onPrimary,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(height: 18),
                    Text(
                      t('Your first server', 'Первый сервер'),
                      style: Theme.of(c).textTheme.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                      textAlign: TextAlign.center,
                    ),
                    const SizedBox(height: 10),
                    Text(
                      t(
                        'Connect over SSH and browse files over SFTP. No account required.',
                        'Подключитесь по SSH и работайте с файлами по SFTP. Аккаунт не нужен.',
                      ),
                      textAlign: TextAlign.center,
                    ),
                    const SizedBox(height: 18),
                    SizedBox(width: double.infinity, height: 48, child: add),
                    const SizedBox(height: 6),
                    TextButton.icon(
                      onPressed: widget.sync,
                      icon: const Icon(Icons.cloud_sync_outlined),
                      label: Text(
                        t(
                          'Sync from another device',
                          'Синхронизация с другим устройством',
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      }
      return Padding(
        padding: EdgeInsets.all(wide ? 24 : 12),
        child: Column(
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    '${t("Servers", "Серверы")}  ${query.isEmpty && !live ? hosts.length : '${shown.length}/${hosts.length}'}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(c).textTheme.headlineSmall?.copyWith(
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
                if (wide)
                  add
                else
                  IconButton.filled(
                    onPressed: () => edit(),
                    icon: const Icon(Icons.add),
                    tooltip: t('New server', 'Новый сервер'),
                  ),
              ],
            ),
            const SizedBox(height: 10),
            Expanded(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(
                    child: Column(
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: TextField(
                                controller: search,
                                onChanged: (_) => setState(() {}),
                                decoration: InputDecoration(
                                  isDense: true,
                                  hintText: t(
                                    'Name, address or group',
                                    'Имя, адрес или группа',
                                  ),
                                  prefixIcon: const Icon(Icons.search),
                                  suffixIcon: query.isEmpty
                                      ? null
                                      : IconButton(
                                          onPressed: () =>
                                              setState(search.clear),
                                          icon: const Icon(Icons.close),
                                          tooltip: t('Clear', 'Очистить'),
                                        ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            IconButton.filledTonal(
                              isSelected: live,
                              icon: const Icon(Icons.filter_list_rounded),
                              selectedIcon: const Icon(
                                Icons.filter_list_off_rounded,
                              ),
                              tooltip: t(
                                'Connected only',
                                'Только подключённые',
                              ),
                              onPressed: () => setState(() => live = !live),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Expanded(
                          child: groups.isEmpty
                              ? Center(
                                  child: SingleChildScrollView(
                                    child: Column(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        Icon(
                                          live
                                              ? Icons.cloud_off_outlined
                                              : Icons.search_off,
                                          size: 34,
                                          color: c.colors.onSurfaceVariant,
                                        ),
                                        const SizedBox(height: 10),
                                        Text(
                                          live && widget.connected.isEmpty
                                              ? t(
                                                  'No active sessions',
                                                  'Нет активных подключений',
                                                )
                                              : t(
                                                  'No matches',
                                                  'Ничего не найдено',
                                                ),
                                        ),
                                        TextButton(
                                          onPressed: () => setState(() {
                                            live = false;
                                            search.clear();
                                          }),
                                          child: Text(
                                            t(
                                              'Show all servers',
                                              'Показать все серверы',
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                )
                              : ListView(
                                  children: [
                                    for (final group in groups.entries) ...[
                                      ListTile(
                                        dense: true,
                                        contentPadding:
                                            const EdgeInsets.symmetric(
                                              horizontal: 6,
                                            ),
                                        leading: Icon(
                                          closed.contains(group.key)
                                              ? Icons.folder_outlined
                                              : Icons.folder_open,
                                        ),
                                        title: Text(
                                          group.key.isEmpty
                                              ? t('Ungrouped', 'Без группы')
                                              : group.key,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: Theme.of(c)
                                              .textTheme
                                              .labelLarge
                                              ?.copyWith(
                                                color:
                                                    c.colors.onSurfaceVariant,
                                              ),
                                        ),
                                        trailing: Text(
                                          group.value.length.toString(),
                                        ),
                                        onTap: () => setState(() {
                                          if (!closed.remove(group.key))
                                            closed.add(group.key);
                                        }),
                                      ),
                                      if (!closed.contains(group.key))
                                        for (final h in group.value)
                                          Padding(
                                            padding: const EdgeInsets.only(
                                              bottom: 4,
                                            ),
                                            child: AnimatedContainer(
                                              duration: const Duration(
                                                milliseconds: 170,
                                              ),
                                              curve: Curves.easeOutCubic,
                                              clipBehavior: Clip.antiAlias,
                                              decoration: BoxDecoration(
                                                color:
                                                    h.id == current?.id && wide
                                                    ? c.colors.primaryContainer
                                                    : c.colors.surfaceContainer,
                                                borderRadius:
                                                    BorderRadius.circular(
                                                      h.id == current?.id &&
                                                              wide
                                                          ? 32
                                                          : 16,
                                                    ),
                                              ),
                                              child: Material(
                                                type: MaterialType.transparency,
                                                child: ListTile(
                                                  dense: compact,
                                                  visualDensity: compact
                                                      ? VisualDensity.compact
                                                      : VisualDensity.standard,
                                                  contentPadding:
                                                      EdgeInsets.only(
                                                        left: compact ? 8 : 14,
                                                        right: 6,
                                                      ),
                                                  horizontalTitleGap: 12,
                                                  leading: badge(h),
                                                  titleTextStyle: Theme.of(c)
                                                      .textTheme
                                                      .titleSmall
                                                      ?.copyWith(
                                                        color:
                                                            c.colors.onSurface,
                                                        fontWeight:
                                                            FontWeight.w700,
                                                      ),
                                                  subtitleTextStyle: Theme.of(c)
                                                      .textTheme
                                                      .bodySmall
                                                      ?.copyWith(
                                                        color: c
                                                            .colors
                                                            .onSurfaceVariant,
                                                      ),
                                                  title: Text(
                                                    h.name,
                                                    maxLines: 1,
                                                    overflow:
                                                        TextOverflow.ellipsis,
                                                  ),
                                                  subtitle: Text(
                                                    address(h),
                                                    maxLines: 1,
                                                    overflow:
                                                        TextOverflow.ellipsis,
                                                  ),
                                                  trailing: IconButton(
                                                    icon: Icon(
                                                      widget.connected.contains(
                                                            h.id,
                                                          )
                                                          ? Icons
                                                                .arrow_forward_rounded
                                                          : Icons
                                                                .terminal_rounded,
                                                      color: c.colors.primary,
                                                    ),
                                                    tooltip: t(
                                                      'Connect over SSH',
                                                      'Подключиться по SSH',
                                                    ),
                                                    onPressed: () => widget
                                                        .connect(h, false),
                                                  ),
                                                  onTap: () {
                                                    setState(
                                                      () => selected = h.id,
                                                    );
                                                    if (!wide)
                                                      showModalBottomSheet<
                                                        void
                                                      >(
                                                        context: c,
                                                        isScrollControlled:
                                                            true,
                                                        useSafeArea: true,
                                                        builder: (_) => SafeArea(
                                                          child:
                                                              SingleChildScrollView(
                                                                child: details(
                                                                  h,
                                                                  sheet: true,
                                                                ),
                                                              ),
                                                        ),
                                                      );
                                                  },
                                                ),
                                              ),
                                            ),
                                          ),
                                    ],
                                  ],
                                ),
                        ),
                      ],
                    ),
                  ),
                  if (wide && current != null) ...[
                    const SizedBox(width: 18),
                    SizedBox(
                      width: 300,
                      child: SingleChildScrollView(child: details(current)),
                    ),
                  ],
                ],
              ),
            ),
          ],
        ),
      );
    },
  );
}
