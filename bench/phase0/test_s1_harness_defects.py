#!/usr/bin/env python3
"""Regression suite reproducing and verifying fixes for all 4 Stage S1 harness defects.

Strictly offline ($0.00 live spend). Covers:
1. Node executable resolution under scrubbed, non-interactive shim environments
   (mise symlink pointing to a launcher binary without a sibling `node`).
2. Structured H-Prod YAML configuration mutation + strict duplicate-key validation
   + offline in-sandbox gateway boot check.
3. Complete inference event aggregation (main + aux + retries + failures + missing
   usage + unknown cost) across all attributable events (not just proxy_ev[0]).
4. Explicit per-trial/per-arm attribution surviving:
   - delayed post-exit asynchronous calls (Ref-OC title-gen scenario),
   - overlapping concurrent trials, and
   - interrupted mid-flight execution (durable reservation tagged with trial_id).
5. Manifest portability verification (fresh git checkout reproduces tracked artifacts;
   external/local gitignored artifacts are explicitly partitioned/documented).
"""
from __future__ import annotations

import http.client
import http.server
import json
import os
import shutil
import socketserver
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

import run_s0
import run_s1
import s0_sandbox
import s1_proxy

PINNED_MODEL = "deepseek/deepseek-v4.1-flash-1214"
PINNED_PROVIDER = "fireworks/spot/flex"
TEST_KEY = "sk-or-v1-OFFLINE-REGRESSION-TEST-KEY-0001"


# ---------------------------------------------------------------------------
# Defect 1: Node resolution under scrubbed non-interactive mise-shim PATH
# ---------------------------------------------------------------------------

def test_defect1_node_shim_resolution() -> tuple[bool, str]:
    """Reproduce Ref-Pi rc=127 when PATH resolves `node` to a shim symlink (e.g. mise)."""
    with tempfile.TemporaryDirectory(prefix="s1d1_") as td:
        td_path = Path(td)
        # Create fake launcher binary + symlink shim mimicking ~/.local/share/mise/shims/node -> .../bin/mise
        launcher_dir = td_path / "cellar_mise" / "bin"
        launcher_dir.mkdir(parents=True)
        launcher = launcher_dir / "mise"
        launcher.write_text("#!/bin/sh\nexit 127\n", encoding="utf-8")
        launcher.chmod(0o755)

        shim_dir = td_path / "shims"
        shim_dir.mkdir()
        node_shim = shim_dir / "node"
        node_shim.symlink_to(launcher)

        # Also verify a real node exists on this host (mise installs or hermes tools)
        scratch = td_path / "scratch"
        scratch.mkdir()

        old_path = os.environ.get("PATH", "")
        # Force non-interactive PATH containing ONLY the shim dir + system dirs (no real node dir)
        os.environ["PATH"] = f"{shim_dir}:/usr/bin:/bin"
        try:
            env = s0_sandbox.build_scrubbed_env(scratch_root=scratch, sink_port=1)
        finally:
            os.environ["PATH"] = old_path

        resolved_node = shutil.which("node", path=env["PATH"])
        if not resolved_node:
            return False, f"no `node` executable found in scrubbed PATH={env['PATH']!r}"
        resolved_real = Path(resolved_node).resolve()
        if resolved_real.name != "node" or not os.access(resolved_real, os.X_OK):
            return False, f"resolved node is not a real node executable: {resolved_node} -> {resolved_real}"

        # Execute `/usr/bin/env node --version` under the exact scrubbed env to prove exit 0
        cp = subprocess.run(
            ["/usr/bin/env", "node", "--version"],
            env=env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        if cp.returncode != 0 or not cp.stdout.strip().startswith("v"):
            return False, f"env node --version failed rc={cp.returncode} out={cp.stdout!r} err={cp.stderr!r}"
        return True, f"resolved real node {resolved_real} ({cp.stdout.strip()})"


# ---------------------------------------------------------------------------
# Defect 2: H-Prod structured YAML mutation + strict duplicate-key validation
# ---------------------------------------------------------------------------

def test_defect2_hprod_structured_config() -> tuple[bool, str]:
    """Reproduce H-Prod duplicate provider_routing YAML failure & verify structured override."""
    if not hasattr(run_s1, "build_s1_hprod_config"):
        return False, "run_s1.build_s1_hprod_config missing (still using textual YAML append)"

    hermes_root = Path.home() / ".hermes" / "hermes-agent"
    hermes_py = hermes_root / "venv" / "bin" / "python"
    if not hermes_py.is_file():
        return False, f"hermes venv python missing at {hermes_py}"

    with tempfile.TemporaryDirectory(prefix="s1d2_") as td:
        td_path = Path(td)
        # Synthetic live config mirroring Honk's multi-provider provider_routing section
        src_cfg = td_path / "live_config.yaml"
        src_cfg.write_text(
            "_config_version: 60\n"
            "model:\n"
            "  default: deepseek/deepseek-v4.1-flash-1214\n"
            "  provider: openrouter\n"
            "provider_routing:\n"
            "  ignore:\n"
            "    - gmicloud\n"
            "  models:\n"
            "    deepseek/deepseek-v4.1-flash-1214:\n"
            "      only:\n"
            "        - fireworks/spot/flex\n"
            "        - cloudflare\n"
            "        - anyscale\n"
            "  data_collection: deny\n"
            "gateway:\n"
            "  api_port: 8642\n",
            encoding="utf-8",
        )
        gw_port = s0_sandbox.allocate_unbound_loopback_port()
        cfg_text = run_s1.build_s1_hprod_config(
            real_hermes_config=src_cfg,
            hermes_py=hermes_py,
            base_url="http://127.0.0.1:1/v1",
            model=PINNED_MODEL,
            provider_only=[PINNED_PROVIDER],
            gw_port=gw_port,
        )

        # Verify strict duplicate-key YAML validation rejects duplicates and accepts cfg_text
        if not hasattr(run_s1, "validate_yaml_no_duplicate_keys"):
            return False, "run_s1.validate_yaml_no_duplicate_keys missing"

        dup_rejected = False
        try:
            run_s1.validate_yaml_no_duplicate_keys(
                "provider_routing:\n  only: [a]\nprovider_routing:\n  only: [b]\n",
                hermes_py=hermes_py,
            )
        except ValueError:
            dup_rejected = True
        if not dup_rejected:
            return False, "strict validator failed to reject duplicate YAML top-level keys"

        parsed = run_s1.validate_yaml_no_duplicate_keys(cfg_text, hermes_py=hermes_py)
        pr = parsed.get("provider_routing") or {}
        if pr.get("only") != [PINNED_PROVIDER]:
            return False, f"provider_routing.only not pinned cleanly: {pr!r}"
        if "models" in pr and PINNED_MODEL in (pr.get("models") or {}):
            if (pr["models"][PINNED_MODEL] or {}).get("only") != [PINNED_PROVIDER]:
                return False, f"stale multi-provider model override survived: {pr['models']!r}"
        if (parsed.get("gateway") or {}).get("api_port") != gw_port:
            return False, f"gateway.api_port mismatch: {parsed.get('gateway')!r}"

        # Offline in-sandbox Hermes config load check via hermes_cli.config.load_config
        hh = td_path / "hh"
        hh.mkdir()
        (hh / "config.yaml").write_text(cfg_text, encoding="utf-8")
        cp = subprocess.run(
            [
                str(hermes_py), "-c",
                "import os, sys, json; sys.path.insert(0, sys.argv[1]); os.environ['HERMES_HOME']=sys.argv[2]; "
                "from hermes_cli.config import load_config; c=load_config(); "
                "print(json.dumps({'api_port': (c.get('gateway') or {}).get('api_port'), 'pr': c.get('provider_routing')}))",
                str(hermes_root), str(hh),
            ],
            capture_output=True, text=True, timeout=15,
        )
        if cp.returncode != 0 or "corrupt" in cp.stderr.lower() or "duplicate key" in cp.stderr.lower():
            return False, f"Hermes load_config rejected generated config: rc={cp.returncode} err={cp.stderr!r}"
        loaded = json.loads(cp.stdout.strip().splitlines()[-1])
        if loaded["api_port"] != gw_port:
            return False, f"Hermes load_config fell back from gw_port={gw_port} to {loaded['api_port']!r}"
        return True, f"structured config valid, duplicate-key guarded, Hermes loaded api_port={gw_port}"


# ---------------------------------------------------------------------------
# Defect 3: Complete inference event aggregation (aux, retries, failures, missing usage)
# ---------------------------------------------------------------------------

def test_defect3_complete_event_aggregation() -> tuple[bool, str]:
    """Reproduce run_s1.py:400 proxy_ev[0] token drop & verify complete multi-event accounting."""
    if not hasattr(run_s1, "aggregate_trial_proxy_events"):
        return False, "run_s1.aggregate_trial_proxy_events missing (still using first_ev = proxy_ev[0])"

    sample_events = [
        # 1. Pre-flight /api/show probe rejected 403 (missing usage)
        {
            "req_id": "e1",
            "endpoint": "/api/show",
            "http_status": 403,
            "ledger_state": "rejected_route",
            "wire_bytes": None,
            "usage": None,
            "actual_cost_usd": None,
            "upstream_inference_cost_usd": None,
            "cost_status": "rejected",
            "upstream_rtt_ms": None,
            "ttft_ms": None,
        },
        # 2. Main turn settled 200
        {
            "req_id": "e2",
            "endpoint": "/v1/chat/completions",
            "http_status": 200,
            "ledger_state": "settled",
            "wire_bytes": {"total": 3000, "system": 2000, "tools": 0, "messages": 2500},
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 20,
                "prompt_tokens_details": {"cached_tokens": 40},
                "completion_tokens_details": {"reasoning_tokens": 10},
            },
            "actual_cost_usd": 0.001,
            "upstream_inference_cost_usd": 0.001,
            "cost_status": "captured",
            "upstream_rtt_ms": 500.0,
            "ttft_ms": 120.0,
            "response_provider": "Fireworks",
        },
        # 3. Auxiliary call settled 200
        {
            "req_id": "e3",
            "endpoint": "/v1/chat/completions",
            "http_status": 200,
            "ledger_state": "settled",
            "wire_bytes": {"total": 2500, "system": 2200, "tools": 0, "messages": 2400},
            "usage": {
                "prompt_tokens": 50,
                "completion_tokens": 30,
                "prompt_tokens_details": {"cached_tokens": 10},
                "completion_tokens_details": {"reasoning_tokens": 20},
            },
            "actual_cost_usd": 0.002,
            "upstream_inference_cost_usd": 0.002,
            "cost_status": "captured",
            "upstream_rtt_ms": 600.0,
            "ttft_ms": 200.0,
            "response_provider": "Fireworks",
        },
        # 4. Retry / timeout failure with missing usage and unknown cost
        {
            "req_id": "e4",
            "endpoint": "/v1/chat/completions",
            "http_status": 504,
            "ledger_state": "unsettled_timeout",
            "wire_bytes": {"total": 1000, "system": 0, "tools": 0, "messages": 900},
            "usage": None,
            "actual_cost_usd": None,
            "upstream_inference_cost_usd": None,
            "cost_status": "unknown",
            "upstream_rtt_ms": 900.0,
            "ttft_ms": None,
        },
    ]

    agg = run_s1.aggregate_trial_proxy_events(sample_events)
    tok = agg["tokens"]
    if (tok["prompt_tokens"], tok["cached_tokens"], tok["completion_tokens"], tok["reasoning_tokens"]) != (150, 50, 50, 30):
        return False, f"wrong summed tokens: {tok!r}"
    if abs((agg["actual_cost_usd"] or 0.0) - 0.003) > 1e-12:
        return False, f"wrong summed actual_cost_usd: {agg['actual_cost_usd']!r}"
    if abs((agg["upstream_inference_cost_usd"] or 0.0) - 0.003) > 1e-12:
        return False, f"wrong summed upstream_inference_cost_usd: {agg['upstream_inference_cost_usd']!r}"
    counts = agg["event_counts"]
    if counts.get("total") != 4 or counts.get("settled") != 2 or counts.get("failed_or_rejected") != 2:
        return False, f"wrong event_counts: {counts!r}"
    if counts.get("missing_usage") != 2 or counts.get("unknown_cost") != 1:
        return False, f"wrong missing_usage/unknown_cost counts: {counts!r}"
    if agg["ttft_ms"] != 120.0:
        return False, f"first non-null ttft_ms should be 120.0, got {agg['ttft_ms']!r}"
    return True, f"complete aggregation verified: tokens={tok}, counts={counts}"


# ---------------------------------------------------------------------------
# Defect 4: Explicit per-trial attribution (delayed, overlapping, interrupted)
# ---------------------------------------------------------------------------

class _MockUpstream(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, addr: tuple[str, int]) -> None:
        super().__init__(addr, _MockUpstreamHandler)


class _MockUpstreamHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return

    def do_POST(self) -> None:
        n = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(n).decode("utf-8"))
        msg = str((body.get("messages") or [{}])[-1].get("content") or "")
        if "SLEEP_TIMEOUT" in msg:
            time.sleep(1.2)
            return
        if "SLOW_ASYNC" in msg:
            time.sleep(0.25)
        resp = {
            "id": "gen-attr-test",
            "model": PINNED_MODEL,
            "provider": "Fireworks",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": msg}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": 20,
                "completion_tokens": 10,
                "cost": 0.00001,
                "cost_details": {"upstream_inference_cost": 0.00001},
            },
        }
        out = json.dumps(resp).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(out)


def _post(port: int, path: str, content: str) -> int:
    payload = json.dumps({
        "model": PINNED_MODEL,
        "messages": [{"role": "user", "content": content}],
        "max_tokens": 100,
        "provider": {"only": [PINNED_PROVIDER], "allow_fallbacks": False},
    }).encode("utf-8")
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10.0)
    try:
        conn.request("POST", path, body=payload, headers={
            "Content-Type": "application/json",
            "Content-Length": str(len(payload)),
            "X-OpenRouter-Cache": "false",
        })
        resp = conn.getresponse()
        resp.read()
        return resp.status
    finally:
        conn.close()


def test_defect4_explicit_per_trial_attribution() -> tuple[bool, str]:
    """Verify strict registered execution-identity attribution under delayed, overlapping, interrupted, and spoofed calls."""
    if not hasattr(s1_proxy, "parse_attribution_path"):
        return False, "s1_proxy.parse_attribution_path missing (no explicit per-trial URL routing)"

    with tempfile.TemporaryDirectory(prefix="s1d4_") as td:
        td_path = Path(td)
        up = _MockUpstream(("127.0.0.1", 0))
        up_port = up.server_address[1]
        threading.Thread(target=up.serve_forever, daemon=True).start()

        ledger = s1_proxy.DurableBudgetLedger(td_path / "ledger.sqlite", cap_usd=1.50)
        ev_log = td_path / "events.jsonl"
        proxy = s1_proxy.S1ProxyServer(
            ("127.0.0.1", 0),
            ledger=ledger,
            event_log_path=ev_log,
            api_key=TEST_KEY,
            pinned_model=PINNED_MODEL,
            pinned_provider_tag=PINNED_PROVIDER,
            require_registered_attribution=True,
            upstream_timeout_s=0.4,
            _test_upstream_base_url=f"http://127.0.0.1:{up_port}",
        )
        p_port = proxy.server_address[1]
        threading.Thread(target=proxy.serve_forever, daemon=True).start()

        try:
            # Register authorized execution identities
            proxy.register_trial("trial_A", "Ref-OC")
            proxy.register_trial("trial_B", "CR-0")
            proxy.register_trial("trial_C", "Ref-OC")
            proxy.register_trial("trial_D", "H0-Py")
            proxy.register_trial("trial_E", "H-Stock")
            proxy.register_trial("trial_F", "CR-0")
            proxy.register_daemon_arm("H-Stock")

            # Strict identity rejection checks BEFORE dispatch (missing, unknown, unbound, mismatched)
            for bad_path, label in (
                ("/v1/chat/completions", "missing_identity"),
                ("/t/unregistered_99/v1/chat/completions", "unknown_trial_id"),
                ("/a/rogue_arm/v1/chat/completions", "unknown_daemon_arm"),
                ("/a/H-Stock/v1/chat/completions", "unbound_daemon_arm"),
                ("/t/trial_F/v1/embeddings", "disallowed_prefixed_endpoint"),
                ("/t/..%2F..%2Fetc/v1/chat/completions", "malformed_traversal_trial_id"),
            ):
                st_rej = _post(p_port, bad_path, "SHOULD_REJECT")
                if st_rej != 403:
                    return False, f"{label} ({bad_path}) expected 403, got {st_rej}"

            # Mismatched arm-to-trial binding must fail closed
            mismatch_blocked = False
            try:
                proxy.set_active_arm_trial("H-Stock", "trial_A")  # trial_A belongs to Ref-OC
            except ValueError:
                mismatch_blocked = True
            if not mismatch_blocked:
                return False, "mismatched arm->trial binding was not rejected"

            # Case A: Delayed post-exit async call from trial_A arrives WHILE trial_B executes
            st_a_main = _post(p_port, "/t/trial_A/v1/chat/completions", "A_MAIN")
            t_delayed = threading.Thread(
                target=lambda: _post(p_port, "/t/trial_A/v1/chat/completions", "SLOW_ASYNC_A")
            )
            t_delayed.start()
            time.sleep(0.05)  # trial_A's async call is now in-flight while trial_B runs
            st_b_main = _post(p_port, "/t/trial_B/v1/chat/completions", "B_MAIN")
            t_delayed.join(timeout=5.0)
            if st_a_main != 200 or st_b_main != 200:
                return False, f"delayed test HTTP statuses failed: A={st_a_main} B={st_b_main}"

            # Case B: Overlapping concurrent trials C and D
            results_cd: dict[str, int] = {}
            def _run_c() -> None:
                results_cd["C"] = _post(p_port, "/t/trial_C/v1/chat/completions", "SLOW_ASYNC_C")
            def _run_d() -> None:
                results_cd["D"] = _post(p_port, "/t/trial_D/v1/chat/completions", "D_CONCURRENT")
            tc = threading.Thread(target=_run_c)
            td_thr = threading.Thread(target=_run_d)
            tc.start(); td_thr.start()
            tc.join(timeout=5.0); td_thr.join(timeout=5.0)
            if results_cd.get("C") != 200 or results_cd.get("D") != 200:
                return False, f"overlapping test failed: {results_cd!r}"

            # Case C: Interrupted/timeout execution on daemon arm trial_E retains unsettled row tagged to (trial_E, H-Stock)
            proxy.set_active_arm_trial("H-Stock", "trial_E")
            try:
                st_e = _post(p_port, "/a/H-Stock/v1/chat/completions", "SLEEP_TIMEOUT")
            finally:
                proxy.set_active_arm_trial("H-Stock", None)
            if st_e != 504:
                return False, f"interrupted trial expected 504, got {st_e}"

            # Verify exact event attribution from JSONL & SQLite ledger
            events = [json.loads(line) for line in ev_log.read_text(encoding="utf-8").splitlines() if line.strip()]
            by_trial: dict[str, list[dict[str, Any]]] = {}
            for ev in events:
                by_trial.setdefault(str(ev.get("trial_id")), []).append(ev)

            if len(by_trial.get("trial_A", [])) != 2:
                return False, f"trial_A expected 2 events (main + delayed async), got {len(by_trial.get('trial_A', []))}"
            if len(by_trial.get("trial_B", [])) != 1:
                return False, f"trial_B expected 1 event (0 bleed from trial_A), got {len(by_trial.get('trial_B', []))}"
            if len(by_trial.get("trial_C", [])) != 1 or len(by_trial.get("trial_D", [])) != 1:
                return False, f"overlapping trials C/D misattributed: C={len(by_trial.get('trial_C', []))} D={len(by_trial.get('trial_D', []))}"
            if len(by_trial.get("trial_E", [])) != 1 or by_trial["trial_E"][0].get("ledger_state") != "unsettled_timeout":
                return False, f"interrupted trial_E missing unsettled_timeout event: {by_trial.get('trial_E')}"

            # Check durable SQLite ledger carries (trial_id, arm_id) on trial_E's unsettled row
            import sqlite3
            conn = sqlite3.connect(str(td_path / "ledger.sqlite"))
            rows_e = conn.execute(
                "SELECT trial_id, arm_id, state FROM reservations WHERE trial_id = 'trial_E';"
            ).fetchall()
            conn.close()
            if rows_e != [("trial_E", "H-Stock", "unsettled_timeout")]:
                return False, f"SQLite ledger missing (trial_id, arm_id) attribution for trial_E: {rows_e!r}"

            return True, "registered attribution (missing/unknown/unbound/mismatched rejected 403, delayed async A->2/B->1, concurrent overlap C->1/D->1, interrupted daemon E->unsettled_timeout) verified"
        finally:
            proxy.shutdown(); proxy.server_close()
            up.shutdown(); up.server_close()


def test_legacy_ledger_preserved_fail_closed() -> tuple[bool, str]:
    """Verify read-only legacy schema check fails closed BEFORE mutating PRAGMAs (WAL + non-WAL)."""
    hist_db = HERE / "results" / "2026-12-20-s1" / "s1_budget_ledger.sqlite"
    if not hist_db.is_file():
        return False, f"historical S1 ledger missing at {hist_db}"
    import hashlib
    import sqlite3
    with tempfile.TemporaryDirectory(prefix="s1leg_") as td:
        td_path = Path(td)
        # Case 1: Copy of real historical WAL v1 ledger
        copy_db = td_path / "hist_copy.sqlite"
        shutil.copy2(hist_db, copy_db)
        before_sha = hashlib.sha256(copy_db.read_bytes()).hexdigest()
        refused = False
        try:
            s1_proxy.DurableBudgetLedger(copy_db, cap_usd=1.50)
        except RuntimeError as exc:
            refused = "legacy ledger schema" in str(exc)
        after_sha = hashlib.sha256(copy_db.read_bytes()).hexdigest()
        if not refused or before_sha != after_sha:
            return False, f"Historical WAL v1 ledger failed immutability: refused={refused} sha_match={before_sha == after_sha}"

        # Case 2: Non-WAL (journal_mode=DELETE) legacy v1 ledger -> must NOT convert to WAL or create -wal/-shm
        nonwal_db = td_path / "legacy_nonwal.sqlite"
        c = sqlite3.connect(str(nonwal_db))
        c.execute("PRAGMA journal_mode=DELETE;")
        c.execute("CREATE TABLE ledger_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
        c.execute("INSERT INTO ledger_meta VALUES ('cap_usd', '1.5');")
        c.execute(
            "CREATE TABLE reservations (req_id TEXT PRIMARY KEY, created_at REAL, updated_at REAL, "
            "model TEXT, provider_tag TEXT, endpoint TEXT, candidate_max_usd REAL, state TEXT, "
            "settled_usd REAL, upstream_inference_cost_usd REAL, cost_status TEXT, http_status INTEGER, "
            "response_provider TEXT, cache_status TEXT, detail TEXT);"
        )
        c.commit()
        c.close()
        nw_before = hashlib.sha256(nonwal_db.read_bytes()).hexdigest()
        nw_refused = False
        try:
            s1_proxy.DurableBudgetLedger(nonwal_db, cap_usd=1.50)
        except RuntimeError as exc:
            nw_refused = "legacy ledger schema" in str(exc)
        nw_after = hashlib.sha256(nonwal_db.read_bytes()).hexdigest()
        sidecars = [p.name for p in td_path.iterdir() if p.name.startswith("legacy_nonwal.sqlite-")]
        if not nw_refused or nw_before != nw_after or sidecars:
            return False, f"Non-WAL legacy v1 ledger mutated: refused={nw_refused} sha_match={nw_before == nw_after} sidecars={sidecars}"
        return True, "read-only schema check rejected both historical WAL and non-WAL v1 ledgers with byte-for-byte immutability and zero sidecars"


def test_same_arm_daemon_quiescence_and_transition() -> tuple[bool, str]:
    """Verify same-arm daemon trial transitions enforce quiescence and never misattribute delayed calls."""
    with tempfile.TemporaryDirectory(prefix="s1dq_") as td:
        td_path = Path(td)
        up = _MockUpstream(("127.0.0.1", 0))
        up_port = up.server_address[1]
        threading.Thread(target=up.serve_forever, daemon=True).start()

        ledger = s1_proxy.DurableBudgetLedger(td_path / "ledger.sqlite", cap_usd=1.50)
        ev_log = td_path / "events.jsonl"
        proxy = s1_proxy.S1ProxyServer(
            ("127.0.0.1", 0),
            ledger=ledger,
            event_log_path=ev_log,
            api_key=TEST_KEY,
            pinned_model=PINNED_MODEL,
            pinned_provider_tag=PINNED_PROVIDER,
            require_registered_attribution=True,
            upstream_timeout_s=2.0,
            _test_upstream_base_url=f"http://127.0.0.1:{up_port}",
        )
        p_port = proxy.server_address[1]
        threading.Thread(target=proxy.serve_forever, daemon=True).start()

        try:
            proxy.register_daemon_arm("H-Stock")
            proxy.register_trial("trial_D1", "H-Stock")
            proxy.register_trial("trial_D2", "H-Stock")

            # Bind trial_D1 and launch a slow in-flight daemon request
            proxy.set_active_arm_trial("H-Stock", "trial_D1")
            st_d1_holder: list[int] = []
            t_slow = threading.Thread(
                target=lambda: st_d1_holder.append(_post(p_port, "/a/H-Stock/v1/chat/completions", "SLOW_ASYNC_D1"))
            )
            t_slow.start()
            time.sleep(0.05)  # request is now in flight under trial_D1

            # Trial D1 ends and unbinds; attempting immediate rebind to trial_D2 MUST fail closed
            proxy.set_active_arm_trial("H-Stock", None)
            rebind_blocked = False
            try:
                proxy.set_active_arm_trial("H-Stock", "trial_D2")
            except RuntimeError as exc:
                rebind_blocked = "still in flight" in str(exc)
            if not rebind_blocked:
                t_slow.join(timeout=3.0)
                return False, "rebind to trial_D2 succeeded while prior trial_D1 request was still in flight"

            # A late request arriving while unbound MUST be rejected 403 (never silently attributed to trial_D2)
            st_late = _post(p_port, "/a/H-Stock/v1/chat/completions", "LATE_UNBOUND")
            if st_late != 403:
                t_slow.join(timeout=3.0)
                return False, f"delayed unbound same-arm daemon request expected 403, got {st_late}"

            # Enforced quiescence waits cleanly for trial_D1's in-flight request to finish
            if not proxy.wait_for_arm_quiescence("H-Stock", timeout_s=3.0):
                t_slow.join(timeout=3.0)
                return False, "wait_for_arm_quiescence timed out"
            t_slow.join(timeout=3.0)
            if st_d1_holder != [200]:
                return False, f"trial_D1 slow request failed: {st_d1_holder!r}"

            # Now quiesced -> rebind to trial_D2 succeeds cleanly
            proxy.set_active_arm_trial("H-Stock", "trial_D2")
            try:
                st_d2 = _post(p_port, "/a/H-Stock/v1/chat/completions", "D2_MAIN")
            finally:
                proxy.set_active_arm_trial("H-Stock", None)
            if st_d2 != 200:
                return False, f"trial_D2 request failed: {st_d2}"

            events = [json.loads(line) for line in ev_log.read_text(encoding="utf-8").splitlines() if line.strip()]
            d1_evs = [e for e in events if e.get("trial_id") == "trial_D1"]
            d2_evs = [e for e in events if e.get("trial_id") == "trial_D2"]
            rej_evs = [e for e in events if e.get("http_status") == 403]
            if len(d1_evs) != 1 or len(d2_evs) != 1 or len(rej_evs) != 1:
                return False, f"unexpected attribution counts: D1={len(d1_evs)} D2={len(d2_evs)} rej={len(rej_evs)}"
            return True, "same-arm daemon rebind blocked while in-flight, unbound delayed call rejected 403, quiescence drain + D1/D2 isolation verified"
        finally:
            proxy.shutdown(); proxy.server_close()
            up.shutdown(); up.server_close()


def test_overlapping_upstream_vs_elapsed_wall() -> tuple[bool, str]:
    """Verify cumulative upstream RTT is distinguished from merged union elapsed wall time."""
    # Two overlapping 500 ms requests inside a 700 ms wall window: [1000, 1500] and [1100, 1600]
    base_ns = 1_000_000_000
    overlapping = [
        {
            "endpoint": "/v1/chat/completions", "http_status": 200, "ledger_state": "settled",
            "upstream_start_mono_ns": base_ns, "upstream_end_mono_ns": base_ns + 500_000_000,
            "upstream_rtt_ms": 500.0, "ttft_ms": 100.0, "actual_cost_usd": 0.001, "cost_status": "captured",
            "usage": {"prompt_tokens": 10, "completion_tokens": 5},
        },
        {
            "endpoint": "/v1/chat/completions", "http_status": 200, "ledger_state": "settled",
            "upstream_start_mono_ns": base_ns + 100_000_000, "upstream_end_mono_ns": base_ns + 600_000_000,
            "upstream_rtt_ms": 500.0, "ttft_ms": 150.0, "actual_cost_usd": 0.001, "cost_status": "captured",
            "usage": {"prompt_tokens": 10, "completion_tokens": 5},
        },
    ]
    agg_ov = run_s1.aggregate_trial_proxy_events(overlapping)
    if agg_ov["upstream_cumulative_rtt_ms"] != 1000.0:
        return False, f"expected cumulative 1000.0 ms, got {agg_ov['upstream_cumulative_rtt_ms']}"
    if agg_ov["upstream_union_wall_ms"] != 600.0 or not agg_ov["upstream_overlap_detected"]:
        return False, f"expected union 600.0 ms + overlap=True, got union={agg_ov['upstream_union_wall_ms']} overlap={agg_ov['upstream_overlap_detected']}"
    residual_ms = round(700.0 - agg_ov["upstream_union_wall_ms"], 3)
    if residual_ms != 100.0:
        return False, f"expected positive wall residual 100.0 ms, got {residual_ms}"

    # Two sequential non-overlapping requests: [1000, 1300] and [1400, 1600]
    sequential = [
        {
            "endpoint": "/v1/chat/completions", "http_status": 200, "ledger_state": "settled",
            "upstream_start_mono_ns": base_ns, "upstream_end_mono_ns": base_ns + 300_000_000,
            "upstream_rtt_ms": 300.0, "actual_cost_usd": 0.001, "cost_status": "captured",
        },
        {
            "endpoint": "/v1/chat/completions", "http_status": 200, "ledger_state": "settled",
            "upstream_start_mono_ns": base_ns + 400_000_000, "upstream_end_mono_ns": base_ns + 600_000_000,
            "upstream_rtt_ms": 200.0, "actual_cost_usd": 0.001, "cost_status": "captured",
        },
    ]
    agg_seq = run_s1.aggregate_trial_proxy_events(sequential)
    if agg_seq["upstream_cumulative_rtt_ms"] != 500.0 or agg_seq["upstream_union_wall_ms"] != 500.0 or agg_seq["upstream_overlap_detected"]:
        return False, f"sequential check failed: {agg_seq}"

    return True, "overlapping (cumulative=1000.0ms, union=600.0ms, residual=+100.0ms, overlap=True) and sequential (500.0ms/500.0ms, overlap=False) verified"


def test_fresh_checkout_manifest_portability() -> tuple[bool, str]:
    """Verify tracked manifest files reproduce cleanly from a fresh git archive of HEAD."""
    import hashlib
    with tempfile.TemporaryDirectory(prefix="s1git_") as td:
        export_dir = Path(td) / "checkout"
        export_dir.mkdir()
        p_arch = subprocess.Popen(
            ["git", "archive", "HEAD"],
            cwd=str(REPO_ROOT),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        p_tar = subprocess.Popen(
            ["tar", "-x", "-C", str(export_dir)],
            stdin=p_arch.stdout,
            stderr=subprocess.PIPE,
        )
        assert p_arch.stdout is not None
        p_arch.stdout.close()
        _, tar_err = p_tar.communicate(timeout=30)
        _, arch_err = p_arch.communicate(timeout=30)
        if p_arch.returncode != 0 or p_tar.returncode != 0:
            return False, f"git archive failed: arch={arch_err!r} tar={tar_err!r}"

        # Check historical S1 manifest on fresh checkout: all non-jsonl tracked entries MUST match;
        # gitignored *.jsonl entries are explicitly external local artifacts.
        s1_out = export_dir / "bench" / "phase0" / "results" / "2026-12-20-s1"
        manifest = json.loads((s1_out / "s1_manifest.json").read_text(encoding="utf-8"))
        tracked_checked = 0
        external_missing: list[str] = []
        for fname, meta in manifest["files"].items():
            fp = s1_out / fname
            if fname.endswith(".jsonl"):
                if not fp.exists():
                    external_missing.append(fname)
                continue
            if not fp.is_file():
                return False, f"tracked manifest artifact missing in fresh checkout: {fname}"
            h = hashlib.sha256(fp.read_bytes()).hexdigest()
            if h != meta["sha256"] or fp.stat().st_size != meta["bytes"]:
                return False, f"tracked manifest hash/size mismatch in fresh checkout: {fname}"
            tracked_checked += 1

        # Also verify S0 native-time manifest 100% present & valid in fresh checkout
        s0n_out = export_dir / "bench" / "phase0" / "results" / "2026-12-20-s0-native-time-supplement"
        s0n_man = json.loads((s0n_out / "s0_native_manifest.json").read_text(encoding="utf-8"))
        for art in s0n_man["artifacts"]:
            fname = art["name"]
            fp = s0n_out / fname
            if not fp.is_file():
                return False, f"S0 native-time manifest artifact missing in fresh checkout: {fname}"
            if hashlib.sha256(fp.read_bytes()).hexdigest() != art["sha256"] or fp.stat().st_size != art["size_bytes"]:
                return False, f"S0 native-time manifest hash/size mismatch: {fname}"

        return True, f"fresh checkout verified ({tracked_checked} tracked S1 artifacts + S0 native-time manifest exact; external gitignored JSONL={external_missing})"


def run_all() -> dict[str, Any]:
    checks = {}
    for name, fn in [
        ("defect1_node_shim_resolution", test_defect1_node_shim_resolution),
        ("defect2_hprod_structured_config", test_defect2_hprod_structured_config),
        ("defect3_complete_event_aggregation", test_defect3_complete_event_aggregation),
        ("defect4_explicit_per_trial_attribution", test_defect4_explicit_per_trial_attribution),
        ("same_arm_daemon_quiescence_and_transition", test_same_arm_daemon_quiescence_and_transition),
        ("legacy_ledger_preserved_fail_closed", test_legacy_ledger_preserved_fail_closed),
        ("overlapping_upstream_vs_elapsed_wall", test_overlapping_upstream_vs_elapsed_wall),
        ("fresh_checkout_manifest_portability", test_fresh_checkout_manifest_portability),
    ]:
        ok, detail = fn()
        checks[name] = {"passed": ok, "detail": detail}
    return {"all_passed": all(v["passed"] for v in checks.values()), "checks": checks}


def main() -> int:
    report = run_all()
    print(json.dumps(report, indent=2))
    return 0 if report["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
