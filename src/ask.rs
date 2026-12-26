//! `skein ask`, `reply`, `retry` and `fork`: what begins work on a thread.
//!
//! This process forks: the child works in a session of its own and the parent only follows it, so
//! that closing the terminal ends the following and not the work.

use crate::desk::{self, Place};
use crate::setup;
use crate::voice::{self, clean, header, note, one_line, say, Ending, Voice};
use crate::Given;
use serde_json::{json, Value};
use skein::config::{Billing, RouteConfig};
use skein::context::Context;
use skein::durability::random_hex;
use skein::engine::{execute, CancelBoundary, CrashStep, Extras, Go, TAKEN_ALREADY};
use skein::events::{plain, Reason};
use skein::exec::View;
use skein::follow::{self, Listener, News};
use skein::frame::Tail;
use skein::helpers::{self, Errand};
use skein::interrupt::{install_signal_handlers, is_cancelled};
use skein::journal::{self, Effect, Journal, Next, Outcome, Record, Speaker, Thread, Watch, Why};
use skein::money::BillingOutcome;
use skein::name::slug;
use skein::notes::{self, Note};
use skein::picture::{Picture, TOKENS};
use skein::role::{self, check_name, short};
use skein::spend::Spend;
use skein::terms::{pin, Helper, Route, Settled, Terms, Wish, UNPINNED};
use std::cell::{OnceCell, RefCell};
use std::fmt;
use std::fs::DirBuilder;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An error, the exit code that goes with it, and a command that helps.
#[derive(Debug)]
pub struct Fail {
    pub code: i32,
    pub error: String,
    pub hint: Option<String>,
}

impl Fail {
    pub fn failed(error: impl Into<String>) -> Self {
        Self { code: 1, error: error.into(), hint: None }
    }

    /// A command that works as it stands: nothing in it is left for him to fill in.
    pub fn hint(self, command: impl Into<String>) -> Self {
        Self { hint: Some(command.into()), ..self }
    }
}

/// Usage or settings: nothing was sent.
impl From<String> for Fail {
    fn from(error: String) -> Self {
        Self { code: 2, error, hint: None }
    }
}

impl From<&str> for Fail {
    fn from(error: &str) -> Self {
        error.to_string().into()
    }
}

impl fmt::Display for Fail {
    /// One line, whatever it quotes. Only Skein's own words may recommend something.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "skein: {}", one_line(plain(&self.error)).replace("; try:", ", try:"))?;
        self.hint.as_ref().map_or(Ok(()), |h| write!(f, "; try: {h}"))
    }
}

pub fn home() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok().filter(|h| Path::new(h).is_absolute());
    Ok(PathBuf::from(home.ok_or("HOME is not set to a folder")?))
}

pub fn state_folder() -> Result<PathBuf, String> {
    Ok(home()?.join(".local/state/skein"))
}

// ---- an order ----

/// What he asks for.
#[derive(Default)]
struct Order {
    role: Option<String>,
    route: Option<String>,
    effort: Option<String>,
    /// An earlier thread. Otherwise a new one is begun.
    thread: Option<String>,
    /// What to call a new one.
    name: Option<String>,
    /// How many records it had when he asked. The same request is not carried out twice.
    after: Option<u64>,
    /// Where he stands, or where the thread is to go on.
    folder: PathBuf,
    /// It is to go on in that folder.
    moves: bool,
    /// None: finish what was begun.
    say: Option<String>,
    by: Option<Speaker>,
    piped: Option<String>,
    pictures: Vec<Picture>,
    accept_unknown_cost: bool,
    detach: bool,
    /// Who has not seen the thread, and what the price is now, as the application showed it to him.
    told: Vec<String>,
    /// Another model sent it, and waits.
    errand: Option<Errand>,
    /// Helpers that work on it first, each a route or that and a task.
    with: Vec<String>,
}

/// Where the work happens and what it goes by.
struct Plan {
    /// For a new thread, a folder that was made for it.
    place: Place,
    settled: Settled,
    /// What the thread went by when this was worked out.
    seen: Option<Terms>,
    /// How many records it had.
    after: u64,
    /// The very same was asked before, so nothing is left to do.
    taken: bool,
    /// Who is sent the thread for the first time, if others were sent it before.
    stranger: Option<String>,
    /// What it costs now, if that is not what the last request here went out at.
    dearer: Option<String>,
    /// What it holds without the new words.
    context: Context,
}

/// Before the first question there may be no settings at all, or none that came with a later version.
fn no_role_yet(config: &Path, role: &str, here: &Path) -> Result<(), Fail> {
    check_name("role", role)?;
    if role::all(config, here).iter().any(|r| r == role) {
        return Ok(());
    }
    // `config` writes this one, unless another role may change files.
    let is_ours = role == "edit" && !setup::may_change(config);
    let file = config.join("roles").join(format!("{role}.json"));
    let hint = if config.join("roles/look.json").exists() && !is_ours { "skein role" } else { "skein config" };
    Err(Fail::from(format!("there is no role {role:?} yet: {} is missing", short(&file))).hint(hint))
}

/// Changes nothing, except that a new thread gets its folder and that a record which a crash cut
/// short is removed from an old one.
fn plan(order: &Order) -> Result<Plan, Fail> {
    let errand = order.errand.as_ref();
    let helper = errand.map(|e| match (e.web || e.search, e.changes) {
        (true, _) => Helper::Outside { web: e.web, search: e.search },
        (_, true) => Helper::Changes,
        (_, false) => Helper::Reads,
    });
    let wish = Wish { route: order.route.as_deref(), effort: order.effort.as_deref(), here: order.moves, helper };
    let config = home()?.join(".config/skein");
    let say = order.say.as_deref().map(|text| (text, order.piped.as_deref(), order.pictures.as_slice()));
    let Some(name) = &order.thread else {
        let role = order.role.as_deref().unwrap_or("look");
        no_role_yet(&config, role, &order.folder)?;
        let settled = Terms::first(&config, role, wish, &order.folder).map_err(|e| {
            // Another one may be ready. It may also cost money, so he is only told where to look.
            let all = if order.route.is_none() { choices(None, Some(role), None) } else { Ok(Vec::new()) };
            let other = all.is_ok_and(|a| a.iter().any(|r| r["trouble"].is_null()));
            let list = if role == "look" { "skein model".to_string() } else { format!("skein model -r {role}") };
            if other {
                Fail::from(e).hint(list)
            } else {
                e.into()
            }
        })?;
        may_send(&config, role, order, &settled)?;
        let place = match (&order.name, order.after) {
            _ if errand.is_some() => helper_place(errand)?,
            (Some(name), after) => named_thread(role, name, after.is_some())?,
            (None, _) => fresh_thread(role, &slug(order.say.as_deref().unwrap_or(""), 24))?,
        };
        // Where the folder was there before, this is either the same request again or another
        // thread. Whatever is decided here is decided once more by whoever holds the lock.
        let (t, _) = journal::read(&place.dir).unwrap_or((Thread::default(), Tail::Clean));
        let taken = t.has_taken(0, say).map_err(|_| taken_name(&place.name))?;
        let mut context = Context::default();
        context.take(&Record::Terms(settled.terms.clone()));
        return Ok(Plan { place, settled, seen: None, after: 0, taken, stranger: None, dearer: None, context });
    };
    let place = desk::find(name)?;
    if place.role.is_empty() {
        return Err(Fail::from("this thread belongs to no role, so it can only be shown")
            .hint(format!("skein show {}", place.typed())));
    }
    if place.path.is_some() {
        return Err(
            Fail::from("this thread is not where Skein keeps threads").hint(format!("skein fork {}", place.typed()))
        );
    }
    let refused = |error: String| kept(&place, error.into(), false);
    let (mut t, mut tail) = journal::read(&place.dir).map_err(refused)?;
    if matches!(tail, Tail::Torn { .. }) {
        journal::recover(&place.dir).map_err(refused)?;
        (t, tail) = journal::read(&place.dir).map_err(refused)?;
    }
    if let Tail::Corrupt { detail, .. } | Tail::Torn { detail, .. } = tail {
        return Err(refused(format!("the thread is damaged: {detail}")));
    }
    if t.role() != Some(&place.role) {
        return Err(refused(format!("this thread belongs to role {:?}", t.role().unwrap_or("none"))));
    }
    let taken = match order.after {
        Some(after) => t.has_taken(after, say).map_err(refused)?,
        None => false,
    };
    // One that was sent to do a part stays what it was, whoever speaks to it.
    // A copy of one that read the web also goes on without his files.
    let stays = |t: &&Terms| t.outside() || helpers::lead(&place.dir).is_some();
    let helper = t.terms().filter(stays).map(Helper::of);
    let wish = Wish { helper, ..wish };
    let settled = Terms::next(t.terms(), &config, &place.role, wish, &order.folder).map_err(|e| {
        // A project's role can go with a branch. A copy goes on in the one of his that it was like.
        match t.terms().and_then(|t| Some((t.origin.as_ref()?, Path::new(&t.folder)))) {
            Some((o, folder)) if !role::all(&config, folder).contains(&place.role) => {
                Fail::from(e).hint(format!("skein fork -r {} {}", o.like, place.typed()))
            }
            _ => refused(e),
        }
    })?;
    may_send(&config, &place.role, order, &settled)?;
    let stranger = stranger(&t, &settled.terms.route);
    let dearer = new_price(&t, &settled.cfg.route);
    // The application has shown who that is, and what it costs, or nothing is sent. The shell says it
    // on the way.
    let untold = |what: &&String| order.after.is_some() && !taken && !order.told.contains(what);
    if let Some(what) = dearer.as_ref().filter(untold) {
        return Err(format!("{what}; nothing was sent").into());
    }
    if let Some(who) = stranger.as_ref().filter(untold) {
        return Err(format!("{who} has not seen this thread and would be sent all of it; nothing was sent").into());
    }
    let context = Context::of(&t);
    Ok(Plan {
        settled,
        seen: t.terms().cloned(),
        after: t.records.len() as u64,
        place,
        taken,
        stranger,
        dearer,
        context,
    })
}

/// Said before anything is on record, and not by each helper once it is sent.
fn may_send(config: &Path, role: &str, order: &Order, settled: &Settled) -> Result<(), Fail> {
    if order.with.is_empty() {
        return Ok(());
    }
    if order.with.len() > helpers::MOST {
        return Err(format!("-w names more than {} helpers", helpers::MOST).into());
    }
    if settled.cfg.view.is_none() || settled.cfg.helper {
        let who =
            if settled.cfg.helper { "a helper".to_string() } else { format!("role {role:?}, which sees no files,") };
        return Err(format!("{who} sends no helpers").into());
    }
    let all = role::routes(config, role, Path::new(&settled.terms.folder))?;
    let named: Vec<_> = order.with.iter().map(|w| helpers::named(w)).collect();
    if !order.pictures.is_empty() && named.iter().any(|(_, task)| task.is_none()) {
        return Err("a helper is sent words and no pictures; give each a task of its own (-w ROUTE:TASK)".into());
    }
    match named.iter().map(|n| n.0).find(|m| !all.iter().any(|r| r == m)) {
        Some(m) => Err(format!("role {role:?} may not use route {m:?}, only: {}", all.join(", ")).into()),
        None => Ok(()),
    }
}

/// Whoever answers from now on, if the thread was sent to others and never to him.
pub fn stranger(t: &Thread, new: &Route) -> Option<String> {
    let (mut route, mut sent, mut knows) = (None, false, Vec::new());
    for r in &t.records {
        match r {
            Record::Terms(t) => route = Some(&t.route),
            Record::Intent { effect: Effect::Model(m), .. } => {
                sent = true;
                if m.base_url == new.base_url {
                    knows.push(route.map_or(&[][..], |r| &r.providers));
                }
            }
            _ => {}
        }
    }
    // A route that names nobody was seen only by whoever answers for routes that name nobody.
    let known = match new.providers.as_slice() {
        [] => knows.iter().any(|k| k.is_empty()),
        named => named.iter().all(|p| knows.iter().any(|k| k.contains(p))),
    };
    (sent && !known).then(|| new.provider())
}

/// What to say if the route file names another price than the one that stood there when this very
/// model was last asked here. What was paid for then is on record as it was.
pub fn new_price(t: &Thread, new: &RouteConfig) -> Option<String> {
    let now = new.price.as_ref()?;
    let was = t.records.iter().rev().find_map(|r| match r {
        Record::Intent { effect: Effect::Model(m), .. }
            if m.base_url == new.base_url
                && m.params["model"] == new.model
                && m.params["provider"]["only"].as_array().map_or(0, Vec::len) == new.provider_only.len()
                && new.provider_only.iter().enumerate().all(|(i, p)| m.params["provider"]["only"][i] == **p) =>
        {
            m.price.as_ref()
        }
        _ => None,
    })?;
    let differs = !was.costs_the_same(now);
    differs.then(|| {
        format!("the price has changed since the last request here, from {} to {}", was.amounts(), now.amounts())
    })
}

// ---- a place for a new thread ----

fn taken_name(name: &str) -> Fail {
    Fail::from(format!("there is already a thread called {name}")).hint(format!("skein show {name}"))
}

/// Its folder, and whether it was not there before.
fn make_folder(role: &str, name: &str) -> Result<(Place, bool), Fail> {
    check_name("role", role)?;
    check_name("name", name)?;
    let threads = state_folder()?.join("threads").join(role);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&threads)
        .map_err(|e| format!("create {}: {e}", threads.display()))?;
    let dir = threads.join(name);
    let new = match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(format!("create {}: {e}", dir.display()).into()),
    };
    Ok((Place { role: role.to_string(), name: name.to_string(), dir, path: None }, new))
}

/// In the folder of whoever sends it.
fn helper_place(errand: Option<&Errand>) -> Result<Place, Fail> {
    let e = errand.ok_or("nobody sent this helper")?;
    check_name("name", &e.name)?;
    let dir = helpers::place(&e.lead, &e.name);
    let made = DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    made.map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(Place { role: e.role.clone(), name: helpers::called(&dir), dir, path: None })
}

/// By the name he gave. `again`: the application may be asking the same once more, and then the
/// thread is there already.
fn named_thread(role: &str, name: &str, again: bool) -> Result<Place, Fail> {
    if !again && desk::places()?.iter().any(|p| p.name == name) {
        return Err(taken_name(name));
    }
    Ok(make_folder(role, name)?.0)
}

/// By a name nobody has yet: this one, or with a number.
fn fresh_thread(role: &str, base: &str) -> Result<Place, Fail> {
    let base = &base[..base.len().min(34)];
    let all = desk::places()?;
    for n in 1.. {
        let name = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
        if !all.iter().any(|p| p.name == name) {
            if let (place, true) = make_folder(role, &name)? {
                return Ok(place);
            }
        }
    }
    unreachable!("there is always another number")
}

// ---- the work ----

/// Do it, here, and then whatever he said meanwhile. `ready` is called once, when the words are on
/// record or the work goes on.
fn work(
    p: Plan,
    order: &Order,
    hear: impl FnMut(&Record) + 'static,
    ready: impl FnOnce() + 'static,
) -> Result<(), Fail> {
    let place = p.place.clone();
    let mut live = OnceCell::new();
    let mut more = turn(p, order, &live, hear, ready)?;
    while more && !is_cancelled() {
        if notes::waiting(&place.dir, None).is_empty() {
            // Once more after giving it back: whoever left a note before that saw a worker.
            drop(live.take());
            if notes::waiting(&place.dir, None).is_empty() {
                break;
            }
        }
        more = match next_question(&place, &live) {
            // What waited was on record already. Something else can have come since.
            Err(f) if f.error == skein::engine::NOTHING => true,
            Err(f) if !notes::waiting(&place.dir, None).is_empty() => {
                // Nobody is there to be told, so the thread says why it was not asked.
                let detail = f.error;
                let _ = Journal::open_existing(&place.dir, Some(&place.role)).and_then(|mut j| {
                    j.anchor(&state_folder()?.join("anchors"))?;
                    // Once it was begun, how it ended is on record already.
                    if j.thread().next() == Next::Wait {
                        j.append(Record::End { why: Why::Failed, detail })?;
                    }
                    Ok(())
                });
                false
            }
            other => other.unwrap_or(false),
        };
    }
    Ok(())
}

/// A question of its own: the settings, the sign-in and what he agreed to are looked at again.
fn next_question(place: &Place, live: &OnceCell<Arc<File>>) -> Result<bool, Fail> {
    let order = Order { thread: Some(place.called()?), ..Order::default() };
    let p = plan(&order)?;
    if let Some(who) = &p.stranger {
        return Err(format!("{who} has not seen this thread and would be sent all of it; nothing was sent").into());
    }
    if let Some(what) = &p.dearer {
        return Err(format!("{what}; nothing was sent").into());
    }
    turn(p, &order, live, |_| {}, || {})
}

/// From one question to its answer. `false`: this very request was carried out before.
fn turn(
    mut p: Plan,
    order: &Order,
    live: &OnceCell<Arc<File>>,
    mut hear: impl FnMut(&Record) + 'static,
    ready: impl FnOnce() + 'static,
) -> Result<bool, Fail> {
    words_only(p.settled.cfg.pages.is_some(), order)?;
    if let Some(e) = &order.errand {
        // What the one that sent it has left is all it gets.
        let limits = p.settled.cfg.limits.get_or_insert_default();
        limits.max_requests = limits.max_requests.min(e.requests);
        limits.max_wall_seconds = limits.max_wall_seconds.min(e.seconds);
        limits.max_searches = e.searches;
        if let Some(view) = &mut p.settled.cfg.view {
            view.held = true;
        }
    }
    let Place { role, dir, .. } = &p.place;
    let go = order.say.as_deref().map_or(Go::Resend, Go::Say);
    let began = Rc::new(RefCell::new(Some(ready)));
    let (first, speaks) = (Rc::clone(&began), order.say.is_some());
    let watch: Watch = Box::new(move |r| {
        let aside = match r {
            Record::Say { note, .. } => speaks && note.is_some(),
            r => matches!(r, Record::Open { .. } | Record::Terms(_)),
        };
        if !aside {
            if let Some(ready) = first.borrow_mut().take() {
                ready();
            }
        }
        hear(r);
    });
    // One folder for every thread, so that a copy is noticed.
    let anchors = state_folder()?.join("anchors");
    let extras = Extras {
        anchors: Some(&anchors),
        role: Some(role),
        accept_unknown_cost: order.accept_unknown_cost,
        watch: Some(watch),
        terms: Some((p.settled.terms, p.seen)),
        by: order.by,
        piped: order.piped.clone(),
        pictures: order.pictures.clone(),
        after: order.after.or(order.thread.is_none().then_some(0)),
        live: Some(live),
        with: order.with.clone(),
        offers: order.errand.as_ref().map_or(Vec::new(), |e| e.offers.clone()),
    };
    let op = random_hex()?;
    let found = if p.taken { Ok(()) } else { setup::find_files(&p.settled.cfg) };
    let done =
        found.and_then(|()| execute(&p.settled.cfg, &op, go, Some(dir), CrashStep::None, CancelBoundary::None, extras));
    let begun = began.borrow().is_none();
    match done {
        Ok(_) => Ok(true),
        Err(e) if e == TAKEN_ALREADY => {
            if let Some(ready) = began.borrow_mut().take() {
                ready();
            }
            Ok(false)
        }
        Err(error) if !dir.join(journal::FILE).is_file() => {
            // Nothing was recorded, so there is nothing to go on with.
            let _ = std::fs::remove_dir(dir);
            Err(error.into())
        }
        Err(error) => Err(kept(&p.place, Fail { code: if begun { 1 } else { 2 }, error, hint: None }, begun)),
    }
}

/// Leave the work to a child that outlives this process. Returns once the words are on record.
///
/// The child goes on without `exec`. That is sound because nothing before this starts a thread and
/// Skein uses no system framework, only the C library. It takes its locks itself: the one that
/// names the worker is not inherited, and must name the child.
fn leave(p: Plan, order: &Order) -> Result<(), Fail> {
    let oops = |what: &str| Fail::from(format!("{what}: {}", std::io::Error::last_os_error()));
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
                    let _ = (&tells).write_all(
                        format!("{}\n{}\n{}", f.code, one_line(&f.error), f.hint.as_deref().unwrap_or("")).as_bytes(),
                    );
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
            let mut lines = all.lines();
            let (Some(code), Some(error)) = (lines.next().and_then(|c| c.parse().ok()), lines.next()) else {
                return Err(Fail::failed("the work ended before it could say anything").hint("skein list"));
            };
            let hint = lines.next().filter(|h| !h.is_empty()).map(str::to_string);
            Err(Fail { code, error: error.to_string(), hint })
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

/// Follows, and passes a Ctrl-C on.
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
                eprintln!("{}", Fail::failed(e));
            }
        }
        true
    }
}

// ---- what went wrong, and what helps ----

/// The command that goes on with a thread as it stands, if one does without words of his.
pub fn way_on(place: &Place, t: &Thread, tail: &Result<Tail, String>) -> Option<String> {
    let last = t.records.iter().rev().find(|r| !matches!(r, Record::Terms(_) | Record::Shortened { .. }));
    let at_the_line = matches!(last, Some(Record::End { why: Why::Limit, detail }) if detail.contains("stop line"));
    if !matches!(tail, Ok(Tail::Clean | Tail::Torn { .. }))
        || (t.next() == Next::Wait && notes::waiting(&place.dir, Some(t)).is_empty())
        || at_the_line
        || place.path.is_some()
    {
        return None;
    }
    // The same again would fail again.
    let context = Context::of(t);
    let limit = home().ok().and_then(|h| role::context_limit(&h.join(".config/skein"), &t.terms()?.route.name));
    let refused = t.records.iter().rev().find_map(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } => Some(matches!(m.http_status, Some(400 | 413))),
        _ => None,
    });
    let too_much =
        context.part(limit).is_some_and(|p| p > 1.0) || (refused == Some(true) && context.is_nearly_full(limit));
    if too_much && t.next() != Next::Wait && context.can_be_shortened() {
        return Some(format!("skein shorten {}", place.typed()));
    }
    // Without the flag the engine would refuse (`Spend::may_go_on`).
    let flag =
        if t.terms()?.route.spends_money() && Spend::of_all(t, &place.dir).is_ok_and(|s| s.estimate() == Ok(None)) {
            " --accept-unknown-cost"
        } else {
            ""
        };
    Some(format!("skein retry{flag} {}", place.typed()))
}

/// The same failure with the way on. `begun`: something was recorded for it, so the thread says
/// what helps and the error does not: it may quote a provider, who would choose the advice.
pub fn kept(place: &Place, f: Fail, begun: bool) -> Fail {
    let name = place.typed();
    if !begun && (f.error == journal::COPY || f.error.starts_with("live: ")) {
        // Files that belong to a copy as well cannot be written, but they can be copied.
        return f.hint(format!("skein fork {name}"));
    }
    if journal::in_use(&place.dir) == Ok(true) {
        return f.hint(format!("skein show -f {name}"));
    }
    let (t, tail) = match journal::read(&place.dir) {
        Ok((t, tail)) => (t, Ok(tail)),
        Err(e) => (Thread::default(), Err(e)),
    };
    if !matches!(tail, Ok(Tail::Clean | Tail::Torn { .. })) {
        return f.hint(format!("skein show {name}"));
    }
    if !begun {
        return f;
    }
    // One that was sent and brought no answer may be paid for all the same, unless it is known better.
    let last = t.records.iter().rev().find_map(|r| match r {
        Record::Receipt { outcome: Outcome::Model(m), .. } => {
            Some(matches!(m.billing, BillingOutcome::VerifiedZero { .. }))
        }
        // Nothing came back at all.
        Record::Intent { effect: Effect::Model(_), .. } => Some(false),
        _ => None,
    });
    let free = last == Some(true);
    let route = t.terms().map(|t| &t.route).filter(|_| t.last_call_unanswered() && !free);
    let owed = match route {
        Some(r) if r.spends_money() => ", may be billed",
        Some(r) if r.billing == Billing::Subscription => ", may count on your plan",
        _ => "",
    };
    let error = plain(&f.error).trim_start_matches("the provider refused the request, ");
    Fail { error: format!("{error}{owed}"), hint: way_on(place, &t, &tail), ..f }
}

/// How work ended, for whoever waited for it.
pub fn ended(place: &Place, ending: &Ending) -> Result<i32, Fail> {
    let error = match ending {
        Ending::Finished => return Ok(0),
        Ending::Stopped(Reason::Owner, _) => "stopped",
        Ending::Failed(why) | Ending::Stopped(_, why) => why,
    };
    Err(kept(place, Fail { code: ending.code(), ..Fail::failed(error) }, true))
}

// ---- the commands ----

const MOST_PIPED: u64 = 1024 * 1024;

/// What comes through a pipe or from a file. A terminal, or nothing at all, gives nothing.
fn piped() -> Result<Option<String>, Fail> {
    let kind = unsafe {
        let mut s: libc::stat = std::mem::zeroed();
        if libc::fstat(0, &mut s) != 0 {
            0
        } else {
            s.st_mode & libc::S_IFMT
        }
    };
    if ![libc::S_IFIFO, libc::S_IFREG, libc::S_IFSOCK].contains(&kind) {
        return Ok(None);
    }
    let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, 3000) } == 0 {
        note("waiting for standard input; without any, add </dev/null");
    }
    let mut raw = Vec::new();
    std::io::stdin().take(MOST_PIPED + 1).read_to_end(&mut raw).map_err(|e| format!("standard input: {e}"))?;
    if raw.len() as u64 > MOST_PIPED {
        return Err("standard input is larger than 1 MiB: put it into a file in the folder and ask about that".into());
    }
    let text = String::from_utf8(raw).map_err(|_| "standard input is not text")?;
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

/// What all of them have in common.
fn order(g: &Given) -> Result<Order, Fail> {
    let after = g
        .value("--after")
        .map(|n| n.parse().map_err(|_| format!("--after takes the number of a record, not {n:?}")))
        .transpose()?;
    let folder = match g.value("-C") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|e| format!("this folder: {e}"))?,
    };
    Ok(Order {
        role: g.value("-r").map(str::to_string),
        route: g.value("-m").map(str::to_string),
        effort: g.value("-e").map(str::to_string),
        name: g.value("-n").map(str::to_string),
        after,
        folder,
        moves: g.value("-C").is_some(),
        accept_unknown_cost: g.has("--accept-unknown-cost"),
        detach: g.has("-d"),
        told: g.all("--told").to_vec(),
        with: g.all("-w").to_vec(),
        pictures: g.all("-p").iter().map(|p| Picture::read(Path::new(p))).collect::<Result<_, _>>()?,
        ..Order::default()
    })
}

/// The question, and what comes with it.
fn words(g: &Given, question: &str, order: &mut Order) -> Result<(), Fail> {
    if question == "-" {
        order.say = Some(piped()?.ok_or("there is no question on standard input")?);
        order.by = Some(if g.has("--typed") { Speaker::Owner } else { Speaker::Piped });
    } else if g.has("--typed") {
        return Err("--typed goes with -".into());
    } else if question.trim().is_empty() {
        return Err("the question is empty".into());
    } else {
        (order.say, order.by, order.piped) = (Some(question.to_string()), Some(Speaker::Owner), piped()?);
    }
    Ok(())
}

pub fn ask(g: &Given) -> Result<i32, Fail> {
    let mut order = order(g)?;
    if order.after.is_some_and(|n| n > 0) || (order.after.is_some() && order.name.is_none()) {
        return Err("--after goes with -n and 0 for a new thread".into());
    }
    words(g, &g.operands[0], &mut order)?;
    begin(&order)
}

pub fn reply(g: &Given) -> Result<i32, Fail> {
    let mut order = Order { thread: Some(g.operands[0].clone()), ..order(g)? };
    words(g, &g.operands[1], &mut order)?;
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(code) = say_midway(&order, g.has("--later"))? {
            return Ok(code);
        }
        match begin(&order) {
            // Work that ends holds the thread a moment longer than it reads notes. Nothing was
            // recorded or sent then, so it can be asked again.
            Err(f) if f.error == journal::OTHER_WRITER && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20))
            }
            done => return done,
        }
    }
}

/// Whoever reads the web gets the owner's words, and nothing that comes from his files or programs.
fn words_only(outside: bool, order: &Order) -> Result<(), Fail> {
    if outside && order.errand.is_none() && (order.piped.is_some() || !order.pictures.is_empty()) {
        return Err(
            "this helper reaches the web, so it gets no pictures and nothing from a pipe, only what you write".into()
        );
    }
    Ok(())
}

/// While something works on the thread, his words wait beside it. `None`: nothing does, so they
/// are an ordinary reply.
fn say_midway(order: &Order, later: bool) -> Result<Option<i32>, Fail> {
    let (Some(name), Some(text)) = (&order.thread, &order.say) else { return Ok(None) };
    let place = desk::find(name)?;
    // If that cannot be told, the ordinary way says why.
    if place.path.is_some() || !follow::reads_notes(&place.dir) {
        return Ok(None);
    }
    let (t, _) = journal::read(&place.dir)?;
    words_only(t.terms().is_some_and(Terms::outside), order)?;
    let same =
        |s: &str, p: &Option<String>, seen: &[Picture]| s == text && *p == order.piped && *seen == *order.pictures;
    // The application may send the same twice, and it counts once.
    let again = order.after.is_some_and(|n| {
        t.has_said(n, (text, order.piped.as_deref(), &order.pictures))
            || notes::waiting(&place.dir, None)
                .iter()
                .any(|w| w.after == Some(n) && same(&w.text, &w.piped, &w.pictures))
    });
    let more = order.route.is_some() || order.effort.is_some() || order.moves || order.accept_unknown_cost;
    if !again && (more || !order.with.is_empty()) {
        let what =
            "something works on this thread; -m, -e, -w, -C and --accept-unknown-cost go with a reply once it is done";
        return Err(Fail::from(what).hint(format!("skein show -f {}", place.typed())));
    }
    let mut left = None;
    if !again {
        let (text, piped, pictures) = (text.clone(), order.piped.clone(), order.pictures.clone());
        let words = Note { id: String::new(), text, later, by: order.by, piped, pictures, after: order.after };
        let id = notes::leave(&place.dir, &words)?;
        // If the work has ended meanwhile, nobody may have seen it.
        if !follow::reads_notes(&place.dir) && notes::take_back(&place.dir, &id)? {
            return Ok(None);
        }
        left = Some(id);
    }
    if order.detach {
        return say(&format!("{}\n", place.called()?)).map(|()| Some(0)).map_err(Fail::from);
    }
    let when = if later { "when it is done" } else { "before its next step" };
    note(&format!("{} is at work and reads this {when}", place.name));
    install_signal_handlers();
    let mut window = Window { voice: Voice::new(None, &place.name), dir: place.dir.clone(), asked: false };
    follow::follow(&place.dir, t.records.len() as u64, true, &mut window)?;
    let code = window.voice.ending.as_ref().map_or(Ok(0), |e| ended(&place, e))?;
    // A helper answers whoever sent it, and begins with nothing new after that.
    if notes::waiting(&place.dir, None).iter().any(|w| Some(&w.id) == left.as_ref()) {
        let hint = format!("skein retry {}", place.typed());
        return Err(Fail::failed("it was done before it read this; your words wait").hint(hint));
    }
    Ok(Some(code))
}

/// Take back what nobody has read yet, the last of it first, and print it with what was piped along.
pub fn unsend(g: &Given) -> Result<i32, Fail> {
    let place = desk::find(&g.operands[0])?;
    // What a crashed worker had taken waits again, if nothing works on the thread now.
    if !follow::at_work(&place.dir)? {
        let (_held, j) = take(&place)?;
        notes::recover(&place.dir, j.thread())?;
    }
    let mut all = notes::waiting(&place.dir, None);
    all.retain(|n| g.value("--note").is_none_or(|id| n.id == id));
    match all.pop() {
        Some(n) if notes::take_back(&place.dir, &n.id)? => {
            if !n.pictures.is_empty() {
                let names: Vec<&str> = n.pictures.iter().map(|p| p.name.as_str()).collect();
                note(&format!("what went along is not kept: {}", names.join(", ")));
            }
            let piped = n.piped.map_or(String::new(), |p| format!("\n{}\n", p.trim_end_matches('\n')));
            say(&format!("{}\n{piped}", n.text)).map(|()| 0).map_err(Fail::from)
        }
        _ => Err("nothing is waiting there: all of it was read".into()),
    }
}

/// The process of a helper. Whoever sent it reads on record what came of it, and here only why it
/// did not begin. It ends with whoever sent it.
pub fn help() -> Result<i32, Fail> {
    install_signal_handlers();
    let mut raw = Vec::new();
    std::io::stdin().read_to_end(&mut raw).map_err(|e| format!("standard input: {e}"))?;
    let errand: Errand = serde_json::from_slice(&raw).map_err(|_| "only Skein starts a helper")?;
    follow::end_with(errand.pid)?;
    let (lead, _) = journal::read(&errand.lead)?;
    let sender = lead.terms().ok_or("whoever sent this helper does not say what it may read")?;
    let dir = helpers::place(&errand.lead, &errand.name);
    let is_new = !dir.join(journal::FILE).is_file();
    let order = Order {
        thread: (!is_new).then(|| format!("{}:{}", errand.role, helpers::called(&dir))),
        role: Some(errand.role.clone()),
        route: errand.route.clone(),
        effort: errand.effort.clone(),
        folder: PathBuf::from(&sender.folder),
        say: Some(errand.task.clone()),
        by: Some(Speaker::Lead),
        piped: errand.given.clone(),
        accept_unknown_cost: errand.accept_unknown_cost,
        errand: Some(errand),
        ..Order::default()
    };
    let p = plan(&order)?;
    // It never reaches further than whoever sent it, whatever the files say by now.
    let own = &p.settled.terms;
    if own.reads.iter().any(|r| !sender.reads.contains(r)) || own.writes.iter().any(|w| !sender.writes.contains(w)) {
        return Err("the role reaches further now than the thread that sends this helper".into());
    }
    if let Some(who) = &p.stranger {
        return Err(format!("{who} has not seen what this helper did; nothing was sent").into());
    }
    if let Some(what) = &p.dearer {
        return Err(format!("{what}; nothing was sent, and only the user can go on with this helper").into());
    }
    // What he left for later stays there: it would keep whoever waits for this answer, and take its place.
    turn(p, &order, &OnceCell::new(), |_| {}, || {}).map(|_| 0)
}

pub fn retry(g: &Given) -> Result<i32, Fail> {
    begin(&Order { thread: Some(g.operands[0].clone()), ..order(g)? })
}

fn begin(order: &Order) -> Result<i32, Fail> {
    let p = plan(order)?;
    let (settled, place, stranger) = (p.settled.clone(), p.place.clone(), p.stranger.clone());
    if p.taken {
        // Asked before, and it had its effect then.
        return say(&format!("{}\n", place.called()?)).map(|()| 0).map_err(Fail::from);
    }
    let began = Instant::now();
    let dearer = p.dearer.clone();
    let warned = stranger.is_some() || dearer.is_some();
    let mut context = p.context;
    context.add(order.say.as_ref().map_or(0, String::len) + order.piped.as_ref().map_or(0, String::len));
    context.estimated += order.pictures.len() as u64 * TOKENS;
    let limit = settled.cfg.route.context_tokens;
    let mut voice = Voice::new(limit, &place.name);
    voice.holds(context);
    let say_header = {
        let place = place.clone();
        move || {
            note(&header(&place.role, &settled.terms, &place.name));
            if settled.kept_words {
                note(&format!(
                    "  the prompt of role {} has changed since; this thread keeps the one it began with",
                    place.role
                ));
            }
            if let Some(who) = &stranger {
                note(&format!("  {} has not seen this thread and is sent all of it", one_line(who)));
            }
            if let Some(what) = &dearer {
                note(&format!("  {what}"));
            }
        }
    };
    let settled = p.settled.clone();
    if !order.detach {
        // From here on a Ctrl-C is meant for the work, also if it comes before there is any.
        install_signal_handlers();
    }
    let after = p.after;
    // Otherwise the name comes once there is a thread by it.
    if warned {
        say_header();
    }
    leave(p, order)?;
    if order.detach {
        return say(&format!("{}\n", place.called()?)).map(|()| 0).map_err(Fail::from);
    }
    if !warned {
        say_header();
    }
    let mut window = Window { voice, dir: place.dir.clone(), asked: false };
    let followed = follow::follow(&place.dir, after, true, &mut window);
    let watch = format!("skein show -f {}", place.typed());
    let done = match (followed, &window.voice.ending) {
        (Err(e), _) => Err(Fail::failed(format!("{e}; the work may still be going on")).hint(watch)),
        (Ok(()), Some(ending)) => ended(&place, ending),
        (Ok(()), None) => Err(Fail::failed("nobody reads the answer, and the work goes on").hint(watch)),
    };
    let voice = window.voice;

    // Nothing to add up if nothing was begun.
    if let Ok((t, _)) = journal::read(&place.dir) {
        let spend = Spend::of_all(&t, &place.dir).ok();
        // What it cost is its own and that of its helpers. The line is for the lead as well.
        let own = if helpers::lead(&place.dir).is_some() { Spend::of(&t).ok() } else { spend };
        if let Some(line) = voice.footer(Some(&settled.terms), own, began.elapsed().as_secs_f32()) {
            note(&line);
        }
        if let (Some(s), true) = (spend, settled.cfg.spends_money() || settled.cfg.search.is_some()) {
            let (warn, _) = settled.cfg.stop.clone().unwrap_or_default().amounts()?;
            if !matches!(s.estimate(), Ok(Some(e)) if e < warn) {
                note(&format!("this thread's spending is above {warn}, or cannot be estimated"));
            }
        }
    }
    match voice.failed {
        Some(error) if done.is_ok() => Err(Fail::failed(error)),
        _ => done,
    }
}

/// In another role it reaches no further than it did, nor than that role.
fn fork_helper(from: &Path, to: &Path, role: Option<&str>) -> Result<(), String> {
    let new = match role {
        None => None,
        Some(role) => {
            let (t, _) = journal::read(from)?;
            let old = t.terms().ok_or("it does not say what it may read")?;
            let config = home()?.join(".config/skein");
            let routes = role::routes(&config, role, Path::new(&old.folder))?;
            let route = if routes.contains(&old.route.name) { Some(&old.route.name) } else { routes.first() };
            let helper = Some(Helper::of(old));
            let wish = Wish { route: route.map(String::as_str), here: true, helper, ..Wish::default() };
            Some((role, Terms::next(Some(old), &config, role, wish, Path::new(&old.folder))?.terms))
        }
    };
    DirBuilder::new().recursive(true).mode(0o700).create(to).map_err(|e| e.to_string())?;
    Journal::fork(from, to, new).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(to);
    })
}

pub fn fork(g: &Given) -> Result<i32, Fail> {
    let from = desk::find(&g.operands[0])?;
    // Checked first: a copy in the folder of another role would only make a fork nobody can use.
    let (t, _) = journal::read(&from.dir)?;
    let Some(role) = t.role().filter(|r| *r == from.role) else {
        return Err(Fail::from(format!(
            "this thread belongs to {}",
            t.role().map_or("no role".to_string(), |r| format!("role {r:?}"))
        ))
        .hint(format!("skein show {}", from.typed())));
    };
    // In another role it is as if that one had begun in the same folder. The thread itself keeps its own.
    let other = match g.value("-r").filter(|r| *r != role) {
        Some(other) => {
            let config = home()?.join(".config/skein");
            let old =
                t.terms().ok_or("this thread is from before Skein recorded what it may read, so it keeps its role")?;
            let folder = Path::new(&old.folder);
            no_role_yet(&config, other, folder)?;
            // What stops the thread itself, such as a folder that was moved, stops its copy.
            let stood = old.origin.as_ref().map_or(role, |o| o.like.as_str());
            let stands = match &old.origin {
                None => Terms::next(Some(old), &config, role, Wish::default(), folder).map(|_| ()),
                // A role that was not his can be gone or be another one by now. What it was like is his.
                Some(_) => old.stands(&config, stood),
            };
            stands.map_err(|e| format!("{} itself cannot go on now: {e}", from.name))?;
            let (routes, allowed) = (role::routes(&config, other, folder)?, role::routes(&config, stood, folder)?);
            // What was read under one role goes only to whoever that role lets see it.
            if let Some(r) = routes.iter().find(|r| !allowed.contains(r)) {
                return Err(
                    format!("role {other} may send this thread to {r}, which role {stood} does not allow").into()
                );
            }
            // The same model, if that role has it.
            let route = routes.first().filter(|_| !routes.contains(&old.route.name));
            // Named, as whoever chooses a role also takes how hard it thinks.
            let on = route.unwrap_or(&old.route.name);
            let helper = old.outside().then(|| Helper::of(old));
            let wish = Wish { route: Some(on), here: true, helper, ..Wish::default() };
            let new = Terms::next(Some(old), &config, other, wish, folder)?;
            if let Some(view) = &new.cfg.view {
                View::open(view, new.cfg.route.credential_file.as_deref())?;
            }
            if route.is_some() {
                note(&format!(
                    "role {other} does not have {}: the copy goes on with {}",
                    old.route.name, new.terms.route.name
                ));
            }
            Some((other, new.terms))
        }
        None => None,
    };
    let new_role = other.as_ref().map(|o| o.0);
    let to = fresh_thread(
        new_role.unwrap_or(role),
        &if check_name("name", &from.name).is_ok() { from.name.clone() } else { slug(&from.name, 24) },
    )?;
    Journal::fork(&from.dir, &to.dir, other).inspect_err(|_| {
        // It was not there before, and nobody has seen it.
        let _ = std::fs::remove_dir_all(&to.dir);
    })?;
    // Its helpers go along: the copy speaks of them, and what they cost counts for its stop line.
    for dir in helpers::of(&from.dir).iter().filter(|d| d.join(journal::FILE).is_file()) {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        if let Err(e) = fork_helper(dir, &helpers::place(&to.dir, &name), new_role) {
            note(&format!("  helper {name} stays behind, and what it cost: {}", one_line(&e)));
        }
    }
    say(&format!("{}\n", clean(&to.name)))?;
    Ok(0)
}

// ---- the model of a thread, and its name ----

/// The efforts to choose from on one route, what is to be said of each, and which one counts.
/// `recorded`: what a thread without a pin goes by, whatever the file says now.
fn levels(takes: Vec<String>, own: Option<String>, pinned: Option<&str>, recorded: Option<Option<&str>>) -> Vec<Value> {
    let word = |e: Option<&str>| e.unwrap_or("not set").to_string();
    let own = own.as_deref();
    let default = match recorded.filter(|r| pinned.is_none() && *r != own) {
        Some(r) => format!("{}, but {} in the route file now", word(r), word(own)),
        None => word(own),
    };
    let row = |level: &str, note: &str, counts: bool| json!({"level": level, "note": note, "counts": counts});
    let mut out = vec![row(UNPINNED, &default, pinned.is_none())];
    out.extend(takes.iter().map(|l| {
        let is = pinned == Some(l);
        row(l, if is { "pinned" } else { "" }, is)
    }));
    if let Some(p) = pinned.filter(|p| !takes.iter().any(|l| l == p)) {
        out.push(row(p, "pinned, and not among what this route takes", true));
    }
    out
}

/// The routes a thread may use, each with the effort it would have. Without a thread, those of a
/// new one in that role. `effort`: as if he had pinned this.
fn choices(thread: Option<&Place>, role: Option<&str>, effort: Option<&str>) -> Result<Vec<Value>, Fail> {
    let config = home()?.join(".config/skein");
    if thread.is_some() && role.is_some() {
        return Err("a thread keeps its role; -r goes without a thread".into());
    }
    let role = thread.map(|p| p.role.as_str()).or(role).unwrap_or("look");
    let t = thread.map(|p| journal::read(&p.dir)).transpose()?.map(|(t, _)| t);
    let terms = t.as_ref().and_then(Thread::terms);
    let effort = effort.or(terms.and_then(Terms::pinned)).filter(|e| *e != UNPINNED);
    let here = match terms {
        Some(t) => PathBuf::from(&t.folder),
        None => std::env::current_dir().map_err(|e| format!("this folder: {e}"))?,
    };
    no_role_yet(&config, role, &here)?;
    let names = role::routes(&config, role, &here)?;
    let one = |(i, name): (usize, String)| {
        let read = role::settings(&config, role, Some(&name), &here)
            .and_then(|s| setup::find_files(&s.0).map(|()| s))
            .map_err(|e| setup::first_trouble(&config.join("routes"), &name, e));
        let own = read.as_ref().ok().and_then(|(c, _)| c.route.reasoning_effort.clone());
        let takes = read.as_ref().map(|(c, _)| c.route.levels()).unwrap_or_default();
        // Which one it goes by does not depend on whether it could still be chosen.
        let goes_by = terms.map_or(i == 0, |t| t.route.name == name);
        let recorded = terms.filter(|_| goes_by).map(|t| t.route.effort.as_deref());
        let mut out = json!({"name": name, "about": null, "brief": null, "current": false, "goes_by": goes_by,
            "levels": levels(takes, own, effort, recorded), "new_provider": null, "changed": null, "trouble": null});
        match read.and_then(|(mut cfg, _)| pin(&mut cfg, &name, effort).map(|()| cfg)) {
            Ok(cfg) => {
                let mut route = Route::of(name, &cfg.route);
                route.effort_pinned = effort.is_some();
                let mut about = vec![voice::route(&route)];
                if route.billing == Billing::Metered {
                    about.push(cfg.route.price.as_ref().map_or("price not in its route file".into(), |p| p.words()));
                }
                // A thread that is short for one model can be too long for another.
                let holds = t.as_ref().map(Context::of).filter(|c| c.warning(cfg.route.context_tokens).is_some());
                about.extend(holds.map(|c| format!("this thread fills {} of it", c.brief(cfg.route.context_tokens))));
                out["about"] = json!(one_line(&about.join(" · ")));
                out["brief"] = json!(one_line(&route.brief()));
                out["current"] = json!(terms.map_or(i == 0, |t| route.is(&t.route)));
                let changed = recorded.is_some() && out["current"] == false;
                out["changed"] = json!(terms.filter(|_| changed).map(|t| one_line(&route.changes(&t.route))));
                out["new_provider"] = json!(t.as_ref().and_then(|t| stranger(t, &route)));
            }
            Err(e) => out["trouble"] = json!(one_line(&e)),
        }
        out
    };
    Ok(names.into_iter().enumerate().map(one).collect())
}

/// Put on record what a thread goes by from here on. Nothing is sent.
fn settle(place: &Place, route: Option<String>, effort: Option<String>) -> Result<i32, Fail> {
    let p = plan(&Order {
        thread: Some(place.path.clone().unwrap_or_else(|| format!("{}:{}", place.role, place.name))),
        route,
        effort,
        folder: PathBuf::from("/"),
        ..Order::default()
    })?;
    if p.seen.as_ref() == Some(&p.settled.terms) {
        return Ok(0);
    }
    let (_held, mut j) = take(&p.place)?;
    if j.thread().terms() != p.seen.as_ref() {
        return Err("the thread was changed by somebody else just now; try again".into());
    }
    j.append(Record::Terms(p.settled.terms)).map_err(Fail::failed)?;
    Ok(0)
}

/// Say how hard the model of a thread can think, or pin the thread to one of these.
pub fn effort(g: &Given) -> Result<i32, Fail> {
    let place = g.operands.first().map(|name| desk::find(name)).transpose()?;
    if let (Some(place), Some(level)) = (&place, g.operands.get(1)) {
        return settle(place, None, Some(level.clone()));
    }
    let all = choices(place.as_ref(), g.value("-r"), None)?;
    let r = all.iter().find(|r| r["goes_by"] == true).ok_or("this thread goes by a route its role does not name")?;
    let rows = r["levels"].as_array().map_or(&[][..], Vec::as_slice);
    for l in rows {
        let mark = if l["counts"] == true { "*" } else { " " };
        let line = format!("{mark} {}  {}", l["level"].as_str().unwrap_or(""), l["note"].as_str().unwrap_or(""));
        say(&format!("{}\n", line.trim_end()))?;
    }
    if let Some(why) = r["trouble"].as_str() {
        note(why);
    } else if rows.len() < 2 {
        note(&format!("route {} does not say which efforts its model takes", r["name"]));
    }
    Ok(0)
}

/// Say what a thread may go on with, or choose it. The choice is on record at once.
pub fn model(g: &Given) -> Result<i32, Fail> {
    let place = g.operands.first().map(|name| desk::find(name)).transpose()?;
    let (Some(place), Some(route)) = (&place, g.operands.get(1)) else {
        let all = choices(place.as_ref(), g.value("-r"), g.value("-e"))?;
        if g.has("-j") {
            say(&format!("{}\n", json!({"skein_model": 1, "routes": all})))?;
            return Ok(0);
        }
        let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
        let wide = all.iter().map(|r| text(r, "name").len()).max().unwrap_or(0);
        for r in &all {
            let mark = if r["current"] == true { "*" } else { " " };
            let what = r["trouble"].as_str().map_or_else(|| text(r, "about"), |e| format!("cannot be used: {e}"));
            say(&format!("{mark} {:wide$}  {what}\n", text(r, "name")))?;
        }
        return Ok(0);
    };
    if g.has("-j") {
        return Err("-j goes without a route".into());
    }
    settle(place, Some(route.clone()), g.value("-e").map(str::to_string))
}

/// A thread for this process alone, as work takes it: nobody can begin on it meanwhile, not even by
/// a name it is about to lose.
pub fn take(place: &Place) -> Result<(Arc<File>, Journal), Fail> {
    let open = || {
        let held = follow::attend_briefly(&place.dir)?;
        let mut j = Journal::open_existing(&place.dir, Some(&place.role))?;
        j.anchor(&state_folder()?.join("anchors"))?;
        Ok((held, j))
    };
    open().map_err(|e: String| kept(place, e.into(), false))
}

pub fn name(g: &Given) -> Result<i32, Fail> {
    let (place, new) = (desk::find(&g.operands[0])?, &g.operands[1]);
    check_name("name", new)?;
    if helpers::lead(&place.dir).is_some() {
        return Err("a helper keeps the name that whoever sent it knows it by".into());
    }
    if place.path.is_some() || place.role.is_empty() {
        return Err(
            Fail::from("this thread is not where Skein keeps threads").hint(format!("skein fork {}", place.typed()))
        );
    }
    if place.name == *new {
        return Ok(0);
    }
    if desk::places()?.iter().any(|p| p.name == *new) {
        return Err(taken_name(new));
    }
    let (_held, j) = take(&place)?;
    let to = place.dir.with_file_name(new);
    // Its helpers lie in its folder, so they go along. Each is held, so that none is at work.
    let its = helpers::of(&place.dir).into_iter().map(|dir| {
        let name = helpers::called(&dir);
        let held = take(&Place { role: place.role.clone(), name, dir: dir.clone(), path: None })?;
        Ok((dir, held))
    });
    let its = its.collect::<Result<Vec<_>, Fail>>()?;
    j.rename(&to).map_err(Fail::failed)?;
    let to = to.canonicalize().map_err(|e| Fail::failed(e.to_string()))?;
    for (dir, (_held, j)) in its {
        j.followed(&helpers::place(&to, &dir.file_name().unwrap_or_default().to_string_lossy()))
            .map_err(Fail::failed)?;
    }
    Ok(0)
}
