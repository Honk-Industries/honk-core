# ADR-0008: Journal, View, Loop and Route; Recovery by Effect; and Spending Limits That Can Be Enforced

- Status: accepted
- Date: 2026-12-23
- Deciders: Sein
- Supersedes: in part, `ADR-0001` (four-layer structure), `ADR-0002` (the five axes as binding structure, kept as vocabulary; the capability router), `ADR-0005` (rule 7, for FreeBSD confinement of arbitrary commands only), `ADR-0006` (decision 4 for live routes; the shared `ExecutionBackend` contract in decision 5, whose Apple Container constraints remain; the separate front-end repository in decision 6), `ADR-0007` (blocking on every uncertain effect; the ledger as a second authority for cost)
- Superseded by: `ADR-0009` in part (section 5: the stop line and its defaults cover metered routes only); `ADR-0010` in part (section 4: stale copies are detected within one ownership registry, not on the whole machine); `ADR-0017` in part (section 5, strict caps; section 7, request ids)

The owner formally approved this design on 2026-12-23, together with the M1 to M5 roadmap (`ARCHITECTURE.md` section 5). It is Skein's authoritative design. It changes only through later evidence and documented decisions. Authorization to start work is tracked in `HANDOFF.md`.

## Context and problem

Phase 1 and Phase 2A produced a sound dispatch, accounting and storage kernel that has not yet completed a real task. An independent review (`reviews/2026-12-23-independent-review-claude-opus-5-6.md`) and a follow-up design consultation found four structural causes:

1. **Stopped states have no exit.** A timeout, an interrupt, a denied read or a missing file can end a thread permanently.
2. **Strict caps do not reach the routes where money is spent.** Live routes refuse them, and the stale-copy check is refused along with them.
3. **Two records describe one cost.** The thread log and the ledger must be reconciled, so each can contradict the other.
4. **The planned permission model judges command text.** Shell commands cannot be judged reliably that way.

## Constraints and requirements

- Preserve: one dispatch path, intent before action, unknown as a real state, no automatic retry, no hidden inference, exit when idle, five direct dependencies.
- Reach real use on a live route with the least permanent code.
- Keep every existing thread and ledger readable (`I-15`).

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Finish the planned layers in order (policy, hooks, three backends, MCP client, `skein-node`) | Already specified | Useful work arrives last, and most parts have no user yet |
| Wrap an existing agent and keep only accounting and confinement | Fastest route to daily use | Gives up the loop, context and recovery, and conflicts with the independence requirement (`ADR-0001`). It remains the fallback if Skein does not earn daily use |
| A resident workflow engine | Strongest for many clients and long jobs | Always-on processes and operations for one operator |
| Code as the only action, in a persistent interpreter | Fewest model calls in principle | Interpreter state is lost on a crash and hard to inspect. `exec` keeps the main benefit |
| Build automatic settlement of unknown outcomes first (completion records, provider lookup, comparison) | Fewer questions for the operator | Unknown outcomes are rare in real use. Deferred until a case needs it |

## Decision

### 1. Four parts replace the four layers

- **Journal:** the append-only record of one thread, and the only authority for what happened and what it cost.
- **View:** one declaration of the folders, writable paths, network, macOS tools and host available to commands. The operating system enforces it.
- **Loop:** a pure function from the journal to the next effect.
- **Route:** one pinned way to reach one model.

An **effect** is any action whose outcome Skein must learn: a model call, a command, an edit or a child agent.

A **role** is a file naming a prompt, a view, the allowed routes, spending limits and checks. It replaces the capability router. The five axes of `ADR-0002` remain as vocabulary.

The engine runs one turn and exits. It holds the key and never runs model-written code. Commands run in a confined child that holds no key.

### 2. The view is the permission for shell commands

- Commands inside the view run without asking. A step that needs more asks once for a wider view and states what cannot be undone.
- Whatever a command can read, the route may see. Each role therefore lists its allowed routes, and a request to any other route is refused.
- The home directory is unreadable unless a role names a folder in it.
- Credentials are read from a file with mode `0600` that every view denies. They never enter an environment, an argument or a journal. The environment-variable setting is removed before `exec` exists, because a shell that still exports the key would leak it to a confined command.
- A view that can write a workspace denies `.git/hooks` and `.git/config`.
- Tools are `read`, `edit` (which requires the expected previous content) and `exec`. `write` is `edit` with no previous content.

### 3. Recovery follows from what the effect could touch

- Ordinary errors, denials and timeouts return to the model as results.
- A missing receipt is reported as "outcome unknown". Skein never repeats the action itself.
- Only an **external** effect with an unknown outcome blocks, and it blocks only other external effects, until the operator answers. Network access makes a command external.
- Before resuming, Skein confirms that no process from the interrupted command survives.
- Every stop has a way forward that keeps history (`I-19`).

### 4. Authority does not depend on accounting

A small **anchor** outside the thread directory holds the last known position and head hash. If the thread is behind its anchor, dispatch is refused and `skein fork` starts a new thread from that point. This detects stale thread copies on one machine (built so far for one home folder; see "Verification status"). It does not detect a restore of the whole machine, and `I-10` says so.

### 5. Limits are named for what they enforce

Three amounts are kept apart, in records and on screen:

| Amount | Meaning | Recorded |
|---|---|---|
| **Settled cost** | What the provider reported | Yes, in the receipt. Never changed |
| **Open liability** | A call whose cost is unknown. Something may be owed; the amount is not known | Yes, as unknown. It closes only on provider evidence, never on an estimate. An audited write-off marks it as no longer pursued, but its placeholder stays in the exposure, so a write-off never frees spending |
| **Estimated exposure** | Settled cost plus a placeholder for each open liability | No. It is computed when needed, only to decide whether to stop |

- **Live routes use a stop line on estimated exposure.** No new request starts once exposure reaches it. It is never called a cap.
- **The placeholder** for an unknown cost is the largest settled cost in the thread. If there is none, the next request needs the operator's consent.
- **This cannot guarantee a bounded overshoot.** While every earlier cost is settled, overshoot is limited to what the requests already in flight turn out to cost, and that amount has no guaranteed maximum. Once any cost is unknown, the real total may exceed the placeholder by any amount. Skein states this whenever a liability is open.
- **Display** never merges the amounts: settled total, number of open liabilities, then estimated exposure, labelled as an estimate.
- **Defaults:** warn at $1 and stop at $5 per thread, including children. A role may change them.
- A provider-side key limit is the only hard stop on a live route, and is recommended for every live key.
- **Strict caps remain on loopback only,** frozen. If no route has used one by the end of M3, remove the reservation code.
- Receipts in the journal are authoritative for cost. Spend totals are a rebuildable index.

### 6. Remote work moves commands, not the agent

`ssh host skein hand` runs one confined command and exits. The journal, the key and all model calls stay on the operator's machine. `skein-node` stays deferred until this approach demonstrably fails. On FreeBSD, `exec` uses a dedicated low-privilege account, not Capsicum, which ordinary programs cannot run under unmodified.

### 7. The front end lives in this repository and speaks a versioned protocol

`skein chat` is a separate program. This replaces the separate repository in `ADR-0006` decision 6. The replayable event/RPC protocol of `ADR-0005` rule 1 and `ADR-0006` stays binding, and `skein chat` gets no private shortcut around it: it shares the protocol definition and no other code, and never reads journal files directly.

- **Events** carry the protocol version, thread id and journal sequence number. A client that reconnects names the last sequence it saw and receives everything after it, in order.
- **Partial output** that is not yet in the journal is marked as such. It may be lost on reconnect and is never replayed as fact.
- **Requests** from a client (send a message, interrupt, answer a view request, answer an unknown outcome) carry an id. Skein acknowledges each one, and a repeated id has no second effect.
- **Unknown versions, events and requests are refused,** not guessed at (`I-4`).
- **Authority stays in the engine.** An answer is checked against the thread's current state, so a late or duplicate approval grants nothing.
- **Transport** is a pipe, including through ssh. HTTP with server-sent events may be added later without changing the messages.

### 8. Stored content is shared within one thread only

The journal now stores tool output and raw replies, so the deduplication rule of `ADR-0007` decision 5 matters more than before.

- Content blobs live inside their thread's directory. Identical content is stored once per thread and never shared between threads, roles or projects.
- A child has its own blobs. An artifact it returns is copied into the parent's thread. A fork copies what it needs, using a file-system clone where one is available.
- Deleting a thread therefore deletes its content, and no other thread can reveal or depend on it.
- A blob is published before the record that refers to it. Cleanup runs only while holding the thread's writer lock, and never removes a blob a writer may still be about to reference.
- The cost is duplicate storage across threads, accepted in exchange for isolation.

## Binding decisions, defaults and hypotheses

| Kind | Items |
|---|---|
| **Binding** | Sections 1 to 8, and `I-7`, `I-8`, `I-9`, `I-10`, `I-13` and `I-19` as amended |
| **Defaults the owner may change without an ADR** | Dollar thresholds; the starting roles `look`, `dev`, `research` and `host`; milestone order |
| **Hypotheses, unmeasured** | That roles stay narrow in daily use; that batching commands reduces model calls; that cached tokens are predictable on other routes |
| **Unchanged** | `ADR-0005` size limits, dependency rules, admission gates and context rules; `ADR-0003` leases and fencing for shared stateful resources |

## Tradeoffs and consequences

- **Easier:** useful work on a live route, resuming after any interruption, delegation and remote hosts without new subsystems.
- **Harder:** a wrong view is wrong in reach, disclosure, approval and recovery at once. Views must stay short, visible and tested by escape probes.
- **Lost:** an atomic spending guarantee across unrelated processes. Live routes do not have one today.
- **Risk:** macOS confinement relies on `sandbox-exec`, which Apple has deprecated. The view compiler must stay small enough to replace.
- **Loopback access is a real grant.** On macOS it also reaches other local services, so it is shown to the operator.

## Supporting evidence

- **Defects:** the review above, findings 1 to 14.
- **Credentials (macOS 27.3.1, synthetic key):** a confined process read another process's environment under four attempted Seatbelt rules and with a hardened-runtime victim. Zeroing the variable in the process prevented it. The launching shell can still hold it.
- **Feasibility:** a trial view ran `rg` and `git`, built this repository offline, and passed 27 of 34 tests. Six failures came from macOS refusing a nested sandbox. One was the flaky test below. Starting a command took a median of 17.9 ms, against 2.2 ms unconfined (30 runs).
- **Flaky gate:** the Phase 1 mock server leaves accepted sockets non-blocking. Full runs failed 9 of 120 times as committed and 0 of 120 with the one-line fix.
- **Conservative reservation:** one unresolved S1 reservation holds 14 times that stage's settled spend (`HANDOFF.md` section 2).
- **Real use:** the owner's private history with his previous harness, reviewed as counts and not published. Ordinary command errors were common and unknown outcomes very rare. Command-approval flags rarely carried information. Many commands needed more than one folder or the network. This evidence cannot be checked from this repository.

## Verification status

`accepted; partly implemented as of 2026-12-23.` Built, tested offline and independently reviewed on one macOS host: the journal, the loop, live routes, the read-only view, the role `look`, the stop line, and anchors with `skein fork` for every stored thread, within one home folder. Not built: `edit`, a view that can write, network access, snapshots and undo, `mark` and `resolve`, child agents, `skein chat` and its protocol, and `skein hand`. Linux and FreeBSD confinement are untested. The owner accepted M1 as an engineering milestone on 2026-12-23. The results, including a task without a fully correct answer, and the current state are in `HANDOFF.md`.

## Revisit this decision if

- After M3, most eligible work still goes to another tool for reasons not on the roadmap.
- After twenty tasks, more than half of Skein's use is still about Skein.
- Typical tasks need more than three view requests in the role meant for them.
- Any command escapes its view in normal use.

## Related decisions

- `ADR-0003`: at-most-once execution and provider-settled billing are unchanged.
- `ADR-0004`: the benchmark control is unchanged.
- `ADR-0005`: unchanged except rule 7 as declared above. This ADR is the owner-approved relaxation its rule 10 requires.
- `ADR-0007`: storage format, durability tiers, blob ordering, garbage-collection safety, privacy-scoped deduplication and read hygiene are unchanged.
