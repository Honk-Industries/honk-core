//! What front ends are told about a thread.
//!
//! Records say what was written down. Events say what that means: who pays, what a reply cost,
//! what was lost, whether it is over and why. That is worked out here and nowhere else.
//!
//! Each line has the version of this protocol, the thread, and the number of the record it comes
//! from. A client that names the last number it saw is told everything after it. Lines without a
//! number are true now and are not part of the record: text still being written, and how things
//! stand. Fields may be added. A client refuses a version or an event it does not know.

use crate::changes::Change;
use crate::config::{is_loopback_base_url, Billing};
use crate::context::Context;
use crate::helpers::{self, Assignment, Back};
use crate::http_client::{ModelReply, ReplyStatus};
use crate::journal::{Effect, ModelRequest, Origin, Outcome, Record, Speaker, Thread, Used, Why};
use crate::money::{BillingOutcome, PicoUsd};
use crate::picture::Picture;
use crate::terms::Route;
use crate::{search, web};
use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;

pub const VERSION: u32 = 1;

/// Who pays for the requests of a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Payer {
    Plan,
    Metered,
    /// Nobody: it runs on this computer.
    Local,
    NotRecorded,
}

/// What one request cost, as far as anybody said. Never an estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cost {
    Settled {
        picos: PicoUsd,
    },
    /// Nothing, and it is known why.
    Zero,
    NotMetered,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Owner,
    Limit,
    /// Nobody was left to say why.
    BrokeOff,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event<'a> {
    Began {
        role: Option<&'a str>,
        version: Option<&'a str>,
        forked_from: Option<&'a Origin>,
    },
    /// What the thread goes by from here on.
    Terms {
        folder: &'a str,
        reads: &'a [String],
        writes: &'a [String],
        /// It reads public pages, and none of the files.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        web: bool,
        /// It searches, and what it writes for that goes to this service.
        #[serde(skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        route: &'a str,
        model: &'a str,
        base_url: &'a str,
        /// Whoever is sent the thread, by name.
        provider: String,
        effort: Option<&'a str>,
        effort_pinned: bool,
        tier: Option<&'a str>,
        payer: Payer,
        /// The model, its effort and who pays, in as few words as tell him what he uses.
        brief: String,
    },
    /// Another model answers from here on.
    Model {
        model: &'a str,
        base_url: &'a str,
    },
    Said {
        text: &'a str,
        by: Option<Speaker>,
        piped: Option<&'a str>,
        /// The names and sizes of what he sent along to look at.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<Value>,
        /// The note it was, if it was said while something worked on the thread.
        note: Option<&'a str>,
        /// It was read between two steps, and the work goes on with it.
        midway: bool,
    },
    Request {
        id: &'a str,
        payer: Payer,
    },
    Reply {
        id: &'a str,
        ms: u64,
        text: &'a str,
        cost: Cost,
        tokens_in: Option<u64>,
        /// Of these, what came out of the provider's cache, and what was put into it.
        tokens_cached: Option<u64>,
        tokens_cache_written: Option<u64>,
        tokens_out: Option<u64>,
        /// What the thread holds now (`Context`).
        context_measured: Option<u64>,
        context_estimated: u64,
        /// The effort the provider says it used where none was asked for.
        effort_used: Option<String>,
        /// What it says it did otherwise than it was asked.
        differs: Option<String>,
    },
    Tool {
        id: &'a str,
        name: &'a str,
        argument: Option<String>,
        /// Those that are sent to do parts of the work.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        helpers: Vec<Assignment>,
    },
    ToolEnd {
        id: &'a str,
        ms: u64,
        ok: bool,
        /// Nothing if nobody recorded it.
        used: Option<Used>,
        end: String,
        output: String,
        omitted_bytes: u64,
        /// What came of each helper. What they answered is in `output`.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        helpers: Vec<Back>,
    },
    /// A search was sent to a service, which does not say what it costs.
    Search {
        by: String,
        /// What the settings said it costs. Only the estimate for the stop line goes by it.
        price: PicoUsd,
    },
    /// What a command changed.
    Changed {
        /// Of the command.
        id: &'a str,
        files: Vec<ChangedFile<'a>>,
        /// Why these may not be all of them, or not only what the command did.
        doubt: Option<&'a str>,
        /// What it made and what it deleted that is not followed, by name only.
        ignored: &'a [String],
        lost: &'a [String],
    },
    /// He took back what a turn had changed.
    Undone {
        files: &'a [String],
        /// The first words of what he had asked for in that turn, and the commands it ran for that.
        asked: &'a str,
        commands: &'a [String],
    },
    /// What the commands before this printed is not sent any more.
    Shortened {
        /// Skein did it by itself, and about so many tokens of the newest output are still sent.
        #[serde(skip_serializing_if = "Option::is_none")]
        kept_tokens: Option<u64>,
    },
    /// The provider was only busy, and is asked again after so many seconds.
    Busy {
        why: String,
        seconds: u64,
    },
    /// The ChatGPT sign-in was renewed.
    Renewed,
    /// It was started, and nothing is recorded about how it ended. `cost` is for requests.
    Lost {
        id: String,
        cost: Option<Cost>,
    },
    Failed {
        why: Cow<'a, str>,
    },
    Stopped {
        reason: Reason,
        why: Cow<'a, str>,
    },
    Finished,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangedFile<'a> {
    pub path: &'a str,
    /// `new`, `gone` or `changed`.
    pub how: &'static str,
    /// Lines.
    pub added: u64,
    pub removed: u64,
    pub patch: &'a str,
}

impl<'a> ChangedFile<'a> {
    pub fn of(c: &'a Change) -> Self {
        let how = match (&c.before, &c.after) {
            (None, _) => "new",
            (_, None) => "gone",
            _ => "changed",
        };
        Self { path: &c.path, how, added: c.added, removed: c.removed, patch: &c.patch }
    }
}

impl Event<'_> {
    pub fn is_ending(&self) -> bool {
        matches!(self, Self::Failed { .. } | Self::Stopped { .. } | Self::Finished)
    }
}

pub fn payer(billing: Billing) -> Payer {
    match billing {
        Billing::Subscription => Payer::Plan,
        Billing::Metered => Payer::Metered,
        Billing::Local => Payer::Local,
    }
}

impl Route {
    /// Whether requests can cost money at a provider.
    pub fn spends_money(&self) -> bool {
        self.billing == Billing::Metered && !is_loopback_base_url(&self.base_url)
    }
}

fn cost(b: &BillingOutcome) -> Cost {
    match b {
        BillingOutcome::Settled { cost_picos } => Cost::Settled { picos: *cost_picos },
        BillingOutcome::VerifiedZero { .. } => Cost::Zero,
        BillingOutcome::NotMetered => Cost::NotMetered,
        BillingOutcome::Unknown { .. } => Cost::Unknown,
    }
}

/// Some errors begin with a code, for whoever looks for it in a record. He gets the words.
pub fn plain(error: &str) -> &str {
    let is_code = |c: &str| c.contains('_') && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    match error.split_once(": ") {
        Some((code, words)) if is_code(code) => words,
        _ => error,
    }
}

/// Why a reply is no answer. A provider can refuse without a word.
fn trouble(m: &ModelReply) -> Option<Cow<'_, str>> {
    let said = m.error.as_deref().filter(|e| !e.is_empty()).map(plain);
    match (m.http_status.filter(|_| m.status == ReplyStatus::Refused), said) {
        (Some(http), Some(e)) => Some(format!("the provider refused the request, HTTP {http}: {e}").into()),
        (Some(http), None) => Some(format!("the provider refused the request, HTTP {http}").into()),
        (None, Some(e)) => Some(e.into()),
        (None, None) if m.status == ReplyStatus::Completed => None,
        (None, None) => Some("the last request gave no usable reply".into()),
    }
}

/// How helpers ended, as in `2 finished, 1 failed`.
fn ends(back: &[Back]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for b in back {
        match counts.iter_mut().find(|c| c.0 == b.state) {
            Some(c) => c.1 += 1,
            None => counts.push((&b.state, 1)),
        }
    }
    counts.iter().map(|(state, n)| format!("{n} {state}")).collect::<Vec<_>>().join(", ")
}

/// What one of them brought back, as text.
fn said(b: &Back) -> String {
    let why = b.why.as_ref().map_or(String::new(), |w| format!(": {w}"));
    let words = match (&b.answer, &b.unfinished) {
        (Some(a), _) => format!("{a}\n"),
        (None, Some(u)) => format!("It had written, before it was done:\n{u}\n"),
        _ => String::new(),
    };
    let searched: String = b.searched.iter().map(|s| format!("searched {s}\n")).collect();
    format!("{}, {}{why}\n{searched}{words}", b.name, b.state)
}

/// Turns records into events, one after the other.
#[derive(Default)]
pub struct Teller {
    /// Leave out pictures and what commands printed.
    pub brief: bool,
    /// Started and not ended yet: its number, and what it may cost if it is a request.
    open: Vec<(String, Option<Cost>)>,
    model: Option<(String, String)>,
    /// Whether something was asked, and whether it came to an end.
    asked: bool,
    over: bool,
    /// The last thing was a note, and more words may come before there is a request.
    noted: bool,
    context: Context,
    /// The effort and the tier the last request asked for.
    wanted: (Option<String>, Option<String>),
    /// See `Event::Reply`.
    effort_used: Option<String>,
    /// The addresses it may open, by their numbers.
    addresses: Vec<String>,
    /// The service that was asked last and has not answered.
    asking: Option<(String, PicoUsd)>,
}

/// What a reply says of the effort and the tier, held against what was asked for. A provider can
/// be wrong about itself, so it is its word that is passed on.
fn held_against(wanted: &(Option<String>, Option<String>), m: &ModelReply) -> (Option<String>, Option<String>) {
    let same = |t: &str| match t {
        "fast" => "priority".to_string(),
        "standard" => "default".to_string(),
        t => t.to_string(),
    };
    let (mut used, mut differs) = (None, Vec::new());
    match (&wanted.0, &m.response_effort) {
        (Some(asked), Some(says)) if asked != says => {
            differs.push(format!("effort {asked} was asked for, and the provider reports {says}"))
        }
        (None, Some(says)) => used = Some(says.clone()),
        _ => {}
    }
    match (wanted.1.as_deref().map(same), m.response_tier.as_deref().map(same)) {
        (Some(asked), Some(says)) if asked != says => {
            differs.push(format!("the {asked} tier was asked for, and the provider reports {says}"))
        }
        (None, Some(says)) if says != "default" && says != "auto" => {
            differs.push(format!("no tier was asked for, and the provider reports {says}"))
        }
        _ => {}
    }
    (used, (!differs.is_empty()).then(|| differs.join("; ")))
}

impl Teller {
    pub fn is_open(&self, id: &str) -> bool {
        self.open.iter().any(|o| o.0 == id)
    }

    fn lost<'a>(&mut self, out: &mut Vec<Event<'a>>) -> Option<&'static str> {
        let last = self.open.last().map(|(_, cost)| match cost {
            Some(_) => "a request was sent, and nothing is recorded about how it ended",
            None => "a command was started, and nothing is recorded about how it ended",
        });
        // Whatever became of it, it was sent.
        out.extend(self.asking.take().map(|(by, price)| Event::Search { by, price }));
        out.extend(self.open.drain(..).map(|(id, cost)| Event::Lost { id, cost }));
        last
    }

    /// What is left to say if nothing works on the thread any more.
    pub fn rest<'a>(&mut self) -> Vec<Event<'a>> {
        let mut out = Vec::new();
        let lost = self.lost(&mut out);
        if self.asked && (!self.over || lost.is_some()) {
            let why = lost.unwrap_or("it ended before there was an answer").into();
            out.push(Event::Stopped { reason: Reason::BrokeOff, why });
            self.over = true;
        }
        out
    }

    fn request<'a>(&mut self, id: &'a str, m: &'a ModelRequest, out: &mut Vec<Event<'a>>) {
        let model = m.params["model"].as_str().unwrap_or("an unknown model");
        let some = |v: &Value| v.as_str().map(str::to_string);
        self.wanted = (some(&m.params["reasoning"]["effort"]), some(&m.params["service_tier"]));
        if self.model.as_ref().is_none_or(|(n, u)| (n.as_str(), u.as_str()) != (model, &m.base_url)) {
            self.model = Some((model.to_string(), m.base_url.clone()));
            out.push(Event::Model { model, base_url: &m.base_url });
        }
        // Only a plan is spoken to in this format, so older records tell that much.
        let payer = m.billing.map_or(if m.may_cost() { Payer::NotRecorded } else { Payer::Plan }, payer);
        self.open.push((id.to_string(), Some(if m.may_cost() { Cost::Unknown } else { Cost::NotMetered })));
        out.push(Event::Request { id, payer });
    }

    pub fn tell<'a>(&mut self, r: &'a Record) -> Vec<Event<'a>> {
        let mut out = Vec::new();
        self.context.take(r);
        self.addresses.extend(web::new_in(r).iter().cloned());
        match r {
            Record::Open { role, version, forked_from, .. } => out.push(Event::Began {
                role: role.as_deref(),
                version: version.as_deref(),
                forked_from: forked_from.as_ref(),
            }),
            Record::Terms(t) => {
                self.effort_used = None;
                out.push(Event::Terms {
                    folder: &t.folder,
                    reads: &t.reads,
                    writes: &t.writes,
                    web: t.web,
                    search: t.search.as_ref().map(|s| s.who()),
                    route: &t.route.name,
                    model: &t.route.model,
                    base_url: &t.route.base_url,
                    provider: t.route.provider(),
                    effort: t.route.effort.as_deref(),
                    effort_pinned: t.route.effort_pinned,
                    tier: t.route.tier.as_deref(),
                    payer: payer(t.route.billing),
                    brief: t.route.brief(),
                })
            }
            Record::Say { text, by, piped, pictures, note, .. } => {
                let midway = self.noted || (note.is_some() && self.asked && !self.over);
                self.noted = note.is_some();
                if midway {
                    self.lost(&mut out);
                } else {
                    out = self.rest();
                }
                (self.asked, self.over) = (true, false);
                let pictures = pictures.iter().map(Picture::brief).collect();
                let (piped, note) = (piped.as_deref(), note.as_deref());
                out.push(Event::Said { text, by: *by, piped, pictures, note, midway });
            }
            Record::Intent { id, effect: Effect::Model(m) } => {
                // Work went on without a receipt for the step before: that one is lost.
                self.lost(&mut out);
                (self.over, self.noted) = (false, false);
                self.request(id, m, &mut out);
            }
            Record::Intent { id, effect: Effect::Tool(call) } => {
                self.over = false;
                self.open.push((id.clone(), None));
                let key = match call.function.name.as_str() {
                    "exec" => "command",
                    "read" => "path",
                    _ => "",
                };
                let args: Value = serde_json::from_str(&call.function.arguments).unwrap_or_default();
                let mut argument = Some(args[key].as_str().unwrap_or(&call.function.arguments).to_string());
                if call.function.name == web::NAME {
                    let known: Vec<&str> = self.addresses.iter().map(String::as_str).collect();
                    argument = web::meant(&call.function.arguments, &known).map(str::to_string).or(argument);
                }
                if call.function.name == search::NAME {
                    argument = search::meant(&call.function.arguments).or(argument);
                }
                let mut sent = Vec::new();
                if call.function.name == helpers::NAME {
                    sent = helpers::read(&call.function.arguments).unwrap_or_default();
                    let names: Vec<&str> = sent.iter().map(|h| h.name.as_str()).collect();
                    argument = Some(names.join(", ")).filter(|n| !n.is_empty()).or(argument);
                }
                out.push(Event::Tool { id, name: &call.function.name, argument, helpers: sent });
            }
            Record::Intent { effect: Effect::Renewal { .. }, .. } => {}
            // Said with the call that opened it.
            Record::Page { .. } | Record::Search { .. } => {}
            Record::Intent { effect: Effect::Search(sent), .. } => {
                let price = PicoUsd::parse_decimal_str(&sent.price_usd, false).unwrap_or_default();
                self.asking = Some((sent.by.clone(), price));
            }
            Record::Changed { id, files, doubt, ignored, lost } => {
                let files = files.iter().map(ChangedFile::of).collect();
                out.push(Event::Changed { id, files, doubt: doubt.as_deref(), ignored, lost });
            }
            Record::Shortened { kept } => out.push(Event::Shortened { kept_tokens: kept.map(|k| k.tokens) }),
            Record::Undone { files, asked, commands } => out.push(Event::Undone { files, asked, commands }),
            Record::Receipt { id, duration_ms, outcome } => {
                self.open.retain(|o| o.0 != *id);
                self.receipt(id, *duration_ms, outcome, &mut out);
            }
            Record::End { why, detail } => {
                self.lost(&mut out);
                self.over = true;
                out.push(match why {
                    Why::Stopped => Event::Stopped { reason: Reason::Owner, why: plain(detail).into() },
                    Why::Limit => Event::Stopped { reason: Reason::Limit, why: plain(detail).into() },
                    Why::Failed => Event::Failed { why: plain(detail).into() },
                });
            }
        }
        out
    }

    fn receipt<'a>(&mut self, id: &'a str, ms: u64, outcome: &'a Outcome, out: &mut Vec<Event<'a>>) {
        match outcome {
            Outcome::Model(m) => {
                // What was never sent took nothing.
                let count = |n: Option<u64>| n.or((m.status == ReplyStatus::NotSent).then_some(0));
                let (used, differs) = held_against(&self.wanted, m);
                self.effort_used.clone_from(&used);
                out.push(Event::Reply {
                    id,
                    ms,
                    text: &m.text,
                    cost: cost(&m.billing),
                    tokens_in: count(m.prompt_tokens),
                    tokens_cached: count(m.cached_tokens),
                    tokens_cache_written: count(m.cache_write_tokens),
                    tokens_out: count(m.completion_tokens),
                    context_measured: self.context.measured,
                    context_estimated: self.context.estimated,
                    effort_used: used,
                    differs,
                });
                if let Some(seconds) = m.again_in {
                    let http = m.http_status.map_or(String::new(), |s| format!("HTTP {s}"));
                    let said = m.error.as_deref().filter(|e| !e.is_empty()).map(|e| format!(": {}", plain(e)));
                    out.push(Event::Busy { why: http + &said.unwrap_or_default(), seconds });
                    return;
                }
                match trouble(m) {
                    Some(why) => out.push(Event::Failed { why }),
                    None if m.tool_calls.is_empty() => out.push(Event::Finished),
                    None => return,
                }
                self.over = true;
            }
            Outcome::Tool(t) => {
                let c: Value =
                    if self.brief { Value::Null } else { serde_json::from_str(&t.content).unwrap_or_default() };
                let code = c["exit_code"].as_i64();
                let back: Vec<Back> = serde_json::from_value(c["helpers"].clone()).unwrap_or_default();
                let end = t
                    .error
                    .as_deref()
                    .map(|e| plain(e).to_string())
                    .or(code.map(|c| format!("exit {c}")))
                    .unwrap_or_else(|| "ok".into());
                let end = if back.is_empty() || t.error.is_some() { end } else { ends(&back) };
                let mut output =
                    ["output", "content"].iter().find_map(|k| c[*k].as_str()).unwrap_or_default().to_string();
                output += &back.iter().map(said).collect::<Vec<_>>().join("\n");
                // A command says how much was left out, a read only that it stopped.
                let n = |k: &str| c[k].as_u64();
                let unread = n("file_size").unwrap_or(0).saturating_sub(n("bytes_read").unwrap_or(0)).max(1);
                let of_helpers = back.iter().filter_map(|b| b.omitted_bytes).reduce(|a, b| a + b);
                let omitted_bytes =
                    n("omitted_bytes").or(of_helpers).unwrap_or(if c["truncated"] == true { unread } else { 0 });
                out.push(Event::ToolEnd {
                    id,
                    ms,
                    used: t.used,
                    ok: t.error.is_none() && code.unwrap_or(0) == 0 && back.iter().all(|b| b.state == "finished"),
                    end,
                    output,
                    omitted_bytes,
                    helpers: back.into_iter().map(|b| Back { answer: None, unfinished: None, ..b }).collect(),
                });
            }
            Outcome::Search(end) => {
                let by = self.asking.take().filter(|_| end.sent);
                out.extend(by.map(|(by, price)| Event::Search { by, price }));
            }
            Outcome::Renewal { error: Some(e), .. } => {
                self.over = true;
                out.push(Event::Failed { why: plain(e).into() });
            }
            Outcome::Renewal { error: None, .. } => out.push(Event::Renewed),
        }
    }
}

/// The effort the provider says it used, where none was asked for.
pub fn effort_used(t: &Thread) -> Option<String> {
    let mut teller = Teller { brief: true, ..Teller::default() };
    t.records.iter().for_each(|r| drop(teller.tell(r)));
    teller.effort_used
}

/// How a thread ended that nothing works on: `finished`, `failed` or `stopped`, and why.
pub fn ending(t: &Thread) -> (&'static str, Option<String>) {
    let mut teller = Teller { brief: true, ..Teller::default() };
    let mut last = None;
    for r in &t.records {
        for e in teller.tell(r) {
            if matches!(e, Event::Said { .. }) {
                last = None;
            } else if e.is_ending() {
                last = Some(e);
            }
        }
    }
    last = teller.rest().pop().or(last);
    match last {
        Some(Event::Finished) => ("finished", None),
        Some(Event::Failed { why }) => ("failed", Some(why.into_owned())),
        Some(Event::Stopped { why, .. }) => ("stopped", Some(why.into_owned())),
        _ => ("stopped", Some("nothing was asked in it".into())),
    }
}

/// One event as front ends get it.
#[derive(Serialize)]
pub struct Line<'a, T: Serialize> {
    pub v: u32,
    pub thread: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// When it was written down, where that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(flatten)]
    pub event: T,
}
