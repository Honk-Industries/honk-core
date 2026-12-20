# Stage S1 Artifact Portability & Fresh-Checkout Verification

Historical `s1_manifest.json` (2026-12-20) is preserved **unmodified** alongside all raw S1 artifacts.

## Tracked vs External Local Artifacts in Historical `s1_manifest.json`

| Artifact in `s1_manifest.json` | Git Status (`.gitignore`) | Present on Fresh Checkout | Verified SHA-256 & Size Match |
|---|---|---|---|
| `s1_breaker_preflight.json` | Tracked | Yes | Yes |
| `s1_budget_ledger.sqlite` | Tracked | Yes (legacy v1 schema; preserved read-only) | Yes |
| `s1_containment_preflight.json` | Tracked | Yes | Yes |
| `s1_results.json` | Tracked | Yes | Yes |
| `s1_proxy_events.jsonl` | Ignored (`*.jsonl`) | No (local workstation external artifact) | Local workstation only |
| `s1_sink_events.jsonl` | Ignored (`*.jsonl`) | No (local workstation external artifact) | Local workstation only |

Additional tracked reconciliation companions added post-run (outside historical `s1_manifest.json`): `S1-RECONCILIATION.md`, `s1_reconciliation.json`, and this file.

## Forward-Looking Manifest Partitioning
Starting with the post-S1 harness fix (`bench/phase0/run_s1.py`), newly generated manifests partition tracked artifacts under `"files"` and local gitignored raw logs (`*.jsonl`) under `"local_external_files"`, so fresh checkouts validate 100% of `"files"` without missing-file false failures. Verified via `bench/phase0/test_s1_harness_defects.py` (`fresh_checkout_manifest_portability`, `git archive HEAD`).
