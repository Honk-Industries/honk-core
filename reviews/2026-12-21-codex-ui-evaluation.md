# Codex UI / App-Server Evaluation (Supplement to the T3 Code / ACP Investigation)

**Date:** 2026-12-21 (UTC)
**Investigator:** DS1214 (`deepseek/deepseek-v4.1-flash-1214`)
**Project base:** `Honk-Industries/honk-core`, `main` @ `660969575334c955c2167c42312b7d44aee3561a` (T3 Code / ACP report committed; Phase 1 closed; Phase 2 not started)
**Scope:** research and feasibility only. No installation, compilation, execution, paid inference, deployment, repository change, ADR amendment, commit, push, or Phase 2 implementation.
**Method:** deterministic source extraction from a shallow clone in isolated scratch, primary upstream docs, and GitHub API metadata. Evidence labels: **[SOURCE]** source-verified at the pinned revision; **[DOC]** upstream documentation; **[MEASURED]** observed in this investigation; **[ESTIMATE]** projected, unmeasured; **[HYPOTHESIS]** unvalidated.

**Pinned revisions inspected**

| Upstream | Revision | Date | Notes |
|---|---|---|---|
| `openai/codex` | `bbbd405283202f44a80ebe5efae8f9d0ba8881c6` | 2026-12-20T23:28:17Z | shallow clone, 177 MB, 11,398 tracked files, 6,693 Rust files; Apache-2.0 |
| `openai/codex` latest release | `rust-v0.179.0` | 2026-12-17T22:51:58Z | `codex-aarch64-apple-darwin.tar.gz` 114.4 MiB; `codex-app-server-aarch64-apple-darwin.tar.gz` 86.5 MiB |
| Prior T3 Code report | `reviews/2026-12-21-t3code-acp-evaluation.md` | 2026-12-21 | conclusions referenced throughout |

Latest stable release: `rust-v0.179.0` (2026-12-17); repository activity is not used as evidence of protocol stability. The protocol evidence used below is documented method removal and field deprecation in `codex-rs/app-server/README.md`.

**Attribution audit (2026-12-21):** Every Codex claim in this report was checked against the `openai/codex` tree at `bbbd405283202f44a80ebe5efae8f9d0ba8881c6`; every T3 Code claim was checked against the `pingdotgg/t3code` tree at `d32738187243115a60de3b63b87e1ddea8137b07` (the T3 evaluation clone). "T3 Code's Codex provider" means T3 Code's own provider adapter that launches Codex's `app-server` (`apps/server/src/provider/codexLaunchArgs.ts:27`), not a Codex component. No Codex finding relies on T3 source, and no T3 finding relies on Codex source.

---

## 0. Verdicts (BLUF)

| Option | Verdict | One-line reason |
|---|---|---|
| **A. Unmodified Codex TUI on a honk backend** | **NO-GO** | Wire substitution is possible via `codex --remote`, but the TUI still loads Codex config/auth, performs Codex telemetry/update/announcement egress, generates automatic titles and recaps through hidden temporary threads, ships no FreeBSD release or CI target (FreeBSD support unverified), and needs a large Codex-shaped app-server backend. |
| **B. Minimally patched Codex TUI** | **NO-GO** | Several behaviors (automatic title threads, Codex config/auth loading, telemetry/update, account/rate-limit UI) are structural; a patch set would still carry Codex runtime obligations and must track a documented method removal (`thread/rollback`) and field deprecations. |
| **C. Stripped-down downstream fork** | **NO-GO** | 393,279 physical LOC across 944 production TUI files; permanent fork, Apache-2.0 notice obligations, a documented method removal (`thread/rollback`), no version negotiation, no FreeBSD release/CI target (build unverified). |
| **D. Selectively extracted Codex components** | **CONDITIONAL GO (micro-spike only)** | Only a single small component (or ≤1,000 LOC text subset) is worth testing against a from-scratch implementation. The broad 12-18K LOC bundle is rejected as counterproductive. Do not extract composer, history, session, approval, usage, markdown/diff bundles. |
| **E. Independent native TUI informed by Codex** | **GO in principle; owner decision after Phase 2A** | Remains the best first-party surface: small, portable, no resident Codex runtime, no Codex config/auth/telemetry, full control of semantics. It is not started by this research and Phase 2A scope is unchanged. |
| **F. External Codex app-server compatibility adapter** | **NO-GO as a product boundary** | 200 client methods, 8 server requests, 89 notifications, no protocol version, Codex-shaped bootstrap and event semantics. A bounded throwaway compatibility spike is defensible only if the owner explicitly requires the Codex TUI; it is not a general Honk interoperability boundary. |
| **G. T3 Code / ACP (previous investigation)** | **Unchanged:** T3 Code NO-GO; ACP GO as deferred external boundary | Codex evidence does not invalidate the T3 conclusions. ACP remains the smaller, cleaner second-party boundary. |
| **H. Continue CLI-only** | **GO now** | No frontend now; Phase 2A scope is unchanged. Frontend work waits for an owner decision after Phase 2A closes. |

**Supersedes:** the Phase 2A event-stream/thread-export recommendation formerly in `reviews/2026-12-21-t3code-acp-evaluation.md` §11.1 and the related ACP wording that put ACP after Phase 2A "exposes a versioned event stream and thread replay"; the T3 report was minimally amended to remove them. Phase 2A remains as originally defined; any event interface or replay support is a separate post-Phase-2A proposal.

**Review disposition (2026-12-21):** In response to owner review: (1) extraction scope was cut to a ≤1,000 LOC micro-spike, with the broad 12-18K bundle rejected; (2) Phase 2A scope is unchanged, and event-protocol/replay work is a post-Phase-2A proposal only; (3) dependency numbers are marked as all-target/workspace upper bounds, not target-specific closures; (4) protocol-stability evidence now rests on documented method removal and field deprecation, not repository popularity or issue counts; (5) FreeBSD is described as unverified, not impossible.

**Overall recommendation:** If the owner authorizes a frontend after Phase 2A closes, build our own thin native TUI; use Codex as a design reference and, at most, a single small text module via an authorized micro-extraction spike if it clearly beats our own code. Do not adopt the Codex TUI, do not implement Codex app-server compatibility as a strategy, and do not revisit T3 Code.

---

## 1. What remains unchanged and what is reconsidered

**Unchanged from `reviews/2026-12-21-t3code-acp-evaluation.md`:**
- T3 Code adoption is NO-GO for Phase 2.
- ACP is GO only as a deferred, external, v1-only boundary after Phase 2A; not in core, no MCP baseline, no permission delegation.
- Native thin TUI is the first-party surface; CLI-only until Phase 2A passes.
- Frontend state must remain disposable; honk retains exclusive execution, accounting, confinement, and session authority.
- T3 Code's resident Node/SQLite server and prompt/MCP injection remain disqualifying for the default path.

**Reconsidered or strengthened by Codex evidence:**
1. **The native TUI estimate in the T3 report (1,200-2,500 LOC) is only valid for a minimal plain-text TUI.** Codex-parity rendering (streaming Markdown, syntax highlighting, diffs, composer, approvals, session navigation) is far larger. The TUI should be scoped minimally; Codex's 393K LOC TUI is evidence of what happens when a terminal UI grows without a hard complexity boundary.
2. **Frontend research does not change Phase 2A scope.** Codex TUI and ACP both show that a future frontend would need structured turn/item/tool identities, streaming deltas, tool lifecycle, usage/cost, and cancellation. That is evidence about a future frontend, not a reason to add a versioned event protocol to the already-defined Phase 2A milestone. Phase 2A remains as specified; any event-surface addition is a separate proposal after Phase 2A closure.
3. **A future frontend will need replay; do not add it to Phase 2A.** `honk inspect` prints counts only (`src/main.rs:129-163`), and both Codex TUI (`thread/resume` plus history paging) and ACP (`session/load`) need replay. Record this as a post-Phase-2A decision, not a Phase 2A requirement.
4. **ACP remains a better interoperability boundary than Codex app-server.** ACP is smaller, versioned (v1 stable, v2 Preview), transport-simple (stdio for v1), and client-agnostic. Codex app-server is larger, unversioned, and shaped by one client family.
5. **Broad selective extraction is not justified; only a micro-extraction could be.** A 12,000-18,000 LOC extraction to support a 2,000-4,000 LOC TUI is 3-9x the TUI target and is rejected. Only a single small component (or ≤1,000 LOC text subset) should be tested against a from-scratch implementation, in an external crate with Apache-2.0 notices.

---

## 2. Codex TUI architecture and coupling

### 2.1 Scale

- **TUI:** 1,514 Rust files tracked under `codex-rs/tui`; `tui/src` contains **944 production files / 393,279 physical LOC** plus 542 separate test files / 267,527 LOC (separate test files and `tests/` excluded from the production count; inline test modules inside production files remain included). Subsystem file LOC (production files): `chatwidget/` 86,851; `bottom_pane/` 75,141; `app/` 110,031; `history_cell/` 8,201; `exec_cell/` 2,413; `resume_picker/` 8,570; `tui/` 4,083; `render/` 2,512. **[MEASURED]**
- **TUI tests:** 1,661 `.snap` snapshot files. **[MEASURED]**
- **App-server:** `app-server/src` 64,652 production LOC across 157 files; `app-server-protocol/src` 31,455 production LOC; `app-server-client/src` 8,658; `app-server-remote-client` 1,923. **[MEASURED]**
- **Release footprint:** `codex-aarch64-apple-darwin.tar.gz` 114.4 MiB; `codex-app-server-aarch64-apple-darwin.tar.gz` 86.5 MiB; desktop `.dmg` 235.4 MiB. **[MEASURED]**

### 2.2 Startup, event loop, and backend communication

`codex-tui` is a terminal front end over Codex's app-server protocol, not a standalone protocol client:

1. `codex-rs/tui/src/main.rs:38-44` calls `run_main(..., explicit_remote_endpoint = None)`; the standalone `codex-tui` binary cannot use `--remote`. The user-facing `codex` CLI parses `--remote` (`codex-rs/cli/src/main.rs:1024-1032`) and passes the endpoint into the TUI.
2. `run_main` (`tui/src/lib.rs:1190-1210`) installs error handling, system-motion probing, and dispatches to `startup_orchestration::run_main_inner` (`tui/src/startup_orchestration.rs:53`).
3. Startup loads `CODEX_HOME` and `config.toml` (`startup_orchestration.rs:152-160`, `lib.rs:2673-2778`), builds `LocalSettings` (`local_settings.rs:26-44`), loads auth policy (`startup_orchestration.rs:692-713`), and selects one of four targets (`AppServerTarget`: Embedded, LocalDaemon, Remote, Cloud; `lib.rs:359-376`).
4. `codex --remote ...` sets `explicit_remote_endpoint`; `implicit_connection` becomes false (`startup_orchestration.rs:246`), so the automatic shared daemon is not started (`:736-818`). Without `--remote`/`--no-daemon`, a shared background app-server daemon is auto-started on Unix/Windows (`daemon_startup.rs:1-4`, `startup_orchestration.rs:792-818`).
5. `run_ratatui_app` (`lib.rs:1264-1330`) creates the TUI, prewarms the announcement fetch (`lib.rs:1308`), may show the update prompt (`lib.rs:1329`), starts Statsig/analytics based on config (`lib.rs:2193-2217`), and calls `App::run` (`lib.rs:2522`; `app/startup.rs:417`).
6. The main loop consumes `AppServerEvent`s from `AppServerSession::next_event` (`tui/src/app_server_session.rs:1312-1370`) and TUI key/resize events. Backend events are dispatched in `tui/src/app/app_server_events.rs:1-20`; server requests are resolved in `tui/src/app/app_server_requests.rs:1-80`.

Backend bootstrap is mandatory and Codex-shaped:
- `account/read` must succeed (`app_server_session.rs:1305-1312`).
- `model/list` must succeed and return at least one model; empty catalog is fatal for the non-Cloud path (`app_server_session.rs:1260-1265`).
- `configRequirements/read` is required; a `-32601` method-not-found is tolerated only in Cloud mode (`app_server_session.rs:1153-1180`).
- `collaborationMode/list` is optional and has a 2-second timeout (`tui/src/collaboration_modes.rs:70-100`).
- `thread/start` is required to open a thread (`app_server_session.rs:1370-1383`, `:1421-1590`).

### 2.3 Dependency closure and coupling points

- `codex-rs/tui/Cargo.toml:24-92` lists **132 direct dependency entries across all Cargo target sections** (macOS, Linux, Windows, Unix, non-Android), of which **60 are `codex-*` workspace crates**. This is not a single-target dependency closure.
- Recursive traversal of workspace `Cargo.toml` dependencies finds **157 workspace crates** and **245 unique external crate names** before target/feature filtering. These are workspace-level upper bounds, **not** a target-specific closure; the workspace lockfile is likewise not used as a dependency metric because it spans all members and targets. These numbers are **not** comparable to honk-core's 74 macOS / 70 FreeBSD active-host crate counts (which come from a per-host dependency check). A normalized comparison requires `cargo tree --target aarch64-apple-darwin` (and a FreeBSD target build) with target/feature filtering; it was not run because compilation/build is out of scope. Dependency comparisons in the matrix are therefore qualitative, not numeric. **[MEASURED / upper bound, not normalized]**
- **Toolchain:** Rust `1.99.1` (`codex-rs/rust-toolchain.toml:2`), edition 2024 (`codex-rs/Cargo.toml:189`), while honk-core is edition 2021 and built on FreeBSD with Rust 1.98.1 (`HANDOFF.md:56`). **[SOURCE]**
- **Patched third-party crates:** the workspace replaces crates.io `crossterm`, `tokio-tungstenite`, `tungstenite`, and `v8` with OpenAI forks (`codex-rs/Cargo.toml:708-714`). Reusing TUI code drags this patch set or requires adapting to upstream crates. **[SOURCE]**
- **Direct coupling by import (production files):** `codex_app_server_protocol::` in 250 files; `codex_protocol::` in 220; `codex_config::` in 104; `codex_login::` in 13; `codex_state::` in 9; `codex_rollout::` in 12; `codex_features::` in 30; `legacy_core::` in 141; `codex_core::` in 0. **[MEASURED]**
- **Dependencies on Codex infrastructure:** `codex-config` and `codex-login` (config/auth), `codex-state`, `codex-thread-store`, `codex-rollout`, `codex-history` (persistence), `codex-sandboxing`, `codex-windows-sandbox` (sandbox), `codex-model-provider`, `codex-model-provider-info`, `codex-models-manager`, `codex-backend-client`, `codex-api` (provider/backend), `codex-otel`, `codex-statsig` (telemetry), `codex-app-server-client`, `codex-app-server-daemon` (runtime). **[SOURCE]** `tui/Cargo.toml:24-92`.

**Coupling verdict:** the app-server is a real *wire* boundary (the TUI performs backend operations through `AppServerClient` and cannot call `codex_core` directly), but it is not a clean *component* boundary. The TUI statically links and initializes Codex config, auth, state, sandbox, telemetry, and provider crates, and 250 TUI files depend on the app-server protocol types.

---

## 3. Backend substitutability

### 3.1 Transports and connection

`codex app-server` supports `stdio://` (default), `ws://IP:PORT`, `unix://` / `unix://PATH`, and `off` (`codex-rs/app-server/src/main.rs:46-53`; official docs). The TUI's remote client supports only:

- `ws://host:port`
- `wss://host:port`
- `unix://` (default control socket)
- `unix://PATH`

(`codex-rs/app-server-remote-client/src/remote.rs:72-90`; `cli/src/main.rs:1024-1032`). Unix sockets use a WebSocket handshake over the Unix socket (`remote.rs:72-73`, `:815-830`). Bearer auth is sent as `Authorization: Bearer` only over `wss://` or loopback `ws://` (`remote.rs:755-785`); `--remote-auth-token-env` names the env var (`cli/src/main.rs:1030-1032`). Server-side, the Unix socket directory must be user-owned with mode `0700` (`codex-rs/uds/src/lib.rs:21-25,114-147`).

**No stdio remote path exists for the TUI.** A honk backend that wants to serve an unmodified TUI must serve WebSocket (TCP or UDS), not just newline-delimited stdio.

### 3.2 Protocol surface

The app-server protocol is JSON-RPC 2.0 with Codex-specific schemas (`codex-rs/app-server-protocol/src/protocol/common.rs`):

| Direction | Count at pinned revision | Evidence |
|---|---|---|
| Client requests | **200** | `common.rs:551-2018` |
| Server-to-client requests | **8** | `common.rs:2019-2166` |
| Server notifications | **89** | `common.rs:2167+` |

The TUI production code references **111** `ClientRequest` variants, **90** `ServerNotification` names (89 current variants plus legacy `AccountLoginCompleted`), and **17** `ServerRequest` names (8 current wire requests plus 9 legacy/alias names). **[MEASURED]**

- **Handshake:** `initialize` takes `{clientInfo, capabilities}`; `InitializeCapabilities` has `experimentalApi`, `requiredHumanApproval`, `explicitGatewayOauth`, `requestAttestation`, `mcpServerOpenaiFormElicitation`, `extensions`, and `optOutNotificationMethods` (`codex-rs/app-server-protocol/src/protocol/v1.rs:29-74`). Response is `{userAgent, codexHome, platformFamily, platformOs}` (`v1.rs:76-88`). **There is no `protocolVersion` field.** Compatibility is by method presence/field tolerance; the TUI has explicit fallbacks for `-32601` and for unsupported history/dynamic-tools fields (`tui/src/app_server_session.rs:290,302,331-388`).
- **Bootstrap fields are Codex-shaped:** `account/read` returns `requiresOpenaiAuth`, optional account; `model/list` requires a list of `Model` objects with `id`, `model`, `displayName`, `description`, `hidden`, `supportedReasoningEfforts`, `defaultReasoningEffort`, `inputModalities`, `isDefault` (`app-server-protocol/src/protocol/v2/model.rs:163-227`); `configRequirements/read` returns Codex requirements; `thread/start` returns a large `ThreadStartResponse` (`v2/thread.rs:208-245`).
- **Server requests** are approvals/questions: `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/tool/requestUserInput`, `mcpServer/elicitation/request`, `item/permissions/requestApproval`, `item/tool/call`, `account/chatgptAuthTokens/refresh`, `attestation/generate` (`common.rs:2019-2166`).
- **Usage:** `thread/tokenUsage/updated` notifications carry `ThreadTokenUsage` (`v2/thread.rs:2352-2424`); `/status` cost uses `ThreadUsage.native_usage_usd_micros` or `estimated_usage_usd_micros` (`v2/thread_usage.rs:11-34`; `tui/src/status/thread_usage.rs:36-42`). There is no pre-dispatch reservation, retained-liability, or breach concept.
- **Reasons/platform:** `InitializeResponse.platform_os` is mapped only for `linux`, `macos`, `windows`; anything else becomes `Platform::Unknown` (`codex-rs/utils/path-uri/src/platform.rs:17-23`).

### 3.3 Undocumented or Codex-specific client assumptions

- `userAgent` is parsed after `/` for a version (`app-server-remote-client/src/remote.rs:914-926`; `tui/src/app_server_session.rs:1037-1042`). A honk backend would have to return a plausible `userAgent/version` string (or empty, with fallbacks) even though it is not Codex.
- `codexHome` is a required absolute path in `InitializeResponse` (`v1.rs:79-81`); it is exposed in the session and used by Codex-specific paths. A honk backend would return a honk directory under a Codex-named field.
- `platformFamily`/`platformOs` shape path handling; `freebsd` is unknown (`platform.rs:17-23`).
- The TUI expects an `account`/`rateLimits` model; `account/read` drives login-screen decisions (`tui/src/lib.rs:1481-1516,2793-2800`), and `account/rateLimits/updated` / `/status` show ChatGPT-plan quota semantics (`tui/src/status/rate_limits.rs:1-24`).
- `thread/start` config overrides use Codex keys (`features.*`, `mcp_servers.*`, `web_search`, `default_permissions`, `sandbox_workspace_write.*`) (`temporary_structured_request.rs:94-150`; `app_server_session.rs:1421-1590`). A honk backend with fail-closed unknown-key config cannot treat these as honk config; it must ignore or translate them.
- The TUI automatically creates **ephemeral structured threads** for titles and recaps:
  - Title generation on the first user message (`tui/src/app/user_turn_submission.rs:113-129`; `tui/src/app/thread_title.rs:75-200`).
  - Automatic recap when the terminal is unfocused, default on (30-minute delay, minimum 3 completed turns) (`tui/src/app/recap.rs:1-2,116-127,172-240`; `config/src/types.rs:1032-1035`).
  - Both use `thread/start` with `ephemeral: true`, `thread_source: feature("thread_title" | "system")`, an isolated config, and `turn/start` with an output schema (`tui/src/temporary_structured_request.rs:49-164`). A honk backend that does not recognize ephemeral/structured threads would create extra honk threads and spend; a backend that refuses them cleanly (e.g., error) lets the TUI fall back to a local title.
- The TUI starts a local dynamic-tools MCP server in Embedded/LocalDaemon mode (`tui/src/app/startup.rs:806-820`) and can pass `mcp_servers.codex_tui` in thread config (`app_server_session.rs:346-350`). With `--remote`, that local server is skipped, but the TUI still reads MCP config for temporary threads (`temporary_structured_request.rs:104-110`).
- The TUI runs a shared background app-server daemon by default on Unix/Windows unless `--no-daemon` or `--remote` (`daemon_startup.rs:1-4`; `startup_orchestration.rs:736-818`).

### 3.4 Can an unmodified TUI use an independent honk backend?

**Yes at the wire level, via `codex --remote ws://127.0.0.1:PORT` or `codex --remote unix://PATH`, with an independently implemented app-server endpoint.** No fork is needed to connect. But:

- It requires a WebSocket/UDS JSON-RPC server implementing at least the bootstrap and turn paths (estimate: 15-25 client methods plus 10-15 notifications; see §3.5), including Codex-shaped `account/read`, `model/list`, `configRequirements/read`, `thread/start`, `turn/start`, `turn/interrupt`, and structured thread events.
- The TUI process still links and loads Codex config/auth/telemetry/update code; it is not a thin client.
- To remove Codex-specific UI and side effects (automatic title/recap, Codex account/rate-limit panels, update prompt, announcement fetch, local config writes), you need either backend-side refusal/normalization plus Codex config flags, or a patch/fork. Clean removal is **substantial refactoring or a fork**, not a small patch.

### 3.5 Minimum viable protocol subset for the TUI (estimate)

The following is the smallest set consistent with the TUI's bootstrap and a basic prompt turn; it is an **[ESTIMATE]** and must be validated by the experiment in §11.

- Handshake: `initialize`, `initialized`.
- Bootstrap: `account/read`, `model/list`, `configRequirements/read`; `collaborationMode/list` optional.
- Thread: `thread/start`, `thread/resume`, `thread/list`, `thread/read`, `thread/items/list` (or `thread/turns/list`), `thread/unsubscribe`, `thread/name/set`, `thread/archive` and `thread/delete` optional.
- Turn: `turn/start`, `turn/interrupt`; `turn/steer` optional.
- Events: `turn/started`, `item/started`, `item/agentMessage/delta`, `item/completed`, `turn/completed`, `thread/tokenUsage/updated`, `thread/status/changed`, `error`, `configWarning`, `deprecationNotice`, `thread/name/updated`.
- Server requests (only if honk policy chooses to ask the UI): `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`; `item/tool/requestUserInput` optional.
- Structured requests: `thread/start` with `ephemeral: true` + `turn/start` with `outputSchema` for TUI titles/recaps (or refuse them to trigger local fallback).
- Config: `config/read`, `config/value/write`, `config/batchWrite` for TUI settings; can be stubbed/denied at first.

Even this narrow set is roughly the size of ACP v1's entire required surface, with a much larger schema and no version negotiation.

### 3.6 Other clients that could use the same boundary

- **Codex VS Code extension** (and other Codex rich clients named by upstream) uses the same app-server protocol (official docs: app-server "is the interface Codex uses to power rich clients (for example, the Codex VS Code extension)"). A honk app-server backend could in principle serve those clients, but their expectations are Codex-specific.
- **T3 Code's Codex provider** already speaks this protocol: it has a generated `effect-codex-app-server` client (`packages/effect-codex-app-server/src/_generated/meta.gen.ts:4-66`) and spawns `<binaryPath> app-server` (`apps/server/src/provider/codexLaunchArgs.ts:27`). It calls `account/read`, `config/read`, `configRequirements/read`, `skills/list`, `model/list`, `thread/start`, `turn/start`, `thread/read`, `thread/revert`, `thread/turns/list`, and reads `<codexHome>/models_cache.json` (`apps/server/src/provider/CodexProvider.ts:568-612,792-826`). A honk backend would have to impersonate Codex account/catalog semantics and would still trigger T3's Codex login/quota UI. This is not a better boundary than ACP for T3.
- **Zed, JetBrains, Neovim, Emacs, and Toad** use ACP, not Codex app-server. ACP remains the broader interoperability choice.

---

## 4. Three propositions

### 4.1 Adopting the Codex TUI (A/B/C)

**NO-GO.** Reasons:

1. **Dependency and runtime coupling:** the TUI declares 60 `codex-*` direct dependency entries and 132 direct entries across all Cargo target sections (per-target closure unmeasured); it loads Codex config/auth and initializes Codex subsystems even when `--remote` is used (`tui/src/lib.rs:7-80,1190-1210`; `startup_orchestration.rs:152-160,692-713`).
2. **Hidden inference:** automatic title generation on first message and automatic recaps spawn ephemeral backend threads (`user_turn_submission.rs:113-129`; `app/recap.rs:1-2,116-127`; `temporary_structured_request.rs:49-164`). With a honk backend that accepts them, this is unreviewed spend and duplicate thread creation; with a backend that refuses, the TUI falls back but still carries the machinery.
3. **Unsolicited egress/update behavior:** startup performs an update check (GitHub/Homebrew/npm) when cached state is older than 20 hours (`tui/src/updates.rs:26-50,61-62`), prewarms a `raw.githubusercontent.com` announcement fetch (`lib.rs:1308`; `tooltips.rs:17,188-198`), and may start Statsig/analytics (`lib.rs:2193-2217`; `startup_orchestration.rs:906`). These can be partly disabled by Codex config, but they are Codex features, not honk features.
4. **Configuration/auth surface:** TUI reads and writes `$CODEX_HOME/config.toml` (`local_settings.rs:26-44`; `recap/mod.rs:185`; `app/backend_selection.rs:605`; `app/status_line_settings.rs:29`; `app/model_defaults.rs:146`) and loads Codex auth policy. This is a second configuration and credential surface that honk would have to explain and isolate.
5. **Portability:** no FreeBSD release or CI target; release targets are aarch64/x86_64 macOS, x86_64/aarch64 Linux musl, and Windows (`.github/workflows/rust-release.yml:94-120`; `.github/workflows/rust-release-windows.yml:40-42`). Official README lists macOS, Linux, Windows only (`README.md:16-64`). FreeBSD support is therefore unverified, not proven impossible. Rust 1.99.1 / edition 2024.
6. **Size:** 114.4 MiB compressed macOS binary; 393K production LOC; 1,661 snapshots. A fork is a permanent maintenance liability.
7. **No fork-free "clean" mode:** a backend can ignore/reject Codex-specific calls, but the TUI binary still carries the Codex runtime and will still show Codex account/quota/update surfaces unless patched.

**Option A** (zero source patch, backend only) is technically connectable but not a defensible product architecture. **Options B/C** add patch/fork burden on top.

### 4.2 Implementing Codex app-server compatibility (F)

**NO-GO as a product boundary.** Reasons:

1. **Surface:** 200 client methods, 8 server requests, 89 notifications; TUI references 111/90/17. Even the narrow TUI subset (§3.5) is ~15-25 methods + 10-15 notifications with exact Codex field shapes.
2. **No version negotiation and a documented removal:** `initialize` carries no protocol version; compatibility is method-presence probing and fallbacks (`v1.rs:29-88`; `tui/src/app_server_session.rs:290,302,385`). The protocol README records an actual removal: `thread/rollback` has been removed and now uses the generic unknown-method rejection path (`app-server/README.md:927-933`); `experimentalApi` does not identify a compatible GUI version (`app-server/README.md:555`); deprecated fields remain accepted (`app-server/README.md:873-880`); older-server omissions are documented throughout (`:59,218,583,637,662,892,901,1050,1207,1223`). That is direct evidence of compatibility drift, independent of repository popularity.
3. **Codex-shaped semantics:** account, rate limits, model catalog, permissions, sandbox policy, thread items, turn status, usage cost, approvals, MCP, skills/plugins/apps, config layers, ephemeral structured threads. Mapping these to honk is a large translation layer, not a thin adapter.
4. **No broader advantage over ACP:** ACP already gives one boundary to T3, Zed, JetBrains, Neovim, Emacs, and terminal clients with a stable v1 spec and ~20 methods. App-server gives one client family (Codex TUI and VS Code extension; official docs name the VS Code extension as an example) plus a Codex-specific T3 provider path.
5. **Cost:** an estimated 2,000-5,000 LOC for a narrow TUI-compatible subset, plus WebSocket/UDS transport, schema types, fixtures, and ongoing drift. **[ESTIMATE]**
6. **T3 Code path:** T3's Codex provider expects Codex login/account/models cache semantics (`CodexProvider.ts:568-612,792-826`); a honk backend would have to impersonate Codex account/catalog behavior and would confuse users with Codex quota UI. Not justified.

A **bounded throwaway spike** (option F only as an experiment) is defensible if the owner specifically wants to test the Codex TUI; it should be time-boxed and have explicit kill criteria. It should not become a maintained compatibility layer.

### 4.3 Selective appropriation (D)

**CONDITIONAL GO only for a micro-spike (≤~1,000 LOC total), not the broad bundle.** The broad bundle is 12,000-18,000 LOC, which is 3-9x the proposed 2,000-4,000 LOC TUI and is rejected. Only a single small generic component (or ≤1,000 LOC text subset) may be tested against a from-scratch implementation, in a separate external crate with Apache-2.0 and NOTICE obligations. Do not extract composer, history cells, session navigation, approvals, usage, or the markdown/diff bundles.

**Ranked inventory** (file LOC includes inline unit tests where present; "coupling" is what must be replaced or carried). Only rank 1 is inside the micro-extraction budget; ranks 2-12 are reference candidates and are not recommended for extraction in this phase:

| Rank | Component | Source (pinned) | File LOC | Coupling | Tests | Extraction effort | Recommendation |
|---|---|---|---|---|---|---|---|
| 1 | Unicode width, truncation, text formatting (and wrapping separately) | `tui/src/width.rs` (207), `line_truncation.rs` (177), `text_formatting.rs` (528) = **912**; `wrapping.rs` (2,199) | 912 in budget; 3,111 with wrapping | No `codex_*` imports; uses `unicode-width`, `unicode-segmentation`, `unicode-bidi`, `textwrap`, `icu_properties`, `ratatui` | `line_truncation_tests.rs`, inline tests; `wrapping_reuse_tests.rs` | S-M | **Benchmark candidate only; default is from-scratch (~200-400 LOC).** Start with a single module (`line_truncation.rs` 177 or `width.rs` 207); extract more only if it clearly beats from-scratch on LOC/tests. `wrapping.rs` (2,199 LOC) exceeds the ~1K budget and is excluded. |
| 2 | Syntax highlighting (streaming + themes) | `tui/src/render/highlight.rs` (1,737), `render/highlight_streaming.rs` (119), `render/model_themes.rs` (28), `tui/assets/themes/*.tmTheme` | 1,884 + assets | Only `super::model_themes`; `syntect` 5 (regex-onig), `two-face` 0.5, `ratatui` | Inline tests; highlight tests | S-M | **Out of micro budget (1,884). Do not extract in this phase.** If highlighting is wanted, use syntect directly with a small adapter; preserve notices if themes are copied. |
| 3 | Markdown rendering + streaming (reduced core) | `tui/src/markdown_render.rs` (3,632), `markdown_render/` (2,920), `markdown_stream.rs` (905), `markdown.rs` (734), `markdown_text_merge.rs` (50) | up to 8,241 | Needs `style`, `color`, `terminal_palette`, `terminal_hyperlinks`, `render::highlight`, `render::line_utils`, `width`, `wrapping`, `line_truncation`; submodules add `codex_utils_path_uri`, `codex_mermaid`, `codex_config`, `assistant_directives`, `history_cell` | 35 inline + 123 in `markdown_render_tests.rs`; 29 markdown snapshots | M-L | **Out of micro budget (up to 8,241). Do not extract in this phase.** If Markdown is wanted, implement a small subset over pulldown-cmark. |
| 4 | Diff rendering | `tui/src/diff_render.rs` (2,585) | 2,585 | `diffy`, `unicode-segmentation`, `ratatui`; local `color`, `exec_command::relativize_to_home` (replace with a 10-line helper), `render::{Insets,highlight,renderable}`, `terminal_hyperlinks`, `terminal_palette` | 45 inline tests | M | **Out of micro budget (2,585). Do not extract in this phase.** Implement a small unified-diff view from scratch if needed. |
| 5 | Custom terminal, inline history, scrollback | `tui/src/custom_terminal.rs` (1,820), `tui/src/insert_history.rs` (1,831), `tui/src/tui/scrollback.rs` (88) | 3,739 | `custom_terminal.rs` derived from Ratatui (MIT header at lines 1-8); `insert_history` uses width/wrapping/hyperlinks/line_utils | `custom_terminal_test_support.rs`; inline tests | S-M | **Out of micro budget (3,739). Do not extract in this phase.** Use Ratatui's terminal wrapper for the minimal TUI. |
| 6 | Terminal palette, hyperlinks, capabilities | `tui/src/terminal_hyperlinks.rs` (1,740), `terminal_capabilities.rs` (703), `terminal_palette.rs` (520), `color.rs` (75) | 3,038 | `terminal_hyperlinks.rs` imports `codex_utils_path_uri`, `markdown_render::{FileLink,SourceLocation}`, `width`, `wrapping`; replaceable | `terminal_hyperlinks_tests.rs`; terminal capability tests | M | **Out of micro budget (3,038). Do not extract in this phase.** OSC 8/color detection can be a small separate helper if needed. |
| 7 | Approval dialog / request handling pattern | `tui/src/bottom_pane/approval_overlay.rs` (2,716), `app/app_server_requests.rs` (1,203), `chatwidget/tool_requests.rs` (460) | 4,379 | App events, keymap, command parsing, protocol request types (`codex_app_server_protocol`) | Snapshots and tests | L | **Techniques only.** Reimplement a small approval view over honk's policy decision; do not copy protocol handlers. |
| 8 | Usage and accounting visualization | `tui/src/chatwidget/usage.rs` (638), `chatwidget/thread_usage.rs` (460), `status/thread_usage.rs` (318), `status/rate_limits.rs` (642), `status/card.rs` (975) | 3,033 | `codex_app_server_protocol::{ThreadUsage,RateLimitSnapshot}`, `codex_protocol::account::PlanType`, `codex_model_provider_info` | `thread_usage_tests.rs`, status tests | M | **Patterns only.** Map honk ledger states (settled, reserved, liability, breach) into a simple status view; do not reuse Codex quota UI. |
| 9 | Composer / textarea / history | `tui/src/bottom_pane/chat_composer.rs` (12,819), `chat_composer/` (16,383), `textarea.rs` (5,032), `chat_composer_history.rs` (1,607), `paste_burst.rs` (627) | ~35,000 | `codex_message_history`, `codex_protocol`, keymap, app events, popups, file search, protocol types | Many unit/snapshot tests | XL | **Do not extract.** Reimplement a minimal multiline composer (textarea + paste + history); borrow interaction patterns only. |
| 10 | History cells / transcript rendering | `tui/src/history_cell/` (8,201), `exec_cell/` (2,413) | 10,614 | `codex_protocol`, `codex_app_server_protocol`, app state, markdown renderer | 3,096-line `history_cell/tests.rs`; inline tests | L-XL | **Do not extract.** Reimplement thin cells over honk events. |
| 11 | Session navigation / resume picker | `tui/src/resume_picker.rs` (8,570), `resume_picker/` (813), `app/agents_overview*` | ~10,000 | `app_server_session`, `codex_config`, markdown renderer, thread list/history RPCs | Snapshot tests | XL | **Do not extract.** Implement simple thread list from honk store. |
| 12 | Keymap layer | `tui/src/keymap.rs` (4,977), `keymap_setup.rs` (2,181) | 7,158 | `codex_config::types::{KeybindingsSpec,TuiKeymap}` | Keymap tests | M-L | **Do not copy as-is.** A small keymap over `crossterm::event::KeyEvent` is enough. |

**Extraction caveats:** `markdown_render.rs` has 15 local imports (lines 45-66); `diff_render.rs` has 19 local imports (lines 35-99); the supporting modules (`style`, `color`, `terminal_palette`, `terminal_hyperlinks`, `render::line_utils`, `render::renderable`, `markdown_copy`, `markdown_text_merge`) add several thousand lines. The broad bundle previously considered (width/wrapping/truncation/formatting + highlight + reduced markdown + diff + custom terminal) would be about **12,000-18,000 physical LOC**, before trimming and tests; it is rejected as counterproductive for a 2-4K LOC TUI. The only in-budget trial is the 912-LOC text subset above. **[ESTIMATE]**

---

## 5. Comparative decision matrix (A-H)

| Option | Implementation effort | Dependency footprint | Resource consumption | Maintenance / upgrade | Portability | Security / authority | Interoperability | Reversibility | Verdict |
|---|---|---|---|---|---|---|---|---|---|
| **A. Unmodified Codex TUI + honk app-server** | Backend: 2-5K LOC (narrow subset) + WS/UDS; TUI: 0 LOC | TUI binary 114 MiB; 132 direct dependency entries (all targets; per-target closure unmeasured) | TUI process; no Codex daemon with `--remote`; Codex TUI config/auth/telemetry still loaded | Track Codex releases + protocol schema; TUI UI tied to Codex | macOS/Linux/Windows released; FreeBSD unverified (no CI/release) | Loads Codex auth/config; update/announcement/telemetry egress; title/recap hidden threads; local config writes | Codex TUI + Codex ecosystem only | Medium (can drop backend/TUI) | **NO-GO** |
| **B. Minimally patched Codex TUI** | Patch set + backend; 1-3K LOC patch? | Same + patch maintenance | Same | Rebase every Codex release; patches bit-rot | Same | Can remove some egress/title, still Codex runtime | Same | Low-medium | **NO-GO** |
| **C. Stripped-down fork** | 4-8 weeks+; remove Codex runtime/UI features | Fork of 393K LOC TUI | Fork binary | Permanent fork; merge conflicts | FreeBSD unverified; porting work required | Could remove Codex-specific behavior | Fork only | Low | **NO-GO** |
| **D. Selective extraction** | Micro-extraction ≤1K LOC; broad 12-18K bundle rejected | Micro-spike only: unicode-width/segmentation, textwrap, optional icu_properties, ratatui text types; no syntect/pulldown/diffy unless a later module is separately approved; no Codex runtime | Small external binary; no daemon | Track upstream modules manually; Apache notices | macOS/FreeBSD/Linux; FreeBSD unverified until built | No Codex config/auth/telemetry; pure rendering | Reusable renderer for honk TUI | High (own crate) | **CONDITIONAL GO (micro-spike only)** |
| **E. Independent native TUI informed by Codex** | 2-4K LOC minimal; 3-6 weeks | ratatui 0.30.2 + crossterm 0.29 (~20-40 transitive, estimate; target closure unmeasured) or raw termios/ANSI | Small binary, no daemon, event-driven | Own code; no upstream churn | macOS/FreeBSD/Linux (FreeBSD path unverified until built) | Full control; no extra egress/config | ACP/other adapters can share event model | High | **GO in principle; owner decision after Phase 2A** |
| **F. External Codex app-server compatibility adapter** | 2-5K LOC narrow subset; much more for full surface | WS/UDS server + schema types; optional Codex protocol crate adds many deps | Server process if separate; otherwise in-process | High: no protocol version; documented `thread/rollback` removal and deprecations; 200 methods/89 notifications | Rust on supported targets; FreeBSD unverified | Backend enforces; TUI still Codex | Codex TUI / VS Code extension (per official docs) + T3 Codex provider (with impersonation) | Medium | **NO-GO as product boundary** |
| **G. T3 Code / ACP (prior)** | T3 NO-GO; ACP adapter 1.2-1.8K LOC | ACP small; T3 resident Node/SQLite | T3 resident server if used | ACP stable; T3 churn | T3 no FreeBSD release/CI; ACP adapter native | T3 conflicts (previous report) | ACP broad | High for ACP | **Unchanged** |
| **H. CLI-only** | 0 | Existing 5 crates | Minimal | None | All | Best | CLI only | n/a | **GO now** |

---

## 6. What Ratatui and Crossterm already provide

- **Ratatui 0.30.2** (TUI uses features `scrolling-regions`, `unstable-backend-writer`, `unstable-rendered-line-info`, `unstable-widget-ref`; `tui/Cargo.toml:108-113`) provides `Terminal`, `Frame`, `Buffer`, `Rect`, `Layout`, `Line`, `Span`, `Style`, `Paragraph` and its wrapping, `List`, `Table`, `Scrollbar`, `Clear`, `StatefulWidget`, and the `CrosstermBackend`. It handles cell buffers, layout, widget rendering, and terminal diffing.
- **Crossterm 0.29.0** (Codex patches it to an OpenAI fork, `codex-rs/Cargo.toml:408,710`) provides raw mode, alternate screen, cursor control, terminal size, synchronized updates, bracketed paste, focus events, key/mouse events, and styled output (`tui/src/tui.rs:18-37`; `custom_terminal.rs:31-50`).
- **What Codex adds on top:** Markdown parsing/rendering and streaming (`markdown_render.rs`, `markdown_stream.rs`), syntax highlighting (`render/highlight.rs` with `syntect` + `two-face`), diff rendering (`diff_render.rs`), Unicode width/wrapping/truncation (`width.rs`, `wrapping.rs`, `line_truncation.rs`, `text_formatting.rs`), a custom terminal with owned scrollback/inline history (`custom_terminal.rs`, `insert_history.rs`), terminal hyperlinks/capability detection, a multiline composer with history/paste editing, keymaps, history cells, approvals, session navigation, and usage UI.
- **Implication:** an independent TUI should use upstream `ratatui` + `crossterm` (no OpenAI fork, no Codex config/runtime). It only needs to selectively borrow the higher-level rendering techniques (or code, with notices) that Ratatui does not provide.

---

## 7. Authority, accounting, persistence, and hidden costs (Codex-specific)

| Area | Finding | Evidence | Control |
|---|---|---|---|
| **Credentials/auth** | TUI loads Codex auth policy and `AuthConfig`; login state drives onboarding; `codex-login` is a direct dependency. Even `--remote` builds auth policy (`auth_config_for_cloud_loader`) and can construct the managed ChatGPT config loader. | `tui/src/lib.rs:65-69,1481-1516,2195-2217`; `startup_orchestration.rs:692-713`; `tui/Cargo.toml:57` | Use a dedicated empty `CODEX_HOME`; do not configure ChatGPT auth; backend must not read Codex auth. |
| **Config discovery/writes** | Reads `$CODEX_HOME/config.toml`; writes config via `ConfigEditsBuilder` for status line, backend selection, model defaults, recap, TUI mode. | `local_settings.rs:26-44`; `recap/mod.rs:185`; `app/backend_selection.rs:605`; `app/status_line_settings.rs:29`; `app/model_defaults.rs:146` | Dedicated `CODEX_HOME`; treat as disposable; keep out of workspace; `--strict-config` optional. |
| **Automatic inference** | Automatic thread title generation on first user message uses an ephemeral structured thread + turn; automatic recap default true (30 min, 3+ turns, terminal unfocused) uses the same path. | `app/user_turn_submission.rs:113-129`; `app/thread_title.rs:75-200`; `app/recap.rs:1-2,116-127`; `config/src/types.rs:1032-1035`; `temporary_structured_request.rs:49-164` | Backend must refuse/neutralize `ephemeral: true` / `thread_source: feature(...)` threads (then TUI falls back to local title); set `tui.auto_recap=false`. |
| **Telemetry/analytics** | TUI analytics defaults to enabled in its client setup (`default_analytics_enabled: true`); Statsig gate evaluation when feature/bundled key present; Statsig endpoints are `ab.chatgpt.com`. | `startup_orchestration.rs:906`; `lib.rs:2193-2217`; `tui/src/analytics.rs:62-67`; `statsig/src/evaluations.rs:178-180` | Codex config `analytics.enabled=false`; ensure no Codex auth; environment isolation. |
| **Update/announcement egress** | Startup update check (GitHub/Homebrew/npm) if cache older than 20h; announcement tip prewarm from `raw.githubusercontent.com`; in-binary update prompt. | `updates.rs:26-50,61-62`; `lib.rs:1308,1329`; `tooltips.rs:17,188-198` | `check_for_update_on_startup=false`; source-build version detection; but announcement prewarm has no visible config gate and needs patch or network containment. |
| **Approvals** | TUI displays server approval requests and returns accept/decline/cancel; server decides when to ask. `--dangerously-bypass-approvals-and-sandbox` and `auto_review` flags exist. | `app/app_server_requests.rs:1-80`; `utils/cli/src/shared_options.rs:47-63` | honk backend must ignore TUI-provided approval/sandbox and enforce its own policy; never let client answer as authority. |
| **Shell commands** | `!` user shell commands are sent to backend as `thread/shellCommand`, not executed locally. | `app/thread_routing.rs:1102-1114`; `app_server_session.rs:2800-2815` | honk backend routes through its own policy/confinement or denies. |
| **MCP initialization** | Embedded/LocalDaemon TUI starts a local dynamic-tools MCP server and passes `mcp_servers.codex_tui`; temporary threads read MCP config and disable servers. | `app/startup.rs:806-820`; `app_server_session.rs:346-350`; `temporary_structured_request.rs:104-110` | Use `--remote` to avoid local MCP server; backend ignores MCP config; do not start MCP. |
| **Daemon/processes** | Default Unix/Windows launch auto-starts a shared background app-server daemon; `--no-daemon` or `--remote` avoids it. | `daemon_startup.rs:1-4`; `startup_orchestration.rs:736-818`; `tui/src/cli.rs:92-95` | `--remote`; no daemon. |
| **Persistence** | TUI writes local settings/logs/update cache under `CODEX_HOME`; in remote mode conversation state and thread store are whatever the backend provides. Local config writes persist. | `local_settings.rs:37-44`; `updates.rs:26-50`; `recap/mod.rs:185` | Dedicated disposable `CODEX_HOME`; backend is authoritative for threads/ledger; never accept frontend state as authority. |
| **Accounting** | TUI displays `ThreadUsage` native/estimated USD micros and plan rate limits; no reservations/liability/breach. | `status/thread_usage.rs:36-42`; `v2/thread_usage.rs:11-34`; `status/rate_limits.rs:1-24` | Map honk ledger to `ThreadUsage`; show reserved/liability/breach in own UI, not Codex plan UI. |
| **Recovery** | TUI requests `thread/resume` and history paging; it can show a revert/fork UI. Rollback semantics are backend-defined. | `app_server_session.rs:1370-1383,2245-2320`; `tui/src/resume_picker.rs:1-30` | Honk backend implements resume as read-only replay; fork as new thread; never rollback ledger/external effects. |
| **Confinement** | App-server protocol is not a sandbox; TUI and backend run as the same OS user by default. Remote WebSocket has optional bearer auth; official docs call WebSocket transport experimental/unsupported and warn non-loopback listeners allow unauthenticated connections by default during rollout. | Official `codex app-server` doc; `remote.rs:755-785`; `uds/src/lib.rs:114-147` | Loopback/UDS only; bearer token if remote; honk's own confinement is the only enforcement. |

**Is the frontend disposable and subordinate?** With a dedicated `CODEX_HOME`, `--remote` to a honk backend, Codex analytics/update disabled, and a backend that refuses ephemeral title/recap threads, the TUI's *conversation state* is disposable and honk remains authoritative for execution, accounting, and thread persistence. But the TUI binary still carries Codex config/auth/telemetry/update code and writes local config; it is not a clean, minimal frontend. The clean path is an independent native TUI (option E).

---

## 8. Portability and licensing

### 8.1 Licensing and attribution

- Codex is **Apache-2.0** (`codex-rs/Cargo.toml:190`; `LICENSE:1-3`).
- `NOTICE` contains: "OpenAI Codex, Copyright 2025 OpenAI" and a Ratatui MIT notice (`NOTICE:1-6`).
- `tui/src/custom_terminal.rs:1-8` is explicitly derived from `ratatui::Terminal` with the MIT header. Copying it requires retaining the MIT notice.
- Apache-2.0 obligations for copied code: include a copy of the license, retain NOTICE and attribution, mark modified files, and do not use OpenAI trademarks to imply endorsement (Apache-2.0 §6). **[DOC/standard license terms]**
- **honk-core currently tracks no LICENSE or NOTICE files** (`git ls-files` check). Adding Apache-2.0-derived code to the core repository would require adding legal files or isolating the code in an external crate with its own LICENSE/NOTICE. Recommended: external `honk-tui`/`honk-render` crate, if extraction is approved.

### 8.2 macOS arm64 and FreeBSD amd64

- **macOS arm64:** supported release target (`codex-aarch64-apple-darwin.tar.gz`, 114.4 MiB). TUI macOS-specific deps: `cpal`, `core-foundation`, `objc2`, `objc2-app-kit`, `objc2-foundation` (`tui/Cargo.toml:158-169`).
- **FreeBSD amd64:** **not a released or CI-tested target; FreeBSD support is unverified.** Release matrix contains only aarch64/x86_64 Apple Darwin, x86_64/aarch64 Linux musl, and Windows (`.github/workflows/rust-release.yml:94-120`; `.github/workflows/rust-release-windows.yml:40-42`). No `freebsd` string appears in `.github/`. README lists macOS, Linux, Windows (`README.md:16-64`). This establishes absence of official support, not impossibility of a port.
- Some crates contain FreeBSD cfg branches (`rmcp-client/Cargo.toml:107`, `keyring-store/Cargo.toml:25`, `network-proxy/src/native_certs.rs:166`, `process-hardening/src/lib.rs:19-37`, `tui/src/ide_context/ipc.rs:349,595,619`), but these are not evidence of a supported build. `codex-sandboxing` implements only Linux, macOS, and Windows backends (`sandboxing/src/lib.rs:1-105`); the TUI has unconditional `codex-windows-sandbox` and `codex-sandboxing` dependencies (`tui/Cargo.toml:70,154`). `arboard` is included on all non-Android targets (`tui/Cargo.toml:198-199`), and `syntect` uses `regex-onig` (`tui/Cargo.toml:142-143`), which builds the C `onig` library.
- **Conclusion:** do not infer FreeBSD compatibility from macOS/Linux, and do not infer impossibility either. A FreeBSD build of the Codex TUI or an extracted bundle is an unverified porting project; only an authorized compile and test on FreeBSD can decide it. For an independent TUI using `ratatui` + `crossterm`, the path is much smaller (no Codex sandbox/state/auth/platform crates), but `syntect`/onig and `arboard` still need validation if used.

### 8.3 Maintenance and supply chain

- Protocol evolution is documented in `app-server/README.md`: `thread/rollback` was removed and now takes the unknown-method rejection path (`:927-933`); `experimentalApi` does not identify a compatible GUI version (`:555`); older servers omit fields and clients must tolerate it (`:59,218,583,637,662,892,901,1050,1207,1223`); deprecated personality fields remain accepted (`:873-880`). Latest release `rust-v0.179.0` (2026-12-17). This is direct evidence of skew and removal, not an inference from repository popularity.
- Workspace patches four dependencies to OpenAI forks (`codex-rs/Cargo.toml:708-714`), including `crossterm` and the WebSocket stack. A downstream fork must track those forks or port.
- `codex-rs/deny.toml` has license allowlists and dated RUSTSEC exceptions with removal conditions (e.g., `starlark`, `serde_yaml`, `paste`, `bincode` via `syntect`). This is good upstream governance but shows the transitive surface is large and advisory-sensitive.
- Rust 1.99.1 / edition 2024 vs honk-core edition 2021 / Rust 1.98.1 on FreeBSD: extraction should target honk's toolchain or require an explicit toolchain bump.

---

## 9. Engineering opportunities

1. **Own TUI, Codex-informed:** build `honk-tui` as a small external Rust binary using upstream `ratatui` 0.30.2 + `crossterm` 0.29 (or raw termios/ANSI), consuming whatever small event interface is separately agreed after Phase 2A. This is not a Phase 2A requirement. Target 2,000-4,000 LOC for a minimal but good terminal surface: streaming text, tool cards, diff view, approval view, cost/status line, thread list, cancel. This is the "make our own rice" path.
2. **Selective renderer extraction:** only if the micro-spike shows a clear win, vendor/adapt the 912-LOC text subset (rank 1, excluding `wrapping.rs`) into a separate `honk-render` crate with Apache-2.0 NOTICE. Highlighting, markdown, diff, and terminal layers exceed the spike budget and are not first candidates. Keep the core 5-crate allowlist untouched.
3. **Deterministic event translation (post-Phase-2A, if a frontend is separately authorized):** define one small honk event model (thread, turn, item, tool call, usage, approval, cancellation) and implement both the TUI and a future ACP adapter as pure translators. Do not add this to Phase 2A. Test with recorded/synthetic event fixtures, not a live frontend.
4. **Offline synthetic event replay:** record fixture traces for streaming Markdown, tool calls, diffs, approvals, cancellation, and rapid resizes; replay into the TUI headlessly (ratatui `TestBackend`) for snapshot tests. This avoids a live backend and paid inference.
5. **Demand-driven initialization:** TUI starts with a prompt and an event subscription; no daemon, no model list fetch, no account/config discovery unless the user opens settings. The backend starts only on submit.
6. **Disposable frontend state:** TUI holds only view state and preferences; thread/turn/item data comes from the backend's thread store and whatever event output is authorized. Restart/reconnect is a replay, not a second store.
7. **Separately compiled UI binary:** TUI and ACP adapter remain external binaries; `honk-core` stays 4,157 LOC / 5 crates.
8. **Avoid Codex app-server:** do not recreate its 200-method schema. If a second-party client is desired, ACP is the smaller, stable, multi-client boundary.

---

## 10. Phase sequencing, experiment, and kill criteria

### 10.1 Revised sequencing

1. **Now:** CLI-only (H). No frontend, no Codex/T3 installation.
2. **Phase 2A:** keep the milestone as defined (confined read-only single-tool round trip). Frontend research imposes no new requirements; do not add a versioned event protocol or thread replay. Record only observational notes about what the existing output does and does not expose; no scope change.
3. **After Phase 2A closes:** if the owner wants a frontend, evaluate the existing CLI/event surface against that frontend's minimum needs. If gaps exist (e.g., stable IDs, streaming, replay), propose them as a separate bounded, owner-authorized change with its own admission gate; do not retroactively fold them into Phase 2A. Then build the minimal native TUI (E).
4. **Optional, after TUI:** external ACP v1 adapter over whatever event interface is separately agreed (previous report's recommendation; unchanged). Validate with recorded ACP frames.
5. **Only if explicitly required:** run the Codex TUI/app-server experiment (§10.2) and decide. Do not maintain Codex app-server compatibility unless a client is actually used and the experiment passes.

### 10.2 Smallest falsifiable experiments

**E1 (optional; only if extraction is still considered): micro-extraction budget check (D vs E), offline, no Codex TUI install. Expected outcome: from-scratch wins; the spike exists to falsify that.**

- Scope cap: at most ~1,000 production LOC total, but start with a **single module under ~250 LOC**: `line_truncation.rs` (177) or `width.rs` (207). Only if that clearly beats from-scratch, consider `text_formatting.rs` (528); do not start with the full 912-LOC subset. Do not include `wrapping.rs` (2,199), `render/highlight.rs` (1,737), `markdown_render.rs`, `diff_render.rs`, `custom_terminal.rs`, or `insert_history.rs`; each exceeds the budget and is rejected for the first spike.
- Build a tiny fixture CLI (wide/CJK/emoji widths, truncation, formatting) and compare the extracted text stack against a from-scratch ~200-400 LOC implementation for the same cases; run on macOS arm64 and FreeBSD amd64 only under explicit build authorization.
- **Success criteria:** extraction totals ≤1,000 production LOC; no Codex runtime/protocol/config crate; no heavy dependency such as `icu_properties` unless explicitly accepted; output matches the agreed fixtures; tests at least as strong as the from-scratch version; Apache/NOTICE/Ratatui notices present; no new runtime daemon or egress.
- **Kill criteria:** any Codex runtime/protocol/config crate required; extraction exceeds 1,000 LOC; `wrapping.rs` or `icu_properties` is needed; FreeBSD build fails without unacceptable component replacement; the extracted code does not beat the from-scratch implementation on LOC/tests; license isolation is not acceptable to the owner.
- **Measurement:** LOC, direct dependencies (normalized for the target), compile time, fixture output parity, dependency licenses. Use existing benchmark discipline; do not infer energy from latency; process-scoped measurements only; no paid inference.

**E2 (optional, only if owner wants to test Codex TUI): protocol probe with unmodified Codex TUI.**

- Install pinned `codex` `rust-v0.179.0` in an isolated scratch `CODEX_HOME` with `check_for_update_on_startup=false`, `analytics.enabled=false`, `tui.auto_recap=false`, `tui.alternate_screen=false`; run a minimal mock app-server over `ws://127.0.0.1` that implements only §3.5.
- Drive `codex --remote ws://127.0.0.1:PORT` in a PTY; record every JSON-RPC frame; test one prompt with streaming text, a tool call, an approval, a cancel, a resume, and a new thread.
- **Measure:** minimum method set actually called, failed/missing methods, process RSS/CPU/wakeups (process-scoped), startup latency, disk writes under `CODEX_HOME`, egress attempts (update/announcement/Statsig/analytics), number of ephemeral title/recap threads, and whether TUI can complete a turn without Codex account/config.
- **Kill criteria (any one):** TUI cannot reach a prompt without `account/read`, `model/list`, `configRequirements/read`, and non-empty model list; requires more than 25 client methods or more than 15 notifications for a basic turn; cannot disable update/announcement/telemetry/title/recap via config or backend refusal; any non-allowlisted idle egress; any hidden title/recap spend that cannot be refused; any need to patch or fork the TUI for a basic turn; RSS/CPU exceeds agreed thresholds; or FreeBSD support is required.

### 10.3 Overall kill criteria for Codex-specific adoption

- Any requirement that honk load Codex credentials/config or run Codex security/sandbox code on the default path.
- Any need to maintain a Codex app-server compatibility layer for more than one client without a versioned contract.
- Any requirement to fork Codex TUI or carry its dependency set (132 direct entries across all targets; per-target closure unmeasured).
- Any requirement to expand Phase 2A scope for frontend convenience.
- Any hidden inference (titles, recaps, prompts) that cannot be refused by the backend or disabled by config.
- Any FreeBSD requirement without a verified build and test pass.
- Any license/notice obligation the owner does not accept.

---

## 11. Estimates, assumptions, and limitations

- **Unmeasured:** Codex TUI build/runtime RSS, CPU, startup latency, idle wakeups, egress attempts, and disk writes; exact per-target dependency closure; FreeBSD build feasibility; extraction compile time; actual app-server method count used by TUI; T3 Codex provider compatibility with a honk backend.
- **Measured/source-verified:** file counts/LOC; direct dependency entries (132 across all target sections, not target-normalized); workspace-level internal crate parse (157) as an upper bound, not a target closure; protocol surface counts (200/8/89); TUI references (111/90/17); release asset sizes; license/toolchain data; specific startup/egress/title/recap code paths.
- **Estimates:** micro-extraction 0.9-1.0K LOC (broad 12-18K bundle rejected), app-server subset LOC (2-5K), TUI implementation 2-4K LOC, effort days/weeks. FreeBSD support is unverified, not proven impossible. All labeled **[ESTIMATE]**; no claim of measured performance.
- **Preserved measurement limitations:** no sudo/`powermetrics`; process-scoped `ri_energy_nj` only; short windows do not extrapolate to sustained energy; no cross-hardware ranking; `SIGKILL` recovery distinct from power-loss durability; previous T3 report's measurement caveats remain.
- **Assumption:** honk-core remains the execution/accounting/session authority; the frontend never owns spend or policy. Any design that violates this is rejected regardless of UI quality.
- **Assumption:** the owner's "make our own rice first" disposition remains in force; this supplement treats Codex TUI adoption as an optional external client question, not a core direction.

---

## 12. Primary-source citations

### openai/codex @ `bbbd405283202f44a80ebe5efae8f9d0ba8881c6`
- `codex-rs/rust-toolchain.toml:2` (Rust 1.99.1); `codex-rs/Cargo.toml:189-190` (edition 2024, Apache-2.0), `:408-488` (crate versions), `:708-714` (OpenAI fork patches).
- `codex-rs/tui/Cargo.toml:24-92` (132 all-target direct dependency entries, 60 codex-*), `:108-113` (ratatui features), `:142-143` (syntect/two-face), `:158-199` (platform deps).
- `codex-rs/tui/src/main.rs:38-44` (standalone TUI has no remote endpoint); `codex-rs/cli/src/main.rs:1024-1032` (`--remote`, `--remote-auth-token-env`).
- `codex-rs/tui/src/lib.rs:7-80` (Codex config/login imports), `:318-356` (embedded app server start), `:359-376` (AppServerTarget), `:1190-1210` (run_main), `:1264-1330` (run_ratatui_app, announcement prewarm, update prompt), `:2193-2217` (Statsig/analytics), `:2522` (App::run).
- `codex-rs/tui/src/startup_orchestration.rs:152-160` (CODEX_HOME), `:246` (implicit connection), `:692-713` (auth/managed config), `:736-818` (auto daemon), `:906` (analytics default true).
- `codex-rs/tui/src/app/startup.rs:417` (App::run), `:806-820` (dynamic tool MCP server).
- `codex-rs/tui/src/app_server_session.rs:290,302,331-388` (fallbacks), `:710-725` (platform), `:1037-1050` (server version/home), `:1108-1290` (bootstrap), `:1305-1312` (account/read), `:1370-1383,1421-1590` (thread start), `:2245-2320` (thread resume/read), `:2800-2815` (thread/shellCommand).
- `codex-rs/tui/src/app/app_server_requests.rs:1-80` (approval and question request handling).
- `codex-rs/tui/src/app/thread_title.rs:75-200` (automatic title); `tui/src/app/user_turn_submission.rs:113-129` (title trigger); `tui/src/app/recap.rs:1-2,116-127,172-240` (automatic recap); `config/src/types.rs:1032-1035` (auto_recap default true); `tui/src/temporary_structured_request.rs:49-164` (ephemeral structured threads).
- `codex-rs/tui/src/app/thread_routing.rs:1102-1114` (`!` shell via backend); `tui/src/local_settings.rs:26-44` (local settings/log root); `tui/src/recap/mod.rs:185`, `app/backend_selection.rs:605`, `app/status_line_settings.rs:29`, `app/model_defaults.rs:146` (ConfigEditsBuilder writes).
- `codex-rs/tui/src/updates.rs:26-50,61-62` (update check/fetch); `tui/src/tooltips.rs:17,188-198` (announcement fetch); `tui/src/analytics.rs:62-67` (Statsig gate).
- `codex-rs/tui/src/collaboration_modes.rs:70-100` (optional discovery); `tui/src/cli.rs:92-95` (`--no-daemon`); `utils/cli/src/shared_options.rs:47-63` (`--approve-for-me`, `--dangerously-bypass-approvals-and-sandbox`).
- `codex-rs/app-server/src/main.rs:46-53` (transports); `codex-rs/app-server-remote-client/src/remote.rs:72-125,191-270,755-785,880-1030` (endpoints, auth, init).
- `codex-rs/app-server-protocol/src/protocol/common.rs:551-2018` (200 client methods), `:2019-2166` (8 server requests), `:2167+` (89 notifications); `codex-rs/app-server-protocol/src/protocol/v1.rs:29-88` (initialize); `v2/model.rs:163-227`; `v2/thread.rs:66-126,208-245,2352-2424`; `v2/thread_usage.rs:11-34`.
- `codex-rs/app-server-client/src/lib.rs:126-200` (in-process start args/capabilities); `codex-rs/app-server/Cargo.toml` (app-server depends on the Codex runtime).
- `codex-rs/utils/path-uri/src/platform.rs:17-23` (platform mapping); `codex-rs/uds/src/lib.rs:21-25,114-147` (0700 socket dir); `codex-rs/sandboxing/src/lib.rs:1-105` (platform sandboxes).
- `codex-rs/tui/src/width.rs` (207), `wrapping.rs` (2,199), `line_truncation.rs` (177), `text_formatting.rs` (528); `render/highlight.rs` (1,737), `render/highlight_streaming.rs` (119), `render/model_themes.rs` (28); `markdown_render.rs` (3,632; imports at 45-66), `markdown_render/` (2,920), `markdown_stream.rs` (905); `diff_render.rs` (2,585; imports at 35-99); `custom_terminal.rs` (1,820; Ratatui MIT header at 1-8), `insert_history.rs` (1,831), `tui/scrollback.rs` (88); `bottom_pane/chat_composer.rs` (12,819), `chat_composer/` (16,383), `textarea.rs` (5,032); `history_cell/` (8,201), `exec_cell/` (2,413); `resume_picker.rs` (8,570); `keymap.rs` (4,977), `keymap_setup.rs` (2,181).
- `NOTICE:1-6`; `LICENSE:1-3`; `README.md:16-64` (platforms); `.github/workflows/rust-release.yml:94-120` and `.github/workflows/rust-release-windows.yml:40-42` (release targets); `codex-rs/deny.toml:131-200` (license/advisory policy).

### Official documentation
- `https://learn.chatgpt.com/docs/app-server` (Codex App Server: transports, `--listen`, `--remote`, WebSocket auth, experimental/unsupported status, protocol overview).
- `https://learn.chatgpt.com/docs/developer-commands?surface=cli` (`--remote`, `--no-daemon`, `--strict-config`, global flags, command list).

### Prior honk-core evidence
- `reviews/2026-12-21-t3code-acp-evaluation.md` (T3 Code / ACP verdicts and matrix).
- `HANDOFF.md:28-33,56-60` (core LOC, deps, FreeBSD rustc/cargo 1.98.1); `ADR/0005:40-64` (external-first, dependency allowlist, <10K LOC); `ADR/0007:45-71,127-131` (storage/recovery/read hygiene, restored-thread lineage); `src/main.rs:129-163` (`inspect` counts only); `PRD.md:24-36,68,85` (invariants, TUI first, Electron non-goal).
