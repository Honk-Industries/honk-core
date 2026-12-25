//! Native OS durability primitives, exclusive file locking, atomic blob publication,
//! and SHA-256 verification.
//!
//! Honesty boundary: `fcntl(F_FULLFSYNC)` (macOS APFS) and `fsync(2)` (FreeBSD/Unix)
//! request OS durability barriers; process `SIGKILL` tests verify atomic publication and
//! torn-write recovery against OS page-cache semantics, NOT hardware power-loss durability.
//! Note: Native FreeBSD/ZFS execution remains unverified until Lando2 is available.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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

/// Open a file that Skein keeps, if it is an ordinary one. A link leads to another file, and a pipe
/// would never answer.
pub fn plain_file(path: &Path, how: &mut OpenOptions) -> io::Result<File> {
    let file = how.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::Error::other("it is not an ordinary file")),
    }
}

/// The same for a file that is written or whose lock means something: by a second name it would be
/// another file too, and whoever holds that one has nothing to do with this thread.
pub fn own_file(path: &Path, how: &mut OpenOptions) -> io::Result<File> {
    let file = plain_file(path, how)?;
    let m = file.metadata()?;
    match m.nlink() <= 1 && m.uid() == unsafe { libc::geteuid() } {
        true => Ok(file),
        false => Err(io::Error::other("it is not a file of its own")),
    }
}

/// Whether some process holds the `flock` of a file, without taking it or creating the file. A file
/// that is not there is free. An error means that it cannot be told, which is not the same.
///
/// On macOS and FreeBSD a `flock` is seen by `fcntl` from another process (flock(2), NOTES).
#[cfg(not(target_os = "linux"))]
pub fn is_locked(path: &Path) -> io::Result<bool> {
    in_the_way(path, plain_file).map(|l| l.is_some())
}

/// All of a file, for one writer.
fn whole() -> libc::flock {
    let mut all: libc::flock = unsafe { std::mem::zeroed() };
    all.l_type = libc::F_WRLCK as libc::c_short;
    all.l_whence = libc::SEEK_SET as libc::c_short;
    all
}

/// The lock that keeps this process from locking a file, if there is one.
fn in_the_way(path: &Path, open: fn(&Path, &mut OpenOptions) -> io::Result<File>) -> io::Result<Option<libc::flock>> {
    let file = match open(path, OpenOptions::new().read(true)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut ask = whole();
    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut ask) } {
        0 => Ok(Some(ask).filter(|l| l.l_type != libc::F_UNLCK as libc::c_short)),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Take the POSIX lock of a file, whose holder the system can name. It belongs to the process: a
/// fork does not inherit it, and closing any descriptor of the file gives it back.
pub fn hold(file: &File) -> io::Result<()> {
    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &whole()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The process that has taken it with `hold`. Never to be asked by that process itself.
pub fn holder(path: &Path) -> io::Result<Option<libc::pid_t>> {
    Ok(in_the_way(path, own_file)?.map(|l| l.l_pid).filter(|&p| p > 0))
}

/// Linux keeps the two kinds of locks apart, but lists both.
#[cfg(target_os = "linux")]
pub fn is_locked(path: &Path) -> io::Result<bool> {
    let m = match fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    listed(&fs::read_to_string("/proc/locks")?, libc::major(m.dev()), libc::minor(m.dev()), m.ino())
}

/// `1: FLOCK  ADVISORY  WRITE 1234 08:01:5678 0 EOF`. Some file systems report another device here
/// than to `stat`, so the right file on another device is no answer.
#[cfg(any(test, target_os = "linux"))]
fn listed(locks: &str, major: u32, minor: u32, inode: u64) -> io::Result<bool> {
    let mut elsewhere = false;
    for line in locks.lines().filter(|l| l.contains(" FLOCK ")) {
        let Some(file) = line.split_whitespace().find(|w| w.matches(':').count() == 2) else { continue };
        let mut parts = file.split(':');
        let device = [parts.next(), parts.next()].map(|p| p.and_then(|p| u32::from_str_radix(p, 16).ok()));
        if parts.next().and_then(|p| p.parse().ok()) == Some(inode) {
            if device == [Some(major), Some(minor)] {
                return Ok(true);
            }
            elsewhere = true;
        }
    }
    if elsewhere {
        Err(io::Error::other("a lock on a file of this number is listed for another device"))
    } else {
        Ok(false)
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

    /// Hold a folder itself, by which nothing is written. `alone`: nobody else may hold it at all.
    /// `None` if another process is in the way.
    pub fn try_folder(folder: &Path, alone: bool) -> io::Result<Option<Self>> {
        let file = File::open(folder)?;
        let how = if alone { libc::LOCK_EX } else { libc::LOCK_SH };
        match unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } {
            0 => Ok(Some(Self { _file: file })),
            _ => match io::Error::last_os_error() {
                e if e.raw_os_error() == Some(libc::EWOULDBLOCK) => Ok(None),
                e => Err(e),
            },
        }
    }

    fn lock(lock_path: &Path, how: libc::c_int) -> io::Result<Self> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = own_file(lock_path, OpenOptions::new().create(true).truncate(false).read(true).write(true))?;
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
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("read /dev/urandom: {e}"))?;
    Ok(hex_encode(&b))
}

/// Publish a blob under its digest, whole and on disk before any record can refer to it:
/// write temp -> sync temp -> verify digest -> rename(2) -> sync parent dir.
pub fn publish_blob(base_dir: &Path, bytes: &[u8]) -> io::Result<(String, u64)> {
    let blob = store_blob(base_dir, bytes, durable_sync_file)?;
    durable_sync_dir(&base_dir.join("blobs"))?;
    Ok(blob)
}

/// One of many. Handed to the disk, and safe there after one `durable_sync_dir` of their folder.
pub fn stage_blob(base_dir: &Path, bytes: &[u8]) -> io::Result<(String, u64)> {
    store_blob(base_dir, bytes, |file| match unsafe { libc::fsync(file.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    })
}

fn store_blob(base_dir: &Path, bytes: &[u8], sync: fn(&File) -> io::Result<()>) -> io::Result<(String, u64)> {
    let blobs_dir = base_dir.join("blobs");
    fs::create_dir_all(&blobs_dir)?;
    if !fs::symlink_metadata(&blobs_dir)?.is_dir() {
        return Err(io::Error::other("blobs is not a folder of its own"));
    }
    let digest = sha256_hex(bytes);
    let final_path = blobs_dir.join(&digest);

    if final_path.exists() {
        let mut existing = Vec::new();
        plain_file(&final_path, OpenOptions::new().read(true))?.read_to_end(&mut existing)?;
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
        let mut f = plain_file(&tmp_path, OpenOptions::new().create(true).truncate(true).write(true).mode(0o600))?;
        f.write_all(bytes)?;
        sync(&f)?;
    }

    let check_bytes = fs::read(&tmp_path)?;
    if sha256_hex(&check_bytes) != digest {
        let _ = fs::remove_file(&tmp_path);
        return Err(io::Error::new(io::ErrorKind::InvalidData, "staged blob digest mismatch before rename"));
    }

    fs::rename(&tmp_path, &final_path)?;
    Ok((digest, bytes.len() as u64))
}

/// Verify an external blob strictly read-only.
pub fn verify_blob_readonly(base_dir: &Path, expected_sha: &str, expected_len: u64) -> Result<Vec<u8>, String> {
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid blob sha256: {expected_sha:?}"));
    }
    let p = base_dir.join("blobs").join(expected_sha);
    let f = plain_file(&p, OpenOptions::new().read(true)).map_err(|e| format!("dangling blob {expected_sha}: {e}"))?;
    let mut buf = Vec::new();
    f.take(expected_len.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("read blob {expected_sha}: {e}"))?;
    if buf.len() as u64 != expected_len {
        return Err(format!(
            "blob length mismatch for {expected_sha}: expected {expected_len}, got {}{}",
            buf.len(),
            if buf.len() as u64 > expected_len { " or more" } else { "" }
        ));
    }
    let actual = sha256_hex(&buf);
    if actual != expected_sha {
        return Err(format!("blob digest mismatch: expected {expected_sha}, got {actual}"));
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

fn collect_dir_tree(base: &Path, dir: &Path, out: &mut BTreeMap<String, (u64, String)>) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?.filter_map(|e| e.ok().map(|d| d.path())).collect();
    entries.sort();
    for p in entries {
        let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().into_owned();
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

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn a_listed_lock_belongs_to_one_file_on_one_device() {
        let list = "1: POSIX  ADVISORY  WRITE 11 08:01:77 0 EOF\n2: FLOCK  ADVISORY  WRITE 12 fd:0a:5678 0 EOF\n";
        assert!(listed(list, 0xfd, 0x0a, 5678).unwrap());
        assert!(!listed(list, 0x08, 0x01, 77).unwrap(), "another kind of lock");
        assert!(!listed(list, 0xfd, 0x0a, 567).unwrap());
        assert!(listed(list, 0x08, 0x01, 5678).is_err(), "it cannot be told");
    }
}
