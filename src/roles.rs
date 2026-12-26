//! `skein role`: which roles there are, what one of them can do before anybody uses it, and a way to
//! write one.

use crate::ask::{home, Fail};
use crate::setup::{find_files, first_trouble, private_folder};
use crate::voice::{self, note, one_line, say};
use crate::Given;
use serde_json::{json, Value};
use skein::config::SkeinConfig;
use skein::role::{self, check_name, reach, short, From, Role, PLAIN};
use skein::terms::Route;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn roles(g: &Given) -> Result<i32, Fail> {
    let config = home()?.join(".config/skein");
    let here = std::env::current_dir().map_err(|e| format!("this folder: {e}"))?;
    if let (Some(name), true) = (g.operands.first(), g.has("-e")) {
        return edit(&config, name, g.value("-r"), &here);
    }
    if g.has("-e") || g.value("-r").is_some() {
        return Err(Fail::from("-e takes the name of the role to write, and -r goes with it").hint("skein role -h"));
    }
    if let Some(name) = g.operands.first() {
        let role = role::open(&config, name, &here).map_err(|e| Fail::from(e).hint("skein role"))?;
        let rows = facts(&config, name, &role, &here);
        if g.has("-j") {
            let told = role.system_prompt.as_deref().unwrap_or("");
            let facts: Vec<Value> = rows.iter().map(|(what, is)| json!([what, is])).collect();
            let first = role.files.first().filter(|_| role.from != From::Skein);
            let page = json!({"skein_role": 1, "name": name, "facts": facts, "told": told, "file": first});
            return say(&format!("{page}\n")).map(|()| 0).map_err(Fail::from);
        }
        for (what, is) in rows {
            say(&format!("{what:9}{}\n", one_line(&is)))?;
        }
        let told = role.system_prompt.map_or("nothing before your words".into(), |t| voice::clean(&t));
        return say(&format!("{:9}{}\n", "told", told.replace('\n', "\n         "))).map(|()| 0).map_err(Fail::from);
    }
    let all: Vec<_> = role::all(&config, &here).into_iter().map(|n| (role::open(&config, &n, &here), n)).collect();
    if g.has("-j") {
        let one = |(role, name): &(Result<Role, String>, String)| {
            let ok = role.as_ref().ok();
            json!({"name": one_line(name), "about": ok.map(|r| one_line(&r.line(&config, &here))), "trouble": role.as_ref().err().map(|e| one_line(e)),
                "project": ok.is_some_and(|r| r.from == From::Project)})
        };
        let rows: Vec<Value> = all.iter().map(one).collect();
        return say(&format!("{}\n", json!({"skein_role": 1, "roles": rows}))).map(|()| 0).map_err(Fail::from);
    }
    let wide = all.iter().map(|(_, name)| name.len()).max().unwrap_or(0);
    for (role, name) in &all {
        let what = role.as_ref().map_or_else(|e| format!("cannot be used: {e}"), |r| r.line(&config, &here));
        say(&format!("{:wide$}  {}\n", one_line(name), one_line(&what)))?;
    }
    Ok(0)
}

/// What holds for a thread in this role that begins here: as it would be, and not as the file says.
fn facts(config: &Path, name: &str, role: &Role, here: &Path) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    out.extend(role.about.clone().map(|a| ("for", a)));
    let files = role.files.iter().map(|f| short(f)).collect::<Vec<_>>().join(", ");
    out.push(("from", [role.origin(), files].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ")));
    let mut known: Option<SkeinConfig> = None;
    let mut spends = false;
    let mut routes = Vec::new();
    for route in &role.routes {
        let read = role::settings(config, name, Some(route), here);
        let read = read.and_then(|(c, _)| find_files(&c).map(|()| c));
        let words = match read {
            Ok(cfg) => {
                spends |= cfg.spends_money();
                let words = voice::route(&Route::of(route.clone(), &cfg.route));
                // The line where it stops is known only where money is spent.
                if known.as_ref().is_none_or(|k| k.stop.is_none()) {
                    known = Some(cfg);
                }
                words
            }
            Err(e) => format!("cannot be used: {}", first_trouble(&config.join("routes"), route, e)),
        };
        let first = if routes.is_empty() { " · the default" } else { "" };
        routes.push(("model", format!("{route}: {words}{first}")));
    }
    let Some(cfg) = known else {
        out.push(("files", role.reach()));
        out.extend(routes);
        return out;
    };
    match &cfg.view {
        Some(v) => {
            out.push((
                "files",
                reach(
                    &v.read.iter().map(|f| short(Path::new(f))).collect::<Vec<_>>(),
                    &v.write.iter().map(|f| short(Path::new(f))).collect::<Vec<_>>(),
                ),
            ));
            let stuck = role.stuck(config, here).map_or(String::new(), |why| format!("not here: {why}; else "));
            out.push(("commands", format!("{stuck}without a network, {} s each at most", v.timeout_seconds)));
        }
        None => out.push(("files", "sees no files and runs no commands".into())),
    }
    out.extend(routes);
    if let Some(effort) = &role.effort {
        out.push(("effort", format!("{effort}, where the model takes it")));
    }
    let limits = cfg.limits.clone().unwrap_or_default();
    let mut turn = format!("ends after {} requests", limits.max_requests);
    if cfg.view.is_some() {
        turn += &format!(", {} commands", limits.max_tool_calls);
    }
    out.push(("a turn", format!("{turn} or {} minutes", limits.max_wall_seconds.div_ceil(60))));
    if cfg.view.is_some() {
        // For the first model. With another one, it can be sent as well.
        let of_first = role::settings(config, name, None, here).map(|(c, _)| c.helpers).unwrap_or_default();
        let on = of_first.iter().map(|o| o.route.as_str()).collect::<Vec<_>>().join(", ");
        out.push((
            "helpers",
            match on.is_empty() || limits.max_helper_requests == 0 {
                true => "none".into(),
                false => format!("on {on}, {} requests a turn for all together", limits.max_helper_requests),
            },
        ));
        out.push((
            "the web",
            match cfg.web {
                true => "helpers may read public pages: those you wrote the address of, and links from there. Such a one sees none of your files".into(),
                false => "not reached".into(),
            },
        ));
        out.push((
            "search",
            match &cfg.search {
                Some(s) => format!(
                    "helpers may search with {}, {} a turn for all together. What they write goes there, made of your words \
                     and of what is public; it {}. The price is ${} each by your settings of {}, and it reports none",
                    s.who(),
                    skein::spend::searches(limits.max_searches),
                    s.keeps(),
                    s.price_usd,
                    s.checked_on
                ),
                None => "none".into(),
            },
        ));
    }
    if spends || cfg.search.is_some() {
        let stop = cfg.stop.as_ref().map_or(("1.00", "5.00"), |s| (&s.warn_usd, &s.stop_usd));
        out.push(("money", format!("a thread warns at ${} and stops at ${}, by estimate", stop.0, stop.1)));
    }
    out
}

/// What a new one begins as.
const BLANK: &str = "# What it is for, in a few words\n\nWhat the model is told.\n";

/// Hand a role of his to his editor. One that is not his yet is written from the one there is by that
/// name, or from nothing.
fn edit(config: &Path, name: &str, like: Option<&str>, here: &Path) -> Result<i32, Fail> {
    check_name("role", name)?;
    let folder = config.join("roles");
    let [json, md] = ["json", "md"].map(|end| folder.join(format!("{name}.{end}")));
    if json.exists() || md.exists() {
        if let Some(like) = like {
            return Err(format!(
                "role {name} is there already; what it is like stands in {}: \"like\": {like:?}",
                short(&json)
            )
            .into());
        }
        open(if md.exists() { &md } else { &json })?;
        return check(config, name, here);
    }
    if !folder.join(format!("{PLAIN}.json")).exists() {
        return Err(Fail::from("there are no roles yet that another could be like").hint("skein config"));
    }
    let like = like.unwrap_or(PLAIN);
    if !folder.join(format!("{like}.json")).exists() {
        return Err(Fail::from(format!("you have no role {like:?} that it could be like")).hint("skein role"));
    }
    private_folder(&folder)?;
    let begin = role::words(config, name, here).unwrap_or(BLANK.into());
    write(&md, &begin)?;
    let reach = format!("{{\n  \"like\": {}\n}}\n", json!(like));
    let made = if like == PLAIN { None } else { Some(&json) };
    if let Some(json) = made {
        write(json, &reach)?;
    }
    let opened = open(&md);
    // Nobody wants a role that says what the blank one says.
    let as_made = |file: &Path, was: &str| fs::read_to_string(file).is_ok_and(|now| now == was);
    let untouched = as_made(&md, &begin) && made.is_none_or(|json| as_made(json, &reach));
    if untouched && (opened.is_err() || begin == BLANK || made.is_none()) {
        for file in [Some(&md), made].into_iter().flatten() {
            let _ = fs::remove_file(file);
        }
        opened?;
        note("nothing was changed, so there is no new role. An editor that returns at once has to be told to wait, as in EDITOR='code --wait'");
        return Ok(1);
    }
    // What he wrote stays, however his editor ended.
    opened?;
    check(config, name, here)
}

fn write(file: &PathBuf, text: &str) -> Result<(), Fail> {
    let made = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file);
    made.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", short(file)).into())
}

/// As git finds it. The words can hold options, so a shell reads them.
fn open(file: &Path) -> Result<(), Fail> {
    let set = |v| std::env::var(v).ok().filter(|e| !e.trim().is_empty());
    let editor = set("VISUAL").or_else(|| set("EDITOR")).unwrap_or_else(|| "vi".into());
    let done = Command::new("/bin/sh").args(["-c", &format!("{editor} \"$1\""), "sh"]).arg(file).status();
    match done {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("the editor {editor:?} did not end well").into()),
    }
}

/// What he wrote stays, but he hears at once if it cannot be used.
fn check(config: &Path, name: &str, here: &Path) -> Result<i32, Fail> {
    let role = role::open(config, name, here)?;
    role::settings(config, name, None, here)?;
    say(&format!("{name}  {}\n", one_line(&role.line(config, here)))).map(|()| 0).map_err(Fail::from)
}
