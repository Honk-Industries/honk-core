# ADR-0006: Native Platform Primitives, No Legacy Compatibility Tax, Two-Binary Workspace, Budget Reservations, and Orthogonal Execution Backends

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0008` in part (see its header for the parts of decisions 4, 5 and 6)

## Context and problem

Product discovery for `skein` (Batches 1-3 plus follow-up engineering posture) resolved three open architectural tensions left after `ADR-0001` through `ADR-0005` and codified lessons from prior Honk Industries campaigns (`hermes-native`, FreeBSD/Lando2, DAISY/Ladybird/Chromium compiler & energy audits, Apple Container isolation audits, and `isolated_output` worker confinement):

1. **Compatibility & platform abstraction posture:** Supporting imaginary installed bases, legacy config aliases, and lowest-common-denominator OS wrappers drove significant bloat and fragility in Hermes. Honk Industries builds for its actual hardware (macOS 27.3 `arm64`, FreeBSD 15.2 `amd64`, modern Linux).
2. **Binary topology (`C1`):** A single executable containing both the worker and persistent daemon would break `ADR-0005` section 5's compile-time exclusion of LLM wire crates from `skein-node`.
3. **Strict spending caps under parallel delegation (`C2`):** Post-hoc accounting alone cannot prevent parallel delegated workers from overspending a shared tree budget; meanwhile, variable OpenRouter routes lack reliable pre-call upper bounds unless explicit ceilings are declared.
4. **Execution environment vs tool permissions (Apple Container & `isolated_output` lessons):** Prior Hermes audits (`apple-container-isolation`, `hermes-worker-confinement`) demonstrated real failure modes when execution posture and tool permissions were conflated: `mode="auto"` silently rewrote non-Git tasks into `isolated_output`, unsandboxed `mode="write"` wrote outside its worktree, vmnet `--internal` containers reached host Tailscale services (only `--network none` isolated network), missing digest-pinned images passed preflight, string-level mount parsing allowed `/out` shadowing, and full control-plane containerization was ruled NO-GO (8-14 custom daemons) while organic Apple Container adoption was 0%.
5. **Client sequencing (`C4`):** Building multiple rich UIs concurrently risks reproducing Hermes's 1.68M LOC multi-frontend sprawl.

## Constraints and requirements

- Preserve `ADR-0005` compile-time zero-LLM-dep exclusion and runtime credential isolation for `skein-node`.
- Preserve a permanently available blank execution baseline (`1 request, 1 response, attributable usage, clean exit`) with zero overhead from disabled components.
- Preserve implementation flexibility via clean behavioral contracts rather than prematurely locking internal implementations.
- Separate *where* an agent executes (execution backend) from *what* it is permitted to do (tool/capability policy).
- Never allow implicit container startup, silent fallback to host execution, or silent isolation downgrade.
- Establish native FreeBSD 15.2 build and execution compatibility during Phase 1.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Single executable with `skein node` subcommand | Simplest single-file distribution | Links LLM wire crate into the daemon binary, weakening `ADR-0005` section 5 from compile-time exclusion to runtime convention. |
| Lowest-common-denominator POSIX-only abstraction across macOS/FreeBSD/Linux | Single cross-OS code path | Forfeits native OS sandboxing (`Seatbelt`, `Capsicum`, `Landlock`), App Nap / energy efficiency (`kqueue`, `IOPMAssertion`, `proc_pid_rusage`), and platform-native peer auth (`getpeereid`, `SO_PEERCRED`). |
| Embed Apple Container directly in Phase 1 or containerize the control plane | Strong Linux micro-VM isolation everywhere | Prior Honk GO/NO-GO ruled full control-plane containerization NO-GO (8-14 daemons, +546 ms/call warm VM overhead, 0% organic adoption). Defining the clean Phase 2 boundary while deferring implementation avoids premature complexity. |
| Build TUI, `hermes-native` retarget, and The-Lounge-style web client simultaneously | Fast multi-surface coverage | Reproduces multi-frontend maintenance sprawl before the core event protocol stabilizes. |
| Post-hoc-only budget checks for parallel delegation | Simpler than pre-dispatch reservation | Allows concurrent workers to overshoot hard spending caps before reconciliation completes. |

## Decision

Adopt six binding architectural decisions reconciling product discovery with `ADR-0001` through `ADR-0005`:

1. **No legacy runtime compatibility tax; native platform primitives over lowest-common-denominator abstractions:**
   - Backwards compatibility is a preference, not an invariant. Accept breaking changes to internal APIs, config schemas, and experimental interfaces when they eliminate complexity or yield measurable efficiency, energy, or security gains. Delete obsolete code, shims, and deprecated aliases promptly.
   - Maintain **consistent behavioral contracts** across macOS 27.3 `arm64`, FreeBSD 15.2 `amd64`, and modern Linux while permitting **platform-specific native implementations** (`Seatbelt`/`kqueue`/`IOPMAssertion`/`proc_pid_rusage`/`getpeereid` on macOS; `Capsicum`/`kqueue`/`getpeereid` on FreeBSD; `Landlock`+`seccomp`+`bwrap`/`epoll`/`SO_PEERCRED` on Linux). Establish FreeBSD 15.2 native build + smoke execution in **Phase 1**.
   - **Runtime compatibility vs data portability:** Preserve access to historical conversations (`events.jsonl`), research artifacts, and accounting records (`usage.jsonl`) via documented formats and offline migration utilities rather than permanent runtime compatibility layers. Require explicit owner approval for destructive migrations.
2. **Isolated optimization experiments permitted; empirical bar for defaults:**
   - Treat optimization as **experimental systems research** targeting **correctly completed work** evaluated across **independently reported dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)** (never isolated token counts, throughput, or memory footprint alone). **Correctness is a hard constraint, never a weighted variable traded off for lower cost or energy**, and dollar cost, energy, and elapsed time must **never be collapsed into an arbitrary composite efficiency score** (preserving real tradeoffs such as local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O; measure full end-to-end outcomes (auxiliary inference, cache behavior, retries, delegation overhead, recovery costs) and prefer native OS primitives, deterministic execution, and **race-to-idle** where evidence supports them.
   - Permit isolated, measurable, reversible optimization experiments (compiler tuning, LTO, PGO, architecture-specific builds, modern OS APIs) independently of demonstrated production benefit.
   - Require empirical, reproducible justification distinguishing measured improvements from theoretical savings (without security, correctness, data-integrity, thermal, or UX regressions) before adopting any experimental optimization as a default, while preserving portable builds for actual Honk targets.
3. **Two sibling binaries from one workspace (`C1`, with `skein-node` conditional on Exp C):**
   - Preserve the two-binary workspace architecture (**`skein`** ephemeral CLI/worker containing Layers 1-3; **`skein-node`** optional persistent thin host daemon containing zero direct or transitive LLM wire crate dependencies and zero ambient provider credentials, `ADR-0005` section 5).
   - Implementing and deploying `skein-node` is **conditional on Experiment C** demonstrating operational requirements (disconnect-safe jobs, reattachment, or shared exclusive resource brokerage) that simpler one-shot execution and private per-run helpers cannot adequately satisfy (`ADR-0002`).
4. **Conservative atomic pre-dispatch spending reservations (`C2`):**
   - Under strict budget caps (especially parallel planner delegation and live proxy testing), enforce **atomic hierarchical pre-dispatch reservations** persisted durably across restarts/timeouts on verified bounded routes. Upper-bound calculations MUST cover **all billable components** (input, output, applicable cache read/write, reasoning, service-tier, and request fees, excluding or bounding multi-generation server-managed tool calls); **fail closed** when reliable upper bounds cannot be established.
   - Reconcile reservations post-response against provider-settled `usage.cost` and release surplus back to the tree budget. **Retain unsettled reservations** whenever an LLM or external operation enters `unknown` / `uncertain_external_effect` until reconciliation settles. Under strict caps, an explicit owner override **raises or amends the authorized budget cap** (audited event) rather than erasing or releasing unresolved liability; writing off an unresolved liability as an audited loss **never silently restores spendable capacity** under an unchanged hard cap. Distinguish client HTTP requests, provider-observed generations, captured `usage.cost` (capture agreement), and independently reconciled provider billing. Keep **ordinary usage accounting strictly independent** of strict budget enforcement.
5. **Orthogonal Execution Environment vs Tool Permissions + Backend Capability Matrix + planned optional Apple Container backend:**
   - Strictly separate **where** an agent executes (`ExecutionBackend` contract, established in **Phase 2**) from **what** it is permitted to do (declarative capability policy). Support native OS-sandboxed execution, read-only research, Git worktrees (explicit workspace scope, explicitly not an OS sandbox), isolated computation, and restricted artifact-only workflows.
   - **Per-backend capability matrix (reconciled from independent review):** Seatbelt (macOS), Capsicum (FreeBSD), and Landlock+seccomp+bwrap (Linux) are **not interchangeable implementations of identical guarantees** (particularly for running arbitrary external executables with dynamic loader/IPC/subprocess expectations). Every backend MUST publish an explicit capability matrix; unsupported requested confinements MUST **fail closed** (never silently downgraded or conflated with worktree scope or tool allowlists).
   - Include **Apple Container** as a **planned, optional execution backend** whose implementation is **deferred until empirically justified**. Any future Apple Container backend must satisfy the verified constraints from prior Honk audits:
     - Explicit opt-in only: **no implicit container startup** and **no silent fallback to host execution**.
     - Digest-pinned image with preflight existence check, `--cap-drop ALL`, explicit flag allowlist, resource limits, and deterministic verified teardown.
     - Explicit network policy defaulting to `--network none` (never treating vmnet `default`/`nat`/`--internal` as tailnet-isolated).
     - Explicit mount validation using `(st_dev, st_ino)` host-root blocklists, canonicalized guest targets (preventing `/out` shadowing), zero `mkdir` on refused paths, and credential isolation.
     - For artifact-only runs: durable pre-start record before launch, post-teardown `lstat`/`O_NOFOLLOW` bounded artifact promotion with SHA-256 verification, rejecting symlinks/FIFOs/sockets/device nodes/hardlinks.
6. **Interactive client sequencing (`C4`):**
   - Ship **CLI** (in `skein`) and a **thin, keyboard-driven, external TUI** first to prove the replayable event/RPC protocol.
   - Evaluate reusing `~/Code/hermes-native` (Swift/AppKit) versus building a The-Lounge-style self-hosted web client afterward, keeping all UIs outside `skein`.

## Rationale

These choices remove every identified contradiction across discovery and ADRs 0001-0005 without bloating the core. Two sibling binaries preserve mechanical compile-time isolation cleanly; pre-dispatch conservative reservations prevent parallel budget blowups while keeping billing ground truth decoupled; separating execution environment from tool permissions avoids repeating Hermes's confinement tangles; and rejecting unnecessary legacy compatibility tax frees the core to exploit native macOS/FreeBSD/Linux primitives directly.

## Tradeoffs and consequences

- **Makes easy:** Native OS energy/security integration, rapid schema/API simplification without shim debt, safe parallel delegation under hard USD caps, FreeBSD 15.2 portability from Phase 1, and clean future adoption of Apple Container without architectural rewrites.
- **Makes harder:** Strict-cap mode rejects unpinned/dynamic routes that lack declared worst-case ceilings; shipping two small binaries instead of one (mitigated by single workspace build); breaking internal upgrades require running offline migration utilities when formats evolve.
- **Costs:** Phase 2 must design the `ExecutionBackend` trait cleanly enough to accommodate both native OS sandboxes and a future Apple Container micro-VM backend without over-engineering before the second backend exists.

## Supporting evidence

- `PRD.md` (consolidated discovery requirements across Batches 1-3 and Q12).
- `RESEARCH.md` section 4 (extracted verified metrics and regression cases from `~/Code/hermes-native/docs/`, `~/wiki/projects/concepts/apple-container-isolation.md`, `~/wiki/projects/concepts/hermes-worker-confinement.md`, and `FINDINGS-REGISTER.md`).
- Owner decisions on C1, C2, C4, Apple Container posture, and compatibility policy (2026-12-19).

## Verification status

`partially verified: historical Apple Container, isolated_output, FreeBSD/Lando2, and hermes-native evidence verified from local records on 2026-12-19; two-binary workspace, pre-dispatch reservation engine, Phase 2 ExecutionBackend contract, and FreeBSD Phase 1 build remain unverified pending implementation.`

### Scoped Amendment — Phase 1 Exit Review Accounting Corrections (2026-12-20)

- **Live strict-cap dispatch unavailable:** strict budget caps are accepted only on loopback/local routes with explicit `pricing_bound` plus required `prompt_transform_overhead_bps` complete-envelope bounds; live external provider routes with a strict cap are refused at config validation (`strict_budget_unavailable_for_live_route`) until a defensible provider-enforced billing contract is verified. Ordinary provider usage capture remains distinct and available without a strict cap.
- **Accounting breaches preserve exposure:** reported cost above the reserved maximum, or response token counts above the declared prompt/completion bounds, durably transition the ledger operation to `AccountingBreach` (`SettleOverrun` frame). Actual reported exposure (including excessive-cost `Unknown.reported_cost_picos`) is preserved and never clipped to the reservation; subsequent reservations are refused pending reconciliation; `AccountingBreach` cannot be silently written off or converted to settled.
- **Historical measurements unchanged:** no confirmed defect invalidates the admitted macOS M1C timing evidence; it remains attributed to accepted revision `8f3c365`, not to corrected binaries.

### Scoped Amendment — Historical Log Format Naming (D3) (2026-12-20)

- The filenames `events.jsonl` and `usage.jsonl` cited in Decision item 1 (line 45) are superseded as the canonical storage format by Candidate 1 (ASCII-framed SHA-256 hash-chained log + external content-addressed blobs + `flock`) admitted in `ADR-0007`'s Phase 1 Cross-Platform Storage Admission amendment (2026-12-20). The underlying data-portability and offline-migration policy remains unchanged.

## Related decisions

- `ADR-0001`: core 4-layer runtime extended with explicit `ExecutionBackend` separation and C4 client sequencing.
- `ADR-0002`: refined to build FreeBSD 15.2 compatibility in Phase 1 and deploy `skein` + `skein-node` as two sibling binaries.
- `ADR-0003`: complemented by C2 conservative pre-dispatch reservations while keeping ordinary provider-settled billing independent.
- `ADR-0004`: Phase 0 benchmark methodology remains unchanged and seeds empirical baselines for optimization experiments.
- `ADR-0005`: reinforced by preserving compile-time zero-LLM-dep exclusion in `skein-node`, zero runtime compat shims, and external-first UI/backend discipline.
- `ADR-0007`: extends C2 reservation handling with mandatory retention of unsettled reservations under `unknown` outcomes and authority revalidation on resume/reconciliation.
