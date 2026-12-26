#!/usr/bin/env python3
"""Independent TCP availability check. Run once per systemd timer tick."""
import argparse
import concurrent.futures
import fcntl
import json
import os
from pathlib import Path
import re
import socket
import stat
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import build_opener, HTTPRedirectHandler, ProxyHandler, Request


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def read(path):
    with path.open("rb") as stream:
        info = os.fstat(stream.fileno())
        if (info.st_uid != os.getuid() or info.st_mode & 0o077
                or not stat.S_ISREG(info.st_mode) or info.st_size > 65536):
            raise ValueError()
        return json.load(stream)


def targets(cfg):
    if not isinstance(cfg.get("targets"), list) or not 1 <= len(cfg["targets"]) <= 64:
        raise ValueError()
    items = {}
    for entry in cfg["targets"]:
        host, port, name = entry["host"], entry.get("port", 22), entry["name"]
        if (not re.fullmatch(r"[a-zA-Z0-9._:-]{1,253}", host)
                or type(port) is not int or not 1 <= port <= 65535
                or not re.fullmatch(r"[\w .()-]{1,60}", name) or name in items):
            raise ValueError()
        items[name] = (host, port)
    if not re.fullmatch(r"[0-9]+:[\w-]{16,}", cfg["token"]) or not re.fullmatch(r"-?\d+", str(cfg["chat"])):
        raise ValueError()
    return items


def probe(address):
    try:
        with socket.create_connection(address, timeout=3):
            return True
    except (socket.gaierror, socket.timeout, ConnectionError):
        return False
    except OSError:
        return None


def notify(cfg, text):
    try:
        url = "https://api.telegram.org/bot" + cfg["token"] + "/sendMessage"
        data = urlencode({"chat_id": cfg["chat"], "text": text}).encode()
        with build_opener(ProxyHandler({}), NoRedirect()).open(Request(url, data), timeout=6) as result:
            return json.loads(result.read(65536)).get("ok") is True
    except (OSError, ValueError, AttributeError):
        return False


def measure(cfg, previous, now, check=probe, send=notify):
    hosts = targets(cfg)
    states, changes = {}, []
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        for name, ok in zip(hosts, pool.map(check, hosts.values())):
            uid = f"{name}@{hosts[name][0]}:{hosts[name][1]}"
            old = previous.get(uid, {})
            down = old.get("down", False)
            run = old.get("run", 0) if 0 < now - old.get("time", 0) <= 180 else 0
            if ok is None or ok != down:
                run = 0
            else:
                run = min(run + 1, 2 if down else 3)
                if run == (2 if down else 3):
                    changes.append((uid, name, down))
            states[uid] = {"time": now, "run": run, "down": down}
    if changes:
        message = "\n".join(f"{name} · TCP " + ("снова доступен" if down else "недоступен")
                            for _, name, down in changes)
        if not send(cfg, "Veyra · внешний наблюдатель\n" + message):
            raise RuntimeError("delivery")
        for uid, _, down in changes:
            states[uid].update(down=not down, run=0)
    return states


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("config", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    cfg = read(args.config)
    hosts = targets(cfg)
    if args.check:
        print("Проверено целей", len(hosts))
        return
    state = args.config.with_suffix(".state")
    with args.config.open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        current = measure(cfg, read(state) if state.exists() else {}, int(time.time()))
        with tempfile.NamedTemporaryFile(dir=state.parent, delete=False) as tmp:
            tmp.write(json.dumps(current, ensure_ascii=False).encode())
            tmp.flush()
            os.fsync(tmp.fileno())
        os.replace(tmp.name, state)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        raise SystemExit("Veyra · ошибка конфигурации, доступа или доставки")
