//! Native OS durability primitives, exclusive file locking, atomic blob publication,
//! and SHA-256 verification promoted from Phase 1 Milestone 1A (ADR-0007).
//!
//! Honesty boundary: `fcntl(F_FULLFSYNC)` (macOS APFS) and `fsync(2)` (FreeBSD/Unix)
//! request OS durability barriers; process `SIGKILL` tests verify atomic publication and
//! torn-write recovery against OS page-cache semantics, NOT hardware power-loss durability.
//! Note: Native FreeBSD/ZFS execution remains unverified until Lando2 is available.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirSyncOutcome {
    FullFsync,
    FsyncFallback,
    Fsync,
}

/// Synchronize a file descriptor using the platform's strongest available durability barrier.
pub fn durable_sync_file(file: &File) -> io::Result<()> {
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

/// Synchronize a directory after file creation, rename(2), or unlink(2).
pub fn durable_sync_dir(dir: &Path) -> io::Result<DirSyncOutcome> {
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

/// Exclusive process lock (`flock`) enforcing single ownership across a whole operation.
pub struct ExclusiveLock {
    _file: File,
}

impl ExclusiveLock {
    /// `None` if another process holds it.
    pub fn try_acquire(lock_path: &Path) -> io::Result<Option<Self>> {
        match Self::lock(lock_path, libc::LOCK_EX | libc::LOCK_NB) {
            Ok(held) => Ok(Some(held)),
            Err(e) if e.raw_os_error() == Some(libc::EWOULDBLOCK) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Wait for whoever holds it. Only for work that is itself bounded in time.
    pub fn acquire(lock_path: &Path) -> io::Result<Self> {
        Self::lock(lock_path, libc::LOCK_EX)
    }

    fn lock(lock_path: &Path, how: libc::c_int) -> io::Result<Self> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        match unsafe { libc::flock(file.as_raw_fd(), how) } {
            0 => Ok(Self { _file: file }),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// Immediately terminate the current process with real OS `SIGKILL` (test fault injection only).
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

/// 16 random bytes as hex.
pub fn random_hex() -> Result<String, String> {
    let mut b = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("read /dev/urandom: {e}"))?;
    Ok(hex_encode(&b))
}

/// Strict ADR-0007 #5 external content-addressed blob publication:
/// write temp -> sync temp -> verify digest -> rename(2) -> sync parent dir.
pub fn publish_blob(base_dir: &Path, bytes: &[u8]) -> io::Result<(String, u64)> {
    let blobs_dir = base_dir.join("blobs");
    fs::create_dir_all(&blobs_dir)?;
    let digest = sha256_hex(bytes);
    let final_path = blobs_dir.join(&digest);

    if final_path.exists() {
        let existing = fs::read(&final_path)?;
        if sha256_hex(&existing) != digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("corrupted existing blob at {}", final_path.display()),
            ));
        }
        return Ok((digest, bytes.len() as u64));
    }

    let tmp_name = format!(".tmp.{}.{}", std::process::id(), &digest[..16]);
    let tmp_path = blobs_dir.join(tmp_name);
    {
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        durable_sync_file(&f)?;
    }

    let check_bytes = fs::read(&tmp_path)?;
    if sha256_hex(&check_bytes) != digest {
        let _ = fs::remove_file(&tmp_path);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "staged blob digest mismatch before rename",
        ));
    }

    fs::rename(&tmp_path, &final_path)?;
    durable_sync_dir(&blobs_dir)?;
    Ok((digest, bytes.len() as u64))
}

/// Verify an external blob strictly read-only.
pub fn verify_blob_readonly(
    base_dir: &Path,
    expected_sha: &str,
    expected_len: u64,
) -> Result<Vec<u8>, String> {
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid blob sha256: {expected_sha}"));
    }
    let p = base_dir.join("blobs").join(expected_sha);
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

/// Read-only directory tree snapshot (`relative_path -> (size, sha256)`) for immutability audits.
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
