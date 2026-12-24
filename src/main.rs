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
//!   skein recover --thread <dir> [--ledger <dir>]
//!   skein ledger status --ledger <dir> [--cap-usd <dec>]
//!   skein ledger reconcile --config <path> --thread <dir>
//!   skein ledger writeoff --config <path> --op-id <id> --reason <text>

mod ask;
mod desk;
mod voice;

use skein::config::SkeinConfig;
use skein::engine::{
    execute, reconcile_thread_to_ledger, CancelBoundary, CrashStep, Extras, Go,
};
use skein::frame::Tail;
use skein::interrupt::install_signal_handlers;
use skein::journal::{self, Next};
use skein::ledger;
use skein::money::PicoUsd;
use skein::sandbox::run_confined_read_worker;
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
            if i + 1 >= args.len() {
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
        eprintln!("{}\n\nAlso: skein <run|inspect|export|recover|ledger|version>, see README.md", ask::USAGE);
        std::process::exit(2);
    }
    let word = args.get(1).map_or("", String::as_str);
    let plain = |done: Result<(), String>| done.map(|()| 0).map_err(|error| ask::Fail { code: 1, error });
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
        "run" => plain(cmd_run(&args[2..])),
        "inspect" => plain(cmd_inspect(&args[2..])),
        "export" => plain(cmd_export(&args[2..])),
        "recover" => plain(cmd_recover(&args[2..])),
        "ledger" => plain(cmd_ledger(&args[2..])),
        "__work" => ask::worker(),
        "__confined-read" => plain(cmd_confined_read(&args[2..])),
        other => Err(format!("unknown subcommand: {other}").into()),
    };
    match res {
        Ok(code) => std::process::exit(code),
        Err(f) => {
            eprintln!("ERROR: {}", f.error);
            std::process::exit(f.code);
        }
    }
}

fn cmd_confined_read(args: &[String]) -> Result<(), String> {
    let (vals, _) = parse_flags(
        args,
        &["--path", "--max-file-bytes", "--max-output-bytes"],
        &[],
    )?;
    let path = vals
        .get("--path")
        .ok_or_else(|| "missing required --path <path>".to_string())?;
    let max_file_bytes: u64 = vals
        .get("--max-file-bytes")
        .ok_or_else(|| "missing required --max-file-bytes <n>".to_string())?
        .parse()
        .map_err(|_| "invalid --max-file-bytes integer".to_string())?;
    let max_output_bytes: usize = vals
        .get("--max-output-bytes")
        .ok_or_else(|| "missing required --max-output-bytes <n>".to_string())?
        .parse()
        .map_err(|_| "invalid --max-output-bytes integer".to_string())?;

    let result = run_confined_read_worker(Path::new(path), max_file_bytes, max_output_bytes)?;
    println!(
        "{}",
        serde_json::to_string(&result).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_run(args: &[String]) -> Result<(), String> {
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
        return Err("conflicting flags: --no-store cannot be combined with --thread".to_string());
    }
    let cfg_path = vals
        .get("--config")
        .ok_or_else(|| "missing required --config <path>".to_string())?;
    let go = match (vals.get("--prompt"), bools.contains("--resend")) {
        (Some(_), true) => return Err("conflicting flags: --prompt and --resend".to_string()),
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
        return Err("missing required --prompt <text>".to_string());
    }

    let cfg = SkeinConfig::load_from_path(Path::new(cfg_path))?;
    if cfg.tools_enabled() {
        install_signal_handlers();
    } else if cancel_boundary != CancelBoundary::None {
        return Err("invalid_flag: --cancel-at is only valid when tools are enabled".to_string());
    }
    let anchors = thread_dir.map(|_| ask::anchors()).transpose()?;
    let extras = Extras { anchors: anchors.as_deref(), ..Extras::default() };
    let outcome = execute(&cfg, &op_id, go, thread_dir, crash_step, cancel_boundary, extras)
        .map_err(|e| match vals.get("--thread") {
            Some(dir) if e.contains("skein fork") => {
                format!("{e}\nNext: skein fork --thread {dir} --to <new folder>")
            }
            _ => e,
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
    let (vals, _) = parse_flags(args, &["--thread", "--ledger"], &[])?;
    if !vals.contains_key("--thread") && !vals.contains_key("--ledger") {
        return Err("recover requires --thread <dir> and/or --ledger <dir>".to_string());
    }
    let mut thread_status = serde_json::Value::Null;
    if let Some(td) = vals.get("--thread") {
        let removed = journal::recover(Path::new(td))?;
        let (t, _) = journal::read(Path::new(td))?;
        thread_status = json!({
            "status": if removed > 0 { "repaired_trailing_truncate" } else { "clean" },
            "event_count": t.records.len(),
            "unresolved_intents": t.open_effects(),
            "truncated_bytes": removed,
        });
    }
    let mut ledger_truncated = serde_json::Value::Null;
    if let Some(ld) = vals.get("--ledger") {
        let bytes = ledger::recover_ledger(Path::new(ld))?;
        ledger_truncated = json!(bytes);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "thread": thread_status,
            "ledger_truncated_bytes": ledger_truncated,
        }))
        .map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_ledger(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Usage: skein ledger <status|reconcile|writeoff> [options]".to_string());
    }
    match args[0].as_str() {
        "status" => {
            let (vals, _) = parse_flags(&args[1..], &["--ledger", "--cap-usd"], &[])?;
            let ld = vals
                .get("--ledger")
                .ok_or_else(|| "missing required --ledger <dir>".to_string())?;
            let sum = ledger::inspect_readonly(Path::new(ld))?;
            let rem = match vals.get("--cap-usd") {
                Some(c) => {
                    let cap = PicoUsd::parse_decimal_str(c, false)?;
                    Some(sum.remaining_under_cap(cap).to_decimal_string())
                }
                None => None,
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "settled_usd": sum.settled_picos.to_decimal_string(),
                    "in_flight_reserved_usd": sum.in_flight_reserved_picos.to_decimal_string(),
                    "unsettled_liability_usd": sum.unsettled_liability_picos.to_decimal_string(),
                    "written_off_liability_usd": sum.written_off_liability_picos.to_decimal_string(),
                    "accounting_breach_usd": sum.accounting_breach_picos.to_decimal_string(),
                    "accounting_breach_count": sum.ops.values().filter(|r| r.state == ledger::OpLedgerState::AccountingBreach).count(),
                    "total_committed_usd": sum.total_committed_picos.to_decimal_string(),
                    "remaining_under_cap_usd": rem,
                    "entry_count": sum.entry_count,
                    "op_count": sum.ops.len(),
                }))
                .map_err(|e| e.to_string())?
            );
            Ok(())
        }
        "reconcile" => {
            let (vals, _) = parse_flags(&args[1..], &["--config", "--thread"], &[])?;
            let cfg_path = vals
                .get("--config")
                .ok_or_else(|| "missing required --config <path>".to_string())?;
            let td = vals
                .get("--thread")
                .ok_or_else(|| "missing required --thread <dir>".to_string())?;
            let cfg = SkeinConfig::load_from_path(Path::new(cfg_path))?;
            let rep = reconcile_thread_to_ledger(&cfg, Path::new(td))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&rep).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        "writeoff" => {
            let (vals, _) = parse_flags(&args[1..], &["--config", "--op-id", "--reason"], &[])?;
            let cfg_path = vals
                .get("--config")
                .ok_or_else(|| "missing required --config <path>".to_string())?;
            let op_id = vals
                .get("--op-id")
                .ok_or_else(|| "missing required --op-id <id>".to_string())?;
            let reason = vals
                .get("--reason")
                .ok_or_else(|| "missing required --reason <text>".to_string())?;
            let cfg = SkeinConfig::load_from_path(Path::new(cfg_path))?;
            let ld = cfg
                .budget
                .as_ref()
                .map(|b| b.ledger_dir.as_str())
                .ok_or_else(|| "no budget.ledger_dir configured".to_string())?;
            ledger::audit_writeoff(Path::new(ld), op_id, reason, cfg.authority.allow_reconcile)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "status": "written_off_liability_retained",
                    "op_id": op_id,
                    "reason": reason,
                }))
                .map_err(|e| e.to_string())?
            );
            Ok(())
        }
        other => Err(format!("unknown ledger subcommand: {other}")),
    }
}
