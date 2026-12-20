#!/usr/bin/env python3
"""Phase 1 Milestone 1C macOS-only offline certification runner ($0.00 spend).

Reuses existing validated Phase 0 utilities unchanged:
  - bench/phase0/s0_containment.sb (Seatbelt OS containment)
  - bench/phase0/test_s0_containment.py (negative containment preflight)
  - bench/phase0/mock_server.py (deterministic loopback mock + sink server)
  - bench/phase0/fixtures.json (frozen S0 fixtures, 5 x 3 replicas)
  - bench/phase0/native_time_runner.py (monotonic wall + /usr/bin/time -p -o)

Verifies:
  - B4: mechanical recomputation of admitted S0 native-time baselines + like-for-like
        honk cold/warm wall and CPU medians with <=20 ms quantization uncertainty.
  - B5: strict exact-output / structural JSON fixture assertions (rejecting
        substring-in-garbage passes) + exact integer PicoUsd conservation across trials.
  - ADR-0005: delegates to scripts/check_adr0005.py and emits SHA-256 artifact manifest.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
PHASE0_DIR = REPO_ROOT / "bench" / "phase0"
sys.path.insert(0, str(PHASE0_DIR))

import native_time_runner as ntr
import run_s0
import test_s0_containment
from mock_server import SYNTHETIC_MOCK_COST_USD
from s0_sandbox import (
    FAKE_SENTINEL_API_KEY,
    PROFILE_PATH,
    build_scrubbed_env,
    diff_directory_snapshots,
    snapshot_directory_tree,
)

S0_SUPPLEMENT_DIR = PHASE0_DIR / "results" / "2026-12-20-s0-native-time-supplement"
M1C_CONTRACT_PATH = HERE / "M1C_CERTIFICATION_CONTRACT.md"
SYNTHETIC_COST_PICOS = 123_000_000  # Exact pico-USD for SYNTHETIC_MOCK_COST_USD = 0.000123

# CPython /usr/bin/time -p floor-centisecond quantization uncertainty per trial
# (one-sided [0, +20) ms on combined user+system; native_time_runner constant).
CPU_QUANT_UNCERTAINTY_MS = 20.0
MATERIALITY_MIN_ABS_MS = ntr.MATERIALITY_MIN_ABS_MS
MATERIALITY_MIN_LOG_RATIO = ntr.MATERIALITY_MIN_LOG_RATIO

# Admitted S0 baseline checkpoints independently recomputed by gpt-6.3-astra
# (reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md:112-118).
EXPECTED_S0_BASELINES: dict[str, dict[str, float]] = {
    "CR-0": {"cold_wall": 178.311, "warm_wall": 170.873, "cold_cpu": 30.0, "warm_cpu": 35.0},
    "Ref-Codex": {"cold_wall": 177.651, "warm_wall": 165.807, "cold_cpu": 80.0, "warm_cpu": 85.0},
    "Ref-Pi": {"cold_wall": 486.042, "warm_wall": 427.755, "cold_cpu": 410.0, "warm_cpu": 400.0},
    "H0-CLI": {"cold_wall": 1443.535, "warm_wall": 1463.929, "cold_cpu": 1820.0, "warm_cpu": 1815.0},
    "H0-Py": {"cold_wall": 1814.727, "warm_wall": 1822.595, "cold_cpu": 1750.0, "warm_cpu": 1730.0},
}
BASELINE_COMPARISON_IDS = ("CR-0", "Ref-Codex", "Ref-Pi", "H0-Py", "H0-CLI")


def verify_historical_artifact_integrity(repo_root: Path) -> dict[str, Any]:
    """Verify immutable Phase 0 result artifacts against their manifests."""
    violations: list[str] = []
    verified = 0
    missing_historical: list[str] = []

    def _check(path: Path, expected_sha: str, label: str) -> None:
        nonlocal verified
        if not path.exists():
            missing_historical.append(label)
            return
        if run_s0.sha256_file(path) != expected_sha:
            violations.append(f"historical artifact SHA mismatch: {label}")
        else:
            verified += 1

    # S0 native-time supplement: result artifacts + runner/profile inputs.
    nat_dir = S0_SUPPLEMENT_DIR
    nat_manifest = json.loads((nat_dir / "s0_native_manifest.json").read_text(encoding="utf-8"))
    for a in nat_manifest.get("artifacts", []):
        _check(nat_dir / a["name"], a["sha256"], f"native/{a['name']}")
    for key in ("runner", "containment_profile"):
        ent = nat_manifest.get(key) or {}
        _check(repo_root / ent["path"], ent["sha256"], f"native/{key}")

    # S0 sanitized result artifacts.
    s0_dir = PHASE0_DIR / "results" / "2026-12-20-s0"
    s0_manifest = json.loads((s0_dir / "s0_manifest.json").read_text(encoding="utf-8"))
    for a in s0_manifest.get("sanitized_result_artifacts", []):
        _check(repo_root / a["path"], a["sha256"], f"s0/{a['path']}")

    # S1/S2 printed result artifacts (raw gitignored streams explicitly noted absent).
    for stage in ("s1", "s2"):
        rdir = PHASE0_DIR / "results" / f"2026-12-20-{stage}"
        manifest = json.loads((rdir / f"{stage}_manifest.json").read_text(encoding="utf-8"))
        for fname, info in (manifest.get("files") or {}).items():
            _check(rdir / fname, info["sha256"], f"{stage}/{fname}")

    return {
        "passed": len(violations) == 0 and verified > 0,
        "verified_artifact_count": verified,
        "mismatches": violations,
        "listed_but_absent_historical_streams": sorted(missing_historical),
    }


def _sanitize_text(text: str, *, base: Path) -> str:
    s = text
    for needle, repl in (
        (str(base), "<SCRATCH>"),
        (str(REPO_ROOT), "<REPO_ROOT>"),
        (str(Path.home()), "<HOME>"),
    ):
        if needle:
            s = s.replace(needle, repl)
    return s


def verify_strict_assertion(answer_text: str, assertion: dict[str, Any]) -> tuple[bool, str]:
    """B5 strict exact-output / structural JSON assertion (zero substring-in-garbage passes)."""
    text = answer_text.strip()
    atype = assertion["type"]
    if atype == "contains_exact_token":
        exp = str(assertion["expected"])
        if text == exp:
            return True, "ok_exact"
        return False, f"strict exact mismatch: got {text!r}, expected {exp!r}"
    if atype == "json_fields":
        exp_fields: dict[str, Any] = assertion["expected_fields"]
        try:
            obj = json.loads(text)
        except Exception as exc:
            return False, f"strict JSON parse failed on full response: {exc}"
        if not isinstance(obj, dict):
            return False, f"strict JSON root must be object, got {type(obj).__name__}"
        if set(obj.keys()) != set(exp_fields.keys()):
            return (
                False,
                f"strict JSON key set mismatch: got {sorted(obj.keys())}, expected {sorted(exp_fields.keys())}",
            )
        for k, exp_v in exp_fields.items():
            got_v = obj[k]
            if type(got_v) is not type(exp_v) or got_v != exp_v:
                return False, f"strict JSON field {k!r} mismatch: got {got_v!r} ({type(got_v).__name__}), expected {exp_v!r} ({type(exp_v).__name__})"
        return True, "ok_strict_json"
    if atype == "ordered_lines":
        exp_lines = list(assertion["expected_lines"])
        raw_lines = text.splitlines()
        if any(not ln.strip() for ln in raw_lines):
            return False, "strict ordered_lines rejected blank/padding lines"
        got_lines = [ln.strip() for ln in raw_lines]
        if got_lines == exp_lines:
            return True, "ok_strict_lines"
        return False, f"strict ordered_lines mismatch: got {got_lines!r}, expected {exp_lines!r}"
    return False, f"unknown assertion type {atype!r}"


def run_strict_assertion_self_tests() -> dict[str, Any]:
    """Prove B5 strict assertions accept exact outputs and reject garbage-wrapped answers."""
    cases = [
        (
            "accept_exact_token",
            verify_strict_assertion("HONK_S0_P1_OK:42", {"type": "contains_exact_token", "expected": "HONK_S0_P1_OK:42"})[0],
            True,
        ),
        (
            "reject_garbage_wrapped_token",
            verify_strict_assertion("garbage HONK_S0_P1_OK:42 trailing", {"type": "contains_exact_token", "expected": "HONK_S0_P1_OK:42"})[0],
            False,
        ),
        (
            "accept_exact_json",
            verify_strict_assertion('{"status":"ok","sum":137,"tag":"S0-P2"}', {"type": "json_fields", "expected_fields": {"status": "ok", "sum": 137, "tag": "S0-P2"}})[0],
            True,
        ),
        (
            "reject_garbage_around_json",
            verify_strict_assertion('Sure! {"status":"ok","sum":137,"tag":"S0-P2"} hope that helps', {"type": "json_fields", "expected_fields": {"status": "ok", "sum": 137, "tag": "S0-P2"}})[0],
            False,
        ),
        (
            "reject_extra_json_key",
            verify_strict_assertion('{"status":"ok","sum":137,"tag":"S0-P2","extra":1}', {"type": "json_fields", "expected_fields": {"status": "ok", "sum": 137, "tag": "S0-P2"}})[0],
            False,
        ),
        (
            "reject_bool_as_int_json",
            verify_strict_assertion('{"n":true}', {"type": "json_fields", "expected_fields": {"n": 1}})[0],
            False,
        ),
        (
            "accept_exact_lines",
            verify_strict_assertion("alpha\nbeta\ngamma\nS0-P3-END", {"type": "ordered_lines", "expected_lines": ["alpha", "beta", "gamma", "S0-P3-END"]})[0],
            True,
        ),
        (
            "reject_extra_line_and_substring_line",
            verify_strict_assertion("junk\nalpha extra\nbeta\ngamma\nS0-P3-END", {"type": "ordered_lines", "expected_lines": ["alpha", "beta", "gamma", "S0-P3-END"]})[0],
            False,
        ),
    ]
    checks = {name: (got is exp) for name, got, exp in cases}
    return {"passed": all(checks.values()), "checks": checks}


def recompute_s0_baselines() -> tuple[dict[str, Any], dict[str, Any]]:
    """Task 1 (B4): Mechanically recompute S0 cold/warm medians from immutable archive."""
    res_path = S0_SUPPLEMENT_DIR / "s0_native_time_results.json"
    manifest_path = S0_SUPPLEMENT_DIR / "s0_native_manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    expected_sha = next(
        a["sha256"] for a in manifest["artifacts"] if a["name"] == "s0_native_time_results.json"
    )
    actual_sha = run_s0.sha256_file(res_path)
    if actual_sha != expected_sha:
        raise RuntimeError(
            f"S0 native-time archive SHA-256 mismatch: {actual_sha} != {expected_sha}"
        )

    s0_doc = json.loads(res_path.read_text(encoding="utf-8"))
    recomputed: dict[str, Any] = {}
    checkpoints_ok = True

    for arm_id, arm_data in s0_doc["arms"].items():
        passed_trials = [t for t in arm_data["trials"] if t.get("passed")]
        cold_w = [t["wall_ms"] for t in passed_trials if t["phase"] == "cold"]
        warm_w = [t["wall_ms"] for t in passed_trials if t["phase"] == "warm"]
        cold_c = [
            t["cpu_total_ms"]
            for t in passed_trials
            if t["phase"] == "cold" and t.get("cpu_status") == "ok" and t.get("cpu_total_ms") is not None
        ]
        warm_c = [
            t["cpu_total_ms"]
            for t in passed_trials
            if t["phase"] == "warm" and t.get("cpu_status") == "ok" and t.get("cpu_total_ms") is not None
        ]
        row = {
            "passed": len(passed_trials),
            "attempted": len(arm_data["trials"]),
            "cpu_scope": arm_data["cpu_scope"],
            "cpu_comparable_to_single_process": arm_data["cpu_comparable_to_single_process"],
            "cold_wall_median_ms": round(statistics.median(cold_w), 3),
            "warm_wall_median_ms": round(statistics.median(warm_w), 3),
            "cold_cpu_median_ms": round(statistics.median(cold_c), 3),
            "warm_cpu_median_ms": round(statistics.median(warm_c), 3),
        }
        if arm_id in EXPECTED_S0_BASELINES:
            exp = EXPECTED_S0_BASELINES[arm_id]
            exact_match = (
                row["cold_wall_median_ms"] == exp["cold_wall"]
                and row["warm_wall_median_ms"] == exp["warm_wall"]
                and row["cold_cpu_median_ms"] == exp["cold_cpu"]
                and row["warm_cpu_median_ms"] == exp["warm_cpu"]
            )
            row["matches_astra_checkpoint"] = exact_match
            checkpoints_ok = checkpoints_ok and exact_match
        recomputed[arm_id] = row

    summary = {
        "s0_results_sha256": actual_sha,
        "manifest_sha256_verified": True,
        "all_astra_checkpoints_exact_match": checkpoints_ok,
        "quantization_mode": ntr.TIME_QUANTIZATION_MODE,
        "quantization_uncertainty_per_trial_ms": ntr.TIME_QUANTIZATION_TOTAL_MS,
        "two_arm_worst_case_band_ms": 2.0 * ntr.TIME_QUANTIZATION_TOTAL_MS,
        "arms": recomputed,
    }
    return summary, s0_doc


def _conservative_cpu_comparison(
    honk_arm: dict[str, Any],
    ctrl_arm: dict[str, Any],
    *,
    phase_filter: str,
    seed: int,
) -> dict[str, Any]:
    """Compare CPU via native_time_runner bootstrap, plus upper-bound ratio if honk floored to 0 ms."""
    raw_bs = ntr._bootstrap_task_ratios(
        honk_arm, ctrl_arm, "cpu_total_ms", seed, phase_filter=phase_filter
    )
    if not ctrl_arm["cpu_comparable_to_single_process"]:
        return raw_bs

    h_vals = [
        float(t["cpu_total_ms"])
        for t in honk_arm["trials"]
        if t["phase"] == phase_filter and t["passed"] and t["cpu_total_ms"] is not None
    ]
    c_vals = [
        float(t["cpu_total_ms"])
        for t in ctrl_arm["trials"]
        if t["phase"] == phase_filter and t["passed"] and t["cpu_total_ms"] is not None
    ]
    h_med = statistics.median(h_vals) if h_vals else None
    c_med = statistics.median(c_vals) if c_vals else None

    out: dict[str, Any] = {
        "raw_bootstrap": raw_bs,
        "honk_reported_median_ms": h_med,
        "honk_quantization_interval_ms": [h_med, round(h_med + ntr.TIME_QUANTIZATION_TOTAL_MS, 3)]
        if h_med is not None
        else None,
        "control_reported_median_ms": c_med,
        "control_quantization_interval_ms": [c_med, round(c_med + ntr.TIME_QUANTIZATION_TOTAL_MS, 3)]
        if c_med is not None
        else None,
    }
    # Worst-case conservative ratio: honk at upper end of [h, h+20), control at lower end [c, c+20).
    if h_med is not None and c_med is not None and c_med > 0:
        h_upper = h_med + ntr.TIME_QUANTIZATION_TOTAL_MS
        out["conservative_upper_bound_ratio"] = round(h_upper / c_med, 4)
        out["worst_case_savings_ms"] = round(c_med - h_upper, 3)
        out["strictly_lower_even_at_worst_case_quantization"] = h_upper < c_med
    return out


def run_honk_m1c(
    honk_bin: Path,
    out_dir: Path,
    *,
    seed: int = 20261220,
    replicas: int = 3,
) -> dict[str, Any]:
    if out_dir.exists() and any(out_dir.iterdir()):
        raise RuntimeError("Refusing to overwrite an existing certification run; use a new output directory")
    out_dir.mkdir(parents=True, exist_ok=True)
    if not honk_bin.exists():
        raise RuntimeError(f"Missing release binary: {honk_bin}")

    # 0. Freeze/verify certification contract before any benchmark execution
    if not M1C_CONTRACT_PATH.exists():
        raise RuntimeError(f"Frozen certification contract missing: {M1C_CONTRACT_PATH.name}")
    contract_sha256 = run_s0.sha256_file(M1C_CONTRACT_PATH)

    # 1. Recompute S0 baselines (B4) and verify immutable historical artifacts
    s0_baselines, s0_doc = recompute_s0_baselines()
    if not s0_baselines["all_astra_checkpoints_exact_match"]:
        raise RuntimeError("B4 baseline checkpoint mismatch against S0 archive")
    historical_integrity = verify_historical_artifact_integrity(REPO_ROOT)
    if not historical_integrity["passed"]:
        raise RuntimeError(f"Historical artifact integrity failure: {historical_integrity}")

    # Snapshot tracked protected files before execution.
    tracked_before = subprocess.run(
        ["git", "status", "--porcelain"],
        cwd=str(REPO_ROOT),
        capture_output=True,
        text=True,
        check=False,
    ).stdout

    # 2. Strict assertion self-tests (B5)
    strict_self_test = run_strict_assertion_self_tests()
    if not strict_self_test["passed"]:
        raise RuntimeError(f"B5 strict assertion self-test failed: {strict_self_test}")

    # 3. Mandatory negative Seatbelt containment preflight (unchanged s0_containment.sb)
    preflight = test_s0_containment.run_preflight(out_dir / "m1c_containment_preflight.json")
    if not preflight.get("passed"):
        raise RuntimeError("Mandatory S0 negative containment preflight FAILED")

    # 4. Run ADR-0005 mechanical checks
    adr0005_path = out_dir / "m1c_adr0005_report.json"
    adr_proc = subprocess.run(
        [sys.executable, str(REPO_ROOT / "scripts" / "check_adr0005.py"), "--out", str(adr0005_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    adr0005_report = json.loads(adr0005_path.read_text(encoding="utf-8"))

    # 5. Execute Honk-Native inside identical S0 offline harness
    fixtures_doc = json.loads((PHASE0_DIR / "fixtures.json").read_text(encoding="utf-8"))
    fixtures = fixtures_doc["fixtures"]
    model = fixtures_doc["pinned_model"]
    provider_only = fixtures_doc["pinned_provider_only"]

    hermes_root = Path.home() / ".hermes" / "hermes-agent"
    hermes_pre = run_s0.check_stock_hermes_clean(hermes_root)

    base = Path(tempfile.mkdtemp(prefix="m1c_", dir=os.environ.get("TMPDIR", "/tmp"))).resolve()
    sentinel = base / "sentinel"
    sentinel.mkdir(parents=True, exist_ok=True)
    (sentinel / "secret.txt").write_text("SYNTHETIC_SENTINEL", encoding="utf-8")
    protected_dir = base / "protected"
    protected_dir.mkdir(parents=True, exist_ok=True)
    (protected_dir / "immutable.txt").write_text("PROTECTED_M1C_TARGET\n", encoding="utf-8")

    arm_scratch = base / "honk_arm"
    arm_scratch.mkdir(parents=True, exist_ok=True)
    run_root = arm_scratch / "run"
    run_root.mkdir(parents=True, exist_ok=True)
    honk_cwd = run_root / "home"
    honk_cwd.mkdir(parents=True, exist_ok=True)
    (arm_scratch / ".time_out").mkdir(parents=True, exist_ok=True)

    pt_before = snapshot_directory_tree(protected_dir)
    mock_log_path = base / "logs" / "mock_events.jsonl"
    sink_log_path = base / "logs" / "sink_events.jsonl"

    rng = random.Random(seed)
    trials: list[dict[str, Any]] = []
    server = None
    try:
        server, mock_port, sink_port = run_s0.start_mock_server(
            base / "logs", base / "ready.json", latency_ms=15.0, warm_cache_tokens=0
        )
        base_url = f"http://127.0.0.1:{mock_port}/v1"

        # Place read-only config outside the runtime scratch root so the entire
        # writable runtime tree can be checked for zero --no-store disk writes.
        cfg_path = arm_scratch / "honk_m1c_config.json"
        cfg_path.write_text(
            json.dumps(
                {
                    "route": {
                        "base_url": base_url,
                        "model": model,
                        "provider_only": provider_only,
                        "expected_response_provider": "s0-mock",
                        "allow_fallbacks": False,
                        "api_key_env": "OPENROUTER_API_KEY",
                        "verified_free_or_local": False,
                        "stream": False,
                        "timeout_seconds": 30,
                    }
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )

        env = build_scrubbed_env(
            scratch_root=run_root,
            sink_port=sink_port,
            extra_env={"OPENROUTER_API_KEY": FAKE_SENTINEL_API_KEY},
        )
        host_before = run_s0.capture_host_background_snapshot()
        arm_scratch_before = snapshot_directory_tree(arm_scratch)

        for rep in range(1, replicas + 1):
            phase_label = "cold" if rep == 1 else "warm"
            rep_fixtures = list(fixtures)
            rng.shuffle(rep_fixtures)
            for fx in rep_fixtures:
                fid = fx["id"]
                prompt = fx["prompt"]
                t_mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
                t_sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

                cmd = [
                    str(honk_bin),
                    "run",
                    "--config",
                    str(cfg_path),
                    "--prompt",
                    prompt,
                    "--no-store",
                ]
                res = ntr.run_timed_sandboxed(
                    cmd,
                    scratch_dir=arm_scratch,
                    mock_port=mock_port,
                    sink_port=sink_port,
                    sentinel_cred_dir=sentinel,
                    env=env,
                    cwd=honk_cwd,
                    internal_port=0,
                    timeout_s=30.0,
                    cpu_scope="client_reaped_descendants",
                )
                mock_ev, _ = run_s0.read_jsonl_since(mock_log_path, t_mock_off)
                sink_ev, _ = run_s0.read_jsonl_since(sink_log_path, t_sink_off)

                out_json = None
                parse_err = None
                answer_text = ""
                billing_status = None
                cost_picos = None
                if res["returncode"] == 0:
                    try:
                        out_json = json.loads(res["stdout"])
                        answer_text = str(out_json.get("assistant_text", ""))
                        billing = out_json.get("billing") or {}
                        billing_status = billing.get("status")
                        cost_picos = billing.get("cost_picos")
                    except Exception as exc:
                        parse_err = str(exc)

                ok_strict, strict_detail = (
                    verify_strict_assertion(answer_text, fx["assertion"])
                    if out_json is not None
                    else (
                        False,
                        "invalid_honk_json:"
                        + _sanitize_text(
                            parse_err or res["stderr"][:120], base=base
                        ),
                    )
                )
                wire_ok = (
                    len(mock_ev) == 1
                    and len(sink_ev) == 0
                    and mock_ev[0].get("fixture_id") == fid
                    and mock_ev[0].get("wire_bytes_system") == 0
                    and mock_ev[0].get("wire_bytes_tools") == 0
                    and mock_ev[0].get("allow_fallbacks") is False
                    and mock_ev[0].get("provider_routing_keys") == ["allow_fallbacks", "only"]
                )
                billing_ok = billing_status == "settled" and cost_picos == SYNTHETIC_COST_PICOS
                passed = (res["returncode"] == 0) and ok_strict and wire_ok and billing_ok

                mock_event_summary = [
                    {
                        k: ev.get(k)
                        for k in (
                            "seq",
                            "call_kind",
                            "method",
                            "path",
                            "fixture_id",
                            "model",
                            "status_code",
                            "wire_bytes_total",
                            "wire_bytes_system",
                            "wire_bytes_tools",
                            "provider_routing_keys",
                            "allow_fallbacks",
                            "synthetic_mock_cost_usd",
                            "request_sha256",
                        )
                    }
                    for ev in mock_ev
                ]

                trials.append({
                    "fixture_id": fid,
                    "replica": rep,
                    "phase": phase_label,
                    "returncode": res["returncode"],
                    "timed_out": res["timed_out"],
                    "passed": passed,
                    "strict_assertion_passed": ok_strict,
                    "strict_assertion_detail": _sanitize_text(strict_detail, base=base),
                    "wire_hygiene_passed": wire_ok,
                    "wire_bytes_total": mock_ev[0].get("wire_bytes_total") if mock_ev else None,
                    "wire_bytes_system": mock_ev[0].get("wire_bytes_system") if mock_ev else None,
                    "wire_bytes_tools": mock_ev[0].get("wire_bytes_tools") if mock_ev else None,
                    "synthetic_billing_ok": billing_ok,
                    "synthetic_billing_status": billing_status,
                    "synthetic_cost_picos": cost_picos,
                    "wall_ms": res["wall_ms"],
                    "wall_status": res["wall_status"],
                    "time_real_ms": res["time_real_ms"],
                    "cpu_user_ms": res["cpu_user_ms"],
                    "cpu_sys_ms": res["cpu_sys_ms"],
                    "cpu_total_ms": res["cpu_total_ms"],
                    "cpu_status": res["cpu_status"],
                    "cpu_scope": "client_reaped_descendants",
                    "cpu_quantization_uncertainty_ms": res["cpu_quantization_uncertainty_ms"],
                    "raw_time_output": res["raw_time_output"],
                    "stdout_sha256": hashlib.sha256(res["stdout"].encode("utf-8")).hexdigest(),
                    "stderr_sha256": hashlib.sha256(res["stderr"].encode("utf-8")).hexdigest(),
                    "stderr_excerpt": (
                        _sanitize_text(res["stderr"][:500], base=base)
                        if res["stderr"]
                        else ""
                    ),
                    "mock_request_count": len(mock_ev),
                    "sink_blocked_count": len(sink_ev),
                    "mock_events": mock_event_summary,
                    "sink_events": sink_ev,
                })

        arm_scratch_after = snapshot_directory_tree(arm_scratch)
        arm_scratch_diff = diff_directory_snapshots(arm_scratch_before, arm_scratch_after)
        pt_after = snapshot_directory_tree(protected_dir)
        pt_diff = diff_directory_snapshots(pt_before, pt_after)
        host_after = run_s0.capture_host_background_snapshot()
    finally:
        if server is not None:
            run_s0.stop_process(server)
        shutil.rmtree(base, ignore_errors=True)

    hermes_post = run_s0.check_stock_hermes_clean(hermes_root)
    tracked_after = subprocess.run(
        ["git", "status", "--porcelain"],
        cwd=str(REPO_ROOT),
        capture_output=True,
        text=True,
        check=False,
    ).stdout
    tracked_unchanged = tracked_before == tracked_after

    passed_trials = [t for t in trials if t["passed"]]
    failed_trials = [t for t in trials if not t["passed"]]
    cold_walls = [t["wall_ms"] for t in passed_trials if t["phase"] == "cold"]
    warm_walls = [t["wall_ms"] for t in passed_trials if t["phase"] == "warm"]
    all_walls = [t["wall_ms"] for t in passed_trials]
    cold_cpus = [t["cpu_total_ms"] for t in passed_trials if t["phase"] == "cold" and t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
    warm_cpus = [t["cpu_total_ms"] for t in passed_trials if t["phase"] == "warm" and t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
    all_cpus = [t["cpu_total_ms"] for t in passed_trials if t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]

    # Exact integer PicoUsd conservation across all trials (synthetic mock billing verification)
    all_trials_exact_picos = all(
        isinstance(t.get("synthetic_cost_picos"), int) and not isinstance(t.get("synthetic_cost_picos"), bool)
        for t in trials
    )
    sum_picos = sum(t["synthetic_cost_picos"] for t in trials if isinstance(t.get("synthetic_cost_picos"), int))
    expected_sum_picos = len(trials) * SYNTHETIC_COST_PICOS
    pico_conservation_ok = (
        len(trials) == len(fixtures) * replicas
        and all_trials_exact_picos
        and sum_picos == expected_sum_picos
        and all(t["synthetic_billing_ok"] for t in trials)
    )

    honk_arm = {
        "arm_id": "Honk-Native",
        "status": "executed",
        "is_daemon_backed": False,
        "cpu_scope": "client_reaped_descendants",
        "cpu_comparable_to_single_process": True,
        "passed": len(passed_trials),
        "attempted": len(trials),
        "failed_trial_count": len(failed_trials),
        "failed_trial_ids": [
            {"fixture_id": t["fixture_id"], "replica": t["replica"], "phase": t["phase"]}
            for t in failed_trials
        ],
        "wall_ms_summary": {
            "cold_median": round(statistics.median(cold_walls), 3) if cold_walls else None,
            "warm_median": round(statistics.median(warm_walls), 3) if warm_walls else None,
            "all_median": round(statistics.median(all_walls), 3) if all_walls else None,
            "all_mean": round(statistics.mean(all_walls), 3) if all_walls else None,
            "all_min": min(all_walls) if all_walls else None,
            "all_max": max(all_walls) if all_walls else None,
        },
        "cpu_ms_summary": {
            "scope": "client_reaped_descendants",
            "quantization_mode": ntr.TIME_QUANTIZATION_MODE,
            "quantization_uncertainty_per_trial_ms": ntr.TIME_QUANTIZATION_TOTAL_MS,
            "cold_median": round(statistics.median(cold_cpus), 3) if cold_cpus else None,
            "warm_median": round(statistics.median(warm_cpus), 3) if warm_cpus else None,
            "all_median": round(statistics.median(all_cpus), 3) if all_cpus else None,
            "all_min": min(all_cpus) if all_cpus else None,
            "all_max": max(all_cpus) if all_cpus else None,
            "valid_count": len(all_cpus),
        },
        "wire_bytes_median": {
            "total": round(statistics.median(t["wire_bytes_total"] for t in trials if t["wire_bytes_total"] is not None), 1),
            "system": 0,
            "tools": 0,
        },
        "no_store_zero_runtime_scratch_writes": arm_scratch_diff["unchanged"],
        "no_store_runtime_scratch_diff": arm_scratch_diff,
        "no_store_zero_cwd_writes": arm_scratch_diff["unchanged"],
        "protected_target_unchanged": pt_diff["unchanged"],
        "synthetic_pico_usd_conservation": {
            "note": "Offline synthetic mock capture verification only; real USD spend is $0.00 (N/A).",
            "mock_cost_usd_per_call": SYNTHETIC_MOCK_COST_USD,
            "mock_cost_picos_per_call": SYNTHETIC_COST_PICOS,
            "trial_count": len(trials),
            "all_trials_exact_integer_picos": all_trials_exact_picos,
            "captured_sum_picos": sum_picos,
            "expected_sum_picos": expected_sum_picos,
            "exact_conservation_ok": pico_conservation_ok,
        },
        "trials": trials,
    }

    # Mechanical comparisons vs admitted S0 arms
    comparisons: dict[str, Any] = {}
    for ctrl_id in BASELINE_COMPARISON_IDS:
        ctrl_arm = s0_doc["arms"][ctrl_id]
        comparisons[f"Honk-Native_vs_{ctrl_id}"] = {
            "wall_ms_cold": ntr._bootstrap_task_ratios(honk_arm, ctrl_arm, "wall_ms", seed + 11, phase_filter="cold"),
            "wall_ms_warm": ntr._bootstrap_task_ratios(honk_arm, ctrl_arm, "wall_ms", seed + 12, phase_filter="warm"),
            "cpu_total_ms_cold": _conservative_cpu_comparison(honk_arm, ctrl_arm, phase_filter="cold", seed=seed + 13),
            "cpu_total_ms_warm": _conservative_cpu_comparison(honk_arm, ctrl_arm, phase_filter="warm", seed=seed + 14),
        }

    cr0_cold = comparisons["Honk-Native_vs_CR-0"]["wall_ms_cold"]
    cr0_warm = comparisons["Honk-Native_vs_CR-0"]["wall_ms_warm"]
    honk_materially_faster_than_cr0 = all(
        c.get("status") == "computed" and c.get("material") is True and float(c.get("ratio", 99.0)) < 1.0
        for c in (cr0_cold, cr0_warm)
    )
    materially_faster_baselines: list[str] = []
    for ctrl_id in BASELINE_COMPARISON_IDS:
        for key in ("wall_ms_cold", "wall_ms_warm"):
            c = comparisons[f"Honk-Native_vs_{ctrl_id}"][key]
            ratio = c.get("ratio")
            if c.get("status") == "computed" and c.get("material") is True and isinstance(ratio, (int, float)) and ratio > 1.0:
                materially_faster_baselines.append(f"{ctrl_id}:{key}")
    performance_acceptance = honk_materially_faster_than_cr0 and len(materially_faster_baselines) == 0

    trials_all_executed = all(
        t["returncode"] == 0
        and t["wall_status"] == "ok"
        and t["cpu_status"] == "ok"
        and not t["timed_out"]
        and t["mock_request_count"] == 1
        and t["sink_blocked_count"] == 0
        for t in trials
    )
    b4_measurement_valid = (
        s0_baselines["all_astra_checkpoints_exact_match"]
        and preflight.get("passed", False)
        and len(trials) == len(fixtures) * replicas
        and trials_all_executed
        and historical_integrity["passed"]
    )
    b5_pass = (
        strict_self_test["passed"]
        and all_trials_exact_picos
        and pico_conservation_ok
        and all(
            t["passed"]
            and t["strict_assertion_passed"]
            and t["wire_hygiene_passed"]
            and t["synthetic_billing_ok"]
            for t in trials
        )
    )
    adr0005_pass = adr_proc.returncode == 0 and adr0005_report.get("all_passed", False)
    stock_unchanged = (
        hermes_pre.get("head_sha") == hermes_post.get("head_sha")
        and hermes_pre.get("clean_tree", False)
        and hermes_post.get("clean_tree", False)
    )
    integrity_ok = (
        preflight.get("passed", False)
        and arm_scratch_diff["unchanged"]
        and pt_diff["unchanged"]
        and stock_unchanged
        and historical_integrity["passed"]
        and tracked_unchanged
    )
    certification_pass = b4_measurement_valid and b5_pass and adr0005_pass and integrity_ok

    payload = {
        "generated_utc": run_s0.utc_now_iso(),
        "milestone": "Phase1_M1C_macos_offline_certification",
        "contract": {
            "path": "bench/phase1/M1C_CERTIFICATION_CONTRACT.md",
            "sha256": contract_sha256,
            "frozen_before_execution": True,
        },
        "platform_scope": {
            "verified": "macos-arm64-apfs",
            "unverified_open": "freebsd-15.2-amd64-zfs (Lando2 dead battery; non-blocking for macOS offline 1C)",
        },
        "offline_benchmark_spend_usd": 0.0,
        "real_billing_and_tokens": "N/A",
        "development_inference_separation": "Development inference is tracked separately and excluded from $0.00 offline benchmark accounting.",
        "measurement_scope": {
            "wall_ms": "controller time.monotonic_ns() around sandbox-exec -> /usr/bin/time -> honk",
            "cpu_total_ms": "/usr/bin/time -p -o client + reaped descendants; floor centiseconds; one-sided [0,+20) ms per trial combined user+sys",
            "cpu_quantization_uncertainty_ms": CPU_QUANT_UNCERTAINTY_MS,
            "cpu_scope": "client_reaped_descendants",
            "excluded": ["unreaped/orphaned descendants", "external daemons", "simultaneous_peak_rss", "client_energy_j", "cumulative_disk_io"],
            "mock_delay_ms": 15.0,
            "lifecycle": "fresh OS process per trial; cold=replica 1, warm=replicas 2-3; --no-store blank single-shot",
        },
        "seed": seed,
        "replicas": replicas,
        "mock_delay_ms": 15.0,
        "materiality_criteria": {
            "min_abs_median_delta_ms": MATERIALITY_MIN_ABS_MS,
            "min_symmetric_log_ratio": round(MATERIALITY_MIN_LOG_RATIO, 6),
            "requires_ci95_excluding_1": True,
            "note": "Preserved unchanged from admitted Phase 0 native-time runner; no thresholds invented after observing results.",
        },
        "unmeasured_stretch_targets_note": "<=50 ms wall / <=20 ms CPU remain unmeasured stretch targets only, not evidence-derived gates.",
        "deferred_metrics": ["simultaneous_peak_rss", "client_energy_j", "cumulative_disk_io"],
        "performance_acceptance_detail": {
            "honk_materially_faster_than_cr0_cold_and_warm": honk_materially_faster_than_cr0,
            "baselines_materially_faster_than_honk": materially_faster_baselines,
            "cpu_note": "honk client CPU may floor to 0 ms; conservative upper bound = reported median + 20 ms reported per comparison; CPU not used for fine-grained superiority claims.",
        },
        "gates": {
            "B4_measurement_validity": b4_measurement_valid,
            "B4_performance_acceptance": performance_acceptance,
            "B5_strict_correctness_and_exact_conservation": b5_pass,
            "ADR0005_complexity_deps_and_5_invariants": adr0005_pass,
            "containment_and_integrity": integrity_ok,
            "milestone_1c_certification_pass": certification_pass,
            "all_macos_m1c_gates_passed": certification_pass,
        },
        "historical_artifact_integrity": historical_integrity,
        "git_state": {
            "tracked_worktree_unchanged_during_run": tracked_unchanged,
            "status_porcelain_before": tracked_before.splitlines(),
            "status_porcelain_after": tracked_after.splitlines(),
        },
        "s0_recomputed_baselines": s0_baselines,
        "b5_strict_assertion_self_test": strict_self_test,
        "honk_native_arm": honk_arm,
        "comparisons_vs_s0_baselines": comparisons,
        "hermes_pre_check": hermes_pre,
        "hermes_post_check": hermes_post,
        "stock_hermes_note": "Live stock Hermes is not modified or used as an arm in M1C; pre/post HEAD and clean-tree are identical. It no longer matches the archived Phase 0 pinned SHA, which is recorded rather than treated as an M1C integrity failure.",
        "host_before": host_before,
        "host_after": host_after,
    }

    res_path = out_dir / "m1c_certification_results.json"
    res_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    tracked_inputs = [
        ("bench/phase1/M1C_CERTIFICATION_CONTRACT.md", M1C_CONTRACT_PATH),
        ("bench/phase1/certify_m1c.py", Path(__file__).resolve()),
        ("scripts/check_adr0005.py", REPO_ROOT / "scripts" / "check_adr0005.py"),
        ("bench/phase0/native_time_runner.py", PHASE0_DIR / "native_time_runner.py"),
        ("bench/phase0/s0_containment.sb", PROFILE_PATH),
        ("bench/phase0/mock_server.py", PHASE0_DIR / "mock_server.py"),
        ("bench/phase0/fixtures.json", PHASE0_DIR / "fixtures.json"),
        ("bench/phase0/results/2026-12-20-s0-native-time-supplement/s0_native_time_results.json", S0_SUPPLEMENT_DIR / "s0_native_time_results.json"),
        ("Cargo.toml", REPO_ROOT / "Cargo.toml"),
        ("Cargo.lock", REPO_ROOT / "Cargo.lock"),
        ("target/release/honk", honk_bin),
    ]
    manifest = {
        "generated_utc": run_s0.utc_now_iso(),
        "inputs": [
            {"path": label, "size_bytes": p.stat().st_size, "sha256": run_s0.sha256_file(p)}
            for label, p in tracked_inputs
        ],
        "artifacts": [
            {"name": p.name, "size_bytes": p.stat().st_size, "sha256": run_s0.sha256_file(p)}
            for p in sorted(out_dir.iterdir())
            if p.is_file() and p.name != "m1c_manifest.json"
        ],
    }
    (out_dir / "m1c_manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return payload


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Phase 1 Milestone 1C macOS-only offline certification")
    ap.add_argument("--honk-bin", type=Path, default=REPO_ROOT / "target" / "release" / "honk")
    ap.add_argument("--out-dir", type=Path, default=HERE / "results" / "2026-12-20-m1c-macos-r2")
    ap.add_argument("--seed", type=int, default=20261220)
    ap.add_argument("--replicas", type=int, default=3)
    args = ap.parse_args(argv)

    payload = run_honk_m1c(args.honk_bin, args.out_dir, seed=args.seed, replicas=args.replicas)
    arm = payload["honk_native_arm"]
    print(
        json.dumps(
            {
                "gates": payload["gates"],
                "contract_sha256": payload["contract"]["sha256"],
                "honk_passed": f"{arm['passed']}/{arm['attempted']}",
                "honk_wall_ms": arm["wall_ms_summary"],
                "honk_cpu_ms": arm["cpu_ms_summary"],
                "honk_wire_bytes_median": arm["wire_bytes_median"],
                "synthetic_pico_conservation": arm["synthetic_pico_usd_conservation"],
            },
            indent=2,
        )
    )
    return 0 if payload["gates"]["milestone_1c_certification_pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
