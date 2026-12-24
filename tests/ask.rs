//! `skein ask` with the real program, a home folder of its own and a model on this machine.
//! What the model does with commands is checked in `view.rs`.

use serde_json::{json, Value};
use skein::config::StopConfig;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go};
use skein::http_client::{Api, ModelReply, ReplyStatus};
use skein::journal::{self, Effect, Journal, ModelRequest, Next, Outcome, Record};
use skein::money::{BillingOutcome, PicoUsd};
use skein::role::settings;
use skein::spend::Spend;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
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
    /// The only route is a paid one, at an address that cannot exist: whatever gets as far as
    /// sending fails with a name error.
    fn paid(&self) {
        let key = self.0.join("key");
        fs::write(&key, "sk-planted-key").unwrap();
        fs::set_permissions(&key, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        self.write(
            "routes/paid.json",
            &json!({"base_url": "https://skein-test.invalid/v1", "model": "m",
            "billing": "metered", "credential_file": key}),
        );
        self.write("roles/look.json", &json!({"routes": ["paid"]}));
    }
    /// The command the list offers for its only thread, as words after `skein`.
    fn way(&self) -> Vec<String> {
        let list: Value = serde_json::from_slice(&self.skein(&["list", "-j"]).stdout).unwrap();
        list["threads"][0]["go_on"].as_str().map_or_else(Vec::new, |w| w.split(' ').skip(1).map(String::from).collect())
    }
    fn go(&self, words: &[String]) -> Output {
        self.skein(&words.iter().map(String::as_str).collect::<Vec<_>>())
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Skein never waits for a thread that is in use. Here, a program started by another test holds a
/// copy of every open lock for a moment, so these tests do.
fn unlocked<T>(mut act: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let began = std::time::Instant::now();
    loop {
        match act() {
            Err(e) if e.starts_with("writer_locked") && began.elapsed().as_secs() < 2 => {
                thread::sleep(std::time::Duration::from_millis(10))
            }
            done => return done,
        }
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
    let name = home.threads().pop().unwrap();
    assert_eq!(name, "capital-austria", "it is called by its question");
    assert!(notes.starts_with(&format!("look · mock · local · sees no files · thread {name}\n")), "{notes}");
    assert!(notes.contains("1 request(s) · tokens in: 200 (25% cached), out: 5"), "{notes}");
    let second = home.skein(&["reply", &name, "And the language?"]);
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

/// The command an error ends with, as words after `skein`: it is run as it stands.
fn advice(o: &Output) -> Vec<String> {
    let err = text(&o.stderr);
    let last = err.lines().last().unwrap();
    assert!(last.starts_with("skein: "), "{err}");
    last.rsplit_once("; try: skein ").expect(&err).1.split(' ').map(String::from).collect()
}

#[test]
fn what_looks_like_an_option_is_never_a_question() {
    let (url, seen) = serve(vec![says("Fine.")]);
    let home = Home::new(&url);
    let sent = || seen.lock().unwrap().len();
    for typo in ["-help", "-resend", "-?", "--resnd", "-v is what?", "-dx", "--"] {
        let o = home.skein(&["ask", typo]);
        assert!(o.status.code() == Some(2) && o.stdout.is_empty(), "{typo}: {o:?}");
    }
    assert_eq!((sent(), home.threads().len()), (0, 0), "nothing is sent, and no thread is left behind");

    let asked = home.skein(&["ask", "--", "-h"]);
    assert_eq!((text(&asked.stdout).as_str(), sent()), ("Fine.\n", 1), "{asked:?}");
    assert_eq!(seen.lock().unwrap()[0]["messages"][1]["content"], "-h");

    let name = home.threads().pop().unwrap();
    let before = fs::read(home.thread(&name).join(journal::FILE)).unwrap();
    for (args, code) in [
        (["reply", &name, "-resend"], 2),
        (["reply", &name, "-h"], 0),
        (["retry", &name, "-help"], 2),
        (["retry", &name, "--help"], 0),
    ] {
        assert_eq!(home.skein(&args).status.code(), Some(code), "{args:?}");
    }
    assert_eq!((sent(), home.threads().len()), (1, 1));
    assert_eq!(fs::read(home.thread(&name).join(journal::FILE)).unwrap(), before, "nor is anything written");
}

#[test]
fn every_command_explains_itself_and_does_nothing_else() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let all = text(&home.skein(&["-h"]).stdout);
    for word in ["ask", "fork", "list", "reply", "retry", "search", "show", "stop"] {
        for help in ["-h", "--help"] {
            let o = home.skein(&[word, help]);
            let said = text(&o.stdout);
            assert!(o.status.success() && o.stderr.is_empty() && said.lines().count() == 1, "{word} {help}: {o:?}");
            assert!(all.contains(said.trim_start_matches("usage: ")), "{said}");
        }
    }
    assert_eq!(home.skein(&["--help"]).stdout, home.skein(&["-h"]).stdout);
    // Options as getopt reads them: together, with the value attached, forgotten, or twice.
    for (args, why) in [
        (&["ask", "-n", "-resend", "q"][..], "option -n needs a value"),
        (&["ask", "-dn"], "option -n needs a value"),
        (&["ask", "-nx", "-n", "y", "q"], "given twice"),
        (&["show", "-fx", "y"], "unknown option -fx"),
        (&["ask", "two", "words"], "ask takes a question, in quotes; try: skein ask -h"),
        (&["reply", "x"], "reply takes a thread and a question; try: skein reply -h"),
        (&["list", "x"], "list takes nothing"),
        (&["lst"], "unknown command \"lst\"; try: skein -h"),
        (&["-x"], "unknown option -x"),
        (&[], "the application needs a terminal; try: skein -h"),
    ] {
        let o = home.skein(args);
        let err = text(&o.stderr);
        assert!(o.status.code() == Some(2) && o.stdout.is_empty() && err.lines().count() == 1, "{args:?}: {o:?}");
        assert!(err.starts_with("skein: ") && err.contains(why), "{args:?}: {err}");
    }
    assert!(!home.0.join(".local").exists(), "nothing was written");
}

#[test]
fn a_thread_is_named_by_its_question_or_by_him() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let ask = |args: &[&str]| text(&home.skein(&[&["ask", "-d"], args].concat()).stdout).trim().to_string();
    assert_eq!(ask(&["Where are timeouts handled?"]), "timeouts-handled");
    assert_eq!(ask(&["Where are the timeouts handled?"]), "timeouts-handled-2");
    assert_eq!(ask(&["Warum ist der Himmel blau?"]), "warum-ist-der");
    assert_eq!(ask(&["Größe?"]), "untitled");
    assert_eq!(ask(&["-dn", "mine", "q"]), "mine");
    let o = home.skein(&["ask", "-dnmine", "q"]);
    assert_eq!(o.status.code(), Some(2), "there it is already: {o:?}");
    assert_eq!(text(&o.stderr), "skein: there is already a thread called mine; try: skein show mine\n");
    let sent = seen.lock().unwrap().len();
    // The same question by the same name is his mistake, and not the application asking again.
    assert_eq!(home.skein(&["ask", "-n", "mine", "q"]).status.code(), Some(2));
    assert_eq!(seen.lock().unwrap().len(), sent);
}

#[test]
fn the_advice_after_a_failure_works() {
    // A useless reply: the question is kept, and repeating it needs a word from the operator.
    let (url, seen) = serve(vec![json!({"error": "busy"}), says("fine")]);
    let home = Home::new(&url);
    let failed = home.skein(&["ask", "hello"]);
    assert!(failed.status.code() == Some(1) && failed.stdout.is_empty());
    assert_eq!(seen.lock().unwrap().len(), 1, "nothing is repeated by itself");
    let next = advice(&failed);
    assert_eq!(next, ["retry", "hello"]);
    assert_eq!(home.way(), next, "the list says the same");
    assert_eq!(text(&home.go(&next).stdout), "fine\n");
    assert_eq!(seen.lock().unwrap()[1]["messages"][1]["content"], "hello");

    // Nothing to finish.
    let idle = home.skein(&["retry", "hello"]);
    assert_eq!(
        (idle.status.code(), text(&idle.stderr).as_str()),
        (Some(2), "skein: nothing to retry: this thread waits for a question\n")
    );
    assert!(home.way().is_empty());

    // A record that a crash cut short goes when the thread goes on.
    let file = home.thread("hello").join(journal::FILE);
    let whole = fs::read(&file).unwrap();
    fs::write(&file, [&whole[..], b"HJNL2 "].concat()).unwrap();
    assert!(home.skein(&["reply", "hello", "more"]).status.success());
    // Cut in the middle of the last reply: that request is sent again, and only by `retry`.
    let whole = fs::read(&file).unwrap();
    fs::write(&file, &whole[..whole.len() - 9]).unwrap();
    assert_eq!(home.way(), ["retry", "hello"]);
    let sent = seen.lock().unwrap().len();
    assert_eq!(text(&home.go(&home.way()).stdout), "fine\n");
    assert_eq!(seen.lock().unwrap().len(), sent + 1);

    // Damage in the middle cannot be repaired, only read.
    let whole = fs::read_to_string(&file).unwrap();
    fs::write(&file, whole.replacen("fine", "fake", 1)).unwrap();
    for args in [&["reply", "hello", "more"][..], &["retry", "hello"]] {
        let o = home.skein(args);
        assert!(o.status.code() == Some(2) && advice(&o) == ["show", "hello"], "{o:?}");
    }
    fs::write(&file, whole).unwrap();

    // Refused before anything was recorded: no empty thread is left behind, and nothing is advised.
    let before = home.threads().len();
    home.write(
        "routes/mock.json",
        &json!({"base_url": url, "model": "mock", "billing": "local",
        "credential_file": "/nonexistent/key"}),
    );
    let refused = home.skein(&["ask", "x"]);
    assert!(refused.status.code() == Some(2) && !text(&refused.stderr).contains("try:"), "{refused:?}");
    assert_eq!(home.threads().len(), before);
}

#[test]
fn what_a_tool_was_asked_stays_on_its_line_too() {
    let forged = "true \u{2028}ERROR: forged\u{2029}\nwarning: forged";
    let asks = json!({"model": "mock", "choices": [{"message": {"content": "note\u{2028}ERROR: x", "tool_calls": [
        {"id": "a", "type": "function", "function": {"name": "no\u{2028}ne", "arguments": json!({"path": forged}).to_string()}}]}}]});
    let (url, _) = serve(vec![asks, says("ok")]);
    let home = Home::new(&url);
    if !cfg!(target_os = "macos") {
        return;
    }
    home.write("roles/look.json", &json!({"routes": ["mock"], "view": {"read": ["."]}}));
    let out = home.skein(&["ask", "?"]);
    let err = text(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.lines().any(|l| l.starts_with("> no") && l.contains("ERROR: forged")), "{err}");
    assert!(!err.contains(['\u{2028}', '\u{2029}']) && !err.lines().any(|l| l.starts_with("warning")), "{err}");
}

/// A model once said it had read every line of a file when part of it had been cut.
#[test]
#[cfg(target_os = "macos")]
fn output_the_model_did_not_see_is_counted_for_both() {
    let runs = |command: &str| {
        json!({"model": "mock", "choices": [{"message": {"content": "", "tool_calls": [
            {"id": "a", "type": "function", "function": {"name": "exec", "arguments": json!({"command": command}).to_string()}}]}}]})
    };
    let (url, seen) = serve(vec![runs("seq 1 20000"), says("ok"), runs("echo '[5 bytes omitted]'"), says("ok")]);
    let home = Home::new(&url);
    home.write("roles/look.json", &json!({"routes": ["mock"], "view": {"read": ["."]}}));
    let (long, short) = (home.skein(&["ask", "?"]), home.skein(&["ask", "?"]));
    assert!(long.status.success() && short.status.success(), "{long:?} {short:?}");

    let seen = seen.lock().unwrap();
    let result = |n: usize| -> Value {
        let message = seen[n]["messages"].as_array().unwrap().last().unwrap().clone();
        serde_json::from_str(message["content"].as_str().unwrap()).unwrap()
    };
    let missing = result(1)["omitted_bytes"].as_u64().expect("the model is told");
    let notes = text(&long.stderr);
    assert!(notes.contains(&format!("exit 0, output cut for the model: {missing} bytes left out")), "{notes}");
    // A command cannot make it up.
    assert_eq!(result(3)["omitted_bytes"], Value::Null);
    assert!(!text(&short.stderr).contains("output cut"), "{short:?}");
}

/// Two folders with one thread, before anything was started in either.
#[test]
fn the_first_folder_owns_a_thread() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let (one, two, anchors) = (home.0.join("one"), home.0.join("two"), home.0.join("anchors"));
    fs::create_dir_all(&anchors).unwrap();
    fs::create_dir_all(&two).unwrap();
    drop(Journal::open(&one).unwrap());
    fs::copy(one.join(journal::FILE), two.join(journal::FILE)).unwrap();
    assert_eq!(unlocked(|| Journal::open(&one)).unwrap().anchor(&anchors), Ok(()));
    assert!(unlocked(|| Journal::open(&two)).unwrap().anchor(&anchors).unwrap_err().contains("copy of the thread"));
    assert_eq!(unlocked(|| Journal::open(&one)).unwrap().anchor(&anchors), Ok(()));
}

/// The same, at the same moment: only one of them ever sends anything.
#[test]
fn two_copies_at_once_cannot_both_go_on() {
    for _ in 0..40 {
        let (url, seen) = serve(vec![says("ok")]);
        let home = Home::new(&url);
        let anchors = home.0.join("anchors");
        fs::create_dir_all(&anchors).unwrap();
        let folders = ["one", "two"].map(|n| home.0.join(n));
        drop(Journal::open_for(&folders[0], Some("look")).unwrap());
        fs::create_dir_all(&folders[1]).unwrap();
        fs::copy(folders[0].join(journal::FILE), folders[1].join(journal::FILE)).unwrap();
        let cfg = settings(&home.config(), "look", None, Path::new("/")).unwrap().0;
        let start = std::sync::Barrier::new(2);
        let done = thread::scope(|s| {
            let runs = folders.each_ref().map(|dir| {
                let (cfg, anchors, start) = (&cfg, &anchors, &start);
                s.spawn(move || {
                    start.wait();
                    let run = || {
                        let extras = Extras { anchors: Some(anchors), role: Some("look"), ..Extras::default() };
                        execute(cfg, "a", Go::Say("hi"), Some(dir), CrashStep::None, CancelBoundary::None, extras)
                    };
                    unlocked(run).map(|o| o.assistant_text)
                })
            });
            runs.map(|r| r.join().unwrap())
        });
        assert_eq!(done.iter().filter(|r| r.is_ok()).count(), 1, "{done:?}");
        assert!(done.iter().any(|r| matches!(r, Err(e) if e.contains("copy of the thread"))), "{done:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(fs::read_dir(&anchors).unwrap().count(), 1, "nothing is left beside the anchor");
    }
}

#[test]
fn a_provider_error_stays_on_its_line_and_missing_counts_are_unknown() {
    let (url, _) = serve(vec![
        json!({"error": "x\u{2028}y\u{2029}z\u{85}\nERROR: forged\r\n\u{1b}[31mwarning:\tforged"}),
        json!({"model": "mock", "choices": [{"message": {"content": "ok"}}], "usage": {"prompt_tokens": 7}}),
    ]);
    let home = Home::new(&url);
    let err = text(&home.skein(&["ask", "?"]).stderr);
    assert!(!err.contains(['\u{2028}', '\u{2029}', '\u{85}']), "{err:?}");
    assert!(err.contains("forged") && !err.contains('\u{1b}'), "{err}");
    assert!(!err.lines().any(|l| l.starts_with("ERROR: forged") || l.trim().starts_with("warning")), "{err}");
    let name = home.threads().pop().unwrap();
    let err = text(&home.skein(&["reply", &name, "?"]).stderr);
    assert!(err.contains("tokens in: 7, out: unknown"), "{err}");
}

#[test]
fn a_thread_shows_what_it_cost_on_any_route() {
    let mut paid = says("one");
    paid["usage"]["cost"] = json!("2.00");
    let (url, _) = serve(vec![paid, says("two")]);
    let home = Home::new(&url);
    home.write("routes/paid.json", &json!({"base_url": url, "model": "mock", "billing": "metered"}));
    home.write("roles/look.json", &json!({"routes": ["paid", "mock"]}));
    home.skein(&["ask", "?"]);
    let name = home.threads().pop().unwrap();
    let err = text(&home.skein(&["reply", "-m", "mock", &name, "?"]).stderr);
    assert!(err.contains("· local ·") && err.contains("this thread cost $2"), "{err}");
}

#[test]
fn mistakes_are_refused_before_anything_is_sent() {
    let (url, seen) = serve(vec![says("no")]);
    let home = Home::new(&url);
    home.write("roles/other.json", &json!({"routes": ["mock"]}));
    home.write("roles/odd.json", &json!({"routes": ["mock"], "stop": {"stop_usd": "0"}}));
    assert!(home.skein(&["ask", "one"]).status.success());
    let name = home.threads().pop().unwrap();
    // A thread stays with its role, even if someone copies it into the folder of another.
    let threads = home.0.join(".local/state/skein/threads");
    fs::create_dir_all(threads.join("other/copy")).unwrap();
    fs::copy(home.thread(&name).join(journal::FILE), threads.join("other/copy").join(journal::FILE)).unwrap();
    for (args, why) in [
        (vec!["ask"], "takes a question"),
        (vec!["ask", " "], "the question is empty"),
        (vec!["ask", "-r", "../look", "x"], "lower-case"),
        (vec!["ask", "-r", "none", "x"], "none.json"),
        (vec!["ask", "-n", "A b", "x"], "lower-case"),
        (vec!["ask", "-m", "else", "x"], "may not use route"),
        (vec!["reply", "nope", "x"], "there is no thread \"nope\"; try: skein list"),
        (vec!["reply", "../x", "x"], "no thread"),
        (vec!["reply", "other:one", "x"], "no thread"),
        (vec!["reply", "copy", "x"], "belongs to role \"look\""),
        (vec!["fork", "copy"], "belongs to role \"look\""),
        (vec!["ask", "-r", "odd", "x"], "must be positive"),
    ] {
        let out = home.skein(&args);
        let err = text(&out.stderr);
        assert!(err.contains(why), "{args:?}: {err}");
        assert!(out.status.code() == Some(2) && err.lines().count() == 1, "{args:?}: {err}");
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
    home.write("routes/near.json", &json!({"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": "metered"}));
    home.write(
        "roles/look.json",
        &json!({"routes": ["plan", "paid", "near"], "view": {"read": [".", "/usr/share"]},
        "limits": {"max_requests": 30, "max_tool_calls": 60, "max_wall_seconds": 900}, "stop": {"stop_usd": "2.00"}}),
    );
    let load = |route| settings(&home.config(), "look", route, &here).map(|s| s.0);
    let first = load(None).unwrap();
    assert_eq!(first.view.unwrap().read, [here.to_str().unwrap(), "/usr/share"]);
    assert!(first.stop.is_none(), "money limits do not apply to a plan");
    assert_eq!(load(Some("paid")).unwrap().stop.unwrap().stop_usd, "2.00");
    assert!(load(Some("mock")).unwrap_err().contains("only: plan, paid, near"));
    assert!(load(Some("near")).unwrap().stop.is_none(), "nor to a route on this machine");
    home.write("roles/look.json", &json!({"routes": ["plan"], "tools": {}}));
    assert!(load(None).unwrap_err().contains("unknown field"));
}

#[test]
fn an_old_copy_of_a_thread_is_refused_and_can_be_forked() {
    let (url, seen) = serve(vec![says("one"), says("two"), says("another"), says("three")]);
    let home = Home::new(&url);
    home.skein(&["ask", "first"]);
    let name = home.threads().pop().unwrap();
    let journal_file = home.thread(&name).join(journal::FILE);
    let backup = fs::read(&journal_file).unwrap();
    assert!(home.skein(&["reply", &name, "second"]).status.success());
    fs::write(&journal_file, backup).unwrap();

    let refused = home.skein(&["reply", &name, "third"]);
    assert!(text(&refused.stderr).contains("skein fork"), "{refused:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);

    // A second folder with the same thread is refused too, even if nothing is missing yet.
    let copy = home.thread("copy");
    fs::create_dir(&copy).unwrap();
    home.skein(&["ask", "another"]);
    let whole = home.threads().into_iter().find(|n| *n != name && n != "copy").unwrap();
    fs::copy(home.thread(&whole).join(journal::FILE), copy.join(journal::FILE)).unwrap();
    assert_eq!(advice(&home.skein(&["reply", "copy", "x"])), ["fork", "copy"]);
    // Restored to somewhere else it can be read there, and goes on only as a copy among the others.
    let elsewhere = home.0.join("re stored");
    fs::rename(&copy, &elsewhere).unwrap();
    let path = elsewhere.to_str().unwrap();
    let o = home.skein(&["reply", path, "x"]);
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains(&format!("try: skein fork '{path}'")), "{o:?}");
    assert_eq!(text(&home.skein(&["show", "-l", path]).stdout), "another\n");
    assert_eq!(text(&home.skein(&["fork", path]).stdout), "re-stored\n");

    let forked = home.skein(&["fork", &name]);
    let new = text(&forked.stdout).trim().to_string();
    assert_eq!(new, format!("{name}-2"));
    assert_eq!(text(&home.skein(&["reply", &new, "third"]).stdout), "three\n");
    let last = seen.lock().unwrap().last().unwrap()["messages"].to_string();
    assert!(last.contains("first") && last.contains("third") && !last.contains("second"), "{last}");
    let id = |n: &str| journal::read(&home.thread(n)).unwrap().0.id().to_string();
    assert_ne!(id(&new), id(&name));
}

fn call(id: &str, api: Api, billing: Option<BillingOutcome>) -> Vec<Record> {
    let request = ModelRequest {
        api,
        base_url: "x".into(),
        billing: None,
        system: None,
        params: json!({}),
        request_sha256: "x".into(),
        reserved: PicoUsd::ZERO,
    };
    let mut out = vec![Record::Intent { id: id.into(), effect: Effect::Model(request) }];
    if let Some(b) = billing {
        let m = ModelReply::without_reply(ReplyStatus::Failed, b, "x".into());
        out.push(Record::Receipt { id: id.into(), duration_ms: 1, outcome: Outcome::Model(Box::new(m)) });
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
    assert_eq!((s.settled, s.unknown, s.estimate()), (usd("2.00"), 0, Ok(Some(usd("2.00")))));
    assert!(s.may_go_on(&stop, false).is_ok());
    // An unknown cost counts as the largest known one. An unanswered call is unknown too.
    let s = spend(vec![(Chat, paid("1.50")), (Chat, lost()), (Chat, None)]);
    assert_eq!((s.settled, s.unknown, s.estimate()), (usd("1.50"), 2, Ok(Some(usd("4.50")))));
    assert!(s.may_go_on(&stop, false).is_ok());
    let s = spend(vec![(Chat, paid("2.00")), (Chat, lost()), (Chat, lost())]);
    let err = s.may_go_on(&stop, true).unwrap_err();
    assert!(err.contains("Settled: $2") && err.contains("Unknown costs: 2"), "{err}");
    // Nothing to estimate by: the operator decides.
    let s = spend(vec![(Chat, lost())]);
    assert_eq!(s.estimate(), Ok(None));
    assert!(s.may_go_on(&stop, false).unwrap_err().contains("--accept-unknown-cost"));
    assert!(s.may_go_on(&stop, true).is_ok());
    // Too much to compute is too much, whatever the operator accepts.
    let vast = Some(PicoUsd::from_picos(i128::MAX).unwrap());
    let odd = || Some(BillingOutcome::Unknown { reason: "x".into(), reported_cost_picos: vast });
    let s = spend(vec![(Chat, odd()), (Chat, odd())]);
    assert!(s.may_go_on(&stop, true).unwrap_err().contains("too large"));
    // Exactly at the line is over it.
    assert!(spend(vec![(Chat, paid("5.00"))]).may_go_on(&stop, true).is_err());
    // Plan requests are not money, answered or not.
    let s = spend(vec![(Responses, Some(BillingOutcome::NotMetered)), (Responses, None)]);
    assert_eq!(s, Spend::default());
}

/// Without a connection there was no request, so its cost is known and nothing is in doubt.
#[test]
fn a_request_that_never_left_costs_nothing_and_the_thread_goes_on() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.paid();
    let failed = home.skein(&["ask", "hello"]);
    let err = text(&failed.stderr);
    assert!(
        failed.status.code() == Some(1) && err.contains("nothing was sent") && !err.contains("billed"),
        "{failed:?}"
    );
    assert_eq!(
        (home.way(), advice(&failed)),
        (vec!["retry".into(), "hello".into()], vec!["retry".into(), "hello".into()])
    );
    for args in [&["retry", "hello"][..], &["reply", "hello", "again"]] {
        let err = text(&home.skein(args).stderr);
        assert!(err.contains("nothing was sent") && !err.contains("cannot be estimated"), "{args:?}: {err}");
    }

    // Nobody listens, or whoever does cannot be spoken to in private.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let deaf = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain = deaf.local_addr().unwrap();
    thread::spawn(move || deaf.incoming().for_each(|s| drop(s.unwrap().write_all(b"HTTP/1.1 400 Bad\r\n\r\n"))));
    for url in [format!("http://{closed}/v1"), format!("https://{plain}/v1")] {
        let home = Home::new(&url);
        home.write("routes/mock.json", &json!({"base_url": url, "model": "mock", "billing": "metered"}));
        let failed = home.skein(&["ask", "hello"]);
        let (t, _) = journal::read(&home.thread(&home.threads()[0])).unwrap();
        assert!(!t.last_call_unanswered(), "{url}: {failed:?}");
        assert_eq!(Spend::of(&t).unwrap(), Spend::default(), "{url}");
    }
}

/// A rejected key, or a Ctrl-C during the first reply: nobody can say what it cost.
#[test]
fn an_unknown_cost_names_the_word_that_goes_on() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.paid();
    home.skein(&["ask", "hello"]);
    let name = home.threads().pop().unwrap();
    let add = |id: &str, billing: BillingOutcome| {
        let mut j = unlocked(|| Journal::open_existing(&home.thread(&name), Some("look"))).unwrap();
        call(id, Api::Chat, Some(billing)).into_iter().for_each(|r| j.append(r).unwrap());
    };
    let flag = "--accept-unknown-cost";
    add("lost", BillingOutcome::Unknown { reason: "http_error_401".into(), reported_cost_picos: None });

    // Without the word it is refused, and the refusal names it. His words are kept.
    let refused = home.skein(&["reply", &name, "more"]);
    assert!(
        refused.status.code() == Some(1) && text(&refused.stderr).contains("is unknown and cannot be estimated"),
        "{refused:?}"
    );
    assert_eq!(advice(&refused), ["retry", flag, "hello"]);
    add("lost too", BillingOutcome::Unknown { reason: "http_error_401".into(), reported_cost_picos: None });
    assert_eq!(home.way(), ["retry", flag, "hello"]);
    for args in [&["retry", flag, "hello"][..], &["reply", flag, "hello", "again"]] {
        let err = text(&home.skein(args).stderr);
        assert!(
            err.contains("nothing was sent") && !err.contains("is unknown and cannot"),
            "it was let through: {args:?}: {err}"
        );
    }

    // Once there is a cost to estimate by, nobody has to accept anything.
    add("paid", BillingOutcome::Settled { cost_picos: PicoUsd::parse_decimal_str("0.01", false).unwrap() });
    assert!(!home.way().contains(&flag.to_string()));

    // At the stop line there is nothing to try: the line is the role's.
    add("dear", BillingOutcome::Settled { cost_picos: PicoUsd::parse_decimal_str("5.00", false).unwrap() });
    let refused = home.skein(&["reply", &name, "more"]);
    let err = text(&refused.stderr);
    assert!(refused.status.code() == Some(1) && err.contains("stop line $5") && !err.contains("try:"), "{err}");
}

/// The engine itself asks before every paid request, whoever calls it.
#[test]
fn a_paid_run_stops_at_the_line_before_sending() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.paid();
    let cfg = settings(&home.config(), "look", None, Path::new("/")).unwrap().0;
    let dir = home.0.join("t");
    let mut j = Journal::open(&dir).unwrap();
    let paid = BillingOutcome::Settled { cost_picos: PicoUsd::parse_decimal_str("5.00", false).unwrap() };
    call("old", Api::Chat, Some(paid)).into_iter().for_each(|r| j.append(r).unwrap());
    drop(j);
    let run = |op: &str| {
        let go = Go::Say("hi");
        let anchors = home.0.join("anchors");
        unlocked(|| {
            let extras = Extras { anchors: Some(&anchors), ..Extras::default() };
            execute(&cfg, op, go, Some(&dir), CrashStep::None, CancelBoundary::None, extras)
        })
    };
    let err = run("a").unwrap_err();
    assert!(err.contains("stop line $5"), "{err}");
    let (t, _) = journal::read(&dir).unwrap();
    assert!(!t.has_effect("a"), "nothing was started");
}

/// The id names a file outside the thread, so a crafted one must never be used.
#[test]
fn a_crafted_thread_id_is_refused() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let dir = home.0.join("t");
    drop(Journal::open(&dir).unwrap());
    let file = dir.join(journal::FILE);
    let good = fs::read_to_string(&file).unwrap();
    let id = journal::read(&dir).unwrap().0.id().to_string();
    for bad in [
        "",
        "/tmp/skein-evil/0000000000000000",
        "../../../../../../tmp/skein-evil",
        &id.to_uppercase().replace('0', "A"),
    ] {
        let payload = good.lines().nth(1).unwrap().replace(&id, bad);
        let zeros = "0".repeat(64);
        let sha = skein::durability::sha256_hex(format!("HJNL2|1|{zeros}|{payload}").as_bytes());
        fs::write(&file, format!("HJNL2 1 {} {zeros} {sha}\n{payload}\nEND {sha}\n", payload.len())).unwrap();
        let err = journal::read(&dir).map(|_| ()).unwrap_err();
        assert!(err.contains("malformed thread id") || err.contains("has no id"), "{bad}: {err}");
    }
}

/// The engine keeps the same anchors, whoever calls it (`examples/run.rs`).
fn engine() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/run")
}

struct Runs {
    home: Home,
    settings: PathBuf,
    seen: Arc<Mutex<Vec<Value>>>,
}

impl Runs {
    fn new(replies: usize) -> Self {
        let (url, seen) = serve((0..replies).map(|_| says("ok")).collect());
        let home = Home::new(&url);
        let route = json!({"base_url": url, "model": "mock", "billing": "local"});
        home.write("run.json", &json!({"route": route}));
        let settings = home.config().join("run.json");
        Self { home, settings, seen }
    }
    fn command(&self, thread: &Path, more: &[&str]) -> Command {
        let mut c = Command::new(engine());
        c.arg("--config").arg(&self.settings).arg("--thread").arg(thread).args(more);
        c.env("HOME", &self.home.0).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }
    fn run(&self, thread: &Path, more: &[&str]) -> Result<(), String> {
        unlocked(|| {
            let out = self.command(thread, more).output().unwrap();
            let err = text(&out.stderr);
            if out.status.success() {
                Ok(())
            } else {
                Err(err)
            }
        })
    }
    fn copy(&self, from: &Path, name: &str) -> PathBuf {
        let to = self.home.0.join(name);
        fs::create_dir_all(&to).unwrap();
        for file in [journal::FILE, "writer.lock"] {
            fs::copy(from.join(file), to.join(file)).unwrap();
        }
        to
    }
    fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

#[test]
fn the_engine_refuses_an_older_copy_instead_of_sending_again() {
    let r = Runs::new(3);
    let thread = r.home.0.join("thread");
    r.run(&thread, &["--prompt", "do it once"]).unwrap();
    // As a backup would hold it: the message is there, the request it led to is not.
    let old = r.copy(&thread, "old");
    let whole = fs::read(old.join(journal::FILE)).unwrap();
    let cut = whole.windows(8).position(|w| w == b"HJNL2 3 ").unwrap();
    fs::write(old.join(journal::FILE), &whole[..cut]).unwrap();
    assert_eq!(journal::read(&old).unwrap().0.next(), Next::CallModel, "it wants to send");

    for more in [&[][..], &["--resend"], &["--prompt", "again"]] {
        let err = r.run(&old, more).unwrap_err();
        assert!(err.contains("copy of the thread"), "{more:?}: {err}");
    }
    assert_eq!(fs::read(old.join(journal::FILE)).unwrap(), &whole[..cut], "a refused copy is untouched");
    // Put back in the place of the original, it is still older than what was started.
    fs::write(thread.join(journal::FILE), &whole[..cut]).unwrap();
    assert!(r.run(&thread, &[]).unwrap_err().contains("copy of the thread"));
    assert_eq!(r.requests(), 1);
    fs::write(thread.join(journal::FILE), &whole).unwrap();

    // A fork goes on, and only the operator's own command sends the message again.
    let new = r.home.0.join("new");
    Journal::fork(&old, &new).unwrap();
    assert_eq!(r.requests(), 1);
    r.run(&new, &[]).unwrap();
    r.run(&thread, &["--prompt", "the original goes on too"]).unwrap();
    assert_eq!(r.requests(), 3);
}

#[test]
fn the_engine_refuses_a_second_copy_while_the_original_goes_on() {
    let r = Runs::new(2);
    let thread = r.home.0.join("thread");
    r.run(&thread, &["--prompt", "one"]).unwrap();
    let copy = r.copy(&thread, "copy");
    assert!(r.run(&copy, &["--prompt", "next"]).unwrap_err().contains("copy of the thread"));
    r.run(&thread, &["--prompt", "next"]).unwrap();
    assert!(r.run(&copy, &["--prompt", "next"]).unwrap_err().contains("copy of the thread"));
    assert_eq!(r.requests(), 2);
}

#[test]
fn two_copies_run_at_once_send_one_request() {
    for _ in 0..10 {
        let r = Runs::new(2);
        let made = r.home.0.join("made");
        drop(Journal::open(&made).unwrap());
        // Both are copies, so that this process never held the lock of either.
        let both =
            [r.copy(&made, "one"), r.copy(&made, "two")].map(|t| r.command(&t, &["--prompt", "hi"]).spawn().unwrap());
        let ended = both.map(|c| c.wait_with_output().unwrap());
        assert_eq!(ended.iter().filter(|o| o.status.success()).count(), 1, "{ended:?}");
        assert!(ended.iter().any(|o| text(&o.stderr).contains("copy of the thread")), "{ended:?}");
        assert_eq!(r.requests(), 1);
    }
}

#[test]
fn a_stored_thread_never_runs_without_an_anchor() {
    let r = Runs::new(1);
    let thread = r.home.0.join("thread");
    let cfg = skein::config::SkeinConfig::load_from_path(&r.settings).unwrap();
    let bare =
        execute(&cfg, "a", Go::Say("hi"), Some(&thread), CrashStep::None, CancelBoundary::None, Extras::default());
    assert!(bare.unwrap_err().contains("needs a folder for its anchor"));
    let homeless = r.command(&thread, &["--prompt", "hi"]).env_remove("HOME").output().unwrap();
    assert!(text(&homeless.stderr).contains("HOME is not set"));
    assert!(!thread.exists() && r.requests() == 0, "refused before anything is created");

    // Nothing is stored, so there is nothing to copy, and no folder is made.
    let mut c = Command::new(engine());
    c.arg("--config").arg(&r.settings).args(["--prompt", "hi", "--no-store"]);
    assert!(c.env_remove("HOME").output().unwrap().status.success());
    assert!(!r.home.0.join(".local").exists());
}
