# Skein Architecture

The accepted architecture as of `ADR-0008` (2026-12-23), with the order of work of `ADR-0016` (2026-12-23) and the lifecycle of `ADR-0017` (2026-12-24). It describes the target. The code has the journal, the loop, the routes, a read-only view and `skein ask`; the table in section 2 shows what is left, and `HANDOFF.md` tracks progress.

See `INVARIANTS.md` for binding contracts, `PRD.md` for product requirements, `ADR/` for decisions and their reasons, and `RESEARCH.md` for sources.

---

## 1. Shape

One engine process runs one turn and exits. It reads the thread's **journal**, uses the **loop** to choose the next **effect**, records the intent, and performs it through a **route** or inside a **view**.

```text
 front ends          skein ask    skein (app)   scripts, ssh        no key, no authority
                         |           |             |
                         +-----------+-------------+
                                     | events out, control in
 engine              +---------------v------------------+
 one turn, holds     |  loop <-> journal                |-----> model
 the key, never      |   |           |                  | route
 runs model-written  |  view      anchor, spend index   |
 code                +---+------------------------------+
                         | command + view
 hands               +---v------------------+
 confined child,     |  read   edit   exec  |-----> workspace
 no key              +----------------------+
```

- **Journal:** append-only and hash-chained, the only authority for what happened and what it cost (`I-6`, `I-8`, `I-9`).
- **View:** folders, writable paths, network, macOS tools and host. Enforced by the operating system (`I-13`).
- **Loop:** a pure function from journal state to the next effect. No I/O and no hidden state.
- **Route:** one pinned model and provider, one request, exact usage (`I-1`, `I-5`, `I-6`).
- **Effect:** a model call, a command, an edit or a child agent.
- **Role:** a file naming a prompt, a view, allowed routes, spending limits and checks.

---

## 2. Responsibilities

| Area | Today | Target |
|---|---|---|
| Framing | One parser, `src/frame.rs` | Done |
| Journal | `src/journal.rs`: records `open`, `terms`, `say`, `intent`, `receipt`, `end`, each with its time. A thread keeps the folder, prompt, readable folders and route it began with until the owner says otherwise. Tool output and raw replies stored, so every request can be rebuilt byte for byte. Older threads are read-only (`src/v1.rs`) | Add `mark` and `resolve` in Change |
| Loop | One loop in `src/engine.rs`, driven by the journal. Denials and tool errors return to the model as results | Done |
| Route | Chat Completions and Responses, streamed or not. Exact model match, OpenRouter pinned, response id kept. A new HTTP agent per request | One agent per turn, to reuse the connection. Not built, and its benefit is unmeasured |
| Tools | `exec` that can only read, on any route | `read`, `edit`, `exec`, inside the view |
| Permission | The view | Asking happens only to widen it |
| Credentials | Private file with mode `0600`, denied by the view. No environment setting | Done; every later view must deny it too |
| Spending | Each thread's own record is the only account. Stop line on estimated exposure for metered live routes, with no guaranteed bound; subscription use kept apart from money (`ADR-0009`) | Done |
| Lifecycle | Work is a forked child that outlives its window; the system names it, a signal stops it, a kqueue wakes whoever follows (`ADR-0017`, `src/follow.rs`) | The same on Linux |
| Stale copies | Anchor outside the thread, for every stored thread, in the operator's home folder. The engine will not run one without it. `skein fork` is the way on | Done. That folder is the one ownership registry `I-10` covers (`ADR-0010`) |
| Recovery | Nothing blocks a thread. An unknown outcome stays on record, is never repeated, and the model is told | Only external effects block, and the operator can always answer (`I-9`, `I-19`) |
| Front end | The commands of `skein.1`; `skein list -j` and `skein show -j` print JSON. `skein` alone opens the application in `app/`: it asks, goes on, stops, and follows the open conversation. It is a client of versioned events (`src/events.rs`) and knows only what the shell can know | The rest of the words of `INTERFACE.md`: steer, name, put away, models |
| Remote hosts | None | `skein hand` over ssh |

### Recovery

| Effect | Outcome unknown after an interruption |
|---|---|
| Read-only command | The model is told and may run it again |
| Model call, metered route | Cost is recorded as unknown, an open liability. The operator may send again |
| Model call, subscription route | The outcome is unknown and billing stays `not metered`: no liability (`ADR-0009`). The operator may send again |
| Command limited to snapshotted folders | The model is told; the operator sees the difference and can undo |
| Command with network access | The operator is asked. Other external effects wait |

### Confinement by platform

| Platform | Mechanism | State |
|---|---|---|
| macOS | Seatbelt through `sandbox-exec` | Read-only `exec` implemented; a view that can write comes with Change |
| Linux | `bwrap` as an external program | Not implemented; refuses |
| FreeBSD | Dedicated low-privilege account over ssh | Parked (`ADR-0016`). Not implemented; refuses |

Unsupported confinement refuses to run (`I-4`). Apple Container stays an optional later host for Linux-only or untrusted work, under the constraints in `ADR-0006` decision 5.

---

## 3. Boundaries that stay

- **At-most-once execution** (`ADR-0003`). Skein never claims exactly-once external effects. Copies of a thread that has an anchor are refused within one ownership registry (`I-10`, `ADR-0010`), normally one home folder, not across `HOME`s, accounts or computers.
- **Storage** (`ADR-0007`). The log format, durability tiers, blob ordering, garbage-collection safety and read hygiene are unchanged. Deduplication stays inside one thread (`ADR-0008` section 8). Power-loss durability is not claimed (`I-12`).
- **Delegation** (`I-14`). A child runs with the intersection of its parent's view and its role, a share of the limit, and its own journal.
- **Integrations stay outside the core** (`ADR-0005`). MCP servers and domain tools are ordinary programs called through `exec`.
- **Shared stateful resources** (`ADR-0003`). Prefer a private process per run. Anything truly shared needs a coordinator-enforced lease, stale-owner fencing, and brokered sockets and credentials on every access path, including `exec`.
- **Context changes** (`ADR-0005` rule 8) happen only when requested or configured, and only between turns. They never rewrite the journal, never call a model unless asked (`I-3`), and keep everything a later step depends on readable.
- **`skein-node`,** if ever built, keeps its compile-time ban on LLM crates and provider credentials.

### Proven Patterns Borrowed (and Anti-Patterns Rejected)

Recorded before `ADR-0008`. Veto hooks, `allow | ask | deny` command rules, and the `POST /runs` server are no longer planned.

| Source System | Pattern Adopted in `skein` | Anti-Pattern Explicitly Rejected |
|---|---|---|
| **Pi** (`pi-mono`) | Strict layered core (`wire -> loop -> cli`), 4 minimal default tools (`read/write/edit/exec`), tree-structured session model (informing our mechanism-agnostic `ADR-0007` invariants), zero hidden background inference. | Static catalog `calculateCost()` billing, Node/`jiti` runtime dependency tree, lack of OS sandbox, unlocked un-fsynced JSONL writes and in-place v1/v2 migration on open. |
| **Codex** (`openai/codex`) | OS kernel sandboxing (`Seatbelt`/`Landlock`+`seccomp`+`bwrap`), destination-checked egress proxy, typed JSON-RPC server protocol, orthogonal `approval` x `sandbox`. | OpenAI-specific encrypted compaction items (#45401), `is_openai()` feature gates (#42313), hidden composer predictions. |
| **T3 Code** (`t3code`) | Event-sourced `Orchestrator -> EventSink -> EffectWorker` outbox for control plane, hidden Git refs for checkpoints, strict server-owns-workspace boundary. | Shipping a full Electron/web UI inside the harness (attach T3 Code externally via RPC/ACP if ever wanted). |
| **OpenCode** (v2) | Single-call pure `ai` layer (`1 call = 1 HTTP request`), declarative `allow | ask | deny` glob rules, explicit opt-out flags for compaction/pruning. | Static `models.dev` billing drift (#47788), mandatory startup catalog fetch (#4959), 144 MB Bun binary, hidden title/summary calls. |
| **Goose** (`block/goose`) | Decoupled `POST /runs` + replayable SSE (`Last-Event-ID`, PR #7834), ACP interop, fail-closed startup abort on malformed policy YAML (PR #7458). | Opaque automatic lead/worker model wrappers (removed in PR #7989), heavy MCP-first Electron coupling. |
| **Aider** | Deterministic zero-inference Tree-sitter/graph RepoMap, explicit caller-driven Architect/Editor splits with separate billing. | LiteLLM catalog pricing drift, lack of general tool/sandbox/MCP boundaries. |
| **Claude Code** | Deterministic `PreToolUse`/`PostToolUse`/`PreCompact` veto hooks (exit code 2), non-overridable `deny` rules. | Proprietary closed-source binary, vendor lock-in, default-on idle/precomputed compaction. |
| **Hermes** | Specialist domain separation, raw wire request dumping for verification, `@gepa`/`@oracle` benchmark and adversarial audit discipline. | `2.46M` prod-line (`5.42M` total source) monolith, unified gateway `#106742` (`+184,316/-48,158` all-file diff across 1,968 files incl. tests/TS/docs) + mandatory CLI daemon auto-spawn, 2,269 B mandatory prompt floor, ambient `HERMES_HOME`, silent aux fallbacks, `0.0` billing placeholders, eager idle MCP children. |

---

## 4. Rejected Alternatives

| Alternative | Status | Primary Evidence for Rejection |
|---|---|---|
| **Independently reimplement Hermes** | Rejected (`ADR-0001`) | Inherits a `2.46M` prod-line (`5.42M` total source) architectural surface (unified gateway `#106742` + Electron + Kanban + curator + plugin PM + ambient globals) and creates permanent upstream parity chase (`_config_version: 60`, `SCHEMA_VERSION: 35`). |
| **Maintain a local Hermes fork** | Rejected (`ADR-0001`) | Conflicts with Honk policy to preserve stock upstream Hermes; high daily rebase churn across accounting and cache-lifecycle modules. |
| **Adopt Pi / Codex / OpenCode / Goose / Aider wholesale** | Rejected (`ADR-0001`) | Every candidate fails at least two hard requirements (static catalog billing, OS sandbox absence, OpenAI/vendor lock-in, Bun/Node FreeBSD gaps, or hidden background inference). |
| **Adopt Claude Code** | Disqualified (`ADR-0001`) | Proprietary closed-source binary ("All rights reserved", Commercial ToS), modification forbidden, Anthropic-only, default idle compaction. |
| **Adopt T3 Code as harness** | Category mismatch (`ADR-0001`) | Control plane wrapping external CLIs, not an inference runtime; retained as a potential external UI over ACP/RPC. |
| **Persistent agent daemons per specialist** | Rejected (`ADR-0002`) | Conflates durable thread history with resident processes; drives RSS/fd bloat and idle timer leakage. |
| **Distributed actor framework / workflow broker** | Rejected (`ADR-0002`) | Disproportionate operational complexity for a 3-host personal/research tailnet; a durable inbox + static client-side DAG runner covers actual workloads. |
| **Resident `skein-node` daemon** | Deferred (`ADR-0008`) | Confined commands over ssh cover the known need without a listener, an inbox or a provider key on the far host. |
| **Capsicum for arbitrary commands** | Rejected (`ADR-0008`) | It removes global namespaces that ordinary programs need even to fork and exec. A dedicated account is used instead. |
| **Command-pattern approval** | Rejected (`ADR-0008`) | Flags carry almost no information about shell scripts, and approvals become automatic. |
| **Strict caps** | Rejected (`ADR-0008`, `ADR-0017`) | No provider offers an enforceable complete bound, and worst-case reservations exceed real spend by orders of magnitude. |

---

## 5. Roadmap

*(Live status and stop gates are in `HANDOFF.md`. Phases 0, 1 and 2A, the gate and M1 are complete. The steps have names because M2 to M5 mean something else in older documents: `ADR-0016`.)*

Nothing enters the runtime without the interaction that needs it, except facts that vanish if nobody writes them down. What a step adds to the screen it adds to the shell, under the same word. A step ends with use, and what that teaches comes before the rest of this table.

| Step | He can | It is done when |
|---|---|---|
| **Open** | Type `skein`. See his real assignments, read an answer while it is written, look closer at any output or source, find an old conversation, choose the model, see what it cost, stop it. Close the window or lose the connection, and the work goes on | For a week his questions about code and texts go to Skein and not to another tool. He has closed it three times in the middle of an answer and found the answer finished |
| **Steer** | Speak while it works, now or for later; take it back; be asked without being stopped; read on the phone what happened, and answer there | A long investigation in which he has redirected the work, answered a question later, and gone on from the phone. No message is lost when the process is killed at any step |
| **Change** | Let it edit, test, commit and push, within a reach he gave; read the changes; take them back; show it a picture; hand the work over to a fresh thread, with what it needs, explicitly | Three reviewed changes merged, one outside Skein. Ten sessions without repair by hand. **The owner decides whether to continue** |
| **Delegate** | Give parts to helpers, then to many; see answers by question and by source; one budget | One investigation with at least eight workers, its lead killed once. Copies of one source are not counted as several |
| **Further** | See the energy of a task; work on other computers; longer contexts | See below |

**Open comes in slices that can each be used:** his real assignments, to read; then asking, with live text and work that goes on without the window; then models. The `read` tool, the strict cap and its ledger have left (`ADR-0017`). The application never holds the work: it starts an assignment and only follows it.

**Change also brings** what M2 had: network for commands, read-only macOS tools, snapshots and undo, checks, and the roles `dev`, `research` and `host`. How a command gets the network is still open.

**Anthropic's own API is an optional route** (`ADR-0016`). No step waits for it.

**Further, in this order:**

- **Energy** follows Change, whose checks say which tasks passed, and comes before shorter contexts are judged. It is a first-class objective, not an optional optimization (owner decision, 2026-12-23). Measured local energy (J) for each task, from the system's own counters. Done when every task compared, failed attempts included, reports joules for Skein, the commands it runs and any local model server, each with its scope and coverage. Repeating the same task shows how large the noise is. Anything that cannot be measured reads `unavailable`. Energy used at the provider reads `not observable`: never zero, never estimated.
- **Longer contexts:** stubs in place of old outputs. Done when there is no loss in pass rate, with dollars, joules and seconds per completed task each reported on its own against the same tasks without the change. At least one falls beyond the noise, and any that rises is stated. Prompt tokens are evidence for why, never the success criterion.
- **Other computers:** `skein hand` over ssh to Mini, then Linux. Done when a real diagnosis of another computer finishes with no provider key on that host. FreeBSD (Lando2) is parked. Its first step may come earlier.
