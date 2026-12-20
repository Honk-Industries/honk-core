# honk-core Research & Evidence Ledger

Consolidated source references, comparative analysis across 8 agent harnesses/control planes, and Hermes Zero baseline findings as of 2026-12-19.

Every fact is tagged with its verification status: **VERIFIED**, **DESIGN TARGET (UNMEASURED)**, or **UNVERIFIED / REQUIRES PHASE 0 CHECK**.

Original local investigation reports are preserved separately (see `HANDOFF.md`) and are not duplicated here.

---

## 1. Hermes Zero Feasibility & Verified Baseline

Source inspected directly on local workstation: `NousResearch/hermes-agent` at commit `2d275bd138eeab50b638125b3610450493702e48` (MIT license, clean tree).

### Verified Source Metrics
- **Codebase scale & growth trajectory (VERIFIED, local git history and tree excl. tests/venvs/node_modules/build outputs):**
  - Git velocity: **92,478 commits** by **7,032 unique authors** (2025-07 to 2026-12), rising from 7-32 commits/month in late 2025 to **20,829 commits in 2026-09** (~694 commits/day) and 11,680-18,367 commits/month through 2026-12.
  - Python: **4,072 files, 1,342,028 LOC** (`hermes_cli` 323,945 + `web_routers` 25,597; `agent` 156,234; `gateway` 132,495 + `gateway/platforms` 22,986; `plugins/platforms` 64,093; `tools` 52,618 + `tools/mcp` 14,832; `persistence/sqlite` 49,710; `tui_gateway` 46,049; `cron` 24,602; `pm` 20,790; `terminal_backends` 19,529; plus remaining modules).
  - JS/TS: **`apps/desktop` 1,481,768 source LOC** (`src/` 1,271,853 across 5,511 files + `electron/` 209,915 across 904 files), `ui-tui` 131,114 LOC, `web/src` 70,938 LOC (excluding `.build/` artifacts).
  - Largest single Python modules: `agent/auxiliary_client.py` (**8,135 LOC**), `plugins/platforms/slack/adapter.py` (**7,061 LOC**), `telegram/adapter.py` (**6,666 LOC**), `discord/adapter.py` (**6,598 LOC**), `hermes_cli/gateway.py` (**5,475 LOC**), `agent/context_compressor.py` (**4,968 LOC**) + `agent/conversation_compression.py` (**4,127 LOC**) = **9,095 LOC** across dual compression engines, `hermes_cli/kanban_db.py` (**4,152 LOC**), `agent/chat_completion_helpers.py` (**3,890 LOC**). Schema accretion reached `_config_version: 60` and `SCHEMA_VERSION: 35`.
- **Mandatory system prompt floor (VERIFIED, measured via Python against `agent/prompt_builder.py` and `agent/system_prompt.py`):**
  - `DEFAULT_AGENT_IDENTITY`: `663` chars / `667` UTF-8 bytes (`load_soul_md()`, `agent/prompt_builder.py:1585`).
  - `HERMES_AGENT_HELP_GUIDANCE_NO_SKILLS`: `398` chars / `402` B (`HERMES_AGENT_HELP_GUIDANCE`: `532` chars / `538` B).
  - `PLATFORM_HINTS['cli']`: `316` chars / `320` B; `_active_profile_line`: `352` B; runtime environment block + timestamps: `389` B + `115-129` B.
  - **CLI empty-SOUL floor:** `2,257` chars / **`2,269` UTF-8 B** (~564 tok @ 4 B/tok).
  - **Python `AIAgent(skip_context_files=True)` empty-identity floor:** `1,925` chars / **`1,933` UTF-8 B** (~481 tok).
  - **1-char `SOUL.md` workaround floor:** `1,284` B (CLI) / `1,267` B (Python `AIAgent`).
- **Route pinning gap (VERIFIED, `agent/chat_completion_helpers.py:458-476`):**
  - `_provider_preferences_for_agent` forwards only `only`, `ignore`, `order`, `sort`, `require_parameters`, `data_collection`. **`allow_fallbacks` is not forwarded.**
- **Daemon idle behavior (VERIFIED, `gateway/run_idle_exit.py`):**
  - `DEFAULT_IDLE_EXIT_SECONDS = 600.0`; module docstring notes unmanaged CLI-started daemon leaves a `~270 MB` resident process behind; idle-exit probes fail closed.
- **Billing & auxiliary audit (VERIFIED, read-only local DB audits across 9 profiles, horizon starting 2026-12-16):**
  - `agent/usage_pricing.py::_openrouter_pricing_entry` looks up routing-suffixed model IDs (e.g., `:floor`) against the static `/models` catalog, returns `CostResult(amount_usd=None, status='unknown')`, and SQLite stores `0.0` placeholders.
  - `actual_cost_usd` is **`0.0` on every row of every audited DB**; all dashboard/rollup figures are catalog estimates.
  - Audited totals across 9 profiles: `$49.76` estimated (`$45.67` main+subagent; `$4.09 = 8.22%` auxiliary across `2,701` aux calls = `21.87%` of `12,353` total calls; `167` main-session calls marked `cost_status='unknown'`).
  - Only 5 distinct auxiliary `task` labels appeared in usage tables (`approval`, `prompt_suggestion`, `cache_warm`, `background_review`, `compression`). `background_review` generated `$1.476` across 22 calls in specialist profiles on 2026-12-18 while `auxiliary.enabled=false` due to paid-lane config resolution.
  - `sessions.api_call_count` counts only `task=''` + `cache_warm`, omitting `approval`, `prompt_suggestion`, `compression`, and `background_review`.
- **Stateful MCP exclusivity gap (VERIFIED, reproduced in preserved fleet feature request):**
  - `gateway.api_server.max_concurrent_runs: 1` limits only HTTP API runs; local CLI/WS/Desktop sessions share one eagerly spawned MCP server process per profile and can interleave multi-step stateful calls.

### Hermes Zero Verdict
- **PARTIAL PASS with hard floor (VERIFIED):** Isolated stock `HERMES_HOME` can disable tools, MCP, memory, skills, auxiliary features, and prompt caching on one pinned route, making it a valid **experimental control**. It **cannot** achieve 0 B prompt overhead, `allow_fallbacks: false` enforcement on the main OpenRouter route, native `usage.cost` settlement, or zero disk writes without source edits.

### Hermes Items Requiring Stage S0 Empirical Confirmation (UNVERIFIED / PARTIAL)
- Exact trigger conditions in `hermes_cli/gateway_chat.py` for detached gateway startup on `hermes chat -Q` and exact CLI parser flags (`--ignore-rules`).
- Exact `providers/base.py` handling of OpenRouter `usage.cost` and `prompt_caching.idle_warming` vs `cache_ttl: "off"` wire behavior.
- Exact non-inference startup/idle egress destinations (e.g., `/api/v1/models`, `models.dev`) under isolated `HERMES_HOME`.

---

## 2. Eight-System Comparative Findings

| System | Source & License | Runtime & Scale | Execution & State | Extensibility | Context Management | Security Boundary | Inference Economics & Idle Behavior |
|---|---|---|---|---|---|---|---|
| **Hermes** (`NousResearch/hermes-agent` @ `2d275bd138`) | Open source, **MIT** (VERIFIED local) | Python (~1.34M LOC) + TS/Electron (~1.80M LOC) | Resident gateway daemon + CLI auto-detached daemon; SQLite `state.db` + ambient `HERMES_HOME`. | Python plugins (in-process/host), `SKILL.md`, eager MCP servers, shell hooks. | Multi-stage LLM compression, micro-compaction, `MEMORY.md`/`USER.md`, 2,269 B CLI prompt floor. | App-level LLM approval + regex redaction. **No OS kernel sandbox.** | Catalog estimation, `actual_cost_usd=0.0` placeholder, aux/cache-warm/suggestion overhead. |
| **Pi** (`earendil-works/pi-mono`, local v0.84.2) | Open source, **MIT** (VERIFIED local + upstream) | TS/Node (local dist: `pi-ai` 17.5K, `pi-agent-core` 8.5K, `pi-coding-agent` 48K lines) | Single-process CLI (TUI, print, JSON, stdio RPC, SDK). No daemon. | 4 core tools (`read/bash/edit/write`); TS extensions via `jiti`; `beforeToolCall`/`afterToolCall`/`transformContext` hooks. | Append-only JSONL v3 DAG (`id`/`parentId`/`leafId`), non-destructive `/fork`, 5.5 KB `system-prompt.js`. | Extension hooks can veto; **no built-in OS sandbox** or default approval gate. | **Zero idle inference**, lazy provider SDK loading; **static catalog `calculateCost()`** in `models.js` (VERIFIED local). |
| **T3 Code** (`pingdotgg/t3code`) | Open source, **MIT** source + strict trademark policy (VERIFIED upstream) | TS/Node/Electron/React Native (Effect-TS) | **Control plane, not an inference harness.** Local Effect-RPC server wraps external agent CLIs; event-sourced `Orchestrator -> EventSink -> EffectWorker`. | Provider adapters (`packages/provider-*`), ACP agents, MCP passthrough. | Delegates prompt/compaction to wrapped CLI; owns hidden-Git-ref workspace checkpoints. | Server owns FS/git/credentials; authenticated RPC. Delegates tool sandboxing to wrapped CLI. | Inherits inference economics and hidden calls of whichever wrapped agent CLI it drives. |
| **Codex** (`openai/codex`, local v0.174.0) | Open source, **Apache-2.0** + CLA (VERIFIED upstream) | Rust workspace (`codex-rs`, 50+ crates) | Native CLI + `codex app-server` (JSON-RPC 2.0 daemon/stdio). | MCP client + server, custom `model_providers`, skills, `AGENTS.md`. | Native OpenAI Responses remote compaction (`type: "compaction"` encrypted items) + local fallback; **breaks third-party Responses resume (#45401)**. | **OS kernel sandbox:** macOS Seatbelt, Linux `Landlock`/`seccomp`/`bwrap`, Windows MXC; default network-off + destination-checked `network-proxy`. | OpenAI-first (`is_openai()` gate #42313); composer predictions (#67501) and pre-turn auto-compaction can trigger non-obvious calls. |
| **Claude Code** (`anthropics/claude-code`) | **Proprietary** ("All rights reserved", Commercial ToS; binary modification prohibited) (VERIFIED upstream docs) | Closed CLI binary (GitHub repo holds plugins/docs only) | Interactive CLI, headless `-p`, IDE/web surfaces, background subagents. | Plugin bundles (`commands/`, `agents/`, `skills/`, `hooks/`, `.mcp.json`); deterministic command hooks (`PreToolUse`/`PostToolUse`/`PreCompact`/`Stop`). | Large window + auto-compaction + **default-on idle compaction** + `precomputeCompactionEnabled`. | **Hybrid:** OS Bash Seatbelt/bwrap sandbox + sandbox network proxy + non-overridable `permissions.deny` rules. | Anthropic models only; OAuth tied to Claude subscriptions; telemetry on for API use; background helper/compaction calls. |
| **OpenCode** (`anomalyco/opencode`, local v1.18.21, v2 Oct 2026) | Open source, **MIT** (VERIFIED upstream) | TS/Bun (144 MB binary local) + v2 Rust `packages/ai-rs` | Client/server (`opencode serve` HTTP + OpenAPI 3.1 SDK). | Plugins, MCP, built-in LSP, multi-agent (`build`/`plan`/subagents), ACP. | Explicit `OPENCODE_DISABLE_AUTOCOMPACT` / `OPENCODE_DISABLE_PRUNE`; v2 `packages/ai` enforces single-call `ai.stream`/`ai.generate`. | Declarative `allow | ask | deny` glob rules + MDM managed prefs. **No OS kernel sandbox.** | Static `models.dev` pricing drift on peak/off-peak BYOK (#47788); startup `models.dev` fetch friction (#4959); v1 title/summary cost gap (#7175/#46371). |
| **Aider** (`Aider-AI/aider`, v0.86.0) | Open source, **Apache-2.0** (VERIFIED upstream) | Python | Single-process synchronous CLI (REPL or `--message`). No daemon. | Edit formats (`diff`/`whole`/`udiff`), Architect/Editor split, `--weak-model`, linters. No MCP/plugin SDK. | **Tree-sitter + PageRank RepoMap** (zero-inference bounded index) + `--weak-model` history summary. | Git auto-commit rollback + interactive shell confirmation. **No OS sandbox.** | LiteLLM catalog pricing (explicit warning that streaming + prompt caching yields inaccurate costs); zero idle daemon calls. |
| **Goose** (`block/goose` / `aaif-goose/goose`, v1.28.0) | Open source, **Apache-2.0** (VERIFIED upstream) | Rust (~61%) + TS Electron (~30%) | CLI + `goosed` HTTP server (decoupled `POST /reply` + replayable SSE `Last-Event-ID`, PR #7834) + `goose-acp`. | **MCP-native** extensions, YAML recipes, subagents, sandboxed MCP Apps iframes (#6947). | Auto-compaction + background tool summarization (#7938); `manages_own_context()` trait. | `permission.yaml` hardened to panic fail-closed on malformed YAML (#7458). **No OS kernel sandbox for shell/MCP.** | Provider-agnostic + local `llama.cpp`; **removed `LeadWorkerProvider` (#7989)** after hidden model switching broke context tracking. |

---

## 3. Target Infrastructure Context (Verified)

Honk Industries operates a three-host Tailscale fleet (no private IPs or credentials stored here):
- **Honk:** macOS 27.3 (Apple Silicon arm64 workstation); runs stock Hermes default + specialist profiles, local `pi` v0.84.2, `codex` v0.174.0, `opencode` v1.18.21.
- **Mini:** macOS 27.3 (always-on node); runs Hermes gateway + wake-on-LAN / infrastructure services.
- **Lando2:** FreeBSD 15.2-RELEASE (`amd64`); online via Tailscale/SSH, currently **no Hermes installed** (strong portability driver for a single native binary rather than Python/Bun runtime stacks).

---

## 4. Untested Assumptions & Unmeasured Targets

| Item | Status | How Resolved |
|---|---|---|
| Live RSS, CPU ms, cold/warm spawn ms, disk writes, wire byte dumps, and >=35-minute (2,100 s) idle network across Hermes Zero, Stock Hermes, Optimized Prod, Clean-Room Tier 0, Pi, OpenCode, and Codex | **UNMEASURED** | Phase 0 / Stage S0 (`$0.00` offline loopback-enforced mock) + Stage S1. |
| `honk-core` Rust binary targets (`<10K` LOC core, `2-5 ms` cold start, `8-20 MiB` worker RSS, `~10 MiB` `honk-node` idle RSS) | **DESIGN TARGET (UNMEASURED)** | Phase 1-3 profiling on Honk, Mini, and Lando2. |
| Exact live OpenRouter response billing fields (`usage.cost`, `usage.cost_details.upstream_inference_cost`, `X-OpenRouter-Cache-Status`, `response.provider`) across streaming vs non-streaming Flex/Spot routes | **UNTESTED ASSUMPTION** | Phase 0 / Stage S1 live proxy capture. |
| Exact JSON-schema token overhead of large MCP servers (mail / RE) when attached lazily vs eagerly | **UNMEASURED** | Phase 3 MCP benchmark arm. |
| `ADR-0005` enforcement tooling (CI LOC/1K-file/dep allowlist checks, `honk-node` zero-LLM-dep + credential isolation, 5 invariant test suites, baseline-derived regression thresholds) | **PROPOSED / UNIMPLEMENTED** | Built incrementally across Phases 1-3 after Phase 0 establishes baselines. |

---

## 5. Primary Upstream References

- Hermes: `https://github.com/NousResearch/hermes-agent` (local inspection at `2d275bd138`)
- Pi: `https://github.com/earendil-works/pi-mono` (plus local `@earendil-works/pi-coding-agent` v0.84.2 & `mudrii/pi-mono-docs` reference docs)
- T3 Code: `https://github.com/pingdotgg/t3code` (`README.md`, `docs/internals/01_architecture.md`)
- Codex: `https://github.com/openai/codex` (Issues `#42313`, `#45401`, `#54423`, `#56819`, PR `#67501`)
- Claude Code: `https://github.com/anthropics/claude-code`, `https://code.claude.com/docs/en/` (`legal-and-compliance`, `settings`, `hooks`, `sandboxing`)
- OpenCode: `https://github.com/anomalyco/opencode` (Issues `#4959`, `#7175`, `#46371`, `#47788`, PRs `#19178`, `#30990`)
- Aider: `https://github.com/Aider-AI/aider` (`repomap.py`, Releases `v0.86.0`)
- Goose: `https://github.com/block/goose` (PRs `#6857`, `#6933`, `#6947`, `#7199`, `#7458`, `#7834`, `#7938`, `#7989`)
