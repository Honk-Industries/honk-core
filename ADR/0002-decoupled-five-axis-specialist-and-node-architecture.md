# ADR-0002: Five-Axis Decoupled Specialists, Ephemeral Workers, Thin Host Nodes, and External Harness Adapters

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0008` in part (the five axes as binding structure, kept as vocabulary; the capability router)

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

Decouple specialist execution across five orthogonal axes (**binding conceptual separation**, with persistent daemon/node machinery explicitly **conditional on Exp C evidence** rather than mandatory from Phase 1):

1. **Identity (binding):** Immutable declarative manifests (`profile.toml` in git) specifying prompt, tool allowlist, permission policy, required host capabilities, and required resource leases.
2. **State (binding):** Separate durable thread history (single authoritative store per `ADR-0007`, mechanism selected empirically in Phase 1) from stateful external resources. Prefer **private per-run MCP processes** whenever semantics and resource cost permit; isolate genuinely shared stateful external resources behind explicit turn-scoped **Resource Leases** with stale-owner fencing (`ADR-0003`).
3. **Execution (binding):** **Ephemeral OS-sandboxed workers** (`skein`) spawned per task/turn and exiting on completion.
4. **Model (binding):** Explicit per-call or profile-default **Route Pin** `(provider, model, upstream_only, allow_fallbacks=false, max_usd)`, fail-closed.
5. **Physical Host & Persistent Node (conditional mechanism):** Support local execution first and native FreeBSD 15.2 execution in Phase 1. Keep the persistent Tailscale executor binary (`skein-node`, `POST /runs` + replayable SSE, coordinator lease broker, external harness adapters) and deterministic capability router/static DAG runner as **conditional Phase 3 mechanisms**, built only when Experiment C demonstrates operational needs (disconnect-safe jobs, reattachment, or shared exclusive resource brokerage) that simpler one-shot local/remote execution and private per-run helpers cannot satisfy.

### Independent Critique & Owner Disposition (2026-12-19)
- Independent adversarial review (`reviews/2026-12-19-independent-reviews-gpt-6.3-astra.md`) noted preserved fleet evidence (9 profiles already multiplexed on 1 gateway, abstention on every organic message in prefix routing, intentional UI edits vs accidental drift, Lando2 on-demand workload) weakened the case for a mandatory persistent distributed daemon.
- **Owner disposition:** Preserved declarative specialists and 5-axis decoupling as binding product architecture, while making the persistent `skein-node` daemon, capability router, and DAG runner explicitly conditional on Exp C evidence and preferring private per-run MCP processes before shared brokers.

## Rationale

Separating identity, state, execution, model, and host eliminates per-specialist resident overhead and config drift while keeping specialists independently addressable and cleanly scoped. Thin native host nodes give Lando2 a first-class FreeBSD worker without compiling Python dependency stacks, allow stateless specialists to run concurrently, and isolate stateful resources behind explicit leases.

## Tradeoffs and consequences

- **Makes easy:** Portable declarative specialists, concurrent stateless runs, native FreeBSD execution on Lando2, incremental migration via external harness adapters, and reproducible per-run sandboxing.
- **Makes harder:** Cold process startup per turn and cold lazy-spawn latency on first leased MCP call; no live mid-turn cross-host state migration.
- **Operational constraints:** See `ADR-0003` for mandatory boundaries on coordinator-enforced leases, at-most-once delivery semantics, non-zero idle node RAM/transport traffic, and unmeasured resource targets.
- **Costs:** Maintaining a thin `skein-node` binary (~2,000 LOC target) across macOS and FreeBSD.

## Supporting evidence

- `ARCHITECTURE.md` section 3.
- Preserved local fleet reports (`UPSTREAM-FEATURE-REQUEST-STATEFUL-MCP-SESSION-EXCLUSIVITY.md`, `HONK-INDUSTRIES-INFRASTRUCTURE-ASSET-REGISTER.md`, `REA-PROFILE-CONFIG-DRIFT-20261218.md`).

## Verification status

`unverified: architecture accepted at design level on 2026-12-19; no skein-node or ephemeral worker code implemented or profiled yet.`

## Related decisions

- `ADR-0001`: defines the 4-layer `skein` runtime executed by ephemeral workers.
- `ADR-0003`: records mandatory owner corrections constraining leases, delivery guarantees, and idle resource accounting in this architecture.
- `ADR-0005`: prohibits direct/transitive LLM client dependencies and provider credential access in `skein-node` and enforces external-first feature admission.
- `ADR-0006`: formalizes the two-binary workspace (`skein` + `skein-node`), Phase 1 FreeBSD 15.2 compatibility, and orthogonal `ExecutionBackend` boundary.
- `ADR-0007`: preserves single-writer and independent recovery invariants without prematurely selecting CAS, SQLite, or resident coordination.

### Scoped Amendment — Storage Selection & Implemented Route-Pin Fields (2026-12-20)

- **Storage (D2):** The Phase 1 thread-store mechanism choice referenced in Decision item 2 above is resolved by `ADR-0007`'s Phase 1 Cross-Platform Storage Admission amendment (2026-12-20): Candidate 1 is canonical on tested macOS APFS and FreeBSD 15.2/ZFS; Candidate 4 remains frozen; no Round B is authorized.
- **Route-pin tuple vs `src/config.rs`:** Decision item 4 above uses conceptual names `(provider, model, upstream_only, allow_fallbacks=false, max_usd)`. The implemented Phase 1 config (`src/config.rs:31-66,108-113`) uses `route.{base_url, model, provider_only, allow_fallbacks, expected_response_provider}` (plus optional wire/bound fields) and separates the budget cap into `budget.cap_usd`; `upstream_only` and `max_usd` do not exist as `RouteConfig` fields.
