# ADR-0005: Structural Complexity Controls and Core Admission Policy

- Status: accepted
- Date: 2026-12-19
- Deciders: Sein
- Supersedes: none
- Superseded by: `ADR-0008` in part (rule 7, for FreeBSD confinement of arbitrary commands only)

## Context and problem

Independently validated git-history and primary-record forensics of stock Hermes (`NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48`, `verify.py` 20/20 PASS) revealed how an agent runtime grows into a large monolith when nothing structurally gates additive changes:

- **Scale & growth (`21d80ca683` 2025-07-22 to `2d275bd138eeab50b638125b3610450493702e48` 2026-12-19, 515 days, 17 active months):** **`92,478` reachable commits** (`88,029` non-merge, `4,449` merge; `70,983` first-parent) across **`7,042` distinct author names** (`7,923` name+email pairs), peaking at **`20,855` UTC author-month commits in 2026-09** (`12,803,981` insertions / `6,526,637` deletions). Commit-volume co-movement with LOC growth is associational; git data alone does not establish a causal claim about authoring tools.
- **Validated endpoint size (`5,422,869` physical source lines across 22,853 files):** `2,463,761` production + `2,952,477` test + `6,631` docs. Python (component rule): `1,337,215` prod (`4,061` modules) + `2,143,041` test (`10,296` modules); recursive `hermes_cli/` `394,488`, `gateway/` `165,249`, `persistence/` `60,670`, `plugin-catalog/` `3,198` files. `apps/desktop`: `817,150` non-test (`709,447` `src/` + `107,703` `electron/`) + `664,618` test lines.
- **Causal evidence that one-time cleanup did not prevent subsequent additive regrowth:** Whole-codebase refactor `d3630f8532` (2026-09-04, `#102117`) cut Python prod LOC **-34.4%** (`1,061,937 -> 696,500`) and durably split god files (`gateway/run.py` `34,847 -> 5,512 -> 4,878`), after which Python prod LOC regrew **+92.0%** (`696,500 -> 1,337,215`) in 3.5 months through subsequent identifiable additions (including Unified Gateway Runtime PR `#106742` `eb75627faf`, `+184,316 / -48,158` all-file diff across 1,968 files including tests/TS/docs, net `+136,158` all-file lines; accidental `v0.22.1` release exposure; `227` tracker-attributed open post-merge items on `#143547` as of Nov 23). Note: the refactor did not *cause* the regrowth; it demonstrates that one-time cleanup without ongoing admission gates does not contain subsequent growth.
- **Causal supply-chain & compat-shim evidence:** Named PyPI incidents (`litellm` quarantine `18cbd18fa9`; Mini Shai-Hulud worm on `mistralai 2.4.6` `c1eb2dcda7`) forced exact pinning (`40/48` core deps) and a core scope rule; `a5bd246865` retired **328 `PLUGIN-COMPAT` shim blocks + 3 stub modules**; `cli-config.yaml.example` carries `98` leaf keys (`127` nested mapping keys) at `_config_version = 60`.

In modern software engineering where **generating code is cheap while permanent ownership is expensive**, relying on periodic refactors or informal discipline fails. Without binding admission rules and mechanical CI/test gates, `honk-core` will drift toward the same complexity failure mode regardless of its initial architecture (`ADR-0001`, `ADR-0002`).

## Constraints and requirements

- Optimize **mandatory execution-path complexity**, not merely aggregate repository LOC.
- Prevent feature creep, silent fallbacks, hidden background inference, and dual-engine accretion by construction wherever mechanically possible.
- Distinguish **enforceable invariants**, **proposed enforcement mechanisms**, and **unmeasured targets** honestly.
- Require an **owner-approved superseding ADR** to relax any constraint in this policy.
- Non-goals: bureaucratic per-commit paperwork or arbitrary line-count games that degrade readability.

## Alternatives considered

| Alternative | Why it was weighed | Why it lost |
|---|---|---|
| Informal style guidance ("keep it small") without mechanical gates | Zero CI setup overhead | Fails immediately under high-velocity additive iteration; Hermes regrew +92.0% in Python prod LOC within 3.5 months after its -34.4% refactor (`d3630f8532`). |
| Strict repository-wide total LOC cap including benchmarks, tests, and docs | Simple single metric | Penalizes thorough tests, verification harnesses, and ADRs while failing to target the real risk: mandatory runtime execution-path complexity. |
| Allow deprecated runtime fallbacks alongside new implementations for smooth transitions | Reduces short-term migration friction | Creates permanent dual-engine maintenance, phantom config keys, and untestable interaction matrices; offline migration utilities solve upgrades without polluting runtime code. |

## Decision

Adopt ten binding structural complexity controls and core admission rules for `honk-core`:

1. **External-first feature admission:** Default answer for any proposed capability is **outside `honk-core`**. Enforce strict **repository, process, protocol, and dependency boundaries**: frontends, chat bridges, schedulers, domain tools, and third-party harness wrappers live outside core crates and communicate only over versioned CLI, JSON-RPC, HTTP/SSE, or ACP contracts.
2. **Mechanical complexity controls alongside whole-system maintenance metrics (no metric gaming):**
   - CI-enforced ceiling targeting **`<10,000` handwritten LOC** for core runtime crates (Layers 1-3: wire, loop, policy/sandbox/session; `honk-node` separately bounded to `<2,000` LOC target if built; tests, docs, and benchmark harnesses excluded so verification is never penalized), treated as a hard mechanical review/admission control calibrated empirically after Phase 1 rather than a vanity proxy.
   - **`1,000` LOC/file review threshold** triggering mandatory decomposition or architectural review.
   - Explicit language-neutral **dependency allowlist** and **transitive dependency auditing** in CI (rejecting kitchen-sink meta-SDKs and unaudited transitive pulls; `ADR-0007`).
   - **Whole-system maintenance tracking (reconciled from independent review):** Because relocating mandatory logic outside core crates does not eliminate total ownership cost, CI and release reviews MUST track whole-system maintenance metrics alongside core LOC: total transitive dependency surface, external contract/protocol count, operational components/daemons, privileged OS interfaces, and supported platform x configuration test-matrix size.
   - **Anti-gaming rule:** Artificial file splitting, dense one-liners, macro hiding, codegen obfuscation, or pushing mandatory execution-path logic into hidden workspace crates to bypass LOC thresholds is a policy violation. Review evaluates mandatory hot-path and whole-system complexity, not vanity metrics.
3. **Fail-closed semantics everywhere:** Prohibit silent fallback ladders, inferred model/host routing, external credential borrowing (e.g., adopting Codex/Claude Code OAuth pools), unknown or phantom config keys (strict schema rejection at startup), and hidden/unrequested inference calls.
4. **One canonical implementation per concern:** Never keep parallel engines (e.g., dual compressors, triple transport gateways, or deprecated config aliases) in the runtime. Superseding a mechanism requires **deleting the replaced path in the same change**. One-off **offline migration utilities** are permitted to upgrade persisted artifacts out-of-band without carrying legacy code on the runtime path.
5. **Ephemeral workers and compile-time + credential isolation in `honk-node`:** Specialist execution defaults to ephemeral sandboxed processes (`ADR-0002`). The persistent `honk-node` binary is **prohibited from holding any direct or transitive dependency on LLM wire/client crates** and **prohibited from holding ambient provider API credentials** in its process environment or config; credentials are injected strictly into authorized worker invocations or isolated broker boundaries.
6. **Four mandatory PR/change admission gates:**
   - **Inclusion gate:** Document why the capability cannot live outside `honk-core` as a script, tool, or adapter.
   - **Maintenance-cost gate:** State ongoing ownership cost (platform matrix, schema impact, failure modes) under the premise that code generation is cheap and ownership is expensive.
   - **Deletion gate:** Identify deprecated/superseded code removed, or justify net complexity increase.
   - **Benchmark regression gate:** Compare against measured baselines (cold start, peak/idle RSS, wire bytes, binary size, idle egress). Thresholds are **derived strictly from measured Phase 0-1 baselines**, never invented guesses.
7. **Native OS primitives over embedded infrastructure:** Use `launchd`/cron/`systemd` for scheduling, Git hidden refs for checkpoints, OS sandboxes (`sandbox-exec`/`Capsicum`/`Landlock`+`bwrap`) for confinement, Tailscale for peer transport/identity, and standard CLI tools (`jq`, `rg`) for inspection rather than embedding schedulers, Kanban DBs, package managers, or custom FTS engines.
8. **Explicit context transformations preserving dependencies at safe boundaries:** Context compaction, truncation, pruning, or summarization occurs only when explicitly requested/configured and only at **safe execution boundaries** (between completed turns, never mid-tool sequence). Transformations must **preserve authoritative execution state** (history and billing records are never overwritten or erased) AND **preserve explicit context dependencies** (active tool/artifact references required by subsequent steps remain accessible or explicitly re-materializable rather than silently discarded; specific reconstruction mechanisms remain experimental and uncommitted until evaluated in Phase 2, `RESEARCH.md` §5).
9. **Mechanical testing of all zero-tolerance invariants:** Every release/PR affecting core behavior must mechanically verify five zero-tolerance invariant suites:
   - *Accounting:* exact call/token conservation, provider-settled `usage.cost`, nullable unknown handling, zero `0.0` placeholders (`ADR-0003`).
   - *Idle inference:* `0` idle LLM calls and `0` unsolicited provider/catalog egress across the idle observation window (`ADR-0003`, `ADR-0004`).
   - *Disabled-component initialization:* disabled tools, MCP servers, context transforms, or optional subsystems perform zero startup initialization, zero child spawns, and zero network/disk allocation.
   - *Policy enforcement:* malformed policy/config fails closed at startup; non-overridable `deny` rules block credential paths; sandboxed execution denies non-allowlisted network egress.
   - *Interrupted mutation recovery:* simulated worker/node crash before receipt commit transitions runs to explicit `interrupted` state with zero automatic retry (`ADR-0003`).
10. **Strict constraint relaxation procedure:** No constraint in this ADR may be weakened, waived, or worked around by convention. Relaxing any rule requires an explicit **owner-approved superseding ADR** citing empirical evidence.

### Separation of Invariants, Proposed Enforcement, and Unmeasured Targets

| Category | Items | Current Status |
|---|---|---|
| **Enforceable invariants (binding design contracts)** | External-first boundaries; fail-closed config/routing/policy; single canonical path + delete on supersession; zero direct/transitive LLM deps and zero ambient provider creds in `honk-node`; explicit safe-boundary context transforms preserving authoritative state and explicit context dependencies; 5 zero-tolerance test suites; owner-approved ADR to relax. | **Accepted policy** (`2026-12-19`); binding on all Phase 1+ code. |
| **Proposed enforcement mechanisms (not yet built)** | CI handwritten-LOC counter & 1K/file checker; `cargo-deny` + `cargo-tree` allowlist and transitive dep check (asserting `honk-node` dependency graph has zero `honk-wire` edge); strict-deny serde/config deserialization (`deny_unknown_fields`); automated PR template for the 4 gates; CI execution of the 5 invariant test suites; OS-level credential scoping between `honk-node` and workers. | **Proposed / unimplemented** (Phase 1-3 deliverables). |
| **Unmeasured targets** | `<10K` core LOC split across Layers 1-3, `<2K` LOC `honk-node`, exact regression thresholds for startup ms, binary size, peak/idle RSS, and wire overhead. | **Unmeasured**; performance thresholds will be derived empirically from Phase 0 / Stage S0-S1 and Phase 1 baseline runs (`BENCHMARK.md`). |

## Rationale

Code generation collapses the cost of adding features while leaving debugging, security auditing, cross-OS maintenance (macOS arm64 + FreeBSD 15.2), and incident response permanently expensive. Encoding Hermes's observed failure modes directly into compile-time boundaries, strict config parsing, dependency audits, and mechanical invariant tests keeps `honk-core` small by construction instead of relying on willpower.

## Tradeoffs and consequences

- **Makes easy:** Long-term solo/small-team maintainability, rapid security review, predictable execution-path behavior, native FreeBSD + macOS portability, and honest performance/cost attribution.
- **Makes harder:** Shipping ad-hoc convenience features inside the core; requires discipline to build external adapters/scripts, delete superseded paths immediately, and maintain CI/invariant test scaffolding.
- **Foreclosed / escape hatch:** Core cannot silently absorb UI, chat-platform, or heuristic helper bloat. Escape hatch is explicit: external repos/processes communicating over stable wire contracts, or an owner-approved superseding ADR with measured evidence.
- **Unresolved enforcement gaps (explicitly tracked):**
  1. CI LOC checks cannot mechanically detect all semantic metric gaming (macro obfuscation, logic stuffed into build scripts/external helper crates); human/adversarial review remains required.
  2. Compile-time crate separation blocks `honk-node` from calling LLM client code, but preventing `honk-node` from accessing provider credentials also requires OS/runtime credential scoping (separate env/broker injection) designed in Phase 3.
  3. Benchmark regression gates cannot set concrete numeric pass/fail thresholds until Phase 0 (S0-S1) and Phase 1 establish measured baselines.
  4. Final Phase 1 language confirmation (Rust primary vs Go fallback) determines exact dependency/workspace enforcement tooling (`cargo-deny`/`cargo-tree` vs Go module graph checks).

## Supporting evidence

- Validated git/blob forensic datasets for `NousResearch/hermes-agent` @ `2d275bd138eeab50b638125b3610450493702e48` (`RESEARCH.md` section 1; `verify.py` 20/20 PASS; `REPORT_VALIDATION.md`; `hermes-gateway-106742-134889-2026-12-19/REPORT.md`): `92,478` commits, `7,042` author names / `7,923` name+email pairs, `20,855` UTC author commits in 2026-09, `5,422,869` physical source lines (`2,463,761` prod / `2,952,477` test), `d3630f8532` (`-34.4%` followed by `+92.0%` regrowth), `c1eb2dcda7` (worm-driven pinning), `eb75627faf` (`#106742` `+184,316/-48,158`, `#143547` 227 open tracker-attributed items), `a5bd246865` (328 compat shims removed), `98` config leaf keys (`127` nested keys), `_config_version: 60`.
- `ADR-0001`, `ADR-0002`, `ADR-0003`, `ADR-0004`.

## Verification status

`partially verified: historical Hermes growth, refactor regrowth, supply-chain pinning, and PR #106742 forensic findings verified from independently audited git blobs and GitHub API records (2d275bd138eeab50b638125b3610450493702e48) on 2026-12-19; Stage S0 Exp A offline empirical baselines (CR-0, H0-Py, H0-CLI, H-Stock, H-Prod, Ref-Pi, Ref-OC, Ref-Codex) frozen on 2026-12-20 in bench/phase0/results/2026-12-20-s0/; Stage S1 live baselines and all proposed Phase 1-3 CI gates, dependency checks, invariant test suites, and regression thresholds remain unimplemented pending S1 authorization and Phase 1-3.`

### Scoped Amendment — Six Zero-Tolerance Invariant Suites (D-2) (2026-12-20)

- There are **six** zero-tolerance invariant suites, not five. **`BENCHMARK.md:95-101` is the canonical list** (adding the real-storage bounded systematic crash, concurrency, backup, and scoped read-hygiene suite from `ADR-0007` and expanding interrupted-effect recovery to cover `uncertain_external_effect`, retained unsettled reservations, and authority revalidation).
- This supersedes the "five zero-tolerance invariant suites" phrasing in Decision item 9 and the summary table above (accepted text retained untouched).

## Related decisions

- `ADR-0001`: establishes the `<10K` LOC original 4-layer core that this ADR protects against drift.
- `ADR-0002`: establishes ephemeral workers, thin `honk-node`, and external harness adapters constrained here.
- `ADR-0003`: defines the accounting, idle-inference, lease, and interrupted-recovery invariants that Section 9 requires testing mechanically.
- `ADR-0004`: defines the Phase 0 benchmark methodology that will supply measured baselines for Section 6 regression thresholds.
- `ADR-0006`: preserves Section 5's compile-time zero-LLM-dep rule via a two-binary workspace (`honk` + `honk-node`), rejects legacy runtime compatibility tax, and separates execution environment from tool permissions.
- `ADR-0007`: generalizes dependency governance into language-neutral policy with advisory removal conditions, prohibits in-binary self-updaters, mandates real-storage crash tests, and sequences Phase 1 storage benchmarking (Round A: Cand 1 vs 4; Round B: Cand 2 & 3).
