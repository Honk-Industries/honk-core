//! Claude through Claude Code, with a program in its place that sends nothing (`examples/claude.rs`).
//! What the real one does is checked by hand after it changes: see AGENTS.md.

use serde_json::{json, Value};
use skein::http_client::{ModelReply, ReplyStatus};
use skein::journal::{self, Effect, Outcome, Record};
use skein::money::BillingOutcome;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Home(PathBuf);

impl Home {
    fn new(steps: Value) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("skein-claude-{}-{n}", std::process::id()));
        for folder in ["work", ".claude", ".config/skein/roles", ".config/skein/routes"] {
            fs::create_dir_all(p.join(folder)).unwrap();
        }
        let home = Self(p.canonicalize().unwrap());
        fs::write(home.0.join("work/a.txt"), "forty-two").unwrap();
        let program = Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/claude");
        home.write(
            ".config/skein/routes/claude.json",
            &json!({"base_url": "https://api.anthropic.com", "model": "claude-mock",
            "billing": "subscription", "claude_code": program, "credits_blocked_on": "2026-12-24",
            "efforts": ["low", "high"], "reasoning_effort": "low", "timeout_seconds": 20}),
        );
        home.write(
            ".config/skein/roles/look.json",
            &json!({"routes": ["claude"], "system_prompt": "Be brief.",
            "view": {"read": ["."]}, "limits": {"max_requests": 5, "max_tool_calls": 5, "max_wall_seconds": 60}}),
        );
        home.script("steps", steps);
        home
    }
    fn write(&self, file: &str, v: &Value) {
        fs::write(self.0.join(file), v.to_string()).unwrap();
    }
    /// A signed-in plan and the tools it is given, unless a test says otherwise.
    fn script(&self, key: &str, value: Value) {
        let file = self.0.join(".claude/script");
        let plan = json!({"subscriptionType": "Claude Max", "apiProvider": "firstParty"});
        let old = fs::read(&file).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        let mut script: Value = old.unwrap_or(json!({"account": plan}));
        script[key] = value;
        fs::write(file, script.to_string()).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        c.args(args).env("HOME", &self.0).env("ANTHROPIC_API_KEY", "sk-planted");
        c.current_dir(self.0.join("work"));
        c
    }
    fn skein(&self, args: &[&str]) -> (bool, String, String) {
        let Output { status, stdout, stderr } = self.command(args).output().unwrap();
        (status.success(), String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap())
    }
    fn records(&self) -> Vec<Record> {
        journal::read(&self.0.join(".local/state/skein/threads/look/t")).unwrap().0.records
    }
    fn replies(&self) -> Vec<ModelReply> {
        let of = |r| match r {
            Record::Receipt { outcome: Outcome::Model(m), .. } => Some(*m),
            _ => None,
        };
        self.records().into_iter().filter_map(of).collect()
    }
    fn results(&self) -> Vec<String> {
        let of = |r| match r {
            Record::Receipt { outcome: Outcome::Tool(t), .. } => Some(t.content),
            _ => None,
        };
        self.records().into_iter().filter_map(of).collect()
    }
    /// What the program was given: how it was started, then each line.
    fn heard(&self) -> Vec<Value> {
        let raw = fs::read_to_string(self.0.join(".claude/heard")).unwrap_or_default();
        raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    /// The conversations it was handed, one for each process.
    fn handed(&self) -> Vec<Vec<String>> {
        let blocks = |v: &Value| {
            let blocks = v["message"]["content"].as_array()?;
            Some(blocks.iter().map(|b| b["text"].as_str().unwrap().to_string()).collect())
        };
        self.heard().iter().filter_map(blocks).collect()
    }
    fn steps_begun(&self) -> usize {
        fs::read_to_string(self.0.join(".claude/at")).map_or(0, |n| n.parse().unwrap())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn exec(command: &str) -> Value {
    json!({"name": "mcp__skein__exec", "input": {"command": command}})
}

#[test]
fn skein_keeps_the_conversation_and_runs_every_command() {
    let home = Home::new(json!([
        {"text": "Let me look.", "calls": [exec("cat a.txt"), exec("touch b.txt || echo refused")]},
        {"text": "It is forty-two."},
        {"text": "Yes."}
    ]));
    let (ok, out, err) = home.skein(&["ask", "-n", "t", "/compact what is in @a.txt?"]);
    assert!(ok && out == "It is forty-two.\n", "{out}{err}");
    assert!(err.contains("your Claude plan, through Claude Code") && err.contains("plan allowance used"), "{err}");

    // Both commands ran in Skein's view and are on record, each before it was handed over.
    let results = home.results();
    assert!(results[0].contains("forty-two") && results[1].contains("refused"), "{results:?}");
    let order: String = home.records().iter().map(kind).collect();
    assert_eq!(order, "otsMmTtTtMm", "the next request is on record before the results leave");
    let given: Vec<Value> = home.heard().iter().map(|v| v["response"]["response"]["mcp_response"].clone()).collect();
    let given: Vec<&str> = given.iter().filter_map(|v| v["result"]["content"][0]["text"].as_str()).collect();
    assert_eq!(given, results, "exactly what is on record");
    let replies = home.replies();
    assert!(replies.iter().all(|r| r.billing == BillingOutcome::NotMetered && r.prompt_tokens == Some(100)));

    // It is started without tools, memory or sessions of its own, and never sees a key.
    let start = &home.heard()[0];
    let args: Vec<&str> = start["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    let has = |pair: [&str; 2]| args.windows(2).any(|w| w == pair);
    assert!(has(["--tools", ""]) && has(["--setting-sources", ""]) && has(["--effort", "low"]), "{args:?}");
    assert!(args.contains(&"--no-session-persistence") && args.contains(&"--strict-mcp-config"), "{args:?}");
    assert!(!start["env"].to_string().contains("ANTHROPIC"), "{start}");

    // The next question brings all of it again from the journal, after the same beginning.
    assert!(home.skein(&["reply", "t", "Sure?"]).0);
    let handed = home.handed();
    assert_eq!(handed[0].len(), 2);
    assert_eq!(handed[1][..2], handed[0][..]);
    assert!(handed[1][2].contains("forty-two") && handed[1][3] == "<user>\nSure?\n</user>", "{handed:?}");
    assert!(handed.iter().flatten().all(|b| !b.starts_with('/')), "nothing can be taken for a command of its own");
}

#[test]
fn a_helper_through_claude_code_is_a_process_of_its_own() {
    let send = json!({"name": "mcp__skein__delegate", "input": {"helpers": [{"name": "one", "task": "Read a.txt"}]}});
    let home = Home::new(json!([
        {"calls": [send, exec("echo beside")]},
        {"calls": [exec("cat a.txt")]},
        {"text": "It says forty-two."},
        {"text": "Forty-two, says the helper."}
    ]));
    let (ok, out, err) = home.skein(&["ask", "-n", "t", "What is in it?"]);
    assert!(ok && out == "Forty-two, says the helper.\n", "{out}{err}");
    assert!(home.results()[0].contains("It says forty-two.") && home.results()[0].contains("on a plan"));
    let starts: Vec<Value> = home.heard().into_iter().filter(|v| v["args"].is_array()).collect();
    let tools = |v: &Value| v["args"].to_string().contains("mcp__skein__exec,mcp__skein__delegate");
    assert_eq!((starts.len(), tools(&starts[0]), tools(&starts[1])), (2, true, false), "it sends nobody itself");
    // What is over in a minute is not kept for an hour, which costs more of the plan.
    let told = |v: &Value, what| v["env"].to_string().contains(what);
    assert!(told(&starts[0], "ENABLE_PROMPT_CACHING_1H") && told(&starts[1], "FORCE_PROMPT_CACHING_5M"));
    let handed: Vec<String> = home.heard().iter().filter(|v| v["message"].is_object()).map(Value::to_string).collect();
    assert!(handed[0].contains("\"ttl\":\"1h\"") && handed[1].contains("\"ttl\":\"5m\""), "{handed:?}");
    assert!(handed.len() == 2 && !handed[1].contains("What is in it?"), "{handed:?}");
}

#[test]
fn a_summary_in_the_place_of_the_conversation_is_no_answer() {
    let home = Home::new(json!([{"compacts": true, "text": "As we said."}]));
    let (ok, out, err) = home.skein(&["ask", "-n", "t", "go on"]);
    assert!(!ok && out.is_empty() && err.contains("replaced the conversation with a summary"), "{out}{err}");
}

fn kind(r: &Record) -> char {
    match r {
        Record::Open { .. } => 'o',
        Record::Terms(_) => 't',
        Record::Say { .. } => 's',
        Record::Intent { effect: Effect::Model(_), .. } => 'M',
        Record::Intent { .. } => 'T',
        Record::Receipt { outcome: Outcome::Model(_), .. } => 'm',
        Record::Receipt { .. } => 't',
        Record::Changed { .. } => 'c',
        Record::Undone { .. } => 'u',
        Record::Shortened { .. } => 'k',
        Record::Page { .. } | Record::Search { .. } => 'p',
        Record::End { .. } => 'e',
    }
}

#[test]
fn only_a_plan_pays() {
    for account in [
        json!({"apiKeySource": "ANTHROPIC_API_KEY", "apiProvider": "firstParty"}),
        json!({"subscriptionType": "Claude Max", "apiKeySource": "/login managed key", "apiProvider": "firstParty"}),
        json!({"subscriptionType": "Claude Max", "apiProvider": "bedrock"}),
        json!({"tokenSource": "none", "apiProvider": "firstParty"}),
        json!({"subscriptionType": "Claude Free", "apiProvider": "firstParty"}),
        Value::Null,
    ] {
        let home = Home::new(json!([{"text": "Paid."}]));
        home.script("account", account.clone());
        let (ok, out, err) = home.skein(&["ask", "-n", "t", "?"]);
        assert!(!ok && out.is_empty() && err.contains("skein login claude"), "{account}: {out}{err}");
        assert_eq!(home.replies()[0].status, ReplyStatus::NotSent);
        assert!(home.handed().is_empty(), "it is told nothing");
    }
    for (usage, cost) in [
        (json!({"overageStatus": "allowed"}), "not_metered"),
        (json!({"isUsingOverage": true, "overageStatus": "allowed"}), "extra_usage"),
    ] {
        let home = Home::new(json!([{"calls": [exec("ls")], "usage": usage}, {"text": "More."}]));
        let (ok, _, err) = home.skein(&["ask", "-n", "t", "?"]);
        assert!(!ok && err.contains("extra usage is on") && err.contains("rm '"), "{err}");
        // It counts against the request it was about, and the command does not run.
        let replies = home.replies();
        let billing = serde_json::to_string(&replies[0].billing).unwrap();
        assert!(billing.contains(cost), "{billing}");
        assert_eq!((replies.len(), home.results().len(), home.steps_begun()), (1, 0, 1), "it goes no further");

        // Nor does anything else, in any thread, until he has looked at his account and says so.
        for words in [&["ask", "-n", "new", "?"][..], &["reply", "t", "?"], &["retry", "t"]] {
            let (ok, _, err) = home.skein(words);
            assert!(!ok && err.contains("extra usage was on"), "{words:?}: {err}");
        }
        assert!(home.skein(&["config"]).1.contains("extra usage was on"));
        assert_eq!((home.handed().len(), home.steps_begun()), (1, 1), "nothing more was sent");
        fs::remove_file(home.0.join(".local/state/skein/claude-extra-usage")).unwrap();
        let (ok, out, err) = home.skein(&["retry", "t"]);
        assert!(ok && out == "More.\n", "{err}");
    }
    // Without a word about who pays, no command runs. Later silence means that nothing changed.
    let home = Home::new(json!([{"calls": [exec("ls")], "usage": false}, {"text": "More."}]));
    let (ok, _, err) = home.skein(&["ask", "-n", "t", "?"]);
    assert!(!ok && err.contains("did not say who pays") && home.results().is_empty(), "{err}");
    let billing = serde_json::to_string(&home.replies()[0].billing).unwrap();
    assert!(billing.contains("payer_not_reported") && home.steps_begun() == 1, "{billing}");
    let home = Home::new(json!([{"text": "Fine.", "usage": {"status": "allowed", "overageStatus": "rejected"}}]));
    assert!(home.skein(&["ask", "-n", "t", "?"]).0);
}

#[test]
fn no_tool_is_its_own() {
    let home = Home::new(json!([{"text": "Hm."}]));
    home.script("tools", json!(["mcp__skein__exec", "mcp__skein__delegate", "Bash"]));
    let (ok, _, err) = home.skein(&["ask", "-n", "t", "?"]);
    assert!(!ok && err.contains("other tools than Skein gave it"), "{err}");

    // A call Skein cannot run is answered by Skein, and the turn goes on from the journal.
    for (call, why) in [
        (json!({"name": "Bash", "input": {"command": "ls"}}), "unsupported_tool_requested"),
        (json!({"name": "mcp__skein__exec", "input": {"cmd": "ls"}}), "invalid_tool_arguments"),
    ] {
        let home = Home::new(json!([{"calls": [exec("ls")]}, {"calls": [call]}, {"text": "I see."}]));
        let (ok, out, err) = home.skein(&["ask", "-n", "t", "?"]);
        assert!(ok && out == "I see.\n", "{err}");
        assert!(home.results()[1].contains(why), "{:?}", home.results());
        assert!(home.handed()[1][2].contains(why), "{:?}", home.handed());
    }

    // Called by its short name, the tool is unknown to Claude Code. Skein ran the command, so the
    // model has to be shown its result all the same.
    let short = json!({"name": "exec", "input": {"command": "cat a.txt"}});
    let home = Home::new(json!([{"calls": [short]}, {"text": "Forty-two."}]));
    let (ok, out, err) = home.skein(&["ask", "-n", "t", "?"]);
    assert!(ok && out == "Forty-two.\n", "{err}");
    assert!(home.handed()[1][2].contains("forty-two"), "{:?}", home.handed());

    // Whatever it tries by itself, the system refuses.
    let home = Home::new(json!([]));
    home.script("steps", json!([{"try": home.0.join("work/a.txt")}]));
    let (_, out, err) = home.skein(&["ask", "-n", "t", "?"]);
    assert_eq!(out, "ran false read false wrote false\n", "{err}");
}

#[test]
fn a_reply_that_is_not_whole_is_no_answer() {
    // A script that starts it cannot run, and he is told what to change.
    let home = Home::new(json!([]));
    let script = home.0.join("claude");
    fs::write(&script, "#!/bin/sh\nexec claude\n").unwrap();
    fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    for (program, why) in [(script, "not a script"), (home.0.join("gone"), "Claude Code is not at")] {
        let file = ".config/skein/routes/claude.json";
        let mut route: Value = serde_json::from_slice(&fs::read(home.0.join(file)).unwrap()).unwrap();
        route["claude_code"] = json!(program);
        home.write(file, &route);
        let (ok, _, err) = home.skein(&["ask", "?"]);
        assert!(!ok && err.contains(why), "{err}");
    }

    for (step, why, status) in [
        (json!({"line": "Segmentation fault"}), "no message", ReplyStatus::NoReply),
        (json!({"line": "{\"type\":\"stream_event\"}"}), "ended without a reply", ReplyStatus::NoReply),
        (
            json!({"text": "Hi.", "model": "claude-other"}),
            "the answer came from claude-other, and the route asks for claude-mock",
            ReplyStatus::Failed,
        ),
        (json!({"text": "Hi", "stop": "max_tokens"}), "cut short: max_tokens", ReplyStatus::Failed),
        (json!({}), "came back empty", ReplyStatus::Failed),
        (json!({"refused": 429, "why": "You've hit your limit"}), "hit your limit", ReplyStatus::Refused),
        (json!({"refused": 401, "why": "expired"}), "skein login claude", ReplyStatus::Refused),
    ] {
        let home = Home::new(json!([step, {"text": "Now."}]));
        let (ok, out, err) = home.skein(&["ask", "-n", "t", "?"]);
        assert!(!ok && out.is_empty() && err.contains(why), "{step}: {out}{err}");
        assert_eq!((home.replies()[0].status, home.steps_begun()), (status, 1), "{step}: asked once");
        let (ok, out, err) = home.skein(&["retry", "t"]);
        assert!(ok && out == "Now.\n", "{step}: {err}");
    }
}

#[test]
fn stopping_ends_it_at_once_and_keeps_what_was_said() {
    let home = Home::new(json!([{"text": "Well, ", "hang": true}, {"text": "Now."}]));
    let quiet = std::process::Stdio::null;
    let mut asked = home.command(&["ask", "-n", "t", "?"]).stdin(quiet()).stderr(quiet()).spawn().unwrap();
    let began = Instant::now();
    let live = home.0.join(".local/state/skein/threads/look/t/live");
    while !fs::read_to_string(&live).is_ok_and(|t| t.contains("Well")) {
        assert!(began.elapsed().as_secs() < 20, "the text is shown while it comes in");
        std::thread::sleep(Duration::from_millis(10));
    }
    let stopped = Instant::now();
    assert!(home.skein(&["stop", "t"]).0);
    assert_eq!(asked.wait().unwrap().code(), Some(130));
    assert!(stopped.elapsed().as_secs() < 5, "{:?}", stopped.elapsed());
    let pid = home.heard()[0]["pid"].as_i64().unwrap() as libc::pid_t;
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "nothing of it is left");
    let reply = &home.replies()[0];
    assert_eq!((reply.status, reply.text.as_str()), (ReplyStatus::Incomplete, "Well, "));
    assert!(home.skein(&["retry", "t"]).0);
}

#[test]
fn a_route_through_claude_code_takes_nothing_it_cannot_use() {
    for (key, value, why) in [
        ("billing", json!("metered"), "needs billing"),
        ("base_url", json!("https://example.com"), "needs billing"),
        ("model", json!("opus"), "full name"),
        ("claude_code", json!("claude"), "absolute path"),
        ("credits_blocked_on", json!("YYYY-MM-DD"), "extra usage is off"),
        ("credential_file", json!("/key"), "does not apply"),
        ("efforts", json!(["minimal"]), "not \"minimal\""),
    ] {
        let home = Home::new(json!([{"text": "Hi."}]));
        let file = ".config/skein/routes/claude.json";
        let mut route: Value = serde_json::from_slice(&fs::read(home.0.join(file)).unwrap()).unwrap();
        route[key] = value;
        route["reasoning_effort"] = Value::Null;
        home.write(file, &route);
        let (ok, _, err) = home.skein(&["ask", "-n", "t", "?"]);
        assert!(!ok && err.contains(why), "{key}: {err}");
        assert!(home.heard().is_empty(), "{key}");
    }
}

/// Its process waits for the results alone, so with new words it is handed everything again.
#[test]
fn words_said_midway_reach_it_too() {
    let home = Home::new(json!([{"calls": [exec("sleep 1; cat a.txt")]}, {"text": "Briefly: forty-two."}]));
    assert!(home.skein(&["ask", "-d", "-n", "t", "what is in it?"]).0);
    let began = Instant::now();
    while !home.records().iter().any(|r| kind(r) == 'T') {
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    let (ok, out, err) = home.skein(&["reply", "t", "briefly"]);
    assert!(ok && out == "Briefly: forty-two.\n", "{out}{err}");
    let handed = home.handed();
    assert_eq!((handed.len(), home.replies().len()), (2, 2), "{handed:?}");
    let last = &handed[1];
    assert!(last[2].contains("forty-two") && last.last().unwrap() == "<user>\nbriefly\n</user>", "{last:?}");
    let order: String = home.records().iter().map(kind).collect();
    assert_eq!(order, "otsMmTtsMm");
}

#[test]
fn a_picture_is_handed_over_as_one() {
    let home = Home::new(json!([{"text": "A window."}]));
    fs::write(home.0.join("work/w.png"), b"\x89PNG1").unwrap();
    let (ok, _, err) = home.skein(&["ask", "-n", "t", "-p", "w.png", "what is it?"]);
    assert!(ok, "{err}");
    let heard = home.heard();
    let blocks = heard.iter().find_map(|v| v["message"]["content"].as_array()).unwrap();
    let at = blocks.iter().position(|b| b["type"] == "image").unwrap();
    assert_eq!(
        blocks[at],
        json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORzE="}})
    );
    assert_eq!(
        (&blocks[at - 1]["text"], &blocks[at + 1]["text"]),
        (&json!("[picture: w.png]"), &json!("<user>\nwhat is it?\n</user>"))
    );
}
