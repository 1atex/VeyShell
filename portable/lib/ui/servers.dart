import 'package:flutter/material.dart';

import '../library.dart';
import '../models.dart';
import 'editor.dart';
import 'style.dart';

class Servers extends StatefulWidget {
  const Servers(
    this.book, {
    required this.connected,
    required this.connect,
    required this.sync,
    super.key,
  });
  final HostLibrary book;
  final Set<String> connected;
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
      '${address(host)}\n\n$detail',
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
        await widget.book.remove(host.id);
      } else {
        await widget.book.save(host, const Credentials());
      }
      if (mounted) context.notify(t('Done', 'Готово'));
    } catch (e) {
      if (mounted) context.notify(context.error(e));
    }
  }

  Widget badge(Host h) => CircleAvatar(
    backgroundColor: widget.connected.contains(h.id)
        ? const Color(0xffb6c9aa)
        : context.colors.primary,
    foregroundColor: widget.connected.contains(h.id)
        ? const Color(0xff23331f)
        : context.colors.onPrimary,
    child: Icon(
      widget.connected.contains(h.id) ? Icons.terminal : Icons.dns_outlined,
    ),
  );

  Widget details(Host h, {bool sheet = false}) {
    final t = context.tr;
    final busy = widget.connected.contains(h.id);
    void launch(VoidCallback action) {
      if (sheet) Navigator.pop(context);
      action();
    }

    return Panel(
      color: context.colors.primaryContainer,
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
          Text(h.name, style: Theme.of(context).textTheme.titleLarge),
          SelectableText(address(h)),
          const SizedBox(height: 14),
          Wrap(
            spacing: 8,
            runSpacing: 4,
            children: [
              FilledButton.icon(
                onPressed: () => launch(() => widget.connect(h, false)),
                icon: const Icon(Icons.terminal),
                label: Text(busy ? t('Resume', 'Вернуться') : 'SSH'),
              ),
              FilledButton.tonalIcon(
                onPressed: () => launch(() => widget.connect(h, true)),
                icon: const Icon(Icons.folder_outlined),
                label: const Text('SFTP'),
              ),
            ],
          ),
          const SizedBox(height: 14),
          Text(
            h.fingerprint == null
                ? t(
                    'Fingerprint requested on first connection',
                    'Отпечаток при первом входе',
                  )
                : t('Trusted host key', 'Доверенный ключ сервера'),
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
                    CircleAvatar(
                      radius: 38,
                      backgroundColor: c.colors.primaryContainer,
                      child: Icon(
                        Icons.dns_outlined,
                        size: 38,
                        color: c.colors.onPrimaryContainer,
                      ),
                    ),
                    const SizedBox(height: 18),
                    Text(
                      t('Your first server', 'Первый сервер'),
                      style: Theme.of(c).textTheme.headlineSmall,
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
                    add,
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
                    '${t("Servers", "Серверы")}  ${hosts.length}',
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
                              icon: const Icon(Icons.power_settings_new),
                              selectedIcon: const Icon(Icons.check),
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
                                  child: Text(
                                    t('No matches', 'Ничего не найдено'),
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
                                                  leading: badge(h),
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
                                                    icon: const Icon(
                                                      Icons.terminal,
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
