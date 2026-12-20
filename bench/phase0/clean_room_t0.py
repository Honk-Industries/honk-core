#!/usr/bin/env python3
"""CR-0: Clean-Room Tier 0 stateless inference runner (Python 3 stdlib only).

Experimental foundation for honk-core Phase 0 (ADR-0004):
- Zero third-party dependencies (http.client + json + urllib.parse).
- 0 B mandatory system prompt (omitted unless explicitly supplied).
- Explicit provider route pinning (provider.only + allow_fallbacks: false).
- Supports both non-streaming JSON and streaming SSE (text/event-stream).
- Captures provider-reported usage and nullable usage.cost (never 0.0 placeholder).
- Zero disk writes by default.
"""
from __future__ import annotations

import argparse
import http.client
import json
import os
import ssl
import sys
import time
import urllib.parse
from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True)
class InferenceResult:
    text: str
    status_code: int
    model: str
    provider: str | None
    request_bytes: int
    wall_ms: float
    ttft_ms: float | None
    prompt_tokens: int | None
    cached_tokens: int | None
    completion_tokens: int | None
    reasoning_tokens: int | None
    captured_cost_usd: float | None
    cost_status: str
    stream: bool


def _optional_int(value: Any) -> int | None:
    if isinstance(value, bool) or value is None:
        return None
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


def _optional_float(value: Any) -> float | None:
    if isinstance(value, bool) or value is None:
        return None
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def _extract_usage(usage: Any) -> tuple[int | None, int | None, int | None, int | None, float | None, str]:
    if not isinstance(usage, dict):
        return None, None, None, None, None, "unknown"
    prompt_tok = _optional_int(usage.get("prompt_tokens"))
    comp_tok = _optional_int(usage.get("completion_tokens"))
    pt_details = usage.get("prompt_tokens_details")
    cached_tok = _optional_int(pt_details.get("cached_tokens")) if isinstance(pt_details, dict) else None
    ct_details = usage.get("completion_tokens_details")
    reasoning_tok = _optional_int(ct_details.get("reasoning_tokens")) if isinstance(ct_details, dict) else None
    raw_cost = _optional_float(usage.get("cost"))
    cost_status = "captured" if raw_cost is not None else "unknown"
    return prompt_tok, cached_tok, comp_tok, reasoning_tok, raw_cost, cost_status


def build_payload(
    *,
    model: str,
    prompt: str,
    system_prompt: str | None = None,
    provider_only: list[str] | None = None,
    stream: bool = False,
    max_tokens: int | None = None,
    allow_fallbacks: bool = False,
) -> dict[str, Any]:
    messages: list[dict[str, Any]] = []
    if system_prompt:
        messages.append({"role": "system", "content": system_prompt})
    messages.append({"role": "user", "content": prompt})

    payload: dict[str, Any] = {
        "model": model,
        "messages": messages,
        "stream": stream,
    }
    if stream:
        payload["stream_options"] = {"include_usage": True}
    if max_tokens is not None:
        payload["max_tokens"] = int(max_tokens)
    if provider_only:
        payload["provider"] = {
            "only": list(provider_only),
            "allow_fallbacks": bool(allow_fallbacks),
        }
    return payload


def _parse_sse_stream(resp: http.client.HTTPResponse, t_start_ns: int) -> tuple[str, dict[str, Any], float | None, str | None]:
    chunks: list[str] = []
    usage: dict[str, Any] = {}
    ttft_ms: float | None = None
    provider: str | None = None
    data_lines: list[str] = []

    def _flush_event() -> bool:
        nonlocal usage, ttft_ms, provider
        if not data_lines:
            return False
        raw_data = "\n".join(data_lines).strip()
        data_lines.clear()
        if not raw_data:
            return False
        if raw_data == "[DONE]":
            return True
        obj = json.loads(raw_data)
        if not isinstance(obj, dict):
            return False
        if isinstance(obj.get("provider"), str):
            provider = obj["provider"]
        if isinstance(obj.get("usage"), dict):
            usage = obj["usage"]
        choices = obj.get("choices")
        if isinstance(choices, list) and choices:
            delta = choices[0].get("delta") if isinstance(choices[0], dict) else None
            if isinstance(delta, dict):
                piece = delta.get("content")
                if isinstance(piece, str) and piece:
                    if ttft_ms is None:
                        ttft_ms = (time.monotonic_ns() - t_start_ns) / 1e6
                    chunks.append(piece)
        return False

    while True:
        raw_line = resp.readline()
        if not raw_line:
            _flush_event()
            break
        line = raw_line.decode("utf-8", errors="replace").rstrip("\r\n")
        if line == "":
            if _flush_event():
                break
        elif line.startswith("data:"):
            data_lines.append(line[5:].lstrip(" "))
    return "".join(chunks), usage, ttft_ms, provider


def run_completion(
    *,
    base_url: str,
    api_key: str,
    model: str,
    prompt: str,
    system_prompt: str | None = None,
    provider_only: list[str] | None = None,
    stream: bool = False,
    max_tokens: int | None = None,
    timeout_s: float = 60.0,
    no_openrouter_cache: bool = True,
) -> InferenceResult:
    parsed = urllib.parse.urlsplit(base_url.rstrip("/"))
    if parsed.scheme not in ("http", "https") or not parsed.hostname:
        raise ValueError(f"Invalid base_url: {base_url!r}")
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    path_prefix = parsed.path.rstrip("/")
    endpoint_path = f"{path_prefix}/chat/completions"

    payload = build_payload(
        model=model,
        prompt=prompt,
        system_prompt=system_prompt,
        provider_only=provider_only,
        stream=stream,
        max_tokens=max_tokens,
        allow_fallbacks=False,
    )
    body_bytes = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    headers = {
        "Content-Type": "application/json",
        "Accept": "text/event-stream" if stream else "application/json",
        "Authorization": f"Bearer {api_key}",
        "Content-Length": str(len(body_bytes)),
        "User-Agent": "honk-cr0/0.1",
    }
    if no_openrouter_cache:
        headers["X-OpenRouter-Cache"] = "false"

    t0_ns = time.monotonic_ns()
    if parsed.scheme == "https":
        conn: http.client.HTTPConnection = http.client.HTTPSConnection(
            parsed.hostname, port, timeout=timeout_s, context=ssl.create_default_context()
        )
    else:
        conn = http.client.HTTPConnection(parsed.hostname, port, timeout=timeout_s)

    try:
        conn.request("POST", endpoint_path, body=body_bytes, headers=headers)
        resp = conn.getresponse()
        status = resp.status
        if status < 200 or status >= 300:
            err_body = resp.read(4096).decode("utf-8", errors="replace")
            raise RuntimeError(f"Upstream HTTP {status}: {err_body}")

        content_type = (resp.getheader("Content-Type") or "").lower()
        if stream and "text/event-stream" in content_type:
            text, usage_obj, ttft_ms, provider = _parse_sse_stream(resp, t0_ns)
            resp_model = model
        else:
            raw_resp = resp.read()
            ttft_ms = (time.monotonic_ns() - t0_ns) / 1e6
            obj = json.loads(raw_resp.decode("utf-8"))
            choices = obj.get("choices") or []
            if not choices or not isinstance(choices[0], dict):
                raise RuntimeError("Upstream response missing choices[0]")
            msg = choices[0].get("message") or {}
            text = msg.get("content") if isinstance(msg.get("content"), str) else ""
            usage_obj = obj.get("usage")
            provider = obj.get("provider") if isinstance(obj.get("provider"), str) else None
            resp_model = str(obj.get("model") or model)
    finally:
        conn.close()

    wall_ms = (time.monotonic_ns() - t0_ns) / 1e6
    pt, ct_cached, ct, rt, cost_usd, cost_status = _extract_usage(usage_obj)
    return InferenceResult(
        text=text,
        status_code=status,
        model=resp_model,
        provider=provider,
        request_bytes=len(body_bytes),
        wall_ms=round(wall_ms, 3),
        ttft_ms=round(ttft_ms, 3) if ttft_ms is not None else None,
        prompt_tokens=pt,
        cached_tokens=ct_cached,
        completion_tokens=ct,
        reasoning_tokens=rt,
        captured_cost_usd=cost_usd,
        cost_status=cost_status,
        stream=stream,
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="CR-0 clean-room stateless inference client")
    parser.add_argument("--base-url", required=True, help="OpenAI-compatible base URL (e.g. http://127.0.0.1:PORT/v1)")
    parser.add_argument("--model", required=True, help="Pinned model ID")
    parser.add_argument("--prompt", required=True, help="Single-turn user prompt")
    parser.add_argument("--system-prompt", default=None, help="Optional system prompt (default: omitted, 0 B)")
    parser.add_argument("--provider-only", default="", help="Comma-separated upstream provider allowlist")
    parser.add_argument("--api-key-env", default="OPENROUTER_API_KEY", help="Env var holding API key")
    parser.add_argument("--stream", action="store_true", help="Use SSE streaming")
    parser.add_argument("--max-tokens", type=int, default=None, help="Optional max_tokens cap")
    parser.add_argument("--timeout", type=float, default=60.0, help="HTTP timeout in seconds")
    parser.add_argument("--json-out", action="store_true", help="Emit JSON result envelope to stdout")
    args = parser.parse_args(argv)

    api_key = os.environ.get(args.api_key_env, "")
    if not api_key:
        print(f"Error: environment variable {args.api_key_env} is unset or empty", file=sys.stderr)
        return 2

    provider_only = [p.strip() for p in args.provider_only.split(",") if p.strip()]
    try:
        res = run_completion(
            base_url=args.base_url,
            api_key=api_key,
            model=args.model,
            prompt=args.prompt,
            system_prompt=args.system_prompt,
            provider_only=provider_only or None,
            stream=args.stream,
            max_tokens=args.max_tokens,
            timeout_s=args.timeout,
        )
    except Exception as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1

    if args.json_out:
        print(json.dumps(res.__dict__, ensure_ascii=False))
    else:
        print(res.text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
