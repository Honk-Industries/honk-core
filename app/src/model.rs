//! What is known, folded from events. Nothing here is guessed: every state has an event behind it.

use crate::cited::Evidence;
use crate::context::Context;
pub use crate::event::Ms;
use crate::event::{Act, Ask, Back, Cost, Did, Ev, Event, Kind, Question, World};
use std::collections::HashMap;

/// How it is said that no thread has a name.
pub const NOBODY: &str = "nothing here is called";

/// A fetch or a model call without any sign for this long is called silent.
pub const SILENT_AFTER: Ms = 5 * 60 * 1000;
/// Finished work the owner has seen leaves the desk after this long. Open problems never do.
const FOLD_AFTER: Ms = 24 * 3600 * 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued(String),
    Working,
    Silent,
    NeedsYou,
    Stopped,
    Failed,
    /// The record itself cannot be trusted to its end.
    Damaged,
    /// Whether something works on it cannot be told.
    Unknown,
    Finished,
}

impl State {
    pub fn mark(&self) -> &'static str {
        match self {
            State::Queued(_) => "·",
            State::Working => "○",
            State::Silent | State::Unknown => "!",
            State::NeedsYou => "?",
            State::Stopped => "–",
            State::Failed | State::Damaged => "×",
            State::Finished => "●",
        }
    }

    pub fn word(&self) -> &'static str {
        match self {
            State::Queued(_) => "waiting",
            State::Working => "working",
            State::Silent => "silent",
            State::NeedsYou => "needs you",
            State::Stopped => "stopped",
            State::Failed => "failed",
            State::Damaged => "damaged",
            State::Unknown => "unknown",
            State::Finished => "finished",
        }
    }
}

/// A sum over replies that may not all report it.
#[derive(Clone, Copy, Default, Debug)]
pub struct Count {
    pub sum: u64,
    pub reported: u64,
    pub missing: u64,
}

impl Count {
    fn add(&mut self, n: Option<u64>) {
        self.sum = self.sum.saturating_add(n.unwrap_or(0));
        self.reported += u64::from(n.is_some());
        self.missing += u64::from(n.is_none());
    }

    fn join(&mut self, o: Count) {
        self.sum = self.sum.saturating_add(o.sum);
        self.reported += o.reported;
        self.missing += o.missing;
    }
}

#[derive(Clone, Default, Debug)]
pub struct Spend {
    pub settled: u64,
    pub settled_n: u64,
    pub largest: u64,
    pub unknown: u64,
    pub plan: u64,
    /// Requests on their way, and what was set aside for each.
    pub open: u64,
    pub held: u64,
    /// How many of them may have to be paid for, however they end.
    pub owed: u64,
    holds: Vec<(String, u64, bool)>,
    pub tin: Count,
    pub cached: Count,
    pub written: Count,
    pub tout: Count,
}

impl Spend {
    pub fn add(&mut self, o: &Spend) {
        self.settled = self.settled.saturating_add(o.settled);
        self.settled_n += o.settled_n;
        self.largest = self.largest.max(o.largest);
        self.unknown += o.unknown;
        self.plan += o.plan;
        self.open += o.open;
        self.held += o.held;
        self.owed += o.owed;
        self.tin.join(o.tin);
        self.cached.join(o.cached);
        self.written.join(o.written);
        self.tout.join(o.tout);
    }

    /// Settled, plus the largest settled cost for each unknown one. An
    /// estimate that limits nothing by itself, and `None` if there is nothing to go by.
    pub fn estimate(&self) -> Option<u64> {
        (self.unknown == 0 || self.settled_n > 0)
            .then(|| self.settled.saturating_add(self.unknown.saturating_mul(self.largest)))
    }
}

/// One line of a conversation, or a few.
#[derive(Clone, Debug)]
pub enum Entry {
    /// `steer`: said while the work was under way.
    You {
        text: String,
        steer: bool,
    },
    Route(String),
    Differs(String),
    Undone {
        what: String,
        of: Vec<String>,
    },
    Moved(&'static str, String),
    Lost(String),
    Prose(String),
    Tool {
        id: String,
        verb: String,
        arg: String,
        end: Option<(String, bool)>,
        out: Vec<String>,
        cut: u64,
        ms: Ms,
    },
    Judged {
        what: String,
        why: String,
        back: String,
    },
    Refused {
        what: String,
        why: String,
    },
    Ask(Ask),
    Answered {
        text: String,
        granted: Option<String>,
    },
    Withdrawn(String),
    Plan(usize),
    Check {
        cmd: String,
        ok: bool,
    },
    Failed {
        why: String,
        way: String,
    },
    Stopped(String),
    /// The end of one piece of work, with what it took.
    End {
        ms: Ms,
        waited: Ms,
        spend: Box<Spend>,
    },
}

#[derive(Clone, Debug)]
pub struct Agent {
    /// `heat-pumps` or `heat-pumps/quotes-north`. Never changes.
    pub who: String,
    pub name: String,
    pub title: String,
    pub route: String,
    /// The route it began with.
    pub first_route: String,
    pub reach: String,
    pub question: Option<usize>,
    pub state: State,
    pub since: Ms,
    pub last: Ms,
    pub began: Ms,
    pub turn: Ms,
    pub entries: Vec<(Ms, Entry)>,
    pub plan: Vec<Question>,
    pub limits: Option<(u64, u64)>,
    pub ask: Option<Ask>,
    pub back: Option<Back>,
    pub check: Option<(String, bool)>,
    /// Words that arrived at Skein and that the agent has not been given yet.
    pub pending: Vec<(String, String, bool)>,
    pub partial: Option<String>,
    pub spend: Spend,
    turn_spend: Spend,
    turn_from: usize,
    /// In a recording, what the owner is typing.
    pub draft: String,
    /// How long this piece of work has waited for the owner.
    waited: Ms,
    pub asked: usize,
    pub seen: Ms,
    pub away: bool,
    /// The colour of its assignment.
    pub yarn: u8,
    /// Whether the times of its entries are real.
    pub timed: bool,
    /// When Skein was asked about it, if it does not say by itself what happens.
    pub looked: Option<Ms>,
    /// What Skein says besides its state, and the commands that go on with it.
    pub detail: String,
    pub go_on: Option<String>,
    /// Grows with every event of the assignment. Turns the spindle, which nothing else does.
    pub pulse: u32,
    /// What it is about, if that is on record.
    pub folder: Option<String>,
    /// See `Fact`.
    pub here: bool,
    pub resend: bool,
    pub new_provider: Option<String>,
    pub new_price: Option<String>,
    pub effort_used: Option<String>,
    /// How full its context is, and how much its model takes in, as far as Skein says so.
    pub context: Option<(Context, Option<u64>)>,
    /// How much of the last request came out of the provider's cache, in percent.
    pub cache: Option<u64>,
    /// What its outputs showed of which file. Read only when a reference is looked at.
    evidence: std::cell::OnceCell<Evidence>,
}

impl Agent {
    pub fn evidence(&self) -> &Evidence {
        self.evidence.get_or_init(|| Evidence::of(&self.entries))
    }

    pub fn is_worker(&self) -> bool {
        self.who.contains('/')
    }

    pub fn short(&self) -> &str {
        self.who.rsplit('/').next().unwrap_or(&self.who)
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Working | State::Silent | State::Queued(_))
    }

    pub fn is_new(&self) -> bool {
        self.last > self.seen && !self.busy()
    }

    /// `finished` never sounds like more than it is: only a check that ran makes it `checked`.
    pub fn state_words(&self) -> String {
        match (&self.state, &self.check) {
            (State::Finished, Some((_, true))) => "finished and checked".into(),
            (State::Finished, Some((_, false))) => "finished, but the check FAILED".into(),
            (s, _) => s.word().into(),
        }
    }

    /// What it is doing now, as something being done.
    pub fn doing_now(&self) -> String {
        let Some(d) = self.doing() else {
            return match self.entries.last() {
                _ if self.spend.open > 0 => "thinking".into(),
                Some((_, Entry::Moved("busy", _))) => "waiting for the provider".into(),
                _ => "between steps".into(),
            };
        };
        let (verb, arg) = d.split_once(' ').unwrap_or((&d, ""));
        let verb = match verb {
            "ran" => "running",
            "read" => "reading",
            "edited" => "editing",
            "fetched" => "fetching",
            "sent" => "sending",
            other => other,
        };
        format!("{verb} {arg}")
    }

    pub fn doing(&self) -> Option<String> {
        self.entries.iter().rev().find_map(|(_, e)| match e {
            Entry::Tool { verb, arg, end: None, .. } => Some(format!("{verb} {arg}")),
            _ => None,
        })
    }

    /// Where each piece of work begins: the owner's words, except those said on the way.
    pub fn turns(&self) -> Vec<usize> {
        (0..self.entries.len()).filter(|&i| matches!(self.entries[i].1, Entry::You { steer: false, .. })).collect()
    }

    pub fn last_prose(&self) -> Option<&str> {
        self.entries.iter().rev().find_map(|(_, e)| match e {
            Entry::Prose(t) => Some(t.as_str()),
            _ => None,
        })
    }

    pub fn failure(&self) -> Option<(&str, &str)> {
        self.entries.iter().rev().find_map(|(_, e)| match e {
            Entry::Failed { why, way } => Some((why.as_str(), way.as_str())),
            _ => None,
        })
    }
}

pub struct Model {
    pub now: Ms,
    /// In the order they were started. That order never changes.
    pub agents: Vec<Agent>,
    index: HashMap<String, usize>,
    /// When an interface was last closed.
    pub left: Option<Ms>,
    /// The next moment at which something will look different without a new event.
    pub silent_at: Option<Ms>,
    /// When Skein was asked how things stand, if it does not say so by itself.
    pub looked: Option<Ms>,
}

impl Model {
    pub fn build(world: &dyn World, events: &[Event], now: Ms) -> Self {
        let mut m = Self {
            now,
            agents: Vec::new(),
            index: HashMap::new(),
            left: None,
            silent_at: None,
            looked: world.looked(),
        };
        // What Skein has on record has happened, whatever a journal says about time.
        for e in events.iter().take_while(|e| e.at <= now || world.looked().is_some()) {
            m.apply(e);
        }
        for d in world.did().iter().filter(|d| d.at <= now) {
            m.apply_act(d);
        }
        // A lead whose workers are busy is not silent. It is waiting for them.
        let waits: std::collections::HashSet<String> = m
            .agents
            .iter()
            .filter(|a| a.is_worker() && (a.busy() || a.ask.is_some()))
            .filter_map(|a| a.who.split('/').next().map(str::to_string))
            .collect();
        for a in &mut m.agents {
            if let Some(f) = world.fact(&a.who) {
                a.state = match f.state.as_str() {
                    "working" => State::Working,
                    "finished" => State::Finished,
                    "failed" => State::Failed,
                    "damaged" => State::Damaged,
                    "unknown" => State::Unknown,
                    _ => State::Stopped,
                };
                (a.detail, a.go_on, a.folder) = (f.detail.clone(), f.go_on.clone(), f.folder.clone());
                (a.here, a.resend, a.away) = (f.here, f.resend, f.away);
                a.effort_used.clone_from(&f.effort_used);
                (a.new_provider, a.context) = (f.new_provider.clone(), Some((f.context, f.limit)));
                a.new_price.clone_from(&f.new_price);
                a.pulse += f.beats;
                if !f.live {
                    (a.last, a.since, a.seen) = (f.changed, f.changed, f.changed);
                    a.looked = Some(f.asked);
                    // Nothing is known of the time since.
                    continue;
                }
            }
            if a.ask.is_some() {
                a.state = State::NeedsYou;
            }
            // A command has a time limit of its own. A fetch or a request should say something.
            let running = a.doing().is_some_and(|d| d.starts_with("ran "));
            if a.state == State::Working && !running && !waits.contains(&a.who) {
                let at = a.last + SILENT_AFTER;
                if at <= now {
                    a.state = State::Silent;
                    a.since = a.last;
                } else {
                    m.silent_at = Some(m.silent_at.map_or(at, |s| s.min(at)));
                }
            }
        }
        m
    }

    pub fn get(&self, who: &str) -> Option<&Agent> {
        self.index.get(who).map(|&i| &self.agents[i])
    }

    fn apply(&mut self, e: &Event) {
        if let Ev::Open { title, route, reach, question, timed, .. } = &e.ev {
            let top = e.who.split('/').next().and_then(|t| self.get(t)).map(|a| a.yarn);
            let yarn = top.unwrap_or_else(|| (self.assignments().count() % 7) as u8);
            self.index.insert(e.who.clone(), self.agents.len());
            self.agents.push(Agent {
                who: e.who.clone(),
                name: e.who.clone(),
                title: title.clone(),
                route: route.clone(),
                first_route: route.clone(),
                reach: reach.clone(),
                question: *question,
                state: State::Queued(String::new()),
                since: e.at,
                last: e.at,
                began: e.at,
                turn: e.at,
                entries: vec![(e.at, Entry::You { text: title.clone(), steer: false })],
                plan: Vec::new(),
                limits: None,
                ask: None,
                back: None,
                check: None,
                pending: Vec::new(),
                partial: None,
                spend: Spend::default(),
                turn_spend: Spend::default(),
                turn_from: 1,
                draft: String::new(),
                waited: 0,
                asked: 0,
                seen: 0,
                away: false,
                yarn,
                timed: *timed,
                looked: None,
                detail: String::new(),
                folder: None,
                here: false,
                resend: false,
                new_provider: None,
                new_price: None,
                effort_used: None,
                context: None,
                cache: None,
                go_on: None,
                pulse: 0,
                evidence: Default::default(),
            });
            return;
        }
        let Some(&i) = self.index.get(&e.who) else { return };
        if let Some(&top) = e.who.split_once('/').and_then(|(t, _)| self.index.get(t)) {
            self.agents[top].pulse += 1;
        }
        let a = &mut self.agents[i];
        a.pulse += 1;
        let at = e.at;
        let put = |a: &mut Agent, entry: Entry| a.entries.push((at, entry));
        let set = |a: &mut Agent, s: State| {
            if a.state != s {
                a.state = s;
                a.since = at;
            }
        };
        if !matches!(e.ev, Ev::Queued { .. }) {
            a.last = at;
        }
        match &e.ev {
            Ev::Open { .. } => {}
            Ev::Turn => {
                a.turn = at;
                a.turn_from = a.entries.len();
                a.turn_spend = Spend::default();
                a.waited = 0;
                a.check = None;
                a.away = false;
                set(a, State::Working);
            }
            Ev::Plan(q) => {
                a.plan = q.clone();
                put(a, Entry::Plan(q.len()));
            }
            Ev::Limits { warn, stop } => a.limits = Some((*warn, *stop)),
            Ev::Queued { id, text, after } => a.pending.push((id.clone(), text.clone(), *after)),
            Ev::Heard { id, text } => {
                a.pending.retain(|p| p.0 != *id);
                let steer = a.entries.len() > a.turn_from;
                put(a, Entry::You { text: text.clone(), steer });
            }
            Ev::Draft(t) => a.draft = t.clone(),
            Ev::Route(r) => {
                a.route = r.clone();
                put(a, Entry::Route(r.clone()));
            }
            Ev::Differs(what) => put(a, Entry::Differs(what.clone())),
            Ev::Undone { what, of } => put(a, Entry::Undone { what: what.clone(), of: of.clone() }),
            Ev::Moved { what, now, reach } => {
                a.reach.clone_from(reach);
                put(a, Entry::Moved(what, now.clone()));
            }
            Ev::Partial(t) => a.partial = Some(t.clone()),
            Ev::Text(t) => {
                a.partial = None;
                put(a, Entry::Prose(t.clone()));
            }
            Ev::Tool { id, verb, arg } => {
                put(
                    a,
                    Entry::Tool {
                        id: id.clone(),
                        verb: verb.clone(),
                        arg: arg.clone(),
                        end: None,
                        out: Vec::new(),
                        cut: 0,
                        ms: 0,
                    },
                );
            }
            Ev::ToolEnd { id, end, ok, out, cut, ms } => {
                if let Some(Entry::Tool { end: e, out: o, cut: c, ms: m, .. }) = a
                    .entries
                    .iter_mut()
                    .rev()
                    .map(|x| &mut x.1)
                    .find(|x| matches!(x, Entry::Tool { id: i, end: None, .. } if i == id))
                {
                    *e = Some((end.clone(), *ok));
                    *o = out.clone();
                    *c = *cut;
                    *m = *ms;
                }
            }
            Ev::Request { id, hold, owed } => {
                for s in [&mut a.spend, &mut a.turn_spend] {
                    s.open += 1;
                    s.held += hold;
                    s.owed += u64::from(*owed);
                    s.holds.push((id.clone(), *hold, *owed));
                }
            }
            Ev::Reply { id, cost, tin, cached, written, tout } => {
                a.partial = None;
                // Nothing is said of a cache that has never held anything.
                let part = tin.filter(|n| *n > 0).and_then(|n| Some((*cached)?.min(n) * 100 / n));
                if tin.is_some() {
                    a.cache = part.filter(|p| *p > 0 || a.cache.is_some());
                }
                for s in [&mut a.spend, &mut a.turn_spend] {
                    // A request is counted once, whatever else arrives for it.
                    let Some(i) = s.holds.iter().position(|h| h.0 == *id) else { continue };
                    s.open -= 1;
                    let (_, hold, owed) = s.holds.remove(i);
                    s.held -= hold;
                    s.owed -= u64::from(owed);
                    s.tin.add(*tin);
                    s.cached.add(*cached);
                    s.written.add(*written);
                    s.tout.add(*tout);
                    match cost {
                        Cost::Settled(n) => {
                            s.settled = s.settled.saturating_add(*n);
                            s.settled_n += 1;
                            s.largest = s.largest.max(*n);
                        }
                        Cost::NotMetered => s.plan += 1,
                        Cost::Unknown => s.unknown += 1,
                    }
                }
            }
            Ev::Lost(what) => put(a, Entry::Lost(what.clone())),
            Ev::Waiting(why) => set(a, State::Queued(why.clone())),
            Ev::Judged { what, why, back } => {
                put(a, Entry::Judged { what: what.clone(), why: why.clone(), back: back.clone() })
            }
            Ev::Refused { what, why } => put(a, Entry::Refused { what: what.clone(), why: why.clone() }),
            Ev::Ask(q) => {
                a.ask = Some(q.clone());
                a.asked += 1;
                put(a, Entry::Ask(q.clone()));
                set(a, State::NeedsYou);
            }
            Ev::Answered { text, granted, .. } => {
                a.ask = None;
                a.waited += at - a.since;
                put(a, Entry::Answered { text: text.clone(), granted: granted.clone() });
                set(a, State::Working);
            }
            Ev::Withdrawn { why, .. } => {
                a.ask = None;
                put(a, Entry::Withdrawn(why.clone()));
            }
            Ev::Handed(b) => a.back = Some(b.clone()),
            Ev::Check { cmd, ok } => {
                a.check = Some((cmd.clone(), *ok));
                put(a, Entry::Check { cmd: cmd.clone(), ok: *ok });
            }
            Ev::Failed { why, way } => {
                put(a, Entry::Failed { why: why.clone(), way: way.clone() });
                set(a, State::Failed);
            }
            Ev::Stopped(by) => {
                // What was sent has no receipt now, so its cost is unknown, each of them.
                for s in [&mut a.spend, &mut a.turn_spend] {
                    for (_, hold, _) in std::mem::take(&mut s.holds) {
                        if hold > 0 {
                            s.unknown += 1
                        } else {
                            s.plan += 1
                        }
                    }
                    s.open = 0;
                    s.held = 0;
                    s.owed = 0;
                }
                a.partial = None;
                for (_, x) in &mut a.entries {
                    if let Entry::Tool { end: end @ None, .. } = x {
                        *end = Some(("stopped".into(), false));
                    }
                }
                put(a, Entry::Stopped(by.clone()));
                set(a, State::Stopped);
            }
            Ev::Done => {
                let (ms, spend) = (at - a.turn, Box::new(a.turn_spend.clone()));
                put(a, Entry::End { ms, waited: a.waited, spend });
                set(a, State::Finished);
            }
        }
    }

    fn apply_act(&mut self, d: &Did) {
        match &d.act {
            Act::Seen { who } if who.is_empty() => self.left = Some(d.at),
            Act::Seen { who } => {
                if let Some(&i) = self.index.get(who) {
                    self.agents[i].seen = self.agents[i].seen.max(d.at);
                }
            }
            Act::Untell { id } => {
                for a in &mut self.agents {
                    a.pending.retain(|p| p.0 != *id);
                }
            }
            Act::Name { who, name } => {
                if let Some(&i) = self.index.get(who) {
                    self.agents[i].name = name.clone();
                }
            }
            Act::PutAway { who } => {
                if let Some(&i) = self.index.get(who) {
                    let a = &mut self.agents[i];
                    a.away = d.at >= a.last && !a.busy() && a.ask.is_none();
                }
            }
            _ => {}
        }
    }

    pub fn workers(&self, who: &str) -> Vec<&Agent> {
        self.agents.iter().filter(|a| a.who.strip_prefix(who).is_some_and(|r| r.starts_with('/'))).collect()
    }

    pub fn assignments(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().filter(|a| !a.is_worker())
    }

    /// Whether an assignment has left the desk. A problem or a question never does by itself.
    pub fn is_earlier(&self, a: &Agent) -> bool {
        let settled = self.looked.is_none() && a.state == State::Finished && self.asks_of(&a.who).is_empty();
        a.away || (settled && a.seen >= a.last && self.now.saturating_sub(a.last) > FOLD_AFTER)
    }

    pub fn total(&self, who: &str) -> Spend {
        let mut s = self.get(who).map(|a| a.spend.clone()).unwrap_or_default();
        for w in self.workers(who) {
            s.add(&w.spend);
        }
        s
    }

    /// Everyone in this assignment who waits for the owner.
    pub fn asks_of(&self, who: &str) -> Vec<&Agent> {
        self.agents
            .iter()
            .filter(|a| a.ask.is_some() && (a.who == who || a.who.starts_with(&format!("{who}/"))))
            .collect()
    }

    pub fn asks(&self) -> Vec<&Agent> {
        self.agents.iter().filter(|a| a.ask.is_some()).collect()
    }

    /// Whether anything in the assignment still moves.
    pub fn is_busy(&self, who: &str) -> bool {
        self.get(who).is_some_and(Agent::busy) || self.workers(who).iter().any(|w| w.busy())
    }

    /// An assignment by name, by full path, or by the unmistakable beginning of either.
    pub fn find(&self, text: &str) -> Result<&Agent, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("which one? give its name".into());
        }
        if let Some(a) = self.agents.iter().find(|a| a.name == text || a.who == text) {
            return Ok(a);
        }
        let hits: Vec<&Agent> =
            self.agents.iter().filter(|a| a.name.starts_with(text) || a.who.starts_with(text)).collect();
        let tops: Vec<&&Agent> = hits.iter().filter(|a| !a.is_worker()).collect();
        let workers: Vec<&Agent> =
            self.agents.iter().filter(|a| a.is_worker() && a.short().starts_with(text)).collect();
        match (tops.as_slice(), hits.as_slice(), workers.as_slice()) {
            ([one], _, _) => Ok(one),
            ([], [one], _) => Ok(one),
            ([], [], [one]) => Ok(one),
            ([], [], []) => Err(format!("{NOBODY} {text:?}")),
            _ => {
                let all = if hits.is_empty() { &workers } else { &hits };
                let some: Vec<&str> = all.iter().take(6).map(|a| a.name.as_str()).collect();
                Err(format!("{text:?} could be {}{}", some.join(", "), if all.len() > 6 { " or others" } else { "" }))
            }
        }
    }
}

/// Whether plain words can settle the question. More reach and unknown outcomes need a number.
pub fn words_settle(ask: &Ask) -> bool {
    ask.kind == Kind::Choice
}
