# AGENTS.md: Skein Operating Rules

Model-agnostic rules. Verify live files first, cite authoritative docs instead of duplicating them, and challenge unnecessary process or indefinite research loops.

## 1. Vision, Boundaries & Precedence

- **Vision (`PRD.md`, `ADR/README.md`):** Minimal, native agent harness (`skein`) for macOS and Linux; FreeBSD is parked (`ADR-0016`). Optimize **correctly completed work** across three **independent** metrics: **USD**, **energy (J)**, and **elapsed time (s)**. Correctness is a hard constraint; never collapse metrics into one score.
- **Principles (owner, 2026-12-24):** Skein is a personal Unix application, not a bank, a distributed service or a safety-critical system.
  1. Assume one user, one machine and a functioning operating system.
  2. Prefer operating system primitives over application-level infrastructure.
  3. Treat the filesystem as a legitimate interface, not an implementation detail to hide.
  4. Require a demonstrated problem before introducing an abstraction.
  5. Accept recoverable failures without elaborate prevention. Design for the ordinary ones: crashes, interrupted requests, network loss, accidental double submission, file errors. A documented limitation or a simple manual way out is often enough.
  6. Complexity justifies itself, not simplicity. Once it is reliable enough for daily use, stop and ship; actual use justifies more.

  Real security boundaries and honest cost accounting stay. Where another rule asks for more machinery, testing, review or process, these decide; they loosen nothing about spending, secrets or what needs the owner's authorization.
- **Boundary (`ARCHITECTURE.md`, `ADR/README.md`):** Minimal core built from a journal, a view, a loop and a route (`ADR-0008`). The engine runs one turn and exits. The terminal front end is a separate program in this repository; other UIs, adapters, deterministic utilities, and isolated integrations stay external.
- **Precedence:** All accepted ADRs in `ADR/` (`ADR/README.md`; supersede, never silently rewrite; owner holds final authority over product direction) and `INVARIANTS.md` > `PRD.md` > `ARCHITECTURE.md` > `BENCHMARK.md` > `RESEARCH.md` > `HANDOFF.md` (volatile state and stop gates live here only).

## 2. Binding Decisions vs Preferences vs Hypotheses

Distinguish binding decisions/invariants from preferences and implementation hypotheses explicitly in code, reviews, and docs:

- **Binding invariants:** Defined canonically in [`INVARIANTS.md`](INVARIANTS.md); cite by ID rather than restating.
- **Preferences (evidence-based trade-offs):** Runtime backwards compatibility (no legacy shims; keep data portable per `I-15` and `ADR/0006`), language, external UI.
- **Implementation hypotheses (qualify as unmeasured until verified):** Projected LOC, latency, RSS, energy, write amp, and unvalidated mechanisms or optimizations.

## 3. Complexity Controls, Native Platforms & Experimentation

- **Apply `ADR/0005` (`I-16`, `I-17`) to core runtime, research, docs, and benchmark infra:** external-first admission over CLI/RPC/SSE, transitive dependency/SPDX audits, advisory removal conditions (no kitchen-sink SDKs), and no metric gaming.
- **Native OS & experimentation (`ADR/0006`, `I-13`):** Prefer native OS primitives under consistent contracts with per-backend capability matrices. Actively encourage original engineering, unconventional approaches, and isolated, measurable, reversible optimization experiments; require empirical evidence before production adoption (without regressions), not before experimenting.

## 4. Experimental Integrity, Containment & Institutional Knowledge

- **Integrity (`BENCHMARK.md`, `ADR/0004`):** Claim only what instrumentation validates; label exclusions and deferred metrics; never extrapolate bursts to sustained power or infer energy from latency; never translate protocols to force comparability; preserve failed/invalidated runs intact with status and SHA-256 manifests.
- **Containment & spend:** Run arms credential-free in OS containment with loopback allowlists and protected-target checks. Never read ambient creds, bypass breakers, or run live paid calls without explicit owner authorization and an offline-validated breaker.
- **Institutional knowledge (mandatory):** Maintain `RESEARCH.md` §3.1 so future agents inherit prior findings without repeating exploration. Record transferable techniques independently of rankings, rejected patterns, measured trade-offs, evidence, `skein` applicability, and smallest falsifiable experiments. Promote only justified decisions into ADRs; stop researching once actionable or blocked on an experiment.

## 5. Delegation, Review, Context & Git Hygiene

- **Deterministic first:** Use scripts and direct checks before inference; delegate bounded mechanical work only when economical.
- **Proportionate tests and review:** Test what a user would notice. One independent review for changes to containment, credentials, spending or stored data; a second look only at a fixed blocker. A blocker is something that plausibly happens in daily use and loses work, money or a secret. Fix those, list the rest in a line each; not every observation needs a fix, an invariant or an ADR. Report blockers plainly rather than fabricating results.
- **Context & documentation (`I-17`):** Apply `I-17` to documentation itself: one authoritative source per responsibility, remove what is replaced, cite rather than restate, and make every addition justify its existence. Read live files first; keep `HANDOFF.md` concise and the sole home of volatile state.
- **Git, privacy & authorization:** Complete authorized, reversible work autonomously without redundant approval requests. Confirm branch and HEAD. **Standing permission (owner, 2026-12-23):** commit and push without asking, including fast-forwarding `main`, once the checks that cover the change pass (`python3 scripts/check_adr0005.py` for code). The repository is public: read what a push would publish first. It covers your own work only, and a stop gate in `HANDOFF.md` still holds. Require explicit owner authorization before reset, force-push, amending pushed commits, publishing another session's work, destructive ops, or live spend. Keep secrets, private IPs, machine paths, and personal data out of tracked files.
- **After an authorized push to `main`:** fast-forward the canonical checkout (the repository root, which stays on `main`) as part of the same task. First check that it is on `main` and clean, then run `git pull --ff-only` there. If it is dirty or has diverged, refuse and report; never stash, reset or merge to get past it. Finish by checking that `git rev-parse main` and `git ls-remote origin refs/heads/main` name the same commit, and report that ID. If tool policy blocks the pull, say so and give the owner the command. No background sync, hooks or detached HEAD.
