# Milestone 1C macOS-Only Offline Certification Contract

- **Version:** 1.0 (frozen 2026-12-20T23:00:29Z, before final certification execution)
- **Scope:** macOS `arm64` / APFS only, strictly offline (`$0.00` benchmark inference spend).
- **Open / out of scope:** FreeBSD 15.2 / ZFS (Lando2) remains **OPEN / UNVERIFIED**. No Phase 2 work, no cancellation/pause/resume/steer, no runtime optimization.
- **Precedence:** Accepted ADRs (`ADR/0001`-`0007`) > `PRD.md` > `ARCHITECTURE.md` > `BENCHMARK.md` > `RESEARCH.md` > `HANDOFF.md`.

## 1. Frozen Inputs

| Input | SHA-256 |
|---|---|
| `bench/phase0/results/2026-12-20-s0-native-time-supplement/s0_native_time_results.json` | `1d943597d987b4f9c22837328f42d8e25a6f75824e2ae988855e66ede6500bd1` |
| `bench/phase0/results/2026-12-20-s0-native-time-supplement/s0_native_manifest.json` | `16380bd84bff5522c11945dd6344e54ee6277c55a3c84eee34d846bfdeb6d6de` |
| `bench/phase0/native_time_runner.py` | `23676fc6b041795203c9f34addf2f60463d55e9671326b8625f79b1e604c1432` |
| `bench/phase0/s0_containment.sb` | `8237981cb2593243f95f773cb9ee3e8a7f9d28ed54602a528cfe5e968c7a1aa1` |
| `bench/phase0/mock_server.py` | `9ee19d93735de3e0818bb343bd12f0add3a820bebdb3713d81114a66e7972c68` |
| `bench/phase0/fixtures.json` | `3ac5ba3516d0d57ee4a5da0ea0d3d18e9542f70a770e913df903125a9fc29a30` |
| `Cargo.toml` | `ab650f1128d9d23751b22d97fd6cf5d282ad52365b0fdcf66cba0ae8aff6abb2` |
| `Cargo.lock` | `bf570b05c036178045fe4917c73b6ca650b97b9f6240c11994a4c01e7cd27085` |
| `target/release/honk` (`3,292,440 B`) | `4e46aba06e714929ba7232f8f8dd1bc9527f29e313f5e86290b75579993ac344` |

Source baseline: worktree `phase1/m1b-honk-native` @ `6027312599dad5c065565504ade4387ff26ba12b`; canonical `main` @ `a703f4237d885fac7af67896570854967816b614`. The certification runner records SHA-256 hashes of its own script, checker, contract, and all inputs in `m1c_manifest.json`.

## 2. Preliminary Evidence Provenance (Preserved, Not Admitted as Final Run)

`bench/phase1/results/2026-12-20-m1c-macos/` was generated at `2026-12-20T22:37:33Z` by earlier runner/checker revisions (manifest-input SHA-256 `17a78f...` and `eb37a4...`, both since superseded). Independent validation on 2026-12-20 found:

- Manifest artifact hashes match on disk; measured inputs (`native_time_runner.py`, `s0_containment.sb`, `mock_server.py`, `fixtures.json`, `Cargo.toml`, `Cargo.lock`, `honk` binary) match the frozen inputs above; 15/15 trial summaries and strict/wire/billing assertions recompute exactly; negative containment preflight passed with the historical profile hash.
- Its `containment_and_integrity=false` was caused solely by comparing live stock Hermes HEAD (`53720f7b...`, clean before/after) to the archived Phase 0 pinned SHA; stock Hermes was not used or modified in that run.
- Its earlier checker had oracle-identified blockers (regex TOML dependency parsing/SPDX fail-open; five-suite coverage mapping overclaimed through reused test pass; fixed `WORKSPACE_INHERITED` acceptance) and its runner coupled B4 measurement validity to a performance win.
- Because the run predates this frozen contract and used superseded wrapper/checker revisions, it is **preliminary diagnostic evidence only** and is preserved intact. The final certification run executes under this contract into a new output directory after targeted independent protocol review.

## 3. Measurement Protocol (B4)

Reuses unchanged Phase 0 utilities:

- **Fixtures/lifecycle:** 5 frozen fixtures (`S0-P1`..`S0-P5`) x 3 replicas = 15 trials; random fixture order per replica with seed `20261220`; fresh OS process per trial; cold = replica 1, warm = replicas 2-3 against the initialized scratch tree.
- **Mock/containment:** `mock_server.py` on loopback ephemeral port with fixed `15.0 ms` delay, sink port, scrubbed credential-free env (synthetic sentinel key only), unchanged `s0_containment.sb` (writes limited to scratch; external network, unrelated loopback, sentinel credentials, keychain IPC denied).
- **Arm invocation:** `target/release/honk run --config <config> --prompt <fixture prompt> --no-store`; config pins loopback `base_url`, model `deepseek/deepseek-v4.1-flash-1214`, `provider_only ["fireworks/spot/flex"]`, `allow_fallbacks=false`, `expected_response_provider="s0-mock"`, `api_key_env=OPENROUTER_API_KEY`, non-local route with synthetic settled cost `$0.000123` per call.
- **Time instruments:** controller `time.monotonic_ns()` around `sandbox-exec -> /usr/bin/time -> honk` for wall; `/usr/bin/time -p -o` for client + reaped descendant CPU. CPU scope `client_reaped_descendants`; `/usr/bin/time -p` floor-centisecond truncation has one-sided quantization uncertainty `[0, +20) ms` per trial on combined user+system (`10 ms` per field). Reported medians carry at least that uncertainty; two-arm worst-case band `40 ms`.
- **Exclusions preserved:** unreaped/orphaned descendants, external daemon CPU, simultaneous multi-process peak RSS, direct client energy (`J`), cumulative disk I/O. Real provider billing/tokens are `N/A` offline. No energy is inferred from CPU or latency.

### B4 Baseline Recomputation

Mechanically recompute cold/warm medians from passed trials in the immutable `s0_native_time_results.json` (verify its manifest SHA first) and require exact match to the admitted baselines:

| Arm | Cold wall ms | Warm wall ms | Cold CPU ms | Warm CPU ms | CPU scope |
|---|---:|---:|---:|---:|---|
| `CR-0` | 178.311 | 170.873 | 30 | 35 | client + reaped descendants |
| `Ref-Codex` | 177.651 | 165.807 | 80 | 85 | client + reaped descendants |
| `Ref-Pi` | 486.042 | 427.755 | 410 | 400 | client + reaped descendants |
| `H0-CLI` | 1,443.535 | 1,463.929 | 1,820 | 1,815 | CLI client only; excludes daemon |
| `H0-Py` | 1,814.727 | 1,822.595 | 1,750 | 1,730 | client + reaped descendants |

### B4 Measurement Validity vs Performance Acceptance

- **B4 measurement validity (binding certification gate):** PASS iff baseline checkpoints match exactly; negative containment preflight passes; 15/15 trials execute with `returncode=0`, `wall_status=ok`, `cpu_status=ok`, no timeout, exactly 1 mock request and 0 sink events; historical artifact integrity passes. Correctness is judged by B5 separately so a valid unfavorable or failed-correctness measurement remains visible evidence.
- **Materiality (preserved unchanged from Phase 0 native-time runner):** `abs(median delta) >= 50 ms` AND `|ln(ratio)| >= ln(1.10)` AND 95% paired task-level bootstrap CI excludes 1 (`n=5` fixtures, 2,000 resamples, fixed seed offsets).
- **Performance acceptance (reported separately, not part of measurement validity):** PASS iff honk cold **and** warm wall times are materially lower than admitted `CR-0` under the preserved criteria, and no admitted baseline (`CR-0`, `Ref-Codex`, `Ref-Pi`, `H0-Py`, `H0-CLI`) is materially faster than honk on cold or warm wall. Comparisons remain separate by phase; non-significant CIs are reported as such (not forced into superiority). CPU is reported with the `20 ms` floor-quantization uncertainty and conservative upper bound (`median + 20 ms`); because honk CPU may floor to `0 ms`, CPU is not used for fine-grained superiority claims.
- `<= 50 ms` wall and `<= 20 ms` CPU remain explicitly **unmeasured stretch targets**, never binding thresholds.

## 4. Correctness and Accounting (B5)

- **B5 PASS (binding certification gate)** iff:
  1. Strict assertion self-tests accept exact outputs and reject substring-in-garbage token answers, garbage-wrapped/extra-key JSON, bool-as-int JSON, and padded/extra lines.
  2. Every mandatory fixture trial passes strict assertion: exact full response for token fixtures, full-response JSON parse with exact key set and exact type/value equality for JSON fixture, exact non-padded ordered lines for line fixtures.
  3. Every trial has wire hygiene: exactly 1 mock POST for the matching fixture, 0 sink events, 0 B system prompt, 0 tools, `allow_fallbacks=false`, `provider_routing_keys=["allow_fallbacks","only"]`.
  4. Every trial's synthetic `usage.cost` is captured as exact `PicoUsd` integer `123,000,000` picos, status `settled`, all 15 exact integers sum to `1,845,000,000` with no floating-point arithmetic, plus Rust accounting suite exact conservation/rounding/tri-state checks.
  5. All failed/unexpected trials remain in `trials` and `attempted` counts with diagnostics; none are discarded.
- **Exact accounting fixtures:** verified-zero, missing, null, malformed, negative, excessive, duplicate/idempotent and interrupted-usage behaviors are exercised by the Rust `test_b5_exact_pico_usd_conservation_and_rounding` suite and B3 recovery suite; synthetic mock capture conservation is verified separately and never presented as real provider billing.

## 5. ADR-0005 Enforcement

- **Complexity:** handwritten core `< 10,000` physical LOC; each core file `< 1,000` physical LOC (files reaching threshold flagged, no artificial splitting); report full per-file counts.
- **Dependencies:** direct dependency allowlist `{libc, serde, serde_json, sha2, ureq}` verified from `cargo metadata --offline --locked --filter-platform <host>` (Cargo's authoritative resolver), lockfile transitive inventory, banned-crate audit, and SPDX permissive audit for active-host packages from Cargo metadata (plus local registry manifest fallback for cached target-specific packages). Unavailable evidence is retained explicitly and never treated as verified; on this host two target-specific lockfile crates are expected to be listed as unavailable offline evidence.
- **Five zero-tolerance invariant suites, each mapped 1:1 to a dedicated passing test (`--exact`, exactly 1 passed, 0 failed):**
  1. Accounting conservation.
  2. Zero idle / unsolicited inference (ephemeral CLI: 1 invoke = 1 request, no delayed/extraneous request).
  3. Disabled-component zero storage I/O (`--no-store` leaves working/runtime tree untouched).
  4. Fail-closed policy, configuration, and CLI enforcement.
  5. Interrupted mutation recovery (real SIGKILL crash matrix).
- **Whole-system metrics:** core LOC, active-host and lockfile transitive crate counts, release binary bytes, external CLI contracts, 0 daemons, 0 privileged OS interfaces, verified macOS/APFS vs unverified FreeBSD/ZFS.

## 6. Independent Verification and Artifact Integrity

- Negative Seatbelt containment preflight must pass before trials: external egress, unrelated loopback ports, sentinel credentials, key escrow/escape binaries, protected-target writes all blocked; mock/sink/scratch positive controls allowed.
- Historical Phase 0 result artifacts verified against archived manifests (mismatch fails; listed-but-absent historical streams recorded explicitly).
- New run artifacts receive a SHA-256/size manifest; tracked worktree files remain unchanged during the run.
- Targeted independent review of protocol/changes occurs before final benchmark execution. `@oracle` independently reviews final implementation, protocol, evidence, and any blocking findings. Unresolved blockers prevent a PASS verdict.
- Final verdict: **PASS** = B4 measurement validity + B5 + ADR-0005 + containment/integrity all PASS and no unresolved blocking oracle findings; performance acceptance reported separately (favorable or unfavorable valid evidence). **CONDITIONAL PASS** = certification evidence valid but a non-blocking limitation/unknown remains; **BLOCKED** = validity/correctness/enforcement/review blocking failure.
