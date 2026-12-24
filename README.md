# Skein

A small agent runtime that tells you the truth about what it did.

*Skein: a length of thread, or a flock of geese in flight. From Honk Industries, naturally. It was called honk-core until December 2026.*

Language models guess for a living. That is fine. The software around them should not. Skein sits between you, a model and your computer, and its job is to be the boring one: it writes down what it is about to do, does it once, records what happened, and stops.

When it doesn't know something, it says so. That turns out to be the unusual part.

## What it promises

- **A cost is billed or unknown.** You see what the provider charged, or the word "unknown". Never an estimate dressed as a fact.
- **Nothing runs behind your back.** No generated titles, no background reviewers, no cache warmers, no quiet switch to another model. When there is no work, there is no process.
- **Nothing happens twice by accident.** In a saved thread, every request is recorded before it is sent. If the reply is lost, Skein says the outcome is unknown. It does not try again and hope. An old or second copy of a thread is refused too, as long as both are run with the same home folder and Skein's note of who owns the thread is still in it. Don't count on Skein to notice a copy that is run under another `HOME`, by another account or on another computer.
- **If it can't enforce a rule, it refuses.** An unknown setting or an unsupported sandbox stops the run. It does not carry on with less protection and a cheerful tone.

These are four of the 20 rules in [`INVARIANTS.md`](INVARIANTS.md). The code does not meet all 20 yet. The known gaps are listed in [`HANDOFF.md`](HANDOFF.md).

## Where it is today

Early. The foundation works, and the first agent on top of it, `skein ask`, has now answered real questions on a live model. The first answer was right, down to every line it cited. On a harder question from outside this repository, two attempts gave no fully correct answer, and along the way the model said it had read every line of a file when it had not. Skein now tells you, and the model, when output was cut. Check the answers anyway.

**Works**

- Single requests and multi-turn threads, with attributable cost.
- A journal of each thread that survives being killed mid-write. Interrupted work continues, and what is unknown stays marked unknown.
- Questions about a folder, with `skein ask`. Follow-ups and interruptions are handled, and a copied thread is refused within the same home folder.
- An application for all of that: `skein`. It asks, goes on and stops, shows the answer while it is written, opens the outputs and the files an answer rests on, and says when a line is no longer the line that was meant.
- Work that goes on when its window closes. Come back to it from any window, with its folder, prompt and route as they were.
- A stop line by estimate for each thread on paid routes.
- A model on your ChatGPT plan, signed in through your browser.
- Shell commands, on macOS, with any route. They can read the folders you name but change nothing and reach no network.

**Does not work yet**

- Editing files, or running commands that change anything.
- A hard spending cap on live providers. It needs a guaranteed maximum price, and no provider offers one, so Skein refuses to pretend. The stop line is a good brake and not a wall: when a cost is unknown, the real total can exceed the estimate.
- Telling it something while it works. Words typed meanwhile wait in the line, and it says so.
- Linux. FreeBSD is parked.

If you want an agent for this afternoon, use a different one. There are several good ones, and [`RESEARCH.md`](RESEARCH.md) compares eight.

## Where it is going

The next design has four parts:

| Part | Job |
|---|---|
| **Journal** | Remembers everything that was intended and everything that happened |
| **View** | Says what a command can touch. The operating system enforces it |
| **Loop** | Reads the journal and picks the next step |
| **Route** | Reaches one model, the one you chose |

You reach them through an application and through the shell, with the same words. The application comes first now, in five steps: open, steer, change, delegate, further. Each ends when it has been used for real work, and not when its tests pass.

The view carries most of the weight. Most agents ask permission for each command, and people learn to press yes. Skein will ask only when a command needs to reach further than you already allowed.

It is approved. The journal, the loop, the routes and a read-only view are built, and the application can ask. The reasoning is in [`ADR-0008`](ADR/0008-journal-view-loop-route-and-effect-recovery.md), [`ADR-0016`](ADR/0016-the-application-comes-first.md) and [`ADR-0017`](ADR/0017-the-operating-system-carries-the-lifecycle.md), and the steps are in [`ARCHITECTURE.md`](ARCHITECTURE.md).

## Try it

Written in Rust. The core has five direct dependencies, and the application adds two small Unicode tables. Tested with Rust 1.98.1 on macOS (arm64). FreeBSD is parked: an older version ran there, the current one is untested.

```sh
cargo build --release --locked     # two programs, skein and skein-app; keep them in one folder
python3 scripts/check_adr0005.py   # the gate: every test, size and dependency limits. Needs tmux
```

Settings live in one JSON file. The key is read only from the file you name, which must be yours alone (`chmod 600`). `~/.config/skein` is a good place, because no command can read anything there:

```json
{
  "route": {
    "base_url": "https://openrouter.ai/api/v1",
    "model": "deepseek/deepseek-v4.1-flash-1214",
    "provider_only": ["fireworks/spot/flex"],
    "expected_response_provider": "Fireworks",
    "billing": "metered",
    "credential_file": "/absolute/path/to/key"
  }
}
```

### Ask a question

`skein ask` needs two small files in `~/.config/skein`. A **route** is one way to reach one model, and a **role** says what the model is told, what it may read and which routes may see it:

`routes/luna.json`, for your ChatGPT plan. Sign in once first with `login/skein-login`:

```json
{
  "base_url": "https://api.openai.com/v1",
  "model": "gpt-6-luna",
  "billing": "subscription",
  "stream": true,
  "credential_file": "/absolute/path/to/.config/skein/chatgpt.json",
  "credits_blocked_on": "the date you checked, as YYYY-MM-DD"
}
```

Claude over OpenRouter caches nothing unless it is asked to, and each step sends the whole conversation again. `"prompt_cache": true` asks for it:

```json
{
  "base_url": "https://openrouter.ai/api/v1",
  "model": "anthropic/claude-sonnet-5.6",
  "provider_only": ["anthropic"],
  "expected_response_provider": "Anthropic",
  "billing": "metered",
  "stream": true,
  "prompt_cache": true,
  "credential_file": "/absolute/path/to/key"
}
```

What is new in a request then costs a quarter more than plain input, and what was sent within the last five minutes a twentieth of it (Sonnet's prices on 2026-12-24). So it pays in conversations of several steps and costs more for a single request. How much it saves in real use has not been measured.

`roles/look.json`:

```json
{
  "routes": ["luna"],
  "system_prompt": "Answer from the files, and name the file and line for each claim.",
  "view": {"read": ["."]},
  "limits": {"max_requests": 20, "max_tool_calls": 40, "max_wall_seconds": 600}
}
```

```sh
cd some/project
skein ask "Where are timeouts handled?"
skein ask --thread 1f2e3d4c "And who calls that?"   # go on with a thread
skein ask --thread 1f2e3d4c                         # finish one that was interrupted
skein fork --thread 1f2e3d4c                        # continue a copy as a new thread
git diff | skein ask "What could break?"            # piped text goes along, marked as piped

skein new "..."                                     # the same as ask, without staying to watch
skein watch 1f2e                                    # follow it; leaving does not stop it
skein stop 1f2e                                     # ends it. What is done is kept
```

In a terminal the work goes on if the window closes; Ctrl-C stops it. A thread stays with the folder, the prompt and the route it began with. If one of them cannot be used any more, Skein refuses and names the flag that says what you mean: `--here` or `--route`.

If a request was sent and its answer never arrived, Skein does not repeat it by itself, because it may already count. After any failure it prints the command that goes on, with `--resend` where that is needed, and with `--accept-unknown-cost` if nobody can say what the thread has cost so far.

The model may run shell commands that read `.`, the folder you are in, and nothing else of yours. Whatever it reads, the route sees.

Some files stay closed even there, because their names usually mean secrets: `.env` and `.env.*`, `.envrc`, `.netrc`, `.npmrc`, `.pypirc`, `.pgpass`, `.git-credentials`, `.git/config`, `.docker/config.json`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa` and its kind, and the folders `.ssh`, `.aws`, `.gnupg`, `.kube`, `.hermes` and `Keychains`. **This list is partial and goes by name alone.** A key in any other file can be read and sent to the provider, and so can one that was ever committed, through git. Don't ask about a folder that holds secrets you would mind sharing.

On a paid route a thread warns at $1 and stops at $5 by estimate; only a limit on the provider's own key is a real cap.

### Or in the application

```sh
skein                            # opens the application: ← and → go out and in, ? helps
skein desk                       # the same assignments as text
skein open 1f2e                  # one conversation; the beginning of a name is enough
skein open 1f2e | less           # as text. all, turns, cost, refs and copy work alike
skein find "journal lock"
skein desk --json                # what the application itself is given
```

What you type begins an assignment about the folder you started it in. Files that an answer names open from the folder the conversation is about, wherever you are. The open conversation follows by itself; the desk is as it was when you came, and Ctrl-L looks again. It does nothing while you do nothing.

A goose may be asleep on your desk. `/goose` sends her away, and she stays away.

### Settings in one file

To use your ChatGPT plan instead of a paid key, sign in once with `login/skein-login`. It opens your browser, saves the sign-in in a file only you can read, and prints the route settings to use. Skein records those requests as "not metered", never as free.

```sh
# one request, nothing saved
skein run --config route.json --prompt "Summarize RFC 9110 in one line" --no-store

# a thread that remembers
skein run --config route.json --prompt "..." --thread ./threads/demo
skein inspect --thread ./threads/demo

# after an interruption: go on from where it stopped
skein run --config route.json --thread ./threads/demo

# if the last request may already have been billed, Skein stops; this sends it again
skein run --config route.json --thread ./threads/demo --resend

# a copied, restored or moved thread is refused (same home folder); this continues it as a new one
skein fork --thread ./threads/demo --to ./threads/demo-2

# if the crash cut a record in half, remove that half first
skein recover --thread ./threads/demo

# everything in a thread, as JSON
skein export --thread ./threads/demo
```

`skein run` prints JSON, including whether the cost was settled, verified as zero, or unknown.

## Numbers

One blank request to a local mock server, median, on an arm64 Mac:

| | Cold | Warm |
|---|---:|---:|
| skein | 55 ms | 89 ms |
| A minimal Python client | 178 ms | 171 ms |
| A stripped-down full agent (Hermes) | 1,815 ms | 1,823 ms |

These are from 2026-12-20, before the journal and the routes were rewritten, and have not been measured again. Skein ran in a separate session, hours after the others, which is probably why its warm result is slower than its cold one. This measures overhead, not usefulness. **Nothing here shows that skein completes real work better or cheaper than anything else.** That has not been tested. When it is, the result goes here either way. ([skein's results](bench/phase1/results/2026-12-20-m1c-macos-r2/), [the others](bench/phase0/results/2026-12-20-s0-native-time-supplement/))

## What it will not become

A personal assistant platform, a chat gateway, a plugin marketplace or a vector database. It will not ask one model which model to ask. It will not gain a feature because another agent has it.

## Finding your way around

| Read this | For |
|---|---|
| [`INVARIANTS.md`](INVARIANTS.md) | The rules, and the only file worth memorizing |
| [`HANDOFF.md`](HANDOFF.md) | What is true right now, including what is broken |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | The design and the roadmap |
| [`ADR/`](ADR/) | Why each decision was made, and what lost |
| [`PRD.md`](PRD.md) | What it is for |
| [`INTERFACE.md`](INTERFACE.md) | What its interface refuses to become |
| [`BENCHMARK.md`](BENCHMARK.md) | How claims get tested |
| [`RESEARCH.md`](RESEARCH.md) | What other agents taught us |
| [`reviews/`](reviews/) | Independent reviews, including the unflattering ones |
| [`AGENTS.md`](AGENTS.md) | House rules for the models that work here |

Much of this repository was written by language models, supervised by one person. That is a large part of why it keeps so many receipts.

skein is independent of [Hermes Agent](https://github.com/NousResearch/hermes-agent), which served as the comparison baseline.

Apache-2.0.
