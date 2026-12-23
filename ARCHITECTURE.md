# Skein Architecture

The accepted architecture as of `ADR-0008` (2026-12-23). It describes the target. The code has the journal, the loop, the routes, a read-only view and `skein ask`; the table in section 2 shows what is left, and `HANDOFF.md` tracks progress.

See `INVARIANTS.md` (`I-1`–`I-19`) for binding contracts, `PRD.md` for product requirements, `ADR/` for decisions and their reasons, and `RESEARCH.md` for sources.

---

## 1. Shape

One engine process runs one turn and exits. It reads the thread's **journal**, uses the **loop** to choose the next **effect**, records the intent, and performs it through a **route** or inside a **view**.

```text
 front ends          skein ask    skein chat    scripts, ssh        no key, no authority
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
| Journal | `src/journal.rs`: records `open`, `say`, `intent`, `receipt`. Tool output and raw replies stored, so every request can be rebuilt byte for byte. Older threads are read-only (`src/v1.rs`) | Add `mark` and `resolve` in M2 |
| Loop | One loop in `src/engine.rs`, driven by the journal. Denials and tool errors return to the model as results | Done |
| Route | Chat Completions and Responses, streamed or not. Exact model match, OpenRouter pinned, response id kept. A new HTTP agent per request | One agent per turn, to reuse the connection. Not built, and its benefit is unmeasured |
| Tools | `read`, and `exec` that can only read, on any route | `read`, `edit`, `exec`, inside the view |
| Permission | `exec`: the view. `read`: path globs in `src/policy.rs` | The view. Asking happens only to widen it |
| Credentials | Private file with mode `0600`, denied by the view. No environment setting | Done; every later view must deny it too |
| Spending | Strict cap on loopback. Stop line on estimated exposure for metered live routes, with no guaranteed bound; subscription use kept apart from money (`ADR-0009`) | Receipts authoritative and the ledger no longer an authority (`I-7`) |
| Stale copies | Anchor outside the thread, for every stored thread, in the operator's home folder. The engine will not run one without it. `skein fork` is the way on | Done. That folder is the one ownership registry `I-10` covers (`ADR-0010`) |
| Recovery | Nothing blocks a thread. An unknown outcome stays on record, is never repeated, and the model is told | Only external effects block, and the operator can always answer (`I-9`, `I-19`) |
| Front end | `skein ask` in the terminal; `skein run` prints JSON | `skein chat`, a separate program in this repository, using the versioned, replayable event/RPC protocol of `ADR-0008` section 7 |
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
| macOS | Seatbelt through `sandbox-exec` | One-file read and read-only `exec` implemented; a view that can write comes with M2 |
| Linux | `bwrap` as an external program | Not implemented; refuses |
| FreeBSD | Dedicated low-privilege account over ssh | Not implemented; refuses |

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
| **Strict caps on live routes** | Rejected (`ADR-0008`) | No provider offers an enforceable complete bound, and worst-case reservations exceed real spend by orders of magnitude. |

---

## 5. Roadmap

*(Live status and stop gates are in `HANDOFF.md`. Phases 0, 1 and 2A are complete. This table replaces Phases 2B to 4.)*

| Milestone | Delivers | Done when |
|---|---|---|
| **Gate** | One command that runs every test and the dependency check; the flaky mock server fixed | Repeated full runs pass |
| **M1 Ask** (accepted 2026-12-23) | Journal v2, errors returned to the model, read-only `exec`, tools on live streams, key file, limits, anchor. Role `look` | A real question about this repository is answered with valid references, and a killed run resumes. Then a second task from outside Skein |
| **M2 Change** | `edit`, network, read-only macOS tools, snapshots, undo, checks. Roles `dev`, `research`, `host` | Three reviewed changes merged, one outside Skein |
| **M3 Live in it** | `skein chat`, interrupt, resume, child agents, model choice per task | Ten sessions with no manual state repair. **The owner decides whether to continue** |
| **Energy** | Measured local energy (J) for each task, from the system's own counters. Needs M2's checks, to know which tasks passed; must finish before M4 is judged | Every M4 task, failed attempts included, reports joules for Skein, the commands it runs and any local model server, each with its scope and coverage. Repeating the same task shows how large the noise is. Anything that cannot be measured reads `unavailable`. Energy used at the provider reads `not observable`: never zero, never estimated |
| **M4 Long haul** | Context stubs, explicit handoff to a fresh thread | No loss in pass rate, with dollars, joules and seconds per completed task each reported on its own against the same tasks without the change. At least one falls beyond the noise, and any that rises is stated. Prompt tokens are evidence for why, never the success criterion |
| **M5 Reach** | `skein hand` over ssh to Mini, then Lando2, then Linux | A real FreeBSD diagnosis finishes with no provider key on that host |

Energy is a first-class objective, not an optional optimization (owner decision, 2026-12-23). M5's first step may come before M4. The journal is the critical path; the route and the view can proceed beside it once `Effect` and `Receipt` are agreed.
