# ADR-0007: Storage and Recovery Invariants, Side-Effect-Free Read Hygiene, Artifact Verification, and Out-of-Band Release Provenance

- Status: proposed
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: none

## Context and problem

Extended cross-harness forensics across seven peer systems at pinned revisions (`Pi` v0.84.2, `T3 Code` `e2f49af1`, `Codex` `d58d0e58`/`3e3cd91a`/`d2f76324`, `Claude Code` `v2.1.90`/`v2.1.274`/`v2.1.292`, `OpenCode` `d21b0790`/`33a387cd`/`v2.6.4`, `Goose` PRs `#6809`-`#8064`, and `Aider` `v0.86.0`) directly challenged three assumptions embedded in `ADR-0001` through `ADR-0006`:

1. **Naive append-only JSONL and multi-process SQLite both fail under real concurrency and crashes, and dual-store splits fail worst of all:**
   - *Naive JSONL:* Claude Code (`#52387`, `#81843`) suffered mid-line torn writes on `SIGKILL` and unsynchronized record splices (`21x` truncated splices, `3x` `}{` junctions) that permanently broke `--resume` and `jq`. Pi `v0.84.2` (`session-manager.js`) uses `appendFileSync` with no session lock and no `fsync` (while locking only auth/settings/trust via `proper-lockfile`).
   - *Multi-process SQLite WAL:* OpenCode (`#14970`, `#15188`, `#36775`, `#56282`), Goose (`#6809`, `#7429`, `#7624`), and Codex (`#30105`) hit `SQLITE_BUSY` crashes, `DEFERRED` transaction deadlocks, non-transactional migration corruption, startup handshake stalls, and page-level `SQLITE_CORRUPT` on shared/parallel filesystems. T3 Code (`#30067`, `#13684`) also hit unbounded WAL growth under long-lived readers.
   - *Dual-store split (JSONL + SQLite metadata index):* Codex (`#31433`, `#40426`, `#41614`, `#41814`) demonstrated that separating transcript files from an index DB leaves valid backed-up transcripts permanently unrestorable (`MissingSqliteMetadata`), triggers 30s startup backfill crash loops on large stores, and discards user metadata on rebuild.
2. **Read-only access is NOT automatically side-effect-free:**
   - Opening a SQLite WAL database read-only created an empty `-wal` file on Linux and Windows (T3 Code `#54895`).
   - Opening a v1/v2 Pi session file rewrote it in place (`session-manager.js:633`).
   - Read-only `git` commands triggered macOS FSEvents watcher loops without `--no-optional-locks` (Claude Code `#25750`), and read-only blob queries on a partial-clone repository expanded `.git/objects/pack/` (`34 -> 1,845` packs in our own Hermes forensics audit).
   - OpenCode startup failed on read-only config/home directories until guarded (`33a387cd`, `v2.6.4`).
3. **In-binary self-updaters and complex event-sourced projection engines carry disproportionate security and maintenance hazards:**
   - Goose (`#8064`) showed that embedding `sigstore-verification` pulled in vulnerable `rsa` crates (Marvin Attack) and hardcoding `TrustedRoot::production()` breaks upgrades after routine Fulcio/Rekor root rotation.
   - T3 Code's `Orchestrator -> EventSink -> EffectWorker` required migrations `050-061` and 24 suites to stabilize, and its mock-based persistence tests hid real storage bugs until replaced with real SQLite + Story fixtures (`#55477`).

## Constraints and requirements

- Preserve single-writer ownership, monotonic event sequencing, torn-write crash safety, and independent state recovery **without prematurely selecting** CAS-on-JSONL, SQLite, or a resident coordinator before Phase 1 prototyping.
- Prohibit dual-store authoritative state splits where a missing index renders valid conversation/usage records unusable.
- Strictly distinguish **read-only access** (refusing intended mutations) from **side-effect-free execution** (zero filesystem, WAL, lock, pack, or network side effects).
- Require end-to-end artifact digest verification (SHA-256) and out-of-band release provenance verification (no in-binary self-updater).
- Require real-storage, real-process crash and concurrency tests (no mock-only persistence suites).

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Commit prematurely to append-only JSONL + sequence CAS | Simple human-readable files (`ADR-0001`/`ADR-0002` draft assumption) | Naive JSONL fails on torn appends and concurrent splices (Claude Code `#52387`, `#81843`); choosing CAS before Phase 1 benchmarking/prototyping locks in mechanism before proving the smallest correct design. |
| Commit prematurely to shared multi-process SQLite WAL | Built-in ACID transactions and indexing | Documented `SQLITE_BUSY` storms, `DEFERRED` deadlocks, NFS corruption, unbounded WAL growth, and empty `-wal` creation on read-only open (OpenCode `#56282`, Goose `#7429`/`#7624`, T3 Code `#54895`). |
| Dual-store (JSONL transcripts + SQLite index DB) | Combines readable logs with fast SQL queries | Worst failure mode in the survey: Codex `#31433`/`#40426`/`#41614`/`#41814` proved metadata desync bricks valid backups and causes startup backfill crash loops. Rejected outright. |
| Full T3-style event-sourced `Orchestrator -> EventSink -> EffectWorker` + projection DB inside `honk-core` | Proven multi-client orchestration pattern | Disproportionate complexity for Phase 1-2 (`honk-core` `<10K` LOC budget); defer any coordinator projection layer unless Phase 3 multi-client evidence proves simpler file/process supervision insufficient. |
| In-binary Sigstore self-updater (Goose `#7818`) | Convenient single-command binary updates | Introduces crypto dependency churn and brittle hardcoded trust roots that break on key rotation (`#8064`). |

## Decision

Refine `ADR-0001`, `ADR-0002`, `ADR-0005`, and `ADR-0006` (proposed pending owner approval) with six binding invariants while deferring the concrete storage mechanism choice to Phase 1:

1. **Single authoritative store; defer concurrency mechanism to Phase 1:**
   - Prohibit dual-store authoritative splits (any optional cache/search index must be disposable and never required to open, resume, migrate, or verify state).
   - Mandate four **mechanism-agnostic invariants** per thread: (a) single-writer ownership, (b) monotonic sequence numbers, (c) framed/checksummed durable appends that survive mid-write `SIGKILL` without corrupting prior records, and (d) transactional or copy-on-write state migrations that never mutate files in place on open.
   - Defer choosing between a framed append-only log + OS lock, single-writer SQLite, or coordinator-owned log until Phase 1 prototyping compares complexity, macOS/FreeBSD behavior, and crash-test results.
2. **Independent state recovery & structural integrity:**
   - Any backed-up or copied thread store must be readable, verifiable, resumable, and exportable using only the thread's authoritative artifact(s), with zero hard dependency on external indexes or daemon metadata.
   - Recovery must deterministically handle a truncated trailing record or an orphaned `tool_use` (avoiding Claude Code `#37452`/`#52387` permanent bricking) and record the repair explicitly rather than silently dropping data.
3. **Distinguish read-only access from side-effect-free execution:**
   - Define and test **side-effect-free mode** separately from read-only tool permissions: inspection/audit/list/replay commands must produce zero disk writes (no `-wal` creation, no in-place migration rewrites, no cache/dir creation, no partial-clone lazy pack fetches, and `--no-optional-locks` on Git invocations) and zero network egress.
4. **Artifact verification & out-of-band release provenance:**
   - All persisted checkpoints, promoted `isolated_output` artifacts, remote retrieved artifacts, and release binaries must carry end-to-end SHA-256 digest verification.
   - Prohibit an in-binary self-updater in `honk` / `honk-node`. Verify release builds out-of-band (`shasum -a 256` and/or `gh attestation verify` against immutable GitHub Releases) so binaries never embed rotating trust roots or unnecessary crypto crates.
5. **Explicit dependency governance (`cargo-deny` pattern):**
   - Adopt Codex's `deny.toml` discipline: explicit SPDX license allowlist, banned-crate list, transitive dependency audit, and mandatory documented dependency path + removal condition for any temporary security-advisory exception.
6. **Real-storage crash & concurrency testing (no mock soup):**
   - Following T3 Code `#55477`, prohibit mock-only persistence tests for storage, recovery, rollback, and policy gates; require real-filesystem, real-subprocess `SIGKILL`/concurrency replay fixtures on macOS and FreeBSD.

## Rationale

Cross-harness failure evidence shows that storage corruption, lock contention, hidden read-path mutations, and migration/updater bugs account for more real operational failures than LLM loop logic. Locking down the **invariants** now while deferring the concrete storage implementation avoids premature commitment to either naive JSONL or multi-process SQLite, eliminates the proven dual-store anti-pattern, and prevents premature T3-style orchestration bloat inside `honk-core`.

## Tradeoffs and consequences

- **Makes easy:** Choosing the smallest demonstrably correct storage/locking mechanism in Phase 1 based on real macOS + FreeBSD crash tests; guaranteed recoverability of backups; honest read-only/side-effect-free guarantees; lean dependency tree.
- **Makes harder:** Leaves Phase 1 with an explicit storage-mechanism spike before locking on-disk format; bans convenient in-binary auto-update; adds real-filesystem crash-test harness work in Phase 1.
- **Unresolved questions for Phase 1:** Exact storage backend choice (framed append-only log + `flock`/atomic rename vs single-writer SQLite in rollback/non-WAL mode vs per-thread lock + append framing) and exact multi-client local attach protocol before `honk-node` exists.

## Supporting evidence

- `RESEARCH.md` section 3 (pinned cross-harness forensics across Pi `v0.84.2`, T3 Code `e2f49af1`, Codex `d58d0e58`/`3e3cd91a`/`d2f76324`, Claude Code `v2.1.90`/`v2.1.274`/`v2.1.292`, OpenCode `d21b0790`/`33a387cd`/`v2.6.4`, Goose PRs `#6809`-`#8064`, and Aider `v0.86.0`).
- Local Hermes forensics (`hermes-git-history-forensics-2026-12-19/README.md` partial-clone pack expansion; `hermes-gateway-106742-134889-2026-12-19/REPORT.md` `v0.22.1 -> v0.22.2` session deletion incompatibility).

## Verification status

`partially verified: all cited peer failure modes verified from pinned source, commits, and primary issue/PR records on 2026-12-19; honk-core Phase 1 storage spike, side-effect-free diff checks, and crash-recovery tests remain unimplemented.`

## Related decisions

- `ADR-0001`: refines Layer 3 storage from an assumed JSONL format to mechanism-agnostic single-authoritative-store invariants.
- `ADR-0002`: keeps single-writer ownership and replay invariants while deferring resident outbox/projection complexity until justified.
- `ADR-0004`: adds side-effect-free directory-diff verification to Stage S0.
- `ADR-0005`: reinforces dependency allowlist/auditing with Codex-style `deny.toml` advisory removal rules and adds real-storage crash tests to the invariant suite.
- `ADR-0006`: complements data portability and offline migration rules with independent state recovery and end-to-end artifact verification.
