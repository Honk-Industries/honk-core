//! A pretend engine. No model, no commands, no network.
//!
//! It is a pure function of (when the world began, what the owner has done since). Every
//! process that asks gets the same events, so work goes on while no interface is open and no
//! process has to stay behind. The interface sees only `Event`s and sends only `Act`s, the way
//! ADR-0008 section 7 separates a front end from Skein.

use crate::script;
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

pub type Ms = u64;

pub fn now() -> Ms {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as Ms)
}

/// What a reply cost, as recorded. In billionths of a dollar.
#[derive(Clone, Debug, PartialEq)]
pub enum Cost {
    Settled(u64),
    NotMetered,
    Unknown,

}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// More reach. Only a numbered choice can grant it (I-13).
    Reach,
    /// Something was sent and no receipt came back (I-9).
    Unknown,
    /// The owner's preference. Words are as good as a number.
    Choice,
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Label and full text. Never shortened anywhere.
    pub facts: Vec<(String, String)>,
    /// What the choice is called, and what it does.
    pub choices: Vec<(String, String)>,
    /// What waits for this, and what does not.
    pub waits: String,
}

#[derive(Clone, Debug)]
pub struct Question {
    pub text: String,
    /// Answers the lead said it would tell apart. A worker picks one or says "none of these".
    pub positions: Vec<String>,
}

/// What a worker hands back. All of it is written by the worker itself: showing it costs no request.
#[derive(Clone, Debug, Default)]
pub struct Back {
    pub answer: String,
    pub position: Option<usize>,
    pub sources: Vec<String>,
    pub doubt: Option<String>,
}

#[allow(dead_code)] // The real protocol has these ids too; this interface does not need them.
#[derive(Clone, Debug)]
pub enum Ev {
    /// `question` ties a worker to one of its lead's questions.
    Open { title: String, role: String, route: String, reach: String, question: Option<usize> },
    /// Begins a piece of work: `Open`, or a later message from the owner.
    Turn,
    Plan(Vec<Question>),
    Limits { warn: u64, stop: u64 },
    /// The owner's words arrived at Skein. `after` waits for the end of the work.
    Queued { id: String, text: String, after: bool },
    /// The agent has been given them.
    Heard { id: String, text: String },
    /// Not in the journal yet. May vanish.
    Partial(String),
    /// Only in a recording: what the owner is typing.
    Draft(String),
    /// From here on another model answers.
    Route(String),
    Text(String),
    Tool { id: String, verb: String, arg: String },
    ToolEnd { id: String, end: String, ok: bool, out: Vec<String>, cut: u64, ms: Ms },
    Request { id: String, hold: u64 },
    Reply { id: String, cost: Cost, tin: u64, cached: u64, tout: u64 },
    /// Sent, and nothing came back. Not repeated by Skein.
    Lost(String),
    /// In the queue of a limit; the text says whose.
    Waiting(String),
    /// Decided without the owner, for later review.
    Judged { what: String, why: String, back: String },
    Refused { what: String, why: String },
    Ask(Ask),
    Answered { id: String, text: String, granted: Option<String> },
    Withdrawn { id: String, why: String },
    Handed(Back),
    Check { cmd: String, ok: bool },
    Failed { why: String, way: String },
    Stopped(String),
    Done,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub at: Ms,
    /// `heat-pumps` or `heat-pumps/quotes-north`.
    pub who: String,
    pub ev: Ev,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Start { name: String, text: String },
    Tell { who: String, text: String, after: bool },
    Untell { id: String },
    /// Do not finish the step: read what I said now.
    Hurry { who: String },
    Route { who: String, route: String },
    Stop { who: String },
    Again { who: String },
    Answer { id: String, pick: Option<usize>, words: String },
    /// Looked at. Quiets an alert, resolves nothing.
    Seen { who: String },
    Name { who: String, name: String },
    PutAway { who: String },
}

#[derive(Clone, Debug)]
pub struct Did {
    pub at: Ms,
    /// Chosen by the client. The same id never takes effect twice.
    pub id: String,
    pub act: Act,
}

pub struct World {
    pub dir: PathBuf,
    pub t0: Ms,
    pub workers: usize,
    pub did: Vec<Did>,
    /// Real threads shown instead of the pretend morning.
    pub recorded: Option<Vec<Event>>,
}

const LOG: &str = "did.jsonl";

impl World {
    pub fn default_dir() -> PathBuf {
        let uid = unsafe { libc::getuid() };
        std::env::var_os("SKEIN_PROTO_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("skein-proto-{uid}")))
    }

    /// The mark that Gossamer was sent away. Not in a world: a fresh morning must not bring her
    /// back, nor a system that empties its temporary folder, wherever the world is kept.
    fn away() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state/skein-proto/goose-away"))
    }

    /// A mark that cannot be read may be there, so she stays away.
    pub fn goose_is_away() -> bool {
        Self::away().is_some_and(|f| f.try_exists().unwrap_or(true))
    }

    pub fn keep_goose(here: bool) -> Result<(), String> {
        let f = Self::away().ok_or("HOME is not set")?;
        let done = if here {
            std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        } else {
            let dir = f.parent().unwrap_or(&f);
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).and_then(|()| std::fs::write(&f, ""))
        };
        done.map_err(|e| format!("{}: {e}", f.display()))
    }

    pub fn log(&self) -> PathBuf {
        self.dir.join(LOG)
    }

    pub fn open(dir: PathBuf, workers: Option<usize>) -> Result<Self, String> {
        let path = dir.join("world.json");
        let at = |e: std::io::Error| format!("{}: {e}", dir.display());
        if !path.exists() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(at)?;
            // The pretend morning began three hours ago, so there is something to come back to.
            let t0 = now() - script::HEAD_START;
            let v = json!({"t0": t0, "workers": workers.unwrap_or(32)});
            std::fs::write(&path, v.to_string()).map_err(at)?;
            std::fs::write(dir.join(LOG), "").map_err(at)?;
        }
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).map_err(at)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut world = Self {
            dir,
            t0: v["t0"].as_u64().ok_or("world.json has no start time")?,
            workers: v["workers"].as_u64().unwrap_or(32) as usize,
            did: Vec::new(),
            recorded: None,
        };
        world.reload()?;
        Ok(world)
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let text = std::fs::read_to_string(self.log()).map_err(|e| format!("{}: {e}", self.log().display()))?;
        let mut ids = std::collections::HashSet::new();
        let mut did = Vec::new();
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            // A record that cannot be read may be a stop or an answer. Never go on without it.
            let d = decode(line).ok_or_else(|| format!("{} line {}: this record is damaged. Nothing is done until it is repaired or removed", self.log().display(), i + 1))?;
            if ids.insert(d.id.clone()) {
                did.push(d);
            }
        }
        self.did = did;
        Ok(())
    }

    /// One write of one line, so two interfaces can act at once.
    pub fn act(&mut self, act: Act) -> Result<Did, String> {
        let at = now().max(self.did.last().map_or(0, |d| d.at + 1));
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let did = Did { at, id: format!("{:x}-{:x}", nanos, std::process::id()), act };
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .mode(0o600)
            .open(self.log())
            .map_err(|e| format!("{}: {e}", self.log().display()))?;
        f.write_all((encode(&did) + "\n").as_bytes()).map_err(|e| e.to_string())?;
        self.reload()?;
        Ok(did)
    }

    /// Everything that has happened or, if nobody acts, will.
    pub fn events(&self) -> Vec<Event> {
        let mut all = self.recorded.clone().unwrap_or_else(|| script::play(self));
        all.sort_by_key(|e| e.at);
        all
    }
}

fn encode(d: &Did) -> String {
    let mut v = match &d.act {
        Act::Start { name, text } => json!({"do": "start", "name": name, "text": text}),
        Act::Tell { who, text, after } => json!({"do": "tell", "who": who, "text": text, "after": after}),
        Act::Untell { id } => json!({"do": "untell", "of": id}),
        Act::Hurry { who } => json!({"do": "hurry", "who": who}),
        Act::Route { who, route } => json!({"do": "route", "who": who, "text": route}),
        Act::Stop { who } => json!({"do": "stop", "who": who}),
        Act::Again { who } => json!({"do": "again", "who": who}),
        Act::Answer { id, pick, words } => json!({"do": "answer", "of": id, "pick": pick, "text": words}),
        Act::Seen { who } => json!({"do": "seen", "who": who}),
        Act::Name { who, name } => json!({"do": "name", "who": who, "name": name}),
        Act::PutAway { who } => json!({"do": "put-away", "who": who}),
    };
    v["at"] = json!(d.at);
    v["id"] = json!(d.id);
    v.to_string()
}

fn decode(line: &str) -> Option<Did> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v[k].as_str().map(str::to_string);
    let act = match v["do"].as_str()? {
        "start" => Act::Start { name: s("name")?, text: s("text")? },
        "tell" => Act::Tell { who: s("who")?, text: s("text")?, after: v["after"].as_bool()? },
        "untell" => Act::Untell { id: s("of")? },
        "hurry" => Act::Hurry { who: s("who")? },
        "route" => Act::Route { who: s("who")?, route: s("text")? },
        "stop" => Act::Stop { who: s("who")? },
        "again" => Act::Again { who: s("who")? },
        "answer" => Act::Answer { id: s("of")?, pick: v["pick"].as_u64().map(|n| n as usize), words: s("text")? },
        "seen" => Act::Seen { who: s("who")? },
        "name" => Act::Name { who: s("who")?, name: s("name")? },
        "put-away" => Act::PutAway { who: s("who")? },
        _ => return None,
    };
    Some(Did { at: v["at"].as_u64()?, id: s("id")?, act })
}
