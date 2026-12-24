# Proposed changes to the authoritative documents

2026-12-23. Belongs to [the report](../2026-12-23-capability-audit.md). **None of this is applied.** When the owner has decided, the accepted parts move into the documents named here and this file becomes history. Until then the documents are right and this file is not.

"Decision n" refers to section 10 of the report. A change without one is mine to make, once the direction is approved. **Not everything here is due at once:** each decision record belongs to a step (report, section 7) and is decided when that step begins. For Open: ADR-0014, ADR-0015, and of ADR-0011 rules 1, 2, 6, 7 and 10. For Steer: the rest of ADR-0011. For Change: ADR-0012. For Delegate: ADR-0013, except its rule 7, which is decision 3 at the end of Open.

---

## 1. Conflicts and outdated assumptions found

| | Where | What is wrong | Resolved by |
|---|---|---|---|
| 1 | `ARCHITECTURE.md` section 3 and `PRD.md` 4B: integrations are "called through `exec`". `ADR-0008` section 2: commands get no credential | A tool that needs a credential would have to expose it to commands a model wrote | ADR-0012 |
| 2 | `ADR-0008` sections 1 and 7: one turn per process, a pipe. `PRD.md` 4C: "Closing a view never ends the work". `INTERFACE.md` rule 9 | Nothing says what happens when the pipe breaks. Today a lost window ends the run | ADR-0011 |
| 3 | `PRD.md` section 6 rejects "resident between-turn agent processes"; `PRD.md` 4C leans to a process as long as its assignment | Both are meant, and the words collide | Wording, below |
| 4 | `I-9` and `ADR-0008` section 3: any network access makes a command external, and one unknown outcome blocks all others. `PRD.md` 4C: uncertainty stays with the affected operation | Already the owner's direction, never decided | ADR-0012 |
| 5 | `PRD.md` 4C: requests of a swarm reserve before they are sent. `ADR-0008` section 5 has no rule for that | The only estimate at hand looks back, and a new worker has no earlier cost | ADR-0013 |
| 6 | `src/config.rs`: a run ends after 30 minutes at the latest. `PRD.md` section 1: "The agent you can leave alone" | The ceiling is in no document | Open |
| 7 | `INTERFACE.md` rule 8: "exit codes that mean something" | Every failure is 1. Not among the known gaps in `HANDOFF.md` | Open |
| 8 | `ARCHITECTURE.md` section 2 plans one HTTP agent per turn. `RESEARCH.md` 3.3 found "No case for a change" | The plan outlived its reason | Remove the plan |
| 9 | `PRD.md` 4B and section 1, `RESEARCH.md` section 6: Hermes as a system in use, with adapters around it | It was retired here on 2026-12-21 | Remove; mark section 6 as of its date |
| 10 | `BENCHMARK.md`: Experiment B compares with Hermes, which is retired here | The tool he would leave is omp. `ADR-0004`'s control stays | One more arm, below |
| 11 | `ARCHITECTURE.md` section 3, table of borrowed patterns | Says itself that parts "are no longer planned" | Move to `RESEARCH.md` |
| 12 | `skein-node` in five documents | Nothing needs it. `ADR-0008` deferred it, `ssh` to an account with few rights replaces it | Remove outside the ADRs |
| 13 | `PRD.md` header names `ADR-0001` to `0008` | There are ten | Say "all accepted ADRs" |
| 14 | `HANDOFF.md`: "concise" by `AGENTS.md`; 171 lines, most of them history of Phases 0 to 2A | The present state is hard to find | Keep the opening with its status, results and stop gates, section 3 (items 5 to 10) and section 4. Sections 1 and 2 are in Git, `bench/` and `reviews/` |

---

## 2. Five decision records, as drafts

### ADR-0011: An assignment outlives its window

- Status: **proposed**. Supersedes in part: `ADR-0008`, the sentence "The engine runs one turn and exits". Its section 7 stays: clients speak to Skein through a pipe, with ids that take effect once. Decision 1.

**Context.** Work belongs to the window it was started in. Remote connections usually end by breaking off, long turns hold much of the working time, and a second message is refused while the first is being answered. `ADR-0008` does not say what happens when the pipe breaks.

**Decision**

1. An **assignment** is one thread and at most one process working on it. The process holds the thread's writer lock, works as long as something can be done, and ends. Waiting for a provider, a command or a worker is work. Waiting for a person is not.
2. Started from a terminal, it has a session of its own, and the command in the window follows it. Losing the window ends only the following. An interrupt from the keyboard asks the work to stop. Started without a terminal, command and work are one process, unless `--detach` is given. Whoever joins work that already runs only follows it, with or without a terminal. **The application always starts with `--detach` and follows,** because it speaks to `skein` through a pipe and would otherwise be its parent. The test closes the application itself, not only a shell.
3. It is spoken to through the folder `inbox` in the thread. A message is a finished file under its own id, naming the thread it is for and whether it wants to be heard before the next request or when the work is done. The process records it, then removes the file. An id already in the journal has no second effect. A file for another thread, as after a fork, is refused. **No view, of a command or a tool, can write into the folders of threads, anchors or settings,** whatever folder a role names. Otherwise a command could speak as the owner.
4. **A message is delivered when it is in the journal, and not before.** Its sender stays until then. He watches the journal and the life of the process. If the process ends first, he tries to become it, unless the journal says that the work was stopped on purpose after he sent it. He asks this again once he holds the lock. Then he says so and leaves the message unheard. Stopped work goes on only with a new message or command. **He never takes over a worker:** its lead does, or, when the lead is gone, it is closed (ADR-0013, rule 5). To go on with it alone, the owner forks it, with a budget of its own.
5. Before it ends, the process looks into the inbox, releases the lock, looks again, and takes the lock again if something is there and nobody else has it. This does not apply after a stop, and it too asks for one under the lock. A sender who cannot stay gets no promise about *when*: his message is kept, and is heard at the latest by the next start.
6. Whether a process works on a thread is asked without taking a lock and without creating a file (`I-11`). No such file means no process.
7. Following means reading from a journal position and being woken by the system when the file grows or the process ends. Text still being written lives in one file that is overwritten and never replayed as fact. The front end reads no thread files itself. It runs `skein`.
8. **A question** has an id and returns to the model at once. An answer names the question and counts once. An answer to a question that was answered, withdrawn or overtaken is refused. An answer is not a permission (ADR-0012). If nothing else can be done, the process ends with exit code 3, and the question stays open in the journal.
9. **Waiting out a refusal.** If a provider refuses because it is busy (status 429 or 529, with nothing in the reply), a role may allow Skein to wait and send again, a stated number of times. Each time is a new effect. A spending limit, a lost connection or a reply that broke off is never sent again by itself. This replaces the ban in `ADR-0009` section 4 for this one case, and is the "explicit authorization" of `I-5`.
10. **Stopping** ends the command that runs and the workers, records what is unknown and that the stop was meant, and ends the process. A crash leaves no such record. That is how the two are told apart.

**Alternatives.** *A supervisor for all assignments:* a service to look after; Claude Code and Codex document repeated turns and interrupted work around restarts. *tmux:* ruled out by the owner. *`launchd` jobs:* one system only. *A socket held by the process:* nobody answers when it is not running. *One turn per process, with the window as its parent:* ends with the window.

**Consequences.** Easier: phone, second window and scripts use one way in. Harder: the moment of ending, tested by killing it at each step. The key is held for the length of an assignment instead of one turn. A restart of the computer ends the process; the journal goes on from there when asked.

**Evidence.** `probe_detach.py`, and `probe_inbox.py`, where the first version of rule 4 lost 12 of 900 messages and this one none, and where stopped work stayed stopped. Mechanism only, macOS only.

**To be shown before acceptance.** How a stop reaches a request under way (today a second Ctrl-C ends the process and leaves the outcome unknown). Logout, sleep, Linux. The anchor (`ADR-0010`) with a process that lives longer.

**Revisit if** a message is lost or heard twice in use, or if anything has to be looked after.

### ADR-0012: Declared tools; the shell stays offline; a permission is a record

- Status: **proposed**. Supersedes in part: the way `ADR-0005` and `ARCHITECTURE.md` call integrations. In `ADR-0008`: section 1, that every command runs without any key (a declared tool may read its own); section 2, the list of tools and that every view denies every credential; section 3, where the owner has declared more; section 6, `skein hand`, which waits until `ssh` as a tool has failed. **No tool or command ever gets the key of a model provider.** `ADR-0003` on leases stays; its decision 3, no automatic retry after a crash, gets one exception, rule 6. Decisions 2 and 4.

**Context.** Command text cannot tell whether something may be repeated or what it discloses (`I-13`). A tool with a credential cannot be called from `exec` without exposing it. The roadmap of `ADR-0008` plans network for the shell.

**Decision**

1. A **declared tool** is a file the owner writes, for a program that does one thing. It names what the model is told, the program, the values it takes and their kinds, its view, its credential file, its effect (`read` or `external`), what it affects, whether a lost call may be made again, and its limits.
2. Skein starts the program itself, without a shell. Each value stays one argument and is checked against its kind. A value that begins with a hyphen is refused, without exception. A tool that needs such values takes them on standard input. Program, file and credential cannot be written from any view.
3. Neither the model nor `exec` can read the credential. Output that contains it is withheld. Output is bounded, and what is cut is counted, as for `exec`.
4. A tool runs in its own view, and none runs without one. If the system cannot confine it as the file says, it does not run (`I-4`). Even the widest view denies the folders of threads, anchors and settings, the files of tools, and the keys of model providers. A tool is still trusted code: with a wide view it could ask another program on this computer, over `ssh` for instance, to do what it may not. Skein names wide tools whenever it says what a role can reach. A tool must take no free arguments for a more powerful program: for `ssh`, a small program with a fixed host and account.
5. A role names its tools. Roles shipped with Skein give `exec` no network. An owner may; then `ADR-0008` applies unchanged.
6. **Unknown outcomes.** `read`: nothing is blocked. With `again: safe`, which only a `read` tool can have, Skein may repeat it, at most as often as the role allows, each time as a new effect. Without it, neither Skein nor the model repeats the same call until the owner says so. That is also a new effect. A program that can reach any address must not be declared safe. `external`: all other external effects wait for the owner, as today, except those whose files name something else that they affect.
7. **A permission** is a record with an id and four parts: what (a wider view, or a tool), how much or how often, until when, and what is not included. Without another word it ends with the assignment. It is listed with its assignment and can be withdrawn. It holds only in the thread it was given in: **a fork takes no permission along.** Giving and withdrawing move the anchor, so an older copy cannot bring it back, as far as `ADR-0010` reaches: not under another registry, and not if the anchor was deleted. Words may draft it. Only a choice of the whole, displayed text grants it, and the record names the hash of that text.
8. **Skein is not a declared tool.** A helper is a child in the sense of `I-14`, started by the core with the reach and routes that both allow and with what is left of the lead's limits.

**Alternatives.** *Network in the view of the shell, as planned:* every command becomes external, and nobody can say which may be repeated. *An allow-list of hosts:* macOS refuses such rules; a filtering proxy would be another service. *An MCP client in the core:* a protocol and running servers for what a file and a program do. *Plugins:* `ADR-0005`.

**Consequences.** Easier: web search, mail, Git remotes and another computer have one form. Harder: somebody writes the program and the file, and a wrong `read`, `safe` or `affects` is believed. A tool can carry data out in what the model passes to it. That is shown, not prevented. A credential can leave in another form than the one Skein looks for.

**Evidence.** [evidence](evidence.md), sections 2, 5 and 8. **Nothing tried.** Before acceptance: one real tool of each kind, and an attempt to misuse each.

**Revisit if** more than a few tasks need the network from the shell, or if the files need more than a page of explanation.

### ADR-0013: Workers get allowances by estimate; the local cap goes

- Status: **proposed.** Needed in Delegate: rules 1 to 5 already for a single helper. Rule 7 belongs to the end of Open and stands by itself. Supersedes in part: `ADR-0008` section 5 (strict caps kept until the end of M3) and `ADR-0006` decision 4. Its placeholder for unknown costs and its consent rule stay. Decisions 3 and 6.

**Decision** (rules 1 to 5 for metered routes only)

1. One sum belongs to the assignment, and it counts each thing once: known costs of the lead; for each of its requests without a known cost, what was set aside, or the placeholder of `ADR-0008` if nothing was; for each **open** worker its whole **allowance**, whatever it has used so far; for each **closed** worker its known costs and what it still holds. Known costs are settled ones, and computed ones on routes that report none (ADR-0014); the two are listed apart. An allowance is written into the lead's journal before the worker starts. The lead closes a worker by a record with these two amounts. **A new allowance is given only if it fits into what is left of the budget.** If the lead learns that a worker has exceeded its allowance, it writes the excess into its journal before it gives out or spends anything more; the record of closing replaces it. When nothing is left, the lead sends no request and starts no worker. Workers go on within the allowances they already have.
2. Before a request, lead and workers alike set aside, a worker against its allowance: new input at the full price, input already sent at the cached price, and the output limit. If the route asks for no cache, or the time of the cache has run out, all input counts as new; if writing to the cache costs more, that price counts. The amount is in the record of the request, before it is sent. Prices are in the route file, with a date, written by the owner. Without prices or an output limit, a route can have no shared budget; Skein says so and refuses.
3. A request that does not fit is not sent. A cost that turns out higher is recorded as it is, also when it exceeds the allowance.
4. What is set aside stays set aside while the outcome **or the cost** is unknown.
5. Workers end when their lead does. After a crash of the lead, the new one spends nothing until every old worker has let go of its lock and has been closed from its own journal, so an excess the old lead never saw is counted too. If a worker's journal is missing, damaged or behind its anchor, the owner is asked (`I-19`). He may have the worker closed as **unrecoverable**: no cost is invented, its whole allowance and any excess on record stay counted as open, Skein says that the true cost may be higher, and the work goes on with what is left. A worker that is not closed cannot be deleted.
6. On subscription routes, workers share requests and time, never money, and no output limit is sent (`ADR-0009`).
7. The strict cap on loopback and its ledger are removed, after the tests that lean on them have moved to the journal. A small script outside the core keeps old ledgers readable (`I-15`).

None of this is a cap, and none of it is recorded as a cost. The provider's own limit remains the only wall.

**Alternatives.** *Looking back at earlier costs:* nothing to look at for a new worker. *The whole prompt at the full price:* safer, and holds 18 dollars for each dollar spent. *A file shared by all workers:* works without a lead, and nobody then answers for the sum.

**Evidence.** `replay_holds.py`, a comparison on past requests: too little in 0.55% of 3,453, and in 0.52% of 1,729 with prices learned from earlier requests to the same model. In the 9 misses of the second test the provider reported less than half of the expected tokens as cached. Such misses can come together. **Not shown:** estimating the size before sending, many workers at once, a provider's real bill.

### ADR-0014: Claude over Anthropic's own API

- Status: **proposed, as an optional route** (owner, 2026-12-23). No step waits for it, and nothing is sent to Anthropic until he has set an allowance (decision 8). The plan through which he works today stays the main route. If it is built, it is worth more to him than the target of 10,000 lines (2026-12-23). Supersedes in part: `ADR-0009`, where it speaks of two formats, and `ADR-0005`, below.

**Decision**

1. **A third request format,** `messages`, named by the route. Same journal, same loop, same tools. No library.
2. **Sign-in** is a Console key in a private file, as for other metered routes. Skein says that it is Skein. It never uses the sign-in of a Claude plan unless Anthropic allows that for tools like it, in writing.
3. **A reply goes back exactly as it came,** thinking included, to any Claude model at the same address. Everybody else, including another address with the same format, gets its text and tool calls, never its thinking. Claude gets the same from others; call ids it would refuse are replaced, always in the same way.
4. **A thread keeps the prompt and the tool descriptions it began with,** on every route. A changed role applies to new threads. In a running thread the change arrives as a message, at the end. What a command can really reach changes at once, whatever the description says. **A message cannot take back what was said.** If a role now reaches less, or its prompt has lost something, Skein asks whether to go on with the old words or in a fresh thread; without a terminal it stops with exit code 3. If a prompt has changed nevertheless, the thinking from before the change is left out, and Skein says so.
5. **Cost.** Anthropic reports tokens and no amount. The route holds a price list with a date, and Skein records a cost as **computed**, with that date. It is a state of its own beside settled, unknown and not metered. It is never added to settled costs in a record or on the screen. For the stop line (`I-7`) and for a shared budget (ADR-0013) it counts as what it is, a known estimate; it replaces what was set aside for its request. If it is missing, the rule for unknown costs applies, and the placeholder in `ADR-0008` section 5 becomes the largest **known** cost of the thread, settled or computed, instead of the largest settled one. Without any known cost it still asks. This replaces the two places in `ADR-0009` that admit only providers that report a cost and keep every estimate out of a receipt. For a plan nothing changes. If a tier, a speed or a region is reported that the list does not cover, the cost is unknown.
6. **Fixed terms:** the standard tier; an output limit greater than zero; streaming. The cache is asked for by the route (`"cache": "5m"` or `"1h"`) and is otherwise off, as `PRD.md` section 5 demands; without it, every request pays for the whole conversation as new, so the route in the README would have it, once the test before acceptance has shown that it saves money. No betas, no fallback to another model, no tools that run at Anthropic.
7. **Endings.** Only a finished answer or tool calls count. A refusal, a full window or a limit is an error that says what it was, with its cost.
8. **Size.** This is not cut to stay below 10,000 lines. `ADR-0005`'s limit stays a warning that something must be decided. If the lines do not suffice, many workers wait, or the owner raises the number.

**Alternatives.** *Claude through OpenRouter:* no new format, but another company reads along and earns, effort and cache need new fields there too, and thinking does not come back. A fallback, not a replacement. *Claude Code, started as a program:* allowed with a plan, and then its loop, permissions and record take the place of Skein's. Possible later as a declared tool. *Anthropic's own library for Rust:* it is asynchronous and Skein is not. 276 lines do not call for it.

**Consequences.** Easier: his main model. Harder: a price list that ages, and a third format to follow; Anthropic changed its version two months ago. Opus 5.6 requires that conversations are kept for 30 days, unless an organization has arranged otherwise. A role with private folders allows that by naming the route.

**Evidence.** [evidence](evidence.md), section 10. **Nothing was sent to Anthropic.**

**To be shown before acceptance,** with the owner's authorization for about ten requests, none of which has been made: a tool loop; thinking accepted after a restart, after a fork, and after another provider's turn; an edited prompt; a cache that is read; the computed cost against the Console.

### ADR-0015: Choosing models

- Status: **proposed**. Decisions 4 and 8. Supersedes in part: `ADR-0009` section 4, the sentence that a role or a model can never change the route: an existing thread, never; a new worker, from a list the owner wrote.

**Four things, kept apart**

| | Says | Lives in | Changed by |
|---|---|---|---|
| **Route** | Which model, where, by whose key, who pays, which terms, and **which efforts and tiers are allowed** | One file | The owner, in the file |
| **Role** | What the work is: prompt, reach, limits, checks. Which routes may answer, and **which may be given to its workers** | One file | The owner, in the file |
| **Choice** | One route and one effort and tier from its lists | The thread's journal | The owner, with a command or the picker |
| **Report** | What a provider says it did | The receipt | Nobody |

**Decision**

1. **`name:words`.** `opus:low`, `helium:high,flex`, or `:low` for the present route. The words come from the route's own lists, the first of each is the default. The present field `reasoning_effort` is read as a list of one. The same form is used in role files, commands, the picker and by a lead. No file is needed for another effort or tier. What omp calls a model role is a route, or an entry such as `helium:low` in a role.
2. **A choice stays with its thread** until it is changed. The journal keeps what was in force, not only the name: address, model, provider, tier, effort, payer and data policy. Reordering a list in a file changes no running thread. `:low` changes the effort and leaves the tier. A choice is never written into a file. A fork begins with the choice of its origin and says so.
3. **Consent belongs to a recipient, not to the name of a route.** A recipient is the address, the provider, the payer and the data policy. Before a thread is sent to a recipient it has not been sent to, Skein says who that is, about how many tokens are sent as new, and who pays. In a terminal it asks once. Without one, a running thread never goes to a new recipient by itself: Skein stops with exit code 3 and prints a short code for the recipient, and the same command with `--recipient CODE` is the consent. The name of a route is not, because a script repeats it after the file has changed. A thread without any history needs none: role and route, as they are, are the owner's word. A fork has history, and the recipients of its origin are its own. So an edited route file cannot redirect a conversation unnoticed. A remembered route that the role no longer allows is refused.
4. **The right to give work to a model is a right of its own.** `"delegates": {"research": ["flash", "helium:low"]}` in a lead's role names its kinds of workers and their routes, the best first. A worker's route must be in this list and in the worker's own role. It need not be one the lead may use. The lead chooses an entry exactly as written.
5. **What that discloses.** Three flows, each with its own consent:

   | From | To | Consent |
   |---|---|---|
   | What the lead writes into the assignment | The worker's provider | The entry in `delegates` |
   | What the worker's role says, and what it can read, never more than its lead can | The worker's provider | The route in the worker's own role, as for any role |
   | The answer the worker hands back, and nothing else of its thread | The lead's provider, and any other its thread moves to | The entry in `delegates` |

   An answer can repeat anything the worker was told, its role and the owner's own words to it included. Skein cannot prevent that, says so there, and it is the reason not to list a worker role whose prompt must not leave its provider. Workers have no workers.
6. **The owner can overrule a lead** within both lists: before the start with `--delegate research=opus:low`, afterwards on the worker's own thread, as on any other. Here he may use any word the route allows, and rule 3 applies. Beyond the lists he edits the role. That is meant to be a separate step.
7. **`skein model`** without a name, and `/model`, show what is allowed, what is in force, where each value comes from (route, role, thread, command), and the four words for the last reply: requested, transmitted, reported, verified. A match with a report is called "as reported", never "verified".
8. **Parameters of one provider** go into `parameters`, and only names from a list in Skein are accepted, per format. A name enters the list, with the kind of its value, if it cannot decide where a request goes, who keeps it, what may run, or who pays. This holds on every route, also on this computer: a program here may pass a request on. A free field with a list of forbidden names was rejected: providers add names, and the list would not know them.
9. **At OpenRouter** a tier is sent as part of the provider's name, and `require_parameters` goes with every effort or parameter, so that none is dropped in silence. If another tier is reported, the run stops there, with exit code 3: the text is shown and marked, none of its tool calls is run, and it is not sent on. The owner may accept the reply, which is recorded, or leave it out. Model and provider are the right ones, so throwing away paid work is his choice. Model or provider other than asked for: refused, as today. No report is shown as "not reported".

**Evidence.** Rules 1, 4, 6 and 8, and parts of 2 and 9, were built in the same throwaway version, with tests; of rule 8 only the names, not the kinds of values. It remembers the route with its words but not yet the recipient, and discards a reply from another tier. **Rule 3, the most important one here, and rules 5 and 7 are design only.**

**Revisit if** he copies a route file to change one word.

---

## 3. `INVARIANTS.md`

**I-5, new text** (stricter than today; decision 4)

> **I-5 Pinned routing:** Every request uses its explicitly pinned model and provider with fallbacks disabled, and the service tier, reasoning effort and data policy the route names. A tier or effort the provider is known not to support is refused before sending. A data policy is refused before sending unless the provider's support for it is established. A mismatch is refused, never rerouted; retries require explicit authorization. What was requested, transmitted, reported and verified are kept apart. A term the provider did not report is never shown as met, and a report by the provider about itself is never shown as verification.

**I-6, first sentence** (with ADR-0014)

> **I-6 Honest billing:** Recorded cost is provider-settled, computed from reported tokens and a dated price list, verified zero with a reason, not metered (subscription routes only), or unknown. The states are never merged or passed off for one another.

**I-14, addition** (with ADR-0015): after the first sentence: "A route for a child is allowed if the owner's own words in the lead's role list it for such a child; the lead need not be allowed to use it itself."

**I-7:** with ADR-0014, "settled cost plus a placeholder for each unknown cost" becomes "settled cost, plus computed cost, plus a placeholder for each unknown cost". With ADR-0013, delete the first sentence, on strict caps. Before "Unresolved reservations remain held", add: "Several workers under one budget set aside an estimate before each request on a metered route. It is called an estimate wherever it appears."

**I-9, new text** (with ADR-0012)

> **I-9 External effects:** Persist intent before dispatch and receipt afterward. A missing receipt means the outcome is unknown; it is reported as unknown and never automatically retried, with one exception: a call of a named tool that only reads and that the owner has declared safe to repeat, within the limits of the role. The operator may order the same action again. Either way it is a new effect. An external effect with an unknown outcome blocks other external effects until the operator answers, except those the owner has declared to affect something else. Any held reservation stays held, and authority is rechecked on resume.

**I-20, new, under AUTHORITY** (decision 4)

> **I-20 Whose words:** Every text given to a model is recorded with its origin: the owner, a role, a lead, a worker, a reviewer, a tool, a file, piped input or Skein. Nothing is recorded or shown as the owner's that he did not say. Words of a model, a tool or a document never grant anything.

*Why an invariant:* it is cheap, a test can catch its breach, and three things rest on it: steering, delegation and advice. Another tool recorded 18,922 characters of its own as the owner's.

**Not proposed as invariants:** surviving the window (a requirement, with an ADR), exit codes (an interface rule), one writer for each folder (a technique).

---

## 4. `ARCHITECTURE.md`

- **Section 1.** "One engine process runs one turn and exits." becomes: "One process works on one assignment and ends when nothing is left to do." In the drawing, "events out, control in" becomes "follow the journal, leave messages in the inbox".
- **Add to the list:** "**Declared tool:** a program the owner names, with its own view and credential, whose effect he has declared."
- **Section 2.** Replace these rows:

  | Area | Target |
  |---|---|
  | Journal | Time, origin and links in every record, in Open, with names. Add `mark` and `resolve` in Change |
  | Loop | A question or a worker that is not finished holds up only what depends on it |
  | Route | Three formats: Chat, Responses, Messages. Tier, effort and data policy as named; choices from the route's own lists. *(The row on one HTTP agent per turn goes.)* |
  | Tools | `edit`, `exec` and declared tools. *(The separate `read` goes.)* |
  | Spending | Receipts only, with a computed cost where the provider reports none. *(The ledger goes.)* |
  | Front end | The application, grown from the prototype: a program of its own, with its own limit of lines, started by `skein` without a word. A client that knows only what the shell can know. The same words after a slash and in the shell |
  | Remote hosts | `ssh` to an account with few rights, as a declared tool |

- **Recovery table.** Two more rows: "`read` tool: the model is told; repeated by itself only if declared safe, otherwise when the operator says so" and "`external` tool: the operator is asked; other external effects wait, unless declared to affect something else".
- **Section 3.** "Integrations stay outside the core (`ADR-0005`). They are called as declared tools (`ADR-0012`)." Delete the line on `skein-node`. Move the table of borrowed patterns to `RESEARCH.md`.
- **Section 5, roadmap:**

  The table of milestones after M1 is replaced by the five steps in section 7 of the report: **Open, Steer, Change, Delegate, Further.** Names instead of numbers, because M2 and M3 mean something else in older documents. For each: what he can do, on the screen and in the shell; when it is done by use. To "done" belong, besides:

  | Step | Also required |
  |---|---|
  | **Open** | Every ending has its exit code and a test. A thread says when, who and whence. A model chosen midway still answers the next question, and nothing goes to a new recipient unannounced. Refusals 1 to 3 and 5 to 9 of `INTERFACE.md` have a test each; for 9, the application is closed and its connection cut while an answer is written. Before old parts leave: a request without storage leaves nothing behind (`I-1`), and the six zero-tolerance suites pass without the ledger |
  | **Steer** | No message lost when the process is killed at any step; stopped work stays stopped. The gate has run on macOS and Linux (FreeBSD is parked, 2026-12-23); confinement there still refuses |
  | **Change** | A value never reaches a tool as an option; a withdrawn permission does not return with an old copy or a fork; no view can write into a thread's folder; two views that overlap are noticed; a fresh thread shows which standing instructions it took along |
  | **Delegate** | The work ends within its budget, apart from errors of estimate, which are shown. The sum is right after the lead was killed. Refusal 4 has its test: two workers who share only their second source count as one |
  | **Further** | Energy first, after Change, before shorter contexts are judged. Then stubs, `ssh` to other computers, confinement elsewhere, as now |

---

## 5. `PRD.md`

- **Header:** "Reconciled with `INVARIANTS.md` and all accepted ADRs."
- **Section 1:** delete "Fastmail `@comms`" as an isolated integration; put "personal mail and calendar, if wanted: declared tools, reading apart from sending" in its place. Keep the ban on chat bridges.
- **Section 4A, Agent loop:** delete "no milestone includes them yet". **Context:** "A role names the files that go into every request. They are recorded as sent." **Limits:** drop "strict caps on loopback".
- **Section 4A, new line:** "**As a command:** answer or events on standard output, everything else on standard error; piped text is used or refused aloud; exit codes 0, 1, 2, 3, 4 and 130."
- **Section 4A, Front end:** "`skein chat`, … Its design starts from the drawings" becomes: "The application. `skein` without a word opens it. It grew from the prototype on `proto/tui`, and has its own limit of lines. What can be done in it can be done in the shell with the same word, from the same step on."
- **Section 4B:** "MCP and domain tools: declared tools (`ADR-0012`)." Delete the adapters for Hermes and the static DAG runner. A shell script that calls `skein ask` does what the runner was for.
- **Section 4C, table "Where these meet existing decisions":** delete the rows that are then decided: work outlives its view, uncertainty, hard stops, tier and effort, authorization in advance. Keep the others.
- **Section 6:** "resident between-turn agent processes" becomes "processes with nothing to do". Delete `skein-node` from the deferred list.
- **Section 7:** after "approval fatigue", add "(measured: how often the owner was asked, how long work waited, and how rarely he said no)".

## 6. `INTERFACE.md`

- **Rule 8,** add: "The same word means the same after a slash and in the shell, and both arrive together."
- **"Using this page":** "The prototype does not keep all of these yet" becomes: which step gives each refusal its test (`ARCHITECTURE.md` section 5).
- **Rule 3,** add: "Nor a guess about what a provider did."
- **Rule 8,** add: "The exit codes are 0 answered, 1 failed, 2 not started, 3 needs you, 4 a limit was reached, 130 stopped by you."
- **"It costs something"**: "no summary written on his return" becomes "no summary by a further model call on his return. What was said, done and left open on the way is shown from the record."
- **New sentence in "Using this page":** "Words may draft a permission. Only choosing the whole displayed text grants it."

## 7. Others

- **`BENCHMARK.md`:** Experiment B gets one more arm: the tool its owner would otherwise use, at the time omp, on tasks he really had. The Hermes arms and the control of `ADR-0004` stay. Suite 1: strict-cap reservation goes with ADR-0013, and the allowance comes with Delegate.
- **`HANDOFF.md`:** add to the known gaps until they are closed: piped text ignored; a closed pipe panics; one exit code for all failures; a lost window ends the run; ceilings of 1,800 s, 200 requests and 600 s; `skein fork` copies receipts without a link; a metered route cannot forbid data collection or set an effort; a model chosen with `--route` is forgotten at the next question; a reported tier is ignored; an edited role changes the prompt of running threads. Then shorten it as in section 1, row 14.
- **`RESEARCH.md`:** one entry, **L-27**, with the replay of the budget rules, the detach probe, the inbox probe with its failed first version, the approval measurement and the finding that macOS cannot allow single hosts. Receive the table of borrowed patterns. Note at section 6: "As of 2026-12-20. Hermes was retired on Honk on 2026-12-21."
- **`README.md`:** when Open is done, it begins with `skein`, and then shows the same in the shell: `git diff | skein ask "…"` and the exit codes. `skein run` goes.
- **`AGENTS.md`:** precedence line "`I-1`–`I-19`" becomes "all invariants".

## 8. What deliberately stays as it is

`I-1` to `I-4`, `I-8`, `I-10` to `I-13`, `I-15` to `I-19`; `ADR-0001`, `0003` (but for one exception in decision 3), `0004`, `0007`, `0010`, and `0009` for the plan; five dependencies; no automatic memory; no service; Energy before M4 is judged; the desk exercise as a matter of its own.
