#!/usr/bin/env python3
"""Stage S1 live OpenRouter recording proxy with durable atomic spending breaker.

Zero third-party dependencies (Python 3 stdlib only).
Leaves offline mock_server.py completely untouched.

Safety invariants:
1. Strict upstream allowlist: forwards ONLY to https://openrouter.ai/api/v1
   for allowlisted inference endpoints (/v1/chat/completions, /v1/responses).
2. Durable on-disk atomic pre-dispatch spending reservation circuit breaker
   (SQLite WAL + synchronous=FULL + BEGIN IMMEDIATE) persisting reservations
   and settlements across proxy restarts, timeouts, and crashes.
3. Conservative candidate_max_usd covering ALL billable components (input,
   output, cache read/write, reasoning, service-tier multiplier, per-request
   fee buffer) on a verified bounded model/route pricing table.
4. Fail-closed HTTP 402 BEFORE forwarding if:
   - model or pinned provider route is unpriced / not in verified table,
   - request includes unbounded server-managed multi-generation tools, or
   - settled_usd + in_flight_reserved_usd + unsettled_liability_usd + candidate_max_usd > cap_usd.
5. Post-response reconciliation against provider-settled usage.cost; retains
   unsettled reservations on unknown/timeout/error (never auto-releasing
   unresolved liability).
6. Safe capture policy: strips all auth headers before logging; never logs
   API keys or raw credentials.
"""
from __future__ import annotations

import argparse
import dataclasses
import http.client
import http.server
import json
import math
import os
import re
import socket
import socketserver
import sqlite3
import ssl
import sys
import threading
import time
import urllib.parse
import uuid
from pathlib import Path
from typing import Any

OPENROUTER_ALLOWED_HOST = "openrouter.ai"
OPENROUTER_ALLOWED_PORT = 443
OPENROUTER_PATH_PREFIX = "/api/v1"
ALLOWED_CLIENT_ENDPOINTS = frozenset({"/v1/chat/completions", "/v1/responses"})
ATTRIBUTION_ID_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")


def parse_attribution_path(raw_path: str) -> tuple[str | None, str | None, str, bool]:
    """Parse optional `/t/<trial_id>` or `/a/<arm_id>` attribution prefix fail-closed.

    Returns (trial_id, arm_id, normalized_endpoint, valid).
    Rejects percent-encoded traversal, `..`, or invalid IDs with valid=False.
    """
    if "%" in raw_path or ".." in raw_path:
        return None, None, raw_path, False
    if raw_path.startswith("/t/") or raw_path.startswith("/a/"):
        parts = raw_path.split("/", 3)
        if len(parts) < 4:
            return None, None, raw_path, False
        kind, ident, rest = parts[1], parts[2], "/" + parts[3]
        if not ATTRIBUTION_ID_RE.match(ident) or ident in (".", ".."):
            return None, None, raw_path, False
        if kind == "t":
            return ident, None, rest, True
        return None, ident, rest, True
    return None, None, raw_path, True

SENSITIVE_HEADER_NAMES = frozenset({
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "x-openrouter-api-key",
    "api-key",
    "cookie",
    "set-cookie",
})
MAX_REQUEST_BODY_BYTES = 16 * 1024 * 1024  # 16 MiB guard


def _is_sensitive_header(name: str) -> bool:
    low = name.lower()
    if low in SENSITIVE_HEADER_NAMES:
        return True
    return low.endswith("-key") or low.endswith("-token") or low.endswith("-secret")

# Verified bounded pricing table from OpenRouter /api/v1/models/<id>/endpoints
# (verified live 2026-12-20). All rates in USD per token unless noted.
@dataclasses.dataclass(frozen=True)
class RoutePricingBound:
    model: str
    provider_tag: str
    expected_response_provider: str
    prompt_per_token: float
    completion_per_token: float
    cache_read_per_token: float
    cache_write_per_token: float
    reasoning_per_token: float
    service_tier_multiplier: float
    per_request_fee_usd: float
    max_completion_tokens: int
    safety_margin: float = 1.25


VERIFIED_ROUTE_PRICING: dict[tuple[str, str], RoutePricingBound] = {
    ("deepseek/deepseek-v4.1-flash-1214", "fireworks/spot/flex"): RoutePricingBound(
        model="deepseek/deepseek-v4.1-flash-1214",
        provider_tag="fireworks/spot/flex",
        expected_response_provider="Fireworks",
        prompt_per_token=0.0000000375,
        completion_per_token=0.0000003,
        cache_read_per_token=0.0000000375,  # conservative: bound at full prompt rate
        cache_write_per_token=0.000000046875,  # conservative: 1.25x prompt rate
        reasoning_per_token=0.0000003,  # same as completion
        service_tier_multiplier=1.0,
        per_request_fee_usd=0.0001,  # conservative per-request fee buffer
        max_completion_tokens=943718,
        safety_margin=1.25,
    ),
}

UNBOUNDED_TOOL_KEYS = frozenset({"web_search_options", "plugins", "models", "service_tier"})
DISALLOWED_MULTIMODAL_TYPES = frozenset({"image_url", "input_image", "input_audio", "input_file", "file"})


def _optional_float(value: Any) -> float | None:
    if isinstance(value, bool) or value is None:
        return None
    try:
        v = float(value)
        if math.isnan(v) or math.isinf(v) or v < 0.0:
            return None
        return v
    except (TypeError, ValueError):
        return None


def _optional_int(value: Any) -> int | None:
    if isinstance(value, bool) or value is None:
        return None
    try:
        v = int(value)
        return v if v >= 0 else None
    except (TypeError, ValueError):
        return None


def load_host_openrouter_api_key(env_file: Path | None = None) -> str:
    """Read live OpenRouter API key strictly on host side (outside arm sandbox)."""
    val = os.environ.get("OPENROUTER_API_KEY", "").strip()
    if val:
        return val
    candidates = [env_file] if env_file is not None else [Path.home() / ".hermes" / ".env"]
    for p in candidates:
        if p and p.is_file():
            for raw_line in p.read_text(encoding="utf-8", errors="replace").splitlines():
                line = raw_line.strip()
                if not line or line.startswith("#") or "=" not in line:
                    continue
                k, v = line.split("=", 1)
                if k.strip() == "OPENROUTER_API_KEY":
                    cleaned = v.strip().strip('"').strip("'")
                    if cleaned:
                        return cleaned
    raise RuntimeError("OPENROUTER_API_KEY not found in host environment or ~/.hermes/.env")


def compute_wire_breakdown(payload: dict[str, Any], total_bytes: int) -> dict[str, int]:
    """Decompose serialized request JSON bytes into total, system, tools, messages."""
    def _jlen(obj: Any) -> int:
        if obj is None:
            return 0
        return len(json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))

    system_bytes = 0
    if "instructions" in payload and payload["instructions"]:
        system_bytes += _jlen(payload["instructions"])
    messages = payload.get("messages")
    if isinstance(messages, list):
        for m in messages:
            if isinstance(m, dict) and m.get("role") in ("system", "developer"):
                system_bytes += _jlen(m)
        messages_bytes = _jlen(messages)
    elif "input" in payload:
        inp = payload.get("input")
        if isinstance(inp, list):
            for m in inp:
                if isinstance(m, dict) and m.get("role") in ("system", "developer"):
                    system_bytes += _jlen(m)
        messages_bytes = _jlen(inp)
    else:
        messages_bytes = 0

    tools_bytes = _jlen(payload.get("tools")) if payload.get("tools") else 0
    return {
        "total": int(total_bytes),
        "system": int(system_bytes),
        "tools": int(tools_bytes),
        "messages": int(messages_bytes),
    }


def compute_candidate_max_usd(
    *,
    pricing: RoutePricingBound,
    raw_body_bytes: int,
    payload: dict[str, Any],
) -> tuple[float | None, str]:
    """Compute conservative upper-bound USD cost covering all billable components."""
    for bad_key in UNBOUNDED_TOOL_KEYS:
        if bad_key in payload and payload[bad_key] is not None and payload[bad_key] is not False:
            return None, f"unbounded_server_tool_key:{bad_key}"

    # Reject multi-completion multipliers (n != 1 or best_of != 1).
    for mult_key in ("n", "best_of"):
        if mult_key in payload and payload[mult_key] is not None:
            mv = _optional_int(payload[mult_key])
            if mv != 1:
                return None, f"disallowed_completion_multiplier:{mult_key}={payload[mult_key]!r}"

    # Reject server-side/built-in tool types; allow only client function/namespace/custom tools.
    tools = payload.get("tools")
    if isinstance(tools, list):
        for t in tools:
            if isinstance(t, dict) and t.get("type") not in ("function", "namespace", "custom", None):
                return None, f"disallowed_server_tool_type:{t.get('type')!r}"

    # Reject non-text/multimodal content parts (image_url, input_audio, input_file).
    for container_key in ("messages", "input"):
        items = payload.get(container_key)
        if isinstance(items, list):
            for item in items:
                if not isinstance(item, dict):
                    continue
                content = item.get("content")
                if isinstance(content, list):
                    for part in content:
                        if isinstance(part, dict):
                            ptype = str(part.get("type") or "")
                            if ptype in DISALLOWED_MULTIMODAL_TYPES or any(
                                k in part for k in DISALLOWED_MULTIMODAL_TYPES
                            ):
                                return None, f"disallowed_multimodal_part:{ptype!r}"

    # Strict UTF-8 upper bound: at most 1 token per byte of serialized request body.
    max_input_tokens = max(1, int(raw_body_bytes))

    # Conflicting output caps: take max() (conservative upper bound), then cap at model max.
    req_max_out: int | None = None
    for k in ("max_completion_tokens", "max_tokens", "max_output_tokens"):
        v = _optional_int(payload.get(k))
        if v is not None and v > 0:
            req_max_out = v if req_max_out is None else max(req_max_out, v)

    max_output_tokens = (
        min(req_max_out, pricing.max_completion_tokens)
        if req_max_out is not None
        else pricing.max_completion_tokens
    )

    # Worst-case per-input-token rate across prompt, cache_read, cache_write.
    worst_input_rate = max(
        pricing.prompt_per_token,
        pricing.cache_read_per_token,
        pricing.cache_write_per_token,
    )
    # Worst-case per-output-token rate across completion and reasoning.
    worst_output_rate = max(
        pricing.completion_per_token,
        pricing.reasoning_per_token,
    )

    raw_max = (
        (max_input_tokens * worst_input_rate)
        + (max_output_tokens * worst_output_rate)
    ) * pricing.service_tier_multiplier + pricing.per_request_fee_usd

    candidate_max = round(raw_max * pricing.safety_margin, 8)
    return candidate_max, "ok"


class DurableBudgetLedger:
    """SQLite WAL + synchronous=FULL atomic pre-dispatch spending breaker."""

    def __init__(self, db_path: Path, cap_usd: float) -> None:
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        cap_val = float(cap_usd)
        if not math.isfinite(cap_val) or cap_val <= 0.0:
            raise ValueError(f"cap_usd must be finite and > 0.0, got {cap_usd!r}")
        self.cap_usd = cap_val
        self._lock = threading.Lock()
        self._init_db()

    def _connect(self) -> sqlite3.Connection:
        conn = sqlite3.connect(str(self.db_path), timeout=30.0, isolation_level=None)
        conn.execute("PRAGMA journal_mode=WAL;")
        conn.execute("PRAGMA synchronous=FULL;")
        conn.execute("PRAGMA busy_timeout=30000;")
        return conn

    def _init_db(self) -> None:
        with self._lock:
            # Inspect existing DB strictly read-only (immutable=1 avoids WAL -shm/-wal creation)
            # BEFORE opening read-write or running PRAGMA journal_mode=WAL.
            if self.db_path.exists() and self.db_path.stat().st_size > 0:
                ro_uri = f"file:{urllib.parse.quote(str(self.db_path.resolve()))}?mode=ro&immutable=1"
                ro_conn = sqlite3.connect(ro_uri, uri=True, timeout=5.0)
                try:
                    tables = {
                        r[0]
                        for r in ro_conn.execute(
                            "SELECT name FROM sqlite_master WHERE type='table';"
                        ).fetchall()
                    }
                    if "reservations" in tables:
                        existing_cols = {
                            r[1] for r in ro_conn.execute("PRAGMA table_info(reservations);").fetchall()
                        }
                        if not {"trial_id", "arm_id"}.issubset(existing_cols):
                            raise RuntimeError(
                                f"Refusing to mutate legacy ledger schema at {self.db_path}; use a fresh ledger DB for v2 runs"
                            )
                    if "ledger_meta" in tables:
                        sver_row = ro_conn.execute(
                            "SELECT value FROM ledger_meta WHERE key = 'schema_version';"
                        ).fetchone()
                        if sver_row is not None and sver_row[0] != "s1-ledger-v2":
                            raise RuntimeError(f"Unsupported ledger schema_version: {sver_row[0]!r}")
                finally:
                    ro_conn.close()

            conn = self._connect()
            try:
                conn.execute("BEGIN IMMEDIATE;")
                conn.execute(
                    """
                    CREATE TABLE IF NOT EXISTS ledger_meta (
                        key TEXT PRIMARY KEY,
                        value TEXT NOT NULL
                    );
                    """
                )
                conn.execute(
                    """
                    CREATE TABLE IF NOT EXISTS reservations (
                        req_id TEXT PRIMARY KEY,
                        created_at REAL NOT NULL,
                        updated_at REAL NOT NULL,
                        model TEXT NOT NULL,
                        provider_tag TEXT NOT NULL,
                        endpoint TEXT NOT NULL,
                        candidate_max_usd REAL NOT NULL,
                        state TEXT NOT NULL,
                        settled_usd REAL,
                        upstream_inference_cost_usd REAL,
                        cost_status TEXT,
                        http_status INTEGER,
                        response_provider TEXT,
                        cache_status TEXT,
                        detail TEXT,
                        trial_id TEXT,
                        arm_id TEXT
                    );
                    """
                )
                sver_row = conn.execute(
                    "SELECT value FROM ledger_meta WHERE key = 'schema_version';"
                ).fetchone()
                if sver_row is None:
                    conn.execute(
                        "INSERT INTO ledger_meta (key, value) VALUES ('schema_version', 's1-ledger-v2');"
                    )
                elif sver_row[0] != "s1-ledger-v2":
                    raise RuntimeError(f"Unsupported ledger schema_version: {sver_row[0]!r}")
                row = conn.execute(
                    "SELECT value FROM ledger_meta WHERE key = 'cap_usd';"
                ).fetchone()
                if row is None:
                    conn.execute(
                        "INSERT INTO ledger_meta (key, value) VALUES ('cap_usd', ?);",
                        (repr(self.cap_usd),),
                    )
                else:
                    # Never silently raise cap above persisted cap on restart.
                    persisted_cap = float(row[0])
                    if self.cap_usd > persisted_cap + 1e-12:
                        self.cap_usd = persisted_cap
                conn.execute("COMMIT;")
            except Exception:
                conn.execute("ROLLBACK;")
                raise
            finally:
                conn.close()

    def summary(self) -> dict[str, Any]:
        with self._lock:
            conn = self._connect()
            try:
                rows = conn.execute(
                    "SELECT state, candidate_max_usd, settled_usd FROM reservations;"
                ).fetchall()
            finally:
                conn.close()
        settled_usd = 0.0
        in_flight_reserved_usd = 0.0
        unsettled_liability_usd = 0.0
        counts: dict[str, int] = {}
        for state, cand, settled in rows:
            counts[state] = counts.get(state, 0) + 1
            if state == "settled":
                settled_usd += float(settled or 0.0)
            elif state == "reserved":
                in_flight_reserved_usd += float(cand or 0.0)
            elif state in ("unsettled_unknown", "unsettled_timeout", "unsettled_error"):
                unsettled_liability_usd += float(cand or 0.0)
        committed = settled_usd + in_flight_reserved_usd + unsettled_liability_usd
        return {
            "cap_usd": round(self.cap_usd, 8),
            "settled_usd": round(settled_usd, 8),
            "in_flight_reserved_usd": round(in_flight_reserved_usd, 8),
            "unsettled_liability_usd": round(unsettled_liability_usd, 8),
            "total_committed_usd": round(committed, 8),
            "remaining_usd": round(max(0.0, self.cap_usd - committed), 8),
            "state_counts": counts,
        }

    def try_reserve(
        self,
        *,
        req_id: str,
        model: str,
        provider_tag: str,
        endpoint: str,
        candidate_max_usd: float,
        trial_id: str | None = None,
        arm_id: str | None = None,
    ) -> tuple[bool, dict[str, Any]]:
        """Atomically check cap and persist pre-dispatch reservation on disk."""
        now = time.time()
        with self._lock:
            conn = self._connect()
            try:
                conn.execute("BEGIN IMMEDIATE;")
                rows = conn.execute(
                    "SELECT state, candidate_max_usd, settled_usd FROM reservations;"
                ).fetchall()
                settled = 0.0
                in_flight = 0.0
                unsettled = 0.0
                for state, cand, s_usd in rows:
                    if state == "settled":
                        settled += float(s_usd or 0.0)
                    elif state == "reserved":
                        in_flight += float(cand or 0.0)
                    elif state in ("unsettled_unknown", "unsettled_timeout", "unsettled_error"):
                        unsettled += float(cand or 0.0)

                committed = settled + in_flight + unsettled
                projected = committed + candidate_max_usd
                if projected > self.cap_usd + 1e-12:
                    conn.execute(
                        """
                        INSERT INTO reservations (
                            req_id, created_at, updated_at, model, provider_tag, endpoint,
                            candidate_max_usd, state, cost_status, http_status, detail,
                            trial_id, arm_id
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, 'rejected_402', 'rejected', 402, ?, ?, ?);
                        """,
                        (
                            req_id, now, now, model, provider_tag, endpoint,
                            candidate_max_usd,
                            f"projected={projected:.8f} > cap={self.cap_usd:.8f}",
                            trial_id, arm_id,
                        ),
                    )
                    conn.execute("COMMIT;")
                    return False, {
                        "settled_usd": round(settled, 8),
                        "in_flight_reserved_usd": round(in_flight, 8),
                        "unsettled_liability_usd": round(unsettled, 8),
                        "candidate_max_usd": round(candidate_max_usd, 8),
                        "projected_usd": round(projected, 8),
                        "cap_usd": round(self.cap_usd, 8),
                    }

                conn.execute(
                    """
                    INSERT INTO reservations (
                        req_id, created_at, updated_at, model, provider_tag, endpoint,
                        candidate_max_usd, state, cost_status, detail, trial_id, arm_id
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, 'reserved', 'in_flight', 'pre_dispatch_reserved', ?, ?);
                    """,
                    (req_id, now, now, model, provider_tag, endpoint, candidate_max_usd, trial_id, arm_id),
                )
                conn.execute("COMMIT;")
                return True, {
                    "settled_usd": round(settled, 8),
                    "in_flight_reserved_usd": round(in_flight + candidate_max_usd, 8),
                    "unsettled_liability_usd": round(unsettled, 8),
                    "candidate_max_usd": round(candidate_max_usd, 8),
                    "projected_usd": round(projected, 8),
                    "cap_usd": round(self.cap_usd, 8),
                }
            except Exception:
                conn.execute("ROLLBACK;")
                raise
            finally:
                conn.close()

    def record_rejected(
        self,
        *,
        req_id: str,
        model: str,
        provider_tag: str,
        endpoint: str,
        state: str,
        http_status: int,
        detail: str,
        trial_id: str | None = None,
        arm_id: str | None = None,
    ) -> None:
        now = time.time()
        with self._lock:
            conn = self._connect()
            try:
                conn.execute("BEGIN IMMEDIATE;")
                conn.execute(
                    """
                    INSERT INTO reservations (
                        req_id, created_at, updated_at, model, provider_tag, endpoint,
                        candidate_max_usd, state, cost_status, http_status, detail,
                        trial_id, arm_id
                    ) VALUES (?, ?, ?, ?, ?, ?, 0.0, ?, 'rejected', ?, ?, ?, ?);
                    """,
                    (req_id, now, now, model, provider_tag, endpoint, state, http_status, detail, trial_id, arm_id),
                )
                conn.execute("COMMIT;")
            except Exception:
                conn.execute("ROLLBACK;")
                raise
            finally:
                conn.close()

    def reconcile(
        self,
        *,
        req_id: str,
        settled_usd: float | None,
        upstream_inference_cost_usd: float | None,
        cost_status: str,
        http_status: int | None,
        response_provider: str | None,
        cache_status: str | None,
        failure_state: str = "unsettled_unknown",
        detail: str = "",
    ) -> str:
        """Reconcile a reserved request; retain unsettled liability on unknown/timeout/error."""
        now = time.time()
        if cost_status == "captured" and settled_usd is not None:
            new_state = "settled"
        else:
            new_state = failure_state
            settled_usd = None
        with self._lock:
            conn = self._connect()
            try:
                conn.execute("BEGIN IMMEDIATE;")
                conn.execute(
                    """
                    UPDATE reservations
                    SET updated_at = ?,
                        state = ?,
                        settled_usd = ?,
                        upstream_inference_cost_usd = ?,
                        cost_status = ?,
                        http_status = ?,
                        response_provider = ?,
                        cache_status = ?,
                        detail = ?
                    WHERE req_id = ?;
                    """,
                    (
                        now,
                        new_state,
                        settled_usd,
                        upstream_inference_cost_usd,
                        cost_status,
                        http_status,
                        response_provider,
                        cache_status,
                        detail,
                        req_id,
                    ),
                )
                conn.execute("COMMIT;")
            except Exception:
                conn.execute("ROLLBACK;")
                raise
            finally:
                conn.close()
        return new_state


def _extract_usage_and_cost(obj: dict[str, Any]) -> dict[str, Any]:
    usage = obj.get("usage")
    if not isinstance(usage, dict):
        return {
            "usage": None,
            "actual_cost_usd": None,
            "upstream_inference_cost_usd": None,
            "cost_status": "unknown",
        }
    cost = _optional_float(usage.get("cost"))
    cost_details = usage.get("cost_details")
    upstream_cost = (
        _optional_float(cost_details.get("upstream_inference_cost"))
        if isinstance(cost_details, dict)
        else None
    )
    pt = _optional_int(usage.get("prompt_tokens")) or _optional_int(usage.get("input_tokens")) or 0
    ct = _optional_int(usage.get("completion_tokens")) or _optional_int(usage.get("output_tokens")) or 0
    # On paid routes, treat placeholder cost == 0.0 with nonzero tokens as unknown (fail closed).
    if cost is not None and cost == 0.0 and (pt + ct) > 0:
        cost = None
    cost_status = "captured" if cost is not None else "unknown"
    return {
        "usage": usage,
        "actual_cost_usd": cost,
        "upstream_inference_cost_usd": upstream_cost,
        "cost_status": cost_status,
    }


def _parse_sse_bytes(raw_sse: bytes) -> tuple[dict[str, Any] | None, str | None, str | None]:
    """Extract final usage, provider, and model from buffered SSE response bytes."""
    usage_obj: dict[str, Any] | None = None
    provider: str | None = None
    model: str | None = None
    data_lines: list[str] = []

    def _flush() -> None:
        nonlocal usage_obj, provider, model
        if not data_lines:
            return
        raw_data = "\n".join(data_lines).strip()
        data_lines.clear()
        if not raw_data or raw_data == "[DONE]":
            return
        try:
            obj = json.loads(raw_data)
        except Exception:
            return
        if not isinstance(obj, dict):
            return
        if isinstance(obj.get("provider"), str):
            provider = obj["provider"]
        if isinstance(obj.get("model"), str):
            model = obj["model"]
        if isinstance(obj.get("usage"), dict):
            usage_obj = obj["usage"]
        # Responses API SSE wraps response in {"type": "response.completed", "response": {...}}
        resp_inner = obj.get("response")
        if isinstance(resp_inner, dict):
            if isinstance(resp_inner.get("provider"), str):
                provider = resp_inner["provider"]
            if isinstance(resp_inner.get("model"), str):
                model = resp_inner["model"]
            if isinstance(resp_inner.get("usage"), dict):
                usage_obj = resp_inner["usage"]

    for raw_line in raw_sse.splitlines():
        line = raw_line.decode("utf-8", errors="replace").rstrip("\r\n")
        if line == "":
            _flush()
        elif line.startswith("data:"):
            data_lines.append(line[5:].lstrip(" "))
    _flush()
    return usage_obj, provider, model


class S1ProxyServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(
        self,
        server_address: tuple[str, int],
        *,
        ledger: DurableBudgetLedger,
        event_log_path: Path,
        api_key: str,
        pinned_model: str,
        pinned_provider_tag: str,
        enforce_pinned_route: bool = True,
        require_registered_attribution: bool = False,
        pricing_table: dict[tuple[str, str], RoutePricingBound] | None = None,
        upstream_timeout_s: float = 90.0,
        _test_upstream_base_url: str | None = None,
    ) -> None:
        super().__init__(server_address, S1ProxyHandler)
        self.ledger = ledger
        self.event_log_path = Path(event_log_path)
        self.event_log_path.parent.mkdir(parents=True, exist_ok=True)
        self.api_key = api_key
        self.pinned_model = pinned_model
        self.pinned_provider_tag = pinned_provider_tag
        self.enforce_pinned_route = enforce_pinned_route
        self.require_registered_attribution = bool(require_registered_attribution)
        self.pricing_table = pricing_table if pricing_table is not None else VERIFIED_ROUTE_PRICING
        self.upstream_timeout_s = float(upstream_timeout_s)
        self._test_upstream_base_url = _test_upstream_base_url
        self._log_lock = threading.Lock()
        self._attr_lock = threading.Lock()
        self._attr_cond = threading.Condition(self._attr_lock)
        self._registered_trials: dict[str, str] = {}  # trial_id -> arm_id
        self._registered_daemon_arms: set[str] = set()
        self._active_arm_trials: dict[str, str] = {}  # arm_id -> active trial_id
        self._arm_in_flight: dict[str, int] = {}  # arm_id -> count of active in-flight daemon requests

    def register_trial(self, trial_id: str, arm_id: str) -> None:
        """Register an authorized execution identity `(trial_id, arm_id)` before dispatch."""
        if not ATTRIBUTION_ID_RE.match(trial_id) or not ATTRIBUTION_ID_RE.match(arm_id):
            raise ValueError(f"Invalid attribution identity: trial_id={trial_id!r}, arm_id={arm_id!r}")
        with self._attr_lock:
            existing = self._registered_trials.get(trial_id)
            if existing is not None and existing != arm_id:
                raise ValueError(f"Conflicting registration for trial_id={trial_id!r}: {existing!r} vs {arm_id!r}")
            self._registered_trials[trial_id] = arm_id

    def register_daemon_arm(self, arm_id: str) -> None:
        if not ATTRIBUTION_ID_RE.match(arm_id):
            raise ValueError(f"Invalid daemon arm_id: {arm_id!r}")
        with self._attr_lock:
            self._registered_daemon_arms.add(arm_id)

    def wait_for_arm_quiescence(self, arm_id: str, timeout_s: float = 5.0) -> bool:
        """Wait until all in-flight proxy requests attributed to daemon `arm_id` have finished."""
        deadline = time.monotonic() + max(0.0, float(timeout_s))
        with self._attr_cond:
            while self._arm_in_flight.get(arm_id, 0) > 0:
                remaining = deadline - time.monotonic()
                if remaining <= 0.0:
                    return False
                self._attr_cond.wait(timeout=remaining)
            return True

    def set_active_arm_trial(self, arm_id: str, trial_id: str | None) -> None:
        """Bind or clear the active trial_id for a registered persistent daemon arm.

        Enforces quiescence before rebinding: refuses to bind a new trial while any prior
        in-flight request on the same daemon arm has not yet completed.
        """
        with self._attr_cond:
            if trial_id is None:
                self._active_arm_trials.pop(arm_id, None)
                return
            in_flight = self._arm_in_flight.get(arm_id, 0)
            if in_flight > 0:
                raise RuntimeError(
                    f"Cannot rebind daemon arm {arm_id!r} to {trial_id!r}: {in_flight} prior request(s) still in flight"
                )
            reg_arm = self._registered_trials.get(trial_id)
            if reg_arm != arm_id:
                raise ValueError(f"Cannot bind trial_id={trial_id!r} (arm={reg_arm!r}) to arm_id={arm_id!r}")
            self._active_arm_trials[arm_id] = trial_id

    def begin_arm_request(self, arm_id: str | None) -> None:
        if not arm_id:
            return
        with self._attr_cond:
            self._arm_in_flight[arm_id] = self._arm_in_flight.get(arm_id, 0) + 1

    def end_arm_request(self, arm_id: str | None) -> None:
        if not arm_id:
            return
        with self._attr_cond:
            cur = self._arm_in_flight.get(arm_id, 0)
            if cur <= 1:
                self._arm_in_flight.pop(arm_id, None)
                self._attr_cond.notify_all()
            else:
                self._arm_in_flight[arm_id] = cur - 1

    def validate_and_acquire_attribution(
        self, trial_id: str | None, arm_id: str | None
    ) -> tuple[str | None, str | None, str | None, bool]:
        """Atomically validate execution identity and acquire daemon in-flight slot if valid.

        Returns (resolved_trial_id, resolved_arm_id, error_reason_or_None, acquired_daemon_slot).
        """
        with self._attr_cond:
            if arm_id is not None and trial_id is None:
                if self.require_registered_attribution and arm_id not in self._registered_daemon_arms:
                    return None, arm_id, f"unknown_daemon_arm:{arm_id}", False
                active_tid = self._active_arm_trials.get(arm_id)
                if active_tid is None:
                    if self.require_registered_attribution:
                        return None, arm_id, f"missing_active_trial_for_arm:{arm_id}", False
                    self._arm_in_flight[arm_id] = self._arm_in_flight.get(arm_id, 0) + 1
                    return None, arm_id, None, True
                reg_arm = self._registered_trials.get(active_tid)
                if reg_arm != arm_id:
                    return active_tid, arm_id, f"mismatched_arm_trial:{arm_id}!={reg_arm}", False
                self._arm_in_flight[arm_id] = self._arm_in_flight.get(arm_id, 0) + 1
                return active_tid, arm_id, None, True

            if trial_id is not None:
                if self.require_registered_attribution:
                    reg_arm = self._registered_trials.get(trial_id)
                    if reg_arm is None:
                        return trial_id, arm_id, f"unknown_trial_id:{trial_id}", False
                    if arm_id is not None and arm_id != reg_arm:
                        return trial_id, arm_id, f"mismatched_trial_arm:{trial_id}:{arm_id}!={reg_arm}", False
                    return trial_id, reg_arm, None, False
                return trial_id, self._registered_trials.get(trial_id, arm_id), None, False

            if self.require_registered_attribution:
                return None, None, "missing_attribution_identity", False
            return None, None, None, False

    def append_event(self, event: dict[str, Any]) -> None:
        line = json.dumps(event, ensure_ascii=False, separators=(",", ":")) + "\n"
        with self._log_lock:
            with self.event_log_path.open("a", encoding="utf-8") as fh:
                fh.write(line)
                fh.flush()

    def open_upstream_connection(self, client_path: str) -> tuple[http.client.HTTPConnection, str]:
        """Open connection strictly to allowlisted OpenRouter host (or explicit test loopback)."""
        if self._test_upstream_base_url is not None:
            parsed = urllib.parse.urlsplit(self._test_upstream_base_url.rstrip("/"))
            if parsed.hostname not in ("127.0.0.1", "localhost"):
                raise RuntimeError(f"Test upstream must be loopback, got {parsed.hostname!r}")
            port = parsed.port or 80
            conn = http.client.HTTPConnection(parsed.hostname, port, timeout=self.upstream_timeout_s)
            return conn, parsed.path.rstrip("/") + client_path

        # Production path: strictly pinned to https://openrouter.ai/api/v1/...
        suffix = client_path[len("/v1"):]  # e.g. /chat/completions or /responses
        upstream_path = OPENROUTER_PATH_PREFIX + suffix
        conn = http.client.HTTPSConnection(
            OPENROUTER_ALLOWED_HOST,
            OPENROUTER_ALLOWED_PORT,
            timeout=self.upstream_timeout_s,
            context=ssl.create_default_context(),
        )
        return conn, upstream_path


class S1ProxyHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return  # suppress stderr noise

    def _send_json(self, status: int, obj: dict[str, Any]) -> None:
        body = json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        srv: S1ProxyServer = self.server  # type: ignore[assignment]
        parsed = urllib.parse.urlsplit(self.path)
        if parsed.path == "/health":
            self._send_json(200, {"status": "ok", "ledger": srv.ledger.summary()})
            return
        self._send_json(403, {"error": {"message": f"Disallowed GET path: {parsed.path}"}})

    def do_POST(self) -> None:
        srv: S1ProxyServer = self.server  # type: ignore[assignment]
        req_id = f"s1-{uuid.uuid4().hex[:16]}"
        ts = time.time()
        parsed = urllib.parse.urlsplit(self.path)
        raw_path = parsed.path
        parsed_tid, parsed_arm, client_path, attr_valid = parse_attribution_path(raw_path)
        trial_id, arm_id, attr_err, acquired_daemon_slot = srv.validate_and_acquire_attribution(
            parsed_tid, parsed_arm
        )
        try:
            self._handle_post(
                srv=srv,
                req_id=req_id,
                ts=ts,
                raw_path=raw_path,
                client_path=client_path,
                trial_id=trial_id,
                arm_id=arm_id,
                attr_valid=attr_valid,
                attr_err=attr_err,
            )
        finally:
            if acquired_daemon_slot:
                srv.end_arm_request(arm_id)

    def _handle_post(
        self,
        *,
        srv: S1ProxyServer,
        req_id: str,
        ts: float,
        raw_path: str,
        client_path: str,
        trial_id: str | None,
        arm_id: str | None,
        attr_valid: bool,
        attr_err: str | None,
    ) -> None:

        # 1. Strict attribution validation & endpoint allowlist (fail closed before dispatch)
        if not attr_valid or attr_err is not None or client_path not in ALLOWED_CLIENT_ENDPOINTS:
            if not attr_valid:
                rej_detail = f"invalid_attribution_path:{raw_path}"
            elif client_path not in ALLOWED_CLIENT_ENDPOINTS:
                rej_detail = f"disallowed_endpoint:{client_path}"
            else:
                rej_detail = f"attribution_rejected:{attr_err}"
            srv.ledger.record_rejected(
                req_id=req_id,
                model="unknown",
                provider_tag="unknown",
                endpoint=client_path,
                state="rejected_route",
                http_status=403,
                detail=rej_detail,
                trial_id=trial_id,
                arm_id=arm_id,
            )
            srv.append_event({
                "req_id": req_id,
                "timestamp": ts,
                "trial_id": trial_id,
                "arm_id": arm_id,
                "endpoint": client_path,
                "http_status": 403,
                "ledger_state": "rejected_route",
                "detail": rej_detail,
            })
            self._send_json(403, {"error": {"message": f"Rejected before dispatch: {rej_detail}"}})
            return

        # 2. Read request body (bounded by MAX_REQUEST_BODY_BYTES)
        content_len = _optional_int(self.headers.get("Content-Length"))
        if content_len is None:
            self._send_json(411, {"error": {"message": "Content-Length required"}})
            return
        if content_len > MAX_REQUEST_BODY_BYTES:
            self._send_json(413, {"error": {"message": f"Request body too large: {content_len} > {MAX_REQUEST_BODY_BYTES}"}})
            return
        raw_body = self.rfile.read(content_len)
        try:
            payload = json.loads(raw_body.decode("utf-8"))
            if not isinstance(payload, dict):
                raise ValueError("JSON body must be an object")
        except Exception as exc:
            self._send_json(400, {"error": {"message": f"Invalid JSON body: {exc}"}})
            return

        wire_bytes = compute_wire_breakdown(payload, len(raw_body))
        client_model = str(payload.get("model") or "")
        client_stream = bool(payload.get("stream", False))
        client_provider = payload.get("provider")
        client_cache_header = self.headers.get("X-OpenRouter-Cache")

        # 3. Inspect client routing vs pinned route & record discrepancies
        discrepancies: list[str] = []
        proxy_injected_pin = False

        if client_model != srv.pinned_model:
            srv.ledger.record_rejected(
                req_id=req_id,
                model=client_model or "missing",
                provider_tag=srv.pinned_provider_tag,
                endpoint=client_path,
                state="rejected_unpriced",
                http_status=402,
                detail=f"model_mismatch:client={client_model!r} pinned={srv.pinned_model!r}",
                trial_id=trial_id,
                arm_id=arm_id,
            )
            srv.append_event({
                "req_id": req_id,
                "timestamp": ts,
                "trial_id": trial_id,
                "arm_id": arm_id,
                "endpoint": client_path,
                "wire_bytes": wire_bytes,
                "client_model": client_model,
                "http_status": 402,
                "ledger_state": "rejected_unpriced",
                "detail": f"model_mismatch:{client_model!r}",
            })
            self._send_json(402, {"error": {"message": f"Unpriced or non-pinned model: {client_model!r}"}})
            return

        # Determine effective provider tag
        effective_provider_tag = srv.pinned_provider_tag
        if isinstance(client_provider, dict):
            c_only = client_provider.get("only")
            c_fallbacks = client_provider.get("allow_fallbacks")
            if c_only != [srv.pinned_provider_tag]:
                if c_only is not None:
                    # Client explicitly asked for a different provider -> fail closed!
                    srv.ledger.record_rejected(
                        req_id=req_id,
                        model=client_model,
                        provider_tag=str(c_only),
                        endpoint=client_path,
                        state="rejected_unpriced",
                        http_status=402,
                        detail=f"provider_mismatch:client={c_only!r}",
                        trial_id=trial_id,
                        arm_id=arm_id,
                    )
                    srv.append_event({
                        "req_id": req_id,
                        "timestamp": ts,
                        "trial_id": trial_id,
                        "arm_id": arm_id,
                        "endpoint": client_path,
                        "wire_bytes": wire_bytes,
                        "client_model": client_model,
                        "client_provider": client_provider,
                        "http_status": 402,
                        "ledger_state": "rejected_unpriced",
                        "detail": f"provider_mismatch:{c_only!r}",
                    })
                    self._send_json(402, {"error": {"message": f"Unpriced/non-pinned provider.only: {c_only!r}"}})
                    return
                discrepancies.append("client_omitted_provider_only")
            if c_fallbacks is not False:
                discrepancies.append(f"client_allow_fallbacks={c_fallbacks!r}")
        else:
            discrepancies.append("client_omitted_provider_object")

        if (client_cache_header or "").lower() != "false":
            discrepancies.append(f"client_cache_header={client_cache_header!r}")

        # 4. Lookup verified pricing bound (fail-closed if missing)
        pricing_key = (client_model, effective_provider_tag)
        pricing = srv.pricing_table.get(pricing_key)
        if pricing is None:
            srv.ledger.record_rejected(
                req_id=req_id,
                model=client_model,
                provider_tag=effective_provider_tag,
                endpoint=client_path,
                state="rejected_unpriced",
                http_status=402,
                detail=f"missing_pricing_bound:{pricing_key!r}",
                trial_id=trial_id,
                arm_id=arm_id,
            )
            srv.append_event({
                "req_id": req_id,
                "timestamp": ts,
                "trial_id": trial_id,
                "arm_id": arm_id,
                "endpoint": client_path,
                "wire_bytes": wire_bytes,
                "client_model": client_model,
                "http_status": 402,
                "ledger_state": "rejected_unpriced",
                "detail": "missing_pricing_bound",
            })
            self._send_json(402, {"error": {"message": f"No verified pricing bound for {pricing_key!r}"}})
            return

        # 5. Compute conservative candidate_max_usd
        candidate_max_usd, bound_status = compute_candidate_max_usd(
            pricing=pricing,
            raw_body_bytes=len(raw_body),
            payload=payload,
        )
        if candidate_max_usd is None:
            srv.ledger.record_rejected(
                req_id=req_id,
                model=client_model,
                provider_tag=effective_provider_tag,
                endpoint=client_path,
                state="rejected_unpriced",
                http_status=402,
                detail=bound_status,
                trial_id=trial_id,
                arm_id=arm_id,
            )
            srv.append_event({
                "req_id": req_id,
                "timestamp": ts,
                "trial_id": trial_id,
                "arm_id": arm_id,
                "endpoint": client_path,
                "wire_bytes": wire_bytes,
                "client_model": client_model,
                "http_status": 402,
                "ledger_state": "rejected_unpriced",
                "detail": bound_status,
            })
            self._send_json(402, {"error": {"message": f"Unbounded request rejected: {bound_status}"}})
            return

        # 6. Atomic durable pre-dispatch reservation (reject HTTP 402 BEFORE forwarding)
        reserved_ok, res_info = srv.ledger.try_reserve(
            req_id=req_id,
            model=client_model,
            provider_tag=effective_provider_tag,
            endpoint=client_path,
            candidate_max_usd=candidate_max_usd,
            trial_id=trial_id,
            arm_id=arm_id,
        )
        if not reserved_ok:
            srv.append_event({
                "req_id": req_id,
                "timestamp": ts,
                "trial_id": trial_id,
                "arm_id": arm_id,
                "endpoint": client_path,
                "wire_bytes": wire_bytes,
                "client_model": client_model,
                "candidate_max_usd": candidate_max_usd,
                "http_status": 402,
                "ledger_state": "rejected_402",
                "ledger_snapshot": res_info,
            })
            self._send_json(
                402,
                {
                    "error": {
                        "message": "Stage S1 spending circuit breaker tripped before dispatch",
                        "ledger": res_info,
                    }
                },
            )
            return

        # 7. Prepare upstream payload (replace provider object wholesale when pinning)
        upstream_payload = dict(payload)
        if srv.enforce_pinned_route:
            if discrepancies or set((upstream_payload.get("provider") or {}).keys()) - {"only", "allow_fallbacks"}:
                upstream_payload["provider"] = {
                    "only": [srv.pinned_provider_tag],
                    "allow_fallbacks": False,
                }
                proxy_injected_pin = True
        upstream_body = json.dumps(upstream_payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")

        upstream_headers = {
            "Content-Type": "application/json",
            "Accept": self.headers.get("Accept") or ("text/event-stream" if client_stream else "application/json"),
            "Authorization": f"Bearer {srv.api_key}",
            "Content-Length": str(len(upstream_body)),
            "X-OpenRouter-Cache": "false",
            "HTTP-Referer": "https://honk-core.local/phase0-s1",
            "X-Title": "honk-core-phase0-s1",
        }

        # 8. Forward to allowlisted upstream
        t0_ns = time.monotonic_ns()
        ttft_ms: float | None = None
        http_status: int | None = None
        cache_status: str | None = None
        response_provider: str | None = None
        response_model: str | None = None
        usage_info: dict[str, Any] = {
            "usage": None,
            "actual_cost_usd": None,
            "upstream_inference_cost_usd": None,
            "cost_status": "unknown",
        }
        failure_state = "unsettled_unknown"
        detail = ""
        headers_sent = False
        deferred_response: tuple[int, str, str | None, bytes] | None = None
        conn: http.client.HTTPConnection | None = None

        try:
            conn, upstream_path = srv.open_upstream_connection(client_path)
            conn.request("POST", upstream_path, body=upstream_body, headers=upstream_headers)
            resp = conn.getresponse()
            http_status = resp.status
            cache_status = resp.getheader("X-OpenRouter-Cache-Status")
            resp_ct = resp.getheader("Content-Type") or "application/json"

            if client_stream and "text/event-stream" in resp_ct.lower() and 200 <= http_status < 300:
                self.send_response(http_status)
                self.send_header("Content-Type", resp_ct)
                self.send_header("Cache-Control", "no-cache")
                if cache_status is not None:
                    self.send_header("X-OpenRouter-Cache-Status", cache_status)
                self.send_header("Connection", "close")
                self.end_headers()
                headers_sent = True

                chunks: list[bytes] = []
                while True:
                    line = resp.readline()
                    if not line:
                        break
                    if ttft_ms is None and line.startswith(b"data:"):
                        ttft_ms = (time.monotonic_ns() - t0_ns) / 1e6
                    chunks.append(line)
                    try:
                        self.wfile.write(line)
                        self.wfile.flush()
                    except BrokenPipeError:
                        pass
                raw_resp = b"".join(chunks)
                usage_obj, response_provider, response_model = _parse_sse_bytes(raw_resp)
                usage_info = _extract_usage_and_cost({"usage": usage_obj})
            else:
                raw_resp = resp.read()
                ttft_ms = (time.monotonic_ns() - t0_ns) / 1e6
                try:
                    resp_obj = json.loads(raw_resp.decode("utf-8", errors="replace"))
                    if isinstance(resp_obj, dict):
                        if isinstance(resp_obj.get("provider"), str):
                            response_provider = resp_obj["provider"]
                        if isinstance(resp_obj.get("model"), str):
                            response_model = resp_obj["model"]
                        usage_info = _extract_usage_and_cost(resp_obj)
                except Exception as exc:
                    detail = f"response_json_parse_error:{exc}"

                deferred_response = (http_status, resp_ct, cache_status, raw_resp)

            if usage_info["cost_status"] != "captured":
                failure_state = "unsettled_error" if (http_status is None or http_status >= 400) else "unsettled_unknown"
        except (TimeoutError, socket.timeout) as exc:
            failure_state = "unsettled_timeout"
            detail = f"upstream_timeout:{exc}"
            http_status = 504
            if not headers_sent:
                err_body = json.dumps({"error": {"message": f"Upstream timeout: {exc}"}}, separators=(",", ":")).encode("utf-8")
                deferred_response = (504, "application/json", None, err_body)
        except Exception as exc:
            failure_state = "unsettled_error"
            detail = f"upstream_error:{exc}"
            http_status = 502
            if not headers_sent:
                err_body = json.dumps({"error": {"message": f"Upstream error: {exc}"}}, separators=(",", ":")).encode("utf-8")
                deferred_response = (502, "application/json", None, err_body)
        finally:
            if conn is not None:
                try:
                    conn.close()
                except Exception:
                    pass

        t1_ns = time.monotonic_ns()
        upstream_rtt_ms = round((t1_ns - t0_ns) / 1e6, 3)

        # 9. Reconcile durable ledger BEFORE sending non-streaming/error response to client
        final_state = srv.ledger.reconcile(
            req_id=req_id,
            settled_usd=usage_info["actual_cost_usd"],
            upstream_inference_cost_usd=usage_info["upstream_inference_cost_usd"],
            cost_status=usage_info["cost_status"],
            http_status=http_status,
            response_provider=response_provider,
            cache_status=cache_status,
            failure_state=failure_state,
            detail=detail,
        )

        # 10. Append sanitized event (zero auth headers, zero secrets) BEFORE client receives response
        sanitized_client_headers = {
            k: v for k, v in self.headers.items() if not _is_sensitive_header(k)
        }
        srv.append_event({
            "req_id": req_id,
            "timestamp": ts,
            "trial_id": trial_id,
            "arm_id": arm_id,
            "endpoint": client_path,
            "stream": client_stream,
            "wire_bytes": wire_bytes,
            "client_model": client_model,
            "client_provider": client_provider,
            "client_cache_header": client_cache_header,
            "client_headers_sanitized": sanitized_client_headers,
            "proxy_injected_route_pin": proxy_injected_pin,
            "client_route_discrepancy": discrepancies,
            "candidate_max_usd": candidate_max_usd,
            "http_status": http_status,
            "upstream_start_mono_ns": t0_ns,
            "upstream_end_mono_ns": t1_ns,
            "upstream_rtt_ms": upstream_rtt_ms,
            "ttft_ms": round(ttft_ms, 3) if ttft_ms is not None else None,
            "response_provider": response_provider,
            "response_model": response_model,
            "cache_status": cache_status,
            "usage": usage_info["usage"],
            "actual_cost_usd": usage_info["actual_cost_usd"],
            "upstream_inference_cost_usd": usage_info["upstream_inference_cost_usd"],
            "cost_status": usage_info["cost_status"],
            "ledger_state": final_state,
            "detail": detail,
        })

        # 11. Send deferred non-streaming / error HTTP response after ledger & event log are durable
        if deferred_response is not None and not headers_sent:
            d_status, d_ct, d_cache, d_body = deferred_response
            try:
                self.send_response(d_status)
                self.send_header("Content-Type", d_ct)
                self.send_header("Content-Length", str(len(d_body)))
                if d_cache is not None:
                    self.send_header("X-OpenRouter-Cache-Status", d_cache)
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(d_body)
            except BrokenPipeError:
                pass


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Stage S1 live OpenRouter proxy + spending breaker")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--cap-usd", type=float, default=1.50)
    parser.add_argument("--ledger-db", required=True, help="Path to durable SQLite budget ledger")
    parser.add_argument("--event-log", required=True, help="Path to sanitized JSONL event log")
    parser.add_argument("--pinned-model", default="deepseek/deepseek-v4.1-flash-1214")
    parser.add_argument("--pinned-provider", default="fireworks/spot/flex")
    args = parser.parse_args(argv)

    api_key = load_host_openrouter_api_key()
    ledger = DurableBudgetLedger(Path(args.ledger_db), cap_usd=args.cap_usd)
    srv = S1ProxyServer(
        (args.host, args.port),
        ledger=ledger,
        event_log_path=Path(args.event_log),
        api_key=api_key,
        pinned_model=args.pinned_model,
        pinned_provider_tag=args.pinned_provider,
    )
    bound_port = srv.server_address[1]
    print(json.dumps({"status": "listening", "host": args.host, "port": bound_port, "cap_usd": args.cap_usd}), flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
