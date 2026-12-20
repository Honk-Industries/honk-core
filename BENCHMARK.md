# honk-core Phase 0 Benchmark Methodology

Controlled comparison methodology anchoring **Hermes Zero** as the experimental control to replace all unmeasured runtime assumptions with empirical wire, resource, and billing evidence before Phase 1 implementation begins.

**Optimization objective (experimental systems research):** Optimize for **correctly completed work** evaluated across **independently reported dollar cost (`USD`), energy (`J` / battery), and elapsed time (`s`)**, not isolated token counts, raw throughput, or memory footprint. **Correctness is a hard constraint, never a weighted variable sacrificed for lower cost or energy**, and dollar cost, energy, and elapsed time must **remain independently reported rather than collapsed into an arbitrary composite score** (preserving meaningful tradeoffs, especially local vs cloud inference). Prioritize eliminating unnecessary inference, redundant tool calls, repeated context processing, idle activity, and avoidable I/O. Measure full end-to-end outcomes (including auxiliary inference, cache behavior, retries, delegation overhead, and recovery costs), distinguish measured improvements from theoretical savings, and prefer native OS primitives, deterministic execution, and **race-to-idle** where empirical evidence supports them.

---

## 1. Experimental Arms

| Arm ID | Role | Runtime & Configuration |
|---|---|---|
| **`H0-Py` / `H0-CLI`** | **Primary Control (Hermes Zero)** | Stock Hermes (`2d275bd138eeab50b638125b3610450493702e48`, full SHA to avoid tag ambiguity) in an isolated scratch `HERMES_HOME`: empty memory/skills/tools/MCP, `prompt_caching.cache_ttl: "off"`, response cache off, lazy installs off, single pinned route. Tested via both direct Python `AIAgent(platform=None, skip_context_files=True, session_db=None)` (`H0-Py`) and `hermes chat -Q` (`H0-CLI`). |
| **`CR-0`** | **Clean-Room Tier 0 Treatment** | Independent ~250 LOC zero-dependency Python 3 stdlib stateless runner (`http.client` + `json`), 0 B default system prompt, explicit route pin (`allow_fallbacks: false`), inline `usage.cost` capture. (Superseded by `honk-core` Rust binary in Phase 1+.) |
| **`H-Stock`** | Stock Hermes Baseline | Fresh isolated `HERMES_HOME` with untouched default config and pinned route only. |
| **`H-Prod`** | Production Baseline | Read-only sanitized snapshot of optimized Honk production config (default + read-only specialist sub-arm), pinned route, isolated scratch home (zero writes to live state). |
| **`Ref-Pi` / `Ref-OC` / `Ref-Codex`** | Secondary External References | Locally installed `pi` v0.84.2 (`--tools ""` and default 4 tools), `opencode` v1.18.21 (`OPENCODE_DISABLE_AUTOCOMPACT=1`), and `codex` v0.174.0 (where compatible with OpenAI-compatible/OpenRouter route). |

---

## 2. Uniform Measurement Architecture

### Loopback Recording Proxy (`127.0.0.1`)
All arms point their inference base URL to a local loopback proxy (`127.0.0.1:<port>`):
- **Stage S0 (strictly offline mock only):** `mock_server.py` serves deterministic local mock responses only and contains **no live-provider forwarder or outbound client code**. Live OpenRouter forwarding and the hard USD spending circuit breaker are deferred until Stage S1 (`proxy.py`) so live network egress is structurally absent during S0.
- **Stage S1-S2 (live forwarder + conservative pre-dispatch spending breaker):** Adds OpenRouter forwarding with an atomic **pre-dispatch reservation circuit breaker** covering both settled charges and concurrent/unsettled in-flight requests (using explicit `max_tokens` + worst-case pinned-route rate ceilings). Rejects any new request with HTTP `402` *before* forwarding if `settled_usd + in_flight_reserved_usd + candidate_max_usd > stage_cap`, reconciles against provider-settled `usage.cost` post-response, and retains unsettled reservations if an upstream response ends in `unknown` / timeout.
- **Why proxy-mediated (`ADR-0004`):** Measures stock Hermes, Pi, OpenCode, Codex, and Clean-Room identically on the wire **without patching any harness source**, catching hidden auxiliary calls, retries, prompt-cache markers, and provider-settled `usage.cost` even when the harness itself logs `0.0` or static catalog guesses.
- **No secrets persisted:** Proxy strips `Authorization` / API key headers before writing JSONL capture logs.

### Loopback-Only Enforcement (S0) & Out-of-Band Egress Capture
Mock configuration alone does not guarantee zero external requests (harnesses can still initiate direct HTTPS calls to `/api/v1/models`, `models.dev`, update servers, or telemetry endpoints).
- **Stage S0 hard network containment:** Execute every S0 arm inside a **loopback-only OS network boundary** (e.g., macOS `sandbox-exec` profile permitting `127.0.0.1`/`::1` sockets only and denying all non-loopback network egress, paired with an explicit `HTTPS_PROXY`/`HTTP_PROXY` loopback sink to log attempted destinations before denial/refusal). Any attempted external connection is recorded as a concrete S0 egress finding and blocked from reaching the internet.
- **Idle egress sampling:** Pair proxy/sink logs with `lsof`/`nettop` (and macOS sandbox violation logs) across startup and a **>=35-minute (2,100 s) post-turn idle hold** to capture late-firing timers including Hermes's previously observed ~1,500-second warming behavior.

---

## 3. Ten Mandatory Metrics & End-to-End Aggregation Contract

Every run records all ten metrics per arm (keeping dollar cost, client energy, and elapsed time independently reported; never collapsing them into a composite score):

1. **Inference calls:** Count decomposed into `main`, `hidden_aux`, `retries`, `delegation`, `recovery`, and `cache_warms`.
2. **Serialized prompt size:** Exact wire JSON bytes (`total`, `system`, `tools`, `messages`).
3. **Billed tokens:** `input`, `cached_input`, `cache_write`, `output`, `reasoning` from provider response `usage`.
4. **Cost & accounting accuracy:** Provider-settled `actual_cost_usd` (`usage.cost`), `cost_status`, unsettled reservation liability (if any), and **estimator drift** (`harness_reported_usd - actual_cost_usd`).
5. **Latency:** `wall_ms`, `ttft_ms`, `upstream_rtt_ms`, and pure **runtime overhead** (`wall_ms - upstream_rtt_ms`).
6. **CPU time:** Total user + system ms across client process and any spawned daemon/helper children.
7. **Memory (RSS):** Peak RSS during turn and steady-state idle RSS (**>=35-minute / 2,100 s** post-turn window) across client + daemon + MCP children.
8. **Disk writes & scoped side-effect-free read hygiene:** Bytes and file count written inside the isolated home directory per run, PLUS a **pre/post protected-target directory-tree hash & file-inventory diff** during read-only/inspection runs (catching `-wal`/`-shm` creation, in-place migration rewrites, cache/dir creation, and partial-clone Git pack expansion on protected targets while permitting explicit caller-designated scratch outputs).
9. **Idle network activity:** Attempted and completed bytes/connections and unique destination hosts during a **>=35-minute (2,100 s)** post-turn idle window (strictly separated into **inference/provider egress**, **blocked external egress attempts**, and **OS/transport keepalives**).
10. **Energy & power telemetry (client-side):** Measured host energy in joules (`J`) across client + spawned daemon/helper children using platform telemetry (`proc_pid_rusage` v6 / `powermetrics` interval-weighted sampling on macOS; RAPL/PMU on FreeBSD/Linux). Every energy record MUST declare its **measurement scope** (process-level vs package vs whole-system/battery), **sample coverage %**, and explicit **`unavailable` status** when hardware/OS telemetry cannot be collected (never substituting `0 J` or extrapolating from latency). Explicitly distinguish **measured client-side energy** from **unavailable cloud-side datacenter energy** when comparing local vs cloud inference.

### End-to-End Task Aggregation & Reporting Contract
- **Task-level totals:** Aggregate all 10 metrics per task across main turns, auxiliary inference, cache reads/writes, retries, delegation overhead, and recovery/reconciliation steps (including failed attempts).
- **Verified completion accounting:** Report verified task completion (`passed / attempted`) alongside independent totals for dollar cost (`USD`), client-side energy (`J` + scope/coverage or `unavailable`), and elapsed time (`s`). Failed attempts and their consumed USD/J/s MUST remain included in end-to-end totals rather than discarded.
- **Zero & unknown handling:** Never compute log-ratios over `0`, negative, or `unknown`/`unavailable` values. Report exact counts and absolute deltas for zero-bounded metrics (`hidden_aux`, `retries`, blocked egress, disk writes); if `cost_status == "unknown"` or `energy == "unavailable"` affects a comparison, mark that dimension **`indeterminate`** (fail closed) rather than imputing `0` or dropping the row.

---

## 4. Staged Execution Plan & Hard Budget Caps

Stages execute strictly in order; no paid stage starts without explicit owner authorization.

| Stage | Target | Workload | Budget Cap | Purpose |
|---|---|---|---|---|
| **Stage S0** | Strictly offline local mock server (`127.0.0.1`, no live forwarder) under enforced loopback-only OS network confinement | 5 deterministic prompts x 3 replicas + **>=35-minute (2,100 s)** idle hold | **$0.00** | Measure exact wire bytes, cold/warm spawn ms, CPU, peak/idle RSS, disk writes, startup/idle egress attempts (including the ~1,500 s warming window), and verify `Hermes Zero` config knobs (`idle_warming`, `cache_ttl: off`, detach behavior) with live network structurally blocked. |
| **Stage S1** | Live OpenRouter via S1 forwarder + hard USD circuit breaker (pinned `deepseek/deepseek-v4.1-flash-1214`, `provider.only` pinned, `X-OpenRouter-Cache: false`) | 10 stateless single-turn tasks x 3 replicas, interleaved randomized arm order | **$1.50 hard cap** | Introduce live-provider forwarding + spending breaker; verify live `usage.cost` & cache headers, measure runtime overhead and estimator drift across arms, confirm zero fallback escapes. |
| **Stage S2** | Live OpenRouter (same pinned route) | 3 multi-turn conversations (5 turns each, 6-minute pause between turns 3 and 4) + **>=35-minute (2,100 s)** idle hold | **$1.50 hard cap** | Measure prompt-cache behavior, compaction triggers, hidden auxiliary leaks, and post-turn idle network/RSS across the >1,500 s warming horizon. |
| **Stage S3 (Phase 2-3)** | Local sandboxed tools + adversarial probes | 10 deterministic 4-tool tasks + security boundary probes (`.env`/keychain read, sandboxed network exfil, malformed policy file) | **$1.00 hard cap** | Verify Phase 2-3 `honk-core` tool/sandbox parity against Hermes, Pi, OpenCode, and Codex. |

Total Phase 0 live budget ceiling (S0 + S1 + S2): **$3.00** (enforced pre-dispatch via conservative proxy reservations covering settled + in-flight + unsettled requests).

---

## 5. Statistical Rules & Acceptance Criteria

- **Hard correctness gate (prerequisite):** **All mandatory correctness assertions must pass** before any arm's cost, energy, or elapsed-time measurements qualify as an efficiency win (matching failures across treatment and control are never treated as a pass). Failed attempts and their full dollar, energy, and time costs remain retained in end-to-end accounting.
- **Primary comparison (qualified strictly positive metrics):** Paired log-ratio of each qualifying treatment arm against **Hermes Zero** (`H0-Py` and `H0-CLI`) with 95% bootstrap confidence intervals for strictly positive, verified metrics (`ratio < 1.0` denotes lower cost, client energy, or latency than Hermes Zero). Zero-bounded metrics (`hidden_aux`, `retries`, idle egress) use exact counts and absolute deltas; any `unknown`/`unavailable` dimension is reported as `indeterminate` (never imputed as `0` or dropped). Cost (`USD`), energy (`J`), and elapsed time (`s`) are always reported independently.
- **Billing integrity gate:** Abort and fail stage if `cost_status == "unknown"` exceeds `5%` of live calls or if any arm escapes its pinned upstream provider.
- **Phase 0 -> Phase 1 Go/No-Go Criteria:**
  1. `CR-0` demonstrates `0` hidden auxiliary calls, `0` unsolicited provider/catalog egress bytes, `0 B` mandatory system-prompt overhead, and `0.00%` billing drift vs proxy ground truth.
  2. Empirical S0/S1 deltas between `CR-0` and `H0-Py`/`H0-CLI` confirm material runtime/wire/resource overhead justifying the Phase 1 Rust implementation.
  3. All previously unverified Hermes Zero edge cases (CLI detach path, `--ignore-rules`, startup catalog fetches, `idle_warming` no-op) are empirically resolved and recorded in `RESEARCH.md`.
  4. Measured S0/S1 metrics are frozen as the initial empirical baseline from which `ADR-0005` Phase 1+ regression thresholds (startup ms, binary size, peak/idle RSS, wire overhead) are derived.
- **Phase 1-3 Mechanical Zero-Tolerance Invariant Suites (`ADR-0005` section 9):**
  1. **Accounting:** exact call/token conservation, provider-settled `usage.cost`, nullable unknown handling, zero `0.0` placeholders.
  2. **Idle inference:** `0` idle LLM calls and `0` unsolicited provider/catalog egress across the `>=35-minute` idle hold.
  3. **Disabled-component initialization:** disabled tools, MCP servers, context transforms, or optional modules perform zero init, zero child spawns, and zero network/disk allocation.
  4. **Policy enforcement:** malformed policy/unknown config keys abort fail-closed at startup; non-overridable `deny` rules block credential paths; sandboxed subprocesses deny non-allowlisted egress.
  5. **Interrupted, authority-revalidated & uncertain-effect recovery:** crash or pause between durable pre-dispatch intent and settlement receipt preserves the intent as explicit `uncertain_external_effect` / `interrupted`, prohibits automatic retry of potentially non-idempotent operations, **retains unsettled strict-cap reservations**, and **revalidates current dispatch and reconciliation authority** on resume (local rewind never rolls back external effects).
  6. **Real-storage bounded systematic crash, concurrency, backup & scoped read-hygiene tests (`ADR-0007`):** real-filesystem `SIGKILL` torn-write recovery (strictly distinguished from hardware power-loss durability), bounded systematic `<=3`-operation post-barrier crash matrices (explicitly without implying exhaustive coverage), concurrent-writer containment, consistent verified backup + independent recovery without external indexes, blob publication ordering + privacy-scoped dedup, and zero-mutation protected-target read verification (no mock-only persistence suites). Phase 1 storage spike benchmarks **Candidates 1 and 4 first (Round A)**, then evaluates **Candidates 2 and 3 (Round B)** against measured baselines. Causal latency profiling is kept strictly distinct from direct hardware/OS energy measurement (`powermetrics`, RAPL/PMU, `proc_pid_rusage`, battery endurance).
