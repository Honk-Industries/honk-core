//! Roles and routes: two small files the operator writes.
//!
//! `roles/look.json` says what the model is told, what commands may read, how far a run may go and
//! which routes may see any of it. `routes/luna.json` is one pinned way to reach one model.
//! Whatever a command can read, the route may see, so a role only works with the routes it names.

use crate::config::{
    validate_no_duplicate_json_keys, AuthorityConfig, Billing, Offer, RouteConfig, RunLimitsConfig, SkeinConfig,
    StopConfig, ViewConfig,
};
use crate::models::on_plan;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFile {
    /// Names of the routes this role may use. The first is the default.
    routes: Vec<String>,
    /// Those of them on which the model may send helpers. Without this: the one a thread goes by, and
    /// all that are not paid by use. An empty list: no helpers.
    #[serde(default)]
    helpers: Option<Vec<String>>,
    #[serde(default)]
    system_prompt: Option<String>,
    /// As in the settings. `"."` is the folder Skein is started in.
    #[serde(default)]
    view: Option<ViewConfig>,
    #[serde(default)]
    limits: Option<RunLimitsConfig>,
    #[serde(default)]
    stop: Option<StopConfig>,
}

/// Names become file names, so they are plain words.
pub fn check_name(what: &str, name: &str) -> Result<(), String> {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if name.is_empty() || name.len() > 40 || name.starts_with('-') || !name.bytes().all(plain) {
        return Err(format!("{what} {name:?}: use lower-case letters, digits and hyphens"));
    }
    Ok(())
}

/// A path as he would write it.
pub fn short(path: &Path) -> String {
    match std::env::var("HOME").ok().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn load<T: DeserializeOwned>(folder: &Path, kind: &str, name: &str) -> Result<T, String> {
    check_name(kind, name)?;
    let file = folder.join(format!("{kind}s")).join(format!("{name}.json"));
    let bad = |e: String| format!("{kind} {name:?}: {}: {e}", short(&file));
    let raw = fs::read_to_string(&file).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("there is no {kind} {name:?}: no file {}", short(&file)),
        _ => bad(e.to_string()),
    })?;
    // What is no JSON at all is said by this one, with the line. The other looks for doubled names.
    serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| bad(plain(&e)))?;
    validate_no_duplicate_json_keys(&raw).map_err(bad)?;
    serde_json::from_str(&raw).map_err(|e| bad(plain(&e)))
}

/// What is wrong with a settings file, for the one who wrote it. The parser names every setting
/// there is, which buries the one that he meant.
pub fn plain(e: &serde_json::Error) -> String {
    let said = e.to_string();
    let said = said.rsplit_once(" at line ").map_or(said.as_str(), |s| s.0);
    let names: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let what = match names.split_first() {
        Some((wrong, known)) if said.starts_with("unknown ") => {
            // How many letters would have to change.
            let off = |k: &str| wrong.len().max(k.len()) - alike(wrong, k);
            let near = known.iter().min_by_key(|k| off(k)).filter(|k| off(k) <= 2 && off(k) * 2 <= k.len());
            let way = match near {
                Some(k) => format!("perhaps it is {k:?}"),
                None if known.len() > 6 => "man skein lists them".into(),
                None => format!("there is {}", known.join(", ")),
            };
            let kind = if said.starts_with("unknown field") { "setting" } else { "value" };
            format!("there is no {kind} {wrong:?}; {way}")
        }
        Some((one, _)) if said.starts_with("missing field") => format!("the setting {one:?} is missing"),
        _ if said.starts_with("EOF") => "it ends too early".into(),
        _ => said
            .replace("invalid type: ", "")
            .replace("expected u64", "where a whole number belongs")
            .replace("expected a sequence", "where a list in [ ] belongs")
            .replace("expected a string", "where a text in quotes belongs"),
    };
    format!("line {}: {what}", e.line().max(1))
}

/// How many letters two names have in common at their beginning and their end.
fn alike(a: &str, b: &str) -> usize {
    let same = |n: usize, (x, y): (u8, u8)| if x == y { Ok(n + 1) } else { Err(n) };
    let start = a.bytes().zip(b.bytes()).try_fold(0, same).unwrap_or_else(|n| n);
    let most = a.len().min(b.len()) - start;
    start + a.bytes().rev().zip(b.bytes().rev()).take(most).try_fold(0, same).unwrap_or_else(|n| n)
}

/// The key files of all routes, wherever they are. A route that cannot be read could name one, so
/// that is an error and not left out.
fn keys(folder: &Path) -> Result<Vec<String>, String> {
    let folder = folder.join("routes");
    let bad = |at: &Path, e: String| format!("which files hold keys cannot be told: {}: {e}", short(at));
    let mut keys = Vec::new();
    for entry in fs::read_dir(&folder).map_err(|e| bad(&folder, e.to_string()))? {
        let file = entry.map_err(|e| bad(&folder, e.to_string()))?.path();
        // As the file system compares names.
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            let raw = fs::read_to_string(&file).map_err(|e| bad(&file, e.to_string()))?;
            let route: serde_json::Value = serde_json::from_str(&raw).map_err(|e| bad(&file, plain(&e)))?;
            keys.extend(route["credential_file"].as_str().map(str::to_string));
        }
    }
    Ok(keys)
}

/// The names of the routes a role may use, in its order.
pub fn routes(folder: &Path, role: &str) -> Result<Vec<String>, String> {
    load::<RoleFile>(folder, "role", role).map(|r| r.routes)
}

/// What a role is, in a line: what its commands may read, where that may be sent, what the model is
/// told.
pub fn about(folder: &Path, role: &str) -> Result<String, String> {
    let r: RoleFile = load(folder, "role", role)?;
    let here = |all: Vec<String>| all.into_iter().map(|f| if f == "." { "this folder".into() } else { f }).collect();
    let (reads, writes) = r.view.map_or((Vec::new(), Vec::new()), |v| (here(v.read), here(v.write)));
    let sees = reach(&reads, &writes);
    let told = r.system_prompt.map_or(String::new(), |p| format!(" · {p}"));
    Ok(format!("{sees} · {}{told}", r.routes.join(", ")))
}

/// What commands may do with files, in words.
pub fn reach(reads: &[String], writes: &[String]) -> String {
    let read = reads.iter().filter(|r| !writes.contains(r)).cloned().collect::<Vec<_>>().join(", ");
    let write = writes.join(", ");
    match (read.is_empty(), write.is_empty()) {
        (true, true) => "sees no files".to_string(),
        (false, true) => format!("can read {read}"),
        (true, false) => format!("can change {write}"),
        (false, false) => format!("can read {read} · can change {write}"),
    }
}

/// A route as its file has it. How much a model of a plan takes in is known without it.
fn load_route(folder: &Path, name: &str) -> Result<RouteConfig, String> {
    let mut route: RouteConfig = load(folder, "route", name)?;
    if route.billing == Billing::Subscription {
        route.context_tokens = route.context_tokens.or(on_plan(&route.model).map(|m| m.2));
    }
    Ok(route)
}

/// A route as its file has it now, if that can be read.
pub fn route_file(folder: &Path, route: &str) -> Option<RouteConfig> {
    load_route(folder, route).ok()
}

/// The routes for helpers of a thread that goes by `own`, each with what the model is told of it. One
/// that cannot be read is left out.
fn offers(folder: &Path, file: &RoleFile, own: &str) -> Vec<Offer> {
    let all = file.helpers.as_ref().unwrap_or(&file.routes).iter();
    let one = |name: &String| {
        let r = route_file(folder, name)?;
        // To send one on a route that is paid by use is something he says first.
        if file.helpers.is_none() && name != own && r.spends_money() {
            return None;
        }
        let known = on_plan(&r.model).filter(|_| r.billing == Billing::Subscription).map(|m| m.3);
        let paid = match (r.billing, &r.price) {
            (Billing::Metered, Some(p)) => Some(p.amounts()),
            (Billing::Metered, None) => Some("paid per request".into()),
            (Billing::Local, _) => Some("on this computer".into()),
            (Billing::Subscription, _) => None,
        };
        let levels = r.levels();
        let efforts = (!levels.is_empty()).then(|| format!("effort {}", levels.join("/")));
        let words = [Some(r.model.clone()), r.good_for.clone().or(known.map(Into::into)), paid, efforts];
        Some(Offer { route: name.clone(), words: words.into_iter().flatten().collect::<Vec<_>>().join("; ") })
    };
    all.filter_map(one).collect()
}

/// How much the model of a route takes in, if its file says so.
pub fn context_limit(folder: &Path, route: &str) -> Option<u64> {
    route_file(folder, route)?.context_tokens
}

/// The settings for one run: a role, on one of its routes, for the folder `here`. Also the name of
/// that route.
pub fn settings(folder: &Path, role: &str, route: Option<&str>, here: &Path) -> Result<(SkeinConfig, String), String> {
    let file: RoleFile = load(folder, "role", role)?;
    let first = file.routes.first().ok_or_else(|| format!("role {role:?} names no route"))?;
    let route_name = match route {
        Some(name) if file.routes.iter().any(|r| r == name) => name,
        Some(name) => {
            return Err(format!("role {role:?} may not use route {name:?}, only: {}", file.routes.join(", ")))
        }
        None => first,
    };
    if let Some(other) = file.helpers.iter().flatten().find(|h| !file.routes.contains(h)) {
        return Err(format!("role {role:?}: helpers names {other:?}, which is not among its routes"));
    }
    let route_name = route_name.to_string();
    let route = load_route(folder, &route_name)?;
    // Without a view there is one answer and no tool.
    let helpers = if file.view.is_some() { offers(folder, &file, &route_name) } else { Vec::new() };
    if let Some(stop) = &file.stop {
        stop.amounts().map_err(|e| format!("role {role:?}: {e}"))?;
    }
    let mut view = file.view;
    for f in view.iter_mut().flat_map(|v| v.read.iter_mut().chain(&mut v.write)).filter(|f| *f == ".") {
        *f = here.to_str().ok_or("this folder's path is not plain text")?.to_string();
    }
    if let Some(view) = &mut view {
        view.keys = keys(folder)?;
    }
    let mut cfg = SkeinConfig {
        stop: file.stop,
        route,
        system_prompt: file.system_prompt,
        authority: AuthorityConfig::default(),
        view,
        limits: file.limits,
        helpers,
        helper: false,
    };
    // One role may have paid and unpaid routes. The line matters only where money is spent.
    if !cfg.spends_money() {
        cfg.stop = None;
    }
    // Most of what can be wrong now is in the route.
    cfg.validate().map_err(|e| format!("route {route_name:?}: {e}"))?;
    Ok((cfg, route_name))
}
