//! The real world: what `skein` prints when it is asked, and what it does when it is told. Nothing
//! here opens a thread's files.
//!
//! The desk is as it was when it was looked at. Only the open conversation is followed, and the helpers
//! it has at work: each by one `skein show -fj` that ends with the work, with the conversation or with
//! this program.

use crate::event::{now, Act, Choice, Did, Ev, Event, Fact, Ms, World};
use crate::picture;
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
const KNOWN: &[&str] = &[
    "ask", "show", "list", "search", "stop", "retry", "model", "role", "effort", "cost", "diff", "undo", "refs",
    "shorten", "copy", "helpers", "name", "fork", "put-away", "rm", "with", "later", "unsend", "goose", "help", "quit",
];
const OTHER_VERSION: &str = "this `skein` is another version than its application";

struct Assignment {
    /// Stays the same when the name changes. Empty if the record cannot be read.
    id: String,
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
    /// What has come of a helper that is still being told from its beginning.
    told: Option<Vec<Value>>,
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
    /// The same for each helper it has at work.
    helpers: Vec<Follower>,
    coming: Option<Receiver<Coming>>,
    /// Work that he left while it went on, with the last that was heard of how it stands.
    away: Vec<(Follower, String)>,
    /// What of that has ended since, and how, until he looks.
    ended: Vec<(String, String)>,
    /// Those that could not be read for a search, with the reason.
    unread: HashMap<String, String>,
    /// The models a new thread can begin with, and the one he chose for the next.
    fresh: Result<Vec<Choice>, String>,
    chosen: Option<String>,
    pinned: Option<String>,
    role: Option<String>,
    roles: Vec<Choice>,
    /// What a new thread may read and is told, as he was last shown its beginning.
    may: Option<String>,
    /// Those of the thread for which he is choosing.
    routes: (String, Vec<Choice>),
}

/// As in Skein: the word for no effort of one's own.
pub const UNPINNED: &str = "default";

/// What he has typed and not sent, one file for each thread, and what he chose for a new one.
const DRAFTS: &str = ".local/state/skein/drafts";
const NEW: &str = "new";
const NEW_MODEL: &str = "new.model";
const NEW_EFFORT: &str = "new.effort";
const NEW_ROLE: &str = "new.role";
/// What a thread is in if he says nothing else, as in Skein.
const ROLE: &str = "look";

fn drafts() -> Result<PathBuf, String> {
    Ok(PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?).join(DRAFTS))
}

fn kept(file: &str) -> String {
    drafts().ok().and_then(|d| std::fs::read_to_string(d.join(file)).ok()).unwrap_or_default()
}

/// Whole or not at all. Nothing to keep leaves no file.
fn keep(file: &str, text: &str) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let (dir, private) = (drafts()?, 0o600);
    let to = dir.join(file);
    let done = if text.is_empty() {
        std::fs::remove_file(&to).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        let part = dir.join(format!("{file}.{}", std::process::id()));
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).and_then(|()| {
            let how = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(private).open(&part);
            how?.write_all(text.as_bytes())?;
            std::fs::rename(&part, &to)
        })
    };
    done.map_err(|e| format!("What you typed could not be kept: {}: {e}", to.display()))
}

/// For a new thread, `role` and `pinned` are the role and the effort he chose for it.
fn choices(program: &Path, who: &str, role: Option<&str>, pinned: Option<&str>) -> Result<Vec<Choice>, String> {
    let who = Some(who).filter(|w| !w.is_empty()).into_iter();
    let args: Vec<&str> = ["model", "-j"]
        .into_iter()
        .chain(role.iter().flat_map(|r| ["-r", r]))
        .chain(pinned.iter().flat_map(|e| ["-e", e]))
        .chain(who)
        .collect();
    let all = ask(program, &args)?;
    let v = all.first().unwrap_or(&Value::Null);
    let list = v["routes"].as_array().filter(|_| v["skein_model"] == 1).ok_or(OTHER_VERSION)?;
    let some = |v: &Value| v.as_str().map(str::to_string);
    let level = |l: &Value| Some((some(&l["level"])?, some(&l["note"])?, l["counts"].as_bool()?));
    let one = |r: &Value| {
        Some(Choice {
            name: some(&r["name"])?,
            about: some(&r["about"]).or(some(&r["trouble"]))?,
            brief: some(&r["brief"]).unwrap_or_default(),
            current: r["current"].as_bool()?,
            goes_by: r["goes_by"].as_bool()?,
            levels: r["levels"].as_array()?.iter().map(level).collect::<Option<_>>()?,
            new_provider: some(&r["new_provider"]),
            changed: some(&r["changed"]),
            trouble: some(&r["trouble"]),
            project: false,
        })
    };
    list.iter().map(|r| one(r).ok_or(OTHER_VERSION.to_string())).collect()
}

fn roles(program: &Path, folder: Option<&str>) -> Result<Vec<Choice>, String> {
    let all = ask_in(folder, program, &["role", "-j"])?;
    let v = all.first().unwrap_or(&Value::Null);
    let list = v["roles"].as_array().filter(|_| v["skein_role"] == 1).ok_or(OTHER_VERSION)?;
    let some = |v: &Value| v.as_str().map(str::to_string);
    let one = |r: &Value| {
        let (trouble, about) = (some(&r["trouble"]), some(&r["about"]));
        Some(Choice {
            name: some(&r["name"])?,
            about: about.or(trouble.clone())?,
            trouble,
            project: r["project"] == true,
            ..Choice::default()
        })
    };
    list.iter().map(|r| one(r).ok_or(OTHER_VERSION.to_string())).collect()
}

impl Skein {
    /// `skein` stands beside this program. Another one from the PATH could be another version.
    pub fn open() -> Result<Self, String> {
        let mut s = Self::empty()?;
        // He chose it elsewhere. If a project here has a role by that name, he never saw that one.
        if s.role.is_some() && roles(&s.program, None)?.iter().any(|r| r.project && Some(&r.name) == s.role.as_ref()) {
            s.role = None;
        }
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
            helpers: Vec::new(),
            away: Vec::new(),
            ended: Vec::new(),
            coming: None,
            unread: HashMap::new(),
            fresh: Ok(Vec::new()),
            chosen: Some(kept(NEW_MODEL)).filter(|m| !m.is_empty()),
            pinned: Some(kept(NEW_EFFORT)).filter(|m| !m.is_empty()),
            role: Some(kept(NEW_ROLE)).filter(|m| !m.is_empty()),
            roles: Vec::new(),
            may: None,
            routes: Default::default(),
        })
    }

    /// What a new thread can begin with, in the role he chose.
    fn begins(&self) -> Result<Vec<Choice>, String> {
        choices(&self.program, "", self.role.as_deref(), self.pinned.as_deref())
    }

    fn may(&self) -> Option<String> {
        let role = self.role.as_deref().unwrap_or(ROLE);
        roles(&self.program, None).ok()?.into_iter().find(|r| r.name == role).map(|r| r.about)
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

    /// Whoever tells of a conversation from its beginning and goes on until its work is over.
    fn hearken(&self, who: &str) -> Result<Follower, String> {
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
        Ok(Follower { name: who.to_string(), child, heard, told: None })
    }

    /// Everything of a conversation so far, and whoever tells what follows.
    fn listen_to(&self, who: &str) -> Result<(Assignment, Follower), String> {
        let mut f = self.hearken(who)?;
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
        self.away.retain(|(f, _)| f.name != who);
        self.ended.retain(|e| e.0 != who);
        let (a, f) = self.listen_to(who)?;
        self.unread.remove(who);
        self.follower = a.fact.live.then_some(f);
        self.put(a);
        self.follow_helpers();
        Ok(())
    }

    /// Follows the one on the screen again after something was done to another. One with a new name is there already.
    fn go_on_with(&mut self, open: Option<&str>) {
        if let Some(open) = open.filter(|o| self.get(o).is_some()) {
            let _ = self.follow(open);
        }
    }

    /// What its helpers did and cost, as far as it is not known yet. Without that, no sum is one.
    fn read_helpers(&mut self, who: &str) -> Result<(), String> {
        let its = |a: &&Assignment| a.all.is_none() && a.name.strip_prefix(who).is_some_and(|n| n.starts_with('/'));
        let names: Vec<String> = self.all.iter().filter(its).map(|a| a.name.clone()).collect();
        for some in names.chunks(8) {
            let program = &self.program;
            let read: Vec<_> = std::thread::scope(|s| {
                let all: Vec<_> = some.iter().map(|name| s.spawn(move || read(program, name))).collect();
                all.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
            });
            for (name, a) in some.iter().zip(read) {
                self.put(a.map_err(|e| format!("What {name} did and cost could not be read: {e}"))?);
            }
        }
        Ok(())
    }

    /// The same for one thread in the shell. Whether it has any.
    pub fn with_helpers(&mut self, who: &str) -> Result<bool, String> {
        // A helper has none, and a folder of his own is not on the list.
        if who.contains('/') {
            return Ok(false);
        }
        let told = ask(&self.program, &["list", "-j", who])?;
        let all = told.first().and_then(|v| v["threads"].as_array()).ok_or(OTHER_VERSION)?;
        let mut any = false;
        for a in all.iter().map(assignment) {
            let a = a?;
            if a.name.strip_prefix(who).is_some_and(|n| n.starts_with('/')) {
                any = true;
                self.put(a);
            }
        }
        self.read_helpers(who).map(|()| any)
    }

    /// Those that the open conversation has just sent. One of which nothing comes is spoken of in
    /// what its lead gets back.
    fn follow_helpers(&mut self) {
        let Some(lead) = self.follower.as_ref().map(|f| f.name.clone()) else { return };
        let story = self.all.iter_mut().find(|a| a.name == lead).and_then(|a| a.all.as_mut());
        for name in story.map(|s| std::mem::take(&mut s.sent)).unwrap_or_default() {
            let who = format!("{lead}/{name}");
            self.helpers.retain(|f| f.name != who);
            if let Ok(mut f) = self.hearken(&who) {
                f.told = Some(Vec::new());
                self.helpers.push(f);
            }
        }
    }

    /// What has come from them. `patience`: how long to wait for what is on its way.
    fn hear_helpers(&mut self, patience: Duration) {
        let until = std::time::Instant::now() + patience;
        for mut f in std::mem::take(&mut self.helpers) {
            let gone = loop {
                let left = until.saturating_duration_since(std::time::Instant::now());
                let v = match f.heard.try_recv() {
                    Err(TryRecvError::Empty) if !left.is_zero() => match f.heard.recv_timeout(left) {
                        Err(_) => break false,
                        Ok(got) => got,
                    },
                    Err(e) => break e == TryRecvError::Disconnected,
                    Ok(got) => got,
                };
                let Ok(v) = v else { break true };
                let done = match f.told.take() {
                    None => self.hear(&f.name, &v),
                    Some(mut told) => {
                        let whole = v["event"] == "state";
                        told.push(v);
                        if whole {
                            conversation(told).map(|mut a| {
                                a.fact.live = a.fact.state == "working";
                                self.put(a);
                            })
                        } else {
                            f.told = Some(told);
                            Ok(())
                        }
                    }
                };
                if done.is_err() {
                    break true;
                }
            };
            if !gone {
                self.helpers.push(f);
            }
        }
    }

    /// One line of the conversation that is followed.
    fn hear(&mut self, who: &str, v: &Value) -> Result<(), String> {
        let Some(old) = self.all.iter_mut().find(|a| a.name == who) else { return Ok(()) };
        if v["event"] == "reply" {
            old.fact.context = real::context(v)?;
            old.fact.effort_used = v["effort_used"].as_str().map(str::to_string);
        }
        if let Some(id) = v["note"].as_str() {
            old.fact.waiting.retain(|w| w.0 != id);
        }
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
        self.hear_helpers(Duration::ZERO);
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
            self.follow_helpers();
            if done != Ok(false) {
                // They ended before it, and their last words are on their way.
                self.hear_helpers(Duration::from_millis(300));
                self.leave();
                return done.map(|_| ());
            }
        }
        Ok(())
    }

    /// Whether something that he left has ended. Whoever follows it says so and is gone.
    fn listen_away(&mut self) {
        let ended = &mut self.ended;
        self.away.retain_mut(|(f, state)| loop {
            match f.heard.try_recv() {
                Ok(Ok(v)) => {
                    if let Some(s) = v["state"].as_str().filter(|_| v["event"] == "state") {
                        s.clone_into(state);
                    }
                }
                Err(TryRecvError::Empty) => return true,
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    // The end of a helper is news to who sent it.
                    if !f.name.contains('/') && ["finished", "failed", "stopped"].contains(&state.as_str()) {
                        ended.push((f.name.clone(), state.clone()));
                    }
                    return false;
                }
            }
        });
    }

    /// The provider and the new price he was shown, for Skein to compare with what holds now.
    fn told<'a>(&'a self, who: &str) -> impl Iterator<Item = &'a str> {
        let shown = self.fact(who).into_iter().flat_map(|f| [f.new_provider.as_deref(), f.new_price.as_deref()]);
        shown.flatten().flat_map(|what| ["--told", what])
    }

    fn draft_file<'a>(&'a self, who: &str) -> Option<&'a str> {
        let id = |a: &'a Assignment| Some(a.id.as_str()).filter(|id| !id.is_empty());
        if who.is_empty() {
            Some(NEW)
        } else {
            self.get(who).and_then(id)
        }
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

/// The pictures that he names, for `skein` to read.
fn along(text: &str) -> Vec<String> {
    picture::named(text).into_iter().filter_map(|p| p.into_os_string().into_string().ok()).collect()
}

fn helpers(with: &[String]) -> impl Iterator<Item = &str> {
    with.iter().flat_map(|m| ["-w", m])
}

fn pictures(along: &[String]) -> impl Iterator<Item = &str> {
    along.iter().flat_map(|p| ["-p", p])
}

/// What an error of `skein` says. What it suggests after that is for the shell.
fn reason(said: &str) -> String {
    let said = one_line(said.trim().lines().last().unwrap_or("`skein` failed and did not say why"));
    let said = said.strip_prefix("skein: ").unwrap_or(&said);
    said.rsplit_once("; try: ").map_or(said, |(why, _)| why).to_string()
}

fn ask(program: &Path, args: &[&str]) -> Result<Vec<Value>, String> {
    ask_in(None, program, args)
}

/// As if he stood in that folder.
fn at(folder: Option<&str>, program: &Path) -> Command {
    let mut c = Command::new(program);
    if let Some(f) = folder.filter(|f| Path::new(f).is_dir()) {
        c.current_dir(f);
    }
    c
}

fn ask_in(folder: Option<&str>, program: &Path, args: &[&str]) -> Result<Vec<Value>, String> {
    let out = at(folder, program)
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
    story.settle();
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
    let waiting = v["waiting"].as_array().ok_or_else(|| bad("waiting"))?.iter().map(|w| {
        let text = |k: &str| w[k].as_str().map(str::to_string);
        let words = picture::aside(&text("text")?, &picture::names(&w["pictures"]), " ");
        Some((text("id")?, words, w["later"].as_bool()?))
    });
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
        away: v["away"].as_bool().ok_or_else(|| bad("away"))?,
        new_provider: some("new_provider")?,
        new_price: some("new_price")?,
        new_route: match &v["new_route"] {
            Value::Null => None,
            r => Some(r["name"].as_str().zip(r["changes"].as_str()).ok_or_else(|| bad("new_route"))?)
                .map(|(name, what)| (name.to_string(), what.to_string())),
        },
        effort_used: some("effort_used")?,
        waiting: waiting.collect::<Option<_>>().ok_or_else(|| bad("waiting"))?,
        context: real::context(v)?,
        limit: match v.get("context_limit") {
            Some(Value::Null) => None,
            _ => Some(v["context_limit"].as_u64().ok_or_else(|| bad("context_limit"))?),
        },
    };
    Ok(Assignment {
        id: text("id")?,
        name: text("name").ok().filter(|n| !n.is_empty()).ok_or_else(|| bad("name"))?,
        role: text("role")?,
        asked: picture::brief(&or_null("asked")?, &picture::names(&v["asked_with"])),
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
    /// What he said and nobody has read.
    fn waits(&self) -> impl Iterator<Item = Event> + '_ {
        let of = |(id, text, after): &(String, String, bool)| Event {
            at: self.fact.changed,
            who: self.name.clone(),
            ev: Ev::Queued { id: id.clone(), text: text.clone(), after: *after },
        };
        self.fact.waiting.iter().map(of)
    }

    /// What the desk knows of it, as long as nobody has asked for more.
    fn known(&self) -> Vec<Event> {
        let role = format!("role {}", self.role);
        let mut out = vec![
            Ev::Open {
                title: self.asked.clone(),
                role: role.clone(),
                route: String::new(),
                reach: role,
                lead: self.name.contains('/'),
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
        let told = |a: &Assignment| a.all.as_ref().map_or_else(|| a.known(), Story::told);
        self.all.iter().flat_map(|a| told(a).into_iter().chain(a.waits())).collect()
    }

    fn act(&mut self, act: Act) -> Result<Did, String> {
        if let Some(why) = self.refuses(&act) {
            return Err(why);
        }
        let seen = |s: &Self, who: &str| s.get(who).and_then(|a| a.all.as_ref()).map_or(0, |s| s.seq).to_string();
        let (done, who) = match &act {
            Act::Start { name, text, with } => {
                // His files may say something else by now than what he was shown.
                let (fresh, may) = (self.begins(), self.may());
                if (&fresh, &may) != (&self.fresh, &self.may) {
                    (self.fresh, self.may) = (fresh, may);
                    if self.lacks().is_none() {
                        return Err(
                            "Your settings have changed since. What counts now stands below. Enter again sends it."
                                .into(),
                        );
                    }
                }
                let along = along(text);
                // The same words as above the line. `skein ask` would name what it meets first.
                if let Some(why) = self.lacks() {
                    return Err(why);
                }
                // By name, so that it is the one he was shown.
                let shown = self.routes("").into_iter().find(|c| c.goes_by).map(|c| c.name);
                let effort = self.pinned.iter().flat_map(|e| ["-e", e]);
                let role = self.role.iter().flat_map(|r| ["-r", r]);
                let model = shown.iter().flat_map(|m| ["-m", m]).chain(effort).chain(role);
                let args = ["ask", "-d", "--typed", "--after", "0", "-n", name]
                    .into_iter()
                    .chain(model)
                    .chain(helpers(with))
                    .chain(pictures(&along));
                (self.tell(&args.chain(["-"]).collect::<Vec<_>>(), text), name)
            }
            Act::Tell { who, text, after, with } => {
                let along = along(text);
                let (seen, told) = (seen(self, who), self.told(who));
                let later = after.then_some("--later");
                let args = ["reply", "-d", "--typed", "--after", &seen]
                    .into_iter()
                    .chain(later)
                    .chain(told)
                    .chain(helpers(with))
                    .chain(pictures(&along));
                (self.tell(&args.chain([who, "-"]).collect::<Vec<_>>(), text), who)
            }
            Act::Again { who } => {
                let (seen, told) = (seen(self, who), self.told(who));
                let args = ["retry", "-d", "--after", &seen].into_iter().chain(told);
                (self.tell(&args.chain([who.as_str()]).collect::<Vec<_>>(), ""), who)
            }
            Act::Route { who, route } if who.is_empty() => {
                let first = self.fresh.iter().flatten().next().is_some_and(|c| c.name == *route);
                self.chosen = (!first).then(|| route.clone());
                keep(NEW_MODEL, self.chosen.as_deref().unwrap_or(""))?;
                return Ok(Did { at: now(), id: String::new(), act });
            }
            Act::Role { role } => {
                self.role = (role != ROLE).then(|| role.clone());
                // One of a project means something else, or nothing, wherever he starts next.
                let stays = |r: &&str| !self.roles.iter().any(|c| c.name == **r && c.project);
                keep(NEW_ROLE, self.role.as_deref().filter(stays).unwrap_or(""))?;
                (self.fresh, self.may) = (self.begins(), self.may());
                return Ok(Did { at: now(), id: String::new(), act });
            }
            Act::Effort { who, level } if who.is_empty() => {
                self.pinned = (level != UNPINNED).then(|| level.clone());
                keep(NEW_EFFORT, self.pinned.as_deref().unwrap_or(""))?;
                (self.fresh, self.may) = (self.begins(), self.may());
                return Ok(Did { at: now(), id: String::new(), act });
            }
            Act::Effort { who, level } => (self.tell(&["effort", who, level], "").map(|_| who.clone()), who),
            Act::Route { who, route } => (self.tell(&["model", who, route], "").map(|_| who.clone()), who),
            Act::Name { who, name } => {
                let done = self.tell(&["name", who, name], "").map(|_| name.clone());
                if let (Ok(_), Some(a)) = (&done, self.all.iter_mut().find(|a| a.name == *who)) {
                    // Where it stood in the list, it stays.
                    a.name.clone_from(name);
                    self.unread.remove(who);
                    let away = self.away.iter_mut().map(|x| &mut x.0.name);
                    for old in away.chain(self.ended.iter_mut().map(|x| &mut x.0)) {
                        if let Some(own) = old.strip_prefix(who.as_str()).filter(|x| x.is_empty() || x.starts_with('/'))
                        {
                            *old = format!("{name}{own}");
                        }
                    }
                    let theirs = format!("{who}/");
                    for h in &mut self.all {
                        if let Some(own) = h.name.strip_prefix(&theirs) {
                            h.name = format!("{name}/{own}");
                        }
                    }
                }
                (done, who)
            }
            Act::Fork { who, role, .. } => {
                let role = role.iter().flat_map(|r| ["-r", r]);
                let args: Vec<_> = ["fork"].into_iter().chain(role).chain([who.as_str()]).collect();
                (self.tell(&args, ""), who)
            }
            Act::PutAway { who } => {
                self.tell(&["put-away", who], "")?;
                if let Some(a) = self.all.iter_mut().find(|a| a.name == *who) {
                    a.fact.away = true;
                }
                return Ok(Did { at: now(), id: String::new(), act });
            }
            Act::Remove { who } => {
                self.tell(&["rm", who], "")?;
                self.leave();
                let theirs = format!("{who}/");
                self.away.retain(|(f, _)| f.name != *who && !f.name.starts_with(&theirs));
                self.ended.retain(|e| e.0 != *who && !e.0.starts_with(&theirs));
                self.all.retain(|a| a.name != *who && !a.name.starts_with(&theirs));
                self.unread.remove(who);
                return Ok(Did { at: now(), id: String::new(), act });
            }
            Act::Untell { id } => {
                let holds = |a: &&Assignment| a.fact.waiting.iter().any(|w| w.0 == *id);
                let who = &self.all.iter().find(holds).ok_or("It was read already.")?.name.clone();
                return match self.tell(&["unsend", "--note", id, who], "") {
                    Ok(_) => {
                        if let Some(a) = self.all.iter_mut().find(|a| a.name == *who) {
                            a.fact.waiting.retain(|w| w.0 != *id);
                        }
                        Ok(Did { at: now(), id: String::new(), act })
                    }
                    Err(e) => self.need(who, true).and(Err(e)),
                };
            }
            Act::Undo { who } => (self.tell(&["undo", who], "").map(|_| who.clone()), who),
            Act::Shorten { who } => (self.tell(&["shorten", who], "").map(|_| who.clone()), who),
            Act::Stop { who } => (ask(&self.program, &["stop", who]).map(|_| who.clone()), who),
            _ => return Ok(Did { at: now(), id: String::new(), act }),
        };
        let who = who.clone();
        let open = self.follower.as_ref().map(|f| f.name.clone());
        let name = done.map_err(|e| {
            // Something is not as it stands on the screen. If that is why, it is said for here.
            let _ = self.look();
            let _ = self.need(&who, true);
            self.go_on_with(open.as_deref().filter(|o| *o != who));
            let asks = matches!(act, Act::Tell { .. } | Act::Again { .. });
            self.refuses(&act).filter(|_| asks && self.fact(&who).is_some_and(|f| f.new_route.is_some())).unwrap_or(e)
        })?;
        if matches!(act, Act::Stop { .. }) && self.follower.as_ref().is_some_and(|f| f.name == who) {
            // The last words of the work are on their way.
            self.listen(Some(Duration::from_secs(1)))?;
        } else if matches!(act, Act::Stop { .. }) && self.helpers.iter().any(|f| f.name == who) {
            // One helper of the open conversation, which goes on.
            self.hear_helpers(Duration::from_millis(300));
        } else {
            // It is on record. If it cannot be shown just now, looking again will say why.
            let _ = self.follow(&name);
            // Where nothing else is opened by it, the one on the screen is followed as before.
            let goes = matches!(act, Act::Start { .. } | Act::Tell { .. } | Act::Again { .. } | Act::Fork { .. });
            self.go_on_with(open.as_deref().filter(|o| !goes && *o != name));
        }
        let act = if let Act::Start { text, with, .. } = act {
            // They were chosen for this one.
            if self.chosen.take().is_some() {
                let _ = keep(NEW_MODEL, "");
            }
            let (pinned, role) = (self.pinned.take(), self.role.take());
            if pinned.is_some() || role.is_some() {
                let _ = (keep(NEW_EFFORT, ""), keep(NEW_ROLE, ""));
                (self.fresh, self.may) = (self.begins(), self.may());
            }
            Act::Start { name, text, with }
        } else if let Act::Fork { role, .. } = act {
            Act::Fork { who, name, role: role.clone() }
        } else {
            act
        };
        Ok(Did { at: now(), id: String::new(), act })
    }

    fn fact(&self, who: &str) -> Option<&Fact> {
        self.get(who).map(|a| &a.fact)
    }

    fn wake(&mut self) -> Result<bool, String> {
        let mut other = false;
        self.listen_away();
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
        self.listen_away();
        let all = ask(&self.program, &["list", "-aj"])?;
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
        // The list tells it now.
        self.ended.clear();
        (self.all, self.asked_at) = (all, now());
        (self.fresh, self.may) = (self.begins(), self.may());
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
        if !followed && (!known || anew) {
            self.follow(who)?;
        }
        self.read_helpers(who)
    }

    fn leave(&mut self) {
        let open = self.follower.take();
        let goes_on = open.as_ref().and_then(|f| self.get(&f.name)).is_some_and(|a| a.fact.state == "working");
        for f in open.iter().chain(&self.helpers) {
            if let Some(a) = self.all.iter_mut().find(|a| a.name == f.name) {
                (a.fact.live, a.fact.asked) = (false, now());
            }
        }
        self.helpers.clear();
        // Whoever follows it sleeps until it ends. More at once than this he will look up himself.
        if let Some(f) = open.filter(|_| goes_on && self.away.len() < 8) {
            self.away.push((f, String::new()));
        }
    }

    fn ended(&self) -> &[(String, String)] {
        &self.ended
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
            Act::PutAway { .. } | Act::Remove { .. } | Act::Role { .. } | Act::Fork { .. } => return None,
            Act::Undo { who }
            | Act::Shorten { who }
            | Act::Route { who, .. }
            | Act::Effort { who, .. }
            | Act::Name { who, .. } => {
                let busy = self.fact(who).is_some_and(|f| f.state == "working");
                return busy.then(|| format!("{who} is at work. This can be changed once it is done."));
            }
            Act::Untell { .. } => return None,
            Act::Tell { who, .. } | Act::Again { who } => who,
            _ => return Some("That cannot be done from here yet.".into()),
        };
        let fact = self.fact(who)?;
        // While it works, his words wait beside it.
        if let ("working", Act::Tell { with, .. }) = (fact.state.as_str(), act) {
            return (!with.is_empty())
                .then(|| format!("{who} is at work. Helpers go with a question once it is done."));
        }
        // `skein` would refuse it too, but only once he has pressed Enter.
        if let Some((name, what)) = &fact.new_route {
            return Some(format!("{name} has changed since: {what}. /model {name} accepts that."));
        }
        if fact.here {
            return None;
        }
        Some(match (fact.state.as_str(), fact.needs.as_deref(), act) {
            ("working", ..) => format!("{who} is at work."),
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

    fn routes(&self, who: &str) -> Vec<Choice> {
        if !who.is_empty() {
            return if self.routes.0 == who { self.routes.1.clone() } else { Vec::new() };
        }
        let mut all = self.fresh.clone().unwrap_or_default();
        // Another role may not have the model he chose.
        if let Some(chosen) = self.chosen.as_ref().filter(|m| all.iter().any(|c| c.name == **m)) {
            for c in &mut all {
                c.goes_by = c.name == *chosen;
                c.current = c.goes_by && c.trouble.is_none();
            }
        }
        all
    }

    fn lacks(&self) -> Option<String> {
        let all = match &self.fresh {
            Err(why) => return Some(why.clone()),
            Ok(_) => self.routes(""),
        };
        let why = all.iter().find(|c| c.goes_by)?.trouble.clone()?;
        // He has another one, and perhaps wants that.
        Some(match all.iter().find(|c| c.trouble.is_none()) {
            Some(c) => format!("{why}. Or choose another: /model {}", c.name),
            // Signing in is something else he can do about it.
            None => {
                match all.iter().filter_map(|c| c.trouble.as_ref()).find(|t| t.starts_with("sign in") && **t != why) {
                    Some(way) => format!("{why}. Or {way}"),
                    None => why,
                }
            }
        })
    }

    fn need_routes(&mut self, who: &str) -> Result<(), String> {
        if who.is_empty() {
            (self.fresh, self.may) = (self.begins(), self.may());
            return self.fresh.as_ref().map(|_| ()).map_err(Clone::clone);
        }
        self.routes = (who.to_string(), choices(&self.program, who, None, None)?);
        Ok(())
    }

    fn roles(&self) -> Vec<Choice> {
        let mut all = self.roles.clone();
        for r in &mut all {
            r.goes_by = r.name == self.role.as_deref().unwrap_or(ROLE);
            r.current = r.goes_by && r.trouble.is_none();
        }
        all
    }

    fn role_of(&self, who: &str) -> Option<String> {
        self.get(who).map(|a| a.role.clone())
    }

    fn role(&self) -> Option<String> {
        self.role.clone()
    }

    fn need_roles(&mut self, folder: Option<&str>) -> Result<(), String> {
        self.roles = roles(&self.program, folder)?;
        Ok(())
    }

    fn role_page(&self, name: &str, folder: Option<&str>) -> Result<(Vec<(String, String)>, String), String> {
        let all = ask_in(folder, &self.program, &["role", "-j", name])?;
        let v = all.first().filter(|v| v["skein_role"] == 1).ok_or(OTHER_VERSION)?;
        let some = |v: &Value| v.as_str().map(str::to_string).ok_or(OTHER_VERSION.to_string());
        let facts = v["facts"].as_array().ok_or(OTHER_VERSION)?;
        let facts = facts.iter().map(|f| Ok((some(&f[0])?, some(&f[1])?))).collect::<Result<_, String>>()?;
        Ok((facts, some(&v["told"])?))
    }

    fn write_role(&self, name: &str, folder: Option<&str>) -> Result<(), String> {
        let run = at(folder, &self.program).args(["role", "-e", name]).stderr(Stdio::piped()).spawn();
        let out = run.and_then(Child::wait_with_output).map_err(|e| format!("{}: {e}", self.program.display()))?;
        if out.status.success() {
            return Ok(());
        }
        Err(reason(&String::from_utf8_lossy(&out.stderr)))
    }

    fn costs(&self) -> Result<String, String> {
        let out = Command::new(&self.program)
            .arg("cost")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", self.program.display()))?;
        // What could not be counted is said below what could.
        let said = String::from_utf8_lossy(&out.stderr);
        let table = String::from_utf8_lossy(&out.stdout);
        if table.is_empty() {
            return Err(reason(&said));
        }
        Ok(if said.is_empty() { table.into() } else { format!("{table}\n{}", said.replace("skein: ", "")) })
    }

    fn changes(&self) -> bool {
        self.may.as_ref().is_some_and(|m| m.contains("can change "))
    }

    fn page(&self, who: &str, file: &str) -> Result<(String, String), String> {
        let out = Command::new(&self.program).args(["show", who, file]).stdin(Stdio::null()).output();
        let out = out.map_err(|e| format!("{}: {e}", self.program.display()))?;
        let [said, text] = [&out.stderr, &out.stdout].map(|t| String::from_utf8_lossy(t).into_owned());
        if out.status.success() {
            Ok((said, text))
        } else {
            Err(reason(&said))
        }
    }

    fn diff(&self, who: &str) -> Result<String, String> {
        let mut skein = Command::new(&self.program);
        let out = skein.args(["diff", who]).stdin(Stdio::null()).output();
        let out = out.map_err(|e| format!("{}: {e}", self.program.display()))?;
        match out.status.success() {
            // What it is about comes first.
            true => Ok(format!("{}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout))),
            false => Err(reason(&String::from_utf8_lossy(&out.stderr))),
        }
    }

    fn draft(&self, who: &str) -> String {
        self.draft_file(who).map_or(String::new(), kept)
    }

    fn keep_draft(&self, who: &str, text: &str) -> Result<(), String> {
        // Words for a thread that was deleted elsewhere are deleted with it.
        let state = drafts()?.with_file_name("");
        let file = match self.draft_file(who) {
            None if who.is_empty() || self.get(who).is_some() => {
                return Err("What you type here is not kept: the record cannot be read.".into())
            }
            None => return Ok(()),
            Some(id) => id,
        };
        let gone =
            state.join("spent").join(format!("{file}.json")).exists() && !state.join("anchors").join(file).exists();
        if gone {
            return Ok(());
        }
        keep(file, text)
    }

    fn knows(&self, verb: &str) -> bool {
        KNOWN.contains(&verb)
    }

    fn folder(&self) -> Option<String> {
        std::env::current_dir().ok()?.to_str().map(real::short)
    }
}
