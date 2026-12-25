//! `skein config` and `skein login`: what is needed before the first question.

use crate::ask::{home, Fail};
use crate::voice::{one_line, say};
use crate::Given;
use serde_json::{json, Value};
use skein::claude_code;
use skein::config::{Billing, SkeinConfig};
use skein::credential::save_key;
use skein::role;
use std::fs;
use std::io::{IsTerminal, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Claude Code as it is installed. Its link and not where that leads, which changes with each update.
fn installed_claude() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = home().ok().map(|h| h.join(".local/bin"));
    std::env::split_paths(&path).chain(usual).map(|dir| dir.join("claude")).find(|p| p.is_absolute() && p.is_file())
}

/// The names of the roles or routes there are.
fn names(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let json = files.filter(|p| p.extension().is_some_and(|e| e == "json"));
    let mut names: Vec<String> = json.filter_map(|p| Some(p.file_stem()?.to_str()?.to_string())).collect();
    names.sort();
    names
}

/// Never replaces a file.
fn write_new(config: &Path, file: &str, content: &Value) -> Result<(), Fail> {
    let bad = |e: std::io::Error| Fail::from(format!("{file}: {e}"));
    let text = serde_json::to_string_pretty(content).map_err(|e| e.to_string())?;
    let opened = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(config.join(file));
    match opened {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        opened => writeln!(opened.map_err(bad)?, "{text}").map_err(bad)?,
    }
    say(&format!("new: {}\n", config.join(file).display())).map_err(Fail::from)
}

/// Only he can look into it.
fn private_folder(folder: &Path) -> Result<(), Fail> {
    let made = fs::DirBuilder::new().recursive(true).mode(0o700).create(folder);
    made.map_err(|e| format!("create {}: {e}", folder.display()).into())
}

/// A file that the route names has to be there.
fn find_files(cfg: &SkeinConfig) -> Result<(), String> {
    let gone = |file: &&String| !Path::new(file).is_file();
    if let Some(program) = cfg.route.claude_code.as_ref().filter(gone) {
        return Err(format!("Claude Code is not at {program}"));
    }
    if cfg.route.claude_code.is_some() {
        claude_code::refuse_if_shut()?;
    }
    match cfg.route.credential_file.as_ref().filter(gone) {
        Some(_) if cfg.route.billing == Billing::Subscription => Err("sign in with: skein login chatgpt".to_string()),
        Some(file) => Err(format!("the key's file is missing: {file}")),
        None => Ok(()),
    }
}

const DATE: &str = "YYYY-MM-DD, the day you saw that extra usage or credits are off";

/// Write the files that are missing, and say for each route whether it can be used.
pub fn config(_: &Given) -> Result<i32, Fail> {
    let config = home()?.join(".config/skein");
    let (roles, routes) = (config.join("roles"), config.join("routes"));
    for folder in [&roles, &routes] {
        private_folder(folder)?;
    }
    let text = |name: &String| fs::read_to_string(routes.join(format!("{name}.json"))).unwrap_or_default();
    let mut claude = names(&routes).into_iter().find(|r| text(r).contains("\"claude_code\""));
    let first = names(&roles).is_empty();
    if let Some(program) = installed_claude().filter(|_| claude.is_none()) {
        let route = json!({"base_url": claude_code::BASE_URL, "model": "claude-sonnet-5-6", "billing": "subscription",
            "claude_code": program, "efforts": claude_code::EFFORTS, "context_tokens": 1_000_000,
            "timeout_seconds": 600, "credits_blocked_on": DATE});
        write_new(&config, "routes/claude.json", &route)?;
        claude = Some("claude".to_string());
    }
    if first {
        let route = json!({"base_url": "https://api.openai.com/v1", "model": "gpt-6-luna", "billing": "subscription",
            "stream": true, "credential_file": config.join("chatgpt.json"), "credits_blocked_on": DATE});
        write_new(&config, "routes/luna.json", &route)?;
        let routes: Vec<String> = claude.into_iter().chain(["luna".to_string()]).collect();
        let role = json!({"routes": routes, "view": {"read": ["."]},
            "system_prompt": "Answer from the files, and name the file and line for each claim.",
            "limits": {"max_requests": 20, "max_tool_calls": 40, "max_wall_seconds": 600}});
        write_new(&config, "roles/look.json", &role)?;
    }

    let mut named = Vec::new();
    let mut usable = false;
    for role in names(&roles) {
        let its = match role::routes(&config, &role) {
            Ok(routes) => routes,
            Err(e) => {
                say(&format!("{role}: cannot be used: {}\n", one_line(&e)))?;
                continue;
            }
        };
        for route in its {
            let settings = role::settings(&config, &role, Some(&route), Path::new("/"));
            let trouble = settings.and_then(|(cfg, _)| find_files(&cfg)).err();
            usable |= trouble.is_none();
            let state = trouble.map_or("ready".to_string(), |e| format!("cannot be used: {}", one_line(&e)));
            say(&format!("{role} with {route}: {state}\n"))?;
            named.push(route);
        }
    }
    for route in names(&routes).iter().filter(|r| !named.contains(r)) {
        say(&format!("{route}: no role names it; add it to \"routes\" in {}\n", roles.join("look.json").display()))?;
    }
    Ok(if usable { 0 } else { 1 })
}

/// A key as he types or pastes it, which the terminal does not show, or from a pipe.
fn read_secret(prompt: &str) -> Result<String, Fail> {
    let mut line = String::new();
    if !std::io::stdin().is_terminal() {
        std::io::stdin().read_line(&mut line).map_err(|e| format!("standard input: {e}"))?;
        return Ok(line.trim().to_string());
    }
    extern "C" {
        fn readpassphrase(
            prompt: *const libc::c_char,
            buf: *mut libc::c_char,
            len: usize,
            flags: libc::c_int,
        ) -> *mut libc::c_char;
    }
    let prompt = std::ffi::CString::new(prompt).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1024];
    if unsafe { readpassphrase(prompt.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0) }.is_null() {
        return Err(format!("read the key: {}", std::io::Error::last_os_error()).into());
    }
    let text = std::ffi::CStr::from_bytes_until_nul(&buf).map_err(|e| e.to_string())?;
    Ok(text.to_str().map_err(|_| "this is no key")?.trim().to_string())
}

/// Save a key, or hand the terminal to the program that signs in, of which Skein sees nothing.
pub fn login(g: &Given) -> Result<i32, Fail> {
    let mut program = match g.operands[0].as_str() {
        "claude" => {
            let mut c =
                Command::new(installed_claude().ok_or("Claude Code is not installed; see claude.com/claude-code")?);
            c.args(["auth", "login", "--claudeai"]);
            c
        }
        "chatgpt" => {
            let own = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| e.to_string())?;
            let beside = own.with_file_name("skein-login");
            if !beside.is_file() {
                return Err(format!("login/skein-login is not installed as {}", beside.display()).into());
            }
            Command::new(beside)
        }
        "openrouter" => {
            let folder = home()?.join(".config/skein");
            private_folder(&folder)?;
            let file = folder.join("openrouter.key");
            let file = file.to_str().ok_or("the home folder's path is not plain text")?;
            save_key(file, &read_secret("OpenRouter key, from openrouter.ai/settings/keys: ")?)?;
            say(&format!("saved; a route uses it with \"credential_file\": \"{file}\"\n"))?;
            return Ok(0);
        }
        other => return Err(format!("{other:?} is not claude, chatgpt or openrouter").into()),
    };
    let done = program.status().map_err(|e| format!("start the sign-in: {e}"))?;
    Ok(if done.success() { 0 } else { 1 })
}
