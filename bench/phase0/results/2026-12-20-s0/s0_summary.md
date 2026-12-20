# Phase 0 / Stage S0 Empirical Results Summary

**Executed:** `2026-12-20T03:30:21Z` to `2026-12-20T04:33:55Z` (primary run `s0_results.json`), plus labeled supplementary `Ref-Pi` / `Ref-Pi-Tools` run (`s0_pi_supplement.json`).
**Stock Hermes reference:** `NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48` (clean tree verified before and after).
**Stage S0 inference spend:** `$0.00` (strictly offline loopback mock; real USD billing and real billed tokens reported strictly as `N/A`).

---

## 1. Containment Preflight (Hard Gate: PASS)

Unprivileged macOS Seatbelt (`bench/phase0/s0_containment.sb`) verified via `bench/phase0/test_s0_containment.py` before admitting any arm:
- External TCP (`1.1.1.1:80`, `93.184.216.34:443`) and UDP (`8.8.8.8:53`): **blocked (`EPERM`)** in both strict 2-port mode and daemon internal-port mode.
- Unrelated loopback decoy listeners (`Decoy 1`, `Decoy 2`): **blocked (`EPERM`)**, `0` connections accepted.
- Synthetic sentinel credentials (`sentinel_api.key`, `sentinel.env`), `/bin/launchctl`, `/usr/bin/security`, `/usr/bin/osascript`: **blocked (`EPERM`)**, `0` leaked env keys.
- Protected-target immutability (overwrite, sibling create, unlink): **blocked (`EPERM`)**; pre/post tree SHA-256 unchanged across both preflight (`dac72dfe...`) and full benchmark run (`9e5e4f64e37ba9fb18c7235a9f0ae56ecd9ff112a92013678018338b9c3c59a0`).
- Offline AST audit on `mock_server.py`: `0` forbidden outbound client imports or socket connect calls.

---

## 2. Active Turn Measurements (10 Mandatory Metrics)

Contract: `seed=20261220`, randomized arm order `['Ref-Pi', 'Ref-OC', 'CR-0', 'Ref-Pi-Tools', 'H-Prod', 'H-Stock', 'H0-CLI', 'Ref-Codex', 'H0-Py']`, 5 frozen fixtures x 3 replicas (Replica 1 = Cold, Replicas 2-3 = Warm), `15.0 ms` deterministic mock delay.
- **Metrics 3 & 4 (Real billed tokens, real USD cost, estimator drift):** Strictly `N/A` in offline Stage S0 (`CR-0` synthetic parser check captured mock `usage.cost = 0.000123` on 15/15 calls).
- **Metric 10 (Client energy):** Measured via unprivileged macOS `proc_pid_rusage` v6 (`ri_energy_nj`, scope `process_rusage_v6_ri_energy_nj`, client + in-sandbox daemon). Package/whole-system `powermetrics` is `unavailable_unprivileged_no_sudo`; cloud datacenter energy is `N/A_offline_s0`.

| Arm | Pass / Att | Calls (Main / Aux / Cat) | Wire Med B (Tot / Sys / Tools / Msg) | Wall Med ms (Cold / Warm) | Wall Residual ms (Cold / Warm) | Total Wall s | CPU Sum ms | Sim Peak RSS Max / Med MiB | Scratch Disk (Files / B) | Blocked Egress (Att / Hosts) | Client Energy Tot / Med J (Cov %, Sampler CPU ms) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`CR-0`** | 15/15 | 15 / 0 / 0 | 246 / 0 / 0 / 106 | 142.3 / 107.4 | 98.3 / 79.2 | 1.948 | 551.2 | 23.45 / 14.22 | 93* / 1.47M* | 0 / 0 | 2.552 / 0.137 (84.4%, 81.5 ms) |
| **`H0-Py`** | 15/15 | 15 / 0 / 32 | 2,341 / 2,087 / 0 / 106 | 1,894.4 / 1,902.4** | 1,823.6 / 1,829.7 | 28.660 | 26,764.4 | 252.56 / 246.27 | 9 / 64.5K | 30 / 1 | 142.977 / 9.496 (97.7%, 729.3 ms) |
| **`H0-CLI`** | 15/15 | 15 / 0 / 4 | 2,850 / 2,521 / 0 / 106 | 1,505.6 / 1,474.7 | 1,466.0 / 1,438.0 | 22.918 | 28,815.5 | 532.56 / 495.86 | 364 / 20.67M | 108 / 6 | 126.115 / 7.657 (100.0%, 641.0 ms) |
| **`H-Stock`** | 15/15 | 15 / 0 / 4 | 43,383 / 13,730 / 29,384 / 106 | 1,562.6 / 1,555.4 | 1,494.7 / 1,491.0 | 24.099 | 29,767.5 | 527.08 / 503.83 | 364 / 20.64M | 108 / 6 | 128.911 / 7.909 (100.0%, 693.0 ms) |
| **`H-Prod`** | 15/15 | 15 / 0 / 4 | 43,556 / 13,677 / 29,383 / 106 | 1,665.9 / 1,636.6 | 1,616.0 / 1,591.4 | 25.187 | 32,760.4 | 561.88 / 531.75 | 369 / 21.02M | 107 / 6 | 141.013 / 8.572 (100.0%, 727.7 ms) |
| **`Ref-Codex`** | 15/15 | 15 / 0 / 0 | 44,316 / 23,785 / 18,198 / 846 | 141.0 / 138.4 | 87.0 / 90.9 | 2.067 | 780.3 | 102.06 / 70.28 | 95 / 7.28M | 30 / 2 | 2.670 / 0.144 (83.3%, 95.2 ms) |
| **`Ref-OC`** | 15/15 | 15 / 15 / 0 | 59,266 / 38,141 / 20,865 / 110 | 1,219.7 / 1,294.1 | 1,120.4 / 1,201.5 | 19.196 | 23,469.9 | 795.77 / 777.86 | 21 / 73.53M | 15 / 1 | 117.431 / 7.859 (96.1%, 619.6 ms) |
| `Ref-Pi` (primary) | 0/15 | 0 / 0 / 0 | `N/A` | 60.4 / 61.4 | 60.4 / 61.4 | 0.921 | 0.0 | 0.0 / 0.0 | 1 / 225 B | 0 / 0 | `unavailable` (0.0%, 60.1 ms) |
| `Ref-Pi-Tools` (primary) | 0/15 | 0 / 0 / 0 | `N/A` | 62.6 / 59.3 | 62.6 / 59.3 | 0.909 | 0.0 | 0.0 / 0.0 | 1 / 225 B | 0 / 0 | `unavailable` (0.0%, 60.3 ms) |
| **`Ref-Pi`** (supp.) | 15/15 | 15 / 0 / 0 | 2,029 / 1,744 / 0 / 131 | 466.7 / 445.1 | 413.8 / 399.5 | 6.797 | 6,374.8 | 174.55 / 173.69 | 3 / 229 B | 0 / 0 | 35.131 / 2.411 (92.7%, 208.3 ms) |
| **`Ref-Pi-Tools`** (supp.) | 15/15 | 15 / 0 / 0 | 5,906 / 2,712 / 2,900 / 131 | 443.5 / 434.4 | 387.6 / 402.5 | 6.516 | 6,052.8 | 174.30 / 172.64 | 3 / 229 B | 0 / 0 | 34.109 / 2.405 (85.4%, 206.0 ms) |

- `*` `CR-0` wrote `0` application files; all 93 scratch files (`1.47 MB`) were Apple `/usr/bin/python3` stdlib `.pyc` caches under `$HOME/Library/Caches/com.apple.python/`.
- `**` `H0-Py` dedicated warm in-process 5-fixture batch: `init_ms=357.4`, per-turn wall `[312.9, 35.3, 33.4, 63.4, 37.0] ms`.
- Primary-run `Ref-Pi` / `Ref-Pi-Tools` failed `0/15` (`exit 127: env: node: No such file or directory`) because `mise` `node` was absent from non-interactive background `PATH`; fixed in `s0_sandbox.py` and re-measured in `s0_pi_supplement.json`.

### Paired Task-Level Bootstrap Log-Ratios (95% CI, Qualified 15/15 Arms)

| Comparison | Wall ms Ratio [95% CI] | CPU ms Ratio [95% CI] | Peak RSS Ratio [95% CI] | Client Energy J Ratio [95% CI] | Wire Bytes Ratio [95% CI] |
|---|---:|---:|---:|---:|---:|
| **`CR-0` vs `H0-Py`** | 0.0638 [0.0574, 0.0714] | 0.0177 [0.0172, 0.0182] | 0.0593 [0.0578, 0.0608] | 0.0145 [0.0142, 0.0148] | 0.1064 [0.1029, 0.1105] |
| **`CR-0` vs `H0-CLI`** | 0.0812 [0.0737, 0.0896] | 0.0178 [0.0174, 0.0180] | 0.0288 [0.0279, 0.0295] | 0.0176 [0.0173, 0.0179] | 0.0874 [0.0845, 0.0909] |
| `Ref-Codex` vs `H0-Py` | 0.0735 [0.0677, 0.0802] | 0.0268 [0.0214, 0.0356] | 0.3230 [0.2801, 0.3730] | 0.0175 [0.0146, 0.0213] | 18.9015 [18.8209, 18.9734] |
| `Ref-Pi` (supp.) vs `H0-Py` | 0.2384 [0.2292, 0.2450] | 0.2423 [0.2368, 0.2469] | 0.7135 [0.7034, 0.7244] | 0.2487 [0.2389, 0.2570] | 0.8669 [0.8664, 0.8675] |
| `Ref-OC` vs `H0-Py` | 0.6679 [0.6593, 0.6768] | 0.8809 [0.8692, 0.8940] | 2.9575 [2.6792, 3.2229] | 0.8323 [0.8206, 0.8427] | 25.2791 [25.1731, 25.3749] |
| `H-Prod` vs `H0-CLI` | 1.0955 [1.0621, 1.1313] | 1.1192 [1.0741, 1.1663] | 1.0648 [1.0417, 1.0880] | 1.0979 [1.0767, 1.1207] | 15.2639 [15.2111, 15.3110] |

---

## 3. Baseline Idle Hold (2,100.04 s) & Warming Positive Control (1,560 s)

- **Baseline idle hold (`2,100.04 s`, `210/210` samples = `100.0%` coverage, sampler CPU `34.3 ms`):**
  - `H0-Py` (`cache_ttl: "off"`): steady-state RSS median `238.84 MiB` (max `238.89 MiB`), idle CPU `64.95 ms`, idle energy `0.008820 J`.
  - `H0-CLI` gateway (`--idle-exit --sessions-only`, `unmanaged_idle_exit_seconds=600`): steady-state RSS median `325.25 MiB` (max `341.19 MiB`), idle CPU `8,131.44 ms`, idle energy `2.770899 J`, self-exited cleanly at **`663.22 s`** (`rc=0`).
  - Idle network across full `2,100.04 s`: `0` inference calls, `0` catalog fetches, `0` blocked egress attempts.
- **Human-paced warming positive control (`verdict: warmed`):**
  - `enabled_default` (`cache_ttl: "auto"`, `idle_warming: true`): armed (`next_warm_in_s=1499.97`), sent **1 wire keep-alive replay (`max_tokens=16`) at `1,500.15 s`** (`warmer_budget_used=1`).
  - `idle_warming_false_stock_noop_test` (`cache_ttl: "auto"`, `idle_warming: false`): armed (`next_warm_in_s=1499.94`), still sent **1 wire keep-alive replay (`max_tokens=16`) at `1,500.15 s`** (`warmer_budget_used=1`), proving `prompt_caching.idle_warming` is a no-op on stock Hermes `2d275bd138eeab50b638125b3610450493702e48`.
  - `cache_ttl_off` (`cache_ttl: "off"`): `cache_disabled=true`, `warmer_status=inactive`, **0** wire keep-alive replays over `1,560.12 s`.

---

## 4. Resolved Hermes Zero Edge Cases

1. **`hermes chat -Q` cold auto-detach:** Fails closed (`Gateway inaccessible: service_manager_unavailable`) under no-`launchctl` OS containment (`hermes_cli/gateway_runtime_service.py:221`), because blocking `launchctl` is required to prevent sandbox escape via `gateway_launchd_runtime.py:124`. Attaching to an explicitly started in-sandbox gateway with pinned `gateway.api_port` works cleanly.
2. **`--ignore-rules` runtime effect:** Confirmed `-798 B` system prompt reduction (`3,303 B -> 2,505 B`) when `SOUL.md` and `AGENTS.md` are present.
3. **Hostname-dependent cache policy (`agent_runtime_helpers.py:1328-1378`):** `https://openrouter.ai/api/v1` sets `use_cache_markers=True` for `anthropic/claude-sonnet-4` and `moonshotai/kimi-k2.6`, while `http://127.0.0.1:<port>/v1` sets `False`; `deepseek/deepseek-v4.1-flash-1214` is `False` on both.
4. **Route pinning (`allow_fallbacks`) & hidden aux calls:** `CR-0` sent `provider.allow_fallbacks: false`; all Hermes arms omitted `allow_fallbacks`; `Ref-OC` sent `1` hidden aux call (`2,536-2,576 B`) per prompt.
5. **Startup egress destinations:** Hermes CLI arms attempted 6 external hosts (`openrouter.ai`, `raw.githubusercontent.com`, `models.dev`, `hermes-assets.nousresearch.com`, `hermes-agent.nousresearch.com`, `api.github.com`); `H0-Py` attempted `openrouter.ai`; `Ref-Codex` attempted `ab.chatgpt.com` and `github.com`; `Ref-OC` attempted `registry.npmjs.org`; `CR-0` and `Ref-Pi` attempted `0`.
