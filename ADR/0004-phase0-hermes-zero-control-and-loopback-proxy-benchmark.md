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

- Must retain **Hermes Zero** (minimal isolated stock Hermes config) as the primary experimental control.
- Must measure all 9 metrics identically across every arm without modifying stock Hermes or third-party harness binaries.
- Must validate zero-cost local execution (Stage S0 = `$0.00`) before any paid API calls.
- Must enforce a hard dollar circuit breaker (`$3.00` ceiling across S1 + S2) and strip credentials from all captured wire logs.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Patch Hermes locally to log `usage.cost` and wire bytes | Direct visibility inside Hermes | Violates stock-upstream policy, requires patching every sibling harness separately, and risks altering the runtime being measured. |
| Skip Phase 0 Python prototype and build Phase 1 Rust directly | Avoids writing a throwaway ~250 LOC Python runner | Delays empirical proof of Hermes Zero's real wire/idle/resource overhead and risks designing Rust Layer 1 against unverified OpenRouter wire/streaming behavior. |
| Run live paid benchmarks immediately without Stage S0 mock | Faster wall-clock path to live cost data | Wastes API spend debugging harness setup and fails to isolate pure runtime overhead (`wall - upstream_rtt`), startup egress, and idle resource behavior cleanly. |

## Decision

Gate Phase 1 Rust implementation behind a zero-dependency Python 3 stdlib **Phase 0 Benchmark Harness** (`BENCHMARK.md`):

1. **Retain Hermes Zero (`H0-Py` and `H0-CLI`) as the experimental control** alongside Clean-Room Tier 0 (`CR-0`, ~250 LOC Python stdlib), Stock Hermes (`H-Stock`), Read-Only Production Snapshot (`H-Prod`), and locally installed external references (`pi` v0.84.2, `opencode` v1.18.21, `codex` v0.174.0).
2. **Measure uniformly via a local loopback recording proxy (`127.0.0.1`)** supporting both deterministic mock mode (Stage S0, `$0.00`) and live OpenRouter forwarding (Stages S1-S2, hard `$3.00` circuit breaker), stripping `Authorization` headers before logging exact wire bytes, hidden calls, retries, cache headers, and provider-settled `usage.cost`.
3. **Separate non-inference egress capture** via out-of-band proxy/`lsof`/`nettop` monitoring across startup and a 15-minute post-turn idle hold.
4. **Require Stage S0 completion and owner authorization** before any paid API run (S1-S2) or Phase 1 Rust code begins.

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

`unverified: benchmark methodology accepted on 2026-12-19; Stage S0 proxy and CR-0 runner not yet implemented or executed.`

## Related decisions

- `ADR-0001`: Phase 0 results gate Phase 1 Rust `honk-core` implementation.
- `ADR-0003`: enforces honest separation of inference vs OS/transport idle traffic and nullable provider-settled billing checks.
