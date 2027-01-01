import 'dart:io';
import 'dart:typed_data';

import 'package:dartssh2/dartssh2.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/transfer.dart';

class _Peer extends SshSession {
  _Peer(this.blocks);
  static const chunk = 65536;
  final int blocks;
  int calls = 0;
  RemoteEntry get entry => RemoteEntry(
    '/tmp',
    SftpName(
      filename: 'данные.bin',
      longname: 'unused',
      attr: SftpFileAttrs(
        mode: const SftpFileMode.value(0x8000),
        size: blocks * chunk,
        modifyTime: 123,
      ),
    ),
  );

  @override
  Future<void> readDownload(
    String path, {
    required int offset,
    required int? expectedSize,
    required int? expectedModified,
    required Uint8List first,
    required Uint8List last,
    required Future<void> Function(int size, int? modified) opened,
    required Future<void> Function(Uint8List bytes) consume,
  }) async {
    calls++;
    expect(expectedSize, blocks * chunk);
    expect(expectedModified, 123);
    await opened(blocks * chunk, 123);
    final bytes = Uint8List(chunk);
    for (var n = offset ~/ chunk; n < blocks; n++) {
      bytes[0] = n % 251;
      await consume(bytes);
    }
  }
}

void main() {
  late Directory cache;
  setUp(() async => cache = await Directory.systemTemp.createTemp('xfer-'));
  tearDown(() => cache.delete(recursive: true));

  test('pause gates the next block and cancellation wakes it', () async {
    final control = TransferControl('a', TransferStage.sending)..toggle();
    var finished = false;
    final pending = control.progress(1, 2).whenComplete(() => finished = true);
    await Future<void>.delayed(Duration.zero);
    expect(finished, isFalse);
    control.cancel();
    await expectLater(pending, throwsA(SshFailure.incomplete));
    expect(control.done, 0);
    expect(control.paused, isFalse);
    expect(control.commit, throwsA(SshFailure.incomplete));
  });

  test('local corruption blocks resume before opening SFTP', () async {
    final peer = _Peer(4);
    final item = await PendingDownload.start(peer, peer.entry, cache: cache);
    final control = TransferControl(item.name, TransferStage.receiving);
    control.addListener(() {
      if (control.done > 0) control.detach();
    });
    await expectLater(item.run(peer, control), throwsA(SshFailure.incomplete));
    expect(PendingDownload.lookup(peer), item);
    expect(item.received, _Peer.chunk);
    await item.file.writeAsBytes(Uint8List(item.received)..[0] = 42);
    await expectLater(
      item.receive(peer, TransferControl(item.name, TransferStage.receiving)),
      throwsA(SshFailure.incomplete),
    );
    expect(peer.calls, 1);
    await item.discard();
    expect(PendingDownload.lookup(peer), isNull);
    expect(cache.listSync(), isEmpty);
  });

  test('explicit cancellation removes the private staging file', () async {
    final peer = _Peer(4);
    final item = await PendingDownload.start(peer, peer.entry, cache: cache);
    final control = TransferControl(item.name, TransferStage.receiving);
    control.addListener(() {
      if (control.done > 0 && !control.cancelled) control.cancel();
    });
    await expectLater(item.run(peer, control), throwsA(SshFailure.incomplete));
    expect(PendingDownload.lookup(peer), isNull);
    expect(cache.listSync(), isEmpty);
  });

  test('stream and verify a 33 MiB download in bounded blocks', () async {
    final peer = _Peer(33 * 16);
    final item = await PendingDownload.start(peer, peer.entry, cache: cache);
    final control = TransferControl(item.name, TransferStage.receiving);
    await item.receive(peer, control);
    expect(item.ready, isTrue);
    await item.verify(control);
    control.change(TransferStage.saving);
    var size = 0;
    await for (final part in item.exportChunks(control)) {
      expect(part.length, lessThanOrEqualTo(_Peer.chunk));
      if (size % _Peer.chunk == 0)
        expect(part.first, (size ~/ _Peer.chunk) % 251);
      size += part.length;
    }
    expect(size, peer.entry.size);
    expect(control.committed, isTrue);
    await item.discard();
  }, timeout: const Timeout(Duration(seconds: 90)));
}
