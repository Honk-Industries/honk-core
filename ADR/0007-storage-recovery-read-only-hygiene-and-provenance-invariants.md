# ADR-0007: Storage, Recovery, Side-Effect Hygiene, Artifact Integrity, and Language-Neutral Dependency Governance Invariants

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0008` in part (blocking on every uncertain effect, and the ledger as a second authority for cost)

## Context and problem

Extended cross-harness forensics at pinned revisions (`Pi` v0.84.2, `T3 Code` `e2f49af1`, `Codex` `d58d0e58`/`3e3cd91a`/`d2f76324`, `Claude Code` `v2.1.90`/`v2.1.274`/`v2.1.292`, `OpenCode` `d21b0790`/`33a387cd`/`v2.6.4`, `Goose` PRs `#6809`-`#8064`, `Aider` `v0.86.0`) and cross-disciplinary systems research (databases, VCS, filesystems, durable execution runtimes) exposed four systemic failure classes in agent storage and release tooling:

1. **Storage & concurrency traps:**
   - *Naive JSONL:* mid-line torn writes on `SIGKILL` and unsynchronized record splices permanently break resume and tooling (Claude Code `#52387`, `#81843`; Pi `session-manager.js` lacks session locking and `fsync`).
   - *Multi-process SQLite WAL:* `SQLITE_BUSY` crashes, `DEFERRED` upgrade deadlocks, non-transactional migration corruption, startup stalls, unbounded WAL growth, and page-level `SQLITE_CORRUPT` on shared/parallel filesystems (OpenCode `#14970`/`#15188`/`#36775`/`#56282`; Goose `#6809`/`#7429`/`#7624`; Codex `#30105`; T3 Code `#30067`/`#13684`).
   - *Authoritative dual-store splits (JSONL + SQLite metadata):* crash desync orphans valid transcripts, backed-up logs fail migration with `MissingSqliteMetadata`, and startup backfills crash-loop while discarding user metadata (Codex `#31433`, `#40426`, `#41614`, `#41814`).
2. **Read-only access != side-effect-free execution:** Read-only SQLite WAL opens created empty `-wal` files (T3 Code `#54895`), Pi rewrote v1/v2 sessions in place on open (`session-manager.js:633`), read-only `git` commands triggered macOS FSEvents loops without `--no-optional-locks` (Claude Code `#25750`), and read-only blob queries on a partial-clone repository triggered lazy pack fetches (`34 -> 1,845` packs in Hermes forensics).
3. **Uncertain external side effects & unverified artifacts:** Crashing after initiating an external side effect but before committing a receipt cannot be safely auto-retried; unauthenticated checksums detect accidental corruption but not tampering; in-binary self-updaters introduce crypto CVE churn and brittle hardcoded rotating trust roots (Goose `#8064`).
4. **Premature mechanism lock-in & over-engineering:** Locking on-disk format or concurrency primitives (CAS, SQLite, or a resident coordinator) before empirical macOS APFS + FreeBSD ZFS testing risks choosing the wrong complexity/durability trade-off, while adopting a full T3-style event-sourced projection engine inside Phase 1-2 core violates `ADR-0005`.

## Constraints and requirements

- Preserve single-writer ownership, monotonic sequencing, durable recovery, and independent backup recovery **without prematurely selecting** CAS, SQLite, or resident coordination.
- Prohibit authoritative dual-store splits while **permitting disposable, reconstructible indexes**.
- Explicitly distinguish **`SIGKILL` process-crash recovery** from **hardware power-loss durability** (e.g., macOS `fsync` vs `F_FULLFSYNC`, ZFS sync/ZIL, directory barrier ordering).
- Scope side-effect-free guarantees to **protected targets and external egress**, while allowing explicit caller-designated scratch/output writes.
- Require **consistent, verified backups**, **authenticated artifact digests**, **evidence-backed claims** (qualifying all unmeasured projections), and **language-neutral dependency governance**.
- Preserve all four Phase 1 experimental storage candidates and sequence benchmarking empirically (**Candidates 1 and 4 first**, then **Candidates 2 and 3** against measured baselines).

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Commit prematurely to JSONL + CAS, SQLite, or a resident coordinator | Fixes implementation shape early | Locks mechanism before measuring real `SIGKILL` recovery, write amplification, energy, and APFS/ZFS/virtiofs behavior on Honk and Lando2. |
| Authoritative dual-store (transcript files + required SQLite metadata DB) | Combines readable files with fast queries | Rejected outright: Codex `#31433`/`#40426`/`#41614`/`#41814` proved desync bricks valid backups and crash-loops startup. Reconstructible disposable indexes achieve query speed without risking authority loss. |
| Full T3-style `Orchestrator -> EventSink -> EffectWorker` projection DB in Phase 1-2 core | Proven multi-client control plane | Disproportionate core complexity (`ADR-0005`); defer unless Phase 3 multi-client evidence proves simpler supervision insufficient. |
| In-binary Sigstore self-updater (Goose `#7818`) | Single-command binary updates | Pulls vulnerable crypto deps and embeds rotating trust anchors that break old binaries (`#8064`). |
| Rely on atomic `rename(2)` or lossless DAG divergence alone for concurrent safety | Eliminates file locks | Atomic rename and lossless divergence prevent byte-level file tearing, **not** unsafe concurrent tool/budget/external-effect execution or non-POSIX/network filesystem quirks. |
| Mock-only persistence & recovery tests | Fast unit suite | Hides real crash/lock/FS defects (T3 Code `#55477`, TestBench `F-059`). |

## Decision

Adopt eight binding architectural invariants (accepted as invariants; concrete Phase 1 storage implementation intentionally deferred to empirical testing):

1. **Single authoritative store + reconstructible indexes (implementation deferred to Phase 1):**
   - Each thread has **one authoritative store** (no dual-store authoritative split). Disposable, **reconstructible indexes** (offset maps, search caches, manifests) are explicitly permitted provided deleting them causes zero data loss and full deterministic rebuild from the authoritative store.
   - Bind four **mechanism-agnostic invariants**: (a) single-writer ownership per active thread, (b) monotonic event sequencing, (c) crash-safe framed durability surviving mid-write `SIGKILL` without corrupting prior records, and (d) transactional or copy-on-write state migrations that never mutate files in place on read/open.
   - **Explicit caveat:** Atomic `rename(2)` (namespace publication, NOT a durability barrier) and lossless DAG divergence do **not** guarantee safe concurrent execution (logical/tool/budget/side-effect races remain) and do **not** guarantee universal filesystem durability semantics across APFS, ZFS, ext4, NFS, and virtiofs; durability requires explicit file and parent-directory synchronization barriers (`fsync`/`fdatasync`/`F_FULLFSYNC` per platform).
2. **Durable pre-dispatch intent, settlement receipts, authority revalidation & uncertain-effect recovery:**
   - Before executing any consequential external/mutating operation, durably record **pre-dispatch intent** (`intent_id`, `idempotency_key`, target/action, timestamp).
   - On verified completion, durably record a **settlement receipt** (`receipt_id`, status, authenticated artifact digest/handle).
   - On crash, abort, pause, or disconnect between intent and settlement receipt: (a) preserve the intent record and classify the operation explicitly as **`uncertain_external_effect` / `interrupted`**, (b) **prohibit automatic retry** of potentially non-idempotent operations, (c) **retain any associated unsettled strict-cap budget reservation** throughout uncertainty (under strict caps, an explicit owner override raises or amends the authorized cap as an audited event rather than erasing or releasing unresolved liability, which remains tracked separately until externally settled or explicitly written off; `ADR-0006`), and (d) **revalidate current authority** (both *permission to dispatch* and *permission to reconcile*) upon resume rather than trusting stale pre-crash approval (`ADR-0003`; informed by `Permission to Retry` `[PREPRINT]`).
   - **Local rewind vs external effects:** Rewinding a local workspace or conversation checkpoint reverts **only local controlled state**; it never rolls back committed or `uncertain_external_effect` external side effects, which must remain preserved in authoritative history with held reservations and explicit reconciliation.
3. **Consistent, verified backups & separation of data recovery from execution authority:**
   - Backups must capture a consistent point (quiesced, snapshot, or sealed boundary) and verify end-to-end (digest + structural replay check).
   - **Independent data recovery vs authority to resume consequential execution (reconciled from independent review):** Any backed-up or copied thread MUST be independently inspectable, verifiable, and exportable using only its authoritative artifacts, with zero dependency on external index DBs or daemon metadata. However, because a valid authenticated backup can be **stale** (lacking subsequent spending receipts or external-effect records), **resuming spending or consequential external execution from a restored copy MUST fail closed into read-only/blocked state** unless paired with current authoritative reconciliation, exclusive execution ownership, or an explicitly authorized new execution epoch with a fresh budget. Recovery must deterministically handle truncated trailing records and orphaned `tool_use` entries while recording the repair explicitly.
4. **Explicit durability tiers (`SIGKILL` vs power loss):**
   - Separate and test **process-crash (`SIGKILL`) recovery** independently from **hardware power-loss durability** (e.g., macOS `fsync` vs `F_FULLFSYNC`, FreeBSD ZFS sync/ZIL, parent-directory `fsync` ordering, drive cache barriers). Flush at consequential execution boundaries rather than per ephemeral token delta; never claim power-loss durability unless verified for the target OS/FS path.
5. **Blob publication ordering, GC safety & privacy-scoped deduplication:**
   - When storing external content-addressed payloads (`blobs/<sha256>`), enforce strict publication order: write temp file -> durability flush -> verify digest -> atomically publish blob -> **only then** commit the event referencing the digest (preventing dangling references).
   - **GC race protection (reconciled from independent review):** Garbage collection MUST NOT sweep an unreferenced published blob while its writer is still committing the referencing event (protect in-flight blobs via active writer lock, staging lease, or conservative grace window before sweeping).
   - Scope content-addressed deduplication strictly within a **single privacy/trust boundary** (e.g., per-profile/isolation domain; never globally deduplicate across isolated domains such as personal communications and general workspaces).
6. **Scoped side-effect-free read guarantees:**
   - Distinguish **read-only tool permissions** from **side-effect-free execution**. Side-effect-free inspection/audit/replay guarantees **zero mutations on protected targets** (inspected repos, thread stores, user workspaces, configs; no `-wal` creation, no in-place migration rewrites, no partial-clone pack fetches, `--no-optional-locks` on Git) and **zero external network egress**, while permitting explicit writes to caller-designated scratch/output paths.
7. **Authenticated artifact digests & out-of-band release provenance:**
   - Bind artifact integrity digests (SHA-256) to an authenticated manifest, signature, or out-of-band attestation for persisted checkpoints, promoted outputs, retrieved remote artifacts, and release binaries.
   - Prohibit in-binary self-updaters and hardcoded rotating trust roots (`Goose #8064`). Perform release provenance verification out-of-band (`shasum -a 256` / `gh attestation verify` against immutable releases).
8. **Language-neutral dependency governance & bounded systematic real-storage crash testing:**
   - Enforce an explicit dependency allowlist, SPDX license allowlist, transitive dependency audit, and mandatory documented dependency path + removal condition for any temporary security-advisory exception in **language-neutral policy terms** (implemented via Rust `cargo-deny`/`cargo-tree`, Go module/vuln checks, or equivalent depending on final Phase 1 toolchain lock).
   - Prohibit mock-only persistence/recovery suites; require real-filesystem, real-process `SIGKILL`, concurrency, backup-recovery, and **bounded systematic crash testing** (e.g., `<=3`-operation crash matrices injecting crashes after file/parent-directory persistence barriers `fsync`/`fdatasync`/`F_FULLFSYNC` and after atomic `rename(2)` namespace publication, explicitly distinguishing namespace publication from durability barriers; inspired by `CrashMonkey`/`ALICE`) on macOS and FreeBSD. **Explicit qualification:** bounded systematic crash testing improves defect discovery over ad-hoc random kills, **without implying exhaustive coverage** of unbounded state spaces, resource exhaustion, or arbitrary hardware failure modes; process-crash (`SIGKILL`) tests remain strictly distinct from hardware power-loss durability verification.
   - **Causal profiling vs energy measurement:** Causal profiling (critical-path latency/throughput estimation) is strictly distinct from direct hardware/OS energy measurement (`powermetrics`, RAPL/PMU, `proc_pid_rusage`, battery endurance); never infer energy savings from latency profiles alone.

### Preserved Phase 1 Storage Candidates & Conditional Benchmark Plan

All four candidates are preserved without premature commitment (all complexity, energy, write amplification, startup, and durability figures remain **unmeasured estimates** until Phase 1 benchmarks run on Honk APFS and Lando2 ZFS). **Conditional scope (reconciled from independent review):** Round A is mandatory; Round B is pursued **only if Round A reveals concrete measured limitations** rather than as an unconditional four-way research program:

- **Phase 1 Round A (benchmark first to establish baselines):**
  - **Candidate 1:** ASCII-framed hash-chained log + external content-addressed blobs + `flock` (minimal custom challenger; note a hash chain verifies sequential integrity, not freshness or independent authenticity).
  - **Candidate 4 (Control):** Per-thread single-writer SQLite (`journal_mode=DELETE`, non-WAL, `BEGIN IMMEDIATE`, `SQLITE_OPEN_READONLY` readers; keeping hot-journal crash recovery strictly separate from side-effect-free inspection).
- **Phase 1 Round B (conditional: evaluate only if Round A reveals measured scan, sync, or lock-portability bottlenecks):**
  - **Candidate 2:** Segmented sealed-chunk hybrid (`*.hseg` + active `tail.hlog`) + external blobs.
  - **Candidate 3:** Maildir/`jj`-inspired lock-free per-step immutable commit DAG + external blobs.

Adopt the smallest demonstrably correct candidate justified by measured Honk + Lando2 evidence; record the selection in a subsequent Phase 1 ADR.

## Rationale

Separating **binding invariants** (accepted now) from **concrete storage implementation** (empirically decided in Phase 1) prevents premature lock-in to flawed patterns while immediately guarding `honk-core` against every verified persistence, concurrency, read-mutation, uncertain-effect, and updater failure mode seen across Hermes and all seven surveyed harnesses.

## Tradeoffs and consequences

- **Makes easy:** Honest durability claims, safe recovery of uncertain external side effects, independent verified backups, scoped side-effect-free audits, privacy-isolated blob deduplication, and evidence-driven Phase 1 storage selection.
- **Makes harder:** Requires a short sequenced Phase 1 storage benchmark (Round A: Cand 1 vs Cand 4; Round B: Cand 2 & Cand 3) before locking on-disk format; prohibits convenient in-binary auto-update; adds real-filesystem crash-test scaffolding.
- **Unresolved questions (deferred intentionally to Phase 1/3):** Winning storage backend from Candidates 1-4; exact macOS `fsync` vs `F_FULLFSYNC` durability tier choice after energy measurement; exact authenticated-manifest key/signing ergonomics for local vs remote artifacts; Phase 3 brokered provider-credential injection for `honk-node`.

## Supporting evidence

- `RESEARCH.md` section 3 (pinned cross-harness forensics across Pi `v0.84.2`, T3 Code `e2f49af1`, Codex `d58d0e58`/`3e3cd91a`/`d2f76324`, Claude Code `v2.1.90`/`v2.1.274`/`v2.1.292`, OpenCode `d21b0790`/`33a387cd`/`v2.6.4`, Goose PRs `#6809`-`#8064`, and Aider `v0.86.0`) and section 4 (cross-disciplinary storage candidate analysis).
- Local Hermes forensics (`hermes-git-history-forensics-2026-12-19/README.md` partial-clone pack expansion; `hermes-gateway-106742-134889-2026-12-19/REPORT.md` `v0.22.1 -> v0.22.2` session deletion incompatibility).

## Verification status

`partially verified: all cited peer failure modes verified from pinned source, commits, and primary issue/PR records on 2026-12-19; Stage S0 OS-enforced protected-target immutability, pre/post protected-target tree SHA-256 diff hygiene, and authenticated SHA-256 artifact manifests verified on 2026-12-20 (bench/phase0/results/2026-12-20-s0/); all Phase 1 storage candidate complexity, energy, write-amplification, startup, and durability characteristics remain unmeasured pending Phase 1 Round A/B benchmarks on Honk and Lando2.` (Superseded in relevant part by the Phase 1 Cross-Platform Storage Admission scoped amendment below, 2026-12-20.)

### Scoped Amendment — Milestone 1A Round A Provisional Admission (2026-12-20)

> Superseded in relevant part by the Phase 1 Cross-Platform Storage Admission scoped amendment (2026-12-20, below) for platform scope and by the Phase 1 Exit Review Remediation scoped amendment (2026-12-20, below) for the corrupt-payload-length oracle claim.

Owner-authorized scoped amendment to the Phase 1 storage verification record; earlier accepted invariants and preserved candidates above remain unchanged.

- **Honk macOS APFS Round A provisionally admitted:** Round A v1 (result SHA-256 `96c759e9…`) and corrected v2 (result SHA-256 `85c37997…`) on isolated branch `phase1/m1a-round-a-storage` (`a857455`) are admitted **provisionally** for macOS APFS only. Corrected v2 passed `11/11` B1/B2 oracle checks (`all_oracle_passed: true`) and independent `@oracle` review PASS. Durability evidence remains `SIGKILL`/torn-write and explicit `F_FULLFSYNC`/directory-barrier scope, not verified hardware power-loss durability.
- **Provisional selection of Candidate 1:** Candidate 1 (ASCII-framed hash-chained log + external content-addressed blobs + `flock`) is provisionally selected for the Milestone 1B native `honk` implementation. The selection keeps storage-format decisions reversible and does **not** introduce a generic storage abstraction.
- **FreeBSD/ZFS verification deferred:** Native FreeBSD 15.2 / ZFS verification on Lando2 is deferred due to a dead battery. Cross-platform FreeBSD/ZFS correctness and performance remain **unverified**; this is **not** a complete cross-platform admission.
- **Candidate 4 retained as frozen evidence:** Candidate 4 (per-thread SQLite `DELETE` + `BEGIN IMMEDIATE`) is retained as frozen experimental evidence on `phase1/m1a-round-a-storage` (`a857455`) without further modification.
- **Dependency phrasing correction:** The Candidate 1 subtree (`libc`, `sha2`) has no bundled C implementation and no C compilation dependency; it invokes OS POSIX syscalls through `libc` FFI declarations.

### Scoped Amendment — Phase 1 Cross-Platform Storage Admission (2026-12-20, Owner Accepted Subject to Final Independent Exit Review)

> Superseded in relevant part by the Phase 1 Exit Review Remediation scoped amendment (2026-12-20, below) for the pending exit-review / F12 native verification status.

Owner-authorized scoped amendment recording the Phase 1 storage decision and scope boundaries; earlier accepted invariants, candidate definitions, and historical evidence remain unchanged.

- **Candidate 1 admitted as canonical storage:** Candidate 1 (ASCII-framed SHA-256 hash-chained append-only log + external content-addressed blobs + `flock`) is admitted as the canonical storage implementation on the tested **macOS arm64/APFS** and **FreeBSD 15.2 amd64/ZFS** platforms, within the demonstrated correctness and durability scope. This supersedes the provisional macOS-only limitation of the Milestone 1A scoped amendment.
- **Candidate 4 retained frozen:** Candidate 4 (per-thread SQLite `DELETE` + `BEGIN IMMEDIATE`) remains frozen as comparative evidence only; no Round B experiment and no additional storage optimization are authorized.
- **Accepted evidence:** macOS APFS Round A corrected v2 (`85c37997…`, `11/11` B1/B2 checks), FreeBSD 15.2/ZFS Round A v2 (`f158e580…`, `11/11` B1/B2 checks; `zroot` ONLINE, `sync=standard`, `recordsize=128K`, `compression=lz4`, `atime=off`), macOS M1C PASS (`bench/phase1/results/2026-12-20-m1c-macos-r2/`), and FreeBSD native build/correctness/accounting/recovery/storage evidence (`bench/phase1/results/2026-12-20-freebsd-*/`) are accepted. Independent `@oracle` FreeBSD review returned CONDITIONAL PASS with 0 blocking findings; Phase 1 exit review by GPT-6.3 Astra remains pending.
- **Durability scope preserved:** Evidence remains real-process `SIGKILL`, bounded partial-write/fault-injection, and SQLite hot-journal recovery semantics on real APFS/ZFS filesystems. **Physical hardware power-loss durability remains unverified on both platforms.**
- **Containment and platform boundaries:** **FreeBSD OS containment remains unimplemented and is not certified** (no weakening of macOS Seatbelt guarantees). **Linux remains unverified.** FreeBSD native invocation diagnostic is explicitly uncontained and not a cross-hardware performance ranking.
- **Dependency scope:** Direct dependency allowlist and active-host dependency verification are admitted on both tested hosts; full-lockfile SPDX evidence remains incomplete offline where target-specific crates are unavailable and is retained explicitly rather than treated as verified.
- **No storage abstraction:** No generic storage backend abstraction, new dependency, portability abstraction, or additional benchmark is introduced by this admission.

### Scoped Amendment — Phase 1 Exit Review Remediation (2026-12-20)

- **Restored-thread authority binding:** ledger reservations for threaded runs bind to the thread lineage (first `DispatchIntent` digest) and exact intent digest; lineage/present-intent/unresolved/breach validation runs read-only before intent append and again inside the exclusive ledger `flock` before reserving. Restored/older or simultaneously racing copies whose ledger lineage contains an intent absent from the copy fail closed (`stale_or_detached_thread`); fresh independent threads sharing a ledger remain allowed; independent read-only inspection is preserved. A snapshot taken before any first intent has no prior lineage marker (duplicate op IDs still fail at the ledger).
- **Recovery/efficiency corrections:** corrupted payload length with an intact matching trailer is refused for truncation in both thread and ledger logs; reconciliation requires exclusive ownership and exact receipt-to-intent lineage/digest binding; incomplete receipt/user-only/assistant-missing turn prefixes refuse continuation; unknown-charge replay is byte-idempotent; provider-escape responses retain reservation liability; reservation summary matches replay. The frozen Round A spike contains the same corrupt-length classification pattern; its historical results are preserved, but the broader claim that its corruption oracle ruled out this case is superseded by the production regression verified on macOS and FreeBSD.
- **Native FreeBSD corrected verification (F12):** commit `36f56e516981176fd43bbd8b864ac71792f2ae46` clean-clone native build PASS, `22/22` offline tests PASS, ADR-0005 `all_passed: true` on FreeBSD 15.2 (`bench/phase1/results/2026-12-20-freebsd-corrected-36f56e5/`). This satisfies the corrected native verification condition of Candidate 1 cross-platform admission. FreeBSD OS containment remains unimplemented/not certified; physical power-loss durability remains unverified on both platforms; Linux remains unverified.

## Related decisions

- `ADR-0001`: refines Layer 3 storage from an assumed JSONL format to mechanism-agnostic single-authoritative-store invariants.
- `ADR-0002`: preserves single-writer and independent recovery invariants without prematurely selecting CAS, SQLite, or resident coordination.
- `ADR-0003`: extends at-most-once crash handling with durable pre-dispatch intent, settlement receipts, and explicit `uncertain_external_effect` recovery.
- `ADR-0004`: adds scoped side-effect-free protected-target diff verification to Stage S0 without delaying S0.
- `ADR-0005`: generalizes dependency allowlist/auditing into language-neutral governance with documented advisory removal conditions, prohibits in-binary self-updaters, and adds real-storage crash tests.
- `ADR-0006`: complements data portability and offline migration rules with consistent verified backups, independent state recovery, and authenticated artifact digests.
