"""Local-only ProxyJump and tunnel checks. Run with the SSH test dependencies."""
import asyncio
import os
import secrets
import shutil
import sys
import asyncssh


async def main():
    key = asyncssh.generate_private_key('ssh-ed25519')
    password = secrets.token_urlsafe(16)
    host = '127.0.0.1'

    class TestServer(asyncssh.SSHServer):
        def password_auth_supported(self):
            return True

        def validate_password(self, username, supplied):
            return username in ('jump', 'fixture') and supplied == password

        def connection_requested(self, dest_host, dest_port, orig_host, orig_port):
            return dest_host == host and dest_port == server.get_port()

        def server_requested(self, listen_host, listen_port):
            return listen_host == host and listen_port > 1024

    async def greet(process):
        process.stdout.write(b'hello\r\n')
        while True:
            try:
                if not await process.stdin.read(100):
                    return
            except asyncssh.TerminalSizeChanged:
                pass

    async with asyncssh.listen(
            host, 0, server_factory=TestServer, server_host_keys=[key],
            encoding=None, line_editor=False, process_factory=greet) as server:
        env = dict(os.environ, VEY_ROUTE_PORT=str(server.get_port()),
                   VEY_ROUTE_KEY=key.get_fingerprint('sha256'),
                   VEY_ROUTE_PASS=password)
        proc = await asyncio.create_subprocess_exec(
            shutil.which('flutter') or 'flutter', 'test', '--no-pub', '-j', '1',
            'test/routes_loopback_test.dart', 'test/routes_test.dart', env=env)
        return await proc.wait()


if __name__ == '__main__':
    sys.exit(asyncio.run(main()))
