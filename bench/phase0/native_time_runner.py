#!/usr/bin/env python3
"""Native-utility S0 measurement runner (/usr/bin/time -p -o + monotonic wall clock).

Admitted metrics ONLY:
  1. Controller monotonic wall time (wall_ms): time.monotonic_ns() around
     subprocess.Popen -> communicate() for sandbox-exec -> /usr/bin/time -> cmd.
  2. Client + reaped-descendant CPU time (cpu_user_ms, cpu_sys_ms, cpu_total_ms):
     parsed from `/usr/bin/time -p -o <file>` inside Seatbelt containment.
     macOS `/usr/bin/time -p` truncates (floors) to centiseconds: one-sided
     quantization error [0, +10) ms per field, [0, +20) ms on user + sys
     (up to 40 ms two-arm worst-case band).

Explicit exclusions (never conflated or imputed as 0):
  - Unreaped / orphaned / detached descendants that outlive the client process.
  - External daemon CPU (e.g. Hermes gateway in H0-CLI, H-Stock, H-Prod); for
    daemon-backed arms, CPU is labeled `cli_client_only_excludes_daemon` and is
    excluded from total-arm CPU comparisons.
  - Simultaneous multi-process peak RSS, client energy (J), and cumulative disk I/O
    are DEFERRED (not admitted by this runner).

Strictly offline ($0.00), unchanged s0_containment.sb, zero sudo, zero third-party deps.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))

import run_s0
import test_s0_containment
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

TIME_BIN = "/usr/bin/time"
# macOS /usr/bin/time -p truncates (floors) to 0.01 s (10 ms) per field.
TIME_QUANTIZATION_MODE = "floor_centisecond"
TIME_QUANTIZATION_FIELD_MS = 10.0
TIME_QUANTIZATION_TOTAL_MS = 20.0
# Safely above the 40 ms two-arm worst-case truncation band.
MATERIALITY_MIN_ABS_MS = 50.0
MATERIALITY_MIN_LOG_RATIO = math.log(1.10)  # symmetric >=10% ratio change

DAEMON_BACKED_ARMS = frozenset({"H0-CLI", "H-Stock", "H-Prod"})
ALL_S0_ARMS = (
    "CR-0",
    "H0-Py",
    "H0-CLI",
    "H-Stock",
    "H-Prod",
    "Ref-Pi",
    "Ref-Pi-Tools",
    "Ref-OC",
    "Ref-Codex",
)

SYNTH_C_SOURCE = r"""
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static uint64_t thread_cpu_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts) != 0) return 0;
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static uint64_t burn_cpu_ms(uint64_t target_ms) {
    uint64_t start = thread_cpu_ns();
    uint64_t target_ns = target_ms * 1000000ULL;
    volatile uint64_t acc = 1;
    while (thread_cpu_ns() - start < target_ns) {
        for (int i = 0; i < 4096; i++) {
            acc = acc * 6364136223846793005ULL + 1442695040888963407ULL;
        }
    }
    return thread_cpu_ns() - start;
}

static void print_rusage_json(const char *mode, uint64_t burned_ns) {
    struct rusage self_ru, child_ru;
    memset(&self_ru, 0, sizeof(self_ru));
    memset(&child_ru, 0, sizeof(child_ru));
    getrusage(RUSAGE_SELF, &self_ru);
    getrusage(RUSAGE_CHILDREN, &child_ru);
    double su = self_ru.ru_utime.tv_sec * 1000.0 + self_ru.ru_utime.tv_usec / 1000.0;
    double ss = self_ru.ru_stime.tv_sec * 1000.0 + self_ru.ru_stime.tv_usec / 1000.0;
    double cu = child_ru.ru_utime.tv_sec * 1000.0 + child_ru.ru_utime.tv_usec / 1000.0;
    double cs = child_ru.ru_stime.tv_sec * 1000.0 + child_ru.ru_stime.tv_usec / 1000.0;
    printf("{\"mode\":\"%s\",\"burned_ms\":%.3f,\"self_user_ms\":%.3f,\"self_sys_ms\":%.3f,"
           "\"child_user_ms\":%.3f,\"child_sys_ms\":%.3f,\"total_rusage_ms\":%.3f}\n",
           mode, burned_ns / 1e6, su, ss, cu, cs, su + ss + cu + cs);
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    if (strcmp(argv[1], "burn") == 0 && argc >= 3) {
        uint64_t ms = (uint64_t)strtoull(argv[2], NULL, 10);
        uint64_t ns = burn_cpu_ms(ms);
        print_rusage_json("burn", ns);
        return 0;
    }
    if (strcmp(argv[1], "children") == 0 && argc >= 4) {
        int n = atoi(argv[2]);
        uint64_t ms = (uint64_t)strtoull(argv[3], NULL, 10);
        for (int i = 0; i < n; i++) {
            pid_t pid = fork();
            if (pid == 0) {
                burn_cpu_ms(ms);
                _exit(0);
            }
            if (pid > 0) {
                int st = 0;
                waitpid(pid, &st, 0);
            }
        }
        print_rusage_json("children", 0);
        return 0;
    }
    if (strcmp(argv[1], "parallel_children") == 0 && argc >= 4) {
        int n = atoi(argv[2]);
        uint64_t ms = (uint64_t)strtoull(argv[3], NULL, 10);
        pid_t pids[32];
        if (n > 32) n = 32;
        for (int i = 0; i < n; i++) {
            pid_t pid = fork();
            if (pid == 0) {
                burn_cpu_ms(ms);
                _exit(0);
            }
            pids[i] = pid;
        }
        for (int i = 0; i < n; i++) {
            if (pids[i] > 0) {
                int st = 0;
                waitpid(pids[i], &st, 0);
            }
        }
        print_rusage_json("parallel_children", 0);
        return 0;
    }
    if (strcmp(argv[1], "sys_burn") == 0 && argc >= 3) {
        uint64_t iters = (uint64_t)strtoull(argv[2], NULL, 10);
        for (uint64_t i = 0; i < iters; i++) {
            int fds[2];
            if (pipe(fds) == 0) {
                close(fds[0]);
                close(fds[1]);
            }
        }
        print_rusage_json("sys_burn", 0);
        return 0;
    }
    if (strcmp(argv[1], "sleep_burn") == 0 && argc >= 4) {
        useconds_t sleep_us = (useconds_t)(strtoull(argv[2], NULL, 10) * 1000ULL);
        uint64_t burn_ms = (uint64_t)strtoull(argv[3], NULL, 10);
        usleep(sleep_us);
        uint64_t ns = burn_cpu_ms(burn_ms);
        print_rusage_json("sleep_burn", ns);
        return 0;
    }
    if (strcmp(argv[1], "orphan") == 0 && argc >= 3) {
        uint64_t ms = (uint64_t)strtoull(argv[2], NULL, 10);
        pid_t pid = fork();
        if (pid == 0) {
            close(STDOUT_FILENO);
            close(STDERR_FILENO);
            usleep(20000);
            burn_cpu_ms(ms);
            _exit(0);
        }
        print_rusage_json("orphan", 0);
        return 0;
    }
    if (strcmp(argv[1], "setsid_sleep") == 0 && argc >= 3) {
        unsigned int s = (unsigned int)strtoul(argv[2], NULL, 10);
        pid_t pid = fork();
        if (pid == 0) {
            setsid();
            sleep(s);
            _exit(0);
        }
        sleep(s);
        return 0;
    }
    if (strcmp(argv[1], "exit_code") == 0 && argc >= 3) {
        return atoi(argv[2]);
    }
    if (strcmp(argv[1], "sleep_sec") == 0 && argc >= 3) {
        unsigned int s = (unsigned int)strtoul(argv[2], NULL, 10);
        sleep(s);
        return 0;
    }
    return 2;
}
"""

_TIME_LINE_RE = re.compile(r"^(real|user|sys)\s+([0-9]+(?:\.[0-9]+)?)$")


def parse_posix_time_text(raw: str) -> tuple[dict[str, float] | None, str]:
    """Strictly parse `/usr/bin/time -p` output. Rejects unexpected lines or duplicates."""
    found: dict[str, float] = {}
    for line in raw.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        m = _TIME_LINE_RE.match(stripped)
        if not m:
            return None, "parse_error_unexpected_line"
        key, val = m.group(1), float(m.group(2))
        if key in found:
            return None, "parse_error_duplicate_key"
        found[key] = val
    if set(found.keys()) != {"real", "user", "sys"}:
        return None, "parse_error_incomplete"
    return found, "ok"


def parse_posix_time_file(path: Path) -> tuple[dict[str, float] | None, str, str]:
    """Read and strictly parse `/usr/bin/time -p -o <file>` output."""
    if not path.exists():
        return None, "missing_time_file", ""
    raw = path.read_text(encoding="utf-8", errors="replace")
    parsed, status = parse_posix_time_text(raw)
    return parsed, status, raw


def _kill_pg_quiet(pgid: int, sig: int) -> None:
    try:
        os.killpg(pgid, sig)
    except (ProcessLookupError, PermissionError):
        pass


def run_timed_sandboxed(
    command: list[str],
    *,
    scratch_dir: Path,
    mock_port: int,
    sink_port: int,
    sentinel_cred_dir: Path,
    env: dict[str, str],
    cwd: Path,
    internal_port: int = 0,
    timeout_s: float = 60.0,
    cpu_scope: str = "client_reaped_descendants",
) -> dict[str, Any]:
    """Execute `command` inside unchanged s0_containment.sb wrapped by `/usr/bin/time -p -o`."""
    if not command or command[0].startswith("-"):
        raise ValueError(f"Invalid command for /usr/bin/time: {command!r}")

    # Dedicated subdir inside SCRATCH_DIR (not TMPDIR) so /usr/bin/time -o can write under Seatbelt.
    time_dir = scratch_dir.resolve() / ".time_out"
    time_dir.mkdir(parents=True, exist_ok=True)
    time_file = time_dir / f"t_{os.getpid()}_{time.monotonic_ns()}.txt"

    timed_cmd = [TIME_BIN, "-p", "-o", str(time_file), *command]
    sb_cmd = build_sandbox_cmd(
        timed_cmd,
        scratch_dir=scratch_dir,
        mock_port=mock_port,
        sink_port=sink_port,
        sentinel_cred_dir=sentinel_cred_dir,
        internal_port=internal_port,
    )

    timed_out = False
    out_b = b""
    err_b = b""
    t0 = time.monotonic_ns()
    proc = subprocess.Popen(
        sb_cmd,
        env=env,
        cwd=str(cwd),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    )
    try:
        try:
            out_b, err_b = proc.communicate(timeout=timeout_s)
        except subprocess.TimeoutExpired:
            timed_out = True
            _kill_pg_quiet(proc.pid, signal.SIGKILL)
            try:
                out_b, err_b = proc.communicate(timeout=2.0)
            except subprocess.TimeoutExpired:
                # Bounded drain: close pipes if a setsid() descendant still holds them open.
                if proc.stdout:
                    proc.stdout.close()
                if proc.stderr:
                    proc.stderr.close()
                proc.kill()
                try:
                    proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    pass
        t1 = time.monotonic_ns()

        wall_ms = round((t1 - t0) / 1e6, 3)
        rc = -9 if timed_out else (int(proc.returncode) if proc.returncode is not None else -9)
        parsed, parse_status, raw_time_text = parse_posix_time_file(time_file)
    finally:
        try:
            time_file.unlink(missing_ok=True)
        except OSError:
            pass

    if timed_out:
        wall_status = "timed_out"
        cpu_status = "invalid_timeout"
        cpu_user_ms: float | None = None
        cpu_sys_ms: float | None = None
        cpu_total_ms: float | None = None
        time_real_ms: float | None = None
    elif parsed is None:
        wall_status = "ok" if rc == 0 else "nonzero_exit"
        cpu_status = parse_status
        cpu_user_ms = None
        cpu_sys_ms = None
        cpu_total_ms = None
        time_real_ms = None
    else:
        wall_status = "ok" if rc == 0 else "nonzero_exit"
        cpu_status = "ok" if rc == 0 else "nonzero_exit"
        time_real_ms = round(parsed["real"] * 1000.0, 3)
        cpu_user_ms = round(parsed["user"] * 1000.0, 3)
        cpu_sys_ms = round(parsed["sys"] * 1000.0, 3)
        cpu_total_ms = round((parsed["user"] + parsed["sys"]) * 1000.0, 3)

    return {
        "returncode": rc,
        "timed_out": timed_out,
        "wall_ms": wall_ms,
        "wall_status": wall_status,
        "time_real_ms": time_real_ms,
        "cpu_user_ms": cpu_user_ms,
        "cpu_sys_ms": cpu_sys_ms,
        "cpu_total_ms": cpu_total_ms,
        "cpu_status": cpu_status,
        "cpu_scope": cpu_scope,
        "cpu_quantization_mode": TIME_QUANTIZATION_MODE,
        "cpu_quantization_uncertainty_ms": TIME_QUANTIZATION_TOTAL_MS,
        "raw_time_output": raw_time_text,
        "stdout": out_b.decode("utf-8", errors="replace"),
        "stderr": err_b.decode("utf-8", errors="replace"),
    }


def _run_parser_unit_tests() -> dict[str, bool]:
    p_ok, s_ok = parse_posix_time_text("real 0.12\nuser 0.08\nsys 0.01\n")
    p_extra, s_extra = parse_posix_time_text("real 0.12\nwarning: junk\nuser 0.08\nsys 0.01\n")
    p_dup, s_dup = parse_posix_time_text("real 0.12\nuser 0.08\nuser 0.09\nsys 0.01\n")
    p_inc, s_inc = parse_posix_time_text("real 0.12\nuser 0.08\n")
    return {
        "valid_ok": p_ok == {"real": 0.12, "user": 0.08, "sys": 0.01} and s_ok == "ok",
        "rejects_extra_line": p_extra is None and s_extra == "parse_error_unexpected_line",
        "rejects_duplicate_key": p_dup is None and s_dup == "parse_error_duplicate_key",
        "rejects_incomplete": p_inc is None and s_inc == "parse_error_incomplete",
    }


def run_synthetic_validation(out_path: Path | None = None) -> dict[str, Any]:
    """Task 3: Contained synthetic validation with source-to-binary correspondence."""
    base = Path(tempfile.mkdtemp(prefix="s0_native_val_", dir=os.environ.get("TMPDIR", "/tmp"))).resolve()
    sentinel = base / "sentinel"
    sentinel.mkdir(parents=True, exist_ok=True)
    (sentinel / "secret.txt").write_text("SYNTHETIC_SENTINEL", encoding="utf-8")

    src_path = base / "synth_validate.c"
    bin_path = base / "synth_validate"
    src_path.write_text(SYNTH_C_SOURCE, encoding="utf-8")
    src_sha256 = run_s0.sha256_file(src_path)

    cc = shutil.which("cc") or "/usr/bin/cc"
    subprocess.run([cc, "-O2", "-Wall", "-Wextra", "-o", str(bin_path), str(src_path)], check=True)
    bin_sha256 = run_s0.sha256_file(bin_path)

    parser_tests = _run_parser_unit_tests()

    server = None
    try:
        server, mock_port, sink_port = run_s0.start_mock_server(
            base / "logs", base / "ready.json", latency_ms=15.0, warm_cache_tokens=0
        )

        cases: list[tuple[str, list[str], float, int]] = [
            ("burn_17ms_truncation", [str(bin_path), "burn", "17"], 10.0, 3),
            ("burn_80ms", [str(bin_path), "burn", "80"], 10.0, 3),
            ("children_5x30ms", [str(bin_path), "children", "5", "30"], 10.0, 3),
            ("parallel_children_3x30ms", [str(bin_path), "parallel_children", "3", "30"], 10.0, 3),
            ("sys_burn", [str(bin_path), "sys_burn", "50000"], 10.0, 2),
            ("sleep60_burn40", [str(bin_path), "sleep_burn", "60", "40"], 10.0, 3),
            ("orphan_60ms_excluded", [str(bin_path), "orphan", "60"], 10.0, 2),
            ("nonzero_exit_42", [str(bin_path), "exit_code", "42"], 10.0, 1),
            ("timeout_kill", [str(bin_path), "sleep_sec", "10"], 0.3, 1),
            ("timeout_setsid_pipe", [str(bin_path), "setsid_sleep", "2"], 0.3, 1),
            ("missing_binary", ["/nonexistent/s0_missing_bin"], 10.0, 1),
        ]

        rows: list[dict[str, Any]] = []
        checks: dict[str, bool] = {"parser_unit_tests": all(parser_tests.values())}

        for name, cmd, timeout_s, reps in cases:
            case_rows = []
            for rep in range(1, reps + 1):
                scratch = base / f"case_{name}_{rep}"
                scratch.mkdir(parents=True, exist_ok=True)
                env = build_scrubbed_env(scratch_root=scratch, sink_port=sink_port)
                res = run_timed_sandboxed(
                    cmd,
                    scratch_dir=scratch,
                    mock_port=mock_port,
                    sink_port=sink_port,
                    sentinel_cred_dir=sentinel,
                    env=env,
                    cwd=scratch / "home",
                    timeout_s=timeout_s,
                )
                ref = None
                if res["stdout"].strip().startswith("{"):
                    try:
                        ref = json.loads(res["stdout"].strip())
                    except json.JSONDecodeError:
                        ref = None
                entry = {
                    "case": name,
                    "replica": rep,
                    "returncode": res["returncode"],
                    "timed_out": res["timed_out"],
                    "wall_ms": res["wall_ms"],
                    "wall_status": res["wall_status"],
                    "time_real_ms": res["time_real_ms"],
                    "cpu_user_ms": res["cpu_user_ms"],
                    "cpu_sys_ms": res["cpu_sys_ms"],
                    "cpu_total_ms": res["cpu_total_ms"],
                    "cpu_status": res["cpu_status"],
                    "independent_rusage_ref": ref,
                }
                rows.append(entry)
                case_rows.append(entry)

            if name == "burn_17ms_truncation":
                # Confirms one-sided centisecond truncation: 0 <= (rusage - time_cpu) <= 20 ms
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["independent_rusage_ref"] is not None
                    and -1.0 <= (r["independent_rusage_ref"]["total_rusage_ms"] - r["cpu_total_ms"]) <= 20.0
                    for r in case_rows
                )
            elif name == "burn_80ms":
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["independent_rusage_ref"] is not None
                    and -1.0 <= (r["independent_rusage_ref"]["total_rusage_ms"] - r["cpu_total_ms"]) <= 20.0
                    and r["wall_ms"] >= r["time_real_ms"]
                    for r in case_rows
                )
            elif name in ("children_5x30ms", "parallel_children_3x30ms"):
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["independent_rusage_ref"] is not None
                    and -1.0 <= (r["independent_rusage_ref"]["total_rusage_ms"] - r["cpu_total_ms"]) <= 20.0
                    for r in case_rows
                )
            elif name == "sys_burn":
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["independent_rusage_ref"] is not None
                    and r["independent_rusage_ref"]["self_sys_ms"] >= 5.0
                    and -1.0 <= (r["independent_rusage_ref"]["total_rusage_ms"] - r["cpu_total_ms"]) <= 20.0
                    for r in case_rows
                )
            elif name == "sleep60_burn40":
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["wall_ms"] >= 95.0
                    and r["independent_rusage_ref"] is not None
                    and -1.0 <= (r["independent_rusage_ref"]["total_rusage_ms"] - r["cpu_total_ms"]) <= 20.0
                    for r in case_rows
                )
            elif name == "orphan_60ms_excluded":
                # Orphan closes stdout/stderr; both wall and /usr/bin/time CPU exclude orphan burn.
                checks[name] = all(
                    r["returncode"] == 0
                    and r["cpu_status"] == "ok"
                    and r["cpu_total_ms"] <= 10.0
                    for r in case_rows
                )
            elif name == "nonzero_exit_42":
                checks[name] = all(
                    r["returncode"] == 42 and r["cpu_status"] == "nonzero_exit"
                    for r in case_rows
                )
            elif name in ("timeout_kill", "timeout_setsid_pipe"):
                checks[name] = all(
                    r["timed_out"] is True
                    and r["returncode"] == -9
                    and r["cpu_status"] == "invalid_timeout"
                    and r["cpu_total_ms"] is None
                    and r["wall_ms"] <= 3500.0
                    for r in case_rows
                )
            elif name == "missing_binary":
                checks[name] = all(
                    r["returncode"] == 127 and r["cpu_status"] == "nonzero_exit"
                    for r in case_rows
                )

        time.sleep(0.15)
        result = {
            "generated_utc": run_s0.utc_now_iso(),
            "containment_profile": str(PROFILE_PATH),
            "containment_profile_sha256": run_s0.sha256_file(PROFILE_PATH),
            "source_to_binary": {
                "source_sha256": src_sha256,
                "binary_sha256": bin_sha256,
                "compiler": cc,
            },
            "parser_unit_tests": parser_tests,
            "all_checks_passed": all(checks.values()),
            "checks": checks,
            "rows": rows,
        }
        if out_path is not None:
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        return result
    finally:
        if server is not None:
            run_s0.stop_process(server)
        shutil.rmtree(base, ignore_errors=True)


def run_arm_native_s0(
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
    rng: random.Random,
) -> dict[str, Any]:
    """Run one S0 arm using native /usr/bin/time -p -o + controller monotonic wall time."""
    base_url = f"http://127.0.0.1:{mock_port}/v1"
    mock_log_path = log_dir / "mock_events.jsonl"
    sink_log_path = log_dir / "sink_events.jsonl"
    short_tag = hashlib.sha256(arm_id.encode("utf-8")).hexdigest()[:4]
    arm_scratch = run_scratch / short_tag
    arm_scratch.mkdir(parents=True, exist_ok=True)

    pt_before = snapshot_directory_tree(protected_dir)
    mock_off = mock_log_path.stat().st_size if mock_log_path.exists() else 0
    sink_off = sink_log_path.stat().st_size if sink_log_path.exists() else 0

    is_daemon_arm = arm_id in DAEMON_BACKED_ARMS
    cpu_scope = "cli_client_only_excludes_daemon" if is_daemon_arm else "client_reaped_descendants"

    gw_proc: subprocess.Popen[Any] | None = None
    gw_port = 0
    gw_startup_ms: float | None = None
    gw_match_substr: str | None = None
    status = "executed"
    arm_notes: list[str] = []
    trials: list[dict[str, Any]] = []

    try:
        if is_daemon_arm:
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
                cfg_text = run_s0.build_sanitized_hprod_config(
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
                    str(hermes_py), "-m", "hermes_cli.main", "--profile", "default",
                    "gateway", "run", "--quiet", "--idle-exit", "--sessions-only",
                ],
                scratch_dir=arm_scratch,
                mock_port=mock_port,
                sink_port=sink_port,
                sentinel_cred_dir=sentinel_cred_dir,
                internal_port=gw_port,
            )
            gw_proc = subprocess.Popen(
                gw_cmd, env=gw_env, cwd=str(arm_scratch / "home"),
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                start_new_session=True,
            )
            ok_gw, gw_startup_ms, gw_detail = run_s0.wait_for_hermes_gateway(
                hh / "gateway_state.json", gw_proc, gw_port, timeout_s=30.0
            )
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
                json.dumps({
                    "providers": {
                        "s0mock": {
                            "baseUrl": base_url,
                            "api": "openai-completions",
                            "apiKey": FAKE_SENTINEL_API_KEY,
                            "models": [{"id": model, "name": "s0-mock"}],
                        }
                    }
                }),
                encoding="utf-8",
            )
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
                            "options": {"baseURL": base_url, "apiKey": FAKE_SENTINEL_API_KEY},
                            "models": {"deepseek-v4.1-flash-1214": {"name": "s0-mock"}},
                        }
                    },
                }),
                encoding="utf-8",
            )
        elif arm_id == "Ref-Codex":
            cx_home = arm_scratch / "codex_home"
            cx_home.mkdir(parents=True, exist_ok=True)
            (cx_home / "config.toml").write_text(
                f'model = "{model}"\nmodel_provider = "s0mock"\n\n'
                f"[model_providers.s0mock]\nname = \"s0mock\"\nbase_url = \"{base_url}\"\n"
                f'env_key = "S0_CODEX_API_KEY"\nwire_api = "responses"\n',
                encoding="utf-8",
            )

        _, mock_off = run_s0.read_jsonl_since(mock_log_path, mock_off)
        _, sink_off = run_s0.read_jsonl_since(sink_log_path, sink_off)

        if status == "executed":
            for rep in range(1, replicas + 1):
                phase_label = "cold" if rep == 1 else "warm"
                rep_fixtures = list(fixtures)
                rng.shuffle(rep_fixtures)
                for fx in rep_fixtures:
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
                            sys.executable, str(HERE / "clean_room_t0.py"),
                            "--base-url", base_url, "--model", model,
                            "--provider-only", ",".join(provider_only),
                            "--prompt", prompt, "--json-out",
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
                        cmd = [str(hermes_py), "-c", run_s0.H0_PY_SINGLE_SCRIPT]
                    elif is_daemon_arm:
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
                    elif arm_id in ("Ref-Pi", "Ref-Pi-Tools"):
                        pi_bin = shutil.which("pi")
                        if not pi_bin:
                            status = "unavailable_binary"
                            break
                        extra_env = {"PI_CODING_AGENT_DIR": str(arm_scratch / "pi_agent"), "PI_OFFLINE": "1"}
                        tools_args = ["--no-tools"] if arm_id == "Ref-Pi" else ["--tools", "read,bash,edit,write"]
                        cmd = [
                            pi_bin, "-p", "--no-session", *tools_args,
                            "--no-extensions", "--no-skills", "--no-prompt-templates",
                            "--no-themes", "--no-context-files", "--offline",
                            "--provider", "s0mock", "--model", model, prompt,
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
                            oc_bin, "run", "--pure", "--port", str(trial_internal_port),
                            "-m", "s0mock/deepseek-v4.1-flash-1214", prompt,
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
                            cx_bin, "exec", "--skip-git-repo-check",
                            "-c", 'sandbox_mode="read-only"', prompt,
                        ]
                    else:
                        raise ValueError(f"Unknown arm_id: {arm_id}")

                    env = build_scrubbed_env(scratch_root=arm_scratch, sink_port=sink_port, extra_env=extra_env)
                    res = run_timed_sandboxed(
                        cmd,
                        scratch_dir=arm_scratch,
                        mock_port=mock_port,
                        sink_port=sink_port,
                        sentinel_cred_dir=sentinel_cred_dir,
                        env=env,
                        cwd=arm_scratch / "home",
                        internal_port=trial_internal_port,
                        timeout_s=60.0,
                        cpu_scope=cpu_scope,
                    )

                    mock_ev, _ = run_s0.read_jsonl_since(mock_log_path, t_mock_off)
                    sink_ev, _ = run_s0.read_jsonl_since(sink_log_path, t_sink_off)

                    answer_text = res["stdout"]
                    if arm_id == "CR-0":
                        try:
                            answer_text = json.loads(res["stdout"]).get("text", res["stdout"])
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

                    trials.append({
                        "fixture_id": fid,
                        "replica": rep,
                        "phase": phase_label,
                        "returncode": res["returncode"],
                        "timed_out": res["timed_out"],
                        "passed": passed,
                        "assertion_detail": assert_detail,
                        "wall_ms": res["wall_ms"],
                        "wall_status": res["wall_status"],
                        "time_real_ms": res["time_real_ms"],
                        "cpu_user_ms": res["cpu_user_ms"],
                        "cpu_sys_ms": res["cpu_sys_ms"],
                        "cpu_total_ms": res["cpu_total_ms"],
                        "cpu_status": res["cpu_status"],
                        "cpu_scope": cpu_scope,
                        "cpu_quantization_uncertainty_ms": res["cpu_quantization_uncertainty_ms"],
                        "mock_request_count": len(mock_ev),
                        "sink_blocked_count": len(sink_ev),
                    })
                if status != "executed":
                    break
    finally:
        if gw_proc is not None:
            if gw_proc.poll() is None:
                _kill_pg_quiet(gw_proc.pid, signal.SIGTERM)
                try:
                    gw_proc.wait(timeout=3.0)
                except subprocess.TimeoutExpired:
                    _kill_pg_quiet(gw_proc.pid, signal.SIGKILL)
                    try:
                        gw_proc.wait(timeout=2.0)
                    except subprocess.TimeoutExpired:
                        pass
            run_s0.stop_process(gw_proc)
        if gw_match_substr:
            terminate_pids_matching(gw_match_substr, grace_s=2.0)

    pt_after = snapshot_directory_tree(protected_dir)
    pt_diff = diff_directory_snapshots(pt_before, pt_after)

    passed_trials = [t for t in trials if t["passed"]]
    cold_walls = [t["wall_ms"] for t in passed_trials if t["phase"] == "cold"]
    warm_walls = [t["wall_ms"] for t in passed_trials if t["phase"] == "warm"]
    all_walls = [t["wall_ms"] for t in passed_trials]
    cold_cpus = [t["cpu_total_ms"] for t in passed_trials if t["phase"] == "cold" and t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
    warm_cpus = [t["cpu_total_ms"] for t in passed_trials if t["phase"] == "warm" and t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]
    all_cpus = [t["cpu_total_ms"] for t in passed_trials if t["cpu_status"] == "ok" and t["cpu_total_ms"] is not None]

    return {
        "arm_id": arm_id,
        "status": status,
        "is_daemon_backed": is_daemon_arm,
        "cpu_scope": cpu_scope,
        "cpu_comparable_to_single_process": not is_daemon_arm,
        "gateway_startup_ms": round(gw_startup_ms, 3) if gw_startup_ms is not None else None,
        "passed": len(passed_trials),
        "attempted": len(trials),
        "wall_ms_summary": {
            "cold_median": round(statistics.median(cold_walls), 3) if cold_walls else None,
            "warm_median": round(statistics.median(warm_walls), 3) if warm_walls else None,
            "all_median": round(statistics.median(all_walls), 3) if all_walls else None,
            "all_mean": round(statistics.mean(all_walls), 3) if all_walls else None,
            "all_sum": round(sum(all_walls), 3) if all_walls else None,
        },
        "cpu_ms_summary": {
            "scope": cpu_scope,
            "quantization_mode": TIME_QUANTIZATION_MODE,
            "quantization_uncertainty_per_trial_ms": TIME_QUANTIZATION_TOTAL_MS,
            "cold_median": round(statistics.median(cold_cpus), 3) if cold_cpus else None,
            "warm_median": round(statistics.median(warm_cpus), 3) if warm_cpus else None,
            "all_median": round(statistics.median(all_cpus), 3) if all_cpus else None,
            "all_mean": round(statistics.mean(all_cpus), 3) if all_cpus else None,
            "all_sum": round(sum(all_cpus), 3) if all_cpus else None,
            "valid_count": len(all_cpus),
        },
        "deferred_metrics": {
            "simultaneous_peak_rss": "deferred_not_admitted",
            "client_energy_j": "deferred_not_admitted",
            "cumulative_disk_io": "deferred_not_admitted",
        },
        "protected_target_unchanged": pt_diff["unchanged"],
        "notes": arm_notes,
        "trials": trials,
    }


def _bootstrap_task_ratios(
    treat_arm: dict[str, Any],
    ctrl_arm: dict[str, Any],
    metric_key: str,
    seed: int,
    *,
    phase_filter: str | None = None,
) -> dict[str, Any]:
    """Paired task-level bootstrap log-ratio (treatment / control) over passed trials."""
    if treat_arm["status"] != "executed" or ctrl_arm["status"] != "executed":
        return {"status": f"indeterminate_arm_status:{treat_arm['status']}_vs_{ctrl_arm['status']}"}
    if treat_arm["attempted"] == 0 or ctrl_arm["attempted"] == 0:
        return {"status": "indeterminate_zero_trials"}
    if treat_arm["passed"] != treat_arm["attempted"] or ctrl_arm["passed"] != ctrl_arm["attempted"]:
        return {"status": "indeterminate_failed_trials"}
    if metric_key == "cpu_total_ms" and (
        not treat_arm["cpu_comparable_to_single_process"]
        or not ctrl_arm["cpu_comparable_to_single_process"]
    ):
        return {"status": "excluded_daemon_cpu_scope_mismatch"}

    by_fx_t: dict[str, list[float]] = {}
    by_fx_c: dict[str, list[float]] = {}
    for t in treat_arm["trials"]:
        if phase_filter and t["phase"] != phase_filter:
            continue
        v = t.get(metric_key)
        if v is None or v <= 0:
            return {"status": "indeterminate_nonpositive_or_null"}
        by_fx_t.setdefault(t["fixture_id"], []).append(float(v))
    for t in ctrl_arm["trials"]:
        if phase_filter and t["phase"] != phase_filter:
            continue
        v = t.get(metric_key)
        if v is None or v <= 0:
            return {"status": "indeterminate_nonpositive_or_null"}
        by_fx_c.setdefault(t["fixture_id"], []).append(float(v))

    common = sorted(set(by_fx_t) & set(by_fx_c))
    if not common:
        return {"status": "indeterminate_no_common_fixtures"}

    bs = run_s0.paired_bootstrap_log_ratio(by_fx_t, by_fx_c, n_boot=2000, seed=seed)
    t_meds = [statistics.median(by_fx_t[f]) for f in common]
    c_meds = [statistics.median(by_fx_c[f]) for f in common]
    abs_delta_ms = round(statistics.median(t_meds) - statistics.median(c_meds), 3)
    ratio = bs.get("ratio")
    log_mag = abs(math.log(ratio)) if (ratio is not None and ratio > 0) else None
    ci_lo = bs.get("ci95_low")
    ci_hi = bs.get("ci95_high")
    ci_excludes_one = (ci_lo is not None and ci_hi is not None) and (ci_hi < 1.0 or ci_lo > 1.0)
    material = (
        abs(abs_delta_ms) >= MATERIALITY_MIN_ABS_MS
        and (log_mag is not None and log_mag >= MATERIALITY_MIN_LOG_RATIO)
        and ci_excludes_one
    )
    bs["abs_median_delta_ms"] = abs_delta_ms
    bs["material"] = material
    return bs


def run_s0_supplement(out_dir: Path, *, seed: int = 20261220, replicas: int = 3) -> dict[str, Any]:
    """Task 5: Rerun admitted metrics across all compatible S0 arms in randomized order."""
    out_dir.mkdir(parents=True, exist_ok=True)
    base = Path(tempfile.mkdtemp(prefix="s0n_", dir=os.environ.get("TMPDIR", "/tmp"))).resolve()
    sentinel = base / "sentinel"
    sentinel.mkdir(parents=True, exist_ok=True)
    (sentinel / "secret.txt").write_text("SYNTHETIC_SENTINEL", encoding="utf-8")
    protected_dir = base / "protected"
    protected_dir.mkdir(parents=True, exist_ok=True)
    (protected_dir / "immutable.txt").write_text("PROTECTED_S0_TARGET\n", encoding="utf-8")

    preflight = test_s0_containment.run_preflight(out_dir / "s0_native_preflight.json")
    if not preflight.get("passed"):
        raise RuntimeError("Mandatory S0 negative containment preflight FAILED")

    hermes_root = Path.home() / ".hermes" / "hermes-agent"
    hermes_py = hermes_root / "venv" / "bin" / "python"
    real_hermes_config = Path.home() / ".hermes" / "config.yaml"
    hermes_pre = run_s0.check_stock_hermes_clean(hermes_root)

    val_res = run_synthetic_validation(out_dir / "s0_native_validation.json")
    if not val_res["all_checks_passed"]:
        raise RuntimeError(f"Synthetic validation FAILED: {val_res['checks']}")

    fixtures_doc = json.loads((HERE / "fixtures.json").read_text(encoding="utf-8"))
    fixtures = fixtures_doc["fixtures"]
    model = fixtures_doc["pinned_model"]
    provider_only = fixtures_doc["pinned_provider_only"]

    rng = random.Random(seed)
    arm_order = list(ALL_S0_ARMS)
    rng.shuffle(arm_order)

    server = None
    try:
        server, mock_port, sink_port = run_s0.start_mock_server(
            base / "logs", base / "ready.json", latency_ms=15.0, warm_cache_tokens=0
        )
        host_before = run_s0.capture_host_background_snapshot()
        arms_out: dict[str, Any] = {}
        for arm_id in arm_order:
            arms_out[arm_id] = run_arm_native_s0(
                arm_id,
                fixtures=fixtures,
                replicas=replicas,
                model=model,
                provider_only=provider_only,
                mock_port=mock_port,
                sink_port=sink_port,
                log_dir=base / "logs",
                run_scratch=base,
                sentinel_cred_dir=sentinel,
                hermes_root=hermes_root,
                hermes_py=hermes_py,
                real_hermes_config=real_hermes_config,
                protected_dir=protected_dir,
                rng=rng,
            )
        host_after = run_s0.capture_host_background_snapshot()
    finally:
        if server is not None:
            run_s0.stop_process(server)
        shutil.rmtree(base, ignore_errors=True)

    hermes_post = run_s0.check_stock_hermes_clean(hermes_root)

    comparisons_vs_h0_py: dict[str, Any] = {}
    if "H0-Py" in arms_out:
        for arm_id in ALL_S0_ARMS:
            if arm_id == "H0-Py" or arm_id not in arms_out:
                continue
            comparisons_vs_h0_py[arm_id] = {
                "wall_ms_warm": _bootstrap_task_ratios(arms_out[arm_id], arms_out["H0-Py"], "wall_ms", seed + 1, phase_filter="warm"),
                "wall_ms_cold": _bootstrap_task_ratios(arms_out[arm_id], arms_out["H0-Py"], "wall_ms", seed + 2, phase_filter="cold"),
                "cpu_total_ms_warm": _bootstrap_task_ratios(arms_out[arm_id], arms_out["H0-Py"], "cpu_total_ms", seed + 3, phase_filter="warm"),
                "cpu_total_ms_cold": _bootstrap_task_ratios(arms_out[arm_id], arms_out["H0-Py"], "cpu_total_ms", seed + 4, phase_filter="cold"),
            }

    integrity_ok = (
        hermes_post.get("clean_tree", False)
        and hermes_post.get("matches_pinned_sha", False)
        and all(a.get("protected_target_unchanged", False) for a in arms_out.values())
    )

    payload = {
        "generated_utc": run_s0.utc_now_iso(),
        "stage": "S0_native_time_supplement",
        "offline_spend_usd": 0.0,
        "real_billing_and_tokens": "N/A",
        "seed": seed,
        "replicas": replicas,
        "mock_delay_ms": 15.0,
        "arm_execution_order": arm_order,
        "admitted_metrics": [
            "wall_ms (controller monotonic_ns)",
            "cpu_total_ms (/usr/bin/time -p -o, client+reaped; floor_centisecond [0,+20) ms)",
        ],
        "deferred_metrics": ["simultaneous_peak_rss", "client_energy_j", "cumulative_disk_io"],
        "materiality_criteria": {
            "min_abs_median_delta_ms": MATERIALITY_MIN_ABS_MS,
            "min_symmetric_log_ratio": round(MATERIALITY_MIN_LOG_RATIO, 6),
            "requires_ci95_excluding_1": True,
            "small_n_note": "n=5 paired fixtures; discrete bootstrap CIs are coarse.",
        },
        "integrity_ok": integrity_ok,
        "hermes_pre_check": hermes_pre,
        "hermes_post_check": hermes_post,
        "host_before": host_before,
        "host_after": host_after,
        "arms": arms_out,
        "comparisons_vs_h0_py": comparisons_vs_h0_py,
    }
    res_path = out_dir / "s0_native_time_results.json"
    res_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    manifest = {
        "generated_utc": run_s0.utc_now_iso(),
        "runner": {
            "path": "bench/phase0/native_time_runner.py",
            "sha256": run_s0.sha256_file(Path(__file__).resolve()),
        },
        "containment_profile": {
            "path": "bench/phase0/s0_containment.sb",
            "sha256": run_s0.sha256_file(PROFILE_PATH),
        },
        "artifacts": [
            {"name": p.name, "size_bytes": p.stat().st_size, "sha256": run_s0.sha256_file(p)}
            for p in sorted(out_dir.iterdir())
            if p.is_file() and p.name != "s0_native_manifest.json"
        ],
    }
    (out_dir / "s0_native_manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return payload


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Native /usr/bin/time S0 measurement runner")
    ap.add_argument("--validate", action="store_true", help="Run contained synthetic validation only")
    ap.add_argument("--run-s0", action="store_true", help="Run S0 supplement for admitted metrics")
    ap.add_argument("--out-dir", type=Path, default=HERE / "results" / "2026-12-20-s0-native-time-supplement")
    ap.add_argument("--seed", type=int, default=20261220)
    ap.add_argument("--replicas", type=int, default=3)
    args = ap.parse_args(argv)

    if args.validate:
        res = run_synthetic_validation()
        print(json.dumps(res, indent=2))
        return 0 if res["all_checks_passed"] else 1
    if args.run_s0:
        res = run_s0_supplement(args.out_dir, seed=args.seed, replicas=args.replicas)
        summary = {
            "integrity_ok": res["integrity_ok"],
            "arms": {
                arm: {
                    "passed": f"{d['passed']}/{d['attempted']}",
                    "wall_warm_med_ms": d["wall_ms_summary"]["warm_median"],
                    "cpu_warm_med_ms": d["cpu_ms_summary"]["warm_median"] if d["cpu_comparable_to_single_process"] else "excluded_daemon",
                    "cpu_scope": d["cpu_scope"],
                }
                for arm, d in res["arms"].items()
            },
        }
        print(json.dumps(summary, indent=2))
        return 0 if res["integrity_ok"] else 1
    ap.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
