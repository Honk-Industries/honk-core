# Independent review — honk-core Phase 0 exit / Phase 1 entry

## 1. Executive verdict

| Decision | Verdict | Basis |
|---|---|---|
| Phase 0 closure | **GO** | Sufficient evidence to establish the native implementation baseline. The incomplete measurements do not invalidate the product direction or prevent storage experimentation. |
| Phase 1 native architecture readiness | **CONDITIONAL GO** | The architecture is sound. The proposed acceptance criteria contain incorrect baseline numbers, and the accounting/recovery contract needs explicit cross-file ordering before implementation of those features. |
| Milestone 1A — Round A on Honk APFS and Lando2 ZFS | **GO** | No genuine prerequisite prevents starting the isolated Rust storage experiment. Correct the experimental contract identified below before admitting comparative results. |

**Recommended next action: proceed directly to Milestone 1A, offline, on both native targets.** Do not reopen Phase 0, dispatch another live benchmark, select a storage winner, or introduce a distributed runtime.

The principal concern is not insufficient research. It is drift between the review package, the accepted ADRs, and the archived measurements. In particular, the package materially misstates the admitted S0 performance baseline and simplifies the Round A candidates beyond what ADR-0007 specifies.

I reviewed closure commit `56e976d82467820596c3a5def959a976e874057c` and the local, uncommitted review package and reconciled documents separately.

---

## 2. Implementation blockers

### Before starting Milestone 1A

**None.** The following are gates to accepting results or implementing later functionality, not reasons to postpone writing the experimental harness.

### B1 — High: Round A currently compares underspecified and potentially inequivalent candidates

**Affected milestone:** 1A result admission and storage selection.

**References:** Review package §§3.4–3.5, lines 104–118; ADR-0007:45–64, 70–84; `BENCHMARK.md:101`.

The review package specifies a length-prefixed CRC32C log and SQLite `DELETE` **or** `TRUNCATE` with `synchronous=FULL`. The accepted ADR specifies:

- Candidate 1: ASCII-framed **hash-chained** log, external blobs, `flock`.
- Candidate 4: per-thread SQLite, **`journal_mode=DELETE`, `BEGIN IMMEDIATE`**, read-only readers and separate recovery.

CRC32C alone is not the specified sequential integrity check. Omitting blob publication and its persistence barriers would understate Candidate 1's costs. Allowing two journal modes introduces an unnecessary experimental variable.

**Smallest correction:** Implement the ADR-defined candidates. Give both identical logical events, payload retention, acknowledgment boundaries, single-writer semantics, and recovery obligations. Separate inline payload and external-blob results if necessary; do not conceal one candidate's additional publication work.

**Acceptance test:** On both hosts, replay the same deterministic workload through both candidates and compare the recovered logical event sequence, payload digests, acknowledged commit boundaries, and unresolved intents. No candidate qualifies by silently offering weaker semantics.

### B2 — High: Crash, recovery, and inspection need an explicit correctness oracle

**Affected milestone:** 1A result admission, before storage adoption.

**References:** Review package §§3.4, 3.5, 3.7; ADR-0007:47–58, 63–70.

The proposed `<=3`-operation matrix is appropriately bounded, but killing only after complete write or sync operations does not exercise every truncated-frame case. Testing immediately before and after a SQLite transaction also does not necessarily reach its internal journal transitions.

Further, the package's generic recommendation to use `?mode=ro&immutable=1` for inspection is unsafe for changing databases. SQLite explicitly skips locking and change detection in immutable mode.[1]

**Smallest correction:**

- Define the recovery oracle before timing either candidate.
- Inject deterministic partial writes for log header, payload and trailer; distinguish a truncated final record from interior corruption.
- Exercise SQLite rollback-journal interruption at meaningful internal boundaries with a narrow test-only mechanism, or explicitly document boundaries the harness cannot reach.
- Require single-writer ownership across the logical operation, not merely serialization of individual append calls.
- Use genuine read-only access for live inspection. Reserve immutable mode for demonstrably frozen snapshots. Refuse hot-journal inspection requiring recovery rather than mutating the protected source.
- Back up from a quiesced, sealed, or consistent snapshot boundary, including authoritative blobs. Do not copy a changing database file and call it a verified backup.

**Acceptance test:** At every scheduled crash point:

1. Every acknowledged event survives process restart.
2. An unacknowledged operation is either absent or present exactly once as a complete, classified event.
3. No malformed interior data is silently discarded.
4. No uncertain external operation is automatically retried.
5. Inspection either returns consistent data or explicitly refuses, with no protected-target mutation or egress.
6. Removing every disposable index does not prevent independent inspection and reconstruction.

A partial or corrupt store must not be repaired implicitly by opening it.

### B3 — High: Strict-cap and thread-store ordering is incomplete

**Affected milestone:** 1B accounting implementation, before any consequential dispatch.

**References:** Review package §3.7:125–133; ADR-0006:53–55; ADR-0007:49–56; `PRD.md:24,30–32`.

The package describes durable reservations and settlement but does not define the complete protocol when the cap spans independent thread stores.

A crash between files could otherwise produce a dispatched request with no durable thread intent, a receipt without corresponding ledger settlement, or a restored thread that incorrectly appears authorized to spend again.

**Smallest correction:** Give each authority a distinct scope:

- Thread store: authoritative execution history, intents and receipts.
- Workspace or budget-domain ledger: authoritative cap, reservations, settlement and unresolved liability.

Use one stable operation ID across both. A sufficient conservative ordering is:

1. Acquire thread ownership and validate current authority, route and pricing bounds.
2. Durably append the prepared intent.
3. Atomically reserve against all applicable caps in the ledger.
4. Dispatch only after both durable writes succeed.
5. Durably record the verified receipt.
6. Idempotently settle the ledger, releasing only verified surplus.

A crash after reservation but before a verified receipt retains the reservation. A durable receipt awaiting ledger settlement can be reconciled idempotently without redispatch. A restored thread carries data, not renewed authority.

Do not impose mandatory disk persistence on ordinary blank, uncapped, stateless execution. Conversely, `--no-store` must never disable required strict-cap accounting.

**Acceptance test:** Kill between every pair of steps, restart with concurrent workers sharing a nearly exhausted cap, replay receipts twice, restore an older thread backup, and attempt resume with revoked authority.

Require zero overspend, duplicate dispatch, duplicate settlement, automatic retry, silent liability release, and unauthorized resume. An audited write-off must not restore capacity under an unchanged cap.

### B4 — High: Phase 1C performance gates cite the wrong admitted baseline

**Affected milestone:** 1C acceptance criteria, before declaring a performance win.

**References:** Review package:70, 144–151; `RESEARCH.md:138–139`; `bench/phase0/results/2026-12-20-s0-native-time-supplement/s0_native_time_results.json`; `native_time_runner.py:904–931`.

I independently recomputed these medians from the admitted native-time trials:

| Arm | Cold wall | Warm wall | Cold CPU | Warm CPU |
|---|---:|---:|---:|---:|
| CR-0 | 178.311 ms | 170.873 ms | 30 ms | 35 ms |
| H0-Py | 1,814.727 ms | 1,822.595 ms | 1,750 ms | 1,730 ms |
| H0-CLI | 1,443.535 ms | 1,463.929 ms | 1,820 ms | 1,815 ms |
| Ref-Pi | 486.042 ms | 427.755 ms | 410 ms | 400 ms |
| Ref-Codex | 177.651 ms | 165.807 ms | 80 ms | 85 ms |

The package's `51.8 ms / 20 ms` CR-0 and `309.7 ms / 320 ms` Ref-Pi figures are **not the admitted native-time baselines**.

The admitted runner also reports floor-centisecond CPU quantization with up to 20 ms uncertainty per user-plus-system observation. A 20 ms CPU target cannot support fine-grained superiority claims with that instrument.

**Smallest correction:** Replace the package's frozen figures with admitted cold/warm measurements. Retain `≤50 ms` and `≤20 ms` only as explicitly unmeasured stretch targets, not evidence-derived gates. Keep like-for-like mock delay, lifecycle, process scope and timing boundaries.

**Acceptance test:** Derive the comparison table mechanically from the archived trial records and verify it reproduces the values above. Report uncertainty and separate wall, CPU, USD and energy. No unsupported speedup claim.

### B5 — High: Phase 1 needs stricter accounting and correctness assertions than the Python harness

**Affected milestone:** 1B accounting and 1C correctness certification.

**References:** `s1_proxy.py:425–430,621–633`; `run_s1.py:315–316`; `run_s2.py:485–486,993,1009,1023–1053`; `run_s0.py:135–163`; ADR-0003:41.

The archived evidence establishes that the Phase 0 harness worked for its scoped purpose. It is not a complete reference implementation for native accounting or correctness.

Three concrete problems:

- Per-trial decimal rounding loses precision before aggregation.
- The paid-route heuristic treats zero cost with nonzero tokens as unknown. That is conservative for the tested route, but incorrect as a universal rule for verified free/cache/local outcomes.
- `stage_passed` requires an attempted arm, not universal assertion success. The shared assertion helper accepts surrounding garbage when an expected token occurs as a substring. I exercised that condition and reproduced `(True, 'ok')`.

**Smallest correction:** Use exact decimal or suitably scaled checked integer accounting, conservative upward rounding for reservations, and explicit billing status. Separate experiment completion from correctness certification. Validate strict-output fixtures with exact text or exact structural JSON contracts where required.

**Acceptance test:** Include separately identified verified-zero, missing, malformed, negative, excessive, duplicate and interrupted usage records; prove exact conservation through aggregation. Wrong answers containing the expected substring, missing arms, and failed mandatory trials must not qualify for an efficiency win.

---

## 3. Deferred research

### Experimental validity across S0–S2

**Phase 0 is adequate for its actual decision.** `BENCHMARK.md:90–94` principally gates native implementation on containment, CR-0 correctness and billing, classification of Hermes behavior, and frozen baseline evidence. It does not require a characterized provider eviction curve or proof of distributed execution benefits.

| Evidence | Admissible conclusion | Limitation |
|---|---|---|
| S0 | Containment preflight passed; native-time supplement recorded 135/135 passing trials across nine arms. | Original polling rankings are not substitutes for admitted native-time measurements. The invalid audit supplement remains excluded. |
| S1 | Five arms completed 30/30; CR-0 provided a usable blank wire/accounting reference. | H-Prod failed startup; Ref-Pi and Ref-Codex failed the tested path. Reconciled results supersede contaminated per-trial attribution. |
| S2 | Seven arms recorded 105 distinct passing trials, 115 settled calls, no settled calls lacking attribution. | Fixture assertions are narrower than comprehensive semantic correctness or proof of no answer leakage. |
| Idle | 2,100.567 seconds observed with zero recorded idle proxy/sink attempts. | The daemons exited at 616.591–648.457 seconds. H0-Py was a newly instantiated process loaded with saved history, not the uninterrupted live-turn agent. |
| Cache retention | **Unmeasured.** | The historical pause array is empty. The corrected offline runner proves elapsed time only. |

The S2 ledger independently confirms that the gaps between the latest settled T3 update and earliest settled T4 creation were approximately **1.729, 0.193 and 1.224 seconds**, not 360 seconds.

Fireworks documents retention commonly lasting several minutes and potentially several hours depending on model, deployment and load.[2] This supports variable eviction, not a guaranteed five-minute TTL. The retrieved guide does not establish a precise LRU implementation contract. Neither fact warrants reopening Phase 0.

**Defer the following:**

- Provider eviction behavior and hostname-dependent caching until an optimization actually depends on them.
- Ref-Codex Responses support until that protocol is independently required; do not translate it to manufacture comparability.
- Direct energy, peak RSS, physical disk writes and full daemon CPU until claiming improvements in those dimensions.
- Actual power-loss testing until making a hardware durability claim.
- Round B unless Round A demonstrates a material deficiency.
- Phase 2 sandbox implementation, parallel tools, context transformations and Phase 3 distributed supervision until their existing gates.

The absence of these measurements limits claims; it does not block the storage spike.

### Translating L-01 through L-13 into requirements

The lessons register is useful, but several observations are presented more causally than the evidence supports.

| Lessons | Carry forward | Do not infer |
|---|---|---|
| L-01–L-03 | Native execution, small wire surface, explicit configuration. | Rust, a particular crate, or any competitor architecture caused the observed performance. |
| L-04–L-05, L-11 | Durable reservations, independently recoverable state, real-storage tests, disposable indexes. | SQLite WAL in the benchmark breaker determines the production thread-store winner. |
| L-06–L-10 | Blank default, no hidden inference, no speculative probes, no unrequested schemas, protocol fidelity. | A minimal instruction profile guarantees lower reasoning cost. |
| L-12 | Strict input validation, attribution, complete cost conservation; distinguish overlapping upstream intervals from summed RTT. | All benchmark attribution machinery belongs inside the native runtime. |
| L-13 | Preserve stable serialized history and avoid unsolicited volatile prefix fields. | Stable prefixes guarantee a provider cache-hit percentage or establish why a particular arm missed. |

Specific corrections to `RESEARCH.md:150`:

- H0-CLI's T2/T3 cache ratios were **62.31% and 61.90%**, not consistently above 91% throughout T2–T5.
- Ref-OC's **74.55%** is the cost of **all six T1 calls**, including the three primary requests, not the independently established cost of the three auxiliary calls alone.
- Ref-Pi's lower reasoning-token count and lower spend are observed together. Prompt wording, formatting, cache state and generation variation were not isolated sufficiently to establish the stated causal mechanism. The relevant instruction hypothesis is L-06, not L-09.
- H0-Py's minute-boundary explanation is plausible, but the captured aggregate evidence does not establish it as the exclusive cause.

Make prefix stability a deterministic serialization requirement for unchanged input. Do not make `≥90%` provider cache hits a correctness gate.

---

## 4. Optional improvements and deletions

### Minimal Rust architecture

Start with an isolated Round A executable, then one `honk` package with ordinary modules. No dynamic backend registry, runtime plugin system or mandatory library split.

- **HTTP:** Prefer an established synchronous HTTP client with TLS for the initial implementation, contingent on verified streaming, deadlines, cancellation and portability. Disable implicit retries, redirects and ambient proxy behavior. Do not handwrite an HTTP/1.1 implementation merely to remove dependencies.
- **Async:** SSE alone does not justify Tokio. Conversely, rejecting Tokio categorically before examining cancellation and transport behavior would also be premature.
- **CLI:** Manual parsing or a small parser is reasonable for a narrow command surface. Require explicit rejection of unknown, duplicate and conflicting flags. Adopt a larger parser only if it reduces actual maintenance cost.
- **Configuration:** Choose one initial format. Avoid building parallel TOML and JSON loaders without a requirement. Reject duplicate keys before lossy map conversion.
- **Governance:** Retain lockfiles, SPDX checks, dependency allowlists, transitive feature inspection and advisory exception expiry. `cargo-deny` is useful but does not alone prove the desired dependency boundaries.
- **Complexity:** ADR-0005:42–46 establishes a core budget and a 1,000-line review threshold. Do not convert the proposed 3,500-line Phase 1 figure into a correctness requirement. Reject artificial splitting and dense implementations that game the count.

Defer `honk-node`, broker abstractions, remote transports, `ExecutionBackend` implementations, task schedulers and general-purpose storage traits. Keep Phase 0 Python entirely outside the runtime.

### APFS and ZFS durability

The review package needs more precise language, not more architecture.

**APFS:** `F_FULLFSYNC` requests stronger flushing than ordinary `fsync`.[3] The package's `1–5 ms` cost is unsubstantiated here. Verify actual return values, file synchronization and parent-directory publication ordering. Do not presume every directory descriptor supports every flush operation.

For SQLite, `synchronous=FULL` and `fullfsync=ON` are separate controls. SQLite documents that `EXTRA` additionally synchronizes the directory after rollback-journal deletion in `DELETE` mode.[4] Compare effective guarantees, not similarly named settings.

**ZFS:** A synchronous ZIL commitment is not synonymous with flushing an entire transaction group. Record the actual dataset's `sync`, `recordsize`, compression and relevant pool configuration. `sync=disabled` invalidates a claimed synchronous durability comparison.[5] A large record size can affect amplification; it does not establish Candidate 1's superiority.

**Measurement:** Separate logical payload bytes, application writes, filesystem allocation change and independently attributable device writes. A directory's final size is not write amplification. Report unavailable counters as unavailable. For small workloads, avoid presenting a p99 from effectively one observation.

**Round B:** Remove the arbitrary `>5×` trigger as an automatic escalation rule. Pursue another mechanism only when a measured bottleneck materially affects an intended workload and neither simpler candidate satisfies the requirement.

### Native execution and sequencing

Native builds on Honk and Lando2 are preferable to introducing a cross-compilation project. Pin Rust/toolchain versions, build with a lockfile, record compiler, SQLite version and compile options, and run the same self-contained executable and fixtures on both hosts.

Pure Rust does not make cross-compilation automatically trivial. FreeBSD's native ABI, linker, filesystem operations and platform-specific synchronization remain relevant. A Linux musl build is not a substitute for a FreeBSD-native build.

Use this sequence:

| Milestone | Required exit evidence |
|---|---|
| **1A** | Both candidates on both native filesystems; identical workload and correctness oracle; crash, concurrency, backup and inspection results; justified selection ADR or measured reason for escalation. |
| **1B** | Blank single-call binary, explicit configuration, conservative accounting, durable intent/receipts when required, stateful execution, side-effect-free inspection and native smoke tests. Include the deterministic cancellation/pause/resume/steer contract required by `ARCHITECTURE.md:156`. |
| **1C** | Mechanical zero-tolerance suites, fixture-level correctness, exact usage conservation, scoped disabled-component checks and comparable performance results against admitted baselines. |

Replace “zero file opens” with **zero storage-related initialization or I/O when storage is disabled**. The process may legitimately load its executable, libraries or explicitly selected configuration.

Do not require a resident idle benchmark for an ephemeral CLI. Do not require live provider correctness as a substitute for deterministic offline implementation testing. Any future paid evaluation remains separately authorized.

---

## 5. Direct answers to the six unresolved questions

1. **Sync or async HTTP/TLS?** Start synchronous with a maintained client and TLS implementation. Require bounded cancellation and streaming correctness. Introduce async only if the synchronous implementation fails a concrete requirement.

2. **Unified store or separate budget ledger?** Separate authoritative scopes when budgets cross threads. One thread store plus one budget-domain ledger is compatible with ADR-0007. Use stable IDs, durable intent → reservation → dispatch → receipt → settlement, conservative recovery and no implicit retries.

3. **APFS/ZFS and read-only pitfalls?** Yes. `FULL` is not equivalent to every directory durability barrier; ZIL commitment is not a whole transaction-group flush; immutable SQLite mode is not safe for changing databases; CRC alone is not the ADR-defined hash chain; post-operation kills alone miss partial writes. Correct these within Round A.

4. **Does the unmeasured S2 gap block Phase 1?** No. It prevents retention and expiry claims, not native implementation. The same applies to hostname sensitivity, deferred energy/RSS and untested Responses compatibility.

5. **System or bundled SQLite?** Either is acceptable if explicitly governed and reproducible. Prefer the smallest maintainable native configuration that passes the same contract on both hosts. Record library provenance, version, features and patch ownership. Do not ship both paths by default.

6. **What should be removed now?** Premature async infrastructure, dynamic provider/storage registries, dual configuration formats, speculative cross-platform abstractions, daemon scaffolding, unsupported numerical hard gates, and benchmark-only machinery in production. Preserve accounting, recovery, isolation and inspection invariants.

---

## 6. Evidence and verification summary

### Independently executed

| Check | Result |
|---|---|
| `git rev-parse HEAD origin/main` | Both resolved locally to `56e976d82467820596c3a5def959a976e874057c` |
| `git diff HEAD~ HEAD --stat` | 12 files, 9,506 insertions, one deletion |
| `git diff --stat 02df539 HEAD -- bench/phase0/run_s2.py bench/phase0/test_s2_pause.py` | No differences |
| `python3 -B bench/phase0/test_s0_containment.py` | **PASS** |
| `python3 -B bench/phase0/test_s1_breaker.py` | **8/8 PASS** |
| `python3 -B bench/phase0/test_s1_harness_defects.py` | **PASS**, including fresh-archive portability |
| `python3 -B bench/phase0/test_s2_pause.py` | **PASS** — 1.344 s measured pause, 2.897 s proxy-event gap |
| SHA-256 verification of tracked result-manifest entries | S0 5/5, native supplement 3/3, S1 4/4, S2 5/5 |
| SQLite read-only `PRAGMA integrity_check` | Both ledgers `ok` |
| Final `git status --porcelain` | Clean isolated worktree |

All tests were offline. No paid benchmark inference, commits, repository edits or deployment.

### Independent ledger reconciliation

I opened both frozen databases using `mode=ro&immutable=1`, grouped reservations by status/provider, compared the stored settled and upstream cost fields, and summed individual monetary values using decimal arithmetic.

| Ledger | Settled calls | Settled USD | Retained USD |
|---|---:|---:|---:|
| S1 | 430 | $0.025455225 | $0.35670853 |
| S2 | 115 | $0.0109388625 | $0 |
| **Total** | **545** | **$0.0363940875** | **$0.35670853** |

**Total committed exposure: $0.3931026175.**

The package's `$0.036394085` settled and `$0.39310261` committed figures are not the full-precision ledger totals. The difference is immaterial to the spending ceiling but important to an architecture claiming exact conservation.

The historical S1 reservation `s1-9fa58c7b2ff44ffe` remains present and unresolved. All 545 settled entries recorded Fireworks and matching captured/upstream cost fields. This demonstrates **capture agreement**, not independent invoice verification.

S2's 23 unattributed ledger entries were rejected routes; all 115 settled entries had trial IDs.

### Verification limitations

- The exit package and final local reconciliations were readable but absent from the closure commit. The committed checkout alone does not contain the complete review package.
- The raw gitignored S1/S2 JSONL streams were unavailable in the isolated checkout. I could verify tracked reconciliations and ledger rows, not independently reconstruct every original wire event.
- Manifest agreement verifies byte consistency with the supplied manifests, not independent authenticity.
- I did not run native Rust, FreeBSD, filesystem durability or hardware power-loss experiments. Those capabilities remain unverified, as expected before 1A.
- The positive offline pause regression is real. Its negative tests exercise the helper, not a complete deliberately failed stage. I also reproduced `verify_pause_elapsed(0.1, 0.0) == True` because of the fixed 0.5-second tolerance. This is a minor future harness correction, not a Phase 0 reopening condition.

### External technical sources

1. [SQLite — URI filenames and immutable-mode semantics](https://www.sqlite.org/uri.html)
2. [Fireworks AI — Prompt caching and retention](https://docs.fireworks.ai/guides/prompt-caching)
3. [Apple — fsync and F_FULLFSYNC semantics](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html)
4. [SQLite — PRAGMA synchronous and fullfsync](https://www.sqlite.org/pragma.html)
5. [OpenZFS — Dataset properties, including sync and recordsize](https://openzfs.github.io/openzfs-docs/man/master/7/zfsprops.7.html)

---

**Final recommendation: close Phase 0 and begin Milestone 1A.** Correct the comparison contract as part of the spike, preserve every historical artifact and outstanding liability, and require the accounting and baseline corrections before their respective later gates. No further Phase 0 benchmarking is justified.