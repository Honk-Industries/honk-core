//! Roles and routes: two small files the operator writes (`ADR-0008` sections 1 and 2).
//!
//! `roles/look.json` says what the model is told, what commands may read, how far a run may go and
//! which routes may see any of it. `routes/luna.json` is one pinned way to reach one model.
//! Whatever a command can read, the route may see, so a role only works with the routes it names.

use crate::config::{
    AuthorityConfig, RouteConfig, RunLimitsConfig, SkeinConfig, StopConfig, ViewConfig,
    validate_no_duplicate_json_keys,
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

/// The settings for one run: a role, on one of its routes, for the folder `here`. Also the name of
/// that route.
pub fn settings(
    folder: &Path,
    role: &str,
    route: Option<&str>,
    here: &Path,
) -> Result<(SkeinConfig, String), String> {
    let file: RoleFile = load(folder, "role", role)?;
    let route_name = match route {
        Some(name) if file.routes.iter().any(|r| r == name) => name,
        Some(name) => {
            return Err(format!("role {role:?} may not use route {name:?}, only: {}", file.routes.join(", ")))
        }
        None => file.routes.first().ok_or_else(|| format!("role {role:?} names no route"))?,
    };
    let route_name = route_name.to_string();
    let route: RouteConfig = load(folder, "route", &route_name)?;
    if let Some(stop) = &file.stop {
        stop.amounts().map_err(|e| format!("role {role:?}: {e}"))?;
    }
    let mut view = file.view;
    for f in view.iter_mut().flat_map(|v| &mut v.read).filter(|f| *f == ".") {
        *f = here.to_str().ok_or("this folder's path is not plain text")?.to_string();
    }
    let mut cfg = SkeinConfig {
        stop: file.stop,
        route,
        system_prompt: file.system_prompt,
        budget: None,
        authority: AuthorityConfig::default(),
        tools: None,
        policy: None,
        view,
        execution: None,
        limits: file.limits,
    };
    // One role may have paid and unpaid routes. The line matters only where money is spent.
    if !cfg.spends_money() {
        cfg.stop = None;
    }
    cfg.validate()?;
    Ok((cfg, route_name))
}
