#!/usr/bin/env python3
"""From a question to the screen, with the real `skein`, the real application and a model on this
computer that says what it is told to. Everything lives in a home folder of its own.

usage: real.py [FOLDER]     where both programs are; default: target/release
"""
import http.server, json, os, re, shutil, signal, subprocess, sys, tempfile, threading, time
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
    is written at once and the second when `hold` is set."""
    replies, asked, hold, bodies, wrote = [], 0, threading.Event(), [], 0

    def do_POST(self):
        Model.bodies.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        Model.asked += 1
        say = Model.replies.pop(0)
        first = ""
        if isinstance(say, tuple):
            first, say = say
        if say == "FAIL":
            self.send_response(503)
            self.send_header("Content-Length", "0")
            return self.end_headers()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        call = {"index": 0, "id": f"c{Model.asked}", "type": "function", "function": {"name": "exec", "arguments": json.dumps(say)}}
        parts = [{"tool_calls": [call]}] if isinstance(say, dict) else [{"content": first}, {"content": say}] if first else [{"content": say}]
        usage = {"prompt_tokens": 1200, "completion_tokens": 34, "total_tokens": 1234}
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
        self.wfile.write(b"data: " + json.dumps({"model": "mock", **v}).encode() + b"\n\n")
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

    def ask(self, *a, replies):
        Model.replies[:] = replies
        code, out, err = self.run("ask", *a)
        found = re.search(r"thread (\w+)", err)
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
            self.type("/desk")
            self.key("Enter", wait=0.3)

    def close(self):
        self.tmux("kill-server")

    def flat(self):
        return " ".join(self.screen().split())


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    h = Home(f"http://127.0.0.1:{server.server_port}/v1")
    open(h.work + "/lib/a.rs", "w").write("".join(f"fn step_{n}() {{}}\n" for n in range(1, 31)))

    t = Window(h, desk=False)
    ok("it begins with the question what to do", "What shall we do?" in t.screen(), t.screen())
    t.type("/desk")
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
    ok("in his words, with the answer and the state", "Where is step five?" in s and "Step 5 is at" in s and re.search(third + r"\s+failed", s) and "503" in s, s)
    t.type("/open " + first)
    t.key("Enter", wait=0.3)
    s = t.screen()
    ok("a conversation opens with what was done and said", "% Where is step five?" in s and "nl -ba lib/a.rs" in s and "fn step_5() {}" in s, s)
    t.key("Right", "Enter", wait=0.3)
    ok("a reference opens the file at its line", re.search(r"(?m)^› +5 .*step_5", t.screen()), t.screen())
    t.key("Escape", "Escape", wait=0.3)
    for word in ("/later x", "/name x", "/put-away", "/model x"):
        t.type(word)
        ok(f"{word}: not yet, and it says so", "comes later" in t.flat(), t.screen())
        t.key("Enter", "C-u")
    t.key("C-c")
    ok("Ctrl-C offers nothing it cannot do", "/stop" not in t.screen(), t.screen())
    t.type("/find zebracrossing")
    ok("find looks into conversations that were never opened", t.until(f"Enter opens {second}", 5), t.screen())
    t.key("Enter", wait=0.3)
    s = t.screen()
    ok("a model cannot steer the terminal, nor speak as Skein", "owned" not in t.tmux("display", "-p", "-t", "t", "#{pane_title}") and "zebracrossing" in s and not re.search(r"(?m)^\? forged", s), s)
    for page in ("/turns " + first, "/cost " + first, "/all " + first, "/refs " + first, "/help", "/desk"):
        t.type(page, wait=0.05)
        t.key("Enter", wait=0.2)
        ok(f"{page.split()[0]} shows a page", re.search(r"(?m)^%", t.screen()) and "EXIT" not in t.screen(), t.screen())
    t.key("C-d", wait=0.4)
    ok("leaving", "EXIT 0" in t.screen(), t.screen())
    t.close()
    ok("looking around wrote nothing and asked no model", h.everything() == before and Model.asked == asked, set(h.everything().items()) ^ set(before.items()))

    run = h.run
    code, desk, _ = run("desk")
    ok("desk in the shell", code == 0 and all(x in desk for x in (first, second, third, "Step 5 is at")) and "\x1b" not in desk, desk)
    data = json.loads(run("desk", "--json")[1])["assignments"]
    ok("and as data", [a["name"] for a in data] == [first, second, third] and data[0]["answer"] == said.strip() or data[0]["answer"] == said, data)
    ok("open without a terminal is the text of it", run("open", first)[1] == run("all", first)[1] and "Step 5 is at" in run("all", first)[1])
    ok("a beginning is enough for a name", run("open", first[:5])[1] == run("open", first)[1])
    ok("a hostile text is harmless there too", not re.search(r"[\x00-\x09\x0b-\x1f\x7f]", run("all", second)[1]), repr(run("all", second)[1]))
    ok("copy gives the answer as it was written", run("copy", first)[1].strip() == said.strip(), run("copy", first))
    ok("and its code", run("copy", first, "code")[1] == "fn step_5() {}\n", run("copy", first, "code"))
    ok("and an output", "step_30" in run("copy", first, "1")[1], run("copy", first, "1"))
    ok("refs: the line still says the same", run("refs", first)[0] == 0 and "The same text stands there" in run("refs", first)[1], run("refs", first))
    ok("find in the shell", second in run("find", "zebracrossing")[1] and first not in run("find", "zebracrossing")[1], run("find", "zebracrossing"))
    ok("cost: a number nobody reported is not zero", "of them an unknown number from the cache" in " ".join(run("cost", first)[1].split()), run("cost", first)[1])
    ok("cost: what this computer did costs nothing, and says so", "$0.000000000 for 2 requests" in " ".join(run("cost", first)[1].split()), run("cost", first)[1])
    for args in (["open", "nobody"], ["open"], ["desk", "x"], ["find"], ["cost", first, "x"], ["copy", first, "9"], ["open", "--jsn", first]):
        code, out, err = run(*args)
        ok(f"{' '.join(args)}: refused", code == 2 and not out and err.startswith("skein: "), (code, out, err))
    os.rename(h.work + "/lib/a.rs", h.work + "/lib/b.rs")
    ok("refs: a file that is gone gives exit code 1", run("refs", first)[0] == 1, run("refs", first))
    os.rename(h.work + "/lib/b.rs", h.work + "/lib/a.rs")

    # Work that goes on elsewhere while he looks.
    Model.replies[:] = [{"command": "ls lib"}, ("Late, ", "but here.")]
    Model.hold.clear()
    p = h.run("ask", "What takes long?", wait=False)
    while Model.asked < asked + 2:
        time.sleep(0.05)
    fourth = json.loads(run("desk", "--json")[1])["assignments"][-1]["name"]
    t = Window(h)
    ok("work in another window is seen", re.search(fourth + r"\s+working", t.screen()) and re.search(r"1 at work. As of \d\d:\d\d. Ctrl-L looks again.", t.screen()), t.screen())
    t.key("Enter", wait=0.3)
    ok("and what it has done so far, and is writing", "ls lib" in t.screen() and "Late," in t.screen() and re.search(r"writing .*since \d\d:\d\d", t.screen()) and "nothing is recorded" not in t.screen(), t.screen())
    lock = f"{h.state}/threads/look/{fourth}/writer.lock"
    os.chmod(lock, 0)
    text = " ".join(run("open", fourth)[1].split())
    ok("if it cannot be told whether it goes on, nothing says that it ended", "may still be going on" in text and "Stopped" not in text and "--resend" not in text, text)
    ok("nor that nothing is running", "1 unknown: " + fourth in run("desk")[1] and "Nothing is running" not in run("desk")[1], run("desk")[1])
    os.chmod(lock, 0o600)
    Model.hold.set()
    p.wait(30)
    ok("the open conversation goes on by itself", t.until("Late, but here."), t.screen())
    t.key("C-l", wait=0.4)
    s = t.history()
    ok("looking again changes nothing of it, and what was printed stays", s.count("Late, but here.") == 1 and s.count("│ ran      ls lib") == 1 and "thinking" not in t.screen(), s)
    t.key("Left", wait=0.3)
    ok("and so does the desk", re.search(fourth + r"\s+finished", t.screen()) and "Nothing is running." in t.screen(), t.screen())
    t.close()

    # Killed in the middle.
    Model.replies[:] = [("Too ", "late.")]
    Model.hold.clear()
    n = Model.asked
    p = h.run("ask", "What was lost?", wait=False)
    while Model.asked == n:
        time.sleep(0.05)
    p.send_signal(signal.SIGKILL)
    p.wait()
    fifth = json.loads(run("desk", "--json")[1])["assignments"][-1]
    ok("killed: stopped, and what is unknown is named", fifth["state"] == "stopped" and "nothing is recorded about how it ended" in fifth["detail"], fifth)
    t = Window(h, args="open " + fifth["name"])
    ok("skein open in a terminal opens it there", "/again sends the last request once more, which may already count" in t.flat() and "nothing is recorded" in t.flat(), t.screen())
    go_on = fifth["go_on"][0]["command"].split()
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
    name = json.loads(run("desk", "--json")[1])["assignments"][-1]["name"]
    records = lambda: json.loads(run("export", "--thread", f"{h.state}/threads/look/{name}")[1])["records"]
    while not any(r.get("effect", {}).get("effect") == "tool" for r in records()):
        time.sleep(0.05)
    p.send_signal(signal.SIGKILL)
    p.wait()
    Model.replies[:] = ["Went on without it."]
    code, _, err = run("ask", "--thread", name)
    t = Window(h, args="open " + name)
    s = t.screen()
    ok("after a lost command the conversation goes on to its end", code == 0 and "outcome unknown" in s and "Went on without it." in s, err + s)

    t.type("/1")
    t.key("Enter", wait=0.3)
    ok("how long it took is unknown too, and not zero", re.search(r"(?m)^  outcome unknown$", t.screen()) and t.screen().startswith("ran"), t.screen())
    t.key("Escape", wait=0.3)

    # Another window goes on with it meanwhile.
    h.ask("--thread", name, "And then?", replies=["Newer words."])
    t.type("/all")
    t.key("Enter", wait=0.4)
    ok("every page of a conversation is asked for anew, and says when", "Newer words." in t.screen() and re.search(r"as of \d\d:\d\d", t.screen()), t.screen())
    t.close()

    journal = f"{h.state}/threads/look/{second}/journal.hlog"
    whole = open(journal, "rb").read()
    open(journal, "wb").write(whole[:-7])
    t = Window(h)
    ok("a damaged record is named on the desk", re.search(second + r"\s+damaged", t.screen()) and "1 damaged: " + second in t.screen(), t.screen())
    t.type("/open " + second)
    t.key("Enter", wait=0.3)
    ok("and shown as far as it can be read", "The record is damaged" in t.flat() and "skein recover" in t.flat(), t.screen())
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
    ok("called in the shell, she comes back", run("goose")[1] == "Gossamer is back.\n")
    t = Window(h, h=40)
    ok("to the screen as well", pixels(t), t.screen())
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
    r = subprocess.run([alone + "/skein-app", "desk"], env=h.env, capture_output=True, text=True)
    ok("the application without skein says what is missing", r.returncode == 2 and "/skein:" in r.stderr, r)
    for what, prints in (("another version", '{"skein_desk": 2, "assignments": []}'), ("no data", "hello")):
        open(alone + "/skein", "w").write(f"#!/bin/sh\necho '{prints}'\n")
        os.chmod(alone + "/skein", 0o755)
        r = subprocess.run([alone + "/skein-app", "desk"], env=h.env, capture_output=True, text=True)
        ok(f"{what} is refused, not guessed at", r.returncode == 2 and not r.stdout, r)
    row = {"name": "x", "role": "look", "state": "finished", "detail": None, "asked": "q", "answer": "a", "began_unix_ms": 1, "changed_unix_ms": 1, "go_on": [], "folder": None, "resend": False, "records": 1}
    for gone in ("name", "role", "state", "asked", "changed_unix_ms", "go_on"):
        part = {k: v for k, v in row.items() if k != gone}
        open(alone + "/skein", "w").write("#!/bin/sh\necho '" + json.dumps({"skein_desk": 1, "assignments": [part]}) + "'\n")
        r = subprocess.run([alone + "/skein-app", "desk"], env=h.env, capture_output=True, text=True)
        ok(f"an assignment without {gone} is refused", r.returncode == 2 and gone in r.stderr and not r.stdout, r)
    json.dump({"skein_desk": 1, "assignments": [row]}, open(alone + "/desk", "w"))
    stands = lambda r: json.dumps({"v": 1, "thread": "0" * 32, "event": "state", **r}) + "\n"
    open(alone + "/x", "w").write(check.told([{"kind": "open"}, {"kind": "say", "text": "q"}]))
    open(alone + "/skein", "w").write(f"#!/bin/sh\n[ $1 = desk ] && exec cat {alone}/desk\nexec cat {alone}/$2\n")
    r = subprocess.run([alone + "/skein-app", "open", "x"], env=h.env, capture_output=True, text=True)
    ok("a conversation that does not say how it stands is refused", r.returncode == 2 and "how things stand" in r.stderr and not r.stdout, r)

    # Records as odd as a journal can hold: a plan and a paid route, a time far ahead, sums too large.
    model = lambda i, api: {"kind": "intent", "id": i, "effect": {"effect": "model", "api": api, "base_url": "http://x", "params": {"model": "m"}}}
    done = lambda i, bill, ms=5: {"kind": "receipt", "id": i, "duration_ms": ms, "outcome": {"outcome": "model", "status": "completed", "text": f"answer {i}", "tool_calls": [], "billing": bill}}
    say = lambda t: {"kind": "say", "text": t}
    odd = {
        "mixed": [say("q"), model("a", "responses"), done("a", {"status": "not_metered"}), say("r"), model("b", "chat"), {"event": "lost", "id": "b", "cost": {"kind": "unknown"}}, {"event": "stopped", "reason": "broke_off", "why": "x"}],
        "ahead": [say("q"), model("a", "chat"), done("a", {"status": "settled", "cost_picos": 2**63}, 2**63), say("r"), model("b", "chat"), done("b", {"status": "settled", "cost_picos": 2**63}, 2**63)],
        "guess": [say("q"), model("a", "chat"), done("a", {"status": "settled", "cost_picos": 2**63}, 1500)] + [x for i in "bcd" for x in (say(i), model(i, "chat"), done(i, {"status": "unknown", "reason": "x"}, 1500))],
        "quick": [say("q"), {"kind": "intent", "id": "t", "effect": {"effect": "tool", "function": {"name": "exec", "arguments": json.dumps({"command": "ls"})}}}, {"kind": "receipt", "id": "t", "duration_ms": 0, "outcome": {"outcome": "tool", "ran": True, "error": None, "content": json.dumps({"exit_code": 0, "output": "x"})}}, model("a", "chat"), done("a", {"status": "unknown", "reason": "x"})],
        "later": [say("laterword"), model("a", "chat"), done("a", {"status": "unknown", "reason": "x"})],
    }
    rows = [{**row, "name": n, "began_unix_ms": i + 1} for i, n in enumerate(odd)]
    json.dump({"skein_desk": 1, "assignments": rows}, open(alone + "/desk", "w"))
    for r, (n, records) in zip(rows, odd.items()):
        open(f"{alone}/{n}", "w").write(check.told([{"kind": "open"}] + records) + stands(r))
    open(alone + "/skein", "w").write(f"#!/bin/sh\n[ $1 = desk ] && exec cat {alone}/desk\nexec cat {alone}/$2\n")
    app = lambda *a: subprocess.run([alone + "/skein-app", *a], env=h.env, capture_output=True, text=True)
    cost = " ".join(app("cost", "mixed").stdout.split())
    ok("a lost request on a paid route is unknown, whatever a plan did before", "Unknown 1 request" in cost and "On your plan 1 request," in cost, cost)
    ok("a time far ahead hides nothing, neither there nor elsewhere", "answer b" in app("all", "ahead").stdout and "later" in app("find", "laterword").stdout, app("find", "laterword"))
    ok("nor does it invent how long something took", app("all", "ahead").stdout.count("2562047788015 h") == 2, app("all", "ahead").stdout)
    ok("an estimate too large does not come out as nothing", "~$18446744.07" in app("cost", "guess").stdout, app("cost", "guess").stdout)
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app open quick")
    t.key("Enter", wait=0.6)
    t.type("/1")
    t.key("Enter", wait=0.4)
    ok("a recorded zero is shown as one", "exit 0 · 0 ms" in t.screen(), t.screen())
    t.close()
    ok("sums too large do not wrap round to small ones", "$18446744.07" in app("cost", "ahead").stdout, app("cost", "ahead").stdout)

    # A slow reading for a search ends after a newer one of the same conversation.
    old, new = {**row, "name": "x"}, {**row, "name": "x", "answer": "NEWER", "changed_unix_ms": 2}
    talk = lambda *r: check.told([{"kind": "open"}, say("q"), model("a", "chat"), done("a", {"status": "unknown", "reason": "x"}), *r])
    more = [say("r"), model("b", "chat"), {**done("b", {"status": "unknown", "reason": "x"}), "outcome": {"outcome": "model", "status": "completed", "text": "NEWER", "tool_calls": [], "billing": {"status": "unknown", "reason": "x"}}}]
    json.dump({"skein_desk": 1, "assignments": [old]}, open(alone + "/desk", "w"))
    open(alone + "/old", "w").write(talk() + stands(old))
    open(alone + "/new", "w").write(talk(*more) + stands(new))
    open(alone + "/skein", "w").write(f"#!/bin/sh\ncd {alone}\n[ $1 = desk ] && exec cat desk\nmkdir once 2>/dev/null && {{ sleep 1.5; exec cat old; }}\nexec cat new\n")
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.5)
    t.type("/find q")
    t.key("C-u")
    t.type("/open x")
    t.key("Enter", wait=2)
    t.key("C-l", wait=0.4)
    ok("an older reading does not replace a newer one, nor print it twice", t.history().count("NEWER") == 1, t.history())
    t.close()
    # The same, but the older reading failed.
    os.rmdir(alone + "/once")
    open(alone + "/skein", "w").write(f"#!/bin/sh\ncd {alone}\n[ $1 = desk ] && exec cat desk\nmkdir once 2>/dev/null && {{ sleep 1.5; exit 1; }}\nexec cat new\n")
    t = Window(h, shell=True)
    t.type(f"{alone}/skein-app")
    t.key("Enter", wait=0.5)
    t.type("/find q")
    t.key("C-u")
    t.type("/open x")
    t.key("Enter", wait=2)
    t.type("/find q")
    ok("a failure that is out of date is forgotten", t.until("Enter opens", 3) and "not every conversation" not in t.flat(), t.screen())
    t.close()
    shutil.rmtree(alone)
    shutil.rmtree(h.dir)


def acting(h):
    """Asking, going on, stopping and leaving, all from the application."""
    row = lambda name: next(a for a in json.loads(h.run("desk", "--json")[1])["assignments"] if a["name"] == name)
    said = lambda: [m["content"] for m in Model.bodies[-1]["messages"] if m["role"] == "user"]
    t = Window(h, desk=False)
    n = Model.asked
    Model.hold.clear()
    Model.replies[:] = [("See `lib/a.rs:5`.\n\nAnd ", "that is all."), "You are welcome."]
    t.type("Where is five?")
    ok("before Enter it says what will begin, and where", "Enter starts this as a new assignment in " in t.flat() and "/work: five" in t.flat(), t.screen())
    t.key("Enter", wait=0)
    ok("the first words stand there while the rest is written", t.until("See `?lib/a.rs:5"), t.screen())
    late = time.time() - Model.wrote
    ok(f"and soon: {late * 1000:.0f} ms after the model wrote them", late < 0.2, late)
    ok("nothing pretends to be older than it is", t.until("writing .*since") and "as of" not in t.screen(), t.screen())
    t.type("Thanks!")
    ok("words typed meanwhile stay, and it says so", "five is at work. Your words stay here, not sent, until it is done." in t.flat(), t.screen())
    t.key("Enter", wait=0.2)
    ok("also after Enter", re.search(r"(?m)^% Thanks!", t.screen()) and Model.asked == n + 1, t.screen())
    Model.hold.set()
    ok("the rest arrives by itself, and then they can go", t.until("that is all") and t.until("Enter sends this to five"), t.screen())
    ok("still there, still his to send", re.search(r"(?m)^% Thanks!", t.screen()) and Model.asked == n + 1, t.screen())
    t.key("Enter", wait=0)
    ok("sent, once, and answered", t.until("You are welcome.") and Model.asked == n + 2 and said() == ["Where is five?", "Thanks!"], t.screen())
    export = json.loads(h.run("export", "--thread", f"{h.state}/threads/look/five")[1])["records"]
    ok("on record as the owner's words", [r["by"] for r in export if r["kind"] == "say"] == ["owner", "owner"], export)

    Model.hold.clear()
    Model.replies[:] = [("Going ", "nowhere."), "Here again."]
    t.type("Take your time")
    t.key("Enter", wait=0)
    ok("(it works)", t.until("Going"), t.screen())
    t.key("C-c")
    ok("Ctrl-C offers to stop, and says what may be paid for", "Enter stops five" in t.flat() and "1 request already sent may still be paid for" in t.flat(), t.screen())
    time.sleep(0.8)
    t.key("Enter", wait=0)
    ok("stopped", t.until("Stopped: you stopped it") and row("five")["state"] == "stopped", t.screen())
    ok("what had come is kept, and marked", "Going" in t.history(), t.history())
    t.type("/again")
    ok("again says that it sends something twice", "may already count" in t.flat(), t.screen())
    Model.hold.set()
    t.key("Enter", wait=0)
    ok("and goes on", t.until("Here again."), t.screen())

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
            subprocess.run(["pkill", "-9", "-f", BIN + "/skein-app"])
            time.sleep(0.2)
        t.close()
        time.sleep(0.3)
        ok(f"{how}: nobody follows any more", not subprocess.run(["pgrep", "-f", "skein watch five"], capture_output=True).stdout)
        ok(f"{how}: the work goes on", row("five")["state"] == "working", row("five"))
        Model.hold.set()
        end = time.time() + 5
        while row("five")["state"] == "working" and time.time() < end:
            time.sleep(0.02)
        ok(f"{how}: and ends, having asked once", row("five")["answer"] == f"Part and whole {i}." and Model.asked == n + 1, row("five"))
        # From another folder: it is still about the first one, and so are its references.
        t = Window(h, args="open five", folder="/usr")
        ok(f"{how}: it is there afterwards", f"and whole {i}." in t.screen(), t.screen())
    Model.replies[:] = ["Of course `lib/a.rs:7`."]
    t.type("From elsewhere")
    t.key("Enter", wait=0)
    ok("asked from another folder, it is about the first one", t.until("Of course") and h.work in json.dumps(Model.bodies[-1]["tools"]) and "/usr" not in json.dumps(Model.bodies[-1]["tools"]), t.screen())
    # An answer has references once it is complete.
    t.until(r"(?s)Of course.*●")
    t.key("Right", "Enter", wait=0.3)
    ok("and its references lead there", re.search(r"(?m)^› +7 .*step_7", t.screen()), t.screen())
    t.close()
    # The folder is another one by now, behind the same path.
    os.makedirs(h.dir + "/swapped/lib")
    open(h.dir + "/swapped/lib/a.rs", "w").write("swapped\n" * 20)
    os.rename(h.work, h.work + ".was")
    os.symlink(h.dir + "/swapped", h.work)
    t = Window(h, args="open five", folder="/usr")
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
    t.type("/open five")
    t.key("Enter", wait=0.4)
    h.ask("--thread", "five", "Meanwhile", replies=["Elsewhere."])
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
        name = json.loads(h.run("desk", "--json")[1])["assignments"][-1]["name"]
        pids = [int(p) for p in subprocess.run(["pgrep", "-f", f"{BIN}/skein-app$|skein watch {name}"], capture_output=True, text=True).stdout.split()]
        a = [measure.usage(p) for p in pids]
        time.sleep(8)
        b = [measure.usage(p) for p in pids]
        woke = [y[1] - x[1] for x, y in zip(a, b)]
        ok(f"following costs nothing while nothing happens: {woke} wakeups in 8 s", len(pids) == 2 and sum(woke) <= 1, (pids, a, b))
        Model.hold.set()
        ok("and it notices at once when something does", t.until("Quiet now."), t.screen())
        t.close()


if __name__ == "__main__":
    main()
    print(f"\n{len(check.failed)} failed" if check.failed else "\nall passed")
    sys.exit(bool(check.failed))
