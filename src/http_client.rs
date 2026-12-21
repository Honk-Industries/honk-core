//! Accepted synchronous HTTP/1.1 + TLS inference client (`ureq` + `rustls`, zero Tokio).
//!
//! Guarantees:
//! - `1 invoke = 1 HTTP request` (zero implicit retries, zero redirects, zero ambient proxies).
//! - Optional provider routing and post-response checks, not proof of provider billing bounds.
//! - Supports both non-streaming JSON and SSE streaming (`stream: true`, `include_usage: true`).
//! - Exact `BillingOutcome` extraction (`B5`): distinguishes verified `$0.00`, positive settled
//!   `usage.cost`, and nullable `Unknown` (never substitutes `0.0` for missing/malformed cost).

use crate::config::RouteConfig;
use crate::money::{BillingOutcome, PicoUsd};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolCallFunction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant_tool_calls(content: Option<String>, calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".to_string(),
            content,
            tool_calls: Some(calls),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(call_id.into()),
            name: Some(name.into()),
        }
    }

    pub fn approx_byte_len(&self) -> usize {
        let mut n = self.role.len() + 16;
        if let Some(ref c) = self.content {
            n += c.len();
        }
        if let Some(ref id) = self.tool_call_id {
            n += id.len() + 16;
        }
        if let Some(ref name) = self.name {
            n += name.len() + 8;
        }
        if let Some(ref calls) = self.tool_calls {
            for tc in calls {
                n += tc.id.len() + tc.kind.len() + tc.function.name.len() + tc.function.arguments.len() + 32;
            }
        }
        n
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireRequest {
    pub url: String,
    pub body_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferenceResponse {
    pub http_status: u16,
    pub assistant_text: String,
    pub tool_calls: Vec<ToolCall>,
    pub response_provider: Option<String>,
    pub response_model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub billing: BillingOutcome,
    pub raw_error: Option<String>,
}

/// Canonical Phase 2A read-only tool schema sent ONLY when `tools.read.enabled == true`.
pub fn read_tool_wire_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "read",
            "description": "Read a bounded UTF-8 text file within explicitly allowlisted directories.",
            "parameters": {
                "type": "object",
                "additionalProperties": false,
                "required": ["path"],
                "properties": {
                    "path": { "type": "string" }
                }
            }
        }
    })
}

/// Build the canonical deterministic chat-completions wire request.
/// Identical `(route, messages)` always produces byte-identical JSON (`L-13` prefix stability).
pub fn build_wire_request(
    route: &RouteConfig,
    messages: &[ChatMessage],
) -> Result<WireRequest, String> {
    build_wire_request_with_tools(route, messages, None)
}

pub fn build_wire_request_with_tools(
    route: &RouteConfig,
    messages: &[ChatMessage],
    tools: Option<&[Value]>,
) -> Result<WireRequest, String> {
    let mut payload = serde_json::Map::new();
    payload.insert("model".to_string(), json!(route.model));
    payload.insert(
        "messages".to_string(),
        serde_json::to_value(messages).map_err(|e| format!("serialize messages: {e}"))?,
    );
    if let Some(tool_defs) = tools {
        if !tool_defs.is_empty() {
            payload.insert("tools".to_string(), Value::Array(tool_defs.to_vec()));
        }
    }
    payload.insert("stream".to_string(), json!(route.stream));
    if route.stream {
        payload.insert("stream_options".to_string(), json!({"include_usage": true}));
    }
    if let Some(mt) = route.max_tokens {
        payload.insert("max_tokens".to_string(), json!(mt));
    }
    if !route.provider_only.is_empty() {
        payload.insert(
            "provider".to_string(),
            json!({
                "only": route.provider_only,
                "allow_fallbacks": route.allow_fallbacks,
            }),
        );
    }

    let body_bytes =
        serde_json::to_vec(&Value::Object(payload)).map_err(|e| format!("encode request: {e}"))?;
    let base = route.base_url.trim_end_matches('/');
    let url = format!("{base}/chat/completions");
    Ok(WireRequest { url, body_bytes })
}

/// Extract token counts and exact `BillingOutcome` from an OpenAI/OpenRouter `usage` object (`B5`).
pub fn parse_usage_and_billing(
    usage: Option<&Value>,
    verified_free_or_local: bool,
    max_sane_picos: Option<PicoUsd>,
) -> (
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    BillingOutcome,
) {
    let Some(u) = usage.and_then(|v| v.as_object()) else {
        let billing = if verified_free_or_local {
            BillingOutcome::VerifiedZero {
                reason: "verified_free_or_local_route_no_usage".to_string(),
            }
        } else {
            BillingOutcome::Unknown {
                reason: "missing_usage_object".to_string(),
                reported_cost_picos: None,
            }
        };
        return (None, None, None, None, billing);
    };

    let prompt_tokens = u.get("prompt_tokens").and_then(|v| v.as_u64());
    let completion_tokens = u.get("completion_tokens").and_then(|v| v.as_u64());
    let cached_tokens = u
        .get("prompt_tokens_details")
        .and_then(|v| v.get("cached_tokens"))
        .and_then(|v| v.as_u64());
    let reasoning_tokens = u
        .get("completion_tokens_details")
        .and_then(|v| v.get("reasoning_tokens"))
        .and_then(|v| v.as_u64());

    let billing = match u.get("cost") {
        None | Some(Value::Null) => {
            if verified_free_or_local {
                BillingOutcome::VerifiedZero {
                    reason: "verified_free_or_local_route".to_string(),
                }
            } else {
                BillingOutcome::Unknown {
                    reason: "missing_usage_cost".to_string(),
                    reported_cost_picos: None,
                }
            }
        }
        Some(cost_val) => match PicoUsd::from_json_value(cost_val, false) {
            Err(reason) => BillingOutcome::Unknown {
                reason: format!("malformed_or_negative_usage_cost:{reason}"),
                reported_cost_picos: None,
            },
            Ok(picos) => {
                if let Some(ceiling) = max_sane_picos {
                    if picos > ceiling {
                        return (
                            prompt_tokens,
                            cached_tokens,
                            completion_tokens,
                            reasoning_tokens,
                            BillingOutcome::Unknown {
                                reason: format!(
                                    "excessive_usage_cost:{} > sanity_ceiling {}",
                                    picos, ceiling
                                ),
                                reported_cost_picos: Some(picos),
                            },
                        );
                    }
                }
                if picos.is_zero() {
                    if verified_free_or_local {
                        BillingOutcome::VerifiedZero {
                            reason: "verified_free_or_local_zero_cost".to_string(),
                        }
                    } else {
                        // Absent optional breakdowns are allowed; malformed ones are not.
                        let valid_detail = |key: &str, field: &str| match u.get(key) {
                            None => true,
                            Some(Value::Object(d)) => !d.contains_key(field) || d[field].is_u64(),
                            _ => false,
                        };
                        if prompt_tokens.is_none()
                            || completion_tokens.is_none()
                            || !valid_detail("prompt_tokens_details", "cached_tokens")
                            || !valid_detail("completion_tokens_details", "reasoning_tokens")
                            || cached_tokens > prompt_tokens
                        {
                            BillingOutcome::Unknown {
                                reason: "unverified_zero_token_counts".into(),
                                reported_cost_picos: Some(picos),
                            }
                        } else if prompt_tokens == Some(0)
                            && completion_tokens == Some(0)
                            && reasoning_tokens.unwrap_or(0) == 0
                        {
                            BillingOutcome::VerifiedZero {
                                reason: "zero_tokens_zero_cost".to_string(),
                            }
                        } else if cached_tokens == prompt_tokens
                            && completion_tokens == Some(0)
                            && reasoning_tokens.unwrap_or(0) == 0
                        {
                            BillingOutcome::VerifiedZero {
                                reason: "verified_100pct_free_cache_hit".to_string(),
                            }
                        } else {
                            BillingOutcome::Unknown {
                                reason: "zero_cost_on_paid_route_with_nonzero_tokens".to_string(),
                                reported_cost_picos: Some(picos),
                            }
                        }
                    }
                } else {
                    BillingOutcome::Settled { cost_picos: picos }
                }
            }
        },
    };

    (
        prompt_tokens,
        cached_tokens,
        completion_tokens,
        reasoning_tokens,
        billing,
    )
}

/// Dispatch ONE synchronous HTTP/1.1 chat-completion request (zero retries, zero redirects).
pub fn dispatch_once(
    route: &RouteConfig,
    api_key: Option<&str>,
    wire: &WireRequest,
    max_sane_picos: Option<PicoUsd>,
) -> Result<InferenceResponse, String> {
    dispatch_once_with_timeout(
        route,
        api_key,
        wire,
        max_sane_picos,
        Duration::from_secs(route.timeout_seconds),
    )
}

pub fn dispatch_once_with_timeout(
    route: &RouteConfig,
    api_key: Option<&str>,
    wire: &WireRequest,
    max_sane_picos: Option<PicoUsd>,
    timeout: Duration,
) -> Result<InferenceResponse, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(timeout)
        .build();

    let mut req = agent
        .post(&wire.url)
        .set("Content-Type", "application/json")
        .set(
            "Accept",
            if route.stream {
                "text/event-stream"
            } else {
                "application/json"
            },
        )
        .set("User-Agent", "honk/0.1.0");
    if let Some(key) = api_key {
        if !key.is_empty() {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
    }
    if route.disable_provider_cache {
        req = req.set("X-OpenRouter-Cache", "false");
    }

    match req.send_bytes(&wire.body_bytes) {
        Ok(resp) => {
            let status = resp.status();
            let content_type = resp.content_type().to_ascii_lowercase();
            if route.stream && content_type.contains("text/event-stream") {
                parse_sse_response(
                    status,
                    resp.into_reader(),
                    route.verified_free_or_local,
                    max_sane_picos,
                )
            } else {
                let raw = resp
                    .into_string()
                    .map_err(|e| format!("read HTTP response body failed: {e}"))?;
                parse_json_response(status, &raw, route.verified_free_or_local, max_sane_picos)
            }
        }
        Err(ureq::Error::Status(status, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            Ok(InferenceResponse {
                http_status: status,
                assistant_text: String::new(),
                tool_calls: Vec::new(),
                response_provider: None,
                response_model: None,
                prompt_tokens: None,
                cached_tokens: None,
                completion_tokens: None,
                reasoning_tokens: None,
                billing: BillingOutcome::Unknown {
                    reason: format!("http_error_{status}"),
                    reported_cost_picos: None,
                },
                raw_error: Some(body.chars().take(400).collect()),
            })
        }
        Err(ureq::Error::Transport(t)) => Err(format!("http_transport_error: {t}")),
    }
}

fn parse_tool_calls_value(raw_calls: Option<&Value>) -> Result<Vec<ToolCall>, String> {
    let Some(v) = raw_calls else {
        return Ok(Vec::new());
    };
    if v.is_null() {
        return Ok(Vec::new());
    }
    let arr = v
        .as_array()
        .ok_or_else(|| "invalid tool_calls: expected array".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let obj = entry
            .as_object()
            .ok_or_else(|| "invalid tool_calls entry: expected object".to_string())?;
        let id = obj
            .get("id")
            .and_then(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "invalid tool_calls entry: missing non-empty id".to_string())?;
        let kind = obj
            .get("type")
            .and_then(|s| s.as_str())
            .ok_or_else(|| "invalid tool_calls entry: missing type".to_string())?;
        if kind != "function" {
            return Err(format!(
                "unsupported tool_call type {kind:?}: only function tools are supported"
            ));
        }
        let func = obj
            .get("function")
            .and_then(|f| f.as_object())
            .ok_or_else(|| "invalid tool_calls entry: missing function object".to_string())?;
        let name = func
            .get("name")
            .and_then(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "invalid tool_calls entry: missing function.name".to_string())?;
        let arguments = func
            .get("arguments")
            .and_then(|s| s.as_str())
            .ok_or_else(|| {
                "invalid tool_calls entry: missing string function.arguments".to_string()
            })?;
        out.push(ToolCall {
            id: id.to_string(),
            kind: kind.to_string(),
            function: ToolCallFunction {
                name: name.to_string(),
                arguments: arguments.to_string(),
            },
        });
    }
    Ok(out)
}

// Preserve the decimal token on the wire: a Value round-trip through f64
// can turn a sub-pico remainder into an apparently exact settled amount.
fn response_object(raw: &str) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Envelope<'a> {
        #[serde(borrow)]
        usage: Option<Usage<'a>>,
    }
    #[derive(Deserialize)]
    struct Usage<'a> {
        #[serde(borrow)]
        cost: Option<&'a serde_json::value::RawValue>,
    }
    crate::config::validate_no_duplicate_json_keys(raw)
        .map_err(|e| format!("invalid provider JSON: {e}"))?;
    let mut val: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if !val.is_object() || val.get("error").is_some_and(|e| !e.is_null()) {
        return Err("invalid provider response or in-band error".into());
    }
    if val["usage"]["cost"].is_number() {
        let envelope: Envelope = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        let cost = envelope
            .usage
            .and_then(|u| u.cost)
            .ok_or("missing numeric cost")?;
        val["usage"]["cost"] = Value::String(cost.get().to_owned());
    }
    Ok(val)
}

fn parse_json_response(
    status: u16,
    raw: &str,
    verified_free_or_local: bool,
    max_sane_picos: Option<PicoUsd>,
) -> Result<InferenceResponse, String> {
    let val = response_object(raw)?;
    let response_provider = val
        .get("provider")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_model = val
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let msg = val
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c0| c0.get("message"))
        .ok_or("missing assistant message")?;
    let tool_calls = parse_tool_calls_value(msg.get("tool_calls"))?;
    let assistant_text = match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) if !tool_calls.is_empty() => String::new(),
        _ => return Err("missing assistant content".to_string()),
    };

    let (pt, ct_cache, ct, rt, billing) =
        parse_usage_and_billing(val.get("usage"), verified_free_or_local, max_sane_picos);

    Ok(InferenceResponse {
        http_status: status,
        assistant_text,
        tool_calls,
        response_provider,
        response_model,
        prompt_tokens: pt,
        cached_tokens: ct_cache,
        completion_tokens: ct,
        reasoning_tokens: rt,
        billing,
        raw_error: None,
    })
}

fn parse_sse_response<R: std::io::Read>(
    status: u16,
    reader: R,
    verified_free_or_local: bool,
    max_sane_picos: Option<PicoUsd>,
) -> Result<InferenceResponse, String> {
    let br = BufReader::new(reader);
    let mut text = String::new();
    let mut response_provider: Option<String> = None;
    let mut response_model: Option<String> = None;
    let mut last_usage: Option<Value> = None;
    let mut done = false;
    let mut saw_content = false;

    for line_res in br.lines() {
        let line = line_res.map_err(|e| format!("read SSE stream failed: {e}"))?;
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload == "[DONE]" {
            done = true;
            break;
        }
        let obj = response_object(payload)?;
        if let Some(p) = obj.get("provider").and_then(|v| v.as_str()) {
            response_provider = Some(p.to_string());
        }
        if let Some(m) = obj.get("model").and_then(|v| v.as_str()) {
            response_model = Some(m.to_string());
        }
        if let Some(delta) = obj
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c0| c0.get("delta"))
            .and_then(|d| d.get("content"))
            .and_then(|s| s.as_str())
        {
            saw_content = true;
            text.push_str(delta);
        }
        if let Some(u) = obj.get("usage") {
            if !u.is_null() {
                if !u.is_object() || last_usage.is_some() {
                    return Err("ambiguous SSE usage".into());
                }
                last_usage = Some(u.clone());
            }
        }
    }

    if !done || !saw_content {
        return Err("incomplete SSE response".into());
    }
    let (pt, ct_cache, ct, rt, billing) =
        parse_usage_and_billing(last_usage.as_ref(), verified_free_or_local, max_sane_picos);

    Ok(InferenceResponse {
        http_status: status,
        assistant_text: text,
        tool_calls: Vec::new(),
        response_provider,
        response_model,
        prompt_tokens: pt,
        cached_tokens: ct_cache,
        completion_tokens: ct,
        reasoning_tokens: rt,
        billing,
        raw_error: None,
    })
}
