# M1C Reporting Clarifications (Owner-Accepted)

These clarifications reconcile reporting for the accepted macOS M1C evidence (`bench/phase1/results/2026-12-20-m1c-macos-r2/`). They do not alter measured artifacts, acceptance thresholds, or the `$0.00` benchmark spend; the frozen run manifest remains the authoritative artifact-integrity record.

## 1. Direct median ratios vs bootstrap ratio estimators

The runner reports two distinct quantities:

- **Direct median ratio:** ratio of the two reported arm medians (for example, `Honk-Native` cold median `54.903 ms` / `CR-0` cold median `178.311 ms` = `0.3079x`).
- **Bootstrap ratio estimator:** paired task-level geometric mean of per-fixture median ratios with 95% bootstrap CI (`0.4392x` cold, CI95 `[0.2554, 0.8996]` for `CR-0`). The materiality decision uses this paired estimator and its CI, not the direct ratio of arm medians.

| Baseline | Direct median ratio cold / warm | Bootstrap estimator cold / warm |
|---|---|---|
| `CR-0` | `0.3079x / 0.5185x` | `0.4392x / 0.4643x` |
| `Ref-Codex` | `0.3090x / 0.5344x` | `0.4066x / 0.5134x` |
| `Ref-Pi` | `0.1130x / 0.2071x` | `0.1428x / 0.1867x` |
| `H0-CLI` | `0.0380x / 0.0605x` | `0.0481x / 0.0549x` |
| `H0-Py` | `0.0303x / 0.0486x` | `0.0396x / 0.0441x` |

## 2. Active-host dependency verification vs full-lockfile SPDX verification

- **Active-host dependency verification (macOS `aarch64-apple-darwin`) is complete:** Cargo metadata verified all `5` direct dependencies against the allowlist and all `74` active-host external crates; `0` disallowed or banned crates.
- **Full-lockfile SPDX verification is incomplete:** the lockfile lists `87` external crates. SPDX license checks verified `85` (`74` active-host plus `11` cached target-specific) and found `0` non-permissive. Two target-specific crates, `openssl-probe 0.1.6` and `schannel 0.1.31`, are absent from the active host graph and local offline cargo cache; their license evidence is explicitly retained as unavailable (`spdx_unavailable_evidence`, `spdx_verification_complete: false`) and is not reported as verified.

## 3. Host-load interpretation

The final run recorded host load averages `[3.70, 4.08, 4.15]` versus S0 `[1.94, 1.43, 1.40]` with no same-session `CR-0` anchor. These are different host conditions, and higher load does not establish the sign or magnitude of any bias. No claim is made that higher host load necessarily makes the measured performance advantage conservative or that exact ratios are load-controlled; the measured ratios describe this run under its recorded conditions.
