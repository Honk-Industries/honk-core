# honk-core Session Handoff

**Date:** 2026-12-19
**Repository state:** Discovery & architectural design **CONCLUDED** (`PRD.md`, `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`, `ADR/0001-0007` all accepted and reconciled). Zero harness code implemented. Zero changes to stock Hermes or live fleet hosts. Ready for **Phase 0 / Stage S0** in a fresh session.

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
- Recorded 9 non-committal research-informed experimental directions and 3 novel combinations in `RESEARCH.md` (§5 & §9) grounded in 11 primary sources (8 `[PEER-REVIEWED]` systems papers/tools + 3 `[PREPRINT]` 2026 papers), and **reconciled all three resulting ADR challenges** directly into `ADR-0005`, `ADR-0006`, `ADR-0007`, `PRD.md`, `ARCHITECTURE.md`, and `BENCHMARK.md`: mandatory authority revalidation on resume + retention of unsettled strict-cap reservations, preservation of explicit context dependencies across transformations, bounded systematic crash testing (without implying exhaustive coverage), and explicit distinctions between process crashes vs power-loss durability, local rewind vs external effects, and causal profiling vs direct energy measurement. **Discovery phase concluded.**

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

## 2. Unresolved Questions & Verification Gaps

1. **Empirically unmeasured S0 metrics:** Live cold/warm spawn latency, peak/idle RSS, CPU time, disk writes, wire JSON byte dumps, and **>=35-minute (2,100 s)** idle egress (covering the ~1,500 s warming window) for `H0-Py`, `H0-CLI`, `CR-0`, `H-Stock`, `H-Prod`, `Ref-Pi`, `Ref-OC`, and `Ref-Codex`.
2. **Unconfirmed Hermes edge paths (verify in S0):**
   - Exact detach behavior of `hermes chat -Q` in `hermes_cli/gateway_chat.py` and exact parser flag spelling (`--ignore-rules`).
   - Exact wire effect of `prompt_caching.idle_warming` vs `cache_ttl: "off"`.
   - Exact non-inference startup/idle egress destinations under isolated `HERMES_HOME`.
3. **Unverified OpenRouter wire fields (verify in S1):** Exact presence and schema of `usage.cost`, `usage.cost_details.upstream_inference_cost`, `X-OpenRouter-Cache-Status`, and `response.provider` under streaming vs non-streaming pinned Flex/Spot routes.
4. **Rust vs Go final confirmation (gate at end of Phase 0):** Rust is the accepted primary target for Phase 1+ (`ARCHITECTURE.md`, `ADR-0001`); confirm cross-compilation ergonomics for FreeBSD 15.2 (`amd64`) and macOS (`arm64`) before writing Phase 1 code.
5. **Brokered resource & credential isolation design (Phase 3):** Define the exact local credential/socket isolation mechanism so direct CLI/shell paths cannot bypass `honk-node` leases for stateful MCP servers AND `honk-node` holds zero ambient provider API credentials (`ADR-0003`, `ADR-0005`).
6. **`ADR-0005` enforcement gaps (not yet implemented):**
   - CI scripts for `<10K` handwritten core LOC, `1K`/file review check, and dependency allowlist/transitive graph checks (cannot fully detect semantic metric gaming without human review).
   - Baseline-derived performance regression thresholds (blocked until Phase 0 S0-S1 and Phase 1 measurements exist).
   - Mechanical test suites for all five zero-tolerance invariants (accounting, idle inference, disabled-component init, policy enforcement, interrupted mutation recovery).
7. **Phase 1 sequenced storage spike (`ADR-0007` accepted invariants, implementation intentionally open):** Preserve all four candidates (Cand 1 ASCII-framed hash-chained log + blobs + `flock`; Cand 4 per-thread non-WAL SQLite `DELETE` control; Cand 2 segmented sealed-chunk hybrid + blobs; Cand 3 Maildir/`jj` lock-free turn-batch DAG + blobs). Benchmark **Candidates 1 and 4 first (Round A)** on Honk (APFS) and Lando2 (ZFS), then evaluate **Candidates 2 and 3 (Round B)** against measured baselines (qualifying all unmeasured complexity/energy/write-amp/startup/durability estimates until measured).
8. **Scoped side-effect-free read hygiene & partial-clone git discipline:** Distinguish read-only permissions from side-effect-free execution (zero mutations on protected targets and zero external egress, while permitting explicit caller-designated scratch outputs; no `-wal` creation, no in-place migration rewrites, `--no-optional-locks` on Git, never running blob/tree-history queries directly on a live partial-clone `blob:none` repository); always use isolated copies, full 40-char SHAs, and explicit UTC timestamps.
9. **Experimental research backlog (`RESEARCH.md` §5, non-committal):** All 9 experimental directions (dependency-aware context reconstruction, inspectable inference manifests, permission-aware recovery test harness, bounded systematic crash testing / lightweight crash refinement, aligned local rewind, key-value blob separation, prefix canonicalization, user-space virtual-delay causal profiling vs direct energy telemetry, APFS/ZFS-native optimizations) remain preserved without implementation lock-in for Phase 1-2 empirical testing.

---

## 3. Exact Next Steps (Phase 0 / Stage S0 First)

Do **not** skip directly to Phase 1 Rust code or paid API runs. Execute in strict order upon owner authorization:

1. **Create a clean Phase 0 / Stage S0 harness directory** inside this repo (e.g., `bench/phase0/`) with all mutable runtime state isolated in a scratch directory:
   - `mock_server.py`: zero-dependency Python 3 stdlib strictly offline loopback mock + recording server (`127.0.0.1`) with header-secret stripping and JSONL wire capture (**no live-provider forwarder or spending circuit breaker in S0**; defer those to S1).
   - `loopback_sandbox.sb` (or equivalent OS network confinement wrapper): enforces loopback-only networking (`127.0.0.1`/`::1` only, blocking all non-loopback egress) plus loopback proxy sink logging so mock configuration alone is never trusted to prevent external requests.
   - `clean_room_t0.py`: ~250 LOC zero-dependency Python 3 stdlib stateless inference runner (`CR-0`).
   - `hermes_zero_config.yaml`: isolated `HERMES_HOME` config for `H0-Py` and `H0-CLI` pinned to stock Hermes full SHA `2d275bd138eeab50b638125b3610450493702e48`.
   - `run_s0.py`: reproducible Stage S0 runner measuring all **10** metrics in `BENCHMARK.md` (including client-side energy with explicit scope, coverage %, and `unavailable` status; verified task completion `passed/attempted`; end-to-end task aggregation retaining failed attempts; zero/unknown handling without naive log-ratios) across `CR-0`, `H0-Py`, `H0-CLI`, `H-Stock`, `H-Prod` (read-only snapshot), and local `pi` / `opencode` / `codex`, including:
     - a **>=35-minute (2,100 s)** idle observation window to capture the previously observed ~1,500 s warming behavior,
     - a **pre/post protected-target directory-tree hash & file-inventory diff** during read-only/inspection flows (catching `-wal` creation, in-place migration rewrites, cache writes, and Git pack expansion while allowing explicit scratch outputs), and
     - explicit **UTC timestamps** and **SHA-256 digests** on all emitted benchmark artifacts.
2. **Execute Stage S0 (`$0.00` spend, strictly offline loopback-enforced):** Record real measurements, verify zero protected-target mutations (allowing explicit scratch outputs), resolve the 3 unconfirmed Hermes edge cases above, and update `RESEARCH.md` and `ADR-0004` verification status with exact command outputs and authenticated artifact digests.
3. **Request owner sign-off before Stage S1:** Only after S0 completes, implement the live OpenRouter forwarder + conservative **pre-dispatch reservation** spending circuit breaker (`$1.50` cap covering settled + in-flight + unsettled requests) for Stage S1.
4. **Review Phase 0 Go/No-Go gate** (`BENCHMARK.md` section 5) before starting Phase 1 `honk-core` implementation (including the sequenced Round A -> Round B storage spike on Honk APFS + Lando2 ZFS and native FreeBSD 15.2 build/execution verification).

---

## 4. Constraints Carrying Forward

- **Do not modify stock Hermes** (`~/.hermes/hermes-agent`, live `~/.hermes/config.yaml`, or specialist profiles) and do not integrate the uncommitted `fix/openrouter-variant-cost-accounting` worktree.
- **No paid API calls without explicit owner authorization and proxy hard cap enabled.**
- **Never commit secrets, API keys, raw session IDs, Tailscale IPs, or personal data** to this repository.
- **Update ADR verification status** using real execution outputs; supersede rather than silently rewriting accepted ADRs.
