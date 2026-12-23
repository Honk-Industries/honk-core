#!/usr/bin/env python3
"""Drives the prototype in a real terminal emulator (a private tmux server) and checks what is on it.

usage: check.py [EXPORT.json ...]     exports of real threads, from `skein export --thread DIR`
"""
import os, random, re, shutil, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
BIN = os.path.join(HERE, "target/release/skein-proto")
failed = []


def ok(name, cond, detail=""):
    print(("ok    " if cond else "FAIL  ") + name)
    if not cond:
        failed.append(name)
        if detail:
            print("      " + str(detail).replace("\n", "\n      ")[:3000])


class T:
    """One prototype in one terminal, with its own pretend morning."""

    def __init__(self, w=90, h=28, args="", env="", workers=None, shell=False):
        self.dir = tempfile.mkdtemp(prefix="skein-check-")
        self.sock = f"skein-check-{random.randrange(10**9)}"
        self.env = {**os.environ, "SKEIN_PROTO_DIR": self.dir + "/w", "LANG": "en_US.UTF-8", "SKEIN_BELL": "0"}
        if workers:
            self.cli("reset", "--workers", str(workers))
        cmd = "exec bash --norc -i" if shell else f"{env} {BIN} {args}; echo EXIT $?; exec cat"
        subprocess.run(["tmux", "-L", self.sock, "-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", str(w), "-y", str(h), cmd], env=self.env, check=True)
        self.tmux("set", "-g", "history-limit", "50000")
        time.sleep(0.4)

    def tmux(self, *a):
        return subprocess.run(["tmux", "-L", self.sock, *a], capture_output=True, text=True).stdout

    def cli(self, *a):
        r = subprocess.run([BIN, *a], env=self.env, capture_output=True, text=True, stdin=subprocess.DEVNULL)
        return r.returncode, r.stdout + r.stderr

    def key(self, *keys, wait=0.15):
        for k in keys:
            self.tmux("send-keys", "-t", "t", k)
            time.sleep(0.03)
        time.sleep(wait)

    def type(self, text, wait=0.15):
        self.tmux("send-keys", "-t", "t", "-l", text)
        time.sleep(wait)

    def paste(self, text):
        subprocess.run(["tmux", "-L", self.sock, "load-buffer", "-"], input=text, text=True)
        self.tmux("paste-buffer", "-p", "-r", "-t", "t")
        time.sleep(0.2)

    def size(self, w, h):
        self.tmux("resize-window", "-t", "t", "-x", str(w), "-y", str(h))
        time.sleep(0.2)

    def screen(self):
        return self.tmux("capture-pane", "-p", "-t", "t").rstrip("\n")

    def history(self):
        return self.tmux("capture-pane", "-p", "-S", "-", "-t", "t").rstrip("\n")

    def until(self, pattern, seconds=15):
        end = time.time() + seconds
        while time.time() < end:
            s = self.screen()
            if re.search(pattern, s):
                return s
            time.sleep(0.05)
        return None

    def close(self):
        self.tmux("kill-server")
        shutil.rmtree(self.dir, ignore_errors=True)


def body(history):
    """The dried lines: everything above the input line."""
    lines = [l.rstrip() for l in history.split("\n")]
    for i in range(len(lines) - 1, -1, -1):
        if lines[i].startswith(("% Say something to", "% A number decides", "% What shall we do")):
            while i and lines[i - 1]:
                i -= 1  # what is happening right now
            return lines[: i - 1]
    return lines


def talking():
    t = T(90, 28, "open mock-flake")
    ok("a conversation opens with its answer", "0 of 120" in t.screen(), t.screen())
    t.type("do more")
    t.key("Enter")
    ok("work starts", t.until(r"since \d\d:\d\d"))
    t.type("and this too")
    ok("the hint says when it arrives", "gets this before its next step" in t.screen(), t.screen())
    t.key("Tab")
    ok("Tab waits for the end", "when it is done: and this too" in t.screen(), t.screen())
    t.type("/unsend")
    t.key("Enter")
    s = t.screen()
    ok("unsend gives the words back", "when it is done: and" not in s and "% and this too" in s, s)
    t.key("C-c")
    ok("Ctrl-C clears a line and stops nothing", "Cleared" in t.screen() and "stopped" not in t.screen(), t.screen())
    t.key("C-c")
    s = t.screen()
    ok("Ctrl-C on an empty line only offers to stop", "% /stop" in s and "Enter stops mock-flake" in s, s)
    t.key("C-c")
    ok("Ctrl-C again takes the offer back", "% /stop" not in t.screen(), t.screen())
    ok("it goes on to its end", t.until(r"● .*\n\n%"), t.screen())
    t.type("once more")
    t.key("Enter")
    t.until("closest to|found nothing|You are asking")
    t.key("C-c", "Enter")
    ok("a stop is prompt", t.until("Stopped: you stopped it", 1), t.screen())
    ok("a reply that broke off says so", "it broke off here. This text is not in the record." in t.history(), t.history()[-900:])
    t.close()


def leaving():
    t = T(90, 28, "")
    t.type("count the stars")
    t.key("Enter")
    t.until(r"since \d\d:\d\d")
    t.key("C-d")
    ok("Ctrl-D leaves and says what goes on", t.until("on without you") and "EXIT 0" in t.screen(), t.screen())
    time.sleep(1)
    code, out = t.cli("status")
    ok("work goes on with nothing running", "count-stars" in out and code == 3, out)
    procs = subprocess.run(["pgrep", "-f", t.dir], capture_output=True, text=True).stdout
    ok("no process stays behind", not procs.strip(), procs)
    code, out = t.cli("watch", "count-stars")
    ok("watch follows to the end as text", code == 0 and "stand-in without a model" in out, out)
    t.close()


def deciding():
    t = T(80, 40, "open release-notes")
    ok("the whole question is there", "Cannot be undone" in t.screen() and "2  No" in t.screen(), t.screen())
    t.type("yes")
    ok("words are announced as words", "It decides nothing" in t.screen(), t.screen())
    t.key("Enter")
    t.until("takes one of the numbers|one of the numbers")
    ok("yes grants nothing", "needs_you\": 3" in t.cli("status", "--json")[1].replace('":3', '": 3'), t.cli("status", "--json")[1])
    # Everything in one read, as a paste into a terminal without bracketed paste would be.
    t.tmux("send-keys", "-t", "t", "-H", "31", "0d")
    time.sleep(0.3)
    ok("a number and Enter in one burst decide nothing", "Look again" in t.screen() and "Allowed" not in t.screen(), t.screen())
    t.key("Enter", wait=0.4)
    ok("a second Enter does", t.until("Allowed: Reaches those two addresses"), t.screen())
    t.close()

    t = T(80, 40, "open photo-copy")
    t.type("1")
    t.cli("answer", "photo-copy", "3")
    time.sleep(0.4)
    ok("answered elsewhere: a 1 is only a 1 now", "Enter answers" not in t.screen(), t.screen())
    t.close()

    t = T(36, 16, "open heat-pumps/utility-rebate")
    t.type("2")
    ok("no answer before the end was on screen", "Read it to the end first" in " ".join(t.screen().split()), t.screen())
    t.key("BSpace", "NPage", "NPage", "NPage", "NPage")
    t.type("2")
    ok("after reading it counts", "Enter answers 2, No" in " ".join(t.screen().split()), t.screen())
    t.close()


def typing():
    t = T(60, 24, "desk")
    t.paste("first line\nsecond line\nthird")
    s = t.screen()
    ok("a paste with newlines sends nothing", "% first line\n  second line\n  third" in s, s)
    t.key("Up", "Up")
    t.type("X")
    ok("arrows move inside the text", "firstX line" in t.screen(), t.screen())
    t.key("C-u", "C-k", "C-c")
    t.type("e\u0301 한국 👨‍👩‍👧‍👦 नमस्ते x")
    t.key("BSpace", "BSpace")
    t.key("BSpace")
    ok("Backspace takes one whole character of any script", "नमस्ते" not in t.screen() and "नम" in t.screen(), t.screen())
    t.key("C-c")
    t.type("\x1b[31mred\x1b[2J")
    ok("escape codes in typed text are harmless", "3 need you" in t.screen(), t.screen())
    t.close()


def sizes():
    t = T(100, 30, "open mock-flake")
    before = body(t.history())
    for w, h in [(50, 30), (100, 30), (40, 12), (100, 30), (63, 20), (100, 30)]:
        t.size(w, h)
    h = t.history()
    ok("resizing leaves one input line and one hint", h.count("% Say something to") == 1 and h.count("← desk") == 1, h[-1500:])
    ok("resizing leaves the text as it was", [l for l in body(h) if l] == [l for l in before if l], "\n".join(body(h)))
    t.type("this draft is long enough to need two or three rows once the window is as narrow as a phone")
    for w in (38, 100, 52, 100):
        t.size(w, 24)
    ok("a draft survives resizing once", t.history().count("this draft is long") == 1, t.history()[-1200:])
    t.close()
    for w, h in [(20, 8), (36, 12), (80, 24), (200, 60)]:
        t = T(w, h, "desk")
        s = t.screen()
        ok(f"{w}x{h}: says whether you are needed, and has an input line", ("need you" in s or w == 20) and re.search(r"(?m)^%", s), s)
        for page in ("/workers heat", "/report", "/help", "/cost heat", "/find source", "/all exec-limit", "/turns exec-limit"):
            t.type(page, wait=0.05)
            t.key("Enter", wait=0.1)
            lines = t.screen().split("\n")
            if not re.search(r"(?m)^%", t.screen()) or max(map(len, lines)) > w:
                ok(f"{w}x{h} {page}", False, t.screen())
            t.key("Escape", wait=0.1)
        t.close()


def looks():
    t = T(80, 24, "desk", env="NO_COLOR=1")
    ansi = t.tmux("capture-pane", "-p", "-e", "-t", "t")
    ok("NO_COLOR: no colour", not re.search(r"\x1b\[[0-9;]*(3[0-7]|38)[;m]", ansi), ansi[:500])
    t.close()
    t = T(90, 60, "all exec-limit", env="SKEIN_ASCII=1")
    # The multiplication sign is the agent's own text.
    ok("ASCII: only ASCII", t.screen().replace("\u00d7", "").isascii(), t.screen())
    t.close()


def terminal():
    t = T(90, 24, shell=True)
    sane = lambda: "icanon" in t.screen().split("SANE")[-1]
    for name, stop in [
        ("Ctrl-D", lambda: t.key("C-d")),
        ("SIGTERM", lambda: subprocess.run(["pkill", "-TERM", "-t", tty, "skein-proto"])),
        ("SIGHUP", lambda: subprocess.run(["pkill", "-HUP", "-t", tty, "skein-proto"])),
    ]:
        tty = t.tmux("display", "-p", "-t", "t", "#{pane_tty}").strip().removeprefix("/dev/")
        t.type(BIN)
        t.key("Enter", wait=0.5)
        stop()
        time.sleep(0.4)
        t.type("clear; echo SANE; stty -a | tr ' ' '\\n' | grep -x icanon")
        t.key("Enter", wait=0.3)
        ok(f"{name} gives the terminal back", re.search(r"(?m)^icanon", t.screen()), t.screen())
    t.type(BIN + " open nas-scrub")
    t.key("Enter", wait=0.5)
    t.key("C-z", wait=0.4)
    ok("Ctrl-Z stops it", "Stopped" in t.screen(), t.screen())
    t.type("fg")
    t.key("Enter", wait=0.5)
    ok("and fg brings the input line back", re.search(r"(?m)^%", t.screen()), t.screen())
    t.close()


def swarm():
    for n in (32, 200, 400):
        t = T(80, 24, "", workers=n)
        t.type("/workers heat")
        t.key("Enter", wait=0.4)
        s = t.screen()
        ok(f"{n} workers, 24 rows: the one that needs you is on the first screen", "utility-rebate  needs you" in s and "contract-traps  failed" in s, s)
        a = time.time()
        t.type("quick")
        t.until("% quick", 5)
        t.close()


def reading():
    root = os.path.join(HERE, "../..")
    cited = re.findall(r"((?:src|tests)/\w+\.rs):(\d+)", open(os.path.join(HERE, "afternoon.txt")).read())
    bad = [f"{f}:{n}" for f, n in cited if int(n) > len(open(os.path.join(root, f)).readlines())]
    ok(f"the long conversation cites {len(set(cited))} places, all there", not bad, bad)
    t = T(100, 34, "")
    ok("it opens with a greeting and an empty line, not a full screen", "Good" in t.screen() or "Up late" in t.screen() and "% What shall we do?" in t.screen(), t.screen())
    t.key("Right")
    ok("→ goes on with the last conversation", "not sure about?" in t.screen(), t.screen())
    t.key("Right")
    ok("→ again: what the answer rests on", "src/exec.rs:258" in t.screen(), t.screen())
    for _ in range(40):
        if re.search(r"(?m)^› . src/exec.rs:258", t.screen()):
            break
        t.key("Down", wait=0.02)
    t.key("Enter")
    ok("Enter: the source, at that line", re.search(r"(?m)^› 258 .*ulimit", t.screen()), t.screen())
    t.key("Tab", "Down", "Down")
    ok("marking lines", "Ask about exec.rs:258-260" in t.screen(), t.screen())
    t.type("what is this")
    ok("typing is about those lines", "Enter asks this about src/exec.rs:258-260" in t.screen(), t.screen())
    t.key("Enter")
    t.until("stand-in without a model. A real")
    t.until(r"● .*\n\n%")
    h = t.history()
    ok("the answer comes once, in the conversation", h.count("You are asking about") == 1 and "broke off" not in h, h[-2500:])
    t.key("C-t")
    ok("Ctrl-T lists the turns in his words", "src/exec.rs:258-260 what is this" in t.screen() and "later" in t.screen(), t.screen())
    t.key("Left")
    t.type("where is the journal locked")
    t.key("Enter")
    t.until(r"since \d\d:\d\d", 5)
    t.type("quickly please")
    t.key("Enter")
    ok("Enter again offers not to wait", "Enter again: stop this step and read it now" in t.screen(), t.screen())
    t.key("Enter")
    ok("and the step ends at once", t.until("quickly please\n(.*\n)*.*(read that too|You said|stand-in|closest|found nothing)", 8), t.screen())
    t.type("/model astra")
    ok("another model: who gets what is said first", "sent this whole conversation" in t.screen(), t.screen())
    t.key("Enter")
    ok("and then it says so", t.until("from here on gpt-6.3-astra"), t.screen())
    t.type("see @src/spa")
    t.key("Tab")
    ok("@ and Tab complete a file", "% see @src/spawn.rs" in t.screen(), t.screen())
    t.close()


def real(files):
    for f in files:
        text = open(f).read()
        name = os.path.basename(f)
        for w in (100, 44):
            env = {**os.environ, "COLUMNS": str(w), "LANG": "en_US.UTF-8"}
            want = subprocess.run([BIN, "read", f], env=env, capture_output=True, text=True).stdout.rstrip("\n").split("\n")
            want = [l.rstrip() for l in want]
            t = T(w, 30, f"real --play 12 {f}")
            dried, changed = [], None
            end = time.time() + 40
            while time.time() < end:
                h = body(t.history())
                live = re.search(r"since \d\d:\d\d", t.screen())
                # Only lines that have left the screen can no longer be told from live ones.
                gone = h[: max(0, len(h) - 30)]
                if gone[: len(dried)] != dried:
                    changed = (dried, gone)
                dried = gone
                if not live and len(h) > 5:
                    break
                time.sleep(0.05)
            time.sleep(0.4)
            got = body(t.history())
            # What the shell and the desk left above is not ours; the head has the clock in it.
            strip = lambda ls: [l for l in ls if l and not l.startswith("── ")]
            got, want = strip(got), strip(want)
            more = [l for l in got if "before this" in l]
            if more:
                got = got[got.index(more[-1]) + 1 :]
                want = want[len(want) - len(got) :]
            durations = lambda ls: [re.sub(r"( · )?\d+( h| min)?[ .\d]* (s|ms|min)\b", "", l).replace("─", "").rstrip() for l in ls]
            g, k = durations(got), durations(want)
            first = next((i for i, (a, b) in enumerate(zip(g, k)) if a != b), min(len(g), len(k)))
            ok(f"real {name} at {w}: {len(g)} lines played live end as they read", g == k, f"line {first}\n" + "\n".join(g[max(0, first - 2) : first + 4]) + "\n--- wanted\n" + "\n".join(k[max(0, first - 2) : first + 4]))
            ok(f"real {name} at {w}: ink dries", changed is None, changed)
            t.close()


if __name__ == "__main__":
    for part in (reading, talking, leaving, deciding, typing, sizes, looks, terminal, swarm):
        part()
    real(sys.argv[1:])
    print(f"\n{len(failed)} failed" if failed else "\nall passed")
    sys.exit(bool(failed))
