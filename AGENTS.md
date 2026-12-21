# AGENTS.md: honk-core Operating Rules

Model-agnostic rules. Verify live files first, cite authoritative docs instead of duplicating them, and challenge unnecessary process or indefinite research loops.

## 1. Vision, Boundaries & Precedence

- **Vision (`PRD.md`, `ADR/README.md`):** Minimal, native agent harness (`honk-core`) for macOS, FreeBSD, and Linux. Optimize **correctly completed work** across three **independent** metrics: **USD**, **energy (J)**, and **elapsed time (s)**. Correctness is a hard constraint; never collapse metrics into one score.
- **Boundary (`ARCHITECTURE.md`, `ADR/README.md`):** Minimal 4-layer core (`honk` ephemeral worker + conditional thin `honk-node` with zero compile-time LLM deps and zero ambient provider creds). UIs, adapters, deterministic utilities, and isolated integrations stay external.
- **Precedence:** All accepted ADRs in `ADR/` (`ADR/README.md`; supersede, never silently rewrite; owner holds final authority over product direction) > `PRD.md` > `ARCHITECTURE.md` > `BENCHMARK.md` > `RESEARCH.md` > `HANDOFF.md` (volatile state and stop gates live here only).

## 2. Binding Decisions vs Preferences vs Hypotheses

Distinguish binding decisions/invariants from preferences and implementation hypotheses explicitly in code, reviews, and docs:

- **Binding invariants (zero-tolerance; relaxing requires an owner-approved superseding ADR):**
  - *Blank-by-default (`PRD.md` §2):* Blank single-shot inference enforces `1 invoke = 1 HTTP request` with zero mandatory prompt, tools, memory, persistence, or daemon and zero init tax for disabled features; explicit multi-tool loops, bounded delegation, and local inference remain opt-in first-class modes.
  - *Zero unsolicited inference (`ADR/0003`, `ADR/0005`):* No hidden aux calls; zero idle or startup catalog egress.
  - *Fail closed (`ADR/0005`, `ADR/0006`):* Abort on unknown config keys, malformed policies, unpriced/unbounded strict-cap routes, unsupported confinements, or failed route pins; zero silent fallbacks, inferred routing, credential borrowing, or isolation downgrades.
  - *Billing & reservations (`ADR/0003`, `ADR/0006`, `ADR/0007`):* Record provider-settled `usage.cost` using three billing states (`ADR/0003` D-1 amendment, 2026-12-20): `Settled`, `VerifiedZero` (with an explicit reason, e.g., free cache hit or verified free/local run), and nullable `Unknown` (never substitute `0.0` for missing cost; `included` dropped). Strict caps persist atomic pre-dispatch reservations over all billable components, fail closed when no reliable upper bound exists, and retain unsettled liability on restarts, timeouts, or `Unknown` outcomes.
  - *Storage & recovery (`ADR/0007`):* Single authoritative store per thread (reconstructible indexes allowed); separate data inspection from authority to resume spending/external effects; log pre-dispatch intent and receipts with zero auto-retry of uncertain effects; keep read-only audits side-effect-free on protected targets and egress.
- **Preferences (evidence-based trade-offs):** Runtime backwards compatibility (no legacy shims; keep data portable via documented formats and offline migrations, `ADR/0006`), language, external UI.
- **Implementation hypotheses (qualify as unmeasured until verified):** Projected LOC, latency, RSS, energy, write amp, and unvalidated mechanisms or optimizations.

## 3. Complexity Controls, Native Platforms & Experimentation

- **Apply `ADR/0005` to core runtime, research, docs, and benchmark infra:** external-first admission over CLI/RPC/SSE; one canonical path with deletion on supersession; dependency allowlists, transitive audits, SPDX checks, and advisory removal conditions (no kitchen-sink SDKs or in-binary updaters, `ADR/0007`); no metric gaming.
- **Native OS & experimentation (`ADR/0006`):** Prefer native OS primitives under consistent contracts with per-backend capability matrices. Actively encourage original engineering, unconventional approaches, and isolated, measurable, reversible optimization experiments; require empirical evidence before production adoption (without regressions), not before experimenting.

## 4. Experimental Integrity, Containment & Institutional Knowledge

- **Integrity (`BENCHMARK.md`, `ADR/0004`):** Claim only what instrumentation validates; label exclusions and deferred metrics; never extrapolate bursts to sustained power or infer energy from latency; never translate protocols to force comparability; preserve failed/invalidated runs intact with status and SHA-256 manifests.
- **Containment & spend:** Run arms credential-free in OS containment with loopback allowlists and protected-target checks. Never read ambient creds, bypass breakers, or run live paid calls without explicit owner authorization and an offline-validated breaker.
- **Institutional knowledge (mandatory):** Maintain `RESEARCH.md` §3.1 so future agents inherit prior findings without repeating exploration. Record transferable techniques independently of rankings, rejected patterns, measured trade-offs, evidence, `honk-core` applicability, and smallest falsifiable experiments. Promote only justified decisions into ADRs; stop researching once actionable or blocked on an experiment.

## 5. Delegation, Review, Context & Git Hygiene

- **Deterministic first:** Use scripts and direct checks before inference; delegate bounded mechanical work only when economical.
- **Risk-proportionate review & bounded loops:** Scale independent review to risk while keeping it mandatory before live spend, containment/security, storage/recovery changes, or phase exits; bound fix loops; report blockers plainly rather than fabricating results.
- **Context & reconciliation:** Read live files first; keep `HANDOFF.md` concise; reconcile conflicting docs without duplicating volatile state.
- **Git, privacy & authorization:** Complete authorized, reversible work autonomously without redundant approval requests. Confirm branch and HEAD; require explicit owner authorization before commit, push, reset, force-push, amending pushed commits, destructive ops, or live spend. Keep secrets, private IPs, machine paths, and personal data out of tracked files.
