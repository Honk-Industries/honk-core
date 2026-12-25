//! The terminal: raw mode that is always undone, keys, a borrowed full screen, and a small live
//! region under text that belongs to the terminal's own scrollback. libc only, no timer.

use crate::text::{fit, row_width, Look, Row};
use std::io::Write;
use std::os::fd::RawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

static PIPE: AtomicI32 = AtomicI32::new(-1);
static RESIZED: AtomicBool = AtomicBool::new(false);
static NUDGED: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicBool = AtomicBool::new(false);
static mut SAVED: Option<libc::termios> = None;

/// Bracketed paste off, cursor on, ordinary keys, end of a synchronized update.
const UNDO: &str = "\x1b[?2026l\x1b[?2004l\x1b[?25h\x1b[0m";

extern "C" fn on_signal(sig: libc::c_int) {
    if sig == libc::SIGWINCH {
        RESIZED.store(true, Ordering::SeqCst);
    } else {
        ENDED.store(true, Ordering::SeqCst);
    }
    unsafe { libc::write(PIPE.load(Ordering::SeqCst), b"!".as_ptr().cast(), 1) };
}

/// From another thread: there is something new to show. Once is enough until it was noticed, or the
/// pipe could fill up while nobody reads it.
pub fn nudge() {
    if !NUDGED.swap(true, Ordering::SeqCst) {
        unsafe { libc::write(PIPE.load(Ordering::SeqCst), b"!".as_ptr().cast(), 1) };
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    Text(String),
    Paste(String),
    Enter,
    NewLine,
    Tab,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    /// By words, as a shell does it.
    WordLeft,
    WordRight,
    CutWordLeft,
    CutWordRight,
    Ctrl(char),
}

pub enum Wake {
    Key(Key),
    Resize,
    /// Another process acted, or this one did.
    World,
    Time,
    End,
}

pub struct Term {
    pub look: Look,
    pub w: usize,
    pub h: usize,
    alt: bool,
    /// The full screen as last drawn.
    shown: Vec<String>,
    /// Widths of the live rows on screen, and the row the cursor is in.
    live: Vec<usize>,
    live_text: Vec<String>,
    live_at: usize,
    cursor: (usize, usize),
    input: Vec<u8>,
    pasting: Option<Vec<u8>>,
    pipe: RawFd,
    watch: RawFd,
    out: String,
    /// How many keys the last read brought. A person sends one.
    taken: usize,
    pub burst: bool,
    open: bool,
}

fn raw(on: bool) {
    unsafe {
        let saved = &raw const SAVED;
        let Some(old) = (*saved).as_ref() else { return };
        let mut t = *old;
        if on {
            libc::cfmakeraw(&mut t);
            t.c_oflag |= libc::OPOST | libc::ONLCR;
        }
        libc::tcsetattr(0, libc::TCSADRAIN, &t);
    }
}

fn say(s: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

impl Term {
    pub fn open(log: Option<&Path>) -> Result<Self, String> {
        unsafe {
            if libc::isatty(0) == 0 || libc::isatty(1) == 0 {
                return Err("the application needs a terminal".into());
            }
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return Err("cannot read the terminal's settings".into());
            }
            SAVED = Some(t);
            let mut fds = [0; 2];
            if libc::pipe(fds.as_mut_ptr()) != 0 {
                return Err("cannot make a pipe".into());
            }
            for fd in fds {
                libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            PIPE.store(fds[1], Ordering::SeqCst);
            for sig in [libc::SIGWINCH, libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
                libc::sigaction(sig, &sa, std::ptr::null_mut());
            }
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |p| {
                say(&format!("\x1b[?1049l{UNDO}\r\n"));
                raw(false);
                hook(p);
            }));
            let mut term = Self {
                look: Look::detect(true),
                w: 80,
                h: 24,
                alt: false,
                shown: Vec::new(),
                live: Vec::new(),
                live_text: Vec::new(),
                live_at: 0,
                cursor: (0, 0),
                input: Vec::new(),
                pasting: None,
                pipe: fds[0],
                watch: log.map_or(Ok(-1), watch)?,
                out: String::new(),
                taken: 0,
                burst: false,
                open: true,
            };
            term.measure();
            raw(true);
            term.typed_ahead();
            say("\x1b[?2004h");
            Ok(term)
        }
    }

    fn measure(&mut self) {
        unsafe {
            let mut ws: libc::winsize = std::mem::zeroed();
            if libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 {
                self.w = ws.ws_col as usize;
                self.h = (ws.ws_row as usize).max(4);
            }
        }
    }

    pub fn close(&mut self) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        self.leave_alt();
        self.erase_live();
        self.out += UNDO;
        self.flush();
        raw(false);
    }

    /// Ctrl-Z: stop, until the shell says to go on.
    pub fn suspend(&mut self) {
        self.lend(|| unsafe { libc::raise(libc::SIGSTOP) });
    }

    /// Give the terminal back for as long as something else needs it.
    pub fn lend<T>(&mut self, other: impl FnOnce() -> T) -> T {
        let alt = self.alt;
        self.close();
        let out = other();
        self.open = true;
        raw(true);
        self.typed_ahead();
        self.measure();
        self.out += "\x1b[?2004h";
        if alt {
            self.enter_alt();
        }
        self.flush();
        out
    }

    /// What was typed before the terminal was ours. There Enter arrives as a line feed, which is
    /// Ctrl-J here. Several lines are something pasted, and are not sent by themselves.
    fn typed_ahead(&mut self) {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&raw mut p, 1, 0) } < 1 {
            return;
        }
        let mut buf = [0u8; 4096];
        let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
        let typed = &mut buf[..n.max(0) as usize];
        if typed.iter().position(|b| *b == b'\n').is_some_and(|i| i + 1 == typed.len()) {
            typed[n as usize - 1] = b'\r';
        }
        self.input.extend_from_slice(typed);
    }

    pub fn flush(&mut self) {
        if !self.out.is_empty() {
            say(&self.out);
            self.out.clear();
        }
    }

    pub fn bell(&mut self) {
        self.out.push('\x07');
    }

    pub fn title(&mut self, t: &str) {
        self.out += &format!("\x1b]2;{t}\x07");
    }

    // ---- waiting ----

    /// Sleeps until something happens. `ms` is the time to the next thing already known to come.
    pub fn wait(&mut self, ms: Option<u64>) -> Wake {
        loop {
            if let Some(k) = self.take_key(false) {
                self.taken += 1;
                self.burst = self.taken > 1;
                return Wake::Key(k);
            }
            if ENDED.load(Ordering::SeqCst) {
                return Wake::End;
            }
            if RESIZED.swap(false, Ordering::SeqCst) {
                return Wake::Resize;
            }
            if NUDGED.swap(false, Ordering::SeqCst) {
                return Wake::World;
            }
            // A lone escape byte is a key only if nothing follows it soon.
            let unfinished = !self.input.is_empty();
            let timeout = if unfinished { 40 } else { ms.map_or(-1, |m| m.min(i32::MAX as u64) as i32) };
            let mut p = [0, self.pipe, self.watch].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
            let n = unsafe { libc::poll(p.as_mut_ptr(), 3, timeout) };
            if n < 0 {
                continue;
            }
            if n == 0 {
                match unfinished {
                    true => match self.take_key(true) {
                        Some(k) => return Wake::Key(k),
                        None => continue,
                    },
                    false => return Wake::Time,
                }
            }
            let mut buf = [0u8; 4096];
            if p[1].revents != 0 {
                unsafe { libc::read(self.pipe, buf.as_mut_ptr().cast(), 64) };
            }
            if p[0].revents != 0 {
                let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    return Wake::End;
                }
                self.input.extend_from_slice(&buf[..n as usize]);
                self.taken = 0;
                continue;
            }
            if p[2].revents != 0 {
                drain(self.watch);
                return Wake::World;
            }
        }
    }

    fn take_key(&mut self, give_up: bool) -> Option<Key> {
        const STOP: &[u8] = b"\x1b[201~";
        if let Some(mut got) = self.pasting.take() {
            got.append(&mut self.input);
            if let Some(i) = got.windows(STOP.len()).position(|w| w == STOP) {
                self.input = got.split_off(i + STOP.len());
                got.truncate(i);
                let text = String::from_utf8_lossy(&got).replace("\r\n", "\n").replace('\r', "\n");
                return Some(Key::Paste(text));
            }
            self.pasting = Some(got);
            return None;
        }
        let b = *self.input.first()?;
        let (key, used) = match b {
            b'\r' => (Some(Key::Enter), 1),
            b'\n' => (Some(Key::NewLine), 1),
            b'\t' => (Some(Key::Tab), 1),
            0x7f | 0x08 => (Some(Key::Backspace), 1),
            0x1b => match self.escape(give_up) {
                Some(x) => x,
                None if self.pasting.is_some() => return self.take_key(false),
                None => return None,
            },
            0..=0x1f => (Some(Key::Ctrl((b + 0x60) as char)), 1),
            _ => {
                let end = self.input.iter().position(|b| *b < 0x20 || *b == 0x7f).unwrap_or(self.input.len());
                match std::str::from_utf8(&self.input[..end]) {
                    Ok(s) => (Some(Key::Text(s.to_string())), end),
                    Err(e) if e.valid_up_to() > 0 => {
                        let n = e.valid_up_to();
                        (Some(Key::Text(String::from_utf8_lossy(&self.input[..n]).into_owned())), n)
                    }
                    // The rest of the character is still on its way.
                    Err(e) if e.error_len().is_none() && !give_up => return None,
                    Err(_) => (None, 1),
                }
            }
        };
        self.input.drain(..used);
        key.or_else(|| self.take_key(give_up))
    }

    fn escape(&mut self, give_up: bool) -> Option<(Option<Key>, usize)> {
        let i = &self.input;
        if i.len() == 1 {
            return give_up.then_some((Some(Key::Esc), 1));
        }
        match i[1] {
            b'\r' | b'\n' => Some((Some(Key::NewLine), 2)),
            0x1b => Some((Some(Key::Esc), 1)),
            b'[' | b'O' => {
                let end = i[2..].iter().position(|b| (0x40..=0x7e).contains(b));
                let Some(end) = end.map(|e| e + 2) else { return give_up.then_some((None, i.len())) };
                let key = match (&i[2..end], i[end]) {
                    (b"200", b'~') => {
                        self.input.drain(..=end);
                        self.pasting = Some(Vec::new());
                        return None;
                    }
                    // With Alt or Ctrl held down.
                    (b"1;3" | b"1;5", b'D') => Some(Key::WordLeft),
                    (b"1;3" | b"1;5", b'C') => Some(Key::WordRight),
                    (_, b'A') => Some(Key::Up),
                    (_, b'B') => Some(Key::Down),
                    (_, b'C') => Some(Key::Right),
                    (_, b'D') => Some(Key::Left),
                    (_, b'H') | (b"1" | b"7", b'~') => Some(Key::Home),
                    (_, b'F') | (b"4" | b"8", b'~') => Some(Key::End),
                    (b"3", b'~') => Some(Key::Delete),
                    (b"5", b'~') => Some(Key::PageUp),
                    (b"6", b'~') => Some(Key::PageDown),
                    _ => None,
                };
                Some((key, end + 1))
            }
            b'b' => Some((Some(Key::WordLeft), 2)),
            b'f' => Some((Some(Key::WordRight), 2)),
            b'd' => Some((Some(Key::CutWordRight), 2)),
            0x7f | 0x08 => Some((Some(Key::CutWordLeft), 2)),
            // Alt with another letter: nothing here uses it.
            _ => Some((None, 2)),
        }
    }

    pub fn resized(&mut self) {
        let old = self.w;
        self.measure();
        self.shown.clear();
        if self.alt {
            self.out += "\x1b[2J";
        } else if self.w != old && !self.live.is_empty() {
            // The terminal has wrapped the old rows again by itself. Climb over what they take now.
            let rows = |n: usize| n.max(1).div_ceil(self.w);
            let above: usize = self.live[..self.cursor.0].iter().map(|&n| rows(n)).sum();
            self.live_at = above + self.cursor.1 / self.w;
            self.live_text.clear();
        }
    }

    // ---- the borrowed full screen ----

    pub fn enter_alt(&mut self) {
        if !self.alt {
            self.erase_live();
            self.out += "\x1b[?1049h\x1b[2J";
            self.alt = true;
            self.shown.clear();
        }
    }

    pub fn leave_alt(&mut self) {
        if self.alt {
            self.out += "\x1b[?1049l";
            self.alt = false;
            self.shown.clear();
        }
    }

    /// Draws only the lines that differ from what is there.
    pub fn draw(&mut self, rows: &[Row], cursor: (usize, usize)) {
        self.enter_alt();
        let new: Vec<String> =
            (0..self.h).map(|i| rows.get(i).map_or(String::new(), |r| self.look.paint(&fit(r, self.w)))).collect();
        // Something happened, and none of it shows here.
        if self.shown == new && self.cursor == cursor {
            self.flush();
            return;
        }
        self.out += "\x1b[?2026h\x1b[?25l";
        for (i, line) in new.iter().enumerate() {
            if self.shown.get(i) != Some(line) {
                self.out += &format!("\x1b[{};1H\x1b[2K{line}", i + 1);
            }
        }
        self.shown = new;
        self.cursor = cursor;
        self.out += &format!("\x1b[{};{}H\x1b[?25h\x1b[?2026l", cursor.0 + 1, cursor.1 + 1);
        self.flush();
    }

    // ---- under the scrollback ----

    fn go_to_live_top(&mut self) {
        if self.live_at > 0 {
            self.out += &format!("\x1b[{}A", self.live_at);
        }
        self.out.push('\r');
    }

    pub fn erase_live(&mut self) {
        if !self.live.is_empty() {
            self.go_to_live_top();
            // From the very first corner tmux takes it for a cleared screen, and keeps a copy of it.
            self.out += " \x1b[J\r\x1b[K";
            self.live.clear();
            self.live_text.clear();
            self.live_at = 0;
        }
    }

    /// Adds finished lines to the scrollback, once and for good, and redraws the live rows below.
    pub fn print(&mut self, lines: &[Row], live: &[Row], cursor: (usize, usize)) {
        self.leave_alt();
        let live: Vec<Row> = live.iter().map(|r| fit(r, self.w)).collect();
        let text: Vec<String> = live.iter().map(|r| self.look.paint(r)).collect();
        if lines.is_empty() && text == self.live_text && cursor == self.cursor {
            self.flush();
            return;
        }
        self.out += "\x1b[?2026h\x1b[?25l";
        if lines.is_empty() && self.live_text.len() == text.len() {
            // Same shape: touch only the rows that changed.
            self.go_to_live_top();
            for (i, t) in text.iter().enumerate() {
                if i > 0 {
                    self.out += "\r\n";
                }
                if self.live_text[i] != *t {
                    self.out += &format!("\x1b[2K{t}");
                }
            }
        } else {
            self.erase_live();
            for l in lines {
                let painted = self.look.paint(l);
                self.out += &painted;
                self.out += "\r\n";
            }
            self.out += &text.join("\r\n");
        }
        let cursor = (cursor.0.min(text.len().saturating_sub(1)), cursor.1.min(self.w.saturating_sub(1)));
        let up = text.len().saturating_sub(1 + cursor.0);
        if up > 0 {
            self.out += &format!("\x1b[{up}A");
        }
        self.out.push('\r');
        if cursor.1 > 0 {
            self.out += &format!("\x1b[{}C", cursor.1);
        }
        self.out += "\x1b[?25h\x1b[?2026l";
        self.live = live.iter().map(row_width).collect();
        self.live_text = text;
        self.live_at = cursor.0;
        self.cursor = cursor;
        self.flush();
    }
}

/// Whatever goes wrong, the terminal is given back.
impl Drop for Term {
    fn drop(&mut self) {
        self.close();
    }
}

/// A descriptor that becomes readable when the file grows. Nothing runs until then.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub fn watch(path: &Path) -> Result<RawFd, String> {
    use std::os::fd::IntoRawFd;
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?.into_raw_fd();
    unsafe {
        let kq = libc::kqueue();
        let mut ev: libc::kevent = std::mem::zeroed();
        ev.ident = file as usize;
        ev.filter = libc::EVFILT_VNODE;
        ev.flags = libc::EV_ADD | libc::EV_CLEAR;
        ev.fflags = libc::NOTE_WRITE | libc::NOTE_EXTEND;
        if kq < 0 || libc::kevent(kq, &ev, 1, std::ptr::null_mut(), 0, std::ptr::null()) != 0 {
            return Err("cannot watch for changes".into());
        }
        Ok(kq)
    }
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub fn drain(kq: RawFd) {
    unsafe {
        let mut ev: libc::kevent = std::mem::zeroed();
        let now: libc::timespec = std::mem::zeroed();
        while libc::kevent(kq, std::ptr::null(), 0, &mut ev, 1, &now) > 0 {}
    }
}

#[cfg(target_os = "linux")]
pub fn watch(path: &Path) -> Result<RawFd, String> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if fd < 0 || libc::inotify_add_watch(fd, name.as_ptr(), libc::IN_MODIFY) < 0 {
            return Err("cannot watch for changes".into());
        }
        Ok(fd)
    }
}

#[cfg(target_os = "linux")]
pub fn drain(fd: RawFd) {
    let mut buf = [0u8; 4096];
    while unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}
