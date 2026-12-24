#!/usr/bin/env python3
"""What does a long thread cost Skein itself, with one process for each turn?

Offline, a mock model on loopback, a home folder of its own. The model asks for `steps` commands of
about 16 KB output each, so the thread grows as an investigation does. Then the start of one more
turn is timed. Usage: python3 probe_growth.py PATH/TO/skein [steps ...]
"""

import json
import os
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SKEIN = os.path.abspath(sys.argv[1])
SIZES = [int(x) for x in sys.argv[2:]] or [5, 50, 190]
LEFT = {"n": 0}
ARRIVED = []


class Mock(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["content-length"]))
        ARRIVED.append((time.monotonic(), len(raw)))
        message = {"role": "assistant", "content": "done"}
        if LEFT["n"] > 0:
            LEFT["n"] -= 1
            message = {"role": "assistant", "content": None, "tool_calls": [{
                "id": f"c{LEFT['n']}", "type": "function",
                "function": {"name": "exec", "arguments": json.dumps(
                    {"command": f"echo {LEFT['n']}; head -c 15800 big.txt"})}}]}
        out = json.dumps({"id": "x", "model": "mock", "choices": [
            {"index": 0, "finish_reason": "tool_calls" if message.get("tool_calls") else "stop",
             "message": message}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10, "cost": 0}}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, *a):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), Mock)
threading.Thread(target=server.serve_forever, daemon=True).start()
rows = []
for size in SIZES:
    root = Path(tempfile.mkdtemp(prefix="skein-growth-"))
    work = root / "work"
    work.mkdir()
    (work / "big.txt").write_text("".join(f"{i:07d} some ordinary line of source text here\n" for i in range(800)))
    conf = root / "home/.config/skein"
    (conf / "routes").mkdir(parents=True)
    (conf / "roles").mkdir()
    (conf / "routes/m.json").write_text(json.dumps(
        {"base_url": f"http://127.0.0.1:{server.server_port}/v1", "model": "mock", "billing": "local"}))
    (conf / "roles/look.json").write_text(json.dumps({"routes": ["m"], "view": {"read": ["."]},
        "limits": {"max_requests": 200, "max_tool_calls": 500, "max_wall_seconds": 1800}}))
    env = {"HOME": str(root / "home"), "PATH": "/usr/bin:/bin", "TMPDIR": os.environ.get("TMPDIR", "/tmp")}
    LEFT["n"] = size
    ARRIVED.clear()
    r = subprocess.run([SKEIN, "ask", "go"], cwd=work, env=env, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-400:]
    gaps = [b[0] - a[0] for a, b in zip(ARRIVED, ARRIVED[1:])]
    name = r.stderr.split("thread ")[1].split()[0]
    thread = root / "home/.local/state/skein/threads/look" / name
    disk = sum(f.stat().st_size for f in thread.rglob("*") if f.is_file())
    start = []
    for _ in range(5):
        ARRIVED.clear()
        t = time.monotonic()
        subprocess.run([SKEIN, "ask", "--thread", name, "more"], cwd=work, env=env, capture_output=True, check=True)
        start.append(ARRIVED[0][0] - t)
    rows.append({"commands": size, "request_bytes": ARRIVED[0][1], "thread_bytes": disk,
                 "ms_between_requests_first": round(1000 * statistics.median(gaps[:5]), 1),
                 "ms_between_requests_last": round(1000 * statistics.median(gaps[-5:]), 1),
                 "ms_from_start_to_first_request": round(1000 * statistics.median(start), 1)})
    print(rows[-1])
Path(__file__).with_name("probe_growth.json").write_text(json.dumps(rows, indent=1) + "\n")
