# honk-core Product Requirements Document (PRD)

**Status:** Accepted product & architecture baseline (2026-12-19; updated with 2026-12-20 owner amendments). Live implementation status and stop gates live in `HANDOFF.md`.
**Reconciled with:** `ADR-0001` through `ADR-0007` (all accepted), `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`.

---

## 1. Product Purpose, Users & Distribution

- **Intended users, product vision & incremental adoption:** Building an **independent native Honk Industries agent harness (`honk-core`)** for our actual hardware and workflows (macOS 27.3 Apple Silicon `arm64`, FreeBSD 15.2 `amd64`, modern Linux) is an **explicit owner product requirement**, not a hypothesis contingent on Hermes performing poorly. Development proceeds **incrementally** rather than via permanent dependence on Hermes: the Phase 0 minimal inference utility is an experimental foundation, not the intended final product. Required product capabilities include bounded multi-tool execution, declarative specialists, durable conversations, inspectable context, explicit accounting, native macOS/FreeBSD/Linux integration, first-class CLI/TUI, and optional richer clients. Implementation mechanisms (language, storage backend, persistent daemon necessity, optimizations) remain **conditional on empirical evidence** (`ADR-0001`, `ADR-0002`, `ADR-0006`, `ADR-0007`). This repository is public under Apache-2.0, with **zero external support or backwards-compatibility commitments**.
- **Optimization north star (experimental systems research):** Optimize for **correctly completed work** across three **independently reported metrics: dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)** rather than isolated token counts, raw throughput, or memory footprint. **Correctness is a hard constraint, never a weighted variable traded off for lower cost, energy, or latency**, and cost/energy/time must **never be collapsed into an arbitrary composite efficiency score** (preserving explicit tradeoffs such as local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O. Measure end-to-end outcomes (including auxiliary inference, cache behavior, retries, delegation overhead, and recovery costs), distinguish measured improvements from theoretical savings, and prefer native OS primitives, deterministic execution, and **race-to-idle** where empirical evidence supports them (`ADR-0006`, `BENCHMARK.md`).
- **Core vs Product separation:** Keep the **`honk-core` kernel** minimal (`<10K` handwritten LOC across Layers 1-3; `<2K` LOC for `honk-node`) without artificially restricting the **broader Honk product** (external thin TUI, evaluated native/web clients, external deterministic utilities, isolated integrations, static DAG runners, harness adapters).
- **Primary product workloads:**
  - *Owned by `honk-core` + Honk product:* software engineering, audits, research, benchmarks, domain specialists (`rea`, diagnostics, Darwin, Wii, FlyWire, GEPA/Oracle), and cross-host fleet administration.
  - *Kept as external deterministic utilities:* host monitoring, wake-on-LAN, scheduling (`launchd`/cron/`systemd`).
  - *Kept as isolated integration:* personal communications / PIM (Fastmail `@comms`).

---

## 2. Binding Invariants (Zero-Tolerance, Mechanically Testable)

Every item below is a non-negotiable engineering contract (relaxing any constraint requires an owner-approved superseding ADR):

1. **Permanent blank execution baseline:** One request, one response, attributable usage, clean exit. Zero mandatory identity, instructions, memory, tools, persistence, auxiliary inference, or resident infrastructure.
2. **Zero initialization tax for disabled features:** Disabled tools, MCP servers, context transforms, optional execution backends, or instrumentation incur zero initialization, zero child spawns, and zero network/disk activity (`ADR-0005`).
3. **Fail closed everywhere:** Unknown config keys, malformed policies, unavailable approvals in non-interactive mode, missing cost upper bounds under strict spend caps, missing execution backend images/mounts, or failed pinned routes abort explicitly. Zero silent fallbacks, inferred routing, credential borrowing, implicit container startup, or silent fallback to host execution (`ADR-0005`, `ADR-0006`).
4. **Orthogonal execution environment vs tool permissions + backend capability matrix:** *Where* an agent executes (host native sandbox, Git worktree, optional Apple Container Linux micro-VM) is strictly separate from *what* tools/actions it is permitted to perform (declarative capability policy). Neither layer silently rewrites the other. Seatbelt, Capsicum, and Landlock+seccomp+bwrap are not interchangeable; each backend publishes an explicit capability matrix and unsupported confinements fail closed (`ADR-0006`).
5. **Two-binary workspace isolation (`honk-node` conditional on Exp C):** One workspace supports two sibling binaries: ephemeral `honk` (CLI/worker) and optional persistent thin `honk-node` (daemon, built only if Exp C demonstrates needs beyond one-shot execution and private per-run helpers). `honk-node` has zero direct or transitive dependency on LLM wire crates and zero ambient provider API credentials (`ADR-0002`, `ADR-0005`, `ADR-0006`).
6. **Zero hidden or idle inference:** Zero LLM approval classifiers, background reviewers, prompt suggestions, auto-titles, or speculative cache warmers. Idle `honk-node` emits zero LLM calls and zero unsolicited provider/catalog egress (`ADR-0003`, `ADR-0005`).
7. **Single authoritative store, reconstructible indexes, verified backups & data-vs-authority separation:** Each thread has one authoritative, monotonically sequenced, crash-safe store (no authoritative dual-store split; disposable reconstructible indexes permitted; Candidate 1 canonical on tested macOS APFS and FreeBSD 15.2/ZFS, no Round B authorized, per `ADR-0007` 2026-12-20 amendment) and immutable per-generation billing grounded in provider-settled `usage.cost` across three states: `Settled`, `VerifiedZero` (with an explicit reason such as free cache hit or verified free/local run), and nullable `Unknown` (never `0.0` placeholder; `included` dropped per `ADR-0003` D-1 amendment, 2026-12-20). Consistent, verified backups MUST allow independent inspection, verification, and export without external index DBs, while **resuming spending or consequential external effects from a restored copy fails closed** unless paired with authoritative reconciliation, exclusive ownership, or an explicitly authorized new execution epoch + fresh budget (preventing stale-backup authority resurrection). Separate `SIGKILL` recovery from power-loss durability; publish external blobs strictly before referencing events with GC race protection and privacy-scoped deduplication (`ADR-0003`, `ADR-0006`, `ADR-0007`).
8. **Conservative atomic hierarchical budget reservations (strict mode):** Under strict caps (especially parallel planner delegation), enforce durable atomic pre-dispatch reservations covering **all billable components**, fail closed when reliable upper bounds cannot be established, **retain unsettled reservations throughout `unknown` / `uncertain_external_effect` outcomes** (an explicit owner override raises or amends the authorized cap as an audited event rather than erasing/releasing unresolved liability, and writing off a loss never silently restores spendable capacity under an unchanged cap), and reconcile against actual `usage.cost` post-response (`ADR-0006`, `ADR-0007`).
9. **Ordered, non-lossy execution control & dependency-preserving context transforms:** Bounded autonomous execution supports `cancel`, cooperative `pause`/`resume`, and mid-turn `steer` strictly at safe execution boundaries. Pending instructions are acknowledged, ordered, and logged in sequence (never silently dropped); every terminal path settles open tool calls, subagents, approvals, and leases. Explicit context transformations (compaction, pruning, selective views) must preserve authoritative history and **preserve explicit context dependencies** required by later steps (`ADR-0005`). Local workspace/conversation rewind reverts only local controlled state, never external effects (`ADR-0007`).
10. **Monotonic delegation, authority revalidation, pre-dispatch intent & uncertain-effect safety:** Child specialists inherit `intersect(parent_policy, child_policy)`, bounded depth, root-routed approvals, and tree-wide cancel cascade. Consequential external operations record durable pre-dispatch intent and post-completion settlement receipts; crashes or pauses between intent and receipt preserve the intent as explicit `uncertain_external_effect` / `interrupted`, prohibit automatic retry of potentially non-idempotent operations, retain unsettled reservations, and **require revalidation of current dispatch and reconciliation authority** on resume (`ADR-0003`, `ADR-0007`).
11. **Scoped side-effect-free read hygiene:** Distinguish read-only permissions from side-effect-free execution. Side-effect-free inspection/audit/replay modes produce zero mutations on protected targets (no `-wal` creation, no in-place migration rewrites, no partial-clone pack fetches, `--no-optional-locks` on Git) and zero external network egress, while allowing explicit caller-designated scratch/output writes (`ADR-0007`).
12. **Authenticated artifact digests, out-of-band provenance & language-neutral dependency governance:** Persisted checkpoints, promoted outputs, retrieved remote artifacts, and release binaries require authenticated SHA-256 digests (bound to a trusted manifest, signature, or out-of-band attestation). No in-binary self-updater or hardcoded rotating trust roots; release verification stays out-of-band, paired with language-neutral dependency allowlists, SPDX license checks, and documented advisory removal conditions (`ADR-0007`).
13. **Native energy hygiene:** Event-driven execution only (no polling, no zero-tolerance timers, no redraws when occluded/hidden, no redundant transcript traversal/recounting); respect OS sleep and App Nap; only explicit, expiring, task-owned sleep assertions.
14. **Data portability & offline migration:** Historical conversations, artifacts, and ledgers stay accessible via documented formats and offline migration utilities; destructive migrations require explicit owner approval (`ADR-0006`).

### Non-Invariant Preferences (Split from §2, D-3)

- **No legacy runtime compatibility tax:** Breaking changes to internal APIs, config schemas, and experimental interfaces are accepted when eliminating complexity or delivering measurable wins (`ADR-0006`). This is an evidence-based preference, not a binding invariant.

*Verification & measurement cross-references (previously summarized in §2 #14; cited rather than restated):* real-filesystem bounded systematic crash and concurrency tests for storage and rollback without implying exhaustive coverage (`ADR-0007:70`, `BENCHMARK.md:101`); `SIGKILL` recovery vs power-loss durability (`PRD.md` §2 #7, `ADR-0007:57-58`); local rewind vs external effects (`PRD.md` §2 #9, `ADR-0007:53`); causal latency profiling vs direct energy measurement (`ADR-0007:71`, `BENCHMARK.md:101`); unmeasured properties qualified as estimates until empirically measured (`ADR-0003:23,41`, `AGENTS.md:22`).

---

## 3. Measurable Targets (Unmeasured Until Phase 0-1 Baselines)

All concrete regression thresholds are derived strictly from measured baselines (`ADR-0005`), never guessed. Historical findings from `hermes-native`, Lando2, and Hermes Zero serve only as reference context:

- **Core size targets:** `<10,000` handwritten LOC for Layers 1-3 (`1,000` LOC/file review threshold), `<2,000` LOC for `honk-node` (no metric gaming).
- **Blank baseline targets (Phase 0-1):** `0 B` mandatory system prompt, `0` hidden aux calls, `0.00%` billing drift vs proxy ground truth, beating **Hermes Zero** (`H0-Py` / `H0-CLI`) on startup latency, peak RSS, CPU ms, and disk writes.
- **Native portability targets (Phase 1+):** Verified native builds and smoke execution on macOS 27.3 (`arm64`), FreeBSD 15.2 (`amd64`), and modern Linux from Phase 1 onward (portable builds preserved alongside any isolated hardware-specialized experiments).
- **Client idle/energy reference ceilings (to be re-baselined empirically from `hermes-native`):** Connected visible idle `<=0.2%` of 1 core and `<=8` interrupt wakeups/s (resolving `hermes-native`'s `9.24/s` regression); hidden/windowless idle `<=0.05%` core and `<=1` wakeup/s with independent App Nap verification; reject consistent regressions `>10%` across `>=5` randomized paired trials after warmup.
- **Energy accounting discipline:** Always separate attributed task energy (`ri_energy_nj`), package energy (RAPL/`powermetrics` with explicit coverage %), whole-system power, and measured battery endurance; never substitute short turbo bursts for sustained thermal measurements.

---

## 4. Essential Capabilities (Kernel vs Broader Product)

### A. Inside `honk-core` Kernel (`honk` + `honk-node`)
- **Wire & inference (Layer 1):** Single-call pure wire client (`1 invoke = 1 HTTP request`), provider-neutral remote APIs + local OpenAI-compatible HTTP loopback (`MLX`/`llama.cpp` servers, zero embedded ML libraries), offline operation, pass-through multimodal inputs, explicit model switching, inspectable effective config / sanitized requests / routing / cache status / provider-reported billing (optional and measurably zero-cost when disabled).
- **Deterministic loop & control (Layer 2):** Bounded autonomous loop with `cancel`, cooperative `pause`/`resume` (checkpoint + clean exit), ordered `steer`/`queue` at safe boundaries, opt-in planner-only parallel delegation (depth limit, monotonic permission ceilings, atomic hierarchical reservations + reconciliation, independent per-child accounting), explicit manual compaction + opt-in threshold policy at safe boundaries (separating authoritative history from active context; branching, checkpointing, replay, fresh-context continuation; prioritizing fewer inference calls before fewer cached tokens).
- **Policy, tools, context & execution boundary (Layer 3):**
  - Declarative `allow | ask | deny` capability profiles + non-overridable `hard_deny`, canonical approval event protocol, zero LLM approval classifiers.
  - 4 core primitives (`read`, `write`, `edit`, `exec`), native structured tool contract, external executables, deterministic hooks (`PreToolUse`/`PostToolUse`/`PreCompact`), lazy per-run MCP client.
  - Explicit bounded context includes (separating project knowledge, preferences, specialist instructions, conversation history; explicit `SKILL.md` path loading with zero auto-discovery; personal info isolated by default).
  - Clean `ExecutionBackend` contract (Phase 2) supporting native OS sandboxes (`Seatbelt`, `Capsicum`, `Landlock`+`bwrap`) and orthogonal execution postures (read-only research, Git worktrees via explicit `rw:<dir>`, isolated computation, artifact-only output promotion with explicit mounts, credential isolation, network policy, resource limits, and deterministic teardown).
- **Protocol & thin host node (Layer 4):**
  - Scriptable CLI + versioned JSON-RPC / HTTP+SSE replayable event protocol (`Last-Event-ID`).
  - Thin `honk-node` (Phase 3): durable inbox/outbox, coordinator-enforced stateful resource leases (requiring brokered/isolated access paths), disconnect-safe long-running jobs, live log streaming, reattachment, explicit cancellation, and checksum-verified artifact retrieval.

### B. External to Kernel (Broader Honk Product)
- **Interactive surfaces:** Thin, keyboard-driven, information-dense **TUI** built first alongside CLI (separate binary/repo consuming `honk-core`'s event protocol: streaming, uninterrupted input, collapsible execution trees, specialist views, persistent context/cost visibility; appearance specified by the golden transcripts in `honk-tui-golden/`). Afterward, evaluate reusing `~/Code/hermes-native` vs a The-Lounge-style self-hosted web client (never building both in parallel).
- **External deterministic ops & memory utilities:** Host monitoring, WoL, scheduling (`launchd`/cron), Git worktree wrappers, external indexing/retrieval (`rg`, Tree-sitter RepoMap, wiki search), reviewable Markdown memory proposal/recall/forgetting helpers (`~/wiki`).
- **Thin adapters & DAG runner:** Client-side static DAG runner; External Harness Adapters wrapping stock Hermes (`@comms`, legacy workflows), Codex, or Pi, using **only documented public interfaces** (CLI flags, exit codes, or published protocols such as ACP), never another tool's database, cache files, or internal log formats; if no public interface exists for what is needed, do not build the adapter.

---

## 5. Optional Integrations (Zero Core Tax When Disabled)

- **Optional Apple Container execution backend (`ADR-0006`):** Execution boundary defined in Phase 2; implementation deferred until empirically justified. When built, must enforce digest-pinned image + preflight existence check, `--cap-drop ALL`, `--network none` by default (recognizing that vmnet `default`/`nat`/`--internal` reach host Tailscale), `(st_dev, st_ino)` host root blocklist, normalized guest mount targets, durable pre-start record, post-teardown `O_NOFOLLOW` checksum-verified artifact promotion, deterministic container teardown, zero implicit startup, and zero silent host fallback.
- **Isolated compiler & hardware optimization experiments:** Permitted independently of demonstrated production benefit (e.g., LTO, PGO, `-mcpu=apple-m5`, native OS APIs), provided they are isolated, measurable, and reversible; require empirical justification before adoption as defaults without regressing correctness, security, or portable targets.
- **Opt-in prompt-cache markers:** Zero idle warming; strictly opt-in where benchmarks prove net cost reduction.
- **The-Lounge-style self-hosted web client OR adapted `hermes-native` macOS client** (post-TUI evaluation).

---

## 6. Deferred Ambitions & Explicit Non-Goals

- **Explicit non-goals:** Electron desktop apps, multi-platform chat bridges (Telegram/Discord/Slack/iMessage), plugin SDKs, built-in package managers, automatic skill/plugin discovery, mandatory containers, autonomous background memory mutation, or resident between-turn agent processes.
- **Deferred until Phase 3+:** `honk-node` distributed execution, Apple Container backend implementation, `hermes-native` vs The-Lounge web client evaluation, and any optional public source release (always with zero external compat commitment).

---

## 7. Failure Conditions (Product Rejection Criteria)

`honk-core` fails its mission if any of the following occur:
sluggishness; unexplained battery drain or wakeup regressions; unnecessary idle activity; mandatory resident infrastructure; hidden inference; uncontrolled context growth; opaque configuration/routing/billing; excessive orchestration; configuration drift; intrusive automation; approval fatigue; silent fallback or silent isolation downgrade; or irreversible state changes without explicit approval.
