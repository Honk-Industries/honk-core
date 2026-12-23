//! The ChatGPT plan route (`ADR-0009`) against a mock on this machine. Nothing here is live.

use serde_json::{json, Value};
use skein::config::SkeinConfig;
use skein::credential::read_plan_token;
use skein::engine::{execute_run, CancelBoundary, CrashStep, Go, RunOutcome};
use skein::http_client::{ModelReply, ReplyStatus};
use skein::journal::{self, Effect, Outcome, Record};
use skein::ledger;
use skein::money::{BillingOutcome, PicoUsd};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const TOKEN: &str = "eyJ.plan-token.sig";

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-plan-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p.canonicalize().unwrap())
    }
    fn private(&self, name: &str, content: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, content).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        p
    }
    fn sign_in(&self) -> PathBuf {
        let v = json!({"access_token": TOKEN, "expires_at": 99_999_999_999u64, "other": "x"});
        self.private("chatgpt.json", &v.to_string())
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Answers each request with the next (status, body), repeating the last. Records requests whole.
fn serve(replies: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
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
                    .find_map(|l| {
                        l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok()
                    })
                    .unwrap_or(0usize);
                if body.len() >= len {
                    break;
                }
            }
            let mut log = log.lock().unwrap();
            let (status, body) = replies.get(log.len()).or(replies.last()).unwrap();
            log.push(String::from_utf8(buf).unwrap());
            let kind = if *status == 200 { "text/event-stream" } else { "application/json" };
            let _ = write!(
                s,
                "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\nx-oai-request-id: req_7\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, seen)
}

fn split(request: &str) -> (&str, Value) {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    (head, serde_json::from_str(body).unwrap())
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
}

fn sse(events: &[Value]) -> (u16, String) {
    let line = |e: &Value| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap_or("x"));
    (200, events.iter().map(line).collect())
}

fn created(model: &str) -> Value {
    json!({"type": "response.created", "response": {"id": "resp_1", "model": model, "usage": null}})
}

fn delta(text: &str) -> Value {
    json!({"type": "response.output_text.delta", "delta": text})
}

fn ended(kind: &str, extra: Value) -> Value {
    let mut r = json!({"id": "resp_1", "model": "luna", "output": [], "usage": {
        "input_tokens": 100, "input_tokens_details": {"cached_tokens": 64, "cache_write_tokens": 8},
        "output_tokens": 7, "output_tokens_details": {"reasoning_tokens": 3}}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    json!({"type": kind, "response": r})
}

fn completed(output: Value) -> Value {
    ended("response.completed", json!({"output": output}))
}

fn said(text: &str) -> Value {
    json!({"type": "message", "id": "msg_1", "role": "assistant", "phase": "final_answer",
        "content": [{"type": "output_text", "text": text, "annotations": []}]})
}

fn answer(text: &str) -> (u16, String) {
    sse(&[created("luna"), delta(text), completed(json!([said(text)]))])
}

fn config(url: &str, sign_in: &Path) -> Value {
    json!({"system_prompt": "Be brief.", "route": {"base_url": url, "model": "luna",
        "billing": "subscription", "stream": true, "credential_file": sign_in,
        "credits_blocked_on": "2026-12-23", "reasoning_effort": "low"}})
}

fn parse(cfg: Value) -> Result<SkeinConfig, String> {
    SkeinConfig::parse_strict_json(&cfg.to_string())
}

fn ask(cfg: &Value, op: &str, thread: &Path) -> Result<RunOutcome, String> {
    let cfg = parse(cfg.clone())?;
    execute_run(&cfg, op, Go::Say(op), Some(thread), CrashStep::None, CancelBoundary::None)
}

fn last_reply(thread: &Path) -> ModelReply {
    match journal::read(thread).unwrap().0.records.last() {
        Some(Record::Receipt { outcome: Outcome::Model(m), .. }) => m.clone(),
        other => panic!("not a model receipt: {other:?}"),
    }
}

/// Every request the server saw is rebuilt from the journal, byte for byte.
fn assert_rebuilt(thread: &Path, seen: &[String]) {
    let (t, _) = journal::read(thread).unwrap();
    let rebuilt: Vec<Vec<u8>> = (0..t.records.len())
        .filter(|i| matches!(t.records[*i], Record::Intent { effect: Effect::Model(_), .. }))
        .map(|i| journal::rebuild_request(&t.records, i).unwrap())
        .collect();
    let sent: Vec<Vec<u8>> =
        seen.iter().map(|r| r.split_once("\r\n\r\n").unwrap().1.as_bytes().to_vec()).collect();
    assert_eq!(rebuilt, sent);
}

#[test]
fn a_plan_route_refuses_what_it_cannot_honour() {
    let good = config("https://api.openai.com/v1", Path::new("/keys/chatgpt.json"));
    assert!(parse(good.clone()).is_ok());
    for (key, value, why) in [
        ("base_url", json!("https://api.openai.com.evil.example/v1"), "must use https://api.openai.com/v1"),
        ("base_url", json!("https://chatgpt.com/backend-api"), "must use https://api.openai.com/v1"),
        ("base_url", json!("http://api.openai.com/v1"), "must use https://api.openai.com/v1"),
        ("credential_file", Value::Null, "credential_file"),
        ("credits_blocked_on", Value::Null, "credits_blocked_on"),
        ("credits_blocked_on", json!("yes"), "credits_blocked_on"),
        ("stream", json!(false), "stream"),
        ("max_tokens", json!(100), "max_tokens"),
        ("provider_only", json!(["openai"]), "provider_only"),
        ("expected_response_provider", json!("OpenAI"), "expected_response_provider"),
        ("disable_provider_cache", json!(true), "disable_provider_cache"),
        ("reasoning_effort", json!("low\", \"x"), "reasoning_effort"),
        ("billing", json!("metered"), "for subscription routes"),
        ("billing", json!("local"), "for subscription routes"),
    ] {
        let mut cfg = good.clone();
        cfg["route"][key] = value;
        let err = parse(cfg).expect_err(why);
        assert!(err.contains(why), "{key}: {err}");
    }
    let mut capped = good;
    capped["budget"] = json!({"cap_usd": "1.00", "ledger_dir": "/tmp/x"});
    assert!(parse(capped).unwrap_err().contains("would protect nothing"));
}

#[test]
fn a_sign_in_file_and_a_key_file_are_not_interchangeable() {
    let dir = Dir::new();
    let minute = Duration::from_secs(60);
    let read = |p: &Path, d| read_plan_token(p.to_str().unwrap(), d);
    let good = dir.sign_in();
    assert_eq!(read(&good, minute).unwrap(), TOKEN);
    assert!(skein::credential::read_key(good.to_str().unwrap()).is_err());

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let soon = json!({"access_token": TOKEN, "expires_at": now + 30}).to_string();
    let soon = dir.private("soon.json", &soon);
    assert!(read(&soon, Duration::from_secs(1)).is_ok());
    assert!(read(&soon, minute).unwrap_err().contains("expired"), "must outlast the run");
    for bad in ["sk-secret-key", "{}", r#"{"access_token": "short", "expires_at": 99999999999}"#] {
        let err = read(&dir.private("bad.json", bad), minute).unwrap_err();
        assert!(!err.contains("sk-secret") && !err.contains("short"), "{err}");
    }
    fs::set_permissions(&good, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read(&good, minute).unwrap_err().contains("chmod 600"));
}

#[test]
fn turns_are_sent_whole_and_billed_as_not_metered() {
    let dir = Dir::new();
    let reasoning = json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAAA"});
    let first = sse(&[created("luna"), delta("one"), completed(json!([reasoning, said("one")]))]);
    let (url, seen) = serve(vec![first, answer("two")]);
    let cfg = config(&url, &dir.sign_in());
    let thread = dir.0.join("thread");
    let out = ask(&cfg, "first", &thread).unwrap();
    assert_eq!(out.assistant_text, "one");
    assert_eq!(out.billing, BillingOutcome::NotMetered);
    assert_eq!((out.prompt_tokens, out.cached_tokens), (Some(100), Some(64)));
    assert_eq!((out.completion_tokens, out.reasoning_tokens), (Some(7), Some(3)));
    let kept = last_reply(&thread);
    assert_eq!((kept.cache_write_tokens, kept.request_id.as_deref()), (Some(8), Some("req_7")));
    assert_eq!(ask(&cfg, "second", &thread).unwrap().assistant_text, "two");

    let seen = seen.lock().unwrap();
    let (head, body) = split(&seen[0]);
    assert!(head.starts_with("POST /v1/responses "), "{head}");
    assert_eq!(header(head, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
    assert_eq!(
        body,
        json!({"model": "luna", "store": false, "stream": true, "reasoning": {"effort": "low"},
            "input": [
                {"type": "message", "role": "developer", "content": "Be brief."},
                {"type": "message", "role": "user", "content": "first"}]})
    );
    let (second_head, second) = split(&seen[1]);
    assert_eq!(second["input"][2], reasoning, "reasoning goes back exactly as it came");
    assert_eq!(second["input"][3], said("one"));
    assert_eq!(second["input"][4]["content"], "second");
    // Caching needs the same session on every turn. It is the random thread id, nothing else.
    let session = header(head, "session-id").unwrap();
    assert_eq!(Some(session), header(second_head, "session-id"));
    assert_eq!(session, journal::read(&thread).unwrap().0.id());
    assert_rebuilt(&thread, &seen);
    let log = fs::read_to_string(thread.join(journal::FILE)).unwrap();
    assert!(!log.contains(TOKEN));
}

#[test]
fn tool_calls_and_their_answers_go_back_and_another_model_gets_plain_text() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = Dir::new();
    let call = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1",
        "namespace": "skein", "name": "read", "arguments": "{\"path\":\"/etc/hosts\"}"});
    let asks = sse(&[
        created("luna"),
        json!({"type": "response.output_item.done", "item": call}),
        completed(json!([])),
    ]);
    let mut other = answer("three");
    other.1 = other.1.replace("luna", "sol");
    let (url, seen) = serve(vec![asks, answer("two"), other]);
    let mut cfg = config(&url, &dir.sign_in());
    cfg["tools"] = json!({"read": {"enabled": true}});
    cfg["policy"] = json!({"read_allow": [dir.0]});
    cfg["execution"] = json!({"backend": "seatbelt"});
    let thread = dir.0.join("thread");
    assert_eq!(ask(&cfg, "first", &thread).unwrap().assistant_text, "two");
    cfg["route"]["model"] = json!("sol");
    assert_eq!(ask(&cfg, "second", &thread).unwrap().assistant_text, "three");

    let seen = seen.lock().unwrap();
    let tools = split(&seen[0]).1["tools"].clone();
    assert_eq!((&tools[0]["type"], &tools[0]["name"]), (&json!("namespace"), &json!("skein")));
    let read = &tools[0]["tools"][0];
    assert_eq!((&read["type"], &read["name"]), (&json!("function"), &json!("read")));
    assert!(read["parameters"]["properties"]["path"].is_object());

    let second = split(&seen[1]).1["input"].clone();
    assert_eq!(second[2], call);
    assert_eq!((&second[3]["type"], &second[3]["call_id"]), (&json!("function_call_output"), &json!("call_1")));
    assert!(second[3]["output"].as_str().unwrap().contains("denied"), "{second}");

    let third = split(&seen[2]).1["input"].clone();
    assert_eq!(third[2]["id"], Value::Null, "another model's own items are not sent");
    assert_eq!((&third[2]["call_id"], &third[2]["name"]), (&json!("call_1"), &json!("read")));
    assert_eq!(third[4], json!({"type": "message", "role": "assistant", "content": "two"}));
    assert_rebuilt(&thread, &seen);
}

#[test]
fn only_a_completed_reply_is_an_answer() {
    let dir = Dir::new();
    let sign_in = dir.sign_in();
    let limit = json!({"code": "subscription_sharing_usage_limit_exceeded", "message": "limit"});
    let custom = json!({"type": "custom_tool_call", "call_id": "c", "name": "x", "input": ""});
    let foreign = json!({"type": "function_call", "call_id": "c", "namespace": "crm",
        "name": "read", "arguments": "{}"});
    let start = || vec![created("luna"), delta("half")];
    let then = |e: Value| {
        let mut all = start();
        all.push(e);
        sse(&all)
    };
    let late = |e: Value| sse(&[created("luna"), completed(json!([said("x")])), e]);
    for (n, (body, status, why)) in [
        (sse(&start()), ReplyStatus::Incomplete, "without an ending"),
        ((200, String::new()), ReplyStatus::Incomplete, "without an ending"),
        ((200, then(completed(json!([said("x")]))).1.replace("\"luna\",\"output\"", "\"sol\",\"output\"")),
            ReplyStatus::Failed, "model changed part way"),
        (then(ended("response.failed", json!({"error": limit}))), ReplyStatus::Failed, "settings/usage"),
        (then(ended("response.incomplete", json!({"incomplete_details": {"reason": "max_output_tokens"}}))),
            ReplyStatus::Failed, "cut short: max_output_tokens"),
        (then(json!({"type": "error", "code": "server_error", "message": "oops"})),
            ReplyStatus::Failed, "server_error: oops"),
        (then(completed(json!([]))), ReplyStatus::Failed, "no content"),
        (then(completed(json!([said("x"), custom]))), ReplyStatus::Failed, "unsupported output item"),
        (then(completed(json!([foreign.clone()]))), ReplyStatus::Failed, "unknown namespace"),
        (then(json!({"no": "type"})), ReplyStatus::Failed, "no type"),
        // Nothing may contradict a completed ending.
        (late(ended("response.failed", json!({"error": limit}))), ReplyStatus::Failed, "settings/usage"),
        (late(completed(json!([said("x")]))), ReplyStatus::Failed, "ended twice"),
        (late(created("sol")), ReplyStatus::Failed, "model changed part way"),
        (late(json!({"type": "response.output_item.done", "item": said("y")})),
            ReplyStatus::Failed, "after the ending"),
        // An unsound item counts even if the ending leaves it out.
        (sse(&[created("luna"), json!({"type": "response.output_item.done", "item": foreign}),
            completed(json!([said("x")]))]), ReplyStatus::Failed, "unknown namespace"),
        ((200, "data: {broken\n\n".into()), ReplyStatus::Failed, "invalid provider JSON"),
    ]
    .into_iter()
    .enumerate()
    {
        let (url, seen) = serve(vec![body, answer("whole")]);
        let cfg = config(&url, &sign_in);
        let thread = dir.0.join(format!("t{n}"));
        let err = ask(&cfg, "first", &thread).unwrap_err();
        assert!(err.contains(why), "{why}: {err}");
        let kept = last_reply(&thread);
        assert_eq!((kept.status, &kept.billing), (status, &BillingOutcome::NotMetered), "{why}");
        assert!(kept.items.is_empty() && kept.tool_calls.is_empty(), "{why}");
        // Skein sends nothing again by itself, and the partial text is not shown to the model.
        let run = parse(cfg.clone()).unwrap();
        let again = execute_run(&run, "c", Go::Continue, Some(&thread), CrashStep::None, CancelBoundary::None);
        assert!(again.unwrap_err().contains("--resend"));
        assert_eq!(ask(&cfg, "second", &thread).unwrap().assistant_text, "whole");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(!seen[1].contains("half"), "{why}");
    }
    // A whole ending counts even if the connection breaks after it.
    let mut torn = answer("done");
    torn.1 += "data: {\"type\": \"resp";
    let (url, _) = serve(vec![torn]);
    assert_eq!(ask(&config(&url, &sign_in), "a", &dir.0.join("torn")).unwrap().assistant_text, "done");
}

#[test]
fn a_failure_after_a_tool_call_runs_nothing() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = Dir::new();
    let call = json!({"type": "function_call", "call_id": "c", "name": "read", "arguments": "{}"});
    // Not even an end marker hides it.
    let mut body = sse(&[created("luna"), completed(json!([call]))]);
    body.1 += "data: [DONE]\n\n";
    body.1 += &sse(&[ended(
        "response.failed",
        json!({"error": {"code": "server_error", "message": "late"}}),
    )])
    .1;
    let (url, seen) = serve(vec![body]);
    let mut cfg = config(&url, &dir.sign_in());
    cfg["tools"] = json!({"read": {"enabled": true}});
    cfg["policy"] = json!({"read_allow": [dir.0]});
    cfg["execution"] = json!({"backend": "seatbelt"});
    let thread = dir.0.join("thread");
    assert!(ask(&cfg, "a", &thread).unwrap_err().contains("late"));
    assert_eq!(seen.lock().unwrap().len(), 1);
    let (t, _) = journal::read(&thread).unwrap();
    assert!(!t.records.iter().any(|r| matches!(r, Record::Intent { effect: Effect::Tool(_), .. })));
}

#[test]
fn a_token_hidden_in_a_stream_is_not_recorded() {
    let dir = Dir::new();
    let mut hidden = sse(&[created("luna"), delta(TOKEN), completed(json!([said("safe")]))]);
    hidden.1 = hidden.1.replace(TOKEN, &TOKEN.replace("eyJ", "\\u0065yJ"));
    let (url, _) = serve(vec![hidden]);
    let thread = dir.0.join("thread");
    let err = ask(&config(&url, &dir.sign_in()), "a", &thread).unwrap_err();
    assert!(err.contains("discarded"), "{err}");
    assert_eq!(last_reply(&thread).raw, "");
}

#[test]
fn refusals_say_what_to_do() {
    let dir = Dir::new();
    let sign_in = dir.sign_in();
    let coded = |code: &str| json!({"error": {"code": code, "message": "m", "param": "tools"}});
    for (n, (status, body, why)) in [
        (429, coded("subscription_sharing_usage_limit_exceeded"), "does not say which"),
        (503, coded("subscription_sharing_usage_unavailable"), "not an empty allowance"),
        (401, coded("subscription_sharing_invalid_user"), "sign in again"),
        (400, coded("subscription_sharing_unsupported_capability"), "tools]"),
        (400, coded("model_not_found"), "model_not_found"),
        (401, json!({"detail": "no permission"}), "sign in again and allow plan use: no permission"),
        (503, json!({"detail": "off"}), "temporary fault"),
        (307, json!({"detail": "moved"}), "moved"),
    ]
    .into_iter()
    .enumerate()
    {
        let (url, seen) = serve(vec![(status, body.to_string())]);
        let thread = dir.0.join(format!("t{n}"));
        let err = ask(&config(&url, &sign_in), "a", &thread).unwrap_err();
        assert!(err.contains(why), "{status}: {err}");
        assert_eq!(seen.lock().unwrap().len(), 1, "one attempt, no redirect");
        let kept = last_reply(&thread);
        assert_eq!((kept.http_status, kept.request_id.as_deref()), (Some(status), Some("req_7")));
        assert_eq!(kept.billing, BillingOutcome::NotMetered);
    }
}

#[test]
fn plan_requests_never_enter_a_ledger() {
    let dir = Dir::new();
    let one = PicoUsd::from_picos(1).unwrap();
    ledger::reserve_atomic(&dir.0, "op", "stateless_no_store", one, one).unwrap();
    let err = ledger::settle_idempotent_with_breach(&dir.0, "op", &BillingOutcome::NotMetered, None);
    assert!(err.unwrap_err().contains("not metered"));
    assert_eq!(ledger::inspect_readonly(&dir.0).unwrap().in_flight_reserved_picos, one);
}
