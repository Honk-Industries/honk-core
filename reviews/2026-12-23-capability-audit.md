# What Skein needs to do: a capability audit

**Date:** 2026-12-23. **Status:** research and proposals. On 2026-12-23 the owner approved decisions 1, 4 and 9 (section 10); they are applied through `ADR-0016`. On 2026-12-24 he allowed the counts marked † to be published (decision 7). Everything else here is still a proposal.
**Judged against:** `main` at `d9f36e4`, the prototype at `d6e00f5`, the owner's archives and present tools.

| Part | For |
|---|---|
| This page | What follows, in order of weight, and nine decisions, four of them for now |
| [`evidence.md`](2026-12-23-capability-audit/evidence.md) | What was read, counted and tried |
| [`capabilities.json`](2026-12-23-capability-audit/capabilities.json) | 95 capabilities: use, state, place, milestone, needs, costs. `check.py` tests it |
| [`proposed-changes.md`](2026-12-23-capability-audit/proposed-changes.md) | The exact changes to the authoritative documents, and what they replace |

† marks a count of the owner's private use (section 10, decision 7). *Judgment* and *unknown* are named as such.

---

## In short

> **Corrected in direction on 2026-12-23,** after the owner's objection. The first roadmap of this audit was a list of runtime parts with the interface at its end. Section 7 is new and replaces it: five steps, each a version of the whole application. The findings below stand. Their order does not come from their weight in the runtime but from what he can do with them.

**How does Skein become much more capable without becoming much more complicated?** By refusing new kinds of things. Journal, view, route and role carry almost everything he needs. This audit found one kind missing, the **declared tool**, and one promise that the design cannot keep yet: **work that outlives its window.**

1. **The architecture is right at its core.** One process per turn stays cheap at the size of his real conversations: 42 ms to the first request with 3.7 MB of history. The journal already allows what the loop does not do yet.
2. **An agent you can leave alone may run for 30 minutes today,** and dies with its window. A third to a half of his working time lies in turns longer than that †. His remote connections end by breaking off 9 times out of 10 †.
3. **The journal leaves out facts that can never be added later:** when each thing happened, who said it, and where a copied thread came from. Four such threads exist already. This is cheap now and impossible afterwards.
4. **Asking about commands has been tried and has failed.** 857 questions in two and a half days, 779 times yes, 3 times no, then everything was switched to "allow" †. One question held the work up for 229 minutes †. Permission by reach is the right answer, and a question must not stop what does not depend on it.
5. **Network access should not belong to the shell.** It belongs to a few named programs. That goes a long way with three open questions at once: which retrievals may be repeated, how a mail program gets its credential, and what replaces plugins.
6. **As a Unix command Skein is not trustworthy yet.** It ignores piped text without a word, crashes when its reader stops, and gives every refusal and every failure of `ask` the same number.
7. **Skein cannot speak to his main model.** Claude wrote 717 of 3,481 replies in omp †, over an interface Skein does not know. **He has since made it an optional route (2026-12-23): wanted, and no condition for any step.** A throwaway build took 417 lines and no new library. The first version of this audit had missed this altogether (section 3, I).
8. **A model chosen in the middle of a conversation is forgotten at the next question,** and the whole conversation goes back to the first provider without a word.
9. **Ordered by use, it fits.** After the first step the core is smaller than today, about 6,900 lines, because about 2,200 old ones go. With helpers and swarms it stays just below 10,000. The application is counted by itself.

---

## 1. A test for every capability

A new wish is met by the first of these that fits:

1. **A program that exists.** `caffeinate -i skein ask …` keeps the Mac awake. `launchd` starts things on time. `rg` searches.
2. **A role:** a file with a prompt, a reach, routes and limits. A reviewer is a role.
3. **A declared tool:** a file that names a program, what it may reach, and whether it changes anything (section 3, C).
4. **A new record or effect in the core.** Only if the first three cannot do it, and only with what it removes.

If none fits, Skein does not do it. Of the 95 capabilities, 89 are not built. 38 of these need no new code in the core, and 10 of the 38 should not be built at all. What the owner learns are **words that mean the same in the shell and after a slash** (section 7), a few with each step.

**The most useful simplification is one sentence that always works.** `skein ask --thread x "…"` starts a thread, goes on with it, or, if it is already running, is heard by it. Today the last case is an error.

---

## 2. What does hold

Said first, because the rest is about gaps.

- **Journal, view, route, role.** Everything below can be said in these words.
- **Intent before action, unknown stays unknown, nothing repeated by itself.** Unknown outcomes are rare in his record (11 in 222,805 messages †) and expensive for others: Claude Code and Codex document repeated turns and lost work after restarts.
- **The process ends.** Hermes' gateway held about 1.25 GiB, Tern's session process 2.0 GB when I looked.
- **Cost as settled, unknown or not metered.** His archives do not hold one settled cost.
- **Permission by reach instead of by command,** and no automatic memory. Both are confirmed by what he did, not only by what he said.
- **Integrations outside the core.** Right, but the way in is missing.

---

## 3. What the architecture cannot carry yet

| | Gap | Needed by | Regret if late |
|---|---|---|---|
| **A** | Facts missing from the journal | everything | **Cannot be repaired** |
| **B** | Work belongs to a window; nothing can be said to it | Open, Steer | High: decides the protocol |
| **C** | No safe way for a tool with a network or a credential | Change | High: decides what Change builds |
| **D** | A question stops everything | Steer | Medium |
| **E** | No budget for several workers | Delegate | Medium |
| **F** | Hidden ceilings | now | Low, and in the way |
| **G** | A route cannot state all its terms | now | Medium: privacy |
| **H** | Nothing finds or keeps knowledge | Open, Change | Low |
| **I** | His main model is out of reach, and choosing models is half built | Open | High: a thread must keep its prompt |

### A. Write down what cannot be found out later

Rule: **a fact that vanishes is recorded now; a feature that can be added is built later.** Pictures, for instance, can wait. These cannot (`decide_early` in the inventory lists them, with three more that decide a shape):

| Fact | Why |
|---|---|
| Time of every record | "Nothing heard since 13:38", "what happened overnight", how long he was needed. The prototype needs them; for real threads it can only add up durations, without the pauses |
| Who said it: the owner, a role file, a lead, a worker, a program | Below, invariant I-20 |
| Where a thread came from | `skein fork` copies the receipts without a link. A sum over threads would count the same money twice |
| Version of Skein, name of the route | To read an old thread rightly |
| Processor time and memory of each command | The system gives them out once, when the command ends. Energy per task will need them |

Older threads stay readable: the fields are optional. About 130 lines. What a provider reported about tier and effort is not in this list, because the raw reply is kept and can be read again.

### B. An assignment outlives its window

**Proposal:** one process per assignment, as long as there is something to do and no longer. No service, no port, no socket.

```mermaid
flowchart LR
  W["window: the application, ask, watch, ssh"] -->|"a finished file"| I["thread: inbox/"]
  I -->|"before the next request, or when done"| P["the assignment's process, holds the lock"]
  P --> J["thread: journal"]
  J -->|"follow from record N"| W
```

- From a terminal, the work runs in a session of its own, and the command in the window only follows it. If the window goes, the following ends and the work does not. Ctrl-C still asks the work to stop. **Started without a terminal, command and work are one process and end together,** as scripts expect; `--detach` says otherwise, for instance over a plain `ssh`. Joining work that already runs is always only following.
- **Speaking to it** means putting a finished file into the thread's `inbox`. It is taken before the next request, or when the work is done if he said "afterwards". Its id makes a second delivery harmless. The sender stays until his message is on record. If the process dies first, he takes over. No command or tool can write there, or it could speak as him. For him it is always the same command: `skein ask --thread x "…"` leaves the message, follows, and ends with the work.
- **The lock says whether it is alive.** The system releases it when the process dies, and can say who holds it without anybody taking it or writing anything. Nothing sends a heartbeat.
- **Following** means reading the journal and being woken when it grows. The front end still reads no files itself: it runs `skein watch --json`.

I tried the mechanism, not the code. **My first rules lost 12 of 900 messages** when the work ended or died at the wrong moment; the reviewer saw it coming. The corrected rules lost none (evidence, section 7). Work that was stopped on purpose stays stopped, even with a message waiting. **Unknown:** logout, sleep, FreeBSD, Linux, and how `stop` reaches a request that is under way.

Of `ADR-0008` this changes one sentence, "The engine runs one turn and exits". Its pipe stays: a client still speaks to Skein through one. What nobody had decided is what happens when the pipe breaks.

### C. Declared tools

Two accepted decisions collide. `ARCHITECTURE.md` says integrations are "ordinary programs called through `exec`". `ADR-0008` says commands get no key and usually no network. **A mail program called through `exec` would need its token inside the reach of commands written by a model.**

**Proposal:** one small file for each tool.

```json
{
  "says": "Search the web. Returns titles, addresses and short texts.",
  "run": ["/path/to/search", "--words", "{words}"],
  "takes": {"words": "text"},
  "view": {"network": true},
  "credential_file": "/path/to/key",
  "effect": "read",
  "again": "safe"
}
```

- The model fills in named values of a stated kind. No shell is involved, and a value that looks like an option is refused. No view can change the program or its file.
- Only the program can read its credential. If the credential turns up in the output, the output is withheld.
- **`exec` stays offline** in every role Skein ships. In his record 4 to 13% of shell commands name one of the usual network programs †: Git with a remote, `gh`, `ssh`, `curl`, `rsync`, package tools. This counts names: scripts that use the network by themselves are missed, and a few harmless calls are included.
- **The open question of `PRD.md` section 4 gets an answer.** What establishes that a retrieval may be repeated? Not the command text and not the HTTP method, but **the owner's own statement about a named program that does one thing.** This search always goes to one address and changes nothing there. A program that fetches *any* address gets no such statement: the PRD is right that a GET proves nothing.
- **An unknown outcome of an `external` tool blocks all external effects, as today,** unless the files say that the two affect different things. Uncertainty shrinks only where the owner has said how far it reaches.
- One mechanism covers web search, mail, an MCP server behind a small caller, Git pushes and commands on another computer. **It does not cover helpers.** Skein started as a tool would load its own limits and routes and escape those of its lead. A helper has to be an effect of the core (`I-14`).

**What it does not solve.** A web address can carry data out. Skein can say so at the start ("can read X; can send through fetch") and keep private folders and the network in different roles. It cannot promise "only GitHub": macOS refuses such a rule (*observed*). **A tool is trusted code,** and even the widest one cannot reach Skein's own records, settings and model keys. One that takes free arguments for a powerful program hands that power to the model: `ssh` as it is would accept an option that runs something here. It needs a small program around it, with a fixed host and account.

### D. A question is set aside, not waited for

`ask` returns to the model at once: "asked; go on with what does not depend on it". The question has a number of its own. The answer names it, counts once, and arrives later through the same inbox. An answer to a question that no longer stands is refused, not guessed at. If nothing else is left, the process **ends**, with exit code 3, "needs you". So a question that waits all night costs nothing and holds nothing up. This one rule covers the attended case, the unattended case and the pipeline.

**A permission has four parts,** because that is how he gives them: what; how much or how often; until when; what is not included. It is a record, it is listed with its assignment, and by default it ends with the assignment. Giving or withdrawing one also moves the anchor (`ADR-0010`), so that an older copy of the thread cannot bring a withdrawn permission back. A fork takes no permission along.

### E. One budget for many workers

The lead gives each worker an allowance, on record before the worker starts. The worker sets its own requests aside against it, on record in its own journal. An allowance is given only if it fits into what is left. Until a worker is closed, its whole allowance counts as spent. The lead's own requests count too. After a crash, the new lead first closes the old workers from their journals and spends nothing before that. If a journal is missing, the owner is asked, and the allowance stays counted. No broker is needed.

How much to set aside before a request is an open question in the PRD. I replayed 3,453 recorded requests. Rules that look back at earlier costs, as the placeholder of `ADR-0008` does for unknown ones, fail here: **a new worker has no earlier cost, so a swarm would set aside nothing.** Better: what is new in the prompt at full price, the rest at the cached price, plus the output limit. In the replay 0.55% of requests cost more than that, with 4.7 dollars held for each dollar spent. In the test with prices from earlier requests, all 9 misses had less than half of the expected tokens reported as cached, and that can happen to many workers at once. This is a comparison of rules, not a proof: real sizes must be estimated before sending. This needs prices, written by the owner into the route with a date. They decide when to stop and are never recorded as a cost. Plans have no prices: there, workers share requests and time (`ADR-0009`).

### F. Limits that mean what they say

`max_wall_seconds` above 1,800, more than 200 requests and commands above 600 seconds are refused. These ceilings appear in no document an owner would read. Limits are his to set. Time spent waiting for him should not count. The processor-time defect in `exec` (`HANDOFF.md`) belongs to the same repair.

### G. A route states all its terms

He pins the provider, its service tier, the reasoning effort, and for most models that the provider may not collect his data. Skein can pin the first. **The second it can send as well,** because OpenRouter takes a tier as part of the provider's name; no such pin has been tried on a real route, and Skein ignores what the reply says about it. It can send an effort only on the subscription route, where it also always sends `store: false`. **On a metered route it cannot say that the provider may not collect data.** All four belong to the route and are sent as written. Sending a term does not enforce it: where a provider is known not to support it, the route is refused. For the data policy that is not enough: nothing is sent unless support is established. What cannot be checked afterwards is called unchecked.

Afterwards four words are kept apart: **requested, transmitted, reported, verified.** What a provider says about itself is a report. It is verified only if something else supports it, such as the bill. By that measure Skein verifies nothing about a route today, and for effort and privacy it never will. It should say so (table in evidence, section 10).

Before anything is sent, `skein ask --show-request` prints the exact request. He built two tools to see that elsewhere, and found a setting that never left the machine.

### H. Knowledge that stays

What he used was not memory but **finding things again**: he searched his old conversations in 117 of them † and kept a wiki. What was tried and failed was memory that writes itself.

- **His own past:** `skein find`, and `skein open --json` with `rg` for the rest. No index in the core.
- **What should always be known:** files he owns, named by the role, sent as they are and recorded as sent. "Remember this" means that the agent proposes a change to such a file, and he sees it.
- **Evidence in delegated work:** a worker returns answer, position, sources and doubts. What it says it read is marked as said; what its own journal shows it was given can be checked. Agreement is counted by origin. A copied article under two addresses is one origin, and no program sees that for certain, so an unclear origin is shown as unclear.

### I. The models he uses, and choosing between them

**Claude, natively.** A third request format. What makes it more than a translation:

- **Claude's thinking is signed and tied to what came before it.** If the prompt or a tool description changes in the middle of a thread, Opus 5.6 refuses the next request. Skein builds both anew for each question, from files and from the folder he stands in. So **a thread keeps the prompt it began with, and changes arrive as messages.** So this comes first, before permissions can widen in running threads.
- **Anthropic reports tokens and no price.** The route needs a price list with a date, and Skein a fourth kind of cost: *computed*. omp's figure for his 717 replies equals the published prices to the cent †. It is never added to settled costs.
- **Sign-in means a key, and a key means money per request.** Anthropic does not grant other tools the use of a Claude plan, and those that use it pose as Claude Code. Skein will not. If he pays for Claude through a plan today, this changes his bill; Max and Ultra include some credit for it.
- Opus 5.6 requires that Anthropic keeps conversations for 30 days, unless an organization has arranged otherwise.

A tool loop, a change to another provider and back, seven bad endings and the cost all worked in a throwaway build, against a stand-in. **Nothing was sent to Anthropic.**

**Choosing.** Four things stay apart, and none needs a copy of another:

| | Says | Example |
|---|---|---|
| **Route** | Which model, where, who pays, which terms; and which efforts and tiers he allows | `opus`: efforts medium, low, high |
| **Role** | What the work is; which routes may answer; which may be given to workers | `lead`: answers on `opus`, delegates research to `flash` |
| **Choice** | One route, one effort, one tier, for this conversation | `opus:low`, or `:low` |
| **Report** | What the provider says it did | tier: default, asked for flex |

- **A choice needs no file and stays with its thread.** Today it does neither. That is a fault, and is repaired in Open.
- **Consent belongs to a recipient, not to a route's name:** address, provider, payer, data policy. Before a conversation goes to a new one, Skein says who, how much and who pays. A script gets exit code 3 instead. So an edited file cannot redirect a running thread.
- **A lead may give work to a model it may not use itself.** The right to delegate is a list of its own, written by him. The list is his consent to two flows: the assignment goes to the worker's provider, and the answer comes back to the lead's. An answer can repeat anything the worker was told; Skein says so and cannot prevent it. He can overrule the lead's choice within it.
- **The picker, the view of what is in force and the switch in mid-conversation are daily tools.** All three come in Open, on the screen and in the shell together.
- **Parameters of one provider** are accepted by name, from a list in Skein, on every route. A list of forbidden names would fail the day a provider invents a new one.

Rules and wording: ADR-0014 and ADR-0015 in the proposed changes.

---

## 4. An application and a command

INTERFACE rule 8 promises that everything on the screen can also be read, piped and answered from a shell. What that takes, from programs that people trust in scripts:

| | Rule |
|---|---|
| **Output** | The answer, or `--json`, and nothing else. Everything else on standard error |
| **Input** | Piped text is added to the question as a marked block. `-` means the question itself comes from the pipe, which also keeps it out of the process list. Text that cannot be used is refused aloud |
| **Exit code** | 0 answered. 1 failed. 2 not started: usage or settings. 3 needs you. 4 a limit was reached. 130 stopped by you. Anything unknown is a failure |
| **Closed pipe** | Ends quietly. The answer is in the thread |
| **`--json`** | One event per line, first line with a version, fields only ever added. The same events the application lives on. There is no second format |
| **No terminal** | Nothing is ever asked on the screen. A question is set aside and the exit code says so |

This is not only for scripts. **It gives him a second opinion before any machinery for it exists:** `git diff | skein ask --role review`, started by him or by his script.

*Honestly:* his shell history shows 7 pipelines with an agent in 2,300 lines †. The case for this contract rests on programs calling Skein, and on his own rule 8, more than on his typing.

---

## 5. His work, from beginning to end

"Now" is `main` today. The steps are those of section 7. ✓ works, ~ works with a detour, ✗ does not.

| | Now | Open | Steer | Change | Delegate | Further |
|---|---|---|---|---|---|---|
| **Ask about code or a text, read, follow the evidence** | ~ no live text, nothing to follow | ✓ | ✓ | ✓ | ✓ | |
| **Take up something from weeks ago** | ✗ | ✓ | ✓ | ✓ | ✓ | |
| **Work with Claude; change the model midway** | ✗ | ✓ | ✓ | ✓ | ✓ | |
| **Part of a script, or at a set time** | ✗ | ✓ | ✓ | ✓ | ✓ | |
| **Second opinion on a change** | ✗ | ✓ he starts it | ✓ | ✓ | ✓ inside the work | |
| **Stop it; close the lid; come back to it** | ✗ | ✓ | ✓ | ✓ | ✓ | |
| **Speak while it works; be asked; go on from the phone** | ✗ | ~ words wait for the end | ✓ | ✓ | ✓ | |
| **Repair something, test, commit, push** | ✗ | ✗ | ✗ | ✓ | ✓ | |
| **Judge a picture or a screen** | ✗ | ✗ | ✗ | ✓ | ✓ | |
| **Many researchers, one lead** | ✗ | ✗ | ✗ | ✗ | ✓ | |
| **Look after another computer** | ✗ | ✗ | ✗ | ~ `ssh` as a tool | ~ | ✓ |
| **Firmware work, browser, mail** | ✗ | ✗ | ✗ | ~ as tools, if he wants them | ~ | |

**What he still opens omp for**

- **After Open:** everything that changes a file, and long work he wants to steer.
- **After Steer:** everything that changes a file.
- **After Change:** large research, firmware work, a browser. For ordinary days he should not need it. Then he decides whether he wants to live here.
- **After Delegate:** habit, and the few tools Skein should call and not own: language servers, debuggers, a browser, notebooks.

---

## 6. What the craft study becomes

| Finding | Becomes | Remark |
|---|---|---|
| Check before you claim | **Invariant** (I-5 widened) | Requested, transmitted, reported and verified are four words |
| Who said it | **New invariant**, I-20 | The study asked whether a voice is recognizable. The harder question is whose it is |
| Things stay where they are; selection by identity | Interface principle | In `INTERFACE.md`. Stands |
| Quiet when idle | Invariant already (I-18) | Following a thread keeps it, as tried |
| Prepare for his mistakes: no answer by reflex | **Requirement** for every question, also in the shell | |
| Leave and return | **Requirement on the architecture** | Rule 9 cannot be kept without section 3, B |
| Useful through ordinary Unix means | **Requirement**, section 4 | Rule 8 is broken today in several ways |
| References that follow their text | Technique, front end | Done in the prototype, stays there |
| Count sources before workers | **Requirement on what a worker returns** | Without named sources in the handback there is nothing to count. Two addresses can still be one origin; Cochrane counts "studies, rather than reports" |
| Ctrl-T | Technique | 8 of 52 midway messages asked what was going on † |
| Numbers with a reason beside them | Technique | For delays in the front end |
| No sorting by urgency | Principle, **to be tested** | In the desk exercise, not here |
| A summary on his return: declined | **Half reversed** | A summary by a further model call stays out. But he had an agent keep a journal in Apple Notes for eleven days †, and he asked for short reports on the way. What the agent said while working costs nothing to show again: `report` |
| "Words grant nothing" (the prototype's words) | **Refined** | He grants in words all the time. Words may *draft* a permission, with its four parts; a number confirms it |
| Companions, pages that only show | Front end | Nothing in the core |

**From its method:** its first version was corrected and not reviewed again, its worst number came from counting without looking at what was counted, and its result was not handed over. This audit has a script for each count, a checker for its own parts, and a second review after the corrections (section 11).

---

## 7. The way there

### Where the first roadmap had drifted

| The vision | What this audit had made of it | Now |
|---|---|---|
| "First-class CLI/TUI" (PRD). `ADR-0006`: ship both first, to prove the protocol | The application came in M3, behind two milestones of runtime. `ADR-0008` had begun this; the audit put one more milestone in front | The application is the first step |
| The craft study: how it feels to use decides whether it is any good | Its findings were sorted into invariants and requirements. What was left "stays in the front end", without a date | Each finding belongs to a step in which he can feel it |
| The prototype: a conversation, with the desk one key away | Five entries with a cost of zero lines, all in M3. Live text, a name for an assignment, putting it away, reading a diff and a first start had no entry at all | It becomes the application |
| The same words in the shell and after a slash (prototype) | Six commands with many flags, a second vocabulary | One vocabulary |
| The agent you can leave alone (PRD) | Milestones were done when tests passed | A step is done when he has used it instead of omp |

**The reason was the question.** I asked what the runtime cannot do and sorted the answers by what cannot be repaired later. That finds gaps, and it finds only runtime gaps. Counting nothing but lines in the core did the rest: the interface looked free, so it was never planned.

### Three rules

1. **Nothing enters the runtime without the interaction that needs it.** The only exception are facts that vanish if nobody writes them down (section 3, A).
2. **One word, two faces.** What can be done after a slash can be done in the shell with the same word, and both arrive in the same step. The application starts `skein` and reads its events. It knows nothing that a script could not know.
3. **A step ends with use.** He works in it for a while, for real, and what that teaches comes before the rest of this list.

### Five steps

| Step | He can | It is done when |
|---|---|---|
| **Open** | Type `skein`. See his real assignments, read an answer while it is written, look closer at any output or source, find an old conversation, choose the model, see what it cost. Stop it. **Close the window or lose the connection, and the work goes on** | For a week his questions about code and texts go to Skein and not to omp. The same facts come from the shell. He has closed it three times in the middle of an answer and found the answer finished |
| **Steer** | Speak while it works, now or for later; take it back; be asked without being stopped; read on the phone what happened, and answer there | A long investigation in which he has redirected the work, answered a question later, and gone on from the phone. No message is lost when the process is killed at any step |
| **Change** | Let it edit, test, commit and push, within a reach he gave; read the changes; take them back; show it a picture; hand the work over to a fresh thread | Three reviewed changes merged, one outside Skein. Ten sessions without repair by hand. **He decides whether he wants to live here, and whether to go on** |
| **Delegate** | Give parts to helpers, then to many; see answers by question and by source; one budget | One investigation with at least eight workers, its lead killed once. Copies of one source are not counted as several |
| **Further** | See the energy of a task (after Change, before shorter contexts are judged, as he decided); work on other computers; longer contexts | As in `ARCHITECTURE.md` |

**Why Steer comes before Change.** Speaking while it works, being asked and coming back are what makes it a conversation and not a form. It is the smallest step, permission questions stand on it, and its mistakes should happen while Skein can only read.

### When the everyday things become real

| | On the screen | In the shell | Real in |
|---|---|---|---|
| **Desk** | One ← away, fixed order, what needs him named on top | `desk` | Open; questions on it with Steer, workers with Delegate |
| **Conversation** | Live text, his terminal's own scrollback; begin another at any time | `ask`, `new` to leave it alone at once; the answer on standard output | Open |
| **Leaving** | Closing stops no work. On return the conversation stands where he left it | `watch` to follow again, `stop`, `again` | Open |
| **Pager** | → into outputs, sources, turns, the whole conversation; ← back to the same place | `open`, `turns`, `all` | Open; changes with Change |
| **Copying** | `/copy`: the answer as its Markdown, its code, an output | `copy` prints the same, for a pipe | Open |
| **Evidence** | A reference opens where its text now stands, or says that it cannot tell | `refs` | Open |
| **Models** | `/model`: a list, who receives the conversation, who pays | `model`, `ask --route` | Open |
| **Assignments** | Name, put away, find | `name`, `put-away`, `find` | Open |
| **Cost** | What is known, what is not | `cost` | Open |
| **Settings** | A page that says what is in force, from which file, and what is wrong with it. Enter opens the file in his editor. No forms | the same page as text | Open; reach and permissions with Change |
| **Help** | Begins with what works here | `help` | Open |
| **Steering** | Typing always talks: now, or later; take it back | `ask` on a running assignment, `later`, `unsend` | Steer. In Open, words typed during an answer stay in the input, marked as not sent, and go out at its end if the window is still open |
| **Questions** | They wait in their place; no answer by reflex | `answer`, with the code printed under the question; exit code 3 | Steer; permissions with Change |
| **Report** | What happened while he was away, in all assignments, from the record | `report` | Steer |
| **Changes** | What changed, what was checked, take it back | `diff`, `undo` | Change |
| **Workers** | By question, sources before heads | `workers` | Delegate |

Gossamer, Frank and Wayne come with Open. They are part of it, not a reward at the end. `/goose` and `skein goose` send her away for good; a script never meets them. So do the small manners of the craft study: hints that shed words and never break, "did you mean", and Reduce Motion.

### The prototype becomes the application

It is no picture of an interface any more. It has 8,466 lines, opens exported copies of real threads, and passed a review for authority, honest accounting and terminal safety; its last seven repairs to references were not looked at again. **About 1,300 lines of it are pretence:** the engine, the script and the stand-in that talks. They are replaced by a client of `skein`; the pretend world stays as its test. It gets a review as production code, and a limit of its own: I suggest 9,000 lines, so that a new page has to pay for itself. It needs two small Unicode libraries, which the core does not (decision 9). `skein` without a word starts it.

**Open is built in slices that can each be used:** first his real assignments, to read; then asking, with live text, and work that goes on without the window; then models, with Claude as an option; then the old parts leave, if he agrees (decision 3). Runtime and interface are different files, so several agents can work side by side.

**One thing decides its architecture and therefore comes first:** the application never holds the work. It starts an assignment by itself (`--detach`, ADR-0011) and then only follows it, as `watch` does in the shell. Otherwise closing the window would stop the work, against rule 9 of `INTERFACE.md`, and everything built on top would have to be built again.

### Lines

| | Core, added | Core afterwards |
|---|---:|---:|
| Open | +1,405, and about 2,200 old ones go | about 6,900 |
| Steer | +390 | about 7,300 |
| Change | +1,545 | about 8,800 |
| Delegate | +940 | about 9,800 |
| Energy, Further | +700 | about 10,500 |

*Judgments.* The limit of 10,000 is reached at the very end. If it comes earlier, providers he uses come before swarms, as he decided. If Open ends a third above its estimate, he should hear it then.

---

## 8. Remove, delegate, decline

**Remove**
- The `read` tool of `skein run` with its path rules and its separate sandbox. `skein ask` does not use it, and the view does the same job.
- The strict local cap and its ledger. `ADR-0008` allows this at the end of M3. It works only on loopback, where normally nothing is paid.
- `run`, `inspect` and `export`, once `ask` and `show` do their work. `ask --no-store` has to exist first: `I-1` promises a request that leaves nothing behind.
- From the documents: adapters for Hermes, which is retired here; `skein-node`; the plan for one HTTP agent per turn, for which `RESEARCH.md` found no case.

*None of this is free.* The gate requires tests that lean on the ledger, among them the one that kills Skein at every step. They move to the journal first, then the old parts go. The old path rules also refuse files with several names (hard links), which a view does not.

**Leave to others:** time (`launchd`, cron), staying awake (`caffeinate`), search (`rg`), loops (the shell), worktrees (Git), notes (files and his wiki), language servers and debuggers.

**Decline, with the reason**

| | Why |
|---|---|
| A service, a supervisor, `skein-node` | Section 3, B, does without. Others pay for theirs with replay errors |
| Memory that writes itself | 34 of 43 waiting entries were stale. In omp: 104 model calls, 2 look-ups † |
| An advisor on every turn | Advice where it can change something: after the work, by name, without power |
| Asking about each command | Section "In short", 4 |
| An MCP client, plugins, discovery in the core | A declared tool is a file and a program |
| `skein hand` on the other computer, for now | `ssh` and an account with few rights need nothing installed there. Build it if that fails |
| Commands in the background | First raise the limit. Look again after Change if builds hold up real work |
| Titles, suggestions, recaps, warmers | He switched suggestions off in both tools. `I-3` forbids the rest |
| Desktop, web and phone applications | `ssh` reaches the phone |

**What Skein should never become:** a thing that needs looking after; a second operating system for agents; a place where a model's words count as permission; a program whose settings do not do what they say.

---

## 9. Where I disagree

- **With the owner, on swarms.** They matter, but the archives show 14 at once at the most, and 1 to 5 per lead as the middle †. Design for eight, test with thirty-two, and do not let thirty-two shape the steps before Delegate.
- **With the owner, on more settings.** Exact control over tiers and roles is wanted for good reasons. Two and a half days with omp went largely into its settings. Skein should rather show what is in force than offer more to set.
- **With `ADR-0008`:** on one turn as the life of the engine, on network for the shell, and on `skein hand`.
- **With the craft study:** the two reversals in section 6.
- **With myself.** I led the design that gave runs a ceiling of 30 minutes while writing "the agent you can leave alone" into the PRD, and I did not notice. I also recorded "reach" as the answer to approvals without saying how a reach is granted for a while.
- **With this audit's roadmap.** It served the runtime and put the application last. He objected, rightly; section 7 is the answer.
- **With this audit's first version.** It asked which terms a route can state and not which providers he uses, and so missed his main model. He found it, not I and not five reviewers.
- **With this audit's own weight.** 95 capabilities are a list, and lists want to be completed. Only Open is worth deciding on now. The rest should wait for what it teaches.

---

## 10. Decisions for you

Everything else I would decide myself and record. If you say nothing, nothing happens: nothing is built without your approval.

**Decisions 1, 4 and 9 were approved on 2026-12-23.** Claude became an option, and paid test requests wait for an allowance he sets. The others wait until their step begins, and will then be asked with what was learned.

| | Question | My recommendation | If not |
|---|---|---|---|
| **1** | **Approved.** This order, with the application first? | Yes | The runtime grows on, and whether Skein is pleasant to use shows at the end |
| **9** | **Approved.** Does the prototype become the application, with its two Unicode libraries (`unicode-width`, `unicode-segmentation`)? | Yes. A table written by hand was wrong for 15,664 characters | It is written anew, and what it already does well has to be found again |
| **8** | **Deferred by you.** Claude natively is wanted, as an optional route beside the plan. When it is built: how much may about ten test requests cost? | A small sum, with a spending limit on that workspace at Anthropic | Claude only through OpenRouter, without its earlier thinking, or not at all. omp stays |
| **4** | **Approved,** and what was spent, what the same tokens would cost at API prices, and what a plan was used for stay three separate things. Changes to the invariants: **I-20**, who said it; the terms of a route in **I-5**; computed cost in I-6 and I-7 | Yes to all | They stay habits, not promises |
| **3** | At the end of Open. May the old read tool, the local cap and the ledger go? | Yes, after their tests have moved. A small script outside the core keeps old ledgers readable (`I-15`) | About 2,200 lines less room |
| **2** | Before Change. Declared tools, and a shell without network? | Yes | For each command it must be decided whether it was "external", which command text cannot tell |
| **5** | After Change. Go on to helpers and swarms at all? | Decide it then, from use | |
| **6** | Before Delegate. A shared budget by estimate, not by proof? In past requests about 1 in 200 cost more than was set aside | Yes, with a limit at the provider as the only wall | Either no swarm on paid routes, or about 18 dollars held for each dollar spent |
| **7** | **Approved (2026-12-24).** May the counts marked † be published? You kept such counts out before | Yes, they name nothing private | |

One question of wish, not of design: **do you want mail and calendar back?** You used them until December and have not since †.

---

## 11. Method, review and what is uncertain

**Method.** I read the private sources myself and gave none of them to a delegate. Three delegates read public material; I checked the quoted lines behind each claim used. Every count has a script. Six small experiments and one throwaway build ran offline, without a model. Nothing in `src/`, the prototype or any configuration was changed. No Hermes code ran, and the archives were opened read-only.

**Uncertain**
- omp's figures cover two and a half unusual days, spent mostly on Skein and on omp itself.
- Turn lengths include waiting, and the sorting of the 52 messages is mine.
- Line estimates and cost ratings are judgments. Of the proposals only Claude's format and the choice of routes were built, outside the repository, and never met a real provider.
- How he pays for Claude in omp. I did not look, because the answer lies among his credentials.
- The specialists' own archives no longer exist, so their use is known only from documents.
- How `stop` interrupts a running request, and everything about sleep, logout, FreeBSD and Linux in section 3, B.
- The budget rule was compared on past requests of one tool, with sizes known afterwards.

**Review.** Three rounds by independent reviewers, all failed at first: 30 findings, then 18, then 7. I accepted all but one and part of another, with the reasons in [`review.md`](2026-12-23-capability-audit/review.md). The last look at the corrections passed. The part on models came later and went through the same: 18 findings, then 8, then 2, then none. One was declined with evidence. The gravest faults were mine: rules that lost messages, a budget that did not count its lead, helpers that could escape their limits. **Take it as a warning about section 3, B and E:** the direction is supported, the rules are drafts, and faults in such rules show only when somebody tries to break them.

**Checklist.** [`CHECKLIST.md`](2026-12-23-capability-audit/CHECKLIST.md)
