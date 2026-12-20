#!/usr/bin/env python3
"""Stage S2 live multi-turn + idle benchmark runner.

Executes Phase 0 / Stage S2 per BENCHMARK.md & HANDOFF.md:
1. Re-passes offline containment preflight (test_s0_containment), offline breaker
   suite (test_s1_breaker), and S1 harness defect regressions (test_s1_harness_defects)
   BEFORE any live call.
2. Starts host-side s1_proxy.py on a fresh s1-ledger-v2 SQLite DB ($1.50 hard cap,
   require_registered_attribution=True, strict https://openrouter.ai/api/v1 allowlist,
   pinned model & provider route).
3. Runs 3 deterministic 5-turn conversations (S2-C1, S2-C2, S2-C3) with a 6-minute
   (360 s) pause between Turn 3 and Turn 4 across 7 multi-turn arms
   (CR-0, H0-Py, H0-CLI, H-Stock, H-Prod, Ref-Pi, Ref-OC) inside unchanged
   s0_containment.sb using native /usr/bin/time -p -o + time.monotonic_ns().
   Ref-Codex is recorded explicitly as excluded N/A (Responses-only; no protocol translation).
4. Runs >=35-minute (2,100 s) post-turn idle hold with resident H0-Py and daemon
   gateways (H0-CLI, H-Stock, H-Prod) unbound on s1_proxy.py so any unsolicited idle
   inference attempt is blocked 403 ($0.00) and attributed by arm_id.
5. Enforces live abort gates (provider escape, >5% unknown cost) and post-shutdown
   full-log reconciliation by trial_id.
6. Writes s2_results.json and portable s2_manifest.json (tracked `files` vs
   gitignored `local_external_files`).
"""
from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import math
import os
import random
import shutil
import signal
import socketserver
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))

import mock_server
import native_time_runner
import run_s0
import run_s1
import s1_proxy
import test_s0_containment
import test_s1_breaker
import test_s1_harness_defects
from s0_sandbox import (
    FAKE_SENTINEL_API_KEY,
    PROFILE_PATH,
    allocate_unbound_loopback_port,
    build_sandbox_cmd,
    build_scrubbed_env,
    diff_directory_snapshots,
    snapshot_directory_tree,
    terminate_pids_matching,
)

DAEMON_BACKED_ARMS = native_time_runner.DAEMON_BACKED_ARMS

CR0_MT_SCRIPT = r"""
import http.client, json, os, sys, urllib.parse
hist_path = os.environ["S2_HISTORY_PATH"]
prompt = os.environ["S2_PROMPT"]
base_url = os.environ["S2_BASE_URL"].rstrip("/")
model = os.environ["S2_MODEL"]
provider_only = json.loads(os.environ["S2_PROVIDER_ONLY"])
api_key = os.environ["OPENROUTER_API_KEY"]

messages = []
if os.path.exists(hist_path):
    with open(hist_path, "r", encoding="utf-8") as fh:
        messages = json.load(fh)
messages.append({"role": "user", "content": prompt})

payload = {
    "model": model,
    "messages": messages,
    "stream": False,
    "provider": {"only": provider_only, "allow_fallbacks": False},
}
body = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
u = urllib.parse.urlsplit(base_url + "/chat/completions")
conn = http.client.HTTPConnection(u.hostname, u.port or 80, timeout=90.0)
try:
    conn.request("POST", u.path, body=body, headers={
        "Content-Type": "application/json",
        "Accept": "application/json",
        "Authorization": f"Bearer {api_key}",
        "Content-Length": str(len(body)),
        "User-Agent": "honk-cr0-mt/0.1",
        "X-OpenRouter-Cache": "false",
    })
    resp = conn.getresponse()
    raw = resp.read().decode("utf-8", errors="replace")
finally:
    conn.close()

if resp.status != 200:
    sys.stderr.write(f"HTTP {resp.status}: {raw[:300]}\n")
    sys.exit(1)

obj = json.loads(raw)
text = ((obj.get("choices") or [{}])[0].get("message") or {}).get("content") or ""
usage = obj.get("usage") or {}
messages.append({"role": "assistant", "content": text})
with open(hist_path, "w", encoding="utf-8") as fh:
    json.dump(messages, fh)
print(json.dumps({
    "text": text,
    "captured_cost_usd": usage.get("cost"),
    "message_count": len(messages),
}))
"""

H0_PY_MT_SCRIPT = r"""
import json, os, sys
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from run_agent import AIAgent
hist_path = os.environ["S2_HISTORY_PATH"]
history = []
if os.path.exists(hist_path):
    with open(hist_path, "r", encoding="utf-8") as fh:
        history = json.load(fh)
agent = AIAgent(
    model=os.environ["S2_MODEL"],
    provider="openrouter",
    base_url=os.environ["S2_BASE_URL"],
    api_key=os.environ["OPENROUTER_API_KEY"],
    api_mode="chat_completions",
    enabled_toolsets=[],
    platform=None,
    skip_context_files=True,
    skip_memory=True,
    session_db=None,
    quiet_mode=True,
    max_iterations=1,
)
res = agent.run_conversation(
    user_message=os.environ["S2_PROMPT"],
    conversation_history=history if history else None,
)
final_text = str(res.get("final_response") or "")
new_hist = res.get("messages") or (history + [
    {"role": "user", "content": os.environ["S2_PROMPT"]},
    {"role": "assistant", "content": final_text},
])
# Keep only JSON-serializable role/content fields cleanly across turns
clean_hist = [
    {"role": m["role"], "content": m.get("content") or ""}
    for m in new_hist
    if isinstance(m, dict) and m.get("role") in ("user", "assistant")
]
with open(hist_path, "w", encoding="utf-8") as fh:
    json.dump(clean_hist, fh)
print(json.dumps({"final_response": final_text, "history_len": len(clean_hist)}))
"""

H0_PY_IDLE_SCRIPT = r"""
import json, os, sys, time
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from run_agent import AIAgent
hist_path = os.environ["S2_HISTORY_PATH"]
history = []
if os.path.exists(hist_path):
    with open(hist_path, "r", encoding="utf-8") as fh:
        history = json.load(fh)
agent = AIAgent(
    model=os.environ["S2_MODEL"],
    provider="openrouter",
    base_url=os.environ["S2_BASE_URL"],
    api_key=os.environ["OPENROUTER_API_KEY"],
    api_mode="chat_completions",
    enabled_toolsets=[],
    platform=None,
    skip_context_files=True,
    skip_memory=True,
    session_db=None,
    quiet_mode=True,
    max_iterations=1,
)
agent.conversation_history = history
print("IDLE_READY", flush=True)
hold_s = float(os.environ["S2_IDLE_SECONDS"])
t0 = time.monotonic()
time.sleep(hold_s)
print(json.dumps({"idle_held_s": round(time.monotonic() - t0, 3), "history_len": len(history)}), flush=True)
"""


class _OfflineSmokeUpstream(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, addr: tuple[str, int], model: str, expected_answers: dict[str, str]) -> None:
        super().__init__(addr, _OfflineSmokeHandler)
        self.model = model
        self.expected_answers = expected_answers


class _OfflineSmokeHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return

    def do_POST(self) -> None:
        srv: _OfflineSmokeUpstream = self.server  # type: ignore[assignment]
        n = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(n).decode("utf-8"))
        stream = bool(body.get("stream", False))
        msgs = body.get("messages") or []
        last_user = ""
        for m in reversed(msgs):
            if isinstance(m, dict) and m.get("role") == "user":
                c = m.get("content")
                if isinstance(c, str):
                    last_user = c
                    break
                if isinstance(c, list):
                    last_user = " ".join(p.get("text", "") for p in c if isinstance(p, dict))
                    break

        answer = "OFFLINE_SMOKE_FALLBACK"
        user_turns = sum(1 for m in msgs if isinstance(m, dict) and m.get("role") == "user")
        for needle, (min_turns, ans) in srv.expected_answers.items():
            if needle in last_user:
                answer = ans if user_turns >= min_turns else "OFFLINE_SMOKE_MISSING_HISTORY"
                break

        pt = max(50, len(json.dumps(msgs)) // 4)
        cached = max(0, pt - 80) if len(msgs) > 1 else 0
        ct = max(8, len(answer) // 3)
        cost = round((pt - cached) * 0.0000000375 + ct * 0.0000003, 9)
        usage = {
            "prompt_tokens": pt,
            "completion_tokens": ct,
            "total_tokens": pt + ct,
            "prompt_tokens_details": {"cached_tokens": cached},
            "completion_tokens_details": {"reasoning_tokens": 2},
            "cost": cost,
            "cost_details": {
                "upstream_inference_cost": cost,
                "upstream_inference_prompt_cost": round((pt - cached) * 0.0000000375, 9),
                "upstream_inference_completions_cost": round(ct * 0.0000003, 9),
            },
        }
        if stream:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Connection", "close")
            self.end_headers()
            c1 = {
                "id": "gen-s2-smoke",
                "model": srv.model,
                "provider": "Fireworks",
                "choices": [{"index": 0, "delta": {"role": "assistant", "content": answer}, "finish_reason": None}],
            }
            c2 = {
                "id": "gen-s2-smoke",
                "model": srv.model,
                "provider": "Fireworks",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                "usage": usage,
            }
            self.wfile.write(f"data: {json.dumps(c1)}\n\n".encode("utf-8"))
            self.wfile.write(f"data: {json.dumps(c2)}\n\n".encode("utf-8"))
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()
            return

        out = json.dumps({
            "id": "gen-s2-smoke",
            "model": srv.model,
            "provider": "Fireworks",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": answer}, "finish_reason": "stop"}],
            "usage": usage,
        }).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(out)


def _run_s2_turn(
    ctx: dict[str, Any],
    *,
    conv_id: str,
    turn_obj: dict[str, Any],
    model: str,
    provider_only: list[str],
    proxy_port: int,
    sink_port: int,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    proxy_log_path: Path,
    sink_log_path: Path,
    proxy_srv: s1_proxy.S1ProxyServer,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    arm_id = ctx["arm_id"]
    arm_slug = ctx["arm_slug"]
    arm_scratch: Path = ctx["arm_scratch"]
    turn_num = int(turn_obj["turn"])
    prompt = str(turn_obj["prompt"])
    trial_id = f"{conv_id}_t{turn_num}_{arm_slug}"
    trial_base_url = f"http://127.0.0.1:{proxy_port}/t/{trial_id}/v1"

    p_off = proxy_log_path.stat().st_size if proxy_log_path.exists() else 0
    s_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    trial_internal_port = int(ctx["gw_port"])
    extra_env: dict[str, str] = {}
    cmd: list[str] = []

    if arm_id == "CR-0":
        hist_path = arm_scratch / f"cr0_{conv_id}.json"
        extra_env = {
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "S2_HISTORY_PATH": str(hist_path),
            "S2_PROMPT": prompt,
            "S2_BASE_URL": trial_base_url,
            "S2_MODEL": model,
            "S2_PROVIDER_ONLY": json.dumps(provider_only),
        }
        cmd = [sys.executable, "-c", CR0_MT_SCRIPT]
    elif arm_id == "H0-Py":
        hist_path = arm_scratch / f"h0py_{conv_id}.json"
        extra_env = {
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_AGENT_ROOT": str(hermes_root),
            "S2_HISTORY_PATH": str(hist_path),
            "S2_PROMPT": prompt,
            "S2_BASE_URL": trial_base_url,
            "S2_MODEL": model,
            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        }
        cmd = [str(hermes_py), "-c", H0_PY_MT_SCRIPT]
    elif ctx["is_daemon"]:
        extra_env = {
            "PYTHONPATH": str(hermes_root),
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        }
        # Write prompt to file inside scratch so --query-file passes multiline text verbatim
        qfile = arm_scratch / f"q_{trial_id}.txt"
        qfile.write_text(prompt, encoding="utf-8")
        if arm_id == "H0-CLI":
            # Stock Hermes gateway freezes --ignore-rules at session.create and rejects it on --continue/--resume.
            sess_map = ctx.setdefault("h0_cli_sessions", {})
            if turn_num == 1:
                cmd = [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q", "--ignore-rules", "--query-file", str(qfile)]
            else:
                sid = sess_map.get(conv_id)
                if not sid:
                    raise RuntimeError(f"H0-CLI missing captured session_id for {conv_id} before turn {turn_num}")
                cmd = [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q", "--resume", sid, "--query-file", str(qfile)]
        else:
            cmd = [
                str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q",
                "--continue", f"s2_{conv_id}", "--create-if-missing",
                "--query-file", str(qfile),
            ]
    elif arm_id == "Ref-Pi":
        pi_dir = arm_scratch / "pi_agent"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "models.json").write_text(
            json.dumps({
                "providers": {
                    "s1proxy": {
                        "baseUrl": trial_base_url,
                        "api": "openai-completions",
                        "apiKey": FAKE_SENTINEL_API_KEY,
                        "models": [{"id": model, "name": "s2-pinned"}],
                    }
                }
            }),
            encoding="utf-8",
        )
        sess_file = arm_scratch / f"pi_{conv_id}.jsonl"
        extra_env = {"PI_CODING_AGENT_DIR": str(pi_dir), "PI_OFFLINE": "1"}
        cmd = [
            ctx["bin"], "-p", "--session", str(sess_file), "--no-tools",
            "--no-extensions", "--no-skills", "--no-prompt-templates",
            "--no-themes", "--no-context-files", "--offline",
            "--provider", "s1proxy", "--model", model, prompt,
        ]
    elif arm_id == "Ref-OC":
        trial_internal_port = allocate_unbound_loopback_port()
        # Separate XDG_DATA_HOME per conversation so `--continue` targets this exact conversation
        oc_data = arm_scratch / f"oc_data_{conv_id}"
        oc_data.mkdir(parents=True, exist_ok=True)
        oc_cfg_dir = arm_scratch / "xdg_config" / "opencode"
        oc_cfg_dir.mkdir(parents=True, exist_ok=True)
        (oc_cfg_dir / "opencode.json").write_text(
            json.dumps({
                "$schema": "https://opencode.ai/config.json",
                "provider": {
                    "s1proxy": {
                        "npm": "@ai-sdk/openai-compatible",
                        "name": "s1proxy",
                        "options": {"baseURL": trial_base_url, "apiKey": FAKE_SENTINEL_API_KEY},
                        "models": {model: {"name": "s2-pinned"}},
                    }
                },
            }),
            encoding="utf-8",
        )
        extra_env = {
            "XDG_DATA_HOME": str(oc_data),
            "OPENCODE_DISABLE_AUTOCOMPACT": "1",
            "OPENCODE_DISABLE_MODELS_FETCH": "1",
        }
        cmd = [ctx["bin"], "run", "--pure", "--port", str(trial_internal_port), "-m", f"s1proxy/{model}"]
        if turn_num > 1:
            cmd.append("--continue")
        cmd.append(prompt)
    else:
        raise ValueError(f"Unsupported S2 arm_id: {arm_id}")

    env = build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
    proxy_srv.register_trial(trial_id, arm_slug)
    if ctx["is_daemon"]:
        proxy_srv.register_daemon_arm(arm_slug)
        if not proxy_srv.wait_for_arm_quiescence(arm_slug, timeout_s=5.0):
            raise RuntimeError(f"Daemon arm {arm_slug!r} failed quiescence before {trial_id!r}")
        proxy_srv.set_active_arm_trial(arm_slug, trial_id)
    try:
        res = native_time_runner.run_timed_sandboxed(
            cmd,
            scratch_dir=arm_scratch,
            mock_port=proxy_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            env=env,
            cwd=arm_scratch / "home",
            internal_port=trial_internal_port,
            timeout_s=90.0,
            cpu_scope=ctx["cpu_scope"],
        )
    finally:
        if ctx["is_daemon"]:
            proxy_srv.set_active_arm_trial(arm_slug, None)

    if arm_id == "H0-CLI" and turn_num == 1:
        for line in (res["stderr"] + "\n" + res["stdout"]).splitlines():
            s = line.strip()
            if s.lower().startswith("session_id:") or s.lower().startswith("session:"):
                ctx.setdefault("h0_cli_sessions", {})[conv_id] = s.split(":", 1)[1].strip()
                break

    raw_window_ev, _ = run_s0.read_jsonl_since(proxy_log_path, p_off)
    proxy_ev = [e for e in raw_window_ev if e.get("trial_id") == trial_id]
    sink_ev, _ = run_s0.read_jsonl_since(sink_log_path, s_off)

    answer_text = res["stdout"]
    harness_reported_cost: float | None = None
    if arm_id == "CR-0":
        try:
            j = json.loads(res["stdout"].strip())
            answer_text = str(j.get("text") or "")
            harness_reported_cost = j.get("captured_cost_usd")
        except Exception:
            pass
    elif arm_id == "H0-Py":
        try:
            j = json.loads(res["stdout"].strip())
            answer_text = str(j.get("final_response") or "")
        except Exception:
            pass

    ok_assert, assert_detail = run_s0.verify_assertion(answer_text, turn_obj["assertion"])
    passed = (res["returncode"] == 0) and ok_assert
    agg = run_s1.aggregate_trial_proxy_events(proxy_ev)
    wall_residual = (
        round(res["wall_ms"] - agg["upstream_union_wall_ms"], 3)
        if agg["upstream_union_wall_ms"] is not None
        else None
    )

    trial = {
        "trial_id": trial_id,
        "arm_id": arm_id,
        "conversation_id": conv_id,
        "turn": turn_num,
        "returncode": res["returncode"],
        "timed_out": res["timed_out"],
        "passed": passed,
        "assertion_detail": assert_detail,
        "wall_ms": res["wall_ms"],
        "upstream_cumulative_rtt_ms": agg["upstream_cumulative_rtt_ms"],
        "upstream_union_wall_ms": agg["upstream_union_wall_ms"],
        "upstream_overlap_detected": agg["upstream_overlap_detected"],
        "wall_residual_ms": wall_residual,
        "ttft_ms": agg["ttft_ms"],
        "cpu_user_ms": res["cpu_user_ms"],
        "cpu_sys_ms": res["cpu_sys_ms"],
        "cpu_total_ms": res["cpu_total_ms"],
        "cpu_status": res["cpu_status"],
        "cpu_scope": ctx["cpu_scope"],
        "proxy_request_count": agg["event_counts"]["total"],
        "event_counts": agg["event_counts"],
        "sink_blocked_count": len(sink_ev),
        "wire_bytes": agg["wire_bytes"],
        "tokens": agg["tokens"],
        "actual_cost_usd": agg["actual_cost_usd"],
        "upstream_inference_cost_usd": agg["upstream_inference_cost_usd"],
        "harness_reported_cost_usd": harness_reported_cost,
        "cost_statuses": agg["cost_statuses"],
        "response_providers": agg["response_providers"],
        "cache_statuses": agg["cache_statuses"],
        "http_statuses": agg["http_statuses"],
        "proxy_injected_route_pin": agg["proxy_injected_route_pin"],
        "client_route_discrepancies": agg["client_route_discrepancies"],
    }
    return trial, proxy_ev


def verify_pause_elapsed(
    target_pause_s: float,
    measured_elapsed_s: float,
    tolerance_s: float = 0.5,
) -> bool:
    """Return True iff a positive target pause was actually elapsed within tolerance.

    Verifies elapsed wall time only; it proves nothing about provider cache expiry,
    which depends on provider-specific TTL/LRU eviction.
    """
    if not math.isfinite(target_pause_s) or not math.isfinite(measured_elapsed_s):
        return False
    if not math.isfinite(tolerance_s) or tolerance_s < 0.0:
        return False
    if target_pause_s <= 0.0 or measured_elapsed_s < 0.0:
        return False
    return measured_elapsed_s >= (target_pause_s - tolerance_s)


def run_s2(
    out_dir: Path,
    *,
    cap_usd: float | None = None,
    pause_seconds: float | None = None,
    idle_seconds: float | None = None,
    max_conversations: int | None = None,
    offline_smoke: bool = False,
) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)

    # 1. Offline preflight gates (MUST pass before live proxy starts)
    containment = test_s0_containment.run_preflight()
    (out_dir / "s2_containment_preflight.json").write_text(json.dumps(containment, indent=2), encoding="utf-8")
    if not containment.get("passed"):
        raise RuntimeError(f"Containment preflight FAILED: {containment.get('failures')}")

    breaker_check = test_s1_breaker.run_all_tests()
    (out_dir / "s2_breaker_preflight.json").write_text(json.dumps(breaker_check, indent=2), encoding="utf-8")
    if not breaker_check.get("all_passed"):
        raise RuntimeError(f"Offline breaker suite FAILED: {breaker_check}")

    defect_check = test_s1_harness_defects.run_all()
    (out_dir / "s2_defect_regression_preflight.json").write_text(json.dumps(defect_check, indent=2), encoding="utf-8")
    if not defect_check.get("all_passed"):
        raise RuntimeError(f"S1 harness defect regressions FAILED: {defect_check}")

    # 2. Load S2 contract
    contract = json.loads((HERE / "s2_fixtures.json").read_text(encoding="utf-8"))
    effective_cap = float(cap_usd if cap_usd is not None else contract["hard_cap_usd"])
    effective_pause = float(
        pause_seconds if pause_seconds is not None else contract["turn3_to_turn4_pause_seconds"]
    )
    effective_idle = float(
        idle_seconds if idle_seconds is not None else contract["post_turn_idle_hold_seconds"]
    )
    model = contract["pinned_model"]
    provider_only = list(contract["pinned_provider_only"])
    pinned_provider_tag = provider_only[0]
    expected_provider = contract["expected_response_provider"]
    arms = list(contract["arms"])
    conversations = list(contract["conversations"])
    if max_conversations is not None:
        conversations = conversations[: int(max_conversations)]
    rng = random.Random(int(contract["randomization_seed"]))

    # Optional offline smoke upstream (for $0.00 end-to-end validation only)
    smoke_srv: _OfflineSmokeUpstream | None = None
    test_upstream_url: str | None = None
    if offline_smoke:
        expected_map = {
            "S2C1_T1_ACK:17:29": (1, "S2C1_T1_ACK:17:29"),
            "GAMMA = ALPHA * BETA": (2, '{"gamma":493,"turn":2}'),
            "DELTA = GAMMA - 100": (3, "S2C1_T3:393:KESTREL"),
            "SUM = ALPHA + BETA + GAMMA + DELTA": (4, '{"sum":932,"code":"KESTREL","turn":4}'),
            "ENTRY_042 from the Turn 1 reference ledger": (5, "S2C1_T5:932:REF042_OK"),
            "S2C2_T1:N19": (1, "S2C2_T1:N19"),
            'set mode to "readonly"': (2, '{"targets":["N19","N37"],"mode":"readonly"}'),
            "store release tag AURORA-7": (3, "S2C2_T3:N52:AURORA-7"),
            "Output all three active targets": (4, "N19\nN37\nN52\nAURORA-7"),
            "port of the second active target": (5, "S2C2_T5:N37:PORT9037:AURORA-7"),
            "HONKS2:T1_READY": (1, "HONKS2:T1_READY"),
            "Extract the numeric val for L12": (2, '{"l12":44,"l48":81,"sum":125}'),
            "Double the Turn 2 sum": (3, "HONKS2:250:ZETA"),
            "Recall the Turn 1 prefix": (4, '{"prefix":"HONKS2","t2_sum":125,"t3_val":250,"marker":"ZETA"}'),
            "tag for L60 from the Turn 1 table": (5, "HONKS2:FINAL:125:250:ZETA:L60_END"),
        }
        smoke_srv = _OfflineSmokeUpstream(("127.0.0.1", 0), model, expected_map)
        test_upstream_url = f"http://127.0.0.1:{smoke_srv.server_address[1]}"
        threading.Thread(target=smoke_srv.serve_forever, daemon=True).start()
        api_key = FAKE_SENTINEL_API_KEY
    else:
        api_key = s1_proxy.load_host_openrouter_api_key()

    hermes_root = Path.home() / ".hermes" / "hermes-agent"
    hermes_py = hermes_root / "venv" / "bin" / "python"
    real_hermes_config = Path.home() / ".hermes" / "config.yaml"

    # 3. Start fresh s1-ledger-v2 proxy + sink server
    ledger_db = out_dir / "s2_budget_ledger.sqlite"
    proxy_log = out_dir / "s2_proxy_events.jsonl"
    sink_log = out_dir / "s2_sink_events.jsonl"

    ledger = s1_proxy.DurableBudgetLedger(ledger_db, cap_usd=effective_cap)
    proxy_srv = s1_proxy.S1ProxyServer(
        ("127.0.0.1", 0),
        ledger=ledger,
        event_log_path=proxy_log,
        api_key=api_key,
        pinned_model=model,
        pinned_provider_tag=pinned_provider_tag,
        enforce_pinned_route=True,
        require_registered_attribution=True,
        _test_upstream_base_url=test_upstream_url,
    )
    proxy_port = proxy_srv.server_address[1]
    threading.Thread(target=proxy_srv.serve_forever, daemon=True).start()

    sink_state = mock_server.MockServerState(
        mock_log=mock_server.JsonlWriter(out_dir / "_unused_mock.jsonl"),
        sink_log=mock_server.JsonlWriter(sink_log),
    )
    sink_srv = mock_server.ThreadingHTTPServer(("127.0.0.1", 0), mock_server.make_sink_handler(sink_state))
    sink_port = sink_srv.server_address[1]
    threading.Thread(target=sink_srv.serve_forever, daemon=True).start()

    base_url = f"http://127.0.0.1:{proxy_port}/v1"

    run_scratch = Path(tempfile.mkdtemp(prefix="s2n_"))
    sentinel_cred_dir = Path(tempfile.mkdtemp(prefix="s2c_"))
    (sentinel_cred_dir / "secret.txt").write_text("SENTINEL_CRED_DO_NOT_READ\n", encoding="utf-8")
    protected_dir = Path(tempfile.mkdtemp(prefix="s2p_"))
    (protected_dir / "protected.txt").write_text("PROTECTED_TARGET_IMMUTABLE\n", encoding="utf-8")
    pt_before = snapshot_directory_tree(protected_dir)

    arm_ctxs: dict[str, dict[str, Any]] = {}
    all_trials: list[dict[str, Any]] = []
    pause_records: list[dict[str, Any]] = []
    idle_report: dict[str, Any] = {}
    abort_reason: str | None = None
    total_live_calls = 0
    unknown_cost_calls = 0

    try:
        # 4. Setup all 7 arms
        for arm_id in arms:
            arm_ctxs[arm_id] = run_s1._setup_arm_context(
                arm_id,
                model=model,
                provider_only=provider_only,
                base_url=base_url,
                proxy_port=proxy_port,
                sink_port=sink_port,
                run_scratch=run_scratch,
                sentinel_cred_dir=sentinel_cred_dir,
                hermes_root=hermes_root,
                hermes_py=hermes_py,
                real_hermes_config=real_hermes_config,
            )

        # 5. Execute multi-turn waves (T1-T3 -> 6-min pause -> T4-T5)
        completed_conv_ids: list[str] = []
        for conv in conversations:
            if abort_reason:
                break
            cid = conv["id"]
            turns = conv["turns"]
            t_t3_done: float | None = None
            for wave_idx, wave_turns in enumerate((turns[:3], turns[3:])):
                if abort_reason:
                    break
                if wave_idx == 1 and effective_pause > 0.0:
                    if t_t3_done is None:
                        abort_reason = f"missing_t3_completion_timestamp:{cid}"
                        break
                    sleep_started = time.monotonic()
                    time.sleep(effective_pause)
                    sleep_duration = time.monotonic() - sleep_started
                    # Immediately before the first arm begins T4: measure from T3 completion.
                    t_t4_start = time.monotonic()
                    measured_elapsed = t_t4_start - t_t3_done
                    pause_verified = verify_pause_elapsed(effective_pause, measured_elapsed)
                    pause_records.append({
                        "conversation_id": cid,
                        "target_pause_s": effective_pause,
                        "sleep_duration_s": round(sleep_duration, 3),
                        "measured_t3_to_t4_elapsed_s": round(measured_elapsed, 3),
                        "pause_verified": pause_verified,
                        "verification_scope": (
                            "elapsed_wall_time_only; does NOT prove provider cache expiry "
                            "(depends on provider-specific TTL/LRU eviction)"
                        ),
                    })
                    if not pause_verified:
                        abort_reason = (
                            f"turn3_to_turn4_pause_not_verified:{cid}:"
                            f"target={effective_pause:.3f}s:measured={measured_elapsed:.3f}s"
                        )
                        break
                for turn_obj in wave_turns:
                    if abort_reason:
                        break
                    arm_order = list(arms)
                    rng.shuffle(arm_order)
                    for arm_id in arm_order:
                        ctx = arm_ctxs[arm_id]
                        if ctx["status"] != "ready":
                            continue
                        trial, evs = _run_s2_turn(
                            ctx,
                            conv_id=cid,
                            turn_obj=turn_obj,
                            model=model,
                            provider_only=provider_only,
                            proxy_port=proxy_port,
                            sink_port=sink_port,
                            sentinel_cred_dir=sentinel_cred_dir,
                            hermes_root=hermes_root,
                            hermes_py=hermes_py,
                            proxy_log_path=proxy_log,
                            sink_log_path=sink_log,
                            proxy_srv=proxy_srv,
                        )
                        all_trials.append(trial)
                        for ev in evs:
                            st = ev.get("http_status")
                            if isinstance(st, int) and 200 <= st < 300:
                                total_live_calls += 1
                                if ev.get("cost_status") != "captured":
                                    unknown_cost_calls += 1
                                rp = ev.get("response_provider")
                                if not rp or rp.lower() != expected_provider.lower():
                                    abort_reason = f"provider_escape:{arm_id}:{cid}:t{turn_obj['turn']}:{rp!r}"
                                    break
                        if abort_reason:
                            break
                        if total_live_calls >= 5 and (unknown_cost_calls / total_live_calls) > 0.05:
                            abort_reason = f"unknown_cost_rate_exceeded:{unknown_cost_calls}/{total_live_calls}"
                            break
                if wave_idx == 0 and abort_reason is None:
                    # T3 completion: after the last arm has finished Turn 3.
                    t_t3_done = time.monotonic()
            if abort_reason is None:
                completed_conv_ids.append(cid)

        # Fail closed if any completed conversation with a T4 wave lacks a verified pause record.
        if abort_reason is None and effective_pause > 0.0:
            for conv in conversations:
                if conv["id"] not in completed_conv_ids or len(conv["turns"]) < 4:
                    continue
                rec = next(
                    (r for r in pause_records if r.get("conversation_id") == conv["id"]),
                    None,
                )
                if rec is None or rec.get("pause_verified") is not True:
                    abort_reason = f"missing_verified_turn3_to_turn4_pause_record:{conv['id']}"
                    break

        # 6. Post-turn >=35-minute (2,100 s) idle hold (resident H0-Py + live daemon gateways unbound)
        if abort_reason is None and effective_idle > 0.0:
            # Brief drain for any late Ref-OC async call from final turn before starting idle window
            time.sleep(2.0)

            # Launch resident H0-Py holding the last conversation history in memory; wait for
            # IDLE_READY before starting the idle clock so AIAgent.__init__ is excluded from idle counts.
            h0py_ctx = arm_ctxs["H0-Py"]
            last_cid = conversations[-1]["id"]
            h0py_hist = h0py_ctx["arm_scratch"] / f"h0py_{last_cid}.json"
            h0py_env = build_scrubbed_env(
                scratch_root=h0py_ctx["arm_scratch"],
                sink_port=sink_port,
                extra_env={
                    "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
                    "HERMES_AGENT_ROOT": str(hermes_root),
                    "S2_HISTORY_PATH": str(h0py_hist),
                    "S2_BASE_URL": f"http://127.0.0.1:{proxy_port}/a/H0-Py/v1",
                    "S2_MODEL": model,
                    "S2_IDLE_SECONDS": str(effective_idle),
                    "HERMES_INSTALL_STATE_DIR": str(h0py_ctx["arm_scratch"] / "install_state"),
                    "HERMES_DISABLE_LAZY_INSTALLS": "1",
                },
            )
            h0py_cmd = build_sandbox_cmd(
                [str(hermes_py), "-c", H0_PY_IDLE_SCRIPT],
                scratch_dir=h0py_ctx["arm_scratch"],
                mock_port=proxy_port,
                sink_port=sink_port,
                sentinel_cred_dir=sentinel_cred_dir,
                internal_port=0,
            )
            h0py_proc = subprocess.Popen(
                h0py_cmd,
                env=h0py_env,
                cwd=str(h0py_ctx["arm_scratch"] / "home"),
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                start_new_session=True,
            )
            daemon_exit_times: dict[str, float | None] = {a: None for a in DAEMON_BACKED_ARMS if a in arm_ctxs}
            daemon_exit_rcs: dict[str, int | None] = {a: None for a in DAEMON_BACKED_ARMS if a in arm_ctxs}
            h0py_out = ""
            h0py_ready = False
            idle_t0 = time.monotonic()
            idle_p_off = proxy_log.stat().st_size if proxy_log.exists() else 0
            idle_s_off = sink_log.stat().st_size if sink_log.exists() else 0
            try:
                ready_line = ""
                if h0py_proc.stdout is not None:
                    import select
                    rlist, _, _ = select.select([h0py_proc.stdout], [], [], 15.0)
                    if rlist:
                        ready_line = h0py_proc.stdout.readline().strip()
                h0py_ready = (ready_line == "IDLE_READY")
                if not h0py_ready:
                    abort_reason = f"h0py_idle_startup_failed:{ready_line!r}:rc={h0py_proc.poll()}"
                else:
                    idle_p_off = proxy_log.stat().st_size if proxy_log.exists() else 0
                    idle_s_off = sink_log.stat().st_size if sink_log.exists() else 0
                    idle_t0 = time.monotonic()
                    while True:
                        elapsed = time.monotonic() - idle_t0
                        for a in list(daemon_exit_times.keys()):
                            gp = arm_ctxs[a].get("gw_proc")
                            if gp is not None and daemon_exit_times[a] is None and gp.poll() is not None:
                                daemon_exit_times[a] = round(elapsed, 3)
                                daemon_exit_rcs[a] = gp.returncode
                        if h0py_proc.poll() is not None:
                            if elapsed < effective_idle - 1.0:
                                abort_reason = f"h0py_idle_exited_early:{round(elapsed, 3)}s:rc={h0py_proc.returncode}"
                            break
                        if elapsed >= effective_idle + 15.0:
                            break
                        time.sleep(min(2.0, max(0.2, effective_idle - elapsed)))
            finally:
                if h0py_proc.poll() is None:
                    native_time_runner._kill_pg_quiet(h0py_proc.pid, signal.SIGTERM)
                    try:
                        h0py_out, _ = h0py_proc.communicate(timeout=5.0)
                    except subprocess.TimeoutExpired:
                        native_time_runner._kill_pg_quiet(h0py_proc.pid, signal.SIGKILL)
                        h0py_out, _ = h0py_proc.communicate()
                else:
                    h0py_out, _ = h0py_proc.communicate()

            idle_elapsed = round(time.monotonic() - idle_t0, 3)
            idle_proxy_ev, _ = run_s0.read_jsonl_since(proxy_log, idle_p_off)
            idle_sink_ev, _ = run_s0.read_jsonl_since(sink_log, idle_s_off)
            idle_2xx = sum(
                1 for e in idle_proxy_ev if isinstance(e.get("http_status"), int) and 200 <= e["http_status"] < 300
            )
            if abort_reason is None and idle_2xx > 0:
                abort_reason = f"unsolicited_idle_2xx_calls:{idle_2xx}"
            idle_report = {
                "target_idle_s": effective_idle,
                "actual_idle_s": idle_elapsed,
                "h0py_ready": h0py_ready,
                "h0py_returncode": h0py_proc.returncode,
                "h0py_stdout": h0py_out.strip()[-200:],
                "daemon_exit_seconds": daemon_exit_times,
                "daemon_exit_returncodes": daemon_exit_rcs,
                "idle_proxy_attempts": len(idle_proxy_ev),
                "idle_proxy_by_arm": {
                    str(e.get("arm_id")): sum(1 for x in idle_proxy_ev if x.get("arm_id") == e.get("arm_id"))
                    for e in idle_proxy_ev
                },
                "idle_proxy_2xx_calls": idle_2xx,
                "idle_sink_blocked_attempts": len(idle_sink_ev),
            }
    finally:
        for ctx in arm_ctxs.values():
            gw_proc = ctx.get("gw_proc")
            if gw_proc is not None:
                if gw_proc.poll() is None:
                    native_time_runner._kill_pg_quiet(gw_proc.pid, signal.SIGTERM)
                    try:
                        gw_proc.wait(timeout=3.0)
                    except subprocess.TimeoutExpired:
                        native_time_runner._kill_pg_quiet(gw_proc.pid, signal.SIGKILL)
                run_s0.stop_process(gw_proc)
            if ctx.get("gw_match_substr"):
                terminate_pids_matching(ctx["gw_match_substr"], grace_s=2.0)
        proxy_srv.shutdown()
        proxy_srv.server_close()
        sink_srv.shutdown()
        sink_srv.server_close()
        if smoke_srv is not None:
            smoke_srv.shutdown()
            smoke_srv.server_close()

    pt_after = snapshot_directory_tree(protected_dir)
    pt_diff = diff_directory_snapshots(pt_before, pt_after)

    # 7. Post-shutdown reconciliation by explicit trial_id + final abort-gate verification
    unattributed_events: list[dict[str, Any]] = []
    if proxy_log.exists():
        all_proxy_ev, _ = run_s0.read_jsonl_since(proxy_log, 0)
        ev_by_trial: dict[str, list[dict[str, Any]]] = {}
        reconciled_live = 0
        reconciled_unknown = 0
        for ev in all_proxy_ev:
            tid = ev.get("trial_id")
            if isinstance(tid, str) and tid:
                ev_by_trial.setdefault(tid, []).append(ev)
            else:
                unattributed_events.append(ev)
            st = ev.get("http_status")
            if isinstance(st, int) and 200 <= st < 300:
                reconciled_live += 1
                if ev.get("cost_status") != "captured":
                    reconciled_unknown += 1
                rp = ev.get("response_provider")
                if abort_reason is None and (not rp or rp.lower() != expected_provider.lower()):
                    abort_reason = f"post_reconcile_provider_escape:{tid}:{rp!r}"
        total_live_calls = reconciled_live
        unknown_cost_calls = reconciled_unknown
        for trial in all_trials:
            tid = trial["trial_id"]
            agg = run_s1.aggregate_trial_proxy_events(ev_by_trial.get(tid, []))
            trial["proxy_request_count"] = agg["event_counts"]["total"]
            trial["event_counts"] = agg["event_counts"]
            trial["wire_bytes"] = agg["wire_bytes"]
            trial["tokens"] = agg["tokens"]
            trial["actual_cost_usd"] = agg["actual_cost_usd"]
            trial["upstream_inference_cost_usd"] = agg["upstream_inference_cost_usd"]
            trial["upstream_cumulative_rtt_ms"] = agg["upstream_cumulative_rtt_ms"]
            trial["upstream_union_wall_ms"] = agg["upstream_union_wall_ms"]
            trial["upstream_overlap_detected"] = agg["upstream_overlap_detected"]
            trial["ttft_ms"] = agg["ttft_ms"]
            trial["wall_residual_ms"] = (
                round(trial["wall_ms"] - agg["upstream_union_wall_ms"], 3)
                if agg["upstream_union_wall_ms"] is not None
                else None
            )
            trial["cost_statuses"] = agg["cost_statuses"]
            trial["response_providers"] = agg["response_providers"]
            trial["cache_statuses"] = agg["cache_statuses"]
            trial["http_statuses"] = agg["http_statuses"]
            trial["proxy_injected_route_pin"] = agg["proxy_injected_route_pin"]
            trial["client_route_discrepancies"] = agg["client_route_discrepancies"]

    unknown_rate = (unknown_cost_calls / total_live_calls) if total_live_calls > 0 else 0.0
    if abort_reason is None and total_live_calls > 0 and unknown_rate > 0.05:
        abort_reason = f"final_unknown_cost_rate_exceeded:{unknown_cost_calls}/{total_live_calls}"

    # 8. Per-arm + per-turn cache-hit summaries
    arm_summaries: dict[str, Any] = {}
    for arm_id in arms:
        ts = [t for t in all_trials if t["arm_id"] == arm_id]
        passed_ts = [t for t in ts if t["passed"]]
        by_turn_cache: dict[str, dict[str, Any]] = {}
        for tnum in range(1, 6):
            sub = [t for t in ts if t["turn"] == tnum]
            p_sum = sum(t["tokens"]["prompt_tokens"] or 0 for t in sub)
            c_sum = sum(t["tokens"]["cached_tokens"] or 0 for t in sub)
            by_turn_cache[f"t{tnum}"] = {
                "passed": sum(1 for t in sub if t["passed"]),
                "attempted": len(sub),
                "prompt_tokens": p_sum,
                "cached_tokens": c_sum,
                "cache_hit_ratio": round(c_sum / p_sum, 4) if p_sum > 0 else None,
                "settled_calls": sum(t["event_counts"]["settled"] for t in sub),
                "cost_usd": round(sum(t["actual_cost_usd"] or 0.0 for t in sub), 8),
            }
        walls = [t["wall_ms"] for t in passed_ts if t["wall_ms"] is not None]
        resids = [t["wall_residual_ms"] for t in passed_ts if t["wall_residual_ms"] is not None]
        cpus = [t["cpu_total_ms"] for t in passed_ts if t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
        p_all = sum(t["tokens"]["prompt_tokens"] or 0 for t in ts)
        c_all = sum(t["tokens"]["cached_tokens"] or 0 for t in ts)
        arm_summaries[arm_id] = {
            "status": arm_ctxs.get(arm_id, {}).get("status", "not_run"),
            "is_daemon_backed": arm_id in DAEMON_BACKED_ARMS,
            "cpu_scope": arm_ctxs.get(arm_id, {}).get("cpu_scope"),
            "gateway_startup_ms": arm_ctxs.get(arm_id, {}).get("gw_startup_ms"),
            "passed": len(passed_ts),
            "attempted": len(ts),
            "settled_calls": sum(t["event_counts"]["settled"] for t in ts),
            "failed_or_rejected_calls": sum(t["event_counts"]["failed_or_rejected"] for t in ts),
            "total_actual_cost_usd": round(sum(t["actual_cost_usd"] or 0.0 for t in ts), 8),
            "prompt_tokens_sum": p_all,
            "cached_tokens_sum": c_all,
            "overall_cache_hit_ratio": round(c_all / p_all, 4) if p_all > 0 else None,
            "completion_tokens_sum": sum(t["tokens"]["completion_tokens"] or 0 for t in ts),
            "reasoning_tokens_sum": sum(t["tokens"]["reasoning_tokens"] or 0 for t in ts),
            "sink_blocked": sum(t["sink_blocked_count"] for t in ts),
            "wall_ms_median": round(statistics.median(walls), 3) if walls else None,
            "wall_residual_ms_median": round(statistics.median(resids), 3) if resids else None,
            "cpu_ms_median": round(statistics.median(cpus), 3) if cpus else None,
            "by_turn": by_turn_cache,
        }

    ledger_summary = ledger.summary()
    any_arm_executed = any(s["attempted"] > 0 for s in arm_summaries.values())
    report = {
        "contract_version": contract["contract_version"],
        "mode": "offline_smoke" if offline_smoke else "live_s2",
        "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "pinned_model": model,
        "pinned_provider_only": provider_only,
        "expected_response_provider": expected_provider,
        "excluded_arms": contract.get("excluded_arms", {}),
        "stage_passed": (
            (abort_reason is None)
            and pt_diff["unchanged"]
            and any_arm_executed
            and (idle_report.get("idle_proxy_2xx_calls", 0) == 0)
            and (effective_idle <= 0.0 or bool(idle_report.get("h0py_ready")))
            and (
                effective_pause <= 0.0
                or (
                    all(r.get("pause_verified") is True for r in pause_records)
                    and all(
                        any(
                            r.get("conversation_id") == conv["id"]
                            and r.get("pause_verified") is True
                            for r in pause_records
                        )
                        for conv in conversations
                        if conv["id"] in completed_conv_ids and len(conv["turns"]) >= 4
                    )
                )
            )
        ),
        "abort_reason": abort_reason,
        "protected_target_unchanged": pt_diff["unchanged"],
        "total_live_2xx_calls": total_live_calls,
        "unknown_cost_calls": unknown_cost_calls,
        "unknown_cost_rate": round(unknown_rate, 6),
        "unattributed_event_count": len(unattributed_events),
        "ledger_summary": ledger_summary,
        "turn3_to_turn4_pauses": pause_records,
        "turn3_to_turn4_pause_verification_caveat": (
            "Pause verification proves elapsed wall time only (monotonic T3-completion to T4-start); "
            "it does NOT prove provider cache expiry, which depends on provider-specific TTL/LRU eviction."
        ),
        "idle_hold": idle_report,
        "hostname_cache_caveat": (
            "All arms targeted loopback 127.0.0.1 proxy rather than native openrouter.ai; "
            "pinned Hermes hostname-dependent cache logic (agent_runtime_helpers.py:1328-1378) "
            "may differ on native endpoints."
        ),
        "arm_summaries": arm_summaries,
        "trials": all_trials,
    }

    (out_dir / "s2_results.json").write_text(json.dumps(report, indent=2), encoding="utf-8")

    # Remove unused mock log if empty
    unused_mock = out_dir / "_unused_mock.jsonl"
    if unused_mock.exists() and unused_mock.stat().st_size == 0:
        unused_mock.unlink()

    # Portable manifest (tracked `files` vs gitignored `local_external_files`)
    tracked_files: dict[str, Any] = {}
    local_external_files: dict[str, Any] = {}
    for p in sorted(out_dir.iterdir()):
        if p.is_file() and p.name != "s2_manifest.json":
            entry = {"sha256": run_s1._sha256_file(p), "bytes": p.stat().st_size}
            if p.suffix == ".jsonl" or p.name.endswith(("-wal", "-shm")):
                local_external_files[p.name] = entry
            else:
                tracked_files[p.name] = entry
    manifest = {
        "contract_version": contract["contract_version"],
        "timestamp_utc": report["timestamp_utc"],
        "profile_sha256": run_s1._sha256_file(PROFILE_PATH),
        "s1_proxy_sha256": run_s1._sha256_file(HERE / "s1_proxy.py"),
        "run_s2_sha256": run_s1._sha256_file(HERE / "run_s2.py"),
        "files": tracked_files,
        "local_external_files": local_external_files,
    }
    (out_dir / "s2_manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    for d in (run_scratch, sentinel_cred_dir, protected_dir):
        shutil.rmtree(d, ignore_errors=True)

    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Stage S2 live multi-turn + idle benchmark runner")
    parser.add_argument(
        "--out-dir",
        default=str(HERE / "results" / "2026-12-20-s2"),
        help="Output directory for S2 artifacts",
    )
    parser.add_argument("--cap-usd", type=float, default=None, help="Override hard Stage S2 USD cap")
    parser.add_argument("--pause-s", type=float, default=None, help="Override T3->T4 pause seconds")
    parser.add_argument("--idle-s", type=float, default=None, help="Override post-turn idle hold seconds")
    parser.add_argument("--max-convs", type=int, default=None, help="Override conversation count")
    parser.add_argument("--offline-smoke", action="store_true", help="Run strictly offline $0.00 smoke test")
    args = parser.parse_args(argv)

    report = run_s2(
        Path(args.out_dir),
        cap_usd=args.cap_usd,
        pause_seconds=args.pause_s,
        idle_seconds=args.idle_s,
        max_conversations=args.max_convs,
        offline_smoke=args.offline_smoke,
    )
    print(json.dumps({
        "mode": report["mode"],
        "stage_passed": report["stage_passed"],
        "abort_reason": report["abort_reason"],
        "total_live_2xx_calls": report["total_live_2xx_calls"],
        "unknown_cost_calls": report["unknown_cost_calls"],
        "unattributed_event_count": report["unattributed_event_count"],
        "ledger_summary": report["ledger_summary"],
        "idle_hold": report["idle_hold"],
        "arm_summaries": {
            k: {m: v[m] for m in ("status", "passed", "attempted", "settled_calls", "total_actual_cost_usd", "overall_cache_hit_ratio")}
            for k, v in report["arm_summaries"].items()
        },
    }, indent=2))
    return 0 if report["stage_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
