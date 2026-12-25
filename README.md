# Skein

A small agent runtime that tells you the truth about what it did.

*Skein: a length of thread, or a flock of geese in flight. From Honk Industries, naturally.*

You ask about a folder. A model you chose looks through it with shell commands and answers. They can change nothing, unless you pick a role that may. Skein writes down what it is about to do, does it once, records what happened, and stops. When it doesn't know something, it says so.

![The greeting: nothing needs you, and a goose](art/screens/greeting.webp)

- **A cost is billed or unknown.** Never an estimate dressed as a fact.
- **Nothing runs behind your back.** No generated titles, no quiet switch to another model. When there is no work, there is no process.
- **Nothing happens twice by accident.** If a reply is lost, the outcome is unknown, and Skein doesn't try again and hope.
- **If it can't enforce a rule, it refuses.**

## What it looks like

An answer, with what was run for it and what it cost:

![A question, the command that was run, the answer with the lines it names, and the cost](art/screens/answer.webp)

What you read is printed. It belongs to your terminal, so scroll it, search it, copy it. When you want to look closer, press →. Now ↑↓ choose a file or an output, Enter opens it, and ← comes back. It is the same on every page. What isn't underlined there isn't a link: Skein couldn't be sure where it leads.

A file opens at the line that was meant, and says so if that line has moved or changed since. The bar marks what came up in the thread:

![Source code, open at the line the answer named](art/screens/line.webp)

<details>
<summary>More: the list, work under way, help, a mistyped command, a narrow window, the dogs</summary>

![Every thread and how it stands](art/screens/list.webp)
![An answer while it is being written](art/screens/working.webp)
![Help, beginning with what matters here](art/screens/help.webp)
![/modle: there is no such command, did you mean /model?](art/screens/meant.webp)
![The same answer in a narrow window](art/screens/narrow.webp)
![Frank and Wayne, the dogs](art/screens/dogs.webp)

</details>

The application is real; a script stood in for the model.

## Where it is

Early, on macOS (arm64), in the shell and as an application.

- Ask, follow up, interrupt, change your mind. Close the window, and the work goes on.
- Use a ChatGPT plan, a Claude plan, a model on your own computer, or one paid by use through OpenRouter. Change it in the middle of a thread.
- See what a thread cost and how full it is, and make room in it with `/shorten`.
- Come back to an old answer, and be told which of its sources have changed.
- Drag a screenshot into the window and ask about it.
- Have files changed, see each change where it happened, and take a whole turn back.

It can't build or test what needs the network or your home folder. Commands don't get either.

**The Claude plan is new.** It has worked on a real one, with extra usage off. Nobody has yet seen it renew a sign-in, reach the end of a plan, or meet extra usage. After a stopped reply the token count is too low, because Claude Code hadn't told the rest.

**Check the answers.** Skein is careful about what it did, not about whether the model is right. On one harder question, neither of two answers was fully correct.

## Try it

You need Rust. The tests, `python3 scripts/check.py`, also need `tmux`.

```sh
cargo build --release --locked
install -m 755 target/release/skein target/release/skein-app login/skein-login ~/.local/bin/
install -d ~/.local/share/man/man1 && install -m 644 skein.1 ~/.local/share/man/man1/
install -m 644 _skein /opt/homebrew/share/zsh/site-functions/   # Tab in zsh, or any folder of its fpath
```

```sh
skein                 # the first time, it offers to write its settings
skein login chatgpt   # or claude, or openrouter
skein config          # says what is ready, and asks what is missing
```

The settings are small files in `~/.config/skein`, and `skein config` writes the first ones. A **route** is one way to reach one model, and says who pays. A **role** says what the model is told, what it may read, and which routes may see it. This one reads the folder you are in:

```json
{
  "routes": ["sonnet", "sol"],
  "system_prompt": "Answer from the files, and name the file and line for each claim.",
  "view": {"read": ["."]},
  "limits": {"max_requests": 20, "max_tool_calls": 40, "max_wall_seconds": 600}
}
```

`skein add opus` writes a route to another model of your plan. For OpenRouter, `skein add google/gemini-helium` lists who serves it and at what price, and `skein add -r look google/gemini-helium@google-ai-studio/flex:high` takes that provider and that effort, and lets the role `look` use it. Without `-r` no role may. `skein refresh` looks up the prices again, and changes nothing you chose.

Without a `view` it sees no files, which is right for a talk about nothing in particular. `/role` or `skein ask -r talk` chooses another one. Every setting is in `man skein`, with a route that is paid by use.

Then, in the folder you want to ask about:

```sh
skein ask "Where are timeouts handled?"
```

To have something changed, use the role that may:

```sh
skein ask -r edit -n names "Rename step to stage in lib"
skein diff names      # what the last turn changed, and whether it is still in place
skein undo names      # and back
```

If you have talked it over with a model that only reads, go on from there: `skein fork -r edit names` makes a copy of the thread that may change files. In the application it's `/role edit`.

It works on the files as they are, committed or not, and undo brings back exactly those. If you have changed one of them since, or while the model was at work, undo touches nothing and says why. Files that git ignores aren't followed: new and deleted ones are named, and stay as they are.

It can also build and test, as far as that needs no network. After an undo, build from clean: what was built stays. `skein config` lets the role read `~/.cargo/registry` and the tools that `mise` installed, if you have them. Others you add to its `read`.

`skein` alone opens the application, where `?` helps. The rest is in `man skein`.

## Before you point it at something

**Whatever the model reads, the provider sees.** Some files stay closed because their names usually mean secrets: `.env*`, `.envrc`, `.netrc`, `.npmrc`, `.pypirc`, `.pgpass`, `.git-credentials`, `.credentials.json`, `.cargo/credentials.toml`, `.git/config`, `.docker/config.json`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa` and its kind, and the folders `.ssh`, `.aws`, `.gnupg`, `.kube`, `.hermes` and `Keychains`. The list is partial. A key in any other file can be sent, and so can one that was ever committed.

**A file can try to mislead the model.** Commands have no network, and only read unless the role says otherwise, which limits what that can lead to. After a turn that changed files, look at `skein diff` before you run them. It doesn't keep what was read private: that goes to the provider and can turn up in an answer.

**On a Claude plan, some things are only observed.** Skein makes sure that a plan is signed in and that Claude Code has no tools of its own. Once extra usage is reported it sends nothing more, in any thread, until you delete the file it names. What exactly is sent, how often after a refusal, and who pays in the end, is up to Claude Code and Anthropic.

On a paid route a thread warns at $1 and stops at $5, by estimate. Only a limit on the provider's own key is a real cap.

A goose may be asleep on your desk. `/goose` sends her away, and she stays away. Her portrait, and the dogs', are in [`art/`](art).

## More

[`DESIGN.md`](DESIGN.md) has the rules and the decisions, [`AGENTS.md`](AGENTS.md) how to work here. Mostly written by language models, supervised by one person.

Apache-2.0.
