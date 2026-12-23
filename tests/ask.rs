//! `skein ask` with the real program, a home folder of its own and a model on this machine.
//! What the model does with commands is checked in `view.rs`.

use serde_json::{json, Value};
use skein::config::StopConfig;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go};
use skein::http_client::{Api, ModelReply, ReplyStatus};
use skein::journal::{self, Effect, Journal, ModelRequest, Outcome, Record};
use skein::money::{BillingOutcome, PicoUsd};
use skein::role::settings;
use skein::spend::Spend;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

struct Home(PathBuf);
impl Home {
    fn new(url: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-ask-{}-{n}", std::process::id()));
        fs::create_dir_all(p.join("work")).unwrap();
        let home = Self(p.canonicalize().unwrap());
        home.write("routes/mock.json", &json!({"base_url": url, "model": "mock", "billing": "local"}));
        home.write("roles/look.json", &json!({"routes": ["mock"], "system_prompt": "Be brief."}));
        home
    }
    fn config(&self) -> PathBuf {
        self.0.join(".config/skein")
    }
    fn write(&self, file: &str, v: &Value) {
        let f = self.config().join(file);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, v.to_string()).unwrap();
    }
    fn skein(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skein"))
            .args(args)
            .env("HOME", &self.0)
            .current_dir(self.0.join("work"))
            .output()
            .unwrap()
    }
    /// The names of the threads of a role, oldest first is not promised.
    fn threads(&self) -> Vec<String> {
        let dir = self.0.join(".local/state/skein/threads/look");
        let found = fs::read_dir(dir).into_iter().flatten().flatten();
        found.map(|e| e.file_name().into_string().unwrap()).collect()
    }
    fn thread(&self, name: &str) -> PathBuf {
        self.0.join(".local/state/skein/threads/look").join(name)
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(o: &[u8]) -> String {
    String::from_utf8(o.to_vec()).unwrap()
}

fn serve(replies: Vec<Value>) -> (String, Arc<Mutex<Vec<Value>>>) {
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
            let reply = replies.get(log.len()).or(replies.last()).unwrap().to_string();
            log.push(serde_json::from_str(&body).unwrap());
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    (url, seen)
}

fn says(text: &str) -> Value {
    json!({"model": "mock", "choices": [{"message": {"content": text}}],
        "usage": {"prompt_tokens": 200, "completion_tokens": 5, "prompt_tokens_details": {"cached_tokens": 50}}})
}

#[test]
fn a_question_is_answered_and_the_thread_goes_on() {
    let (url, seen) = serve(vec![says("Vienna."), says("German.")]);
    let home = Home::new(&url);
    let first = home.skein(&["ask", "Capital of Austria?"]);
    let notes = text(&first.stderr);
    assert!(first.status.success(), "{notes}");
    assert_eq!(text(&first.stdout), "Vienna.\n", "only the answer");
    assert!(notes.starts_with("look · mock · local · sees no files\n"), "{notes}");
    assert!(notes.contains("1 request(s) · 200 tokens in (25% cached), 5 out"), "{notes}");

    let name = home.threads().pop().unwrap();
    assert!(notes.trim_end().ends_with(&format!("thread {name}")), "{notes}");
    let second = home.skein(&["ask", "--thread", &name, "And the language?"]);
    assert_eq!(text(&second.stdout), "German.\n");
    assert_eq!(home.threads().len(), 1);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0]["messages"][0], json!({"role": "system", "content": "Be brief."}));
    assert_eq!(seen[1]["messages"].as_array().unwrap().len(), 4);
    let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(home.thread(&name)).unwrap().permissions());
    assert_eq!(mode & 0o077, 0, "nobody else can read a thread");
}

#[test]
fn text_from_the_model_cannot_imitate_skein() {
    let (url, _) = serve(vec![says("a\u{1b}[2Jb\rc\u{202e}d\n\ttab\u{7f}")]);
    let home = Home::new(&url);
    let out = home.skein(&["ask", "?"]);
    assert_eq!(text(&out.stdout), "a\u{fffd}[2Jb\u{fffd}c\u{fffd}d\n\ttab\u{fffd}\n");
}

#[test]
fn a_failure_says_how_to_go_on() {
    let (url, seen) = serve(vec![json!({"error": "busy"}), says("fine")]);
    let home = Home::new(&url);
    let failed = home.skein(&["ask", "hello"]);
    let name = home.threads().pop().unwrap();
    assert!(!failed.status.success() && failed.stdout.is_empty());
    assert!(text(&failed.stderr).contains(&format!("skein ask --thread {name}")), "{failed:?}");
    // Without permission the request is not repeated.
    let again = home.skein(&["ask", "--thread", &name]);
    assert!(text(&again.stderr).contains("--resend"));
    assert_eq!(seen.lock().unwrap().len(), 1);
    let resent = home.skein(&["ask", "--thread", &name, "--resend"]);
    assert_eq!(text(&resent.stdout), "fine\n");
}

#[test]
fn mistakes_are_refused_before_anything_is_sent() {
    let (url, seen) = serve(vec![says("no")]);
    let home = Home::new(&url);
    home.write("roles/other.json", &json!({"routes": ["mock"]}));
    assert!(home.skein(&["ask", "one"]).status.success());
    let name = home.threads().pop().unwrap();
    for (args, why) in [
        (vec!["ask"], "Usage"),
        (vec!["ask", " "], "Usage"),
        (vec!["ask", "two", "words"], "more than one question"),
        (vec!["ask", "--verbose", "x", "y"], "unknown or unexpected"),
        (vec!["ask", "--resend", "x"], "--resend"),
        (vec!["ask", "--role", "../look", "x"], "lower-case"),
        (vec!["ask", "--role", "none", "x"], "none.json"),
        (vec!["ask", "--route", "else", "x"], "may not use route"),
        (vec!["ask", "--thread", "nope", "x"], "no thread"),
        (vec!["ask", "--thread", "../x", "x"], "lower-case"),
        // A thread stays with the role it was started in.
        (vec!["ask", "--role", "other", "--thread", &name, "x"], "no thread"),
        (vec!["fork"], "Usage"),
    ] {
        let out = home.skein(&args);
        let err = text(&out.stderr);
        assert!(!out.status.success() && err.contains(why), "{args:?}: {err}");
    }
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn a_role_only_works_with_its_routes_and_resolves_its_folder() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let here = home.0.join("work");
    let route = |billing: &str, url: &str| {
        json!({"base_url": url, "model": "m", "billing": billing, "credential_file": "/k",
            "stream": true, "provider_only": [], "credits_blocked_on": null})
    };
    home.write("routes/paid.json", &route("metered", "https://provider.example/v1"));
    let mut plan = route("subscription", "https://api.openai.com/v1");
    plan["credits_blocked_on"] = json!("2026-12-23");
    home.write("routes/plan.json", &plan);
    home.write("roles/look.json", &json!({"routes": ["plan", "paid"], "view": {"read": [".", "/usr/share"]},
        "limits": {"max_requests": 30, "max_tool_calls": 60, "max_wall_seconds": 900}, "stop": {"stop_usd": "2.00"}}));
    let load = |route| settings(&home.config(), "look", route, &here);
    let first = load(None).unwrap();
    assert_eq!(first.view.unwrap().read, [here.to_str().unwrap(), "/usr/share"]);
    assert!(first.stop.is_none(), "money limits do not apply to a plan");
    assert_eq!(load(Some("paid")).unwrap().stop.unwrap().stop_usd, "2.00");
    assert!(load(Some("mock")).unwrap_err().contains("only: plan, paid"));
    home.write("roles/look.json", &json!({"routes": ["plan"], "tools": {}}));
    assert!(load(None).unwrap_err().contains("unknown field"));
}

#[test]
fn an_old_copy_of_a_thread_is_refused_and_can_be_forked() {
    let (url, seen) = serve(vec![says("one"), says("two"), says("three")]);
    let home = Home::new(&url);
    home.skein(&["ask", "first"]);
    let name = home.threads().pop().unwrap();
    let journal_file = home.thread(&name).join(journal::FILE);
    let backup = fs::read(&journal_file).unwrap();
    assert!(home.skein(&["ask", "--thread", &name, "second"]).status.success());
    fs::write(&journal_file, backup).unwrap();

    let refused = home.skein(&["ask", "--thread", &name, "third"]);
    assert!(text(&refused.stderr).contains("skein fork"), "{refused:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);

    let forked = home.skein(&["fork", "--thread", &name]);
    let new = text(&forked.stdout).trim().to_string();
    assert_ne!(new, name);
    assert_eq!(text(&home.skein(&["ask", "--thread", &new, "third"]).stdout), "three\n");
    let last = seen.lock().unwrap().last().unwrap()["messages"].to_string();
    assert!(last.contains("first") && last.contains("third") && !last.contains("second"), "{last}");
    let id = |n: &str| journal::read(&home.thread(n)).unwrap().0.id().to_string();
    assert_ne!(id(&new), id(&name));
}

fn call(id: &str, api: Api, billing: Option<BillingOutcome>) -> Vec<Record> {
    let request = ModelRequest {
        api,
        base_url: "x".into(),
        system: None,
        params: json!({}),
        request_sha256: "x".into(),
        reserved: PicoUsd::ZERO,
    };
    let mut out = vec![Record::Intent { id: id.into(), effect: Effect::Model(request) }];
    if let Some(b) = billing {
        let m = ModelReply::without_reply(ReplyStatus::Failed, b, "x".into());
        out.push(Record::Receipt { id: id.into(), duration_ms: 1, outcome: Outcome::Model(m) });
    }
    out
}

#[test]
fn the_stop_line_uses_an_estimate_and_never_hides_what_is_unknown() {
    let usd = |s: &str| PicoUsd::parse_decimal_str(s, false).unwrap();
    let paid = |s: &str| Some(BillingOutcome::Settled { cost_picos: usd(s) });
    let lost = || Some(BillingOutcome::Unknown { reason: "x".into(), reported_cost_picos: None });
    let spend = |calls: Vec<(Api, Option<BillingOutcome>)>| {
        let mut j = Journal::in_memory().unwrap();
        for (i, (api, b)) in calls.into_iter().enumerate() {
            call(&i.to_string(), api, b).into_iter().for_each(|r| j.append(r).unwrap());
        }
        Spend::of(j.thread()).unwrap()
    };
    let stop = StopConfig::default();
    use Api::{Chat, Responses};

    let s = spend(vec![(Chat, paid("1.50")), (Chat, paid("0.50"))]);
    assert_eq!((s.settled, s.unknown, s.estimate()), (usd("2.00"), 0, Some(usd("2.00"))));
    assert!(s.may_go_on(&stop, false).is_ok());
    // An unknown cost counts as the largest known one. An unanswered call is unknown too.
    let s = spend(vec![(Chat, paid("1.50")), (Chat, lost()), (Chat, None)]);
    assert_eq!((s.settled, s.unknown, s.estimate()), (usd("1.50"), 2, Some(usd("4.50"))));
    assert!(s.may_go_on(&stop, false).is_ok());
    let s = spend(vec![(Chat, paid("2.00")), (Chat, lost()), (Chat, lost())]);
    let err = s.may_go_on(&stop, true).unwrap_err();
    assert!(err.contains("Settled: $2") && err.contains("Unknown costs: 2"), "{err}");
    // Nothing to estimate by: the operator decides.
    let s = spend(vec![(Chat, lost())]);
    assert_eq!(s.estimate(), None);
    assert!(s.may_go_on(&stop, false).unwrap_err().contains("--accept-unknown-cost"));
    assert!(s.may_go_on(&stop, true).is_ok());
    // Exactly at the line is over it.
    assert!(spend(vec![(Chat, paid("5.00"))]).may_go_on(&stop, true).is_err());
    // Plan requests are not money, answered or not.
    let s = spend(vec![(Responses, Some(BillingOutcome::NotMetered)), (Responses, None)]);
    assert_eq!(s, Spend::default());
}

/// The engine itself asks before every paid request, whoever calls it.
#[test]
fn a_paid_run_stops_at_the_line_before_sending() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let key = home.0.join("key");
    fs::write(&key, "sk-planted-key").unwrap();
    fs::set_permissions(&key, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    // An address that cannot exist: a request would fail with a name error, not with the line.
    home.write("routes/paid.json", &json!({"base_url": "https://skein-test.invalid/v1", "model": "m",
        "billing": "metered", "credential_file": key}));
    home.write("roles/look.json", &json!({"routes": ["paid"]}));
    let cfg = settings(&home.config(), "look", None, Path::new("/")).unwrap();
    let dir = home.0.join("t");
    let mut j = Journal::open(&dir).unwrap();
    let paid = BillingOutcome::Settled { cost_picos: PicoUsd::parse_decimal_str("5.00", false).unwrap() };
    call("old", Api::Chat, Some(paid)).into_iter().for_each(|r| j.append(r).unwrap());
    drop(j);
    let run = |op: &str| {
        execute(&cfg, op, Go::Say("hi"), Some(&dir), CrashStep::None, CancelBoundary::None, Extras::default())
    };
    let err = run("a").unwrap_err();
    assert!(err.contains("stop line $5"), "{err}");
    let (t, _) = journal::read(&dir).unwrap();
    assert!(!t.has_effect("a"), "nothing was started");
}
