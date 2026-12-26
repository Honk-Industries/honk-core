//! Roles and routes: small files the operator writes.
//!
//! `roles/look.json` says what the model is told, what commands may read, how far a run may go and
//! which routes may see any of it. `routes/luna.json` is one pinned way to reach one model.
//! Whatever a command can read, the route may see, so a role only works with the routes it names.
//!
//! What a role is told can stand beside it, in `roles/look.md`. A role can also be *like* another of
//! his, and then it reaches what that one reaches. The roles that come with a project or with Skein
//! are always like one of his: they say what to do and how hard to think, never who may see it, what
//! may be changed or what may be spent.

use crate::config::{
    validate_no_duplicate_json_keys, AuthorityConfig, Billing, Offer, RouteConfig, RunLimitsConfig, SkeinConfig,
    StopConfig, ViewConfig,
};
use crate::exec::View;
use crate::models::on_plan;
use crate::search::Service;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFile {
    /// Another role of his. What is not said here is as it is there, and its words come first.
    #[serde(default)]
    like: Option<String>,
    /// What it is for. The model is not told.
    #[serde(default)]
    about: Option<String>,
    /// Names of the routes this role may use. The first is the default.
    #[serde(default)]
    routes: Option<Vec<String>>,
    /// Those of them on which the model may send helpers. Without this: the one a thread goes by, and
    /// all that are not paid by use. An empty list: no helpers.
    #[serde(default)]
    helpers: Option<Vec<String>>,
    /// Whether helpers may be sent to read public pages. Such a one sees none of his files.
    #[serde(default)]
    web: Option<bool>,
    /// The service by which helpers may be sent to search. What they ask goes to it. Such a one sees none of
    /// his files either.
    #[serde(default)]
    search: Option<String>,
    #[serde(default)]
    system_prompt: Option<String>,
    /// How hard to think, on a route whose model takes this.
    #[serde(default)]
    effort: Option<String>,
    /// As in the settings. `"."` is the folder Skein is started in. `null` takes it away.
    #[serde(default, deserialize_with = "said")]
    view: Option<Option<ViewConfig>>,
    #[serde(default)]
    limits: Option<RunLimitsConfig>,
    #[serde(default)]
    stop: Option<StopConfig>,
}

/// `null` is something that was said.
fn said<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<ViewConfig>>, D::Error> {
    Option::deserialize(d).map(Some)
}

/// Who wrote a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    Him,
    Project,
    Skein,
}

/// Where a role that is not his has its reach from. A thread keeps this on record: by the same name
/// there can be another role tomorrow, with another reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub from: From,
    pub like: String,
}

impl Origin {
    pub fn words(of: Option<&Self>) -> String {
        match of {
            None => "your own".into(),
            Some(Self { from: From::Project, like }) => format!("like {like}, from this project"),
            Some(Self { like, .. }) => format!("like {like}, comes with Skein"),
        }
    }
}

/// A role with everything it takes from the one it is like.
#[derive(Debug)]
pub struct Role {
    pub from: From,
    pub like: Option<String>,
    /// Where it stands, its own files before those of the role it is like.
    pub files: Vec<PathBuf>,
    pub about: Option<String>,
    pub routes: Vec<String>,
    pub effort: Option<String>,
    helpers: Option<Vec<String>>,
    pub web: bool,
    pub search: Option<String>,
    pub system_prompt: Option<String>,
    view: Option<ViewConfig>,
    limits: Option<RunLimitsConfig>,
    stop: Option<StopConfig>,
}

/// The specialists that come with Skein. A role of his by the same name goes before.
const SKEINS: [(&str, &str); 4] = [
    ("audit", include_str!("roles/audit.md")),
    ("plan", include_str!("roles/plan.md")),
    ("research", include_str!("roles/research.md")),
    ("review", include_str!("roles/review.md")),
];
/// What a role is like that is only words.
pub const PLAIN: &str = "look";
const MOST_WORDS: u64 = 64 * 1024;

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
    // There is one way to say the plural of a route, and none of a search.
    let all = if kind == "route" { "routes" } else { kind };
    let file = folder.join(all).join(format!("{name}.json"));
    let raw = fs::read_to_string(&file).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("there is no {kind} {name:?}: no file {}", short(&file)),
        _ => format!("{kind} {name:?}: {}: {e}", short(&file)),
    })?;
    parse(&raw).map_err(|e| format!("{kind} {name:?}: {}: {e}", short(&file)))
}

fn parse<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
    // What is no JSON at all is said by this one, with the line. The other looks for doubled names.
    serde_json::from_str::<Value>(raw).map_err(|e| plain(&e))?;
    validate_no_duplicate_json_keys(raw)?;
    serde_json::from_str(raw).map_err(|e| plain(&e))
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

/// The key files of all routes and search services, wherever they are. One that cannot be read could name
/// one, so that is an error and not left out.
fn keys(config: &Path) -> Result<Vec<String>, String> {
    let mut all = keys_in(&config.join("routes"))?;
    let search = config.join("search");
    if search.exists() {
        all.extend(keys_in(&search)?);
    }
    Ok(all)
}

fn keys_in(folder: &Path) -> Result<Vec<String>, String> {
    let bad = |at: &Path, e: String| format!("which files hold keys cannot be told: {}: {e}", short(at));
    let mut keys = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| bad(folder, e.to_string()))? {
        let file = entry.map_err(|e| bad(folder, e.to_string()))?.path();
        // As the file system compares names.
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            let raw = fs::read_to_string(&file).map_err(|e| bad(&file, e.to_string()))?;
            let route: Value = serde_json::from_str(&raw).map_err(|e| bad(&file, plain(&e)))?;
            keys.extend(route["credential_file"].as_str().map(str::to_string));
        }
    }
    Ok(keys)
}

/// The folder a project keeps its roles in: here, or above as far as its repository goes.
fn project(here: &Path) -> Option<PathBuf> {
    let here = here.canonicalize().ok()?;
    let top = here.ancestors().position(|d| d.join(".git").exists()).unwrap_or(0);
    here.ancestors().take(top + 1).map(|d| d.join(".skein/roles")).find(|d| d.is_dir())
}

/// A file of a role. One that a project brings has to be there itself: a link could lead to what
/// belongs to nobody else, and its words are sent to the model.
fn text(file: &Path, from: From) -> Result<Option<String>, String> {
    let bad = |e: String| format!("{}: {e}", short(file));
    let opened = match from {
        From::Project => step_by_step(file),
        // Nothing in the way of it can make this wait.
        _ => OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(file),
    };
    let file_there = match opened {
        Err(e) if e.kind() == ErrorKind::NotFound && file.symlink_metadata().is_err() => return Ok(None),
        Err(e) if [libc::ELOOP, libc::ENOTDIR, libc::EMLINK].map(Some).contains(&e.raw_os_error()) => {
            return Err(bad("it leads elsewhere, and a project's role may not".into()))
        }
        opened => opened.map_err(|e| bad(e.to_string()))?,
    };
    let mut words = String::new();
    let is_file = file_there.metadata().map_err(|e| bad(e.to_string()))?.is_file();
    if is_file {
        file_there.take(MOST_WORDS + 1).read_to_string(&mut words).map_err(|e| bad(e.to_string()))?;
    }
    if !is_file || words.len() as u64 > MOST_WORDS {
        return Err(bad(format!("it is no file of at most {} kB", MOST_WORDS / 1024)));
    }
    Ok(Some(words))
}

/// Open `.skein/roles/NAME` below a folder, and no step of these three may be a link. To look first and
/// then open by the path would leave a moment in which one can be put there.
fn step_by_step(file: &Path) -> io::Result<File> {
    let steps: Vec<_> = file.iter().collect();
    let (above, steps) = steps.split_at(steps.len() - 3);
    let mut at = File::open(above.iter().collect::<PathBuf>())?;
    for (i, step) in steps.iter().enumerate() {
        let name = std::ffi::CString::new(step.as_bytes())?;
        let folder = if i < 2 { libc::O_DIRECTORY } else { 0 };
        let how = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | folder;
        at = match unsafe { libc::openat(at.as_raw_fd(), name.as_ptr(), how) } {
            -1 => return Err(io::Error::last_os_error()),
            fd => unsafe { File::from_raw_fd(fd) },
        };
    }
    Ok(at)
}

/// What its files say, or nothing if there is none: the settings, the words, and which files.
type Files = (Option<String>, Option<String>, Vec<PathBuf>);

fn files(folder: &Path, name: &str, from: From) -> Result<Option<Files>, String> {
    let [json, md] = ["json", "md"].map(|end| folder.join(format!("{name}.{end}")));
    let (settings, words) = (text(&json, from)?, text(&md, from)?);
    let there = [settings.is_some().then_some(json), words.is_some().then_some(md)].into_iter().flatten().collect();
    Ok((settings.is_some() || words.is_some()).then_some((settings, words, there)))
}

fn find(config: &Path, name: &str, here: &Path) -> Result<(From, Files), String> {
    check_name("role", name)?;
    let his = config.join("roles");
    let failed = |e: String| format!("role {name:?}: {e}");
    if let Some(files) = files(&his, name, From::Him).map_err(failed)? {
        return Ok((From::Him, files));
    }
    // The role a thread begins in where he names none is his, or there is none.
    if let Some(folder) = project(here).filter(|_| name != PLAIN) {
        if let Some(files) = files(&folder, name, From::Project).map_err(failed)? {
            return Ok((From::Project, files));
        }
    }
    let ours = SKEINS.iter().find(|s| s.0 == name).filter(|_| his.join(format!("{PLAIN}.json")).exists());
    let ours = ours.ok_or_else(|| {
        let file = short(&his.join(format!("{name}.json")));
        format!("there is no role {name:?}: no file {file}")
    })?;
    Ok((From::Skein, (None, Some(ours.1.to_string()), Vec::new())))
}

/// The first line of the words is what the role is for, if it is a heading. The model is told the rest.
fn heading(words: &str) -> (Option<String>, String) {
    let words = words.trim();
    match words.strip_prefix("# ").map(|w| w.split_once('\n').unwrap_or((w, ""))) {
        Some((first, rest)) => (Some(first.trim().to_string()), rest.trim().to_string()),
        None => (None, words.to_string()),
    }
}

/// What a file says goes before what the role says that it is like. Of the limits, each by itself.
fn over(like: &str, own: &str) -> Result<RoleFile, String> {
    let object = |raw: &str| serde_json::from_str::<Value>(raw).map_err(|e| plain(&e));
    let (mut all, own) = (object(like)?, object(own)?);
    for (key, new) in own.as_object().into_iter().flatten() {
        match (all.get_mut(key), new) {
            (Some(Value::Object(old)), Value::Object(new)) if key == "limits" || key == "stop" => {
                old.extend(new.clone());
            }
            _ => all[key.as_str()] = new.clone(),
        }
    }
    serde_json::from_value(all).map_err(|e| e.to_string())
}

/// A role as it is now, for work in the folder `here`.
pub fn open(config: &Path, name: &str, here: &Path) -> Result<Role, String> {
    let (from, (settings, words, mut files)) = find(config, name, here)?;
    let bad = |e: String| match files.first() {
        Some(file) => format!("role {name:?}: {}: {e}", short(file)),
        None => format!("role {name:?}: {e}"),
    };
    let own: RoleFile = settings.as_deref().map_or(Ok(RoleFile::default()), parse).map_err(bad)?;
    let (title, told) = words.map_or((None, None), |w| {
        let (title, told) = heading(&w);
        (title, Some(told).filter(|t| !t.is_empty()))
    });
    if told.is_some() && own.system_prompt.is_some() {
        return Err(bad(format!("what the model is told stands in {name}.md too; keep one of them")));
    }
    let told = told.or(own.system_prompt.clone());
    let about = own.about.clone().or(title);
    if from != From::Him {
        // As it stands there: to say `null` would take away what his own role says.
        let said: Value =
            settings.as_deref().map_or(Ok(Value::Null), serde_json::from_str).map_err(|e| bad(plain(&e)))?;
        let granted = |what: &str| said.get(what).is_some_and(|v| what != "view" || !v.is_null());
        if let Some(what) = ["routes", "helpers", "web", "search", "view", "stop"].into_iter().find(|w| granted(w)) {
            return Err(bad(format!(
                "a project cannot say {what:?}: who sees the files, what may be changed and what may be spent stands \
                 only in your own roles. Name the one it is \"like\""
            )));
        }
    }
    let like = match (&own.like, &settings) {
        (Some(like), _) => Some(like.clone()),
        (None, None) => Some(PLAIN.to_string()),
        (None, Some(_)) if own.routes.is_some() => None,
        (None, Some(_)) => {
            return Err(bad("the setting \"routes\" is missing, or \"like\" with the name of another role".into()))
        }
    };
    let Some(like) = like else {
        return Ok(whole(own, told, about, from, None, files));
    };
    // One step and no further, so that what it reaches is found in one other file.
    check_name("role", &like).map_err(bad)?;
    let none = || bad(format!("it is like {like:?}, and you have no such role"));
    let (settings_there, words_there, files_there) =
        self::files(&config.join("roles"), &like, From::Him)?.ok_or_else(none)?;
    let base = settings_there.ok_or_else(none)?;
    let there: RoleFile = parse(&base).map_err(|e| format!("role {like:?}: {e}"))?;
    if there.like.is_some() || there.routes.is_none() {
        return Err(bad(format!("it is like {like:?}, which does not stand by itself; name one that has \"routes\"")));
    }
    let mut file = over(&base, settings.as_deref().unwrap_or("{}")).map_err(bad)?;
    if from != From::Him {
        let (own, most) = (file.limits.take().unwrap_or_default(), there.limits.unwrap_or_default());
        file.limits = Some(RunLimitsConfig {
            max_requests: own.max_requests.min(most.max_requests),
            max_tool_calls: own.max_tool_calls.min(most.max_tool_calls),
            max_wall_seconds: own.max_wall_seconds.min(most.max_wall_seconds),
            max_helper_requests: own.max_helper_requests.min(most.max_helper_requests),
            max_searches: own.max_searches.min(most.max_searches),
        });
    }
    let first = words_there.map(|w| heading(&w).1).filter(|w| !w.is_empty()).or(there.system_prompt);
    let told = [first, told].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    files.extend(files_there);
    Ok(whole(file, Some(told).filter(|t| !t.is_empty()), about, from, Some(like), files))
}

fn whole(
    file: RoleFile,
    system_prompt: Option<String>,
    about: Option<String>,
    from: From,
    like: Option<String>,
    files: Vec<PathBuf>,
) -> Role {
    Role {
        from,
        like,
        files,
        about,
        routes: file.routes.unwrap_or_default(),
        effort: file.effort,
        helpers: file.helpers,
        web: file.web.unwrap_or(false),
        search: file.search,
        system_prompt,
        view: file.view.flatten(),
        limits: file.limits,
        stop: file.stop,
    }
}

/// The words of a role as they stand in its file, to write another from them.
pub fn words(config: &Path, name: &str, here: &Path) -> Option<String> {
    find(config, name, here).ok()?.1 .1
}

/// The names of his roles.
pub fn his(config: &Path) -> Vec<String> {
    named(&config.join("roles"))
}

fn named(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let ours = files.filter(|p| p.extension().is_some_and(|e| e == "json" || e == "md"));
    let mut names: Vec<String> = ours.filter_map(|p| Some(p.file_stem()?.to_str()?.to_string())).collect();
    names.sort();
    names.dedup();
    names
}

/// The names of all roles for work in this folder: his, those of the project, and Skein's.
pub fn all(config: &Path, here: &Path) -> Vec<String> {
    let mut all = his(config);
    let ours = SKEINS.iter().filter(|_| config.join(format!("roles/{PLAIN}.json")).exists());
    let mut theirs = project(here).map_or(Vec::new(), |p| named(&p));
    // One that nobody could use by its name is not worth a line, and the name is not his.
    theirs.retain(|n| n != PLAIN && check_name("role", n).is_ok());
    for name in theirs.into_iter().chain(ours.map(|s| s.0.to_string())) {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    all
}

/// The names of the routes a role may use, in its order.
pub fn routes(config: &Path, role: &str, here: &Path) -> Result<Vec<String>, String> {
    open(config, role, here).map(|r| r.routes)
}

impl Role {
    /// Who wrote it, and what it has its reach from.
    pub fn origin(&self) -> String {
        match (self.origin_of(), &self.like) {
            (Some(o), _) => Origin::words(Some(&o)),
            (None, like) => like.as_ref().map_or(String::new(), |l| format!("like {l}")),
        }
    }

    fn origin_of(&self) -> Option<Origin> {
        let like = self.like.clone().filter(|_| self.from != From::Him)?;
        Some(Origin { from: self.from, like })
    }

    /// The view as it is for work in this folder.
    fn view(&self, here: &Path) -> Result<Option<ViewConfig>, String> {
        let mut view = self.view.clone();
        for f in view.iter_mut().flat_map(|v| v.read.iter_mut().chain(&mut v.write)).filter(|f| *f == ".") {
            *f = here.to_str().ok_or("this folder's path is not plain text")?.to_string();
        }
        Ok(view)
    }

    /// Why its commands cannot run in this folder.
    pub fn stuck(&self, config: &Path, here: &Path) -> Option<String> {
        let open = |mut v: ViewConfig| {
            v.keys = keys(config)?;
            View::open(&v, None)
        };
        self.view(here).and_then(|v| v.map(open).transpose()).err()
    }

    /// What its commands may do with files, in words.
    pub fn reach(&self) -> String {
        let here = |all: &[String]| -> Vec<String> {
            all.iter().map(|f| if f == "." { "this folder".into() } else { short(Path::new(f)) }).collect()
        };
        self.view.as_ref().map_or_else(|| reach(&[], &[]), |v| reach(&here(&v.read), &here(&v.write)))
    }

    /// What it is, in a line: what it is for, what its commands may read, where that may be sent. For
    /// want of a purpose, what the model is told stands at the end. So does whatever a project says of
    /// its own role, in quotes, or it could pass for what is known here.
    pub fn line(&self, config: &Path, here: &Path) -> String {
        let told = self.system_prompt.clone().filter(|_| self.about.is_none());
        let (mut about, mut told) = (self.about.clone(), told);
        if self.from == From::Project {
            told = about.take().or(told).map(|t| format!("“{}”", t.replace(['“', '”'], "'")));
        }
        let reach = match self.stuck(config, here) {
            Some(why) => format!("{}, but not here: {why}", self.reach()),
            None => self.reach(),
        };
        let parts = [about, Some(reach), Some(self.routes.join(", ")), Some(self.origin()), told];
        parts.into_iter().flatten().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

/// The same of a helper that was sent to the web.
pub const ON_THE_WEB: &str = "reads public pages and none of your files";

/// The same of one that searches. `who`: the service.
pub fn outside(opens: bool, who: &str) -> String {
    let pages = if opens { ", reads public pages" } else { "" };
    format!("searches with {who}{pages}, and sees none of your files")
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

/// A search service as its file has it.
pub fn search_file(folder: &Path, name: &str) -> Result<Service, String> {
    let mut found: Service = load(folder, "search", name)?;
    let bad = |e: String| format!("search {name:?}: {e}");
    if !found.name.is_empty() {
        return Err(bad("its name is that of its file, so leave out \"name\"".into()));
    }
    found.check().map_err(bad)?;
    found.name = name.to_string();
    Ok(found)
}

/// A route as its file has it now, if that can be read.
pub fn route_file(folder: &Path, route: &str) -> Option<RouteConfig> {
    load_route(folder, route).ok()
}

/// The same as this role goes by it.
pub fn route_in(folder: &Path, route: &str, role: &str, here: &Path) -> Option<RouteConfig> {
    let mut file = route_file(folder, route)?;
    // Without the role nothing can be told about it, least of all that something has changed.
    think(&mut file, open(folder, role, here).ok()?.effort.as_deref());
    Some(file)
}

/// What a role wishes, if the model takes it. A wish is no reason not to answer.
fn think(route: &mut RouteConfig, effort: Option<&str>) {
    if let Some(effort) = effort.filter(|e| route.levels().iter().any(|l| l == e)) {
        route.reasoning_effort = Some(effort.to_string());
    }
}

/// The routes for helpers of a thread that goes by `own`, each with what the model is told of it. One
/// that cannot be read is left out.
fn offers(folder: &Path, file: &Role, own: &str) -> Vec<Offer> {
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
    let file = open(folder, role, here)?;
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
    let mut route = load_route(folder, &route_name)?;
    think(&mut route, file.effort.as_deref());
    // Without a view there is one answer and no tool.
    let helpers = if file.view.is_some() { offers(folder, &file, &route_name) } else { Vec::new() };
    if let Some(stop) = &file.stop {
        stop.amounts().map_err(|e| format!("role {role:?}: {e}"))?;
    }
    let mut view = file.view(here)?;
    if let Some(view) = &mut view {
        view.keys = keys(folder)?;
    }
    let search = file.search.as_ref().map(|name| search_file(folder, name)).transpose()?;
    let origin = file.origin_of();
    let mut cfg = SkeinConfig {
        stop: file.stop,
        route,
        system_prompt: file.system_prompt,
        authority: AuthorityConfig::default(),
        view,
        limits: file.limits,
        web: file.web && !helpers.is_empty(),
        search: search.filter(|_| !helpers.is_empty()),
        helpers,
        helper: false,
        pages: None,
        origin,
    };
    // One role may have paid and unpaid routes. The line matters only where money is spent.
    if !cfg.spends_money() && cfg.search.is_none() {
        cfg.stop = None;
    }
    // Most of what can be wrong now is in the route.
    cfg.validate().map_err(|e| format!("route {route_name:?}: {e}"))?;
    Ok((cfg, route_name))
}
