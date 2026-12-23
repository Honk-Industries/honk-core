# Skein Phase 0 Benchmark Methodology

Controlled comparison methodology anchoring **Hermes Zero** as the experimental control to replace all unmeasured runtime assumptions with empirical wire, resource, and billing evidence before Phase 1 implementation begins.

**Optimization objective:** See `PRD.md` §1 (optimize for correctly completed work across independently reported dollar cost `USD`, client energy `J`, and elapsed time `s`, never collapsed into one score; correctness is a hard constraint).

---

## 1. Separated Experimental Tracks & Competing Arms

An independent native Honk Industries harness (`skein`) is an **explicit owner product requirement** (`PRD.md`, `ADR-0001`). Benchmarks do **not** treat product existence as contingent on Hermes performing poorly; instead, they separate three independently falsifiable engineering tracks so empirical evidence determines **implementation mechanisms, language, storage, daemon necessity, and optimization defaults**:

- **Experiment A (Blank single-call client, S0-S1):** Measures single-call inference wire conservation, billing ground truth, runtime overhead, containment, and idle activity (`CR-0` vs `H0-Py`/`H0-CLI` vs `H-Stock`/`H-Prod`/siblings).
- **Experiment B (Bounded multi-tool agent, S2-S3 & Phase 1-2):** Measures end-to-end completed representative tasks (coding/audit/research/specialist steps), competing against **optimized Hermes (`H-Prod`)** and **selective composition** (minimal inference/router CLI composed with existing deterministic scripts/specialists). **Updated by `ADR-0008`:** starts at M1 with real tasks. Prefer time-travel tasks (the commit before a known fix, judged by the test that shipped with it), the same model and route in every arm, and Skein against itself first to measure noise. Compare small and large models as separate arms. **This is the test of Skein's central hypothesis**, that it completes more work correctly per dollar, per joule and per second. It has not been run.
- **Experiment C (Distributed & stateful execution, only if commands over ssh prove inadequate):** Evaluates whether persistent `skein-node` daemons and shared coordinator leases outperform one-shot remote execution and private per-run MCP processes on disconnect-safe jobs and shared-resource workloads.

| Arm ID | Role | Runtime & Configuration |
|---|---|---|
| **`H0-Py` / `H0-CLI`** | **Primary Blank Control (Hermes Zero)** | Stock Hermes (`2d275bd138eeab50b638125b3610450493702e48`, full SHA to avoid tag ambiguity) in an isolated scratch `HERMES_HOME`: empty memory/skills/tools/MCP, `prompt_caching.cache_ttl: "off"`, response cache off, lazy installs off, single pinned route. Tested via both direct Python `AIAgent(platform=None, skip_context_files=True, session_db=None)` (`H0-Py`) and `hermes chat -Q` (`H0-CLI`). |
| **`CR-0`** | **Clean-Room Tier 0 Foundation** | Independent ~250 LOC zero-dependency Python 3 stdlib stateless runner (`http.client` + `json`), 0 B default system prompt, explicit route pin (`allow_fallbacks: false`), inline `usage.cost` capture. (Experimental foundation, not the final product; superseded by native `skein` in Phase 1+.) |
| **`H-Stock`** | Stock Hermes Baseline | Fresh isolated `HERMES_HOME` with untouched default config and pinned route only. |
| **`H-Prod` / `Comp-0`** | **Competing Production & Composition Baselines** | `H-Prod`: read-only sanitized snapshot of optimized Honk production config (zero writes to live state). `Comp-0` (Exp B): selective composition pairing the minimal inference utility with existing deterministic specialist scripts. |
| **`Ref-Pi` / `Ref-OC` / `Ref-Codex`** | Secondary External References | Locally installed `pi` v0.84.2 (`--tools ""` and default 4 tools), `opencode` v1.18.21 (`OPENCODE_DISABLE_AUTOCOMPACT=1`), and `codex` v0.174.0 (where compatible with OpenAI-compatible/OpenRouter route; incompatibility recorded explicitly as `N/A`, never dropped silently). |

---

## 2. Uniform Measurement Architecture

### Loopback Recording Proxy (`127.0.0.1`)
All arms point their inference base URL to a local loopback proxy (`127.0.0.1:<port>`):
- **Stage S0 (strictly offline mock only):** `mock_server.py` serves deterministic local mock responses only and contains **no live-provider forwarder or outbound client code**. Live OpenRouter forwarding and the hard USD spending circuit breaker are deferred until Stage S1 (`proxy.py`) so live network egress is structurally absent during S0.
- **Stage S1-S2 (live forwarder + durable conservative pre-dispatch spending breaker):** Adds OpenRouter forwarding with an atomic durable on-disk pre-dispatch reservation breaker (`I-6`, `I-7`) covering all billable components (input, output, cache read/write, reasoning, service-tier, request fees, excluding/bounding multi-generation server-managed tool calls) on a verified bounded route/endpoint (proxy must be the exclusive authorized provider egress path). Rejects any new request with HTTP `402` *before* forwarding if `settled_usd + in_flight_reserved_usd + candidate_max_usd > stage_cap`, reconciles against provider-settled `usage.cost` post-response, and never silently restores spendable capacity if an unresolved liability is written off. Distinguish client HTTP requests, provider-observed generations, captured `usage.cost` (capture agreement), and independently reconciled provider billing.
- **Hostname-dependent proxy caveat (`agent/agent_runtime_helpers.py:1328-1378`):** Pinned Hermes contains hostname-dependent cache logic; redirecting to `127.0.0.1` can itself change caching behavior vs native provider endpoints. Always distinguish proxy-observed behavior from native-endpoint behavior in S0/S1 reports.
- **Safe capture policy:** Use synthetic prompts and sanitized configs; strip auth headers AND retain only necessary capture fields (header stripping alone does not guarantee bodies/URLs/errors are secret-free).

### Strict S0 Containment, Negative Preflight & Valid Warming Positive Control
Arbitrary loopback-only networking is **insufficient** because a sandboxed process can still reach Honk's live local Hermes gateway, local inference servers, credential-bearing local services, or ambient IPC/keychain endpoints (and a local service outside the sandbox can egress externally).
- **Stage S0 hard containment (preflight blocker):** Execute every S0 arm inside a **credential-free isolated environment** (clean scratch `HOME`/`HERMES_HOME`/XDG, scrubbed env vars, no ambient OS keychain/IPC access), with OS network confinement permitting **ONLY the designated S0 mock port and S0 sink port** (denying all external networks AND all other loopback ports), plus OS-enforced protected-target immutability (not relying solely on post-hoc directory hashes, which miss transient mutations).
- **Mandatory negative containment tests (before admitting any real arm):** Verify that an unprivileged probe inside the S0 sandbox is **blocked** from (a) external internet egress, (b) unrelated local loopback ports (e.g., live Hermes gateway port), (c) ambient credential/keychain paths, and (d) writes to protected targets.
- **Valid warming positive control (reconciled from pinned Hermes source):** Pinned Hermes `agent/prompt_cache_lifecycle/edge.py:39-53` excludes finite machine-paced `-Q` runs from human-paced warming, `warmer.py:58-64,255-289,406-412` schedules refresh at `5/6` of TTL (**50 minutes** for a 1-hour default TTL per `config_defaults.py:679-683`) and cancels warming on settlement for non-human-paced runs, and `gateway/run_idle_exit.py:34` defaults unmanaged gateway exit to `600 s`. Therefore:
  - Keep **>=35 minutes (2,100 s)** as the baseline idle observation window, NOT universal proof against warming.
  - Run a **separately labeled, human-paced eligible warming positive control** with representative cache-usage metadata held past its actual TTL refresh deadline (comparing `idle_warming` enabled, disabled, and `cache_ttl: "off"`), recording lifecycle, timer eligibility, and gateway exit separately. If the positive control never warms, classify the warming experiment explicitly as **`inconclusive`**.
  - Note: `lsof`/`nettop`/sandbox logs are diagnostic evidence, not proof that every transient attempted socket was sampled.

---

## 3. Ten Mandatory Metrics & End-to-End Aggregation Contract

Every run records all ten metrics per arm (keeping dollar cost, client energy, and elapsed time independently reported; never collapsing them into a composite score):

1. **Inference calls:** Count decomposed into `main`, `hidden_aux`, `retries`, `delegation`, `recovery`, and `cache_warms`.
2. **Serialized prompt size:** Exact wire JSON bytes (`total`, `system`, `tools`, `messages`).
3. **Billed tokens:** `input`, `cached_input`, `cache_write`, `output`, `reasoning` from provider response `usage`.
4. **Cost & accounting accuracy:** Provider-settled `actual_cost_usd` (`usage.cost`), `cost_status`, unsettled reservation liability (if any), and **estimator drift** (`harness_reported_usd - actual_cost_usd`).
5. **Latency:** Monotonic end-to-end `wall_ms` (never summing concurrent child durations), `ttft_ms`, `upstream_rtt_ms`, and **wall-time residual** (`wall_ms - upstream_rtt_ms`; explicitly called a residual rather than pure runtime overhead when streaming, multi-call, or overlapping CPU/IO work occurs).
6. **CPU time:** Total user + system ms across client process and any spawned daemon/helper children.
7. **Memory (RSS):** Simultaneous peak RSS during turn (never summing non-simultaneous peaks across sequential/concurrent children) and steady-state idle RSS (**>=35-minute / 2,100 s** post-turn window) across client + daemon + MCP children.
8. **Disk writes & scoped side-effect-free read hygiene:** Bytes and file count written inside the isolated home directory per run, PLUS OS-enforced protected-target immutability and a **pre/post protected-target directory-tree hash & file-inventory diff** during read-only/inspection runs (noting post-hoc diffs catch lasting changes, not transient create-then-unlink activity).
9. **Idle network activity:** Attempted and completed bytes/connections and unique destination hosts during baseline idle hold and eligible warming positive control (strictly separated into **inference/provider egress**, **blocked external/loopback egress attempts**, and **OS/transport keepalives**).
10. **Energy & power telemetry (client-side):** Measured host energy in joules (`J`) across client + spawned daemon/helper children + attributable local model-server work (when comparing local inference) using platform telemetry (`proc_pid_rusage` v6 / `powermetrics` interval-weighted sampling on macOS; RAPL/PMU on FreeBSD/Linux). Every energy record MUST declare its **measurement scope** (process-level vs package vs whole-system/battery; never pooling mismatched scopes), **sample coverage %**, separate **active vs idle windows**, and explicit **`unavailable` status** when hardware/OS telemetry cannot be collected (never substituting `0 J` or extrapolating from latency). Explicitly distinguish **measured client-side energy** from **unavailable cloud-side datacenter energy** when comparing local vs cloud inference.

### End-to-End Task Aggregation & Reporting Contract
- **Task-level totals & Stage S0 `N/A` rule:** Aggregate all 10 metrics per task across main turns, auxiliary inference, cache reads/writes, retries, delegation overhead, and recovery/reconciliation steps (including failed attempts). During offline **Stage S0**, report provider-settled billing (`actual_cost_usd`) and real billed tokens strictly as **`N/A`** (synthetic mock usage verifies parser capture only, never measured zeros).
- **Verified completion accounting:** Enumerate exact prompt fixtures and mandatory per-task correctness assertions *before* executing runs. Report verified task completion (`passed / attempted`) alongside independent totals for dollar cost (`USD`), client-side energy (`J` + scope/coverage or `unavailable`), and monotonic elapsed time (`s`). Failed attempts and their consumed USD/J/s MUST remain included in end-to-end totals rather than discarded.
- **Randomization, cold/warm separation & zero/unknown handling:** Randomize arm execution order in **S0** as well as S1; separate cold process startup from warm application state explicitly. Pair comparisons at the **task level** and bootstrap-resample tasks/blocks (never treating prompt replicas as independent tasks). Never compute log-ratios over `0`, negative, or `unknown`/`unavailable` values: report exact counts and absolute deltas for zero-bounded metrics (`hidden_aux`, `retries`, blocked egress, disk writes) and mark any `unknown`/`unavailable` dimension **`indeterminate`** (fail closed).
- **Independent metric admission & native-utility fidelity (`ADR-0005`):** Admit each resource metric independently rather than building custom general-purpose profilers. On macOS without sudo, controller `time.monotonic_ns()` (wall time) and `/usr/bin/time -p -o <file>` (client + reaped-descendant CPU; one-sided centisecond floor truncation `[0, +10) ms/field`, `[0, +20) ms` total; excludes unreaped/orphaned descendants and external daemons) are sufficient for material engineering comparisons (`>= 50 ms` abs median delta & `>= ln(1.10)` symmetric log-ratio). Simultaneous multi-process peak RSS, client energy (`J`), and cumulative disk I/O are explicitly deferred when unvalidated; unsupported resource metrics MUST NOT indefinitely block separately authorized experiments (such as S1) that have validated correctness, containment, and billing/wire accounting.

---

## 4. Staged Execution Plan & Hard Budget Caps

Stages execute strictly in order; no paid stage starts without explicit owner authorization.

| Stage | Target | Workload | Budget Cap | Purpose |
|---|---|---|---|---|
| **Stage S0** | Strictly offline local mock server (`127.0.0.1`, no live forwarder) under enforced loopback-only OS network confinement | 5 deterministic prompts x 3 replicas + **>=35-minute (2,100 s)** idle hold | **$0.00** | Measure exact wire bytes, cold/warm spawn ms, CPU, peak/idle RSS, disk writes, startup/idle egress attempts (including the ~1,500 s warming window), and verify `Hermes Zero` config knobs (`idle_warming`, `cache_ttl: off`, detach behavior) with live network structurally blocked. |
| **Stage S1** | Live OpenRouter via S1 forwarder + hard USD circuit breaker (pinned `deepseek/deepseek-v4.1-flash-1214`, `provider.only` pinned, `X-OpenRouter-Cache: false`) | 10 stateless single-turn tasks x 3 replicas, interleaved randomized arm order | **$1.50 hard cap** | Introduce live-provider forwarding + spending breaker; verify live `usage.cost` & cache headers, measure runtime overhead and estimator drift across arms, confirm zero fallback escapes. |
| **Stage S2** | Live OpenRouter (same pinned route) | 3 multi-turn conversations (5 turns each, 6-minute pause between turns 3 and 4) + **>=35-minute (2,100 s)** idle hold | **$1.50 hard cap** | Measure prompt-cache behavior, compaction triggers, hidden auxiliary leaks, and post-turn idle network/RSS across the >1,500 s warming horizon. |
| **Stage S3 (M1-M2)** | Local sandboxed tools + adversarial probes | 10 deterministic 4-tool tasks + security boundary probes (`.env`/keychain read, sandboxed network exfil, malformed policy file) | **$1.00 hard cap** | Verify Phase 2-3 `skein` tool/sandbox parity against Hermes, Pi, OpenCode, and Codex. |

Total Phase 0 live budget ceiling (S0 + S1 + S2): **$3.00** (enforced pre-dispatch via conservative proxy reservations covering settled + in-flight + unsettled requests).

---

## 5. Statistical Rules & Acceptance Criteria

- **Hard correctness gate (prerequisite):** **All mandatory correctness assertions must pass** before any arm's cost, energy, or elapsed-time measurements qualify as an efficiency win (matching failures across treatment and control are never treated as a pass). Failed attempts and their full dollar, energy, and time costs remain retained in end-to-end accounting.
- **Primary comparison (qualified strictly positive metrics):** Paired log-ratio of each qualifying treatment arm against **Hermes Zero** (`H0-Py` and `H0-CLI`) with 95% bootstrap confidence intervals for strictly positive, verified metrics (`ratio < 1.0` denotes lower cost, client energy, or latency than Hermes Zero). Zero-bounded metrics (`hidden_aux`, `retries`, idle egress) use exact counts and absolute deltas; any `unknown`/`unavailable` dimension is reported as `indeterminate` (never imputed as `0` or dropped). Cost (`USD`), energy (`J`), and elapsed time (`s`) are always reported independently.
- **Claims (owner decision, 2026-12-23):** no document claims that Skein completes work for fewer dollars, joules or seconds until Experiment B supports that claim, for that metric.
- **Subscription routes (`ADR-0009`):** report money spent (`not metered`), the API-equivalent estimate (labelled, with its price date) and allowance used (`unknown` unless the provider reports it) separately. The estimate is not a dollar result and never enters a dollars-per-task comparison. A subscription arm and a metered arm can be compared on correctness, joules and seconds, not on dollars.
- **Local and provider energy:** compare measured local energy only between arms that run the model in the same place. Moving inference to a provider lowers local joules without showing that less energy was used.
- **Billing integrity gate:** Abort and fail stage if `cost_status == "unknown"` exceeds `5%` of live calls or if any arm escapes its pinned upstream provider.
- **Phase 0 -> Phase 1 Execution Gate (mechanism selection, not product-vision veto):**
  1. **S0 containment preflight passes** (negative isolation tests confirm zero external egress, zero access to unrelated loopback ports/live gateway, zero ambient credentials, and enforced protected-target immutability).
  2. `CR-0` passes all enumerated mandatory correctness assertions and demonstrates `0` hidden auxiliary calls, `0` unsolicited provider/catalog egress bytes, `0 B` mandatory system-prompt overhead, and `0.00%` billing capture drift in S1 (`N/A` for real billing in offline S0).
  3. All Hermes Zero edge cases (CLI detach path, `--ignore-rules` runtime effect, startup catalog fetches, eligible human-paced warming positive control, and hostname-dependent cache behavior) are empirically resolved or explicitly classified (`inconclusive` if positive control fails to warm) and recorded in `RESEARCH.md`.
  4. Measured S0/S1 metrics (alongside `H-Prod`) are frozen as the empirical Exp A baseline that Phase 1 native `skein` must beat, and guide the Phase 1 language choice, Round A storage comparison, and Exp B representative-task workload design before any Exp C distributed-node commitment.
- **Phase 1-3 Six Zero-Tolerance Invariant Suites (canonical list; `INVARIANTS.md`, `ADR-0005` D-2 amendment, 2026-12-20):**
  1. **Accounting (`I-1`, `I-5`, `I-6`, `I-7`):** exact call/token conservation, provider-settled `usage.cost` capture, nullable unknowns, and strict-cap reservation/breach bounds.
  2. **Idle inference (`I-3`, `I-18`):** `0` idle LLM calls and `0` unsolicited provider/catalog egress across the `>=35-minute` idle hold.
  3. **Disabled-component initialization (`I-2`):** disabled tools, MCP servers, context transforms, or optional modules perform zero init, spawns, or network/disk I/O.
  4. **Policy & confinement enforcement (`I-4`, `I-13`, `I-14`):** fail-closed startup on invalid config/policy, non-overridable `deny` on credential paths, sandboxed non-allowlisted egress denial, and monotonic delegation ceilings.
  5. **Interrupted & uncertain-effect recovery (`I-7`, `I-9`, `I-10`, `I-19`):** crash or pause between intent and receipt preserves `uncertain_external_effect` / `interrupted`, blocks auto-retry, holds reservations, and rechecks authority on resume (local rewind never rolls back external effects). Every such state can also be left without deleting history, checked by cutting a journal after each record.
  6. **Real-storage crash, concurrency, backup & read hygiene (`I-8`, `I-10`–`I-12`, `ADR-0007`):** real-filesystem `SIGKILL` torn-write recovery, bounded `<=3`-operation post-barrier crash matrices (without implying exhaustive coverage), concurrent-writer containment, verified backup inspect/export without external indexes, blob publication ordering + privacy-scoped dedup, and zero-mutation protected-target read checks (no mock-only persistence suites). Candidate 1 is canonical on tested macOS APFS and FreeBSD 15.2/ZFS; Candidate 4 remains frozen (`ADR-0007`). Causal latency profiling stays distinct from direct energy measurement (`powermetrics`, RAPL/PMU, `proc_pid_rusage`, battery endurance).
