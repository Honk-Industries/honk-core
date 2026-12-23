//! The provider key, read from one private file (`I-13`).
//!
//! It is never taken from an environment, because a confined child can read its parent's.

use serde::Deserialize;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Larger than any key or token.
const MAX_BYTES: u64 = 64 * 1024;

fn bad(path: &str, why: &str) -> String {
    format!("credential_file {path:?}: {why}")
}

/// Read a file only its owner can access. Errors name the problem and the path, never the content.
fn read_private(path: &str) -> Result<String, String> {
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
fn is_plain(key: &str) -> bool {
    key.len() >= 8 && key.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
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

/// The part of a saved ChatGPT sign-in that a request needs.
#[derive(Deserialize)]
struct Plan {
    access_token: String,
    /// Unix seconds.
    expires_at: u64,
}

/// The access token of a subscription route, from the file the sign-in program writes.
/// It must stay valid for the whole request.
pub fn read_plan_token(path: &str, needed_for: Duration) -> Result<String, String> {
    let plan: Plan = serde_json::from_str(&read_private(path)?)
        .map_err(|_| bad(path, "not a saved ChatGPT sign-in"))?;
    if !is_plain(&plan.access_token) {
        return Err(bad(path, "holds no usable access token"));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?;
    if plan.expires_at <= (now + needed_for).as_secs() {
        return Err(bad(path, "the ChatGPT sign-in has expired; sign in again"));
    }
    Ok(plan.access_token)
}

/// Whether `path` is the credential file under any name. Says yes if it cannot tell.
pub fn is_credential(credential_file: &str, path: &Path) -> bool {
    match (fs::metadata(credential_file), fs::metadata(path)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => true,
    }
}
