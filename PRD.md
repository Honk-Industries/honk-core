# Skein Product Requirements Document (PRD)

**Status:** Accepted product & architecture baseline (2026-12-19; updated with 2026-12-20 owner amendments and `ADR-0008`, 2026-12-23). Live implementation status and stop gates live in `HANDOFF.md`.
**Reconciled with:** `INVARIANTS.md`, all accepted ADRs, `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`.

---

## 1. Product Purpose, Users & Distribution

- **The agent you can leave alone (owner, 2026-12-23):** Skein is a general-purpose native agent harness, not only an accounting kernel, a forensic tool, a coding assistant or a research orchestrator. Trust, recovery, restraint and accountability are reasons to choose it, not limits on what it is for. An agent you can leave alone must also leave your machine alone. Section 4C says what this means in use.
- **Intended users, product vision & incremental adoption:** Building an **independent native Honk Industries agent harness (`skein`)** for our actual hardware and workflows (macOS 27.3 Apple Silicon `arm64` and modern Linux; FreeBSD 15.2 `amd64` is parked, `ADR-0016`) is an **explicit owner product requirement**, not a hypothesis contingent on Hermes performing poorly. Development proceeds **incrementally** rather than via permanent dependence on Hermes: the Phase 0 minimal inference utility is an experimental foundation, not the intended final product. Required product capabilities include bounded multi-tool execution, declarative specialists, durable conversations, inspectable context, explicit accounting, native macOS/FreeBSD/Linux integration, first-class CLI/TUI, and optional richer clients. Implementation mechanisms (language, storage backend, persistent daemon necessity, optimizations) remain **conditional on empirical evidence** (`ADR-0001`, `ADR-0002`, `ADR-0006`, `ADR-0007`). This repository is public under Apache-2.0, with **zero external support or backwards-compatibility commitments**.
- **Optimization north star (experimental systems research):** Optimize for **correctly completed work** across three **independently reported metrics: dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)** rather than isolated token counts, raw throughput, or memory footprint. **Correctness is a hard constraint, never a weighted variable traded off for lower cost, energy, or latency**, and cost/energy/time must **never be collapsed into an arbitrary composite efficiency score** (preserving explicit tradeoffs such as local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O. Measure end-to-end outcomes (including auxiliary inference, cache behavior, retries, delegation overhead, and recovery costs), distinguish measured improvements from theoretical savings, and prefer native OS primitives, deterministic execution, and **race-to-idle** where empirical evidence supports them (`ADR-0006`, `BENCHMARK.md`).
- **Core vs Product separation:** Keep the **`skein` kernel** minimal (`<10K` handwritten LOC; `<2K` LOC for `skein-node` if built, `I-17`) without artificially restricting the **broader Skein product** (a separate terminal front end, evaluated native/web clients, external deterministic utilities, isolated integrations, static DAG runners, harness adapters).
- **Primary product workloads:**
  - *Owned by the core and the broader Skein product:* software engineering, audits, research, benchmarks, domain specialists (`rea`, diagnostics, Darwin, Wii, FlyWire, GEPA/Oracle), and cross-host fleet administration.
  - *Kept as external deterministic utilities:* host monitoring, wake-on-LAN, scheduling (`launchd`/cron/`systemd`).
  - *Kept as isolated integration:* personal communications / PIM (Fastmail `@comms`).

---

## 2. Binding Invariants

See [`INVARIANTS.md`](INVARIANTS.md).

---

## 3. Measurable Targets (Unmeasured Until Phase 0-1 Baselines)

All concrete regression thresholds are derived strictly from measured baselines (`ADR-0005`), never guessed. Historical findings from `hermes-native`, Lando2, and Hermes Zero serve only as reference context:

- **Core size targets (`I-17`):** `<10,000` handwritten core LOC (`1,000` LOC/file review threshold), `<2,000` LOC for `skein-node` (no metric gaming).
- **Blank baseline targets (`I-1`, `I-3`, `I-6`, Phase 0-1):** `0 B` mandatory system prompt, `0` hidden aux calls, `0.00%` billing drift vs proxy ground truth, beating **Hermes Zero** (`H0-Py` / `H0-CLI`) on startup latency, peak RSS, CPU ms, and disk writes.
- **Native portability targets (Phase 1+):** Verified native builds and smoke execution on macOS 27.3 (`arm64`) and modern Linux. FreeBSD 15.2 (`amd64`) was verified in Phase 1 and is parked since 2026-12-23 (`ADR-0016`) (portable builds preserved alongside any isolated hardware-specialized experiments).
- **Client idle/energy reference ceilings (`I-18`, to be re-baselined empirically from `hermes-native`):** Connected visible idle `<=0.2%` of 1 core and `<=8` interrupt wakeups/s (resolving `hermes-native`'s `9.24/s` regression); hidden/windowless idle `<=0.05%` core and `<=1` wakeup/s with independent App Nap verification (respect OS sleep and allow only explicit, expiring, task-owned sleep assertions); reject consistent regressions `>10%` across `>=5` randomized paired trials after warmup.
- **Energy accounting discipline:** Always separate attributed task energy (`ri_energy_nj`), package energy (RAPL/`powermetrics` with explicit coverage %), whole-system power, and measured battery endurance; never substitute short turbo bursts for sustained thermal measurements.

---

## 4. Essential Capabilities (Kernel vs Broader Product)

The parts named here are defined in `ARCHITECTURE.md` and decided in `ADR-0008`.

### A. Inside `skein`
- **Routes:** one request per call to a remote or loopback OpenAI-compatible API, no embedded ML libraries, offline operation, explicit model choice per task and per child, inspectable requests, routing, cache status and billing (`I-1`, `I-2`, `I-5`, `I-6`).
- **Agent loop:** bounded runs that return errors to the model, with interrupt and resume. Delegation to child agents with narrower views and their own limits (`I-14`). Queued instructions and steering (section 4C) come in the step Steer.
- **Tools:** `read`, `edit` and `exec`, run inside the view. Large output is bounded for the model and kept in full in the journal.
- **Permission:** roles that name folders, writable paths, network, macOS tools and allowed routes. Asking happens only to widen a view (`I-13`).
- **Journal:** every request can be rebuilt exactly. Resume, fork from a stale copy, undo of local changes, and export (`I-8`–`I-10`, `I-15`, `I-19`).
- **Context:** explicit includes only; no automatic discovery or compaction. When requested or configured, old tool output may be replaced between turns by a stub that can be read back. The journal and everything a later step depends on stay available.
- **Checks:** commands chosen by the operator and run by Skein. "Checked" is shown only with a receipt for the current files.
- **Limits:** warn and stop lines on estimated exposure for metered live routes, which cannot guarantee a bounded overshoot; request and time limits on subscription routes, never a monetary one (`ADR-0009`). Settled cost, open liability and estimated exposure are always shown separately (`I-6`, `I-7`).
- **Front end:** the application, a standalone, keyboard-driven terminal program in `app/`, not built on tmux or any other multiplexer. `skein` without a word opens it. It grew from the prototype on branch `proto/tui` and uses the same versioned, replayable event/RPC protocol as any other client (`ADR-0008` section 7, `ADR-0016`). What can be done in it can be done in the shell with the same word, from the same step on.
- **Event/RPC protocol:** versioned, replayable from a journal position, with acknowledged requests whose ids cannot take effect twice.
- **Stored content:** kept and deduplicated within one thread only (`ADR-0008` section 8).
- **Remote hosts:** confined commands over ssh. `skein-node` stays deferred.

### B. External to `skein`
- **Other interfaces:** after the terminal front end proves the event schema, evaluate `hermes-native` or a self-hosted web client, never both in parallel.
- **MCP and domain tools:** command-line adapters called through `exec`. Shared stateful resources keep the lease and fencing rules of `ADR-0003`.
- **External deterministic ops & memory utilities:** Host monitoring, WoL, scheduling (`launchd`/cron), Git worktree wrappers, external indexing/retrieval (`rg`, Tree-sitter RepoMap, wiki search), reviewable Markdown memory proposal/recall/forgetting helpers (`~/wiki`).
- **Thin adapters & DAG runner:** Client-side static DAG runner; External Harness Adapters wrapping stock Hermes (`@comms`, legacy workflows), Codex, or Pi, using **only documented public interfaces** (CLI flags, exit codes, or published protocols such as ACP), never another tool's database, cache files, or internal log formats; if no public interface exists for what is needed, do not build the adapter.

### C. How the Owner Wants to Work (product intent, 2026-12-23; not built)

These are preferences and known failure modes from the owner's use of earlier tools (`RESEARCH.md` sections 3.4 and 3.5). They are not a checklist, a specification or new invariants, and they authorize no work. Invariants and ADRs hold until the owner changes them. Mechanisms stay open until the milestone that needs them.

- **Models and providers:** configurable roles for planning, implementation, research, review, vision and inexpensive routine work. Each delegated assignment can have its own model, provider, service tier and reasoning effort, with sensible inheritance and explicit overrides. The model can change during an assignment without abandoning it. Subscription and metered use never stand in for each other. Skein shows the settings that took effect, not only the ones that were intended: configuration means what it says.
- **Parallel work:** large parallel investigations must stay possible. The owner's earlier 16 x 2 research swarms show the kind of work meant, not a topology or a ceiling. Often the most efficient way is to do more at once, finish sooner and let the machine go idle. Four kinds of work need not share one limit: remote inference, light local operations, local work heavy on CPU, memory or I/O, and operations that conflict over something shared. The operator's concurrency settings and the provider's limits are respected. Thirty-two agents waiting for a remote model are not thirty-two local builds. "Excessive orchestration" in section 7 means coordination that adds nothing to the result, not a large number of agents.
- **Delegation:** flat or hierarchical, for example Opus leading, Astra on hard technical questions and DeepSeek on dozens of research assignments at once. Separate limits for agents at once, assignments in total, depth and heavy local work, with defaults that do not make large assignments needlessly sequential. Each worker can be stopped, redirected or, where authorized, tried again, and one failure does not spoil the rest. Workers get the context they need, not the whole conversation, and hand back evidence, doubts and open questions. The lead challenges findings and answers for the result. Agreement between agents is not proof, least of all when they share a source or an assumption.
- **Attention:** as scarce as money, time and machine resources. The owner approves meaningful boundaries, not routine steps, and then goes back to other work. An approval can be reused within its scope and never grows silently. Related questions arrive together. What blocks the work, what needs a decision and what is only news are told apart, and other work continues while one agent waits. Instructions can be queued or given midway, and stopping is prompt and predictable. Constant interruption and unrestricted execution are both failures. The next part says when Skein asks.
- **Context and its cost:** stable, reusable prompt prefixes; only the skills, tools and history that matter. Shortening a context keeps decisions, reasons, constraints, evidence and open questions. The cost of an assignment includes its workers, synthesis, retries and context handling, with cached input, uncached input and output shown apart. Few tokens, few requests or few agents are not goals in themselves.
- **Assignments and workspaces:** several independent assignments, repositories and machines at once, for one user. Assignments can be resumed, searched, inspected and exported. Closing a view never ends the work; stopping the work has clear consequences. Parallel edits never conflict silently. Remote use needs no particular front end and no resident gateway.
- **Configuration and upkeep:** readable, versionable files with understandable precedence, useful error messages and no credentials inside. Nothing rewrites them silently; migrations are explicit and can be undone. No update interrupts active work. Skein must not become a system its owner has to look after.
- **Interface:** what it refuses to become is in [`INTERFACE.md`](INTERFACE.md). Otherwise: an overview that says whether the owner is needed, and a closer look at one agent when he wants it. Meaningful names; stable order, focus and scroll position; readable Markdown, code, diffs and tool output. Details may fold, but never hide something that matters. Each agent's role, assignment, progress, cost, resource use and result can be seen. Progress comes from real activity. Silent, failed, finished and verified are different states. Having seen a problem does not resolve it: the alert may go quiet, the problem stays visible. Keyboard first, responsive while work continues, and usable in a narrow terminal or from a phone. A question always shows its full text and every full answer, and can always be answered in plain words: nobody can authorize what they cannot read. One agent and a large swarm may need different densities within one design language.

**Authorization is not interruption** (owner's answers, 2026-12-23)

- **Needs explicit authorization:** irreversible deletion or destructive change; publishing, communicating or disclosing outside the authorized scope; changing system settings, security controls, credentials or remote machines outside it; financial commitments or higher spending limits; a change of provider, billing arrangement or disclosure boundary; more permissions for Skein itself, or a way around a safety control.
- **It can be given in advance.** What an assignment already covers, such as Git pushes or work on a remote machine, is not asked about again.
- **Hard stops:** Skein never extends a spending limit or crosses a prohibited disclosure boundary by itself.
- **Judgment calls while the owner is away:** within scope, reasonably reversible and supported by evidence, the agent decides and goes on. It prefers what can be undone, records important assumptions and decisions for later review, and may use further investigation or a delegated review within the budget. Several reasonable approaches are not a reason to interrupt: choosing is part of the work. It does not hide uncertainty.
- **Set aside, not stopped:** a decision that is materially irreversible, exceeds the authorization or truly depends on the owner's preference waits for him, and the other authorized work continues.
- **Uncertainty stays where it belongs:** with the affected operation and what depends on it. An interrupted retrieval that only reads does not block unrelated network work or other agents. It may be repeated a limited number of times if repeating is established as safe, within authorization, budget and rate limits. Being an HTTP GET, or being described as read-only, does not establish that. An operation that may have had consequences is never repeated automatically while its outcome is unknown. Resending a model request is a separate case (`RESEARCH.md` section 3.3).

**Where these meet existing decisions** (unresolved; leanings are the design lead's and "Owner" marks his clarifications of intent; neither is an implementation decision)

| Preference | What it meets | To decide |
|---|---|---|
| Work outlives its view, also from another machine | One turn per engine process, a pipe to the front end (`ADR-0008` section 7), and no resident agent processes between turns (section 6) | How a front end leaves a running assignment and finds it again. Leaning: a process that lives as long as its assignment and no longer. Owner: likes the idea, since it needs no permanent daemon; the implementation stays open. In Open |
| Uncertainty stays with the affected operation; safe retrievals may be repeated | An unknown external outcome blocks all other external effects, nothing is repeated automatically, and network access makes any command external (`I-9`, `ADR-0008` section 3) | The direction is set; the rule change needs an ADR. Owner: the HTTP method alone establishes neither safety, confidentiality nor repeatability. Open: what does. Command text cannot (`I-13`), and even a GET can disclose data in its address. Before Change adds network access |
| Hard stops on spending, also for dozens of agents at once | The provider decides the final bill; Skein decides what it sends. Today's stop line covers one thread. It counts settled costs and a placeholder for each open or unknown one, but it only checks whether the line has been reached, not whether the next request still fits, and no budget is shared between threads. `ADR-0008` rejected worst-case reservations on live routes, because no provider offers a complete bound and they far exceed real spending (`I-7`) | Owner: requests reserve against one shared budget before they are sent, and a swarm never knowingly overcommits it because costs have not settled yet. Reservations for unknown outcomes stay. Estimated, reserved and settled costs are told apart, and what remains uncertain about the bill is said. Open: how large a reservation is without a guaranteed maximum price, and which ADR change it needs. A provider-side key limit remains the only absolute stop. Before Delegate |
| The agent judges what can be undone | A judgment can be wrong. The view limits what a command can reach, and snapshots are planned for Change | Owner: reversible means that a recovery mechanism or other credible evidence supports it, not that the model is confident. Open: which kinds of change qualify. Before Change |
| Any model for any worker, with inheritance | A child never has more authority than its parent (`I-14`), and a role lists the routes that may see its data. In Skein a role also holds a prompt, a view, limits and checks; in OMP it chooses a model | What a worker inherits and may override. A lead's role probably has to name every route its workers may use. Before Delegate |
| Exact service tier and effort | `I-5` now pins both, and the data policy. Skein neither sets nor checks a service tier yet, and sets reasoning effort only on subscription routes | A gap in enforcement (`HANDOFF.md`), to be closed in Open with the choice of models. Until then Skein cannot promise that a tier did not change |
| Changing the model midway | The cached prefix is lost, and a new provider receives the conversation so far | What the owner is shown first. Leaning: only routes the role already allows |
| Authorization given in advance and reused | Asking happens only to widen a view. Drawing `02` is older than that decision and still asks per command, for the fourth time. The same design session withdrew every approval broader than once (`RESEARCH.md` L-15) | How far a wider view reaches, how long it lasts and how it is withdrawn. Before Change |
| Shortening context without losing decisions | A summary needs a model call, which must be authorized (`I-3`), and it can lose what matters | Whether an assignment may allow it in advance. The journal keeps the original either way. In Further |
| Attention as a scarce resource | Section 1 reports dollars, energy and time. Nothing counts interruptions | Whether to report how often a task asked for the owner, as a figure of its own and never as part of a score |
| Usable from a phone or a narrow terminal | The drawings set a maximum of 72 columns and show nothing narrower | How questions, tables and diffs reflow without losing text. In Open; diffs with Change |
| Sophisticated orchestration | A small core with a line limit (`I-17`) | Which parts belong outside the core. Before Delegate |

---

## 5. Optional Integrations (`I-2` Zero Tax When Disabled)

- **Optional Apple Container execution backend (`ADR-0006`, `I-4`, `I-13`, `I-16`):** Its constraints are retained by `ADR-0008`; implementation is deferred until empirically justified. When built, must enforce digest-pinned image + preflight existence check, `--cap-drop ALL`, `--network none` by default (recognizing that vmnet `default`/`nat`/`--internal` reach host Tailscale), `(st_dev, st_ino)` host root blocklist, normalized guest mount targets, durable pre-start record, post-teardown `O_NOFOLLOW` checksum-verified artifact promotion, deterministic container teardown, and zero implicit startup.
- **Isolated compiler & hardware optimization experiments:** Permitted independently of demonstrated production benefit (e.g., LTO, PGO, `-mcpu=apple-m5`, native OS APIs), provided they are isolated, measurable, and reversible; require empirical justification before adoption as defaults without regressing correctness, security, or portable targets.
- **Opt-in prompt-cache markers:** Strictly opt-in (`I-3`, `I-18`): `prompt_cache` on a route, at the owner's request (2026-12-24). The saving follows from the provider's prices and has not been measured.
- **The-Lounge-style self-hosted web client OR adapted `hermes-native` macOS client** (post-TUI evaluation).

---

## 6. Deferred Ambitions & Explicit Non-Goals

- **Explicit non-goals:** Electron desktop apps, multi-platform chat bridges (Telegram/Discord/Slack/iMessage), plugin SDKs, built-in package managers, automatic skill/plugin discovery, mandatory containers, autonomous background memory mutation, or resident between-turn agent processes.
- **Deferred:** `skein-node`, unless commands over ssh prove inadequate; the Apple Container backend; the `hermes-native` or web client evaluation, until after Change; and any optional public source release (always with zero external compat commitment).

---

## 7. Failure Conditions (Product Rejection Criteria)

`skein` fails its mission if any of the following occur:
any violation of [`INVARIANTS.md`](INVARIANTS.md); use that is still mostly about Skein itself after twenty tasks; sluggishness; unexplained battery drain or wakeup regressions; uncontrolled context growth; excessive orchestration; configuration drift; intrusive automation; approval fatigue; or irreversible state changes without explicit approval.
