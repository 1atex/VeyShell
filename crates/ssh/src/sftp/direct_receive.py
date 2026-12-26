
import secrets

def receive(fd, name, length):
    tmp = ".veyshell-" + secrets.token_hex(16) + ".part"
    raw = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_RDWR, 0o600, dir_fd=fd)
    try:
        with os.fdopen(raw, "w+b") as output:
            left = length
            while left:
                chunk = sys.stdin.buffer.read(min(left, BLOCK))
                if not chunk:
                    raise SystemExit(27)
                output.write(chunk)
                left -= len(chunk)
            expected = sys.stdin.buffer.read(32)
            output.flush()
            os.fsync(raw)
            output.seek(0)
            digest = hashlib.sha256()
            for chunk in iter(lambda: output.read(BLOCK), b""):
                digest.update(chunk)
            if expected != digest.digest():
                raise SystemExit(26)
            staged = os.stat(tmp, dir_fd=fd, follow_symlinks=False)
            if not os.path.samestat(os.fstat(raw), staged):
                raise SystemExit(26)
            # Atomic publication without replacing even a dangling symlink.
            os.link("/proc/self/fd/" + str(raw), name, dst_dir_fd=fd, follow_symlinks=True)
    finally:
        os.unlink(tmp, dir_fd=fd)

def main():
    req = header()
    fd = directory(req["dest"])
    for name, _ in req["files"]:
        try:
            os.stat(name, dir_fd=fd, follow_symlinks=False)
        except FileNotFoundError:
            continue
        raise SystemExit(25)
    for name, length in req["files"]:
        receive(fd, name, length)
    print("\nVS1", req["token"], flush=True)

try:
    main()
except FileExistsError:
    raise SystemExit(25)
except OSError:
    raise SystemExit(28)
