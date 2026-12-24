//! What a thread goes by: its folder, the prompt it began with, what commands may read and the
//! route that answers. Recorded when it begins and whenever the operator changes it, never
//! taken anew from the files or the folder he happens to stand in.
//!
//! If something here can no longer be established, or a file now says something else, the thread
//! does not go on until he has said what he means (`I-4`).

use crate::config::{Billing, SkeinConfig};
use crate::exec::plain_path;
use crate::role::settings;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    /// Resolved, so that a link cannot lead it elsewhere later.
    pub folder: String,
    /// The words of the role, as they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The folders commands may read, resolved as well. Empty: there are no commands.
    #[serde(default)]
    pub reads: Vec<String>,
    pub route: Route,
}

/// Everything that decides who receives the thread, what answers and who pays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub billing: Billing,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Whose account pays: the file with the key, never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    /// Whose replies are accepted, where the route says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_as: Option<String>,
}

/// What the operator asks for this time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Wish<'a> {
    pub route: Option<&'a str>,
    /// Take the folder he stands in and the role as it is now.
    pub here: bool,
}

/// The settings for a run, and what the thread goes by from now on.
#[derive(Debug, Clone)]
pub struct Settled {
    pub cfg: SkeinConfig,
    pub terms: Terms,
    /// The role's words have changed since; this thread keeps the old ones.
    pub kept_words: bool,
}

/// Why a thread does not go on as it is.
#[derive(Debug)]
pub struct Refusal {
    pub error: String,
    pub way: Way,
}

/// What would make it go on. Known here, and never read out of the error, which quotes the thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Name the route, to accept what it is now.
    Route,
    /// Take the folder he stands in and the role as it is now.
    Here,
    /// Neither; the settings have to be put right.
    Settings,
}

impl From<String> for Refusal {
    fn from(error: String) -> Self {
        Self { error, way: Way::Settings }
    }
}

fn here(error: String) -> Refusal {
    Refusal { error, way: Way::Here }
}

fn resolved(folder: &Path) -> Result<String, String> {
    let real = folder.canonicalize().map_err(|e| format!("folder {}: {e}", folder.display()))?;
    if !real.is_dir() {
        return Err(format!("{} is not a folder", real.display()));
    }
    plain_path(&real)
}

/// The settings of a role, with the folders commands may read as they really are now. The view
/// refuses to open if one of them leads elsewhere by then.
fn settled(config: &Path, role: &str, route: Option<&str>, here: &str) -> Result<(SkeinConfig, String), String> {
    let (mut cfg, route) = settings(config, role, route, Path::new(here))?;
    if let Some(view) = &mut cfg.view {
        for folder in &mut view.read {
            *folder = resolved(Path::new(folder))?;
        }
        view.resolved = true;
    }
    Ok((cfg, route))
}

impl Terms {
    fn of(cfg: &SkeinConfig, folder: String, route: String) -> Self {
        let r = &cfg.route;
        Self {
            folder,
            system: cfg.system_prompt.clone(),
            reads: cfg.view.as_ref().map(|v| v.read.clone()).unwrap_or_default(),
            route: Route {
                name: route,
                base_url: r.base_url.clone(),
                model: r.model.clone(),
                billing: r.billing,
                providers: r.provider_only.clone(),
                effort: r.reasoning_effort.clone(),
                key_file: r.credential_file.clone(),
                only_from: r.expected_response_provider.clone(),
                only_as: r.expected_response_model.clone(),
            },
        }
    }

    /// For a thread that begins in `here`.
    pub fn first(config: &Path, role: &str, wish: Wish, here: &Path) -> Result<Settled, String> {
        let folder = resolved(here)?;
        let (cfg, route) = settled(config, role, wish.route, &folder)?;
        Ok(Settled { terms: Self::of(&cfg, folder, route), cfg, kept_words: false })
    }

    /// For a thread that has gone by `old` until now. `None`: it is from before this was recorded.
    pub fn next(old: Option<&Self>, config: &Path, role: &str, wish: Wish, stands: &Path) -> Result<Settled, Refusal> {
        // Whoever takes another folder has not said anything about who receives the thread.
        let same_route = |new: &Self| match old {
            Some(old) if wish.route.is_none() && new.route != old.route => Err(Refusal {
                error: format!(
                    "route {:?} has changed since this thread last used it, from {} to {}. To accept that, name it: --route {}",
                    old.route.name, old.route.describe(), new.route.describe(), old.route.name
                ),
                way: Way::Route,
            }),
            _ => Ok(()),
        };
        if wish.here {
            let route = wish.route.or(old.map(|t| t.route.name.as_str()));
            let settled = Self::first(config, role, Wish { route, ..wish }, stands)?;
            same_route(&settled.terms)?;
            return Ok(settled);
        }
        let Some(old) = old else {
            return Err(here("this thread is from before Skein recorded folders, so it is not known what its \
                             questions were about. Go to that folder and add --here"
                .to_string()));
        };
        let now = resolved(Path::new(&old.folder))
            .map_err(|e| here(format!("this thread is about a folder that cannot be used now: {e}. With --here it goes on in another")))?;
        if now != old.folder {
            return Err(here(format!("this thread is about {}, which now leads to {now}. With --here it goes on where you are", old.folder)));
        }
        let route = wish.route.unwrap_or(&old.route.name);
        let (mut cfg, route) = settled(config, role, Some(route), &old.folder)?;
        let mut new = Self::of(&cfg, now, route);
        same_route(&new)?;
        if new.reads != old.reads {
            return Err(here(format!(
                "role {role:?} now lets commands read {}, and this thread began with {}. To accept that, in {}: --here",
                list(&new.reads), list(&old.reads), old.folder
            )));
        }
        let kept_words = new.system != old.system;
        cfg.system_prompt.clone_from(&old.system);
        new.system.clone_from(&old.system);
        Ok(Settled { cfg, terms: new, kept_words })
    }
}

fn list(folders: &[String]) -> String {
    if folders.is_empty() { "nothing".to_string() } else { folders.join(", ") }
}

impl Route {
    /// Enough to tell two apart.
    fn describe(&self) -> String {
        let billing = match self.billing {
            Billing::Metered => "metered",
            Billing::Subscription => "plan",
            Billing::Local => "local",
        };
        let mut out = format!("{} at {} ({billing}", self.model, self.base_url);
        if !self.providers.is_empty() {
            out += &format!(", only {}", self.providers.join(", "));
        }
        if let Some(e) = &self.effort {
            out += &format!(", effort {e}");
        }
        for (what, value) in [("key in", &self.key_file), ("answers from", &self.only_from), ("answers as", &self.only_as)] {
            if let Some(v) = value {
                out += &format!(", {what} {v}");
            }
        }
        out + ")"
    }
}
