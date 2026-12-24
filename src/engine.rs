//! The run loop. It asks the journal what happens next, does it, and records it.
//!
//! Every model call follows the same steps: journal the intent, reserve under a strict cap,
//! send once, journal the receipt, settle. Nothing is ever sent or run twice by Skein itself.
//! A failure ends the run or becomes a result for the model; it never strands the thread (`I-19`).

use crate::config::{validate_no_duplicate_json_keys, Billing, SkeinConfig, RunLimitsConfig};
use crate::credential::{is_credential, read_key};
use crate::exec::{End, View};
use crate::durability::{sha256_hex, trigger_sigkill};
use crate::follow::{attend, Live};
use crate::http_client::{
    dispatch, read_tool_wire_schema, Api, ChatMessage, ModelReply, ReplyStatus, ToolCall,
};
use crate::interrupt::{is_cancelled, send_and_heed};
use crate::journal::{self, render, Effect, Journal, ModelRequest, Next, Outcome, Record, Speaker, ToolResult, Watch, Why};
use crate::ledger::{self, OpLedgerState, SettleResult};
use crate::money::{compute_candidate_max_picos, BillingOutcome, PicoUsd};
use crate::plan;
use crate::policy::{evaluate_read_policy, PolicyDecision};
use crate::sandbox::execute_confined_read;
use crate::spend::Spend;
use crate::terms::Terms;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Narrow test-only crash-injection points covering EVERY pair of B3 steps (1->2..5->6)
/// plus Phase 2A tool execution boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashStep {
    None,
    AfterIntentBeforeReserve,
    AfterReserveBeforeDispatch,
    AfterDispatchBeforeReceipt,
    AfterReceiptBeforeSettle,
    AfterToolIntentBeforeExec,
    AfterToolExecBeforeReceipt,
}

impl CrashStep {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "after_intent_before_reserve" => Ok(Self::AfterIntentBeforeReserve),
            "after_reserve_before_dispatch" => Ok(Self::AfterReserveBeforeDispatch),
            "after_dispatch_before_receipt" => Ok(Self::AfterDispatchBeforeReceipt),
            "after_receipt_before_settle" => Ok(Self::AfterReceiptBeforeSettle),
            "after_tool_intent_before_exec" => Ok(Self::AfterToolIntentBeforeExec),
            "after_tool_exec_before_receipt" => Ok(Self::AfterToolExecBeforeReceipt),
            other => Err(format!("unknown crash step: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolExecutionSummary {
    pub tool_op_id: String,
    pub call_id: String,
    pub tool_name: String,
    pub requested_path: String,
    pub canonical_path: String,
    pub policy_decision: String,
    pub backend: String,
    pub bytes_read: u64,
    pub file_size: u64,
    pub truncated: bool,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunOutcome {
    pub op_id: String,
    pub assistant_text: String,
    pub http_status: u16,
    pub response_provider: Option<String>,
    pub response_model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub candidate_max_picos: PicoUsd,
    pub billing: BillingOutcome,
    pub wire_request_bytes: usize,
    pub wire_request_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests_executed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_executions: Option<Vec<ToolExecutionSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_billing_settled_picos: Option<PicoUsd>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileReport {
    pub settled_from_receipts: Vec<String>,
    #[serde(default)]
    pub unsettled_from_receipts: Vec<String>,
    #[serde(default)]
    pub accounting_breaches: Vec<String>,
    pub already_settled_idempotent: Vec<String>,
    pub uncertain_intents_without_receipt: Vec<String>,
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

/// Local byte-level estimate only. It does not bound provider transformations or hidden fees.
fn conservative_prompt_tokens_upper(messages: &[ChatMessage]) -> u64 {
    let total_bytes: usize = messages.iter().map(|m| m.approx_byte_len()).sum();
    (total_bytes as u64).saturating_add(64)
}

fn apply_prompt_transform_overhead(
    tokens: u64,
    overhead_bps: u32,
) -> Result<u64, String> {
    let factor = 10_000i128 + overhead_bps as i128;
    let numerator = (tokens as i128)
        .checked_mul(factor)
        .ok_or_else(|| "prompt transformation bound overflow".to_string())?;
    let ceiled = (numerator + 9_999) / 10_000;
    u64::try_from(ceiled).map_err(|_| "prompt transformation bound overflow".to_string())
}

/// Why a run ended without an answer.
struct Ended {
    why: Why,
    error: String,
}

impl From<String> for Ended {
    fn from(error: String) -> Self {
        Self { why: Why::Failed, error }
    }
}

impl From<&str> for Ended {
    fn from(error: &str) -> Self {
        error.to_string().into()
    }
}

fn limit(error: String) -> Ended {
    Ended { why: Why::Limit, error }
}

fn stopped(error: String) -> Ended {
    Ended { why: Why::Stopped, error }
}

struct Step {
    reply: ModelReply,
    reserved: PicoUsd,
    request_bytes: usize,
    request_sha256: String,
}

/// The worst case a strict cap must cover.
#[derive(Default)]
struct Bound {
    max: PicoUsd,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

fn strict_cap_bound(cfg: &SkeinConfig, records: &[Record]) -> Result<Bound, String> {
    if cfg.budget.is_none() || cfg.route.billing == Billing::Local {
        return Ok(Bound::default());
    }
    let pb = cfg.validated_pricing_bound()?.ok_or("missing pricing_bound under strict cap")?;
    let prompt = apply_prompt_transform_overhead(
        conservative_prompt_tokens_upper(&render(cfg.system_prompt.as_deref(), &cfg.route.model, records)),
        pb.prompt_transform_overhead_bps,
    )?;
    if prompt > pb.max_prompt_tokens {
        return Err(format!(
            "prompt_tokens_upper {prompt} exceeds pricing_bound.max_prompt_tokens {}",
            pb.max_prompt_tokens
        ));
    }
    let completion = cfg.route.max_tokens.ok_or("missing max_tokens under strict cap")?;
    let max = compute_candidate_max_picos(
        prompt,
        completion,
        pb.input_picos_per_1m,
        pb.output_picos_per_1m,
        pb.per_request_picos,
        pb.safety_buffer_bps,
    )?;
    Ok(Bound { max, prompt_tokens: Some(prompt), completion_tokens: Some(completion) })
}

/// How a reply exceeded its reservation, if it did.
fn find_breach(reply: &ModelReply, bound: &Bound) -> Option<String> {
    let over = |what: &str, got: Option<u64>, max: Option<u64>, name: &str| match (got, max) {
        (Some(g), Some(m)) if g > m => Some(format!("accounting_breach:{what}:{g} > {name}:{m}")),
        _ => None,
    };
    let cost = reply.billing.reported_cost_picos().filter(|c| *c > bound.max).map(|c| {
        format!(
            "accounting_breach:reported_cost:{} > reserved:{}",
            c.as_picos(),
            bound.max.as_picos()
        )
    });
    cost.or_else(|| {
        over("reported_prompt_tokens", reply.prompt_tokens, bound.prompt_tokens, "upper")
    })
    .or_else(|| {
        over("reported_completion_tokens", reply.completion_tokens, bound.completion_tokens, "bound")
    })
    .or_else(|| {
        over("reported_reasoning_tokens", reply.reasoning_tokens, bound.completion_tokens, "bound")
    })
}

/// Ties a ledger reservation to one intent of one thread.
fn ledger_lineage(j: &Journal) -> (String, HashSet<String>) {
    let t = j.thread();
    let intents = t.records.iter().zip(&t.shas);
    let present = intents
        .filter(|(r, _)| matches!(r, Record::Intent { effect: Effect::Model(_), .. }))
        .map(|(_, sha)| format!("intent:{sha}"))
        .collect();
    (format!("thread:{}", t.id()), present)
}

/// How a model call is made, apart from what it says.
struct Call<'a> {
    cfg: &'a SkeinConfig,
    api_key: Option<&'a str>,
    tools: &'a [Value],
    crash_step: CrashStep,
    /// Where the text is shown while it comes in, for a stored thread.
    live: Option<&'a Arc<File>>,
    /// Being asked to stop does not wait for the reply.
    prompt_stop: bool,
}

/// One model call, from intent to settled receipt. The only way Skein sends inference.
fn call_model(call: &Call, id: &str, j: &mut Journal, timeout: Duration) -> Result<Step, String> {
    let Call { cfg, api_key, tools, crash_step, live, prompt_stop } = *call;
    let api = Api::of(&cfg.route);
    let params = api.params(&cfg.route, tools);
    let records = &j.thread().records;
    let body = journal::request(api, cfg.system_prompt.as_deref(), &params, records)?;
    let request_sha256 = sha256_hex(&body);
    let bound = strict_cap_bound(cfg, records)?;
    let budget = match (&cfg.budget, cfg.validated_cap_picos()?) {
        (Some(b), Some(cap)) => Some((Path::new(&b.ledger_dir), cap)),
        _ => None,
    };
    let (lineage, earlier) = ledger_lineage(j);
    if let Some((dir, _)) = budget {
        ledger::validate_lineage_authority(&ledger::inspect_readonly(dir)?, &lineage, &earlier)?;
    }

    let request = ModelRequest {
        api,
        base_url: cfg.route.base_url.clone(),
        billing: Some(cfg.route.billing),
        system: cfg.system_prompt.clone(),
        params,
        request_sha256: request_sha256.clone(),
        reserved: bound.max,
    };
    j.append(Record::Intent { id: id.to_string(), effect: Effect::Model(request) })?;
    if crash_step == CrashStep::AfterIntentBeforeReserve {
        trigger_sigkill();
    }

    let started = Instant::now();
    let receipt = |reply: &ModelReply| Record::Receipt {
        id: id.to_string(),
        duration_ms: started.elapsed().as_millis() as u64,
        outcome: Outcome::Model(reply.clone()),
    };

    if let Some((dir, cap)) = budget {
        let stored = !j.thread().id().is_empty();
        let binding = match j.thread().shas.last() {
            Some(sha) if stored => format!("{lineage}|intent:{sha}"),
            _ => "stateless_no_store".to_string(),
        };
        let authority = stored.then_some((lineage.as_str(), &earlier));
        if let Err(refused) =
            ledger::reserve_atomic_with_lineage(dir, id, &binding, bound.max, cap, authority)
        {
            let billing = BillingOutcome::VerifiedZero {
                reason: "aborted_before_dispatch_cap_rejected".to_string(),
            };
            let reply =
                ModelReply::without_reply(ReplyStatus::NotSent, billing, refused.clone());
            return Err(match j.append(receipt(&reply)) {
                Ok(()) => refused,
                Err(e) => format!("{refused}; failed to persist cap-rejection receipt: {e}"),
            });
        }
        if crash_step == CrashStep::AfterReserveBeforeDispatch {
            trigger_sigkill();
        }
    }

    let sane = if bound.max.is_zero() {
        PicoUsd::parse_decimal_str("1000.00", false).ok()
    } else {
        PicoUsd::from_picos(bound.max.as_picos().saturating_mul(10)).ok()
    };
    let request_bytes = body.len();
    let mut text = Live::begin(live, id, api_key, api);
    let session = j.thread().id();
    let mut reply = if prompt_stop {
        send_and_heed(cfg, api_key, session, body, sane, timeout, text)
    } else {
        dispatch(&cfg.route, api_key, session, &body, sane, timeout, &mut |l| text.hear(l))
    };
    if crash_step == CrashStep::AfterDispatchBeforeReceipt {
        trigger_sigkill();
    }

    let mut escaped = false;
    if reply.is_2xx() {
        if let Some(want) = &cfg.route.expected_response_provider {
            let got = reply.response_provider.as_deref();
            escaped = !got.is_some_and(|g| g.eq_ignore_ascii_case(want));
            if escaped {
                reply.status = ReplyStatus::Failed;
                reply.error = Some(format!("provider_escape: expected {want:?}, got {got:?}"));
            }
        }
        let want = cfg.route.expected_response_model.as_ref().unwrap_or(&cfg.route.model);
        if reply.status == ReplyStatus::Completed && reply.response_model.as_ref() != Some(want) {
            reply.status = ReplyStatus::Failed;
            reply.error = Some(format!(
                "model_mismatch: expected {want:?}, got {:?}",
                reply.response_model
            ));
        }
        if tools.is_empty() && !reply.tool_calls.is_empty() && reply.error.is_none() {
            reply.status = ReplyStatus::Failed;
            reply.error = Some("reply asks for tools that were not offered".to_string());
        }
    }
    let breach = budget.and_then(|_| find_breach(&reply, &bound)).filter(|_| reply.is_2xx());
    if let Some(b) = &breach {
        reply.error = Some(match reply.error.take() {
            Some(e) => format!("{e}; {b}"),
            None => b.clone(),
        });
    }

    let mut errors: Vec<String> = reply.error.iter().cloned().collect();
    if let Some(http) = reply.http_status.filter(|_| reply.status == ReplyStatus::Refused) {
        errors = vec![format!("upstream HTTP {http}: {}", errors.join("; "))];
    }
    let kept = j.append(receipt(&reply));
    Live::end(live);
    if let Err(e) = kept {
        // Without a durable receipt the outcome is unknown, so any reservation stays held.
        errors.push(format!("failed to persist receipt: {e}"));
        return Err(errors.join("; "));
    }
    if crash_step == CrashStep::AfterReceiptBeforeSettle {
        trigger_sigkill();
    }

    if let Some((dir, _)) = budget {
        if reply.is_2xx() && (!escaped || breach.is_some()) {
            if let Err(e) =
                ledger::settle_idempotent_with_breach(dir, id, &reply.billing, breach.as_deref())
            {
                errors.push(format!("failed to settle in ledger: {e}"));
            }
        } else if let Err(e) = ledger::mark_unsettled(dir, id, &errors.join("; ")) {
            errors.push(format!("failed to mark unsettled liability in ledger: {e}"));
        }
    }
    if errors.is_empty() {
        Ok(Step { reply, reserved: bound.max, request_bytes, request_sha256 })
    } else {
        Err(errors.join("; "))
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecArgs {
    command: String,
}

/// Run one shell command in the view. A failing command is an ordinary result, not an error.
fn run_exec(view: &View, call: &ToolCall, wall: Duration) -> ToolResult {
    let refuse = |ran: bool, error: String| ToolResult {
        ran,
        content: json!({"error": error}).to_string(),
        error: Some(error),
    };
    let args = match validate_no_duplicate_json_keys(&call.function.arguments)
        .and_then(|()| serde_json::from_str(&call.function.arguments).map_err(|e| e.to_string()))
    {
        Ok(ExecArgs { command }) => command,
        Err(e) => {
            return refuse(false, format!("invalid_tool_arguments: expected {{\"command\":\"...\"}}: {e}"))
        }
    };
    let done = match view.run(&args, wall, is_cancelled) {
        Ok(done) => done,
        Err(e) => return refuse(true, format!("exec_failed: {e}")),
    };
    let mut content = json!({"output": done.output.text()});
    if done.output.omitted() > 0 {
        content["omitted_bytes"] = json!(done.output.omitted());
    }
    let error = match done.end {
        End::Exited(code) => {
            content["exit_code"] = json!(code);
            None
        }
        End::Signalled(signal) => Some(format!("killed_by_signal: {signal}")),
        End::TimedOut => Some("timed_out: the command was stopped at its time limit".to_string()),
        End::Cancelled => Some("cancelled: the operator stopped the command".to_string()),
    };
    if let Some(e) = &error {
        content["error"] = json!(e);
    }
    ToolResult { ran: true, error, content: content.to_string() }
}

/// Run one tool call the model asked for. Whatever goes wrong becomes a result it can read.
fn run_read(
    cfg: &SkeinConfig,
    id: &str,
    call: &ToolCall,
    wall: Duration,
) -> (ToolResult, Option<ToolExecutionSummary>) {
    let refuse = |ran: bool, error: String| {
        let content = json!({"error": error}).to_string();
        (ToolResult { ran, error: Some(error), content }, None)
    };
    let (Some(read_cfg), Some(policy), Some(exec)) =
        (cfg.tools.as_ref().and_then(|t| t.read.as_ref()), &cfg.policy, &cfg.execution)
    else {
        return refuse(false, "read is not enabled".to_string());
    };
    if call.function.name != "read" {
        return refuse(
            false,
            format!("unsupported_tool_requested: {:?}", call.function.name),
        );
    }
    let args = match parse_read_tool_args(&call.function.arguments) {
        Ok(a) => a,
        Err(e) => return refuse(false, e),
    };
    let path = match evaluate_read_policy(policy, &args.path) {
        PolicyDecision::Allow { canonical_path, .. } => canonical_path,
        PolicyDecision::Ask { reason } => {
            return refuse(
                false,
                format!("approval_unavailable: nobody can approve this read now ({reason})"),
            )
        }
        PolicyDecision::Deny { reason } => return refuse(false, format!("policy_denied: {reason}")),
        PolicyDecision::HardDeny { reason } => {
            return refuse(false, format!("policy_hard_denied: {reason}"))
        }
    };
    if cfg.route.credential_file.as_deref().is_some_and(|c| is_credential(c, &path)) {
        return refuse(false, "policy_hard_denied: credential_file".to_string());
    }
    let out = match execute_confined_read(exec, read_cfg, &path, wall) {
        Ok(o) => o,
        Err(e) => return refuse(true, e),
    };
    let content = json!({
        "path": args.path,
        "bytes_read": out.bytes_read,
        "file_size": out.file_size,
        "truncated": out.truncated,
        "content_sha256": out.content_sha256,
        "content": out.content,
    })
    .to_string();
    let summary = ToolExecutionSummary {
        tool_op_id: id.to_string(),
        call_id: call.id.clone(),
        tool_name: "read".to_string(),
        requested_path: args.path,
        canonical_path: path.to_string_lossy().into_owned(),
        policy_decision: "allow".to_string(),
        backend: exec.backend.as_str().to_string(),
        bytes_read: out.bytes_read,
        file_size: out.file_size,
        truncated: out.truncated,
        content_sha256: out.content_sha256,
    };
    (ToolResult { ran: true, error: None, content }, Some(summary))
}

fn renewal_id(op_id: &str) -> String {
    format!("{op_id}-renewal")
}

/// Renew an expired sign-in, recorded like every other effect.
fn renew_sign_in(
    cfg: &SkeinConfig,
    file: &str,
    op_id: &str,
    j: &mut Journal,
    needed_for: Duration,
) -> Result<String, String> {
    let (id, url) = (renewal_id(op_id), plan::token_url(&cfg.route.base_url));
    j.append(Record::Intent { id: id.clone(), effect: Effect::Renewal { url: url.clone() } })?;
    let began = Instant::now();
    let done = plan::renew(file, &url, needed_for);
    j.append(Record::Receipt {
        id,
        duration_ms: began.elapsed().as_millis() as u64,
        outcome: Outcome::Renewal { sent: done.sent, error: done.token.as_ref().err().cloned() },
    })?;
    done.token
}

/// How the operator moves a thread forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go<'a> {
    Say(&'a str),
    /// Continue from the last record. Refuses if that could send a model call twice.
    Continue,
    /// Continue, sending an unanswered model call again.
    Resend,
}

/// What a caller may add to a run.
#[derive(Default)]
pub struct Extras<'a> {
    /// Where anchors are kept, to notice a copy of a thread. A stored thread cannot run without it.
    pub anchors: Option<&'a Path>,
    pub role: Option<&'a str>,
    /// The operator accepts, for this run, earlier costs that nobody can estimate.
    pub accept_unknown_cost: bool,
    pub watch: Option<Watch>,
    /// What the thread goes by from now on, and what it went by when that was worked out.
    pub terms: Option<(Terms, Option<Terms>)>,
    /// What belongs to the message of `Go::Say`: whose it is, and what was piped in beside it.
    pub by: Option<Speaker>,
    pub piped: Option<String>,
    /// How many records the thread had when this was asked for. The same is not done twice.
    pub after: Option<u64>,
    /// Let others follow this run and stop it, and do not wait for a reply once it is stopped.
    pub attended: bool,
}

/// Run a thread until it needs the operator. How it ended is on record, if anything was begun.
pub fn execute(
    cfg: &SkeinConfig,
    op_id: &str,
    go: Go,
    thread_dir: Option<&Path>,
    crash_step: CrashStep,
    cancel_at: CancelBoundary,
    extras: Extras,
) -> Result<RunOutcome, String> {
    let start = Instant::now();
    // Until the thread is opened, a refusal leaves nothing behind.
    if !cfg.authority.allow_dispatch {
        return Err(
            "authority_revoked: cfg.authority.allow_dispatch=false blocks dispatch".to_string(),
        );
    }
    cfg.validate()?;
    let place = match (thread_dir, extras.anchors) {
        (Some(dir), Some(anchors)) => Some((dir, anchors)),
        (Some(_), None) => return Err("a stored thread needs a folder for its anchor".to_string()),
        (None, _) => None,
    };
    let view = cfg
        .view
        .as_ref()
        .map(|v| View::open(v, cfg.route.credential_file.as_deref()))
        .transpose()?;
    let mut tools = Vec::new();
    if cfg.read_tool_enabled() {
        tools.push(read_tool_wire_schema());
    }
    tools.extend(view.as_ref().map(View::tool_schema));
    let with_tools = !tools.is_empty();
    let limits = cfg.limits.clone().unwrap_or_else(RunLimitsConfig::default);
    let (max_requests, max_wall) = if with_tools {
        (limits.max_requests, Duration::from_secs(limits.max_wall_seconds))
    } else {
        let wall = cfg.limits.as_ref().map_or(u64::MAX, |l| l.max_wall_seconds);
        (1, Duration::from_secs(cfg.route.timeout_seconds.min(wall)))
    };
    let model_id = |n: u32| if with_tools { format!("{op_id}-r{n}") } else { op_id.to_string() };
    check_cancel(CancelBoundary::BeforeFirstRequest, cancel_at, "before_first_request")?;
    let mut api_key = match (cfg.route.credential_file.as_deref(), cfg.route.billing) {
        (None, _) => None,
        (Some(file), Billing::Subscription) => plan::read_token(file, max_wall)?,
        (Some(file), _) => Some(read_key(file)?),
    };

    let Extras { watch, terms, by, piped, after, attended, accept_unknown_cost, .. } = extras;
    let mut j = match place {
        None => Journal::in_memory()?,
        Some((dir, anchors)) => {
            let mut j = match go {
                Go::Say(_) => Journal::open_for(dir, extras.role)?,
                Go::Continue | Go::Resend => Journal::open_existing(dir, extras.role)?,
            };
            j.anchor(anchors)?;
            j
        }
    };
    // Now that nobody else can write: what was worked out before must still be true.
    if let Some(after) = after {
        let words = if let Go::Say(text) = go { Some(text) } else { None };
        if j.thread().has_taken(after, words)? {
            return Err(TAKEN_ALREADY.to_string());
        }
    }
    if let Some((_, seen)) = &terms {
        if j.thread().terms() != seen.as_ref() {
            return Err("the thread was changed by somebody else just now; try again".to_string());
        }
    }
    // From here on others can follow this run and stop it.
    let live = place.filter(|_| attended).map(|(dir, _)| attend(dir)).transpose()?;
    if let Some(watch) = watch {
        j.watch(watch);
    }
    // A run that got as far as a renewal has already recorded its message.
    if j.thread().has_effect(&model_id(1)) || j.thread().has_effect(&renewal_id(op_id)) {
        return Err(format!("duplicate op_id rejected: {op_id}"));
    }
    let new_terms = terms.map(|t| t.0).filter(|t| j.thread().terms() != Some(t));
    match go {
        Go::Say(text) => {
            if let Some(t) = new_terms {
                j.append(Record::Terms(t))?;
            }
            let by = by.or(Some(Speaker::Owner));
            j.append(Record::Say { text: text.to_string(), by, piped })?
        }
        Go::Continue if j.thread().last_call_unanswered() => {
            return Err("the last model call gave no usable reply and may have been paid for: \
                        use --resend to send it again, or --prompt to say something else"
                .to_string())
        }
        Go::Continue | Go::Resend if j.thread().next() == Next::Wait => {
            return Err("nothing to continue: this thread is waiting for a message".to_string())
        }
        Go::Continue | Go::Resend => {
            if let Some(t) = new_terms {
                j.append(Record::Terms(t))?;
            }
        }
    }
    let mut run = || -> Result<RunOutcome, Ended> {
        if let Some(file) = cfg.route.credential_file.as_deref() {
            // Only an expired ChatGPT sign-in gets here without a key.
            if api_key.is_none() {
                api_key = Some(renew_sign_in(cfg, file, op_id, &mut j, max_wall)?);
            }
        }

        let mut requests: u32 = 0;
        let mut tool_calls: u32 = 0;
        let mut summaries: Vec<ToolExecutionSummary> = Vec::new();
        let mut settled = Some(PicoUsd::ZERO);
        let mut last: Option<Step> = None;
        loop {
            match j.thread().next() {
                Next::Wait => {
                    let step = last.ok_or("nothing to continue: this thread is waiting for a message")?;
                    let r = step.reply;
                    return Ok(RunOutcome {
                        op_id: op_id.to_string(),
                        assistant_text: r.text,
                        http_status: r.http_status.unwrap_or(0),
                        response_provider: r.response_provider,
                        response_model: r.response_model,
                        prompt_tokens: r.prompt_tokens,
                        cached_tokens: r.cached_tokens,
                        completion_tokens: r.completion_tokens,
                        reasoning_tokens: r.reasoning_tokens,
                        candidate_max_picos: step.reserved,
                        billing: r.billing,
                        wire_request_bytes: step.request_bytes,
                        wire_request_sha256: step.request_sha256,
                        requests_executed: with_tools.then_some(requests),
                        tool_executions: with_tools.then_some(summaries),
                        total_billing_settled_picos: settled.filter(|_| with_tools),
                    });
                }
                Next::CallModel => {
                    // Whoever attends may have stopped it before anything was sent.
                    if tool_calls > 0 || attended {
                        check_cancel(
                            CancelBoundary::AfterToolBeforeFinalRequest,
                            cancel_at,
                            "after_tool_before_final_request",
                        )
                        .map_err(stopped)?;
                    }
                    if cfg.spends_money() {
                        Spend::of(j.thread())?.may_go_on(&cfg.stop.clone().unwrap_or_default(), accept_unknown_cost).map_err(limit)?;
                    }
                    if requests >= max_requests {
                        return Err(limit(format!(
                            "request_limit_exceeded: reached limits.max_requests={max_requests}"
                        )));
                    }
                    let timeout = Duration::from_secs(cfg.route.timeout_seconds)
                        .min(check_wall_remaining(start, max_wall).map_err(limit)?);
                    requests += 1;
                    let id = model_id(requests);
                    let call = Call { cfg, api_key: api_key.as_deref(), tools: &tools, crash_step, live: live.as_ref(), prompt_stop: attended };
                    let step = call_model(&call, &id, &mut j, timeout)
                        .map_err(|error| Ended { why: if attended && is_cancelled() { Why::Stopped } else { Why::Failed }, error })?;
                    settled = match (settled, &step.reply.billing) {
                        (Some(sum), BillingOutcome::Settled { cost_picos }) => {
                            Some(sum.checked_add(*cost_picos)?)
                        }
                        (sum, BillingOutcome::VerifiedZero { .. }) => sum,
                        _ => None,
                    };
                    last = Some(step);
                }
                Next::RunTools(calls) => {
                    for call in calls {
                        check_cancel(CancelBoundary::BeforeToolExec, cancel_at, "before_tool_exec").map_err(stopped)?;
                        let wall = check_wall_remaining(start, max_wall).map_err(limit)?;
                        tool_calls += 1;
                        let id = format!("{op_id}-t{tool_calls}");
                        j.append(Record::Intent {
                            id: id.clone(),
                            effect: Effect::Tool(call.clone()),
                        })?;
                        if crash_step == CrashStep::AfterToolIntentBeforeExec {
                            trigger_sigkill();
                        }
                        let began = Instant::now();
                        let (result, summary) = if tool_calls > limits.max_tool_calls {
                            let error = format!(
                                "tool_call_limit_exceeded: this run allows {} tool call(s)",
                                limits.max_tool_calls
                            );
                            let content = json!({"error": error}).to_string();
                            (ToolResult { ran: false, error: Some(error), content }, None)
                        } else if let (Some(view), "exec") = (&view, call.function.name.as_str()) {
                            (run_exec(view, &call, wall), None)
                        } else {
                            run_read(cfg, &id, &call, wall)
                        };
                        if crash_step == CrashStep::AfterToolExecBeforeReceipt {
                            trigger_sigkill();
                        }
                        j.append(Record::Receipt {
                            id,
                            duration_ms: began.elapsed().as_millis() as u64,
                            outcome: Outcome::Tool(result),
                        })?;
                        summaries.extend(summary);
                    }
                }
            }
        }
    };
    let done = run();
    done.map_err(|Ended { why, error }| {
        // A reply that says itself why it is no answer needs no second record.
        let said = why == Why::Failed
            && matches!(j.thread().records.last(), Some(Record::Receipt { outcome: Outcome::Model(_) | Outcome::Renewal { .. }, .. }));
        if attended && !said {
            let detail = if why == Why::Stopped { "you stopped it".to_string() } else { error.clone() };
            // If even this cannot be written, the thread says that it broke off, which is true.
            let _ = j.append(Record::End { why, detail });
        }
        error
    })
}

/// A front end sent the same request twice.
pub const TAKEN_ALREADY: &str = "this request was taken already; nothing was done a second time";

/// Settle ledger reservations from journal receipts, after a run died between the two.
/// Sends nothing, and changes nothing when repeated.
pub fn reconcile_thread_to_ledger(
    cfg: &SkeinConfig,
    thread_dir: &Path,
) -> Result<ReconcileReport, String> {
    if !cfg.authority.allow_reconcile {
        return Err(
            "authority_revoked: cfg.authority.allow_reconcile=false blocks reconciliation"
                .to_string(),
        );
    }
    let dir = cfg
        .budget
        .as_ref()
        .map(|b| Path::new(b.ledger_dir.as_str()))
        .ok_or("no budget.ledger_dir configured")?;
    let role = journal::read(thread_dir)?.0.role().map(str::to_string);
    let j = Journal::open_existing(thread_dir, role.as_deref())?;
    let t = j.thread();
    let ledger_ops = ledger::inspect_readonly(dir)?.ops;
    let mut report = ReconcileReport {
        settled_from_receipts: Vec::new(),
        unsettled_from_receipts: Vec::new(),
        accounting_breaches: Vec::new(),
        already_settled_idempotent: Vec::new(),
        uncertain_intents_without_receipt: t.open_effects().iter().map(|s| s.to_string()).collect(),
    };
    let mut binding = String::new();
    for (record, sha) in t.records.iter().zip(&t.shas) {
        let (id, reply) = match record {
            Record::Intent { effect: Effect::Model(_), .. } => {
                binding = format!("thread:{}|intent:{sha}", t.id());
                continue;
            }
            Record::Receipt { id, outcome: Outcome::Model(m), .. } => (id, m),
            _ => continue,
        };
        // A call that was never sent cannot change a reservation.
        let Some(op) = ledger_ops.get(id).filter(|_| reply.status != ReplyStatus::NotSent) else {
            continue;
        };
        // A valid hash chain is not authority: the reservation must name this exact intent.
        if op.thread_ref != binding {
            return Err(format!("receipt does not match reservation for {id}"));
        }
        let breach = reply.error.as_deref().filter(|e| e.contains("accounting_breach"));
        let escaped = reply.error.as_deref().is_some_and(|e| e.starts_with("provider_escape"));
        let list = match op.state {
            OpLedgerState::WrittenOffLiability => continue,
            OpLedgerState::AccountingBreach => &mut report.accounting_breaches,
            _ if reply.is_2xx() && (!escaped || breach.is_some()) => {
                match ledger::settle_idempotent_with_breach(dir, id, &reply.billing, breach)? {
                    SettleResult::MarkedUnsettledUnknown => &mut report.unsettled_from_receipts,
                    SettleResult::SettledNow => &mut report.settled_from_receipts,
                    SettleResult::AlreadySettledIdempotent => {
                        &mut report.already_settled_idempotent
                    }
                    SettleResult::AccountingBreach => &mut report.accounting_breaches,
                }
            }
            _ => {
                let why = reply.error.as_deref().unwrap_or("non_2xx_receipt");
                ledger::mark_unsettled(dir, id, why)?;
                &mut report.unsettled_from_receipts
            }
        };
        list.push(id.clone());
    }
    Ok(report)
}
