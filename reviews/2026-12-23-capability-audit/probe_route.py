#!/usr/bin/env python3
"""Where does today's `skein` send a conversation, and what does it say about it?

Offline: a mock model on loopback, a home folder of its own, no real credential. Changes nothing in
the repository. Usage: python3 probe_route.py PATH/TO/skein
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

SKEIN = os.path.abspath(sys.argv[1])
SEEN, EXTRA = [], {}


class Mock(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        SEEN.append(body)
        raw = json.dumps({"id": "x", "model": body["model"], **EXTRA,
                          "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "ok"}}],
                          "usage": {"prompt_tokens": 5, "completion_tokens": 5}}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def log_message(self, *a):
        pass


server = HTTPServer(("127.0.0.1", 0), Mock)
threading.Thread(target=server.serve_forever, daemon=True).start()
root = Path(tempfile.mkdtemp(prefix="skein-route-"))
conf = root / "home/.config/skein"
for d in ("home/.config/skein/routes", "home/.config/skein/roles", "a", "b"):
    (root / d).mkdir(parents=True)
URL = f"http://127.0.0.1:{server.server_port}/v1"


def write(kind, name, **fields):
    (conf / f"{kind}/{name}.json").write_text(json.dumps(fields))


def ask(*args, folder="a"):
    return subprocess.run([SKEIN, "ask", *args], cwd=root / folder, capture_output=True, text=True, timeout=60,
                          env={"HOME": str(root / "home"), "PATH": "/usr/bin:/bin", "TMPDIR": os.environ.get("TMPDIR", "/tmp")})


for name in ("one", "two"):
    write("routes", name, base_url=URL, model=name, billing="local")
role = {"routes": ["one", "two"], "system_prompt": "First.", "view": {"read": ["."]}}
write("roles", "look", **role)
out = {}

first = ask("1")
thread = first.stderr.split("thread ")[1].split()[0]
ask("--thread", thread, "--route", "two", "2")
ask("--thread", thread, "3")
out["models_of_three_questions_after_switching_at_the_second"] = [b["model"] for b in SEEN]
out["the_third_request_carried_the_whole_conversation"] = len(SEEN[2]["messages"]) == 6

before = SEEN[-1]
write("roles", "look", **{**role, "system_prompt": "Second."})
ask("--thread", thread, "4", folder="b")
after = SEEN[-1]
out["an_edited_role_changes_the_prompt_of_a_running_thread"] = before["messages"][0] != after["messages"][0]
out["another_folder_changes_its_tool_description"] = before["tools"] != after["tools"]

write("routes", "flex", base_url=URL, model="m", billing="metered", provider_only=["google-ai-studio/flex"],
      expected_response_provider="Google AI Studio")
write("roles", "look", routes=["flex"])
EXTRA.update(provider="Google AI Studio", service_tier="default")
r = ask("5")
out["provider_sent"] = SEEN[-1].get("provider")
out["a_reply_from_another_tier"] = {"exit": r.returncode, "mentioned": "tier" in r.stderr or "default" in r.stderr}

for field, value in (("reasoning_effort", "low"), ("data_collection", "deny"), ("service_tier", "flex"), ("temperature", 0)):
    write("routes", "flex", base_url=URL, model="m", billing="metered", **{field: value})
    r = ask("6")
    out[f"{field}_on_a_metered_route"] = {"exit": r.returncode, "refused": "subscription routes" in r.stderr or "unknown field" in r.stderr}

print(json.dumps(out, indent=1))
Path(__file__).with_name("probe_route.json").write_text(json.dumps(out, indent=1) + "\n")
