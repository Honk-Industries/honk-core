//! `skein ask`: a question about a folder, answered in the terminal (`ADR-0008`).
//!
//! In a terminal the work runs in a process of its own and this one only follows it, so closing
//! the window ends the following and not the work. Without one, both are the same process and end
//! together, as scripts expect. Either way the work goes through `work`, from the same order.

use crate::desk;
use crate::voice::{clean, header, note, one_line, say, Ending, Voice};
use serde::{Deserialize, Serialize};
use serde_json::json;
use skein::durability::random_hex;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, TAKEN_ALREADY};
use skein::events::{Reason, Teller};
use skein::follow::{self, Listener, News};
use skein::frame::Tail;
use skein::interrupt::{install_signal_handlers, is_cancelled};
use skein::journal::{self, Journal, Next, Outcome, Record, Speaker, Thread, Watch};
use skein::role::check_name;
use skein::spend::Spend;
use skein::terms::{Settled, Terms, Wish};
use std::cell::RefCell;
use std::fs::DirBuilder;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Instant;

pub const USAGE: &str = "\
Usage: skein ask [options] \"question\"
  --role <name>     default: look
  --route <name>    one of the role's routes, from now on in this thread; default: its first
  --thread <name>   go on with an earlier thread; without a question, finish what was interrupted
  --here            take this folder and the role as it is now, instead of what the thread began with
  --detach          print the thread's name and leave the work running
  --resend          allow repeating a request that may already have been paid for
  --accept-unknown-cost   go on although an earlier cost is unknown and cannot be estimated
  Piped text goes along with the question. `skein ask -` reads the question itself from the pipe.
  In a terminal the work goes on if the window closes. Ctrl-C asks it to stop.
  Exit codes: 0 answered, 1 failed, 2 not started, 4 a limit was reached, 130 stopped by you.

  skein                 open the application
  skein new \"question\"  the same as ask --detach
  skein again <name>    finish what was interrupted               --resend: as above
  skein watch <name>    follow work that is under way               --json: as events
  skein stop <name>     end it. What is done is kept
  skein desk            every assignment and how it stands          --json: as data
  skein open <name>     a conversation; without a terminal, as text   --json: as events
  skein all | turns | cost | refs | copy <name>, skein find <words>, skein help

  skein fork --thread <name> [--role <name>]     continue a copy of a thread as a new one
  skein fork --thread <folder> --to <new folder>   the same, for threads of `skein run`

Roles and routes are files in ~/.config/skein. Threads are kept in ~/.local/state/skein.";

/// An error and the exit code that goes with it.
#[derive(Debug)]
pub struct Fail {
    pub code: i32,
    pub error: String,
}

/// Usage or settings: nothing was begun.
impl From<String> for Fail {
    fn from(error: String) -> Self {
        Self { code: 2, error }
    }
}

impl From<&str> for Fail {
    fn from(error: &str) -> Self {
        error.to_string().into()
    }
}

fn home() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok().filter(|h| Path::new(h).is_absolute());
    Ok(PathBuf::from(home.ok_or("HOME is not set to a folder")?))
}

pub fn state_folder() -> Result<PathBuf, String> {
    Ok(home()?.join(".local/state/skein"))
}

fn config() -> Result<PathBuf, String> {
    Ok(home()?.join(".config/skein"))
}

/// One folder for every stored thread, whichever command runs it.
pub fn anchors() -> Result<PathBuf, String> {
    Ok(state_folder()?.join("anchors"))
}

fn threads(role: &str) -> Result<PathBuf, String> {
    check_name("role", role)?;
    let dir = state_folder()?.join("threads").join(role);
    DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir)
}

// ---- an order ----

/// Everything one run needs to know. It goes to the process that does the work through a pipe, so
/// no word of it is in a list of processes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Order {
    role: Option<String>,
    route: Option<String>,
    /// An earlier thread. Otherwise a new one is begun.
    thread: Option<String>,
    /// What to call a new one, if that is still free.
    name: Option<String>,
    /// Where he stands.
    folder: PathBuf,
    here: bool,
    say: Option<String>,
    by: Option<Speaker>,
    piped: Option<String>,
    /// A front end's own number for this. It has no effect a second time.
    request: Option<String>,
    resend: bool,
    accept_unknown_cost: bool,
}

/// What a front end sends on standard input of `skein ask --request` (`ADR-0008` section 7).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    skein_request: u32,
    id: String,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// For a new thread.
    #[serde(default)]
    folder: Option<PathBuf>,
    /// The owner's words. Without them, finish what was interrupted.
    #[serde(default)]
    say: Option<String>,
    #[serde(default)]
    resend: bool,
}

/// Where the work happens and what it goes by.
struct Plan {
    role: String,
    /// `None`: a new thread.
    place: Option<desk::Place>,
    settled: Settled,
    /// What the thread went by when this was worked out.
    seen: Option<Terms>,
    /// How many records it had.
    after: u64,
}

/// Changes nothing.
fn plan(order: &Order) -> Result<Plan, Fail> {
    let wish = Wish { route: order.route.as_deref(), here: order.here };
    let config = config()?;
    let Some(name) = &order.thread else {
        let role = order.role.clone().unwrap_or_else(|| "look".to_string());
        let settled = Terms::first(&config, &role, wish, &order.folder)?;
        return Ok(Plan { role, place: None, settled, seen: None, after: 0 });
    };
    let place = desk::find(name, order.role.as_deref())?;
    let kept = |error: String| kept(&place.name, &place.dir, &place.role, Fail::from(error), None);
    let (t, tail) = journal::read(&place.dir).map_err(&kept)?;
    match tail {
        Tail::Clean => {}
        Tail::Torn { detail, .. } => return Err(kept(format!("unfinished last record (run `skein recover`): {detail}"))),
        Tail::Corrupt { detail, .. } => return Err(kept(format!("refused_corruption: {detail}"))),
    }
    if t.role() != Some(&place.role) {
        return Err(kept(format!("this thread belongs to role {:?}", t.role().unwrap_or("none"))));
    }
    let settled = Terms::next(t.terms(), &config, &place.role, wish, &order.folder).map_err(&kept)?;
    Ok(Plan { role: place.role.clone(), settled, seen: t.terms().cloned(), after: t.records.len() as u64, place: Some(place) })
}

/// A folder that did not exist before. If this very request has made one already, that one.
fn new_thread(role: &str, order: &Order) -> Result<(String, PathBuf, bool), String> {
    let threads = threads(role)?;
    let wanted = order.name.as_deref().filter(|n| check_name("name", n).is_ok() && n.len() <= 30);
    for n in 1.. {
        let name = match (wanted, n) {
            (Some(w), 1) => w.to_string(),
            (Some(w), _) => format!("{w}-{n}"),
            (None, _) => random_hex()?[..8].to_string(),
        };
        let dir = threads.join(&name);
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok((name, dir, true)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("create {}: {e}", dir.display())),
        }
        let (Some(id), Some(_)) = (&order.request, wanted) else { continue };
        let first = journal::read(&dir).ok().and_then(|(t, _)| {
            t.records.into_iter().find_map(|r| if let Record::Say { request, .. } = r { Some(request) } else { None })
        });
        match first {
            Some(r) if r.as_deref() == Some(id) => return Ok((name, dir, false)),
            Some(_) => {}
            // It could be this request, just now. A folder that nobody works on is only in the way.
            None if journal::in_use(&dir) != Ok(false) => return Err("something is just being begun under that name; try again".to_string()),
            None => {}
        }
    }
    unreachable!("the numbers do not end")
}

// ---- the work ----

/// What the process that does the work says once its first record is written.
#[derive(Serialize, Deserialize)]
struct Ready {
    role: String,
    thread: String,
    after: u64,
    /// The request had been taken before, so nothing was done.
    again: bool,
}

/// Do it, here. `ready` is called once, when the words are on record or the work goes on.
fn work(order: Order, mut hear: impl FnMut(&Record) + 'static, ready: impl FnOnce(Ready) + 'static) -> Result<(), Fail> {
    let p = plan(&order)?;
    let (name, dir, fresh) = match &p.place {
        Some(place) => (place.name.clone(), place.dir.clone(), true),
        None => new_thread(&p.role, &order)?,
    };
    let answer = Ready { role: p.role.clone(), thread: name.clone(), after: p.after, again: false };
    if !fresh {
        ready(Ready { again: true, ..answer });
        return Ok(());
    }
    let go = match (&order.say, order.resend) {
        (Some(text), _) => Go::Say(text),
        (None, true) => Go::Resend,
        (None, false) => Go::Continue,
    };
    let began = Rc::new(RefCell::new(Some((ready, answer))));
    let first = Rc::clone(&began);
    let watch: Watch = Box::new(move |r| {
        if !matches!(r, Record::Open { .. } | Record::Terms(_)) {
            if let Some((ready, answer)) = first.borrow_mut().take() {
                ready(answer);
            }
        }
        hear(r);
    });
    let anchors = anchors()?;
    let extras = Extras {
        anchors: Some(&anchors),
        role: Some(&p.role),
        accept_unknown_cost: order.accept_unknown_cost,
        watch: Some(watch),
        terms: Some((p.settled.terms, p.seen)),
        by: order.by,
        piped: order.piped.clone(),
        request: order.request.clone(),
        attended: true,
    };
    let done = execute(&p.settled.cfg, &super::default_op_id(), go, Some(&dir), CrashStep::None, CancelBoundary::None, extras);
    let begun = began.borrow().is_none();
    match done {
        Ok(_) => Ok(()),
        Err(e) if e == TAKEN_ALREADY => {
            if let Some((ready, answer)) = began.borrow_mut().take() {
                ready(Ready { again: true, ..answer });
            }
            Ok(())
        }
        Err(error) if !dir.join(journal::FILE).is_file() => {
            // Nothing was recorded, so there is nothing to go on with.
            let _ = std::fs::remove_dir(&dir);
            Err(Fail { code: 2, error: one_line(&error) })
        }
        Err(error) => Err(kept(&name, &dir, &p.role, Fail { code: if begun { 1 } else { 2 }, error }, Some(p.after))),
    }
}

/// `skein __work`: the process that a window leaves behind.
pub fn worker() -> Result<i32, Fail> {
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw).map_err(|e| format!("read the order: {e}"))?;
    let order = serde_json::from_str(&raw).map_err(|e| format!("the order: {e}"))?;
    install_signal_handlers();
    let tell = |v: serde_json::Value| {
        let _ = writeln!(std::io::stdout(), "{v}");
    };
    let told = Rc::new(RefCell::new(false));
    let once = Rc::clone(&told);
    let done = work(order, |_| {}, move |r| {
        *once.borrow_mut() = true;
        tell(json!({"ready": r}));
    });
    if let (Err(f), false) = (&done, *told.borrow()) {
        tell(json!({"code": f.code, "error": f.error}));
    }
    Ok(done.err().map_or(0, |f| f.code))
}

/// Hand an order to a process that outlives this one. Returns once the words are on record.
fn leave(order: &Order) -> Result<Ready, Fail> {
    let me = std::env::current_exe().map_err(|e| format!("where am I: {e}"))?;
    let mut c = Command::new(me);
    c.arg("__work").current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    // A session of its own: no terminal can end it by going away.
    unsafe {
        c.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = c.spawn().map_err(|e| format!("start the work: {e}"))?;
    let words = serde_json::to_vec(order).map_err(|e| e.to_string())?;
    let sent = child.stdin.take().map(|mut i| i.write_all(&words));
    let mut line = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = BufReader::new(out).read_line(&mut line);
    }
    let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    if let Ok(r) = serde_json::from_value(v["ready"].clone()) {
        return Ok(r);
    }
    let error = v["error"].as_str().map(str::to_string);
    let code = v["code"].as_i64().unwrap_or(1) as i32;
    Err(Fail { code, error: error.unwrap_or_else(|| format!("the work ended before it could say anything ({sent:?}). See: skein desk")) })
}

/// Follows for the terminal, and passes a Ctrl-C on.
struct Window {
    voice: Voice,
    dir: PathBuf,
    asked: bool,
}

impl Listener for Window {
    fn hear(&mut self, _: &Thread, news: News) -> Result<(), String> {
        match news {
            News::Event { event, .. } => self.voice.event(&event),
            News::Partial { text, .. } => self.voice.partial(text),
            News::State { working: Err(e), .. } | News::State { tail: Err(e), .. } => return Err(e),
            News::State { .. } => {}
        }
        Ok(())
    }

    fn stay(&mut self) -> bool {
        if is_cancelled() && !self.asked {
            self.asked = true;
            if let Err(e) = follow::ask_to_stop(&self.dir) {
                eprintln!("{e}");
            }
        }
        true
    }
}

// ---- the command ----

/// Whether somebody else had a word in how the run after record `after` ended.
fn is_foreign(t: &Thread, after: u64) -> bool {
    t.records.iter().skip(after as usize).any(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } => m.error.is_some(),
        Record::Receipt { outcome: Outcome::Renewal { error, .. }, .. } => error.is_some(),
        _ => false,
    })
}

/// What the operator can do after a failure, from what the thread and the error say. A provider's
/// words are not searched: they would choose what Skein recommends.
fn way_on(name: &str, dir: &Path, error: &str, role: &str, after: Option<u64>) -> String {
    let flag = role_flag(role);
    let ask = format!("skein ask{flag} --thread {name}");
    let read = journal::read(dir);
    let foreign = after.is_some_and(|n| read.as_ref().map_or(true, |(t, _)| is_foreign(t, n)));
    let error = if foreign { "" } else { error };
    if error.contains("skein fork") {
        return format!("skein fork{flag} --thread {name}");
    }
    if error.contains("--accept-unknown-cost") {
        let unanswered = read.is_ok_and(|(t, _)| t.last_call_unanswered());
        let resend = if unanswered { " --resend" } else { "" };
        return format!("{ask}{resend} --accept-unknown-cost   (after checking the provider's record)");
    }
    if error.contains("belongs to ") {
        return "use the role named above".to_string();
    }
    if error.contains("stop line") {
        return "ask in a new thread, or raise stop.stop_usd in the role".to_string();
    }
    if let Some((_, route)) = error.split_once("To accept that: --route ") {
        return format!("{ask} --route {route} \"...\"");
    }
    if error.contains("--here") {
        return format!("{ask} --here \"...\"   (in the folder it is to go on in)");
    }
    if error.contains("writer_locked") {
        return format!("skein watch {name}   (it is being worked on)\n   or: skein stop {name}");
    }
    let (t, tail) = match read {
        Ok((t, tail)) => (t, Ok(tail)),
        Err(e) => (Thread::default(), Err(e)),
    };
    let ways = next_step(name, dir, role, &t, &tail);
    let lines = ways.iter().map(|(way, note)| if note.is_empty() { way.clone() } else { format!("{way}   ({note})") });
    lines.collect::<Vec<_>>().join("\n   or: ")
}

/// The same error with the way on. `after`: how many records there were before the run that
/// failed, if there was one.
fn kept(name: &str, dir: &Path, role: &str, f: Fail, after: Option<u64>) -> Fail {
    let next = clean(&way_on(name, dir, &f.error, role, after));
    Fail { error: format!("{}\nThe thread is kept. Next: {next}", one_line(&f.error)), ..f }
}

fn role_flag(role: &str) -> String {
    if role == "look" { String::new() } else { format!(" --role {role}") }
}

/// The commands that go on with a thread as it stands, each with what has to be known about it.
pub fn next_step(name: &str, dir: &Path, role: &str, t: &Thread, tail: &Result<Tail, String>) -> Vec<(String, &'static str)> {
    let old = t.terms().is_none();
    let here = if old { " --here" } else { "" };
    let where_to = if old { "in the folder it is about: this thread is from before Skein recorded that" } else { "" };
    let ask = format!("skein ask{}{here} --thread {name}", role_flag(role));
    let more = (format!("{ask} \"...\""), where_to);
    match tail {
        Ok(Tail::Torn { .. }) => vec![(format!("skein recover --thread {}", dir.display()), "removes the unfinished last record")],
        Err(_) | Ok(Tail::Corrupt { .. }) => vec![(format!("skein export --thread {}", dir.display()), "the thread is damaged; this shows what is left")],
        Ok(Tail::Clean) if t.last_call_unanswered() => vec![(format!("{ask} --resend"), "repeats the request, which may already count"), more],
        Ok(Tail::Clean) if t.next() == Next::Wait => vec![more],
        Ok(Tail::Clean) => vec![(ask, where_to), more],
    }
}

const MOST_PIPED: u64 = 1024 * 1024;

/// What comes through a pipe or from a file. A terminal, or nothing at all, gives nothing.
fn piped(wanted: bool) -> Result<Option<String>, Fail> {
    let kind = unsafe {
        let mut s: libc::stat = std::mem::zeroed();
        if libc::fstat(0, &mut s) != 0 { 0 } else { s.st_mode & libc::S_IFMT }
    };
    if ![libc::S_IFIFO, libc::S_IFREG, libc::S_IFSOCK].contains(&kind) {
        return Ok(None);
    }
    let there = |ms: i32| {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        unsafe { libc::poll(&mut p, 1, ms) != 0 }
    };
    if !wanted && !there(0) {
        return Ok(None);
    }
    if !there(3000) {
        eprintln!("waiting for the text that is being piped in; without one, add </dev/null");
    }
    let mut raw = Vec::new();
    std::io::stdin().take(MOST_PIPED + 1).read_to_end(&mut raw).map_err(|e| format!("standard input: {e}"))?;
    if raw.len() as u64 > MOST_PIPED {
        return Err("the piped text is larger than 1 MiB. Put it into a file in the folder and ask about that".into());
    }
    let text = String::from_utf8(raw).map_err(|_| "what was piped in is not text")?;
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

/// Flags as in `parse_flags`, and at most one question.
fn split_question(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let (mut flags, mut question, mut args) = (Vec::new(), None, args.iter());
    while let Some(a) = args.next() {
        if a.starts_with("--") {
            flags.push(a.clone());
            if !SWITCHES.contains(&a.as_str()) {
                flags.extend(args.next().cloned());
            }
        } else if question.replace(a.clone()).is_some() {
            return Err("more than one question; put quotes around it".to_string());
        }
    }
    Ok((flags, question.filter(|q| !q.trim().is_empty())))
}

const SWITCHES: &[&str] = &["--resend", "--accept-unknown-cost", "--here", "--detach", "--request"];

pub fn ask(args: &[String]) -> Result<i32, Fail> {
    let (flags, question) = split_question(args)?;
    let (mut vals, on) = super::parse_flags(&flags, &["--role", "--route", "--thread"], SWITCHES)?;
    if on.contains("--request") {
        return if args.len() == 1 { request() } else { Err("--request stands alone; everything else is in the request".into()) };
    }
    if question.is_some() && on.contains("--resend") {
        return Err("--resend repeats a request; ask again without it".into());
    }
    if question.is_none() && !vals.contains_key("--thread") {
        return Err(USAGE.into());
    }
    let mut order = Order {
        role: vals.remove("--role"),
        route: vals.remove("--route"),
        thread: vals.remove("--thread"),
        folder: std::env::current_dir().map_err(|e| format!("this folder: {e}"))?,
        here: on.contains("--here"),
        resend: on.contains("--resend"),
        accept_unknown_cost: on.contains("--accept-unknown-cost"),
        ..Order::default()
    };
    match question.as_deref() {
        Some("-") => {
            order.say = Some(piped(true)?.ok_or("there is no question on standard input")?);
            order.by = Some(Speaker::Piped);
        }
        Some(q) => {
            order.say = Some(q.to_string());
            order.by = Some(Speaker::Owner);
            order.piped = piped(true)?;
        }
        None if piped(false)?.is_some() => return Err("text was piped in, but there is no question to go with it".into()),
        None => {}
    }

    let p = plan(&order)?;
    let role = p.role;
    let began = Instant::now();
    let say_header = {
        let (settled, role) = (p.settled.clone(), role.clone());
        move |name: &str| {
            note(&header(&role, &settled.terms, name));
            if settled.kept_words {
                note(&format!("  the prompt of role {role} has changed since; this thread keeps the one it began with"));
            }
        }
    };
    let alone = follow::POSSIBLE && (on.contains("--detach") || std::io::stderr().is_terminal());
    let (voice, name, failed) = if alone {
        let ready = leave(&order)?;
        if on.contains("--detach") {
            say(&format!("{}\n", ready.thread))?;
            return Ok(0);
        }
        say_header(&ready.thread);
        install_signal_handlers();
        let dir = state_folder()?.join("threads").join(&role).join(&ready.thread);
        let mut window = Window { voice: Voice::new(), dir: dir.clone(), asked: false };
        let followed = follow::follow(&dir, ready.after, true, &mut window);
        let failed = match (followed, &window.voice.ending) {
            (Err(e), _) => Some(Fail { code: 1, error: format!("{e}. The work may still be going on: skein watch {}", ready.thread) }),
            (Ok(()), Some(Ending::Failed(why) | Ending::Stopped(_, why))) => Some(kept(&ready.thread, &dir, &role, Fail { code: 1, error: why.clone() }, Some(ready.after))),
            (Ok(()), _) => None,
        };
        (window.voice, Some(ready.thread), failed)
    } else {
        install_signal_handlers();
        let voice = Rc::new(RefCell::new(Voice::new()));
        let (speaking, mut teller) = (Rc::clone(&voice), Teller::default());
        let name = Rc::new(RefCell::new(None));
        let known = Rc::clone(&name);
        let hear = move |r: &Record| teller.tell(r).iter().for_each(|e| speaking.borrow_mut().event(e));
        // The name comes first: whatever happens next, it leads back here.
        let done = work(order, hear, move |r| {
            say_header(&r.thread);
            *known.borrow_mut() = Some(r.thread);
        });
        let voice = std::mem::take(&mut *voice.borrow_mut());
        let name = name.borrow().clone();
        (voice, name, done.err())
    };

    if let Some(name) = name {
        let read = journal::read(&state_folder()?.join("threads").join(&role).join(name)).ok();
        let spend = read.as_ref().and_then(|(t, _)| Spend::of(t).ok());
        if let Some(line) = voice.footer(Some(&p.settled.terms), spend, began.elapsed().as_secs_f32()) {
            note(&line);
        }
        if let (Some(s), true) = (spend, p.settled.cfg.spends_money()) {
            let (warn, _) = p.settled.cfg.stop.clone().unwrap_or_default().amounts()?;
            if !matches!(s.estimate(), Ok(Some(e)) if e < warn) {
                eprintln!("warning: this thread's spending is above {warn}, or cannot be estimated");
            }
        }
    }
    let code = match &voice.ending {
        Some(Ending::Stopped(Reason::Owner, _)) => Some(130),
        Some(Ending::Stopped(Reason::Limit, _)) => Some(4),
        _ => None,
    };
    match (failed, voice.failed) {
        (Some(f), _) => Err(Fail { code: code.unwrap_or(f.code), ..f }),
        (None, Some(error)) => Err(Fail { code: 1, error }),
        (None, None) => Ok(0),
    }
}

/// A request from a front end. The answer is one line, once the words are on record.
fn request() -> Result<i32, Fail> {
    let mut raw = String::new();
    std::io::stdin().take(MOST_PIPED * 2).read_to_string(&mut raw).map_err(|e| format!("standard input: {e}"))?;
    let r: Request = serde_json::from_str(&raw).map_err(|e| format!("the request: {e}"))?;
    if r.skein_request != 1 {
        return Err(format!("this Skein does not know version {} of a request", r.skein_request).into());
    }
    if r.id.len() != 32 || !r.id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the request needs an id of 32 hexadecimal digits".into());
    }
    let say_ = r.say.filter(|s| !s.trim().is_empty());
    if (r.thread.is_none() && (say_.is_none() || r.folder.is_none())) || (say_.is_some() && r.resend) {
        return Err("the request begins nothing: a new thread needs `say` and `folder`, and `resend` goes without words".into());
    }
    if r.folder.as_ref().is_some_and(|f| !f.is_absolute()) {
        return Err("the request needs the whole path of its folder".into());
    }
    let order = Order {
        thread: r.thread,
        name: r.name,
        folder: r.folder.unwrap_or_else(|| PathBuf::from("/")),
        by: say_.is_some().then_some(Speaker::Owner),
        say: say_,
        request: Some(r.id),
        resend: r.resend,
        ..Order::default()
    };
    let ready = leave(&order)?;
    let name = desk::name_of(&desk::find(&format!("{}:{}", ready.role, ready.thread), None)?)?;
    say(&format!("{}\n", json!({"skein_started": 1, "thread": name, "again": ready.again})))?;
    Ok(0)
}

/// `skein again NAME`: the same as `ask --thread NAME`.
pub fn again(args: &[String]) -> Result<i32, Fail> {
    let (name, rest) = args.split_first().filter(|(n, _)| !n.starts_with('-')).ok_or("usage: skein again NAME [--resend]")?;
    if rest.iter().any(|a| a != "--resend") {
        return Err("usage: skein again NAME [--resend]".into());
    }
    ask(&[&["--thread".to_string(), name.clone()], rest].concat())
}

pub fn fork(args: &[String]) -> Result<i32, Fail> {
    let (vals, _) = super::parse_flags(args, &["--thread", "--role", "--to"], &[])?;
    let thread = vals.get("--thread").ok_or(USAGE)?;
    if let Some(to) = vals.get("--to") {
        if vals.contains_key("--role") {
            return Err("conflicting flags: --to is for threads of `skein run`, which have no role".into());
        }
        let from = Path::new(thread);
        if !from.join(journal::FILE).is_file() {
            return Err(format!("there is no thread in {thread:?}").into());
        }
        if let Some(own) = journal::read(from)?.0.role() {
            return Err(format!("this thread belongs to role {own:?}; fork it by name, without --to").into());
        }
        let to = Path::new(to);
        DirBuilder::new().mode(0o700).create(to).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("{to:?} already exists; name a new folder"),
            _ => format!("create {to:?}: {e}"),
        })?;
        Journal::fork(from, to).inspect_err(|_| {
            // Only if nothing was written, so that the same command can be tried again.
            let _ = std::fs::remove_dir(to);
        })?;
        say(&format!("{}\n", to.display()))?;
        return Ok(0);
    }
    let from = desk::find(thread, vals.get("--role").map(String::as_str))?;
    // Checked first: a copy in the folder of another role would only make a fork nobody can use.
    let (t, _) = journal::read(&from.dir)?;
    if t.role() != Some(&from.role) {
        return Err(format!("this thread belongs to role {:?}; fork it there", t.role().unwrap_or("none")).into());
    }
    let (name, to, _) = new_thread(&from.role, &Order::default())?;
    Journal::fork(&from.dir, &to)?;
    say(&format!("{name}\n"))?;
    Ok(0)
}
