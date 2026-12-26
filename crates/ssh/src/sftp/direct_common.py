# Embedded in both single-use SSH commands. No helper is installed.
import hashlib
import json
import os
import signal
import stat
import sys

BLOCK = 256 * 1024

def abort(*_):
    raise SystemExit(29)

signal.signal(signal.SIGHUP, abort)
signal.signal(signal.SIGTERM, abort)

def directory(path):
    flags = os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW
    if not path.startswith("/"):
        raise SystemExit(24)
    fd = os.open("/", flags)
    for part in path.split("/"):
        if not part:
            continue
        if part in (".", ".."):
            raise SystemExit(24)
        child = os.open(part, flags, dir_fd=fd)
        os.close(fd)
        fd = child
    return fd

def header():
    req = json.loads(sys.stdin.buffer.readline(65537))
    items = req["files"]
    if not 1 <= len(items) <= 32:
        raise SystemExit(24)
    for name, length in items:
        if name in ("", ".", "..") or "/" in name or length < 0:
            raise SystemExit(24)
    return req
