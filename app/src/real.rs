//! Real threads, from the event lines Skein prints of them. What a reply cost, what was lost and how
//! it ended is worked out there. Here it only gets the shape the pages need.
//! Older threads have no time for single records. Times shown for those are the sum of what each
//! step took and leave out any pauses.

use crate::context::Context;
use crate::event::{now, Cost, Ev, Event, Ms, Sent, Used, UNKNOWN_END};
use crate::picture;
use serde_json::Value;

pub const VERSION: u64 = 1;

/// One conversation, line by line.
pub struct Story {
    name: String,
    at: Ms,
    /// Whether the clock still stands at the moment of copying.
    copied: bool,
    pub events: Vec<Event>,
    /// The last record it was told of.
    pub seq: u64,
    /// The reply being written, and when the last of it came. Not on record.
    partial: Option<(Ms, String)>,
    /// Where its `Open` stands, once something was said.
    open: Option<usize>,
    role: String,
    /// What it may do beyond reading its folder, as last told.
    sees: String,
    folder: String,
    reach: String,
    route: Option<String>,
    /// The model and address that answer, as last told.
    answers: Option<(String, String)>,
    said: usize,
    /// What the provider did otherwise, as last told.
    differs: Option<String>,
    /// How the last request failed, until what follows says whether he stopped it.
    failed: Option<String>,
    /// Whether the last request went to a model on this computer.
    local: bool,
    /// Whether such a model has answered here, and always for nothing.
    free: Option<bool>,
    /// The helpers of a call that has no result yet, until somebody takes them to follow them.
    pub sent: Vec<String>,
}

/// How Skein says that it was he who ended the work.
pub const STOPPED: &str = "you stopped it";

/// A home folder is written as `~`.
pub fn short(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// What has to be there. Left out in silence, it would be shown as something it is not.
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str().ok_or_else(|| format!("`skein` said nothing this program understands about {k:?} of an event"))
}

/// The helpers that a step names.
fn sent(v: &Value) -> Vec<Sent> {
    fn said(h: &Value) -> impl Iterator<Item = &str> {
        h["sources"].as_array().into_iter().flatten().filter_map(Value::as_str)
    }
    let words = |h: &Value, k: &str| h[k].as_str().unwrap_or_default().to_string();
    let all = v["helpers"].as_array().into_iter().flatten();
    all.map(|h| Sent {
        name: words(h, "name"),
        task: words(h, "task"),
        state: words(h, "state"),
        why: h["why"].as_str().map(str::to_string),
        model: words(h, "model"),
        requests: h["requests"].as_u64().unwrap_or(0),
        cost: words(h, "cost"),
        sources: said(h).filter_map(source).collect(),
        wrong: said(h).filter(|s| source(s).is_none()).map(str::to_string).collect(),
    })
    .collect()
}

/// `7.txt is https://…, read …`
fn source(said: &str) -> Option<(String, String)> {
    let (file, rest) = said.split_once(" is ")?;
    let address = rest.split_once(", read ").map_or("", |r| r.0);
    Some((file.to_string(), address.to_string()))
}

fn number(v: &Value, k: &str) -> Result<u64, String> {
    v[k].as_u64().ok_or_else(|| format!("`skein` said nothing this program understands about {k:?} of an event"))
}

fn used(v: &Value) -> Result<Option<Used>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let cpu = number(v, "user_us")?.saturating_add(number(v, "system_us")?) / 1000;
    Ok(Some(Used { cpu, peak: v["peak_rss_bytes"].as_u64() }))
}

/// How full the context is, where an event or a thread says so.
pub fn context(v: &Value) -> Result<Context, String> {
    let measured = match v.get("context_measured") {
        Some(Value::Null) => None,
        _ => Some(number(v, "context_measured")?),
    };
    Ok(Context { measured, estimated: number(v, "context_estimated")?, ..Context::default() })
}

fn cost(v: &Value) -> Result<Cost, String> {
    Ok(match text(v, "kind")? {
        "settled" => Cost::Settled(
            v["picos"]
                .as_u64()
                .or_else(|| v["picos"].as_str()?.parse().ok())
                .ok_or("`skein` named a cost without a sum")?,
        ),
        "zero" => Cost::Settled(0),
        "not_metered" => Cost::NotMetered,
        "unknown" => Cost::Unknown,
        other => return Err(format!("`skein` named a cost this program does not know: {other}")),
    })
}

impl Story {
    /// `began`: when, for threads that do not say it themselves.
    pub fn new(name: &str, began: Ms) -> Self {
        Self {
            name: name.into(),
            at: began,
            copied: false,
            events: Vec::new(),
            seq: 0,
            partial: None,
            open: None,
            role: String::new(),
            sees: String::new(),
            folder: String::new(),
            reach: String::new(),
            route: None,
            answers: None,
            said: 0,
            differs: None,
            failed: None,
            local: false,
            free: None,
            sent: Vec::new(),
        }
    }

    pub fn put(&mut self, ev: Ev) {
        self.events.push(Event { at: self.at, who: self.name.clone(), ev });
    }

    /// A failure stands there once it is known that it was not he who stopped the work.
    pub fn settle(&mut self) {
        if let Some(why) = self.failed.take() {
            self.put(Ev::Failed { why, way: String::new() });
        }
    }

    /// Everything so far, with what is being written at the end.
    pub fn told(&self) -> Vec<Event> {
        let writes =
            self.partial.as_ref().map(|(at, t)| Event { at: *at, who: self.name.clone(), ev: Ev::Partial(t.clone()) });
        self.events.iter().cloned().chain(writes).collect()
    }

    /// One line, except those that say how things stand.
    pub fn hear(&mut self, v: &Value) -> Result<(), String> {
        if v["v"] != VERSION {
            return Err("this `skein` is another version than its application".into());
        }
        if v["event"] == "partial" {
            let (at, all) = self.partial.get_or_insert_default();
            *at = now();
            all.push_str(text(v, "text")?);
            return Ok(());
        }
        // Whatever is told next takes its place, or says that it broke off.
        self.partial = None;
        self.seq = v["seq"].as_u64().unwrap_or(self.seq);
        let ms = v["ms"].as_u64().unwrap_or(0);
        // A clock that was set back does not turn the conversation round.
        self.at =
            v["at"].as_u64().map_or(self.at.saturating_add(ms), |at| if self.copied { at } else { at.max(self.at) });
        // What a copy took over happened before the copy was made.
        self.copied = v["forked_from"].is_object() || (self.copied && v["at"].is_null());
        if v["event"] != "stopped" {
            self.settle();
        }
        match text(v, "event")? {
            "began" => {
                self.role = v["role"].as_str().map_or("no role recorded".into(), |r| format!("role {r}"));
                self.reach.clone_from(&self.role);
            }
            "terms" => self.terms(v)?,
            "model" => {
                let now = (text(v, "model")?.to_string(), text(v, "base_url")?.to_string());
                if self.answers.as_ref() != Some(&now) {
                    let words = format!("{} at {}", now.0, now.1);
                    match self.open.filter(|_| self.answers.is_none()) {
                        // The first one asked. What was said before it was said to nobody in particular.
                        Some(i) => {
                            if let Ev::Open { route, .. } = &mut self.events[i].ev {
                                *route = format!("first asked: {words}");
                            }
                        }
                        None => self.put(Ev::Route(words)),
                    }
                    self.answers = Some(now);
                }
            }
            "said" => self.words(v)?,
            "request" => {
                let payer = text(v, "payer")?;
                self.local = payer == "local";
                let owed = payer != "plan" && !(self.local && self.free == Some(true));
                self.put(Ev::Request { id: text(v, "id")?.into(), owed })
            }
            "reply" => {
                let count = |k: &str| v[k].as_u64();
                let answered = count("tokens_out").is_some() || !text(v, "text")?.is_empty();
                match cost(&v["cost"])? {
                    _ if !self.local => {}
                    Cost::Settled(0) if answered => self.free = self.free.or(Some(true)),
                    Cost::Settled(1..) => self.free = Some(false),
                    _ if answered => self.free = Some(false),
                    _ => {}
                }
                let reply = Ev::Reply {
                    id: text(v, "id")?.into(),
                    cost: cost(&v["cost"])?,
                    tin: count("tokens_in"),
                    cached: count("tokens_cached"),
                    written: count("tokens_cache_written"),
                    tout: count("tokens_out"),
                };
                self.put(reply);
                let differs = v["differs"].as_str().map(str::to_string);
                if let Some(d) = differs.clone().filter(|_| self.differs != differs) {
                    self.put(Ev::Differs(d));
                }
                self.differs = differs;
                let words = text(v, "text")?;
                if !words.trim().is_empty() {
                    // Some models end with empty lines.
                    self.put(Ev::Text(words.trim_end().into()));
                }
            }
            "tool" => {
                let (name, all) = (text(v, "name")?, sent(v));
                let id = text(v, "id")?.to_string();
                if !all.is_empty() {
                    let arg = crate::view::plural(all.len(), "helper");
                    self.sent = all.iter().map(|h| h.name.clone()).collect();
                    self.put(Ev::Tool { id: id.clone(), verb: "sent".into(), arg });
                    self.put(Ev::Sent { id, all });
                    return Ok(());
                }
                let (verb, arg) = match name {
                    "exec" => ("ran", v["argument"].as_str().unwrap_or("?")),
                    "read" => ("read", v["argument"].as_str().unwrap_or("?")),
                    "open" => ("opened", v["argument"].as_str().unwrap_or("?")),
                    "search" => ("searched", v["argument"].as_str().unwrap_or("?")),
                    _ => ("used", name),
                };
                self.put(Ev::Tool { id, verb: verb.into(), arg: arg.into() });
            }
            "tool_end" => {
                let ok = v["ok"].as_bool().ok_or("`skein` did not say whether a command succeeded")?;
                let out = text(v, "output")?.lines().map(str::to_string).collect();
                self.put(Ev::ToolEnd {
                    id: text(v, "id")?.into(),
                    end: text(v, "end")?.into(),
                    ok,
                    out,
                    cut: number(v, "omitted_bytes")?,
                    ms,
                    used: used(&v["used"])?,
                });
                self.sent.clear();
                let all = sent(v);
                if !all.is_empty() {
                    self.put(Ev::Sent { id: text(v, "id")?.into(), all });
                }
            }
            "changed" => {
                // So many files of one command are steps of their own.
                const MOST: usize = 8;
                let at = v["id"].as_str().unwrap_or("").to_string();
                let files = v["files"].as_array().ok_or("`skein` did not say what was changed")?;
                let mut more = Vec::new();
                for (i, f) in files.iter().enumerate() {
                    let path = self.below(text(f, "path")?);
                    let verb = match text(f, "how")? {
                        "new" => "created",
                        "gone" => "deleted",
                        _ => "edited",
                    };
                    let mut end = crate::view::counts(number(f, "added")?, number(f, "removed")?);
                    let mut out: Vec<String> = text(f, "patch")?.lines().map(str::to_string).collect();
                    if !out.iter().any(|l| l.starts_with("@@")) {
                        // A few words instead of a patch.
                        end = out.drain(..).next().unwrap_or(end);
                    }
                    if i >= MOST && files.len() > MOST + 1 {
                        more.push(format!("{verb} {path}  {end}"));
                        continue;
                    }
                    self.change(&at, verb, path, end, out);
                }
                if !more.is_empty() {
                    self.change(&at, "edited", format!("{} more files", more.len()), String::new(), more);
                }
                for path in v["lost"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let path = self.below(path.trim_end_matches('/'));
                    self.change(&at, "deleted", path, "/undo can't bring it back".into(), Vec::new());
                }
                if let Some(doubt) = v["doubt"].as_str() {
                    self.put(Ev::Lost(format!("{doubt}. So /undo will not touch it.")));
                }
            }
            "shortened" => {
                // Skein says how much it kept where it did this by itself.
                let now = match v["kept_tokens"].is_u64() {
                    true => "older output of commands is not sent any more, to make room. The model can read files again.",
                    false => "pictures and what the commands above printed are not sent any more. The model can read files again.",
                };
                self.put(Ev::Moved { what: "shorter", now: now.into(), reach: self.reach.clone() });
            }
            "search" => self.put(Ev::Searched(number(v, "price")?)),
            "busy" => {
                let seconds = v["seconds"].as_u64().ok_or("`skein` did not say when it asks again")?;
                let why = text(v, "why")?.trim_end_matches('.');
                let now = format!("{why}. The provider is asked again after {seconds} s.");
                self.put(Ev::Moved { what: "busy", now, reach: self.reach.clone() });
            }
            "undone" => {
                let files = v["files"].as_array().ok_or("`skein` did not say what was undone")?;
                let files: Vec<String> = files.iter().filter_map(Value::as_str).map(|f| self.below(f)).collect();
                let (are, they) = if files.len() == 1 { ("is", "it was") } else { ("are", "they were") };
                let what = match files.as_slice() {
                    [one] => one.clone(),
                    [some @ .., last] if some.len() < 4 => format!("{} and {last}", some.join(", ")),
                    many => format!("{} and {} more files", many[..3].join(", "), many.len() - 3),
                };
                let asked = v["asked"].as_str().unwrap_or("").trim_end_matches('.');
                let of = v["commands"].as_array().into_iter().flatten().filter_map(|c| Some(c.as_str()?.to_string()));
                self.put(Ev::Undone {
                    what: format!("{what} {are} as {they} before “{asked}”."), of: of.collect()
                });
            }
            "lost" => {
                let id = text(v, "id")?.to_string();
                self.sent.clear();
                let what = if v["cost"].is_null() {
                    self.put(Ev::ToolEnd {
                        id,
                        end: UNKNOWN_END.into(),
                        ok: false,
                        out: Vec::new(),
                        cut: 0,
                        ms: 0,
                        used: None,
                    });
                    "a command was started"
                } else {
                    self.put(Ev::Reply {
                        id,
                        cost: cost(&v["cost"])?,
                        tin: None,
                        cached: None,
                        written: None,
                        tout: None,
                    });
                    "a request was sent"
                };
                self.put(Ev::Lost(format!("{what}, and nothing is recorded about how it ended.")));
            }
            "failed" => {
                // It begins inside a sentence for the shell, and stands alone here. An address or a
                // file stays as it is written.
                let why = text(v, "why")?;
                let first = why.split(' ').next().unwrap_or_default().trim_end_matches([',', ':', ';']);
                let is_word = first.chars().all(|c| c.is_alphabetic() || c == '\'');
                let n = usize::from(is_word);
                self.failed =
                    Some(why.chars().take(n).flat_map(char::to_uppercase).chain(why.chars().skip(n)).collect());
            }
            "stopped" => {
                // What he did himself is no failure, and is said once.
                self.failed = self.failed.take().filter(|w: &String| !w.to_lowercase().starts_with(STOPPED));
                self.settle();
                self.put(Ev::Stopped(text(v, "why")?.into()));
            }
            "finished" => self.put(Ev::Done),
            "renewed" => {}
            other => return Err(format!("this `skein` tells of {other:?}, which its application does not know")),
        }
        Ok(())
    }

    /// One file that a command changed, as a step of its own below it.
    fn change(&mut self, at: &str, verb: &str, path: String, end: String, out: Vec<String>) {
        let id = format!("{at} {path}");
        self.put(Ev::Tool { id: id.clone(), verb: verb.into(), arg: path });
        self.put(Ev::ToolEnd { id, end, ok: true, out, cut: 0, ms: 0, used: None });
    }

    /// A path as it is seen from the thread's folder.
    fn below(&self, path: &str) -> String {
        let path = short(path);
        path.strip_prefix(&format!("{}/", self.folder)).unwrap_or(&path).to_string()
    }

    /// What the thread goes by from here on.
    fn terms(&mut self, v: &Value) -> Result<(), String> {
        let folders = |key: &str| -> Option<Vec<String>> {
            Some(v[key].as_array()?.iter().filter_map(Value::as_str).map(short).collect())
        };
        let reads = folders("reads").ok_or("`skein` did not say what commands may read")?;
        let writes = folders("writes").ok_or("`skein` did not say what commands may change")?;
        let sees = if let Some(who) = v["search"].as_str() {
            let pages = if v["web"] == true { ", reads public pages" } else { "" };
            format!("searches with {who}{pages}, none of your files")
        } else if v["web"] == true {
            "reads public pages, none of your files".into()
        } else if reads.is_empty() {
            "sees no files".into()
        } else {
            format!("can read {}", reads.join(", "))
        };
        let (model, folder) = (text(v, "model")?, short(text(v, "folder")?));
        let route = text(v, "brief")?.to_string();
        // Usually it reads the folder it is about, and then that goes without saying.
        let more: Vec<_> = reads.iter().filter(|r| **r != folder).cloned().collect();
        let mut sees = if reads.contains(&folder) { String::new() } else { format!(" · {sees}") };
        // That it can change something never does.
        if writes == [folder.clone()] {
            sees += " · can change files here only";
        } else if !writes.is_empty() {
            sees += &format!(" · can change files only in {}", writes.join(", "));
        }
        if reads.contains(&folder) && !more.is_empty() {
            sees += &format!(" · can read {} too", more.join(" and "));
        }
        // Of one that sees no files, the folder says nothing.
        let at = if reads.is_empty() { String::new() } else { format!("{folder} · ") };
        let reach = format!("{at}{}{sees}", self.role);
        let (moved, other) = (folder != self.folder, sees != self.sees);
        let may = if sees.is_empty() { "can only read this folder" } else { sees.trim_start_matches(" · ") };
        let (what, now) = match (moved, other) {
            (true, true) if !sees.is_empty() => ("folder", format!("from here on {folder} · {may}")),
            (true, _) => ("folder", format!("from here on {folder}")),
            _ => ("reach", may.to_string()),
        };
        (self.folder, self.reach, self.sees) = (folder, reach.clone(), sees);
        self.answers = Some((model.into(), text(v, "base_url")?.into()));
        if self.open.is_some() {
            if self.route.as_ref() != Some(&route) {
                self.put(Ev::Route(route.clone()));
            }
            if moved || other {
                self.put(Ev::Moved { what, now, reach });
            }
        }
        self.route = Some(route);
        Ok(())
    }

    fn words(&mut self, v: &Value) -> Result<(), String> {
        let mut words = picture::brief(text(v, "text")?, &picture::names(&v["pictures"]));
        let lead = v["by"] == "lead";
        if let Some(p) = v["piped"].as_str() {
            words += &match lead {
                true => format!("\n\n[{} bytes were given with this, word for word]", p.len()),
                false => format!("\n\n[{} bytes came through a pipe with this]", p.len()),
            };
        }
        if v["by"] == "piped" {
            words += "\n\n[this came through a pipe]";
        }
        if self.open.is_some() {
            if v["midway"] != true {
                self.put(Ev::Turn);
                // Said once for each question.
                self.differs = None;
            }
            self.said += 1;
            let id = format!("say{}", self.said);
            self.put(Ev::Heard { id, text: words, lead });
        } else {
            // What stood here until its first words were known.
            if matches!(self.events.first().map(|e| &e.ev), Some(Ev::Open { .. })) {
                self.events.clear();
            }
            self.open = Some(self.events.len());
            let route = self.route.clone().unwrap_or("route not recorded yet".into());
            self.put(Ev::Open {
                title: words,
                role: self.role.clone(),
                route,
                reach: self.reach.clone(),
                lead,
                timed: v["at"].is_u64(),
            });
            self.put(Ev::Turn);
        }
        Ok(())
    }
}
