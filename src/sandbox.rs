//! Orthogonal OS execution confinement backend (Phase 2A, ADR-0006, I-4, I-13).
//!
//! Strictly separate from `src/policy.rs`: determines *where* and under what OS confinement
//! a tool worker runs, publishes an explicit per-backend capability matrix, and fails closed
//! on disabled or unsupported backends.

use crate::config::{ExecutionBackendKind, ExecutionConfig, ReadToolConfig};
use crate::durability::sha256_hex;
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::FromRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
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
(deny file-read* file-read-data file-read-metadata
  (subpath "/Library/Keychains")
  (subpath (string-append (param "REAL_HOME") "/Library/Keychains"))
  (subpath (string-append (param "REAL_HOME") "/.ssh"))
  (subpath (string-append (param "REAL_HOME") "/.aws"))
  (subpath (string-append (param "REAL_HOME") "/.gnupg"))
  (subpath (string-append (param "REAL_HOME") "/.hermes"))
  (literal (string-append (param "REAL_HOME") "/.netrc"))
  (subpath (string-append (param "CANON_HOME") "/Library/Keychains"))
  (subpath (string-append (param "CANON_HOME") "/.ssh"))
  (subpath (string-append (param "CANON_HOME") "/.aws"))
  (subpath (string-append (param "CANON_HOME") "/.gnupg"))
  (subpath (string-append (param "CANON_HOME") "/.hermes"))
  (literal (string-append (param "CANON_HOME") "/.netrc")))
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

/// Determine highest file descriptor to scrub in `pre_exec` (async-signal-safe loop bound).
fn compute_fd_scrub_limit() -> libc::c_int {
    let mut highest: libc::c_int = 1024;
    if let Ok(entries) = std::fs::read_dir("/dev/fd") {
        for entry in entries.flatten() {
            if let Ok(s) = entry.file_name().into_string() {
                if let Ok(n) = s.parse::<libc::c_int>() {
                    if n >= highest {
                        highest = n.saturating_add(16);
                    }
                }
            }
        }
    }
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) } == 0 {
        let cur = rl.rlim_cur.min(65_536) as libc::c_int;
        if cur > highest {
            highest = cur;
        }
    }
    highest.clamp(1024, 65_536)
}

fn home_params() -> (String, String) {
    let raw = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty() && !s.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r'))
        .unwrap_or_else(|| "/nonexistent-honk-home".to_string());
    let canon = std::fs::canonicalize(&raw)
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_string()))
        .unwrap_or_else(|| raw.clone());
    (raw, canon)
}

/// Spawn `exe` inside macOS Seatbelt confinement with scrubbed env, FD_CLOEXEC scrubbing for
/// all fds >= 3, bounded stdout/stderr capture, and event-driven Condvar timeout (zero polling).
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
    let (real_home, canon_home) = home_params();
    let max_fd = compute_fd_scrub_limit();

    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.env_clear()
        .env("LC_ALL", "C")
        .arg("-p")
        .arg(SEATBELT_READ_PROFILE)
        .arg("-D")
        .arg(format!("EXE={exe_str}"))
        .arg("-D")
        .arg(format!("TARGET={target_str}"))
        .arg("-D")
        .arg(format!("REAL_HOME={real_home}"))
        .arg("-D")
        .arg(format!("CANON_HOME={canon_home}"))
        .arg("--")
        .arg(exe_str)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Mark every fd >= 3 FD_CLOEXEC atomically before execve so no parent secret/lock/socket fds leak.
    unsafe {
        cmd.pre_exec(move || {
            for fd in 3..max_fd {
                let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn confined sandbox-exec worker failed: {e}"))?;
    let child_pid = child.id() as libc::pid_t;
    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "missing confined worker stdout pipe".to_string())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "missing confined worker stderr pipe".to_string())?;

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
    stdout_pipe
        .take(max_read)
        .read_to_end(&mut stdout_buf)
        .map_err(|e| format!("read confined worker stdout failed: {e}"))?;
    if stdout_buf.len() > max_stdout_bytes {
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
    let status = child
        .wait()
        .map_err(|e| format!("wait confined worker failed: {e}"))?;
    let stderr_buf = err_reader.join().unwrap_or_default();

    if stdout_buf.len() > max_stdout_bytes {
        return Err(format!(
            "confined_worker_output_bound_exceeded: stdout exceeded {max_stdout_bytes} bytes"
        ));
    }

    Ok(ConfinedProcessOutput {
        exit_code: status.code(),
        timed_out,
        stdout: stdout_buf,
        stderr: stderr_buf,
    })
}

/// Execute the Phase 2A confined read tool in a fresh OS-confined `honk __confined-read` worker.
pub fn execute_confined_read(
    exec_cfg: &ExecutionConfig,
    read_cfg: &ReadToolConfig,
    canonical_path: &Path,
    wall_timeout: Duration,
) -> Result<ConfinedReadResult, String> {
    ensure_backend_supported(exec_cfg.backend)?;
    let exe: PathBuf = std::env::current_exe()
        .map_err(|e| format!("resolve current honk executable failed: {e}"))?;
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

/// Entry point executed inside the OS-confined child (`honk __confined-read`).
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
