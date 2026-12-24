# The application

What `skein` without a word opens, and what prints a thread as text for `skein show`. It grew from the prototype on branch `proto/tui` (`d6e00f5`), whose README has the ideas, the choices and their reasons. What it must never become is in [`INTERFACE.md`](../INTERFACE.md), why it stands where it does in [`ADR-0016`](../ADR/0016-the-application-comes-first.md).

| Part | |
|---|---|
| `src/skein.rs` | The real world: runs `skein list -j`, `show -j`, `ask`, `reply`, `retry` and `stop` beside it, and nothing else. It opens no file of a thread |
| `src/real.rs` | From the event lines of a thread to what the pages need |
| `src/event.rs` | What can happen and what can be done. The `World` everything above it talks to |
| `src/model.rs` | From what happened to how things stand |
| `src/view.rs`, `src/cited.rs`, `src/code.rs` | Pages, for the screen and the shell alike. References that are followed by their text |
| `src/app.rs`, `src/term.rs`, `src/text.rs` | Keys, terminal, characters |
| `src/goose.rs`, `src/dogs.rs` | Gossamer, Frank and Wayne |
| `pretend/` | A pretend world with questions and workers, which Skein does not deliver yet. Only the checks build it |

It asks, goes on, stops, and follows the open conversation. The interface can already do more than Skein: steer, answer questions, show a swarm. Those parts were reviewed and are kept working by the checks. In the real world they cannot be reached, and their words say that they come later.

## Checked

`tests/check.py` drives the interface with the pretend world in a private tmux server. `tests/real.py` goes from a question to the screen, with the real programs and a model on this computer that says what it is told to, and runs every example of `skein.1`. The gate runs both. `tests/measure.py` reads the system's counters.

A real conversation can be given to the first as well: `skein show -j NAME > one`, then `check.py one` plays it live and requires that no line changes once printed.

**Known limits.** The desk is as it was when it was looked at; only the open conversation is followed. Every visit to the desk reads all threads: 2.6 seconds for 1,000 of them on the development Mac, each whole in memory while it is read. Threads from before 2026-12-24 record neither their folder nor the time of each step, so neither is claimed for them. Not looked at by eye in Terminal.app, Ghostty or on a phone. Never compiled on Linux.
