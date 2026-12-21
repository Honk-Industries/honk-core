# FreeBSD 15.2 / ZFS Certification Evidence (Milestone 1C Cross-Platform Set)

- **Date:** 2026-12-20
- **Host:** Lando2, ThinkPad L590, Intel i5-8265U (4C/8T), 8 GiB, FreeBSD `15.2-RELEASE` (`releng/15.2-n286809-188a89823921`, GENERIC, amd64), ZFS `zroot` ONLINE / 0 errors.
- **Scope:** Native FreeBSD 15.2 / ZFS evidence set separate from accepted macOS M1C. No sudo, package installation, OS configuration changes, Hermes deployment, paid inference, or source changes to accepted `honk` code.
- **Benchmark inference spend:** `$0.00` (loopback mock only).
- **Artifact locations:** `bench/phase1/results/2026-12-20-freebsd-m1a-round-a-zfs-v2/`, `bench/phase1/results/2026-12-20-freebsd-honk-m1c-8f3c365/`, manifest `bench/phase1/results/2026-12-20-freebsd-evidence-manifest.json`.

## 1. Host, Toolchain, Power, ZFS Preflight

- Toolchain: `rustc 1.98.1` (`x86_64-unknown-freebsd`), `cargo 1.98.1`, FreeBSD clang `21.1.8`, `shasum`/`sha256sum` available.
- Power: AC line online (`hw.acpi.acline=1`), battery charging, remaining capacity `69%` (live preflight captured; host previously recovered from dead battery).
- ZFS properties: datasets `zroot/home`, `zroot/tmp`, `zroot/ROOT/lando2-w1` all `sync=standard`, `recordsize=128K`, `compression=lz4`, `atime=off`, `primarycache=all`, `secondarycache=all`, `logbias=latency`; `zpool status` ONLINE, scrub 0 errors; `arc_max=2 GiB`, `arc_min=256 MiB`. `sync=disabled` not used.

## 2. M1A Round A v2 on Native FreeBSD ZFS

- **Frozen source:** `phase1/m1a-round-a-storage` @ `a857455dfc69a78236376b442f9305ec0fc331b0`; source hashes verified identical to `exp/round-a-storage/results/v2-corrected/v2_sha256_manifest.txt`.
- **Runner:** existing `exp/round-a-storage/run_host_round_a.sh` unchanged on FreeBSD/extracted isolated copy, work dir on `zroot/home` dataset.
- **Result:** `all_oracle_passed: true`, **11/11** B1/B2 oracle checks pass, including cross-candidate parity, 10/10 real-SIGKILL post-barrier matrix, Candidate 1 partial header/payload/trailer cuts, Candidate 4 real hot-journal SIGKILL, interior corruption/dangling blob rejection, concurrency/immutability/backup parity, `--no-store` zero storage I/O, duplicate `op_id`, malformed/truncated header classification, overflow-length no-panic, and dangling blob both candidates.
- **Sync:** `fsync(2)` file sync primitive; directory sync outcome `fsync`. SQLite 3.46.0, `journal_mode=delete`, `synchronous=3`, `fullfsync=1`.
- **Durability boundary:** process `SIGKILL`/torn-write page-cache semantics only, not verified hardware power-loss durability.
- **Result artifact:** `round_a_results.json` SHA-256 `f158e580da36f5b36f69b0c2d6cd5c79f57cda2034c8a4592541b25cc6d36a65`; M1A experimental binary SHA-256 `8e464ce6af69be668f6271ada4ab6465e1f18735840da60fc6f067aee5ee6568` (`2,808,072 B`).
- **ZFS performance (this host/filesystem only; not a cross-hardware ranking):**
  - `single_commit_cold_10`: Cand 1 commit p50 `2.9944 ms` vs Cand 4 `12.3940 ms`; inspect p50 `0.1264` vs `0.5474 ms`.
  - `inline_4kb_100`: Cand 1 commit p50 `1.1453 ms` (p95 `1.3799`) vs Cand 4 `5.8373 ms` (p95 `7.0169`); inspect `4.0210` vs `2.3817 ms`.
  - `inline_4kb_1000`: Cand 1 commit p50 `1.3103 ms` (p95 `1.5392`) vs Cand 4 `6.5758 ms` (p95 `7.2981`); inspect `44.4268` vs `26.8543 ms`.
  - `extblob_64kb_100`: Cand 1 commit p50 `5.1310 ms` (p95 `6.7772`) vs Cand 4 `10.5814 ms` (p95 `13.0329`); inspect `32.8961` vs `33.3085 ms`.
  - ZFS compression (`lz4`), `recordsize=128K`, and `sync=standard` affect allocated-byte observations; `dir_allocated_bytes` is not direct device write amplification.
  - Measured trade-off: Cand 1 lower commit latency on all four ZFS workloads; Cand 1 inspect slower on large inline logs (`inline_4kb_1000` `44.43` vs `26.85 ms`) and comparable on external blobs; no material bottleneck justifying Round B escalation.

## 3. Native `honk` Build and Checks on FreeBSD

- **Accepted revision:** `8f3c365037bdeeaa1c725203f9348d27aa8082f8` (macOS M1C owner-accepted commit) cloned in isolated FreeBSD git checkout; clean `git status` before/after.
- **Build:** `cargo build --release --locked` PASS (`46.81 s` clean build). Release binary `target/release/honk` `4,439,192 B`, SHA-256 `d1090bc540e6ef1cfd662345a7fc95e6313939ac76f97446e2041db7b592d7eb`. **No source portability changes required**; accepted macOS source and Cargo.lock unmodified. Cargo resolved/downloaded missing crate sources into the user cargo cache; no OS packages were installed and no OS configuration changed.
- **Correctness/accounting/recovery checks:** `cargo test --offline` PASS **7/7** (`0` failed; test execution `0.31 s` after compile): exact PicoUsd conservation/rounding/tri-state billing; real SIGKILL crash matrix; concurrent strict-cap/backup authority/writeoff; blank single-shot/multi-turn/SSE/escape/strict config+CLI; dedicated idle/unsolicited inference; dedicated `--no-store` zero storage I/O; dedicated fail-closed policy/config/CLI. Doc-tests `0`.
- **Complexity/dependency checker:** `python3 scripts/check_adr0005.py` PASS `all_passed: true` on `x86_64-unknown-freebsd`: core `3,598` physical LOC (`3,218` code) / 9 files, max `src/store.rs 850` `<1,000`; direct dependency allowlist exact (`libc, serde, serde_json, sha2, ureq`), `0` disallowed/banned; `70` active-host external crates, `87` lockfile external crates; `71` SPDX verified, `0` non-permissive, `16` target-specific offline-unavailable crates explicitly retained (macOS/Windows/WASI target crates), `spdx_verification_complete: false`; 5/5 distinct dedicated invariant tests executed individually (`--exact`, exactly 1 pass each). The historical FreeBSD report retains the accepted checker's stale macOS-only `verified_target_platforms` label; the current checker labels macOS APFS and FreeBSD 15.2/ZFS verified with Linux unverified and explicit scope notes; historical artifact retained unchanged.
- **Native FreeBSD uncontained invocation diagnostic:** `15/15` fixtures pass strict assertions, wire hygiene (1 mock POST / 0 sink / 0 B system / 0 B tools), and exact synthetic PicoUsd conservation `15 × 123,000,000 = 1,845,000,000`; wall medians cold `21.606 ms` / warm `23.220 ms`; reported CPU `0.0 / 0.0 ms` with `/usr/bin/time -p` floor-centisecond uncertainty `[0,+20) ms`. **Scope limitation:** uncontained local diagnostic reusing accepted mock server/fixtures; no FreeBSD Seatbelt/Capsicum confinement harness exists at this milestone, so this is **not** comparable to macOS Seatbelt-contained M1C numbers and **not** a cross-hardware harness ranking.

## 4. Platform-Specific Limitations

- FreeBSD OS containment (`Capsicum` or equivalent) is not yet implemented (`ExecutionBackend` deferred to Phase 2); FreeBSD checks/publication use native process/filesystem behavior, not seatbelt containment.
- FreeBSD native diagnostic is uncontained; macOS M1C Seatbelt preflight and containment guarantees were not weakened or reinterpreted for FreeBSD.
- FreeBSD full-lockfile SPDX remains incomplete offline (`16` target-specific unavailable evidence entries); all `70` active-host crates verified permissive.
- Hardware/OS/filesystem differences (i5-8265U vs Apple Silicon M5 Pro, ZFS with `lz4`/`recordsize=128K`/ARC=2 GiB vs APFS) preclude absolute cross-platform performance ranking; performance observations are reported per platform only.
- Simultaneous peak RSS, client energy (`J`), cumulative physical disk I/O, and hardware power-loss durability remain unmeasured/deferred.

## 5. Dependency Differences vs Accepted macOS M1C

- Lockfile external crate inventory identical: `87` crates.
- Active-host external crates: macOS `74`, FreeBSD `70`; shared `69`.
- Active only on macOS (`5`): `bitflags 2.13.2`, `core-foundation 0.9.4`, `core-foundation-sys 0.8.7`, `security-framework 2.11.1`, `security-framework-sys 2.17.0` (native TLS certificate store path).
- Active only on FreeBSD (`1`): `openssl-probe 0.1.6` (rustls native certificate path).
- Active-host dependency verification complete on each host; full-lockfile SPDX verification remains incomplete offline on both hosts with unavailable evidence explicitly retained (`2` macOS, `16` FreeBSD target-specific crates). See `dependency-diff-vs-macos.json`.
- No portability defect observed; no new dependency introduced; direct dependency allowlist unchanged.

## 6. Cross-Platform Storage Admission (Owner Accepted Subject to Exit Review)

- M1A Round A v2 passes `11/11` B1/B2 checks on both accepted macOS APFS (`85c37997…` v2 artifact) and native FreeBSD 15.2/ZFS (`f158e580…`).
- **Owner decision (2026-12-20):** Admit **Candidate 1 (ASCII-framed SHA-256 hash-chained log + external content-addressed blobs + `flock`) as canonical storage on tested macOS APFS and FreeBSD 15.2/ZFS**, within demonstrated correctness/durability scope; retain Candidate 4 frozen as comparative evidence; no Round B or additional storage optimization. Recorded in `ADR/0007` Phase 1 cross-platform amendment, subject to final independent Phase 1 exit review.
- Carry forward measured trade-off (Candidate 1 slower read/inspect on large inline logs, faster commits on both filesystems) and durability boundary (process-crash/torn-write only, not hardware power-loss durability). No Round B trigger from measured evidence.

## 7. Independent Review Disposition

- `@oracle` review of the FreeBSD evidence set and cross-platform storage recommendation: **CONDITIONAL PASS**; **0 blocking findings**, no benchmark rerun required.
- Oracle-accepted scope: evidence supports scoped admission of Candidate 1 on tested macOS APFS and FreeBSD 15.2/ZFS configurations with Candidate 4 frozen; no Round B trigger; not a hardware power-loss or FreeBSD containment certification.
- Non-blocking review points reconciled: path-hygiene fragments removed from tracked FreeBSD artifacts and manifest regenerated (no experiment rerun); accepted checker's static macOS-only platform label corrected in current checker with historical report/artifacts retained unchanged; retained sanitized host records are not an independent remote binary re-hash; FreeBSD diagnostic remains explicitly uncontained; full-lockfile SPDX incomplete offline; SIGKILL/torn-write tests remain process-crash/page-cache evidence, not hardware power-loss durability.
- Cross-platform storage admission was accepted by the owner on 2026-12-20 and is recorded in `ADR/0007`; final independent Phase 1 exit review completed and mandatory corrections were resolved (`reviews/2026-12-20-phase1-exit-review-remediation.md`).
- **Historical spike qualification (F3):** the frozen M1A Candidate 1 log parser contains the same corrupt-length-with-intact-trailer classification pattern found in production; spike results are preserved as historical evidence, but the broader claim that its corruption oracle ruled out this case is superseded. Production thread/ledger recovery now refuses truncation when an intact matching trailer contradicts a damaged length, verified by macOS and FreeBSD regressions.

## 8. F12 Corrected Native Verification (Post-Exit-Review)

- **Revision:** `36f56e516981176fd43bbd8b864ac71792f2ae46` clean clone on Lando2 FreeBSD 15.2.
- **Results:** `cargo build --release --locked --offline` PASS (`42.39 s`); `cargo test --offline --locked` **22/22 PASS**; `scripts/check_adr0005.py` `all_passed: true` (core LOC `4,157`, max `src/ledger.rs 961`, 5 direct allowlisted deps, active-host 70 external crates, 87 lockfile, SPDX 71 verified / 16 unavailable retained, 5/5 distinct invariant tests).
- **Corrected binary:** `4,560,136 B`, SHA-256 `4e6620d807816f2e40cb86bc54704099de7e73796fa3801b24cdba1c9d655021`.
- **Artifacts:** `bench/phase1/results/2026-12-20-freebsd-corrected-36f56e5/` with manifest; historical `8f3c365` artifacts preserved unchanged. Correctness verification only; no benchmark rerun.
