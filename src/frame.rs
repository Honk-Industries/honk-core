//! One framing format for every append-only log: the journal, the ledger and v1 threads.
//!
//! ```text
//! MAGIC seq [meta...] payload_len prev_sha sha\n
//! payload\n
//! END sha\n
//! ```
//!
//! `sha` covers `MAGIC|seq|[meta|...]prev_sha|payload`, so frames form a hash chain.
//! A tail that could be an interrupted append is `Torn`. Anything else is `Corrupt`.

use crate::durability::{durable_sync_dir, durable_sync_file, hex_encode};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub struct Layout {
    pub magic: &'static str,
    /// One check per metadata token. The flag is true for a token cut off by a torn header.
    pub meta: &'static [fn(&str, bool) -> bool],
}

#[derive(Debug)]
pub struct Frame<'a> {
    pub seq: u64,
    pub meta: Vec<&'a str>,
    pub payload: &'a [u8],
    pub sha: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tail {
    Clean,
    Torn { offset: u64, detail: String },
    Corrupt { offset: u64, detail: String },
}

fn digest(layout: &Layout, seq: u64, meta: &[&str], prev: &str, payload: &[u8]) -> String {
    let mut head = format!("{}|{seq}|", layout.magic);
    for m in meta {
        head.push_str(m);
        head.push('|');
    }
    head.push_str(prev);
    head.push('|');
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    h.update(payload);
    hex_encode(&h.finalize())
}

fn header_ok(layout: &Layout, header: &str, seq: u64, prev: &str, torn: bool) -> bool {
    if header.bytes().any(|b| !b.is_ascii() || b.is_ascii_control()) {
        return false;
    }
    let tokens: Vec<&str> = header.split(' ').collect();
    let meta_end = 2 + layout.meta.len();
    let full = meta_end + 3;
    if tokens.len() > full || (!torn && tokens.len() != full) {
        return false;
    }
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    tokens.iter().enumerate().all(|(i, t)| {
        let partial = torn && i + 1 == tokens.len();
        let is = |want: &str| if partial { want.starts_with(t) } else { want == *t };
        match i {
            0 => !t.is_empty() && is(layout.magic),
            _ if partial && t.is_empty() => true,
            1 => is(&seq.to_string()),
            _ if i < meta_end => layout.meta[i - 2](t, partial),
            _ if i == meta_end => digits(t) && t.parse::<usize>().is_ok(),
            _ if i == meta_end + 1 => is(prev),
            _ => {
                t.bytes().all(|b| b.is_ascii_hexdigit())
                    && (t.len() == 64 || (partial && t.len() < 64))
            }
        }
    })
}

fn read_frame<'a>(
    layout: &Layout,
    raw: &'a [u8],
    at: usize,
    seq: u64,
    prev: &str,
) -> Result<(Frame<'a>, usize), Tail> {
    let corrupt = |why: &str| Tail::Corrupt {
        offset: at as u64,
        detail: format!("{why} at seq {seq}, offset {at}"),
    };
    let torn = || Tail::Torn {
        offset: at as u64,
        detail: format!("unfinished record at seq {seq}, offset {at}"),
    };
    let rest = &raw[at..];
    let Some(nl) = rest.iter().position(|&b| b == b'\n') else {
        return Err(match std::str::from_utf8(rest) {
            Ok(h) if header_ok(layout, h, seq, prev, true) => torn(),
            _ => corrupt("malformed header"),
        });
    };
    let header = std::str::from_utf8(&rest[..nl]).map_err(|_| corrupt("non-UTF-8 header"))?;
    if !header_ok(layout, header, seq, prev, false) {
        return Err(corrupt("bad header"));
    }
    let tokens: Vec<&str> = header.split(' ').collect();
    let meta_end = 2 + layout.meta.len();
    let meta = tokens[2..meta_end].to_vec();
    let len: usize = tokens[meta_end].parse().map_err(|_| corrupt("bad length"))?;
    let sha = tokens[meta_end + 2];
    let start = at + nl + 1;
    let trailer = format!("\nEND {sha}\n");
    let (body_end, end) = start
        .checked_add(len)
        .and_then(|b| b.checked_add(trailer.len()).map(|e| (b, e)))
        .ok_or_else(|| corrupt("length overflow"))?;

    if end > raw.len() {
        if body_end >= raw.len() {
            // An intact trailer contradicts a torn payload. Never discard this record,
            // or later ones, because of a damaged length alone.
            let marker = &trailer.as_bytes()[1..];
            if raw[start..].windows(marker.len()).any(|w| w == marker) {
                return Err(corrupt("length contradicts a complete trailer"));
            }
        } else if !trailer.as_bytes().starts_with(&raw[body_end..])
            || digest(layout, seq, &meta, prev, &raw[start..body_end]) != sha
        {
            return Err(corrupt("damaged record before an unfinished trailer"));
        }
        return Err(torn());
    }
    let payload = &raw[start..body_end];
    if &raw[body_end..end] != trailer.as_bytes() {
        return Err(corrupt("trailer mismatch"));
    }
    if digest(layout, seq, &meta, prev, payload) != sha {
        return Err(corrupt("SHA-256 mismatch"));
    }
    Ok((Frame { seq, meta, payload, sha }, end))
}

/// Every intact frame, and how the log ends.
pub fn parse<'a>(layout: &Layout, raw: &'a [u8]) -> (Vec<Frame<'a>>, Tail) {
    let (frames, _, tail) = parse_after(layout, raw, 0, GENESIS);
    (frames, tail)
}

/// The same for what follows frame number `seq` with hash `sha`. Also says how many bytes the
/// intact frames take. Offsets in a tail count from the start of `raw`.
pub fn parse_after<'a>(layout: &Layout, raw: &'a [u8], seq: u64, sha: &str) -> (Vec<Frame<'a>>, usize, Tail) {
    let mut frames: Vec<Frame<'a>> = Vec::new();
    let mut at = 0;
    while at < raw.len() {
        let prev = frames.last().map_or(sha, |f| f.sha);
        match read_frame(layout, raw, at, seq + frames.len() as u64 + 1, prev) {
            Ok((frame, end)) => {
                frames.push(frame);
                at = end;
            }
            Err(tail) => return (frames, at, tail),
        }
    }
    (frames, at, Tail::Clean)
}

/// An open log positioned after its last intact frame. The caller holds the lock.
pub struct Log {
    file: File,
    layout: &'static Layout,
    seq: u64,
    sha: String,
    failed: bool,
}

impl Log {
    /// Open for appending after `last`, the final intact frame. Creates a missing file durably.
    pub fn attach(
        path: &Path,
        layout: &'static Layout,
        last: Option<(u64, String)>,
    ) -> Result<Self, String> {
        let fresh = !path.exists();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        if fresh {
            durable_sync_file(&file).map_err(|e| format!("sync new log: {e}"))?;
            if let Some(dir) = path.parent() {
                durable_sync_dir(dir).map_err(|e| format!("sync log directory: {e}"))?;
            }
        }
        let (seq, sha) = last.unwrap_or((0, GENESIS.to_string()));
        Ok(Self { file, layout, seq, sha, failed: false })
    }

    /// Append one frame and sync it. Returns its hash. After a failure the tail is unknown,
    /// so this handle refuses further appends.
    pub fn append(&mut self, payload: &[u8]) -> Result<&str, String> {
        if self.failed {
            return Err("log refuses appends after a failed write".to_string());
        }
        let seq = self.seq + 1;
        let sha = digest(self.layout, seq, &[], &self.sha, payload);
        let header =
            format!("{} {seq} {} {} {sha}\n", self.layout.magic, payload.len(), self.sha);
        let trailer = format!("\nEND {sha}\n");
        let mut frame = Vec::with_capacity(header.len() + payload.len() + trailer.len());
        frame.extend_from_slice(header.as_bytes());
        frame.extend_from_slice(payload);
        frame.extend_from_slice(trailer.as_bytes());
        self.failed = true;
        self.file.write_all(&frame).map_err(|e| format!("write record: {e}"))?;
        self.sync()?;
        self.failed = false;
        self.seq = seq;
        self.sha = sha;
        Ok(&self.sha)
    }

    pub fn sync(&self) -> Result<(), String> {
        durable_sync_file(&self.file).map_err(|e| format!("sync log: {e}"))
    }
}

/// Remove an unfinished last record. Refuses a corrupt log. Returns the bytes removed.
pub fn repair_torn_tail(path: &Path, layout: &Layout) -> Result<u64, String> {
    let raw = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    match parse(layout, &raw).1 {
        Tail::Clean => Ok(0),
        Tail::Corrupt { detail, .. } => Err(format!("refused_corruption: {detail}")),
        Tail::Torn { offset, .. } => {
            let f = OpenOptions::new()
                .write(true)
                .open(path)
                .map_err(|e| format!("open for repair: {e}"))?;
            f.set_len(offset).map_err(|e| format!("truncate: {e}"))?;
            durable_sync_file(&f).map_err(|e| format!("sync repaired log: {e}"))?;
            Ok(raw.len() as u64 - offset)
        }
    }
}
