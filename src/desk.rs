//! `skein list`, `show`, `search` and `stop`: the stored threads and the work on them. Looking
//! never touches anything.
//!
//! With `-j` they print what every front end is given: how things stand, and the events of a thread
//! (`skein::events`). A thread as text is printed by the application, `skein-app`, a program of its
//! own beside this one, which keeps the size of an interface away from the provider's key.

use crate::ask::{ended, home, kept, new_price, state_folder, stranger, take, way_on, Fail};
use crate::voice::{below, clean, note, one_line, say, Ending};
use crate::Given;
use serde_json::{json, Value};
use skein::changes;
use skein::context::Context;
use skein::events::{self, Event, Line, Teller};
use skein::follow::{self, Listener, News};
use skein::frame::Tail;
use skein::helpers;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Outcome, Record, Thread};
use skein::notes;
use skein::picture::Picture;
use skein::role::{check_name, context_limit, route_in};
use skein::spend::Spend;
use skein::v1;
use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, IsTerminal, StdoutLock, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const APP: &str = "skein-app";

/// Replace this process by the application.
pub fn app(args: &[&str]) -> Result<i32, Fail> {
    let me = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where am I: {e}"))?;
    let app = me.with_file_name(APP);
    let e = std::process::Command::new(&app).args(args).exec();
    Err(format!("{}: {e}", app.display()).into())
}

pub fn is_for_a_person() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

// ---- threads ----

#[derive(Clone)]
pub struct Place {
    /// Empty for a thread without one.
    pub role: String,
    pub name: String,
    pub dir: PathBuf,
    /// Where it lies, if it is not among the others.
    pub path: Option<String>,
}

impl Place {
    /// What to call it. Names can be alike in two roles.
    fn called_among(&self, all: &[Place]) -> String {
        // Where two leads have one name, their helpers are told apart the same way.
        let top = self.name.split('/').next().unwrap_or("");
        match all.iter().filter(|o| o.name == top).count() {
            0 | 1 => self.name.clone(),
            _ => format!("{}:{}", self.role, self.name),
        }
    }

    pub fn called(&self) -> Result<String, String> {
        Ok(self.called_among(&places()?))
    }

    /// The same as a word of a command, as he would type it.
    pub fn typed(&self) -> String {
        let word = self.path.clone().unwrap_or_else(|| self.called().unwrap_or_else(|_| self.name.clone()));
        let plain = |c: char| c.is_ascii_alphanumeric() || "/._:-".contains(c);
        if word.chars().all(plain) {
            word
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }
    }
}

/// Every thread Skein has stored, each with its helpers after it, which are called `lead/helper`. A
/// folder without a journal holds none.
pub fn places() -> Result<Vec<Place>, String> {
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
                let its = helpers::of(&dir).into_iter().filter(|d| d.join(journal::FILE).is_file());
                let its = its.map(|d| Place { role: role.clone(), name: helpers::called(&d), dir: d, path: None });
                let its: Vec<Place> = its.collect();
                out.push(Place { role: role.clone(), name, dir, path: None });
                out.extend(its);
            }
        }
    }
    Ok(out)
}

/// The thread of that name, or with that beginning if no other has it, or in that folder. It never
/// chooses.
pub fn find(name: &str) -> Result<Place, Fail> {
    let none = || Fail::from(format!("there is no thread {name:?}")).hint("skein list");
    let all = places()?;
    let mut fits = all.clone();
    let (role, bare) = name.split_once(':').map_or((None, name), |(r, n)| (Some(r), n));
    // The name of a helper has a slash in it, as a path has.
    let is_helper = |p: &Place| role.is_none_or(|r| p.role == r) && p.name.contains('/') && p.name.starts_with(bare);
    if name.contains('/') && !fits.iter().any(is_helper) {
        let dir = fs::canonicalize(name).map_err(|_| none())?;
        if let Some(i) = fits.iter().position(|p| fs::canonicalize(&p.dir).is_ok_and(|d| d == dir)) {
            return Ok(fits.swap_remove(i));
        }
        if !dir.join(journal::FILE).is_file() && !v1::exists(&dir) {
            return Err(none());
        }
        let role = journal::read(&dir).ok().and_then(|(t, _)| t.role().map(str::to_string));
        let path = dir.to_str().ok_or("the path of that thread is not plain text")?.to_string();
        let name = dir.file_name().map_or_else(|| "thread".to_string(), |n| n.to_string_lossy().into_owned());
        return Ok(Place { role: role.unwrap_or_default(), name, dir, path: Some(path) });
    }
    if bare.is_empty() {
        return Err(none());
    }
    let same_kind = |p: &Place| p.name.contains('/') == bare.contains('/');
    fits.retain(|p| role.is_none_or(|r| p.role == r) && same_kind(p) && p.name.starts_with(bare));
    if fits.iter().any(|p| p.name == bare) {
        fits.retain(|p| p.name == bare);
    }
    match fits.len() {
        1 => Ok(fits.remove(0)),
        0 => Err(none()),
        _ => {
            let mut some: Vec<String> = fits.iter().map(|p| p.called_among(&all)).collect();
            some.sort();
            some.truncate(6);
            Err(Fail::from(format!("{name:?} could be {}", some.join(", "))).hint("skein list"))
        }
    }
}

/// Why only the beginning of a thread could be read.
pub fn part(tail: &Tail) -> Option<String> {
    match tail {
        Tail::Clean => None,
        Tail::Torn { detail, .. } | Tail::Corrupt { detail, .. } => Some(detail.clone()),
    }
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
        let before = (follow::at_work(&p.dir), changed(&p.dir));
        let read = journal::read(&p.dir);
        let after = (follow::at_work(&p.dir), changed(&p.dir));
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

/// One thread as front ends get it. Every word here is from the record; nothing is guessed.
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
    // Nothing that sends again is proposed while something may still be waiting for the reply.
    let idle = *working == Ok(false);
    let brief = |all: &[Picture]| all.iter().map(Picture::brief).collect::<Value>();
    let asked = t.records.iter().find_map(|r| match r {
        Record::Say { text, pictures, .. } => Some((text, pictures)),
        _ => None,
    });
    let waiting = notes::waiting(&p.dir, idle.then_some(t)).into_iter().map(|mut n| {
        let with = brief(&std::mem::take(&mut n.pictures));
        let mut v = json!(n);
        v["pictures"] = with;
        v
    });
    // The last words of the model that were an answer, and not said on the way to a command.
    let answer = t.records.iter().rev().find_map(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. }
            if m.status == ReplyStatus::Completed && m.tool_calls.is_empty() =>
        {
            Some(&m.text)
        }
        _ => None,
    });
    let needs = match t.terms() {
        _ if !idle => None,
        None => Some("folder"),
        Some(terms)
            if terms.route.spends_money() && Spend::of_all(t, &p.dir).is_ok_and(|s| s.estimate() == Ok(None)) =>
        {
            Some("cost")
        }
        Some(_) => None,
    };
    let context = Context::of(t);
    let was = t.terms().map(|t| &t.route);
    let file = t
        .terms()
        .and_then(|t| route_in(&home().ok()?.join(".config/skein"), &t.route.name, &p.role, Path::new(&t.folder)));
    json!({
        // It stays the same when the name changes.
        "id": t.id(),
        "name": name,
        "role": p.role,
        "away": is_away(&p.dir, t),
        "folder": t.terms().map(|t| &t.folder),
        "state": state,
        "detail": detail,
        "asked": asked.map(|a| a.0),
        "asked_with": brief(asked.map_or(&[], |a| a.1)),
        "answer": answer,
        "began_unix_ms": began,
        "changed_unix_ms": changed(&p.dir),
        // What has been seen with this. Not every record is an event.
        "records": t.records.len(),
        // Going on without new words would send a request again that may already count.
        "resend": t.last_call_unanswered(),
        // Whoever gets the next question, if he was not sent this thread before.
        "new_provider": t.terms().and_then(|terms| stranger(t, &terms.route)),
        "new_price": file.as_ref().and_then(|r| new_price(t, r)),
        // Its route, if the file says something else since that he has to accept first.
        "new_route": was.zip(file.as_ref()).and_then(|(r, now)| Some(json!({"name": r.name, "changes": r.changed(now)?}))),
        "effort_used": events::effort_used(t),
        "context_measured": context.measured,
        "context_estimated": context.estimated,
        "context_limit": file.as_ref().and_then(|r| r.context_tokens),
        // What he has to say before it goes on at all: `-C` or `--accept-unknown-cost`.
        "needs": needs,
        // What was said and nobody has read.
        "waiting": waiting.collect::<Vec<_>>(),
        "go_on": if idle { way_on(p, t, tail) } else { None },
    })
}

// ---- skein put-away ----

const AWAY: &str = "away";

/// It holds how many records there were. Once something happens in the thread, it is back.
fn is_away(dir: &Path, t: &Thread) -> bool {
    fs::read_to_string(dir.join(AWAY)).is_ok_and(|n| n == t.records.len().to_string())
}

pub fn put_away(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    if place.path.is_some() {
        return Err("this thread is not where Skein keeps threads, so it is on no list".into());
    }
    let (t, _) = journal::read(&place.dir)?;
    if journal::in_use(&place.dir)? {
        return Err(Fail::from("something works on this thread").hint(format!("skein show -f {}", place.typed())));
    }
    let file = place.dir.join(AWAY);
    fs::write(&file, t.records.len().to_string()).map_err(|e| Fail::failed(format!("{}: {e}", file.display())))?;
    Ok(0)
}

// ---- skein rm ----

/// Delete a thread for good: what was said, what commands printed and the draft of a next question.
/// What it cost was still paid, so that goes on being counted, and a request whose end is not on
/// record counts as unknown.
pub fn rm(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    let by_hand = |why: &str| Fail::failed(format!("{why}; you can delete its folder: {}", place.dir.display()));
    if place.path.is_some() || place.dir.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
        return Err(by_hand("this thread is not where Skein keeps threads"));
    }
    if let Some((lead, _)) = place.typed().rsplit_once('/').filter(|_| helpers::lead(&place.dir).is_some()) {
        // What it cost counts for the stop line of that thread.
        let hint = format!("skein rm {lead}");
        return Err(Fail::from("a helper is deleted with the thread that sent it").hint(hint));
    }
    if ![&place.name, &format!("{}:{}", place.role, place.name)].contains(&&g.operands[0]) {
        // The beginning of a name is enough to read a thread and too little to delete it.
        return Err(format!("nothing was deleted: write the whole name, {}", place.typed()).into());
    }
    delete(&place).map(|()| 0)
}

fn delete(place: &Place) -> Result<(), Fail> {
    let mut all = vec![place.clone()];
    for dir in helpers::of(&place.dir).into_iter().filter(|d| d.join(journal::FILE).is_file()) {
        all.push(Place { role: place.role.clone(), name: helpers::called(&dir), dir, path: None });
    }
    // Nothing goes before it is certain that all of it can, and that what it cost is kept.
    let (mut held, mut threads) = (Vec::new(), Vec::new());
    for p in &all {
        let by_hand = |why: &str| Fail::failed(format!("{why}; you can delete its folder: {}", p.dir.display()));
        let hold = follow::attend_briefly(&p.dir);
        held.push(hold.map_err(|e| Fail::from(e).hint(format!("skein stop {}", p.typed())))?);
        let (t, tail) = journal::read(&p.dir).map_err(|e| by_hand(&format!("what it cost cannot be read: {e}")))?;
        if let Tail::Corrupt { detail, .. } = tail {
            return Err(by_hand(&format!("what it cost cannot all be read: {detail}")));
        }
        threads.push(t);
    }
    threads.iter().try_for_each(crate::cost::keep).map_err(Fail::failed)?;
    let state = state_folder()?;
    for (p, t) in all.iter().zip(&threads) {
        let own = fs::canonicalize(&p.dir).map_err(|e| e.to_string())?;
        let (anchor, draft) = (state.join("anchors").join(t.id()), state.join("drafts").join(t.id()));
        // A copy of a thread has the same id, and these belong to the thread the anchor names.
        let owner = fs::read_to_string(&anchor).ok().and_then(|a| Some(a.split_once('\n')?.1.to_string()));
        if owner.is_none_or(|o| Path::new(&o) == own) {
            for beside in [&draft, &anchor] {
                match fs::remove_file(beside) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(Fail::failed(format!("{}: {e}", beside.display())));
                    }
                    _ => {}
                }
            }
        }
    }
    // In one step it is no thread any more. Whatever then stays behind goes the next time.
    let deleted = state.join("deleted");
    let bad = |e: std::io::Error| Fail::failed(format!("{}: {e}", deleted.display()));
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&deleted).map_err(bad)?;
    fs::rename(&place.dir, deleted.join(skein::durability::random_hex()?)).map_err(bad)?;
    for left in fs::read_dir(&deleted).map_err(bad)?.flatten() {
        fs::remove_dir_all(left.path()).map_err(bad)?;
    }
    Ok(())
}

// ---- skein list ----

/// In the order they were begun, which never changes.
fn all() -> Result<Vec<Value>, String> {
    let places = places()?;
    // Every record is read and checked as a whole, which a thousand threads would make him wait for.
    let hands = std::thread::available_parallelism().map_or(1, usize::from);
    let row = |p: &Place| look(p, &p.called_among(&places));
    let mut rows: Vec<Value> = std::thread::scope(|s| {
        let parts = places.chunks(places.len().div_ceil(hands).max(1));
        let parts: Vec<_> = parts.map(|part| s.spawn(move || part.iter().map(row).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    // Helpers after the one that sent them.
    let began: HashMap<String, Option<u64>> =
        rows.iter().map(|r| (r["name"].to_string(), r["began_unix_ms"].as_u64())).collect();
    rows.sort_by_cached_key(|r| {
        let name = r["name"].as_str().unwrap_or("");
        let top = name.split('/').next().unwrap_or("").to_string();
        let first = began.get(&json!(top).to_string()).copied().flatten();
        (first, top, name.contains('/'), r["began_unix_ms"].as_u64(), name.to_string())
    });
    Ok(rows)
}

/// A time here, to the minute.
pub fn when(unix_ms: u64) -> String {
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&((unix_ms / 1000) as _), &mut t);
        t
    };
    format!("{}-{:02}-{:02} {:02}:{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min)
}

pub fn list(g: &Given) -> Result<i32, Fail> {
    let mut rows = all()?;
    // A thread by its name, with its helpers. Without one, a helper is only shown while it works.
    let one = g.operands.first().map(|name| find(name)?.called().map_err(Fail::from)).transpose()?;
    let lead = |r: &Value| r["name"].as_str().and_then(|n| n.split_once('/')).map(|n| n.0.to_string());
    let everything = g.has("-a") && g.has("-j");
    rows.retain(|r| match (&one, lead(r)) {
        (Some(one), l) => r["name"] == **one || l.as_ref() == Some(one),
        (None, Some(_)) => everything || r["state"] == "working",
        (None, None) => g.has("-a") || r["away"] != true,
    });
    if g.has("-j") {
        return say(&format!("{}\n", json!({"skein_list": events::VERSION, "threads": rows})))
            .map(|()| 0)
            .map_err(Into::into);
    }
    let text = |r: &Value, k: &str| one_line(r[k].as_str().unwrap_or(""));
    let wide = rows.iter().map(|r| text(r, "name").len()).max().unwrap_or(0);
    let lines = rows.iter().map(|r| {
        let line = format!(
            "{:wide$}  {:8}  {}  {}",
            text(r, "name"),
            text(r, "state"),
            when(r["changed_unix_ms"].as_u64().unwrap_or(0)),
            text(r, "asked")
        );
        line.trim_end().to_string() + "\n"
    });
    say(&lines.collect::<String>())?;
    Ok(0)
}

// ---- skein search ----

pub fn search(g: &Given) -> Result<i32, Fail> {
    let wanted = g.operands[0].to_lowercase();
    if wanted.trim().is_empty() {
        return Err("the string is empty".into());
    }
    let (places, mut found) = (places()?, false);
    for p in &places {
        let name = p.called_among(&places);
        let t = match journal::read(&p.dir) {
            Ok((t, tail)) => {
                // While something works on it, a record can be half written.
                if let Some(detail) = part(&tail).filter(|_| journal::in_use(&p.dir) != Ok(true)) {
                    eprintln!("{}", Fail::from(format!("only a part of {name} could be searched: {detail}")));
                }
                t
            }
            Err(e) => {
                eprintln!("{}", Fail::from(format!("{name} could not be searched: {e}")));
                continue;
            }
        };
        let (mut teller, mut hits) = (Teller::default(), String::new());
        for event in t.records.iter().flat_map(|r| teller.tell(r)) {
            let texts = match &event {
                Event::Said { text, piped, .. } => [*text, piped.unwrap_or("")],
                Event::Reply { text, .. } => [*text, ""],
                Event::Tool { argument, .. } => [argument.as_deref().unwrap_or(""), ""],
                Event::ToolEnd { output, .. } => [output.as_str(), ""],
                Event::Failed { why } => [&**why, ""],
                _ => continue,
            };
            for line in texts.iter().flat_map(|t| t.lines()).filter(|l| l.to_lowercase().contains(&wanted)) {
                hits += &format!("{name}: {}\n", clean(line.trim()));
            }
        }
        found |= !hits.is_empty();
        say(&hits)?;
    }
    Ok(i32::from(!found))
}

// ---- skein show ----

/// Prints what it hears, one line for each event.
struct Printer<'a> {
    place: &'a Place,
    name: String,
    out: BufWriter<StdoutLock<'static>>,
    ending: Option<Ending>,
}

/// Nobody reads any more. That ends it without a word.
const GONE: &str = "gone";

impl Printer<'_> {
    fn line(&mut self, line: Line<impl serde::Serialize>) -> Result<(), String> {
        serde_json::to_writer(&mut self.out, &line)
            .map_err(std::io::Error::from)
            .and_then(|()| self.out.write_all(b"\n"))
            .map_err(lost)
    }
}

fn lost(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::BrokenPipe {
        GONE.to_string()
    } else {
        format!("standard output: {e}")
    }
}

impl Listener for Printer<'_> {
    fn hear(&mut self, t: &Thread, news: News) -> Result<(), String> {
        let line = |seq, at| (events::VERSION, t.id(), seq, at);
        let ((v, thread, seq, at), event) = match news {
            News::Event { seq, at, event } => {
                Ending::hear(&mut self.ending, &event);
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

    /// Whoever reads this has all of it while nothing more comes.
    fn stay(&mut self) -> bool {
        self.out.flush().is_ok()
    }
}

/// The events of a thread, then how it stands. With `on`, everything that follows as long as
/// something works on it, and how it stands then.
fn tell(place: &Place, on: bool) -> Result<i32, Fail> {
    let name = if place.path.is_some() { place.name.clone() } else { place.called()? };
    let mut p = Printer { place, name, out: BufWriter::new(std::io::stdout().lock()), ending: None };
    match follow::follow(&place.dir, 0, on, &mut p) {
        Err(e) if e == GONE => {
            // What is left in the buffer has nobody to go to.
            std::process::exit(0)
        }
        other => other?,
    }
    // A front end has been told why. The code is for whoever waits for the end.
    Ok(p.ending.filter(|_| on).map_or(0, |e| e.code()))
}

/// The answer to the last question, and nothing at all if there is none.
fn answer(place: &Place, wait: bool) -> Result<i32, Fail> {
    #[derive(Default)]
    struct Ear {
        words: String,
        ending: Option<Ending>,
        working: bool,
        damage: Option<String>,
    }
    impl Listener for Ear {
        fn hear(&mut self, _: &Thread, news: News) -> Result<(), String> {
            match news {
                News::Event { event, .. } => {
                    Ending::hear(&mut self.ending, &event);
                    if let Event::Reply { text, .. } = event {
                        self.words = text.to_string();
                    }
                }
                News::State { working, tail } => {
                    self.working = working?;
                    self.damage = part(&tail?).filter(|_| !self.working);
                }
                News::Partial { .. } => {}
            }
            Ok(())
        }
    }
    let mut ear = Ear::default();
    follow::follow(&place.dir, 0, wait, &mut ear).map_err(|e| kept(place, Fail::failed(e), false))?;
    if ear.working {
        return Err(Fail::failed("there is no answer yet").hint(format!("skein show -fl {}", place.typed())));
    }
    if let Some(detail) = ear.damage {
        // Something came after what can be read, so what can be read is not the last.
        return Err(
            Fail::failed(format!("the thread is damaged: {detail}")).hint(format!("skein show {}", place.typed()))
        );
    }
    ended(place, &ear.ending.ok_or(Fail::failed("nothing was asked in this thread"))?)?;
    say(&format!("{}\n", clean(ear.words.trim_end())))?;
    Ok(0)
}

/// Whoever hears that a helper is being sent may ask for it before it has begun.
fn await_helper(name: &str) {
    let Some((lead, helper)) = name.rsplit_once('/').filter(|n| check_name("name", n.1).is_ok()) else { return };
    let Ok(lead) = find(lead) else { return };
    for _ in 0..200 {
        if !helpers::is_coming(&lead.dir, helper) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub fn show(g: &Given) -> Result<i32, Fail> {
    if g.has("-f") {
        await_helper(&g.operands[0]);
    }
    let place = find(&g.operands[0])?;
    let (on, data) = (g.has("-f"), g.has("-j"));
    if let Some(page) = g.operands.get(1) {
        if on || data || g.has("-l") {
            return Err("a page is shown as it is, without options".into());
        }
        let t = journal::read(&place.dir)?.0;
        // Also as an answer writes it, with a line.
        let (file, line) = page.split_once(':').unwrap_or((page, "1"));
        let line = line.split('-').next().and_then(|n| n.parse::<usize>().ok()).filter(|&n| n > 0);
        let line = line.ok_or_else(|| Fail::from(format!("no line is called {}", one_line(page))))?;
        let (what, text) = skein::web::shown(file, &t.records)
            .ok_or_else(|| Fail::failed(format!("{} has read nothing it calls {}", place.typed(), one_line(file))))?;
        let all = text.lines().count();
        if line > all.max(1) {
            return Err(Fail::failed(format!("{file} has no line {line}, it ends with line {all}")));
        }
        what.iter().for_each(|w| note(&format!("  {}", one_line(w))));
        let rest = text.split_inclusive('\n').skip(line - 1).collect::<String>();
        say(&format!("{rest}\n"))?;
        return Ok(0);
    }
    if data && g.has("-l") {
        return Err("-j and -l do not go together".into());
    }
    if v1::exists(&place.dir) {
        if !data {
            return Err(Fail::from("this thread is in an old format").hint(format!("skein show -j {}", place.typed())));
        }
        return say(&format!("{}\n", journal::export(&place.dir)?)).map(|()| 0).map_err(Into::into);
    }
    if data {
        return tell(&place, on);
    }
    if g.has("-l") {
        return answer(&place, on);
    }
    let name = place.path.clone().map_or_else(|| place.called(), Ok)?;
    app(&[if on { "follow" } else { "show" }, &name])
}

// ---- skein diff, skein undo ----

/// What `undo` would take back, as a patch.
pub fn diff(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    // If Skein was killed, what that left is found now. While it works, what is on record will do.
    if let Ok((_held, mut j)) = take(&place) {
        changes::recover(&mut j).map_err(Fail::failed)?;
    }
    let t = journal::read(&place.dir)?.0;
    let none = || Fail::failed("this thread has changed no files");
    let terms = t.terms().ok_or_else(none)?;
    let work = changes::last(&t.records, Path::new(&terms.folder)).ok_or_else(none)?;
    if !work.asked.is_empty() {
        note(&format!("  for “{}”", one_line(&work.asked)));
    }
    note(&format!("  {}", one_line(&work.standing(Path::new(&terms.folder)))));
    beside(&work, Path::new(&terms.folder));
    let patch: String = work.files.iter().map(|c| c.unified(&place.dir, &terms.folder)).collect();
    // For a program it stays what it is, so that patch(1) takes it.
    say(&if std::io::stdout().is_terminal() { clean(&patch) } else { patch })?;
    Ok(0)
}

/// What undo leaves as it is.
fn beside(work: &changes::Work, folder: &Path) {
    if !work.ignored.is_empty() {
        note(&format!("  not followed, so undo leaves it: {}", one_line(&below(&work.ignored, folder))));
    }
    if !work.lost.is_empty() {
        note(&format!(
            "  deleted and not followed, so undo can't bring it back: {}",
            one_line(&below(&work.lost, folder))
        ));
    }
    if let Some(later) = &work.later {
        note(&format!("  about a later turn nothing is known: {}", one_line(later)));
    }
}

pub fn undo(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    let (_held, mut j) = take(&place)?;
    let (work, done) = changes::undo(&mut j).map_err(|e| match place.typed().rsplit_once('/') {
        Some((lead, _)) if e == changes::FOR_LEAD => Fail::from(e).hint(format!("skein undo {lead}")),
        _ => Fail::failed(e),
    })?;
    for what in &done {
        say(&format!("{}\n", one_line(what)))?;
    }
    beside(&work, &j.thread().terms().map_or(PathBuf::new(), |t| PathBuf::from(&t.folder)));
    Ok(0)
}

// ---- skein shorten ----

/// Send no more of what the commands so far have printed. It stays on record and in sight.
pub fn shorten(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    let (_held, mut j) = take(&place)?;
    let was = Context::of(j.thread());
    // A model that takes no pictures cannot go on with one, however small it is.
    if !was.can_be_shortened() && !j.thread().shows_pictures() {
        return Err(Fail::failed("commands have printed too little here for this to make room; begin a new thread"));
    }
    j.append(Record::Shortened { kept: None }).map_err(Fail::failed)?;
    let route = j.thread().terms().map(|t| t.route.name.clone());
    let limit = route.and_then(|r| context_limit(&home().ok()?.join(".config/skein"), &r));
    say(&format!("{}\n", Context::of(j.thread()).words(limit)))?;
    let cached = |r: &Record| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } => m.cached_tokens.is_some_and(|n| n > 0),
        _ => false,
    };
    if j.thread().records.iter().any(cached) {
        note("The provider's cache holds only up to the first output left out. The next request sends the rest anew.");
    }
    Ok(0)
}

// ---- skein stop ----

/// Ask the work to end, and wait until it has. A lead takes along those it waits for. After that there
/// may still be helpers that he asked something himself.
pub fn stop(g: &Given) -> Result<i32, Fail> {
    let place = find(&g.operands[0])?;
    let mut any = false;
    for dir in std::iter::once(place.dir.clone()).chain(helpers::of(&place.dir)) {
        let Some(end) = follow::ask_to_stop(&dir).map_err(Fail::failed)? else { continue };
        any = true;
        if !end.wait(Duration::from_secs(10)).map_err(Fail::failed)? {
            return Err(Fail::failed("it was asked to stop and has not ended yet"));
        }
    }
    if !any {
        return Err(Fail::failed("nothing was running"));
    }
    let left = notes::waiting(&place.dir, journal::read(&place.dir).ok().map(|r| r.0).as_ref()).len();
    if left > 0 {
        let name = place.typed();
        note(&format!(
            "  {left} of your messages were not read. They go along when you go on, unless: skein unsend {name}"
        ));
    }
    Ok(0)
}
