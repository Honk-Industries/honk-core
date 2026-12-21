# FreeBSD 15.2 / ZFS Corrected Native Verification (F12)

- **Date:** 2026-12-20
- **Host:** Lando2, FreeBSD 15.2-RELEASE amd64 (`x86_64-unknown-freebsd`), rustc/cargo 1.98.1
- **Revision verified:** `36f56e516981176fd43bbd8b864ac71792f2ae46` (Phase 1 exit review remediation, includes Astra F3-F11 and DS1214 F1/F2/F3-F11 corrections)
- **Isolation:** clean clone from exported branch bundle in a new directory; existing accepted `8f3c365` evidence preserved separately.
- **Commands:**
  - `cargo build --release --locked --offline` -> PASS (`42.39 s`)
  - `cargo test --offline --locked` -> **22 passed, 0 failed**
  - `python3 scripts/check_adr0005.py --out adr0005-report.json` -> `all_passed: true` (core LOC `4,157`, max `src/ledger.rs 961`, 5 allowlisted direct deps, active-host `70` external crates, lockfile `87`, SPDX `71` verified / `16` unavailable retained, 5/5 distinct invariant tests)
- **Corrected release binary:** `honk-freebsd-corrected`, `4,560,136 B`, SHA-256 `4e6620d807816f2e40cb86bc54704099de7e73796fa3801b24cdba1c9d655021`
- **Scope:** native correctness/accounting/recovery/complexity verification only. No benchmark rerun; historical performance measurements remain attributed to the accepted `8f3c365` revision. No sudo, OS package installs, or host configuration changes.
