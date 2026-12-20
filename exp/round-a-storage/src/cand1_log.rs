//! Candidate 1 (ADR-0007): ASCII-framed hash-chained append-only log + external
//! content-addressed blobs + `flock` single-writer ownership.
//!
//! Frame format (strict ASCII header + exact byte-length payload + ASCII END trailer):
//!   HLOG1 <seq> <op_id> <kind> <intent_or_-> <blob_sha_or_-> <blob_len> <payload_len> <prev_sha256> <frame_sha256>\n
//!   <exact payload_len bytes>\n
//!   END <frame_sha256>\n
//!
//! Hash chain: `prev_sha256` = `"0"*64` for seq=1, else previous frame's `frame_sha256`.
//! `frame_sha256 = SHA256("HLOG1|<seq>|<op_id>|<kind>|<intent>|<blob_sha>|<blob_len>|<prev_sha256>|" || payload_inline_bytes)`.

use crate::durability::{
    durable_sync_dir, durable_sync_file, publish_blob, sha256_hex, trigger_sigkill,
    verify_blob_readonly, ExclusiveThreadLock, FaultPoint, SyncMode,
};
use crate::model::{
    classify_unresolved_intents, CommitResult, EventInput, EventKind, InspectOutcome, LogicalEvent,
    RecoveryOutcome,
};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn log_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("thread.hlog")
}

fn lock_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("writer.lock")
}

fn compute_frame_hash(
    seq: u64,
    op_id: &str,
    kind: EventKind,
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
    kind: EventKind,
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

/// Exclusive single-writer handle holding `flock` across logical multi-step operations.
pub struct Cand1Writer {
    thread_dir: PathBuf,
    sync_mode: SyncMode,
    _lock: ExclusiveThreadLock,
    file: File,
    last_seq: u64,
    last_sha: String,
    seen_op_ids: HashSet<String>,
}

impl Cand1Writer {
    /// Open or create a Candidate 1 thread for exclusive writing.
    /// Fails closed if another writer holds the lock or if the log has unrecovered damage.
    pub fn open(thread_dir: &Path, sync_mode: SyncMode) -> Result<Self, String> {
        fs::create_dir_all(thread_dir).map_err(|e| format!("mkdir failed: {e}"))?;
        let lock = ExclusiveThreadLock::try_acquire(&lock_path(thread_dir))
            .map_err(|e| format!("flock error: {e}"))?
            .ok_or_else(|| "writer_locked: exclusive flock held by another writer".to_string())?;

        let lp = log_path(thread_dir);
        let existed = lp.exists();
        if existed {
            // Verify clean log state before appending (never silently repair on open!).
            match inspect_readonly(thread_dir) {
                InspectOutcome::Clean { events, .. } => {
                    let last_seq = events.last().map(|e| e.seq).unwrap_or(0);
                    let last_sha = read_last_frame_sha(&lp)?;
                    let seen_op_ids: HashSet<String> =
                        events.iter().map(|e| e.op_id.clone()).collect();
                    let mut file = OpenOptions::new()
                        .read(true)
                        .append(true)
                        .open(&lp)
                        .map_err(|e| format!("open hlog failed: {e}"))?;
                    file.seek(SeekFrom::End(0))
                        .map_err(|e| format!("seek end failed: {e}"))?;
                    return Ok(Self {
                        thread_dir: thread_dir.to_path_buf(),
                        sync_mode,
                        _lock: lock,
                        file,
                        last_seq,
                        last_sha,
                        seen_op_ids,
                    });
                }
                other => {
                    return Err(format!(
                        "refusing to open unrecovered/corrupt Cand 1 log: {other:?}"
                    ));
                }
            }
        }

        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .append(true)
            .open(&lp)
            .map_err(|e| format!("create hlog failed: {e}"))?;
        durable_sync_file(&file, sync_mode).map_err(|e| format!("sync new hlog failed: {e}"))?;
        durable_sync_dir(thread_dir, sync_mode)
            .map_err(|e| format!("sync thread dir failed: {e}"))?;
        Ok(Self {
            thread_dir: thread_dir.to_path_buf(),
            sync_mode,
            _lock: lock,
            file,
            last_seq: 0,
            last_sha: GENESIS_PREV.to_string(),
            seen_op_ids: HashSet::new(),
        })
    }

    pub fn append(
        &mut self,
        input: &EventInput,
        fault: FaultPoint,
    ) -> Result<CommitResult, String> {
        validate_token(&input.op_id, "op_id")?;
        if self.seen_op_ids.contains(&input.op_id) {
            return Err(format!("duplicate op_id: {}", input.op_id));
        }
        if let Some(ref iid) = input.intent_id {
            validate_token(iid, "intent_id")?;
        }

        let mut app_bytes_written: u64 = 0;
        let (blob_sha, blob_len) = if let Some(ref blob_bytes) = input.external_blob {
            let (sha, len, written) =
                publish_blob(&self.thread_dir, blob_bytes, self.sync_mode, fault)
                    .map_err(|e| format!("blob publish failed: {e}"))?;
            app_bytes_written += written;
            (Some(sha), len)
        } else {
            (None, 0)
        };

        let next_seq = self.last_seq + 1;
        let (frame_bytes, frame_sha) = encode_frame(
            next_seq,
            &input.op_id,
            input.kind,
            input.intent_id.as_deref(),
            blob_sha.as_deref(),
            blob_len,
            &self.last_sha,
            &input.payload_inline,
        );

        // Deterministic partial-write fault injection (B2) before durable commit
        match fault {
            FaultPoint::Cand1PartialHeader => {
                let cut = 24.min(frame_bytes.len());
                self.file
                    .write_all(&frame_bytes[..cut])
                    .map_err(|e| e.to_string())?;
                let _ = self.file.flush();
                trigger_sigkill();
            }
            FaultPoint::Cand1PartialPayload => {
                let nl = frame_bytes
                    .iter()
                    .position(|&b| b == b'\n')
                    .unwrap_or(frame_bytes.len() / 2);
                let half = (input.payload_inline.len() / 2).max(1);
                let cut = (nl + 1 + half).min(frame_bytes.len() - 10);
                self.file
                    .write_all(&frame_bytes[..cut])
                    .map_err(|e| e.to_string())?;
                let _ = self.file.flush();
                trigger_sigkill();
            }
            FaultPoint::Cand1PartialTrailer => {
                let cut = frame_bytes.len().saturating_sub(12);
                self.file
                    .write_all(&frame_bytes[..cut])
                    .map_err(|e| e.to_string())?;
                let _ = self.file.flush();
                trigger_sigkill();
            }
            _ => {}
        }

        self.file
            .write_all(&frame_bytes)
            .map_err(|e| format!("write frame failed: {e}"))?;
        app_bytes_written += frame_bytes.len() as u64;
        durable_sync_file(&self.file, self.sync_mode)
            .map_err(|e| format!("sync hlog frame failed: {e}"))?;

        self.last_seq = next_seq;
        self.last_sha = frame_sha;
        self.seen_op_ids.insert(input.op_id.clone());

        if fault == FaultPoint::AfterCommitBeforeAck {
            trigger_sigkill();
        }

        let logical_payload_bytes = (input.payload_inline.len() as u64) + blob_len;
        Ok(CommitResult {
            seq: next_seq,
            app_bytes_written,
            logical_payload_bytes,
            blob_sha256: blob_sha,
        })
    }
}

fn validate_token(val: &str, name: &str) -> Result<(), String> {
    if val.is_empty()
        || val == "-"
        || val
            .bytes()
            .any(|b| b.is_ascii_whitespace() || !b.is_ascii())
    {
        return Err(format!("invalid ASCII frame token for {name}: {val:?}"));
    }
    Ok(())
}

enum ParseResult {
    Clean {
        events: Vec<LogicalEvent>,
        last_sha: String,
    },
    TruncatedTail {
        events: Vec<LogicalEvent>,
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
            .all(|b| b.is_ascii() && !b.is_ascii_whitespace())
}

fn is_hex_prefix(tok: &str) -> bool {
    !tok.is_empty() && tok.len() <= 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_full_sha(tok: &str) -> bool {
    tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validate that an unterminated EOF fragment is a genuine prefix of the
/// `HLOG1 <seq> <op_id> <kind> <intent> <blob_sha> <blob_len> <payload_len> <prev_sha> <frame_sha>`
/// header grammar for the next expected event (not arbitrary garbage at EOF).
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
            // Header cut immediately after a field separating space.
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
                    const KINDS: [&str; 4] = ["user_turn", "assistant_turn", "intent", "receipt"];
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
    let mut expected_seq: u64 = 1;
    let mut expected_prev = GENESIS_PREV.to_string();
    let mut seen_op_ids: HashSet<String> = HashSet::new();
    let mut pos: usize = 0;
    let total = raw.len();

    while pos < total {
        let frame_start = pos;
        let rem = &raw[pos..];

        // Find header line terminator '\n'
        let header_nl = match rem.iter().position(|&b| b == b'\n') {
            Some(i) => i,
            None => {
                // No newline left before EOF: distinguish genuine truncated HLOG1 header vs arbitrary corruption.
                let prefix = match std::str::from_utf8(rem) {
                    Ok(s) => s,
                    Err(_) => {
                        return ParseResult::InteriorCorruption {
                            detail: format!("non-UTF8 garbage at EOF offset {frame_start}"),
                        }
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
                    detail: format!(
                        "invalid/non-HLOG1 header fragment at EOF offset {frame_start}: {prefix:?}"
                    ),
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
                detail: format!("malformed header fields at offset {frame_start}: {header_str:?}"),
            };
        }

        let seq: u64 = match parts[1].parse() {
            Ok(v) if v == expected_seq => v,
            _ => {
                return ParseResult::InteriorCorruption {
                    detail: format!(
                        "seq mismatch at offset {frame_start}: expected {expected_seq}, got {:?}",
                        parts[1]
                    ),
                };
            }
        };
        let op_id = parts[2];
        let kind = match EventKind::parse(parts[3]) {
            Ok(k) => k,
            Err(e) => {
                return ParseResult::InteriorCorruption {
                    detail: format!("bad kind at offset {frame_start}: {e}"),
                };
            }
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
                    detail: format!("bad blob_len at offset {frame_start}"),
                };
            }
        };
        let payload_len: usize = match parts[7].parse() {
            Ok(v) => v,
            Err(_) => {
                return ParseResult::InteriorCorruption {
                    detail: format!("bad payload_len at offset {frame_start}"),
                };
            }
        };
        let prev_sha = parts[8];
        let claimed_sha = parts[9];

        if prev_sha != expected_prev {
            return ParseResult::InteriorCorruption {
                detail: format!(
                    "hash chain break at seq {seq} offset {frame_start}: prev mismatch"
                ),
            };
        }

        // Advance past header line
        let payload_start = frame_start + header_nl + 1;
        let payload_end = match payload_start.checked_add(payload_len) {
            Some(v) => v,
            None => {
                return ParseResult::InteriorCorruption {
                    detail: format!("payload_len overflow at seq {seq}"),
                };
            }
        };
        // Need payload_bytes + '\n' + "END <64-hex>\n" (69 bytes)
        let trailer_expected = format!("END {claimed_sha}\n");
        let frame_end = match payload_end
            .checked_add(1)
            .and_then(|v| v.checked_add(trailer_expected.len()))
        {
            Some(v) => v,
            None => {
                return ParseResult::InteriorCorruption {
                    detail: format!("frame length overflow at seq {seq}"),
                };
            }
        };

        if frame_end > total {
            // Incomplete final frame hitting EOF: if full payload is present, verify delimiter + trailer prefix
            // and frame hash so corruption inside a nearly-complete frame is never misclassified as truncation.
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
                        detail: format!("corrupt trailer bytes at seq {seq}"),
                    };
                }
            }
            return ParseResult::TruncatedTail {
                events,
                truncated_offset: frame_start as u64,
                detail: format!("truncated payload/trailer for seq {seq} at offset {frame_start}"),
            };
        }

        if raw[payload_end] != b'\n' {
            return ParseResult::InteriorCorruption {
                detail: format!("missing payload delimiter at seq {seq} offset {payload_end}"),
            };
        }

        let payload_bytes = &raw[payload_start..payload_end];

        let trailer_slice = &raw[(payload_end + 1)..frame_end];
        if trailer_slice != trailer_expected.as_bytes() {
            return ParseResult::InteriorCorruption {
                detail: format!("trailer mismatch at seq {seq} offset {frame_start}"),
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
                detail: format!("frame SHA-256 mismatch at seq {seq} offset {frame_start}"),
            };
        }

        if !seen_op_ids.insert(op_id.to_string()) {
            return ParseResult::InteriorCorruption {
                detail: format!("duplicate op_id at seq {seq} offset {frame_start}: {op_id:?}"),
            };
        }

        events.push(LogicalEvent {
            seq,
            op_id: op_id.to_string(),
            kind,
            intent_id,
            payload_inline_sha256: sha256_hex(payload_bytes),
            payload_inline_len: payload_bytes.len() as u64,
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

fn read_last_frame_sha(lp: &Path) -> Result<String, String> {
    let raw = fs::read(lp).map_err(|e| format!("read hlog failed: {e}"))?;
    match parse_hlog_bytes(&raw) {
        ParseResult::Clean { last_sha, .. } => Ok(last_sha),
        _ => Err("cannot read last sha from non-clean log".to_string()),
    }
}

/// Strictly side-effect-free live inspection (`O_RDONLY`, zero lock creation, zero mutations).
pub fn inspect_readonly(thread_dir: &Path) -> InspectOutcome {
    let lp = log_path(thread_dir);
    let mut f = match File::open(&lp) {
        Ok(f) => f,
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("open readonly hlog failed: {e}"),
            };
        }
    };
    let mut raw = Vec::new();
    if let Err(e) = f.read_to_end(&mut raw) {
        return InspectOutcome::RefusedCorruption {
            detail: format!("read hlog failed: {e}"),
        };
    }

    match parse_hlog_bytes(&raw) {
        ParseResult::Clean { events, .. } => {
            for ev in &events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    if let Err(detail) = verify_blob_readonly(thread_dir, sha, len) {
                        return InspectOutcome::RefusedDanglingBlob {
                            seq: ev.seq,
                            sha256: sha.clone(),
                            detail,
                        };
                    }
                }
            }
            let unresolved = classify_unresolved_intents(&events);
            InspectOutcome::Clean {
                events,
                unresolved_intents: unresolved,
            }
        }
        ParseResult::TruncatedTail {
            events,
            truncated_offset,
            detail,
        } => InspectOutcome::RefusedTruncatedTail {
            valid_prefix_count: events.len(),
            truncated_offset,
            detail,
        },
        ParseResult::InteriorCorruption { detail } => InspectOutcome::RefusedCorruption { detail },
    }
}

/// Explicit writer recovery (separate from side-effect-free inspection).
/// Acquires exclusive flock, truncates ONLY a cleanly diagnosed trailing incomplete frame,
/// and REFUSES interior corruption or dangling blobs without discarding valid data.
pub fn recover_writer(thread_dir: &Path, sync_mode: SyncMode) -> Result<RecoveryOutcome, String> {
    let _lock = ExclusiveThreadLock::try_acquire(&lock_path(thread_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| {
            "writer_locked: cannot recover while another writer holds flock".to_string()
        })?;

    let lp = log_path(thread_dir);
    let raw = fs::read(&lp).map_err(|e| format!("read hlog failed: {e}"))?;
    let total_len = raw.len() as u64;

    match parse_hlog_bytes(&raw) {
        ParseResult::Clean { events, .. } => {
            for ev in &events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    if let Err(detail) = verify_blob_readonly(thread_dir, sha, len) {
                        return Ok(RecoveryOutcome::RefusedDanglingBlob { detail });
                    }
                }
            }
            let unresolved = classify_unresolved_intents(&events);
            Ok(RecoveryOutcome::Clean {
                events,
                unresolved_intents: unresolved,
            })
        }
        ParseResult::TruncatedTail {
            events,
            truncated_offset,
            ..
        } => {
            for ev in &events {
                if let (Some(ref sha), Some(len)) = (&ev.blob_sha256, ev.blob_len) {
                    if let Err(detail) = verify_blob_readonly(thread_dir, sha, len) {
                        return Ok(RecoveryOutcome::RefusedDanglingBlob { detail });
                    }
                }
            }
            let f = OpenOptions::new()
                .write(true)
                .open(&lp)
                .map_err(|e| format!("open hlog for truncate failed: {e}"))?;
            f.set_len(truncated_offset)
                .map_err(|e| format!("truncate hlog failed: {e}"))?;
            durable_sync_file(&f, sync_mode)
                .map_err(|e| format!("sync truncated hlog failed: {e}"))?;
            let unresolved = classify_unresolved_intents(&events);
            Ok(RecoveryOutcome::RepairedTrailingTruncate {
                events,
                unresolved_intents: unresolved,
                truncated_bytes: total_len.saturating_sub(truncated_offset),
            })
        }
        ParseResult::InteriorCorruption { detail } => {
            Ok(RecoveryOutcome::RefusedInteriorCorruption { detail })
        }
    }
}

/// Quiesced consistent backup copying ONLY authoritative artifacts (`thread.hlog` + `blobs/`)
/// while excluding disposable indexes and lockfiles (ADR-0007 #3, B2).
pub fn backup_quiesced(src_dir: &Path, dst_dir: &Path, sync_mode: SyncMode) -> Result<(), String> {
    let _lock = ExclusiveThreadLock::try_acquire(&lock_path(src_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| "writer_locked: refuse backup of active unquiesced thread".to_string())?;

    // Verify source is clean before copying
    match inspect_readonly(src_dir) {
        InspectOutcome::Clean { .. } => {}
        other => return Err(format!("refusing backup of non-clean source: {other:?}")),
    }

    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    let dst_log = log_path(dst_dir);
    fs::copy(log_path(src_dir), &dst_log).map_err(|e| e.to_string())?;
    let f = File::open(&dst_log).map_err(|e| e.to_string())?;
    durable_sync_file(&f, sync_mode).map_err(|e| e.to_string())?;

    let src_blobs = src_dir.join("blobs");
    if src_blobs.is_dir() {
        let dst_blobs = dst_dir.join("blobs");
        fs::create_dir_all(&dst_blobs).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(&src_blobs).map_err(|e| e.to_string())? {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if !name.starts_with(".tmp.") {
                        let dp = dst_blobs.join(name);
                        fs::copy(&p, &dp).map_err(|e| e.to_string())?;
                        let bf = File::open(&dp).map_err(|e| e.to_string())?;
                        durable_sync_file(&bf, sync_mode).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        durable_sync_dir(&dst_blobs, sync_mode).map_err(|e| e.to_string())?;
    }
    durable_sync_dir(dst_dir, sync_mode).map_err(|e| e.to_string())?;
    Ok(())
}
