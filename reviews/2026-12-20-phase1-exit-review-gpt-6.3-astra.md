# Independent Phase 1 exit review

**BLUF: NO-GO for Phase 1 closure and publication.** The historical benchmark results reproduce, and Candidate 1 remains a reasonable storage choice. However, I independently reproduced two mandatory-gate failures that remain open after remediation: **a stale restored thread can dispatch while its original has an unresolved external effect, and a configured hard cap can be exceeded by a successful request.**

I implemented and tested focused corrections in the isolated reviewer worktree. No benchmark reruns, paid inference, commits, merges, or pushes.

## 1. Gate verdicts

| Gate | Initial | Post-remediation |
|---|---|---|
| Phase 1 closure | **NO-GO** | **NO-GO** |
| Candidate 1 canonical storage admission | CONDITIONAL GO | **CONDITIONAL GO**, pending corrected native verification |
| Phase 2 implementation entry | NO-GO | **NO-GO** until mandatory corrections pass |
| Unrestricted real-world tool execution | NO-GO | **NO-GO** |

Candidate 4 should remain frozen. I found no justification for Round B, a storage redesign, or another certification framework.

## 2. Reviewer remediation handoff

The reviewer worktree is isolated on `hermes-subagent/subagent-sa-0-0abdb42f`, based on the exact requested commit.

**DS1214: preserve the patch immediately.** I stored the complete uncommitted diff as a Git blob in the shared object database so it remains recoverable independently of worktree cleanup.

- Git patch blob: `8e7a1588fdb948c4c4eb625659704d0642a27b27`
- Patch SHA-256: `53d35b1de7db713961940252817b6d37ad0c1107560985aec9f4aeae186b1832`
- Seven modified files, 486 additions, 32 deletions.
- Verified the retained blob digest and reverse application against my modified checkout.

From the originating worktree, after confirming `HEAD` and ownership:

```bash
git cat-file blob 8e7a1588fdb948c4c4eb625659704d0642a27b27 | shasum -a 256
git cat-file blob 8e7a1588fdb948c4c4eb625659704d0642a27b27 | git apply --check
git cat-file blob 8e7a1588fdb948c4c4eb625659704d0642a27b27 | git apply
```

Do not apply twice if the originating session already recovered the reviewer changes.

## 3. Mandatory findings

References in the initial findings below refer to the pinned `d956048` source unless otherwise stated.

### F1. Critical — restored threads can resume unauthorized execution

**Disposition: OPEN BLOCKER — B3, ADR-0007, Phase 1 exit.**

`src/engine.rs:128-166,233-244`; `tests/b3_b5_invariants.rs:1052-1141`; `ADR/0007:49-56`.

The restored-backup test verifies rejection of a previously reserved operation ID and rejection when insufficient budget remains. Neither establishes that the restored transcript is current or authorized to continue.

I exercised the real CLI against a loopback mock:

| Operation | Result | Cumulative mock POSTs |
|---|---:|---:|
| Complete first turn, retain backup | Exit 0 | 1 |
| Original thread: kill after dispatch, before receipt | SIGKILL | 2 |
| Older backup: new operation ID, same ledger, ample budget | **Exit 0** | **3** |

This still reproduces after the reviewer changes. The restored copy can continue even though the original has an unresolved external effect. Local `flock` protects the directory, not the logical thread across copies.

**Smallest sufficient correction:** bind execution authority to the current logical thread lineage and authoritative budget domain. Reject stale or detached execution when the current authoritative state cannot be established. Preserve independent read-only inspection. Add a regression using the preceding three operations with sufficient remaining budget and require exactly two POSTs.

Do not equate the new operation ID, copied lockfile, valid hash chain, or positive remaining budget with renewed execution authority.

### F2. Critical — the strict cap is not a demonstrated upper bound

**Disposition: OPEN BLOCKER — B3/B5, ADR-0006 §4.**

`src/config.rs:74-99,189-212,233-246`; `src/engine.rs:110-118,168-207,363-374`; `src/ledger.rs:394-418,630-675`; `ADR/0006:53-55`.

The byte-count estimate plus framing slack is a local estimate. It does not establish a provider-enforced ceiling covering prompt transformations, cache charges, hidden reasoning, service tiers, or other billable components. Neither `max_tokens` nor a percentage buffer proves those guarantees. The free/local assertion is also a configuration flag rather than independently established billing evidence.

I reproduced the following **after** remediation with a loopback mock:

| Item | Observed |
|---|---:|
| Configured hard cap | `$0.000020` |
| Reservation | `20,000,000` picos |
| Mock charge | `$0.000100` |
| Command outcome | **Exit 0** |
| Ledger settled and committed | **`$0.000100`** |

The settlement faithfully recorded the reported charge, but the hard cap had already been breached. The `10×` sanity threshold does not enforce the reserved maximum. Excessive-cost classification can also retain only the original reservation when the reported exposure is larger.

I corrected the narrower case in which a paid route with entirely zero pricing bounds reserved nothing. That does not solve the general problem.

**Smallest sufficient correction:**

1. Restrict strict-cap dispatch to demonstrably bounded routes. If no live route possesses the necessary guarantee, reject live strict-cap dispatch rather than advertising a guarantee based on local estimates.
2. Establish explicit upper bounds for the complete billable envelope, including provider transformations and exclusions.
3. Detect and durably surface reservation overruns as accounting breaches; preserve actual reported financial exposure and stop further spend pending reconciliation. Never clip actual charges to the reservation.
4. Verify zero-price, underbounded, transformed-prompt, malformed-usage, overrun, uncertain-response, and subsequent-dispatch refusal cases against local mocks.

Ordinary provider usage capture remains distinct from strict budget enforcement.

### F3. High — recovery can truncate committed records after a corrupted length

**Disposition: FIXED AND VERIFIED locally; native FreeBSD verification pending — B2/B3.**

`src/store.rs:617-672`; `src/ledger.rs:280-326`; frozen `exp/round-a-storage/src/cand1_log.rs:527-587`.

A corrupted but parseable payload length pointing beyond EOF was treated as a torn payload without checking whether the claimed frame's complete trailer already existed. Explicit recovery could then discard that frame and subsequent committed frames.

My two-record regression failed first on the ledger and, after its correction, independently failed on the thread log.

**Correction:** refuse truncation when an intact matching trailer contradicts the purportedly incomplete payload. The regression verifies refusal and byte preservation for both files.

The historical spike contains the same classification pattern. Preserve its results, but supersede any claim that its existing corruption oracle ruled out this case. The new production regression is necessary on FreeBSD.

### F4. High — operation ID alone could settle an unrelated reservation

**Disposition: FIXED AND VERIFIED locally; broader authority problem remains F1 — B3.**

`src/engine.rs:440-473`; `src/store.rs:53-75`; `src/ledger.rs:58-67`.

A receipt from a different budget domain could settle a matching operation ID in another ledger, including a stateless reservation. The original reconciliation path did not check `thread_ref`, the associated intent, or the dispatch attempt.

**Correction:** threaded intents now include an issuance timestamp and random attempt nonce. The ledger binds to the serialized intent digest. Reconciliation validates the adjacent intent, frame identities, and exact reservation binding. Aborted pre-reservation attempts cannot alter another reservation. Legacy path-only records remain inspectable but do not silently acquire reconciliation authority.

The foreign-receipt regression failed before remediation and passes afterward.

**Boundary:** this binding protects against accidental cross-attempt reconciliation. It is not authentication against a hostile writer controlling authoritative artifacts. DS1214 should review the new record semantics and document the legacy behavior before integration.

### F5. High — missing tokens could manufacture verified-zero billing

**Disposition: FIXED AND VERIFIED — B5.**

`src/http_client.rs:149-171`.

The paid-route zero-cost branch substituted zero for absent or malformed token fields. A response containing only `{"cost":0}` became `VerifiedZero`.

**Correction:** require explicit valid prompt and completion counts, reject malformed supplied breakdowns and inconsistent cached-token counts, and classify ambiguous evidence as `Unknown`.

### F6. High — exact arithmetic was undermined by JSON numeric conversion

**Disposition: FIXED AND VERIFIED — B5.**

`src/money.rs:199-204`; `src/http_client.rs:268-288,326-352`; `Cargo.toml:19`.

Checked integer aggregation was sound once the number reached `PicoUsd`. However, ordinary `serde_json::Value` numeric decoding could lose information before decimal validation.

A raw wire cost of `0.000100000000000000001` was accepted as exactly `100000000` picos.

**Correction:** preserve the original numeric token using the existing `serde_json` crate's `raw_value` feature. Reject duplicate JSON keys and classify unrepresentable precision as unknown. No new crate or lockfile change.

### F7. High — incomplete SSE and malformed successful responses were accepted

**Disposition: FIXED AND VERIFIED — B3/B5.**

`src/http_client.rs:278-285,316-352`.

The SSE parser ignored malformed data and did not require stream completion. A prematurely terminated stream containing a partial answer and usage produced a successful settlement. Missing ordinary JSON assistant content also became a successful empty answer.

**Correction:** reject malformed frames, in-band errors, ambiguous multiple usage objects, missing assistant content, and SSE streams lacking `[DONE]` or content. Failures retain reservation liability. Regression covers six response cases using the local mock.

### F8. High — receipt publication and conversation publication are separable

**Disposition: FIXED AND VERIFIED for fail-closed continuation — B2/B3.**

`src/engine.rs:317-359`; `src/store.rs:214-235`.

The crash injection point after receipt was actually after both conversation-message appends. The suite missed crashes after the receipt alone or after the user message but before the assistant message. Such prefixes appeared clean and could silently submit incomplete context.

**Correction:** reject continuation of these incomplete terminal states. Verified against exact valid frame prefixes from a real completed execution. This does not manufacture missing messages or automatically retry.

### F9. High — reconciliation could race a live writer

**Disposition: FIXED AND VERIFIED locally — B3.**

`src/engine.rs:424-436`; `src/store.rs:726-782`.

Reconciliation performed an unlocked read, permitting a receipt visible before its writer had completed the durability barrier to release liability.

**Correction:** acquire exclusive thread ownership for reconciliation, refuse active writers and detached snapshots without a writer lock, and complete the log barrier before inspecting and settling. The active-writer regression initially returned success and now refuses.

### F10. High — unknown replay was not idempotent, and reconciliation mislabeled liability

**Disposition: FIXED AND VERIFIED — B3/B5.**

`src/ledger.rs:641-674`; `src/engine.rs:363-378,457-473`.

Unknown charges could append another settlement record on every replay. Unknown and non-successful receipts were reported in `settled_from_receipts`. A provider escape could release surplus despite the route verification failure.

**Correction:** identical unknown replay preserves ledger bytes. The reconciliation report now separates unresolved liabilities. Provider failures retain the reservation instead of settling from the unverified response.

### F11. Medium — reservation return value disagreed with authoritative replay

**Disposition: FIXED AND VERIFIED — B3.**

`src/ledger.rs:618-625`.

The reservation result updated aggregate committed amounts and entry count but omitted the newly reserved operation from `ops`.

**Correction:** include the operation using the existing ledger folding logic. The returned operation map now matches immediate read-only replay.

### F12. High — corrected cross-platform implementation is not yet certified

**Disposition: OPEN BLOCKER for the final cross-platform release claim.**

The retained FreeBSD execution used `8f3c365`, not these corrections. The reviewer changes affect filesystem recovery, randomness, reconciliation barriers, billing parsing, and a Cargo feature.

Run the corrected locked native build, complete offline tests, and ADR checker on Lando2. This is correctness verification, not a request to repeat performance benchmarks.

## 4. B1–B5 assessment

| Gate | Independent assessment |
|---|---|
| **B1 — parity** | **GO for the frozen experiment.** Inspected equal logical-event, blob-digest and unresolved-intent comparisons. Both retained host results contain 11 passing checks. This does not establish exhaustive production equivalence. |
| **B2 — crash/recovery** | **Conditional.** Real process-crash evidence is credible within its scope. The additional length-corruption case invalidated the broader recovery claim. Corrected locally; native revalidation required. |
| **B3 — ordering/authority/cap** | **NO-GO.** Atomic same-ledger reservations and retained liabilities have useful coverage. Restored-lineage authority and verified upper bounds remain demonstrably unresolved. |
| **B4 — measurement** | **GO for the historical macOS offline measurement.** All ten wall comparisons independently reproduced. No cross-platform ranking or current-patch performance claim. |
| **B5 — correctness/accounting** | **Conditional.** Historical fixture conservation reproduces, and the new regressions pass. The promised strict financial guarantee remains blocked by F2. |

The original seven passing tests were not sufficient evidence of closure. In particular, the single `test_b3_six_step_real_sigkill_crash_matrix` test name should not be interpreted as exhaustive coverage of every durable sub-step.

## 5. Storage admission and durability

Candidate 1 remains the appropriate canonical design **within the corrected, tested scope**.

Verified by source inspection:

- Exclusive thread `flock` and separately serialized budget-ledger operations.
- Monotonic frame sequencing and chained digest verification.
- Staged blob write, synchronization, content verification, rename and directory synchronization.
- Read-only inspection separated from explicit recovery.
- Quiesced backup and source/destination replay comparison in the frozen experiment.

The experimental quiesced backup implementation is not a production backup command in the native core. A copied directory is not by itself evidence of current authority.

**Non-blocking limitations within Phase 1's stated durability boundary:**

- `src/durability.rs:119-160` does not explicitly synchronize the parent of a newly created blob directory. Similar considerations apply to newly created thread/ledger directory ancestry.
- Reuse of an already visible blob verifies its digest but does not by itself establish whether an interrupted predecessor completed its directory barrier.
- A hash chain detects covered corruption; it does not authenticate untrusted modifications or prove that a complete suffix has not been removed.
- Process termination and injected partial writes do not establish controller, drive-cache, or physical power-loss guarantees.

Do not upgrade this evidence to physical power-loss durability. No storage optimization or alternative backend experiment is warranted.

## 6. Benchmark audit

I independently recomputed medians, per-fixture ratios, seeded bootstrap intervals, deltas and materiality decisions from retained trials rather than trusting the gate booleans.

| Baseline | Direct cold / warm ratio | Paired cold / warm estimator | Material cold / warm |
|---|---|---|---|
| CR-0 | 0.3079 / 0.5185 | 0.4392 / 0.4643 | Yes / Yes |
| Ref-Codex | 0.3090 / 0.5344 | 0.4066 / 0.5134 | No / Yes |
| Ref-Pi | 0.1130 / 0.2071 | 0.1428 / 0.1867 | Yes / Yes |
| H0-Py | 0.0303 / 0.0486 | 0.0396 / 0.0488 | Yes / Yes |
| H0-CLI | 0.0380 / 0.0605 | 0.0481 / 0.0549 | Yes / Yes |

`bench/phase0/run_s0.py:321-357`, `native_time_runner.py:949-1005`, `bench/phase1/certify_m1c.py:691-740`.

The CR-0 intervals reproduced as `[0.2554, 0.8996]` and `[0.4221, 0.5118]`. The Ref-Codex cold interval includes one.

The paired estimator is a **geometric mean of fixture-level median ratios**. The absolute-delta criterion uses the difference between medians of fixture medians, not necessarily the difference between pooled warm-arm medians. That distinction explains the reported warm delta.

**Claim boundaries:**

- Pairing by identical fixtures is reasonable for the frozen comparison. It does not pair host conditions across separate execution sessions.
- Five distinct fixtures are a small inferential sample. Two thousand resamples do not create additional independent workloads.
- Higher load does not establish the direction of bias.
- CPU floor quantization prohibits fine-grained zero-CPU or sub-centisecond superiority claims.
- The Seatbelt profile provides targeted benchmark containment, not general-purpose agent confinement. It begins with `allow default` and specific denials (`s0_containment.sb:14-87`).
- FreeBSD's uncontained diagnostic is separate, not a comparable harness arm.
- No energy, RSS, physical I/O or provider-billing inference is justified.

**Evidence limitation:** the retained macOS trials contain stdout digests and strict-verdict fields, not original assistant-response text. I independently checked wire observations, counts, integer values and runner logic; I could not reapply every answer assertion to original stdout from the retained result alone.

No existing timing measurement was invalidated by my findings. Preserve the results as historical measurements of the accepted revision; do not attribute them to the corrected binary.

## 7. Artifact and source integrity

| Evidence | Independent verification |
|---|---|
| Reviewed commit | `d956048808cb8fe73ae392125a5eb3d4d8f34767` |
| Accepted macOS parent | `8f3c365037bdeeaa1c725203f9348d27aa8082f8` |
| Frozen M1A revision | `a857455dfc69a78236376b442f9305ec0fc331b0` |
| Frozen M1A v2 manifest | **8/8** source/result entries match Git objects |
| APFS corrected result | SHA-256 `85c3799766fc8f31c949d5d1e1fc218ea2879e52cd516e869ddad9c2ee7b1fba` |
| ZFS result | SHA-256 `f158e580da36f5b36f69b0c2d6cd5c79f57cda2034c8a4592541b25cc6d36a65` |
| FreeBSD manifest | **14/14** retained hashes and sizes match |
| macOS r2 results | **3/3** retained artifact hashes and sizes match |
| macOS r2 inputs | **10/11** independently matched against accepted source; historical release binary unavailable in isolated checkout |
| Preliminary macOS | **3/3** artifacts intact; superseded scripts and unretained binary distinguished |
| Phase 0 retained results | S0 **5/5**, native supplement **3/3**, S1 **4/4 available**, S2 **5/5** |
| S1 unavailable records | `s1_proxy_events.jsonl`, `s1_sink_events.jsonl`, explicitly absent from this checkout |

Both retained macOS and FreeBSD diagnostic trial sets contain 15 passing records totaling exactly `1,845,000,000` synthetic picos each. This is mock capture, not independently reconciled provider expenditure.

**Publication provenance issue:** `a857455` is not an ancestor of `d956048`; `git ls-remote --heads origin` returned only canonical `main`. A main-only publication would therefore leave the cited frozen M1A source and APFS result unavailable to a fresh remote checkout. Preserve a reachable immutable evidence reference or include the frozen evidence in the publication package. Do not merge experimental implementation into production merely to make the reference reachable.

I verified retained sanitized FreeBSD records, not the original remote binary, host state or independent specialist transcript. Prior `@oracle` decisions remain historical reports rather than independent executions by this reviewer.

## 8. ADR-0005 and verification results

| Metric | Initial | Reviewer changes |
|---|---:|---:|
| Handwritten core physical LOC | 3,598 | **3,761** |
| Largest core file | 850 | **882**, `src/store.rs` |
| Direct dependencies | 5 | 5 |
| Active macOS external crates | 74 | 74 |
| Lockfile external crates | 87 | 87 |
| Offline SPDX verified | 85 | 85 |
| Missing target-only SPDX evidence | 2 | 2 |
| Offline integration tests | 7 | **18** |

The only dependency change is enabling `serde_json/raw_value`. `Cargo.lock` is unchanged.

The checker ran successfully with five distinct, individually executed tests. Its `all_passed` flag is **not equivalent to comprehensive verification**:

- `scripts/check_adr0005.py:98-104` treats the 1,000 LOC review threshold as a failing threshold. ADR-0005 requires decomposition **or architectural review**, not an absolute prohibition.
- `scripts/check_adr0005.py:441-448` reports static verified-platform labels even when run on modified code that has never executed on FreeBSD.
- The dedicated idle test observes a short post-execution interval; scratch snapshots cannot exclude transient writes, every child spawn, or all alternate network activity.
- The policy test verifies configuration and CLI rejection, not a general security backend.
- The checker accepts a missing release binary in the isolated checkout (`release_binary_bytes: null`). Its PASS is therefore not release-artifact certification.

The certification runner and checker are 882 and 463 lines respectively. The original integration test file was already 2,078 lines. Review its cohesion rather than artificially splitting files to satisfy a metric.

FreeBSD's retained dependency report records 70 active external crates, 71 locally verified lockfile entries and 16 unavailable entries. Independent offline FreeBSD graph resolution here failed because `openssl-probe 0.1.6` was uncached. I did not install or fetch dependencies.

### Commands executed

- `cargo test --offline --locked`: **18 passed, 0 failed** after corrections.
- `python3 scripts/check_adr0005.py`: **PASS**, five individually executed invariant tests.
- `git diff --check`: **PASS** for reviewer changes.
- Targeted regression tests: each reproduced its original failure before correction.
- Real CLI loopback and SIGKILL probes: confirmed the remaining F1 and F2 blockers.
- `cargo clippy --locked --offline --all-targets --message-format=short -- -D warnings`: **failed** on four pre-existing lint findings: unspecified truncation behavior on lockfile opens and two eight-argument frame functions. These are not new reviewer regressions. Explicit `.truncate(false)` is appropriate for lockfiles; avoid unrelated frame API refactoring.

### Changed files

- `Cargo.toml`
- `src/config.rs`
- `src/engine.rs`
- `src/http_client.rs`
- `src/ledger.rs`
- `src/store.rs`
- `tests/b3_b5_invariants.rs`

No historical evidence, ADR, acceptance document, benchmark runner or lockfile was edited.

## 9. Phase 2 recommendation

**Do not implement Phase 2 yet.** After B3 and native verification pass, the smallest useful milestone is an explicitly enabled, single read-only tool round trip inside one bounded ephemeral worker.

**Scope:** deterministic local mock inference → structured request for one allowlisted file read → policy check → OS-confined execution → bounded result → one final mock inference.

Mandatory acceptance criteria:

1. The default blank invocation remains one request, no tools, no additional persistence.
2. Disabled and unsupported backends fail closed before tool execution.
3. The worker cannot access live credentials, keychain, unrelated files, inherited privileged descriptors, or unrestricted network egress.
4. Reject absolute-path escape, traversal, symlink escape, oversized output, malformed requests and unauthorized operations.
5. Bound request count, tool count, response size, elapsed execution and authorized spend.
6. Persist intent before consequential operations, preserve uncertainty across interruption, and prohibit automatic replay.
7. Cancellation takes effect at a documented safe boundary, with no subsequent unauthorized action.
8. Run synthetic negative controls proving actual confinement, not just policy-parser acceptance.

**Explicit exclusions:** unrestricted shell, filesystem mutation, provider-managed tools, paid inference, general subprocess execution, MCP, delegation, background services, DAG scheduling, generalized backend frameworks, and container orchestration.

FreeBSD containment need not block a macOS-only confined milestone if the backend is unavailable and fails closed on FreeBSD. Linux and physical power-loss verification remain documented limitations unless their certification is claimed. Live strict-cap support must remain unavailable until a defensible billing contract exists.

## 10. Return to DS1214

**Local and remote state verified:**

- Reviewer `HEAD`: `d956048808cb8fe73ae392125a5eb3d4d8f34767`, uncommitted corrections retained as described above.
- Originating Phase 1 branch: `d956048808cb8fe73ae392125a5eb3d4d8f34767`.
- Local `main`: `a703f4237d885fac7af67896570854967816b614`.
- Remote `origin/main`: `a703f4237d885fac7af67896570854967816b614`.
- Additional benchmark inference spend: **$0.00**. Reviewer development inference cost was not independently available within the isolated-worktree scope; do not report it as zero or combine it with benchmark spend.

DS1214 should archive this review and patch, independently verify the reviewer changes, resolve F1 and F2, obtain targeted `@oracle` verification, rerun corrected native correctness checks, reconcile the evidence and platform labels, and establish reachable M1A provenance.

**Do not publish a Phase 1 closure while either reproduced accounting or restored-authority failure remains.**