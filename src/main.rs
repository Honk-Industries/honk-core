//! Minimal native `honk` CLI (Phase 1 Milestone 1B — Layer 1-2).
//!
//! Strict manual argument parser (zero clap/proc-macro bloat): fails closed on unknown,
//! duplicate, or conflicting flags.
//!
//! Subcommands:
//!   honk run --config <path> --prompt <text> [--op-id <id>] [--thread <dir> | --no-store] [--crash-step <step>]
//!   honk inspect --thread <dir>
//!   honk recover --thread <dir> [--ledger <dir>]
//!   honk ledger status --ledger <dir> [--cap-usd <dec>]
//!   honk ledger reconcile --config <path> --thread <dir>
//!   honk ledger writeoff --config <path> --op-id <id> --reason <text>

use honk::config::HonkConfig;
use honk::engine::{execute_run, reconcile_thread_to_ledger, CrashStep};
use honk::ledger;
use honk::money::PicoUsd;
use honk::sandbox::run_confined_read_worker;
use honk::store::{self, ThreadInspectOutcome, ThreadRecoveryOutcome};
use honk::tool_loop::{execute_tool_run, install_signal_handlers, CancelBoundary};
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
    if args.len() < 2 {
        eprintln!("Usage: honk <run|inspect|recover|ledger> [options]");
        std::process::exit(2);
    }
    let res = match args[1].as_str() {
        "run" => cmd_run(&args[2..]),
        "inspect" => cmd_inspect(&args[2..]),
        "recover" => cmd_recover(&args[2..]),
        "ledger" => cmd_ledger(&args[2..]),
        "__confined-read" => cmd_confined_read(&args[2..]),
        other => Err(format!("unknown subcommand: {other}")),
    };
    if let Err(e) = res {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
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
        &["--no-store"],
    )?;
    if bools.contains("--no-store") && vals.contains_key("--thread") {
        return Err("conflicting flags: --no-store cannot be combined with --thread".to_string());
    }
    let cfg_path = vals
        .get("--config")
        .ok_or_else(|| "missing required --config <path>".to_string())?;
    let prompt = vals
        .get("--prompt")
        .ok_or_else(|| "missing required --prompt <text>".to_string())?;
    let op_id = vals.get("--op-id").cloned().unwrap_or_else(default_op_id);
    let crash_step = match vals.get("--crash-step") {
        Some(s) => CrashStep::parse(s)?,
        None => CrashStep::None,
    };
    let cancel_boundary = match vals.get("--cancel-at") {
        Some(s) => CancelBoundary::parse(s)?,
        None => CancelBoundary::None,
    };
    let thread_dir = if bools.contains("--no-store") {
        None
    } else {
        vals.get("--thread").map(Path::new)
    };

    let cfg = HonkConfig::load_from_path(Path::new(cfg_path))?;
    let outcome = if cfg.read_tool_enabled() {
        install_signal_handlers();
        execute_tool_run(&cfg, &op_id, prompt, thread_dir, crash_step, cancel_boundary)?
    } else {
        if cancel_boundary != CancelBoundary::None {
            return Err(
                "invalid_flag: --cancel-at is only valid when tools are enabled".to_string(),
            );
        }
        execute_run(&cfg, &op_id, prompt, thread_dir, crash_step)?
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    let (vals, _) = parse_flags(args, &["--thread"], &[])?;
    let td = vals
        .get("--thread")
        .ok_or_else(|| "missing required --thread <dir>".to_string())?;
    match store::inspect_readonly(Path::new(td)) {
        ThreadInspectOutcome::Clean {
            events,
            unresolved_intents,
        } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "status": "clean",
                    "event_count": events.len(),
                    "unresolved_intents": unresolved_intents,
                }))
                .map_err(|e| e.to_string())?
            );
            Ok(())
        }
        ThreadInspectOutcome::RefusedTruncatedTail {
            valid_prefix_count,
            truncated_offset,
            detail,
        } => Err(format!(
            "refused_truncated_tail (valid={valid_prefix_count}, offset={truncated_offset}): {detail}"
        )),
        ThreadInspectOutcome::RefusedCorruption { detail } => {
            Err(format!("refused_corruption: {detail}"))
        }
        ThreadInspectOutcome::RefusedDanglingBlob {
            seq,
            sha256,
            detail,
        } => Err(format!(
            "refused_dangling_blob (seq={seq}, sha={sha256}): {detail}"
        )),
    }
}

fn cmd_recover(args: &[String]) -> Result<(), String> {
    let (vals, _) = parse_flags(args, &["--thread", "--ledger"], &[])?;
    if !vals.contains_key("--thread") && !vals.contains_key("--ledger") {
        return Err("recover requires --thread <dir> and/or --ledger <dir>".to_string());
    }
    let mut thread_status = serde_json::Value::Null;
    if let Some(td) = vals.get("--thread") {
        match store::recover_writer(Path::new(td))? {
            ThreadRecoveryOutcome::Clean {
                events,
                unresolved_intents,
            } => {
                thread_status = json!({
                    "status": "clean",
                    "event_count": events.len(),
                    "unresolved_intents": unresolved_intents,
                });
            }
            ThreadRecoveryOutcome::RepairedTrailingTruncate {
                events,
                unresolved_intents,
                truncated_bytes,
            } => {
                thread_status = json!({
                    "status": "repaired_trailing_truncate",
                    "event_count": events.len(),
                    "unresolved_intents": unresolved_intents,
                    "truncated_bytes": truncated_bytes,
                });
            }
            ThreadRecoveryOutcome::RefusedInteriorCorruption { detail } => {
                return Err(format!("refused_interior_corruption: {detail}"));
            }
            ThreadRecoveryOutcome::RefusedDanglingBlob { detail } => {
                return Err(format!("refused_dangling_blob: {detail}"));
            }
        }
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
        return Err("Usage: honk ledger <status|reconcile|writeoff> [options]".to_string());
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
            let cfg = HonkConfig::load_from_path(Path::new(cfg_path))?;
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
            let cfg = HonkConfig::load_from_path(Path::new(cfg_path))?;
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
