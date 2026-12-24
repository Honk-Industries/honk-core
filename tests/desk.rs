//! `skein desk` and `skein open`: what front ends are told about stored threads, and that telling
//! it changes nothing (`I-11`). The application's own checks are in `app/tests`.

use serde_json::{json, Value};
use skein::http_client::{Api, ModelReply, ReplyStatus, ToolCall, ToolCallFunction};
use skein::journal::{self, Effect, Journal, ModelRequest, Outcome, Record};
use skein::money::{BillingOutcome, PicoUsd};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-desk-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p.canonicalize().unwrap())
    }
    fn dir(&self, role: &str, name: &str) -> PathBuf {
        self.0.join(".local/state/skein/threads").join(role).join(name)
    }
    /// A thread with these records. The writer is let go unless it is kept.
    fn thread(&self, role: &str, name: &str, records: Vec<Record>) -> Journal {
        let dir = self.dir(role, name);
        fs::create_dir_all(&dir).unwrap();
        let mut j = Journal::open_for(&dir, Some(role)).unwrap();
        records.into_iter().for_each(|r| j.append(r).unwrap());
        j
    }
    fn skein(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skein")).args(args).env("HOME", &self.0).stdin(Stdio::null()).output().unwrap()
    }
    fn data(&self, args: &[&str]) -> Value {
        let o = self.skein(args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn desk(&self) -> BTreeMap<String, Value> {
        let v = self.data(&["desk", "--json"]);
        assert_eq!(v["skein_desk"], 1);
        v["assignments"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap().to_string(), a.clone())).collect()
    }
    /// Every file and folder, with its size and the time it was changed.
    fn everything(&self) -> BTreeMap<PathBuf, (u64, SystemTime)> {
        fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, (u64, SystemTime)>) {
            for e in fs::read_dir(dir).unwrap() {
                let (p, m) = (e.as_ref().unwrap().path(), e.unwrap().metadata().unwrap());
                if m.is_dir() {
                    walk(&p, out);
                }
                out.insert(p, (m.len(), m.modified().unwrap()));
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn say(text: &str) -> Record {
    Record::Say { text: text.into() }
}

fn request(id: &str) -> Record {
    let effect = Effect::Model(ModelRequest {
        api: Api::Chat,
        base_url: "http://127.0.0.1:1".into(),
        system: None,
        params: json!({"model": "mock"}),
        request_sha256: "0".repeat(64),
        reserved: PicoUsd::ZERO,
    });
    Record::Intent { id: id.into(), effect }
}

fn command(id: &str) -> ToolCall {
    ToolCall { id: id.into(), kind: "function".into(), function: ToolCallFunction { name: "exec".into(), arguments: r#"{"command":"ls"}"#.into() } }
}

fn reply(id: &str, status: ReplyStatus, text: &str, tool_calls: Vec<ToolCall>, error: Option<&str>) -> Record {
    let mut m = ModelReply::without_reply(status, BillingOutcome::Unknown { reason: "test".into(), reported_cost_picos: None }, String::new());
    (m.text, m.tool_calls, m.error) = (text.into(), tool_calls, error.map(str::to_string));
    Record::Receipt { id: id.into(), duration_ms: 5, outcome: Outcome::Model(m) }
}

fn answer(id: &str, text: &str) -> Record {
    reply(id, ReplyStatus::Completed, text, vec![], None)
}

#[test]
fn every_state_is_told_from_the_record() {
    let h = Home::new();
    assert!(h.desk().is_empty());
    assert_eq!(h.everything().len(), 0, "looking at nothing leaves nothing behind");

    let finished = vec![say("first"), request("a"), answer("a", "one"), say("second"), request("b"), answer("b", "two")];
    drop(h.thread("look", "finished", finished.clone()));
    drop(h.thread("look", "failed", vec![say("q"), request("a"), reply("a", ReplyStatus::Refused, "", vec![], Some("HTTP 503"))]));
    drop(h.thread("look", "lost-request", vec![say("q"), request("a")]));
    let tool = vec![say("q"), request("a"), reply("a", ReplyStatus::Completed, "I will look.", vec![command("c")], None)];
    drop(h.thread("look", "between", tool.clone()));
    let started = [tool, vec![Record::Intent { id: "t".into(), effect: Effect::Tool(command("c")) }]].concat();
    drop(h.thread("look", "lost-command", started));
    drop(h.thread("look", "not-asked", vec![]));
    drop(h.thread("look", "torn", finished.clone()));
    let torn = h.dir("look", "torn").join(journal::FILE);
    let whole = fs::read(&torn).unwrap();
    fs::write(&torn, &whole[..whole.len() - 9]).unwrap();
    drop(h.thread("look", "corrupt", finished.clone()));
    let corrupt = h.dir("look", "corrupt").join(journal::FILE);
    let mut bytes = fs::read(&corrupt).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    fs::write(&corrupt, bytes).unwrap();
    let _held = h.thread("look", "working", vec![say("q"), request("a")]);
    // Not a thread, and nothing to be told about.
    fs::create_dir_all(h.dir("look", "empty-folder")).unwrap();

    let before = h.everything();
    let desk = h.desk();
    let state = |n: &str| (desk[n]["state"].as_str().unwrap(), desk[n]["detail"].as_str().unwrap_or(""));
    assert_eq!(state("finished"), ("finished", ""));
    assert_eq!((&desk["finished"]["asked"], &desk["finished"]["answer"]), (&json!("first"), &json!("two")));
    assert_eq!(state("failed"), ("failed", "HTTP 503"));
    assert!(state("lost-request").0 == "stopped" && state("lost-request").1.starts_with("a request was sent"));
    assert!(state("lost-command").0 == "stopped" && state("lost-command").1.starts_with("a command was started"));
    assert_eq!(state("between"), ("stopped", "it ended before there was an answer"));
    assert_eq!(desk["between"]["answer"], Value::Null, "words on the way to a command are no answer");
    assert_eq!(state("not-asked"), ("stopped", "nothing was asked in it"));
    assert_eq!((state("torn").0, state("corrupt").0), ("damaged", "damaged"));
    assert_eq!(state("working"), ("working", ""));
    assert_eq!(desk.len(), 9);

    // The way on is the command `skein ask` itself would name.
    let way = |n: &str| desk[n]["go_on"][0]["command"].as_str().unwrap_or("").to_string();
    assert_eq!(way("finished"), "skein ask --thread finished \"...\"");
    assert!(way("lost-request").contains("--resend"));
    assert!(way("torn").starts_with("skein recover"));
    assert_eq!(desk["working"]["go_on"], json!([]));

    // Whether something works on it cannot be told: not free, and nothing is proposed.
    use std::os::unix::fs::PermissionsExt;
    let lock = h.dir("look", "working").join("writer.lock");
    fs::set_permissions(&lock, fs::Permissions::from_mode(0)).unwrap();
    let unknown = h.desk()["working"].clone();
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(unknown["state"] == "unknown" && unknown["detail"].as_str().unwrap().contains("cannot be told"));
    assert_eq!(unknown["go_on"], json!([]));

    for name in desk.keys() {
        let one = h.data(&["open", name, "--json"]);
        for field in ["name", "state", "detail", "go_on"] {
            assert_eq!(one[field], desk[name][field], "{name}: {field}");
        }
    }
    assert_eq!(h.everything(), before, "nothing was written, not even a lock");
}

#[test]
fn a_lock_file_is_neither_needed_nor_made() {
    let h = Home::new();
    drop(h.thread("look", "aaaa", vec![say("q"), request("a"), answer("a", "x")]));
    let lock = h.dir("look", "aaaa").join("writer.lock");
    fs::remove_file(&lock).unwrap();
    assert_eq!(h.desk()["aaaa"]["state"], "finished");
    assert!(!lock.exists());
}

#[test]
fn one_conversation_is_what_export_says() {
    let h = Home::new();
    drop(h.thread("look", "aaaa", vec![say("q"), request("a"), answer("a", &"long ".repeat(20_000))]));
    let dir = h.dir("look", "aaaa");
    let export = h.data(&["export", "--thread", dir.to_str().unwrap()]);
    assert_eq!(h.data(&["open", "--json", "aaaa"])["export"], export);
}

#[test]
fn two_roles_can_use_one_name_and_the_order_is_that_of_their_beginning() {
    let h = Home::new();
    for (role, name) in [("look", "bbbb"), ("dev", "bbbb"), ("look", "aaaa")] {
        drop(h.thread(role, name, vec![say(role)]));
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    let v = h.data(&["desk", "--json"]);
    let names: Vec<&str> = v["assignments"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["look:bbbb", "dev:bbbb", "aaaa"]);
    assert_eq!(h.data(&["open", "dev:bbbb", "--json"])["asked"], "dev");
    assert!(h.desk()["dev:bbbb"]["go_on"][0]["command"].as_str().unwrap().contains("--role dev --thread bbbb"));
    assert!(!h.skein(&["open", "bbbb", "--json"]).status.success(), "it does not choose between them");
}

#[test]
fn what_cannot_be_meant_is_refused() {
    let h = Home::new();
    for args in [&["open", "nobody", "--json"][..], &["open", "../../etc", "--json"], &["desk", "x", "--json"], &["cost", "--json"], &["open", "--json"]] {
        let o = h.skein(args);
        assert!(!o.status.success() && o.stdout.is_empty(), "{args:?}");
    }
    // Without a terminal there is nobody to open the application for.
    let o = h.skein(&[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty() && String::from_utf8_lossy(&o.stderr).contains("skein desk"));
}

#[test]
fn a_reader_that_stops_and_a_missing_application_are_no_crash() {
    let h = Home::new();
    drop(h.thread("look", "aaaa", vec![say(&"x".repeat(300_000))]));
    let mut child = Command::new(env!("CARGO_BIN_EXE_skein")).args(["desk", "--json"]).env("HOME", &h.0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    let o = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&o.stderr).contains("panicked"));

    let alone = h.0.join("skein");
    fs::copy(env!("CARGO_BIN_EXE_skein"), &alone).unwrap();
    let o = Command::new(&alone).args(["desk"]).env("HOME", &h.0).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("skein-app"));
}
