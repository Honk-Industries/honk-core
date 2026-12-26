#!/usr/bin/env python3
"""The skein gate: every test, plus size, dependencies and licences (Python 3 stdlib only).

First, so that they fail within seconds: `cargo fmt --check` and Clippy, warnings as errors. If a Rust
update brings new lints, fix them in a commit of their own.

Checks:
1. Handwritten core runtime LOC. Above 10,000 in all, or 1,000 in a file, it asks for a review and
   an explanation; it does not fail (owner, 2026-12-24). Plus whole-system maintenance metrics.
2. Explicit Cargo.toml direct dependency allowlist, Cargo.lock banned-crate audit,
   active host `cargo tree --offline` count, and local-cache SPDX license audit.
3. One run of every test Cargo discovers. Fails on a failed, ignored or filtered test,
   on a test binary that reports no result, on an empty run, or if one of the five
   tests it requires by name did not pass.
4. The application: its own line threshold and dependencies, and its two checks in a real
   terminal. They need `tmux`; without it the gate fails.

Limits: it guards against accidents, not a hostile author.
- A doc example marked `no_run` is only compiled, yet counts as passed.
- A test that prints a fake result line could hide a missing dedicated test.
- Code for other operating systems is not compiled, so run it on each platform.
- It is run by hand. Nothing stops a push without it.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent

MAX_CORE_LOC = 10_000
MAX_FILE_LOC = 1_000

ALLOWED_DIRECT_DEPS = frozenset({
    "libc",
    "serde",
    "serde_json",
    "sha2",
    "ureq",
})

MAX_APP_LOC = 9_000
ALLOWED_APP_DEPS = frozenset({"libc", "serde_json", "unicode-segmentation", "unicode-width"})

BANNED_CRATES = frozenset({
    "tokio",
    "tokio-util",
    "async-std",
    "smol",
    "rusqlite",
    "libsqlite3-sys",
    "clap",
    "reqwest",
    "hyper",
    "actix",
    "actix-web",
    "axum",
    "tonic",
    "warp",
    "rocket",
    "sqlx",
})

ALLOWED_SPDX_TOKENS = frozenset({
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "ISC",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "Unicode-3.0",
    "CDLA-Permissive-2.0",
    "Unlicense",
    "Zlib",
    "BSL-1.0",
    "0BSD",
})

# Five things that must never break: cost accounting, unasked requests, writes by what is
# switched off, refusal of bad settings, and recovery after a kill. Named here so that none of
# these tests can disappear unnoticed. The gate runs everything else Cargo discovers too.
REQUIRED_SUITE_TESTS = {
    "1_accounting": "test_b5_exact_pico_usd_conservation_and_rounding",
    "2_idle_and_unsolicited_inference": "test_zero_tolerance_idle_and_unsolicited_inference",
    "3_disabled_component_init_zero_storage_io": "test_zero_tolerance_disabled_component_zero_storage_io",
    "4_policy_enforcement_fail_closed": "test_zero_tolerance_policy_enforcement_fail_closed",
    "5_interrupted_mutation_recovery": "test_real_sigkill_crash_matrix",
}


def check_style(repo_root: Path) -> str | None:
    """Formatting, then lints in every target, the pretend world included. What is wrong, if anything."""
    for cmd in (
        ["cargo", "fmt", "--all", "--check"],
        ["cargo", "clippy", "--offline", "--locked", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings"],
    ):
        proc = subprocess.run(cmd, cwd=repo_root, capture_output=True, text=True, check=False, timeout=600)
        if proc.returncode:
            return f"{(proc.stdout + proc.stderr)[-6000:]}\ngate: FAIL: {' '.join(cmd)} (exit {proc.returncode}); nothing else was run"
    return None


def check_core_loc(src_dir: Path) -> dict[str, Any]:
    files: dict[str, dict[str, int]] = {}
    review: list[str] = []
    total_physical = 0
    total_code = 0

    for rs in sorted(src_dir.rglob("*.rs")):
        rel = rs.relative_to(REPO_ROOT).as_posix()
        lines = rs.read_text(encoding="utf-8").splitlines()
        phys = len(lines)
        code = sum(
            1
            for ln in lines
            if ln.strip() and not ln.strip().startswith("//")
        )
        files[rel] = {"physical_lines": phys, "non_blank_non_comment_lines": code}
        total_physical += phys
        total_code += code
        if phys >= MAX_FILE_LOC:
            review.append(f"{rel}: {phys} lines, review threshold {MAX_FILE_LOC}")

    if total_physical >= MAX_CORE_LOC:
        review.append(
            f"core: {total_physical} lines, review threshold {MAX_CORE_LOC}"
        )

    return {
        "passed": len(files) > 0,
        "core_file_count": len(files),
        "total_physical_lines": total_physical,
        "total_non_blank_non_comment_lines": total_code,
        "max_file_lines": max((v["physical_lines"] for v in files.values()), default=0),
        "limits": {"core_max_loc": MAX_CORE_LOC, "file_max_loc": MAX_FILE_LOC},
        "files": files,
        "review": review,
        "violations": [],
    }


def _host_triple() -> str | None:
    try:
        out = subprocess.check_output(["rustc", "-vV"], text=True, timeout=10.0)
    except Exception:
        return None
    for line in out.splitlines():
        if line.startswith("host: "):
            return line.split("host: ", 1)[1].strip()
    return None


def load_cargo_metadata(repo_root: Path) -> tuple[dict[str, Any] | None, str | None]:
    """Use Cargo's own resolver as the authoritative active-host dependency inventory."""
    cargo_toml = repo_root / "Cargo.toml"
    host = _host_triple()
    if not host:
        return None, "could not determine rustc host triple"
    proc = subprocess.run(
        [
            "cargo",
            "metadata",
            "--offline",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            host,
            "--manifest-path",
            str(cargo_toml),
        ],
        capture_output=True,
        text=True,
        check=False,
        timeout=120.0,
    )
    if proc.returncode != 0:
        return None, f"cargo metadata --offline failed: {proc.stderr.strip()[:500]}"
    try:
        data = json.loads(proc.stdout)
    except Exception as exc:
        return None, f"cargo metadata output unparseable: {exc}"
    if not isinstance(data, dict) or not isinstance(data.get("packages"), list):
        return None, "cargo metadata output missing packages array"
    return data, None


def parse_cargo_lock_packages(cargo_lock: Path) -> list[tuple[str, str, str]]:
    """Return list of (name, version, source) for all packages in Cargo.lock."""
    pkgs: list[tuple[str, str, str]] = []
    cur: dict[str, str] = {}
    for raw in cargo_lock.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line == "[[package]]":
            if cur.get("name") and cur.get("version"):
                pkgs.append((cur["name"], cur["version"], cur.get("source", "")))
            cur = {}
            continue
        m = re.match(r'^(name|version|source)\s*=\s*"([^"]*)"$', line)
        if m:
            cur[m.group(1)] = m.group(2)
    if cur.get("name") and cur.get("version"):
        pkgs.append((cur["name"], cur["version"], cur.get("source", "")))
    return pkgs


def _extract_license_from_toml(toml_path: Path) -> str | None:
    text = toml_path.read_text(encoding="utf-8", errors="replace")
    m = re.search(r'(?m)^\s*license\s*=\s*"([^"]+)"', text)
    if m:
        return m.group(1).strip()
    m_ws = re.search(r'(?m)^\s*license\.workspace\s*=\s*true', text)
    if m_ws:
        return "WORKSPACE_INHERITED"
    return None


def _is_permissive_spdx(expr: str) -> bool:
    if not isinstance(expr, str):
        return False
    expr = expr.strip()
    if not expr or expr == "WORKSPACE_INHERITED":
        return False
    normalized = expr.replace("(", " ").replace(")", " ").replace("/", " OR ")
    parts = [p.strip() for p in re.split(r"\s+(?:OR|AND)\s+", normalized.strip())]
    return bool(parts) and all(p and p in ALLOWED_SPDX_TOKENS for p in parts)


def check_dependencies_and_spdx(repo_root: Path) -> dict[str, Any]:
    cargo_toml = repo_root / "Cargo.toml"
    cargo_lock = repo_root / "Cargo.lock"
    violations: list[str] = []

    metadata, meta_err = load_cargo_metadata(repo_root)
    direct: list[str] = []
    direct_entries: list[dict[str, Any]] = []
    active_keys: set[tuple[str, str]] = set()
    metadata_licenses: dict[tuple[str, str], str] = {}

    if metadata is None:
        violations.append(meta_err or "cargo metadata unavailable")
    else:
        root_pkg = None
        for pkg in metadata["packages"]:
            if not isinstance(pkg, dict):
                continue
            mp = pkg.get("manifest_path")
            if isinstance(mp, str) and Path(mp).resolve() == cargo_toml.resolve():
                root_pkg = pkg
                break
        if root_pkg is None:
            violations.append("cargo metadata did not contain root package for Cargo.toml")
        else:
            root_id = root_pkg.get("id")
            deps = root_pkg.get("dependencies")
            if not isinstance(deps, list):
                violations.append("cargo metadata root package missing dependencies array")
                deps = []
            for d in deps:
                if not isinstance(d, dict) or not isinstance(d.get("name"), str):
                    violations.append(f"cargo metadata malformed dependency entry: {d!r}")
                    continue
                name = d["name"]
                direct_entries.append({
                    "package": name,
                    "rename": d.get("rename"),
                    "kind": d.get("kind") or "normal",
                    "target": d.get("target"),
                    "source": d.get("source"),
                })
                if not d.get("source"):
                    violations.append(f"non-registry direct dependency rejected: {name}")
            direct = sorted({e["package"] for e in direct_entries})
            for pkg in metadata["packages"]:
                if not isinstance(pkg, dict):
                    continue
                if pkg.get("id") == root_id or pkg.get("id") in metadata.get("workspace_members", []):
                    continue
                name, ver = pkg.get("name"), pkg.get("version")
                if not isinstance(name, str) or not isinstance(ver, str):
                    violations.append(f"cargo metadata package missing name/version: {pkg!r}")
                    continue
                key = (name, ver)
                active_keys.add(key)
                lic = pkg.get("license")
                metadata_licenses[key] = lic if isinstance(lic, str) else ""

    disallowed_direct = sorted(set(direct) - ALLOWED_DIRECT_DEPS)
    if disallowed_direct:
        violations.append(f"unallowlisted direct dependencies: {disallowed_direct}")

    lock_pkgs = parse_cargo_lock_packages(cargo_lock)
    external_pkgs = [(n, v) for (n, v, src) in lock_pkgs if src]
    lock_keys = {(n, v) for (n, v, src) in lock_pkgs if src}
    banned_found = sorted({n for (n, _, _) in lock_pkgs if n in BANNED_CRATES})
    if banned_found:
        violations.append(f"banned crates present in Cargo.lock: {banned_found}")
    active_banned = sorted({n for (n, _) in active_keys if n in BANNED_CRATES})
    if active_banned:
        violations.append(f"banned crates present in active host graph: {active_banned}")
    if metadata is not None:
        missing_from_lock = sorted(f"{n} {v}" for (n, v) in active_keys if (n, v) not in lock_keys)
        if missing_from_lock:
            violations.append(f"active host crates absent from Cargo.lock: {missing_from_lock}")

    # SPDX audit: active host packages from Cargo metadata; remaining lock
    # packages (target-specific, not compiled on this host) from local cargo
    # source cache when present; otherwise retain explicit unavailable evidence.
    cargo_home = Path(os.environ.get("CARGO_HOME") or (Path.home() / ".cargo"))
    reg_src = cargo_home / "registry" / "src"
    src_roots = [p for p in reg_src.iterdir() if p.is_dir()] if reg_src.exists() else []

    license_counts: dict[str, int] = {}
    non_permissive: list[dict[str, str]] = []
    unavailable_evidence: list[dict[str, str]] = []
    verified = 0

    for name, ver in external_pkgs:
        crate_key = f"{name} {ver}"
        key = (name, ver)
        if key in active_keys:
            lic = metadata_licenses.get(key, "")
            evidence_source = "cargo_metadata_active_host"
        else:
            found_toml: Path | None = None
            for root in src_roots:
                cand = root / f"{name}-{ver}" / "Cargo.toml"
                if cand.exists():
                    found_toml = cand
                    break
            if found_toml is None:
                unavailable_evidence.append({
                    "crate": crate_key,
                    "reason": "not in active host metadata or local cargo registry cache (target-specific; offline)",
                })
                continue
            lic = _extract_license_from_toml(found_toml) or ""
            evidence_source = "local_cargo_registry_manifest"
        if not lic:
            non_permissive.append({"crate": crate_key, "license": "MISSING", "source": evidence_source})
            violations.append(f"{crate_key}: missing SPDX license ({evidence_source})")
            continue
        license_counts[lic] = license_counts.get(lic, 0) + 1
        if not _is_permissive_spdx(lic):
            non_permissive.append({"crate": crate_key, "license": lic, "source": evidence_source})
            violations.append(f"{crate_key}: non-permissive or invalid SPDX license {lic!r}")
            continue
        verified += 1

    return {
        "passed": len(violations) == 0 and metadata is not None and len(active_keys) > 0,
        "cargo_metadata_ok": metadata is not None,
        "host_target": _host_triple(),
        "direct_dependencies": direct,
        "direct_dependency_entries": direct_entries,
        "allowed_direct_dependencies": sorted(ALLOWED_DIRECT_DEPS),
        "disallowed_direct": disallowed_direct,
        "banned_crates_found": banned_found,
        "cargo_lock_external_count": len(external_pkgs),
        "active_host_package_count": len(active_keys),
        "active_host_external_count": len(active_keys),
        "spdx_verified_local_count": verified,
        "spdx_unavailable_evidence": unavailable_evidence,
        "spdx_verification_complete": len(unavailable_evidence) == 0,
        "spdx_license_counts": dict(sorted(license_counts.items())),
        "non_permissive_licenses": non_permissive,
        "violations": violations,
    }


def run_all_tests(repo_root: Path) -> dict[str, Any]:
    """Run every test Cargo discovers, once, and require the five that are named above."""
    proc = subprocess.run(
        [
            "cargo",
            "test",
            "--offline",
            "--locked",
            "--no-fail-fast",
            "--manifest-path",
            str(repo_root / "Cargo.toml"),
        ],
        capture_output=True,
        text=True,
        check=False,
        timeout=1800,
    )
    violations: list[str] = []
    if proc.returncode != 0:
        violations.append(f"cargo test exited {proc.returncode}")

    # Cargo's own totals are authoritative; the per-test lines only name tests.
    totals = [
        tuple(int(n) for n in m)
        for m in re.findall(
            r"(?m)^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out",
            proc.stdout,
        )
    ]
    passed, failed, ignored, filtered = (sum(col) for col in zip(*totals)) if totals else (0, 0, 0, 0)
    started = len(re.findall(r"(?m)^\s+(?:Running|Doc-tests) ", proc.stderr))
    if started != len(totals):
        violations.append(f"{started} test binaries started but {len(totals)} reported a result")
    if passed == 0:
        violations.append("no test passed")
    if failed:
        violations.append(f"{failed} test(s) failed")
    if ignored:
        violations.append(f"{ignored} test(s) ignored; the gate runs every test")
    if filtered:
        violations.append(f"{filtered} test(s) filtered out; the gate runs every test")

    results = re.findall(r"(?m)^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)", proc.stdout)
    not_ok = sorted(name for name, status in results if status != "ok")
    ok_names = [name for name, status in results if status == "ok"]

    suites: dict[str, Any] = {}
    for suite, test_name in REQUIRED_SUITE_TESTS.items():
        ok = ok_names.count(test_name) == 1
        suites[suite] = {"test_name": test_name, "passed": ok}
        if not ok:
            violations.append(f"suite {suite}: {test_name} did not run exactly once and pass")

    return {
        "passed": not violations,
        "returncode": proc.returncode,
        "test_binaries": len(totals),
        "tests_passed": passed,
        "tests_failed": failed,
        "tests_ignored": ignored,
        "tests_filtered_out": filtered,
        "tests_not_ok": not_ok,
        "output_tail": (proc.stdout + proc.stderr)[-8000:] if violations else "",
        "ephemeral_cli_idle_note": (
            "skein is an ephemeral single-process CLI with zero background daemon; "
            "the idle/unsolicited inference invariant verifies 1 invoke = 1 HTTP request "
            "with zero hidden auxiliary/catalog requests and no delayed egress."
        ),
        "required_suite_tests": dict(REQUIRED_SUITE_TESTS),
        "five_zero_tolerance_suites": suites,
        "violations": violations,
    }


def check_app(repo_root: Path) -> dict[str, Any]:
    """The application's size and dependencies, and what it does in a terminal."""
    violations: list[str] = []
    lines = sum(len(f.read_text(encoding="utf-8").splitlines()) for f in (repo_root / "app/src").rglob("*.rs"))
    review = [f"application: {lines} lines, review threshold {MAX_APP_LOC}"] if lines >= MAX_APP_LOC else []
    if not lines:
        violations.append("application: no source")
    metadata, err = load_cargo_metadata(repo_root)
    own = [p for p in (metadata or {}).get("packages", []) if p.get("name") == "skein-app"]
    deps = sorted({d["name"] for p in own for d in p["dependencies"]})
    if err or len(own) != 1:
        violations.append(err or "cargo metadata does not contain the application")
    if set(deps) - ALLOWED_APP_DEPS or any(not d.get("source") for p in own for d in p["dependencies"]):
        violations.append(f"application: dependencies not allowed: {deps}")

    # Always what stands in the tree now, and never where CARGO_TARGET_DIR points.
    env = {**os.environ, "CARGO_TARGET_DIR": str(repo_root / "target")}
    build = ["cargo", "build", "--release", "--offline", "--locked"]
    builds = [
        (build, env),
        ([*build, "-p", "skein-app", "--features", "pretend"], {**env, "CARGO_TARGET_DIR": str(repo_root / "target/pretend")}),
    ]
    checks = [([sys.executable, "-B", str(repo_root / "app/tests" / name)], env) for name in ("check.py", "real.py")]
    passed, tail = 0, ""

    def run(step: tuple[list[str], dict[str, str]]) -> subprocess.CompletedProcess[str]:
        return subprocess.run(step[0], cwd=repo_root, env=step[1], capture_output=True, text=True, check=False, timeout=1800)

    # Side by side: neither needs anything of the other. The checks only once both are built.
    for steps in (builds, checks):
        with ThreadPoolExecutor(2) as pool:
            done = list(pool.map(run, steps))
        for (cmd, _), proc in zip(steps, done):
            ok = len(re.findall(r"(?m)^ok ", proc.stdout))
            passed += ok
            if proc.returncode or (steps is checks and (ok == 0 or not proc.stdout.rstrip().endswith("all passed"))):
                violations.append(f"application: {' '.join(cmd[-2:])} failed (exit {proc.returncode})")
                tail += "\n".join(l for l in (proc.stdout + proc.stderr).splitlines() if not l.startswith("ok "))[-6000:]
        if tail or violations:
            break
    return {"passed": not violations, "lines": lines, "limit": MAX_APP_LOC, "direct_dependencies": deps, "checks_passed": passed, "review": review, "violations": violations, "output_tail": tail}


def run_login_tests(repo_root: Path) -> dict[str, Any]:
    """Run every test of the sign-in program, which lives outside the core."""
    proc = subprocess.run(
        [sys.executable, "-B", "-W", "ignore", str(repo_root / "login" / "test_login.py")],
        capture_output=True, text=True, check=False, timeout=300,
    )
    ran = re.search(r"(?m)^Ran (\d+) tests? in ", proc.stderr)
    passed = int(ran.group(1)) if ran else 0
    whole = proc.returncode == 0 and passed > 0 and proc.stderr.rstrip().endswith("\nOK")
    return {
        "passed": whole,
        "tests_passed": passed if whole else 0,
        "violations": [] if whole else [f"login tests did not all pass (exit {proc.returncode}, {passed} ran)"],
        "output_tail": "" if whole else proc.stderr[-4000:],
    }


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="skein gate: every test, plus size, dependencies and licences")
    ap.add_argument("--out", type=Path, default=None, help="Optional JSON report path")
    args = ap.parse_args(argv)

    # Whatever a killed Skein leaves behind goes with it.
    with tempfile.TemporaryDirectory(prefix="skein-gate-", ignore_cleanup_errors=True) as room:
        os.environ["TMPDIR"] = room
        return gate(args)


def gate(args: argparse.Namespace) -> int:
    if wrong := check_style(REPO_ROOT):
        print(wrong, file=sys.stderr)
        return 1
    loc = check_core_loc(REPO_ROOT / "src")
    deps = check_dependencies_and_spdx(REPO_ROOT)
    invs = run_all_tests(REPO_ROOT)
    login = run_login_tests(REPO_ROOT)
    app = check_app(REPO_ROOT)

    bin_path = REPO_ROOT / "target" / "release" / "skein"
    bin_bytes = bin_path.stat().st_size if bin_path.exists() else None

    report = {
        "all_passed": bool(loc["passed"] and deps["passed"] and invs["passed"] and login["passed"] and app["passed"]),
        "loc_check": loc,
        "dependency_and_spdx_check": deps,
        "zero_tolerance_invariant_suites": invs,
        "login_tests": login,
        "application": app,
        "whole_system_maintenance_metrics": {
            "core_physical_loc": loc["total_physical_lines"],
            "active_host_external_crates": deps["active_host_external_count"],
            "cargo_lock_external_crates": deps["cargo_lock_external_count"],
            "release_binary_bytes": bin_bytes,
            "cli_subcommand_contracts": ["list -j", "show -j", "show -fj", "ask -d -n --typed --after", "reply -d --typed --after", "retry -d --after", "stop"],
            "operational_daemons": 0,
            "privileged_os_interfaces": 0,
            "verified_target_platforms": ["macos-arm64-apfs", "freebsd-15.2-amd64-zfs"],
            "unverified_target_platforms": ["linux"],
            "platform_verification_notes": "macOS arm64 APFS and FreeBSD 15.2 amd64 ZFS accepted for tested Phase 1 scope; FreeBSD OS containment unimplemented and not certified; physical power-loss durability unverified on both platforms; Linux unverified.",
            "dependency_evidence_limitations": {
                "spdx_verification_complete": deps["spdx_verification_complete"],
                "unavailable_evidence": deps["spdx_unavailable_evidence"],
            },
        },
    }

    text = json.dumps(report, indent=2) + "\n"
    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding="utf-8")
    print(text)
    for violation in loc["violations"] + deps["violations"] + invs["violations"] + login["violations"] + app["violations"]:
        print(f"gate: {violation}", file=sys.stderr)
    for notice in loc["review"] + app["review"]:
        print(f"gate: needs a look, not a failure: {notice}", file=sys.stderr)
    if invs["tests_not_ok"]:
        print(f"gate: not ok: {', '.join(invs['tests_not_ok'])}", file=sys.stderr)
    if app["output_tail"]:
        print(app["output_tail"], file=sys.stderr)
    print(
        f"gate: {'PASS' if report['all_passed'] else 'FAIL'}: "
        f"{invs['tests_passed']} tests passed, {login['tests_passed']} login tests passed, {app['checks_passed']} checks of the application passed, "
        f"{loc['total_physical_lines']} core lines, {app['lines']} in the application, "
        f"{len(deps['direct_dependencies'])} direct dependencies",
        file=sys.stderr,
    )
    return 0 if report["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
