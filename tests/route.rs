//! Where requests may go, which key they carry, and which replies are accepted.
//! Offline: every request goes to a mock on this machine.

use serde_json::{json, Value};
use skein::config::SkeinConfig;
use skein::credential::read_key;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, RunOutcome};
use skein::http_client::{kept_out, refused_cost, Api, ReplyStatus};
use skein::journal::{self, Outcome, Record};
use skein::money::BillingOutcome;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// As the program does it, with the anchors beside the thread. A test that restores a thread and
/// deletes that folder plays a different computer.
fn execute_run(
    cfg: &SkeinConfig,
    op_id: &str,
    go: Go,
    thread: Option<&Path>,
    crash: CrashStep,
    cancel: CancelBoundary,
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
        let p = std::env::temp_dir().join(format!("skein-route-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p.canonicalize().unwrap())
    }
    fn file(&self, name: &str, mode: u32, content: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, content).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
        p
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Answers each request with the next (content type, body), repeating the last.
/// Records each request whole, headers included.
fn serve(replies: Vec<(&'static str, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_status(200, replies)
}

fn serve_status(status: u16, replies: Vec<(&'static str, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_each(replies.into_iter().map(|(kind, body)| (format!("{status} X\r\ncontent-type: {kind}"), body)).collect())
}

/// Each with its status and its headers.
fn serve_each(replies: Vec<(String, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
            loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf);
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let len = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0usize);
                if body.len() >= len {
                    break;
                }
            }
            let mut log = log.lock().unwrap();
            let (head, body) = replies.get(log.len()).or(replies.last()).unwrap();
            log.push(String::from_utf8(buf).unwrap());
            let _ = write!(s, "HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, seen)
}

fn body_of(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

fn reply(model: &str, text: &str) -> (&'static str, String) {
    let v = json!({"model": model,
        "choices": [{"message": {"content": text}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}});
    ("application/json", v.to_string())
}

/// A stream of these chunks, then usage, then the end marker.
fn stream(chunks: &[Value]) -> (&'static str, String) {
    let usage = json!({"model": "mock", "choices": [],
        "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}});
    let mut out = String::new();
    for c in chunks.iter().chain([&usage]) {
        out += &format!("data: {c}\n\n");
    }
    ("text/event-stream", out + "data: [DONE]\n\n")
}

fn delta(delta: Value, finish: Value) -> Value {
    json!({"model": "mock", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
}

fn with_view(mut cfg: Value, folder: &Path) -> Value {
    cfg["view"] = json!({"read": [folder]});
    cfg["limits"] = json!({"max_requests": 4, "max_tool_calls": 4});
    cfg
}

fn ask(cfg: &Value, op: &str, thread: &Path) -> Result<RunOutcome, String> {
    let cfg = SkeinConfig::parse_strict_json(&cfg.to_string())?;
    execute_run(&cfg, op, Go::Say("hi"), Some(thread), CrashStep::None, CancelBoundary::None)
}

fn last_reply(thread: &Path) -> skein::http_client::ModelReply {
    let (t, _) = journal::read(thread).unwrap();
    match t.records.last() {
        Some(Record::Receipt { outcome: Outcome::Model(m), .. }) => *m.clone(),
        other => panic!("not a model receipt: {other:?}"),
    }
}

#[test]
fn a_route_says_where_it_goes_and_how_it_is_paid() {
    let key = "/keys/provider";
    let pinned = json!({"base_url": "https://openrouter.ai/api/v1", "model": "m",
        "billing": "metered", "credential_file": key,
        "provider_only": ["cloudflare"], "expected_response_provider": "Cloudflare"});
    let change = |pairs: &[(&str, Value)]| {
        let mut r = pinned.clone();
        for (k, v) in pairs {
            match v {
                Value::Null => drop(r.as_object_mut().unwrap().remove(*k)),
                v => r[*k] = v.clone(),
            }
        }
        SkeinConfig::parse_strict_json(&json!({"route": r}).to_string()).map(|_| ())
    };
    let other = |url: &str| ("base_url", json!(url));
    assert_eq!(change(&[]), Ok(()));
    // OpenRouter is told what program asks, without a public page about it. Nobody else is.
    let told = |url: &str| {
        let mut r = pinned.clone();
        r["base_url"] = json!(url);
        let cfg = SkeinConfig::parse_strict_json(&json!({"route": r}).to_string()).unwrap();
        skein::http_client::attribution(&cfg.route)
    };
    // It may answer with the date of the model, which is no other model. Elsewhere it would be.
    let is = |url: &str, answered: &str| {
        let mut r = pinned.clone();
        r["base_url"] = json!(url);
        SkeinConfig::parse_strict_json(&json!({"route": r}).to_string()).unwrap().route.is_model(answered)
    };
    let there = "https://openrouter.ai/api/v1";
    assert!(is(there, "m") && is(there, "m-20261221") && is("https://provider.example/v1", "m"));
    assert!(!is("https://provider.example/v1", "m-20261221"));
    for other in ["", "m-", "m-mini", "m-2026122", "m-20261221-x", "m20261221", "n"] {
        assert!(!is(there, other), "{other}");
    }
    let names = told(there);
    assert!(
        names.contains(&("X-OpenRouter-Title", "Skein")) && names.contains(&("X-OpenRouter-App-Visibility", "hidden"))
    );
    assert!(told("https://provider.example/v1").is_empty() && told("https://openrouter.ai.example/v1").is_empty());
    assert_eq!(change(&[other("https://provider.example/v1"), ("provider_only", Value::Null)]), Ok(()));
    let local = [other("http://127.0.0.1:9/v1"), ("billing", json!("local"))];
    assert_eq!(change(&local), Ok(()));
    assert_eq!(change(&[("reasoning_effort", json!("low")), ("efforts", json!(["low"]))]), Ok(()));

    for (pairs, why) in [
        (vec![("billing", Value::Null)], "missing field `billing`"),
        (vec![("billing", json!("free"))], "unknown variant"),
        (vec![("billing", json!("local"))], "only for loopback"),
        (vec![other("http://provider.example/v1")], "https"),
        (vec![other("https:///v1")], "name a host"),
        (vec![("provider_only", json!([" "]))], "blank"),
        (vec![("expected_response_provider", json!(""))], "blank"),
        (vec![("expected_response_model", json!(""))], "blank"),
        (vec![("reasoning_effort", json!("LOW"))], "plain word"),
        (
            vec![
                other("https://provider.example/v1"),
                ("provider_only", Value::Null),
                ("reasoning_effort", json!("low")),
            ],
            "needs route.efforts",
        ),
        (vec![("credential_file", Value::Null)], "credential_file"),
        (vec![("credential_file", json!("keys/provider"))], "absolute"),
        (vec![("provider_only", Value::Null)], "provider_only"),
        (
            vec![other("https://provider.example/v1"), ("provider_only", Value::Null), ("prompt_cache", json!(true))],
            "prompt_cache",
        ),
        (vec![("expected_response_provider", Value::Null)], "expected_response_provider"),
        (vec![other("https://OpenRouter.ai:443/v1"), ("provider_only", Value::Null)], "provider_only"),
        (vec![other("https://openrouter.ai./v1"), ("provider_only", Value::Null)], "provider_only"),
        (vec![("api_key_env", json!("KEY"))], "unknown field"),
        (vec![("allow_fallbacks", json!(false))], "unknown field"),
        (vec![("verified_free_or_local", json!(true))], "unknown field"),
    ] {
        let err = change(&pairs).expect_err(why);
        assert!(err.contains(why), "{pairs:?}: {err}");
    }
    // Spellings that another URL parser reads as openrouter.ai, or as another host.
    for odd in [
        "https://openrouter%2eai/api/v1",
        "https://openrouter.ai\t/api/v1",
        "https://openrouter.ai\n/api/v1",
        "https://openrouter.ai\\../api/v1",
        "https://openrouter\u{3002}ai/api/v1",
        "https://open\u{ad}router.ai/api/v1",
        "https://user@provider.example/v1",
        "https://provider.example/v1?x=y",
        "https://provider.example/v1/../v2",
        "http://127.0.0.1\\@provider.example/v1",
    ] {
        let err = change(&[other(odd), ("provider_only", Value::Null)]).expect_err(odd);
        assert!(err.contains("plain path"), "{odd:?}: {err}");
    }
}

#[test]
fn a_key_file_is_private_and_holds_one_key() {
    let dir = Dir::new();
    let good = dir.file("good", 0o600, "sk-secret\n");
    assert_eq!(read_key(good.to_str().unwrap()).unwrap(), "sk-secret");

    symlink(&good, dir.0.join("link")).unwrap();
    let pipe = std::ffi::CString::new(dir.0.join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    dir.file("group", 0o640, "sk-secret");
    dir.file("world", 0o604, "sk-secret");
    dir.file("empty", 0o600, " \n");
    dir.file("two", 0o600, "sk-secret\nsk-other");
    dir.file("huge", 0o600, &"k".repeat(70_000));
    dir.file("short", 0o600, "sk-1234");
    dir.file("quoted", 0o600, "\"sk-secret\"");
    for name in ["short", "quoted", "link", "pipe", "group", "world", "empty", "two", "huge", "missing", "."] {
        let err = read_key(dir.0.join(name).to_str().unwrap()).expect_err(name);
        assert!(!err.contains("sk-"), "{name}: {err}");
    }
}

#[test]
fn the_key_is_sent_and_kept_nowhere_else() {
    let dir = Dir::new();
    let key = dir.file("key.txt", 0o600, "sk-secret\n");
    let read_it = json!({"model": "mock", "choices": [{"message": {"content": null, "tool_calls": [
        {"id": "a", "type": "function", "function": {"name": "exec",
            "arguments": json!({"command": format!("cat {}", key.display())}).to_string()}}]}}],
        "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}});
    let (url, seen) = serve(vec![("application/json", read_it.to_string()), reply("mock", "done")]);
    let route = json!({"route": {"base_url": url, "model": "mock", "billing": "metered",
        "credential_file": key}});
    let thread = dir.0.join("thread");
    // The model asks for the key file itself, inside a folder it may read.
    let cfg = if cfg!(target_os = "macos") { with_view(route, &dir.0) } else { route };
    let result = ask(&cfg, "a", &thread);

    let seen = seen.lock().unwrap();
    assert!(seen[0].contains("Authorization: Bearer sk-secret\r\n"), "{}", seen[0]);
    if cfg!(target_os = "macos") {
        assert_eq!(result.unwrap().assistant_text, "done");
        let second = body_of(&seen[1]).to_string();
        assert!(second.contains("Operation not permitted"), "{second}");
    }
    for request in seen.iter() {
        assert!(!body_of(request).to_string().contains("sk-secret"));
    }
    let log = fs::read_to_string(thread.join(journal::FILE)).unwrap();
    assert!(!log.contains("sk-secret"));
}

#[test]
fn a_reply_that_repeats_the_key_is_discarded_but_its_cost_kept() {
    let dir = Dir::new();
    let key = dir.file("key.txt", 0o600, "sk-secret");
    let split = |a: &str, b: &str| {
        stream(&[delta(json!({"content": a}), Value::Null), delta(json!({"content": b}), json!("stop"))])
    };
    let escaped = |r: (&'static str, String)| (r.0, r.1.replace("sk-secret", "\\u0073k-secret"));
    for (n, (status, body)) in [
        (200, reply("mock", "your key is sk-secret")),
        (200, escaped(reply("mock", "your key is sk-secret"))),
        (200, split("your key is sk-", "secret")),
        (200, reply("sk-secret", "x")),
        (400, ("application/json", json!({"error": "bad key sk-secret"}).to_string())),
        (400, escaped(("application/json", json!({"error": "bad key sk-secret"}).to_string()))),
        (400, ("text/plain", "bad key sk-secret".to_string())),
    ]
    .into_iter()
    .enumerate()
    {
        let is_stream = body.0 == "text/event-stream";
        let (url, _) = serve_status(status, vec![body]);
        let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered",
            "credential_file": key, "stream": is_stream}});
        let thread = dir.0.join(format!("t{n}"));
        let err = ask(&cfg, "a", &thread).unwrap_err();
        assert!(err.contains("discarded"), "{n}: {err}");
        let kept = last_reply(&thread);
        assert_eq!(kept.http_status, Some(status));
        assert_eq!((kept.raw.as_str(), kept.text.as_str()), ("", ""), "{n}");
        if status == 200 {
            assert_eq!(kept.status, ReplyStatus::Failed);
            assert!(matches!(kept.billing, BillingOutcome::Settled { .. }), "{n}: {kept:?}");
        } else {
            assert_eq!(kept.status, ReplyStatus::Refused);
        }
        let log = fs::read_to_string(thread.join(journal::FILE)).unwrap();
        assert!(!log.contains("k-secret"), "{n}: {log}");
    }
}

#[test]
fn a_reply_from_another_model_is_refused_and_its_cost_kept() {
    let dir = Dir::new();
    let nameless = json!({"choices": [{"message": {"content": "x"}}],
        "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}});
    for (n, bad) in [reply("mock-mini", "no"), reply("Mock", "no"), ("application/json", nameless.to_string())]
        .into_iter()
        .enumerate()
    {
        let (url, seen) = serve(vec![bad, reply("mock", "yes")]);
        let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered"}});
        let thread = dir.0.join(format!("t{n}"));
        assert!(ask(&cfg, "a", &thread).unwrap_err().contains("model_mismatch"));
        let kept = last_reply(&thread);
        assert_eq!(kept.status, ReplyStatus::Failed);
        assert!(matches!(kept.billing, BillingOutcome::Settled { .. }), "{:?}", kept.billing);
        assert_eq!(ask(&cfg, "b", &thread).unwrap().assistant_text, "yes");
        let sent = body_of(&seen.lock().unwrap()[1])["messages"].clone();
        assert_eq!(sent.as_array().unwrap().len(), 2, "the refused reply is not shown again");
    }
    // A provider that reports a longer name can be pinned to it.
    let (url, _) = serve(vec![reply("mock-2026-12", "yes")]);
    let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered",
        "expected_response_model": "mock-2026-12"}});
    assert_eq!(ask(&cfg, "a", &dir.0.join("alias")).unwrap().assistant_text, "yes");
}

#[test]
fn a_redirect_is_never_an_answer() {
    let dir = Dir::new();
    let (url, seen) = serve_status(302, vec![reply("mock", "looks fine")]);
    let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered"}});
    let thread = dir.0.join("thread");
    assert!(ask(&cfg, "a", &thread).unwrap_err().contains("HTTP 302"));
    assert_eq!(last_reply(&thread).status, ReplyStatus::Refused);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn tool_calls_arrive_whole_over_a_stream() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = Dir::new();
    dir.file("one.txt", 0o600, "FIRST");
    dir.file("two.txt", 0o600, "SECOND");
    let one = json!({"command": "cat one.txt"}).to_string();
    let two = json!({"command": "cat two.txt"}).to_string();
    let piece = |i: u64, id: Value, name: Value, args: &str| {
        delta(
            json!({"tool_calls": [{"index": i, "id": id, "type": "function",
                "function": {"name": name, "arguments": args}}]}),
            Value::Null,
        )
    };
    let calls = stream(&[
        piece(0, json!("a"), json!("exec"), ""),
        piece(1, json!("b"), json!("exec"), &two[..5]),
        piece(0, Value::Null, Value::Null, &one[..9]),
        piece(1, Value::Null, Value::Null, &two[5..]),
        piece(0, Value::Null, Value::Null, &one[9..]),
        delta(json!({}), json!("tool_calls")),
    ]);
    let answer =
        stream(&[delta(json!({"content": "do"}), Value::Null), delta(json!({"content": "ne"}), json!("stop"))]);
    let (url, seen) = serve(vec![calls, answer]);
    let cfg =
        with_view(json!({"route": {"base_url": url, "model": "mock", "billing": "metered", "stream": true}}), &dir.0);
    let file = dir.file("cfg.json", 0o600, &cfg.to_string());
    let out = std::process::Command::new(Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/run"))
        .args(["--no-store", "--prompt", "hi", "--config"])
        .arg(file)
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && shown.contains("done"), "{shown}{out:?}");
    let messages = body_of(&seen.lock().unwrap()[1])["messages"].clone();
    for (id, content) in [("a", "FIRST"), ("b", "SECOND")] {
        let m = messages.as_array().unwrap().iter().find(|m| m["tool_call_id"] == id).unwrap();
        assert!(m["content"].as_str().unwrap().contains(content), "{m}");
    }
}

/// Writing to the cache costs more than not using it, so only a route that says so asks for it.
#[test]
fn a_prompt_cache_is_asked_for_only_where_the_route_says_so() {
    let dir = Dir::new();
    let (url, seen) = serve(vec![reply("mock", "one")]);
    let route = |more: Value| {
        let mut r = json!({"base_url": url, "model": "mock", "billing": "metered", "provider_only": ["anthropic"]});
        r.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"route": r})
    };
    let thread = dir.0.join("t");
    // It can be added to a route that a thread already uses.
    ask(&route(json!({})), "a", &thread).unwrap();
    ask(&route(json!({"prompt_cache": true})), "b", &thread).unwrap();
    let bodies: Vec<Value> = seen.lock().unwrap().iter().map(|r| body_of(r)).collect();
    assert_eq!(bodies[0].get("cache_control"), None);
    assert_eq!(bodies[1]["cache_control"], json!({"type": "ephemeral"}));
    assert!(!bodies[1]["messages"].to_string().contains("cache_control"));
}

/// Claude over OpenRouter: the effort is sent so that no provider can drop it in silence, and the
/// reasoning goes back as it came, to the model it came from and to no other.
#[test]
fn an_effort_is_sent_and_reasoning_goes_back_to_its_model_only() {
    let dir = Dir::new();
    let think = |v: Value| delta(json!({"reasoning_details": [v]}), Value::Null);
    let first = stream(&[
        think(
            json!({"type": "reasoning.text", "index": 0, "text": "Let me ", "signature": null, "format": "anthropic-claude-v1"}),
        ),
        think(json!({"type": "reasoning.text", "index": 0, "text": "think."})),
        think(json!({"type": "reasoning.text", "index": 0, "signature": "signed"})),
        think(json!({"type": "reasoning.encrypted", "index": 1, "data": "opaque"})),
        delta(json!({"content": "one"}), json!("stop")),
    ]);
    let (url, seen) = serve(vec![first, reply("mock", "two"), reply("else", "three")]);
    let route = |model: &str| {
        json!({"route": {"base_url": url, "model": model, "billing": "metered", "stream": true,
        "provider_only": ["anthropic"], "reasoning_effort": "low", "efforts": ["low"]}})
    };
    let thread = dir.0.join("t");
    ask(&route("mock"), "a", &thread).unwrap();
    ask(&route("mock"), "b", &thread).unwrap();
    ask(&route("else"), "c", &thread).unwrap();
    let bodies: Vec<Value> = seen.lock().unwrap().iter().map(|r| body_of(r)).collect();
    assert_eq!(bodies[0]["reasoning"], json!({"effort": "low"}));
    assert_eq!(
        bodies[0]["provider"],
        json!({"only": ["anthropic"], "allow_fallbacks": false, "require_parameters": true})
    );
    // Where it is on unless switched off, it would cut out the middle of a long conversation.
    assert_eq!(bodies[0]["plugins"], json!([{"id": "context-compression", "enabled": false}]));
    let answer =
        |b: &Value| b["messages"].as_array().unwrap().iter().find(|m| m["role"] == "assistant").unwrap().clone();
    assert_eq!(
        answer(&bodies[1])["reasoning_details"],
        json!([
            {"type": "reasoning.text", "index": 0, "text": "Let me think.", "signature": "signed", "format": "anthropic-claude-v1"},
            {"type": "reasoning.encrypted", "index": 1, "data": "opaque"},
        ])
    );
    assert_eq!(answer(&bodies[2]), json!({"role": "assistant", "content": "one"}));
    // What was sent can still be rebuilt from the record.
    let (t, _) = journal::read(&thread).unwrap();
    let sent = t.records.iter().enumerate().filter(|(_, r)| matches!(r, Record::Intent { .. }));
    for ((i, _), body) in sent.zip(&bodies) {
        assert_eq!(&serde_json::from_slice::<Value>(&journal::rebuild_request(&t.records, i).unwrap()).unwrap(), body);
    }
}

/// DeepSeek itself: once there are tools, it refuses a history in which a reply lacks its reasoning.
#[test]
fn deepseek_gets_the_reasoning_of_every_reply_back() {
    let dir = Dir::new();
    let think = |t: &str| delta(json!({"content": null, "reasoning_content": t}), Value::Null);
    let said = |model: &str, message: Value| {
        let v = json!({"model": model, "choices": [{"message": message, "finish_reason": "stop"}]});
        ("application/json", v.to_string())
    };
    let hello = " Let me\n think: \u{201c}x\u{201d} ";
    let mut first = stream(&[
        delta(json!({"role": "assistant", "content": ""}), Value::Null),
        think(" Let me\n"),
        think(" think: \u{201c}x\u{201d} "),
        delta(json!({"content": "one"}), json!("stop")),
    ]);
    first.1 = first.1.replace("\"mock\"", "\"deepseek-flash\"");
    let both = json!({"content": "four", "reasoning_content": "twice",
        "reasoning_details": [{"type": "reasoning.text", "text": "twice"}]});
    let (url, seen) = serve(vec![
        first,
        said("deepseek-flash", json!({"content": "two"})),
        said("other", json!({"content": "three", "reasoning_content": "my own"})),
        said("other", both),
        said("deepseek-flash", json!({"content": "five", "reasoning_content": "again"})),
        said("other", json!({"content": "six"})),
    ]);
    let thread = dir.0.join("t");
    let models = ["deepseek-flash", "deepseek-flash", "other", "other", "deepseek-flash", "other"];
    for (n, model) in models.into_iter().enumerate() {
        let route = json!({"route": {"base_url": url, "model": model, "billing": "local", "stream": n == 0,
            "efforts": ["low", "max"], "reasoning_effort": "max"}});
        ask(&with_view(route, &dir.0), &format!("op{n}"), &thread).unwrap_or_else(|e| panic!("{n}: {e}"));
    }
    let bodies: Vec<Value> = seen.lock().unwrap().iter().map(|r| body_of(r)).collect();
    let back = |b: &Value| -> Vec<Value> {
        let messages = b["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "assistant");
        messages.map(|m| m["reasoning_content"].clone()).collect()
    };
    // To the letter, to its own model, and nothing made up.
    assert_eq!(back(&bodies[1]), [json!(hello)]);
    assert_eq!(back(&bodies[3]), [Value::Null, Value::Null, json!("my own")]);
    assert_eq!(back(&bodies[4]), [json!(hello), Value::Null, Value::Null, Value::Null]);
    // What came in both forms goes back in one.
    let last = &bodies[5]["messages"];
    let fourth = last.as_array().unwrap().iter().find(|m| m["content"] == "four").unwrap();
    assert!(fourth["reasoning_details"].is_array() && fourth.get("reasoning_content").is_none(), "{fourth}");
    // Outside OpenRouter an effort has this name.
    assert!(bodies[0]["reasoning_effort"] == "max" && bodies[0].get("reasoning").is_none());
    assert!(bodies[0].get("provider").is_none());
    let (t, _) = journal::read(&thread).unwrap();
    let sent = t.records.iter().enumerate().filter(|(_, r)| matches!(r, Record::Intent { .. }));
    for ((i, _), body) in sent.zip(&bodies) {
        assert_eq!(&serde_json::from_slice::<Value>(&journal::rebuild_request(&t.records, i).unwrap()).unwrap(), body);
    }
    // At DeepSeek's own address, a reply that has none says so, whoever wrote it.
    let params = json!({"model": "deepseek-flash"});
    let there = journal::request(Api::Chat, "https://api.deepseek.com/v1", None, &params, &t.records).unwrap();
    let all = back(&serde_json::from_slice(&there).unwrap());
    assert_eq!(all, [json!(hello), json!(""), json!(""), json!(""), json!("again"), json!("")]);
}

/// Only a clear word that it is busy is waited out, a few times, and only where that costs nothing.
#[test]
fn a_busy_provider_is_asked_again_and_a_lost_answer_is_not() {
    let dir = Dir::new();
    let no =
        |status: u16, more: &str| (format!("{status} X{more}"), json!({"error": {"message": "slow down"}}).to_string());
    let soon = "\r\nretry-after: 1";
    let yes = || ("200 OK\r\ncontent-type: application/json".to_string(), reply("mock", "ok").1);
    let run = |name: &str, billing: &str, replies: Vec<(String, String)>| {
        let (url, seen) = serve_each(replies);
        let route = json!({"route": {"base_url": url, "model": "mock", "billing": billing}});
        let thread = dir.0.join(name);
        let done = ask(&route, "a", &thread);
        let sent: Vec<Value> = seen.lock().unwrap().iter().map(|r| body_of(r)).collect();
        assert!(sent.iter().all(|b| *b == sent[0]), "{name}: the same words each time");
        let waits: Vec<Option<u64>> = (journal::read(&thread).unwrap().0.records.iter())
            .filter_map(|r| match r {
                Record::Receipt { outcome: Outcome::Model(m), .. } => Some(m.again_in),
                _ => None,
            })
            .collect();
        assert_eq!(waits.len(), sent.len(), "{name}: each is on record");
        (done.map(|d| d.assistant_text), waits)
    };
    // Even a turn that may send one request only.
    let (said, waits) = run("busy", "local", vec![no(503, soon), no(429, soon), yes()]);
    assert_eq!((said.unwrap().as_str(), waits), ("ok", vec![Some(1), Some(1), None]));
    // It names no time.
    let (said, waits) = run("mute", "local", vec![no(503, ""), yes()]);
    assert_eq!((said.unwrap().as_str(), waits), ("ok", vec![Some(2), None]));
    let (said, waits) = run("always", "local", vec![no(429, soon)]);
    assert!(said.unwrap_err().contains("HTTP 429: slow down"));
    assert_eq!(waits, [Some(1), Some(1), Some(1), None]);
    let (said, waits) = run("long", "local", vec![no(429, "\r\nretry-after: 3600"), yes()]);
    let said = said.unwrap_err();
    assert!(said.contains("slow down; it wants to be asked again in 3600 seconds"), "{said}");
    assert_eq!(waits, [None]);
    for (name, billing, refusal) in [
        ("useless", "local", no(429, "\r\nx-should-retry: false")),
        ("broken", "local", no(500, soon)),
        ("a date", "local", no(429, "\r\nretry-after: Wed, 01 Jan 2031 00:00:00 GMT")),
        // Nobody has said what that cost.
        ("paid", "metered", no(429, soon)),
    ] {
        let (said, waits) = run(name, billing, vec![refusal, yes()]);
        assert!(said.is_err() && waits == [None], "{name}: {waits:?}");
    }
}

/// The brakes of a role hold for these as for any request.
#[test]
fn asking_a_busy_provider_again_stays_within_the_limits() {
    let dir = Dir::new();
    let busy = || ("503 X\r\nretry-after: 1".to_string(), String::new());
    let run = |name: &str, timeout: u64, limits: Value| {
        let (url, seen) = serve_each(vec![busy()]);
        let route = json!({"base_url": url, "model": "mock", "billing": "local", "timeout_seconds": timeout});
        let cfg = json!({"route": route, "view": {"read": [dir.0]}, "limits": limits});
        let error = ask(&cfg, "a", &dir.0.join(name)).unwrap_err();
        assert!(error.contains("HTTP 503"), "it says what was wrong: {error}");
        let n = seen.lock().unwrap().len();
        n
    };
    assert_eq!(run("two", 90, json!({"max_requests": 2, "max_tool_calls": 4})), 2);
    // Too little time would be left for an answer.
    assert_eq!(run("late", 90, json!({"max_requests": 9, "max_tool_calls": 4, "max_wall_seconds": 20})), 1);
}

/// What a provider says about it may be no more than "User not found."
#[test]
fn a_refused_key_is_told_with_what_helps() {
    let dir = Dir::new();
    let folder = dir.0.join(".config/skein");
    fs::create_dir_all(&folder).unwrap();
    for (name, helps) in [
        ("openrouter.key", "was refused (User not found.); save another with: skein login openrouter"),
        ("own.key", "own.key was refused (User not found.)"),
    ] {
        let key = dir.file(&format!(".config/skein/{name}"), 0o600, "sk-planted-key\n");
        let body = json!({"error": {"message": "User not found.", "code": 401}}).to_string();
        let (url, _) = serve_status(401, vec![("application/json", body)]);
        let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered", "credential_file": key}});
        let error = ask(&cfg, "a", &dir.0.join(format!("{name}.thread"))).unwrap_err();
        assert!(error.contains(helps), "{error}");
    }
}

#[test]
fn a_refusal_by_openrouter_cost_nothing_and_one_by_others_is_unknown() {
    let route = |url: &str| {
        let r = json!({"base_url": url, "model": "m", "billing": "metered", "credential_file": "/keys/one",
            "provider_only": ["acme"], "expected_response_provider": "Acme"});
        SkeinConfig::parse_strict_json(&json!({"route": r}).to_string()).unwrap().route
    };
    let (mut there, elsewhere) = (route("https://openrouter.ai/api/v1"), route("https://provider.example/v1"));
    let policy = "No endpoints found matching your data policy";
    assert_eq!(kept_out(&there, policy), "");
    there.request.insert("provider".into(), json!({"data_collection": "deny"}));
    assert!(kept_out(&there, policy).contains("data_collection in its file") && kept_out(&there, "busy").is_empty());
    for status in [400, 401, 402, 403, 404, 408, 429, 500, 502, 503, 504] {
        // These may have begun with an answer.
        let open = [408, 500, 502, 504].contains(&status);
        let zero = matches!(refused_cost(&there, status), BillingOutcome::VerifiedZero { .. });
        assert_eq!(zero, !open, "{status}");
        assert!(matches!(refused_cost(&elsewhere, status), BillingOutcome::Unknown { .. }), "{status}");
    }
}

#[test]
fn a_reply_of_reasoning_alone_is_no_answer() {
    let dir = Dir::new();
    let first = stream(&[
        delta(json!({"role": "assistant", "content": ""}), Value::Null),
        delta(json!({"reasoning_content": "Hm."}), json!("stop")),
    ]);
    let (url, _) = serve(vec![first]);
    let route = json!({"route": {"base_url": url, "model": "mock", "billing": "metered", "stream": true}});
    let thread = dir.0.join("t");
    assert!(ask(&route, "a", &thread).unwrap_err().contains("came back empty"));
    // It was paid for all the same.
    let r = last_reply(&thread);
    assert!(matches!(r.billing, BillingOutcome::Settled { .. }), "{:?}", r.billing);
}

#[test]
fn a_reply_cut_short_or_malformed_is_not_an_answer() {
    let dir = Dir::new();
    let call = |index: Value, id: &str| {
        delta(
            json!({"tool_calls": [{"index": index, "id": id,
                "function": {"name": "read", "arguments": "{}"}}]}),
            Value::Null,
        )
    };
    let cut = json!({"model": "mock", "choices": [{"message": {"content": "half"},
        "finish_reason": "length"}],
        "usage": {"prompt_tokens": 9, "completion_tokens": 3, "cost": "0.0001"}});
    for (n, (bad, why)) in [
        (("application/json", cut.to_string()), "cut short: length"),
        (stream(&[delta(json!({"content": "half"}), json!("length"))]), "cut short: length"),
        (stream(&[call(json!(0), "a"), call(json!(0), "b")]), "id changed part way"),
        (stream(&[call(json!(0), "a"), call(json!(1), "a")]), "used twice"),
        (stream(&[call(Value::Null, "a")]), "missing index"),
        // A later good ending or a later right name does not repair a reply.
        (
            stream(&[delta(json!({"content": "half"}), json!("length")), delta(json!({}), json!("stop"))]),
            "cut short: length",
        ),
        (stream(&[json!({"model": "other", "choices": [{"delta": {"content": "x"}}]})]), "model changed part way"),
        (
            stream(&[
                json!({"model": "mock", "provider": "A", "choices": [{"delta": {"content": "x"}}]}),
                json!({"model": "mock", "provider": "B", "choices": []}),
            ]),
            "provider changed part way",
        ),
        (stream(&[delta(json!({"content": "x"}), json!("new_kind_of_failure"))]), "cut short"),
        (stream(&[delta(json!({"tool_calls": {"index": 0}}), Value::Null)]), "expected array"),
        (
            stream(&[
                call(json!(0), "a"),
                delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": 5}}]}), Value::Null),
            ]),
            "arguments is not text",
        ),
        (
            stream(&[delta(
                json!({"tool_calls": [{"index": 0, "id": "a", "type": 5,
                    "function": {"name": "read", "arguments": "{}"}}]}),
                Value::Null,
            )]),
            "type is not text",
        ),
        (("application/json", cut.to_string().replace("\"length\"", "[\"stop\"]")), "finish_reason is not text"),
    ]
    .into_iter()
    .enumerate()
    {
        let is_stream = bad.0 == "text/event-stream";
        let (url, _) = serve(vec![bad]);
        let cfg = json!({"route": {"base_url": url, "model": "mock", "billing": "metered",
            "stream": is_stream}});
        let thread = dir.0.join(format!("t{n}"));
        let err = ask(&cfg, "a", &thread).unwrap_err();
        assert!(err.contains(why), "{why}: {err}");
        assert_eq!(last_reply(&thread).status, ReplyStatus::Failed, "{why}");
    }
}

/// Claude refuses its own reasoning once the prompt or the tools before it are different.
#[test]
fn a_claude_thread_goes_on_after_its_tools_changed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for (n, stream) in listener.incoming().enumerate() {
            let mut s = stream.unwrap();
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 65_536]);
            let body = loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let whole = String::from_utf8_lossy(&buf).into_owned();
                if let Some(v) = whole.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str::<Value>(b).ok()) {
                    break v;
                }
            };
            let mut log = log.lock().unwrap();
            // Its signature names the tools and the prompt it was written under.
            let bound = json!([body["tools"], body["messages"][0]]).to_string();
            let sent = body["messages"].as_array().unwrap().iter().flat_map(|m| m["reasoning_details"].as_array());
            let sound = body["model"] != "claude" || sent.flatten().all(|r| r["signature"] == bound);
            let model = body["model"].clone();
            log.push(body);
            let (status, reply) = if sound {
                let message = json!({"content": format!("a{n}"),
                    "reasoning_details": [{"type": "reasoning.text", "text": "hm", "signature": bound}]});
                (200, json!({"model": model, "choices": [{"message": message, "finish_reason": "stop"}]}))
            } else {
                (400, json!({"error": {"message": "thinking is bound to a different conversation"}}))
            };
            let reply = reply.to_string();
            let head = "content-type: application/json\r\nconnection: close";
            let _ = write!(s, "HTTP/1.1 {status} X\r\n{head}\r\ncontent-length: {}\r\n\r\n{reply}", reply.len());
        }
    });
    let dir = Dir::new();
    let thread = dir.0.join("t");
    let with = |model: &str, max: usize| {
        json!({"route": {"base_url": url, "model": model, "billing": "local"}, "system_prompt": "Be brief.",
            "view": {"read": [dir.0], "max_output_bytes": max}})
    };
    // The third goes back to the first settings: what lies before the change stays out all the same.
    for (n, max) in [4096, 4096, 8192, 8192, 4096, 4096].into_iter().enumerate() {
        ask(&with("claude", max), &format!("op{n}"), &thread).unwrap();
    }
    // Any other model gets back what it wrote.
    let other = dir.0.join("other");
    for (n, max) in [4096, 8192].into_iter().enumerate() {
        ask(&with("gemini", max), &format!("op{n}"), &other).unwrap();
    }
    let seen = seen.lock().unwrap();
    let kept = |body: &Value| -> Vec<bool> {
        let messages = body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "assistant");
        messages.map(|m| m["reasoning_details"].is_array()).collect()
    };
    assert_eq!(kept(&seen[1]), [true]);
    assert_eq!(kept(&seen[2]), [false, false]);
    assert_eq!(kept(&seen[3]), [false, false, true]);
    assert_eq!(kept(&seen[5]), [false, false, false, false, true]);
    assert_eq!(kept(&seen[7]), [true]);
}
