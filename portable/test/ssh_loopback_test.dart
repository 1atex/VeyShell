import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/models.dart';
import 'package:veyshell/ssh.dart';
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
      session.send('still-open\r');
      await waitForText('echo=still-open');
      session.close();
      await session.done;
      final keyed = SshSession();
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
    },
    skip: !env.containsKey('VEY_FIXTURE_PORT'),
    timeout: const Timeout(Duration(seconds: 90)),
  );
}
