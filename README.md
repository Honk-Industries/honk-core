# honk-core

Minimal, deterministic, auditable agent harness and distributed specialist execution architecture for Honk Industries.

**Current status:** Architecture and research consolidation complete. **No harness code has been implemented yet, and production Hermes installations remain untouched.**

## Purpose

`honk-core` exists to give Honk Industries a minimal-complexity, portable inference and specialist-execution core that satisfies six hard operational invariants:

1. **Minimal core complexity:** Layered core targeting `<10,000` LOC (single native binary in Phase 1+), avoiding monolithic coupling of chat gateways, desktop UIs, package managers, and scheduling into the inference runtime.
2. **Deterministic execution:** Zero ambient profile globals, explicit capability manifests, opt-in context transforms, and fail-closed policy evaluation.
3. **Explicit routing:** Caller- or profile-pinned `(provider, model, upstream_only, allow_fallbacks=false)` routes with zero silent fallback ladders.
4. **Conservation-grade accounting:** Immutable per-generation usage records grounded in provider-settled billing (`usage.cost`) with explicit nullable unknowns rather than `0.0` placeholders or static catalog estimates.
5. **Zero idle inference:** No background prompt-cache warmers, prompt-suggestion generators, background reviewers, auto-title LLM calls, or unsolicited startup catalog fetches.
6. **Cross-host portability:** Native execution across Honk Industries hosts (macOS arm64 workstations/servers, FreeBSD 15.2 amd64, and Linux) without per-host Python/Node dependency compilation.

## Scope and Non-Goals

**In scope:**
- Pure single-call wire client and provider-settled usage accounting (Layer 1).
- Pure in-memory deterministic agent loop with hard call/USD/time caps (Layer 2).
- Append-only JSONL DAG thread storage, declarative fail-closed permission policies, deterministic hooks, and OS-sandboxed tool execution (Layer 3).
- Thin CLI/JSON-RPC/ACP surfaces, lightweight static DAG runner, external harness adapters, and a minimal Tailscale host executor (`honk-node`) with coordinator-enforced stateful resource leases (Layer 4).
- Controlled benchmarking anchored on **Hermes Zero** as the experimental control.

**Out of scope (explicit non-goals):**
- Reimplementing stock Hermes (`NousResearch/hermes-agent`) or maintaining a local Hermes fork.
- Building a multi-platform messaging gateway (Telegram/Discord/Slack/etc.) or a custom Electron/mobile GUI (external clients such as T3 Code or stock Hermes can attach over typed RPC/ACP instead).
- Distributed consensus, live mid-turn cross-host state migration, or heavy workflow brokers (e.g., Temporal/Airflow).

## Repository Map

| Path | Contents |
|---|---|
| `README.md` | Project purpose, scope, non-goals, and document map. |
| `PRD.md` | Consolidated product requirements (binding invariants, measurable targets, kernel vs product capabilities, optional integrations, failure conditions). |
| `ARCHITECTURE.md` | Accepted 4-layer runtime, two-binary workspace (`honk` + `honk-node`), 5-axis decoupled distributed architecture, and rejected alternatives. |
| `ADR/` | Architecture Decision Records (`ADR-0001` through `ADR-0006` accepted; `ADR-0007` proposed) capturing key choices, evidence, and explicit owner corrections. |
| `RESEARCH.md` | Cross-harness survey (8 systems), Hermes Zero floor, prior Honk campaign evidence (`hermes-native`, FreeBSD/Lando2, Apple Container, `isolated_output`, MLX), and verified vs unverified ledger. |
| `BENCHMARK.md` | Phase 0 methodology, arms (with Hermes Zero as control), 9 metrics, budget caps, and acceptance gates. |
| `HANDOFF.md` | Current repository state, unresolved questions, preserved local report pointers, and exact next steps for a fresh session. |

## Relationship to Stock Hermes

Stock upstream Hermes remains unmodified and continues running existing production workflows. `honk-core` will be validated in strict read-only/isolated phases (starting with a zero-cost Stage S0 local stub benchmark against Hermes Zero) before any shadow runs or owner-approved specialist migration.
