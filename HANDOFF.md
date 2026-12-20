# honk-core Session Handoff

**Date:** 2026-12-20
**Current status:**
- **Discovery & ADRs (`ADR/0001`–`0007`):** Accepted on `main` (`a703f4237d885fac7af67896570854967816b614`); Milestone 1A scoped amendment recorded in `ADR/0007`.
- **Phase 0 (S0 / S1 / S2):** **CLOSED (`GO`)** per independent `gpt-6.3-astra` review (`reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md`). Full-precision Phase 0 ledger totals: `$0.0363940875` settled (`S1 $0.025455225` + `S2 $0.0109388625`) + `$0.35670853` retained historical S1 liability (`s1-9fa58c7b2ff44ffe`) = `$0.3931026175` committed vs `$3.00` ceiling.
- **Phase 1 Milestone 1A (Round A Storage Spike):** **PROVISIONALLY ADMITTED (macOS APFS ONLY)** on frozen branch `phase1/m1a-round-a-storage` (`a857455dfc69a78236376b442f9305ec0fc331b0`). Candidate 1 provisionally selected; Candidate 4 retained frozen. Native FreeBSD 15.2 / ZFS on Lando2 remains **open and unverified** (dead battery; does not block independent macOS offline work).
- **Phase 1 Milestone 1B (Native Rust `honk` Core, Layers 1–2):** **COMPLETE & `@oracle` PASS (macOS `arm64`, offline `$0.00`)** on isolated branch `phase1/m1b-honk-native` (worktree `.worktrees/m1b-honk-native`). `cancel`/`pause`/`resume`/`steer` is **explicitly deferred to Phase 2** while preserving all foundational B3/B5 recovery and accounting invariants.
- **Next Active Milestone:** **macOS-only offline Milestone 1C certification (`B4`, `B5`, `ADR-0005` CI & invariant suites)** in a fresh session. Keep FreeBSD 15.2 / ZFS certification open without blocking macOS work.

---

## 1. Phase 1 Verified Implementation State

### Milestone 1A: Round A Storage Spike (Provisional, macOS APFS Only)
- **Frozen branch / worktree:** `phase1/m1a-round-a-storage` @ `a857455dfc69a78236376b442f9305ec0fc331b0` (`.worktrees/m1a-round-a-storage`).
- **Evidence:** Honk macOS APFS Round A v1 (result SHA-256 `96c759e963fca6fa2f53c792f2f25332c7b74f3b5dfc9184f89d81bf44596f31`) and corrected v2 (result SHA-256 `85c3799766fc8f31c949d5d1e1fc218ea2879e52cd516e869ddad9c2ee7b1fba`, `11/11` B1/B2 oracle checks PASS, `@oracle` PASS). Durability evidence covers process `SIGKILL`/torn-write and `F_FULLFSYNC`/directory-barrier semantics, not verified hardware power-loss durability.
- **Provisional storage choice (`ADR/0007` scoped amendment):** Candidate 1 (ASCII-framed SHA-256 hash-chained log + external content-addressed blobs + `flock`) promoted directly into native `honk` with no generic storage abstraction and reversible format boundaries. Its subtree (`libc`, `sha2`) has no bundled C implementation or C compilation dependency (POSIX syscalls via `libc` FFI).
- **Frozen alternative:** Candidate 4 (per-thread SQLite `journal_mode=DELETE` + `BEGIN IMMEDIATE`) retained untouched at `a857455dfc69a78236376b442f9305ec0fc331b0`.
- **Unverified cross-platform scope:** Native FreeBSD 15.2 / ZFS on Lando2 remains **unverified**; no complete cross-platform admission until executed on Lando2.

### Milestone 1B: Native Rust `honk` Core (Complete & `@oracle` PASS on macOS `arm64`)
- **Isolated branch / worktree:** `phase1/m1b-honk-native` (`.worktrees/m1b-honk-native`), base implementation `0cddd7b603e8c81264c2bc587a70293ed59827c8` plus reviewed accounting/recovery hardening, integration test suite, and `ADR/0007` + `HANDOFF.md` updates.
- **Footprint (`ADR-0005` compliant):**
  - Core handwritten LOC: **`3,598`** across 9 files (`src/lib.rs` 7, `src/durability.rs` 226, `src/money.rs` 293, `src/main.rs` 300, `src/config.rs` 303, `src/http_client.rs` 366, `src/engine.rs` 481, `src/ledger.rs` 772, `src/store.rs` 850; every file `< 1,000` LOC, total `< 10K` core budget).
  - Offline integration suite: `tests/b3_b5_invariants.rs` (`1,924` LOC).
  - Release binary: `target/release/honk` (`3,292,440 B` / `3.14 MiB`, `0` warnings).
  - Dependencies: 5 direct crates (`libc 0.2`, `serde 1`, `serde_json 1`, `sha2 0.10`, `ureq 2.12` with `tls` + `native-certs`); `74` active macOS transitive crates (`87` in `Cargo.lock` incl. 13 Windows/WASI-only conditionals). Zero Tokio, zero `honk-node`, zero bundled SQLite, zero `clap`, zero `toml`, zero generic `StorageTrait`.
- **CLI surface:** `honk run`, `honk inspect`, `honk recover`, `honk ledger {status, reconcile, writeoff}`.
- **Verified offline test & review results (`$0.00` spend):**
  - `cargo test --offline` -> **`4/4` PASS**:
    1. `test_b5_exact_pico_usd_conservation_and_rounding`: checked `i128` pico-dollar (`10^-12 USD`) aggregation (`1,000 x $0.000007725 == $0.007725` exact), conservative upward ceiling rounding (`1 token/UTF-8 byte + 64` BPE bound + buffer), and strict tri-state billing (`VerifiedZero` vs `Settled` vs `Unknown`, including `reasoning_tokens == 0` guard on paid `$0.00` routes).
    2. `test_b3_six_step_real_sigkill_crash_matrix`: real compiled `honk run` killed via `SIGKILL` at every step boundary (`after_intent_before_reserve`, `after_reserve_before_dispatch`, `after_dispatch_before_receipt`, `after_receipt_before_settle`), preserving `uncertain_external_effect`, zero auto-retry, retained `InFlightReserved` liability, and idempotent `honk ledger reconcile` without redispatch.
    3. `test_b3_concurrent_cap_enforcement_backup_authority_and_writeoff`: concurrent cap race (`1` winner, `1` `budget_cap_exceeded`, zero overspend), restored backup data != renewed spend authority, revoked `allow_dispatch`/`allow_reconcile` with byte-for-byte SHA-256 `O_RDONLY` immutability for `inspect`/`ledger status`, non-capacity-restoring audited `writeoff`, and `--no-store` enforcing strict cap with `0` thread files.
    4. `test_core_blank_single_shot_multiturn_sse_escape_config_and_cli`: blank single-shot (`1 invoke = 1 HTTP request`, `0 B` system prompt, `0` tools, `0` disk writes), multi-turn byte-identical message prefix stability (`L-13`) + SSE streaming, `provider_escape` fail-closed, and strict duplicate/unknown JSON key and CLI flag rejection.
  - Independent **`@oracle` adversarial review -> `PASS`** after resolving 1 blocking finding (`conservative_prompt_tokens_upper` tightened to `1 token/UTF-8 byte + 64` slack) and 2 hardening fixes (`ledger.rs` partial-trailer/payload corruption detection; `http_client.rs` `reasoning_tokens == 0` guard), plus `PicoUsd` custom `u64`/string serde for internally tagged enums.
- **Explicit scope deferral:** Deterministic `cancel`/`pause`/`resume`/`steer` control (`ARCHITECTURE.md:156`, `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md:240`) is **explicitly deferred to Phase 2** by owner direction while preserving all foundational B3/B5 crash-recovery, single-writer, strict-cap, and `uncertain_external_effect` invariants in M1B.

---

## 2. Phase 0 Closed Evidence Summary (Archived Reference Only)

Authoritative archives live in `bench/phase0/results/` and `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md` (immutable; do not rerun or reopen):
- **Stage S0 (`2026-12-20-s0/`, `2026-12-20-s0-native-time-supplement/`, excluded `2026-12-20-s0-audit-supplement/`):** `9/9` arms (`135/135` trials PASS, `integrity_ok: true`), `2,100.04 s` idle (`0` idle egress), `1,560 s` warming positive control (`cache_ttl: "off"` disables warming). Admitted cold/warm native-time medians:
  - `CR-0`: `178.311 / 170.873 ms` wall, `30 / 35 ms` CPU
  - `Ref-Codex`: `177.651 / 165.807 ms` wall, `80 / 85 ms` CPU
  - `Ref-Pi`: `486.042 / 427.755 ms` wall, `410 / 400 ms` CPU
  - `H0-CLI`: `1,443.535 / 1,463.929 ms` wall (`1,820 / 1,815 ms` CLI-only CPU, excludes daemon)
  - `H0-Py`: `1,814.727 / 1,822.595 ms` wall, `1,750 / 1,730 ms` CPU
- **Stage S1 (`2026-12-20-s1/`, scoped success):** `430` settled calls (`$0.025455225`, exact `fireworks/spot/flex` unit-rate match, `0` unknown cost, `0` provider escapes) + `1` retained unresolved liability (`s1-9fa58c7b2ff44ffe`, `$0.35670853`). Harness defects fixed offline in `409880e`.
- **Stage S2 (`2026-12-20-s2/`):** `105/105` turns passed across 7 arms (`$0.0109388625` settled, `$0.00` unsettled), `2,100.567 s` idle (`0` idle proxy/sink events). Intended T3->T4 `360 s` pause cache-retention comparison invalidated and recorded as **unmeasured** (pause bug fixed offline in `56e976d`).
- **Deferred metrics (non-blocking for offline 1C unless claimed):** simultaneous multi-process peak RSS, direct client energy (`J`), physical disk writes, full daemon CPU, `Ref-Codex` `/v1/responses` live parity, and provider cache eviction curves.

---

## 3. Outstanding Gates & Open Work

1. **Milestone 1C: macOS-only Offline Certification (`B4`, `B5`, `ADR-0005`; next active milestone, `$0.00` spend):**
   - Mechanically recompute admitted S0 native-time baselines (`CR-0` `178.311 / 170.873 ms` wall, `30 / 35 ms` CPU) and benchmark `target/release/honk` under identical offline S0 containment (`s0_containment.sb`), mock delay, lifecycle, and `/usr/bin/time -p` measurement (reporting `<=20 ms` floor-centisecond quantization uncertainty; keep `<=50 ms / <=20 ms` strictly as unmeasured stretch targets).
   - Enforce `B5` exact-output / structural JSON fixture assertions (zero substring-in-garbage passes) and full exact usage conservation.
   - Implement mechanical `ADR-0005` enforcement checks: `<10K` handwritten core LOC, `1K`/file threshold, dependency allowlist + transitive SPDX audit, disabled-component zero storage I/O check (`--no-store`), and all 5 zero-tolerance invariant suites.
   - Independent `@oracle` verification before closing Milestone 1C.
2. **Cross-platform FreeBSD 15.2 / ZFS Gate (open, non-blocking for macOS offline 1C; blocked on Lando2 battery):**
   - Run Round A storage spike on Lando2 ZFS (`phase1/m1a-round-a-storage` @ `a857455dfc69a78236376b442f9305ec0fc331b0`, capturing dataset `sync`/`recordsize`/`compression`/pool config).
   - Build and run `cargo test` + native smoke tests for `honk` natively on FreeBSD 15.2 (`phase1/m1b-honk-native`).
   - Only promote provisional Candidate 1 selection to a full cross-platform ADR after both APFS and ZFS pass `B1`/`B2`.
3. **Deferred to Phase 2 / Phase 3 (do not start without authorization):**
   - Phase 2: `cancel`/`pause`/`resume`/`steer` contract, 4 core tools (`read`/`write`/`edit`/`exec`), explicit bounded context includes, deterministic hooks, lazy per-run MCP, `ExecutionBackend` (`Seatbelt`, `Capsicum`, `Landlock`+`bwrap`), experimental backlog (`RESEARCH.md` §5, non-committal).
   - Phase 3: Versioned JSON-RPC / HTTP+SSE, conditional zero-LLM-dep `honk-node`, brokered stateful MCP credential/socket lease isolation, thin external TUI/UI evaluation.

---

## 4. Delegation Policy & Standing Constraints

- **Deterministic first:** Use scripts, `cargo`, and direct read/search checks before inference.
- **Role split:** Lead model (`google/gemini-4-neon`) retains architecture, critical implementation (accounting, storage, recovery, containment), optimization, integration, and final verification. Delegate bounded, mechanical, disjoint-file work (tests, CI scripts, benchmark harness plumbing, doc updates) to `deepseek/deepseek-v4.1-flash-1214` via `delegate_task` (`worktree_isolation: true`) only where economical, with an explicit acceptance checklist and independent verification of all child outputs. Route adversarial security/accounting/recovery/milestone-exit checks to `@oracle` (`hermes-route oracle "..."`).
- **Worktree discipline:** Keep `main` clean; one writable worktree per writer; do not remove stale subagent worktrees without explicit owner approval.
- **Milestone exit rule:** Update `HANDOFF.md` at every milestone exit.
- **Hard stop gates (explicit owner authorization required):** No `git push`, no merge to `main`, no live paid API inference, no Phase 2 feature work, and no changes to stock Hermes (`~/.hermes/hermes-agent`, `~/.hermes/config.yaml`, specialist profiles) or live fleet hosts.
