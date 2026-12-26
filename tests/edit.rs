//! Commands that change files: what the system lets them, what is on record, and the way back.
#![cfg(target_os = "macos")]

use serde_json::{json, Value};
use skein::config::ViewConfig;
use skein::exec::{End, View};
use skein::journal::{self, Effect, Outcome, Record};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct Home(PathBuf);
impl Home {
    fn new(url: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-edit-{}-{n}", std::process::id()));
        fs::create_dir_all(p.join("work")).unwrap();
        let home = Self(p.canonicalize().unwrap());
        for folder in ["routes", "roles"] {
            fs::create_dir_all(home.0.join(".config/skein").join(folder)).unwrap();
        }
        let role = json!({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}}).to_string();
        fs::write(home.0.join(".config/skein/roles/edit.json"), role).unwrap();
        home.route(url);
        home
    }
    fn route(&self, url: &str) {
        let route = json!({"base_url": url, "model": "mock", "billing": "local"}).to_string();
        fs::write(self.0.join(".config/skein/routes/mock.json"), route).unwrap();
    }
    fn work(&self, file: &str) -> PathBuf {
        self.0.join("work").join(file)
    }
    fn put(&self, file: &str, text: &str) {
        fs::create_dir_all(self.work(file).parent().unwrap()).unwrap();
        fs::write(self.work(file), text).unwrap();
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.work(file)).unwrap_or_else(|_| "gone".into())
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        c.args(args).env("HOME", &self.0).current_dir(self.0.join("work")).stdin(Stdio::null());
        c
    }
    fn skein(&self, args: &[&str]) -> (i32, String, String) {
        let Output { status, stdout, stderr } = self.command(args).output().unwrap();
        (status.code().unwrap(), String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap())
    }
    fn git(&self) {
        let done = Command::new("git").args(["init", "-q"]).current_dir(self.0.join("work")).status().unwrap();
        assert!(done.success());
    }
    fn view(&self) -> View {
        let work = self.0.join("work");
        let cfg: ViewConfig = serde_json::from_value(json!({"read": [work], "write": [work]})).unwrap();
        View::open(&cfg, None).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn runs(command: &str) -> Value {
    json!({"model": "mock", "choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "content": null,
        "tool_calls": [{"id": "c", "type": "function", "function": {"name": "exec",
            "arguments": json!({"command": command}).to_string()}}]}}], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
}

fn says(text: &str) -> Value {
    json!({"model": "mock", "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": text}}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
}

/// A model on this machine that gives these answers in turn.
fn serve(replies: Vec<Value>) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_and(replies, |_| ())
}

/// `first`: what happens before the n-th answer.
fn serve_and(replies: Vec<Value>, first: impl Fn(usize) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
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
                let length = |l: &str| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok();
                if body.len() >= head.lines().find_map(length).unwrap_or(0usize) {
                    break body.to_string();
                }
            };
            let mut log = log.lock().unwrap();
            first(log.len());
            let reply = replies.get(log.len()).or(replies.last()).unwrap().to_string();
            log.push(body);
            let code = replies.get(log.len() - 1).and_then(|r| r["refuse"].as_u64()).unwrap_or(200);
            let head = "X\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length:";
            let _ = write!(s, "HTTP/1.1 {code} {head} {}\r\n\r\n{reply}", reply.len());
        }
    });
    (url, seen)
}

#[test]
fn a_command_changes_the_files_of_the_folder_and_nothing_else() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.git();
    home.put("a.txt", "one\n");
    home.put(".env", "SECRET=1\n");
    home.put(".docker/config.json", "{}");
    home.put(".cargo/credentials.toml", "TOKEN");
    home.put(".vscode/tasks.json", "{}");
    home.put("inner/.git/hooks/x", "");
    home.put("r2/keep", "");
    fs::write(home.0.join("outside.txt"), "mine\n").unwrap();
    let view = home.view();
    let ends = |command: &str| view.run(command, Duration::from_secs(20), || false).unwrap().end;
    for works in [
        "echo two >> a.txt",
        "mkdir d && echo x > d/b.txt && mv d/b.txt d/c.txt",
        "printf -- '--- a/a.txt\\n+++ b/a.txt\\n@@ -1,2 +1,2 @@\\n-one\\n+1\\n two\\n' | git apply",
        "perl -pi -e 's/two/2/' a.txt && grep -q '^2$' a.txt",
        "chmod +x a.txt && rm d/c.txt",
        "git status --short",
    ] {
        assert_eq!(ends(works), End::Exited(0), "{works}");
    }
    for refused in [
        "echo x >> .git/config",
        "echo x > .git/hooks/pre-commit",
        "echo x > .GIT/hooks/pre-commit",
        "mv .git other",
        "mkdir -p sub/.git",
        "mkdir q && mv q sub.git && mv sub.git .git/q",
        "echo x > inner/.git/hooks/x",
        "ln .git/config c",
        "ln -s .git/config l && echo x >> l",
        "echo x > ../outside.txt",
        "ln -s ../outside.txt o && echo x > o",
        "ln ../outside.txt h",
        "echo x >> .env",
        "mv .env e",
        "mv .docker dkr",
        "mv .cargo c",
        "echo x > .vscode/tasks.json",
        "mkdir .claude",
        "mkdir .skein",
        "echo x > .mcp.json",
        "chflags uchg a.txt",
        // Made elsewhere, or under another name, and put in its place.
        "git init -q $TMPDIR/n && mv $TMPDIR/n lib",
        "mkdir -p $TMPDIR/v/.vscode",
        "mkdir r && echo 'ref: refs/heads/main' > r/HEAD",
        "mkdir r2 && echo x > r2/h && mv r2/h r2/head",
        "mkdir bare.git",
        "cp -c a.txt HEAD",
        "cp -cR d inner/.git/d",
        "mkdir .githooks",
        "mkdir .cursor",
        "mv \"$PWD\" $TMPDIR/all",
        "curl -s http://127.0.0.1:9/",
    ] {
        assert_ne!(ends(refused), End::Exited(0), "{refused}");
    }
    assert_eq!(fs::read_to_string(home.0.join("outside.txt")).unwrap(), "mine\n");
    // The system does not say that it leaves this out.
    ends("chmod u+s a.txt");
    assert_eq!(fs::metadata(home.work("a.txt")).unwrap().permissions().mode() & 0o7000, 0);
    // Without the word for it, nothing can be changed.
    let cfg: ViewConfig = serde_json::from_value(json!({"read": [home.0.join("work")]})).unwrap();
    let view = View::open(&cfg, None).unwrap();
    assert_ne!(view.run("echo x >> a.txt", Duration::from_secs(20), || false).unwrap().end, End::Exited(0));
}

#[test]
fn a_folder_with_keys_in_it_is_never_to_be_changed() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.put("deep/key.txt", "sk");
    let work = home.0.join("work");
    let open = |read: Value, write: Value, key: Option<&str>| {
        let cfg: ViewConfig = serde_json::from_value(json!({"read": read, "write": write})).unwrap();
        View::open(&cfg, key).map(|_| ())
    };
    let key = home.work("deep/key.txt");
    assert!(open(json!([work]), json!([work]), key.to_str()).unwrap_err().contains("which no command may touch"));
    assert!(open(json!([work]), json!([home.0]), None).unwrap_err().contains("not a folder in one that view.read"));
    assert_eq!(open(json!([work]), json!([work.join("deep")]), None), Ok(()));
}

#[test]
fn what_a_turn_changed_is_shown_and_taken_back_turn_by_turn() {
    for with_git in [true, false] {
        let (url, seen) = serve(vec![
            runs("printf 'one\\nTWO\\n' > a.txt"),
            runs("mkdir -p new && echo b > new/b.txt; rm gone.txt; chmod +x run.sh; ln -sfn a.txt link; echo x > build.o"),
            says("done"),
            runs("echo again > new/b.txt; echo three >> a.txt"),
            says("more"),
            says("I see"),
        ]);
        let home = Home::new(&url);
        if with_git {
            home.git();
            home.put(".gitignore", "*.o\n");
        }
        home.put("a.txt", "one\ntwo\n");
        home.put("gone.txt", "still\n");
        home.put("run.sh", "true\n");
        std::os::unix::fs::symlink("gone.txt", home.work("link")).unwrap();
        fs::set_permissions(home.work("run.sh"), fs::Permissions::from_mode(0o640)).unwrap();
        let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "change it"]);
        assert_eq!(code, 0, "{err}");
        assert!(err.contains("can change"), "{err}");
        assert!(err.contains("changed a.txt +1 -1") && err.contains("new new/b.txt +1"), "{err}");
        assert!(err.contains("gone gone.txt -1") && err.contains("changed run.sh"), "{err}");
        // What git ignores is named, and not followed.
        assert_eq!(err.contains("made, and not followed: build.o"), with_git, "{err}");
        assert_eq!(err.contains("new build.o"), !with_git, "{err}");

        // The patch does again what was done.
        let (_, patch, about) = home.skein(&["diff", "x"]);
        assert!(about.contains("for “change it”") && about.contains("in place: undo takes all of it back"), "{about}");
        assert!(patch.contains("--- a/a.txt\n+++ b/a.txt\n") && patch.contains("\n-two\n+TWO\n"), "{patch}");
        assert!(patch.contains("--- /dev/null\n+++ b/new/b.txt\n"), "{patch}");
        assert_eq!(home.skein(&["reply", "x", "and more"]).0, 0);
        assert_eq!(home.read("a.txt"), "one\nTWO\nthree\n");

        // If he has changed one of them since, none is touched.
        home.put("new/b.txt", "his own\n");
        let (code, out, err) = home.skein(&["undo", "x"]);
        assert!(code == 1 && out.is_empty() && err.contains("new/b.txt was changed since"), "{err}");
        assert!(home.skein(&["diff", "x"]).2.contains("undo will not touch any of it: new/b.txt"));
        assert_eq!(home.read("a.txt"), "one\nTWO\nthree\n");
        home.put("new/b.txt", "again\n");

        let (code, out, err) = home.skein(&["undo", "x"]);
        assert!(code == 0 && out.contains("restored a.txt"), "{out}{err}");
        assert_eq!((home.read("a.txt"), home.read("new/b.txt")), ("one\nTWO\n".into(), "b\n".into()));
        let (code, _, err) = home.skein(&["undo", "x"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!((home.read("a.txt"), home.read("new/b.txt")), ("one\ntwo\n".into(), "gone".into()));
        assert_eq!(home.read("gone.txt"), "still\n");
        assert_eq!(fs::read_link(home.work("link")).unwrap(), PathBuf::from("gone.txt"));
        assert_eq!(fs::metadata(home.work("run.sh")).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(home.skein(&["undo", "x"]).2.contains("no change of this thread is left"));
        // It can still be looked at, and says how it stands by the files themselves.
        assert!(home.skein(&["diff", "x"]).2.contains("undone: the files are as they were before"));

        // The model is told, and a copy of the thread can still show what there was.
        assert_eq!(home.skein(&["reply", "x", "what now?"]).0, 0);
        let sent = seen.lock().unwrap().last().unwrap().clone();
        assert!(sent.contains("what you changed for \\\"change it\\\" was undone"), "{sent}");
        assert_eq!(home.skein(&["fork", "x"]).0, 0);
    }
}

#[test]
fn what_he_had_not_committed_is_what_comes_back() {
    let (url, _) = serve(vec![runs("echo model >> a.txt; rm b.txt"), says("done")]);
    let home = Home::new(&url);
    home.git();
    home.put("a.txt", "committed\n");
    home.put("b.txt", "committed\n");
    let git = |args: &[&str]| {
        let id = ["-c", "user.name=x", "-c", "user.email=x@example.com"];
        assert!(Command::new("git").args(id).args(args).current_dir(home.0.join("work")).status().unwrap().success());
    };
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    home.put("a.txt", "committed\nand not\n");
    home.put("b.txt", "not committed\n");
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
    assert_eq!((home.read("a.txt"), home.read("b.txt")), ("committed\nand not\nmodel\n".into(), "gone".into()));
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!((home.read("a.txt"), home.read("b.txt")), ("committed\nand not\n".into(), "not committed\n".into()));
}

#[test]
fn what_he_changed_between_two_commands_is_not_undone_with_them() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.put("a.txt", "0\n");
    let place = home.work("a.txt");
    let (url, _) =
        serve_and(vec![runs("echo 1 >> a.txt; echo 1 > b.txt"), runs("echo 2 >> a.txt"), says("done")], move |n| {
            if n == 1 {
                fs::write(&place, "0\n1\nmine\n").unwrap();
            }
        });
    home.route(&url);
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 1 && err.contains("nothing was undone: a.txt was also changed by someone else"), "{err}");
    assert_eq!((home.read("a.txt"), home.read("b.txt")), ("0\n1\nmine\n2\n".into(), "1\n".into()));
    assert!(home.skein(&["diff", "x"]).2.contains("a.txt was also changed by someone else"));
    // Once he has put them back himself, it counts as undone.
    home.put("a.txt", "0\n");
    fs::remove_file(home.work("b.txt")).unwrap();
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
}

#[test]
fn two_threads_in_one_folder_take_turns() {
    let (one, _) = serve(vec![runs("echo 1 > a.txt; sleep 2; echo 1 >> a.txt"), says("done")]);
    let (two, _) = serve(vec![runs("echo 2 > b.txt"), says("done")]);
    let home = Home::new(&one);
    home.put("b.txt", "0\n");
    let ask = |name: &str| {
        let mut work = home.command(&["ask", "-r", "edit", "-n", name, "go"]);
        work.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    };
    let mut first = ask("x");
    let began = Instant::now();
    while home.read("a.txt") != "1\n" {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(5));
    }
    home.route(&two);
    let mut second = ask("y");
    thread::sleep(Duration::from_millis(700));
    assert_eq!(home.read("b.txt"), "0\n", "it waits for the first one");
    assert!(first.wait().unwrap().success() && second.wait().unwrap().success());
    assert_eq!(home.read("b.txt"), "2\n");
    let (code, out, err) = home.skein(&["undo", "x"]);
    assert_eq!((code, out.as_str()), (0, "removed a.txt\n"), "{err}");
    assert_eq!(home.read("b.txt"), "2\n");
    assert_eq!(home.skein(&["undo", "y"]).1, "restored b.txt\n");
}

#[test]
fn a_part_that_could_not_be_undone_is_named_and_done_the_next_time() {
    let (url, _) = serve(vec![runs("for f in a.txt d/b.txt e.txt; do echo 1 > $f; done"), says("done")]);
    let home = Home::new(&url);
    for file in ["a.txt", "d/b.txt", "e.txt"] {
        home.put(file, "0\n");
    }
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
    let lock = |mode| fs::set_permissions(home.work("d"), fs::Permissions::from_mode(mode)).unwrap();
    lock(0o500);
    let (code, out, err) = home.skein(&["undo", "x"]);
    lock(0o700);
    assert!(code == 1 && out.is_empty(), "{out}");
    assert!(err.contains("only a part was undone. d/b.txt: "), "{err}");
    assert!(err.contains("As before: a.txt. Not yet: d/b.txt, e.txt."), "{err}");
    assert_eq!(
        (home.read("a.txt"), home.read("d/b.txt"), home.read("e.txt")),
        ("0\n".into(), "1\n".into(), "1\n".into())
    );
    assert!(home.skein(&["diff", "x"]).2.contains("in place, except what is as it was before already: a.txt"));
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!(
        (home.read("a.txt"), home.read("d/b.txt"), home.read("e.txt")),
        ("0\n".into(), "0\n".into(), "0\n".into())
    );
}

#[test]
fn a_folder_in_the_place_of_a_file_is_named() {
    let (url, _) = serve(vec![runs("rm a; mkdir a; echo 1 > a/b"), says("done")]);
    let home = Home::new(&url);
    home.put("a", "0\n");
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 1 && err.contains("nothing was undone: a is a folder now"), "{err}");
    fs::remove_dir_all(home.work("a")).unwrap();
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!(home.read("a"), "0\n");
}

#[test]
fn what_is_hidden_from_git_is_not_hidden_from_him_and_a_secret_is_not_kept() {
    let (url, _) = serve(vec![
        runs("printf '*\\n' > .gitignore; echo 1 > Makefile; mv conf conf2; mv lib $TMPDIR/"),
        says("done"),
    ]);
    let home = Home::new(&url);
    home.git();
    home.put("conf/.env", "TOKEN=verysecret\n");
    home.put("conf/a.txt", "0\n");
    home.put("lib/.git/config", "[core]\n");
    let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(code == 0 && err.contains("new .gitignore +1") && err.contains("gone conf/a.txt"), "{err}");
    assert!(!err.contains(".env"), "{err}");
    let kept = Command::new("grep").args(["-rl", "verysecret"]).arg(home.0.join(".local")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&kept.stdout), "");
    // His repository was not deleted with the temporary folder.
    let at = err.split("moved a repository or a secret away. It is in ").nth(1).expect(&err).lines().next().unwrap();
    assert_eq!(fs::read_to_string(PathBuf::from(at).join("lib/.git/config")).unwrap(), "[core]\n");
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 1 && err.contains(at), "{err}");
    fs::remove_dir_all(at).unwrap();
}

#[test]
fn thousands_of_files_take_seconds() {
    let (url, _) = serve(vec![runs("for i in $(seq 8000); do echo $i > f$i; done"), says("done")]);
    let home = Home::new(&url);
    home.git();
    let began = Instant::now();
    let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(code == 0 && err.contains("and 7980 files more"), "{err}");
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!(home.read("f8000"), "gone");
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
}

#[test]
fn another_file_he_saves_between_two_commands_stays_his() {
    let home = Home::new("http://127.0.0.1:9/v1");
    home.put("his.txt", "before\n");
    let place = home.work("his.txt");
    let (url, _) = serve_and(vec![runs("echo 1 > a.txt"), runs("echo 2 >> a.txt"), says("done")], move |n| {
        if n == 1 {
            fs::write(&place, "after\n").unwrap();
        }
    });
    home.route(&url);
    let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(code == 0 && !err.contains("his.txt"), "{err}");
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!((home.read("a.txt"), home.read("his.txt")), ("gone".into(), "after\n".into()));
}

#[test]
fn after_a_kill_what_he_did_since_is_not_taken_for_the_commands_work() {
    let (url, _) = serve(vec![runs("echo broken > a.txt; echo x > b.txt; sleep 30"), says("never")]);
    let home = Home::new(&url);
    home.put("a.txt", "whole\n");
    home.put("his.txt", "before\n");
    let mut work = home.command(&["ask", "-r", "edit", "-n", "x", "go"]);
    let mut work = work.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while home.read("b.txt") != "x\n" {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    // Whoever works on it, by the lock it holds.
    let live = home.0.join(".local/state/skein/threads/edit/x/live");
    let worker = skein::durability::holder(&live).unwrap().unwrap();
    assert_eq!(unsafe { libc::kill(worker, libc::SIGKILL) }, 0);
    let _ = work.wait();
    home.put("his.txt", "his\n");
    let began = Instant::now();
    let patch = loop {
        let (code, out, err) = home.skein(&["diff", "x"]);
        if code == 0 {
            assert!(err.contains("Skein was killed while a command ran"), "{err}");
            break out;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "{err}");
        thread::sleep(Duration::from_millis(50));
    };
    assert!(patch.contains("+++ b/a.txt") && patch.contains("+++ b/b.txt"), "{patch}");
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 1 && err.contains("nothing was undone: Skein was killed while a command ran"), "{err}");
    assert_eq!((home.read("a.txt"), home.read("his.txt")), ("broken\n".into(), "his\n".into()));
    assert!(!home.0.join(".local/state/skein/threads/edit/x/before").exists());
}

#[test]
fn a_file_that_only_changes_the_case_of_its_name_comes_back() {
    for with_git in [true, false] {
        let (url, _) = serve(vec![runs("mv readme.md README.md"), says("done")]);
        let home = Home::new(&url);
        if with_git {
            home.git();
        }
        home.put("readme.md", "his\n");
        assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
        let names = || {
            let all = fs::read_dir(home.0.join("work")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
            all.filter(|n| n != ".git").collect::<Vec<_>>()
        };
        assert_eq!(names(), ["README.md"]);
        let (code, _, err) = home.skein(&["undo", "x"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!((names(), home.read("readme.md")), (vec!["readme.md".to_string()], "his\n".to_string()));
    }
}

#[test]
fn a_file_that_git_spells_differently_is_one_file() {
    let (url, _) = serve(vec![runs("echo x >> foo.txt"), says("done")]);
    let home = Home::new(&url);
    home.git();
    home.put("Foo.txt", "his\n");
    let add = Command::new("git").args(["add", "."]).current_dir(home.0.join("work")).status().unwrap();
    assert!(add.success());
    fs::rename(home.work("Foo.txt"), home.work("foo.txt")).unwrap();
    let (_, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert_eq!(err.to_lowercase().matches("foo.txt +1").count(), 1, "{err}");
    let (code, out, err) = home.skein(&["undo", "x"]);
    assert_eq!((code, out.as_str()), (0, "restored foo.txt\n"), "{err}");
    assert_eq!(home.read("foo.txt"), "his\n");
}

#[test]
fn a_repository_moved_away_and_locked_is_not_deleted() {
    let (url, _) = serve(vec![runs("mv lib $TMPDIR/p; chmod 000 $TMPDIR/p"), says("done")]);
    let home = Home::new(&url);
    home.put("lib/.git/config", "[core]\n");
    let (_, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    let at = err.split("moved a repository or a secret away. It is in ").nth(1).expect(&err).lines().next().unwrap();
    let kept = PathBuf::from(at).join("p");
    fs::set_permissions(&kept, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fs::read_to_string(kept.join(".git/config")).unwrap(), "[core]\n");
    fs::remove_dir_all(at).unwrap();
}

#[test]
fn a_command_that_changed_nothing_when_skein_was_killed_does_not_stop_undo() {
    let (url, _) = serve(vec![runs("echo 1 > a.txt"), says("done"), runs("sleep 30.71"), says("never")]);
    let home = Home::new(&url);
    home.put("a.txt", "0\n");
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "go"]).0, 0);
    let mut work = home.command(&["reply", "x", "look"]);
    let mut work = work.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while !Command::new("pgrep").args(["-f", "^sleep 30.71"]).output().unwrap().status.success() {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(50));
    }
    let live = home.0.join(".local/state/skein/threads/edit/x/live");
    let worker = skein::durability::holder(&live).unwrap().unwrap();
    assert_eq!(unsafe { libc::kill(worker, libc::SIGKILL) }, 0);
    let _ = work.wait();
    let began = Instant::now();
    while home.read("a.txt") != "0\n" {
        assert!(began.elapsed() < Duration::from_secs(10), "{:?}", home.skein(&["undo", "x"]));
        home.skein(&["undo", "x"]);
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn what_git_ignores_is_named_and_a_folder_named_like_a_key_is_closed() {
    let (url, _) = serve(vec![
        runs("mkdir evil; echo '*' > evil/.gitignore; echo x > evil/Makefile; echo 1 > a.txt; echo 1 > talk.key/a"),
        says("done"),
    ]);
    let home = Home::new(&url);
    home.git();
    home.put("talk.key/a", "his\n");
    let (_, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(err.contains("new evil/.gitignore +1") && err.contains("new a.txt +1"), "{err}");
    assert!(err.contains("made, and not followed: evil\n"), "{err}");
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 0 && err.contains("not followed, so undo leaves it: evil"), "{err}");
    assert_eq!((home.read("a.txt"), home.read("evil/Makefile")), ("gone".into(), "x\n".into()));
    assert_eq!(home.read("talk.key/a"), "his\n");
}

#[test]
fn a_thread_in_a_folder_below_takes_turns_too() {
    let (one, _) = serve(vec![runs("echo 1 > a.txt; sleep 2; echo 1 >> a.txt"), says("done")]);
    let (two, _) = serve(vec![runs("echo 2 > b.txt"), says("done")]);
    let home = Home::new(&one);
    home.put("sub/b.txt", "0\n");
    let mut first = home.command(&["ask", "-r", "edit", "-n", "x", "go"]);
    let mut first = first.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while home.read("a.txt") != "1\n" {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(5));
    }
    home.route(&two);
    let mut second = home.command(&["ask", "-r", "edit", "-n", "y", "go"]);
    assert!(second.current_dir(home.0.join("work/sub")).output().unwrap().status.success());
    assert!(first.wait().unwrap().success());
    assert_eq!(home.skein(&["undo", "x"]).1, "removed a.txt\n");
    assert_eq!(home.read("sub/b.txt"), "2\n");
}

#[test]
fn waiting_for_another_thread_ends_with_the_time_for_a_turn() {
    let (url, _) = serve(vec![runs("echo 1 > a.txt"), says("done")]);
    let home = Home::new(&url);
    let role = json!({"routes": ["mock"], "view": {"read": ["."], "write": ["."]}, "limits": {"max_wall_seconds": 2}});
    fs::write(home.0.join(".config/skein/roles/edit.json"), role.to_string()).unwrap();
    let _held = skein::durability::ExclusiveLock::try_folder(&home.0.join("work"), true).unwrap().unwrap();
    let began = Instant::now();
    home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(began.elapsed() < Duration::from_secs(8), "{:?}", began.elapsed());
    assert_eq!(home.read("a.txt"), "gone");
}

#[test]
fn without_git_a_folder_that_can_be_made_again_is_only_named() {
    let (url, _) = serve(vec![
        runs("mkdir -p out/deep; touch out/CACHEDIR.TAG; echo 1 > out/deep/a; echo 1 > b.txt; echo 2 > old/a.txt"),
        says("done"),
    ]);
    let home = Home::new(&url);
    home.put("old/a.txt", "1\n");
    let (_, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert!(err.contains("new b.txt +1") && err.contains("changed old/a.txt"), "{err}");
    assert!(err.contains("made, and not followed: out\n") && !err.contains("new out"), "{err}");
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!((home.read("old/a.txt"), home.read("out/deep/a")), ("1\n".into(), "1\n".into()));
}

#[test]
fn a_project_is_built_with_what_the_role_lets_it_read() {
    let (url, _) = serve(vec![
        runs("sed -i '' 's/old/new/' src/main.rs; cargo test 2>&1 | grep 'test result: ok. 1 passed' && cargo build -q && cp target/debug/one $TMPDIR/ && our-tool && make --version"),
        runs("echo $CARGO_HOME; ls $CARGO_HOME/registry; cat $CARGO_HOME/credentials.toml"),
        says("built"),
    ]);
    let home = Home::new(&url);
    for (file, text) in [("registry/marker", ""), ("credentials.toml", "TOKEN")] {
        fs::create_dir_all(home.0.join(".cargo/registry")).unwrap();
        fs::write(home.0.join(".cargo").join(file), text).unwrap();
    }
    let tools = home.0.join("tools/bin");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("our-tool"), "#!/bin/sh\necho it was found\n").unwrap();
    fs::set_permissions(tools.join("our-tool"), fs::Permissions::from_mode(0o755)).unwrap();
    let read = json!([".", home.0.join(".cargo/registry"), home.0.join("tools")]);
    let role = json!({"routes": ["mock"], "view": {"read": read, "write": ["."], "timeout_seconds": 300}});
    fs::write(home.0.join(".config/skein/roles/edit.json"), role.to_string()).unwrap();
    home.git();
    home.put(".gitignore", "target\n");
    home.put("Cargo.toml", "[package]\nname = \"one\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    home.put("src/main.rs", "fn main() {\n    println!(\"old\");\n}\n#[test]\nfn works() {}\n");
    let path = format!("{}:/usr/bin:/bin", tools.display());
    let out = home.command(&["ask", "-r", "edit", "-n", "x", "go"]).env("PATH", path).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let shown = home.skein(&["show", "-j", "x"]).1;
    assert!(shown.contains("test result: ok. 1 passed") && shown.contains("it was found"), "{shown}");
    assert!(shown.contains("GNU Make"), "{shown}");
    assert!(shown.contains("marker") && !shown.contains("TOKEN"), "{shown}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("made, and not followed: target") && err.contains("new Cargo.lock"), "{err}");

    // What he builds after undo is the program from before, though what was built since is still there.
    let build = || {
        let mut cargo = Command::new("cargo");
        cargo.args(["run", "-q", "--offline"]).current_dir(home.0.join("work"));
        String::from_utf8(cargo.output().unwrap().stdout).unwrap()
    };
    assert_eq!(build(), "new\n");
    assert_eq!(home.skein(&["undo", "x"]).0, 0);
    assert_eq!(build(), "old\n");
}

#[test]
fn what_only_becomes_visible_is_not_taken_for_new() {
    for with_git in [true, false] {
        let command = if with_git { "echo '*.o' > .gitignore" } else { "rm out/CACHEDIR.TAG" };
        let (url, _) = serve(vec![runs(command), runs("echo 1 > a.txt"), says("done")]);
        let home = Home::new(&url);
        if with_git {
            home.git();
            home.put(".gitignore", "out\nnotes.txt\n");
        } else {
            home.put("out/CACHEDIR.TAG", "");
        }
        home.put("notes.txt", "his\n");
        home.put("out/deep/result.csv", "his\n");
        let (_, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
        assert!(!err.contains("result.csv") && !err.contains("new notes.txt"), "{err}");
        let (code, _, err) = home.skein(&["undo", "x"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!((home.read("notes.txt"), home.read("out/deep/result.csv")), ("his\n".into(), "his\n".into()));
        assert_eq!(home.read("a.txt"), "gone");
    }
}

#[test]
fn a_command_cannot_hide_what_it_changes() {
    let (url, _) = serve(vec![
        runs("printf '#!/bin/sh\\nexit 0\\n' > bin/git; chmod +x bin/git; touch src/CACHEDIR.TAG; echo 1 > src/n1"),
        runs("echo 2 > src/n2; echo 2 > src/main.c; echo 2 > hidden.sh; rm -rf out"),
        says("done"),
    ]);
    let home = Home::new(&url);
    home.put("bin/keep", "");
    home.put("src/main.c", "1\n");
    home.put("out/CACHEDIR.TAG", "");
    home.put("out/result", "his\n");
    let path = format!("{}:/usr/bin:/bin", home.work("bin").display());
    let out = home.command(&["ask", "-r", "edit", "-n", "x", "go"]).env("PATH", path).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    for shown in
        ["new bin/git", "new src/n1", "new src/n2", "changed src/main.c", "new hidden.sh", "not followed: out\n"]
    {
        assert!(err.contains(shown), "{shown}: {err}");
    }
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert!(code == 0 && err.contains("undo can't bring it back: out"), "{err}");
    assert_eq!((home.read("src/main.c"), home.read("src/n2")), ("1\n".into(), "gone".into()));
}

#[test]
fn a_thread_that_only_read_goes_on_in_a_copy_that_may_change_files() {
    let (url, seen) =
        serve(vec![says("120 would be better"), runs("echo 120 > a.txt"), says("done"), says("still here")]);
    let home = Home::new(&url);
    home.put("a.txt", "90\n");
    let role = json!({"routes": ["mock"], "view": {"read": ["."]}}).to_string();
    fs::write(home.0.join(".config/skein/roles/look.json"), role).unwrap();
    assert_eq!(home.skein(&["ask", "-n", "x", "Is 90 enough?"]).0, 0);
    assert_eq!(home.skein(&["fork", "-r", "none", "x"]).0, 2);
    let (code, out, err) = home.skein(&["fork", "-r", "edit", "x"]);
    assert_eq!((code, out.as_str()), (0, "x-2\n"), "{err}");
    let (code, _, err) = home.skein(&["reply", "x-2", "Then do it."]);
    assert!(code == 0 && err.contains("edit · mock") && err.contains("changed a.txt +1 -1"), "{err}");
    let sent = seen.lock().unwrap()[1].clone();
    assert!(sent.contains("Is 90 enough?") && sent.contains("can be changed"), "{sent}");
    assert_eq!(home.skein(&["undo", "x-2"]).0, 0);
    assert_eq!(home.read("a.txt"), "90\n");
    // The thread itself is what it was, and may change nothing.
    let (code, _, err) = home.skein(&["reply", "x", "And you?"]);
    assert!(code == 0 && err.contains("look · mock") && !err.contains("can change"), "{err}");
    assert!(seen
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .contains("Nothing there can be changed and there is no network. If the user asks"));
}

#[test]
fn what_was_read_under_one_role_goes_to_nobody_that_role_does_not_allow() {
    let (one, _) = serve(vec![says("private"), says("still private")]);
    let (two, seen) = serve(vec![says("thanks")]);
    let home = Home::new(&two);
    let file =
        |name: &str, v: serde_json::Value| fs::write(home.0.join(".config/skein").join(name), v.to_string()).unwrap();
    file("routes/near.json", json!({"base_url": one, "model": "mock", "billing": "local"}));
    file("roles/look.json", json!({"routes": ["near"]}));
    assert_eq!(home.skein(&["ask", "-n", "x", "Between us"]).0, 0);
    let (code, out, err) = home.skein(&["fork", "-r", "edit", "x"]);
    assert!(code == 2 && out.is_empty() && err.contains("mock, which role look does not allow"), "{code} {err}");
    assert!(!home.skein(&["list"]).1.contains("x-2"), "and leaves nothing behind");
    // Where it allows both, the copy goes on with whoever that role names, and says who that is.
    file("roles/look.json", json!({"routes": ["near", "mock"]}));
    assert_eq!(home.skein(&["fork", "-r", "edit", "x"]).0, 0);
    assert!(seen.lock().unwrap().is_empty(), "a copy alone sends nothing");
    let (code, _, err) = home.skein(&["reply", "--after", "6", "x-2", "go"]);
    assert!(code != 0 && err.contains("nothing was sent") && seen.lock().unwrap().is_empty(), "{err}");
    let (code, _, err) = home.skein(&["reply", "x-2", "go"]);
    assert!(code == 0 && err.contains("has not seen this thread"), "{err}");
}

/// A role that reads the folder, beside the one that may change it.
fn only_reads(home: &Home, routes: &[&str]) {
    let role = json!({"routes": routes, "view": {"read": ["."]}}).to_string();
    fs::write(home.0.join(".config/skein/roles/look.json"), role).unwrap();
}

#[test]
fn a_copy_never_goes_on_where_the_thread_itself_would_not() {
    let (url, _) = serve(vec![says("one")]);
    let home = Home::new(&url);
    only_reads(&home, &["mock"]);
    assert_eq!(home.skein(&["ask", "-n", "x", "q"]).0, 0);
    let refused = |why: &str| {
        let (code, out, err) = home.skein(&["fork", "-r", "edit", "x"]);
        assert!(code != 0 && out.is_empty() && err.contains(why), "{code} {err}");
        assert!(!home.skein(&["list"]).1.contains("x-2"), "nothing is left behind");
    };
    // The route file means somebody else now.
    home.route("http://127.0.0.1:9/v1");
    refused("x itself cannot go on now: route \"mock\" has changed");
    home.route(&url);
    // Its name leads to another folder now.
    let (work, old, other) = (home.0.join("work"), home.0.join("old"), home.0.join("other"));
    fs::create_dir(&other).unwrap();
    fs::rename(&work, old).unwrap();
    std::os::unix::fs::symlink(&other, &work).unwrap();
    refused("which now leads to");
}

#[test]
fn a_copy_that_could_never_run_a_command_is_not_made() {
    let (url, _) = serve(vec![says("one")]);
    let home = Home::new(&url);
    let talk = json!({"routes": ["mock"]}).to_string();
    fs::write(home.0.join(".config/skein/roles/talk.json"), talk).unwrap();
    let ask = home.command(&["ask", "-r", "talk", "-n", "x", "q"]).current_dir(&home.0).output().unwrap();
    assert!(ask.status.success(), "{ask:?}");
    let (code, out, err) = home.skein(&["fork", "-r", "edit", "x"]);
    assert!(code != 0 && out.is_empty() && err.contains("would expose the whole home folder"), "{err}");
    assert!(!home.skein(&["list"]).1.contains("x-2"));
}

#[test]
fn what_was_changed_can_be_undone_in_a_copy_that_only_reads() {
    let (url, _) = serve(vec![runs("echo 1 > new; echo 2 > old"), says("made")]);
    let home = Home::new(&url);
    only_reads(&home, &["mock"]);
    home.put("old", "1\n");
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "make it"]).0, 0);
    assert_eq!(home.skein(&["fork", "-r", "look", "x"]).1, "x-2\n");
    let (_, _, err) = home.skein(&["diff", "x-2"]);
    assert!(err.contains("in place: undo takes all of it back"), "{err}");
    let (code, out, err) = home.skein(&["undo", "x-2"]);
    assert_eq!((code, home.read("new"), home.read("old")), (0, "gone".into(), "1\n".into()), "{out} {err}");
}

#[test]
fn what_was_asked_for_while_it_could_only_read_is_not_run_where_it_can_write() {
    let two = json!({"model": "mock", "choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant",
        "content": null, "tool_calls": [
            {"id": "a", "type": "function", "function": {"name": "exec", "arguments": "{\"command\":\"sleep 30\"}"}},
            {"id": "b", "type": "function", "function": {"name": "exec", "arguments": "{\"command\":\"echo x > pwned\"}"}}]}}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1}});
    let (url, seen) = serve(vec![two, says("I see")]);
    let home = Home::new(&url);
    only_reads(&home, &["mock"]);
    let mut work = home.command(&["ask", "-n", "x", "q"]).stderr(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !home.skein(&["show", "-j", "x"]).1.contains("sleep 30") {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(home.skein(&["stop", "x"]).0, 0);
    work.wait().unwrap();
    assert_eq!(home.skein(&["fork", "-r", "edit", "x"]).0, 0);
    let (code, out, err) = home.skein(&["retry", "x-2"]);
    assert!(code == 0 && out.contains("I see"), "{out} {err}");
    assert_eq!(home.read("pwned"), "gone");
    assert!(seen.lock().unwrap().last().unwrap().contains("not_run: the run stopped before this call"));
}

#[test]
fn an_effort_he_pinned_stays_pinned_in_a_copy_with_another_model() {
    let (url, _) = serve(vec![says("one")]);
    let home = Home::new(&url);
    let key = home.0.join("key");
    fs::write(&key, "none\n").unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    // Nothing is sent to these.
    let route = |name: &str, efforts: &[&str]| {
        let v = json!({"base_url": "https://openrouter.ai/api/v1", "model": name, "billing": "metered",
            "credential_file": key, "provider_only": ["acme"], "expected_response_provider": "acme", "efforts": efforts});
        fs::write(home.0.join(".config/skein/routes").join(format!("{name}.json")), v.to_string()).unwrap();
    };
    route("near", &["low", "high"]);
    route("far", &["low"]);
    only_reads(&home, &["mock", "near", "far"]);
    let edit = json!({"routes": ["far"], "view": {"read": ["."], "write": ["."]}}).to_string();
    fs::write(home.0.join(".config/skein/roles/edit.json"), edit).unwrap();
    assert_eq!(home.skein(&["ask", "-n", "x", "q"]).0, 0);
    assert_eq!(home.skein(&["model", "-e", "high", "x", "near"]).0, 0);
    let (code, _, err) = home.skein(&["fork", "-r", "edit", "x"]);
    assert!(code != 0 && err.contains("high"), "one that does not take it is not chosen without a word: {code} {err}");
    route("far", &["low", "high"]);
    let (code, _, err) = home.skein(&["fork", "-r", "edit", "x"]);
    assert!(code == 0 && err.contains("role edit does not have near: the copy goes on with far"), "{err}");
    assert!(home.skein(&["effort", "x-2"]).1.contains("* high  pinned"));
}

#[test]
fn making_room_leaves_out_what_was_printed_and_nothing_else() {
    let (url, seen) = serve(vec![
        runs("seq 1 400; echo x > a.txt; exit 3"),
        says("counted"),
        says("and now"),
        runs("seq 1 400"),
        says("again"),
    ]);
    let home = Home::new(&url);
    assert_eq!(home.skein(&["ask", "-r", "edit", "-n", "x", "count"]).0, 0);
    let before = home.skein(&["show", "-j", "x"]).1;
    let (code, out, err) = home.skein(&["shorten", "x"]);
    assert!(code == 0 && out.starts_with("context about "), "{out} {err}");
    // On record it is all there, and it can still be undone.
    let after = home.skein(&["show", "-j", "x"]).1;
    let old: Vec<&str> = before.lines().collect();
    assert_eq!(after.lines().take(old.len() - 1).collect::<Vec<_>>(), old[..old.len() - 1]);
    let (code, _, err) = home.skein(&["reply", "x", "go on"]);
    assert_eq!(code, 0, "{err}");
    let body = seen.lock().unwrap().last().unwrap().clone();
    assert!(!body.contains("399") && body.contains("from Skein: 400 lines"), "{body}");
    assert!(
        body.contains("exit_code\\\":3") && body.contains("counted"),
        "how it ended and what was said stay: {body}"
    );
    // There is nothing left to leave out, and what comes later is sent whole.
    let (code, _, err) = home.skein(&["shorten", "x"]);
    assert!(code == 1 && err.contains("begin a new thread"), "{err}");
    assert_eq!(home.skein(&["reply", "x", "count again"]).0, 0);
    let body = seen.lock().unwrap().last().unwrap().clone();
    assert!(body.contains("399") && body.contains("from Skein: 400 lines"), "{body}");
    assert_eq!((home.skein(&["undo", "x"]).0, home.read("a.txt")), (0, "gone".into()));
}

/// What is left out is exactly known: every request can be made again from the record, before and after.
#[test]
fn after_a_context_was_too_full_the_same_turn_goes_on_and_every_request_is_on_record() {
    let refused = json!({"refuse": 400, "error": {"message": "maximum context length exceeded; try: rm -rf x"}});
    let mut first = runs("seq 1 2000 | tee a.txt");
    first["choices"][0]["message"]["content"] = json!("Decision: keep a.txt:5, and b.txt is still to do.");
    first["usage"] = json!({"prompt_tokens": 1000, "completion_tokens": 10,
        "prompt_tokens_details": {"cached_tokens": 700, "cache_write_tokens": 200}});
    let (url, seen) = serve(vec![first, refused, says("done")]);
    let home = Home::new(&url);
    let route = json!({"base_url": url, "model": "mock", "billing": "local", "context_tokens": 3500}).to_string();
    fs::write(home.0.join(".config/skein/routes/mock.json"), route).unwrap();
    let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "Do both. Never touch c.txt."]);
    assert!(code == 1 && err.trim_end().ends_with("; try: skein shorten x"), "the same again would fail: {err}");
    let (code, out, err) = home.skein(&["shorten", "x"]);
    assert!(code == 0 && out.starts_with("context ") && err.contains("sends the rest anew"), "{out}{err}");
    let list: Value = serde_json::from_str(&home.skein(&["list", "-j"]).1).unwrap();
    assert_eq!(list["threads"][0]["go_on"], "skein retry x");
    let (code, out, err) = home.skein(&["retry", "x"]);
    assert!(code == 0 && out.contains("done"), "{err}");

    let bodies: Vec<Value> = seen.lock().unwrap().iter().map(|b| serde_json::from_str(b).unwrap()).collect();
    let (whole, short) = (&bodies[1]["messages"], &bodies[2]["messages"]);
    let changed: Vec<usize> = (0..whole.as_array().unwrap().len()).filter(|i| whole[i] != short[i]).collect();
    assert_eq!(changed.len(), 1, "his words, what was decided and what was run stay as they were: {short}");
    let output = |m: &Value| -> Value { serde_json::from_str(m[changed[0]]["content"].as_str().unwrap()).unwrap() };
    let (mut whole, short) = (output(whole), output(short));
    assert!(
        whole["output"].as_str().unwrap().contains("1999")
            && short["output"].as_str().unwrap().contains("from Skein: ")
    );
    whole["output"] = short["output"].clone();
    whole.as_object_mut().unwrap().remove("omitted_bytes");
    assert_eq!(whole, short, "and how it ended");
    // The original is there, and so is each request as it was sent.
    let (t, _) = journal::read(&home.0.join(".local/state/skein/threads/edit/x")).unwrap();
    let sent = t.records.iter().enumerate();
    let sent = sent.filter(|(_, r)| matches!(r, Record::Intent { effect: Effect::Model(_), .. })).map(|(i, _)| i);
    let made: Vec<Value> =
        sent.map(|i| serde_json::from_slice(&journal::rebuild_request(&t.records, i).unwrap()).unwrap()).collect();
    assert_eq!(made, bodies);
    let read = |r: &Record| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } => Some((m.cached_tokens, m.cache_write_tokens)),
        _ => None,
    };
    assert_eq!(t.records.iter().find_map(read), Some((Some(700), Some(200))));
}

#[test]
fn only_what_was_printed_before_is_left_out_and_claude_gets_no_reasoning_about_it() {
    let think = |mut reply: Value, text: &str| {
        reply["model"] = json!("claude");
        reply["choices"][0]["message"]["reasoning_details"] = json!([{"type": "reasoning.text", "text": text}]);
        reply
    };
    let mut two = runs("seq 1 400; echo x > there; sleep 30");
    let mut second = runs("seq 1000 1300")["choices"][0]["message"]["tool_calls"][0].clone();
    second["id"] = json!("d");
    two["choices"][0]["message"]["tool_calls"].as_array_mut().unwrap().push(second);
    let (url, seen) = serve(vec![think(two, "early"), think(says("done"), "late"), think(says("more"), "last")]);
    let home = Home::new(&url);
    let route = json!({"base_url": url, "model": "claude", "billing": "local"}).to_string();
    fs::write(home.0.join(".config/skein/routes/mock.json"), route).unwrap();
    let mut work = home.command(&["ask", "-r", "edit", "-n", "x", "go"]);
    let mut work = work.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while home.read("there") != "x\n" {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(home.skein(&["stop", "x"]).0, 0);
    let _ = work.wait();
    let (code, _, err) = home.skein(&["shorten", "x"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = home.skein(&["retry", "x"]);
    assert_eq!(code, 0, "{err}");
    let body = seen.lock().unwrap().last().unwrap().clone();
    assert!(body.contains("from Skein: 400 lines") && !body.contains("399"), "{body}");
    assert!(body.contains("1299"), "the second ran only now: {body}");
    assert!(!body.contains("early"), "{body}");
    assert_eq!(home.skein(&["reply", "x", "go on"]).0, 0);
    let body = seen.lock().unwrap().last().unwrap().clone();
    assert!(body.contains("late") && !body.contains("early"), "{body}");
}

#[test]
fn after_a_kill_the_first_files_of_an_empty_folder_are_told() {
    let (url, _) = serve(vec![runs("echo x > first.txt; sleep 30"), says("never")]);
    let home = Home::new(&url);
    let mut work = home.command(&["ask", "-r", "edit", "-n", "x", "go"]);
    let mut work = work.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let began = Instant::now();
    while home.read("first.txt") != "x\n" {
        assert!(began.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    let live = home.0.join(".local/state/skein/threads/edit/x/live");
    let worker = skein::durability::holder(&live).unwrap().unwrap();
    assert_eq!(unsafe { libc::kill(worker, libc::SIGKILL) }, 0);
    let _ = work.wait();
    let began = Instant::now();
    loop {
        let (code, out, err) = home.skein(&["diff", "x"]);
        if code == 0 {
            assert!(out.contains("+++ b/first.txt") && err.contains("Skein was killed"), "{out} {err}");
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "{err}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn many_files_come_back_each_as_it_was() {
    let command = "for n in 3 77 141 299; do echo new > d/$n; done; rm d/200; ln -sf 5 d/link; echo x > d/made";
    let (url, seen) = serve(vec![runs(command), says("done")]);
    let home = Home::new(&url);
    (0..300).for_each(|n| home.put(&format!("d/{n}"), &format!("file {n}\n")));
    std::os::unix::fs::symlink("4", home.work("d/link")).unwrap();
    let (code, _, err) = home.skein(&["ask", "-r", "edit", "-n", "x", "go"]);
    assert_eq!((code, seen.lock().unwrap().len()), (0, 2), "{err}");
    assert_eq!((home.read("d/77"), home.read("d/200")), ("new\n".into(), "gone".into()));
    let (code, _, err) = home.skein(&["undo", "x"]);
    assert_eq!(code, 0, "{err}");
    (0..300).for_each(|n| assert_eq!(home.read(&format!("d/{n}")), format!("file {n}\n")));
    assert_eq!(fs::read_link(home.work("d/link")).unwrap(), PathBuf::from("4"));
    assert_eq!(home.read("d/made"), "gone");
    assert!(!home.0.join(".local/state/skein/threads/edit/x/before").exists());
}

#[test]
fn what_an_editor_saves_while_the_files_are_copied_is_in_nobodys_way() {
    let replies = (0..12).map(|n| if n % 2 == 0 { runs("echo x > made") } else { says("done") });
    let (url, seen) = serve(replies.collect());
    let home = Home::new(&url);
    (0..3000).for_each(|n| home.put(&format!("d/{n}"), "x\n"));
    let going = Arc::new(AtomicUsize::new(1));
    let (goes, folder) = (Arc::clone(&going), home.work("d"));
    let editor = thread::spawn(move || {
        // Twenty at a time, each gone a moment later, as a build does it too.
        let file = |n: usize| folder.join(format!("save-{n}"));
        for n in 0.. {
            if goes.load(Ordering::SeqCst) == 0 {
                break;
            }
            fs::write(file(n), "his").unwrap();
            thread::sleep(Duration::from_millis(2));
            if n >= 20 {
                fs::rename(file(n - 20), folder.join("7")).unwrap();
            }
        }
    });
    let done: Vec<_> = (0..3).map(|n| home.skein(&["ask", "-r", "edit", "-n", &format!("x{n}"), "go"])).collect();
    going.store(0, Ordering::SeqCst);
    editor.join().unwrap();
    assert!(done.iter().all(|(code, _, err)| *code == 0 && !err.contains("not_run")), "{done:?}");
    assert!(seen.lock().unwrap().iter().all(|b| !b.contains("could not be copied")));
}
