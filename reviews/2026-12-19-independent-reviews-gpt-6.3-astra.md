# Independent Architecture & Specification Reviews (`gpt-6.3-astra`, 2026-12-19)

This record preserves both independent senior reviews conducted on `Honk-Industries/honk-core` during discovery closure, together with sanitized execution traces and the explicit owner dispositions recorded across `PRD.md`, `ARCHITECTURE.md`, `BENCHMARK.md`, `RESEARCH.md`, `HANDOFF.md`, and `ADR/0001-0007`.

*(Sanitization note: local workstation home prefixes, account usernames, and em dashes were normalized for repository hygiene; all technical findings, citations, severity rankings, and ADR verdicts are preserved intact. Private model reasoning traces are omitted.)*

*(Redaction note, 2026-12-23: private usage totals were removed from this record at the owner's request and are marked `[redacted]`. No finding or verdict changed.)*

## Owner Executive Disposition (2026-12-19)

1. **Product vision upheld as an explicit owner requirement (not a hypothesis dependent on Hermes performing poorly):** Building an independent native Honk Industries agent harness (`honk-core`) is an explicit owner requirement, adopted incrementally rather than via permanent dependence on Hermes. The minimal inference utility (`CR-0`) is an experimental foundation, not the intended final product. Preserved core product requirements: bounded multi-tool execution, declarative specialists, durable conversations, inspectable context, explicit accounting, native macOS/FreeBSD/Linux integration, first-class CLI/TUI, and optional richer clients.
2. **All verified technical, correctness, containment, accounting, recovery, measurement, and evidence-classification findings accepted:**
   - **Three separate experiments (`BENCHMARK.md`, `ADR-0004`):** Separated Exp A (blank client, S0/S1), Exp B (bounded agent on representative tasks, S2/S3 & Phase 1-2), and Exp C (distributed/stateful execution, Phase 3), including **optimized Hermes** and **selective composition** as competing baselines.
   - **Evidence-driven mechanisms (conditional, not locked prematurely):** Implementation mechanisms, final language, storage backend (Round A: single-writer non-WAL SQLite control vs ASCII-framed log challenger; segmented/lock-free candidates strictly conditional on measured limitations), persistent daemon (`honk-node`) necessity, and optimization defaults are decided empirically rather than assumed up front.
   - **S0 containment & experimental validity (`BENCHMARK.md`, `ADR-0004`, `HANDOFF.md`):** Isolated credential-free env/IPC allowing only designated S0 mock & sink ports (blocking live local gateways/servers), OS-enforced protected-target immutability, negative containment preflight tests, eligible human-paced warming positive control held past actual TTL deadline (with `inconclusive` classification if the positive control never warms), explicit per-task assertions, randomized S0 arm order, block/task-level resampling, hostname-dependent cache caveat (`agent_runtime_helpers.py:1328-1378`), `N/A` S0 billing reporting, and like-for-like energy/monotonic-wall/residual definitions.
   - **S1 monetary bounds (`BENCHMARK.md`, `ADR-0004`, `ADR-0006`):** Complete billable-component ceilings on verified bounded routes, durable pre-dispatch proxy reservations surviving restart, exclusive proxy egress, and non-restoration of spendable cap when unresolved liability is written off.
   - **Stale-backup authority vs data recovery (`ADR-0007`, `PRD.md`, `ARCHITECTURE.md`):** Separated independent data recovery (inspect/export) from authority to resume consequential spending/external effects; added in-flight blob GC protection.
   - **Shared-resource fencing (`ADR-0003`, `ADR-0002`):** Required stale-owner fencing or verified termination before lease reassignment; preferred private per-run MCP processes where feasible.
   - **Complexity controls + whole-system maintenance metrics (`ADR-0005`):** Retained mechanical core LOC controls alongside whole-system maintenance metrics (transitive deps, external contracts, daemons, privileged interfaces, platform x config test matrix).
   - **Native sandbox capability matrices (`ADR-0006`):** Published per-backend capability contract requirement (Seatbelt/Capsicum/Landlock not treated as interchangeable; unsupported combos fail closed).
   - **Tightened evidence ledger (`RESEARCH.md`):** Corrected `NULL`/zero `actual_cost_usd`, `187` unpriced `:floor` calls (`167` unknown + `20` NULL-status aux), snapshot separation, configuration-dependent `2,269 B` prompt measurement, intentional UI edits vs drift, narrowed peer-issue attributions, and narrowed academic domain-transfer claims.

---

## Review 1: Focused Specification Consistency Review (`deleg_abb88f7b`, HEAD `5423b92`)

- **Reviewer model:** `gpt-6.3-astra` (independent `/review` subagent, read-only isolated worktree)
- **Dispatched:** `2026-12-19 21:35:15 EST` (`53.65s`, `5` API calls, `16` session messages)
- **Verdict:** Changes requested (6 findings; **all 6 accepted and resolved** in commits `997bb9d` and `2753164`)

### Findings Summary
1. **[High]** `BENCHMARK.md`, `HANDOFF.md`, `ADR-0004`: Energy was stated as an objective but omitted from the 9 mandatory metrics. -> *Resolved: added Metric 10 (client-side energy with scope, sample coverage %, `unavailable` status, and explicit separation from unavailable cloud energy).*
2. **[High]** `BENCHMARK.md` §5: "Zero regression" gate was weaker than correctness-as-hard-constraint. -> *Resolved: required all mandatory correctness assertions to pass before efficiency comparisons qualify, retaining failed attempts and costs in end-to-end totals.*
3. **[High]** `ADR-0006`, `ADR-0007`, `PRD.md`, `ARCHITECTURE.md`: Unsettled reservation override wording conflicted between ADRs and PRD/Architecture. -> *Resolved: defined override as raising/amending the authorized budget cap (audited event) rather than erasing or releasing unresolved liability.*
4. **[High, before S1]** `BENCHMARK.md`, `ADR-0006`: Live spending breaker was described as post-hoc. -> *Resolved: required conservative pre-dispatch reservations covering settled + concurrent/unsettled in-flight requests.*
5. **[Medium]** `BENCHMARK.md`, `HANDOFF.md`: End-to-end outcome aggregation, verified completion count, and `0`/`unknown` log-ratio handling were unspecified. -> *Resolved: added End-to-End Task Aggregation & Reporting Contract.*
6. **[Medium]** `RESEARCH.md`, `ADR-0007`: `rename(2)` was grouped with persistence barriers. -> *Resolved: separated atomic namespace publication (`rename`) from file/parent-directory durability barriers (`fsync`/`fdatasync`/`F_FULLFSYNC`).*

### Sanitized Execution Trace (`deleg_abb88f7b/task-0.log`)
```text
=== Hermes subagent live transcript ===
delegation: deleg_abb88f7b   task: 0
goal: Review recent work
started: 2026-12-19 21:35:15
(append-only; streams while the subagent runs  -  tail -f me)
========================================
21:35:15 user     | kickoff: Review recent work | context: Act as an independent senior reviewer. Thoroughly review the work presented in the conversation excerpt provided in your context: investigate any code, pull request, branch, commit, documentation, design, or other artifact it references (open the PR, read the diff, run the code or tests where feasible) rather than judging from the excerpt alone. Produce a full, structured review: what the work does, whether it is correct and complete, concrete defects or risks found (with file/line references wh …(+6580 chars)
21:35:15 start    | Review recent work
21:35:20 tool     | -> skill_view(architecture-decisions)
21:35:20 tool     | -> skill_view(requesting-code-review)
21:35:20 tool     | -> skill_view(github)
21:35:20 result   | skill_view ok 0.2s: {"success": true, "name": "requesting-code-review", "description": "Pre-commit review: security scan, quality gates, auto-fix.", "tags": ["code-review", "security", "verification", "quality", "pre-commit", "auto-fix"], "related_skills": ["subagent-driven-development", "test-driven-development", "github"], "content": "---\nname: requesting-code-review\ndescription: \"Pre-commit review: security sca …(+9670 chars)
21:35:20 result   | skill_view ok 0.2s: {"success": true, "name": "github", "description": "GitHub via gh CLI: PRs, issues, reviews, repos, auth.", "tags": ["github", "gh", "git", "pull-requests", "issues", "code-review", "repos", "auth", "ci"], "related_skills": ["codebase-inspection", "requesting-code-review"], "content": "---\nname: github\ndescription: \"GitHub via gh CLI: PRs, issues, reviews, repos, auth.\"\nversion: 2.0.0\nauthor …(+3672 chars)
21:35:20 result   | skill_view ok 0.2s: {"success": true, "name": "architecture-decisions", "description": "Preserve architectural rationale as ADRs across projects.", "tags": ["adr", "architecture", "decisions", "rationale", "documentation"], "related_skills": ["plan", "design-driven-implementation", "requesting-code-review"], "content": "---\nname: architecture-decisions\ndescription: \"Preserve architectural rationale as ADRs across  …(+10976 chars)
21:35:20 tool     | -> terminal(pwd + 4 commands)
21:35:21 result   | terminal ok 0.7s: {"output": "$HOME/Hermes Projects/honk-industries/honk-core/.worktrees/subagent-sa-0-754ea368\n## hermes-subagent/subagent-sa-0-754ea368\n5423b92 docs: qualify correctness as hard constraint and keep cost, energy, and time independent\nb8c0525 docs: codify end-to-end work-per-dollar-joule-second optimization objective\n12eb4a9 docs: reconcile three ADR challenges into ADRs 0005-0007 and conc …(+957 chars)
21:35:26 tool     | -> skill_view(github → references/code-review.md)
21:35:26 result   | skill_view ok 0.0s: {"success": true, "name": "github", "file": "references/code-review.md", "content": "# GitHub Code Review\n\nPerform code reviews on local changes before pushing, or review open PRs on GitHub. Most of this skill uses plain `git`  -  the `gh`/`curl` split only matters for PR-level interactions.\n\n## Prerequisites\n\n- Authenticated with GitHub (see `github-auth` skill)\n- Inside a git repository\n\n …(+13656 chars)
21:35:26 tool     | -> terminal(gh auth status + 3 commands)
21:35:27 result   | terminal ok 0.5s: {"output": "github.com\n ✓ Logged in to github.com account <github-user> (keyring)\n - Active account: true\n - Git operations protocol: https\n - Token: <redacted-token>\n - Token scopes: 'admin:org', 'gist', 'repo', 'workflow'\n5423b9276d329ca176d347d518b3b2c26c4d200b\n\n 3 files changed, 3 insertions(+), 3 deletions(-)\nb8c0525908a88dbf80787e3246890652596da8e2\n\n 3 files chang …(+33269 chars)
21:35:27 tool     | -> terminal(adr=$HOME/.hermes/skills/software-development/architecture-decisions/scripts/adr.py + 3 commands)
21:35:27 result   | terminal ok 0.3s: {"output": "root: $HOME/Hermes Projects/honk-industries/honk-core/.worktrees/subagent-sa-0-754ea368\nadr_dir: $HOME/Hermes Projects/honk-industries/honk-core/.worktrees/subagent-sa-0-754ea368/adr\nconvention: dedicated directory\nnaming: sequential ids\nindex: $HOME/Hermes Projects/honk-industries/honk-core/.worktrees/subagent-sa-0-754ea368/adr/README.md\nids: 0001, 0002, 0003, 0 …(+985 chars)
21:35:27 tool     | -> read_file(BENCHMARK.md)
21:35:27 result   | read_file ok 0.0s: {"content": "1|# honk-core Phase 0 Benchmark Methodology\n2|\n3|Controlled comparison methodology anchoring **Hermes Zero** as the experimental control to replace all unmeasured runtime assumptions with empirical wire, resource, and billing evidence before Phase 1 implementation begins.\n4|\n5|**Optimization objective (experimental systems research):** Optimize for **correctly completed work** eva …(+11966 chars)
21:35:36 tool     | -> execute_code(from hermes_tools import read_file,terminal import re, concurrent.futures as cf fs=terminal('git ls-files')['output'].splitlines() with cf.ThreadPoolExecutor(6) as ex: docs=dict(zip(fs,ex.map(lambda p:read_file(p)['text' …(+358 chars))
21:35:37 result   | execute_code ok 1.4s: {"status": "success", "output": "ADR/0003 67 - `ADR-0006`: adds conservative atomic pre-dispatch spending reservations under strict caps while keeping ordinary provider-settled accounting independent.\nADR/0004 18 - Must measure all 9 metrics identically across every arm without modifying stock Hermes or third-party harness binaries.\nADR/0004 20 - Must defer live-provider forwarding and the spend …(+28084 chars)
21:35:43 tool     | -> execute_code(show('rename|barrier|durability tier','ADR/0007') + 3 commands)
21:35:43 result   | execute_code ok 0.7s: {"status": "success", "output": "ADR/0007 25 - Explicitly distinguish **`SIGKILL` process-crash recovery** from **hardware power-loss durability** (e.g., macOS `fsync` vs `F_FULLFSYNC`, ZFS sync/ZIL, directory barrier ordering).\nADR/0007 38 | Rely on atomic `rename(2)` or lossless DAG divergence alone for concurrent safety | Eliminates file locks | Atomic rename and lossless divergence prevent by …(+10235 chars)
21:36:05 assistant| ## Independent review: Changes requested The three commits accurately capture most of the requested architectural decisions and optimization philosophy. **The benchmark specification and recovery contracts still contain material inconsistencies.** Discovery is substantially complete, but I would not freeze the benchmark methodology as written. ### Findings | Severity | Location | Finding | |---|---|---| | **High** | `BENCHMARK.md:5,37–49`; `HANDOFF.md:76`; ADR-0004:18 | **Energy is an objective but not a mandatory measurement.** The nine required metrics omit energy entirely. An implementation …(+3390 chars)
21:36:09 think    | ## Independent review: Changes requested
21:36:09 assistant| tracked files | | Review worktree | Clean | **Not verified:** runtime behavior, benchmark results, network containment, crash recovery, energy telemetry or spending enforcement. This is a documentation-only repository; there is no implementation or executable test suite yet. The structural ADR validator does not establish semantic consistency. ### Verdict **Request a focused documentation correction before freezing S0’s measurement contract.** Resolve the energy, correctness and task-accounting gaps first; clarify reservation override semantics and hard-cap enforcement before any paid stage. C …(+324 chars)
21:36:09 final    | status=completed duration=53.65s summary: ## Independent review: Changes requested The three commits accurately capture most of the requested architectural decisions and optimization philosophy. **The benchmark specification and recovery contracts still contain material inconsistencies.** Discovery is substantially complete, but I would not freeze the benchmark methodology as written. ### Findings | Severity | Location | Finding | |---|-- …(+97 chars)
21:36:09 final    | end status=completed exit_reason=completed
```

---

## Review 2: Comprehensive Adversarial Architecture & Product Review (`deleg_3c521df5`, HEAD `2753164`)

- **Reviewer model:** `gpt-6.3-astra` (independent `/review` subagent, read-only isolated worktree)
- **Dispatched:** `2026-12-19 21:43:20 EST` (`328.28s`, `18` API calls, `45` session messages; inspected all 15 tracked docs, 56 preserved local investigation files, pinned stock Hermes source, upstream GitHub issues/PRs, 11 academic sources, and OpenRouter docs)
- **Verdict:** Conditional GO for a narrowed, corrected Stage S0; NO-GO for treating the accepted architecture as proven or authorizing Phase 1 as previously scoped.

### Full Reviewer Report (Sanitized of Local Paths & Em Dashes Only)

# Independent adversarial review  -  honk-core

**Verdict: Conditional GO for a narrowed, corrected Stage S0. NO-GO for treating the accepted architecture as proven or authorizing Phase 1 as currently scoped.**

Reviewed HEAD `275316459ca6b7c907a54f18d70647ebe84e582d`, matching `origin/main`, remote HEAD, and GitHub API.

The project has identified genuine problems: incomplete inference accounting, unnecessary inference, unreliable routing controls, shared stateful resources, and excessive mandatory runtime machinery. A minimal independent inference client is a credible response.

**The evidence does not yet establish that Honk Industries needs a new general-purpose agent platform, distributed execution service, custom persistence protocol, and multi-client control plane.** Those are substantially larger propositions than the observed problems justify.

The recent six corrections improve the specification. They do not resolve the deeper product and experimental-design questions.

---

## 1. Severity-ranked findings

| Severity | Finding | Disposition |
|---|---|---|
| **High** | The benchmark cannot currently establish the necessity of the proposed product | Correct experimental design before freezing S0 |
| **High** | S0’s idle-warming experiment can produce a misleading negative result | Correct before accepting S0 results |
| **High** | Loopback-only networking is not equivalent to isolation from production services or credentials | Correct before executing S0 |
| **High** | Independent thread recovery conflicts with global spending and execution authority | Resolve before durable execution |
| **High** | Coordinator leases lack explicit stale-owner fencing | Resolve before shared-resource execution |
| **High** | The S1 spending guarantee depends on unverified billing and routing assumptions | Resolve before paid requests |
| **Medium** | Fleet evidence materially weakens the case for a distributed replacement | Reconsider product scope |
| **Medium** | Native sandboxing is treated as more interchangeable than established | Resolve before Phase 2 |
| **Medium** | Energy and latency measurements remain vulnerable to invalid comparisons | Correct before claiming gains |
| **Medium** | Persistence research overstates the conclusions supported by precedent | Simplify Phase 1 |
| **Medium** | Structural complexity controls risk optimizing the wrong boundary | Amend governance |
| **Medium** | Several verified research claims are stronger than their preserved evidence | Correct evidence classifications |
| **Low** | Superseded architecture descriptions remain normative in several files | Documentation cleanup |

### High 1  -  The experiment answers a narrower question than the investment decision

**References:** `BENCHMARK.md:13–17,65–83`; ADR-0001:24–50; `ARCHITECTURE.md:155–159`; `PRD.md:13–16`.

CR-0 is a deliberately stateless single-call client without tools, memory, persistence, or mandatory instructions. Hermes Zero is a stripped configuration of a substantially more capable runtime.

That comparison can establish the overhead of using Hermes for a blank inference call. It cannot establish:

- Whether a Rust implementation is preferable to retaining the small Python client.
- Whether a new agent loop delivers better completed-work economics.
- Whether a distributed node is necessary.
- Whether replacing specialist workflows is preferable to improving their invocation.
- Whether the resulting system remains cheaper after adding equivalent capabilities.

The Phase 0 gate requires “material” overhead, but never defines materiality or which result would terminate the replacement effort. A faster blank client risks becoming automatic justification for an unrelated product expansion.

The first representative paired specialist migration is deferred until Phase 4, after most of the expensive architecture has already been built.

**Minimum correction:** Separate three hypotheses and make them independently rejectable:

1. A blank independent client materially improves single-call execution.
2. A bounded independent agent loop improves representative completed tasks.
3. Remote orchestration solves measured operational problems that one-shot execution cannot.

Test the first in S0/S1. Move a small representative-workload experiment ahead of committing to the latter two.

### High 2  -  The proposed idle experiment can miss warming by construction

**References:** `BENCHMARK.md:13,32–33,65,82`; `HANDOFF.md:49–53,76–80`; pinned Hermes source.

I independently inspected the pinned Hermes source. There are three relevant conditions:

- `agent/prompt_cache_lifecycle/edge.py:39–53` explicitly excludes finite admissions and machine-paced sources from human-paced idle warming.
- `agent/prompt_cache_lifecycle/warmer.py:255–289,406–412` requires an eligible warm window, usable prompt usage, replay eligibility and favorable economics, then cancels warming on settlement for non-human-paced runs.
- `warmer.py:58–64` schedules refresh at five-sixths of TTL: a one-hour TTL refreshes at **50 minutes**, beyond the specified 35-minute observation. `hermes_cli/config_defaults.py:679–683` documents one hour as the default human-paced cache TTL.
- `gateway/run_idle_exit.py:34` independently defines a 600-second unmanaged gateway idle-exit default.

A finite `hermes chat -Q` benchmark with caching disabled, a mock response without realistic usage evidence, or a daemon that exits before the timer is due can all produce zero warming without establishing that `idle_warming` works.

The local proposed patch `03-prompt-caching-idle-warming.patch:18–43` reinforces that the configuration switch itself was an unresolved upstream defect, not an established control.

**Minimum correction:** Keep 35 minutes as a baseline observation, not universal proof. Add a separately labeled, human-paced eligible positive control with representative cache metadata and a hold extending beyond its actual refresh deadline. Compare enabled, disabled and TTL-off cases. Record lifecycle, timer eligibility, and process exit separately. If the positive control never warms, classify the warming experiment as inconclusive.

The CLI flag spelling is independently resolved: `hermes_cli/_parser.py:210,318` contains `--ignore-rules`. Its runtime effect still needs verification.

### High 3  -  Loopback-only is insufficient for the promised production safety

**References:** `BENCHMARK.md:24–33,48`; `HANDOFF.md:71–80,88–90`; ADR-0007:62–65.

A sandbox allowing arbitrary loopback connections can still reach existing local gateways, inference servers, credential-bearing services, and forwarding processes. A local service outside the sandbox may itself perform network requests.

The preserved fleet investigations establish that a live multiplexed gateway and local services exist. The Apple Container investigation independently demonstrated that presumed network isolation did not always match actual reachability.

Other weaknesses:

- Changing `HERMES_HOME` does not by itself isolate the process environment, standard home directory, OS credential APIs, inherited descriptors, or existing IPC endpoints.
- Header removal is insufficient to establish that wire captures contain no sensitive information. Bodies, URLs, errors, tool results and system prompts can contain it.
- Pre/post directory hashes detect lasting differences, not transient creations subsequently removed or modifications restored to their original contents.
- `lsof` and sampled traffic observations are useful diagnostics, not proof that every attempted connection was captured.

**Minimum correction:** Before executing third-party arms, establish an isolated, credential-free execution environment permitting only the designated mock and sink endpoints and required private IPC. Enforce protected-target immutability rather than relying solely on after-the-fact comparison. Run negative containment tests before admitting real benchmark arms. Use synthetic prompts and sanitized configuration; retain only necessary capture fields.

This is the most important actual **execution blocker** for S0.

### High 4  -  Independent backup restoration can resurrect spending and execution authority

**References:** ADR-0007:45–56; ADR-0006:52–54; `PRD.md:30–33`; `ARCHITECTURE.md:116–133`.

The specification simultaneously requires:

1. Independent resumption from a copied or backed-up thread.
2. Atomic hierarchical budget conservation.
3. At-most-once coordinator execution.
4. Preservation of external effects and uncertain reservations.

Consider this sequence:

- A verified backup is made.
- A later invocation spends money or completes an external mutation.
- The earlier backup is restored independently.
- The restored thread contains neither the later receipt nor the later reservation.

The backup may be internally valid and perfectly authenticated while being stale. Its digest does not establish freshness or exclusive ownership. Running both copies independently can duplicate external actions or spend the same remaining budget twice.

Current-authority revalidation is necessary but insufficient if both instances remain authorized.

**Minimum correction:** Separate **independent data recovery** from **authority to resume consequential execution**. A restored thread must be independently inspectable and exportable; resuming spending or external effects requires current authoritative reconciliation, exclusive execution ownership, or a clearly authorized new execution epoch with a new budget. Otherwise remain read-only or blocked.

This is a foundational semantic issue, not a choice between SQLite and JSONL.

### High 5  -  Lease TTL and crash reaping do not establish exclusive ownership

**References:** ADR-0002:41–46; ADR-0003:38–40; `ARCHITECTURE.md:116–127`; `HANDOFF.md:56`.

The design correctly acknowledges that resource leases are coordinator-enforced. It does not establish what happens when a coordinator expires a lease while the original worker survives, is paused, or is disconnected.

A former owner may resume after a successor has acquired the same resource. A FIFO and TTL alone cannot protect the shared external session from that stale owner.

The preserved `UPSTREAM-FEATURE-REQUEST-STATEFUL-MCP-SESSION-EXCLUSIVITY.md:18–31` establishes an actual overlapping-session problem. It does not prove that a fleet-wide lease service is the smallest solution.

**Minimum correction:** For genuinely shared resources, require a single authoritative owner with stale-owner fencing or verified termination before reassignment. Prefer a private per-run MCP process where resource cost and semantics permit it. Define the resource identity independently of which host receives the request.

Do not build a general distributed lease system until the simpler private-instance or single-resource-broker model demonstrably fails.

### High 6  -  S1’s hard monetary guarantee needs a stronger provider contract

**References:** `BENCHMARK.md:26,66–70,78–81`; ADR-0006:52–54; `ARCHITECTURE.md:64–71`.

The corrected pre-dispatch equation is directionally right. Its soundness depends entirely on having a real upper bound.

OpenRouter’s documentation confirms that base provider slugs can select multiple eligible endpoints and that `:floor` expands eligibility rather than proving a specific service tier.[1] Its usage documentation also confirms that a single HTTP response can represent multiple upstream model calls under managed deferred-tool execution.[2]

Consequently:

- `max_tokens` plus an output rate is not a complete request ceiling.
- Input, output, applicable caching, reasoning, service-tier, request, and server-managed charges must be covered or excluded.
- One client HTTP invocation is not necessarily one upstream generation.
- A proxy must remain the exclusive authorized provider egress path during live tests.
- A reservation must survive proxy restart and timeout independently of process memory.
- Writing off an unresolved liability must not silently restore spendable capacity under an unchanged hard cap.

`usage.cost` is appropriate evidence of the amount charged to the OpenRouter account.[2] A client and proxy reading the same field, however, demonstrate **capture agreement**, not independent provider-invoice reconciliation.

**Minimum correction:** Require a verified bounded route and request class, a durable reservation record before forwarding, and fail-closed recovery. Distinguish client-request count, provider-observed generation count, captured account charge and independently reconciled billing.

The proposed DeepSeek model exists on OpenRouter, but its exact live endpoint, tier and response behavior remain experimentally unverified.

---

## 2. Product necessity and the simpler alternative

The strongest counterevidence to the proposed architecture is in the preserved local investigations, not competing agent repositories.

| Preserved evidence | Implication |
|---|---|
| `fleet-optimization-2026-12-18/reports/FINAL-SUMMARY.md:11–15,35–47` | Configuration-only suppression and direct specialist routing have already been deployed. Existing optimized production is a serious competing solution. |
| Same report, lines 15 and 40 | The explicit-prefix offline router abstained on **all** `[redacted]` retained ordinary user messages. Deterministic routing is useful when deliberately invoked, but organic interception benefits are unestablished. |
| `delegations/gepa-experimental-design.md:11–15` | The high orchestrator-cost share came from one fully measured routing example, not a representative distribution of workflows. |
| `delegations/honk-local-characterization.md:5–14` | Nine profiles were multiplexed through one gateway. The observed eager REA child was a separable resource problem, not evidence of nine independent resident gateways. |
| `REA-PROFILE-CONFIG-DRIFT-20261218.md:3,47–51` | The investigated configuration changes were intentional owner UI edits. This is not evidence of uncontrolled automatic configuration drift. |
| `hermes-specialist-fleet/04-host-placement-and-model-routing.md:7–10` | Lando2 was an on-demand workload target with an explicitly closed Hermes-installation campaign. A persistent agent service there needs separate justification. |
| `reports/unified-ledger-handoff.md:16–33` | The existing accounting defect is independently actionable without replacing the agent runtime. |

### Recommended smallest viable product

Retain stock Hermes for existing interactive and messaging workflows. Evaluate a small independent utility with:

1. Explicit single-call inference and route enforcement.
2. Provider-reported accounting, optional conservative limits, and explicit unknowns.
3. A machine-readable CLI.
4. Deterministic invocation of existing specialist utilities.
5. Local execution first; one-shot authenticated remote execution when actually needed.
6. Optional, authoritative persistence only for workflows requiring recovery.

Add a bounded tool loop only after representative tasks establish its value. Add a persistent node only after demonstrating a requirement such as disconnect-safe jobs, reattachment or exclusive ownership that cannot be satisfied adequately by existing host facilities.

This retains the strongest ideas in honk-core **without requiring a replacement platform**.

The original choice between adopting competing harnesses wholesale and building a complete original harness is a false dichotomy. Composition and selective replacement deserve an equal experimental arm.

---

## 3. Additional architectural risks

### Medium  -  Native OS primitives are appropriate; equivalent guarantees are unproven

**References:** `PRD.md:26–27,58–62`; ADR-0006:42–62; `ARCHITECTURE.md:49–54`.

Seatbelt, Capsicum, Landlock and process-level isolation are not interchangeable implementations of a single demonstrated security guarantee.

In particular, the ability to run an arbitrary external executable with its normal filesystem, loader, IPC and subprocess expectations under a restrictive capability model is a substantial portability question.

Keep the behavioral policy portable, but publish a capability matrix for each backend. Unsupported combinations should refuse execution. Never interpret worktree scope, tool permission checks, or a separate binary as equivalent to process confinement.

The preserved `hermes-worker-confinement.md` investigation supports the existing rejection of silent host fallback and unverified container security. It does not establish that every proposed native backend is feasible.

### Medium  -  Energy accounting is better, but the comparison remains underspecified

**References:** `BENCHMARK.md:45–55,76–83`; `PRD.md:48–49`; `RESEARCH.md:158–161`.

Adding energy as a mandatory metric was correct. The remaining problems are experimental:

- Process-attributed, package and whole-system energy are different measurements and cannot be pooled as interchangeable joules.
- A local inference server may already be running and therefore not appear in the client’s descendant process tree.
- A remote model’s unmeasured datacenter energy cannot be interpreted as zero.
- A 35-minute idle observation must not be conflated with active per-task energy without a defined usage model.
- `wall_ms - upstream_rtt_ms` is not pure runtime overhead when streaming, server processing, multiple calls, parallel children or overlapping CPU work are involved.
- Summing elapsed times or peak memory over concurrent work does not yield end-to-end elapsed time or simultaneous peak consumption.

The local historical dossier’s `F-003` explicitly demonstrates that incomplete sampling changed a purported energy result materially. The native-client review separately limits its energy conclusions.

**Minimum correction:** Define measurement boundaries, require like-for-like energy scope, separate active and idle windows, include attributable model-server work, use monotonic end-to-end elapsed time, and call the subtraction a residual rather than pure overhead. Report inconclusive dimensions honestly.

### Medium  -  Statistical precision exceeds the planned workload’s evidentiary strength

**References:** `BENCHMARK.md:65–83`.

Five prompts with three replicas are useful diagnostic samples. They do not establish general performance superiority across coding, audit, research, systems administration and long-running specialist work.

Replicas of the same prompt are not independent workload samples. Pair at the task level; resample tasks or blocks, not individual attempts. Randomize order in S0 too, distinguish cold process startup from warm application state, and define a practical decision threshold before seeing results.

The previous correction requiring all mandatory correctness assertions to pass is sound. Those assertions still need to be enumerated per task. Otherwise “all mandatory assertions” is not an operational acceptance gate.

### Medium  -  Persistence is drifting toward a research project of its own

**References:** ADR-0007:72–83; `RESEARCH.md:100–109,126–131`; `ARCHITECTURE.md:156`.

Real storage tests, one authoritative history, reconstructible indexes and conservative uncertain-effect handling are justified. A mandatory four-candidate competition is not.

The comparative issue evidence establishes specific problems:

- [Codex #31433](https://github.com/openai/codex/issues/31433) documents missing index entries despite existing rollout files. It does not by itself establish the precise crash sequence claimed in `RESEARCH.md:83`.
- [T3 Code #54895](https://github.com/pingdotgg/t3code/pull/54895) supports the incidental empty-WAL problem.
- [Claude Code #81843](https://github.com/anthropics/claude-code/issues/81843) supports reported unsynchronized transcript corruption.
- [OpenCode #56282](https://github.com/anomalyco/opencode/issues/56282) concerns concurrent use on a shared/parallel filesystem. It is not evidence that local, single-writer SQLite is intrinsically unreliable.
- [Goose #8064](https://github.com/aaif-goose/goose/pull/8064) documents dependency and verifier problems; the project replaced its verifier rather than establishing that all in-process verification is necessarily untenable.

Start with the least operationally complicated implementation meeting the actual durability contract. A local single-writer rollback-journal SQLite control is reasonable; its hot-journal recovery behavior must remain distinct from side-effect-free inspection.

Preserve the custom log as a credible challenger. Require segmented storage or lock-free DAG experiments only if measured control limitations warrant them.

A hash chain does not provide freshness or independent authenticity. Blob publication also needs safe garbage collection: a published but not-yet-referenced blob must not be swept while its writer is still committing the reference.

### Medium  -  LOC ceilings are not a sufficient maintenance model

**References:** ADR-0005:40–54,62–70; `PRD.md:12,55–70`.

The project is right to resist uncontrolled accumulation. Its numerical ceilings remain unvalidated and are simultaneously described as targets and CI-enforced policy.

A small handwritten core can still depend on:

- Large, security-sensitive transitive dependencies.
- Multiple protocol implementations and migration utilities.
- Separate repositories containing functionally mandatory logic.
- An increasing platform and configuration test matrix.
- External brokers, credential services and installation machinery.

The cost of maintaining the complete deployed system matters more than the physical location of code.

Keep dependency auditing, explicit admission, disabled-feature tests and mandatory review thresholds. Treat LOC as a review signal until measured. Track operational components, privileged interfaces, externally maintained contracts and supported combinations alongside it.

### Medium  -  The research ledger needs tighter evidence classification

**References:** `RESEARCH.md:5,25–29,41–51,89–94,128`; ADR-0001:13,50.

Independent checks support the scale and historical growth figures. I recomputed the preserved monthly dataset totals:

- **92,478** commits.
- **12,803,981** insertions.
- **6,526,637** deletions.
- Endpoint **5,422,869** source-classified physical lines.

Those numbers do not establish mandatory execution-path cost, unavoidable complexity or causation. Repository-wide comparisons against an unimplemented `<10K` core exclude a large portion of the proposed product and are not a defensible efficiency ratio.

Other corrections:

- The preserved accounting handoff reports **NULL or zero** actual charges, not necessarily literal `0.0` on every row as asserted in `RESEARCH.md:43`.
- It distinguishes **187 unpriced `:floor` calls**, including 167 explicitly unknown and 20 NULL-status auxiliary calls. The former alone is incomplete accounting evidence.
- The older saved baseline and later reported fleet totals are snapshots from different times. The later spend and call-count figures (`[redacted]`) were not independently reproduced from the preserved baseline reviewed here.
- The 2,269-byte prompt measurement is configuration-dependent. The same ledger records materially different one-character identity results. Do not describe that number as a universal immutable lower bound.
- The preserved UI-change investigation does not establish accidental configuration drift.
- The repeated assertion that peer failures “prove” a broad architecture is wrong should generally be narrowed to the particular failure mode observed.

### Low  -  Documentation still contains stale mechanism commitments

`README.md:11,23`, `ARCHITECTURE.md:79,97,130`, ADR-0001:44–46 and ADR-0002:41 continue to describe single-binary or specific JSONL storage arrangements despite the later two-binary and mechanism-agnostic decisions.

The relationship notes partly acknowledge the supersession. The active README and architecture should present the current contract without requiring readers to reconstruct precedence.

---

## 4. Academic evidence review

I independently retrieved the eleven cited academic/tool sources. The three 2026 preprints exist with the stated titles and versions. I found no basis for alleging fabricated citations.

The larger issue is **transfer of evidence between domains**.

| Source | Assessment |
|---|---|
| ALICE/BOB, OSDI 2014 | Supports filesystem-specific persistence testing. Its six-file-system Linux investigation does not establish APFS or ZFS behavior. |
| FSCQ, SOSP 2015 | Supports explicit crash specifications. Informal documentation does not inherit FSCQ’s machine-checked guarantees. |
| Coz, SOSP 2015 | Supports causal throughput and latency profiling, not energy measurement. The upstream README confirms the private macOS `kperf` and privilege/SIP caveat. |
| WiscKey, FAST 2016 | Supports key/value separation as an experimental hypothesis in SSD-oriented LSM storage. It does **not** directly validate blob separation for honk-core’s append-only transcript workload.[3] |
| Yggdrasil, OSDI 2016 | Supports crash-refinement reasoning and automated verification. Attractive optional research, not a Phase 1 requirement. |
| CrashMonkey/ACE, OSDI 2018 | Supports bounded small-workload crash exploration. The original work found 24 of 26 studied reported bugs, not a universal three-operation guarantee.[4] |
| Beldi, OSDI 2020 | Supports durable logging and transactional workflow mechanisms under controlled serverless assumptions; not exactly-once effects for arbitrary third-party tools. |
| SGLang, NeurIPS 2024 | Publication and RadixAttention confirmed. Runtime KV reuse is established; equivalent remote-provider cache behavior or lower Honk energy is not.[7] |
| AgentRewind, arXiv:2608.14380v1 | Supports aligned context and controlled-environment checkpoints. It does not establish reversibility of uncontrolled external mutations.[8] |
| EIR/LACUNA/VESTIGE, arXiv:2609.32687v2 | The 100% versus 0% result concerns affected synthetic recall steps, not general agent correctness. The explicit dependency invariant is reasonable.[5] |
| Permission to Retry, arXiv:2610.31916v1 | Strongest directly relevant preprint. Its 42/42 result per host includes 21 completions, 15 denials and six unknown outcomes retaining reservations. It supports safe uncertainty, not 42 successful completions or universal recovery guarantees.[6] |

The academic work supports preserving the research backlog and adopting specific safety invariants. It does not justify committing to all proposed experiments or architecture mechanisms.

---

## 5. ADR-by-ADR disposition

| ADR | Verdict | Rationale |
|---|---|---|
| **0001  -  Original minimal harness** | **Reconsider** | Uphold the independent blank client experiment and rejection of a Hermes parity fork. The full replacement harness and Rust progression are premature without a composition alternative and representative task evidence. |
| **0002  -  Five-axis specialists and host nodes** | **Reconsider** | Separating identity, state, execution, model and host is useful. A persistent distributed node, replay protocol, capability router and DAG runner are not demonstrated necessities. |
| **0003  -  Lease, delivery and accounting boundaries** | **Uphold** | The corrections concerning coordinator enforcement, uncertain effects, idle resource costs and nullable billing are sound. Real implementations must enforce stale-owner exclusion and durable deduplication. |
| **0004  -  Hermes Zero and recording proxy** | **Amend** | Excellent diagnostic foundation, but requires isolation preflight, eligible idle controls, explicit task oracles, stage-appropriate metric availability and a falsifiable investment gate. |
| **0005  -  Complexity and admission controls** | **Amend** | Retain external-first admission, strict configuration, dependency audits, explicit context transforms and mechanical safety tests. Revisit arbitrary hard LOC ceilings and measure whole-system ownership. |
| **0006  -  Native primitives, budgets, binary topology** | **Amend** | Native implementations, independent resource metrics, conservative reservations and execution-policy separation are justified. Make the second binary conditional on a proven node requirement and define the authoritative budget lifecycle. |
| **0007  -  Storage, recovery and provenance** | **Amend** | Strongest safety contract alongside ADR-0003. Distinguish restored data from restored authority, protect in-progress blob publication, and make additional storage candidates conditional on evidence. |

**No ADR needs wholesale rejection.** The principal correction is reducing speculative scope while strengthening the few guarantees whose failure would have real consequences.

---

## 6. What actually blocks S0?

### Before executing S0

1. **Verified containment:** credential-free process environment, dedicated mock/sink access, protected-target restrictions, negative isolation tests, safe capture policy.
2. **Defined experimental contract:** exact fixtures, mandatory assertions, cold/warm definitions, task boundaries, arm compatibility and unavailable metric handling.
3. **Valid warming control:** an eligible positive control, lifecycle observation and TTL-derived observation horizon.

### Before freezing S0 findings or using them to justify development

4. Distinguish proxy-observed behavior from native provider behavior. The pinned Hermes `agent/agent_runtime_helpers.py:1328–1378` contains hostname-dependent cache logic; replacing the endpoint with loopback can itself change behavior.
5. Freeze the decision rule and include the optimized existing workflow as a real competing solution.
6. Report S0 provider-settled billing and real billed tokens as **not applicable**, not measured zeros. Synthetic mock usage verifies parser behavior only.

### Before S1

- Verify route, endpoint, service tier and every charge component.
- Enforce exclusive proxy-mediated egress and durable conservative reservations.
- Preserve unresolved liabilities across restart.
- Obtain explicit paid-stage approval.

### Before Phase 1 and later

- Resolve stale-copy authority and shared-budget ownership.
- Test representative work before expanding the product.
- Select persistence through a conditional comparison, not a mandatory research program.
- Verify native sandbox capabilities before promising equivalence.
- Introduce persistent host services only after simpler execution demonstrably falls short.

### Explicitly deferred

Rust versus Go, lock-free storage, segmented logs, formal verification, compiler specialization, Apple Container, native versus web client, shared-prefix optimization, automatic routing and distributed orchestration **do not block S0**.

---

## 7. Independent verification performed

| Check | Result |
|---|---|
| Tracked repository contents | All 15 tracked files loaded and reviewed, including seven accepted ADRs |
| Current HEAD and remote | Local HEAD, `origin/main`, `git ls-remote` and `gh api` agree |
| Recent corrective diff | Reviewed `5423b927…` through `275316459…`: nine files, +27/−21 |
| Strict ADR validation | Passed: `ok: 7 records in ADR` |
| Whitespace validation | `git diff --check` passed |
| Preserved local investigations | Loaded 56 report, baseline, audit, verification and experiment artifacts, with focused review of consequential findings |
| Hermes stock source | Confirmed pinned SHA `2d275bd138eeab50b638125b3610450493702e48`; inspected routing, cost, parser, cache and gateway lifecycle source |
| Git-history evidence | Recomputed monthly totals and endpoint source counts |
| Upstream records | Independently retrieved Hermes PR #106742 and selected Codex, T3 Code, Goose, Claude Code and OpenCode issue/PR records |
| Academic evidence | Eleven cited primary sources retrieved; SGLang proceedings separately confirmed |
| Provider evidence | OpenRouter routing, usage-accounting documentation and specified DeepSeek model page retrieved |
| Worktree | Clean; no repository modifications or commits |

**Not verified:** actual honk-core runtime, performance, spending enforcement, isolation, energy consumption, durability or crash recovery. No implementation or executable honk-core test suite exists at this HEAD. I did not access live production databases, call inference providers, run paid experiments, or manipulate fleet services.

---

## Final recommendation

**Proceed with an honest experiment, not a predetermined replacement.**

The strongest near-term product is a small, deterministic, auditable inference utility that can coexist with the existing fleet. Establish whether that delivers most of the benefit before accepting responsibility for a general-purpose agent runtime.

The most valuable existing decisions are conservative accounting, explicit routing, no hidden inference, uncertainty-preserving recovery and strict execution boundaries. Preserve those. Question everything else until representative completed-work measurements justify it.

**Discovery can close as a research baseline. Architecture selection should remain conditional.**

### Sources

1. [OpenRouter  -  Provider Routing](https://openrouter.ai/docs/guides/routing/provider-selection)
2. [OpenRouter  -  Usage Accounting](https://openrouter.ai/docs/cookbook/administration/usage-accounting)
3. [WiscKey  -  FAST 2016](https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu)
4. [CrashMonkey/ACE  -  OSDI 2018](https://www.usenix.org/system/files/osdi18-mohan.pdf)
5. [Execution Information Requirements  -  arXiv:2609.32687](https://arxiv.org/abs/2609.32687)
6. [Permission to Retry  -  arXiv:2610.31916](https://arxiv.org/abs/2610.31916)
7. [SGLang  -  NeurIPS 2024](https://proceedings.neurips.cc/paper_files/paper/2024/hash/724be4472168f31ba1c9ac630f15dec8-Abstract.html)
8. [AgentRewind  -  arXiv:2608.14380](https://arxiv.org/abs/2608.14380)
9. [ALICE/BOB](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai) · [FSCQ](https://adam.chlipala.net/papers/FscqSOSP15/) · [Yggdrasil](https://www.usenix.org/conference/osdi16/technical-sessions/presentation/sigurbjarnarson) · [Beldi](https://www.usenix.org/conference/osdi20/presentation/zhang-haoran)
10. [Coz upstream implementation and platform notes](https://github.com/plasma-umass/coz) · [SQLite rollback-journal locking and recovery](https://www.sqlite.org/lockingv3.html)

**Transcript:** Tilde is installed. The completed public subagent transcript needs to be opened by the parent after this response has been recorded; I cannot open a completed transcript of my own still-running review. No private reasoning should be exported.

### Sanitized Execution Trace (`deleg_3c521df5/task-0.log`)
```text
=== Hermes subagent live transcript ===
delegation: deleg_3c521df5   task: 0
goal: Review: Perform a comprehensive adversarial architecture and product review of…
started: 2026-12-19 21:43:20
(append-only; streams while the subagent runs  -  tail -f me)
========================================
21:43:20 user     | kickoff: Review: Perform a comprehensive adversarial architecture and product review of… | context: Act as an independent senior reviewer. Thoroughly review the work presented in the conversation excerpt provided in your context: investigate any code, pull request, branch, commit, documentation, design, or other artifact it references (open the PR, read the diff, run the code or tests where feasible) rather than judging from the excerpt alone. Produce a full, structured review: what the work does, whether it is correct and complete, concrete defects or risks found (with file/line references wh …(+20639 chars)
21:43:20 start    | Review: Perform a comprehensive adversarial architecture and product review of…
21:43:26 tool     | -> terminal(pwd + 4 commands)
21:43:27 result   | terminal ok 0.7s: {"output": "$HOME/Hermes Projects/honk-industries/honk-core/.worktrees/subagent-sa-0-7f521ca4\n## hermes-subagent/subagent-sa-0-7f521ca4\n.gitignore\nADR/0001-original-minimal-harness-over-hermes-reimplementation.md\nADR/0002-decoupled-five-axis-specialist-and-node-architecture.md\nADR/0003-lease-enforcement-delivery-semantics-and-accounting-boundaries.md\nADR/0004-phase0-hermes-zero-control …(+1622 chars)
21:43:27 tool     | -> skill_view(architecture-decisions)
21:43:27 tool     | -> skill_view(grounded-citations)
21:43:27 tool     | -> skill_view(requesting-code-review)
21:43:27 tool     | -> skill_view(github)
21:43:27 result   | skill_view ok 0.1s: {"success": true, "name": "grounded-citations", "description": "Ground answers and documents in cited, verifiable sources.", "tags": ["Research", "Citations", "Grounding", "Sources", "Web", "Reports"], "related_skills": ["arxiv", "pdf", "reddit-reading", "rss-feeds", "youtube-content"], "content": "---\nname: grounded-citations\ndescription: \"Ground answers and documents in cited, verifiable sour …(+16555 chars)
21:43:27 result   | skill_view ok 0.1s: {"success": true, "name": "requesting-code-review", "description": "Pre-commit review: security scan, quality gates, auto-fix.", "tags": ["code-review", "security", "verification", "quality", "pre-commit", "auto-fix"], "related_skills": ["subagent-driven-development", "test-driven-development", "github"], "content": "---\nname: requesting-code-review\ndescription: \"Pre-commit review: security sca …(+9670 chars)
21:43:27 result   | skill_view ok 0.1s: {"success": true, "name": "github", "description": "GitHub via gh CLI: PRs, issues, reviews, repos, auth.", "tags": ["github", "gh", "git", "pull-requests", "issues", "code-review", "repos", "auth", "ci"], "related_skills": ["codebase-inspection", "requesting-code-review"], "content": "---\nname: github\ndescription: \"GitHub via gh CLI: PRs, issues, reviews, repos, auth.\"\nversion: 2.0.0\nauthor …(+3672 chars)
21:43:27 result   | skill_view ok 0.1s: {"success": true, "name": "architecture-decisions", "description": "Preserve architectural rationale as ADRs across projects.", "tags": ["adr", "architecture", "decisions", "rationale", "documentation"], "related_skills": ["plan", "design-driven-implementation", "requesting-code-review"], "content": "---\nname: architecture-decisions\ndescription: \"Preserve architectural rationale as ADRs across  …(+10976 chars)
21:43:31 tool     | -> execute_code(from hermes_tools import * import concurrent.futures as cf files=terminal('git ls-files')['output'].splitlines() + 4 commands)
21:43:32 result   | execute_code ok 0.8s: {"status": "success", "output": "[('.gitignore', 453), ('ADR/0001-original-minimal-harness-over-hermes-reimplementation.md', 8843), ('ADR/0002-decoupled-five-axis-specialist-and-node-architecture.md', 6605), ('ADR/0003-lease-enforcement-delivery-semantics-and-accounting-boundaries.md', 6326), ('ADR/0004-phase0-hermes-zero-control-and-loopback-proxy-benchmark.md', 6557), ('ADR/0005-structural-compl …(+50614 chars)
21:43:37 tool     | -> execute_code(import re, os urls=re.findall(r'https://[^`]+',docs[files[14]].split('194|')[1]) + 8 commands)
21:43:38 result   | execute_code ok 0.9s: {"status": "success", "output": "[(1, 'https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai'), (2, 'https://adam.chlipala.net/papers/FscqSOSP15/'), (3, 'https://github.com/plasma-umass/coz'), (4, 'https://www.usenix.org/conference/fast16/technical-sessions/presentation/lu'), (5, 'https://www.usenix.org/conference/osdi16/technical-sessions/presentation/sigurbjarnarson'),  …(+37464 chars)
21:43:41 tool     | -> execute_code(print(read_file(paths[6]+'reports')['content']) + 2 commands)
21:43:42 result   | execute_code ok 0.4s: {"status": "success", "output": "$HOME/Hermes Projects/honk-industries/fleet-optimization-2026-12-18/reports: 7 entries (0 dirs, 7 other). size mtime name\n 12922 2026-12-19 19:17 FINAL-SUMMARY.md\n 26445 2026-12-19 19:08 aux-fallback-remediation.md\n 1419 2026-12-18 21:36 prompt-opt-out-investigation.md\n 2245 2026-12-18 21:32 s0_auth_and_transport_checks.json\n 15138 2026-12-18 21:26 s0_l1 …(+29421 chars)
21:43:49 tool     | -> execute_code(for j,p in enumerate(probes): try: z=p.result()['results'][0] + 7 commands)
21:43:50 result   | execute_code ok 0.7s: {"status": "success", "output": "1 All File Systems Are Not Created Equal: On the Complexity of Crafting Crash-Consistent Applications | USENIX \n\n[Back to USENIX](https://www.usenix.org/)\n\n# All File Systems Are Not Created Equal: On the Complexity of Crafting Crash-Consistent Applications\n\nThursday, August 7, 2014 - 2:45pm\n\nAuthors:\n\nThanumalayan Sankaranarayana Pillai, Vijay Chidambara …(+47567 chars)
21:43:55 tool     | -> execute_code(show(5,6,7))
21:43:55 result   | execute_code ok 0.4s: {"status": "success", "output": "ADR/0005-structural-complexity-controls-and-core-admission-policy.md 1|# ADR-0005: Structural Complexity Controls and Core Admission Policy\n2|\n3|- Status: accepted\n4|- Date: 2026-12-19\n5|- Deciders: Sein\n6|- Supersedes: none\n7|- Superseded by: none\n8|\n9|## Context and problem\n10|\n11|Independently validated git-history and primary-record forensics of stock …(+47147 chars)
21:44:03 tool     | -> terminal(git --no-optional-locks rev-parse HEAD origin/main + 6 commands)
21:44:04 result   | terminal ok 0.5s: {"output": "275316459ca6b7c907a54f18d70647ebe84e582d\n275316459ca6b7c907a54f18d70647ebe84e582d\nok: 7 records in ADR\ngithub.com\n ✓ Logged in to github.com account <github-user> (keyring)\n - Active account: true\n - Git operations protocol: https\n - Token: <redacted-token>\n - Token scopes: 'admin:org', 'gist', 'repo', 'workflow'\n2d275bd138eeab50b638125b3610450493702e48\ntrue" …(+32 chars)
21:44:04 tool     | -> skill_view(arxiv)
21:44:04 tool     | -> skill_view(verification-before-completion)
21:44:04 tool     | -> skill_view(github → references/code-review.md)
21:44:04 result   | skill_view ok 0.2s: {"success": true, "name": "arxiv", "description": "Search arXiv papers by keyword, author, category, or ID.", "tags": ["Research", "Arxiv", "Papers", "Academic", "Science", "API"], "related_skills": ["pdf"], "content": "---\nname: arxiv\ndescription: \"Search arXiv papers by keyword, author, category, or ID.\"\nversion: 1.0.0\nauthor: Hermes Agent\nlicense: MIT\nplatforms: [linux, macos, windows]\ …(+11260 chars)
21:44:04 result   | skill_view ok 0.2s: {"success": true, "name": "github", "file": "references/code-review.md", "content": "# GitHub Code Review\n\nPerform code reviews on local changes before pushing, or review open PRs on GitHub. Most of this skill uses plain `git`  -  the `gh`/`curl` split only matters for PR-level interactions.\n\n## Prerequisites\n\n- Authenticated with GitHub (see `github-auth` skill)\n- Inside a git repository\n\n …(+13656 chars)
21:44:04 result   | skill_view ok 0.3s: {"success": true, "name": "verification-before-completion", "description": "Use before claiming complete, committing, or opening a PR.", "tags": [], "related_skills": [], "content": "---\nname: verification-before-completion\ndescription: Use before claiming complete, committing, or opening a PR.\n---\n\n# Verification Before Completion\n\n## Overview\n\n**Core principle:** Evidence before claims, …(+10892 chars)
21:44:17 tool     | -> execute_code(queries=['NousResearch/hermes-agent/pulls/106742','openai/codex/issues/31433','pingdotgg/t3code/issues/54895','aaif-goose/goose/issues/8064','anthropics/claude-code/issues/81843','anomalyco/opencode/issues/56282'] + 8 co …(+6 chars))
21:44:18 result   | execute_code ok 1.0s: {"status": "success", "output": "1 \n\nWe present the first comprehensive study of applicationlevel crash-consistency protocols built atop modern file systems. We find that applications use complex update protocols to persist state, and that the correctness of these protocols is highly dependent on subtle behaviors of the underlying file system, which we term _persistence properties_. We develop a …(+36506 chars)
21:44:29 tool     | -> execute_code(import csv monthly=list(csv.DictReader(l.split('|',1)[1] for l in local[10].splitlines() if '|' in l)) + 9 commands)
21:44:29 result   | execute_code ERROR 0.5s: {"status": "error", "output": "{'commits_total': 92478, 'insertions_all': 12803981, 'deletions_all': 6526637} {'month': '2026-12', 'commits_total': '11858', 'commits_nonmerge': '11444', 'commits_merge': '414', 'commits_by_committer_month': '12851', 'insertions_all': '1266466', 'deletions_all': '476775', 'files_changed_all': '45836', 'insertions_source': '1198952', 'deletions_source': '439535', 'so …(+1614 chars)
21:44:37 tool     | -> execute_code(print([str(q.result())[:550] for q in checks]) + 6 commands)
21:44:39 result   | execute_code ok 1.2s: {"status": "success", "output": "['{\\'output\\': \\'[\"https://github.com/NousResearch/hermes-agent/pull/106742\",\"Unified gateway runtime: one gateway owns every local session (classic CLI, TUI, Desktop, API, ACP, bots, cron)\",\"closed\",\"eb75627faf532fa6ffbdae59a0d14b0b385fc780\",\"# Unified gateway runtime: one gateway owns every local session\\\\\\\\n\\\\\\\\n**Merged Oct 14, 2026** as `eb …(+11725 chars)
21:44:46 tool     | -> execute_code(checks=[pool.submit(terminal,'gh api repos/'+q+''' --jq '[.html_url,.title,.state,.body[:400]]' ''') for q in queries[1:]] + 9 commands)
21:44:56 result   | execute_code ok 9.8s: {"status": "success", "output": "[{'output': '[\"https://github.com/openai/codex/issues/31433\",\"Codex leaves valid rollout files unindexed in state DB and lacks supported reindex repair\",\"open\",\"### What version of Codex CLI is running?\\\\n\\\\n`codex-cli 0.142.5`\\\\n\\\\n### What platform is your computer?\\\\n\\\\nWindows 11 Pro, x64, OS build `10.0.26200`, locale `de-DE`.\\\\n\\\\nCodex …(+37297 chars)
21:45:03 tool     | -> execute_code(print(ex[4]['content'].split('**macOS Note**')[1][:400]) + 8 commands)
21:45:05 result   | execute_code ok 1.6s: {"status": "success", "output": ": The macOS port uses Apple's private kperf framework for sampling.\nThis requires either running with elevated privileges or adjusting System Integrity\nProtection settings. The kperf API is undocumented and may change in future macOS versions.\n\n## Libraries/Wrappers\n\nBy default, Coz works for C, C++, and Rust programs. It has been ported or\nhas wrappers for  …(+10073 chars)
21:45:14 tool     | -> execute_code(more=[] for d in ['baseline','delegations','benchmarks','rollback','prototypes']: folder=paths[6]+d+'/' + 8 commands)
21:45:16 result   | execute_code ok 1.6s: {"status": "success", "output": "control_manifest_v2.json 24123\n\nfacts.json 5110\n\nfacts_v2.json 1507\n38| \"unknown_calls\": 167,\nfleet_config_snapshot.json 42511\n\nlive_rollup_v2.json 33039\n18| \"unknown_calls\": 167,\n396| \"unknown_calls\": 0,\nmini_ledger_reconciled.json 1724\n\ndiagnostics-honk-characterization.md 21126\n\ngepa-experimental-design.md 21178\n14|- 167 gemini-helium:floor …(+8830 chars)
21:45:21 tool     | -> execute_code(print(read_file(root+'agent/agent_runtime_helpers.py',offset=1314,limit=58)['content']) + 9 commands)
21:45:21 result   | execute_code ok 0.6s: {"status": "success", "output": "1314| eff_model = (model if model is not None else agent.model) or \"\"\n1315| if eff_provider.strip().lower() == \"moa\":\n1316| return _moa_aggregator_cache_policy(agent, eff_model)\n1317| if isinstance(eff_model, dict):\n1318| eff_model = eff_model.get('model') or eff_model.get('default') or ''\n1319| eff_model = eff_model if isinstance(eff_model, str) else str( …(+16271 chars)
21:45:32 tool     | -> execute_code(print(read_file(root+'agent/agent_runtime_helpers.py',offset=1371,limit=30)['content']) + 7 commands)
21:45:33 result   | execute_code ok 1.4s: {"status": "success", "output": "1371| from agent.prompt_caching import learned_or_catalog_markers # learned use, then a catalog route's rates\n1372| if eff_api_mode == \"chat_completions\" and (catalog := learned_or_catalog_markers(\n1373| eff_provider, eff_base_url, eff_model, getattr(agent, \"api_key\", \"\") or \"\")) is not None:\n1374| return catalog, False\n1375| # Envelope layout is OpenAI …(+5421 chars)
21:45:39 tool     | -> execute_code(warm=allread(root+'agent/prompt_cache_lifecycle/warmer.py') + 5 commands)
21:45:39 result   | execute_code ok 0.8s: {"status": "success", "output": "27| human_paced,\n58|def cache_warming_delay_s(ttl_s: float) -> Optional[float]:\n59| \"\"\"Refresh at 5/6 of the TTL (5m -> 250 s, 30m -> 25 min, 1h -> 50 min) while keeping at least ten\n62| if ttl_s <= 10:\n64| return max(1.0, min(ttl_s * 5 / 6, ttl_s - 10))\n71| from agent.prompt_caching import TTL_SECONDS\n74| ttl_s = TTL_SECONDS.get(getattr(window, \"tier\",  …(+5248 chars)
21:45:51 tool     | -> read_file(edge.py L37-58)
21:45:51 tool     | -> read_file(warmer.py L402-417)
21:45:51 result   | read_file ok 0.1s: {"content": "402| if not replay_cap_honoured(client, api_kwargs, getattr(agent, \"model\", \"\"), api_mode):\n403| return None, \"the client cannot bound the replay's output cap\"\n404| return client, None\n405|\n406| def end_turn(self) -> None:\n407| \"\"\"The turn settled: a machine session stops warming (its next request is a guess nobody\n408| is about to make); a chat a person types into keep …(+566 chars)
21:45:51 result   | read_file ok 0.1s: {"content": "37|\n38|\n39|def human_paced(agent: Any) -> bool:\n40| \"\"\"A chat a person types into (CLI, TUI, Desktop, messaging). Subagents, side agents (/bg),\n41| forks (/btw) and machine-paced sources (cron, one-shots, the API server, ...) are not.\"\"\"\n42| from agent.prompt_caching import MACHINE_PACED_SOURCES\n43| from agent.session_source import session_source_for\n44|\n45| if int(getat …(+908 chars)
21:45:51 tool     | -> terminal(git --no-optional-locks status --porcelain + 2 commands)
21:45:51 result   | terminal ok 0.1s: {"output": "275316459ca6b7c907a54f18d70647ebe84e582d", "exit_code": 0, "error": null}
21:46:17 assistant| # Independent adversarial review  -  honk-core **Verdict: Conditional GO for a narrowed, corrected Stage S0. NO-GO for treating the accepted architecture as proven or authorizing Phase 1 as currently scoped.** Reviewed HEAD `275316459ca6b7c907a54f18d70647ebe84e582d`, matching `origin/main`, remote HEAD, and GitHub API. The project has identified genuine problems: incomplete inference accounting, unnecessary inference, unreliable routing controls, shared stateful resources, and excessive mandatory runtime machinery. A minimal independent inference client is a credible response. **The evidence doe …(+3381 chars)
21:46:37 assistant| independent client materially improves single-call execution. 2. A bounded independent agent loop improves representative completed tasks. 3. Remote orchestration solves measured operational problems that one-shot execution cannot. Test the first in S0/S1. Move a small representative-workload experiment ahead of committing to the latter two. ### High 2  -  The proposed idle experiment can miss warming by construction **References:** `BENCHMARK.md:13,32–33,65,82`; `HANDOFF.md:49–53,76–80`; pinned Hermes source. I independently inspected the pinned Hermes source. There are three relevant condition …(+3385 chars)
21:46:58 assistant| sanitized configuration; retain only necessary capture fields. This is the most important actual **execution blocker** for S0. ### High 4  -  Independent backup restoration can resurrect spending and execution authority **References:** ADR-0007:45–56; ADR-0006:52–54; `PRD.md:30–33`; `ARCHITECTURE.md:116–133`. The specification simultaneously requires: 1. Independent resumption from a copied or backed-up thread. 2. Atomic hierarchical budget conservation. 3. At-most-once coordinator execution. 4. Preservation of external effects and uncertain reservations. Consider this sequence: - A verified bac …(+3376 chars)
21:47:19 assistant| liability must not silently restore spendable capacity under an unchanged hard cap. `usage.cost` is appropriate evidence of the amount charged to the OpenRouter account.[2] A client and proxy reading the same field, however, demonstrate **capture agreement**, not independent provider-invoice reconciliation. **Minimum correction:** Require a verified bounded route and request class, a durable reservation record before forwarding, and fail-closed recovery. Distinguish client-request count, provider-observed generation count, captured account charge and independently reconciled billing. The propo …(+3381 chars)
21:47:38 assistant| and subprocess expectations under a restrictive capability model is a substantial portability question. Keep the behavioral policy portable, but publish a capability matrix for each backend. Unsupported combinations should refuse execution. Never interpret worktree scope, tool permission checks, or a separate binary as equivalent to process confinement. The preserved `hermes-worker-confinement.md` investigation supports the existing rejection of silent host fallback and unverified container security. It does not establish that every proposed native backend is feasible. ### Medium  -  Energy acco …(+3390 chars)
21:47:59 assistant| . - [Goose #8064](https://github.com/aaif-goose/goose/pull/8064) documents dependency and verifier problems; the project replaced its verifier rather than establishing that all in-process verification is necessarily untenable. Start with the least operationally complicated implementation meeting the actual durability contract. A local single-writer rollback-journal SQLite control is reasonable; its hot-journal recovery behavior must remain distinct from side-effect-free inspection. Preserve the custom log as a credible challenger. Require segmented storage or lock-free DAG experiments only if  …(+3387 chars)
21:48:18 assistant| to reconstruct precedence. --- ## 4. Academic evidence review I independently retrieved the eleven cited academic/tool sources. The three 2026 preprints exist with the stated titles and versions. I found no basis for alleging fabricated citations. The larger issue is **transfer of evidence between domains**. | Source | Assessment | |---|---| | ALICE/BOB, OSDI 2014 | Supports filesystem-specific persistence testing. Its six-file-system Linux investigation does not establish APFS or ZFS behavior. | | FSCQ, SOSP 2015 | Supports explicit crash specifications. Informal documentation does not inheri …(+3393 chars)
21:48:37 assistant| primitives, budgets, binary topology** | **Amend** | Native implementations, independent resource metrics, conservative reservations and execution-policy separation are justified. Make the second binary conditional on a proven node requirement and define the authoritative budget lifecycle. | | **0007  -  Storage, recovery and provenance** | **Amend** | Strongest safety contract alongside ADR-0003. Distinguish restored data from restored authority, protect in-progress blob publication, and make additional storage candidates conditional on evidence. | **No ADR needs wholesale rejection.** The prin …(+3389 chars)
21:48:49 think    | # Independent adversarial review  -  honk-core
21:48:49 assistant| modifications or commits | **Not verified:** actual honk-core runtime, performance, spending enforcement, isolation, energy consumption, durability or crash recovery. No implementation or executable honk-core test suite exists at this HEAD. I did not access live production databases, call inference providers, run paid experiments, or manipulate fleet services. --- ## Final recommendation **Proceed with an honest experiment, not a predetermined replacement.** The strongest near-term product is a small, deterministic, auditable inference utility that can coexist with the existing fleet. Establis …(+2029 chars)
21:48:49 final    | status=completed duration=328.28s summary: # Independent adversarial review  -  honk-core **Verdict: Conditional GO for a narrowed, corrected Stage S0. NO-GO for treating the accepted architecture as proven or authorizing Phase 1 as currently scoped.** Reviewed HEAD `275316459ca6b7c907a54f18d70647ebe84e582d`, matching `origin/main`, remote HEAD, and GitHub API. The project has identified genuine problems: incomplete inference accounting, unn …(+97 chars)
21:48:49 final    | end status=completed exit_reason=completed
```
