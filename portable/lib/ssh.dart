import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math';
import 'dart:typed_data';

import 'package:dartssh2/dartssh2.dart';
import 'package:xterm/xterm.dart';

import 'models.dart';
import 'library.dart' show HostLibrary;
import 'routes.dart';
import 'commands.dart';
export 'commands.dart' show CommandResult;

/// No server-controlled prompt, file path, or credential reaches the error UI.
enum SshFailure implements Exception {
  disconnected('Session closed', 'Сеанс закрыт'),
  timeout('Server timed out', 'Сервер не ответил вовремя'),
  network(
    'Cannot reach the SSH server',
    'Не удалось подключиться к SSH-серверу',
  ),
  changedKey(
    'Host key changed. Connection blocked. Verify the key with the administrator.',
    'Ключ сервера изменился. Подключение заблокировано. Сверьте ключ с администратором.',
  ),
  untrustedKey('Host key not trusted', 'Ключ сервера не подтверждён'),
  invalidKey(
    'Check the private key and passphrase',
    'Проверьте закрытый ключ и пароль к нему',
  ),
  route(
    'Check the local route and trusted jump hosts. No direct fallback.',
    'Проверьте маршрут и доверенные промежуточные серверы. Подключение напрямую отключено.',
  ),
  proxy('Proxy connection failed', 'Не удалось подключиться через прокси'),
  proxyAuth(
    'Check proxy login and password',
    'Проверьте логин и пароль прокси',
  ),
  jumpAuth(
    'Check the saved login and key on the jump host',
    'Проверьте сохранённые данные входа и ключ промежуточного сервера',
  ),
  auth('Authentication failed', 'Ошибка аутентификации'),
  shell('Cannot start the shell', 'Не удалось запустить оболочку'),
  sftp('SFTP operation failed', 'Ошибка операции SFTP'),
  denied('Permission denied', 'Доступ запрещён'),
  missing('File or folder not found', 'Файл или папка не найдены'),
  exists('Name already in use', 'Это имя уже занято'),
  invalidPath(
    'Invalid file or folder name',
    'Недопустимое имя файла или папки',
  ),
  tooLarge('Exceeds in-memory read limit', 'Превышен лимит чтения в память'),
  incomplete('File transfer incomplete', 'Файл передан не полностью');

  const SshFailure(this._en, this._ru);
  final String _en;
  final String _ru;
  String message(bool russian) => russian ? _ru : _en;
}

/// dartssh2 4.5.1 supplies the OpenSSH SHA256:... text as UTF-8 bytes.
/// The callback persists the local endpoint pin before allowing authentication.
Future<void> verifyFingerprint(
  List<int> encoded,
  String? pinned,
  Future<bool> Function(String) confirmHostKey,
) async {
  final key = ascii.decode(encoded, allowInvalid: true);
  if (!RegExp(r'^SHA256:[A-Za-z0-9+/]{43}$').hasMatch(key)) {
    throw SshFailure.untrustedKey;
  }
  if (pinned != null) {
    if (pinned != key) throw SshFailure.changedKey;
    return;
  }
  if (!await confirmHostKey(key)) throw SshFailure.untrustedKey;
}

final _unsafeName = RegExp(
  r'[\x00-\x1f\x7f/\\\u202a-\u202e\u2066-\u2069\ufffd]',
);

bool _safeName(String name) =>
    name.isNotEmpty &&
    name != '.' &&
    name != '..' &&
    !_unsafeName.hasMatch(name);

String _absolute(String directory) {
  if (directory == '/') return directory;
  if (!directory.startsWith('/') ||
      !directory.substring(1).split('/').every(_safeName)) {
    throw SshFailure.invalidPath;
  }
  return directory;
}

String remoteChild(String directory, String name) {
  if (!_safeName(name)) throw SshFailure.invalidPath;
  return _absolute(directory) == '/' ? '/$name' : '$directory/$name';
}

String remoteParent(String directory) {
  final last = _absolute(directory).lastIndexOf('/');
  return last == 0 ? '/' : directory.substring(0, last);
}

class RemoteEntry {
  final String name;
  final String path;
  final bool isDirectory;
  final bool isLink;
  final int? size;
  final DateTime? modified;

  RemoteEntry(String directory, SftpName entry)
    : name = entry.filename,
      path = remoteChild(directory, entry.filename),
      isDirectory = entry.attr.isDirectory,
      isLink = entry.attr.isSymbolicLink,
      size = entry.attr.size,
      modified = entry.attr.modifyTime == null
          ? null
          : DateTime.fromMillisecondsSinceEpoch(entry.attr.modifyTime! * 1000);
}

// A bcrypt-protected OpenSSH key must not block the UI isolate.
Future<List<SSHKeyPair>> _decodeKeys(String pem, String phrase) async {
  try {
    return await Isolate.run(
      () => SSHKeyPair.fromPem(pem, phrase.isEmpty ? null : phrase),
    );
  } catch (_) {
    throw SshFailure.invalidKey;
  }
}

const _ioTimeout = Duration(seconds: 30);

/// Match only an unambiguous hidden password challenge. Some OpenPAM servers
/// report their own hostname even when the user connected to an IP address.
bool isPasswordChallenge(SSHUserInfoRequest request, String user) {
  if (request.name.isNotEmpty ||
      request.instruction.isNotEmpty ||
      request.prompts.length != 1 ||
      request.prompts.single.echo) {
    return false;
  }
  final text = request.prompts.single.promptText.replaceAll(
    RegExp(r'^[ \t]+|[ \t]+$'),
    '',
  );
  if (text.toLowerCase() == 'password:') return true;
  final prefix = 'Password for $user@';
  return text.startsWith(prefix) &&
      RegExp(r'^[A-Za-z0-9._-]+:$').hasMatch(text.substring(prefix.length));
}

enum TunnelKind { local, remote, dynamic }

class ActiveTunnel {
  final TunnelKind kind;
  final SSHPortForward handle;
  final String host;
  final int target;
  ActiveTunnel(this.kind, this.handle, this.host, this.target);
}

/// One PTY and one lazy SFTP channel per SSH connection. Never reconnect
/// automatically, especially when an operation may already have taken effect.
class SshSession {
  HostLibrary? routes;
  final _transports = <SSHClient>[];
  final _forwards = <ActiveTunnel>[];
  List<ActiveTunnel> get tunnels => List.unmodifiable(_forwards);

  Future<ActiveTunnel> startTunnel(
    TunnelKind kind,
    int port,
    String host,
    int target,
  ) async {
    final client = _client;
    if (!connected || client == null) throw SshFailure.disconnected;
    if (!routePortValid(port) ||
        (kind != TunnelKind.dynamic &&
            (!routeHostValid(host) || !routePortValid(target)))) {
      throw const LibraryError('invalid');
    }
    const bind = '127.0.0.1';
    final pending = switch (kind) {
      TunnelKind.local => client.forwardLocalPort(
        host,
        target,
        bindHost: bind,
        bindPort: port,
      ),
      TunnelKind.remote => client.forwardRemotePort(
        host,
        target,
        bindHost: bind,
        bindPort: port,
      ),
      TunnelKind.dynamic => client.forwardDynamic(
        bindHost: bind,
        bindPort: port,
      ),
    };
    final handle = await pending.timeout(
      _ioTimeout,
      onTimeout: () {
        pending.then((f) => f.close()).ignore();
        throw SshFailure.timeout;
      },
    );
    if (!connected || handle.isClosed) {
      handle.close().ignore();
      throw SshFailure.disconnected;
    }
    final opened = ActiveTunnel(kind, handle, host, target);
    _forwards.add(opened);
    handle.done.whenComplete(() => _forwards.remove(opened)).ignore();
    return opened;
  }

  Future<CommandResult> execute(
    String command, {
    Duration timeout = const Duration(seconds: 15),
    int limit = 131072,
    String? input,
  }) async {
    final client = _client;
    if (!connected || client == null || fileOnly) throw SshFailure.disconnected;
    try {
      return await executeChannel(
        client,
        command,
        timeout: timeout,
        limit: limit,
        input: input,
      );
    } on TimeoutException {
      throw SshFailure.timeout;
    } catch (_) {
      throw connected ? SshFailure.shell : SshFailure.disconnected;
    }
  }

  final terminal = Terminal(maxLines: 2000);
  final _done = Completer<void>();
  SSHClient? _client;
  SSHSession? _pty;
  Future<SftpClient>? _sftp;
  bool _started = false;

  Future<void> get done => _done.future;
  bool allowFileOnly = false;
  void Function()? onShellClosed;
  bool _sftpFirst = false;
  bool _openingShell = false;
  bool get fileOnly => _sftpFirst && _pty == null;
  bool get connected => (_pty != null || _sftpFirst) && !_done.isCompleted;

  void _checkOpen() {
    if (_done.isCompleted) throw SshFailure.disconnected;
  }

  Future<void> connect(
    Host host,
    Credentials credentials, {
    required Future<bool> Function(String fingerprint) confirmHostKey,
  }) async {
    _checkOpen();
    if (_started) throw StateError('Create a new session to reconnect.');
    _started = true;
    var stage = SshFailure.network;
    try {
      _client = await _dial(host, credentials, confirmHostKey);
      _checkOpen();
      if (allowFileOnly) {
        // A server can accept a PTY request yet immediately reject the
        // shell (ForceCommand internal-sftp). Don't request one at all.
        stage = SshFailure.sftp;
        _sftpFirst = true;
        await _files<void>((_) async {});
      } else {
        stage = SshFailure.shell;
        await openShell();
      }
    } catch (error) {
      close();
      if (error is LibraryError) {
        throw error.code == 'jumpLogin'
            ? SshFailure.jumpAuth
            : SshFailure.route;
      }
      if (error is SshFailure) rethrow;
      if (error is TimeoutException) throw SshFailure.timeout;
      if (error is SSHAuthFailError) throw SshFailure.auth;
      throw stage;
    }
  }

  /// An SFTP-first connection may opt into a shell later, using the
  /// existing, authenticated transport. A refusal keeps SFTP usable.
  Future<void> openShell() async {
    _checkOpen();
    final client = _client;
    if (client == null) throw SshFailure.disconnected;
    if (_pty != null) return;
    if (_openingShell) throw SshFailure.shell;
    _openingShell = true;
    try {
      final pending = client.shell(
        pty: SSHPtyConfig(
          width: terminal.viewWidth,
          height: terminal.viewHeight,
        ),
      );
      final shell = await pending.timeout(
        _ioTimeout,
        onTimeout: () {
          pending.then<void>((lateShell) => lateShell.close()).ignore();
          throw SshFailure.timeout;
        },
      );
      _checkOpen();
      _pty = shell;
      terminal.onOutput = send;
      terminal.onResize = (cols, rows, width, height) {
        if (_pty == shell && cols > 0 && rows > 0) {
          shell.resizeTerminal(cols, rows, width, height);
        }
      };
      shell.resizeTerminal(terminal.viewWidth, terminal.viewHeight);
      void ended() {
        if (_pty != shell) return;
        if (!_sftpFirst) {
          close();
          return;
        }
        terminal.onResize = null;
        terminal.onOutput = null;
        _pty = null;
        shell.close();
        onShellClosed?.call();
      }

      var streamsLeft = 2;
      for (final stream in [shell.stdout, shell.stderr]) {
        const Utf8Decoder(allowMalformed: true)
            .bind(stream)
            .listen(
              (text) {
                if (_pty == shell) terminal.write(text);
              },
              onError: (Object _) => ended(),
              onDone: () {
                if (--streamsLeft == 0) ended();
              },
            );
      }
    } on SshFailure {
      rethrow;
    } catch (_) {
      throw SshFailure.shell;
    } finally {
      _openingShell = false;
    }
  }

  Future<SSHClient> _dial(
    Host host,
    Credentials credentials,
    Future<bool> Function(String) confirm,
  ) async {
    final book = routes;
    if (book == null) {
      return _login(host, credentials, confirm, null, RouteSpec.direct);
    }
    final chain = book.routeChain(host);
    SSHClient? previous;
    for (final hop in chain) {
      _checkOpen();
      if (!identical(book.routeFor(hop.host), hop.route) ||
          !book.hosts.contains(hop.host)) {
        throw SshFailure.route;
      }
      if (hop.host.id == host.id) {
        return _login(host, credentials, confirm, previous, hop.route);
      }
      try {
        previous = await _login(
          hop.host,
          hop.login,
          (_) async => false,
          previous,
          hop.route,
        );
      } on SSHAuthFailError {
        throw SshFailure.jumpAuth;
      }
    }
    throw SshFailure.route;
  }

  Future<SSHClient> _login(
    Host host,
    Credentials credentials,
    Future<bool> Function(String) confirmHostKey,
    SSHClient? hop,
    RouteSpec via,
  ) async {
    SshFailure? refused;
    SSHSocket? socket;
    try {
      final keys = credentials.privateKey.trim().isEmpty
          ? null
          : await _decodeKeys(credentials.privateKey, credentials.passphrase);
      _checkOpen();
      if (hop != null) {
        socket = await hop
            .forwardLocal(host.host, host.port)
            .timeout(_ioTimeout);
      } else if (via.kind == RouteKind.direct) {
        socket = await SSHSocket.connect(
          host.host,
          host.port,
          timeout: const Duration(seconds: 15),
        );
      } else {
        try {
          socket = await proxySocket(
            via,
            host,
            cancelled: () => _done.isCompleted,
          );
        } on ProxyFailure catch (e) {
          throw e.auth ? SshFailure.proxyAuth : SshFailure.proxy;
        } catch (_) {
          throw SshFailure.proxy;
        }
      }
      _checkOpen();
      String? password = credentials.password.isEmpty
          ? null
          : credentials.password;
      // Share a single use across password and keyboard-interactive methods.
      String? takePassword() {
        final value = password;
        password = null;
        return value;
      }

      final client = SSHClient(
        socket,
        username: host.user,
        algorithms: const SSHAlgorithms(
          cipher: [
            SSHCipherType.chacha20poly1305,
            SSHCipherType.aes256gcm,
            SSHCipherType.aes128gcm,
          ],
          mac: [SSHMacType.hmacSha256Etm, SSHMacType.hmacSha512Etm],
        ),
        handshakeTimeout: const Duration(seconds: 90),
        keepAliveInterval: const Duration(seconds: 30),
        authTimeout: _ioTimeout,
        identities: keys,
        // Ask which methods are enabled before consuming the single-use
        // password. A PAM-only server can reject password auth outright.
        preferredAuthMethods: const [
          SSHAuthMethod.none,
          SSHAuthMethod.publicKey,
          SSHAuthMethod.password,
          SSHAuthMethod.keyboardInteractive,
        ],
        onPasswordRequest: password == null ? null : takePassword,
        onUserInfoRequest: password == null
            ? null
            : (request) {
                if (!isPasswordChallenge(request, host.user)) return null;
                final value = takePassword();
                return value == null ? null : [value];
              },
        onVerifyHostKey: (_, encoded) async {
          try {
            _checkOpen();
            await verifyFingerprint(encoded, host.fingerprint, confirmHostKey);
            return !_done.isCompleted;
          } catch (error) {
            refused = error is SshFailure ? error : SshFailure.untrustedKey;
            return false;
          }
        },
      );
      _transports.add(client);
      socket = null;
      client.done.then<void>((_) => close(), onError: (Object _) => close());
      await client.authenticated;
      password = null;
      _checkOpen();
      return client;
    } catch (_) {
      socket?.destroy();
      if (refused != null) throw refused!;
      rethrow;
    }
  }

  void send(String raw) {
    if (connected && raw.isNotEmpty) _pty?.write(utf8.encode(raw));
  }

  void close() {
    if (_done.isCompleted) return;
    _done.complete();
    terminal.onResize = null;
    terminal.onOutput = null;
    _pty = null;
    _sftp = null;
    for (final tunnel in _forwards.toList()) {
      tunnel.handle.close().ignore();
    }
    _forwards.clear();
    for (final client in _transports.reversed) {
      client.close().ignore();
    }
    _transports.clear();
    _client = null;
  }

  Future<SftpClient> _openSftp() async {
    final sftp = await _client!.sftp();
    try {
      _checkOpen();
      final handshake = await sftp.handshake.timeout(_ioTimeout);
      // dartssh2 automatically prefers POSIX rename, which can overwrite the
      // destination. Require SFTP v3 no-replace semantics, even after lstat.
      handshake.extensions.remove('posix-rename@openssh.com');
      return sftp;
    } catch (_) {
      sftp.close().ignore();
      rethrow;
    }
  }

  Future<T> _files<T>(Future<T> Function(SftpClient) action) async {
    if (!connected) throw SshFailure.disconnected;
    final pending = _sftp ??= _openSftp();
    SftpClient? client;
    try {
      client = await pending.timeout(_ioTimeout);
      _checkOpen();
      return await action(client);
    } catch (error) {
      if (client == null ||
          error is TimeoutException ||
          error is SftpAbortError) {
        if (_sftp == pending) _sftp = null;
        pending.then<void>((sftp) => sftp.close()).ignore();
      }
      if (error is SshFailure) rethrow;
      if (error is TimeoutException) throw SshFailure.timeout;
      if (error is SftpStatusError) {
        if (error.code == SftpStatusCode.permissionDenied)
          throw SshFailure.denied;
        if (error.code == SftpStatusCode.noSuchFile) throw SshFailure.missing;
      }
      throw SshFailure.sftp;
    }
  }

  Future<String> home() => _files(
    (sftp) async => _absolute(await sftp.absolute('.').timeout(_ioTimeout)),
  );

  Future<List<RemoteEntry>> list(String directory) => _files((sftp) async {
    final entries = <RemoteEntry>[];
    await for (final batch
        in sftp.readdir(_absolute(directory)).timeout(_ioTimeout)) {
      for (final item in batch) {
        if (!_safeName(item.filename)) continue;
        entries.add(RemoteEntry(directory, item));
      }
    }
    entries.sort((a, b) {
      if (a.isDirectory != b.isDirectory) return a.isDirectory ? -1 : 1;
      return a.name.toLowerCase().compareTo(b.name.toLowerCase());
    });
    return entries;
  });

  Future<void> mkdir(String path) => _files((sftp) async {
    await _requireMissing(sftp, path);
    await sftp
        .mkdir(path, SftpFileAttrs(mode: const SftpFileMode.value(448)))
        .timeout(_ioTimeout);
  });

  Future<void> rename(String from, String to) => _files((sftp) async {
    if (_absolute(from) == '/') throw SshFailure.invalidPath;
    await _requireMissing(sftp, to);
    await sftp.rename(from, to).timeout(_ioTimeout);
  });

  Future<void> upload(File local, String remote) async {
    final size = await local.length();
    return uploadStream(local.openRead(), size, remote);
  }

  Future<void> uploadStream(
    Stream<List<int>> stream,
    int expected,
    String remote, {
    Future<void> Function(int done, int total)? progress,
    void Function()? committing,
  }) => _files((sftp) async {
    if (expected < 0) throw SshFailure.incomplete;
    await progress?.call(0, expected);
    await _requireMissing(sftp, remote);
    final random = Random.secure();
    final suffix = base64Url.encode(
      List.generate(18, (_) => random.nextInt(256)),
    );
    final temp = remoteChild(remoteParent(remote), '.veyshell-$suffix.part');
    final file = await sftp
        .open(
          temp,
          mode:
              SftpFileOpenMode.create |
              SftpFileOpenMode.exclusive |
              SftpFileOpenMode.write,
        )
        .timeout(_ioTimeout);
    try {
      try {
        // Restrict access to the owner (0600) before sending any bytes.
        await file
            .setStat(SftpFileAttrs(mode: const SftpFileMode.value(384)))
            .timeout(_ioTimeout);
        var offset = 0;
        await for (final chunk in stream.timeout(_ioTimeout)) {
          _checkOpen();
          if (offset + chunk.length > expected) throw SshFailure.incomplete;
          if (chunk.isEmpty) continue;
          await file
              .writeBytes(Uint8List.fromList(chunk), offset: offset)
              .timeout(_ioTimeout);
          offset += chunk.length;
          await progress?.call(offset, expected);
        }
        if (offset != expected) throw SshFailure.incomplete;
        if ((await file.stat().timeout(_ioTimeout)).size != offset) {
          throw SshFailure.incomplete;
        }
      } finally {
        await file.close().timeout(_ioTimeout);
      }
      await _requireMissing(sftp, remote);
      // Cancellation is only accepted before the final no-replace rename.
      await progress?.call(expected, expected);
      committing?.call();
      await sftp.rename(temp, remote).timeout(_ioTimeout);
    } catch (_) {
      try {
        await sftp.remove(temp).timeout(_ioTimeout);
      } catch (_) {
        // A dead transport cannot clean up the private .part file. Never
        // retry a delete against a different, reconnected server.
      }
      rethrow;
    }
  });

  Future<void> download(String remote, File local) => _files((sftp) async {
    try {
      await local.create(exclusive: true);
    } on PathExistsException {
      throw SshFailure.exists;
    }
    try {
      final target = await local.open(mode: FileMode.writeOnlyAppend);
      try {
        await _read(sftp, remote, (bytes) async {
          await target.writeFrom(bytes);
        });
      } finally {
        await target.close();
      }
    } catch (_) {
      await local.delete().then<void>((_) {}, onError: (Object _) {});
      rethrow;
    }
  });

  /// For bounded in-memory consumers only. Mobile file export uses
  /// [readDownload] and never constructs a whole-file byte array.
  Future<Uint8List> downloadBytes(
    String remote, {
    int limit = 32 * 1024 * 1024,
  }) => _files((sftp) async {
    final data = BytesBuilder(copy: false);
    await _read(sftp, remote, data.add, limit: limit);
    return data.takeBytes();
  });

  Future<void> _read(
    SftpClient sftp,
    String path,
    FutureOr<void> Function(Uint8List) consume, {
    int? limit,
  }) async {
    final file = await sftp.open(_absolute(path)).timeout(_ioTimeout);
    try {
      final attrs = await file.stat().timeout(_ioTimeout);
      final size = attrs.size;
      if (attrs.mode != null && !attrs.isFile) throw SshFailure.invalidPath;
      if (size == null || size < 0) throw SshFailure.incomplete;
      if (limit != null && size > limit) throw SshFailure.tooLarge;
      var received = 0;
      await for (final chunk in file.read(length: size).timeout(_ioTimeout)) {
        _checkOpen();
        received += chunk.length;
        if (limit != null && received > limit) throw SshFailure.tooLarge;
        await consume(chunk);
      }
      if (received != size) throw SshFailure.incomplete;
    } finally {
      await file.close().timeout(_ioTimeout);
    }
  }

  /// Download from one open file handle. Reject a stale directory entry,
  /// a changed file during the read, or any mismatch at the resume boundary.
  Future<void> readDownload(
    String path, {
    required int offset,
    required int? expectedSize,
    required int? expectedModified,
    required Uint8List first,
    required Uint8List last,
    required Future<void> Function(int size, int? modified) opened,
    required Future<void> Function(Uint8List bytes) consume,
  }) => _files((sftp) async {
    final remote = _absolute(path);
    final item = await sftp.stat(remote, followLink: false).timeout(_ioTimeout);
    if (item.isSymbolicLink || (item.mode != null && !item.isFile)) {
      throw SshFailure.invalidPath;
    }
    final file = await sftp.open(remote).timeout(_ioTimeout);
    try {
      final before = await file.stat().timeout(_ioTimeout);
      final size = before.size;
      if (before.mode != null && !before.isFile) throw SshFailure.invalidPath;
      if (size == null ||
          offset < 0 ||
          size < offset ||
          (expectedSize != null && size != expectedSize) ||
          (expectedModified != null && before.modifyTime != expectedModified)) {
        throw SshFailure.incomplete;
      }
      if (offset != 0) {
        if (expectedSize == null ||
            expectedModified == null ||
            first.length != min(65536, offset) ||
            last.length != first.length) {
          throw SshFailure.incomplete;
        }
        Future<void> compare(int skip, Uint8List expected) async {
          final bytes = await file
              .readBytes(offset: skip, length: expected.length)
              .timeout(_ioTimeout);
          if (bytes.length != expected.length) throw SshFailure.incomplete;
          for (int i = 0; i < bytes.length; i++) {
            if (bytes[i] != expected[i]) throw SshFailure.incomplete;
          }
        }

        await compare(0, first);
        if (offset > first.length) await compare(offset - last.length, last);
      }
      await opened(size, before.modifyTime);
      var received = offset;
      await for (final bytes
          in file
              .read(
                offset: offset,
                length: size - offset,
                maxPendingRequests: 16,
              )
              .timeout(_ioTimeout)) {
        _checkOpen();
        received += bytes.length;
        if (received > size) throw SshFailure.incomplete;
        await consume(bytes);
      }
      final after = await file.stat().timeout(_ioTimeout);
      if (received != size ||
          after.size != size ||
          after.modifyTime != before.modifyTime)
        throw SshFailure.incomplete;
    } finally {
      await file.close().timeout(_ioTimeout);
    }
  });
}

Future<void> _requireMissing(SftpClient sftp, String path) async {
  if (_absolute(path) == '/') throw SshFailure.invalidPath;
  try {
    await sftp.stat(path, followLink: false).timeout(_ioTimeout);
  } on SftpStatusError catch (error) {
    if (error.code == SftpStatusCode.noSuchFile) return;
    rethrow;
  }
  throw SshFailure.exists;
}
