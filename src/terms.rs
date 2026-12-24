//! What a thread goes by: its folder, the prompt it began with, what commands may read and the
//! route that answers. Recorded when it begins and whenever the operator changes it, never
//! taken anew from the files or the folder he happens to stand in.
//!
//! If something here can no longer be established, or a file now says something else, the thread
//! does not go on until he has said what he means (`I-4`).

use crate::config::{Billing, SkeinConfig};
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
    /// The folders commands may read. Empty: there are no commands.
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

fn resolved(folder: &Path) -> Result<String, String> {
    let real = folder.canonicalize().map_err(|e| format!("folder {}: {e}", folder.display()))?;
    match real.to_str() {
        Some(p) if real.is_dir() => Ok(p.to_string()),
        Some(p) => Err(format!("{p} is not a folder")),
        None => Err("the folder's path is not plain text".to_string()),
    }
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
            },
        }
    }

    /// For a thread that begins in `here`.
    pub fn first(config: &Path, role: &str, wish: Wish, here: &Path) -> Result<Settled, String> {
        let folder = resolved(here)?;
        let (cfg, route) = settings(config, role, wish.route, Path::new(&folder))?;
        Ok(Settled { terms: Self::of(&cfg, folder, route), cfg, kept_words: false })
    }

    /// For a thread that has gone by `old` until now. `None`: it is from before this was recorded.
    pub fn next(old: Option<&Self>, config: &Path, role: &str, wish: Wish, here: &Path) -> Result<Settled, String> {
        if wish.here {
            let route = wish.route.or(old.map(|t| t.route.name.as_str()));
            return Self::first(config, role, Wish { route, ..wish }, here);
        }
        let Some(old) = old else {
            return Err("this thread is from before Skein recorded folders, so it is not known what its \
                        questions were about. Go to that folder and add --here"
                .to_string());
        };
        let now = resolved(Path::new(&old.folder))
            .map_err(|e| format!("this thread is about a folder that cannot be used now: {e}. With --here it goes on in another"))?;
        if now != old.folder {
            return Err(format!("this thread is about {}, which now leads to {now}. With --here it goes on where you are", old.folder));
        }
        let route = wish.route.unwrap_or(&old.route.name);
        let (mut cfg, route) = settings(config, role, Some(route), Path::new(&old.folder))?;
        let mut new = Self::of(&cfg, now, route);
        if wish.route.is_none() && new.route != old.route {
            return Err(format!(
                "route {:?} has changed since this thread last used it, from {} to {}. To accept that: --route {}",
                old.route.name, old.route.describe(), new.route.describe(), old.route.name
            ));
        }
        if new.reads != old.reads {
            return Err(format!(
                "role {role:?} now lets commands read {}, and this thread began with {}. To accept that, in {}: --here",
                list(&new.reads), list(&old.reads), old.folder
            ));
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
        out + ")"
    }
}
