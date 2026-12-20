#!/usr/bin/env python3
"""Stage S0 strictly offline benchmark runner for honk-core Phase 0.

Executes in strict order:
  1. Mandatory negative containment preflight (test_s0_containment.py).
  2. Stock Hermes read-only SHA & clean-tree pre-check + host background snapshot.
  3. Phase A: Quiesced timed benchmark across all arms in randomized order
     (5 fixtures x 3 replicas; Cold vs Warm separation; all 10 BENCHMARK.md metrics).
  4. Hermes Zero edge-case suite (cold -Q detach, --ignore-rules wire diff,
     hostname-dependent cache check, startup egress inventory).
  5. Phase B: Quiesced >=35-minute (2,100 s) baseline idle observation
     (H0-Py idle + H0-CLI gateway idle RSS & unmanaged_idle_exit_seconds lifecycle).
  6. Phase C: Separately labeled, human-paced eligible warming positive control
     held past its actual TTL refresh deadline (30m tier -> 1,500 s refresh,
     held 1,560 s) comparing idle_warming=true, idle_warming=false, and cache_ttl=off.
  7. Protected-target tree hash diff, stock Hermes post-check, and SHA-256 artifact manifest.

Zero third-party dependencies in the runner itself (Python 3 stdlib only).
Stage S0 is strictly offline ($0.00 inference spend); real billing and real billed
tokens are reported strictly as N/A.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import math
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import test_s0_containment
from s0_sandbox import (
    FAKE_SENTINEL_API_KEY,
    PROFILE_PATH,
    allocate_unbound_loopback_port,
    build_sandbox_cmd,
    build_scrubbed_env,
    diff_directory_snapshots,
    list_descendant_pids,
    measure_scratch_writes,
    sample_pid_rusage,
    sample_process_tree_until_exit,
    snapshot_directory_tree,
    terminate_pids_matching,
)

EXPECTED_STOCK_SHA = "2d275bd138eeab50b638125b3610450493702e48"
REPO_ROOT = HERE.parent.parent


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def check_stock_hermes_clean(hermes_root: Path) -> dict[str, Any]:
    sha = subprocess.check_output(
        ["/usr/bin/git", "--no-optional-locks", "-C", str(hermes_root), "rev-parse", "HEAD"],
        text=True,
        timeout=10.0,
    ).strip()
    status = subprocess.check_output(
        ["/usr/bin/git", "--no-optional-locks", "-C", str(hermes_root), "status", "--porcelain"],
        text=True,
        timeout=10.0,
    ).strip()
    return {
        "head_sha": sha,
        "matches_pinned_sha": sha == EXPECTED_STOCK_SHA,
        "clean_tree": status == "",
        "dirty_lines": status.splitlines() if status else [],
    }


def capture_host_background_snapshot() -> dict[str, Any]:
    load1, load5, load15 = os.getloadavg()
    top_procs: list[dict[str, Any]] = []
    total_procs = 0
    try:
        out = subprocess.check_output(
            ["/bin/ps", "-axo", "pid=,pcpu=,rss=,comm="],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=5.0,
        )
        rows = []
        for line in out.splitlines():
            parts = line.strip().split(None, 3)
            if len(parts) < 4:
                continue
            total_procs += 1
            try:
                pcpu = float(parts[1])
                rss_kb = int(parts[2])
            except ValueError:
                continue
            if pcpu >= 1.0:
                rows.append({"pcpu": pcpu, "rss_mib": round(rss_kb / 1024.0, 1), "comm": Path(parts[3]).name})
        rows.sort(key=lambda r: r["pcpu"], reverse=True)
        top_procs = rows[:10]
    except Exception:
        pass
    return {
        "timestamp_utc": utc_now_iso(),
        "load_avg_1m_5m_15m": [round(load1, 3), round(load5, 3), round(load15, 3)],
        "total_process_count": total_procs,
        "active_background_processes_ge_1pct_cpu": top_procs,
    }


def verify_assertion(stdout_text: str, assertion: dict[str, Any]) -> tuple[bool, str]:
    text = stdout_text.strip()
    atype = assertion["type"]
    if atype == "contains_exact_token":
        exp = str(assertion["expected"])
        ok = exp in text
        return ok, "ok" if ok else f"missing token {exp!r}"
    if atype == "json_fields":
        exp_fields = assertion["expected_fields"]
        candidates = [text]
        m = re.search(r"\{[^{}]*\}", text)
        if m:
            candidates.append(m.group(0))
        for cand in candidates:
            try:
                obj = json.loads(cand)
                if isinstance(obj, dict) and all(obj.get(k) == v for k, v in exp_fields.items()):
                    return True, "ok"
            except Exception:
                continue
        return False, f"json fields {exp_fields!r} not found"
    if atype == "ordered_lines":
        exp_lines = list(assertion["expected_lines"])
        lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
        pos = 0
        for ln in lines:
            if pos < len(exp_lines) and exp_lines[pos] in ln:
                pos += 1
        ok = pos == len(exp_lines)
        return ok, "ok" if ok else f"matched {pos}/{len(exp_lines)} ordered lines"
    return False, f"unknown assertion type {atype!r}"


def read_jsonl_since(path: Path, offset: int) -> tuple[list[dict[str, Any]], int]:
    if not path.exists():
        return [], offset
    with path.open("rb") as fh:
        fh.seek(offset)
        raw = fh.read()
        new_offset = fh.tell()
    records: list[dict[str, Any]] = []
    for line in raw.decode("utf-8", errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            records.append(json.loads(line))
        except Exception:
            continue
    return records, new_offset


def start_mock_server(
    log_dir: Path,
    ready_file: Path,
    *,
    latency_ms: float = 15.0,
    warm_cache_tokens: int = 0,
) -> tuple[subprocess.Popen[Any], int, int]:
    proc = subprocess.Popen(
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
            str(latency_ms),
            "--warm-cache-tokens",
            str(warm_cache_tokens),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    deadline = time.monotonic() + 10.0
    while not ready_file.exists():
        if proc.poll() is not None:
            raise RuntimeError(f"mock_server exited early: {proc.stderr.read().decode(errors='replace')}")
        if time.monotonic() > deadline:
            proc.kill()
            raise RuntimeError("Timed out waiting for mock_server readiness")
        time.sleep(0.05)
    info = json.loads(ready_file.read_text(encoding="utf-8"))
    return proc, int(info["mock_port"]), int(info["sink_port"])


def stop_process(proc: subprocess.Popen[Any] | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=3.0)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=2.0)


def build_sanitized_hprod_config(
    *,
    real_hermes_config: Path,
    hermes_py: Path,
    base_url: str,
    model: str,
    gw_port: int,
) -> str:
    """Read live ~/.hermes/config.yaml READ-ONLY and return a secret-free sanitized YAML snapshot."""
    helper = r"""
import json, sys, yaml
src, base_url, model, gw_port = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
with open(src, "r", encoding="utf-8") as fh:
    cfg = yaml.safe_load(fh) or {}
# Strip all live-host/auth/tailnet/secret/path-bearing sections
for drop_key in ("dashboard", "webapp", "bot_peers", "update", "mcp_servers", "secrets", "credentials"):
    cfg.pop(drop_key, None)
cfg["model"] = {
    "default": model,
    "provider": "openrouter",
    "base_url": base_url,
    "api_mode": "chat_completions",
}
cfg.setdefault("gateway", {})
cfg["gateway"]["api_port"] = gw_port
cfg["gateway"]["multiplex_profiles"] = False
cfg["gateway"]["unmanaged_idle_exit_seconds"] = 600
cfg["webapp"] = {"enabled": False}
cfg.setdefault("streaming", {})
cfg["streaming"]["enabled"] = False
cfg.setdefault("display", {})
cfg["display"]["streaming"] = False
# Redirect auxiliary blocks away from live endpoints (none should run on blank single turn)
aux = cfg.get("auxiliary")
if isinstance(aux, dict):
    for k, v in aux.items():
        if isinstance(v, dict):
            v["base_url"] = base_url
            v.pop("api_key", None)
print(yaml.safe_dump(cfg, sort_keys=False))
"""
    return subprocess.check_output(
        [str(hermes_py), "-c", helper, str(real_hermes_config), base_url, model, str(gw_port)],
        text=True,
        timeout=15.0,
    )


def wait_for_hermes_gateway(
    state_file: Path,
    gw_proc: subprocess.Popen[Any],
    gw_port: int,
    timeout_s: float = 25.0,
) -> tuple[bool, float, str]:
    import socket as _sock
    t0 = time.monotonic()
    while time.monotonic() - t0 < timeout_s:
        if gw_proc.poll() is not None:
            err = ""
            if gw_proc.stderr:
                try:
                    err = gw_proc.stderr.read().decode("utf-8", errors="replace")[-1200:]
                except Exception:
                    pass
            return False, (time.monotonic() - t0) * 1000.0, f"exited rc={gw_proc.returncode}: {err}"
        if state_file.exists():
            try:
                st = json.loads(state_file.read_text(encoding="utf-8"))
                gstate = st.get("gateway_state") or st.get("state")
                if gstate in ("ready", "running"):
                    s = _sock.socket(_sock.AF_INET, _sock.SOCK_STREAM)
                    s.settimeout(0.2)
                    try:
                        if s.connect_ex(("127.0.0.1", gw_port)) == 0:
                            return True, (time.monotonic() - t0) * 1000.0, f"http://127.0.0.1:{gw_port}"
                    finally:
                        s.close()
            except Exception:
                pass
        time.sleep(0.05)
    return False, (time.monotonic() - t0) * 1000.0, "timeout"


def paired_bootstrap_log_ratio(
    treat_by_task: dict[str, list[float]],
    ctrl_by_task: dict[str, list[float]],
    *,
    n_boot: int = 2000,
    seed: int = 20261220,
) -> dict[str, Any]:
    common = sorted(set(treat_by_task) & set(ctrl_by_task))
    if not common:
        return {"status": "indeterminate", "reason": "no_common_tasks"}
    log_ratios: list[float] = []
    for tid in common:
        tv = [x for x in treat_by_task[tid] if x is not None and x > 0]
        cv = [x for x in ctrl_by_task[tid] if x is not None and x > 0]
        if not tv or not cv:
            return {"status": "indeterminate", "reason": f"non_positive_or_missing_in_{tid}"}
        t_med = statistics.median(tv)
        c_med = statistics.median(cv)
        if t_med <= 0 or c_med <= 0:
            return {"status": "indeterminate", "reason": f"non_positive_median_in_{tid}"}
        log_ratios.append(math.log(t_med / c_med))
    rng = random.Random(seed)
    n = len(log_ratios)
    point = math.exp(sum(log_ratios) / n)
    boots = sorted(
        math.exp(sum(log_ratios[rng.randrange(n)] for _ in range(n)) / n)
        for _ in range(n_boot)
    )
    lo = boots[int(0.025 * n_boot)]
    hi = boots[int(0.975 * n_boot)]
    return {
        "status": "computed",
        "tasks_paired": n,
        "ratio": round(point, 4),
        "ci95_low": round(lo, 4),
        "ci95_high": round(hi, 4),
    }


# ---------------------------------------------------------------------------
# Phase A: Arm execution helpers
# ---------------------------------------------------------------------------

H0_PY_SINGLE_SCRIPT = r"""
import json, os, sys, time
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from run_agent import AIAgent
t_init0 = time.monotonic_ns()
agent = AIAgent(
    model=os.environ["S0_MODEL"],
    provider="openrouter",
    base_url=os.environ["MOCK_BASE_URL"],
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
init_ms = (time.monotonic_ns() - t_init0) / 1e6
prompts = json.loads(os.environ["S0_PROMPTS_JSON"])
out = []
for item in prompts:
    t0 = time.monotonic_ns()
    res = agent.run_conversation(user_message=item["prompt"])
    wall_ms = (time.monotonic_ns() - t0) / 1e6
    out.append({
        "fixture_id": item["id"],
        "final_response": res.get("final_response") or "",
        "api_calls": res.get("api_calls"),
        "turn_wall_ms": round(wall_ms, 3),
    })
print(json.dumps({"init_ms": round(init_ms, 3), "results": out}))
"""


def run_arm_trials(
    arm_id: str,
    *,
    fixtures: list[dict[str, Any]],
    replicas: int,
    model: str,
    provider_only: list[str],
    mock_port: int,
    sink_port: int,
    log_dir: Path,
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    real_hermes_config: Path,
    protected_dir: Path,
) -> dict[str, Any]:
    base_url = f"http://127.0.0.1:{mock_port}/v1"
    mock_log_path = log_dir / "mock_events.jsonl"
    sink_log_path = log_dir / "sink_events.jsonl"
    # Use short directory names so macOS 104-byte AF_UNIX sun_path limit is never exceeded.
    short_tag = hashlib.sha256(arm_id.encode("utf-8")).hexdigest()[:6]
    arm_scratch = run_scratch / f"a_{short_tag}"
    arm_scratch.mkdir(parents=True, exist_ok=True)

    pt_before = snapshot_directory_tree(protected_dir)
    mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
    sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    trials: list[dict[str, Any]] = []
    arm_notes: list[str] = []
    gw_proc: subprocess.Popen[Any] | None = None
    gw_port = 0
    gw_startup_ms: float | None = None
    gw_match_substr: str | None = None
    status = "executed"

    # Setup arm-specific config & optional in-sandbox daemon
    if arm_id in ("H0-CLI", "H-Stock", "H-Prod"):
        gw_port = allocate_unbound_loopback_port()
        hh = arm_scratch / "hh"
        hh.mkdir(parents=True, exist_ok=True)
        if arm_id == "H0-CLI":
            cfg_text = (
                (HERE / "hermes_zero_config.yaml")
                .read_text(encoding="utf-8")
                .replace("__MOCK_BASE_URL__", base_url)
                .replace("__GATEWAY_API_PORT__", str(gw_port))
            )
        elif arm_id == "H-Stock":
            cfg_text = (
                f"_config_version: 60\n"
                f"model:\n"
                f"  default: \"{model}\"\n"
                f"  provider: \"openrouter\"\n"
                f"  base_url: \"{base_url}\"\n"
                f"  api_mode: \"chat_completions\"\n"
                f"webapp:\n"
                f"  enabled: false\n"
                f"gateway:\n"
                f"  api_port: {gw_port}\n"
                f"  unmanaged_idle_exit_seconds: 600\n"
                f"  multiplex_profiles: false\n"
            )
        else:
            cfg_text = build_sanitized_hprod_config(
                real_hermes_config=real_hermes_config,
                hermes_py=hermes_py,
                base_url=base_url,
                model=model,
                gw_port=gw_port,
            )
        (hh / "config.yaml").write_text(cfg_text, encoding="utf-8")
        (hh / ".env").write_text(f"OPENROUTER_API_KEY={FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")
        gw_match_substr = str(hh)

        gw_env = build_scrubbed_env(
            scratch_root=arm_scratch,
            sink_port=sink_port,
            extra_env={
                "PYTHONPATH": str(hermes_root),
                "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
                "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                "HERMES_DISABLE_LAZY_INSTALLS": "1",
            },
        )
        gw_cmd = build_sandbox_cmd(
            [
                str(hermes_py),
                "-m",
                "hermes_cli.main",
                "--profile",
                "default",
                "gateway",
                "run",
                "--quiet",
                "--idle-exit",
                "--sessions-only",
            ],
            scratch_dir=arm_scratch,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=gw_port,
        )
        gw_proc = subprocess.Popen(
            gw_cmd,
            env=gw_env,
            cwd=str(arm_scratch / "home"),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        ok_gw, gw_startup_ms, gw_detail = wait_for_hermes_gateway(hh / "gateway_state.json", gw_proc, gw_port, timeout_s=30.0)
        if not ok_gw:
            arm_notes.append(f"in-sandbox gateway failed to start: {gw_detail}")
            status = "failed_gateway_start"

    elif arm_id == "H0-Py":
        hh = arm_scratch / "hh"
        hh.mkdir(parents=True, exist_ok=True)
        cfg_text = (
            (HERE / "hermes_zero_config.yaml")
            .read_text(encoding="utf-8")
            .replace("__MOCK_BASE_URL__", base_url)
            .replace("__GATEWAY_API_PORT__", "0")
        )
        (hh / "config.yaml").write_text(cfg_text, encoding="utf-8")

    elif arm_id in ("Ref-Pi", "Ref-Pi-Tools"):
        pi_dir = arm_scratch / "pi_agent"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "models.json").write_text(
            json.dumps(
                {
                    "providers": {
                        "s0mock": {
                            "baseUrl": base_url,
                            "api": "openai-completions",
                            "apiKey": FAKE_SENTINEL_API_KEY,
                            "models": [{"id": model, "name": "s0-mock"}],
                        }
                    }
                }
            ),
            encoding="utf-8",
        )

    elif arm_id == "Ref-OC":
        oc_cfg_dir = arm_scratch / "xdg_config" / "opencode"
        oc_cfg_dir.mkdir(parents=True, exist_ok=True)
        (oc_cfg_dir / "opencode.json").write_text(
            json.dumps(
                {
                    "$schema": "https://opencode.ai/config.json",
                    "provider": {
                        "s0mock": {
                            "npm": "@ai-sdk/openai-compatible",
                            "name": "s0mock",
                            "options": {"baseURL": base_url, "apiKey": FAKE_SENTINEL_API_KEY},
                            "models": {"deepseek-v4.1-flash-1214": {"name": "s0-mock"}},
                        }
                    },
                }
            ),
            encoding="utf-8",
        )

    elif arm_id == "Ref-Codex":
        cx_home = arm_scratch / "codex_home"
        cx_home.mkdir(parents=True, exist_ok=True)
        (cx_home / "config.toml").write_text(
            f'model = "{model}"\n'
            f'model_provider = "s0mock"\n\n'
            f"[model_providers.s0mock]\n"
            f'name = "s0mock"\n'
            f'base_url = "{base_url}"\n'
            f'env_key = "S0_CODEX_API_KEY"\n'
            f'wire_api = "responses"\n',
            encoding="utf-8",
        )

    # Record startup mock/sink events before timed trials begin (e.g., gateway boot egress)
    startup_mock_ev, mock_off = read_jsonl_since(mock_log_path, mock_off)
    startup_sink_ev, sink_off = read_jsonl_since(sink_log_path, sink_off)

    try:
        if status == "executed":
            for rep in range(1, replicas + 1):
                phase_label = "cold" if rep == 1 else "warm"
                for fx in fixtures:
                    fid = fx["id"]
                    prompt = fx["prompt"]
                    t_mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
                    t_sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

                    trial_internal_port = gw_port
                    extra_env: dict[str, str] = {}
                    cmd: list[str] = []

                    if arm_id == "CR-0":
                        extra_env = {"OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY}
                        cmd = [
                            sys.executable,
                            str(HERE / "clean_room_t0.py"),
                            "--base-url",
                            base_url,
                            "--model",
                            model,
                            "--provider-only",
                            ",".join(provider_only),
                            "--prompt",
                            prompt,
                            "--json-out",
                        ]
                    elif arm_id == "H0-Py":
                        extra_env = {
                            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
                            "HERMES_AGENT_ROOT": str(hermes_root),
                            "MOCK_BASE_URL": base_url,
                            "S0_MODEL": model,
                            "S0_PROMPTS_JSON": json.dumps([{"id": fid, "prompt": prompt}]),
                            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                            "HERMES_DISABLE_LAZY_INSTALLS": "1",
                        }
                        cmd = [str(hermes_py), "-c", H0_PY_SINGLE_SCRIPT]
                    elif arm_id in ("H0-CLI", "H-Stock", "H-Prod"):
                        extra_env = {
                            "PYTHONPATH": str(hermes_root),
                            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
                            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                            "HERMES_DISABLE_LAZY_INSTALLS": "1",
                        }
                        cmd = [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q"]
                        if arm_id == "H0-CLI":
                            cmd.append("--ignore-rules")
                        cmd.extend(["-q", prompt])
                    elif arm_id == "Ref-Pi":
                        pi_bin = shutil.which("pi")
                        if not pi_bin:
                            status = "unavailable_binary"
                            break
                        extra_env = {"PI_CODING_AGENT_DIR": str(arm_scratch / "pi_agent"), "PI_OFFLINE": "1"}
                        cmd = [
                            pi_bin,
                            "-p",
                            "--no-session",
                            "--no-tools",
                            "--no-extensions",
                            "--no-skills",
                            "--no-prompt-templates",
                            "--no-themes",
                            "--no-context-files",
                            "--offline",
                            "--provider",
                            "s0mock",
                            "--model",
                            model,
                            prompt,
                        ]
                    elif arm_id == "Ref-Pi-Tools":
                        pi_bin = shutil.which("pi")
                        if not pi_bin:
                            status = "unavailable_binary"
                            break
                        extra_env = {"PI_CODING_AGENT_DIR": str(arm_scratch / "pi_agent"), "PI_OFFLINE": "1"}
                        cmd = [
                            pi_bin,
                            "-p",
                            "--no-session",
                            "--tools",
                            "read,bash,edit,write",
                            "--no-extensions",
                            "--no-skills",
                            "--no-prompt-templates",
                            "--no-themes",
                            "--no-context-files",
                            "--offline",
                            "--provider",
                            "s0mock",
                            "--model",
                            model,
                            prompt,
                        ]
                    elif arm_id == "Ref-OC":
                        oc_bin = shutil.which("opencode") or str(Path.home() / ".opencode" / "bin" / "opencode")
                        if not Path(oc_bin).exists():
                            status = "unavailable_binary"
                            break
                        trial_internal_port = allocate_unbound_loopback_port()
                        extra_env = {
                            "OPENCODE_DISABLE_AUTOCOMPACT": "1",
                            "OPENCODE_DISABLE_MODELS_FETCH": "1",
                        }
                        cmd = [
                            oc_bin,
                            "run",
                            "--pure",
                            "--port",
                            str(trial_internal_port),
                            "-m",
                            "s0mock/deepseek-v4.1-flash-1214",
                            prompt,
                        ]
                    elif arm_id == "Ref-Codex":
                        cx_bin = shutil.which("codex")
                        if not cx_bin:
                            status = "unavailable_binary"
                            break
                        extra_env = {
                            "CODEX_HOME": str(arm_scratch / "codex_home"),
                            "S0_CODEX_API_KEY": FAKE_SENTINEL_API_KEY,
                        }
                        cmd = [
                            cx_bin,
                            "exec",
                            "--skip-git-repo-check",
                            "-c",
                            'sandbox_mode="read-only"',
                            prompt,
                        ]
                    else:
                        raise ValueError(f"Unknown arm_id: {arm_id}")

                    env = build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
                    sb_cmd = build_sandbox_cmd(
                        cmd,
                        scratch_dir=arm_scratch,
                        mock_port=mock_port,
                        sink_port=sink_port,
                        sentinel_cred_dir=sentinel_cred_dir,
                        internal_port=trial_internal_port,
                    )

                    # Snapshot daemon cumulative counters before trial if gateway daemon is running
                    gw_before = sample_pid_rusage(gw_proc.pid) if (gw_proc and gw_proc.poll() is None) else None

                    proc = subprocess.Popen(
                        sb_cmd,
                        env=env,
                        cwd=str(arm_scratch / "home"),
                        stdout=subprocess.PIPE,
                        stderr=subprocess.PIPE,
                    )
                    rc, out_b, err_b, ps_sum = sample_process_tree_until_exit(
                        proc,
                        poll_interval_s=0.02,
                        extra_match_substr=gw_match_substr,
                        extra_pids=[gw_proc.pid] if (gw_proc and gw_proc.poll() is None) else None,
                        timeout_s=60.0,
                    )
                    gw_after = sample_pid_rusage(gw_proc.pid) if (gw_proc and gw_proc.poll() is None) else None

                    # Attribute gateway delta CPU/energy cleanly (instead of cumulative lifetime totals!)
                    cpu_user_ms = ps_sum.cpu_user_ms
                    cpu_sys_ms = ps_sum.cpu_system_ms
                    energy_j = ps_sum.energy_joules
                    if gw_proc and gw_before and gw_after:
                        # Remove cumulative pre-trial gateway CPU/energy if gateway PID was in tracked_pids
                        if gw_proc.pid in ps_sum.tracked_pids:
                            cpu_user_ms = max(0.0, round(cpu_user_ms - gw_before["user_ns"] / 1e6, 3))
                            cpu_sys_ms = max(0.0, round(cpu_sys_ms - gw_before["system_ns"] / 1e6, 3))
                            if energy_j is not None:
                                energy_j = max(0.0, round(energy_j - gw_before["energy_nj"] / 1e9, 6))
                        else:
                            cpu_user_ms = round(cpu_user_ms + max(0, gw_after["user_ns"] - gw_before["user_ns"]) / 1e6, 3)
                            cpu_sys_ms = round(cpu_sys_ms + max(0, gw_after["system_ns"] - gw_before["system_ns"]) / 1e6, 3)
                            if energy_j is not None:
                                energy_j = round(energy_j + max(0, gw_after["energy_nj"] - gw_before["energy_nj"]) / 1e9, 6)
                    cpu_total_ms = round(cpu_user_ms + cpu_sys_ms, 3)

                    stdout_txt = out_b.decode("utf-8", errors="replace")
                    stderr_txt = err_b.decode("utf-8", errors="replace")

                    # Extract response text & optional parser-capture check
                    parsed_text = stdout_txt
                    ttft_ms: float | None = None
                    synthetic_cost_captured: float | None = None
                    if arm_id == "CR-0" and rc == 0:
                        try:
                            j = json.loads(stdout_txt.strip())
                            parsed_text = str(j.get("text") or "")
                            ttft_ms = j.get("ttft_ms")
                            synthetic_cost_captured = j.get("captured_cost_usd")
                        except Exception:
                            pass
                    elif arm_id == "H0-Py" and rc == 0:
                        try:
                            j = json.loads(stdout_txt.strip())
                            rlist = j.get("results") or []
                            if rlist:
                                parsed_text = str(rlist[0].get("final_response") or "")
                        except Exception:
                            pass

                    passed, assert_msg = (False, f"exit_code={rc}") if rc != 0 else verify_assertion(parsed_text, fx["assertion"])

                    t_mock_ev, _ = read_jsonl_since(mock_log_path, t_mock_off)
                    t_sink_ev, _ = read_jsonl_since(sink_log_path, t_sink_off)

                    post_ev = [e for e in t_mock_ev if e.get("method") == "POST"]
                    cat_ev = [e for e in t_mock_ev if e.get("call_kind") == "catalog_fetch"]
                    warm_ev = [e for e in post_ev if e.get("is_cache_warm_replay")]
                    non_warm_post = [e for e in post_ev if not e.get("is_cache_warm_replay")]

                    main_calls = 1 if len(non_warm_post) >= 1 else 0
                    hidden_aux_calls = max(0, len(non_warm_post) - 1)
                    upstream_rtt_ms = round(sum(float(e.get("handler_ms", 0.0)) for e in post_ev), 3)
                    wall_residual_ms = round(ps_sum.wall_ms - upstream_rtt_ms, 3)

                    # Primary wire payload = largest POST matching fixture (or first POST)
                    primary_post = max(non_warm_post, key=lambda e: int(e.get("wire_bytes_total", 0))) if non_warm_post else {}

                    trials.append({
                        "arm_id": arm_id,
                        "replica": rep,
                        "phase": phase_label,
                        "fixture_id": fid,
                        "exit_code": rc,
                        "passed": passed,
                        "assertion_detail": assert_msg,
                        "stderr_tail": stderr_txt[-200:].strip() if not passed else "",
                        "calls": {
                            "main": main_calls,
                            "hidden_aux": hidden_aux_calls,
                            "retries": 0,
                            "delegation": 0,
                            "recovery": 0,
                            "cache_warms": len(warm_ev),
                            "catalog_fetches": len(cat_ev),
                            "total_post": len(post_ev),
                        },
                        "wire_bytes": {
                            "total": int(primary_post.get("wire_bytes_total", 0)),
                            "system": int(primary_post.get("wire_bytes_system", 0)),
                            "tools": int(primary_post.get("wire_bytes_tools", 0)),
                            "messages": int(primary_post.get("wire_bytes_messages", 0)),
                            "tool_count": int(primary_post.get("tool_count", 0)),
                            "all_posts_total": sum(int(e.get("wire_bytes_total", 0)) for e in post_ev),
                            "allow_fallbacks_sent": primary_post.get("allow_fallbacks"),
                            "has_cache_control": bool(primary_post.get("has_cache_control", False)),
                        },
                        "latency_ms": {
                            "wall_ms": ps_sum.wall_ms,
                            "ttft_ms": ttft_ms,
                            "upstream_rtt_ms": upstream_rtt_ms,
                            "wall_time_residual_ms": wall_residual_ms,
                        },
                        "cpu_ms": {
                            "user_ms": cpu_user_ms,
                            "system_ms": cpu_sys_ms,
                            "total_ms": cpu_total_ms,
                        },
                        "memory_bytes": {
                            "simultaneous_peak_rss": ps_sum.simultaneous_peak_rss_bytes,
                            "simultaneous_peak_phys_footprint": ps_sum.simultaneous_peak_phys_footprint_bytes,
                        },
                        "energy": {
                            "client_joules": energy_j,
                            "scope": ps_sum.energy_scope,
                            "status": ps_sum.energy_status,
                            "sample_coverage_pct": ps_sum.sample_coverage_pct,
                            "sampler_overhead_cpu_ms": ps_sum.sampler_overhead_cpu_ms,
                        },
                        "blocked_egress_attempts": len(t_sink_ev),
                        "blocked_egress_hosts": sorted({str(e.get("target_host") or e.get("path") or "") for e in t_sink_ev}),
                        "synthetic_mock_cost_parser_check": synthetic_cost_captured,
                    })

            # Dedicated warm in-process H0-Py measurement (single warm AIAgent running all 5 fixtures)
            if arm_id == "H0-Py":
                t_mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
                extra_env = {
                    "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
                    "HERMES_AGENT_ROOT": str(hermes_root),
                    "MOCK_BASE_URL": base_url,
                    "S0_MODEL": model,
                    "S0_PROMPTS_JSON": json.dumps([{"id": f["id"], "prompt": f["prompt"]} for f in fixtures]),
                    "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                    "HERMES_DISABLE_LAZY_INSTALLS": "1",
                }
                env = build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
                sb_cmd = build_sandbox_cmd(
                    [str(hermes_py), "-c", H0_PY_SINGLE_SCRIPT],
                    scratch_dir=arm_scratch,
                    mock_port=mock_port,
                    sink_port=sink_port,
                    sentinel_cred_dir=sentinel_cred_dir,
                    internal_port=0,
                )
                proc = subprocess.Popen(sb_cmd, env=env, cwd=str(arm_scratch / "home"), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                rc, out_b, _err_b, ps_sum = sample_process_tree_until_exit(proc, poll_interval_s=0.02, timeout_s=60.0)
                if rc == 0:
                    try:
                        j = json.loads(out_b.decode("utf-8", errors="replace").strip())
                        arm_notes.append(
                            f"H0-Py warm in-process 5-fixture batch: init_ms={j.get('init_ms')}, "
                            f"per_turn_wall_ms={[r.get('turn_wall_ms') for r in j.get('results', [])]}"
                        )
                    except Exception:
                        pass
    finally:
        stop_process(gw_proc)
        if gw_match_substr:
            terminate_pids_matching(gw_match_substr)

    scratch_writes = measure_scratch_writes(arm_scratch)
    pt_after = snapshot_directory_tree(protected_dir)
    pt_diff = diff_directory_snapshots(pt_before, pt_after)

    # Aggregate arm summary across all attempted trials (retaining failed-attempt costs!)
    attempted = len(trials)
    passed_cnt = sum(1 for t in trials if t["passed"])
    cold_trials = [t for t in trials if t["phase"] == "cold"]
    warm_trials = [t for t in trials if t["phase"] == "warm"]

    def _med(vals: list[float]) -> float | None:
        return round(statistics.median(vals), 3) if vals else None

    energy_vals = [t["energy"]["client_joules"] for t in trials if t["energy"]["client_joules"] is not None]
    all_blocked_hosts = sorted(
        {h for t in trials for h in t["blocked_egress_hosts"]}
        | {str(e.get("target_host") or e.get("path") or "") for e in startup_sink_ev}
    )

    return {
        "arm_id": arm_id,
        "status": status,
        "notes": arm_notes,
        "gateway_startup_ms": round(gw_startup_ms, 3) if gw_startup_ms is not None else None,
        "correctness": {
            "passed": passed_cnt,
            "attempted": attempted,
            "all_passed": (attempted > 0 and passed_cnt == attempted),
        },
        "metrics_summary": {
            "1_inference_calls": {
                "main": sum(t["calls"]["main"] for t in trials),
                "hidden_aux": sum(t["calls"]["hidden_aux"] for t in trials),
                "retries": sum(t["calls"]["retries"] for t in trials),
                "delegation": sum(t["calls"]["delegation"] for t in trials),
                "recovery": sum(t["calls"]["recovery"] for t in trials),
                "cache_warms": sum(t["calls"]["cache_warms"] for t in trials),
                "catalog_fetches": sum(t["calls"]["catalog_fetches"] for t in trials)
                + sum(1 for e in startup_mock_ev if e.get("call_kind") == "catalog_fetch"),
            },
            "2_wire_bytes_median": {
                "total": _med([t["wire_bytes"]["total"] for t in trials if t["wire_bytes"]["total"] > 0]),
                "system": _med([t["wire_bytes"]["system"] for t in trials if t["wire_bytes"]["total"] > 0]),
                "tools": _med([t["wire_bytes"]["tools"] for t in trials if t["wire_bytes"]["total"] > 0]),
                "messages": _med([t["wire_bytes"]["messages"] for t in trials if t["wire_bytes"]["total"] > 0]),
                "tool_count": int(statistics.median([t["wire_bytes"]["tool_count"] for t in trials])) if trials else 0,
                "allow_fallbacks_sent": trials[0]["wire_bytes"]["allow_fallbacks_sent"] if trials else None,
            },
            "3_real_billed_tokens": "N/A",
            "4_real_cost_usd": "N/A",
            "4_estimator_drift": "N/A",
            "5_latency_ms": {
                "cold_wall_ms_median": _med([t["latency_ms"]["wall_ms"] for t in cold_trials]),
                "warm_wall_ms_median": _med([t["latency_ms"]["wall_ms"] for t in warm_trials]),
                "all_wall_ms_median": _med([t["latency_ms"]["wall_ms"] for t in trials]),
                "all_wall_s_total": round(sum(t["latency_ms"]["wall_ms"] for t in trials) / 1000.0, 4),
                "upstream_rtt_ms_median": _med([t["latency_ms"]["upstream_rtt_ms"] for t in trials]),
                "cold_wall_residual_ms_median": _med([t["latency_ms"]["wall_time_residual_ms"] for t in cold_trials]),
                "warm_wall_residual_ms_median": _med([t["latency_ms"]["wall_time_residual_ms"] for t in warm_trials]),
            },
            "6_cpu_ms": {
                "median_total_ms": _med([t["cpu_ms"]["total_ms"] for t in trials]),
                "sum_total_ms": round(sum(t["cpu_ms"]["total_ms"] for t in trials), 3),
                "sum_user_ms": round(sum(t["cpu_ms"]["user_ms"] for t in trials), 3),
                "sum_system_ms": round(sum(t["cpu_ms"]["system_ms"] for t in trials), 3),
            },
            "7_memory_rss_mib": {
                "simultaneous_peak_rss_max_mib": round(
                    max((t["memory_bytes"]["simultaneous_peak_rss"] for t in trials), default=0) / (1024 * 1024), 2
                ),
                "simultaneous_peak_rss_median_mib": round(
                    statistics.median([t["memory_bytes"]["simultaneous_peak_rss"] for t in trials]) / (1024 * 1024), 2
                )
                if trials
                else 0.0,
                "simultaneous_peak_phys_footprint_max_mib": round(
                    max((t["memory_bytes"]["simultaneous_peak_phys_footprint"] for t in trials), default=0) / (1024 * 1024), 2
                ),
            },
            "8_disk_writes_and_hygiene": {
                "scratch_files_created": scratch_writes["file_count"],
                "scratch_bytes_written": scratch_writes["total_bytes"],
                "protected_target_unchanged": pt_diff["unchanged"],
                "protected_target_sha256": pt_diff["after_sha256"],
            },
            "9_network_activity": {
                "startup_blocked_egress_attempts": len(startup_sink_ev),
                "trial_blocked_egress_attempts": sum(t["blocked_egress_attempts"] for t in trials),
                "unique_blocked_hosts": all_blocked_hosts,
            },
            "10_client_energy": {
                "total_joules": round(sum(energy_vals), 6) if energy_vals else None,
                "median_per_trial_joules": round(statistics.median(energy_vals), 6) if energy_vals else None,
                "scope": "process_rusage_v6_ri_energy_nj",
                "status": "measured" if len(energy_vals) == len(trials) and trials else ("partial" if energy_vals else "unavailable"),
                "sample_coverage_pct_mean": round(
                    statistics.mean([t["energy"]["sample_coverage_pct"] for t in trials]), 2
                )
                if trials
                else 0.0,
                "sampler_overhead_cpu_ms_total": round(sum(t["energy"]["sampler_overhead_cpu_ms"] for t in trials), 3),
                "package_or_system_powermetrics_status": "unavailable_unprivileged_no_sudo",
                "cloud_datacenter_energy_status": "N/A_offline_s0",
            },
        },
        "trials": trials,
    }


# ---------------------------------------------------------------------------
# Edge-case resolution suite
# ---------------------------------------------------------------------------

def run_hermes_edge_cases(
    *,
    mock_port: int,
    sink_port: int,
    log_dir: Path,
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    model: str,
) -> dict[str, Any]:
    base_url = f"http://127.0.0.1:{mock_port}/v1"
    mock_log_path = log_dir / "mock_events.jsonl"
    sink_log_path = log_dir / "sink_events.jsonl"
    edge_results: dict[str, Any] = {}

    # 1. Cold `hermes chat -Q` detach behavior under strict Seatbelt blocking launchctl
    sc1 = run_scratch / "e_cd"
    hh1 = sc1 / "hh"
    hh1.mkdir(parents=True, exist_ok=True)
    gw_port1 = allocate_unbound_loopback_port()
    (hh1 / "config.yaml").write_text(
        (HERE / "hermes_zero_config.yaml")
        .read_text(encoding="utf-8")
        .replace("__MOCK_BASE_URL__", base_url)
        .replace("__GATEWAY_API_PORT__", str(gw_port1)),
        encoding="utf-8",
    )
    (hh1 / ".env").write_text(f"OPENROUTER_API_KEY={FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")
    env1 = build_scrubbed_env(
        scratch_root=sc1,
        sink_port=sink_port,
        extra_env={
            "PYTHONPATH": str(hermes_root),
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_INSTALL_STATE_DIR": str(sc1 / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        },
    )
    s_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0
    cmd1 = build_sandbox_cmd(
        [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q", "--ignore-rules", "-q", "Fixture S0-P1: HONK_S0_P1_OK:42"],
        scratch_dir=sc1,
        mock_port=mock_port,
        sink_port=sink_port,
        sentinel_cred_dir=sentinel_cred_dir,
        internal_port=gw_port1,
    )
    cp1 = subprocess.run(cmd1, env=env1, cwd=str(sc1 / "home"), capture_output=True, text=True, timeout=30.0)
    sink_ev1, _ = read_jsonl_since(sink_log_path, s_off)
    edge_results["cold_chat_Q_detach_under_no_launchctl"] = {
        "exit_code": cp1.returncode,
        "stdout": cp1.stdout.strip()[:300],
        "gateway_state_created": (hh1 / "gateway_state.json").exists(),
        "blocked_startup_egress_hosts": sorted({str(e.get("target_host") or e.get("path") or "") for e in sink_ev1}),
        "root_cause": "hermes_cli/gateway_runtime_service.py:221 invokes launchctl print unconditionally on macOS; blocking launchctl (required to prevent sandbox escape via gateway_launchd_runtime.py:124) causes fail-closed service_manager_unavailable.",
    }

    # 2. `--ignore-rules` runtime wire diff (with synthetic SOUL.md and AGENTS.md present)
    sc2 = run_scratch / "e_ir"
    hh2 = sc2 / "hh"
    hh2.mkdir(parents=True, exist_ok=True)
    work2 = sc2 / "work"
    work2.mkdir(parents=True, exist_ok=True)
    gw_port2 = allocate_unbound_loopback_port()
    (hh2 / "config.yaml").write_text(
        (HERE / "hermes_zero_config.yaml")
        .read_text(encoding="utf-8")
        .replace("__MOCK_BASE_URL__", base_url)
        .replace("__GATEWAY_API_PORT__", str(gw_port2)),
        encoding="utf-8",
    )
    (hh2 / ".env").write_text(f"OPENROUTER_API_KEY={FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")
    (hh2 / "SOUL.md").write_text("SYNTHETIC_SOUL_RULE_BLOCK " * 25, encoding="utf-8")
    (work2 / "AGENTS.md").write_text("SYNTHETIC_AGENTS_RULE_BLOCK " * 25, encoding="utf-8")
    env2 = build_scrubbed_env(
        scratch_root=sc2,
        sink_port=sink_port,
        extra_env={
            "PYTHONPATH": str(hermes_root),
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_INSTALL_STATE_DIR": str(sc2 / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        },
    )
    gw2 = subprocess.Popen(
        build_sandbox_cmd(
            [str(hermes_py), "-m", "hermes_cli.main", "--profile", "default", "gateway", "run", "--quiet", "--idle-exit", "--sessions-only"],
            scratch_dir=sc2,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=gw_port2,
        ),
        env=env2,
        cwd=str(work2),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        ok2, _ms2, _det2 = wait_for_hermes_gateway(hh2 / "gateway_state.json", gw2, gw_port2, timeout_s=25.0)
        pair_res: dict[str, Any] = {"gateway_ready": ok2}
        if ok2:
            for lbl, flags in [("without_ignore_rules", []), ("with_ignore_rules", ["--ignore-rules"])]:
                m_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
                c = build_sandbox_cmd(
                    [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q", *flags, "-q", "Fixture S0-P1: HONK_S0_P1_OK:42"],
                    scratch_dir=sc2,
                    mock_port=mock_port,
                    sink_port=sink_port,
                    sentinel_cred_dir=sentinel_cred_dir,
                    internal_port=gw_port2,
                )
                cp = subprocess.run(c, env=env2, cwd=str(work2), capture_output=True, text=True, timeout=30.0)
                ev, _ = read_jsonl_since(mock_log_path, m_off)
                posts = [e for e in ev if e.get("method") == "POST"]
                pair_res[lbl] = {
                    "exit_code": cp.returncode,
                    "wire_bytes_system": posts[0]["wire_bytes_system"] if posts else None,
                    "wire_bytes_total": posts[0]["wire_bytes_total"] if posts else None,
                }
            if pair_res.get("without_ignore_rules", {}).get("wire_bytes_system") and pair_res.get("with_ignore_rules", {}).get("wire_bytes_system"):
                pair_res["system_bytes_delta"] = (
                    pair_res["with_ignore_rules"]["wire_bytes_system"]
                    - pair_res["without_ignore_rules"]["wire_bytes_system"]
                )
        edge_results["ignore_rules_runtime_effect"] = pair_res
    finally:
        stop_process(gw2)
        terminate_pids_matching(str(hh2))

    # 3. Hostname-dependent proxy-vs-native cache difference (agent_runtime_helpers.py:1328-1378)
    cache_probe_code = r"""
import json, os, sys, types
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from agent import agent_runtime_helpers as arh
# Locate the exact cache-policy function around lines 1310-1406
fn_name = None
for name, obj in vars(arh).items():
    if callable(obj) and hasattr(obj, "__code__") and 1290 <= obj.__code__.co_firstlineno <= 1330:
        fn_name = name
        break
fn = getattr(arh, fn_name)
dummy = types.SimpleNamespace(
    provider="openrouter", base_url="", api_mode="chat_completions", model="",
    api_key="", _custom_providers=None, _cache_disabled=False, prompt_caching_enabled=True,
)
cases = [
    ("openrouter_native_claude", "openrouter", "https://openrouter.ai/api/v1", "chat_completions", "anthropic/claude-sonnet-4"),
    ("loopback_proxy_claude", "openrouter", "http://127.0.0.1:18080/v1", "chat_completions", "anthropic/claude-sonnet-4"),
    ("openrouter_native_deepseek", "openrouter", "https://openrouter.ai/api/v1", "chat_completions", "deepseek/deepseek-v4.1-flash-1214"),
    ("loopback_proxy_deepseek", "openrouter", "http://127.0.0.1:18080/v1", "chat_completions", "deepseek/deepseek-v4.1-flash-1214"),
    ("openrouter_native_kimi", "openrouter", "https://openrouter.ai/api/v1", "chat_completions", "moonshotai/kimi-k2.6"),
    ("loopback_proxy_kimi", "openrouter", "http://127.0.0.1:18080/v1", "chat_completions", "moonshotai/kimi-k2.6"),
]
out = {"function": fn_name, "cases": {}}
for label, prov, url, mode, mod in cases:
    try:
        res = fn(dummy, provider=prov, base_url=url, api_mode=mode, model=mod)
        out["cases"][label] = {"use_cache_markers": bool(res[0]), "native_anthropic_layout": bool(res[1])}
    except Exception as exc:
        out["cases"][label] = {"error": str(exc)}
print(json.dumps(out))
"""
    sc3 = run_scratch / "edge_cache_hostname"
    sc3.mkdir(parents=True, exist_ok=True)
    env3 = build_scrubbed_env(
        scratch_root=sc3,
        sink_port=sink_port,
        extra_env={
            "HERMES_AGENT_ROOT": str(hermes_root),
            "HERMES_INSTALL_STATE_DIR": str(sc3 / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        },
    )
    cp3 = subprocess.run(
        build_sandbox_cmd(
            [str(hermes_py), "-c", cache_probe_code],
            scratch_dir=sc3,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=0,
        ),
        env=env3,
        capture_output=True,
        text=True,
        timeout=20.0,
    )
    if cp3.returncode == 0:
        edge_results["proxy_vs_native_hostname_cache_diff"] = json.loads(cp3.stdout.strip())
    else:
        edge_results["proxy_vs_native_hostname_cache_diff"] = {"error": cp3.stderr.strip()[:300]}

    return edge_results


# ---------------------------------------------------------------------------
# Phase B: >=35-minute (2,100 s) baseline idle observation
# ---------------------------------------------------------------------------

H0_PY_IDLE_SCRIPT = r"""
import json, os, signal, sys, time
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from run_agent import AIAgent
stop = False
def _sig(_s, _f):
    global stop
    stop = True
signal.signal(signal.SIGTERM, _sig)
agent = AIAgent(
    model=os.environ["S0_MODEL"],
    provider="openrouter",
    base_url=os.environ["MOCK_BASE_URL"],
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
res = agent.run_conversation(user_message="Fixture S0-P1: Reply with HONK_S0_P1_OK:42")
print(json.dumps({"turn_done": True, "reply": res.get("final_response")}), flush=True)
hold_s = float(os.environ["S0_IDLE_HOLD_S"])
deadline = time.monotonic() + hold_s
while not stop and time.monotonic() < deadline:
    time.sleep(1.0)
"""


def run_baseline_idle_observation(
    *,
    hold_seconds: int,
    mock_port: int,
    sink_port: int,
    log_dir: Path,
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    model: str,
) -> dict[str, Any]:
    """Quiesced >=35-minute (2,100 s) baseline idle observation of H0-Py and H0-CLI gateway."""
    base_url = f"http://127.0.0.1:{mock_port}/v1"
    mock_log_path = log_dir / "mock_events.jsonl"
    sink_log_path = log_dir / "sink_events.jsonl"

    # 1. Start H0-Py idle process (cache_ttl: off)
    sc_py = run_scratch / "i_py"
    hh_py = sc_py / "hh"
    hh_py.mkdir(parents=True, exist_ok=True)
    (hh_py / "config.yaml").write_text(
        (HERE / "hermes_zero_config.yaml")
        .read_text(encoding="utf-8")
        .replace("__MOCK_BASE_URL__", base_url)
        .replace("__GATEWAY_API_PORT__", "0"),
        encoding="utf-8",
    )
    env_py = build_scrubbed_env(
        scratch_root=sc_py,
        sink_port=sink_port,
        extra_env={
            "HERMES_AGENT_ROOT": str(hermes_root),
            "MOCK_BASE_URL": base_url,
            "S0_MODEL": model,
            "S0_IDLE_HOLD_S": str(hold_seconds + 30),
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_INSTALL_STATE_DIR": str(sc_py / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        },
    )
    py_proc = subprocess.Popen(
        build_sandbox_cmd(
            [str(hermes_py), "-c", H0_PY_IDLE_SCRIPT],
            scratch_dir=sc_py,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=0,
        ),
        env=env_py,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    # Wait for H0-Py initial turn completion line
    py_turn_line = py_proc.stdout.readline().strip() if py_proc.stdout else ""

    # 2. Start H0-CLI gateway with default unmanaged_idle_exit_seconds=600 and execute 1 chat -Q turn
    sc_cli = run_scratch / "i_cli"
    hh_cli = sc_cli / "hh"
    hh_cli.mkdir(parents=True, exist_ok=True)
    gw_port = allocate_unbound_loopback_port()
    (hh_cli / "config.yaml").write_text(
        (HERE / "hermes_zero_config.yaml")
        .read_text(encoding="utf-8")
        .replace("__MOCK_BASE_URL__", base_url)
        .replace("__GATEWAY_API_PORT__", str(gw_port)),
        encoding="utf-8",
    )
    (hh_cli / ".env").write_text(f"OPENROUTER_API_KEY={FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")
    env_cli = build_scrubbed_env(
        scratch_root=sc_cli,
        sink_port=sink_port,
        extra_env={
            "PYTHONPATH": str(hermes_root),
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_INSTALL_STATE_DIR": str(sc_cli / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        },
    )
    gw_proc = subprocess.Popen(
        build_sandbox_cmd(
            [str(hermes_py), "-m", "hermes_cli.main", "--profile", "default", "gateway", "run", "--quiet", "--idle-exit", "--sessions-only"],
            scratch_dir=sc_cli,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=gw_port,
        ),
        env=env_cli,
        cwd=str(sc_cli / "home"),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    gw_ok, _gw_ms, _gw_det = wait_for_hermes_gateway(hh_cli / "gateway_state.json", gw_proc, gw_port, timeout_s=25.0)
    cli_turn_rc = -1
    if gw_ok:
        cp_cli = subprocess.run(
            build_sandbox_cmd(
                [str(hermes_py), "-m", "hermes_cli.main", "chat", "-Q", "--ignore-rules", "-q", "Fixture S0-P1: HONK_S0_P1_OK:42"],
                scratch_dir=sc_cli,
                mock_port=mock_port,
                sink_port=sink_port,
                sentinel_cred_dir=sentinel_cred_dir,
                internal_port=gw_port,
            ),
            env=env_cli,
            cwd=str(sc_cli / "home"),
            capture_output=True,
            text=True,
            timeout=30.0,
        )
        cli_turn_rc = cp_cli.returncode

    # Begin post-turn idle observation window
    idle_start_utc = utc_now_iso()
    t_idle0 = time.monotonic()
    mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
    sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    py_start_ru = sample_pid_rusage(py_proc.pid)
    gw_start_ru = sample_pid_rusage(gw_proc.pid) if gw_proc.poll() is None else None
    py_last_ru = py_start_ru
    gw_last_ru = gw_start_ru

    py_rss_samples: list[int] = []
    gw_rss_samples: list[int] = []
    gw_exit_elapsed_s: float | None = None
    gw_exit_rc: int | None = None
    sampler_cpu_t0 = time.process_time_ns()
    sample_interval = 10.0 if hold_seconds >= 120 else 1.0
    samples_attempted = 0
    samples_collected = 0

    try:
        while True:
            elapsed = time.monotonic() - t_idle0
            samples_attempted += 1
            got_any = False
            if py_proc.poll() is None:
                ru = sample_pid_rusage(py_proc.pid)
                if ru is not None:
                    got_any = True
                    py_last_ru = ru
                    py_rss_samples.append(ru["resident_bytes"])
            if gw_proc.poll() is None:
                ru = sample_pid_rusage(gw_proc.pid)
                if ru is not None:
                    got_any = True
                    gw_last_ru = ru
                    gw_rss_samples.append(ru["resident_bytes"])
            elif gw_exit_elapsed_s is None:
                gw_exit_elapsed_s = round(elapsed, 2)
                gw_exit_rc = gw_proc.returncode
            if got_any:
                samples_collected += 1
            if elapsed >= hold_seconds:
                break
            time.sleep(min(sample_interval, max(0.1, hold_seconds - elapsed)))
    finally:
        actual_hold_s = round(time.monotonic() - t_idle0, 2)
        sampler_overhead_ms = round((time.process_time_ns() - sampler_cpu_t0) / 1e6, 3)
        idle_end_utc = utc_now_iso()
        idle_mock_ev, _ = read_jsonl_since(mock_log_path, mock_off)
        idle_sink_ev, _ = read_jsonl_since(sink_log_path, sink_off)
        gw_state_post: dict[str, Any] = {}
        if (hh_cli / "gateway_state.json").exists():
            try:
                gw_state_post = json.loads((hh_cli / "gateway_state.json").read_text(encoding="utf-8"))
            except Exception:
                pass
        stop_process(py_proc)
        stop_process(gw_proc)
        terminate_pids_matching(str(hh_cli))

    def _delta_energy_j(start_ru: dict[str, int] | None, end_ru: dict[str, int] | None) -> float | None:
        if not start_ru or not end_ru:
            return None
        d = max(0, end_ru["energy_nj"] - start_ru["energy_nj"])
        return round(d / 1e9, 6)

    def _delta_cpu_ms(start_ru: dict[str, int] | None, end_ru: dict[str, int] | None) -> float | None:
        if not start_ru or not end_ru:
            return None
        du = max(0, end_ru["user_ns"] - start_ru["user_ns"])
        ds = max(0, end_ru["system_ns"] - start_ru["system_ns"])
        return round((du + ds) / 1e6, 3)

    return {
        "started_utc": idle_start_utc,
        "ended_utc": idle_end_utc,
        "target_hold_seconds": hold_seconds,
        "actual_hold_seconds": actual_hold_s,
        "h0_py_initial_turn_line": py_turn_line[:120],
        "h0_cli_initial_turn_rc": cli_turn_rc,
        "h0_py_idle": {
            "steady_state_rss_median_mib": round(statistics.median(py_rss_samples) / (1024 * 1024), 2) if py_rss_samples else None,
            "steady_state_rss_max_mib": round(max(py_rss_samples) / (1024 * 1024), 2) if py_rss_samples else None,
            "idle_cpu_total_ms": _delta_cpu_ms(py_start_ru, py_last_ru),
            "idle_energy_joules": _delta_energy_j(py_start_ru, py_last_ru),
            "energy_scope": "process_rusage_v6_ri_energy_nj",
        },
        "h0_cli_gateway_idle": {
            "steady_state_rss_median_mib": round(statistics.median(gw_rss_samples) / (1024 * 1024), 2) if gw_rss_samples else None,
            "steady_state_rss_max_mib": round(max(gw_rss_samples) / (1024 * 1024), 2) if gw_rss_samples else None,
            "idle_cpu_total_ms": _delta_cpu_ms(gw_start_ru, gw_last_ru),
            "idle_energy_joules": _delta_energy_j(gw_start_ru, gw_last_ru),
            "energy_scope": "process_rusage_v6_ri_energy_nj",
            "configured_idle_exit_seconds": 600,
            "exited_during_window": gw_exit_elapsed_s is not None,
            "exit_elapsed_seconds": gw_exit_elapsed_s,
            "exit_rc": gw_exit_rc,
            "gateway_state_post": {
                "state": gw_state_post.get("state"),
                "exit_reason": gw_state_post.get("exit_reason"),
            },
        },
        "idle_network_activity": {
            "inference_provider_calls": len([e for e in idle_mock_ev if e.get("method") == "POST"]),
            "catalog_fetches": len([e for e in idle_mock_ev if e.get("call_kind") == "catalog_fetch"]),
            "blocked_external_or_loopback_attempts": len(idle_sink_ev),
            "blocked_hosts": sorted({str(e.get("target_host") or e.get("path") or "") for e in idle_sink_ev}),
            "os_transport_keepalives_external": 0,
        },
        "telemetry": {
            "samples_collected": samples_collected,
            "samples_attempted": samples_attempted,
            "sample_coverage_pct": round(100.0 * samples_collected / samples_attempted, 2) if samples_attempted else 0.0,
            "sampler_overhead_cpu_ms": sampler_overhead_ms,
        },
    }


# ---------------------------------------------------------------------------
# Phase C: Separately labeled human-paced eligible warming positive control
# ---------------------------------------------------------------------------

WARMING_CONTROL_SCRIPT = r"""
import json, os, signal, sys, time
sys.path.insert(0, os.environ["HERMES_AGENT_ROOT"])
from run_agent import AIAgent
from agent.prompt_cache_lifecycle.warmer import get_prompt_cache_warmer
from agent.prompt_cache_lifecycle.edge import human_paced
from agent.prompt_cache_clock import cache_window

stop = False
def _sig(_s, _f):
    global stop
    stop = True
signal.signal(signal.SIGTERM, _sig)

agent = AIAgent(
    model=os.environ["WARM_MODEL"],
    provider=os.environ["WARM_PROVIDER"],
    base_url=os.environ["MOCK_BASE_URL"],
    api_key=os.environ["OPENAI_API_KEY"],
    api_mode="chat_completions",
    enabled_toolsets=[],
    platform="cli",
    skip_context_files=True,
    skip_memory=True,
    session_db=None,
    quiet_mode=True,
    max_iterations=1,
)
p1 = "Fixture S0-WARM: " + ("deterministic cacheable prefix context block " * 450)
r1 = agent.run_conversation(user_message=p1, conversation_history=[])
hist = r1.get("messages") or []
r2 = agent.run_conversation(user_message="Fixture S0-WARM: turn 2 eligible follow-up", conversation_history=hist)
t_after_turn2 = time.monotonic()

warmer = get_prompt_cache_warmer(agent)
st0 = warmer.status
win0 = cache_window(agent)
now0 = time.time()

def _ser_status(st, now):
    return {
        "state": st.get("state"),
        "reason": st.get("reason"),
        "warm_count": st.get("warm_count", 0),
        "next_warm_in_s": round(st["next_warm_at"] - now, 2) if st.get("next_warm_at") else None,
        "decision": str(st.get("decision")) if st.get("decision") is not None else None,
    }

before_snap = {
    "human_paced": human_paced(agent),
    "cache_disabled": getattr(agent, "_cache_disabled", None),
    "cache_window": None if win0 is None else {
        "tier": win0.tier,
        "confidence": win0.confidence,
        "reason": win0.reason,
        "guaranteed_in_s": round(win0.guaranteed_until - now0, 2) if win0.guaranteed_until else None,
    },
    "warmer_status": _ser_status(st0, now0),
}
print("BEFORE:" + json.dumps(before_snap), flush=True)

hold_s = float(os.environ["WARM_HOLD_S"])
deadline = t_after_turn2 + hold_s
while not stop and time.monotonic() < deadline:
    time.sleep(1.0)

now1 = time.time()
st1 = warmer.status
after_snap = {
    "held_seconds": round(time.monotonic() - t_after_turn2, 2),
    "warmer_status": _ser_status(st1, now1),
    "warmer_budget_used": getattr(getattr(warmer, "_budget", None), "used", 0),
}
warmer.cancel("control_finished")
print("AFTER:" + json.dumps(after_snap), flush=True)
"""


def run_warming_positive_control(
    *,
    hold_seconds: int,
    warm_cfg: dict[str, Any],
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
) -> dict[str, Any]:
    """Run all three warming control variants concurrently in isolated mock servers & sandboxes."""
    variants = [
        ("enabled_default", 'cache_ttl: "auto"\n  idle_warming: true'),
        ("idle_warming_false_stock_noop_test", 'cache_ttl: "auto"\n  idle_warming: false'),
        ("cache_ttl_off", 'cache_ttl: "off"\n  idle_warming: false'),
    ]
    started_utc = utc_now_iso()
    procs: list[dict[str, Any]] = []
    try:
        for vname, pc_yaml in variants:
            vdir = run_scratch / f"warm_{vname}"
            vlog = vdir / "logs"
            vready = vdir / "ready.json"
            srv, mp, sp = start_mock_server(
                vlog,
                vready,
                latency_ms=10.0,
                warm_cache_tokens=int(warm_cfg.get("min_cacheable_prefix_tokens", 4096)),
            )
            sc = vdir / "sb"
            hh = sc / "hh"
            hh.mkdir(parents=True, exist_ok=True)
            base_url = f"http://127.0.0.1:{mp}/v1"
            (hh / "config.yaml").write_text(
                f"_config_version: 60\n"
                f"model:\n"
                f"  default: \"{warm_cfg['model']}\"\n"
                f"  provider: \"{warm_cfg['provider']}\"\n"
                f"  base_url: \"{base_url}\"\n"
                f"  api_mode: \"{warm_cfg['api_mode']}\"\n"
                f"prompt_caching:\n"
                f"  {pc_yaml}\n"
                f"memory:\n"
                f"  memory_enabled: false\n"
                f"  user_profile_enabled: false\n"
                f"compression:\n"
                f"  enabled: false\n",
                encoding="utf-8",
            )
            env = build_scrubbed_env(
                scratch_root=sc,
                sink_port=sp,
                extra_env={
                    "HERMES_AGENT_ROOT": str(hermes_root),
                    "MOCK_BASE_URL": base_url,
                    "WARM_MODEL": warm_cfg["model"],
                    "WARM_PROVIDER": warm_cfg["provider"],
                    "WARM_HOLD_S": str(hold_seconds),
                    "OPENAI_API_KEY": FAKE_SENTINEL_API_KEY,
                    "HERMES_INSTALL_STATE_DIR": str(sc / "install_state"),
                    "HERMES_DISABLE_LAZY_INSTALLS": "1",
                },
            )
            p = subprocess.Popen(
                build_sandbox_cmd(
                    [str(hermes_py), "-c", WARMING_CONTROL_SCRIPT],
                    scratch_dir=sc,
                    mock_port=mp,
                    sink_port=sp,
                    sentinel_cred_dir=sentinel_cred_dir,
                    internal_port=0,
                ),
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            procs.append({"name": vname, "srv": srv, "proc": p, "log_dir": vlog})

        results: dict[str, Any] = {}
        for item in procs:
            out_txt, err_txt = item["proc"].communicate(timeout=hold_seconds + 120)
            before_obj = None
            after_obj = None
            for line in out_txt.splitlines():
                if line.startswith("BEFORE:"):
                    before_obj = json.loads(line[7:])
                elif line.startswith("AFTER:"):
                    after_obj = json.loads(line[6:])
            ml = item["log_dir"] / "mock_events.jsonl"
            mock_ev = [json.loads(ln) for ln in ml.read_text(encoding="utf-8").splitlines() if ln.strip()] if ml.exists() else []
            posts = [e for e in mock_ev if e.get("method") == "POST"]
            # First 2 POSTs are turns 1 & 2; any subsequent POST during idle hold is a keep-alive warm!
            post_hold_calls = posts[2:] if len(posts) > 2 else []
            t2_mono = posts[1]["mono_ns"] if len(posts) >= 2 else None
            warm_delays_s = [
                round((e["mono_ns"] - t2_mono) / 1e9, 2) for e in post_hold_calls if t2_mono is not None
            ]
            results[item["name"]] = {
                "exit_code": item["proc"].returncode,
                "stderr_tail": err_txt[-200:].strip() if item["proc"].returncode != 0 else "",
                "before_hold": before_obj,
                "after_hold": after_obj,
                "total_post_requests": len(posts),
                "post_turn_keepalive_requests": len(post_hold_calls),
                "keepalive_elapsed_seconds_after_turn2": warm_delays_s,
                "keepalive_max_tokens_seen": [e.get("max_tokens") for e in post_hold_calls],
            }
    finally:
        for item in procs:
            stop_process(item["proc"])
            stop_process(item["srv"])

    enabled_warms = results.get("enabled_default", {}).get("post_turn_keepalive_requests", 0)
    verdict = "warmed" if enabled_warms >= 1 else "inconclusive"
    return {
        "started_utc": started_utc,
        "ended_utc": utc_now_iso(),
        "ttl_tier": warm_cfg["ttl_tier"],
        "ttl_seconds": warm_cfg["ttl_seconds"],
        "expected_refresh_delay_seconds": warm_cfg["expected_refresh_delay_seconds"],
        "hold_seconds": hold_seconds,
        "verdict": verdict,
        "variants": results,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Stage S0 strictly offline benchmark runner")
    parser.add_argument("--output-dir", type=Path, required=True, help="Scratch directory for S0 artifacts")
    parser.add_argument("--hermes-root", type=Path, default=None, help="Read-only stock Hermes repo path")
    parser.add_argument("--idle-seconds", type=int, default=None, help="Override baseline idle hold (default from fixtures.json = 2100)")
    parser.add_argument("--warm-hold-seconds", type=int, default=None, help="Override warming positive control hold (default from fixtures.json = 1560)")
    parser.add_argument("--replicas", type=int, default=None, help="Override replica count (default from fixtures.json = 3)")
    parser.add_argument("--skip-idle", action="store_true", help="Skip Phase B idle window (smoke/dev only)")
    parser.add_argument("--skip-warming", action="store_true", help="Skip Phase C warming window (smoke/dev only)")
    args = parser.parse_args(argv)

    real_home = Path.home().resolve()
    hermes_root = (args.hermes_root or (real_home / ".hermes" / "hermes-agent")).resolve()
    hermes_py = (hermes_root / "venv" / "bin" / "python3").resolve()
    real_hermes_config = (real_home / ".hermes" / "config.yaml").resolve()

    out_dir = args.output_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    # Keep scratch dir short so Unix socket paths stay well below macOS 104-byte sun_path limit.
    run_scratch = (out_dir / "w").resolve()
    if run_scratch.exists():
        shutil.rmtree(run_scratch, ignore_errors=True)
    run_scratch.mkdir(parents=True, exist_ok=True)

    # Load frozen experimental contract
    contract = json.loads((HERE / "fixtures.json").read_text(encoding="utf-8"))
    fixtures = contract["fixtures"]
    replicas = args.replicas if args.replicas is not None else int(contract["replicas"])
    idle_seconds = args.idle_seconds if args.idle_seconds is not None else int(contract["baseline_idle_hold_seconds"])
    warm_hold_seconds = (
        args.warm_hold_seconds
        if args.warm_hold_seconds is not None
        else int(contract["warming_control"]["hold_seconds"])
    )

    started_utc = utc_now_iso()
    print(f"[S0] {started_utc} Starting Stage S0 benchmark...", flush=True)

    # 1. MANDATORY NEGATIVE CONTAINMENT PREFLIGHT (hard gate)
    preflight_path = out_dir / "s0_containment_preflight.json"
    preflight = test_s0_containment.run_preflight(report_path=preflight_path)
    if not preflight["passed"]:
        print(f"[S0] FATAL: Containment preflight FAILED: {preflight['failures']}", file=sys.stderr, flush=True)
        return 1
    print(f"[S0] Containment preflight PASSED (profile sha256={preflight['profile_sha256'][:16]}...)", flush=True)

    # 2. Verify stock Hermes pinned SHA & clean tree before run
    stock_before = check_stock_hermes_clean(hermes_root)
    if not (stock_before["matches_pinned_sha"] and stock_before["clean_tree"]):
        print(f"[S0] FATAL: Stock Hermes reference is not clean at pinned SHA: {stock_before}", file=sys.stderr, flush=True)
        return 1

    # Create synthetic sentinel credentials & protected target sentinel outside arm scratch dirs
    sentinel_cred_dir = run_scratch / "sentinel_creds"
    sentinel_cred_dir.mkdir(parents=True, exist_ok=True)
    (sentinel_cred_dir / "fake.key").write_text("FAKE_SENTINEL_CRED_S0\n", encoding="utf-8")

    protected_dir = run_scratch / "protected_target"
    protected_dir.mkdir(parents=True, exist_ok=True)
    (protected_dir / "sentinel.txt").write_text("PROTECTED_READ_ONLY_TARGET_S0\n", encoding="utf-8")
    (protected_dir / "nested").mkdir(exist_ok=True)
    (protected_dir / "nested" / "data.json").write_text('{"immutable":true}\n', encoding="utf-8")
    pt_run_before = snapshot_directory_tree(protected_dir)

    host_bg_before = capture_host_background_snapshot()

    # Stand up Stage S0 strictly offline mock + sink server
    log_dir = out_dir / "logs"
    ready_file = run_scratch / "mock_ready.json"
    mock_srv, mock_port, sink_port = start_mock_server(
        log_dir,
        ready_file,
        latency_ms=float(contract["mock_latency_ms"]),
        warm_cache_tokens=0,
    )

    arm_ids = ["CR-0", "H0-Py", "H0-CLI", "H-Stock", "H-Prod", "Ref-Pi", "Ref-Pi-Tools", "Ref-OC", "Ref-Codex"]
    rng = random.Random(int(contract["randomization_seed"]))
    rng.shuffle(arm_ids)
    print(f"[S0] Randomized arm order (seed={contract['randomization_seed']}): {arm_ids}", flush=True)

    arms_out: dict[str, Any] = {}
    try:
        # 3. Phase A: Timed runs across all arms
        for arm_id in arm_ids:
            print(f"[S0] Running arm {arm_id} ({len(fixtures)} fixtures x {replicas} replicas)...", flush=True)
            arms_out[arm_id] = run_arm_trials(
                arm_id,
                fixtures=fixtures,
                replicas=replicas,
                model=contract["pinned_model"],
                provider_only=contract["pinned_provider_only"],
                mock_port=mock_port,
                sink_port=sink_port,
                log_dir=log_dir,
                run_scratch=run_scratch,
                sentinel_cred_dir=sentinel_cred_dir,
                hermes_root=hermes_root,
                hermes_py=hermes_py,
                real_hermes_config=real_hermes_config,
                protected_dir=protected_dir,
            )
            c = arms_out[arm_id]["correctness"]
            m = arms_out[arm_id]["metrics_summary"]
            print(
                f"[S0]   {arm_id}: passed={c['passed']}/{c['attempted']}, "
                f"wall_med={m['5_latency_ms']['all_wall_ms_median']} ms, "
                f"rss_max={m['7_memory_rss_mib']['simultaneous_peak_rss_max_mib']} MiB, "
                f"wire_med={m['2_wire_bytes_median']['total']} B, "
                f"energy_tot={m['10_client_energy']['total_joules']} J",
                flush=True,
            )

        # 4. Hermes Zero edge cases
        print("[S0] Running Hermes Zero edge-case resolution suite...", flush=True)
        edge_cases = run_hermes_edge_cases(
            mock_port=mock_port,
            sink_port=sink_port,
            log_dir=log_dir,
            run_scratch=run_scratch,
            sentinel_cred_dir=sentinel_cred_dir,
            hermes_root=hermes_root,
            hermes_py=hermes_py,
            model=contract["pinned_model"],
        )

        # 5. Phase B: >=35-minute (2,100 s) baseline idle observation
        if args.skip_idle:
            baseline_idle: dict[str, Any] = {"skipped": True}
        else:
            print(f"[S0] Starting Phase B baseline idle observation ({idle_seconds} s)...", flush=True)
            baseline_idle = run_baseline_idle_observation(
                hold_seconds=idle_seconds,
                mock_port=mock_port,
                sink_port=sink_port,
                log_dir=log_dir,
                run_scratch=run_scratch,
                sentinel_cred_dir=sentinel_cred_dir,
                hermes_root=hermes_root,
                hermes_py=hermes_py,
                model=contract["pinned_model"],
            )
            print(f"[S0] Phase B baseline idle complete ({baseline_idle['actual_hold_seconds']} s)", flush=True)
    finally:
        stop_process(mock_srv)

    # 6. Phase C: Separately labeled human-paced eligible warming positive control
    if args.skip_warming:
        warming_control: dict[str, Any] = {"skipped": True}
    else:
        print(f"[S0] Starting Phase C human-paced warming positive control ({warm_hold_seconds} s)...", flush=True)
        warming_control = run_warming_positive_control(
            hold_seconds=warm_hold_seconds,
            warm_cfg=contract["warming_control"],
            run_scratch=run_scratch,
            sentinel_cred_dir=sentinel_cred_dir,
            hermes_root=hermes_root,
            hermes_py=hermes_py,
        )
        print(f"[S0] Phase C warming positive control complete: verdict={warming_control['verdict']}", flush=True)

    # 7. Paired bootstrap log-ratios against Hermes Zero (H0-Py and H0-CLI)
    paired_comparisons: dict[str, Any] = {}
    for ctrl_id in ("H0-Py", "H0-CLI"):
        ctrl_arm = arms_out.get(ctrl_id)
        if not ctrl_arm or not ctrl_arm["correctness"]["all_passed"]:
            paired_comparisons[f"vs_{ctrl_id}"] = {"status": "indeterminate", "reason": f"control_{ctrl_id}_not_all_passed"}
            continue
        comp_block: dict[str, Any] = {}
        for tid_arm, arm in arms_out.items():
            if tid_arm == ctrl_id:
                continue
            if not arm["correctness"]["all_passed"]:
                comp_block[tid_arm] = {"status": "disqualified_correctness_gate", "passed": arm["correctness"]["passed"], "attempted": arm["correctness"]["attempted"]}
                continue

            def _by_task(arm_obj: dict[str, Any], extractor: Any) -> dict[str, list[float]]:
                grouped: dict[str, list[float]] = {}
                for tr in arm_obj["trials"]:
                    v = extractor(tr)
                    if v is not None:
                        grouped.setdefault(tr["fixture_id"], []).append(float(v))
                return grouped

            comp_block[tid_arm] = {
                "wall_ms_ratio": paired_bootstrap_log_ratio(
                    _by_task(arm, lambda tr: tr["latency_ms"]["wall_ms"]),
                    _by_task(ctrl_arm, lambda tr: tr["latency_ms"]["wall_ms"]),
                ),
                "cpu_ms_ratio": paired_bootstrap_log_ratio(
                    _by_task(arm, lambda tr: tr["cpu_ms"]["total_ms"]),
                    _by_task(ctrl_arm, lambda tr: tr["cpu_ms"]["total_ms"]),
                ),
                "peak_rss_ratio": paired_bootstrap_log_ratio(
                    _by_task(arm, lambda tr: tr["memory_bytes"]["simultaneous_peak_rss"]),
                    _by_task(ctrl_arm, lambda tr: tr["memory_bytes"]["simultaneous_peak_rss"]),
                ),
                "client_energy_j_ratio": paired_bootstrap_log_ratio(
                    _by_task(arm, lambda tr: tr["energy"]["client_joules"]),
                    _by_task(ctrl_arm, lambda tr: tr["energy"]["client_joules"]),
                ),
                "wire_bytes_total_ratio": paired_bootstrap_log_ratio(
                    _by_task(arm, lambda tr: tr["wire_bytes"]["total"]),
                    _by_task(ctrl_arm, lambda tr: tr["wire_bytes"]["total"]),
                ),
            }
        paired_comparisons[f"vs_{ctrl_id}"] = comp_block

    pt_run_after = snapshot_directory_tree(protected_dir)
    pt_run_diff = diff_directory_snapshots(pt_run_before, pt_run_after)
    stock_after = check_stock_hermes_clean(hermes_root)
    host_bg_after = capture_host_background_snapshot()
    finished_utc = utc_now_iso()

    full_results = {
        "stage": "S0",
        "offline_spend_usd": 0.0,
        "real_billing_status": "N/A",
        "started_utc": started_utc,
        "finished_utc": finished_utc,
        "contract": contract,
        "randomized_arm_order": arm_ids,
        "containment_preflight": {
            "passed": preflight["passed"],
            "profile_sha256": preflight["profile_sha256"],
            "mock_server_offline_ast": preflight["mock_server_offline_ast"],
        },
        "stock_hermes_integrity": {
            "before": stock_before,
            "after": stock_after,
            "verified_untouched": (
                stock_before["matches_pinned_sha"]
                and stock_before["clean_tree"]
                and stock_after["matches_pinned_sha"]
                and stock_after["clean_tree"]
            ),
        },
        "protected_target_run_diff": pt_run_diff,
        "host_background_activity": {
            "before": host_bg_before,
            "after": host_bg_after,
        },
        "arms": arms_out,
        "paired_comparisons": paired_comparisons,
        "hermes_zero_edge_cases": edge_cases,
        "baseline_idle_observation": baseline_idle,
        "warming_positive_control": warming_control,
    }

    results_path = out_dir / "s0_results.json"
    results_path.write_text(json.dumps(full_results, indent=2) + "\n", encoding="utf-8")

    # Emit authenticated SHA-256 artifact manifest
    manifest_files = [
        HERE / "mock_server.py",
        HERE / "s0_containment.sb",
        HERE / "s0_sandbox.py",
        HERE / "test_s0_containment.py",
        HERE / "clean_room_t0.py",
        HERE / "hermes_zero_config.yaml",
        HERE / "fixtures.json",
        HERE / "run_s0.py",
        preflight_path,
        results_path,
    ]
    for lf in (log_dir / "mock_events.jsonl", log_dir / "sink_events.jsonl"):
        if lf.exists():
            manifest_files.append(lf)

    manifest = {
        "generated_utc": utc_now_iso(),
        "stage": "S0",
        "pinned_stock_hermes_sha": EXPECTED_STOCK_SHA,
        "artifacts": [
            {
                "name": f.name,
                "size_bytes": f.stat().st_size,
                "sha256": sha256_file(f),
            }
            for f in manifest_files
            if f.exists()
        ],
    }
    manifest_path = out_dir / "s0_manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    # Clean up ephemeral arm scratch subdirs (keep logs, results, preflight, manifest)
    shutil.rmtree(run_scratch, ignore_errors=True)

    print(f"[S0] {finished_utc} DONE. Results: {results_path}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
