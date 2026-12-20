mod cand1_log;
mod cand4_sqlite;
mod durability;
mod model;

use durability::{
    durable_sync_dir, measure_dir_storage_bytes, sample_rusage_self, snapshot_dir_tree,
    DirSyncOutcome, FaultPoint, SyncMode,
};
use model::{EventInput, EventKind, InspectOutcome, LogicalEvent, RecoveryOutcome};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: honk-round-a-storage [--run-all --work-dir <dir> --out-json <path> | --no-store | --child-append ... | --child-hold-lock ...]");
        std::process::exit(2);
    }
    match args[1].as_str() {
        "--no-store" => {
            // Stateless control: performs zero storage initialization or I/O.
            println!("NO_STORE_OK");
        }
        "--child-append" => {
            if let Err(e) = run_child_append(&args[2..]) {
                eprintln!("CHILD_APPEND_ERR: {e}");
                std::process::exit(1);
            }
        }
        "--child-hold-lock" => {
            if let Err(e) = run_child_hold_lock(&args[2..]) {
                eprintln!("CHILD_LOCK_ERR: {e}");
                std::process::exit(1);
            }
        }
        "--bench-workload" => {
            if let Err(e) = run_child_bench_workload(&args[2..]) {
                eprintln!("BENCH_WORKLOAD_ERR: {e}");
                std::process::exit(1);
            }
        }
        "--run-all" => {
            let mut work_dir = PathBuf::from("/tmp/honk-round-a-work");
            let mut out_json = PathBuf::from("round_a_results.json");
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--work-dir" if i + 1 < args.len() => {
                        work_dir = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    "--out-json" if i + 1 < args.len() => {
                        out_json = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    other => {
                        eprintln!("Unknown argument: {other}");
                        std::process::exit(2);
                    }
                }
            }
            if let Err(e) = run_all(&work_dir, &out_json) {
                eprintln!("RUN_ALL_FAILED: {e}");
                std::process::exit(1);
            }
        }
        other => {
            eprintln!("Unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}

fn deterministic_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut x = seed ^ 0x9e37_79b9_7f4a_7c15;
    for _ in 0..len {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        out.push(((x >> 33) as u8) % 94 + 33); // printable ASCII bytes
    }
    out
}

fn run_child_append(args: &[String]) -> Result<(), String> {
    if args.len() != 8 {
        return Err("expected 8 args for --child-append".to_string());
    }
    let cand = args[0].as_str();
    let dir = Path::new(&args[1]);
    let op_id = args[2].clone();
    let kind = EventKind::parse(&args[3])?;
    let intent_id = if args[4] == "-" {
        None
    } else {
        Some(args[4].clone())
    };
    let inline_len: usize = args[5].parse().map_err(|_| "bad inline_len")?;
    let blob_len: usize = args[6].parse().map_err(|_| "bad blob_len")?;
    let fault = FaultPoint::from_str(&args[7]).ok_or_else(|| format!("bad fault: {}", args[7]))?;

    let seed = op_id
        .bytes()
        .fold(1u64, |acc, b| acc.wrapping_mul(131).wrapping_add(b as u64));
    let input = EventInput {
        op_id,
        kind,
        intent_id,
        payload_inline: deterministic_bytes(seed, inline_len),
        external_blob: if blob_len > 0 {
            Some(deterministic_bytes(seed ^ 0x55aa, blob_len))
        } else {
            None
        },
    };

    match cand {
        "cand1" => {
            let mut w = cand1_log::Cand1Writer::open(dir, SyncMode::StrictBarrier)?;
            let res = w.append(&input, fault)?;
            println!("ACK seq={}", res.seq);
        }
        "cand4" => {
            let mut w = cand4_sqlite::Cand4Writer::open(dir, SyncMode::StrictBarrier)?;
            let res = w.append(&input, fault)?;
            println!("ACK seq={}", res.seq);
        }
        other => return Err(format!("unknown candidate: {other}")),
    }
    Ok(())
}

fn run_child_hold_lock(args: &[String]) -> Result<(), String> {
    if args.len() != 3 {
        return Err("expected 3 args for --child-hold-lock".to_string());
    }
    let cand = args[0].as_str();
    let dir = Path::new(&args[1]);
    let hold_ms: u64 = args[2].parse().map_err(|_| "bad hold_ms")?;
    match cand {
        "cand1" => {
            let _w = cand1_log::Cand1Writer::open(dir, SyncMode::StrictBarrier)?;
            println!("LOCKED");
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_millis(hold_ms));
        }
        "cand4" => {
            let _w = cand4_sqlite::Cand4Writer::open(dir, SyncMode::StrictBarrier)?;
            println!("LOCKED");
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_millis(hold_ms));
        }
        other => return Err(format!("unknown candidate: {other}")),
    }
    Ok(())
}

fn spawn_child_append(
    exe: &Path,
    cand: &str,
    dir: &Path,
    op_id: &str,
    kind: EventKind,
    intent: Option<&str>,
    inline_len: usize,
    blob_len: usize,
    fault: &str,
) -> Result<(bool, bool, String), String> {
    let out = Command::new(exe)
        .args([
            "--child-append",
            cand,
            &dir.to_string_lossy(),
            op_id,
            kind.as_str(),
            intent.unwrap_or("-"),
            &inline_len.to_string(),
            &blob_len.to_string(),
            fault,
        ])
        .output()
        .map_err(|e| format!("spawn child failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let acked = out.status.success() && stdout.contains("ACK seq=");
    #[cfg(unix)]
    let killed_sigkill = {
        use std::os::unix::process::ExitStatusExt;
        out.status.signal() == Some(libc::SIGKILL)
    };
    #[cfg(not(unix))]
    let killed_sigkill = false;
    Ok((acked, killed_sigkill, format!("{stdout}{stderr}")))
}

struct CheckResult {
    name: &'static str,
    passed: bool,
    detail: String,
}

fn build_parity_workload() -> Vec<EventInput> {
    vec![
        EventInput {
            op_id: "op-001".to_string(),
            kind: EventKind::UserTurn,
            intent_id: None,
            payload_inline: deterministic_bytes(101, 512),
            external_blob: None,
        },
        EventInput {
            op_id: "op-002".to_string(),
            kind: EventKind::AssistantTurn,
            intent_id: None,
            payload_inline: deterministic_bytes(102, 256),
            external_blob: Some(deterministic_bytes(202, 16 * 1024)),
        },
        EventInput {
            op_id: "op-003".to_string(),
            kind: EventKind::Intent,
            intent_id: Some("intent-settled-1".to_string()),
            payload_inline: deterministic_bytes(103, 128),
            external_blob: None,
        },
        EventInput {
            op_id: "op-004".to_string(),
            kind: EventKind::Receipt,
            intent_id: Some("intent-settled-1".to_string()),
            payload_inline: deterministic_bytes(104, 128),
            external_blob: Some(deterministic_bytes(204, 8 * 1024)),
        },
        EventInput {
            op_id: "op-005".to_string(),
            kind: EventKind::Intent,
            intent_id: Some("intent-unsettled-1".to_string()),
            payload_inline: deterministic_bytes(105, 192),
            external_blob: Some(deterministic_bytes(205, 4 * 1024)),
        },
    ]
}

fn check_b1_cross_candidate_parity(work: &Path) -> CheckResult {
    let d1 = work.join("oracle_b1_cand1");
    let d4 = work.join("oracle_b1_cand4");
    let _ = fs::remove_dir_all(&d1);
    let _ = fs::remove_dir_all(&d4);
    let workload = build_parity_workload();

    let res = (|| -> Result<String, String> {
        {
            let mut w1 = cand1_log::Cand1Writer::open(&d1, SyncMode::StrictBarrier)?;
            let mut w4 = cand4_sqlite::Cand4Writer::open(&d4, SyncMode::StrictBarrier)?;
            for ev in &workload {
                let c1 = w1.append(ev, FaultPoint::None)?;
                let c4 = w4.append(ev, FaultPoint::None)?;
                if c1.seq != c4.seq || c1.blob_sha256 != c4.blob_sha256 {
                    return Err(format!("commit mismatch: c1={c1:?} c4={c4:?}"));
                }
            }
        }
        let o1 = cand1_log::inspect_readonly(&d1);
        let o4 = cand4_sqlite::inspect_readonly(&d4);
        match (o1, o4) {
            (
                InspectOutcome::Clean {
                    events: e1,
                    unresolved_intents: u1,
                },
                InspectOutcome::Clean {
                    events: e4,
                    unresolved_intents: u4,
                },
            ) => {
                if e1 != e4 {
                    return Err(
                        "logical event vectors diverged between Cand 1 and Cand 4".to_string()
                    );
                }
                if u1 != u4 || u1 != vec!["intent-unsettled-1".to_string()] {
                    return Err(format!("unresolved intents mismatch: u1={u1:?} u4={u4:?}"));
                }
                Ok(format!(
                    "{} events + {} external blobs + unresolved={:?} identical across Cand 1 & Cand 4",
                    e1.len(),
                    e1.iter().filter(|e| e.blob_sha256.is_some()).count(),
                    u1
                ))
            }
            (a, b) => Err(format!(
                "non-clean inspect outcomes: cand1={a:?}, cand4={b:?}"
            )),
        }
    })();

    match res {
        Ok(d) => CheckResult {
            name: "b1_cross_candidate_parity",
            passed: true,
            detail: d,
        },
        Err(e) => CheckResult {
            name: "b1_cross_candidate_parity",
            passed: false,
            detail: e,
        },
    }
}

fn check_b2_sigkill_matrix(exe: &Path, work: &Path) -> CheckResult {
    let faults = [
        ("before_blob_sync", false),
        ("after_blob_sync_before_rename", false),
        ("after_blob_rename_before_dir_sync", false),
        ("after_blob_published_before_commit", false),
        ("after_commit_before_ack", true),
    ];
    let mut verified_cases = 0usize;
    for cand in ["cand1", "cand4"] {
        for (fault_name, may_have_committed) in faults {
            let dir = work.join(format!("oracle_sigkill_{cand}_{fault_name}"));
            let _ = fs::remove_dir_all(&dir);
            // Seed 2 acknowledged baseline events first (1 user turn + 1 unsettled intent)
            let seed_res = (|| -> Result<Vec<LogicalEvent>, String> {
                let (a1, _, o1) = spawn_child_append(
                    exe,
                    cand,
                    &dir,
                    "seed-1",
                    EventKind::UserTurn,
                    None,
                    256,
                    4096,
                    "none",
                )?;
                let (a2, _, o2) = spawn_child_append(
                    exe,
                    cand,
                    &dir,
                    "seed-2",
                    EventKind::Intent,
                    Some("intent-live-1"),
                    128,
                    0,
                    "none",
                )?;
                if !a1 || !a2 {
                    return Err(format!("seed failed: {o1} | {o2}"));
                }
                let base_inspect = if cand == "cand1" {
                    cand1_log::inspect_readonly(&dir)
                } else {
                    cand4_sqlite::inspect_readonly(&dir)
                };
                match base_inspect {
                    InspectOutcome::Clean { events, .. } => Ok(events),
                    other => Err(format!("seed not clean: {other:?}")),
                }
            })();
            let base_events = match seed_res {
                Ok(v) => v,
                Err(e) => {
                    return CheckResult {
                        name: "b2_sigkill_blob_and_commit_matrix",
                        passed: false,
                        detail: format!("{cand}/{fault_name}: {e}"),
                    };
                }
            };

            // Now spawn child killed via real SIGKILL at fault_name
            let (acked, killed, raw_out) = match spawn_child_append(
                exe,
                cand,
                &dir,
                "crash-op-3",
                EventKind::Receipt,
                Some("intent-live-1"),
                128,
                8192,
                fault_name,
            ) {
                Ok(v) => v,
                Err(e) => {
                    return CheckResult {
                        name: "b2_sigkill_blob_and_commit_matrix",
                        passed: false,
                        detail: format!("{cand}/{fault_name} spawn error: {e}"),
                    };
                }
            };
            if acked || !killed {
                return CheckResult {
                    name: "b2_sigkill_blob_and_commit_matrix",
                    passed: false,
                    detail: format!(
                        "{cand}/{fault_name}: expected real SIGKILL without ACK (acked={acked}, killed={killed}, out={raw_out})"
                    ),
                };
            }

            // Inspect post-SIGKILL strictly read-only AND verify zero mutation!
            let snap_before = snapshot_dir_tree(&dir).unwrap_or_default();
            let post_inspect = if cand == "cand1" {
                cand1_log::inspect_readonly(&dir)
            } else {
                cand4_sqlite::inspect_readonly(&dir)
            };
            let snap_after = snapshot_dir_tree(&dir).unwrap_or_default();
            if snap_before != snap_after {
                return CheckResult {
                    name: "b2_sigkill_blob_and_commit_matrix",
                    passed: false,
                    detail: format!("{cand}/{fault_name}: inspect_readonly mutated directory!"),
                };
            }

            match post_inspect {
                InspectOutcome::Clean {
                    events,
                    unresolved_intents,
                } => {
                    if !events.starts_with(&base_events) {
                        return CheckResult {
                            name: "b2_sigkill_blob_and_commit_matrix",
                            passed: false,
                            detail: format!("{cand}/{fault_name}: acknowledged prefix lost!"),
                        };
                    }
                    if may_have_committed {
                        if events.len() != 3 || !unresolved_intents.is_empty() {
                            return CheckResult {
                                name: "b2_sigkill_blob_and_commit_matrix",
                                passed: false,
                                detail: format!(
                                    "{cand}/{fault_name}: expected committed event 3 surviving SIGKILL before ACK, got len={}",
                                    events.len()
                                ),
                            };
                        }
                    } else if events.len() != 2 || unresolved_intents != vec!["intent-live-1"] {
                        return CheckResult {
                            name: "b2_sigkill_blob_and_commit_matrix",
                            passed: false,
                            detail: format!(
                                "{cand}/{fault_name}: pre-commit SIGKILL leaked partial event or dropped unsettled intent (len={}, unresolved={unresolved_intents:?})",
                                events.len()
                            ),
                        };
                    }
                }
                other => {
                    return CheckResult {
                        name: "b2_sigkill_blob_and_commit_matrix",
                        passed: false,
                        detail: format!(
                            "{cand}/{fault_name}: unexpected inspect outcome {other:?}"
                        ),
                    };
                }
            }
            verified_cases += 1;
        }
    }
    CheckResult {
        name: "b2_sigkill_blob_and_commit_matrix",
        passed: true,
        detail: format!(
            "{verified_cases}/10 real-SIGKILL post-barrier cases verified across Cand 1 & Cand 4"
        ),
    }
}

fn check_b2_cand1_partial_writes(exe: &Path, work: &Path) -> CheckResult {
    let cases = [
        "cand1_partial_header",
        "cand1_partial_payload",
        "cand1_partial_trailer",
    ];
    for fault in cases {
        let dir = work.join(format!("oracle_partial_{fault}"));
        let _ = fs::remove_dir_all(&dir);
        let _ = spawn_child_append(
            exe,
            "cand1",
            &dir,
            "p-1",
            EventKind::UserTurn,
            None,
            256,
            0,
            "none",
        );
        let _ = spawn_child_append(
            exe,
            "cand1",
            &dir,
            "p-2",
            EventKind::Intent,
            Some("i-1"),
            256,
            4096,
            "none",
        );
        let (acked, killed, _) = match spawn_child_append(
            exe,
            "cand1",
            &dir,
            "p-3",
            EventKind::AssistantTurn,
            None,
            512,
            0,
            fault,
        ) {
            Ok(v) => v,
            Err(e) => {
                return CheckResult {
                    name: "b2_cand1_partial_frame_writes",
                    passed: false,
                    detail: format!("{fault} spawn failed: {e}"),
                };
            }
        };
        if acked || !killed {
            return CheckResult {
                name: "b2_cand1_partial_frame_writes",
                passed: false,
                detail: format!("{fault}: expected SIGKILL without ACK"),
            };
        }

        // 1. Live inspect MUST refuse TruncatedTail with ZERO mutation
        let snap0 = snapshot_dir_tree(&dir).unwrap_or_default();
        let insp = cand1_log::inspect_readonly(&dir);
        let snap1 = snapshot_dir_tree(&dir).unwrap_or_default();
        if snap0 != snap1 {
            return CheckResult {
                name: "b2_cand1_partial_frame_writes",
                passed: false,
                detail: format!("{fault}: inspect_readonly mutated truncated log!"),
            };
        }
        match insp {
            InspectOutcome::RefusedTruncatedTail {
                valid_prefix_count: 2,
                ..
            } => {}
            other => {
                return CheckResult {
                    name: "b2_cand1_partial_frame_writes",
                    passed: false,
                    detail: format!(
                        "{fault}: expected RefusedTruncatedTail(valid=2), got {other:?}"
                    ),
                };
            }
        }

        // 2. Ordinary writer open MUST refuse silent repair
        if cand1_log::Cand1Writer::open(&dir, SyncMode::StrictBarrier).is_ok() {
            return CheckResult {
                name: "b2_cand1_partial_frame_writes",
                passed: false,
                detail: format!("{fault}: Cand1Writer::open silently accepted truncated tail!"),
            };
        }

        // 3. Explicit recover_writer repairs ONLY trailing incomplete frame, preserving seq 1..2 + unresolved i-1
        match cand1_log::recover_writer(&dir, SyncMode::StrictBarrier) {
            Ok(RecoveryOutcome::RepairedTrailingTruncate {
                events,
                unresolved_intents,
                truncated_bytes,
            }) if events.len() == 2 && unresolved_intents == vec!["i-1"] && truncated_bytes > 0 => {
            }
            other => {
                return CheckResult {
                    name: "b2_cand1_partial_frame_writes",
                    passed: false,
                    detail: format!("{fault}: unexpected recovery outcome {other:?}"),
                };
            }
        }
    }
    CheckResult {
        name: "b2_cand1_partial_frame_writes",
        passed: true,
        detail: "all 3 deterministic partial-write cuts (header, payload, trailer) refused on inspect (0 mutation), refused on open, and cleanly repaired by explicit recover_writer".to_string(),
    }
}

fn check_b2_cand4_hot_journal(exe: &Path, work: &Path) -> CheckResult {
    let dir = work.join("oracle_cand4_hot_journal");
    let _ = fs::remove_dir_all(&dir);
    let _ = spawn_child_append(
        exe,
        "cand4",
        &dir,
        "hj-1",
        EventKind::UserTurn,
        None,
        256,
        4096,
        "none",
    );
    let _ = spawn_child_append(
        exe,
        "cand4",
        &dir,
        "hj-2",
        EventKind::Intent,
        Some("i-hj"),
        256,
        0,
        "none",
    );

    let (acked, killed, raw) = match spawn_child_append(
        exe,
        "cand4",
        &dir,
        "hj-3",
        EventKind::AssistantTurn,
        None,
        512,
        0,
        "cand4_mid_txn_hot_journal",
    ) {
        Ok(v) => v,
        Err(e) => {
            return CheckResult {
                name: "b2_cand4_real_hot_journal_sigkill",
                passed: false,
                detail: format!("spawn failed: {e}"),
            };
        }
    };
    if acked || !killed {
        return CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: format!(
                "expected real SIGKILL mid-transaction (acked={acked}, killed={killed}, out={raw})"
            ),
        };
    }
    let jpath = dir.join("thread.sqlite-journal");
    if !jpath.exists() {
        return CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: "thread.sqlite-journal did not materialize on disk after mid-txn SIGKILL"
                .to_string(),
        };
    }

    // 1. Live inspect MUST refuse hot journal with byte-for-byte immutability
    let snap0 = snapshot_dir_tree(&dir).unwrap_or_default();
    let insp = cand4_sqlite::inspect_readonly(&dir);
    let snap1 = snapshot_dir_tree(&dir).unwrap_or_default();
    if snap0 != snap1 {
        return CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: "inspect_readonly mutated protected DB or hot journal!".to_string(),
        };
    }
    if !matches!(insp, InspectOutcome::RefusedHotJournal { .. }) {
        return CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: format!("expected RefusedHotJournal, got {insp:?}"),
        };
    }

    // 2. Ordinary writer open MUST refuse silent hot-journal recovery
    if cand4_sqlite::Cand4Writer::open(&dir, SyncMode::StrictBarrier).is_ok() {
        return CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: "Cand4Writer::open silently recovered hot journal instead of requiring recover_writer!".to_string(),
        };
    }

    // 3. Explicit recover_writer rolls back uncommitted txn cleanly to exact 2 acknowledged events
    match cand4_sqlite::recover_writer(&dir, SyncMode::StrictBarrier) {
        Ok(RecoveryOutcome::RolledBackHotJournal {
            events,
            unresolved_intents,
        }) if events.len() == 2 && events[0].op_id == "hj-1" && unresolved_intents == vec!["i-hj"] => {
            CheckResult {
                name: "b2_cand4_real_hot_journal_sigkill",
                passed: true,
                detail: "real SQLite BEGIN IMMEDIATE hot-journal SIGKILL refused on inspect (0 mutation), refused on open, and rolled back cleanly to seq 1..2 by explicit recover_writer".to_string(),
            }
        }
        other => CheckResult {
            name: "b2_cand4_real_hot_journal_sigkill",
            passed: false,
            detail: format!("unexpected hot-journal recovery outcome: {other:?}"),
        },
    }
}

fn check_b2_interior_corruption_and_dangling_blob(work: &Path) -> CheckResult {
    // Interior corruption in Cand 1 (flip byte in frame 1 of a 3-frame log)
    let d1 = work.join("oracle_corrupt_cand1");
    let _ = fs::remove_dir_all(&d1);
    let mut w1 = match cand1_log::Cand1Writer::open(&d1, SyncMode::StrictBarrier) {
        Ok(w) => w,
        Err(e) => {
            return CheckResult {
                name: "b2_interior_corruption_and_dangling_blob",
                passed: false,
                detail: e,
            };
        }
    };
    for i in 1..=3u64 {
        let _ = w1.append(
            &EventInput {
                op_id: format!("c1-{i}"),
                kind: EventKind::UserTurn,
                intent_id: None,
                payload_inline: deterministic_bytes(i, 64),
                external_blob: if i == 2 {
                    Some(deterministic_bytes(99, 1024))
                } else {
                    None
                },
            },
            FaultPoint::None,
        );
    }
    drop(w1);

    // Flip 1 byte in frame 1's payload hex (around byte 180)
    let lp = d1.join("thread.hlog");
    {
        let mut f = OpenOptions::new().read(true).write(true).open(&lp).unwrap();
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        let idx = 180.min(buf.len() - 1);
        buf[idx] = if buf[idx] == b'0' { b'1' } else { b'0' };
        f.seek(SeekFrom::Start(0)).unwrap();
        f.write_all(&buf).unwrap();
    }
    if !matches!(
        cand1_log::inspect_readonly(&d1),
        InspectOutcome::RefusedCorruption { .. }
    ) {
        return CheckResult {
            name: "b2_interior_corruption_and_dangling_blob",
            passed: false,
            detail: "Cand 1 inspect_readonly did not refuse interior byte corruption".to_string(),
        };
    }
    if !matches!(
        cand1_log::recover_writer(&d1, SyncMode::StrictBarrier),
        Ok(RecoveryOutcome::RefusedInteriorCorruption { .. })
    ) {
        return CheckResult {
            name: "b2_interior_corruption_and_dangling_blob",
            passed: false,
            detail: "Cand 1 recover_writer silently discarded interior corruption!".to_string(),
        };
    }

    // Interior corruption in Cand 4 (flip byte inside stored SQLite payload page)
    let d4 = work.join("oracle_corrupt_cand4");
    let _ = fs::remove_dir_all(&d4);
    let mut w4 = cand4_sqlite::Cand4Writer::open(&d4, SyncMode::StrictBarrier).unwrap();
    let mut saved_blob_sha = String::new();
    for i in 1..=3u64 {
        let res = w4
            .append(
                &EventInput {
                    op_id: format!("c4-{i}"),
                    kind: EventKind::UserTurn,
                    intent_id: None,
                    payload_inline: vec![b'Z'; 512],
                    external_blob: if i == 2 {
                        Some(deterministic_bytes(77, 1024))
                    } else {
                        None
                    },
                },
                FaultPoint::None,
            )
            .unwrap();
        if let Some(s) = res.blob_sha256 {
            saved_blob_sha = s;
        }
    }
    drop(w4);

    // Dangling blob check FIRST on clean Cand 4 (delete external blob, then restore)
    let blob_p = d4.join("blobs").join(&saved_blob_sha);
    let saved_blob_bytes = fs::read(&blob_p).unwrap();
    fs::remove_file(&blob_p).unwrap();
    let db_insp = cand4_sqlite::inspect_readonly(&d4);
    let db_rec = cand4_sqlite::recover_writer(&d4, SyncMode::StrictBarrier);
    fs::write(&blob_p, &saved_blob_bytes).unwrap();
    if !matches!(db_insp, InspectOutcome::RefusedDanglingBlob { .. })
        || !matches!(db_rec, Ok(RecoveryOutcome::RefusedDanglingBlob { .. }))
    {
        return CheckResult {
            name: "b2_interior_corruption_and_dangling_blob",
            passed: false,
            detail: format!("Cand 4 dangling blob not refused: insp={db_insp:?} rec={db_rec:?}"),
        };
    }

    // Corrupt a payload byte inside thread.sqlite directly
    let dp = d4.join("thread.sqlite");
    {
        let mut bytes = fs::read(&dp).unwrap();
        if let Some(pos) = bytes.windows(16).position(|w| w == [b'Z'; 16]) {
            bytes[pos] = b'X';
            fs::write(&dp, &bytes).unwrap();
        }
    }
    let c4_insp = cand4_sqlite::inspect_readonly(&d4);
    let c4_rec = cand4_sqlite::recover_writer(&d4, SyncMode::StrictBarrier);
    if !matches!(c4_insp, InspectOutcome::RefusedCorruption { .. })
        || !matches!(
            c4_rec,
            Ok(RecoveryOutcome::RefusedInteriorCorruption { .. })
        )
    {
        return CheckResult {
            name: "b2_interior_corruption_and_dangling_blob",
            passed: false,
            detail: format!(
                "Cand 4 interior corruption not refused: insp={c4_insp:?} rec={c4_rec:?}"
            ),
        };
    }

    CheckResult {
        name: "b2_interior_corruption_and_dangling_blob",
        passed: true,
        detail: "interior corruption and dangling external blobs refused on BOTH inspect_readonly and recover_writer across Cand 1 & Cand 4".to_string(),
    }
}

fn check_b2_concurrency_and_backup(exe: &Path, work: &Path) -> CheckResult {
    for cand in ["cand1", "cand4"] {
        let dir = work.join(format!("oracle_conc_{cand}"));
        let bak = work.join(format!("oracle_bak_{cand}"));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&bak);

        // Seed 3 events including external blob
        for (i, blen) in [(1, 0), (2, 4096), (3, 0)] {
            let (ack, _, out) = spawn_child_append(
                exe,
                cand,
                &dir,
                &format!("cb-{i}"),
                EventKind::UserTurn,
                None,
                256,
                blen,
                "none",
            )
            .unwrap();
            if !ack {
                return CheckResult {
                    name: "b2_concurrency_immutability_and_backup",
                    passed: false,
                    detail: format!("{cand} seed failed: {out}"),
                };
            }
        }

        // Spawn child holding exclusive flock for 1200ms
        let mut child = Command::new(exe)
            .args(["--child-hold-lock", cand, &dir.to_string_lossy(), "1200"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Wait for child to print LOCKED
        let mut lock_buf = [0u8; 16];
        let _ = child.stdout.as_mut().unwrap().read(&mut lock_buf);

        // Competing writer open AND unquiesced backup MUST fail closed
        let writer_blocked = if cand == "cand1" {
            cand1_log::Cand1Writer::open(&dir, SyncMode::StrictBarrier).is_err()
        } else {
            cand4_sqlite::Cand4Writer::open(&dir, SyncMode::StrictBarrier).is_err()
        };
        let bak_blocked = if cand == "cand1" {
            cand1_log::backup_quiesced(&dir, &bak, SyncMode::StrictBarrier).is_err()
        } else {
            cand4_sqlite::backup_quiesced(&dir, &bak, SyncMode::StrictBarrier).is_err()
        };
        let _ = child.wait();
        if !writer_blocked || !bak_blocked {
            return CheckResult {
                name: "b2_concurrency_immutability_and_backup",
                passed: false,
                detail: format!(
                    "{cand}: concurrent writer_blocked={writer_blocked}, unquiesced bak_blocked={bak_blocked}"
                ),
            };
        }

        // Protected-target read-only inspect immutability
        let snap0 = snapshot_dir_tree(&dir).unwrap();
        let src_insp = if cand == "cand1" {
            cand1_log::inspect_readonly(&dir)
        } else {
            cand4_sqlite::inspect_readonly(&dir)
        };
        let snap1 = snapshot_dir_tree(&dir).unwrap();
        if snap0 != snap1 {
            return CheckResult {
                name: "b2_concurrency_immutability_and_backup",
                passed: false,
                detail: format!("{cand}: inspect_readonly mutated protected directory"),
            };
        }

        // Add disposable index to source, run quiesced backup, verify backup excludes index and recovers 100%
        fs::write(dir.join("disposable.idx"), b"REBUILDABLE_INDEX").unwrap();
        if cand == "cand1" {
            cand1_log::backup_quiesced(&dir, &bak, SyncMode::StrictBarrier).unwrap();
        } else {
            cand4_sqlite::backup_quiesced(&dir, &bak, SyncMode::StrictBarrier).unwrap();
        }
        if bak.join("disposable.idx").exists() || bak.join("writer.lock").exists() {
            return CheckResult {
                name: "b2_concurrency_immutability_and_backup",
                passed: false,
                detail: format!("{cand}: backup leaked disposable index or lockfile"),
            };
        }
        let bak_insp = if cand == "cand1" {
            cand1_log::inspect_readonly(&bak)
        } else {
            cand4_sqlite::inspect_frozen_snapshot(&bak)
        };
        if bak_insp != src_insp {
            return CheckResult {
                name: "b2_concurrency_immutability_and_backup",
                passed: false,
                detail: format!("{cand}: backup recovery diverged from source!"),
            };
        }
    }
    CheckResult {
        name: "b2_concurrency_immutability_and_backup",
        passed: true,
        detail: "single-writer flock contention, unquiesced backup refusal, read-only protected-target SHA-256 immutability, and index-free backup parity verified across Cand 1 & Cand 4".to_string(),
    }
}

fn check_b2_no_store_stateless(exe: &Path, work: &Path) -> CheckResult {
    let dir = work.join("oracle_no_store");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let snap0 = snapshot_dir_tree(&dir).unwrap();
    let out = Command::new(exe)
        .arg("--no-store")
        .current_dir(&dir)
        .output()
        .unwrap();
    let snap1 = snapshot_dir_tree(&dir).unwrap();
    let ok = out.status.success()
        && String::from_utf8_lossy(&out.stdout).contains("NO_STORE_OK")
        && snap0 == snap1;
    CheckResult {
        name: "b2_no_store_zero_storage_io",
        passed: ok,
        detail: "stateless --no-store exited 0 with zero storage files created".to_string(),
    }
}

fn append_raw_to_log(path: &Path, suffix: &[u8]) {
    let mut f = OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(suffix).unwrap();
}

fn cand1_last_frame_sha_from_disk(dir: &Path) -> Result<String, String> {
    let raw = fs::read(dir.join("thread.hlog")).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let last = text
        .lines()
        .last()
        .ok_or_else(|| "empty hlog".to_string())?;
    last.strip_prefix("END ")
        .map(|s| s.to_string())
        .ok_or_else(|| format!("malformed trailer line: {last:?}"))
}

fn seed_cand1_events(dir: &Path, count: u64) -> Result<(), String> {
    let mut w = cand1_log::Cand1Writer::open(dir, SyncMode::StrictBarrier)?;
    for i in 1..=count {
        w.append(
            &EventInput {
                op_id: format!("seed-{i}"),
                kind: EventKind::UserTurn,
                intent_id: None,
                payload_inline: deterministic_bytes(i, 128),
                external_blob: None,
            },
            FaultPoint::None,
        )?;
    }
    Ok(())
}

fn check_regression_duplicate_op_id(work: &Path) -> CheckResult {
    let name = "regression_duplicate_op_id_parity";
    let make = |op: &str| EventInput {
        op_id: op.to_string(),
        kind: EventKind::UserTurn,
        intent_id: None,
        payload_inline: deterministic_bytes(7, 64),
        external_blob: None,
    };
    for cand in ["cand1", "cand4"] {
        let dir = work.join(format!("oracle_reg_dup_{cand}"));
        let _ = fs::remove_dir_all(&dir);
        let res = (|| -> Result<(), String> {
            match cand {
                "cand1" => {
                    {
                        let mut w = cand1_log::Cand1Writer::open(&dir, SyncMode::StrictBarrier)?;
                        w.append(&make("dup-1"), FaultPoint::None)?;
                        if w.append(&make("dup-1"), FaultPoint::None).is_ok() {
                            return Err("Cand 1 accepted duplicate op_id in same writer session"
                                .to_string());
                        }
                        let r = w.append(&make("dup-2"), FaultPoint::None)?;
                        if r.seq != 2 {
                            return Err(format!("Cand 1 seq mismatch after duplicate: {}", r.seq));
                        }
                    }
                    let mut w = cand1_log::Cand1Writer::open(&dir, SyncMode::StrictBarrier)?;
                    if w.append(&make("dup-1"), FaultPoint::None).is_ok() {
                        return Err("Cand 1 accepted duplicate op_id after reopen".to_string());
                    }
                    drop(w);
                    match cand1_log::inspect_readonly(&dir) {
                        InspectOutcome::Clean { events, .. }
                            if events.len() == 2
                                && events[0].op_id == "dup-1"
                                && events[1].op_id == "dup-2" => {}
                        other => {
                            return Err(format!(
                                "Cand 1 log not clean after duplicate refusal: {other:?}"
                            ))
                        }
                    }
                }
                _ => {
                    {
                        let mut w = cand4_sqlite::Cand4Writer::open(&dir, SyncMode::StrictBarrier)?;
                        w.append(&make("dup-1"), FaultPoint::None)?;
                        if w.append(&make("dup-1"), FaultPoint::None).is_ok() {
                            return Err("Cand 4 accepted duplicate op_id in same writer session"
                                .to_string());
                        }
                        let r = w.append(&make("dup-2"), FaultPoint::None)?;
                        if r.seq != 2 {
                            return Err(format!("Cand 4 seq mismatch after duplicate: {}", r.seq));
                        }
                    }
                    let mut w = cand4_sqlite::Cand4Writer::open(&dir, SyncMode::StrictBarrier)?;
                    if w.append(&make("dup-1"), FaultPoint::None).is_ok() {
                        return Err("Cand 4 accepted duplicate op_id after reopen".to_string());
                    }
                    drop(w);
                    match cand4_sqlite::inspect_readonly(&dir) {
                        InspectOutcome::Clean { events, .. }
                            if events.len() == 2
                                && events[0].op_id == "dup-1"
                                && events[1].op_id == "dup-2" => {}
                        other => {
                            return Err(format!(
                                "Cand 4 log not clean after duplicate refusal: {other:?}"
                            ))
                        }
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = res {
            return CheckResult {
                name,
                passed: false,
                detail: format!("{cand}: {e}"),
            };
        }
    }
    CheckResult {
        name,
        passed: true,
        detail: "duplicate op_id rejected identically by Cand 1 and Cand 4 (same session and after reopen) with prior events left clean".to_string(),
    }
}

fn check_regression_malformed_truncated_headers(work: &Path) -> CheckResult {
    let name = "regression_malformed_truncated_header_classification";
    let malformed = ["HLOG1 !!!", "HLOG1 3 op badkind"];
    for (idx, suffix) in malformed.iter().enumerate() {
        let dir = work.join(format!("oracle_reg_malhdr_{idx}"));
        let _ = fs::remove_dir_all(&dir);
        if let Err(e) = seed_cand1_events(&dir, 2) {
            return CheckResult {
                name,
                passed: false,
                detail: format!("seed failed: {e}"),
            };
        }
        append_raw_to_log(&dir.join("thread.hlog"), suffix.as_bytes());
        let insp = cand1_log::inspect_readonly(&dir);
        if !matches!(insp, InspectOutcome::RefusedCorruption { .. }) {
            return CheckResult {
                name,
                passed: false,
                detail: format!(
                    "malformed EOF {suffix:?}: inspect expected RefusedCorruption, got {insp:?}"
                ),
            };
        }
        let rec = cand1_log::recover_writer(&dir, SyncMode::StrictBarrier);
        if !matches!(rec, Ok(RecoveryOutcome::RefusedInteriorCorruption { .. })) {
            return CheckResult {
                name,
                passed: false,
                detail: format!(
                    "malformed EOF {suffix:?}: recover expected RefusedInteriorCorruption, got {rec:?}"
                ),
            };
        }
    }

    let genuine = [
        "HLO".to_string(),
        "HLOG1 ".to_string(),
        "HLOG1 3 p-3 ass".to_string(),
    ];
    for (idx, prefix) in genuine.iter().enumerate() {
        let dir = work.join(format!("oracle_reg_hdr_prefix_{idx}"));
        let _ = fs::remove_dir_all(&dir);
        if let Err(e) = seed_cand1_events(&dir, 2) {
            return CheckResult {
                name,
                passed: false,
                detail: format!("seed failed: {e}"),
            };
        }
        append_raw_to_log(&dir.join("thread.hlog"), prefix.as_bytes());
        let insp = cand1_log::inspect_readonly(&dir);
        if !matches!(
            insp,
            InspectOutcome::RefusedTruncatedTail {
                valid_prefix_count: 2,
                ..
            }
        ) {
            return CheckResult {
                name,
                passed: false,
                detail: format!(
                    "genuine prefix {prefix:?}: inspect expected RefusedTruncatedTail(2), got {insp:?}"
                ),
            };
        }
        let rec = cand1_log::recover_writer(&dir, SyncMode::StrictBarrier);
        if !matches!(
            rec,
            Ok(RecoveryOutcome::RepairedTrailingTruncate { ref events, .. }) if events.len() == 2
        ) {
            return CheckResult {
                name,
                passed: false,
                detail: format!(
                    "genuine prefix {prefix:?}: recover expected RepairedTrailingTruncate(2), got {rec:?}"
                ),
            };
        }
    }

    // Partial prev_sha prefix case requires knowing the chain head.
    let dir = work.join("oracle_reg_hdr_prefix_prev");
    let _ = fs::remove_dir_all(&dir);
    let prev = match seed_cand1_events(&dir, 2).and_then(|_| cand1_last_frame_sha_from_disk(&dir)) {
        Ok(p) => p,
        Err(e) => {
            return CheckResult {
                name,
                passed: false,
                detail: format!("seed/prev failed: {e}"),
            };
        }
    };
    let prefix = format!("HLOG1 3 p-3 assistant_turn - - 0 512 {}", &prev[..12]);
    append_raw_to_log(&dir.join("thread.hlog"), prefix.as_bytes());
    let insp = cand1_log::inspect_readonly(&dir);
    if !matches!(
        insp,
        InspectOutcome::RefusedTruncatedTail {
            valid_prefix_count: 2,
            ..
        }
    ) {
        return CheckResult {
            name,
            passed: false,
            detail: format!(
                "partial prev_sha prefix: inspect expected RefusedTruncatedTail(2), got {insp:?}"
            ),
        };
    }
    let rec = cand1_log::recover_writer(&dir, SyncMode::StrictBarrier);
    if !matches!(
        rec,
        Ok(RecoveryOutcome::RepairedTrailingTruncate { ref events, .. }) if events.len() == 2
    ) {
        return CheckResult {
            name,
            passed: false,
            detail: format!(
                "partial prev_sha prefix: recover expected RepairedTrailingTruncate(2), got {rec:?}"
            ),
        };
    }

    CheckResult {
        name,
        passed: true,
        detail: "malformed EOF headers refused as corruption on inspect & recover; genuine truncated header prefixes still classify as clean truncation".to_string(),
    }
}

fn check_regression_overflow_payload_len(work: &Path) -> CheckResult {
    let name = "regression_overflow_payload_len_no_panic";
    let run_case = |label: &str, dir: &Path, payload_len: usize| -> Result<(), String> {
        let _ = fs::remove_dir_all(dir);
        seed_cand1_events(dir, 1)?;
        let prev = cand1_last_frame_sha_from_disk(dir)?;
        let header = format!(
            "HLOG1 2 op-ovf user_turn - - 0 {payload_len} {prev} {}\n",
            "a".repeat(64)
        );
        append_raw_to_log(&dir.join("thread.hlog"), header.as_bytes());
        let insp = cand1_log::inspect_readonly(dir);
        if !matches!(insp, InspectOutcome::RefusedCorruption { .. }) {
            return Err(format!(
                "{label}: inspect expected RefusedCorruption, got {insp:?}"
            ));
        }
        let rec = cand1_log::recover_writer(dir, SyncMode::StrictBarrier);
        if !matches!(rec, Ok(RecoveryOutcome::RefusedInteriorCorruption { .. })) {
            return Err(format!(
                "{label}: recover expected RefusedInteriorCorruption, got {rec:?}"
            ));
        }
        Ok(())
    };

    for (label, plen) in [
        ("usize_max", usize::MAX),
        ("usize_max_minus_5", usize::MAX - 5),
    ] {
        let dir = work.join(format!("oracle_reg_overflow_{label}"));
        if let Err(e) = run_case(label, &dir, plen) {
            return CheckResult {
                name,
                passed: false,
                detail: e,
            };
        }
    }

    // Exactly hit the `payload_end + 1 + trailer_len` checked-add overflow boundary.
    let boundary_dir = work.join("oracle_reg_overflow_frame_end");
    let _ = fs::remove_dir_all(&boundary_dir);
    if let Err(e) = seed_cand1_events(&boundary_dir, 1) {
        return CheckResult {
            name,
            passed: false,
            detail: format!("seed failed: {e}"),
        };
    }
    let boundary_len = match (|| -> Result<usize, String> {
        let prev = cand1_last_frame_sha_from_disk(&boundary_dir)?;
        let seed_len = fs::metadata(boundary_dir.join("thread.hlog"))
            .map_err(|e| e.to_string())?
            .len() as usize;
        let placeholder = format!(
            "HLOG1 2 op-ovf user_turn - - 0 {} {prev} {}\n",
            "0".repeat(20),
            "a".repeat(64)
        );
        let payload_start = seed_len + placeholder.len();
        Ok(usize::MAX - payload_start)
    })() {
        Ok(v) => v,
        Err(e) => {
            return CheckResult {
                name,
                passed: false,
                detail: format!("boundary setup failed: {e}"),
            };
        }
    };
    let _ = fs::remove_dir_all(&boundary_dir);
    if let Err(e) = run_case("frame_end_boundary", &boundary_dir, boundary_len) {
        return CheckResult {
            name,
            passed: false,
            detail: e,
        };
    }

    CheckResult {
        name,
        passed: true,
        detail: "payload_len usize::MAX, usize::MAX-5, and frame_end overflow boundary all refused as corruption without panic on inspect_readonly and recover_writer".to_string(),
    }
}

fn check_regression_dangling_blob_both_candidates(work: &Path) -> CheckResult {
    let name = "regression_dangling_blob_both_candidates";
    for cand in ["cand1", "cand4"] {
        let dir = work.join(format!("oracle_reg_dangling_{cand}"));
        let _ = fs::remove_dir_all(&dir);
        let blob = deterministic_bytes(555, 2048);
        let sha = match cand {
            "cand1" => {
                let mut w = match cand1_log::Cand1Writer::open(&dir, SyncMode::StrictBarrier) {
                    Ok(w) => w,
                    Err(e) => {
                        return CheckResult {
                            name,
                            passed: false,
                            detail: format!("{cand}: open failed: {e}"),
                        }
                    }
                };
                match w.append(
                    &EventInput {
                        op_id: "blob-1".to_string(),
                        kind: EventKind::AssistantTurn,
                        intent_id: None,
                        payload_inline: deterministic_bytes(3, 64),
                        external_blob: Some(blob),
                    },
                    FaultPoint::None,
                ) {
                    Ok(r) => match r.blob_sha256 {
                        Some(s) => s,
                        None => {
                            return CheckResult {
                                name,
                                passed: false,
                                detail: format!("{cand}: append returned no blob sha"),
                            }
                        }
                    },
                    Err(e) => {
                        return CheckResult {
                            name,
                            passed: false,
                            detail: format!("{cand}: append failed: {e}"),
                        }
                    }
                }
            }
            _ => {
                let mut w = match cand4_sqlite::Cand4Writer::open(&dir, SyncMode::StrictBarrier) {
                    Ok(w) => w,
                    Err(e) => {
                        return CheckResult {
                            name,
                            passed: false,
                            detail: format!("{cand}: open failed: {e}"),
                        }
                    }
                };
                match w.append(
                    &EventInput {
                        op_id: "blob-1".to_string(),
                        kind: EventKind::AssistantTurn,
                        intent_id: None,
                        payload_inline: deterministic_bytes(3, 64),
                        external_blob: Some(blob),
                    },
                    FaultPoint::None,
                ) {
                    Ok(r) => match r.blob_sha256 {
                        Some(s) => s,
                        None => {
                            return CheckResult {
                                name,
                                passed: false,
                                detail: format!("{cand}: append returned no blob sha"),
                            }
                        }
                    },
                    Err(e) => {
                        return CheckResult {
                            name,
                            passed: false,
                            detail: format!("{cand}: append failed: {e}"),
                        }
                    }
                }
            }
        };
        if let Err(e) = fs::remove_file(dir.join("blobs").join(&sha)) {
            return CheckResult {
                name,
                passed: false,
                detail: format!("{cand}: delete blob failed: {e}"),
            };
        }
        let (insp, rec) = if cand == "cand1" {
            (
                cand1_log::inspect_readonly(&dir),
                cand1_log::recover_writer(&dir, SyncMode::StrictBarrier),
            )
        } else {
            (
                cand4_sqlite::inspect_readonly(&dir),
                cand4_sqlite::recover_writer(&dir, SyncMode::StrictBarrier),
            )
        };
        if !matches!(insp, InspectOutcome::RefusedDanglingBlob { .. }) {
            return CheckResult {
                name,
                passed: false,
                detail: format!("{cand}: inspect expected RefusedDanglingBlob, got {insp:?}"),
            };
        }
        if !matches!(rec, Ok(RecoveryOutcome::RefusedDanglingBlob { .. })) {
            return CheckResult {
                name,
                passed: false,
                detail: format!("{cand}: recover expected RefusedDanglingBlob, got {rec:?}"),
            };
        }
    }
    CheckResult {
        name,
        passed: true,
        detail: "dangling external blobs refused on inspect_readonly and recover_writer for BOTH Cand 1 and Cand 4".to_string(),
    }
}

struct PerfStats {
    workload: &'static str,
    candidate: &'static str,
    n_commits: usize,
    commit_p50_ms: f64,
    commit_p95_ms: Option<f64>,
    commit_p99_ms: Option<f64>,
    commit_min_ms: f64,
    commit_max_ms: f64,
    inspect_n: usize,
    inspect_p50_ms: f64,
    inspect_min_ms: f64,
    inspect_max_ms: f64,
    logical_payload_bytes: u64,
    app_bytes_written: u64,
    dir_logical_bytes: u64,
    dir_allocated_bytes: u64,
    delta_cpu_user_ms: f64,
    delta_cpu_sys_ms: f64,
    peak_rss_bytes: u64,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((p / 100.0) * ((sorted.len() - 1) as f64)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn run_perf_workload(
    work: &Path,
    workload_name: &'static str,
    candidate: &'static str,
    turns: usize,
    inline_len: usize,
    blob_len: usize,
    fresh_thread_per_turn: bool,
    inspect_reps: usize,
) -> Result<PerfStats, String> {
    let base = work.join(format!("perf_{workload_name}_{candidate}"));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;

    let ru0 = sample_rusage_self();
    let mut commit_ms: Vec<f64> = Vec::with_capacity(turns);
    let mut logical_payload_bytes: u64 = 0;
    let mut app_bytes_written: u64 = 0;

    if fresh_thread_per_turn {
        for i in 0..turns {
            let td = base.join(format!("t_{i}"));
            let ev = EventInput {
                op_id: format!("op-{i}"),
                kind: EventKind::UserTurn,
                intent_id: None,
                payload_inline: deterministic_bytes(i as u64 + 1, inline_len),
                external_blob: if blob_len > 0 {
                    Some(deterministic_bytes((i as u64 + 1) * 997, blob_len))
                } else {
                    None
                },
            };
            let t0 = Instant::now();
            let res = if candidate == "cand1" {
                let mut w = cand1_log::Cand1Writer::open(&td, SyncMode::StrictBarrier)?;
                w.append(&ev, FaultPoint::None)?
            } else {
                let mut w = cand4_sqlite::Cand4Writer::open(&td, SyncMode::StrictBarrier)?;
                w.append(&ev, FaultPoint::None)?
            };
            commit_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            logical_payload_bytes += res.logical_payload_bytes;
            app_bytes_written += res.app_bytes_written;
        }
    } else {
        let td = base.join("thread");
        if candidate == "cand1" {
            let mut w = cand1_log::Cand1Writer::open(&td, SyncMode::StrictBarrier)?;
            for i in 0..turns {
                let ev = EventInput {
                    op_id: format!("op-{i}"),
                    kind: if i % 2 == 0 {
                        EventKind::UserTurn
                    } else {
                        EventKind::AssistantTurn
                    },
                    intent_id: None,
                    payload_inline: deterministic_bytes(i as u64 + 1, inline_len),
                    external_blob: if blob_len > 0 {
                        Some(deterministic_bytes((i as u64 + 1) * 997, blob_len))
                    } else {
                        None
                    },
                };
                let t0 = Instant::now();
                let res = w.append(&ev, FaultPoint::None)?;
                commit_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                logical_payload_bytes += res.logical_payload_bytes;
                app_bytes_written += res.app_bytes_written;
            }
        } else {
            let mut w = cand4_sqlite::Cand4Writer::open(&td, SyncMode::StrictBarrier)?;
            for i in 0..turns {
                let ev = EventInput {
                    op_id: format!("op-{i}"),
                    kind: if i % 2 == 0 {
                        EventKind::UserTurn
                    } else {
                        EventKind::AssistantTurn
                    },
                    intent_id: None,
                    payload_inline: deterministic_bytes(i as u64 + 1, inline_len),
                    external_blob: if blob_len > 0 {
                        Some(deterministic_bytes((i as u64 + 1) * 997, blob_len))
                    } else {
                        None
                    },
                };
                let t0 = Instant::now();
                let res = w.append(&ev, FaultPoint::None)?;
                commit_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                logical_payload_bytes += res.logical_payload_bytes;
                app_bytes_written += res.app_bytes_written;
            }
        }
    }

    let inspect_target = if fresh_thread_per_turn {
        base.join("t_0")
    } else {
        base.join("thread")
    };
    let mut inspect_ms: Vec<f64> = Vec::with_capacity(inspect_reps);
    for _ in 0..inspect_reps {
        let t0 = Instant::now();
        let outcome = if candidate == "cand1" {
            cand1_log::inspect_readonly(&inspect_target)
        } else {
            cand4_sqlite::inspect_readonly(&inspect_target)
        };
        inspect_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        if !matches!(outcome, InspectOutcome::Clean { .. }) {
            return Err(format!(
                "perf inspect failed for {workload_name}/{candidate}: {outcome:?}"
            ));
        }
    }

    let (dir_logical_bytes, dir_allocated_bytes) =
        measure_dir_storage_bytes(&base).map_err(|e| e.to_string())?;
    let ru1 = sample_rusage_self();

    commit_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    inspect_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());

    Ok(PerfStats {
        workload: workload_name,
        candidate,
        n_commits: commit_ms.len(),
        commit_p50_ms: percentile(&commit_ms, 50.0),
        commit_p95_ms: if commit_ms.len() >= 20 {
            Some(percentile(&commit_ms, 95.0))
        } else {
            None
        },
        commit_p99_ms: if commit_ms.len() >= 50 {
            Some(percentile(&commit_ms, 99.0))
        } else {
            None
        },
        commit_min_ms: commit_ms[0],
        commit_max_ms: *commit_ms.last().unwrap(),
        inspect_n: inspect_ms.len(),
        inspect_p50_ms: percentile(&inspect_ms, 50.0),
        inspect_min_ms: inspect_ms[0],
        inspect_max_ms: *inspect_ms.last().unwrap(),
        logical_payload_bytes,
        app_bytes_written,
        dir_logical_bytes,
        dir_allocated_bytes,
        delta_cpu_user_ms: (ru1.cpu_user_ms - ru0.cpu_user_ms).max(0.0),
        delta_cpu_sys_ms: (ru1.cpu_sys_ms - ru0.cpu_sys_ms).max(0.0),
        peak_rss_bytes: ru1.peak_rss_bytes,
    })
}

fn opt_f64_json(v: Option<f64>) -> String {
    match v {
        Some(x) => format!("{x:.4}"),
        None => "null".to_string(),
    }
}

fn format_perf_json(p: &PerfStats) -> String {
    format!(
        "{{\"workload\": {}, \"candidate\": {}, \"n_commits\": {}, \"commit_p50_ms\": {:.4}, \"commit_p95_ms\": {}, \"commit_p99_ms\": {}, \"commit_min_ms\": {:.4}, \"commit_max_ms\": {:.4}, \"inspect_n\": {}, \"inspect_p50_ms\": {:.4}, \"inspect_min_ms\": {:.4}, \"inspect_max_ms\": {:.4}, \"logical_payload_bytes\": {}, \"app_bytes_written\": {}, \"dir_logical_bytes\": {}, \"dir_allocated_bytes\": {}, \"delta_cpu_user_ms\": {:.3}, \"delta_cpu_sys_ms\": {:.3}, \"peak_rss_bytes\": {}}}",
        model::json_escape(p.workload),
        model::json_escape(p.candidate),
        p.n_commits,
        p.commit_p50_ms,
        opt_f64_json(p.commit_p95_ms),
        opt_f64_json(p.commit_p99_ms),
        p.commit_min_ms,
        p.commit_max_ms,
        p.inspect_n,
        p.inspect_p50_ms,
        p.inspect_min_ms,
        p.inspect_max_ms,
        p.logical_payload_bytes,
        p.app_bytes_written,
        p.dir_logical_bytes,
        p.dir_allocated_bytes,
        p.delta_cpu_user_ms,
        p.delta_cpu_sys_ms,
        p.peak_rss_bytes,
    )
}

fn run_child_bench_workload(args: &[String]) -> Result<(), String> {
    if args.len() != 3 {
        return Err("expected 3 args: <workload> <cand> <work_dir>".to_string());
    }
    let wname = args[0].as_str();
    let cand = args[1].as_str();
    let work = Path::new(&args[2]);
    let (w_static, turns, ilen, blen, fresh, ireps): (
        &'static str,
        usize,
        usize,
        usize,
        bool,
        usize,
    ) = match wname {
        "single_commit_cold_10" => ("single_commit_cold_10", 10, 4096, 0, true, 10),
        "inline_4kb_100" => ("inline_4kb_100", 100, 4096, 0, false, 10),
        "inline_4kb_1000" => ("inline_4kb_1000", 1000, 4096, 0, false, 10),
        "extblob_64kb_100" => ("extblob_64kb_100", 100, 256, 65536, false, 10),
        other => return Err(format!("unknown workload: {other}")),
    };
    let c_static: &'static str = match cand {
        "cand1" => "cand1",
        "cand4" => "cand4",
        other => return Err(format!("unknown candidate: {other}")),
    };
    let stats = run_perf_workload(work, w_static, c_static, turns, ilen, blen, fresh, ireps)?;
    println!("{}", format_perf_json(&stats));
    Ok(())
}

fn run_all(work_dir: &Path, out_json: &Path) -> Result<(), String> {
    fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let exe = env::current_exe().map_err(|e| e.to_string())?;

    // Verify actual OS directory sync primitive on this filesystem
    let dir_sync_outcome = durable_sync_dir(work_dir, SyncMode::StrictBarrier)
        .map_err(|e| format!("dir sync probe failed: {e}"))?;
    let dir_sync_str = match dir_sync_outcome {
        DirSyncOutcome::FullFsync => "F_FULLFSYNC",
        DirSyncOutcome::FsyncFallback => "fsync_fallback_from_F_FULLFSYNC",
        DirSyncOutcome::Fsync => "fsync",
    };

    // Capture exact SQLite runtime PRAGMA metadata
    let meta_dir = work_dir.join("_meta_sqlite");
    let _ = fs::remove_dir_all(&meta_dir);
    let sqlite_meta = {
        let w = cand4_sqlite::Cand4Writer::open(&meta_dir, SyncMode::StrictBarrier)?;
        w.meta.clone()
    };

    // PHASE 1: Correctness & Recovery Oracle (MUST pass 100% BEFORE performance measurements!)
    let checks = vec![
        check_b1_cross_candidate_parity(work_dir),
        check_b2_sigkill_matrix(&exe, work_dir),
        check_b2_cand1_partial_writes(&exe, work_dir),
        check_b2_cand4_hot_journal(&exe, work_dir),
        check_b2_interior_corruption_and_dangling_blob(work_dir),
        check_b2_concurrency_and_backup(&exe, work_dir),
        check_b2_no_store_stateless(&exe, work_dir),
        check_regression_duplicate_op_id(work_dir),
        check_regression_malformed_truncated_headers(work_dir),
        check_regression_overflow_payload_len(work_dir),
        check_regression_dangling_blob_both_candidates(work_dir),
    ];
    let all_oracle_passed = checks.iter().all(|c| c.passed);

    // PHASE 2: Comparative performance measurements ONLY if 100% oracle passed.
    // Each (workload, candidate) executes in a fresh child process so peak_rss_bytes and CPU are uncontaminated.
    let mut perf_json_rows: Vec<String> = Vec::new();
    if all_oracle_passed {
        for wname in [
            "single_commit_cold_10",
            "inline_4kb_100",
            "inline_4kb_1000",
            "extblob_64kb_100",
        ] {
            for cand in ["cand1", "cand4"] {
                let out = Command::new(&exe)
                    .args(["--bench-workload", wname, cand, &work_dir.to_string_lossy()])
                    .output()
                    .map_err(|e| format!("spawn bench child failed: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "bench child {wname}/{cand} failed: {}",
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
                let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
                perf_json_rows.push(line);
            }
        }
    }

    // Emit deterministic JSON report (zero serde proc-macro overhead)
    let mut j = String::new();
    j.push_str("{\n");
    j.push_str(&format!(
        "  \"os\": {},\n  \"arch\": {},\n  \"file_sync_primitive\": {},\n  \"dir_sync_outcome\": {},\n",
        model::json_escape(env::consts::OS),
        model::json_escape(env::consts::ARCH),
        model::json_escape(if cfg!(target_os = "macos") {
            "fcntl(F_FULLFSYNC)"
        } else {
            "fsync(2)"
        }),
        model::json_escape(dir_sync_str),
    ));
    j.push_str("  \"durability_honesty_boundary\": \"Process SIGKILL and partial-write tests verify atomic publication and torn-write recovery against OS page-cache semantics, NOT hardware power-loss durability.\",\n");
    j.push_str(&format!(
        "  \"sqlite_meta\": {{\n    \"version\": {},\n    \"journal_mode\": {},\n    \"synchronous\": {},\n    \"fullfsync\": {},\n    \"compile_options_count\": {}\n  }},\n",
        model::json_escape(&sqlite_meta.sqlite_version),
        model::json_escape(&sqlite_meta.journal_mode),
        sqlite_meta.synchronous,
        sqlite_meta.fullfsync,
        sqlite_meta.compile_options.len(),
    ));
    j.push_str(&format!("  \"all_oracle_passed\": {all_oracle_passed},\n"));
    j.push_str("  \"oracle_checks\": [\n");
    for (idx, c) in checks.iter().enumerate() {
        let comma = if idx + 1 < checks.len() { "," } else { "" };
        j.push_str(&format!(
            "    {{\"name\": {}, \"passed\": {}, \"detail\": {}}}{comma}\n",
            model::json_escape(c.name),
            c.passed,
            model::json_escape(&c.detail),
        ));
    }
    j.push_str("  ],\n");
    j.push_str("  \"performance\": [\n");
    for (idx, row) in perf_json_rows.iter().enumerate() {
        let comma = if idx + 1 < perf_json_rows.len() {
            ","
        } else {
            ""
        };
        j.push_str(&format!("    {row}{comma}\n"));
    }
    j.push_str("  ]\n}\n");

    if let Some(parent) = out_json.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    fs::write(out_json, &j).map_err(|e| e.to_string())?;
    println!("{j}");
    if !all_oracle_passed {
        return Err("one or more B1/B2 correctness oracle checks FAILED".to_string());
    }
    Ok(())
}
