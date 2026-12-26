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
    fn records(&self, name: &str) -> usize {
        journal::read(&self.thread(name)).unwrap().0.records.len()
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
    let host = url.split('/').nth(2).unwrap();
    let head = format!("look · mock · {host} · local · sees no files · thread {name}\n");
    assert!(notes.starts_with(&head), "{notes}");
    assert!(notes.contains("1 request · tokens in: 200 (25% cached), out: 5"), "{notes}");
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
    for typo in ["-effort", "-exec", "-resend", "-?", "--resnd", "-v is what?", "-dx", "--"] {
        let o = home.skein(&["ask", typo]);
        assert!(o.status.code() == Some(2) && o.stdout.is_empty(), "{typo}: {o:?}");
    }
    // Read as `-h` and `-e lp`, it is a wish for help all the same.
    let o = home.skein(&["ask", "-help"]);
    assert!(o.status.success() && text(&o.stdout).starts_with("usage: skein ask"), "{o:?}");
    assert_eq!((sent(), home.threads().len()), (0, 0), "nothing is sent, and no thread is left behind");

    let asked = home.skein(&["ask", "--", "-h"]);
    assert_eq!((text(&asked.stdout).as_str(), sent()), ("Fine.\n", 1), "{asked:?}");
    assert_eq!(seen.lock().unwrap()[0]["messages"][1]["content"], "-h");

    let name = home.threads().pop().unwrap();
    let before = fs::read(home.thread(&name).join(journal::FILE)).unwrap();
    for (args, code) in [
        (["reply", &name, "-resend"], 2),
        (["reply", &name, "-h"], 0),
        (["retry", &name, "-help"], 0),
        (["retry", &name, "-effort"], 2),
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
    for word in [
        "add", "ask", "cost", "effort", "fork", "list", "model", "name", "put-away", "refresh", "reply", "retry",
        "search", "shorten", "show", "stop",
    ] {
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
        (&["list", "x"], "there is no thread \"x\""),
        (&["list", "x", "y"], "list takes a thread"),
        (&["model", "x", "y", "z"], "model takes a thread and a route; try: skein model -h"),
        (&["name", "x"], "name takes a thread and a name"),
        (&["show"], "show takes a thread; try: skein show -h"),
        (&["show", "x", "y", "z"], "show takes a thread and a page"),
        (&["lst"], "unknown command \"lst\"; try: skein list -h"),
        (&["shwo"], "unknown command \"shwo\"; try: skein show -h"),
        (&["compact"], "unknown command \"compact\"; try: skein shorten -h"),
        (&["ls"], "unknown command \"ls\"; try: skein list -h"),
        (&["zebra"], "unknown command \"zebra\"; try: skein -h"),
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
    assert!(text(&refused.stderr).contains("the key's file is missing: /nonexistent/key"), "{refused:?}");
    assert_eq!(home.threads().len(), before);
    // Whoever only looks is told the same.
    let said = text(&home.skein(&["model"]).stdout);
    assert!(said.contains("mock  cannot be used: the key's file is missing"), "{said}");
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

/// What it used is for the owner, and for him only where it is worth a word.
#[cfg(target_os = "macos")]
#[test]
fn what_a_command_used_is_told_to_the_owner_and_not_to_the_model() {
    let runs = |command: &str| {
        json!({"model": "mock", "choices": [{"message": {"content": "", "tool_calls": [
            {"id": "a", "type": "function", "function": {"name": "exec", "arguments": json!({"command": command}).to_string()}}]}}]})
    };
    let work = "perl -e '1 while (times)[0] < 1.1' && /bin/echo done";
    let (url, seen) = serve(vec![runs(work), runs("true"), says("ok")]);
    let home = Home::new(&url);
    home.write("roles/look.json", &json!({"routes": ["mock"], "view": {"read": ["."]}}));
    let done = home.skein(&["ask", "?"]);
    let notes = text(&done.stderr);
    let told: Vec<&str> = notes.lines().filter(|l| l.contains("exit 0")).collect();
    assert!(told[0].contains(" s of processor time, ") && told[0].ends_with(" MB of memory"), "{notes}");
    assert!(told[1].ends_with(" ms"), "little work says nothing: {notes}");
    let sent = seen.lock().unwrap().iter().map(Value::to_string).collect::<String>();
    assert!(sent.contains("done") && !sent.contains("_us") && !sent.contains("peak_rss"), "{sent}");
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
    assert!(load(None).unwrap_err().contains("line 1: there is no setting \"tools\"; man skein lists them"));
    // One wrong letter in a file he wrote, and what he meant is not buried under all settings there are.
    home.write("roles/look.json", &json!({"routes": ["near"]}));
    for (text, why) in [
        (r#""billing": "local", "effort": ["low"]"#, r#"there is no setting "effort"; perhaps it is "efforts""#),
        (r#""billing": "local", "wibble": 1"#, r#"there is no setting "wibble"; man skein lists them"#),
        (r#""billing": "free""#, r#"there is no value "free"; there is metered, subscription, local"#),
        (r#""billing": "local", "max_tokens": "9""#, r#"string "9", where a whole number belongs"#),
        (r#""model": "n""#, "duplicate JSON key"),
        (r#""stream": true"#, r#"the setting "billing" is missing"#),
        (r#""billing": "local","#, "trailing comma"),
    ] {
        let file = home.config().join("routes/near.json");
        fs::write(&file, format!("{{\"base_url\": \"http://127.0.0.1:9/v1\", \"model\": \"m\",\n{text}}}")).unwrap();
        let said = load(None).unwrap_err();
        assert!(said.contains(why) && said.contains("near.json") && said.len() < 260, "{text}: {said}");
    }
    fs::remove_file(home.config().join("routes/near.json")).unwrap();
    assert!(load(None).unwrap_err().starts_with("there is no route \"near\""));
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

/// Two ways to one address: `mock`, and `dear`, which names a provider, a price and a small context.
fn two_routes(home: &Home, url: &str, checked: &str) {
    home.write(
        "routes/dear.json",
        &json!({"base_url": url, "model": "mock", "billing": "metered", "provider_only": ["acme"],
        "reasoning_effort": "high", "efforts": ["high"], "context_tokens": 250,
        "price": {"input_usd": "3.00", "cached_input_usd": "0.30", "output_usd": "15.00", "checked_on": checked}}),
    );
    home.write("roles/look.json", &json!({"routes": ["mock", "dear"], "system_prompt": "Be brief."}));
}

#[test]
fn a_model_is_chosen_with_all_that_belongs_to_it_and_stays_with_the_thread() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    two_routes(&home, &url, "2020-01-31");
    let host = url.split('/').nth(2).unwrap();
    let sent = || seen.lock().unwrap().len();
    let model = |args: &[&str]| home.skein(&[&["model"], args].concat());

    let all = text(&model(&[]).stdout);
    let dear = format!(
        "dear  mock · acme at {host} · effort high · paid per request · \
         $3.00 in, $0.30 cached, $15.00 out per million tokens, checked 2020-01-31, may be out of date\n"
    );
    assert_eq!(all, format!("* mock  mock · {host} · local\n  {dear}"));
    assert!(home.skein(&["ask", "-n", "x", "one"]).status.success());
    // Now it also says how much of that model the thread takes.
    let fills = |all: &str| all.trim_end().rsplit_once(" · this thread fills ").map(|(rest, _)| format!("{rest}\n"));
    assert_eq!(fills(&text(&model(&["x"]).stdout)), Some(all.clone()));

    // Choosing sends nothing, and is there for whoever goes on: the shell and the application alike.
    let o = model(&["x", "dear"]);
    assert!(o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
    assert!(fills(&text(&model(&["x"]).stdout)).unwrap().ends_with(&format!("* {dear}")));
    assert_eq!(sent(), 1);
    let state = |name: &str| -> Value {
        let list: Value = serde_json::from_slice(&home.skein(&["list", "-aj"]).stdout).unwrap();
        list["threads"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap().clone()
    };
    let who = format!("acme at {host}");
    assert_eq!((&state("x")["state"], &state("x")["new_provider"]), (&json!("finished"), &json!(who)));

    // The application must have shown him who that is. Nothing is sent or written until then.
    let after = state("x")["records"].to_string();
    for told in [&[][..], &["--told", "somebody else"]] {
        let o = home.skein(&[&["reply", "-d", "--after", &after], told, &["x", "two"]].concat());
        assert!(o.status.code() == Some(2) && text(&o.stderr).contains(&format!("{who} has not seen this")), "{o:?}");
    }
    assert_eq!((sent(), state("x")["records"].to_string()), (1, after.clone()));
    let told = home.skein(&["reply", "--after", &after, "--told", &who, "x", "two"]);
    assert!(told.status.success(), "{told:?}");
    // From here on he has seen it, and it stays with that route, effort and all.
    let o = home.skein(&["reply", "--accept-unknown-cost", "x", "three"]);
    assert!(o.status.success() && !text(&o.stderr).contains("has not seen"), "{o:?}");
    for body in &seen.lock().unwrap()[1..] {
        assert_eq!((&body["reasoning"]["effort"], &body["provider"]["only"]), (&json!("high"), &json!(["acme"])));
    }

    // Other defaults, other files: a thread keeps what it had, or says that it cannot.
    home.write("roles/look.json", &json!({"routes": ["dear", "mock"]}));
    assert!(home.skein(&["ask", "-n", "y", "-m", "mock", "one"]).status.success());
    home.write("roles/look.json", &json!({"routes": ["mock", "dear"]}));
    assert_eq!(state("x")["new_provider"], Value::Null);
    assert!(model(&["y", "nope"]).status.code() == Some(2) && sent() == 4);
    home.write("routes/dear.json", &json!({"base_url": url, "model": "mock", "billing": "metered"}));
    assert!(text(&home.skein(&["reply", "x", "?"]).stderr).contains("has changed since"));
    assert_eq!(sent(), 4, "no other route is taken instead");
    // One that cannot be used is shown with the reason, beside the others.
    home.write("routes/dear.json", &json!({"base_url": url, "model": "mock", "billing": "free"}));
    let all = text(&model(&["y"]).stdout);
    assert!(all.starts_with("* mock  mock") && all.contains("  dear  cannot be used: ~/.config"), "{all}");
}

/// Three routes to one address, with other levels each; `bare` does not say which it takes.
fn levels(home: &Home, url: &str) {
    let route = |efforts: Value, own: Value| {
        json!({"base_url": url, "model": "mock", "billing": "metered", "provider_only": ["acme"],
            "efforts": efforts, "reasoning_effort": own})
    };
    home.write("routes/wide.json", &route(json!(["low", "high", "xhigh"]), json!("low")));
    home.write("routes/slim.json", &route(json!(["low", "high"]), Value::Null));
    home.write("routes/bare.json", &route(json!([]), Value::Null));
    home.write("roles/look.json", &json!({"routes": ["wide", "slim", "bare"]}));
}

#[test]
fn an_effort_is_pinned_to_the_thread_and_never_turned_into_another() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    levels(&home, &url);
    let sent = || seen.lock().unwrap().len();
    let last = || seen.lock().unwrap().last().unwrap()["reasoning"]["effort"].clone();
    let run = |args: &[&str]| {
        let o = home.skein(args);
        (o.status.code().unwrap(), text(&o.stdout), text(&o.stderr))
    };
    let reply = |more: &[&str]| run(&[&["reply", "--accept-unknown-cost"], more, &["x", "hi"]].concat());
    assert_eq!(run(&["effort"]).1, "* default  low\n  low\n  high\n  xhigh\n");

    // Without a pin the route's own counts, and it is not called pinned.
    let (_, _, err) = run(&["ask", "-n", "x", "one"]);
    assert!(err.contains(" · effort low · ") && last() == "low", "{err}");
    let before = home.records("x");
    assert_eq!(run(&["effort", "x", "xhigh"]), (0, String::new(), String::new()));
    assert_eq!((sent(), home.records("x")), (1, before + 1), "on record, and nothing sent");
    assert_eq!(run(&["effort", "x"]).1, "  default  low\n  low\n  high\n* xhigh  pinned\n");
    let (_, _, err) = reply(&[]);
    assert!(err.contains(" · effort xhigh, pinned · ") && last() == "xhigh", "{err}");

    // `slim` does not take it. OpenRouter would make it `high` without a word; Skein sends nothing.
    let (count, before) = (sent(), home.records("x"));
    let why = "route \"slim\" takes effort low, high, and not \"xhigh\"";
    for args in [&["model", "x", "slim"][..], &["reply", "-m", "slim", "x", "hi"], &["retry", "-m", "slim", "x"]] {
        let (code, _, err) = run(args);
        assert!(code == 2 && err.contains(why) && err.contains("pinned to"), "{args:?}: {err}");
    }
    let all = run(&["model", "x"]).1;
    assert!(all.contains("* wide") && all.contains(&format!("  slim  cannot be used: {why}")), "{all}");
    for (args, why) in [
        (["effort", "x", "medium"], "takes effort low, high, xhigh, and not \"medium\""),
        (["effort", "x", "LOW"], "and not \"LOW\""),
    ] {
        let (code, _, err) = run(&args);
        assert!(code == 2 && err.contains(why), "{err}");
    }
    assert!(run(&["ask", "-m", "bare", "-e", "high", "?"]).2.contains("does not say which efforts its model takes"));
    assert_eq!((sent(), home.records("x"), home.threads().len()), (count, before, 1), "nothing sent, nothing written");

    // One that both take goes along to the other model, and so does its being pinned.
    assert_eq!(run(&["model", "-e", "high", "x", "slim"]).0, 0);
    assert!(reply(&[]).2.contains(" · effort high, pinned · ") && last() == "high");
    assert_eq!(run(&["model", "x", "wide"]).0, 0);
    assert!(reply(&[]).2.contains(" · effort high, pinned · ") && last() == "high");
    // Other defaults do not reach a pinned thread.
    let mut wide: Value = serde_json::from_slice(&fs::read(home.config().join("routes/wide.json")).unwrap()).unwrap();
    wide["reasoning_effort"] = json!("xhigh");
    home.write("routes/wide.json", &wide);
    assert_eq!((reply(&[]).0, last()), (0, json!("high")));
    // The pin comes off, and the route counts again.
    assert_eq!(reply(&["-e", "default"]).0, 0);
    assert_eq!((last(), run(&["effort", "x"]).1.lines().next().unwrap()), (json!("xhigh"), "* default  xhigh"));
    // From here on other defaults are news, as before, and not passed off for what the thread has.
    wide["reasoning_effort"] = json!("low");
    home.write("routes/wide.json", &wide);
    assert!(run(&["effort", "x"]).1.starts_with("* default  xhigh, but low in the route file now\n"));
    assert!(reply(&[]).2.contains("has changed since this thread last used it"));
    // A fork is as pinned as the thread was.
    assert_eq!(reply(&["-m", "wide", "-e", "low"]).0, 0);
    assert_eq!(run(&["fork", "x"]).0, 0);
    assert!(run(&["effort", "x-2"]).1.contains("* low  pinned"));
    // The route does not take it any more: that is said, nothing is sent, and the pin comes off.
    wide["efforts"] = json!([]);
    wide.as_object_mut().unwrap().remove("reasoning_effort");
    home.write("routes/wide.json", &wide);
    let count = sent();
    assert!(run(&["effort", "x"]).1.contains("* low  pinned, and not among what this route takes"));
    assert!(reply(&[]).0 == 2 && sent() == count);
    assert_eq!(run(&["effort", "x", "default"]).0, 0);
    assert_eq!(run(&["effort", "x"]).1, "* default  not set\n");
}

#[test]
fn what_a_provider_did_otherwise_is_said_and_what_it_cannot_do_is_refused() {
    let tier = |t: &str| {
        let mut r = says("ok");
        r["service_tier"] = json!(t);
        r
    };
    let (url, seen) = serve(vec![tier("default"), tier("flex"), tier("priority"), says("ok")]);
    let home = Home::new(&url);
    let route = |more: Value| {
        let mut r = json!({"base_url": url, "model": "mock", "billing": "metered", "provider_only": ["acme"]});
        r.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        home.write("routes/mock.json", &r);
    };
    route(json!({"service_tier": "flex"}));
    let reply =
        |more: &[&str]| text(&home.skein(&[&["reply", "--accept-unknown-cost"], more, &["x", "hi"]].concat()).stderr);
    let err = text(&home.skein(&["ask", "-n", "x", "hi"]).stderr);
    assert!(err.contains(" · flex tier · "), "{err}");
    assert!(err.contains("the flex tier was asked for, and the provider reports default"), "{err}");
    let err = reply(&[]);
    assert!(!err.contains("reports") && seen.lock().unwrap()[1]["service_tier"] == "flex", "{err}");
    // Another tier has another price: the thread goes on with it only once he says so.
    route(json!({}));
    assert!(reply(&[]).contains("has changed since") && seen.lock().unwrap().len() == 2);
    let err = reply(&["-m", "mock"]);
    assert!(err.contains("no tier was asked for, and the provider reports priority"), "{err}");
    assert!(seen.lock().unwrap()[2].get("service_tier").is_none());
    // A provider that says nothing is not made to have said something.
    assert!(!reply(&[]).contains("reports"));

    for (more, why) in [
        (json!({"service_tier": "ultrafast"}), "must be default, flex or priority"),
        (json!({"service_tier": "flex", "provider_only": []}), "OpenRouter route"),
        (json!({"efforts": ["low"], "reasoning_effort": "high"}), "not among route.efforts"),
        (json!({"reasoning_effort": "high"}), "needs route.efforts"),
        (json!({"efforts": ["default"]}), "plain words"),
    ] {
        route(more);
        let o = home.skein(&["ask", "?"]);
        assert!(o.status.code() == Some(2) && text(&o.stderr).contains(why), "{o:?}");
    }
}

/// A paid route that is changed one setting at a time, and what a reply says then.
#[test]
fn what_was_chosen_what_is_known_and_what_happened_are_kept_apart() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let first = json!({"base_url": url, "model": "mock", "billing": "metered", "provider_only": ["acme/flex"],
        "context_tokens": 250_000, "prompt_cache": true,
        "request": {"provider": {"data_collection": "deny", "quantizations": ["fp8"]}, "verbosity": "low"},
        "price": {"input_usd": "1.00", "output_usd": "4", "checked_on": "2026-12-24"}});
    let write = |change: &dyn Fn(&mut Value)| {
        let mut r = first.clone();
        change(&mut r);
        home.write("routes/mock.json", &r);
    };
    let reply = |more: &[&str]| {
        let o = home.skein(&[&["reply", "--accept-unknown-cost"], more, &["x", "hi"]].concat());
        (o.status.code().unwrap(), text(&o.stderr))
    };
    write(&|_| {});
    assert!(home.skein(&["ask", "-n", "x", "one"]).status.success());
    // Sent as it stands in the file, beside what Skein vouches for.
    let body = seen.lock().unwrap()[0].clone();
    assert_eq!(
        body["provider"],
        json!({"only": ["acme/flex"], "allow_fallbacks": false, "require_parameters": true,
            "data_collection": "deny", "quantizations": ["fp8"]})
    );
    assert_eq!((&body["verbosity"], &body["cache_control"]["type"]), (&json!("low"), &json!("ephemeral")));

    // Known about it: goes on, and says so once if it costs something else.
    write(&|r| r["price"]["checked_on"] = json!("2026-12-25"));
    let (code, err) = reply(&[]);
    assert!(code == 0 && !err.contains("price has changed"), "looked up again, and the same: {err}");
    write(&|r| r["price"] = json!({"input_usd": "2", "output_usd": "4.00", "checked_on": "2026-12-25"}));
    let (code, err) = reply(&[]);
    let (before, _) = err.split_once("1 request").unwrap();
    assert!(
        code == 0 && before.contains("the price has changed since the last request here, from $1.00 in, $4 out"),
        "before it is paid for: {err}"
    );
    assert!(!reply(&[]).1.contains("price has changed"));
    // What happened stays as it was.
    let paid: Vec<String> = journal::read(&home.thread("x")).unwrap().0.records.iter().filter_map(asked_at).collect();
    assert_eq!(paid, ["1.00", "1.00", "2", "2"]);
    write(&|r| r["context_tokens"] = json!(100));
    let (code, err) = reply(&[]);
    assert!(code == 0 && err.contains("more than this model takes in"), "{err}");

    // Chosen: whatever changes the request is agreed to first.
    let count = seen.lock().unwrap().len();
    let changes: [&dyn Fn(&mut Value); 7] = [
        &|r| r["prompt_cache"] = json!(false),
        &|r| r["max_tokens"] = json!(100),
        &|r| r["disable_provider_cache"] = json!(true),
        &|r| r["request"]["provider"]["quantizations"] = json!(["fp4"]),
        &|r| r["request"]["verbosity"] = json!("high"),
        &|r| r["request"]["new_next_year"] = json!({"a": [1]}),
        &|r| r["provider_only"] = json!(["acme"]),
    ];
    for change in changes {
        write(change);
        let (code, err) = reply(&[]);
        assert!(code == 2 && err.contains("has changed since this thread last used it"), "{err}");
    }
    assert_eq!(seen.lock().unwrap().len(), count, "nothing was sent");
    write(&|r| r["request"]["verbosity"] = json!("high"));
    assert_eq!((reply(&["-m", "mock"]).0, reply(&[]).0), (0, 0));
    assert_eq!(seen.lock().unwrap().last().unwrap()["verbosity"], "high");
}

fn asked_at(r: &Record) -> Option<String> {
    match r {
        Record::Intent { effect: Effect::Model(m), .. } => Some(m.price.as_ref()?.input_usd.clone()),
        _ => None,
    }
}

#[test]
fn another_key_in_the_same_file_changes_nothing_and_no_key_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let (url, _) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let key = home.0.join("key");
    let save = |words: &str| {
        let _ = fs::remove_file(&key);
        fs::write(&key, words).unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    };
    save("sk-planted-one");
    home.write(
        "routes/mock.json",
        &json!({"base_url": url, "model": "mock", "billing": "metered", "credential_file": key}),
    );
    assert!(home.skein(&["ask", "-n", "x", "one"]).status.success());
    save("sk-planted-two");
    let o = home.skein(&["reply", "--accept-unknown-cost", "x", "two"]);
    assert!(o.status.success(), "{o:?}");
    let log = fs::read_to_string(home.thread("x").join(journal::FILE)).unwrap();
    assert!(!log.contains("planted"), "{log}");
}

#[test]
fn a_thread_from_before_settings_were_recorded_goes_on() {
    let (url, _) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let route = json!({"base_url": url, "model": "mock", "billing": "local", "max_tokens": 50});
    home.write("routes/mock.json", &route);
    assert!(home.skein(&["ask", "-n", "x", "one"]).status.success());
    // As an older version wrote it.
    let mut records = journal::read(&home.thread("x")).unwrap().0.records;
    for r in &mut records {
        if let Record::Terms(t) = r {
            assert!(t.route.settings.take().is_some());
        }
    }
    let raw = serde_json::to_string(&records).unwrap();
    assert!(!raw.contains("settings"), "{raw}");
    let old: Vec<Record> = serde_json::from_str(&raw).unwrap();
    let Some(Record::Terms(t)) = old.iter().find(|r| matches!(r, Record::Terms(_))) else { panic!() };
    let settle = || {
        let wish = skein::terms::Wish::default();
        skein::terms::Terms::next(Some(t), &home.config(), "look", wish, Path::new("/"))
    };
    let now = settle().unwrap().terms;
    assert_eq!(now.route.settings.unwrap()["max_tokens"], 50, "and from here on it is known");
}

#[test]
fn a_route_adds_to_a_request_and_replaces_nothing() {
    let load = |request: Value| {
        let route = json!({"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": "metered",
            "provider_only": ["acme"], "request": request});
        skein::config::SkeinConfig::parse_strict_json(&json!({"route": route}).to_string()).map(|_| ())
    };
    let good = json!({"response_format": {"type": "json_object"}, "seed": 9, "provider": {"sort": "price"}});
    assert_eq!(load(good), Ok(()));
    for (request, why) in [
        (json!({"model": "other"}), "is set by Skein"),
        (json!({"messages": []}), "is set by Skein"),
        (json!({"service_tier": "flex"}), "a field of its own"),
        (json!({"models": ["a", "b"]}), "another model answer"),
        (json!({"transforms": ["middle-out"]}), "could send something else"),
        (json!({"plugins": [{"id": "web"}]}), "do more than answer"),
        (json!({"tools": []}), "do more than answer"),
        (json!({"max_completion_tokens": 9}), "is set by Skein"),
        (json!({"fallbacks": ["b"]}), "another model answer"),
        (json!({"search_parameters": {}}), "do more than answer"),
        (json!({"token": "hf_secret"}), "held a key"),
        (json!({"provider": {"allow_fallbacks": true}}), "provider.allow_fallbacks is set by Skein"),
        (json!({"provider": {"order": ["b"]}}), "provider.order is set by Skein"),
        (json!({"provider": "b"}), "must be an object"),
        (json!({"api_key": "x"}), "held a key"),
        (json!({"provider": {"options": {"acme": {"note": "sk-abc"}}}}), "held a key"),
    ] {
        let e = load(request.clone()).unwrap_err();
        assert!(e.contains(why), "{request}: {e}");
    }
}

#[test]
fn a_price_names_a_day_and_belongs_to_a_paid_route() {
    let load = |billing: &str, price: Value| {
        let route = json!({"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": billing, "price": price});
        skein::config::SkeinConfig::parse_strict_json(&json!({"route": route}).to_string())
            .map(|c| c.route.price.unwrap().words())
    };
    let price = |day: &str| json!({"input_usd": "1", "output_usd": "2.50", "checked_on": day});
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as libc::time_t;
    let ago = |days: libc::time_t| unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::gmtime_r(&(now - days * 86_400), &mut t);
        format!("{}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday)
    };
    let words = |day: &str| load("metered", price(day)).unwrap();
    assert_eq!(words(&ago(29)), format!("$1 in, $2.50 out per million tokens, checked {}", ago(29)));
    assert!(words(&ago(32)).ends_with("may be out of date") && words("2024-02-29").ends_with("out of date"));
    for day in ["", "today", "2026-13-01", "2026-02-29", "2026-04-31", "2026-1-011", "2026/12/01"] {
        assert!(load("metered", price(day)).unwrap_err().contains("checked_on"), "{day}");
    }
    assert!(load("local", price("2026-12-24")).unwrap_err().contains("metered"));
    assert!(load("metered", json!({"input_usd": "-1", "output_usd": "1", "checked_on": "2026-12-24"})).is_err());
}

#[test]
fn a_full_context_is_announced_and_not_shortened_unasked() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    two_routes(&home, &url, "2026-12-24");
    let ask = |args: &[&str]| text(&home.skein(args).stderr);
    // 205 of 250, as the provider counted it.
    let err = ask(&["ask", "-n", "x", "-m", "dear", "hi"]);
    let warning = "When the context is full, requests fail. skein shorten makes room";
    assert!(err.contains("context 82% full: 205 of 250 tokens") && err.matches(warning).count() == 1, "{err}");
    // The words of the role are sent too, and belong to the first guess.
    home.write("roles/look.json", &json!({"routes": ["mock", "dear"], "system_prompt": "b".repeat(960)}));
    let err = ask(&["ask", "-n", "long", "-m", "dear", "hi"]);
    assert!(err.starts_with("  context 96% full: about 241 of 250 tokens"), "{err}");
    fs::remove_dir_all(home.thread("long")).unwrap();
    // Before the next one: what was counted, and what it will grow by at a guess.
    let err = ask(&["reply", "--accept-unknown-cost", "x", &"a".repeat(80)]);
    let (before, _) = err.split_once("effort high").unwrap();
    assert!(before.contains("context 90% full: 205 measured + about 20 of 250 tokens"), "{err}");
    assert_eq!(err.matches(warning).count(), 1, "{err}");
    assert_eq!(seen.lock().unwrap()[2]["messages"].as_array().unwrap().len(), 4, "all of it is sent");
    // For another model that count is only a guess, and without a limit nothing is claimed.
    home.skein(&["model", "x", "mock"]);
    let err = ask(&["reply", "x", "hi"]);
    assert!(err.contains("context 205 tokens, limit not in the route file") && !err.contains(warning), "{err}");
    let list: Value = serde_json::from_slice(&home.skein(&["list", "-j"]).stdout).unwrap();
    let t = &list["threads"][0];
    assert_eq!((&t["context_measured"], &t["context_estimated"]), (&json!(205), &json!(0)));
    home.skein(&["model", "x", "dear"]);
    let list: Value = serde_json::from_slice(&home.skein(&["list", "-j"]).stdout).unwrap();
    let t = &list["threads"][0];
    assert_eq!((&t["context_measured"], &t["context_estimated"]), (&Value::Null, &json!(205)));
}

/// A journal as it is stored, from records with the times they are given.
fn store(home: &Home, name: &str, records: &[Value]) {
    let (mut out, mut prev) = (String::new(), "0".repeat(64));
    for (i, r) in records.iter().enumerate() {
        let (seq, payload) = (i + 1, r.to_string());
        let sha = skein::durability::sha256_hex(format!("HJNL2|{seq}|{prev}|{payload}").as_bytes());
        out += &format!("HJNL2 {seq} {} {prev} {sha}\n{payload}\nEND {sha}\n", payload.len());
        prev = sha;
    }
    fs::create_dir_all(home.thread(name)).unwrap();
    fs::write(home.thread(name).join(journal::FILE), out).unwrap();
}

#[test]
fn what_was_used_is_added_up_by_day_and_model_and_kinds_are_kept_apart() {
    let home = Home::new("http://127.0.0.1:9/v1");
    let open =
        |n: u32| json!({"kind": "open", "thread": format!("{n:032x}"), "renderer": 1, "unix_ms": 1, "role": "look"});
    let sent = |at: Option<u64>, id: &str, api: &str, model: &str| {
        let mut r = json!({"kind": "intent", "id": id, "effect": {"effect": "model", "api": api, "base_url": "x",
            "params": {"model": model}, "request_sha256": "x", "reserved": 0}});
        at.into_iter().for_each(|at| r["at"] = json!(at));
        r
    };
    let got = |id: &str, status: &str, billing: Value| {
        json!({"kind": "receipt", "id": id, "duration_ms": 1, "outcome": {"outcome": "model", "status": status,
            "text": "", "tool_calls": [], "billing": billing, "raw": "", "error": null}})
    };
    let paid = |picos: u64| json!({"status": "settled", "cost_picos": picos});
    let unknown = || json!({"status": "unknown", "reason": "x"});
    // 2026-12-24 at 03:00 in Greenwich, when it is still the 23rd in New York.
    let night = Some(1_798_081_200_000);
    let day = Some(1_798_081_200_000 + 12 * 3_600_000);
    store(
        &home,
        "one",
        &[
            open(1),
            sent(night, "a", "chat", "big/model"),
            got("a", "completed", paid(1_500_000_000)),
            sent(day, "b", "chat", "big/model"),
            got("b", "completed", paid(20_000_000_000)),
            sent(day, "c", "chat", "big/model"),
            got("c", "failed", unknown()),
            sent(day, "d", "chat", "big/model"),
            got("d", "not_sent", json!({"status": "verified_zero", "reason": "not_sent"})),
        ],
    );
    // A copy that was made while `b` and `d` were on their way, and went on.
    store(
        &home,
        "one-2",
        &[
            open(2),
            sent(night, "a", "chat", "big/model"),
            got("a", "completed", paid(1_500_000_000)),
            sent(day, "b", "chat", "big/model"),
            sent(day, "d", "chat", "big/model"),
            sent(day, "e", "chat", "big/model"),
        ],
    );
    store(
        &home,
        "old",
        &[
            open(3),
            sent(None, "f", "responses", "plan-model"),
            got("f", "completed", json!({"status": "not_metered"})),
            sent(None, "g", "responses", "plan-model"),
            sent(day, "h", "chat", "here"),
            got("h", "completed", json!({"status": "verified_zero", "reason": "local"})),
            {
                // It broke off. Something on this computer may have passed it on to somebody who is paid.
                let mut r = sent(day, "i", "chat", "here");
                r["effect"]["billing"] = json!("local");
                r
            },
        ],
    );
    let cost = |zone: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        c.arg("cost").env("HOME", &home.0).env("TZ", zone).output().unwrap()
    };
    let o = cost("UTC");
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    assert_eq!(
        text(&o.stdout),
        "\
DAY         MODEL       THROUGH       SETTLED  UNKNOWN   PLAN
undated     plan-model  ChatGPT plan        -        -      2
2026-12-24  big/model   x             $0.0215        2      -
2026-12-24  here        x               $0.00        1      -
total                                 $0.0215        3      2
"
    );
    let o = text(&cost("America/New_York").stdout);
    assert!(
        o.contains("2026-12-23  big/model   x             $0.0015        -")
            && o.contains("2026-12-24  big/model   x               $0.02"),
        "{o}"
    );

    // What cannot be read is missing from the total, and that is said.
    let file = home.thread("old").join(journal::FILE);
    let whole = fs::read_to_string(&file).unwrap();
    fs::write(&file, whole.replacen("\"here\"", "\"hera\"", 1)).unwrap();
    let o = cost("UTC");
    assert!(o.status.code() == Some(1) && text(&o.stderr).contains("not all of old could be counted"), "{o:?}");
    assert!(text(&o.stdout).contains("$0.0215        2      2"), "{o:?}");
}

#[test]
fn a_thread_with_another_name_goes_on_and_one_that_is_put_away_comes_back() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let list = |args: &[&str]| -> Vec<String> {
        let o = text(&home.skein(&[&["list"], args].concat()).stdout);
        o.lines().map(|l| l.split(' ').next().unwrap().to_string()).collect()
    };
    for name in ["one", "two"] {
        assert!(home.skein(&["ask", "-n", name, "hi"]).status.success());
    }
    let o = home.skein(&["name", "one", "first"]);
    assert!(o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
    assert_eq!(list(&[]), ["first", "two"], "in the same place");
    let o = home.skein(&["reply", "first", "more"]);
    assert!(o.status.success(), "it is still the same thread, and no copy: {o:?}");
    assert_eq!(seen.lock().unwrap().last().unwrap()["messages"].as_array().unwrap().len(), 4);
    for (args, why) in [
        (["name", "first", "two"], "there is already a thread called two"),
        (["name", "first", "No Way"], "lower-case"),
        (["name", "one", "x"], "there is no thread"),
    ] {
        let o = home.skein(&args);
        assert!(o.status.code() == Some(2) && text(&o.stderr).contains(why), "{args:?}: {o:?}");
    }
    // Somebody works on it.
    let held = unlocked(|| Journal::open_for(&home.thread("first"), Some("look"))).unwrap();
    for args in [&["name", "first", "x"][..], &["model", "first", "mock"], &["put-away", "first"]] {
        let o = home.skein(args);
        assert!(args[0] == "model" || o.status.code() == Some(2), "{o:?}");
    }
    drop(held);
    assert_eq!(list(&["-a"]), ["first", "two"]);

    assert!(home.skein(&["put-away", "first"]).status.success());
    assert_eq!((list(&[]), list(&["-a"])), (vec!["two".to_string()], vec!["first".to_string(), "two".to_string()]));
    assert!(text(&home.skein(&["search", "more"]).stdout).starts_with("first: "));
    assert!(home.skein(&["name", "first", "third"]).status.success());
    assert_eq!(list(&[]), ["two"], "another name does not bring it back");
    assert!(home.skein(&["reply", "third", "again"]).status.success());
    assert_eq!(list(&[]), ["third", "two"], "but words do");
}

fn call(id: &str, api: Api, billing: Option<BillingOutcome>) -> Vec<Record> {
    let request = ModelRequest {
        api,
        base_url: "x".into(),
        billing: None,
        system: None,
        params: json!({}),
        request_sha256: "x".into(),
        price: None,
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
        failed.status.code() == Some(1)
            && err.contains("nothing was sent: https://skein-test.invalid cannot be reached: ")
            && !err.contains("billed"),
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
    let refused = format!("nothing was sent: no model answers at http://{closed}: Connection refused; try");
    let private = format!("nothing was sent: https://{plain} cannot be reached: ");
    for (url, why) in [(format!("http://{closed}/v1"), refused), (format!("https://{plain}/v1"), private)] {
        let home = Home::new(&url);
        home.write("routes/mock.json", &json!({"base_url": url, "model": "mock", "billing": "metered"}));
        let failed = home.skein(&["ask", "hello"]);
        assert!(text(&failed.stderr).contains(&why), "{failed:?}");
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

    for more in [&[][..], &["--prompt", "again"]] {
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
    Journal::fork(&old, &new, None).unwrap();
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

#[test]
fn a_first_run_is_told_what_to_do_and_config_does_it() {
    let home = Home::new("http://127.0.0.1:9/v1");
    fs::remove_dir_all(home.config()).unwrap();
    // As it is installed: only the file's place counts here.
    fs::create_dir_all(home.0.join(".local/bin")).unwrap();
    fs::write(home.0.join(".local/bin/claude"), "").unwrap();
    for words in [&["ask", "?"][..], &["model"], &["effort"]] {
        let o = home.skein(words);
        assert_eq!((o.status.code(), advice(&o)), (Some(2), vec!["config".to_string()]), "{o:?}");
    }
    let o = home.skein(&["config"]);
    let said = text(&o.stdout);
    assert_eq!(o.status.code(), Some(1), "nothing can be used yet: {said}");
    assert!(
        said.contains("edit, look, talk with sonnet, opus, haiku, fable: cannot be used")
            && said.contains("extra usage is off"),
        "{said}"
    );
    let plan = "edit, look, talk with sol, astra, terra, luna: cannot be used: sign in with: skein login chatgpt";
    assert!(said.contains(plan), "{said}");
    // Without a terminal nobody is asked, and a yes from a pipe is not his.
    let mut config = Command::new(env!("CARGO_BIN_EXE_skein"));
    config.arg("config").env("HOME", &home.0).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = config.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(b"y\ny\ny\n");
    let o = child.wait_with_output().unwrap();
    assert!(!o.status.success() && !text(&o.stdout).contains("[y/N]"), "{o:?}");

    // The day is his to fill in. After that it is ready, and nothing he wrote is replaced.
    let file = home.config().join("routes/sonnet.json");
    let mut route: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    route["credits_blocked_on"] = json!("2026-12-24");
    let installed = route["claude_code"].take();
    for (program, said) in [(json!("/nowhere/claude"), "Claude Code is not at /nowhere/claude"), (installed, "ready")] {
        route["claude_code"] = program;
        fs::write(&file, route.to_string()).unwrap();
        let o = home.skein(&["config"]);
        assert!(text(&o.stdout).contains(said), "{o:?}");
    }
    let o = home.skein(&["config"]);
    let said = text(&o.stdout);
    assert!(
        o.status.success() && said.contains("edit, look, talk with sonnet: ready") && !said.contains("new:"),
        "{said}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), route.to_string());

    // Whoever has settings gets the new route, and is told which line is his to write.
    fs::remove_file(&file).unwrap();
    for role in ["roles/talk.json", "roles/edit.json"] {
        fs::remove_file(home.config().join(role)).unwrap();
    }
    home.write("routes/mine.json", &json!({"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": "local"}));
    home.write("roles/look.json", &json!({"routes": ["mine"]}));
    let said = text(&home.skein(&["config"]).stdout);
    assert!(said.contains("edit, look with mine: ready") && said.contains("no role may use astra"), "{said}");
    assert!(said.contains("also on your Claude plan: sonnet; try: skein add sonnet"), "{said}");
    // A Claude route by another name is the one the first role gets.
    fs::remove_dir_all(home.config()).unwrap();
    route["claude_code"] = json!(home.0.join(".local/bin/claude"));
    fs::create_dir_all(home.config().join("routes")).unwrap();
    home.write("routes/opus.json", &route);
    let said = text(&home.skein(&["config"]).stdout);
    assert!(said.contains("look, talk with opus: ready") && !said.contains("sonnet.json"), "{said}");
    let o = home.skein(&["login", "gemini"]);
    assert_eq!(o.status.code(), Some(2), "{o:?}");

    // A key is saved for him alone, and is not repeated on the screen. It can be the first thing he does.
    fs::remove_dir_all(home.config()).unwrap();
    let mut login = Command::new(env!("CARGO_BIN_EXE_skein"));
    login.args(["login", "openrouter"]).env("HOME", &home.0).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut login = login.spawn().unwrap();
    login.stdin.take().unwrap().write_all(b"sk-or-planted\n").unwrap();
    let said = text(&login.wait_with_output().unwrap().stdout);
    let file = home.config().join("openrouter.key");
    assert!(said.contains("saved in ~/.config/skein/openrouter.key") && !said.contains("planted"), "{said}");
    assert_eq!(skein::credential::read_key(file.to_str().unwrap()).unwrap(), "sk-or-planted");
    // The route for it names one provider, and is paid by use. A plan would come first, and there is none.
    assert!(said.contains("look, talk with openrouter: ready, and paid per request"), "{said}");
    let route: Value =
        serde_json::from_slice(&fs::read(home.config().join("routes/openrouter.json")).unwrap()).unwrap();
    assert_eq!((&route["billing"], &route["provider_only"]), (&json!("metered"), &json!(["anthropic"])));
    let said = text(&home.skein(&["model"]).stdout);
    assert!(said.contains("anthropic at openrouter.ai · paid per request"), "{said}");
    assert!(said.contains("$2.00 in, $2.50 in for the cache, $0.10 cached") && said.contains("2026-12-25"), "{said}");
    assert!(!text(&home.skein(&["config"]).stdout).contains("new:"), "nothing is written twice");
    // One of his own is used under its own name, and none is written beside it.
    fs::remove_dir_all(home.config().join("roles")).unwrap();
    fs::rename(home.config().join("routes/openrouter.json"), home.config().join("routes/opus.json")).unwrap();
    let said = text(&home.skein(&["config"]).stdout);
    assert!(said.contains("look, talk with opus: ready") && !said.contains("openrouter.json"), "{said}");
}

#[test]
fn a_role_without_files_gets_no_tool_and_is_chosen_by_name() {
    let (url, seen) = serve(vec![says("ok")]);
    let home = Home::new(&url);
    let run = |args: &[&str]| {
        let o = home.skein(args);
        (o.status.code().unwrap(), text(&o.stdout), text(&o.stderr))
    };
    home.write("roles/look.json", &json!({"routes": ["mock"], "system_prompt": "Look.", "view": {"read": ["."]}}));
    home.write("roles/talk.json", &json!({"routes": ["other", "mock"], "system_prompt": "Talk."}));
    home.write("roles/torn.json", &json!({"routes": ["mock"], "tools": {}}));
    let all = run(&["role"]).1;
    assert!(all.starts_with("look      can read this folder · mock · Look.\ntalk      sees no files · other, mock · Talk.\ntorn      cannot be used: "), "{all}");
    // The routes are those of the role.
    assert!(run(&["model"]).1.starts_with("* mock"));
    assert!(run(&["model", "-r", "talk"]).1.starts_with("  other  cannot be used: "));
    let (code, _, err) = run(&["ask", "-r", "talk", "-m", "mock", "-n", "x", "hi"]);
    assert!(code == 0 && err.contains("talk · ") && err.contains("sees no files"), "{err}");
    let sent = seen.lock().unwrap().last().unwrap().clone();
    assert!(sent.get("tools").is_none() && sent["messages"][0]["content"] == "Talk.", "{sent}");
    assert!(run(&["model", "-r", "look", "x"]).2.contains("a thread keeps its role"));
}
