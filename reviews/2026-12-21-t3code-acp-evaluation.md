# T3 Code / ACP Evaluation for honk-core

**Date:** 2026-12-21 (UTC)
**Investigator:** DS1214 (`deepseek/deepseek-v4.1-flash-1214`)
**Project base:** `Honk-Industries/honk-core`, `main` @ `169daf80aaa28999125770b35497f095d10298be` (clean tree, Phase 1 closed; Phase 2 not started)
**Scope:** research and feasibility only. No installation, deployment, paid inference, repository modification, ADR amendment, adapter implementation, commit, or Phase 2 work.
**Method:** deterministic source extraction from shallow upstream clones in isolated scratch outside the repository, primary docs, and GitHub API metadata. Evidence labels: **[SOURCE]** source-verified at the pinned revision; **[DOC]** upstream documentation; **[MEASURED]** observed in this investigation; **[ESTIMATE]** projected, unmeasured; **[HYPOTHESIS]** unvalidated.

---

## 0. Verdicts (BLUF)

| Question | Verdict | Basis |
|---|---|---|
| Adopt T3 Code as honk-core's optional graphical client now (Phase 2) | **NO-GO** | Technically feasible without a fork, but it adds a resident Node/Electron control plane with default background egress, injects ~7 KB of T3 prompt text per session, owns workspace mutations independent of honk policy, cannot run on FreeBSD, and has nothing useful to display until honk has tools, streaming, and cancel. |
| ACP as an interoperability boundary | **GO (conditional)** | Stable v1 spec, Apache-2.0, Rust SDK, and a broad client ecosystem (T3, Zed, JetBrains, Neovim, Emacs, terminal clients). Implement only as an **external** crate/binary after Phase 2A exposes a versioned event stream and thread replay; v1 only; never in `honk-core`; no MCP, no permission delegation. |
| First-party interactive surface | **Native TUI (option E), after Phase 2A** | Matches PRD §4B, compiles for macOS/FreeBSD/Linux, no resident daemon, no egress, no second store, full control of semantics. |
| Immediate path | **Option F: CLI-only until Phase 2A passes** | The agent loop, not the frontend, is the bottleneck. Frontend work now would front-load protocol code against a single-shot CLI. |
| Re-evaluate T3 Code when | **After Phase 2A + an ACP v1 adapter exists** | Run the bounded experiment in §7.3 under explicit owner authorization; kill criteria in §11.2. |

**Bottom line:** T3 Code is a strong control plane and an honest ACP client, but adopting it would make honk-core's first GUI a resident third-party server whose default behavior conflicts with several binding honk invariants (blank-by-default context, zero unsolicited egress, no Electron desktop apps, FreeBSD portability). The ACP boundary is worth building for optionality, but T3 should be one consumer of it, not the reason it exists.

**Owner disposition (2026-12-21):** The Arroz con Pollo investigation concluded: **make our own rice first.** T3 Code is not adopted; ACP remains a deferred optional boundary; build the honk core and our own thin surface first. This confirms options E/F and §11.1 sequencing. The investigation itself modified no repository files; this report is added to the repository by owner direction (2026-12-21).

---

## 1. Pinned revisions and what was inspected

| Upstream | Revision | Date | Notes |
|---|---|---|---|
| `pingdotgg/t3code` | `d32738187243115a60de3b63b87e1ddea8137b07` | 2026-12-20T16:14:47-08:00 | shallow clone, 720 MB, 40,988 files; MIT + trademark policy |
| `agentclientprotocol/agent-client-protocol` (spec + schema) | `0514d64fa228df0b9def0446829d49046fc2e0f4` | 2026-12-16 | Apache-2.0; v1 stable, v2 Preview |
| `agentclientprotocol/rust-sdk` | `dd927ca4c544adf3f315ac7a48dfd4a9fd2b9ac2` | 2026-12-14 | Apache-2.0; `agent-client-protocol` 5.9.0, schema 1.25.0 |
| `honk-core` | `169daf80aaa28999125770b35497f095d10298be` | 2026-12-20 | clean; read-only |

GitHub metadata (queried 2026-12-21 UTC): T3 Code 106,657 stars / 17,810 forks / 5,531 open issues / created 2026-02-08; ACP spec 4,917 stars / 39 open issues; Rust SDK 264 stars / 7 open issues. T3 latest stable release `v0.1.17` (2026-12-19) with five nightly releases in the preceding 24 h.

---

## 2. T3 Code architecture (source-verified)

### 2.1 Scale and shape

- Apps: `apps/server`, `apps/web`, `apps/desktop` (Electron), `apps/mobile` (React Native), `apps/docs`, `apps/marketing`. Packages: `provider-*` per agent, `provider-acp`, `provider-acp-registry`, `effect-acp`, `contracts`, `client-runtime`, `shared`, `ssh`, `tailscale`, `terminal-ghostty`, source-control adapters, secret providers. **[SOURCE]** repo tree at pinned SHA.
- Checkout contains **33,040** `.ts/.tsx/.mjs` files and **7,016,694** lines (includes tests, generated schemas, web UI). Not a production-LOC claim; scale indicator only. **[MEASURED]** scripted count over the clone.
- ACP layer alone: `packages/provider-acp/src/server/adapter.ts` is **14,912** lines, `AcpSessionRuntime.ts` **3,326**, `clientPolicy.ts` **369**, `clientTerminals.ts` **483**; `packages/effect-acp` is **56,966** lines including **22,017** lines of generated v1+v2 schema (`_generated/schema.gen.ts` 10,784 + `schema-v1.gen.ts` 11,233). **[SOURCE]** `wc -l`.
- Release footprint: `t3-0.1.17-darwin-arm64.tar.gz` **164,344,577 B (156.7 MiB)**; desktop `.dmg` **248,593,447 B**; Linux x64 tarball 199,887,452 B. Installer needs only `sh`, `tar`, `sha256sum`/`shasum`, `curl`/`wget`; no Node required. **[MEASURED]** GitHub release assets + `install.sh:1-4`.
- Platform support: installer accepts `Darwin` and `Linux` only and fails on anything else (`install.sh:163-166`); there is no standalone `t3` binary for `darwin-x64` (`install.sh:173`). **FreeBSD is unsupported.** **[SOURCE]**

### 2.2 Process and ownership model

- **Server (`apps/server`) owns** provider processes, terminals, Git, checkpoints, durable state, and project files. **Clients (web/desktop/mobile) are renderers over authenticated RPC.** The desktop app bundles a server but follows the same boundary. **[DOC]** `docs/internals/01_architecture.md:3-15`.
- **Durable state is SQLite** at `<t3-home>/userdata/statev2.sqlite` (attachments, logs, settings.json alongside). **[SOURCE]** `apps/server/src/config.ts:153-167`.
- **Event routing:** `Orchestrator` serializes commands and decides events without I/O; `EventSink` commits events, projections, command receipts, and outbox effects in one database transaction; `EffectWorker` runs side effects after commit and feeds results back as commands. Effects tied to a lost provider process are retired on recovery, not replayed. **[DOC]** `docs/internals/01_architecture.md:30-48`. The event log keeps only a **bounded replay window**, so projections cannot be rebuilt from the log. **[DOC]** same, lines 46-48.
- **Checkpoints:** hidden Git refs (`refs/t3/checkpoints/...`) in the project repository. **[SOURCE]** `apps/server/src/orchestration-v2/CheckpointService.ts:305`, `apps/server/src/storageCleanup.ts:2700,2788`. Rollback reverts workspace files; because ACP cannot rewind an agent conversation, the next turn starts a **fresh agent session** with the kept history. **[DOC]** `https://t3.codes/docs/providers-acp#checkpoints`; capabilities `providerCanRollbackConversation: false` in `packages/provider-acp/src/server/capabilities.ts:83-84`.
- **Provider subprocesses:** launched with `shell:false`, explicit cwd and env, process-group tracking on POSIX, `forceKillAfter: "5 seconds"`, optional Linux cgroup lease. **[SOURCE]** `packages/provider-acp/src/server/AcpSessionRuntime.ts:1418-1520`; optional Linux containment `:1449-1497`.

### 2.3 Mandatory vs optional infrastructure

| Component | Status for using T3 with honk | Evidence |
|---|---|---|
| T3 server (`t3 serve`) | **Mandatory** resident Node server | `docs/internals/01_architecture.md:10-11`; `install.sh` bundles runtime |
| SQLite `statev2.sqlite` | **Mandatory** authoritative T3 state | `apps/server/src/config.ts:153-157` |
| One client (web, desktop, mobile) | **Mandatory** (one of) | `docs/install` |
| At least one provider (honk-acp) | **Mandatory** | `docs/faq` "does not work without at least one installed agent" |
| Desktop app (Electron) | Optional (web via `t3 serve` works) | `docs/install` |
| Mobile app (iOS/Android) | Optional | `docs/install#mobile-app` |
| T3 Connect (Clerk + cloudflared relay) | Optional (Tailscale Serve / LAN pairing supported) | `docs/remote-access#tailscale-https`; `docs/internals/06_t3-connect.md:3-6` |
| ACP Registry index fetch | Optional for a local ACP command (`hasRegistryAgent` false for `source: "local"`) | `packages/provider-acp-registry/src/server/driver.ts:925-927`; `AcpRegistrySupport.ts:2163-2166` |
| Model manifest fetch (`raw.githubusercontent.com`) | Default on; disable with `enableProviderUpdateChecks=false` | `apps/server/src/provider/ModelManifest.ts:28-35,248-290`; `packages/contracts/src/settings.ts:1508` |
| Telemetry to `ingest.t3.codes` | Default on; disable with `T3CODE_TELEMETRY_ENABLED=false` or `DO_NOT_TRACK=1` | `apps/server/src/telemetry/AnalyticsService.ts:75-77`; `packages/shared/src/otelEnvironment.ts:339-353` |
| Automatic Git fetch / provider health polling | Default on (`balanced`: 30 s / 5 min) | `packages/contracts/src/settings.ts:1181-1190,1644-1656`; `packages/shared/src/backgroundActivitySettings.ts:23-50` |
| Browser preview (Chromium download ~120 MB) | Optional, on first use | `docs/remote-access#browser-host-setup` |
| T3 MCP tools / delegation / worktrees / PR tools | Passed or offered by default; not required by honk | `packages/provider-acp/src/server/adapter.ts:1339-1352`; `packages/provider-core/src/server/orchestrationInstructions.ts` |

---

## 3. ACP compatibility

### 3.1 Spec state

- **ACP v1 is the current stable protocol version** (`agent-client-protocol` README:23). **v2 is Preview, "ready to build on, and it is not frozen"** (`docs/protocol/v2/migration.mdx:20-24`). v2 changes `session/prompt` to an acknowledgement with `state_update` notifications, removes client filesystem/terminal APIs, makes `session/list`, `session/close`, `session/resume` required, and restructures initialize (`docs/protocol/v2/migration.mdx:24-80`).
- **Transport:** JSON-RPC 2.0 over **stdio**, newline-delimited, UTF-8; stdout must carry only ACP messages (`docs/protocol/v1/transports.mdx:6-24`).
- **Version negotiation:** client sends its latest version; agent that supports it MUST echo it, otherwise MUST return its latest supported version (`docs/protocol/v1/initialization.mdx:95-101`).
- **Baseline agent methods:** `session/new`, `session/prompt`, `session/cancel`, `session/update` (`docs/protocol/v1/initialization.mdx:325`). `session/load` is gated by `agentCapabilities.loadSession` (`:253-256`).
- **Baseline prompt content:** `text` and `resource_link` (`docs/protocol/v1/initialization.mdx:279`).
- **MCP:** `mcpServers` is part of `session/new`; "All Agents **MUST** support the stdio transport" (`docs/protocol/v1/session-setup.mdx:459-471`).
- **Permissions are advisory:** "the Agent performs its own operations and is responsible for honoring the user's decision"; ACP itself does not sandbox (`docs/protocol/v1/security.mdx:10-13`).
- **Cancellation:** after `session/cancel` (or `$/cancel_request`) the agent MUST answer the prompt with `stopReason: "cancelled"` or error `-32800` (`docs/protocol/v1/cancellation.mdx:16-26`).
- **Usage:** optional `usage_update` with `used`, `size`, and optional `cost {amount, currency}` (`docs/protocol/v1/prompt-turn.mdx:505-533`).
- **Rust SDK:** `agent-client-protocol` 5.9.0 with schema 1.25.0 (`acp-rust-sdk/Cargo.toml:29,40`); v1 is default, v2 is behind `unstable_protocol_v2` (`src/agent-client-protocol/Cargo.toml:83-86`). A minimal v1 agent example is 23 lines (`examples/simple_agent.rs`), but the SDK still pulls `anyhow`, `derive_more`, `indexmap`, `serde_with`, `strum`, `futures`, `futures-concurrency`, `rustc-hash`, `tracing`, `uuid` across the two crates (`src/agent-client-protocol/Cargo.toml:97-113`; `agent-client-protocol-schema/Cargo.toml:75-88`).

### 3.2 What T3 Code actually does (generic ACP / local command path)

- **Strict ACP compliance for non-first-party agents is an explicit rule:** "never deviate from the spec or add agent-id checks, vendor extensions, or driver-specific workarounds in the shared ACP adapter for non-first-party agents." **[DOC]** `docs/internals/03_providers.md:14-21`.
- **Local ACP command is a first-class provider:** settings `source: "local"`, `commandPath`, `commandArgs`; spawn is `{command: absoluteCommand, args, cwd, env, shell:false}`; no shell expansion; Windows `.cmd/.bat` rejected. **[SOURCE]** `packages/provider-acp-registry/src/settings.ts:10-56`; `AcpRegistrySupport.ts:2374-2406,2150-2160`. The UI exposes "Local ACP command" and "Enter manually" (`apps/web/src/components/settings/AcpRegistrySearchStep.tsx:218-226`). No registry membership, no proprietary extension, and no T3 fork are required to launch a custom local ACP command.
- **Handshake:** T3 always sends `protocolVersion: 2` but includes both v2 fields (`info`, `capabilities`) and v1 fields (`clientInfo`, `clientCapabilities`). It decides v1 vs v2 by whether the response contains `info`. **[SOURCE]** `AcpSessionRuntime.ts:2292-2299`; `packages/effect-acp/src/client.ts:723-756,1137-1156`. A v1 agent that answers `protocolVersion: 1` with `agentInfo`/`agentCapabilities` is handled as v1 and uses v1 method names for `session/new`, `session/load`, `session/prompt`, `session/cancel`, `authenticate`, `logout`. **[SOURCE]** `client.ts:1160-1250`.
- **Agent auth is optional:** if `authMethods` is empty, T3 shows no sign-in requirement (`canAuthenticate` requires non-empty methods; `packages/provider-acp-registry/src/server/driver.ts:347-352`).
- **Client capabilities offered to a generic ACP agent:** `fs` false, `terminal` false (only the Devin flavor gets `clientTerminals`), `elicitation.form` true, optional prompt suggestions. **[SOURCE]** `adapter.ts:4162-4170`; `packages/provider-acp-registry/src/server/adapter.ts:431-437`.
- **`session/new` payload:** `{cwd, mcpServers, additionalDirectories?}`; T3 **always** includes a stdio MCP entry named `t3-code` (`self.command acp-mcp-bridge`) plus the user's MCP servers, and sets env vars `T3CODE_THREAD_ID`, `T3_ACP_MCP_ENDPOINT`, `T3_ACP_MCP_AUTHORIZATION` (bearer), `T3_ACP_MCP_NODE` in the agent process. **[SOURCE]** `adapter.ts:1280-1296,1339-1352,2444-2480`.
- **Agent environment:** the child gets the T3 server's full host environment merged with provider-instance overrides; only AppImage runtime vars are stripped. **[SOURCE]** `adapter.ts:460-467`; `packages/provider-core/src/server/instanceEnvironment.ts:42-71`; `AcpSessionRuntime.ts:125-128,1500-1510`.
- **Prompt content is wrapped by T3:** the first prompt (and prompts after mode/tool changes) is sent as `<t3_code_instructions>…</t3_code_instructions>\n\n<user_request>…</user_request>`; the orchestration block is ~4.5 KB of literal text (~5.6 KB raw including interpolations). `<runtime_info>` and `<pull_request_linking>` instructions (~2 KB) are appended and resent when they change. **[SOURCE]** `packages/provider-core/src/server/orchestrationInstructions.ts:118-148`; `packages/provider-core/src/server/runtimeInstructions.ts:13-48`; call site `adapter.ts:12492-12510`.
- **Durable-thread reattach requires `session/load` or `session/resume`:** on a new turn where the active session differs from the thread's stored native session (e.g. after T3 restarts), T3 calls `activateSession`; if the agent advertises neither `loadSession` nor `sessionCapabilities.resume`, T3 returns `ACP driver cannot load or resume session <id>` and the turn fails. A failed `session/load` is recorded and re-raised on the next turn. **[SOURCE]** `adapter.ts:10936-10960,10878-10895,12945-12962`.
- **Cancellation:** T3 sends `session/cancel` and, for the generic flavor, does **not** interrupt the prompt fiber; it waits for the agent to answer `session/prompt` with `cancelled` (default cancel timeout 15 s). **[SOURCE]** `AcpSessionRuntime.ts:110-111,2596-2680`.
- **Model selection:** if the agent reports no model config and no `models`, T3's `validateModelSelection` passes and no model RPC is sent; T3's model picker is then empty. **[SOURCE]** `adapter.ts:11007-11080,10979-10995`. Honk's route pin can remain authoritative only if the adapter ignores or allowlists T3's selection.
- **Usage display:** T3 consumes `usage_update` for context/cost state. **[SOURCE]** `adapter.ts:8492-8535`. It has no concept of pre-dispatch reservations, retained liability, or accounting breach.
- **Text generation (titles, commit messages, PR descriptions, branch names, review guides):** a separate hidden ACP session is spawned with a temp cwd, all permission requests answered `cancelled`, and the session deleted afterward. **[SOURCE]** `packages/provider-acp-registry/src/server/textGeneration.ts:34-70`. Title generation is automatic on the first message (`thread-title.generate` effect, `apps/server/src/orchestration-v2/Orchestrator.ts:886-899,8868-8876`). The fallback text-generation driver list **excludes** ACP (`packages/shared/src/serverSettings.ts:57-65`), so titles do not go through honk unless the user explicitly selects an ACP model; with Codex/Claude/Pi installed, they go to those providers by default.
- **Probe behavior:** provider enrichment spawns the agent, initializes, opens a `session/new` in a temp dir, reads models/commands, then deletes the session; success is cached 15 min. **[SOURCE]** `packages/provider-acp-registry/src/server/probe.ts:54,336-380,513-520`; `driver.ts:75,876-930`. Readiness checks for a local executable reuse the last report (`driver.ts:852-861`).
- **T3 capability declaration for ACP:** `runtimePolicy.enforcement: "client-boundary"`, `providerCanRollbackConversation: false`, `supportsMcpTools: false`, `supportsNativeResume: false`, `approvalsHaveNativeRequestIds: false`. **[SOURCE]** `packages/provider-acp/src/server/capabilities.ts:3-97`.
- **Permission mode default is Full access** (`packages/contracts/src/providerPolicy.ts:32`; `packages/contracts/src/settings.ts:1561`), and T3 answers ACP approval requests per mode (`packages/provider-acp/src/server/clientPolicy.ts:257-303`). Because permission requests are advisory, honk can ignore T3's answers and enforce its own policy; but T3's UI will still present a permission mode that does not reflect honk's enforcement.

### 3.3 Minimum ACP surface for an unmodified T3 Code installation

| Method / capability | Needed for | Notes |
|---|---|---|
| `initialize` (v1 response) | All use | Return `protocolVersion: 1`, `agentCapabilities`, `agentInfo`, `authMethods: []`. |
| `session/new` | All use | Accept `{cwd, mcpServers, additionalDirectories?}`; can ignore MCP; must be cheap and non-persistent for probes. |
| `session/prompt` | All use | Stream text via `session/update`; respond `stopReason`. |
| `session/update` (`agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`, `usage_update`, `session_info_update`) | All use / UX | Tool cards and cost display require these; `usage_update` is optional. |
| `session/cancel` | Stop button | Must answer the in-flight prompt with `cancelled`. |
| `session/load` (or `session/resume`) | Durable threads across T3 restarts | Must replay conversation via `session/update` before returning. Without it, existing threads fail to continue after T3 restarts. |
| `session/list` | Optional import/listing | Needed for T3 "List sessions" and Zed import. |
| `session/delete` | Optional | Needed for T3 cleanup/probe deletion; otherwise T3 treats as method-not-found. |
| `session/request_permission` | Optional | Only if the agent wants UI approval; honk should not delegate policy. |
| `session/set_mode` / `session/set_config_option` / `session/set_model` | Optional | Only if model/mode pickers are exposed. |
| `authenticate` / `logout` | Not needed | `authMethods: []`. |
| `fs/*`, `terminal/*` | Not offered by T3 for generic ACP | Honk does its own file/terminal operations. |
| `elicitation/create` | Optional | T3 advertises form mode. |

---

## 4. Integration options

| Option | Description | Dependency footprint | Maintenance | Process lifecycle | Protocol translation | Portability | Testing | Reversibility | Verdict |
|---|---|---|---|---|---|---|---|---|---|
| **A. External `honk-acp` over existing CLI** | Separate binary launches `honk run` per prompt; reads JSON outcome. | Low: ACP framing + `serde`/`serde_json`; no core change. | Medium: must track `honk` CLI output and T3 ACP behavior. | One `honk` child per prompt; no daemon. | High: no streaming, no tool events, prompt in argv, no `session/load` because `honk inspect` prints counts only (`src/main.rs:129-163`). | macOS/FreeBSD/Linux (adapter is native Rust). | ACP frame fixtures + CLI integration tests. | High (delete adapter). | **Viable only after a read-only thread-export CLI addition; otherwise threads break on T3 restart.** |
| **B. External adapter linking `honk` library** | Crate depends on `honk` path/git; calls `execute_run`, `store`, `ledger` directly. | Medium: ACP + `honk` crate graph (5 direct crates, ~74 transitive). | High: coupled to internal Rust API; no versioned contract; violates ADR-0005's "external contracts" preference. | In-process; no child per prompt. | Medium: can read thread store for replay; still no streaming deltas until engine exposes them. | macOS/FreeBSD/Linux. | Needs core unit/integration harness; rebuild on core changes. | Medium. | **Reject as default; acceptable only as a throwaway spike.** |
| **C. Native ACP subcommand behind a feature flag** | `honk acp` inside core. | High: pulls ACP/SDK deps into core, grows dependency audit and LOC. | High: permanent ownership in core. | Same process; no daemon. | Low. | macOS/FreeBSD/Linux. | Core tests. | Low (feature flags accumulate). | **Reject (ADR-0005).** |
| **D. Dedicated T3 provider integration** | Upstream/forked T3 driver for honk. | High: fork or upstream PR; T3 maintainers reserve dedicated drivers for first-party. | Very high: tracks nightly T3. | n/a | Low. | Depends on T3. | T3 test harness. | Low. | **Reject (no fork; T3 policy `docs/internals/03_providers.md:22-37`).** |
| **E. Independent native TUI** | External Rust TUI over a versioned event stream. | Low-medium: terminal library or raw termios/ANSI; no daemon. | Medium: one surface we own. | TUI process while open; `honk` child per turn. | None (native). | macOS/FreeBSD/Linux. | Event-stream fixtures + TUI smoke tests. | High. | **Recommended first-party surface after Phase 2A.** |
| **F. CLI-only until loop matures** | No new surface. | Zero. | Zero. | Zero. | Zero. | All. | Existing 22 tests. | n/a. | **Recommended now.** |

**Comparative judgment:** T3's only unique advantages over a native TUI are mobile/desktop clients, diff/Git UI, and remote pairing; all of them require a resident third-party server and a second state store. The ACP adapter cost (1,200-1,800 LOC + tests, or an SDK dependency) is only justified once at least one second-party client is actually wanted. The TUI is smaller, portable, and semantically aligned.

---

## 5. Security and authority

### 5.1 What honk can retain

- **Execution policy:** honk's own policy engine runs inside `honk`; T3's permission mode and `session/request_permission` answers are advisory. An adapter that never calls `session/request_permission` (or ignores T3's answer) leaves honk's `allow | ask | deny` as the only enforcement for honk's own tool calls.
- **Strict-cap accounting:** reservations, provider-settled `usage.cost`, nullable unknown, retained liability, and `uncertain_external_effect` live in honk's ledger. T3 has no API that can release or rewrite them. T3 can only display `usage_update` values the adapter emits.
- **Credential isolation (within honk):** `honk` reads only the env var named by `route.api_key_env` in config (`src/config.rs:1-7,42-45`). But the process environment it inherits from T3 contains the T3 server's full env plus `T3_ACP_MCP_AUTHORIZATION`; any Phase 2 tool subprocess would inherit that unless the adapter or honk scrubs it. **The adapter must launch `honk` with a scrubbed environment (PATH + explicit allowlist + the named API key only).**
- **Confinement:** ACP does not sandbox (`docs/protocol/v1/security.mdx:10-15`); honk's Seatbelt/Capsicum/Landlock work remains the only confinement for honk's tools.

### 5.2 What T3 can exercise independently of honk

| Capability | Evidence | Conflict |
|---|---|---|
| Hidden Git refs checkpoints in the project repo | `CheckpointService.ts:305`; `storageCleanup.ts:2700` | Mutates a protected repo even in a read-only honk posture. |
| Workspace rollback/revert | `docs/providers-acp#checkpoints`; `capabilities.ts:83-84` | Reverts local files while honk may hold unresolved `uncertain_external_effect`; UI presents "rollback". |
| Terminals / project setup scripts / worktree layout commands as server OS user | `docs/internals/04_environment-auth.md:36-40,64-76` | T3 can run commands outside honk policy. |
| PR creation and push as server OS user | `docs/internals/04_environment-auth.md:77-90` | External side effects outside honk's intent/receipt ledger. |
| T3 MCP tools (`delegate_task`, `t3_thread_*`, `schedule_task`, `request_secret`, etc.) | `adapter.ts:1339-1352`; `orchestrationInstructions.ts` | If honk connected to T3's MCP server, the agent would gain tools outside honk's allowlist; the injected instructions explicitly tell the model to use them. |
| Its own inference (titles, commit messages, PR descriptions, review guides) | `textGeneration.ts:34-70`; `shared/serverSettings.ts:57-65` | Unaccounted spend outside honk's ledger and caps. |
| Filesystem reads as OS user | `docs/internals/04_environment-auth.md:153-158` | T3 can read anything the user can read. |
| Remote control (T3 Connect / LAN pairing / Tailscale Serve) | `docs/remote-access` | A paired device with `terminal:operate`/`orchestration:operate` already has OS-user execution (`docs/internals/04_environment-auth.md:17-19`). |
| Automatic background network activity | `ModelManifest.ts:28-35`; `AnalyticsService.ts:75-77`; `settings.ts:1181-1190` | Egress independent of honk's zero-idle-egress invariant. |

**Conclusion:** honk can keep exclusive authority over *its own* tool executions and spending, but **T3 remains the workspace owner** (checkpoints, rollback, worktrees, scripts, PRs, its own inference). If the owner's requirement is "honk's policy is the only thing that can touch the workspace", T3 Code cannot be part of that path. That is a hard architectural conflict, not a configuration issue.

### 5.3 Credential and environment handling

- T3 passes the server's full environment to the ACP child (`adapter.ts:460-467`; `instanceEnvironment.ts:42-71`). It also injects a per-session T3 MCP bearer (`T3_ACP_MCP_AUTHORIZATION`, `adapter.ts:1280-1296`).
- T3's stderr sanitizer redacts bearer/API-key patterns in captured logs (`packages/provider-acp/src/server/stderr.ts:1-36`), but that does not remove the token from the child's environment.
- If honk-acp is selected as the text-generation model, T3 launches hidden sessions with a temp cwd and cancels all permission requests (`textGeneration.ts:34-70`); the adapter must treat these as non-project sessions (no thread creation, no tools) or they will appear as stray honk threads and spend outside visible threads.

---

## 6. Storage and recovery

- **T3 authoritative state:** `statev2.sqlite` plus projections; the event log has a bounded replay window and cannot rebuild projections (`docs/internals/01_architecture.md:46-48`). This is T3's own invariant; it is not a honk store.
- **Two stores per conversation:** T3 stores messages/tool items for rendering; honk stores the authoritative thread log and ledger. T3's copy is a UI projection and should be treated as disposable. `ADR-0007` prohibits an *authoritative* dual-store split; a frontend projection is acceptable only if deleting it loses no authority. Deleting T3's DB loses the UI's thread list but honk's threads remain inspectable and `session/list` could re-import them (T3 "List sessions" / Zed import).
- **Restored-thread authority (F1):** honk's ledger binds reservations to the thread lineage (first `DispatchIntent` digest) and exact intent digest; restored/older copies fail closed as `stale_or_detached_thread` (`ADR/0007` scoped amendment 2026-12-20; `reviews/2026-12-20-phase1-exit-review-remediation.md:20`). A T3 rollback that replays kept history **must** start a new honk thread (new lineage), not reuse the old thread id; otherwise the adapter risks either a fail-closed error or, if it bypassed lineage checks, resurrecting authority. This is a concrete adapter invariant.
- **Reconnect/replay:** T3 clients reconnect to the T3 server; the T3 server keeps the ACP session while its process lives. After a T3 server restart, `session/load` is required (§3.2). If the ACP child dies mid-prompt, T3 retires effects tied to the lost provider process and does not auto-continue user-stopped/blocked turns (`docs/internals/07_server-updates.md:74-81`); honk's ledger retains liability, and the adapter must not auto-retry uncertain effects.
- **Checkpoint rollback vs honk:** T3's rollback reverts workspace files and starts a fresh session; honk's ledger and any `uncertain_external_effect` remain. The UI will say "rollback" while honk may still carry unresolved liability. That mismatch is acceptable only if documented; it must never be implemented as a honk ledger rollback.
- **Probe sessions:** T3's probe opens and deletes a session in a temp cwd (`probe.ts:54`). The adapter should make `session/new` lazy (no disk writes, no thread creation until the first prompt) so probes do not create/delete honk threads or write stores.

---

## 7. Hidden costs and efficiency

### 7.1 Source-verified overheads

| Behavior | Default | Can disable without fork? | Evidence |
|---|---|---|---|
| Telemetry to `ingest.t3.codes` | On | Yes: `T3CODE_TELEMETRY_ENABLED=false` or `DO_NOT_TRACK=1` | `AnalyticsService.ts:75-77`; `otelEnvironment.ts:339-353` |
| Model manifest fetch (GitHub raw) | On, 60 min TTL | Yes: `enableProviderUpdateChecks=false` | `ModelManifest.ts:28-35,248-290`; `settings.ts:1508` |
| Automatic Git fetch | 30 s (`balanced`) | Yes: `battery-saver` sets 0, or custom | `settings.ts:1181-1190`; `backgroundActivitySettings.ts:23-50` |
| Provider health refresh | 5 min (`balanced`) | Yes: `battery-saver` 15 min / custom | same |
| ACP agent probe (spawn + initialize + session/new) | ~15 min cache; enrichment on refresh | Only by raising the health interval; not a dedicated off switch found | `driver.ts:75,876-930`; `probe.ts:54` |
| Title generation on first message | On (uses non-ACP fallback drivers by default) | Not directly; avoid by not configuring a text-gen model, or accept calls to Codex/Claude | `Orchestrator.ts:8868-8876`; `shared/serverSettings.ts:57-65` |
| Prompt suggestions (Claude/Codex) | On (`promptSuggestionsEnabled: true`) | Yes: setting false | `settings.ts:1623` |
| Background compaction (beta) | Off | n/a | `settings.ts:1625-1627` |
| Keep-awake sleep inhibitor while agents work | On | Yes: `keepAwakeWhileAgentsWork=false` | `settings.ts:1513-1515` |
| T3 MCP server passed in `session/new` | Always (stdio baseline) | No; agent must ignore it | `adapter.ts:1339-1352` |
| Prompt envelope (`<t3_code_instructions>`, `<runtime_info>`, PR linking) | On | No; adapter must strip or forward explicitly | `orchestrationInstructions.ts:118-148`; `runtimeInstructions.ts:13-48` |
| Desktop Electron app | Optional | Use `t3 serve` + browser | `docs/install` |
| ACP Registry index/update checks | Only for registry agents; local command skips | Yes for local command | `driver.ts:923-925`; `AcpRegistrySupport.ts:2163-2166` |

### 7.2 What cannot be made free

- T3's server is a resident process; the SQLite DB and event loop exist while it runs. Idle CPU/wakeups are nonzero by design (periodic git fetch, health refresh, model manifest TTL, telemetry batches, SQLite WAL).
- The ACP adapter itself adds a process per thread (T3 spawns one ACP agent per provider instance/thread runtime; `AcpSessionRuntime.ts` spawns on `start`).
- The prompt envelope adds ~7 KB of frontend-authored context per session (and runtime instructions on change), directly conflicting with honk's `0 B` blank default and explicit-context rules.

### 7.3 Proposed minimal offline experiment (not run)

**Preconditions:** owner authorization; no paid inference; pinned T3 `v0.1.17` tarball verified against `SHA256SUMS`; isolated `T3CODE_HOME`; `T3CODE_TELEMETRY_ENABLED=false`; loopback-only bind; a **mock ACP v1 agent** (small script, no LLM) that records every JSON-RPC frame and sleeps on prompt.

**Arms (each 30 min idle + 10 scripted prompts):**
1. `T3-only`: `t3 serve` with no providers.
2. `T3+mockACP`: local ACP command = mock agent.
3. `T3+mockACP+opt-out`: arm 2 plus `enableProviderUpdateChecks=false`, `battery-saver` profile, `keepAwakeWhileAgentsWork=false`.
4. `honk-direct` control: `honk run --no-store` against a local mock LLM (existing harness pattern).

**Metrics:** cold start to first prompt; process-scoped CPU (`proc_pid_rusage` via existing S0 tools), wall, RSS; wakeups via `proc_pid_rusage` (interrupt wakeups if available); idle egress attempts via `lsof -p` sampling plus proxy/DNS capture; request count and bytes (mock ACP frame log; T3 server logs); disk bytes written under `T3CODE_HOME`; ACP frames per prompt; probe spawn count; interaction latency (prompt to first `agent_message_chunk`) via the web client driven by CDP/Playwright.

**Preserved limitations:** no sudo/`powermetrics`; energy is process-scoped `ri_energy_nj` only; short windows do not extrapolate to sustained power; egress attribution without a privileged packet capture is best-effort; no cross-hardware ranking; `Ref-Codex`/`S0` historical caveats remain.

**Falsification:** any of the kill criteria in §11.2 observed in arms 2-3 falsifies the T3 path without further work.

---

## 8. User experience

| Capability | Status with unmodified T3 + a minimal honk-acp | Requires adapter support | Conflicts with honk-core |
|---|---|---|---|
| Desktop app | Usable | None | Electron is an explicit PRD non-goal (`PRD.md:85`) |
| Browser (local `t3 serve`) | Usable | None | Resident server |
| Mobile (iOS/Android) | Usable via Tailscale Serve/pairing or T3 Connect | None | Requires resident server; T3 Connect adds cloud identity |
| Streaming text | Only whole-message chunks until honk exposes deltas | Yes | None, but Phase 1 CLI has no streaming output |
| Tool cards / diffs | Nothing to show until Phase 2 tools exist | Yes (`tool_call`/`tool_call_update`) | T3's diff/rollback semantics vs honk's intent/receipt semantics |
| Git integration / checkpoints | T3-owned, works on project repos | None | T3 mutates repo independently of honk policy |
| Approvals | T3 UI shows permission mode, but honk must enforce its own | Optional `session/request_permission` | Default Full access; T3 permission answers are advisory |
| Accounting visibility | T3 can show `usage_update` | Yes (emit from ledger) | No reservations/liability/breach concept in T3 |
| Custom commands / skills | T3 shows agent-advertised slash commands/skills | Yes (`available_commands_update`) | honk has no skills/commands yet |
| Specialist workflows | T3 multi-agent/worktrees/T3 MCP tools | No (T3 side) | Duplicates honk's planned delegation; outside honk policy |
| Keyboard navigation | T3 has shortcuts; not a terminal UI | No | honk PRD wants a thin keyboard-driven TUI first |
| Session history / import | T3 lists/imports native sessions if agent supports `session/list` | Yes | T3 DB vs honk store duplication |

**Assessment:** for a Phase 1 single-shot CLI, T3's rich UI is mostly empty chrome: no tools, no streaming, no cancel, no model picker, no cost history. Its strongest UX argument (mobile and remote) is real but can be met later by a terminal UI over SSH/Tailscale or by a native client, without a resident Node server.

---

## 9. Ecosystem and alternatives

- **ACP clients (primary list, `agentclientprotocol.com/get-started/clients.md`):** Zed (external agents), JetBrains AI Assistant, Neovim (agentic.nvim, avante.nvim, CodeCompanion), Emacs (agent-shell.el), VS Code extensions, Sublime, Qt Creator, Unity, plus terminal clients (Toad, acp-tui, opencode-acp-client, lucid, acpx) and many desktop/web workspaces. This is the strongest argument for ACP: one adapter reaches many surfaces, including cheap terminal UIs.
- **Zed** is the reference client (ACP originated at Zed): custom agents are configured with `command`, `args`, `env` in `agent_servers`; thread import uses `session/list`; MCP servers may be forwarded over ACP. Zed does not ship a FreeBSD build either, but it is a native editor, not a resident Node server. **[DOC]** `https://zed.dev/docs/ai/external-agents`.
- **Toad** (batrachian.ai) is a Python/Textual terminal UI for multiple agents; **acp-tui**, **acpx**, **opencode-acp-client** are lighter terminal clients. These could replace a custom TUI for early ACP testing, but each adds its own runtime/licensing/maintenance profile and none is a first-party honk surface.
- **Rust SDK vs hand-rolled ACP v1:** SDK gives typed v1/v2 messages and a connection driver (23-line minimal agent), but pulls a sizable dependency graph (`anyhow`, `derive_more`, `indexmap`, `serde_with`, `strum`, `futures`, `futures-concurrency`, `rustc-hash`, `tracing`, `uuid`; `agent-client-protocol/Cargo.toml:97-113`; schema `Cargo.toml:75-88`). A hand-rolled v1 subset over `serde_json` is plausible for ~600-900 LOC and keeps honk's dependency discipline; this is an **[ESTIMATE]** to be validated by a spike.
- **Licensing:** T3 Code MIT (source only; trademark restrictions; `TRADEMARK.md`); ACP spec and Rust SDK Apache-2.0; Zed GPL-3.0 (editor), Toad likely MIT (not verified in this pass). No license blocks an external adapter.

---

## 10. Original engineering opportunities

1. **Zero-resident-process default:** keep `honk` ephemeral and make the TUI (or ACP adapter) the only foreground process while in use; no daemon, no background polling. T3's server model is the opposite; do not adopt it for the default path.
2. **Demand-driven initialization:** make `session/new` a pure handle (no disk, no thread). Create the honk thread only on the first `session/prompt`. This makes T3's 15-minute probes free and preserves `0`-write idle.
3. **Deterministic event translation:** define one versioned honk event stream (e.g. `turn_started`, `text_delta`, `tool_call`, `tool_result`, `usage`, `turn_finished`) and build both the TUI and the ACP adapter as pure translators from it. Test with recorded frames, not a live frontend.
4. **Disposable frontend state:** derive the ACP `sessionId` from the honk `thread_id` (or a tiny mapping file that is rebuildable from the thread store). No adapter-side conversation cache. Reconnect is `session/load` reading the authoritative thread store.
5. **Reuse ideas, not frameworks:** T3's hidden Git refs and event-sourced outbox are already recorded in `ARCHITECTURE.md:81` / `RESEARCH.md` §3.1 as techniques; adopt the technique, not the server. T3's process supervision (process groups, `forceKillAfter`, optional cgroup) is a useful reference for Phase 2 cancellation.
6. **Adapter as a separate crate/binary:** keep ACP out of `honk` core; a `honk-acp` binary in its own repo (or workspace member excluded from core LOC/dependency audits) preserves the 4,157-LOC core and 5-crate allowlist.
7. **Unconventional alternative:** build the ACP adapter first only if a second-party client is actually wanted; otherwise a 1-2K LOC native TUI over the same event stream is cheaper and portable. Do not build both in parallel (PRD §4B).

---

## 11. Phase sequencing, smallest experiment, kill criteria

### 11.1 Sequencing

1. **Now:** remain CLI-only (option F). No frontend work.
2. **Phase 2A (authorized slice only):** confined read-only single-tool round trip. As part of its terminal path, expose a deterministic, versioned event stream (at minimum: turn start, assistant text, tool call/result, usage/cost, terminal status) and a read-only thread export for replay. These are needed for cancellation, accounting visibility, and any later surface.
3. **After Phase 2A passes:** implement the minimal native TUI (option E) as an external binary over the event stream: prompt, streaming text, tool cards, cost line, cancel, session list. No git checkpoints, no worktrees, no MCP.
4. **Then, only if a second-party client is wanted:** implement `honk-acp` (option A or a small hand-rolled v1 crate) as an external binary over the same event stream; validate with recorded ACP frames and a v1 conformance harness. No T3 dependency.
5. **Then:** run the §7.3 experiment against unmodified T3. Adopt T3 only as an optional external consumer if all kill criteria pass and the owner accepts the resident-server trade-off.

### 11.2 Smallest falsifiable integration experiment

- **Minimal protocol spike (no T3 install, no LLM):** a ~300-LOC mock ACP v1 agent + a Rust/Python test client that exercises `initialize` → `session/new` → `session/prompt` (streamed chunks) → `session/cancel` → `session/load` replay; assert exact JSON-RPC frames and that `session/load` replays from a honk thread store. This validates the adapter contract before any frontend exists.
- **T3 experiment (authorized, offline):** §7.3 arms, 30 min idle + 10 prompts each, mock agent only.

**Kill criteria (any one falsifies the T3 path for this phase):**
1. Any egress to a non-allowlisted host in arm 3 (opt-out) during idle.
2. Idle CPU > 0.2% of one core or > 8 interrupt wakeups/s (PRD client ceilings, `PRD.md:48`), or idle RSS > 300 MiB for the T3 server alone.
3. More than 12 ACP probe spawns/hour, or any probe that creates a persistent honk thread/disk write.
4. Any LLM/paid request without a user turn (including title/commit-message generation through a non-honk provider) that cannot be disabled by settings.
5. The T3 prompt envelope is forwarded verbatim to the model and cannot be stripped by the adapter without breaking T3's mode/attachment features.
6. `session/load` cannot replay a honk thread from the authoritative store without an adapter-side conversation cache.
7. A T3 rollback or restore path can re-dispatch an uncertain honk effect or resurrect spending authority.
8. Disabling a mandatory behavior requires a T3 fork or upstream patch.
9. The native TUI estimate (1-2K LOC) proves larger than the ACP adapter + integration (1.2-1.8K LOC) plus the resident-server operational cost.

---

## 12. Estimates and limitations

- **Native TUI (option E):** 1,200-2,500 handwritten LOC + tests; dependencies either raw termios/ANSI (0 new crates) or a terminal library (est. 20-40 transitive crates). **[ESTIMATE]**
- **External `honk-acp` adapter:** 1,200-1,800 LOC + 600-1,000 test LOC; hand-rolled v1 over `serde_json` (2 direct crates) or Rust SDK (2 direct crates, larger transitive graph; exact `cargo tree` unmeasured). **[ESTIMATE]**
- **Minimal enabling core change:** a read-only `honk inspect --json`/thread-export path emitting stored events (~20-60 LOC), no new deps. **[ESTIMATE]**
- **T3 Code footprint:** 156.7 MiB CLI tarball; 248.6 MB desktop dmg; resident Node server + SQLite; ~7 KB injected prompt per session. **[MEASURED]**
- **Not measured:** T3 startup time, idle CPU/RSS/wakeups, exact egress destinations without a privileged capture, adapter latency, actual SDK transitive crate count, Toad/Zed license details, and any live inference behavior. These require the §7.3 experiment or a `cargo tree` run.
- **Preserved limitations from prior work:** no sudo/`powermetrics`; process-scoped `ri_energy_nj` only; short windows do not extrapolate to sustained energy; no cross-hardware ranking; Phase 1 timing evidence remains attributed to `8f3c365`, not corrected binaries; `SIGKILL` recovery is distinct from power-loss durability.

---

## 13. Primary-source citations

### honk-core (base `169daf80aaa28999125770b35497f095d10298be`)
- `AGENTS.md:15-20` binding invariants; `:24-27` complexity controls and experimentation.
- `PRD.md:24-36` invariants; `:68` TUI first; `:85` Electron desktop apps non-goal.
- `ARCHITECTURE.md:37-41` Layer 4 surfaces including ACP adapter; `:79-83` T3 patterns adopted/rejected; `:145` T3 as harness rejected, retained as possible external UI.
- `ADR/0005-...md:40-64` external-first admission, dependency allowlist, no dual engines, five invariant suites.
- `ADR/0007-...md:45-71` single authoritative store, pre-dispatch intent, backups vs authority, read hygiene; `:127-131` Phase 1 exit-review remediation (restored-thread lineage binding).
- `HANDOFF.md:28-33` core LOC 4,157, 5 direct crates, 74/70 transitive, CLI surface; `:91-95` Phase 2/3 scope.
- `src/main.rs:6-12,83-122` CLI surface and `run` output; `:129-163` `inspect` counts only.
- `src/engine.rs:47-61` `RunOutcome`; `src/config.rs:1-70` strict config and explicit `api_key_env`.
- `reviews/2026-12-20-phase1-exit-review-remediation.md:20-31` F1/F2 fixes and verification; `:52-54` recommended Phase 2 entry milestone.

### T3 Code (`pingdotgg/t3code` @ `d32738187243115a60de3b63b87e1ddea8137b07`)
- `docs/internals/01_architecture.md:3-48` ownership, event sourcing, bounded replay window.
- `docs/internals/03_providers.md:14-21` strict ACP compliance for non-first-party agents; `:65-76` process/security boundaries.
- `docs/internals/04_environment-auth.md:17-19,36-40,64-90,153-158` scopes, project scripts, push hooks, filesystem boundary.
- `docs/internals/06_t3-connect.md:3-6` Clerk/cloudflared relay.
- `docs/internals/07_server-updates.md:30-81` update commit boundary, crash recovery.
- `packages/provider-acp/src/server/adapter.ts:460-467` env merge; `:1280-1296` MCP env; `:1339-1352` `t3-code` MCP server; `:4162-4170` client capabilities; `:10878-10960` load/resume requirement; `:12492-12510` prompt wrapping; `:8492-8535` usage_update.
- `packages/provider-acp/src/server/AcpSessionRuntime.ts:110-128,1418-1520,2292-2299,2444-2480,2596-2680,2725-2770` spawn, init, session setup, cancel, load.
- `packages/provider-acp/src/server/capabilities.ts:3-97` capability matrix; `clientPolicy.ts:257-303` permission dispositions.
- `packages/provider-acp-registry/src/server/adapter.ts:431-437` terminals only for Devin.
- `packages/provider-acp-registry/src/server/AcpRegistrySupport.ts:2150-2166,2374-2406` local command validation/spawn.
- `packages/provider-acp-registry/src/server/driver.ts:75,347-352,852-930,925-927` probe cache, auth, readiness.
- `packages/provider-acp-registry/src/server/probe.ts:54,336-380,513-520` probe session lifecycle.
- `packages/provider-acp-registry/src/server/textGeneration.ts:34-70` hidden text-generation sessions.
- `packages/provider-core/src/server/orchestrationInstructions.ts:118-148` prompt envelope; `runtimeInstructions.ts:13-48` runtime/PR instructions.
- `packages/effect-acp/src/client.ts:723-756,1137-1250` v1/v2 negotiation and v1 dispatch.
- `packages/shared/src/serverSettings.ts:57-65` text-generation fallback drivers exclude ACP.
- `packages/contracts/src/settings.ts:1181-1190,1508,1513-1515,1561,1623-1656` defaults.
- `packages/contracts/src/providerPolicy.ts:32` default runtime mode `full-access`.
- `apps/server/src/config.ts:153-167` state paths; `apps/server/src/provider/ModelManifest.ts:28-35,248-290` manifest fetch; `apps/server/src/telemetry/AnalyticsService.ts:75-77` telemetry; `apps/server/src/orchestration-v2/Orchestrator.ts:886-899,8868-8876` title effect; `apps/server/src/orchestration-v2/CheckpointService.ts:305` hidden refs.
- `install.sh:163-173` platform support; GitHub release `v0.1.17` asset sizes (measured).
- `https://t3.codes/docs/providers-acp`, `https://t3.codes/docs/install`, `https://t3.codes/docs/faq`, `https://t3.codes/docs/permission-modes`, `https://t3.codes/docs/telemetry`, `https://t3.codes/docs/remote-access`, `https://t3.codes/docs/background-service`.

### ACP spec (`agentclientprotocol/agent-client-protocol` @ `0514d64fa228df0b9def0446829d49046fc2e0f4`)
- `README.md:23` stable version 1.
- `docs/protocol/v1/initialization.mdx:95-101,253-256,279,325` negotiation, load capability, baseline content/methods.
- `docs/protocol/v1/transports.mdx:6-24` stdio framing.
- `docs/protocol/v1/session-setup.mdx:459-471` MCP stdio MUST.
- `docs/protocol/v1/prompt-turn.mdx:505-533` `usage_update`.
- `docs/protocol/v1/cancellation.mdx:16-26` cancel response.
- `docs/protocol/v1/security.mdx:10-13` advisory permissions, no sandbox.
- `docs/protocol/v2/migration.mdx:20-80` v2 Preview and breaking changes.
- `schema/v1/meta.json` v1 method list.

### ACP Rust SDK (`agentclientprotocol/rust-sdk` @ `dd927ca4c544adf3f315ac7a48dfd4a9fd2b9ac2`)
- `Cargo.toml:23,29,40` MSRV, crate versions; `src/agent-client-protocol/Cargo.toml:17-113` features/deps; `examples/simple_agent.rs:1-23`.
- `agent-client-protocol-schema/Cargo.toml:75-88` schema deps.

### External docs
- `https://agentclientprotocol.com/get-started/clients.md`; `https://agentclientprotocol.com/get-started/registry.md`; `https://agentclientprotocol.com/libraries/rust.md`.
- `https://zed.dev/docs/ai/external-agents`.
- GitHub API metadata for `pingdotgg/t3code`, `agentclientprotocol/agent-client-protocol`, `agentclientprotocol/rust-sdk` (queried 2026-12-21 UTC).
