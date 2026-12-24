# ADR-0017: The Operating System Carries the Lifecycle, and the Ledger Goes

- **Status:** accepted
- **Date:** 2026-12-24
- **Deciders:** the owner
- **Supersedes in part:**
  - `ADR-0008` section 5: the strict cap on loopback and its reservations are removed, not frozen. Section 7: requests carry no id; see decision 2. An interrupt is a signal.
  - `ADR-0003`, `ADR-0006` decision 4 and `ADR-0007`, where they reserve money in a ledger before sending, and `ADR-0010`, where the ledger still caught some copies.
  - `ADR-0005` rule 2 and `ADR-0016` decision 6: line counts are thresholds for a review, not limits that fail the gate. Dependencies stay limited.

## Context

Work has to outlive the window it was asked in, be followed again and be stopped. A first version did that with a hidden command that got its job as JSON, a file that asked for a stop, a thread that watched for it, and request ids. Two independent reviews found that a repeated request could be sent twice, and that a stop could hit later work. Both faults were in that machinery, not in what it was for. (Reviews of its replacement found a smaller stop fault, since closed by the order in decision 3.)

The ledger, the `read` tool and its policy were 1,778 lines that no route or role of the owner used.

## Decision

1. **Work is a forked child in a session of its own.** Whoever asked waits only until the words are on record. Nothing starts a thread before the fork, and the core uses no system framework, so the child may go on without `exec`.
2. **A request counts once by what the asker had in view:** the name of a new thread, or the last record he had seen of an earlier one. This is compared under the writer's lock. The same words at the same place, with the same piped text, are the same request and have no second effect. Anything else is refused, and nothing is sent.
3. **The system names the worker.** He holds a POSIX lock on `live`, the one file beside the journal, and the kernel says which process that is. No process number is written down that could go stale. `writer.lock` still decides who may write. `live` is taken before it and given back after it, so a writer who can be asked to stop always has a name.
4. **To stop is to send that process a SIGTERM** and to wait for its end, for a limited time. Only whoever is found at the first look is meant, never work that begins later. A reply that was under way may still count, and is recorded as unknown.
5. **Followers sleep in a kqueue** until the journal, the live text or the worker changes. Text that is being written is shown as such and never recorded.
6. **The ledger, strict caps, the `read` tool and its policy are deleted.** A thread's own record is the only account of its cost. The stop line per thread, the sandbox and recovery after a crash stay as they were.

## Alternatives

- **A resident service or a socket:** something to install, to supervise and to authorize, for one user on one computer.
- **The process number in the lock file:** after a crash it names a process that is gone, or by then another one.
- **The live text in the lock file:** two meanings in one file, and a reader could meet it half written.
- **Waiting for the lock instead of the process:** no time limit, and it could wait for later work.

## Consequences

- Easier: four mechanisms and one format fewer. Any program can stop work by the same means.
- Harder: `live` must be opened exactly once by whoever works, because closing any descriptor of it gives the lock back.
- **Lost:** strict caps on loopback and `skein ledger`. Settings that still name them are refused. Old ledger files are plain text, one JSON entry after each header line; commit `3a46406` was the last that sums them.
- A process number could in theory be used again between the last check and the signal. The number is watched and checked once more just before, which leaves microseconds. macOS has no way to close that gap entirely.
- Following and leaving need macOS for now. Elsewhere the work stays in its window.

## Verification

On macOS arm64, offline: `tests/attended.rs` and `app/tests/real.py`. They cover a window closed at 20 different moments, a worker frozen and killed during a stop, eight stops at once, twelve identical requests at once, a slow follower, and links in place of `live`. The step between the last check for a stop and the sending of a request is microseconds wide and has no test of its own. Name lookup and TLS in the forked child were tried once by hand.
