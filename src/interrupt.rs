//! Being asked to stop: signals, and a request that is not waited for any longer once somebody has.

use crate::config::SkeinConfig;
use crate::credential::begun;
use crate::follow::Live;
use crate::http_client::{dispatch, unknown_cost, Api, ModelReply, ReplyStatus};
use crate::money::PicoUsd;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);
/// Both ends of a pipe that wakes whoever waits for a reply. Made once and never closed, so that a
/// late signal cannot write into some other file.
static WAKE: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

pub(crate) fn wake() {
    let fd = WAKE[1].load(Ordering::SeqCst);
    if fd >= 0 {
        unsafe { libc::write(fd, b"!".as_ptr().cast(), 1) };
    }
}

/// The first signal asks the run to stop at the next safe boundary. A second Ctrl-C ends the
/// process at once; the journal then shows the interrupted effect as unknown. A SIGTERM can come
/// from two windows that stop the same work, and twice means no more than once.
extern "C" fn handle_cancel_signal(sig: libc::c_int) {
    if CANCEL_REQUESTED.swap(true, Ordering::SeqCst) && sig == libc::SIGINT {
        unsafe { libc::_exit(128 + sig) };
    }
    wake();
}

/// Install POSIX SIGINT/SIGTERM handlers that request cancellation strictly at safe boundaries.
/// Uses SA_RESTART so in-flight durable log writes finish cleanly before aborting at the boundary.
pub fn install_signal_handlers() {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = handle_cancel_signal as *const () as usize;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        let _ = libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        let _ = libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
    }
}

pub fn is_cancelled() -> bool {
    CANCEL_REQUESTED.load(Ordering::SeqCst)
}

/// Make the pipe, if there is none yet.
fn prepare() -> Result<(), String> {
    if WAKE[0].load(Ordering::SeqCst) >= 0 {
        return Ok(());
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(format!("no pipe to wait on: {}", std::io::Error::last_os_error()));
    }
    for (fd, slot) in fds.into_iter().zip(&WAKE) {
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
        }
        slot.store(fd, Ordering::SeqCst);
    }
    Ok(())
}

fn wait(ms: libc::c_int) {
    let fd = WAKE[0].load(Ordering::SeqCst);
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    unsafe {
        libc::poll(&mut p, 1, ms);
        let mut taken = [0u8; 16];
        libc::read(fd, taken.as_mut_ptr().cast(), taken.len());
    }
}

/// Until something wakes it, a signal too, or time runs out. Look again before the next one: what
/// came before the pipe was there woke nobody.
pub(crate) fn sleep(longest: Duration) -> Result<(), String> {
    if WAKE[0].load(Ordering::SeqCst) < 0 {
        return prepare();
    }
    wait(longest.as_millis().clamp(1, 60_000) as libc::c_int);
    Ok(())
}

/// Do something that can take a while, and wait for it no longer than this or until somebody asks to stop.
/// It then goes on by itself until it is done, and nobody hears of it.
pub(crate) fn beside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    longest: Duration,
) -> Result<T, String> {
    prepare()?;
    let until = Instant::now() + longest;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        wake();
    });
    loop {
        match rx.try_recv() {
            Ok(done) => return Ok(done),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err("it broke off".into()),
            Err(_) if is_cancelled() => return Err("stopped_by_owner: you stopped it".into()),
            Err(_) => {}
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed_out: stopped at its time limit".into());
        }
        sleep(left)?;
    }
}

/// Send a request and wait for the reply. If the operator asks to stop meanwhile, the rest of the
/// reply is not waited for: what had arrived is kept, and the request counts as sent.
pub(crate) fn send_and_heed(
    cfg: &SkeinConfig,
    api_key: Option<&str>,
    session: &str,
    body: Vec<u8>,
    sane: Option<PicoUsd>,
    timeout: Duration,
    mut live: Live,
) -> ModelReply {
    // The intent is on record by now, which takes a while.
    if is_cancelled() {
        return ModelReply::not_sent("you stopped it before anything was sent".to_string());
    }
    if let Err(e) = prepare() {
        return ModelReply::not_sent(format!("nothing was sent: {e}"));
    }
    let so_far = live.text();
    let (tx, rx) = std::sync::mpsc::channel();
    let (route, key, session) = (cfg.route.clone(), api_key.map(str::to_string), session.to_string());
    std::thread::spawn(move || {
        let _ = tx.send(dispatch(&route, key.as_deref(), &session, &body, sane, timeout, &mut |l| live.hear(l)));
        wake();
    });
    loop {
        match rx.try_recv() {
            Ok(reply) => return reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(e) => {
                let error = format!("the reply could not be read: {e}");
                return ModelReply::without_reply(
                    ReplyStatus::NoReply,
                    unknown_cost(Api::of(&cfg.route), &error),
                    error,
                );
            }
        }
        if is_cancelled() {
            let error = "you stopped it while the reply was on its way".to_string();
            let mut reply =
                ModelReply::without_reply(ReplyStatus::Incomplete, unknown_cost(Api::of(&cfg.route), &error), error);
            reply.text = so_far.lock().map(|t| t.clone()).unwrap_or_default();
            if let Some(key) = api_key.filter(|k| !k.is_empty()) {
                // It may have been stopped in the middle of the key.
                let sound = if reply.text.contains(key) { 0 } else { reply.text.len() - begun(&reply.text, key) };
                reply.text.truncate(sound);
            }
            return reply;
        }
        wait(-1);
    }
}
