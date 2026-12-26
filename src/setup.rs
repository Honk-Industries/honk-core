//! `skein config` and `skein login`: what is needed before the first question.

use crate::add::{change, today, with_value};
use crate::ask::{home, Fail};
use crate::desk::is_for_a_person;
use crate::voice::{one_line, say};
use crate::Given;
use serde_json::{json, Value};
use skein::claude_code;
use skein::config::{day, Billing, SkeinConfig};
use skein::credential::save_key;
use skein::exec;
use skein::models::ON_PLANS;
use skein::role::{self, short};
use std::fs;
use std::io::{BufRead, IsTerminal, Write};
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
pub fn names(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let json = files.filter(|p| p.extension().is_some_and(|e| e == "json"));
    let mut names: Vec<String> = json.filter_map(|p| Some(p.file_stem()?.to_str()?.to_string())).collect();
    names.sort();
    names
}

/// Never replaces a file.
pub fn write_new(config: &Path, file: &str, content: &Value) -> Result<(), Fail> {
    let bad = |e: std::io::Error| Fail::from(format!("{file}: {e}"));
    let text = serde_json::to_string_pretty(content).map_err(|e| e.to_string())?;
    let opened = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(config.join(file));
    match opened {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        opened => writeln!(opened.map_err(bad)?, "{text}").map_err(bad)?,
    }
    say(&format!("new: {}\n", short(&config.join(file)))).map_err(Fail::from)
}

/// Only he can look into it.
pub fn private_folder(folder: &Path) -> Result<(), Fail> {
    let made = fs::DirBuilder::new().recursive(true).mode(0o700).create(folder);
    made.map_err(|e| format!("create {}: {e}", folder.display()).into())
}

/// A file that the route names has to be there.
pub fn find_files(cfg: &SkeinConfig) -> Result<(), String> {
    let gone = |file: &&String| !Path::new(file).is_file();
    if let Some(program) = cfg.route.claude_code.as_ref().filter(gone) {
        return Err(format!("Claude Code is not at {program}"));
    }
    if cfg.route.claude_code.is_some() {
        claude_code::refuse_if_shut()?;
    }
    match cfg.route.credential_file.as_ref().filter(gone) {
        Some(_) if cfg.route.billing == Billing::Subscription => Err(SIGN_IN.to_string()),
        Some(file) if file.ends_with("/.config/skein/openrouter.key") => {
            Err("save the key with: skein login openrouter".to_string())
        }
        Some(file) => Err(format!("the key's file is missing: {file}")),
        None => Ok(()),
    }
}

const SIGN_IN: &str = "sign in with: skein login chatgpt";
const DATE: &str = "YYYY-MM-DD, the day you saw that extra usage or credits are off";

pub fn read_route(routes: &Path, name: &str) -> Value {
    let text = fs::read_to_string(routes.join(format!("{name}.json"))).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

/// Whether the file is there that a ChatGPT plan is used with. For any other route: yes.
fn signed_in(route: &Value) -> bool {
    let file = route["credential_file"].as_str().filter(|_| route["billing"] == "subscription");
    file.is_none_or(|f| Path::new(f).is_file())
}

/// Why a route cannot be used, for where its name stands beside it. Whoever has not signed in is
/// told that first.
pub fn first_trouble(routes: &Path, route: &str, why: String) -> String {
    if signed_in(&read_route(routes, route)) {
        why.strip_prefix(&format!("route {route:?}: ")).unwrap_or(&why).to_string()
    } else {
        SIGN_IN.into()
    }
}

/// Only a plain yes is one, and only to a question he has seen: what was typed before it is thrown
/// away. Without a terminal nobody is asked.
fn agrees(question: &str) -> Result<bool, Fail> {
    if !is_for_a_person() {
        return Ok(false);
    }
    unsafe { libc::tcflush(0, libc::TCIFLUSH) };
    say(&format!("{question} [y/N] "))?;
    let mut line = Vec::new();
    std::io::stdin().lock().read_until(b'\n', &mut line).map_err(|e| format!("standard input: {e}"))?;
    Ok(matches!(line.to_ascii_lowercase().as_slice(), b"y\n" | b"yes\n"))
}

/// The sign-in a route on a plan goes through. Two routes with the same one are on the same plan.
fn sign_in(route: &Value) -> Option<&str> {
    let on_a_plan = route["billing"] == "subscription";
    route["claude_code"].as_str().or(route["credential_file"].as_str()).filter(|_| on_a_plan)
}

/// The everyday one of each plan comes first, and what is not on a plan last.
fn place(route: &Value) -> usize {
    ON_PLANS.iter().position(|m| route["model"] == m.1).unwrap_or(ON_PLANS.len())
}

/// A route to a model of a plan: as the one he has on that plan if `like_his`, or as a new one begins.
pub fn plan_route(config: &Path, model: &str, context: u64, like_his: bool) -> Result<Value, Fail> {
    let (routes, is_claude) = (config.join("routes"), model.starts_with("claude-"));
    let mut his: Vec<Value> = names(&routes).iter().map(|r| read_route(&routes, r)).collect();
    his.retain(|r| like_his && sign_in(r).is_some() && r["claude_code"].is_string() == is_claude);
    his.sort_by_key(|r| r["credits_blocked_on"].as_str().and_then(day).is_none());
    let mut route = match his.into_iter().next() {
        Some(mut route) => {
            route["model"] = json!(model);
            if let Some(all) = route.as_object_mut() {
                ["reasoning_effort", "expected_response_model", "price"].iter().for_each(|n| drop(all.remove(*n)));
            }
            route
        }
        None if is_claude => {
            let program = installed_claude().ok_or("Claude Code is not installed; see claude.com/claude-code")?;
            json!({"base_url": claude_code::BASE_URL, "model": model, "billing": "subscription",
                "claude_code": program, "timeout_seconds": 600, "credits_blocked_on": DATE})
        }
        None => json!({"base_url": "https://api.openai.com/v1", "model": model, "billing": "subscription",
            "stream": true, "credential_file": config.join("chatgpt.json"), "credits_blocked_on": DATE}),
    };
    route["efforts"] = json!(claude_code::EFFORTS);
    route["context_tokens"] = json!(context);
    Ok(route)
}

/// What only he can know: that his plan cannot go on at a price. He is asked once for a plan, and
/// his yes puts today into the files of its routes that have no day.
fn confirm_no_extra_cost(routes: &Path) -> Result<(), Fail> {
    let mut asked: Vec<(String, Vec<String>)> = Vec::new();
    let mut all = names(routes);
    all.sort_by_key(|r| place(&read_route(routes, r)));
    for name in all {
        let route = read_route(routes, &name);
        // First he signs in.
        if route["credits_blocked_on"].as_str().and_then(day).is_some() || !signed_in(&route) {
            continue;
        }
        let Some(plan) = sign_in(&route) else { continue };
        match asked.iter_mut().find(|(p, _)| p == plan) {
            Some((_, its)) => its.push(name),
            None => asked.push((plan.to_string(), vec![name])),
        }
    }
    for (_, its) in asked {
        let file = |name: &String| routes.join(format!("{name}.json"));
        let read = |name: &String| {
            fs::read_to_string(file(name)).map_err(|e| Fail::from(format!("{}: {e}", short(&file(name)))))
        };
        let before = its.iter().map(read).collect::<Result<Vec<_>, _>>()?;
        let question = if read_route(routes, &its[0])["claude_code"].is_string() {
            "Skein uses a Claude plan only while extra usage is off, so that it can cost nothing more.\n\
             Please look: https://claude.ai/settings/usage\n\
             Is extra usage off?"
        } else {
            "Skein uses a ChatGPT plan only if it can cost nothing more.\n\
             Please look: https://chatgpt.com/settings/usage\n\
             \x20 1. Apps may not use credits.\n\
             \x20 2. This app's limit is below 100%.\n\
             \x20 3. Automatic credit purchases are off.\n\
             Are all three so?"
        };
        let all = its.join(", ");
        if !agrees(&format!("\n{all}: {question}"))? {
            say(&format!(
                "Then {all} {} unused. skein config asks again.\n",
                if its.len() > 1 { "stay" } else { "stays" }
            ))?;
            continue;
        }
        for (name, text) in its.iter().zip(before) {
            let new = with_value(&text, "credits_blocked_on", &json!(today()));
            if let Err(e) = change(&file(name), &text, new, "write the day into credits_blocked_on") {
                eprintln!("{e}");
            }
        }
    }
    Ok(())
}

/// Before the application opens for the first time. He can also just look around, and nothing that
/// goes wrong here keeps him from it.
pub fn begin(g: &Given) -> Result<(), Fail> {
    if !names(&home()?.join(".config/skein/roles")).is_empty() {
        return Ok(());
    }
    say("Skein has no settings yet. They are a few small files in ~/.config/skein.\n")?;
    if agrees("Shall it write them now? Nothing is sent to anyone.")? {
        if let Err(e) = config(g) {
            eprintln!("{e}");
        }
    }
    say("\n").map_err(Fail::from)
}

/// Whether a role is there that may change files.
pub fn may_change(config: &Path) -> bool {
    let roles = config.join("roles");
    let role = |name: &String| -> Value {
        let text = fs::read_to_string(roles.join(format!("{name}.json"))).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    };
    names(&roles).iter().any(|r| role(r)["view"]["write"].as_array().is_some_and(|w| !w.is_empty()))
}

/// Write the files that are missing, ask what only he can know, and say for each route whether it
/// can be used.
pub fn config(_: &Given) -> Result<i32, Fail> {
    let config = home()?.join(".config/skein");
    let (roles, routes) = (config.join("roles"), config.join("routes"));
    for folder in [&roles, &routes] {
        private_folder(folder)?;
    }
    let text = |name: &String| fs::read_to_string(routes.join(format!("{name}.json"))).unwrap_or_default();
    let first = names(&roles).is_empty();
    let chatgpt = config.join("chatgpt.json");
    // All the models of a plan that no route of his is on yet.
    for (is_claude, sign, wanted) in [
        (true, "\"claude_code\"", installed_claude().is_some() && exec::POSSIBLE),
        (false, "chatgpt.json", first || chatgpt.is_file()),
    ] {
        if wanted && !names(&routes).iter().any(|r| text(r).contains(sign)) {
            for (name, model, context, _) in ON_PLANS.iter().filter(|m| m.1.starts_with("claude-") == is_claude) {
                write_new(&config, &format!("routes/{name}.json"), &plan_route(&config, model, *context, false)?)?;
            }
        }
    }
    let key = config.join("openrouter.key");
    let through = || names(&routes).into_iter().find(|r| text(r).contains("openrouter.ai"));
    if key.is_file() && through().is_none() {
        // One provider by name, and nobody else instead. The price is shown, with its day.
        let route = json!({"base_url": "https://openrouter.ai/api/v1", "model": "anthropic/claude-sonnet-5.6",
            "billing": "metered", "stream": true, "provider_only": ["anthropic"], "expected_response_provider": "Anthropic",
            "credential_file": key, "efforts": claude_code::EFFORTS, "context_tokens": 1_000_000, "prompt_cache": true,
            "timeout_seconds": 600, "price": {"input_usd": "2.00", "cached_input_usd": "0.10", "cache_write_usd": "2.50",
            "output_usd": "10.00", "checked_on": "2026-12-25"},
            "request": {"provider": {"data_collection": "deny"}}});
        write_new(&config, "routes/openrouter.json", &route)?;
        if through().is_none() {
            say("no route uses the OpenRouter key: routes/openrouter.json is there already, for something else\n")?;
        }
    }
    if first {
        // A plan comes first. What is paid by use does so only if there is no sign-in to a plan.
        let on = |is_claude: bool| {
            let mut its: Vec<String> = names(&routes);
            its.retain(|r| {
                let r = read_route(&routes, r);
                sign_in(&r).is_some() && r["claude_code"].is_string() == is_claude
            });
            its.sort_by_key(|r| place(&read_route(&routes, r)));
            its
        };
        let (mut all, plan) = (on(true), on(false));
        let paid = through().filter(|_| key.is_file());
        if chatgpt.is_file() {
            all.extend(plan.into_iter().chain(paid));
        } else {
            all.extend(paid.into_iter().chain(plan));
        }
        let mut role = json!({"routes": all, "view": {"read": ["."]},
            "system_prompt": "Answer from the files, and name the file and line for each claim. If the folder has an AGENTS.md, read it first.",
            "limits": {"max_requests": 20, "max_tool_calls": 40, "max_wall_seconds": 600}});
        if !exec::POSSIBLE {
            say("On this system Skein only talks for now: there is no sandbox yet to run commands in.\n")?;
            role = json!({"routes": role["routes"], "view": null,
                "system_prompt": "You cannot see any files. Go by what is in the question, and say what you would have to see."});
        }
        write_new(&config, "roles/look.json", &role)?;
        let role = json!({"routes": role["routes"], "system_prompt": "Be brief. Say so when you are not sure."});
        write_new(&config, "roles/talk.json", &role)?;
    }

    if exec::POSSIBLE && !may_change(&config) {
        // The only one that may change files. Nothing uses it unless he names it.
        if let Ok(routes) = role::routes(&config, "look", Path::new("/")) {
            // Where tools that build keep their parts, if they do so in his home.
            let mut read = vec![".".to_string()];
            read.extend([".cargo/registry", ".local/share/mise/installs"].iter().filter_map(|f| {
                let folder = home().ok()?.join(f);
                folder.is_dir().then(|| folder.to_str().map(str::to_string))?
            }));
            let role = json!({"routes": routes, "view": {"read": read, "write": ["."], "timeout_seconds": 300},
                "system_prompt": "Do what is asked by changing the files here, and change no more than it needs. If the folder has an AGENTS.md, read it first. Read a file before you change it, and look at the result afterwards. Build and test it if that works without a network. At the end, say what you changed and what you could not check.",
                "limits": {"max_requests": 40, "max_tool_calls": 80, "max_wall_seconds": 1800}});
            write_new(&config, "roles/edit.json", &role)?;
        }
    }

    if is_for_a_person() {
        if let Err(e) = confirm_no_extra_cost(&routes) {
            eprintln!("{e}");
        }
        say("\n")?;
    }
    // The routes with what is to be said of each, and the roles for which it is so.
    let mut found: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut usable = false;
    for role in role::his(&config) {
        let its = match role::routes(&config, &role, Path::new("/")) {
            Ok(routes) => routes,
            Err(e) => {
                say(&format!("{role}: cannot be used: {}\n", one_line(&e)))?;
                continue;
            }
        };
        for route in its {
            let settings = role::settings(&config, &role, Some(&route), Path::new("/"));
            let ready = match &settings {
                Ok((cfg, _)) if cfg.spends_money() => "ready, and paid per request",
                _ => "ready",
            };
            let trouble = settings.and_then(|(cfg, _)| find_files(&cfg)).err();
            usable |= trouble.is_none();
            let trouble = trouble.map(|e| one_line(&first_trouble(&routes, &route, e)).to_string());
            let state = trouble.map_or(ready.to_string(), |e| format!("cannot be used: {e}"));
            match found.iter_mut().find(|f| (&f.0, &f.1) == (&route, &state)) {
                Some(f) => f.2.push(role.clone()),
                None => found.push((route, state, vec![role.clone()])),
            }
        }
    }
    // One line for all that are alike.
    let mut lines: Vec<(String, &str, Vec<&str>)> = Vec::new();
    for (route, state, roles) in &found {
        let roles = roles.join(", ");
        match lines.iter_mut().find(|l| (&l.0, l.1) == (&roles, state)) {
            Some(l) => l.2.push(route),
            None => lines.push((roles, state, vec![route])),
        }
    }
    for (roles, state, routes) in &lines {
        say(&format!("{roles} with {}: {state}\n", routes.join(", ")))?;
    }
    let mut unnamed = names(&routes);
    unnamed.retain(|r| !found.iter().any(|f| f.0 == *r));
    if let Some(one) = unnamed.first() {
        say(&format!("no role may use {} yet; try: skein add -r look {one}\n", unnamed.join(", ")))?;
    }
    for (plan, is_claude) in [("Claude", true), ("ChatGPT", false)] {
        let his: Vec<Value> = names(&routes).iter().map(|r| read_route(&routes, r)).collect();
        let its = his.iter().filter(|r| sign_in(r).is_some() && r["claude_code"].is_string() == is_claude);
        let its: Vec<&Value> = its.collect();
        let more = ON_PLANS.iter().filter(|m| m.1.starts_with("claude-") == is_claude);
        let more: Vec<&str> = more.filter(|m| !its.iter().any(|r| r["model"] == m.1)).map(|m| m.0).collect();
        if let Some(one) = more.first().filter(|_| !its.is_empty()) {
            say(&format!("also on your {plan} plan: {}; try: skein add {one}\n", more.join(", ")))?;
        }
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
    hidden(prompt)
}

/// A line that is typed and not shown. Ctrl-C gives the terminal back as it was.
#[cfg(not(target_os = "linux"))]
fn hidden(prompt: &str) -> Result<String, Fail> {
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

/// The same where the system has nothing for it. Ctrl-C ends the line like Enter, and other signals wait
/// until the echo is back.
#[cfg(target_os = "linux")]
fn hidden(prompt: &str) -> Result<String, Fail> {
    let bad = |e: std::io::Error| Fail::from(format!("read the key: {e}"));
    const CTRL_C: u8 = 3;
    let (mut was, mut blocked): (libc::termios, libc::sigset_t) = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(0, &mut was) } != 0 {
        return Err(bad(std::io::Error::last_os_error()));
    }
    let mut quiet = was;
    quiet.c_lflag &= !(libc::ECHO | libc::ISIG);
    quiet.c_cc[libc::VEOL] = CTRL_C;
    let mut buf = [0u8; 1024];
    let read = unsafe {
        let mut all: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::sigprocmask(libc::SIG_BLOCK, &all, &mut blocked);
        let mut n = libc::tcsetattr(0, libc::TCSAFLUSH, &quiet) as isize;
        if n == 0 {
            eprint!("{prompt}");
            n = libc::read(0, buf.as_mut_ptr().cast(), buf.len());
        }
        let read = if n < 0 { Err(std::io::Error::last_os_error()) } else { Ok(n as usize) };
        libc::tcsetattr(0, libc::TCSAFLUSH, &was);
        eprintln!();
        libc::sigprocmask(libc::SIG_SETMASK, &blocked, std::ptr::null_mut());
        read
    };
    let line = std::str::from_utf8(&buf[..read.map_err(bad)?]).map_err(|_| "this is no key")?.trim();
    match line.bytes().any(|b| b.is_ascii_control()) {
        true => Err("nothing was saved".into()),
        false => Ok(line.to_string()),
    }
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
            say(&format!("saved in {}\n", short(Path::new(file))))?;
            // It writes a route for the key, and says what is ready.
            config(g)?;
            return Ok(0);
        }
        other => return Err(format!("{other:?} is not claude, chatgpt or openrouter").into()),
    };
    let done = program.status().map_err(|e| format!("start the sign-in: {e}"))?;
    if !done.success() {
        return Ok(1);
    }
    // What is still missing comes next, while he is at it.
    if is_for_a_person() {
        config(g)?;
    }
    Ok(0)
}
