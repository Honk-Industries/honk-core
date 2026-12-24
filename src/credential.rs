//! The provider key, read from one private file (`I-13`).
//!
//! It is never taken from an environment, because a confined child can read its parent's.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Larger than any key or token.
const MAX_BYTES: u64 = 64 * 1024;

pub(crate) fn bad(path: &str, why: &str) -> String {
    format!("credential_file {path:?}: {why}")
}

/// Read a file only its owner can access. Errors name the problem and the path, never the content.
pub(crate) fn read_private(path: &str) -> Result<String, String> {
    let bad = |why: &str| bad(path, why);
    // Without O_NONBLOCK, opening a pipe would hang before it could be refused.
    let file: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| bad(&e.to_string()))?;
    let meta = file.metadata().map_err(|e| bad(&e.to_string()))?;
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(bad("belongs to another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(bad("others can access it; run chmod 600"));
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).map_err(|e| bad(&e.to_string()))?;
    if text.len() as u64 > MAX_BYTES {
        return Err(bad("too large"));
    }
    Ok(text)
}

/// Quotes and backslashes would be escaped in JSON, and a very short key could match any text.
/// Either would defeat the check that no reply repeats the key.
pub(crate) fn is_plain(key: &str) -> bool {
    key.len() >= 8 && key.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

/// How much at the end of a text could be the start of the key. Three characters could be anything.
pub(crate) fn begun(text: &str, key: &str) -> usize {
    (4..key.len()).rev().find(|&n| text.as_bytes().ends_with(&key.as_bytes()[..n])).unwrap_or(0)
}

/// The key of a metered or local route: the file holds nothing else.
pub fn read_key(path: &str) -> Result<String, String> {
    let text = read_private(path)?;
    let key = text.trim();
    if !is_plain(key) {
        return Err(bad(path, "must hold one key of at least 8 characters and nothing else"));
    }
    Ok(key.to_string())
}

/// Whether `path` is the credential file under any name, or one of the files kept beside it while
/// it is replaced (same name, longer ending). Says yes if it cannot tell.
pub fn is_credential(credential_file: &str, path: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::metadata(credential_file), fs::metadata(path)) else {
        return true;
    };
    if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
        return true;
    }
    let (Ok(credential), Ok(path)) = (fs::canonicalize(credential_file), fs::canonicalize(path))
    else {
        return true;
    };
    path.as_os_str().as_bytes().starts_with(credential.as_os_str().as_bytes())
}
