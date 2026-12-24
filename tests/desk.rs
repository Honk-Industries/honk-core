//! `skein desk` and `skein open`: what front ends are told about stored threads, and that telling
//! it changes nothing (`I-11`). The application's own checks are in `app/tests`.

use serde_json::{json, Value};
use skein::http_client::{Api, ModelReply, ReplyStatus, ToolCall, ToolCallFunction};
use skein::journal::{self, Effect, Journal, ModelRequest, Outcome, Record};
use skein::config::Billing;
use skein::money::{BillingOutcome, PicoUsd};
use skein::terms::{Route, Terms};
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
        j.append(Record::Terms(terms())).unwrap();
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
    /// The events of a thread, and how it stands.
    fn events(&self, args: &[&str]) -> (Vec<Value>, Value) {
        let o = self.skein(args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let mut lines: Vec<Value> = o.stdout.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).unwrap()).collect();
        assert!(lines.iter().all(|l| l["v"] == 1 && l["thread"].as_str().unwrap().len() == 32));
        let state = lines.pop().unwrap();
        assert_eq!(state["event"], "state");
        (lines, state)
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

fn terms() -> Terms {
    let route = Route { name: "mock".into(), base_url: "http://127.0.0.1:1".into(), model: "mock".into(), billing: Billing::Local, providers: vec![], effort: None, key_file: None, only_from: None, only_as: None };
    Terms { folder: "/".into(), system: None, reads: vec![], route }
}

fn say(text: &str) -> Record {
    Record::say(text)
}

fn request(id: &str) -> Record {
    let effect = Effect::Model(ModelRequest {
        api: Api::Chat,
        base_url: "http://127.0.0.1:1".into(),
        billing: None,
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
        let (_, one) = h.events(&["open", name, "--json"]);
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

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["event"].as_str().unwrap()).collect()
}

/// What records mean is worked out here, and front ends only show it.
#[test]
fn events_say_what_was_paid_what_was_lost_and_how_it_ended() {
    let h = Home::new();
    let long = "long ".repeat(20_000);
    let plan = |id: &str| {
        let Record::Intent { effect: Effect::Model(m), .. } = request(id) else { unreachable!() };
        Record::Intent { id: id.into(), effect: Effect::Model(ModelRequest { api: Api::Responses, billing: Some(Billing::Subscription), ..m }) }
    };
    let priced = |id: &str, billing| {
        let mut m = ModelReply::without_reply(ReplyStatus::Completed, billing, String::new());
        (m.text, m.error, m.prompt_tokens) = ("ok".into(), None, Some(7));
        Record::Receipt { id: id.into(), duration_ms: 5, outcome: Outcome::Model(m) }
    };
    let tool = |id: &str| Record::Intent { id: id.into(), effect: Effect::Tool(command("c")) };
    let ran = Record::Receipt {
        id: "t".into(),
        duration_ms: 0,
        outcome: Outcome::Tool(journal::ToolResult { ran: true, error: None, content: json!({"output": "x\ny", "exit_code": 3, "omitted_bytes": 9}).to_string() }),
    };
    drop(h.thread("look", "aaaa", vec![
        say("one"), request("a"), reply("a", ReplyStatus::Completed, "I look.", vec![command("c")], None), tool("t"), ran,
        request("b"), priced("b", BillingOutcome::Settled { cost_picos: PicoUsd::from_picos(12).unwrap() }),
        say("two"), plan("c"), priced("c", BillingOutcome::NotMetered),
        say("three"), plan("d"),
        say("four"), request("e"), reply("e", ReplyStatus::Refused, "", vec![], Some("busy")),
        say("five"), request("f"), answer("f", &long),
        say("six"), request("g"), tool("lost"),
    ]));
    let (events, state) = h.events(&["open", "--json", "aaaa"]);
    assert_eq!(kinds(&events), [
        "began", "terms", "said", "model", "request", "reply", "tool", "tool_end", "request", "reply", "finished",
        "said", "request", "reply", "finished",
        "said", "request", "lost", "stopped",
        "said", "request", "reply", "failed",
        "said", "request", "reply", "finished",
        "said", "request", "tool", "lost", "lost", "stopped",
    ]);
    let of = |kind: &str| events.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    let costs: Vec<&Value> = of("reply").iter().map(|e| &e["cost"]["kind"]).collect();
    assert_eq!(costs, ["unknown", "settled", "not_metered", "unknown", "unknown"]);
    assert_eq!((&of("reply")[1]["cost"]["picos"], &of("reply")[1]["tokens_in"], &of("reply")[1]["tokens_out"]), (&json!(12), &json!(7), &Value::Null));
    let payers: Vec<&Value> = of("request").iter().map(|e| &e["payer"]).collect();
    assert_eq!(payers, ["not_recorded", "not_recorded", "plan", "plan", "not_recorded", "not_recorded", "not_recorded"]);
    // A lost request on a plan owes nothing, another one may. A lost command has no cost.
    let lost: Vec<&Value> = of("lost").iter().map(|e| &e["cost"]).collect();
    assert_eq!(lost, [&json!({"kind": "not_metered"}), &json!({"kind": "unknown"}), &Value::Null]);
    let end = of("tool_end")[0];
    assert_eq!((&end["ok"], &end["end"], &end["output"], &end["omitted_bytes"], &end["ms"]), (&json!(false), &json!("exit 3"), &json!("x\ny"), &json!(9), &json!(0)));
    assert_eq!(of("reply")[4]["text"], long.as_str(), "also what is kept beside the log");
    assert_eq!(of("said")[0]["by"], "owner");
    assert!(events.iter().filter(|e| e["seq"].is_u64()).all(|e| e["at"].is_u64()), "every record has its time");
    assert!(of("lost")[2]["seq"].is_null() && of("stopped")[1]["seq"].is_null(), "what is not on record has no number");
    assert_eq!((&state["state"], &state["resend"]), (&json!("stopped"), &json!(true)));

    // Whoever comes back gets everything after the number he names, in order, and the same end.
    let from = events[11]["seq"].as_u64().unwrap() - 1;
    let (rest, again) = h.events(&["open", "aaaa", "--json", "--after", &from.to_string()]);
    assert_eq!(rest, events[11..]);
    assert_eq!(again, state);
}

/// Before times, speakers and terms were recorded. Nothing is made up for such a thread.
#[test]
fn an_older_thread_keeps_its_gaps() {
    let h = Home::new();
    let dir = h.dir("look", "older");
    fs::create_dir_all(&dir).unwrap();
    let zeros = "0".repeat(64);
    let records = [
        json!({"kind": "open", "thread": "a".repeat(32), "renderer": 1, "unix_ms": 5, "role": "look"}),
        json!({"kind": "say", "text": "q"}),
        json!({"kind": "intent", "id": "a", "effect": {"effect": "model", "api": "responses", "base_url": "https://api.openai.com/v1", "system": null, "params": {"model": "m"}, "request_sha256": zeros, "reserved": 0}}),
    ];
    let (mut log, mut prev) = (String::new(), zeros.clone());
    for (i, r) in records.iter().enumerate() {
        let (seq, body) = (i + 1, r.to_string());
        let sha = skein::durability::sha256_hex(format!("HJNL2|{seq}|{prev}|{body}").as_bytes());
        log += &format!("HJNL2 {seq} {} {prev} {sha}\n{body}\nEND {sha}\n", body.len());
        prev = sha;
    }
    fs::write(dir.join(journal::FILE), &log).unwrap();
    let before = h.everything();
    let (events, state) = h.events(&["open", "older", "--json"]);
    assert_eq!(kinds(&events), ["began", "said", "model", "request", "lost", "stopped"]);
    assert!(events.iter().all(|e| e.get("at").is_none()), "{events:?}");
    assert_eq!((&events[0]["version"], &events[1]["by"], &state["folder"]), (&Value::Null, &Value::Null, &Value::Null));
    assert_eq!(events[3]["payer"], "plan", "the format it was sent in says that much");
    let ways: Vec<&str> = state["go_on"].as_array().unwrap().iter().map(|w| w["command"].as_str().unwrap()).collect();
    assert!(ways.iter().all(|w| w.contains("--here")), "{ways:?}");
    assert_eq!(h.everything(), before);

    // A fork says where it comes from, and still makes up nothing for what it copied.
    let fork = h.skein(&["fork", "--thread", "older"]);
    let new = String::from_utf8(fork.stdout).unwrap().trim().to_string();
    let export = h.data(&["export", "--thread", h.dir("look", &new).to_str().unwrap()]);
    assert_eq!(export["records"][0]["forked_from"], json!({"thread": "a".repeat(32), "records": 2}));
    assert_eq!(export["records"][1], records[1]);
    assert!(export["records"][0]["at"].is_u64());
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
    assert_eq!(h.events(&["open", "dev:bbbb", "--json"]).1["asked"], "dev");
    assert_eq!(h.events(&["open", "aa", "--json"]).1["name"], "aaaa", "a beginning is enough if nothing else has it");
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
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("skein-app"));
}
