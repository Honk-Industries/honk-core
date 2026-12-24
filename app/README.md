# The application

What `skein` without a word opens. It grew from the prototype on branch `proto/tui` (`d6e00f5`), whose README has the ideas, the choices and their reasons. What it must never become is in [`INTERFACE.md`](../INTERFACE.md), why it stands where it does in [`ADR-0016`](../ADR/0016-the-application-comes-first.md).

| Part | |
|---|---|
| `src/skein.rs` | The real world: runs `skein desk --json` and `skein open NAME --json` beside it, and nothing else. It opens no file of a thread |
| `src/real.rs` | From the records of a thread to what happened, in order |
| `src/event.rs` | What can happen and what can be done. The `World` everything above it talks to |
| `src/model.rs` | From what happened to how things stand |
| `src/view.rs`, `src/cited.rs`, `src/code.rs` | Pages, for the screen and the shell alike. References that are followed by their text |
| `src/app.rs`, `src/term.rs`, `src/text.rs` | Keys, terminal, characters |
| `src/goose.rs`, `src/dogs.rs` | Gossamer, Frank and Wayne |
| `pretend/` | A pretend world with questions, workers and live text, which Skein does not deliver yet. Only the checks build it |

The interface can already do more than Skein: steer, ask, show a swarm. Those parts were reviewed and are kept working by the checks. In the real world they cannot be reached, and their words say that they come later.

## Checked

`tests/check.py` drives the interface with the pretend world in a private tmux server. `tests/real.py` goes from a question to the screen, with the real programs and a model on this computer that says what it is told to. The gate runs both. `tests/measure.py` reads the system's counters.

A real conversation can be given to the first as well: `skein export --thread DIR > one.json`, then `check.py one.json` plays it live and requires that no line changes once printed.

**Known limits.** What works in another window is shown as it was when it was asked; following it live comes with asking from here. Every visit to the desk reads all threads: 2.6 seconds for 1,000 of them on the development Mac, each whole in memory while it is read. A thread does not record its folder or the time of each step, so neither is claimed. Not looked at by eye in Terminal.app, Ghostty or on a phone. Never compiled on Linux.
