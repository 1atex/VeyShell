import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../ssh.dart';
import '../picker.dart';
import 'style.dart';

class FilesPane extends StatefulWidget {
  const FilesPane(this.session, {super.key});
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
  String? transfer;

  @override
  void initState() {
    super.initState();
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
      failure = e;
    } finally {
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
          target,
          context.tr('Upload', 'Отправить'),
        ) ||
        !mounted)
      return;
    setState(() => transfer = source.name);
    final path = source.path;
    if (path != null) {
      await widget.session.upload(File(path), target);
    } else {
      final length = await source.length();
      if (!mounted) return;
      if (length == null) throw SshFailure.incomplete;
      await widget.session.uploadStream(
        source.readAsByteStream(),
        length,
        target,
      );
    }
    await open(directory);
    if (mounted) context.notify(context.tr('Uploaded', 'Файл отправлен'));
  });

  Future<void> download(RemoteEntry entry) async {
    setState(() => transfer = entry.name);
    if (Platform.isLinux) {
      final dir = await FilePicker.pickDirectory(
        dialogTitle: context.tr('Save in folder', 'Сохранить в папку'),
      );
      if (dir == null || !mounted) return;
      final file = File('${dir.toFilePath()}/${entry.name}');
      await widget.session.download(entry.path, file);
    } else {
      final bytes = await widget.session.downloadBytes(entry.path);
      if (!mounted) return;
      final saved = await FilePicker.saveFile(
        fileName: entry.name,
        bytes: bytes,
      );
      if (saved == null) return;
    }
    if (mounted) context.notify(context.tr('Saved', 'Файл сохранён'));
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
    Widget tool(IconData icon, String name, Future<void> Function()? task) =>
        IconButton(
          onPressed: busy || task == null ? null : () => run(task),
          tooltip: name,
          icon: Icon(icon, size: 20),
        );
    return Panel(
      color: context.colors.surfaceContainer,
      padding: 6,
      child: LayoutBuilder(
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
                      ],
                    ),
                  ),
                  if (dir != null) breadcrumbs(dir),
                  if (busy) const LinearProgressIndicator(),
                  if (transfer != null)
                    Text(
                      transfer!,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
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
                                    color: context.colors.onSurfaceVariant,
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
                                contentPadding: const EdgeInsets.only(left: 8),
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
                                  maxLines: context.display.compact ? 1 : 2,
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
