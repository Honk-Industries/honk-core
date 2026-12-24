#!/usr/bin/env python3
"""Is every message heard exactly once, whoever dies and whenever the work ends?

A model of the corrected protocol in ADR-0011 (draft), not Skein's code. macOS and FreeBSD (kqueue).

  worker   holds an exclusive lock and a second, observable one. Before it ends: look, unlock, look
           again, and go on if something is there and nobody else has taken over.
  client   publishes a file, then sees to it that the message gets on record: it follows the journal
           and the life of the worker, and becomes the worker itself if there is none. If the work was
           stopped on purpose after the message was sent, it does not: it says so and leaves it unheard.
  observer asks the system who holds the second lock. It never takes one.

Usage: python3 probe_inbox.py [rounds]
"""

import fcntl
import json
import os
import random
import select
import signal
import struct
import sys
import tempfile
import time
from pathlib import Path

ROUNDS = int(sys.argv[1]) if len(sys.argv) > 1 else 300
FLOCK = "qqihh"  # start, length, pid, type, whence: struct flock on macOS and FreeBSD (without sysid)


def holder(d):
    """Process id of the worker, or None. Takes no lock and creates nothing, so looking changes nothing."""
    try:
        fd = os.open(d / "alive", os.O_RDONLY)
    except FileNotFoundError:
        return None
    try:
        ask = struct.pack(FLOCK, 0, 0, 0, fcntl.F_WRLCK, 0)
        _, _, pid, kind, _ = struct.unpack(FLOCK, fcntl.fcntl(fd, fcntl.F_GETLK, ask))
        return None if kind == fcntl.F_UNLCK else pid
    finally:
        os.close(fd)


def records(d):
    try:
        return [json.loads(x) for x in (d / "journal").read_text().splitlines()]
    except FileNotFoundError:
        return []


def stopped_since(d, position):
    return any(r.get("stop") for r in records(d)[position:])


def heard(d, name):
    return sum(r.get("id") == name for r in records(d))


def waiting(d):
    return sorted(f for f in (d / "inbox").iterdir() if not f.name.startswith("."))


def stop(d):
    """What the worker does last when it is told to stop: it says so in the journal, and ends."""
    with open(d / "journal", "a") as log:
        log.write(json.dumps({"stop": True}) + "\n")
        log.flush()
    os._exit(0)


def work(d, step=0.0, die_after_record=False, unless_stopped_after=None):
    """Become the worker if there is none, and work until nothing is left. False if there is one.

    A sender who takes over names the position from which a stop counts. It is asked under the lock:
    the work may have been stopped between his last look and this moment.
    """
    lock = os.open(d / "writer.lock", os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        os.close(lock)
        return False
    if unless_stopped_after is not None and stopped_since(d, unless_stopped_after):
        os.close(lock)
        return True
    signal.signal(signal.SIGTERM, lambda *_: stop(d))
    seen_by_others = os.open(d / "alive", os.O_CREAT | os.O_RDWR)
    fcntl.lockf(seen_by_others, fcntl.LOCK_EX)
    log = os.open(d / "journal", os.O_CREAT | os.O_APPEND | os.O_WRONLY)
    while True:
        done = {r.get("id") for r in records(d)}
        for f in waiting(d):
            if f.name not in done:
                os.write(log, (json.dumps({"id": f.name}) + "\n").encode())
                if die_after_record:
                    os.kill(os.getpid(), signal.SIGKILL)
            f.unlink(missing_ok=True)
        time.sleep(step)  # the work itself
        if waiting(d):
            continue
        position = len(records(d))
        fcntl.lockf(seen_by_others, fcntl.LOCK_UN)
        fcntl.flock(lock, fcntl.LOCK_UN)
        if not waiting(d):
            break
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            break  # somebody else has taken over, and will look
        if stopped_since(d, position):
            break  # somebody else had taken over, and was stopped
        fcntl.lockf(seen_by_others, fcntl.LOCK_EX)
    for fd in (log, seen_by_others, lock):
        os.close(fd)
    return True


def tell(d, name, limit=20, between=lambda: None):
    """Publish, then stay until it is on record. False if the work was stopped before it was heard."""
    position = len(records(d))
    tmp = d / "inbox" / f".{name}.{os.getpid()}"
    tmp.write_text("words")
    os.rename(tmp, d / "inbox" / name)
    end = time.time() + limit
    while not heard(d, name):
        if stopped_since(d, position):
            return False
        if time.time() > end:
            raise SystemExit(f"{name}: never heard")
        between()  # for the test: what may happen after the look and before the lock
        if work(d, unless_stopped_after=position):
            continue
        kq = select.kqueue()
        fd = os.open(d / "journal", os.O_RDONLY | os.O_CREAT)
        watch = [select.kevent(fd, select.KQ_FILTER_VNODE, select.KQ_EV_ADD | select.KQ_EV_CLEAR, select.KQ_NOTE_EXTEND | select.KQ_NOTE_WRITE)]
        pid = holder(d)
        try:
            if pid:
                watch.append(select.kevent(pid, select.KQ_FILTER_PROC, select.KQ_EV_ADD, select.KQ_NOTE_EXIT))
            kq.control(watch, 0)
            # Between the lock and this line the worker may have ended or recorded it: look again.
            if pid and holder(d) == pid and not heard(d, name):
                kq.control(None, 1, max(0.0, end - time.time()))
        except ProcessLookupError:
            pass
        finally:
            os.close(fd)
            kq.close()
    return True


def fresh():
    d = Path(tempfile.mkdtemp(prefix="skein-inbox-"))
    (d / "inbox").mkdir()
    return d


def child(what):
    pid = os.fork()
    if pid == 0:
        try:
            what()
            os._exit(0)
        except BaseException as e:  # noqa: BLE001 - reported through the exit code
            print("child:", repr(e), file=sys.stderr)
            os._exit(1)
    return pid


out = {}
rng = random.Random(7)

# 1. The worker is killed while a message lies unread, and the client goes on by itself.
d = fresh()
w = child(lambda: work(d, step=60))
time.sleep(0.2)
c = child(lambda: tell(d, "m"))
time.sleep(0.2)
unread = not heard(d, "m")
os.kill(w, signal.SIGKILL)
killed = time.time()
os.waitpid(w, 0)
code = os.waitpid(c, 0)[1]
out["worker_killed_message_unread_then_heard_once"] = unread and code == 0 and heard(d, "m") == 1
out["ms_until_taken_over"] = round(1000 * (time.time() - killed), 1)

# 2. Killed between writing it down and removing the file.
d = fresh()
w = child(lambda: (os.rename(*(lambda t: (t.write_text("x"), (t, d / "inbox/m"))[1])(d / "inbox/.m")), work(d, die_after_record=True)))
os.waitpid(w, 0)
left = len(waiting(d))
work(d)
out["killed_between_record_and_removal_heard_once"] = left == 1 and heard(d, "m") == 1 and not waiting(d)

# 3. Stopped on purpose with a message unread: the sender does not start the work again. A new message does.
d = fresh()
w = child(lambda: work(d, step=60))
time.sleep(0.2)
c = child(lambda: os._exit(0 if tell(d, "before") is False else 1))
time.sleep(0.2)
os.kill(w, signal.SIGTERM)
os.waitpid(w, 0)
quiet = os.waitpid(c, 0)[1] == 0 and not heard(d, "before") and holder(d) is None
out["stopped_work_stays_stopped"] = quiet
out["and_goes_on_when_told_something_new"] = tell(d, "after") and heard(d, "after") == 1

# 3b. The same, with the stop falling exactly between the sender's look and his taking the lock.
d = fresh()
w = child(lambda: work(d, step=60))
time.sleep(0.2)
out["stopped_between_look_and_lock_stays_stopped"] = (
    tell(d, "before", between=lambda: holder(d) == w and (os.kill(w, signal.SIGTERM), os.waitpid(w, 0))) is False
    and not heard(d, "before") and holder(d) is None)

# 4. Looking does not hinder a worker from starting, and leaves nothing behind.
d = fresh()
out["looking_creates_nothing"] = holder(d) is None and not (d / "alive").exists()
until = time.time() + 1.5
looker = child(lambda: [holder(d) for _ in iter(lambda: time.time() < until, False)])
refused = sum(not work(d) for _ in range(2000))
os.waitpid(looker, 0)
out["starts_refused_while_somebody_looks"] = refused

# 5. Several clients at the moment when the work ends, again and again.
lost = twice = files = 0
for n in range(ROUNDS):
    d = fresh()
    names = [f"m{i}" for i in range(3)]
    kids = [child(lambda: work(d, step=rng.random() * 0.003))]
    for name in names:
        delay = rng.random() * 0.004
        kids.append(child(lambda name=name, delay=delay: (time.sleep(delay), tell(d, name))))
    if n % 3 == 0:  # and sometimes the worker dies
        time.sleep(rng.random() * 0.004)
        try:
            os.kill(kids[0], signal.SIGKILL)
        except ProcessLookupError:
            pass
    for k in kids:
        os.waitpid(k, 0)
    counts = [heard(d, name) for name in names]
    lost += counts.count(0)
    twice += sum(x > 1 for x in counts)
    files += len(waiting(d))
out["rounds_with_three_clients"] = ROUNDS
out["messages_lost"], out["messages_heard_twice"], out["files_left_behind"] = lost, twice, files

# 6. Senders who vanish as soon as they have sent. Not always heard at once, never lost.
late = lost = 0
for n in range(ROUNDS):
    d = fresh()
    kids = [child(lambda: work(d, step=rng.random() * 0.003))]
    for i in range(3):
        delay = rng.random() * 0.004
        tmp = d / "inbox" / f".v{i}"
        kids.append(child(lambda i=i, delay=delay, tmp=tmp: (time.sleep(delay), tmp.write_text("x"), os.rename(tmp, d / "inbox" / f"v{i}"))))
    for k in kids:
        os.waitpid(k, 0)
    late += len(waiting(d))
    work(d)  # the next start
    lost += sum(heard(d, f"v{i}") != 1 for i in range(3))
out["vanished_senders_waiting_for_the_next_start"], out["vanished_senders_lost_or_doubled"] = late, lost

print(json.dumps(out, indent=1))
Path(__file__).with_name("probe_inbox.json").write_text(json.dumps(out, indent=1) + "\n")
