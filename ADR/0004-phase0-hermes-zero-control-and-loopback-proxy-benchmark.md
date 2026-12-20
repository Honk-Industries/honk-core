# ADR-0004: Phase 0 Benchmark Control (Hermes Zero) and Loopback Recording Proxy

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: none

## Context and problem

Before investing in a Rust `honk-core` implementation (Phase 1+), Honk Industries needs empirical, reproducible evidence comparing a clean-room minimal runtime against stock Hermes, optimized production Hermes, and locally installed sibling harnesses (`pi`, `opencode`, `codex`).

A central measurement obstacle is that stock Hermes logs `actual_cost_usd = 0.0` for OpenRouter runs, omits several auxiliary tasks from `sessions.api_call_count`, and cannot be patched without violating the stock-upstream constraint. Similarly, `pi` and `opencode` compute costs from static model catalogs rather than provider-billed `usage.cost`.

## Constraints and requirements

- Must retain **Hermes Zero** (minimal isolated stock Hermes config) as a primary control, alongside **optimized Hermes (`H-Prod`)** and **selective composition** as competing baselines across three separated experiments (Exp A blank client, Exp B bounded agent, Exp C distributed execution).
- Must measure all 10 metrics (`BENCHMARK.md` section 3, including client-side energy with explicit scope, coverage, and `unavailable` status) identically across every arm without modifying stock Hermes or third-party harness binaries.
- Must enforce **strict S0 credential, environment, IPC, protected-target, and port-specific containment** (permitting ONLY the designated S0 mock & sink ports, blocking Honk's live local Hermes gateway, local inference servers, and arbitrary loopback services; verified via mandatory negative containment tests before admitting arms).
- Must defer live-provider forwarding and the durable pre-dispatch spending circuit breaker to Stage S1 (zero live-provider connectivity code in S0), and report S0 mock billing/tokens strictly as `N/A` (parser verification only).
- Must include a **valid human-paced eligible warming positive control** held past its actual TTL refresh deadline (e.g., >50 min for a 1-hour default TTL per `warmer.py:58-64`, `edge.py:39-53`, `config_defaults.py:679-683`) alongside the 35-minute baseline idle observation, recording lifecycle/timer eligibility/gateway exit (`600 s` default) separately and classifying warming as `inconclusive` if the positive control never warms.
- Must account for Hermes hostname-dependent cache logic (`agent/agent_runtime_helpers.py:1328-1378`) when redirecting to loopback, enumerate exact per-task assertions before running, and enforce a durable pre-dispatch reservation spending breaker (`$3.00` ceiling across S1 + S2) covering all billable components on verified bounded routes once live stages are authorized.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Patch Hermes locally to log `usage.cost` and wire bytes | Direct visibility inside Hermes | Violates stock-upstream policy, requires patching every sibling harness separately, and risks altering the runtime being measured. |
| Skip Phase 0 Python prototype and build Phase 1 Rust directly | Avoids writing a throwaway ~250 LOC Python runner | Delays empirical proof of Hermes Zero's real wire/idle/resource overhead and risks designing Rust Layer 1 against unverified OpenRouter wire/streaming behavior. |
| Build live OpenRouter forwarder + circuit breaker into Stage S0 | Single proxy script across S0-S2 | Introduces unnecessary live-provider connectivity during an entirely offline experiment; config bugs could accidentally trigger external traffic. |
| Use a 15-minute (900 s) idle observation window | Faster benchmark turnaround | Misses Hermes's previously identified ~1,500-second (25-minute) warming behavior. |
| Run live paid benchmarks immediately without Stage S0 mock | Faster wall-clock path to live cost data | Wastes API spend debugging harness setup and fails to isolate pure runtime overhead (`wall - upstream_rtt`), startup egress, and idle resource behavior cleanly. |

## Decision

Gate Phase 1 Rust implementation behind a zero-dependency Python 3 stdlib **Phase 0 Benchmark Harness** (`BENCHMARK.md`):

1. **Retain Hermes Zero (`H0-Py` and `H0-CLI`) as the experimental control** alongside Clean-Room Tier 0 (`CR-0`, ~250 LOC Python stdlib), Stock Hermes (`H-Stock`), Read-Only Production Snapshot (`H-Prod`), and locally installed external references (`pi` v0.84.2, `opencode` v1.18.21, `codex` v0.174.0).
2. **Keep Stage S0 strictly offline with OS-enforced loopback-only networking:** Stage S0 uses a mock-only local recording server (`127.0.0.1`) with **no live forwarder or spending breaker code**, and executes every arm inside an OS loopback-only network boundary (e.g., macOS `sandbox-exec` denying non-loopback egress + loopback proxy sink logging) so external requests are both blocked and recorded.
3. **Defer live OpenRouter forwarding and the hard USD circuit breaker to Stage S1** (introduced only after S0 completes and the owner authorizes live spend, up to `$3.00` total across S1 + S2), stripping `Authorization` headers before logging exact wire bytes, hidden calls, retries, cache headers, and provider-settled `usage.cost`.
4. **Extend post-turn idle observation to >=35 minutes (2,100 s)** across S0 and S2 to capture the ~1,500-second warming window and distinguish inference/provider egress, blocked external attempts, and OS/transport keepalives.

## Rationale

A loopback proxy gives byte-identical ground truth across every harness without modifying a single line of upstream source. Prototyping `CR-0` and the proxy in zero-dependency Python 3 stdlib takes ~500 LOC, runs at `$0.00` in Stage S0, resolves all remaining unverified Hermes Zero edge cases, and establishes exact baseline numbers that Phase 1 Rust must beat.

## Tradeoffs and consequences

- **Makes easy:** Apples-to-apples wire/billing comparison across unmodified harnesses, hard spend protection, and rapid Stage S0 iteration at `$0.00`.
- **Makes harder:** Adds a small Phase 0 Python artifact (~500 LOC) that is benchmark scaffolding rather than final Phase 1 Rust code (the proxy remains reusable across Phases 1-4).
- **Costs:** One short Phase 0 engineering cycle before Phase 1 Rust begins, plus up to `$3.00` maximum approved spend for live S1-S2 validation.

## Supporting evidence

- `BENCHMARK.md` sections 1-5.
- `RESEARCH.md` sections 1 and 4 (unmeasured metrics and OpenRouter billing field verification gaps).

## Verification status

`verified with scoped limitations (Phase 0 CLOSED — GO per independent gpt-6.3-astra review in reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md): Stage S0 passed unprivileged Seatbelt containment preflight + offline $0.00 execution + native-utility wall/CPU supplement (bench/phase0/results/2026-12-20-s0/ and 2026-12-20-s0-native-time-supplement/). Under separate owner authorization ($1.50 cap), Stage S1 built host-side s1_proxy.py + SQLite WAL/FULL atomic pre-dispatch spending breaker, passed offline test_s1_breaker.py (8/8) + @oracle review (PASS), and executed live pinned OpenRouter calls (deepseek/deepseek-v4.1-flash-1214 on fireworks/spot/flex): 430/430 settled calls ($0.025455225 settled across Run 1 + Run 2, exact usage.cost == upstream_inference_cost, 0/430 unknown cost, 0 provider escapes, exact fireworks/spot/flex unit-rate verification, plus 1 interrupted Run 1 reservation s1-9fa58c7b2ff44ffe durably retained at $0.35670853); 5/8 arms passed 30/30 while H-Prod, Ref-Pi, and Ref-Codex failures were preserved honestly and reconciled in bench/phase0/results/2026-12-20-s1/S1-RECONCILIATION.md (harness defects fixed offline in 409880e). Under separate owner authorization ($1.50 fresh s1-ledger-v2 cap), Stage S2 passed @oracle review (PASS) and executed 3 x 5-turn conversations across 7 multi-turn arms (105/105 turns passed, $0.0109388625 settled, 0 unknown cost, 0 provider escapes, $0.00 unsettled) plus a 2,100.567 s post-turn idle hold (0 idle proxy/sink events; daemons auto-exited at 616.6-648.5 s while newly launched resident H0-Py held 2,100.15 s). The intended T3->T4 360 s pause cache-retention comparison was skipped by a slice-identity bug in run_s2.py (fixed offline in run_s2.py + test_s2_pause.py) and is recorded as unmeasured in bench/phase0/results/2026-12-20-s2/S2-RECONCILIATION.md. Phase 0 closed at $0.0363940875 settled ($0.3931026175 committed incl. preserved S1 liability) / $3.00 ceiling.`

## Related decisions

- `ADR-0001`: Phase 0 results gate Phase 1 Rust `honk-core` implementation.
- `ADR-0003`: enforces honest separation of inference vs OS/transport idle traffic and nullable provider-settled billing checks.
- `ADR-0005`: derives Phase 1+ benchmark regression thresholds strictly from the baselines measured under this Phase 0 methodology.
- `ADR-0006`: permits isolated optimization experiments independently of production benefit while requiring empirical benchmark justification before adopting them as defaults.
