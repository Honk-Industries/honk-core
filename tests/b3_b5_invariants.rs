//! Offline B3 / B5 / Milestone 1B invariant suite (strictly $0.00, loopback only).
//!
//! Exercises the real `skein` library and the compiled `skein` binary against a local
//! `std::net::TcpListener` mock HTTP server. Zero external network calls, zero live
//! inference, zero external crates beyond the crate's existing dependencies.

use skein::config::SkeinConfig;
use skein::http_client::parse_usage_and_billing;
use skein::money::{BillingOutcome, PicoUsd};
use skein::spend::Spend;
use skein::engine::{execute, CancelBoundary, Extras, Go, RunOutcome};
use skein::frame::Tail;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Effect, Journal, Outcome, Record};
use serde_json::{json, Value};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Shared test infrastructure (loopback mock HTTP server, temp dirs, binary).
// ---------------------------------------------------------------------------

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "skein-inv-{name}-{}-{n}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Debug)]
struct MockRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct MockResponse {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

impl MockResponse {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json".to_string(),
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    fn sse(raw: String) -> Self {
        Self {
            status: 200,
            content_type: "text/event-stream".to_string(),
            body: raw.into_bytes(),
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn read_http_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut rl_parts = request_line.split_whitespace();
    let method = rl_parts.next().unwrap_or("").to_string();
    let path = rl_parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let content_length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body_end = (body_start + content_length).min(buf.len());
    let body = buf[body_start..body_end].to_vec();
    Some(MockRequest {
        method,
        path,
        headers,
        body,
    })
}

fn write_http_response(stream: &mut TcpStream, resp: &MockResponse) {
    let reason = match resp.status {
        200 => "OK",
        500 => "Internal Server Error",
        _ => "STATUS",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        resp.status,
        reason,
        resp.content_type,
        resp.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&resp.body);
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

struct MockServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&MockRequest, usize) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback mock");
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handler_thread = Arc::clone(&handler);
        let join = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // BSD-derived systems hand the listener's non-blocking flag to accepted sockets.
                        stream.set_nonblocking(false).unwrap();
                        if let Some(req) = read_http_request(&mut stream) {
                            let idx = {
                                let mut guard = requests_thread.lock().unwrap();
                                guard.push(req.clone());
                                guard.len() - 1
                            };
                            let resp = handler_thread(&req, idx);
                            write_http_response(&mut stream, &resp);
                        }
                    }
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            addr,
            requests,
            stop,
            join: Some(join),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn requests(&self) -> Vec<MockRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn chat_json(provider: &str, content: &str, cost: &str) -> Value {
    json!({
        "provider": provider,
        "model": "mock-model",
        "choices": [{"message": {"role": "assistant", "content": content}}],
        "usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "prompt_tokens_details": {"cached_tokens": 0},
            "completion_tokens_details": {"reasoning_tokens": 0},
            "cost": cost
        }
    })
}

fn write_config(path: &Path, value: &Value) -> PathBuf {
    fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
    path.to_path_buf()
}

struct CmdResult {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

/// The folder that holds the thread stands in for the operator's home, so that no test touches the
/// real one.
fn home_of(args: &[&str]) -> PathBuf {
    let thread = args.iter().position(|a| *a == "--thread").map(|i| Path::new(args[i + 1]));
    thread.and_then(Path::parent).map_or_else(std::env::temp_dir, Path::to_path_buf)
}

fn skein_cmd(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_skein"));
    cmd.args(args).env("HOME", home_of(args)).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

fn output_to_result(out: Output) -> CmdResult {
    CmdResult {
        status: out.status,
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn run_skein(args: &[&str]) -> CmdResult {
    run_skein_in(args, None)
}

fn run_skein_in(args: &[&str], cwd: Option<&Path>) -> CmdResult {
    let mut cmd = skein_cmd(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd.output().expect("spawn skein binary");
    output_to_result(out)
}

fn kind(r: &Record) -> &'static str {
    match r {
        Record::Open { .. } => "open",
        Record::Say { .. } => "say",
        Record::Terms(_) => "terms",
        Record::End { .. } => "end",
        Record::Intent { effect: Effect::Model(_), .. } => "model_intent",
        Record::Intent { effect: Effect::Tool(_), .. } => "tool_intent",
        Record::Receipt { outcome: Outcome::Model(_), .. } => "model_receipt",
        Record::Receipt { outcome: Outcome::Tool(_), .. } => "tool_receipt",
        Record::Intent { effect: Effect::Renewal { .. }, .. } => "renewal_intent",
        Record::Receipt { outcome: Outcome::Renewal { .. }, .. } => "renewal_receipt",
    }
}

fn inspect_thread_clean(path: &Path) -> (usize, Vec<String>, Vec<&'static str>) {
    let (t, tail) = journal::read(path).unwrap();
    assert_eq!(tail, Tail::Clean);
    let open = t.open_effects().iter().map(|s| s.to_string()).collect();
    (t.records.len(), open, t.records.iter().map(kind).collect())
}

fn execute_run(
    cfg: &SkeinConfig,
    op_id: &str,
    prompt: &str,
    thread: Option<&Path>,
    crash: skein::engine::CrashStep,
) -> Result<RunOutcome, String> {
    let anchors = thread.map(|t| t.with_extension("anchors"));
    let extras = Extras { anchors: anchors.as_deref(), ..Extras::default() };
    execute(cfg, op_id, Go::Say(prompt), thread, crash, CancelBoundary::None, extras)
}

fn copy_dir_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_tree(&from, &to);
        } else if ty.is_file() {
            fs::copy(&from, &to).unwrap();
        }
    }
}

fn metered(url: &str) -> Value {
    json!({"route": {"base_url": url, "model": "mock-model", "billing": "metered", "timeout_seconds": 10}})
}

/// The same, with a folder commands may read.
fn with_commands(url: &str, folder: &Path) -> Value {
    let mut v = metered(url);
    v["view"] = json!({"read": [folder.canonicalize().unwrap()]});
    v
}

fn asks_for(command: &str) -> Value {
    json!({"provider": "MockProv", "model": "mock-model", "choices": [{"message": {"content": null, "tool_calls": [
        {"id": "c1", "type": "function", "function": {"name": "exec", "arguments": json!({"command": command}).to_string()}}]}}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "cost": "0.0001"}})
}

fn spend(thread: &Path) -> Spend {
    Spend::of(&journal::read(thread).unwrap().0).unwrap()
}

#[test]
fn exit_paid_zero_needs_explicit_valid_counts() {
    for u in [
        json!({"cost":0}),
        json!({"cost":0,"prompt_tokens":false,"completion_tokens":0}),
        json!({"cost":0,"prompt_tokens":0,"completion_tokens":0,"prompt_tokens_details":{"cached_tokens":1}}),
        json!({"cost":0,"prompt_tokens":0,"completion_tokens":0,"completion_tokens_details":{"reasoning_tokens":null}}),
    ] {
        assert!(
            matches!(
                parse_usage_and_billing(Some(&u), false, None).4,
                BillingOutcome::Unknown { .. }
            ),
            "{u}"
        );
    }
}

#[test]
fn exit_corrupt_length_cannot_erase_committed_frames() {
    let dir = TestDir::new("bad-length");
    let mut w = Journal::open(&dir.path).unwrap();
    for op in ["one", "two"] {
        w.append(Record::say(op.repeat(40))).unwrap();
    }
    drop(w);
    let path = dir.join("journal.hlog");
    let mut bytes = fs::read(&path).unwrap();
    let pos = bytes.iter().enumerate().filter(|(_, b)| **b == b' ').nth(1).unwrap().0 + 1;
    bytes[pos] = if bytes[pos] == b'9' { b'8' } else { b'9' };
    fs::write(&path, &bytes).unwrap();
    assert!(journal::recover(&dir.path).is_err());
    assert_eq!(bytes, fs::read(&path).unwrap(), "it must not truncate");
}

/// A cost that cannot be read exactly is unknown. A cost that can is kept, also of a useless reply.
#[test]
fn exit_what_a_reply_cost_is_kept_or_unknown_and_never_guessed() {
    let chunk = r#"data: {"choices":[{"delta":{"content":"partial"}}],"usage":{"cost":0.0001}}"#;
    let odd = r#"{"model":"mock-model","choices":[{"message":{"content":"ok"}}],"usage":{"cost":0.000100000000000000001}}"#;
    for (stream, raw, known) in [
        (false, odd.to_string(), false),
        (true, chunk.to_string(), false),
        (true, format!("{chunk}\n\ndata: invalid\n\ndata: [DONE]\n"), false),
        (true, format!("{chunk}\n\n{chunk}\n\ndata: [DONE]\n"), false),
        (true, "data: {\"usage\":{\"cost\":1,\"cost\":0}}\n\ndata: [DONE]\n".to_string(), false),
        (true, "data: [DONE]\n".to_string(), false),
        (false, r#"{"usage":{"cost":0.0001}}"#.to_string(), true),
    ] {
        let dir = TestDir::new("wire-cost");
        let body = raw.clone();
        let mock = MockServer::start(move |_, _| MockResponse {
            status: 200,
            content_type: if stream { "text/event-stream" } else { "application/json" }.into(),
            body: body.clone().into_bytes(),
        });
        let mut cfg = SkeinConfig::parse_strict_json(&metered(&mock.base_url()).to_string()).unwrap();
        cfg.route.stream = stream;
        let thread = dir.join("thread");
        let done = execute_run(&cfg, "x", "hello", Some(&thread), skein::engine::CrashStep::None);
        assert_eq!(done.is_ok(), raw == odd, "{raw}: {done:?}");
        let s = spend(&thread);
        assert_eq!((s.settled.as_picos(), s.unknown), if known { (100_000_000, 0) } else { (0, 1) }, "{raw}");
        assert_eq!(mock.request_count(), 1);
    }
}

#[test]
fn exit_interrupted_turn_continues_without_repeating_or_losing_history() {
    use skein::engine::CrashStep;
    let dir = TestDir::new("partial-turn");
    let mock =
        MockServer::start(|_, _| MockResponse::json(200, chat_json("MockProv", "ok", "0.0001")));
    let cfg = SkeinConfig::parse_strict_json(
        &metered(&mock.base_url()).to_string(),
    )
    .unwrap();
    let thread = dir.join("thread");
    execute_run(&cfg, "one", "hello", Some(&thread), CrashStep::None).unwrap();
    let path = thread.join("journal.hlog");
    let bytes = fs::read(&path).unwrap();
    let cut_before = |frame: &str| {
        let prefix = &bytes[..find_subslice(&bytes, frame.as_bytes()).unwrap()];
        fs::write(&path, prefix).unwrap();
        prefix.to_vec()
    };

    // The receipt is missing: the outcome is unknown, and the thread goes on.
    let prefix = cut_before("HJNL2 4 ");
    execute_run(&cfg, "next", "continue", Some(&thread), CrashStep::None).unwrap();
    assert!(fs::read(&path).unwrap().starts_with(&prefix), "history is only appended to");
    assert_eq!(mock.request_count(), 2);
    let (_, open, _) = inspect_thread_clean(&thread);
    assert_eq!(open, ["one"], "the interrupted call stays recorded as unknown");
    let sent: Value = serde_json::from_slice(&mock.requests()[1].body).unwrap();
    assert_eq!(sent["messages"].as_array().unwrap().len(), 2, "both messages, no invented reply");

    // The intent is missing too: that is an older copy, and it may not spend (`I-10`).
    let prefix = cut_before("HJNL2 3 ");
    let err =
        execute_run(&cfg, "stale", "continue", Some(&thread), CrashStep::None).unwrap_err();
    assert!(err.contains("skein fork"), "{err}");
    assert!(fs::read(&path).unwrap().starts_with(&prefix));
    assert_eq!(mock.request_count(), 2);
}

#[test]
fn exit_restored_backup_cannot_dispatch_after_original_uncertain_effect() {
    use std::os::unix::process::ExitStatusExt;
    let dir = TestDir::new("restored-uncertain");
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
    });
    let cfg = write_config(&dir.join("config.json"), &metered(&mock.base_url()));
    let cfg_s = cfg.to_str().unwrap();
    let original = dir.join("thread");
    let backup = dir.join("backup");
    let run0 = run_skein(&[
        "run",
        "--config",
        cfg_s,
        "--prompt",
        "hello",
        "--op-id",
        "op0",
        "--thread",
        original.to_str().unwrap(),
    ]);
    assert!(run0.status.success(), "{}", run0.stderr);
    assert_eq!(mock.request_count(), 1);
    copy_dir_tree(&original, &backup);

    let killed = run_skein(&[
        "run",
        "--config",
        cfg_s,
        "--prompt",
        "hi",
        "--op-id",
        "op1",
        "--thread",
        original.to_str().unwrap(),
        "--crash-step",
        "after_dispatch_before_receipt",
    ]);
    assert_eq!(killed.status.code(), None);
    assert_eq!(killed.status.signal(), Some(9));
    assert_eq!(mock.request_count(), 2, "original dispatched once before SIGKILL");

    let restored = dir.join("restored");
    copy_dir_tree(&backup, &restored);
    let stale = run_skein(&[
        "run",
        "--config",
        cfg_s,
        "--prompt",
        "hi",
        "--op-id",
        "op2",
        "--thread",
        restored.to_str().unwrap(),
    ]);
    assert!(!stale.status.success(), "stale restored copy must not dispatch");
    assert!(
        stale.stderr.contains("skein fork"),
        "expected the anchor's refusal, got: {}",
        stale.stderr
    );
    assert_eq!(mock.request_count(), 2, "restored copy must not create a third POST");
    assert_eq!(spend(&original).unknown, 1, "the original keeps what is in doubt");
}

fn entries_in(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().count()
}

// ---------------------------------------------------------------------------
// 1. B5 exact PicoUsd conservation, billing classification.
// ---------------------------------------------------------------------------

#[test]
fn test_b5_exact_pico_usd_conservation_and_rounding() {
    // 1,000 fractional $0.000007725 bills aggregate with zero float drift.
    let unit = PicoUsd::parse_decimal_str("0.000007725", false).unwrap();
    assert_eq!(unit.as_picos(), 7_725_000);
    let mut total = PicoUsd::ZERO;
    for _ in 0..1000 {
        total = total.checked_add(unit).unwrap();
    }
    assert_eq!(total.as_picos(), 7_725_000_000);
    assert_eq!(total.to_decimal_string(), "0.007725");
    assert_eq!(format!("{total}"), "$0.007725");
    assert_eq!(
        PicoUsd::from_picos(7_725_000_000).unwrap(),
        total,
        "exact integer pico representation must match aggregate"
    );

    // Ceil parse for sub-pico precision; strict parse rejects it.
    assert!(PicoUsd::parse_decimal_str("0.0000000000001", false).is_err());
    assert_eq!(
        PicoUsd::parse_decimal_str("0.0000000000001", true)
            .unwrap()
            .as_picos(),
        1
    );
    assert!(PicoUsd::parse_decimal_str("-0.01", false).is_err());
    assert!(PicoUsd::parse_decimal_str("NaN", false).is_err());

    // Billing classification matrix.
    // VerifiedZero: free/local route.
    let (_, _, _, _, billing) = parse_usage_and_billing(None, true, None);
    match billing {
        BillingOutcome::VerifiedZero { reason } => {
            assert!(reason.contains("local_route"));
        }
        other => panic!("expected VerifiedZero, got {other:?}"),
    }

    // Unknown: missing usage on paid route.
    let (_, _, _, _, billing) = parse_usage_and_billing(None, false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(reason.contains("missing_usage_object"), "reason={reason}");
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // Unknown: missing cost on paid route.
    let usage_missing_cost = json!({"prompt_tokens": 10, "completion_tokens": 5});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_missing_cost), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(reason.contains("missing_usage_cost"), "reason={reason}");
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // Unknown: null cost on paid route.
    let usage_null_cost = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": null});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_null_cost), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(reason.contains("missing_usage_cost"), "reason={reason}");
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // Unknown: malformed string cost.
    let usage_bad_cost =
        json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": "not-a-number"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_bad_cost), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(
                reason.contains("malformed_or_negative_usage_cost"),
                "reason={reason}"
            );
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // Unknown: negative cost.
    let usage_neg_cost = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": "-0.01"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_neg_cost), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(
                reason.contains("malformed_or_negative_usage_cost"),
                "reason={reason}"
            );
        }
        other => panic!("expected Unknown, got {other:?}"),
    }

    // Unknown: excessive cost above the 10x sanity ceiling; exact boundary settles.
    let ceiling = PicoUsd::from_picos(1_000_000_000).unwrap(); // $0.001
    let usage_over = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": "0.001000000001"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_over), false, Some(ceiling));
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(reason.contains("excessive_usage_cost"), "reason={reason}");
        }
        other => panic!("expected Unknown(excessive), got {other:?}"),
    }
    let usage_at = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": "0.001"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_at), false, Some(ceiling));
    assert_eq!(
        billing,
        BillingOutcome::Settled {
            cost_picos: PicoUsd::from_picos(1_000_000_000).unwrap()
        }
    );

    // VerifiedZero: 100%-cached prompt with zero completion on a paid route.
    let usage_cache_hit = json!({
        "prompt_tokens": 100,
        "completion_tokens": 0,
        "prompt_tokens_details": {"cached_tokens": 100},
        "cost": 0.0
    });
    let (pt, cached, ct, _, billing) = parse_usage_and_billing(Some(&usage_cache_hit), false, None);
    assert_eq!(pt, Some(100));
    assert_eq!(cached, Some(100));
    assert_eq!(ct, Some(0));
    match billing {
        BillingOutcome::VerifiedZero { reason } => {
            assert!(
                reason.contains("verified_100pct_free_cache_hit"),
                "reason={reason}"
            );
        }
        other => panic!("expected VerifiedZero(cache hit), got {other:?}"),
    }

    // Unknown: $0.00 with nonzero uncached tokens on paid route.
    let usage_uncached = json!({
        "prompt_tokens": 100,
        "completion_tokens": 0,
        "prompt_tokens_details": {"cached_tokens": 50},
        "cost": "0.00"
    });
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_uncached), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(
                reason.contains("zero_cost_on_paid_route_with_nonzero_tokens"),
                "reason={reason}"
            );
        }
        other => panic!("expected Unknown(zero cost paid), got {other:?}"),
    }

    // Unknown: $0.00 with nonzero completion on paid route.
    let usage_completion = json!({
        "prompt_tokens": 100,
        "completion_tokens": 1,
        "prompt_tokens_details": {"cached_tokens": 100},
        "cost": "0.00"
    });
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_completion), false, None);
    match billing {
        BillingOutcome::Unknown { reason, .. } => {
            assert!(
                reason.contains("zero_cost_on_paid_route_with_nonzero_tokens"),
                "reason={reason}"
            );
        }
        other => panic!("expected Unknown(completion), got {other:?}"),
    }

    // VerifiedZero: paid route with zero tokens and zero cost.
    let usage_zero_tokens = json!({"prompt_tokens": 0, "completion_tokens": 0, "cost": "0.00"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_zero_tokens), false, None);
    match billing {
        BillingOutcome::VerifiedZero { reason } => {
            assert!(reason.contains("zero_tokens_zero_cost"), "reason={reason}");
        }
        other => panic!("expected VerifiedZero(zero tokens), got {other:?}"),
    }

    // VerifiedZero: free/local route with explicit $0.00 cost and nonzero tokens.
    let usage_free_zero = json!({
        "prompt_tokens": 10,
        "completion_tokens": 5,
        "cost": "0.00"
    });
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_free_zero), true, None);
    match billing {
        BillingOutcome::VerifiedZero { reason } => {
            assert!(
                reason.contains("local_route_zero_cost"),
                "reason={reason}"
            );
        }
        other => panic!("expected VerifiedZero(free zero), got {other:?}"),
    }

    // Settled: positive exact usage.cost (string and JSON number).
    let usage_settled = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": "0.000007725"});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_settled), false, None);
    assert_eq!(
        billing,
        BillingOutcome::Settled {
            cost_picos: PicoUsd::from_picos(7_725_000).unwrap()
        }
    );
    let usage_settled_num = json!({"prompt_tokens": 10, "completion_tokens": 5, "cost": 0.25});
    let (_, _, _, _, billing) = parse_usage_and_billing(Some(&usage_settled_num), false, None);
    assert_eq!(
        billing,
        BillingOutcome::Settled {
            cost_picos: PicoUsd::from_picos(250_000_000_000).unwrap()
        }
    );
}

// ---------------------------------------------------------------------------
// 2. Real SIGKILL and SIGTERM at every step.
// ---------------------------------------------------------------------------

/// Killed between any two steps, the record says what is known, nothing is sent or run again by
/// itself, and the thread goes on.
#[test]
fn test_real_sigkill_crash_matrix() {
    use std::os::unix::process::ExitStatusExt;
    let run = |cfg: &Path, thread: &Path, op: &str, more: &[&str]| {
        let all = [&["run", "--config", cfg.to_str().unwrap(), "--prompt", "hi", "--op-id", op, "--thread", thread.to_str().unwrap()], more].concat();
        run_skein(&all)
    };
    // The step, whether commands are used, what had been sent, what is in doubt, and what is on record.
    let one = ["open", "say", "model_intent"];
    let two = [&one[..], &["model_receipt", "tool_intent"]].concat();
    for (step, commands, sent, doubt, known) in [
        ("after_intent_before_dispatch", false, 0, Some("op"), &one[..]),
        ("after_dispatch_before_receipt", false, 1, Some("op"), &one[..]),
        ("after_receipt", false, 1, None, &two[..4]),
        ("after_tool_intent_before_exec", true, 1, Some("op-t1"), &two[..]),
        ("after_tool_exec_before_receipt", true, 1, Some("op-t1"), &two[..]),
    ] {
        if commands && !cfg!(target_os = "macos") {
            continue;
        }
        let root = TestDir::new("crash");
        let (thread, folder) = (root.join("thread"), root.join("folder"));
        fs::create_dir(&folder).unwrap();
        let mock = MockServer::start(move |_, n| {
            MockResponse::json(200, if commands && n == 0 { asks_for("echo ran") } else { chat_json("MockProv", "ok", "0.0001") })
        });
        let cfg = if commands { with_commands(&mock.base_url(), &folder) } else { metered(&mock.base_url()) };
        let cfg = write_config(&root.join("config.json"), &cfg);

        let killed = run(&cfg, &thread, "op", &["--crash-step", step]);
        assert_eq!((killed.status.code(), killed.status.signal()), (None, Some(9)), "{step}: {}", killed.stderr);
        assert_eq!(mock.request_count(), sent, "{step}");
        let (_, open, kinds) = inspect_thread_clean(&thread);
        assert_eq!((open.first().map(String::as_str), kinds.as_slice()), (doubt, known), "{step}");
        let s = spend(&thread);
        assert_eq!(s.unknown > 0, doubt == Some("op"), "{step}: a request in doubt is never free");

        let next = run(&cfg, &thread, "next", &[]);
        assert!(next.status.success(), "{step}: {}", next.stderr);
        assert_eq!(mock.request_count(), sent + 1, "{step}: only the new message is sent");
        let (_, open, kinds) = inspect_thread_clean(&thread);
        assert_eq!(open.first().map(String::as_str), doubt, "{step}: history keeps what is in doubt");
        assert_eq!(kinds.iter().filter(|k| **k == "tool_intent").count(), usize::from(commands), "{step}: never run again");
        if commands {
            let told = String::from_utf8_lossy(&mock.requests()[1].body).into_owned();
            assert!(told.contains("outcome_unknown"), "{told}");
        }
    }
}

/// A SIGTERM during a request lets it end, and stops before the command it asks for.
#[cfg(target_os = "macos")]
#[test]
fn a_stop_waits_for_a_boundary_and_leaves_nothing_in_doubt() {
    let root = TestDir::new("boundary");
    let (thread, folder) = (root.join("thread"), root.join("folder"));
    fs::create_dir(&folder).unwrap();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let mock = MockServer::start(move |_, _| {
        let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(5));
        MockResponse::json(200, asks_for("echo ran"))
    });
    let cfg = write_config(&root.join("config.json"), &with_commands(&mock.base_url(), &folder));
    let args = |thread: &Path, more: &[&str]| -> Vec<String> {
        let all = [&["run", "--config", cfg.to_str().unwrap(), "--prompt", "hi", "--thread", thread.to_str().unwrap()], more].concat();
        all.into_iter().map(String::from).collect()
    };
    let words = args(&thread, &[]);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let child = skein_cmd(&words).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    while mock.request_count() == 0 {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) }, 0);
    thread::sleep(Duration::from_millis(50));
    go.send(()).unwrap();
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("cancelled_at_safe_boundary:before_tool_exec"), "{said}");
    let (_, open, kinds) = inspect_thread_clean(&thread);
    assert!(open.is_empty());
    assert_eq!(kinds, ["open", "say", "model_intent", "model_receipt"]);
    assert_eq!((spend(&thread).settled.as_picos(), mock.request_count()), (100_000_000, 1));

    // Before the first request nothing is left behind at all.
    let never = root.join("never");
    let words = args(&never, &["--cancel-at", "before_first_request"]);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert!(!run_skein(&words).status.success() && !never.exists());
    assert_eq!(mock.request_count(), 1);
}

/// The reply never came. That is on record, its cost is unknown, and the thread can go on.
#[test]
fn a_lost_connection_is_a_receipt_with_an_unknown_cost() {
    let root = TestDir::new("lost");
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", gone.local_addr().unwrap());
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let mut s = gone.accept().unwrap().0;
            read_http_request(&mut s).unwrap();
        }
    });
    let cfg = SkeinConfig::parse_strict_json(&metered(&url).to_string()).unwrap();
    let thread = root.join("thread");
    for op in ["one", "two"] {
        let e = execute_run(&cfg, op, "hi", Some(&thread), skein::engine::CrashStep::None).unwrap_err();
        assert!(e.contains("http_transport_error"), "{e}");
    }
    server.join().unwrap();
    let (t, _) = journal::read(&thread).unwrap();
    assert!(t.open_effects().is_empty());
    assert!(matches!(t.records.last(), Some(Record::Receipt { outcome: Outcome::Model(m), .. }) if m.status == ReplyStatus::NoReply));
    assert_eq!(spend(&thread).unknown, 2);
}

/// A header cut off in the middle of writing is an unfinished record: reported, repaired by
/// `skein recover`, and never mistaken for damage.
#[test]
fn a_header_cut_off_is_repaired_on_request_only() {
    let dir = TestDir::new("torn-header");
    for (i, torn) in ["H", "HJNL2", "HJNL2 ", "HJNL2 3", "HJNL2 3 12", "HJNL2 3 120 "].iter().enumerate() {
        let thread = dir.join(&format!("case-{i}"));
        Journal::open(&thread).unwrap().append(Record::say("hello")).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(thread.join("journal.hlog")).unwrap();
        f.write_all(torn.as_bytes()).unwrap();
        let (t, tail) = journal::read(&thread).unwrap();
        assert!(t.records.len() == 2 && matches!(tail, Tail::Torn { .. }), "{torn:?}: {tail:?}");
        assert!(Journal::open(&thread).is_err(), "{torn:?}: a writer needs an explicit repair");
        let done = run_skein(&["recover", "--thread", thread.to_str().unwrap()]);
        let said: Value = serde_json::from_str(&done.stdout).unwrap();
        let want = json!({"status": "repaired_trailing_truncate", "event_count": 2, "unresolved_intents": [], "truncated_bytes": torn.len()});
        assert_eq!(said["thread"], want, "{torn:?}");
        assert!(Journal::open(&thread).is_ok(), "{torn:?}");
    }
}

// ---------------------------------------------------------------------------
// 4. Core blank single-shot, multi-turn prefix + SSE, provider escape, strict
//    config and CLI rejection.
// ---------------------------------------------------------------------------

#[test]
fn test_core_blank_single_shot_multiturn_sse_escape_config_and_cli() {
    // --- Blank single-shot: 1 invoke = 1 HTTP request, zero extras, zero disk writes ---
    {
        let root = TestDir::new("blank-single-shot");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "blank-reply", "0.00"))
        });
        let cfg = write_config(
            &root.join("config.json"),
            &json!({
                "route": {
                    "base_url": mock.base_url(),
                    "model": "mock-model",
                    "billing": "local",
                    "timeout_seconds": 10
                }
            }),
        );
        let cwd = root.join("cwd");
        fs::create_dir_all(&cwd).unwrap();

        let res = run_skein_in(
            &[
                "run",
                "--config",
                cfg.to_str().unwrap(),
                "--prompt",
                "hello blank",
                "--no-store",
            ],
            Some(&cwd),
        );
        assert!(res.status.success(), "blank run failed: {}", res.stderr);
        assert_eq!(mock.request_count(), 1, "1 invoke = 1 HTTP request");
        assert_eq!(
            entries_in(&cwd),
            0,
            "blank run must write zero files in cwd"
        );

        let reqs = mock.requests();
        let req = &reqs[0];
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/v1/chat/completions");
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(body["model"], json!("mock-model"));
        assert_eq!(body["stream"], json!(false));
        assert!(
            body.get("tools").is_none(),
            "blank run must send zero tools"
        );
        assert!(
            body.get("system").is_none(),
            "blank run must send zero system config"
        );
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 1, "blank run must send exactly the user prompt");
        assert_eq!(msgs[0]["role"], json!("user"));
        assert_eq!(msgs[0]["content"], json!("hello blank"));
        assert!(
            !msgs.iter().any(|m| m["role"] == json!("system")),
            "blank run must contain zero system messages"
        );

        let out: Value = serde_json::from_str(&res.stdout).unwrap();
        assert_eq!(out["assistant_text"], json!("blank-reply"));
        assert_eq!(out["billing"]["status"], json!("verified_zero"));
        assert_eq!(out["prompt_tokens"], json!(10));
        assert_eq!(out["completion_tokens"], json!(5));
    }

    // --- Multi-turn: byte-identical message prefixes + SSE exact text/cost ---
    {
        let root = TestDir::new("multiturn-sse");
        let expected_turns: [(&str, &str, i64); 3] = [
            ("alpha", "0.00005", 50_000_000),
            ("beta", "0.00006", 60_000_000),
            ("gamma", "0.00007", 70_000_000),
        ];
        let mock = MockServer::start(move |_, idx| {
            let (text, cost, _) = expected_turns[idx.min(expected_turns.len() - 1)];
            let (chunk_a, chunk_b) = text.split_at(2);
            let raw = format!(
                "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({
                    "provider": "MockProv",
                    "model": "mock-model",
                    "choices": [{"delta": {"content": chunk_a}}]
                }),
                json!({"choices": [{"delta": {"content": chunk_b}}]}),
                json!({
                    "usage": {
                        "prompt_tokens": 10,
                        "completion_tokens": 5,
                        "cost": cost
                    }
                })
            );
            MockResponse::sse(raw)
        });
        let cfg = write_config(
            &root.join("config.json"),
            &json!({
                "route": {
                    "base_url": mock.base_url(),
                    "model": "mock-model",
                    "stream": true,
                    "billing": "metered",
                    "timeout_seconds": 10
                }
            }),
        );
        let thread_dir = root.join("thread");
        for (turn_idx, (text, _, expected_cost)) in expected_turns.iter().enumerate() {
            let turn = turn_idx + 1;
            let op_id = format!("turn-{turn}");
            let prompt = format!("turn-{turn} prompt");
            let res = run_skein(&[
                "run",
                "--config",
                cfg.to_str().unwrap(),
                "--prompt",
                &prompt,
                "--op-id",
                &op_id,
                "--thread",
                thread_dir.to_str().unwrap(),
            ]);
            assert!(res.status.success(), "turn {turn} failed: {}", res.stderr);
            let out: Value = serde_json::from_str(&res.stdout).unwrap();
            assert_eq!(out["assistant_text"], json!(*text));
            assert_eq!(out["billing"]["status"], json!("settled"));
            assert_eq!(out["billing"]["cost_picos"], json!(*expected_cost));
            assert_eq!(out["prompt_tokens"], json!(10));
            assert_eq!(out["completion_tokens"], json!(5));
        }
        assert_eq!(mock.request_count(), 3);

        let reqs = mock.requests();
        let mut message_prefixes: Vec<Vec<u8>> = Vec::new();
        let mut expected_lengths = vec![1usize, 3, 5];
        for (idx, req) in reqs.iter().enumerate() {
            let accept = req
                .headers
                .iter()
                .find(|(k, _)| k == "accept")
                .map(|(_, v)| v.as_str());
            assert_eq!(accept, Some("text/event-stream"));
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["stream"], json!(true));
            assert_eq!(body["stream_options"]["include_usage"], json!(true));
            assert_eq!(
                body["messages"].as_array().unwrap().len(),
                expected_lengths[idx]
            );
            message_prefixes.push(extract_messages_inner(&req.body));
        }
        assert!(
            message_prefixes[1].starts_with(&message_prefixes[0]),
            "turn 2 messages must carry byte-identical turn 1 prefix"
        );
        assert!(
            message_prefixes[2].starts_with(&message_prefixes[1]),
            "turn 3 messages must carry byte-identical turn 2 prefix"
        );
        assert!(message_prefixes[0].len() < message_prefixes[1].len());
        assert!(message_prefixes[1].len() < message_prefixes[2].len());
        expected_lengths.clear();
    }

    // --- Provider escape fails closed and appends no assistant message ---
    {
        let root = TestDir::new("provider-escape");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("OtherProvider", "escaped text", "0.0001"))
        });
        let cfg = write_config(
            &root.join("config.json"),
            &json!({
                "route": {
                    "base_url": mock.base_url(),
                    "model": "mock-model",
                    "expected_response_provider": "Fireworks",
                    "billing": "metered",
                    "timeout_seconds": 10
                }
            }),
        );
        let thread_dir = root.join("thread");
        let res = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-escape",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(!res.status.success(), "provider escape must fail closed");
        assert!(
            res.stderr.contains("provider_escape"),
            "stderr missing provider_escape: {}",
            res.stderr
        );
        assert_eq!(mock.request_count(), 1);

        let (_, unresolved, kinds) = inspect_thread_clean(&thread_dir);
        assert!(unresolved.is_empty());
        assert_eq!(kinds, ["open", "say", "model_intent", "model_receipt"]);
        let (t, _) = journal::read(&thread_dir).unwrap();
        let Some(Record::Receipt { outcome: Outcome::Model(reply), .. }) = t.records.last() else {
            panic!("model receipt expected");
        };
        assert_eq!(reply.status, ReplyStatus::Failed);
        assert!(reply.error.as_deref().unwrap().contains("provider_escape"));
        assert!(
            journal::render(None, "", &t.records).iter().all(|m| m.role != "assistant"),
            "an escaped reply is never shown to the model again"
        );
    }

    // --- Strict config rejection (library + binary path) ---
    {
        let route_ok = r#"{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered"}"#;

        // Valid baseline parses cleanly.
        let baseline = format!(r#"{{"route":{route_ok}}}"#);
        assert!(SkeinConfig::parse_strict_json(&baseline).is_ok());

        // Duplicate top-level key.
        let dup_top = format!(r#"{{"route":{route_ok},"route":{route_ok}}}"#);
        let err = SkeinConfig::parse_strict_json(&dup_top).unwrap_err();
        assert!(
            err.contains("duplicate JSON key"),
            "expected duplicate JSON key, got: {err}"
        );

        // Duplicate nested key.
        let route_dup = r#"{"base_url":"http://127.0.0.1:9/v1","base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered"}"#;
        let dup_nested = format!(r#"{{"route":{route_dup}}}"#);
        let err = SkeinConfig::parse_strict_json(&dup_nested).unwrap_err();
        assert!(
            err.contains("duplicate JSON key"),
            "expected nested duplicate JSON key, got: {err}"
        );

        // Unknown top-level key.
        let unknown_top = format!(r#"{{"route":{route_ok},"mystery":true}}"#);
        let err = SkeinConfig::parse_strict_json(&unknown_top).unwrap_err();
        assert!(
            err.contains("invalid config schema"),
            "expected unknown field rejection, got: {err}"
        );

        // Unknown nested key.
        let route_unknown = r#"{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered","bogus":1}"#;
        let unknown_nested = format!(r#"{{"route":{route_unknown}}}"#);
        let err = SkeinConfig::parse_strict_json(&unknown_nested).unwrap_err();
        assert!(
            err.contains("invalid config schema"),
            "expected nested unknown field rejection, got: {err}"
        );

        // allow_fallbacks: true with pinned provider_only.
        let pinned_fallbacks = r#"{"route":{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered","provider_only":["Fireworks"],"allow_fallbacks":true}}"#;
        let err = SkeinConfig::parse_strict_json(pinned_fallbacks).unwrap_err();
        assert!(
            err.contains("allow_fallbacks"),
            "expected allow_fallbacks rejection, got: {err}"
        );

        // What was removed is refused like anything unknown, and not ignored: he may count on it.
        for old in [r#""budget":{"cap_usd":"1.00","ledger_dir":"/tmp/x"}"#, r#""tools":{"read":{"enabled":true}}"#, r#""policy":{}"#, r#""execution":{"backend":"seatbelt"}"#] {
            let err = SkeinConfig::parse_strict_json(&format!(r#"{{"route":{route_ok},{old}}}"#)).unwrap_err();
            assert!(err.contains("unknown field"), "{old}: {err}");
        }

        // Binary path also rejects duplicate JSON keys fail-closed.
        let root = TestDir::new("strict-config-cli");
        let dup_path = root.join("dup.json");
        fs::write(&dup_path, &dup_top).unwrap();
        let res = run_skein(&[
            "run",
            "--config",
            dup_path.to_str().unwrap(),
            "--prompt",
            "hi",
            "--no-store",
        ]);
        assert!(
            !res.status.success(),
            "duplicate config must be rejected by binary"
        );
        assert!(
            res.stderr.contains("duplicate JSON key"),
            "binary stderr missing duplicate key error: {}",
            res.stderr
        );
    }

    // --- Strict CLI flag rejection ---
    {
        let root = TestDir::new("cli-flags");
        let cfg = write_config(
            &root.join("config.json"),
            &json!({
                "route": {
                    "base_url": "http://127.0.0.1:9/v1",
                    "model": "mock-model",
                    "billing": "local",
                    "timeout_seconds": 10
                }
            }),
        );
        let cfg_s = cfg.to_str().unwrap();

        let unknown = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--bogus-flag",
            "value",
        ]);
        assert!(!unknown.status.success(), "unknown flag must be rejected");
        assert!(
            unknown.stderr.contains("unknown or unexpected argument"),
            "stderr={}",
            unknown.stderr
        );

        let duplicate = run_skein(&[
            "run", "--config", cfg_s, "--config", cfg_s, "--prompt", "hi",
        ]);
        assert!(
            !duplicate.status.success(),
            "duplicate flag must be rejected"
        );
        assert!(
            duplicate.stderr.contains("duplicate flag rejected"),
            "stderr={}",
            duplicate.stderr
        );

        let duplicate_bool = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--no-store",
            "--no-store",
        ]);
        assert!(!duplicate_bool.status.success());
        assert!(
            duplicate_bool.stderr.contains("duplicate flag rejected"),
            "stderr={}",
            duplicate_bool.stderr
        );

        let conflicting = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--no-store",
            "--thread",
            "/tmp/skein-conflicting-thread",
        ]);
        assert!(
            !conflicting.status.success(),
            "conflicting flags must be rejected"
        );
        assert!(
            conflicting.stderr.contains("conflicting flags"),
            "stderr={}",
            conflicting.stderr
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Dedicated zero-tolerance suites for ADR-0005 section 9.
// ---------------------------------------------------------------------------

#[test]
fn test_zero_tolerance_idle_and_unsolicited_inference() {
    let root = TestDir::new("zt-idle");
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "idle-reply", "0.00"))
    });
    let cfg = write_config(
        &root.join("config.json"),
        &json!({
            "route": {
                "base_url": mock.base_url(),
                "model": "mock-model",
                "billing": "local",
                "timeout_seconds": 10
            }
        }),
    );
    let res = run_skein(&[
        "run",
        "--config",
        cfg.to_str().unwrap(),
        "--prompt",
        "idle probe",
        "--no-store",
    ]);
    assert!(res.status.success(), "idle probe failed: {}", res.stderr);
    assert_eq!(mock.request_count(), 1, "1 invoke = 1 HTTP request");
    let reqs = mock.requests();
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(body["messages"].as_array().unwrap().len(), 1);
    assert!(body.get("tools").is_none(), "no hidden tool/catalog request");
    assert!(body.get("system").is_none(), "no hidden system prompt");
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        mock.request_count(),
        1,
        "no delayed or unsolicited inference after completion"
    );
}

#[test]
fn test_zero_tolerance_disabled_component_zero_storage_io() {
    let root = TestDir::new("zt-nostore");
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "nostore-reply", "0.00"))
    });
    let cfg = write_config(
        &root.join("config.json"),
        &json!({
            "route": {
                "base_url": mock.base_url(),
                "model": "mock-model",
                "billing": "local",
                "timeout_seconds": 10
            }
        }),
    );
    let cwd = root.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let root_before = entries_in(&root.path);
    let res = run_skein_in(
        &[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "storage probe",
            "--no-store",
        ],
        Some(&cwd),
    );
    assert!(res.status.success(), "no-store run failed: {}", res.stderr);
    assert_eq!(mock.request_count(), 1);
    assert_eq!(
        entries_in(&cwd),
        0,
        "--no-store must perform zero storage I/O in working directory"
    );
    assert_eq!(
        entries_in(&root.path),
        root_before,
        "--no-store must not create any storage files beside config"
    );
    let out: Value = serde_json::from_str(&res.stdout).unwrap();
    assert_eq!(out["billing"]["status"], json!("verified_zero"));
}

#[test]
fn test_zero_tolerance_policy_enforcement_fail_closed() {
    let route_ok = r#"{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered"}"#;
    let baseline = format!(r#"{{"route":{route_ok}}}"#);
    assert!(SkeinConfig::parse_strict_json(&baseline).is_ok());

    let dup_top = format!(r#"{{"route":{route_ok},"route":{route_ok}}}"#);
    let dup_nested = r#"{"route":{"base_url":"http://127.0.0.1:9/v1","base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered"}}"#;
    let unknown_top = format!(r#"{{"route":{route_ok},"mystery":true}}"#);
    let unknown_nested = r#"{"route":{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered","bogus":1}}"#;
    let pinned_fallbacks = r#"{"route":{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered","provider_only":["Fireworks"],"allow_fallbacks":true}}"#;
    for (label, raw) in [
        ("duplicate_top", dup_top.as_str()),
        ("duplicate_nested", dup_nested),
        ("unknown_top", unknown_top.as_str()),
        ("unknown_nested", unknown_nested),
        ("allow_fallbacks", pinned_fallbacks),
    ] {
        assert!(
            SkeinConfig::parse_strict_json(raw).is_err(),
            "strict config must fail closed on {label}"
        );
    }

    let root = TestDir::new("zt-policy");
    let cfg = write_config(
        &root.join("config.json"),
        &json!({
            "route": {
                "base_url": "http://127.0.0.1:9/v1",
                "model": "mock-model",
                "billing": "local",
                "timeout_seconds": 10
            },
            "authority": {"allow_dispatch": false}
        }),
    );
    let cfg_s = cfg.to_str().unwrap();
    let unknown = run_skein(&["run", "--config", cfg_s, "--prompt", "hi", "--bogus-flag", "v"]);
    assert!(!unknown.status.success() && unknown.stderr.contains("unknown or unexpected argument"));
    let dup = run_skein(&["run", "--config", cfg_s, "--config", cfg_s, "--prompt", "hi"]);
    assert!(!dup.status.success() && dup.stderr.contains("duplicate flag rejected"));
    let conflict = run_skein(&["run", "--config", cfg_s, "--prompt", "hi", "--no-store", "--thread", "/tmp/skein-zt-conflict"]);
    assert!(!conflict.status.success() && conflict.stderr.contains("conflicting flags"));
    let revoked = run_skein(&["run", "--config", cfg_s, "--prompt", "hi", "--no-store"]);
    assert!(!revoked.status.success() && revoked.stderr.contains("authority_revoked"));
}

/// Extract the raw serialized bytes inside the `messages` array of a wire request body.
fn extract_messages_inner(body: &[u8]) -> Vec<u8> {
    let key = b"\"messages\":";
    let key_pos = find_subslice(body, key).expect("messages key present");
    let bracket = key_pos + key.len();
    assert_eq!(body[bracket], b'[');
    let mut i = bracket + 1;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escape = false;
    while i < body.len() {
        let b = body[i];
        if in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else {
            match b {
                b'"' => in_string = true,
                b'[' | b'{' => depth += 1,
                b']' => {
                    if depth == 0 {
                        return body[bracket + 1..i].to_vec();
                    }
                    depth -= 1;
                }
                b'}' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    panic!("unterminated messages array in wire request");
}
