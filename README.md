# honk-core

Minimal, deterministic, auditable agent harness and distributed specialist execution architecture for Honk Industries.

**Current status:** Discovery & architecture accepted (`ADR/0001`–`0007`); **Phase 0 CLOSED (`GO` per independent `gpt-6.3-astra` review in `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md`)** without further live benchmarking. Total Phase 0 full-precision live settled spend: `$0.0363940875` (`$0.3931026175` committed including preserved historical S1 liability `$0.35670853` vs `$3.00` ceiling); S2 T3->T4 cache retention recorded as `unmeasured`. Authorized to proceed to **Phase 1 Milestone 1A** (isolated Round A native Rust storage experiment on Honk APFS + Lando2 ZFS) with binding milestone-specific acceptance gates `B1`–`B5` recorded in `HANDOFF.md`. See `AGENTS.md` for operating rules. Production Hermes installations remain untouched.

## Purpose

`honk-core` exists to give Honk Industries a minimal-complexity, portable inference and specialist-execution core that satisfies six hard operational invariants:

1. **Minimal core complexity & whole-system discipline:** Layered core targeting `<10,000` LOC (`honk` CLI/worker, plus optional conditional `honk-node` `<2,000` LOC from one workspace if justified by Exp C), tracked alongside whole-system maintenance metrics (`ADR-0005`, `ADR-0006`).
2. **Deterministic execution:** Zero ambient profile globals, explicit capability manifests, opt-in dependency-preserving context transforms, and fail-closed policy evaluation.
3. **Explicit routing:** Caller- or profile-pinned `(provider, model, upstream_only, allow_fallbacks=false)` routes with zero silent fallback ladders.
4. **Conservation-grade accounting:** Immutable per-generation usage records grounded in provider-settled billing (`usage.cost`) with explicit nullable unknowns rather than `0.0` placeholders or static catalog estimates.
5. **Zero idle inference:** No background prompt-cache warmers, prompt-suggestion generators, background reviewers, auto-title LLM calls, or unsolicited startup catalog fetches.
6. **Cross-host portability:** Native execution across Honk Industries hosts (macOS arm64 workstations/servers, FreeBSD 15.2 amd64, and Linux) without per-host Python/Node dependency compilation.

## Scope and Non-Goals

**In scope (explicit owner product requirement, adopted incrementally):**
- Pure single-call wire client and provider-settled usage accounting (Layer 1; Phase 0 minimal inference utility is an experimental foundation, not the final product).
- Pure in-memory deterministic agent loop with bounded multi-tool execution and hard call/USD/time caps (Layer 2).
- Single authoritative per-thread durable store (concrete mechanism chosen empirically in Phase 1 per `ADR-0007`, no premature JSONL/SQLite/coordinator lock-in), declarative fail-closed permission policies, deterministic hooks, and OS-sandboxed tool execution with published per-backend capability matrices (Layer 3).
- First-class CLI and thin external TUI, optional richer clients, declarative specialists, JSON-RPC/ACP, external harness adapters, and conditional thin host execution (`honk-node`, gated on Exp C) (Layer 4).
- Controlled separated experiments (Exp A blank client, Exp B bounded agent, Exp C distributed execution) competing against Hermes Zero, optimized Hermes, and selective composition baselines.

**Out of scope (explicit non-goals):**
- Reimplementing stock Hermes (`NousResearch/hermes-agent`) or maintaining a local Hermes fork.
- Building a multi-platform messaging gateway (Telegram/Discord/Slack/etc.) or a custom Electron/mobile GUI (external clients such as T3 Code or stock Hermes can attach over typed RPC/ACP instead).
- Distributed consensus, live mid-turn cross-host state migration, or heavy workflow brokers (e.g., Temporal/Airflow).

## Repository Map

| Path | Contents |
|---|---|
| `AGENTS.md` | Model-agnostic engineering rules, document precedence, invariants vs preferences, complexity controls, and institutional knowledge duties. |
| `README.md` | Project purpose, scope, non-goals, and document map. |
| `PRD.md` | Consolidated product requirements (binding invariants, measurable targets, kernel vs product capabilities, optional integrations, failure conditions). |
| `ARCHITECTURE.md` | Accepted 4-layer runtime, two-binary workspace (`honk` + `honk-node`), 5-axis decoupled distributed architecture, and rejected alternatives. |
| `ADR/` | Architecture Decision Records (see `ADR/README.md` for all accepted decisions) capturing key choices, evidence, and explicit owner corrections. |
| `RESEARCH.md` | Cross-harness survey (8 systems), cumulative cross-harness lessons register (§3.1), Hermes Zero floor, prior Honk campaign evidence, and verified vs unverified ledger. |
| `BENCHMARK.md` | Phase 0 methodology, arms (with Hermes Zero as control), 10 metrics, budget caps, and acceptance gates. |
| `HANDOFF.md` | Current repository state, HEAD lineage reconciliation, verified stage summaries, and explicit stop gates. |
| `bench/phase0/` | Executable Phase 0 harness (offline S0 + live S1 proxy/breaker) and sanitized empirical results (`results/`). |
| `reviews/` | Preserved independent architecture and specification reviews (`gpt-6.3-astra`), sanitized execution traces, and explicit owner dispositions. |

## Relationship to Stock Hermes

Stock upstream Hermes remains unmodified and continues running existing production workflows. `honk-core` will be validated in strict read-only/isolated phases (starting with a zero-cost Stage S0 local stub benchmark against Hermes Zero) before any shadow runs or owner-approved specialist migration.
