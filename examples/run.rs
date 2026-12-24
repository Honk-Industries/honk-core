//! The engine without its command, for the tests: one run from one settings file, killed or stopped
//! between any two steps on request. Not a part of Skein; it is never installed.
//!
//!   run --config FILE [--prompt TEXT | --resend] [--thread DIR | --no-store] [--op-id ID]
//!       [--crash-step STEP] [--cancel-at STEP]

use skein::config::SkeinConfig;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go};
use skein::interrupt::install_signal_handlers;
use std::path::{Path, PathBuf};

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str);
    let prompt = value("--prompt");
    let go = match (prompt, args.iter().any(|a| a == "--resend")) {
        (Some(text), _) => Go::Say(text),
        (None, true) => Go::Resend,
        (None, false) => Go::Continue,
    };
    let cfg = SkeinConfig::load_from_path(Path::new(value("--config").ok_or("no --config")?))?;
    if cfg.tools_enabled() {
        install_signal_handlers();
    }
    let thread = value("--thread").map(Path::new);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let anchors =
        thread.map(|_| home.map(|h| h.join(".local/state/skein/anchors")).ok_or("HOME is not set")).transpose()?;
    let op = value("--op-id").map_or_else(|| format!("op-{}", std::process::id()), str::to_string);
    let crash = CrashStep::parse(value("--crash-step").unwrap_or("none"))?;
    let cancel = CancelBoundary::parse(value("--cancel-at").unwrap_or("none"))?;
    let extras = Extras { anchors: anchors.as_deref(), ..Extras::default() };
    let outcome = execute(&cfg, &op, go, thread, crash, cancel, extras)?;
    println!("{}", serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?);
    Ok(())
}
