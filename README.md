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

What you read is printed, so it belongs to your terminal: scroll it, search it, copy it. To look closer, press →. Then ↑↓ choose a file or an output, Enter opens it, and ← comes back.

A file opens at the line that was meant, and says so if that line has moved or changed since:

![Source code, open at the line the answer named](art/screens/line.webp)

<details>
<summary>More: helpers, the list, work under way, help, a mistyped command, a narrow window, the dogs</summary>

![Three helpers, what each cost, and the answer made of theirs](art/screens/helpers.webp)
![Every thread and how it stands](art/screens/list.webp)
![An answer while it is being written](art/screens/working.webp)
![Help, beginning with what matters here](art/screens/help.webp)
![/modle: there is no such command, did you mean /model?](art/screens/meant.webp)
![The same answer in a narrow window](art/screens/narrow.webp)
![Frank and Wayne, the dogs](art/screens/dogs.webp)

</details>

The application is real; a script stood in for the model.

## Where it is

Early, on macOS (arm64), in the shell and as an application. Helpers are new. With Claude leading and DeepSeek reading, two real questions about this repository were answered in about two minutes each, for a cent and some of the plan. On the other routes they have only been tried with models that follow a script.

- Ask, follow up, interrupt, change your mind. Close the window, and the work goes on.
- Use a ChatGPT plan, a Claude plan, a model on your own computer, or one paid by use through OpenRouter. Change it in the middle of a thread.
- See what a thread cost and how full it is, and make room in it.
- Drag a screenshot into the window and ask about it.
- Have files changed, see each change where it happened, and take a whole turn back.
- Let the model send helpers, side by side: small models that read a lot, or a strong one for a second opinion. Or send them yourself. You see what each does and costs, and can open, stop or question any of them.
- Have helpers read public pages, from an address you give, or find them through a search service you have an account with. Those see none of your files, so there is little they could give away. What an answer cites opens as it was read, where the words it quotes seem to stand. Reading has been tried with a real model, searching only against a service that is a script.

Commands get neither the network nor your home folder, so what needs those can't be built or tested. The Claude plan is new: nobody has yet seen it renew a sign-in, reach its end, or meet extra usage.

**Check the answers.** Skein is careful about what it did, not about whether the model is right.

## Try it

Commands run on macOS only so far. On Linux and FreeBSD Skein just talks, and says so.

There is nothing to download yet, so you need Rust.

```sh
cargo build --release --locked
install -m 755 target/release/skein target/release/skein-app login/skein-login ~/.local/bin/
install -d ~/.local/share/man/man1 && install -m 644 skein.1 ~/.local/share/man/man1/
install -m 644 _skein /opt/homebrew/share/zsh/site-functions/   # Tab in zsh, or any folder of its fpath
```

To install it somewhere without Rust, make an archive there is nothing to do with but unpack:

```sh
scripts/release.py out                              # from the last commit, with its SHA-256 beside it
tar -xzf out/skein-*.tar.gz --strip-components 1 -C ~/.local
```

The same line upgrades it. If `~/.local/bin` is a link, the `tar` of macOS refuses, and wants a `-P` as well. To remove it, delete those files: your settings and threads are in `~/.config/skein` and `~/.local/state/skein`, and nothing here touches them.

```sh
skein                 # the first time, it offers to write its settings
skein login chatgpt   # or claude, or openrouter
skein config          # says what is ready, and asks what is missing
```

Then, in the folder you want to ask about:

```sh
skein ask "Where are timeouts handled?"
skein add opus                  # another model of your plan
skein add google/gemini-helium  # who serves one at OpenRouter, and for how much
```

To have something changed, use the role that may:

```sh
skein ask -r edit -n names "Rename step to stage in lib"
skein diff names      # what the last turn changed
skein undo names      # and back to what was there, or it says why not
```

Some roles only say what to do: `review`, `audit`, `plan` and `research` come with Skein. A Markdown file makes one of your own, or of your project, in `.skein/roles`. Only your own settings say what a role may touch, who sees it and what it may spend.

```sh
skein role review     # all it can do, before you use it
skein ask -r review "What is wrong with this change?"
skein role -e docs    # write your own
```

To have parts of it done side by side, say so, or let the model decide:

```sh
skein ask -n audit "Have a small model check each folder of src for unhandled errors. Then judge what they found."
skein list audit             # its helpers: what each does
skein reply audit/net "Which of these can a user cause?"
skein ask -w luna -w claude "Is this lock needed?"   # you choose who; /with luna,claude in the application
```

What has worked best is a strong model that leads and a cheap one that reads:

```sh
skein add -n deepseek -r look deepseek/deepseek-v4.1-flash-1214@deepinfra/fp8:high
```

Then put `"helpers": ["deepseek"]` into `~/.config/skein/roles/look.json`. A strong model that may choose tends to send its own kind. With `"web": true` beside it, helpers may read public pages:

```sh
skein ask "Have a helper read https://sqlite.org/limits.html. How many columns can a table have?"
```

`skein` alone opens the application, where `?` helps.

The settings are small files in `~/.config/skein`. A **route** is one way to reach one model, and says who pays. A **role** says what the model is told, what it may read or change, and which routes may see it. `man skein` has every setting, and the rest.

## Before you point it at something

**Whatever the model reads, the provider sees.** Some files stay closed because their names usually mean secrets: `.env*`, `.envrc`, `.netrc`, `.npmrc`, `.pypirc`, `.pgpass`, `.git-credentials`, `.credentials.json`, `.cargo/credentials.toml`, `.git/config`, `.docker/config.json`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa` and its kind, and the folders `.ssh`, `.aws`, `.gnupg`, `.kube`, `.hermes` and `Keychains`. The list is partial. A key in any other file can be sent, and so can one that was ever committed.

**A file can try to mislead the model.** Its commands have no network, which limits what comes of that and does not rule it out. Look at `skein diff` before you run what a turn has changed.

**On a Claude plan, some things are only observed.** Skein stops everything there once extra usage is reported. What exactly is sent, and who pays in the end, is up to Claude Code and Anthropic.

**On a paid route** a thread warns at $1 and stops at $5, by estimate. Only a limit on the provider's own key is a real cap.

A goose may be asleep on your desk. `/goose` sends her away, and she stays away. Her portrait, and the dogs', are in [`art/`](art).

## More

[`DESIGN.md`](DESIGN.md) has the rules and the decisions, [`AGENTS.md`](AGENTS.md) how to work here. Mostly written by language models, supervised by one person.

Apache-2.0.
