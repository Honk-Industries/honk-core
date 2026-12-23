# ADR-0001: Build an Original Minimal Harness (`honk-core`) Instead of Reimplementing Hermes or Adopting an Existing Harness

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0008` in part (the four-layer structure)

## Context and problem

Honk Industries evaluated minimum-overhead inference baselines (Hermes Zero vs a clean-room runtime) and surveyed eight existing agent harnesses and control planes (`Hermes`, `Pi`, `T3 Code`, `Codex`, `Claude Code`, `OpenCode`, `Aider`, and `Goose`).

Direct inspection of stock Hermes (`NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48`, validated in `RESEARCH.md` section 1) showed `2,463,761` production / `2,952,477` test physical source lines across all languages (`5,422,869` total; Python `1,337,215` prod / `2,143,041` test; `apps/desktop` `817,150` non-test / `664,618` test), a mandatory 2,269 B CLI system-prompt floor (1,933 B Python `AIAgent`), unforwarded OpenRouter `allow_fallbacks: false`, `0.0` actual-cost SQLite placeholders, ~270 MB unmanaged CLI gateway daemons, and no OS kernel tool sandbox. Simultaneously, every surveyed alternative failed at least two hard Honk Industries requirements (provider-settled billing, OS-level sandboxing, zero idle/hidden inference, open permissive licensing, or macOS arm64 + FreeBSD 15.2 portability).

## Constraints and requirements

- Minimal core complexity targeting `<10,000` LOC across strictly separated layers.
- Deterministic execution, explicit fail-closed routing (`allow_fallbacks: false`), conservation-grade provider-settled accounting (`usage.cost`), and zero idle inference.
- Native portability across macOS arm64 (Honk, Mini), FreeBSD 15.2 amd64 (Lando2), and Linux without compiling heavy Python/Node dependency stacks on each host.
- Permissive open-source alignment with zero vendor lock-in.
- Must leave stock upstream Hermes unmodified and available for legacy/messaging workloads.
- Non-goals: multi-channel chat gateways, Electron/mobile GUIs, or upstream Hermes parity.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Independently reimplement Hermes | Direct compatibility with existing Hermes configs and workflows | Reproduces a `2.46M` prod-line (`5.42M` total source) monolithic surface (unified gateway `#106742` + Electron + Kanban + curator + plugin PM + ambient globals + non-sandboxed execution) and creates permanent upstream parity chase (`_config_version: 60`, `SCHEMA_VERSION: 35`). |
| Patch and maintain a local Hermes fork | Fastest incremental path to fix billing and warming | Violates Honk policy to preserve stock upstream Hermes; high daily upstream rebase churn across accounting and cache modules. |
| Adopt Pi (`pi-mono`, MIT) wholesale | Closest architectural match (8.5K LOC `pi-agent-core`, 4 core tools, JSONL tree, zero idle inference) | Node/TS/`jiti` runtime dependency tree, static catalog `calculateCost()` billing (`models.js`), no built-in OS kernel sandbox, weaker standalone FreeBSD ergonomics. |
| Adopt Codex (`openai/codex`, Apache-2.0) wholesale | Best-in-class Rust OS sandbox (Seatbelt/Landlock+bwrap + network proxy) and JSON-RPC `app-server` | Tightly OpenAI-coupled (encrypted compaction breaks third-party Responses resume `#45401`, `is_openai()` gate `#42313`, CLA upstream, composer predictions). |
| Adopt OpenCode (`anomalyco/opencode`, MIT) wholesale | Strong client/server OpenAPI boundary, declarative permission globs, clean v2 `packages/ai` | 144 MB Bun binary (poor FreeBSD fit), static `models.dev` pricing drift (`#47788`), startup `models.dev` fetch friction (`#4959`), v1 hidden title/summary cost gap (`#7175`/`#46371`), no OS sandbox. |
| Adopt Goose (`block/goose`, Apache-2.0) wholesale | Rust core, POST+SSE replay (`#7834`), ACP, fail-closed permission fix (`#7458`) | Heavy MCP-first + Electron desktop baggage, no OS kernel shell sandbox, past wrapper-routing breakage (`#7989`). |
| Adopt Aider (`Aider-AI/aider`, Apache-2.0) wholesale | Tree-sitter RepoMap and Architect/Editor cost split | Pair-coding edit focus rather than general agent/tool harness; LiteLLM catalog pricing drift; no OS sandbox or MCP. |
| Adopt Claude Code | Strong Bash sandbox and deterministic hooks | Disqualified: proprietary closed-source binary ("All rights reserved", Commercial ToS), modification barred, Anthropic-only, default idle compaction. |
| Adopt T3 Code as harness | Clean event-sourced outbox (`Orchestrator -> EventSink -> EffectWorker`) and hidden Git checkpoints | Category mismatch: control plane wrapping external CLIs, not an inference runtime. Kept as a possible future external UI via ACP/RPC. |

## Decision

Design and build an original, minimal 4-layer Honk Industries harness (`honk-core`) as an **explicit owner product requirement** (adopted incrementally rather than through permanent dependence on Hermes; the Phase 0 minimal inference utility is an experimental foundation, not the intended final product), incorporating proven patterns from surveyed systems while keeping implementation mechanisms evidence-driven:

- **Layer 1 (Wire & Accounting):** Pure single-call HTTP client (`1 invoke = 1 request`, OpenCode v2 pattern), explicit route pinning, inline provider-settled `usage.cost` capture with nullable unknowns, zero startup catalog fetches.
- **Layer 2 (Deterministic Loop):** Pure in-memory state machine (Pi pattern) with bounded multi-tool execution, hard call/USD/wall-time caps, and opt-in dependency-preserving context transforms (`ADR-0005`).
- **Layer 3 (Session, Policy, Sandbox):** Single authoritative per-thread store (mechanism chosen empirically in Phase 1, `ADR-0007`; no premature JSONL/SQLite/coordinator lock-in), declarative fail-closed `allow | ask | deny` glob rules (OpenCode/Goose), exit-2 veto hooks (Claude Code), and OS-level subprocess sandboxing with published per-backend capability matrices (`ADR-0006`).
- **Layer 4 (Surfaces & Interop):** First-class CLI and thin external TUI, optional richer clients (`ADR-0006`), JSON-RPC/ACP, external harness adapters, and conditional thin host execution (`ADR-0002`).
- **Incremental implementation progression (mechanisms conditional on evidence):** Prototype Layer 1 wire/benchmark baseline in zero-dependency Python 3 stdlib during Phase 0 (`ADR-0004`, competing against both optimized Hermes and selective composition baselines), then select final Phase 1 native implementation language (**Rust primary**, Go fallback) and storage mechanism based on measured Honk + Lando2 evidence.

### Independent Critique & Owner Disposition (2026-12-19)
- Independent adversarial review (`reviews/2026-12-19-independent-reviews-gpt-6.3-astra.md`) recommended reconsidering `ADR-0001` as a full replacement harness until representative tasks proved Hermes inadequate.
- **Owner disposition:** Upheld the independent native harness as an explicit product requirement (not contingent on Hermes performing poorly), while accepting Astra's recommendation to adopt incrementally, include optimized Hermes and selective composition as competing baselines, and let empirical evidence decide implementation mechanisms, language, storage, and daemon necessity.

## Rationale

An original minimal core lets Honk Industries enforce all six operational invariants from day one at ~1/130th the code surface of Hermes while cherry-picking proven designs (Pi's simplicity, Codex's OS sandboxing, T3 Code's outbox/checkpoints, OpenCode v2's pure wire layer, Goose's replayable SSE, Aider's deterministic RepoMap, Claude Code's veto hooks) and avoiding every surveyed harness's vendor/billing/runtime liabilities.

## Tradeoffs and consequences

- **Makes easy:** Exact provider-settled billing, zero idle inference, FreeBSD 15.2 + macOS arm64 native deployment, clean security auditing, and strict blast-radius control.
- **Makes harder:** Honk Industries owns maintenance of its own core wire, sandbox, and tool adapters rather than inheriting upstream community features automatically.
- **Foreclosed / escape hatch:** Does not natively replace Hermes's chat-platform integrations; escape hatch is retaining stock Hermes and bridging via thin Layer 4 harness adapters (`ADR-0002`).
- **Costs:** Engineering effort across Phases 0-3 (mitigated by strict benchmark exit gates before each phase).

## Supporting evidence

- `RESEARCH.md` sections 1-2 (validated forensic inspection of `NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48` and `@earendil-works/pi-coding-agent` v0.84.2; upstream repo/issue citations for Hermes `#106742`/`#134889`/`#143547`, Codex `#42313`/`#45401`, OpenCode `#4959`/`#7175`/`#46371`/`#47788`, Goose `#7458`/`#7834`/`#7989`, T3 Code `docs/internals/01_architecture.md`, Claude Code legal/docs).
- `ARCHITECTURE.md` sections 2 and 4.

## Verification status

`partially verified: comparative source, license, and Hermes Zero prompt/routing/accounting findings verified on local code and upstream repos on 2026-12-19; Stage S0 offline benchmark (2026-12-20, bench/phase0/results/2026-12-20-s0/) verified CR-0 beats Hermes Zero (H0-Py and H0-CLI) across wall time (0.0638x / 0.0812x), client energy (0.0145x / 0.0176x), peak RSS (0.0593x / 0.0288x), wire bytes (246 B vs 2,341 B / 2,850 B), and zero unsolicited egress; live Stage S1 billing and Phase 1 native honk performance remain unverified pending S1 authorization and Phase 1 implementation.`

## Related decisions

- `ADR-0002`: extends this core runtime decision to decoupled specialists and distributed host nodes.
- `ADR-0003`: constrains lease, delivery, idle-accounting, and billing claims across `honk-core`.
- `ADR-0004`: defines the Phase 0 benchmark control (Hermes Zero) gating Phase 1 implementation.
- `ADR-0005`: codifies structural complexity controls, CI/dependency ceilings, and core admission gates protecting this architecture.
- `ADR-0006`: resolves two-binary workspace split, pre-dispatch reservations, native platform primitives, client sequencing, and orthogonal `ExecutionBackend` boundary.
- `ADR-0007`: replaces premature JSONL commitment with mechanism-agnostic single-authoritative-store, crash-recovery, scoped side-effect-free read, and out-of-band provenance invariants.

### Scoped Amendment — Storage Selection Closed (D2) (2026-12-20)

- The Phase 1 storage-mechanism choice referenced in Decision Layer 3 above is resolved by `ADR-0007`'s Phase 1 Cross-Platform Storage Admission amendment (2026-12-20): Candidate 1 (ASCII-framed SHA-256 hash-chained log + external content-addressed blobs + `flock`) is canonical on tested macOS APFS and FreeBSD 15.2/ZFS; Candidate 4 remains frozen; no Round B is authorized.
