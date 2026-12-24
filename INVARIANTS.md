# SKEIN INVARIANTS

Binding zero-tolerance engineering contracts for `skein`. Relaxing any invariant requires an owner-approved superseding ADR (`ADR/`).

`I-7`, `I-8`, `I-9`, `I-10` and `I-13` were amended, and `I-19` added, by `ADR-0008` on 2026-12-23. `ADR-0010` narrowed `I-10` the same day. `ADR-0016` amended `I-5`, `I-6` and `I-7` and added `I-20` on 2026-12-23. `ADR-0017` amended `I-7`, `I-8`, `I-9`, `I-15` and `I-17` on 2026-12-24. The code does not yet meet all of them; the gaps are listed in `HANDOFF.md`.

## EXECUTION

**I-1 Blank by default:** A blank invocation makes exactly one inference request. No system prompt, tools, memory, persistence or daemon is mandatory.

**I-2 Off costs nothing:** A disabled feature performs no initialization, spawns nothing, incurs no inference and touches neither network nor disk.

**I-3 No hidden inference:** Every inference request must serve an explicitly authorized task. No implicit titles, summaries, suggestions, reviewers, approval classifiers or cache warmers.

**I-4 Fail closed:** Invalid configuration, unknown keys, invalid policy, failed route pins, unsupported confinement, missing required cost bounds or unavailable approval must cause refusal, never silent degradation.

**I-5 Pinned routing:** Every request uses its explicitly pinned model and provider with fallbacks disabled, and the service tier, reasoning effort and data policy the route names. A tier or effort the provider is known not to support is refused before sending. A data policy is refused before sending unless the provider's support for it is established. A mismatch is refused, never rerouted; retries require explicit authorization. What was requested, transmitted, reported and verified are kept apart. A term the provider did not report is never shown as met, and a report by the provider about itself is never shown as verification.

## MONEY

**I-6 Honest billing:** Recorded cost is provider-settled, computed from reported tokens and a dated price list (metered routes that report no cost), verified zero with a reason, not metered (subscription routes only), or unknown. The states are never merged or passed off for one another, and never added up as spending; only the stop line of `I-7` adds them, as an exposure that is called an estimate. What was actually spent, what tokens would cost at API prices and what a plan was used for are three measures, and each is named wherever it appears. Computed costs and estimates are never actual expenditure; missing cost is never zero. Subscription quota is never expressed as money, and quota the provider does not report is unknown.

**I-7 Enforceable limits:** Only a limit that can be enforced is called a cap, and today only the provider's own limit on a key is one. Metered live routes use a stop line on estimated exposure: settled cost, plus computed cost, plus a placeholder for each unknown cost. Estimated API pricing never limits a subscription route. The stop line is never called a cap, and it does not guarantee a bounded overshoot; Skein says so whenever a cost is unknown. Estimated exposure is never recorded as cost and never closes a liability. Unknown cost stays an open liability until provider evidence closes it, and is never zero; an audited write-off never frees spending. Overrides explicitly raise a limit, never erase liability.

## STATE AND RECOVERY

**I-8 One truth per thread:** Each thread has one authoritative, append-only, sequenced, single-writer store. Derived indexes and caches are disposable and rebuildable. The thread's receipts are authoritative for its cost; spend totals are such an index. Stored content is never shared between threads.

**I-9 External effects:** Persist intent before dispatch and receipt afterward. A missing receipt means the outcome is unknown; it is reported as unknown and never automatically retried. An external effect with an unknown outcome blocks other external effects until the operator answers. Authority is rechecked on resume.

**I-10 Backups are not execution authority:** Restored copies can be independently inspected and exported, but cannot spend or act without reconciliation and exclusive ownership, or an explicitly authorized new epoch and budget. This covers threads that have an anchor in one ownership registry, the anchors folder in the operator's home folder. Copies run against another registry (normally: another `HOME`, account or computer), restores that take the registry back together with the thread, and copies of a thread without an anchor are not covered and not claimed (`ADR-0010`).

**I-11 Reading changes nothing:** Inspection performs no writes, lock-file creation, migrations, inference, network requests, ownership acquisition or external effects.

**I-12 Durability:** Claim only what was tested. Process-crash (SIGKILL) recovery is verified; power-loss durability is not claimed until proven per platform.

## AUTHORITY

**I-13 Where versus what:** Confinement determines where execution can operate; permissions determine what it may do. Neither silently changes the other, and neither substitutes for the other, with one exception: for shell commands the confinement is the permission, because command text cannot be judged reliably. Widening it requires explicit approval. Unsupported confinement fails closed.

**I-14 Delegation cannot amplify authority:** Children inherit the intersection of their parent's effective permissions and their own, within bounded depth and budget. Approval requests reach the root; parent cancellation propagates through the tree.

**I-20 Whose words:** Every text given to a model is recorded with its origin: the owner, a role, a lead, a worker, a reviewer, a tool, a file, piped input or Skein. Nothing is recorded or shown as the owner's that he did not say. Words of a model, a tool or a document never grant anything.

## LONG-TERM

**I-15 User-owned data:** Old conversations remain readable through documented formats and offline migrations. Old ledgers are kept as they are, and nothing reads them any more (`ADR-0017`). Destructive changes require explicit owner authorization.

**I-16 Release integrity:** Binaries and artifacts require authenticated SHA-256 digests checked out of band. No self-updater.

**I-17 Earned complexity:** External first, one authoritative mechanism per responsibility, remove what is replaced. Dependency allowlists are machine-enforced. Line counts are reported, and above a threshold they ask for a review, never for less readable code.

**I-18 Idle means idle:** No inference, unsolicited network activity, polling, cache warming, periodic timers or idle redraws. Waiting for work is event-driven.

**I-19 Every stop has a way forward:** Every refused, failed, interrupted or unknown state can be left by a documented action that keeps history and recorded liability.
