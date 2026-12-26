
import secrets
import shlex
import subprocess
import tempfile
import time

def send(proc, req, folder, token):
    files = req["files"]
    proc.stdin.write((json.dumps(dict(files=files, dest=req["dest"], token=token), ensure_ascii=False) + "\n").encode())
    sent = 0
    last = 0
    for name, length in files:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
        with os.fdopen(fd, "rb") as source:
            before = os.fstat(fd)
            if not stat.S_ISREG(before.st_mode) or before.st_size != length:
                raise SystemExit(23)
            digest = hashlib.sha256()
            left = length
            while left:
                chunk = source.read(min(left, BLOCK))
                if not chunk:
                    raise SystemExit(23)
                digest.update(chunk)
                proc.stdin.write(chunk)
                sent += len(chunk)
                left -= len(chunk)
                now = time.monotonic()
                if now - last >= 0.25:
                    print("\nVS1", sent, flush=True)
                    last = now
            if os.fstat(fd).st_ctime_ns != before.st_ctime_ns:
                raise SystemExit(23)
            proc.stdin.write(digest.digest())
    proc.stdin.close()
    print("\nVS1", sent, flush=True)

def main():
    req = header()
    peer = req["peer"]
    folder = directory(req["source"])
    with tempfile.TemporaryDirectory(dir="/tmp") as work:
        known = os.path.join(work, "host")
        with open(known, "x", encoding="ascii") as output:
            output.write("veyshell-destination " + peer["key"] + "\n")
        # No client config, forwarded agents, prompts, host discovery or key enrollment.
        args = ["/usr/bin/ssh", "-T", "-F", "/dev/null", "-oBatchMode=yes",
                "-oIdentityAgent=none", "-oForwardAgent=no", "-oConnectTimeout=12",
                "-oPreferredAuthentications=publickey", "-oStrictHostKeyChecking=yes",
                "-oHostKeyAlias=veyshell-destination", "-oGlobalKnownHostsFile=/dev/null",
                "-oUserKnownHostsFile=" + known, "-oUpdateHostKeys=no", "-oCheckHostIP=no",
                "-oServerAliveInterval=15", "-oServerAliveCountMax=3",
                "-l", peer["user"], "-p", str(peer["port"]), "--", peer["host"],
                "python3 -I -c " + shlex.quote(RECEIVER)]
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, env={"PATH":"/usr/bin:/bin"})
        try:
            try:
                token = secrets.token_hex(16)
                send(proc, req, folder, token)
            except BrokenPipeError:
                pass
            # A login shell can write a banner before the receiver starts.
            reply = proc.stdout.read(65536)
            result = proc.wait(timeout=10)
            if result in (24, 25, 26, 27, 28, 127):
                raise SystemExit(result)
            if result != 0 or b"\nVS1 " + token.encode() + b"\n" not in reply:
                raise SystemExit(22)
            print("\nVS1 complete", flush=True)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()

try:
    main()
except OSError:
    raise SystemExit(23)
