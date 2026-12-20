# honk-core Phase 1 Exit Review Package (`gpt-6.3-astra`)

- **Date:** 2026-12-20
- **Repository:** `Honk-Industries/honk-core`, local worktree branch `phase1/m1b-honk-native` (canonical `main` clean at `a703f4237d885fac7af67896570854967816b614`; no push/merge).
- **Accepted macOS M1C revision:** `8f3c365037bdeeaa1c725203f9348d27aa8082f8`.
- **M1A frozen storage branch:** `phase1/m1a-round-a-storage` at `a857455dfc69a78236376b442f9305ec0fc331b0`.
- **Status:** Phase 1 evidence accepted by owner, **subject to this final independent Phase 1 exit review**. STOP pending review; Phase 2 not authorized or started.
- **Review scope:** B1-B5 closure, cross-platform Candidate 1 admission, accounting/recovery invariants, benchmark methodology and claim boundaries, ADR-0005 compliance, outstanding limitations and Phase 2 blocking assessment, smallest justified Phase 2 entry milestone.
- **Benchmark inference spend:** `$0.00` across all offline benchmark evidence; development inference accounted separately.

## 1. Owner Decisions Under Review (Accepted Subject to Exit Review)

1. Candidate 1 (ASCII-framed SHA-256 hash-chained append-only log + external content-addressed blobs + `flock`) admitted as canonical storage on tested **macOS arm64/APFS** and **FreeBSD 15.2 amd64/ZFS**, within demonstrated correctness and durability scope (`ADR/0007` Phase 1 cross-platform amendment).
2. Candidate 4 remains frozen as comparative evidence; no Round B experiment or additional storage optimization.
3. macOS M1C PASS accepted.
4. FreeBSD native build, correctness, accounting, recovery, and storage evidence accepted.
5. FreeBSD containment remains unimplemented and is **not certified**.
6. Physical power-loss durability remains **unverified** on both platforms.
7. **Linux remains unverified.**
8. DS1214 (`deepseek/deepseek-v4.1-flash-1214`) remains the primary engineering model.

## 2. Read-First Reference Map

Read live files in this order; earlier accepted documents remain authoritative unless explicitly amended:

| Path | Role |
|---|---|
| `AGENTS.md` | Operating rules, binding invariants, complexity/review controls |
| `ADR/0001`-`ADR/0007` | Accepted architecture, accounting, benchmark, complexity, native-platform, storage/recovery invariants; `ADR/0007` includes Phase 1 cross-platform storage amendment |
| `PRD.md`, `ARCHITECTURE.md`, `BENCHMARK.md`, `RESEARCH.md` | Product objective, minimal 4-layer boundary, benchmark methods/claims, lessons register |
| `HANDOFF.md` | Current volatile state, Phase 1 status, open gates/limitations |
| `bench/phase1/M1C_CERTIFICATION_CONTRACT.md` | Frozen macOS M1C measurement/correctness/ADR-0005 contract (`78c4e41647339373bbf7f5a7e8869b6dc5f71633b49ad8695fb98c1f10a77104`) |
| `bench/phase1/M1C_REPORTING_CLARIFICATIONS.md` | Direct median vs bootstrap ratios; active-host vs full-lockfile SPDX; host-load claim boundary |
| `bench/phase1/PHASE1_ACCEPTANCE_PACKAGE.md` | Phase 1 acceptance summary and owner decisions |
| `bench/phase1/FREEBSD_M1C_EVIDENCE.md` | FreeBSD 15.2/ZFS evidence summary and `@oracle` disposition |
| `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md` | Prior Phase 0 exit findings, B1-B5 gates, deferred limits |
| `reviews/2026-12-19-independent-reviews-gpt-6.3-astra.md` | Earlier discovery findings |

## 3. B1-B5 Closure Evidence Summary

| Gate | Closure evidence | Disposition |
|---|---|---|
| **B1** Round A candidates equivalent/complete | macOS APFS corrected v2 and native FreeBSD ZFS v2 both pass `11/11` B1/B2 checks including `b1_cross_candidate_parity` (identical 5 events + 3 external blobs + unresolved intent across Cand 1/Cand 4); same workload/oracle; existing host runner unchanged; source hashes match frozen v2 manifest | **Closed**; `@oracle` PASS (macOS), CONDITIONAL PASS (FreeBSD, 0 blocking) |
| **B2** Crash/recovery oracle and real storage | Both host runs pass `10/10` real-SIGKILL post-barrier matrix, deterministic partial header/payload/trailer cuts, SQLite hot-journal SIGKILL, interior corruption/dangling blob refusal, concurrent-writer, read-only immutability, backup parity, `--no-store` zero I/O; recovery oracle refuses implicit repair | **Closed within process-crash/page-cache scope**; hardware power-loss durability not verified |
| **B3** Strict-cap/thread-store ordering | Native `honk` B3 six-step real-SIGKILL matrix, concurrent cap race, restored-backup authority revalidation, revoked authority/read-only immutability, audited writeoff, idempotent reconcile; tests pass on accepted macOS commit and native FreeBSD build | **Closed** (7/7 tests on both hosts) |
| **B4** Performance measurement/baseline | macOS M1C recomputed admitted S0 baselines exact; same `native_time_runner.py`, `s0_containment.sb`, `mock_server.py`, fixtures, 15 ms delay, cold/warm separation; `Honk-Native` cold/warm wall `54.903 / 88.602 ms` vs `CR-0` `178.311 / 170.873 ms`; bootstrap `0.4392x`/`0.4643x` material with CI95 excluding 1; no baseline materially faster; CPU floor `[0,+20) ms`; FreeBSD ZFS Round A recorded separately without cross-hardware ranking | **Closed for macOS M1C scope**; valid unfavorable metrics/limits remain explicit |
| **B5** Strict accounting/correctness | 15/15 strict exact fixture assertions; 8/8 strict self-tests reject substring-in-garbage/extra keys/bool-as-int/padded lines; exact integer PicoUsd conservation `15 × 123,000,000 = 1,845,000,000`; Rust exact conservation/rounding/tri-state billing suite; failed attempts remain visible; FreeBSD 7/7 tests pass | **Closed** |

## 4. Evidence Inventory & Artifact Integrity

### Retained manifests and revisions
- **macOS M1C final:** `bench/phase1/results/2026-12-20-m1c-macos-r2/` with `m1c_manifest.json`; verified `3/3` artifacts and `11/11` inputs. Contract SHA `78c4e416…`; binary `target/release/honk` `3,292,440 B`, SHA `4e46aba0…`. Preliminary `bench/phase1/results/2026-12-20-m1c-macos/` preserved untouched as provenance-only.
- **FreeBSD evidence:** `bench/phase1/results/2026-12-20-freebsd-m1a-round-a-zfs-v2/`, `bench/phase1/results/2026-12-20-freebsd-honk-m1c-8f3c365/`, `bench/phase1/FREEBSD_M1C_EVIDENCE.md`, manifest `bench/phase1/results/2026-12-20-freebsd-evidence-manifest.json` (`14` tracked sanitized artifacts, SHA-256/size verified).
- **M1A frozen storage evidence:** `phase1/m1a-round-a-storage` @ `a857455…`; macOS corrected v2 result `85c37997…`; FreeBSD ZFS v2 result `f158e580da36f5b36f69b0c2d6cd5c79f57cda2034c8a4592541b25cc6d36a65`; M1A experimental binary SHA `8e464ce6…`; native FreeBSD `honk` binary SHA `d1090bc5…`.
- **Phase 0 historical artifacts:** `bench/phase0/results/2026-12-20-s0/`, `2026-12-20-s0-native-time-supplement/`, `2026-12-20-s1/`, `2026-12-20-s2/`; historical manifests preserved; S1 raw gitignored streams listed absent; invalid audit supplement preserved as INVALID.

### Stale-label correction and historical preservation
- Task correction: `scripts/check_adr0005.py` `whole_system_maintenance_metrics` now labels `verified_target_platforms: ["macos-arm64-apfs","freebsd-15.2-amd64-zfs"]`, `unverified_target_platforms: ["linux"]`, with explicit scope notes. Current checker SHA-256 `91c01c14…`.
- Historical accepted macOS manifest input records checker hash `9e9ee636…`; that exact file is preserved in commit `8f3c365`. The FreeBSD historical `adr0005-report.json` retains the old static macOS-only label and is preserved unchanged; the current checker is verified `all_passed: true` locally. Label-only change does not alter measurement/evidence artifacts.

### `@oracle` review disposition
- macOS M1C: pre-execution **READY**; final **PASS**; 0 blocking findings; 0 reruns.
- FreeBSD evidence/cross-platform admission: **CONDITIONAL PASS**; 0 blocking findings; no rerun required; path-hygiene corrections applied and manifest regenerated; scoped Candidate 1 admission accepted with Candidate 4 frozen; no Round B trigger. Retained sanitized FreeBSD records are not independent remote binary re-hashes; FreeBSD diagnostic is uncontained; durability evidence is process-crash/page-cache only.
- No unresolved blocking findings.

## 5. Native FreeBSD 15.2 / ZFS Evidence Summary

- Host Lando2: FreeBSD `15.2-RELEASE` amd64, i5-8265U 4C/8T, 8 GiB; AC online, battery charging 69%; `rustc/cargo 1.98.1` (`x86_64-unknown-freebsd`), clang `21.1.8`; no sudo, OS package installation, OS configuration, Hermes deployment, or paid inference. ZFS `zroot` ONLINE/0 errors; tested datasets `sync=standard`, `recordsize=128K`, `compression=lz4`, `atime=off`, `primarycache/secondarycache=all`, `logbias=latency`, ARC 2 GiB.
- Frozen Round A v2 runner unchanged; `11/11` checks pass; ZFS commits Candidate 1 faster across all four workloads (`2.9944/1.1453/1.3103/5.1310 ms` vs `12.3940/5.8373/6.5758/10.5814 ms`), inspect slower on `inline_4kb_1000` (`44.4268` vs `26.8543 ms`).
- Native `honk` from accepted commit `8f3c365`: `cargo build --release --locked` PASS (`46.81 s`), `4,439,192 B`; `cargo test --offline` **7/7 PASS**; `check_adr0005.py` PASS (5/5 dedicated invariant tests; LOC 3,598 / max file 850; active-host 70 external crates; lockfile 87; SPDX 71 verified, 16 target-specific unavailable evidence retained; `spdx_verification_complete: false`). **No portability source changes required.**
- Uncontained native diagnostic: 15/15 strict/wire/billing pass; cold/warm wall `21.606/23.220 ms`, CPU `0.0/0.0 ms` floor `[0,+20) ms`; explicitly not comparable to macOS Seatbelt-contained M1C and not a cross-hardware ranking.
- Dependency differences vs macOS: lockfile 87 both; active-host external macOS 74 vs FreeBSD 70; shared 69; macOS-only `bitflags 2.13.2`, `core-foundation 0.9.4`, `core-foundation-sys 0.8.7`, `security-framework 2.11.1`, `security-framework-sys 2.17.0`; FreeBSD-only `openssl-probe 0.1.6`.

## 6. Methodology and Claim Boundaries

- **macOS M1C:** strictly offline `$0.00`; 5 fixtures x 3 replicas; 15 ms loopback mock; unchanged Seatbelt containment; native `/usr/bin/time -p` client+reaped CPU with floor-centisecond `[0,+20) ms` uncertainty; monotonic controller wall; cold/warm separated; excluded daemon CPU, orphan CPU, RSS, energy, disk I/O; real provider billing/tokens `N/A`.
- **Ratio distinction:** direct median ratios vs `CR-0` are `0.3079x` cold / `0.5185x` warm; paired bootstrap estimator `0.4392x` / `0.4643x` is used for materiality. `Ref-Codex` cold comparison non-significant (`CI95 [0.1749, 1.0587]`).
- **Dependency claim boundary:** active-host dependency/license verification complete on each host; full-lockfile SPDX incomplete offline, unavailable evidence explicitly retained, not reported as verified.
- **Host-load boundary:** final run host conditions differed from S0 with no same-session `CR-0` anchor; no claim about direction/magnitude of load bias.
- **FreeBSD boundary:** M1A ZFS performance is platform-local; native diagnostic is uncontained; no FreeBSD containment certification; no cross-hardware absolute performance ranking; no Round B trigger from measured evidence.
- **Durability boundary:** process `SIGKILL`, bounded partial-write/fault injection, APFS `F_FULLFSYNC`/directory barriers, FreeBSD `fsync`/ZFS `sync=standard` semantics only; **not hardware power-loss durability**.
- **Deferred/unmeasured:** simultaneous peak RSS, direct client energy (`J`), cumulative physical disk I/O, provider cache eviction, Linux behavior, hardware power-loss durability, FreeBSD OS containment runtime.

## 7. Outstanding Limitations and Requested Judgments

Known limitations carried into review:
1. FreeBSD containment unimplemented and not certified.
2. Hardware power-loss durability unverified on both platforms.
3. Linux unverified.
4. Full-lockfile SPDX evidence incomplete offline (`2` macOS / `16` FreeBSD target-specific unavailable entries; active-host verification complete).
5. Deferred RSS/energy/disk I/O; no cross-hardware ranking; `<=50/<=20 ms` stretch targets unmeasured.
6. FreeBSD diagnostic uncontained; FreeBSD evidence copies are sanitized retained records rather than independent remote binary re-hashes.

Reviewer is asked to assess whether any of these **block Phase 2 entry**, and to recommend the **smallest justified Phase 2 entry milestone**. No Phase 2 implementation or speculative infrastructure is authorized pending review.

## 8. Copyable `/review` Prompt

Copy the block below into `/review`; the owner will dispatch it to GPT-6.3 Astra. Do not invoke Astra directly.

```text
Review the Phase 1 exit package at reviews/2026-12-20-phase1-exit-review-package.md in the honk-core worktree branch phase1/m1b-honk-native (accepted macOS M1C commit 8f3c365037bdeeaa1c725203f9348d27aa8082f8; FreeBSD evidence and Phase 1 acceptance milestone committed on the same branch; canonical main clean at a703f4237d885fac7af67896570854967816b614; no push/merge).

Act as an independent adversarial reviewer for the Phase 1 exit gate. Read the review package and the live authoritative files it cites, plus ADR/0007, HANDOFF.md, bench/phase1/PHASE1_ACCEPTANCE_PACKAGE.md, bench/phase1/FREEBSD_M1C_EVIDENCE.md, bench/phase1/M1C_CERTIFICATION_CONTRACT.md, bench/phase1/M1C_REPORTING_CLARIFICATIONS.md, and the retained evidence/manifests.

Assess and report concise pass/conditional/fail findings on:
1. B1 through B5 closure (parity, recovery/crash oracle, strict-cap/thread ordering, performance measurement/baseline, strict accounting/correctness).
2. Cross-platform Candidate 1 admission on tested macOS APFS and FreeBSD 15.2/ZFS within demonstrated correctness/durability scope, Candidate 4 frozen.
3. Accounting and recovery invariants, exact PicoUsd conservation, fail-closed behavior, atomic reservations, retained liability, and real-filesystem SIGKILL recovery.
4. Benchmark methodology and claim boundaries (direct median vs bootstrap estimators, host-load claims, Seatbelt containment, uncontained FreeBSD diagnostic scope, no cross-hardware ranking, no energy/RSS/disk extrapolation).
5. ADR-0005 compliance: <10K handwritten core LOC, <1K/file, dependency allowlist/transitive audit, active-host vs incomplete full-lockfile SPDX evidence, 5 zero-tolerance invariant suites.
6. Outstanding limitations (FreeBSD containment unimplemented/not certified, physical power-loss durability unverified, Linux unverified, deferred metrics, offline SPDX gaps) and whether they block Phase 2.
7. The smallest justified Phase 2 entry milestone, with explicit scope boundaries and what must not be built.

Verify retained manifests and accepted source revisions, distinguish verified evidence from sanitized retained records, flag stale labels/claims, and identify blocking versus non-blocking findings with file/line references and smallest fixes. Do not edit files, run benchmarks, or implement Phase 2. Return BLUF verdict, blocking findings, non-blocking findings, and Phase 2 entry recommendation.
```
