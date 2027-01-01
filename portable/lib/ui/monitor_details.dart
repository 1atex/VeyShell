part of 'monitor.dart';

String _action(BuildContext c, MonitorAction action) => switch (action) {
  MonitorAction.start => c.tr('Start', 'Запустить'),
  MonitorAction.stop => c.tr('Stop', 'Остановить'),
  MonitorAction.restart => c.tr('Restart', 'Перезапустить'),
};

Future<Object?> _details(BuildContext context, MonitorRow row) {
  final pod = row.pod;
  final target = row.target;
  return showModalBottomSheet<Object>(
    context: context,
    showDragHandle: true,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (c) => SafeArea(
      child: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(18, 0, 18, 14),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(row.name, style: Theme.of(c).textTheme.titleLarge),
              const SizedBox(height: 6),
              Text('${row.state} · ${row.detail}'),
              if (target?.kind == TargetKind.container)
                SelectableText(
                  target!.id,
                  style: Theme.of(
                    c,
                  ).textTheme.bodySmall?.copyWith(fontFamily: 'monospace'),
                ),
              const Divider(height: 24),
              if (pod != null) ...[
                Text(
                  c.tr('Container logs', 'Журналы контейнеров'),
                  style: Theme.of(c).textTheme.labelLarge,
                ),
                for (final name in pod.containers)
                  ListTile(
                    leading: const Icon(Icons.subject),
                    title: Text(name),
                    onTap: () => Navigator.pop(c, name),
                  ),
              ],
              if (target != null) ...[
                if (target.kind != TargetKind.rc)
                  ListTile(
                    leading: const Icon(Icons.subject),
                    title: Text(c.tr('Logs', 'Журнал')),
                    onTap: () => Navigator.pop(c, 'logs'),
                  ),
                for (final action in MonitorAction.values)
                  ListTile(
                    textColor: action == MonitorAction.stop
                        ? c.colors.error
                        : null,
                    iconColor: action == MonitorAction.stop
                        ? c.colors.error
                        : null,
                    leading: Icon(switch (action) {
                      MonitorAction.start => Icons.play_arrow_rounded,
                      MonitorAction.stop => Icons.stop_rounded,
                      MonitorAction.restart => Icons.restart_alt_rounded,
                    }),
                    title: Text(_action(c, action)),
                    onTap: () => Navigator.pop(c, action),
                  ),
              ],
            ],
          ),
        ),
      ),
    ),
  );
}

Widget _line(BuildContext context, String line) => Padding(
  padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 4),
  child: SelectableText(
    line,
    style: Theme.of(
      context,
    ).textTheme.bodySmall?.copyWith(fontFamily: 'monospace'),
  ),
);

Future<void> _showLogs(
  BuildContext context,
  Host host,
  String title,
  Future<List<String>> Function() load,
) async {
  late final entries = load();
  await showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (c) => SafeArea(
      child: FractionallySizedBox(
        heightFactor: .82,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                title,
                style: Theme.of(c).textTheme.titleLarge,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
              Text(
                '${address(host)} · ${c.tr("Newest first", "Сначала новые")}',
                style: Theme.of(c).textTheme.bodySmall,
              ),
              const Divider(),
              Expanded(
                child: FutureBuilder<List<String>>(
                  future: entries,
                  builder: (ctx, snapshot) {
                    if (snapshot.hasError)
                      return Center(child: Text(_error(c, snapshot.error!)));
                    if (!snapshot.hasData)
                      return const Center(child: CircularProgressIndicator());
                    final lines = snapshot.data!;
                    if (lines.isEmpty)
                      return Center(
                        child: Text(c.tr('No entries', 'Нет записей')),
                      );
                    return ListView.builder(
                      itemCount: lines.length,
                      itemBuilder: (c, i) =>
                          _line(c, lines[lines.length - 1 - i]),
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}
