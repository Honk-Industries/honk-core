//! The OpenAI Responses API, as a ChatGPT plan allows it (`ADR-0009`): streaming, nothing stored
//! by the provider, the whole history in every request.

use crate::config::RouteConfig;
use crate::http_client::{
    keep_first, optional_str, parse_tool_calls_value, reply_object, ModelReply, ReplyStatus,
};
use crate::journal::Turn;
use crate::money::BillingOutcome;
use serde_json::{json, Value};

/// This API takes function tools only inside a namespace.
const NAMESPACE: &str = "skein";

/// The request body without its input. `tools` are in the chat completions form.
pub fn params(route: &RouteConfig, tools: &[Value]) -> Value {
    let mut p = json!({"model": route.model, "store": false, "stream": true});
    if let Some(effort) = &route.reasoning_effort {
        p["reasoning"] = json!({"effort": effort});
    }
    if !tools.is_empty() {
        let functions: Vec<Value> = tools
            .iter()
            .map(|t| {
                let mut f = t["function"].clone();
                f["type"] = json!("function");
                f
            })
            .collect();
        p["tools"] = json!([{"type": "namespace", "name": NAMESPACE,
            "description": "Tools on the user's computer.", "tools": functions}]);
    }
    p
}

fn message(role: &str, text: &str) -> Value {
    json!({"type": "message", "role": role, "content": text})
}

/// The history as input items. A reply goes back exactly as it came, reasoning included, but only
/// to the model that wrote it. Another model gets its text and tool calls.
pub fn input(system: Option<&str>, model: &Value, turns: &[Turn]) -> Vec<Value> {
    // Newer models cache developer messages but not `instructions`.
    let mut out: Vec<Value> =
        system.filter(|s| !s.is_empty()).map(|s| message("developer", s)).into_iter().collect();
    for turn in turns {
        match turn {
            Turn::User(text) => out.push(message("user", text)),
            Turn::Reply(r) if !r.items.is_empty() && r.response_model.as_deref() == model.as_str() => {
                out.extend(r.items.iter().cloned())
            }
            Turn::Reply(r) => {
                if !r.text.is_empty() {
                    out.push(message("assistant", &r.text));
                }
                out.extend(r.tool_calls.iter().map(|c| {
                    json!({"type": "function_call", "call_id": c.id, "namespace": NAMESPACE,
                        "name": c.function.name, "arguments": c.function.arguments})
                }));
            }
            Turn::Answer(call, content) => out.push(
                json!({"type": "function_call_output", "call_id": call.id, "output": content}),
            ),
        }
    }
    out
}

/// Read a whole stream. Only `response.completed` is success; a stream without an ending leaves
/// the outcome unknown (`I-9`).
pub fn parse(raw: &str, cut: Option<String>) -> ModelReply {
    let mut reply = ModelReply::without_reply(
        ReplyStatus::Incomplete,
        BillingOutcome::NotMetered,
        cut.unwrap_or_else(|| "the stream stopped without an ending".to_string()),
    );
    let (mut partial, mut items) = (String::new(), Vec::new());
    for data in raw.lines().filter_map(|l| l.trim().strip_prefix("data:")).map(str::trim) {
        if data == "[DONE]" {
            break;
        }
        match event(data, &mut reply, &mut partial, &mut items) {
            Ok(false) => continue,
            Ok(true) => {}
            Err(e) => {
                reply.status = ReplyStatus::Failed;
                reply.error = Some(e);
            }
        }
        break;
    }
    if reply.status != ReplyStatus::Completed {
        // Kept for the record. The model never sees it again.
        reply.text = partial;
        reply.items.clear();
        reply.tool_calls.clear();
    }
    reply
}

/// Take one event. Returns whether it ended the stream well.
fn event(
    data: &str,
    reply: &mut ModelReply,
    partial: &mut String,
    items: &mut Vec<Value>,
) -> Result<bool, String> {
    let ev = reply_object(data)?;
    let response = &ev["response"];
    keep_first(&mut reply.response_model, &response["model"], "model")?;
    keep_first(&mut reply.response_id, &response["id"], "response id")?;
    let usage = &response["usage"];
    if usage.is_object() {
        reply.prompt_tokens = usage["input_tokens"].as_u64();
        reply.cached_tokens = usage["input_tokens_details"]["cached_tokens"].as_u64();
        reply.cache_write_tokens = usage["input_tokens_details"]["cache_write_tokens"].as_u64();
        reply.completion_tokens = usage["output_tokens"].as_u64();
        reply.reasoning_tokens = usage["output_tokens_details"]["reasoning_tokens"].as_u64();
    }
    match ev["type"].as_str() {
        Some("response.output_text.delta") => {
            partial.push_str(optional_str(&ev["delta"], "text delta")?)
        }
        Some("response.output_item.done") => items.push(ev["item"].clone()),
        Some("response.failed") => return Err(explain(&response["error"])),
        Some("response.incomplete") => {
            let why = response["incomplete_details"]["reason"].as_str().unwrap_or("no reason given");
            return Err(format!("reply was cut short: {why}"));
        }
        Some("error") => {
            return Err(explain(if ev["error"].is_object() { &ev["error"] } else { &ev }))
        }
        Some("response.completed") => {
            let output = match response["output"].as_array() {
                Some(all) if !all.is_empty() => all.clone(),
                _ => std::mem::take(items),
            };
            take_output(reply, output)?;
            return Ok(true);
        }
        Some(_) => {}
        None => return Err("invalid reply: an event has no type".to_string()),
    }
    Ok(false)
}

fn take_output(reply: &mut ModelReply, output: Vec<Value>) -> Result<(), String> {
    let (mut texts, mut calls) = (Vec::new(), Vec::new());
    for item in &output {
        match item["type"].as_str() {
            Some("reasoning") => {}
            Some("message") => {
                let mut text = String::new();
                for part in item["content"].as_array().ok_or("invalid reply: message has no content")? {
                    text += match part["type"].as_str() {
                        Some("output_text") => optional_str(&part["text"], "text")?,
                        Some("refusal") => optional_str(&part["refusal"], "refusal")?,
                        other => return Err(format!("unsupported message content {other:?}")),
                    };
                }
                texts.push(text);
            }
            Some("function_call") => {
                if !matches!(optional_str(&item["namespace"], "namespace")?, "" | NAMESPACE) {
                    return Err(format!("invalid tool call: unknown namespace {}", item["namespace"]));
                }
                calls.push(json!({"id": item["call_id"], "type": "function",
                    "function": {"name": item["name"], "arguments": item["arguments"]}}));
            }
            other => return Err(format!("unsupported output item {other:?}")),
        }
    }
    reply.tool_calls = parse_tool_calls_value(Some(&Value::Array(calls)))?;
    reply.text = texts.join("\n\n");
    if reply.text.is_empty() && reply.tool_calls.is_empty() {
        return Err("reply has no content".to_string());
    }
    reply.items = output;
    reply.status = ReplyStatus::Completed;
    reply.error = None;
    Ok(())
}

/// What a refused request means and what the operator can do, from its body.
pub fn explain_http(status: u16, raw: &str) -> String {
    let body: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    if body["error"].is_object() {
        return explain(&body["error"]);
    }
    let detail = body["detail"].as_str().unwrap_or(raw);
    let detail: String = detail.chars().take(400).collect();
    match status {
        401 | 403 => format!("{SIGN_IN}: {detail}"),
        503 => format!("{TEMPORARY}: {detail}"),
        _ => detail,
    }
}

const SIGN_IN: &str = "OpenAI refused the sign-in or its permission; sign in again and allow plan use";
const TEMPORARY: &str = "OpenAI could not check the plan; a temporary fault, not an empty allowance. \
                         You may send again";

fn explain(error: &Value) -> String {
    let code = error["code"].as_str().unwrap_or("no code");
    let text: String = error["message"].as_str().unwrap_or("").chars().take(400).collect();
    let hint = match code {
        "subscription_sharing_usage_limit_exceeded" => {
            "a plan, workspace or app limit was reached; OpenAI does not say which. \
             See https://chatgpt.com/settings/usage"
        }
        "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" => TEMPORARY,
        "subscription_sharing_user_not_eligible" => "this account may not use its plan here",
        "subscription_sharing_invalid_user"
        | "chatpass_v2_scope_not_authorized"
        | "chatpass_v2_invalid_authorization_context" => SIGN_IN,
        "subscription_sharing_unsupported_capability" | "subscription_sharing_route_not_supported" => {
            "Skein sent something this route does not support; sending it again will not help"
        }
        _ => return format!("provider error {code}: {text}"),
    };
    match error["param"].as_str() {
        Some(p) => format!("{hint} [{code}, {p}]: {text}"),
        None => format!("{hint} [{code}]: {text}"),
    }
}
