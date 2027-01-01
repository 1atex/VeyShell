import 'dart:async';
import 'dart:io';
import 'dart:math';

import 'package:cryptography/cryptography.dart' show Hash;
import 'package:cryptography/dart.dart' show DartSha256;
import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import 'models.dart';
import 'ssh.dart';

enum TransferStage { sending, checking, receiving, saving }

/// Bound UI refreshes to 10 Hz. Pausing an upload suspends its source stream
/// and does not rename the private remote file until the final acknowledgement.
class TransferControl extends ChangeNotifier {
  TransferControl(this.name, this.stage);
  final String name;
  TransferStage stage;
  int done = 0, total = 0;
  bool cancelled = false, committed = false, detached = false;
  Completer<void>? _gate;
  final _time = Stopwatch()..start();

  bool get paused => _gate != null;
  bool get canPause =>
      !committed &&
      (stage == TransferStage.receiving || stage == TransferStage.sending);

  void toggle() {
    if (!canPause || cancelled) return;
    if (paused) {
      _resume();
    } else {
      _gate = Completer<void>();
    }
    notifyListeners();
  }

  void _resume() {
    _gate?.complete();
    _gate = null;
  }

  void cancel() {
    if (committed || cancelled) return;
    cancelled = true;
    _resume();
    notifyListeners();
  }

  void detach() {
    detached = true;
    _resume();
  }

  Future<void> check() async {
    while (paused) {
      await _gate!.future;
    }
    if (cancelled || detached) throw SshFailure.incomplete;
  }

  Future<void> progress(int bytes, int size) async {
    await check();
    final first = bytes > 0 && done == 0;
    done = bytes;
    total = size;
    if (first ||
        bytes == 0 ||
        bytes == size ||
        _time.elapsedMilliseconds >= 100) {
      _time.reset();
      notifyListeners();
    }
  }

  void change(TransferStage next) {
    stage = next;
    done = 0;
    notifyListeners();
  }

  void commit() {
    if (cancelled || detached) throw SshFailure.incomplete;
    committed = true;
    notifyListeners();
  }
}

Future<Directory>? _cache;
Future<Directory> prepareTransferCache() async {
  final pending = _cache ??= _initCache();
  try {
    return await pending;
  } catch (_) {
    if (_cache == pending) _cache = null;
    rethrow;
  }
}

Future<Directory> _initCache() async {
  final base = await getTemporaryDirectory();
  final root = Directory('${base.path}/veyshell-xfer-v1');
  await root.create();
  if (await FileSystemEntity.isLink(root.path)) throw SshFailure.invalidPath;
  // Only subdirectories created by this feature, never the picker's cache.
  await for (final entity in root.list(followLinks: false)) {
    if (entity is Directory &&
        entity.uri.pathSegments
            .where((s) => s.isNotEmpty)
            .last
            .startsWith('part-')) {
      await entity.delete(recursive: true);
    }
  }
  return root;
}

/// One private staging file per endpoint. No server name, remote path,
/// credentials or resume manifest are persisted outside app memory.
class PendingDownload {
  PendingDownload._(
    this.folder,
    this.file,
    this.path,
    this.name,
    this.size,
    this.modified,
  );

  static final _pending = <Object, PendingDownload>{};
  static final changes = ValueNotifier<int>(0);
  static const _export = MethodChannel('tech.veyshell.client/export');
  static const _sha = DartSha256();
  final Directory folder;
  final File file;
  final String path, name;
  int? size, modified;
  int received = 0;
  bool ready = false, active = false;
  Hash? _digest;

  static Object key(SshSession session, Host? host) {
    if (host == null || host.fingerprint == null) return session;
    return (host.id, host.host, host.port, host.user, host.fingerprint);
  }

  static PendingDownload? lookup(Object key) => _pending[key];

  static Future<PendingDownload> start(
    Object key,
    RemoteEntry entry, {
    @visibleForTesting Directory? cache,
  }) async {
    if (entry.isDirectory ||
        entry.isLink ||
        remoteChild(remoteParent(entry.path), entry.name) != entry.path) {
      throw SshFailure.invalidPath;
    }
    final root = cache ?? await prepareTransferCache();
    await root.create();
    if (await FileSystemEntity.isLink(root.path)) throw SshFailure.invalidPath;
    final folder = await root.createTemp('part-');
    try {
      final file = await File(
        '${folder.path}/${entry.name}',
      ).create(exclusive: true);
      if (_pending.containsKey(key)) throw SshFailure.exists;
      final item = PendingDownload._(
        folder,
        file,
        entry.path,
        entry.name,
        entry.size,
        entry.modified == null
            ? null
            : entry.modified!.millisecondsSinceEpoch ~/ 1000,
      );
      _pending[key] = item;
      changes.value++;
      return item;
    } catch (_) {
      await folder.delete(recursive: true);
      rethrow;
    }
  }

  Future<void> discard() async {
    if (active) throw SshFailure.incomplete;
    active = true;
    try {
      if (await folder.exists()) await folder.delete(recursive: true);
      _pending.removeWhere((_, item) => identical(item, this));
    } finally {
      active = false;
      changes.value++;
    }
  }

  // Verify the stored SHA-256 before appending or handing off to another app.
  // DartSha256's incremental sink uses one fixed-size block regardless of size.
  Future<void> verify(
    TransferControl control, {
    void Function(List<int>)? copy,
  }) async {
    if (await FileSystemEntity.type(file.path, followLinks: false) !=
            FileSystemEntityType.file ||
        await file.length() != received)
      throw SshFailure.incomplete;
    if (received == 0) return;
    control.change(TransferStage.checking);
    final check = _sha.newHashSink();
    var n = 0;
    await for (final bytes in file.openRead()) {
      n += bytes.length;
      await control.progress(n, received);
      check.add(bytes);
      copy?.call(bytes);
    }
    check.close();
    if (n != received || check.hashSync() != _digest)
      throw SshFailure.incomplete;
  }

  Future<void> receive(SshSession session, TransferControl control) async {
    if (ready) return;
    final hash = _sha.newHashSink();
    await verify(control, copy: hash.add);
    await control.check();
    final sample = min(65536, received);
    final reader = await file.open();
    late Uint8List first, last;
    try {
      first = await reader.read(sample);
      await reader.setPosition(received - sample);
      last = await reader.read(sample);
    } finally {
      await reader.close();
    }
    final target = await file.open(mode: FileMode.writeOnlyAppend);
    try {
      await session.readDownload(
        path,
        offset: received,
        expectedSize: size,
        expectedModified: modified,
        first: first,
        last: last,
        opened: (length, stamp) async {
          size = length;
          modified = stamp;
          control.change(TransferStage.receiving);
          await control.progress(received, length);
        },
        consume: (bytes) async {
          await control.check();
          await target.writeFrom(bytes);
          hash.add(bytes);
          received += bytes.length;
          await control.progress(received, size!);
        },
      );
      await control.check();
      await target.flush();
    } finally {
      hash.close();
      _digest = hash.hashSync();
      await target.close();
    }
    ready = true;
  }

  Stream<Uint8List> exportChunks(TransferControl control) async* {
    if (!ready) throw SshFailure.incomplete;
    var n = 0;
    await for (final bytes in file.openRead()) {
      await control.check();
      n += bytes.length;
      if (n > received) throw SshFailure.incomplete;
      yield Uint8List.fromList(bytes);
      await control.progress(n, received);
    }
    if (n != received) throw SshFailure.incomplete;
    control.commit();
  }

  Future<bool> export(TransferControl control) async {
    if (!ready) throw SshFailure.incomplete;
    await verify(control);
    await control.check();
    control.change(TransferStage.saving);
    if (Platform.isIOS) {
      // UIDocumentPicker takes an app-owned source URL, not a byte array.
      control.commit();
      return await _export.invokeMethod<bool>('export', file.path) == true;
    }
    if (!FilePicker.supportsSaveFileFromStream) throw SshFailure.sftp;
    return await FilePicker.saveFileFromStream(
          fileName: name,
          data: exportChunks(control),
        ) !=
        null;
  }

  Future<bool> run(SshSession session, TransferControl control) async {
    if (active) throw SshFailure.incomplete;
    active = true;
    changes.value++;
    var saved = false;
    try {
      await receive(session, control);
      saved = await export(control);
      return saved;
    } finally {
      active = false;
      if (saved ||
          control.cancelled ||
          (!ready && (received == 0 || modified == null))) {
        await discard();
      } else {
        changes.value++;
      }
    }
  }
}
