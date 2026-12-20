#!/usr/bin/env python3
"""Minimal event-driven XNU terminal resource accounting for macOS Phase 0 benchmarks.

Design invariants:
  - Zero /bin/ps subprocesses; pure libSystem ctypes + kqueue EVFILT_PROC (NOTE_EXIT | NOTE_FORK).
  - Pre-launch monotonic timestamp (before subprocess.Popen) to immediate waitid(WNOWAIT) zombie exit.
  - Terminal proc_pid_rusage(RUSAGE_INFO_V6) read on unreaped zombie BEFORE os.wait4() reaps it.
  - Strict (pid, ri_proc_start_abstime) identity keying to prevent PID-reuse conflation.
  - Strict separation of optional external daemon (daemon_pid) from client process tree:
    daemon_pid is NEVER added to kqueue child tracking or child snapshots.
  - Independent validity status reported for timing, CPU, energy, memory, and I/O.
  - Unsupported quantities (e.g., missed short-lived child energy or child disk writes, or
    unsampled simultaneous multi-process peaks) remain explicitly unknown / lower-bounded rather
    than inferred from unrelated counters.
"""
from __future__ import annotations

import ctypes
import os
import select
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any


# Exact macOS 27.3 <sys/resource.h> struct rusage_info_v6 (464 bytes)
class RusageInfoV6(ctypes.Structure):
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


assert ctypes.sizeof(RusageInfoV6) == 464, f"RusageInfoV6 ABI mismatch: {ctypes.sizeof(RusageInfoV6)}"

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
if _LIB.mach_timebase_info(ctypes.byref(_TB)) != 0 or _TB.denom == 0:
    raise RuntimeError("mach_timebase_info failed")

TB_NUMER = int(_TB.numer)
TB_DENOM = int(_TB.denom)

P_PID = 1
WEXITED = 0x00000004
WNOWAIT = 0x00000020
RUSAGE_INFO_V6 = 6


def ticks_to_ns(ticks: int) -> int:
    """Exact integer Mach absolute-time tick conversion to nanoseconds."""
    return (int(ticks) * TB_NUMER) // TB_DENOM


def read_rusage_v6(pid: int) -> dict[str, int] | None:
    """Read XNU proc_pid_rusage(RUSAGE_INFO_V6) for a live or unreaped zombie PID."""
    info = RusageInfoV6()
    if _LIB.proc_pid_rusage(int(pid), RUSAGE_INFO_V6, ctypes.byref(info)) != 0:
        return None
    life_ns: int | None = None
    if info.ri_proc_exit_abstime > 0 and info.ri_proc_exit_abstime >= info.ri_proc_start_abstime:
        life_ns = ticks_to_ns(info.ri_proc_exit_abstime - info.ri_proc_start_abstime)
    return {
        "pid": int(pid),
        "start_abstime": int(info.ri_proc_start_abstime),
        "exit_abstime": int(info.ri_proc_exit_abstime),
        "kernel_life_ns": life_ns if life_ns is not None else -1,
        "user_ns": ticks_to_ns(info.ri_user_time),
        "system_ns": ticks_to_ns(info.ri_system_time),
        "child_user_ns": ticks_to_ns(info.ri_child_user_time),
        "child_system_ns": ticks_to_ns(info.ri_child_system_time),
        "child_elapsed_ns": ticks_to_ns(info.ri_child_elapsed_abstime),
        "resident_bytes": int(info.ri_resident_size),
        "phys_footprint_bytes": int(info.ri_phys_footprint),
        "max_phys_footprint_bytes": int(info.ri_lifetime_max_phys_footprint),
        "energy_nj": int(info.ri_energy_nj),
        "penergy_nj": int(info.ri_penergy_nj),
        "diskio_read_bytes": int(info.ri_diskio_bytesread),
        "diskio_written_bytes": int(info.ri_diskio_byteswritten),
        "logical_writes_bytes": int(info.ri_logical_writes),
    }


def list_child_pids(pid: int) -> list[int]:
    """Enumerate direct children of pid via in-process libproc syscall (no subprocess fork)."""
    cap = 64
    while True:
        buf = (ctypes.c_int * cap)()
        n = _LIB.proc_listchildpids(int(pid), buf, ctypes.sizeof(buf))
        if n <= 0:
            return []
        if n < cap or cap >= 1024:
            return [int(buf[i]) for i in range(min(n, cap)) if buf[i] > 0]
        cap *= 2


def wait_until_zombie(pid: int) -> None:
    """Block event-driven until pid exits, leaving it as an unreaped zombie (WNOWAIT)."""
    siginfo = ctypes.create_string_buffer(256)
    while True:
        rc = _LIB.waitid(P_PID, int(pid), siginfo, WEXITED | WNOWAIT)
        if rc == 0:
            return
        err = ctypes.get_errno()
        if err == 4:  # EINTR
            continue
        raise OSError(err, f"waitid(P_PID, {pid}, WEXITED|WNOWAIT) failed")


@dataclass
class RunResult:
    exit_code: int
    stdout: bytes
    stderr: bytes
    metrics: dict[str, Any]


def run_measured_process(
    cmd: list[str],
    *,
    env: dict[str, str] | None = None,
    cwd: Path | str | None = None,
    daemon_pid: int | None = None,
    timeout_s: float = 60.0,
) -> RunResult:
    """Execute cmd and collect event-driven XNU terminal accounting with independent metric validity.

    If daemon_pid is given, daemon resource deltas are computed strictly from pre-launch and
    post-exit snapshots (verified by start_abstime), and daemon_pid is never tracked as a child.
    """
    raise RuntimeError("DISABLED: independent review found accounting and lifecycle defects; do not use for benchmarks")
    daemon_before = read_rusage_v6(daemon_pid) if daemon_pid is not None else None
    if daemon_pid is not None and daemon_before is None:
        raise RuntimeError(f"daemon_pid {daemon_pid} not readable before trial")

    kq = select.kqueue()
    harness_cpu_t0 = time.process_time_ns()
    t_pre_launch = time.monotonic_ns()
    proc = subprocess.Popen(
        cmd,
        env=env,
        cwd=str(cwd) if cwd is not None else None,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    t_post_launch = time.monotonic_ns()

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

    # Tracked active PIDs strictly within proc's own tree (never includes daemon_pid)
    watched_tree: set[int] = set()
    # Monotonic max per descendant keyed by (pid, start_abstime)
    descendant_snaps: dict[tuple[int, int], dict[str, int]] = {}
    fork_events = 0
    sim_samples = 0
    sim_peak_rss = 0
    sim_peak_phys = 0
    daemon_peak_rss_obs = daemon_before["resident_bytes"] if daemon_before else 0
    daemon_peak_phys_obs = daemon_before["phys_footprint_bytes"] if daemon_before else 0
    timed_out = False

    def _watch_tree_pid(pid: int) -> bool:
        if pid == daemon_pid or pid in watched_tree:
            return False
        try:
            ev = select.kevent(
                pid,
                filter=select.KQ_FILTER_PROC,
                flags=select.KQ_EV_ADD | select.KQ_EV_ENABLE,
                fflags=select.KQ_NOTE_EXIT | select.KQ_NOTE_FORK,
            )
            kq.control([ev], 0, 0)
            watched_tree.add(pid)
            return True
        except OSError:
            return False

    def _record_descendant(pid: int) -> dict[str, int] | None:
        if pid == proc.pid or pid == daemon_pid:
            return None
        snap = read_rusage_v6(pid)
        if snap is None:
            return None
        key = (pid, snap["start_abstime"])
        prev = descendant_snaps.get(key)
        if prev is None:
            descendant_snaps[key] = dict(snap)
        else:
            for k, v in snap.items():
                if k not in ("pid", "start_abstime", "exit_abstime", "kernel_life_ns") and v > prev[k]:
                    prev[k] = v
        return snap

    def _discover_descendants(parent_pid: int) -> None:
        queue = [parent_pid]
        seen = {parent_pid}
        while queue:
            cur = queue.pop(0)
            for ch in list_child_pids(cur):
                if ch in seen or ch == proc.pid or ch == daemon_pid:
                    continue
                seen.add(ch)
                _watch_tree_pid(ch)
                _record_descendant(ch)
                queue.append(ch)

    def _sample_simultaneous_now() -> None:
        nonlocal sim_samples, sim_peak_rss, sim_peak_phys, daemon_peak_rss_obs, daemon_peak_phys_obs
        rss_sum = 0
        phys_sum = 0
        root_alive = False
        for pid in list(watched_tree):
            snap = read_rusage_v6(pid)
            if snap is None:
                continue
            if pid == proc.pid:
                # Ignore zombie state (phys_footprint==0 and exit_abstime>0) for simultaneous live sum
                if snap["exit_abstime"] > 0:
                    continue
                root_alive = True
            else:
                key = (pid, snap["start_abstime"])
                prev = descendant_snaps.get(key)
                if prev is None:
                    descendant_snaps[key] = dict(snap)
                else:
                    for k, v in snap.items():
                        if k not in ("pid", "start_abstime", "exit_abstime", "kernel_life_ns") and v > prev[k]:
                            prev[k] = v
            rss_sum += snap["resident_bytes"]
            phys_sum += snap["phys_footprint_bytes"]

        if not root_alive:
            return

        if daemon_pid is not None:
            ds = read_rusage_v6(daemon_pid)
            if ds is None or (daemon_before and ds["start_abstime"] != daemon_before["start_abstime"]):
                return
            rss_sum += ds["resident_bytes"]
            phys_sum += ds["phys_footprint_bytes"]
            if ds["resident_bytes"] > daemon_peak_rss_obs:
                daemon_peak_rss_obs = ds["resident_bytes"]
            if ds["phys_footprint_bytes"] > daemon_peak_phys_obs:
                daemon_peak_phys_obs = ds["phys_footprint_bytes"]

        sim_samples += 1
        if rss_sum > sim_peak_rss:
            sim_peak_rss = rss_sum
        if phys_sum > sim_peak_phys:
            sim_peak_phys = phys_sum

    root_registered = _watch_tree_pid(proc.pid)
    # Capture one initial simultaneous observation when a daemon is co-resident
    if daemon_pid is not None and root_registered:
        _sample_simultaneous_now()

    deadline = time.monotonic() + timeout_s
    if root_registered:
        root_exited = False
        while not root_exited:
            rem = deadline - time.monotonic()
            if rem <= 0:
                timed_out = True
                proc.kill()
                break
            has_live_descendants = any(p != proc.pid for p in watched_tree)
            if has_live_descendants:
                wait_slice = min(0.005, rem)
            elif daemon_pid is not None:
                wait_slice = min(0.025, rem)
            else:
                wait_slice = min(0.25, rem)
            evs = kq.control(None, 32, wait_slice)
            if not evs:
                if has_live_descendants or daemon_pid is not None:
                    _sample_simultaneous_now()
                continue
            for e in evs:
                pid = int(e.ident)
                if e.fflags & select.KQ_NOTE_FORK:
                    fork_events += 1
                    _discover_descendants(pid)
                    _sample_simultaneous_now()
                if e.fflags & select.KQ_NOTE_EXIT:
                    if pid == proc.pid:
                        root_exited = True
                    else:
                        _record_descendant(pid)
                        watched_tree.discard(pid)

    # Event-driven exact exit barrier without reaping
    wait_until_zombie(proc.pid)
    t_zombie_exit = time.monotonic_ns()

    # Terminal kernel accounting BEFORE reap
    z = read_rusage_v6(proc.pid)
    daemon_after = read_rusage_v6(daemon_pid) if daemon_pid is not None else None
    _, status, w4 = os.wait4(proc.pid, 0)
    rc = -9 if timed_out else os.waitstatus_to_exitcode(status)

    kq.close()
    t_out.join(timeout=5.0)
    t_err.join(timeout=5.0)
    harness_cpu_ms = (time.process_time_ns() - harness_cpu_t0) / 1e6

    # Validate daemon identity unchanged
    daemon_identity_ok = True
    if daemon_pid is not None:
        if daemon_after is None or daemon_before is None or daemon_after["start_abstime"] != daemon_before["start_abstime"]:
            daemon_identity_ok = False

    # 1. TIMING
    wall_incl_launch_ms = (t_zombie_exit - t_pre_launch) / 1e6
    wall_excl_launch_ms = (t_zombie_exit - t_post_launch) / 1e6
    launch_popen_ms = (t_post_launch - t_pre_launch) / 1e6
    kernel_life_ms = (z["kernel_life_ns"] / 1e6) if (z and z["kernel_life_ns"] >= 0) else None
    timing_validity = "invalid_timeout" if timed_out else ("exact_pre_launch_to_zombie" if z is not None else "partial_missing_zombie_rusage")

    # 2. CPU (transparently separating v6 self, v6 child, wait4, and daemon delta)
    root_self_user_ns = z["user_ns"] if z else 0
    root_self_sys_ns = z["system_ns"] if z else 0
    root_child_user_ns = z["child_user_ns"] if z else 0
    root_child_sys_ns = z["child_system_ns"] if z else 0
    root_self_cpu_ms = (root_self_user_ns + root_self_sys_ns) / 1e6
    root_child_cpu_ms = (root_child_user_ns + root_child_sys_ns) / 1e6
    root_tree_v6_ms = root_self_cpu_ms + root_child_cpu_ms
    root_tree_wait4_user_ms = w4.ru_utime * 1000.0
    root_tree_wait4_sys_ms = w4.ru_stime * 1000.0
    root_tree_wait4_ms = root_tree_wait4_user_ms + root_tree_wait4_sys_ms
    v6_vs_wait4_diff_ms = root_tree_wait4_ms - root_tree_v6_ms

    d_self_cpu_ms = 0.0
    d_child_cpu_ms = 0.0
    d_energy_nj = 0
    d_logical_writes = 0
    d_diskio_written = 0
    if daemon_before and daemon_after and daemon_identity_ok:
        d_self_cpu_ms = (
            max(0, daemon_after["user_ns"] - daemon_before["user_ns"])
            + max(0, daemon_after["system_ns"] - daemon_before["system_ns"])
        ) / 1e6
        d_child_cpu_ms = (
            max(0, daemon_after["child_user_ns"] - daemon_before["child_user_ns"])
            + max(0, daemon_after["child_system_ns"] - daemon_before["child_system_ns"])
        ) / 1e6
        d_energy_nj = max(0, daemon_after["energy_nj"] - daemon_before["energy_nj"])
        d_logical_writes = max(0, daemon_after["logical_writes_bytes"] - daemon_before["logical_writes_bytes"])
        d_diskio_written = max(0, daemon_after["diskio_written_bytes"] - daemon_before["diskio_written_bytes"])
        if daemon_after["resident_bytes"] > daemon_peak_rss_obs:
            daemon_peak_rss_obs = daemon_after["resident_bytes"]
        if daemon_after["phys_footprint_bytes"] > daemon_peak_phys_obs:
            daemon_peak_phys_obs = daemon_after["phys_footprint_bytes"]

    daemon_total_cpu_ms = d_self_cpu_ms + d_child_cpu_ms
    total_cpu_wait4_plus_daemon_ms = root_tree_wait4_ms + daemon_total_cpu_ms
    total_cpu_v6_plus_daemon_ms = root_tree_v6_ms + daemon_total_cpu_ms

    has_children = (root_child_cpu_ms > 0.0) or (d_child_cpu_ms > 0.0) or (fork_events > 0) or (len(descendant_snaps) > 0)
    if not daemon_identity_ok or z is None:
        cpu_validity = "invalid_missing_terminal_or_daemon_identity"
    elif abs(v6_vs_wait4_diff_ms) <= max(2.0, 0.02 * max(root_tree_wait4_ms, 1.0)):
        cpu_validity = "validated_v6_wait4_consistent"
    else:
        cpu_validity = "wait4_v6_discrepancy_flagged"

    # 3. ENERGY (never claim CPU capture % as energy completeness!)
    root_self_energy_j = (z["energy_nj"] / 1e9) if z else None
    root_self_penergy_j = (z["penergy_nj"] / 1e9) if z else None
    daemon_delta_energy_j = (d_energy_nj / 1e9) if (daemon_pid is not None and daemon_identity_ok) else (0.0 if daemon_pid is None else None)
    descendant_sampled_energy_j = sum(m["energy_nj"] for m in descendant_snaps.values()) / 1e9

    if z is None or not daemon_identity_ok:
        energy_validity = "unknown_missing_terminal_or_daemon"
        exact_tree_energy_j: float | None = None
        lower_bound_energy_j: float | None = None
    elif not has_children:
        energy_validity = "exact_terminal_no_children"
        exact_tree_energy_j = round((z["energy_nj"] + d_energy_nj) / 1e9, 6)
        lower_bound_energy_j = exact_tree_energy_j
    else:
        energy_validity = "lower_bound_only_child_energy_unbounded"
        exact_tree_energy_j = None  # Explicitly unknown: XNU rusage_info_v6 lacks ri_child_energy_nj
        lower_bound_energy_j = round(((z["energy_nj"] + d_energy_nj) / 1e9) + descendant_sampled_energy_j, 6)

    # 4. MEMORY (strictly separate exact single-process peaks vs genuinely simultaneous multi-process observations)
    root_wait4_maxrss_b = int(w4.ru_maxrss)
    root_max_phys_b = z["max_phys_footprint_bytes"] if z else None
    is_multi_process = (daemon_pid is not None) or has_children

    if z is None or not daemon_identity_ok:
        memory_validity = "unknown_missing_terminal_or_daemon"
        sim_rss_out: int | None = None
        sim_phys_out: int | None = None
    elif not is_multi_process:
        memory_validity = "exact_single_process_peaks"
        sim_rss_out = root_wait4_maxrss_b
        sim_phys_out = root_max_phys_b
    elif sim_samples > 0:
        memory_validity = "sampled_simultaneous_lower_bound_plus_exact_root_peaks"
        sim_rss_out = sim_peak_rss
        sim_phys_out = sim_peak_phys
    else:
        memory_validity = "simultaneous_unknown_root_peaks_only"
        sim_rss_out = None
        sim_phys_out = None

    # 5. I/O (XNU ri_logical_writes and ri_diskio_byteswritten are self-only, excluding reaped children)
    root_logical_writes_b = z["logical_writes_bytes"] if z else None
    root_diskio_written_b = z["diskio_written_bytes"] if z else None
    descendant_sampled_logical_b = sum(m["logical_writes_bytes"] for m in descendant_snaps.values())
    descendant_sampled_diskio_b = sum(m["diskio_written_bytes"] for m in descendant_snaps.values())

    if z is None or not daemon_identity_ok:
        io_validity = "unknown_missing_terminal_or_daemon"
        exact_logical_writes_b: int | None = None
        exact_diskio_written_b: int | None = None
        lower_bound_logical_writes_b: int | None = None
        lower_bound_diskio_written_b: int | None = None
    elif not has_children:
        io_validity = "exact_kernel_writes_no_children"
        exact_logical_writes_b = z["logical_writes_bytes"] + d_logical_writes
        exact_diskio_written_b = z["diskio_written_bytes"] + d_diskio_written
        lower_bound_logical_writes_b = exact_logical_writes_b
        lower_bound_diskio_written_b = exact_diskio_written_b
    else:
        io_validity = "lower_bound_only_child_io_excluded_by_xnu"
        exact_logical_writes_b = None  # Explicitly unknown: XNU does not roll up child writes
        exact_diskio_written_b = None
        lower_bound_logical_writes_b = z["logical_writes_bytes"] + d_logical_writes + descendant_sampled_logical_b
        lower_bound_diskio_written_b = z["diskio_written_bytes"] + d_diskio_written + descendant_sampled_diskio_b

    metrics: dict[str, Any] = {
        "validity": {
            "timing": timing_validity,
            "cpu": cpu_validity,
            "energy": energy_validity,
            "memory": memory_validity,
            "io": io_validity,
        },
        "timing_ms": {
            "wall_incl_launch_ms": round(wall_incl_launch_ms, 3),
            "wall_excl_launch_ms": round(wall_excl_launch_ms, 3),
            "launch_popen_ms": round(launch_popen_ms, 3),
            "kernel_life_ms": round(kernel_life_ms, 3) if kernel_life_ms is not None else None,
        },
        "cpu_ms": {
            "total_wait4_plus_daemon_ms": round(total_cpu_wait4_plus_daemon_ms, 3),
            "total_v6_plus_daemon_ms": round(total_cpu_v6_plus_daemon_ms, 3),
            "root_wait4_tree_ms": round(root_tree_wait4_ms, 3),
            "root_wait4_user_ms": round(root_tree_wait4_user_ms, 3),
            "root_wait4_system_ms": round(root_tree_wait4_sys_ms, 3),
            "root_v6_self_ms": round(root_self_cpu_ms, 3),
            "root_v6_child_ms": round(root_child_cpu_ms, 3),
            "wait4_minus_v6_ms": round(v6_vs_wait4_diff_ms, 3),
            "daemon_delta_self_ms": round(d_self_cpu_ms, 3),
            "daemon_delta_child_ms": round(d_child_cpu_ms, 3),
        },
        "energy_j": {
            "exact_tree_j": exact_tree_energy_j,
            "lower_bound_j": lower_bound_energy_j,
            "root_self_j": round(root_self_energy_j, 6) if root_self_energy_j is not None else None,
            "root_self_penergy_j": round(root_self_penergy_j, 6) if root_self_penergy_j is not None else None,
            "daemon_delta_j": round(daemon_delta_energy_j, 6) if daemon_delta_energy_j is not None else None,
            "descendant_sampled_j": round(descendant_sampled_energy_j, 6),
        },
        "memory_bytes": {
            "simultaneous_peak_rss": sim_rss_out,
            "simultaneous_peak_phys_footprint": sim_phys_out,
            "simultaneous_samples_count": sim_samples,
            "root_wait4_maxrss": root_wait4_maxrss_b,
            "root_lifetime_max_phys_footprint": root_max_phys_b,
            "daemon_peak_rss_observed": daemon_peak_rss_obs if daemon_pid is not None else None,
            "daemon_peak_phys_observed": daemon_peak_phys_obs if daemon_pid is not None else None,
        },
        "io_bytes": {
            "exact_logical_writes": exact_logical_writes_b,
            "exact_diskio_written": exact_diskio_written_b,
            "lower_bound_logical_writes": lower_bound_logical_writes_b,
            "lower_bound_diskio_written": lower_bound_diskio_written_b,
            "root_logical_writes": root_logical_writes_b,
            "root_diskio_written": root_diskio_written_b,
            "daemon_delta_logical_writes": d_logical_writes if daemon_pid is not None else None,
            "daemon_delta_diskio_written": d_diskio_written if daemon_pid is not None else None,
            "descendant_sampled_logical_writes": descendant_sampled_logical_b,
            "descendant_sampled_diskio_written": descendant_sampled_diskio_b,
        },
        "process_tree": {
            "has_children": has_children,
            "fork_events_observed": fork_events,
            "descendants_sampled_count": len(descendant_snaps),
            "daemon_attached": daemon_pid is not None,
            "daemon_identity_ok": daemon_identity_ok,
            "harness_cpu_overhead_ms": round(harness_cpu_ms, 3),
        },
    }
    return RunResult(exit_code=rc, stdout=b"".join(out_chunks), stderr=b"".join(err_chunks), metrics=metrics)
