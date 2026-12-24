//! The `skein` command.
//!
//! Strict manual argument parser (zero clap/proc-macro bloat): fails closed on unknown,
//! duplicate, or conflicting flags.
//!
//! Subcommands:
//!   skein ask, skein fork: see `ask.rs`
//!   skein, skein desk, open, watch, stop: see `desk.rs`
//!   skein run --config <path> [--prompt <text> | --resend] [--op-id <id>] [--thread <dir> | --no-store] [--crash-step <step>]
//!       Without --prompt, an interrupted thread continues from its last record. If that would
//!       repeat a model call that may have been billed, it stops; --resend allows it.
//!       An --op-id can be used once; leave it out to get a fresh one.
//!   skein inspect --thread <dir>
//!   skein export --thread <dir>
//!   skein recover --thread <dir>

mod ask;
mod desk;
mod voice;

use skein::config::SkeinConfig;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go};
use skein::frame::Tail;
use skein::interrupt::install_signal_handlers;
use skein::journal::{self, Next};
use skein::v1;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn parse_flags(
    args: &[String],
    value_flags: &[&str],
    bool_flags: &[&str],
) -> Result<(BTreeMap<String, String>, HashSet<String>), String> {
    let mut vals: BTreeMap<String, String> = BTreeMap::new();
    let mut bools: HashSet<String> = HashSet::new();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if value_flags.contains(&flag) {
            // A lone `-` is no flag. Anything longer is one, and here the value was forgotten.
            if args.get(i + 1).is_none_or(|v| v.len() > 1 && v.starts_with('-')) {
                return Err(format!("missing value for flag {flag}"));
            }
            if vals.contains_key(flag) {
                return Err(format!("duplicate flag rejected: {flag}"));
            }
            vals.insert(flag.to_string(), args[i + 1].clone());
            i += 2;
        } else if bool_flags.contains(&flag) {
            if !bools.insert(flag.to_string()) {
                return Err(format!("duplicate flag rejected: {flag}"));
            }
            i += 1;
        } else {
            return Err(format!("unknown or unexpected argument: {flag}"));
        }
    }
    Ok((vals, bools))
}

fn default_op_id() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("op-{}-{}", std::process::id(), ns)
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 && !desk::is_for_a_person() {
        eprintln!("{}", ask::USAGE);
        std::process::exit(2);
    }
    // Before anything else looks at them: asking for help never sends, starts or changes anything.
    if args[1..].iter().take_while(|a| *a != "--").any(|a| a == "-h" || a == "--help") {
        let said = voice::say(&format!("{}\n", ask::USAGE));
        std::process::exit(i32::from(said.is_err()));
    }
    let word = args.get(1).map_or("", String::as_str);
    let plain = |done: Result<(), String>| done.map(|()| 0).map_err(|e| ask::Fail { code: 1, ..e.into() });
    let res = match word {
        "" | "desk" | "open" | "all" | "turns" | "cost" | "refs" | "find" | "copy" | "goose" | "help" => {
            desk::data(&args[1..]).unwrap_or_else(|| desk::app(&args[1..]))
        }
        "ask" => ask::ask(&args[2..]),
        "new" => ask::ask(&[&["--detach".to_string()], &args[2..]].concat()),
        "again" => ask::again(&args[2..]),
        "watch" => desk::watch(&args[2..]),
        "stop" => desk::stop(&args[2..]),
        "fork" => ask::fork(&args[2..]),
        "version" | "--version" => voice::say(concat!("skein ", env!("CARGO_PKG_VERSION"), "\n")).map(|()| 0).map_err(Into::into),
        "run" => cmd_run(&args[2..]).map(|()| 0).map_err(|f| ask::Fail { code: 1, ..f }),
        "inspect" => plain(cmd_inspect(&args[2..])),
        "export" => plain(cmd_export(&args[2..])),
        "recover" => plain(cmd_recover(&args[2..])),
        other => Err(format!("unknown subcommand: {other}").into()),
    };
    match res {
        Ok(code) => std::process::exit(code),
        Err(f) => {
            eprintln!("ERROR: {}", voice::clean(&f.error));
            std::process::exit(f.code);
        }
    }
}

fn cmd_run(args: &[String]) -> Result<(), ask::Fail> {
    let (vals, bools) = parse_flags(
        args,
        &[
            "--config",
            "--prompt",
            "--op-id",
            "--thread",
            "--crash-step",
            "--cancel-at",
        ],
        &["--no-store", "--resend"],
    )?;
    if bools.contains("--no-store") && vals.contains_key("--thread") {
        return Err("conflicting flags: --no-store cannot be combined with --thread".into());
    }
    let cfg_path = vals
        .get("--config")
        .ok_or_else(|| "missing required --config <path>".to_string())?;
    let go = match (vals.get("--prompt"), bools.contains("--resend")) {
        (Some(_), true) => return Err("conflicting flags: --prompt and --resend".into()),
        (Some(text), false) => Go::Say(text),
        (None, true) => Go::Resend,
        (None, false) => Go::Continue,
    };
    let op_id = vals.get("--op-id").cloned().unwrap_or_else(default_op_id);
    let crash_step = match vals.get("--crash-step") {
        Some(s) => CrashStep::parse(s)?,
        None => CrashStep::None,
    };
    let cancel_boundary = match vals.get("--cancel-at") {
        Some(s) => CancelBoundary::parse(s)?,
        None => CancelBoundary::None,
    };
    let thread_dir = vals.get("--thread").map(Path::new);
    if !matches!(go, Go::Say(_)) && thread_dir.is_none() {
        return Err("missing required --prompt <text>".into());
    }

    let cfg = SkeinConfig::load_from_path(Path::new(cfg_path))?;
    if cfg.tools_enabled() {
        install_signal_handlers();
    } else if cancel_boundary != CancelBoundary::None {
        return Err("invalid_flag: --cancel-at is only valid when tools are enabled".into());
    }
    let anchors = thread_dir.map(|_| ask::anchors()).transpose()?;
    let extras = Extras { anchors: anchors.as_deref(), ..Extras::default() };
    let outcome = execute(&cfg, &op_id, go, thread_dir, crash_step, cancel_boundary, extras)
        .map_err(|e| match vals.get("--thread") {
            Some(dir) if e.contains("skein fork") => {
                let error = format!("{}\nNext: skein fork --thread {dir} --to <new folder>", voice::one_line(&e));
                ask::Fail { code: 1, error }
            }
            _ => e.into(),
        })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn thread_arg(args: &[String]) -> Result<String, String> {
    let (mut vals, _) = parse_flags(args, &["--thread"], &[])?;
    vals.remove("--thread").ok_or_else(|| "missing required --thread <dir>".to_string())
}

fn print_json(v: &serde_json::Value) -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    Ok(())
}

fn refuse_damaged(tail: Tail, valid: usize) -> Result<(), String> {
    match tail {
        Tail::Clean => Ok(()),
        Tail::Torn { offset, detail } => {
            Err(format!("refused_truncated_tail (valid={valid}, offset={offset}): {detail}"))
        }
        Tail::Corrupt { detail, .. } => Err(format!("refused_corruption: {detail}")),
    }
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    let dir = thread_arg(args)?;
    let dir = Path::new(&dir);
    if v1::exists(dir) {
        let (events, tail) = v1::read(dir)?;
        refuse_damaged(tail, events.len())?;
        return print_json(&json!({
            "status": "clean",
            "format": 1,
            "event_count": events.len(),
            "next": "read-only: export it, or start a new thread",
        }));
    }
    let (t, tail) = journal::read(dir)?;
    refuse_damaged(tail, t.records.len())?;
    let next = match t.next() {
        Next::Wait => "your message".to_string(),
        Next::CallModel if t.last_call_unanswered() => {
            "your message, or --resend: the last model call gave no usable reply".to_string()
        }
        Next::CallModel => "a model call".to_string(),
        Next::RunTools(calls) => format!("{} tool call(s)", calls.len()),
    };
    print_json(&json!({
        "status": "clean",
        "format": 2,
        "event_count": t.records.len(),
        "unresolved_intents": t.open_effects(),
        "next": next,
    }))
}

fn cmd_export(args: &[String]) -> Result<(), String> {
    print_json(&journal::export(Path::new(&thread_arg(args)?))?)
}

fn cmd_recover(args: &[String]) -> Result<(), String> {
    let dir = thread_arg(args)?;
    let removed = journal::recover(Path::new(&dir))?;
    let (t, _) = journal::read(Path::new(&dir))?;
    print_json(&json!({"thread": {
        "status": if removed > 0 { "repaired_trailing_truncate" } else { "clean" },
        "event_count": t.records.len(),
        "unresolved_intents": t.open_effects(),
        "truncated_bytes": removed,
    }}))
}
