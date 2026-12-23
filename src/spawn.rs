//! Starting confined children on macOS: descriptors, process groups and their end.

use crate::exec::{End, Finished, Output};
use std::ffi::CString;
use std::fs::File;
use std::io::{Error, ErrorKind, Read};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::time::{Duration, Instant};

pub(crate) struct RawFdGuard(pub(crate) libc::c_int);

impl Drop for RawFdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

pub(crate) struct SpawnFileActions {
    pub(crate) raw: libc::posix_spawn_file_actions_t,
}

impl SpawnFileActions {
    pub(crate) fn new() -> Result<Self, String> {
        let mut raw: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        let rc = unsafe { libc::posix_spawn_file_actions_init(&mut raw) };
        if rc != 0 {
            return Err(format!(
                "posix_spawn_file_actions_init failed: {}",
                std::io::Error::from_raw_os_error(rc)
            ));
        }
        Ok(Self { raw })
    }
}

impl Drop for SpawnFileActions {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.raw);
        }
    }
}

pub(crate) struct SpawnAttr {
    pub(crate) raw: libc::posix_spawnattr_t,
}

impl SpawnAttr {
    pub(crate) fn new() -> Result<Self, String> {
        let mut raw: libc::posix_spawnattr_t = std::ptr::null_mut();
        let rc = unsafe { libc::posix_spawnattr_init(&mut raw) };
        if rc != 0 {
            return Err(format!(
                "posix_spawnattr_init failed: {}",
                std::io::Error::from_raw_os_error(rc)
            ));
        }
        Ok(Self { raw })
    }
}

impl Drop for SpawnAttr {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.raw);
        }
    }
}

/// Create a pipe whose endpoints are guaranteed `FD_CLOEXEC` and `>= 3` so `adddup2` onto
/// stdio descriptors `1`/`2` never aliases `fildes == newfildes`.
pub(crate) fn create_cloexec_pipe_above_stdio() -> Result<(File, RawFdGuard), String> {
    let mut fds = [-1 as libc::c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(format!("pipe failed: {}", std::io::Error::last_os_error()));
    }
    let mut rd_guard = RawFdGuard(fds[0]);
    let mut wr_guard = RawFdGuard(fds[1]);

    for guard in [&mut rd_guard, &mut wr_guard] {
        if guard.0 <= 2 {
            let dup = unsafe { libc::fcntl(guard.0, libc::F_DUPFD_CLOEXEC, 3) };
            if dup < 0 {
                return Err(format!(
                    "fcntl(F_DUPFD_CLOEXEC) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            unsafe {
                libc::close(guard.0);
            }
            guard.0 = dup;
        } else if unsafe { libc::fcntl(guard.0, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(format!(
                "fcntl(F_SETFD, FD_CLOEXEC) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
    }

    let read_fd = rd_guard.0;
    rd_guard.0 = -1;
    let read_file = unsafe { File::from_raw_fd(read_fd) };
    Ok((read_file, wr_guard))
}

fn check(what: &str, rc: libc::c_int) -> Result<(), String> {
    match rc {
        0 => Ok(()),
        rc => Err(format!("{what} failed: {}", Error::from_raw_os_error(rc))),
    }
}

fn c_strings(all: &[String]) -> Result<Vec<CString>, String> {
    all.iter().map(|s| CString::new(s.as_str()).map_err(|_| "a NUL byte in a command".to_string())).collect()
}

/// Run a program in a process group of its own. Only three descriptors are open: output and error
/// share one stream, and standard input never delivers anything, but closes if Skein dies.
/// Returns once the group is gone.
pub(crate) fn run_group(
    argv: &[String],
    env: &[String],
    folder: &str,
    limit: Duration,
    max_output: usize,
    cancelled: fn() -> bool,
) -> Result<Finished, String> {
    let (argv, env) = (c_strings(argv)?, c_strings(env)?);
    let folder = c_strings(&[folder.to_string()])?;
    let pointers = |all: &[CString]| -> Vec<*mut libc::c_char> {
        all.iter().map(|s| s.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect()
    };
    let (mut out, out_end) = create_cloexec_pipe_above_stdio()?;
    let (lifeline, _held_open) = create_cloexec_pipe_above_stdio()?;
    if unsafe { libc::fcntl(out.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } != 0 {
        return Err(format!("make the pipe non-blocking: {}", Error::last_os_error()));
    }

    let mut actions = SpawnFileActions::new()?;
    let mut attr = SpawnAttr::new()?;
    let mut pid: libc::pid_t = 0;
    unsafe {
        let a = &mut actions.raw;
        check("connect input", libc::posix_spawn_file_actions_adddup2(a, lifeline.as_raw_fd(), 0))?;
        check("connect output", libc::posix_spawn_file_actions_adddup2(a, out_end.0, 1))?;
        check("connect errors", libc::posix_spawn_file_actions_adddup2(a, out_end.0, 2))?;
        check("enter the folder", libc::posix_spawn_file_actions_addchdir_np(a, folder[0].as_ptr()))?;
        // Rust ignores SIGPIPE, and a child would inherit that: `yes | head` would never end well.
        let mut signals: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut signals);
        check("clear the signal mask", libc::posix_spawnattr_setsigmask(&mut attr.raw, &signals))?;
        libc::sigaddset(&mut signals, libc::SIGPIPE);
        check("reset SIGPIPE", libc::posix_spawnattr_setsigdefault(&mut attr.raw, &signals))?;
        check("set the process group", libc::posix_spawnattr_setpgroup(&mut attr.raw, 0))?;
        let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT
            | libc::POSIX_SPAWN_SETPGROUP
            | libc::POSIX_SPAWN_SETSIGDEF
            | libc::POSIX_SPAWN_SETSIGMASK;
        check("set spawn flags", libc::posix_spawnattr_setflags(&mut attr.raw, flags as libc::c_short))?;
        let (argv, env) = (pointers(&argv), pointers(&env));
        check("start the command", libc::posix_spawn(&mut pid, argv[0], &actions.raw, &attr.raw, argv.as_ptr(), env.as_ptr()))?;
    }
    drop(out_end);
    let group = Group { pid };

    let mut output = Output::default();
    let watched = watch(&mut out, pid, limit, &mut output, max_output, cancelled);
    group.kill();
    let status = group.reap();
    // What was already printed. A process that left the group may still hold the pipe, so this
    // never waits for more.
    let mut chunk = [0u8; 65_536];
    for _ in 0..16 {
        match out.read(&mut chunk) {
            Ok(n) if n > 0 => output.push(&chunk[..n], max_output),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ => break,
        }
    }
    let end = match watched? {
        Some(stopped) => stopped,
        None if libc::WIFEXITED(status) => End::Exited(libc::WEXITSTATUS(status)),
        None => End::Signalled(libc::WTERMSIG(status)),
    };
    Ok(Finished { end, output })
}

/// A started process group. Its leader is not reaped until `reap`, so the number stays its own.
struct Group {
    pid: libc::pid_t,
}

impl Group {
    fn kill(&self) {
        unsafe {
            libc::kill(-self.pid, libc::SIGKILL);
            // In case the leader left its own group.
            libc::kill(self.pid, libc::SIGKILL);
        }
    }

    fn reap(&self) -> libc::c_int {
        let mut status = 0;
        while unsafe { libc::waitpid(self.pid, &mut status, 0) } < 0
            && Error::last_os_error().kind() == ErrorKind::Interrupted
        {}
        status
    }
}

/// Collect output until the leader exits (`None`), time runs out or the operator stops it.
/// The kernel wakes this for each event; it never polls (`I-18`).
fn watch(
    out: &mut File,
    pid: libc::pid_t,
    limit: Duration,
    output: &mut Output,
    max_output: usize,
    cancelled: fn() -> bool,
) -> Result<Option<End>, String> {
    let queue = match unsafe { libc::kqueue() } {
        -1 => return Err(format!("kqueue: {}", Error::last_os_error())),
        fd => RawFdGuard(fd),
    };
    let deadline = Instant::now() + limit;
    let event = |ident: usize, filter: i16, flags: u16, fflags: u32| libc::kevent {
        ident,
        filter,
        flags,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let add = |e: libc::kevent| match unsafe {
        libc::kevent(queue.0, &e, 1, std::ptr::null_mut(), 0, std::ptr::null())
    } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    };
    let fd = out.as_raw_fd() as usize;
    let watching = |e: Error| format!("watch the command: {e}");
    for signal in [libc::SIGINT, libc::SIGTERM] {
        add(event(signal as usize, libc::EVFILT_SIGNAL, libc::EV_ADD, 0)).map_err(watching)?;
    }
    add(event(fd, libc::EVFILT_READ, libc::EV_ADD, 0)).map_err(watching)?;
    match add(event(pid as usize, libc::EVFILT_PROC, libc::EV_ADD, libc::NOTE_EXIT)) {
        // It has already exited.
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => return Ok(None),
        added => added.map_err(watching)?,
    }

    let mut chunk = [0u8; 65_536];
    loop {
        if cancelled() {
            return Ok(Some(End::Cancelled));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Some(End::TimedOut));
        }
        let wait = libc::timespec {
            tv_sec: left.as_secs() as libc::time_t,
            tv_nsec: left.subsec_nanos() as libc::c_long,
        };
        let mut got = event(0, 0, 0, 0);
        match unsafe { libc::kevent(queue.0, std::ptr::null(), 0, &mut got, 1, &wait) } {
            0 => continue,
            1 => {}
            _ => match Error::last_os_error() {
                e if e.kind() == ErrorKind::Interrupted => continue,
                e => return Err(watching(e)),
            },
        }
        match got.filter {
            libc::EVFILT_PROC => return Ok(None),
            libc::EVFILT_READ => match out.read(&mut chunk) {
                // Closed early. The command may still run.
                Ok(0) => add(event(fd, libc::EVFILT_READ, libc::EV_DELETE, 0)).map_err(watching)?,
                Ok(n) => output.push(&chunk[..n], max_output),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(format!("read output: {e}")),
            },
            _ => {}
        }
    }
}
