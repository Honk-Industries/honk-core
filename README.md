# honk-core

Minimal, deterministic, auditable agent harness and distributed specialist execution architecture for Honk Industries.

**Current status:** Discovery & architecture accepted; **Phase 0 / Stage S0 offline benchmark harness implemented and PASSED (2026-12-20, `$0.00` spend; see `bench/phase0/results/2026-12-20-s0/`).** Stage S1 live proxy & `$1.50` cap run is prepared for separate owner authorization; production Hermes installations remain untouched.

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
| `README.md` | Project purpose, scope, non-goals, and document map. |
| `PRD.md` | Consolidated product requirements (binding invariants, measurable targets, kernel vs product capabilities, optional integrations, failure conditions). |
| `ARCHITECTURE.md` | Accepted 4-layer runtime, two-binary workspace (`honk` + `honk-node`), 5-axis decoupled distributed architecture, and rejected alternatives. |
| `ADR/` | Architecture Decision Records (`ADR-0001` through `ADR-0007`, all accepted) capturing key choices, evidence, and explicit owner corrections. |
| `RESEARCH.md` | Cross-harness survey (8 systems), Hermes Zero floor, prior Honk campaign evidence (`hermes-native`, FreeBSD/Lando2, Apple Container, `isolated_output`, MLX), and verified vs unverified ledger. |
| `BENCHMARK.md` | Phase 0 methodology, arms (with Hermes Zero as control), 10 metrics, budget caps, and acceptance gates. |
| `HANDOFF.md` | Current repository state, HEAD lineage reconciliation, Stage S0 conclusions, and Stage S1 separate authorization package. |
| `bench/phase0/` | Executable Stage S0 strictly offline benchmark harness (`mock_server.py`, `s0_containment.sb`, `s0_sandbox.py`, `test_s0_containment.py`, `clean_room_t0.py`, `hermes_zero_config.yaml`, `fixtures.json`, `run_s0.py`) and sanitized empirical results (`results/2026-12-20-s0/`). |
| `reviews/` | Preserved independent architecture and specification reviews (`gpt-6.3-astra`), sanitized execution traces, and explicit owner dispositions. |

## Relationship to Stock Hermes

Stock upstream Hermes remains unmodified and continues running existing production workflows. `honk-core` will be validated in strict read-only/isolated phases (starting with a zero-cost Stage S0 local stub benchmark against Hermes Zero) before any shadow runs or owner-approved specialist migration.
