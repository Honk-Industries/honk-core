# Phase 1 Exit Review Remediation Disposition (2026-12-20)

Independent reviewer: GPT-6.3 Astra (`reviews/2026-12-20-phase1-exit-review-gpt-6.3-astra.md`, archived verbatim).
Reviewed base commit: `d956048808cb8fe73ae392125a5eb3d4d8f34767`.
Code correction commit: `36f56e516981176fd43bbd8b864ac71792f2ae46`.

## Final Gates

| Gate | Initial Astra verdict | Post-remediation disposition |
|---|---|---|
| Phase 1 closure | NO-GO | **GO**, mandatory findings resolved and verified; final docs/merge/push follow this commit |
| Candidate 1 canonical storage admission | CONDITIONAL GO | **GO** within documented process-crash/APFS+ZFS scope; corrected FreeBSD native verification passed (F12) |
| Phase 2 implementation entry | NO-GO | **GO after Phase 1 closure**, limited to recommended read-only single-tool slice only on explicit start |
| Unrestricted real-world tool execution | NO-GO | **NO-GO** remains; explicit bounded worker and negative confinement controls required |

## Finding Disposition

| ID | Severity | Finding | Owner | Disposition |
|---|---|---|---|---|
| F1 | Critical | Restored thread could dispatch with original unresolved effect | DS1214 | **FIXED AND VERIFIED**: lineage + exact-intent ledger binding; stale/older and concurrent racing copies fail closed; regression `exit_restored_backup_cannot_dispatch_after_original_uncertain_effect` expects exactly 2 POSTs; `@oracle` verified TOCTOU fixed under ledger lock |
| F2 | Critical | Strict cap not a demonstrated upper bound; overrun settlement could exceed cap | DS1214 | **FIXED AND VERIFIED**: live provider strict-cap refused; loopback/local only with required `prompt_transform_overhead_bps` bounded envelope; overrun/token-bound violation -> durable `AccountingBreach` preserving reported exposure including excessive cost, blocking further reservations; oracle verified URL-userinfo bypass fixed |
| F3 | High | Corrupt length could truncate committed records | Astra | **FIXED AND VERIFIED** locally by Astra, native FreeBSD `22/22` PASS, macOS `22/22` PASS; historical M1A spike same pattern preserved with broader claim superseded |
| F4 | High | Operation ID alone could settle unrelated reservation | Astra | **FIXED AND VERIFIED** with lineage/digest binding; foreign receipt regression passes both hosts |
| F5 | High | Missing tokens could manufacture verified-zero billing | Astra | **FIXED AND VERIFIED**; explicit valid token/detail requirements |
| F6 | High | JSON numeric conversion undermined exact arithmetic | Astra | **FIXED AND VERIFIED** via existing `serde_json` `raw_value` feature; lockfile unchanged |
| F7 | High | Incomplete SSE/malformed successful responses accepted | Astra | **FIXED AND VERIFIED** locally and FreeBSD; failures retain reservation |
| F8 | High | Receipt/conversation publication separable | Astra | **FIXED AND VERIFIED** fail-closed continuation; partial-turn regression passes both hosts |
| F9 | High | Reconciliation raced live writer | Astra | **FIXED AND VERIFIED** exclusive writer lock + barrier; active-writer regression passes |
| F10 | High | Unknown replay not idempotent; liability mislabeled | Astra | **FIXED AND VERIFIED** byte-idempotent unknown replay; unsettled/breach reporting separated |
| F11 | Medium | Reservation summary disagreed with replay | Astra | **FIXED AND VERIFIED** summary matches replay |
| F12 | High | Corrected cross-platform implementation not yet certified | DS1214 | **FIXED AND VERIFIED**: FreeBSD 15.2 clean clone at `36f56e5` build PASS, 22/22 tests PASS, ADR-0005 PASS; `bench/phase1/results/2026-12-20-freebsd-corrected-36f56e5/` |

## Verification Evidence

- macOS: `cargo test --offline --locked` -> **22/22 PASS**; `cargo build --release --locked --offline` PASS; `python3 scripts/check_adr0005.py` -> `all_passed: true`; release binary `3,402,632 B` SHA-256 `bdfde02178c30a08cf47c8f2183d5d5d02a0cb0114ce3a78d43af522a90754bf`.
- FreeBSD 15.2: clean clone at `36f56e5`; `cargo build --release --locked --offline` PASS (`42.39 s`); `cargo test --offline --locked` -> **22/22 PASS**; ADR-0005 checker `all_passed: true`; binary `4,560,136 B` SHA-256 `4e6620d807816f2e40cb86bc54704099de7e73796fa3801b24cdba1c9d655021`.
- ADR-0005 after corrections: core physical LOC **4,157** / 9 files (budget 10,000; max `src/ledger.rs` **961** < 1,000 review threshold; keep headroom in mind); direct dependencies **5** unchanged (only existing `serde_json` `raw_value` feature enabled); active-host external crates 74 macOS / 70 FreeBSD; lockfile 87; full-lockfile SPDX incomplete offline (2 macOS / 16 FreeBSD target-only unavailable retained); 5/5 distinct invariant tests.
- Independent targeted `@oracle` verification: first pass found two concrete blockers in DS1214 corrections (URL userinfo loopback bypass; lineage TOCTOU outside ledger lock); both fixed minimally and `@oracle` follow-up returned **PASS** with no blocking findings.
- No benchmark rerun: no confirmed defect invalidates admitted timing measurements; M1C timing evidence remains attributed to accepted `8f3c365` and is not attributed to corrected binaries. Retained `m1c_manifest.json` artifacts remain 3/3 verified; its input snapshot now differs from current tree for three expected post-acceptance changes: `scripts/check_adr0005.py` (platform-label correction), `Cargo.toml` (`raw_value` feature), and `target/release/honk` (rebuilt corrected binary; historical hash `4e46aba0…` recorded in manifest, historical binary not committed). Historical inputs are preserved at `8f3c365`.

## Remaining Limitations / Non-Blocking Notes

- FreeBSD OS containment remains unimplemented and not certified; Linux unverified.
- Physical hardware power-loss durability remains unverified on both platforms.
- Live strict-cap dispatch is intentionally refused until a defensible provider-enforced billing contract exists; ordinary live usage capture is unaffected.
- Pre-first-intent snapshot has no lineage marker; ledger duplicate-op rejection still blocks replay.
- Breach detection covers valid 2xx reported costs/token bounds; non-2xx responses retain full reservation as `UnsettledLiability`.
- Reasoning/completion token bound checks individual fields; additive-billing providers would need revisit.
- `src/ledger.rs` at 961/LOC leaves limited headroom before 1,000-line review threshold; review decomposition before adding more ledger logic.
- Existing `cargo clippy` findings (lockfile truncation explicitness and two multi-argument frame functions) are pre-existing non-blocking cleanup.

## Recommended Phase 2 Entry Milestone (Not Implemented)

After Phase 1 closure/publication, the smallest useful vertical slice is an explicitly enabled, single read-only tool round trip inside one bounded ephemeral worker: deterministic local mock inference -> structured request for one allowlisted file read -> policy check -> OS-confined execution -> bounded result -> one final mock inference. Acceptance requires default blank invocation unchanged, disabled/unsupported backends fail closed, no live credentials/keychain/unrelated files/privileged fds/unrestricted network, path/traversal/symlink/output/size bounds, bounded request/tool/spend/time, durable intent before consequential operation with no automatic replay, safe-boundary cancellation, and synthetic negative confinement controls. Exclude unrestricted shell, filesystem mutation, provider-managed tools, paid inference, MCP, delegation, background daemons, generalized backend frameworks, and container orchestration.
