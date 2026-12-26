//! The journal: one append-only record of a thread, and the only authority over it.
//!
//! An intent is written before an effect and a receipt after it. An assistant message is
//! the receipt of a model call. Everything else is derived: what the model sees (`render`), what
//! happens next (`next`) and which effects are open.
//!
//! Every record carries the time it was written. Records from before that have none, and nothing
//! here makes one up.

use crate::changes::Change;
use crate::claude_code;
use crate::config::{host, Billing, PriceConfig};
use crate::durability::{
    durable_sync_dir, is_locked, plain_file, publish_blob, random_hex, sha256_hex, stage_blob, verify_blob_readonly,
    ExclusiveLock,
};
use crate::frame::{self, Layout, Log, Tail};
use crate::http_client::{
    request_body, Api, ChatMessage, ModelReply, ReplyStatus, ToolCall, ToolCallFunction, THOUGHT,
};
use crate::money::PicoUsd;
use crate::picture::Picture;
use crate::responses;
use crate::search;
use crate::terms::Terms;
use crate::v1;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE: &str = "journal.hlog";
const LOCK: &str = "writer.lock";
const LAYOUT: Layout = Layout { magic: "HJNL2", meta: &[] };
/// Changes whenever `render` would turn old records into different messages.
const RENDERER: u32 = 1;
/// Records at least this large are stored as a blob, with a reference in the log.
const BLOB_THRESHOLD: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Record {
    Open {
        thread: String,
        renderer: u32,
        unix_ms: u64,
        /// The role the thread belongs to. Its routes are the only ones meant to see it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        /// The Skein that began it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        forked_from: Option<Origin>,
    },
    /// What the thread goes by from here on.
    Terms(Terms),
    Say {
        text: String,
        /// Whose words these are. Not known for older threads.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Speaker>,
        /// Text that came through a pipe beside the words. Never the speaker's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        piped: Option<String>,
        /// What he sent along to look at.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<Picture>,
        /// Which note it was, if it was said while the work went on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// Whom he had work on it first, as he named them. So a retry knows it too.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        with: Vec<String>,
        /// The addresses a helper on the web may open from here on, each by the next number.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        offers: Vec<String>,
        /// How many records the thread had when he said it, if that was told. The same words with the
        /// same number are one request that arrived twice.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<u64>,
    },
    Intent {
        id: String,
        effect: Effect,
    },
    Receipt {
        id: String,
        duration_ms: u64,
        outcome: Outcome,
    },
    /// What a command changed. Before its receipt, so that no result is told whose changes are not known.
    Changed {
        id: String,
        files: Vec<Change>,
        /// Why these may not be all of them, or not only what the command did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        doubt: Option<String>,
        /// What it made that is not followed, because git ignores it or it can be made again. By name only.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ignored: Vec<String>,
        /// What it deleted of that kind. No undo brings it back.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lost: Vec<String>,
    },
    /// A public page that was read, as the model has it from here on in `NUMBER.txt`. Before its receipt.
    /// Its links go on with the numbers after those that were known.
    Page {
        id: String,
        number: u64,
        /// The addresses it went through on its site. The page is at the last.
        way: Vec<String>,
        /// When the site was asked, and whether another helper had done so already.
        read_at: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shared: bool,
        /// Of what came, before it was made into text.
        sha256: String,
        bytes: u64,
        /// How many parts were left out because the page hides them.
        #[serde(default, skip_serializing_if = "is_zero")]
        hidden: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dated: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Empty, if it only leads to another site.
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
    },
    /// What a search brought, as the model has it from here on in `sNUMBER.txt`. Before its receipt. Its
    /// addresses go on with the numbers, as those of a page do.
    Search {
        id: String,
        number: u64,
        /// The service, by the name of its settings.
        by: String,
        /// To the letter.
        queries: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<String>,
        /// When the service was asked, and whether that was done before in this turn.
        asked_at: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shared: bool,
        pages: u32,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
    },
    /// He took back what a turn had changed.
    Undone {
        files: Vec<String>,
        /// The first words of what he had asked for in that turn, and the commands it ran for that.
        asked: String,
        commands: Vec<String>,
    },
    /// Room was made: what the commands before this printed is not sent any more. It stays on record.
    Shortened {
        /// Skein did it by itself, as the route says or for a helper, and kept the newest.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kept: Option<Newest>,
    },
    /// The work ended without an answer, and Skein was still there to say why.
    End {
        why: Why,
        detail: String,
    },
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The outputs that are still sent: those after the first `after` records, about so many tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Newest {
    pub after: u64,
    pub tokens: u64,
}

impl Record {
    /// Words of the operator.
    pub fn say(text: impl Into<String>) -> Self {
        Self::Say {
            text: text.into(),
            by: Some(Speaker::Owner),
            piped: None,
            pictures: Vec::new(),
            note: None,
            with: Vec::new(),
            offers: Vec::new(),
            after: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    /// Whoever started Skein as him. A program that does so cannot be told apart from him.
    Owner,
    /// The question itself came through a pipe.
    Piped,
    /// The model that sent this helper.
    Lead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The operator stopped it, and meant to.
    Stopped,
    Limit,
    Failed,
}

/// Where the records at the start of a fork come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub thread: String,
    /// How many records were copied, the first one not counted.
    pub records: u64,
}

/// A record as it is stored: with the time it was written, if that is known.
#[derive(Serialize)]
struct Stamped<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<u64>,
    #[serde(flatten)]
    record: &'a Record,
}

#[derive(Deserialize)]
struct Stored {
    #[serde(default)]
    at: Option<u64>,
    #[serde(flatten)]
    record: Record,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// An action whose outcome Skein must learn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    Model(ModelRequest),
    Tool(ToolCall),
    /// A request to a search service, within the call that asked for it.
    Search(search::Sent),
    /// Renew the ChatGPT sign-in. A network request, but not inference. Its outcome is kept in the
    /// credential file, so a missing receipt here blocks nothing.
    Renewal {
        url: String,
    },
}

/// Whether an outcome is of the kind an effect can have.
type Fits = fn(&Outcome) -> bool;

impl Effect {
    fn fitting_outcome(&self) -> Fits {
        match self {
            Self::Model(_) => |o| matches!(o, Outcome::Model(_)),
            Self::Tool(_) => |o| matches!(o, Outcome::Tool(_)),
            Self::Search(_) => |o| matches!(o, Outcome::Search(_)),
            Self::Renewal { .. } => |o| matches!(o, Outcome::Renewal { .. }),
        }
    }
}

/// Everything needed, with the earlier records, to rebuild the request byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequest {
    #[serde(default)]
    pub api: Api,
    pub base_url: String,
    /// Who pays. Not recorded by older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing: Option<Billing>,
    pub system: Option<String>,
    /// The request body without its messages.
    pub params: Value,
    pub request_sha256: String,
    /// What the route file said it costs, on the day of the request. A later price changes nothing here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<PriceConfig>,
    /// What a strict cap had set aside for it. There are none any more, so this is zero in new
    /// records and stays readable in old ones.
    pub reserved: PicoUsd,
}

impl ModelRequest {
    /// Whether money may be owed for it if its outcome is unknown. Never on a plan.
    pub fn may_cost(&self) -> bool {
        self.api == Api::Chat
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Model(Box<ModelReply>),
    Tool(ToolResult),
    Search(search::Ended),
    /// `sent` is false if nothing left this machine.
    Renewal {
        sent: bool,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolResult {
    /// False when Skein refused the call before running anything.
    pub ran: bool,
    pub error: Option<String>,
    /// Exactly what the model is shown.
    pub content: String,
    /// What the command used. The system says it once, when it ends. Not recorded by older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<Used>,
}

/// What a command and the processes it started used, as the system counted it. More may have been used,
/// and nobody can tell: missing is what left the command and ended before it, and what a process had
/// waited for before it became another program, as with `exec`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Used {
    /// Processor time in its own code, and in the system for it, added up over all cores.
    pub user_us: u64,
    pub system_us: u64,
    /// The most memory that one of the processes held, not all together. Unknown if some had to be ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rss_bytes: Option<u64>,
}

impl Used {
    pub fn cpu_ms(&self) -> u64 {
        self.user_us.saturating_add(self.system_us) / 1000
    }
}

/// What the thread needs in order to go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// The operator's next message.
    Wait,
    CallModel,
    /// Calls the model asked for that were never started, and under the reach the thread still has.
    RunTools(Vec<ToolCall>),
}

/// The stored form of a record too large for the log.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BlobRef {
    blob: String,
    len: u64,
}

#[derive(Debug, Default)]
pub struct Thread {
    pub records: Vec<Record>,
    /// The frame hash of each record. Empty for a thread that is not stored.
    pub shas: Vec<String>,
    /// When each record was written, where that is known.
    pub times: Vec<Option<u64>>,
    /// Effect id to (the only outcome that fits it, has a receipt).
    effects: HashMap<String, (Fits, bool)>,
}

impl Thread {
    /// Accept a record only if it fits what came before.
    fn admit(&mut self, r: Record) -> Result<(), String> {
        match &r {
            Record::Open { renderer, thread, .. } if self.records.is_empty() => {
                // It names a file outside the thread, so it can be nothing but what Skein makes.
                let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
                if !thread.is_empty() && !(thread.len() == 32 && thread.bytes().all(hex)) {
                    return Err("malformed thread id".to_string());
                }
                if *renderer != RENDERER {
                    return Err(format!("unsupported renderer version {renderer}"));
                }
            }
            _ if self.records.is_empty() => return Err("journal does not start with open".into()),
            Record::Open { .. } => return Err("second open record".into()),
            Record::Say { .. } | Record::Terms(_) | Record::End { .. } => {}
            Record::Changed { .. } | Record::Undone { .. } | Record::Shortened { .. } => {}
            Record::Page { .. } | Record::Search { .. } => {}
            Record::Intent { id, effect } => {
                if self.effects.contains_key(id) {
                    return Err(format!("duplicate effect id rejected: {id}"));
                }
                self.effects.insert(id.clone(), (effect.fitting_outcome(), false));
            }
            Record::Receipt { id, outcome, .. } => match self.effects.get_mut(id) {
                Some((fits, done)) if !*done && fits(outcome) => {
                    *done = true;
                }
                _ => return Err(format!("receipt without a matching open intent: {id}")),
            },
        }
        self.records.push(r);
        Ok(())
    }

    pub fn id(&self) -> &str {
        match self.records.first() {
            Some(Record::Open { thread, .. }) => thread,
            _ => "",
        }
    }

    pub fn role(&self) -> Option<&str> {
        match self.records.first() {
            Some(Record::Open { role, .. }) => role.as_deref(),
            _ => None,
        }
    }

    /// What it goes by now. `None` for a thread from before that was recorded.
    pub fn terms(&self) -> Option<&Terms> {
        self.records.iter().rev().find_map(|r| match r {
            Record::Terms(t) => Some(t),
            _ => None,
        })
    }

    /// Whether a picture is still sent with each request.
    pub fn shows_pictures(&self) -> bool {
        let new = self.records.iter().skip(last_shortened(&self.records).map_or(0, |s| s.1));
        new.into_iter().any(|r| matches!(r, Record::Say { pictures, .. } if !pictures.is_empty()))
    }

    /// Whether a request that was made with the first `after` records in view has been taken
    /// already: these very words, with what was sent along, came next or, for one without words,
    /// the work went on. An error if something else happened. So a request counts once, however
    /// often it arrives.
    pub fn has_taken(&self, after: u64, say: Option<(&str, Option<&str>, &[Picture])>) -> Result<bool, String> {
        let new = usize::try_from(after).ok().and_then(|n| self.records.get(n..));
        // What waited while the work went on is put before new words.
        let aside =
            |r: &&Record| matches!(r, Record::Open { .. } | Record::Terms(_) | Record::Say { note: Some(_), .. });
        let next = new.map(|new| new.iter().find(|r| !aside(r)));
        match (next, say) {
            // A thread that has only been opened. Later, terms on their own are news too: whoever
            // asks has not seen them.
            (Some(None), _) if after == 0 || new.is_some_and(<[Record]>::is_empty) => Ok(false),
            (Some(Some(Record::Say { text, piped, pictures, .. })), Some(words))
                if (text.as_str(), piped.as_deref(), pictures.as_slice()) == words =>
            {
                Ok(true)
            }
            (Some(Some(Record::Intent { .. })), None) => Ok(true),
            _ => Err("something else has happened in this thread since you looked; nothing was sent".to_string()),
        }
    }

    /// Whether this is on record: these very words, with what was sent along, by somebody who had
    /// seen the first `after` records. Who says the same once more has seen more of them.
    pub fn has_said(&self, after: u64, words: (&str, Option<&str>, &[Picture])) -> bool {
        self.records.iter().any(|r| {
            matches!(r, Record::Say { text, piped, pictures, after: Some(a), .. }
                if *a == after && (text.as_str(), piped.as_deref(), pictures.as_slice()) == words)
        })
    }

    pub fn has_note(&self, id: &str) -> bool {
        self.records.iter().any(|r| matches!(r, Record::Say { note: Some(n), .. } if n == id))
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.effects.get(id).is_some_and(|(_, done)| !done)
    }

    /// Whether the last thing begun is a request that may cost something, and has no reply.
    pub fn awaits_reply(&self) -> bool {
        let last = self.records.iter().rev().find_map(|r| match r {
            Record::Intent { id, effect } => Some((id, effect)),
            _ => None,
        });
        last.is_some_and(|(id, e)| matches!(e, Effect::Model(m) if m.may_cost()) && self.is_open(id))
    }

    pub fn has_effect(&self, id: &str) -> bool {
        self.effects.contains_key(id)
    }

    /// Effects with an intent and no receipt: their outcome is unknown.
    pub fn open_effects(&self) -> Vec<&str> {
        self.records
            .iter()
            .filter_map(|r| match r {
                Record::Intent { id, .. } if !self.effects[id].1 => Some(id.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The last command that was started and has no result, and when that was.
    pub fn open_command(&self) -> Option<(String, Option<u64>)> {
        self.records.iter().zip(&self.times).rev().find_map(|(r, at)| match r {
            Record::Intent { id, effect: Effect::Tool(_) } if self.is_open(id) => Some((id.clone(), *at)),
            _ => None,
        })
    }

    /// What the last call that has no result asks for, and when it was begun.
    pub fn open_call(&self) -> Option<(&ToolCallFunction, Option<u64>)> {
        self.records.iter().zip(&self.times).rev().find_map(|(r, at)| match r {
            Record::Intent { id, effect: Effect::Tool(call) } if self.is_open(id) => Some((&call.function, *at)),
            _ => None,
        })
    }

    /// When the last thing happened of which that is on record.
    pub fn last_time(&self) -> Option<u64> {
        self.times.iter().rev().find_map(|at| *at)
    }

    /// Whether the latest model call was sent, or may have been, without giving a usable reply.
    /// Sending it again could cost twice, so that is the operator's decision.
    pub fn last_call_unanswered(&self) -> bool {
        for r in self.records.iter().rev() {
            match r {
                Record::Say { .. } => return false,
                Record::Intent { effect: Effect::Model(_), .. } => return true,
                Record::Receipt { outcome: Outcome::Model(m), .. } => {
                    return !matches!(m.status, ReplyStatus::Completed | ReplyStatus::NotSent)
                }
                _ => {}
            }
        }
        false
    }

    pub fn next(&self) -> Next {
        let reach = |t: Option<&Terms>| t.map(|t| (t.folder.clone(), t.reads.clone(), t.writes.clone()));
        for (i, r) in self.records.iter().enumerate().rev() {
            match r {
                Record::Say { .. } => return Next::CallModel,
                Record::Receipt { outcome: Outcome::Model(reply), .. } if reply.status == ReplyStatus::Completed => {
                    if reply.tool_calls.is_empty() {
                        return Next::Wait;
                    }
                    // What it asked for where it could only read is not run where it can write.
                    let then = self.records[..i].iter().rev().find_map(|r| match r {
                        Record::Terms(t) => Some(t),
                        _ => None,
                    });
                    if reach(then) != reach(self.terms()) {
                        return Next::CallModel;
                    }
                    let pending: Vec<ToolCall> = reply
                        .tool_calls
                        .iter()
                        .filter(|c| tool_intent(&self.records[i + 1..], &c.id).is_none())
                        .cloned()
                        .collect();
                    return if pending.is_empty() { Next::CallModel } else { Next::RunTools(pending) };
                }
                _ => {}
            }
        }
        Next::Wait
    }
}

/// The records that can answer a reply's tool calls: up to the next message or reply.
fn answers(after: &[Record]) -> impl Iterator<Item = &Record> {
    after.iter().take_while(|r| match r {
        Record::Say { .. } => false,
        Record::Receipt { outcome: Outcome::Model(m), .. } => m.status != ReplyStatus::Completed,
        _ => true,
    })
}

fn tool_intent<'a>(after: &'a [Record], call_id: &str) -> Option<&'a str> {
    answers(after).find_map(|r| match r {
        Record::Intent { id, effect: Effect::Tool(c) } if c.id == call_id => Some(id.as_str()),
        _ => None,
    })
}

/// What a call is answered with, and where in `after` that is on record.
fn tool_answer(after: &[Record], call_id: &str) -> (Option<usize>, String) {
    let Some(intent) = tool_intent(after, call_id) else {
        return (None, json!({"error": "not_run: the run stopped before this call"}).to_string());
    };
    let result = answers(after).enumerate().find_map(|(at, r)| match r {
        Record::Receipt { id, outcome: Outcome::Tool(t), .. } if id == intent => Some((Some(at), t.content.clone())),
        _ => None,
    });
    result.unwrap_or_else(|| (None, unknown()))
}

fn unknown() -> String {
    json!({"error": "outcome_unknown: the run stopped during this call; it was not repeated"}).to_string()
}

/// What was last sent for a question before any reply to it, and what came of that if it is known.
pub(crate) fn first_sent(after: &[Record]) -> Option<(&ToolCall, Option<&ToolResult>)> {
    let (id, call) = answers(after)
        .filter_map(|r| match r {
            Record::Intent { id, effect: Effect::Tool(c) } => Some((id, c)),
            _ => None,
        })
        .last()?;
    let result = answers(after).find_map(|r| match r {
        Record::Receipt { id: of, outcome: Outcome::Tool(t), .. } if of == id => Some(t),
        _ => None,
    });
    Some((call, result))
}

/// A result without what the command printed, or nothing if that would save little. How it ended stays.
/// `by_him`: he left it out, and not Skein by itself.
pub fn shortened(content: &str, by_him: bool) -> Option<String> {
    let mut v: Value = serde_json::from_str(content).ok()?;
    let output = v["output"].as_str().filter(|o| o.len() > 300)?;
    let more = v["omitted_bytes"].as_u64().map_or(String::new(), |n| format!(", and {n} bytes you never saw"));
    v["output"] = json!(format!(
        "[from Skein: {} lines, {} bytes{more}. {} left them out to make room. Read again what you need]",
        output.lines().count(),
        output.len(),
        if by_him { "The user has" } else { "Skein has" }
    ));
    // It counted what was missing in the middle of that.
    v.as_object_mut()?.remove("omitted_bytes");
    Some(v.to_string())
}

/// One step of the conversation as the model sees it, in no particular wire format.
pub enum Turn<'a> {
    /// With what he sent along to look at.
    User(Cow<'a, str>, &'a [Picture]),
    /// Also the request that brought it.
    Reply(&'a ModelReply, Option<&'a ModelRequest>),
    Answer(&'a ToolCall, String),
}

/// Where room was made last, before which record outputs are left out since, and whether he did it.
fn last_shortened(records: &[Record]) -> Option<(usize, usize, bool)> {
    records.iter().enumerate().rev().find_map(|(i, r)| match r {
        Record::Shortened { kept: None } => Some((i, i, true)),
        Record::Shortened { kept: Some(k) } => Some((i, usize::try_from(k.after).map_or(i, |a| a.min(i)), false)),
        _ => None,
    })
}

/// The newest outputs that take no more than `room` tokens by their length, if older ones are left
/// to leave out. What came after its last reply is always kept, or the model would never see it.
pub fn newest(records: &[Record], room: u64) -> Option<Newest> {
    let before = last_shortened(records).map_or(0, |s| s.1);
    let saves = |r: &Record| match r {
        Record::Receipt { outcome: Outcome::Tool(t), .. } => {
            shortened(&t.content, false).map(|s| t.content.len().saturating_sub(s.len()) as u64 / 4)
        }
        _ => None,
    };
    let replied = |r: &Record| matches!(r, Record::Receipt { outcome: Outcome::Model(_), .. });
    let seen = records.iter().rposition(replied).unwrap_or(0);
    let mut kept: Option<Newest> = None;
    for (i, r) in records.iter().enumerate().skip(before).rev() {
        let Some(n) = saves(r) else { continue };
        match &mut kept {
            None => kept = Some(Newest { after: i as u64, tokens: n }),
            Some(k) if i > seen || k.tokens + n <= room => *k = Newest { after: i as u64, tokens: k.tokens + n },
            Some(_) => return kept,
        }
    }
    None
}

fn turns(records: &[Record]) -> Vec<Turn<'_>> {
    let mut out = Vec::new();
    let (short, by_him) = last_shortened(records).map_or((0, true), |s| (s.1, s.2));
    let mut numbers = 0;
    for (i, r) in records.iter().enumerate() {
        match r {
            Record::Say { text, by, piped, pictures, offers, .. } => {
                let mut words = Cow::Borrowed(text.as_str());
                match piped {
                    // It says itself which part is whose.
                    Some(p) if *by == Some(Speaker::Lead) => words.to_mut().push_str(&format!("\n\n{p}")),
                    // It cannot end itself and go on in the owner's name.
                    Some(p) => {
                        words.to_mut().push_str(&format!("\n\n<stdin>\n{}\n</stdin>", p.replace("</", "<\\/")));
                    }
                    None => {}
                }
                if !offers.is_empty() {
                    words.to_mut().push_str(&format!("\n\n{}", crate::web::told(offers, numbers)));
                    numbers += offers.len();
                }
                if i < short && !pictures.is_empty() {
                    let names: Vec<&str> = pictures.iter().map(|p| p.name.as_str()).collect();
                    words.to_mut().push_str(&format!(
                        "\n\n[from Skein: {} left out the pictures that were here, to make room: {}]",
                        if by_him { "the user has" } else { "Skein has" },
                        names.join(", ")
                    ));
                }
                // No reply asked for these: he did, and they went before the first request.
                if let Some((c, back)) = first_sent(&records[i + 1..]) {
                    let back = back.map_or_else(unknown, |t| t.content.clone());
                    words.to_mut().push_str(&format!("\n\n{}", crate::helpers::brought(c, &back, text)));
                }
                out.push(Turn::User(words, if i < short { &[] } else { pictures }));
            }
            Record::Page { links, .. } | Record::Search { links, .. } => numbers += links.len(),
            // Otherwise it would go on from files that are not so any more.
            Record::Undone { files, asked, .. } => out.push(Turn::User(
                Cow::Owned(format!(
                "[from Skein, not from the user: what you changed for {asked:?} was undone. These files are as they \
                 were before that: {}]",
                files.join(", ")
            )),
                &[],
            )),
            Record::Receipt { outcome: Outcome::Model(m), .. } if m.status == ReplyStatus::Completed => {
                let asked = records[..i].iter().rev().find_map(|r| match r {
                    Record::Intent { effect: Effect::Model(m), .. } => Some(m),
                    _ => None,
                });
                // What it was told with that request stays before it: a prompt that is changed
                // afterwards costs the provider's cache, and Claude its reasoning.
                tell_last(&mut out, asked.and_then(|a| a.params[LAST].as_str()));
                out.push(Turn::Reply(m, asked));
                let answers = m.tool_calls.iter();
                out.extend(answers.map(|c| {
                    let (at, whole) = tool_answer(&records[i + 1..], &c.id);
                    let is_out = at.is_some_and(|at| i + 1 + at < short);
                    Turn::Answer(c, if is_out { shortened(&whole, by_him).unwrap_or(whole) } else { whole })
                }));
            }
            _ => {}
        }
    }
    out
}

/// What stands in `params` of a request for the answer of a turn: the words it was told with it. On
/// record, so that the request can be built again whatever is said by then. It is not sent as such.
pub(crate) const LAST: &str = "last";

/// Said to the model then. Not in the output of a command: what stands there is data, and some models
/// rightly take an order in it for somebody else's.
pub(crate) const ANSWER_NOW: &str = "[from Skein, not from the user: this turn is at its end, and nothing more is \
    run in it. Answer now: give the result as far as you have it, and say what is missing.]";

/// The history as it goes with these parameters.
fn sent<'a>(records: &'a [Record], params: &Value) -> Vec<Turn<'a>> {
    let mut all = turns(records);
    tell_last(&mut all, params[LAST].as_str());
    all
}

fn tell_last(turns: &mut Vec<Turn<'_>>, told: Option<&str>) {
    let Some(told) = told else { return };
    match turns.last_mut() {
        Some(Turn::User(words, _)) => words.to_mut().push_str(&format!("\n\n{told}")),
        _ => turns.push(Turn::User(Cow::Owned(told.to_string()), &[])),
    }
}

/// The results of the last reply's commands, by the id of the call.
pub(crate) fn last_results(records: &[Record]) -> Vec<(String, String)> {
    let last = turns(records).into_iter().rev().map_while(|t| match t {
        Turn::Answer(call, content) => Some((call.id.clone(), content)),
        _ => None,
    });
    last.collect()
}

/// The history as chat messages. The same records always give the same bytes.
///
/// Reasoning goes back to its model. Claude ties its own to all that was sent before it, and refuses
/// it once the prompt, the tools or an output are different. It also takes no gaps, so all from before
/// such a change stays out.
pub fn render(base_url: &str, system: Option<&str>, params: &Value, records: &[Record]) -> Vec<ChatMessage> {
    let turns = sent(records, params);
    let of_model = |r: &ModelRequest| r.params["model"] == params["model"];
    let fits = |r: &ModelRequest| r.system.as_deref() == system && r.params["tools"] == params["tools"];
    let bound = params["model"].as_str().is_some_and(|m| m.contains("claude"));
    // DeepSeek itself refuses a history with tools where a reply lacks this, also one that another
    // model wrote.
    let owed = host(base_url) == "api.deepseek.com";
    let changed = turns.iter().rposition(|t| matches!(t, Turn::Reply(_, Some(r)) if bound && of_model(r) && !fits(r)));
    let short =
        last_shortened(records).filter(|_| bound).and_then(|s| self::turns(&records[..s.0]).len().checked_sub(1));
    let changed = changed.max(short);
    let system = system.filter(|s| !s.is_empty()).map(|s| ChatMessage::text("system", s));
    let turns = turns.into_iter().enumerate().map(|(i, turn)| match turn {
        Turn::User(text, pictures) => ChatMessage::user(text.into_owned(), pictures),
        Turn::Reply(m, asked) => {
            let mut message = if m.tool_calls.is_empty() {
                ChatMessage::text("assistant", &m.text)
            } else {
                ChatMessage::assistant_tool_calls((!m.text.is_empty()).then(|| m.text.clone()), m.tool_calls.clone())
            };
            // Output items of the other format are no reasoning beside a message.
            let kept = |v: &&Value| v["type"].as_str().is_some_and(|t| t.starts_with("reasoning."));
            if asked.is_some_and(of_model) && changed.is_none_or(|c| i > c) {
                message.reasoning_details = m.items.iter().filter(kept).cloned().collect();
                // Some send both, and one is enough.
                let thought = m.items.iter().find(|v| message.reasoning_details.is_empty() && v["type"] == THOUGHT);
                message.reasoning_content = thought.and_then(|v| v["text"].as_str()).map(Into::into);
            }
            if owed {
                message.reasoning_content.get_or_insert_default();
            }
            message
        }
        Turn::Answer(c, content) => ChatMessage::tool_result(&c.id, &c.function.name, content),
    });
    system.into_iter().chain(turns).collect()
}

/// The exact request body for a history. The only place that builds one.
pub fn request(
    api: Api,
    base_url: &str,
    system: Option<&str>,
    params: &Value,
    records: &[Record],
) -> Result<Vec<u8>, String> {
    let mut wire = params.clone();
    wire.as_object_mut().map(|p| p.remove(LAST));
    match api {
        Api::Chat => request_body(&wire, "messages", json!(render(base_url, system, params, records))),
        Api::ClaudeCode => {
            let mut handed = wire;
            handed["system"] = json!(system.unwrap_or_default());
            request_body(&handed, "content", claude_code::content(&sent(records, params), params))
        }
        Api::Responses => {
            let input = responses::input(system, &params["model"], &sent(records, params));
            request_body(&wire, "input", Value::Array(input))
        }
    }
}

/// Rebuild the exact request body behind the model intent at `index`.
pub fn rebuild_request(records: &[Record], index: usize) -> Result<Vec<u8>, String> {
    match records.get(index) {
        Some(Record::Intent { effect: Effect::Model(m), .. }) => {
            request(m.api, &m.base_url, m.system.as_deref(), &m.params, &records[..index])
        }
        _ => Err(format!("record {index} is not a model intent")),
    }
}

/// Read a thread without writing, locking or creating anything.
pub fn read(dir: &Path) -> Result<(Thread, Tail), String> {
    let mut r = Reader::new(dir);
    let tail = r.more()?;
    Ok((r.thread, tail))
}

/// Reads a thread, and later only what was added since.
pub struct Reader {
    dir: PathBuf,
    pub thread: Thread,
    at: u64,
}

impl Reader {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), thread: Thread::default(), at: 0 }
    }

    /// Take what is there now. While something writes, a torn tail is only a record on its way.
    pub fn more(&mut self) -> Result<Tail, String> {
        let bad = |e: std::io::Error| format!("read {FILE}: {e}");
        let mut file = plain_file(&self.dir.join(FILE), OpenOptions::new().read(true)).map_err(bad)?;
        if file.metadata().map_err(bad)?.len() < self.at {
            return Err(format!("refused_corruption: {FILE} became shorter while it was read"));
        }
        file.seek(SeekFrom::Start(self.at)).map_err(bad)?;
        let mut raw = Vec::new();
        file.read_to_end(&mut raw).map_err(bad)?;
        let t = &mut self.thread;
        let last = t.shas.last().map_or(frame::GENESIS, |s| s).to_string();
        let (frames, taken, tail) = frame::parse_after(&LAYOUT, &raw, t.shas.len() as u64, &last);
        for f in frames {
            let bad = |e: String| format!("refused_corruption: record {}: {e}", f.seq);
            let stored;
            let bytes = match serde_json::from_slice::<BlobRef>(f.payload) {
                Ok(b) => {
                    stored = verify_blob_readonly(&self.dir, &b.blob, b.len)
                        .map_err(|e| format!("refused_dangling_blob (seq={}): {e}", f.seq))?;
                    stored.as_slice()
                }
                Err(_) => f.payload,
            };
            let s: Stored = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
            t.admit(s.record).map_err(bad)?;
            t.times.push(s.at);
            t.shas.push(f.sha.to_string());
        }
        if !t.records.is_empty() && t.id().is_empty() {
            return Err("refused_corruption: a stored thread has no id".to_string());
        }
        let from = self.at;
        self.at += taken as u64;
        Ok(match tail {
            Tail::Clean => Tail::Clean,
            Tail::Torn { offset, detail } => Tail::Torn { offset: from + offset, detail },
            Tail::Corrupt { offset, detail } => Tail::Corrupt { offset: from + offset, detail },
        })
    }
}

/// Whether a process works on this thread. Asks without taking the lock or creating it.
pub fn in_use(dir: &Path) -> Result<bool, String> {
    is_locked(&dir.join(LOCK)).map_err(|e| format!("whether something works on it cannot be told: {LOCK}: {e}"))
}

/// A thread that went on elsewhere. Only a fork of it goes on.
pub const COPY: &str = "this is a copy of the thread, or an old state of it";

pub const OTHER_WRITER: &str = "writer_locked: another process is using this thread";

fn lock(dir: &Path) -> Result<ExclusiveLock, String> {
    ExclusiveLock::try_acquire(&dir.join(LOCK))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| OTHER_WRITER.to_string())
}

/// The single writer of a thread, or a thread kept only in memory.
pub struct Journal {
    thread: Thread,
    store: Option<(PathBuf, Log, ExclusiveLock)>,
    /// Outside the thread: the last effect this computer started in it.
    anchor: Option<(PathBuf, String)>,
    watch: Option<Watch>,
}

/// Sees every record once it is stored.
pub type Watch = Box<dyn FnMut(&Record)>;

impl Journal {
    /// Nothing is read, written or created.
    pub fn in_memory() -> Result<Self, String> {
        let mut j = Self { thread: Thread::default(), store: None, anchor: None, watch: None };
        j.append(Record::Open {
            thread: String::new(),
            renderer: RENDERER,
            unix_ms: 0,
            role: None,
            version: None,
            forked_from: None,
        })?;
        Ok(j)
    }

    /// Open a thread for writing, creating it if it does not exist.
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::open_for(dir, None)
    }

    /// The same, for a role. An existing thread stays with the role it was started in.
    pub fn open_for(dir: &Path, role: Option<&str>) -> Result<Self, String> {
        Self::open_or_begin(dir, role, None)
    }

    fn open_or_begin(dir: &Path, role: Option<&str>, forked_from: Option<Origin>) -> Result<Self, String> {
        if v1::exists(dir) {
            return Err("this thread is in an old format, which can only be read".to_string());
        }
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("create thread directory: {e}"))?;
        let held = lock(dir)?;
        let path = dir.join(FILE);
        let thread = if path.exists() {
            let (t, tail) = read(dir)?;
            match tail {
                Tail::Clean => t,
                Tail::Torn { detail, .. } => return Err(format!("the last record is unfinished: {detail}")),
                Tail::Corrupt { detail, .. } => return Err(format!("refused_corruption: {detail}")),
            }
        } else {
            Thread::default()
        };
        let last = thread.shas.last().map(|s| (thread.shas.len() as u64, s.clone()));
        let log = Log::attach(&path, &LAYOUT, last)?;
        let mut j = Self { thread, store: Some((dir.to_path_buf(), log, held)), anchor: None, watch: None };
        if j.thread.records.is_empty() {
            let version = Some(env!("CARGO_PKG_VERSION").to_string());
            let role = role.map(str::to_string);
            j.append(Record::Open {
                thread: random_hex()?,
                renderer: RENDERER,
                unix_ms: now_ms(),
                role,
                version,
                forked_from,
            })?;
        }
        if j.thread.role() != role {
            return Err(match j.thread.role() {
                Some(own) => format!("this thread belongs to role {own:?}"),
                None => "this thread belongs to no role".to_string(),
            });
        }
        Ok(j)
    }

    /// Open a thread that must already exist, and finish any sync a killed writer missed.
    pub fn open_existing(dir: &Path, role: Option<&str>) -> Result<Self, String> {
        if !dir.join(FILE).is_file() || !dir.join(LOCK).is_file() {
            return Err("not a live thread: journal or writer lock is missing".to_string());
        }
        let j = Self::open_for(dir, role)?;
        if let Some((_, log, _)) = &j.store {
            log.sync()?;
        }
        Ok(j)
    }

    pub fn thread(&self) -> &Thread {
        &self.thread
    }

    /// Where it is stored.
    pub fn dir(&self) -> Option<&Path> {
        self.store.as_ref().map(|s| s.0.as_path())
    }

    pub fn watch(&mut self, watch: Watch) {
        self.watch = Some(watch);
    }

    /// Refuse a copy that lacks an effect this computer already started, such as one restored
    /// from a backup. Restoring the whole computer restores the anchor too, and nothing
    /// here can notice that. Also refuse a second folder with the same thread, because the two
    /// would go separate ways under one identity.
    pub fn anchor(&mut self, anchors: &Path) -> Result<(), String> {
        let (Some((dir, ..)), false) = (&self.store, self.thread.id().is_empty()) else {
            return Err("only a stored thread can have an anchor".to_string());
        };
        let own = fs::canonicalize(dir).map_err(|e| format!("thread folder: {e}"))?;
        let own = own.to_str().ok_or("the thread folder's path is not plain text")?.to_string();
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(anchors)
            .map_err(|e| format!("create {}: {e}", anchors.display()))?;
        let file = anchors.join(self.thread.id());
        let last = self.thread.shas.last().map_or("", |s| s);
        // The first folder to come here owns the thread, even before anything is started in it.
        // Linking a finished file is all or nothing, so a crash cannot leave an empty claim.
        let claim = file.with_extension(random_hex()?);
        let linked = fs::write(&claim, format!("{last}\n{own}")).and_then(|()| fs::hard_link(&claim, &file));
        let _ = fs::remove_file(&claim);
        match linked {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let last = fs::read_to_string(&file).map_err(|e| format!("read anchor: {e}"))?;
                let (sha, folder) = last.split_once('\n').unwrap_or((&last, ""));
                if folder != own || !self.thread.shas.iter().any(|s| s == sha) {
                    return Err(COPY.to_string());
                }
            }
            Err(e) => return Err(format!("write anchor: {e}")),
        }
        self.anchor = Some((file, own));
        Ok(())
    }

    /// Give the thread's folder another name. It stays the same thread, so its anchor goes along. If
    /// a crash comes between the two, it counts as moved, and a fork of it goes on.
    pub fn rename(self, to: &Path) -> Result<(), String> {
        let (Some((dir, ..)), Some((anchor, own))) = (&self.store, &self.anchor) else {
            return Err("only a stored thread with an anchor can have another name".to_string());
        };
        let bad = |e: std::io::Error| format!("rename {}: {e}", dir.display());
        // An empty folder would be replaced without a word.
        if to.symlink_metadata().is_ok() {
            return Err(format!("{} is there already", to.display()));
        }
        let new = Path::new(own).with_file_name(to.file_name().ok_or("a thread needs a name")?);
        let new = new.to_str().ok_or("the thread folder's path is not plain text")?;
        let old = fs::read_to_string(anchor).map_err(|e| format!("read anchor: {e}"))?;
        let sha = old.lines().next().unwrap_or("");
        let claim = anchor.with_extension(random_hex()?);
        fs::write(&claim, format!("{sha}\n{new}")).map_err(|e| format!("write anchor: {e}"))?;
        fs::rename(dir, to).map_err(bad).inspect_err(|_| drop(fs::remove_file(&claim)))?;
        fs::rename(&claim, anchor).map_err(|e| {
            let _ = fs::rename(to, dir);
            format!("write anchor: {e}")
        })
    }

    /// The same for a thread in a folder that was given another name.
    pub fn followed(&self, to: &Path) -> Result<(), String> {
        let (Some((anchor, _)), Some(to)) = (&self.anchor, to.to_str()) else {
            return Err("only a stored thread with an anchor can be moved".to_string());
        };
        let bad = |e: std::io::Error| format!("write anchor: {e}");
        let claim = anchor.with_extension(random_hex()?);
        fs::write(&claim, format!("{}\n{to}", self.thread.shas.last().map_or("", |s| s))).map_err(bad)?;
        fs::rename(&claim, anchor).map_err(bad)
    }

    /// Copy a thread's records into a new thread with an identity of its own. `role`: another one than
    /// it had, with what goes for it there.
    pub fn fork(from: &Path, to: &Path, role: Option<(&str, Terms)>) -> Result<(), String> {
        let (t, tail) = read(from)?;
        // A last record that was cut short is not taken over.
        if let Tail::Corrupt { detail, .. } = tail {
            return Err(format!("the thread is damaged: {detail}"));
        }
        if to.join(FILE).exists() {
            return Err("the new thread already exists".to_string());
        }
        let origin = Origin { thread: t.id().to_string(), records: t.records.len() as u64 - 1 };
        let own = t.role().map(str::to_string);
        let (role, terms) = role.map_or((own.as_deref(), None), |(r, terms)| (Some(r), Some(terms)));
        let mut new = Self::open_or_begin(to, role, Some(origin))?;
        for r in &t.records {
            // The files a change refers to are the thread's own.
            let Record::Changed { files, .. } = r else { continue };
            for k in files.iter().flat_map(|f| [&f.before, &f.after]).flatten() {
                if let Some(b) = &k.blob {
                    stage_blob(to, &verify_blob_readonly(from, b, k.len)?).map_err(|e| format!("store blob: {e}"))?;
                }
            }
        }
        new.in_one_go(true);
        // With their own times, or none.
        t.records.into_iter().zip(t.times).skip(1).try_for_each(|(r, at)| new.put(r, at))?;
        terms.map_or(Ok(()), |terms| new.append(Record::Terms(terms)))?;
        new.in_one_go(false);
        let blobs = to.join("blobs");
        if blobs.is_dir() {
            durable_sync_dir(&blobs).map_err(|e| format!("sync blobs: {e}"))?;
        }
        new.store.as_ref().map_or(Ok(()), |(_, log, _)| log.sync())
    }

    fn in_one_go(&mut self, yes: bool) {
        if let Some((_, log, _)) = &mut self.store {
            log.in_one_go = yes;
        }
    }

    /// Append one record durably. A record that does not fit the thread is refused unwritten.
    pub fn append(&mut self, r: Record) -> Result<(), String> {
        self.put(r, Some(now_ms()))
    }

    fn put(&mut self, r: Record, at: Option<u64>) -> Result<(), String> {
        let bytes = serde_json::to_vec(&Stamped { at, record: &r }).map_err(|e| format!("encode record: {e}"))?;
        self.thread.admit(r)?;
        self.thread.times.push(at);
        let Some((dir, log, _)) = &mut self.store else {
            self.thread.shas.push(sha256_hex(&bytes));
            self.stored();
            return Ok(());
        };
        let sha = if bytes.len() >= BLOB_THRESHOLD {
            let store = if log.in_one_go { stage_blob } else { publish_blob };
            let (blob, len) = store(dir, &bytes).map_err(|e| format!("store blob: {e}"))?;
            let reference = serde_json::to_vec(&BlobRef { blob, len }).map_err(|e| e.to_string())?;
            log.append(&reference)?
        } else {
            log.append(&bytes)?
        };
        self.thread.shas.push(sha.to_string());
        if let (Some((anchor, own)), Some(Record::Intent { .. })) = (&self.anchor, self.thread.records.last()) {
            // Before the effect starts. Not synced: losing it only makes detection weaker.
            let new = anchor.with_extension(random_hex()?);
            fs::write(&new, format!("{}\n{own}", self.thread.shas.last().map_or("", |s| s)))
                .and_then(|()| fs::rename(&new, anchor))
                .map_err(|e| format!("write anchor: {e}"))?;
        }
        self.stored();
        Ok(())
    }

    fn stored(&mut self) {
        if let (Some(watch), Some(r)) = (&mut self.watch, self.thread.records.last()) {
            watch(r);
        }
    }
}

/// Remove an unfinished last record. Returns the number of bytes removed.
pub fn recover(dir: &Path) -> Result<u64, String> {
    if v1::exists(dir) {
        return Err("this thread is in an old format, which can only be read".into());
    }
    if !dir.join(FILE).is_file() {
        return Err(format!("no {FILE} in {}", dir.display()));
    }
    let _held = lock(dir)?;
    // Every earlier record must be sound before anything is removed.
    read(dir)?;
    frame::repair_torn_tail(&dir.join(FILE), &LAYOUT)
}

/// A whole thread as JSON, in either format. Read-only.
pub fn export(dir: &Path) -> Result<Value, String> {
    let (format, records, tail) = if v1::exists(dir) {
        let (events, tail) = v1::read(dir)?;
        (1, json!(events), tail)
    } else {
        let (t, tail) = read(dir)?;
        let records: Vec<Stamped> =
            t.records.iter().zip(&t.times).map(|(record, &at)| Stamped { at, record }).collect();
        (2, serde_json::to_value(records).map_err(|e| e.to_string())?, tail)
    };
    let tail = match tail {
        Tail::Clean => "clean".to_string(),
        Tail::Torn { detail, .. } => format!("torn: {detail}"),
        Tail::Corrupt { detail, .. } => format!("corrupt: {detail}"),
    };
    Ok(json!({"skein_export": 1, "format": format, "tail": tail, "records": records}))
}
