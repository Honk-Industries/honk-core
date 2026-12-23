# ADR-0010: One Ownership Registry Is the Scope of I-10

- Status: accepted
- Date: 2026-12-23
- Deciders: Sein
- Supersedes: in part, `ADR-0008` section 4 (its claim to detect stale thread copies on one machine)
- Superseded by: none

## Context and problem

`I-10` promised that a stale copy of a thread is refused anywhere on one computer. The code keeps that promise only among runs that share one folder of anchors, `~/.local/state/skein/anchors`. A copy run under another `HOME` or by another account normally uses another folder and is not noticed. Either the code had to reach further or the promise had to shrink.

## Decision

The **ownership registry** is the anchors folder in the operator's home folder. `I-10` covers the stored threads run against one registry, and nothing beyond it.

Within one registry nothing changes. Once a thread has an anchor, one folder owns it, an older or second copy is refused before anything is sent, and `skein fork` is the way on.

**Not detected by the registry, and not claimed:**

- a copy run against another registry, which is the normal case under another `HOME`, for another account or on another computer;
- a restore that takes the registry and the thread back to the same earlier state;
- an older copy of a thread that has no anchor, because the thread is from before anchors existed or its anchor was deleted. The first folder to run such a thread becomes its owner, even if it holds the older copy.

In these cases Skein can repeat a request or action the original already made. The operator must not run copies that way. With a shared budget ledger, the ledger's own check still catches some of them.

## Alternatives considered

- **One registry per computer.** It needs a folder that every account can write to, with rules for ownership, permissions and cleanup, or a privileged helper. Skein is a command for one person, so this would protect against a case that person does not have. Rejected.
- **Leave `I-10` as it was and list a permanent gap.** A binding rule the code is not meant to meet weakens the other rules. Rejected.

## Consequences

- No code changes. The gap listed for `I-10` in `HANDOFF.md` is closed by narrowing the claim, not by detecting more.
- Any claim that Skein prevents duplicate requests must name this scope (`BENCHMARK.md` section 5).

## Verification status

`accepted; the behavior within one registry was already built and tested` (`run_refuses_*` and `two_copies_run_at_once_send_one_request` in `tests/ask.rs`). The cases listed as not detected follow from where the anchors are kept.

## Revisit this decision if

Several accounts, or several computers, need to run the same threads.

## Related decisions

- `ADR-0008` section 4: the anchor and `skein fork` are unchanged.
- `ADR-0007`: the check in the budget ledger is unchanged.
