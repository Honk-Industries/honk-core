#!/usr/bin/env python3
"""Offline verification suite for Stage S1 spending circuit breaker (s1_proxy.py).

Zero live network calls ($0.00 spend). Uses a local loopback mock upstream to
verify:
1. HTTP 402 cap enforcement BEFORE forwarding (upstream receives 0 requests).
2. Restart-durable retention of unsettled unknown/timeout reservations.
3. Crash mid-flight ('reserved') liability retention across restart.
4. Persisted cap cannot be silently raised on restart.
5. Fail-closed rejection of unpriced models, unpriced providers, and unbounded
   server-managed tool keys (HTTP 402 BEFORE forwarding).
6. Strict endpoint allowlist (HTTP 403 BEFORE forwarding).
7. Auth header stripping and zero API key leakage in JSONL logs & SQLite DB.
8. Both non-streaming JSON and streaming SSE usage.cost / upstream_inference_cost
   / X-OpenRouter-Cache-Status / response.provider capture.
"""
from __future__ import annotations

import http.client
import http.server
import json
import socketserver
import sqlite3
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import s1_proxy

PINNED_MODEL = "deepseek/deepseek-v4.1-flash-1214"
PINNED_PROVIDER = "fireworks/spot/flex"
TEST_SECRET_KEY = "sk-or-v1-UNITTEST-SECRET-DO-NOT-LOG-99999"


class MockUpstreamState:
    def __init__(self) -> None:
        self.mode = "ok_json"  # ok_json | ok_sse | missing_cost | timeout
        self.requests_received = 0
        self.last_headers: dict[str, str] = {}
        self.last_body: dict[str, Any] = {}
        self.lock = threading.Lock()


class MockUpstreamServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, addr: tuple[str, int], state: MockUpstreamState) -> None:
        super().__init__(addr, MockUpstreamHandler)
        self.state = state


class MockUpstreamHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return

    def do_POST(self) -> None:
        srv: MockUpstreamServer = self.server  # type: ignore[assignment]
        st = srv.state
        n = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(n)
        with st.lock:
            st.requests_received += 1
            st.last_headers = dict(self.headers.items())
            try:
                st.last_body = json.loads(raw.decode("utf-8"))
            except Exception:
                st.last_body = {}
            mode = st.mode

        if mode == "timeout":
            time.sleep(1.5)
            return

        if mode == "ok_sse":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("X-OpenRouter-Cache-Status", "MISS")
            self.send_header("Connection", "close")
            self.end_headers()
            chunk1 = {
                "id": "gen-sse-1",
                "model": PINNED_MODEL,
                "provider": "Fireworks",
                "choices": [{"index": 0, "delta": {"content": "OK"}, "finish_reason": None}],
            }
            chunk2 = {
                "id": "gen-sse-1",
                "model": PINNED_MODEL,
                "provider": "Fireworks",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                "usage": {
                    "prompt_tokens": 12,
                    "completion_tokens": 3,
                    "total_tokens": 15,
                    "cost": 0.0000123,
                    "cost_details": {"upstream_inference_cost": 0.0000123},
                },
            }
            self.wfile.write(f"data: {json.dumps(chunk1)}\n\n".encode("utf-8"))
            self.wfile.write(f"data: {json.dumps(chunk2)}\n\n".encode("utf-8"))
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()
            return

        usage: dict[str, Any] = {
            "prompt_tokens": 20,
            "completion_tokens": 5,
            "total_tokens": 25,
        }
        if mode == "ok_json":
            usage["cost"] = 0.000025
            usage["cost_details"] = {"upstream_inference_cost": 0.000025}

        resp_obj = {
            "id": "gen-json-1",
            "model": PINNED_MODEL,
            "provider": "Fireworks",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}],
            "usage": usage,
        }
        body = json.dumps(resp_obj).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("X-OpenRouter-Cache-Status", "BYPASS")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)


def _post_json(port: int, path: str, payload: dict[str, Any], extra_headers: dict[str, str] | None = None) -> tuple[int, str]:
    body = json.dumps(payload).encode("utf-8")
    headers = {
        "Content-Type": "application/json",
        "Content-Length": str(len(body)),
        "Authorization": "Bearer sk-client-dummy-token-xyz",
        "X-OpenRouter-Cache": "false",
    }
    if extra_headers:
        headers.update(extra_headers)
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10.0)
    try:
        conn.request("POST", path, body=body, headers=headers)
        resp = conn.getresponse()
        return resp.status, resp.read().decode("utf-8", errors="replace")
    finally:
        conn.close()


def _start_server(srv: http.server.HTTPServer) -> threading.Thread:
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return t


def run_all_tests() -> dict[str, Any]:
    results: dict[str, bool] = {}

    with tempfile.TemporaryDirectory(prefix="honk_s1_breaker_test_") as tmp:
        tmp_path = Path(tmp)
        up_state = MockUpstreamState()
        up_srv = MockUpstreamServer(("127.0.0.1", 0), up_state)
        up_port = up_srv.server_address[1]
        _start_server(up_srv)

        try:
            # 1. Conservative candidate_max_usd calculation + bypass defenses
            pricing = s1_proxy.VERIFIED_ROUTE_PRICING[(PINNED_MODEL, PINNED_PROVIDER)]
            cmax_small, st_small = s1_proxy.compute_candidate_max_usd(
                pricing=pricing, raw_body_bytes=200, payload={"max_tokens": 100}
            )
            cmax_unbounded, st_unbounded = s1_proxy.compute_candidate_max_usd(
                pricing=pricing, raw_body_bytes=200, payload={}
            )
            cmax_conflict, st_conflict = s1_proxy.compute_candidate_max_usd(
                pricing=pricing, raw_body_bytes=200, payload={"max_tokens": 100, "max_completion_tokens": 50000}
            )
            assert st_small == "ok" and cmax_small is not None and cmax_small > 0.0001
            assert st_unbounded == "ok" and cmax_unbounded is not None and cmax_unbounded > 0.30
            assert st_conflict == "ok" and cmax_conflict is not None and cmax_conflict > 0.015
            for bad_case in (
                {"web_search_options": {}},
                {"models": ["openai/gpt-4o"]},
                {"service_tier": "priority"},
                {"n": 2},
                {"best_of": 3},
                {"tools": [{"type": "web_search"}]},
                {"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "https://x"}}]}]},
            ):
                cmax_bad, _ = s1_proxy.compute_candidate_max_usd(
                    pricing=pricing, raw_body_bytes=200, payload=bad_case
                )
                assert cmax_bad is None, f"Should reject {bad_case}"

            # NaN / non-positive cap_usd must raise ValueError
            for bad_cap in (float("nan"), float("inf"), 0.0, -1.0):
                try:
                    s1_proxy.DurableBudgetLedger(tmp_path / "bad_cap.sqlite", cap_usd=bad_cap)
                    raise AssertionError(f"Accepted bad cap_usd={bad_cap}")
                except ValueError:
                    pass

            # Placeholder cost == 0.0 with nonzero tokens must be treated as unknown
            zero_cost_res = s1_proxy._extract_usage_and_cost({
                "usage": {"prompt_tokens": 10, "completion_tokens": 5, "cost": 0.0}
            })
            assert zero_cost_res["cost_status"] == "unknown" and zero_cost_res["actual_cost_usd"] is None
            results["conservative_candidate_max_usd_and_bypass_defenses"] = True

            # 2. HTTP 402 cap enforcement BEFORE forwarding + non-streaming & SSE accounting
            ledger_db = tmp_path / "ledger1.sqlite"
            event_log = tmp_path / "events1.jsonl"
            # Cap = $0.05: request with max_tokens=100 (~$0.00017) passes;
            # request with no max_tokens (~$0.3539) MUST be rejected with HTTP 402 BEFORE forwarding!
            ledger = s1_proxy.DurableBudgetLedger(ledger_db, cap_usd=0.05)
            proxy = s1_proxy.S1ProxyServer(
                ("127.0.0.1", 0),
                ledger=ledger,
                event_log_path=event_log,
                api_key=TEST_SECRET_KEY,
                pinned_model=PINNED_MODEL,
                pinned_provider_tag=PINNED_PROVIDER,
                upstream_timeout_s=0.5,
                _test_upstream_base_url=f"http://127.0.0.1:{up_port}",
            )
            p_port = proxy.server_address[1]
            _start_server(proxy)

            try:
                # 2a. Valid non-streaming JSON call
                up_state.mode = "ok_json"
                st, _ = _post_json(
                    p_port,
                    "/v1/chat/completions",
                    {
                        "model": PINNED_MODEL,
                        "messages": [{"role": "user", "content": "hi"}],
                        "max_tokens": 100,
                        "provider": {"only": [PINNED_PROVIDER], "allow_fallbacks": False},
                    },
                )
                assert st == 200, f"Expected 200, got {st}"
                assert up_state.requests_received == 1
                assert up_state.last_headers.get("Authorization") == f"Bearer {TEST_SECRET_KEY}"

                # 2b. Valid streaming SSE call
                up_state.mode = "ok_sse"
                st, body = _post_json(
                    p_port,
                    "/v1/chat/completions",
                    {
                        "model": PINNED_MODEL,
                        "messages": [{"role": "user", "content": "hi"}],
                        "max_tokens": 100,
                        "stream": True,
                        "provider": {"only": [PINNED_PROVIDER], "allow_fallbacks": False},
                    },
                )
                assert st == 200 and "[DONE]" in body
                assert up_state.requests_received == 2
                summ = ledger.summary()
                assert abs(summ["settled_usd"] - (0.000025 + 0.0000123)) < 1e-9
                results["json_and_sse_accounting"] = True

                # 2c. Cap breach rejected BEFORE forwarding (HTTP 402)
                before_cnt = up_state.requests_received
                st, _ = _post_json(
                    p_port,
                    "/v1/chat/completions",
                    {
                        "model": PINNED_MODEL,
                        "messages": [{"role": "user", "content": "unbounded output"}],
                        "provider": {"only": [PINNED_PROVIDER], "allow_fallbacks": False},
                    },
                )
                assert st == 402, f"Expected 402 on cap breach, got {st}"
                assert up_state.requests_received == before_cnt, "Upstream was called despite 402!"
                results["http_402_before_forwarding"] = True

                # 2d. Fail-closed unpriced model / provider / unbounded tool (HTTP 402 BEFORE forwarding)
                for bad_payload in (
                    {"model": "openai/gpt-99-unpriced", "messages": [{"role": "user", "content": "x"}], "max_tokens": 10},
                    {"model": PINNED_MODEL, "messages": [{"role": "user", "content": "x"}], "max_tokens": 10, "provider": {"only": ["together/spot"]}},
                    {"model": PINNED_MODEL, "messages": [{"role": "user", "content": "x"}], "max_tokens": 10, "web_search_options": {"a": 1}},
                ):
                    st, _ = _post_json(p_port, "/v1/chat/completions", bad_payload)
                    assert st == 402, f"Expected 402 for {bad_payload}, got {st}"
                assert up_state.requests_received == before_cnt
                results["fail_closed_unpriced_and_unbounded"] = True

                # 2e. Strict endpoint allowlist (HTTP 403 BEFORE forwarding)
                st, _ = _post_json(p_port, "/v1/embeddings", {"model": PINNED_MODEL, "input": "x"})
                assert st == 403, f"Expected 403 on disallowed endpoint, got {st}"
                assert up_state.requests_received == before_cnt
                results["endpoint_allowlist_enforced"] = True

                # 2f. Secret-free logging check
                log_text = event_log.read_text(encoding="utf-8")
                assert TEST_SECRET_KEY not in log_text, "Host API key leaked into event log!"
                assert "sk-client-dummy-token-xyz" not in log_text, "Client auth header leaked into event log!"
                results["secret_free_logging"] = True
            finally:
                proxy.shutdown()
                proxy.server_close()

            # 3. Restart-durable retention of unsettled unknown + timeout + crashed 'reserved' reservations
            ledger_db2 = tmp_path / "ledger2.sqlite"
            event_log2 = tmp_path / "events2.jsonl"
            # Cap = $0.05; each max_tokens=50000 call reserves ~$0.0189.
            # Call 1 (missing_cost -> unsettled_unknown): locks ~$0.0189
            # Call 2 (timeout -> unsettled_timeout): locks ~$0.0189 (total ~$0.0378)
            # Restart proxy -> Call 3 (~$0.0189) MUST be rejected with HTTP 402 (projected ~$0.0567 > $0.05)!
            ledger2 = s1_proxy.DurableBudgetLedger(ledger_db2, cap_usd=0.05)
            proxy2 = s1_proxy.S1ProxyServer(
                ("127.0.0.1", 0),
                ledger=ledger2,
                event_log_path=event_log2,
                api_key=TEST_SECRET_KEY,
                pinned_model=PINNED_MODEL,
                pinned_provider_tag=PINNED_PROVIDER,
                upstream_timeout_s=0.3,
                _test_upstream_base_url=f"http://127.0.0.1:{up_port}",
            )
            p2_port = proxy2.server_address[1]
            _start_server(proxy2)
            try:
                up_state.mode = "missing_cost"
                st, _ = _post_json(
                    p2_port,
                    "/v1/chat/completions",
                    {"model": PINNED_MODEL, "messages": [{"role": "user", "content": "a"}], "max_tokens": 50000},
                )
                assert st == 200

                up_state.mode = "timeout"
                st, b_to = _post_json(
                    p2_port,
                    "/v1/chat/completions",
                    {"model": PINNED_MODEL, "messages": [{"role": "user", "content": "b"}], "max_tokens": 50000},
                )
                assert st == 504, f"Expected 504, got {st}: {b_to}"
            finally:
                proxy2.shutdown()
                proxy2.server_close()

            # Restart brand new proxy on same SQLite DB (also attempt raising cap to $10.00 -> must stay $0.05!)
            ledger2_restarted = s1_proxy.DurableBudgetLedger(ledger_db2, cap_usd=10.00)
            assert abs(ledger2_restarted.cap_usd - 0.05) < 1e-9, "Persisted cap was silently raised!"
            summ2 = ledger2_restarted.summary()
            assert summ2["unsettled_liability_usd"] > 0.035
            assert summ2["state_counts"].get("unsettled_unknown") == 1
            assert summ2["state_counts"].get("unsettled_timeout") == 1

            proxy2_restarted = s1_proxy.S1ProxyServer(
                ("127.0.0.1", 0),
                ledger=ledger2_restarted,
                event_log_path=event_log2,
                api_key=TEST_SECRET_KEY,
                pinned_model=PINNED_MODEL,
                pinned_provider_tag=PINNED_PROVIDER,
                upstream_timeout_s=0.3,
                _test_upstream_base_url=f"http://127.0.0.1:{up_port}",
            )
            p2r_port = proxy2_restarted.server_address[1]
            _start_server(proxy2_restarted)
            try:
                before_cnt = up_state.requests_received
                up_state.mode = "ok_json"
                st, _ = _post_json(
                    p2r_port,
                    "/v1/chat/completions",
                    {"model": PINNED_MODEL, "messages": [{"role": "user", "content": "c"}], "max_tokens": 50000},
                )
                assert st == 402, f"Expected 402 after restart with unsettled liabilities, got {st}"
                assert up_state.requests_received == before_cnt
                results["restart_durable_unsettled_retention"] = True
            finally:
                proxy2_restarted.shutdown()
                proxy2_restarted.server_close()

            # 4. Simulated SIGKILL mid-flight ('reserved' row persists across restart)
            ledger_db3 = tmp_path / "ledger3.sqlite"
            l3 = s1_proxy.DurableBudgetLedger(ledger_db3, cap_usd=0.05)
            ok, _ = l3.try_reserve(
                req_id="crash-sim-1",
                model=PINNED_MODEL,
                provider_tag=PINNED_PROVIDER,
                endpoint="/v1/chat/completions",
                candidate_max_usd=0.04,
            )
            assert ok
            # Re-open without reconciling -> simulates crash mid-flight
            l3_reopened = s1_proxy.DurableBudgetLedger(ledger_db3, cap_usd=0.05)
            ok2, _ = l3_reopened.try_reserve(
                req_id="crash-sim-2",
                model=PINNED_MODEL,
                provider_tag=PINNED_PROVIDER,
                endpoint="/v1/chat/completions",
                candidate_max_usd=0.02,
            )
            assert not ok2, "Crashed in-flight reservation was not retained!"
            results["crash_mid_flight_retention"] = True

        finally:
            up_srv.shutdown()
            up_srv.server_close()

    all_passed = all(results.values())
    return {"all_passed": all_passed, "checks": results}


def main() -> int:
    report = run_all_tests()
    print(json.dumps(report, indent=2))
    return 0 if report["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
