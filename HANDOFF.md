# honk-core Session Handoff

**Date:** 2026-12-20
**Repository state:** Discovery & architectural design accepted; **Phase 0 / Stage S0 CLOSED & VERIFIED** (`bench/phase0/` executable harness + original S0 archive `bench/phase0/results/2026-12-20-s0/` [13/13 manifest intact; polling resource rankings marked historical/unvalidated] + invalid audit supplement `bench/phase0/results/2026-12-20-s0-audit-supplement/` [preserved with `INVALID.md` & `VALIDATION-STATUS.md`; custom collectors disabled] + final `@oracle`-reviewed native-utility supplement `bench/phase0/results/2026-12-20-s0-native-time-supplement/` [9/9 arms, 135/135 trials PASS, `integrity_ok: true`]). Zero changes to stock Hermes (`2d275bd138eeab50b638125b3610450493702e48`, clean tree verified before and after) or live fleet hosts. **Ready for separate owner authorization of Phase 0 / Stage S1.**

### Repository HEAD Lineage Reconciliation
- Previous handoff prompt referenced `origin/main` @ `dbc9b6175bc6f44caefd4bff68adcc19a33644c5` (`docs: reconcile adversarial review findings, uphold product vision, and archive independent reviews`).
- Local `main` already contained one additional unpushed commit `a8e344764800dfe6bb34b8ae477fe0dc1a33ab28` (`docs: record deterministic structured task envelopes as experimental Direction 10 in RESEARCH.md`, +1 line in `RESEARCH.md`) plus an uncommitted 1-line `.gitignore` addition (`.worktrees/`).
- Both `a8e344764800dfe6bb34b8ae477fe0dc1a33ab28` and `.gitignore` were preserved cleanly without reset; the Stage S0 preservation commit sits directly on top of `a8e344764800dfe6bb34b8ae477fe0dc1a33ab28` on `main`.

---

## 1. Current State

### Completed & Accepted
- Evaluated Hermes Zero feasibility against stock Hermes (`NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48`).
- Evaluated 8 systems (`Hermes`, `Pi`, `T3 Code`, `Codex`, `Claude Code`, `OpenCode`, `Aider`, `Goose`) across source/license, architecture, execution model, extensibility, context management, security boundaries, and inference economics.
- Evaluated 7 distributed/specialist architectures (declarative profiles, ephemeral workers, persistent agents, actor models, external harness adapters, capability routing, workflow graphs) and 5-axis decoupling (Identity, State, Execution, Model, Host).
- Reconciled all owner corrections (`ADR-0003`):
  1. Resource leases are coordinator-enforced, not automatically kernel-enforced; all access paths must respect them or be isolated behind the broker.
  2. Persistent host nodes still consume unmeasured idle RAM and control-plane/OS network traffic; the invariant is zero idle inference and zero unsolicited provider/catalog egress.
  3. Durable messaging + idempotency keys yield at-most-once coordinator replay, not exactly-once external side effects.
  4. All projected `honk-core` resource metrics remain unmeasured design targets until profiled.
- Codified structural complexity controls and core admission policy (`ADR-0005`): external-first admission, CI `<10K` handwritten core LOC + `1K`/file threshold + dependency allowlist/transitive audit without metric gaming, fail-closed semantics, one canonical path + deletion on supersession, zero direct/transitive LLM deps and zero provider credential access in `honk-node`, safe-boundary explicit context transforms, 5 mechanical zero-tolerance invariant suites, and owner-approved superseding ADR requirement.
- Completed 3-batch product discovery, reviewed prior `hermes-native` / FreeBSD / compiler-energy / local MLX / Apple Container / `isolated_output` investigations, and resolved open decisions (`PRD.md`, `ADR-0006`):
  - **C1 resolved:** Two sibling binaries (`honk` + `honk-node`) from one workspace, preserving compile-time zero-LLM-dep exclusion and runtime credential isolation.
  - **C2 resolved:** Conservative atomic pre-dispatch spending reservations with explicit token/rate ceilings, fail-closed strict caps, and post-response reconciliation; ordinary accounting stays independent.
  - **C4 resolved:** CLI + thin external TUI first; evaluate `hermes-native` reuse vs The-Lounge-style web client afterward.
  - **Execution boundary:** Strictly separate execution environment from tool permissions; establish `ExecutionBackend` contract in Phase 2 with Apple Container as a planned optional backend deferred until justified; establish FreeBSD 15.2 native build + execution in Phase 1.
  - **Compatibility & optimization posture:** No legacy runtime compatibility tax (data portable via documented formats + offline migrations); prefer native platform primitives; permit isolated optimization experiments independently of demonstrated production benefit, requiring empirical justification before adoption as defaults.
- Consolidated authoritative project docs in `Honk-Industries/honk-core` (`README.md`, `PRD.md`, `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`, `HANDOFF.md`, `ADR/0001-0007` all accepted).
- Completed 10-dimension cross-harness forensics at pinned revisions (Pi `v0.84.2`, T3 Code `e2f49af1`, Codex `d58d0e58`/`3e3cd91a`/`d2f76324`, Claude Code `v2.1.90`/`v2.1.274`/`v2.1.292`, OpenCode `d21b0790`/`33a387cd`/`v2.6.4`, Goose PRs `#6809`-`#8064`, Aider `v0.86.0`), validated Hermes forensics (`REPORT_VALIDATION.md`, `data/monthly.csv`, PR `#106742`/`#134889`/`#143547`), and cross-disciplinary storage research. Accepted **`ADR-0007`** invariants without prematurely locking a storage backend: single authoritative store + reconstructible indexes, durable pre-dispatch intent & settlement receipts preserving `uncertain_external_effect` (no auto-retry), consistent verified backups, `SIGKILL` vs power-loss durability tiers, blob publication ordering + privacy-scoped dedup, scoped side-effect-free protected-target guarantees, authenticated artifact digests, language-neutral dependency governance, and sequenced Phase 1 storage benchmarking (Round A: Cand 1 vs Cand 4; Round B: Cand 2 & Cand 3).
- Completed two independent senior reviews (`gpt-6.3-astra`; preserved with sanitized execution traces and owner dispositions in `reviews/2026-12-19-independent-reviews-gpt-6.3-astra.md`) and reconciled all verified technical findings across `ADR/0001-0007`, `PRD.md`, `ARCHITECTURE.md`, `BENCHMARK.md`, `RESEARCH.md`, `README.md`, and `HANDOFF.md`:
  - **Binding owner requirement upheld:** An independent native agent harness (`honk-core`) is an explicit owner requirement adopted incrementally (minimal inference utility is an experimental foundation, not the final product); implementation mechanisms, language, storage, `honk-node` daemon necessity, and optimizations remain evidence-driven.
  - **S0 blockers resolved in spec:** Strict credential/env/IPC/port-specific containment (blocking live local gateway/servers) + negative containment preflight tests; eligible human-paced warming positive control held past actual TTL refresh deadline (50 min for 1h default TTL per `warmer.py:58-64`); enumerated fixtures & per-task assertions; randomized S0 arm order; hostname-dependent cache caveat (`agent_runtime_helpers.py:1328-1378`); S0 mock billing reported as `N/A`; like-for-like energy & monotonic wall-time residual definitions.
  - **Foundational invariants hardened:** Data recovery separated from authority to resume consequential execution (blocking stale-backup authority resurrection); stale-owner fencing on shared leases + private per-run MCP preference; in-flight blob GC race protection; complete billable-component S1 reservation ceilings persisted durably across proxy restart; whole-system maintenance metrics alongside mechanical LOC controls; per-backend native sandbox capability matrices; conditional Round B storage evaluation. **Discovery phase concluded.**
- **Completed & Verified Phase 0 / Stage S0 (`2026-12-20`, `$0.00` offline spend, `bench/phase0/` & `bench/phase0/results/2026-12-20-s0/`):**
  - Built strictly offline harness (`mock_server.py`, `s0_containment.sb`, `s0_sandbox.py`, `test_s0_containment.py`, `clean_room_t0.py`, `hermes_zero_config.yaml`, `fixtures.json`, `run_s0.py`); passed all negative OS containment preflight probes under unprivileged `sandbox-exec` (strict 2-port + daemon internal-port + offline AST audit).
  - Measured all 10 `BENCHMARK.md` metrics across `CR-0`, `H0-Py`, `H0-CLI`, `H-Stock`, `H-Prod`, `Ref-OC`, `Ref-Codex` (15/15 primary), and `Ref-Pi` / `Ref-Pi-Tools` (0/15 primary due to non-interactive `mise` `node` PATH omission, retained honestly in `s0_results.json`; fixed in `s0_sandbox.py` and verified 15/15 in labeled `s0_pi_supplement.json`).
  - **Stage S0 Native-Utility Measurement Closure (`2026-12-20`, `bench/phase0/native_time_runner.py` @ SHA-256 `23676fc6b041795203c9f34addf2f60463d55e9671326b8625f79b1e604c1432`, `bench/phase0/results/2026-12-20-s0-native-time-supplement/`):**
    - Following audit invalidation of original S0 polling resource rankings and disablement of custom XNU collectors (`2026-12-20-s0-audit-supplement/INVALID.md`, `VALIDATION-STATUS.md`), admitted **controller monotonic wall time (`time.monotonic_ns()`)** and **client + reaped-descendant CPU (`/usr/bin/time -p -o <SCRATCH_DIR/.time_out/...>`, empirically verified `floor_centisecond` `[0,+10) ms/field`, `[0,+20) ms` total)** under unchanged `s0_containment.sb`.
    - Passed independent `@oracle` static + protocol review (`PASS` after 1 correction cycle) and targeted re-review (`PASS`) of the 3 final integration fixes + on-disk `s0_native_manifest.json` verification (`MANIFEST_ALL_OK: True`).
    - Passed negative containment preflight (`s0_native_preflight.json`), `12/12` contained synthetic validation checks (`s0_native_validation.json`), and **9/9 S0 arms (`135/135` trials PASS, `integrity_ok: true`)**:
      - **`Ref-Codex` (15/15):** warm wall `165.8 ms` (`0.0858x` of `H0-Py`), warm client CPU `85.0 ms` (`0.0482x` of `H0-Py`).
      - **`CR-0` (15/15):** warm wall `170.9 ms` (`0.0949x` of `H0-Py`), warm client CPU `35.0 ms` (`0.0202x` of `H0-Py`).
      - **`Ref-Pi-Tools` / `Ref-Pi` (15/15 each):** warm wall `401.3 / 427.8 ms`, warm client CPU `400.0 / 400.0 ms`.
      - **`Ref-OC` (15/15):** warm wall `1,207.9 ms`, warm client CPU `1,465.0 ms`.
      - **`H-Stock` / `H0-CLI` / `H-Prod` (15/15 each):** warm wall `1,392.5 / 1,463.9 / 1,499.7 ms` (gw startup `1,898 / 2,081 / 2,562 ms`); CPU `excluded_daemon_cpu_scope_mismatch` (CLI-only `1,820 / 1,815 / 1,850 ms`, excludes daemon).
      - **`H0-Py` (15/15 baseline):** warm wall `1,822.6 ms`, warm client CPU `1,730.0 ms`.
    - **Key architectural conclusion for Honk Core:** Substantial agent functionality need not entail substantial execution overhead. `Ref-Codex` provides compelling preliminary evidence, matching bare HTTP client `CR-0` in warm wall time (`165.8 ms` vs `170.9 ms`) while running ~11x faster in wall time and ~20x lower in client CPU than `H0-Py`.
    - **Deferred metrics (do not block S1):** Simultaneous multi-process peak RSS, client energy (`J`), cumulative disk I/O, and daemon-backed CPU remain explicitly deferred per `ADR-0005` / `BENCHMARK.md`.
  - Original S0 wire-byte, containment, `2,100.04 s` baseline idle (`0` idle inference/egress), `1,560 s` human-paced warming positive control (`warmed` at `1,500.15 s`; proved `idle_warming: false` is a no-op while `cache_ttl: "off"` disables warming), and Hermes Zero edge-case findings remain verified in `bench/phase0/results/2026-12-20-s0/`. Original S0 polling RSS/CPU/energy/disk rankings remain historical/unvalidated.

### Preserved Local Research Artifacts (Outside This Repo)
Original local investigation reports were left untouched in their original locations on the workstation (not copied here to avoid duplicating superseded drafts or leaking private session IDs):
- `~/Hermes Projects/openrouter-cost-accounting-audit-2026-12-18.md`
- `~/Hermes Projects/honk-industries/UPSTREAM-FEATURE-REQUEST-STATEFUL-MCP-SESSION-EXCLUSIVITY.md`
- `~/Hermes Projects/honk-industries/REA-SPECIALIST-PROFILE-ARCHITECTURE.md`
- `~/Hermes Projects/honk-industries/REA-PROFILE-CONFIG-DRIFT-20261218.md`
- `~/Hermes Projects/honk-industries/HONK-INDUSTRIES-INFRASTRUCTURE-ASSET-REGISTER.md`
- `~/Hermes Projects/honk-industries/hermes-specialist-fleet/`
- `~/Hermes Projects/honk-industries/fleet-optimization-2026-12-18/`
- `~/Code/hermes-native/docs/` (`P2-VERIFICATION.md`, `P2.1-VERIFICATION.md`, `review/b26b288/README.md`)
- `~/wiki/projects/concepts/apple-container-isolation.md` & `~/wiki/projects/concepts/hermes-worker-confinement.md`
- `~/Hermes Projects/ctwmtob-historical-research-dossier/FINDINGS-REGISTER.md`
- `~/Hermes Projects/hermes-git-history-forensics-2026-12-19/REPORT_VALIDATION.md` & `data/monthly.csv` (validated replacement dataset superseding unvalidated rows of `hermes-agent-architecture-forensics-21d80ca683-to-2d275bd138-2026-12-19.md`)
- `~/Hermes Projects/hermes-gateway-106742-134889-2026-12-19/REPORT.md` (primary-source audit of PR `#106742`, `#134889`, `#143547`, and `v0.22.x`/`v0.23.0` rollout)

---

## 2. Unresolved Questions & Verification Gaps (Post-S0)

1. **Unverified OpenRouter wire fields (verify in Stage S1):** Exact presence and schema of `usage.cost`, `usage.cost_details.upstream_inference_cost`, `X-OpenRouter-Cache-Status`, and `response.provider` under streaming vs non-streaming pinned Flex/Spot routes.
2. **Rust vs Go final confirmation (gate at end of Phase 0):** Rust is the accepted primary target for Phase 1+ (`ARCHITECTURE.md`, `ADR-0001`); confirm cross-compilation ergonomics for FreeBSD 15.2 (`amd64`) and macOS (`arm64`) before writing Phase 1 code.
3. **Brokered resource & credential isolation design (Phase 3):** Define the exact local credential/socket isolation mechanism so direct CLI/shell paths cannot bypass `honk-node` leases for stateful MCP servers AND `honk-node` holds zero ambient provider API credentials (`ADR-0003`, `ADR-0005`).
4. **`ADR-0005` enforcement gaps (not yet implemented):**
   - CI scripts for `<10K` handwritten core LOC, `1K`/file review check, and dependency allowlist/transitive graph checks.
   - Baseline-derived performance regression thresholds (S0 offline Exp A baselines frozen; live S1 and Phase 1 baselines pending).
   - Mechanical test suites for all five zero-tolerance invariants (accounting, idle inference, disabled-component init, policy enforcement, interrupted mutation recovery).
5. **Phase 1 sequenced storage spike (`ADR-0007` accepted invariants, implementation intentionally open):** Preserve all four candidates; benchmark **Candidates 1 and 4 first (Round A)** on Honk (APFS) and Lando2 (ZFS), then evaluate **Candidates 2 and 3 (Round B)** only if Round A reveals measured bottlenecks.
6. **Experimental research backlog (`RESEARCH.md` section 5, non-committal):** Directions 1-10 remain preserved without implementation lock-in for Phase 1-2 empirical testing.

---

## 3. Stage S1 Separate Authorization Package (DO NOT START WITHOUT OWNER SIGN-OFF)

Stage S0 is closed and frozen (including validated native-utility wall/client-CPU supplement; simultaneous peak RSS, client energy, cumulative disk I/O, and daemon CPU remain deferred and do not block S1). **Do not implement live OpenRouter forwarding or execute any paid API call until the owner explicitly authorizes Stage S1.**

### S1 Measurement Policy (Carrying Forward from Closed S0)
- **Admitted in S1:** Provider-settled USD billing & token accounting (`usage.cost`, `usage.cost_details.upstream_inference_cost`, `X-OpenRouter-Cache-Status`, `response.provider`, `cost_status`), wire bytes, hidden aux / retry / blocked-egress counts, verified task correctness, controller monotonic wall time (`time.monotonic_ns()`), and client+reaped CPU (`/usr/bin/time -p -o`, excluding daemon-backed arms from total-arm CPU comparisons).
- **Explicitly deferred (do not reopen in S1):** Custom XNU/process-tree profilers, simultaneous multi-process peak RSS, client energy (`J`), and cumulative disk I/O.

### Proposed Stage S1 Scope & Mandatory Safety Controls
1. **Separate S1 live proxy (`bench/phase0/s1_proxy.py`, leaving offline `mock_server.py` untouched):**
   - Forwards strictly to `https://openrouter.ai/api/v1` (explicit host allowlist; zero arbitrary forwarding).
   - **Durable on-disk atomic pre-dispatch spending reservation circuit breaker (`$1.50` hard Stage S1 cap):**
     - Persists reservation + settlement ledger durably across proxy restarts/timeouts.
     - Computes conservative `candidate_max_usd` covering **all billable components** (input, output, cache read/write, reasoning, service-tier, per-request fees) on a verified bounded route/model pricing table.
     - Rejects with HTTP `402` BEFORE forwarding if `settled_usd + in_flight_reserved_usd + candidate_max_usd > 1.50` or if pricing bounds are missing.
     - Reconciles against provider-settled `usage.cost` post-response; retains unsettled reservations on `unknown`/timeout (never auto-releasing unresolved liability).
   - Exclusive provider egress: every S1 arm continues running inside `s0_containment.sb` allowing ONLY `127.0.0.1:<s1_proxy_port>` and `127.0.0.1:<sink_port>` (plus pre-verified unbound `INTERNAL_PORT` for daemonized CLI arms), so no arm holds real OpenRouter credentials or can bypass the proxy breaker.
   - Safe capture policy: strips all auth headers before logging; captures wire bytes, `provider` routing fields, `X-OpenRouter-Cache-Status`, `response.provider`, `usage`, `usage.cost`, `usage.cost_details.upstream_inference_cost`, and `cost_status`.
2. **Offline breaker & containment verification BEFORE first live dollar:**
   - Re-pass `test_s0_containment.py` plus new `test_s1_breaker.py` proving HTTP `402` cap enforcement, restart-durable retention of unsettled `unknown`/timeout reservations, and fail-closed unpriced-route rejection.
3. **Live Stage S1 workload & abort gates:**
   - Pinned route: `deepseek/deepseek-v4.1-flash-1214`, `provider.only` pinned to a verified Flex/Spot route, `allow_fallbacks: false`, `X-OpenRouter-Cache: false`.
   - 10 stateless single-turn deterministic tasks x 3 replicas, interleaved randomized arm order across `CR-0`, `H0-Py`, `H0-CLI`, `H-Stock`, `H-Prod`, `Ref-Pi`, `Ref-OC`, `Ref-Codex`, plus streaming vs non-streaming OpenRouter wire field audit.
   - Abort and fail stage if `cost_status == "unknown"` exceeds `5%` of live calls or if any arm escapes its pinned upstream provider.
   - Report proxy-observed (`127.0.0.1`) vs native-endpoint caching caveats (`agent_runtime_helpers.py:1328-1378`) explicitly.

### Explicit Owner Sign-Off Required Before Starting Stage S1
1. Authorization of up to **`$1.50` hard-capped live OpenRouter spend** for Stage S1 (within the `$3.00` total Phase 0 live budget across S1 + S2).
2. Authorization for host-side `s1_proxy.py` (outside the arm sandbox) to read the live OpenRouter API key strictly for proxy-side upstream forwarding while benchmarked arms remain credential-free inside `s0_containment.sb`.
3. Confirmation of whether to proceed to Stage S2 (`$1.50` multi-turn + idle live cap) separately after reviewing Stage S1 results.

---

## 4. Constraints Carrying Forward

- **Do not modify stock Hermes** (`~/.hermes/hermes-agent`, live `~/.hermes/config.yaml`, or specialist profiles) and do not integrate the uncommitted `fix/openrouter-variant-cost-accounting` worktree.
- **No paid API calls without explicit owner authorization and proxy hard cap enabled.**
- **Never commit secrets, API keys, raw session IDs, Tailscale IPs, or personal data** to this repository.
- **Update ADR verification status** using real execution outputs; supersede rather than silently rewriting accepted ADRs.
