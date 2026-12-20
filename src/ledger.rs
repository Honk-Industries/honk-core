//! Workspace / budget-domain strict-cap reservation ledger (B3, B5, ADR-0006, ADR-0007).
//!
//! Uses the same provisional hash-chained ASCII-framed log + `flock` durability model
//! (`ledger.hlog` + `ledger.lock`) — zero bundled C SQLite dependency and zero hot-journal
//! live-inspection hazards.
//!
//! Accounting invariants:
//! - Exact checked `PicoUsd` (`i128`, 10^-12 USD) arithmetic; zero floating-point drift.
//! - Atomic pre-dispatch reservation under exclusive `flock` + `F_FULLFSYNC`/`fsync`.
//! - `total_committed = settled + in_flight_reserved + unsettled_liability + written_off_liability`.
//! - Idempotent settlement: replaying the same settlement for an `op_id` is a safe no-op.
//! - Audited write-off (`WRITEOFF`): transitions an unsettled/in-flight liability to audited
//!   `WrittenOff` WITHOUT restoring spending capacity under the unchanged cap (Astra B3).
//! - Read-only `inspect_readonly`: strictly `O_RDONLY`, zero lockfile or filesystem mutation.

use crate::durability::{durable_sync_dir, durable_sync_file, sha256_hex, ExclusiveLock};
use crate::money::{BillingOutcome, PicoUsd};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LedgerEntry {
    Reserve {
        op_id: String,
        thread_ref: String,
        candidate_max_picos: PicoUsd,
        cap_picos_at_reserve: PicoUsd,
    },
    Settle {
        op_id: String,
        billing: BillingOutcome,
    },
    Unsettled {
        op_id: String,
        reason: String,
    },
    WriteOff {
        op_id: String,
        reason: String,
    },
    SettleOverrun {
        op_id: String,
        billing: BillingOutcome,
        reported_picos: Option<PicoUsd>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpLedgerState {
    InFlightReserved,
    Settled,
    UnsettledLiability,
    WrittenOffLiability,
    AccountingBreach,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpLedgerRecord {
    pub op_id: String,
    /// New threaded reservations bind to the unique serialized intent; legacy paths are inspectable only.
    pub thread_ref: String,
    pub candidate_max_picos: PicoUsd,
    pub state: OpLedgerState,
    pub settled_picos: Option<PicoUsd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_picos: Option<PicoUsd>,
    pub billing: Option<BillingOutcome>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSummary {
    pub settled_picos: PicoUsd,
    pub in_flight_reserved_picos: PicoUsd,
    pub unsettled_liability_picos: PicoUsd,
    pub written_off_liability_picos: PicoUsd,
    pub accounting_breach_picos: PicoUsd,
    pub total_committed_picos: PicoUsd,
    pub entry_count: usize,
    pub ops: BTreeMap<String, OpLedgerRecord>,
}

impl LedgerSummary {
    pub fn remaining_under_cap(&self, cap: PicoUsd) -> PicoUsd {
        if self.total_committed_picos >= cap {
            PicoUsd::ZERO
        } else {
            cap.checked_sub(self.total_committed_picos)
                .unwrap_or(PicoUsd::ZERO)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleResult {
    SettledNow,
    MarkedUnsettledUnknown,
    AlreadySettledIdempotent,
    AccountingBreach,
}

fn ledger_log_path(ledger_dir: &Path) -> PathBuf {
    ledger_dir.join("ledger.hlog")
}

fn ledger_lock_path(ledger_dir: &Path) -> PathBuf {
    ledger_dir.join("ledger.lock")
}

fn compute_ledger_hash(seq: u64, prev_sha: &str, json_bytes: &[u8]) -> String {
    let mut preimage = Vec::with_capacity(128 + json_bytes.len());
    preimage.extend_from_slice(format!("HLED1|{seq}|{prev_sha}|").as_bytes());
    preimage.extend_from_slice(json_bytes);
    sha256_hex(&preimage)
}

fn encode_ledger_frame(
    seq: u64,
    prev_sha: &str,
    entry: &LedgerEntry,
) -> Result<(Vec<u8>, String), String> {
    let payload = serde_json::to_vec(entry).map_err(|e| format!("encode ledger entry: {e}"))?;
    let frame_sha = compute_ledger_hash(seq, prev_sha, &payload);
    let mut out = Vec::with_capacity(200 + payload.len());
    out.extend_from_slice(
        format!(
            "HLED1 {} {} {} {}\n",
            seq,
            payload.len(),
            prev_sha,
            frame_sha
        )
        .as_bytes(),
    );
    out.extend_from_slice(&payload);
    out.push(b'\n');
    out.extend_from_slice(format!("END {frame_sha}\n").as_bytes());
    Ok((out, frame_sha))
}

enum LedgerParse {
    Clean {
        entries: Vec<LedgerEntry>,
        last_sha: String,
    },
    TruncatedTail {
        truncated_offset: u64,
        detail: String,
    },
    Corrupt {
        detail: String,
    },
}

fn is_valid_ledger_truncated_header(prefix: &str, expected_seq: u64, expected_prev: &str) -> bool {
    if prefix.is_empty()
        || prefix
            .bytes()
            .any(|b| !b.is_ascii() || b.is_ascii_control())
    {
        return false;
    }
    if !prefix.contains(' ') {
        return "HLED1".starts_with(prefix);
    }
    let tokens: Vec<&str> = prefix.split(' ').collect();
    if tokens.len() > 5 || tokens[0] != "HLED1" {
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
                    let s = expected_seq.to_string();
                    if is_partial {
                        s.starts_with(tok)
                    } else {
                        tok == s
                    }
                }
                2 => {
                    !tok.is_empty()
                        && tok.bytes().all(|b| b.is_ascii_digit())
                        && tok.parse::<usize>().is_ok()
                }
                3 => {
                    if is_partial {
                        expected_prev.starts_with(tok)
                    } else {
                        tok == expected_prev
                    }
                }
                4 => {
                    !tok.is_empty() && tok.len() <= 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())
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

fn parse_ledger_bytes(raw: &[u8]) -> LedgerParse {
    let mut entries = Vec::new();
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
                let s = match std::str::from_utf8(rem) {
                    Ok(v) => v,
                    Err(_) => {
                        return LedgerParse::Corrupt {
                            detail: format!("non-UTF8 ledger EOF at offset {frame_start}"),
                        };
                    }
                };
                if is_valid_ledger_truncated_header(s, expected_seq, &expected_prev) {
                    return LedgerParse::TruncatedTail {
                        truncated_offset: frame_start as u64,
                        detail: format!("truncated ledger header at offset {frame_start}"),
                    };
                }
                return LedgerParse::Corrupt {
                    detail: format!("malformed ledger EOF at offset {frame_start}: {s:?}"),
                };
            }
        };

        let header = match std::str::from_utf8(&rem[..header_nl]) {
            Ok(s) => s,
            Err(_) => {
                return LedgerParse::Corrupt {
                    detail: format!("non-UTF8 ledger header at offset {frame_start}"),
                };
            }
        };
        let parts: Vec<&str> = header.split(' ').collect();
        if parts.len() != 5 || parts[0] != "HLED1" {
            return LedgerParse::Corrupt {
                detail: format!("malformed ledger header fields at offset {frame_start}"),
            };
        }
        let seq: u64 = match parts[1].parse() {
            Ok(v) if v == expected_seq => v,
            _ => {
                return LedgerParse::Corrupt {
                    detail: format!("ledger seq mismatch at offset {frame_start}"),
                };
            }
        };
        let payload_len: usize = match parts[2].parse() {
            Ok(v) => v,
            Err(_) => {
                return LedgerParse::Corrupt {
                    detail: format!("bad ledger payload_len at seq {seq}"),
                };
            }
        };
        let prev_sha = parts[3];
        let claimed_sha = parts[4];
        if prev_sha != expected_prev
            || claimed_sha.len() != 64
            || !claimed_sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return LedgerParse::Corrupt {
                detail: format!("ledger hash chain mismatch at seq {seq}"),
            };
        }

        let payload_start = frame_start + header_nl + 1;
        let payload_end = match payload_start.checked_add(payload_len) {
            Some(v) => v,
            None => {
                return LedgerParse::Corrupt {
                    detail: format!("ledger payload_len overflow at seq {seq}"),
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
                return LedgerParse::Corrupt {
                    detail: format!("ledger frame_end overflow at seq {seq}"),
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
                return LedgerParse::Corrupt {
                    detail: format!("payload length contradicts complete trailer at seq {seq}"),
                };
            }
            if payload_end < total {
                if raw[payload_end] != b'\n' {
                    return LedgerParse::Corrupt {
                        detail: format!("missing ledger payload newline at seq {seq}"),
                    };
                }
                let actual_sha =
                    compute_ledger_hash(seq, prev_sha, &raw[payload_start..payload_end]);
                if actual_sha != claimed_sha {
                    return LedgerParse::Corrupt {
                        detail: format!(
                            "corrupt ledger payload before partial trailer at seq {seq}"
                        ),
                    };
                }
                let partial_trailer = &raw[(payload_end + 1)..];
                if !trailer_expected.as_bytes().starts_with(partial_trailer) {
                    return LedgerParse::Corrupt {
                        detail: format!("corrupt ledger trailer prefix at seq {seq}"),
                    };
                }
            }
            return LedgerParse::TruncatedTail {
                truncated_offset: frame_start as u64,
                detail: format!("truncated ledger frame at seq {seq}"),
            };
        }

        if raw[payload_end] != b'\n'
            || &raw[(payload_end + 1)..frame_end] != trailer_expected.as_bytes()
        {
            return LedgerParse::Corrupt {
                detail: format!("ledger delimiter/trailer mismatch at seq {seq}"),
            };
        }

        let payload_bytes = &raw[payload_start..payload_end];
        let actual_sha = compute_ledger_hash(seq, prev_sha, payload_bytes);
        if actual_sha != claimed_sha {
            return LedgerParse::Corrupt {
                detail: format!("ledger SHA-256 mismatch at seq {seq}"),
            };
        }
        let entry: LedgerEntry = match serde_json::from_slice(payload_bytes) {
            Ok(e) => e,
            Err(e) => {
                return LedgerParse::Corrupt {
                    detail: format!("ledger JSON decode error at seq {seq}: {e}"),
                };
            }
        };
        entries.push(entry);
        expected_prev = actual_sha;
        expected_seq += 1;
        pos = frame_end;
    }

    LedgerParse::Clean {
        entries,
        last_sha: expected_prev,
    }
}

fn fold_entries(entries: &[LedgerEntry]) -> Result<LedgerSummary, String> {
    let mut ops: BTreeMap<String, OpLedgerRecord> = BTreeMap::new();
    for entry in entries {
        match entry {
            LedgerEntry::Reserve {
                op_id,
                thread_ref,
                candidate_max_picos,
                ..
            } => {
                if ops.contains_key(op_id) {
                    return Err(format!(
                        "corrupt ledger: duplicate Reserve for op_id {op_id}"
                    ));
                }
                ops.insert(
                    op_id.clone(),
                    OpLedgerRecord {
                        op_id: op_id.clone(),
                        thread_ref: thread_ref.clone(),
                        candidate_max_picos: *candidate_max_picos,
                        state: OpLedgerState::InFlightReserved,
                        settled_picos: None,
                        reported_picos: None,
                        billing: None,
                        detail: None,
                    },
                );
            }
            LedgerEntry::Settle { op_id, billing } => {
                let rec = ops
                    .get_mut(op_id)
                    .ok_or_else(|| format!("corrupt ledger: Settle for unknown op_id {op_id}"))?;
                match billing {
                    BillingOutcome::VerifiedZero { reason } => {
                        rec.state = OpLedgerState::Settled;
                        rec.settled_picos = Some(PicoUsd::ZERO);
                        rec.billing = Some(billing.clone());
                        rec.detail = Some(reason.clone());
                    }
                    BillingOutcome::Settled { cost_picos } => {
                        rec.state = OpLedgerState::Settled;
                        rec.settled_picos = Some(*cost_picos);
                        rec.billing = Some(billing.clone());
                        rec.detail = None;
                    }
                    BillingOutcome::Unknown { reason, .. } => {
                        rec.state = OpLedgerState::UnsettledLiability;
                        rec.settled_picos = None;
                        rec.reported_picos = billing.reported_cost_picos();
                        rec.billing = Some(billing.clone());
                        rec.detail = Some(reason.clone());
                    }
                }
            }
            LedgerEntry::Unsettled { op_id, reason } => {
                let rec = ops.get_mut(op_id).ok_or_else(|| {
                    format!("corrupt ledger: Unsettled for unknown op_id {op_id}")
                })?;
                rec.state = OpLedgerState::UnsettledLiability;
                rec.detail = Some(reason.clone());
            }
            LedgerEntry::WriteOff { op_id, reason } => {
                let rec = ops
                    .get_mut(op_id)
                    .ok_or_else(|| format!("corrupt ledger: WriteOff for unknown op_id {op_id}"))?;
                rec.state = OpLedgerState::WrittenOffLiability;
                rec.detail = Some(reason.clone());
            }
            LedgerEntry::SettleOverrun {
                op_id,
                billing,
                reported_picos,
                reason,
            } => {
                let rec = ops.get_mut(op_id).ok_or_else(|| {
                    format!("corrupt ledger: SettleOverrun for unknown op_id {op_id}")
                })?;
                if rec.state == OpLedgerState::WrittenOffLiability {
                    return Err(format!(
                        "corrupt ledger: SettleOverrun for written-off op_id {op_id}"
                    ));
                }
                rec.state = OpLedgerState::AccountingBreach;
                rec.settled_picos = match billing {
                    BillingOutcome::Settled { cost_picos } => Some(*cost_picos),
                    _ => None,
                };
                rec.reported_picos = *reported_picos;
                rec.billing = Some(billing.clone());
                rec.detail = Some(reason.clone());
            }
        }
    }

    let mut settled_picos = PicoUsd::ZERO;
    let mut in_flight_reserved_picos = PicoUsd::ZERO;
    let mut unsettled_liability_picos = PicoUsd::ZERO;
    let mut written_off_liability_picos = PicoUsd::ZERO;
    let mut accounting_breach_picos = PicoUsd::ZERO;

    for rec in ops.values() {
        match rec.state {
            OpLedgerState::Settled => {
                let amt = rec.settled_picos.unwrap_or(PicoUsd::ZERO);
                settled_picos = settled_picos.checked_add(amt)?;
            }
            OpLedgerState::InFlightReserved => {
                in_flight_reserved_picos =
                    in_flight_reserved_picos.checked_add(rec.candidate_max_picos)?;
            }
            OpLedgerState::UnsettledLiability => {
                unsettled_liability_picos =
                    unsettled_liability_picos.checked_add(rec.candidate_max_picos)?;
            }
            OpLedgerState::WrittenOffLiability => {
                // Audited write-off NEVER restores spending capacity under an unchanged cap (Astra B3)!
                written_off_liability_picos =
                    written_off_liability_picos.checked_add(rec.candidate_max_picos)?;
            }
            OpLedgerState::AccountingBreach => {
                let reported = rec.reported_picos.unwrap_or(PicoUsd::ZERO);
                let amt = if reported > rec.candidate_max_picos {
                    reported
                } else {
                    rec.candidate_max_picos
                };
                accounting_breach_picos = accounting_breach_picos.checked_add(amt)?;
            }
        }
    }

    let total_committed_picos = settled_picos
        .checked_add(in_flight_reserved_picos)?
        .checked_add(unsettled_liability_picos)?
        .checked_add(written_off_liability_picos)?
        .checked_add(accounting_breach_picos)?;

    Ok(LedgerSummary {
        settled_picos,
        in_flight_reserved_picos,
        unsettled_liability_picos,
        written_off_liability_picos,
        accounting_breach_picos,
        total_committed_picos,
        entry_count: entries.len(),
        ops,
    })
}

/// Strictly side-effect-free read-only ledger inspection (`O_RDONLY`, zero lockfile/mutation).
pub fn inspect_readonly(ledger_dir: &Path) -> Result<LedgerSummary, String> {
    let lp = ledger_log_path(ledger_dir);
    if !lp.exists() {
        return Ok(LedgerSummary {
            settled_picos: PicoUsd::ZERO,
            in_flight_reserved_picos: PicoUsd::ZERO,
            unsettled_liability_picos: PicoUsd::ZERO,
            written_off_liability_picos: PicoUsd::ZERO,
            accounting_breach_picos: PicoUsd::ZERO,
            total_committed_picos: PicoUsd::ZERO,
            entry_count: 0,
            ops: BTreeMap::new(),
        });
    }
    let mut f = File::open(&lp).map_err(|e| format!("open readonly ledger.hlog failed: {e}"))?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw)
        .map_err(|e| format!("read ledger.hlog failed: {e}"))?;
    match parse_ledger_bytes(&raw) {
        LedgerParse::Clean { entries, .. } => fold_entries(&entries),
        LedgerParse::TruncatedTail { detail, .. } => {
            Err(format!("ledger_truncated_tail (run recovery): {detail}"))
        }
        LedgerParse::Corrupt { detail } => Err(format!("ledger_corrupt: {detail}")),
    }
}

/// Open ledger exclusively under `flock` (acquires lock for one atomic operation and drops on exit).
fn with_locked_ledger<T, F>(ledger_dir: &Path, op: F) -> Result<T, String>
where
    F: FnOnce(&mut File, u64, &str, &LedgerSummary) -> Result<T, String>,
{
    fs::create_dir_all(ledger_dir).map_err(|e| format!("mkdir ledger_dir failed: {e}"))?;
    // Blocking exclusive flock so concurrent workers sharing a cap serialize cleanly (never race!).
    let lock_f = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(ledger_lock_path(ledger_dir))
        .map_err(|e| format!("open ledger.lock failed: {e}"))?;
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(lock_f.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(format!(
                "flock ledger failed: {}",
                std::io::Error::last_os_error()
            ));
        }
    }

    let lp = ledger_log_path(ledger_dir);
    let existed = lp.exists();
    let (summary, last_seq, last_sha) = if existed {
        let raw = fs::read(&lp).map_err(|e| format!("read ledger.hlog failed: {e}"))?;
        match parse_ledger_bytes(&raw) {
            LedgerParse::Clean { entries, last_sha } => {
                let sum = fold_entries(&entries)?;
                (sum, entries.len() as u64, last_sha)
            }
            LedgerParse::TruncatedTail { detail, .. } => {
                return Err(format!(
                    "refusing ledger write on truncated tail (run `honk recover`): {detail}"
                ));
            }
            LedgerParse::Corrupt { detail } => {
                return Err(format!("refusing ledger write on corrupt ledger: {detail}"));
            }
        }
    } else {
        (
            LedgerSummary {
                settled_picos: PicoUsd::ZERO,
                in_flight_reserved_picos: PicoUsd::ZERO,
                unsettled_liability_picos: PicoUsd::ZERO,
                written_off_liability_picos: PicoUsd::ZERO,
                accounting_breach_picos: PicoUsd::ZERO,
                total_committed_picos: PicoUsd::ZERO,
                entry_count: 0,
                ops: BTreeMap::new(),
            },
            0,
            GENESIS_PREV.to_string(),
        )
    };

    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&lp)
        .map_err(|e| format!("open ledger.hlog for append failed: {e}"))?;
    file.seek(SeekFrom::End(0))
        .map_err(|e| format!("seek ledger end failed: {e}"))?;
    if !existed {
        durable_sync_file(&file).map_err(|e| format!("sync new ledger.hlog failed: {e}"))?;
        durable_sync_dir(ledger_dir).map_err(|e| format!("sync ledger dir failed: {e}"))?;
    }

    let result = op(&mut file, last_seq, &last_sha, &summary);
    drop(lock_f);
    result
}

/// Validate that ledger operations belonging to this thread lineage are present in the current
/// restored copy and not unresolved/breached. Call under ledger `flock` for authority checks.
pub fn validate_lineage_authority(
    summary: &LedgerSummary,
    lineage: &str,
    present_intents: &std::collections::HashSet<String>,
) -> Result<(), String> {
    let prefix = format!("{lineage}|");
    for rec in summary.ops.values() {
        let Some(intent_digest) = rec.thread_ref.strip_prefix(&prefix) else {
            continue;
        };
        if !present_intents.contains(intent_digest) {
            return Err(format!(
                "stale_or_detached_thread: ledger op {} belongs to this thread lineage but its intent is absent from the restored copy; reconcile or use a fresh budget domain",
                rec.op_id
            ));
        }
        match rec.state {
            OpLedgerState::InFlightReserved | OpLedgerState::UnsettledLiability => {
                return Err(format!(
                    "uncertain_external_effect: ledger op {} for this thread lineage is unresolved; reconcile before dispatch",
                    rec.op_id
                ));
            }
            OpLedgerState::AccountingBreach => {
                return Err(format!(
                    "accounting_breach_pending_reconciliation: ledger op {} requires reconciliation before dispatch",
                    rec.op_id
                ));
            }
            OpLedgerState::Settled | OpLedgerState::WrittenOffLiability => {}
        }
    }
    Ok(())
}

/// Step 3 of B3: Atomically validate cap headroom and persist pre-dispatch reservation.
pub fn reserve_atomic(
    ledger_dir: &Path,
    op_id: &str,
    thread_ref: &str,
    candidate_max_picos: PicoUsd,
    cap_picos: PicoUsd,
) -> Result<LedgerSummary, String> {
    reserve_atomic_with_lineage(
        ledger_dir,
        op_id,
        thread_ref,
        candidate_max_picos,
        cap_picos,
        None,
    )
}

/// Reserve while re-validating thread-lineage authority under the same exclusive ledger lock.
pub fn reserve_atomic_with_lineage(
    ledger_dir: &Path,
    op_id: &str,
    thread_ref: &str,
    candidate_max_picos: PicoUsd,
    cap_picos: PicoUsd,
    lineage_authority: Option<(&str, &std::collections::HashSet<String>)>,
) -> Result<LedgerSummary, String> {
    if cap_picos.is_zero() {
        return Err("strict cap must be strictly positive".to_string());
    }
    with_locked_ledger(ledger_dir, |file, last_seq, last_sha, summary| {
        if let Some((lineage, present_intents)) = lineage_authority {
            validate_lineage_authority(summary, lineage, present_intents)?;
        }
        if let Some(breach) = summary
            .ops
            .values()
            .find(|r| r.state == OpLedgerState::AccountingBreach)
        {
            return Err(format!(
                "accounting_breach_pending_reconciliation: op {} recorded exposure exceeds its reservation; further spend blocked",
                breach.op_id
            ));
        }
        if summary.ops.contains_key(op_id) {
            return Err(format!(
                "duplicate reservation rejected for op_id {op_id} (zero duplicate dispatch)"
            ));
        }
        let projected = summary
            .total_committed_picos
            .checked_add(candidate_max_picos)?;
        if projected > cap_picos {
            return Err(format!(
                "budget_cap_exceeded: committed {} + candidate_max {} = {} > cap {}",
                summary.total_committed_picos, candidate_max_picos, projected, cap_picos
            ));
        }
        let entry = LedgerEntry::Reserve {
            op_id: op_id.to_string(),
            thread_ref: thread_ref.to_string(),
            candidate_max_picos,
            cap_picos_at_reserve: cap_picos,
        };
        let (frame, _) = encode_ledger_frame(last_seq + 1, last_sha, &entry)?;
        file.write_all(&frame)
            .map_err(|e| format!("write ledger reserve failed: {e}"))?;
        durable_sync_file(file).map_err(|e| format!("sync ledger reserve failed: {e}"))?;

        let mut updated = summary.clone();
        updated.in_flight_reserved_picos = updated
            .in_flight_reserved_picos
            .checked_add(candidate_max_picos)?;
        updated.total_committed_picos = projected;
        updated.entry_count += 1;
        updated.ops.extend(fold_entries(&[entry])?.ops);
        Ok(updated)
    })
}

/// Step 6 of B3: Idempotently settle a reserved operation in the budget ledger.
pub fn settle_idempotent(
    ledger_dir: &Path,
    op_id: &str,
    billing: &BillingOutcome,
) -> Result<SettleResult, String> {
    settle_idempotent_with_breach(ledger_dir, op_id, billing, None)
}

/// Settle unless the provider reported more than the reservation (or an explicit upper-bound
/// violation was detected). Overruns durably become `AccountingBreach` with actual exposure.
pub fn settle_idempotent_with_breach(
    ledger_dir: &Path,
    op_id: &str,
    billing: &BillingOutcome,
    breach_reason: Option<&str>,
) -> Result<SettleResult, String> {
    with_locked_ledger(ledger_dir, |file, last_seq, last_sha, summary| {
        let rec = summary
            .ops
            .get(op_id)
            .ok_or_else(|| format!("cannot settle unknown op_id {op_id}"))?;

        if rec.state == OpLedgerState::AccountingBreach {
            if rec.billing.as_ref() == Some(billing) {
                return Ok(SettleResult::AccountingBreach);
            }
            return Err(format!(
                "conflicting re-settlement for breached op_id {op_id}: existing={:?} new={billing:?}",
                rec.billing
            ));
        }
        match rec.state {
            OpLedgerState::Settled => {
                if rec.billing.as_ref() == Some(billing) {
                    return Ok(SettleResult::AlreadySettledIdempotent);
                }
                return Err(format!(
                    "conflicting re-settlement for op_id {op_id}: existing={:?} new={billing:?}",
                    rec.billing
                ));
            }
            OpLedgerState::WrittenOffLiability => {
                return Err(format!(
                    "cannot settle already written-off op_id {op_id} without explicit cap amendment"
                ));
            }
            OpLedgerState::InFlightReserved | OpLedgerState::UnsettledLiability => {}
            OpLedgerState::AccountingBreach => unreachable!(),
        }

        let reported = billing.reported_cost_picos();
        let overrun = reported
            .map(|p| p > rec.candidate_max_picos)
            .unwrap_or(false);
        if breach_reason.is_some() || overrun {
            let reason = breach_reason.map(|s| s.to_string()).unwrap_or_else(|| {
                format!(
                    "accounting_breach:reported_cost:{} > reserved:{}",
                    reported.map(|p| p.as_picos()).unwrap_or(0),
                    rec.candidate_max_picos.as_picos()
                )
            });
            let entry = LedgerEntry::SettleOverrun {
                op_id: op_id.to_string(),
                billing: billing.clone(),
                reported_picos: reported,
                reason,
            };
            let (frame, _) = encode_ledger_frame(last_seq + 1, last_sha, &entry)?;
            file.write_all(&frame)
                .map_err(|e| format!("write ledger breach failed: {e}"))?;
            durable_sync_file(file).map_err(|e| format!("sync ledger breach failed: {e}"))?;
            return Ok(SettleResult::AccountingBreach);
        }

        if rec.state == OpLedgerState::UnsettledLiability && rec.billing.as_ref() == Some(billing) {
            return Ok(SettleResult::MarkedUnsettledUnknown);
        }
        let entry = LedgerEntry::Settle {
            op_id: op_id.to_string(),
            billing: billing.clone(),
        };
        let (frame, _) = encode_ledger_frame(last_seq + 1, last_sha, &entry)?;
        file.write_all(&frame)
            .map_err(|e| format!("write ledger settle failed: {e}"))?;
        durable_sync_file(file).map_err(|e| format!("sync ledger settle failed: {e}"))?;

        match billing {
            BillingOutcome::Unknown { .. } => Ok(SettleResult::MarkedUnsettledUnknown),
            BillingOutcome::VerifiedZero { .. } | BillingOutcome::Settled { .. } => {
                Ok(SettleResult::SettledNow)
            }
        }
    })
}

/// Transition an in-flight reservation to explicit `UnsettledLiability` (retains full reservation).
pub fn mark_unsettled(ledger_dir: &Path, op_id: &str, reason: &str) -> Result<(), String> {
    with_locked_ledger(ledger_dir, |file, last_seq, last_sha, summary| {
        let rec = summary
            .ops
            .get(op_id)
            .ok_or_else(|| format!("cannot mark unknown op_id {op_id} unsettled"))?;
        if matches!(
            rec.state,
            OpLedgerState::Settled
                | OpLedgerState::WrittenOffLiability
                | OpLedgerState::AccountingBreach
        ) {
            return Err(format!(
                "cannot mark op_id {op_id} unsettled from state {:?}",
                rec.state
            ));
        }
        if rec.state == OpLedgerState::UnsettledLiability {
            return Ok(());
        }
        let entry = LedgerEntry::Unsettled {
            op_id: op_id.to_string(),
            reason: reason.to_string(),
        };
        let (frame, _) = encode_ledger_frame(last_seq + 1, last_sha, &entry)?;
        file.write_all(&frame)
            .map_err(|e| format!("write ledger unsettled failed: {e}"))?;
        durable_sync_file(file).map_err(|e| format!("sync ledger unsettled failed: {e}"))?;
        Ok(())
    })
}

/// Audited operator write-off of an unsettled/in-flight liability.
/// Requires explicit `allow_reconcile` authority and NEVER restores cap headroom (Astra B3).
pub fn audit_writeoff(
    ledger_dir: &Path,
    op_id: &str,
    reason: &str,
    allow_reconcile: bool,
) -> Result<(), String> {
    if !allow_reconcile {
        return Err("authority_revoked: allow_reconcile=false blocks ledger write-off".to_string());
    }
    if reason.trim().is_empty() {
        return Err("write-off requires a non-empty audit reason".to_string());
    }
    with_locked_ledger(ledger_dir, |file, last_seq, last_sha, summary| {
        let rec = summary
            .ops
            .get(op_id)
            .ok_or_else(|| format!("cannot write off unknown op_id {op_id}"))?;
        match rec.state {
            OpLedgerState::WrittenOffLiability => return Ok(()),
            OpLedgerState::Settled | OpLedgerState::AccountingBreach => {
                return Err(format!(
                    "cannot write off op_id {op_id} from state {:?}",
                    rec.state
                ));
            }
            OpLedgerState::InFlightReserved | OpLedgerState::UnsettledLiability => {}
        }
        let entry = LedgerEntry::WriteOff {
            op_id: op_id.to_string(),
            reason: reason.to_string(),
        };
        let (frame, _) = encode_ledger_frame(last_seq + 1, last_sha, &entry)?;
        file.write_all(&frame)
            .map_err(|e| format!("write ledger writeoff failed: {e}"))?;
        durable_sync_file(file).map_err(|e| format!("sync ledger writeoff failed: {e}"))?;
        Ok(())
    })
}

/// Separate explicit ledger recovery (truncates ONLY a cleanly diagnosed incomplete tail).
pub fn recover_ledger(ledger_dir: &Path) -> Result<u64, String> {
    let _lock = ExclusiveLock::try_acquire(&ledger_lock_path(ledger_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| "ledger_locked: cannot recover active ledger".to_string())?;
    let lp = ledger_log_path(ledger_dir);
    if !lp.exists() {
        return Ok(0);
    }
    let raw = fs::read(&lp).map_err(|e| format!("read ledger.hlog failed: {e}"))?;
    let total_len = raw.len() as u64;
    match parse_ledger_bytes(&raw) {
        LedgerParse::Clean { .. } => Ok(0),
        LedgerParse::TruncatedTail {
            truncated_offset, ..
        } => {
            let f = OpenOptions::new()
                .write(true)
                .open(&lp)
                .map_err(|e| format!("open ledger.hlog for truncate failed: {e}"))?;
            f.set_len(truncated_offset)
                .map_err(|e| format!("truncate ledger.hlog failed: {e}"))?;
            durable_sync_file(&f).map_err(|e| format!("sync truncated ledger.hlog failed: {e}"))?;
            Ok(total_len.saturating_sub(truncated_offset))
        }
        LedgerParse::Corrupt { detail } => {
            Err(format!("refusing corrupt ledger recovery: {detail}"))
        }
    }
}
