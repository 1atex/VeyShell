import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
import 'package:veyshell/transfer.dart';
import 'package:veyshell/library.dart';
import 'vault_test.dart' show Memory, Remote;

void main() {
  final env = Platform.environment;
  test(
    'real loopback SSH, encrypted key, PTY and concurrent SFTP',
    () async {
      final pin = env['VEY_FIXTURE_PIN']!;
      final password = Credentials(password: env['VEY_FIXTURE_PASSWORD']!);
      final port = int.parse(env['VEY_FIXTURE_PORT']!);
      final wrongPin =
          'SHA256:${base64.encode(List.filled(32, 0)).replaceAll('=', '')}';
      Host host(String? fingerprint, {String user = 'fixture'}) => Host(
        id: 'fixture',
        name: 'Loopback',
        host: '127.0.0.1',
        port: port,
        user: user,
        group: '',
        fingerprint: fingerprint,
      );
      Future<bool> unexpected(String _) => fail('Unexpected host key prompt');
      for (final wrong in [false, true]) {
        final rejected = SshSession();
        addTearDown(rejected.close);
        await expectLater(
          rejected.connect(
            host(wrong ? wrongPin : null),
            password,
            confirmHostKey: wrong ? unexpected : (_) async => false,
          ),
          throwsA(wrong ? SshFailure.changedKey : SshFailure.untrustedKey),
        );
        await rejected.done;
      }
      final failed = SshSession();
      addTearDown(failed.close);
      await expectLater(
        failed.connect(
          host(pin),
          const Credentials(password: 'invalid'),
          confirmHostKey: unexpected,
        ),
        throwsA(SshFailure.auth),
      );
      final interactive = SshSession();
      addTearDown(interactive.close);
      await interactive.connect(
        host(pin, user: 'pam'),
        password,
        confirmHostKey: unexpected,
      );
      expect(interactive.connected, isTrue);
      interactive.close();
      final session = SshSession();
      addTearDown(session.close);
      final remoteVault = Remote();
      final sourceBook = HostLibrary(local: Memory(), transport: remoteVault);
      final dest = HostLibrary(local: Memory(), transport: remoteVault);
      await sourceBook.load();
      await dest.load();
      await sourceBook.save(host(null), password);
      await sourceBook.pin('fixture', pin);
      await dest.joinVault(
        await sourceBook.createVault(share: true),
        share: true,
      );
      expect(dest.hosts.single.fingerprint, isNull);
      var prompts = 0;
      await session.connect(
        dest.hosts.single,
        await dest.credentials('fixture'),
        confirmHostKey: (key) async {
          prompts++;
          await dest.pin('fixture', key);
          return key == pin;
        },
      );
      expect(prompts, 1);
      expect(session.connected, isTrue);
      Future<void> waitForText(String expected) async {
        for (var n = 0; n < 100; n++) {
          if (session.terminal.buffer.getText().contains(expected)) return;
          await Future<void>.delayed(const Duration(milliseconds: 50));
        }
        fail('Missing PTY response: $expected');
      }

      await waitForText('Привет');
      session.terminal.resize(92, 26);
      await waitForText('size=92x26');
      session.send('hello\r');
      await waitForText('echo=hello');
      final result = await session.execute(
        'test-input',
        input: 'Привет из stdin',
      );
      expect(result.stdout, 'Привет из stdin');
      expect(result.stderr, 'notice');
      expect(result.exitCode, 7);
      final bounded = await session.execute('test-output', limit: 32);
      expect(bounded.stdout.length, 32);
      expect(bounded.truncated, isTrue);
      await expectLater(
        session.execute(
          'test-delay',
          timeout: const Duration(milliseconds: 150),
        ),
        throwsA(SshFailure.timeout),
      );

      final local = await Directory.systemTemp.createTemp('loopback-');
      addTearDown(() => local.delete(recursive: true));
      expect(await session.home(), '/');
      await session.mkdir('/папка');
      await expectLater(
        session.uploadStream(Stream.value([1, 2]), 100, '/папка/broken'),
        throwsA(SshFailure.incomplete),
      );
      expect(await session.list('/папка'), isEmpty);
      final source = File('${local.path}/source');
      final bytes = Uint8List.fromList(List.generate(200000, (i) => i % 251));
      await source.writeAsBytes(bytes);
      const remote = '/папка/a';
      await session.upload(source, remote);
      expect((await session.list('/папка')).single.size, bytes.length);
      await expectLater(
        session.upload(source, remote),
        throwsA(SshFailure.exists),
      );
      await expectLater(
        session.rename(remote, '/папка'),
        throwsA(SshFailure.exists),
      );
      await expectLater(
        session.downloadBytes(remote, limit: 1),
        throwsA(SshFailure.tooLarge),
      );
      await expectLater(
        session.download(remote, source),
        throwsA(SshFailure.exists),
      );
      await session.rename(remote, '/папка/b');
      final copy = File('${local.path}/copy');
      await session.download('/папка/b', copy);
      expect(await copy.readAsBytes(), orderedEquals(bytes));
      expect(await session.downloadBytes('/папка/b'), orderedEquals(bytes));
      final entry = (await session.list('/папка')).single;
      final partial = await PendingDownload.start(session, entry, cache: local);
      final first = TransferControl(entry.name, TransferStage.receiving);
      first.addListener(() {
        if (first.done > 0) first.detach();
      });
      await expectLater(
        partial.receive(session, first),
        throwsA(SshFailure.incomplete),
      );
      expect(partial.received, inInclusiveRange(1, bytes.length - 1));
      final next = TransferControl(entry.name, TransferStage.receiving);
      await partial.receive(session, next);
      expect(partial.ready, isTrue);
      await partial.verify(next);
      expect(await partial.file.readAsBytes(), orderedEquals(bytes));
      await partial.discard();
      expect(await partial.folder.exists(), isFalse);
      await expectLater(
        session.readDownload(
          entry.path,
          offset: 10000,
          expectedSize: bytes.length,
          expectedModified: entry.modified!.millisecondsSinceEpoch ~/ 1000,
          first: Uint8List(10000),
          last: Uint8List(10000),
          opened: (_, _) async => fail('Accepted a stale partial file'),
          consume: (_) async => fail('Downloaded before checking prefix'),
        ),
        throwsA(SshFailure.incomplete),
      );
      await expectLater(
        session.uploadStream(
          Stream.value(bytes),
          bytes.length,
          '/папка/cancelled',
          progress: (n, _) async {
            if (n > 0) throw SshFailure.incomplete;
          },
        ),
        throwsA(SshFailure.incomplete),
      );
      expect((await session.list('/папка')).single.path, entry.path);
      session.send('still-open\r');
      await waitForText('echo=still-open');
      session.close();
      await session.done;
      final keyed = SshSession()..allowFileOnly = true;
      addTearDown(keyed.close);
      await sourceBook.save(
        host(pin),
        Credentials(
          privateKey: env['VEY_FIXTURE_PRIVATE']!,
          passphrase: env['VEY_FIXTURE_PHRASE']!,
        ),
      );
      await sourceBook.push();
      await dest.pull(discardLocal: true);
      await keyed.connect(
        dest.hosts.single,
        await dest.credentials('fixture'),
        confirmHostKey: unexpected,
      );
      expect(keyed.connected, isTrue);
      expect(keyed.fileOnly, isTrue);
      expect(await keyed.home(), '/');
      await keyed.openShell();
      expect(keyed.fileOnly, isFalse);
      final closed = Completer<void>();
      keyed.onShellClosed = () => closed.complete();
      keyed.send('fixture-close-pty\r');
      await closed.future.timeout(const Duration(seconds: 5));
      expect(keyed.fileOnly, isTrue);
      expect(await keyed.home(), '/');
    },
    skip: !env.containsKey('VEY_FIXTURE_PORT'),
    timeout: const Timeout(Duration(seconds: 90)),
  );
}
