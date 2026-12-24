# AGENTS.md

[`DESIGN.md`](DESIGN.md) says what Skein is, its rules and the decisions in force.

## Build and test

```sh
cargo build --release --locked
cargo test --offline --locked --test view   # one file, while working
python3 scripts/check.py                    # the gate: everything. Needs tmux
```

Test what a user would notice. A bug fix comes with a test that fails without it.

## Commit

- Commit and push your own work without asking, `main` included, once the gate passes. Then run `git pull --ff-only` in the main checkout if it is clean and on `main`; otherwise say so.
- The repository is public. No secrets, private addresses, machine paths or personal data.
- A decision changes a sentence in `DESIGN.md`, and the commit message says why. To add a paragraph, remove one.
- No ADRs, review files, audits or handoffs.
- Changes to the view, credentials, spending or stored data get one independent review. Findings go in the chat: fix them, or list them in one line.
- A milestone is done when the owner has used it for something real. Passing the gate only means it is ready for him to try.

## Principles

Skein is a personal Unix application. Real security boundaries and honest cost accounting stay.

1. Assume one user, one machine and a functioning operating system.
2. Prefer operating system primitives over application-level infrastructure.
3. Treat the filesystem as a legitimate interface, not an implementation detail to hide.
4. Require a demonstrated problem before introducing an abstraction.
5. Accept recoverable failures without elaborate prevention. Design for the ordinary ones: crashes, interrupted requests, network loss, accidental double submission, file errors. A documented limitation or a simple manual way out is often enough.
6. Complexity justifies itself, not simplicity. Once it is reliable enough for daily use, stop and ship; actual use justifies more.

## Ask the owner first

- Any request to a live model, paid or on his plan. Tests use a mock.
- Reading or using his keys and sign-ins.
- A new dependency, or a change to a rule in `DESIGN.md`.
- Starting the next step of the plan.
- Deleting anything you didn't make, `git reset`, force-pushing, or amending what was pushed.
- Publishing another session's work.
- Changing other computers or system settings.
