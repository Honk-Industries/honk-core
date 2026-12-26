#!/usr/bin/env python3
"""Drives the application's interface in a real terminal (a private tmux server) with a pretend world
behind it, and checks what is on the screen. What Skein itself delivers is checked in `real.py`.

usage: check.py [FILE ...]     real threads, from `skein open NAME --json`
"""
from concurrent.futures import ThreadPoolExecutor
import atexit, json, os, random, re, shutil, subprocess, sys, tempfile, time, unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.realpath(os.path.join(HERE, "../.."))
BIN = os.path.join(ROOT, "target/pretend/release/skein-pretend")
AS_WRITTEN = "d9f36e4"  # the repository the long conversation is about


def room():
    """One folder for all that this run and what it starts leave behind, and one for the sockets of
    tmux, whose names may not be long. Both go when it ends, unless it is killed."""
    ours, sockets = tempfile.mkdtemp(prefix="skein-check-"), tempfile.mkdtemp(prefix="sk-", dir="/tmp")
    os.environ["TMPDIR"] = tempfile.tempdir = ours
    os.environ["TMUX_TMPDIR"] = sockets

    def clear():
        for d, _, names in os.walk(sockets):
            for n in names:
                subprocess.run(["tmux", "-S", os.path.join(d, n), "kill-server"], capture_output=True)
        for d in (ours, sockets):
            shutil.rmtree(d, ignore_errors=True)

    atexit.register(clear)


room()
FILES = os.path.realpath(tempfile.mkdtemp(prefix="files-"))
failed = []


def files():
    """The files the pretend world talks about, as they were when it was written."""
    tar = subprocess.run(["git", "-C", ROOT, "archive", AS_WRITTEN], capture_output=True, check=True).stdout
    subprocess.run(["tar", "-x", "-C", FILES], input=tar, check=True)
    os.mkdir(FILES + "/.git")


def ok(name, cond, detail=""):
    print(("ok    " if cond else "FAIL  ") + name)
    if not cond:
        failed.append(name)
        if detail:
            print("      " + str(detail).replace("\n", "\n      ")[:3000])


def told(records):
    """Records in short, as the event lines `skein open NAME --json` prints. What is an event already stays."""
    out, model = [], None
    for r in records:
        e = r.get("effect", {})
        o = r.get("outcome", {})
        if "event" in r:
            out.append(r)
        elif r["kind"] == "open":
            out.append({"event": "began", "role": None})
        elif r["kind"] == "say":
            out.append({"event": "said", "text": r["text"]})
        elif e.get("effect") == "model":
            now = (e["params"]["model"], e["base_url"])
            if now != model:
                out.append({"event": "model", "model": now[0], "base_url": now[1]})
            model = now
            out.append({"event": "request", "id": r["id"], "payer": "not_recorded"})
        elif e.get("effect") == "tool":
            args = json.loads(e["function"]["arguments"])
            out.append({"event": "tool", "id": r["id"], "name": e["function"]["name"], "argument": args.get("command") or args.get("path")})
        elif o["outcome"] == "model":
            bill = o["billing"]
            cost = {"kind": bill["status"], **({"picos": bill["cost_picos"]} if "cost_picos" in bill else {})}
            out += [{"event": "reply", "id": r["id"], "ms": r["duration_ms"], "text": o["text"], "cost": cost}, {"event": "finished"}]
        else:
            c = json.loads(o["content"])
            text = next((c[k] for k in ("output", "content", "stdout") if k in c), "")
            cut = max(c.get("file_size", 0) - c.get("bytes_read", 0), 1) if c.get("truncated") else 0
            end = o["error"] or (f"exit {c['exit_code']}" if "exit_code" in c else "ok")
            out.append({"event": "tool_end", "id": r["id"], "ms": r["duration_ms"], "ok": not o["error"] and not c.get("exit_code"), "end": end, "output": text, "omitted_bytes": cut})
    return "".join(json.dumps({"v": 1, "thread": "0" * 32, **e}) + "\n" for e in out)


def keep(file, records):
    with open(file, "w") as f:
        f.write(told(records))


class T:
    """One prototype in one terminal, with its own pretend morning."""

    def __init__(self, w=90, h=28, args="", env="", shell=False, home=False):
        self.dir = tempfile.mkdtemp(prefix="skein-check-")
        self.env = {**os.environ, "SKEIN_PRETEND_DIR": self.dir + "/w", "SKEIN_PRETEND_FILES": FILES, "LANG": "en_US.UTF-8", "SKEIN_BELL": "0"}
        # Never the owner's own home: what he has sent away is not ours to call back.
        for k in ("HOME", "TMPDIR"):
            self.env[k] = f"{self.dir}/{k}"
            os.mkdir(self.env[k])
        if home:
            # The folder it uses by itself.
            del self.env["SKEIN_PRETEND_DIR"]
        self.start(w, h, args, env, shell)

    def start(self, w, h, args="", env="", shell=False):
        self.sock = f"skein-check-{random.randrange(10**9)}"
        cmd = "exec bash --norc -i" if shell else f"{env} {BIN} {args}; echo EXIT $?; exec cat"
        subprocess.run(["tmux", "-L", self.sock, "-f", "/dev/null", "new-session", "-d", "-s", "t", "-x", str(w), "-y", str(h), cmd], env=self.env, cwd=FILES, check=True)
        self.tmux("set", "-g", "history-limit", "50000")
        time.sleep(0.4)

    def tmux(self, *a):
        return subprocess.run(["tmux", "-L", self.sock, *a], capture_output=True, text=True).stdout

    def cli(self, *a):
        r = subprocess.run([BIN, *a], env=self.env, cwd=FILES, capture_output=True, text=True, stdin=subprocess.DEVNULL)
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
        self.tmux("send-keys", "-t", "t", "-l", "--", text)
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
    ok("Tab waits for the end", re.search(r"(?m)^% and this too +when it is done · /unsend", t.screen()), t.screen())
    t.type("/unsend")
    t.key("Enter")
    s = t.screen()
    ok("unsend gives the words back", "· /unsend" not in s and "% and this too" in s, s)
    t.key("C-c")
    ok("Ctrl-C clears a line and stops nothing", "Cleared" in t.screen() and "stopped" not in t.screen(), t.screen())
    t.key("C-c")
    s = t.screen()
    ok("Ctrl-C on an empty line only offers to stop", "% /stop" in s and "Ctrl-C again, stops mock-flake" in s, s)
    t.key("C-c")
    ok("Ctrl-C again takes the offer back", "% /stop" not in t.screen(), t.screen())
    ok("it goes on to its end", t.until(r"● .*\n\n%"), t.screen())
    t.type("once more")
    t.key("Enter")
    t.until("closest to|found nothing|You are asking")
    t.key("C-c", "Enter")
    ok("a stop is prompt", t.until("You stopped it", 1), t.screen())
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
    t.key("Enter", wait=0.3)
    ok("no answer before the end was on screen", "Read it to the end first" in " ".join(t.screen().split()), t.screen())
    t.key("BSpace", "NPage", "NPage", "NPage", "NPage")
    t.type("2")
    ok("after reading it counts", "Enter answers 2, No" in " ".join(t.screen().split()), t.screen())
    t.close()


def finding():
    t = T(100, 30, "desk")
    t.type("/search zebracrossing")
    before = t.screen()
    t.cli("tell", "exec-limit", "zebracrossing please")
    t.key("Enter", wait=0.5)
    ok("Enter never opens a result that was not on the screen", "Nothing like that" in before and "/search zebracrossing" in t.screen(), t.screen())
    t.key("Down", wait=0.3)
    ok("once shown, it is named", "Enter opens exec-limit" in t.screen(), t.screen())
    t.key("Enter", wait=0.5)
    ok("and opens", "/search" not in t.screen() and "zebracrossing" in t.screen(), t.screen())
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
    ok("an error is said, and what he typed stays", "Permission denied" in t.screen() and "hello" in t.screen() and "EXIT" not in t.screen(), t.screen())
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
    doc = [{"kind": "open"}, {"kind": "say", "text": evil}] + say("model-a", evil) + tool + say("model-b", "b")
    t = T(90, 30, shell=True)
    f = t.dir + "/evil.json"
    keep(f, doc)
    code, out = t.cli("read", f)
    ok("a hostile thread cannot steer the terminal", code == 0 and not re.search(r"[\x00-\x09\x0b-\x1f\x7f\u202a-\u202e\u061c]", out), repr(out)[:600])
    ok("nor speak in Skein's place", not re.search(r"(?m)^\? forged", out), out)
    ok("a change of model in a thread is shown", "model-b" in out and "model-a" in out, out)
    # A wide end of a command on a narrow screen: the terminal itself never has to break a line.
    wide = [{**tool[0], "id": "w"}, {**tool[1], "id": "w", "outcome": {"outcome": "tool", "ran": True, "error": "? forged " * 7, "content": "{}"}}]
    keep(f, doc + wide)
    n = T(16, 24, f"real {f}")
    n.key("Enter", wait=0.5)
    joined = n.tmux("capture-pane", "-p", "-J", "-S", "-", "-t", "t").split("\n")
    joined = [l.rstrip() for l in joined]
    ok("16 columns: no line is broken by the terminal, none starts with a forged mark", "forged" in "".join(joined) and max(map(len, joined)) <= 16 and not any(l.startswith("? f") for l in joined), "\n".join(joined))
    n.close()
    # As a model writes it, and as it is read: with colour, without it, and in ASCII.
    keep(f, doc + say("m", "Set `a_name`, see [the notes](docs/notes.md) and [not a link](so).\n\n> Quoted.\n\n```sh\n# why\n    ls " + "long/" * 12 + "end\n```"))
    for env, tick, bar in ("", "", "│"), ("NO_COLOR=1", "`", "│"), ("SKEIN_ASCII=1", "", "|"):
        n = T(60, 34, f"real {f}", env=env)
        n.key("Enter", wait=0.5)
        screen, ansi = n.screen(), n.tmux("capture-pane", "-p", "-e", "-t", "t")
        ok(f"Markdown reads well: {env or 'in colour'}", f"Set {tick}a_name{tick}, see the notes (docs/notes.md) and [not" in screen and f"  {bar} Quoted." in screen
           and "```" not in screen and re.search(r"\x1b\[[0-9;]*2m *# why", ansi) and ("38;5;66m" in ansi) == (not tick), ansi)
        ok("a long name goes on after a mark, under its own beginning", re.search(r"(?m)^( +)ls (long/)+$\n^\1  (long/)+end$", screen), screen)
        n.close()
    odd = " ".join(["e\u0301" * 30, "\u4e2d" * 20, "\U0001f986" * 20, "\u2713\u0301" * 30, "a\u202e" * 30])
    keep(f, doc + say("m", odd))
    cols = lambda l: sum(0 if unicodedata.combining(c) else 2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in l)
    for ascii in ("", "1"):
        out = subprocess.run([BIN, "read", f], env={**t.env, "COLUMNS": "24", "SKEIN_ASCII": ascii}, capture_output=True, text=True).stdout
        ok(f"wide, joined and replaced characters stay within 24 columns{' in ASCII' if ascii else ''}", len(out) > 200 and max(map(cols, out.split("\n"))) <= 24, out)
    for what, line in [("another version", {"v": 2, "event": "finished"}), ("an unknown event", {"event": "danced"}), ("an unknown cost", {"event": "reply", "id": "z", "text": "", "cost": {"kind": "cheap"}}),
                       ("a sum left out", {"event": "reply", "id": "z", "text": "", "cost": {"kind": "settled"}}), ("a command without its end", {"event": "tool_end", "id": "t", "ok": True, "output": "", "omitted_bytes": 0})]:
        keep(f, doc + [line])
        code, out = t.cli("read", f)
        ok(f"{what} is refused, not guessed at", code == 2 and "$" not in out, out)
    keep(f, [])
    code, out = t.cli("read", f)
    ok("an empty thread is an error, not a crash", code == 2 and "nothing was said" in out, out)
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
    shutil.rmtree(t.env["SKEIN_PRETEND_DIR"])
    t.again()
    ok("nor does emptying a folder given for the pretend morning", there(t) and not here(t), t.screen())
    state = t.env["HOME"] + "/.local/state/skein"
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


def following():
    """References against files that have changed since the model read them."""
    folder = tempfile.mkdtemp(prefix="skein-check-")
    os.makedirs(folder + "/.git")
    os.makedirs(folder + "/lib")
    step = lambda n: f"fn step_{n:02}() {{ does_{n * 7919 % 9973}(); }}"
    old = [step(n) for n in range(1, 41)]
    twin = ["fn opening() { begins(); }", "    if ready {", "        return Ok(finished);", "    }", "fn closing() { ends_here(); }"]
    nl = lambda lines, a=1, b=99: "".join(f"{i:6}\t{l}\n" for i, l in enumerate(lines, 1) if a <= i <= b)

    def write(name, lines):
        open(f"{folder}/lib/{name}", "w").write("\n".join(lines) + "\n")

    write("a.rs", ["// new", "// and new", "// and new again"] + [l if i != 12 else l.replace("does", "did") for i, l in enumerate(old, 1)])
    write("twin.rs", twin + twin)
    write("b.rs", old)
    text = "Moved `lib/a.rs:5`, changed `lib/a.rs:12`, partly `lib/a.rs:18-24`, unseen `lib/a.rs:30`, gone `lib/gone.rs:2`, twice `lib/twin.rs:2-4`, and still the very same `lib/b.rs:3-5, 9-12`."
    records = [{"kind": "open", "unix_ms": 1}, {"kind": "say", "text": "Where?"}]
    for i, (cmd, out) in enumerate([("nl -ba lib/a.rs | sed -n '1,20p'", nl(old, 1, 20)), ("nl -ba lib/gone.rs; nl -ba lib/twin.rs; nl -ba lib/b.rs", nl(old, 1, 4) + nl(twin) + nl(old))]):
        records += [{"kind": "intent", "id": f"t{i}", "effect": {"effect": "tool", "function": {"name": "exec", "arguments": json.dumps({"command": cmd})}}},
                    {"kind": "receipt", "id": f"t{i}", "duration_ms": 5, "outcome": {"outcome": "tool", "ran": True, "error": None, "content": json.dumps({"exit_code": 0, "output": out})}}]
    records += [{"kind": "intent", "id": "m", "effect": {"effect": "model", "base_url": "http://x", "params": {"model": "m"}}},
                {"kind": "receipt", "id": "m", "duration_ms": 5, "outcome": {"outcome": "model", "text": text, "billing": {"status": "unknown", "reason": "x"}}}]
    f = folder + "/thread.json"
    keep(f, records)

    t = T(100, 30, f"real {f}", env=f"cd {folder};")
    flat = lambda: " ".join(t.screen().split())
    r = subprocess.run([BIN, "refs", "--file", f], env={**t.env, "COLUMNS": "150"}, cwd=folder, capture_output=True, text=True)
    said = {k: " ".join(v.split()) for k, v in re.findall(r"(?m)^(\S+:[\d-]+)\n((?:  .*\n?)+)", r.stdout)}
    want = {
        "lib/a.rs:5": "now at line 8", "lib/a.rs:12": "not in this file any more", "lib/a.rs:18-24": "not in this file",
        "lib/a.rs:30": "No output here shows line 30", "lib/gone.rs:2": "not here", "lib/twin.rs:2-4": "Cannot tell",
        "lib/b.rs:3-5": "The same text stands there", "lib/b.rs:9-12": "The same text stands there",
    }
    want["lib/a.rs:18-24"] = "What was shown of lines 18-24 is now at lines 21-23. 4 of these 7 lines were never shown to the model."
    ok("refs says the same as text, for each kind", said.keys() == want.keys() and all(want[k] in said[k] for k in want), r.stdout)
    ok("and its exit code says that not all of them hold", r.returncode == 1, r.returncode)

    t.key("Right")
    ok("a link says where it really leads", "Enter opens lib/a.rs at 8, where 5 is now" in flat(), t.screen())
    t.key("Enter")
    ok("moved: it opens there and says so", re.search(r"(?m)^› +8 .*step_05", t.screen()) and "This was line 5 when the model read it. The same text is now at line 8." in flat(), t.screen())
    ok("the strand runs beside the new place, broken where nothing was shown", all(re.search(p, t.screen()) for p in (r"(?m)^│ 21 .*step_18", r"(?m)^│ 23 ", r"(?m)^┊ 24 ", r"(?m)^  +5  ")), t.screen())
    t.key("Right")
    ok("→ there: it came up", "lib/a.rs:8 came up once" in t.screen(), t.screen())
    t.key("Left", "Up", "Up", "Up")
    t.key("Right")
    ok("the old number, with other text now, did not", "Line 5 has not come up yet" in flat(), t.screen())
    t.key("Left", "Enter")
    write("a.rs", ["// newest"] + open(folder + "/lib/a.rs").read().split("\n")[:-1])
    t.size(100, 31)
    ok("edited while it is open: it says the new place, and he is still at his line", "now at line 9." in flat() and re.search(r"(?m)^› +9 .*step_05", t.screen()) and "Ask about a.rs:9" in flat(), t.screen())
    t.key("Left", "Down")
    ok("a changed line offers what the model saw", "Enter shows what the model saw of lib/a.rs:12" in flat(), t.screen())
    t.key("Enter")
    ok("and shows it", re.search(r"(?m)^│ 12 .*does_\d+", t.screen()) and "what the model was shown" in flat() and "not in this file any more" in flat(), t.screen())
    ok("a recording does not claim to know the folder", "may be another file of that name" in flat(), t.screen())
    t.key("Right")
    ok("→ the file as it is now, by its number only", re.search(r"(?m)^› 12 .*step_08", t.screen()) and "not in this file any more" in flat(), t.screen())
    t.key("Left", "Left", "Down")
    ok("in part: the link leads to what was shown", "Enter opens lib/a.rs at 22, where 18 is now" in flat(), t.screen())
    t.key("Enter")
    ok("lines that were never shown are counted, and not marked", "4 of these 7 lines were never shown to the model." in flat() and "Ask about a.rs:22 " in flat() + " ", t.screen())
    t.key("Left", "Down", "Enter")
    ok("never shown at all: only the number", "No output here shows line 30" in flat() and re.search(r"(?m)^› 30 ", t.screen()), t.screen())
    t.key("Right")
    ok("where it came up does not vouch for it", "came up once, by its number only" in flat() and "cannot tell whether it meant this line" in flat(), t.screen())
    t.key("Left", "Left", "Down", "Enter")
    ok("a file that is gone still shows what was read", "step_02" in t.screen() and "This file is not here" in flat() and "the file as it is now" not in flat(), t.screen())
    t.key("Left", "Down", "Enter")
    ok("two places fit: it says it cannot tell", "Cannot tell whether this is still what lines 2-4 meant." in flat(), t.screen())
    t.key("Left", "Down", "Enter")
    ok("unchanged: nothing is said", "as it is now" in flat() and "This was" not in flat() and "tell" not in flat(), t.screen())
    t.key("Left", "Down")
    ok("a second range, here in the next row, is a link of its own", "Enter opens lib/b.rs at 9" in flat() and re.search(r"3-5,\n +9-12", t.screen()), t.screen())
    t.key("Enter")
    ok("and opens there", re.search(r"(?m)^› +9 .*step_09", t.screen()), t.screen())
    os.remove(folder + "/lib/b.rs")
    t.size(100, 30)
    ok("deleted while it is open: what was read is still there", "This file is not here" in flat() and "step_09" in t.screen(), t.screen())
    write("b.rs", old)
    t.close()
    n = T(36, 16, f"real {f}", env=f"cd {folder};")
    n.key("Right", "Enter")
    s = n.screen()
    ok("on a phone the remark is there in full, above the line", "The same text is now at line 9." in " ".join(s.split()) and re.search(r"(?m)^› +9 ", s), s)
    n.key("Down", "Down", "Down", "Down", "Down", "Down", "Down", "Down")
    ok("and stays when the file scrolls", "now at line 9." in " ".join(n.screen().split()), n.screen())
    n.close()

    # What must never be said, each from a thread of its own.
    call = lambda i, name, args, content: [
        {"kind": "intent", "id": f"c{i}", "effect": {"effect": "tool", "function": {"name": name, "arguments": json.dumps(args)}}},
        {"kind": "receipt", "id": f"c{i}", "duration_ms": 5, "outcome": {"outcome": "tool", "ran": True, "error": None, "content": json.dumps(content)}}]
    ran = lambda i, cmd, out: call(i, "exec", {"command": cmd}, {"exit_code": 0, "output": out})

    def thread(steps, text):
        end = [{"kind": "intent", "id": "m", "effect": {"effect": "model", "base_url": "http://x", "params": {"model": "m"}}},
               {"kind": "receipt", "id": "m", "duration_ms": 5, "outcome": {"outcome": "model", "text": text, "billing": {"status": "unknown", "reason": "x"}}}]
        keep(f, [{"kind": "open"}, {"kind": "say", "text": "Where?"}] + sum(steps, []) + end)
        r = subprocess.run([BIN, "refs", "--file", f], env={**t.env, "COLUMNS": "200"}, cwd=folder, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    write("c.rs", old)
    write("empty.rs", old)
    whole = ran(0, "nl -ba lib/c.rs", nl(old))
    same = "The same text stands there."
    cases = [
        ("a search does not vouch for what another command printed", [ran(0, "rg -n foo .; printf 'x'", f"lib/c.rs:9:{old[8]}\nlib/c.rs:10:{old[9]}\n")], "lib/c.rs:9-10", 1, "cannot be told"),
        ("an empty file does not lend its name", [ran(0, "nl -ba lib/empty.rs; nl -ba lib/other.rs", nl(old, 1, 9) + "[900 bytes omitted]\nx\n" + nl(old, 12, 40))], "lib/empty.rs:2-3", 1, "cannot be told"),
        ("half a line from head -c is no line", [ran(0, "rg -n 'step' lib/c.rs | head -c 40", f"3:{old[2]}\n4:fn st")], "lib/c.rs:4", 1, "cannot be told"),
        ("half a line at the end of a read is no line", [call(0, "read", {"path": "lib/c.rs"}, {"path": "lib/c.rs", "truncated": True, "file_size": 900, "bytes_read": 40, "content": old[0] + "\nfn st"})], "lib/c.rs:2", 1, "cannot be told"),
        ("cat may have shown it: that is not denied", [ran(0, "cat lib/c.rs", "\n".join(old))], "lib/c.rs:5", 1, "cannot be told"),
        ("nor for what echo printed", [ran(0, "rg -n step lib/c.rs; echo '9:x'; echo '10:y'", f"9:{old[8]}\n10:{old[9]}\n")], "lib/c.rs:9-10", 1, "cannot be told"),
        ("nor do numbered lines for what cat printed", [ran(0, "nl -ba lib/c.rs; cat lib/other", nl(old))], "lib/c.rs:9-10", 1, "cannot be told"),
        ("one row of numbers from two files is not given to one", [ran(0, "nl -ba lib/c.rs | sed -n '2,10p'; nl -ba lib/other.rs | sed -n '5,7p'", nl(old, 2, 7))], "lib/c.rs:2-7", 1, "3 of these 6 lines cannot be told"),
        ("a line beside a cut may have been whole", [ran(0, "nl -ba lib/c.rs", nl(old, 1, 9) + "[900 bytes omitted]\n" + nl(old, 20, 40))], "lib/c.rs:18-22", 1, "2 of these 5 lines were never shown to the model. Whether the model was shown 1 of"),
        ("a file that is gone and that only cat showed is still named", [ran(0, "cat lib/gone.rs", "\n".join(old))], "lib/gone.rs:5", 1, "cannot be told"),
        ("the value of an option is no place", [ran(0, "rg -n -g '*.rs' step lib/c.rs", "".join(f"{i}:{l}\n" for i, l in enumerate(old, 1)))], "lib/c.rs:5", 0, same),
        ("read again after that, unreadably: it does not say that it changed", [ran(0, "nl -ba lib/c.rs", nl([l.replace("does", "did") for l in old])), ran(1, "cat lib/c.rs", "\n".join(old))], "lib/c.rs:5", 1, "Cannot tell"),
        ("sed prints in the order of the file, not of its ranges", [ran(0, "nl -ba lib/other.rs | sed -n '3,4p;1,2p'; nl -ba lib/c.rs | sed -n '3,4p'", nl(old, 1, 4))], "lib/c.rs:3-4", 1, "cannot be told"),
        ("a file that is gone, known only from beside a cut, is still named", [ran(0, "nl -ba lib/gone.rs", nl(old, 1, 1) + "[9 bytes omitted]\nx\n")], "lib/gone.rs:1", 1, "cannot be told"),
        ("read again, the line beside a cut: it does not say that it changed", [ran(0, "nl -ba lib/c.rs", nl([l.replace("does", "did") for l in old])), ran(1, "nl -ba lib/c.rs", nl(old, 1, 5) + "[9 bytes omitted]\nx\n")], "lib/c.rs:5", 1, "Cannot tell"),
        ("a read that gave more than it was asked for proves nothing", [call(0, "read", {"path": "lib/c.rs:5-6"}, {"truncated": False, "content": "\n".join(old[4:9])})], "lib/c.rs:5-8", 1, "cannot be told"),
        ("line 1 is a line", [whole], "lib/c.rs:1-3", 0, same),
        ("a list of lines goes on in the next row", [ran(0, "nl -ba lib/c.rs | sed -n '1,8p'", nl(old, 1, 8))], "lib/c.rs:2-3,\n  20-21", 1, "lib/c.rs:20-21"),
        ("a path is the same path, however it is written", [ran(0, "nl -ba ./lib//c.rs", nl(old))], "./lib//c.rs:4", 0, "lib/c.rs:4\n  " + same),
        ("a line beyond all files is none", [whole], "lib/c.rs:3-18446744073709551615", 0, "No answer here names a line of a file that is here or was read"),
    ] + [(f"`{bad}` is not made into another reference", [whole], f"lib/c.rs:{bad}", 0, "No answer here names a line") for bad in ("0-2", "2-0", "2-foo", "1-3-5", "9-3")]
    for name, steps, text, code, words in cases:
        got = thread(steps, f"See {text}")
        ok(name, got[0] == code and words in got[1], got)
    write("c.rs", ["// new"] + old)
    thread([ran(0, "nl -ba lib/c.rs | sed -n '1,8p'", nl(old, 1, 8))], "See `lib/c.rs:7` and `lib/c.rs:9`. Then `lib/c.rs:8`.")
    m = T(100, 30, f"real {f}", env=f"cd {folder};")
    m.key("Right", "Enter", "Right")
    ok("certain for one place, and nothing is added", re.search(r"lib/c.rs:8 came up once\n", m.screen()), m.screen())
    m.key("Left", "Down", "Right")
    ok("certain for one place, by number for another: both are said", "lib/c.rs:9 came up once, and once by its number only" in m.screen() and "of another it cannot be told" in m.screen(), m.screen())
    # What the model saw, with a cut in the middle: 3 and 6 stand beside it, 4 and 5 were left out.
    thread([ran(0, "nl -ba lib/c.rs", nl([l.replace("does", "did") for l in old], 1, 3) + "[90 bytes omitted]\n" + nl(old, 6, 9))], "See `lib/c.rs:2-7`.")
    g = T(100, 30, f"real {f}", env=f"cd {folder};")
    g.key("Right", "Enter")
    ok("what lies between: left out, or perhaps shown", re.search(r"lines 3-6 not all certainly shown", g.screen()) and "lines 3-6 not shown" not in g.screen(), g.screen())
    g.close()
    # At line 8, where the reference led, with a mark of his own three lines above.
    m.key("Left", "Up", "Up", "Up", "Up", "Tab", "Down", "Down", "Down")
    before = " ".join(m.screen().split())
    write("c.rs", ["// newer", "// new"] + old)
    m.size(100, 31)
    ok("what he has marked himself does not wander", "Ask about c.rs:5-8" in before and "Ask about c.rs:5-8" in " ".join(m.screen().split()), before + m.screen())
    m.close()
    write("c.rs", ["// late"] + old)
    read = lambda i, lines: call(i, "read", {"path": "lib/c.rs"}, {"path": "lib/c.rs", "truncated": False, "content": "\n".join(lines)})
    code, out = thread([read(0, old), read(1, ["// late"] + old)], "See `lib/c.rs:7`.")
    ok("read twice: the last reading before the answer counts", code == 0 and same in out, out)
    part = lambda i, lines: call(i, "read", {"path": "lib/c.rs:2-9"}, {"truncated": False, "content": "\n".join(lines[1:9])})
    write("c.rs", ["// late"] + [l.replace("does", "did") for l in old])
    thread([part(0, old), part(1, open(folder + "/lib/c.rs").read().split("\n"))], "Nothing to see.")
    m = T(100, 30, f"real {f}", env=f"cd {folder};")
    m.key("Right")
    first = m.screen()
    m.key("Down")
    ok("two readings in one row: each name leads to its own", "Enter shows what the model saw of lib/c.rs:2" in first and "Enter opens lib/c.rs at 2" in m.screen(), first + m.screen())
    m.close()
    shutil.rmtree(folder)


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


def hints():
    t = T(100, 34, "open mock-flake")
    for typed, meant in (("/modle", "/model"), ("/serach the lock", "/search"), ("/lsit", "/list")):
        t.type(typed)
        ok(f"{typed}: it says what may have been meant", f"Did you mean {meant}?" in t.screen(), t.screen())
        t.key("Enter")
        ok("and Enter does not do it", f"% {typed}" in t.screen() and f"Did you mean {meant}?" in t.screen(), t.screen())
        t.key("Tab")
        ok("and Tab writes it, with what stood behind it", "% " + (meant + typed[typed.find(" "):] if " " in typed else meant) in t.screen(), t.screen())
        t.key("C-u")
    for typed, meant in (("/compact", "/shorten"), ("/resume", "/list"), ("/tokens", "/cost"), ("/sources", "/refs")):
        t.type(typed)
        ok(f"{typed}, as other programs call it, is found", f"Did you mean {meant}?" in t.screen(), t.screen())
        t.key("C-u")
    for typed in ("/zebra", "/cist", "/x"):
        t.type(typed)
        ok(f"{typed}: nothing is close, or two are, and it does not guess", "no such command. /help lists them." in t.screen(), t.screen())
        t.key("C-u")
    ok("where there is room, every hint stands", all(x in t.screen() for x in ("← list", "→ choose what to open", "needs you", "? help")), t.screen())
    below = lambda: t.screen().split("% Say something to")[1].split("\n")[1:]
    said = " ".join(" ".join(below()[1:]).split())
    for w in (60, 44):
        t.size(w, 34)
        rows = below()
        ok(f"{w} columns: the hints take one row, and who needs you stays", "needs you" in rows[0] and "needs you" not in rows[1] and "? help" not in rows[1], t.screen())
        ok(f"{w} columns: the model, who pays and the cost are whole", " ".join(" ".join(rows[1:]).split()) == said, (rows, said))
    t.size(100, 34)
    t.type("?")
    t.key("Enter")
    s = t.screen()
    here = s.split("Everything else")[0]
    ok("help begins with what matters in a finished thread", "Here" in s and "/copy" in here and "/put-away" in here and "/stop" not in here, s)
    t.key("End")
    ok("and the rest is below, each once", "/stop" in t.screen() and "/copy" not in t.screen(), t.screen())
    t.close()
    t = T(100, 34, "desk")
    t.type("?")
    t.key("Enter")
    here = t.screen().split("Everything else")[0]
    ok("on the list it begins with other things", "/put-away" in here and "/copy" not in here, t.screen())
    t.close()


def still():
    t = T(90, 28, "desk")
    time.sleep(4)
    before, wrote = t.screen(), t.dir + "/wrote"
    t.tmux("pipe-pane", "-t", "t", f"cat > {wrote}")
    time.sleep(5)
    t.tmux("pipe-pane", "-t", "t")
    ok("what does not show on the list draws nothing", t.screen() == before and os.path.getsize(wrote) == 0, open(wrote, "rb").read()[:300])
    t.key("Up")
    ok("and a key still does", t.screen() != before, t.screen())
    t.close()


def sizes():
    t = T(100, 30, "open mock-flake")
    before = body(t.history())
    for w, h in [(50, 30), (100, 30), (40, 12), (100, 30), (63, 20), (100, 30)]:
        t.size(w, h)
    h = t.history()
    ok("resizing leaves one input line and one hint", h.count("% Say something to") == 1 and h.count("← list") == 1, h[-1500:])
    ok("resizing leaves the text as it was", [l for l in body(h) if l] == [l for l in before if l], "\n".join(body(h)))
    t.type("this draft is long enough to need two or three rows once the window is as narrow as a phone")
    for w in (38, 100, 52, 100):
        t.size(w, 24)
    ok("a draft survives resizing once", t.history().count("this draft is long") == 1, t.history()[-1200:])
    t.close()
    used = {}
    for w, h in [(20, 8), (36, 12), (40, 12), (80, 24), (130, 18), (160, 50), (200, 60), (420, 100)]:
        t = T(w, h, "desk")
        s = used[w] = t.screen()
        ok(f"{w}x{h}: says whether you are needed, and has an input line", ("need you" in s or w == 20) and re.search(r"(?m)^%", s), s)
        for page in ("/helpers heat", "/help", "/cost heat", "/show exec-limit", "/show"):
            t.type(page, wait=0.05)
            t.key("Enter", wait=0.1)
            lines = t.screen().split("\n")
            if not re.search(r"(?m)^%", t.screen()) or max(map(len, lines)) > w:
                ok(f"{w}x{h} {page}", False, t.screen())
            t.key("Escape", wait=0.1)
        t.close()
    count = lambda s: sum(1 for l in s.split("\n") if l.strip())
    ok("a larger window shows more", count(used[80]) < count(used[160]) and "I never ran the change" in used[200] and "I never ran" not in used[80], used[200])
    line = next(i for i, l in enumerate(used[420].split("\n")) if l.startswith("%"))
    ok("in a very tall window the line stays near what it speaks of", 38 < line < 98, line)
    t = T(200, 100, "desk")
    line = lambda: next((i for i, l in enumerate(t.screen().split("\n")) if l.startswith("%")), None)
    before = line()
    t.type("/", wait=0.2)
    ok("and what is offered above it does not move it", "/ask" in t.screen() and line() == before, (before, line(), t.screen()))
    t.key("C-u")
    t.type("/help")
    t.key("Enter", wait=0.3)
    t.type("/", wait=0.2)
    covered = " below" in t.screen()
    t.key("PageDown", "PageDown", "PageDown", wait=0.2)
    ok("and the end of what it covers can be scrolled to", covered and " above" in t.screen() and " below" not in t.screen(), t.screen())
    t.close()
    ok("prose keeps a width that can be read", max(len(l.rstrip()) for l in used[420].split("\n") if "─" not in l) <= 160, used[420])


def moving():
    """What he is looking at stays in sight, whatever the window becomes."""
    around = [(60, 24), (420, 100), (90, 30), (130, 18), (200, 58)]
    t = T(200, 58, "open exec-limit")
    t.type("/refs")
    t.key("Enter", "Enter", wait=0.4)
    s = t.screen()
    ok("beside a line that was named stands what he had asked", re.search(r"(?m)^› 230 .*why does watch\(\) compute", s), s)
    t.type("why", wait=0.1)
    lost = []
    for w, h in around:
        t.size(w, h)
        s = t.screen()
        lost += [(w, h, s)] if not re.search(r"(?m)^. 230 ", s) or "% why" not in s else []
    ok("a chosen line and a draft survive every size", not lost, lost[:1])
    t.close()
    # Without a choice: a page that is only read.
    t = T(100, 30, "open exec-limit")
    t.type("/show")
    t.key("Enter", wait=0.4)
    t.key("PageUp", "PageUp", "PageUp", wait=0.2)
    words = " ".join(l.strip() for l in t.screen().split("\n")[:8]).split()
    for w, h in around + [(100, 30)]:
        t.size(w, h)
    again = " ".join(l.strip() for l in t.screen().split("\n")[:12])
    ok("so does the place in a text", " ".join(words[4:9]) in " ".join(again.split()), (words, t.screen()))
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
        ("SIGTERM", lambda: subprocess.run(["pkill", "-TERM", "-t", tty, "skein-pretend"])),
        ("SIGHUP", lambda: subprocess.run(["pkill", "-HUP", "-t", tty, "skein-pretend"])),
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


def helpers():
    t = T(100, 40, "open heat-pumps")
    s = t.screen()
    ok("a row for each helper at work, and who needs you", re.search(r"(?m)^  \? utility-rebate +needs you: May I", s) and "waiting for 6 helpers" in s and "→ helpers" in s, s)
    t.key("Right")
    s = t.screen()
    ok("→ goes to them: task, state, model and cost of each", "The helpers of heat-pumps" in s and "contract-traps  failed" in s and "needs a membership" in s and "gpt-6-luna · 3 requests" in s, s)
    for _ in range(8):
        if "Enter opens heat-pumps/contract-traps" in t.screen():
            break
        t.key("Down", wait=0.05)
    t.key("Enter")
    s = t.screen()
    ok("each is a conversation, and its task is not his words", "> Find what quotes" in s and "% Find" not in s and "Say something to contract-traps" in s, s)
    t.key("Left")
    ok("← leads back to them", "The helpers of heat-pumps" in t.screen(), t.screen())
    t.key("Left")
    ok("and to whoever sent them", "Say something to heat-pumps" in t.screen() and "waiting for 6 helpers" in t.screen(), t.screen())
    t.cli("stop", "heat-pumps/utility-rebate")
    t.cli("stop", "heat-pumps/quotes")
    ok("one that is stopped says so, and the others go on", t.until(r"quotes +stopped"), t.screen())
    t.close()
    t = T(80, 20, "open heat-pumps")
    ok("in a small window there is one row for all of them", re.search(r"(?m)^  7 helpers  \? 1 needs you", t.screen()), t.screen())
    t.close()


def reading():
    cited = re.findall(r"((?:src|tests)/\w+\.rs):(\d+)", open(os.path.join(HERE, "../pretend/afternoon.txt")).read())
    bad = [f"{f}:{n}" for f, n in cited if int(n) > len(open(os.path.join(FILES, f)).readlines())]
    ok(f"the long conversation cites {len(set(cited))} places, all there", not bad, bad)
    t = T(100, 34, "")
    ok("it opens with a greeting and an empty line, not a full screen", ("Good " in t.screen() or "Hello. " in t.screen()) and "% What shall we do?" in t.screen(), t.screen())
    t.key("Right")
    ok("→ goes on with the last conversation", "not sure about?" in t.screen(), t.screen())
    t.key("Right")
    ok("→ again: the same text, alive, with its neighbour", "I never ran the change" in t.screen() and "before  commit message" in t.screen(), t.screen())
    t.key("C-f")
    t.type("has no unit")
    ok("Ctrl-F finds while typing, the thread stays in sight", "Enter opens exec-limit" in t.screen() and "I never ran the change" in t.screen(), t.screen())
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
    ok("another model: who gets what is said first", "has not seen this thread and is sent all of it" in " ".join(t.screen().split()), t.screen())
    t.key("Enter")
    ok("and then it says so", t.until("from here on gpt-6.3-astra"), t.screen())
    t.type("see @src/spa")
    ok("and the line says that Tab completes it", "src/spawn.rs" in t.screen() and "Tab completes" in t.screen(), t.screen())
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
    files()
    # Each has terminals of its own, and mostly waits.
    with ThreadPoolExecutor(4) as pool:
        for done in [pool.submit(part) for part in (goose, reading, following, dismissing, sizes, moving, hints, still, talking, leaving, deciding, finding, refusing, hostile, typing, looks, terminal, helpers)]:
            done.result()
    real(sys.argv[1:])
    shutil.rmtree(FILES)
    print(f"\n{len(failed)} failed" if failed else "\nall passed")
    sys.exit(bool(failed))
