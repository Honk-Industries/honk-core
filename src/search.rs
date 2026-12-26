//! Searching the web, for a helper that was sent to do it.
//!
//! Searching is sending: here a model writes words that go to a company. So it is a permission of its own,
//! beside that of reading pages, and what counts is not how the words look but what whoever writes them has
//! seen. Such a helper holds its task, what searches brought and the pages it opened. Its task is written by a
//! lead that has seen nothing of the owner's files, or it is the owner's own words (`words::seen`).
//!
//! One call sends one request, or none if a helper of the same turn has asked the same. It is on record with
//! the very queries before it goes, and never sent again by itself. The service says what it counted. It says
//! no price, so none is made up: its price in the settings only serves the stop line.
//!
//! What came is a stranger's word like a page, and each address in it gets a number, by which `web` opens it.
//! Another service is another file like `parallel`.

use crate::credential::read_key;
use crate::durability::{sha256_hex, ExclusiveLock};
use crate::engine::counted;
use crate::http_client::ToolCall;
use crate::interrupt::{self, is_cancelled};
use crate::journal::{now_ms, Effect, Journal, Outcome, Record, ToolResult};
use crate::web::{self, Address, Shelf};
use crate::{page, parallel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// What the model calls to search.
pub const NAME: &str = "search";
/// Of one query and of what is wanted, in letters.
const QUERY: usize = 200;
const GOAL: usize = 500;
/// Of what one search brought, shown at once: of each page, and of all, in letters.
const EACH: usize = 500;
const SHOWN: usize = 6000;
/// More were not asked for.
const PAGES: usize = 10;
const PATIENCE: Duration = Duration::from_secs(20);
/// With the wait for another helper that asks the same.
const WHOLE: Duration = Duration::from_secs(45);
const LARGEST: usize = 2 << 20;
/// Longer than a turn, in seconds.
const TURN: u64 = 24 * 3600;
/// How many seconds nobody asks a service that has trouble and doesn't say for how long.
const PAUSE: u64 = 5;

// ---- a service ----

/// One pinned way to search, from `search/NAME.json`, as a route is one way to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// The name of its file. Not said in it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub service: Kind,
    pub url: String,
    pub mode: String,
    /// The file with the key, never the key.
    pub credential_file: String,
    /// What one search costs, as he looked it up, and when. For the stop line, and for nothing else.
    pub price_usd: String,
    pub checked_on: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Parallel,
}

impl Service {
    pub fn check(&self) -> Result<(), String> {
        crate::money::PicoUsd::parse_decimal_str(&self.price_usd, false).map_err(|e| format!("price_usd: {e}"))?;
        crate::config::day(&self.checked_on).ok_or("checked_on: a day belongs here, as 2026-12-26")?;
        match self.service {
            Kind::Parallel => parallel::check(self),
        }
    }

    /// Who gets the queries, as he and the models are told.
    pub fn who(&self) -> String {
        match self.service {
            Kind::Parallel => format!("Parallel ({}, {})", crate::config::host(&self.url), self.mode),
        }
    }

    pub fn keeps(&self) -> &'static str {
        match self.service {
            Kind::Parallel => parallel::keeps(self),
        }
    }

    /// Whether it is the same in all that he would have to agree to. A price is only known about it.
    pub fn is(&self, other: &Self) -> bool {
        let (price_usd, checked_on) = (other.price_usd.clone(), other.checked_on.clone());
        Self { price_usd, checked_on, ..self.clone() } == *other
    }

    fn wordings(&self) -> usize {
        match self.service {
            Kind::Parallel => parallel::WORDINGS,
        }
    }

    fn body(&self, q: &Question) -> Value {
        match self.service {
            Kind::Parallel => parallel::body(self, q),
        }
    }
}

/// What a model asks for, in no particular service's form.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    /// The same in different words.
    pub queries: Vec<String>,
    #[serde(default)]
    pub goal: Option<String>,
}

/// What came of it, in no particular service's form either.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub id: String,
    /// What it says it counted, as it says it.
    pub counted: Option<Value>,
    pub warnings: Vec<String>,
    pub found: Vec<Found>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Found {
    pub url: String,
    pub title: Option<String>,
    pub dated: Option<String>,
    pub words: String,
}

/// One request as it goes out, on record before it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sent {
    /// The name of its settings.
    pub by: String,
    pub url: String,
    pub body: Value,
    /// What it was thought to cost then.
    pub price_usd: String,
}

/// How that ended. What it cost is in no reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ended {
    /// False if nothing left this machine.
    pub sent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    /// The number the service gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ---- the model's side ----

/// `opens`: whether it can also open what it finds.
pub fn tool_schema(s: &Service, opens: bool) -> Value {
    let most = s.wordings();
    let then = if opens {
        "open what looks closest to the source by its number ⟦n⟧"
    } else {
        "that is all there is to see"
    };
    let how = if most > 1 {
        format!("Up to {most} wordings of the same search, which count as one: not {most} different questions. ")
    } else {
        String::new()
    };
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!(
                "Search the web. What you write here goes to {}. You get up to ten pages with a few passages of each, \
                 kept whole in sN.txt in your folder; {then}. What was asked before in this turn, by you or by another \
                 helper, is not asked again and costs no search. The number of searches is limited, and each result \
                 says how many are left.",
                s.who()
            ),
            "parameters": {
                "type": "object",
                "additionalProperties": false,
                "required": ["queries"],
                "properties": {
                    "queries": {"type": "array", "minItems": 1, "maxItems": most, "items": {"type": "string", "maxLength": QUERY},
                        "description": format!("{how}Each three to six words that such a page would use itself, as names, \
                            terms, versions or the text of an error, and not your question.")},
                    "goal": {"type": "string", "maxLength": GOAL, "description": "What you want to know, in one \
                        sentence. It helps to choose the passages, and goes out too."}
                }
            }
        }
    })
}

pub fn is_call(arguments: &str) -> bool {
    serde_json::from_str::<Question>(arguments).is_ok()
}

/// The queries of a call, for whoever looks on.
pub fn meant(arguments: &str) -> Option<String> {
    let q: Question = serde_json::from_str(arguments).ok()?;
    Some(q.queries.join(" · ")).filter(|q| !q.is_empty())
}

fn asked(arguments: &str, s: &Service) -> Result<Question, String> {
    let mut q: Question = serde_json::from_str(arguments).map_err(|e| format!("invalid_tool_arguments: {e}"))?;
    q.goal = q.goal.filter(|g| !g.trim().is_empty());
    if q.queries.is_empty() || q.queries.len() > s.wordings() {
        return Err(format!("give between 1 and {} queries", s.wordings()));
    }
    let long = |t: &String, most: usize| t.chars().count() > most;
    if q.queries.iter().any(|t| t.trim().is_empty() || long(t, QUERY)) || q.goal.iter().any(|g| long(g, GOAL)) {
        return Err(format!("a query has between 1 and {QUERY} letters, and the goal no more than {GOAL}"));
    }
    Ok(q)
}

/// The same search, however it is spelled and in whatever order its wordings stand. What it is wanted for is
/// left out, as everybody says that in other words.
fn same(s: &Service, q: &Question) -> String {
    let plain = |t: &String| t.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let mut all: Vec<String> = q.queries.iter().map(plain).collect();
    all.sort();
    all.dedup();
    sha256_hex(json!([s.url, s.mode, all]).to_string().as_bytes())[..32].to_string()
}

// ---- asking ----

/// What all helpers of a turn share of a search.
#[derive(Serialize, Deserialize)]
struct Kept {
    at: u64,
    reply: Reply,
}

enum Turn {
    Here(Kept),
    /// Nobody else asks it while this is held.
    Mine(ExclusiveLock),
}

fn turn(shelf: &Shelf, key: &str, service: &str, until: Instant) -> Result<Turn, String> {
    let held = shelf.lock(&format!("search-{key}"), until)?;
    let there = fs::read(shelf.file(&format!("search-{key}"))).ok();
    if let Some(kept) = there.and_then(|raw| serde_json::from_slice(&raw).ok()) {
        return Ok(Turn::Here(kept));
    }
    let (this, all) = (format!("search-{key}-not"), format!("service-{service}-until"));
    // A service that rests for a moment is waited for: this search was not sent yet, so nothing is repeated.
    while let Some((_, end)) = web::said_until(&shelf.file(&all)).filter(|_| !shelf.file(&this).exists()) {
        let rest = Duration::from_secs(end.saturating_sub(now_ms() / 1000));
        if Instant::now() + rest + PATIENCE > until {
            break;
        }
        thread::sleep(rest.min(Duration::from_millis(500)));
    }
    let rests = web::said_until(&shelf.file(&all)).map(|(why, end)| (why, end.saturating_sub(now_ms() / 1000)));
    let (this, none) = (web::said_until(&shelf.file(&this)), "; go on without searching");
    match (rests, this) {
        // What nobody can mend in this turn is said without a time.
        (Some((why, left)), _) if left > 3600 => Err(format!("{why}{none}")),
        (_, Some((why, _))) => Err(format!("{why}; the same is not sent twice in a turn, so use other words")),
        (Some((why, left)), None) => Err(format!("{why}, and is not asked again for {}", counted(left, "second"))),
        (None, None) => Ok(Turn::Mine(held)),
    }
}

/// One request, and what of it is shared with the others.
fn ask(shelf: &Shelf, s: &Service, key: &str, secret: &str, body: &Value, left: Duration) -> (Ended, Option<Kept>) {
    let mut end = Ended { sent: true, http_status: None, search: None, counted: None, error: None };
    let not = |why: &str, name: &str, seconds: u64| {
        web::say_until(&shelf.file(name), now_ms() / 1000 + seconds, why);
    };
    let (this, all) = (format!("search-{key}-not"), format!("service-{}-until", s.name));
    let header = match s.service {
        Kind::Parallel => parallel::KEY,
    };
    // Before it goes: whoever asks the same is told so too if nobody lives to say what came of it.
    not("it was sent already, and what came of it is not known", &this, TURN);
    let (status, wait, raw) = match web::post(&s.url, (header, secret), body, PATIENCE.min(left), LARGEST) {
        Ok(reply) => reply,
        Err((sent, e)) => {
            // What did not leave can be tried again. What may have left may have been counted.
            match sent {
                true => not(&e, &this, TURN),
                false => drop(fs::remove_file(shelf.file(&this))),
            }
            (end.sent, end.error) = (sent, Some(e));
            return (end, None);
        }
    };
    end.http_status = Some(status);
    // Nobody but the service is ever told the key, not even if it says it back.
    let raw = String::from_utf8_lossy(&raw).replace(secret, "[key]").into_bytes();
    if status != 200 {
        let said = match s.service {
            Kind::Parallel => parallel::why(&raw),
        };
        // It is somebody else's text, and must not hold the key or steer a terminal.
        let said = said
            .map_or(String::new(), |w| format!(": {}", short(&short(&w, usize::MAX).replace(secret, "[key]"), 300)));
        let e = format!("{} answered HTTP {status}{said}", s.name);
        not(&e, &this, TURN);
        match status {
            // The key, the money or the account: the same for everybody until he has seen to it.
            401..=403 => not(&e, &all, TURN),
            408 | 429 | 500.. => not(&e, &all, wait.unwrap_or(PAUSE).clamp(1, 3600)),
            _ => {}
        }
        end.error = Some(e);
        return (end, None);
    }
    let reply = match s.service {
        Kind::Parallel => parallel::read(&raw),
    };
    match reply {
        Err(e) => {
            not(&format!("{}: {e}", s.name), &this, TURN);
            end.error = Some(format!("{}: {e}", s.name));
            (end, None)
        }
        Ok(reply) => {
            (end.search, end.counted) = (Some(short(&reply.id, 200)), reply.counted.clone());
            let kept = Kept { at: now_ms(), reply };
            // Without it the next one asks again, and nothing else is lost.
            let _ = shelf.keep(&format!("search-{key}"), &serde_json::to_vec(&kept).unwrap_or_default());
            (end, Some(kept))
        }
    }
}

/// What a helper may still do in this turn.
pub(crate) struct Room<'a> {
    pub service: &'a Service,
    /// It may open pages too.
    pub opens: bool,
    pub shelf: &'a Arc<Shelf>,
    pub left: Duration,
    pub searches: u32,
}

/// Search. Also what goes on record before the result, and whether a search was used up. `may`: what the stop
/// line says, looked at only if something would be sent.
pub(crate) fn run(
    room: &Room,
    call: &ToolCall,
    id: &str,
    j: &mut Journal,
    may: impl FnOnce(&Journal) -> Result<(), String>,
) -> Result<(ToolResult, Option<Record>, bool), String> {
    let s = room.service;
    let refuse = |ran: bool, error: String| {
        let content = json!({"error": error}).to_string();
        ToolResult { ran, error: Some(error), content, used: None }
    };
    let not = |ran: bool, e: String| Ok::<_, String>((refuse(ran, e), None, false));
    let q = match asked(&call.function.arguments, s) {
        Ok(q) => q,
        Err(e) => return not(false, e),
    };
    let began = Instant::now();
    let until = began + WHOLE.min(room.left);
    let key = same(s, &q);
    let mine = {
        let (shelf, key, name) = (Arc::clone(room.shelf), key.clone(), s.name.clone());
        interrupt::beside(move || turn(&shelf, &key, &name, until), WHOLE.min(room.left)).and_then(|t| t)
    };
    let (kept, shared, used) = match mine {
        Err(e) => return not(false, format!("nothing was sent: {e}")),
        Ok(Turn::Here(kept)) => (kept, true, false),
        Ok(Turn::Mine(held)) => {
            if room.searches == 0 {
                return not(
                    false,
                    "nothing was sent: the searches of this turn are used up; go on with what you have".into(),
                );
            }
            if let Err(e) = may(j) {
                return not(false, format!("nothing was sent: {e}"));
            }
            let secret = match read_key(&s.credential_file) {
                Ok(key) => key,
                Err(e) => return not(false, format!("nothing was sent: {e}")),
            };
            let body = s.body(&q);
            let of = format!("{id}-search");
            let sent =
                Sent { by: s.name.clone(), url: s.url.clone(), body: body.clone(), price_usd: s.price_usd.clone() };
            j.append(Record::Intent { id: of.clone(), effect: Effect::Search(sent) })?;
            let asked = Instant::now();
            let left = until.saturating_duration_since(asked);
            let lost =
                |sent: bool, e: String| Ended { sent, http_status: None, search: None, counted: None, error: Some(e) };
            let (end, kept) = if is_cancelled() {
                (lost(false, "stopped_by_owner: you stopped it before anything was sent".into()), None)
            } else {
                let (shelf, s, key) = (Arc::clone(room.shelf), s.clone(), key.clone());
                let work = move || {
                    let done = ask(&shelf, &s, &key, &secret, &body, left);
                    drop(held);
                    done
                };
                interrupt::beside(work, left).unwrap_or_else(|e| (lost(true, e), None))
            };
            let (error, used) = (end.error.clone(), end.sent);
            let duration_ms = asked.elapsed().as_millis() as u64;
            j.append(Record::Receipt { id: of, duration_ms, outcome: Outcome::Search(end) })?;
            match kept {
                Some(kept) => (kept, false, true),
                None => {
                    let e = error.unwrap_or_else(|| "it ended without a word".into());
                    return Ok((refuse(true, e), None, used));
                }
            }
        }
    };
    let left = room.searches - u32::from(used);
    let number = 1 + j.thread().records.iter().filter(|r| matches!(r, Record::Search { .. })).count() as u64;
    let known: Vec<String> = web::known(j.thread()).into_iter().map(str::to_string).collect();
    let told = tell(&kept.reply, known, room.opens);
    let mut content = json!({
        "file": format!("s{number}.txt"),
        "by": s.name,
        "pages": told.pages,
        "output": told.shown,
        "searches_left": left,
    });
    if shared {
        content["asked_before"] = json!("this was asked in this turn already, so nothing was sent, and the passages were chosen for whoever asked first");
    }
    if told.pages == 0 {
        content["output"] = json!("Nothing was found. Try other words, or fewer.");
    }
    if told.dropped > 0 {
        content["left_out"] = json!(format!("{} whose address Skein does not open", counted(told.dropped, "page")));
    }
    if !kept.reply.warnings.is_empty() {
        let all = kept.reply.warnings.iter().take(5).map(|w| short(w, 300)).collect::<Vec<_>>();
        content["warnings"] = json!(all.join("; "));
    }
    let record = Record::Search {
        id: id.to_string(),
        number,
        by: s.name.clone(),
        queries: q.queries,
        // The goal of the first one went out, and not this one.
        goal: q.goal.filter(|_| !shared),
        asked_at: kept.at,
        shared,
        pages: told.pages as u32,
        text: told.text,
        links: told.links,
    };
    let done = ToolResult { ran: true, error: None, content: content.to_string(), used: None };
    Ok((done, Some(record), used))
}

struct Told {
    pages: usize,
    dropped: u64,
    /// All of it, and what the model is shown at once.
    text: String,
    shown: String,
    links: Vec<String>,
}

/// Strangers wrote this: what nobody would see is taken out, and nothing in it looks like a number of ours.
fn short(text: &str, most: usize) -> String {
    let clean: String = text.chars().filter_map(page::plain).collect();
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(most) {
        Some((at, _)) => format!("{} …", &line[..at]),
        None => line,
    }
}

fn tell(reply: &Reply, known: Vec<String>, opens: bool) -> Told {
    let mut out = Told { pages: 0, dropped: 0, text: String::new(), shown: String::new(), links: Vec::new() };
    let mut seen: Vec<String> = Vec::new();
    for f in reply.found.iter().take(PAGES) {
        let Ok(address) = Address::parse(&f.url) else {
            out.dropped += 1;
            continue;
        };
        let address = address.as_str().to_string();
        if seen.contains(&address) {
            continue;
        }
        let number = known.iter().chain(&out.links).position(|k| *k == address).map(|n| n + 1);
        let mark = if opens {
            let n = number.unwrap_or_else(|| {
                out.links.push(address.clone());
                known.len() + out.links.len()
            });
            format!("{}{n}{} ", page::MARKS[0], page::MARKS[1])
        } else {
            String::new()
        };
        let title = f.title.as_deref().map(|t| short(t, 200)).filter(|t| !t.is_empty());
        let dated = f.dated.as_deref().map(|d| format!("dated {} by the service", short(d, 20)));
        let about = [title, dated].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let about = if about.is_empty() { about } else { format!("\n{about}") };
        let head = format!("{mark}{address}{about}");
        let words: String = f.words.chars().filter_map(page::plain).collect();
        out.text += &format!("{head}\n{}\n\n", words.trim());
        let one = format!("{head}\n{}\n\n", short(&words, EACH));
        if out.shown.chars().count() + one.chars().count() <= SHOWN {
            out.shown += &one;
        } else {
            out.shown += &format!("{head}\n\n");
        }
        seen.push(address);
        out.pages += 1;
    }
    out.text.truncate(out.text.trim_end().len());
    out.shown.truncate(out.shown.trim_end().len());
    out
}

/// What was searched for, for whoever sent the helper: from the record, and not from what it says it did.
pub(crate) fn told(records: &[Record]) -> Vec<String> {
    let one = |r: &Record| match r {
        Record::Search { by, queries, pages, shared, .. } => {
            let all = queries.iter().map(|q| format!("{:?}", short(q, 200))).collect::<Vec<_>>().join(", ");
            let who = if *shared { "asked before in this turn".to_string() } else { format!("by {by}") };
            Some(format!("{all}: {}, {who}", counted((*pages).into(), "page")))
        }
        Record::Receipt { outcome: Outcome::Search(Ended { error: Some(e), .. }), .. } => {
            Some(format!("failed: {}", short(e, 200)))
        }
        _ => None,
    };
    records.iter().filter_map(one).collect()
}
