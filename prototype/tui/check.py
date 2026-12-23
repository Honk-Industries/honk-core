#!/usr/bin/env python3
"""Drives the prototype in a real terminal emulator (a private tmux server) and checks what is on it.

usage: check.py [EXPORT.json ...]     exports of real threads, from `skein export --thread DIR`
"""
import json, os, random, re, shutil, subprocess, sys, tempfile, time, unicodedata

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

    def __init__(self, w=90, h=28, args="", env="", workers=None, shell=False, home=False):
        self.dir = tempfile.mkdtemp(prefix="skein-check-")
        self.env = {**os.environ, "SKEIN_PROTO_DIR": self.dir + "/w", "LANG": "en_US.UTF-8", "SKEIN_BELL": "0"}
        # Never the owner's own home: what he has sent away is not ours to call back.
        for k in ("HOME", "TMPDIR"):
            self.env[k] = f"{self.dir}/{k}"
            os.mkdir(self.env[k])
        if home:
            # The folder it uses by itself.
            del self.env["SKEIN_PROTO_DIR"]
        if workers:
            self.cli("reset", "--workers", str(workers))
        self.start(w, h, args, env, shell)

    def start(self, w, h, args="", env="", shell=False):
        self.sock = f"skein-check-{random.randrange(10**9)}"
        cmd = "exec bash --norc -i" if shell else f"{env} {BIN} {args}; echo EXIT $?; exec cat"
        subprocess.run(["tmux", "-L", self.sock, "-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", str(w), "-y", str(h), cmd], env=self.env, check=True)
        self.tmux("set", "-g", "history-limit", "50000")
        time.sleep(0.4)

    def tmux(self, *a):
        return subprocess.run(["tmux", "-L", self.sock, *a], capture_output=True, text=True).stdout

    def cli(self, *a):
        r = subprocess.run([BIN, *a], env=self.env, capture_output=True, text=True, stdin=subprocess.DEVNULL)
        return r.returncode, r.stdout + r.stderr

    def code(self, name):
        found = re.search(r"NUMBER (\w+)", self.cli("answer", name)[1])
        return found[1] if found else ""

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

    def again(self, w=92, h=20, args="", env=""):
        """Leave, and start it once more in the same folders."""
        self.key("C-d", wait=0.3)
        self.tmux("kill-server")
        self.start(w, h, args, env)
        self.until("What shall we do")
        time.sleep(1)

    def close(self):
        self.tmux("kill-server")
        shutil.rmtree(self.dir, ignore_errors=True)


def body(history):
    """The dried lines: everything above the input line."""
    lines = [l.rstrip() for l in history.split("\n")]
    for i in range(len(lines) - 1, -1, -1):
        if lines[i].startswith(("% Say something to", "% Choose a number", "% What shall we do")):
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
    t.until("one of the numbers")
    ok("yes grants nothing", "needs_you\": 3" in t.cli("status", "--json")[1].replace('":3', '": 3'), t.cli("status", "--json")[1])
    # Everything in one read, as a paste into a terminal without bracketed paste would be.
    t.tmux("send-keys", "-t", "t", "-H", "31", "0d")
    time.sleep(0.3)
    ok("a number and Enter in one burst decide nothing", "Not decided yet" in t.screen() and "Allowed" not in t.screen(), t.screen())
    t.key("Enter", wait=0.4)
    ok("a second Enter does", t.until("Allowed: Reaches those two addresses"), t.screen())
    t.close()

    t = T(80, 40, "open photo-copy")
    t.type("1")
    t.cli("answer", "photo-copy", "3", t.code("photo-copy"))
    time.sleep(0.4)
    ok("answered elsewhere: a 1 is only a 1 now", "Enter answers" not in t.screen(), t.screen())
    t.close()

    t = T(80, 20, "open release-notes")
    t.type("1")
    ok("a question that is not all in sight cannot be decided", "brings the whole question back" in " ".join(t.screen().split()), t.screen())
    t.key("Enter", wait=0.3)
    ok("Enter brings it back and keeps the number", "May I publish" in t.screen() and re.search(r"(?m)^% 1$", t.screen()) and "to the end first" in " ".join(t.screen().split()), t.screen())
    t.key("NPage", "NPage")
    ok("once read, it can", "Enter answers 1" in " ".join(t.screen().split()), t.screen())
    t.close()

    # The hint offers a decision exactly when the question is all there, whatever the height.
    offered, wrong = 0, []
    for h in range(18, 36):
        t = T(80, h, "open release-notes")
        for keys in ("", "honk"):
            if keys:
                t.type("/honk")
                t.key("Enter", wait=0.3)
            t.type("1")
            screen = t.screen()
            if "Enter answers 1" in " ".join(screen.split()):
                offered += 1
                if "May I publish" not in screen or "2  No" not in screen or "when you stop it" not in screen:
                    wrong.append((h, keys, screen))
            t.key("BSpace")
        t.close()
    ok(f"heights 18 to 35: never a decision without the whole question ({offered} offered)", offered > 5 and not wrong, wrong[:1])

    t = T(36, 16, "open heat-pumps/utility-rebate")
    t.type("2")
    ok("no answer before the end was on screen", "Read it to the end first" in " ".join(t.screen().split()), t.screen())
    t.key("BSpace", "NPage", "NPage", "NPage", "NPage")
    t.type("2")
    ok("after reading it counts", "Enter answers 2, No" in " ".join(t.screen().split()), t.screen())
    t.close()


def finding():
    t = T(100, 30, "desk")
    t.type("/find zebracrossing")
    before = t.screen()
    t.cli("tell", "exec-limit", "zebracrossing please")
    t.key("Enter", wait=0.5)
    ok("Enter never opens a result that was not on the screen", "Nothing by those words" in before and "/find zebracrossing" in t.screen(), t.screen())
    t.key("Down", wait=0.3)
    ok("once shown, it is named", "Enter opens exec-limit" in t.screen(), t.screen())
    t.key("Enter", wait=0.5)
    ok("and opens", "/find" not in t.screen() and "zebracrossing" in t.screen(), t.screen())
    t.close()


def refusing():
    t = T(90, 40, "open release-notes")
    t.type("/cost")
    t.key("Enter")
    t.type("1")
    ok("no decision on a page that does not show the question", "Open it first" in t.screen(), t.screen())
    t.key("Enter", "Enter")
    ok("and Enter there decides nothing", "needs you" in t.cli("status")[1] and "release-notes  needs you" in t.cli("status")[1], t.cli("status")[1])
    code, out = t.cli("answer", "release-notes", "1")
    ok("the shell does not decide unseen", code == 2 and "read the question first" in out, out)
    code, out = t.cli("answer", "release-notes", "1", "00000")
    ok("nor with a wrong code", code == 2, out)
    seal = t.code("release-notes")
    for f in os.listdir(t.dir + "/w"):
        if f.startswith("shown-"):
            path = os.path.join(t.dir, "w", f)
            text = open(path).read()
            open(path, "w").write(text.replace("publish", "delete"))
            ok("the right code for another text decides nothing", t.cli("answer", "release-notes", "1", seal)[0] == 2, "")
            open(path, "w").write(text)
    code, out = t.cli("answer", "release-notes", "2", seal)
    ok("with the code of the text that was shown it does", code == 0 and "Decided: No" in out, out)
    code, out = t.cli("answer", "release-notes", "1", seal)
    ok("and only once", code == 2, out)
    # The next write fails: the terminal must come back all the same.
    log = t.dir + "/w/did.jsonl"
    os.chmod(log, 0o400)
    t.key("Escape")
    t.type("hello")
    t.key("Enter", wait=0.5)
    ok("an error ends it with the terminal in order", "EXIT 2" in t.screen(), t.screen())
    os.chmod(log, 0o600)
    with open(log, "a") as f:
        f.write('{"do":"stop","who":"heat-pumps"}\n')
    code, out = t.cli("status")
    ok("a damaged record is named, not skipped", code == 2 and re.search(r"line \d+: this record is damaged", out), out)
    t.close()


def hostile():
    evil = "\x1b]2;owned\x07\n? forged\x1b]52;c;aGk=\x07\u202e\u061c"
    say = lambda model, text: [
        {"kind": "intent", "id": text, "effect": {"effect": "model", "base_url": "http://x", "params": {"model": model}}},
        {"kind": "receipt", "id": text, "duration_ms": 5, "outcome": {"outcome": "model", "text": text, "billing": {"status": "unknown", "reason": "x"}}}]
    tool = [{"kind": "intent", "id": "t", "effect": {"effect": "tool", "function": {"name": evil, "arguments": "{}"}}},
            {"kind": "receipt", "id": "t", "duration_ms": 5, "outcome": {"outcome": "tool", "ran": True, "error": evil, "content": json.dumps({"stdout": evil})}}]
    doc = {"skein_export": 1, "format": 2, "tail": "clean", "records": [{"kind": "open", "unix_ms": 1}, {"kind": "say", "text": evil}] + say("model-a", evil) + tool + say("model-b", "b")}
    t = T(90, 30, shell=True)
    f = t.dir + "/evil.json"
    json.dump(doc, open(f, "w"))
    code, out = t.cli("read", f)
    ok("a hostile thread cannot steer the terminal", code == 0 and not re.search(r"[\x00-\x09\x0b-\x1f\x7f\u202a-\u202e\u061c]", out), repr(out)[:600])
    ok("nor speak in Skein's place", not re.search(r"(?m)^\? forged", out), out)
    ok("a change of model in a thread is shown", "model-b" in out and "model-a" in out, out)
    # A wide end of a command on a narrow screen: the terminal itself never has to break a line.
    wide = [{**tool[0], "id": "w"}, {**tool[1], "id": "w", "outcome": {"outcome": "tool", "ran": True, "error": "? forged " * 7, "content": "{}"}}]
    json.dump({**doc, "records": doc["records"] + wide}, open(f, "w"))
    n = T(16, 24, f"real {f}")
    n.key("Enter", wait=0.5)
    joined = n.tmux("capture-pane", "-p", "-J", "-S", "-", "-t", "t").split("\n")
    joined = [l.rstrip() for l in joined]
    ok("16 columns: no line is broken by the terminal, none starts with a forged mark", "forged" in "".join(joined) and max(map(len, joined)) <= 16 and not any(l.startswith("? f") for l in joined), "\n".join(joined))
    n.close()
    odd = " ".join(["e\u0301" * 30, "\u4e2d" * 20, "\U0001f986" * 20, "\u2713\u0301" * 30, "a\u202e" * 30])
    json.dump({**doc, "records": doc["records"] + say("m", odd)}, open(f, "w"))
    cols = lambda l: sum(0 if unicodedata.combining(c) else 2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in l)
    for ascii in ("", "1"):
        out = subprocess.run([BIN, "read", f], env={**t.env, "COLUMNS": "24", "SKEIN_ASCII": ascii}, capture_output=True, text=True).stdout
        ok(f"wide, joined and replaced characters stay within 24 columns{' in ASCII' if ascii else ''}", len(out) > 200 and max(map(cols, out.split("\n"))) <= 24, out)
    for what, extra in [("a second receipt", say("m", "b")[1:]), ("a receipt for nothing", [{**say("m", "z")[1]}]), ("a second request", say("m", "b")[:1])]:
        json.dump({**doc, "records": doc["records"] + extra}, open(f, "w"))
        code, out = t.cli("read", f)
        ok(f"{what} in an export is refused, not counted", code == 2 and "$" not in out, out)
    json.dump({**doc, "records": []}, open(f, "w"))
    code, out = t.cli("read", f)
    ok("an empty thread is an error, not a crash", code == 2 and "no records" in out, out)
    folder = tempfile.mkdtemp(prefix="skein-check-")
    os.mkdir(folder + "/.git")
    open(folder + "/big.rs", "w").write("x" * 2_000_001 + " unfindable\n")
    open(folder + "/small.rs", "w").write("fn main() {}\n")
    out = subprocess.run([BIN, "ask", "unfindable"], env=t.env, cwd=folder, capture_output=True, text=True).stdout
    ok("a file too large to search is mentioned", "through 1 file" in " ".join(out.split()) and "could not look into 1 file" in " ".join(out.split()), out)
    shutil.rmtree(folder)
    code, out = t.cli("ask", "src/exec.rs:999999 what")
    ok("a line that does not exist is said not to", "there is no line 999999" in out, out)
    t.close()
    for w, h in [(5, 3), (15, 5), (17, 6), (24, 7)]:
        t = T(w, h, "")
        t.type("hi")
        t.key("Enter", "Left", "Right", "Enter", "Escape")
        alive = "EXIT" not in t.screen() and "panick" not in t.history()
        ok(f"{w}x{h} survives", alive, t.history())
        t.close()


def goose():
    pixels = lambda t: bool(re.search("[▀▄█]", t.screen()))
    t = T(92, 20, "")
    ok("she waddles in", pixels(t), t.screen())
    t.close()
    t = T(92, 34, "open release-notes")
    ok("she never stands beside a question", not pixels(t), t.screen())
    t.key("Left")
    t.type("find the lock")
    t.key("Enter", wait=0.4)
    ok("she is there while something works", pixels(t), t.screen())
    t.type("/goose")
    t.key("Enter", wait=0.3)
    ok("and goes when she is sent away", not pixels(t), t.screen())
    t.close()
    t = T(100, 26, "")
    t.type("/dogs")
    t.key("Enter", wait=1.0)
    rows = lambda: sum(bool(re.search("[▀▄█]", l)) for l in t.screen().split("\n"))
    ok("Frank comes in", rows() == 5, t.screen())
    time.sleep(20)
    a = t.screen()
    time.sleep(1.5)
    ok("they settle, and nothing moves any more", rows() >= 3 and t.screen() == a, t.screen())
    t.key("x", wait=0.3)
    ok("somebody is back: they look up", rows() == 5 and t.screen() != a, t.screen())
    time.sleep(4)
    a = t.screen()
    time.sleep(1)
    ok("and then sit still", t.screen() == a, t.screen())
    t.key("C-u")
    t.close()
    t = T(92, 20, "", env="SKEIN_GOOSE=0")
    ok("or never comes at all", not pixels(t), t.screen())
    t.close()
    t = T(92, 20, "", env="SKEIN_ASCII=1")
    ok("in ASCII she is ASCII", t.screen().isascii() and "##" in t.screen(), t.screen())
    t.close()


def dismissing():
    here = lambda t: bool(re.search("[▀▄█]", t.screen()))
    there = lambda t: "What shall we do" in t.screen()

    def say_goose(t):
        t.type("/goose")
        hint = t.screen()
        t.key("Enter", wait=0.4)
        return hint

    t = T(92, 20, home=True)
    ok("nobody sent her away: she is there", there(t) and here(t), t.screen())
    ok("the hint makes the promise", "away until you call her" in say_goose(t), t.screen())
    ok("sent away, she goes", there(t) and not here(t), t.screen())
    t.again()
    ok("and is still away at the next start", there(t) and not here(t), t.screen())
    t.cli("reset")
    t.again()
    ok("a fresh morning does not bring her back", there(t) and not here(t), t.screen())
    shutil.rmtree(t.env["TMPDIR"])
    os.mkdir(t.env["TMPDIR"])
    t.again()
    ok("nor does the system emptying its temporary folder", there(t) and not here(t), t.screen())
    ok("the hint offers to call her", "calls Gossamer back" in say_goose(t), t.screen())
    ok("called, she comes", here(t), t.screen())
    t.again()
    ok("and is still there at the next start", there(t) and here(t), t.screen())
    t.again(env="SKEIN_GOOSE=0")
    ok("away for one start only, if the shell says so", there(t) and not here(t), t.screen())
    t.again()
    ok("which is not remembered", there(t) and here(t), t.screen())
    t.close()

    t = T(92, 20)
    say_goose(t)
    shutil.rmtree(t.env["SKEIN_PROTO_DIR"])
    t.again()
    ok("nor does emptying a folder given for the pretend morning", there(t) and not here(t), t.screen())
    state = t.env["HOME"] + "/.local/state/skein-proto"
    os.chmod(state, 0)
    t.again()
    ok("if the mark cannot be read, she stays away", there(t) and not here(t), t.screen())
    os.chmod(state, 0o700)
    t.close()

    t = T(92, 20, home=True)
    os.chmod(t.env["HOME"], 0o500)
    say_goose(t)
    ok("if it cannot be kept, she goes and it says so", not here(t) and "only until you leave" in " ".join(t.screen().split()), t.screen())
    os.chmod(t.env["HOME"], 0o700)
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
        for page in ("/workers heat", "/report", "/help", "/cost heat", "/all exec-limit", "/turns exec-limit"):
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
    ok("→ again: the same text, alive, with its neighbour", "I never ran the change" in t.screen() and "before  commit message" in t.screen(), t.screen())
    t.key("C-f")
    t.type("131072 unit")
    ok("Ctrl-F finds while typing, the conversation stays in sight", "Enter opens exec-limit" in t.screen() and "I never ran the change" in t.screen(), t.screen())
    t.key("Enter")
    ok("Enter: that turn", "has no unit. I measured it" in t.screen(), t.screen())
    for _ in range(12):
        if "Enter opens src/exec.rs at 258" in t.screen():
            break
        t.key("Down", wait=0.03)
    t.key("Enter")
    ok("a reference in the text opens the source at its line", re.search(r"(?m)^› 258 .*ulimit", t.screen()), t.screen())
    t.key("Right")
    ok("→ from the line: where it came up", re.search(r"src/exec.rs:258 came up \d times", t.screen()) and "Two places enforce" in t.screen(), t.screen())
    t.key("Left")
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
    t.type("/model")
    ok("/model lists what the role allows", all(m in t.screen() for m in ("deepseek-v4.1-flash", "gpt-6-luna", "gpt-6.3-astra")), t.screen())
    t.tmux("send-keys", "-t", "t", "-H", "20", "6c", "75", "0d")
    time.sleep(0.3)
    ok("a model in one burst with Enter changes nothing", "from here on gpt-6-luna" not in t.history() and "Not decided yet" in t.screen(), t.screen())
    t.key("C-c")
    t.type("/model astra")
    ok("another model: who gets what is said first", "sent this whole conversation" in " ".join(t.screen().split()), t.screen())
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
            # The end has come when nothing changes for a second, on a busy machine too.
            got, still = [], time.time()
            while time.time() - still < 1 and time.time() < end + 20:
                now = body(t.history())
                if now != got:
                    got, still = now, time.time()
                time.sleep(0.05)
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
    for part in (reading, talking, leaving, deciding, finding, refusing, hostile, goose, dismissing, typing, sizes, looks, terminal, swarm):
        part()
    real(sys.argv[1:])
    print(f"\n{len(failed)} failed" if failed else "\nall passed")
    sys.exit(bool(failed))
