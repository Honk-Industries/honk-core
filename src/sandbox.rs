//! Orthogonal OS execution confinement backend (Phase 2A, ADR-0006, I-4, I-13).
//!
//! Strictly separate from `src/policy.rs`: determines *where* and under what OS confinement
//! a tool worker runs, publishes an explicit per-backend capability matrix, and fails closed
//! on disabled or unsupported backends.

use crate::config::{ExecutionBackendKind, ExecutionConfig, ReadToolConfig};
use crate::durability::sha256_hex;
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::FromRawFd;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::{Arc, Condvar, Mutex};
#[cfg(target_os = "macos")]
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCapabilityMatrix {
    pub backend: &'static str,
    pub host_os: &'static str,
    pub supported_on_host: bool,
    pub filesystem_read_allowlist: bool,
    pub filesystem_write_deny: bool,
    pub network_deny: bool,
    pub keychain_ipc_deny: bool,
    pub fd_scrubbing: bool,
    pub env_scrubbing: bool,
    pub unsupported_reason: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinedReadResult {
    pub bytes_read: u64,
    pub file_size: u64,
    pub truncated: bool,
    pub content_sha256: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct ConfinedProcessOutput {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Static macOS Seatbelt SBPL profile using `-D` parameters only (zero string interpolation).
pub const SEATBELT_READ_PROFILE: &str = r#"(version 1)
(deny default)
(import "system.sb")
(deny file-write*)
(deny network*)
(deny process-fork)
(deny process-exec)
(deny mach-lookup
  (global-name "com.apple.SecurityServer")
  (global-name "com.apple.securityd")
  (global-name "com.apple.securityd.xpc")
  (global-name "com.apple.secd")
  (global-name "com.apple.security.agent")
  (global-name "com.apple.security.authhost"))
(allow process-exec (literal (param "EXE")))
(allow file-read-data (literal (param "EXE")) (literal (param "TARGET")))
(allow file-read-metadata (literal (param "EXE")) (literal (param "TARGET")))
(allow file-map-executable (literal (param "EXE")))
;; Match exact operations (`file-read-data`, `file-read-metadata`) alongside `file-read*`:
;; in macOS SBPL, more-specific earlier `allow file-read-data` shadows a later wildcard
;; `deny file-read*` unless the specific operations are denied explicitly.
;; Deny both authoritative OS passwd home (PW_HOME / PW_CANON_HOME) and HOME env
;; (ENV_HOME / ENV_CANON_HOME) so mutating or unsetting HOME cannot weaken exclusions.
(deny file-read* file-read-data file-read-metadata
  (subpath "/Library/Keychains")
  (subpath (string-append (param "PW_HOME") "/Library/Keychains"))
  (subpath (string-append (param "PW_HOME") "/.ssh"))
  (subpath (string-append (param "PW_HOME") "/.aws"))
  (subpath (string-append (param "PW_HOME") "/.gnupg"))
  (subpath (string-append (param "PW_HOME") "/.hermes"))
  (literal (string-append (param "PW_HOME") "/.netrc"))
  (subpath (string-append (param "PW_CANON_HOME") "/Library/Keychains"))
  (subpath (string-append (param "PW_CANON_HOME") "/.ssh"))
  (subpath (string-append (param "PW_CANON_HOME") "/.aws"))
  (subpath (string-append (param "PW_CANON_HOME") "/.gnupg"))
  (subpath (string-append (param "PW_CANON_HOME") "/.hermes"))
  (literal (string-append (param "PW_CANON_HOME") "/.netrc"))
  (subpath (string-append (param "ENV_HOME") "/Library/Keychains"))
  (subpath (string-append (param "ENV_HOME") "/.ssh"))
  (subpath (string-append (param "ENV_HOME") "/.aws"))
  (subpath (string-append (param "ENV_HOME") "/.gnupg"))
  (subpath (string-append (param "ENV_HOME") "/.hermes"))
  (literal (string-append (param "ENV_HOME") "/.netrc"))
  (subpath (string-append (param "ENV_CANON_HOME") "/Library/Keychains"))
  (subpath (string-append (param "ENV_CANON_HOME") "/.ssh"))
  (subpath (string-append (param "ENV_CANON_HOME") "/.aws"))
  (subpath (string-append (param "ENV_CANON_HOME") "/.gnupg"))
  (subpath (string-append (param "ENV_CANON_HOME") "/.hermes"))
  (literal (string-append (param "ENV_CANON_HOME") "/.netrc")))
"#;

pub fn capability_matrix(kind: ExecutionBackendKind) -> BackendCapabilityMatrix {
    let host_os = std::env::consts::OS;
    match kind {
        ExecutionBackendKind::Seatbelt => {
            #[cfg(target_os = "macos")]
            let has_sandbox_exec = Path::new("/usr/bin/sandbox-exec").is_file();
            #[cfg(not(target_os = "macos"))]
            let has_sandbox_exec = false;

            if cfg!(target_os = "macos") && has_sandbox_exec {
                BackendCapabilityMatrix {
                    backend: "seatbelt",
                    host_os,
                    supported_on_host: true,
                    filesystem_read_allowlist: true,
                    filesystem_write_deny: true,
                    network_deny: true,
                    keychain_ipc_deny: true,
                    fd_scrubbing: true,
                    env_scrubbing: true,
                    unsupported_reason: None,
                }
            } else {
                BackendCapabilityMatrix {
                    backend: "seatbelt",
                    host_os,
                    supported_on_host: false,
                    filesystem_read_allowlist: false,
                    filesystem_write_deny: false,
                    network_deny: false,
                    keychain_ipc_deny: false,
                    fd_scrubbing: false,
                    env_scrubbing: false,
                    unsupported_reason: Some(
                        "seatbelt requires macOS with /usr/bin/sandbox-exec",
                    ),
                }
            }
        }
        ExecutionBackendKind::Capsicum => BackendCapabilityMatrix {
            backend: "capsicum",
            host_os,
            supported_on_host: false,
            filesystem_read_allowlist: false,
            filesystem_write_deny: false,
            network_deny: false,
            keychain_ipc_deny: false,
            fd_scrubbing: false,
            env_scrubbing: false,
            unsupported_reason: Some("capsicum confinement backend is unimplemented (fail closed)"),
        },
        ExecutionBackendKind::Landlock => BackendCapabilityMatrix {
            backend: "landlock",
            host_os,
            supported_on_host: false,
            filesystem_read_allowlist: false,
            filesystem_write_deny: false,
            network_deny: false,
            keychain_ipc_deny: false,
            fd_scrubbing: false,
            env_scrubbing: false,
            unsupported_reason: Some("landlock confinement backend is unimplemented (fail closed)"),
        },
        ExecutionBackendKind::Disabled => BackendCapabilityMatrix {
            backend: "disabled",
            host_os,
            supported_on_host: false,
            filesystem_read_allowlist: false,
            filesystem_write_deny: false,
            network_deny: false,
            keychain_ipc_deny: false,
            fd_scrubbing: false,
            env_scrubbing: false,
            unsupported_reason: Some("confinement disabled; fail closed per I-4/I-13"),
        },
    }
}

pub fn ensure_backend_supported(
    kind: ExecutionBackendKind,
) -> Result<BackendCapabilityMatrix, String> {
    let m = capability_matrix(kind);
    if !m.supported_on_host {
        let code = if kind == ExecutionBackendKind::Disabled {
            "confinement_disabled_fail_closed"
        } else {
            "unsupported_confinement_backend"
        };
        return Err(format!(
            "{code}: backend={} host_os={} ({})",
            m.backend,
            m.host_os,
            m.unsupported_reason.unwrap_or("unsupported")
        ));
    }
    Ok(m)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeConfinementParams {
    pub pw_home: String,
    pub pw_canon_home: String,
    pub env_home: String,
    pub env_canon_home: String,
}

fn normalize_confinement_path_param(label: &str, value: &str) -> Result<String, String> {
    if value.is_empty()
        || !Path::new(value).is_absolute()
        || value
            .bytes()
            .any(|b| b == 0 || b == b'\n' || b == b'\r' || b.is_ascii_control())
    {
        return Err(format!(
            "invalid_confinement_param: {label} must be an absolute path without control characters"
        ));
    }
    let mut normalized = PathBuf::new();
    for comp in Path::new(value).components() {
        match comp {
            std::path::Component::ParentDir => {
                return Err(format!(
                    "invalid_confinement_param: {label} must not contain '..'"
                ));
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    let s = normalized
        .to_str()
        .ok_or_else(|| format!("invalid_confinement_param: non-UTF-8 {label}"))?;
    Ok(s.trim_end_matches('/').to_string())
}

fn resolve_passwd_home() -> Result<String, String> {
    let uid = unsafe { libc::getuid() };
    let mut buf_len = match unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) } {
        n if n > 0 => (n as usize).clamp(4096, 65_536),
        _ => 16_384,
    };
    loop {
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0u8; buf_len];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &mut pwd,
                buf.as_mut_ptr() as *mut libc::c_char,
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::EINTR {
            continue;
        }
        if rc == libc::ERANGE {
            if buf_len >= 1_048_576 {
                return Err(
                    "resolve_passwd_home_failed: getpwuid_r exceeded buffer limit".to_string(),
                );
            }
            buf_len = buf_len.saturating_mul(2).min(1_048_576);
            continue;
        }
        if rc != 0 {
            return Err(format!(
                "resolve_passwd_home_failed: getpwuid_r returned errno {rc}"
            ));
        }
        if result.is_null() || pwd.pw_dir.is_null() {
            return Err("resolve_passwd_home_failed: no passwd entry for current uid".to_string());
        }
        let dir_str = unsafe { CStr::from_ptr(pwd.pw_dir) }
            .to_str()
            .map_err(|_| "resolve_passwd_home_failed: non-UTF-8 pw_dir".to_string())?;
        return normalize_confinement_path_param("pw_dir", dir_str);
    }
}

fn canonicalize_home_param(label: &str, raw: &str) -> Result<String, String> {
    let lookup = if raw.is_empty() { "/" } else { raw };
    match std::fs::canonicalize(lookup) {
        Ok(p) => {
            let s = p
                .to_str()
                .ok_or_else(|| format!("invalid_confinement_param: non-UTF-8 canonical {label}"))?;
            normalize_confinement_path_param(label, s)
        }
        Err(_) => Ok(raw.to_string()),
    }
}

/// Resolve authoritative OS passwd home (`getpwuid_r(getuid())`) together with optional `HOME`
/// env override so mutable environment state cannot weaken Seatbelt credential exclusions.
pub fn resolve_home_params_with_env(
    env_home_os: Option<&OsStr>,
) -> Result<HomeConfinementParams, String> {
    let pw_home = resolve_passwd_home()?;
    let pw_canon_home = canonicalize_home_param("PW_CANON_HOME", &pw_home)?;

    let (env_home, env_canon_home) = match env_home_os {
        None => (pw_home.clone(), pw_canon_home.clone()),
        Some(os) if os.is_empty() => (pw_home.clone(), pw_canon_home.clone()),
        Some(os) => {
            let s = os
                .to_str()
                .ok_or_else(|| "invalid_home_env_for_confinement: non-UTF-8 HOME".to_string())?;
            let norm = normalize_confinement_path_param("HOME", s)?;
            let canon = canonicalize_home_param("ENV_CANON_HOME", &norm)?;
            (norm, canon)
        }
    };

    Ok(HomeConfinementParams {
        pw_home,
        pw_canon_home,
        env_home,
        env_canon_home,
    })
}

pub fn resolve_home_params() -> Result<HomeConfinementParams, String> {
    let env_home = std::env::var_os("HOME");
    resolve_home_params_with_env(env_home.as_deref())
}

#[cfg(target_os = "macos")]
struct RawFdGuard(libc::c_int);

#[cfg(target_os = "macos")]
impl Drop for RawFdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

#[cfg(target_os = "macos")]
struct SpawnFileActions {
    raw: libc::posix_spawn_file_actions_t,
}

#[cfg(target_os = "macos")]
impl SpawnFileActions {
    fn new() -> Result<Self, String> {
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

#[cfg(target_os = "macos")]
impl Drop for SpawnFileActions {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.raw);
        }
    }
}

#[cfg(target_os = "macos")]
struct SpawnAttr {
    raw: libc::posix_spawnattr_t,
}

#[cfg(target_os = "macos")]
impl SpawnAttr {
    fn new() -> Result<Self, String> {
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

#[cfg(target_os = "macos")]
impl Drop for SpawnAttr {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.raw);
        }
    }
}

/// Create a pipe whose endpoints are guaranteed `FD_CLOEXEC` and `>= 3` so `adddup2` onto
/// stdio descriptors `1`/`2` never aliases `fildes == newfildes`.
#[cfg(target_os = "macos")]
fn create_cloexec_pipe_above_stdio() -> Result<(File, RawFdGuard), String> {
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

/// Spawn `exe` inside macOS Seatbelt confinement with scrubbed env, atomic kernel-enforced
/// `POSIX_SPAWN_CLOEXEC_DEFAULT` descriptor isolation (zero numeric ceiling: only stdio 0/1/2
/// created by `file_actions` survive in the child), bounded stdout/stderr capture, and
/// event-driven Condvar timeout (zero polling).
#[cfg(target_os = "macos")]
pub fn spawn_confined_seatbelt(
    exe: &Path,
    allowed_target: &Path,
    args: &[&str],
    timeout: Duration,
    max_stdout_bytes: usize,
) -> Result<ConfinedProcessOutput, String> {
    ensure_backend_supported(ExecutionBackendKind::Seatbelt)?;

    let canon_exe = std::fs::canonicalize(exe)
        .map_err(|e| format!("canonicalize confined worker exe failed: {e}"))?;
    let exe_str = canon_exe
        .to_str()
        .ok_or_else(|| "non-UTF-8 worker executable path".to_string())?;
    let target_str = allowed_target
        .to_str()
        .ok_or_else(|| "non-UTF-8 confined target path".to_string())?;
    if exe_str.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
        || target_str.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
    {
        return Err("invalid control character in confined sandbox parameter".to_string());
    }
    let home = resolve_home_params()?;

    let (stdout_pipe, stdout_wr) = create_cloexec_pipe_above_stdio()?;
    let (stderr_pipe, stderr_wr) = create_cloexec_pipe_above_stdio()?;

    let mut file_actions = SpawnFileActions::new()?;
    let dev_null = CString::new("/dev/null").expect("static path has no NUL");
    let rc = unsafe {
        libc::posix_spawn_file_actions_addopen(
            &mut file_actions.raw,
            0,
            dev_null.as_ptr(),
            libc::O_RDONLY,
            0,
        )
    };
    if rc != 0 {
        return Err(format!(
            "posix_spawn_file_actions_addopen(/dev/null) failed: {}",
            std::io::Error::from_raw_os_error(rc)
        ));
    }
    let rc =
        unsafe { libc::posix_spawn_file_actions_adddup2(&mut file_actions.raw, stdout_wr.0, 1) };
    if rc != 0 {
        return Err(format!(
            "posix_spawn_file_actions_adddup2(stdout) failed: {}",
            std::io::Error::from_raw_os_error(rc)
        ));
    }
    let rc =
        unsafe { libc::posix_spawn_file_actions_adddup2(&mut file_actions.raw, stderr_wr.0, 2) };
    if rc != 0 {
        return Err(format!(
            "posix_spawn_file_actions_adddup2(stderr) failed: {}",
            std::io::Error::from_raw_os_error(rc)
        ));
    }

    let mut attr = SpawnAttr::new()?;
    let rc = unsafe {
        libc::posix_spawnattr_setflags(
            &mut attr.raw,
            libc::POSIX_SPAWN_CLOEXEC_DEFAULT as libc::c_short,
        )
    };
    if rc != 0 {
        return Err(format!(
            "posix_spawnattr_setflags(POSIX_SPAWN_CLOEXEC_DEFAULT) failed: {}",
            std::io::Error::from_raw_os_error(rc)
        ));
    }

    let sandbox_exec = CString::new("/usr/bin/sandbox-exec").expect("static path has no NUL");
    let mut argv_strings: Vec<String> = vec![
        "/usr/bin/sandbox-exec".to_string(),
        "-p".to_string(),
        SEATBELT_READ_PROFILE.to_string(),
        "-D".to_string(),
        format!("EXE={exe_str}"),
        "-D".to_string(),
        format!("TARGET={target_str}"),
        "-D".to_string(),
        format!("PW_HOME={}", home.pw_home),
        "-D".to_string(),
        format!("PW_CANON_HOME={}", home.pw_canon_home),
        "-D".to_string(),
        format!("ENV_HOME={}", home.env_home),
        "-D".to_string(),
        format!("ENV_CANON_HOME={}", home.env_canon_home),
        "--".to_string(),
        exe_str.to_string(),
    ];
    for a in args {
        argv_strings.push((*a).to_string());
    }
    let argv_c: Vec<CString> = argv_strings
        .into_iter()
        .map(|s| CString::new(s).map_err(|_| "NUL byte in confined worker argv".to_string()))
        .collect::<Result<_, _>>()?;
    let mut argv_ptrs: Vec<*mut libc::c_char> = argv_c
        .iter()
        .map(|s| s.as_ptr() as *mut libc::c_char)
        .collect();
    argv_ptrs.push(std::ptr::null_mut());

    let env_lc = CString::new("LC_ALL=C").expect("static env has no NUL");
    let envp_ptrs: [*mut libc::c_char; 2] = [env_lc.as_ptr() as *mut libc::c_char, std::ptr::null_mut()];

    let mut child_pid: libc::pid_t = 0;
    let spawn_rc = unsafe {
        libc::posix_spawn(
            &mut child_pid,
            sandbox_exec.as_ptr(),
            &file_actions.raw,
            &attr.raw,
            argv_ptrs.as_ptr(),
            envp_ptrs.as_ptr(),
        )
    };
    // Close parent's write ends immediately regardless of spawn outcome so readers observe EOF.
    drop(stdout_wr);
    drop(stderr_wr);
    if spawn_rc != 0 {
        return Err(format!(
            "spawn confined sandbox-exec worker failed: {}",
            std::io::Error::from_raw_os_error(spawn_rc)
        ));
    }

    // Event-driven watchdog (Condvar::wait_timeout, zero polling per I-18).
    let state = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let wd_state = Arc::clone(&state);
    let watchdog = thread::spawn(move || {
        let (lock, cvar) = &*wd_state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !guard.0 {
            let (g, res) = cvar
                .wait_timeout(guard, timeout)
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
            if !guard.0 && res.timed_out() {
                guard.1 = true;
                unsafe {
                    libc::kill(child_pid, libc::SIGKILL);
                }
                break;
            }
        }
    });

    let err_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.take(16_384).read_to_end(&mut buf);
        buf
    });

    let mut stdout_buf = Vec::new();
    let max_read = (max_stdout_bytes as u64).saturating_add(1);
    let read_res = stdout_pipe
        .take(max_read)
        .read_to_end(&mut stdout_buf)
        .map_err(|e| format!("read confined worker stdout failed: {e}"));
    if read_res.is_err() || stdout_buf.len() > max_stdout_bytes {
        unsafe {
            libc::kill(child_pid, libc::SIGKILL);
        }
    }

    // Non-reaping wait (WEXITED | WNOWAIT) keeps the exited zombie PID reserved until
    // the watchdog thread is stopped and joined, eliminating any post-reap PID-reuse SIGKILL race.
    loop {
        let mut siginfo: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                child_pid as libc::id_t,
                &mut siginfo,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            break;
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break;
    }

    let timed_out = {
        let (lock, cvar) = &*state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = true;
        let to = guard.1;
        cvar.notify_one();
        to
    };
    let _ = watchdog.join();

    // Only reap child_pid AFTER watchdog has exited.
    let mut raw_status: libc::c_int = 0;
    loop {
        let wr = unsafe { libc::waitpid(child_pid, &mut raw_status, 0) };
        if wr == child_pid {
            break;
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(format!("wait confined worker failed: {err}"));
    }
    let stderr_buf = err_reader.join().unwrap_or_default();
    read_res?;

    if stdout_buf.len() > max_stdout_bytes {
        return Err(format!(
            "confined_worker_output_bound_exceeded: stdout exceeded {max_stdout_bytes} bytes"
        ));
    }

    let exit_code = if libc::WIFEXITED(raw_status) {
        Some(libc::WEXITSTATUS(raw_status))
    } else {
        None
    };

    Ok(ConfinedProcessOutput {
        exit_code,
        timed_out,
        stdout: stdout_buf,
        stderr: stderr_buf,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn spawn_confined_seatbelt(
    _exe: &Path,
    _allowed_target: &Path,
    _args: &[&str],
    _timeout: Duration,
    _max_stdout_bytes: usize,
) -> Result<ConfinedProcessOutput, String> {
    ensure_backend_supported(ExecutionBackendKind::Seatbelt)?;
    Err("unsupported_confinement_backend: seatbelt requires macOS".to_string())
}

/// Execute the Phase 2A confined read tool in a fresh OS-confined `skein __confined-read` worker.
pub fn execute_confined_read(
    exec_cfg: &ExecutionConfig,
    read_cfg: &ReadToolConfig,
    canonical_path: &Path,
    wall_timeout: Duration,
) -> Result<ConfinedReadResult, String> {
    ensure_backend_supported(exec_cfg.backend)?;
    let exe: PathBuf = std::env::current_exe()
        .map_err(|e| format!("resolve current skein executable failed: {e}"))?;
    let target_str = canonical_path
        .to_str()
        .ok_or_else(|| "non-UTF-8 canonical target path".to_string())?;
    let max_file_s = read_cfg.max_file_bytes.to_string();
    let max_out_s = read_cfg.max_output_bytes.to_string();

    let effective_timeout = Duration::from_secs(exec_cfg.tool_timeout_seconds).min(wall_timeout);
    if effective_timeout.is_zero() {
        return Err("wall_time_exceeded: zero remaining timeout before confined read".to_string());
    }
    // JSON escaping can expand control chars up to 6x; bound parent pipe read strictly.
    let max_stdout_bytes = read_cfg
        .max_output_bytes
        .saturating_mul(6)
        .saturating_add(4096);

    let out = match exec_cfg.backend {
        ExecutionBackendKind::Seatbelt => spawn_confined_seatbelt(
            &exe,
            canonical_path,
            &[
                "__confined-read",
                "--path",
                target_str,
                "--max-file-bytes",
                &max_file_s,
                "--max-output-bytes",
                &max_out_s,
            ],
            effective_timeout,
            max_stdout_bytes,
        )?,
        other => {
            return Err(format!(
                "unsupported_confinement_backend: {}",
                other.as_str()
            ));
        }
    };

    if out.timed_out {
        return Err(format!(
            "confined_read_timeout: worker exceeded {} ms",
            effective_timeout.as_millis()
        ));
    }
    if out.exit_code != Some(0) {
        let stderr_text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "confined_read_failed (exit={:?}): {stderr_text}",
            out.exit_code
        ));
    }
    let parsed: ConfinedReadResult = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("invalid confined read worker JSON: {e}"))?;
    // Defense-in-depth parent verification of bounds and content digest.
    if parsed.file_size > read_cfg.max_file_bytes {
        return Err(format!(
            "file_size_bound_exceeded: {} > {}",
            parsed.file_size, read_cfg.max_file_bytes
        ));
    }
    if parsed.content.len() > read_cfg.max_output_bytes
        || parsed.bytes_read as usize != parsed.content.len()
    {
        return Err("confined_read_output_bound_mismatch".to_string());
    }
    if sha256_hex(parsed.content.as_bytes()) != parsed.content_sha256 {
        return Err("confined_read_digest_mismatch".to_string());
    }
    Ok(parsed)
}

/// Entry point executed inside the OS-confined child (`skein __confined-read`).
/// Opens target with O_RDONLY | O_NOFOLLOW | O_NONBLOCK, checks fstat S_IFREG and size bound.
pub fn run_confined_read_worker(
    path: &Path,
    max_file_bytes: u64,
    max_output_bytes: usize,
) -> Result<ConfinedReadResult, String> {
    if max_file_bytes == 0 || max_output_bytes == 0 || (max_output_bytes as u64) > max_file_bytes {
        return Err("invalid_worker_bounds".to_string());
    }
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| "invalid_path_nul_byte".to_string())?;

    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("open_refused: {err}"));
    }
    // Wrap immediately so fd is always closed on every return path.
    let file = unsafe { File::from_raw_fd(fd) };

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("fstat_failed: {err}"));
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err("non_regular_file_rejected".to_string());
    }
    if st.st_nlink != 1 {
        return Err("hardlink_target_rejected".to_string());
    }
    if st.st_size < 0 {
        return Err("negative_file_size_rejected".to_string());
    }
    let file_size = st.st_size as u64;
    if file_size > max_file_bytes {
        return Err(format!(
            "file_size_bound_exceeded: file is {file_size} bytes > max_file_bytes {max_file_bytes}"
        ));
    }

    let mut buf = Vec::with_capacity(max_output_bytes.min(file_size as usize) + 1);
    file.take(max_output_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read_failed: {e}"))?;

    let truncated = buf.len() > max_output_bytes;
    let next_byte = if truncated {
        Some(buf[max_output_bytes])
    } else {
        None
    };
    if truncated {
        buf.truncate(max_output_bytes);
    }

    let content = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(e) => {
            // Only trim an incomplete trailing UTF-8 sequence when truncated mid-codepoint
            // AND the trailing bytes + next_byte form a valid UTF-8 continuation prefix.
            let valid_up_to = e.utf8_error().valid_up_to();
            let err_len = e.utf8_error().error_len();
            let bytes = e.into_bytes();
            let next_is_cont = next_byte.is_some_and(|b| (b & 0b1100_0000) == 0b1000_0000);
            if truncated && err_len.is_none() && next_is_cont && bytes.len() - valid_up_to <= 3 {
                String::from_utf8(bytes[..valid_up_to].to_vec())
                    .map_err(|_| "non_utf8_file_rejected".to_string())?
            } else {
                return Err("non_utf8_file_rejected".to_string());
            }
        }
    };

    let content_sha256 = sha256_hex(content.as_bytes());
    Ok(ConfinedReadResult {
        bytes_read: content.len() as u64,
        file_size,
        truncated,
        content_sha256,
        content,
    })
}
