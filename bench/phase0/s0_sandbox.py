#!/usr/bin/env python3
"""Unprivileged Stage S0 OS containment wrapper and macOS rusage/energy sampler.

Zero third-party dependencies (Python 3 stdlib + ctypes libSystem.B.dylib).
"""
from __future__ import annotations

import ctypes
import hashlib
import os
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

PROFILE_PATH = Path(__file__).resolve().parent / "s0_containment.sb"
SANDBOX_EXEC = "/usr/bin/sandbox-exec"
FAKE_SENTINEL_API_KEY = "sk-or-s0-mock-sentinel-0000000000000000"


# ---------------------------------------------------------------------------
# macOS proc_pid_rusage (RUSAGE_INFO_V6) unprivileged telemetry
# ---------------------------------------------------------------------------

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
        ("ri_reserved", ctypes.c_uint64 * 9),
    ]


class MachTimebaseInfo(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


_LIBSYSTEM: Any = None
_TIMEBASE_NS_PER_TICK: float = 1.0


def _init_libsystem() -> Any:
    global _LIBSYSTEM, _TIMEBASE_NS_PER_TICK
    if _LIBSYSTEM is not None:
        return _LIBSYSTEM
    if sys.platform != "darwin":
        return None
    lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    lib.proc_pid_rusage.restype = ctypes.c_int
    tb = MachTimebaseInfo()
    if lib.mach_timebase_info(ctypes.byref(tb)) == 0 and tb.denom:
        _TIMEBASE_NS_PER_TICK = float(tb.numer) / float(tb.denom)
    _LIBSYSTEM = lib
    return lib


def sample_pid_rusage(pid: int) -> dict[str, int] | None:
    lib = _init_libsystem()
    if lib is None:
        return None
    info = RusageInfoV6()
    rc = lib.proc_pid_rusage(int(pid), 6, ctypes.byref(info))
    if rc != 0:
        return None
    return {
        "user_ns": int(info.ri_user_time * _TIMEBASE_NS_PER_TICK),
        "system_ns": int(info.ri_system_time * _TIMEBASE_NS_PER_TICK),
        "child_user_ns": int(info.ri_child_user_time * _TIMEBASE_NS_PER_TICK),
        "child_system_ns": int(info.ri_child_system_time * _TIMEBASE_NS_PER_TICK),
        "resident_bytes": int(info.ri_resident_size),
        "phys_footprint_bytes": int(info.ri_phys_footprint),
        "max_phys_footprint_bytes": int(info.ri_lifetime_max_phys_footprint),
        "energy_nj": int(info.ri_energy_nj),
        "penergy_nj": int(info.ri_penergy_nj),
        "diskio_written_bytes": int(info.ri_diskio_byteswritten),
        "logical_writes_bytes": int(info.ri_logical_writes),
        "interrupt_wkups": int(info.ri_interrupt_wkups),
        "pkg_idle_wkups": int(info.ri_pkg_idle_wkups),
    }


def list_descendant_pids(
    root_pid: int,
    extra_match_substr: str | None = None,
    extra_pids: list[int] | None = None,
) -> list[int]:
    """Enumerate root_pid, extra_pids, all their descendants, and any process matching extra_match_substr."""
    try:
        out = subprocess.check_output(
            ["/bin/ps", "-axo", "pid=,ppid=,command="],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=2.0,
        )
    except Exception:
        base = [root_pid] if root_pid > 0 else []
        if extra_pids:
            base.extend(p for p in extra_pids if p > 0)
        return sorted(set(base))
    children_map: dict[int, list[int]] = {}
    matched: set[int] = set()
    alive: set[int] = set()
    for line in out.splitlines():
        parts = line.strip().split(None, 2)
        if len(parts) < 2:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
        except ValueError:
            continue
        cmd = parts[2] if len(parts) > 2 else ""
        alive.add(pid)
        children_map.setdefault(ppid, []).append(pid)
        if extra_match_substr and extra_match_substr in cmd:
            matched.add(pid)
    seen: set[int] = set()
    stack = [root_pid] if root_pid in alive else []
    if extra_pids:
        stack.extend(p for p in extra_pids if p in alive)
    stack.extend(matched)
    while stack:
        cur = stack.pop()
        if cur in seen or cur not in alive:
            continue
        seen.add(cur)
        for ch in children_map.get(cur, ()):
            if ch not in seen:
                stack.append(ch)
    return sorted(seen)


@dataclass
class ProcessTreeSampleSummary:
    wall_ms: float
    simultaneous_peak_rss_bytes: int
    simultaneous_peak_phys_footprint_bytes: int
    cpu_user_ms: float
    cpu_system_ms: float
    cpu_total_ms: float
    energy_joules: float | None
    energy_scope: str
    energy_status: str
    sample_coverage_pct: float
    samples_collected: int
    samples_attempted: int
    tracked_pids: list[int] = field(default_factory=list)
    sampler_overhead_cpu_ms: float = 0.0
    diskio_written_bytes: int = 0
    logical_writes_bytes: int = 0
    interrupt_wkups: int = 0


def sample_process_tree_until_exit(
    proc: subprocess.Popen[Any],
    *,
    poll_interval_s: float = 0.02,
    extra_match_substr: str | None = None,
    extra_pids: list[int] | None = None,
    timeout_s: float = 120.0,
) -> tuple[int, bytes, bytes, ProcessTreeSampleSummary]:
    """Run proc to completion while sampling simultaneous RSS, CPU, and energy via proc_pid_rusage v6."""
    t0 = time.monotonic_ns()
    sampler_cpu_t0 = time.process_time_ns()
    peak_rss = 0
    peak_phys = 0
    per_pid_max: dict[int, dict[str, int]] = {}
    samples_attempted = 0
    samples_collected = 0
    timed_out = False

    def _poll_once() -> None:
        nonlocal peak_rss, peak_phys, samples_attempted, samples_collected
        pids = list_descendant_pids(proc.pid, extra_match_substr=extra_match_substr, extra_pids=extra_pids)
        if not pids:
            return
        samples_attempted += 1
        sim_rss = 0
        sim_phys = 0
        any_ok = False
        for pid in pids:
            snap = sample_pid_rusage(pid)
            if snap is None:
                continue
            any_ok = True
            sim_rss += snap["resident_bytes"]
            sim_phys += snap["phys_footprint_bytes"]
            prev = per_pid_max.get(pid)
            if prev is None:
                per_pid_max[pid] = dict(snap)
            else:
                for k, v in snap.items():
                    if v > prev[k]:
                        prev[k] = v
        if any_ok:
            samples_collected += 1
            if sim_rss > peak_rss:
                peak_rss = sim_rss
            if sim_phys > peak_phys:
                peak_phys = sim_phys

    stop_sampling = threading.Event()

    def _sampler_loop() -> None:
        while not stop_sampling.is_set():
            _poll_once()
            stop_sampling.wait(poll_interval_s)

    sampler_thread = threading.Thread(target=_sampler_loop, daemon=True)
    sampler_thread.start()

    try:
        stdout_b, stderr_b = proc.communicate(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        timed_out = True
        proc.kill()
        stdout_b, stderr_b = proc.communicate()
    finally:
        stop_sampling.set()
        sampler_thread.join(timeout=1.0)
        _poll_once()

    wall_ms = (time.monotonic_ns() - t0) / 1e6
    sampler_cpu_ms = (time.process_time_ns() - sampler_cpu_t0) / 1e6

    # Aggregate final per-PID cumulative counters (CPU, energy, disk writes).
    # Note: ri_user_time/ri_system_time are per-process; if a short-lived child exited between
    # polls its CPU rolls into parent ri_child_user_time/ri_child_system_time.
    total_user_ns = 0
    total_sys_ns = 0
    total_energy_nj = 0
    total_disk_bytes = 0
    total_logical_writes = 0
    total_wkups = 0
    energy_observed = False

    for pid, m in per_pid_max.items():
        total_user_ns += m["user_ns"]
        total_sys_ns += m["system_ns"]
        total_energy_nj += m["energy_nj"]
        if m["energy_nj"] > 0:
            energy_observed = True
        total_disk_bytes += m["diskio_written_bytes"]
        total_logical_writes += m["logical_writes_bytes"]
        total_wkups += m["interrupt_wkups"]
        # Use lifetime max phys_footprint as lower bound for single-process peak if polling missed brief spike.
        if len(per_pid_max) == 1 and m["max_phys_footprint_bytes"] > peak_phys:
            peak_phys = m["max_phys_footprint_bytes"]

    # Include any reaped child CPU time recorded on the root process if child wasn't sampled directly.
    if len(per_pid_max) == 1 and proc.pid in per_pid_max:
        total_user_ns += per_pid_max[proc.pid]["child_user_ns"]
        total_sys_ns += per_pid_max[proc.pid]["child_system_ns"]

    coverage_pct = (100.0 * samples_collected / samples_attempted) if samples_attempted > 0 else 0.0
    if sys.platform == "darwin" and samples_collected > 0 and energy_observed:
        energy_j: float | None = round(total_energy_nj / 1e9, 6)
        energy_status = "measured"
        energy_scope = "process_rusage_v6_ri_energy_nj"
    else:
        energy_j = None
        energy_status = "unavailable"
        energy_scope = "process_rusage_v6_ri_energy_nj"

    summary = ProcessTreeSampleSummary(
        wall_ms=round(wall_ms, 3),
        simultaneous_peak_rss_bytes=peak_rss,
        simultaneous_peak_phys_footprint_bytes=peak_phys,
        cpu_user_ms=round(total_user_ns / 1e6, 3),
        cpu_system_ms=round(total_sys_ns / 1e6, 3),
        cpu_total_ms=round((total_user_ns + total_sys_ns) / 1e6, 3),
        energy_joules=energy_j,
        energy_scope=energy_scope,
        energy_status=energy_status,
        sample_coverage_pct=round(coverage_pct, 2),
        samples_collected=samples_collected,
        samples_attempted=samples_attempted,
        tracked_pids=sorted(per_pid_max.keys()),
        sampler_overhead_cpu_ms=round(sampler_cpu_ms, 3),
        diskio_written_bytes=total_disk_bytes,
        logical_writes_bytes=total_logical_writes,
        interrupt_wkups=total_wkups,
    )
    rc = -9 if timed_out else proc.returncode
    return rc, stdout_b, stderr_b, summary


# ---------------------------------------------------------------------------
# Sandboxed environment + Seatbelt command builder
# ---------------------------------------------------------------------------

def allocate_unbound_loopback_port() -> int:
    """Verify and return a currently unbound ephemeral loopback TCP port."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _is_real_node_executable(path: Path) -> Path | None:
    """Return resolved Path iff `path` resolves to an actual executable named `node` (not a shim launcher like `mise`)."""
    try:
        resolved = path.resolve(strict=True)
    except OSError:
        return None
    if resolved.name != "node" or not resolved.is_file() or not os.access(resolved, os.X_OK):
        return None
    return resolved


def resolve_real_node_dir(real_home: Path | None = None) -> str | None:
    """Find a directory containing a real `node` binary under scrubbed, non-interactive environments."""
    home = (real_home or Path.home()).resolve()
    candidates: list[Path] = []
    which_node = shutil.which("node")
    if which_node:
        candidates.append(Path(which_node))

    for glob_root, pattern in (
        (home / ".local" / "share" / "mise" / "installs" / "node", "*/bin/node"),
        (home / ".hermes" / "tools", "node-*/bin/node"),
        (home / ".nvm" / "versions" / "node", "*/bin/node"),
    ):
        if glob_root.is_dir():
            candidates.extend(sorted(glob_root.glob(pattern), reverse=True))

    candidates.extend([
        Path("/opt/homebrew/opt/node/bin/node"),
        Path("/opt/homebrew/bin/node"),
        Path("/usr/local/bin/node"),
    ])

    for cand in candidates:
        real_node = _is_real_node_executable(cand)
        if real_node is not None:
            return str(real_node.parent)
    return None


def build_scrubbed_env(
    *,
    scratch_root: Path,
    sink_port: int,
    extra_env: dict[str, str] | None = None,
    include_proxy_sink: bool = True,
) -> dict[str, str]:
    """Create a credential-free isolated environment with clean HOME/HERMES_HOME/XDG/TMPDIR."""
    scratch_real = scratch_root.resolve()
    home_dir = scratch_real / "home"
    hermes_home = scratch_real / "hh"
    xdg_config = scratch_real / "xdg_config"
    xdg_data = scratch_real / "xdg_data"
    xdg_cache = scratch_real / "xdg_cache"
    xdg_state = scratch_real / "xdg_state"
    tmp_dir = scratch_real / "tmp"
    for d in (home_dir, hermes_home, xdg_config, xdg_data, xdg_cache, xdg_state, tmp_dir):
        d.mkdir(parents=True, exist_ok=True)

    real_home = Path.home().resolve()
    safe_path_parts = [
        str(real_home / ".hermes" / "hermes-agent" / ".hermes" / "bin"),
        str(real_home / ".local" / "bin"),
        str(real_home / ".opencode" / "bin"),
    ]
    real_node_dir = resolve_real_node_dir(real_home)
    if real_node_dir:
        safe_path_parts.append(real_node_dir)
    safe_path_parts.extend([
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ])
    env: dict[str, str] = {
        "PATH": ":".join(safe_path_parts),
        "LANG": "en_US.UTF-8",
        "LC_ALL": "en_US.UTF-8",
        "TERM": "dumb",
        "HOME": str(home_dir),
        "HERMES_HOME": str(hermes_home),
        "XDG_CONFIG_HOME": str(xdg_config),
        "XDG_DATA_HOME": str(xdg_data),
        "XDG_CACHE_HOME": str(xdg_cache),
        "XDG_STATE_HOME": str(xdg_state),
        "TMPDIR": str(tmp_dir),
        "PYTHONNOUSERSITE": "1",
        "NO_COLOR": "1",
    }
    if include_proxy_sink:
        sink_url = f"http://127.0.0.1:{sink_port}"
        env["HTTP_PROXY"] = sink_url
        env["HTTPS_PROXY"] = sink_url
        env["ALL_PROXY"] = sink_url
        env["http_proxy"] = sink_url
        env["https_proxy"] = sink_url
        env["NO_PROXY"] = "127.0.0.1,localhost"
        env["no_proxy"] = "127.0.0.1,localhost"
    if extra_env:
        env.update(extra_env)
    return env


def build_sandbox_cmd(
    command: list[str],
    *,
    scratch_dir: Path,
    mock_port: int,
    sink_port: int,
    sentinel_cred_dir: Path,
    internal_port: int = 0,
    profile_path: Path = PROFILE_PATH,
) -> list[str]:
    if not Path(SANDBOX_EXEC).exists():
        raise RuntimeError(f"Unprivileged OS containment binary missing: {SANDBOX_EXEC}")
    real_home = str(Path.home().resolve())
    real_scratch = str(scratch_dir.resolve())
    real_sentinel = str(sentinel_cred_dir.resolve())
    return [
        SANDBOX_EXEC,
        "-f",
        str(profile_path.resolve()),
        "-D",
        f"SCRATCH_DIR={real_scratch}",
        "-D",
        f"REAL_HOME={real_home}",
        "-D",
        f"SENTINEL_CRED_DIR={real_sentinel}",
        "-D",
        f"MOCK_PORT={int(mock_port)}",
        "-D",
        f"SINK_PORT={int(sink_port)}",
        "-D",
        f"INTERNAL_PORT={int(internal_port)}",
        "--",
        *command,
    ]


# ---------------------------------------------------------------------------
# Directory tree inventory & SHA-256 hashing for protected-target verification
# ---------------------------------------------------------------------------

def snapshot_directory_tree(root: Path) -> dict[str, Any]:
    """Return deterministic file inventory and aggregate SHA-256 digest of a directory tree."""
    root = root.resolve()
    entries: list[dict[str, Any]] = []
    tree_hasher = hashlib.sha256()
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        filenames.sort()
        rel_dir = os.path.relpath(dirpath, root)
        for d in dirnames:
            rel = os.path.normpath(os.path.join(rel_dir, d))
            tree_hasher.update(f"D:{rel}\n".encode("utf-8"))
            entries.append({"type": "dir", "path": rel})
        for fn in filenames:
            full = Path(dirpath) / fn
            rel = os.path.normpath(os.path.join(rel_dir, fn))
            st = full.lstat()
            if full.is_symlink():
                target = os.readlink(full)
                digest = hashlib.sha256(target.encode("utf-8")).hexdigest()
                entries.append({"type": "symlink", "path": rel, "size": len(target), "sha256": digest})
                tree_hasher.update(f"L:{rel}:{digest}\n".encode("utf-8"))
            else:
                h = hashlib.sha256()
                with full.open("rb") as fh:
                    while True:
                        chunk = fh.read(65536)
                        if not chunk:
                            break
                        h.update(chunk)
                digest = h.hexdigest()
                entries.append({"type": "file", "path": rel, "size": st.st_size, "sha256": digest})
                tree_hasher.update(f"F:{rel}:{st.st_size}:{digest}\n".encode("utf-8"))
    return {
        "file_count": sum(1 for e in entries if e["type"] == "file"),
        "dir_count": sum(1 for e in entries if e["type"] == "dir"),
        "total_bytes": sum(int(e.get("size", 0)) for e in entries if e["type"] == "file"),
        "tree_sha256": tree_hasher.hexdigest(),
        "entries": entries,
    }


def diff_directory_snapshots(before: dict[str, Any], after: dict[str, Any]) -> dict[str, Any]:
    b_map = {e["path"]: e for e in before["entries"]}
    a_map = {e["path"]: e for e in after["entries"]}
    added = sorted(set(a_map) - set(b_map))
    removed = sorted(set(b_map) - set(a_map))
    modified = sorted(p for p in (set(a_map) & set(b_map)) if a_map[p] != b_map[p])
    return {
        "unchanged": (before["tree_sha256"] == after["tree_sha256"]) and not added and not removed and not modified,
        "before_sha256": before["tree_sha256"],
        "after_sha256": after["tree_sha256"],
        "added": added,
        "removed": removed,
        "modified": modified,
    }


def measure_scratch_writes(root: Path) -> dict[str, int]:
    """Count files and total bytes present under an isolated scratch directory."""
    file_count = 0
    total_bytes = 0
    if not root.exists():
        return {"file_count": 0, "total_bytes": 0}
    for dirpath, _dirnames, filenames in os.walk(root):
        for fn in filenames:
            full = Path(dirpath) / fn
            try:
                st = full.lstat()
                if not full.is_symlink():
                    file_count += 1
                    total_bytes += st.st_size
            except OSError:
                pass
    return {"file_count": file_count, "total_bytes": total_bytes}


def terminate_pids_matching(substr: str, grace_s: float = 2.0) -> list[int]:
    """Cleanly stop any detached in-sandbox daemon belonging solely to a scratch run."""
    pids = list_descendant_pids(-1, extra_match_substr=substr)
    if not pids:
        return []
    for pid in pids:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    deadline = time.monotonic() + grace_s
    while time.monotonic() < deadline:
        remaining = list_descendant_pids(-1, extra_match_substr=substr)
        if not remaining:
            return pids
        time.sleep(0.1)
    for pid in list_descendant_pids(-1, extra_match_substr=substr):
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
    return pids
