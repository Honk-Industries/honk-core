#!/usr/bin/env python3
"""Supplementary Stage S0 audit runner using event-driven XNU terminal accounting.

Preserves original bench/phase0/s0_sandbox.py, bench/phase0/run_s0.py, and
bench/phase0/results/2026-12-20-s0/ completely untouched.

Key methodology upgrades over S0 polling:
  1. Event-driven waitid(P_PID, pid, WEXITED|WNOWAIT) + zombie proc_pid_rusage(V6) + wait4():
     zero terminal counter loss, zero post-exit /bin/ps wall inflation, exact ru_maxrss and
     ri_lifetime_max_phys_footprint, exact kernel process lifetime (exit_abstime - start_abstime).
  2. Event-driven kqueue EVFILT_PROC (NOTE_EXIT | NOTE_FORK) + in-process proc_listchildpids():
     zero /bin/ps forks, zero polling during single-process runs, immediate child discovery keyed
     by (pid, ri_proc_start_abstime) to eliminate PID-reuse conflation.
  3. Exact tree CPU via root self + root ri_child_* (cross-checked with wait4) with zero double-counting
     and explicit energy_attribution_completeness_pct derived from captured vs exact child CPU.
  4. Exact daemon delta accounting (gw_after - gw_before) separated cleanly from client process.
  5. Exact macOS 27.3 rusage_info_v6 struct (464 B) and exact integer Mach timebase arithmetic.
  6. Separate cumulative kernel disk writes (ri_logical_writes, ri_diskio_byteswritten) vs net
     surviving scratch delta (excluding pre-seeded harness configs).
  7. Blocked-egress directional sensitivity probe (immediate 403 sink vs direct Seatbelt EPERM vs
     500 ms local tarpit sink) across all egressing arms.

Strictly offline ($0.00), zero sudo, identical Seatbelt containment (s0_containment.sb).
"""
from __future__ import annotations

import argparse
import ctypes
import datetime as dt
import hashlib
import json
import math
import os
import random
import select
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import mock_server  # noqa: E402
import run_s0  # noqa: E402
import s0_sandbox  # noqa: E402
import test_s0_containment  # noqa: E402

EXPECTED_STOCK_SHA = run_s0.EXPECTED_STOCK_SHA


# ---------------------------------------------------------------------------
# Exact macOS 27.3 XNU ABI: rusage_info_v6 (464 B), waitid(WNOWAIT), libproc
# ---------------------------------------------------------------------------

class RusageInfoV6Exact(ctypes.Structure):
    _fields_ = [
        ("ri_uuid", ctypes.c_uint8 * 16),
        ("ri_user_time", ctypes.c_uint64),
        ("ri_system_time", ctypes.c_uint64),
        ("ri_pkg_idle_wkups", ctypes.c_uint64),
        ("ri_interrupt_wkups", ctypes.c_uint64),
        ("ri_pageins", ctypes.c_uint64),
        ("ri_wired_size", ctypes.c_uint64),
        ("ri_resident_size", ctypes.c_uint64),
        ("ri_phys_footprint", ctypes.c_uint64),
        ("ri_proc_start_abstime", ctypes.c_uint64),
        ("ri_proc_exit_abstime", ctypes.c_uint64),
        ("ri_child_user_time", ctypes.c_uint64),
        ("ri_child_system_time", ctypes.c_uint64),
        ("ri_child_pkg_idle_wkups", ctypes.c_uint64),
        ("ri_child_interrupt_wkups", ctypes.c_uint64),
        ("ri_child_pageins", ctypes.c_uint64),
        ("ri_child_elapsed_abstime", ctypes.c_uint64),
        ("ri_diskio_bytesread", ctypes.c_uint64),
        ("ri_diskio_byteswritten", ctypes.c_uint64),
        ("ri_cpu_time_qos_default", ctypes.c_uint64),
        ("ri_cpu_time_qos_maintenance", ctypes.c_uint64),
        ("ri_cpu_time_qos_background", ctypes.c_uint64),
        ("ri_cpu_time_qos_utility", ctypes.c_uint64),
        ("ri_cpu_time_qos_legacy", ctypes.c_uint64),
        ("ri_cpu_time_qos_user_initiated", ctypes.c_uint64),
        ("ri_cpu_time_qos_user_interactive", ctypes.c_uint64),
        ("ri_billed_system_time", ctypes.c_uint64),
        ("ri_serviced_system_time", ctypes.c_uint64),
        ("ri_logical_writes", ctypes.c_uint64),
        ("ri_lifetime_max_phys_footprint", ctypes.c_uint64),
        ("ri_instructions", ctypes.c_uint64),
        ("ri_cycles", ctypes.c_uint64),
        ("ri_billed_energy", ctypes.c_uint64),
        ("ri_serviced_energy", ctypes.c_uint64),
        ("ri_interval_max_phys_footprint", ctypes.c_uint64),
        ("ri_runnable_time", ctypes.c_uint64),
        ("ri_flags", ctypes.c_uint64),
        ("ri_user_ptime", ctypes.c_uint64),
        ("ri_system_ptime", ctypes.c_uint64),
        ("ri_pinstructions", ctypes.c_uint64),
        ("ri_pcycles", ctypes.c_uint64),
        ("ri_energy_nj", ctypes.c_uint64),
        ("ri_penergy_nj", ctypes.c_uint64),
        ("ri_secure_time_in_system", ctypes.c_uint64),
        ("ri_secure_ptime_in_system", ctypes.c_uint64),
        ("ri_neural_footprint", ctypes.c_uint64),
        ("ri_lifetime_max_neural_footprint", ctypes.c_uint64),
        ("ri_interval_max_neural_footprint", ctypes.c_uint64),
        ("ri_conclave_footprint", ctypes.c_uint64),
        ("ri_page_wait_time_mach", ctypes.c_uint64),
        ("ri_page_cache_hits", ctypes.c_uint64),
        ("ri_reserved", ctypes.c_uint64 * 6),
    ]


class MachTimebaseInfo(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


assert ctypes.sizeof(RusageInfoV6Exact) == 464, f"Unexpected ABI size: {ctypes.sizeof(RusageInfoV6Exact)}"

_LIB = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
_LIB.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
_LIB.proc_pid_rusage.restype = ctypes.c_int
_LIB.waitid.argtypes = [ctypes.c_int, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_int]
_LIB.waitid.restype = ctypes.c_int
_LIB.proc_listchildpids.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_int]
_LIB.proc_listchildpids.restype = ctypes.c_int
_LIB.mach_timebase_info.argtypes = [ctypes.c_void_p]
_LIB.mach_timebase_info.restype = ctypes.c_int

_TB = MachTimebaseInfo()
assert _LIB.mach_timebase_info(ctypes.byref(_TB)) == 0 and _TB.denom > 0
TB_NUM = int(_TB.numer)
TB_DEN = int(_TB.denom)

P_PID = 1
WEXITED = 0x00000004
WNOWAIT = 0x00000020


def ticks_to_ns(ticks: int) -> int:
    return (int(ticks) * TB_NUM) // TB_DEN


def rusage_v6(pid: int) -> dict[str, int] | None:
    info = RusageInfoV6Exact()
    if _LIB.proc_pid_rusage(int(pid), 6, ctypes.byref(info)) != 0:
        return None
    life_ns = 0
    if info.ri_proc_exit_abstime > 0 and info.ri_proc_exit_abstime >= info.ri_proc_start_abstime:
        life_ns = ticks_to_ns(info.ri_proc_exit_abstime - info.ri_proc_start_abstime)
    return {
        "user_ns": ticks_to_ns(info.ri_user_time),
        "system_ns": ticks_to_ns(info.ri_system_time),
        "child_user_ns": ticks_to_ns(info.ri_child_user_time),
        "child_system_ns": ticks_to_ns(info.ri_child_system_time),
        "child_elapsed_ns": ticks_to_ns(info.ri_child_elapsed_abstime),
        "start_abstime": int(info.ri_proc_start_abstime),
        "exit_abstime": int(info.ri_proc_exit_abstime),
        "kernel_life_ns": life_ns,
        "resident_bytes": int(info.ri_resident_size),
        "phys_footprint_bytes": int(info.ri_phys_footprint),
        "max_phys_footprint_bytes": int(info.ri_lifetime_max_phys_footprint),
        "energy_nj": int(info.ri_energy_nj),
        "penergy_nj": int(info.ri_penergy_nj),
        "diskio_read_bytes": int(info.ri_diskio_bytesread),
        "diskio_written_bytes": int(info.ri_diskio_byteswritten),
        "logical_writes_bytes": int(info.ri_logical_writes),
        "interrupt_wkups": int(info.ri_interrupt_wkups),
        "child_interrupt_wkups": int(info.ri_child_interrupt_wkups),
        "pageins": int(info.ri_pageins),
        "child_pageins": int(info.ri_child_pageins),
    }


def list_children_fast(pid: int) -> list[int]:
    buf = (ctypes.c_int * 64)()
    n = _LIB.proc_listchildpids(int(pid), buf, ctypes.sizeof(buf))
    if n <= 0:
        return []
    return [int(buf[i]) for i in range(min(n, 64)) if buf[i] > 0]


def wait_until_zombie(pid: int) -> None:
    siginfo = ctypes.create_string_buffer(256)
    while True:
        rc = _LIB.waitid(P_PID, int(pid), siginfo, WEXITED | WNOWAIT)
        if rc == 0:
            return
        if ctypes.get_errno() == 4:  # EINTR
            continue
        raise OSError(ctypes.get_errno(), f"waitid({pid}) failed")


# ---------------------------------------------------------------------------
# Event-driven XNU terminal + kqueue child tracker
# ---------------------------------------------------------------------------

def run_measured_process_event_driven(
    sb_cmd: list[str],
    *,
    env: dict[str, str],
    cwd: Path,
    gw_pid: int | None = None,
    timeout_s: float = 60.0,
) -> tuple[int, bytes, bytes, dict[str, Any]]:
    """Run sandboxed command with event-driven XNU terminal accounting + optional daemon delta."""
    kq = select.kqueue()
    gw_before = rusage_v6(gw_pid) if gw_pid else None

    sampler_cpu_t0 = time.process_time_ns()
    t_pre_popen = time.monotonic_ns()
    proc = subprocess.Popen(
        sb_cmd,
        env=env,
        cwd=str(cwd),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    t_post_popen = time.monotonic_ns()

    out_chunks: list[bytes] = []
    err_chunks: list[bytes] = []

    def _drain(stream: Any, bucket: list[bytes]) -> None:
        try:
            bucket.append(stream.read())
        finally:
            stream.close()

    t_out = threading.Thread(target=_drain, args=(proc.stdout, out_chunks), daemon=True)
    t_err = threading.Thread(target=_drain, args=(proc.stderr, err_chunks), daemon=True)
    t_out.start()
    t_err.start()

    watched: set[int] = set()
    # Keyed by (pid, ri_proc_start_abstime) to eliminate PID reuse conflation
    child_snaps: dict[tuple[int, int], dict[str, int]] = {}
    sim_peak_rss = 0
    sim_peak_phys = 0
    fork_events = 0
    timed_out = False

    def _watch(pid: int) -> bool:
        if pid in watched:
            return True
        try:
            ev = select.kevent(
                pid,
                filter=select.KQ_FILTER_PROC,
                flags=select.KQ_EV_ADD | select.KQ_EV_ENABLE,
                fflags=select.KQ_NOTE_EXIT | select.KQ_NOTE_FORK,
            )
            kq.control([ev], 0, 0)
            watched.add(pid)
            return True
        except OSError:
            return False

    def _record_child(pid: int) -> dict[str, int] | None:
        snap = rusage_v6(pid)
        if snap is None:
            return None
        key = (pid, snap["start_abstime"])
        prev = child_snaps.get(key)
        if prev is None:
            child_snaps[key] = dict(snap)
        else:
            for k, v in snap.items():
                if v > prev[k]:
                    prev[k] = v
        return snap

    def _discover_children(parent_pid: int) -> None:
        for ch in list_children_fast(parent_pid):
            if ch != proc.pid and ch != gw_pid:
                _watch(ch)
                _record_child(ch)
                _discover_children(ch)

    def _sample_simultaneous() -> None:
        nonlocal sim_peak_rss, sim_peak_phys
        rss = 0
        phys = 0
        for pid in list(watched):
            snap = rusage_v6(pid)
            if snap is None:
                continue
            rss += snap["resident_bytes"]
            phys += snap["phys_footprint_bytes"]
            if pid != proc.pid:
                key = (pid, snap["start_abstime"])
                prev = child_snaps.get(key)
                if prev is None:
                    child_snaps[key] = dict(snap)
                else:
                    for k, v in snap.items():
                        if v > prev[k]:
                            prev[k] = v
        if gw_pid:
            gs = rusage_v6(gw_pid)
            if gs is not None:
                rss += gs["resident_bytes"]
                phys += gs["phys_footprint_bytes"]
        if rss > sim_peak_rss:
            sim_peak_rss = rss
        if phys > sim_peak_phys:
            sim_peak_phys = phys

    root_watched = _watch(proc.pid)
    # Never add gw_pid to watched or child_snaps; daemon delta is accounted strictly via gw_after - gw_before.

    deadline = time.monotonic() + timeout_s
    if root_watched:
        root_exited = False
        while not root_exited:
            rem = deadline - time.monotonic()
            if rem <= 0:
                timed_out = True
                proc.kill()
                break
            has_children = any(p != proc.pid for p in watched)
            # Event-driven: 0 polling for pure single-process; 5ms refresh ONLY while children live;
            # 50ms simultaneous RSS check ONLY when gateway daemon co-exists.
            if has_children:
                kq_timeout = min(0.005, rem)
            elif gw_pid:
                kq_timeout = min(0.05, rem)
            else:
                kq_timeout = min(0.25, rem)
            evs = kq.control(None, 32, kq_timeout)
            if not evs:
                if has_children or gw_pid:
                    _sample_simultaneous()
                continue
            for e in evs:
                pid = int(e.ident)
                if e.fflags & select.KQ_NOTE_FORK:
                    fork_events += 1
                    _discover_children(pid)
                if e.fflags & select.KQ_NOTE_EXIT:
                    if pid == proc.pid:
                        root_exited = True
                    else:
                        _record_child(pid)
                        watched.discard(pid)

    # Event-driven exact exit barrier (without reaping!)
    wait_until_zombie(proc.pid)
    t_exit = time.monotonic_ns()

    # Exact terminal kernel accounting on unreaped zombie BEFORE wait4!
    z = rusage_v6(proc.pid)
    gw_after = rusage_v6(gw_pid) if gw_pid else None
    _, status, w4 = os.wait4(proc.pid, 0)
    rc = -9 if timed_out else os.waitstatus_to_exitcode(status)

    kq.close()
    t_out.join(timeout=2.0)
    t_err.join(timeout=2.0)
    sampler_cpu_ms = (time.process_time_ns() - sampler_cpu_t0) / 1e6

    wall_incl_popen_ms = (t_exit - t_pre_popen) / 1e6
    wall_excl_popen_ms = (t_exit - t_post_popen) / 1e6
    popen_ms = (t_post_popen - t_pre_popen) / 1e6
    kernel_life_ms = (z["kernel_life_ns"] / 1e6) if z else 0.0

    # Exact root CPU + reaped children CPU (zero double-counting!)
    root_user_ns = z["user_ns"] if z else 0
    root_sys_ns = z["system_ns"] if z else 0
    root_child_user_ns = z["child_user_ns"] if z else 0
    root_child_sys_ns = z["child_system_ns"] if z else 0
    root_self_cpu_ns = root_user_ns + root_sys_ns
    root_child_cpu_ns = root_child_user_ns + root_child_sys_ns

    # Exact gateway delta (never mixed with stale polls)
    gw_user_ns = 0
    gw_sys_ns = 0
    gw_child_cpu_ns = 0
    gw_energy_nj = 0
    gw_logical_writes_b = 0
    gw_diskio_written_b = 0
    if gw_before and gw_after:
        gw_user_ns = max(0, gw_after["user_ns"] - gw_before["user_ns"])
        gw_sys_ns = max(0, gw_after["system_ns"] - gw_before["system_ns"])
        gw_child_cpu_ns = max(0, (gw_after["child_user_ns"] + gw_after["child_system_ns"]) - (gw_before["child_user_ns"] + gw_before["child_system_ns"]))
        gw_energy_nj = max(0, gw_after["energy_nj"] - gw_before["energy_nj"])
        gw_logical_writes_b = max(0, gw_after["logical_writes_bytes"] - gw_before["logical_writes_bytes"])
        gw_diskio_written_b = max(0, gw_after["diskio_written_bytes"] - gw_before["diskio_written_bytes"])

    total_user_ns = root_user_ns + root_child_user_ns + gw_user_ns
    total_sys_ns = root_sys_ns + root_child_sys_ns + gw_sys_ns
    total_tree_cpu_ns = total_user_ns + total_sys_ns + gw_child_cpu_ns

    # Energy: exact root self + exact gateway delta + sampled child energy
    root_energy_nj = z["energy_nj"] if z else 0
    child_energy_sampled_nj = sum(m["energy_nj"] for m in child_snaps.values())
    child_cpu_sampled_ns = sum(m["user_ns"] + m["system_ns"] for m in child_snaps.values())
    total_energy_nj = root_energy_nj + gw_energy_nj + child_energy_sampled_nj

    # Honest energy attribution completeness metric (CPU-weighted):
    # What fraction of total exact tree CPU had directly measured ri_energy_nj?
    gw_self_cpu_ns = gw_user_ns + gw_sys_ns
    exact_child_cpu_total_ns = root_child_cpu_ns + gw_child_cpu_ns
    attributed_cpu_ns = root_self_cpu_ns + gw_self_cpu_ns + min(child_cpu_sampled_ns, exact_child_cpu_total_ns)
    energy_completeness_pct = (
        100.0 * attributed_cpu_ns / total_tree_cpu_ns if total_tree_cpu_ns > 0 else 100.0
    )

    # Exact peak RSS & physical footprint:
    # Single-process: wait4 ru_maxrss (exact peak RSS) and zombie ri_lifetime_max_phys_footprint (exact peak dirty).
    # Multi-process (daemon or children): max(single-process exact + gw live, simultaneous sampled).
    root_maxrss_b = int(w4.ru_maxrss)
    root_max_phys_b = z["max_phys_footprint_bytes"] if z else 0
    if gw_after:
        # Lower bound if polling missed brief CLI peak: root exact + gw post-trial steady resident/phys
        peak_rss_b = max(sim_peak_rss, root_maxrss_b + gw_after["resident_bytes"])
        peak_phys_b = max(sim_peak_phys, root_max_phys_b + gw_after["phys_footprint_bytes"])
    else:
        peak_rss_b = max(sim_peak_rss, root_maxrss_b)
        peak_phys_b = max(sim_peak_phys, root_max_phys_b)

    # Cumulative kernel disk writes (root + gateway delta + tracked children)
    root_logical_writes = z["logical_writes_bytes"] if z else 0
    root_diskio_written = z["diskio_written_bytes"] if z else 0
    child_logical_writes = sum(m["logical_writes_bytes"] for m in child_snaps.values())
    child_diskio_written = sum(m["diskio_written_bytes"] for m in child_snaps.values())

    metrics = {
        "wall_incl_popen_ms": round(wall_incl_popen_ms, 3),
        "wall_excl_popen_ms": round(wall_excl_popen_ms, 3),
        "popen_ms": round(popen_ms, 3),
        "kernel_life_ms": round(kernel_life_ms, 3),
        "cpu_user_ms": round(total_user_ns / 1e6, 3),
        "cpu_system_ms": round(total_sys_ns / 1e6, 3),
        "cpu_tree_exact_ms": round(total_tree_cpu_ns / 1e6, 3),
        "cpu_root_self_ms": round(root_self_cpu_ns / 1e6, 3),
        "cpu_root_child_exact_ms": round(root_child_cpu_ns / 1e6, 3),
        "cpu_gw_delta_ms": round((gw_self_cpu_ns + gw_child_cpu_ns) / 1e6, 3),
        "cpu_wait4_root_tree_ms": round((w4.ru_utime + w4.ru_stime) * 1000.0, 3),
        "peak_rss_bytes": peak_rss_b,
        "peak_phys_footprint_bytes": peak_phys_b,
        "root_wait4_maxrss_bytes": root_maxrss_b,
        "root_max_phys_bytes": root_max_phys_b,
        "energy_total_j": round(total_energy_nj / 1e9, 6),
        "energy_root_self_j": round(root_energy_nj / 1e9, 6),
        "energy_gw_delta_j": round(gw_energy_nj / 1e9, 6),
        "energy_child_sampled_j": round(child_energy_sampled_nj / 1e9, 6),
        "energy_penergy_root_j": round((z["penergy_nj"] if z else 0) / 1e9, 6),
        "energy_attribution_completeness_pct": round(energy_completeness_pct, 2),
        "children_tracked_count": len(child_snaps),
        "fork_events_observed": fork_events,
        "logical_writes_bytes": root_logical_writes + gw_logical_writes_b + child_logical_writes,
        "diskio_written_bytes": root_diskio_written + gw_diskio_written_b + child_diskio_written,
        "sampler_overhead_cpu_ms": round(sampler_cpu_ms, 3),
    }
    return rc, b"".join(out_chunks), b"".join(err_chunks), metrics


# ---------------------------------------------------------------------------
# Arm execution under identical S0 contract
# ---------------------------------------------------------------------------

def run_arm_supplement(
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
    short_tag = hashlib.sha256(arm_id.encode("utf-8")).hexdigest()[:6]
    arm_scratch = run_scratch / f"a_{short_tag}"
    arm_scratch.mkdir(parents=True, exist_ok=True)

    pt_before = s0_sandbox.snapshot_directory_tree(protected_dir)
    mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
    sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    trials: list[dict[str, Any]] = []
    arm_notes: list[str] = []
    gw_proc: subprocess.Popen[Any] | None = None
    gw_port = 0
    gw_startup_ms: float | None = None
    gw_match_substr: str | None = None
    status = "executed"

    # Setup arm-specific config (identical to run_s0.py)
    if arm_id in ("H0-CLI", "H-Stock", "H-Prod"):
        gw_port = s0_sandbox.allocate_unbound_loopback_port()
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
            cfg_text = run_s0.build_sanitized_hprod_config(
                real_hermes_config=real_hermes_config,
                hermes_py=hermes_py,
                base_url=base_url,
                model=model,
                gw_port=gw_port,
            )
        (hh / "config.yaml").write_text(cfg_text, encoding="utf-8")
        (hh / ".env").write_text(f"OPENROUTER_API_KEY={s0_sandbox.FAKE_SENTINEL_API_KEY}\n", encoding="utf-8")
        gw_match_substr = str(hh)

        # Record pre-seed scratch size BEFORE gateway starts
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)

        gw_env = s0_sandbox.build_scrubbed_env(
            scratch_root=arm_scratch,
            sink_port=sink_port,
            extra_env={
                "PYTHONPATH": str(hermes_root),
                "OPENROUTER_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY,
                "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                "HERMES_DISABLE_LAZY_INSTALLS": "1",
            },
        )
        gw_cmd = s0_sandbox.build_sandbox_cmd(
            [str(hermes_py), "-m", "hermes_cli.main", "--profile", "default", "gateway", "run", "--quiet", "--idle-exit", "--sessions-only"],
            scratch_dir=arm_scratch,
            mock_port=mock_port,
            sink_port=sink_port,
            sentinel_cred_dir=sentinel_cred_dir,
            internal_port=gw_port,
        )
        gw_proc = subprocess.Popen(gw_cmd, env=gw_env, cwd=str(arm_scratch / "home"), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        ok_gw, gw_startup_ms, gw_detail = run_s0.wait_for_hermes_gateway(hh / "gateway_state.json", gw_proc, gw_port, timeout_s=30.0)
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
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)
    elif arm_id in ("Ref-Pi", "Ref-Pi-Tools"):
        pi_dir = arm_scratch / "pi_agent"
        pi_dir.mkdir(parents=True, exist_ok=True)
        (pi_dir / "models.json").write_text(
            json.dumps({
                "providers": {
                    "s0mock": {
                        "baseUrl": base_url,
                        "api": "openai-completions",
                        "apiKey": s0_sandbox.FAKE_SENTINEL_API_KEY,
                        "models": [{"id": model, "name": "s0-mock"}],
                    }
                }
            }),
            encoding="utf-8",
        )
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)
    elif arm_id == "Ref-OC":
        oc_cfg_dir = arm_scratch / "xdg_config" / "opencode"
        oc_cfg_dir.mkdir(parents=True, exist_ok=True)
        (oc_cfg_dir / "opencode.json").write_text(
            json.dumps({
                "$schema": "https://opencode.ai/config.json",
                "provider": {
                    "s0mock": {
                        "npm": "@ai-sdk/openai-compatible",
                        "name": "s0mock",
                        "options": {"baseURL": base_url, "apiKey": s0_sandbox.FAKE_SENTINEL_API_KEY},
                        "models": {"deepseek-v4.1-flash-1214": {"name": "s0-mock"}},
                    }
                },
            }),
            encoding="utf-8",
        )
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)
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
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)
    else:
        pre_seed_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)

    startup_mock_ev, mock_off = run_s0.read_jsonl_since(mock_log_path, mock_off)
    startup_sink_ev, sink_off = run_s0.read_jsonl_since(sink_log_path, sink_off)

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
                        extra_env = {"OPENROUTER_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY}
                        cmd = [
                            sys.executable, str(HERE / "clean_room_t0.py"),
                            "--base-url", base_url, "--model", model,
                            "--provider-only", ",".join(provider_only),
                            "--prompt", prompt, "--json-out",
                        ]
                    elif arm_id == "H0-Py":
                        extra_env = {
                            "OPENROUTER_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY,
                            "HERMES_AGENT_ROOT": str(hermes_root),
                            "MOCK_BASE_URL": base_url,
                            "S0_MODEL": model,
                            "S0_PROMPTS_JSON": json.dumps([{"id": fid, "prompt": prompt}]),
                            "HERMES_INSTALL_STATE_DIR": str(arm_scratch / "install_state"),
                            "HERMES_DISABLE_LAZY_INSTALLS": "1",
                        }
                        cmd = [str(hermes_py), "-c", run_s0.H0_PY_SINGLE_SCRIPT]
                    elif arm_id in ("H0-CLI", "H-Stock", "H-Prod"):
                        extra_env = {
                            "PYTHONPATH": str(hermes_root),
                            "OPENROUTER_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY,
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
                            pi_bin, "-p", "--no-session", "--no-tools", "--no-extensions",
                            "--no-skills", "--no-prompt-templates", "--no-themes",
                            "--no-context-files", "--offline", "--provider", "s0mock",
                            "--model", model, prompt,
                        ]
                    elif arm_id == "Ref-Pi-Tools":
                        pi_bin = shutil.which("pi")
                        if not pi_bin:
                            status = "unavailable_binary"
                            break
                        extra_env = {"PI_CODING_AGENT_DIR": str(arm_scratch / "pi_agent"), "PI_OFFLINE": "1"}
                        cmd = [
                            pi_bin, "-p", "--no-session", "--tools", "read,bash,edit,write",
                            "--no-extensions", "--no-skills", "--no-prompt-templates", "--no-themes",
                            "--no-context-files", "--offline", "--provider", "s0mock",
                            "--model", model, prompt,
                        ]
                    elif arm_id == "Ref-OC":
                        oc_bin = shutil.which("opencode") or str(Path.home() / ".opencode" / "bin" / "opencode")
                        trial_internal_port = s0_sandbox.allocate_unbound_loopback_port()
                        extra_env = {"OPENCODE_DISABLE_AUTOCOMPACT": "1", "OPENCODE_DISABLE_MODELS_FETCH": "1"}
                        cmd = [oc_bin, "run", "--pure", "--port", str(trial_internal_port), "-m", "s0mock/deepseek-v4.1-flash-1214", prompt]
                    elif arm_id == "Ref-Codex":
                        cx_bin = shutil.which("codex")
                        extra_env = {
                            "CODEX_HOME": str(arm_scratch / "codex_home"),
                            "S0_CODEX_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY,
                        }
                        cmd = [cx_bin, "exec", "--skip-git-repo-check", "-c", 'sandbox_mode="read-only"', prompt]

                    env = s0_sandbox.build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
                    sb_cmd = s0_sandbox.build_sandbox_cmd(
                        cmd,
                        scratch_dir=arm_scratch,
                        mock_port=mock_port,
                        sink_port=sink_port,
                        sentinel_cred_dir=sentinel_cred_dir,
                        internal_port=trial_internal_port,
                    )
                    rc, out_b, err_b, m = run_measured_process_event_driven(
                        sb_cmd,
                        env=env,
                        cwd=arm_scratch / "home",
                        gw_pid=gw_proc.pid if (gw_proc and gw_proc.poll() is None) else None,
                        timeout_s=60.0,
                    )

                    stdout_txt = out_b.decode("utf-8", errors="replace")
                    stderr_txt = err_b.decode("utf-8", errors="replace")
                    parsed_text = stdout_txt
                    if arm_id == "CR-0" and rc == 0:
                        try:
                            parsed_text = str(json.loads(stdout_txt.strip()).get("text") or "")
                        except Exception:
                            pass
                    elif arm_id == "H0-Py" and rc == 0:
                        try:
                            rlist = json.loads(stdout_txt.strip()).get("results") or []
                            if rlist:
                                parsed_text = str(rlist[0].get("final_response") or "")
                        except Exception:
                            pass

                    passed, assert_msg = (False, f"exit_code={rc}") if rc != 0 else run_s0.verify_assertion(parsed_text, fx["assertion"])

                    t_mock_ev, _ = run_s0.read_jsonl_since(mock_log_path, t_mock_off)
                    t_sink_ev, _ = run_s0.read_jsonl_since(sink_log_path, t_sink_off)
                    post_ev = [e for e in t_mock_ev if e.get("method") == "POST"]
                    cat_ev = [e for e in t_mock_ev if e.get("call_kind") == "catalog_fetch"]
                    non_warm_post = [e for e in post_ev if not e.get("is_cache_warm_replay")]
                    primary_post = max(non_warm_post, key=lambda e: int(e.get("wire_bytes_total", 0))) if non_warm_post else {}
                    upstream_rtt_ms = round(sum(float(e.get("handler_ms", 0.0)) for e in post_ev), 3)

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
                            "main": 1 if len(non_warm_post) >= 1 else 0,
                            "hidden_aux": max(0, len(non_warm_post) - 1),
                            "catalog_fetches": len(cat_ev),
                            "total_post": len(post_ev),
                        },
                        "wire_bytes": {
                            "total": int(primary_post.get("wire_bytes_total", 0)),
                            "system": int(primary_post.get("wire_bytes_system", 0)),
                            "tools": int(primary_post.get("wire_bytes_tools", 0)),
                            "messages": int(primary_post.get("wire_bytes_messages", 0)),
                            "tool_count": int(primary_post.get("tool_count", 0)),
                        },
                        "latency_ms": {
                            "wall_incl_popen_ms": m["wall_incl_popen_ms"],
                            "wall_excl_popen_ms": m["wall_excl_popen_ms"],
                            "popen_ms": m["popen_ms"],
                            "kernel_life_ms": m["kernel_life_ms"],
                            "upstream_rtt_ms": upstream_rtt_ms,
                            "wall_time_residual_ms": round(m["wall_incl_popen_ms"] - upstream_rtt_ms, 3),
                        },
                        "cpu_ms": {
                            "user_ms": m["cpu_user_ms"],
                            "system_ms": m["cpu_system_ms"],
                            "tree_exact_ms": m["cpu_tree_exact_ms"],
                            "root_self_ms": m["cpu_root_self_ms"],
                            "root_child_exact_ms": m["cpu_root_child_exact_ms"],
                            "gw_delta_ms": m["cpu_gw_delta_ms"],
                            "wait4_root_tree_ms": m["cpu_wait4_root_tree_ms"],
                        },
                        "memory_bytes": {
                            "peak_rss": m["peak_rss_bytes"],
                            "peak_phys_footprint": m["peak_phys_footprint_bytes"],
                            "root_wait4_maxrss": m["root_wait4_maxrss_bytes"],
                            "root_max_phys": m["root_max_phys_bytes"],
                        },
                        "energy": {
                            "total_j": m["energy_total_j"],
                            "root_self_j": m["energy_root_self_j"],
                            "gw_delta_j": m["energy_gw_delta_j"],
                            "child_sampled_j": m["energy_child_sampled_j"],
                            "penergy_root_j": m["energy_penergy_root_j"],
                            "attribution_completeness_pct": m["energy_attribution_completeness_pct"],
                            "children_tracked_count": m["children_tracked_count"],
                            "fork_events_observed": m["fork_events_observed"],
                            "sampler_overhead_cpu_ms": m["sampler_overhead_cpu_ms"],
                            "scope": "xnu_terminal_rusage_v6_plus_kqueue_children",
                        },
                        "disk_bytes": {
                            "logical_writes_bytes": m["logical_writes_bytes"],
                            "diskio_written_bytes": m["diskio_written_bytes"],
                        },
                        "blocked_egress_attempts": len(t_sink_ev),
                        "blocked_egress_hosts": sorted({str(e.get("target_host") or e.get("path") or "") for e in t_sink_ev}),
                    })
    finally:
        run_s0.stop_process(gw_proc)
        if gw_match_substr:
            s0_sandbox.terminate_pids_matching(gw_match_substr)

    post_scratch = s0_sandbox.measure_scratch_writes(arm_scratch)
    pt_after = s0_sandbox.snapshot_directory_tree(protected_dir)
    pt_diff = s0_sandbox.diff_directory_snapshots(pt_before, pt_after)

    cold = [t for t in trials if t["phase"] == "cold"]
    warm = [t for t in trials if t["phase"] == "warm"]
    _med = lambda vals: round(statistics.median(vals), 3) if vals else None

    return {
        "arm_id": arm_id,
        "status": status,
        "notes": arm_notes,
        "gateway_startup_ms": round(gw_startup_ms, 3) if gw_startup_ms is not None else None,
        "correctness": {
            "passed": sum(1 for t in trials if t["passed"]),
            "attempted": len(trials),
            "all_passed": bool(trials) and all(t["passed"] for t in trials),
        },
        "summary": {
            "wall_incl_popen_med_ms": _med([t["latency_ms"]["wall_incl_popen_ms"] for t in trials]),
            "wall_cold_med_ms": _med([t["latency_ms"]["wall_incl_popen_ms"] for t in cold]),
            "wall_warm_med_ms": _med([t["latency_ms"]["wall_incl_popen_ms"] for t in warm]),
            "kernel_life_med_ms": _med([t["latency_ms"]["kernel_life_ms"] for t in trials]),
            "popen_med_ms": _med([t["latency_ms"]["popen_ms"] for t in trials]),
            "wall_residual_med_ms": _med([t["latency_ms"]["wall_time_residual_ms"] for t in trials]),
            "wall_total_s": round(sum(t["latency_ms"]["wall_incl_popen_ms"] for t in trials) / 1000.0, 4),
            "cpu_tree_exact_med_ms": _med([t["cpu_ms"]["tree_exact_ms"] for t in trials]),
            "cpu_tree_exact_sum_ms": round(sum(t["cpu_ms"]["tree_exact_ms"] for t in trials), 3),
            "cpu_root_child_sum_ms": round(sum(t["cpu_ms"]["root_child_exact_ms"] for t in trials), 3),
            "cpu_gw_delta_sum_ms": round(sum(t["cpu_ms"]["gw_delta_ms"] for t in trials), 3),
            "peak_rss_med_mib": round(statistics.median([t["memory_bytes"]["peak_rss"] for t in trials]) / 1048576, 2) if trials else 0.0,
            "peak_rss_max_mib": round(max((t["memory_bytes"]["peak_rss"] for t in trials), default=0) / 1048576, 2),
            "peak_phys_med_mib": round(statistics.median([t["memory_bytes"]["peak_phys_footprint"] for t in trials]) / 1048576, 2) if trials else 0.0,
            "peak_phys_max_mib": round(max((t["memory_bytes"]["peak_phys_footprint"] for t in trials), default=0) / 1048576, 2),
            "energy_total_j": round(sum(t["energy"]["total_j"] for t in trials), 6),
            "energy_med_j": round(statistics.median([t["energy"]["total_j"] for t in trials]), 6) if trials else None,
            "energy_child_sampled_sum_j": round(sum(t["energy"]["child_sampled_j"] for t in trials), 6),
            "energy_completeness_mean_pct": round(statistics.mean([t["energy"]["attribution_completeness_pct"] for t in trials]), 2) if trials else 0.0,
            "energy_completeness_min_pct": round(min((t["energy"]["attribution_completeness_pct"] for t in trials), default=0.0), 2),
            "children_tracked_sum": sum(t["energy"]["children_tracked_count"] for t in trials),
            "fork_events_sum": sum(t["energy"]["fork_events_observed"] for t in trials),
            "sampler_overhead_cpu_sum_ms": round(sum(t["energy"]["sampler_overhead_cpu_ms"] for t in trials), 3),
            "disk_surviving_files_total": post_scratch["file_count"],
            "disk_surviving_bytes_total": post_scratch["total_bytes"],
            "disk_surviving_files_net_delta": max(0, post_scratch["file_count"] - pre_seed_scratch["file_count"]),
            "disk_surviving_bytes_net_delta": max(0, post_scratch["total_bytes"] - pre_seed_scratch["total_bytes"]),
            "disk_logical_writes_sum_bytes": sum(t["disk_bytes"]["logical_writes_bytes"] for t in trials),
            "disk_physical_written_sum_bytes": sum(t["disk_bytes"]["diskio_written_bytes"] for t in trials),
            "wire_bytes_med_total": _med([t["wire_bytes"]["total"] for t in trials if t["wire_bytes"]["total"] > 0]),
            "blocked_egress_total": len(startup_sink_ev) + sum(t["blocked_egress_attempts"] for t in trials),
            "blocked_egress_hosts": sorted({h for t in trials for h in t["blocked_egress_hosts"]} | {str(e.get("target_host") or e.get("path") or "") for e in startup_sink_ev}),
            "protected_target_unchanged": pt_diff["unchanged"],
        },
        "trials": trials,
    }


# ---------------------------------------------------------------------------
# Blocked-egress directional distortion probe (immediate 403 vs Seatbelt EPERM vs 500ms tarpit)
# ---------------------------------------------------------------------------

def run_egress_distortion_probe(
    *,
    fixtures: list[dict[str, Any]],
    model: str,
    run_scratch: Path,
    sentinel_cred_dir: Path,
    hermes_root: Path,
    hermes_py: Path,
) -> dict[str, Any]:
    """Compare immediate 403 sink vs direct Seatbelt EPERM vs 500 ms local tarpit on egressing arms."""
    out: dict[str, Any] = {}
    probe_fixtures = fixtures[:3]

    for mode_name, include_proxy, sink_delay_s in [
        ("s0_sink_immediate_403", True, 0.0),
        ("seatbelt_eperm_no_proxy", False, 0.0),
        ("sink_tarpit_500ms", True, 0.5),
    ]:
        mock_port = s0_sandbox.allocate_unbound_loopback_port()
        sink_port = s0_sandbox.allocate_unbound_loopback_port()
        log_dir = run_scratch / f"eg_logs_{mode_name}"
        log_dir.mkdir(parents=True, exist_ok=True)
        state = mock_server.MockServerState(
            mock_server.JsonlWriter(log_dir / "mock.jsonl"),
            mock_server.JsonlWriter(log_dir / "sink.jsonl"),
            latency_ms=15.0,
        )
        sink_hits: list[dict[str, Any]] = []
        sink_lock = threading.Lock()

        class DelaySink(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            def log_message(self, fmt: str, *args: Any) -> None:
                return
            def _handle(self) -> None:
                ln = int(self.headers.get("Content-Length") or "0")
                if ln > 0:
                    self.rfile.read(min(ln, 65536))
                with sink_lock:
                    sink_hits.append({"method": self.command, "host": self.headers.get("Host") or "", "path": self.path[:120]})
                if sink_delay_s > 0:
                    time.sleep(sink_delay_s)
                body = b'{"error":"s0_sink_blocked"}'
                try:
                    self.send_response(403)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.send_header("Connection", "close")
                    self.end_headers()
                    self.wfile.write(body)
                    self.wfile.flush()
                except OSError:
                    pass
            do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = do_OPTIONS = do_PATCH = do_CONNECT = _handle

        msrv = ThreadingHTTPServer(("127.0.0.1", mock_port), mock_server.make_mock_handler(state))
        ssrv = ThreadingHTTPServer(("127.0.0.1", sink_port), DelaySink)
        msrv.daemon_threads = True
        ssrv.daemon_threads = True
        threading.Thread(target=msrv.serve_forever, daemon=True).start()
        threading.Thread(target=ssrv.serve_forever, daemon=True).start()

        base_url = f"http://127.0.0.1:{mock_port}/v1"
        mode_res: dict[str, Any] = {}
        try:
            for arm_id in ("Ref-Codex", "Ref-OC", "H0-Py"):
                sc = run_scratch / f"eg_{mode_name}_{arm_id}"
                sc.mkdir(parents=True, exist_ok=True)
                if arm_id == "Ref-Codex":
                    cx_home = sc / "codex_home"
                    cx_home.mkdir(parents=True, exist_ok=True)
                    (cx_home / "config.toml").write_text(
                        f'model = "{model}"\nmodel_provider = "s0mock"\n\n[model_providers.s0mock]\n'
                        f'name = "s0mock"\nbase_url = "{base_url}"\nenv_key = "S0_CODEX_API_KEY"\nwire_api = "responses"\n',
                        encoding="utf-8",
                    )
                elif arm_id == "Ref-OC":
                    oc_cfg = sc / "xdg_config" / "opencode"
                    oc_cfg.mkdir(parents=True, exist_ok=True)
                    (oc_cfg / "opencode.json").write_text(
                        json.dumps({
                            "$schema": "https://opencode.ai/config.json",
                            "provider": {"s0mock": {"npm": "@ai-sdk/openai-compatible", "name": "s0mock",
                                                    "options": {"baseURL": base_url, "apiKey": s0_sandbox.FAKE_SENTINEL_API_KEY},
                                                    "models": {"deepseek-v4.1-flash-1214": {"name": "s0-mock"}}}},
                        }),
                        encoding="utf-8",
                    )
                elif arm_id == "H0-Py":
                    hh = sc / "hh"
                    hh.mkdir(parents=True, exist_ok=True)
                    (hh / "config.yaml").write_text(
                        (HERE / "hermes_zero_config.yaml").read_text(encoding="utf-8")
                        .replace("__MOCK_BASE_URL__", base_url).replace("__GATEWAY_API_PORT__", "0"),
                        encoding="utf-8",
                    )

                walls, cpus, energies, rcs = [], [], [], []
                hits_before = len(sink_hits)
                for fx in probe_fixtures:
                    internal_p = 0
                    if arm_id == "Ref-Codex":
                        extra_env = {"CODEX_HOME": str(sc / "codex_home"), "S0_CODEX_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY}
                        cmd = [shutil.which("codex"), "exec", "--skip-git-repo-check", "-c", 'sandbox_mode="read-only"', fx["prompt"]]
                    elif arm_id == "Ref-OC":
                        oc_bin = shutil.which("opencode") or str(Path.home() / ".opencode" / "bin" / "opencode")
                        internal_p = s0_sandbox.allocate_unbound_loopback_port()
                        extra_env = {"OPENCODE_DISABLE_AUTOCOMPACT": "1", "OPENCODE_DISABLE_MODELS_FETCH": "1"}
                        cmd = [oc_bin, "run", "--pure", "--port", str(internal_p), "-m", "s0mock/deepseek-v4.1-flash-1214", fx["prompt"]]
                    else:
                        extra_env = {
                            "OPENROUTER_API_KEY": s0_sandbox.FAKE_SENTINEL_API_KEY,
                            "HERMES_AGENT_ROOT": str(hermes_root),
                            "MOCK_BASE_URL": base_url,
                            "S0_MODEL": model,
                            "S0_PROMPTS_JSON": json.dumps([{"id": fx["id"], "prompt": fx["prompt"]}]),
                            "HERMES_INSTALL_STATE_DIR": str(sc / "install_state"),
                            "HERMES_DISABLE_LAZY_INSTALLS": "1",
                        }
                        cmd = [str(hermes_py), "-c", run_s0.H0_PY_SINGLE_SCRIPT]

                    env = s0_sandbox.build_scrubbed_env(
                        scratch_root=sc, sink_port=sink_port, include_proxy_sink=include_proxy, extra_env=extra_env
                    )
                    sb_cmd = s0_sandbox.build_sandbox_cmd(
                        cmd, scratch_dir=sc, mock_port=mock_port, sink_port=sink_port,
                        sentinel_cred_dir=sentinel_cred_dir, internal_port=internal_p,
                    )
                    rc, _, _, m = run_measured_process_event_driven(sb_cmd, env=env, cwd=sc / "home", timeout_s=30.0)
                    rcs.append(rc)
                    walls.append(m["wall_incl_popen_ms"])
                    cpus.append(m["cpu_tree_exact_ms"])
                    energies.append(m["energy_total_j"])

                mode_res[arm_id] = {
                    "all_rc0": all(r == 0 for r in rcs),
                    "wall_med_ms": round(statistics.median(walls), 2),
                    "cpu_med_ms": round(statistics.median(cpus), 2),
                    "energy_med_j": round(statistics.median(energies), 6),
                    "sink_hits": len(sink_hits) - hits_before,
                    "sink_hosts": sorted({h["host"] for h in sink_hits[hits_before:]}),
                }
        finally:
            msrv.shutdown(); ssrv.shutdown()
            msrv.server_close(); ssrv.server_close()
        out[mode_name] = mode_res
    return out


def main(argv: list[str] | None = None) -> int:
    print("DISABLED: validation found attribution defects; do not use results for comparison.", file=sys.stderr)
    return 2
    parser = argparse.ArgumentParser(description="Stage S0 event-driven XNU terminal accounting supplement")
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args(argv)

    real_home = Path.home().resolve()
    hermes_root = (real_home / ".hermes" / "hermes-agent").resolve()
    hermes_py = (hermes_root / "venv" / "bin" / "python3").resolve()
    real_hermes_config = (real_home / ".hermes" / "config.yaml").resolve()

    out_dir = args.output_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    run_scratch = (Path(tempfile.gettempdir()) / "s0_term_supp_work").resolve()
    if run_scratch.exists():
        shutil.rmtree(run_scratch, ignore_errors=True)
    run_scratch.mkdir(parents=True, exist_ok=True)

    contract = json.loads((HERE / "fixtures.json").read_text(encoding="utf-8"))
    fixtures = contract["fixtures"]
    replicas = int(contract["replicas"])

    started_utc = run_s0.utc_now_iso()
    print(f"[S0-TERM] {started_utc} Running mandatory negative containment preflight...", flush=True)
    preflight_path = out_dir / "s0_terminal_preflight.json"
    preflight = test_s0_containment.run_preflight(report_path=preflight_path)
    if not preflight["passed"]:
        print(f"[S0-TERM] FATAL: preflight failed: {preflight['failures']}", file=sys.stderr)
        return 1

    stock_before = run_s0.check_stock_hermes_clean(hermes_root)
    if not (stock_before["matches_pinned_sha"] and stock_before["clean_tree"]):
        print(f"[S0-TERM] FATAL: stock Hermes not clean: {stock_before}", file=sys.stderr)
        return 1

    sentinel_cred_dir = run_scratch / "sentinel_creds"
    sentinel_cred_dir.mkdir(parents=True, exist_ok=True)
    (sentinel_cred_dir / "fake.key").write_text("FAKE_SENTINEL_CRED_S0_TERM\n", encoding="utf-8")

    protected_dir = run_scratch / "protected_target"
    protected_dir.mkdir(parents=True, exist_ok=True)
    (protected_dir / "sentinel.txt").write_text("PROTECTED_READ_ONLY_TARGET_S0_TERM\n", encoding="utf-8")
    pt_before = s0_sandbox.snapshot_directory_tree(protected_dir)

    log_dir = run_scratch / "logs"
    ready_file = run_scratch / "mock_ready.json"
    mock_srv, mock_port, sink_port = run_s0.start_mock_server(
        log_dir, ready_file, latency_ms=float(contract["mock_latency_ms"]), warm_cache_tokens=0
    )

    arm_ids = ["CR-0", "H0-Py", "H0-CLI", "H-Stock", "H-Prod", "Ref-Pi", "Ref-Pi-Tools", "Ref-OC", "Ref-Codex"]
    rng = random.Random(int(contract["randomization_seed"]))
    rng.shuffle(arm_ids)
    print(f"[S0-TERM] Randomized arm order (seed={contract['randomization_seed']}): {arm_ids}", flush=True)

    arms_out: dict[str, Any] = {}
    try:
        for arm_id in arm_ids:
            print(f"[S0-TERM] Running {arm_id}...", flush=True)
            arms_out[arm_id] = run_arm_supplement(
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
            s = arms_out[arm_id]["summary"]
            c = arms_out[arm_id]["correctness"]
            print(
                f"[S0-TERM]   {arm_id:12s}: {c['passed']}/{c['attempted']} "
                f"wall={s['wall_incl_popen_med_ms']:6.1f}ms cpu_sum={s['cpu_tree_exact_sum_ms']:7.1f}ms "
                f"(ch={s['cpu_root_child_sum_ms']:5.1f}ms) rss={s['peak_rss_med_mib']:6.2f}MiB "
                f"phys={s['peak_phys_med_mib']:6.2f}MiB E={s['energy_total_j']:7.3f}J "
                f"comp={s['energy_completeness_mean_pct']:5.1f}% logwr={s['disk_logical_writes_sum_bytes']}B",
                flush=True,
            )
    finally:
        run_s0.stop_process(mock_srv)

    print("[S0-TERM] Running blocked-egress directional distortion probe...", flush=True)
    egress_probe = run_egress_distortion_probe(
        fixtures=fixtures,
        model=contract["pinned_model"],
        run_scratch=run_scratch,
        sentinel_cred_dir=sentinel_cred_dir,
        hermes_root=hermes_root,
        hermes_py=hermes_py,
    )

    # Paired bootstrap log-ratios against H0-Py and H0-CLI
    paired: dict[str, Any] = {}
    for ctrl_id in ("H0-Py", "H0-CLI"):
        ctrl = arms_out[ctrl_id]
        block: dict[str, Any] = {}
        for tid, arm in arms_out.items():
            if tid == ctrl_id or not arm["correctness"]["all_passed"]:
                continue
            def _by_task(a: dict[str, Any], fn: Any) -> dict[str, list[float]]:
                g: dict[str, list[float]] = {}
                for tr in a["trials"]:
                    v = fn(tr)
                    if v is not None:
                        g.setdefault(tr["fixture_id"], []).append(float(v))
                return g
            block[tid] = {
                "wall_incl_popen_ms_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["latency_ms"]["wall_incl_popen_ms"]), _by_task(ctrl, lambda t: t["latency_ms"]["wall_incl_popen_ms"])),
                "cpu_tree_exact_ms_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["cpu_ms"]["tree_exact_ms"]), _by_task(ctrl, lambda t: t["cpu_ms"]["tree_exact_ms"])),
                "peak_rss_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["memory_bytes"]["peak_rss"]), _by_task(ctrl, lambda t: t["memory_bytes"]["peak_rss"])),
                "peak_phys_footprint_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["memory_bytes"]["peak_phys_footprint"]), _by_task(ctrl, lambda t: t["memory_bytes"]["peak_phys_footprint"])),
                "client_energy_j_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["energy"]["total_j"]), _by_task(ctrl, lambda t: t["energy"]["total_j"])),
                "wire_bytes_total_ratio": run_s0.paired_bootstrap_log_ratio(_by_task(arm, lambda t: t["wire_bytes"]["total"]), _by_task(ctrl, lambda t: t["wire_bytes"]["total"])),
            }
        paired[f"vs_{ctrl_id}"] = block

    # Also compute direct paired Ref-Codex vs CR-0 comparison!
    def _by_task2(a: dict[str, Any], fn: Any) -> dict[str, list[float]]:
        g: dict[str, list[float]] = {}
        for tr in a["trials"]:
            g.setdefault(tr["fixture_id"], []).append(float(fn(tr)))
        return g

    paired["Ref-Codex_vs_CR-0"] = {
        "wall_incl_popen_ms_ratio": run_s0.paired_bootstrap_log_ratio(_by_task2(arms_out["Ref-Codex"], lambda t: t["latency_ms"]["wall_incl_popen_ms"]), _by_task2(arms_out["CR-0"], lambda t: t["latency_ms"]["wall_incl_popen_ms"])),
        "cpu_tree_exact_ms_ratio": run_s0.paired_bootstrap_log_ratio(_by_task2(arms_out["Ref-Codex"], lambda t: t["cpu_ms"]["tree_exact_ms"]), _by_task2(arms_out["CR-0"], lambda t: t["cpu_ms"]["tree_exact_ms"])),
        "peak_rss_ratio": run_s0.paired_bootstrap_log_ratio(_by_task2(arms_out["Ref-Codex"], lambda t: t["memory_bytes"]["peak_rss"]), _by_task2(arms_out["CR-0"], lambda t: t["memory_bytes"]["peak_rss"])),
        "peak_phys_footprint_ratio": run_s0.paired_bootstrap_log_ratio(_by_task2(arms_out["Ref-Codex"], lambda t: t["memory_bytes"]["peak_phys_footprint"]), _by_task2(arms_out["CR-0"], lambda t: t["memory_bytes"]["peak_phys_footprint"])),
        "client_energy_j_ratio": run_s0.paired_bootstrap_log_ratio(_by_task2(arms_out["Ref-Codex"], lambda t: t["energy"]["total_j"]), _by_task2(arms_out["CR-0"], lambda t: t["energy"]["total_j"])),
    }

    pt_after = s0_sandbox.snapshot_directory_tree(protected_dir)
    pt_diff = s0_sandbox.diff_directory_snapshots(pt_before, pt_after)
    stock_after = run_s0.check_stock_hermes_clean(hermes_root)
    finished_utc = run_s0.utc_now_iso()

    payload = {
        "stage": "S0_terminal_accounting_audit_supplement",
        "offline_spend_usd": 0.0,
        "real_billing_status": "N/A",
        "started_utc": started_utc,
        "finished_utc": finished_utc,
        "abi_check": {"rusage_info_v6_bytes": ctypes.sizeof(RusageInfoV6Exact), "mach_timebase_numer": TB_NUM, "mach_timebase_denom": TB_DEN},
        "randomized_arm_order": arm_ids,
        "containment_preflight": {
            "passed": preflight["passed"],
            "profile_sha256": preflight["profile_sha256"],
            "mock_server_offline_ast": preflight["mock_server_offline_ast"],
        },
        "stock_hermes_integrity": {
            "verified_untouched": stock_before["matches_pinned_sha"] and stock_before["clean_tree"] and stock_after["matches_pinned_sha"] and stock_after["clean_tree"],
            "head_sha": stock_after["head_sha"],
        },
        "protected_target_unchanged": pt_diff["unchanged"],
        "arms": arms_out,
        "blocked_egress_distortion_probe": egress_probe,
        "paired_comparisons": paired,
    }
    res_path = out_dir / "s0_terminal_supplement.json"
    res_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    # Copy sanitized synthetic validation JSON into output dir too if present
    xnu_val_src = Path(tempfile.gettempdir()) / "xnu_validation" / "xnu_validation_results.json"
    if xnu_val_src.exists():
        shutil.copy2(xnu_val_src, out_dir / "xnu_synthetic_validation.json")

    shutil.rmtree(run_scratch, ignore_errors=True)
    print(f"[S0-TERM] DONE -> {res_path}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
