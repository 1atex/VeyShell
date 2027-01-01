import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:dartssh2/dartssh2.dart';

class CommandResult {
  const CommandResult({
    required this.stdout,
    required this.stderr,
    required this.exitCode,
    this.truncated = false,
  });
  final String stdout, stderr;
  final int? exitCode;
  final bool truncated;
}

/// Separate exec channel on the authenticated transport. A deadline or loss of
/// SSH cannot establish whether the remote command had side effects. Never retry.
Future<CommandResult> executeChannel(
  SSHClient client,
  String command, {
  required Duration timeout,
  required int limit,
  String? input,
}) async {
  if (limit < 1 ||
      limit > 1024 * 1024 ||
      timeout <= Duration.zero ||
      command.trim().isEmpty ||
      command.contains('\x00') ||
      utf8.encode(command).length > 32768 ||
      (input != null && utf8.encode(input).length > 65536)) {
    throw ArgumentError('Invalid SSH request');
  }
  SSHSession? channel;
  var expired = false;
  Future<CommandResult> run() async {
    final ch = await client.execute(command);
    if (expired) {
      ch.close();
      throw TimeoutException('SSH exec');
    }
    channel = ch;
    final out = BytesBuilder(copy: false);
    final err = BytesBuilder(copy: false);
    var remaining = limit;
    var clipped = false;
    Future<void> read(Stream<Uint8List> stream, BytesBuilder target) =>
        stream.forEach((bytes) {
          if (bytes.length > remaining) {
            if (remaining > 0) target.add(bytes.sublist(0, remaining));
            remaining = 0;
            clipped = true;
          } else {
            target.add(bytes);
            remaining -= bytes.length;
          }
        });
    Future<void> write() async {
      if (input != null) ch.write(utf8.encode(input));
      await ch.stdin.close();
    }

    await Future.wait<void>([
      read(ch.stdout, out),
      read(ch.stderr, err),
      write(),
      ch.done,
    ], eagerError: true);
    return CommandResult(
      stdout: utf8.decode(out.takeBytes(), allowMalformed: true),
      stderr: utf8.decode(err.takeBytes(), allowMalformed: true),
      exitCode: ch.exitCode,
      truncated: clipped,
    );
  }

  try {
    return await run().timeout(timeout);
  } finally {
    expired = true;
    channel?.close();
  }
}
