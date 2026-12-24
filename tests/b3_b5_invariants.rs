//! Offline B3 / B5 / Milestone 1B invariant suite (strictly $0.00, loopback only).
//!
//! Exercises the real `skein` library and the compiled `skein` binary against a local
//! `std::net::TcpListener` mock HTTP server. Zero external network calls, zero live
//! inference, zero external crates beyond the crate's existing dependencies.

use skein::config::SkeinConfig;
use skein::durability::snapshot_dir_tree;
use skein::http_client::parse_usage_and_billing;
use skein::ledger::{self, OpLedgerState};
use skein::money::{compute_candidate_max_picos, compute_token_cost_ceil, BillingOutcome, PicoUsd};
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

fn capped_config(
    base_url: &str,
    ledger_dir: &Path,
    cap_usd: &str,
    allow_dispatch: bool,
    allow_reconcile: bool,
) -> Value {
    json!({
        "route": {
            "base_url": base_url,
            "model": "mock-model",
            "billing": "metered",
            "timeout_seconds": 10,
            "max_tokens": 100,
            "pricing_bound": {
                "input_usd_per_1m": "1.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 1500,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 131072
            }
        },
        "budget": {
            "cap_usd": cap_usd,
            "ledger_dir": ledger_dir.display().to_string()
        },
        "authority": {
            "allow_dispatch": allow_dispatch,
            "allow_reconcile": allow_reconcile
        }
    })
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
fn exit_unknown_replay_preserves_ledger_bytes() {
    let dir = TestDir::new("unknown-replay");
    let cap = PicoUsd::from_picos(100).unwrap();
    ledger::reserve_atomic(&dir.path, "x", "thread", cap, cap).unwrap();
    let unknown = BillingOutcome::Unknown {
        reason: "missing".into(),
        reported_cost_picos: None,
    };
    ledger::settle_idempotent(&dir.path, "x", &unknown).unwrap();
    let before = fs::read(dir.join("ledger.hlog")).unwrap();
    ledger::settle_idempotent(&dir.path, "x", &unknown).unwrap();
    assert!(before == fs::read(dir.join("ledger.hlog")).unwrap());
    assert_eq!(
        ledger::inspect_readonly(&dir.path)
            .unwrap()
            .unsettled_liability_picos,
        cap
    );
}

#[test]
fn exit_corrupt_length_cannot_erase_committed_frames() {
    let dir = TestDir::new("bad-length");
    let cap = PicoUsd::from_picos(100).unwrap();
    let mut w = Journal::open(&dir.path).unwrap();
    for op in ["one", "two"] {
        w.append(Record::say(op.repeat(40))).unwrap();
        ledger::reserve_atomic(
            &dir.path,
            op,
            "thread",
            PicoUsd::from_picos(1).unwrap(),
            cap,
        )
        .unwrap();
    }
    drop(w);
    for (name, field) in [("ledger.hlog", 2), ("journal.hlog", 2)] {
        let path = dir.join(name);
        let mut bytes = fs::read(&path).unwrap();
        let pos = bytes
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b' ')
            .nth(field - 1)
            .unwrap()
            .0
            + 1;
        bytes[pos] = if bytes[pos] == b'9' { b'8' } else { b'9' };
        fs::write(&path, &bytes).unwrap();
        let refused = if name == "ledger.hlog" {
            ledger::recover_ledger(&dir.path).is_err()
        } else {
            journal::recover(&dir.path).is_err()
        };
        assert!(
            refused && bytes == fs::read(&path).unwrap(),
            "{name} must not truncate"
        );
    }
}

#[test]
fn exit_foreign_receipt_cannot_settle_matching_op_id() {
    use skein::engine::{reconcile_thread_to_ledger, CrashStep};
    let dir = TestDir::new("foreign-receipt");
    let mock =
        MockServer::start(|_, _| MockResponse::json(200, chat_json("MockProv", "ok", "0.0001")));
    let ld = dir.join("ledger");
    let cfg = SkeinConfig::parse_strict_json(
        &capped_config(&mock.base_url(), &ld, "1.00", true, true).to_string(),
    )
    .unwrap();
    let mut foreign = cfg.clone();
    foreign.budget.as_mut().unwrap().ledger_dir = dir.join("other").display().to_string();
    let thread = dir.join("foreign");
    execute_run(&foreign, "same", "hello", Some(&thread), CrashStep::None).unwrap();
    let reserved = PicoUsd::from_picos(900_000_000).unwrap();
    ledger::reserve_atomic(&ld, "same", "stateless_no_store", reserved, reserved).unwrap();
    let before = fs::read(ld.join("ledger.hlog")).unwrap();
    assert!(reconcile_thread_to_ledger(&cfg, &thread).is_err());
    assert_eq!(
        ledger::inspect_readonly(&ld)
            .unwrap()
            .in_flight_reserved_picos,
        reserved
    );
    assert!(before == fs::read(ld.join("ledger.hlog")).unwrap());
}

#[test]
fn exit_ambiguous_wire_cost_must_not_settle() {
    let mock = MockServer::start(|_, _| {
        MockResponse {
        status: 200,
        content_type: "application/json".into(),
        body: br#"{"model":"mock-model","choices":[{"message":{"content":"ok"}}],"usage":{"cost":0.000100000000000000001}}"#.to_vec(),
    }
    });
    let dir = TestDir::new("wire-cost");
    let ld = dir.join("ledger");
    let cfg = SkeinConfig::parse_strict_json(
        &capped_config(&mock.base_url(), &ld, "1.00", true, true).to_string(),
    )
    .unwrap();
    let out =
        execute_run(&cfg, "x", "hello", None, skein::engine::CrashStep::None).unwrap();
    assert!(
        matches!(out.billing, BillingOutcome::Unknown { .. }),
        "{:?}",
        out.billing
    );
    assert_eq!(
        ledger::inspect_readonly(&ld)
            .unwrap()
            .unsettled_liability_picos,
        out.candidate_max_picos
    );
}

#[test]
fn exit_incomplete_response_retains_full_reservation_and_known_cost() {
    let chunk = r#"data: {"choices":[{"delta":{"content":"partial"}}],"usage":{"cost":0.0001}}"#;
    for raw in [
        chunk.to_string(),
        format!("{chunk}\n\ndata: invalid\n\ndata: [DONE]\n"),
        format!("{chunk}\n\n{chunk}\n\ndata: [DONE]\n"),
        "data: {\"usage\":{\"cost\":1,\"cost\":0}}\n\ndata: [DONE]\n".to_string(),
        "data: [DONE]\n".to_string(),
        String::new(),
    ] {
        let complete = raw.is_empty();
        let dir = TestDir::new("partial-response");
        let ld = dir.join("ledger");
        let mock = MockServer::start(move |_, _| {
            if raw.is_empty() {
                MockResponse::json(200, json!({"usage":{"cost":0.0001}}))
            } else {
                MockResponse::sse(raw.clone())
            }
        });
        let mut cfg = SkeinConfig::parse_strict_json(
            &capped_config(&mock.base_url(), &ld, "1.00", true, true).to_string(),
        )
        .unwrap();
        cfg.route.stream = true;
        let result =
            execute_run(&cfg, "x", "hello", None, skein::engine::CrashStep::None);
        assert!(result.is_err(), "{result:?}");
        let sum = ledger::inspect_readonly(&ld).unwrap();
        if complete {
            // The reply is useless, but its cost is real: keep it (`I-6`).
            assert_eq!(sum.settled_picos.as_picos(), 100_000_000);
        } else {
            assert_eq!(sum.unsettled_liability_picos, sum.ops["x"].candidate_max_picos);
        }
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
        &capped_config(&mock.base_url(), &dir.join("ledger"), "1.00", true, true).to_string(),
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
fn exit_reservation_summary_matches_replay() {
    let dir = TestDir::new("summary");
    let cap = PicoUsd::from_picos(100).unwrap();
    let result = ledger::reserve_atomic(&dir.path, "op", "thread", cap, cap).unwrap();
    let replay = ledger::inspect_readonly(&dir.path).unwrap();
    assert_eq!(result.ops, replay.ops);
}

#[test]
fn exit_unverified_receipt_is_not_reported_as_settled() {
    use skein::engine::{reconcile_thread_to_ledger, CrashStep};
    for escaped in [false, true] {
        let dir = TestDir::new("unknown-receipt");
        let mock = MockServer::start(move |_, _| {
            let mut body = chat_json("Other", "ok", "0.0001");
            if !escaped {
                body["usage"]["cost"] = Value::Null;
            }
            MockResponse::json(200, body)
        });
        let ld = dir.join("ledger");
        let mut cfg = SkeinConfig::parse_strict_json(
            &capped_config(&mock.base_url(), &ld, "1.00", true, true).to_string(),
        )
        .unwrap();
        if escaped {
            cfg.route.expected_response_provider = Some("Pinned".into());
        }
        let thread = dir.join("thread");
        let res = execute_run(&cfg, "x", "hello", Some(&thread), CrashStep::None);
        assert_eq!(res.is_err(), escaped);
        let report = reconcile_thread_to_ledger(&cfg, &thread).unwrap();
        assert_eq!(report.unsettled_from_receipts, ["x"]);
        assert!(
            report.settled_from_receipts.is_empty() && report.already_settled_idempotent.is_empty()
        );
        let sum = ledger::inspect_readonly(&ld).unwrap();
        assert_eq!(
            sum.unsettled_liability_picos,
            sum.ops["x"].candidate_max_picos
        );
    }
}

#[test]
fn exit_paid_strict_zero_reservation_denied() {
    let dir = TestDir::new("zero-bound");
    let mut cfg = capped_config(
        "http://127.0.0.1:1/v1",
        &dir.join("ledger"),
        "0.000000000001",
        true,
        true,
    );
    cfg["route"]["pricing_bound"]["input_usd_per_1m"] = json!("0");
    cfg["route"]["pricing_bound"]["output_usd_per_1m"] = json!("0");
    assert!(SkeinConfig::parse_strict_json(&cfg.to_string()).is_err());
}

#[test]
fn exit_reconcile_refuses_active_writer() {
    let dir = TestDir::new("active-writer");
    let cfg = SkeinConfig::parse_strict_json(
        &capped_config(
            "http://127.0.0.1:1/v1",
            &dir.join("ledger"),
            "1.00",
            true,
            true,
        )
        .to_string(),
    )
    .unwrap();
    let thread = dir.join("thread");
    let _writer = Journal::open(&thread).unwrap();
    let err = skein::engine::reconcile_thread_to_ledger(&cfg, &thread).unwrap_err();
    assert!(err.contains("writer_locked"), "{err}");
    assert!(!dir.join("ledger").exists());
}

#[test]
fn exit_restored_backup_cannot_dispatch_after_original_uncertain_effect() {
    use std::os::unix::process::ExitStatusExt;
    let dir = TestDir::new("restored-uncertain");
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
    });
    let ledger = dir.join("ledger");
    let cfg = write_config(
        &dir.join("config.json"),
        &capped_config(&mock.base_url(), &ledger, "1.00", true, true),
    );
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

    let sum = ledger::inspect_readonly(&ledger).unwrap();
    assert_eq!(sum.ops.len(), 2);
    assert_eq!(
        sum.ops.get("op1").unwrap().state,
        OpLedgerState::InFlightReserved
    );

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
    let sum_after = ledger::inspect_readonly(&ledger).unwrap();
    assert_eq!(sum_after.ops.len(), 2);
    assert_eq!(
        sum_after.ops.get("op1").unwrap().state,
        OpLedgerState::InFlightReserved
    );
}

#[test]
fn exit_overrun_is_durable_breach_preserves_exposure_and_blocks_spend() {
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "ok", "0.000100"))
    });
    let dir = TestDir::new("overrun");
    let ld = dir.join("ledger");
    let cfg_json = json!({
        "route": {
            "base_url": mock.base_url(),
            "model": "mock-model",
            "billing": "metered",
            "timeout_seconds": 10,
            "max_tokens": 10,
            "pricing_bound": {
                "input_usd_per_1m": "0.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 0,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 131072
            }
        },
        "budget": {
            "cap_usd": "0.000020",
            "ledger_dir": ld.display().to_string()
        },
        "authority": {"allow_dispatch": true, "allow_reconcile": true}
    });
    let cfg = SkeinConfig::parse_strict_json(&cfg_json.to_string()).unwrap();
    let out = execute_run(&cfg, "x", "hi", None, skein::engine::CrashStep::None)
        .unwrap_err();
    assert!(out.contains("accounting_breach"), "{out}");
    let sum = ledger::inspect_readonly(&ld).unwrap();
    let rec = sum.ops.get("x").unwrap();
    assert_eq!(rec.state, OpLedgerState::AccountingBreach);
    assert_eq!(rec.settled_picos.unwrap().as_picos(), 100_000_000);
    assert_eq!(rec.reported_picos.unwrap().as_picos(), 100_000_000);
    assert_eq!(sum.accounting_breach_picos.as_picos(), 100_000_000);
    assert_eq!(sum.total_committed_picos.as_picos(), 100_000_000);
    let next = execute_run(&cfg, "y", "hi", None, skein::engine::CrashStep::None)
        .unwrap_err();
    assert!(next.contains("budget_cap_exceeded"), "the breach counts against the cap: {next}");
    assert_eq!(mock.request_count(), 1);
}

#[test]
fn exit_excessive_reported_cost_preserves_actual_exposure() {
    let mock = MockServer::start(|_, _| {
        MockResponse::json(200, chat_json("MockProv", "ok", "0.010000"))
    });
    let dir = TestDir::new("excessive-exposure");
    let ld = dir.join("ledger");
    let cfg_json = json!({
        "route": {
            "base_url": mock.base_url(),
            "model": "mock-model",
            "billing": "metered",
            "timeout_seconds": 10,
            "max_tokens": 10,
            "pricing_bound": {
                "input_usd_per_1m": "0.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 0,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 131072
            }
        },
        "budget": {
            "cap_usd": "0.000020",
            "ledger_dir": ld.display().to_string()
        },
        "authority": {"allow_dispatch": true, "allow_reconcile": true}
    });
    let cfg = SkeinConfig::parse_strict_json(&cfg_json.to_string()).unwrap();
    let err = execute_run(&cfg, "x", "hi", None, skein::engine::CrashStep::None)
        .unwrap_err();
    assert!(err.contains("accounting_breach"), "{err}");
    let sum = ledger::inspect_readonly(&ld).unwrap();
    let rec = sum.ops.get("x").unwrap();
    assert_eq!(rec.state, OpLedgerState::AccountingBreach);
    assert_eq!(rec.reported_picos.unwrap().as_picos(), 10_000_000_000);
    assert_eq!(sum.accounting_breach_picos.as_picos(), 10_000_000_000);
    assert_eq!(mock.request_count(), 1);
}

#[test]
fn exit_live_strict_cap_is_refused_and_prompt_bound_violation_is_breach() {
    let mut live = json!({
        "route": {
            "base_url": "https://openrouter.ai/api/v1",
            "model": "m", "billing": "metered",
            "max_tokens": 10,
            "pricing_bound": {
                "input_usd_per_1m": "1.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 0,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 131072
            }
        },
        "budget": {"cap_usd": "1.00", "ledger_dir": "/tmp/skein-live-unused"}
    });
    for url in [
        "https://openrouter.ai/api/v1",
        "https://127.0.0.1:443@openrouter.ai/api/v1",
        "http://127.0.0.1:8080@evil.example/v1",
        "https://localhost:9@evil.example/v1",
        "http://127.0.0.1:notaport/v1",
    ] {
        live["route"]["base_url"] = json!(url);
        let err = SkeinConfig::parse_strict_json(&live.to_string()).unwrap_err();
        assert!(
            err.contains("strict_budget_unavailable_for_live_route"),
            "{url}: {err}"
        );
    }

    let mock = MockServer::start(|_, _| {
        let mut body = chat_json("MockProv", "ok", "0.000001");
        body["usage"]["prompt_tokens"] = json!(120);
        MockResponse::json(200, body)
    });
    let dir = TestDir::new("transform-bound");
    let ld = dir.join("ledger");
    let cfg_json = json!({
        "route": {
            "base_url": mock.base_url(),
            "model": "mock-model",
            "billing": "metered",
            "timeout_seconds": 10,
            "max_tokens": 10,
            "pricing_bound": {
                "input_usd_per_1m": "0.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 0,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 131072
            }
        },
        "budget": {"cap_usd": "0.000020", "ledger_dir": ld.display().to_string()},
        "authority": {"allow_dispatch": true, "allow_reconcile": true}
    });
    let cfg = SkeinConfig::parse_strict_json(&cfg_json.to_string()).unwrap();
    let err = execute_run(&cfg, "x", "hi", None, skein::engine::CrashStep::None)
        .unwrap_err();
    assert!(err.contains("accounting_breach"), "{err}");
    let sum = ledger::inspect_readonly(&ld).unwrap();
    assert_eq!(
        sum.ops.get("x").unwrap().state,
        OpLedgerState::AccountingBreach
    );
    assert!(mock.request_count() == 1);
}

fn entries_in(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().count()
}

/// Candidate max reservation for the capped test config with prompt `"hi"`:
/// role("user"=4) + content("hi"=2) + 16 = 22 bytes -> 22 + 64 = 86 prompt tokens (1 tok/byte BPE bound).
/// 86 prompt tokens * $1.00/1M + 100 completion tokens * $2.00/1M = 286,000,000 picos,
/// plus 1500 bps safety buffer = 328,900,000 picos (exact).
const EXPECTED_CANDIDATE_PICOS: i128 = 328_900_000;
const CAP_350M: i128 = 350_000_000;
const SETTLED_COST_PICOS: i128 = 100_000_000;

// ---------------------------------------------------------------------------
// 1. B5 exact PicoUsd conservation, ceiling rounding, billing classification.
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

    // Conservative upward ceiling rounding on token cost and candidate max.
    let one_pico = PicoUsd::from_picos(1).unwrap();
    let zero = PicoUsd::ZERO;
    assert_eq!(compute_token_cost_ceil(0, one_pico).unwrap().as_picos(), 0);
    assert_eq!(compute_token_cost_ceil(1, one_pico).unwrap().as_picos(), 1);
    assert_eq!(
        compute_token_cost_ceil(1_000_000, one_pico)
            .unwrap()
            .as_picos(),
        1
    );
    assert_eq!(
        compute_token_cost_ceil(1_000_001, one_pico)
            .unwrap()
            .as_picos(),
        2,
        "must round upward whenever any fractional pico remains"
    );
    assert_eq!(compute_token_cost_ceil(3, one_pico).unwrap().as_picos(), 1);

    assert_eq!(
        compute_candidate_max_picos(0, 0, zero, zero, zero, 0)
            .unwrap()
            .as_picos(),
        0
    );
    // 1 prompt token at 1 pico/1M + 1 completion token at 1 pico/1M = 1 + 1 = 2 picos.
    assert_eq!(
        compute_candidate_max_picos(1, 1, one_pico, one_pico, zero, 0)
            .unwrap()
            .as_picos(),
        2
    );
    // 1 bps buffer over 2 picos: ceil(2 * 10001 / 10000) = 3.
    assert_eq!(
        compute_candidate_max_picos(1, 1, one_pico, one_pico, zero, 1)
            .unwrap()
            .as_picos(),
        3
    );
    // Base 3 picos with 1 bps: ceil(3 * 10001 / 10000) = ceil(3.0003) = 4.
    assert_eq!(
        compute_candidate_max_picos(1, 1, one_pico, one_pico, one_pico, 1)
            .unwrap()
            .as_picos(),
        4
    );
    // Exact multiples must not be spuriously rounded up.
    let fee_10k = PicoUsd::from_picos(10_000).unwrap();
    assert_eq!(
        compute_candidate_max_picos(0, 0, zero, zero, fee_10k, 100)
            .unwrap()
            .as_picos(),
        10_100
    );
    // Non-multiple with buffer must round up: ceil(10001 * 10100 / 10000) = 10102.
    let fee_10001 = PicoUsd::from_picos(10_001).unwrap();
    assert_eq!(
        compute_candidate_max_picos(0, 0, zero, zero, fee_10001, 100)
            .unwrap()
            .as_picos(),
        10_102
    );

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
// 2. B3 real SIGKILL crash matrix across every crash step.
// ---------------------------------------------------------------------------

#[test]
fn test_b3_six_step_real_sigkill_crash_matrix() {
    use std::os::unix::process::ExitStatusExt;

    let assert_sigkill = |res: &CmdResult, step: &str| {
        assert!(
            res.status.code().is_none(),
            "{step}: expected signal termination, code={:?} stderr={}",
            res.status.code(),
            res.stderr
        );
        assert_eq!(res.status.signal(), Some(9), "{step}: expected SIGKILL (9)");
    };

    // The follow-up goes through, the interrupted call stays unknown, and its money stays held.
    let assert_continues = |res: &CmdResult, step: &str, thread: &Path, ledger: &Path, op: &str| {
        assert!(res.status.success(), "{step}: follow-up must continue: {}", res.stderr);
        let (_, open, _) = inspect_thread_clean(thread);
        assert_eq!(open, [op], "{step}");
        if let Some(rec) = ledger::inspect_readonly(ledger).unwrap().ops.get(op) {
            assert_eq!(rec.state, OpLedgerState::InFlightReserved, "{step}");
        }
    };

    let crash_run = |cfg: &Path, thread: &Path, op_id: &str, step: &str| -> CmdResult {
        let cfg_s = cfg.to_str().unwrap();
        let thread_s = thread.to_str().unwrap();
        run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            op_id,
            "--thread",
            thread_s,
            "--crash-step",
            step,
        ])
    };

    // --- Step pair 1->2: after_intent_before_reserve ---
    {
        let root = TestDir::new("crash-intent");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "1.00", true, true),
        );
        let res = crash_run(
            &cfg,
            &thread_dir,
            "op-intent",
            "after_intent_before_reserve",
        );
        assert_sigkill(&res, "after_intent_before_reserve");
        assert_eq!(
            mock.request_count(),
            0,
            "no request before reserve/dispatch"
        );

        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(sum.total_committed_picos, PicoUsd::ZERO);
        assert_eq!(sum.entry_count, 0);
        assert!(sum.ops.is_empty());

        let (_, unresolved, kinds) = inspect_thread_clean(&thread_dir);
        assert_eq!(kinds, ["open", "say", "model_intent"]);
        assert_eq!(unresolved, vec!["op-intent".to_string()]);

        let follow = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-intent-follow",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert_continues(&follow, "after_intent_before_reserve", &thread_dir, &ledger_dir, "op-intent");
        assert_eq!(mock.request_count(), 1, "only the follow-up is sent");
    }

    // --- Step pair 2->3: after_reserve_before_dispatch ---
    {
        let root = TestDir::new("crash-reserve");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "1.00", true, true),
        );
        let res = crash_run(
            &cfg,
            &thread_dir,
            "op-reserve",
            "after_reserve_before_dispatch",
        );
        assert_sigkill(&res, "after_reserve_before_dispatch");
        assert_eq!(mock.request_count(), 0, "mock must see 0 requests");

        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec = sum.ops.get("op-reserve").expect("reserved op present");
        assert_eq!(rec.state, OpLedgerState::InFlightReserved);
        assert_eq!(rec.candidate_max_picos.as_picos(), EXPECTED_CANDIDATE_PICOS);
        assert_eq!(
            sum.in_flight_reserved_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );
        assert_eq!(
            sum.total_committed_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );

        let (_, unresolved, kinds) = inspect_thread_clean(&thread_dir);
        assert_eq!(kinds, ["open", "say", "model_intent"]);
        assert_eq!(unresolved, vec!["op-reserve".to_string()]);

        let follow = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-reserve-follow",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert_continues(&follow, "after_reserve_before_dispatch", &thread_dir, &ledger_dir, "op-reserve");
        assert_eq!(mock.request_count(), 1, "only the follow-up is sent");
    }

    // --- Step pair 3->4: after_dispatch_before_receipt ---
    {
        let root = TestDir::new("crash-dispatch");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "1.00", true, true),
        );
        let res = crash_run(
            &cfg,
            &thread_dir,
            "op-dispatch",
            "after_dispatch_before_receipt",
        );
        assert_sigkill(&res, "after_dispatch_before_receipt");
        assert_eq!(mock.request_count(), 1, "mock must see exactly 1 request");

        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec = sum.ops.get("op-dispatch").expect("reserved op present");
        assert_eq!(rec.state, OpLedgerState::InFlightReserved);
        assert_eq!(rec.candidate_max_picos.as_picos(), EXPECTED_CANDIDATE_PICOS);
        assert_eq!(
            sum.in_flight_reserved_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );

        let (_, unresolved, kinds) = inspect_thread_clean(&thread_dir);
        assert_eq!(kinds, ["open", "say", "model_intent"]);
        assert_eq!(unresolved, vec!["op-dispatch".to_string()]);

        let follow = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-dispatch-follow",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert_continues(&follow, "after_dispatch_before_receipt", &thread_dir, &ledger_dir, "op-dispatch");
        assert_eq!(mock.request_count(), 2, "one follow-up; the lost call is never resent");
    }

    // --- Step pair 4->5/5->6: after_receipt_before_settle + idempotent reconcile ---
    {
        let root = TestDir::new("crash-receipt");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "1.00", true, true),
        );
        let res = crash_run(
            &cfg,
            &thread_dir,
            "op-receipt",
            "after_receipt_before_settle",
        );
        assert_sigkill(&res, "after_receipt_before_settle");
        assert_eq!(mock.request_count(), 1);

        // Durable receipt exists in thread store while ledger is still InFlightReserved.
        let (_, unresolved, kinds) = inspect_thread_clean(&thread_dir);
        assert!(unresolved.is_empty());
        assert_eq!(kinds, ["open", "say", "model_intent", "model_receipt"]);

        let sum_before = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec_before = sum_before.ops.get("op-receipt").unwrap();
        assert_eq!(rec_before.state, OpLedgerState::InFlightReserved);
        assert_eq!(
            sum_before.in_flight_reserved_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );

        // First reconcile settles WITHOUT redispatching and releases verified surplus.
        let rec1 = run_skein(&[
            "ledger",
            "reconcile",
            "--config",
            cfg.to_str().unwrap(),
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(rec1.status.success(), "reconcile failed: {}", rec1.stderr);
        let v1: Value = serde_json::from_str(&rec1.stdout).unwrap();
        assert_eq!(v1["settled_from_receipts"], json!(["op-receipt"]));
        assert_eq!(v1["already_settled_idempotent"], json!([]));
        assert_eq!(v1["uncertain_intents_without_receipt"], json!([]));
        assert_eq!(mock.request_count(), 1, "reconcile must not redispatch");

        let sum_after = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec_after = sum_after.ops.get("op-receipt").unwrap();
        assert_eq!(rec_after.state, OpLedgerState::Settled);
        assert_eq!(
            rec_after.settled_picos,
            Some(PicoUsd::from_picos(SETTLED_COST_PICOS).unwrap())
        );
        assert_eq!(sum_after.in_flight_reserved_picos, PicoUsd::ZERO);
        assert_eq!(sum_after.unsettled_liability_picos, PicoUsd::ZERO);
        assert_eq!(sum_after.settled_picos.as_picos(), SETTLED_COST_PICOS);
        assert_eq!(
            sum_after.total_committed_picos.as_picos(),
            SETTLED_COST_PICOS,
            "verified surplus (candidate_max - settled) must be released"
        );
        let entries_after_first = sum_after.entry_count;
        assert_eq!(entries_after_first, 2, "reserve + settle frames");

        let status = run_skein(&[
            "ledger",
            "status",
            "--ledger",
            ledger_dir.to_str().unwrap(),
            "--cap-usd",
            "1.00",
        ]);
        assert!(
            status.status.success(),
            "ledger status failed: {}",
            status.stderr
        );
        let sv: Value = serde_json::from_str(&status.stdout).unwrap();
        assert_eq!(sv["settled_usd"], json!("0.0001"));
        assert_eq!(sv["in_flight_reserved_usd"], json!("0.00"));
        assert_eq!(sv["unsettled_liability_usd"], json!("0.00"));
        assert_eq!(sv["written_off_liability_usd"], json!("0.00"));
        assert_eq!(sv["total_committed_usd"], json!("0.0001"));
        assert_eq!(sv["remaining_under_cap_usd"], json!("0.9999"));

        // Second reconcile is idempotent.
        let rec2 = run_skein(&[
            "ledger",
            "reconcile",
            "--config",
            cfg.to_str().unwrap(),
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(
            rec2.status.success(),
            "second reconcile failed: {}",
            rec2.stderr
        );
        let v2: Value = serde_json::from_str(&rec2.stdout).unwrap();
        assert_eq!(v2["settled_from_receipts"], json!([]));
        assert_eq!(v2["already_settled_idempotent"], json!(["op-receipt"]));
        assert_eq!(mock.request_count(), 1);

        let sum_final = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(
            sum_final.entry_count, entries_after_first,
            "idempotent reconcile must not append ledger frames"
        );
        assert_eq!(sum_final.settled_picos.as_picos(), SETTLED_COST_PICOS);
    }
}

// ---------------------------------------------------------------------------
// 3. B3 concurrency, backup authority, revocation, write-off, --no-store cap.
// ---------------------------------------------------------------------------

#[test]
fn test_b3_concurrent_cap_enforcement_backup_authority_and_writeoff() {
    // --- Concurrent reservation under a cap that allows only 1 reservation ---
    {
        let root = TestDir::new("concurrent-cap");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", true, true),
        );
        let td1 = root.join("thread1");
        let td2 = root.join("thread2");
        let cfg_s = cfg.to_str().unwrap().to_string();
        let td1_s = td1.to_str().unwrap().to_string();
        let td2_s = td2.to_str().unwrap().to_string();

        let child1 = skein_cmd(&[
            "run",
            "--config",
            &cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-conc-1",
            "--thread",
            &td1_s,
        ])
        .spawn()
        .unwrap();
        let child2 = skein_cmd(&[
            "run",
            "--config",
            &cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-conc-2",
            "--thread",
            &td2_s,
        ])
        .spawn()
        .unwrap();
        let out1 = output_to_result(child1.wait_with_output().unwrap());
        let out2 = output_to_result(child2.wait_with_output().unwrap());

        let successes = [&out1, &out2].iter().filter(|r| r.status.success()).count();
        assert_eq!(successes, 1, "exactly one concurrent run may succeed");
        let failure = if out1.status.success() { &out2 } else { &out1 };
        assert!(
            failure.stderr.contains("budget_cap_exceeded"),
            "loser stderr missing budget_cap_exceeded: {}",
            failure.stderr
        );
        assert_eq!(mock.request_count(), 1, "only the winner dispatched");

        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(sum.ops.len(), 1);
        assert_eq!(sum.settled_picos.as_picos(), SETTLED_COST_PICOS);
        assert_eq!(sum.in_flight_reserved_picos, PicoUsd::ZERO);
        assert!(sum.total_committed_picos.as_picos() <= CAP_350M);
    }

    // --- Restored older thread backup cannot exceed cap or reuse reserved op_id ---
    {
        let root = TestDir::new("backup-authority");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.0005", true, true),
        );
        let thread_a = root.join("thread_a");
        let backup = root.join("backup");
        // Under another home, so that only the shared ledger can notice the copy.
        let thread_b = root.join("other-home/thread_b");
        let cfg_s = cfg.to_str().unwrap();

        // Turn op0 succeeds in thread A (settled $0.0001), then back up A.
        let r0 = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-backup-0",
            "--thread",
            thread_a.to_str().unwrap(),
        ]);
        assert!(r0.status.success(), "op0 failed: {}", r0.stderr);
        assert_eq!(mock.request_count(), 1);
        copy_dir_tree(&thread_a, &backup);

        // Turn op1 succeeds in thread A (settled $0.0002 total, remaining $0.00015).
        let r1 = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-backup-1",
            "--thread",
            thread_a.to_str().unwrap(),
        ]);
        assert!(r1.status.success(), "op1 failed: {}", r1.stderr);
        assert_eq!(mock.request_count(), 2);
        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(sum.settled_picos.as_picos(), 2 * SETTLED_COST_PICOS);

        // Restore the older backup (knows only op0) into thread B.
        copy_dir_tree(&backup, &thread_b);

        // Restored copy is detached from current ledger lineage: refuse even with ample budget.
        let stale = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-backup-stale",
            "--thread",
            thread_b.to_str().unwrap(),
        ]);
        assert!(!stale.status.success(), "stale restored thread must be refused");
        assert!(
            stale.stderr.contains("stale_or_detached_thread"),
            "expected stale_or_detached_thread, got: {}",
            stale.stderr
        );
        assert_eq!(mock.request_count(), 2, "stale copy must not dispatch");

        // Fresh independent thread cannot reuse an already-reserved ledger op_id.
        let thread_c = root.join("thread_c");
        let dup_a = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-backup-1",
            "--thread",
            thread_c.to_str().unwrap(),
        ]);
        assert!(!dup_a.status.success(), "duplicate op_id must be refused");
        assert!(
            dup_a.stderr.contains("duplicate reservation rejected"),
            "expected duplicate reservation error, got: {}",
            dup_a.stderr
        );

        // Current thread still cannot exceed the unchanged cap (remaining $0.00015 < candidate).
        let over_a = run_skein(&[
            "run",
            "--config",
            cfg_s,
            "--prompt",
            "hi",
            "--op-id",
            "op-backup-2",
            "--thread",
            thread_a.to_str().unwrap(),
        ]);
        assert!(!over_a.status.success(), "cap must be enforced");
        assert!(
            over_a.stderr.contains("budget_cap_exceeded"),
            "expected budget_cap_exceeded, got: {}",
            over_a.stderr
        );
        assert_eq!(mock.request_count(), 2, "rejected ops must not dispatch");

        let sum_after = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(sum_after.ops.len(), 2);
        assert_eq!(sum_after.settled_picos.as_picos(), 2 * SETTLED_COST_PICOS);
    }

    // --- Revoked authority: dispatch blocked; inspect/ledger status read-only immutable ---
    {
        let root = TestDir::new("revoked-authority");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let normal_cfg = write_config(
            &root.join("normal.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", true, true),
        );
        let setup = run_skein(&[
            "run",
            "--config",
            normal_cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-auth",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(setup.status.success(), "setup run failed: {}", setup.stderr);
        assert_eq!(mock.request_count(), 1);

        let dispatch_revoked_cfg = write_config(
            &root.join("dispatch_revoked.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", false, true),
        );

        let thread_before = snapshot_dir_tree(&thread_dir).unwrap();
        let ledger_before = snapshot_dir_tree(&ledger_dir).unwrap();

        // Revoked allow_dispatch blocks skein run.
        let blocked = run_skein(&[
            "run",
            "--config",
            dispatch_revoked_cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-blocked",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(!blocked.status.success(), "revoked dispatch must fail");
        assert!(
            blocked.stderr.contains("authority_revoked"),
            "expected authority_revoked, got: {}",
            blocked.stderr
        );
        assert_eq!(mock.request_count(), 1);

        // Read-only inspect and ledger status still succeed.
        let inspect = run_skein(&["inspect", "--thread", thread_dir.to_str().unwrap()]);
        assert!(
            inspect.status.success(),
            "inspect failed: {}",
            inspect.stderr
        );
        let iv: Value = serde_json::from_str(&inspect.stdout).unwrap();
        assert_eq!(iv["status"], json!("clean"));
        assert!(iv["event_count"].as_u64().unwrap() >= 1);
        assert_eq!(iv["unresolved_intents"], json!([]));

        let status = run_skein(&[
            "ledger",
            "status",
            "--ledger",
            ledger_dir.to_str().unwrap(),
            "--cap-usd",
            "0.00035",
        ]);
        assert!(
            status.status.success(),
            "ledger status failed: {}",
            status.stderr
        );
        let sv: Value = serde_json::from_str(&status.stdout).unwrap();
        assert_eq!(sv["settled_usd"], json!("0.0001"));
        assert_eq!(sv["remaining_under_cap_usd"], json!("0.00025"));

        // Byte-for-byte SHA-256 directory immutability after revoked run + read-only ops.
        let thread_after = snapshot_dir_tree(&thread_dir).unwrap();
        let ledger_after = snapshot_dir_tree(&ledger_dir).unwrap();
        assert_eq!(
            thread_before, thread_after,
            "thread directory must be byte-for-byte immutable for revoked/read-only ops"
        );
        assert_eq!(
            ledger_before, ledger_after,
            "ledger directory must be byte-for-byte immutable for revoked/read-only ops"
        );

        // Revoked allow_reconcile blocks ledger reconcile and writeoff.
        let reconcile_revoked_cfg = write_config(
            &root.join("reconcile_revoked.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", true, false),
        );
        let thread_before2 = snapshot_dir_tree(&thread_dir).unwrap();
        let ledger_before2 = snapshot_dir_tree(&ledger_dir).unwrap();

        let rec_blocked = run_skein(&[
            "ledger",
            "reconcile",
            "--config",
            reconcile_revoked_cfg.to_str().unwrap(),
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(!rec_blocked.status.success(), "revoked reconcile must fail");
        assert!(
            rec_blocked.stderr.contains("authority_revoked"),
            "expected authority_revoked for reconcile, got: {}",
            rec_blocked.stderr
        );

        let wo_blocked = run_skein(&[
            "ledger",
            "writeoff",
            "--config",
            reconcile_revoked_cfg.to_str().unwrap(),
            "--op-id",
            "op-auth",
            "--reason",
            "should be blocked",
        ]);
        assert!(!wo_blocked.status.success(), "revoked writeoff must fail");
        assert!(
            wo_blocked.stderr.contains("authority_revoked"),
            "expected authority_revoked for writeoff, got: {}",
            wo_blocked.stderr
        );

        assert_eq!(thread_before2, snapshot_dir_tree(&thread_dir).unwrap());
        assert_eq!(ledger_before2, snapshot_dir_tree(&ledger_dir).unwrap());
    }

    // --- Audited write-off retains liability and restores zero cap headroom ---
    {
        let root = TestDir::new("writeoff");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(500, json!({"error": "upstream exploded"}))
        });
        let ledger_dir = root.join("ledger");
        let thread_dir = root.join("thread");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", true, true),
        );
        let failed = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-writeoff",
            "--thread",
            thread_dir.to_str().unwrap(),
        ]);
        assert!(!failed.status.success(), "HTTP 500 run must fail");
        assert_eq!(mock.request_count(), 1);

        let sum_before = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec_before = sum_before.ops.get("op-writeoff").unwrap();
        assert_eq!(rec_before.state, OpLedgerState::UnsettledLiability);
        assert_eq!(
            sum_before.unsettled_liability_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );
        assert_eq!(
            sum_before.total_committed_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );
        assert_eq!(sum_before.written_off_liability_picos, PicoUsd::ZERO);

        let wo = run_skein(&[
            "ledger",
            "writeoff",
            "--config",
            cfg.to_str().unwrap(),
            "--op-id",
            "op-writeoff",
            "--reason",
            "audited test writeoff",
        ]);
        assert!(wo.status.success(), "writeoff failed: {}", wo.stderr);
        let wv: Value = serde_json::from_str(&wo.stdout).unwrap();
        assert_eq!(wv["status"], json!("written_off_liability_retained"));
        assert_eq!(wv["op_id"], json!("op-writeoff"));

        let sum_after = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec_after = sum_after.ops.get("op-writeoff").unwrap();
        assert_eq!(rec_after.state, OpLedgerState::WrittenOffLiability);
        assert_eq!(
            sum_after.written_off_liability_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS
        );
        assert_eq!(sum_after.unsettled_liability_picos, PicoUsd::ZERO);
        assert_eq!(
            sum_after.total_committed_picos.as_picos(),
            EXPECTED_CANDIDATE_PICOS,
            "write-off must retain total committed liability"
        );

        // Next run under the unchanged cap still fails budget_cap_exceeded.
        let next_thread = root.join("thread_next");
        let next = run_skein(&[
            "run",
            "--config",
            cfg.to_str().unwrap(),
            "--prompt",
            "hi",
            "--op-id",
            "op-after-writeoff",
            "--thread",
            next_thread.to_str().unwrap(),
        ]);
        assert!(!next.status.success(), "write-off must not free capacity");
        assert!(
            next.stderr.contains("budget_cap_exceeded"),
            "expected budget_cap_exceeded, got: {}",
            next.stderr
        );
        assert_eq!(mock.request_count(), 1);
    }

    // --- --no-store still enforces strict cap; zero thread files created ---
    {
        let root = TestDir::new("nostore-cap");
        let mock = MockServer::start(|_, _| {
            MockResponse::json(200, chat_json("MockProv", "ok", "0.0001"))
        });
        let ledger_dir = root.join("ledger");
        let cfg = write_config(
            &root.join("config.json"),
            &capped_config(&mock.base_url(), &ledger_dir, "0.00035", true, true),
        );
        let cwd = root.join("cwd");
        fs::create_dir_all(&cwd).unwrap();

        let first = run_skein_in(
            &[
                "run",
                "--config",
                cfg.to_str().unwrap(),
                "--prompt",
                "hi",
                "--op-id",
                "op-nostore-1",
                "--no-store",
            ],
            Some(&cwd),
        );
        assert!(
            first.status.success(),
            "first --no-store failed: {}",
            first.stderr
        );
        assert_eq!(mock.request_count(), 1);
        assert_eq!(
            entries_in(&cwd),
            0,
            "--no-store must create zero files in cwd"
        );

        let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
        let rec = sum
            .ops
            .get("op-nostore-1")
            .expect("ledger reservation recorded");
        assert_eq!(rec.state, OpLedgerState::Settled);
        assert_eq!(rec.thread_ref, "stateless_no_store");
        assert_eq!(sum.settled_picos.as_picos(), SETTLED_COST_PICOS);

        // Second --no-store run still hits the strict cap.
        let second = run_skein_in(
            &[
                "run",
                "--config",
                cfg.to_str().unwrap(),
                "--prompt",
                "hi",
                "--op-id",
                "op-nostore-2",
                "--no-store",
            ],
            Some(&cwd),
        );
        assert!(
            !second.status.success(),
            "second --no-store must be cap-blocked"
        );
        assert!(
            second.stderr.contains("budget_cap_exceeded"),
            "expected budget_cap_exceeded, got: {}",
            second.stderr
        );
        assert_eq!(mock.request_count(), 1, "cap-blocked run must not dispatch");
        assert_eq!(entries_in(&cwd), 0, "still zero thread files created");
        let sum_after = ledger::inspect_readonly(&ledger_dir).unwrap();
        assert_eq!(sum_after.ops.len(), 1);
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

        // Unpriced strict-cap route (no pricing_bound).
        let unpriced = format!(
            r#"{{"route":{route_ok},"budget":{{"cap_usd":"1.00","ledger_dir":"/tmp/skein-ledger-unused"}}}}"#
        );
        let err = SkeinConfig::parse_strict_json(&unpriced).unwrap_err();
        assert!(
            err.contains("pricing_bound"),
            "expected unpriced route rejection, got: {err}"
        );

        // Unbounded strict-cap route (pricing_bound present but max_tokens missing).
        let unbounded_route = r#"{"base_url":"http://127.0.0.1:9/v1","model":"m","billing":"metered","pricing_bound":{"input_usd_per_1m":"1.00","output_usd_per_1m":"2.00","prompt_transform_overhead_bps":0}}"#;
        let unbounded = format!(
            r#"{{"route":{unbounded_route},"budget":{{"cap_usd":"1.00","ledger_dir":"/tmp/skein-ledger-unused"}}}}"#
        );
        let err = SkeinConfig::parse_strict_json(&unbounded).unwrap_err();
        assert!(
            err.contains("max_tokens"),
            "expected unbounded route rejection, got: {err}"
        );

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
    let ledger = root.join("ledger");
    let unpriced = format!(
        r#"{{"route":{route_ok},"budget":{{"cap_usd":"1.00","ledger_dir":"{}"}}}}"#,
        ledger.display()
    );
    assert!(
        SkeinConfig::parse_strict_json(&unpriced).is_err(),
        "strict cap requires pricing_bound"
    );

    let cfg = write_config(
        &root.join("config.json"),
        &json!({
            "route": {
                "base_url": "http://127.0.0.1:9/v1",
                "model": "mock-model",
                "billing": "local",
                "timeout_seconds": 10
            },
            "authority": {"allow_dispatch": false, "allow_reconcile": true}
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
