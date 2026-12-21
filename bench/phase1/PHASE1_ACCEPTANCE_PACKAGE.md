# Phase 1 Acceptance Package

- **Prepared:** 2026-12-20
- **Repository / branch:** `honk-core`, worktree branch `phase1/m1b-honk-native`; accepted macOS M1C commit `8f3c365037bdeeaa1c725203f9348d27aa8082f8`; canonical `main` clean at `a703f4237d885fac7af67896570854967816b614`.
- **Gate:** Phase 1 exit review complete and mandatory findings resolved; local commit, fast-forward integration to `main`, and push authorized after docs/artifact commit. No live paid inference, deployment, or Phase 2 implementation.
- **Benchmark inference spend:** `$0.00` across Phase 0 offline baseline, macOS M1C, and FreeBSD evidence sets. Development inference is tracked separately.

## 1. Status Matrix

| Milestone | Verdict | Owner / independent disposition |
|---|---|---|
| Phase 0 (S0/S1/S2) | **CLOSED GO** | Independent gpt-6.3-astra exit review; historical evidence immutable |
| M1A Round A storage | **ADMITTED CROSS-PLATFORM** | Candidate 1 canonical on tested macOS APFS and FreeBSD 15.2/ZFS within demonstrated correctness/durability scope; Candidate 4 frozen; no Round B |
| M1B native `honk` core | **COMPLETE & `@oracle` PASS** | 4,157 core LOC, 5 direct deps, 22/22 offline tests, macOS/FreeBSD checks |
| M1C macOS offline certification | **PASS, OWNER ACCEPTED** | B4 validity + performance acceptance, B5, ADR-0005, containment/integrity PASS; clarifications reconciled |
| M1C FreeBSD evidence set | **OWNER ACCEPTED; `@oracle` CONDITIONAL PASS** | Native build/checks/evidence valid; 0 blocking oracle findings; FreeBSD containment unimplemented/not certified; uncontained diagnostic |
| Cross-platform storage admission | **ADMITTED** | Candidate 1 admitted per ADR-0007 cross-platform amendment; Candidate 4 frozen; Linux unverified; physical power-loss unverified |
| Phase 1 exit review | **NO-GO initial -> GO after remediation** | Astra F1/F2 blockers fixed with regressions; F3-F11 fixed by Astra; F12 FreeBSD native PASS; targeted `@oracle` follow-up PASS |

## Owner Decisions (2026-12-20)

- Candidate 1 admitted as canonical storage on tested macOS APFS and FreeBSD 15.2/ZFS within demonstrated correctness and durability scope.
- Candidate 4 remains frozen as comparative evidence.
- No Round B experiment or additional storage optimization.
- macOS M1C PASS accepted; FreeBSD native build, correctness, accounting, recovery, and storage evidence accepted.
- FreeBSD containment remains unimplemented and is not certified.
- Physical power-loss durability remains unverified on both platforms; Linux remains unverified.
- DS1214 remains the primary engineering model.
- All Phase 1 acceptance remains subject to final independent Phase 1 exit review (`reviews/2026-12-20-phase1-exit-review-package.md`).

## 2. What Was Verified

### M1A storage evidence
- macOS APFS corrected v2: `11/11` B1/B2 checks, result SHA-256 `85c3799766fc8f31c949d5d1e1fc218ea2879e52cd516e869ddad9c2ee7b1fba`, `@oracle` PASS.
- FreeBSD 15.2/ZFS v2 (Lando2, `zroot` ONLINE/0 errors, `sync=standard`, `recordsize=128K`, `compression=lz4`, `atime=off`, ARC 2 GiB): frozen source hashes match manifest, existing host runner unchanged, `11/11` B1/B2 checks, result SHA-256 `f158e580da36f5b36f69b0c2d6cd5c79f57cda2034c8a4592541b25cc6d36a65`.
- ZFS measured commits: Candidate 1 lower commit p50 on all four workloads (`2.9944` vs `12.3940`, `1.1453` vs `5.8373`, `1.3103` vs `6.5758`, `5.1310` vs `10.5814 ms`); read trade-off: Candidate 1 slower inspect on `inline_4kb_1000` (`44.4268` vs `26.8543 ms`). No cross-hardware ranking; no Round B trigger.
- Durability boundary: real SIGKILL/torn-write / SQLite hot-journal process-crash semantics, explicitly not proof of hardware power-loss durability.

### M1B native core
- Post-exit-review corrected core: `4,157` physical LOC across 9 files; max `src/ledger.rs 961` `<1,000` review threshold; direct deps exact allowlist `{libc, serde, serde_json, sha2, ureq}` (existing `serde_json/raw_value` feature only; lockfile unchanged); 0 daemons; 0 privileged OS interfaces; 0 generic storage abstraction; `cancel/pause/resume/steer` deferred to Phase 2.
- Offline suite **22/22 PASS** on macOS and native FreeBSD (`36f56e5`); release binary rebuilt macOS `3,402,632 B` SHA `bdfde021…`; FreeBSD corrected binary `4,560,136 B` SHA `4e6620d8…`.

### M1C macOS (accepted, reporting clarifications reconciled)
- Final evidence: `bench/phase1/results/2026-12-20-m1c-macos-r2/`; frozen contract `bench/phase1/M1C_CERTIFICATION_CONTRACT.md` (`78c4e416…`); clarifications `bench/phase1/M1C_REPORTING_CLARIFICATIONS.md`.
- B4 measurement validity PASS; B4 performance acceptance PASS (independently admitted): honk cold/warm wall `54.903 / 88.602 ms` vs `CR-0` `178.311 / 170.873 ms`; bootstrap estimator `0.4392x`/`0.4643x` (CI95 excludes 1, material); direct median ratios `0.3079x`/`0.5185x`; CPU `0.0/0.0 ms` with floor-centisecond `[0,+20) ms` uncertainty; `<=50/<=20 ms` remain unmeasured stretch targets.
- B5 PASS: 15/15 strict assertions; exact integer PicoUsd `15 × 123,000,000 = 1,845,000,000` picos; 8/8 strict self-tests; failed attempts visible.
- ADR-0005 PASS: active-host dependency verification complete (`74` external crates macOS); full-lockfile SPDX incomplete with explicit unavailable evidence (`2` target-specific crates), `spdx_verification_complete: false`; 5/5 dedicated invariant tests.
- **Containment/integrity PASS:** Seatbelt negative preflight, zero `--no-store` runtime scratch writes, protected target unchanged, historical artifacts verified, tracked tree unchanged during run.
- Preliminary evidence `bench/phase1/results/2026-12-20-m1c-macos/` preserved untouched as provenance-only (pre-contract, superseded wrapper/checker).

### M1C FreeBSD 15.2/ZFS evidence set
- Evidence: `bench/phase1/FREEBSD_M1C_EVIDENCE.md`, `bench/phase1/results/2026-12-20-freebsd-m1a-round-a-zfs-v2/`, `bench/phase1/results/2026-12-20-freebsd-honk-m1c-8f3c365/`, manifest `bench/phase1/results/2026-12-20-freebsd-evidence-manifest.json`.
- Host: Lando2, FreeBSD `15.2-RELEASE` amd64, i5-8265U 8 threads, 8 GiB; AC online, battery charging 69%; rustc/cargo `1.98.1` x86_64-unknown-freebsd; clang `21.1.8`; no sudo/package install/OS configuration/Hermes deployment.
- **Native `honk` from accepted commit `8f3c365`:** `cargo build --release --locked` PASS (`46.81 s`), binary `4,439,192 B` SHA-256 `d1090bc540e6ef1cfd662345a7fc95e6313939ac76f97446e2041db7b592d7eb`; `cargo test --offline` 7/7 PASS; ADR-0005 checker `all_passed: true` (5/5 dedicated tests, LOC/deps checks); clean git status. Cargo fetched missing crate sources into user cargo cache; no OS packages installed or OS configuration changed.
- Uncontained invocation diagnostic: 15/15 strict/wire/billing pass, cold/warm wall `21.606/23.220 ms`, CPU `0.0/0.0 ms` floor `[0,+20) ms`; explicitly uncontained and not comparable to macOS Seatbelt-contained M1C or a cross-hardware ranking.
- **Portability changes required: none.** Accepted macOS source, Cargo.toml/Cargo.lock, and behavior unchanged; no portability defect found.
- Dependency differences: lockfile 87 external crates both; active-host external macOS 74 vs FreeBSD 70, shared 69; macOS-only `bitflags 2.13.2`, `core-foundation 0.9.4`, `core-foundation-sys 0.8.7`, `security-framework 2.11.1`, `security-framework-sys 2.17.0`; FreeBSD-only `openssl-probe 0.1.6`. Full-lockfile SPDX incomplete offline on both (macOS 2 unavailable, FreeBSD 16 unavailable target-specific); active-host verification complete on each.
- **F12 corrected native verification:** commit `36f56e5` clean clone on FreeBSD 15.2 build PASS (`42.39 s`), **22/22 tests PASS**, checker `all_passed: true` (LOC 4,157, max 961, active-host 70 external crates), artifacts at `bench/phase1/results/2026-12-20-freebsd-corrected-36f56e5/`. Historical `8f3c365` performance/evidence retained separately; no benchmark rerun.

## 3. Independent Review Disposition

- macOS M1C: targeted pre-execution `@oracle` READY (0 blocking); final `@oracle` PASS (0 blocking; no reruns). Reporting clarifications reconciled after owner acceptance without rerun.
- FreeBSD M1C: `@oracle` **CONDITIONAL PASS**, 0 blocking findings, no rerun required; scoped cross-platform Candidate 1 recommendation with Candidate 4 frozen; no Round B trigger. Path-hygiene correction applied and manifest regenerated; stale static macOS-only platform labels corrected in current checker with historical report/artifacts retained; retained sanitized remote records are not independent remote binary re-hashes; FreeBSD diagnostic uncontained; durability remains process-crash-only.
- Phase 1 exit review (GPT-6.3 Astra): archived verbatim in `reviews/2026-12-20-phase1-exit-review-gpt-6.3-astra.md`. Initial NO-GO found F1 restored-thread authority and F2 strict-cap upper bound open, while fixing F3-F11 in an isolated reviewer patch. DS1214 recovered/applied all changes, implemented F1/F2, resolved two `@oracle`-identified sub-defects (URL userinfo loopback bypass; lineage TOCTOU outside ledger lock), and obtained targeted `@oracle` follow-up **PASS**. F12 corrected native FreeBSD verification passed. Disposition table: `reviews/2026-12-20-phase1-exit-review-remediation.md`. No unresolved blocking findings remain.

## 4. Residual Limitations / Deferred Work

- FreeBSD OS containment (`Capsicum`/equivalent) not implemented; Phase 2 `ExecutionBackend` scope.
- Hardware power-loss durability not tested on either platform; APFS `F_FULLFSYNC` vs FreeBSD `fsync` semantics differ and are recorded honestly.
- Simultaneous peak RSS, direct client energy (`J`), cumulative physical disk I/O, and provider eviction behavior remain deferred/unmeasured.
- Full-lockfile SPDX verification incomplete offline where target-specific crates are not cached; active-host license verification complete; unavailable evidence retained explicitly.
- ZFS observations depend on `sync=standard`, `recordsize=128K`, `compression=lz4`, ARC 2 GiB; cross-hardware absolute performance not ranked.
- Cross-platform storage selection is recorded in the `ADR/0007` Phase 1 Cross-Platform Storage Admission and exit-review amendments; no merge/push performed yet at package time.
- Live strict-cap dispatch is unavailable on external provider routes until a defensible provider-enforced billing envelope contract exists; loopback/local strict caps preserve overruns as durable `AccountingBreach`. Pre-first-intent backups have no lineage marker; ledger duplicate-op rejection still blocks replay.
- Phase 2 items (`cancel/pause/resume/steer`, tools, context transforms, hooks, MCP, execution backends) remain unauthorized/unstarted; recommended smallest entry slice only (read-only single-tool bounded worker).

## 5. Artifact Index (integrity)

- `bench/phase1/M1C_CERTIFICATION_CONTRACT.md` — frozen macOS contract (`78c4e416…`).
- `bench/phase1/M1C_REPORTING_CLARIFICATIONS.md` — owner-requested reporting clarifications.
- `bench/phase1/results/2026-12-20-m1c-macos-r2/` — accepted macOS M1C results + manifest; preliminary `.../2026-12-20-m1c-macos/` preserved untouched.
- `bench/phase1/FREEBSD_M1C_EVIDENCE.md` — FreeBSD evidence summary + oracle disposition.
- `bench/phase1/results/2026-12-20-freebsd-m1a-round-a-zfs-v2/` — frozen M1A host-runner results + env/meta/source verification.
- `bench/phase1/results/2026-12-20-freebsd-honk-m1c-8f3c365/` — FreeBSD build/test/checker/diagnostic/dependency-diff artifacts.
- `bench/phase1/results/2026-12-20-freebsd-evidence-manifest.json` — SHA-256/size manifest for tracked sanitized FreeBSD artifacts.
- `bench/phase1/results/2026-12-20-freebsd-corrected-36f56e5/` — F12 corrected native FreeBSD verification + manifest.
- `reviews/2026-12-20-phase1-exit-review-gpt-6.3-astra.md`, `reviews/2026-12-20-phase1-exit-review-remediation.md` — archived exit review and finding dispositions.
- `scripts/check_adr0005.py`, `tests/b3_b5_invariants.rs`, `bench/phase1/certify_m1c.py` — accepted tooling/tests committed in `8f3c365`; exit-review corrections in `36f56e5`.

## 6. Owner Decisions Recorded / Remaining Gate

Owner decisions accepted 2026-12-20:

1. Candidate 1 admitted as canonical storage on tested macOS APFS and FreeBSD 15.2/ZFS within demonstrated correctness and durability scope; Candidate 4 remains frozen comparative evidence; no Round B or additional optimization.
2. macOS M1C PASS accepted; FreeBSD native build, correctness, accounting, recovery, and storage evidence accepted.
3. FreeBSD containment remains unimplemented and is not certified; physical power-loss durability remains unverified on both platforms; Linux remains unverified; DS1214 remains the primary engineering model.
4. Final gate: independent Phase 1 exit review by GPT-6.3 Astra (`reviews/2026-12-20-phase1-exit-review-package.md`) **completed**; mandatory corrections resolved and independently verified (`reviews/2026-12-20-phase1-exit-review-remediation.md`). Phase 1 closure/publication authorized; Phase 2 implementation still requires explicit owner start of the recommended bounded entry milestone.
