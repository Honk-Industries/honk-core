//! Roles and routes: two small files the operator writes.
//!
//! `roles/look.json` says what the model is told, what commands may read, how far a run may go and
//! which routes may see any of it. `routes/luna.json` is one pinned way to reach one model.
//! Whatever a command can read, the route may see, so a role only works with the routes it names.

use crate::config::{
    validate_no_duplicate_json_keys, AuthorityConfig, RouteConfig, RunLimitsConfig, SkeinConfig, StopConfig, ViewConfig,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFile {
    /// Names of the routes this role may use. The first is the default.
    routes: Vec<String>,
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

fn load<T: DeserializeOwned>(folder: &Path, kind: &str, name: &str) -> Result<T, String> {
    check_name(kind, name)?;
    let file = folder.join(format!("{kind}s")).join(format!("{name}.json"));
    let bad = |e: String| format!("{kind} {name:?} ({}): {e}", file.display());
    let raw = fs::read_to_string(&file).map_err(|e| bad(e.to_string()))?;
    validate_no_duplicate_json_keys(&raw).map_err(bad)?;
    serde_json::from_str(&raw).map_err(|e| bad(e.to_string()))
}

/// The key files of all routes, wherever they are. A route that cannot be read could name one, so
/// that is an error and not left out.
fn keys(folder: &Path) -> Result<Vec<String>, String> {
    let folder = folder.join("routes");
    let bad = |at: &Path, e: String| format!("which files hold keys cannot be told: {}: {e}", at.display());
    let mut keys = Vec::new();
    for entry in fs::read_dir(&folder).map_err(|e| bad(&folder, e.to_string()))? {
        let file = entry.map_err(|e| bad(&folder, e.to_string()))?.path();
        // As the file system compares names.
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            let raw = fs::read_to_string(&file).map_err(|e| bad(&file, e.to_string()))?;
            let route: serde_json::Value = serde_json::from_str(&raw).map_err(|e| bad(&file, e.to_string()))?;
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

/// A route as its file has it now, if that can be read.
pub fn route_file(folder: &Path, route: &str) -> Option<RouteConfig> {
    load(folder, "route", route).ok()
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
    let route_name = route_name.to_string();
    let route: RouteConfig = load(folder, "route", &route_name)?;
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
    };
    // One role may have paid and unpaid routes. The line matters only where money is spent.
    if !cfg.spends_money() {
        cfg.stop = None;
    }
    cfg.validate()?;
    Ok((cfg, route_name))
}
