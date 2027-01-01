import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models.dart';
import '../ssh.dart';
import '../transfer.dart';
import 'editor.dart' show address;
import '../picker.dart';
import 'style.dart';

class FilesPane extends StatefulWidget {
  const FilesPane(this.session, {this.host, super.key});
  final Host? host;
  final SshSession session;
  @override
  State<FilesPane> createState() => _FilesPaneState();
}

class _FilesPaneState extends State<FilesPane> {
  // Keep the working directory per live connection, never across reconnects.
  static final _last = Expando<String>();
  String? directory;
  List<RemoteEntry> entries = [];
  bool busy = false;
  Object? failure;
  TransferControl? transfer;
  Object get peer => PendingDownload.key(widget.session, widget.host);

  @override
  void dispose() {
    transfer?.detach();
    PendingDownload.changes.removeListener(_changed);
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void initState() {
    super.initState();
    PendingDownload.changes.addListener(_changed);
    run(() => open(_last[widget.session]));
  }

  Future<void> run(Future<void> Function() task) async {
    if (busy) return;
    setState(() {
      busy = true;
      failure = null;
    });
    try {
      await task();
    } catch (e) {
      if (transfer?.cancelled != true) failure = e;
    } finally {
      transfer?.dispose();
      if (mounted)
        setState(() {
          busy = false;
          transfer = null;
        });
    }
  }

  Future<void> open(String? path) async {
    if (!mounted) return;
    final session = widget.session;
    final target = path ?? await session.home();
    entries = await session.list(target);
    if (!mounted) return;
    directory = target;
    _last[session] = target;
  }

  Future<void> name([RemoteEntry? entry]) async {
    final t = context.tr;
    final label = entry == null
        ? t('New folder', 'Новая папка')
        : t('Rename', 'Переименовать');
    final value = await showDialog<String>(
      context: context,
      builder: (c) {
        var text = entry?.name ?? '';
        return AlertDialog(
          title: Text(label),
          scrollable: true,
          content: TextFormField(
            initialValue: text,
            autofocus: true,
            autocorrect: false,
            enableSuggestions: false,
            onChanged: (v) => text = v,
            onFieldSubmitted: (v) => Navigator.pop(c, v),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c),
              child: Text(t('Cancel', 'Отмена')),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(c, text),
              child: Text(t('Save', 'Сохранить')),
            ),
          ],
        );
      },
    );
    if (value == null || value == entry?.name || !mounted) return;
    final target = remoteChild(directory!, value);
    if (entry == null) {
      await widget.session.mkdir(target);
    } else {
      await widget.session.rename(entry.path, target);
    }
    await open(directory);
  }

  Future<void> upload() => usingPicker(() async {
    final picked = await FilePicker.pickFiles();
    if (picked.isEmpty || !mounted) return;
    final source = picked.single;
    final target = remoteChild(directory!, source.name);
    if (!await confirm(
          context,
          context.tr('Upload file?', 'Отправить файл?'),
          widget.host == null ? target : '${address(widget.host!)}\n$target',
          context.tr('Upload', 'Отправить'),
        ) ||
        !mounted)
      return;
    final control = TransferControl(source.name, TransferStage.sending);
    setState(() => transfer = control);
    final path = source.path;
    final length = path == null
        ? await source.length()
        : await File(path).length();
    if (!mounted) return;
    if (length == null) throw SshFailure.incomplete;
    await widget.session.uploadStream(
      path == null ? source.readAsByteStream() : File(path).openRead(),
      length,
      target,
      progress: control.progress,
      committing: control.commit,
    );
    await open(directory);
    if (mounted) context.notify(context.tr('Uploaded', 'Файл отправлен'));
  });

  Future<void> download(RemoteEntry entry) async {
    if (Platform.isLinux) {
      final dir = await FilePicker.pickDirectory(
        dialogTitle: context.tr('Save in folder', 'Сохранить в папку'),
      );
      if (dir == null || !mounted) return;
      final file = File('${dir.toFilePath()}/${entry.name}');
      await widget.session.download(entry.path, file);
    } else {
      final pending = PendingDownload.lookup(peer);
      if (pending != null) {
        if (pending.path == entry.path) {
          await resume(pending);
        } else {
          context.notify(
            context.tr(
              'Resume or discard the previous download first.',
              'Сначала продолжите или удалите предыдущую загрузку.',
            ),
          );
        }
        return;
      }
      final item = await PendingDownload.start(peer, entry);
      if (!mounted) {
        await item.discard();
        return;
      }
      return resume(item);
    }
    if (mounted) context.notify(context.tr('Saved', 'Файл сохранён'));
  }

  Future<void> resume(PendingDownload item) async {
    if (item.active || PendingDownload.lookup(peer) != item) return;
    final control = TransferControl(item.name, TransferStage.receiving);
    setState(() => transfer = control);
    final saved = await item.run(widget.session, control);
    if (saved && mounted) context.notify(context.tr('Saved', 'Файл сохранён'));
  }

  Future<void> discard(PendingDownload item) async {
    final t = context.tr;
    if (!await confirm(
      context,
      t('Discard local copy?', 'Удалить локальную копию?'),
      item.path,
      t('Discard', 'Удалить'),
      destructive: true,
    ))
      return;
    if (!mounted || item.active || PendingDownload.lookup(peer) != item) return;
    await item.discard();
  }

  Widget pendingCard(PendingDownload item) {
    final t = context.tr;
    final enabled = !busy && !item.active;
    return Material(
      color: context.colors.surfaceContainerHighest,
      borderRadius: BorderRadius.circular(14),
      child: Row(
        children: [
          Expanded(
            child: Padding(
              padding: const EdgeInsets.only(left: 12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(item.path, maxLines: 1, overflow: TextOverflow.ellipsis),
                  Text(
                    '${fileSize(item.received)} / ${fileSize(item.size ?? item.received)}',
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ],
              ),
            ),
          ),
          TextButton(
            onPressed: enabled ? () => run(() => resume(item)) : null,
            child: Text(
              item.ready ? t('Save', 'Сохранить') : t('Resume', 'Докачать'),
            ),
          ),
          IconButton(
            onPressed: enabled ? () => run(() => discard(item)) : null,
            tooltip: t('Discard local copy', 'Удалить локальную копию'),
            icon: const Icon(Icons.close),
          ),
        ],
      ),
    );
  }

  Widget progress(TransferControl value) {
    final t = context.tr;
    return ListenableBuilder(
      listenable: value,
      builder: (context, _) {
        final ratio = value.total == 0 ? null : value.done / value.total;
        final stage = switch (value.stage) {
          TransferStage.checking => t(
            'Verifying local copy',
            'Проверка локальной копии',
          ),
          TransferStage.sending => t('Uploading', 'Отправка'),
          TransferStage.receiving => t('Downloading', 'Загрузка'),
          TransferStage.saving => t(
            'Saving to device',
            'Сохранение на устройство',
          ),
        };
        return Center(
          child: SingleChildScrollView(
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(
                    value.stage == TransferStage.sending
                        ? Icons.upload_rounded
                        : Icons.download_rounded,
                    color: context.colors.primary,
                    size: 32,
                  ),
                  const SizedBox(height: 8),
                  Text(
                    value.name,
                    style: Theme.of(context).textTheme.titleMedium,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: 8),
                  Text(
                    value.cancelled
                        ? t('Cancelling…', 'Отмена…')
                        : value.paused
                        ? t('Paused', 'Приостановлено')
                        : stage,
                  ),
                  const SizedBox(height: 12),
                  LinearProgressIndicator(
                    value: ratio,
                    borderRadius: BorderRadius.circular(6),
                    minHeight: 6,
                  ),
                  const SizedBox(height: 6),
                  if (ratio != null)
                    Text(
                      '${fileSize(value.done)} / ${fileSize(value.total)} · ${(ratio * 100).floor()}%',
                    ),
                  const SizedBox(height: 14),
                  if (!value.committed && !value.cancelled)
                    Wrap(
                      spacing: 8,
                      alignment: WrapAlignment.center,
                      children: [
                        if (value.canPause)
                          FilledButton.tonalIcon(
                            onPressed: value.toggle,
                            icon: Icon(
                              value.paused ? Icons.play_arrow : Icons.pause,
                            ),
                            label: Text(
                              value.paused
                                  ? t('Resume', 'Продолжить')
                                  : t('Pause', 'Пауза'),
                            ),
                          ),
                        TextButton(
                          onPressed: value.cancel,
                          child: Text(t('Cancel', 'Отмена')),
                        ),
                      ],
                    ),
                  if (!value.committed && !value.cancelled) ...[
                    const SizedBox(height: 8),
                    Text(
                      value.stage == TransferStage.sending
                          ? t(
                              'Leaving this view cancels the upload. A dropped connection can leave a hidden .part file on the server.',
                              'При выходе с экрана отправка отменится. При обрыве связи на сервере может остаться скрытый файл .part.',
                            )
                          : t(
                              'Keep the app open to resume an interrupted download.',
                              'Для докачки не закрывайте приложение.',
                            ),
                      textAlign: TextAlign.center,
                      style: Theme.of(context).textTheme.bodySmall,
                    ),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget breadcrumbs(String path) {
    final parts = path.split('/');
    return Material(
      color: context.colors.surface,
      borderRadius: BorderRadius.circular(14),
      child: Row(
        children: [
          Expanded(
            child: LayoutBuilder(
              builder: (_, box) => SingleChildScrollView(
                key: ValueKey(path),
                scrollDirection: Axis.horizontal,
                reverse: true,
                child: ConstrainedBox(
                  constraints: BoxConstraints(minWidth: box.maxWidth),
                  child: Row(
                    children: [
                      for (final (index, segment) in parts.indexed)
                        if (index == 0 || segment.isNotEmpty) ...[
                          if (index > 0)
                            Icon(
                              Icons.chevron_right_rounded,
                              size: 16,
                              color: context.colors.onSurfaceVariant,
                            ),
                          if (index == parts.length - 1 || path == '/')
                            Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 8,
                              ),
                              child: Text(
                                index == 0 ? '/' : segment,
                                style: const TextStyle(fontFamily: 'monospace'),
                              ),
                            )
                          else
                            TextButton(
                              onPressed: busy
                                  ? null
                                  : () => run(
                                      () => open(
                                        index == 0
                                            ? '/'
                                            : parts.take(index + 1).join('/'),
                                      ),
                                    ),
                              style: TextButton.styleFrom(
                                minimumSize: const Size(42, 44),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8,
                                ),
                              ),
                              child: Text(
                                index == 0 ? '/' : segment,
                                style: const TextStyle(fontFamily: 'monospace'),
                              ),
                            ),
                        ],
                    ],
                  ),
                ),
              ),
            ),
          ),
          IconButton(
            tooltip: context.tr('Copy path', 'Копировать путь'),
            onPressed: () async {
              try {
                await Clipboard.setData(ClipboardData(text: path));
                if (mounted)
                  context.notify(context.tr('Path copied', 'Путь скопирован'));
              } catch (e) {
                if (mounted) context.notify(context.error(e));
              }
            },
            icon: const Icon(Icons.copy_rounded, size: 18),
          ),
        ],
      ),
    );
  }

  String fileSize(int size) {
    if (size < 1024) return '$size B';
    var n = size.toDouble();
    var power = 0;
    while (n >= 1024 && power < 4) {
      n /= 1024;
      power++;
    }
    final units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    return '${n.toStringAsFixed(1)} ${units[power]}';
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final dir = directory;
    final pending = PendingDownload.lookup(peer);
    Widget tool(IconData icon, String name, Future<void> Function()? task) =>
        IconButton(
          onPressed: busy || task == null ? null : () => run(task),
          tooltip: name,
          icon: Icon(icon, size: 20),
        );
    return Panel(
      color: context.colors.surfaceContainer,
      padding: 6,
      child: transfer != null
          ? progress(transfer!)
          : LayoutBuilder(
              builder: (_, box) => box.maxHeight < 170
                  ? Center(
                      child: Text(
                        dir ?? 'SFTP',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    )
                  : Column(
                      children: [
                        SingleChildScrollView(
                          scrollDirection: Axis.horizontal,
                          child: Row(
                            children: [
                              tool(
                                Icons.arrow_upward,
                                t('Parent folder', 'Выше'),
                                dir == null || dir == '/'
                                    ? null
                                    : () => open(remoteParent(dir)),
                              ),
                              tool(
                                Icons.home_outlined,
                                t('Home', 'Домой'),
                                () => open(null),
                              ),
                              tool(
                                Icons.create_new_folder_outlined,
                                t('New folder', 'Новая папка'),
                                dir == null ? null : () => name(),
                              ),
                              tool(
                                Icons.upload,
                                t('Upload file', 'Отправить файл'),
                                dir == null ? null : upload,
                              ),
                              tool(
                                Icons.refresh,
                                t('Refresh', 'Обновить'),
                                () => open(dir),
                              ),
                              if (pending != null && box.maxHeight < 240) ...[
                                tool(
                                  pending.ready
                                      ? Icons.save_alt
                                      : Icons.play_arrow,
                                  pending.ready
                                      ? t('Save', 'Сохранить')
                                      : t('Resume', 'Докачать'),
                                  pending.active ? null : () => resume(pending),
                                ),
                                tool(
                                  Icons.close,
                                  t(
                                    'Discard local copy',
                                    'Удалить локальную копию',
                                  ),
                                  pending.active
                                      ? null
                                      : () => discard(pending),
                                ),
                              ],
                            ],
                          ),
                        ),
                        if (dir != null) breadcrumbs(dir),
                        if (busy) const LinearProgressIndicator(),
                        if (pending != null && box.maxHeight >= 240)
                          pendingCard(pending),
                        if (failure != null)
                          Semantics(
                            liveRegion: true,
                            child: Text(
                              context.error(failure!),
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(color: context.colors.error),
                            ),
                          ),
                        Expanded(
                          child: entries.isEmpty && !busy && failure == null
                              ? Center(
                                  child: SingleChildScrollView(
                                    child: Column(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        Icon(
                                          Icons.folder_open_rounded,
                                          size: 36,
                                          color:
                                              context.colors.onSurfaceVariant,
                                        ),
                                        const SizedBox(height: 8),
                                        Text(t('Empty folder', 'Пустая папка')),
                                        TextButton.icon(
                                          onPressed: dir == null
                                              ? null
                                              : () => run(upload),
                                          icon: const Icon(Icons.upload),
                                          label: Text(
                                            t('Upload file', 'Отправить файл'),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                )
                              : ListView.builder(
                                  key: ValueKey(dir),
                                  itemCount: entries.length,
                                  itemBuilder: (context, index) {
                                    final e = entries[index];
                                    final folder = e.isDirectory;
                                    final n = e.size;
                                    return ListTile(
                                      dense: context.display.compact,
                                      visualDensity: context.display.compact
                                          ? VisualDensity.compact
                                          : VisualDensity.standard,
                                      minLeadingWidth: 20,
                                      horizontalTitleGap: 10,
                                      shape: RoundedRectangleBorder(
                                        borderRadius: BorderRadius.circular(14),
                                      ),
                                      contentPadding: const EdgeInsets.only(
                                        left: 8,
                                      ),
                                      leading: Icon(
                                        folder
                                            ? Icons.folder
                                            : e.isLink
                                            ? Icons.link
                                            : Icons.insert_drive_file_outlined,
                                        color: folder
                                            ? context.colors.primary
                                            : context.colors.secondary,
                                        size: 20,
                                      ),
                                      title: Text(
                                        e.name,
                                        maxLines: context.display.compact
                                            ? 1
                                            : 2,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                      subtitle: folder || n == null
                                          ? null
                                          : Text(
                                              fileSize(n),
                                              style: Theme.of(context)
                                                  .textTheme
                                                  .bodySmall
                                                  ?.copyWith(
                                                    color: context
                                                        .colors
                                                        .onSurfaceVariant,
                                                  ),
                                            ),
                                      onTap: busy || !folder
                                          ? null
                                          : () => run(() => open(e.path)),
                                      trailing: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: [
                                          if (!folder && !e.isLink)
                                            tool(
                                              Icons.download,
                                              t('Download', 'Скачать'),
                                              () => download(e),
                                            ),
                                          tool(
                                            Icons.edit_outlined,
                                            t('Rename', 'Переименовать'),
                                            () => name(e),
                                          ),
                                        ],
                                      ),
                                    );
                                  },
                                ),
                        ),
                      ],
                    ),
            ),
    );
  }
}
