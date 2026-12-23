# Skein Product Requirements Document (PRD)

**Status:** Accepted product & architecture baseline (2026-12-19; updated with 2026-12-20 owner amendments and `ADR-0008`, 2026-12-23). Live implementation status and stop gates live in `HANDOFF.md`.
**Reconciled with:** `INVARIANTS.md` (`I-1`–`I-19`), `ADR-0001` through `ADR-0008`, `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`.

---

## 1. Product Purpose, Users & Distribution

- **Intended users, product vision & incremental adoption:** Building an **independent native Honk Industries agent harness (`skein`)** for our actual hardware and workflows (macOS 27.3 Apple Silicon `arm64`, FreeBSD 15.2 `amd64`, modern Linux) is an **explicit owner product requirement**, not a hypothesis contingent on Hermes performing poorly. Development proceeds **incrementally** rather than via permanent dependence on Hermes: the Phase 0 minimal inference utility is an experimental foundation, not the intended final product. Required product capabilities include bounded multi-tool execution, declarative specialists, durable conversations, inspectable context, explicit accounting, native macOS/FreeBSD/Linux integration, first-class CLI/TUI, and optional richer clients. Implementation mechanisms (language, storage backend, persistent daemon necessity, optimizations) remain **conditional on empirical evidence** (`ADR-0001`, `ADR-0002`, `ADR-0006`, `ADR-0007`). This repository is public under Apache-2.0, with **zero external support or backwards-compatibility commitments**.
- **Optimization north star (experimental systems research):** Optimize for **correctly completed work** across three **independently reported metrics: dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)** rather than isolated token counts, raw throughput, or memory footprint. **Correctness is a hard constraint, never a weighted variable traded off for lower cost, energy, or latency**, and cost/energy/time must **never be collapsed into an arbitrary composite efficiency score** (preserving explicit tradeoffs such as local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O. Measure end-to-end outcomes (including auxiliary inference, cache behavior, retries, delegation overhead, and recovery costs), distinguish measured improvements from theoretical savings, and prefer native OS primitives, deterministic execution, and **race-to-idle** where empirical evidence supports them (`ADR-0006`, `BENCHMARK.md`).
- **Core vs Product separation:** Keep the **`skein` kernel** minimal (`<10K` handwritten LOC; `<2K` LOC for `skein-node` if built, `I-17`) without artificially restricting the **broader Skein product** (a separate terminal front end, evaluated native/web clients, external deterministic utilities, isolated integrations, static DAG runners, harness adapters).
- **Primary product workloads:**
  - *Owned by the core and the broader Skein product:* software engineering, audits, research, benchmarks, domain specialists (`rea`, diagnostics, Darwin, Wii, FlyWire, GEPA/Oracle), and cross-host fleet administration.
  - *Kept as external deterministic utilities:* host monitoring, wake-on-LAN, scheduling (`launchd`/cron/`systemd`).
  - *Kept as isolated integration:* personal communications / PIM (Fastmail `@comms`).

---

## 2. Binding Invariants

See [`INVARIANTS.md`](INVARIANTS.md) (`I-1`–`I-19`).

---

## 3. Measurable Targets (Unmeasured Until Phase 0-1 Baselines)

All concrete regression thresholds are derived strictly from measured baselines (`ADR-0005`), never guessed. Historical findings from `hermes-native`, Lando2, and Hermes Zero serve only as reference context:

- **Core size targets (`I-17`):** `<10,000` handwritten core LOC (`1,000` LOC/file review threshold), `<2,000` LOC for `skein-node` (no metric gaming).
- **Blank baseline targets (`I-1`, `I-3`, `I-6`, Phase 0-1):** `0 B` mandatory system prompt, `0` hidden aux calls, `0.00%` billing drift vs proxy ground truth, beating **Hermes Zero** (`H0-Py` / `H0-CLI`) on startup latency, peak RSS, CPU ms, and disk writes.
- **Native portability targets (Phase 1+):** Verified native builds and smoke execution on macOS 27.3 (`arm64`), FreeBSD 15.2 (`amd64`), and modern Linux from Phase 1 onward (portable builds preserved alongside any isolated hardware-specialized experiments).
- **Client idle/energy reference ceilings (`I-18`, to be re-baselined empirically from `hermes-native`):** Connected visible idle `<=0.2%` of 1 core and `<=8` interrupt wakeups/s (resolving `hermes-native`'s `9.24/s` regression); hidden/windowless idle `<=0.05%` core and `<=1` wakeup/s with independent App Nap verification (respect OS sleep and allow only explicit, expiring, task-owned sleep assertions); reject consistent regressions `>10%` across `>=5` randomized paired trials after warmup.
- **Energy accounting discipline:** Always separate attributed task energy (`ri_energy_nj`), package energy (RAPL/`powermetrics` with explicit coverage %), whole-system power, and measured battery endurance; never substitute short turbo bursts for sustained thermal measurements.

---

## 4. Essential Capabilities (Kernel vs Broader Product)

The parts named here are defined in `ARCHITECTURE.md` and decided in `ADR-0008`.

### A. Inside `skein`
- **Routes:** one request per call to a remote or loopback OpenAI-compatible API, no embedded ML libraries, offline operation, explicit model choice per task and per child, inspectable requests, routing, cache status and billing (`I-1`, `I-2`, `I-5`, `I-6`).
- **Agent loop:** bounded runs that return errors to the model, with interrupt and resume. Delegation to child agents with narrower views and their own limits (`I-14`). Steering a running task is added only if its absence is felt.
- **Parallel work (owner, 2026-12-23; product intent, not built):** large parallel investigations are a valued use and must stay possible. The owner's earlier 16 x 2 research swarms show the kind of work meant. They do not prescribe a topology or set a ceiling. Skein uses parallelism wherever it improves useful work; often the most efficient way is to do more at once, finish sooner and let the machine go idle. Being considerate of the host serves ambitious work and does not restrict it arbitrarily. The operator's concurrency settings and the provider's limits are respected, and defaults do not make large assignments needlessly sequential. Four kinds of work differ in what they cost and need not share one limit: remote inference, light local operations, local work heavy on CPU, memory or I/O, and operations that conflict over something shared. "Excessive orchestration" in section 7 means coordination that adds nothing to the result, not a large number of agents.
- **Orchestration (owner, 2026-12-23; product intent, not built):** minimalism describes Skein's resource footprint, not the sophistication or scale of the work it can coordinate. OMP's model roles and Hermes' delegation slots are references for capabilities the owner values, not architectures to reproduce. Why the owner's `hermes-tmux-workspace` worked for him is recorded in `RESEARCH.md` section 3.4; its design is not adopted. Mechanisms and interface stay open until the milestone that needs them. Valued:
  - configurable model roles for planning, implementation, research, review, vision and inexpensive routine work;
  - a model and provider chosen independently for each delegated assignment, for example Opus leading an investigation, Astra on difficult technical questions and DeepSeek on dozens of research assignments at once;
  - configurable delegation slots and concurrency limits;
  - flat parallel work as well as hierarchical delegation;
  - sight of each agent: its assignment, progress, resource use and result;
  - a capable lead agent that delegates with judgment, challenges findings and answers for the synthesis.
- **Tools:** `read`, `edit` and `exec`, run inside the view. Large output is bounded for the model and kept in full in the journal.
- **Permission:** roles that name folders, writable paths, network, macOS tools and allowed routes. Asking happens only to widen a view (`I-13`).
- **Journal:** every request can be rebuilt exactly. Resume, fork from a stale copy, undo of local changes, and export (`I-8`–`I-10`, `I-15`, `I-19`).
- **Context:** explicit includes only; no automatic discovery or compaction. When requested or configured, old tool output may be replaced between turns by a stub that can be read back. The journal and everything a later step depends on stay available.
- **Checks:** commands chosen by the operator and run by Skein. "Checked" is shown only with a receipt for the current files.
- **Limits:** warn and stop lines on estimated exposure for metered live routes, which cannot guarantee a bounded overshoot; request and time limits on subscription routes, never a monetary one (`ADR-0009`); strict caps on loopback. Settled cost, open liability and estimated exposure are always shown separately (`I-6`, `I-7`).
- **Front end:** `skein chat`, a standalone, keyboard-driven inline terminal program in this repository, not built on tmux or any other multiplexer, using the same versioned, replayable event/RPC protocol as any other client (`ADR-0008` section 7). Its appearance is specified in `skein-tui-golden/`.
- **Event/RPC protocol:** versioned, replayable from a journal position, with acknowledged requests whose ids cannot take effect twice.
- **Stored content:** kept and deduplicated within one thread only (`ADR-0008` section 8).
- **Remote hosts:** confined commands over ssh. `skein-node` stays deferred.

### B. External to `skein`
- **Other interfaces:** after the terminal front end proves the event schema, evaluate `hermes-native` or a self-hosted web client, never both in parallel.
- **MCP and domain tools:** command-line adapters called through `exec`. Shared stateful resources keep the lease and fencing rules of `ADR-0003`.
- **External deterministic ops & memory utilities:** Host monitoring, WoL, scheduling (`launchd`/cron), Git worktree wrappers, external indexing/retrieval (`rg`, Tree-sitter RepoMap, wiki search), reviewable Markdown memory proposal/recall/forgetting helpers (`~/wiki`).
- **Thin adapters & DAG runner:** Client-side static DAG runner; External Harness Adapters wrapping stock Hermes (`@comms`, legacy workflows), Codex, or Pi, using **only documented public interfaces** (CLI flags, exit codes, or published protocols such as ACP), never another tool's database, cache files, or internal log formats; if no public interface exists for what is needed, do not build the adapter.

---

## 5. Optional Integrations (`I-2` Zero Tax When Disabled)

- **Optional Apple Container execution backend (`ADR-0006`, `I-4`, `I-13`, `I-16`):** Its constraints are retained by `ADR-0008`; implementation is deferred until empirically justified. When built, must enforce digest-pinned image + preflight existence check, `--cap-drop ALL`, `--network none` by default (recognizing that vmnet `default`/`nat`/`--internal` reach host Tailscale), `(st_dev, st_ino)` host root blocklist, normalized guest mount targets, durable pre-start record, post-teardown `O_NOFOLLOW` checksum-verified artifact promotion, deterministic container teardown, and zero implicit startup.
- **Isolated compiler & hardware optimization experiments:** Permitted independently of demonstrated production benefit (e.g., LTO, PGO, `-mcpu=apple-m5`, native OS APIs), provided they are isolated, measurable, and reversible; require empirical justification before adoption as defaults without regressing correctness, security, or portable targets.
- **Opt-in prompt-cache markers:** Strictly opt-in where benchmarks prove net cost reduction (`I-3`, `I-18`).
- **The-Lounge-style self-hosted web client OR adapted `hermes-native` macOS client** (post-TUI evaluation).

---

## 6. Deferred Ambitions & Explicit Non-Goals

- **Explicit non-goals:** Electron desktop apps, multi-platform chat bridges (Telegram/Discord/Slack/iMessage), plugin SDKs, built-in package managers, automatic skill/plugin discovery, mandatory containers, autonomous background memory mutation, or resident between-turn agent processes.
- **Deferred:** `skein-node`, unless commands over ssh prove inadequate; the Apple Container backend; the `hermes-native` or web client evaluation, until after M3; and any optional public source release (always with zero external compat commitment).

---

## 7. Failure Conditions (Product Rejection Criteria)

`skein` fails its mission if any of the following occur:
any violation of [`INVARIANTS.md`](INVARIANTS.md) (`I-1`–`I-19`); use that is still mostly about Skein itself after twenty tasks; sluggishness; unexplained battery drain or wakeup regressions; uncontrolled context growth; excessive orchestration; configuration drift; intrusive automation; approval fatigue; or irreversible state changes without explicit approval.
