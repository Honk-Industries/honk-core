//! Starting confined children on macOS: descriptors, process groups and their end.

use crate::exec::{End, Finished, Output};
use crate::journal::Used;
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
            return Err(format!("posix_spawn_file_actions_init failed: {}", std::io::Error::from_raw_os_error(rc)));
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
            return Err(format!("posix_spawnattr_init failed: {}", std::io::Error::from_raw_os_error(rc)));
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
                return Err(format!("fcntl(F_DUPFD_CLOEXEC) failed: {}", std::io::Error::last_os_error()));
            }
            unsafe {
                libc::close(guard.0);
            }
            guard.0 = dup;
        } else if unsafe { libc::fcntl(guard.0, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(format!("fcntl(F_SETFD, FD_CLOEXEC) failed: {}", std::io::Error::last_os_error()));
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
    mark: &Mark,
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
        check(
            "start the command",
            libc::posix_spawn(&mut pid, argv[0], &actions.raw, &attr.raw, argv.as_ptr(), env.as_ptr()),
        )?;
    }
    drop(out_end);
    let group = Group { pid };

    let mut output = Output::default();
    let watched = watch(&mut out, pid, limit, &mut output, max_output, cancelled);
    group.end_leader();
    let others = mark.others(pid);
    group.kill();
    let (status, own) = group.reap();
    let left = mark.end_all().err();
    let used = own.zip(others.ok()).map(|(own, (others, all))| add(&own, &others, all));
    // What was already printed. This never waits for more.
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
    Ok(Finished { end, output, left, used, kept: None })
}

extern "C" {
    /// Whether the sandbox of a process allows something: 0 yes, 1 no. Not in Apple's documentation,
    /// like the rest of the sandbox, and used by every browser.
    fn sandbox_check(pid: libc::pid_t, operation: *const libc::c_char, filter: libc::c_int, ...) -> libc::c_int;
}

/// A name nobody else knows, which only the sandbox of one command may look up. A process can leave
/// its group, its session and its environment, but not its sandbox.
pub(crate) struct Mark {
    pub(crate) name: CString,
    /// Another such name, which nobody may look up.
    other: CString,
}

impl Mark {
    pub(crate) fn new() -> Result<Self, String> {
        let name = || CString::new(format!("skein.{}", crate::durability::random_hex()?)).map_err(|e| e.to_string());
        Ok(Self { name: name()?, other: name()? })
    }

    /// The other name comes first, and that matters. What may not look it up is in a sandbox for
    /// good, and if it then may look up this one, the sandbox is ours. The other way round, a
    /// stranger that enters a sandbox of its own between the two questions would look the same.
    fn is_on(&self, pid: libc::pid_t) -> bool {
        const GLOBAL_NAME: libc::c_int = 2;
        const NO_REPORT: libc::c_int = 0x4000_0000;
        let asked = |name: &CString| unsafe {
            sandbox_check(pid, c"mach-lookup".as_ptr(), GLOBAL_NAME | NO_REPORT, name.as_ptr())
        };
        asked(&self.other) == 1 && asked(&self.name) == 0
    }

    /// What the leader did not wait for, and so is not in its count: each with what it waited for itself.
    /// Read before they are ended, as it is gone with them. And how many there were, with those that
    /// ended before they could be read.
    fn others(&self, leader: libc::pid_t) -> Result<(Vec<libc::rusage_info_v2>, usize), String> {
        let mut pids = own_processes()?;
        pids.retain(|&p| p != leader && self.is_on(p));
        // Parents first, but for when the numbers begin again: one that ends meanwhile is then missed,
        // and not counted twice.
        pids.sort_unstable();
        let read = |&pid: &libc::pid_t| unsafe {
            let mut u: libc::rusage_info_v2 = std::mem::zeroed();
            (libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut u).cast()) == 0).then_some(u)
        };
        Ok((pids.iter().filter_map(read).collect(), pids.len()))
    }

    /// End every process that bears this mark, one by one, until there is none.
    fn end_all(&self) -> Result<(), String> {
        let until = Instant::now() + Duration::from_secs(5);
        // One that forks and exits while the list is gone through can be missed, so look again.
        let mut none = 0;
        while none < 3 {
            if Instant::now() > until {
                return Err("a process it started could not be ended".to_string());
            }
            let ours: Vec<_> = own_processes()?.into_iter().filter(|&p| self.is_on(p)).collect();
            none = if ours.is_empty() { none + 1 } else { 0 };
            for pid in &ours {
                unsafe { libc::kill(*pid, libc::SIGKILL) };
            }
            if !ours.is_empty() {
                // One that was killed is still there for a moment.
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }
}

/// The count of the leader and of all it waited for, and that of the others. One of them is the
/// companion of `exec::START`. How much memory any more of them held at most is not known.
fn add(own: &libc::rusage, others: &[libc::rusage_info_v2], all: usize) -> Used {
    let us = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    #[allow(deprecated)] // The other way is one more dependency.
    let (n, d) = unsafe {
        let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
        libc::mach_timebase_info(&mut base);
        (u64::from(base.numer), u64::from(base.denom).max(1))
    };
    let ticks = |of: fn(&libc::rusage_info_v2) -> u64| others.iter().map(of).sum::<u64>() * n / d / 1000;
    Used {
        user_us: us(own.ru_utime) + ticks(|u| u.ri_user_time + u.ri_child_user_time),
        system_us: us(own.ru_stime) + ticks(|u| u.ri_system_time + u.ri_child_system_time),
        // In bytes here, in kilobytes elsewhere.
        peak_rss_bytes: (all <= 1).then_some(own.ru_maxrss as u64),
    }
}

/// Every process of this user but this one.
fn own_processes() -> Result<Vec<libc::pid_t>, String> {
    const OF_USER: u32 = 4;
    let list = |all: &mut [libc::pid_t]| {
        let room = std::mem::size_of_val(all) as libc::c_int;
        let to = if all.is_empty() { std::ptr::null_mut() } else { all.as_mut_ptr().cast() };
        match unsafe { libc::proc_listpids(OF_USER, libc::getuid(), to, room) } {
            n if n > 0 => Ok(n as usize / std::mem::size_of::<libc::pid_t>()),
            _ => Err(format!("list the processes: {}", Error::last_os_error())),
        }
    };
    // Some may start between the two calls.
    let mut all = vec![0; list(&mut [])? + 256];
    let n = list(&mut all)?;
    all.truncate(n);
    all.retain(|&p| p > 1 && p != std::process::id() as libc::pid_t);
    Ok(all)
}

/// A started process group. Its leader is not reaped until `reap`, so the number stays its own.
struct Group {
    pid: libc::pid_t,
}

impl Group {
    /// By its number, as it may have left its own group. From here on it waits for nobody, so its count
    /// is final. When a command is stopped, the rest of its group lives 2 or 3 ms longer than it.
    fn end_leader(&self) {
        unsafe {
            libc::kill(self.pid, libc::SIGKILL);
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let flags = libc::WEXITED | libc::WNOWAIT;
            while libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, flags) < 0
                && Error::last_os_error().kind() == ErrorKind::Interrupted
            {}
        }
    }

    fn kill(&self) {
        unsafe { libc::kill(-self.pid, libc::SIGKILL) };
    }

    /// How it ended, and what it and all it waited for used, if the system says so.
    fn reap(&self) -> (libc::c_int, Option<libc::rusage>) {
        let mut status = 0;
        let mut used: libc::rusage = unsafe { std::mem::zeroed() };
        loop {
            match unsafe { libc::wait4(self.pid, &mut status, 0, &mut used) } {
                -1 if Error::last_os_error().kind() == ErrorKind::Interrupted => {}
                -1 => return (status, None),
                _ => return (status, Some(used)),
            }
        }
    }
}

/// Collect output until the leader exits (`None`), time runs out or the operator stops it.
/// The kernel wakes this for each event; it never polls.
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
    let add = |e: libc::kevent| match unsafe { libc::kevent(queue.0, &e, 1, std::ptr::null_mut(), 0, std::ptr::null()) }
    {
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
        let wait =
            libc::timespec { tv_sec: left.as_secs() as libc::time_t, tv_nsec: left.subsec_nanos() as libc::c_long };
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
