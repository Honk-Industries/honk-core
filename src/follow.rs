//! Work that outlives its window: following a thread that another process works on, the text it is
//! writing just now, and asking it to stop.
//!
//! Beside the journal, a thread that is worked on has at most two small files. `live` holds the
//! reply being written and is gone when it is recorded. `stop` is there for the moment between
//! asking and being heard. Neither is part of the record, and nobody waits by looking again and
//! again: the system wakes whoever follows (`I-18`).

use crate::durability::random_hex;
use crate::events::{Event, Teller};
use crate::frame::Tail;
use crate::http_client::Api;
use crate::journal::{self, Reader, Thread};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LIVE: &str = "live";
const STOP: &str = "stop";
/// Text is passed on at most this often.
const GAP: Duration = Duration::from_millis(40);

// ---- the reply being written ----

/// Where a reply is written while it comes in. Failing to write it is no failure of the work.
pub struct Live {
    file: Option<File>,
    /// All of it so far, also for whoever stops waiting for the rest.
    text: Arc<Mutex<String>>,
    /// The provider's key never reaches a file. What could be the start of it waits.
    key: Option<String>,
    written: usize,
    api: Api,
}

impl Live {
    /// `dir`: none for a thread that is not stored.
    pub fn begin(dir: Option<&Path>, effect: &str, key: Option<&str>, api: Api) -> Self {
        let make = |dir: &Path| -> Result<File, String> {
            let new = dir.join(format!("{LIVE}.{}", random_hex()?));
            let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new).map_err(|e| e.to_string())?;
            writeln!(f, "{effect}").and_then(|()| fs::rename(&new, dir.join(LIVE))).map_err(|e| e.to_string())?;
            Ok(f)
        };
        let key = key.filter(|k| !k.is_empty()).map(str::to_string);
        Self { file: dir.and_then(|d| make(d).ok()), text: Arc::default(), key, written: 0, api }
    }

    pub fn text(&self) -> Arc<Mutex<String>> {
        Arc::clone(&self.text)
    }

    /// One line of a stream, as it arrives.
    pub fn hear(&mut self, line: &[u8]) {
        let Some(data) = std::str::from_utf8(line).ok().and_then(|l| l.trim().strip_prefix("data:")) else { return };
        let wanted = match self.api {
            Api::Chat => data.contains("\"content\""),
            Api::Responses => data.contains("response.output_text.delta") || data.contains("response.output_item.added"),
        };
        let Some(v) = wanted.then(|| serde_json::from_str::<Value>(data).ok()).flatten() else { return };
        let mut text = self.text.lock().unwrap_or_else(|e| e.into_inner());
        match self.api {
            Api::Chat => text.push_str(v["choices"][0]["delta"]["content"].as_str().unwrap_or_default()),
            Api::Responses if v["type"] == "response.output_text.delta" => text.push_str(v["delta"].as_str().unwrap_or_default()),
            // A second message is set apart, as in the reply that is recorded.
            Api::Responses if v["item"]["type"] == "message" && !text.is_empty() => text.push_str("\n\n"),
            Api::Responses => {}
        }
        let end = match &self.key {
            Some(key) if text.contains(key.as_str()) => {
                self.file = None;
                return;
            }
            Some(key) => text.len() - (4..key.len()).rev().find(|&n| text.ends_with(&key[..n])).unwrap_or(0),
            None => text.len(),
        };
        if let Some(f) = self.file.as_mut().filter(|_| end > self.written) {
            if f.write_all(&text.as_bytes()[self.written..end]).is_err() {
                self.file = None;
            }
            self.written = end;
        }
    }

    /// It is recorded now, or never will be.
    pub fn end(dir: Option<&Path>) {
        if let Some(dir) = dir {
            let _ = fs::remove_file(dir.join(LIVE));
        }
    }
}

/// Reads `live` as it grows.
#[derive(Default)]
struct Partial {
    file: Option<(File, u64)>,
    effect: String,
    /// The start of a character whose end is still to come.
    rest: Vec<u8>,
}

impl Partial {
    /// What was added, if it belongs to a request that is still open.
    fn more(&mut self, dir: &Path, open: impl Fn(&str) -> bool) -> Option<(&str, String)> {
        let now = fs::metadata(dir.join(LIVE)).ok()?;
        if self.file.as_ref().is_none_or(|(_, inode)| *inode != now.ino()) {
            let mut f = File::open(dir.join(LIVE)).ok()?;
            let mut head = Vec::new();
            f.read_to_end(&mut head).ok()?;
            let end = head.iter().position(|&b| b == b'\n')?;
            self.effect = String::from_utf8(head[..end].to_vec()).ok()?;
            f.seek(SeekFrom::Start(end as u64 + 1)).ok()?;
            self.file = Some((f, now.ino()));
            self.rest.clear();
        }
        self.file.as_mut()?.0.read_to_end(&mut self.rest).ok()?;
        if !open(&self.effect) {
            return None;
        }
        let whole = match std::str::from_utf8(&self.rest) {
            Ok(_) => self.rest.len(),
            Err(e) => e.valid_up_to(),
        };
        let later = self.rest.split_off(whole);
        let text = String::from_utf8(std::mem::replace(&mut self.rest, later)).ok()?;
        (!text.is_empty()).then_some((&self.effect, text))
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
            w.arm(dir);
        }
        let working = journal::in_use(dir);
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
        told = t.records.len();
        let sound = matches!(tail, Ok(Tail::Clean | Tail::Torn { .. }));
        let more = match &working {
            Ok(true) if sound => partial.more(dir, |id| teller.is_open(id)),
            _ => None,
        };
        let some = more.is_some();
        if let Some((id, text)) = more {
            ear.hear(t, News::Partial { id, text: &text })?;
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
        if !w.wait(None)? {
            return Ok(());
        }
        if some {
            std::thread::sleep(GAP.saturating_sub(began.elapsed()));
        }
    }
}

// ---- stopping ----

/// Ask whoever works on a thread to stop. Says nothing about whether he has.
pub fn ask_to_stop(dir: &Path) -> Result<(), String> {
    match OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(dir.join(STOP)) {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("ask it to stop: {e}")),
    }
}

/// Ask, and wait until the work has ended. `Ok(false)`: nothing was working on it.
pub fn stop(dir: &Path, patience: Duration) -> Result<bool, String> {
    let mut w = Waiter::new(dir)?;
    let began = Instant::now();
    let mut asked = false;
    loop {
        w.arm(dir);
        if !journal::in_use(dir)? {
            let _ = fs::remove_file(dir.join(STOP));
            return Ok(asked);
        }
        if began.elapsed() >= patience {
            return Err("it was asked to stop and has not ended yet".to_string());
        }
        // Again after a while, in case the work had only just begun and had not listened yet.
        ask_to_stop(dir)?;
        asked = true;
        w.wait(Some(Duration::from_secs(1)))?;
    }
}

/// For whoever works on a thread: from now on, being asked to stop is a Ctrl-C.
pub fn heed(dir: &Path) -> Result<(), String> {
    let file = dir.join(STOP);
    // Meant for work that is over.
    let _ = fs::remove_file(&file);
    let (dir, mut w): (PathBuf, _) = (dir.to_path_buf(), Waiter::new(dir)?);
    std::thread::spawn(move || loop {
        if file.exists() {
            let _ = fs::remove_file(&file);
            unsafe { libc::kill(libc::getpid(), libc::SIGINT) };
            return;
        }
        w.arm(&dir);
        if !file.exists() && w.wait(None).is_err() {
            return;
        }
    });
    Ok(())
}

// ---- being woken ----

/// Sleeps until a thread's folder, journal or live text changes, its worker ends, somebody presses
/// Ctrl-C, or nobody reads standard output any more.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
struct Waiter {
    queue: std::os::fd::OwnedFd,
    /// Watched files must stay open. The journal, the folder, and `live` with its inode.
    _held: [File; 2],
    live: Option<(File, u64)>,
    worker: Option<libc::pid_t>,
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
impl Waiter {
    fn new(dir: &Path) -> Result<Self, String> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let bad = |e: std::io::Error| format!("follow the thread: {e}");
        let queue = match unsafe { libc::kqueue() } {
            -1 => return Err(bad(std::io::Error::last_os_error())),
            fd => unsafe { OwnedFd::from_raw_fd(fd) },
        };
        unsafe { libc::fcntl(queue.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        let held = [File::open(dir.join(journal::FILE)).map_err(bad)?, File::open(dir).map_err(bad)?];
        let w = Self { queue, _held: held, live: None, worker: None };
        for f in &w._held {
            w.watch_file(f).map_err(bad)?;
        }
        for signal in [libc::SIGINT, libc::SIGTERM] {
            w.add(signal as usize, libc::EVFILT_SIGNAL, 0).map_err(bad)?;
        }
        let pipe = unsafe {
            let mut s: libc::stat = std::mem::zeroed();
            libc::fstat(1, &mut s) == 0 && s.st_mode & libc::S_IFMT == libc::S_IFIFO
        };
        if pipe {
            w.add(1, libc::EVFILT_WRITE, 0).map_err(bad)?;
        }
        Ok(w)
    }

    fn add(&self, ident: usize, filter: i16, fflags: u32) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let e = libc::kevent { ident, filter, flags: libc::EV_ADD | libc::EV_CLEAR, fflags, data: 0, udata: std::ptr::null_mut() };
        match unsafe { libc::kevent(self.queue.as_raw_fd(), &e, 1, std::ptr::null_mut(), 0, std::ptr::null()) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }

    fn watch_file(&self, f: &File) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        self.add(f.as_raw_fd() as usize, libc::EVFILT_VNODE, libc::NOTE_WRITE | libc::NOTE_EXTEND)
    }

    /// Watch what has come since the last time. Nothing that is missing is an error here.
    fn arm(&mut self, dir: &Path) {
        let inode = fs::metadata(dir.join(LIVE)).ok().map(|m| m.ino());
        if inode != self.live.as_ref().map(|l| l.1) {
            self.live = inode.zip(File::open(dir.join(LIVE)).ok()).map(|(i, f)| (f, i));
            if let Some((f, _)) = &self.live {
                let _ = self.watch_file(f);
            }
        }
        let worker = journal::worker(dir);
        if worker != self.worker {
            // If that one is gone already there will be no news of it, so it is asked for again.
            self.worker = worker.filter(|&p| self.add(p as usize, libc::EVFILT_PROC, libc::NOTE_EXIT).is_ok());
        }
    }

    /// `false`: nobody reads what is told.
    fn wait(&mut self, most: Option<Duration>) -> Result<bool, String> {
        use std::os::fd::AsRawFd;
        // Without a worker to watch, its end would go unnoticed.
        let most = most.or(self.worker.is_none().then_some(Duration::from_secs(1)));
        let time = most.map(|d| libc::timespec { tv_sec: d.as_secs() as libc::time_t, tv_nsec: d.subsec_nanos() as libc::c_long });
        let time = time.as_ref().map_or(std::ptr::null(), |t| t as *const libc::timespec);
        let mut got: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
        match unsafe { libc::kevent(self.queue.as_raw_fd(), std::ptr::null(), 0, got.as_mut_ptr(), 8, time) } {
            n if n >= 0 => Ok(!got[..n as usize].iter().any(|e| e.filter == libc::EVFILT_WRITE && e.flags & libc::EV_EOF != 0)),
            _ => match std::io::Error::last_os_error() {
                e if e.kind() == std::io::ErrorKind::Interrupted => Ok(true),
                e => Err(format!("follow the thread: {e}")),
            },
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "freebsd")))]
struct Waiter;

#[cfg(not(any(target_os = "macos", target_os = "freebsd")))]
impl Waiter {
    fn new(_: &Path) -> Result<Self, String> {
        Err("following work in another process needs macOS for now".to_string())
    }
    fn arm(&mut self, _: &Path) {}
    fn wait(&mut self, _: Option<Duration>) -> Result<bool, String> {
        Ok(false)
    }
}

/// Whether work can be left to a process of its own and followed here.
pub const POSSIBLE: bool = cfg!(any(target_os = "macos", target_os = "freebsd"));
