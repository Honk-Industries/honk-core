# honk-core Session Handoff

**Date:** 2026-12-20
**Repository state:** Discovery & architectural design accepted (`ADR/0001`–`0007`); **Phase 0 CLOSED (`GO`) & Phase 1 Milestone 1A Authorized (`GO`)** per independent `gpt-6.3-astra` review (`reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md`). Full-precision Phase 0 ledger totals: `$0.0363940875` settled (`S1 $0.025455225` + `S2 $0.0109388625`) + `$0.35670853` retained historical S1 liability (`s1-9fa58c7b2ff44ffe`) = `$0.3931026175` committed vs `$3.00` ceiling.
- **Stage S0 CLOSED & VERIFIED:** original S0 archive `bench/phase0/results/2026-12-20-s0/` (`5/5` sanitized result artifacts intact; `7/8` harness files match after later `s0_sandbox.py` shim fix; polling rankings marked historical/unvalidated) + invalid audit supplement `bench/phase0/results/2026-12-20-s0-audit-supplement/` (preserved with `INVALID.md` & `VALIDATION-STATUS.md`; custom collectors disabled) + admitted `@oracle`-reviewed native-utility supplement `bench/phase0/results/2026-12-20-s0-native-time-supplement/` (9/9 arms, 135/135 trials PASS, `integrity_ok: true`; admitted medians: `CR-0` `178.311 / 170.873 ms` cold/warm wall & `30 / 35 ms` CPU, `Ref-Codex` `177.651 / 165.807 ms` & `80 / 85 ms`, `Ref-Pi` `486.042 / 427.755 ms` & `410 / 400 ms`, `H0-CLI` `1,443.535 / 1,463.929 ms`, `H0-Py` `1,814.727 / 1,822.595 ms` & `1,750 / 1,730 ms`).
- **Stage S1 SCOPED SUCCESS (NOT UNIVERSAL VALIDATION):** `bench/phase0/results/2026-12-20-s1/` (4/4 tracked manifest artifacts intact; raw failures & retained `$0.35670853` liability preserved untouched; reconciled in `S1-RECONCILIATION.md`, `s1_reconciliation.json`, `ARTIFACT-PORTABILITY.md`; all 4 harness defects + 3 follow-up correctness concerns fixed offline in `409880e`).
- **Stage S2 COMPLETED & PHASE 0 CLOSED:** `bench/phase0/results/2026-12-20-s2/` (`105/105` multi-turn turns passed across 7 arms, `$0.0109388625` settled, `2,100.567 s` idle hold with `0` idle proxy/sink events; intended T3->T4 `360 s` pause cache-retention comparison invalidated and recorded as **unmeasured**; pause fix verified offline in `run_s2.py` + `test_s2_pause.py`).
- **Binding Phase 1 Milestone Acceptance Gates (`B1`–`B5`, from `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md`):**
  - **1A result admission / storage selection (`B1`, `B2`):** Implement exact `ADR-0007` candidates (Cand 1: ASCII-framed **hash-chained** log + external blobs + `flock`; Cand 4: per-thread SQLite `journal_mode=DELETE` + `BEGIN IMMEDIATE`) under equivalent durability contracts, recovery oracle (partial header/payload/trailer writes, rollback-journal interruption, single-writer logical ownership, genuine read-only live inspection refusing hot-journal mutation vs `?mode=ro&immutable=1` frozen-snapshot-only, consistent quiesced/snapshot backups incl. blobs) BEFORE comparative timing.
  - **1B accounting implementation (`B3`, `B5`):** Explicit cross-file ordering (`acquire ownership & validate -> durable thread intent -> atomic cap reservation -> dispatch -> durable receipt -> idempotent settlement`; `--no-store` never disables strict-cap accounting) + exact decimal / checked scaled-integer accounting distinguishing verified `$0.00` from `unknown`.
  - **1C correctness & performance certification (`B4`, `B5`):** Recompute admitted native-time cold/warm baselines mechanically (`CR-0` `178.311 / 170.873 ms` wall, `30 / 35 ms` CPU; keep `<=50 ms / <=20 ms` only as unmeasured stretch targets; report `/usr/bin/time -p` `<=20 ms` quantization uncertainty) + exact-output/structural correctness assertions (no substring-in-garbage passes).
- Zero changes to stock Hermes (`2d275bd138eeab50b638125b3610450493702e48`) or live fleet hosts.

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

## 3. Stage S1 Execution Summary (SCOPED SUCCESS, NOT UNIVERSAL VALIDATION)

Stage S0 is closed and frozen. **Stage S1 executed under explicit owner authorization (`$1.50` hard cap, host-side OpenRouter API key forwarding exclusively via allowlisted `bench/phase0/s1_proxy.py`) on `2026-12-20` and is preserved as a SCOPED SUCCESS, NOT UNIVERSAL VALIDATION.** Raw artifacts and failures are preserved untouched in `bench/phase0/results/2026-12-20-s1/` (`s1_manifest.json` intact), reconciled against the authoritative ledger in `bench/phase0/results/2026-12-20-s1/S1-RECONCILIATION.md` & `s1_reconciliation.json`.

### Stage S1 Verified Controls & Authoritative Ledger Totals (`s1_budget_ledger.sqlite`)
- **Pre-dispatch verification:** Offline `test_s0_containment.py` PASS (unchanged `s0_containment.sb`, untouched `mock_server.py`), offline `test_s1_breaker.py` `8/8` PASS, and independent `@oracle` adversarial review **PASS** (after fixing 8 blocking findings) before any live call.
- **Combined durable SQLite ledger (`$1.50` hard cap across interrupted Run 1 + completed Run 2; `1,123` rows):**
  - `settled`: `430` calls (`221` Run 1 + `209` Run 2), **`$0.02545522`** settled (`usage.cost == upstream_inference_cost` on `430/430` calls; `0/430` unknown-cost calls; `0` provider escapes).
  - `reserved` (unresolved liability): `1` call (`s1-9fa58c7b2ff44ffe`, `H-Stock` turn 2 interrupted by Run 1's 600s foreground timeout), **`$0.35670853`** conservatively retained across restart (never auto-released).
  - Unsuccessful pre-dispatch rejections (`$0.00` spend): `315` `rejected_route` (`403 /api/show` from Hermes probing) + `377` `rejected_unpriced` (`402`: `29` Run 1 `H-Prod` `provider_mismatch`, `168` Run 1 `Ref-Codex` `namespace`, `180` Run 2 `Ref-Codex` `web_search`).
  - Total committed: `$0.38216375 / $1.50` (`$1.11783624` remaining; `0` `rejected_402` cap hits).
- **Service-tier evidence:** OpenRouter `response.provider` returned `"Fireworks"` (no tier suffix) and `X-OpenRouter-Cache-Status` was `null` on all `430/430` calls; unit-rate decomposition across all `430/430` settled calls independently proved exact `fireworks/spot/flex` billing (`$0.0375/1M` uncached prompt, `$0.00` cache read, `$0.30/1M` completion/reasoning; `0` mismatches at `1e-11` tol).
- **Reconciled Run 2 per-arm outcomes (5/8 arms `30/30` PASS; 3/8 arms failed/excluded):**
  - Reconciling `s1_results.json` against `s1_proxy_events.jsonl` resolved two `run_s1.py` reporting defects: (a) `run_s1.py:400` (`first_ev = proxy_ev[0]`) under-counted Hermes tokens whenever `/api/show` `403` preceded `/v1/chat/completions`, and (b) `10/30` of `Ref-OC`'s async `2,234 B` hidden title-gen calls completed after `Ref-OC` exited and bled into adjacent trials (`2` `CR-0`, `3` `H0-Py`, `1` `H0-CLI`, `3` `H-Stock`, `1` `Ref-Codex`).
  - **`CR-0` (`30/30`):** `$0.00111356` (`1,791` P / `0` C / `3,488` O / `2,872` R), `273.5 B` wire (`0 B` sys), `61.0 ms` wall residual, `30.0 ms` CPU, `0` pin injections, `0.00%` billing capture drift.
  - **`H0-Py` (`30/30`):** `$0.00089201` (`19,431` P / `10,004` C / `1,795` O / `1,290` R), `2,450.5 B` wire (`2,167 B` sys), `1,791.3 ms` wall residual, `1,830.0 ms` CPU, `60` `/api/show` 403s.
  - **`H0-CLI` (`30/30`):** `$0.00094324` (`22,161` P / `10,936` C / `1,741` O / `1,228` R), `2,959.5 B` wire (`2,601 B` sys), `1,398.5 ms` wall residual, `1,830.0 ms` CLI-only CPU (excludes daemon), `33` `/api/show` 403s.
  - **`H-Stock` (`30/30`, `57` calls):** `$0.00688785` (`630,502` P / `487,306` C / `5,060` O / `2,920` R), `43,546 B` wire (`13,810 B` sys / `29,384 B` tools), `1,450.2 ms` wall residual, `45` `/api/show` 403s.
  - **`Ref-OC` (`30/30`, `60` calls = `30` main + `30` hidden aux):** `$0.00265958` (`$0.00087109` main + `$0.00178849` hidden title-gen aux = **67.2%** of spend), `241,152` P / `227,566` C / `7,167` O / `5,772` R, `276.9 ms` wall residual, `1,645.0 ms` CPU.
  - **Offline-verified failure classifications (zero additional live calls; no protocol translation added):**
    - **`H-Prod` (`0/0`):** **Benchmark config/harness defect** (`run_s1.py:162` appended duplicate top-level `provider_routing:` key rejected by Hermes strict YAML loader -> fallback `api_port=0` -> Seatbelt `EPERM`).
    - **`Ref-Pi` (`0/30` Run 2; `28` settled `$0.00046451` in Run 1):** **Benchmark harness env defect** (`s0_sandbox.py:376-378` dereferenced `mise` shim symlink to `/opt/homebrew/Cellar/mise/.../bin` with no `node` binary, bypassing fallback -> `rc=127`).
    - **`Ref-Codex` (`0/30`, `$0.00` reconciled):** **Codex Responses-only boundary (`wire_api="chat"` removed in `codex-cli 0.174.0`) + benchmark config (`web_search` enabled by default, blocked pre-dispatch by `s1_proxy.py` `402`; offline-verified removable via `web_search="disabled"`) + untested OpenRouter `/api/v1/responses` provider path (`N/A` in S1).**
- **Hostname-dependent cache caveat (`agent_runtime_helpers.py:1328-1378`):** All arms targeted `127.0.0.1` loopback proxy rather than native `openrouter.ai`.

## Stage S2 Live Results & Phase 0 Closure (2026-12-20 — Phase 0 CLOSED)

- **Phase 0 status:** **CLOSED** without further live benchmarking (`$0.03639408` total live settled spend across S0/S1/S2; historical S1 unresolved reservation `s1-9fa58c7b2ff44ffe` of `$0.35670853` preserved untouched; total committed `$0.39310261` / `$3.00` Phase 0 ceiling).
- **Artifacts (immutable):** `bench/phase0/results/2026-12-20-s2/` (`s2_results.json`, `s2_manifest.json`, `s2_budget_ledger.sqlite`, preflights, companion `S2-RECONCILIATION.md`).
- **Valid empirical findings (`105/105` turns passed across all 7 multi-turn arms; `$0.01093886` / `$1.50` cap; `0` unknown cost; `0` provider escapes; `$0.00` unsettled liability):**
  - `Ref-Pi` (`$0.000555`, `76.7%` cache, `381` reas tok, `0` sink) beat `CR-0` (`$0.000650`, `74.3%` cache, `751` reas tok, `53.2 ms` residual, `20.0 ms` CPU) by `14.5%` on cost via `49.3%` fewer reasoning tokens.
  - `H0-Py` (`$0.001287`) suffered per-turn prefix-cache busting (`35.0%` overall, `2.2%` on T5) vs frozen-session `H0-CLI` (`$0.000812`, `91.6%–93.4%` T4–T5 cache).
  - `Ref-OC` (`$0.001540`, `18` calls) spent `74.5%` of total cost on Turn 1 (incl. 3 async title-gen calls overlapping main completion); `H-Stock` (`$0.002607`, `20` calls) and `H-Prod` (`$0.003488`, `17` calls, `6.28x` `Ref-Pi`) incurred extra tool-call overhead.
  - **Idle hold (`2,100.567 s`):** `0` idle proxy attempts, `0` idle `2xx` calls, `0` idle sink attempts; all 3 Hermes daemons auto-exited cleanly (`rc=0`) at `616.6–648.5 s` (`unmanaged_idle_exit_seconds: 600`), while resident `H0-Py` held for the full `2,100.15 s`.
- **Recorded as unmeasured:** The intended T3->T4 `360 s` pause & cache-retention/expiry comparison in `2026-12-20-s2` is **invalidated and recorded as `unmeasured`** (`turn3_to_turn4_pauses: []` due to `wave_turns is turns[3:]` slice identity bug in `run_s2.py` SHA `4c9abfec...`). Fixed post-run (`run_s2.py` + `test_s2_pause.py`, verified offline with real monotonic T3->T4 elapsed-time checks). Fireworks AI uses volatile LRU KV-caching (*several minutes to several hours*, not a fixed 5-min TTL), so elapsed pause verification does not prove expiry without an observed `cached_tokens` drop.
- **Next Gate (Phase 0 Exit -> Phase 1):** Owner-dispatched **`gpt-6.3-astra` Phase 0 exit & Phase 1 native architecture / Round A storage design review** using `reviews/2026-12-20-phase0-exit-review-package.md` before writing any Phase 1 code.

### Pre-S2 Offline Harness Hardening (Completed in `409880e`, `$0.00` Spend)
1. **Completed offline (2026-12-20, `$0.00` spend):** All 4 Stage S1 harness defects + 3 follow-up correctness concerns fixed, cleared by independent `@oracle` review, and verified via `bench/phase0/test_s1_harness_defects.py` (`8/8` PASS after RED reproduction), `test_s1_breaker.py` (`8/8` PASS), `test_s2_pause.py` (PASS), and `test_s0_containment.py` (PASS, unchanged `s0_containment.sb`, untouched `mock_server.py`):
   - `s0_sandbox.py`: `resolve_real_node_dir()` verifies actual `node` executables after symlink resolution (`mise` shim safe).
   - `run_s1.py`: structured `build_s1_hprod_config()` + strict `validate_yaml_no_duplicate_keys()`, complete `aggregate_trial_proxy_events()` separating `upstream_cumulative_rtt_ms` from merged `upstream_union_wall_ms` (`upstream_overlap_detected`, computing `wall_residual_ms` from union elapsed wall time), explicit registered per-trial/per-arm attribution with quiescence-enforced daemon transitions + post-shutdown reconciliation, and tracked vs `local_external_files` (`*.jsonl`, `-wal`, `-shm`) manifest partitioning.
   - `s1_proxy.py`: strict registered execution-identity validation (`/t/<trial_id>`, `/a/<arm_id>`) rejecting missing/unknown/unbound/mismatched identities (`403`) before dispatch, in-flight daemon quiescence guard (`wait_for_arm_quiescence` + fail-closed rebind refusal), clean `s1-ledger-v2` schema inspecting legacy DBs strictly read-only (`?mode=ro&immutable=1`) BEFORE any mutating PRAGMAs (preserving historical WAL and non-WAL v1 ledgers byte-for-byte untouched), monotonic upstream start/end timestamps, and durable ledger/log flush before returning non-streaming/error HTTP responses.
   - Fresh-checkout manifest portability verified via `git archive HEAD` and documented in `bench/phase0/results/2026-12-20-s1/ARTIFACT-PORTABILITY.md` without modifying historical manifests.
2. **Deferred / unmeasured items carried honestly into Phase 0 exit review (`reviews/2026-12-20-phase0-exit-review-package.md`):**
   - `Ref-Codex` `/v1/responses` live parity on `fireworks/spot/flex` remains untested (`N/A` without protocol translation).
   - Stage S2 T3->T4 `360 s` pause cache-retention comparison is recorded as `unmeasured` (pause bug fixed offline in `run_s2.py` + `test_s2_pause.py`; no supplementary live run dispatched).
   - Simultaneous peak RSS, direct client energy (`J`), cumulative disk I/O, and full daemon-process CPU remain deferred to Phase 1+ instrumentation.

---

## 4. Constraints Carrying Forward

- **Do not modify stock Hermes** (`~/.hermes/hermes-agent`, live `~/.hermes/config.yaml`, or specialist profiles) and do not integrate the uncommitted `fix/openrouter-variant-cost-accounting` worktree.
- **No paid API calls without explicit owner authorization and proxy hard cap enabled.**
- **Never commit secrets, API keys, raw session IDs, Tailscale IPs, or personal data** to this repository.
- **Update ADR verification status** using real execution outputs; supersede rather than silently rewriting accepted ADRs.
