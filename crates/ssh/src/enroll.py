# Linux only. One process owns the locks until a separate SSH login succeeds.
import base64
import fcntl
import os
import signal
import stat
import sys

LIMIT = 1024 * 1024
DIRECTORY = os.O_DIRECTORY | os.O_NOFOLLOW
KEYS = "authorized_keys"
aborted = reading = False


def require(ok):
    if not ok:
        raise ValueError()


def abort(*args):
    # Never interrupt an append or its undo between syscalls.
    global aborted
    aborted = True
    if reading:
        raise InterruptedError()


def receive(limit):
    global reading
    reading = True
    try:
        require(not aborted)
        signal.alarm(60)
        return sys.stdin.buffer.readline(limit)
    finally:
        reading = False
        signal.alarm(0)


def check(info, directory):
    require(info.st_uid == os.geteuid() and not info.st_mode & 0o022)
    if directory:
        require(stat.S_ISDIR(info.st_mode))
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
        require(not info.st_mode & 0o7000 and info.st_size <= LIMIT)


def named(fd, parent, name):
    info = os.fstat(fd)
    require(os.path.samestat(info, os.stat(name, dir_fd=parent, follow_symlinks=False)))
    check(info, name != KEYS)
    return info


def lock(fd):
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)


def home_dir():
    path = os.environ["HOME"]
    require(path.startswith("/") and path != "/" and ".." not in path.split("/"))
    parent = os.open("/", DIRECTORY)
    for part in path.split("/"):
        if part:
            child = os.open(part, DIRECTORY, dir_fd=parent)
            os.close(parent)
            parent = child
    check(os.fstat(parent), True)
    return parent


def contents(fd):
    size = os.fstat(fd).st_size
    require(size <= LIMIT)
    data = os.pread(fd, LIMIT + 1, 0)
    require(len(data) == size)
    return data


def install(home, folder, line, blob):
    flags = os.O_RDWR | os.O_APPEND | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_NOATIME
    try:
        fd = os.open(KEYS, flags | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=folder)
        created = True
    except FileExistsError:
        check(os.stat(KEYS, dir_fd=folder, follow_symlinks=False), False)
        fd = os.open(KEYS, flags, dir_fd=folder)
        created = False

    def verify(expected):
        check(os.fstat(home), True)
        named(folder, home, ".ssh")
        named(fd, folder, KEYS)
        require(contents(fd) == expected)

    committed = False
    written = 0
    expected = b""
    try:
        lock(fd)
        info = named(fd, folder, KEYS)
        old = contents(fd)
        require(not created or not old)
        found = False
        for row in old.split(b"\n"):
            if blob in row:
                # Never turn an options-prefixed key into an unrestricted grant.
                require(row.split(None, 2)[:2] == [b"ssh-ed25519", blob])
                found = True
        verify(old)
        expected = old
        if not found:
            addition = (b"\n" if old and not old.endswith(b"\n") else b"") + line
            require(len(old) + len(addition) <= LIMIT and not aborted)
            written = os.write(fd, addition)
            expected = old + addition[:written]
            require(written == len(addition))
            os.fsync(fd)
            os.fsync(folder)
            verify(expected)
        require(not aborted)
        print("READY", flush=True)
        decision = receive(10)
        require(decision in (b"COMMIT\n", b"ROLLBACK\n"))
        verify(expected)
        committed = decision == b"COMMIT\n" and not aborted
        return committed
    finally:
        if not committed and (written or created):
            # Locks are advisory. Leave unexpected edits intact for manual review.
            verify(expected)
            if created:
                os.unlink(KEYS, dir_fd=folder)
                os.fsync(folder)
            else:
                os.ftruncate(fd, len(old))
                os.utime(fd, ns=(info.st_atime_ns, info.st_mtime_ns))
                os.fsync(fd)


def main():
    for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(sig, abort)
    line = receive(88)
    blob = line[12:80]
    raw = base64.b64decode(blob, validate=True)
    require(len(raw) == 51 and raw.startswith(b"\0\0\0\x0bssh-ed25519\0\0\0\x20"))
    require(line == b"ssh-ed25519 " + base64.b64encode(raw) + b" Veyra\n")
    os.umask(0o077)
    home = home_dir()
    lock(home)
    try:
        os.mkdir(".ssh", 0o700, dir_fd=home)
        created = True
    except FileExistsError:
        created = False
    folder = os.open(".ssh", DIRECTORY, dir_fd=home)
    committed = False
    try:
        named(folder, home, ".ssh")
        lock(folder)
        if created:
            os.fsync(home)
        committed = install(home, folder, line, blob)
    finally:
        if created and not committed:
            named(folder, home, ".ssh")
            os.rmdir(".ssh", dir_fd=home)
            os.fsync(home)
    print("COMMITTED" if committed else "ROLLED_BACK", flush=True)


try:
    main()
except (OSError, ValueError, KeyError):
    os._exit(1)
