# AGENTS.md

[`DESIGN.md`](DESIGN.md) has the rules and the decisions in force.

## Build and test

```sh
cargo build --release --locked
cargo test --offline --locked --test view
python3 scripts/check.py   # the gate: everything. Needs tmux
```

- While working, run only the tests that cover the change.
- Run the gate once, before pushing code to `main`, not after each edit or commit. If it fails, fix it, rerun the part that failed, then the whole gate once.
- `DESIGN.md`, `AGENTS.md` and `README.md` need no gate. `skein.1` needs only `mandoc -T lint skein.1` and its examples test, in `app/tests/real.py`.
- Test what a user would notice. A bug fix comes with a test that fails without it.

## Commit

- Commit and push your own work without asking, `main` included. Then run `git pull --ff-only` in the main checkout if it is clean and on `main`; otherwise say so.
- The repository is public. No secrets, private addresses, machine paths or personal data.
- A decision changes a sentence in `DESIGN.md`, and the commit message says why. To add a paragraph, remove one.
- No ADRs, review files, audits or handoffs.
- Changes to the view, credentials, spending or stored data get one independent review. Findings go in the chat: fix them, or list them in one line.

## Principles

Real security boundaries and honest cost accounting stay.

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
