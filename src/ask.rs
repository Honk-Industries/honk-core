//! `skein ask`: a question about a folder, answered in the terminal (`ADR-0008`).
//!
//! In a terminal this process forks: the child works in a session of its own and the parent only
//! follows it, so closing the window ends the following and not the work. Without one, both are
//! the same process and end together, as scripts expect. Either way it goes through `work`.

use crate::desk;
use crate::voice::{clean, header, note, one_line, say, Ending, Voice};
use skein::durability::random_hex;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, TAKEN_ALREADY};
use skein::events::{Reason, Teller};
use skein::follow::{self, Listener, News};
use skein::frame::Tail;
use skein::interrupt::{install_signal_handlers, is_cancelled};
use skein::journal::{self, Journal, Next, Outcome, Record, Speaker, Thread, Watch};
use skein::role::check_name;
use skein::spend::Spend;
use skein::terms::{Route, Settled, Terms, Way, Wish};
use std::cell::RefCell;
use std::fs::DirBuilder;
use std::fs::File;
use std::io::{IsTerminal, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

pub const USAGE: &str = "\
Usage: skein ask [options] \"question\"
  --role <name>     default: look
  --route <name>    one of the role's routes, from now on in this thread; default: its first
  --thread <name>   go on with an earlier thread; without a question, finish what was interrupted
  --here            take this folder and the role as it is now, instead of what the thread began with
  --detach          print the thread's name and leave the work running
  --name <name>     what to call a new thread. The same question by the same name is asked once
  --after <record>  only if nothing has happened in the thread since that record
  --resend          allow repeating a request that may already have been paid for
  --accept-unknown-cost   go on although an earlier cost is unknown and cannot be estimated
  Piped text goes along with the question. `skein ask -` reads the question itself from the pipe.
  What starts with a dash is a flag; after `--` it can be the question.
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

  Also: skein run | inspect | export | recover | version, see README.md

Roles and routes are files in ~/.config/skein. Threads are kept in ~/.local/state/skein.";

/// An error and the exit code that goes with it.
#[derive(Debug)]
pub struct Fail {
    pub code: i32,
    pub error: String,
}

/// Usage or settings: nothing was begun. It may quote a file or a thread, so it stays on its line.
impl From<String> for Fail {
    fn from(error: String) -> Self {
        Self { code: 2, error: one_line(&error) }
    }
}

impl From<&'static str> for Fail {
    fn from(error: &'static str) -> Self {
        Self { code: 2, error: error.to_string() }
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

/// What he asks for.
#[derive(Default)]
struct Order {
    role: Option<String>,
    route: Option<String>,
    /// An earlier thread. Otherwise a new one is begun.
    thread: Option<String>,
    /// What to call a new one.
    name: Option<String>,
    /// How many records it had when he asked. The same request is not carried out twice.
    after: Option<u64>,
    /// Where he stands.
    folder: PathBuf,
    here: bool,
    say: Option<String>,
    by: Option<Speaker>,
    piped: Option<String>,
    resend: bool,
    accept_unknown_cost: bool,
}

/// Where the work happens and what it goes by.
struct Plan {
    /// For a new thread, a folder that was made for it.
    place: desk::Place,
    settled: Settled,
    /// What the thread went by when this was worked out.
    seen: Option<Terms>,
    /// How many records it had.
    after: u64,
    /// The very same was asked before, so nothing is left to do.
    taken: bool,
}

/// Changes nothing, except that a new thread gets its folder.
fn plan(order: &Order) -> Result<Plan, Fail> {
    let wish = Wish { route: order.route.as_deref(), here: order.here };
    let config = config()?;
    let say = order.say.as_deref().map(|text| (text, order.piped.as_deref()));
    let Some(name) = &order.thread else {
        let role = order.role.clone().unwrap_or_else(|| "look".to_string());
        let settled = Terms::first(&config, &role, wish, &order.folder)?;
        let place = new_thread(&role, order.name.as_deref())?;
        // Where the folder was there before, this is either the same request again or another
        // thread. Whatever is decided here is decided once more by whoever holds the lock.
        let (t, _) = journal::read(&place.dir).unwrap_or((Thread::default(), Tail::Clean));
        let taken = t.has_taken(0, say).map_err(|_| format!("there is another thread by the name of {}; nothing was sent", place.name))?;
        return Ok(Plan { place, settled, seen: None, after: 0, taken });
    };
    let place = desk::find(name, order.role.as_deref())?;
    let stays = |f: Fail, why: Why| kept(&place.name, &place.dir, &place.role, f, why);
    let kept = |error: String| stays(error.into(), Why::Quoted);
    let (t, tail) = journal::read(&place.dir).map_err(&kept)?;
    match tail {
        Tail::Clean => {}
        Tail::Torn { detail, .. } => return Err(kept(format!("unfinished last record (run `skein recover`): {detail}"))),
        Tail::Corrupt { detail, .. } => return Err(kept(format!("refused_corruption: {detail}"))),
    }
    if t.role() != Some(&place.role) {
        return Err(stays(format!("this thread belongs to role {:?}", t.role().unwrap_or("none")).into(), Why::Role));
    }
    let taken = match order.after {
        Some(after) => t.has_taken(after, say).map_err(&kept)?,
        None => false,
    };
    let settled = Terms::next(t.terms(), &config, &place.role, wish, &order.folder).map_err(|r| stays(r.error.into(), Why::Terms(r.way)))?;
    Ok(Plan { settled, seen: t.terms().cloned(), after: t.records.len() as u64, place, taken })
}

/// A folder for a new thread. Without a name, one that did not exist before.
fn new_thread(role: &str, wanted: Option<&str>) -> Result<desk::Place, String> {
    let threads = threads(role)?;
    if let Some(name) = wanted {
        check_name("name", name)?;
    }
    loop {
        let name = match wanted {
            Some(n) => n.to_string(),
            None => random_hex()?[..8].to_string(),
        };
        let dir = threads.join(&name);
        match DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("create {}: {e}", dir.display())),
            Err(_) if wanted.is_none() => {}
            _ => return Ok(desk::Place { role: role.to_string(), name, dir }),
        }
    }
}

// ---- the work ----

/// Do it, here. `ready` is called once, when the words are on record or the work goes on.
fn work(p: Plan, order: &Order, mut hear: impl FnMut(&Record) + 'static, ready: impl FnOnce() + 'static) -> Result<(), Fail> {
    let desk::Place { role, name, dir } = &p.place;
    let go = match (&order.say, order.resend) {
        (Some(text), _) => Go::Say(text),
        (None, true) => Go::Resend,
        (None, false) => Go::Continue,
    };
    let began = Rc::new(RefCell::new(Some(ready)));
    let first = Rc::clone(&began);
    let watch: Watch = Box::new(move |r| {
        if !matches!(r, Record::Open { .. } | Record::Terms(_)) {
            if let Some(ready) = first.borrow_mut().take() {
                ready();
            }
        }
        hear(r);
    });
    let anchors = anchors()?;
    let extras = Extras {
        anchors: Some(&anchors),
        role: Some(role),
        accept_unknown_cost: order.accept_unknown_cost,
        watch: Some(watch),
        terms: Some((p.settled.terms, p.seen)),
        by: order.by,
        piped: order.piped.clone(),
        after: order.after,
        attended: true,
    };
    let done = execute(&p.settled.cfg, &super::default_op_id(), go, Some(dir), CrashStep::None, CancelBoundary::None, extras);
    let begun = began.borrow().is_none();
    match done {
        Ok(_) => Ok(()),
        Err(e) if e == TAKEN_ALREADY => {
            if let Some(ready) = began.borrow_mut().take() {
                ready();
            }
            Ok(())
        }
        Err(error) if !dir.join(journal::FILE).is_file() => {
            // Nothing was recorded, so there is nothing to go on with.
            let _ = std::fs::remove_dir(dir);
            Err(Fail { code: 2, error: one_line(&error) })
        }
        Err(error) => Err(kept(name, dir, role, Fail { code: if begun { 1 } else { 2 }, error }, Why::Run { after: p.after })),
    }
}

/// Leave the work to a child that outlives this process. Returns once the words are on record.
///
/// The child goes on without `exec`. That is sound because nothing before this starts a thread and
/// Skein uses no system framework, only the C library. It takes its locks itself: the one that
/// names the worker is not inherited, and must name the child.
fn leave(p: Plan, order: &Order) -> Result<(), Fail> {
    let oops = |what: &str| Fail { code: 2, error: format!("{what}: {}", std::io::Error::last_os_error()) };
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn pthread_is_threaded_np() -> libc::c_int;
        }
        debug_assert_eq!(unsafe { pthread_is_threaded_np() }, 0, "a thread was started before the fork");
    }
    let mut ends = [0; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(oops("start the work"));
    }
    let (mut hears, tells) = unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) };
    // What is still in a buffer would be written twice.
    let _ = std::io::stdout().flush();
    match unsafe { libc::fork() } {
        -1 => Err(oops("start the work")),
        0 => {
            drop(hears);
            // Whatever happens in here, the parent's part of the program is never returned to.
            let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let done = settle_down(&tells).and_then(|()| {
                    let mut ready = tells.try_clone().map_err(|e| Fail::from(e.to_string()))?;
                    unsafe { libc::fcntl(ready.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
                    work(p, order, |_| {}, move || drop(ready.write_all(b"+")))
                });
                if let Err(f) = &done {
                    // Nobody reads this if the words were on record already.
                    let _ = (&tells).write_all(format!("{} {}", f.code, f.error).as_bytes());
                }
                done.map_or_else(|f| f.code, |()| 0)
            }));
            unsafe { libc::_exit(code.unwrap_or(101)) }
        }
        _ => {
            drop(tells);
            let mut first = [0];
            if matches!(hears.read(&mut first), Ok(1)) && first == *b"+" {
                return Ok(());
            }
            let mut rest = String::new();
            let _ = hears.read_to_string(&mut rest);
            let all = format!("{}{rest}", first[0] as char);
            let (code, error) = all.split_once(' ').and_then(|(c, e)| Some((c.parse().ok()?, e.to_string()))).unwrap_or((1, "the work ended before it could say anything. See: skein desk".to_string()));
            Err(Fail { code, error })
        }
    }
}

/// A session of its own, so that no terminal can end the work by going away, and nothing of the
/// caller's held open: a program that reads what this command prints must see it end.
fn settle_down(tells: &File) -> Result<(), Fail> {
    // Skein has nothing open here except `tells`. The rest came from whoever started it.
    let open: Vec<i32> = std::fs::read_dir("/dev/fd")
        .map_err(|e| format!("/dev/fd: {e}"))?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    for fd in open.into_iter().filter(|&fd| fd > 2 && fd != tells.as_raw_fd()) {
        unsafe { libc::close(fd) };
    }
    let null = File::options().read(true).write(true).open("/dev/null").map_err(|e| format!("/dev/null: {e}"))?;
    let done = unsafe {
        libc::fcntl(tells.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        libc::setsid() >= 0 && (0..3).all(|fd| libc::dup2(null.as_raw_fd(), fd) >= 0) && libc::chdir(c"/".as_ptr()) == 0
    };
    if !done {
        return Err(format!("start the work: {}", std::io::Error::last_os_error()).into());
    }
    install_signal_handlers();
    Ok(())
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

/// What went wrong, as far as it decides what to do next.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// The run after this record. Skein's own errors say at their beginning what they are.
    Run { after: u64 },
    /// It quotes the thread, so what it says decides nothing.
    Quoted,
    Role,
    Terms(Way),
}

/// What the operator can do after a failure. Words of a provider or a thread are not searched: they
/// would choose what Skein recommends.
fn way_on(name: &str, dir: &Path, error: &str, role: &str, why: Why) -> String {
    let flag = role_flag(role);
    let ask = format!("skein ask{flag} --thread {name}");
    let read = journal::read(dir);
    let error = match why {
        Why::Role => return "use the role named above".to_string(),
        Why::Terms(Way::Here) => return format!("{ask} --here \"...\"   (in the folder it is to go on in)"),
        Why::Terms(Way::Route) => {
            // It is among the role's routes, or it would have failed before.
            let route = read.as_ref().ok().and_then(|(t, _)| t.terms()).map_or("NAME", |t| &t.route.name);
            return format!("{ask} --route {route} \"...\"");
        }
        Why::Run { after } if read.as_ref().is_ok_and(|(t, _)| !is_foreign(t, after)) => error,
        Why::Run { .. } | Why::Quoted | Why::Terms(Way::Settings) => "",
    };
    // Files that belong to a copy as well cannot be written, but they can be copied.
    if error.starts_with("this is a copy of the thread") || error.starts_with("live: ") {
        return format!("skein fork{flag} --thread {name}");
    }
    if error.starts_with("stopped: ") && error.contains("stop line") {
        return "ask in a new thread, or raise stop.stop_usd in the role".to_string();
    }
    if error.starts_with("writer_locked") {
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

/// The same error with the way on.
fn kept(name: &str, dir: &Path, role: &str, f: Fail, why: Why) -> Fail {
    let next = clean(&way_on(name, dir, &f.error, role, why));
    Fail { error: format!("{}\nThe thread is kept. Next: {next}", one_line(&f.error)), ..f }
}

fn role_flag(role: &str) -> String {
    if role == "look" { String::new() } else { format!(" --role {role}") }
}

/// The commands that go on with a thread as it stands, each with what has to be known about it.
pub fn next_step(name: &str, dir: &Path, role: &str, t: &Thread, tail: &Result<Tail, String>) -> Vec<(String, &'static str)> {
    // Without the flag the engine would refuse (`Spend::may_go_on`).
    let cannot_estimate = |route: &Route| route.spends_money() && Spend::of(t).is_ok_and(|s| s.estimate() == Ok(None));
    let (flag, first) = match t.terms() {
        None => (" --here", "in the folder it is about: this thread is from before Skein recorded that"),
        Some(terms) if cannot_estimate(&terms.route) => (" --accept-unknown-cost", "an earlier cost is unknown: check the provider's record first"),
        Some(_) => ("", ""),
    };
    let ask = format!("skein ask{}{flag} --thread {name}", role_flag(role));
    let more = (format!("{ask} \"...\""), first);
    match tail {
        Ok(Tail::Torn { .. }) => vec![(format!("skein recover --thread {}", dir.display()), "removes the unfinished last record")],
        Err(_) | Ok(Tail::Corrupt { .. }) => vec![(format!("skein export --thread {}", dir.display()), "the thread is damaged; this shows what is left")],
        Ok(Tail::Clean) if t.last_call_unanswered() => vec![(format!("{ask} --resend"), "repeats the request, which may already count"), more],
        Ok(Tail::Clean) if t.next() == Next::Wait => vec![more],
        Ok(Tail::Clean) => vec![(ask, first), more],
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

/// Flags as in `parse_flags`, and at most one question. What starts with a dash is never the
/// question, except a lone `-` or what follows `--`: a typo must not be sent and paid for.
fn split_question(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let (mut flags, mut question, mut args, mut ended) = (Vec::new(), None, args.iter(), false);
    while let Some(a) = args.next() {
        if !ended && a == "--" {
            ended = true;
        } else if !ended && a.len() > 1 && a.starts_with('-') {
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

const SWITCHES: &[&str] = &["--resend", "--accept-unknown-cost", "--here", "--detach", "--typed"];

pub fn ask(args: &[String]) -> Result<i32, Fail> {
    let (flags, question) = split_question(args)?;
    let (mut vals, on) = super::parse_flags(&flags, &["--role", "--route", "--thread", "--name", "--after"], SWITCHES)?;
    if question.is_some() && on.contains("--resend") {
        return Err("--resend repeats a request; ask again without it".into());
    }
    if question.is_none() && !vals.contains_key("--thread") {
        return Err(USAGE.into());
    }
    let old = vals.contains_key("--thread");
    if (old && vals.contains_key("--name")) || (!old && vals.contains_key("--after")) {
        return Err("--name is for a new thread, and --after for an earlier one".into());
    }
    if on.contains("--typed") && question.as_deref() != Some("-") {
        return Err("--typed goes with `-`, for words the owner typed elsewhere".into());
    }
    let after = vals.remove("--after").map(|n| n.parse().map_err(|_| format!("--after takes the number of a record, not {n:?}"))).transpose()?;
    let mut order = Order {
        role: vals.remove("--role"),
        route: vals.remove("--route"),
        thread: vals.remove("--thread"),
        // A new thread has no records yet.
        after: after.or(vals.contains_key("--name").then_some(0)),
        name: vals.remove("--name"),
        folder: std::env::current_dir().map_err(|e| format!("this folder: {e}"))?,
        here: on.contains("--here"),
        resend: on.contains("--resend"),
        accept_unknown_cost: on.contains("--accept-unknown-cost"),
        ..Order::default()
    };
    match question.as_deref() {
        Some("-") => {
            order.say = Some(piped(true)?.ok_or("there is no question on standard input")?);
            order.by = Some(if on.contains("--typed") { Speaker::Owner } else { Speaker::Piped });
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
    let (settled, desk::Place { role, name, dir }) = (p.settled.clone(), p.place.clone());
    if p.taken {
        // Asked before, and it had its effect then.
        return say(&format!("{}\n", desk::name_of(&p.place)?)).map(|()| 0).map_err(Fail::from);
    }
    let began = Instant::now();
    let say_header = {
        let (settled, role, name) = (settled.clone(), role.clone(), name.clone());
        move || {
            note(&header(&role, &settled.terms, &name));
            if settled.kept_words {
                note(&format!("  the prompt of role {role} has changed since; this thread keeps the one it began with"));
            }
        }
    };
    let alone = follow::POSSIBLE && (on.contains("--detach") || std::io::stderr().is_terminal());
    let (voice, failed) = if alone {
        let (place, after) = (p.place.clone(), p.after);
        leave(p, &order)?;
        if on.contains("--detach") {
            say(&format!("{}\n", desk::name_of(&place)?))?;
            return Ok(0);
        }
        say_header();
        install_signal_handlers();
        let mut window = Window { voice: Voice::new(), dir: dir.clone(), asked: false };
        let followed = follow::follow(&dir, after, true, &mut window);
        let failed = match (followed, &window.voice.ending) {
            (Err(e), _) => Some(Fail { code: 1, error: format!("{e}. The work may still be going on: skein watch {name}") }),
            (Ok(()), Some(Ending::Failed(why) | Ending::Stopped(_, why))) => Some(kept(&name, &dir, &role, Fail { code: 1, error: why.clone() }, Why::Run { after })),
            (Ok(()), _) => None,
        };
        (window.voice, failed)
    } else {
        install_signal_handlers();
        let voice = Rc::new(RefCell::new(Voice::new()));
        let (speaking, mut teller) = (Rc::clone(&voice), Teller::default());
        let hear = move |r: &Record| teller.tell(r).iter().for_each(|e| speaking.borrow_mut().event(e));
        // The name comes first: whatever happens next, it leads back here.
        let done = work(p, &order, hear, say_header);
        let voice = std::mem::take(&mut *voice.borrow_mut());
        (voice, done.err())
    };

    // Nothing to add up if nothing was begun.
    if let Ok((t, _)) = journal::read(&dir) {
        let spend = Spend::of(&t).ok();
        if let Some(line) = voice.footer(Some(&settled.terms), spend, began.elapsed().as_secs_f32()) {
            note(&line);
        }
        if let (Some(s), true) = (spend, settled.cfg.spends_money()) {
            let (warn, _) = settled.cfg.stop.clone().unwrap_or_default().amounts()?;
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
    let to = new_thread(&from.role, None)?;
    Journal::fork(&from.dir, &to.dir)?;
    say(&format!("{}\n", to.name))?;
    Ok(0)
}
