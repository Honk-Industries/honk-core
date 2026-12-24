#!/usr/bin/env python3
"""How does today's `skein` behave as a Unix command?

Offline: a mock model on loopback, a home folder of its own, no real credential. Changes nothing in
the repository. Usage: python3 probe_unix.py PATH/TO/skein
"""

import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SKEIN = os.path.abspath(sys.argv[1])
SEEN = []
MODE = {"delay": 0.0, "status": 200, "text": "answer"}


class Mock(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        SEEN.append(body)
        time.sleep(MODE["delay"])
        reply = {
            "id": "x", "model": body["model"],
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": MODE["text"]}}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10, "cost": 0},
        }
        raw = json.dumps(reply if MODE["status"] == 200 else {"error": {"message": "no"}}).encode()
        try:
            self.send_response(MODE["status"])
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, *a):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), Mock)
threading.Thread(target=server.serve_forever, daemon=True).start()
root = Path(tempfile.mkdtemp(prefix="skein-probe-"))
home = root / "home"
work = root / "work"
work.mkdir()
(work / "a.txt").write_text("one\n")
conf = home / ".config/skein"
(conf / "routes").mkdir(parents=True)
(conf / "roles").mkdir()
route = {"base_url": f"http://127.0.0.1:{server.server_port}/v1", "model": "mock", "billing": "local"}


def role(**limits):
    base = {"max_requests": 3, "max_tool_calls": 3, "max_wall_seconds": 60}
    base.update(limits)
    (conf / "roles/look.json").write_text(json.dumps(
        {"routes": ["mock"], "view": {"read": ["."]}, "limits": base}))


(conf / "routes/mock.json").write_text(json.dumps(route))
role()
env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "TMPDIR": os.environ.get("TMPDIR", "/tmp")}
RESULT = {}


def run(*args, stdin=None, **kw):
    return subprocess.run([SKEIN, *args], cwd=work, env=env, input=stdin, capture_output=True,
                          text=True, timeout=60, **kw)


def note(name, **facts):
    RESULT[name] = facts
    print(f"{name}\n    " + "\n    ".join(f"{k}: {v}" for k, v in facts.items()))


# 1. Standard input beside a question
SEEN.clear()
r = run("ask", "Review this", stdin="PIPED-CONTENT\n")
note("stdin_beside_a_question", exit=r.returncode, reached_the_model="PIPED-CONTENT" in json.dumps(SEEN),
     said_so="stdin" in r.stderr or "standard input" in r.stderr)

# 2. The question itself on standard input
r = run("ask", stdin="What is here?\n")
note("question_on_stdin", exit=r.returncode, first_line=r.stderr.splitlines()[0][:80])
r = run("ask", "-", stdin="What is here?\n")
note("dash_as_question", exit=r.returncode, sent=json.dumps(SEEN[-1]["messages"][-1])[:80])

# 3. A closed pipe
MODE["text"] = "line\n" * 40000
p = subprocess.Popen(f"'{SKEIN}' ask 'long' 2>err.txt | head -1; echo ${{PIPESTATUS[0]}}", shell=True,
                     executable="/bin/bash", cwd=work, env=env, stdout=subprocess.PIPE, text=True)
out = p.communicate(timeout=60)[0].split()
note("closed_pipe", skein_exit=out[-1], panicked="panicked" in (work / "err.txt").read_text())
MODE["text"] = "answer"

# 4. Exit codes for different endings
codes = {"answered": run("ask", "q").returncode, "unknown_flag": run("ask", "--nope", "x", "q").returncode,
         "unknown_role": run("ask", "--role", "nobody", "q").returncode}
MODE["status"] = 500
codes["provider_error"] = run("ask", "q").returncode
MODE["status"] = 200
role(max_requests=1)
codes["no_question"] = run("ask").returncode
role()
note("exit_codes", **codes)

# 5. Machine-readable answer from `ask`, and a list of threads
note("ask_json", exit=run("ask", "--json", "x", "q").returncode)
note("list_threads", exit=run("threads").returncode, message=run("threads").stderr.strip())

# 6. The terminal closes while the model is working
MODE["delay"] = 4
p = subprocess.Popen([SKEIN, "ask", "slow"], cwd=work, env=env, stdout=subprocess.PIPE,
                     stderr=subprocess.PIPE, text=True, start_new_session=True)
time.sleep(1.5)
ps = subprocess.run(["ps", "-o", "args=", "-p", str(p.pid)], capture_output=True, text=True).stdout
p.send_signal(signal.SIGHUP)
_, err = p.communicate(timeout=30)
name = err.split("thread ")[1].split()[0]
again = run("ask", "--thread", name)
note("hangup_during_a_request", ended_by_signal=-p.returncode, question_visible_in_ps="slow" in ps,
     going_on_exit=again.returncode, going_on_says=again.stderr.strip().splitlines()[-1][:110])

# 7. A second message while the first is being answered
p = subprocess.Popen([SKEIN, "ask", "first"], cwd=work, env=env, stdout=subprocess.PIPE,
                     stderr=subprocess.PIPE, text=True)
time.sleep(1.0)
running = max((home / ".local/state/skein/threads/look").iterdir(), key=lambda d: d.stat().st_ctime)
second = run("ask", "--thread", running.name, "second")
note("message_while_running", exit=second.returncode,
     says=[x for x in second.stderr.splitlines() if x.startswith("ERROR")][0][:110])
p.communicate(timeout=30)
MODE["delay"] = 0

# 8. The longest run and the longest command a role may ask for
role(max_wall_seconds=7200)
r = run("ask", "q")
note("two_hour_run", exit=r.returncode, says=r.stderr.strip().splitlines()[-1][:140])
role()

# 9. Which facts a finished journal holds
run("ask", "last")
last = max((home / ".local/state/skein/threads/look").iterdir(), key=lambda d: d.stat().st_mtime)
t = json.loads(run("export", "--thread", str(last)).stdout)["records"]
flat = json.dumps(t)
note("journal_facts", kinds=[r["kind"] for r in t], records_with_a_time=sum("unix_ms" in r for r in t),
     folder_recorded=str(work) in flat, route_name_recorded='"route"' in flat,
     program_version_recorded="version" in flat, who_spoke_recorded=any(
         k in t[1] for k in ("by", "from", "origin", "author")))

Path(__file__).with_name("probe_unix.json").write_text(json.dumps(RESULT, indent=1) + "\n")
