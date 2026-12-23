//! `skein ask`: one question, answered in the terminal (`ADR-0008`, milestone M1).
//!
//! The answer goes to standard output, everything else to standard error. Text from the model or
//! from a program is cleaned of control characters first, so that it cannot imitate Skein.

use serde_json::Value;
use skein::config::{Billing, SkeinConfig};
use skein::durability::random_hex;
use skein::engine::{execute, install_signal_handlers, CancelBoundary, CrashStep, Extras, Go};
use skein::http_client::ToolCall;
use skein::journal::{self, Effect, Journal, Outcome, Record, ToolResult, Watch};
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

  skein fork --thread <name> [--role <name>]   continue an old copy of a thread as a new one

Roles and routes are files in ~/.config/skein. Threads are kept in ~/.local/state/skein.";

struct Places {
    config: PathBuf,
    threads: PathBuf,
    anchors: PathBuf,
}

impl Places {
    fn of(role: &str) -> Result<Self, String> {
        check_name("role", role)?;
        let home = std::env::var("HOME").ok().filter(|h| Path::new(h).is_absolute());
        let home = PathBuf::from(home.ok_or("HOME is not set to a folder")?);
        let state = home.join(".local/state/skein");
        let places = Self {
            config: home.join(".config/skein"),
            // By role: a thread cannot move to a role whose routes were not meant to see it.
            threads: state.join("threads").join(role),
            anchors: state.join("anchors"),
        };
        for folder in [&places.threads, &places.anchors] {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)
                .map_err(|e| format!("create {}: {e}", folder.display()))?;
        }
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

    fn new_thread(&self) -> Result<(String, PathBuf), String> {
        let name = random_hex()?[..8].to_string();
        let dir = self.threads.join(&name);
        Ok((name, dir))
    }
}

/// Text that did not come from Skein, made harmless for a terminal.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            // Also the characters that silently reorder a line.
            c if c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// One line, short enough to read.
fn line(text: &str) -> String {
    let mut lines = text.trim().lines();
    let first = lines.next().unwrap_or("");
    let short: String = first.chars().take(100).collect();
    let cut = short.len() < first.len() || lines.next().is_some();
    clean(&short).replace('\t', " ") + if cut { " …" } else { "" }
}

#[derive(Default)]
struct Totals {
    requests: u32,
    input: u64,
    cached: u64,
    output: u64,
    /// A reply without token counts makes the sums a lower bound.
    uncounted: bool,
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
                self.input += m.prompt_tokens.unwrap_or(0);
                self.cached += m.cached_tokens.unwrap_or(0);
                self.output += m.completion_tokens.unwrap_or(0);
                self.uncounted |= m.prompt_tokens.is_none() || m.completion_tokens.is_none();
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
    let exit = serde_json::from_str::<Value>(&result.content).ok();
    let end = match (&result.error, exit.and_then(|v| v["exit_code"].as_i64())) {
        (Some(e), _) => line(e),
        (None, Some(code)) => format!("exit {code}"),
        (None, None) => "ok".to_string(),
    };
    format!("{what}\n    {end}")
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
    let share = (t.cached * 100).checked_div(t.input).unwrap_or(0);
    let least = if t.uncounted { "at least " } else { "" };
    let mut out = format!(
        "{} request(s) · {least}{} tokens in ({share}% cached), {} out · {seconds:.1} s",
        t.requests, t.input, t.output
    );
    match (cfg.route.billing, spend) {
        (Billing::Subscription, _) => out += " · plan allowance used: unknown",
        (Billing::Local, _) => {}
        (Billing::Metered, None) => out += " · cost: unknown",
        (Billing::Metered, Some(s)) => {
            out += &format!(" · thread so far: settled {}", s.settled);
            if s.unknown > 0 {
                out += &format!(", {} cost(s) unknown", s.unknown);
                if let Some(e) = s.estimate() {
                    out += &format!(", estimated {e}, which bounds nothing");
                }
            }
        }
    }
    out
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

    eprintln!("{}", clean(&header(role, &cfg)));
    install_signal_handlers();
    let began = Instant::now();
    let totals = Rc::new(RefCell::new(Totals::default()));
    let seen = Rc::clone(&totals);
    let watch: Watch = Box::new(move |r| seen.borrow_mut().see(r));
    let extras = Extras {
        anchors: Some(&places.anchors),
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
    eprintln!("{} · thread {name}", footer(&totals, &cfg, spend, began.elapsed().as_secs_f32()));
    if let (Some(s), true) = (spend, cfg.spends_money()) {
        let (warn, _) = cfg.stop.clone().unwrap_or_default().amounts()?;
        if s.estimate().is_none_or(|e| e >= warn) {
            eprintln!("warning: this thread's spending is above {warn}, or cannot be estimated");
        }
    }
    done.map(|_| ()).map_err(|e| match dir.join(journal::FILE).is_file() {
        true => format!("{}\nThe thread is kept. Go on with: skein ask --thread {name}", clean(&e)),
        false => clean(&e),
    })
}

pub fn fork(args: &[String]) -> Result<(), String> {
    let (vals, _) = super::parse_flags(args, &["--thread", "--role"], &[])?;
    let places = Places::of(vals.get("--role").map_or("look", String::as_str))?;
    let from = places.thread(vals.get("--thread").ok_or(USAGE)?)?;
    let (name, to) = places.new_thread()?;
    Journal::fork(&from, &to)?;
    println!("{name}");
    Ok(())
}
