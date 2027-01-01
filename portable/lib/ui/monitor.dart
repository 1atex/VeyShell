import 'dart:async';
import 'package:flutter/material.dart';
import '../models.dart';
import '../monitor.dart';
import '../monitor_queries.dart';
import '../ssh.dart';
import 'editor.dart' show address;
import 'monitor_charts.dart';
import 'style.dart';

part 'monitor_details.dart';

String _error(BuildContext c, Object error) {
  final t = c.tr;
  return switch (error) {
    MonitorError.platform => t(
      'Monitoring supports Linux and FreeBSD.',
      'Мониторинг доступен для Linux и FreeBSD.',
    ),
    MonitorError.malformed => t(
      'Unexpected response format.',
      'Неизвестный формат ответа.',
    ),
    MonitorError.tooLarge => t(
      'Response exceeds the size limit.',
      'Ответ превышает допустимый размер.',
    ),
    MonitorError.unavailable => t(
      'Check permissions and installed tools.',
      'Проверьте права и наличие утилит.',
    ),
    MonitorError.failed => t(
      'The server reported a failure. Check the target.',
      'Сервер вернул ошибку. Проверьте состояние объекта.',
    ),
    MonitorError.unknown => t(
      'Result unknown. Check the target before retrying.',
      'Результат неизвестен. Проверьте состояние перед повтором.',
    ),
    _ => c.error(error),
  };
}

class MonitorPage extends StatefulWidget {
  final Host host;
  final SshSession session;
  const MonitorPage({required this.host, required this.session, super.key});
  @override
  State<MonitorPage> createState() => _MonitorPageState();
}

class _MonitorPageState extends State<MonitorPage> with WidgetsBindingObserver {
  late final queries = MonitorQueries(widget.session);
  final history = <MonitorPoint>[];
  final search = TextEditingController();
  List<MonitorRow> rows = [];
  List<String> logs = [];
  MonitorPlatform? platform;
  MonitorSection section = MonitorSection.overview;
  DateTime? timestamp;
  Object? failure;
  String? cluster;
  bool clusterApproved = false;
  bool secondaryLog = false, byMemory = false;
  bool busy = false, changing = false, queued = false, foreground = true;
  int interval = 5, generation = 0;
  Timer? timer;
  late final StreamSubscription<void> _closed;

  bool get available =>
      mounted &&
      foreground &&
      widget.session.connected &&
      (ModalRoute.of(context)?.isCurrent ?? true);

  bool get periodic =>
      section == MonitorSection.overview || section == MonitorSection.processes;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    final state = WidgetsBinding.instance.lifecycleState;
    foreground = state == null || state == AppLifecycleState.resumed;
    // The SSH session normally outlives this page. Drop its listener on exit
    // so it can't retain the dashboard's log buffer or chart history.
    _closed = widget.session.done.asStream().listen((_) {
      if (!mounted) return;
      timer?.cancel();
      setState(() {
        generation++;
        failure = SshFailure.disconnected;
      });
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => refresh());
  }

  @override
  void dispose() {
    timer?.cancel();
    unawaited(_closed.cancel());
    WidgetsBinding.instance.removeObserver(this);
    search.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final resumed = state == AppLifecycleState.resumed;
    if (foreground == resumed) return;
    foreground = resumed;
    if (!foreground) {
      generation++;
      timer?.cancel();
    } else if (periodic && interval > 0) {
      if (available) {
        refresh();
      } else {
        schedule();
      }
    }
  }

  void schedule() {
    timer?.cancel();
    if (!mounted ||
        !foreground ||
        !periodic ||
        interval == 0 ||
        !widget.session.connected)
      return;
    timer = Timer(Duration(seconds: interval), () {
      if (available) {
        refresh();
      } else {
        schedule();
      }
    });
  }

  Future<void> refresh() async {
    if (!available || changing) return;
    if (busy) {
      queued = true;
      return;
    }
    timer?.cancel();
    final expected = generation;
    bool current() =>
        mounted &&
        expected == generation &&
        foreground &&
        widget.session.connected;
    setState(() {
      busy = true;
      failure = null;
    });
    try {
      final os = platform ??= await queries.platform();
      if (!current() || !available) return;
      switch (section) {
        case MonitorSection.overview:
          final sample = await queries.overview(os);
          if (!current()) return;
          if (history.isNotEmpty && history.last.sample.uptime >= sample.uptime)
            history.clear();
          history.add(sample.point(history.lastOrNull?.sample));
          if (history.length > 60) history.removeAt(0);
        case MonitorSection.logs:
          final result = await queries.systemLogs(os, auth: secondaryLog);
          if (!current()) return;
          logs = result;
        case MonitorSection.pods when !clusterApproved:
          final ctx = await queries.cluster();
          if (!current()) return;
          cluster = ctx;
        default:
          final result = await switch (section) {
            MonitorSection.processes => queries.processes(os),
            MonitorSection.services => queries.services(os),
            MonitorSection.docker => queries.docker(),
            MonitorSection.pods => queries.pods(cluster!),
            _ => throw MonitorError.unavailable,
          };
          if (!current()) return;
          rows = result;
      }
      timestamp = DateTime.now();
    } catch (error) {
      if (current()) failure = error;
    } finally {
      if (mounted) {
        setState(() => busy = false);
        final reload = queued;
        queued = false;
        if (reload && available) {
          unawaited(refresh());
        } else {
          schedule();
        }
      }
    }
  }

  void changeSection(MonitorSection next) {
    if (section == next || changing) return;
    timer?.cancel();
    search.clear();
    setState(() {
      generation++;
      section = next;
      rows = [];
      logs = [];
      timestamp = null;
      cluster = null;
      clusterApproved = false;
      secondaryLog = false;
      failure = null;
    });
    refresh();
  }

  Future<void> selectRow(MonitorRow row) async {
    if (changing || !available) return;
    final t = context.tr;
    final target = row.target;
    final choice = await _details(context, row);
    if (!mounted || choice == null || !widget.session.connected || !foreground)
      return;
    if (choice is String) {
      final pod = row.pod;
      final scope = cluster;
      await _showLogs(
        context,
        widget.host,
        pod == null ? row.name : '${pod.namespace}/${pod.name}/$choice',
        () => pod == null
            ? queries.targetLogs(target!)
            : queries.podLogs(scope!, pod, choice),
      );
      return;
    }
    if (choice is! MonitorAction || target == null) return;
    final action = _action(context, choice);
    final command = monitorCommand(target, choice);
    final host = widget.host;
    final session = widget.session;
    final accepted = await confirm(
      context,
      '$action · ${row.name}?',
      '${host.name}\n${address(host)}\n\n$command\n\n${t("Active connections may be interrupted.", "Активные подключения могут прерваться.")}',
      action,
      destructive: true,
    );
    if (!accepted ||
        !available ||
        widget.session != session ||
        widget.host != host)
      return;
    setState(() => changing = true);
    Object? problem;
    try {
      await queries.change(target, choice);
    } catch (error) {
      problem = error;
    } finally {
      if (mounted) setState(() => changing = false);
    }
    if (!mounted) return;
    if (problem != null) {
      await showDialog<void>(
        context: context,
        builder: (c) => AlertDialog(
          title: Text(row.name),
          content: Text('${address(host)}\n\n${_error(c, problem!)}'),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c),
              child: const Text('OK'),
            ),
          ],
        ),
      );
    } else {
      context.notify('${row.name} · ${t("Done", "Готово")}');
    }
    if (mounted) refresh();
  }

  Widget sectionMenu() {
    final t = context.tr;
    final options = [
      (Icons.insights, t('Overview', 'Обзор')),
      (Icons.memory, t('Processes', 'Процессы')),
      (Icons.settings_outlined, t('Services', 'Службы')),
      (Icons.inventory_2_outlined, 'Docker'),
      (Icons.hub_outlined, 'Kubernetes'),
      (Icons.subject, t('Logs', 'Журналы')),
    ];
    return IgnorePointer(
      ignoring: changing,
      child: TabBar(
        isScrollable: true,
        tabAlignment: TabAlignment.start,
        labelPadding: const EdgeInsets.symmetric(horizontal: 14),
        tabs: [
          for (final (icon, label) in options)
            Tab(
              child: Row(
                children: [
                  Icon(icon, size: 17),
                  const SizedBox(width: 6),
                  Text(label),
                ],
              ),
            ),
        ],
        onTap: (index) => changeSection(MonitorSection.values[index]),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final stamp = timestamp?.toLocal().toString().substring(11, 19);
    final disabled = busy || changing || !widget.session.connected;
    final label = interval == 0
        ? t('Manual', 'Вручную')
        : '$interval ${t("s", "с")}';
    return DefaultTabController(
      length: MonitorSection.values.length,
      child: PopScope(
        canPop: !changing,
        child: Scaffold(
          appBar: AppBar(
            titleSpacing: Navigator.canPop(context) ? 0 : 16,
            title: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  widget.host.name,
                  style: Theme.of(context).textTheme.titleMedium,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                Text(
                  address(widget.host),
                  style: Theme.of(context).textTheme.bodySmall,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ],
            ),
            actions: [
              if (periodic)
                PopupMenuButton<int>(
                  tooltip: t('Refresh interval', 'Интервал обновления'),
                  initialValue: interval,
                  onSelected: (s) {
                    setState(() => interval = s);
                    schedule();
                  },
                  itemBuilder: (c) => [
                    for (final s in [0, 5, 15, 30, 60])
                      PopupMenuItem(
                        value: s,
                        child: Text(
                          s == 0 ? t('Manual', 'Вручную') : '$s ${t("s", "с")}',
                        ),
                      ),
                  ],
                  icon: Icon(
                    interval == 0
                        ? Icons.timer_off_outlined
                        : Icons.timer_outlined,
                  ),
                ),
              IconButton(
                tooltip: t('Refresh', 'Обновить'),
                onPressed: disabled ? null : refresh,
                icon: const Icon(Icons.refresh),
              ),
            ],
            bottom: PreferredSize(
              preferredSize: const Size.fromHeight(49),
              child: sectionMenu(),
            ),
          ),
          body: SafeArea(
            child: Column(
              children: [
                SizedBox(
                  height: 3,
                  child: busy || changing
                      ? const LinearProgressIndicator()
                      : null,
                ),
                Expanded(
                  child: Align(
                    alignment: Alignment.topCenter,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 1120),
                      child: RefreshIndicator(
                        onRefresh: refresh,
                        child: CustomScrollView(
                          key: ValueKey(section),
                          physics: const AlwaysScrollableScrollPhysics(),
                          slivers: [
                            SliverPadding(
                              padding: const EdgeInsets.fromLTRB(12, 10, 12, 8),
                              sliver: SliverToBoxAdapter(
                                child: Column(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  children: [
                                    if (stamp != null || changing)
                                      Padding(
                                        padding: const EdgeInsets.only(
                                          left: 4,
                                          bottom: 10,
                                        ),
                                        child: Text(
                                          changing
                                              ? t(
                                                  'Sending command…',
                                                  'Выполняется команда…',
                                                )
                                              : '${t("Updated", "Обновлено")} $stamp${periodic ? " · $label" : ""}',
                                          style: Theme.of(context)
                                              .textTheme
                                              .bodySmall
                                              ?.copyWith(
                                                color: context
                                                    .colors
                                                    .onSurfaceVariant,
                                              ),
                                        ),
                                      ),
                                    if (failure != null)
                                      Padding(
                                        padding: const EdgeInsets.only(
                                          bottom: 10,
                                        ),
                                        child: Panel(
                                          color: context.colors.errorContainer,
                                          padding: 14,
                                          child: Text(
                                            _error(context, failure!),
                                            style: TextStyle(
                                              color: context
                                                  .colors
                                                  .onErrorContainer,
                                            ),
                                          ),
                                        ),
                                      ),
                                    if (section == MonitorSection.overview &&
                                        history.isNotEmpty)
                                      MonitorCharts(
                                        platform: platform!,
                                        points: history,
                                      ),
                                    if (section == MonitorSection.pods &&
                                        cluster != null)
                                      clusterHeader(disabled),
                                    if (section == MonitorSection.logs &&
                                        platform != null)
                                      Wrap(
                                        spacing: 8,
                                        children: [
                                          for (final alt in [false, true])
                                            ChoiceChip(
                                              selected: alt == secondaryLog,
                                              showCheckmark: false,
                                              onSelected: disabled
                                                  ? null
                                                  : (_) {
                                                      setState(() {
                                                        secondaryLog = alt;
                                                        logs = [];
                                                        timestamp = null;
                                                      });
                                                      refresh();
                                                    },
                                              label: Text(
                                                platform ==
                                                        MonitorPlatform.freeBSD
                                                    ? (alt
                                                          ? 'auth.log'
                                                          : 'messages')
                                                    : alt
                                                    ? t('Errors', 'Ошибки')
                                                    : t('System', 'Система'),
                                              ),
                                            ),
                                        ],
                                      ),
                                    if (section != MonitorSection.overview &&
                                        (rows.isNotEmpty || logs.isNotEmpty))
                                      filters(),
                                  ],
                                ),
                              ),
                            ),
                            if (section != MonitorSection.overview &&
                                !(section == MonitorSection.pods &&
                                    !clusterApproved))
                              entries(disabled),
                            const SliverToBoxAdapter(
                              child: SizedBox(height: 20),
                            ),
                          ],
                        ),
                      ),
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

  Widget clusterHeader(bool disabled) {
    final t = context.tr;
    return Panel(
      padding: 14,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            t('Kubernetes context', 'Контекст Kubernetes'),
            style: Theme.of(context).textTheme.labelMedium,
          ),
          Text(cluster!, style: Theme.of(context).textTheme.titleMedium),
          if (!clusterApproved) ...[
            const SizedBox(height: 8),
            Text(
              t(
                'kubectl will read pods in all namespaces. This cluster may be remote.',
                'kubectl запросит поды во всех пространствах имён. Кластер может находиться на другом сервере.',
              ),
            ),
            const SizedBox(height: 10),
            FilledButton(
              onPressed: disabled
                  ? null
                  : () {
                      setState(() {
                        clusterApproved = true;
                        timestamp = null;
                      });
                      refresh();
                    },
              child: Text(t('Show pods', 'Показать поды')),
            ),
          ],
        ],
      ),
    );
  }

  Widget filters() {
    final t = context.tr;
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: search,
              autocorrect: false,
              enableSuggestions: false,
              enableIMEPersonalizedLearning: false,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                hintText: t('Filter', 'Поиск'),
                isDense: true,
                prefixIcon: const Icon(Icons.search),
                suffixIcon: search.text.isEmpty
                    ? null
                    : IconButton(
                        icon: const Icon(Icons.clear),
                        onPressed: () => setState(search.clear),
                      ),
              ),
            ),
          ),
          if (section == MonitorSection.processes)
            TextButton.icon(
              icon: const Icon(Icons.sort),
              label: Text(byMemory ? 'RAM' : 'CPU'),
              onPressed: () => setState(() => byMemory = !byMemory),
            ),
        ],
      ),
    );
  }

  Widget entries(bool disabled) {
    final t = context.tr;
    final query = search.text.toLowerCase().trim();
    final filtered = rows
        .where(
          (r) =>
              '${r.name} ${r.detail} ${r.state}'.toLowerCase().contains(query),
        )
        .toList();
    if (section == MonitorSection.processes) {
      filtered.sort(
        (a, b) =>
            byMemory ? b.bytes!.compareTo(a.bytes!) : b.cpu!.compareTo(a.cpu!),
      );
    }
    final lines = logs.reversed
        .where((s) => s.toLowerCase().contains(query))
        .toList();
    final count = filtered.length + lines.length;
    return SliverPadding(
      padding: const EdgeInsets.symmetric(horizontal: 12),
      sliver: SliverList.builder(
        itemCount: count + 1,
        itemBuilder: (c, i) {
          if (i == 0) {
            if (count == 0 && (failure != null || busy))
              return const SizedBox.shrink();
            final description = switch (section) {
              MonitorSection.processes => t(
                'Top CPU and RAM processes',
                'Процессы с наибольшей нагрузкой',
              ),
              MonitorSection.services =>
                platform == MonitorPlatform.freeBSD
                    ? t('Enabled rc services', 'Включённые службы rc')
                    : 'systemd',
              MonitorSection.logs => t('Newest first', 'Сначала новые'),
              MonitorSection.docker => t(
                'Local Docker socket',
                'Локальный сокет Docker',
              ),
              _ => 'Pods',
            };
            final limit = switch (section) {
              MonitorSection.services => 512,
              MonitorSection.docker || MonitorSection.pods => 256,
              _ => null,
            };
            final suffix = limit != null && rows.length == limit
                ? t(' · first $limit loaded', ' · загружены первые $limit')
                : '';
            return Padding(
              padding: const EdgeInsets.fromLTRB(4, 4, 4, 10),
              child: Text(
                count == 0
                    ? t('No entries', 'Нет записей')
                    : '$description · $count$suffix',
                style: Theme.of(context).textTheme.labelMedium,
              ),
            );
          }
          if (lines.isNotEmpty) return _line(c, lines[i - 1]);
          final row = filtered[i - 1];
          final interactive = row.target != null || row.pod != null;
          final color = switch (row.state.toLowerCase()) {
            'running' || 'active' => c.colors.primary,
            'failed' || 'error' || 'dead' => c.colors.error,
            _ => c.colors.onSurfaceVariant,
          };
          return Padding(
            padding: const EdgeInsets.only(bottom: 4),
            child: Material(
              color: c.colors.surfaceContainer,
              borderRadius: BorderRadius.circular(16),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: interactive && !disabled ? () => selectRow(row) : null,
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 12,
                  ),
                  child: Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              row.name,
                              style: Theme.of(c).textTheme.titleSmall,
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                            ),
                            const SizedBox(height: 4),
                            Text(
                              row.detail,
                              style: Theme.of(c).textTheme.bodySmall?.copyWith(
                                color: c.colors.onSurfaceVariant,
                              ),
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 6),
                      Flexible(
                        flex: 0,
                        child: ConstrainedBox(
                          constraints: BoxConstraints(
                            maxWidth: MediaQuery.sizeOf(c).width * .32,
                          ),
                          child: row.cpu == null
                              ? Text(
                                  row.state,
                                  style: TextStyle(color: color),
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                )
                              : Column(
                                  crossAxisAlignment: CrossAxisAlignment.end,
                                  children: [
                                    Text(
                                      '${row.cpu!.toStringAsFixed(1)}%',
                                      style: TextStyle(
                                        color: byMemory
                                            ? null
                                            : c.colors.primary,
                                      ),
                                    ),
                                    Text(
                                      monitorBytes(c, row.bytes),
                                      style: TextStyle(
                                        color: byMemory
                                            ? c.colors.primary
                                            : null,
                                      ),
                                    ),
                                  ],
                                ),
                        ),
                      ),
                      if (interactive)
                        const Icon(Icons.chevron_right, size: 18),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}
