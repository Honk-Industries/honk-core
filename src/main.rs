//! The `skein` command.
//!
//! Strict manual argument parser (zero clap/proc-macro bloat): fails closed on unknown,
//! duplicate, or conflicting flags.
//!
//! Subcommands:
//!   skein ask, skein fork: see `ask.rs`
//!   skein, skein desk, open, watch, stop: see `desk.rs`
//!   skein export --thread <dir>
//!   skein recover --thread <dir>

mod ask;
mod desk;
mod voice;

use skein::journal;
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

fn thread_arg(args: &[String]) -> Result<String, String> {
    let (mut vals, _) = parse_flags(args, &["--thread"], &[])?;
    vals.remove("--thread").ok_or_else(|| "missing required --thread <dir>".to_string())
}

fn print_json(v: &serde_json::Value) -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    Ok(())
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
