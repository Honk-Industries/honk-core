//! `skein ask`: one question, answered in the terminal (`ADR-0008`, milestone M1).
//!
//! The answer goes to standard output, everything else to standard error. Text from the model or
//! from a program is cleaned of control characters first, so that it cannot imitate Skein.

use serde_json::Value;
use skein::config::{Billing, SkeinConfig};
use skein::durability::random_hex;
use skein::engine::{execute, install_signal_handlers, CancelBoundary, CrashStep, Extras, Go};
use skein::frame::Tail;
use skein::http_client::ToolCall;
use skein::journal::{self, Effect, Journal, Next, Outcome, Record, ToolResult, Watch};
use skein::role::{check_name, settings};
use skein::spend::Spend;
use std::cell::RefCell;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

pub const USAGE: &str = "\
Usage: skein ask [options] \"question\"
  --role <name>     default: look
  --route <name>    one of the role's routes; default: its first
  --thread <name>   go on with an earlier thread; without a question, finish what was interrupted
  --resend          allow repeating a request that may already have been paid for
  --accept-unknown-cost   go on although an earlier cost is unknown and cannot be estimated

  skein                 open the application
  skein desk            every assignment and how it stands          --json: as data
  skein open <name>     a conversation; without a terminal, as text   --json: as data
  skein all | turns | cost | refs | copy <name>, skein find <words>, skein help

  skein fork --thread <name> [--role <name>]     continue a copy of a thread as a new one
  skein fork --thread <folder> --to <new folder>   the same, for threads of `skein run`

Roles and routes are files in ~/.config/skein. Threads are kept in ~/.local/state/skein.";

fn home() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok().filter(|h| Path::new(h).is_absolute());
    Ok(PathBuf::from(home.ok_or("HOME is not set to a folder")?))
}

pub fn state_folder() -> Result<PathBuf, String> {
    Ok(home()?.join(".local/state/skein"))
}

/// One folder for every stored thread, whichever command runs it.
pub fn anchors() -> Result<PathBuf, String> {
    Ok(state_folder()?.join("anchors"))
}

struct Places {
    config: PathBuf,
    threads: PathBuf,
    anchors: PathBuf,
}

impl Places {
    fn of(role: &str) -> Result<Self, String> {
        check_name("role", role)?;
        let home = home()?;
        let places = Self {
            config: home.join(".config/skein"),
            threads: state_folder()?.join("threads").join(role),
            anchors: anchors()?,
        };
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&places.threads)
            .map_err(|e| format!("create {}: {e}", places.threads.display()))?;
        Ok(places)
    }

    fn thread(&self, name: &str) -> Result<PathBuf, String> {
        check_name("thread", name)?;
        let dir = self.threads.join(name);
        if !dir.join(journal::FILE).is_file() {
            return Err(format!("there is no thread {name:?} for this role"));
        }
        Ok(dir)
    }

    /// A folder that did not exist before.
    fn new_thread(&self) -> Result<(String, PathBuf), String> {
        loop {
            let name = random_hex()?[..8].to_string();
            let dir = self.threads.join(&name);
            match DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok((name, dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("create {}: {e}", dir.display())),
            }
        }
    }
}

/// Text that did not come from Skein, made harmless for a terminal.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            // Also the characters that silently reorder a line.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// For Skein's own lines: foreign text inside them cannot start a new one.
fn one_line(text: &str) -> String {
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

#[derive(Default)]
struct Totals {
    requests: u32,
    input: Count,
    cached: Count,
    output: Count,
    call: Option<ToolCall>,
}

impl Totals {
    fn see(&mut self, r: &Record) {
        match r {
            Record::Intent { effect: Effect::Tool(call), .. } => self.call = Some(call.clone()),
            Record::Receipt { duration_ms, outcome: Outcome::Tool(result), .. } => {
                if let Some(call) = self.call.take() {
                    eprintln!("{}  {duration_ms} ms", describe(&call, result));
                }
            }
            Record::Receipt { outcome: Outcome::Model(m), .. } => {
                self.requests += 1;
                self.input.add(m.prompt_tokens);
                self.cached.add(m.cached_tokens);
                self.output.add(m.completion_tokens);
                // What the model says before it uses a tool.
                if !m.tool_calls.is_empty() && !m.text.trim().is_empty() {
                    eprintln!("  {}", line(&m.text));
                }
            }
            Record::Receipt { outcome: Outcome::Renewal { error: None, .. }, .. } => {
                eprintln!("  ChatGPT sign-in renewed")
            }
            _ => {}
        }
    }
}

fn describe(call: &ToolCall, result: &ToolResult) -> String {
    let argument = |key: &str| {
        serde_json::from_str::<Value>(&call.function.arguments)
            .ok()
            .and_then(|v| v[key].as_str().map(line))
            .unwrap_or_else(|| line(&call.function.arguments))
    };
    let what = match call.function.name.as_str() {
        "exec" => format!("$ {}", argument("command")),
        name => format!("> {} {}", line(name), argument("path")),
    };
    let content = serde_json::from_str::<Value>(&result.content).unwrap_or_default();
    let end = match (&result.error, content["exit_code"].as_i64()) {
        (Some(e), _) => line(e),
        (None, Some(code)) => format!("exit {code}"),
        (None, None) => "ok".to_string(),
    };
    let cut = match content["omitted_bytes"].as_u64() {
        Some(n) => format!(", output cut for the model: {n} bytes left out"),
        None => String::new(),
    };
    format!("{what}\n    {end}{cut}")
}

fn header(role: &str, cfg: &SkeinConfig) -> String {
    let payer = match cfg.route.billing {
        Billing::Subscription => "your ChatGPT plan",
        Billing::Metered => "paid per request",
        Billing::Local => "local",
    };
    let sees = match &cfg.view {
        Some(v) => format!("can read {}", v.read.join(", ")),
        None => "sees no files".to_string(),
    };
    format!("{role} · {} · {payer} · {sees}", cfg.route.model)
}

fn footer(t: &Totals, cfg: &SkeinConfig, spend: Option<Spend>, seconds: f32) -> String {
    let mut out = format!("{} request(s) · tokens in: {}", t.requests, t.input.show());
    let counted = !t.input.missing && !t.cached.missing && t.input.sum > 0;
    if let Some(all) = t.cached.sum.checked_mul(100).filter(|_| counted) {
        out += &format!(" ({}% cached)", all / t.input.sum);
    }
    out += &format!(", out: {} · {seconds:.1} s", t.output.show());
    if cfg.route.billing == Billing::Subscription {
        out += " · plan allowance used: unknown";
    }
    match spend {
        None => out += " · cost so far: unknown",
        // A thread keeps what it has cost, whatever route it uses now.
        Some(s) if cfg.spends_money() || !s.is_nothing() => {
            out += &format!(" · this thread cost {}", s.settled);
            if s.unknown > 0 {
                out += &format!(" and {} unknown amount(s)", s.unknown);
                if let Ok(Some(e)) = s.estimate() {
                    out += &format!(", at a guess {e}, which bounds nothing");
                }
            }
        }
        Some(_) => {}
    }
    out
}

/// What the operator can do after a failure, from what the thread and the error say.
fn way_on(name: &str, dir: &Path, error: &str, role: &str) -> String {
    let flag = role_flag(role);
    let ask = format!("skein ask{flag} --thread {name}");
    if error.contains("skein fork") {
        return format!("skein fork{flag} --thread {name}");
    }
    if error.contains("--accept-unknown-cost") {
        let unanswered = journal::read(dir).is_ok_and(|(t, _)| t.last_call_unanswered());
        let resend = if unanswered { " --resend" } else { "" };
        return format!("{ask}{resend} --accept-unknown-cost   (after checking the provider's record)");
    }
    if error.contains("belongs to ") {
        return "use the role named above".to_string();
    }
    if error.contains("stop line") {
        return "ask in a new thread, or raise stop.stop_usd in the role".to_string();
    }
    let ways = next_step(name, dir, role, &journal::read(dir));
    let lines = ways.iter().map(|(way, note)| if note.is_empty() { way.clone() } else { format!("{way}   ({note})") });
    lines.collect::<Vec<_>>().join("\n   or: ")
}

fn role_flag(role: &str) -> String {
    if role == "look" { String::new() } else { format!(" --role {role}") }
}

/// The commands that go on with a thread as it stands, each with what has to be known about it.
pub fn next_step(name: &str, dir: &Path, role: &str, read: &Result<(journal::Thread, Tail), String>) -> Vec<(String, &'static str)> {
    let ask = format!("skein ask{} --thread {name}", role_flag(role));
    let say = (format!("{ask} \"...\""), "");
    match read {
        Ok((_, Tail::Torn { .. })) => vec![(format!("skein recover --thread {}", dir.display()), "removes the unfinished last record")],
        Err(_) | Ok((_, Tail::Corrupt { .. })) => vec![(format!("skein export --thread {}", dir.display()), "the thread is damaged; this shows what is left")],
        Ok((t, _)) if t.last_call_unanswered() => vec![(format!("{ask} --resend"), "repeats the request, which may already count"), say],
        Ok((t, _)) if t.next() == Next::Wait => vec![say],
        Ok(_) => vec![(ask, "")],
    }
}

/// Flags as in `parse_flags`, and at most one question.
fn split_question(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let (mut flags, mut question, mut args) = (Vec::new(), None, args.iter());
    while let Some(a) = args.next() {
        if a.starts_with("--") {
            flags.push(a.clone());
            if !["--resend", "--accept-unknown-cost"].contains(&a.as_str()) {
                flags.extend(args.next().cloned());
            }
        } else if question.replace(a.clone()).is_some() {
            return Err("more than one question; put quotes around it".to_string());
        }
    }
    Ok((flags, question.filter(|q| !q.trim().is_empty())))
}

pub fn ask(args: &[String]) -> Result<(), String> {
    let (flags, question) = split_question(args)?;
    let (vals, bools) = super::parse_flags(
        &flags,
        &["--role", "--route", "--thread"],
        &["--resend", "--accept-unknown-cost"],
    )?;
    let go = match (&question, bools.contains("--resend")) {
        (Some(_), true) => return Err("--resend repeats a request; ask again without it".to_string()),
        (Some(text), false) => Go::Say(text),
        (None, true) => Go::Resend,
        (None, false) => Go::Continue,
    };
    if question.is_none() && !vals.contains_key("--thread") {
        return Err(USAGE.to_string());
    }
    let role = vals.get("--role").map_or("look", String::as_str);
    let places = Places::of(role)?;
    let here = std::env::current_dir().map_err(|e| format!("this folder: {e}"))?;
    let cfg = settings(&places.config, role, vals.get("--route").map(String::as_str), &here)?;
    let (name, dir) = match vals.get("--thread") {
        Some(name) => (name.clone(), places.thread(name)?),
        None => places.new_thread()?,
    };

    // The name comes first: whatever happens next, it leads back here.
    eprintln!("{} · thread {name}", one_line(&header(role, &cfg)));
    install_signal_handlers();
    let began = Instant::now();
    let totals = Rc::new(RefCell::new(Totals::default()));
    let seen = Rc::clone(&totals);
    let watch: Watch = Box::new(move |r| seen.borrow_mut().see(r));
    let extras = Extras {
        anchors: Some(&places.anchors),
        role: Some(role),
        accept_unknown_cost: bools.contains("--accept-unknown-cost"),
        watch: Some(watch),
    };
    let op_id = super::default_op_id();
    let done = execute(&cfg, &op_id, go, Some(&dir), CrashStep::None, CancelBoundary::None, extras);

    let spend = journal::read(&dir).ok().and_then(|(t, _)| Spend::of(&t).ok());
    if let Ok(answer) = &done {
        println!("{}", clean(answer.assistant_text.trim_end()));
    }
    let totals = totals.borrow();
    if totals.requests > 0 {
        eprintln!("{}", footer(&totals, &cfg, spend, began.elapsed().as_secs_f32()));
    }
    if let (Some(s), true) = (spend, cfg.spends_money()) {
        let (warn, _) = cfg.stop.clone().unwrap_or_default().amounts()?;
        if !matches!(s.estimate(), Ok(Some(e)) if e < warn) {
            eprintln!("warning: this thread's spending is above {warn}, or cannot be estimated");
        }
    }
    done.map(|_| ()).map_err(|e| {
        if !dir.join(journal::FILE).is_file() {
            // Nothing was recorded, so there is nothing to go on with.
            let _ = std::fs::remove_dir(&dir);
            return one_line(&e);
        }
        let next = clean(&way_on(&name, &dir, &e, role));
        format!("{}\nThe thread is kept. Next: {next}", one_line(&e))
    })
}

pub fn fork(args: &[String]) -> Result<(), String> {
    let (vals, _) = super::parse_flags(args, &["--thread", "--role", "--to"], &[])?;
    let thread = vals.get("--thread").ok_or(USAGE)?;
    if let Some(to) = vals.get("--to") {
        if vals.contains_key("--role") {
            return Err("conflicting flags: --to is for threads of `skein run`, which have no role".to_string());
        }
        let from = Path::new(thread);
        if !from.join(journal::FILE).is_file() {
            return Err(format!("there is no thread in {thread:?}"));
        }
        if let Some(own) = journal::read(from)?.0.role() {
            return Err(format!("this thread belongs to role {own:?}; fork it by name, without --to"));
        }
        let to = Path::new(to);
        DirBuilder::new().mode(0o700).create(to).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("{to:?} already exists; name a new folder"),
            _ => format!("create {to:?}: {e}"),
        })?;
        Journal::fork(from, to).inspect_err(|_| {
            // Only if nothing was written, so that the same command can be tried again.
            let _ = std::fs::remove_dir(to);
        })?;
        println!("{}", to.display());
        return Ok(());
    }
    let role = vals.get("--role").map_or("look", String::as_str);
    let places = Places::of(role)?;
    let from = places.thread(thread)?;
    // Checked first: a copy in the folder of another role would only make a fork nobody can use.
    let (t, _) = journal::read(&from)?;
    if t.role() != Some(role) {
        return Err(format!("this thread belongs to role {:?}; fork it there", t.role().unwrap_or("none")));
    }
    let (name, to) = places.new_thread()?;
    Journal::fork(&from, &to)?;
    println!("{name}");
    Ok(())
}
