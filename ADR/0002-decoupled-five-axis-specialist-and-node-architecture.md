# ADR-0002: Five-Axis Decoupled Specialists, Ephemeral Workers, Thin Host Nodes, and External Harness Adapters

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: none

## Context and problem

In the existing Hermes specialist fleet, every specialist (`comms`, `rea`, `diagnostics`, `darwin`, `wii`, `oracle`, `fly`, `gepa`, `infra`) is packaged as a full Hermes profile directory (`SOUL.md`, `config.yaml`, `state.db`, `skills/`, `cache/`, `logs/`). Observed fleet pathologies include:

- Per-profile config drift and heavyweight runtime footprint (multiplexed gateway + eager MCP child processes + per-profile SQLite databases and caches even for rarely invoked specialists).
- Global HTTP run serialization (`max_concurrent_runs: 1`) blocking unrelated stateless specialists while failing to prevent cross-session interleaving on shared stateful MCP servers (`rea`).
- High orchestrator dispatch overhead (LLM hop cost and CLI spawn latency) for explicit/deterministic tasks.
- Lack of native coverage on FreeBSD 15.2 (`Lando2`) due to heavy Python dependency builds.

## Constraints and requirements

- Preserve independently addressable specialists without making each specialist a separate resident application.
- Support native execution across macOS arm64 (Honk, Mini) and FreeBSD 15.2 amd64 (Lando2).
- Enforce explicit, diffable per-specialist permissions and model routes.
- Serialize access to stateful external resources without blocking independent stateless work.
- Preserve compatibility with existing Hermes specialists and deterministic utility scripts during incremental adoption.
- Non-goals: distributed consensus, mid-turn cross-host failover, or heavy workflow/actor brokers.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Resident persistent agent per specialist | Matches current Hermes Bot Chat model | Conflates durable conversation state with resident processes; drives idle RAM/fd bloat, config drift, and background timer leakage. |
| Full distributed actor framework (Erlang/Akka/Ray-style) | Clean mailbox isolation and location transparency | Excessive cluster/supervision complexity for a 3-host personal/research tailnet; only the single-writer durable FIFO inbox primitive is needed. |
| Centralized workflow broker (Temporal / Airflow / LangGraph server) | Rich retry and DAG orchestration | Adds external broker/database operational burden unjustified for local/3-host deterministic + LLM pipelines. |
| Pure SSH one-shot scripting without a host node | Zero resident node footprint | Lacks durable async run inbox/outbox, replayable SSE streaming, unified usage streaming, and centralized coordinator leases for stateful MCP servers. |

## Decision

Decouple specialist execution across five orthogonal axes:

1. **Identity:** Immutable declarative manifests (`profile.toml` in git) specifying prompt, tool allowlist, permission policy, required host capabilities, and required resource leases.
2. **State:** Separate durable thread history (append-only JSONL DAG + `usage.jsonl`) from stateful external resources (isolated behind explicit turn-scoped **Resource Leases** with lazy spawn and idle reap).
3. **Execution:** **Ephemeral OS-sandboxed workers** (`honk-core run`) spawned per task/turn and exiting on completion.
4. **Model:** Explicit per-call or profile-default **Route Pin** `(provider, model, upstream_only, allow_fallbacks=false, max_usd)`, fail-closed.
5. **Physical Host:** Thin Tailscale executor binary (`honk-node`, single native binary on macOS arm64 + FreeBSD 15.2 + Linux) advertising static host capabilities, authenticating callers via transport/Tailscale identity, running a durable inbox/outbox (`POST /runs` + replayable SSE `Last-Event-ID`), enforcing coordinator-level resource leases, and spawning ephemeral workers or thin **External Harness Adapters** (for stock Hermes, Codex, Pi, etc.).

Add deterministic **Capability Routing** (pure library, fail-closed abstain to explicit planner on ambiguity) and a lightweight client-side **static DAG runner** for chaining deterministic scripts with bounded LLM runs.

## Rationale

Separating identity, state, execution, model, and host eliminates per-specialist resident overhead and config drift while keeping specialists independently addressable and cleanly scoped. Thin native host nodes give Lando2 a first-class FreeBSD worker without compiling Python dependency stacks, allow stateless specialists to run concurrently, and isolate stateful resources behind explicit leases.

## Tradeoffs and consequences

- **Makes easy:** Portable declarative specialists, concurrent stateless runs, native FreeBSD execution on Lando2, incremental migration via external harness adapters, and reproducible per-run sandboxing.
- **Makes harder:** Cold process startup per turn and cold lazy-spawn latency on first leased MCP call; no live mid-turn cross-host state migration.
- **Operational constraints:** See `ADR-0003` for mandatory boundaries on coordinator-enforced leases, at-most-once delivery semantics, non-zero idle node RAM/transport traffic, and unmeasured resource targets.
- **Costs:** Maintaining a thin `honk-node` binary (~2,000 LOC target) across macOS and FreeBSD.

## Supporting evidence

- `ARCHITECTURE.md` section 3.
- Preserved local fleet reports (`UPSTREAM-FEATURE-REQUEST-STATEFUL-MCP-SESSION-EXCLUSIVITY.md`, `HONK-INDUSTRIES-INFRASTRUCTURE-ASSET-REGISTER.md`, `REA-PROFILE-CONFIG-DRIFT-20261218.md`).

## Verification status

`unverified: architecture accepted at design level on 2026-12-19; no honk-node or ephemeral worker code implemented or profiled yet.`

## Related decisions

- `ADR-0001`: defines the 4-layer `honk-core` runtime executed by ephemeral workers.
- `ADR-0003`: records mandatory owner corrections constraining leases, delivery guarantees, and idle resource accounting in this architecture.
- `ADR-0005`: prohibits direct/transitive LLM client dependencies and provider credential access in `honk-node` and enforces external-first feature admission.
- `ADR-0006`: formalizes the two-binary workspace (`honk` + `honk-node`), Phase 1 FreeBSD 15.2 compatibility, and orthogonal `ExecutionBackend` boundary.
- `ADR-0007` (proposed): preserves single-writer and independent recovery invariants without prematurely selecting CAS, SQLite, or resident coordination.
