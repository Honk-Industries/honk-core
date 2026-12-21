//! Promoted Candidate 1 single-authoritative thread store (ADR-0007, Milestone 1A provisional selection).
//!
//! Format: ASCII-framed SHA-256 hash-chained append-only log (`thread.hlog`) + external
//! content-addressed blobs (`blobs/<sha256>`) + `flock` single-writer ownership (`writer.lock`).
//! No generic storage trait or speculative abstraction; reversible pending native FreeBSD/ZFS
//! verification on Lando2.

use crate::durability::{
    durable_sync_dir, durable_sync_file, publish_blob, sha256_hex, verify_blob_readonly,
    ExclusiveLock,
};
use crate::money::{BillingOutcome, PicoUsd};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const EXTERNAL_BLOB_THRESHOLD_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadEventKind {
    UserMessage,
    AssistantMessage,
    DispatchIntent,
    DispatchReceipt,
    DispatchError,
    ToolIntent,
    ToolReceipt,
}

impl ThreadEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserMessage => "user_message",
            Self::AssistantMessage => "assistant_message",
            Self::DispatchIntent => "dispatch_intent",
            Self::DispatchReceipt => "dispatch_receipt",
            Self::DispatchError => "dispatch_error",
            Self::ToolIntent => "tool_intent",
            Self::ToolReceipt => "tool_receipt",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "user_message" => Ok(Self::UserMessage),
            "assistant_message" => Ok(Self::AssistantMessage),
            "dispatch_intent" => Ok(Self::DispatchIntent),
            "dispatch_receipt" => Ok(Self::DispatchReceipt),
            "dispatch_error" => Ok(Self::DispatchError),
            "tool_intent" => Ok(Self::ToolIntent),
            "tool_receipt" => Ok(Self::ToolReceipt),
            other => Err(format!("unknown thread event kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchErrorPayload {
    pub op_id: String,
    pub error_detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolIntentPayload {
    pub tool_op_id: String,
    pub call_id: String,
    pub tool_name: String,
    pub requested_path: String,
    pub canonical_path: String,
    pub backend: String,
    pub policy_decision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReceiptPayload {
    pub tool_op_id: String,
    pub call_id: String,
    pub tool_name: String,
    pub requested_path: String,
    pub executed: bool,
    pub policy_decision: String,
    pub backend: String,
    pub bytes_read: Option<u64>,
    pub file_size: Option<u64>,
    pub truncated: bool,
    pub content_sha256: Option<String>,
    pub error_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchIntentPayload {
    #[serde(default)]
    pub issued_at_unix_ns: String,
    #[serde(default)]
    pub attempt_nonce: String,
    pub op_id: String,
    pub model: String,
    pub base_url: String,
    pub candidate_max_picos: PicoUsd,
    pub request_sha256: String,
    pub user_prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchReceiptPayload {
    pub op_id: String,
    pub http_status: Option<u16>,
    pub response_provider: Option<String>,
    pub response_model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub billing: BillingOutcome,
    pub assistant_text: Option<String>,
    pub error_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredThreadEvent {
    pub seq: u64,
    pub op_id: String,
    pub kind: ThreadEventKind,
    pub intent_id: Option<String>,
    pub payload_bytes: Vec<u8>,
    pub blob_sha256: Option<String>,
    pub blob_len: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadInspectOutcome {
    Clean {
        events: Vec<StoredThreadEvent>,
        unresolved_intents: Vec<String>,
    },
    RefusedTruncatedTail {
        valid_prefix_count: usize,
        truncated_offset: u64,
        detail: String,
    },
    RefusedCorruption {
        detail: String,
    },
    RefusedDanglingBlob {
        seq: u64,
        sha256: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadRecoveryOutcome {
    Clean {
        events: Vec<StoredThreadEvent>,
        unresolved_intents: Vec<String>,
    },
    RepairedTrailingTruncate {
        events: Vec<StoredThreadEvent>,
        unresolved_intents: Vec<String>,
        truncated_bytes: u64,
    },
    RefusedInteriorCorruption {
        detail: String,
    },
    RefusedDanglingBlob {
        detail: String,
    },
}

fn log_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("thread.hlog")
}

fn lock_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("writer.lock")
}

fn validate_token(val: &str, name: &str) -> Result<(), String> {
    if val.is_empty()
        || val == "-"
        || val
            .bytes()
            .any(|b| b.is_ascii_whitespace() || !b.is_ascii() || b.is_ascii_control())
    {
        return Err(format!("invalid ASCII frame token for {name}: {val:?}"));
    }
    Ok(())
}

fn compute_frame_hash(
    seq: u64,
    op_id: &str,
    kind: ThreadEventKind,
    intent_id: Option<&str>,
    blob_sha: Option<&str>,
    blob_len: u64,
    prev_sha: &str,
    payload_inline: &[u8],
) -> String {
    let mut preimage = Vec::with_capacity(256 + payload_inline.len());
    let meta = format!(
        "HLOG1|{}|{}|{}|{}|{}|{}|{}|",
        seq,
        op_id,
        kind.as_str(),
        intent_id.unwrap_or("-"),
        blob_sha.unwrap_or("-"),
        blob_len,
        prev_sha,
    );
    preimage.extend_from_slice(meta.as_bytes());
    preimage.extend_from_slice(payload_inline);
    sha256_hex(&preimage)
}

fn encode_frame(
    seq: u64,
    op_id: &str,
    kind: ThreadEventKind,
    intent_id: Option<&str>,
    blob_sha: Option<&str>,
    blob_len: u64,
    prev_sha: &str,
    payload_inline: &[u8],
) -> (Vec<u8>, String) {
    let frame_sha = compute_frame_hash(
        seq,
        op_id,
        kind,
        intent_id,
        blob_sha,
        blob_len,
        prev_sha,
        payload_inline,
    );
    let mut frame = Vec::with_capacity(256 + payload_inline.len());
    let header = format!(
        "HLOG1 {} {} {} {} {} {} {} {} {}\n",
        seq,
        op_id,
        kind.as_str(),
        intent_id.unwrap_or("-"),
        blob_sha.unwrap_or("-"),
        blob_len,
        payload_inline.len(),
        prev_sha,
        frame_sha,
    );
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(payload_inline);
    frame.push(b'\n');
    frame.extend_from_slice(format!("END {frame_sha}\n").as_bytes());
    (frame, frame_sha)
}

pub fn classify_unresolved_intents(events: &[StoredThreadEvent]) -> Vec<String> {
    let mut dispatch_intents: Vec<String> = Vec::new();
    let mut dispatch_receipts: BTreeSet<String> = BTreeSet::new();
    let mut tool_intents: Vec<String> = Vec::new();
    let mut tool_receipts: BTreeSet<String> = BTreeSet::new();
    for ev in events {
        match ev.kind {
            ThreadEventKind::DispatchIntent => {
                if let Some(ref iid) = ev.intent_id {
                    dispatch_intents.push(iid.clone());
                }
            }
            ThreadEventKind::DispatchReceipt => {
                if let Some(ref iid) = ev.intent_id {
                    dispatch_receipts.insert(iid.clone());
                }
            }
            ThreadEventKind::ToolIntent => {
                if let Some(ref iid) = ev.intent_id {
                    tool_intents.push(iid.clone());
                }
            }
            ThreadEventKind::ToolReceipt => {
                if let Some(ref iid) = ev.intent_id {
                    tool_receipts.insert(iid.clone());
                }
            }
            ThreadEventKind::UserMessage
            | ThreadEventKind::AssistantMessage
            | ThreadEventKind::DispatchError => {}
        }
    }
    let mut unresolved: Vec<String> = dispatch_intents
        .into_iter()
        .filter(|id| !dispatch_receipts.contains(id))
        .collect();
    unresolved.extend(
        tool_intents
            .into_iter()
            .filter(|id| !tool_receipts.contains(id)),
    );
    unresolved
}

/// Exclusive single-writer handle holding `flock` across logical operations.
pub struct ThreadWriter {
    thread_dir: PathBuf,
    _lock: ExclusiveLock,
    file: File,
    last_seq: u64,
    last_sha: String,
    seen_op_ids: HashSet<String>,
    events: Vec<StoredThreadEvent>,
}

impl ThreadWriter {
    pub fn open(thread_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(thread_dir).map_err(|e| format!("mkdir thread_dir failed: {e}"))?;
        let lock = ExclusiveLock::try_acquire(&lock_path(thread_dir))
            .map_err(|e| format!("flock error: {e}"))?
            .ok_or_else(|| {
                "writer_locked: exclusive thread flock held by another writer".to_string()
            })?;

        let lp = log_path(thread_dir);
        if lp.exists() {
            let raw = fs::read(&lp).map_err(|e| format!("read thread.hlog failed: {e}"))?;
            match parse_hlog_bytes(&raw) {
                ParseResult::Clean { events, last_sha } => {
                    let mut hydrated = Vec::with_capacity(events.len());
                    let mut seen = HashSet::with_capacity(events.len());
                    for mut ev in events {
                        if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                            ev.payload_bytes = verify_blob_readonly(thread_dir, sha, len)?;
                        }
                        seen.insert(ev.op_id.clone());
                        hydrated.push(ev);
                    }
                    let last_seq = hydrated.last().map(|e| e.seq).unwrap_or(0);
                    let mut file = OpenOptions::new()
                        .read(true)
                        .append(true)
                        .open(&lp)
                        .map_err(|e| format!("open thread.hlog failed: {e}"))?;
                    file.seek(SeekFrom::End(0))
                        .map_err(|e| format!("seek end failed: {e}"))?;
                    return Ok(Self {
                        thread_dir: thread_dir.to_path_buf(),
                        _lock: lock,
                        file,
                        last_seq,
                        last_sha,
                        seen_op_ids: seen,
                        events: hydrated,
                    });
                }
                ParseResult::TruncatedTail { detail, .. } => {
                    return Err(format!(
                        "refusing to open unrecovered thread log (run `honk recover`): {detail}"
                    ));
                }
                ParseResult::InteriorCorruption { detail } => {
                    return Err(format!("refusing to open corrupt thread log: {detail}"));
                }
            }
        }

        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .append(true)
            .open(&lp)
            .map_err(|e| format!("create thread.hlog failed: {e}"))?;
        durable_sync_file(&file).map_err(|e| format!("sync new thread.hlog failed: {e}"))?;
        durable_sync_dir(thread_dir).map_err(|e| format!("sync thread dir failed: {e}"))?;

        Ok(Self {
            thread_dir: thread_dir.to_path_buf(),
            _lock: lock,
            file,
            last_seq: 0,
            last_sha: GENESIS_PREV.to_string(),
            seen_op_ids: HashSet::new(),
            events: Vec::new(),
        })
    }

    pub fn events(&self) -> &[StoredThreadEvent] {
        &self.events
    }

    pub fn unresolved_intents(&self) -> Vec<String> {
        classify_unresolved_intents(&self.events)
    }

    pub fn append(
        &mut self,
        op_id: &str,
        kind: ThreadEventKind,
        intent_id: Option<&str>,
        payload: &[u8],
    ) -> Result<u64, String> {
        validate_token(op_id, "op_id")?;
        if let Some(iid) = intent_id {
            validate_token(iid, "intent_id")?;
        }
        if self.seen_op_ids.contains(op_id) {
            return Err(format!("duplicate op_id rejected: {op_id}"));
        }

        let (inline_slice, blob_sha, blob_len): (&[u8], Option<String>, u64) =
            if payload.len() >= EXTERNAL_BLOB_THRESHOLD_BYTES {
                let (sha, len) = publish_blob(&self.thread_dir, payload)
                    .map_err(|e| format!("publish external blob failed: {e}"))?;
                (&[], Some(sha), len)
            } else {
                (payload, None, 0)
            };

        let next_seq = self.last_seq + 1;
        let (frame_bytes, frame_sha) = encode_frame(
            next_seq,
            op_id,
            kind,
            intent_id,
            blob_sha.as_deref(),
            blob_len,
            &self.last_sha,
            inline_slice,
        );
        self.file
            .write_all(&frame_bytes)
            .map_err(|e| format!("write thread frame failed: {e}"))?;
        durable_sync_file(&self.file).map_err(|e| format!("sync thread frame failed: {e}"))?;

        self.last_seq = next_seq;
        self.last_sha = frame_sha;
        self.seen_op_ids.insert(op_id.to_string());
        self.events.push(StoredThreadEvent {
            seq: next_seq,
            op_id: op_id.to_string(),
            kind,
            intent_id: intent_id.map(|s| s.to_string()),
            payload_bytes: payload.to_vec(),
            blob_sha256: blob_sha,
            blob_len: if blob_len > 0 { Some(blob_len) } else { None },
        });
        Ok(next_seq)
    }
}

enum ParseResult {
    Clean {
        events: Vec<StoredThreadEvent>,
        last_sha: String,
    },
    TruncatedTail {
        events: Vec<StoredThreadEvent>,
        truncated_offset: u64,
        detail: String,
    },
    InteriorCorruption {
        detail: String,
    },
}

fn is_valid_partial_token(tok: &str) -> bool {
    !tok.is_empty()
        && tok
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_whitespace() && !b.is_ascii_control())
}

fn is_hex_prefix(tok: &str) -> bool {
    !tok.is_empty() && tok.len() <= 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_full_sha(tok: &str) -> bool {
    tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_truncated_header_prefix(prefix: &str, expected_seq: u64, expected_prev: &str) -> bool {
    if prefix.is_empty()
        || prefix
            .bytes()
            .any(|b| !b.is_ascii() || b.is_ascii_control())
    {
        return false;
    }
    if !prefix.contains(' ') {
        return "HLOG1".starts_with(prefix);
    }
    let tokens: Vec<&str> = prefix.split(' ').collect();
    if tokens.len() > 10 || tokens[0] != "HLOG1" {
        return false;
    }
    let last_idx = tokens.len() - 1;
    for (idx, &tok) in tokens.iter().enumerate().skip(1) {
        let is_partial = idx == last_idx;
        let ok = if is_partial && tok.is_empty() {
            true
        } else {
            match idx {
                1 => {
                    let seq_s = expected_seq.to_string();
                    if is_partial {
                        !tok.is_empty() && seq_s.starts_with(tok)
                    } else {
                        tok.parse::<u64>()
                            .map(|v| v == expected_seq)
                            .unwrap_or(false)
                    }
                }
                2 => {
                    if is_partial {
                        is_valid_partial_token(tok)
                    } else {
                        validate_token(tok, "op_id").is_ok()
                    }
                }
                3 => {
                    const KINDS: [&str; 7] = [
                        "user_message",
                        "assistant_message",
                        "dispatch_intent",
                        "dispatch_receipt",
                        "dispatch_error",
                        "tool_intent",
                        "tool_receipt",
                    ];
                    if is_partial {
                        KINDS.iter().any(|k| k.starts_with(tok))
                    } else {
                        KINDS.contains(&tok)
                    }
                }
                4 => {
                    if is_partial {
                        is_valid_partial_token(tok)
                    } else {
                        tok == "-" || is_valid_partial_token(tok)
                    }
                }
                5 => {
                    if is_partial {
                        tok == "-" || is_hex_prefix(tok)
                    } else {
                        tok == "-" || is_full_sha(tok)
                    }
                }
                6 => {
                    !tok.is_empty()
                        && tok.bytes().all(|b| b.is_ascii_digit())
                        && tok.parse::<u64>().is_ok()
                }
                7 => {
                    !tok.is_empty()
                        && tok.bytes().all(|b| b.is_ascii_digit())
                        && tok.parse::<usize>().is_ok()
                }
                8 => {
                    if is_partial {
                        expected_prev.starts_with(tok)
                    } else {
                        tok == expected_prev
                    }
                }
                9 => {
                    if is_partial {
                        is_hex_prefix(tok)
                    } else {
                        is_full_sha(tok)
                    }
                }
                _ => false,
            }
        };
        if !ok {
            return false;
        }
    }
    true
}

fn parse_hlog_bytes(raw: &[u8]) -> ParseResult {
    let mut events = Vec::new();
    let mut seen_op_ids: HashSet<String> = HashSet::new();
    let mut expected_seq: u64 = 1;
    let mut expected_prev = GENESIS_PREV.to_string();
    let mut pos: usize = 0;
    let total = raw.len();

    while pos < total {
        let frame_start = pos;
        let rem = &raw[pos..];

        let header_nl = match rem.iter().position(|&b| b == b'\n') {
            Some(i) => i,
            None => {
                let prefix = match std::str::from_utf8(rem) {
                    Ok(s) => s,
                    Err(_) => {
                        return ParseResult::InteriorCorruption {
                            detail: format!("non-UTF8 EOF header at offset {frame_start}"),
                        };
                    }
                };
                if is_valid_truncated_header_prefix(prefix, expected_seq, &expected_prev) {
                    return ParseResult::TruncatedTail {
                        events,
                        truncated_offset: frame_start as u64,
                        detail: format!("truncated header at offset {frame_start}"),
                    };
                }
                return ParseResult::InteriorCorruption {
                    detail: format!("malformed EOF header at offset {frame_start}: {prefix:?}"),
                };
            }
        };

        let header_str = match std::str::from_utf8(&rem[..header_nl]) {
            Ok(s) => s,
            Err(_) => {
                return ParseResult::InteriorCorruption {
                    detail: format!("non-UTF8 header at offset {frame_start}"),
                };
            }
        };
        let parts: Vec<&str> = header_str.split(' ').collect();
        if parts.len() != 10 || parts[0] != "HLOG1" {
            return ParseResult::InteriorCorruption {
                detail: format!("malformed header fields at offset {frame_start}"),
            };
        }
        let seq: u64 = match parts[1].parse() {
            Ok(v) if v == expected_seq => v,
            _ => {
                return ParseResult::InteriorCorruption {
                    detail: format!("seq mismatch at offset {frame_start}"),
                };
            }
        };
        let op_id = parts[2];
        if validate_token(op_id, "op_id").is_err() || !seen_op_ids.insert(op_id.to_string()) {
            return ParseResult::InteriorCorruption {
                detail: format!("invalid or duplicate op_id {op_id:?} at seq {seq}"),
            };
        }
        let kind = match ThreadEventKind::parse(parts[3]) {
            Ok(k) => k,
            Err(e) => return ParseResult::InteriorCorruption { detail: e },
        };
        let intent_id = if parts[4] == "-" {
            None
        } else {
            Some(parts[4].to_string())
        };
        let blob_sha = if parts[5] == "-" {
            None
        } else {
            Some(parts[5].to_string())
        };
        let blob_len: u64 = match parts[6].parse() {
            Ok(v) => v,
            Err(_) => {
                return ParseResult::InteriorCorruption {
                    detail: format!("bad blob_len at seq {seq}"),
                };
            }
        };
        let payload_len: usize = match parts[7].parse() {
            Ok(v) => v,
            Err(_) => {
                return ParseResult::InteriorCorruption {
                    detail: format!("bad payload_len at seq {seq}"),
                };
            }
        };
        let prev_sha = parts[8];
        let claimed_sha = parts[9];
        if prev_sha != expected_prev || !is_full_sha(claimed_sha) {
            return ParseResult::InteriorCorruption {
                detail: format!("hash chain break at seq {seq}"),
            };
        }

        let payload_start = frame_start + header_nl + 1;
        let payload_end = match payload_start.checked_add(payload_len) {
            Some(v) => v,
            None => {
                return ParseResult::InteriorCorruption {
                    detail: format!("payload_len overflow at seq {seq}"),
                };
            }
        };
        let trailer_expected = format!("END {claimed_sha}\n");
        let frame_end = match payload_end
            .checked_add(1)
            .and_then(|v| v.checked_add(trailer_expected.len()))
        {
            Some(v) => v,
            None => {
                return ParseResult::InteriorCorruption {
                    detail: format!("frame_end overflow at seq {seq}"),
                };
            }
        };

        if frame_end > total {
            // An intact trailer contradicts a torn payload. Never discard this
            // frame (or later commits) based only on a damaged length field.
            if payload_end >= total
                && raw[payload_start..]
                    .windows(trailer_expected.len())
                    .any(|w| w == trailer_expected.as_bytes())
            {
                return ParseResult::InteriorCorruption {
                    detail: format!("payload length contradicts complete trailer at seq {seq}"),
                };
            }
            if payload_end < total {
                if raw[payload_end] != b'\n' {
                    return ParseResult::InteriorCorruption {
                        detail: format!("missing payload newline at seq {seq}"),
                    };
                }
                let actual_sha = compute_frame_hash(
                    seq,
                    op_id,
                    kind,
                    intent_id.as_deref(),
                    blob_sha.as_deref(),
                    blob_len,
                    prev_sha,
                    &raw[payload_start..payload_end],
                );
                if actual_sha != claimed_sha {
                    return ParseResult::InteriorCorruption {
                        detail: format!("corrupt payload before partial trailer at seq {seq}"),
                    };
                }
                let partial_trailer = &raw[(payload_end + 1)..];
                if !trailer_expected.as_bytes().starts_with(partial_trailer) {
                    return ParseResult::InteriorCorruption {
                        detail: format!("corrupt trailer prefix at seq {seq}"),
                    };
                }
            }
            return ParseResult::TruncatedTail {
                events,
                truncated_offset: frame_start as u64,
                detail: format!("truncated frame for seq {seq} at offset {frame_start}"),
            };
        }

        if raw[payload_end] != b'\n' {
            return ParseResult::InteriorCorruption {
                detail: format!("missing payload delimiter at seq {seq}"),
            };
        }
        let payload_bytes = &raw[payload_start..payload_end];
        if &raw[(payload_end + 1)..frame_end] != trailer_expected.as_bytes() {
            return ParseResult::InteriorCorruption {
                detail: format!("trailer mismatch at seq {seq}"),
            };
        }
        let actual_sha = compute_frame_hash(
            seq,
            op_id,
            kind,
            intent_id.as_deref(),
            blob_sha.as_deref(),
            blob_len,
            prev_sha,
            payload_bytes,
        );
        if actual_sha != claimed_sha {
            return ParseResult::InteriorCorruption {
                detail: format!("frame SHA-256 mismatch at seq {seq}"),
            };
        }

        events.push(StoredThreadEvent {
            seq,
            op_id: op_id.to_string(),
            kind,
            intent_id,
            payload_bytes: payload_bytes.to_vec(),
            blob_sha256: blob_sha.clone(),
            blob_len: if blob_sha.is_some() {
                Some(blob_len)
            } else {
                None
            },
        });
        expected_prev = actual_sha;
        expected_seq += 1;
        pos = frame_end;
    }

    ParseResult::Clean {
        events,
        last_sha: expected_prev,
    }
}

/// Strictly side-effect-free live inspection (`O_RDONLY`, zero lockfile or mutation).
pub fn inspect_readonly(thread_dir: &Path) -> ThreadInspectOutcome {
    let lp = log_path(thread_dir);
    let mut f = match File::open(&lp) {
        Ok(f) => f,
        Err(e) => {
            return ThreadInspectOutcome::RefusedCorruption {
                detail: format!("open readonly thread.hlog failed: {e}"),
            };
        }
    };
    let mut raw = Vec::new();
    if let Err(e) = f.read_to_end(&mut raw) {
        return ThreadInspectOutcome::RefusedCorruption {
            detail: format!("read thread.hlog failed: {e}"),
        };
    }

    match parse_hlog_bytes(&raw) {
        ParseResult::Clean { events, .. } => {
            let mut hydrated = Vec::with_capacity(events.len());
            for mut ev in events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    match verify_blob_readonly(thread_dir, sha, len) {
                        Ok(b) => ev.payload_bytes = b,
                        Err(detail) => {
                            return ThreadInspectOutcome::RefusedDanglingBlob {
                                seq: ev.seq,
                                sha256: sha.clone(),
                                detail,
                            };
                        }
                    }
                }
                hydrated.push(ev);
            }
            let unresolved = classify_unresolved_intents(&hydrated);
            ThreadInspectOutcome::Clean {
                events: hydrated,
                unresolved_intents: unresolved,
            }
        }
        ParseResult::TruncatedTail {
            events,
            truncated_offset,
            detail,
        } => ThreadInspectOutcome::RefusedTruncatedTail {
            valid_prefix_count: events.len(),
            truncated_offset,
            detail,
        },
        ParseResult::InteriorCorruption { detail } => {
            ThreadInspectOutcome::RefusedCorruption { detail }
        }
    }
}

/// Reconciliation may release liability: exclude live appenders and finish
/// the barrier if a process died after writing a receipt but before sync.
pub(crate) fn lock_for_reconcile(thread_dir: &Path) -> Result<ExclusiveLock, String> {
    if !lock_path(thread_dir).is_file() {
        return Err("missing writer lock: cannot reconcile a detached snapshot".into());
    }
    let lock = ExclusiveLock::try_acquire(&lock_path(thread_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or("writer_locked: cannot reconcile active thread")?;
    let file = OpenOptions::new()
        .write(true)
        .open(log_path(thread_dir))
        .map_err(|e| format!("open receipt log: {e}"))?;
    durable_sync_file(&file).map_err(|e| format!("sync receipt log: {e}"))?;
    Ok(lock)
}

/// Separate explicit writer recovery (truncates ONLY a cleanly diagnosed incomplete tail).
pub fn recover_writer(thread_dir: &Path) -> Result<ThreadRecoveryOutcome, String> {
    let _lock = ExclusiveLock::try_acquire(&lock_path(thread_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| {
            "writer_locked: cannot recover while another writer holds flock".to_string()
        })?;

    let lp = log_path(thread_dir);
    let raw = fs::read(&lp).map_err(|e| format!("read thread.hlog failed: {e}"))?;
    let total_len = raw.len() as u64;

    match parse_hlog_bytes(&raw) {
        ParseResult::Clean { events, .. } => {
            let mut hydrated = Vec::with_capacity(events.len());
            for mut ev in events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    match verify_blob_readonly(thread_dir, sha, len) {
                        Ok(b) => ev.payload_bytes = b,
                        Err(detail) => {
                            return Ok(ThreadRecoveryOutcome::RefusedDanglingBlob { detail })
                        }
                    }
                }
                hydrated.push(ev);
            }
            let unresolved = classify_unresolved_intents(&hydrated);
            Ok(ThreadRecoveryOutcome::Clean {
                events: hydrated,
                unresolved_intents: unresolved,
            })
        }
        ParseResult::TruncatedTail {
            events,
            truncated_offset,
            ..
        } => {
            let mut hydrated = Vec::with_capacity(events.len());
            for mut ev in events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    match verify_blob_readonly(thread_dir, sha, len) {
                        Ok(b) => ev.payload_bytes = b,
                        Err(detail) => {
                            return Ok(ThreadRecoveryOutcome::RefusedDanglingBlob { detail })
                        }
                    }
                }
                hydrated.push(ev);
            }
            let f = OpenOptions::new()
                .write(true)
                .open(&lp)
                .map_err(|e| format!("open thread.hlog for truncate failed: {e}"))?;
            f.set_len(truncated_offset)
                .map_err(|e| format!("truncate thread.hlog failed: {e}"))?;
            durable_sync_file(&f).map_err(|e| format!("sync truncated thread.hlog failed: {e}"))?;
            let unresolved = classify_unresolved_intents(&hydrated);
            Ok(ThreadRecoveryOutcome::RepairedTrailingTruncate {
                events: hydrated,
                unresolved_intents: unresolved,
                truncated_bytes: total_len.saturating_sub(truncated_offset),
            })
        }
        ParseResult::InteriorCorruption { detail } => {
            Ok(ThreadRecoveryOutcome::RefusedInteriorCorruption { detail })
        }
    }
}
