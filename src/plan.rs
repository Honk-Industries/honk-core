//! A saved ChatGPT sign-in and its renewal.
//!
//! The sign-in program writes the file. Skein only reads it, and renews an expired access token
//! right before a request that needs one, never on a timer. OpenAI replaces the refresh
//! token on every use, so a renewal whose outcome is unknown is not tried again: the old token
//! may already be spent.

use crate::credential::{bad, is_plain, read_private};
use crate::durability::{durable_sync_dir, durable_sync_file, ExclusiveLock};
use crate::http_client::{agent, reply_object};
use serde_json::{json, Map, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
const RESOURCE: &str = "https://api.openai.com/v1";
/// Set before a renewal is sent and removed once its outcome is saved.
const STARTED: &str = "renewal_started";
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where a route's sign-in is renewed. Tests use a loopback route and stay on this machine.
pub fn token_url(base_url: &str) -> String {
    match base_url.trim_end_matches('/') {
        RESOURCE => TOKEN_URL.to_string(),
        loopback => format!("{loopback}/oauth/token"),
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn load(path: &str) -> Result<Map<String, Value>, String> {
    let record: Map<String, Value> =
        serde_json::from_str(&read_private(path)?).map_err(|_| bad(path, "not a saved ChatGPT sign-in"))?;
    if !record.get("access_token").and_then(Value::as_str).is_some_and(is_plain)
        || !record.get("expires_at").is_some_and(Value::is_u64)
    {
        return Err(bad(path, "holds no usable ChatGPT sign-in; sign in again with: skein login chatgpt"));
    }
    Ok(record)
}

/// The access token, if it stays valid for the whole time it is needed.
fn valid_token(record: &Map<String, Value>, needed_for: Duration) -> Option<String> {
    let lasts = record["expires_at"].as_u64()? > now() + needed_for.as_secs();
    lasts.then(|| record["access_token"].as_str().map(str::to_string)).flatten()
}

/// The access token, or `None` if it must be renewed first. An unfinished renewal does not matter
/// while the access token lasts: using it never sends the refresh token.
pub fn read_token(path: &str, needed_for: Duration) -> Result<Option<String>, String> {
    Ok(valid_token(&load(path)?, needed_for))
}

/// Replace the whole file at once. The caller holds the lock.
fn save(path: &str, record: &Map<String, Value>) -> Result<(), String> {
    let temporary = format!("{path}.new");
    let write = || {
        // Left behind only by a crash. It must not keep someone else's permissions.
        match fs::remove_file(&temporary) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        f.write_all(&serde_json::to_vec_pretty(record)?)?;
        durable_sync_file(&f)?;
        fs::rename(&temporary, path)?;
        durable_sync_dir(Path::new(path).parent().unwrap_or(Path::new("/"))).map(|_| ())
    };
    write().map_err(|e| bad(path, &format!("could not be saved: {e}")))
}

/// What a renewal did. `sent` is false if another process had just renewed the sign-in.
pub struct Renewal {
    pub sent: bool,
    pub token: Result<String, String>,
}

/// Renew an expired sign-in with one request. Another process renewing it is waited for.
pub fn renew(path: &str, url: &str, needed_for: Duration) -> Renewal {
    let mut sent = false;
    let token = try_renew(path, url, needed_for, &mut sent);
    Renewal { sent, token }
}

fn try_renew(path: &str, url: &str, needed: Duration, sent: &mut bool) -> Result<String, String> {
    let _held = ExclusiveLock::acquire(Path::new(&format!("{path}.lock")))
        .map_err(|e| bad(path, &format!("could not be locked: {e}")))?;
    let mut record = load(path)?;
    if let Some(token) = valid_token(&record, needed) {
        return Ok(token);
    }
    if record.contains_key(STARTED) {
        return Err(bad(
            path,
            "an earlier renewal never finished, so its token may be spent; sign in again with: skein login chatgpt",
        ));
    }
    let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::to_string);
    let (Some(refresh_token), Some(client_id)) = (text("refresh_token"), text("client_id")) else {
        return Err(bad(path, "the ChatGPT sign-in has expired; sign in again with: skein login chatgpt"));
    };
    record.insert(STARTED.to_string(), json!(now()));
    save(path, &record)?;

    *sent = true;
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", &client_id),
        ("refresh_token", &refresh_token),
        ("resource", RESOURCE),
    ];
    let answer =
        agent(TIMEOUT).post(url).set("User-Agent", concat!("skein/", env!("CARGO_PKG_VERSION"))).send_form(&form);
    let (status, body) = match answer {
        Ok(r) | Err(ureq::Error::Status(_, r)) => (r.status(), r.into_string().map_err(|_| unknown(path))?),
        Err(ureq::Error::Transport(t)) => {
            use ureq::ErrorKind::{ConnectionFailed, Dns};
            if !matches!(t.kind(), ConnectionFailed | Dns) {
                return Err(unknown(path));
            }
            *sent = false;
            record.remove(STARTED);
            save(path, &record)?;
            return Err("could not reach OpenAI to renew the sign-in; nothing was sent".to_string());
        }
    };
    if !(200..300).contains(&status) {
        let code = error_code(&body);
        // Only these two say that the request was not processed. After any other failure, such as
        // a gateway that lost the answer, the token may be spent.
        let not_processed = matches!(status, 429 | 503);
        let refused = matches!(status, 400 | 401 | 403);
        if !not_processed && !refused {
            return Err(format!("{} ({status}, {code})", unknown(path)));
        }
        record.remove(STARTED);
        if refused {
            record.remove("refresh_token");
        }
        save(path, &record)?;
        return Err(if refused {
            format!("OpenAI refused to renew the sign-in ({status}, {code}); sign in again with: skein login chatgpt")
        } else {
            format!("OpenAI could not renew the sign-in now ({status}, {code}); try again later")
        });
    }

    let new = reply_object(&body).map_err(|_| unknown(path))?;
    let plain = |key: &str| new[key].as_str().filter(|t| is_plain(t));
    let (Some(access), Some(refresh), Some(lifetime)) =
        (plain("access_token"), plain("refresh_token"), new["expires_in"].as_u64())
    else {
        return Err(unknown(path));
    };
    record.insert("access_token".into(), json!(access));
    record.insert("refresh_token".into(), json!(refresh));
    record.insert("expires_at".into(), json!(now().saturating_add(lifetime)));
    record.remove(STARTED);
    save(path, &record)?;
    valid_token(&record, needed).ok_or_else(|| "OpenAI returned a sign-in too short for one request".to_string())
}

fn unknown(path: &str) -> String {
    bad(path, "the renewal's outcome is unknown, so its token may be spent; sign in again with: skein login chatgpt")
}

/// Only the error code, and only if it looks like one. A body could repeat a token.
fn error_code(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["error"]["code"].as_str().or(v["error"].as_str()).unwrap_or("");
    let like_a_code = (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if like_a_code { code } else { "no error code" }.to_string()
}
