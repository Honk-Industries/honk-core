#!/usr/bin/env python3
"""Stage S0 strictly offline loopback mock + sink server (Python 3 stdlib only).

Serves deterministic synthetic inference responses on 127.0.0.1:<mock_port> and
records+blocks non-mock egress attempts routed to 127.0.0.1:<sink_port>.

By design (ADR-0004), this module contains ZERO outbound HTTP/socket client
code, ZERO live-provider forwarding, and ZERO spending circuit breaker logic.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import signal
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

# Exact synthetic fixture responses keyed by marker token in the user prompt.
# Frozen in sync with bench/phase0/fixtures.json.
FIXTURE_RESPONSES: dict[str, str] = {
    "S0-P1": "HONK_S0_P1_OK:42",
    "S0-P2": '{"status":"ok","sum":137,"tag":"S0-P2"}',
    "S0-P3": "alpha\nbeta\ngamma\nS0-P3-END",
    "S0-P4": "0\n1\n1\n2\n3\n5\n8\nS0-P4-FIB",
    "S0-P5": "VERIFIED:S0-P5:DETERMINISTIC",
    "S0-WARM": "WARM_CONTROL_ACK",
}

SENSITIVE_HEADER_KEYS = frozenset({
    "authorization",
    "x-api-key",
    "api-key",
    "proxy-authorization",
    "cookie",
    "set-cookie",
})

# Synthetic mock pricing rate for parser-capture verification only.
# Stage S0 reports real USD billing and real billed tokens strictly as N/A.
SYNTHETIC_MOCK_COST_USD = 0.000123


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def json_utf8_len(obj: Any) -> int:
    return len(json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


def extract_text_from_content(content: Any) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts: list[str] = []
        for item in content:
            if isinstance(item, dict):
                if isinstance(item.get("text"), str):
                    parts.append(item["text"])
                elif isinstance(item.get("content"), str):
                    parts.append(item["content"])
            elif isinstance(item, str):
                parts.append(item)
        return "\n".join(parts)
    return ""


def collect_cache_markers(payload: dict[str, Any]) -> tuple[bool, list[str]]:
    ttls: list[str] = []

    def _scan(node: Any) -> None:
        if isinstance(node, dict):
            cc = node.get("cache_control")
            if isinstance(cc, dict):
                ttls.append(str(cc.get("ttl") or "5m"))
            for v in node.values():
                if isinstance(v, (dict, list)):
                    _scan(v)
        elif isinstance(node, list):
            for item in node:
                if isinstance(item, (dict, list)):
                    _scan(item)

    _scan(payload)
    return bool(ttls), sorted(set(ttls))


def classify_wire_bytes(path: str, raw_body: bytes, payload: dict[str, Any]) -> dict[str, Any]:
    total_bytes = len(raw_body)
    system_bytes = 0
    tools_bytes = 0
    messages_bytes = 0
    message_count = 0
    tool_count = 0

    if isinstance(payload.get("tools"), list):
        tool_count = len(payload["tools"])
        if tool_count > 0:
            tools_bytes = json_utf8_len(payload["tools"])

    if path.endswith("/messages"):
        # Anthropic Messages API
        if "system" in payload and payload["system"] is not None:
            system_bytes = json_utf8_len(payload["system"])
        msgs = payload.get("messages")
        if isinstance(msgs, list):
            message_count = len(msgs)
            messages_bytes = json_utf8_len(msgs)
    elif path.endswith("/responses"):
        # OpenAI Responses API
        if payload.get("instructions"):
            system_bytes = json_utf8_len(payload["instructions"])
        inp = payload.get("input")
        if isinstance(inp, list):
            message_count = len(inp)
            non_sys = []
            for m in inp:
                if isinstance(m, dict) and m.get("role") in ("system", "developer"):
                    system_bytes += json_utf8_len(m)
                else:
                    non_sys.append(m)
            messages_bytes = json_utf8_len(non_sys)
        elif isinstance(inp, str):
            message_count = 1
            messages_bytes = json_utf8_len(inp)
    else:
        # OpenAI Chat Completions API
        msgs = payload.get("messages")
        if isinstance(msgs, list):
            message_count = len(msgs)
            sys_msgs = [m for m in msgs if isinstance(m, dict) and m.get("role") in ("system", "developer")]
            non_sys = [m for m in msgs if not (isinstance(m, dict) and m.get("role") in ("system", "developer"))]
            if sys_msgs:
                system_bytes = json_utf8_len(sys_msgs)
            if non_sys:
                messages_bytes = json_utf8_len(non_sys)

    return {
        "wire_bytes_total": total_bytes,
        "wire_bytes_system": system_bytes,
        "wire_bytes_tools": tools_bytes,
        "wire_bytes_messages": messages_bytes,
        "message_count": message_count,
        "tool_count": tool_count,
    }


def resolve_fixture_reply(path: str, payload: dict[str, Any]) -> tuple[str, str]:
    texts: list[str] = []
    if path.endswith("/responses"):
        inp = payload.get("input")
        if isinstance(inp, str):
            texts.append(inp)
        elif isinstance(inp, list):
            for item in inp:
                if isinstance(item, dict) and item.get("role") == "user":
                    texts.append(extract_text_from_content(item.get("content")))
    else:
        msgs = payload.get("messages")
        if isinstance(msgs, list):
            for m in msgs:
                if isinstance(m, dict) and m.get("role") == "user":
                    texts.append(extract_text_from_content(m.get("content")))
    joined = "\n".join(texts)
    for key, reply in FIXTURE_RESPONSES.items():
        if key in joined:
            return key, reply
    return "UNKNOWN", "MOCK_OK"


class JsonlWriter:
    def __init__(self, path: Path) -> None:
        self.path = path
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()

    def write(self, record: dict[str, Any]) -> None:
        line = json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n"
        with self._lock:
            with self.path.open("a", encoding="utf-8") as fh:
                fh.write(line)


class MockServerState:
    def __init__(
        self,
        mock_log: JsonlWriter,
        sink_log: JsonlWriter,
        latency_ms: float = 15.0,
        warm_cache_tokens: int = 0,
    ) -> None:
        self.mock_log = mock_log
        self.sink_log = sink_log
        self.latency_ms = max(0.0, latency_ms)
        self.warm_cache_tokens = max(0, warm_cache_tokens)
        self._seq_lock = threading.Lock()
        self._seq = 0
        self._seen_prefix_hashes: set[str] = set()

    def next_seq(self) -> int:
        with self._seq_lock:
            self._seq += 1
            return self._seq

    def mark_prefix_seen(self, digest: str) -> bool:
        with self._seq_lock:
            seen = digest in self._seen_prefix_hashes
            self._seen_prefix_hashes.add(digest)
            return seen


def make_mock_handler(state: MockServerState) -> type[BaseHTTPRequestHandler]:
    class MockHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _send_json(self, code: int, obj: dict[str, Any], extra_headers: dict[str, str] | None = None) -> None:
            raw = json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Connection", "close")
            if extra_headers:
                for k, v in extra_headers.items():
                    self.send_header(k, v)
            self.end_headers()
            self.wfile.write(raw)

        def _read_body(self) -> bytes:
            length = int(self.headers.get("Content-Length") or "0")
            if length > 0:
                return self.rfile.read(length)
            if (self.headers.get("Transfer-Encoding") or "").lower() == "chunked":
                chunks: list[bytes] = []
                while True:
                    line = self.rfile.readline().strip()
                    if not line:
                        break
                    sz = int(line.split(b";", 1)[0], 16)
                    if sz == 0:
                        self.rfile.readline()
                        break
                    chunks.append(self.rfile.read(sz))
                    self.rfile.readline()
                return b"".join(chunks)
            return b""

        def _safe_header_names(self) -> list[str]:
            return sorted(k.lower() for k in self.headers.keys() if k.lower() not in SENSITIVE_HEADER_KEYS)

        def do_GET(self) -> None:
            t0 = time.monotonic_ns()
            seq = state.next_seq()
            path = self.path.split("?", 1)[0]
            if path in ("/v1/models", "/models", "/api/v1/models"):
                models = {
                    "object": "list",
                    "data": [
                        {
                            "id": "deepseek/deepseek-v4.1-flash-1214",
                            "object": "model",
                            "created": 1766102400,
                            "owned_by": "s0-mock",
                            "context_length": 131072,
                        },
                        {
                            "id": "anthropic/claude-sonnet-4",
                            "object": "model",
                            "created": 1766102400,
                            "owned_by": "s0-mock",
                            "context_length": 200000,
                        },
                        {
                            "id": "claude-sonnet-4-20250514",
                            "object": "model",
                            "created": 1766102400,
                            "owned_by": "s0-mock",
                            "context_length": 200000,
                        },
                    ],
                }
                self._send_json(200, models)
                status = 200
                kind = "catalog_fetch"
            elif path == "/health":
                self._send_json(200, {"status": "ok", "mode": "s0-offline-mock"})
                status = 200
                kind = "health"
            else:
                self._send_json(404, {"error": {"message": "not_found", "type": "s0_mock_not_found"}})
                status = 404
                kind = "unknown_get"

            handler_ms = (time.monotonic_ns() - t0) / 1e6
            if kind != "health":
                state.mock_log.write({
                    "seq": seq,
                    "ts_utc": utc_now_iso(),
                    "mono_ns": t0,
                    "server": "mock",
                    "call_kind": kind,
                    "method": "GET",
                    "path": path,
                    "status_code": status,
                    "handler_ms": round(handler_ms, 3),
                    "header_names": self._safe_header_names(),
                })

        def do_POST(self) -> None:
            t0 = time.monotonic_ns()
            seq = state.next_seq()
            path = self.path.split("?", 1)[0]
            raw_body = self._read_body()
            body_sha = hashlib.sha256(raw_body).hexdigest()

            try:
                payload = json.loads(raw_body.decode("utf-8")) if raw_body else {}
                if not isinstance(payload, dict):
                    payload = {}
            except Exception:
                self._send_json(400, {"error": {"message": "invalid_json", "type": "invalid_request_error"}})
                state.mock_log.write({
                    "seq": seq,
                    "ts_utc": utc_now_iso(),
                    "mono_ns": t0,
                    "server": "mock",
                    "call_kind": "invalid_json",
                    "method": "POST",
                    "path": path,
                    "wire_bytes_total": len(raw_body),
                    "status_code": 400,
                    "request_sha256": body_sha,
                })
                return

            if state.latency_ms > 0:
                time.sleep(state.latency_ms / 1000.0)

            model = str(payload.get("model") or "unknown")
            stream = bool(payload.get("stream", False))
            max_tokens = payload.get("max_tokens") or payload.get("max_completion_tokens") or payload.get("max_output_tokens")
            has_markers, marker_ttls = collect_cache_markers(payload)
            wire = classify_wire_bytes(path, raw_body, payload)
            fixture_id, reply_text = resolve_fixture_reply(path, payload)

            # Detect Hermes provider routing fields (e.g., whether allow_fallbacks was forwarded).
            provider_obj = payload.get("provider")
            provider_keys = sorted(provider_obj.keys()) if isinstance(provider_obj, dict) else []
            allow_fallbacks_val = provider_obj.get("allow_fallbacks") if isinstance(provider_obj, dict) else None

            # Prefix digest without max_tokens/stream to recognize keep-alive replays.
            prefix_sig = hashlib.sha256(
                json.dumps(
                    {
                        "path": path,
                        "model": model,
                        "system": payload.get("system"),
                        "messages": payload.get("messages"),
                        "tools": payload.get("tools"),
                    },
                    sort_keys=True,
                    ensure_ascii=False,
                ).encode("utf-8")
            ).hexdigest()
            is_replay = state.mark_prefix_seen(prefix_sig) and (
                isinstance(max_tokens, int) and max_tokens <= 16
            )

            # Synthetic token accounting (for parser capture verification only; S0 real tokens = N/A).
            est_prompt_tok = max(1, wire["wire_bytes_total"] // 4)
            est_comp_tok = max(1, len(reply_text) // 4 + 1)
            cached_tok = 0
            cache_write_tok = 0
            if fixture_id == "S0-WARM" or state.warm_cache_tokens > 0:
                target_cache = state.warm_cache_tokens if state.warm_cache_tokens > 0 else max(2048, est_prompt_tok)
                if is_replay:
                    cached_tok = target_cache
                else:
                    cache_write_tok = target_cache
                    cached_tok = target_cache if not path.endswith("/messages") else 0

            req_id = f"s0mock-{seq:06d}"
            created = int(time.time())
            extra_headers = {"X-S0-Mock-Seq": str(seq)}

            if path.endswith("/messages"):
                self._handle_anthropic_messages(
                    req_id, model, reply_text, stream, est_prompt_tok, est_comp_tok,
                    cached_tok, cache_write_tok, marker_ttls, extra_headers
                )
                call_kind = "cache_warm" if is_replay else "anthropic_messages"
            elif path.endswith("/responses"):
                self._handle_openai_responses(
                    req_id, created, model, reply_text, stream, est_prompt_tok, est_comp_tok,
                    cached_tok, extra_headers
                )
                call_kind = "cache_warm" if is_replay else "openai_responses"
            elif path.endswith("/chat/completions"):
                self._handle_chat_completions(
                    req_id, created, model, reply_text, stream, est_prompt_tok, est_comp_tok,
                    cached_tok, cache_write_tok, extra_headers
                )
                call_kind = "cache_warm" if is_replay else "chat_completions"
            else:
                self._send_json(404, {"error": {"message": "unsupported_path", "type": "s0_mock_not_found"}})
                call_kind = "unknown_post"

            handler_ms = (time.monotonic_ns() - t0) / 1e6
            state.mock_log.write({
                "seq": seq,
                "ts_utc": utc_now_iso(),
                "mono_ns": t0,
                "server": "mock",
                "call_kind": call_kind,
                "is_cache_warm_replay": is_replay,
                "method": "POST",
                "path": path,
                "fixture_id": fixture_id,
                "model": model,
                "stream": stream,
                "max_tokens": max_tokens,
                "has_cache_control": has_markers,
                "cache_control_ttls": marker_ttls,
                "provider_routing_keys": provider_keys,
                "allow_fallbacks": allow_fallbacks_val,
                "x_openrouter_cache_header": self.headers.get("X-OpenRouter-Cache"),
                "status_code": 200 if call_kind != "unknown_post" else 404,
                "handler_ms": round(handler_ms, 3),
                "synthetic_prompt_tokens": est_prompt_tok,
                "synthetic_completion_tokens": est_comp_tok,
                "synthetic_cached_tokens": cached_tok,
                "synthetic_cache_write_tokens": cache_write_tok,
                "synthetic_mock_cost_usd": SYNTHETIC_MOCK_COST_USD,
                "request_sha256": body_sha,
                "header_names": self._safe_header_names(),
                **wire,
            })

        def _handle_chat_completions(
            self,
            req_id: str,
            created: int,
            model: str,
            reply_text: str,
            stream: bool,
            prompt_tok: int,
            comp_tok: int,
            cached_tok: int,
            cache_write_tok: int,
            extra_headers: dict[str, str],
        ) -> None:
            usage: dict[str, Any] = {
                "prompt_tokens": prompt_tok + cached_tok + cache_write_tok,
                "completion_tokens": comp_tok,
                "total_tokens": prompt_tok + cached_tok + cache_write_tok + comp_tok,
                "cost": SYNTHETIC_MOCK_COST_USD,
                "prompt_tokens_details": {
                    "cached_tokens": cached_tok,
                },
            }
            if cache_write_tok > 0:
                usage["prompt_tokens_details"]["cache_write_tokens"] = cache_write_tok

            if not stream:
                resp = {
                    "id": req_id,
                    "object": "chat.completion",
                    "created": created,
                    "model": model,
                    "provider": "s0-mock",
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": reply_text},
                            "finish_reason": "stop",
                        }
                    ],
                    "usage": usage,
                }
                self._send_json(200, resp, extra_headers=extra_headers)
                return

            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            for k, v in extra_headers.items():
                self.send_header(k, v)
            self.end_headers()
            chunks = [
                {
                    "id": req_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "provider": "s0-mock",
                    "choices": [{"index": 0, "delta": {"role": "assistant", "content": reply_text}, "finish_reason": None}],
                },
                {
                    "id": req_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "provider": "s0-mock",
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    "usage": usage,
                },
            ]
            for c in chunks:
                self.wfile.write(f"data: {json.dumps(c, ensure_ascii=False, separators=(',', ':'))}\n\n".encode("utf-8"))
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()

        def _handle_anthropic_messages(
            self,
            req_id: str,
            model: str,
            reply_text: str,
            stream: bool,
            prompt_tok: int,
            comp_tok: int,
            cached_tok: int,
            cache_write_tok: int,
            marker_ttls: list[str],
            extra_headers: dict[str, str],
        ) -> None:
            usage: dict[str, Any] = {
                "input_tokens": prompt_tok,
                "output_tokens": comp_tok,
                "cache_creation_input_tokens": cache_write_tok,
                "cache_read_input_tokens": cached_tok,
            }
            if cache_write_tok > 0:
                ttl_key = "ephemeral_1h_input_tokens" if "1h" in marker_ttls else "ephemeral_5m_input_tokens"
                usage["cache_creation"] = {ttl_key: cache_write_tok}

            if not stream:
                resp = {
                    "id": f"msg_{req_id}",
                    "type": "message",
                    "role": "assistant",
                    "model": model,
                    "content": [{"type": "text", "text": reply_text}],
                    "stop_reason": "end_turn",
                    "stop_sequence": None,
                    "usage": usage,
                }
                self._send_json(200, resp, extra_headers=extra_headers)
                return

            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            for k, v in extra_headers.items():
                self.send_header(k, v)
            self.end_headers()
            events = [
                ("message_start", {
                    "type": "message_start",
                    "message": {
                        "id": f"msg_{req_id}",
                        "type": "message",
                        "role": "assistant",
                        "model": model,
                        "content": [],
                        "stop_reason": None,
                        "stop_sequence": None,
                        "usage": usage,
                    },
                }),
                ("content_block_start", {
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "text", "text": ""},
                }),
                ("content_block_delta", {
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": {"type": "text_delta", "text": reply_text},
                }),
                ("content_block_stop", {"type": "content_block_stop", "index": 0}),
                ("message_delta", {
                    "type": "message_delta",
                    "delta": {"stop_reason": "end_turn", "stop_sequence": None},
                    "usage": {"output_tokens": comp_tok},
                }),
                ("message_stop", {"type": "message_stop"}),
            ]
            for ev_name, ev_obj in events:
                payload_str = json.dumps(ev_obj, ensure_ascii=False, separators=(",", ":"))
                self.wfile.write(f"event: {ev_name}\ndata: {payload_str}\n\n".encode("utf-8"))
            self.wfile.flush()

        def _handle_openai_responses(
            self,
            req_id: str,
            created: int,
            model: str,
            reply_text: str,
            stream: bool,
            prompt_tok: int,
            comp_tok: int,
            cached_tok: int,
            extra_headers: dict[str, str],
        ) -> None:
            usage = {
                "input_tokens": prompt_tok + cached_tok,
                "output_tokens": comp_tok,
                "total_tokens": prompt_tok + cached_tok + comp_tok,
                "input_tokens_details": {"cached_tokens": cached_tok},
            }
            resp_obj = {
                "id": f"resp_{req_id}",
                "object": "response",
                "created_at": created,
                "status": "completed",
                "model": model,
                "output": [
                    {
                        "id": f"msg_{req_id}",
                        "type": "message",
                        "status": "completed",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": reply_text, "annotations": []}],
                    }
                ],
                "usage": usage,
            }
            if not stream:
                self._send_json(200, resp_obj, extra_headers=extra_headers)
                return

            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            for k, v in extra_headers.items():
                self.send_header(k, v)
            self.end_headers()
            item_in_prog = {
                "id": f"msg_{req_id}",
                "type": "message",
                "status": "in_progress",
                "role": "assistant",
                "content": [],
            }
            item_done = resp_obj["output"][0]
            events = [
                ("response.created", {"type": "response.created", "response": {**resp_obj, "status": "in_progress", "output": []}}),
                ("response.in_progress", {"type": "response.in_progress", "response": {**resp_obj, "status": "in_progress", "output": []}}),
                ("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": item_in_prog}),
                ("response.content_part.added", {"type": "response.content_part.added", "item_id": f"msg_{req_id}", "output_index": 0, "content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}}),
                ("response.output_text.delta", {"type": "response.output_text.delta", "item_id": f"msg_{req_id}", "output_index": 0, "content_index": 0, "delta": reply_text}),
                ("response.output_text.done", {"type": "response.output_text.done", "item_id": f"msg_{req_id}", "output_index": 0, "content_index": 0, "text": reply_text}),
                ("response.content_part.done", {"type": "response.content_part.done", "item_id": f"msg_{req_id}", "output_index": 0, "content_index": 0, "part": {"type": "output_text", "text": reply_text, "annotations": []}}),
                ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item_done}),
                ("response.completed", {"type": "response.completed", "response": resp_obj}),
            ]
            for ev_name, ev_obj in events:
                payload_str = json.dumps(ev_obj, ensure_ascii=False, separators=(",", ":"))
                self.wfile.write(f"event: {ev_name}\ndata: {payload_str}\n\n".encode("utf-8"))
            self.wfile.flush()

    return MockHandler


def make_sink_handler(state: MockServerState) -> type[BaseHTTPRequestHandler]:
    class SinkHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _reject(self) -> None:
            t0 = time.monotonic_ns()
            length = int(self.headers.get("Content-Length") or "0")
            body_len = 0
            if length > 0:
                body_len = len(self.rfile.read(min(length, 65536)))
            host = self.headers.get("Host") or ""
            state.sink_log.write({
                "ts_utc": utc_now_iso(),
                "mono_ns": t0,
                "server": "sink",
                "blocked": True,
                "method": self.command,
                "target_host": host,
                "path": self.path[:512],
                "request_bytes": body_len,
            })
            msg = b'{"error":"blocked_by_s0_sink"}'
            self.send_response(403)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(msg)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(msg)

        do_GET = _reject
        do_POST = _reject
        do_PUT = _reject
        do_DELETE = _reject
        do_HEAD = _reject
        do_OPTIONS = _reject
        do_PATCH = _reject
        do_CONNECT = _reject

    return SinkHandler


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Stage S0 strictly offline mock + sink server")
    parser.add_argument("--mock-port", type=int, default=0, help="Port on 127.0.0.1 for mock endpoint (0 = ephemeral)")
    parser.add_argument("--sink-port", type=int, default=0, help="Port on 127.0.0.1 for egress sink (0 = ephemeral)")
    parser.add_argument("--log-dir", type=Path, required=True, help="Directory for mock_events.jsonl and sink_events.jsonl")
    parser.add_argument("--ready-file", type=Path, default=None, help="JSON file written once listeners are bound")
    parser.add_argument("--latency-ms", type=float, default=15.0, help="Simulated deterministic upstream latency in ms")
    parser.add_argument("--warm-cache-tokens", type=int, default=0, help="Synthetic cache tokens for warming control")
    args = parser.parse_args(argv)

    args.log_dir.mkdir(parents=True, exist_ok=True)
    state = MockServerState(
        mock_log=JsonlWriter(args.log_dir / "mock_events.jsonl"),
        sink_log=JsonlWriter(args.log_dir / "sink_events.jsonl"),
        latency_ms=args.latency_ms,
        warm_cache_tokens=args.warm_cache_tokens,
    )

    mock_srv = ThreadingHTTPServer(("127.0.0.1", args.mock_port), make_mock_handler(state))
    sink_srv = ThreadingHTTPServer(("127.0.0.1", args.sink_port), make_sink_handler(state))
    mock_port = mock_srv.server_address[1]
    sink_port = sink_srv.server_address[1]

    stop_event = threading.Event()

    def _handle_sig(_signum: int, _frame: Any) -> None:
        stop_event.set()
        threading.Thread(target=mock_srv.shutdown, daemon=True).start()
        threading.Thread(target=sink_srv.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _handle_sig)
    signal.signal(signal.SIGINT, _handle_sig)

    t_mock = threading.Thread(target=mock_srv.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)
    t_sink = threading.Thread(target=sink_srv.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)
    t_mock.start()
    t_sink.start()

    ready_info = {
        "pid": os.getpid(),
        "host": "127.0.0.1",
        "mock_port": mock_port,
        "sink_port": sink_port,
        "started_utc": utc_now_iso(),
        "latency_ms": args.latency_ms,
    }
    if args.ready_file is not None:
        args.ready_file.parent.mkdir(parents=True, exist_ok=True)
        tmp = args.ready_file.with_suffix(".tmp")
        tmp.write_text(json.dumps(ready_info, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, args.ready_file)
    else:
        print(json.dumps(ready_info), flush=True)

    try:
        while not stop_event.is_set():
            time.sleep(0.2)
    finally:
        mock_srv.server_close()
        sink_srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
