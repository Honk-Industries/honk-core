//! A pretend engine. No model, no commands, no network.
//!
//! It is a pure function of (when the world began, what the owner has done since). Every
//! process that asks gets the same events, so work goes on while no interface is open and no
//! process has to stay behind.

use crate::script;
use serde_json::{json, Value};
use skein_app::event::{now, Act, Choice, Cost, Did, Ev, Event, Ms, World};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

pub struct Pretend {
    pub dir: PathBuf,
    pub t0: Ms,
    pub workers: usize,
    pub did: Vec<Did>,
    /// Real threads shown instead of the pretend morning.
    pub recorded: Option<Vec<Event>>,
}

const LOG: &str = "did.jsonl";

impl Pretend {
    pub fn default_dir() -> PathBuf {
        let uid = unsafe { libc::getuid() };
        std::env::var_os("SKEIN_PRETEND_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("skein-pretend-{uid}")))
    }

    pub fn file(&self) -> PathBuf {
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
        let text = std::fs::read_to_string(self.file()).map_err(|e| format!("{}: {e}", self.file().display()))?;
        let mut ids = std::collections::HashSet::new();
        let mut did = Vec::new();
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            // A record that cannot be read may be a stop or an answer. Never go on without it.
            let d = decode(line).ok_or_else(|| {
                format!(
                    "{} line {}: this record is damaged. Nothing is done until it is repaired or removed",
                    self.file().display(),
                    i + 1
                )
            })?;
            if ids.insert(d.id.clone()) {
                did.push(d);
            }
        }
        self.did = did;
        Ok(())
    }

    /// One write of one line, so two interfaces can act at once.
    fn write(&mut self, act: Act) -> Result<Did, String> {
        let at = now().max(self.did.last().map_or(0, |d| d.at + 1));
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let did = Did { at, id: format!("{:x}-{:x}", nanos, std::process::id()), act };
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .mode(0o600)
            .open(self.file())
            .map_err(|e| format!("{}: {e}", self.file().display()))?;
        f.write_all((encode(&did) + "\n").as_bytes()).map_err(|e| e.to_string())?;
        self.reload()?;
        Ok(did)
    }
}

/// The script counts in billionths of a dollar, Skein in trillionths.
pub fn exact(mut all: Vec<Event>) -> Vec<Event> {
    for e in &mut all {
        match &mut e.ev {
            Ev::Reply { cost: Cost::Settled(n), .. } | Ev::Request { hold: n, .. } => *n *= 1000,
            Ev::Limits { warn, stop } => (*warn, *stop) = (*warn * 1000, *stop * 1000),
            _ => {}
        }
    }
    all
}

impl World for Pretend {
    /// Everything that has happened or, if nobody acts, will.
    fn events(&self) -> Vec<Event> {
        let mut all = self.recorded.clone().unwrap_or_else(|| exact(script::play(self)));
        all.sort_by_key(|e| e.at);
        all
    }

    fn act(&mut self, act: Act) -> Result<Did, String> {
        self.write(act)
    }

    fn did(&self) -> &[Did] {
        &self.did
    }

    fn log(&self) -> Option<PathBuf> {
        Some(self.dir.join(LOG))
    }

    fn wake(&mut self) -> Result<bool, String> {
        self.reload().map(|()| false)
    }

    fn refuses(&self, act: &Act) -> Option<String> {
        let own = matches!(act, Act::Seen { .. } | Act::Name { .. } | Act::PutAway { .. });
        (self.recorded.is_some() && !own)
            .then(|| "This is a recording of a real thread. Nothing can be sent to it.".into())
    }

    /// Its story cannot do without one of its threads, and changes no files.
    fn knows(&self, verb: &str) -> bool {
        !matches!(verb, "rm" | "undo" | "diff")
    }

    fn routes(&self, who: &str) -> Vec<Choice> {
        let all = script::ROUTES.iter().filter(|_| !who.is_empty());
        all.map(|r| Choice { name: r.to_string(), new_provider: Some("Its provider".into()), ..Choice::default() })
            .collect()
    }

    fn since(&self) -> Ms {
        self.t0
    }
}

fn encode(d: &Did) -> String {
    let mut v = match &d.act {
        Act::Start { name, text } => json!({"do": "start", "name": name, "text": text}),
        Act::Tell { who, text, after } => json!({"do": "tell", "who": who, "text": text, "after": after}),
        Act::Untell { id } => json!({"do": "untell", "of": id}),
        Act::Hurry { who } => json!({"do": "hurry", "who": who}),
        Act::Route { who, route } => json!({"do": "route", "who": who, "text": route}),
        Act::Role { role } => json!({"do": "role", "text": role}),
        Act::Effort { who, level } => json!({"do": "effort", "who": who, "text": level}),
        Act::Stop { who } => json!({"do": "stop", "who": who}),
        Act::Again { who } => json!({"do": "again", "who": who}),
        Act::Answer { id, pick, words } => json!({"do": "answer", "of": id, "pick": pick, "text": words}),
        Act::Seen { who } => json!({"do": "seen", "who": who}),
        Act::Name { who, name } => json!({"do": "name", "who": who, "name": name}),
        Act::Fork { who, name, .. } => json!({"do": "fork", "who": who, "name": name}),
        Act::PutAway { who } => json!({"do": "put-away", "who": who}),
        Act::Remove { who } => json!({"do": "rm", "who": who}),
        Act::Undo { who } => json!({"do": "undo", "who": who}),
        Act::Shorten { who } => json!({"do": "shorten", "who": who}),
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
        "role" => Act::Role { role: s("text")? },
        "effort" => Act::Effort { who: s("who")?, level: s("text")? },
        "stop" => Act::Stop { who: s("who")? },
        "again" => Act::Again { who: s("who")? },
        "answer" => Act::Answer { id: s("of")?, pick: v["pick"].as_u64().map(|n| n as usize), words: s("text")? },
        "seen" => Act::Seen { who: s("who")? },
        "name" => Act::Name { who: s("who")?, name: s("name")? },
        "fork" => Act::Fork { who: s("who")?, name: s("name")?, role: None },
        "put-away" => Act::PutAway { who: s("who")? },
        "rm" => Act::Remove { who: s("who")? },
        "undo" => Act::Undo { who: s("who")? },
        "shorten" => Act::Shorten { who: s("who")? },
        _ => return None,
    };
    Some(Did { at: v["at"].as_u64()?, id: s("id")?, act })
}
