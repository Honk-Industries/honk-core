# ADR-0005: Structural Complexity Controls and Core Admission Policy

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: none

## Context and problem

Direct git-history and codebase inspection of stock Hermes (`NousResearch/hermes-agent` @ `2d275bd138`) revealed how an agent runtime grows into an unmaintainable monolith when nothing structurally gates additive changes:

- **92,478 commits** from **7,032 unique authors** in 18 months (2025-07 to 2026-12), accelerating from 7-32 commits/month to **20,829 commits in 2026-09 alone** (~694 commits/day).
- **~3.14M total source LOC** (excluding tests/venvs/build outputs): `apps/desktop` `1.48M` LOC (`src/` 1,271,853 + `electron/` 209,915), `hermes_cli/` `323,945` LOC, `agent/` `156,234` LOC, `gateway/` `132,495` LOC, `ui-tui/` `131,114` LOC, `web/src/` `70,938` LOC, `plugins/platforms/` `64,093` LOC, `persistence/sqlite/` `49,710` LOC, `tui_gateway/` `46,049` LOC, `cron/` `24,602` LOC, `pm/` `20,790` LOC, `kanban_db.py` `4,152` LOC.
- Individual helper modules grew larger than complete minimal agents: `agent/auxiliary_client.py` (`8,135` LOC), `agent/context_compressor.py` + `agent/conversation_compression.py` (`9,095` LOC combined), `slack/adapter.py` (`7,061` LOC), `telegram/adapter.py` (`6,666` LOC), `discord/adapter.py` (`6,598` LOC), `agent/chat_completion_helpers.py` (`3,890` LOC).
- Backward-compatibility accretion left `_config_version: 60`, `SCHEMA_VERSION: 35`, three overlapping transport stacks, phantom config keys (`prompt_caching.idle_warming`), and silent auxiliary fallback ladders.

With AI-assisted code generation, **writing code is cheap while permanent ownership is expensive**. Without binding admission rules and mechanical CI/test gates, `honk-core` will drift toward the same complexity failure mode regardless of its initial architecture (`ADR-0001`, `ADR-0002`).

## Constraints and requirements

- Optimize **mandatory execution-path complexity**, not merely aggregate repository LOC.
- Prevent feature creep, silent fallbacks, hidden background inference, and dual-engine accretion by construction wherever mechanically possible.
- Distinguish **enforceable invariants**, **proposed enforcement mechanisms**, and **unmeasured targets** honestly.
- Require an **owner-approved superseding ADR** to relax any constraint in this policy.
- Non-goals: bureaucratic per-commit paperwork or arbitrary line-count games that degrade readability.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Informal style guidance ("keep it small") without mechanical gates | Zero CI setup overhead | Fails immediately under high-velocity or agent-assisted iteration; Hermes reached 3.1M LOC one "reasonable" PR at a time. |
| Strict repository-wide total LOC cap including benchmarks, tests, and docs | Simple single metric | Penalizes thorough tests, verification harnesses, and ADRs while failing to target the real risk: mandatory runtime execution-path complexity. |
| Allow deprecated runtime fallbacks alongside new implementations for smooth transitions | Reduces short-term migration friction | Creates permanent dual-engine maintenance, phantom config keys, and untestable interaction matrices; offline migration utilities solve upgrades without polluting runtime code. |

## Decision

Adopt ten binding structural complexity controls and core admission rules for `honk-core`:

1. **External-first feature admission:** Default answer for any proposed capability is **outside `honk-core`**. Enforce strict **repository, process, protocol, and dependency boundaries**: frontends, chat bridges, schedulers, domain tools, and third-party harness wrappers live outside core crates and communicate only over versioned CLI, JSON-RPC, HTTP/SSE, or ACP contracts.
2. **Code-size and dependency ceilings (no metric gaming):**
   - CI-enforced ceiling of **`<10,000` handwritten LOC** for core runtime crates (Layers 1-3: wire, loop, policy/sandbox/session; `honk-node` separately bounded to `<2,000` LOC target; tests, docs, and benchmark harnesses excluded so verification is never penalized).
   - **`1,000` LOC/file review threshold** triggering mandatory decomposition or architectural review.
   - Explicit **dependency allowlist** and **transitive dependency auditing** in CI (rejecting kitchen-sink meta-SDKs and unaudited transitive pulls).
   - **Anti-gaming rule:** Artificial file splitting, dense one-liners, macro hiding, codegen obfuscation, or pushing mandatory execution-path logic into hidden workspace crates to bypass LOC thresholds is a policy violation. Review evaluates mandatory hot-path complexity, not vanity metrics.
3. **Fail-closed semantics everywhere:** Prohibit silent fallback ladders, inferred model/host routing, external credential borrowing (e.g., adopting Codex/Claude Code OAuth pools), unknown or phantom config keys (strict schema rejection at startup), and hidden/unrequested inference calls.
4. **One canonical implementation per concern:** Never keep parallel engines (e.g., dual compressors, triple transport gateways, or deprecated config aliases) in the runtime. Superseding a mechanism requires **deleting the replaced path in the same change**. One-off **offline migration utilities** are permitted to upgrade persisted artifacts out-of-band without carrying legacy code on the runtime path.
5. **Ephemeral workers and compile-time + credential isolation in `honk-node`:** Specialist execution defaults to ephemeral sandboxed processes (`ADR-0002`). The persistent `honk-node` binary is **prohibited from holding any direct or transitive dependency on LLM wire/client crates** and **prohibited from holding ambient provider API credentials** in its process environment or config; credentials are injected strictly into authorized worker invocations or isolated broker boundaries.
6. **Four mandatory PR/change admission gates:**
   - **Inclusion gate:** Document why the capability cannot live outside `honk-core` as a script, tool, or adapter.
   - **Maintenance-cost gate:** State ongoing ownership cost (platform matrix, schema impact, failure modes) under the premise that code generation is cheap and ownership is expensive.
   - **Deletion gate:** Identify deprecated/superseded code removed, or justify net complexity increase.
   - **Benchmark regression gate:** Compare against measured baselines (cold start, peak/idle RSS, wire bytes, binary size, idle egress). Thresholds are **derived strictly from measured Phase 0-1 baselines**, never invented guesses.
7. **Native OS primitives over embedded infrastructure:** Use `launchd`/cron/`systemd` for scheduling, Git hidden refs for checkpoints, OS sandboxes (`sandbox-exec`/`Capsicum`/`Landlock`+`bwrap`) for confinement, Tailscale for peer transport/identity, and standard CLI tools (`jq`, `rg`) for inspection rather than embedding schedulers, Kanban DBs, package managers, or custom FTS engines.
8. **Explicit context transformations at safe boundaries:** Context compaction, truncation, or summarization occurs only when explicitly requested/configured and only at **safe execution boundaries** (between completed turns, never mid-tool sequence). Transformations must **preserve authoritative execution state** in the append-only JSONL DAG and usage ledger; transformed views never overwrite or erase ground-truth history or billing records.
9. **Mechanical testing of all zero-tolerance invariants:** Every release/PR affecting core behavior must mechanically verify five zero-tolerance invariant suites:
   - *Accounting:* exact call/token conservation, provider-settled `usage.cost`, nullable unknown handling, zero `0.0` placeholders (`ADR-0003`).
   - *Idle inference:* `0` idle LLM calls and `0` unsolicited provider/catalog egress across the idle observation window (`ADR-0003`, `ADR-0004`).
   - *Disabled-component initialization:* disabled tools, MCP servers, context transforms, or optional subsystems perform zero startup initialization, zero child spawns, and zero network/disk allocation.
   - *Policy enforcement:* malformed policy/config fails closed at startup; non-overridable `deny` rules block credential paths; sandboxed execution denies non-allowlisted network egress.
   - *Interrupted mutation recovery:* simulated worker/node crash before receipt commit transitions runs to explicit `interrupted` state with zero automatic retry (`ADR-0003`).
10. **Strict constraint relaxation procedure:** No constraint in this ADR may be weakened, waived, or worked around by convention. Relaxing any rule requires an explicit **owner-approved superseding ADR** citing empirical evidence.

### Separation of Invariants, Proposed Enforcement, and Unmeasured Targets

| Category | Items | Current Status |
|---|---|---|
| **Enforceable invariants (binding design contracts)** | External-first boundaries; fail-closed config/routing/policy; single canonical path + delete on supersession; zero direct/transitive LLM deps and zero ambient provider creds in `honk-node`; explicit safe-boundary context transforms preserving authoritative DAG/billing state; 5 zero-tolerance test suites; owner-approved ADR to relax. | **Accepted policy** (`2026-12-19`); binding on all Phase 1+ code. |
| **Proposed enforcement mechanisms (not yet built)** | CI handwritten-LOC counter & 1K/file checker; `cargo-deny` + `cargo-tree` allowlist and transitive dep check (asserting `honk-node` dependency graph has zero `honk-wire` edge); strict-deny serde/config deserialization (`deny_unknown_fields`); automated PR template for the 4 gates; CI execution of the 5 invariant test suites; OS-level credential scoping between `honk-node` and workers. | **Proposed / unimplemented** (Phase 1-3 deliverables). |
| **Unmeasured targets** | `<10K` core LOC split across Layers 1-3, `<2K` LOC `honk-node`, exact regression thresholds for startup ms, binary size, peak/idle RSS, and wire overhead. | **Unmeasured**; performance thresholds will be derived empirically from Phase 0 / Stage S0-S1 and Phase 1 baseline runs (`BENCHMARK.md`). |

## Rationale

Code generation collapses the cost of adding features while leaving debugging, security auditing, cross-OS maintenance (macOS arm64 + FreeBSD 15.2), and incident response permanently expensive. Encoding Hermes's observed failure modes directly into compile-time boundaries, strict config parsing, dependency audits, and mechanical invariant tests keeps `honk-core` small by construction instead of relying on willpower.

## Tradeoffs and consequences

- **Makes easy:** Long-term solo/small-team maintainability, rapid security review, predictable execution-path behavior, native FreeBSD + macOS portability, and honest performance/cost attribution.
- **Makes harder:** Shipping ad-hoc convenience features inside the core; requires discipline to build external adapters/scripts, delete superseded paths immediately, and maintain CI/invariant test scaffolding.
- **Foreclosed / escape hatch:** Core cannot silently absorb UI, chat-platform, or heuristic helper bloat. Escape hatch is explicit: external repos/processes communicating over stable wire contracts, or an owner-approved superseding ADR with measured evidence.
- **Unresolved enforcement gaps (explicitly tracked):**
  1. CI LOC checks cannot mechanically detect all semantic metric gaming (macro obfuscation, logic stuffed into build scripts/external helper crates); human/adversarial review remains required.
  2. Compile-time crate separation blocks `honk-node` from calling LLM client code, but preventing `honk-node` from accessing provider credentials also requires OS/runtime credential scoping (separate env/broker injection) designed in Phase 3.
  3. Benchmark regression gates cannot set concrete numeric pass/fail thresholds until Phase 0 (S0-S1) and Phase 1 establish measured baselines.
  4. Final Phase 1 language confirmation (Rust primary vs Go fallback) determines exact dependency/workspace enforcement tooling (`cargo-deny`/`cargo-tree` vs Go module graph checks).

## Supporting evidence

- Local git/LOC audit of `NousResearch/hermes-agent` @ `2d275bd138` (`RESEARCH.md` section 1): `92,478` commits, `7,032` authors, `20,829` commits in 2026-09, `~3.14M` source LOC, `apps/desktop` `1.48M` LOC, `auxiliary_client.py` `8,135` LOC, dual compressors `9,095` LOC, `_config_version: 60`, `SCHEMA_VERSION: 35`.
- `ADR-0001`, `ADR-0002`, `ADR-0003`, `ADR-0004`.

## Verification status

`partially verified: historical Hermes growth evidence verified directly from local git repository (2d275bd138) on 2026-12-19; all proposed CI gates, dependency checks, invariant test suites, and measured benchmark thresholds remain unimplemented pending Phase 0-3.`

## Related decisions

- `ADR-0001`: establishes the `<10K` LOC original 4-layer core that this ADR protects against drift.
- `ADR-0002`: establishes ephemeral workers, thin `honk-node`, and external harness adapters constrained here.
- `ADR-0003`: defines the accounting, idle-inference, lease, and interrupted-recovery invariants that Section 9 requires testing mechanically.
- `ADR-0004`: defines the Phase 0 benchmark methodology that will supply measured baselines for Section 6 regression thresholds.
- `ADR-0006`: preserves Section 5's compile-time zero-LLM-dep rule via a two-binary workspace (`honk` + `honk-node`), rejects legacy runtime compatibility tax, and separates execution environment from tool permissions.
