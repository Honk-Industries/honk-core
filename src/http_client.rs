//! Accepted synchronous HTTP/1.1 + TLS inference client (`ureq` + `rustls`, zero Tokio).
//!
//! Guarantees:
//! - `1 invoke = 1 HTTP request` (zero implicit retries, zero redirects, zero ambient proxies).
//! - Explicit pinned `(model, provider.only, allow_fallbacks=false)` with post-response
//!   provider-escape verification.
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
pub struct ChatMessage {
    pub role: String,
    pub content: String,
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
    pub response_provider: Option<String>,
    pub response_model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub billing: BillingOutcome,
    pub raw_error: Option<String>,
}

/// Build the canonical deterministic chat-completions wire request.
/// Identical `(route, messages)` always produces byte-identical JSON (`L-13` prefix stability).
pub fn build_wire_request(
    route: &RouteConfig,
    messages: &[ChatMessage],
) -> Result<WireRequest, String> {
    let mut payload = serde_json::Map::new();
    payload.insert("model".to_string(), json!(route.model));
    payload.insert(
        "messages".to_string(),
        serde_json::to_value(messages).map_err(|e| format!("serialize messages: {e}"))?,
    );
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
                }
            }
        }
        Some(cost_val) => match PicoUsd::from_json_value(cost_val, false) {
            Err(reason) => BillingOutcome::Unknown {
                reason: format!("malformed_or_negative_usage_cost:{reason}"),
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
                        let p_tok = prompt_tokens.unwrap_or(0);
                        let c_tok = completion_tokens.unwrap_or(0);
                        let r_tok = reasoning_tokens.unwrap_or(0);
                        let cached = cached_tokens.unwrap_or(0);
                        if p_tok == 0 && c_tok == 0 && r_tok == 0 {
                            BillingOutcome::VerifiedZero {
                                reason: "zero_tokens_zero_cost".to_string(),
                            }
                        } else if p_tok > 0 && cached == p_tok && c_tok == 0 && r_tok == 0 {
                            BillingOutcome::VerifiedZero {
                                reason: "verified_100pct_free_cache_hit".to_string(),
                            }
                        } else {
                            BillingOutcome::Unknown {
                                reason: "zero_cost_on_paid_route_with_nonzero_tokens".to_string(),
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
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(route.timeout_seconds))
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
                response_provider: None,
                response_model: None,
                prompt_tokens: None,
                cached_tokens: None,
                completion_tokens: None,
                reasoning_tokens: None,
                billing: BillingOutcome::Unknown {
                    reason: format!("http_error_{status}"),
                },
                raw_error: Some(body.chars().take(400).collect()),
            })
        }
        Err(ureq::Error::Transport(t)) => Err(format!("http_transport_error: {t}")),
    }
}

fn parse_json_response(
    status: u16,
    raw: &str,
    verified_free_or_local: bool,
    max_sane_picos: Option<PicoUsd>,
) -> Result<InferenceResponse, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("parse response JSON failed: {e}"))?;
    let response_provider = val
        .get("provider")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let response_model = val
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let assistant_text = val
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c0| c0.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();

    let (pt, ct_cache, ct, rt, billing) =
        parse_usage_and_billing(val.get("usage"), verified_free_or_local, max_sane_picos);

    Ok(InferenceResponse {
        http_status: status,
        assistant_text,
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

    for line_res in br.lines() {
        let line = line_res.map_err(|e| format!("read SSE stream failed: {e}"))?;
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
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
            text.push_str(delta);
        }
        if let Some(u) = obj.get("usage") {
            if u.is_object() {
                last_usage = Some(u.clone());
            }
        }
    }

    let (pt, ct_cache, ct, rt, billing) =
        parse_usage_and_billing(last_usage.as_ref(), verified_free_or_local, max_sane_picos);

    Ok(InferenceResponse {
        http_status: status,
        assistant_text: text,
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
