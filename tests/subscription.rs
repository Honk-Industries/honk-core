//! The ChatGPT plan route against a mock on this machine. Nothing here is live.

use serde_json::{json, Value};
use skein::config::SkeinConfig;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, RunOutcome};
use skein::http_client::{ModelReply, ReplyStatus};
use skein::journal::{self, Effect, Outcome, Record};
use skein::money::BillingOutcome;
use skein::plan;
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
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok())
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
        Some(Record::Receipt { outcome: Outcome::Model(m), .. }) => *m.clone(),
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
    let sent: Vec<Vec<u8>> = seen.iter().map(|r| r.split_once("\r\n\r\n").unwrap().1.as_bytes().to_vec()).collect();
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
        ("credits_blocked_on", Value::Null, "nobody has confirmed yet that this plan can cost nothing more"),
        ("credits_blocked_on", json!("yes"), "nobody has confirmed yet that this plan can cost nothing more"),
        ("stream", json!(false), "stream"),
        ("max_tokens", json!(100), "max_tokens"),
        ("provider_only", json!(["openai"]), "provider_only"),
        ("expected_response_provider", json!("OpenAI"), "expected_response_provider"),
        ("disable_provider_cache", json!(true), "disable_provider_cache"),
        ("prompt_cache", json!(true), "prompt_cache"),
        ("service_tier", json!("priority"), "service_tier"),
        ("reasoning_effort", json!("low\", \"x"), "reasoning_effort"),
        ("billing", json!("metered"), "for subscription routes"),
        ("billing", json!("local"), "for subscription routes"),
    ] {
        let mut cfg = good.clone();
        cfg["route"][key] = value;
        let err = parse(cfg).expect_err(why);
        assert!(err.contains(why), "{key}: {err}");
    }
}

#[test]
fn a_sign_in_file_and_a_key_file_are_not_interchangeable() {
    let dir = Dir::new();
    let minute = Duration::from_secs(60);
    let read = |p: &Path, d| plan::read_token(p.to_str().unwrap(), d);
    let good = dir.sign_in();
    assert_eq!(read(&good, minute).unwrap().as_deref(), Some(TOKEN));
    assert!(skein::credential::read_key(good.to_str().unwrap()).is_err());

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let soon = json!({"access_token": TOKEN, "expires_at": now + 30}).to_string();
    let soon = dir.private("soon.json", &soon);
    assert!(read(&soon, Duration::from_secs(1)).unwrap().is_some());
    assert_eq!(read(&soon, minute).unwrap(), None, "must outlast the run");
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
        "namespace": "skein", "name": "exec", "arguments": "{\"command\":\"cat /etc/master.passwd\"}"});
    let asks =
        sse(&[created("luna"), json!({"type": "response.output_item.done", "item": call}), completed(json!([]))]);
    let mut other = answer("three");
    other.1 = other.1.replace("luna", "sol");
    let (url, seen) = serve(vec![asks, answer("two"), other]);
    let mut cfg = config(&url, &dir.sign_in());
    cfg["view"] = json!({"read": [dir.0]});
    let thread = dir.0.join("thread");
    assert_eq!(ask(&cfg, "first", &thread).unwrap().assistant_text, "two");
    cfg["route"]["model"] = json!("sol");
    assert_eq!(ask(&cfg, "second", &thread).unwrap().assistant_text, "three");

    let seen = seen.lock().unwrap();
    let tools = split(&seen[0]).1["tools"].clone();
    assert_eq!((&tools[0]["type"], &tools[0]["name"]), (&json!("namespace"), &json!("skein")));
    let exec = &tools[0]["tools"][0];
    assert_eq!((&exec["type"], &exec["name"]), (&json!("function"), &json!("exec")));
    assert!(exec["parameters"]["properties"]["command"].is_object());

    let second = split(&seen[1]).1["input"].clone();
    assert_eq!(second[2], call);
    assert_eq!((&second[3]["type"], &second[3]["call_id"]), (&json!("function_call_output"), &json!("call_1")));
    assert!(second[3]["output"].as_str().unwrap().contains("denied"), "{second}");

    let third = split(&seen[2]).1["input"].clone();
    assert_eq!(third[2]["id"], Value::Null, "another model's own items are not sent");
    assert_eq!((&third[2]["call_id"], &third[2]["name"]), (&json!("call_1"), &json!("exec")));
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
        (
            (200, then(completed(json!([said("x")]))).1.replace("\"luna\",\"output\"", "\"sol\",\"output\"")),
            ReplyStatus::Failed,
            "model changed part way",
        ),
        (then(ended("response.failed", json!({"error": limit}))), ReplyStatus::Failed, "settings/usage"),
        (
            then(ended("response.incomplete", json!({"incomplete_details": {"reason": "max_output_tokens"}}))),
            ReplyStatus::Failed,
            "cut short: max_output_tokens",
        ),
        (
            then(json!({"type": "error", "code": "server_error", "message": "oops"})),
            ReplyStatus::Failed,
            "server_error: oops",
        ),
        (then(completed(json!([]))), ReplyStatus::Failed, "came back empty"),
        (then(completed(json!([said("x"), custom]))), ReplyStatus::Failed, "unsupported output item"),
        (then(completed(json!([foreign.clone()]))), ReplyStatus::Failed, "unknown namespace"),
        (then(json!({"no": "type"})), ReplyStatus::Failed, "no type"),
        // Nothing may contradict a completed ending.
        (late(ended("response.failed", json!({"error": limit}))), ReplyStatus::Failed, "settings/usage"),
        (late(completed(json!([said("x")]))), ReplyStatus::Failed, "ended twice"),
        (late(created("sol")), ReplyStatus::Failed, "model changed part way"),
        (
            late(json!({"type": "response.output_item.done", "item": said("y")})),
            ReplyStatus::Failed,
            "after the ending",
        ),
        // An unsound item counts even if the ending leaves it out.
        (
            sse(&[
                created("luna"),
                json!({"type": "response.output_item.done", "item": foreign}),
                completed(json!([said("x")])),
            ]),
            ReplyStatus::Failed,
            "unknown namespace",
        ),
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
        // The partial text is not shown to the model.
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
    let call = json!({"type": "function_call", "call_id": "c", "name": "exec", "arguments": "{}"});
    // Not even an end marker hides it.
    let mut body = sse(&[created("luna"), completed(json!([call]))]);
    body.1 += "data: [DONE]\n\n";
    body.1 += &sse(&[ended("response.failed", json!({"error": {"code": "server_error", "message": "late"}}))]).1;
    let (url, seen) = serve(vec![body]);
    let mut cfg = config(&url, &dir.sign_in());
    cfg["view"] = json!({"read": [dir.0]});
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
        (
            401,
            json!({"detail": "no permission"}),
            "sign in again with: skein login chatgpt, and allow plan use: no permission",
        ),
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

/// An expired sign-in with its refresh token.
fn expired(dir: &Dir, name: &str) -> PathBuf {
    let v = json!({"access_token": "old-access", "expires_at": 1, "refresh_token": "old-refresh",
        "client_id": "app_1", "email": "a@example.com"});
    dir.private(name, &v.to_string())
}

fn renewed() -> (u16, String) {
    (200, json!({"access_token": TOKEN, "refresh_token": "new-refresh", "expires_in": 3600}).to_string())
}

fn saved(file: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn an_expired_sign_in_is_renewed_once_and_recorded() {
    let dir = Dir::new();
    let (url, seen) = serve(vec![renewed(), answer("one"), answer("two")]);
    let file = expired(&dir, "a.json");
    let cfg = config(&url, &file);
    let thread = dir.0.join("thread");
    assert_eq!(ask(&cfg, "first", &thread).unwrap().assistant_text, "one");
    assert_eq!(ask(&cfg, "second", &thread).unwrap().assistant_text, "two");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "one renewal, two model calls");
    let (head, form) = seen[0].split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST /v1/oauth/token "), "{head}");
    assert_eq!(header(head, "Authorization"), None);
    assert_eq!(
        form,
        "grant_type=refresh_token&client_id=app_1&refresh_token=old-refresh\
                      &resource=https%3A%2F%2Fapi.openai.com%2Fv1"
    );
    assert_eq!(header(split(&seen[1]).0, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));

    let now = saved(&file);
    assert_eq!((&now["access_token"], &now["refresh_token"]), (&json!(TOKEN), &json!("new-refresh")));
    assert_eq!((&now["email"], &now["renewal_started"]), (&json!("a@example.com"), &Value::Null));
    assert!(now["expires_at"].as_u64().unwrap() > 1_700_000_000);
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    let (t, _) = journal::read(&thread).unwrap();
    let count = |f: fn(&Record) -> bool| t.records.iter().filter(|r| f(r)).count();
    assert_eq!(count(|r| matches!(r, Record::Intent { effect: Effect::Renewal { .. }, .. })), 1);
    assert_eq!(
        count(|r| matches!(r, Record::Receipt { outcome: Outcome::Renewal { sent: true, error: None }, .. })),
        1
    );
    assert!(t.open_effects().is_empty());
    let log = fs::read_to_string(thread.join(journal::FILE)).unwrap();
    for secret in [TOKEN, "old-access", "old-refresh", "new-refresh"] {
        assert!(!log.contains(secret), "{secret}");
    }
}

/// A turn can last longer than a sign-in.
#[test]
fn a_sign_in_that_runs_out_in_the_middle_of_a_turn_is_renewed_there() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = Dir::new();
    let asks = |id: &str, command: &str| {
        let call = json!({"type": "function_call", "id": format!("fc_{id}"), "call_id": id, "namespace": "skein",
            "name": "exec", "arguments": json!({"command": command}).to_string()});
        sse(&[created("luna"), json!({"type": "response.output_item.done", "item": call}), completed(json!([]))])
    };
    // Each new one is good for one request and not for the one after the next command.
    let short = |n: u8| {
        let new =
            json!({"access_token": format!("access-{n}"), "refresh_token": format!("refresh-{n}"), "expires_in": 7});
        (200, new.to_string())
    };
    let replies = vec![asks("a", "sleep 4"), short(1), asks("b", "sleep 4"), short(2), answer("done")];
    let (url, seen) = serve(replies);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let v =
        json!({"access_token": "access-0", "expires_at": now + 8, "refresh_token": "refresh-0", "client_id": "app_1"});
    let mut cfg = config(&url, &dir.private("a.json", &v.to_string()));
    cfg["route"]["timeout_seconds"] = json!(5);
    cfg["view"] = json!({"read": [dir.0]});
    cfg["limits"] = json!({"max_wall_seconds": 28_800});
    let thread = dir.0.join("thread");
    assert_eq!(ask(&cfg, "first", &thread).unwrap().assistant_text, "done");

    let seen = seen.lock().unwrap();
    let used =
        |i: usize| header(seen[i].split_once("\r\n\r\n").unwrap().0, "Authorization").unwrap_or("none").to_string();
    let used: Vec<_> = (0..seen.len()).map(used).collect();
    assert_eq!(used, ["Bearer access-0", "none", "Bearer access-1", "none", "Bearer access-2"]);
    assert!(journal::read(&thread).unwrap().0.open_effects().is_empty());
}

#[test]
fn nothing_is_renewed_without_a_request_that_needs_it() {
    let dir = Dir::new();
    let (url, seen) = serve(vec![answer("one")]);
    let thread = dir.0.join("thread");
    ask(&config(&url, &dir.sign_in()), "first", &thread).unwrap();
    // This thread waits for a message, so continuing it sends nothing at all.
    let run = parse(config(&url, &expired(&dir, "old.json"))).unwrap();
    let idle = execute_run(&run, "c", Go::Resend, Some(&thread), CrashStep::None, CancelBoundary::None);
    assert!(idle.unwrap_err().contains("nothing to retry"));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn a_failed_renewal_never_reuses_a_token_that_may_be_spent() {
    let dir = Dir::new();
    let thrown = json!({"error": {"code": "invalid_grant", "message": "old-refresh"}}).to_string();
    let short = json!({"access_token": TOKEN, "expires_in": 3600}).to_string();
    for (n, (reply, why, may_retry)) in [
        ((400, thrown), "sign in again", false),
        ((200, "<html>".to_string()), "outcome is unknown", false),
        ((200, short), "outcome is unknown", false),
        ((503, "{}".to_string()), "try again later", true),
        ((429, "{}".to_string()), "try again later", true),
        ((302, "{}".to_string()), "outcome is unknown", false),
        ((500, "{}".to_string()), "outcome is unknown", false),
        ((504, "<html>".to_string()), "outcome is unknown", false),
    ]
    .into_iter()
    .enumerate()
    {
        let (url, seen) = serve(vec![reply, renewed(), answer("fine")]);
        let file = expired(&dir, &format!("{n}.json"));
        let cfg = config(&url, &file);
        let thread = dir.0.join(format!("t{n}"));
        let err = ask(&cfg, "first", &thread).unwrap_err();
        assert!(err.contains(why) && !err.contains("old-refresh"), "{why}: {err}");
        assert!(ask(&cfg, "first", &thread).unwrap_err().contains("duplicate op_id"));
        let (t, _) = journal::read(&thread).unwrap();
        let said = t.records.iter().filter(|r| matches!(r, Record::Say { .. })).count();
        assert_eq!(said, 1, "the message is not recorded twice");
        let second = ask(&cfg, "second", &thread);
        if may_retry {
            assert_eq!(second.unwrap().assistant_text, "fine");
        } else {
            assert!(second.unwrap_err().contains("sign in again"));
            assert_eq!(seen.lock().unwrap().len(), 1, "{why}: the old token was sent once");
        }
    }
    // Nobody listens here, so nothing was sent and the token is still good.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let file = expired(&dir, "unreachable.json");
    let cfg = config(&format!("http://127.0.0.1:{port}/v1"), &file);
    assert!(ask(&cfg, "a", &dir.0.join("u")).unwrap_err().contains("nothing was sent"));
    assert_eq!(saved(&file)["refresh_token"], "old-refresh");
    assert_eq!(saved(&file)["renewal_started"], Value::Null);
}

#[test]
fn a_renewal_cut_off_by_a_crash_is_not_repeated() {
    let dir = Dir::new();
    // The server takes the request and never answers. The process dies while it waits.
    let stuck = TcpListener::bind("127.0.0.1:0").unwrap();
    let file = expired(&dir, "a.json");
    let cfg = config(&format!("http://{}/v1", stuck.local_addr().unwrap()), &file);
    let cfg_file = dir.private("cfg.json", &cfg.to_string());
    let thread = dir.0.join("thread");
    let mut run = std::process::Command::new(Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/run"))
        .args(["--prompt", "hi", "--config"])
        .arg(&cfg_file)
        .arg("--thread")
        .arg(&thread)
        .env("HOME", &dir.0)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (mut asked, _) = stuck.accept().unwrap();
    assert!(asked.read(&mut [0u8; 512]).unwrap() > 0);
    run.kill().unwrap();
    run.wait().unwrap();

    let (url, seen) = serve(vec![renewed(), answer("fine")]);
    let cfg = config(&url, &file);
    assert!(ask(&cfg, "second", &thread).unwrap_err().contains("never finished"));
    assert!(seen.lock().unwrap().is_empty());
    // A new sign-in replaces the file, and the thread goes on.
    fs::rename(dir.sign_in(), &file).unwrap();
    let (url, _) = serve(vec![answer("fine")]);
    assert_eq!(ask(&config(&url, &file), "third", &thread).unwrap().assistant_text, "fine");
}

#[test]
fn two_processes_renew_once() {
    let dir = Dir::new();
    let (url, seen) = serve(vec![renewed()]);
    let file = expired(&dir, "a.json");
    let runs: Vec<_> = (0..8)
        .map(|_| {
            let (path, url) = (file.to_str().unwrap().to_string(), plan::token_url(&url));
            thread::spawn(move || plan::renew(&path, &url, Duration::from_secs(60)))
        })
        .collect();
    let done: Vec<_> = runs.into_iter().map(|r| r.join().unwrap()).collect();
    assert!(done.iter().all(|r| r.token.as_deref() == Ok(TOKEN)));
    assert_eq!(done.iter().filter(|r| r.sent).count(), 1);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn files_beside_the_sign_in_are_protected_too() {
    let dir = Dir::new();
    let file = dir.sign_in();
    let file = file.to_str().unwrap();
    for (name, protected) in [("chatgpt.json.new", true), ("chatgpt.json.lock", true), ("notes.txt", false)] {
        let other = dir.private(name, "x");
        let view: skein::config::ViewConfig = serde_json::from_value(json!({"read": [dir.0]})).unwrap();
        let view = skein::exec::View::open(&view, Some(file)).unwrap();
        let done = view.run(&format!("cat {}", other.display()), Duration::from_secs(5), || false).unwrap();
        assert_eq!(done.output.text().contains("not permitted"), protected, "{name}");
    }
    assert_eq!(plan::token_url("https://api.openai.com/v1"), "https://auth.openai.com/api/accounts/oauth/token");
}

/// OpenAI's own backend has turned an effort into another one before, and answered as if nothing
/// had happened. The reply says which it was, and so does Skein.
#[test]
fn an_effort_that_was_changed_on_the_way_is_noticed() {
    let dir = Dir::new();
    let with = |effort: Value| {
        let made = json!({"type": "response.created", "response": {"model": "luna", "reasoning": {"effort": "low"}}});
        let end = ended(
            "response.completed",
            json!({"output": [said("ok")], "reasoning": {"effort": effort}, "service_tier": "default"}),
        );
        sse(&[made, end])
    };
    let (url, _) = serve(vec![with(json!("medium")), with(json!("low")), with(json!("medium"))]);
    let mut cfg = config(&url, &dir.sign_in());
    let thread = dir.0.join("thread");
    let told = || {
        let t = journal::read(&thread).unwrap().0;
        let mut teller = skein::events::Teller::default();
        let events: Vec<Value> =
            t.records.iter().flat_map(|r| teller.tell(r)).map(|e| serde_json::to_value(e).unwrap()).collect();
        events.into_iter().rfind(|e| e["event"] == "reply").unwrap()
    };
    ask(&cfg, "a", &thread).unwrap();
    assert_eq!(last_reply(&thread).response_effort.as_deref(), Some("medium"), "the last word counts");
    assert_eq!(told()["differs"], "effort low was asked for, and the provider reports medium");
    ask(&cfg, "b", &thread).unwrap();
    assert_eq!((&told()["differs"], &told()["effort_used"]), (&Value::Null, &Value::Null));
    // Nothing was asked for: what it used is news and no complaint. Its tier proves nothing here.
    cfg["route"].as_object_mut().unwrap().remove("reasoning_effort");
    ask(&cfg, "c", &thread).unwrap();
    assert_eq!((&told()["differs"], &told()["effort_used"]), (&Value::Null, &json!("medium")));
    assert_eq!(last_reply(&thread).response_tier, None);
}

#[test]
fn a_picture_goes_to_a_plan_in_the_form_it_reads() {
    let dir = Dir::new();
    let (url, seen) = serve(vec![answer("A window.")]);
    let (cfg, thread) = (parse(config(&url, &dir.sign_in())).unwrap(), dir.0.join("thread"));
    let file = dir.0.join("w.png");
    fs::write(&file, b"\x89PNG1").unwrap();
    let anchors = thread.with_extension("anchors");
    let pictures = vec![skein::picture::Picture::read(&file).unwrap()];
    let extras = Extras { anchors: Some(&anchors), pictures, ..Extras::default() };
    let go = Go::Say("what is it?");
    execute(&cfg, "op", go, Some(&thread), CrashStep::None, CancelBoundary::None, extras).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(
        split(&seen[0]).1["input"][1],
        json!({"type": "message", "role": "user", "content": [
            {"type": "input_text", "text": "[picture: w.png]"},
            {"type": "input_image", "image_url": "data:image/png;base64,iVBORzE="},
            {"type": "input_text", "text": "what is it?"}]})
    );
    assert_rebuilt(&thread, &seen);
}
