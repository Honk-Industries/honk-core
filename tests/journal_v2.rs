//! Journal v2 acceptance: no interruption strands a thread, no record is ever invented, every
//! request can be rebuilt, and threads written before v2 stay readable. Offline.

use skein::config::SkeinConfig;
use skein::durability::{sha256_hex, snapshot_dir_tree};
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, RunOutcome};
use skein::frame::Tail;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Effect, Journal, Next, Outcome, Record};
use skein::ledger::LedgerEntry;
use skein::money::{BillingOutcome, PicoUsd};
use skein::{ledger, v1};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// As the program does it, with the anchors beside the thread. A test that restores a thread and
/// deletes that folder plays a different computer.
fn execute_run(
    cfg: &SkeinConfig, op_id: &str, go: Go, thread: Option<&Path>, crash: CrashStep, cancel: CancelBoundary,
) -> Result<RunOutcome, String> {
    let anchors = thread.map(|t| t.with_extension("anchors"));
    let extras = Extras { anchors: anchors.as_deref(), ..Extras::default() };
    execute(cfg, op_id, go, thread, crash, cancel, extras)
}

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-j2-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Answers each request with the next raw body, repeating the last. Records what it was sent.
fn serve(replies: Vec<String>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
            let body = loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let len = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0usize);
                if body.len() >= len {
                    break body.to_string();
                }
            };
            let mut log = log.lock().unwrap();
            let reply = replies.get(log.len()).or(replies.last()).unwrap().clone();
            log.push(serde_json::from_str(&body).unwrap());
            drop(log);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    (url, seen)
}

fn says(text: &str) -> String {
    json!({"id": "gen-1", "provider": "Mock", "model": "mock",
           "choices": [{"message": {"role": "assistant", "content": text}}],
           "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}})
    .to_string()
}

fn calls(calls: &[(&str, &str, &str)]) -> String {
    let calls: Vec<Value> = calls
        .iter()
        .map(|(id, name, args)| json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}}))
        .collect();
    json!({"id": "gen-2", "provider": "Mock", "model": "mock",
           "choices": [{"message": {"role": "assistant", "content": null, "tool_calls": calls}}],
           "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}})
    .to_string()
}

/// The policy checks and the refusals work on every platform. Only a permitted read needs macOS.
fn config_json(url: &str, ws: &Path) -> String {
    let mut v = json!({"route": {"base_url": url, "model": "mock", "billing": "metered"}, "system_prompt": "Be brief."});
    if cfg!(target_os = "macos") {
        v["tools"] = json!({"read": {"enabled": true}});
        v["policy"] = json!({"read_allow": [ws]});
        v["execution"] = json!({"backend": "seatbelt"});
        v["limits"] = json!({"max_requests": 4, "max_tool_calls": 4});
    }
    v.to_string()
}

fn config(url: &str, ws: &Path) -> SkeinConfig {
    SkeinConfig::parse_strict_json(&config_json(url, ws)).unwrap()
}

fn go(cfg: &SkeinConfig, op: &str, go: Go, thread: &Path) -> Result<String, String> {
    // A process started by another test holds a copy of every open lock until it has started.
    let began = std::time::Instant::now();
    loop {
        let done = execute_run(cfg, op, go, Some(thread), CrashStep::None, CancelBoundary::None);
        let locked = matches!(&done, Err(e) if e.starts_with("writer_locked"));
        if !locked || began.elapsed().as_secs() >= 2 {
            return done.map(|o| o.assistant_text);
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn run(cfg: &SkeinConfig, op: &str, prompt: &str, thread: &Path) -> Result<String, String> {
    go(cfg, op, Go::Say(prompt), thread)
}

/// Byte offsets at which each record starts, plus the end.
fn record_offsets(log: &[u8]) -> Vec<usize> {
    let mut at: Vec<usize> = (1..)
        .map_while(|n| {
            let head = format!("HJNL2 {n} ");
            log.windows(head.len()).position(|w| w == head.as_bytes())
        })
        .collect();
    at.push(log.len());
    at
}

fn thread_from(dir: &Path, log: &[u8], blobs: &Path) -> PathBuf {
    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(dir.with_extension("anchors"));
    fs::create_dir_all(dir.join("blobs")).unwrap();
    for b in fs::read_dir(blobs).into_iter().flatten().flatten() {
        fs::copy(b.path(), dir.join("blobs").join(b.file_name())).unwrap();
    }
    fs::write(dir.join("journal.hlog"), log).unwrap();
    dir.to_path_buf()
}

/// Every request in a thread, rebuilt from its records, must match the hash taken before sending.
fn assert_rebuilds(dir: &Path) -> usize {
    let (t, _) = journal::read(dir).unwrap();
    let mut n = 0;
    for (i, r) in t.records.iter().enumerate() {
        if let Record::Intent { effect: Effect::Model(m), .. } = r {
            let body = journal::rebuild_request(&t.records, i).unwrap();
            assert_eq!(sha256_hex(&body), m.request_sha256, "record {i}");
            n += 1;
        }
    }
    n
}

/// A thread with a tool turn that has two calls, a large message stored as a blob, and a reply.
fn recorded(dir: &Dir) -> (PathBuf, SkeinConfig, Arc<Mutex<Vec<Value>>>) {
    let ws = dir.0.join("ws");
    fs::create_dir_all(&ws).unwrap();
    fs::write(ws.join("notes.txt"), "the notes").unwrap();
    let good = json!({"path": ws.join("notes.txt")}).to_string();
    let missing = json!({"path": ws.join("nope.txt")}).to_string();
    let (url, seen) = serve(vec![
        says("hello"),
        calls(&[("c1", "read", &good), ("c2", "read", &missing)]),
        says("done"),
    ]);
    let cfg = config(&url, &ws);
    let thread = dir.0.join("thread");
    run(&cfg, "a", "hi", &thread).unwrap();
    if cfg!(target_os = "macos") {
        // The confined reader is the skein binary itself, so a permitted read needs the real one.
        let file = dir.0.join("cfg.json");
        fs::write(&file, config_json(&url, &ws)).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_skein"))
            .args(["run", "--op-id", "b", "--prompt", &"long ".repeat(9000), "--config"])
            .arg(&file)
            .arg("--thread")
            .arg(&thread)
            .env("HOME", &dir.0)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    (thread, cfg, seen)
}

#[test]
fn cut_after_any_record_the_thread_goes_on() {
    let dir = Dir::new();
    let (thread, cfg, seen) = recorded(&dir);
    let log = fs::read(thread.join("journal.hlog")).unwrap();
    let offsets = record_offsets(&log);
    assert!(offsets.len() > 5);
    for (n, end) in offsets.iter().enumerate().skip(1) {
        let cut = thread_from(&dir.0.join("cut"), &log[..*end], &thread.join("blobs"));
        let before = seen.lock().unwrap().len();
        // Without a message it either continues, or stops and says why, having sent nothing.
        let (t, _) = journal::read(&cut).unwrap();
        let unanswered = matches!(t.records.last(),
            Some(Record::Intent { effect: Effect::Model(_), .. }));
        assert_eq!(t.last_call_unanswered(), unanswered, "cut after record {n}");
        let stops = unanswered || t.next() == Next::Wait;
        fs::write(cut.join("writer.lock"), "").unwrap();
        let resumed = go(&cfg, "resume", Go::Continue, &cut);
        assert_eq!(resumed.is_err(), stops, "cut after record {n}: {resumed:?}");
        if stops {
            assert_eq!(seen.lock().unwrap().len(), before, "stopping sends nothing");
        }
        if unanswered {
            assert!(resumed.unwrap_err().contains("--resend"));
            go(&cfg, "resend", Go::Resend, &cut).unwrap();
            assert!(seen.lock().unwrap().len() > before);
        }
        // With a message: always.
        run(&cfg, "next", "go on", &cut).unwrap_or_else(|e| panic!("cut after {n}: {e}"));
        assert!(fs::read(cut.join("journal.hlog")).unwrap().starts_with(&log[..*end]));
        assert_rebuilds(&cut);
        // Every tool call the model is shown has exactly one answer, right after it.
        let sent = seen.lock().unwrap().last().unwrap().clone();
        let messages = sent["messages"].as_array().unwrap().clone();
        for (i, m) in messages.iter().enumerate() {
            for (k, c) in m["tool_calls"].as_array().into_iter().flatten().enumerate() {
                assert_eq!(messages[i + 1 + k]["tool_call_id"], c["id"], "cut after record {n}");
            }
        }
    }
}

#[test]
fn cut_at_any_byte_no_record_is_invented() {
    let dir = Dir::new();
    let (thread, ..) = recorded(&dir);
    let log = fs::read(thread.join("journal.hlog")).unwrap();
    let whole = journal::read(&thread).unwrap().0.records;
    let offsets = record_offsets(&log);
    let last = offsets[offsets.len() - 2];
    let cut = thread_from(&dir.0.join("cut"), &log[..last], &thread.join("blobs"));
    for end in last + 1..log.len() {
        fs::write(cut.join("journal.hlog"), &log[..end]).unwrap();
        let (t, tail) = journal::read(&cut).unwrap();
        assert!(matches!(tail, Tail::Torn { offset, .. } if offset == last as u64), "byte {end}");
        assert_eq!(t.records, whole[..whole.len() - 1], "byte {end}");
    }
    assert_eq!(journal::recover(&cut).unwrap(), (log.len() - 1 - last) as u64);
    assert_eq!(journal::read(&cut).unwrap().1, Tail::Clean);
}

#[test]
fn a_changed_byte_is_never_accepted() {
    let dir = Dir::new();
    let (thread, ..) = recorded(&dir);
    let log = fs::read(thread.join("journal.hlog")).unwrap();
    let whole = journal::read(&thread).unwrap().0.records;
    let offsets = record_offsets(&log);
    let (from, to) = (offsets[1], offsets[2]); // an interior record: the first message
    for at in from..to {
        let mut bad = log.clone();
        bad[at] ^= 1;
        fs::write(thread.join("journal.hlog"), &bad).unwrap();
        match journal::read(&thread) {
            Ok((t, Tail::Corrupt { .. })) => assert_eq!(t.records, whole[..1], "byte {at}"),
            Err(_) => {}
            other => panic!("byte {at} changed unnoticed: {other:?}"),
        }
        assert!(journal::recover(&thread).is_err(), "byte {at}: corruption is never truncated");
        assert_eq!(fs::read(thread.join("journal.hlog")).unwrap(), bad);
    }
}

#[test]
fn every_request_is_rebuilt_exactly_and_tool_problems_reach_the_model() {
    let dir = Dir::new();
    let (thread, _, seen) = recorded(&dir);
    let sent = seen.lock().unwrap().clone();
    assert_eq!(assert_rebuilds(&thread), sent.len());
    if cfg!(target_os = "macos") {
        assert!(fs::read_dir(thread.join("blobs")).unwrap().count() > 0, "large record is a blob");
        let messages = sent.last().unwrap()["messages"].as_array().unwrap();
        let answers: Vec<&str> =
            messages.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
        assert!(answers[0].contains("the notes"));
        assert!(answers[1].contains("policy_denied: target_metadata_failed"), "{}", answers[1]);
    }
}

#[test]
fn a_useless_reply_keeps_its_cost_and_the_thread_goes_on() {
    let empty = json!({"model": "mock", "choices": [{"message": {"content": null}}],
                       "usage": {"prompt_tokens": 9, "completion_tokens": 0, "cost": "0.0001"}});
    let error = json!({"error": {"message": "overloaded"}, "usage": {"cost": "0.0001"}});
    let twins = calls(&[("same", "read", "{}"), ("same", "read", "{}")]);
    for (reply, known) in [
        (empty.to_string(), true),
        (error.to_string(), true),
        (twins, true),
        ("<html>oops</html>".into(), false),
    ] {
        let dir = Dir::new();
        let (url, _) = serve(vec![reply.clone(), says("fine now")]);
        let cfg = config(&url, &dir.0);
        let thread = dir.0.join("thread");
        assert!(run(&cfg, "a", "hi", &thread).is_err());
        let (t, _) = journal::read(&thread).unwrap();
        let Some(Record::Receipt { outcome: Outcome::Model(m), .. }) = t.records.last() else {
            panic!("no receipt for {reply}")
        };
        assert_eq!(m.status, ReplyStatus::Failed);
        assert_eq!(m.raw, reply, "the reply is kept as received");
        assert_eq!(matches!(m.billing, BillingOutcome::Settled { .. }), known, "{:?}", m.billing);
        assert!(go(&cfg, "c", Go::Continue, &thread).unwrap_err().contains("--resend"));
        assert_eq!(run(&cfg, "b", "again", &thread).unwrap(), "fine now");
    }
}

#[test]
fn ctrl_c_twice_ends_a_stuck_call_and_the_thread_goes_on() {
    if !cfg!(target_os = "macos") {
        return; // the handler is installed only with tools, which need Seatbelt
    }
    let dir = Dir::new();
    let stuck = TcpListener::bind("127.0.0.1:0").unwrap();
    let file = dir.0.join("cfg.json");
    let write_cfg = |url: &str| {
        let v = json!({"route": {"base_url": url, "model": "mock", "billing": "metered"},
            "tools": {"read": {"enabled": true}}, "policy": {"read_allow": [dir.0]},
            "execution": {"backend": "seatbelt"}});
        fs::write(&file, v.to_string()).unwrap();
    };
    write_cfg(&format!("http://{}/v1", stuck.local_addr().unwrap()));
    let thread = dir.0.join("thread");
    let skein = |prompt: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        c.args(["run", "--config", file.to_str().unwrap(), "--prompt", prompt, "--thread"]);
        c.arg(&thread).env("HOME", &dir.0);
        c
    };
    let mut child = skein("hello").spawn().unwrap();
    let _held = stuck.accept().unwrap(); // the request is in flight and will never be answered
    for _ in 0..2 {
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
        thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(child.wait().unwrap().code(), Some(130));
    assert_eq!(journal::read(&thread).unwrap().0.open_effects().len(), 1);

    let (url, _) = serve(vec![says("back")]);
    write_cfg(&url);
    assert!(skein("still there?").output().unwrap().status.success());
}

#[test]
fn one_writer_and_reading_changes_nothing() {
    let dir = Dir::new();
    let (thread, cfg, _) = recorded(&dir);
    let before = snapshot_dir_tree(&thread).unwrap();
    journal::read(&thread).unwrap();
    journal::export(&thread).unwrap();
    assert_eq!(before, snapshot_dir_tree(&thread).unwrap());
    let _writer = Journal::open(&thread).unwrap();
    assert!(run(&cfg, "x", "hi", &thread).unwrap_err().contains("writer_locked"));
}

#[test]
fn a_record_that_does_not_fit_is_refused_unwritten() {
    let dir = Dir::new();
    let path = dir.0.join("t");
    let mut j = Journal::open(&path).unwrap();
    let before = fs::read(path.join("journal.hlog")).unwrap();
    let orphan = Record::Receipt {
        id: "nobody".into(),
        duration_ms: 0,
        outcome: Outcome::Tool(journal::ToolResult { ran: true, error: None, content: "x".into() }),
    };
    assert!(j.append(orphan).is_err());
    assert_eq!(fs::read(path.join("journal.hlog")).unwrap(), before);
    j.append(Record::Say { text: "still fine".into() }).unwrap();
}

/// Written by the last release before v2, with a tool turn and a message stored as a blob.
#[test]
fn old_threads_are_read_only_and_old_ledgers_stay_valid() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1");
    let dir = Dir::new();
    let thread = dir.0.join("thread");
    fs::create_dir_all(thread.join("blobs")).unwrap();
    fs::copy(old.join("thread/thread.hlog"), thread.join("thread.hlog")).unwrap();
    for b in fs::read_dir(old.join("thread/blobs")).unwrap().flatten() {
        fs::copy(b.path(), thread.join("blobs").join(b.file_name())).unwrap();
    }
    let before = snapshot_dir_tree(&thread).unwrap();

    let out = journal::export(&thread).unwrap();
    assert_eq!((out["format"].as_u64(), out["tail"].as_str()), (Some(1), Some("clean")));
    let records = out["records"].as_array().unwrap();
    assert_eq!(records.len(), 12);
    let text = |i: usize| records[i]["payload"].as_str().unwrap();
    assert_eq!((text(6), text(7)), ("read the notes", "answer 2"));
    assert_eq!(text(10), "long prompt ".repeat(3000));
    assert_eq!(records[1]["payload"]["billing"]["kind"], records[5]["payload"]["billing"]["kind"]);

    let refused = Journal::open(&thread).err().unwrap();
    assert!(refused.contains("skein export"), "{refused}");
    assert_eq!(before, snapshot_dir_tree(&thread).unwrap());

    // A torn old thread still gives up everything before the damage.
    let raw = fs::read(thread.join("thread.hlog")).unwrap();
    fs::write(thread.join("thread.hlog"), &raw[..raw.len() - 10]).unwrap();
    let (events, tail) = v1::read(&thread).unwrap();
    assert_eq!(events.len(), 11);
    assert!(matches!(tail, Tail::Torn { .. }));

    // So does one torn inside the next header, whatever kind of record was being written.
    for torn in [
        "HLOG1 13 x:error dispatch_er",
        "HLOG1 13 x:error dispatch_error x - 0",
        "HLOG1 13 x:intent tool_int",
        "HLOG1 13 x:intent tool_intent x - 0",
        "HLOG1 13 x:receipt tool_rec",
        "HLOG1 13 x:receipt tool_receipt x - 0",
    ] {
        fs::write(thread.join("thread.hlog"), [&raw[..], torn.as_bytes()].concat()).unwrap();
        let (events, tail) = v1::read(&thread).unwrap();
        assert_eq!(events.len(), 12, "{torn}");
        assert!(matches!(tail, Tail::Torn { .. }), "{torn}: {tail:?}");
    }

    // The ledger format did not change, so an existing cap keeps counting.
    let sum = ledger::inspect_readonly(&old.join("ledger")).unwrap();
    assert_eq!((sum.ops.len(), sum.settled_picos.as_picos()), (3, 300_000_000));
}

/// A valid hash proves the bytes, not the meaning. Repair must not touch such a log, and
/// inspecting it must not suggest a repair that cannot work.
#[test]
fn repair_refuses_when_an_earlier_record_is_unusable() {
    let log = |magic: &str, payloads: &[String]| {
        let (mut out, mut prev) = (String::new(), "0".repeat(64));
        for (i, p) in payloads.iter().enumerate() {
            let sha = sha256_hex(format!("{magic}|{}|{prev}|{p}", i + 1).as_bytes());
            out += &format!("{magic} {} {} {prev} {sha}\n{p}\nEND {sha}\n", i + 1, p.len());
            prev = sha;
        }
        out + &format!("{magic} {} ", payloads.len() + 1)
    };
    let reserve = LedgerEntry::Reserve {
        op_id: "x".into(),
        thread_ref: "t".into(),
        candidate_max_picos: PicoUsd::from_picos(50).unwrap(),
        cap_picos_at_reserve: PicoUsd::from_picos(100).unwrap(),
    };
    let settle = |n| LedgerEntry::Settle {
        op_id: "x".into(),
        billing: BillingOutcome::Settled { cost_picos: PicoUsd::from_picos(n).unwrap() },
    };
    let json = |e: &LedgerEntry| serde_json::to_string(e).unwrap();
    let garbage = vec!["{not-json".to_string()];
    let settled_twice = vec![json(&reserve), json(&settle(10)), json(&settle(20))];

    let dir = Dir::new();
    let ledger_log = dir.0.join("ledger.hlog");
    for payloads in [&garbage, &settled_twice] {
        let bytes = log("HLED1", payloads);
        fs::write(&ledger_log, &bytes).unwrap();
        let seen = ledger::inspect_readonly(&dir.0).unwrap_err();
        assert!(seen.contains("corrupt") && !seen.contains("skein recover"), "{seen}");
        assert!(ledger::recover_ledger(&dir.0).unwrap_err().contains("corrupt"));
        assert_eq!(fs::read_to_string(&ledger_log).unwrap(), bytes);
    }
    // Control: the same history without the second settlement is repaired.
    fs::write(&ledger_log, log("HLED1", &settled_twice[..2])).unwrap();
    assert!(ledger::inspect_readonly(&dir.0).unwrap_err().contains("skein recover"));
    ledger::recover_ledger(&dir.0).unwrap();
    assert_eq!(ledger::inspect_readonly(&dir.0).unwrap().settled_picos.as_picos(), 10);

    let bytes = log("HJNL2", &garbage);
    fs::write(dir.0.join("journal.hlog"), &bytes).unwrap();
    assert!(journal::recover(&dir.0).is_err());
    assert_eq!(fs::read_to_string(dir.0.join("journal.hlog")).unwrap(), bytes);
}
