# honk-core Phase 0 Exit & Phase 1 Design Review Package (`gpt-6.3-astra`)

- **Date:** 2026-12-20
- **Repository:** `Honk-Industries/honk-core` (branch `main`)
- **Phase 0 Closure Commit:** `56e976d82467820596c3a5def959a976e874057c` (doc reconciliation + review package follow-on commit on `main`; see §1)
- **Phase 0 Status:** **CLOSED (`GO` per `reviews/2026-12-20-phase0-exit-review-gpt-6.3-astra.md`)** without further live benchmarking (`$0.0363940875` full-precision settled / `$0.3931026175` committed incl. preserved S1 liability vs `$3.00` ceiling).
- **Review Target:** Phase 0 -> Phase 1 exit gate, native Rust minimal core architecture, Round A storage spike design (`APFS` + `ZFS`), recovery/accounting contracts, and Phase 1 acceptance criteria (reconciled post-review with binding gates `B1`–`B5`).

---

## 1. Authoritative Reference Map & Settled Decisions (Read First; Do Not Duplicate)

Precedence (`AGENTS.md` §1): Accepted ADRs (`ADR/0001`–`0007`) > `PRD.md` > `ARCHITECTURE.md` > `BENCHMARK.md` > `RESEARCH.md` > `HANDOFF.md`.

| Document | Lines | Role |
|---|---:|---|
| `AGENTS.md` | 40 | Operating rules, binding invariants vs preferences vs hypotheses, complexity & review gates |
| `PRD.md` | 93 | Product objective (work per USD / J / s independently, correctness as hard constraint), blank-by-default single-shot vs opt-in loops/local inference |
| `ARCHITECTURE.md` | 159 | 4-layer minimal core (`honk` ephemeral worker + conditional thin `honk-node` with zero compile-time LLM deps and zero ambient creds) |
| `BENCHMARK.md` | 101 | Phase 0 S0–S2 methodology, abort gates, Phase 0->1 execution gate, Phase 1–3 zero-tolerance invariant suites |
| `RESEARCH.md` | 270 | Cumulative cross-harness lessons register (`L-01`–`L-13` in §3.1) and non-committal experimental backlog (§5) |
| `HANDOFF.md` | 144 | Consolidated volatile state, Phase 0 S0–S2 closure status, unresolved items |
| `ADR/0001`–`0007` | 601 | Accepted binding decisions (index in `ADR/README.md`) |
| `reviews/2026-12-19-independent-reviews-gpt-6.3-astra.md` | 582 | Prior discovery-phase `gpt-6.3-astra` review (findings reconciled in `dbc9b61`) |

**Settled product decisions (do not reopen without contradictory evidence):**
- Independent native harness (`honk-core`) over Hermes fork/reimplementation (`ADR-0001`).
- 5-axis decoupling & two-binary workspace split (`honk` + conditional `honk-node` with zero LLM deps/ambient creds, `ADR-0002`, `ADR-0005`, `ADR-0006`).
- Blank-by-default single-shot (`1 invoke = 1 HTTP request`, `0 B` mandatory prompt/tools/aux) with explicit opt-in multi-tool loops, delegation, and local inference (`PRD.md` §2).
- Fail-closed configs/caps/confinement, provider-settled `usage.cost` vs nullable `unknown`, atomic pre-dispatch reservations retaining unsettled liability (`ADR-0003`, `ADR-0005`, `ADR-0006`, `ADR-0007`).
- Single authoritative store per thread + rebuildable indexes + scoped read-only protected-target hygiene + Round A (`Cand 1` framed log vs `Cand 4` per-thread non-WAL SQLite) before Round B (`ADR-0007`).

### Verified Phase 0 Commit Lineage (Selected Milestones)
- `dbc9b6175bc6f44caefd4bff68adcc19a33644c5` — Reconcile prior `gpt-6.3-astra` findings, uphold product vision, archive reviews
- `be6fdddda9d9efffdc7cf50a0b6bdf2a379878bf` — Stage S0 offline harness, containment, and initial S0 archive
- `96fc819a158ab443df959c1cce36499dcc087768` — Close Stage S0 with `@oracle`-reviewed native-utility wall/CPU supplement
- `3b3e0c4378b31baa3aa93b707a20fe7b223eb21e` — Stage S1 scoped live benchmark, reconciliation, lessons register (`RESEARCH.md`), and `AGENTS.md`
- `409880eab4eea9aeafd1f5984a5770ccf3d05455` — Fix all 4 S1 harness defects + daemon quiescence + read-only legacy ledger check + interval-union wall timing
- `56e976d82467820596c3a5def959a976e874057c` — Close Phase 0 with Stage S2 immutable evidence, pause fix (`run_s2.py` + `test_s2_pause.py`), and reconciled docs

---

## 2. Phase 0 Evidence Inventory & Offline Reproduction

All raw S0/S1/S2 result artifacts are preserved immutable on disk. Gitignored raw event logs (`*.jsonl`) are workstation-local external artifacts and explicitly excluded from fresh-checkout manifests (`ARTIFACT-PORTABILITY.md`, `s2_manifest.json` `local_external_files`).

| Stage / Directory | Status | Tracked Files & Manifest Check | Spend (Read-Only Ledger) |
|---|---|---|---|
| `bench/phase0/results/2026-12-20-s0/` | Original S0 archive; polling rankings **historical/unvalidated** | 6 tracked; 5/5 result artifacts SHA-match; 7/8 harness files match (`s0_sandbox.py` later fixed in `409880e`) | `$0.00` (offline) |
| `bench/phase0/results/2026-12-20-s0-audit-supplement/` | **INVALID / NOT ADMITTED** (retained with `INVALID.md`, `VALIDATION-STATUS.md`; collector disabled) | 5 tracked (no manifest) | `$0.00` |
| `bench/phase0/results/2026-12-20-s0-native-time-supplement/` | **VALID / ADMITTED** S0 wall/CPU evidence (9/9 arms, 135/135 PASS, `@oracle` PASS) | 4 tracked; 3/3 artifacts + `native_time_runner.py` + `s0_containment.sb` SHA-match | `$0.00` |
| `bench/phase0/results/2026-12-20-s1/` | **SCOPED SUCCESS** (5/8 arms 30/30; 3 failures preserved & classified in `S1-RECONCILIATION.md`) | 8 tracked; 4/4 tracked manifest artifacts SHA-match (`s1_proxy.py`/`run_s1.py` updated later in `409880e`); 2 external `*.jsonl` | `$0.025455225` settled (`430` calls) + `$0.35670853` retained (`s1-9fa58c7b2ff44ffe`) = `$0.382163755` committed |
| `bench/phase0/results/2026-12-20-s2/` | **VALID** multi-turn (7/7 arms `105/105`) + `2,100.6 s` idle hold; T3->T4 `360 s` pause **UNMEASURED (invalidated)** (`S2-RECONCILIATION.md`) | 7 tracked; 5/5 tracked manifest artifacts SHA-match (`run_s2.py` pause-fixed post-run in `56e976d`); 2 external `*.jsonl` | `$0.0109388625` settled (`115` calls), `$0.00` unsettled |

**Verified `$0.00` offline reproduction commands (all exit `0` at `56e976d`):**
```bash
python3 bench/phase0/test_s0_containment.py      # Seatbelt isolation + protected-target immutability
python3 bench/phase0/test_s1_breaker.py          # 8/8 pre-dispatch 402 cap, fail-closed unpriced, crash/restart retention
python3 bench/phase0/test_s1_harness_defects.py  # 8/8 shim node, structured YAML, attribution, quiescence, RO legacy DB, union wall, git archive portability
python3 bench/phase0/test_s2_pause.py            # Real monotonic T3->T4 pause verification + negative checks
```

---

## 3. Review Scope Brief (9 Focus Areas)

### 3.1 Experimental Validity & Limitations Across S0–S2
- **What is empirically validated:**
  - Unprivileged macOS Seatbelt loopback containment (`s0_containment.sb` SHA `8237981c...`), zero ambient credential access, protected-target immutability.
  - S0 admitted wall/CPU baselines (`9/9` arms, `135/135` PASS, `/usr/bin/time -p` + `time.monotonic_ns()`, centisecond CPU quantization up to `20 ms` uncertainty): `CR-0` `178.311 ms` cold / `170.873 ms` warm wall & `30 / 35 ms` CPU vs `Ref-Codex` `177.651 / 165.807 ms` & `80 / 85 ms` vs `Ref-Pi` `486.042 / 427.755 ms` & `410 / 400 ms` vs `H0-CLI` `1,443.535 / 1,463.929 ms` wall & `1,820 / 1,815 ms` CLI-only CPU vs `H0-Py` `1,814.727 / 1,822.595 ms` & `1,750 / 1,730 ms`.
  - S0 warming positive control (`1,500.15 s`): proved Hermes `idle_warming: false` is a no-op and only `cache_ttl: "off"` disabled warming.
  - S1 pinned OpenRouter accounting (`deepseek/deepseek-v4.1-flash-1214` on `fireworks/spot/flex`): `430/430` settled calls verified `usage.cost == upstream_inference_cost`, `0` unknown cost, `0` provider escapes, exact unit-rate decomposition (`$0.0375/1M` uncached prompt, `$0.00` cache read, `$0.30/1M` output/reasoning), and real crash-interruption liability retention (`$0.35670853`).
  - S2 multi-turn (`105/105` across all `7` arms, `$0.0109388625` settled, `0` unknown cost, `0` provider escapes): `Ref-Pi` (`$0.00055544`, `381` reas tok, `76.7%` cache) recorded `14.5%` lower cost alongside `49.3%` fewer reasoning tokens than `CR-0` (`$0.00064963`, `751` reas tok, `74.3%` cache, `53.2 ms` residual, `20.0 ms` CPU; observed correlation, not isolated causal proof); `H0-Py` dropped to `35.01%` cache (`2.17%` T5; minute-boundary volatility is an inferred hypothesis) vs `H0-CLI` (`62.31%`/`61.90%` T2/T3, `93.43%`/`91.57%` T4/T5); `Ref-OC` spent `74.55%` across all `6` Turn-1 calls (3 main + 3 overlapping async title-gen); `H-Stock` (`$0.00260673`, `20` calls) and `H-Prod` (`$0.00348762`, `17` calls, `6.28x` `Ref-Pi`) incurred extra tool calls.
  - S2 `2,100.567 s` idle hold: `0` idle proxy/sink events; Hermes daemons auto-exited (`rc=0`) at `616.6–648.5 s` (`unmanaged_idle_exit_seconds: 600`), while newly launched resident `H0-Py` (loaded with saved history) held `2,100.15 s`.
- **Explicit measurement limitations & unmeasured dimensions:**
  1. **T3->T4 `360 s` pause cache-retention comparison is `UNMEASURED`:** Skipped in `2026-12-20-s2` due to `wave_turns is turns[3:]` slice bug (fixed offline in `run_s2.py` + `test_s2_pause.py`; not re-run). Also Fireworks uses volatile LRU KV-caching (*several minutes to several hours*), not a fixed 5-min TTL.
  2. **Loopback hostname caveat:** All S1/S2 arms hit `127.0.0.1` proxy rather than native `openrouter.ai`; Hermes hostname-dependent cache logic (`agent_runtime_helpers.py:1328-1378`) may behave differently on native endpoints.
  3. **S1 partial arm coverage:** `H-Prod` (YAML duplicate key) and `Ref-Pi` (`mise` node shim) failed in S1 before offline fixes (both passed `15/15` in S2); `Ref-Codex` (`codex-cli 0.174.0` Responses-only) remains `N/A` on `fireworks/spot/flex` without protocol translation.
  4. **Deferred physical metrics:** Simultaneous peak RSS, direct client energy (`J` via `powermetrics` / RAPL / `proc_pid_rusage`), cumulative disk write-amp, and full daemon-process CPU (daemons report `cli_client_only_excludes_daemon`).
  5. **S2 idle daemon-exit horizon:** Because Hermes daemons auto-exited at `~617–649 s`, only resident `H0-Py` was tested continuously past `1,500 s`.

### 3.2 Translating Empirical Findings into Phase 1 Native Requirements
From `RESEARCH.md` §3.1 (`L-01`–`L-13`):
1. **Blank-by-default single-shot (`CR-0` parity+):** `0 B` system prompt, `0` tools, `0` `/api/show` or catalog probes, `1 invoke = 1 HTTP request`, explicit `allow_fallbacks: false` and `X-OpenRouter-Cache: false` (when cache-off requested).
2. **Byte-identical multi-turn prefix stability (S2 `L-13`):** Never inject per-turn clock timestamps or volatile metadata ahead of static system instructions/history (directly prevents `H0-Py`'s `35%` cache collapse).
3. **Opt-in concise instruction profile (`L-09`, `L-13`):** Keep `0 B` blank default (`ADR-0001`), while supporting an explicit opt-in minimal profile so Phase 1 can test whether concise instructions capture `Ref-Pi`'s `-49%` reasoning-token reduction without paying tool/context bloat.
4. **Zero silent auxiliary / tool / startup overhead (`L-09`, `L-10`, `L-13`):** Zero hidden title-gen, suggestions, or unrequested tool schemas; deterministic `unmanaged_idle_exit` where any resident helper exists.
5. **Fail-closed config, attribution, and timing (`L-12`):** Reject duplicate and unknown config keys at startup; verify resolved real executables under scrubbed `PATH`; attach registered run/turn correlation IDs pre-dispatch; sum every attributable generation and separate cumulative upstream RTT from monotonic interval-union wall time.

### 3.3 Minimal Rust Architecture & Dependency Boundaries
Proposed Phase 1 Cargo workspace (`ADR-0005` `<10,000` handwritten core LOC, `<1,000` LOC/file; `honk` Layer 1–2 binary only in Phase 1; **do NOT build `honk-node` yet** until Exp C justifies it):
- **Core modules (single crate or 2 tight crates — `honk-core` lib + `honk` bin, plus isolated `bench/storage-round-a` bench bin):**
  - `config`: strict TOML/JSON loader rejecting unknown & duplicate keys fail-closed; zero ambient env credential harvesting without explicit config/flag.
  - `route`: explicit pinned `(provider, model, provider_only, allow_fallbacks=false)` request builder; OpenAI-compatible `/v1/chat/completions` JSON + SSE streaming parser.
  - `ledger`: durable atomic pre-dispatch reservation & settlement accounting (`usage.cost`, verified `$0.00` vs nullable `unknown`, retained unsettled liability on crash/timeout/`unknown`).
  - `store`: single authoritative thread store (selected empirically by Round A below; zero dual-store split).
  - `cli`: blank single-shot + explicit multi-turn `--thread <id>` + read-only `inspect` (strictly zero side effects on protected targets and zero spend/resume authority).
- **Proposed minimal dependency posture (review target — challenge every crate!):**
  - **Synchronous HTTP/TLS for Phase 1 `honk` (`ureq` + `rustls` or native minimal HTTP/1.1 over `rustls`) vs `tokio`+`reqwest`:** Blank single-shot + single-stream multi-turn needs zero async executor overhead (`tokio` pulls ~40+ crates, slows compile, inflates binary size and startup). Challenge: is synchronous `ureq`/`rustls` (or direct `rustls` + minimal HTTP/1.1) strictly better for Phase 1, or does Phase 2 streaming/cancellation/parallel tools justify a minimal async runtime later?
  - `serde` + `serde_json` (JSON wire + config); minimal CLI arg parser (`lexopt` or manual `std::env::args` instead of `clap` derive bloat).
  - `rusqlite` (`bundled` feature evaluated vs system `libsqlite3` on macOS/FreeBSD) kept isolated in the Round A benchmark harness until Round A chooses Cand 1 vs Cand 4.
  - CI checks: `cargo-deny` (SPDX license + crate allowlist + transitive audit) and handwritten LOC budget check.

### 3.4 Round A Storage Benchmark Design (`ADR-0007`, Reconciled with Binding Gates `B1`–`B2`)
Benchmark the exact `ADR-0007` candidates BEFORE selecting Phase 1 production storage:
- **Candidate 1:** ASCII-framed **hash-chained** append-only log, external content-addressed blobs, and `flock` single-writer ownership.
- **Candidate 4:** per-thread SQLite with **`journal_mode=DELETE`**, **`BEGIN IMMEDIATE`**, read-only readers, and separate recovery.
- **Workloads & Correctness Oracle (verified BEFORE comparative timing — `B1`, `B2`):**
  1. Single-shot stateless (`--no-store`): verifies **zero storage-related initialization or I/O** when storage is disabled (`ADR-0005`).
  2. Multi-turn append (`1`, `10`, `100`, `1,000` turns; inline and external-blob payloads): measure p50/p95/p99 commit latency (reporting sample sizes honestly), logical payload bytes, application write bytes, filesystem allocation deltas, and peak RSS.
  3. Read-only live inspection (`inspect`/`list`) on a protected-target directory: verify **byte-for-byte SHA-256 immutability** of DB/log/blob files and parent directory (refusing hot-journal recovery mutation on live DBs; reserve `?mode=ro&immutable=1` strictly for frozen snapshots).
  4. Bounded systematic crash matrix (`<=3` operations post-barrier `SIGKILL` + deterministic partial-write fault injection across header/payload/trailer and SQLite rollback-journal transitions): verify recovery oracle (every acknowledged event survives; unacknowledged op absent or complete+classified; interior corruption never silently discarded; zero auto-retry; explicit refusal rather than implicit repair on open; explicitly distinguished from hardware power-loss durability).
  5. Concurrent-writer containment: single-writer logical ownership across multi-step operations (`flock` vs SQLite `BEGIN IMMEDIATE`) so concurrent writers serialize or fail closed without corruption.
  6. Quiesced/consistent backup & index-free recovery: copy consistent authoritative store + blobs (deleting any disposable index) -> verify `100%` logical event sequence and payload digest parity.
- **Round B escalation trigger:** Pursue Round B only if Round A demonstrates a concrete, measured bottleneck that materially affects an intended workload and neither Cand 1 nor Cand 4 satisfies the requirement (no arbitrary `>5x` automatic trigger).

### 3.5 APFS (Honk, macOS arm64) & ZFS (Lando2, FreeBSD 15.2 amd64) Durability Semantics
- **macOS APFS (Honk):** `fcntl(fd, F_FULLFSYNC)` requests stronger flushing than POSIX `fsync()`; verify actual return values, file sync, and parent-directory durability after atomic rename/unlink. On SQLite, `PRAGMA synchronous=FULL` and `PRAGMA fullfsync=ON` are separate controls (`synchronous=EXTRA` additionally syncs the directory after rollback-journal unlink in `DELETE` mode).
- **FreeBSD 15.2 ZFS (Lando2):** Synchronous ZIL commitment is not synonymous with flushing a full transaction group; record exact dataset `sync`, `recordsize`, `compression`, and `atime` properties (`sync=disabled` invalidates a durability claim).
- **Honesty boundary (`ADR-0007`):** Process `SIGKILL` and fault-injection tests verify atomic publication and torn-write recovery against OS page-cache/file semantics, NOT hardware power-loss durability.

### 3.6 Native macOS & FreeBSD 15.2 Build & Execution Strategy (`ADR-0006`)
- **Targets:** `aarch64-apple-darwin` (Honk, macOS 27.3) and `x86_64-unknown-freebsd` (Lando2, FreeBSD 15.2-RELEASE; verified SSH-accessible on tailnet, zero Python/Hermes installed).
- **Build posture:** Native compilation directly on Honk (macOS arm64) and directly on Lando2 (FreeBSD 15.2 `pkg install rust` or `rustup`, avoiding brittle macOS->FreeBSD C-sysroot cross-compilation headaches especially if `rusqlite`/C `libsqlite3` is linked!). Pure-Rust Cand 1 (`std` + zero C FFI) would make cross-compile trivial; Cand 4 (`sqlite3` C lib) favors native FreeBSD compilation or static musl/FreeBSD sysroot.
- **Execution boundary:** Phase 1 proves single-binary native execution + Round A storage + accounting on both macOS and FreeBSD; OS-native tool sandboxing (`sandbox-exec`/Seatbelt vs FreeBSD `capsicum`/jails + optional Apple Container backend) remains cleanly separated behind Phase 2's `ExecutionBackend` contract (`ADR-0006`).

### 3.7 Crash Recovery, Authority Revalidation & Durable Accounting
- **Pre-dispatch write-ahead sequence (`ADR-0006`, `ADR-0007`):**
  1. Validate config, route pin, pricing bound, and strict cap -> atomically persist `(run_id, turn_id, correlation_id, candidate_max_usd, state=RESERVED_IN_FLIGHT)` + durable barrier **before** opening socket / writing HTTP bytes.
  2. Dispatch single HTTP request (`1 invoke = 1 request`, no silent retries).
  3. On response: record settled `usage.cost` (or explicit `unknown` when missing or `0.0` with nonzero tokens, never `0.0` placeholder), transition row to `SETTLED` (releasing excess reservation) OR `UNSETTLED_UNKNOWN` / `UNSETTLED_TIMEOUT` / `UNSETTLED_ERROR` (retaining `candidate_max_usd` liability!).
  4. On crash between step 1 and step 3: row remains `RESERVED_IN_FLIGHT` -> classified on restart as `UNCERTAIN_EXTERNAL_EFFECT`, retaining full reservation liability with **zero automatic retry**.
- **Read-only inspection vs resume authority:**
  - `honk inspect <thread>` / `honk ledger status` opens storage strictly read-only (`O_RDONLY` / `?mode=ro&immutable=1`), never requires API keys, never writes/creates sidecars, and carries zero authority to spend or resume.
  - `honk resume <thread>` / `honk ledger reconcile` requires explicit invocation + revalidates current cap/route policy + credentials before dispatching any new request or clearing an uncertain liability.

### 3.8 Proposed Phase 1 Implementation Sequencing & Measurable Acceptance Criteria
1. **Milestone 1A — Round A Storage Spike (Honk APFS + Lando2 ZFS, `$0.00` live spend):**
   - Implement minimal Cand 1 (CRC32C ASCII-framed log) and Cand 4 (per-thread non-WAL SQLite) harnesses.
   - Run identical workload + `<=3`-op `SIGKILL` crash matrix + concurrent-writer + index-free backup recovery + read-only protected-target immutability suite on **both** Honk (APFS) and Lando2 (ZFS).
   - Freeze winner (or justify Round B) in an implementation ADR.
2. **Milestone 1B — Minimal Native `honk` Binary (Layer 1–2, `$0.00` offline -> bounded Exp A):**
   - Blank single-shot (`0 B` prompt, `1 invoke = 1 HTTP request`), stateful multi-turn (`--thread`), strict config/route pinning, durable pre-dispatch reservation ledger, read-only `inspect`, zero-init disabled features.
   - Native binary verified on both macOS arm64 (Honk) and FreeBSD 15.2 amd64 (Lando2).
3. **Milestone 1C — `ADR-0005` Zero-Tolerance Invariant Suites + Exp A Baseline Comparison (Binding Gates `B4`, `B5`):**
   - **Correctness (hard gate, `B5`):** `100%` pass using exact-output / structural JSON contracts (no substring-in-garbage passes) on S0 offline fixtures (`5x3`), S1 single-turn fixtures (`10x3`), and S2 multi-turn fixtures (`3x5`), separated cleanly from stage-execution completion.
   - **Overhead vs admitted Phase 0 native-time baselines (`B4`, mechanically recomputed from `s0_native_time_results.json`):**
     - Admitted S0 baselines: `CR-0` `178.311 ms` cold / `170.873 ms` warm wall & `30 / 35 ms` CPU; `Ref-Codex` `177.651 / 165.807 ms` & `80 / 85 ms`; `Ref-Pi` `486.042 / 427.755 ms` & `410 / 400 ms`; `H0-CLI` `1,443.535 / 1,463.929 ms`; `H0-Py` `1,814.727 / 1,822.595 ms` & `1,750 / 1,730 ms` (report `/usr/bin/time -p` `<=20 ms` CPU quantization uncertainty; keep `<=50 ms` wall / `<=20 ms` CPU strictly as unmeasured stretch targets, never evidence-derived gates).
     - Wire overhead (blank single-shot): **`0 B`** system prompt, **`0 B`** tools, **`0`** `/api/show` or catalog probes, **`0`** sink-blocked egress, **`0`** hidden aux calls.
     - Multi-turn prefix determinism: **`100%` byte-identical serialized prefix/history** across turns `1..5` for unchanged inputs (do not gate correctness on provider cache-hit percentages).
     - Billing/recovery invariants (`B3`, `B5`): exact decimal / checked scaled-integer accounting, `0.00%` `usage.cost` capture drift, distinct verified `$0.00` vs nullable `unknown`, `100%` crash-interrupted liability retention across thread-store + cap-ledger ordering, `0` mutations on read-only protected targets.
     - Complexity budget (`ADR-0005`): `<10,000` handwritten core LOC and `1,000` LOC/file review threshold, clean dependency governance (lockfile, SPDX, transitive feature audit).

### 3.9 Unnecessary Abstractions & Opportunities for Deletion
Explicit items for `gpt-6.3-astra` to challenge or prune before Phase 1 starts:
1. **Do NOT create `honk-node`, RPC/gRPC/SSE server crates, or multi-host transport traits in Phase 1** (`ADR-0006` already defers `honk-node` to conditional Exp C — keep the Phase 1 workspace brutally flat: 1 binary + 1 storage-bench harness).
2. **Avoid premature async runtime (`tokio`) and trait-object abstraction layers** (`ProviderTrait`, `StorageBackendTrait` with dynamic dispatch across 4 backends, `PluginRegistry`) until a second concrete implementation actually exists.
3. **Avoid `clap` derive macros / heavyweight logging frameworks (`tracing-subscriber` stacks)** in Phase 1 if manual arg parsing + structured JSONL stderr/file events satisfy all requirements with ~10x fewer transitive crates.
4. **Avoid keeping Phase 0 Python scaffolding in the runtime path:** `bench/phase0/` remains strictly an external benchmark harness (deleted/retired only when superseded), never a runtime dependency of `honk`.

---

## 4. Unresolved Engineering Questions for `gpt-6.3-astra`

1. **Sync vs async HTTP/TLS in Phase 1 `honk`:** Given blank single-shot latency (`<= 50 ms`) and dependency hygiene (`ADR-0005`), should Phase 1 use synchronous HTTP/1.1 + `rustls` (zero `tokio`), and defer async strictly until Phase 2 parallel tool loops prove it necessary — or does SSE streaming + clean Ctrl-C/timeout cancellation warrant a small async loop from day one?
2. **Single-file unified store vs split thread-store + budget-ledger:** In `ADR-0007` ("single authoritative store per thread"), should the strict-cap pre-dispatch spending ledger live in a separate global/workspace cap ledger file (since a cap spans multiple threads/invocations) while each thread has its own single authoritative store — and how should cross-file crash consistency between thread intent and cap reservation be ordered?
3. **Cand 1 (framed log) vs Cand 4 (per-thread non-WAL SQLite) edge cases on APFS & ZFS:** Are there subtle `F_FULLFSYNC` / ZFS ZIL / `recordsize` or read-only `O_RDONLY` / `?mode=ro&immutable=1` pitfalls our Round A design (§3.4–§3.5) missed (e.g., partial-frame recovery vs SQLite hot-journal rollback on read-only inspect)?
4. **S2 unmeasured T3->T4 cache-retention gap & loopback hostname caveat:** Does closing Phase 0 with T3->T4 pause retention marked `unmeasured` (plus deferred peak RSS / energy `J` / `Ref-Codex` `/v1/responses`) pose any real risk to Phase 1 architecture decisions, or are those cleanly deferrable to Phase 1/2 Exp A/B?
5. **FreeBSD 15.2 SQLite vs pure-Rust Cand 1 build ergonomics:** If Round A favors Cand 4 (`SQLite`), is linking system `libsqlite3` vs bundled C `rusqlite` acceptable under `ADR-0005` dependency/build-portability rules on both macOS arm64 and FreeBSD 15.2 amd64?
6. **Cutting bloat before line 1 of Rust:** Which proposed Phase 1 modules, invariants, or acceptance checks are premature, over-specified, or deletable right now without weakening `ADR-0001`–`0007`?

---

## 5. Required Reviewer Output Classification

Please structure your review into three strictly separated sections:
1. **Implementation Blockers (Must Fix Before Writing Phase 1 Code):** Concrete defects in experimental validity, Round A benchmark design, APFS/ZFS durability semantics, crash/accounting ordering, or Phase 1 architecture boundaries, cited to exact doc/file sections.
2. **Deferred Research (Track, Do Not Block Phase 1):** Legitimate open empirical questions (e.g., direct energy `J`, Fireworks LRU eviction curve, `Ref-Codex` `/v1/responses`, Round B storage candidates, Phase 2 sandboxing) that should stay deferred until their scheduled milestone.
3. **Optional Improvements & Deletions:** Non-blocking simplifications, crate removals, or sharper Phase 1 acceptance checks.

Include an explicit **GO / CONDITIONAL GO / NO-GO** verdict for entering Phase 1 Milestone 1A (Round A storage spike on Honk APFS + Lando2 ZFS).
