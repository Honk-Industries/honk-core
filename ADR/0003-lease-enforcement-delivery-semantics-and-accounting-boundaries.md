# ADR-0003: Corrections and Hard Boundaries: Coordinator-Enforced Leases, At-Most-Once Delivery, Idle Accounting, and Provider-Settled Billing

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0009` in part (amendment D-1: a fourth billing outcome, `not metered`, for subscription routes)

## Context and problem

During architectural review of the initial `honk-core` distributed design (`ADR-0002`), four overstatements were identified and corrected by the owner:

1. Calling `honk-node` resource leases "kernel-enforced" overstated what an application coordinator can guarantee.
2. Stating "0 bytes outbound network traffic" for an idle `honk-node` conflated zero idle LLM inference with zero host/transport network traffic and omitted idle node RAM.
3. Implying durable messaging + idempotency keys solve duplicate external side effects overstated what coordinator deduplication can achieve.
4. Citing projected `~10 MiB` RSS and `~5-15 ms` cold-start figures risked treating unmeasured design targets as verified facts.

In addition, prior billing audits established that static catalog pricing and `0.0` SQLite placeholders corrupt spend ledgers.

## Constraints and requirements

- Every security, delivery, and resource invariant in `honk-core` documentation and code must be technically accurate and enforceable, with zero overstated guarantees.
- Unmeasured projections must be labeled explicitly as **design targets (unmeasured)** until empirically measured on target hosts.
- Billing ledgers must never substitute `0.0` or catalog guesses for missing provider-settled costs.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Leave leases as advisory-only coordinator locks without access-path isolation | Lowest implementation complexity | Any direct CLI, shell, or stray process with raw credentials/socket access silently bypasses the lease, reproducing the current Hermes `@rea` interleaving bug. |
| Attempt automatic retry on crash recovery to simulate exactly-once execution | Reduces manual intervention after host reboots | Causes duplicate non-idempotent external mutations (email sends, remote API writes, git pushes). |
| Claim zero total idle resource/network cost for `honk-node` | Simpler marketing narrative | Factually false for any persistent network listener; hides real RAM and Tailscale/heartbeat overhead that must be measured. |

## Decision

Codify four binding engineering boundaries across all `honk-core` specs, implementations, and benchmarks:

1. **Coordinator-enforced leases, stale-owner fencing & private-process preference:** Prefer **private per-run MCP processes** wherever resource cost and semantics allow. For genuinely shared stateful resources (e.g., `rea`, `comms`), resource leases are **coordinator-enforced** (not automatically kernel-enforced), identified independently of which host receives the request, and require **all access paths to respect the lease** via brokered socket/credential isolation. Because TTL expiry alone cannot stop a paused, slow, or disconnected former owner from resuming and interleaving with a successor, lease reassignment MUST enforce **stale-owner fencing** (monotonic fencing token/generation verified by the broker or verified process termination of the prior owner before reassignment).
2. **Honest idle accounting:** The invariant for `honk-node` is **zero idle LLM inference and zero unsolicited provider/catalog/telemetry egress**. Persistent host nodes still consume idle resident memory and transport/OS traffic (Tailscale keepalives, health probes, attached SSE heartbeats); both must be measured explicitly during benchmarking and never reported as zero.
3. **At-most-once automatic execution (no false exactly-once claims):** Mandatory `idempotency_key` deduplicates coordinator dispatch. On worker or host crash prior to receipt commit, in-flight runs transition to explicit `interrupted` without automatic retry (at-most-once automatic replay; manual reconciliation required). External side effects are never guaranteed exactly-once unless the downstream external API itself enforces idempotency.
4. **Evidence separation and provider-settled accounting:** All unmeasured performance/memory numbers (`<10K` LOC, `~2-5 ms` Rust startup, `~8-20 MiB` worker RSS, `~10 MiB` node RSS) are recorded strictly as **design targets (unmeasured)**. Billing records store provider-settled `actual_cost_usd` (nullable `NULL` when unavailable, with explicit `cost_status IN (actual, free_cache_hit, included, unknown)`), never `0.0` placeholders.

## Rationale

Accurate invariants prevent false confidence in security boundaries, failure recovery, and cost controls. Naming exact failure modes up front ensures Phase 2-3 implementations build real socket/credential isolation and honest observability rather than relying on unenforced conventions.

## Tradeoffs and consequences

- **Makes easy:** Honest benchmarking, clear failure recovery semantics (`interrupted` state), and auditable security reviews.
- **Makes harder:** Achieving real stateful MCP exclusivity requires explicit OS-level credential/socket isolation in Phase 3 rather than just an in-memory mutex in `honk-node`; crash recovery requires explicit operator/caller reconciliation for mutating runs.
- **Costs:** Small additional design work in Phase 3 for brokered resource isolation and benchmark instrumentation separating inference egress from OS/transport keepalives.

## Supporting evidence

- Owner review corrections on 2026-12-19 (`ARCHITECTURE.md` section 3, `HANDOFF.md` section 1).
- Local OpenRouter accounting audit and auxiliary DB audit (`RESEARCH.md` section 1: `actual_cost_usd = 0.0` across all 9 audited Hermes DBs).

## Verification status

`partially verified: billing failure modes verified against local Hermes DBs on 2026-12-19; Stage S0 offline benchmark (2026-12-20, bench/phase0/results/2026-12-20-s0/) empirically measured Hermes Zero idle RAM/network over 2,100.04 s (H0-Py 238.84 MiB / 0.0088 J; H0-CLI gateway 325.25 MiB / 2.7709 J self-exiting at 663.22 s; 0 idle inference/egress) and proved on a human-paced positive control (verdict: warmed at 1,500.15 s) that prompt_caching.cache_ttl: "off" disables keep-alives while prompt_caching.idle_warming: false is a no-op on stock Hermes 2d275bd138eeab50b638125b3610450493702e48; live Stage S1 billing capture, honk-node idle RAM/network, lease isolation, and crash-recovery state transitions remain unverified pending Phase 0 S1 and Phase 1-3 implementation.`

### Scoped Amendment — Billing States (D-1) (2026-12-20)

- Billing outcome states are exactly three: **`Settled`** (provider-reported positive settled `usage.cost`), **`VerifiedZero`** (with an explicit reason; free cache hit and verified free/local run are reasons), and **`Unknown`** (missing, malformed, negative, or ambiguous cost; nullable, never `0.0`).
- **`included` is dropped** from the `cost_status` set above: nothing in `honk-core` can produce it because `ADR-0005` forbids borrowed subscription credentials.
- This supersedes the four-value `cost_status IN (actual, free_cache_hit, included, unknown)` wording in Decision item 4 above (accepted text retained untouched).

## Related decisions

- `ADR-0002`: constrains the lease manager, durable inbox, and `honk-node` idle claims.
- `ADR-0004`: enforces separation of inference egress vs OS/transport keepalives and nullable billing validation in Phase 0 benchmarks.
- `ADR-0005`: mandates mechanical testing of the accounting, idle-inference, policy, and interrupted-recovery invariants recorded here.
- `ADR-0006`: adds conservative atomic pre-dispatch spending reservations under strict caps while keeping ordinary provider-settled accounting independent.
