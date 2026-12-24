# Skein

A small agent runtime that tells you the truth about what it did.

*Skein: a length of thread, or a flock of geese in flight. From Honk Industries, naturally.*

You ask about a folder. A model you chose looks through it with shell commands that can change nothing, and answers. Skein writes down what it is about to do, does it once, records what happened, and stops. When it doesn't know something, it says so.

- **A cost is billed or unknown.** Never an estimate dressed as a fact.
- **Nothing runs behind your back.** No generated titles, no quiet switch to another model. When there is no work, there is no process.
- **Nothing happens twice by accident.** If a reply is lost, the outcome is unknown, and Skein doesn't try again and hope.
- **If it can't enforce a rule, it refuses.**

## Where it is

Early, on macOS (arm64). It asks, follows up and stops, in the shell and in an application, and goes on working when the window closes. It can't edit files or take instructions midway yet. Check the answers: on one harder question, neither of two was fully correct.

## Try it

You need Rust. The tests, `python3 scripts/check.py`, also need `tmux`.

```sh
cargo build --release --locked
install -m 755 target/release/skein target/release/skein-app ~/.local/bin/
install -d ~/.local/share/man/man1 && install -m 644 skein.1 ~/.local/share/man/man1/
```

Skein reads two small files in `~/.config/skein`. A **route** is one way to reach one model. This is `routes/luna.json`, for a ChatGPT plan; sign in first with `login/skein-login`, which says what to check about credits:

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

A paid route through OpenRouter, with its key in a file only you can read (`chmod 600`):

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

Any route can say `"context_tokens": 922000`, so that Skein warns before a thread is full, and `"efforts"`, a list of what `skein effort` may pin. A paid one can have a `"service_tier"` and its price for a million tokens: `"price": {"input_usd": "…", "cached_input_usd": "…", "output_usd": "…", "checked_on": "YYYY-MM-DD"}`.

A **role** says what the model is told, what it may read and which routes may see it. This is `roles/look.json`:

```json
{
  "routes": ["luna"],
  "system_prompt": "Answer from the files, and name the file and line for each claim.",
  "view": {"read": ["."]},
  "limits": {"max_requests": 20, "max_tool_calls": 40, "max_wall_seconds": 600}
}
```

Then, in the folder you want to ask about:

```sh
skein ask "Where are timeouts handled?"
```

`skein` alone opens the application, where `?` helps. The rest is in `man skein`.

## Before you point it at something

**Whatever the model reads, the provider sees.** Some files stay closed because their names usually mean secrets: `.env*`, `.envrc`, `.netrc`, `.npmrc`, `.pypirc`, `.pgpass`, `.git-credentials`, `.git/config`, `.docker/config.json`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa` and its kind, and the folders `.ssh`, `.aws`, `.gnupg`, `.kube`, `.hermes` and `Keychains`. The list is partial. A key in any other file can be sent, and so can one that was ever committed.

On a paid route a thread warns at $1 and stops at $5, by estimate. Only a limit on the provider's own key is a real cap.

A goose may be asleep on your desk. `/goose` sends her away, and she stays away. Her portrait, and the dogs', are in [`art/`](art).

## More

[`DESIGN.md`](DESIGN.md) has the rules and the decisions, [`AGENTS.md`](AGENTS.md) how to work here. Mostly written by language models, supervised by one person.

Apache-2.0.
