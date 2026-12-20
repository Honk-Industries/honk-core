# Stage S1 Authoritative Reconciliation & Failure Post-Mortem

**Date:** 2026-12-20  
**Scope verdict:** **Scoped success, not universal validation.** Stage S1 proved end-to-end live OpenRouter proxy forwarding, durable SQLite pre-dispatch spending containment (`$1.50` hard cap), exact `fireworks/spot/flex` service-tier execution, `0.00%` unknown-cost rate (`0/430`), `0` provider escapes, and verified `30/30` live comparisons across **5 of 8 arms** (`CR-0`, `H0-Py`, `H0-CLI`, `H-Stock`, `Ref-OC`). Three arms (`H-Prod`, `Ref-Pi`, `Ref-Codex`) did not complete in Run 2 and are preserved honestly without protocol translation or erasure.

Raw Stage S1 artifacts (`s1_results.json`, `s1_proxy_events.jsonl`, `s1_budget_ledger.sqlite`, `s1_sink_events.jsonl`, `s1_containment_preflight.json`, `s1_breaker_preflight.json`, and `s1_manifest.json`) are **unmodified**; this document reconciles `s1_results.json` against the authoritative `s1_budget_ledger.sqlite` and `s1_proxy_events.jsonl`.

---

## 1. Authoritative Ledger Reconciliation (`s1_budget_ledger.sqlite`)

Single durable SQLite ledger (`cap_usd = $1.50`) spanning **Run 1** (interrupted at 600s foreground timeout) and **Run 2** (clean completion, exit code 0):

| Ledger State | Run 1 Count | Run 2 Count | Combined Count | Settled USD | Upstream Inference USD | Retained Liability USD |
|---|---:|---:|---:|---:|---:|---:|
| `settled` (HTTP 200) | 221 | 209 | **430** | **`$0.02545522`** | **`$0.02545522`** | `$0.00000000` |
| `reserved` (interrupted mid-flight) | 1 | 0 | **1** | `$0.00000000` | `$0.00000000` | **`$0.35670853`** |
| `rejected_route` (HTTP 403) | 177 | 138 | **315** | `$0.00000000` | `$0.00000000` | `$0.00000000` |
| `rejected_unpriced` (HTTP 402) | 197 | 180 | **377** | `$0.00000000` | `$0.00000000` | `$0.00000000` |
| **Total** | **596** | **527** | **1,123** | **`$0.02545522`** | **`$0.02545522`** | **`$0.35670853`** |

- **Total committed under `$1.50` cap:** `$0.38216375` (`$0.02545522` settled + `$0.35670853` conservatively retained unresolved reservation); **`$1.11783624` remaining**.
- **Zero `rejected_402`, zero `unsettled_unknown`, zero `unsettled_timeout`, zero `unsettled_error`.**
- **Exact parity between JSONL and SQLite:** `1,122` events in `s1_proxy_events.jsonl` + `1` interrupted in-flight row (`s1-9fa58c7b2ff44ffe`, never completed post-response logging before Run 1 SIGTERM) = `1,123` ledger rows.

### Unresolved Reservation Forensics (`s1-9fa58c7b2ff44ffe`)
- **Timestamp:** `1797763999.188853` (`1.62 s` after `s1-04fcce990d3648ed`, an `H-Stock` turn-1 call of `43,499 B`).
- **Endpoint / Route:** `/v1/chat/completions`, `deepseek/deepseek-v4.1-flash-1214`, `fireworks/spot/flex`.
- **Retained liability:** `candidate_max_usd = $0.35670853` (reverse-computes to `~45,897 B` request body -> `H-Stock` multi-step turn 2 interrupted when the 600s foreground timeout terminated Run 1).
- **Durability proof:** Across Run 1 -> Run 2 restart, `DurableBudgetLedger` retained the full `$0.35670853` conservative reservation without auto-releasing unresolved liability (per `ADR-0007` / `BENCHMARK.md`). Actual upstream OpenRouter charge for that single interrupted call is unconfirmed at proxy level (likely `~$0.0001-$0.0002`, bounded by `$0.35670853`).

---

## 2. Two Aggregation Bugs in Raw `s1_results.json` (Reconciled Below)

Comparing `s1_results.json` against `s1_proxy_events.jsonl` exposed two harness-level accounting defects in `run_s1.py`:

1. **Token under-counting (`run_s1.py:400`):** `first_ev = proxy_ev[0]` extracted tokens only from the first proxy event in each trial window. For Hermes arms (`H0-Py`, `H0-CLI`, `H-Stock`), `proxy_ev[0]` was usually a `403 /api/show` with `usage: None`, causing `s1_results.json` to omit tokens from the subsequent `200 /v1/chat/completions` calls (e.g., `H-Stock` reported `1,145` prompt tokens in `s1_results.json` vs **`630,502`** actual settled prompt tokens).
2. **Cross-trial async bleed from `Ref-OC` (`10` hidden auxiliary calls):** `opencode run` fires a `2,234 B` hidden title-generation call asynchronously. In Run 2, `20` of `Ref-OC`'s `30` hidden aux calls completed inside `Ref-OC`'s own trial window, while **`10` completed after `Ref-OC` exited** and landed in the immediately following interleaved trial's JSONL byte slice (`2` into `CR-0`, `3` into `H0-Py`, `1` into `H0-CLI`, `3` into `H-Stock`, `1` into `Ref-Codex`).
   - This falsely attributed `$0.00011678` (1 HTTP 200) to `Ref-Codex` (actual `Ref-Codex` spend: **`$0.00`**) and `2` proxy-injected pins / `912` cached tokens / `$0.00012732` to `CR-0` (actual `CR-0` cached tokens: **`0`**, proxy-injected pins: **`0`**, billing capture drift: **`0.00%`** across all `30/30` trials).

---

## 3. Reconciled Per-Arm Totals (Run 2 Authoritative Proxy Events, 527 Events = 209 Settled + 318 Rejected)

Every event in Run 2 (`s1_proxy_events.jsonl[595:]`) maps uniquely by `(endpoint, User-Agent, wire_bytes, client_provider)`:

| Arm / Bucket | Correctness (Run 2) | Settled Calls | Rejected Calls (Status / Reason) | Settled Cost (USD) | Prompt Tokens | Cached Tokens | Completion Tokens | Reasoning Tokens | Median Wire (Total / Sys / Tools B) | Proxy Pin Injected |
|---|---:|---:|---|---:|---:|---:|---:|---:|---|---:|
| **Wire Audit (`CR-0`)** | 2/2 | 2 | 0 | `$0.00001508` | 90 | 0 | 39 | 19 | `266.5 / 0 / 0` | 0/2 |
| **`CR-0`** | **30/30** | 30 | 0 | **`$0.00111356`** | **1,791** | **0** | **3,488** | **2,872** | `273.5 / 0 / 0` | **0/30** |
| **`H0-Py`** | **30/30** | 30 | 60 (`403 /api/show`)* | **`$0.00089201`** | **19,431** | **10,004** | **1,795** | **1,290** | `2,450.5 / 2,167 / 0` | 30/30 |
| **`H0-CLI`** | **30/30** | 30 | 33 (`403 /api/show`)* | **`$0.00094324`** | **22,161** | **10,936** | **1,741** | **1,228** | `2,959.5 / 2,601 / 0` | 30/30 |
| **`H-Stock`** | **30/30** | 57 | 45 (`403 /api/show`)* | **`$0.00688785`** | **630,502** | **487,306** | **5,060** | **2,920** | `43,546 / 13,810 / 29,384` | 57/57 |
| **`Ref-OC` (total)** | **30/30** | **60** | 0 | **`$0.00265958`** | **241,152** | **227,566** | **7,167** | **5,772** | *(split below)* | 60/60 |
| └ `Ref-OC` main turns | — | 30 | 0 | `$0.00087109` | 223,731 | 214,030 | 1,691 | 1,207 | `31,006 / 9,815 / 20,886` | 30/30 |
| └ `Ref-OC` hidden aux | — | 30 | 0 | `$0.00178849` | 17,421 | 13,536 | 5,476 | 4,565 | `2,579 / 2,234 / 0` | 30/30 |
| **`H-Prod`** | **0/0** | 0 | 0 (`failed_gateway_start`) | `$0.00000000` | 0 | 0 | 0 | 0 | `N/A` | 0 |
| **`Ref-Pi`** | **0/30** | 0 | 0 (`rc=127` pre-request) | `$0.00000000` | 0 | 0 | 0 | 0 | `N/A` | 0 |
| **`Ref-Codex`** | **0/30** | 0 | 180 (`402 /v1/responses`: `web_search`) | `$0.00000000` | 0 | 0 | 0 | 0 | `44,406.5 / 23,806 / 18,198` | 0 |
| **Run 2 Sum** | — | **209** | **318** (`138` 403 + `180` 402) | **`$0.01251131`** | **915,127** | **735,812** | **19,290** | **14,101** | — | 177/209 |

*\*`138` `/api/show` HTTP 403 events occurred across Hermes arms (`H0-Py`, `H0-CLI`, `H-Stock`), attributed by trial window (`60 + 33 + 45 = 138`).*

### Run 1 Reference Totals (Partial Run Interrupted at 600s, 595 JSONL Events + 1 `reserved`)
- Settled (`221` calls, `$0.01294391`): `WireAudit` (`2`, `$0.00001717`), `CR-0` (`28`, `$0.00090311`), `H0-Py` (`28`, `$0.00084139`), `H0-CLI` (`29`, `$0.00092295`), `H-Stock` (`50`, `$0.00735953`), `Ref-OC` (`28` main `$0.00128389` + `28` hidden aux `$0.00115136`), **`Ref-Pi` (`28` settled calls, `$0.00046451`, `13,359` prompt / `9,108` cached / `1,017` comp / `583` reason, `2,069.5 B` wire / `1,755 B` sys, `753.0 ms` median RTT)**.
- Rejected (`374` calls, `$0.00`): `177` Hermes `/api/show` (`403`), `29` `H-Prod` (`402 provider_mismatch`), `168` `Ref-Codex` `/v1/responses` (`402 disallowed_server_tool_type:'namespace'`).
- Unresolved (`1` row): `s1-9fa58c7b2ff44ffe` (`$0.35670853`, `H-Stock` turn 2).

### Key Economic Findings After Reconciliation
- **`CR-0` billing capture drift:** `0.00%` (`$0.00111356` harness-reported sum == `$0.00111356` proxy-settled sum; exact multiset match across all `30/30` trials; max per-trial rounding difference `5e-9` USD).
- **Why `CR-0` (`$0.00111356`) cost slightly more than `H0-Py` (`$0.00089201`) despite sending `10.8x` fewer prompt tokens (`1,791` vs `19,431`):** `fireworks/spot/flex` charges `8x` more for completion/reasoning tokens (`$0.30/1M`) than uncached prompt tokens (`$0.0375/1M`) and `$0.00` for cached prompt tokens. With a `0 B` system prompt, DeepSeek V4.1 Flash emitted `3,488` completion tokens (`2,872` reasoning) for `CR-0` vs `1,795` (`1,290` reasoning) for `H0-Py` (which also received `51.5%` implicit prompt caching at `$0.00` on its repeated `2,167 B` system prompt).
- **`Ref-OC` hidden auxiliary dominance:** OpenCode's `30` hidden title-generation calls cost **`$0.00178849`** (**67.2%** of `Ref-OC`'s `$0.00265958` total), more than **2x** its `30` main turns (`$0.00087109`).
- **`H-Stock` multi-turn tool inflation:** Stock Hermes executed `57` settled LLM calls for `30` stateless single-turn tasks (`11/30` trials took `2-5` turns due to default tool definitions), driving `$0.00688785` (**6.19x** `CR-0` and **7.72x** `H0-Py`).

---

## 4. Service-Tier Evidence

OpenRouter's `response.provider` returns only `"Fireworks"` (no tier suffix), and `X-OpenRouter-Cache-Status` was `null` on all `430/430` settled responses. Exact service-tier execution on **`fireworks/spot/flex`** is independently proved by unit-rate decomposition across **all `430/430` settled calls** (`0` mismatches at `1e-11` tolerance):

| Component | Observed Rate (430/430 Calls) | `fireworks/spot/flex` Published Rate | Alternative Fireworks Tiers |
|---|---:|---:|---|
| Uncached prompt | `$0.0000000375 / tok` (`$0.0375/1M`) | `$0.0000000375 / tok` | `spot` `$0.075/1M`, `flex` `$0.075/1M`, standard `$0.15/1M` |
| Cached prompt | `$0.0000000000 / tok` | `$0.0000000000 / tok` | `spot` `$0.0015/1M`, standard `$0.003/1M` |
| Completion / reasoning | `$0.0000003000 / tok` (`$0.30/1M`) | `$0.0000003000 / tok` | `flex` `$0.60/1M`, standard `$0.60/1M` |
| `usage.cost == upstream_inference_cost` | **430/430 exact** | — | — |

---

## 5. Offline Root-Cause Analysis of Failed Arms (Zero Additional Live Calls)

| Arm | Observed Failure | Root Cause (Offline Verified) | Classification |
|---|---|---|---|
| **`H-Prod`** | Run 1: `29x` `402 provider_mismatch`. Run 2: `0/0`, `failed_gateway_start` (`PermissionError: EPERM` on `listener.bind`). | Run 1 preserved live `~/.hermes/config.yaml`'s 4-provider `provider_routing.models["deepseek/deepseek-v4.1-flash-1214"].only` list. Run 2 (`run_s1.py:162`) appended a duplicate top-level `provider_routing:` YAML key as raw text; stock Hermes's strict duplicate-key YAML parser rejected `config.yaml` (`found duplicate key "provider_routing"`), fell back to `gateway.api_port: 0`, and Seatbelt blocked binding outside `INTERNAL_PORT`. | **Benchmark configuration / harness defect** (not a Hermes or provider defect). |
| **`Ref-Pi`** | Run 1: `28` settled calls (`OpenAI/JS 6.40.0`, `$0.00046451`). Run 2: `0/30`, `rc=127` in `~23 ms`, `0.0 ms` CPU, `0` proxy requests. | `s0_sandbox.py:376-378` runs `Path(shutil.which("node")).resolve().parent`. In Run 2's background non-interactive shell, `shutil.which("node")` hit `~/.local/share/mise/shims/node`, a symlink to `/opt/homebrew/Cellar/mise/2026.12.11/bin/mise`. `.resolve().parent` added `/opt/homebrew/Cellar/mise/2026.12.11/bin` (which has **no `node` binary**) and bypassed the `else:` `mise/installs/node` fallback. `pi`'s `#!/usr/bin/env node` failed immediately with POSIX `127`. | **Benchmark harness environment defect** in `s0_sandbox.py` (not a Pi or provider defect). |
| **`Ref-Codex`** | Run 1: `168x` `402` (`namespace`). Run 2: `180x` `402` (`web_search`); `0` settled calls, `$0.00` reconciled spend. | (1) **Harness constraint:** `codex-cli 0.174.0` explicitly removed Chat Completions (`wire_api = "chat"` exits `rc=1`: *"`wire_api = 'chat'` is no longer supported"*), so Codex speaks only OpenAI `/v1/responses`. (2) **Benchmark config + breaker policy:** Default `codex exec` attaches `9` tools (`function`, `namespace`, `web_search`, `~44.4 KB` payload); `s1_proxy.py` intentionally blocked `web_search` pre-dispatch (`402`) to prevent unbounded server-managed multi-generation spend. Offline testing confirmed top-level `web_search = "disabled"` strips `web_search` cleanly (leaving `8` `function`/`namespace` tools) without protocol translation. (3) **Provider compatibility:** Because `s1_proxy.py` blocked all `/v1/responses` calls pre-dispatch, live OpenRouter `/api/v1/responses` compatibility on `fireworks/spot/flex` remains **empirically untested (`N/A`)**; no protocol translation was introduced. | **Combined:** Codex Responses-only harness boundary + benchmark config (`web_search` default) + untested OpenRouter `/v1/responses` provider path. |
