#!/usr/bin/env python3
"""Can work outlive its window, be found again and be spoken to, without a resident service?

A model of the mechanism only, not of Skein's code: one process for one assignment, in a session of
its own. An append-only file is what happened, a folder of finished files is what it is told, a
kernel lock says whether it is alive. macOS and FreeBSD (kqueue). Usage: python3 probe_detach.py
"""

import fcntl
import json
import os
import pty
import resource
import select
import signal
import statistics
import sys
import tempfile
import time
from pathlib import Path


def worker(d, steps, pause):
    """Works in steps. Between two steps it looks once into the inbox. It never polls."""
    lock = os.open(d / "writer.lock", os.O_CREAT | os.O_RDWR)
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    log = os.open(d / "journal", os.O_CREAT | os.O_APPEND | os.O_WRONLY)
    n = 0

    def add(**r):
        nonlocal n
        n += 1
        os.write(log, (json.dumps({"seq": n, "at": time.time(), **r}) + "\n").encode())
        os.fsync(log)

    add(kind="open", pid=os.getpid())
    # A crash between recording a message and removing its file must not say it twice.
    seen = {r["id"] for r in records(d) if r["kind"] == "say"}
    for i in range(steps):
        for f in sorted((d / "inbox").iterdir()):
            if not f.name.startswith("."):
                if f.name not in seen:
                    seen.add(f.name)
                    add(kind="say", id=f.name, text=f.read_text())
                f.unlink()
        add(kind="step", i=i)
        time.sleep(pause)
    add(kind="done")


def tell(d, name, text):
    """All or nothing. The same id twice has no second effect while the first still waits."""
    tmp = d / "inbox" / f".{name}.{os.getpid()}"
    tmp.write_text(text)
    try:
        os.link(tmp, d / "inbox" / name)
        return True
    except FileExistsError:
        return False
    finally:
        tmp.unlink()


def alive(d):
    fd = os.open(d / "writer.lock", os.O_RDWR)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return False
    except BlockingIOError:
        return True
    finally:
        os.close(fd)


def records(d):
    return [json.loads(x) for x in (d / "journal").read_text().splitlines()]


def fresh():
    d = Path(tempfile.mkdtemp(prefix="skein-detach-"))
    (d / "inbox").mkdir()
    return d


out = {}

# 1. The window closes. One worker stays in the window's session, one has a session of its own.
for own in (False, True):
    d = fresh()
    pid, master = pty.fork()
    if pid == 0:
        if own:
            if os.fork():
                time.sleep(30)
                os._exit(0)
            os.setsid()
        worker(d, 8, 0.25)
        os._exit(0)
    time.sleep(0.8)
    os.close(master)
    time.sleep(2.2)
    out["survives_closed_window_" + ("own_session" if own else "same_session")] = records(d)[-1]["kind"] == "done"
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)

# 2. Told something from outside, twice under one id. When is it on record?
d = fresh()
if os.fork() == 0:
    os.setsid()
    worker(d, 40, 0.05)
    os._exit(0)
time.sleep(0.2)
sent = time.time()
first, again = tell(d, "m1", "use the second file"), tell(d, "m1", "use the second file")
time.sleep(0.4)
tell(d, "m1", "use the second file")  # and once more, after it was taken
time.sleep(0.2)
said = [r for r in records(d) if r["kind"] == "say"]
out["message_recorded_once"] = first and not again and len(said) == 1
out["message_to_record_ms"] = round(1000 * (said[0]["at"] - sent), 1)

# 3. Someone watches: woken by each record, not by a clock.
fd = os.open(d / "journal", os.O_RDONLY)
kq = select.kqueue()
kq.control([select.kevent(fd, select.KQ_FILTER_VNODE, select.KQ_EV_ADD | select.KQ_EV_CLEAR,
                          select.KQ_NOTE_EXTEND | select.KQ_NOTE_WRITE)], 0)
os.lseek(fd, 0, os.SEEK_END)
late, buf = [], b""
end = time.time() + 1.0
while time.time() < end:
    if kq.control(None, 1, 0.5):
        now = time.time()
        buf += os.read(fd, 1 << 20)
        *lines, buf = buf.split(b"\n")
        late += [1000 * (now - json.loads(x)["at"]) for x in lines]
out["watcher_delay_ms_median"] = round(statistics.median(late), 2)
os.wait()

# 4. Watching something that does nothing costs nothing.
while kq.control(None, 1, 0):
    pass
a = resource.getrusage(resource.RUSAGE_SELF)
kq.control(None, 1, 5)
b = resource.getrusage(resource.RUSAGE_SELF)
out["watcher_idle_5s_cpu_ms"] = round(1000 * (b.ru_utime + b.ru_stime - a.ru_utime - a.ru_stime), 2)

# 5. Killed outright: is that told apart from finished, and does the unread word survive?
d = fresh()
if (child := os.fork()) == 0:
    os.setsid()
    worker(d, 100, 0.2)
    os._exit(0)
time.sleep(0.3)
running = alive(d)
os.kill(child, signal.SIGKILL)
os.waitpid(child, 0)
tell(d, "m2", "said to nobody")
out["running_seen_as_running"] = running
out["killed_seen_as_dead"] = not alive(d) and records(d)[-1]["kind"] != "done"
if (child := os.fork()) == 0:
    worker(d, 1, 0)
    os._exit(0)
os.waitpid(child, 0)
out["word_said_while_nobody_ran_is_heard_later"] = any(r.get("id") == "m2" for r in records(d))

print(json.dumps(out, indent=1))
Path(__file__).with_name("probe_detach.json").write_text(json.dumps(out, indent=1) + "\n")
