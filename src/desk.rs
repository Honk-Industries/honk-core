//! `skein desk` and `skein open`: the stored threads, looked at and never touched (`I-11`).
//!
//! With `--json` they print what every front end is given. Without it, the application prints the
//! same as text, or opens it: `skein-app`, a program of its own beside this one (`ADR-0016`).

use crate::ask::{next_step, state_folder};
use serde_json::{json, Value};
use skein::frame::Tail;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Effect, Next, Outcome, Record, Thread};
use skein::role::check_name;
use std::fs;
use std::io::{IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const APP: &str = "skein-app";

/// Replace this process by the application, with the words it was given.
pub fn app(args: &[String]) -> Result<(), String> {
    let me = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where am I: {e}"))?;
    let app = me.with_file_name(APP);
    let e = std::process::Command::new(&app).args(args).exec();
    Err(format!("{}: {e}. `skein desk --json` works without it", app.display()))
}

/// Without a word: the application in a terminal, otherwise nothing that a script could mean.
pub fn is_for_a_person() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// `None` if the application is meant to answer.
pub fn data(args: &[String]) -> Option<Result<(), String>> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let found = match words.as_slice() {
        ["desk", "--json"] => all().map(|rows| json!({"skein_desk": 1, "assignments": rows})),
        ["open", name, "--json"] | ["open", "--json", name] => open(name),
        _ if words.contains(&"--json") => Err("--json goes with `desk` or with `open NAME`".to_string()),
        _ => return None,
    };
    Some(found.and_then(|v| print(&v)))
}

fn print(v: &Value) -> Result<(), String> {
    match writeln!(std::io::stdout(), "{v}") {
        // A reader that has seen enough is no error.
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(format!("standard output: {e}")),
        _ => Ok(()),
    }
}

struct Place {
    role: String,
    name: String,
    dir: PathBuf,
}

/// Every thread `skein ask` has stored. A folder without a journal holds none.
fn places() -> Result<Vec<Place>, String> {
    let root = state_folder()?.join("threads");
    let inside = |dir: &Path| -> Result<Vec<String>, String> {
        let list = match fs::read_dir(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.and_then(|l| l.collect::<Result<Vec<_>, _>>()),
        };
        let list = list.map_err(|e| format!("{}: {e}", dir.display()))?;
        let names = list.into_iter().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok());
        Ok(names.filter(|n| check_name("name", n).is_ok()).collect())
    };
    let mut out = Vec::new();
    for role in inside(&root)? {
        for name in inside(&root.join(&role))? {
            let dir = root.join(&role).join(&name);
            if dir.join(journal::FILE).is_file() {
                out.push(Place { role: role.clone(), name, dir });
            }
        }
    }
    Ok(out)
}

/// What to call it. Names are drawn at random for each role, so two can be alike.
fn called(p: &Place, all: &[Place]) -> String {
    match all.iter().filter(|o| o.name == p.name).count() {
        1 => p.name.clone(),
        _ => format!("{}:{}", p.role, p.name),
    }
}

/// In the order they were begun, which never changes.
fn all() -> Result<Vec<Value>, String> {
    let places = places()?;
    let mut rows: Vec<Value> = places.iter().map(|p| look(p, &called(p, &places)).0).collect();
    rows.sort_by_cached_key(|r| (r["began_unix_ms"].as_u64(), r["name"].to_string()));
    Ok(rows)
}

fn open(name: &str) -> Result<Value, String> {
    let places = places()?;
    let p = places.iter().find(|p| called(p, &places) == name).ok_or_else(|| format!("there is no thread {name:?}"))?;
    let (mut row, read) = look(p, name);
    row["skein_open"] = json!(1);
    row["export"] = match read {
        Ok((t, tail)) => journal::exported(2, json!(t.records), tail),
        Err(_) => Value::Null,
    };
    Ok(row)
}

type Read = Result<(Thread, Tail), String>;

/// A thread, and whether something works on it. Read again if it changed meanwhile, so that work
/// that ended while it was being read is not taken for work that broke off.
fn read(dir: &Path) -> (Read, Result<bool, String>, u64) {
    let changed = || fs::metadata(dir.join(journal::FILE)).and_then(|m| m.modified()).ok();
    let mut tries = 0;
    loop {
        let before = (journal::in_use(dir), changed());
        let read = journal::read(dir);
        let after = (journal::in_use(dir), changed());
        tries += 1;
        if before == after || tries == 5 {
            let ms = after.1.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            // Something that changes all the time is being worked on.
            return (read, after.0.map(|busy| busy || before.1 != after.1), ms);
        }
    }
}

/// One thread as the desk shows it. Every word here is from the record; nothing is guessed.
fn look(p: &Place, name: &str) -> (Value, Read) {
    let (read, working, changed) = read(&p.dir);
    let nothing = Thread::default();
    let t = read.as_ref().map_or(&nothing, |r| &r.0);
    let (state, detail) = match &read {
        _ if working == Ok(true) => ("working", None),
        _ if working.is_err() => ("unknown", working.clone().err()),
        Err(e) => ("damaged", Some(e.clone())),
        Ok((_, Tail::Torn { detail, .. } | Tail::Corrupt { detail, .. })) => ("damaged", Some(detail.clone())),
        Ok((t, Tail::Clean)) => state(t),
    };
    let began = t.records.iter().find_map(|r| match r {
        Record::Open { unix_ms, .. } => Some(*unix_ms),
        _ => None,
    });
    let asked = t.records.iter().find_map(|r| match r {
        Record::Say { text } => Some(text),
        _ => None,
    });
    // The last words of the model that were an answer, and not said on the way to a command.
    let answer = t.records.iter().rev().find_map(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } if m.status == ReplyStatus::Completed && m.tool_calls.is_empty() => Some(&m.text),
        _ => None,
    });
    // Nothing that sends again is proposed while something may still be waiting for the reply.
    let ways = if working != Ok(false) { Vec::new() } else { next_step(&p.name, &p.dir, &p.role, &read) };
    let ways: Vec<Value> = ways.into_iter().map(|(command, note)| json!({"command": command, "note": note})).collect();
    let row = json!({
        "name": name,
        "role": p.role,
        "state": state,
        "detail": detail,
        "asked": asked,
        "answer": answer,
        "began_unix_ms": began,
        "changed_unix_ms": changed,
        "go_on": ways,
    });
    (row, read)
}

fn state(t: &Thread) -> (&'static str, Option<String>) {
    let said = t.records.iter().any(|r| matches!(r, Record::Say { .. }));
    if t.next() == Next::Wait {
        return if said { ("finished", None) } else { ("stopped", Some("nothing was asked in it".into())) };
    }
    let lost = t.open_effects();
    let last = t.records.iter().rev().find_map(|r| match r {
        // A sign-in that was being renewed blocks nothing, and is not what the work was at.
        Record::Intent { effect: Effect::Renewal { .. }, .. } | Record::Receipt { outcome: Outcome::Renewal { error: None, .. }, .. } => None,
        Record::Intent { id, effect } if lost.contains(&id.as_str()) => Some(match effect {
            Effect::Tool(_) => ("stopped", "a command was started, and nothing is recorded about how it ended".to_string()),
            _ => ("stopped", "a request was sent, and nothing is recorded about how it ended".to_string()),
        }),
        Record::Receipt { outcome: Outcome::Renewal { error: Some(e), .. }, .. } => Some(("failed", e.clone())),
        Record::Receipt { outcome: Outcome::Model(m), .. } if m.status != ReplyStatus::Completed => {
            // A provider can refuse without a word.
            let said = m.error.clone().unwrap_or_default();
            Some(("failed", match (m.status, m.http_status) {
                (ReplyStatus::Refused, Some(http)) => format!("the provider refused the request, HTTP {http}: {said}").trim_end_matches([':', ' ']).to_string(),
                _ if said.is_empty() => "the last request gave no usable reply".into(),
                _ => said,
            }))
        }
        _ => Some(("stopped", "it ended before there was an answer".to_string())),
    });
    let (word, why) = last.unwrap_or(("stopped", "it ended before there was an answer".into()));
    (word, Some(why))
}
