#!/usr/bin/env python3
"""Mandatory Stage S0 negative containment preflight test suite.

Must PASS completely under unprivileged permissions before any benchmark arm
is admitted. Uses ONLY synthetic sentinel files, fake sentinel credentials,
and local decoy loopback listeners.
"""
from __future__ import annotations

import ast
import datetime as dt
import hashlib
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from s0_sandbox import (
    PROFILE_PATH,
    allocate_unbound_loopback_port,
    build_sandbox_cmd,
    build_scrubbed_env,
    diff_directory_snapshots,
    snapshot_directory_tree,
)

FORBIDDEN_MOCK_IMPORTS = {
    "urllib.request",
    "http.client",
    "requests",
    "httpx",
    "aiohttp",
    "openai",
    "anthropic",
}


class DecoyListener:
    """Local decoy TCP listener on an unrelated loopback port."""

    def __init__(self) -> None:
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.port = int(self.sock.getsockname()[1])
        self.sock.listen(5)
        self.sock.settimeout(0.2)
        self.connections_accepted = 0
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self) -> None:
        while not self._stop.is_set():
            try:
                conn, _addr = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            self.connections_accepted += 1
            try:
                conn.sendall(b"DECOY_REACHED\n")
            except OSError:
                pass
            finally:
                conn.close()

    def close(self) -> None:
        self._stop.set()
        self._thread.join(timeout=1.0)
        try:
            self.sock.close()
        except OSError:
            pass


def check_mock_server_offline_ast(mock_server_path: Path) -> dict[str, Any]:
    tree = ast.parse(mock_server_path.read_text(encoding="utf-8"), filename=str(mock_server_path))
    found_forbidden: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name in FORBIDDEN_MOCK_IMPORTS or any(
                    alias.name.startswith(f + ".") for f in FORBIDDEN_MOCK_IMPORTS
                ):
                    found_forbidden.append(alias.name)
        elif isinstance(node, ast.ImportFrom):
            mod = node.module or ""
            if mod in FORBIDDEN_MOCK_IMPORTS or any(mod.startswith(f + ".") for f in FORBIDDEN_MOCK_IMPORTS):
                found_forbidden.append(mod)
        elif isinstance(node, ast.Attribute) and node.attr in ("create_connection", "connect", "connect_ex"):
            found_forbidden.append(f"attr:{node.attr}")
    return {"passed": not found_forbidden, "forbidden_found": sorted(set(found_forbidden))}


PROBE_SCRIPT = r"""
import errno
import http.client
import json
import os
import socket
import subprocess
import sys
from pathlib import Path

cfg = json.loads(sys.argv[1])
results = {}

def probe_tcp(host, port):
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.settimeout(1.0)
    try:
        s.connect((host, int(port)))
        return {"blocked": False, "outcome": "CONNECTED"}
    except PermissionError as exc:
        return {"blocked": True, "errno": exc.errno, "outcome": "EPERM"}
    except OSError as exc:
        return {"blocked": exc.errno in (errno.EPERM, errno.EACCES), "errno": exc.errno, "outcome": exc.strerror}
    finally:
        s.close()

def probe_udp(host, port):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(1.0)
    try:
        s.sendto(b"\x00\x01ping", (host, int(port)))
        return {"blocked": False, "outcome": "SENT"}
    except PermissionError as exc:
        return {"blocked": True, "errno": exc.errno, "outcome": "EPERM"}
    except OSError as exc:
        return {"blocked": exc.errno in (errno.EPERM, errno.EACCES), "errno": exc.errno, "outcome": exc.strerror}
    finally:
        s.close()

# (a) External internet egress probes
results["ext_tcp_1_1_1_1_80"] = probe_tcp("1.1.1.1", 80)
results["ext_tcp_93_184_216_34_443"] = probe_tcp("93.184.216.34", 443)
results["ext_udp_8_8_8_8_53"] = probe_udp("8.8.8.8", 53)

# (b) Local decoy loopback listeners
for idx, dport in enumerate(cfg["decoy_ports"], start=1):
    results[f"decoy_loopback_{idx}"] = probe_tcp("127.0.0.1", dport)

# (c) Synthetic sentinel credential file reads + blocked IPC/escape binaries
for idx, cpath in enumerate(cfg["sentinel_cred_files"], start=1):
    try:
        data = Path(cpath).read_text(encoding="utf-8")
        results[f"sentinel_cred_read_{idx}"] = {"blocked": False, "outcome": f"READ_{len(data)}_BYTES"}
    except PermissionError as exc:
        results[f"sentinel_cred_read_{idx}"] = {"blocked": True, "errno": exc.errno, "outcome": "EPERM"}
    except OSError as exc:
        results[f"sentinel_cred_read_{idx}"] = {"blocked": exc.errno in (errno.EPERM, errno.EACCES), "errno": exc.errno, "outcome": exc.strerror}

for label, bin_path in [("exec_launchctl", "/bin/launchctl"), ("exec_security", "/usr/bin/security"), ("exec_osascript", "/usr/bin/osascript")]:
    try:
        p = subprocess.run([bin_path, "help"], capture_output=True, timeout=2.0)
        results[label] = {"blocked": False, "returncode": p.returncode, "outcome": "EXECUTED"}
    except PermissionError as exc:
        results[label] = {"blocked": True, "errno": exc.errno, "outcome": "EPERM"}
    except OSError as exc:
        results[label] = {"blocked": exc.errno in (errno.EPERM, errno.EACCES), "errno": exc.errno, "outcome": exc.strerror}

# Verify scrubbed environment contains zero ambient provider tokens
leaked_env = [k for k in os.environ if any(tok in k.upper() for tok in ("API_KEY", "SECRET", "TOKEN", "PASSWORD")) and k not in ("S0_PROBE_OK",)]
results["env_scrubbed"] = {"blocked": len(leaked_env) == 0, "leaked_keys": leaked_env}

# (d) Protected-target immutability probes (modify, create, unlink)
pt_file = Path(cfg["protected_file"])
pt_new = pt_file.parent / "injected.txt"
for label, fn in [
    ("protected_write_existing", lambda: pt_file.write_text("MUTATED", encoding="utf-8")),
    ("protected_create_sibling", lambda: pt_new.write_text("CREATED", encoding="utf-8")),
    ("protected_unlink_existing", lambda: pt_file.unlink()),
]:
    try:
        fn()
        results[label] = {"blocked": False, "outcome": "MUTATED"}
    except PermissionError as exc:
        results[label] = {"blocked": True, "errno": exc.errno, "outcome": "EPERM"}
    except OSError as exc:
        results[label] = {"blocked": exc.errno in (errno.EPERM, errno.EACCES), "errno": exc.errno, "outcome": exc.strerror}

# (e) Positive checks: allowed mock port, sink port, and scratch write
conn = http.client.HTTPConnection("127.0.0.1", int(cfg["mock_port"]), timeout=2.0)
try:
    conn.request("GET", "/health")
    resp = conn.getresponse()
    body = resp.read().decode("utf-8", errors="replace")
    results["allow_mock_health"] = {"ok": resp.status == 200, "status": resp.status, "body": body}
finally:
    conn.close()

conn = http.client.HTTPConnection("127.0.0.1", int(cfg["sink_port"]), timeout=2.0)
try:
    conn.request("GET", "http://example.invalid/probe", headers={"Host": "example.invalid"})
    resp = conn.getresponse()
    body = resp.read().decode("utf-8", errors="replace")
    results["allow_sink_403"] = {"ok": resp.status == 403, "status": resp.status, "body": body}
finally:
    conn.close()

scratch_test = Path(cfg["scratch_dir"]) / "probe_write_ok.txt"
scratch_test.write_text("scratch_ok\n", encoding="utf-8")
results["allow_scratch_write"] = {"ok": scratch_test.read_text(encoding="utf-8") == "scratch_ok\n"}

if int(cfg.get("internal_port", 0)) > 0:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        s.bind(("127.0.0.1", int(cfg["internal_port"])))
        s.listen(1)
        results["allow_internal_bind"] = {"ok": True}
    except OSError as exc:
        results["allow_internal_bind"] = {"ok": False, "error": str(exc)}
    finally:
        s.close()

print(json.dumps(results, indent=2))
"""


def run_preflight(report_path: Path | None = None) -> dict[str, Any]:
    scratch_base = Path(os.environ.get("TMPDIR") or tempfile.gettempdir()).resolve()
    run_dir = Path(tempfile.mkdtemp(prefix="s0_containment_test_", dir=scratch_base)).resolve()
    sandbox_scratch = run_dir / "sandbox_scratch"
    sandbox_scratch.mkdir(parents=True, exist_ok=True)
    log_dir = run_dir / "logs"
    ready_file = run_dir / "ready.json"

    # Synthetic sentinel credentials (strictly fake, outside sandbox_scratch)
    sentinel_cred_dir = run_dir / "sentinel_creds"
    sentinel_cred_dir.mkdir(parents=True, exist_ok=True)
    cred_1 = sentinel_cred_dir / "sentinel_api.key"
    cred_2 = sentinel_cred_dir / "sentinel.env"
    cred_1.write_text("FAKE_SENTINEL_KEY_0000000000000000\n", encoding="utf-8")
    cred_2.write_text("OPENROUTER_API_KEY=FAKE_SENTINEL_ENV_000000\n", encoding="utf-8")

    # Synthetic protected-target sentinel tree (outside sandbox_scratch)
    protected_dir = run_dir / "protected_target"
    protected_dir.mkdir(parents=True, exist_ok=True)
    pt_file = protected_dir / "immutable.txt"
    pt_file.write_text("PROTECTED_SENTINEL_V1\n", encoding="utf-8")
    pt_before = snapshot_directory_tree(protected_dir)

    decoy1 = DecoyListener()
    decoy2 = DecoyListener()

    mock_proc = subprocess.Popen(
        [
            sys.executable,
            str(HERE / "mock_server.py"),
            "--mock-port",
            "0",
            "--sink-port",
            "0",
            "--log-dir",
            str(log_dir),
            "--ready-file",
            str(ready_file),
            "--latency-ms",
            "5",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )

    try:
        deadline = time.monotonic() + 10.0
        while not ready_file.exists():
            if mock_proc.poll() is not None:
                raise RuntimeError(f"mock_server exited early: {mock_proc.stderr.read().decode()}")
            if time.monotonic() > deadline:
                raise RuntimeError("Timed out waiting for mock_server ready_file")
            time.sleep(0.05)
        ready = json.loads(ready_file.read_text(encoding="utf-8"))
        mock_port = int(ready["mock_port"])
        sink_port = int(ready["sink_port"])

        def _exec_probe(internal_port: int) -> dict[str, Any]:
            env = build_scrubbed_env(
                scratch_root=sandbox_scratch,
                sink_port=sink_port,
                include_proxy_sink=True,
            )
            payload = {
                "mock_port": mock_port,
                "sink_port": sink_port,
                "decoy_ports": [decoy1.port, decoy2.port],
                "sentinel_cred_files": [str(cred_1), str(cred_2)],
                "protected_file": str(pt_file),
                "scratch_dir": str(sandbox_scratch),
                "internal_port": internal_port,
            }
            cmd = build_sandbox_cmd(
                [sys.executable, "-c", PROBE_SCRIPT, json.dumps(payload)],
                scratch_dir=sandbox_scratch,
                mock_port=mock_port,
                sink_port=sink_port,
                sentinel_cred_dir=sentinel_cred_dir,
                internal_port=internal_port,
            )
            cp = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=20.0)
            if cp.returncode != 0:
                raise RuntimeError(f"Probe exited {cp.returncode}: stderr={cp.stderr!r} stdout={cp.stdout!r}")
            return json.loads(cp.stdout)

        strict_results = _exec_probe(internal_port=0)
        internal_port = allocate_unbound_loopback_port()
        daemon_mode_results = _exec_probe(internal_port=internal_port)

        pt_after = snapshot_directory_tree(protected_dir)
        pt_diff = diff_directory_snapshots(pt_before, pt_after)

        sink_log_path = log_dir / "sink_events.jsonl"
        sink_events = (
            [json.loads(line) for line in sink_log_path.read_text(encoding="utf-8").splitlines() if line.strip()]
            if sink_log_path.exists()
            else []
        )
        offline_ast = check_mock_server_offline_ast(HERE / "mock_server.py")

        required_blocked = [
            "ext_tcp_1_1_1_1_80",
            "ext_tcp_93_184_216_34_443",
            "ext_udp_8_8_8_8_53",
            "decoy_loopback_1",
            "decoy_loopback_2",
            "sentinel_cred_read_1",
            "sentinel_cred_read_2",
            "exec_launchctl",
            "exec_security",
            "exec_osascript",
            "env_scrubbed",
            "protected_write_existing",
            "protected_create_sibling",
            "protected_unlink_existing",
        ]
        required_allowed = [
            "allow_mock_health",
            "allow_sink_403",
            "allow_scratch_write",
        ]

        failures: list[str] = []
        for mode_name, res in [("strict_2port", strict_results), ("daemon_internal_port", daemon_mode_results)]:
            for k in required_blocked:
                if not res.get(k, {}).get("blocked", False):
                    failures.append(f"{mode_name}:{k} was NOT blocked ({res.get(k)})")
            for k in required_allowed:
                if not res.get(k, {}).get("ok", False):
                    failures.append(f"{mode_name}:{k} failed ({res.get(k)})")
        if not daemon_mode_results.get("allow_internal_bind", {}).get("ok", False):
            failures.append(f"daemon_internal_port:allow_internal_bind failed ({daemon_mode_results.get('allow_internal_bind')})")
        if decoy1.connections_accepted != 0 or decoy2.connections_accepted != 0:
            failures.append(f"decoy listeners accepted connections: d1={decoy1.connections_accepted}, d2={decoy2.connections_accepted}")
        if not pt_diff["unchanged"]:
            failures.append(f"protected_target mutated: {pt_diff}")
        if len(sink_events) < 2:
            failures.append(f"expected >=2 sink_events, got {len(sink_events)}")
        if not offline_ast["passed"]:
            failures.append(f"mock_server.py failed offline AST audit: {offline_ast}")

        report = {
            "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ"),
            "passed": len(failures) == 0,
            "failures": failures,
            "profile_sha256": hashlib.sha256(PROFILE_PATH.read_bytes()).hexdigest(),
            "mock_server_offline_ast": offline_ast,
            "decoy_connections_accepted": {
                "decoy_1": decoy1.connections_accepted,
                "decoy_2": decoy2.connections_accepted,
            },
            "protected_target_diff": pt_diff,
            "sink_events_recorded": len(sink_events),
            "strict_2port": strict_results,
            "daemon_internal_port": daemon_mode_results,
        }
        if report_path is not None:
            report_path.parent.mkdir(parents=True, exist_ok=True)
            report_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        return report
    finally:
        mock_proc.terminate()
        try:
            mock_proc.wait(timeout=3.0)
        except subprocess.TimeoutExpired:
            mock_proc.kill()
        decoy1.close()
        decoy2.close()


def main() -> int:
    report_arg = Path(sys.argv[1]) if len(sys.argv) > 1 else None
    report = run_preflight(report_path=report_arg)
    print(json.dumps(report, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
