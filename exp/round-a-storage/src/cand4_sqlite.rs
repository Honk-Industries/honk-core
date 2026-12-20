//! Candidate 4 (ADR-0007): Per-thread single-writer non-WAL SQLite
//! (`journal_mode=DELETE`, `BEGIN IMMEDIATE`, `synchronous=EXTRA`, `fullfsync=ON`)
//! + external content-addressed blobs + `flock` logical single-writer ownership
//! + hot-journal-safe read-only inspection separated from explicit recovery.

use crate::durability::{
    durable_sync_dir, durable_sync_file, publish_blob, sha256_hex, trigger_sigkill,
    verify_blob_readonly, ExclusiveThreadLock, FaultPoint, SyncMode,
};
use crate::model::{
    classify_unresolved_intents, CommitResult, EventInput, EventKind, InspectOutcome, LogicalEvent,
    RecoveryOutcome,
};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

fn db_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("thread.sqlite")
}

fn journal_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("thread.sqlite-journal")
}

fn lock_path(thread_dir: &Path) -> PathBuf {
    thread_dir.join("writer.lock")
}

/// Verified runtime SQLite configuration read back from PRAGMAs (B1).
#[derive(Debug, Clone)]
pub struct SqliteRuntimeMeta {
    pub sqlite_version: String,
    pub journal_mode: String,
    pub synchronous: i64,
    pub fullfsync: i64,
    pub compile_options: Vec<String>,
}

fn configure_writer_connection(conn: &Connection) -> Result<SqliteRuntimeMeta, String> {
    conn.execute_batch(
        "PRAGMA journal_mode = DELETE;
         PRAGMA synchronous = EXTRA;
         PRAGMA fullfsync = ON;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 0;",
    )
    .map_err(|e| format!("sqlite pragma config failed: {e}"))?;

    let jm: String = conn
        .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !jm.eq_ignore_ascii_case("delete") {
        return Err(format!("expected journal_mode=delete, got {jm:?}"));
    }
    let sync_val: i64 = conn
        .query_row("PRAGMA synchronous;", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if sync_val != 3 {
        // 0=OFF, 1=NORMAL, 2=FULL, 3=EXTRA
        return Err(format!("expected synchronous=EXTRA(3), got {sync_val}"));
    }
    let ff_val: i64 = conn
        .query_row("PRAGMA fullfsync;", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if ff_val != 1 {
        return Err(format!("expected fullfsync=ON(1), got {ff_val}"));
    }
    let mut stmt = conn
        .prepare("PRAGMA compile_options;")
        .map_err(|e| e.to_string())?;
    let opts: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();

    Ok(SqliteRuntimeMeta {
        sqlite_version: rusqlite::version().to_string(),
        journal_mode: jm,
        synchronous: sync_val,
        fullfsync: ff_val,
        compile_options: opts,
    })
}

fn ensure_schema(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("BEGIN IMMEDIATE schema failed: {e}"))?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS events (
            seq INTEGER PRIMARY KEY,
            op_id TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL,
            intent_id TEXT,
            payload_inline BLOB NOT NULL,
            payload_inline_sha256 TEXT NOT NULL,
            blob_sha256 TEXT,
            blob_len INTEGER
        );",
    )
    .map_err(|e| format!("create schema failed: {e}"))?;
    tx.commit()
        .map_err(|e| format!("commit schema failed: {e}"))?;
    Ok(())
}

pub struct Cand4Writer {
    thread_dir: PathBuf,
    sync_mode: SyncMode,
    _lock: ExclusiveThreadLock,
    conn: Connection,
    pub meta: SqliteRuntimeMeta,
}

impl Cand4Writer {
    /// Open or create a Candidate 4 thread for exclusive writing.
    /// Fails closed if another writer holds the lock or if an unrecovered hot journal exists.
    pub fn open(thread_dir: &Path, sync_mode: SyncMode) -> Result<Self, String> {
        fs::create_dir_all(thread_dir).map_err(|e| format!("mkdir failed: {e}"))?;
        let lock = ExclusiveThreadLock::try_acquire(&lock_path(thread_dir))
            .map_err(|e| format!("flock error: {e}"))?
            .ok_or_else(|| "writer_locked: exclusive flock held by another writer".to_string())?;

        // Refuse silent hot-journal recovery on ordinary open (B2: separate explicit recovery!)
        if journal_path(thread_dir).exists() {
            return Err(
                "refusing to open Cand 4 DB with unrecovered hot rollback journal; run explicit recover_writer"
                    .to_string(),
            );
        }

        let dp = db_path(thread_dir);
        let existed = dp.exists();
        let mut conn = Connection::open_with_flags(
            &dp,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(|e| format!("open sqlite failed: {e}"))?;
        let meta = configure_writer_connection(&conn)?;
        ensure_schema(&mut conn)?;
        if !existed {
            durable_sync_dir(thread_dir, sync_mode)
                .map_err(|e| format!("sync new sqlite dir failed: {e}"))?;
        }
        Ok(Self {
            thread_dir: thread_dir.to_path_buf(),
            sync_mode,
            _lock: lock,
            conn,
            meta,
        })
    }

    pub fn append(
        &mut self,
        input: &EventInput,
        fault: FaultPoint,
    ) -> Result<CommitResult, String> {
        let mut app_bytes_written: u64 = 0;
        let (blob_sha, blob_len) = if let Some(ref blob_bytes) = input.external_blob {
            let (sha, len, written) =
                publish_blob(&self.thread_dir, blob_bytes, self.sync_mode, fault)
                    .map_err(|e| format!("blob publish failed: {e}"))?;
            app_bytes_written += written;
            (Some(sha), Some(len))
        } else {
            (None, None)
        };

        let inline_sha = sha256_hex(&input.payload_inline);

        if fault == FaultPoint::Cand4MidTxnHotJournal {
            // Force SQLite to spill real dirty pages into `thread.sqlite-journal` inside an
            // uncommitted BEGIN IMMEDIATE transaction, then self-kill via real SIGKILL!
            self.conn
                .execute_batch("PRAGMA cache_size = 1;")
                .map_err(|e| e.to_string())?;
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| format!("BEGIN IMMEDIATE failed: {e}"))?;
            let next_seq: i64 = tx
                .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM events;", [], |r| {
                    r.get(0)
                })
                .map_err(|e| e.to_string())?;
            // Write enough bytes (>32 KiB) to exceed 1-page cache and flush real rollback journal
            let big_payload = vec![b'J'; 48 * 1024];
            let big_sha = sha256_hex(&big_payload);
            tx.execute(
                "INSERT INTO events (seq, op_id, kind, intent_id, payload_inline, payload_inline_sha256, blob_sha256, blob_len)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8);",
                params![
                    next_seq,
                    &input.op_id,
                    input.kind.as_str(),
                    &input.intent_id,
                    &big_payload,
                    &big_sha,
                    &blob_sha,
                    blob_len.map(|v| v as i64),
                ],
            )
            .map_err(|e| format!("hot-journal insert failed: {e}"))?;
            // Also touch an earlier row so the rollback journal is guaranteed to contain original pages
            if next_seq > 1 {
                tx.execute(
                    "UPDATE events SET op_id = op_id || '_dirty' WHERE seq = 1;",
                    [],
                )
                .map_err(|e| e.to_string())?;
            }
            if !journal_path(&self.thread_dir).exists() {
                return Err(
                    "hot-journal fault injection failed to materialize -journal file".to_string(),
                );
            }
            trigger_sigkill();
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("BEGIN IMMEDIATE failed: {e}"))?;
        let next_seq: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM events;", [], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO events (seq, op_id, kind, intent_id, payload_inline, payload_inline_sha256, blob_sha256, blob_len)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8);",
            params![
                next_seq,
                &input.op_id,
                input.kind.as_str(),
                &input.intent_id,
                &input.payload_inline,
                &inline_sha,
                &blob_sha,
                blob_len.map(|v| v as i64),
            ],
        )
        .map_err(|e| format!("sqlite insert failed: {e}"))?;
        tx.commit()
            .map_err(|e| format!("sqlite commit failed: {e}"))?;

        if fault == FaultPoint::AfterCommitBeforeAck {
            trigger_sigkill();
        }

        // Note: SQLite page/journal bytes written internally are measured via OS dir storage delta;
        // `app_bytes_written` here records inline row bytes + external blob bytes actually written (no double count).
        let logical_payload_bytes = (input.payload_inline.len() as u64) + blob_len.unwrap_or(0);
        app_bytes_written += input.payload_inline.len() as u64;

        Ok(CommitResult {
            seq: next_seq as u64,
            app_bytes_written,
            logical_payload_bytes,
            blob_sha256: blob_sha,
        })
    }
}

fn query_and_verify_events(thread_dir: &Path, conn: &Connection) -> InspectOutcome {
    // Check SQLite B-tree/page integrity explicitly (catches interior page corruption!)
    match conn.query_row("PRAGMA integrity_check;", [], |r| r.get::<_, String>(0)) {
        Ok(res) if res.eq_ignore_ascii_case("ok") => {}
        Ok(res) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("sqlite integrity_check failed: {res}"),
            };
        }
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("sqlite integrity_check error: {e}"),
            };
        }
    }

    let mut stmt = match conn.prepare(
        "SELECT seq, op_id, kind, intent_id, payload_inline, payload_inline_sha256, blob_sha256, blob_len
         FROM events ORDER BY seq ASC;",
    ) {
        Ok(s) => s,
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("prepare events select failed: {e}"),
            };
        }
    };

    let rows = match stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Vec<u8>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<i64>>(7)?,
        ))
    }) {
        Ok(it) => it,
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("query events failed: {e}"),
            };
        }
    };

    let mut events = Vec::new();
    let mut expected_seq: u64 = 1;
    for row in rows {
        let (seq_i, op_id, kind_s, intent_id, payload_inline, stored_sha, blob_sha, blob_len_i) =
            match row {
                Ok(v) => v,
                Err(e) => {
                    return InspectOutcome::RefusedCorruption {
                        detail: format!("row decode failed: {e}"),
                    };
                }
            };
        if seq_i <= 0 || seq_i as u64 != expected_seq {
            return InspectOutcome::RefusedCorruption {
                detail: format!("seq discontinuity: expected {expected_seq}, got {seq_i}"),
            };
        }
        let kind = match EventKind::parse(&kind_s) {
            Ok(k) => k,
            Err(e) => return InspectOutcome::RefusedCorruption { detail: e },
        };
        let actual_inline_sha = sha256_hex(&payload_inline);
        if actual_inline_sha != stored_sha {
            return InspectOutcome::RefusedCorruption {
                detail: format!("inline payload SHA mismatch at seq {seq_i}"),
            };
        }
        let blob_len = match (blob_sha.as_ref(), blob_len_i) {
            (Some(sha), Some(len)) if len >= 0 => {
                if let Err(detail) = verify_blob_readonly(thread_dir, sha, len as u64) {
                    return InspectOutcome::RefusedDanglingBlob {
                        seq: seq_i as u64,
                        sha256: sha.clone(),
                        detail,
                    };
                }
                Some(len as u64)
            }
            (None, None) => None,
            _ => {
                return InspectOutcome::RefusedCorruption {
                    detail: format!("inconsistent blob metadata at seq {seq_i}"),
                };
            }
        };
        events.push(LogicalEvent {
            seq: seq_i as u64,
            op_id,
            kind,
            intent_id,
            payload_inline_sha256: actual_inline_sha,
            payload_inline_len: payload_inline.len() as u64,
            blob_sha256: blob_sha,
            blob_len,
        });
        expected_seq += 1;
    }

    let unresolved = classify_unresolved_intents(&events);
    InspectOutcome::Clean {
        events,
        unresolved_intents: unresolved,
    }
}

/// Strictly side-effect-free LIVE inspection (B2):
/// - Refuses immediately if a hot rollback journal (`thread.sqlite-journal`) exists (never mutates protected source!).
/// - Uses genuine `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` (NEVER `immutable=1` on live changing DBs!).
pub fn inspect_readonly(thread_dir: &Path) -> InspectOutcome {
    if journal_path(thread_dir).exists() {
        return InspectOutcome::RefusedHotJournal {
            detail: "hot rollback journal present; refusing read-only live inspection to avoid mutating protected target".to_string(),
        };
    }
    let dp = db_path(thread_dir);
    let conn = match Connection::open_with_flags(&dp, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(c) => c,
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("open readonly sqlite failed: {e}"),
            };
        }
    };
    if let Err(e) = conn.execute_batch("PRAGMA query_only = ON;") {
        return InspectOutcome::RefusedCorruption {
            detail: format!("PRAGMA query_only failed: {e}"),
        };
    }
    query_and_verify_events(thread_dir, &conn)
}

/// Frozen-snapshot inspection explicitly permitted to use `mode=ro&immutable=1` ONLY
/// on demonstrably quiesced/frozen backup copies (B2).
pub fn inspect_frozen_snapshot(snapshot_dir: &Path) -> InspectOutcome {
    if journal_path(snapshot_dir).exists() {
        return InspectOutcome::RefusedHotJournal {
            detail: "snapshot contains unexpected rollback journal".to_string(),
        };
    }
    let dp = db_path(snapshot_dir);
    let uri = format!("file:{}?mode=ro&immutable=1", dp.to_string_lossy());
    let conn = match Connection::open_with_flags(
        &uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(c) => c,
        Err(e) => {
            return InspectOutcome::RefusedCorruption {
                detail: format!("open frozen snapshot sqlite failed: {e}"),
            };
        }
    };
    query_and_verify_events(snapshot_dir, &conn)
}

/// Separate explicit writer recovery (B2): acquires exclusive flock, allows SQLite rollback-journal
/// recovery on read-write open, runs `PRAGMA integrity_check` + blob digest verification, and
/// refuses interior corruption or dangling blobs.
pub fn recover_writer(thread_dir: &Path, sync_mode: SyncMode) -> Result<RecoveryOutcome, String> {
    let _lock = ExclusiveThreadLock::try_acquire(&lock_path(thread_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| {
            "writer_locked: cannot recover while another writer holds flock".to_string()
        })?;

    let had_journal = journal_path(thread_dir).exists();
    let dp = db_path(thread_dir);
    let conn = Connection::open_with_flags(&dp, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| format!("open sqlite for recovery failed: {e}"))?;
    let _ = configure_writer_connection(&conn)?;

    // Touching the DB inside a read/integrity check triggers SQLite's rollback-journal playback
    // and removes the hot journal cleanly.
    let outcome = query_and_verify_events(thread_dir, &conn);
    drop(conn);
    if had_journal {
        durable_sync_dir(thread_dir, sync_mode)
            .map_err(|e| format!("post-rollback dir sync failed: {e}"))?;
    }

    match outcome {
        InspectOutcome::Clean {
            events,
            unresolved_intents,
        } => {
            if had_journal {
                Ok(RecoveryOutcome::RolledBackHotJournal {
                    events,
                    unresolved_intents,
                })
            } else {
                Ok(RecoveryOutcome::Clean {
                    events,
                    unresolved_intents,
                })
            }
        }
        InspectOutcome::RefusedDanglingBlob { detail, .. } => {
            Ok(RecoveryOutcome::RefusedDanglingBlob { detail })
        }
        InspectOutcome::RefusedCorruption { detail }
        | InspectOutcome::RefusedHotJournal { detail }
        | InspectOutcome::RefusedTruncatedTail { detail, .. } => {
            Ok(RecoveryOutcome::RefusedInteriorCorruption { detail })
        }
    }
}

/// Quiesced consistent backup copying ONLY authoritative artifacts (`thread.sqlite` + `blobs/`),
/// refusing to copy active unquiesced or hot-journal DBs (ADR-0007 #3, B2).
pub fn backup_quiesced(src_dir: &Path, dst_dir: &Path, sync_mode: SyncMode) -> Result<(), String> {
    let _lock = ExclusiveThreadLock::try_acquire(&lock_path(src_dir))
        .map_err(|e| format!("flock error: {e}"))?
        .ok_or_else(|| "writer_locked: refuse backup of active unquiesced thread".to_string())?;

    match inspect_readonly(src_dir) {
        InspectOutcome::Clean { .. } => {}
        other => return Err(format!("refusing backup of non-clean source: {other:?}")),
    }

    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    let dst_db = db_path(dst_dir);
    fs::copy(db_path(src_dir), &dst_db).map_err(|e| e.to_string())?;
    let f = File::open(&dst_db).map_err(|e| e.to_string())?;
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
