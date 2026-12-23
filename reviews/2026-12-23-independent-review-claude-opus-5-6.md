# Independent engineering review: honk-core

- **Date:** 2026-12-23
- **Reviewer:** Claude Opus 5.6 (`anthropic/claude-opus-5-6`), read-only
- **Reviewed revision:** `c9b6f9af089e0bf88a46356f7e23b8e23bee560a`
- **Baseline:** Phase 1, `950aa2baf7c7c830cbe790d3b02e22796d6a38f8`
- **Status:** review as delivered; findings carry no owner disposition yet

*(Archival note: local paths were removed, the repository-state paragraph was shortened, and the isolated test-run count in finding 11 was corrected from 210 to 218. Findings, severities and verdicts are unchanged.)*

`origin/main` was at `6e46e48` during the review, one commit past the reviewed revision. That commit changes only docs and evidence metadata; `src/` and `tests/` are identical.

**Evidence tags:** **[V]** verified during this review. **[I]** engineering inference. **[S]** speculative. **[H]** historical record. **[P]** future plan. All reproductions ran at `c9b6f9a` against a loopback mock with synthetic data.

## 1. Executive assessment

Honk is a well-built accounting and recovery kernel. Its strongest guarantees switch off on the routes where money is spent.

- **Is the problem worthwhile?** Yes, if framed narrowly: attributable cost, no hidden calls, and honest uncertainty after a crash. "Another agent harness" is a weaker case.
- **Is it good, interesting engineering?** Yes. The dispatch protocol, three-state billing and refusal discipline are better than the project's age suggests.
- **Are the guarantees credible?** Partly. They hold on loopback with a budget. On live routes, strict caps are refused, and stale-copy protection disappears with them.
- **Is the rigor justified?** The method is. The allocation is not: effort went into certifying past runs while basic recovery paths have no exit.
- **What would I do if I inherited it?** Pause Phase 2B, close the gaps in section 7, then run one real task end to end before adding another tool.

## 2. What the project is

I read Honk as a transaction processor for model calls. The unit of work is an operation with an intent, a reservation, one dispatch, a receipt and a settlement. Conversation and tools sit on top.

That is a more distinctive idea than the README's "small, auditable execution runtime".

## 3. Architecture as it actually runs

```mermaid
flowchart TD
  CFG[JSON config: route, cap, policy] --> E[engine: dispatch_single_step]
  E --> T[thread.hlog: intent]
  T --> L[ledger.hlog: reserve]
  L --> H[http_client: one POST]
  H --> R[thread.hlog: receipt]
  R --> S[ledger.hlog: settle or breach]
  S --> TL[tool_loop]
  TL --> P[policy: allow, ask, deny]
  P --> W[Seatbelt worker: one file read]
  W --> TL
```

- **Single dispatch path [V]:** both the plain and tool paths go through `dispatch_single_step` (`src/engine.rs:207`). This is the best structural property in the codebase.
- **Trusted computing base:** the unconfined parent process, `ureq`/`rustls`/`serde_json`, the kernel, `sandbox-exec` with Apple's `system.sb`, the config file, anyone who can write the state directories, and the provider's reported cost.
- **Confinement is inverted for now [I]:** the sandboxed worker is trusted code that opens one file. The parent parses untrusted provider output and holds the API key.
- **Five-axis model:** only the route pin and thread state exist in code. Identity manifests, `honk-node` and leases are design documents [P].
- **Extension points:** there are no traits or plugin registry, which is right at this size.

## 4. Implementation and maturity

| Check at `c9b6f9a` | Result [V] |
|---|---|
| `cargo test --offline --locked` (macOS arm64) | 34/34 pass |
| ADR-0005 gate | failed 1 of 6 runs (finding 11) |
| Core size | 6,627 lines, limit 10,000 |
| Direct dependencies / active crates | 5 / 74 |
| Clippy | 6 warnings, none serious |

This is a sound prototype. It is not yet usable daily, because ordinary failures permanently end a thread (finding 2).

## 5. Invariant enforcement

| Invariant | Status | Basis |
|---|---|---|
| I-1 Blank by default | Enforced | One request, no system prompt; tested |
| I-2 Off costs nothing | Mostly | Loads the TLS trust store even for `http://` |
| I-3 No hidden inference | Structural | Single dispatch path |
| I-4 Fail closed | Strong in config | A missing ledger reads as $0 spent |
| I-5 Pinned routing | **Partial** | Pin is optional; model never compared |
| I-6 Honest billing | **Partial** | A config flag can produce "verified" zero |
| I-7 Strict caps | **Loopback only** | Resettable by ledger rollback |
| I-8 One truth per thread | **Partial** | Tool turns cannot be reconstructed |
| I-9 External effects | Half | Uncertainty is recorded but cannot be resolved |
| I-10 Backups lack authority | **Only with a budget** | Finding 1 |
| I-11 Reading changes nothing | Enforced by design | Read-only opens, no lockfile |
| I-12 Durability | Honest | Claims only process-crash recovery |
| I-13 Where vs what | Good for `read` | Capability matrix overstates env isolation |
| I-14 Delegation | Not implemented | Nothing to test yet |
| I-15 User-owned data | Weak | No export command; `inspect` prints counts only |
| I-16 Release integrity | Procedural | Hashes in docs, no release mechanism |
| I-17 Earned complexity | Script, not CI | No CI configuration in the repo |
| I-18 Idle means idle | Enforced | The process exits |

## 6. Strongest decisions

1. **Unknown is a first-class billing state.** Decimal cost tokens are preserved from the wire, never passed through a float.
2. **Intent is durable before dispatch, and nothing retries automatically.**
3. **Write-offs never restore spending capacity.**
4. **Live strict caps are refused** rather than faked.
5. **Worker spawning is careful:** close-on-exec by default, scrubbed environment block, and no PID-reuse race on timeout.

## 7. Prioritized findings

### High

**1. Stale-copy protection vanishes on live routes.** Confidence: high [V].
- The lineage check runs only when a ledger is configured (`src/engine.rs:239`), and live routes reject a ledger (`src/config.rs:371`).
- I reran the earlier review's F1 scenario. With a budget, the stale copy is refused after 2 POSTs. Without one, it dispatches a third.
- F1 is recorded as "FIXED AND VERIFIED" at `36f56e5`. That holds only for the budgeted case.

**2. Uncertain and failed states have no exit.** Confidence: high [V].
- A single HTTP timeout, or Ctrl-C during a plain run, blocks the thread permanently. `reconcile`, `writeoff` and `recover` all succeed and change nothing.
- A policy denial, a request limit, or the model naming a missing file also ends the thread as `incomplete_turn` (`src/engine.rs:168`).
- An accounting breach blocks the whole ledger. Raising the cap 1,000x and writing it off both fail (`src/ledger.rs:715`, `src/ledger.rs:912`).
- **Impact:** the practical escape is deleting the ledger, which erases the liability I-7 exists to protect.

**3. A sandboxed worker can read the parent's API key.** Confidence: high [V]. Latent today; a blocker for `exec`.
- Under the production profile, my probe read a synthetic key from a live `honk` process through `KERN_PROCARGS2`.
- `capability_matrix` still reports `env_scrubbing: true` (`src/sandbox.rs:124`).
- Today's worker runs only Honk's own code, so this is not currently exploitable through `read`.

### Medium

**4. The cap resets if the ledger is restored, deleted or resolved elsewhere** [V]. I spent $0.0015 against a $0.00095 cap. The thread held receipts the ledger lacked, and `reconcile` skipped them silently (`src/engine.rs:714`). A relative `ledger_dir` also yields a fresh cap in each working directory.

**5. Routing is not really pinned** [V]. An unpinned route is accepted and sends no provider block. A response from a different model is accepted even when the provider check passes.

**6. "Verified zero" can be an unverified assertion** [V]. `verified_free_or_local: true` passes config validation on an OpenRouter URL. With that flag, a 5,900-token response with no cost was recorded as `verified_zero`.

**7. Known costs are discarded** [V]. A 200 response with `content: null` and a reported cost loses that cost entirely (`src/http_client.rs:521`). The provider's response ID is never stored, though `ARCHITECTURE.md` says it is captured, so later reconciliation has no key.

**8. Reservations ignore the tool schema** [V]. The bound counts messages only (`src/engine.rs:257`), omitting 258 bytes of tool JSON. Exceeding the token bound triggers a breach even when cost is well inside the reservation. How often real tokenizers would trip this is [I].

**9. Tool turns are not reconstructible** [V]. File content, tool-call messages and accompanying assistant text are not stored. The next turn's model sees only the final answer.

**10. The frozen evidence chain is broken** [V]. See section 12.

**11. The enforcement gate is weaker than described** [V].
- It runs five suites where ADR-0005 now requires six, and none of the Phase 2A tests.
- It hard-codes `privileged_os_interfaces: 0`.
- It failed once, then passed five times. The likely cause [I] is the Phase 1 mock not resetting inherited non-blocking sockets, which the Phase 2A mock does. I could not reproduce it in 218 isolated runs of the failing test.

### Low

- **12. Startup cost [V]:** building the HTTP agent loads system certificates, about 105 ms, even for loopback.
- **13. Privacy [V]:** thread logs and blobs are created `0644`. Bearer tokens are allowed over plain `http://` to remote hosts.
- **14. Duplication [V]:** the thread and ledger parsers are near-twins, about 560 lines together. The earlier truncation bug had to be fixed in both.

## 8. Security and confinement

**Demonstrated on macOS [V]:** my own C probe was denied reads of other files, writes, fork, Unix-socket connection to mDNSResponder, signals to the parent, and the Keychain services. The project's test also covers TCP and inherited descriptors.

**Still reachable from the sandbox [V]:** `/etc/passwd`, the process list, other processes' environments, and Mach services including `trustd`, `cfprefsd` and `opendirectoryd`. Whether `trustd` could be used for indirect network egress is [S].

**Other platforms:** Capsicum and Landlock are unimplemented and refuse to run. That is correct behavior, not certification.

**Missing concept [I]:** once tools work on live routes, allowing a read also means sending that file to a provider. Policy covers what and where, but not to whom.

## 9. Economic correctness

- **Sound:** the arithmetic, atomic reservation, idempotent settlement and breach recording.
- **Unsound:** the boundary around them (findings 4, 6, 7, 8).
- **Central tension:** strict caps work only where inference is normally free.
- **A concern I dropped:** I suspected 12-decimal precision would reject real costs. All 273 non-zero cost values in the benchmark files fit within 9 decimals.

## 10. Storage, durability and recovery

- The log format is appropriate, and refusing to truncate ambiguous corruption is the right call.
- The hash chain detects accidents. It does not detect rollback or a deliberate rewrite, because it is unkeyed.
- Every operation rereads the whole ledger. Median run time rose from 120 ms on an empty ledger to 257 ms at 20,000 prior operations [V]. That is acceptable for now.
- Power-loss durability is unproven, and the docs say so.

## 11. Phase 1 versus Phase 2A

| | Phase 1 | Phase 2A |
|---|---:|---:|
| Core lines | 4,157 | 6,627 |
| Test lines | 2,628 | 4,790 |
| Capability | Chat, ledger, recovery | Plus one file read |

- **Foundations preserved:** yes. Reusing the single dispatch path was the right design.
- **Coherent extension:** yes, but expensive. It used 2,470 lines, against a roughly 3,500-line target for all of Phase 2.
- **Warning sign:** 3,373 lines remain for write, edit, exec, two more sandboxes, hooks, MCP, cancellation and a protocol. That will not fit at this rate [I].
- **Behavioral gap:** denials abort the run instead of returning to the model, so this is a round trip, not yet an agent loop.
- **Latency is fine:** a tool round trip added about 22 ms over a blank run here.

**Readiness for Phase 2B: not yet.** Findings 1, 2, 3 and 9 come first.

## 12. Benchmark credibility

**The headline reproduces [V].** From raw trials I got 54.903 ms cold and 88.602 ms warm, with paired ratios of 0.4392 and 0.4643 against the Python client.

**Its limits:**
- The two arms ran almost 13 hours apart under different load, with five fixtures.
- "Warm" is slower than "cold", which suggests noise dominates that distinction.
- Honk was 1.72x slower on one cold fixture.

**The project's own data complicates the thesis [H].** Smaller prompts were not reliably cheaper. In S1, the blank client cost $0.00111 while minimal Hermes cost $0.00089, despite sending 10.8x more prompt tokens. Honk has shown lower overhead, not better or cheaper completed work.

**Artifact amendments [V]:**
- `s0_native_validation.json` and its manifest were edited in both `c9b6f9a` and `6e46e48`.
- The first edit replaced the recorded path with a different absolute path from the one the run logged.
- The M1C contract still pins the original manifest hash (`16380bd8…`), which no longer matches.
- The certifier's historical-integrity check passes at all three revisions, because it only compares files with their current manifest.
- `HANDOFF.md` discloses one amendment, not two.

The timing data is untouched and still matches its hash. The manifests now prove self-consistency, not immutability.

**Good practice worth crediting:** invalid runs, failed arms and the skipped S2 pause are all preserved and labeled.

## 13. Development and verification method

It is a combination of all three:
- **Valuable:** real SIGKILL tests, negative sandbox controls, and adversarial review that found serious bugs.
- **Disproportionate:** about 13,300 lines of benchmark and checking Python and 2,400 lines of reviews, around a 6,600-line core.
- **Insufficient:** tests confirm that refusal happens, but rarely ask what the operator does next.

### Reconciliation with earlier reviews

| Topic | My conclusion |
|---|---|
| F1 restored authority | Reopened for runs without a budget |
| F2 strict cap | Resolved by refusing live caps; tool-schema gap is new |
| F8 partial turns | Safe, but the fix created a permanent dead end |
| F3 to F7, F9 to F11 | Fixes present in source, regressions pass |
| Phase 2A "0 blocking" | Fair for merging a read tool, not as clearance for `exec` |
| New in this review | Findings 3 to 10 and 12, plus the missing exits in 2 |

**Recurring failure modes:**
1. Fixing a hazard by refusing, without adding recovery.
2. Verifying a fix only in the test configuration.
3. Documentation claiming more than the code does.
4. Fixing one twin and missing the other.

Discipline in the code is improving. Discipline around evidence slipped in the last two commits.

## 14. Originality

- **Differentiated:** reservation accounting tied to crash recovery, explicit unknowns, and liability that survives write-off. I would preserve all three.
- **Not differentiated:** the tool loop, glob policy and Seatbelt use. By the project's own survey, Codex already has stronger sandbox coverage.
- **Prior art to borrow [I]:** durable-execution systems such as Temporal treat operator resolution of a stuck step as a normal, recorded event. Honk needs that.

On the philosophy: Honk removes some complexity (daemons, catalogs, hidden calls), moves some out (interfaces, scheduling), and postpones the hardest part, which is resolving uncertainty.

## 15. Product potential and long-term risks

| Role | Judgment |
|---|---|
| Accountable execution component | Strongest fit |
| Substrate for other interfaces | Plausible once a versioned event protocol exists |
| Local, resource-conscious runtime | Plausible; energy benefit unmeasured |
| General agent harness | Weakest; established tools are far ahead |

**Main risks:**
- Exhausting the line budget on platform sandboxes.
- Operators bypassing safety because it has no exit.
- Building the distributed design before one real workload exists.
- Relying on `sandbox-exec`, which Apple marks as deprecated.

## 16. Recommended priorities

**Before Phase 2B:**
1. Add an operator resolution event for uncertain, partial and breached states, kept distinct from a machine receipt. Golden transcript 04 already designs the interaction.
2. Make thread authority independent of the budget ledger.
3. Return tool denials and errors to the model as tool results, and persist tool content.
4. Refuse to dispatch when the thread holds receipts the ledger lacks, and require explicit ledger creation at an absolute path.
5. Require a pin on non-loopback routes, compare the model, and store the response ID.
6. Count the whole request body in the reservation.
7. Extract one shared log-framing module. `src/ledger.rs` is 39 lines from its limit.

**Then Phase 2B, in order:** `write` and `edit` inside one worktree first. Treat `exec` as a separate milestone with its own profile and the key-exposure probe as a required test.

**Alongside:** run Experiment B on a few real tasks, add basic CI, and restore the original S0 artifact with any correction as a separate file.

## 17. Preserve, reconsider, reverse

- **Preserve:** the single dispatch path, three-state billing, no automatic retry, external interfaces, no async runtime, and the custom log.
- **Reconsider:** the 10,000-line total as a hard limit, a breach blocking the entire ledger, and loading system certificates on every run.
- **Reverse:** editing archived evidence, aborting runs on tool denial, and shipping `--crash-step` in release builds.

## 18. What I would avoid

- A generic storage or sandbox trait before a second backend works.
- `honk-node`, leases, a DAG runner or MCP before a real workload needs them.
- Automatic retry as a fix for finding 2.
- Price-catalog estimates as a route to live caps.
- More certification frameworks or another benchmark round of blank prompts.

## 19. Questions for the owner

1. Which real task do you want Honk to complete first, and what would count as failure?
2. When a call times out, what should you be able to assert, and should that unlock the thread?
3. Would a provider-side key limit plus local reservations be an acceptable live cap if labeled that way?
4. Should tool content be stored by default, given the privacy cost?
5. Is FreeBSD confinement a requirement, or is refusal enough?
6. What result from Experiment B would make you stop?

## 20. Overall judgment

Honk is technically viable as a small, accountable execution core. The hard parts it has attempted are mostly done well, and the defects I found are fixable without redesign.

It is not yet proven as an agent runtime. No evidence shows it completes real work better or more cheaply, and its safety model currently knows how to stop but not how to resume. I would keep the project, narrow its claim, and make recovery as rigorous as refusal.

## Method and limits

- **Not run:** FreeBSD, Linux, live providers and power-loss tests. FreeBSD results are historical.
- **Not fully read:** the Codex UI and T3 evaluations, the exit-review packages, and parts of the first review and `RESEARCH.md`.
- **Isolation:** commits were exported with `git archive` into temporary scratch; the canonical checkout was not modified during the review.
- **Independence:** recalled project notes mentioned prior review history before I started. I opened `reviews/` only after forming the source findings and running the main probes.
