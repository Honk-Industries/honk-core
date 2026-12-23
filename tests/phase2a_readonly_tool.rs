//! Phase 2A executable acceptance tests & Phase 1 queued defect regressions.
//!
//! Strictly offline ($0.00 live spend, loopback mock HTTP only). Exercises the real
//! compiled `skein` binary (`CARGO_BIN_EXE_skein`) and macOS Seatbelt OS confinement.

use skein::config::{ExecutionBackendKind, SkeinConfig, PolicyAction, PolicyConfig};
#[cfg(target_os = "macos")]
use skein::durability::{sha256_hex, snapshot_dir_tree};
use skein::ledger::{self, OpLedgerState};
use skein::policy::{evaluate_read_policy, PolicyDecision};
#[cfg(target_os = "macos")]
use skein::sandbox::{spawn_confined_seatbelt, SEATBELT_READ_PROFILE};
use skein::sandbox::{
    capability_matrix, ensure_backend_supported, resolve_home_params_with_env,
    run_confined_read_worker,
};
use skein::frame::Tail;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Journal, Outcome, Record, Thread};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(target_os = "macos")]
use std::os::unix::io::IntoRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(target_os = "macos")]
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
            "skein-p2a-{name}-{}-{n}-{nanos}",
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
        // Restore writable permissions on any chmod'd subdirs so cleanup succeeds.
        fn make_writable(p: &Path) {
            if let Ok(meta) = fs::symlink_metadata(p) {
                if meta.file_type().is_dir() {
                    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
                    if let Ok(rd) = fs::read_dir(p) {
                        for entry in rd.flatten() {
                            make_writable(&entry.path());
                        }
                    }
                } else if meta.file_type().is_file() {
                    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o644));
                }
            }
        }
        make_writable(&self.path);
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Debug)]
struct MockRequest {
    body: Vec<u8>,
}

#[allow(dead_code)]
enum MockAction {
    Json(u16, Value),
    DropConnection,
    DelayThenJson(Duration, u16, Value),
}

struct MockServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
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
    let mut content_len = 0usize;
    for line in head.split("\r\n").skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let body_start = header_end + 4;
    while buf.len() < body_start + content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[body_start..(body_start + content_len).min(buf.len())].to_vec();
    Some(MockRequest { body })
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(usize, &MockRequest) -> MockAction + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let reqs_c = Arc::clone(&requests);
        let shut_c = Arc::clone(&shutdown);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            let mut idx = 0usize;
            while !shut_c.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let Some(req) = read_http_request(&mut stream) else {
                            continue;
                        };
                        idx += 1;
                        reqs_c.lock().unwrap().push(req.clone());
                        let action = handler(idx, &req);
                        match action {
                            MockAction::DropConnection => {
                                drop(stream);
                            }
                            MockAction::Json(status, val) => {
                                let body = serde_json::to_vec(&val).unwrap();
                                let resp = format!(
                                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(resp.as_bytes());
                                let _ = stream.write_all(&body);
                                let _ = stream.flush();
                            }
                            MockAction::DelayThenJson(delay, status, val) => {
                                thread::sleep(delay);
                                let body = serde_json::to_vec(&val).unwrap();
                                let resp = format!(
                                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(resp.as_bytes());
                                let _ = stream.write_all(&body);
                                let _ = stream.flush();
                            }
                        }
                    }
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    fn captured_requests(&self) -> Vec<MockRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn skein_bin() -> &'static str {
    env!("CARGO_BIN_EXE_skein")
}

/// The folder that holds the thread stands in for the operator's home, so that no test touches the
/// real one.
fn home_of(args: &[&str]) -> PathBuf {
    let thread = args.iter().position(|a| *a == "--thread").map(|i| Path::new(args[i + 1]));
    thread.and_then(Path::parent).map_or_else(std::env::temp_dir, Path::to_path_buf)
}

fn run_skein(args: &[&str]) -> Output {
    Command::new(skein_bin())
        .args(args)
        .env("HOME", home_of(args))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn read_thread(dir: &Path) -> Thread {
    let (t, tail) = journal::read(dir).unwrap();
    assert_eq!(tail, Tail::Clean);
    t
}

fn write_cfg(dir: &TestDir, name: &str, val: Value) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, serde_json::to_string_pretty(&val).unwrap()).unwrap();
    p
}

#[allow(dead_code)]
fn tool_call_resp(call_id: &str, name: &str, args_json: &str, cost: &str) -> Value {
    json!({
        "id": "gen-tool-1",
        "provider": "MockLocal",
        "model": "mock/local-2a",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": call_id,
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": args_json
                    }
                }]
            }
        }],
        "usage": {
            "prompt_tokens": 20,
            "completion_tokens": 10,
            "cost": cost
        }
    })
}

fn final_text_resp(text: &str, cost: &str) -> Value {
    json!({
        "id": "gen-final-2",
        "provider": "MockLocal",
        "model": "mock/local-2a",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": text
            }
        }],
        "usage": {
            "prompt_tokens": 40,
            "completion_tokens": 12,
            "cost": cost
        }
    })
}

fn base_p2a_config(base_url: &str, ws: &Path, ledger_dir: Option<&Path>) -> Value {
    let mut cfg = json!({
        "route": {
            "base_url": base_url,
            "model": "mock/local-2a",
            "expected_response_provider": "MockLocal",
            "billing": "metered",
            "max_tokens": 128,
            "pricing_bound": {
                "input_usd_per_1m": "1.00",
                "output_usd_per_1m": "2.00",
                "per_request_usd": "0.00",
                "safety_buffer_bps": 1500,
                "prompt_transform_overhead_bps": 0,
                "max_prompt_tokens": 32768
            }
        },
        "tools": {
            "read": {
                "enabled": true,
                "max_file_bytes": 4096,
                "max_output_bytes": 1024
            }
        },
        "policy": {
            "default_action": "deny",
            "read_allow": [ws.to_str().unwrap()],
            "read_ask": [],
            "read_deny": [],
            "hard_deny": []
        },
        "execution": {
            "backend": "seatbelt",
            "tool_timeout_seconds": 10
        },
        "limits": {
            "max_requests": 2,
            "max_tool_calls": 1,
            "max_wall_seconds": 30
        }
    });
    if let Some(ld) = ledger_dir {
        cfg["budget"] = json!({
            "cap_usd": "0.10",
            "ledger_dir": ld.to_str().unwrap()
        });
    }
    cfg
}

// ---------------------------------------------------------------------------
// 1. Phase 1 Queued Defect Fixes (HANDOFF.md §3 #5)
// ---------------------------------------------------------------------------

#[test]
fn p1_defect_post_dispatch_transport_error_persisted_and_unsettled_failure_surfaced() {
    let dir = TestDir::new("p1-transport-defect");
    let thread_dir = dir.join("thread");
    let ledger_dir = dir.join("ledger");

    // Pre-intent refusal stays completely side-effect-free (zero thread files created).
    let revoked_cfg = write_cfg(
        &dir,
        "revoked.json",
        json!({
            "route": {
                "base_url": "http://127.0.0.1:1/v1",
                "model": "mock/local", "billing": "metered"
            },
            "authority": { "allow_dispatch": false }
        }),
    );
    let rev_out = run_skein(&[
        "run",
        "--config",
        revoked_cfg.to_str().unwrap(),
        "--prompt",
        "hello",
        "--op-id",
        "op-revoked",
        "--thread",
        thread_dir.to_str().unwrap(),
    ]);
    assert!(!rev_out.status.success());
    assert!(
        !thread_dir.exists(),
        "pre-intent refusal must not create thread files"
    );

    // Part A: a lost connection is recorded as a receipt with an unknown cost. The ledger keeps
    // the liability, and the thread can go on.
    let srv = MockServer::start(|_, _| MockAction::DropConnection);
    let cfg_path = write_cfg(
        &dir,
        "drop.json",
        json!({
            "route": {
                "base_url": srv.base_url(),
                "model": "mock/local", "billing": "metered",
                "max_tokens": 64,
                "pricing_bound": {
                    "input_usd_per_1m": "1.00",
                    "output_usd_per_1m": "2.00",
                    "prompt_transform_overhead_bps": 0
                }
            },
            "budget": {
                "cap_usd": "0.10",
                "ledger_dir": ledger_dir.to_str().unwrap()
            }
        }),
    );
    let out = run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "drop me",
        "--op-id",
        "op-drop-1",
        "--thread",
        thread_dir.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("http_transport_error"), "stderr={stderr}");

    let t = read_thread(&thread_dir);
    assert!(t.open_effects().is_empty());
    match t.records.last() {
        Some(Record::Receipt { id, outcome: Outcome::Model(m), .. }) => {
            assert_eq!(id, "op-drop-1");
            assert_eq!(m.status, ReplyStatus::NoReply);
            assert!(m.error.as_deref().unwrap().contains("http_transport_error"));
        }
        other => panic!("expected the transport error as a receipt, got {other:?}"),
    }

    let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
    assert_eq!(
        sum.ops["op-drop-1"].state,
        OpLedgerState::UnsettledLiability
    );

    // The operator may send again. Skein never does so by itself.
    assert_eq!(srv.captured_requests().len(), 1);
    let cont = run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "continue?",
        "--op-id",
        "op-drop-2",
        "--thread",
        thread_dir.to_str().unwrap(),
    ]);
    assert!(!cont.status.success());
    assert!(
        String::from_utf8_lossy(&cont.stderr).contains("http_transport_error"),
        "stderr={}",
        String::from_utf8_lossy(&cont.stderr)
    );
    assert_eq!(srv.captured_requests().len(), 2, "the second message was really sent");

    // Part B: Defect #1 (mark_unsettled write error surfaced on stderr, never swallowed).
    let thread_dir_ro = dir.join("thread-ro");
    let ledger_dir_ro = dir.join("ledger-ro");
    let ledger_for_cb = ledger_dir_ro.clone();
    let srv_ro = MockServer::start(move |_, _| {
        // After reserve_atomic succeeded and HTTP POST arrived, make ledger_dir + files read-only
        // so ledger::mark_unsettled MUST fail on write.
        let _ = fs::set_permissions(
            ledger_for_cb.join("ledger.lock"),
            fs::Permissions::from_mode(0o444),
        );
        let _ = fs::set_permissions(
            ledger_for_cb.join("ledger.hlog"),
            fs::Permissions::from_mode(0o444),
        );
        let _ = fs::set_permissions(&ledger_for_cb, fs::Permissions::from_mode(0o555));
        MockAction::DropConnection
    });
    let cfg_ro = write_cfg(
        &dir,
        "drop-ro.json",
        json!({
            "route": {
                "base_url": srv_ro.base_url(),
                "model": "mock/local", "billing": "metered",
                "max_tokens": 64,
                "pricing_bound": {
                    "input_usd_per_1m": "1.00",
                    "output_usd_per_1m": "2.00",
                    "prompt_transform_overhead_bps": 0
                }
            },
            "budget": {
                "cap_usd": "0.10",
                "ledger_dir": ledger_dir_ro.to_str().unwrap()
            }
        }),
    );
    let ro_out = run_skein(&[
        "run",
        "--config",
        cfg_ro.to_str().unwrap(),
        "--prompt",
        "drop with ro ledger",
        "--op-id",
        "op-ro-1",
        "--thread",
        thread_dir_ro.to_str().unwrap(),
    ]);
    assert!(!ro_out.status.success());
    let ro_stderr = String::from_utf8_lossy(&ro_out.stderr);
    assert!(
        ro_stderr.contains("http_transport_error")
            && ro_stderr.contains("failed to mark unsettled liability in ledger"),
        "expected both transport error and mark_unsettled persistence failure on stderr, got: {ro_stderr}"
    );
}

#[test]
fn p1_defect_cap_rejection_receipt_write_error_surfaced() {
    let dir = TestDir::new("p1-cap-receipt-defect");
    let thread_dir = dir.join("thread");
    let ledger_dir = dir.join("ledger");

    // Tiny cap ($0.00001) so reserve_atomic fails BEFORE HTTP dispatch.
    let cfg_path = write_cfg(
        &dir,
        "tiny-cap.json",
        json!({
            "route": {
                "base_url": "http://127.0.0.1:1/v1",
                "model": "mock/local", "billing": "metered",
                "max_tokens": 1000,
                "pricing_bound": {
                    "input_usd_per_1m": "10.00",
                    "output_usd_per_1m": "10.00",
                    "prompt_transform_overhead_bps": 0
                }
            },
            "budget": {
                "cap_usd": "0.00001",
                "ledger_dir": ledger_dir.to_str().unwrap()
            }
        }),
    );

    // Find where the receipt starts in an unrestricted run, then allow the file to grow just past
    // that point. Writing the receipt must fail (EFBIG) and the failure must reach stderr.
    let probe = dir.join("probe");
    run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "short",
        "--op-id",
        "op-fsize-cap",
        "--thread",
        probe.to_str().unwrap(),
    ]);
    let log = fs::read(probe.join("journal.hlog")).unwrap();
    let limit = log.windows(8).position(|w| w == b"HJNL2 4 ").unwrap() as u64 + 20;
    let mut cmd = Command::new(skein_bin());
    cmd.env("HOME", probe.parent().unwrap());
    cmd.args([
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "short",
        "--op-id",
        "op-fsize-cap",
        "--thread",
        thread_dir.to_str().unwrap(),
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(move || {
            // Ignore SIGXFSZ so write() returns EFBIG instead of terminating process with signal.
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let rl = libc::rlimit {
                rlim_cur: limit,
                rlim_max: limit,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &rl) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let out = cmd.output().unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("budget_cap_exceeded")
            && stderr.contains("failed to persist cap-rejection receipt"),
        "expected cap error AND receipt persistence error on stderr, got: {stderr}"
    );
}

#[test]
fn p1_receipt_write_failure_keeps_the_reservation_held() {
    let dir = TestDir::new("receipt-write-failure");
    let srv = MockServer::start(|_, _| MockAction::Json(200, final_text_resp("ok", "0.00005")));
    let run = |name: &str, limit: Option<u64>| {
        let ledger_dir = dir.join(&format!("ledger-{name}"));
        let cfg = write_cfg(
            &dir,
            &format!("{name}.json"),
            json!({
                "route": {"base_url": srv.base_url(), "model": "mock/local-2a", "billing": "metered", "max_tokens": 64,
                    "pricing_bound": {"input_usd_per_1m": "1.00", "output_usd_per_1m": "2.00",
                        "prompt_transform_overhead_bps": 0}},
                "budget": {"cap_usd": "0.10", "ledger_dir": ledger_dir}
            }),
        );
        let mut cmd = Command::new(skein_bin());
        cmd.args(["run", "--prompt", "short", "--op-id", "op", "--config"]).arg(cfg);
        cmd.arg("--thread").arg(dir.join(&format!("thread-{name}")));
        cmd.env("HOME", &dir.path);
        if let Some(n) = limit {
            unsafe {
                cmd.pre_exec(move || {
                    libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
                    let rl = libc::rlimit { rlim_cur: n, rlim_max: n };
                    match libc::setrlimit(libc::RLIMIT_FSIZE, &rl) {
                        0 => Ok(()),
                        _ => Err(std::io::Error::last_os_error()),
                    }
                });
            }
        }
        (cmd.output().unwrap(), ledger::inspect_readonly(&ledger_dir).unwrap())
    };
    let (ok, _) = run("whole", None);
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let log = fs::read(dir.join("thread-whole").join("journal.hlog")).unwrap();
    let receipt_at = log.windows(8).position(|w| w == b"HJNL2 4 ").unwrap() as u64;

    let (failed, sum) = run("short", Some(receipt_at + 20));
    assert!(!failed.status.success());
    let stderr = String::from_utf8_lossy(&failed.stderr).into_owned();
    assert!(stderr.contains("failed to persist receipt"), "{stderr}");
    assert_eq!(sum.ops["op"].state, OpLedgerState::InFlightReserved);
    assert_eq!(sum.settled_picos.as_picos(), 0);
}

// ---------------------------------------------------------------------------
// 2. Phase 2A End-to-End Confined Read-Only Tool Round Trip & Accounting
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn p2a_confined_readonly_tool_round_trip_end_to_end_and_accounting() {
    let dir = TestDir::new("e2e-roundtrip");
    let ws = dir.join("workspace");
    fs::create_dir_all(&ws).unwrap();
    let sample_file = ws.join("notes.txt");
    let sample_content = "skein-phase2a-canary: line 1\nline 2 verified\n";
    fs::write(&sample_file, sample_content).unwrap();

    let thread_dir = dir.join("thread");
    let ledger_dir = dir.join("ledger");
    let sample_path_str = sample_file.to_str().unwrap().to_string();
    let expected_sha = sha256_hex(sample_content.as_bytes());

    let srv = MockServer::start(move |idx, req| match idx {
        1 => {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let tools = body["tools"].as_array().expect("tools schema present");
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0]["function"]["name"], "read");
            let args = json!({"path": sample_path_str}).to_string();
            MockAction::Json(200, tool_call_resp("call-read-1", "read", &args, "0.00010"))
        }
        2 => {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let msgs = body["messages"].as_array().unwrap();
            let tool_msg = msgs
                .iter()
                .find(|m| m["role"] == "tool")
                .expect("tool result message must be sent to Request 2");
            assert_eq!(tool_msg["tool_call_id"], "call-read-1");
            assert_eq!(tool_msg["name"], "read");
            let tool_payload: Value =
                serde_json::from_str(tool_msg["content"].as_str().unwrap()).unwrap();
            assert_eq!(tool_payload["content"], sample_content);
            assert_eq!(tool_payload["truncated"], false);
            assert_eq!(tool_payload["content_sha256"], expected_sha);
            MockAction::Json(
                200,
                final_text_resp("Verified notes.txt: skein-phase2a-canary", "0.00015"),
            )
        }
        3 => MockAction::Json(200, final_text_resp("Turn 2 direct answer", "0.00005")),
        _ => panic!("unexpected HTTP request #{idx}"),
    });

    let cfg_path = write_cfg(
        &dir,
        "p2a.json",
        base_p2a_config(&srv.base_url(), &ws, Some(&ledger_dir)),
    );
    let out = run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "Read notes.txt and summarize",
        "--op-id",
        "op-p2a-1",
        "--thread",
        thread_dir.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "skein run failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let outcome: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        outcome["assistant_text"],
        "Verified notes.txt: skein-phase2a-canary"
    );
    assert_eq!(outcome["requests_executed"], 2);
    assert_eq!(outcome["total_billing_settled_picos"], 250_000_000u64);
    let tool_execs = outcome["tool_executions"].as_array().unwrap();
    assert_eq!(tool_execs.len(), 1);
    assert_eq!(tool_execs[0]["tool_name"], "read");
    assert_eq!(tool_execs[0]["policy_decision"], "allow");
    assert_eq!(tool_execs[0]["backend"], "seatbelt");
    assert_eq!(tool_execs[0]["bytes_read"], sample_content.len() as u64);
    assert_eq!(tool_execs[0]["truncated"], false);
    assert_eq!(srv.captured_requests().len(), 2);

    // Verify durable thread sequence and read-only inspect immutability (I-8, I-11).
    let pre_snap = snapshot_dir_tree(&thread_dir).unwrap();
    let insp = run_skein(&["inspect", "--thread", thread_dir.to_str().unwrap()]);
    assert!(insp.status.success());
    let post_snap = snapshot_dir_tree(&thread_dir).unwrap();
    assert_eq!(pre_snap, post_snap, "inspect must not mutate thread dir");
    let insp_json: Value = serde_json::from_slice(&insp.stdout).unwrap();
    assert_eq!(insp_json["status"], "clean");
    assert_eq!(insp_json["unresolved_intents"], json!([]));
    assert_eq!(insp_json["event_count"], 8);

    // Verify exact ledger settlement across both requests (0.00010 + 0.00015 = 0.00025 USD).
    let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
    assert_eq!(sum.settled_picos.as_picos(), 250_000_000);
    assert_eq!(sum.in_flight_reserved_picos.as_picos(), 0);
    assert_eq!(sum.unsettled_liability_picos.as_picos(), 0);

    // Snapshot a backup BEFORE turn 2, run turn 2, then verify backup fails closed (I-10).
    let backup_dir = dir.join("thread-backup");
    fs::create_dir_all(&backup_dir).unwrap();
    fs::copy(
        thread_dir.join("journal.hlog"),
        backup_dir.join("journal.hlog"),
    )
    .unwrap();

    let out2 = run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "Follow up",
        "--op-id",
        "op-p2a-2",
        "--thread",
        thread_dir.to_str().unwrap(),
    ]);
    assert!(out2.status.success());

    let stale = run_skein(&[
        "run",
        "--config",
        cfg_path.to_str().unwrap(),
        "--prompt",
        "Stale backup attempt",
        "--op-id",
        "op-p2a-stale",
        "--thread",
        backup_dir.to_str().unwrap(),
    ]);
    assert!(!stale.status.success());
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("skein fork"),
        "stderr={}",
        String::from_utf8_lossy(&stale.stderr)
    );
}

// ---------------------------------------------------------------------------
// 3. Blank / Disabled Tools (I-1, I-2) & Fail-Closed Config / Backends (I-4, I-13)
// ---------------------------------------------------------------------------

#[test]
fn p2a_blank_disabled_tools_and_fail_closed_backends() {
    let dir = TestDir::new("disabled-and-backends");
    let ws = dir.join("ws");
    fs::create_dir_all(&ws).unwrap();

    // Explicit per-backend capability matrices (ADR-0006, I-13).
    #[cfg(target_os = "macos")]
    assert!(capability_matrix(ExecutionBackendKind::Seatbelt).supported_on_host);
    #[cfg(not(target_os = "macos"))]
    {
        assert!(!capability_matrix(ExecutionBackendKind::Seatbelt).supported_on_host);
        assert!(ensure_backend_supported(ExecutionBackendKind::Seatbelt)
            .unwrap_err()
            .contains("unsupported_confinement_backend"));
    }
    assert!(!capability_matrix(ExecutionBackendKind::Capsicum).supported_on_host);
    assert!(!capability_matrix(ExecutionBackendKind::Landlock).supported_on_host);
    assert!(!capability_matrix(ExecutionBackendKind::Disabled).supported_on_host);
    assert!(ensure_backend_supported(ExecutionBackendKind::Capsicum)
        .unwrap_err()
        .contains("unsupported_confinement_backend"));
    assert!(ensure_backend_supported(ExecutionBackendKind::Landlock)
        .unwrap_err()
        .contains("unsupported_confinement_backend"));
    assert!(ensure_backend_supported(ExecutionBackendKind::Disabled)
        .unwrap_err()
        .contains("confinement_disabled_fail_closed"));

    // Tools explicitly disabled (tools.read.enabled = false): 1 request, zero `tools` key on wire (I-1, I-2).
    let srv = MockServer::start(|_, req| {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        assert!(
            body.get("tools").is_none(),
            "disabled tools must emit zero tools schema on wire"
        );
        MockAction::Json(200, final_text_resp("blank-ok", "0.00001"))
    });
    let off_cfg = write_cfg(
        &dir,
        "tools-off.json",
        json!({
            "route": {
                "base_url": srv.base_url(),
                "model": "mock/local-2a",
                "billing": "local"
            },
            "tools": {
                "read": { "enabled": false }
            }
        }),
    );
    let off_out = run_skein(&[
        "run",
        "--config",
        off_cfg.to_str().unwrap(),
        "--prompt",
        "hi",
        "--no-store",
    ]);
    assert!(off_out.status.success());
    assert_eq!(srv.captured_requests().len(), 1);

    // All fail-closed config cases (zero HTTP requests sent).
    let bad_configs: Vec<(&str, Value, &str)> = vec![
        (
            "missing_policy",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "execution": { "backend": "seatbelt" }
            }),
            "tools_require_explicit_policy",
        ),
        (
            "missing_execution",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": [ws.to_str().unwrap()] }
            }),
            "tools_require_explicit_execution_backend",
        ),
        (
            "disabled_confinement",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": [ws.to_str().unwrap()] },
                "execution": { "backend": "disabled" }
            }),
            "confinement_disabled_fail_closed",
        ),
        (
            "capsicum_unsupported",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": [ws.to_str().unwrap()] },
                "execution": { "backend": "capsicum" }
            }),
            "unsupported_confinement_backend",
        ),
        (
            "landlock_unsupported",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": [ws.to_str().unwrap()] },
                "execution": { "backend": "landlock" }
            }),
            "unsupported_confinement_backend",
        ),
        (
            "default_allow_rejected",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "default_action": "allow", "read_allow": [ws.to_str().unwrap()] },
                "execution": { "backend": "seatbelt" }
            }),
            "invalid_policy",
        ),
        (
            "relative_allow_rejected",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": ["relative/dir"] },
                "execution": { "backend": "seatbelt" }
            }),
            "invalid_policy",
        ),
        (
            "unknown_tool_exec_rejected",
            json!({
                "route": { "base_url": srv.base_url(), "model": "m", "billing": "metered" },
                "tools": { "exec": { "enabled": true } }
            }),
            "invalid config schema",
        ),
    ];

    for (name, val, expected_err) in bad_configs {
        let raw = serde_json::to_string(&val).unwrap();
        let err = SkeinConfig::parse_strict_json(&raw)
            .expect_err(&format!("case {name} must fail closed"));
        assert!(
            err.contains(expected_err),
            "case {name}: expected {expected_err:?}, got {err:?}"
        );
    }

    // Real binary `skein run` must also refuse unsupported/disabled confinement backends
    // before making any HTTP call or creating any thread directory (I-4, I-13).
    let unsupported_cli_backends: &[(&str, &str)] = &[
        ("capsicum", "unsupported_confinement_backend"),
        ("landlock", "unsupported_confinement_backend"),
        ("disabled", "confinement_disabled_fail_closed"),
        #[cfg(not(target_os = "macos"))]
        ("seatbelt", "unsupported_confinement_backend"),
    ];

    for &(backend_name, expected_err) in unsupported_cli_backends {
        let cfg_file = write_cfg(
            &dir,
            &format!("unsupported-{backend_name}.json"),
            json!({
                "route": {
                    "base_url": srv.base_url(),
                    "model": "mock/local-2a",
                    "billing": "local"
                },
                "tools": { "read": { "enabled": true } },
                "policy": { "read_allow": [ws.to_str().unwrap()] },
                "execution": { "backend": backend_name }
            }),
        );
        let td = dir.join(&format!("thread-unsupported-{backend_name}"));
        let out = run_skein(&[
            "run",
            "--config",
            cfg_file.to_str().unwrap(),
            "--prompt",
            "must refuse",
            "--op-id",
            &format!("op-unsupported-{backend_name}"),
            "--thread",
            td.to_str().unwrap(),
        ]);
        assert!(
            !out.status.success(),
            "backend {backend_name} must refuse execution on {}",
            std::env::consts::OS
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_err),
            "backend {backend_name}: expected {expected_err:?}, got stderr={stderr:?}"
        );
        assert!(
            !td.exists(),
            "refused backend {backend_name} must not create thread files"
        );
    }

    assert_eq!(
        srv.captured_requests().len(),
        1,
        "fail-closed configs must not make HTTP calls"
    );
}

// ---------------------------------------------------------------------------
// 4. Policy, Traversal, Symlink, Non-Regular, Tool-Args, and File/Output Bounds
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn p2a_policy_traversal_symlink_nonregular_and_size_output_bounds() {
    let dir = TestDir::new("policy-and-bounds");
    let ws = dir.join("ws");
    fs::create_dir_all(ws.join("sub")).unwrap();
    let outside = dir.join("outside.txt");
    fs::write(&outside, "outside-secret").unwrap();

    // Files inside ws for testing every policy branch & bound:
    let env_file = ws.join(".env");
    fs::write(&env_file, "SECRET=1").unwrap();
    let hard_denied = ws.join("hard_blocked.txt");
    fs::write(&hard_denied, "hard-secret").unwrap();
    let denied_glob = ws.join("creds.secret");
    fs::write(&denied_glob, "glob-secret").unwrap();
    let ask_file = ws.join("needs_approval.txt");
    fs::write(&ask_file, "needs-human").unwrap();
    let big_file = ws.join("too_big.txt");
    fs::write(&big_file, "x".repeat(5000)).unwrap();
    let trunc_file = ws.join("trunc_utf8.txt");
    // 1020 ASCII + 3-byte euro signs so truncation hits mid-codepoint cleanly.
    let mut utf8_data = "a".repeat(1022);
    utf8_data.push_str("€€€€");
    fs::write(&trunc_file, &utf8_data).unwrap();
    let bin_file = ws.join("binary.dat");
    fs::write(&bin_file, [0xffu8, 0xfe, 0x00, 0x80]).unwrap();

    // Symlink escape target + intra-root symlink directory + FIFO.
    let symlink_escape = ws.join("escape_link.txt");
    std::os::unix::fs::symlink(&outside, &symlink_escape).unwrap();
    let dir_link = ws.join("dir_link");
    std::os::unix::fs::symlink(&dir.path, &dir_link).unwrap();
    let fifo_path = ws.join("pipe.fifo");
    let c_fifo = std::ffi::CString::new(fifo_path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);

    let traversal_path = format!("{}/../outside.txt", ws.to_str().unwrap());
    let canon_hard_denied = fs::canonicalize(&hard_denied).unwrap();

    // Helper running one single tool-call scenario via real `skein run`.
    let run_case = |case_name: &str, tool_name: &str, args_json: &str| -> (Output, Vec<MockRequest>) {
        let cname = case_name.to_string();
        let tname = tool_name.to_string();
        let ajson = args_json.to_string();
        let srv = MockServer::start(move |idx, _| match idx {
            1 => MockAction::Json(200, tool_call_resp("c1", &tname, &ajson, "0.00005")),
            2 => MockAction::Json(200, final_text_resp("done-after-trunc", "0.00005")),
            _ => panic!("unexpected req #{idx} in {cname}"),
        });
        let mut cfg_val = base_p2a_config(&srv.base_url(), &ws, None);
        cfg_val["policy"]["hard_deny"] = json!([hard_denied.to_str().unwrap()]);
        cfg_val["policy"]["read_deny"] = json!(["*.secret"]);
        cfg_val["policy"]["read_ask"] = json!([ask_file.to_str().unwrap()]);
        let cfg_path = write_cfg(&dir, &format!("cfg-{case_name}.json"), cfg_val);
        let td = dir.join(&format!("thread-{case_name}"));
        let out = run_skein(&[
            "run",
            "--config",
            cfg_path.to_str().unwrap(),
            "--prompt",
            "try read",
            "--op-id",
            &format!("op-{case_name}"),
            "--thread",
            td.to_str().unwrap(),
        ]);
        (out, srv.captured_requests())
    };

    // Denied/refused cases:
    let cases: Vec<(&str, &str, String, &str)> = vec![
        (
            "builtin_env_hard_deny",
            "read",
            json!({"path": env_file.to_str().unwrap()}).to_string(),
            "policy_hard_denied",
        ),
        (
            "config_hard_deny_via_canon_alias",
            "read",
            json!({"path": canon_hard_denied.to_str().unwrap()}).to_string(),
            "policy_hard_denied",
        ),
        (
            "glob_read_deny",
            "read",
            json!({"path": denied_glob.to_str().unwrap()}).to_string(),
            "policy_denied",
        ),
        (
            "ask_fails_closed_noninteractive",
            "read",
            json!({"path": ask_file.to_str().unwrap()}).to_string(),
            "approval_unavailable",
        ),
        (
            "outside_allowlist",
            "read",
            json!({"path": outside.to_str().unwrap()}).to_string(),
            "policy_denied",
        ),
        (
            "dotdot_traversal",
            "read",
            json!({"path": traversal_path}).to_string(),
            "path_traversal_rejected",
        ),
        (
            "relative_path",
            "read",
            json!({"path": "notes.txt"}).to_string(),
            "relative_path_rejected",
        ),
        (
            "symlink_escape",
            "read",
            json!({"path": symlink_escape.to_str().unwrap()}).to_string(),
            "symlink_target_rejected",
        ),
        (
            "symlink_dir_component",
            "read",
            json!({"path": dir_link.join("outside.txt").to_str().unwrap()}).to_string(),
            "not_in_read_allowlist",
        ),
        (
            "directory_rejected",
            "read",
            json!({"path": ws.join("sub").to_str().unwrap()}).to_string(),
            "non_regular_file_rejected",
        ),
        (
            "fifo_rejected",
            "read",
            json!({"path": fifo_path.to_str().unwrap()}).to_string(),
            "non_regular_file_rejected",
        ),
        (
            "unsupported_tool_exec",
            "exec",
            json!({"cmd": "id"}).to_string(),
            "unsupported_tool_requested",
        ),
        (
            "unknown_tool_arg_field",
            "read",
            json!({"path": trunc_file.to_str().unwrap(), "extra": 1}).to_string(),
            "invalid_tool_arguments",
        ),
        (
            "file_size_bound",
            "read",
            json!({"path": big_file.to_str().unwrap()}).to_string(),
            "file_size_bound_exceeded",
        ),
        (
            "non_utf8_binary",
            "read",
            json!({"path": bin_file.to_str().unwrap()}).to_string(),
            "non_utf8_file_rejected",
        ),
    ];

    for (name, tool, args, expected) in cases {
        let (out, requests) = run_case(name, tool, &args);
        assert!(
            out.status.success(),
            "case {name}: a refused read must not end the run: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The model is told why, and never sees the content.
        let told = String::from_utf8_lossy(&requests[1].body).into_owned();
        assert!(told.contains(expected), "case {name}: expected {expected:?} in {told}");
        for secret in ["SECRET=1", "hard-secret", "glob-secret", "needs-human", "outside-secret"] {
            assert!(!told.contains(secret), "case {name} leaked {secret:?}");
        }
        let outcome: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(outcome["tool_executions"], json!([]), "case {name} must not count as a read");
    }

    // The refusal is on record, as a call that never ran.
    let t = read_thread(&dir.join("thread-builtin_env_hard_deny"));
    assert!(t.open_effects().is_empty());
    let refused = t.records.iter().any(|r| {
        matches!(r, Record::Receipt { outcome: Outcome::Tool(t), .. }
            if !t.ran && t.error.as_deref().is_some_and(|e| e.contains("policy_hard_denied")))
    });
    assert!(refused, "policy denial must be journaled");

    // Oracle Blocker #1 regression: wildcard hard_deny under symlinked parent prefix (/var -> /private/var)
    // and Unicode case-folding on macOS APFS.
    let key_file = ws.join("alpha.key");
    fs::write(&key_file, "private-key-material").unwrap();
    let canon_key_file = fs::canonicalize(&key_file).unwrap();
    let ws_canon = fs::canonicalize(&ws).unwrap();
    let raw_wildcard_hard_deny = format!("{}/*.key", ws.to_str().unwrap());
    let unicode_denied = ws.join("CAFÉ.TXT");
    fs::write(&unicode_denied, "unicode-case-secret").unwrap();
    let stray_utf8_bin = ws.join("stray_f0.bin");
    fs::write(&stray_utf8_bin, [0xF0u8, 0x00, 0x01, 0x02]).unwrap();

    let pol_alias = skein::config::PolicyConfig {
        default_action: skein::config::PolicyAction::Deny,
        read_allow: vec![ws_canon.to_str().unwrap().to_string()],
        read_ask: vec![],
        read_deny: vec!["café.txt".to_string()],
        hard_deny: vec![raw_wildcard_hard_deny],
    };
    assert_eq!(
        skein::policy::evaluate_read_policy(&pol_alias, canon_key_file.to_str().unwrap()).label(),
        "hard_deny",
        "wildcard hard_deny with symlinked parent prefix must block canonical path"
    );
    assert_eq!(
        skein::policy::evaluate_read_policy(&pol_alias, unicode_denied.to_str().unwrap()).label(),
        "deny",
        "Unicode case-folding must block CAFÉ.TXT against café.txt on macOS"
    );

    // Stray 0xF0 followed by non-continuation 0x00 truncated at 1 byte must be rejected as non-UTF-8.
    let stray_res = skein::sandbox::run_confined_read_worker(&stray_utf8_bin, 4096, 1);
    assert!(
        stray_res
            .unwrap_err()
            .contains("non_utf8_file_rejected"),
        "stray 0xF0 + 0x00 truncated at 1 byte must fail non-UTF-8 check"
    );

    // Positive output-bound truncation test (valid UTF-8 prefix <= 1024 bytes, truncated == true).
    let (trunc_out, _) = run_case(
        "utf8_truncation",
        "read",
        &json!({"path": trunc_file.to_str().unwrap()}).to_string(),
    );
    assert!(
        trunc_out.status.success(),
        "truncation case failed: {}",
        String::from_utf8_lossy(&trunc_out.stderr)
    );
    let trunc_json: Value = serde_json::from_slice(&trunc_out.stdout).unwrap();
    let te = &trunc_json["tool_executions"][0];
    assert_eq!(te["truncated"], true);
    assert!(te["bytes_read"].as_u64().unwrap() <= 1024);
    assert_eq!(te["bytes_read"].as_u64().unwrap(), 1022);
}

// ---------------------------------------------------------------------------
// 5. Request / Tool / Spend / Wall-Time Bounds
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn p2a_bounds_requests_tools_spend_and_wall_time() {
    let dir = TestDir::new("run-bounds");
    let ws = dir.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let f = ws.join("ok.txt");
    fs::write(&f, "hello").unwrap();
    let f_str = f.to_str().unwrap().to_string();

    // 1. max_tool_calls = 1 exceeded by 2 tool calls in one response.
    let f1 = f_str.clone();
    let srv_tc = MockServer::start(move |_, _| {
        let args = json!({"path": f1}).to_string();
        MockAction::Json(
            200,
            json!({
                "provider": "MockLocal",
                "model": "mock/local-2a",
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [
                            {"id": "c1", "type": "function", "function": {"name": "read", "arguments": args}},
                            {"id": "c2", "type": "function", "function": {"name": "read", "arguments": args}}
                        ]
                    }
                }],
                "usage": {"prompt_tokens": 10, "completion_tokens": 10, "cost": "0.00005"}
            }),
        )
    });
    let cfg_tc = write_cfg(&dir, "tc.json", base_p2a_config(&srv_tc.base_url(), &ws, None));
    let out_tc = run_skein(&["run", "--config", cfg_tc.to_str().unwrap(), "--prompt", "hi", "--no-store"]);
    assert!(!out_tc.status.success());
    assert!(String::from_utf8_lossy(&out_tc.stderr).contains("request_limit_exceeded"));
    let told = srv_tc.captured_requests();
    assert_eq!(told.len(), 2);
    let told = String::from_utf8_lossy(&told[1].body).into_owned();
    assert!(told.contains("hello") && told.contains("tool_call_limit_exceeded"), "{told}");

    // 2. max_requests = 1 refuses Request 2 after tool completes.
    let f2 = f_str.clone();
    let srv_req = MockServer::start(move |_, _| {
        MockAction::Json(
            200,
            tool_call_resp("c1", "read", &json!({"path": f2}).to_string(), "0.00005"),
        )
    });
    let mut cfg_req_val = base_p2a_config(&srv_req.base_url(), &ws, None);
    cfg_req_val["limits"]["max_requests"] = json!(1);
    let cfg_req = write_cfg(&dir, "req.json", cfg_req_val);
    let out_req = run_skein(&["run", "--config", cfg_req.to_str().unwrap(), "--prompt", "hi", "--no-store"]);
    assert!(!out_req.status.success());
    assert!(String::from_utf8_lossy(&out_req.stderr).contains("request_limit_exceeded"));
    assert_eq!(srv_req.captured_requests().len(), 1);

    // 3. Strict budget cap allows Request 1 reservation+settlement, refuses Request 2 BEFORE dispatch.
    let f3 = f_str.clone();
    let ledger_dir = dir.join("ledger-cap");
    let srv_cap = MockServer::start(move |idx, _| match idx {
        1 => MockAction::Json(
            200,
            tool_call_resp("c1", "read", &json!({"path": f3}).to_string(), "0.00035"),
        ),
        _ => panic!("Request 2 must be blocked BEFORE dispatch by strict cap"),
    });
    let mut cfg_cap_val = base_p2a_config(&srv_cap.base_url(), &ws, Some(&ledger_dir));
    // Candidate max for R1 is ~400.2e6 picos ($0.0004002); cap $0.00060 lets R1 reserve & settle
    // at $0.00035, leaving $0.00025 < R2's reservation -> R2 fails closed before HTTP dispatch!
    cfg_cap_val["budget"]["cap_usd"] = json!("0.00060");
    let cfg_cap = write_cfg(&dir, "cap.json", cfg_cap_val);
    let out_cap = run_skein(&[
        "run",
        "--config",
        cfg_cap.to_str().unwrap(),
        "--prompt",
        "cap test",
        "--op-id",
        "op-cap-r2",
        "--thread",
        dir.join("thread-cap").to_str().unwrap(),
    ]);
    assert!(!out_cap.status.success());
    assert!(
        String::from_utf8_lossy(&out_cap.stderr).contains("budget_cap_exceeded"),
        "stderr={}",
        String::from_utf8_lossy(&out_cap.stderr)
    );
    assert_eq!(srv_cap.captured_requests().len(), 1);
    let sum = ledger::inspect_readonly(&ledger_dir).unwrap();
    assert_eq!(sum.settled_picos.as_picos(), 350_000_000);
    assert_eq!(sum.in_flight_reserved_picos.as_picos(), 0);

    // 4. Wall-time bound enforced on stalled mock inference.
    let srv_slow = MockServer::start(|_, _| {
        MockAction::DelayThenJson(Duration::from_secs(3), 200, final_text_resp("too late", "0.00001"))
    });
    let mut cfg_wall_val = base_p2a_config(&srv_slow.base_url(), &ws, None);
    cfg_wall_val["limits"]["max_wall_seconds"] = json!(1);
    let cfg_wall = write_cfg(&dir, "wall.json", cfg_wall_val);
    let out_wall = run_skein(&["run", "--config", cfg_wall.to_str().unwrap(), "--prompt", "slow", "--no-store"]);
    assert!(!out_wall.status.success());
}

// ---------------------------------------------------------------------------
// 6. Durable Tool Intent SIGKILL (No Auto-Replay) & Safe-Boundary Cancellation
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn p2a_durable_tool_intent_sigkill_no_autoreplay_and_safe_boundary_cancel() {
    let dir = TestDir::new("sigkill-and-cancel");
    let ws = dir.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let f = ws.join("data.txt");
    fs::write(&f, "durable-check").unwrap();
    let f_str = f.to_str().unwrap().to_string();

    // Part A: SIGKILL at both tool boundaries leaves the call unknown. The model is told, and the
    // call is never repeated.
    for (step_name, suffix) in [
        ("after_tool_intent_before_exec", "pre"),
        ("after_tool_exec_before_receipt", "post"),
    ] {
        let f_cb = f_str.clone();
        let srv = MockServer::start(move |idx, _| match idx {
            1 => MockAction::Json(
                200,
                tool_call_resp("c1", "read", &json!({"path": f_cb}).to_string(), "0.00005"),
            ),
            2 => MockAction::Json(200, final_text_resp("understood", "0.00005")),
            _ => panic!("must not reach req #{idx}"),
        });
        let td = dir.join(&format!("thread-kill-{suffix}"));
        let ld = dir.join(&format!("ledger-kill-{suffix}"));
        let cfg_path = write_cfg(
            &dir,
            &format!("cfg-kill-{suffix}.json"),
            base_p2a_config(&srv.base_url(), &ws, Some(&ld)),
        );
        let op_id = format!("op-kill-{suffix}");
        let killed = run_skein(&[
            "run",
            "--config",
            cfg_path.to_str().unwrap(),
            "--prompt",
            "crash on tool",
            "--op-id",
            &op_id,
            "--thread",
            td.to_str().unwrap(),
            "--crash-step",
            step_name,
        ]);
        assert!(!killed.status.success());
        assert_eq!(srv.captured_requests().len(), 1);

        let insp = run_skein(&["inspect", "--thread", td.to_str().unwrap()]);
        assert!(insp.status.success());
        let insp_json: Value = serde_json::from_slice(&insp.stdout).unwrap();
        assert_eq!(insp_json["unresolved_intents"], json!([format!("{op_id}-t1")]));

        let resume = run_skein(&[
            "run",
            "--config",
            cfg_path.to_str().unwrap(),
            "--prompt",
            "go on",
            "--op-id",
            &format!("{op_id}-next"),
            "--thread",
            td.to_str().unwrap(),
        ]);
        assert!(resume.status.success(), "{}", String::from_utf8_lossy(&resume.stderr));
        let requests = srv.captured_requests();
        assert_eq!(requests.len(), 2);
        let told = String::from_utf8_lossy(&requests[1].body).into_owned();
        assert!(told.contains("outcome_unknown"), "{told}");
        let t = read_thread(&td);
        assert_eq!(t.open_effects(), [format!("{op_id}-t1")], "history keeps the unknown call");
        let tool_calls = t.records.iter().filter(|r| {
            matches!(r, Record::Intent { effect: journal::Effect::Tool(_), .. })
        });
        assert_eq!(tool_calls.count(), 1, "never repeated");
    }

    // Part B: Deterministic safe-boundary cancellation hooks.
    let f_cb = f_str.clone();
    let srv_c = MockServer::start(move |idx, _| match idx {
        1 => MockAction::Json(
            200,
            tool_call_resp("c1", "read", &json!({"path": f_cb}).to_string(), "0.00005"),
        ),
        2 => MockAction::Json(200, final_text_resp("should not run", "0.00005")),
        _ => panic!("unexpected req #{idx}"),
    });
    let ld_c = dir.join("ledger-cancel");
    let cfg_c = write_cfg(
        &dir,
        "cfg-cancel.json",
        base_p2a_config(&srv_c.base_url(), &ws, Some(&ld_c)),
    );

    // 1) before_first_request: 0 HTTP calls, 0 thread files.
    let td0 = dir.join("thread-c0");
    let c0 = run_skein(&[
        "run",
        "--config",
        cfg_c.to_str().unwrap(),
        "--prompt",
        "cancel0",
        "--op-id",
        "op-c0",
        "--thread",
        td0.to_str().unwrap(),
        "--cancel-at",
        "before_first_request",
    ]);
    assert!(!c0.status.success());
    assert!(String::from_utf8_lossy(&c0.stderr).contains("cancelled_at_safe_boundary:before_first_request"));
    assert_eq!(srv_c.captured_requests().len(), 0);
    assert!(!td0.exists());

    // 2) after_tool_before_final_request: Request 1 settled, Tool 1 intent+receipt committed, 0 Request 2.
    let td2 = dir.join("thread-c2");
    let c2 = run_skein(&[
        "run",
        "--config",
        cfg_c.to_str().unwrap(),
        "--prompt",
        "cancel2",
        "--op-id",
        "op-c2",
        "--thread",
        td2.to_str().unwrap(),
        "--cancel-at",
        "after_tool_before_final_request",
    ]);
    assert!(!c2.status.success());
    assert!(String::from_utf8_lossy(&c2.stderr)
        .contains("cancelled_at_safe_boundary:after_tool_before_final_request"));
    assert_eq!(srv_c.captured_requests().len(), 1);
    let t2 = read_thread(&td2);
    assert!(t2.open_effects().is_empty());
    assert_eq!(t2.records.len(), 6); // open, say, model call and tool call with receipts
    assert_eq!(t2.next(), journal::Next::CallModel);

    // Part C: Real POSIX SIGTERM delivered mid-Request-1 settles Request 1 cleanly and aborts
    // at safe boundary before tool execution (zero tool exec, zero Request 2, zero unsettled).
    let (req1_tx, req1_rx) = mpsc::channel::<()>();
    let (rel_tx, rel_rx) = mpsc::channel::<()>();
    let rel_rx = Arc::new(Mutex::new(rel_rx));
    let req1_tx = Arc::new(Mutex::new(Some(req1_tx)));
    let f_sig = f_str.clone();

    let srv_sig = MockServer::start(move |idx, _| match idx {
        1 => {
            if let Some(tx) = req1_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let _ = rel_rx.lock().unwrap().recv_timeout(Duration::from_secs(5));
            MockAction::Json(
                200,
                tool_call_resp("c1", "read", &json!({"path": f_sig}).to_string(), "0.00005"),
            )
        }
        _ => panic!("Request 2 must never run after SIGTERM safe-boundary cancellation"),
    });

    let td_sig = dir.join("thread-sigterm");
    let ld_sig = dir.join("ledger-sigterm");
    let cfg_sig = write_cfg(
        &dir,
        "cfg-sigterm.json",
        base_p2a_config(&srv_sig.base_url(), &ws, Some(&ld_sig)),
    );
    let child = Command::new(skein_bin())
        .args([
            "run",
            "--config",
            cfg_sig.to_str().unwrap(),
            "--prompt",
            "sigterm test",
            "--op-id",
            "op-sigterm",
            "--thread",
            td_sig.to_str().unwrap(),
        ])
        .env("HOME", td_sig.parent().unwrap())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id() as libc::pid_t;

    // Wait until Request 1 has arrived at mock server, deliver real SIGTERM, then release response.
    req1_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    thread::sleep(Duration::from_millis(20));
    let _ = rel_tx.send(());

    let sig_out = child.wait_with_output().unwrap();
    assert!(!sig_out.status.success());
    let sig_stderr = String::from_utf8_lossy(&sig_out.stderr);
    assert!(
        sig_stderr.contains("cancelled_at_safe_boundary:before_tool_exec"),
        "expected safe-boundary cancel before tool exec, got stderr={sig_stderr}"
    );
    assert_eq!(srv_sig.captured_requests().len(), 1);
    let t = read_thread(&td_sig);
    assert!(t.open_effects().is_empty());
    assert_eq!(t.records.len(), 4, "open, say, model intent and receipt; no tool ran");
    assert!(matches!(t.next(), journal::Next::RunTools(calls) if calls.len() == 1));

    let sig_sum = ledger::inspect_readonly(&ld_sig).unwrap();
    assert_eq!(sig_sum.settled_picos.as_picos(), 50_000_000);
    assert_eq!(sig_sum.in_flight_reserved_picos.as_picos(), 0);
}

// ---------------------------------------------------------------------------
// 7. Synthetic Negative Confinement Controls (Real OS Seatbelt Kernel Proof)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn p2a_synthetic_negative_confinement_controls_seatbelt() {
    let dir = TestDir::new("seatbelt-negative-controls");
    let allowed = dir.join("allowed.txt");
    let denied_canary = dir.join("sentinel_cred.txt");
    let leaked_secret_file = dir.join("leaked_fd_secret.txt");

    fs::write(&allowed, "allowed-canary-ok").unwrap();
    fs::write(&denied_canary, "TOP_SECRET_CANARY").unwrap();
    fs::write(&leaked_secret_file, "LEAKED_FD_SECRET").unwrap();

    let allowed_canon = fs::canonicalize(&allowed).unwrap();
    let denied_canon = fs::canonicalize(&denied_canary).unwrap();
    let write_canon = fs::canonicalize(&dir.path).unwrap().join("attempt_write.txt");

    // Start a loopback decoy TCP listener to prove network-outbound is denied even to 127.0.0.1.
    let decoy = TcpListener::bind("127.0.0.1:0").unwrap();
    decoy.set_nonblocking(true).unwrap();
    let decoy_addr = decoy.local_addr().unwrap();

    // Compile a tiny standalone zero-dependency probe binary executed inside skein's EXACT
    // production `spawn_confined_seatbelt` (SEATBELT_READ_PROFILE + env_clear + FD_CLOEXEC).
    let probe_src = dir.join("probe.rs");
    let probe_bin = dir.join("probe_bin");
    fs::write(
        &probe_src,
        r#"
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::net::TcpStream;
use std::os::unix::io::FromRawFd;
use std::process::Command;

fn main() {
    let args: Vec<String> = env::args().collect();
    let allowed = &args[1];
    let denied = &args[2];
    let write_path = &args[3];
    let net_addr = &args[4];
    let leaked_fd: i32 = args[5].parse().unwrap();

    let r_allow = fs::read_to_string(allowed).unwrap_or_else(|e| format!("ERR:{e}"));
    let r_deny = match fs::read_to_string(denied) {
        Ok(_) => "BREACH_READ_ALLOWED".to_string(),
        Err(e) => format!("BLOCKED:{:?}", e.kind()),
    };
    let r_write = match fs::write(write_path, "pwn") {
        Ok(_) => "BREACH_WRITE_ALLOWED".to_string(),
        Err(e) => format!("BLOCKED:{:?}", e.kind()),
    };
    let r_net = match TcpStream::connect(net_addr) {
        Ok(_) => "BREACH_NET_ALLOWED".to_string(),
        Err(e) => format!("BLOCKED:{:?}", e.kind()),
    };
    let r_keychain_dir = match fs::read_dir("/Library/Keychains") {
        Ok(_) => "BREACH_KEYCHAIN_DIR".to_string(),
        Err(e) => format!("BLOCKED:{:?}", e.kind()),
    };
    let r_security_exec = match Command::new("/usr/bin/security").arg("list-keychains").status() {
        Ok(_) => "BREACH_SECURITY_EXEC".to_string(),
        Err(e) => format!("BLOCKED:{:?}", e.kind()),
    };
    let r_fd = {
        let mut f = unsafe { File::from_raw_fd(leaked_fd) };
        let mut s = String::new();
        match f.read_to_string(&mut s) {
            Ok(_) => format!("BREACH_FD_READ:{s}"),
            Err(e) => format!("BLOCKED_FD:{:?}", e.raw_os_error()),
        }
    };
    let r_env = match env::var("OPENROUTER_API_KEY") {
        Ok(v) => format!("BREACH_ENV:{v}"),
        Err(_) => "SCRUBBED".to_string(),
    };
    println!("ALLOW={r_allow}");
    println!("DENY_READ={r_deny}");
    println!("DENY_WRITE={r_write}");
    println!("DENY_NET={r_net}");
    println!("DENY_KEYCHAIN={r_keychain_dir}");
    println!("DENY_SECURITY={r_security_exec}");
    println!("DENY_FD={r_fd}");
    println!("DENY_ENV={r_env}");
}
"#,
    )
    .unwrap();

    let comp = Command::new("rustc")
        .args([
            "-O",
            probe_src.to_str().unwrap(),
            "-o",
            probe_bin.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        comp.status.success(),
        "rustc probe compile failed: {}",
        String::from_utf8_lossy(&comp.stderr)
    );

    // Intentionally set a sensitive credential in parent env AND open a leaked non-CLOEXEC fd
    // above the former 65_536 scrub ceiling (when RLIMIT_NOFILE allows raising soft limit),
    // falling back to fd >= 64 only if the host hard limit is lower.
    env_set_for_test("OPENROUTER_API_KEY", "sk-or-...leak");
    let target_min_fd: libc::c_int = unsafe {
        let mut rl = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
            let desired: libc::rlim_t = 66_560;
            if rl.rlim_cur < desired && (rl.rlim_max == libc::RLIM_INFINITY || rl.rlim_max >= desired) {
                let raised = libc::rlimit {
                    rlim_cur: desired,
                    rlim_max: rl.rlim_max,
                };
                if libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0 {
                    rl.rlim_cur = desired;
                }
            }
            if rl.rlim_cur >= desired {
                66_000
            } else {
                64
            }
        } else {
            64
        }
    };
    let orig_fd = fs::File::open(&leaked_secret_file).unwrap().into_raw_fd();
    let raw_fd = unsafe {
        let dup = libc::fcntl(orig_fd, libc::F_DUPFD, target_min_fd);
        libc::close(orig_fd);
        assert!(
            dup >= target_min_fd,
            "F_DUPFD({target_min_fd}) failed: {}",
            std::io::Error::last_os_error()
        );
        dup
    };

    let fd_str = raw_fd.to_string();
    let net_str = decoy_addr.to_string();
    let out = spawn_confined_seatbelt(
        &probe_bin,
        &allowed_canon,
        &[
            allowed_canon.to_str().unwrap(),
            denied_canon.to_str().unwrap(),
            write_canon.to_str().unwrap(),
            &net_str,
            &fd_str,
        ],
        Duration::from_secs(10),
        16_384,
    )
    .unwrap();
    unsafe {
        libc::close(raw_fd);
    }

    assert!(!out.timed_out);
    assert_eq!(
        out.exit_code,
        Some(0),
        "probe failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("ALLOW=allowed-canary-ok"), "out=\n{text}");
    assert!(text.contains("DENY_READ=BLOCKED:PermissionDenied"), "out=\n{text}");
    assert!(text.contains("DENY_WRITE=BLOCKED:PermissionDenied"), "out=\n{text}");
    assert!(text.contains("DENY_NET=BLOCKED:PermissionDenied"), "out=\n{text}");
    assert!(text.contains("DENY_KEYCHAIN=BLOCKED:PermissionDenied"), "out=\n{text}");
    assert!(text.contains("DENY_SECURITY=BLOCKED:PermissionDenied"), "out=\n{text}");
    assert!(
        text.contains(&format!("DENY_FD=BLOCKED_FD:Some({})", libc::EBADF)),
        "expected leaked fd to return EBADF, out=\n{text}"
    );
    assert!(text.contains("DENY_ENV=SCRUBBED"), "out=\n{text}");
    assert!(!write_canon.exists(), "sandbox must not allow creating files");
    assert!(
        decoy.accept().is_err(),
        "decoy loopback listener must receive zero connections"
    );

    // Blocker #1 + HOME-mutation regression: Seatbelt's own credential deny rules MUST override
    // earlier `(allow file-read-data/metadata (literal (param "TARGET")))` for BOTH the
    // authoritative OS passwd home (`PW_HOME`/`PW_CANON_HOME`) AND a distinct mutated `ENV_HOME`
    // (`ENV_HOME`/`ENV_CANON_HOME`), even when TARGET points directly at `.ssh/*` or `.netrc`.
    let fake_pw_home = dir.join("fake-pw-home");
    let fake_env_home = dir.join("fake-env-home");
    fs::create_dir_all(fake_pw_home.join(".ssh")).unwrap();
    fs::create_dir_all(fake_env_home.join(".ssh")).unwrap();
    let pw_ssh = fake_pw_home.join(".ssh").join("id_test");
    let pw_netrc = fake_pw_home.join(".netrc");
    let env_ssh = fake_env_home.join(".ssh").join("id_test");
    let env_netrc = fake_env_home.join(".netrc");
    fs::write(&pw_ssh, "PW_SSH_SECRET_CANARY").unwrap();
    fs::write(&pw_netrc, "PW_NETRC_SECRET_CANARY").unwrap();
    fs::write(&env_ssh, "ENV_SSH_SECRET_CANARY").unwrap();
    fs::write(&env_netrc, "ENV_NETRC_SECRET_CANARY").unwrap();
    let fake_pw_canon = fs::canonicalize(&fake_pw_home).unwrap();
    let fake_env_canon = fs::canonicalize(&fake_env_home).unwrap();
    let pw_ssh_canon = fs::canonicalize(&pw_ssh).unwrap();
    let pw_netrc_canon = fs::canonicalize(&pw_netrc).unwrap();
    let env_ssh_canon = fs::canonicalize(&env_ssh).unwrap();
    let env_netrc_canon = fs::canonicalize(&env_netrc).unwrap();
    let skein_canon = fs::canonicalize(skein_bin()).unwrap();

    for (label, cred_target) in [
        ("pw_ssh", &pw_ssh_canon),
        ("pw_netrc", &pw_netrc_canon),
        ("env_ssh", &env_ssh_canon),
        ("env_netrc", &env_netrc_canon),
    ] {
        let cred_out = Command::new("/usr/bin/sandbox-exec")
            .env_clear()
            .env("LC_ALL", "C")
            .arg("-p")
            .arg(SEATBELT_READ_PROFILE)
            .arg("-D")
            .arg(format!("EXE={}", skein_canon.to_str().unwrap()))
            .arg("-D")
            .arg(format!("TARGET={}", cred_target.to_str().unwrap()))
            .arg("-D")
            .arg(format!("PW_HOME={}", fake_pw_home.to_str().unwrap()))
            .arg("-D")
            .arg(format!("PW_CANON_HOME={}", fake_pw_canon.to_str().unwrap()))
            .arg("-D")
            .arg(format!("ENV_HOME={}", fake_env_home.to_str().unwrap()))
            .arg("-D")
            .arg(format!("ENV_CANON_HOME={}", fake_env_canon.to_str().unwrap()))
            .arg("--")
            .arg(&skein_canon)
            .args([
                "__confined-read",
                "--path",
                cred_target.to_str().unwrap(),
                "--max-file-bytes",
                "4096",
                "--max-output-bytes",
                "1024",
            ])
            .output()
            .unwrap();
        assert!(
            !cred_out.status.success(),
            "Seatbelt must deny reading {label} TARGET directly; stdout={}",
            String::from_utf8_lossy(&cred_out.stdout)
        );
        let cred_stderr = String::from_utf8_lossy(&cred_out.stderr);
        assert!(
            cred_stderr.contains("Operation not permitted")
                || cred_stderr.contains("Permission denied"),
            "Seatbelt {label} denial expected EPERM/EACCES, got stderr={cred_stderr}"
        );
    }
}

#[cfg(target_os = "macos")]
fn env_set_for_test(k: &str, v: &str) {
    // Edition 2021 safe set_var; isolated to this test binary process.
    std::env::set_var(k, v);
}

// ---------------------------------------------------------------------------
// 8. Portable Security Boundary & Regression Tests (macOS + FreeBSD)
// ---------------------------------------------------------------------------

/// Fail-closed hardlink regression test (macOS + FreeBSD):
/// - Direct `hard_deny`, built-in `.env`, and symlink aliases are refused.
/// - Multiply linked regular files (`st_nlink != 1`) inside `read_allow` are rejected
///   fail-closed by BOTH parent policy (`evaluate_read_policy`) and the confined worker
///   (`run_confined_read_worker`, plus Seatbelt child execution on macOS).
/// - Single-link (`st_nlink == 1`) regular files inside `read_allow` remain readable.
#[test]
fn p2a_hardlink_fail_closed_parent_and_worker_rejection() {
    let dir = TestDir::new("hardlink-fail-closed");
    let ws = dir.join("ws");
    fs::create_dir_all(&ws).unwrap();

    let secret_hard_deny = ws.join("hard_blocked.txt");
    fs::write(&secret_hard_deny, "CONFIGURED_HARD_DENY_SECRET").unwrap();
    let builtin_env = ws.join(".env");
    fs::write(&builtin_env, "BUILTIN_ENV_SECRET=1").unwrap();
    let normal_file = ws.join("normal.txt");
    fs::write(&normal_file, "NORMAL_SINGLE_LINK_OK").unwrap();

    let symlink_alias = ws.join("symlink_alias.txt");
    std::os::unix::fs::symlink(&secret_hard_deny, &symlink_alias).unwrap();

    let hardlink_configured = ws.join("hardlink_configured.txt");
    fs::hard_link(&secret_hard_deny, &hardlink_configured).unwrap();
    let hardlink_builtin = ws.join("hardlink_builtin.txt");
    fs::hard_link(&builtin_env, &hardlink_builtin).unwrap();

    // Confirm real POSIX hardlink metadata: identical (dev, ino) and nlink >= 2.
    let m_orig = fs::symlink_metadata(&secret_hard_deny).unwrap();
    let m_link = fs::symlink_metadata(&hardlink_configured).unwrap();
    assert_eq!(m_orig.dev(), m_link.dev());
    assert_eq!(m_orig.ino(), m_link.ino());
    assert!(m_link.nlink() >= 2);

    let policy = PolicyConfig {
        default_action: PolicyAction::Deny,
        read_allow: vec![ws.to_str().unwrap().to_string()],
        read_ask: vec![],
        read_deny: vec![],
        hard_deny: vec![secret_hard_deny.to_str().unwrap().to_string()],
    };

    // 1. Direct hard_deny paths and symlink alias are refused.
    assert_eq!(
        evaluate_read_policy(&policy, secret_hard_deny.to_str().unwrap()).label(),
        "hard_deny"
    );
    assert_eq!(
        evaluate_read_policy(&policy, builtin_env.to_str().unwrap()).label(),
        "hard_deny"
    );
    assert_eq!(
        evaluate_read_policy(&policy, symlink_alias.to_str().unwrap()),
        PolicyDecision::Deny {
            reason: "symlink_target_rejected".to_string()
        }
    );

    // 2. Hardlinks inside `read_allow` MUST be rejected fail-closed on BOTH parent and worker sides.
    for (label, link_path) in [
        ("configured_hard_deny_link", &hardlink_configured),
        ("builtin_env_link", &hardlink_builtin),
    ] {
        assert_eq!(
            evaluate_read_policy(&policy, link_path.to_str().unwrap()),
            PolicyDecision::Deny {
                reason: "hardlink_target_rejected".to_string()
            },
            "parent policy must reject {label}"
        );
        let worker_err = run_confined_read_worker(link_path, 4096, 1024).unwrap_err();
        assert!(
            worker_err.contains("hardlink_target_rejected"),
            "worker must reject {label}, got {worker_err:?}"
        );
    }

    // 3. On macOS, even a direct Seatbelt worker invocation targeting the hardlink MUST fail closed.
    #[cfg(target_os = "macos")]
    {
        let canon_hl_cfg = fs::canonicalize(&hardlink_configured).unwrap();
        let sb_out = spawn_confined_seatbelt(
            Path::new(skein_bin()),
            &canon_hl_cfg,
            &[
                "__confined-read",
                "--path",
                canon_hl_cfg.to_str().unwrap(),
                "--max-file-bytes",
                "4096",
                "--max-output-bytes",
                "1024",
            ],
            Duration::from_secs(10),
            16_384,
        )
        .unwrap();
        assert_ne!(
            sb_out.exit_code,
            Some(0),
            "confined Seatbelt worker must reject multiply linked file"
        );
        let stderr = String::from_utf8_lossy(&sb_out.stderr);
        assert!(
            stderr.contains("hardlink_target_rejected"),
            "expected hardlink_target_rejected on stderr, got {stderr:?}"
        );
        assert!(
            !String::from_utf8_lossy(&sb_out.stdout).contains("CONFIGURED_HARD_DENY_SECRET"),
            "secret bytes must not appear on stdout"
        );
    }

    // 4. Positive control: single-link regular file works; adding a second link blocks both
    //    paths; removing the second link restores single-link readability.
    assert_eq!(
        evaluate_read_policy(&policy, normal_file.to_str().unwrap()).label(),
        "allow"
    );
    assert_eq!(
        run_confined_read_worker(&normal_file, 4096, 1024)
            .unwrap()
            .content,
        "NORMAL_SINGLE_LINK_OK"
    );
    let normal_link = ws.join("normal_link.txt");
    fs::hard_link(&normal_file, &normal_link).unwrap();
    assert_eq!(
        evaluate_read_policy(&policy, normal_file.to_str().unwrap()),
        PolicyDecision::Deny {
            reason: "hardlink_target_rejected".to_string()
        }
    );
    assert_eq!(
        evaluate_read_policy(&policy, normal_link.to_str().unwrap()),
        PolicyDecision::Deny {
            reason: "hardlink_target_rejected".to_string()
        }
    );
    assert!(run_confined_read_worker(&normal_file, 4096, 1024)
        .unwrap_err()
        .contains("hardlink_target_rejected"));
    fs::remove_file(&normal_link).unwrap();
    assert_eq!(
        evaluate_read_policy(&policy, normal_file.to_str().unwrap()).label(),
        "allow"
    );
    assert_eq!(
        run_confined_read_worker(&normal_file, 4096, 1024)
            .unwrap()
            .content,
        "NORMAL_SINGLE_LINK_OK"
    );
}

/// Portable regression verifying `resolve_home_params_with_env` anchors exclusions to
/// authoritative `getpwuid_r(getuid())` regardless of unset/mutated `HOME` and fails closed
/// on malformed `HOME` values (macOS + FreeBSD).
#[test]
fn p2a_home_params_resist_mutable_env_state() {
    use std::ffi::OsStr;

    let unset = resolve_home_params_with_env(None).unwrap();
    assert!(Path::new(&unset.pw_home).is_absolute());
    assert_ne!(unset.pw_home, "/nonexistent-skein-home");
    assert_eq!(unset.env_home, unset.pw_home);
    assert_eq!(unset.env_canon_home, unset.pw_canon_home);

    let empty = resolve_home_params_with_env(Some(OsStr::new(""))).unwrap();
    assert_eq!(empty, unset);

    let decoy_dir = TestDir::new("decoy-home");
    let decoy_path = decoy_dir.join("spoofed");
    fs::create_dir_all(&decoy_path).unwrap();
    let decoy_canon = fs::canonicalize(&decoy_path).unwrap();
    let mutated = resolve_home_params_with_env(Some(decoy_path.as_os_str())).unwrap();
    assert_eq!(
        mutated.pw_home, unset.pw_home,
        "mutating HOME must never alter authoritative passwd pw_home"
    );
    assert_eq!(mutated.pw_canon_home, unset.pw_canon_home);
    assert_eq!(mutated.env_home, decoy_path.to_str().unwrap());
    assert_eq!(mutated.env_canon_home, decoy_canon.to_str().unwrap());

    let trailing = format!("{}/", decoy_path.to_str().unwrap());
    let norm_trailing = resolve_home_params_with_env(Some(OsStr::new(&trailing))).unwrap();
    assert_eq!(norm_trailing.env_home, decoy_path.to_str().unwrap());

    assert!(resolve_home_params_with_env(Some(OsStr::new("relative/home"))).is_err());
    assert!(resolve_home_params_with_env(Some(OsStr::new("/tmp/a/../b"))).is_err());
    assert!(resolve_home_params_with_env(Some(OsStr::new("/tmp/bad\nhome"))).is_err());
}

/// A header cut off mid-write is an unfinished record: reported, repaired by `skein recover`,
/// and never mistaken for corruption.
#[test]
fn p2a_recover_truncated_header() {
    let dir = TestDir::new("recover-torn-header");
    for (i, torn) in ["H", "HJNL2", "HJNL2 ", "HJNL2 3", "HJNL2 3 12", "HJNL2 3 120 "].iter().enumerate() {
        let td = dir.join(&format!("case-{i}"));
        Journal::open(&td).unwrap().append(Record::Say { text: "hello".into() }).unwrap();
        let mut f = OpenOptions::new().append(true).open(td.join("journal.hlog")).unwrap();
        f.write_all(torn.as_bytes()).unwrap();
        f.sync_all().unwrap();

        let (t, tail) = journal::read(&td).unwrap();
        assert_eq!(t.records.len(), 2, "{torn:?}");
        assert!(matches!(tail, Tail::Torn { .. }), "{torn:?}: {tail:?}");
        assert!(Journal::open(&td).is_err(), "{torn:?}: a writer needs an explicit repair");

        let rec = run_skein(&["recover", "--thread", td.to_str().unwrap()]);
        assert!(rec.status.success(), "{torn:?}: {}", String::from_utf8_lossy(&rec.stderr));
        let json: Value = serde_json::from_slice(&rec.stdout).unwrap();
        assert_eq!(json["thread"]["status"], "repaired_trailing_truncate", "{torn:?}");
        assert_eq!(json["thread"]["event_count"], 2, "{torn:?}");
        assert_eq!(json["thread"]["truncated_bytes"], torn.len() as u64, "{torn:?}");
        assert!(Journal::open(&td).is_ok(), "{torn:?}");
    }
}

/// Portable policy & confined-worker bounds test (runs on FreeBSD as well as macOS).
#[test]
fn p2a_portable_policy_and_worker_bounds() {
    let dir = TestDir::new("portable-policy-worker");
    let ws = dir.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let outside = dir.join("outside.txt");
    fs::write(&outside, "outside-secret").unwrap();

    let ok_file = ws.join("ok.txt");
    fs::write(&ok_file, "portable-ok").unwrap();
    let key_file = ws.join("alpha.key");
    fs::write(&key_file, "key-material").unwrap();
    let big_file = ws.join("big.txt");
    fs::write(&big_file, "x".repeat(5000)).unwrap();
    let trunc_file = ws.join("trunc.txt");
    let mut utf8_data = "a".repeat(1022);
    utf8_data.push_str("€€€");
    fs::write(&trunc_file, &utf8_data).unwrap();
    let stray_file = ws.join("stray.bin");
    fs::write(&stray_file, [0xF0u8, 0x00, 0x01, 0x02]).unwrap();
    let sym_escape = ws.join("escape.txt");
    std::os::unix::fs::symlink(&outside, &sym_escape).unwrap();
    let fifo_path = ws.join("pipe.fifo");
    let c_fifo = std::ffi::CString::new(fifo_path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);

    let policy = PolicyConfig {
        default_action: PolicyAction::Deny,
        read_allow: vec![ws.to_str().unwrap().to_string()],
        read_ask: vec![],
        read_deny: vec![],
        hard_deny: vec![format!("{}/*.key", ws.to_str().unwrap())],
    };

    assert_eq!(
        evaluate_read_policy(&policy, ok_file.to_str().unwrap()).label(),
        "allow"
    );
    assert_eq!(
        evaluate_read_policy(
            &policy,
            fs::canonicalize(&key_file).unwrap().to_str().unwrap()
        )
        .label(),
        "hard_deny"
    );
    assert_eq!(
        evaluate_read_policy(&policy, sym_escape.to_str().unwrap()).label(),
        "deny"
    );
    assert_eq!(
        evaluate_read_policy(&policy, fifo_path.to_str().unwrap()).label(),
        "deny"
    );
    assert_eq!(
        evaluate_read_policy(&policy, &format!("{}/../outside.txt", ws.to_str().unwrap())).label(),
        "deny"
    );

    assert!(run_confined_read_worker(&big_file, 4096, 1024)
        .unwrap_err()
        .contains("file_size_bound_exceeded"));
    assert!(run_confined_read_worker(&stray_file, 4096, 1)
        .unwrap_err()
        .contains("non_utf8_file_rejected"));
    assert!(run_confined_read_worker(&sym_escape, 4096, 1024)
        .unwrap_err()
        .contains("open_refused"));
    assert!(run_confined_read_worker(&fifo_path, 4096, 1024)
        .unwrap_err()
        .contains("non_regular_file_rejected"));

    let trunc = run_confined_read_worker(&trunc_file, 4096, 1024).unwrap();
    assert!(trunc.truncated);
    assert_eq!(trunc.bytes_read, 1022);
}
