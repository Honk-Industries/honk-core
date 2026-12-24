//! The real world: what `skein` prints when it is asked. Nothing here opens a thread's files, and
//! nothing here can change one.

use crate::event::{now, Act, Did, Ev, Event, Fact, Ms, World};
use crate::real::{self, Story};
use crate::term;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// What can be done here. The other words of `VERBS` come when Skein can do them.
const KNOWN: &[&str] = &["desk", "open", "turns", "cost", "all", "refs", "find", "copy", "goose", "help", "leave"];

struct Assignment {
    name: String,
    role: String,
    asked: String,
    answer: String,
    began: Ms,
    fact: Fact,
    /// The whole of it, once it was needed.
    all: Option<Vec<Event>>,
}

pub struct Skein {
    program: PathBuf,
    asked_at: Ms,
    all: Vec<Assignment>,
    /// What was known when it was asked for, and what came.
    coming: Option<Receiver<(String, Fact, Result<Assignment, String>)>>,
    /// Those that could not be read for a search, with the reason.
    unread: HashMap<String, String>,
}

impl Skein {
    /// `skein` stands beside this program. Another one from the PATH could be another version.
    pub fn open() -> Result<Self, String> {
        let me = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("where am I: {e}"))?;
        let mut s = Self { program: me.with_file_name("skein"), asked_at: 0, all: Vec::new(), coming: None, unread: HashMap::new() };
        s.look()?;
        Ok(s)
    }

    /// For commands, which have nothing else to do.
    pub fn read_all(&mut self) -> Vec<(String, String)> {
        let names = self.missing();
        names.into_iter().filter_map(|n| self.need(&n, false).err().map(|e| (n, e))).collect()
    }

    fn missing(&self) -> Vec<String> {
        self.all.iter().filter(|a| a.all.is_none() && !self.unread.contains_key(&a.name)).map(|a| a.name.clone()).collect()
    }

    fn put(&mut self, new: Assignment) {
        match self.all.iter_mut().find(|a| a.name == new.name) {
            Some(old) => *old = new,
            None => self.all.push(new),
        }
    }
}

fn ask(program: &Path, args: &[&str]) -> Result<Vec<Value>, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", program.display()))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(crate::text::one_line(why.trim().trim_start_matches("ERROR: ")));
    }
    let lines = serde_json::Deserializer::from_slice(&out.stdout).into_iter::<Value>();
    lines.collect::<Result<_, _>>().map_err(|e| format!("skein {} did not print what this program understands: {e}", args.join(" ")))
}

fn open(program: &Path, name: &str) -> Result<Assignment, String> {
    let mut lines = ask(program, &["open", name, "--json"])?;
    // The last one says how it stands.
    let state = lines.pop().filter(|v| v["v"] == real::VERSION && v["event"] == "state").ok_or("this `skein` is another version than its application")?;
    let mut a = assignment(&state)?;
    let mut story = Story::new(name, a.began);
    // Text that is still being written is not on record, and this page does not follow it.
    for v in lines.iter().filter(|v| v["event"] != "partial") {
        story.hear(v)?;
    }
    // Before anything was said there is nothing to tell.
    let mut events = if a.asked.is_empty() { a.known() } else { story.events };
    let last = match a.fact.state.as_str() {
        "damaged" => Some((format!("The record is damaged: {}", a.fact.detail), "What stands above could still be read.")),
        // It may be going on, so nothing here says that it ended.
        "unknown" => Some((format!("Unknown: {}", a.fact.detail), "What stands above is recorded so far. It may still be going on.")),
        _ => None,
    };
    if let Some((why, way)) = last {
        let at = events.last().map_or(a.began, |e| e.at);
        events.push(Event { at, who: a.name.clone(), ev: Ev::Failed { why, way: way.into() } });
    }
    a.all = Some(events);
    Ok(a)
}

const STATES: &[&str] = &["working", "finished", "failed", "stopped", "damaged", "unknown"];

/// Everything has to be there. What is missing would otherwise be shown as something it is not.
fn assignment(v: &Value) -> Result<Assignment, String> {
    let bad = |k: &str| format!("`skein` said nothing this program understands about {k:?} of an assignment");
    let text = |k: &str| v[k].as_str().map(str::to_string).ok_or_else(|| bad(k));
    let or_null = |k: &str| match v.get(k) {
        Some(Value::Null) => Ok(String::new()),
        _ => text(k),
    };
    let state = text("state").ok().filter(|s| STATES.contains(&s.as_str())).ok_or_else(|| bad("state"))?;
    let changed = v["changed_unix_ms"].as_u64().ok_or_else(|| bad("changed_unix_ms"))?;
    let began = match v.get("began_unix_ms") {
        Some(Value::Null) => changed,
        other => other.and_then(Value::as_u64).ok_or_else(|| bad("began_unix_ms"))?,
    };
    let way = |w: &Value| Some((w["command"].as_str()?.to_string(), w["note"].as_str()?.to_string()));
    let go_on = v["go_on"].as_array().and_then(|l| l.iter().map(way).collect()).ok_or_else(|| bad("go_on"))?;
    let fact = Fact { state, detail: or_null("detail")?, go_on, changed, asked: now() };
    Ok(Assignment { name: text("name").ok().filter(|n| !n.is_empty()).ok_or_else(|| bad("name"))?, role: text("role")?, asked: or_null("asked")?, answer: or_null("answer")?, began: began.min(now()), fact, all: None })
}

/// Whether two looks at one thread saw the same.
fn same(a: &Fact, b: &Fact) -> bool {
    (&a.state, &a.detail, a.changed) == (&b.state, &b.detail, b.changed)
}

impl Assignment {
    /// What the desk knows of it, as long as nobody has asked for more.
    fn known(&self) -> Vec<Event> {
        let role = format!("role {}", self.role);
        let mut out = vec![Ev::Open { title: self.asked.clone(), role: role.clone(), route: String::new(), reach: role, question: None, timed: false }, Ev::Turn];
        if !self.answer.is_empty() {
            out.push(Ev::Text(self.answer.clone()));
        }
        out.into_iter().map(|ev| Event { at: self.began, who: self.name.clone(), ev }).collect()
    }
}

impl World for Skein {
    fn events(&self) -> Vec<Event> {
        self.all.iter().flat_map(|a| a.all.clone().unwrap_or_else(|| a.known())).collect()
    }

    fn act(&mut self, act: Act) -> Result<Did, String> {
        Err(self.refuses(&act).unwrap_or_else(|| "Nothing can be done from here yet.".into()))
    }

    fn fact(&self, who: &str) -> Option<&Fact> {
        self.all.iter().find(|a| a.name == who).map(|a| &a.fact)
    }

    fn wake(&mut self) -> Result<(), String> {
        while let Some(coming) = &self.coming {
            match coming.try_recv() {
                // It was asked for a while ago. What is known by now may be newer.
                Ok((name, asked_for, got)) => {
                    if !self.all.iter().any(|o| o.name == name && o.all.is_none() && same(&o.fact, &asked_for)) {
                        continue;
                    }
                    match got {
                        Ok(a) => self.put(a),
                        Err(e) => {
                            self.unread.insert(name, e);
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.coming = None,
            }
        }
        Ok(())
    }

    fn look(&mut self) -> Result<(), String> {
        let all = ask(&self.program, &["desk", "--json"])?;
        let v = all.first().unwrap_or(&Value::Null);
        let list = v["assignments"].as_array().filter(|_| v["skein_desk"] == 1).ok_or("this `skein` is another version than its application")?;
        let mut all = list.iter().map(assignment).collect::<Result<Vec<_>, _>>()?;
        for a in &mut all {
            // What was read stays, if nothing has changed since.
            if let Some(old) = self.all.iter_mut().find(|o| o.name == a.name && same(&o.fact, &a.fact)) {
                a.all = old.all.take();
            }
        }
        (self.all, self.asked_at) = (all, now());
        self.unread.clear();
        Ok(())
    }

    fn looked(&self) -> Option<Ms> {
        Some(self.asked_at)
    }

    fn need(&mut self, who: &str, anew: bool) -> Result<(), String> {
        if anew || self.all.iter().any(|a| a.name == who && a.all.is_none()) {
            let a = open(&self.program, who)?;
            self.unread.remove(who);
            self.put(a);
        }
        Ok(())
    }

    fn need_all(&mut self) {
        let missing = self.missing();
        if missing.is_empty() || self.coming.is_some() {
            return;
        }
        let known: Vec<(String, Fact)> = self.all.iter().filter(|a| missing.contains(&a.name)).map(|a| (a.name.clone(), a.fact.clone())).collect();
        let (tx, rx) = channel();
        let program = self.program.clone();
        self.coming = Some(rx);
        std::thread::spawn(move || {
            for (name, fact) in known {
                let got = open(&program, &name);
                if tx.send((name, fact, got)).is_err() {
                    return;
                }
            }
            drop(tx);
            term::nudge();
        });
    }

    fn is_reading(&self) -> bool {
        self.coming.is_some()
    }

    fn unread(&self) -> usize {
        self.unread.len()
    }

    fn refuses(&self, act: &Act) -> Option<String> {
        // The last way is the one that takes his words.
        let shell = |who: &str| match self.fact(who).and_then(|f| f.go_on.last()) {
            Some((command, _)) => format!("In the shell: {command}"),
            None => "Something may be working on it now.".to_string(),
        };
        Some(match act {
            Act::Tell { who, .. } => format!("Nothing can be sent from here yet. {}", shell(who)),
            Act::Start { .. } => "Nothing can be started from here yet. In the shell: skein ask \"...\"".into(),
            _ => "That cannot be done from here yet.".into(),
        })
    }

    fn knows(&self, verb: &str) -> bool {
        KNOWN.contains(&verb)
    }

    fn listens(&self) -> bool {
        false
    }
}
