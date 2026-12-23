# Skein's interface, a prototype to use

```sh
cargo run --release --offline          # say something, or go on where you were
./target/release/skein-proto afternoon # watch three hours of one conversation in a few minutes
./target/release/skein-proto help      # the same words work in the shell and after a slash
```

Everything it shows is pretend: no model, no commands, no network. Work seems to go on while it is closed. It reads source files in the repository it is started in, and writes only to a temporary folder, except for one empty file in `~/.local/state/skein-proto` that remembers that Gossamer was sent away. `reset` starts a fresh morning, `reset --workers 200` one with a larger swarm.

Real threads open too, read-only:

```sh
skein export --thread DIR > one.json
./target/release/skein-proto real one.json
./target/release/skein-proto real --play 5 one.json   # played again, five times faster
```

It is a crate of its own. The production crate, its lockfile and its gate do not see it. `../tui-first` is the version before the craft study.

## How it was judged

In this order (owner, 2026-12-23): correctness, security, honest accounting and respect for authorization are binding. Enjoyable daily use, few interruptions, harmony with the machine and strong orchestration define success. Everything else is the designer's.

## The ideas

- **It opens as a conversation, not as a dashboard.** The desk is one ← away.
- **Ink dries.** What was said goes to the terminal's own scrollback, once. Only the lines at the bottom are alive. Overviews borrow the full screen and give it back.
- **Typing is always talking.** No letter is ever a command. The line under the input says what Enter will do, and is made from the same value that Enter uses.
- **→ steps in, ← steps out.** Into the last answer, where every file and output it names is open where it stands; into the source; from a line of source back to where it came up. Looking at a line, what you type is about that line. A link can only show something, never do something.
- **Yarn.** Each assignment has a colour, its work runs along a strand, and finishing ties a knot. In a swarm there is one knot for each worker beside the answer it came to, and answers that rest on the same source are tied together.
- **Words grant nothing.** Reach is given by a number, only once the whole question has been in front of you, and never by a number and Enter that arrive in one burst. From the shell it takes the code printed under the question.
- **Clock times, not counters.** The screen changes when something happened.
- **Gossamer.** A skein is also geese in flight. What she does follows from what is true: she walks when words arrive, winds yarn while the model thinks, sits down when it takes long, sleeps when you are away. She never stands beside a question. `/goose` sends her away, and she stays away until it calls her back.
- **Frank and Wayne** have no purpose. `/dogs` calls them.

## Choices worth knowing

| Choice | Instead of | Because |
|---|---|---|
| Native scrollback for conversations | Full screen throughout | Codex and Claude Code moved to full screen and got complaints about lost scrollback, search and copying |
| Markdown is typeset; `/copy` returns the source | Showing the source | It reads better, and nothing is lost |
| Dollars with two significant figures | µ$ and m$ | One unit. Still never `$0.00` for something that cost money |
| `libc` for the terminal | crossterm, ratatui | crossterm waits in a loop of its own and cannot watch the journal too. Neither has the live region, resize recovery or suspending |
| `unicode-width`, `unicode-segmentation` | A table of my own | Mine was wrong for 15,664 code points. In production these are two new dependencies, for the owner to decide |
| The desk keeps its order | Sorting by urgency | Things must not move. What needs you is named on top and already selected |

## Checked

`python3 check.py [EXPORT...]` drives it in a private tmux server, with a home folder of its own. For real threads it plays them live and requires that the scrollback ends as they read, and that no line changes once printed. `python3 measure.py` reads the system's counters.

Measured on the development Mac (arm64), over 20 s each, while some checks ran beside it:

| | Of one core | Wakeups per second | Memory |
|---|---|---|---|
| A conversation in which nothing happens | 0.000 % | 0.0 | 8.3 MB |
| Opening screen, Gossamer awake | 0.010 % | 0.5 | 7.2 MB |
| The same, she, Frank and Wayne asleep | 0.000 % | 0.0 | 7.0 MB |
| An answer being written without a break | 0.081 % | 5.9 | 6.4 MB |
| Watching a swarm of 32 | 0.122 % | 1.2 | 7.5 MB |
| Watching a swarm of 400 | 1.694 % | 3.9 | 15.8 MB |

A key takes 0.25 ms of processor time with 32 workers and 0.78 ms with 400. `status` takes 11.6 ms from start to exit.

An independent reviewer read the code for authority, honest accounting and terminal safety. It failed five rounds and passed the sixth. Two of its points were declined: `stop` in the shell acts at once, because stopping is the safe direction, and the dogs may visit the opening screen while something waits, because nothing can be decided there.

**Not checked:** Terminal.app, Ghostty and phone clients by eye; FreeBSD and Linux (there is code for both, never compiled there); screen readers beyond the plain `watch` and `status`; energy.

**What the real program would need that it does not record today:** a time for each journal record, a request for words before the next step, workers that hand back an answer, a position, sources and doubts, and a way for work to outlive the window.
