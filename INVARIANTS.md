# HONK-CORE INVARIANTS

Binding zero-tolerance engineering contracts for `honk-core`. Relaxing any invariant requires an owner-approved superseding ADR (`ADR/`).

## EXECUTION

**I-1 Blank by default:** A blank invocation makes exactly one inference request. No system prompt, tools, memory, persistence or daemon is mandatory.

**I-2 Off costs nothing:** A disabled feature performs no initialization, spawns nothing, incurs no inference and touches neither network nor disk.

**I-3 No hidden inference:** Every inference request must serve an explicitly authorized task. No implicit titles, summaries, suggestions, reviewers, approval classifiers or cache warmers.

**I-4 Fail closed:** Invalid configuration, unknown keys, invalid policy, failed route pins, unsupported confinement, missing required cost bounds or unavailable approval must cause refusal, never silent degradation.

**I-5 Pinned routing:** Every request uses its explicitly pinned model and provider with fallbacks disabled. A mismatch is refused, never rerouted; retries require explicit authorization.

## MONEY

**I-6 Honest billing:** Recorded cost is provider-settled, verified zero with a reason, or unknown. Estimates are never actual expenditure; missing cost is never zero.

**I-7 Strict caps:** Reserve a reliable worst-case bound before dispatch or refuse. Unresolved reservations remain held until reconciled; overrides explicitly raise the cap, never erase liability; breaches retain the actual reported cost.

## STATE AND RECOVERY

**I-8 One truth per thread:** Each thread has one authoritative, append-only, sequenced, single-writer store. Derived indexes and caches are disposable and rebuildable.

**I-9 External effects:** Persist intent before dispatch and receipt afterward. Unresolved intent remains uncertain, is never automatically retried, any held reservation stays held, and authority is rechecked on resume.

**I-10 Backups are not execution authority:** Restored copies can be independently inspected and exported, but cannot spend or act without reconciliation and exclusive ownership, or an explicitly authorized new epoch and budget.

**I-11 Reading changes nothing:** Inspection performs no writes, lock-file creation, migrations, inference, network requests, ownership acquisition or external effects.

**I-12 Durability:** Claim only what was tested. Process-crash (SIGKILL) recovery is verified; power-loss durability is not claimed until proven per platform.

## AUTHORITY

**I-13 Where versus what:** Confinement determines where execution can operate; permissions determine what it may do. Neither substitutes for or silently changes the other. Unsupported confinement fails closed.

**I-14 Delegation cannot amplify authority:** Children inherit the intersection of their parent's effective permissions and their own, within bounded depth and budget. Approval requests reach the root; parent cancellation propagates through the tree.

## LONG-TERM

**I-15 User-owned data:** Old conversations and ledgers remain readable through documented formats and offline migrations. Destructive changes require explicit owner authorization.

**I-16 Release integrity:** Binaries and artifacts require authenticated SHA-256 digests checked out of band. No self-updater.

**I-17 Earned complexity:** External first, one authoritative mechanism per responsibility, remove what is replaced. Core line budgets and dependency allowlists are machine-enforced.

**I-18 Idle means idle:** No inference, unsolicited network activity, polling, cache warming, periodic timers or idle redraws. Waiting for work is event-driven.
