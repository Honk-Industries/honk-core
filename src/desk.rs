//! `skein desk`, `open`, `watch` and `stop`: the stored threads and the work on them. Looking never
//! touches anything (`I-11`).
//!
//! With `--json` they print what every front end is given: how things stand, and the events of a
//! thread (`skein::events`). Without it, the application prints the same as text, or opens it:
//! `skein-app`, a program of its own beside this one (`ADR-0016`).

use crate::ask::{next_step, state_folder, Fail};
use crate::voice::{header, note, say, Ending, Voice};
use serde_json::{json, Value};
use skein::events::{self, Line};
use skein::follow::{self, Listener, News};
use skein::frame::Tail;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Outcome, Record, Thread};
use skein::role::check_name;
use std::fs;
use std::io::{BufWriter, IsTerminal, StdoutLock, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const APP: &str = "skein-app";

/// Replace this process by the application, with the words it was given.
pub fn app(args: &[String]) -> Result<i32, Fail> {
    let me = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where am I: {e}"))?;
    let app = me.with_file_name(APP);
    let e = std::process::Command::new(&app).args(args).exec();
    Err(format!("{}: {e}. `skein desk --json` works without it", app.display()).into())
}

/// Without a word: the application in a terminal, otherwise nothing that a script could mean.
pub fn is_for_a_person() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// `None` if the application is meant to answer.
pub fn data(args: &[String]) -> Option<Result<i32, Fail>> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let found = match words.as_slice() {
        ["desk", "--json"] => all().and_then(|rows| say(&format!("{}\n", json!({"skein_desk": events::VERSION, "assignments": rows})))),
        ["open", name, "--json"] | ["open", "--json", name] => tell(name, 0, false),
        ["open", name, "--json", "--after", n] => number(n).and_then(|n| tell(name, n, false)),
        _ if words.contains(&"--json") => Err("--json goes with `desk`, `open NAME` or `watch NAME`".to_string()),
        _ => return None,
    };
    Some(found.map(|()| 0).map_err(Fail::from))
}

fn number(n: &str) -> Result<u64, String> {
    n.parse().map_err(|_| format!("--after takes the number of a record, not {n:?}"))
}

#[derive(Clone)]
pub struct Place {
    pub role: String,
    pub name: String,
    pub dir: PathBuf,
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

/// What to call it. Names can be alike in two roles.
fn called(p: &Place, all: &[Place]) -> String {
    match all.iter().filter(|o| o.name == p.name).count() {
        0 | 1 => p.name.clone(),
        _ => format!("{}:{}", p.role, p.name),
    }
}

/// The thread of that name, or with that beginning if no other has it. It never chooses.
pub fn find(name: &str, role: Option<&str>) -> Result<Place, String> {
    let (of, bare) = match name.split_once(':') {
        Some((r, n)) if role.is_none_or(|own| own == r) => (Some(r), n),
        _ => (role, name),
    };
    check_name("thread", bare)?;
    let mut fits: Vec<Place> = places()?.into_iter().filter(|p| of.is_none_or(|r| p.role == r) && p.name.starts_with(bare)).collect();
    if fits.iter().any(|p| p.name == bare) {
        fits.retain(|p| p.name == bare);
    }
    match fits.len() {
        1 => Ok(fits.remove(0)),
        0 => Err(format!("there is no thread {bare:?}{}", role.map(|r| format!(" for role {r:?}")).unwrap_or_default())),
        _ => {
            let some: Vec<String> = fits.iter().take(6).map(|p| format!("{}:{}", p.role, p.name)).collect();
            Err(format!("there is no thread {bare:?}, but it could be {}", some.join(", ")))
        }
    }
}

/// The name front ends know it by.
pub fn name_of(p: &Place) -> Result<String, String> {
    Ok(called(p, &places()?))
}

/// In the order they were begun, which never changes.
fn all() -> Result<Vec<Value>, String> {
    let places = places()?;
    let mut rows: Vec<Value> = places.iter().map(|p| look(p, &called(p, &places))).collect();
    rows.sort_by_cached_key(|r| (r["began_unix_ms"].as_u64(), r["name"].to_string()));
    Ok(rows)
}

fn changed(dir: &Path) -> u64 {
    let at = fs::metadata(dir.join(journal::FILE)).and_then(|m| m.modified()).ok();
    at.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

/// A thread, and whether something works on it. Read again if it changed meanwhile, so that work
/// that ended while it was being read is not taken for work that broke off.
fn look(p: &Place, name: &str) -> Value {
    let mut tries = 0;
    loop {
        let before = (journal::in_use(&p.dir), changed(&p.dir));
        let read = journal::read(&p.dir);
        let after = (journal::in_use(&p.dir), changed(&p.dir));
        tries += 1;
        if before == after || tries == 5 {
            // Something that changes all the time is being worked on.
            let working = after.0.map(|busy| busy || before.1 != after.1);
            let (t, tail) = match read {
                Ok((t, tail)) => (t, Ok(tail)),
                Err(e) => (Thread::default(), Err(e)),
            };
            return row(p, name, &t, &tail, &working);
        }
    }
}

/// One thread as the desk shows it. Every word here is from the record; nothing is guessed.
fn row(p: &Place, name: &str, t: &Thread, tail: &Result<Tail, String>, working: &Result<bool, String>) -> Value {
    let (state, detail) = match tail {
        _ if *working == Ok(true) => ("working", None),
        _ if working.is_err() => ("unknown", working.clone().err()),
        Err(e) => ("damaged", Some(e.clone())),
        Ok(Tail::Torn { detail, .. } | Tail::Corrupt { detail, .. }) => ("damaged", Some(detail.clone())),
        Ok(Tail::Clean) => events::ending(t),
    };
    let began = t.records.iter().find_map(|r| match r {
        Record::Open { unix_ms, .. } => Some(*unix_ms),
        _ => None,
    });
    let asked = t.records.iter().find_map(|r| match r {
        Record::Say { text, .. } => Some(text),
        _ => None,
    });
    // The last words of the model that were an answer, and not said on the way to a command.
    let answer = t.records.iter().rev().find_map(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } if m.status == ReplyStatus::Completed && m.tool_calls.is_empty() => Some(&m.text),
        _ => None,
    });
    // Nothing that sends again is proposed while something may still be waiting for the reply.
    let ways = if *working != Ok(false) { Vec::new() } else { next_step(&p.name, &p.dir, &p.role, t, tail) };
    let ways: Vec<Value> = ways.into_iter().map(|(command, note)| json!({"command": command, "note": note})).collect();
    json!({
        "name": name,
        "role": p.role,
        "folder": t.terms().map(|t| &t.folder),
        "state": state,
        "detail": detail,
        "asked": asked,
        "answer": answer,
        "began_unix_ms": began,
        "changed_unix_ms": changed(&p.dir),
        // What has been seen with this. Not every record is an event.
        "records": t.records.len(),
        // Going on without new words would send a request again that may already count.
        "resend": t.last_call_unanswered(),
        "go_on": ways,
    })
}

// ---- events ----

/// Prints what it hears, one line for each event.
struct Printer<'a> {
    place: &'a Place,
    name: String,
    out: BufWriter<StdoutLock<'static>>,
}

/// Nobody reads any more. That ends it without a word.
const GONE: &str = "gone";

impl Printer<'_> {
    fn line(&mut self, line: Line<impl serde::Serialize>) -> Result<(), String> {
        serde_json::to_writer(&mut self.out, &line).map_err(std::io::Error::from).and_then(|()| self.out.write_all(b"\n")).map_err(lost)
    }
}

fn lost(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::BrokenPipe { GONE.to_string() } else { format!("standard output: {e}") }
}

impl Listener for Printer<'_> {
    fn hear(&mut self, t: &Thread, news: News) -> Result<(), String> {
        let line = |seq, at| (events::VERSION, t.id(), seq, at);
        let ((v, thread, seq, at), event) = match news {
            News::Event { seq, at, event } => {
                return self.line(Line { v: events::VERSION, thread: t.id(), seq, at, event });
            }
            News::Partial { id, text } => (line(None, None), json!({"event": "partial", "id": id, "text": text})),
            News::State { working, tail } => {
                let mut state = row(self.place, &self.name, t, &tail, &working);
                state["event"] = json!("state");
                (line(None, None), state)
            }
        };
        self.line(Line { v, thread, seq, at, event })?;
        self.out.flush().map_err(lost)
    }
}

/// The events of a thread after record `after`, then how it stands. With `on`, everything that
/// follows as long as something works on it, and how it stands then.
fn tell(name: &str, after: u64, on: bool) -> Result<(), String> {
    let place = find(name, None)?;
    let name = name_of(&place)?;
    let mut p = Printer { place: &place, name, out: BufWriter::new(std::io::stdout().lock()) };
    match follow::follow(&place.dir, after, on, &mut p) {
        Err(e) if e == GONE => {
            // What is left in the buffer has nobody to go to.
            std::process::exit(0)
        }
        other => other,
    }
}

/// `skein watch`: follow work in another process. Leaving does not stop it.
pub fn watch(args: &[String]) -> Result<i32, Fail> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        [name, "--json"] | ["--json", name] => tell(name, 0, true).map(|()| 0).map_err(Fail::from),
        [name, "--json", "--after", n] => Ok(tell(name, number(n)?, true).map(|()| 0)?),
        [name] if !name.starts_with('-') => {
            let place = find(name, None)?;
            let (t, _) = journal::read(&place.dir)?;
            // From his last words on.
            let after = t.records.iter().rposition(|r| matches!(r, Record::Say { .. })).unwrap_or(0) as u64;
            if let Some(terms) = t.terms() {
                note(&header(&place.role, terms, &name_of(&place)?));
            }
            struct Ear(Voice);
            impl Listener for Ear {
                fn hear(&mut self, _: &Thread, news: News) -> Result<(), String> {
                    match news {
                        News::Event { event, .. } => self.0.event(&event),
                        News::Partial { text, .. } => self.0.partial(text),
                        News::State { working: Err(e), .. } | News::State { tail: Err(e), .. } => return Err(e),
                        News::State { .. } => {}
                    }
                    Ok(())
                }
            }
            let mut ear = Ear(Voice::new());
            follow::follow(&place.dir, after, true, &mut ear)?;
            Ok(match ear.0.ending {
                Some(Ending::Finished) => 0,
                Some(Ending::Failed(why) | Ending::Stopped(_, why)) => {
                    eprintln!("{}", crate::voice::one_line(&why));
                    1
                }
                None => 1,
            })
        }
        _ => Err("usage: skein watch NAME [--json [--after RECORD]]".to_string().into()),
    }
}

/// `skein stop`: ask the work to end, and wait until it has.
pub fn stop(args: &[String]) -> Result<i32, Fail> {
    let [name] = args else { return Err("usage: skein stop NAME".to_string().into()) };
    let place = find(name, None)?;
    let name = name_of(&place)?;
    let failed = |error: String| Fail { code: 1, ..error.into() };
    let Some(end) = follow::ask_to_stop(&place.dir).map_err(failed)? else {
        eprintln!("Nothing was working on {name}.");
        return Ok(0);
    };
    if !end.wait(Duration::from_secs(10)).map_err(failed)? {
        return Err(failed(format!("{name} was asked to stop and has not ended yet")));
    }
    eprintln!("{name} has stopped. What is done is kept.");
    Ok(0)
}
