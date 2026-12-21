# honk-core Product Requirements Document (PRD)

**Status:** Accepted product & architecture baseline (2026-12-19; updated with 2026-12-20 owner amendments). Live implementation status and stop gates live in `HANDOFF.md`.
**Reconciled with:** `INVARIANTS.md` (`I-1`–`I-18`), `ADR-0001` through `ADR-0007` (all accepted), `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`.

---

## 1. Product Purpose, Users & Distribution

- **Intended users, product vision & incremental adoption:** Building an **independent native Honk Industries agent harness (`honk-core`)** for our actual hardware and workflows (macOS 27.3 Apple Silicon `arm64`, FreeBSD 15.2 `amd64`, modern Linux) is an **explicit owner product requirement**, not a hypothesis contingent on Hermes performing poorly. Development proceeds **incrementally** rather than via permanent dependence on Hermes: the Phase 0 minimal inference utility is an experimental foundation, not the intended final product. Required product capabilities include bounded multi-tool execution, declarative specialists, durable conversations, inspectable context, explicit accounting, native macOS/FreeBSD/Linux integration, first-class CLI/TUI, and optional richer clients. Implementation mechanisms (language, storage backend, persistent daemon necessity, optimizations) remain **conditional on empirical evidence** (`ADR-0001`, `ADR-0002`, `ADR-0006`, `ADR-0007`). This repository is public under Apache-2.0, with **zero external support or backwards-compatibility commitments**.
- **Optimization north star (experimental systems research):** Optimize for **correctly completed work** across three **independently reported metrics: dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)** rather than isolated token counts, raw throughput, or memory footprint. **Correctness is a hard constraint, never a weighted variable traded off for lower cost, energy, or latency**, and cost/energy/time must **never be collapsed into an arbitrary composite efficiency score** (preserving explicit tradeoffs such as local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O. Measure end-to-end outcomes (including auxiliary inference, cache behavior, retries, delegation overhead, and recovery costs), distinguish measured improvements from theoretical savings, and prefer native OS primitives, deterministic execution, and **race-to-idle** where empirical evidence supports them (`ADR-0006`, `BENCHMARK.md`).
- **Core vs Product separation:** Keep the **`honk-core` kernel** minimal (`<10K` handwritten LOC across Layers 1-3; `<2K` LOC for `honk-node`, `I-17`) without artificially restricting the **broader Honk product** (external thin TUI, evaluated native/web clients, external deterministic utilities, isolated integrations, static DAG runners, harness adapters).
- **Primary product workloads:**
  - *Owned by `honk-core` + Honk product:* software engineering, audits, research, benchmarks, domain specialists (`rea`, diagnostics, Darwin, Wii, FlyWire, GEPA/Oracle), and cross-host fleet administration.
  - *Kept as external deterministic utilities:* host monitoring, wake-on-LAN, scheduling (`launchd`/cron/`systemd`).
  - *Kept as isolated integration:* personal communications / PIM (Fastmail `@comms`).

---

## 2. Binding Invariants

See [`INVARIANTS.md`](INVARIANTS.md) (`I-1`–`I-18`).

---

## 3. Measurable Targets (Unmeasured Until Phase 0-1 Baselines)

All concrete regression thresholds are derived strictly from measured baselines (`ADR-0005`), never guessed. Historical findings from `hermes-native`, Lando2, and Hermes Zero serve only as reference context:

- **Core size targets (`I-17`):** `<10,000` handwritten LOC for Layers 1-3 (`1,000` LOC/file review threshold), `<2,000` LOC for `honk-node` (no metric gaming).
- **Blank baseline targets (`I-1`, `I-3`, `I-6`, Phase 0-1):** `0 B` mandatory system prompt, `0` hidden aux calls, `0.00%` billing drift vs proxy ground truth, beating **Hermes Zero** (`H0-Py` / `H0-CLI`) on startup latency, peak RSS, CPU ms, and disk writes.
- **Native portability targets (Phase 1+):** Verified native builds and smoke execution on macOS 27.3 (`arm64`), FreeBSD 15.2 (`amd64`), and modern Linux from Phase 1 onward (portable builds preserved alongside any isolated hardware-specialized experiments).
- **Client idle/energy reference ceilings (`I-18`, to be re-baselined empirically from `hermes-native`):** Connected visible idle `<=0.2%` of 1 core and `<=8` interrupt wakeups/s (resolving `hermes-native`'s `9.24/s` regression); hidden/windowless idle `<=0.05%` core and `<=1` wakeup/s with independent App Nap verification (respect OS sleep and allow only explicit, expiring, task-owned sleep assertions); reject consistent regressions `>10%` across `>=5` randomized paired trials after warmup.
- **Energy accounting discipline:** Always separate attributed task energy (`ri_energy_nj`), package energy (RAPL/`powermetrics` with explicit coverage %), whole-system power, and measured battery endurance; never substitute short turbo bursts for sustained thermal measurements.

---

## 4. Essential Capabilities (Kernel vs Broader Product)

### A. Inside `honk-core` Kernel (`honk` + `honk-node`)
- **Wire & inference (Layer 1):** Single-call pure wire client (`I-1`, `I-5`, `I-6`), provider-neutral remote APIs + local OpenAI-compatible HTTP loopback (`MLX`/`llama.cpp` servers, zero embedded ML libraries), offline operation, pass-through multimodal inputs, explicit model switching, inspectable effective config / sanitized requests / routing / cache status / provider-reported billing (`I-2`).
- **Deterministic loop & control (Layer 2):** Bounded autonomous loop with `cancel`, cooperative `pause`/`resume` (checkpoint + clean exit), ordered `steer`/`queue` at safe boundaries (acknowledged, ordered, and logged in sequence; every terminal path settles open tool calls, subagents, approvals, and leases), opt-in planner-only parallel delegation (`I-7`, `I-14`, independent per-child accounting), explicit manual compaction + opt-in threshold policy at safe boundaries (separating authoritative history from active context and preserving explicit context dependencies; branching, checkpointing, replay, fresh-context continuation; local rewind reverts only local controlled state, never external effects, `I-8`, `I-9`; prioritizing fewer inference calls before fewer cached tokens).
- **Policy, tools, context & execution boundary (Layer 3):**
  - Declarative `allow | ask | deny` capability profiles + non-overridable `hard_deny`, canonical approval event protocol (`I-3`, `I-4`, `I-13`).
  - 4 core primitives (`read`, `write`, `edit`, `exec`), native structured tool contract, external executables, deterministic hooks (`PreToolUse`/`PostToolUse`/`PreCompact`), lazy per-run MCP client.
  - Explicit bounded context includes (separating project knowledge, preferences, specialist instructions, conversation history; explicit `SKILL.md` path loading with zero auto-discovery; personal info isolated by default).
  - Clean `ExecutionBackend` contract (Phase 2) supporting native OS sandboxes (`Seatbelt`, `Capsicum`, `Landlock`+`bwrap`) with published per-backend capability matrices (`I-4`, `I-13`) and orthogonal execution postures (read-only research, Git worktrees via explicit `rw:<dir>`, isolated computation, artifact-only output promotion with explicit mounts, credential isolation, network policy, resource limits, and deterministic teardown).
- **Protocol & thin host node (Layer 4):**
  - Scriptable CLI + versioned JSON-RPC / HTTP+SSE replayable event protocol (`Last-Event-ID`).
  - Conditional thin `honk-node` sibling binary (Phase 3, built only if Exp C justifies it; zero direct/transitive LLM wire crates and zero ambient provider creds, `ADR-0005`, `ADR-0006`): durable inbox/outbox, coordinator-enforced stateful resource leases (requiring brokered/isolated access paths), disconnect-safe long-running jobs, live log streaming, reattachment, explicit cancellation, and checksum-verified artifact retrieval (`I-16`).

### B. External to Kernel (Broader Honk Product)
- **Interactive surfaces:** Thin, keyboard-driven, information-dense **TUI** built first alongside CLI (separate binary/repo consuming `honk-core`'s event protocol: streaming, uninterrupted input, collapsible execution trees, specialist views, persistent context/cost visibility; appearance specified by the golden transcripts in `honk-tui-golden/`). Afterward, evaluate reusing `~/Code/hermes-native` vs a The-Lounge-style self-hosted web client (never building both in parallel).
- **External deterministic ops & memory utilities:** Host monitoring, WoL, scheduling (`launchd`/cron), Git worktree wrappers, external indexing/retrieval (`rg`, Tree-sitter RepoMap, wiki search), reviewable Markdown memory proposal/recall/forgetting helpers (`~/wiki`).
- **Thin adapters & DAG runner:** Client-side static DAG runner; External Harness Adapters wrapping stock Hermes (`@comms`, legacy workflows), Codex, or Pi, using **only documented public interfaces** (CLI flags, exit codes, or published protocols such as ACP), never another tool's database, cache files, or internal log formats; if no public interface exists for what is needed, do not build the adapter.

---

## 5. Optional Integrations (`I-2` Zero Tax When Disabled)

- **Optional Apple Container execution backend (`ADR-0006`, `I-4`, `I-13`, `I-16`):** Execution boundary defined in Phase 2; implementation deferred until empirically justified. When built, must enforce digest-pinned image + preflight existence check, `--cap-drop ALL`, `--network none` by default (recognizing that vmnet `default`/`nat`/`--internal` reach host Tailscale), `(st_dev, st_ino)` host root blocklist, normalized guest mount targets, durable pre-start record, post-teardown `O_NOFOLLOW` checksum-verified artifact promotion, deterministic container teardown, and zero implicit startup.
- **Isolated compiler & hardware optimization experiments:** Permitted independently of demonstrated production benefit (e.g., LTO, PGO, `-mcpu=apple-m5`, native OS APIs), provided they are isolated, measurable, and reversible; require empirical justification before adoption as defaults without regressing correctness, security, or portable targets.
- **Opt-in prompt-cache markers:** Strictly opt-in where benchmarks prove net cost reduction (`I-3`, `I-18`).
- **The-Lounge-style self-hosted web client OR adapted `hermes-native` macOS client** (post-TUI evaluation).

---

## 6. Deferred Ambitions & Explicit Non-Goals

- **Explicit non-goals:** Electron desktop apps, multi-platform chat bridges (Telegram/Discord/Slack/iMessage), plugin SDKs, built-in package managers, automatic skill/plugin discovery, mandatory containers, autonomous background memory mutation, or resident between-turn agent processes.
- **Deferred until Phase 3+:** `honk-node` distributed execution, Apple Container backend implementation, `hermes-native` vs The-Lounge web client evaluation, and any optional public source release (always with zero external compat commitment).

---

## 7. Failure Conditions (Product Rejection Criteria)

`honk-core` fails its mission if any of the following occur:
any violation of [`INVARIANTS.md`](INVARIANTS.md) (`I-1`–`I-18`); sluggishness; unexplained battery drain or wakeup regressions; uncontrolled context growth; excessive orchestration; configuration drift; intrusive automation; approval fatigue; or irreversible state changes without explicit approval.
