import 'dart:convert';

import 'package:dartssh2/dartssh2.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/ssh.dart';

void main() {
  test('only a single hidden password prompt can use a saved password', () {
    bool accepts(String text, {bool echo = false, String hint = ''}) =>
        isPasswordChallenge(
          SSHUserInfoRequest('', hint, [SSHUserInfoPrompt(text, echo)]),
          'alex',
        );
    expect(accepts('Password: '), isTrue);
    expect(accepts('Password for alex@freebsd.test: '), isTrue);
    expect(accepts('Password for other@freebsd.test: '), isFalse);
    expect(accepts('Password: ', echo: true), isFalse);
    expect(accepts('Password: ', hint: 'Use OTP'), isFalse);
    expect(accepts('Verification code: '), isFalse);
    expect(accepts('Password for alex@host:\nOTP:'), isFalse);
    final multiple = SSHUserInfoRequest('', '', [
      SSHUserInfoPrompt('Password:', false),
      SSHUserInfoPrompt('PIN:', false),
    ]);
    expect(isPasswordChallenge(multiple, 'alex'), isFalse);
  });

  test('TOFU never offers to silently replace a saved host key', () async {
    final pin =
        'SHA256:${base64.encode(List.filled(32, 1)).replaceAll('=', '')}';
    final other =
        'SHA256:${base64.encode(List.filled(32, 2)).replaceAll('=', '')}';
    var prompts = 0;
    Future<bool> approve(String received) async {
      prompts++;
      expect(received, pin);
      return true;
    }

    await verifyFingerprint(utf8.encode(pin), null, approve);
    await verifyFingerprint(utf8.encode(pin), pin, approve);
    expect(prompts, 1);
    await expectLater(
      verifyFingerprint(utf8.encode(other), pin, approve),
      throwsA(SshFailure.changedKey),
    );
    await expectLater(
      verifyFingerprint([1, 2, 3], null, approve),
      throwsA(SshFailure.untrustedKey),
    );
    await expectLater(
      verifyFingerprint(utf8.encode(pin), null, (_) async => false),
      throwsA(SshFailure.untrustedKey),
    );
    expect(prompts, 1);
  });

  test('remote paths remain absolute, scoped and unambiguous', () {
    expect(remoteParent('/'), '/');
    expect(remoteParent('/вар/www'), '/вар');
    expect(remoteParent('/x'), '/');
    expect(remoteChild('/', 'ログ'), '/ログ');
    expect(remoteChild('/home', 'one two'), '/home/one two');
    for (final name in [
      '',
      '.',
      '..',
      'a/b',
      r'a\b',
      '\u0000',
      'a\n',
      '\u202e',
      '\ufffd',
    ]) {
      expect(() => remoteChild('/', name), throwsA(SshFailure.invalidPath));
    }
    for (final path in ['.', '../dir', '/home/../me', '/home//me']) {
      expect(() => remoteChild(path, 'x'), throwsA(SshFailure.invalidPath));
    }
  });

  test('SFTP listing distinguishes directories and links', () {
    RemoteEntry entry(int mode) => RemoteEntry(
      '/etc',
      SftpName(
        filename: 'test',
        longname: 'unused',
        attr: SftpFileAttrs(
          mode: SftpFileMode.value(mode),
          size: 12,
          modifyTime: 123,
        ),
      ),
    );
    final dir = entry(0x4000);
    expect(dir.path, '/etc/test');
    expect(dir.isDirectory, isTrue);
    expect(dir.modified!.millisecondsSinceEpoch, 123000);
    expect(entry(0xa000).isLink, isTrue);
    expect(entry(0x8000).size, 12);
  });

  test(
    'closing a session is idempotent and disables file operations',
    () async {
      final session = SshSession();
      session.close();
      session.close();
      await session.done;
      expect(session.connected, isFalse);
      await expectLater(session.list('/'), throwsA(SshFailure.disconnected));
    },
  );
}
