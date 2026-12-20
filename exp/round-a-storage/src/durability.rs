//! Native OS durability primitives, exclusive file locking, atomic blob publication,
//! protected-target directory hashing, and process resource sampling for macOS APFS
//! and FreeBSD ZFS (ADR-0007).
//!
//! Explicit honesty boundary: `F_FULLFSYNC` (macOS) and `fsync` (FreeBSD ZFS ZIL)
//! request OS durability barriers, while `SIGKILL` tests verify process-crash recovery
//! against OS page-cache semantics rather than hardware power-loss durability.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

/// Durability barrier mode recorded explicitly in experimental reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// macOS: fcntl(F_FULLFSYNC) (fail closed if unsupported); FreeBSD/other Unix: fsync(2).
    StrictBarrier,
}

/// Synchronize a file descriptor using the platform's strongest available durability barrier.
pub fn durable_sync_file(file: &File, _mode: SyncMode) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let fd = file.as_raw_fd();
        let rc = unsafe { libc::fcntl(fd, libc::F_FULLFSYNC) };
        if rc == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        file.sync_all()
    }
}

/// Synchronize a directory entry table after file creation, rename(2), or unlink(2).
/// Verifies actual OS return values; on macOS attempts F_FULLFSYNC and records fallback
/// to fsync(2) only if the filesystem explicitly rejects F_FULLFSYNC on directories (ENOTSUP/EINVAL).
pub fn durable_sync_dir(dir: &Path, _mode: SyncMode) -> io::Result<DirSyncOutcome> {
    let f = File::open(dir)?;
    #[cfg(target_os = "macos")]
    {
        let fd = f.as_raw_fd();
        let rc = unsafe { libc::fcntl(fd, libc::F_FULLFSYNC) };
        if rc == 0 {
            return Ok(DirSyncOutcome::FullFsync);
        }
        let err = io::Error::last_os_error();
        let raw = err.raw_os_error().unwrap_or(0);
        if raw == libc::ENOTSUP || raw == libc::EINVAL || raw == libc::ENOTTY {
            f.sync_all()?;
            return Ok(DirSyncOutcome::FsyncFallback);
        }
        Err(err)
    }
    #[cfg(not(target_os = "macos"))]
    {
        f.sync_all()?;
        Ok(DirSyncOutcome::Fsync)
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirSyncOutcome {
    FullFsync,
    FsyncFallback,
    Fsync,
}

/// Exclusive non-blocking process lock (`flock(LOCK_EX | LOCK_NB)`) enforcing
/// single-writer ownership across an entire logical multi-step operation (ADR-0007).
pub struct ExclusiveThreadLock {
    _file: File,
}

impl ExclusiveThreadLock {
    pub fn try_acquire(lock_path: &Path) -> io::Result<Option<Self>> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path)?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(Some(Self { _file: file }));
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Ok(None);
        }
        Err(err)
    }
}

/// Deterministic fault-injection hook points for bounded `<=3`-operation crash tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    None,
    BeforeBlobSync,
    AfterBlobSyncBeforeRename,
    AfterBlobRenameBeforeDirSync,
    AfterBlobPublishedBeforeCommit,
    AfterCommitBeforeAck,
    Cand1PartialHeader,
    Cand1PartialPayload,
    Cand1PartialTrailer,
    Cand4MidTxnHotJournal,
}

impl FaultPoint {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "before_blob_sync" => Some(Self::BeforeBlobSync),
            "after_blob_sync_before_rename" => Some(Self::AfterBlobSyncBeforeRename),
            "after_blob_rename_before_dir_sync" => Some(Self::AfterBlobRenameBeforeDirSync),
            "after_blob_published_before_commit" => Some(Self::AfterBlobPublishedBeforeCommit),
            "after_commit_before_ack" => Some(Self::AfterCommitBeforeAck),
            "cand1_partial_header" => Some(Self::Cand1PartialHeader),
            "cand1_partial_payload" => Some(Self::Cand1PartialPayload),
            "cand1_partial_trailer" => Some(Self::Cand1PartialTrailer),
            "cand4_mid_txn_hot_journal" => Some(Self::Cand4MidTxnHotJournal),
            _ => None,
        }
    }
}

/// Immediately terminate the current process with real OS `SIGKILL` (no destructors/flushes).
pub fn trigger_sigkill() -> ! {
    unsafe {
        libc::kill(libc::getpid(), libc::SIGKILL);
    }
    std::process::abort()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

/// Strict ADR-0007 #5 external content-addressed blob publication:
/// write temp -> sync temp -> verify digest -> rename(2) -> sync parent dir.
/// Scoped strictly inside `<thread_dir>/blobs/` (single privacy boundary).
pub fn publish_blob(
    thread_dir: &Path,
    bytes: &[u8],
    sync_mode: SyncMode,
    fault: FaultPoint,
) -> io::Result<(String, u64, u64)> {
    let blobs_dir = thread_dir.join("blobs");
    fs::create_dir_all(&blobs_dir)?;
    let digest = sha256_hex(bytes);
    let final_path = blobs_dir.join(&digest);
    let mut app_bytes_written: u64 = 0;

    if final_path.exists() {
        // Verify existing blob integrity before deduplicating within this thread boundary.
        let existing = fs::read(&final_path)?;
        if sha256_hex(&existing) != digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("corrupted existing blob at {}", final_path.display()),
            ));
        }
        return Ok((digest, bytes.len() as u64, 0));
    }

    let tmp_name = format!(".tmp.{}.{}", std::process::id(), &digest[..16]);
    let tmp_path = blobs_dir.join(tmp_name);
    {
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        app_bytes_written += bytes.len() as u64;
        if fault == FaultPoint::BeforeBlobSync {
            trigger_sigkill();
        }
        durable_sync_file(&f, sync_mode)?;
    }

    // Re-read & verify digest before namespace publication
    let check_bytes = fs::read(&tmp_path)?;
    if sha256_hex(&check_bytes) != digest {
        let _ = fs::remove_file(&tmp_path);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "staged blob digest mismatch before rename",
        ));
    }
    if fault == FaultPoint::AfterBlobSyncBeforeRename {
        trigger_sigkill();
    }

    fs::rename(&tmp_path, &final_path)?;
    if fault == FaultPoint::AfterBlobRenameBeforeDirSync {
        trigger_sigkill();
    }
    durable_sync_dir(&blobs_dir, sync_mode)?;
    if fault == FaultPoint::AfterBlobPublishedBeforeCommit {
        trigger_sigkill();
    }
    Ok((digest, bytes.len() as u64, app_bytes_written))
}

/// Verify an external blob exists and matches its content-addressed SHA-256 digest (strictly read-only).
pub fn verify_blob_readonly(
    thread_dir: &Path,
    expected_sha: &str,
    expected_len: u64,
) -> Result<Vec<u8>, String> {
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid blob sha256: {expected_sha}"));
    }
    let p = thread_dir.join("blobs").join(expected_sha);
    let mut f = File::open(&p).map_err(|e| format!("dangling blob {expected_sha}: {e}"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)
        .map_err(|e| format!("read blob {expected_sha}: {e}"))?;
    if buf.len() as u64 != expected_len {
        return Err(format!(
            "blob length mismatch for {expected_sha}: expected {expected_len}, got {}",
            buf.len()
        ));
    }
    let actual = sha256_hex(&buf);
    if actual != expected_sha {
        return Err(format!(
            "blob digest mismatch: expected {expected_sha}, got {actual}"
        ));
    }
    Ok(buf)
}

/// Snapshot every file (relative path -> (size, sha256)) under a directory strictly read-only.
pub fn snapshot_dir_tree(root: &Path) -> io::Result<BTreeMap<String, (u64, String)>> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return Ok(out);
    }
    collect_dir_tree(root, root, &mut out)?;
    Ok(out)
}

fn collect_dir_tree(
    base: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, (u64, String)>,
) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|d| d.path()))
        .collect();
    entries.sort();
    for p in entries {
        let rel = p
            .strip_prefix(base)
            .unwrap_or(&p)
            .to_string_lossy()
            .into_owned();
        let meta = fs::symlink_metadata(&p)?;
        if meta.is_dir() {
            collect_dir_tree(base, &p, out)?;
        } else if meta.is_file() {
            let bytes = fs::read(&p)?;
            out.insert(rel, (bytes.len() as u64, sha256_hex(&bytes)));
        }
    }
    Ok(())
}

/// Sum logical file bytes and filesystem-allocated block bytes (`st_blocks * 512`) under a dir.
pub fn measure_dir_storage_bytes(root: &Path) -> io::Result<(u64, u64)> {
    let mut logical = 0u64;
    let mut allocated = 0u64;
    if !root.exists() {
        return Ok((0, 0));
    }
    sum_dir_bytes(root, &mut logical, &mut allocated)?;
    Ok((logical, allocated))
}

fn sum_dir_bytes(dir: &Path, logical: &mut u64, allocated: &mut u64) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        let meta = fs::symlink_metadata(&p)?;
        if meta.is_dir() {
            sum_dir_bytes(&p, logical, allocated)?;
        } else if meta.is_file() {
            *logical += meta.len();
            *allocated += meta.blocks().saturating_mul(512);
        }
    }
    Ok(())
}

/// Process resource usage snapshot via `getrusage(RUSAGE_SELF)`.
/// Note platform unit difference: macOS `ru_maxrss` is bytes; FreeBSD `ru_maxrss` is KiB.
#[derive(Debug, Clone, Copy)]
pub struct RusageSample {
    pub peak_rss_bytes: u64,
    pub cpu_user_ms: f64,
    pub cpu_sys_ms: f64,
}

pub fn sample_rusage_self() -> RusageSample {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    if rc != 0 {
        return RusageSample {
            peak_rss_bytes: 0,
            cpu_user_ms: 0.0,
            cpu_sys_ms: 0.0,
        };
    }
    let raw_rss = if ru.ru_maxrss > 0 {
        ru.ru_maxrss as u64
    } else {
        0
    };
    #[cfg(target_os = "macos")]
    let peak_rss_bytes = raw_rss;
    #[cfg(not(target_os = "macos"))]
    let peak_rss_bytes = raw_rss.saturating_mul(1024);

    let cpu_user_ms = (ru.ru_utime.tv_sec as f64) * 1000.0 + (ru.ru_utime.tv_usec as f64) / 1000.0;
    let cpu_sys_ms = (ru.ru_stime.tv_sec as f64) * 1000.0 + (ru.ru_stime.tv_usec as f64) / 1000.0;
    RusageSample {
        peak_rss_bytes,
        cpu_user_ms,
        cpu_sys_ms,
    }
}
