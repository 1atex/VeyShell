import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';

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
                  if (dir != null)
                    Container(
                      width: double.infinity,
                      decoration: BoxDecoration(
                        color: context.colors.surface,
                        borderRadius: BorderRadius.circular(16),
                      ),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 8,
                      ),
                      child: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        reverse: true,
                        child: SelectableText(
                          dir,
                          style: const TextStyle(fontFamily: 'monospace'),
                        ),
                      ),
                    ),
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
                        style: TextStyle(color: context.colors.error),
                      ),
                    ),
                  Expanded(
                    child: entries.isEmpty && !busy && failure == null
                        ? Center(child: Text(t('Empty folder', 'Пустая папка')))
                        : ListView.builder(
                            itemCount: entries.length,
                            itemBuilder: (context, index) {
                              final e = entries[index];
                              final folder = e.isDirectory;
                              final n = e.size;
                              return ListTile(
                                dense: true,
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
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                subtitle: folder || n == null
                                    ? null
                                    : Text(
                                        n < 1024
                                            ? '$n B'
                                            : '${(n / 1024).toStringAsFixed(1)} KiB',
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
