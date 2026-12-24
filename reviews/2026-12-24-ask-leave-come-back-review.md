# Review of "ask, leave, come back", 2026-12-24

What was reviewed: threads that keep what they go by, events, work that outlives its window, stopping, following, the application's side of all that, and the removal of the ledger and the `read` tool. By fresh reviewers that saw only a copy of the tree and the diff. They could run the programs, in home folders of their own, without network.

| Look | Reviewer | Verdict | Outcome |
|---|---|---|---|
| 1, the first design | one for the code, one for security | FAIL twice: a repeated request could be sent twice, a stop could reach later work | Corrected, then the machinery behind both was replaced (`ADR-0017`) |
| 2, all of it, lifecycle | `mistral-5-flash` | FAIL, 10 findings, 1 of them a blocker | 7 corrected, 1 found by both and corrected once, 2 declined |
| 2, all of it, security | `claude-opus-5-6`, read only | FAIL, 11 findings, 1 of them a blocker | 10 corrected, 1 declined |
| 3, corrections only | `mistral-5-flash` | FAIL, 4 findings: a stop in the instant a worker starts, keys of routes that are not in use, backups with hard links, advice chosen by a file name | all corrected, each with a test except the last |
| 4, those corrections | `claude-opus-5-6`, read only, in the worktree because its copy was missing | FAIL, 3 findings, none a blocker: a thread whose files are all hard links could not be followed, its advice led in a circle, a route file named `.JSON` was passed over | all corrected |
| 5, those three | the same reviewer | **PASS**, one minor finding | left open, see below |

The gate passed on what the last look saw: 135 Rust tests, 13 sign-in tests, 306 checks of the application, 7,384 core lines, 7,907 in the application, 5 direct dependencies of the core. macOS arm64, offline.

**The gravest ones.** A thread folder from elsewhere could hold a link that made `skein stop` end a process that has nothing to do with Skein. In the moment between two workers, a stop could end the second one. A command could read the keys of other routes if its folder held them. The words of a planted thread could end up in the command Skein recommends. Each has a test now that uses the real program.

**Declined**

- *A follower can end just as other work begins.* That is the same as work that begins a moment after he has gone. What he is told was true when it was told.
- *`max_tokens`, streaming, caching and the timeout of a route can change without a word.* What a thread holds on to is who receives it, what answers and who pays. Changes to these four are the owner's own, in his own file, and the date in `credits_blocked_on` has to change.
- *A provider that repeats a masked key gets its first and last characters recorded.* They are what the provider shows on purpose, and half a real key is still caught.

**Left open:** a thread from before 2026-12-24 whose files have a second name, as some backups make them, is refused when it is to go on, and the advice names the same command again. Nothing is sent or damaged, and `skein fork --thread NAME` works.

**Not tested:** the step between the last check for a stop and the sending of a request, which is microseconds wide.
