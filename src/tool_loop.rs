//! Bounded Phase 2A read-only tool round-trip engine (I-1..I-14, I-18).
//!
//! Opt-in only: never entered when `cfg.read_tool_enabled()` is false (`I-1`, `I-2`).
//! Reuses `engine::dispatch_single_step` as the sole authoritative B3 6-step inference
//! mechanism (`I-17`), adding orthogonal policy evaluation (`src/policy.rs`), OS confinement
//! (`src/sandbox.rs`), durable tool intent/receipts (`I-9`), and safe-boundary cancellation.

use crate::config::{validate_no_duplicate_json_keys, HonkConfig, RunLimitsConfig};
use crate::durability::trigger_sigkill;
use crate::engine::{
    assemble_messages, dispatch_single_step, resolve_api_key, validate_thread_not_partial,
    CrashStep, RunOutcome, ToolExecutionSummary,
};
use crate::http_client::{read_tool_wire_schema, ChatMessage};
use crate::money::{BillingOutcome, PicoUsd};
use crate::policy::{evaluate_read_policy, PolicyDecision};
use crate::sandbox::execute_confined_read;
use crate::store::{ThreadEventKind, ThreadWriter, ToolIntentPayload, ToolReceiptPayload};
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_cancel_signal(_sig: libc::c_int) {
    CANCEL_REQUESTED.store(true, Ordering::SeqCst);
}

/// Install POSIX SIGINT/SIGTERM handlers that request cancellation strictly at safe boundaries.
/// Uses SA_RESTART so in-flight durable log writes finish cleanly before aborting at the boundary.
pub fn install_signal_handlers() {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = handle_cancel_signal as *const () as usize;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        let _ = libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        let _ = libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
    }
}

pub fn reset_cancel_flag() {
    CANCEL_REQUESTED.store(false, Ordering::SeqCst);
}

pub fn request_cancel() {
    CANCEL_REQUESTED.store(true, Ordering::SeqCst);
}

pub fn is_cancelled() -> bool {
    CANCEL_REQUESTED.load(Ordering::SeqCst)
}

/// Narrow deterministic test hook for safe-boundary cancellation verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelBoundary {
    None,
    BeforeFirstRequest,
    BeforeToolExec,
    AfterToolBeforeFinalRequest,
}

impl CancelBoundary {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "before_first_request" => Ok(Self::BeforeFirstRequest),
            "before_tool_exec" => Ok(Self::BeforeToolExec),
            "after_tool_before_final_request" => Ok(Self::AfterToolBeforeFinalRequest),
            other => Err(format!("unknown cancel boundary: {other}")),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadToolArgs {
    path: String,
}

fn parse_read_tool_args(raw: &str) -> Result<ReadToolArgs, String> {
    validate_no_duplicate_json_keys(raw)
        .map_err(|e| format!("invalid_tool_arguments: duplicate/malformed JSON: {e}"))?;
    serde_json::from_str::<ReadToolArgs>(raw)
        .map_err(|e| format!("invalid_tool_arguments: expected {{\"path\":\"...\"}}: {e}"))
}

fn check_wall_remaining(start: Instant, max_wall: Duration) -> Result<Duration, String> {
    let elapsed = start.elapsed();
    if elapsed >= max_wall {
        return Err(format!(
            "wall_time_exceeded: elapsed {}ms >= limit {}ms",
            elapsed.as_millis(),
            max_wall.as_millis()
        ));
    }
    Ok(max_wall - elapsed)
}

fn check_cancel(current: CancelBoundary, hook: CancelBoundary, stage: &str) -> Result<(), String> {
    if is_cancelled() || hook == current {
        return Err(format!("cancelled_at_safe_boundary:{stage}"));
    }
    Ok(())
}

/// Execute one bounded Phase 2A read-only tool round trip inside an ephemeral worker.
pub fn execute_tool_run(
    cfg: &HonkConfig,
    op_id: &str,
    user_prompt: &str,
    thread_dir: Option<&Path>,
    crash_step: CrashStep,
    cancel_boundary: CancelBoundary,
) -> Result<RunOutcome, String> {
    let start = Instant::now();

    // Pre-intent validation: completely side-effect-free on refusal.
    if !cfg.authority.allow_dispatch {
        return Err(
            "authority_revoked: cfg.authority.allow_dispatch=false blocks dispatch".to_string(),
        );
    }
    cfg.validate()?;
    let read_cfg = cfg
        .tools
        .as_ref()
        .and_then(|t| t.read.as_ref())
        .filter(|r| r.enabled)
        .ok_or_else(|| "read tool is not enabled".to_string())?;
    let policy_cfg = cfg
        .policy
        .as_ref()
        .ok_or_else(|| "tools_require_explicit_policy".to_string())?;
    let exec_cfg = cfg
        .execution
        .as_ref()
        .ok_or_else(|| "tools_require_explicit_execution_backend".to_string())?;
    let limits = cfg.limits.clone().unwrap_or_else(RunLimitsConfig::default);
    let max_wall = Duration::from_secs(limits.max_wall_seconds);

    check_cancel(
        CancelBoundary::BeforeFirstRequest,
        cancel_boundary,
        "before_first_request",
    )?;

    let api_key = resolve_api_key(cfg)?;
    let mut thread_writer: Option<ThreadWriter> = match thread_dir {
        Some(td) => {
            let w = ThreadWriter::open(td)?;
            let unresolved = w.unresolved_intents();
            if !unresolved.is_empty() {
                return Err(format!(
                    "uncertain_external_effect: thread has unresolved intent(s) {unresolved:?}; refusing automatic retry or continuation until reconciled"
                ));
            }
            Some(w)
        }
        None => None,
    };

    if let Some(ref w) = thread_writer {
        validate_thread_not_partial(w.events())?;
    }

    let tool_schemas = vec![read_tool_wire_schema()];
    let initial_history = thread_writer.as_ref().map(|w| w.events()).unwrap_or(&[]);
    let mut messages =
        assemble_messages(cfg.system_prompt.as_deref(), initial_history, user_prompt);

    let mut requests_executed: u32 = 0;
    let mut tools_executed: u32 = 0;
    let mut tool_summaries: Vec<ToolExecutionSummary> = Vec::new();
    let mut total_settled_picos: i128 = 0;
    let mut all_billing_known = true;

    loop {
        if requests_executed >= limits.max_requests {
            return Err(format!(
                "request_limit_exceeded: reached limits.max_requests={}",
                limits.max_requests
            ));
        }
        let rem_wall = check_wall_remaining(start, max_wall)?;
        if !cfg.authority.allow_dispatch {
            return Err("authority_revoked: allow_dispatch=false".to_string());
        }

        let step_num = requests_executed + 1;
        let req_op_id = format!("{op_id}-r{step_num}");
        let intent_prompt = if step_num == 1 {
            user_prompt.to_string()
        } else {
            format!("[tool_round_trip_step_{step_num}]")
        };
        let http_timeout = Duration::from_secs(cfg.route.timeout_seconds).min(rem_wall);

        let step = dispatch_single_step(
            cfg,
            api_key.as_deref(),
            &req_op_id,
            &intent_prompt,
            &messages,
            Some(&tool_schemas),
            &mut thread_writer,
            crash_step,
            http_timeout,
            None,
        )?;
        requests_executed += 1;

        match &step.resp.billing {
            BillingOutcome::Settled { cost_picos } => {
                total_settled_picos = total_settled_picos
                    .checked_add(cost_picos.as_picos())
                    .ok_or_else(|| "settled cost overflow".to_string())?;
            }
            BillingOutcome::VerifiedZero { .. } => {}
            BillingOutcome::Unknown { .. } => {
                all_billing_known = false;
            }
        }

        // Terminal assistant text answer (no tool calls requested).
        if step.resp.tool_calls.is_empty() {
            if let Some(ref mut w) = thread_writer {
                w.append(
                    &format!("{op_id}:user"),
                    ThreadEventKind::UserMessage,
                    None,
                    user_prompt.as_bytes(),
                )?;
                w.append(
                    &format!("{op_id}:assistant"),
                    ThreadEventKind::AssistantMessage,
                    None,
                    step.resp.assistant_text.as_bytes(),
                )?;
            }
            let total_settled = if all_billing_known {
                PicoUsd::from_picos(total_settled_picos).ok()
            } else {
                None
            };
            return Ok(RunOutcome {
                op_id: op_id.to_string(),
                assistant_text: step.resp.assistant_text,
                http_status: step.resp.http_status,
                response_provider: step.resp.response_provider,
                response_model: step.resp.response_model,
                prompt_tokens: step.resp.prompt_tokens,
                cached_tokens: step.resp.cached_tokens,
                completion_tokens: step.resp.completion_tokens,
                reasoning_tokens: step.resp.reasoning_tokens,
                candidate_max_picos: step.candidate_max_picos,
                billing: step.resp.billing,
                wire_request_bytes: step.wire_request_bytes,
                wire_request_sha256: step.wire_request_sha256,
                requests_executed: Some(requests_executed),
                tool_executions: Some(tool_summaries),
                total_billing_settled_picos: total_settled,
            });
        }

        // Safe boundary AFTER Request N receipt+settle and BEFORE any tool execution.
        check_cancel(
            CancelBoundary::BeforeToolExec,
            cancel_boundary,
            "before_tool_exec",
        )?;

        let remaining_tools = limits.max_tool_calls.saturating_sub(tools_executed);
        if step.resp.tool_calls.len() > remaining_tools as usize {
            return Err(format!(
                "tool_call_limit_exceeded: requested {} tool call(s), only {} remaining (max_tool_calls={})",
                step.resp.tool_calls.len(),
                remaining_tools,
                limits.max_tool_calls
            ));
        }

        let assistant_content = if step.resp.assistant_text.is_empty() {
            None
        } else {
            Some(step.resp.assistant_text.clone())
        };
        messages.push(ChatMessage::assistant_tool_calls(
            assistant_content,
            step.resp.tool_calls.clone(),
        ));

        for call in &step.resp.tool_calls {
            if call.function.name != "read" {
                return Err(format!(
                    "unsupported_tool_requested: {:?} (Phase 2A permits only allowlisted 'read')",
                    call.function.name
                ));
            }
            let args = parse_read_tool_args(&call.function.arguments)?;
            let tool_step = tools_executed + 1;
            let tool_op_id = format!("{op_id}-t{tool_step}");

            // Orthogonal declarative policy check (what is permitted).
            let canonical_path = match evaluate_read_policy(policy_cfg, &args.path) {
                PolicyDecision::Allow { canonical_path, .. } => canonical_path,
                PolicyDecision::Ask { reason } => {
                    let msg = format!(
                        "approval_unavailable: non-interactive mode fails closed on policy 'ask' ({reason})"
                    );
                    record_non_executed_tool_receipt(
                        &mut thread_writer,
                        &tool_op_id,
                        &call.id,
                        &args.path,
                        "ask",
                        exec_cfg.backend.as_str(),
                        &msg,
                    )?;
                    return Err(msg);
                }
                PolicyDecision::Deny { reason } => {
                    let msg = format!("policy_denied: {reason}");
                    record_non_executed_tool_receipt(
                        &mut thread_writer,
                        &tool_op_id,
                        &call.id,
                        &args.path,
                        "deny",
                        exec_cfg.backend.as_str(),
                        &msg,
                    )?;
                    return Err(msg);
                }
                PolicyDecision::HardDeny { reason } => {
                    let msg = format!("policy_hard_denied: {reason}");
                    record_non_executed_tool_receipt(
                        &mut thread_writer,
                        &tool_op_id,
                        &call.id,
                        &args.path,
                        "hard_deny",
                        exec_cfg.backend.as_str(),
                        &msg,
                    )?;
                    return Err(msg);
                }
            };

            let rem_wall = check_wall_remaining(start, max_wall)?;

            // Persist durable ToolIntent BEFORE spawning OS-confined execution (`I-9`).
            if let Some(ref mut w) = thread_writer {
                let intent = ToolIntentPayload {
                    tool_op_id: tool_op_id.clone(),
                    call_id: call.id.clone(),
                    tool_name: "read".to_string(),
                    requested_path: args.path.clone(),
                    canonical_path: canonical_path.to_string_lossy().into_owned(),
                    backend: exec_cfg.backend.as_str().to_string(),
                    policy_decision: "allow".to_string(),
                };
                let bytes = serde_json::to_vec(&intent)
                    .map_err(|e| format!("serialize ToolIntent: {e}"))?;
                w.append(
                    &format!("{tool_op_id}:intent"),
                    ThreadEventKind::ToolIntent,
                    Some(&tool_op_id),
                    &bytes,
                )?;
                if crash_step == CrashStep::AfterToolIntentBeforeExec {
                    trigger_sigkill();
                }
            }

            // Orthogonal OS-confined execution (where execution runs).
            let exec_res = execute_confined_read(exec_cfg, read_cfg, &canonical_path, rem_wall);
            tools_executed += 1;

            if crash_step == CrashStep::AfterToolExecBeforeReceipt {
                trigger_sigkill();
            }

            let read_out = match exec_res {
                Ok(out) => out,
                Err(exec_err) => {
                    if let Some(ref mut w) = thread_writer {
                        let receipt = ToolReceiptPayload {
                            tool_op_id: tool_op_id.clone(),
                            call_id: call.id.clone(),
                            tool_name: "read".to_string(),
                            requested_path: args.path.clone(),
                            executed: true,
                            policy_decision: "allow".to_string(),
                            backend: exec_cfg.backend.as_str().to_string(),
                            bytes_read: None,
                            file_size: None,
                            truncated: false,
                            content_sha256: None,
                            error_detail: Some(exec_err.clone()),
                        };
                        match serde_json::to_vec(&receipt) {
                            Ok(b) => {
                                if let Err(append_err) = w.append(
                                    &format!("{tool_op_id}:receipt"),
                                    ThreadEventKind::ToolReceipt,
                                    Some(&tool_op_id),
                                    &b,
                                ) {
                                    return Err(format!(
                                        "{exec_err}; failed to persist tool failure receipt: {append_err}"
                                    ));
                                }
                            }
                            Err(ser_err) => {
                                return Err(format!(
                                    "{exec_err}; failed to serialize tool failure receipt: {ser_err}"
                                ));
                            }
                        }
                    }
                    return Err(exec_err);
                }
            };

            if let Some(ref mut w) = thread_writer {
                let receipt = ToolReceiptPayload {
                    tool_op_id: tool_op_id.clone(),
                    call_id: call.id.clone(),
                    tool_name: "read".to_string(),
                    requested_path: args.path.clone(),
                    executed: true,
                    policy_decision: "allow".to_string(),
                    backend: exec_cfg.backend.as_str().to_string(),
                    bytes_read: Some(read_out.bytes_read),
                    file_size: Some(read_out.file_size),
                    truncated: read_out.truncated,
                    content_sha256: Some(read_out.content_sha256.clone()),
                    error_detail: None,
                };
                let bytes = serde_json::to_vec(&receipt)
                    .map_err(|e| format!("serialize ToolReceipt: {e}"))?;
                w.append(
                    &format!("{tool_op_id}:receipt"),
                    ThreadEventKind::ToolReceipt,
                    Some(&tool_op_id),
                    &bytes,
                )?;
            }

            tool_summaries.push(ToolExecutionSummary {
                tool_op_id,
                call_id: call.id.clone(),
                tool_name: "read".to_string(),
                requested_path: args.path.clone(),
                canonical_path: canonical_path.to_string_lossy().into_owned(),
                policy_decision: "allow".to_string(),
                backend: exec_cfg.backend.as_str().to_string(),
                bytes_read: read_out.bytes_read,
                file_size: read_out.file_size,
                truncated: read_out.truncated,
                content_sha256: read_out.content_sha256.clone(),
            });

            let tool_msg_payload = serde_json::to_string(&json!({
                "path": args.path,
                "bytes_read": read_out.bytes_read,
                "file_size": read_out.file_size,
                "truncated": read_out.truncated,
                "content_sha256": read_out.content_sha256,
                "content": read_out.content,
            }))
            .map_err(|e| format!("serialize tool result message: {e}"))?;
            messages.push(ChatMessage::tool_result(&call.id, "read", tool_msg_payload));
        }

        // Safe boundary AFTER tool receipt and BEFORE next inference request.
        check_cancel(
            CancelBoundary::AfterToolBeforeFinalRequest,
            cancel_boundary,
            "after_tool_before_final_request",
        )?;
    }
}

fn record_non_executed_tool_receipt(
    thread_writer: &mut Option<ThreadWriter>,
    tool_op_id: &str,
    call_id: &str,
    requested_path: &str,
    decision: &str,
    backend: &str,
    error_detail: &str,
) -> Result<(), String> {
    if let Some(ref mut w) = thread_writer {
        let receipt = ToolReceiptPayload {
            tool_op_id: tool_op_id.to_string(),
            call_id: call_id.to_string(),
            tool_name: "read".to_string(),
            requested_path: requested_path.to_string(),
            executed: false,
            policy_decision: decision.to_string(),
            backend: backend.to_string(),
            bytes_read: None,
            file_size: None,
            truncated: false,
            content_sha256: None,
            error_detail: Some(error_detail.to_string()),
        };
        let bytes = serde_json::to_vec(&receipt)
            .map_err(|e| format!("serialize denied ToolReceipt: {e}"))?;
        w.append(
            &format!("{tool_op_id}:receipt"),
            ThreadEventKind::ToolReceipt,
            Some(tool_op_id),
            &bytes,
        )
        .map_err(|append_err| {
            format!("{error_detail}; failed to persist denied ToolReceipt: {append_err}")
        })?;
    }
    Ok(())
}
