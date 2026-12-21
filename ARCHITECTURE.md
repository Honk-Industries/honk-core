# honk-core Architecture

This document defines the accepted architecture for `honk-core`, reconciled with all investigation findings and owner corrections as of 2026-12-19. Every claim distinguishes **verified findings**, **design targets (unmeasured)**, and **untested assumptions**.

See `PRD.md` for consolidated product requirements, `ADR/` for formal decision records (`ADR-0001` through `ADR-0007`), and `RESEARCH.md` for source citations.

---

## 1. Architectural Decision Summary

1. **Build an original minimal harness (`honk-core`)** instead of reimplementing Hermes, forking Hermes, or adopting any existing harness wholesale (`ADR-0001`).
2. **Decouple the 5 axes coupled inside Hermes profiles**: Identity, State, Execution, Model, and Physical Host (`ADR-0002`).
3. **Adopt a 4-layer runtime in a two-binary workspace (`C1`, `ADR-0006`):** Prototyped first in zero-dependency Python 3 stdlib (Phase 0 wire proof and benchmark), then built as **two sibling native binaries** from one Rust workspace: **`honk`** (ephemeral CLI/worker, Layers 1-3) and **`honk-node`** (optional persistent thin daemon with zero direct or transitive LLM wire crate dependency and zero ambient provider credentials). Establish native **FreeBSD 15.2** build and execution compatibility in **Phase 1** alongside macOS 27.3 `arm64` and Linux (Go remains the sole fallback if build/onboarding simplicity outweighs Rust).
4. **Enforce realistic operational boundaries** (`ADR-0003`):
   - Resource leases are **coordinator-enforced**, not automatically kernel-enforced; all access paths must honor them or be isolated behind the broker.
   - Persistent host nodes still consume some **unmeasured idle RAM and control-plane/OS network traffic**; the invariant is **zero idle inference and zero unsolicited provider/catalog API traffic**, not literal zero bytes on the wire.
   - Durable messaging and idempotency keys prevent duplicate coordinator acceptance (**at-most-once** automatic replay), **not** true exactly-once external side effects.
   - All projected `honk-core` resource numbers remain **design targets (unmeasured)** until profiled on target hosts.
5. **Bind structural complexity and admission controls** (`ADR-0005`):
   - Optimize **mandatory execution-path complexity**, not aggregate repo LOC; treat code generation as cheap and permanent ownership as expensive.
   - External-first feature admission; CI-enforced `<10K` handwritten core LOC (Layers 1-3), `1K` LOC/file review threshold, dependency allowlist + transitive auditing, no metric gaming.
   - Fail closed (no silent fallbacks, inferred routing, external credential borrowing, unknown config keys, or hidden inference); one canonical path per concern with deletion on supersession (offline migration utilities permitted).
   - Prohibit direct/transitive LLM client dependencies and provider credential access in `honk-node`.
   - Explicit context transformations only at safe execution boundaries, preserving authoritative append-only DAG/billing state; mechanically test all six zero-tolerance invariant suites (`BENCHMARK.md:95-101`, `ADR-0005` D-2 amendment, 2026-12-20); require owner-approved superseding ADRs to relax constraints.
6. **Native platform primitives, no legacy compatibility tax, pre-dispatch reservations, and orthogonal execution backends** (`ADR-0006`):
   - Backwards compatibility is a preference, not an invariant; prefer native OS primitives under consistent behavioral contracts over lowest-common-denominator shims; separate runtime compatibility from offline data portability.
   - Permit isolated, measurable, reversible optimization experiments independently of demonstrated production benefit, requiring empirical justification before adopting as defaults.
   - Under strict caps (`C2`), enforce conservative atomic pre-dispatch reservations (requiring explicit token and worst-case rate ceilings; fail closed when unestablished) with post-response reconciliation against provider-settled `usage.cost`; keep ordinary usage accounting independent.
   - Strictly separate **where** an agent executes (`ExecutionBackend`, established in Phase 2, with **Apple Container** as a planned optional backend deferred until justified) from **what** tools it is permitted to run (declarative capability policy); zero implicit container startup or silent fallback to host execution.
   - Client sequencing (`C4`): CLI + thin external TUI first; evaluate `hermes-native` reuse vs The-Lounge-style self-hosted web client afterward.

---

## 2. Four-Layer Core Runtime

```text
Layer 4: Surfaces, Adapters & Optional Host Node (interchangeable, zero core coupling)
  - CLI (`honk run`, `honk chat`), JSONL/RPC stdio, ACP adapter
  - Lightweight client-side static DAG runner (deterministic scripts + bounded LLM runs)
  - Thin External Harness Adapters (wrap stock Hermes, Codex, Pi, etc. during migration)
  - Optional thin Tailscale host executor (`honk-node`: POST /runs + replayable SSE)
------------------------------------------------------------------------------
Layer 3: Session, Policy, Hooks & Execution Sandbox
  - Single authoritative per-thread store + optional reconstructible indexes
    (single-writer ownership, monotonic sequencing, SIGKILL vs power-loss tiers,
    pre-dispatch intent + settlement receipts, blob publication ordering,
    privacy-scoped dedup, independent verified backup recovery; Candidate 1
    canonical on tested macOS APFS and FreeBSD 15.2/ZFS, no Round B authorized;
    see `ADR-0007` 2026-12-20 amendment)
  - Declarative fail-closed policy engine (`allow | ask | deny` + path/command globs;
    non-overridable `deny`; refuses startup on malformed policy)
  - Deterministic hook runner (`PreToolUse`, `PostToolUse`, `PreCompact`; exit 2 vetoes)
  - OS Sandbox wrapper per tool subprocess (macOS Seatbelt `sandbox-exec`,
    FreeBSD `Capsicum`/unprivileged sandbox, Linux `Landlock`/`seccomp`/`bwrap`;
    network denied by default)
  - Optional hidden-Git-ref workspace checkpoints (no user branch pollution)
------------------------------------------------------------------------------
Layer 2: Pure Deterministic Agent Loop (in-memory state machine)
  - Explicit inputs: `(system_prompt, messages, tools, route_pin, budgets)`
  - Zero ambient globals, zero auto-discovered skills/plugins, zero idle timers
  - Hard per-run caps: `max_calls`, `max_usd` (on provider-billed cost),
    `max_wall_seconds`, `max_retries=0` default
  - Explicit opt-in transforms only (compaction off by default; zero hidden aux calls)
------------------------------------------------------------------------------
Layer 1: Pure Single-Call Wire & Accounting Engine
  - Strict invariant: `1 invoke() == 1 HTTP request`
  - Explicit route pin (`src/config.rs:31-66,108-113`): `(base_url, model,
    provider_only -> provider.only, allow_fallbacks: false,
    expected_response_provider)` plus optional wire/bound fields; budget cap
    lives separately in `budget.cap_usd` (`data_collection` and
    `reasoning_effort` are not implemented in `src/config.rs`)
  - Ground-truth billing: captures inline provider `usage.cost`,
    `usage.cost_details.upstream_inference_cost`, `response.provider`, `response.id`,
    cache status header; three billing states (`Settled`, `VerifiedZero` with
    explicit reason, nullable `Unknown`; never `0.0` placeholder; `included`
    dropped per `ADR-0003` D-1 amendment, 2026-12-20); optional out-of-band
    generation backfill
  - Zero startup catalog fetches (`models.dev` / `/api/v1/models` never on hot path)
```

### Proven Patterns Borrowed (and Anti-Patterns Rejected)

| Source System | Pattern Adopted in `honk-core` | Anti-Pattern Explicitly Rejected |
|---|---|---|
| **Pi** (`pi-mono`) | Strict layered core (`wire -> loop -> cli`), 4 minimal default tools (`read/write/edit/exec`), tree-structured session model (informing our mechanism-agnostic `ADR-0007` invariants), zero hidden background inference. | Static catalog `calculateCost()` billing, Node/`jiti` runtime dependency tree, lack of OS sandbox, unlocked un-fsynced JSONL writes and in-place v1/v2 migration on open. |
| **Codex** (`openai/codex`) | OS kernel sandboxing (`Seatbelt`/`Landlock`+`seccomp`+`bwrap`), destination-checked egress proxy, typed JSON-RPC server protocol, orthogonal `approval` x `sandbox`. | OpenAI-specific encrypted compaction items (#45401), `is_openai()` feature gates (#42313), hidden composer predictions. |
| **T3 Code** (`t3code`) | Event-sourced `Orchestrator -> EventSink -> EffectWorker` outbox for control plane, hidden Git refs for checkpoints, strict server-owns-workspace boundary. | Shipping a full Electron/web UI inside the harness (attach T3 Code externally via RPC/ACP if ever wanted). |
| **OpenCode** (v2) | Single-call pure `ai` layer (`1 call = 1 HTTP request`), declarative `allow | ask | deny` glob rules, explicit opt-out flags for compaction/pruning. | Static `models.dev` billing drift (#47788), mandatory startup catalog fetch (#4959), 144 MB Bun binary, hidden title/summary calls. |
| **Goose** (`block/goose`) | Decoupled `POST /runs` + replayable SSE (`Last-Event-ID`, PR #7834), ACP interop, fail-closed startup abort on malformed policy YAML (PR #7458). | Opaque automatic lead/worker model wrappers (removed in PR #7989), heavy MCP-first Electron coupling. |
| **Aider** | Deterministic zero-inference Tree-sitter/graph RepoMap, explicit caller-driven Architect/Editor splits with separate billing. | LiteLLM catalog pricing drift, lack of general tool/sandbox/MCP boundaries. |
| **Claude Code** | Deterministic `PreToolUse`/`PostToolUse`/`PreCompact` veto hooks (exit code 2), non-overridable `deny` rules. | Proprietary closed-source binary, vendor lock-in, default-on idle/precomputed compaction. |
| **Hermes** | Specialist domain separation, raw wire request dumping for verification, `@gepa`/`@oracle` benchmark and adversarial audit discipline. | `2.46M` prod-line (`5.42M` total source) monolith, unified gateway `#106742` (`+184,316/-48,158` all-file diff across 1,968 files incl. tests/TS/docs) + mandatory CLI daemon auto-spawn, 2,269 B mandatory prompt floor, ambient `HERMES_HOME`, silent aux fallbacks, `0.0` billing placeholders, eager idle MCP children. |

---

## 3. Five-Axis Decoupled Distributed Architecture

Instead of running one resident application/profile directory per specialist, `honk-core` separates five orthogonal concerns:

| Axis | Artifact / Mechanism | Ownership & Lifecycle |
|---|---|---|
| **1. Identity** | Immutable declarative manifest (`profile.toml` in git): system prompt ref, tool allowlist, permission policy, required host capabilities, required resource leases. | Version-controlled data. Portable across all hosts with zero per-host config drift. |
| **2. State** | **(a) Thread State:** Single authoritative per-thread durable store + optional reconstructible indexes (`ADR-0007` 2026-12-20 amendment: Candidate 1 canonical on tested macOS APFS and FreeBSD 15.2/ZFS; no Round B authorized) addressed by `thread_id`. **(b) Stateful Resource State:** Prefer private per-run MCP processes where feasible; isolate genuinely shared external sessions behind an explicit **Resource Lease** with stale-owner fencing (`ADR-0003`). | Thread state is durable on disk independent of process lifetime (separating data inspection/export from authority to resume consequential execution). Stateful helpers lazy-spawn and idle-reap cleanly. |
| **3. Execution** | Ephemeral OS-sandboxed `honk` subprocess spawned per task/turn, exiting on completion. | Zero idle worker RAM, zero fd accumulation, per-run budget and sandbox isolation (with published per-backend capability matrices). |
| **4. Model** | Explicit **Route Pin** (`src/config.rs:31-66,108-113`): `route.{base_url, model, provider_only, allow_fallbacks: false, expected_response_provider}`; optional budget cap in `budget.cap_usd` (not on `RouteConfig`). | Evaluated per call with fail-closed validation. No silent fallback ladders. |
| **5. Physical Host (conditional `honk-node`)** | Local-first execution + Phase 1 native FreeBSD 15.2 execution; optional thin Tailscale executor binary (`honk-node`, conditional on Exp C evidence) across Honk (macOS arm64), Mini (macOS arm64, always-on), and Lando2 (FreeBSD 15.2 amd64). | Persistent host daemon, durable inbox/outbox, and shared broker leases are implemented only when Exp C demonstrates operational needs beyond one-shot execution and private per-run helpers. |

```text
Caller (CLI / Static DAG Runner / External UI)
  |  explicit target, capability tag, or explicit planner escalation
  v
Deterministic Capability Router (pure library, zero inference)
  |  resolves: profile.toml + route_pin + target_host + required_leases
  |  mandatory idempotency_key + authenticated transport identity
  v  HTTPS over Tailscale (POST /runs + replayable SSE GET /runs/{id}/events)
+---------------------------+---------------------------+---------------------------+
| honk-node @ Honk (macOS)  | honk-node @ Mini (macOS)  | honk-node @ Lando2 (FBSD) |
| caps: arm64, darwin, wii, | caps: always_on, wol,     | caps: freebsd15, zfs,     |
|       rea_tools, local_ml |       infra, relay        |       amd64, network      |
+---------------------------+---------------------------+---------------------------+
| Inside each honk-node (idle: zero LLM calls; non-zero unmeasured RAM/OS traffic): |
|  1. Durable Inbox/Outbox (keyed by idempotency_key; states: queued | leased |     |
|     running | awaiting_approval | completed | failed | interrupted)               |
|  2. Coordinator Lease Manager (per-resource exclusive FIFO lock + TTL/crash reap; |
|     enforced only across paths routed through the broker / isolated credentials)  |
|  3. Ephemeral Executor: spawns OS-sandboxed `honk-core run` or Harness Adapter    |
|  4. Standardized `usage_event` emitter (provider-settled cost, nullable unknowns) |
+-----------------------------------------------------------------------------------+
```

### Operational Reality & Boundary Invariants (Post-Correction)
1. **Coordinator-enforced leases, stale-owner fencing & private-process preference (`ADR-0003`):** Prefer private per-run MCP processes wherever feasible. For genuinely shared stateful resources, leases are coordinator-enforced (not automatically kernel-enforced), identified independently of receiving host, require brokered socket/credential isolation across all access paths, and enforce **stale-owner fencing** (monotonic generation token or verified prior-owner termination) before reassignment.
2. **Delivery semantics (`ADR-0003`):** Mandatory `idempotency_key` deduplicates coordinator dispatch and crash recovery marks in-flight runs `interrupted` without automatic retry (at-most-once execution). External side effects (sending mail, remote mutations) cannot be guaranteed exactly-once unless the downstream API itself supports idempotency.
3. **Idle footprint & conditional two-binary `honk-node` isolation (`ADR-0002`, `ADR-0003`, `ADR-0005`, `ADR-0006`):** `honk` and conditional `honk-node` compile as two sibling binaries from one workspace; `honk-node` (built only if Exp C justifies a persistent daemon) is prohibited at compile time from importing any direct or transitive LLM client crate and prohibited at runtime from holding ambient provider credentials. Any persistent node consumes unmeasured resident memory and Tailscale/OS/heartbeat transport traffic, both of which must be empirically measured rather than assumed zero.
4. **Fail-closed capability routing (`ADR-0002`, `ADR-0005`):** Explicit targets (`@infra`, capability tags, DAG steps) dispatch deterministically with zero LLM hop; ambiguous natural-language inputs fail closed and escalate to an explicit planner run. Unknown config keys and malformed policies fail closed at startup.
5. **Safe-boundary dependency-preserving context transforms & execution control (`ADR-0005`, `ADR-0006`):** Compaction/pruning, cooperative `pause`/`resume`, and mid-turn `steer` occur strictly at safe execution boundaries, preserving authoritative execution/billing records and explicit context dependencies untouched in the authoritative per-thread store; pending instructions are acknowledged, ordered, and never silently discarded.
6. **Orthogonal Execution Environment vs Tool Permissions + Backend Capability Matrix (`ADR-0006`):** *Where* an agent runs (`ExecutionBackend`: native OS sandbox, Git worktree workspace scope, or planned optional Apple Container micro-VM) is strictly orthogonal to *what* it is allowed to do (declarative capability policy). Seatbelt, Capsicum, and Landlock+seccomp+bwrap are not interchangeable; each backend publishes a capability matrix and fails closed on unsupported confinements. No implicit container startup, no silent posture rewrites, and no silent fallback from container to host execution.
7. **Strict-cap pre-dispatch reservation vs ordinary accounting (`ADR-0006`, `ADR-0007`):** Strict budget mode reserves conservative worst-case upper bounds covering **all billable components** durably and atomically before dispatch (failing closed whenever reliable upper bounds cannot be established), **retains unsettled reservations throughout `unknown` / `uncertain_external_effect` outcomes** (an explicit owner override raises or amends the authorized cap as an audited event rather than erasing or releasing unresolved liability, and writing off a loss never silently restores spendable capacity under an unchanged cap), and reconciles against provider-settled `usage.cost` afterward. Ordinary usage accounting remains independent of strict budget enforcement.
8. **Storage, data-vs-authority recovery, authority revalidation, blob GC safety, scoped read hygiene & provenance (`ADR-0005`, `ADR-0007`):** Single authoritative store per thread (reconstructible disposable indexes permitted; authoritative dual-store splits prohibited); separate **independent data recovery** (inspect/export from backups) from **authority to resume consequential spending/external effects** (stale backups fail closed into read-only/blocked state without reconciliation, exclusive ownership, or an authorized new epoch + fresh budget); durable pre-dispatch intent + settlement receipts preserving `uncertain_external_effect` with zero automatic retry and **mandatory revalidation of current dispatch and reconciliation authority** on resume; distinguish `SIGKILL` process crashes from power-loss durability, local checkpoint rewind from external effects, and causal latency profiling from direct energy measurement; blob publication strictly before referencing events with GC race protection and privacy-scoped deduplication; scoped side-effect-free reads; bounded systematic crash testing (without implying exhaustive coverage); authenticated artifact digests, out-of-band release provenance (no in-binary self-updater), and language-neutral dependency governance. Atomic `rename(2)` (namespace publication, not a durability barrier) and lossless divergence do not guarantee safe concurrent execution or universal filesystem semantics.

---

## 4. Rejected Alternatives

| Alternative | Status | Primary Evidence for Rejection |
|---|---|---|
| **Independently reimplement Hermes** | Rejected (`ADR-0001`) | Inherits a `2.46M` prod-line (`5.42M` total source) architectural surface (unified gateway `#106742` + Electron + Kanban + curator + plugin PM + ambient globals) and creates permanent upstream parity chase (`_config_version: 60`, `SCHEMA_VERSION: 35`). |
| **Maintain a local Hermes fork** | Rejected (`ADR-0001`) | Conflicts with Honk policy to preserve stock upstream Hermes; high daily rebase churn across accounting and cache-lifecycle modules. |
| **Adopt Pi / Codex / OpenCode / Goose / Aider wholesale** | Rejected (`ADR-0001`) | Every candidate fails at least two hard requirements (static catalog billing, OS sandbox absence, OpenAI/vendor lock-in, Bun/Node FreeBSD gaps, or hidden background inference). |
| **Adopt Claude Code** | Disqualified (`ADR-0001`) | Proprietary closed-source binary ("All rights reserved", Commercial ToS), modification forbidden, Anthropic-only, default idle compaction. |
| **Adopt T3 Code as harness** | Category mismatch (`ADR-0001`) | Control plane wrapping external CLIs, not an inference runtime; retained as a potential external UI over ACP/RPC. |
| **Persistent agent daemons per specialist** | Rejected (`ADR-0002`) | Conflates durable thread history with resident processes; drives RSS/fd bloat and idle timer leakage. |
| **Distributed actor framework / workflow broker** | Rejected (`ADR-0002`) | Disproportionate operational complexity for a 3-host personal/research tailnet; a durable inbox + static client-side DAG runner covers actual workloads. |

---

## 5. Phased Implementation Roadmap

*(Live milestone status and stop gates live in `HANDOFF.md`; Phase 0 and Phase 1 are complete on macOS and FreeBSD 15.2.)*

| Phase | Scope | Stack & Complexity Target | Exit Gate |
|---|---|---|---|
| **Phase 0: Control & Wire Proof** | Build offline loopback `mock_server.py` (enforced loopback-only OS network) + Clean-Room Tier 0 stateless runner; run Stage S0 (`$0.00`, >=35m idle) first, then add S1 live forwarder + hard USD breaker for approved Stage S1 against **Hermes Zero** (control), Stock Hermes, Optimized Production, and locally installed Pi/OpenCode/Codex. | Zero-dep Python 3 stdlib (~500 LOC total) | Empirical measurements replace all unmeasured assumptions and seed `ADR-0005` baseline regression thresholds. |
| **Phase 1: `honk-core` Layers 1-2 (`honk` binary + FreeBSD compat + Storage Spike)** | Native `honk` binary (blank single-call baseline, atomic pre-dispatch reservations + independent billing ledger, durable intent/receipts; `cancel`/`pause`/`resume`/`steer` explicitly deferred to Phase 2 per `HANDOFF.md:8,43,95`) + Round A storage spike (Candidate 1 admitted canonical on tested macOS APFS and FreeBSD 15.2/ZFS; Candidate 4 frozen; no Round B authorized per `ADR-0007` 2026-12-20 amendment) + `ADR-0005`/`ADR-0007` CI checks + native FreeBSD 15.2 build/smoke execution. | Rust primary / Go fallback (~3,000 LOC target, unmeasured) | Wire conservation, disabled-component init, idle-inference, real-storage `SIGKILL`/concurrency/backup-recovery tests pass on Honk (macOS arm64) and Lando2 (FreeBSD 15.2); Candidate 1 admitted via ADR amendment; beats Hermes Zero on measured non-inference metrics. |
| **Phase 2: Layer 3 (Execution Boundary, Sandbox, Policy, 4 Tools, Hooks)** | Clean `ExecutionBackend` contract (preserving native execution, read-only research, Git worktrees, isolated computation, artifact-only workflows; Apple Container interface boundary defined, backend deferred), `cancel`/`pause`/`resume`/`steer` contract (deferred from Phase 1 per `HANDOFF.md:8,43,95`), `read/write/edit/exec` tools, declarative fail-closed policy engine, exit-2 veto hooks, OS sandboxes (Seatbelt / Capsicum / Landlock+bwrap), thin external TUI prototype (start is an owner decision after Phase 2A; design spec and golden transcripts in `honk-tui-golden/`). | Rust (~3,500 LOC target) | Adversarial policy/sandbox fail-closed suite (`BENCHMARK.md:95-101`, `ADR-0005` D-2 amendment) passes (credential-path blocks, sandboxed network deny, malformed policy/unknown-key startup abort, zero silent host fallback). |
| **Phase 3: Selective Layer 4 Capabilities (`honk-node` sibling binary)** | Lazy per-run MCP attachment, deterministic Tree-sitter RepoMap helper, optional opt-in cache markers (zero warming), sibling `honk-node` binary (POST+SSE+leases+artifact retrieval+harness adapters, compile-time zero LLM deps, zero ambient provider creds), lightweight static DAG runner; optional Apple Container backend only if empirically justified; evaluate `hermes-native` reuse vs The-Lounge web client. | Rust (~3,000-5,000 LOC target; Layers 1-3 `<10K` LOC, `honk-node` `<2K` LOC) | Benchmarks prove lazy MCP + RepoMap reduce total task cost; interrupted-mutation recovery + `honk-node` zero-LLM-dep checks pass; `honk-node` idle RAM/network measured on Honk, Mini, and Lando2. |
| **Phase 4: Shadow Specialist Migration** | Shadow-run one stateless specialist alongside stock Hermes on paired workloads; verify correctness, billing, and rollback before any owner-approved cutover. | Routing/config only; stock Hermes intact | Zero invariant/correctness regressions, measured improvement with 95% bootstrap CI, verified rollback, explicit owner sign-off. |
