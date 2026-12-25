//! Work that outlives its window: following a thread that another process works on, the text it is
//! writing just now, and asking it to stop.
//!
//! Beside the journal a thread has one file for this, `live`. Whoever works holds a lock on it for
//! as long as he works, and the system says which process that is, so no process number is ever
//! written down that could be out of date. The file holds the reply being written, which is not
//! part of the record. To stop the work is to send that process a SIGTERM. Nobody waits by looking
//! again and again: the system wakes whoever follows.

use crate::credential::begun;
use crate::durability::{hold, holder, own_file, plain_file};
use crate::events::{Event, Teller};
use crate::frame::Tail;
use crate::http_client::Api;
use crate::interrupt::is_cancelled;
use crate::journal::{self, Reader, Thread};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LIVE: &str = "live";
/// Text is passed on at most this often.
const GAP: Duration = Duration::from_millis(40);

// ---- the reply being written ----

/// For whoever is going to work on a thread: taken before he becomes its writer, and given back
/// after, so that a writer who can be asked to stop always has a name. The lock is given back when
/// *any* descriptor of this file is closed in the same process, so it is opened here once, shared,
/// and never opened or duplicated again.
pub fn attend(dir: &Path) -> Result<Arc<File>, String> {
    let open = || {
        let f = own_file(&dir.join(LIVE), OpenOptions::new().read(true).append(true).create(true).mode(0o600))?;
        hold(&f)?;
        f.set_len(0)?;
        Ok(f)
    };
    open().map(Arc::new).map_err(|e: std::io::Error| match e.raw_os_error() {
        Some(libc::EAGAIN | libc::EACCES) => journal::OTHER_WRITER.to_string(),
        _ => format!("{LIVE}: {e}"),
    })
}

/// The same for a change of a moment, which reads no notes. The file says so.
pub fn attend_briefly(dir: &Path) -> Result<Arc<File>, String> {
    let f = attend(dir)?;
    (&*f).write_all(BRIEFLY).map_err(|e| format!("{LIVE}: {e}"))?;
    Ok(f)
}

const BRIEFLY: &[u8] = b"-";

/// Whether there is a worker who will still look for notes.
pub fn reads_notes(dir: &Path) -> bool {
    let briefly = || std::fs::read(dir.join(LIVE)).is_ok_and(|b| b == BRIEFLY);
    matches!(worker(dir), Ok(Some(_))) && !briefly()
}

/// Whether something works on a thread. A worker holds it from one question to the next, when
/// nobody writes its journal.
pub fn at_work(dir: &Path) -> Result<bool, String> {
    Ok(journal::in_use(dir)? || matches!(worker(dir), Ok(Some(_))))
}

/// The process that works on a thread and can be asked to stop.
pub fn worker(dir: &Path) -> Result<Option<libc::pid_t>, String> {
    holder(&dir.join(LIVE)).map_err(|e| format!("who works on it cannot be told: {LIVE}: {e}"))
}

/// Where a reply is written while it comes in. Failing to write it is no failure of the work.
pub struct Live {
    file: Option<Arc<File>>,
    /// All of it so far, also for whoever stops waiting for the rest.
    text: Arc<Mutex<String>>,
    /// The provider's key never reaches a file. What could be the start of it waits.
    key: Option<String>,
    written: usize,
    api: Api,
}

impl Live {
    /// `file`: none for work that nobody else follows.
    pub fn begin(file: Option<&Arc<File>>, effect: &str, key: Option<&str>, api: Api) -> Self {
        let file = file.filter(|f| f.set_len(0).and_then(|()| writeln!(&***f, "{effect}")).is_ok()).cloned();
        Self { file, text: Arc::default(), key: key.filter(|k| !k.is_empty()).map(str::to_string), written: 0, api }
    }

    pub fn text(&self) -> Arc<Mutex<String>> {
        Arc::clone(&self.text)
    }

    /// One line of a stream, as it arrives.
    pub fn hear(&mut self, line: &[u8]) {
        let Some(data) = std::str::from_utf8(line).ok().and_then(|l| l.trim().strip_prefix("data:")) else { return };
        let wanted = match self.api {
            Api::Chat => data.contains("\"content\""),
            Api::Responses => {
                data.contains("response.output_text.delta") || data.contains("response.output_item.added")
            }
            Api::ClaudeCode => data.contains("\"text\""),
        };
        let Some(v) = wanted.then(|| serde_json::from_str::<Value>(data).ok()).flatten() else { return };
        let mut text = self.text.lock().unwrap_or_else(|e| e.into_inner());
        match self.api {
            Api::Chat => text.push_str(v["choices"][0]["delta"]["content"].as_str().unwrap_or_default()),
            Api::Responses if v["type"] == "response.output_text.delta" => {
                text.push_str(v["delta"].as_str().unwrap_or_default())
            }
            // A second message is set apart, as in the reply that is recorded.
            Api::Responses if v["item"]["type"] == "message" && !text.is_empty() => text.push_str("\n\n"),
            Api::Responses => {}
            Api::ClaudeCode if v["content_block"]["type"] == "text" && !text.is_empty() => text.push_str("\n\n"),
            Api::ClaudeCode => text.push_str(v["delta"]["text"].as_str().unwrap_or_default()),
        }
        let end = match &self.key {
            Some(key) if text.contains(key.as_str()) => {
                self.file = None;
                return;
            }
            Some(key) => text.len() - begun(&text, key),
            None => text.len(),
        };
        // Once it is being stopped nobody waits for the rest, and the file is no longer this reply's.
        if let Some(f) = self.file.as_ref().filter(|_| end > self.written && !is_cancelled()) {
            if (&**f).write_all(&text.as_bytes()[self.written..end]).is_err() {
                self.file = None;
            }
            self.written = end;
        }
    }

    /// It is recorded now, or never will be.
    pub fn end(file: Option<&Arc<File>>) {
        if let Some(f) = file {
            let _ = f.set_len(0);
        }
    }
}

/// How much of the reply being written has been told.
#[derive(Default)]
struct Partial {
    effect: String,
    told: usize,
}

impl Partial {
    /// What was added, if it belongs to a request that is still open. The file is read from its
    /// start each time: it is small, and may hold another reply by now.
    fn more(&mut self, live: &File, open: impl Fn(&str) -> bool) -> Option<(&str, String)> {
        let mut raw = vec![0; live.metadata().ok()?.len() as usize];
        let n = live.read_at(&mut raw, 0).ok()?;
        raw.truncate(n);
        let end = raw.iter().position(|&b| b == b'\n')?;
        let effect = std::str::from_utf8(&raw[..end]).ok().filter(|id| open(id))?;
        let text = &raw[end + 1..];
        // The end of the last character may still be to come.
        let whole = std::str::from_utf8(text).map_or_else(|e| e.valid_up_to(), str::len);
        if effect != self.effect {
            (self.effect, self.told) = (effect.to_string(), 0);
        }
        let new = String::from_utf8(text.get(self.told..whole)?.to_vec()).ok().filter(|t| !t.is_empty())?;
        self.told = whole;
        Some((&self.effect, new))
    }
}

// ---- following ----

/// What a follower hears.
pub enum News<'a> {
    /// `seq`: the record it comes from. Without one it is true now and not on record.
    Event { seq: Option<u64>, at: Option<u64>, event: Event<'a> },
    /// More of the reply to this request. It may never be recorded.
    Partial { id: &'a str, text: &'a str },
    /// Everything so far has been told. `None`: whether something works on it cannot be told.
    State { working: Result<bool, String>, tail: Result<Tail, String> },
}

pub trait Listener {
    fn hear(&mut self, thread: &Thread, news: News) -> Result<(), String>;
    /// Before each wait. `false` leaves.
    fn stay(&mut self) -> bool {
        true
    }
}

/// Tell everything after record `after`, and with `on` go on until nothing works on it any more.
pub fn follow(dir: &Path, after: u64, on: bool, ear: &mut dyn Listener) -> Result<(), String> {
    let mut waiter = if on { Some(Waiter::new(dir)?) } else { None };
    let (mut reader, mut teller, mut partial) = (Reader::new(dir), Teller::default(), Partial::default());
    let (mut told, mut stated) = (0, false);
    loop {
        // In this order, so that nothing is missed: what happens from here on wakes the waiter, and
        // if nobody holds the thread now, everything he wrote is read below.
        if let Some(w) = &mut waiter {
            w.arm(dir)?;
        }
        let working = at_work(dir);
        let tail = reader.more();
        let t = &reader.thread;
        for (i, r) in t.records.iter().enumerate().skip(told) {
            let seq = i as u64 + 1;
            for event in teller.tell(r) {
                if seq > after {
                    ear.hear(t, News::Event { seq: Some(seq), at: t.times[i], event })?;
                }
            }
        }
        let new = t.records.len() > told;
        told = t.records.len();
        if new && working == Ok(false) && tail == Ok(Tail::Clean) {
            // Telling can take long, if the reader is slow. Somebody may have begun meanwhile.
            continue;
        }
        let sound = matches!(tail, Ok(Tail::Clean | Tail::Torn { .. }));
        let some = match waiter.as_ref().and_then(|w| w.live.as_ref()).filter(|_| working == Ok(true) && sound) {
            Some(live) => partial.more(live, |id| teller.is_open(id)),
            None => None,
        };
        if let Some((id, text)) = &some {
            ear.hear(t, News::Partial { id, text })?;
        }
        let Some(w) = waiter.as_mut().filter(|_| working == Ok(true) && sound) else {
            if working == Ok(false) {
                for event in teller.rest() {
                    ear.hear(t, News::Event { seq: None, at: None, event })?;
                }
            }
            return ear.hear(t, News::State { working, tail });
        };
        if !stated {
            ear.hear(t, News::State { working, tail })?;
            stated = true;
        }
        if !ear.stay() {
            return Ok(());
        }
        let began = Instant::now();
        if !w.wait()? {
            return Ok(());
        }
        if some.is_some() {
            std::thread::sleep(GAP.saturating_sub(began.elapsed()));
        }
    }
}

// ---- stopping ----

/// The end of one process.
pub struct Ending(Queue);

impl Ending {
    /// `false`: it is taking longer than that.
    pub fn wait(&self, most: Duration) -> Result<bool, String> {
        let until = Instant::now() + most;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if self.0.wait(Some(left))?.iter().any(|e| e.filter == EXIT) {
                return Ok(true);
            }
            if left.is_zero() {
                return Ok(false);
            }
        }
    }
}

/// Ask whoever works on a thread to stop. `None`: nobody did. Only whoever is there at the first
/// look is meant, never somebody who comes later.
pub fn ask_to_stop(dir: &Path) -> Result<Option<Ending>, String> {
    let Some(pid) = worker(dir)? else {
        // A writer without a name, unless he has just begun.
        return match journal::in_use(dir)? && worker(dir)?.is_none() {
            true => Err("something works on it that cannot be asked to stop from here".to_string()),
            false => Ok(None),
        };
    };
    // First watched, then asked for once more: from here on the number means this process until it
    // ends, and a later run by the same number is not the one that is meant.
    let queue = Queue::new()?;
    let there = queue.add(pid as usize, EXIT, NOTE_EXIT).is_ok();
    if !there || worker(dir)? != Some(pid) {
        return Ok(None);
    }
    match unsafe { libc::kill(pid, libc::SIGTERM) } {
        0 => Ok(Some(Ending(queue))),
        _ => Err(format!("ask it to stop: {}", std::io::Error::last_os_error())),
    }
}

static LEFT_ALONE: AtomicBool = AtomicBool::new(false);

/// Whether that is what stopped it, and not he.
pub fn left_alone() -> bool {
    LEFT_ALONE.load(Ordering::SeqCst)
}

/// Stop this process as if he had asked for it once `parent`, which started it, is gone.
pub fn end_with(parent: u32) -> Result<(), String> {
    let queue = Queue::new()?;
    let there = queue.add(parent as usize, EXIT, NOTE_EXIT).is_ok();
    // If it was gone before it was watched, somebody else is the parent by now.
    if !there || unsafe { libc::getppid() }.unsigned_abs() != parent {
        return Err("whoever sent this helper is gone".into());
    }
    std::thread::spawn(move || {
        while !queue.wait(None).is_ok_and(|got| got.iter().any(|e| e.filter == EXIT)) {}
        LEFT_ALONE.store(true, Ordering::SeqCst);
        unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    });
    Ok(())
}

// ---- being woken ----

#[cfg(target_os = "macos")]
use kqueue::{Queue, EXIT, NOTE_EXIT};

#[cfg(target_os = "macos")]
mod kqueue {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::time::Duration;

    pub const EXIT: i16 = libc::EVFILT_PROC;
    pub const NOTE_EXIT: u32 = libc::NOTE_EXIT;

    fn bad(e: std::io::Error) -> String {
        format!("follow the thread: {e}")
    }

    pub struct Queue(OwnedFd);

    impl Queue {
        pub fn new() -> Result<Self, String> {
            match unsafe { libc::kqueue() } {
                -1 => Err(bad(std::io::Error::last_os_error())),
                fd => unsafe {
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                    Ok(Self(OwnedFd::from_raw_fd(fd)))
                },
            }
        }

        pub fn add(&self, ident: usize, filter: i16, fflags: u32) -> Result<(), String> {
            let mut e: libc::kevent = unsafe { std::mem::zeroed() };
            (e.ident, e.filter, e.flags, e.fflags) = (ident, filter, libc::EV_ADD | libc::EV_CLEAR, fflags);
            match unsafe { libc::kevent(self.0.as_raw_fd(), &e, 1, std::ptr::null_mut(), 0, std::ptr::null()) } {
                0 => Ok(()),
                _ => Err(bad(std::io::Error::last_os_error())),
            }
        }

        /// Nothing, if a signal or the end of the time came first.
        pub fn wait(&self, most: Option<Duration>) -> Result<Vec<libc::kevent>, String> {
            let time = most.map(|d| libc::timespec {
                tv_sec: d.as_secs() as libc::time_t,
                tv_nsec: d.subsec_nanos() as libc::c_long,
            });
            let time = time.as_ref().map_or(std::ptr::null(), |t| t as *const libc::timespec);
            let mut got: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
            match unsafe { libc::kevent(self.0.as_raw_fd(), std::ptr::null(), 0, got.as_mut_ptr(), 8, time) } {
                n if n >= 0 => Ok(got[..n as usize].to_vec()),
                _ => match std::io::Error::last_os_error() {
                    e if e.kind() == std::io::ErrorKind::Interrupted => Ok(Vec::new()),
                    e => Err(bad(e)),
                },
            }
        }
    }
}

/// Sleeps until a thread's journal or live text changes, its worker ends, somebody presses Ctrl-C,
/// or nobody reads standard output any more.
#[cfg(target_os = "macos")]
struct Waiter {
    queue: Queue,
    /// Watched files must stay open.
    _journal: File,
    live: Option<File>,
    worker: Option<libc::pid_t>,
}

#[cfg(target_os = "macos")]
impl Waiter {
    fn new(dir: &Path) -> Result<Self, String> {
        let queue = Queue::new()?;
        let journal = plain_file(&dir.join(journal::FILE), OpenOptions::new().read(true))
            .map_err(|e| format!("follow the thread: {e}"))?;
        watch(&queue, &journal)?;
        for signal in [libc::SIGINT, libc::SIGTERM] {
            queue.add(signal as usize, libc::EVFILT_SIGNAL, 0)?;
        }
        let pipe = unsafe {
            let mut s: libc::stat = std::mem::zeroed();
            libc::fstat(1, &mut s) == 0 && s.st_mode & libc::S_IFMT == libc::S_IFIFO
        };
        if pipe {
            queue.add(1, libc::EVFILT_WRITE, 0)?;
        }
        Ok(Self { queue, _journal: journal, live: None, worker: None })
    }

    /// Watch what has come since the last time.
    fn arm(&mut self, dir: &Path) -> Result<(), String> {
        if self.live.is_none() {
            self.live = own_file(&dir.join(LIVE), OpenOptions::new().read(true)).ok();
            if let Some(f) = &self.live {
                watch(&self.queue, f)?;
            }
        }
        // Following needs no name. Without one it looks again from time to time.
        let worker = worker(dir).unwrap_or(None);
        if worker != self.worker {
            // If that one is gone already there will be no news of it, so it is asked for again.
            self.worker = worker.filter(|&p| self.queue.add(p as usize, EXIT, NOTE_EXIT).is_ok());
        }
        Ok(())
    }

    /// `false`: nobody reads what is told.
    fn wait(&mut self) -> Result<bool, String> {
        // Without a worker to watch, its end would go unnoticed.
        let most = self.worker.is_none().then_some(Duration::from_secs(1));
        let got = self.queue.wait(most)?;
        Ok(!got.iter().any(|e| e.filter == libc::EVFILT_WRITE && e.flags & libc::EV_EOF != 0))
    }
}

#[cfg(target_os = "macos")]
fn watch(queue: &Queue, f: &File) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    queue.add(f.as_raw_fd() as usize, libc::EVFILT_VNODE, libc::NOTE_WRITE | libc::NOTE_EXTEND)
}

/// Not on Linux yet: there the work stays in its window.
#[cfg(not(target_os = "macos"))]
mod elsewhere {
    use std::time::Duration;
    pub const EXIT: i16 = 0;
    pub const NOTE_EXIT: u32 = 0;
    const NOT_HERE: &str = "following work in another process needs macOS for now";
    pub struct Event {
        pub filter: i16,
    }
    pub struct Queue;
    impl Queue {
        pub fn new() -> Result<Self, String> {
            Err(NOT_HERE.to_string())
        }
        pub fn add(&self, _: usize, _: i16, _: u32) -> Result<(), String> {
            Err(NOT_HERE.to_string())
        }
        pub fn wait(&self, _: Option<Duration>) -> Result<Vec<Event>, String> {
            Err(NOT_HERE.to_string())
        }
    }
    pub struct Waiter {
        pub live: Option<std::fs::File>,
    }
    impl Waiter {
        pub fn new(_: &std::path::Path) -> Result<Self, String> {
            Err(NOT_HERE.to_string())
        }
        pub fn arm(&mut self, _: &std::path::Path) -> Result<(), String> {
            Ok(())
        }
        pub fn wait(&mut self) -> Result<bool, String> {
            Ok(false)
        }
    }
}
#[cfg(not(target_os = "macos"))]
use elsewhere::{Queue, Waiter, EXIT, NOTE_EXIT};

/// Whether work can be left to a process of its own and followed here.
pub const POSSIBLE: bool = cfg!(target_os = "macos");
