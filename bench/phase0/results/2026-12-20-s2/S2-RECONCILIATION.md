# Stage S2 Live Run Reconciliation & Partial Invalidation (`2026-12-20-s2`)

All raw Stage S2 artifacts in this directory (`s2_results.json`, `s2_manifest.json`, `s2_budget_ledger.sqlite`, preflight JSONs, and local gitignored `*.jsonl` logs) are preserved **byte-for-byte immutable**.

## 1. Validity Classification

| Measurement Scope | Status | Basis |
|---|---|---|
| **Multi-turn state retention & correctness (3 x 5 turns, 7 arms, zero leaked answers)** | **VALID** | `105/105` turns passed (`15/15` on every arm); `0` unknown-cost calls; `0` provider escapes; `100%` settled on pinned `Fireworks` (`$0.0109388625` / `$1.50` cap). |
| **Intra-conversation prompt caching, hidden auxiliary calls, tool-call inflation, wire/CPU/union-wall timing** | **VALID** | Exact per-trial registered attribution (`s1-ledger-v2`), monotonic interval-union wall timing (`Ref-OC` T1 async overlap isolated), zero unsettled liabilities (`$0.00`). |
| **Post-turn `>=35-minute` (`2,100 s`) idle hold (`>1,500 s` warming horizon)** | **VALID (with daemon-exit scope note)** | Held `2,100.567 s` (`h0py_ready: true`, `idle_held_s: 2100.15 s`, `0` idle proxy attempts, `0` idle `2xx` calls, `0` idle sink attempts). All 3 Hermes daemons exited cleanly (`rc=0`) past their `600 s` `unmanaged_idle_exit_seconds` timer (`H-Stock` `616.6 s`, `H0-CLI` `644.2 s`, `H-Prod` `648.5 s`); resident `H0-Py` remained alive for the full `2,100 s`. |
| **Intended T3->T4 `360 s` pause & cache-retention / cache-expiry comparison** | **UNMEASURED (Invalidated)** | `turn3_to_turn4_pauses: []` (`s2_results.json:32`). `run_s2.py` (`4c9abfec...`) checked `if wave_turns is turns[3:]`, which compared two fresh list slices and evaluated `False`, skipping all 3 pauses. Fixed post-run in `run_s2.py` + `test_s2_pause.py` (offline verified with real monotonic elapsed-time assertions). Per owner Phase 0 closure decision, no supplementary live run was dispatched; T3->T4 cache retention/expiry across pauses is recorded as **unmeasured**. |

## 2. Reconciled Per-Arm Summary (`15` Turns Each, `3` Conversations x `5` Turns)

| Arm | Passed | Settled Calls | Actual Cost (USD) | Prompt Tok | Cached Tok | Cache Hit | Comp / Reas Tok | Wall Med (ms) | Residual Med (ms) | Client CPU Med (ms) | Sink Blocked |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`Ref-Pi`** | **15/15** | 15 | **`$0.00055544`** | 41,314 | 31,678 | 76.68% | 647 / 381 | 1,112.8 | 353.5 | 420.0 | 0 |
| **`CR-0`** | **15/15** | 15 | `$0.00064963` | 35,059 | 26,032 | 74.25% | 1,037 / 751 | 964.6 | **53.2** | **20.0** | 0 |
| **`H0-CLI`** | **15/15** | 15 | `$0.00081248` | 45,244 | 28,770 | 63.59% | 649 / 376 | 2,242.6 | 1,455.1 | 1,870.0* | 107 |
| **`H0-Py`** | **15/15** | 15 | `$0.00128722` | 43,879 | 15,362 | **35.01%** | 726 / 431 | 2,550.8 | 1,780.7 | 1,830.0 | 31 |
| **`Ref-OC`** | **15/15** | 18 (+3 aux) | `$0.00153979` | 155,027 | 122,238 | 78.85% | 1,034 / 701 | 1,943.4 | 1,119.4 | 1,590.0 | 15 |
| **`H-Stock`** | **15/15** | 20 (+5 extra) | `$0.00260673` | 288,495 | 229,710 | 79.62% | 1,341 / 832 | 2,487.7 | 1,545.6 | 1,870.0* | 146 |
| **`H-Prod`** | **15/15** | 17 (+2 extra) | `$0.00348762` | 244,915 | 157,816 | 64.44% | 738 / 381 | 2,537.3 | 1,578.2 | 1,940.0* | 137 |
| **`Ref-Codex`** | N/A | — | — | — | — | — | — | — | — | — | — |

\* Daemon-backed arms (`H0-CLI`, `H-Stock`, `H-Prod`) report `cli_client_only_excludes_daemon` CPU (not directly comparable to standalone client CPU). Ledger total: `$0.0109388625` across `115` settled calls + `115` `rejected_route` (`/api/show` `403` probes); `$0.00` in-flight or unsettled liability.

## 3. Provider Prompt-Cache Horizon Verification (Fireworks AI)

Per official Fireworks AI prompt-caching documentation (`https://docs.fireworks.ai/guides/prompt-caching`):
- Fireworks uses an **implicit prefix-matching volatile LRU KV-cache** (not a fixed 5-minute TTL): cached prompts remain *"for at least several minutes"* and *"up to several hours"* depending on model, replica load, and deployment configuration, evicting oldest entries first under pressure.
- **Consequence:** A `360 s` pause on `fireworks/spot/flex` measures **6-minute retention survival**, NOT guaranteed cache expiry. Cache expiry may only be claimed when an empirical probe crosses the eviction horizon and observes `cached_tokens` drop to `0` (or near-0) across a monotonically verified pause.

## 4. Phase 0 Closure Status

Phase 0 is **CLOSED** without further live benchmarking. The skipped T3->T4 pause / cache-retention comparison is recorded as **unmeasured** (deferred; not claimed). The pause defect is fixed offline (`bench/phase0/run_s2.py` + `bench/phase0/test_s2_pause.py`) for future benchmark stages. Total Phase 0 full-precision live OpenRouter spend across S0 (`$0.00`), S1 (`$0.025455225` settled + `$0.35670853` unresolved historical reservation `s1-9fa58c7b2ff44ffe`), and S2 (`$0.0109388625` settled, `$0.00` unsettled): **`$0.0363940875` settled** (`$0.3931026175` committed including historical S1 unresolved reservation) against the `$3.00` Phase 0 ceiling.

