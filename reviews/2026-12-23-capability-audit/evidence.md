# Evidence for the capability audit

2026-12-23. Belongs to [the report](../2026-12-23-capability-audit.md), which says what follows from it.

**Labels.** *Measured*: counted by a script in this folder. *Source*: read in code at a pinned revision. *Documented*: the maintainers' words. *Observed*: done by hand once. *Reading*: my interpretation.

**† marks a count of the owner's private use.** Earlier work kept such counts out of this public repository (`RESEARCH.md` L-21). They are here because the argument needs them, and he allowed it on 2026-12-24 (report, section 10). They contain no text, title, name, path or spending total. The full counts are in `scratch/private/use.json`, which Git ignores.

---

## 1. What was read

| Source | How | Limits |
|---|---|---|
| Hermes archive of 2026-12-13, restored by the owner from Time Machine | SQLite, read-only and immutable. 2,732 sessions, 222,805 messages, 2026-08-26 to 2026-12-12 † | Hermes pruned old sessions. Its write-ahead file (4 KB) was not applied |
| Hermes archive of 2026-12-21, made by the migration's backup script | The same. 198 sessions, 36,528 messages, 2026-12-16 to 12-21 † | No session appears in both archives. 12-13 to 12-15 is in neither |
| Four small databases beside the first archive | Counts only | |
| Migration records of 2026-12-21: assessment, setup, skill analysis, decommission plan, handoff | Read | Written by agents. Checked where the archives allow it |
| omp: settings and their two earlier versions, 61 session files, usage database (temporary copy) | Counts by script. The owner's own messages were read by me, not by a delegate | Two and a half days |
| Tern: settings, services, the log of its remote server | Read, counted | Which client connected is not recorded beyond one key |
| Project wiki, `hermes-native`, `hermes-micro`, fleet documents | Read | Dated statements, not re-run |
| Skein: all authoritative documents, all of `src/journal.rs`, `engine.rs`, `ask.rs`, `role.rs`, `spend.rs`, `exec.rs`, `main.rs`; most of `config.rs`; the prototype's event model | Read | `sandbox.rs`, `ledger.rs`, `money.rs`, `policy.rs` skimmed |
| Six other harnesses, a dozen mature programs | Three delegates, public material only. I re-read the quoted lines behind every claim used here | Not run |

**Not read:** credentials, `.env` files, token folders, the Keychain, the two `sessions.tar.gz` archives (their content is in the databases), the iCloud research archive. Mini and Lando2 were not contacted. **Specialist profiles were deleted without an archive** on 2026-12-21, by the owner's choice; what they did is known only from the fleet documents.

The two archives extend an earlier analysis that ended on 12-07 (1,712 sessions).

---

## 2. How the owner works

*Measured* by `measure_use.py`. A **turn** runs from one of his messages to the last thing that happened before his next one. Waiting is inside it.

| † | Hermes, Aug 26 to Dec 12 | Hermes, Dec 16 to 21 | omp, Dec 21 to 23 |
|---|---:|---:|---:|
| Turns with at least one model call | 3,997 | 648 | 111 |
| Median turn | 1.0 min | 1.6 min | 1.7 min |
| 95th percentile | 27 min | 24 min | 57 min |
| Turns longer than 30 minutes | 178 | 25 | 7 |
| **Their share of all working time** (turns under 4 hours) | **43%** | **29%** | **50%** |
| Model calls per turn, 95th percentile and highest | 57, 391 | 47, 184 | 45, 95 |
| Turns in which he spoke while it ran | 235 (6%) | 30 (5%) | 20 (18%) |
| Child agents | 1,237 | 119 | 44 |
| Children per parent, median and highest | 3, 46 | 5, 16 | 1, 12 |
| Most children at the same time | 14 | 10 | 7 |
| Children on another model than the parent | 82% | 48% | not counted |
| Conversations with more than one main model | 27 of 552 | 16 of 70 | 56 changes in 17 |
| Shell commands naming a network program | 8.9% | 13.0% | 4.3% |

- **Most turns are short, and much of the time is in the few long ones.** Both halves matter: the program must be quick for the many and leave him alone for the few.
- **The network share counts names, not connections.** It finds `git push`, `ssh`, `curl`, `gh`, package tools and the like. It misses a Python script that uses the network, and it counts `npm --version`, which does not.
- **32 at once was not found.** The owner remembers swarms of 16 by 2. The archives show 14 at the same time. They may have been pruned, or the swarms counted differently.
- **Conversations grow large.** 7 of 16 omp conversations sent a request of more than 272,000 tokens †, the size from which GPT-6 Luna's price rises (`ADR-0009`).
- **Unknown outcomes are rare.** Hermes marked 11 of 222,805 messages that way †. This agrees with `ADR-0008`.
- **No real cost was ever recorded.** All 3,619 rows of both archives hold a zero where the settled cost belongs †. `RESEARCH.md` found the same.

### Approvals under omp, two and a half days

| † | |
|---|---:|
| Asked | 857 |
| Approved | 779 |
| Refused by him | **3** |
| Refused because nobody was there | 75 |
| Median time to answer | 2.9 s |
| Answered within 3 seconds | 396 of 782 |
| **Longest wait** | **229 min** |

The longest was one question about one file. The agent stood still for almost four hours †, with everything else it could have done.

The rules behind the questions, from the settings and their dated backups (*measured*):

| | Rules | Of these, ask | Mode |
|---|---:|---:|---|
| 12-21, 11:42 | 192 | 137 | ask, remember |
| 12-23, before 15:54 | 137 | 92 | run everything |
| 12-23, 15:55 | 66 | 21 | run everything |

*Reading.* This is approval fatigue, measured. A careful policy was written, answered yes 779 times, and switched off on the third day. The result protects less than a coarser policy would have.

### What he said while work was running

All 52 messages under omp †, sorted by hand. Another reader might move a few.

| Kind | Count | Example of the kind, not a quotation |
|---|---:|---|
| Facts, background, design input | 16 | what the thing should look like; where a file is |
| Something else to do, now or afterwards | 10 | "when you are done, also …" |
| A change of direction or manner | 9 | stop this line of work; report now and then |
| A question about what is going on | 8 | what are you doing? is it fixed? |
| A reaction | 5 | |
| Permission | 3 | you may do this here, and not that |
| Empty | 1 | |

*Reading.* Only 9 of 52 redirect the work. 8 could be answered from the record without disturbing anybody. 10 want to wait their turn. A single "steer" treats them all alike.

Permissions, in these and in his ordinary messages, have a recognizable shape: **what, how much or how often, until when, and what is not included.** For example: a number of requests; one branch, for the length of one assignment, without pushing; a sum for one experiment.

### The connection to his phone or laptop

Tern's log since 12-21, read before this audit added to it †: 103 logins. 9 ended with a goodbye, 42 with a lost connection, 51 by timing out. *Reading:* losing the connection is the ordinary way a remote session ends, not an accident.

---

## 3. Used, configured, abandoned, worked around, needed

| | What | Evidence |
|---|---|---|
| **Used all the time** | Shell, reading, searching and editing files; web search; child agents; long conversations; speaking midway; several models; independent review | Section 2; tool counts |
| **Used steadily** | Looking at pictures (95 Hermes sessions †); searching his own past sessions (117 sessions †); background commands; answering questions | Tool counts |
| **Used in some projects only** | Reverse-engineering tools, virtual machines, mail | Tool counts; the reverse-engineering server is still kept |
| **Configured and hardly used** | Most skills: the 20 most used made up about 65% of all loads, 53 of the installed ones were never loaded. Automatic memory under omp: 104 model calls, 2 look-ups †. Mail and reverse-engineering servers in omp: defined, switched off | Migration analysis; session files |
| **Built and never used** | Hermes rooms for several agents: 16 tables, all but one empty in both archives. Apple containers: "0% organic adoption" (`RESEARCH.md` section 7) | Databases |
| **Abandoned on purpose** | Gateway, dashboards, message bridges, named specialists as separate installations, tmux workspace, terminal mail client, local forks of Hermes, scheduled housekeeping | Migration records |
| **Worked around** | See section 5 | |
| **Needed and never written down** | Section 6 of this file | |

**Scheduled work was housekeeping for the tool itself.** 548 scheduled runs within four days †; 521 of them had nothing to do. The two jobs that remained filed chats into projects and archived idle ones.

**Much of the work was about the tool.** 150 of 535 Hermes conversations name an agent tool or one of its parts in their title † (a search for words, so an estimate). The manual of Hermes was its most-loaded skill. Of the 111 omp turns, most belong to Skein or to setting up omp. `PRD.md` section 7 counts that as failure if it lasts.

---

## 4. Hermes and today

| | Improved | Got worse | Given up on purpose | Worth another look |
|---|---|---|---|---|
| **Work** | Better coding tools; longer turns; review by a second model | Finding old conversations. Hermes searched all of them; omp has no such command, and its history did not move over | One gateway for everything | **Search over his own history**, from outside Skein |
| **Reach** | Phone and laptop see the same session | Mail, calendar and notes no longer reachable; specialists gone with their memory | Peers, bots, bridges | **Mail**, as one named tool, if he wants it |
| **Control** | A spending limit that includes children | Asked far more often, then not at all | Per-command approval | Permission by reach (`ADR-0008`) |
| **Routing** | Roles, tiers, his own subscriptions | A settings key for the provider was silently ignored on one path | | Showing exactly what is sent |
| **Machine** | No gateway of about 1.25 GiB (fleet report, 12-18) | Tern's session process used 2.0 GB (*observed* once) | | |
| **Upkeep** | 24 skills instead of 183 | Two and a half days of settings work | Plugins, forks, updates | |
| **Written progress** | | For eleven days in November and December, an agent kept a journal in Apple Notes, 484 entries in 73 sessions †. It is gone | | **An account of long work he can read elsewhere** |

---

## 5. Why he built tools of his own

| Tool | What was missing | What it says about Skein |
|---|---|---|
| Two omp skills that capture requests with a fake server (12-23) | No way to see what the tool really sends. They found that a provider setting never left the machine | Show the exact request before it is sent. Skein already builds it in one place |
| `hermes-tmux-workspace` | Sight of many workers; closing a view without killing work | `RESEARCH.md` section 3.4 |
| A skill that moved a conversation into tmux (12-15) | A conversation begun in one window could not be continued elsewhere | Work must not belong to a window |
| A small database in which sessions claimed Git worktrees † | Two sessions writing in one folder | One writer for each folder, said out loud |
| A program that sent questions to the right specialist | Agents could not find it themselves | Few, named things. No discovery |
| TestBench, 439 tests in one suite | "It passes" without proof | Checks with receipts, already planned, in Change |
| A program that added up spending | No true cost, and costs outside the main count | Built in Skein |
| `caffeinate` by hand, noted and released | Work stopped when the Mac slept | `caffeinate -i skein ask …` does it. Nothing to build |
| A nightly updater; many commands to look after the gateway † | Upkeep | No service, no updater |
| A very small runtime in C, before Skein | Curiosity, and the wish for something small | It stored calls before running them and showed missing numbers as "N/A". The same instincts as Skein |
| Notes and a wiki | Knowledge that survives a session, and that he can read and correct | Files he owns. Of 43 automatic memory entries waiting in Hermes on 12-10, 34 were stale † (his notes of that day) |

---

## 6. Needs that nobody had written down

1. **Who said it.** One message in his omp record is 18,922 characters long and marked as his †. The interface wrote it, when he pressed a button. Claude Code fixed the same fault: an automatic "continue" was "showing as your own message" (changelog, 2.1.339).
2. **"What is going on?" without disturbing the work.** 8 of 52 midway messages.
3. **"Afterwards", next to "now".** 10 of 52.
4. **A drill for stopping well.** He asks for a stopping point, updated notes, a commit and rest. That is an instruction to the agent, not a feature.
5. **He is one of the tools.** Some steps only he could take: a sign-in, a setting on a web page, restoring a file. A request to him should be one exact thing to do, and other work should go on meanwhile.
6. **A long text pasted from elsewhere** is a normal way to begin: 12 of 163 messages were longer than 2,000 characters †.
7. **"What changed since I looked?"** Asked about a report and about the repository.
8. **Whose advice.** Once the second model objected to something he had allowed, and he had to say that it was wrong. Advice needs a name on it and no power.

---

## 7. Skein as it is today

*Measured* offline with a pretend model on this machine, `main` at `d9f36e4`, built from source: `probe_unix.py`, `probe_growth.py`.

| Tried | Result |
|---|---|
| `git diff \| skein ask "Review this"` | Exit 0. The piped text **never reached the model, and nothing says so** |
| `skein ask < question.txt` | Usage error |
| `skein ask -` | The model was asked "-" |
| `skein ask … \| head -1` | Panic, exit 101 |
| Unknown flag, unknown role, failed provider, no question | All exit 1 |
| An answer as JSON; a list of threads | Neither exists |
| The window closes during a request | The run dies. The request's outcome is unknown, and only `--resend` or a new question goes on |
| A second message while the first is being answered | Refused: "writer_locked" |
| A role that allows a two-hour run | Refused: at most 1,800 seconds (`src/config.rs:648`), 200 requests, 600 seconds for a command |
| The question in the process list | Visible to every program |
| What a journal holds | One time for the whole thread. Not the program's version, the route's name or who spoke |

**What holds up well.** Starting a new process for each turn costs little. With 190 commands and 3.7 MB on disk, 42 ms pass from the start to the first request, against 14 ms with 5 commands. Between requests Skein needs 47 ms instead of 35.

**Read in the code**

- **No setting tells OpenRouter that a provider may not collect data, or sets the reasoning effort, on a metered route** (`src/config.rs:253-291`, `:442`). There is none for a service tier either, but a tier can be pinned as part of a provider's name (section 10; corrected on 12-23, the first version of this audit denied it). What exists: the subscription route always sends `store: false` (`src/responses.rs:17`), and a metered route can switch OpenRouter's cache off. Three of the owner's OpenRouter models in omp carry a line that forbids data collection: Gemini Helium, DeepSeek and Inkling. For Gemini 4 Neon there is none in `models.yml`, and Mistral has no entry there; it is pinned to `mistral/zdr` where it is used (also corrected: I had written "all"). Moved to Skein as they are, the three would be refused; moved without that line, **they would lose it**.
- `skein fork` copies the receipts into the new thread and does not record where they came from (`src/journal.rs:499-508`). A sum over all threads would count the same money twice.
- `skein ask` never uses the older `read` tool, its rules or its sandbox (`src/role.rs:79-82`). They serve `skein run` and the tests.
- Tool calls run one after another (`src/engine.rs:734`). The journal already allows several open effects.
- The time limit for commands also limits processor time (`src/exec.rs:258`; known, `HANDOFF.md`).

**Size.** 7,706 of 10,000 lines are used, and most of M2 to M5 is not built. What serves only the old read tool, the strict local cap and its ledger adds up to about 2,200 lines, 29% (`count_old.py`; counted, not tried): `ledger.rs` 617, `policy.rs` 399, 641 of `sandbox.rs`, and 546 in five other files. About 4,800 lines of tests lean on them, among them suites that the gate requires.

### Can work outlive its window without a service?

*Measured* on macOS with models of the mechanism. `probe_detach.py`: one process per assignment in a session of its own, an append-only file, a folder it is told things through, a kernel lock.

| | |
|---|---|
| Window closed, worker in the window's session | Dies |
| Window closed, worker in its own session | Finishes |
| Message sent three times under one id, once after it had been taken | Recorded once, after 3 ms |
| Delay until a watcher sees a new record | 0.05 ms, median |
| Watching for 5 s while nothing happens | 0.05 ms of processor time |
| Worker killed outright | Told apart from "running" and from "finished" |
| Word said while nobody was running | Heard at the next start |

**The first version of the rules lost messages.** A reviewer found it: if the process dies with a message unread, nobody wakes the one who sent it. `probe_inbox.py` tests the corrected rules, in which the sender watches the life of the process and takes over if it ends:

| 300 rounds, 3 senders each, at the moment the work ends; in every third the process may be killed | Corrected rules | First version |
|---|---:|---:|
| Messages lost, of 900 | 0 | 12 |
| Heard twice | 0 | 0 |
| Starts refused because somebody was looking, of 2,000 | 0 | 0 |

Taking over needed 5 to 6 ms. Asking who holds a lock takes no lock itself (`F_GETLK`), and a missing file is left missing, so looking changes nothing. That was wrong in my second version, too: it created the file. The reviewer saw it.

- **Stopped on purpose:** the sender of an unread message does not start the work again. Without that rule he does (tried). The third reviewer found a gap in it: the stop can fall between the sender's look and his taking the lock. So he looks again when he has the lock, also tried at exactly that moment.
- **Senders who vanish at once:** of 900 messages, 810 were heard only at the next start, none was lost. The number varies a little from run to run. So nothing is promised about when.
- Repeating the first version gave 12 or 13 losses each time.

*Not tested:* logging out, sleep, FreeBSD, Linux, stopping a request under way.

### How much to set aside for a request?

`replay_holds.py` replays 3,453 recorded requests of 59 threads. The costs come from omp's price table, so this shows how the rules compare, not what a provider bills. Two things are easier here than in life: sizes are the counts reported afterwards, and what was sent before is assumed to be in the cache.

| Set aside before sending | Requests that cost more | Set aside per dollar spent | 16 random requests together cost more | 16 first requests together cost more |
|---|---:|---:|---:|---:|
| The largest cost so far in the thread (today's placeholder for an unknown cost) | 8.0% | 3.7 | 0.3% | **always** |
| Twice the last cost | 10.5% | 2.0 | 3.5% | always |
| The whole prompt as new, plus the output limit | 0.03% | 18.4 | never | never |
| **What was added as new, the rest as cached, plus the output limit** | **0.55%** | **4.7** | 0.02% | never |

A new worker has no history, so any rule that looks back sets aside nothing for a whole swarm. (`ADR-0008` never meant its placeholder for this: there it stands for unknown costs, and without a known one it asks for consent.)

With prices learned from the first half of the requests to each model and tried on its second half, 1,729 requests, the last rule set aside too little in 0.52%. All 9 cases had less than half of the expected tokens reported as cached. Why is not recorded.

---

## 8. How others do it

Revisions: codex `c0b7c8f`, opencode `9ecb408`, pi-mono `eef0f3a`, goose `583482f`, oh-my-pi `cb3b78f`, llm `57cacca`, mods `0425d0d`, gh `0c8853f`, ripgrep `496a9db`, make `b380278`. Claude Code is closed: its documents and changelog only.

### Work and its window

- **A supervisor brings work through, and then owes replay.** Codex calls replay after reconnecting "best effort" (`codex-rs/app-server/README.md:68`). When its daemon is updated, "active or queued work may be interrupted" (`app-server-daemon/README.md:75-76`). Claude Code has fixed background sessions "repeating their first prompt or a tool call after a restart" (2.1.341) and running a cancelled turn again (2.1.337).
- **Two kinds of midway message are common.** OpenCode: "steer delivers before the agent's next model call, even mid-work. queue waits until the agent finishes its current work" (`packages/schema/src/session-inbox.ts:14`). Its inbox is stored. Pi: "Follow-up messages enter after the agent has finished its pending work" (`how-pi-works.md:13`).
- **Questions hold work up.** In OpenCode a pending form never expires (`packages/core/src/form.ts:116`). Goose gives up after five minutes and goes on "without the information" (`mcp-elicitation.md:51`). Neither sets the question aside and works on something else.
- **A second model is often on without being asked.** Codex's approval reviewer is "default_enabled: true" (`codex-rs/features/src/lib.rs:2744-2750`), and "the backend now controls Guardian billing" (`feature_configs.rs:218`). Goose's reviewer lets a call through if the review fails (`adversary_inspector.rs:50`).
- **The served tier often cannot be known.** oh-my-pi: the provider's echo "cannot reveal a genuine downgrade, so a downgraded turn is recorded at the sent tier" (`openai-codex-responses.ts:1255-1256`). That is a guess, written down as a fact.

### Application and command

| | Convention | Source |
|---|---|---|
| Codex | The answer on standard output, all else on standard error. A pipe beside a prompt is appended as a `<stdin>` block | `codex-rs/exec/src/lib.rs:1-4`, `cli.rs:133-136` |
| Codex, going wrong | Panics if its output cannot be written | `event_processor.rs:114-122` |
| ripgrep | A closed pipe ends quietly with 0, "since the Rust runtime doesn't ask for PIPE signals" | `crates/core/main.rs:45-61` |
| OpenCode | Reads a pipe to its end, but gives an open, silent socket one second | `packages/cli/src/util/io.ts:26-34`, `packages/cli/src/run/run.ts:52` |
| Git | `--porcelain` "will remain stable across Git versions and regardless of user configuration" | [git-status](https://git-scm.com/docs/git-status) |
| restic | An unknown exit code "MUST be treated as a command failure" | [scripting](https://restic.readthedocs.io/en/stable/075_scripting.html) |
| gh | Asks only if input and output are both terminals | `pkg/iostreams/iostreams.go:276-282` |
| Terraform | A plan can be saved as a file. Applying a saved plan asks nothing more | [apply](https://developer.hashicorp.com/terraform/cli/commands/apply) |

### Older answers to the same questions

- **Unknown final price.** Telephone networks grant a quota, let it be renewed, and take back what was not used: "credit reservation … and … refunding of reserved credit that is not used" ([RFC 8506](https://www.rfc-editor.org/rfc/rfc8506.txt), 1.2). Cloud budgets report hours late. AWS and Google describe them as messages first; Google can also cap some services ([AWS](https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-managing-costs.html), [Google](https://docs.cloud.google.com/billing/docs/how-to/budgets)).
- **Shared limits without a broker.** GNU make hands out tokens through a pipe; a holder that dies takes its token along: "those slots will be lost for the rest of the build process" (`doc/make.texi:12685-12686`). A kernel lock is released when its holder dies.
- **Questions with an importance.** Debian's `debconf` sorts questions by priority and can run without asking, taking the defaults ([debconf(7)](https://manpages.debian.org/testing/debconf-doc/debconf.7.en.html)).
- **Permission with an end.** An SSH certificate can name a time span, one command and an address ([ssh-keygen](https://man.openbsd.org/ssh-keygen.1)).
- **Counting evidence.** "Systematic reviews have studies, rather than reports, as the unit of interest" ([Cochrane, chapter 5](https://www.cochrane.org/authors/handbooks-and-manuals/handbook/current/chapter-05)).

### One finding about macOS

`sandbox-exec` cannot allow single hosts: "host must be * or localhost in network address" (*observed*, by name and by number). A view that says "only GitHub" would be a promise the system cannot keep.

---

## 9. Mistakes made here

- I first counted refusals because nobody was there as quick answers. Corrected in the script.
- I first took the journal to lack the working folder. It is there, inside the description of the `exec` tool.
- The first version of the detach probe forgot messages it had already recorded if it crashed before deleting the file. Real code must read the ids from the journal.
- The figure of 62% of time in long turns, which I had at first, included one turn of 244 minutes that stood still for 229 of them. Turns of four hours and more are now left out: 50%.
- I first wrote that a lead under omp had 8 children in the middle. It is 1: five of nine had one.
- The first rules for speaking to running work could lose a message. The reviewer saw it, not I. Two later versions had smaller faults of the same kind, also found by reviewers.
- I left Claude out, although it was the owner's main model in omp and wrote the audit. I had listed which *terms* a route can state and never asked which *providers* he uses. He asked; I had not. Section 10 is the repair, with a second look for other gaps of that kind.
- I called a tier impossible to pin without having looked at how OpenRouter names its endpoints.

---

## 10. Models: what he uses, what Skein does, what Claude needs

Added on 2026-12-23 at the owner's request.

### Use

omp, up to the same moment as the other figures †:

| Model | Replies of 3,481 | Way |
|---|---:|---|
| DeepSeek V4.1 Flash | 1,227 | OpenRouter |
| Mistral 5 Flash | 1,170 | OpenRouter |
| **Claude Opus 5.6** | **717** | **Anthropic's own API** |
| Gemini Helium | 175 | OpenRouter, flex |
| Gemini 4 Neon | 122 | OpenRouter, flex |
| GPT-6.3 Astra | 61 | ChatGPT plan |
| Inkling 2 Small | 9 | OpenRouter |

- Claude led conversations and never served as a child. omp puts a cost on them, which equals Anthropic's published prices for the same tokens to the cent; every cache write was recorded as one for an hour. So a dated price list and the reported tokens are enough. **How omp signs in to Anthropic, and so whether this money was really paid, I did not look up**: that would mean reading credentials.
- He changed the model by hand 11 times, in 8 conversations. In Hermes 27 of 552 and 16 of 70 conversations had more than one main model.

### What `skein` does with a route today

`probe_route.py`, with the built program and a stand-in for the provider:

| Tried | Found |
|---|---|
| Three questions in one thread, the second with `--route two` | They went to `one`, `two`, `one`. **The choice is forgotten, and the whole conversation goes back to the first provider without a word** |
| The role file edited, or another folder, in the middle of a thread | The prompt, or the description of `exec`, changes for the whole conversation |
| `provider_only: ["google-ai-studio/flex"]` | Sent unchanged, fallbacks off |
| The reply reports the tier `default` | Accepted, and not mentioned |
| Effort, data policy, tier or temperature as fields of a metered route | Refused before anything is sent |

### Four words

*Requested*: in a file or a command of the owner. *Transmitted*: in the recorded bytes. *Reported*: a field in the reply, so the provider's word about itself. *Verified*: supported by something else than that word. **Matching a report is not verification.** By this measure Skein verifies nothing about a route today, and can never verify most of it. The table describes `main`, not the throwaway build.

| | Transmitted | Reported | Verified |
|---|---|---|---|
| Model | yes | yes; compared today | no |
| Provider at OpenRouter | yes | yes; compared today | no |
| **Tier at OpenRouter** | as part of the provider's name | OpenRouter documents a field with "which tier was actually used"; Skein ignores it | Could be supported by the billed cost, if the tiers differ in price. Not built |
| Tier at Anthropic | no such format yet | `usage.service_tier`, by the documents | same |
| Effort | OpenAI plan only | OpenAI's format repeats the setting it was sent. None found at Anthropic or in OpenRouter's Chat format | no. The number of thinking tokens is a hint |
| Data policy at OpenRouter | no; the field is refused | no | no. OpenRouter calls its own data "not a definitive source" |
| Data policy at Anthropic | no such field in the request | no | no. A matter of contract |
| Cache | no marks. A route can switch OpenRouter's cache off with a header | token counts | The bill |

**No tier pin has been sent by Skein to a real provider.** What is said here about OpenRouter comes from its documents ([tiers](https://openrouter.ai/docs/guides/features/service-tiers), [providers](https://openrouter.ai/docs/guides/routing/provider-selection)). Two traps in them:

- `service_tier: "flex"` as a parameter may fall back to other endpoints priced at or below flex. `only: ["…/flex"]` may not. The name is the stricter pin.
- By default, providers that do not know a parameter "can still receive the request, but will ignore" it. **An effort could vanish without a word** unless `require_parameters` is sent.

### Native Claude: what the documents demand

Read on 2026-12-23, API version `2026-10-21`.

| | Finding | Source |
|---|---|---|
| **Sign-in** | A key from the Claude Console. Use of a Claude plan by other tools is not a right: Anthropic "may at its discretion allow" it, and tools that "misrepresent their identity" are prohibited. pi and oh-my-pi send Claude Code's name with a plan's token. **Skein must not** | [account](https://support.claude.com/en/articles/13189465-log-in-to-your-claude-account), [terms](https://code.claude.com/docs/en/legal-and-compliance); pi `anthropic-messages.ts:1225-1237` |
| **Money** | Metered. Max includes $100 and Ultra $200 of API credit a month, for a linked Console organization. A workspace can have a spending limit at Anthropic: a real wall | [credits](https://support.claude.com/en/articles/17154008), [errors](https://platform.claude.com/docs/en/api/errors) |
| **Cost** | A reply holds tokens and no amount. The cost report needs an administrator's key | [reference](https://platform.claude.com/docs/en/api/messages/create), [reports](https://platform.claude.com/docs/en/manage-claude/usage-cost-api) |
| **Thinking** | Always on for Opus 5.6, signed, and to be sent back exactly. If the prompt, the tools or an earlier message changed, Opus 5.6 answers with **error 400** | [prefix checks](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking/prefix-checks) |
| **Effort** | `output_config.effort`, five levels on newer models. The default depends on the model: `medium` for Opus 5.6, `high` for others. Changing it keeps the thinking valid, but the cached conversation can be lost. A way around that is in beta | [effort](https://platform.claude.com/docs/en/build-with-claude/effort), [caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching) |
| **Cache** | Asked for with one field in the request. Five minutes, or an hour at a higher price. The reply counts the two apart | same |
| **Streaming** | Blocks by number, arguments in pieces, running totals of tokens, a clear ending. Errors can come after status 200 | [streaming](https://platform.claude.com/docs/en/build-with-claude/streaming) |
| **Endings** | Also `refusal`, `max_tokens`, a full window; some are billed. That none of them counts as an answer is Skein's rule, not Anthropic's | [endings](https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons) |
| **Changing the provider** | "A turn from another provider's model goes at the end, as text and tool_use content. Claude's earlier thinking stays valid" | [preserved thinking](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking) |
| **Privacy** | Opus 5.6 is a "Covered Model": it requires 30 days of retention, unless an organization qualifies for an exception and sets it up. Without that, a role that demands "nothing kept" cannot use it | [retention](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention) |
| **Sampling** | `temperature`, `top_p` and `top_k` no longer exist | [version](https://platform.claude.com/docs/en/api/versioning) |

### How much code

I built it outside the repository and threw it away (`spike.json`; the patch lies in the ignored folder `scratch/`).

| | Lines in the core, net | Lines of tests, net | New dependencies |
|---|---:|---:|---:|
| Claude: request, stream, thinking, moving between providers, cost by price list, effort, errors | 417 | 277 | 0 |
| Choices: `name:words`, a thread that stays, lists for workers, harmless parameters, reported tier | 175 | 110 | 0 |

For comparison, pi's file for the same format has 1,912 lines, oh-my-pi's 5,472, opencode's in Rust 3,705. They do more: images, betas, plans, several platforms.

*Shown, against a stand-in:* a tool loop with signed thinking; the cost to the last digit; a conversation from Claude to another provider and back, without its thinking ever going there, nor to another address with the same format; an edited prompt that leaves out only the older thinking; a last tool call that stays open; seven bad endings. Five sabotaged versions fail. All older tests pass but three in `view.rs`, which fail in the same place on the unchanged code: my build folder lay under `/tmp`.

*Not shown:* **that Anthropic accepts any of it.** No request left this computer. My stand-in checks what I read, not what they do. The first version refused a stream the documents allow, and a reviewer found it. The build prices only the five-minute cache, and knows no price that depends on the length of the prompt, as Haiku 5.5 has.

### Other capabilities I had overlooked

I compared every tool used 20 times or more in the archives and in omp, and omp's events, with the inventory. What he does in omp's menus and with its keys leaves no trace there, so this cannot find everything.

| Found † | In the inventory now |
|---|---|
| Work in a browser: 744 calls in 81 conversations | `browser`, much later, as a declared tool. Until then omp |
| A list of what is left to do: 85 calls in Hermes, 48 in omp | `plan`, a file |
| omp shortened a full conversation 8 times, seven of them at 668,000 to 695,000 tokens | `context-room`. Skein would only fail there |
| The date and the folder, told to the model again and again | `situation`, never in the prompt, because of the rule on thinking |
| Refusals for lack of capacity. How often is not visible, omp waits by itself | `wait-out`. Skein stops at the first one, which does not suit unattended work |
| Using the screen like a person (175 calls), virtual machines (872 calls in 9 conversations), code in a lasting interpreter | Not added. The first is not Skein's work, the second is a declared tool, the third was decided against in `ADR-0008` |
