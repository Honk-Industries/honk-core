//! The run loop. It asks the journal what happens next, does it, and records it.
//!
//! Every model call follows the same steps: journal the intent, send once, journal the receipt.
//! Nothing is run twice by Skein itself, or sent twice unless a provider said that it was only busy.
//! A failure ends the run or becomes a result for the model; it never strands the thread.

use crate::changes;
use crate::claude_code;
use crate::config::{validate_no_duplicate_json_keys, Billing, SkeinConfig, ViewConfig};
use crate::context::{Context, WARN};
use crate::credential::read_key;
use crate::durability::{sha256_hex, trigger_sigkill};
use crate::exec::{plain_path, End, PrivateFolder, View};
use crate::follow::{attend, Live};
use crate::helpers;
use crate::http_client::{dispatch, Api, ModelReply, ReplyStatus, ToolCall, ToolCallFunction, NO_ANSWER};
use crate::interrupt::{self, is_cancelled, send_and_heed};
use crate::journal::{self, Effect, Journal, ModelRequest, Next, Outcome, Record, Speaker, ToolResult, Watch, Why};
use crate::money::{BillingOutcome, PicoUsd};
use crate::notes;
use crate::picture::Picture;
use crate::plan;
use crate::search;
use crate::spend::Spend;
use crate::terms::Terms;
use crate::web::{self, Shelf};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::OnceCell;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Narrow test-only crash-injection points, one between every two steps of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashStep {
    None,
    AfterIntentBeforeDispatch,
    AfterDispatchBeforeReceipt,
    AfterReceipt,
    AfterToolIntentBeforeExec,
    AfterToolExecBeforeReceipt,
}

impl CrashStep {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "after_intent_before_dispatch" => Ok(Self::AfterIntentBeforeDispatch),
            "after_dispatch_before_receipt" => Ok(Self::AfterDispatchBeforeReceipt),
            "after_receipt" => Ok(Self::AfterReceipt),
            "after_tool_intent_before_exec" => Ok(Self::AfterToolIntentBeforeExec),
            "after_tool_exec_before_receipt" => Ok(Self::AfterToolExecBeforeReceipt),
            other => Err(format!("unknown crash step: {other}")),
        }
    }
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
    pub billing: BillingOutcome,
    pub wire_request_bytes: usize,
    pub wire_request_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests_executed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_billing_settled_picos: Option<PicoUsd>,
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

pub fn counted(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn check_wall_remaining(start: Instant, max_wall: Duration) -> Result<Duration, String> {
    let elapsed = start.elapsed();
    if elapsed >= max_wall {
        return Err(format!(
            "wall_time_exceeded: the role allows {} for one turn (max_wall_seconds in its file)",
            counted(max_wall.as_secs(), "second")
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
    request_bytes: usize,
    request_sha256: String,
}

/// Put the next thing he said meanwhile on record. `done`: also what was to wait for the end. The
/// same can have been left twice, as nobody who leaves it sees all others: only here is that certain.
fn heed(j: &mut Journal, beside: Option<&Path>, done: bool) -> Result<bool, String> {
    let Some(dir) = beside else { return Ok(false) };
    let n = loop {
        let Some(n) = notes::take(dir, done, j.thread())? else { return Ok(false) };
        let words = (n.text.as_str(), n.piped.as_deref(), n.pictures.as_slice());
        if !n.after.is_some_and(|a| j.thread().has_said(a, words)) {
            break n;
        }
        notes::forget(dir, &n.id);
    };
    let offers = web::offers(j.thread(), n.by, &n.text, &[]);
    j.append(Record::Say {
        text: n.text,
        by: n.by,
        piped: n.piped,
        pictures: n.pictures,
        note: Some(n.id.clone()),
        offers,
        with: Vec::new(),
        after: n.after,
    })?;
    notes::forget(dir, &n.id);
    Ok(true)
}

/// So much time is kept for the answer at most.
const RESERVE: Duration = Duration::from_secs(180);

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
    /// How often it was busy just now, or `None` if it may not be asked again, and when this turn
    /// has to be over.
    busy: Option<usize>,
    over: Option<Instant>,
    /// The last one of this turn: it is for the answer.
    /// It is asked for its answer.
    last: bool,
    /// It was, and asked for a command.
    in_vain: bool,
}

/// Seconds before a busy provider is asked again, where it names none itself.
const PAUSES: [u64; 3] = [2, 5, 15];
/// Whoever wants to be left alone for longer than this ends the turn.
const PATIENCE: u64 = 60;
/// So much time has to be left for the answer after that, or a route's own limit if that is less.
const ROOM: u64 = 30;

/// Leave a busy provider alone for a while.
fn pause(seconds: u64) -> Result<(), Ended> {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        if is_cancelled() {
            return Err(stopped("you stopped it before it asked again".to_string()));
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        interrupt::sleep(left)?;
    }
}

/// One model call, from intent to receipt. The only way Skein sends inference.
fn call_model(
    call: &Call,
    id: &str,
    j: &mut Journal,
    timeout: Duration,
    claude: &mut Option<claude_code::Session>,
) -> Result<Step, String> {
    let Call { cfg, api_key, tools, crash_step, live, prompt_stop, busy, over, last, in_vain } = *call;
    let api = Api::of(&cfg.route);
    let mut params = api.params(&cfg.route, tools);
    if cfg.helper && api == Api::ClaudeCode {
        // It is done soon, and to keep a conversation for an hour costs more of the plan.
        params["cache"] = json!("5m");
    }
    if last {
        params[journal::LAST] = json!(journal::ANSWER_NOW);
    }
    // Not at once, because it is dear: some then leave out the tools, and with them goes all that was
    // cached. DeepSeek's template also leaves out what the model has thought so far.
    if in_vain && api == Api::Chat {
        params["tool_choice"] = json!("none");
    }
    let records = &j.thread().records;
    let body = journal::request(api, &cfg.route.base_url, cfg.system_prompt.as_deref(), &params, records)?;
    let request_sha256 = sha256_hex(&body);
    let mut results = if api == Api::ClaudeCode { journal::last_results(records) } else { Vec::new() };
    if let Some((_, result)) = results.first_mut().filter(|_| last) {
        // Claude Code is at work and takes nothing but results.
        *result = with_note(result);
    }
    let request = ModelRequest {
        api,
        base_url: cfg.route.base_url.clone(),
        billing: Some(cfg.route.billing),
        system: cfg.system_prompt.clone(),
        params,
        request_sha256: request_sha256.clone(),
        price: cfg.route.price.clone(),
        reserved: PicoUsd::ZERO,
    };
    j.append(Record::Intent { id: id.to_string(), effect: Effect::Model(request) })?;
    if crash_step == CrashStep::AfterIntentBeforeDispatch {
        trigger_sigkill();
    }

    let started = Instant::now();
    let receipt = |reply: &ModelReply| Record::Receipt {
        id: id.to_string(),
        duration_ms: started.elapsed().as_millis() as u64,
        outcome: Outcome::Model(Box::new(reply.clone())),
    };

    // A higher price for one request is a mistake in the reply, so its cost is unknown.
    let sane = PicoUsd::parse_decimal_str("1000.00", false).ok();
    let request_bytes = body.len();
    let mut text = Live::begin(live, id, api_key, api);
    let session = j.thread().id();
    let mut reply = if let Some(program) = &cfg.route.claude_code {
        claude_code::step(claude, program, &body, &results, timeout, &mut text)
    } else if prompt_stop {
        send_and_heed(cfg, api_key, session, body, sane, timeout, text)
    } else {
        dispatch(&cfg.route, api_key, session, &body, sane, timeout, &mut |l| text.hear(l))
    };
    if crash_step == CrashStep::AfterDispatchBeforeReceipt {
        trigger_sigkill();
    }

    // No whole reply from a model that has only ever answered for nothing: no cost either.
    let bare = reply.status == ReplyStatus::Refused || reply.raw.is_empty();
    if let BillingOutcome::Unknown { reason, reported_cost_picos: None } = &reply.billing {
        if (bare || reason == NO_ANSWER) && cfg.route.billing == Billing::Local && Spend::local_is_free(j.thread()) {
            reply.billing = BillingOutcome::VerifiedZero { reason: format!("local_route: {reason}") };
        }
    }

    if reply.is_2xx() || reply.status == ReplyStatus::Completed {
        if let Some(want) = &cfg.route.expected_response_provider {
            let got = reply.response_provider.as_deref();
            if !got.is_some_and(|g| g.eq_ignore_ascii_case(want)) {
                reply.status = ReplyStatus::Failed;
                reply.error = Some(format!(
                    "provider_escape: the answer came from {}, and the route accepts only {want}",
                    got.unwrap_or("a provider without a name")
                ));
            }
        }
        let want = cfg.route.expected_response_model.as_ref().unwrap_or(&cfg.route.model);
        if reply.status == ReplyStatus::Completed
            && !reply.response_model.as_deref().is_some_and(|m| cfg.route.is_model(m))
        {
            reply.status = ReplyStatus::Failed;
            reply.error = Some(format!(
                "model_mismatch: the answer came from {}, and the route asks for {want}",
                reply.response_model.as_deref().unwrap_or("a model without a name")
            ));
        }
        if tools.is_empty() && !reply.tool_calls.is_empty() && reply.error.is_none() {
            reply.status = ReplyStatus::Failed;
            reply.error = Some("reply asks for tools that were not offered".to_string());
        }
    }

    if reply.status == ReplyStatus::Completed && reply.tool_calls.is_empty() && is_call_in_words(&reply.text) {
        reply.status = ReplyStatus::Failed;
        reply.error = Some("the model wrote a command into its answer instead of asking for it, so nothing ran".into());
    }

    if let Some(asked) = reply.again_in.take() {
        // What asking somebody else again may cost is for him to decide.
        let free = cfg.route.billing == Billing::Local || matches!(reply.billing, BillingOutcome::VerifiedZero { .. });
        let pause = busy.and_then(|n| PAUSES.get(n)).map(|p| if asked > 0 { asked } else { *p });
        let left = over.map_or(Duration::MAX, |o| o.saturating_duration_since(Instant::now()));
        let fits = |p: u64| Duration::from_secs(p + ROOM.min(cfg.route.timeout_seconds)) <= left;
        reply.again_in = pause.filter(|p| free && *p <= PATIENCE && fits(*p));
        if asked > PATIENCE {
            let said = reply.error.take().filter(|e| !e.is_empty()).map_or(String::new(), |e| format!("{e}; "));
            reply.error = Some(format!("{said}it wants to be asked again in {}", counted(asked, "second")));
        }
    }

    let mut errors: Vec<String> = reply.error.iter().cloned().collect();
    if let Some(http) = reply.http_status.filter(|_| reply.status == ReplyStatus::Refused) {
        errors = vec![format!("upstream HTTP {http}: {}", errors.join("; "))];
    }
    let kept = j.append(receipt(&reply));
    Live::end(live);
    if let Err(e) = kept {
        // Without a durable receipt the outcome is unknown.
        errors.push(format!("failed to persist receipt: {e}"));
        return Err(errors.join("; "));
    }
    if crash_step == CrashStep::AfterReceipt {
        trigger_sigkill();
    }
    if errors.is_empty() || reply.again_in.is_some() {
        Ok(Step { reply, request_bytes, request_sha256 })
    } else {
        Err(errors.join("; "))
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecArgs {
    command: String,
}

/// Run one shell command in the view. A failing command is an ordinary result, not an error. Also
/// what must be known of its changes.
fn run_exec(view: &View, call: &ToolCall, wall: Duration) -> (ToolResult, Option<String>) {
    let refuse = |ran: bool, error: String| {
        (ToolResult { ran, content: json!({"error": error}).to_string(), error: Some(error), used: None }, None)
    };
    let args = match validate_no_duplicate_json_keys(&call.function.arguments)
        .and_then(|()| serde_json::from_str(&call.function.arguments).map_err(|e| e.to_string()))
    {
        Ok(ExecArgs { command }) => command,
        Err(e) => return refuse(false, format!("invalid_tool_arguments: expected {{\"command\":\"...\"}}: {e}")),
    };
    if is_cancelled() {
        return refuse(false, "you stopped it before this ran".to_string());
    }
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
        End::Signalled(signal) => Some(format!("killed_by_signal: ended by signal {signal}")),
        End::TimedOut => Some("timed_out: stopped at its time limit".to_string()),
        End::Cancelled => Some("stopped_by_owner: you stopped it".to_string()),
    };
    let error = match (error, done.left) {
        (e, None) => e,
        (e, Some(left)) => Some(format!("{}still_running: {left}", e.map_or(String::new(), |e| format!("{e}; ")))),
    };
    if let Some(e) = &error {
        content["error"] = json!(e);
    }
    let moved = done.kept.map(|at| format!("a command moved a repository or a secret away. It is in {at}"));
    (ToolResult { ran: true, error, content: content.to_string(), used: done.used }, moved)
}

fn renewal_id(op_id: &str, n: u32) -> String {
    if n > 1 {
        format!("{op_id}-renewal{n}")
    } else {
        format!("{op_id}-renewal")
    }
}

/// Renew an expired sign-in, recorded like every other effect.
fn renew_sign_in(
    cfg: &SkeinConfig,
    file: &str,
    id: String,
    j: &mut Journal,
    needed_for: Duration,
) -> Result<String, String> {
    let url = plan::token_url(&cfg.route.base_url);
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
    /// Go on from the last record, and send a request again that has no answer. Only he decides that.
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
    pub pictures: Vec<Picture>,
    /// How many records the thread had when this was asked for. The same is not done twice.
    pub after: Option<u64>,
    /// Helpers he sends himself with `Go::Say`, as he named them. They go before the model is asked, so
    /// that it is not up to the model.
    pub with: Vec<String>,
    /// For a helper that reads the web: the addresses the owner wrote where it was sent from.
    pub offers: Vec<String>,
    /// Let others follow this run and stop it, and do not wait for a reply once it is stopped. The
    /// lock that says so is kept here, so that it lasts from one question to the next.
    pub live: Option<&'a OnceCell<Arc<File>>>,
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
        return Err("authority_revoked: cfg.authority.allow_dispatch=false blocks dispatch".to_string());
    }
    cfg.validate()?;
    let place = match (thread_dir, extras.anchors) {
        (Some(dir), Some(anchors)) => Some((dir, anchors)),
        (Some(_), None) => return Err("a stored thread needs a folder for its anchor".to_string()),
        (None, _) => None,
    };
    // One that reads the web has a folder with its pages in the place of the owner's. The first to go is
    // the one declared last.
    let mut shelf = None;
    let mut folder = None;
    if cfg.pages.is_some() {
        let dir = thread_dir.ok_or("reading the web needs a stored thread")?;
        let (all, own) = (Arc::new(Shelf::open(helpers::lead(dir).unwrap_or(dir))?), PrivateFolder::new()?);
        all.minds(&own)?;
        (shelf, folder) = (Some(all), Some(own));
    }
    let pages = cfg.pages.as_ref().zip(folder.as_ref()).map(|(v, f)| {
        Ok::<_, String>(ViewConfig {
            read: vec![plain_path(&f.0)?],
            write: Vec::new(),
            resolved: true,
            pages: true,
            ..v.clone()
        })
    });
    let pages = pages.transpose()?;
    let own_view = pages.as_ref().or(cfg.view.as_ref());
    let view = own_view.map(|v| View::open(v, cfg.route.credential_file.as_deref())).transpose()?;
    let limits = cfg.limits.clone().unwrap_or_default();
    let mut tools: Vec<Value> = match (&view, &folder) {
        (None, _) => Vec::new(),
        (Some(v), None) => vec![v.tool_schema(limits.max_requests)],
        (Some(v), Some(_)) => {
            let what = match (cfg.web, &cfg.search) {
                (_, None) => "the pages you opened, each a file N.txt",
                (true, _) => "what you found, each page you opened a file N.txt and each search a file sN.txt",
                (false, _) => "what you found, each search a file sN.txt",
            };
            vec![v.pages_schema(limits.max_requests, what)]
        }
    };
    if folder.is_some() {
        tools.extend(cfg.search.as_ref().map(|s| search::tool_schema(s, cfg.web)));
        tools.extend(cfg.web.then(web::tool_schema));
    }
    tools.extend(helpers::tool_schema(cfg).filter(|_| place.is_some()));
    let with_tools = !tools.is_empty();
    let (max_requests, max_wall) = if with_tools {
        (limits.max_requests, Duration::from_secs(limits.max_wall_seconds))
    } else {
        let wall = cfg.limits.as_ref().map_or(u64::MAX, |l| l.max_wall_seconds);
        (1, Duration::from_secs(cfg.route.timeout_seconds.min(wall)))
    };
    let model_id = |n: u32| if with_tools || n > 1 { format!("{op_id}-r{n}") } else { op_id.to_string() };
    check_cancel(CancelBoundary::BeforeFirstRequest, cancel_at, "before_first_request")?;
    // A sign-in has to last for one request, not for the turn, which can be longer than any does.
    let one_request = Duration::from_secs(cfg.route.timeout_seconds).min(max_wall);
    let sign_in = cfg.route.credential_file.as_deref().filter(|_| cfg.route.billing == Billing::Subscription);
    let mut api_key = match (cfg.route.credential_file.as_deref(), sign_in) {
        (None, _) => None,
        (_, Some(file)) => plan::read_token(file, one_request)?,
        (Some(file), None) => Some(read_key(file)?),
    };

    let Extras { watch, terms, by, piped, pictures, after, live, accept_unknown_cost, with, offers, .. } = extras;
    // Whoever follows this run finds it by this, and so does a stop. Declared before the journal,
    // it is also given back after it.
    let attended = live.is_some();
    let live = match (live, place) {
        (Some(kept), Some((dir, _))) => {
            if kept.get().is_none() {
                let _ = kept.set(attend(dir)?);
            }
            kept.get()
        }
        _ => None,
    };
    let mut j = match place {
        None => Journal::in_memory()?,
        Some((dir, anchors)) => {
            let mut j = match go {
                Go::Say(_) => Journal::open_for(dir, extras.role)?,
                Go::Resend => Journal::open_existing(dir, extras.role)?,
            };
            j.anchor(anchors)?;
            j
        }
    };
    // Now that nobody else can write: what was worked out before must still be true.
    if let Some(after) = after {
        let words = if let Go::Say(text) = go { Some((text, piped.as_deref(), pictures.as_slice())) } else { None };
        if j.thread().has_taken(after, words)? {
            return Err(TAKEN_ALREADY.to_string());
        }
    }
    if let Some((_, seen)) = &terms {
        if j.thread().terms() != seen.as_ref() {
            return Err("the thread was changed by somebody else just now; try again".to_string());
        }
    }
    if let Some(watch) = watch {
        j.watch(watch);
    }
    // A run that got as far as a renewal has already recorded its message.
    if j.thread().has_effect(&model_id(1)) || j.thread().has_effect(&renewal_id(op_id, 1)) {
        return Err(format!("duplicate op_id rejected: {op_id}"));
    }
    let beside = thread_dir.filter(|_| attended);
    changes::recover(&mut j)?;
    if let Some(folder) = &folder {
        j.thread().records.iter().try_for_each(|r| web::lay(&folder.0, r))?;
    }
    let new_terms = terms.map(|t| t.0).filter(|t| j.thread().terms() != Some(t));
    match go {
        Go::Say(text) => {
            if let Some(t) = new_terms {
                j.append(Record::Terms(t))?;
            }
            // What he said before that and nobody has read comes first, as he said it.
            while heed(&mut j, beside, false)? {}
            // Among that can be these very words, if whoever worked here was killed before reading them.
            let words = (text, piped.as_deref(), pictures.as_slice());
            if !with.is_empty() || !after.is_some_and(|a| j.thread().has_said(a, words)) {
                let by = by.or(Some(Speaker::Owner));
                let offers = web::offers(j.thread(), by, text, &offers);
                j.append(Record::Say { text: text.to_string(), by, piped, pictures, note: None, with, offers, after })?
            }
        }
        Go::Resend => {
            let done = j.thread().next() == Next::Wait;
            let next = beside.filter(|_| done).map(|dir| notes::waiting(dir, Some(j.thread())));
            if done && next.is_none_or(|n| n.is_empty()) {
                return Err(NOTHING.to_string());
            }
            if let Some(t) = new_terms {
                j.append(Record::Terms(t))?;
            }
            // It is done, and what he said meanwhile is the next question.
            if done && !heed(&mut j, beside, true)? {
                return Err(NOTHING.to_string());
            }
        }
    }
    // At work only while this turn is.
    let mut claude = None;
    let mut run = || -> Result<RunOutcome, Ended> {
        let mut requests: u32 = 0;
        let mut renewals: u32 = 0;
        // How many of the last ones a busy provider refused.
        let mut busy = 0;
        let mut tool_calls: u32 = 0;
        let mut of_helpers: u32 = 0;
        // Those it sent itself, or its helpers did.
        let mut searches: u32 = 0;
        let mut before = None;
        let mut settled = Some(PicoUsd::ZERO);
        let mut last: Option<Step> = None;
        // Kept back for the answer: commands and helpers end before that.
        let reserve = (max_wall / 5).min(RESERVE);
        let mut answer_now = false;
        // Whether it was asked for its answer and asked for a command. One request is kept for that.
        let mut in_vain = false;
        let spare = u32::from(max_requests > 2);
        let send = thread_dir.filter(|_| with_tools).map_or_else(Vec::new, |d| helpers::wanted(&j.thread().records, d));
        let mut by_user = (!send.is_empty()).then(|| ToolCall {
            id: "by-user".to_string(),
            kind: "function".to_string(),
            function: ToolCallFunction { name: helpers::NAME.into(), arguments: json!({"helpers": send}).to_string() },
        });
        loop {
            let his = by_user.is_some();
            match by_user.take().map_or_else(|| j.thread().next(), |call| Next::RunTools(vec![call])) {
                Next::Wait => {
                    let step = last.ok_or(NOTHING)?;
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
                        billing: r.billing,
                        wire_request_bytes: step.request_bytes,
                        wire_request_sha256: step.request_sha256,
                        requests_executed: with_tools.then_some(requests),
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
                        thread_dir
                            .map_or_else(|| Spend::of(j.thread()), |dir| Spend::of_all(j.thread(), dir))?
                            .may_go_on(&cfg.stop.clone().unwrap_or_default(), accept_unknown_cost)
                            .map_err(limit)?;
                    }
                    // Without a view one answer is all there can be, however often it is asked for.
                    if requests >= max_requests && (with_tools || busy == 0) {
                        return Err(limit(format!(
                            "request_limit_exceeded: the role allows {} for one turn (max_requests in its file)",
                            counted(max_requests.into(), "request")
                        )));
                    }
                    check_wall_remaining(start, max_wall).map_err(limit)?;
                    while heed(&mut j, beside, false)? {
                        // The results it waits for are not all that is new, so it is handed everything.
                        claude = None;
                    }
                    if let Some(kept) = to_leave_out(cfg, &j) {
                        j.append(Record::Shortened { kept: Some(kept) })?;
                        claude = None;
                    }
                    if let Some(file) = sign_in {
                        let needed = one_request.min(check_wall_remaining(start, max_wall).map_err(limit)?);
                        api_key = plan::read_token(file, needed)?;
                        if api_key.is_none() {
                            renewals += 1;
                            api_key = Some(renew_sign_in(cfg, file, renewal_id(op_id, renewals), &mut j, needed)?);
                        }
                    }
                    let left = check_wall_remaining(start, max_wall).map_err(limit)?;
                    let timeout = Duration::from_secs(cfg.route.timeout_seconds).min(left);
                    requests += 1;
                    answer_now = with_tools && (requests + spare >= max_requests || left <= reserve);
                    let id = model_id(requests);
                    let call = Call {
                        cfg,
                        api_key: api_key.as_deref(),
                        tools: &tools,
                        crash_step,
                        live,
                        prompt_stop: attended,
                        busy: (!with_tools || requests < max_requests).then_some(busy),
                        over: start.checked_add(max_wall),
                        last: answer_now,
                        in_vain,
                    };
                    let step = call_model(&call, &id, &mut j, timeout, &mut claude).map_err(|error| Ended {
                        why: if attended && is_cancelled() { Why::Stopped } else { Why::Failed },
                        error,
                    })?;
                    settled = match (settled, &step.reply.billing) {
                        (Some(sum), BillingOutcome::Settled { cost_picos }) => Some(sum.checked_add(*cost_picos)?),
                        (sum, BillingOutcome::VerifiedZero { .. }) => sum,
                        _ => None,
                    };
                    if let Some(seconds) = step.reply.again_in {
                        busy += 1;
                        pause(seconds)?;
                        continue;
                    }
                    busy = 0;
                    last = Some(step);
                }
                Next::RunTools(calls) => {
                    for call in calls {
                        check_cancel(CancelBoundary::BeforeToolExec, cancel_at, "before_tool_exec").map_err(stopped)?;
                        let left = check_wall_remaining(start, max_wall).map_err(limit)?;
                        let wall = left.saturating_sub(reserve);
                        tool_calls += 1;
                        let id = format!("{op_id}-t{tool_calls}");
                        j.append(Record::Intent { id: id.clone(), effect: Effect::Tool(call.clone()) })?;
                        if crash_step == CrashStep::AfterToolIntentBeforeExec {
                            trigger_sigkill();
                        }
                        // Of the command alone: not of waiting for others, or of copies made for an undo.
                        let mut took = Duration::ZERO;
                        let refuse = |error: String| {
                            let content = json!({"error": error}).to_string();
                            ToolResult { ran: false, error: Some(error), content, used: None }
                        };
                        let result = if answer_now {
                            refuse("not_run: this turn had come to its answer".to_string())
                        } else if wall.is_zero() {
                            refuse("not_run: the time that is left is for your answer".to_string())
                        } else if tool_calls > limits.max_tool_calls {
                            refuse(format!(
                                "tool_call_limit_exceeded: not run, the role allows {} for one turn (max_tool_calls in its file)",
                                counted(limits.max_tool_calls.into(), "command")
                            ))
                        } else if let (Some(view), "exec") = (&view, call.function.name.as_str()) {
                            let run = || {
                                let began = Instant::now();
                                let done = run_exec(view, &call, wall);
                                took = began.elapsed();
                                done
                            };
                            match changes::around(&mut before, view, &mut j, &id, wall, run) {
                                Err(e) => refuse(format!("not_run: {e}")),
                                Ok((done, None)) => done,
                                Ok((done, trouble)) => ToolResult { error: done.error.or(trouble), ..done },
                            }
                        } else if let (Some(folder), Some(shelf), Some(service), search::NAME) =
                            (&folder, &shelf, &cfg.search, call.function.name.as_str())
                        {
                            let began = Instant::now();
                            let room = search::Room {
                                service,
                                opens: cfg.web,
                                shelf,
                                left: wall,
                                searches: limits.max_searches.saturating_sub(searches),
                            };
                            // It costs money whatever the model goes by.
                            let may = |j: &Journal| {
                                let all = thread_dir
                                    .map_or_else(|| Spend::of(j.thread()), |d| Spend::of_all(j.thread(), d))?;
                                all.may_go_on(&cfg.stop.clone().unwrap_or_default(), accept_unknown_cost)
                            };
                            let (done, found, sent) = search::run(&room, &call, &id, &mut j, may)?;
                            took = began.elapsed();
                            searches += u32::from(sent);
                            if let Some(found) = found {
                                web::lay(&folder.0, &found)?;
                                j.append(found)?;
                            }
                            done
                        } else if let (Some(folder), Some(shelf), true, web::NAME) =
                            (&folder, &shelf, cfg.web, call.function.name.as_str())
                        {
                            let began = Instant::now();
                            let (done, page) = web::open(j.thread(), shelf, &call, &id, wall);
                            took = began.elapsed();
                            if let Some(page) = page {
                                web::lay(&folder.0, &page)?;
                                j.append(page)?;
                            }
                            done
                        } else if let (Some(view), Some(dir), helpers::NAME, false) =
                            (&view, thread_dir, call.function.name.as_str(), cfg.helpers.is_empty() && !his)
                        {
                            let lead = helpers::Lead {
                                cfg,
                                thread: j.thread(),
                                dir,
                                requests: limits.max_helper_requests.saturating_sub(of_helpers),
                                searches: limits.max_searches.saturating_sub(searches),
                                left: wall,
                                accept_unknown_cost,
                                by_user: his,
                            };
                            match lead.prepare(&call.function.arguments) {
                                Err(e) => refuse(format!("not_sent: {e}")),
                                Ok(errands) => {
                                    if shelf.is_none() && errands.iter().any(|e| e.web || e.search) {
                                        // Until the end of this turn, so that the next ones find what these read.
                                        shelf = Some(Arc::new(Shelf::open(dir)?));
                                    }
                                    let mut run = || {
                                        let began = Instant::now();
                                        let (done, requests, sent) = helpers::send(&errands);
                                        took = began.elapsed();
                                        of_helpers += requests;
                                        searches += sent;
                                        (done, None)
                                    };
                                    // What one changes is on record here too, as what a command does.
                                    let done = if errands.iter().any(|e| e.changes) {
                                        changes::around(&mut before, view, &mut j, &id, wall, run)
                                    } else {
                                        Ok(run())
                                    };
                                    match done {
                                        Err(e) => refuse(format!("not_run: {e}")),
                                        Ok((done, trouble)) => ToolResult { error: done.error.or(trouble), ..done },
                                    }
                                }
                            }
                        } else {
                            refuse(format!("unsupported_tool_requested: there is no tool {:?}", call.function.name))
                        };
                        let unsent = result.error.clone().filter(|_| his && !result.ran);
                        if crash_step == CrashStep::AfterToolExecBeforeReceipt {
                            trigger_sigkill();
                        }
                        j.append(Record::Receipt {
                            id,
                            duration_ms: took.as_millis() as u64,
                            outcome: Outcome::Tool(result),
                        })?;
                        if let Some(error) = unsent {
                            // He asked for their answers, so without them nothing is asked in his name.
                            let why = if attended && is_cancelled() { Why::Stopped } else { Why::Failed };
                            return Err(Ended { why, error });
                        }
                    }
                    // To ask a third time would only cost, and so would an answer that comes too late.
                    let late = answer_now && max_wall.saturating_sub(start.elapsed()) < reserve / 2;
                    if (in_vain || late) && requests < max_requests {
                        return Err(limit(format!(
                            "wall_time_exceeded: little is left of the {} that the role allows for one turn \
                             (max_wall_seconds in its file), and it gave no answer",
                            counted(max_wall.as_secs(), "second")
                        )));
                    }
                    in_vain |= answer_now;
                }
            }
        }
    };
    let done = run();
    done.map_err(|Ended { why, error }| {
        // A reply that says itself why it is no answer needs no second record.
        let said = why == Why::Failed
            && matches!(
                j.thread().records.last(),
                Some(Record::Receipt { outcome: Outcome::Model(_) | Outcome::Renewal { .. }, .. })
            );
        if attended && !said {
            let detail = match why {
                Why::Stopped if crate::follow::left_alone() => "the thread that sent it was gone".to_string(),
                Why::Stopped => "you stopped it".to_string(),
                _ => error.clone(),
            };
            // If even this cannot be written, the thread says that it broke off, which is true.
            let _ = j.append(Record::End { why, detail });
        }
        error
    })
}

/// The same words as elsewhere, in a result.
fn with_note(result: &str) -> String {
    match serde_json::from_str(result) {
        Ok(Value::Object(mut shown)) => {
            shown.insert("skein".into(), json!(journal::ANSWER_NOW));
            Value::Object(shown).to_string()
        }
        _ => result.to_string(),
    }
}

/// DeepSeek asks for a command in words of its own, which whoever serves it has to translate. Where
/// that is left out they stand in the answer, and would pass for one.
fn is_call_in_words(text: &str) -> bool {
    let last = text.trim_end().lines().last().unwrap_or("");
    text.lines().any(|l| l.starts_with("<｜DSML｜")) && last.contains("</｜DSML｜") && last.ends_with("calls>")
}

/// Whether it is time to leave out the older output of commands, and what is kept then. For a thread
/// of his only where its route says so; a helper has nobody who could make room for it. In few large
/// steps, because each costs what the provider's cache held.
fn to_leave_out(cfg: &SkeinConfig, j: &Journal) -> Option<journal::Newest> {
    let own = || cfg.route.context_tokens.filter(|_| cfg.helper).map(|all| all / 100 * WARN);
    let at = cfg.route.shorten_at.or_else(own)?;
    let context = Context::of(j.thread());
    if context.measured.unwrap_or(0) + context.estimated < at {
        return None;
    }
    journal::newest(&j.thread().records, at / 4).filter(|k| context.outputs.saturating_sub(k.tokens) >= at / 10)
}

pub const NOTHING: &str = "nothing to retry: this thread waits for a question";

/// A front end sent the same request twice.
pub const TAKEN_ALREADY: &str = "this request was taken already; nothing was done a second time";
