//! `skein desk` and `skein open`: what front ends are told about stored threads, and that telling
//! it changes nothing. The application's own checks are in `app/tests`.

use serde_json::{json, Value};
use skein::config::Billing;
use skein::http_client::{Api, ModelReply, ReplyStatus, ToolCall, ToolCallFunction};
use skein::journal::{self, Effect, Journal, ModelRequest, Outcome, Record};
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
        let mut lines: Vec<Value> = o
            .stdout
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice(l).unwrap())
            .collect();
        assert!(lines.iter().all(|l| l["v"] == 1 && l["thread"].as_str().unwrap().len() == 32));
        let state = lines.pop().unwrap();
        assert_eq!(state["event"], "state");
        (lines, state)
    }
    fn list(&self) -> BTreeMap<String, Value> {
        let v = self.data(&["list", "-j"]);
        assert_eq!(v["skein_list"], 1);
        v["threads"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap().to_string(), a.clone())).collect()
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
    let route = Route {
        name: "mock".into(),
        base_url: "http://127.0.0.1:1".into(),
        model: "mock".into(),
        billing: Billing::Local,
        providers: vec![],
        effort: None,
        effort_pinned: false,
        tier: None,
        key_file: None,
        only_from: None,
        only_as: None,
        settings: None,
    };
    Terms {
        folder: "/".into(),
        system: None,
        reads: vec![],
        writes: vec![],
        web: false,
        search: None,
        origin: None,
        route,
    }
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
        price: None,
        reserved: PicoUsd::ZERO,
    });
    Record::Intent { id: id.into(), effect }
}

fn command(id: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        kind: "function".into(),
        function: ToolCallFunction { name: "exec".into(), arguments: r#"{"command":"ls"}"#.into() },
    }
}

fn reply(id: &str, status: ReplyStatus, text: &str, tool_calls: Vec<ToolCall>, error: Option<&str>) -> Record {
    let mut m = ModelReply::without_reply(
        status,
        BillingOutcome::Unknown { reason: "test".into(), reported_cost_picos: None },
        String::new(),
    );
    (m.text, m.tool_calls, m.error) = (text.into(), tool_calls, error.map(str::to_string));
    Record::Receipt { id: id.into(), duration_ms: 5, outcome: Outcome::Model(Box::new(m)) }
}

fn answer(id: &str, text: &str) -> Record {
    reply(id, ReplyStatus::Completed, text, vec![], None)
}

#[test]
fn every_state_is_told_from_the_record() {
    let h = Home::new();
    assert!(h.list().is_empty());
    assert_eq!(h.everything().len(), 0, "looking at nothing leaves nothing behind");

    let finished =
        vec![say("first"), request("a"), answer("a", "one"), say("second"), request("b"), answer("b", "two")];
    drop(h.thread("look", "finished", finished.clone()));
    drop(h.thread(
        "look",
        "failed",
        vec![say("q"), request("a"), reply("a", ReplyStatus::Refused, "", vec![], Some("HTTP 503"))],
    ));
    drop(h.thread("look", "lost-request", vec![say("q"), request("a")]));
    let tool =
        vec![say("q"), request("a"), reply("a", ReplyStatus::Completed, "I will look.", vec![command("c")], None)];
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
    let list = h.list();
    let state = |n: &str| (list[n]["state"].as_str().unwrap(), list[n]["detail"].as_str().unwrap_or(""));
    assert_eq!(state("finished"), ("finished", ""));
    assert_eq!((&list["finished"]["asked"], &list["finished"]["answer"]), (&json!("first"), &json!("two")));
    assert_eq!(state("failed"), ("failed", "HTTP 503"));
    assert!(state("lost-request").0 == "stopped" && state("lost-request").1.starts_with("a request was sent"));
    assert!(state("lost-command").0 == "stopped" && state("lost-command").1.starts_with("a command was started"));
    assert_eq!(state("between"), ("stopped", "it ended before there was an answer"));
    assert_eq!(list["between"]["answer"], Value::Null, "words on the way to a command are no answer");
    assert_eq!(state("not-asked"), ("stopped", "nothing was asked in it"));
    assert_eq!((state("torn").0, state("corrupt").0), ("damaged", "damaged"));
    assert_eq!(state("working"), ("working", ""));
    assert_eq!(list.len(), 9);

    // The way on is a command that works as it stands. A new question needs none.
    let way = |n: &str| list[n]["go_on"].as_str().unwrap_or("").to_string();
    for name in ["lost-request", "between", "lost-command", "failed"] {
        assert_eq!((way(name), &list[name]["needs"]), (format!("skein retry {name}"), &Value::Null));
    }
    for name in ["finished", "not-asked", "corrupt", "working"] {
        assert_eq!(way(name), "", "{name}");
    }

    // Whether something works on it cannot be told: not free, and nothing is proposed.
    use std::os::unix::fs::PermissionsExt;
    let lock = h.dir("look", "working").join("writer.lock");
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o0)).unwrap();
    let unknown = h.list()["working"].clone();
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(unknown["state"] == "unknown" && unknown["detail"].as_str().unwrap().contains("cannot be told"));
    assert_eq!((&unknown["go_on"], &unknown["needs"]), (&Value::Null, &Value::Null));

    for name in list.keys() {
        let (_, one) = h.events(&["show", "-j", name]);
        for field in ["name", "state", "detail", "go_on", "needs"] {
            assert_eq!(one[field], list[name][field], "{name}: {field}");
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
    assert_eq!(h.list()["aaaa"]["state"], "finished");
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
        Record::Intent {
            id: id.into(),
            effect: Effect::Model(ModelRequest { api: Api::Responses, billing: Some(Billing::Subscription), ..m }),
        }
    };
    let priced = |id: &str, billing| {
        let mut m = ModelReply::without_reply(ReplyStatus::Completed, billing, String::new());
        (m.text, m.error, m.prompt_tokens) = ("ok".into(), None, Some(7));
        Record::Receipt { id: id.into(), duration_ms: 5, outcome: Outcome::Model(Box::new(m)) }
    };
    let tool = |id: &str| Record::Intent { id: id.into(), effect: Effect::Tool(command("c")) };
    let ran = Record::Receipt {
        id: "t".into(),
        duration_ms: 0,
        outcome: Outcome::Tool(journal::ToolResult {
            ran: true,
            error: None,
            content: json!({"output": "x\ny", "exit_code": 3, "omitted_bytes": 9}).to_string(),
            used: Some(journal::Used { user_us: 1_500_000, system_us: 20_000, peak_rss_bytes: None }),
        }),
    };
    drop(h.thread(
        "look",
        "aaaa",
        vec![
            say("one"),
            request("a"),
            reply("a", ReplyStatus::Completed, "I look.", vec![command("c")], None),
            tool("t"),
            ran,
            request("b"),
            priced("b", BillingOutcome::Settled { cost_picos: PicoUsd::from_picos(12).unwrap() }),
            say("two"),
            plan("c"),
            priced("c", BillingOutcome::NotMetered),
            say("three"),
            plan("d"),
            say("four"),
            request("e"),
            reply("e", ReplyStatus::Refused, "", vec![], Some("busy")),
            say("five"),
            request("f"),
            answer("f", &long),
            say("six"),
            request("g"),
            tool("lost"),
        ],
    ));
    let (events, state) = h.events(&["show", "-j", "aaaa"]);
    assert_eq!(
        kinds(&events),
        [
            "began", "terms", "said", "model", "request", "reply", "tool", "tool_end", "request", "reply", "finished",
            "said", "request", "reply", "finished", "said", "request", "lost", "stopped", "said", "request", "reply",
            "failed", "said", "request", "reply", "finished", "said", "request", "tool", "lost", "lost", "stopped",
        ]
    );
    let of = |kind: &str| events.iter().filter(|e| e["event"] == kind).collect::<Vec<_>>();
    let costs: Vec<&Value> = of("reply").iter().map(|e| &e["cost"]["kind"]).collect();
    assert_eq!(costs, ["unknown", "settled", "not_metered", "unknown", "unknown"]);
    assert_eq!(
        (&of("reply")[1]["cost"]["picos"], &of("reply")[1]["tokens_in"], &of("reply")[1]["tokens_out"]),
        (&json!(12), &json!(7), &Value::Null)
    );
    let payers: Vec<&Value> = of("request").iter().map(|e| &e["payer"]).collect();
    assert_eq!(
        payers,
        ["not_recorded", "not_recorded", "plan", "plan", "not_recorded", "not_recorded", "not_recorded"]
    );
    // A lost request on a plan owes nothing, another one may. A lost command has no cost.
    let lost: Vec<&Value> = of("lost").iter().map(|e| &e["cost"]).collect();
    assert_eq!(lost, [&json!({"kind": "not_metered"}), &json!({"kind": "unknown"}), &Value::Null]);
    let end = of("tool_end")[0];
    assert_eq!(
        (&end["ok"], &end["end"], &end["output"], &end["omitted_bytes"], &end["ms"]),
        (&json!(false), &json!("exit 3"), &json!("x\ny"), &json!(9), &json!(0))
    );
    // The most memory of one process is not known here, and that is not a zero.
    assert_eq!(end["used"], json!({"user_us": 1_500_000, "system_us": 20_000}));
    assert_eq!(of("reply")[4]["text"], long.as_str(), "also what is kept beside the log");
    assert_eq!(of("said")[0]["by"], "owner");
    assert!(events.iter().filter(|e| e["seq"].is_u64()).all(|e| e["at"].is_u64()), "every record has its time");
    assert!(of("lost")[2]["seq"].is_null() && of("stopped")[1]["seq"].is_null(), "what is not on record has no number");
    assert_eq!((&state["state"], &state["resend"]), (&json!("stopped"), &json!(true)));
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
    let (events, state) = h.events(&["show", "-j", "older"]);
    assert_eq!(kinds(&events), ["began", "said", "model", "request", "lost", "stopped"]);
    assert!(events.iter().all(|e| e.get("at").is_none()), "{events:?}");
    assert_eq!((&events[0]["version"], &events[1]["by"], &state["folder"]), (&Value::Null, &Value::Null, &Value::Null));
    assert_eq!(events[3]["payer"], "plan", "the format it was sent in says that much");
    assert_eq!((&state["needs"], &state["go_on"]), (&json!("folder"), &Value::Null), "no command knows the folder");
    assert_eq!(h.everything(), before);

    // A fork says where it comes from, and still makes up nothing for what it copied.
    let fork = h.skein(&["fork", "older"]);
    assert_eq!(String::from_utf8(fork.stdout).unwrap(), "older-2\n");
    let copy = journal::export(&h.dir("look", "older-2")).unwrap();
    assert_eq!(copy["records"][0]["forked_from"], json!({"thread": "a".repeat(32), "records": 2}));
    assert_eq!(copy["records"][1], records[1]);
    assert!(copy["records"][0]["at"].is_u64());
}

#[test]
fn two_roles_can_use_one_name_and_the_order_is_that_of_their_beginning() {
    let h = Home::new();
    for (role, name) in [("look", "bbbb"), ("dev", "bbbb"), ("look", "aaaa")] {
        drop(h.thread(role, name, vec![say(role)]));
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    let v = h.data(&["list", "-j"]);
    let names: Vec<&str> = v["threads"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["look:bbbb", "dev:bbbb", "aaaa"]);
    assert_eq!(h.events(&["show", "-j", "dev:bbbb"]).1["asked"], "dev");
    assert_eq!(h.events(&["show", "-j", "aa"]).1["name"], "aaaa", "a beginning is enough if nothing else has it");
    let o = h.skein(&["stop", "bbbb"]);
    assert_eq!(String::from_utf8_lossy(&o.stderr), "skein: \"bbbb\" could be dev:bbbb, look:bbbb; try: skein list\n");
    assert!(!h.skein(&["show", "-j", "bbbb"]).status.success(), "it does not choose between them");
}

#[test]
fn what_cannot_be_meant_is_refused() {
    let h = Home::new();
    for args in [
        &["show", "-j", "nobody"][..],
        &["show", "-j", "../../etc"],
        &["show", "-jl", "x"],
        &["list", "-l"],
        &["show", "-j"],
    ] {
        let o = h.skein(args);
        assert!(o.status.code() == Some(2) && o.stdout.is_empty(), "{args:?}");
    }
}

/// One line for each thread, the same through a pipe and on a screen, and nothing if there is none.
#[test]
fn the_list_is_for_other_programs_too() {
    let h = Home::new();
    let list = || String::from_utf8(h.skein(&["list"]).stdout).unwrap();
    assert_eq!(list(), "");
    drop(h.thread("look", "aaaa", vec![say("first\nof \u{1b}[31mtwo"), request("a"), answer("a", "x")]));
    std::thread::sleep(std::time::Duration::from_millis(3));
    drop(h.thread("look", "longer", vec![say("second")]));
    let all = list();
    let lines: Vec<&str> = all.lines().collect();
    assert_eq!(lines.len(), 2, "{all}");
    assert!(lines[0].starts_with("aaaa    finished  20") && lines[0].ends_with("  first of \u{fffd}[31mtwo"), "{all}");
    assert!(lines[1].starts_with("longer  stopped   20") && lines[1].ends_with("  second"), "{all}");
}

#[test]
fn a_search_goes_through_everything_and_says_whether_it_found_it() {
    let h = Home::new();
    let ran = Record::Receipt {
        id: "t".into(),
        duration_ms: 1,
        outcome: Outcome::Tool(journal::ToolResult {
            ran: true,
            error: None,
            content: json!({"output": "one\n  Needle here\nthree", "exit_code": 0}).to_string(),
            used: None,
        }),
    };
    let tool = Record::Intent { id: "t".into(), effect: Effect::Tool(command("c")) };
    drop(h.thread(
        "look",
        "aaaa",
        vec![
            say("a needle?"),
            request("a"),
            reply("a", ReplyStatus::Completed, "", vec![command("c")], None),
            tool,
            ran,
            request("b"),
            answer("b", "No\nneedle."),
        ],
    ));
    drop(h.thread("look", "bbbb", vec![say("else")]));
    let o = h.skein(&["search", "NEEDLE"]);
    assert_eq!(
        (o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()),
        (Some(0), "aaaa: a needle?\naaaa: Needle here\naaaa: needle.\n")
    );
    let o = h.skein(&["search", "zebra"]);
    assert!(o.status.code() == Some(1) && o.stdout.is_empty() && o.stderr.is_empty(), "{o:?}");
}

/// The last answer goes into a file whole or not at all.
#[test]
fn the_last_answer_is_an_answer_or_nothing() {
    let h = Home::new();
    let one = vec![say("q"), request("a"), answer("a", "One\n\nanswer.\n")];
    drop(h.thread("look", "done", one.clone()));
    drop(
        h.thread(
            "look",
            "failed",
            [
                one.clone(),
                vec![say("r"), request("b"), reply("b", ReplyStatus::Refused, "half an", vec![], Some("busy"))],
            ]
            .concat(),
        ),
    );
    drop(h.thread("look", "nothing", vec![]));
    let _held = h.thread("look", "working", [one, vec![say("r"), request("b")]].concat());
    let last = |n: &str| h.skein(&["show", "-l", n]);
    let o = last("done");
    assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), "One\n\nanswer.\n"));
    for (name, why) in [
        ("failed", "busy; try: skein retry failed"),
        ("nothing", "nothing was asked"),
        ("working", "no answer yet; try: skein show -fl working"),
    ] {
        let o = last(name);
        assert!(
            o.status.code() == Some(1) && o.stdout.is_empty() && String::from_utf8_lossy(&o.stderr).contains(why),
            "{name}: {o:?}"
        );
    }
}

/// A crash cut the next question short. What was answered before it is not the last answer.
#[test]
fn a_damaged_thread_is_never_quietly_half_read() {
    let h = Home::new();
    drop(h.thread("look", "torn", vec![say("q"), request("a"), answer("a", "Old needle."), say("r")]));
    let file = h.dir("look", "torn").join(journal::FILE);
    let whole = fs::read(&file).unwrap();
    fs::write(&file, &whole[..whole.len() - 9]).unwrap();
    for args in [["show", "-l", "torn"], ["show", "-fl", "torn"]] {
        let o = h.skein(&args);
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(o.status.code() == Some(1) && o.stdout.is_empty(), "{o:?}");
        assert!(
            err.contains("damaged") && err.ends_with("; try: skein show torn\n") && err.lines().count() == 1,
            "{err}"
        );
    }
    let o = h.skein(&["search", "needle"]);
    assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), "torn: Old needle.\n"));
    assert!(String::from_utf8_lossy(&o.stderr).starts_with("skein: only a part of torn could be searched: "), "{o:?}");
}

fn paid(id: &str) -> Record {
    match answer(id, "A needle.") {
        Record::Receipt { id, duration_ms, outcome: Outcome::Model(mut m) } => {
            m.billing = BillingOutcome::Settled { cost_picos: PicoUsd::from_picos(120_000_000_000).unwrap() };
            Record::Receipt { id, duration_ms, outcome: Outcome::Model(m) }
        }
        r => r,
    }
}

#[test]
fn a_deleted_thread_leaves_what_it_cost_and_nothing_else() {
    let h = Home::new();
    let talk =
        || vec![say("Where is the needle?"), request("a"), paid("a"), say("And now?"), request("b"), answer("b", "")];
    let j = h.thread("look", "first", talk());
    let state = h.0.join(".local/state/skein");
    fs::create_dir_all(state.join("drafts")).unwrap();
    fs::write(state.join("drafts").join(j.thread().id()), "a needle he had begun to describe").unwrap();
    // As in a fork: the same requests again.
    drop((j, h.thread("look", "second", talk()), h.thread("look", "torn-off", vec![say("never asked")])));
    let cost = || String::from_utf8(h.skein(&["cost"]).stdout).unwrap();
    let before = cost();
    assert!(before.contains("$0.12") && before.lines().count() == 3, "{before}");

    let refused = |args: &[&str], why: &str| {
        let (o, all) = (h.skein(args), h.everything());
        assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains(why), "{o:?}");
        assert_eq!(h.list().len(), 3, "{all:?}");
    };
    refused(&["rm", "fir"], "write the whole name, first");
    let held = skein::follow::attend(&h.dir("look", "first")).unwrap();
    refused(&["rm", "first"], "skein stop first");
    drop(held);
    let file = h.dir("look", "second").join(journal::FILE);
    let whole = fs::read(&file).unwrap();
    let mut bytes = whole.clone();
    bytes[whole.len() / 2] ^= 1;
    fs::write(&file, bytes).unwrap();
    refused(&["rm", "second"], "you can delete its folder: ");
    fs::write(&file, whole).unwrap();

    for (name, left) in [("first", 2), ("look:second", 1), ("torn-off", 0)] {
        let o = h.skein(&["rm", name]);
        assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
        assert_eq!((h.list().len(), cost()), (left, before.clone()), "{name}");
    }
    for (path, _) in h.everything().iter().filter(|(p, _)| p.is_file()) {
        assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains("needle"), "{path:?}");
    }
    assert_eq!(h.skein(&["rm", "first"]).status.code(), Some(2));
}

/// Copies and forks know of the same requests, and not all of them know the same.
#[test]
fn deleting_copies_and_forks_changes_no_cost() {
    let h = Home::new();
    let state = h.0.join(".local/state/skein");
    let cost = || {
        let o = h.skein(&["cost"]);
        (String::from_utf8(o.stdout).unwrap(), o.status.success())
    };
    // A fork from while the request was under way, several times, as files come in any order.
    for n in 0..4 {
        drop(h.thread("look", &format!("fork{n}"), vec![say("Where?"), request("a")]));
    }
    drop(h.thread("look", "whole", vec![say("Where?"), request("a"), paid("a")]));
    // An older copy of a thread, by hand.
    let mut j = h.thread("look", "new", vec![say("Where?"), request("b"), paid("b")]);
    j.anchor(&state.join("anchors")).unwrap();
    fs::create_dir_all(h.dir("look", "old")).unwrap();
    fs::copy(h.dir("look", "new").join(journal::FILE), h.dir("look", "old").join(journal::FILE)).unwrap();
    for r in [say("And now?"), request("c"), paid("c")] {
        j.append(r).unwrap();
    }
    let id = j.thread().id().to_string();
    drop(j);
    fs::create_dir_all(state.join("drafts")).unwrap();
    fs::write(state.join("drafts").join(&id), "of the new one").unwrap();

    let before = cost();
    assert!(before.0.contains("$0.36") && !before.0.contains("unknown") && before.1, "{before:?}");
    let rm = |name: &str| {
        let o = h.skein(&["rm", name]);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(cost(), before, "{name}");
    };
    rm("old");
    assert!(state.join("anchors").join(&id).exists() && state.join("drafts").join(&id).exists());
    ["whole", "fork0", "fork1", "fork2", "fork3", "new"].into_iter().for_each(rm);
    assert!(!state.join("anchors").join(&id).exists() && !state.join("drafts").join(&id).exists());

    // One file that cannot be read hides nothing but itself.
    fs::write(state.join("spent").join(format!("{id}.json")), "{").unwrap();
    let (table, all) = cost();
    assert!(table.contains("$0.12") && !all, "{table}");
}

/// Nothing is said to be deleted while its words are still there.
#[test]
fn a_thread_that_is_kept_elsewhere_is_not_half_deleted() {
    let h = Home::new();
    drop(h.thread("look", "t", vec![say("a needle")]));
    let real = h.0.join("elsewhere");
    fs::rename(h.dir("look", "t"), &real).unwrap();
    std::os::unix::fs::symlink(&real, h.dir("look", "t")).unwrap();
    let o = h.skein(&["rm", "t"]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("you can delete its folder") && !o.status.success(), "{o:?}");
    assert!(real.join(journal::FILE).exists() && h.list().contains_key("t"));

    // What an earlier deletion could not finish goes with the next one.
    let left = h.0.join(".local/state/skein/deleted/1");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("log"), "a needle").unwrap();
    drop(h.thread("look", "u", vec![say("hay")]));
    assert!(h.skein(&["rm", "u"]).status.success() && !left.exists());
}

/// What a refused request may still cost is said in the error, with the command that goes on.
#[test]
fn an_error_says_whether_the_request_may_be_paid_for() {
    let h = Home::new();
    let refused = |id: &str| {
        let mut m = ModelReply::without_reply(
            ReplyStatus::Refused,
            BillingOutcome::Unknown { reason: "http_error_503".into(), reported_cost_picos: None },
            String::new(),
        );
        m.http_status = Some(503);
        Record::Receipt { id: id.into(), duration_ms: 5, outcome: Outcome::Model(Box::new(m)) }
    };
    let on = |billing: Billing, url: &str| {
        let t = terms();
        Record::Terms(Terms { route: Route { base_url: url.into(), billing, ..t.route }, ..t })
    };
    let paid = Record::Receipt {
        id: "p".into(),
        duration_ms: 5,
        outcome: Outcome::Model(Box::new({
            let mut m = ModelReply::without_reply(
                ReplyStatus::Completed,
                BillingOutcome::Settled { cost_picos: PicoUsd::from_picos(12).unwrap() },
                String::new(),
            );
            (m.text, m.error) = ("ok".into(), None);
            m
        })),
    };
    let host = "https://provider.example/v1";
    drop(h.thread(
        "look",
        "paid",
        vec![on(Billing::Metered, host), say("q"), request("p"), paid, say("r"), request("a"), refused("a")],
    ));
    drop(h.thread("look", "first", vec![on(Billing::Metered, host), say("q"), request("a"), refused("a")]));
    drop(h.thread("look", "plan", vec![on(Billing::Subscription, host), say("q"), request("a"), refused("a")]));
    let mut for_nothing = refused("a");
    if let Record::Receipt { outcome: Outcome::Model(m), .. } = &mut for_nothing {
        m.billing = BillingOutcome::VerifiedZero { reason: "openrouter_charges_no_refusal: HTTP 503".into() };
    }
    drop(h.thread("look", "free", vec![on(Billing::Metered, host), say("q"), request("a"), for_nothing.clone()]));
    let lost = vec![on(Billing::Metered, host), say("q"), request("a"), for_nothing, request("b")];
    drop(h.thread("look", "lost", lost));
    drop(h.thread("look", "local", vec![say("q"), request("a"), refused("a")]));
    for (name, says) in [
        ("paid", "HTTP 503, may be billed; try: skein retry paid"),
        // Nothing to estimate its cost by, so `retry` alone would be refused.
        ("first", "HTTP 503, may be billed; try: skein retry --accept-unknown-cost first"),
        ("free", "HTTP 503; try: skein retry free"),
        // It was asked again, and of that nothing is known.
        ("lost", "a request was sent, and nothing is recorded about how it ended, may be billed; try: skein retry --accept-unknown-cost lost"),
        ("plan", "HTTP 503, may count on your plan; try: skein retry plan"),
        ("local", "HTTP 503; try: skein retry local"),
    ] {
        let o = h.skein(&["show", "-l", name]);
        assert_eq!(
            (o.status.code(), String::from_utf8_lossy(&o.stderr).as_ref()),
            (Some(1), format!("skein: {says}\n").as_str())
        );
    }
}

/// Threads of `skein run`, which is gone, and those in the first format can still be read.
#[test]
fn a_thread_that_lies_elsewhere_can_be_read() {
    let h = Home::new();
    let dir = h.0.join("demo");
    let mut j = Journal::open(&dir).unwrap();
    [say("q"), request("a"), answer("a", "Still here.")].into_iter().for_each(|r| j.append(r).unwrap());
    drop(j);
    let path = dir.to_str().unwrap();
    assert_eq!(String::from_utf8(h.skein(&["show", "-l", path]).stdout).unwrap(), "Still here.\n");
    assert_eq!(kinds(&h.events(&["show", "-j", path]).0), ["began", "said", "model", "request", "reply", "finished"]);
    for args in [&["reply", path, "x"][..], &["retry", path], &["fork", path]] {
        let o = h.skein(args);
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(
            o.status.code() == Some(2)
                && err.contains("belongs to no role")
                && err.contains(&format!("try: skein show {path}")),
            "{err}"
        );
    }
}

#[test]
fn a_reader_that_stops_and_a_missing_application_are_no_crash() {
    let h = Home::new();
    drop(h.thread("look", "aaaa", vec![say(&"x".repeat(300_000))]));
    for args in [&["list"][..], &["list", "-j"], &["search", "x"], &["show", "-j", "aaaa"]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skein"))
            .args(args)
            .env("HOME", &h.0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let o = child.wait_with_output().unwrap();
        assert!(o.stderr.is_empty(), "{args:?}: {o:?}");
    }

    let alone = h.0.join("skein");
    fs::copy(env!("CARGO_BIN_EXE_skein"), &alone).unwrap();
    let o = Command::new(&alone).args(["show", "aaaa"]).env("HOME", &h.0).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("skein-app"));
}
