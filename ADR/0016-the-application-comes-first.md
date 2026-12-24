# ADR-0016: The Application Comes First, in Five Steps

- **Status:** accepted
- **Date:** 2026-12-23
- **Deciders:** the owner
- **Supersedes in part:**
  - `ADR-0008`: the milestones M2 to M5 and the name `skein chat`. Its design stays. In its section 5, a computed cost on a metered route now counts toward estimated exposure beside the settled ones. The strict cap on loopback, which it would have removed at the end of M3 if unused, is the owner's decision at the end of Open.
  - `ADR-0009`, sections 1 and 2, for metered routes only: a cost computed from reported tokens and a dated price list may be recorded, as computed. Everything else there stays: an API-equivalent figure for work on a plan is for display only, never enters a receipt or a stop line, no route falls back to another, and an unknown cost without any known one still asks.
  - `ADR-0006`, decision and consequences on FreeBSD 15.2, `ADR-0002` where it builds for it, and `ADR-0008` where a FreeBSD host ends the roadmap: parked, not rejected.
- **Numbers `0011` to `0015`** are taken by drafts that are not decided yet. Each comes up when its step begins.

## Context

`PRD.md` calls the terminal application first-class, and `ADR-0006` wanted it early, to prove the protocol. The roadmap of `ADR-0008` nevertheless put it behind two milestones of runtime. Meanwhile a prototype on branch `proto/tui` opened exported real threads, passed a review for authority, honest accounting and terminal safety, and proved pleasant to use. Whether Skein is worth living in cannot be learned from the runtime.

## Decision

1. **Five steps: Open, Steer, Change, Delegate, Further.** They replace M2 to M5 and are defined in `ARCHITECTURE.md` section 5. This decides their order and purpose, not the open drafts within them.
2. **Nothing enters the runtime without the interaction that needs it.** The only exception are facts that vanish if nobody writes them down.
3. **One word, two faces.** What can be done after a slash can be done in the shell with the same word, and both arrive in the same step (`INTERFACE.md` rule 8).
4. **A step ends with use.** The owner works in it for real, and what that teaches comes before the rest of the list.
5. **The prototype becomes the application,** in `app/`. Its character, navigation, speed and safety are kept, and its checks come along to prove it. `skein` without a word opens it, in a terminal. That sends nothing (`I-11`); the "blank invocation" of `I-1` is a request for inference without options, as before. It stays a separate program and a client: it runs `skein`, reads what it prints, never opens a thread's files, and gets no shortcut that a script would not have (`ADR-0008` section 7).
6. **Its limits.** The gate holds it to `libc`, `serde_json`, `unicode-segmentation` and `unicode-width`, which the owner approved, and to 9,000 lines, a working limit that is not his and can be argued with. The core keeps its own limits and gets no new dependency.
7. **`I-5`, `I-6` and `I-7` are amended and `I-20` is added.** Three measures stay apart everywhere: what was actually spent, what tokens cost at a dated price list, and what a plan was used for.
8. **Anthropic's own API is wanted as an optional route.** No step waits for it. No paid request is sent there until the owner has set an allowance.
9. **FreeBSD is parked.** Compatibility with it is not needed for now. No step, gate or review waits for it, and nothing new is built or tested for it. What was shown there stays on record under `bench/phase1/`, and code that happens to serve it stays until it is in the way. To be taken up again when the owner says so.

## Alternatives

- **Runtime first,** as before: whether the interface is any good would show at the end, when changing it costs most.
- **A new application, written from the drawings:** what the prototype already does well would have to be found again.
- **The application inside the core binary:** two more dependencies and the size of an interface would enter the program that holds the provider's key.
- **A Unicode width table of our own:** a hand-written one was wrong for 15,664 characters.

## Consequences

- Easier: every step can be judged by using it. Agents can work on runtime and application side by side.
- Harder: two programs have to be built and installed together, and the application must refuse output it does not understand.
- The core needs commands that print what the application shows. Scripts gain them too.
- `ADR-0008`'s owner decision after M3, whether to continue, now stands at the end of Change.

## Revisit if

- the application needs something the shell cannot have; or
- a step is finished and he still does the work in another tool.
