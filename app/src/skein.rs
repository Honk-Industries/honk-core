//! The real world: what `skein` prints when it is asked, and what it does when it is told. Nothing
//! here opens a thread's files.
//!
//! The desk is as it was when it was looked at. Only the open conversation is followed, by one
//! `skein show -fj` that ends with the work, with the conversation or with this program.

use crate::event::{now, Act, Did, Ev, Event, Fact, Ms, World};
use crate::real::{self, Story};
use crate::term;
use crate::text::one_line;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

/// What can be done here. The other words of `VERBS` come when Skein can do them.
const KNOWN: &[&str] =
    &["ask", "show", "list", "search", "stop", "retry", "cost", "refs", "copy", "goose", "help", "quit"];
const OTHER_VERSION: &str = "this `skein` is another version than its application";

struct Assignment {
    name: String,
    role: String,
    asked: String,
    answer: String,
    began: Ms,
    fact: Fact,
    /// The whole of it, once it was needed.
    all: Option<Story>,
}

/// One `skein show -fj`.
struct Follower {
    name: String,
    child: Child,
    heard: Receiver<Result<Value, String>>,
}

impl Drop for Follower {
    /// That ends the following, not the work.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A thread's name, what was known when it was asked for, and what came.
type Coming = (String, Fact, Result<Assignment, String>);

pub struct Skein {
    program: PathBuf,
    asked_at: Ms,
    all: Vec<Assignment>,
    follower: Option<Follower>,
    coming: Option<Receiver<Coming>>,
    /// Those that could not be read for a search, with the reason.
    unread: HashMap<String, String>,
}

impl Skein {
    /// `skein` stands beside this program. Another one from the PATH could be another version.
    pub fn open() -> Result<Self, String> {
        let mut s = Self::empty()?;
        s.look()?;
        Ok(s)
    }

    fn empty() -> Result<Self, String> {
        let me = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("where am I: {e}"))?;
        Ok(Self {
            program: me.with_file_name("skein"),
            asked_at: 0,
            all: Vec::new(),
            follower: None,
            coming: None,
            unread: HashMap::new(),
        })
    }

    fn missing(&self) -> Vec<String> {
        self.all
            .iter()
            .filter(|a| a.all.is_none() && !self.unread.contains_key(&a.name))
            .map(|a| a.name.clone())
            .collect()
    }

    fn get(&self, who: &str) -> Option<&Assignment> {
        self.all.iter().find(|a| a.name == who)
    }

    fn put(&mut self, new: Assignment) {
        match self.all.iter_mut().find(|a| a.name == new.name) {
            Some(old) => *old = new,
            None => self.all.push(new),
        }
    }

    /// One thread and no other, for whoever wants it as text. `on`: and what follows. Its name.
    pub fn one(who: &str, on: bool) -> Result<(Self, String), String> {
        let mut s = Self::empty()?;
        let mut a = if on {
            let (a, f) = s.listen_to(who)?;
            s.follower = Some(f);
            a
        } else {
            read(&s.program, who)?
        };
        // In the shell, the way on is a command.
        a.fact.here = false;
        let name = a.name.clone();
        s.put(a);
        Ok((s, name))
    }

    /// Waits for more about the one that is followed. At the end, the exit code that says how it
    /// went.
    pub fn wait_for_more(&mut self) -> Result<Option<i32>, String> {
        let Some(f) = &self.follower else { return Ok(Some(0)) };
        let (name, first) = (f.name.clone(), f.heard.recv());
        let Ok(first) = first else {
            let end = self.follower.take().map(|mut f| f.child.wait());
            return Ok(Some(end.and_then(Result::ok).and_then(|s| s.code()).unwrap_or(1)));
        };
        self.hear(&name, &first?)?;
        while let Some(Ok(more)) = self.follower.as_ref().map(|f| f.heard.try_recv()) {
            self.hear(&name, &more?)?;
        }
        Ok(None)
    }

    /// Everything of a conversation so far, and whoever tells what follows.
    fn listen_to(&self, who: &str) -> Result<(Assignment, Follower), String> {
        let mut child = Command::new(&self.program)
            .args(["show", "-fj", who])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.program.display()))?;
        let (tx, heard) = channel();
        if let (Some(out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) {
            std::thread::spawn(move || {
                for line in BufReader::new(out).split(b'\n') {
                    let line = line.map_err(|e| e.to_string()).and_then(|l| {
                        serde_json::from_slice(&l)
                            .map_err(|e| format!("`skein show` did not print what this program understands: {e}"))
                    });
                    if tx.send(line).is_err() {
                        return;
                    }
                    term::nudge();
                }
                let mut why = String::new();
                if err.read_to_string(&mut why).is_ok() && !why.trim().is_empty() {
                    let _ = tx.send(Err(reason(&why)));
                }
                drop(tx);
                term::nudge();
            });
        }
        let mut f = Follower { name: String::new(), child, heard };
        // Up to where it says how things stand, there is nothing worth showing.
        let mut told = Vec::new();
        loop {
            let v =
                f.heard.recv().map_err(|_| format!("`skein show {who}` ended before it said how things stand"))??;
            let last = v["event"] == "state";
            told.push(v);
            if last {
                break;
            }
        }
        let mut a = conversation(told)?;
        a.fact.live = a.fact.state == "working";
        f.name.clone_from(&a.name);
        Ok((a, f))
    }

    /// The one that is open from here on.
    fn follow(&mut self, who: &str) -> Result<(), String> {
        self.leave();
        let (a, f) = self.listen_to(who)?;
        self.unread.remove(who);
        self.follower = a.fact.live.then_some(f);
        self.put(a);
        Ok(())
    }

    /// One line of the conversation that is followed.
    fn hear(&mut self, who: &str, v: &Value) -> Result<(), String> {
        let Some(old) = self.all.iter_mut().find(|a| a.name == who) else { return Ok(()) };
        if v["event"] != "state" {
            old.fact.beats += u32::from(v["event"] == "partial");
            return old.all.as_mut().map_or(Ok(()), |s| s.hear(v));
        }
        let mut new = assignment(v)?;
        new.all = old.all.take();
        if let Some(story) = &mut new.all {
            remark(story, &new.fact);
        }
        *old = new;
        Ok(())
    }

    /// `patience`: wait that long for each line. Without it, only what is there already.
    fn listen(&mut self, patience: Option<Duration>) -> Result<(), String> {
        while let Some(f) = &self.follower {
            let name = f.name.clone();
            let line = match patience {
                Some(p) => f.heard.recv_timeout(p).ok(),
                None => match f.heard.try_recv() {
                    Err(TryRecvError::Empty) => return Ok(()),
                    other => other.ok(),
                },
            };
            let done = match line {
                Some(line) => line.and_then(|v| self.hear(&name, &v)).map(|()| false),
                None => Ok(true),
            };
            if done != Ok(false) {
                self.leave();
                return done.map(|_| ());
            }
        }
        Ok(())
    }

    /// The name of the thread that has it now. The words go through a pipe, so they are in no list
    /// of processes.
    fn tell(&self, args: &[&str], words: &str) -> Result<String, String> {
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(if words.is_empty() { Stdio::null() } else { Stdio::piped() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.program.display()))?;
        if let Some(mut to) = child.stdin.take() {
            // If it did not want them, it says why.
            let _ = to.write_all(words.as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(reason(&String::from_utf8_lossy(&out.stderr)));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

/// What an error of `skein` says. What it suggests after that is for the shell.
fn reason(said: &str) -> String {
    let said = one_line(said.trim().lines().last().unwrap_or("`skein` failed and did not say why"));
    let said = said.strip_prefix("skein: ").unwrap_or(&said);
    said.rsplit_once("; try: ").map_or(said, |(why, _)| why).to_string()
}

fn ask(program: &Path, args: &[&str]) -> Result<Vec<Value>, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", program.display()))?;
    if !out.status.success() {
        return Err(reason(&String::from_utf8_lossy(&out.stderr)));
    }
    let lines = serde_json::Deserializer::from_slice(&out.stdout).into_iter::<Value>();
    lines
        .collect::<Result<_, _>>()
        .map_err(|e| format!("skein {} did not print what this program understands: {e}", args.join(" ")))
}

/// All of a conversation as it is now.
fn read(program: &Path, name: &str) -> Result<Assignment, String> {
    conversation(ask(program, &["show", "-j", name])?)
}

/// From the lines that tell of it. The last one says how it stands.
fn conversation(mut told: Vec<Value>) -> Result<Assignment, String> {
    let state = told.pop().filter(|v| v["v"] == real::VERSION && v["event"] == "state").ok_or(OTHER_VERSION)?;
    let mut a = assignment(&state)?;
    let mut story = Story::new(&a.name, a.began);
    for v in &told {
        story.hear(v)?;
    }
    if a.asked.is_empty() {
        story.events = a.known();
    }
    remark(&mut story, &a.fact);
    a.all = Some(story);
    Ok(a)
}

/// What the state says that no event does.
fn remark(story: &mut Story, fact: &Fact) {
    story.seq = fact.records;
    let (why, way) = match fact.state.as_str() {
        "damaged" => (format!("The record is damaged: {}", fact.detail), "What stands above could still be read."),
        // It may be going on, so nothing here says that it ended.
        "unknown" => {
            (format!("Unknown: {}", fact.detail), "What stands above is recorded so far. It may still be going on.")
        }
        _ => return,
    };
    story.put(Ev::Failed { why, way: way.into() });
}

const STATES: &[&str] = &["working", "finished", "failed", "stopped", "damaged", "unknown"];

/// Everything has to be there. What is missing would otherwise be shown as something it is not.
fn assignment(v: &Value) -> Result<Assignment, String> {
    let bad = |k: &str| format!("`skein` said nothing this program understands about {k:?} of a thread");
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
    let some = |k: &str| or_null(k).map(|t| Some(t).filter(|t| !t.is_empty()));
    let (go_on, needs) = (some("go_on")?, some("needs")?);
    let folder = Some(or_null("folder")?).filter(|f| !f.is_empty());
    // What needs a word about a folder or about money is said in the shell, where it is explained.
    let here =
        folder.is_some() && needs.is_none() && ["finished", "failed", "stopped", "damaged"].contains(&state.as_str());
    let resend = v["resend"].as_bool().ok_or_else(|| bad("resend"))?;
    let records = v["records"].as_u64().ok_or_else(|| bad("records"))?;
    let fact = Fact {
        state,
        detail: or_null("detail")?,
        go_on,
        needs,
        changed,
        asked: now(),
        folder,
        here,
        resend,
        records,
        live: false,
        beats: 0,
    };
    Ok(Assignment {
        name: text("name").ok().filter(|n| !n.is_empty()).ok_or_else(|| bad("name"))?,
        role: text("role")?,
        asked: or_null("asked")?,
        answer: or_null("answer")?,
        began: began.min(now()),
        fact,
        all: None,
    })
}

/// Whether two looks at one thread saw the same.
fn same(a: &Fact, b: &Fact) -> bool {
    (&a.state, &a.detail, a.changed) == (&b.state, &b.detail, b.changed)
}

impl Assignment {
    /// What the desk knows of it, as long as nobody has asked for more.
    fn known(&self) -> Vec<Event> {
        let role = format!("role {}", self.role);
        let mut out = vec![
            Ev::Open {
                title: self.asked.clone(),
                role: role.clone(),
                route: String::new(),
                reach: role,
                question: None,
                timed: false,
            },
            Ev::Turn,
        ];
        if !self.answer.is_empty() {
            out.push(Ev::Text(self.answer.clone()));
        }
        out.into_iter().map(|ev| Event { at: self.began, who: self.name.clone(), ev }).collect()
    }
}

impl World for Skein {
    fn events(&self) -> Vec<Event> {
        self.all.iter().flat_map(|a| a.all.as_ref().map_or_else(|| a.known(), Story::told)).collect()
    }

    fn act(&mut self, act: Act) -> Result<Did, String> {
        if let Some(why) = self.refuses(&act) {
            return Err(why);
        }
        let seen = |s: &Self, who: &str| s.get(who).and_then(|a| a.all.as_ref()).map_or(0, |s| s.seq).to_string();
        let (done, who) = match &act {
            Act::Start { name, text } => {
                (self.tell(&["ask", "-d", "--typed", "--after", "0", "-n", name, "-"], text), name)
            }
            Act::Tell { who, text, .. } => {
                (self.tell(&["reply", "-d", "--typed", "--after", &seen(self, who), who, "-"], text), who)
            }
            Act::Again { who } => (self.tell(&["retry", "-d", "--after", &seen(self, who), who], ""), who),
            Act::Stop { who } => (ask(&self.program, &["stop", who]).map(|_| who.clone()), who),
            _ => return Ok(Did { at: now(), id: String::new(), act }),
        };
        let who = who.clone();
        let name = done.inspect_err(|_| {
            // Something is not as it stands on the screen.
            let _ = self.look();
            let _ = self.need(&who, true);
        })?;
        if matches!(act, Act::Stop { .. }) && self.follower.as_ref().is_some_and(|f| f.name == who) {
            // The last words of the work are on their way.
            self.listen(Some(Duration::from_secs(1)))?;
        } else {
            // It is on record. If it cannot be shown just now, looking again will say why.
            let _ = self.follow(&name);
        }
        let act = if let Act::Start { text, .. } = act { Act::Start { name, text } } else { act };
        Ok(Did { at: now(), id: String::new(), act })
    }

    fn fact(&self, who: &str) -> Option<&Fact> {
        self.get(who).map(|a| &a.fact)
    }

    fn wake(&mut self) -> Result<bool, String> {
        let mut other = false;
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
                    other = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.coming = None,
            }
        }
        self.listen(None).map(|()| other)
    }

    fn look(&mut self) -> Result<(), String> {
        let all = ask(&self.program, &["list", "-j"])?;
        let v = all.first().unwrap_or(&Value::Null);
        let list = v["threads"].as_array().filter(|_| v["skein_list"] == 1).ok_or(OTHER_VERSION)?;
        let mut all = list.iter().map(assignment).collect::<Result<Vec<_>, _>>()?;
        self.leave();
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
        self.listen(None)?;
        let followed = self.follower.as_ref().is_some_and(|f| f.name == who);
        let known = self.get(who).is_none_or(|a| a.all.is_some());
        if followed || (known && !anew) {
            Ok(())
        } else {
            self.follow(who)
        }
    }

    fn leave(&mut self) {
        let Some(f) = self.follower.take() else { return };
        if let Some(a) = self.all.iter_mut().find(|a| a.name == f.name) {
            (a.fact.live, a.fact.asked) = (false, now());
        }
    }

    fn need_all(&mut self) {
        let missing = self.missing();
        if missing.is_empty() || self.coming.is_some() {
            return;
        }
        let known: Vec<(String, Fact)> =
            self.all.iter().filter(|a| missing.contains(&a.name)).map(|a| (a.name.clone(), a.fact.clone())).collect();
        let (tx, rx) = channel();
        let program = self.program.clone();
        self.coming = Some(rx);
        std::thread::spawn(move || {
            for (name, fact) in known {
                let got = read(&program, &name);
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
        let who = match act {
            Act::Start { .. } | Act::Stop { .. } | Act::Seen { .. } => return None,
            Act::Tell { who, .. } | Act::Again { who } => who,
            _ => return Some("That cannot be done from here yet.".into()),
        };
        let fact = self.fact(who)?;
        if fact.here {
            return None;
        }
        Some(match (fact.state.as_str(), fact.needs.as_deref(), act) {
            ("working", ..) => format!("{who} is at work. Your words stay here, not sent, until it is done."),
            ("unknown", ..) => "Something may be working on it now.".into(),
            (_, Some("folder"), _) => {
                format!("It is not on record which folder {who} is about. In the shell, reply -C names one.")
            }
            (_, Some("cost"), Act::Tell { text, .. }) => format!(
                "What it cost is unknown. In the shell: skein reply --accept-unknown-cost {who} '{}'",
                text.replace('\'', "'\\''")
            ),
            _ => match &fact.go_on {
                Some(command) => format!("Not from here. In the shell: {command}"),
                None => "Nothing can be added to it any more.".into(),
            },
        })
    }

    fn knows(&self, verb: &str) -> bool {
        KNOWN.contains(&verb)
    }

    fn folder(&self) -> Option<String> {
        std::env::current_dir().ok()?.to_str().map(real::short)
    }
}
