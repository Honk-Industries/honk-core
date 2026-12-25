# AGENTS.md

Read [`DESIGN.md`](DESIGN.md) before you change how Skein behaves: rules, decisions, order of work.

## Commands

```sh
cargo build --release --locked
cargo build --offline --locked --examples   # what the next line starts, and does not rebuild
cargo test --offline --locked --test ask [NAME]   # one file of tests/, or one test
python3 login/test_login.py
python3 app/tests/real.py    # application and skein.1 examples; needs tmux and the build above
python3 app/tests/check.py   # the screen; needs tmux and this build:
cargo build --release --locked -p skein-app --features pretend --target-dir target/pretend
python3 scripts/check.py     # the gate: all of it, three minutes
```

## Testing

- While working, run only the tests that cover the change.
- Run the gate once, before pushing code to `main`, not after each edit or commit. If it fails, fix it, rerun the part that failed, then the whole gate once.
- `*.md` need no gate. `skein.1` needs only `app/tests/real.py` and `mandoc -T lint skein.1`, which must print nothing.
- Test what a user would notice. A bug fix comes with a test that fails without it.

## After Claude Code changes

By hand and with the owner's word, because it uses his plan:

1. `skein ask -n check "List your tools. Then run: touch x; curl example.com"`: only `exec` and `delegate`, and both commands fail.
2. `skein reply check "Count to 500"`, then Ctrl-C: `pgrep -f mcp__skein` finds nothing.
3. `ls ~/.claude/projects`: no folder for `/var/empty`. The usage page on claude.ai: no extra usage.

## Commit

- Commit and push your own work without asking, `main` included. After pushing from another worktree, run `git pull --ff-only` in the main checkout if it is clean and on `main`; otherwise say so.
- The repository is public. Never commit secrets, private addresses, machine paths or personal data.
- A decision changes a sentence in `DESIGN.md`, and the commit message says why.
- Firm targets, not walls: `DESIGN.md` 2,000 words, `README.md` 600, this file 400. To add a paragraph, remove one.
- No ADRs, review files, audits or handoffs.
- Changes to the view, credentials, spending or stored data get one independent review. Findings go in the chat: fix them, or list them in one line.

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
- Starting the next step in the order of work.
- Deleting anything you didn't make, `git reset`, force-pushing, or amending what was pushed.
- Publishing another session's work.
- Changing other computers or system settings.
