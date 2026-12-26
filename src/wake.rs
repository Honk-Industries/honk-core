//! To sleep until something happens: a process ends, a file grows, a signal comes, nobody reads the
//! output any more. The system does the waiting, with kqueue or with epoll, so nothing here looks
//! again and again.

use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

/// Why it woke. A signal or the end of the time says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woke {
    Ended,
    Grew,
    Signal,
    /// Nobody reads standard output any more.
    Unread,
}

fn bad(e: Error) -> String {
    format!("follow the thread: {e}")
}

fn own(fd: libc::c_int) -> Result<OwnedFd, String> {
    match fd {
        -1 => Err(bad(Error::last_os_error())),
        fd => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
    }
}

/// Whether the process was there to be watched.
fn there(added: io::Result<()>) -> Result<bool, String> {
    match added {
        Ok(()) => Ok(true),
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ok(false),
        Err(e) => Err(bad(e)),
    }
}

/// The result of a wait: how many, none if a signal came first.
fn came(n: libc::c_int) -> Result<usize, String> {
    match n {
        n if n >= 0 => Ok(n as usize),
        _ => match Error::last_os_error() {
            e if e.kind() == ErrorKind::Interrupted => Ok(0),
            e => Err(bad(e)),
        },
    }
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod system {
    use super::*;

    pub struct Queue(OwnedFd);

    impl Queue {
        pub fn new() -> Result<Self, String> {
            let queue = own(unsafe { libc::kqueue() })?;
            unsafe { libc::fcntl(queue.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
            Ok(Self(queue))
        }

        fn add(&self, ident: usize, filter: i16, fflags: u32) -> io::Result<()> {
            let mut e: libc::kevent = unsafe { std::mem::zeroed() };
            (e.ident, e.filter, e.flags, e.fflags) = (ident, filter, libc::EV_ADD | libc::EV_CLEAR, fflags);
            match unsafe { libc::kevent(self.0.as_raw_fd(), &e, 1, std::ptr::null_mut(), 0, std::ptr::null()) } {
                0 => Ok(()),
                _ => Err(Error::last_os_error()),
            }
        }

        /// `false`: there is no such process any more.
        pub fn process(&mut self, pid: libc::pid_t) -> Result<bool, String> {
            there(self.add(pid as usize, libc::EVFILT_PROC, libc::NOTE_EXIT))
        }

        /// The file must stay open.
        pub fn file(&mut self, f: &File) -> Result<(), String> {
            self.add(f.as_raw_fd() as usize, libc::EVFILT_VNODE, libc::NOTE_WRITE | libc::NOTE_EXTEND).map_err(bad)
        }

        pub fn signals(&mut self) -> Result<(), String> {
            let one = |s: &libc::c_int| self.add(*s as usize, libc::EVFILT_SIGNAL, 0).map_err(bad);
            [libc::SIGINT, libc::SIGTERM].iter().try_for_each(one)
        }

        /// Standard output, which is a pipe.
        pub fn output(&mut self) -> Result<(), String> {
            self.add(1, libc::EVFILT_WRITE, 0).map_err(bad)
        }

        pub fn wait(&self, most: Option<Duration>) -> Result<Vec<Woke>, String> {
            let time = most.map(|d| libc::timespec {
                tv_sec: d.as_secs() as libc::time_t,
                tv_nsec: d.subsec_nanos() as libc::c_long,
            });
            let time = time.as_ref().map_or(std::ptr::null(), |t| t as *const libc::timespec);
            let mut got: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
            let n = came(unsafe { libc::kevent(self.0.as_raw_fd(), std::ptr::null(), 0, got.as_mut_ptr(), 8, time) })?;
            let what = |e: &libc::kevent| match e.filter {
                libc::EVFILT_PROC => Some(Woke::Ended),
                libc::EVFILT_VNODE => Some(Woke::Grew),
                libc::EVFILT_SIGNAL => Some(Woke::Signal),
                _ => (e.flags & libc::EV_EOF != 0).then_some(Woke::Unread),
            };
            Ok(got[..n].iter().filter_map(what).collect())
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;

    pub struct Queue {
        queue: OwnedFd,
        /// What it waits for has to stay open.
        held: Vec<OwnedFd>,
        signals: bool,
    }

    impl Queue {
        pub fn new() -> Result<Self, String> {
            let queue = own(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })?;
            Ok(Self { queue, held: Vec::new(), signals: false })
        }

        fn add(&self, fd: libc::c_int, events: libc::c_int, what: Woke) -> Result<(), String> {
            // Once for each time that something happens, or a file that has grown would never let it sleep.
            let mut e = libc::epoll_event { events: (events | libc::EPOLLET) as u32, u64: what as u64 };
            match unsafe { libc::epoll_ctl(self.queue.as_raw_fd(), libc::EPOLL_CTL_ADD, fd, &mut e) } {
                0 => Ok(()),
                _ => Err(bad(Error::last_os_error())),
            }
        }

        /// `false`: there is no such process any more. An old kernel cannot tell, which is an error.
        pub fn process(&mut self, pid: libc::pid_t) -> Result<bool, String> {
            let end = match unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as libc::c_int {
                -1 => return there(Err(Error::last_os_error())),
                fd => unsafe { OwnedFd::from_raw_fd(fd) },
            };
            self.add(end.as_raw_fd(), libc::EPOLLIN, Woke::Ended)?;
            self.held.push(end);
            Ok(true)
        }

        /// The file must stay open.
        pub fn file(&mut self, f: &File) -> Result<(), String> {
            let news = own(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })?;
            let name = std::ffi::CString::new(format!("/proc/self/fd/{}", f.as_raw_fd())).map_err(|e| e.to_string())?;
            if unsafe { libc::inotify_add_watch(news.as_raw_fd(), name.as_ptr(), libc::IN_MODIFY) } == -1 {
                return Err(bad(Error::last_os_error()));
            }
            self.add(news.as_raw_fd(), libc::EPOLLIN, Woke::Grew)?;
            self.held.push(news);
            Ok(())
        }

        pub fn signals(&mut self) -> Result<(), String> {
            self.signals = true;
            Ok(())
        }

        /// Standard output, which is a pipe.
        pub fn output(&mut self) -> Result<(), String> {
            self.add(1, 0, Woke::Unread)
        }

        pub fn wait(&self, most: Option<Duration>) -> Result<Vec<Woke>, String> {
            // A signal ends a wait but not one that has yet to begin, so whoever wants to hear of them
            // looks up once a second.
            let most =
                if self.signals { Some(most.unwrap_or(Duration::MAX).min(Duration::from_secs(1))) } else { most };
            // Rounded up, or the last moment before the end would be spent without sleeping.
            let time = most.map_or(-1, |d| d.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int);
            let mut got: [libc::epoll_event; 8] = unsafe { std::mem::zeroed() };
            let n = came(unsafe { libc::epoll_wait(self.queue.as_raw_fd(), got.as_mut_ptr(), 8, time) })?;
            let what = |e: &libc::epoll_event| {
                let is = e.u64;
                [Woke::Ended, Woke::Grew, Woke::Signal, Woke::Unread].into_iter().find(|w| *w as u64 == is)
            };
            Ok(got[..n].iter().filter_map(what).collect())
        }
    }
}

pub use system::Queue;
