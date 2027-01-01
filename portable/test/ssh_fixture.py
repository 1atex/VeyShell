"""Loopback-only SSH fixture. The PTY echoes bytes and never executes input."""
import asyncio
import os
from pathlib import Path
import secrets
import shutil
import sys
import tempfile

import asyncssh


async def echo(process):
    if process.command:
        # Fixed test responses only. Never pass a request to a shell.
        if process.command == 'test-input':
            process.stdout.write(await process.stdin.read())
            process.stderr.write(b'notice')
            process.exit(7)
        elif process.command == 'test-output':
            process.stdout.write(b'a' * 8192)
            process.exit(0)
        elif process.command == 'test-delay':
            await asyncio.sleep(.8)
            process.exit(0)
        else:
            process.exit(1)
        return
    process.stdout.write("Привет\n".encode())
    while True:
        try:
            block = await process.stdin.read(1000)
        except asyncssh.TerminalSizeChanged as event:
            process.stdout.write(f"size={event.width}x{event.height}\n".encode())
            continue
        if not block or block == b'fixture-close-pty\r':
            break
        process.stdout.write(b"echo=" + block)
    process.exit(0)


async def main():
    key = asyncssh.generate_private_key('ssh-ed25519')
    identity = asyncssh.generate_private_key('ssh-ed25519')
    password = secrets.token_urlsafe(24)
    phrase = secrets.token_urlsafe(24)
    auth_calls = []

    class Server(asyncssh.SSHServer):
        interactive = False

        def begin_auth(self, username):
            self.interactive = username == 'pam'
            return True

        def password_auth_supported(self):
            return not self.interactive

        def kbdint_auth_supported(self):
            return self.interactive

        def get_kbdint_challenge(self, username, lang, submethods):
            return '', '', '', [('Password for pam@freebsd.test: ', False)]

        def validate_kbdint_response(self, username, responses):
            auth_calls.append('pam')
            return username == 'pam' and list(responses) == [password]

        def validate_password(self, username, supplied):
            auth_calls.append('password')
            return username == 'fixture' and supplied == password

        def public_key_auth_supported(self):
            return True

        def validate_public_key(self, username, supplied):
            auth_calls.append('key')
            return username == 'fixture' and supplied == identity.convert_to_public()

    with tempfile.TemporaryDirectory() as tmp:
        remote = Path(tmp, 'sftp')
        remote.mkdir()
        async with asyncssh.listen(
            '127.0.0.1', 0,
            server_factory=Server,
            server_host_keys=[key],
            encoding=None,
            line_editor=False,
            process_factory=echo,
            sftp_factory=lambda chan: asyncssh.SFTPServer(chan, chroot=str(remote)),
            allow_scp=False,
        ) as server:
            env = dict(os.environ)
            env.update(
                VEY_FIXTURE_PORT=str(server.get_port()),
                VEY_FIXTURE_PIN=key.get_fingerprint('sha256'),
                VEY_FIXTURE_PASSWORD=password,
                VEY_FIXTURE_PHRASE=phrase,
                VEY_FIXTURE_PRIVATE=identity.export_private_key(
                    'openssh', passphrase=phrase, cipher_name='aes256-ctr', rounds=64
                ).decode(),
            )
            job = await asyncio.create_subprocess_exec(
                shutil.which('flutter') or 'flutter', 'test', '--no-pub',
                'test/ssh_loopback_test.dart', env=env
            )
            code = await job.wait()
            if code:
                return code
            # One password success, one deliberate failure, and at least one
            # key check. Neither host key rejection may reach password auth.
            if (auth_calls.count('password') != 2 or auth_calls.count('pam') != 1
                    or 'key' not in auth_calls):
                raise RuntimeError('Unexpected SSH authentication sequence')
    return 0


if __name__ == '__main__':
    sys.exit(asyncio.run(main()))
