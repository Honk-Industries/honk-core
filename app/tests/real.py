#!/usr/bin/env python3
"""From a question to the screen, with the real `skein`, the real application and a model on this
computer that says what it is told to. Everything lives in a home folder of its own.

usage: real.py [FOLDER]     where both programs are; default: target/release
"""
import http.server, json, os, re, shutil, subprocess, sys, tempfile, threading, time
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check
from check import ok
if sys.platform == "darwin":
    import measure

BIN = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(check.ROOT, "target/release"))
SKEIN = BIN + "/skein"


class Model(http.server.BaseHTTPRequestHandler):
    """Answers with the next of `replies`: a text, or a command it wants to run. Of a pair, the first
    is written at once and the second when `hold` is set. Whoever begins with a task named in `to` has
    replies of its own, as several ask at once."""
    replies, asked, hold, bodies, wrote, cache, to, where = [], 0, threading.Event(), [], 0, {}, {}, []

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        Model.bodies.append(body)
        Model.where.append((self.server.server_port, body["model"], body.get("reasoning_effort")))
        self.model = body["model"] if Model.to or body["model"] == "paid-mock" else "mock"
        Model.asked += 1
        first = next((m["content"] for m in body["messages"] if m["role"] == "user" and isinstance(m["content"], str)), "")
        say = Model.to.get(first, Model.replies).pop(0)
        first = ""
        if isinstance(say, tuple):
            first, say = say
        if say in ("FAIL", "BUSY"):
            self.send_response(500 if say == "FAIL" else 429)
            self.send_header("Retry-After", "2")
            self.send_header("Content-Length", "0")
            return self.end_headers()
        if say == "TOO LONG":
            why = b'{"error": {"message": "maximum context length exceeded", "code": 400}}'
            self.send_response(400)
            self.send_header("Content-Length", str(len(why)))
            self.end_headers()
            return self.wfile.write(why)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        call = {"index": 0, "id": f"c{Model.asked}", "type": "function", "function": {"name": "delegate" if "helpers" in say else "open" if "number" in say else "search" if "queries" in say else "exec", "arguments": json.dumps(say)}}
        parts = [{"tool_calls": [call]}] if isinstance(say, dict) else [{"content": first}, {"content": say}] if first else [{"content": say}]
        usage = {"prompt_tokens": 1200, "completion_tokens": 34, "total_tokens": 1234, "prompt_tokens_details": Model.cache}
        if self.model == "paid-mock":
            usage["cost"] = Model.cost
        try:
            for i, d in enumerate(parts):
                if i:
                    Model.hold.wait(30)
                self.piece({"choices": [{"index": 0, "delta": d}]})
                Model.wrote = time.time()
            self.piece({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls" if isinstance(say, dict) else "stop"}], "usage": usage})
            self.wfile.write(b"data: [DONE]\n\n")
        except (BrokenPipeError, ConnectionResetError):
            pass

    def piece(self, v):
        self.wfile.write(b"data: " + json.dumps({"model": self.model, **v}).encode() + b"\n\n")
        self.wfile.flush()

    def log_message(self, *a):
        pass


class Home:
    def __init__(self, url):
        self.dir = os.path.realpath(tempfile.mkdtemp(prefix="skein-real-"))
        self.work = self.dir + "/work"
        self.state = self.dir + "/.local/state/skein"
        for d in ("work/lib", "work/.git", ".config/skein/roles", ".config/skein/routes"):
            os.makedirs(f"{self.dir}/{d}")
        json.dump({"base_url": url, "model": "mock", "billing": "local", "stream": True}, open(self.dir + "/.config/skein/routes/mock.json", "w"))
        json.dump({"routes": ["mock"], "system_prompt": "Be brief.", "view": {"read": ["."]}}, open(self.dir + "/.config/skein/roles/look.json", "w"))
        self.env = {**os.environ, "HOME": self.dir, "LANG": "en_US.UTF-8", "COLUMNS": "100", "SKEIN_BELL": "0"}

    def run(self, *a, wait=True, words=None):
        p = subprocess.Popen([SKEIN, *a], env=self.env, cwd=self.work, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        if not wait:
            return p
        out, err = p.communicate(timeout=60)
        return p.returncode, out, err

    def ask(self, *a, replies, word="ask"):
        Model.replies[:] = replies
        code, out, err = self.run(word, *a)
        found = re.search(r"thread ([\w-]+)", err)
        return found and found[1], code, out, err

    def everything(self):
        out = {}
        for d, _, files in os.walk(self.dir):
            for f in files:
                s = os.stat(os.path.join(d, f))
                out[os.path.join(d, f)] = (s.st_size, s.st_mtime_ns)
        return out


class Window(check.T):
    def __init__(self, home, w=100, h=34, args="", shell=False, env="", desk=True, folder=None):
        self.dir, self.env = home.dir, home.env
        check.BIN, check.FILES = SKEIN, folder or home.work
        self.start(w, h, args, env, shell)
        if desk and not args and not shell:
            self.type("/list")
            self.key("Enter", wait=0.3)

    def close(self):
        self.tmux("kill-server")

    def murder(self):
        """The application of this window, and of no other."""
        tty = self.tmux("display", "-p", "-t", "t", "#{pane_tty}").strip().removeprefix("/dev/")
        subprocess.run(["pkill", "-9", "-t", tty, "skein-app"])
        time.sleep(0.2)

    def flat(self):
        return " ".join(self.screen().split())


def many(url):
    """More threads than fit, about two folders."""
    h = Home(url)
    other = h.dir + "/elsewhere"
    os.makedirs(other)
    home = h.work
    for n in range(8):
        h.work = other
        h.ask("-n", f"far-{n}", f"What is far {n}?", replies=[f"Far answer {n}."])
        h.work = home
        h.ask("-n", f"near-{n}", f"What is near {n}?", replies=[f"Near answer {n}."])
    h.work = other
    h.ask("-n", "far-last", "What came last?", replies=["Only this."])
    h.work = home

    t = Window(h, 90, 20, desk=False)
    ok("Enter goes on with the last thread about this folder", t.until("goes on with near-7") and "far-last" not in t.screen(), t.screen())
    t.type("/list")
    t.key("Enter", wait=0.4)
    s = t.screen()
    ok("where there are many, each has one row, and the one he is at its answer too",
       all(re.search(rf"(?m)^[› ] ● near-{n} +What is near {n}\?", s) for n in range(8)) and re.findall(r"Near answer \d", s) == ["Near answer 7"], s)
    ok("what is out of sight is counted in threads", (n := re.search(r"(?m)^(\d) above", s)) and int(n[1]) + len(re.findall("What (?:is|came)", s)) == 11, s)
    t.key("Up", wait=0.2)
    ok("the answer comes along with him", re.findall(r"Near answer \d", t.screen()) == ["Near answer 6"], t.screen())
    for _ in range(12):
        t.key("Up", wait=0.03)
    s = t.screen()
    ok("of another folder there are the latest three", re.search(r"(?m)^  ~/elsewhere +9 threads\n› +6 older\n +● far-6 .*\n +● far-7 .*\n +● far-last ", s), s)
    ok("and this folder comes after it", re.search(r"far-last.*\n\n  ~/work +8 threads\n +● near-0", s), s)
    t.key("Enter", wait=0.3)
    ok("Enter shows the others too", "far-0" in t.screen() and "the latest only" in t.screen(), t.screen())
    t.key("Enter", wait=0.3)
    ok("and folds them again", "far-0" not in t.screen() and "6 older" in t.screen(), t.screen())
    t.close()

    t = Window(h, 90, 24, desk=False, folder="/usr")
    ok("where no thread is about the folder, none is offered", t.until("What shall we do") and "goes on with" not in t.screen(), t.screen())
    t.close()


def one_thread(url):
    h = Home(url)
    open(h.work + "/lib/a.rs", "w").write("".join(f"fn step_{n}() {{}}\n" for n in range(1, 31)))

    t = Window(h, desk=False)
    # The first start of a new build can take the system a moment.
    ok("it begins with the question what to do", t.until(r"What shall we do\?"), t.screen())
    t.type("/list")
    t.key("Enter", wait=0.3)
    ok("an empty desk says so, and where assignments come from", "A clear desk." in t.screen() and "skein ask" in t.screen(), t.screen())
    t.key("C-d", wait=0.4)
    ok("Ctrl-D leaves", "EXIT 0" in t.screen(), t.screen())
    ok("a visit leaves nothing behind", not os.path.exists(h.dir + "/.local"), os.listdir(h.dir))
    t.close()

    said = "Step 5 is at `lib/a.rs:5`.\n\n```rust\nfn step_5() {}\n```\n"
    first, code, out, err = h.ask("Where is step five?", replies=[{"command": "nl -ba lib/a.rs"}, said])
    ok("a question is answered", code == 0 and "lib/a.rs:5" in out, err)
    evil = "Fine.\x1b]2;owned\x07\x1b[2J\n? forged\nzebracrossing"
    second = h.ask("Is this \x1b[31mred\x1b[0m?", replies=[evil])[0]
    third, code, _, _ = h.ask("Does it fail?", replies=["FAIL"])
    ok("a refused request fails", code == 1)

    before, asked = h.everything(), Model.asked
    t = Window(h)
    s = t.screen()
    ok("the desk has the real assignments, in the order they were begun", 0 < s.find("● " + first) < s.find("● " + second) < s.find("× " + third), s)
    ok("in his words, with the answer and the state", "Where is step five?" in s and "Step 5 is at" in s and re.search(third + r"\s+failed", s) and "500" in s, s)
    ok("what failed is not called nothing", f"1 failed: {third}" in t.flat() and "Nothing needs you" not in t.flat(), s)
    t.type("/show " + first)
    t.key("Enter", wait=0.3)
    s = t.screen()
    ok("a conversation opens with what was done and said", "% Where is step five?" in s and "nl -ba lib/a.rs" in s and "fn step_5() {}" in s, s)
    t.key("Right", "Enter", wait=0.3)
    ok("a reference opens the file at its line", re.search(r"(?m)^› +5 .*step_5", t.screen()), t.screen())
    t.key("Escape", "Escape", wait=0.3)
    t.type("/later x")
    ok("/later where nothing works sends now, and says so", "Enter sends this to step-five now, as it is done" in t.flat(), t.screen())
    t.key("C-u")
    for word, way in (("help", "/help shows"), ("quit", "/quit leaves"), ("exit", "/quit leaves"), ("-h", "/help shows"), ("--help", "/help shows")):
        t.type(word)
        t.key("Enter", wait=0.2)
        ok(f"{word}: not sent, and it says what to type", "Not sent" in t.flat() and way in t.flat() and Model.asked == asked, t.screen())
        t.key("C-u")
    t.type("- a list item")
    ok("words that begin with a dash can be sent", "Enter sends this to" in t.flat(), t.screen())
    t.key("C-u")
    t.key("C-c")
    ok("Ctrl-C offers nothing it cannot do", "/stop" not in t.screen(), t.screen())
    t.type("/search zebracrossing")
    ok("find looks into conversations that were never opened", t.until(f"Enter opens {second}", 5), t.screen())
    t.key("Enter", wait=0.3)
    s = t.screen()
    ok("a model cannot steer the terminal, nor speak as Skein", "owned" not in t.tmux("display", "-p", "-t", "t", "#{pane_title}") and "zebracrossing" in s and not re.search(r"(?m)^\? forged", s), s)
    t.type("/show " + first)
    t.key("Enter", wait=0.3)
    t.type("/1")
    t.key("Enter", wait=0.3)
    ok("a command says what it used", re.search(r"exit 0 · \d+ ms · processor \d+ ms · memory [\d,]+ (kB|MB)", t.screen()), t.screen())
    t.type("/cost " + first)
    t.key("Enter", wait=0.3)
    ok("and a thread adds it up", re.search(r"Commands +1 · \d+ ms of processor time · one process held [\d,]+ (kB|MB)", t.screen()), t.screen())
    for page in ("/cost", "/cost " + first, "/refs " + first, "/show " + first, "/show", "/help", "/list"):
        t.type(page, wait=0.05)
        t.key("Enter", wait=0.2)
        ok(f"{page.split()[0]} shows a page", re.search(r"(?m)^%", t.screen()) and "EXIT" not in t.screen(), t.screen())
    t.key("C-d", wait=0.4)
    ok("leaving", "EXIT 0" in t.screen(), t.screen())
    t.close()
    ok("looking around wrote nothing and asked no model", h.everything() == before and Model.asked == asked, set(h.everything().items()) ^ set(before.items()))

    run = h.run
    code, desk, _ = run("list")
    ok("the threads in the shell, one line each", code == 0 and [l.split()[0] for l in desk.splitlines()] == [first, second, third] and "\x1b" not in desk, desk)
    data = json.loads(run("list", "-j")[1])["threads"]
    ok("and as data", [a["name"] for a in data] == [first, second, third] and data[0]["answer"].strip() == said.strip(), data)
    if shutil.which("zsh"):
        z = Window(h, 100, 24, shell=True)
        z.type(f"PATH={os.path.dirname(SKEIN)}:$PATH PS1='> ' exec zsh -f -i")
        z.key("Enter", wait=0.4)
        z.type(f"fpath=({check.ROOT} $fpath); autoload -Uz compinit; compinit -u -d {h.dir}/zcompdump; clear")
        z.key("Enter", wait=1)
        for typed, whole in (("skein ref", "refresh"), (f"skein show {first[:7]}", first), (f"skein model {first} ", "mock"), ("skein ask -r l", "look"), ("skein role rev", "review"), ("skein ask Look at li", "lib/")):
            z.type(typed)
            z.key("Tab", wait=0)
            ok(f"zsh completes {typed!r}", z.until(re.escape(typed.rsplit(" ", 1)[0] + " " + whole)), z.screen())
            z.key("C-c", wait=0.2)
        z.close()
        os.remove(h.dir + "/zcompdump")
    code, text, err = run("show", first)
    ok("a thread as text: what was asked, done and said", code == 0 and not err and "% Where is step five?" in text and "nl -ba lib/a.rs" in text and "Step 5 is at" in text, text + err)
    ok("and what it cost, and nothing about lines that still say the same", text.rstrip().endswith("Cost: $0") and "Sources worth" not in text, text)
    ok("a beginning is enough for a name", run("show", first[:6])[1] == text)
    ok("on a screen it says the same", "Step 5 is at" in (t := Window(h, args="show " + first, desk=False)).screen() and "EXIT 0" in t.screen(), t.screen())
    t.close()
    ok("following what is over ends at once", run("show", "-f", first)[:2] == (0, text), run("show", "-f", first))
    ok("a hostile text is harmless there too", not re.search(r"[\x00-\x09\x0b-\x1f\x7f]", run("show", second)[1]), repr(run("show", second)[1]))
    ok("the last answer, as it was written", run("show", "-l", first)[1].strip() == said.strip(), run("show", "-l", first))
    code, text, _ = run("show", "-f", third)
    ok("a failure says what goes on, and following it says so in its exit code", code == 1 and "try: skein retry " + third in text, text)
    code, text, _ = run("search", "zebracrossing")
    ok("search in the shell", code == 0 and text == second + ": zebracrossing\n", text)
    for args in (["show", "nobody"], ["show"], ["show", "-x", first]):
        code, out, err = run(*args)
        ok(f"{' '.join(args)}: refused", code == 2 and not out and err.startswith("skein: "), (code, out, err))
    t = Window(h, desk=False)
    t.type("/show " + first)
    t.key("Enter", wait=0.4)
    ok("(what still says the same is not mentioned)", "Step 5 is at" in t.screen() and "has changed" not in t.flat(), t.screen())
    t.close()
    os.rename(h.work + "/lib/a.rs", h.work + "/lib/b.rs")
    t = Window(h, desk=False)
    t.type("/show " + first)
    t.key("Enter", wait=0.4)
    ok("an old answer says itself what is no longer so", "This source has changed since it was cited: lib/a.rs:5. See /refs." in t.flat(), t.screen())
    t.close()
    text = run("show", first)[1]
    ok("a line that is not there any more is named", "Sources worth checking again:\nlib/a.rs:5" in text, text)
    os.rename(h.work + "/lib/b.rs", h.work + "/lib/a.rs")

    # What the application does not open is not called changed.
    os.makedirs(h.work + "/.hidden")
    shutil.copy(h.work + "/lib/a.rs", h.work + "/.hidden/a.rs")
    closed = h.ask("And the hidden one?", replies=[{"command": "nl -ba .hidden/a.rs"}, "It is at .hidden/a.rs:5."])[0]
    t = Window(h, desk=False)
    t.type("/show " + closed)
    t.key("Enter", wait=0.4)
    ok("a file that is only closed to the application is not called changed", "It is at .hidden/a.rs:5" in t.flat() and "has changed" not in t.flat(), t.screen())
    t.close()
    text = run("show", closed)[1]
    ok("and it says that it cannot tell", "Skein does not open this file itself, so it cannot tell" in " ".join(text.split()) and "not here" not in text, text)
    ok("(it is deleted)", run("rm", closed)[0] == 0)
    shutil.rmtree(h.work + "/.hidden")

    # A name opens wherever it stands, if it can only mean one file.
    open(h.work + "/notes.md", "w").write("# Notes\n\nThe fifth step: lib/a.rs:5.\nNo file: lib/none.rs:5.\n")
    os.makedirs(h.work + "/part/src/lib")
    open(h.work + "/part/src/x.md", "w").write("It is at lib/a.rs:5.\n")
    open(h.work + "/part/src/lib/a.rs", "w").write("another\n" * 9)
    os.rename(h.work + "/part/src/lib", h.work + "/part/lib")
    linked = h.ask("Where is it named?", replies=[{"command": "grep -rn 'step_5()' lib"}, "See notes.md:3."])[0]
    moves = ("cd lib; echo lib/a.rs:5", "find lib -name a.rs -execdir echo lib/a.rs:5 ';'", "grep -c 'lib/a.rs:5\\|step' lib/a.rs notes.md", "for i in 1 2 3; do echo lib/a.rs:5; done")
    listed = h.ask("Which file is it?", replies=[{"command": "grep -rl 'step_5()' lib"}, "That one."])[0]
    two = h.ask("Which of the two?", replies=["See part/src/x.md:1."])[0]
    both = h.ask("Who names it?", replies=[{"command": "grep -rn 'fifth\\|step_5()' notes.md lib"}, "Two."])[0]
    plain = h.ask("Nothing?", replies=[{"command": "true"}, "Nothing."])[0]
    moved = [h.ask("And from in there?", replies=[{"command": c}, "The same."])[0] for c in moves]
    t = Window(h, desk=False)
    for x in moved:
        t.type("/show " + x)
        t.key("Enter", wait=0.4)
        t.key("C-o", wait=0.3)
        ok("in an output, what may not be a line of that file is only text", re.search(r"(?m)^  lib/a.rs:\d", t.screen()) and "Enter opens" not in t.screen(), t.screen())
    t.type("/show " + listed)
    t.key("Enter", wait=0.4)
    t.key("C-o", wait=0.3)
    ok("a file that was listed opens", "Enter opens lib/a.rs" in t.flat(), t.screen())
    t.type("/show " + both)
    t.key("Enter", wait=0.4)
    t.key("C-o", wait=0.3)
    ok("a row opens where it comes from, and what its text names is only text", "Enter opens notes.md at 3" in t.flat() and "step: lib/a.rs:5." in t.tmux("capture-pane", "-p", "-e", "-t", "t"), t.screen())
    t.type("/show " + plain)
    t.key("Enter", wait=0.4)
    ok("where there is nothing to open, nothing says so", "Nothing." in t.screen() and "choose what to open" not in t.screen(), t.screen())
    t.type("/show " + linked)
    t.key("Enter", wait=0.4)
    ok("under a printed answer stands how to open what it names", "→ choose what to open" in t.screen(), t.screen())
    t.key("Right", wait=0.3)
    ok("(the answer's own line comes first)", "Enter opens notes.md at 3" in t.flat() and "↑↓ choose" in t.screen(), t.screen())
    t.key("Space", wait=0.2)
    ok("Space turns the page and is not typed", "Enter opens" in t.screen(), t.screen())
    t.key("Enter", wait=0.3)
    ok("the line that was named is chosen", re.search(r"(?m)^› ?.*3  The fifth step", t.screen()), t.screen())
    t.key("Down", wait=0.2)
    ok("a name in a file opens too", "Enter opens lib/a.rs at 5" in t.flat(), t.screen())
    # His own editor: this one notes what it was given, and adds a word to what he writes.
    editor = h.dir + "/editor"
    open(editor, "w").write(f"#!/bin/sh\necho \"$@\" > {h.dir}/given\ncase $1 in (*.md) echo 'and why' >> $1;; esac\n")
    os.chmod(editor, 0o700)
    e = Window(h, 100, 24, env=f"EDITOR={editor}", desk=False)
    given = lambda: open(h.dir + "/given").read().split()
    e.type("/show " + first)
    e.key("Enter", wait=0.4)
    e.type("Tell me")
    e.key("C-g", wait=0.6)
    ok("what he writes comes back from his editor, unsent", re.search(r"(?m)^% Tell me *$", e.screen()) is None and "% Tell meand why" in e.screen() and "Enter sends this" in e.flat(), e.screen())
    ok("and leaves no file behind", given()[0].endswith(".md") and not os.path.exists(given()[0]), given())
    e.key("C-u", wait=0.2)
    e.key("Right", wait=0.4)
    e.key("Enter", wait=0.4)
    line = re.search(r"(?m)^› +(\d+)", e.screen())
    e.key("C-g", wait=0.6)
    ok("a file opens there at its line", line and given() == ["+" + line[1], h.work + "/lib/a.rs"], e.screen() + str(given()))
    ok("and he is where he was", re.search(r"(?m)^› +" + line[1], e.screen()), e.screen())
    e.close()
    os.remove(editor)
    os.remove(h.dir + "/given")
    t.type("why?")
    ok("and what is typed there is about its line", "Enter asks this about notes.md:3" in t.flat(), t.screen())
    t.key("C-u", wait=0.1)
    t.key("Down", wait=0.2)
    ok("(the next line)", "lib/a.rs at 5" not in t.flat(), t.screen())
    t.key("Down", wait=0.2)
    ok("a file that is not there is no link", "Enter opens" not in t.flat(), t.screen())
    t.key("Up", "Enter", wait=0.3)
    ok("Enter goes there", re.search(r"(?m)^› ?.*5  .*step_5", t.screen()), t.screen())
    t.type("/show " + linked)
    t.key("Enter", wait=0.4)
    t.key("Right", wait=0.3)
    t.key("C-o", wait=0.3)
    ok("a name in an output opens where it stands", "ran" in t.screen() and "Enter opens lib/a.rs at 5" in t.flat(), t.screen())
    t.key("Right", wait=0.3)
    ok("and → opens it as Enter does", re.search(r"(?m)^› ?.*5  .*step_5", t.screen()), t.screen())
    t.type("/show " + two)
    t.key("Enter", wait=0.4)
    t.key("Right", wait=0.3)
    t.key("Enter", wait=0.3)
    t.key("Down", wait=0.2)
    ok("a name in a file that fits two files is only text", "It is at lib/a.rs:5" in t.screen() and "Enter opens" not in t.screen(), t.screen())
    t.type("/refs " + linked)
    t.key("Enter", wait=0.3)
    ok("a line of /refs opens too", "Enter opens notes.md at 3" in t.flat(), t.screen())
    t.close()
    ok("(they are deleted too)", all(run("rm", x)[0] == 0 for x in (linked, both, two, listed, plain, *moved)))
    os.remove(h.work + "/notes.md")
    shutil.rmtree(h.work + "/part")
    asked = Model.asked

    # Work that goes on elsewhere while he looks.
    Model.replies[:] = [{"command": "ls lib"}, ("Late, ", "but here.")]
    Model.hold.clear()
    p = h.run("ask", "What takes long?", wait=False)
    while Model.asked < asked + 2:
        time.sleep(0.05)
    fourth = json.loads(run("list", "-j")[1])["threads"][-1]["name"]
    t = Window(h)
    ok("work in another window is seen", re.search(fourth + r"\s+working", t.screen()) and re.search(r"1 at work. As of \d\d:\d\d. Ctrl-L looks again.", t.screen()), t.screen())
    t.key("Enter", wait=0.3)
    ok("and what it has done so far, and is writing", "ls lib" in t.screen() and "Late," in t.screen() and re.search(r"writing .*since \d\d:\d\d", t.screen()) and "nothing is recorded" not in t.screen(), t.screen())
    lock = f"{h.state}/threads/look/{fourth}/writer.lock"
    os.chmod(lock, 0)
    text = " ".join(run("show", fourth)[1].split())
    ok("if it cannot be told whether it goes on, nothing says that it ended", "may still be going on" in text and "Stopped" not in text and "try:" not in text, text)
    ok("nor does the list", re.search(fourth + r" +unknown ", run("list")[1]), run("list")[1])
    os.chmod(lock, 0o600)
    f, g = h.run("show", "-f", fourth, wait=False), h.run("show", "-fl", fourth, wait=False)
    time.sleep(0.5)
    Model.hold.set()
    p.wait(30)
    out = f.communicate(timeout=10)[0]
    ok("show -f in the shell goes on until the work ends", f.returncode == 0 and out == run("show", fourth)[1] and out.count("Late, but here.") == 1, out)
    ok("show -fl waits, and prints the answer once", g.communicate(timeout=10)[0] == "Late, but here.\n" and g.returncode == 0)
    ok("the open conversation goes on by itself", t.until("Late, but here."), t.screen())
    t.key("C-l", wait=0.4)
    s = t.history()
    ok("looking again changes nothing of it, and what was printed stays", s.count("Late, but here.") == 1 and s.count("│ $ ls lib") == 1 and "thinking" not in t.screen(), s)
    t.key("Left", wait=0.3)
    ok("and so does the desk", re.search(fourth + r"\s+finished", t.screen()) and "Nothing is running." in t.screen(), t.screen())
    t.close()

    # Killed in the middle.
    unknown = lambda: int(run("cost")[1].splitlines()[-1].split()[2].replace("-", "0"))
    costs = unknown()
    Model.replies[:] = [("Too ", "late.")]
    Model.hold.clear()
    n = Model.asked
    p = h.run("ask", "What was lost?", wait=False)
    while Model.asked == n:
        time.sleep(0.05)
    # The work and whoever follows it.
    subprocess.run(["pkill", "-9", "-f", "What was lost"])
    p.wait()
    fifth = json.loads(run("list", "-j")[1])["threads"][-1]
    ok("killed: stopped, and what is unknown is named", fifth["state"] == "stopped" and "nothing is recorded about how it ended" in fifth["detail"], fifth)
    ok("skein cost does not call it free either", unknown() == costs + 1, run("cost")[1])
    t = Window(h)
    t.key("Enter", wait=0.4)
    ok("the application shows it, and says what helps", "/retry goes on" in t.flat() and "nothing is recorded" in t.flat(), t.screen())
    t.type("/retry")
    ok("and before he does, that it may cost twice", "sends the last request once more, which may already count" in t.flat(), t.screen())
    t.key("C-u")
    go_on = fifth["go_on"].split()
    Model.replies[:] = ["Found again."]
    Model.hold.set()
    ok("the command it names goes on with it", go_on[0] == "skein" and run(*go_on[1:])[0] == 0, go_on)
    t.key("C-l", wait=0.4)
    s = t.history()
    ok("and the interface follows from there", s.count("Found again.") == 1, s)
    t.close()

    # Killed during a command, then taken up again: what came after is not hidden behind it.
    Model.replies[:] = [{"command": "sleep 20; echo a command long enough to have a page of its own"}]
    n = Model.asked
    p = h.run("ask", "What about the command?", wait=False)
    while Model.asked == n:
        time.sleep(0.05)
    name = json.loads(run("list", "-j")[1])["threads"][-1]["name"]
    events = lambda name: [json.loads(l) for l in run("show", "-j", name)[1].splitlines()]
    while not any(e["event"] == "tool" for e in events(name)):
        time.sleep(0.05)
    subprocess.run(["pkill", "-9", "-f", "What about the command"])
    p.wait()
    Model.replies[:] = ["Went on without it."]
    code, _, err = run("retry", name)
    t = Window(h)
    t.key("Enter", wait=0.4)
    s = t.screen()
    ok("after a lost command the conversation goes on to its end", code == 0 and "outcome unknown" in s and "Went on without it." in s, err + s)

    t.type("/1")
    t.key("Enter", wait=0.3)
    ok("how long it took is unknown too, and not zero", re.search(r"(?m)^  outcome unknown$", t.screen()) and t.screen().startswith("ran"), t.screen())
    t.key("Escape", wait=0.3)

    # Another window goes on with it meanwhile.
    h.ask(name, "And then?", replies=["Newer words."], word="reply")
    t.type("/show")
    t.key("Enter", wait=0.4)
    ok("every page of a conversation is asked for anew, and says when", "Newer words." in t.screen() and re.search(r"last checked \d\d:\d\d", t.screen()), t.screen())
    t.close()

    journal = f"{h.state}/threads/look/{second}/journal.hlog"
    whole = open(journal, "rb").read()
    open(journal, "wb").write(whole[:-7])
    t = Window(h)
    ok("a damaged record is named on the desk", re.search(second + r"\s+damaged", t.screen()) and "1 damaged: " + second in t.screen(), t.screen())
    t.type("/show " + second)
    t.key("Enter", wait=0.3)
    ok("and shown as far as it can be read", "The record is damaged" in t.flat() and "What stands above could still be read" in t.flat(), t.screen())
    t.close()
    open(journal, "wb").write(whole)

    # She stays away, whoever sent her.
    pixels = lambda t: bool(re.search("[▀▄█]", t.screen()))
    t = Window(h, h=40)
    ok("Gossamer sleeps under a desk where nothing runs", pixels(t), t.screen())
    t.type("/goose")
    t.key("Enter", wait=0.3)
    ok("sent away, she goes", not pixels(t), t.screen())
    t.close()
    t = Window(h, h=40)
    ok("and is not here at the next start", not pixels(t), t.screen())
    t.close()
    t = Window(h, h=40)
    t.type("/goose")
    t.key("Enter", wait=0.3)
    ok("called, she comes back", pixels(t), t.screen())
    if sys.platform == "darwin":
        time.sleep(1)
        pid = int(t.tmux("display", "-p", "-t", "t", "#{pane_pid}"))
        pid = int(subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True).stdout.split()[0])
        a = measure.usage(pid)
        time.sleep(10)
        b = measure.usage(pid)
        ok(f"an idle desk is idle: {b[1] - a[1]} wakeups in 10 s, {b[2]:.1f} MB", b[1] - a[1] <= 1 and b[0] - a[0] < 1, (a, b))
    t.close()

    for w, high in [(5, 3), (16, 6), (24, 8), (36, 12), (200, 60)]:
        t = Window(h, w, high)
        t.key("Enter", "Right", "Left", "Left", wait=0.2)
        lines = t.screen().split("\n")
        ok(f"{w}x{high} survives", "EXIT" not in t.screen() and "panick" not in t.history() and max(map(len, lines)) <= w, t.screen())
        t.close()

    acting(h)

    # Without its other half, or with a wrong one.
    alone = tempfile.mkdtemp(prefix="skein-alone-")
    shutil.copy(BIN + "/skein-app", alone)
    r = subprocess.run([alone + "/skein-app", "show", "x"], env=h.env, capture_output=True, text=True)
    ok("the application without skein says what is missing", r.returncode == 2 and "/skein:" in r.stderr, r)
    for what, prints in (("another version", '{"v": 2, "event": "state"}'), ("no data", "hello")):
        open(alone + "/skein", "w").write(f"#!/bin/sh\necho '{prints}'\n")
        os.chmod(alone + "/skein", 0o755)
        r = subprocess.run([alone + "/skein-app", "show", "x"], env=h.env, capture_output=True, text=True)
        ok(f"{what} is refused, not guessed at", r.returncode == 2 and not r.stdout, r)
    stands = lambda r: json.dumps({"v": 1, "thread": "0" * 32, "event": "state", **r}) + "\n"
    row = {"name": "x", "role": "look", "state": "finished", "detail": None, "asked": "q", "answer": "a", "began_unix_ms": 1, "changed_unix_ms": 1, "go_on": None, "needs": None, "folder": None, "resend": False, "records": 1, "id": "", "away": False, "new_provider": None, "new_price": None, "waiting": [], "effort_used": None, "context_measured": None, "context_estimated": 0, "context_limit": None}
    for gone in ("name", "role", "state", "asked", "changed_unix_ms", "go_on", "id", "away", "new_provider", "effort_used", "context_measured", "context_limit"):
        part = {k: v for k, v in row.items() if k != gone}
        open(alone + "/skein", "w").write("#!/bin/sh\necho '" + stands(part).strip() + "'\n")
        r = subprocess.run([alone + "/skein-app", "show", "x"], env=h.env, capture_output=True, text=True)
        ok(f"an assignment without {gone} is refused", r.returncode == 2 and gone in r.stderr and not r.stdout, r)
    json.dump({"skein_list": 1, "threads": [row]}, open(alone + "/desk", "w"))
    open(alone + "/x", "w").write(check.told([{"kind": "open"}, {"kind": "say", "text": "q"}]))
    open(alone + "/skein", "w").write(f"#!/bin/sh\n[ $1 = list ] && exec cat {alone}/desk\nexec cat {alone}/$3\n")
    r = subprocess.run([alone + "/skein-app", "show", "x"], env=h.env, capture_output=True, text=True)
    ok("a conversation that does not say how it stands is refused", r.returncode == 2 and "another version" in r.stderr and not r.stdout, r)

    # Records as odd as a journal can hold: a plan and a paid route, a time far ahead, sums too large.
    model = lambda i, api: {"kind": "intent", "id": i, "effect": {"effect": "model", "api": api, "base_url": "http://x", "params": {"model": "m"}}}
    done = lambda i, bill, ms=5: {"kind": "receipt", "id": i, "duration_ms": ms, "outcome": {"outcome": "model", "status": "completed", "text": f"answer {i}", "tool_calls": [], "billing": bill}}
    say = lambda t: {"kind": "say", "text": t}
    odd = {
        "mixed": [say("q"), model("a", "responses"), done("a", {"status": "not_metered"}), say("r"), model("b", "chat"), {"event": "lost", "id": "b", "cost": {"kind": "unknown"}}, {"event": "stopped", "reason": "broke_off", "why": "x"}],
        "ahead": [say("q"), model("a", "chat"), done("a", {"status": "settled", "cost_picos": 2**63}, 2**63), say("r"), model("b", "chat"), done("b", {"status": "settled", "cost_picos": 2**63}, 2**63)],
        "guess": [say("q"), model("a", "chat"), done("a", {"status": "settled", "cost_picos": 2**63}, 1500)] + [x for i in "bcd" for x in (say(i), model(i, "chat"), done(i, {"status": "unknown", "reason": "x"}, 1500))],
        "quick": [say("q"), {"kind": "intent", "id": "t", "effect": {"effect": "tool", "function": {"name": "exec", "arguments": json.dumps({"command": "ls"})}}}, {"kind": "receipt", "id": "t", "duration_ms": 0, "outcome": {"outcome": "tool", "ran": True, "error": None, "content": json.dumps({"exit_code": 0, "output": "x"})}}, model("a", "chat"), done("a", {"status": "unknown", "reason": "x"})],
        "used": [say("q")] + [x for i, u, ok in (("k", {"user_us": 1500000, "system_us": 500000, "peak_rss_bytes": 90000000}, True), ("l", None, True), ("n", {"user_us": 1000000, "system_us": 0}, True), ("o", None, False)) for x in ({"event": "tool", "id": i, "name": "exec", "argument": i}, {"event": "tool_end", "id": i, "ms": 5 if ok else 0, "ok": ok, "end": "exit 0" if ok else "refused", "output": "", "omitted_bytes": 0, "used": u})] + [model("a", "chat"), done("a", {"status": "unknown", "reason": "x"})],
        "later": [say("laterword"), model("a", "chat"), done("a", {"status": "unknown", "reason": "x"})],
    }
    rows = [{**row, "name": n, "began_unix_ms": i + 1} for i, n in enumerate(odd)]
    json.dump({"skein_list": 1, "threads": rows}, open(alone + "/desk", "w"))
    for r, (n, records) in zip(rows, odd.items()):
        open(f"{alone}/{n}", "w").write(check.told([{"kind": "open"}] + records) + stands(r))
    open(alone + "/skein", "w").write(f"#!/bin/sh\n[ $1 = list ] && exec cat {alone}/desk\nexec cat {alone}/$3\n")
    app = lambda *a: subprocess.run([alone + "/skein-app", *a], env=h.env, capture_output=True, text=True)
    cost = lambda n: app("show", n).stdout.rstrip().splitlines()[-1]
    ok("a lost request on a paid route is unknown, whatever a plan did before", cost("mixed") == "Cost: 1 request at unknown cost + 1 request on your plan", cost("mixed"))
    ok("a time far ahead hides nothing, there or elsewhere", "answer b" in app("show", "ahead").stdout and "laterword" in app("show", "later").stdout, app("show", "later"))
    ok("nor does it invent how long something took", app("show", "ahead").stdout.count("2562047788015 h") == 2, app("show", "ahead").stdout)
    ok("sums too large do not wrap round to small ones", "$18446744.07" in cost("ahead"), cost("ahead"))
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.6)
    t.type("/show quick")
    t.key("Enter", wait=0.4)
    t.type("/1")
    t.key("Enter", wait=0.4)
    ok("a recorded zero is shown as one", "exit 0 · 0 ms" in t.screen(), t.screen())
    ok("and what nobody recorded is not", "processor" not in t.screen(), t.screen())
    t.type("/cost used")
    t.key("Enter", wait=0.4)
    ok("a sum says what is missing from it, and a refused command is none", "3 · at least 3.0 s of processor time, as it is not known for 1 · one process held 90 MB" in t.flat(), t.screen())
    t.close()

    # A slow reading for a search ends after a newer one of the same conversation.
    old, new = {**row, "name": "x"}, {**row, "name": "x", "answer": "NEWER", "changed_unix_ms": 2}
    talk = lambda *r: check.told([{"kind": "open"}, say("q"), model("a", "chat"), done("a", {"status": "unknown", "reason": "x"}), *r])
    more = [say("r"), model("b", "chat"), {**done("b", {"status": "unknown", "reason": "x"}), "outcome": {"outcome": "model", "status": "completed", "text": "NEWER", "tool_calls": [], "billing": {"status": "unknown", "reason": "x"}}}]
    json.dump({"skein_list": 1, "threads": [old]}, open(alone + "/desk", "w"))
    open(alone + "/old", "w").write(talk() + stands(old))
    open(alone + "/new", "w").write(talk(*more) + stands(new))
    open(alone + "/skein", "w").write(f"#!/bin/sh\ncd {alone}\n[ $1 = list ] && exec cat desk\n[ $1 = model -o $1 = role ] && exit 1\nmkdir once 2>/dev/null && {{ sleep 1.5; exec cat old; }}\nexec cat new\n")
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.5)
    t.type("/search q")
    t.key("C-u")
    t.type("/show x")
    t.key("Enter", wait=2)
    t.key("C-l", wait=0.4)
    ok("an older reading does not replace a newer one, nor print it twice", t.history().count("NEWER") == 1, t.history())
    t.close()
    # The same, but the older reading failed.
    os.rmdir(alone + "/once")
    open(alone + "/skein", "w").write(f"#!/bin/sh\ncd {alone}\n[ $1 = list ] && exec cat desk\n[ $1 = model -o $1 = role ] && exit 1\nmkdir once 2>/dev/null && {{ sleep 1.5; exit 1; }}\nexec cat new\n")
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.5)
    t.type("/search q")
    t.key("C-u")
    t.type("/show x")
    t.key("Enter", wait=2)
    t.type("/search q")
    ok("a failure that is out of date is forgotten", t.until("Enter opens", 3) and "not every thread" not in t.flat(), t.screen())
    t.close()
    shutil.rmtree(alone)
    shutil.rmtree(h.dir)


def roles(url):
    """A role is chosen, looked at and written without leaving."""
    h = Home(url)
    os.makedirs(h.work + "/.skein/roles")
    open(h.work + "/.skein/roles/notes.md", "w").write("# Writes the notes\n\nAs CHANGES.md does.\n")
    his = h.dir + "/.config/skein/roles/"
    json.dump({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}}, open(his + "edit.json", "w"))
    t = Window(h, 110, 44, desk=False, env="EDITOR='sh -c \"echo Added. >> \\$0\"'")
    t.until("What shall we do")
    t.type("/role", wait=0.4)
    s = " ".join(t.screen().split())
    ok("the roles say what they are for, what they reach and whose they are", "can read this folder · mock · like look, from this project · “Writes the notes”" in s and "Looks for faults in a change" in s and "comes with Skein" in s, t.screen())
    t.type(" rev", wait=0.3)
    t.key("Right", wait=0.4)
    s = t.screen()
    ok("→ shows all that one can do, before it is used", all(w in s for w in ("The role review", "can read ~/work", "without a network", "ends after 20 requests", "The model is told", "Ctrl-G write it")), s)
    for w, wide in ((40, 12), (160, 50), (110, 44)):
        t.size(w, wide)
        ok(f"and at {w} columns", "The role review" in t.screen() and "Enter begins" in t.flat(), t.screen())
    t.key("Enter", wait=0.4)
    ok("Enter takes it for the next thread, and the line below says so", "role review" in t.flat() and "What shall we do" in t.screen(), t.screen())
    n = Model.asked
    Model.replies[:] = ["No fault found."]
    t.type("Is it right?")
    t.key("Enter")
    t.until("No fault found")
    system = Model.bodies[-1]["messages"][0]["content"]
    ok("the model is told what the page showed", Model.asked == n + 1 and "Find what is wrong with a change" in system and "# Looks for" not in system, system)
    # From inside a thread, it is about a copy of that one.
    t.type("/role notes", wait=0.4)
    t.key("Right", wait=0.4)
    ok("in a thread it offers a copy", "Enter goes on in a copy" in t.flat(), t.screen())
    t.key("Left", wait=0.3)
    ok("← goes back to the thread", "Say something to" in t.screen(), t.screen())
    t.key("Left", wait=0.4)
    t.type("/role mine", wait=0.3)
    ok("one that is not there can be written", "Ctrl-G writes one" in t.flat(), t.screen())
    t.key("C-g", wait=0.8)
    ok("he writes it in his editor and sees what became of it", t.until("The role mine") and "Added." in t.screen() and os.path.exists(his + "mine.md"), t.screen())
    t.key("C-g", wait=0.8)
    ok("and changes it there again", open(his + "mine.md").read().count("Added.") == 2 and t.screen().count("Added.") == 2, t.screen())
    open(his + "mine.json", "w").write('{"like": "nobody"}')
    t.key("C-g", wait=0.8)
    ok("what is wrong with it is said at once", "you have no such role" in t.flat(), t.screen())
    # Two whose names begin alike: the page takes the one it shows.
    shutil.copy(his + "edit.json", his + "look-write.json")
    t.key("Escape", "Escape", wait=0.3)
    t.type("/list")
    t.key("Enter", wait=0.4)
    t.type("/role review")
    t.key("Enter", wait=0.4)
    t.type("/role", wait=0.4)
    for _ in range(12):
        if any(l.replace("›", "").split()[:1] == ["look"] for l in t.screen().split("\n") if "›" in l):
            break
        t.key("Up", wait=0.15)
    t.key("Right", wait=0.4)
    shown = t.screen()
    t.key("Enter", wait=0.4)
    ok("Enter on a page takes the role it shows, and not one whose name begins like it", "The role look" in shown and "look-write" not in t.flat() and "role review" not in t.flat(), shown + t.screen())
    # A role he chose somewhere else is not the one a project here calls the same.
    t.type("/role review", wait=0.3)
    t.key("Enter", wait=0.4)
    ok("one that comes with Skein is still chosen the next time", "role review" in t.flat(), t.screen())
    t.close()
    json.dump({"like": "edit"}, open(h.work + "/.skein/roles/review.json", "w"))
    t = Window(h, 110, 44, desk=False)
    t.until("Say something to") or t.until("What shall we do")
    t.type("/list")
    t.key("Enter", wait=0.4)
    ok("but not where a project has another one by that name", "role review" not in t.flat(), t.screen())
    t.close()
    shutil.rmtree(h.dir)


def widening(url):
    """The window changes while an answer is being written."""
    words = [f"w{n:03}" for n in range(400)]
    text = "\n\n".join(" ".join(words[i:i + 40]) for i in range(0, 400, 40)) + "\n\n"
    half = text.index("w200")
    for a, b in [(50, 100), (100, 50), (100, 180), (200, 60)]:
        h = Home(url)
        Model.hold.clear()
        Model.replies[:] = [(text[:half], text[half:])]
        t = Window(h, a, 30, desk=False)
        t.type("Count.")
        t.key("Enter")
        t.until("w199")
        t.size(b, 30)
        Model.hold.set()
        t.until("● ")
        # Joined, where the terminal itself has broken a row.
        seen = t.tmux("capture-pane", "-p", "-J", "-S", "-", "-t", "t")
        wrong = [w for w in words if seen.count(w) != 1]
        ok(f"every word of it stands there once, from {a} to {b} columns", not wrong, wrong)
        t.close()
        shutil.rmtree(h.dir)


def elsewhere(url):
    """Work goes on while he reads something else, and says at the edge when it ended."""
    h = Home(url)
    h.ask("-n", "old", "What was that?", replies=["An old answer."])
    Model.hold.clear()
    Model.replies[:] = [("Slow", ", but done.")]
    t = Window(h, 100, 30, desk=False)
    title = lambda: t.tmux("display", "-p", "-t", "t", "#{pane_title}").strip()
    t.type("Take your time")
    t.key("Enter")
    t.until("Slow")
    slow = re.search(r"Say something to ([\w-]+)", t.screen())[1]
    ok("a tab says what is at work in it", title() == f"skein: {slow} at work", title())
    t.type("/show old")
    t.key("Enter")
    ok("while it goes on he reads something else, and nothing is said", t.until("Say something to old") and "Ctrl-N" not in t.screen(), t.screen())
    t.type("/stop")
    ok("/stop is not offered where nothing works", t.until("old is not at work: it finished."), t.screen())
    t.key("C-u")
    Model.hold.set()
    ok("when it has ended, the edge says so", t.until(f"Ctrl-N {slow} finished"), t.screen())
    ok("and so does the tab", title() == f"skein: {slow} finished", title())
    t.key("C-n")
    ok("Ctrl-N goes there, and then it is no news any more", t.until("Slow, but done") and f"Say something to {slow}" in t.screen() and "Ctrl-N" not in t.screen(), t.screen())
    # What he stops himself is no news, and neither is what the list has shown.
    Model.hold.clear()
    Model.replies[:] = [("Again", " done.")]
    t.type("Once more")
    t.key("Enter")
    t.until("Again")
    t.key("Left")
    t.until("What shall we do")
    t.type(f"/stop {slow}")
    t.key("Enter", wait=1)
    ok("what he stops himself is no news", "Ctrl-N" not in t.screen(), t.screen())
    # While he reads one that is at work, he does something to another. The one he reads goes on being followed.
    Model.replies[:] = [("One", " end."), ("Two", " end.")]
    for word, text in (("One", "First of two"), ("Two", "Second of two")):
        t.type(text)
        t.key("Enter")
        t.until(rf"(?m)^  {word}")
        if word == "One":
            first = re.search(r"Say something to ([\w-]+)", t.screen())[1]
            t.key("Left", wait=0.5)
    t.type(f"/stop {first}")
    t.key("Enter", wait=1)
    Model.hold.set()
    ok("what he does to another thread leaves the open one followed", t.until("Two end.") and "Ctrl-N" not in t.screen(), t.screen())
    # Also where that comes to nothing.
    Model.hold.clear()
    Model.replies[:] = [("Kept", " end.")]
    t.type("Go on once more")
    t.key("Enter")
    t.until("Kept")
    t.type("/undo old")
    t.key("Enter")
    said = t.until("no change of this thread is left to undo")
    t.key("C-u")
    Model.hold.set()
    ok("and so does what fails there", said and t.until("Kept end.") and "Ctrl-N" not in t.screen(), t.screen())
    # What was news is none any more once the list has been looked at again.
    Model.hold.clear()
    Model.replies[:] = [("Third", " end."), "Later."]
    t.type("And a third")
    t.key("Enter")
    t.until("Third")
    third = re.search(r"Say something to ([\w-]+)", t.screen())[1]
    t.type("/show old")
    t.key("Enter")
    t.until("Say something to old")
    Model.hold.set()
    t.until(f"Ctrl-N {third} finished")
    h.run("reply", "-d", third, "Go on")
    t.type("/list")
    t.key("Enter", wait=1)
    ok("the list tells it, and the edge doesn't any more", "Good" in t.screen() and "Ctrl-N" not in t.screen(), t.screen())
    Model.hold.set()
    t.close()
    time.sleep(0.3)
    left = subprocess.run(["pgrep", "-f", f"show -fj {slow}"], capture_output=True, text=True).stdout
    ok("nobody goes on listening when he has left", not left, left)
    shutil.rmtree(h.dir)


def helping(url):
    """A model that sends others, and what he sees of them while they work and after."""
    h = Home(url)
    other = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=other.serve_forever, daemon=True).start()
    json.dump({"base_url": f"http://127.0.0.1:{other.server_port}/v1", "model": "small-mock", "billing": "local", "stream": True, "efforts": ["low", "high"], "good_for": "looking things up"}, open(h.dir + "/.config/skein/routes/small.json", "w"))
    json.dump({"routes": ["mock", "small"], "system_prompt": "Be brief.", "view": {"read": ["."]}}, open(h.dir + "/.config/skein/roles/look.json", "w"))
    open(h.work + "/lib/a.rs", "w").write("".join(f"fn step_{n}() {{}}\n" for n in range(1, 31)))
    Model.hold.clear()
    Model.to = {
        "Find step five.": [{"command": "grep -n step_5 lib/a.rs"}, ("It is ", "at `lib/a.rs:5`, says quaggafinch.")],
        "Count the steps.": [("Thirty", ", I think.")],
        "Read the moon.": ["FAIL"],
    }
    sent = [{"name": "finder", "task": "Find step five.", "model": "small", "effort": "low"}, {"name": "counter", "task": "Count the steps."}, {"name": "moon", "task": "Read the moon."}]
    Model.replies[:] = [{"helpers": sent}, "Step five is at `lib/a.rs:5`, and the moon cannot be read."]
    Model.to["Wait for me."] = [("Waiting", " no more.")]
    h.run("ask", "-d", "-n", "old", "Wait for me.")
    t = Window(h, 100, 40, desk=False)
    t.type("Where is step five, and how many are there?")
    t.key("Enter")
    ok("each helper has a row while it works", t.until(r"finder +writing +small-mock.*\n.*counter +writing +mock.*\n.*moon +failed") and "waiting for 2 helpers" in t.screen(), t.screen())
    # Whoever only glances is told where one failed, in every form of the list, and not as a failure of the thread.
    for w, high in ((151, 44), (80, 24), (50, 30), (60, 14), (40, 20)):
        g = Window(h, w, high, desk=False)
        said = g.until("What shall we do") and re.search(r"2 at work\. 1 helper failed in [\w-]+\.", g.flat())
        g.type("/list")
        g.key("Enter", wait=0.4)
        ok("in a low window it stands above the list too", high > 15 or "2 working · 1 helper failed" in g.flat(), g.screen())
        ok(f"at {w} columns, the start and the list say that a helper failed", said and "1 failed:" not in g.flat() and re.search(r"working.* 1 helper failed|3 helpers, 1 failed, 2 at work", g.flat()), g.screen())
        g.close()
    first = t.tmux("display", "-p", "-t", "t", "#{window_width} #{window_height}").split()
    # Not so narrow that tmux wraps them: it then moves as many rows out of reach, however empty the window is.
    for w, high in ((200, 58), (130, 18), (90, 34), tuple(map(int, first))):
        t.size(w, high)
        rows = [len(re.findall(rf"(?m)^\W*{n} +(?:writing|failed)", t.screen())) for n in ("finder", "counter", "moon")]
        ok(f"at {w} columns, each still has one", rows == [1, 1, 1] and "waiting for 2 helpers" in t.flat(), t.screen())
    here = int(re.search(r":(\d+)", url)[1])
    ok("each at its own provider, with its own model and effort", {w for w in Model.where if w[1] == "small-mock"} == {(other.server_port, "small-mock", "low")} and (here, "mock", None) in Model.where and other.server_port != here, Model.where)
    show(t, "live")
    t.type("/helpers")
    t.key("Enter", wait=0.3)
    s = t.screen()
    ok("/helpers says what each was told and how it stands", "Count the steps." in s and s.count("moon  ") == 1 and re.search(r"finder  working", s) and re.search(r"moon  failed", s), s)
    show(t, "page")
    t.key("Enter", wait=0.4)
    s = t.screen()
    ok("Enter opens one, with what it did and is writing", "> Find step five." in s and "grep -n step_5" in s and "It is" in s, s)
    show(t, "one")
    t.key("Left", "Left", wait=0.4)
    ok("← leads back to the one that sent it, which is still followed", "waiting for 2 helpers" in t.screen(), t.screen())
    t.type("/stop counter")
    ok("one can be stopped alone", "Enter, or Ctrl-C again, stops" in t.flat(), t.screen())
    t.key("Enter")
    ok("and the others go on", t.until(r"counter +stopped") and "waiting for 1 helper" in t.screen(), t.screen())
    # He looks into the one that goes on, and does something to another from there.
    t.type("/helpers")
    t.key("Enter", wait=0.3)
    t.key("Enter", wait=0.4)
    t.type("/stop old")
    t.key("Enter", wait=0.8)
    Model.hold.set()
    ok("a helper that is open is followed to its end, whatever he does to another", t.until("says quaggafinch"), t.screen())
    t.key("C-u")
    t.key("Left", "Left", wait=0.4)
    ok("the answer comes when the last one is done", t.until("the moon cannot be read"), t.screen())
    time.sleep(0.5)
    ok("the end of a helper he looked into is no news from elsewhere", "Ctrl-N" not in t.screen(), t.screen())
    g = Window(h, 80, 24, desk=False)
    ok("once the thread has gone on, the glance is quiet again", g.until("What shall we do") and "helper failed" not in g.flat(), g.screen())
    g.close()
    s = t.history()
    ok("what came of each stays in the record", re.search(r"sent +3 helpers", s) and re.search(r"● finder +small-mock · 2 requests", s) and re.search(r"– counter +stopped: the user stopped it", s) and re.search(r"× moon +failed: ", s), s)
    show(t, "done")
    t.key("Right", wait=0.3)
    for _ in range(8):
        if re.search(r"Enter opens [\w-]+/finder", t.screen()):
            break
        t.key("Up", wait=0.05)
    show(t, "turn")
    t.key("Enter", wait=0.4)
    ok("and its name leads to it", "says quaggafinch" in t.screen() and "Say something to finder" in t.screen(), t.screen())
    Model.to["Find step five."].append("Sure.")
    t.type("Are you sure?")
    t.key("Enter")
    ok("he can go on with a helper himself", t.until(r"% Are you sure\?") and t.until(r"  Sure\."), t.screen())
    ok("and it still cannot send anybody", "delegate" not in json.dumps(Model.bodies[-1]["tools"]), Model.bodies[-1]["tools"])
    t.key("Escape")
    t.type("/list")
    t.key("Enter", wait=0.4)
    ok("the list has the one that he asked, and says that it had helpers", "3 helpers" in t.screen() and "/finder" not in t.screen(), t.screen())
    show(t, "list")
    t.type("/search quaggafinch")
    ok("what a helper said is found", t.until(r"Enter opens [\w-]+/finder", 5), t.screen())
    t.key("C-u")
    # Those he sends himself: the model that answers has no say in it.
    t.key("Escape", wait=0.2)
    t.type("/with ")
    ok("/with shows whom he can name", re.search(r"mock .*\n.*\n +small", t.screen()) and "a comma adds another" in t.flat(), t.screen())
    show(t, "with")
    t.type("sm")
    t.key("Tab", wait=0.2)
    t.type(",moc")
    t.key("Tab", wait=0.2)
    ok("Tab completes one after the other", "/with small,mock" in t.screen(), t.screen())
    t.type(" What is new?")
    ok("and it says what Enter does", re.search(r"Enter starts new, which asks small and mock first|Enter asks small and mock first, and then", t.flat()), t.screen())
    Model.to = {"What is new?": ["The roof.", "The door."]}
    Model.replies[:] = ["The roof and the door."]
    t.key("Enter")
    ok("their answers are there before it is asked", t.until(r"The roof and the door\."), t.screen())
    ok("and /with, too, asks two providers", sorted(p for p, *_ in Model.where[-3:]) == sorted([here, here, other.server_port]), Model.where[-3:])
    asked = Model.bodies[-1]["messages"][-1]["content"]
    ok("and it reads them with his question", all(w in asked for w in ("What is new?", '<helper name="small">', '<helper name="mock">', "The roof.", "The door.")), asked)
    ok("he sees whom he sent, and not what Skein adds for the model", re.search(r"sent +2 helpers", t.screen()) and "from Skein" not in t.screen(), t.screen())
    show(t, "with-done")
    t.close()
    Model.to = {}
    lead = next(n for n in os.listdir(h.state + "/threads/look") if n.startswith("step-five"))
    # Two that cost something, looked at by somebody who was not there.
    json.dump({"base_url": url, "model": "paid-mock", "billing": "metered", "stream": True}, open(h.dir + "/.config/skein/routes/paid.json", "w"))
    json.dump({"routes": ["mock", "paid"], "helpers": ["paid"], "view": {"read": ["."]}}, open(h.dir + "/.config/skein/roles/paid.json", "w"))
    Model.cost = 0.25
    out = h.ask("-r", "paid", "-n", "dear", "Send two.", replies=[{"helpers": [{"name": n, "task": f"Look at {n}.", "model": "paid"} for n in ("one", "two")]}, "One.", "Two.", "Both are done."])
    del Model.cost
    ok("what helpers cost is in the shell's sum", out[1] == 0 and "this thread cost $0.50" in out[3], out)
    ok("also afterwards", h.run("show", "dear")[1].rstrip().endswith("Cost: $0.50, with its helpers"), h.run("show", "dear"))
    t = Window(h, 100, 34)
    t.type("/show dear")
    t.key("Enter", wait=0.4)
    ok("and in the application's, whoever looks first", re.search(r"on this computer +\$0\.50", t.screen()), t.screen())
    t.type("/helpers")
    t.key("Enter", wait=0.3)
    ok("for each of them", len(re.findall(r"paid-mock · \$0\.25", t.screen())) == 2, t.screen())
    t.type("/cost dear")
    t.key("Enter", wait=0.3)
    ok("and exactly", "$0.500000000 for 4 requests" in t.flat() and "Of that, helpers $0.50" in t.flat(), t.screen())
    t.close()
    # One on the web. The name cannot exist, so nothing is reached.
    json.dump({"routes": ["mock"], "web": True, "view": {"read": ["."]}}, open(h.dir + "/.config/skein/roles/far.json", "w"))
    out = h.ask("-r", "far", "-n", "far", "Look at https://nobody.invalid/x.", replies=[{"helpers": [{"name": "page", "task": "Read it.", "web": True}]}, {"number": 1}, "There is no such site.", "Nobody is there."])
    ok("a helper on the web says where it went and what came of it", out[1] == 0 and "https://nobody.invalid/x" in h.run("show", "far/page")[1] and "was not found" in h.run("show", "far/page")[1], (out, h.run("show", "far/page")))
    # One that searches. The key file is not there, so nothing is sent.
    os.makedirs(h.dir + "/.config/skein/search", exist_ok=True)
    json.dump({"service": "parallel", "url": "https://eu.parallel.ai/v1/search", "mode": "fast", "credential_file": h.dir + "/none.key", "price_usd": "0.001", "checked_on": "2026-12-26"}, open(h.dir + "/.config/skein/search/parallel.json", "w"))
    json.dump({"routes": ["mock"], "search": "parallel", "view": {"read": ["."]}}, open(h.dir + "/.config/skein/roles/seek.json", "w"))
    out = h.ask("-r", "seek", "-n", "seek", "Who made the goose?", replies=[{"helpers": [{"name": "who", "task": "Find it.", "search": True}]}, {"queries": ["goose maker", "goose origin"]}, "I could not search.", "Nobody knows."])
    shown = h.run("show", "seek/who")[1]
    ok("a helper that searches says for what, with whom, and why it came to nothing", out[1] == 0 and "goose maker · goose origin" in shown and "eu.parallel.ai, fast" in shown and "nothing was sent" in shown, (out, shown))
    t = Window(h, 100, 34)
    t.type("/show far/page")
    t.key("Enter", wait=0.4)
    ok("so does the application, and that it sees no files", re.search(r"opened +https://nobody\.invalid/x", t.screen()) and "reads public pages, none of your files" in t.flat(), t.screen())
    t.type("/show seek/who")
    t.key("Enter", wait=0.4)
    ok("and one that searches", "searched goose maker · goose origin" in t.flat() and "searches with Parallel" in t.flat(), t.screen())
    t.close()
    rows = h.run("list", lead)[1].splitlines()
    ok("in the shell they are listed with it", rows[0].split()[0] == lead and {r.split()[0] for r in rows[1:]} == {f"{lead}/{n}" for n in ("counter", "finder", "moon")}, rows)
    if shutil.which("zsh"):
        z = Window(h, 110, 20, shell=True)
        z.type(f"PATH={BIN}:$PATH PS1='> ' exec zsh -f -i")
        z.key("Enter", wait=0.4)
        z.type(f"fpath=({check.ROOT} $fpath); autoload -Uz compinit; compinit -u -d {h.dir}/zcompdump; clear")
        z.key("Enter", wait=1)
        z.type(f"skein show {lead}/f")
        z.key("Tab", wait=0)
        ok("and completed", z.until(f"skein show {lead}/finder"), z.screen())
        z.close()


def show(t, name):
    """For looking at it: with SHOW=1 the screens are printed."""
    if os.environ.get("SHOW"):
        print(f"----- {name}\n{t.screen()}\n-----")


def typing(url):
    """The line, by the keys a shell has taught; and what a role may do that sets no limits."""
    h = Home(url)
    r = h.ask("Look around.", replies=[{"command": "ls"}, {"command": "ls lib"}, {"command": "ls -a"}, "Three."])
    ok("a role without limits can run more than one command", r[1] == 0 and "Three." in r[2], r)
    t = Window(h, desk=False)
    t.until("What shall we do")

    def line():
        """The line with the cursor in it."""
        x, y = map(int, t.tmux("display-message", "-p", "-t", "t", "#{cursor_x} #{cursor_y}").split())
        row = t.screen().splitlines()[y].ljust(x)
        return (row[:x] + "|" + row[x:]).rstrip()

    def then(keys, want):
        t.key(*keys.split())
        ok(f"{keys}: {want}", line() == want, line())

    t.type("one two src/app.rs")
    then("M-b M-b", "% one two src/|app.rs")
    then("C-Left M-Left", "% one |two src/app.rs")
    then("C-Right M-f", "% one two src|/app.rs")
    then("C-k", "% one two src|")
    then("C-y", "% one two src/app.rs|")
    then("C-w C-w", "% one |")
    then("C-y", "% one two src/app.rs|")
    then("M-BSpace M-BSpace C-a", "% |one two src/")
    then("M-d M-d C-e C-y", "%  src/one two|")
    then("C-a C-d", "% |src/one two")
    t.close()
    shutil.rmtree(h.dir)


def beginning(url):
    """The first minute: nothing is set up, and a Claude Code is installed that must not be started."""
    h = Home(url)
    conf = h.dir + "/.config/skein"
    shutil.rmtree(conf)
    os.makedirs(h.dir + "/.local/bin")
    open(h.dir + "/.local/bin/claude", "w").close()
    h.env = {**h.env, "PATH": h.dir + "/.local/bin:" + h.env["PATH"]}
    file = conf + "/routes/sonnet.json"

    def answer(t, word):
        t.type(word)
        t.key("Enter", wait=0.2)

    t = Window(h, desk=False)
    t.until("write them now")
    answer(t, "n")
    ok("without settings he can look around, and is told what is missing", t.until("What shall we do") and "Skein cannot ask yet" in t.flat() and "~/.config/skein/roles/look.json is" in t.flat() and "Nothing needs you" not in t.flat() and not os.path.exists(conf), t.screen())
    ok("what helps stands below", "cannot ask yet: skein config in the shell, then Enter here" in t.flat(), t.screen())
    t.type("/role")
    ok("and it does not look for a role where there are none", "There are no roles yet: skein config" in t.flat(), t.screen())
    t.key("C-u")
    t.type("/model")
    ok("nor for a thread, to choose a model", "Open a thread first" not in t.flat() and "% /model there is no role" in t.flat(), t.screen())
    t.key("C-u")
    t.type("Is it repaired?")
    t.key("Enter", wait=0.6)
    ok("what cannot be asked stays where it was typed", "% Is it repaired?" in t.flat(), t.screen())
    # Meanwhile, in another window.
    for d in ("roles", "routes"):
        os.makedirs(f"{conf}/{d}")
    json.dump({"base_url": url, "model": "mock", "billing": "local", "stream": True}, open(conf + "/routes/mock.json", "w"))
    json.dump({"routes": ["mock"]}, open(conf + "/roles/look.json", "w"))
    Model.replies[:] = ["It is."]
    t.key("Enter", wait=0.6)
    ok("repaired elsewhere, it is told what counts now", "Enter again sends it" in t.flat() and "cannot ask" not in t.flat(), t.screen())
    t.key("Enter")
    ok("and then it goes, without beginning anew", t.until("It is\\."), t.screen())
    t.close()
    # The plan is confirmed, and only the sign-in is missing.
    json.dump({"base_url": "https://api.openai.com/v1", "model": "x", "billing": "subscription", "stream": True, "credential_file": conf + "/chatgpt.json", "credits_blocked_on": "2026-12-24"}, open(conf + "/routes/mock.json", "w"))
    t = Window(h, desk=False)
    ok("without a sign-in it does not promise a new thread", t.until("cannot ask yet: skein login chatgpt in the shell") and "a new thread in" not in t.flat(), t.screen())
    t.close()
    # One wrong letter in a file he wrote. `skein config` would leave that file alone.
    json.dump({"base_url": url, "model": "mock", "billing": "local", "streem": True}, open(conf + "/routes/mock.json", "w"))
    t = Window(h, desk=False)
    ok("a mistake in a file is said in a line, with what was probably meant", t.until("Skein cannot ask yet") and 'there is no setting "streem"; perhaps it is "stream"' in t.flat() and "?." not in t.flat() and "Nothing needs you" not in t.flat() and "cannot ask yet: correct that file, then Enter here" in t.flat(), t.screen())
    t.close()
    shutil.rmtree(conf)
    shutil.rmtree(h.state)

    t = Window(h, desk=False)
    t.until("write them now")
    answer(t, "y")
    ok("it asks what only he can know", t.until("Is extra usage off") and "claude.ai/settings/usage" in t.screen() and "credit purchases" not in t.screen(), t.screen())
    answer(t, "")
    ok("without a plain yes the plan stays unused", t.until("What shall we do") and "stay unused" in t.flat() and "Or sign in with: skein login chatgpt." in t.flat() and "credits_blocked_on" not in t.flat() and "nobody has confirmed yet" in t.flat().lower() and "YYYY-MM-DD" in open(file).read(), t.screen())
    t.close()

    # It is a link into a folder of his, with words of his own where the day belongs.
    os.rename(file, h.dir + "/mine.json")
    os.symlink(h.dir + "/mine.json", file)
    os.chmod(h.dir + "/mine.json", 0o644)
    before = open(file).read().replace("YYYY-MM-DD, the day you saw that extra usage or credits are off", "the day, as YYYY-MM-DD")
    open(file, "w").write(before)
    t = Window(h, shell=True)
    t.type(f"sleep 1; {SKEIN} config")
    t.key("Enter", wait=0)
    answer(t, "y")
    ok("what was typed before the question is no answer to it", t.until("Is extra usage off") and "look with" not in t.screen() and open(file).read() == before, t.screen())
    open(file, "a").write(" ")
    answer(t, "y")
    ok("a file that changed in the meantime is left as it is", t.until("was changed just now") and open(file).read() == before + " ", t.screen())
    open(file, "w").write(before)
    t.type("clear")
    t.key("Enter")
    t.type(f"{SKEIN} config")
    t.key("Enter")
    t.until("Is extra usage off")
    answer(t, "y")
    t.until("look, talk with sonnet, opus, haiku, fable: ready")
    after, day = open(file).read(), time.strftime("%Y-%m-%d")
    ok("his yes puts the day into the file, and nothing else changes", "look, talk with sonnet, opus, haiku, fable: ready" in t.screen() and [l for l in after.split("\n") if l not in before.split("\n")] == [f'  "credits_blocked_on": "{day}",'] and os.path.islink(file) and os.stat(file).st_mode & 0o777 == 0o644 and sorted(os.listdir(conf + "/routes")) == ["astra.json", "fable.json", "haiku.json", "luna.json", "opus.json", "sol.json", "sonnet.json", "terra.json"], (t.screen(), after))
    open(conf + "/chatgpt.json", "w").write("{}")
    t.type(f"clear; {SKEIN} config")
    t.key("Enter")
    ok("once he has signed in, it asks about the other plan too, and only about that", t.until("Are all three so") and "Is extra usage off" not in t.screen(), t.screen())
    answer(t, "n")
    t.close()
    t = Window(h, desk=False)
    ok("then he can begin", t.until("What shall we do") and "Ask something about this folder" in t.flat() and "claude-sonnet-5-6 · your Claude plan" in t.flat(), t.screen())
    t.close()


def known(url):
    """What a thread holds, what of it the provider had ready, and what it costs are three things."""
    h = Home(url)
    route = {"base_url": url, "model": "mock", "billing": "metered", "stream": True, "provider_only": ["acme"], "context_tokens": 2000, "price": {"input_usd": "1", "output_usd": "4", "checked_on": time.strftime("%Y-%m-%d")}}
    save = lambda: json.dump(route, open(h.dir + "/.config/skein/routes/mock.json", "w"))
    save()
    open(h.work + "/long.txt", "w").write("words\n" * 900)
    t = Window(h, desk=False)
    Model.replies[:] = ["One."]
    t.type("First")
    t.key("Enter", wait=0)
    ok("nothing is said of a cache nobody reported", t.until("One.") and t.until("context 61%") and "cache" not in t.screen(), t.screen())
    Model.cache = {"cached_tokens": 900, "cache_write_tokens": 200}
    Model.replies[:] = ["Two."]
    t.type("Second")
    t.key("Enter", wait=0)
    ok("beside how full it is stands how much of that came out of the cache", t.until("Two.") and t.until("context 61% · cache 75%"), t.screen())
    route["price"]["input_usd"] = "3"
    save()
    n = Model.asked
    t.type("Third")
    t.key("Enter", wait=0.8)
    ok("a new price stops what was typed before it was seen", Model.asked == n and "nothing was sent" in t.flat() and "% Third" in t.flat(), t.screen())
    t.type(" time")
    ok("then it is said before Enter", t.until("Third time") and "The price has changed since the last request here, from $1 in, $4 out per million tokens to $3 in, $4 out per million tokens." in t.flat(), t.screen())
    Model.replies[:] = [{"command": "cat long.txt"}, "TOO LONG"]
    t.key("Enter", wait=0)
    ok("when it is too long, what helps comes first", t.until("maximum context length exceeded") and t.until("/shorten, then /retry goes on"), t.screen())
    t.type("/shorten")
    t.key("Enter", wait=0.5)
    ok("after that the same turn can go on", t.until("are not sent any more") and "/shorten, then" not in t.screen() and "/retry goes on" in t.flat(), t.screen())
    Model.replies[:] = ["Three."]
    Model.cache = {"cached_tokens": 0, "cache_write_tokens": 1100}
    t.type("/retry")
    t.key("Enter", wait=0)
    ok("and the cache begins anew, which is seen", t.until("Three.") and t.until("cache 0%") and "words\\nwords" not in json.dumps(Model.bodies[-1]), t.screen())
    # A setting that he has to agree to: said in the words of this program, and before Enter once it is known.
    route["max_tokens"] = 77
    save()
    n = Model.asked
    t.type("Fourth")
    t.key("Enter", wait=0.8)
    said = "mock has changed since: max tokens was not set, is 77. /model mock accepts that."
    ok("a changed route is refused with the way on from here", Model.asked == n and said in t.flat() and "% Fourth" in t.flat(), t.screen())
    t.type("!")
    ok("and then said before Enter", t.until("Fourth!") and said in t.flat(), t.screen())
    t.key("C-u")
    t.type("/model")
    ok("the list says it too", t.until("› mock +· has changed: max tokens was not set, is 77") and "Enter lets this thread go on with mock" in t.flat(), t.screen())
    t.key("Enter", wait=0.6)
    Model.replies[:] = ["Four."]
    t.type("Fourth")
    t.key("Enter", wait=0)
    ok("once accepted it goes on", t.until("Four\\.") and Model.bodies[-1]["max_tokens"] == 77, t.screen())
    t.type("/cost first")
    t.key("Enter", wait=0.4)
    ok("the exact counts are on the page of what it used", "1,800 tokens read from it · at least 2,600 written to it, as the provider counted" in t.flat(), t.screen())
    Model.cache = {}
    t.close()
    # Many models: the usable ones first, in his order, and the rest by typing.
    good = {"base_url": url, "model": "m", "billing": "local"}
    for i in range(14):
        json.dump({**good, "model": f"Maker/m{i}", **({"credential_file": "/gone"} if i == 0 else {})}, open(f"{h.dir}/.config/skein/routes/m{i}.json", "w"))
    json.dump({"routes": ["mock", *(f"m{i}" for i in range(14))]}, open(h.dir + "/.config/skein/roles/look.json", "w"))
    t = Window(h, desk=False)
    t.type("/model")
    ok("many models are a short list, and typing finds the others", t.until(r"\d+ more · ↑ ↓, or type a part of a name") and "m13" not in t.screen() and not re.search(r"^ +m0\b", t.screen(), re.M), t.screen())
    t.type(" maker/M13")
    ok("by the name the provider has for it, in any case", t.until("Enter begins the next thread with m13") and "m12" not in t.screen(), t.screen())
    t.key("C-u")
    # A whole name is that one, wherever it stands, and the list begins with the one that counts.
    json.dump({"routes": ["m13", "m12", "m1", "mock"]}, open(h.dir + "/.config/skein/roles/look.json", "w"))
    t.close()
    t = Window(h, desk=False)
    t.type("/model m1")
    ok("a name typed whole is not taken for another that begins with it", t.until("Enter begins the next thread with m1\\."), t.screen())
    t.key("Enter", wait=0.4)
    t.type("/model")
    ok("the list starts at the one that counts", t.until("› m1 +· answers now") and "already goes by this one" in t.flat(), t.screen())
    t.key("C-u")
    t.close()
    # In a small window the way out is whole, and what it costs stays.
    json.dump({**good, "model": "mock", "stream": True, "context_tokens": 100}, open(h.dir + "/.config/skein/routes/m1.json", "w"))
    t = Window(h, 50, 16, desk=False)
    Model.replies[:] = ["Done."]
    t.type("Is it full?")
    t.key("Enter", wait=0)
    ok("in a small window a full thread leaves the model and the cost in sight", t.until("Done\\.") and t.until("! Too full to ask\\. /shorten makes room\\.\\n +mock .*\\$0"), t.screen())
    t.close()


def editing(url):
    """A role that may change files: what is shown, and the way back."""
    h = Home(url)
    # Settings from a time when no role could change files.
    t = Window(h, desk=False)
    t.type("/role")
    ok("who has no role that may change files is told how to get one", t.until("No role may change files yet: skein config in the shell adds one"), t.screen())
    t.type(" edit")
    t.key("Enter", wait=0.4)
    ok("also if he asks for it by name", t.until("There is no role edit yet: skein config in the shell adds it"), t.screen())
    said = subprocess.run([SKEIN, "ask", "-r", "edit", "x"], env=h.env, cwd=h.work, stdin=subprocess.DEVNULL, capture_output=True, text=True).stderr
    ok("and the shell says the same", "no role \"edit\" yet" in said and "try: skein config" in said, said)
    subprocess.run([SKEIN, "config"], env=h.env, cwd=h.work, stdin=subprocess.DEVNULL, capture_output=True)
    for _ in range(12):
        t.key("BSpace", wait=0.02)
    t.type("/role edit")
    ok("after that it is there without starting again", t.until("Enter begins the next new thread in role edit"), t.screen())
    t.close()
    json.dump({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}}, open(h.dir + "/.config/skein/roles/edit.json", "w"))
    file = h.work + "/lib/a.rs"
    old = "".join(f"fn step_{n}() {{}}\n" for n in range(1, 31))
    open(file, "w").write(old)
    t = Window(h, desk=False)
    ok("a role that only reads says so", t.until("Ask something about this folder") and "you choose that with /role" in t.flat(), t.screen())
    t.type("/role edit")
    t.key("Enter", wait=0.4)
    ok("one that may change files says that instead", t.until("Its files can be changed, except") and "not changed unless" not in t.flat(), t.screen())
    Model.replies[:] = [{"command": "perl -pi -e 's/step_9/stage_9/' lib/a.rs; echo hi > new.txt"}, "Renamed."]
    t.type("Rename nine")
    t.key("Enter", wait=0)
    ok("what was changed stands where it was changed", t.until("Renamed\\.") and re.search(r"edited +lib/a.rs +\+1 \u22121", t.screen()) and re.search(r"created +new.txt +\+1", t.screen()), t.screen())
    ok("with the lines that are different, and no others", "-fn step_9() {}" in t.screen() and "+fn stage_9() {}" in t.screen() and "step_8" not in t.screen(), t.screen())
    ok("the thread says that it can, and where", "can change files here only" in t.history(), t.history())
    ok("that nothing ran after the change is said by Skein, whatever the answer says", t.until("2 files changed, no command since · "), t.screen())
    t.type("/diff")
    t.key("Enter", wait=0.5)
    ok("/diff shows all of it, with the lines around", re.search(r"Last change  2 files · \+2 \u22121\nfor “Rename nine”\nin place: undo takes all of it back\n", t.screen()) and re.search(r"(?m)^    8  fn step_8\(\) \{\}$", t.screen()) and re.search(r"(?m)^    9 \+fn stage_9", t.screen()) and re.search(r"created new.txt  \+1", t.screen()), t.screen())
    ok("the name of a changed file leads to its first change", t.until("Enter opens lib/a.rs at 9"), t.screen())
    t.key("Enter", wait=0.5)
    ok("and the file opens at it", "as it is now" in t.screen() and re.search(r"›  9  fn stage_9", t.screen()), t.screen())
    t.key("Left", wait=0.3)
    t.key("Left", wait=0.4)
    now = open(file).read()
    open(file, "w").write("// top\n" * 5 + now)
    t.type("/diff")
    t.key("Enter", wait=0.5)
    ok("also when the line has moved", t.until("Enter opens lib/a.rs at 14"), t.screen())
    t.key("Left", wait=0.4)
    open(file, "w").write(now)
    open(file, "a").write("// his own\n")
    t.type("/undo")
    t.key("Enter", wait=0.6)
    ok("a file he has changed since is not overwritten", "lib/a.rs was changed since" in t.flat() and "stage_9" in open(file).read() and os.path.exists(h.work + "/new.txt"), t.screen())
    for _ in range(8):
        t.key("BSpace", wait=0.02)
    open(file, "w").write(old.replace("step_9", "stage_9"))
    t.type("/diff")
    t.key("Enter", wait=0.5)
    t.type("/undo")
    t.key("Enter", wait=0.6)
    ok("a page that shows a change says when it is undone", t.until("undone since") and "in place" not in t.screen() and "stage_9" in t.screen(), t.screen())
    t.key("Left", wait=0.4)
    ok("/undo brings back all of it", t.until("undone +lib/a.rs and new.txt are as they were before “Rename nine”") and open(file).read() == old and not os.path.exists(h.work + "/new.txt"), t.screen())
    t.type("/undo")
    t.key("Enter", wait=0.6)
    ok("and then there is nothing left to undo", "no change of this thread is left" in t.flat().lower(), t.screen())
    for _ in range(8):
        t.key("BSpace", wait=0.02)
    t.type("/2")
    t.key("Enter", wait=0.4)
    ok("a step whose change was undone says so when it is opened", re.search(r"\+1 \u22121 · undone since", t.screen()), t.screen())
    t.key("Left", wait=0.4)
    t.type("/diff")
    t.key("Enter", wait=0.5)
    ok("and what was undone last can still be seen", t.until("undone: the files are as they were before"), t.screen())
    t.key("Left", wait=0.4)
    Model.replies[:] = [{"command": "perl -pi -e 's/step/stage/' lib/a.rs; for i in 1 2 3 4 5 6 7 8 9 10 11; do echo hi > new$i; done"}, {"command": "ls lib"}, "All of them."]
    t.type("Rename all")
    t.key("Enter", wait=0)
    ok("of a large change stands how large it is", t.until("All of them\\.") and re.search(r"edited +lib/a.rs +\+30 \u221230 · /\d+\n", t.screen()) and "stage_20" not in t.screen(), t.screen())
    ok("many files of one command take one line in the end", re.search(r"edited +4 more files +/\d+\n", t.screen()) and t.until("12 files changed · "), t.screen())
    again = {"command": "for i in 1 2 3 4 5 6 7 8 9 10 11; do echo b >> new$i; done"}
    Model.replies[:] = [again, again, "Twice."]
    t.type("Add to them twice")
    t.key("Enter", wait=0)
    ok("a file that two commands changed is one file", t.until("Twice\\.") and t.until("11 files changed, no command since · "), t.screen())
    t.type("/cost rename-nine")
    t.key("Enter", wait=0.5)
    ok("what the context holds stands there exactly", re.search(r"Context +1,2\d\d (measured|of|tokens)", t.screen()), t.screen())
    t.key("Left", wait=0.4)
    Model.replies[:] = [{"command": "echo 1 > one"}, "Done."]
    t.type("Make a file called one, and say why it is there and what for")
    t.key("Enter", wait=0)
    t.until("Done\\.\\s+● 1 file changed")
    t.type("/undo")
    t.key("Enter", wait=0.6)
    ok("of a long request, only the first words are said again", t.until("undone +one is as it was before “Make a file called one, and …”\\."), t.screen())
    # The window has not heard of what a shell did meanwhile in a thread that had changed nothing.
    h.ask("-r", "edit", "-n", "idle", "Hello", replies=["Hi."])
    t.type("/show idle")
    t.key("Enter")
    t.until("Say something to idle")
    h.ask("idle", "Make another", replies=[{"command": "echo 2 > two"}, "Done."], word="reply")
    made = os.path.exists(h.work + "/two")
    t.type("/undo")
    t.key("Enter", wait=0.6)
    ok("/undo also takes back what was changed from a shell meanwhile", made and t.until("undone +two is as it was before") and not os.path.exists(h.work + "/two"), t.screen())
    t.key("C-u")
    t.type("/show rename-nine")
    t.key("Enter")
    t.until("Say something to rename-nine")
    # Two lines that differ only at their end.
    far = "x" * 60 + " and then " + "y" * 30
    open(h.work + "/long", "w").write(" " * 12 + far + " old\n")
    Model.replies[:] = [{"command": "perl -pi -e 's/old/new/' long"}, "Changed."]
    t.type("Change the long one")
    t.key("Enter", wait=0)
    ok("a small change is shown whole, where its lines differ too", t.until("Changed\\.\\s+● 1 file changed") and re.search("-x{60}.*y{30} old.*\\+x{60}.*y{30} new", re.sub("\\s+│?\\s*", " ", t.screen()), re.S), t.screen())
    Model.replies[:] = ["No gap below this.\n\n\n"]
    t.type("Short, please")
    t.key("Enter", wait=0)
    ok("empty lines at the end of an answer are not shown", t.until(r"No gap below this\.\n\n● "), t.screen())
    # What commands printed is most of what is sent, and he can leave it out.
    Model.replies[:] = [{"command": "seq 1 400"}, "Counted."]
    t.type("Count")
    t.key("Enter", wait=0)
    t.until("Counted\\.\\s+●")
    ok("(it was sent)", any("399" in str(m.get("content")) for m in Model.bodies[-1]["messages"]))
    t.type("/shorten")
    ok("/shorten says what it does", "without pictures and what its commands printed. You still see it" in t.flat(), t.screen())
    t.key("Enter", wait=0)
    ok("and the thread that it was done", t.until("shorter +pictures and what the commands above printed are not sent"), t.screen())
    Model.replies[:] = ["Yes."]
    t.type("Do you know it still?")
    t.key("Enter", wait=0)
    ok("the model is told what is missing", t.until("Yes\\.") and not any("399" in str(m.get("content")) for m in Model.bodies[-1]["messages"]) and any("from Skein: 400 lines" in str(m.get("content")) for m in Model.bodies[-1]["messages"]), Model.bodies[-1])
    ok("and he still has all of it", "399" in h.run("show", "-j", "rename-nine")[1])
    # A picture that is dragged into the window arrives as its path.
    shot = h.work + "/at 7.31\u202fPM.png"
    open(shot, "wb").write(b"\x89PNG1")
    Model.replies[:] = ["Two pixels too low."]
    t.paste(shot.replace(" ", "\\ ") + " ")
    t.type("What is off?")
    ok("a picture that goes along is named before Enter", re.search(r"Enter sends this to .* · with at 7\.31.PM\.png", t.flat()), t.screen())
    t.key("Enter", wait=0)
    sent = lambda: Model.bodies[-1]["messages"][-1]["content"]
    ok("and stands in the thread by its name", t.until(r"% \[at 7\.31.PM\.png\] What is off\?") and t.until("too low\\."), t.screen())
    ok("and is sent", [p["type"] for p in sent()] == ["text", "image_url", "text"], sent())
    # It begins with a slash, and is words all the same.
    drag = shot.replace(" ", "\\ ")
    t.type("Is it better?")
    t.key("C-a")
    t.paste(drag + " ")
    t.key("C-c")
    ok("a line that begins with a picture is kept like any other", "Cleared. Up brings it back." in t.flat(), t.screen())
    t.key("Up")
    Model.replies[:] = ["Much."]
    t.key("Enter", wait=0)
    ok("(it is sent)", t.until("Much\\.\\s+●"), t.screen())
    ok("and does not come back once it is sent", "Is it better" not in t.screen().split("Much.")[1], t.screen())
    # What did not go along is not shown as if it had.
    n = Model.asked
    t.paste(f"Why no {h.work}/out.png and {drag}")
    os.remove(shot)
    t.key("Enter")
    ok("a picture that has gone since is not left out in silence", "Not sent yet." in t.flat() and Model.asked == n, t.screen())
    Model.replies[:] = ["No idea."]
    t.key("Enter", wait=0)
    ok("and a path that is only named stays a path", t.until("No idea\\.") and "/out.png and" in t.flat().split("Much.")[1] and "[at 7" not in t.flat().split("Much.")[1], t.screen())
    # Broken off in the middle of it.
    Model.replies[:] = [{"command": "echo 1 > half"}, {"command": "sleep 60"}, "Never."]
    t.type("Make half of it")
    t.key("Enter", wait=0)
    t.until("running sleep 60")
    t.key("C-c", wait=0.3)
    t.type("wait")
    ok("whoever types after Ctrl-C has thought of something else", t.until("% wait"), t.screen())
    t.key("C-c", wait=0.3)
    t.key("C-c", wait=0.3)
    t.key("C-c", wait=0)
    ok("work that breaks off says that files were changed", t.until("You stopped it\\. 1 file changed\\. Everything up to here is kept"), t.screen())
    Model.replies[:] = [{"command": "echo 2 > half"}, "FAIL"]
    t.type("Again")
    t.key("Enter", wait=0)
    ok("also where a request failed", t.until("HTTP 500\\s+1 file changed, no command since\\."), t.screen())
    # As in a shell: what there is of a path, and Tab.
    t.type("What does (li")
    t.key("Tab", wait=0.4)
    ok("Tab completes a path in a sentence", "% What does (lib/a.rs" in t.screen(), t.screen())
    t.key("C-u", wait=0.2)
    t.type("Is lib/a here")
    for _ in " here":
        t.key("Left", wait=0.02)
    t.key("Tab", wait=0.4)
    ok("in the middle of one it adds no second space", "% Is lib/a.rs here" in t.screen(), t.screen())
    t.key("End", wait=0.1)
    t.key("C-u", wait=0.2)
    t.type("Is it either/or")
    t.key("Tab", wait=0.4)
    ok("and leaves other words alone", re.search("% Is it either/or *$", t.screen(), re.M), t.screen())
    t.key("C-u", wait=0.2)
    # A model on this computer that is only busy, while it loads for one.
    n = Model.asked
    Model.replies[:] = ["BUSY", "Here I am."]
    t.type("Are you there?")
    t.key("Enter", wait=0)
    ok("a busy provider is left alone for a while, and that is said", t.until("busy\\s+HTTP 429\\. The provider is asked again after 2 s\\.") and Model.asked == n + 1, t.screen())
    ok("also beside the goose", t.until("waiting for the provider", 1.5), t.screen())
    ok("then the work goes on by itself", t.until("Here I am\\.") and Model.asked == n + 2 and "failed" not in t.flat(), t.screen())
    Model.replies[:] = ["BUSY"]
    t.type("And now?")
    t.key("Enter", wait=0)
    t.until("And now\\?(.|\n)*busy")
    t.key("C-c", "C-c", wait=0.1)
    stopped = t.until("And now\\?(.|\n)*You stopped it")
    time.sleep(2.2)
    ok("he can stop it meanwhile", stopped and Model.asked == n + 3, t.screen())
    t.type("/undo")
    ok("the one command he means is described whole", "as before" in t.flat(), t.screen())
    t.key("C-u")
    t.close()
    os.makedirs(h.dir + "/tools")
    json.dump({"routes": ["mock"], "view": {"read": [".", h.dir + "/tools"], "write": ["."]}}, open(h.dir + "/.config/skein/roles/edit.json", "w"))
    t = Window(h, desk=False)
    t.type("/role edit")
    t.key("Enter", wait=0.4)
    Model.replies[:] = ["Done."]
    t.type("Something else")
    t.key("Enter", wait=0)
    ok("a role that reads more than the folder says so, after what it can change", t.until("can change files here only · can read ~/tools too"), t.screen())
    t.close()


def manual(url):
    """Every example in skein.1, as it stands there and in that order, in a folder with a change in it."""
    page = open(os.path.join(check.ROOT, "skein.1")).read()
    # Whoever adds a setting says there what it does.
    code = open(os.path.join(check.ROOT, "src/config.rs")).read()
    fields = [f for n in ("Stop", "View", "RunLimits", "Route", "Price") for f in re.findall(r"(?m)^    pub (\w+):", re.search(rf"pub struct {n}Config \{{.*?\n\}}", code, re.S)[0])]
    told = page.split(".Sh SETTINGS")[1].split("\n.Sh ")[0]
    missing = [f for f in fields if not re.search(rf"\b{f}\b", told) and f not in ("resolved", "keys", "held")]
    ok("the manual has every setting", len(fields) > 25 and not missing, missing)
    lines = [l.replace(r"\(dq", '"').replace(r"\-", "-") for l in re.findall(r"(?m)^\.Dl \$ (.*)$", page)]
    h = Home(url)
    os.rmdir(h.work + "/.git")
    json.dump({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}}, open(h.dir + "/.config/skein/roles/edit.json", "w"))
    env = {**h.env, "PATH": BIN + ":/usr/bin:/bin", "EDITOR": "sh -c 'echo More. >> \"$0\"'"}
    sh = lambda c: subprocess.run(["/bin/sh", "-c", c], env=env, cwd=h.work, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
    sh("echo 'timeout = 30' > a.conf; git init -q; git add .; git -c user.name=x -c user.email=x@example.invalid commit -qm x; echo 'timeout = 3' > a.conf; printf '\\211PNG' > window.png")
    sends = lambda line: " ask " in f" {line}" or " reply " in line or " retry " in line
    for line in lines:
        cut = " ask -d " in line
        # What is left running is still being written when it is stopped.
        Model.replies[:] = [("Half ", "of it.")] if cut else ["A timeout is set at `a.conf:1`."]
        edits = " -r edit " in line and sends(line)
        if edits:
            Model.replies[:] = [{"command": "echo x > lib/stage"}, "Renamed."]
        if " audit " in line and sends(line):
            Model.replies[:] = [{"helpers": [{"name": "lib", "task": "Look at lib."}]}, "Nothing there.", "All is well."]
        if cut:
            Model.hold.clear()
        elif " stop " not in line:
            Model.hold.set()
        asked, before = Model.asked, Model.wrote
        r = sh(line)
        ok(f"$ {line}", r.returncode == 0, r)
        while (cut and Model.wrote == before) or (" -d " in line and Model.asked == asked):
            time.sleep(0.01)
        more = 2 if " audit " in line and sends(line) else edits
        ok("  asks once, or not at all" if not more else "  asks no more than it has to", Model.asked == asked + sends(line) + more, (asked, Model.asked))
        if "git diff" in line:
            ok("  the change went along", "+timeout = 3" in json.dumps(Model.bodies[-1]["messages"]), Model.bodies[-1])
    for f in ("answer.md", "review.md"):
        ok(f"{f} holds the answer and nothing else", open(f"{h.work}/{f}").read() == "A timeout is set at `a.conf:1`.\n", open(f"{h.work}/{f}").read())
    ok("there were examples", len(lines) >= 10, lines)
    shutil.rmtree(h.dir)


def choosing(url):
    """Models, what they cost and how full they are; names, putting away, and words not sent yet."""
    h = Home(url)
    conf = h.dir + "/.config/skein/"
    json.dump({"base_url": url, "model": "mock", "billing": "metered", "stream": True, "provider_only": ["acme"], "reasoning_effort": "high", "efforts": ["high"], "context_tokens": 1500,
               "price": {"input_usd": "3.00", "cached_input_usd": "0.30", "output_usd": "15.00", "checked_on": "2020-01-31"}}, open(conf + "routes/dear.json", "w"))
    json.dump({"routes": ["mock", "dear"], "view": {"read": ["."]}}, open(conf + "roles/look.json", "w"))
    host = url.split("/")[2]
    who, new = f"acme at {host}", "has not seen this thread and is sent all of it"
    about = f"mock · {who} · effort high · paid per request · $3.00 in, $0.30 cached, $15.00 out per million tokens, checked 2020-01-31, may be out of date"
    row = lambda name: next(a for a in json.loads(h.run("list", "-aj")[1])["threads"] if a["name"] == name)
    drafts = lambda: sorted(os.listdir(h.state + "/drafts")) if os.path.isdir(h.state + "/drafts") else []

    t = Window(h, desk=False)
    ok("before the first word it says where, and who will answer", "mock · on this computer · a new thread in ~/work" in t.flat(), t.screen())
    Model.replies[:] = ["Here."]
    n = Model.asked
    t.type("Where is five?")
    t.key("Enter", wait=0)
    ok("the model, the cost and the context stand below", t.until("Here.") and t.until(r"on this computer +\$0") and re.search(r"─ context 1.2k tokens\n", t.screen()) and re.search(r"mock · on this computer +\$0$", t.screen()), t.screen())
    t.type("/model")
    s = t.flat()
    ok("/model shows all that belongs to the choice", about in s and "mock · answers now" in s and "already goes by this one" in s, t.screen())
    t.key("Down")
    ok("and says who has not seen the thread", f"Enter lets this thread go on with dear. {who} {new}." in t.flat(), t.screen())
    t.key("Enter", wait=0.4)
    ok("chosen: it is on record, and nothing was sent", "from here on mock · effort high · acme at" in t.flat() and Model.asked == n + 1 and "* dear" in h.run("model", "five")[1], t.screen())
    t.key("C-d", wait=0.3)
    t.close()

    for w in (100, 40):
        t = Window(h, w, 30, desk=False)
        t.type("/show five")
        t.key("Enter", wait=0.3)
        t.type("/model")
        ok(f"at {w} columns nothing of it is cut off", about in t.flat(), t.screen())
        t.key("Escape")
        t.close()
    t = Window(h, desk=False)
    t.type("/show five")
    t.key("Enter", wait=0.3)
    t.type("Go on")
    ok("quitting did not change it, and before Enter it says who is new", f"goes on from there. {who} {new}." in t.flat() and "acme" in t.flat(), t.screen())
    Model.replies[:] = ["With pleasure.", "Again."]
    t.key("Enter", wait=0)
    ok("sent as chosen, once", t.until("With pleasure.") and Model.asked == n + 2 and Model.bodies[-1]["provider"]["only"] == ["acme"] and Model.bodies[-1]["reasoning"]["effort"] == "high", Model.bodies[-1])
    ok("a cost nobody reported is unknown, and a context that fills up is announced", t.until(r"1 request at\s+unknown cost") and t.until("context 82%") and "When the context is full, requests fail. /shorten makes room" in t.flat(), t.screen())
    t.type("More")
    ok("and who has seen it is not named again", new not in t.flat().split("% More")[1], t.screen())
    t.key("C-u")

    t.type("/cost")
    t.key("Enter", wait=0.4)
    # Around midnight it is two days.
    table = [" ".join(l.split()) for l in h.run("cost")[1].splitlines()]
    s = [" ".join(l.split()) for l in t.screen().splitlines()]
    ok("/cost shows what skein cost prints", len(table) in (3, 4) and all(l in s for l in table) and table[-1] == "total $0.00 1 -", (table, t.screen()))
    t.key("Escape", wait=0.3)

    for w, h_ in ((100, 11), (30, 34)):
        t.size(w, h_)
        ok(f"at {w} by {h_} the context is in sight", t.until("82%"), t.screen())
    t.size(100, 34)
    # The application is killed, with words in two places.
    t.type("Half a thou")
    t.murder()
    t.close()
    ok("what he typed is kept for nobody else to read", len(drafts()) == 1 and os.stat(f"{h.state}/drafts/{drafts()[0]}").st_mode & 0o77 == 0, drafts())
    t = Window(h, desk=False)
    ok("the words of a thread are not those of a new one", "Half a thou" not in t.screen(), t.screen())
    t.type("A new idea")
    t.murder()
    t.close()
    t = Window(h, desk=False)
    ok("a question that was not sent is there again", re.search("(?m)^% A new idea", t.screen()), t.screen())
    t.key("C-u")
    t.type("/show five")
    t.key("Enter", wait=0.3)
    ok("and so are the words in the thread", re.search("(?m)^% Half a thou", t.screen()) and Model.asked == n + 2, t.screen())
    t.key("C-f")
    t.type("pleasure", wait=0.3)
    t.key("Escape", wait=0.3)
    ok("a search over them leaves them where they were", re.search("(?m)^% Half a thou$", t.screen()) and len(drafts()) == 1, t.screen())
    t.key("C-u")
    ok("cleared, nothing is left of them", drafts() == [], drafts())
    t.type("Another")
    t.key("C-c")

    t.type("/name step five of many")
    t.key("Enter", wait=0.4)
    s = t.screen()
    ok("/name: the shell knows it by that name", [l.split()[0] for l in h.run("list")[1].splitlines()] == ["step-five-many"] and "Say something to step-five-many" in s, s)
    ok("and nothing that was printed is printed again", t.history().count("With pleasure.") == 1, t.history())
    t.type("still here")
    ok("(it goes on under it)", "Enter sends this to step-five-many" in t.flat(), t.screen())
    t.key("C-d", "C-u")
    t.type("/put-away")
    t.key("Enter", wait=0.4)
    ok("/put-away: off the list, here and in the shell", "1 thread put away" in t.screen() and "step-five-many" not in t.screen() and h.run("list")[1] == "" and "step-five-many" in h.run("list", "-a")[1], t.screen())
    t.type("/search pleasure")
    ok("/search still finds it", t.until("Enter opens step-five-many", 5), t.screen())
    t.key("Enter", wait=0.3)
    Model.replies[:] = ["Welcome back."]
    t.type("Back")
    t.key("Enter", wait=0)
    ok("and words bring it back", t.until("Welcome back.") and "step-five-many" in h.run("list")[1], t.screen())
    cost = h.run("cost")[1]
    t.type("/rm")
    t.key("Enter", wait=0.4)
    ok("/rm alone deletes nothing", "Write the whole name to delete it for good: /rm step-five-many" in t.flat() and "step-five-many" in h.run("list")[1], t.screen())
    t.key("C-u")
    t.type("/rm step-five-many")
    t.until("Enter deletes step-five-many for good")
    t.key("Enter", wait=0.6)
    ok("with its name the thread is gone, here and in the shell", "step-five-many" not in t.flat() and "What shall we do" in t.screen() and h.run("list", "-a")[1] == "" and not os.listdir(h.state + "/threads/look"), t.screen())
    ok("and what it cost is still counted", h.run("cost")[1] == cost, h.run("cost")[1])
    Model.replies[:] = ["Hello."]
    t.type("Only for this thread")
    t.key("Enter", wait=0)
    t.until("Hello.")
    name = h.run("list")[1].split()[0]
    t.type("and only for it")
    asked = len(Model.bodies)
    code = h.run("rm", name)[0]
    t.key("Enter", wait=1.5)
    t.key("Enter", wait=1.5)
    ok("words for a thread that was deleted in the shell begin no other", code == 0 and len(Model.bodies) == asked and h.run("list", "-a")[1] == "", t.screen())
    ok("which is said, and they are still there", f"{name} is not there any more" in t.flat() and "and only for it" in t.flat() and "a new thread in" not in t.flat(), t.screen())
    t.type("!")
    time.sleep(0.4)
    drafts = [open(os.path.join(h.state, "drafts", f)).read() for f in os.listdir(h.state + "/drafts") if not f.startswith("new")]
    ok("but no longer on the disk", not any("only for it" in d for d in drafts), drafts)
    t.key("C-u")
    t.close()

    # For a new thread.
    t = Window(h, desk=False)
    t.type("/model dear")
    ok("a new thread can begin with another one", "Enter begins the next thread with dear." in t.flat(), t.screen())
    t.key("Enter", wait=0.3)
    ok("which stands there", "acme at" in t.flat().split("a new thread in")[0][-200:], t.screen())
    t.key("C-d", wait=0.3)
    t.close()
    t = Window(h, desk=False)
    ok("also after quitting", "acme at" in t.flat().split("a new thread in")[0][-200:], t.screen())
    Model.replies[:] = ["Dearly."]
    t.type("Is it dear?")
    t.key("Enter", wait=0)
    ok("and answers", t.until("Dearly.") and Model.bodies[-1]["provider"]["only"] == ["acme"], t.screen())
    t.close()
    t = Window(h, desk=False)
    ok("it was chosen for that one only", "mock · on this computer · a new thread in ~/work" in t.flat(), t.screen())
    t.type("/effort hi")
    ok("a route that does not say what its model takes has nothing to pin", "does not say which efforts" in t.flat(), t.screen())
    t.key("Escape")
    # Work under way keeps its model, and says so.
    Model.hold.clear()
    Model.replies[:] = [("Slow", "ly.")]
    t.type("Take long")
    t.key("Enter", wait=0)
    t.until("Slow")
    t.type("/model dear")
    ok("work under way keeps its model", "is at work. This can be changed once it is done." in t.flat(), t.screen())
    Model.hold.set()
    ok("(it ends)", t.until("Slowly."), t.screen())
    t.close()
    pinning(h, conf, url)
    # Nothing to choose from: it says why.
    open(conf + "roles/look.json", "w").write("{")
    t = Window(h, desk=False)
    t.type("/model")
    ok("settings that cannot be read are named", 'role "look"' in t.flat(), t.screen())
    t.close()
    shutil.rmtree(h.dir)


def pinning(h, conf, url):
    """An effort, pinned to a thread: it stays, it shows, and no model turns it into another."""
    def route(name, **more):
        json.dump({"base_url": url, "model": "mock", "billing": "metered", "stream": True, "provider_only": ["acme"], **more}, open(f"{conf}routes/{name}.json", "w"))
    old = open(conf + "roles/look.json").read()
    route("wide", efforts=["low", "high", "xhigh"], reasoning_effort="low")
    route("slim", efforts=["low", "high"])
    json.dump({"routes": ["wide", "slim"], "view": {"read": ["."]}}, open(conf + "roles/look.json", "w"))
    effort = lambda: Model.bodies[-1]["reasoning"]["effort"]
    marked = lambda name: next(l for l in h.run("effort", name)[1].splitlines() if l.startswith("*"))
    def choose(t, line):
        t.type(line)
        time.sleep(0.2)
        t.key("Enter", wait=0.5)
    t = Window(h, desk=False)
    t.type("/effort")
    ok("/effort shows what the model takes and what counts", re.search(r"default +low\n +low *\n +high *\n +xhigh", t.screen()) and "default is what counts now" in t.flat(), t.screen())
    t.key("Escape")
    choose(t, "/effort xh")
    ok("a new thread can begin with a pin, and shows it", "effort xhigh, pinned" in t.flat(), t.screen())
    t.key("C-d", wait=0.3)
    t.close()
    t = Window(h, desk=False)
    ok("also after quitting", "effort xhigh, pinned" in t.flat(), t.screen())
    Model.replies[:] = ["Thought hard."]
    t.type("Pinned question")
    t.key("Enter", wait=0)
    ok("it is sent, and stands below the thread", t.until("Thought hard.") and effort() == "xhigh" and "effort xhigh, pinned" in t.flat() and marked("pinned-question") == "* xhigh  pinned", t.screen())
    n = Model.asked
    t.type("/model")
    ok("a model that does not take it says so, before anything is chosen", 'route "slim" takes effort low, high, and not "xhigh"' in t.flat(), t.screen())
    t.key("Down", wait=0.2)
    t.key("Enter", wait=0.4)
    ok("and cannot be chosen, nor is the effort changed for it", "slim cannot be used" in t.flat() and marked("pinned-question") == "* xhigh  pinned" and Model.asked == n, t.screen())
    t.key("C-u")
    choose(t, "/effort high")
    ok("pinned to another, it says so in the thread", "from here on mock · effort high, pinned · acme at" in t.flat(), t.screen())
    choose(t, "/model slim")
    Model.replies[:] = ["As before."]
    t.type("And now?")
    t.key("Enter", wait=0)
    ok("which goes along to the other model", t.until("As before.") and effort() == "high" and marked("pinned-question") == "* high  pinned", (Model.bodies[-1], t.screen()))
    # The route does not take it any more, and he can still take it off.
    route("slim", efforts=["low"])
    t.type("/effort")
    ok("a pin the route does not take any more is named", "high pinned, and not among what this route takes" in t.flat(), t.screen())
    t.key("C-u")
    t2 = Window(h, 60, 14, desk=False)
    t2.type("/show pinned-question")
    t2.key("Enter", wait=0.3)
    ok("in a low window the pin is still in sight", "mock · effort high, pinned" in t2.flat(), t2.screen())
    t2.close()
    choose(t, "/effort default")
    ok("until the pin comes off", marked("pinned-question") == "* default  not set" and "effort" not in t.flat().split("% Say")[1], t.screen())
    t.close()
    t = Window(h, desk=False)
    ok("a new thread is not pinned because the last one was", "pinned" not in t.flat().split("last checked")[-1], t.screen())
    t.close()
    open(conf + "roles/look.json", "w").write(old)


def acting(h):
    """Asking, going on, stopping and leaving, all from the application."""
    row = lambda name: next(a for a in json.loads(h.run("list", "-j")[1])["threads"] if a["name"] == name)
    said = lambda: [m["content"] for m in Model.bodies[-1]["messages"] if m["role"] == "user"]
    t = Window(h, desk=False)
    n = Model.asked
    Model.hold.clear()
    Model.replies[:] = [("See `lib/a.rs:5`.\n\nAnd ", "that is all."), "You are welcome."]
    t.type("Where is five?")
    ok("before Enter it says what will begin, and where", "Enter starts this as a new thread in " in t.flat() and "/work: five" in t.flat(), t.screen())
    t.key("Enter", wait=0)
    ok("the first words stand there while the rest is written", t.until("See `?lib/a.rs:5"), t.screen())
    late = time.time() - Model.wrote
    ok(f"and soon: {late * 1000:.0f} ms after the model wrote them", late < 0.2, late)
    ok("nothing pretends to be older than it is", t.until("writing .*since") and "last checked" not in t.screen(), t.screen())
    t.type("Thanks!")
    ok("while it works, words can wait for its next step or for the end", "Enter: five gets this before its next step · Tab: when it is done" in t.flat(), t.screen())
    t.key("C-u", wait=0.2)
    t.type("And lib/")
    ok("half a path is completed first, and the line says so", t.until("before its next step · Tab completes") , t.screen())
    t.key("Tab", wait=0.4)
    ok("whole, Tab waits for the end again", "% And lib/a.rs" in t.screen() and "Tab: when it is done" in t.flat(), t.screen())
    t.key("C-u", wait=0.2)
    t.type("Thanks!")
    t.key("Enter", wait=0.4)
    ok("they stand below the work, waiting", re.search(r"(?m)^% Thanks! +before its next step · /unsend", t.screen()) and Model.asked == n + 1 and len(row("five")["waiting"]) == 1, t.screen())
    ok("and what is being written goes on standing there once", t.screen().count("lib/a.rs:5") == 1, t.screen())
    t.type("/unsend")
    t.key("Enter", wait=0.4)
    ok("taken back, they are his to change", re.search(r"(?m)^% Thanks!", t.screen()) and "/unsend" not in t.screen() and row("five")["waiting"] == [], t.screen())
    t.key("Tab", wait=0.4)
    ok("or they wait until it is done", re.search(r"(?m)^% Thanks! +when it is done", t.screen()) and row("five")["waiting"][0]["later"], t.screen())
    Model.hold.set()
    ok("sent, once, and answered", t.until("You are welcome.") and Model.asked == n + 2 and said() == ["Where is five?", "Thanks!"], t.screen())
    ok("and nothing waits any more", t.until("(?s)You are welcome.*Say something to five") and "/unsend" not in t.screen(), t.screen())
    Model.replies[:] = [{"command": "sleep 3; ls"}, "Only one, then."]
    t.type("What is here?")
    t.key("Enter", wait=0)
    t.until("sleep 3; ls")
    t.type("Just the first")
    t.key("Enter", wait=0)
    ok("words said during a command go with its output", t.until("Only one, then.") and said()[-2:] == ["What is here?", "Just the first"], t.screen())
    ok("and stand where they were read", re.search(r"(?s)sleep 3; ls.*Just the first.*Only one, then\.", t.history()) and t.history().count("Just the first") == 1, t.history())
    n = Model.asked - 2
    said_by = [e["by"] for e in map(json.loads, h.run("show", "-j", "five")[1].splitlines()) if e["event"] == "said"]
    ok("on record as the owner's words", said_by == ["owner"] * 4, said_by)

    Model.hold.clear()
    Model.replies[:] = [("Going ", "nowhere."), "Here again."]
    t.type("Take your time")
    t.key("Enter", wait=0)
    ok("(it works)", t.until("Going"), t.screen())
    t.key("C-c")
    ok("Ctrl-C offers to stop, and on this computer nothing is owed", "Enter, or Ctrl-C again, stops five" in t.flat() and "paid for" not in t.flat(), t.screen())
    t.key("C-c")
    ok("stopped", t.until("You stopped it. Everything up to here is kept.") and t.history().lower().count("stopped it") == 1 and t.until("/retry goes on") and row("five")["state"] == "stopped", t.screen())
    ok("what had come is kept, and marked", "Going" in t.history(), t.history())
    t.type("/retry")
    ok("again says that it sends something twice", "may already count" in t.flat(), t.screen())
    Model.hold.set()
    t.key("Enter", wait=0)
    ok("and goes on", t.until("Here again."), t.screen())

    was = said()
    # What he looks for is where he comes to, also far down in a long answer.
    long = "\n\n".join(f"Paragraph {i}." for i in range(60)) + "\n\nA grey heron stands there.\n\n" + "purple martin, " * 40 + "\n\n" + "\n\n".join(f"After {i}." for i in range(30))
    h.ask("-n", "birds", "Which birds?", replies=[{"command": "echo " + "wide " * 14 + "end; true"}, "| Bird | Where it stands all day | What it does there |\n|---|---|---|\n| Goose | " + "on the wide green lawn " * 3 + "| " + "it looks at whoever comes along " * 3 + "|\n\n" + long])
    t.type("/list")
    t.key("Enter", wait=0.4)
    t.type("/search grey HERON")
    t.until("Enter opens")
    t.key("Enter", wait=0.4)
    ok("search leads to the words and marks them", "4mgrey heron" in t.tmux("capture-pane", "-p", "-e", "-t", "t"), t.screen())
    t.type("/list")
    t.key("Enter", wait=0.3)
    t.type("/search purple martin")
    t.until("Enter opens")
    t.key("Enter", wait=0.4)
    s = t.tmux("capture-pane", "-p", "-e", "-t", "t")
    ok("also where they go on in the next row", re.search(r"purple\s*$", t.screen(), re.M) and not re.search(r"(?m)^ *martin", s) and re.search(r"(?m)^ *\x1b\[[0-9;]*4mmartin", s), repr(s))
    h.ask("-n", "newcomer", "Who is new?", replies=["I am."])
    t.type("/show newcomer")
    t.key("Enter", wait=0.6)
    ok("a thread that began elsewhere since is found by its name", "I am." in t.screen(), t.screen())
    h.run("rm", "newcomer")
    # One step up in an output is one step, not a way back to its start.
    h.ask("-n", "steps", "Which steps?", replies=[{"command": "grep -rn 'fn step' lib"}, "These."])
    t.type("/show steps")
    t.key("Enter", wait=0.4)
    t.key("C-o", wait=0.3)
    t.key("End", wait=0.2)
    for _ in range(45):
        t.key("Up", wait=0.02)
        if "a.rs at 1 " in t.flat():
            break
    ok("up to the first name in an output, and no further", "a.rs at 1 " in t.flat() and not re.search(r"(?m)^ran", t.screen()), t.screen())
    h.run("rm", "steps")
    t.type("/show birds")
    t.key("Enter", wait=0.4)
    s = t.history()
    ok("a table that is too wide wraps inside its columns", re.search(r"(?m)^  Bird +Where it stands all day +What it does there$", s) and re.search(r"(?m)^  Goose  on the wide.*  it looks at", s), s)
    before, t = t, Window(h, 150, desk=False)
    t.type("/")
    t.key("C-u")
    t.type("/list")
    t.key("Enter", "Escape", wait=0.3)
    ok("what was drawn below leaves no copies above", t.history().count("What shall we do") == 1, t.history())
    t.type("/show birds")
    t.key("Enter", wait=0.4)
    ok("in a wide window a long command stands there whole", re.search(r"\$ echo (wide ){14}end; true +1 line", t.history()), t.history())
    t.close()
    t = before
    t.type("/show five")
    t.key("Enter", wait=0.4)

    # Where money is paid, stopping says so.
    conf = h.dir + "/.config/skein/"
    json.dump({**json.load(open(conf + "routes/mock.json")), "billing": "metered"}, open(conf + "routes/paid.json", "w"))
    json.dump({"routes": ["paid"], "system_prompt": "Talk."}, open(conf + "roles/paid.json", "w"))
    Model.hold.clear()
    Model.replies[:] = [("Dear ", "words.")]
    p = h.run("ask", "-r", "paid", "-n", "paid", "Is it dear?", wait=False)
    before, t = t, Window(h, desk=False)
    t.type("/show paid")
    t.key("Enter", wait=0)
    t.until("Dear")
    ok("while it works, how to stop it stands below", t.until("Ctrl-C stop"), t.screen())
    t.key("C-c")
    ok("a request that was paid for is not forgotten", "1 request already sent may still be paid for" in t.flat(), t.screen())
    t.key("C-c")
    ok("and its cost stays unknown", t.until("1 request at unknown cost"), t.screen())
    Model.hold.set()
    p.communicate()
    t.close()
    t = before
    os.remove(conf + "routes/paid.json")
    os.remove(conf + "roles/paid.json")

    # A copy, to go on another way.
    t.type("/fork")
    ok("/fork says what stays", "goes on in a copy of five. It stays as it is" in t.flat(), t.screen())
    t.key("Enter", wait=0)
    ok("the copy is open", t.until("Say something to five-2"), t.screen())
    ends = [[l for l in h.run("show", n)[1].splitlines() if l[:1] in "●%"] for n in ("five", "five-2")]
    ok("what was copied keeps its times", ends[0] == ends[1] and any("ms" in l for l in ends[0]), ends)
    Model.replies[:] = ["The other way."]
    t.type("Another way?")
    t.key("Enter", wait=0)
    ok("it knows all that was said, and goes on by itself", t.until("The other way.") and said() == was + ["Another way?"] and "Another way?" not in h.run("show", "five")[1], (was, said()))
    t.type("/show five")
    t.key("Enter", wait=0.4)

    # The same conversation, where more may be done.
    json.dump({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}}, open(h.dir + "/.config/skein/roles/edit.json", "w"))
    t.type("/role")
    ok("in a thread, /role shows the one it has", t.until(r"look +· this thread"), t.screen())
    t.type(" edit")
    ok("and that another one goes on in a copy", t.until("Enter goes on in a copy of five in role edit. five stays as it is"), t.screen())
    t.key("Enter", wait=0)
    ok("the copy is open, and says what it may do", t.until("Say something to five-3") and "role edit · can change files here only" in t.history(), t.screen())
    Model.replies[:] = [{"command": "echo 1 > made"}, "Made."]
    t.type("Then do it")
    t.key("Enter", wait=0)
    ok("there it is done", t.until("Made\\.") and t.until("1 file changed, no command since"), t.screen())
    ok("and where its reach changed, that is said", re.search("reach +can change files here only", h.run("show", "five-3")[1]), h.run("show", "five-3")[1])
    os.remove(h.dir + "/.config/skein/roles/edit.json")
    t.type("/show five")
    t.key("Enter", wait=0.4)

    # A role without files, for one new thread.
    roles = h.dir + "/.config/skein/roles/"
    json.dump({"routes": ["mock"], "system_prompt": "Talk."}, open(roles + "talk.json", "w"))
    before = t
    t = Window(h, desk=False)
    t.type("/role")
    ok("/role shows what each may read", t.until("sees no files · mock · Talk") and "can read this folder" in t.flat() and re.search("look +· chosen", t.screen()), t.screen())
    t.key("Down", wait=0.3)
    t.key("Enter", wait=0.4)
    ok("the one he chose stands where the next thread is described", "mock · on this computer · role talk · a new thread in" in t.flat(), t.screen())
    # From inside a thread, `/ask` begins a new one, and that is what the bottom row is about then.
    t.type("/show five")
    t.key("Enter", wait=0.4)
    t.type("/ask How are you?")
    ok("so it does wherever he begins one", "role talk · a new thread in" in t.flat(), t.screen())
    # Meanwhile the file says something else.
    json.dump({"routes": ["mock"], "system_prompt": "Talk.", "view": {"read": ["."]}}, open(roles + "talk.json", "w"))
    n = Model.asked
    t.key("Enter", wait=0.4)
    ok("what he was not shown does not begin", "settings have changed" in t.flat() and "How are you?" in t.screen() and Model.asked == n, t.screen())
    json.dump({"routes": ["mock"], "system_prompt": "Talk."}, open(roles + "talk.json", "w"))
    t.key("Enter", wait=0.4)
    ok("nor does it the other way round", Model.asked == n, t.screen())
    t.key("C-u")
    Model.replies[:] = ["Just talk."]
    t.type("/ask How are you?")
    t.key("Enter", wait=0)
    ok("the thread is in that role", t.until("Just talk.") and "role talk · sees no files" in t.flat(), t.screen())
    ok("and its model gets no tool", "tools" not in Model.bodies[-1] and Model.bodies[-1]["messages"][0]["content"] == "Talk.", Model.bodies[-1])
    t.close()
    t = Window(h, desk=False)
    ok("the one after it is as always", t.until("a new thread in") and "role talk" not in t.flat(), t.screen())
    t.close()
    os.remove(roles + "talk.json")
    t = before

    # A stop whose last record was never written still says how it ended.
    show = h.run("show", "-j", "five")[1].splitlines()
    alone = tempfile.mkdtemp(prefix="skein-cut-")
    cut = [l for l in show if json.loads(l)["event"] != "stopped"]
    ok("(it was stopped once)", len(cut) == len(show) - 1)
    open(alone + "/five", "w").write("\n".join(cut) + "\n")
    open(alone + "/list", "w").write(h.run("list", "-aj")[1])
    open(alone + "/skein", "w").write(f"#!/bin/sh\n[ $1 = list ] && exec cat {alone}/list\n[ $1 = model -o $1 = role ] && exit 1\nexec cat {alone}/five\n")
    os.chmod(alone + "/skein", 0o755)
    shutil.copy(BIN + "/skein-app", alone)
    before, t = t, Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.6)
    t.type("/show five")
    t.key("Enter", wait=0.4)
    ok("so it is in the application", "You stopped it while" in t.history(), t.history())
    t.close()
    # Whoever types on while it starts has pressed Enter all the same.
    t = Window(h, shell=True)
    t.type(f"sleep 1; {BIN}/skein-app")
    t.key("Enter", wait=0.2)
    t.type("/show five")
    t.key("Enter", wait=0)
    ok("Enter counts too that was pressed before it was there", t.until("Say something to five"), t.screen())
    t.key("C-d", wait=0.4)
    t.type(f"clear; sleep 1; {BIN}/skein-app")
    t.key("Enter", wait=0.2)
    t.type("two\nlines\n")
    ok("but several lines are only text", t.until(r"(?m)^% two\n  lines"), t.screen())
    t.key("C-c", wait=0.3)
    t.key("C-d", wait=0.4)
    t.close()
    t = before
    shutil.rmtree(alone)

    # What waits when he stops it.
    Model.hold.clear()
    Model.replies[:] = [("Long ", "story."), "Short, then."]
    t.type("Tell me all")
    t.key("Enter", wait=0)
    t.until("Long")
    t.type("Make it short")
    t.key("Enter", wait=0.4)
    t.key("C-c", wait=0.8)
    t.key("Enter", wait=0)
    ok("after a stop, unread words wait for him", t.until(r"(?m)^% Make it short +when you go on · /unsend"), t.screen())
    ok("the shell names them too", "nobody has read it yet:\n  Make it short" in h.run("show", "five")[1], h.run("show", "five")[1])
    t.type("/retry")
    ok("/retry says that they go along", "and read what you said" in t.flat(), t.screen())
    Model.hold.set()
    t.key("Enter", wait=0)
    ok("and they are answered", t.until("Short, then.") and said()[-2:] == ["Tell me all", "Make it short"] and "/unsend" not in t.screen(), t.screen())

    # He leaves in the middle, in every way there is.
    for i, how in enumerate(("Ctrl-D", "the window closes", "the application is killed")):
        Model.hold.clear()
        Model.replies[:] = [("Part ", f"and whole {i}.")]
        n = Model.asked
        t.type(f"Question {i}")
        t.key("Enter", wait=0)
        ok(f"({how}: it works)", t.until("Part"), t.screen())
        if how == "Ctrl-D":
            t.key("C-d", wait=0.4)
            ok("leaving says that work goes on", "1 goes on without you" in t.screen() and "EXIT 0" in t.screen(), t.screen())
        elif how == "the application is killed":
            t.murder()
        t.close()
        time.sleep(0.3)
        ok(f"{how}: nobody follows any more", not subprocess.run(["pgrep", "-f", "skein show -fj five"], capture_output=True).stdout)
        ok(f"{how}: the work goes on", row("five")["state"] == "working", row("five"))
        Model.hold.set()
        end = time.time() + 5
        while row("five")["state"] == "working" and time.time() < end:
            time.sleep(0.02)
        ok(f"{how}: and ends, having asked once", row("five")["answer"] == f"Part and whole {i}." and Model.asked == n + 1, row("five"))
        # From another folder: it is still about the first one, and so are its references.
        t = Window(h, folder="/usr", desk=False)
        t.type("/show five")
        t.key("Enter", wait=0.4)
        ok(f"{how}: it is there afterwards", f"and whole {i}." in t.screen(), t.screen())
    Model.replies[:] = ["Of course `lib/a.rs:7`."]
    t.type("From elsewhere")
    t.key("Enter", wait=0)
    ok("asked from another folder, it is about the first one", t.until("Of course") and h.work in json.dumps(Model.bodies[-1]["tools"]) and "/usr" not in json.dumps(Model.bodies[-1]["tools"]), t.screen())
    # An answer has references once it is complete.
    t.until(r"(?s)Of course.*●")
    t.key("Right", "Enter", wait=0.3)
    ok("and its references lead there", re.search(r"(?m)^› +7 .*step_7", t.screen()), t.screen())
    ok("on a page of the thread too, the context is in sight", "context 1.2k tokens" in t.flat(), t.screen())
    t.close()
    # The folder is another one by now, behind the same path.
    os.makedirs(h.dir + "/swapped/lib")
    open(h.dir + "/swapped/lib/a.rs", "w").write("swapped\n" * 20)
    os.rename(h.work, h.work + ".was")
    os.symlink(h.dir + "/swapped", h.work)
    t = Window(h, folder="/usr", desk=False)
    t.type("/show five")
    t.key("Enter", wait=0.4)
    there = "Of course" in t.screen()
    t.key("Right", "Enter", wait=0.3)
    ok("nor elsewhere, if the folder was replaced", there and "swapped" not in t.screen() and "step_7" not in t.screen(), t.screen())
    t.close()
    os.unlink(h.work)
    os.rename(h.work + ".was", h.work)

    # What cannot be sent is not lost, and the reason is given.
    role = h.dir + "/.config/skein/roles/look.json"
    old = open(role).read()
    t = Window(h, desk=False)
    open(role, "w").write("{")
    n = Model.asked
    t.type("Precious words")
    t.key("Enter", wait=0.5)
    ok("a question that cannot begin stays, with the reason", re.search(r"(?m)^% Precious words", t.screen()) and 'role "look"' in t.flat() and "EXIT" not in t.screen() and Model.asked == n, t.screen())
    open(role, "w").write(old)
    # Somebody else goes on with it while it stands open and still.
    t.key("C-u")
    t.type("/show five")
    t.key("Enter", wait=0.4)
    h.ask("five", "Meanwhile", replies=["Elsewhere."], word="reply")
    n = Model.asked
    t.type("Not knowing that")
    t.key("Enter", wait=0.6)
    ok("he does not answer what he has not seen", "since you looked" in t.flat() and re.search(r"(?m)^% Not knowing that", t.screen()) and "Elsewhere." in t.screen() and Model.asked == n, t.screen())
    Model.replies[:] = ["Now yes."]
    t.key("Enter", wait=0.2)
    t.key("Enter", wait=0)
    ok("then he can", t.until("Now yes.") and Model.asked == n + 1, t.screen())
    t.close()

    if sys.platform == "darwin":
        # A provider that says nothing for a while.
        Model.hold.clear()
        Model.replies[:] = [("Quiet ", "now.")]
        t = Window(h, desk=False, env="SKEIN_GOOSE=0")
        t.type("Are you there?")
        t.key("Enter", wait=0)
        t.until("Quiet")
        time.sleep(1)
        # Its own only: he may be using the same build in another window.
        app = measure.pid_in(t)
        pids = [app] + [int(p) for p in subprocess.run(["pgrep", "-P", str(app), "-f", "skein show -fj"], capture_output=True, text=True).stdout.split()]
        a = [measure.usage(p) for p in pids]
        time.sleep(8)
        b = [measure.usage(p) for p in pids]
        woke = [y[1] - x[1] for x, y in zip(a, b)]
        ok(f"following costs nothing while nothing happens: {woke} wakeups in 8 s", len(pids) == 2 and sum(woke) <= 1, (pids, a, b))
        Model.hold.set()
        ok("and it notices at once when something does", t.until("Quiet now."), t.screen())
        t.close()


def main(parts):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    for part in parts:
        globals()[part](f"http://127.0.0.1:{server.server_port}/v1")
    print(f"\n{len(check.failed)} failed" if check.failed else "\nall passed")
    return bool(check.failed)


# What takes about as long as another stands beside it. Each has a model, homes and terminals of its own.
PARTS = [["one_thread"], ["editing", "known", "typing"], ["choosing", "beginning", "manual", "many", "helping", "widening", "elsewhere", "roles"]]

if __name__ == "__main__":
    if sys.argv[2:]:
        sys.exit(main(sys.argv[2:]))
    runs = [subprocess.Popen([sys.executable, "-B", __file__, BIN, *p], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) for p in PARTS]
    ends = [(r.communicate()[0], r.returncode) for r in runs]
    print("".join(out.replace("\nall passed\n", "") for out, _ in ends))
    bad = sum(code != 0 for _, code in ends)
    print(f"\n{bad} of {len(ends)} parts failed" if bad else "\nall passed")
    sys.exit(bool(bad))
