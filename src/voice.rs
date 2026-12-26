//! What `skein ask` and its kind say in the terminal. The answer goes to standard output,
//! everything else to standard error. Text from the model or from a program is cleaned of control
//! characters first. In a terminal Skein's own lines are dim, which cleaned text cannot be, so
//! that nothing can imitate them.

use skein::config::Billing;
use skein::context::Context;
use skein::engine::counted;
use skein::events::{ChangedFile, Event, Reason};
use skein::role::{outside, reach, ON_THE_WEB};
use skein::spend::Spend;
use skein::terms::{Route, Terms};
use std::io::{IsTerminal, Write};
use std::path::Path;

/// Text that did not come from Skein, made harmless for a terminal.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            // Also the characters that silently reorder a line.
            c if c.is_control() || matches!(c, '\u{61c}' | '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// For Skein's own lines: foreign text inside them cannot start a new one.
pub fn one_line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(2000).collect()
}

/// The first line of something, short enough to read.
fn line(text: &str) -> String {
    let text = text.trim();
    let first = text.lines().next().unwrap_or("");
    let short: String = one_line(first).chars().take(100).collect();
    let cut = short.len() < one_line(text).len();
    short + if cut { " …" } else { "" }
}

/// A line of Skein's own.
pub fn note(text: &str) {
    if std::io::stderr().is_terminal() {
        eprintln!("\x1b[2m{text}\x1b[0m");
    } else {
        eprintln!("{text}");
    }
}

/// Write an answer. A reader that has seen enough is no error: the answer is in the thread.
pub fn say(text: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(format!("standard output: {e}")),
        _ => Ok(()),
    }
}

/// A sum over replies that may not all report it.
#[derive(Default)]
struct Count {
    sum: u64,
    known: bool,
    missing: bool,
}

impl Count {
    fn add(&mut self, n: Option<u64>) {
        self.sum = self.sum.saturating_add(n.unwrap_or(0));
        self.known |= n.is_some();
        self.missing |= n.is_none();
    }

    fn show(&self) -> String {
        match (self.known, self.missing) {
            (true, false) => self.sum.to_string(),
            (true, true) => format!("at least {}", self.sum),
            (false, _) => "unknown".to_string(),
        }
    }
}

/// How a piece of work ended.
#[derive(Clone, PartialEq)]
pub enum Ending {
    Finished,
    Failed(String),
    Stopped(Reason, String),
}

impl Ending {
    /// Keeps the last one, until something else is asked.
    pub fn hear(last: &mut Option<Self>, e: &Event) {
        *last = match e {
            Event::Said { .. } => None,
            Event::Finished => Some(Self::Finished),
            Event::Failed { why } => Some(Self::Failed(why.to_string())),
            Event::Stopped { reason, why } => Some(Self::Stopped(*reason, why.to_string())),
            _ => return,
        };
    }

    pub fn code(&self) -> i32 {
        match self {
            Self::Finished => 0,
            Self::Stopped(Reason::Owner, _) => 130,
            _ => 1,
        }
    }
}

#[derive(Default)]
pub struct Voice {
    /// Whether the answer is shown while it is written.
    live: bool,
    requests: u32,
    input: Count,
    cached: Count,
    output: Count,
    /// The command under way, as it is shown.
    command: String,
    /// The last words of the model, until it is known whether they are the answer.
    words: String,
    /// What of them is on the screen already.
    shown: String,
    pub ending: Option<Ending>,
    pub failed: Option<String>,
    /// How much the model takes in, and what the thread holds.
    limit: Option<u64>,
    context: Option<Context>,
    warned: bool,
    /// What the provider did otherwise, as it was last said.
    differs: Option<String>,
    /// Its name, which those of its helpers begin with.
    thread: String,
}

impl Voice {
    pub fn new(limit: Option<u64>, thread: &str) -> Self {
        Self { live: std::io::stdout().is_terminal(), limit, thread: thread.to_string(), ..Self::default() }
    }

    /// Said once, before the request it matters for or as soon as it is so.
    pub fn holds(&mut self, context: Context) {
        self.context = Some(context);
        let Some(why) = context.warning(self.limit) else { return };
        if !std::mem::replace(&mut self.warned, true) {
            note(&format!("  {}. {why}. skein shorten makes room", context.words(self.limit)));
        }
    }

    /// Text that is still being written.
    pub fn partial(&mut self, text: &str) {
        if self.live {
            self.put(&clean(text));
            self.shown += text;
        }
    }

    /// A helper, as he would type its name.
    fn named(&self, helper: &str) -> String {
        if self.thread.is_empty() {
            line(helper)
        } else {
            format!("{}/{}", self.thread, line(helper))
        }
    }

    fn put(&mut self, text: &str) {
        if let Err(e) = say(text) {
            self.failed.get_or_insert(e);
        }
    }

    /// The words are complete. If they were shown on the way, only what is missing follows.
    fn settle(&mut self) {
        let (words, shown) = (std::mem::take(&mut self.words), std::mem::take(&mut self.shown));
        match words.strip_prefix(shown.as_str()) {
            Some(rest) if !shown.is_empty() => self.put(&format!("{}\n", clean(rest.trim_end()))),
            _ => {
                let gap = if shown.is_empty() { "" } else { "\n" };
                self.put(&format!("{gap}{}\n", clean(words.trim_end())));
            }
        }
    }

    pub fn event(&mut self, e: &Event) {
        Ending::hear(&mut self.ending, e);
        match e {
            Event::Tool { name, argument, helpers, .. } => {
                // What the model says before it uses a tool.
                if !self.shown.is_empty() {
                    self.settle();
                } else if !self.words.trim().is_empty() {
                    // Not a line of Skein's own, so it is marked and not dim.
                    eprintln!("  model: {}", line(&self.words));
                }
                self.words.clear();
                let what = argument.as_deref().map(line).unwrap_or_default();
                self.command = if *name == "exec" { format!("$ {what}") } else { format!("> {} {what}", line(name)) };
                if !helpers.is_empty() {
                    // He may want to look at one while it works, or to stop it.
                    self.command = String::new();
                    helpers.iter().for_each(|h| note(&format!("> {}  {}", self.named(&h.name), line(&h.task))));
                }
            }
            Event::ToolEnd { ms, helpers, .. } if !helpers.is_empty() => {
                for h in helpers {
                    let why = h.why.as_ref().map_or(String::new(), |w| format!(": {}", line(w)));
                    let took = match h.requests {
                        0 => String::new(),
                        n => format!(" · {} · {} · {}", line(&h.model), counted(n.into(), "request"), line(&h.cost)),
                    };
                    note(&format!("    {} {}{why}{took}", self.named(&h.name), line(&h.state)));
                    h.searched.iter().for_each(|s| note(&format!("      searched {}", line(s))));
                }
                note(&format!("    {:.1} s in all", *ms as f64 / 1000.0));
            }
            Event::ToolEnd { ms, end, omitted_bytes, used, .. } => {
                let cut = match omitted_bytes {
                    0 => String::new(),
                    n => format!(", output cut for the model: {n} bytes left out"),
                };
                // Only what was real work. All of it is in the events.
                let cost = used.filter(|u| u.cpu_ms() >= 1000).map_or(String::new(), |u| {
                    let peak = u.peak_rss_bytes.map_or(String::new(), |b| format!(", {} MB of memory", b / 1_000_000));
                    format!(", {:.1} s of processor time{peak}", u.cpu_ms() as f64 / 1000.0)
                });
                self.name_command();
                note(&format!("    {}{cut}  {ms} ms{cost}", line(end)));
            }
            Event::Reply {
                text,
                tokens_in,
                tokens_cached,
                tokens_out,
                context_measured,
                context_estimated,
                differs,
                ..
            } => {
                if let Some(d) = differs.as_ref().filter(|_| self.differs != *differs) {
                    note(&format!("  {}", one_line(d)));
                }
                self.differs.clone_from(differs);
                self.holds(Context {
                    measured: *context_measured,
                    estimated: *context_estimated,
                    ..Context::default()
                });
                self.requests += 1;
                self.input.add(*tokens_in);
                self.cached.add(*tokens_cached);
                self.output.add(*tokens_out);
                self.words = text.to_string();
            }
            Event::Changed { files, doubt, ignored, lost, .. } => {
                const MOST: usize = 20;
                self.name_command();
                let here = std::env::current_dir().unwrap_or_default();
                files.iter().take(MOST).for_each(|f| note(&format!("    {}", change(f, &here))));
                if files.len() > MOST {
                    note(&format!("    and {} more: skein diff", counted((files.len() - MOST) as u64, "file")));
                }
                if !ignored.is_empty() {
                    note(&format!("    made, and not followed: {}", line(&below(ignored, &here))));
                }
                if !lost.is_empty() {
                    note(&format!("    deleted, and not followed: {}", line(&below(lost, &here))));
                }
                if let Some(doubt) = doubt {
                    note(&format!("  {}", one_line(doubt)));
                }
            }
            // Its words stand with the call, and how many there were at the end.
            Event::Search { .. } => {}
            Event::Undone { .. } | Event::Shortened { kept_tokens: None } => {}
            Event::Shortened { .. } => note("  older output of commands is not sent any more, to make room"),
            Event::Renewed => note("  ChatGPT sign-in renewed"),
            Event::Busy { why, seconds } => {
                note(&format!("  the provider is busy, {}; asking again in {seconds} s", one_line(why)))
            }
            Event::Finished => self.settle(),
            Event::Failed { .. } | Event::Stopped { .. } => self.broke(),
            Event::Said { .. }
            | Event::Began { .. }
            | Event::Terms { .. }
            | Event::Model { .. }
            | Event::Request { .. }
            | Event::Lost { .. } => {}
        }
    }

    /// Above what came of it.
    fn name_command(&mut self) {
        if !self.command.is_empty() {
            note(&std::mem::take(&mut self.command));
        }
    }

    fn broke(&mut self) {
        if !std::mem::take(&mut self.shown).is_empty() {
            self.put("\n");
            note("  … it broke off here. This is not an answer.");
        }
        self.words.clear();
    }

    /// What this run took, and what the thread has cost.
    pub fn footer(&self, terms: Option<&Terms>, spend: Option<Spend>, seconds: f32) -> Option<String> {
        if self.requests == 0 {
            return None;
        }
        let mut out = format!("{} · tokens in: {}", counted(self.requests.into(), "request"), self.input.show());
        let known = !self.input.missing && !self.cached.missing && self.input.sum > 0;
        if let Some(all) = self.cached.sum.checked_mul(100).filter(|_| known) {
            out += &format!(" ({}% cached)", all / self.input.sum);
        }
        out += &format!(", out: {} · {seconds:.1} s", self.output.show());
        if terms.is_some_and(|t| t.route.billing == Billing::Subscription) {
            out += " · plan allowance used: unknown";
        }
        match spend {
            None => out += " · cost so far: unknown",
            // A thread keeps what it has cost, whatever route it uses now.
            Some(s) if terms.is_some_and(|t| t.route.spends_money()) || !s.is_nothing() => {
                out += &format!(" · this thread cost {}", s.settled);
                if s.unknown > 0 {
                    out += &format!(", and {} at unknown cost", counted(s.unknown.into(), "request"));
                    if let Ok(Some(e)) = s.estimate() {
                        out += &format!(", at a guess {e}, which bounds nothing");
                    }
                }
                if s.searches > 0 {
                    out += &format!(", and {}", s.searched_for());
                }
            }
            Some(_) => {}
        }
        if let Some(c) = self.context {
            out += &format!(" · {}", c.words(self.limit));
        }
        Some(out)
    }
}

/// The model, who is sent the thread, how hard the model is told to think and who pays.
pub fn route(r: &Route) -> String {
    let payer = match r.billing {
        Billing::Subscription => r.plan(),
        Billing::Metered => "paid per request",
        Billing::Local => "local",
    };
    let pinned = if r.effort_pinned { ", pinned" } else { "" };
    let effort = r.effort.as_ref().map_or(String::new(), |e| format!(" · effort {e}{pinned}"));
    let tier = r.tier.as_ref().map_or(String::new(), |t| format!(" · {t} tier"));
    format!("{} · {}{effort}{tier} · {payer}", r.model, r.provider())
}

/// Paths as they are seen from a folder, the first few of them.
pub fn below(paths: &[String], folder: &Path) -> String {
    let short = |p: &String| Path::new(p).strip_prefix(folder).unwrap_or(Path::new(p)).to_string_lossy().into_owned();
    let some = paths.iter().take(6).map(short).collect::<Vec<_>>().join(", ");
    match paths.len().saturating_sub(6) {
        0 => some,
        more => format!("{some} and {more} more"),
    }
}

/// One changed file, by its path in `folder`.
pub fn change(f: &ChangedFile, folder: &Path) -> String {
    let path = Path::new(f.path).strip_prefix(folder).unwrap_or(Path::new(f.path));
    let lines = [('+', f.added), ('-', f.removed)].into_iter().filter(|l| l.1 > 0);
    let lines: String = lines.map(|(sign, n)| format!(" {sign}{n}")).collect();
    format!("{} {}{lines}", f.how, line(&path.to_string_lossy()))
}

pub fn header(role: &str, terms: &Terms, name: &str) -> String {
    let sees = match &terms.search {
        Some(s) => outside(terms.web, &s.who()),
        None if terms.web => ON_THE_WEB.into(),
        None => reach(&terms.reads, &terms.writes),
    };
    one_line(&format!("{role} · {} · {sees} · thread {name}", route(&terms.route)))
}
