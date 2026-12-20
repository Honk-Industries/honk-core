#!/usr/bin/env python3
"""Stage S1 live OpenRouter benchmark runner.

Executes Phase 0 / Stage S1 under HANDOFF.md & BENCHMARK.md:
1. Re-passes offline containment preflight (test_s0_containment) and offline
   spending circuit breaker suite (test_s1_breaker) BEFORE any live call.
2. Starts host-side s1_proxy.py ($1.50 durable atomic SQLite cap, strict
   https://openrouter.ai/api/v1 allowlist, pinned model & provider route).
3. Runs streaming vs non-streaming OpenRouter wire field audit (2 live CR-0 calls).
4. Runs 10 stateless deterministic tasks x 3 replicas across 8 arms
   (CR-0, H0-Py, H0-CLI, H-Stock, H-Prod, Ref-Pi, Ref-OC, Ref-Codex) in
   interleaved randomized arm order inside unchanged s0_containment.sb using
   native /usr/bin/time -p -o + controller time.monotonic_ns().
5. Enforces live abort gates:
   - Abort if any 2xx live call escapes pinned upstream provider (Fireworks).
   - Abort if cost_status == "unknown" exceeds 5% of live calls.
6. Writes results, summary, and SHA-256 manifest to output directory.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import random
import shutil
import signal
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
import s1_proxy
import test_s0_containment
import test_s1_breaker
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


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _extract_tokens(usage: dict[str, Any] | None) -> dict[str, int | None]:
    if not isinstance(usage, dict):
        return {
            "prompt_tokens": None,
            "cached_tokens": None,
            "completion_tokens": None,
            "reasoning_tokens": None,
        }
    pt = usage.get("prompt_tokens")
    if pt is None:
        pt = usage.get("input_tokens")
    ct = usage.get("completion_tokens")
    if ct is None:
        ct = usage.get("output_tokens")
    pt_det = usage.get("prompt_tokens_details") or usage.get("input_tokens_details")
    cached = pt_det.get("cached_tokens") if isinstance(pt_det, dict) else None
    ct_det = usage.get("completion_tokens_details") or usage.get("output_tokens_details")
    reasoning = ct_det.get("reasoning_tokens") if isinstance(ct_det, dict) else None
    return {
        "prompt_tokens": int(pt) if isinstance(pt, (int, float)) and not isinstance(pt, bool) else None,
        "cached_tokens": int(cached) if isinstance(cached, (int, float)) and not isinstance(cached, bool) else None,
        "completion_tokens": int(ct) if isinstance(ct, (int, float)) and not isinstance(ct, bool) else None,
        "reasoning_tokens": int(reasoning) if isinstance(reasoning, (int, float)) and not isinstance(reasoning, bool) else None,
    }


def _arm_slug(arm_id: str) -> str:
    return "".join(ch if (ch.isalnum() or ch in "._-") else "_" for ch in arm_id)


def validate_yaml_no_duplicate_keys(yaml_text: str, *, hermes_py: Path) -> dict[str, Any]:
    """Parse YAML using strict duplicate-key rejection (matching Hermes strict config loader)."""
    helper = r"""
import json, sys, yaml

class UniqueKeyLoader(yaml.SafeLoader):  # SafeLoader subclass: safe against arbitrary Python object tags
    pass

def _construct_mapping(loader, node, deep=False):
    mapping = {}
    for key_node, value_node in node.value:
        key = loader.construct_object(key_node, deep=deep)
        if key in mapping:
            raise ValueError(f"duplicate YAML key: {key!r}")
        mapping[key] = loader.construct_object(value_node, deep=deep)
    return mapping

UniqueKeyLoader.add_constructor(
    yaml.resolver.BaseResolver.DEFAULT_MAPPING_TAG,
    _construct_mapping,
)

raw = sys.stdin.read()
try:
    data = yaml.load(raw, Loader=UniqueKeyLoader)
except Exception as exc:
    sys.stderr.write(f"YAML_STRICT_ERROR: {exc}\n")
    sys.exit(2)
if not isinstance(data, dict):
    sys.stderr.write("YAML_STRICT_ERROR: top-level document must be a mapping\n")
    sys.exit(2)
print(json.dumps(data, default=str))
"""
    cp = subprocess.run(
        [str(hermes_py), "-c", helper],
        input=yaml_text,
        capture_output=True,
        text=True,
        timeout=15.0,
    )
    if cp.returncode != 0:
        raise ValueError(cp.stderr.strip() or f"strict YAML validation failed rc={cp.returncode}")
    return json.loads(cp.stdout)


def build_s1_hprod_config(
    *,
    real_hermes_config: Path,
    hermes_py: Path,
    base_url: str,
    model: str,
    provider_only: list[str],
    gw_port: int,
) -> str:
    """Build sanitized H-Prod YAML via structured dict mutation and strict duplicate-key validation."""
    base_yaml = run_s0.build_sanitized_hprod_config(
        real_hermes_config=real_hermes_config,
        hermes_py=hermes_py,
        base_url=base_url,
        model=model,
        gw_port=gw_port,
    )
    helper = r"""
import json, sys, yaml
model = sys.argv[1]
provider_only = json.loads(sys.argv[2])
cfg = yaml.safe_load(sys.stdin.read()) or {}
if not isinstance(cfg, dict):
    raise SystemExit("sanitized base config is not a mapping")
# Replace provider_routing structurally so no duplicate keys or stale per-model fallbacks survive.
cfg["provider_routing"] = {
    "only": list(provider_only),
    "allow_fallbacks": False,
    "data_collection": "deny",
}
print(yaml.safe_dump(cfg, sort_keys=False))
"""
    mutated = subprocess.check_output(
        [str(hermes_py), "-c", helper, model, json.dumps(list(provider_only))],
        input=base_yaml,
        text=True,
        timeout=15.0,
    )
    parsed = validate_yaml_no_duplicate_keys(mutated, hermes_py=hermes_py)
    if (parsed.get("gateway") or {}).get("api_port") != gw_port:
        raise ValueError(f"H-Prod config validation failed: expected gateway.api_port={gw_port}")
    if (parsed.get("provider_routing") or {}).get("only") != list(provider_only):
        raise ValueError(f"H-Prod config validation failed: provider_routing.only mismatch")
    return mutated


def _merge_interval_union_ms(intervals_ns: list[tuple[int, int]]) -> tuple[float | None, bool]:
    """Compute merged elapsed union duration (ms) and whether any intervals overlapped."""
    if not intervals_ns:
        return None, False
    ordered = sorted((min(a, b), max(a, b)) for a, b in intervals_ns)
    merged: list[list[int]] = [[ordered[0][0], ordered[0][1]]]
    overlap = False
    for start, end in ordered[1:]:
        if start < merged[-1][1]:
            overlap = True
            if end > merged[-1][1]:
                merged[-1][1] = end
        else:
            merged.append([start, end])
    union_ns = sum(e - s for s, e in merged)
    return round(union_ns / 1e6, 3), overlap


def aggregate_trial_proxy_events(proxy_ev: list[dict[str, Any]]) -> dict[str, Any]:
    """Aggregate EVERY attributable inference event (main, aux, retries, failures, missing usage)."""
    prompt_sum = 0
    cached_sum = 0
    comp_sum = 0
    reason_sum = 0
    any_prompt = False
    any_cached = False
    any_comp = False
    any_reason = False

    total_cost_usd = 0.0
    any_actual_cost = False
    total_upstream_cost_usd = 0.0
    any_upstream_cost = False

    wire_total = 0
    wire_system = 0
    wire_tools = 0
    wire_messages = 0

    upstream_rtt_sum = 0.0
    any_rtt = False
    upstream_intervals_ns: list[tuple[int, int]] = []
    first_ttft_ms: float | None = None

    settled_count = 0
    failed_or_rejected_count = 0
    missing_usage_count = 0
    unknown_cost_count = 0
    pin_injected_count = 0

    for ev in proxy_ev:
        wb = ev.get("wire_bytes") or {}
        wire_total += int(wb.get("total") or 0)
        wire_system += int(wb.get("system") or 0)
        wire_tools += int(wb.get("tools") or 0)
        wire_messages += int(wb.get("messages") or 0)

        rtt = ev.get("upstream_rtt_ms")
        if rtt is not None:
            upstream_rtt_sum += float(rtt)
            any_rtt = True
        s_ns = ev.get("upstream_start_mono_ns")
        e_ns = ev.get("upstream_end_mono_ns")
        if isinstance(s_ns, int) and isinstance(e_ns, int) and e_ns >= s_ns:
            upstream_intervals_ns.append((s_ns, e_ns))
        if first_ttft_ms is None and ev.get("ttft_ms") is not None:
            first_ttft_ms = float(ev["ttft_ms"])

        usage = ev.get("usage")
        if isinstance(usage, dict):
            tok = _extract_tokens(usage)
            if tok["prompt_tokens"] is not None:
                prompt_sum += tok["prompt_tokens"]
                any_prompt = True
            if tok["cached_tokens"] is not None:
                cached_sum += tok["cached_tokens"]
                any_cached = True
            if tok["completion_tokens"] is not None:
                comp_sum += tok["completion_tokens"]
                any_comp = True
            if tok["reasoning_tokens"] is not None:
                reason_sum += tok["reasoning_tokens"]
                any_reason = True
        else:
            missing_usage_count += 1

        if ev.get("actual_cost_usd") is not None:
            total_cost_usd += float(ev["actual_cost_usd"])
            any_actual_cost = True
        if ev.get("upstream_inference_cost_usd") is not None:
            total_upstream_cost_usd += float(ev["upstream_inference_cost_usd"])
            any_upstream_cost = True

        lstate = str(ev.get("ledger_state") or "")
        cstat = str(ev.get("cost_status") or "")
        if lstate == "settled":
            settled_count += 1
        else:
            failed_or_rejected_count += 1
        if cstat == "unknown":
            unknown_cost_count += 1
        if ev.get("proxy_injected_route_pin"):
            pin_injected_count += 1

    cumulative_rtt_ms = round(upstream_rtt_sum, 3) if any_rtt else None
    union_wall_ms, overlap_detected = _merge_interval_union_ms(upstream_intervals_ns)
    # If monotonic intervals were not supplied (e.g., synthetic single-request events), only fall back
    # to cumulative duration when there is at most one timed request (guaranteeing zero overlap).
    rtt_event_count = sum(1 for ev in proxy_ev if ev.get("upstream_rtt_ms") is not None)
    if union_wall_ms is None and rtt_event_count == 1:
        union_wall_ms = cumulative_rtt_ms

    return {
        "tokens": {
            "prompt_tokens": prompt_sum if any_prompt else None,
            "cached_tokens": cached_sum if any_cached else None,
            "completion_tokens": comp_sum if any_comp else None,
            "reasoning_tokens": reason_sum if any_reason else None,
        },
        "wire_bytes": {
            "total": wire_total,
            "system": wire_system,
            "tools": wire_tools,
            "messages": wire_messages,
        },
        "actual_cost_usd": round(total_cost_usd, 8) if any_actual_cost else None,
        "upstream_inference_cost_usd": round(total_upstream_cost_usd, 8) if any_upstream_cost else None,
        "upstream_rtt_ms": cumulative_rtt_ms,
        "upstream_cumulative_rtt_ms": cumulative_rtt_ms,
        "upstream_union_wall_ms": union_wall_ms,
        "upstream_overlap_detected": overlap_detected,
        "ttft_ms": first_ttft_ms,
        "event_counts": {
            "total": len(proxy_ev),
            "settled": settled_count,
            "failed_or_rejected": failed_or_rejected_count,
            "missing_usage": missing_usage_count,
            "unknown_cost": unknown_cost_count,
            "proxy_injected_pin": pin_injected_count,
        },
        "cost_statuses": [e.get("cost_status") for e in proxy_ev],
        "response_providers": [e.get("response_provider") for e in proxy_ev],
        "cache_statuses": [e.get("cache_status") for e in proxy_ev],
        "http_statuses": [e.get("http_status") for e in proxy_ev],
        "proxy_injected_route_pin": pin_injected_count > 0,
        "client_route_discrepancies": [
            e.get("client_route_discrepancy") for e in proxy_ev if e.get("client_route_discrepancy")
        ],
    }


def _setup_arm_context(
    arm_id: str,
    *,
    model: str,
    provider_only: list[str],
    base_url: str,
    proxy_port: int,
    sink_port: int,
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    real_hermes_config: Path,
) -> dict[str, Any]:
    short_tag = hashlib.sha256(arm_id.encode("utf-8")).hexdigest()[:4]
    arm_slug = _arm_slug(arm_id)
    arm_scratch = run_scratch / short_tag
    arm_scratch.mkdir(parents=True, exist_ok=True)
    is_daemon = arm_id in DAEMON_BACKED_ARMS
    cpu_scope = "cli_client_only_excludes_daemon" if is_daemon else "client_reaped_descendants"
    arm_base_url = f"http://127.0.0.1:{proxy_port}/a/{arm_slug}/v1" if is_daemon else base_url

    ctx: dict[str, Any] = {
        "arm_id": arm_id,
        "arm_slug": arm_slug,
        "arm_scratch": arm_scratch,
        "is_daemon": is_daemon,
        "cpu_scope": cpu_scope,
        "gw_proc": None,
        "gw_port": 0,
        "gw_startup_ms": None,
        "gw_match_substr": None,
        "status": "ready",
        "notes": [],
    }

    if is_daemon:
        gw_port = allocate_unbound_loopback_port()
        hh = arm_scratch / "hh"
        hh.mkdir(parents=True, exist_ok=True)
        if arm_id == "H0-CLI":
            cfg_text = (
                (HERE / "hermes_zero_config.yaml")
                .read_text(encoding="utf-8")
                .replace("__MOCK_BASE_URL__", arm_base_url)
                .replace("__GATEWAY_API_PORT__", str(gw_port))
            )
            validate_yaml_no_duplicate_keys(cfg_text, hermes_py=hermes_py)
        elif arm_id == "H-Stock":
            cfg_text = (
                f"_config_version: 60\n"
                f"model:\n"
                f"  default: \"{model}\"\n"
                f"  provider: \"openrouter\"\n"
                f"  base_url: \"{arm_base_url}\"\n"
                f"  api_mode: \"chat_completions\"\n"
                f"webapp:\n"
                f"  enabled: false\n"
                f"gateway:\n"
                f"  api_port: {gw_port}\n"
                f"  unmanaged_idle_exit_seconds: 600\n"
                f"  multiplex_profiles: false\n"
            )
            validate_yaml_no_duplicate_keys(cfg_text, hermes_py=hermes_py)
        else:
            cfg_text = build_s1_hprod_config(
                real_hermes_config=real_hermes_config,
                hermes_py=hermes_py,
                base_url=arm_base_url,
                model=model,
                provider_only=provider_only,
                gw_port=gw_port,
            )
        (hh / "config.yaml").write_text(cfg_text, encoding="utf-8")
        (hh / ".env").write_text(f"OPENROUTER_API_KEY={FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")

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
                str(hermes_py), "-m", "hermes_cli.main", "--profile", "default",
                "gateway", "run", "--quiet", "--idle-exit", "--sessions-only",
            ],
            scratch_dir=arm_scratch,
            mock_port=proxy_port,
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
            start_new_session=True,
        )
        ok_gw, gw_startup_ms, gw_detail = run_s0.wait_for_hermes_gateway(
            hh / "gateway_state.json", gw_proc, gw_port, timeout_s=30.0
        )
        ctx["gw_proc"] = gw_proc
        ctx["gw_port"] = gw_port
        ctx["gw_startup_ms"] = round(gw_startup_ms, 3) if gw_startup_ms is not None else None
        ctx["gw_match_substr"] = str(hh)
        if not ok_gw:
            ctx["status"] = "failed_gateway_start"
            ctx["notes"].append(f"in-sandbox gateway failed to start: {gw_detail}")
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
    elif arm_id == "Ref-Pi":
        pi_bin = shutil.which("pi")
        if not pi_bin:
            ctx["status"] = "unavailable_binary"
        else:
            ctx["bin"] = pi_bin
            pi_dir = arm_scratch / "pi_agent"
            pi_dir.mkdir(parents=True, exist_ok=True)
            (pi_dir / "models.json").write_text(
                json.dumps({
                    "providers": {
                        "s1proxy": {
                            "baseUrl": base_url,
                            "api": "openai-completions",
                            "apiKey": FAKE_SENTINEL_API_KEY,
                            "models": [{"id": model, "name": "s1-pinned"}],
                        }
                    }
                }),
                encoding="utf-8",
            )
    elif arm_id == "Ref-OC":
        oc_bin = shutil.which("opencode") or str(Path.home() / ".opencode" / "bin" / "opencode")
        if not Path(oc_bin).exists():
            ctx["status"] = "unavailable_binary"
        else:
            ctx["bin"] = oc_bin
            oc_cfg_dir = arm_scratch / "xdg_config" / "opencode"
            oc_cfg_dir.mkdir(parents=True, exist_ok=True)
            (oc_cfg_dir / "opencode.json").write_text(
                json.dumps({
                    "$schema": "https://opencode.ai/config.json",
                    "provider": {
                        "s1proxy": {
                            "npm": "@ai-sdk/openai-compatible",
                            "name": "s1proxy",
                            "options": {"baseURL": base_url, "apiKey": FAKE_SENTINEL_API_KEY},
                            "models": {model: {"name": "s1-pinned"}},
                        }
                    },
                }),
                encoding="utf-8",
            )
    elif arm_id == "Ref-Codex":
        cx_bin = shutil.which("codex")
        if not cx_bin:
            ctx["status"] = "unavailable_binary"
        else:
            ctx["bin"] = cx_bin
            cx_home = arm_scratch / "codex_home"
            cx_home.mkdir(parents=True, exist_ok=True)
            (cx_home / "config.toml").write_text(
                f'model = "{model}"\nmodel_provider = "s1proxy"\n\n'
                f'[model_providers.s1proxy]\nname = "s1proxy"\nbase_url = "{base_url}"\n'
                f'env_key = "S1_CODEX_API_KEY"\nwire_api = "responses"\n',
                encoding="utf-8",
            )
    return ctx


def _run_single_trial(
    ctx: dict[str, Any],
    *,
    fx: dict[str, Any],
    rep: int,
    model: str,
    provider_only: list[str],
    base_url: str,
    proxy_port: int,
    sink_port: int,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
    proxy_log_path: Path,
    sink_log_path: Path,
    proxy_srv: s1_proxy.S1ProxyServer | None = None,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    arm_id = ctx["arm_id"]
    arm_slug = ctx.get("arm_slug") or _arm_slug(arm_id)
    arm_scratch: Path = ctx["arm_scratch"]
    fid = fx["id"]
    prompt = fx["prompt"]
    phase_label = "cold" if rep == 1 else "warm"
    trial_id = f"r{rep}_{fid}_{arm_slug}"
    trial_base_url = f"http://127.0.0.1:{proxy_port}/t/{trial_id}/v1"

    p_off = proxy_log_path.stat().st_size if proxy_log_path.exists() else 0
    s_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    trial_internal_port = int(ctx["gw_port"])
    extra_env: dict[str, str] = {}
    cmd: list[str] = []

    if arm_id == "CR-0":
        extra_env = {"OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY}
        cmd = [
            sys.executable, str(HERE / "clean_room_t0.py"),
            "--base-url", trial_base_url, "--model", model,
            "--provider-only", ",".join(provider_only),
            "--prompt", prompt, "--json-out",
        ]
    elif arm_id == "H0-Py":
        extra_env = {
            "OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY,
            "HERMES_AGENT_ROOT": str(hermes_root),
            "MOCK_BASE_URL": trial_base_url,
            "S0_MODEL": model,
            "S0_PROMPTS_JSON": json.dumps([{"id": fid, "prompt": prompt}]),
            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
            "HERMES_DISABLE_LAZY_INSTALLS": "1",
        }
        cmd = [str(hermes_py), "-c", run_s0.H0_PY_SINGLE_SCRIPT]
    elif ctx["is_daemon"]:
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
        pi_dir = arm_scratch / "pi_agent"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "models.json").write_text(
            json.dumps({
                "providers": {
                    "s1proxy": {
                        "baseUrl": trial_base_url,
                        "api": "openai-completions",
                        "apiKey": FAKE_SENTINEL_API_KEY,
                        "models": [{"id": model, "name": "s1-pinned"}],
                    }
                }
            }),
            encoding="utf-8",
        )
        extra_env = {"PI_CODING_AGENT_DIR": str(pi_dir), "PI_OFFLINE": "1"}
        cmd = [
            ctx["bin"], "-p", "--no-session", "--no-tools",
            "--no-extensions", "--no-skills", "--no-prompt-templates",
            "--no-themes", "--no-context-files", "--offline",
            "--provider", "s1proxy", "--model", model, prompt,
        ]
    elif arm_id == "Ref-OC":
        trial_internal_port = allocate_unbound_loopback_port()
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
                        "models": {model: {"name": "s1-pinned"}},
                    }
                },
            }),
            encoding="utf-8",
        )
        extra_env = {
            "OPENCODE_DISABLE_AUTOCOMPACT": "1",
            "OPENCODE_DISABLE_MODELS_FETCH": "1",
        }
        cmd = [
            ctx["bin"], "run", "--pure", "--port", str(trial_internal_port),
            "-m", f"s1proxy/{model}", prompt,
        ]
    elif arm_id == "Ref-Codex":
        cx_home = arm_scratch / "codex_home"
        cx_home.mkdir(parents=True, exist_ok=True)
        (cx_home / "config.toml").write_text(
            f'model = "{model}"\nmodel_provider = "s1proxy"\n\n'
            f'[model_providers.s1proxy]\nname = "s1proxy"\nbase_url = "{trial_base_url}"\n'
            f'env_key = "S1_CODEX_API_KEY"\nwire_api = "responses"\n',
            encoding="utf-8",
        )
        extra_env = {
            "CODEX_HOME": str(cx_home),
            "S1_CODEX_API_KEY": FAKE_SENTINEL_API_KEY,
        }
        cmd = [
            ctx["bin"], "exec", "--skip-git-repo-check",
            "-c", 'sandbox_mode="read-only"', prompt,
        ]
    else:
        raise ValueError(f"Unknown arm_id: {arm_id}")

    env = build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
    if proxy_srv is not None:
        proxy_srv.register_trial(trial_id, arm_slug)
        if ctx["is_daemon"]:
            proxy_srv.register_daemon_arm(arm_slug)
            if not proxy_srv.wait_for_arm_quiescence(arm_slug, timeout_s=5.0):
                raise RuntimeError(f"Daemon arm {arm_slug!r} failed quiescence before binding {trial_id!r}")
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
        if ctx["is_daemon"] and proxy_srv is not None:
            proxy_srv.set_active_arm_trial(arm_slug, None)

    raw_window_ev, _ = run_s0.read_jsonl_since(proxy_log_path, p_off)
    # Filter strictly by explicit trial_id so delayed async calls from prior trials never bleed in.
    proxy_ev = [e for e in raw_window_ev if e.get("trial_id") == trial_id]
    sink_ev, _ = run_s0.read_jsonl_since(sink_log_path, s_off)

    answer_text = res["stdout"]
    harness_reported_cost: float | None = None
    if arm_id == "CR-0":
        try:
            j = json.loads(res["stdout"])
            answer_text = j.get("text", res["stdout"])
            harness_reported_cost = j.get("captured_cost_usd")
        except Exception:
            pass
    elif arm_id == "H0-Py":
        try:
            j = json.loads(res["stdout"].strip())
            rlist = j.get("results") or []
            if rlist:
                answer_text = str(rlist[0].get("final_response") or "")
        except Exception:
            pass

    ok_assert, assert_detail = run_s0.verify_assertion(answer_text, fx["assertion"])
    passed = (res["returncode"] == 0) and ok_assert

    agg = aggregate_trial_proxy_events(proxy_ev)
    wall_residual = (
        round(res["wall_ms"] - agg["upstream_union_wall_ms"], 3)
        if agg["upstream_union_wall_ms"] is not None
        else None
    )

    trial = {
        "trial_id": trial_id,
        "arm_id": arm_id,
        "fixture_id": fid,
        "replica": rep,
        "phase": phase_label,
        "returncode": res["returncode"],
        "timed_out": res["timed_out"],
        "passed": passed,
        "assertion_detail": assert_detail,
        "wall_ms": res["wall_ms"],
        "upstream_rtt_ms": agg["upstream_cumulative_rtt_ms"],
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


def run_s1(out_dir: Path, *, cap_usd: float | None = None, max_replicas: int | None = None) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)

    # 1. Offline preflight gates (MUST pass before live proxy starts)
    containment = test_s0_containment.run_preflight()
    (out_dir / "s1_containment_preflight.json").write_text(json.dumps(containment, indent=2), encoding="utf-8")
    if not containment.get("passed"):
        raise RuntimeError(f"Containment preflight FAILED: {containment.get('failures')}")

    breaker_check = test_s1_breaker.run_all_tests()
    (out_dir / "s1_breaker_preflight.json").write_text(json.dumps(breaker_check, indent=2), encoding="utf-8")
    if not breaker_check.get("all_passed"):
        raise RuntimeError(f"Offline breaker suite FAILED: {breaker_check}")

    # 2. Load S1 fixtures & host OpenRouter API key
    contract = json.loads((HERE / "s1_fixtures.json").read_text(encoding="utf-8"))
    effective_cap_usd = float(cap_usd if cap_usd is not None else contract["hard_cap_usd"])
    model = contract["pinned_model"]
    provider_only = list(contract["pinned_provider_only"])
    pinned_provider_tag = provider_only[0]
    expected_provider = contract["expected_response_provider"]
    replicas = int(max_replicas or contract["replicas"])
    arms = list(contract["arms"])
    fixtures = list(contract["fixtures"])
    rng = random.Random(int(contract["randomization_seed"]))

    api_key = s1_proxy.load_host_openrouter_api_key()
    hermes_root = Path.home() / ".hermes" / "hermes-agent"
    hermes_py = hermes_root / "venv" / "bin" / "python"
    real_hermes_config = Path.home() / ".hermes" / "config.yaml"

    # 3. Start S1 live proxy + sink server
    ledger_db = out_dir / "s1_budget_ledger.sqlite"
    proxy_log = out_dir / "s1_proxy_events.jsonl"
    sink_log = out_dir / "s1_sink_events.jsonl"

    ledger = s1_proxy.DurableBudgetLedger(ledger_db, cap_usd=effective_cap_usd)
    proxy_srv = s1_proxy.S1ProxyServer(
        ("127.0.0.1", 0),
        ledger=ledger,
        event_log_path=proxy_log,
        api_key=api_key,
        pinned_model=model,
        pinned_provider_tag=pinned_provider_tag,
        enforce_pinned_route=True,
        require_registered_attribution=True,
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

    run_scratch = Path(tempfile.mkdtemp(prefix="s1n_"))
    sentinel_cred_dir = Path(tempfile.mkdtemp(prefix="s1c_"))
    (sentinel_cred_dir / "secret.txt").write_text("SENTINEL_CRED_DO_NOT_READ\n", encoding="utf-8")
    protected_dir = Path(tempfile.mkdtemp(prefix="s1p_"))
    (protected_dir / "protected.txt").write_text("PROTECTED_TARGET_IMMUTABLE\n", encoding="utf-8")
    pt_before = snapshot_directory_tree(protected_dir)

    arm_ctxs: dict[str, dict[str, Any]] = {}
    all_trials: list[dict[str, Any]] = []
    wire_audit: dict[str, Any] = {}
    abort_reason: str | None = None
    total_live_calls = 0
    unknown_cost_calls = 0

    try:
        # 4. Streaming vs Non-Streaming OpenRouter Wire Field Audit (2 live CR-0 calls)
        audit_scratch = run_scratch / "audit"
        audit_scratch.mkdir(parents=True, exist_ok=True)
        for mode_name, stream_flag in (("non_streaming", False), ("streaming", True)):
            audit_tid = f"wire_audit_{mode_name}"
            proxy_srv.register_trial(audit_tid, "WireAudit_CR-0")
            audit_base_url = f"http://127.0.0.1:{proxy_port}/t/{audit_tid}/v1"
            p_off = proxy_log.stat().st_size if proxy_log.exists() else 0
            cmd = [
                sys.executable, str(HERE / "clean_room_t0.py"),
                "--base-url", audit_base_url, "--model", model,
                "--provider-only", pinned_provider_tag,
                "--prompt", f"Reply with exact token AUDIT_{mode_name.upper()}_OK and nothing else.",
                "--max-tokens", "64", "--json-out",
            ]
            if stream_flag:
                cmd.append("--stream")
            env = build_scrubbed_env(
                scratch_root=audit_scratch,
                sink_port=sink_port,
                extra_env={"OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY},
            )
            res = native_time_runner.run_timed_sandboxed(
                cmd,
                scratch_dir=audit_scratch,
                mock_port=proxy_port,
                sink_port=sink_port,
                sentinel_cred_dir=sentinel_cred_dir,
                env=env,
                cwd=audit_scratch / "home",
                internal_port=0,
                timeout_s=60.0,
            )
            evs, _ = run_s0.read_jsonl_since(proxy_log, p_off)
            ev = evs[0] if evs else {}
            wire_audit[mode_name] = {
                "returncode": res["returncode"],
                "http_status": ev.get("http_status"),
                "response_provider": ev.get("response_provider"),
                "cache_status": ev.get("cache_status"),
                "actual_cost_usd": ev.get("actual_cost_usd"),
                "upstream_inference_cost_usd": ev.get("upstream_inference_cost_usd"),
                "cost_status": ev.get("cost_status"),
                "usage": ev.get("usage"),
                "upstream_rtt_ms": ev.get("upstream_rtt_ms"),
                "ttft_ms": ev.get("ttft_ms"),
            }
            st_audit = ev.get("http_status")
            if isinstance(st_audit, int) and 200 <= st_audit < 300:
                total_live_calls += 1
                if ev.get("cost_status") != "captured":
                    unknown_cost_calls += 1
                rp = ev.get("response_provider")
                if not rp or rp.lower() != expected_provider.lower():
                    abort_reason = f"provider_escape_in_wire_audit:{rp!r} != {expected_provider!r}"
                    break

        # 5. Setup all 8 arms
        if abort_reason is None:
            for arm_id in arms:
                arm_ctxs[arm_id] = _setup_arm_context(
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

            # 6. Interleaved randomized arm order across replicas x fixtures
            for rep in range(1, replicas + 1):
                if abort_reason:
                    break
                rep_fixtures = list(fixtures)
                rng.shuffle(rep_fixtures)
                for fx in rep_fixtures:
                    if abort_reason:
                        break
                    arm_order = list(arms)
                    rng.shuffle(arm_order)
                    for arm_id in arm_order:
                        ctx = arm_ctxs[arm_id]
                        if ctx["status"] != "ready":
                            continue
                        trial, evs = _run_single_trial(
                            ctx,
                            fx=fx,
                            rep=rep,
                            model=model,
                            provider_only=provider_only,
                            base_url=base_url,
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
                                    abort_reason = f"provider_escape:{arm_id}:{fx['id']}:{rp!r}"
                                    break
                        if abort_reason:
                            break
                        if total_live_calls >= 5 and (unknown_cost_calls / total_live_calls) > 0.05:
                            abort_reason = f"unknown_cost_rate_exceeded:{unknown_cost_calls}/{total_live_calls}"
                            break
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

    pt_after = snapshot_directory_tree(protected_dir)
    pt_diff = diff_directory_snapshots(pt_before, pt_after)

    # Reconcile ALL logged proxy events post-shutdown strictly by explicit trial_id so
    # delayed post-exit async calls (e.g. Ref-OC title-gen) are attributed to their owning trial
    # AND checked by the final provider-escape and unknown-cost gates.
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
            tid = trial.get("trial_id")
            if not tid:
                continue
            full_evs = ev_by_trial.get(tid, [])
            agg = aggregate_trial_proxy_events(full_evs)
            trial["proxy_request_count"] = agg["event_counts"]["total"]
            trial["event_counts"] = agg["event_counts"]
            trial["wire_bytes"] = agg["wire_bytes"]
            trial["tokens"] = agg["tokens"]
            trial["actual_cost_usd"] = agg["actual_cost_usd"]
            trial["upstream_inference_cost_usd"] = agg["upstream_inference_cost_usd"]
            trial["upstream_rtt_ms"] = agg["upstream_cumulative_rtt_ms"]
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

    # Final unknown cost gate check
    unknown_rate = (unknown_cost_calls / total_live_calls) if total_live_calls > 0 else 0.0
    if abort_reason is None and total_live_calls > 0 and unknown_rate > 0.05:
        abort_reason = f"final_unknown_cost_rate_exceeded:{unknown_cost_calls}/{total_live_calls}"

    # Aggregate per arm
    arm_summaries: dict[str, Any] = {}
    for arm_id in arms:
        ts = [t for t in all_trials if t["arm_id"] == arm_id]
        passed_ts = [t for t in ts if t["passed"]]
        walls = [t["wall_ms"] for t in passed_ts if t["wall_ms"] is not None]
        rtts = [t["upstream_rtt_ms"] for t in passed_ts if t["upstream_rtt_ms"] is not None]
        resids = [t["wall_residual_ms"] for t in passed_ts if t["wall_residual_ms"] is not None]
        cpus = [t["cpu_total_ms"] for t in passed_ts if t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
        costs = [t["actual_cost_usd"] for t in ts if t["actual_cost_usd"] is not None]
        wire_totals = [t["wire_bytes"]["total"] for t in ts if t["proxy_request_count"] > 0]
        wire_sys = [t["wire_bytes"]["system"] for t in ts if t["proxy_request_count"] > 0]
        prompt_toks = [t["tokens"]["prompt_tokens"] for t in ts if t["tokens"]["prompt_tokens"] is not None]
        comp_toks = [t["tokens"]["completion_tokens"] for t in ts if t["tokens"]["completion_tokens"] is not None]
        cached_toks = [t["tokens"]["cached_tokens"] for t in ts if t["tokens"]["cached_tokens"] is not None]
        reason_toks = [t["tokens"]["reasoning_tokens"] for t in ts if t["tokens"]["reasoning_tokens"] is not None]

        arm_summaries[arm_id] = {
            "status": arm_ctxs.get(arm_id, {}).get("status", "not_run"),
            "is_daemon_backed": arm_id in DAEMON_BACKED_ARMS,
            "cpu_scope": arm_ctxs.get(arm_id, {}).get("cpu_scope"),
            "gateway_startup_ms": arm_ctxs.get(arm_id, {}).get("gw_startup_ms"),
            "passed": len(passed_ts),
            "attempted": len(ts),
            "total_actual_cost_usd": round(sum(costs), 8),
            "proxy_requests": sum(t["proxy_request_count"] for t in ts),
            "sink_blocked": sum(t["sink_blocked_count"] for t in ts),
            "proxy_injected_pin_count": sum(1 for t in ts if t["proxy_injected_route_pin"]),
            "wire_total_median": round(statistics.median(wire_totals), 1) if wire_totals else None,
            "wire_system_median": round(statistics.median(wire_sys), 1) if wire_sys else None,
            "prompt_tokens_sum": sum(prompt_toks),
            "completion_tokens_sum": sum(comp_toks),
            "cached_tokens_sum": sum(cached_toks),
            "reasoning_tokens_sum": sum(reason_toks),
            "wall_ms_median": round(statistics.median(walls), 3) if walls else None,
            "upstream_rtt_ms_median": round(statistics.median(rtts), 3) if rtts else None,
            "wall_residual_ms_median": round(statistics.median(resids), 3) if resids else None,
            "cpu_ms_median": round(statistics.median(cpus), 3) if cpus else None,
        }

    ledger_summary = ledger.summary()
    any_arm_executed = any(s["attempted"] > 0 for s in arm_summaries.values())
    report = {
        "contract_version": contract["contract_version"],
        "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "pinned_model": model,
        "pinned_provider_only": provider_only,
        "expected_response_provider": expected_provider,
        "stage_passed": (abort_reason is None) and pt_diff["unchanged"] and any_arm_executed,
        "abort_reason": abort_reason,
        "protected_target_unchanged": pt_diff["unchanged"],
        "total_live_2xx_calls": total_live_calls,
        "unknown_cost_calls": unknown_cost_calls,
        "unknown_cost_rate": round(unknown_rate, 6),
        "unattributed_event_count": len(unattributed_events),
        "ledger_summary": ledger_summary,
        "hostname_cache_caveat": (
            "All arms targeted loopback 127.0.0.1 proxy rather than native openrouter.ai; "
            "pinned Hermes hostname-dependent cache logic (agent_runtime_helpers.py:1328-1378) "
            "may differ on native endpoints."
        ),
        "wire_field_audit": wire_audit,
        "arm_summaries": arm_summaries,
        "trials": all_trials,
    }

    results_path = out_dir / "s1_results.json"
    results_path.write_text(json.dumps(report, indent=2), encoding="utf-8")

    # Portable manifest: separate git-tracked artifacts from local gitignored raw logs (*.jsonl)
    tracked_files: dict[str, Any] = {}
    local_external_files: dict[str, Any] = {}
    for p in sorted(out_dir.iterdir()):
        if p.is_file() and p.name != "s1_manifest.json":
            entry = {"sha256": _sha256_file(p), "bytes": p.stat().st_size}
            if p.suffix == ".jsonl" or p.name.endswith(("-wal", "-shm")):
                local_external_files[p.name] = entry
            else:
                tracked_files[p.name] = entry
    manifest = {
        "contract_version": contract["contract_version"],
        "timestamp_utc": report["timestamp_utc"],
        "profile_sha256": _sha256_file(PROFILE_PATH),
        "s1_proxy_sha256": _sha256_file(HERE / "s1_proxy.py"),
        "run_s1_sha256": _sha256_file(HERE / "run_s1.py"),
        "files": tracked_files,
        "local_external_files": local_external_files,
    }
    (out_dir / "s1_manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")

    # Clean up scratch dirs
    for d in (run_scratch, sentinel_cred_dir, protected_dir):
        shutil.rmtree(d, ignore_errors=True)

    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Stage S1 live OpenRouter benchmark runner")
    parser.add_argument(
        "--out-dir",
        default=str(HERE / "results" / "2026-12-20-s1"),
        help="Output directory for S1 artifacts",
    )
    parser.add_argument("--cap-usd", type=float, default=1.50, help="Hard Stage S1 USD cap")
    parser.add_argument("--replicas", type=int, default=None, help="Override replica count")
    args = parser.parse_args(argv)

    report = run_s1(Path(args.out_dir), cap_usd=args.cap_usd, max_replicas=args.replicas)
    print(json.dumps({
        "stage_passed": report["stage_passed"],
        "abort_reason": report["abort_reason"],
        "total_live_2xx_calls": report["total_live_2xx_calls"],
        "unknown_cost_calls": report["unknown_cost_calls"],
        "ledger_summary": report["ledger_summary"],
        "wire_field_audit": report["wire_field_audit"],
        "arm_summaries": report["arm_summaries"],
    }, indent=2))
    return 0 if report["stage_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
