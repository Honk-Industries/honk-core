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

use crate::durability::ExclusiveLock;
use crate::frame::{self, Frame, Layout, Log, Tail};
use crate::money::{BillingOutcome, PicoUsd};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

const LAYOUT: Layout = Layout { magic: "HLED1", meta: &[] };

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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

fn append(log: &mut Log, entry: &LedgerEntry) -> Result<(), String> {
    let payload = serde_json::to_vec(entry).map_err(|e| format!("encode ledger entry: {e}"))?;
    log.append(&payload).map(|_| ()).map_err(|e| format!("ledger: {e}"))
}

fn decode(frames: &[Frame]) -> Result<Vec<LedgerEntry>, String> {
    frames
        .iter()
        .map(|f| {
            serde_json::from_slice(f.payload)
                .map_err(|e| format!("ledger_corrupt: entry {}: {e}", f.seq))
        })
        .collect()
}

/// All entries, and the last frame. Refuses a torn or corrupt ledger.
#[allow(clippy::type_complexity)]
fn load(path: &Path) -> Result<(Vec<LedgerEntry>, Option<(u64, String)>), String> {
    let raw = fs::read(path).map_err(|e| format!("read ledger.hlog failed: {e}"))?;
    let (frames, tail) = frame::parse(&LAYOUT, &raw);
    let entries = decode(&frames)?;
    match tail {
        Tail::Clean => {}
        Tail::Torn { detail, .. } => {
            // Suggest recovery only where it can work.
            fold_entries(&entries)?;
            return Err(format!("ledger_truncated_tail (run `skein recover`): {detail}"))
        }
        Tail::Corrupt { detail, .. } => return Err(format!("ledger_corrupt: {detail}")),
    }
    Ok((entries, frames.last().map(|f| (f.seq, f.sha.to_string()))))
}

fn fold_entries(entries: &[LedgerEntry]) -> Result<LedgerSummary, String> {
    let mut ops: BTreeMap<String, OpLedgerRecord> = BTreeMap::new();
    for entry in entries {
        // Nothing may follow a final state, or a later entry could rewrite a settled cost.
        if let LedgerEntry::Settle { op_id, .. }
        | LedgerEntry::Unsettled { op_id, .. }
        | LedgerEntry::WriteOff { op_id, .. }
        | LedgerEntry::SettleOverrun { op_id, .. } = entry
        {
            if let Some(rec) = ops.get(op_id) {
                if !matches!(
                    rec.state,
                    OpLedgerState::InFlightReserved | OpLedgerState::UnsettledLiability
                ) {
                    return Err(format!(
                        "corrupt ledger: op_id {op_id} changes after its final state {:?}",
                        rec.state
                    ));
                }
            }
        }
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
                    BillingOutcome::NotMetered => {
                        return Err(format!("corrupt ledger: op_id {op_id} is not metered"))
                    }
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
        return Ok(LedgerSummary::default());
    }
    fold_entries(&load(&lp)?.0)
}

/// Run one operation under the ledger's blocking `flock`, so workers sharing a cap take turns.
fn with_locked_ledger<T, F>(ledger_dir: &Path, op: F) -> Result<T, String>
where
    F: FnOnce(&mut Log, &LedgerSummary) -> Result<T, String>,
{
    fs::create_dir_all(ledger_dir).map_err(|e| format!("mkdir ledger_dir failed: {e}"))?;
    let lock_f = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(ledger_lock_path(ledger_dir))
        .map_err(|e| format!("open ledger.lock failed: {e}"))?;
    {
        use std::os::unix::io::AsRawFd;
        if unsafe { libc::flock(lock_f.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(format!("flock ledger failed: {}", std::io::Error::last_os_error()));
        }
    }
    let lp = ledger_log_path(ledger_dir);
    let (entries, last) = if lp.exists() { load(&lp)? } else { (Vec::new(), None) };
    let summary = fold_entries(&entries)?;
    let mut log = Log::attach(&lp, &LAYOUT, last)?;
    let result = op(&mut log, &summary);
    drop(lock_f);
    result
}

/// Refuse a stale copy of a thread: one that lacks an intent the ledger has already reserved for
/// it (`I-10`). An unresolved reservation stays held against the cap, but blocks nothing else.
pub fn validate_lineage_authority(
    summary: &LedgerSummary,
    lineage: &str,
    present_intents: &std::collections::HashSet<String>,
) -> Result<(), String> {
    let prefix = format!("{lineage}|");
    for rec in summary.ops.values() {
        let Some(intent) = rec.thread_ref.strip_prefix(&prefix) else { continue };
        if !present_intents.contains(intent) {
            return Err(format!(
                "stale_or_detached_thread: ledger op {} belongs to this thread but its intent is absent from this copy; reconcile or use a fresh budget domain",
                rec.op_id
            ));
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
    with_locked_ledger(ledger_dir, |log, summary| {
        if let Some((lineage, present_intents)) = lineage_authority {
            validate_lineage_authority(summary, lineage, present_intents)?;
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
        append(log, &entry)?;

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
    if *billing == BillingOutcome::NotMetered {
        return Err(format!("op_id {op_id} is not metered and has no place in a ledger"));
    }
    with_locked_ledger(ledger_dir, |log, summary| {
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
            append(log, &entry)?;
            return Ok(SettleResult::AccountingBreach);
        }

        if rec.state == OpLedgerState::UnsettledLiability && rec.billing.as_ref() == Some(billing) {
            return Ok(SettleResult::MarkedUnsettledUnknown);
        }
        let entry = LedgerEntry::Settle {
            op_id: op_id.to_string(),
            billing: billing.clone(),
        };
        append(log, &entry)?;

        match billing {
            BillingOutcome::Unknown { .. } | BillingOutcome::NotMetered => {
                Ok(SettleResult::MarkedUnsettledUnknown)
            }
            BillingOutcome::VerifiedZero { .. } | BillingOutcome::Settled { .. } => {
                Ok(SettleResult::SettledNow)
            }
        }
    })
}

/// Transition an in-flight reservation to explicit `UnsettledLiability` (retains full reservation).
pub fn mark_unsettled(ledger_dir: &Path, op_id: &str, reason: &str) -> Result<(), String> {
    with_locked_ledger(ledger_dir, |log, summary| {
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
        append(log, &entry)?;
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
    with_locked_ledger(ledger_dir, |log, summary| {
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
        append(log, &entry)?;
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
    // Every earlier entry must be sound before anything is removed.
    let raw = fs::read(&lp).map_err(|e| format!("read ledger.hlog failed: {e}"))?;
    fold_entries(&decode(&frame::parse(&LAYOUT, &raw).0)?)?;
    frame::repair_torn_tail(&lp, &LAYOUT).map_err(|e| format!("ledger: {e}"))
}
