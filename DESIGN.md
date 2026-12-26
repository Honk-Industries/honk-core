# Skein: the design

This file is the authority on what Skein is. A decision changes a sentence here, and the commit message says why. The documents it replaced are at the tag `docs-archive-2026-12`.

## What it is

An agent you can leave alone. Skein sends one person's questions to a language model he chose, lets the model run shell commands within a reach he gave, and records what was intended, what happened and what it cost. It is a personal Unix application: one user, one computer, a working operating system.

Correct work is the condition and is never traded for anything. After it come three measures: correct work per dollar, per joule and per second. They are never made into one number, and Skein is not said to be better at one of them until a comparison on real tasks has shown it.

- **Journal:** the append-only record of one thread, and the only authority for what happened and what it cost.
- **View:** the folders a command can reach. The operating system enforces it.
- **Loop:** reads the journal and picks the next step.
- **Route:** one pinned way to reach one model.
- **Role:** small files that name a purpose, a prompt, a view, limits, and the routes that may see the data.
- **Helper:** a thread that a model, its lead, sends to do a part of the work.

It isn't an assistant platform, a chat gateway, a plugin marketplace or a resident service, nor a wrapper around another agent.

## Rules

Each is held by the code or test named with it. A rule that nothing holds is a goal, further down.

### Requests

- One step sends one request: no redirect, no proxy, no hidden second call. A lost answer is never asked for again. Only OpenRouter or a model on this computer is, and only if it says that it is busy (429, 503): three times in a row at most, within the limits of the role, each one shown and on record. (`src/http_client.rs`, `tests/b3_b5_invariants.rs`, `tests/route.rs`)
- A reply from another model or provider than the route names is refused, and its cost is kept. (`tests/route.rs`)
- Unknown settings, unknown options and missing protection are refused before anything is sent. So is an effort the model does not take: it is never turned into another, and what a provider reports to have used instead is shown. (`src/config.rs`, `src/exec.rs`, `tests/ask.rs`, `tests/subscription.rs`)
- A role works only with the routes it names. (`tests/ask.rs`)
- A provider that has not seen a thread is named before it is sent one, once. What the application did not show, Skein does not send. (`tests/attended.rs`, `tests/ask.rs`)
- The same request, sent twice by accident, counts once, also while something works on the thread. The same words said again, after more was seen, are a new request. (`tests/attended.rs`)

### Money

- A cost is what the provider reported, a zero with a reason, "not metered" on a plan, or unknown. Unknown is never shown as zero. OpenRouter's word that it charges nothing for what it refused is such a reason. A failed request to a `local` route is a zero only if such routes have answered in the thread, and never at a cost. (`tests/b3_b5_invariants.rs`, `app/tests/real.py`)
- A paid thread warns at $1 and stops at $5 unless its role says otherwise. This goes by an estimate, in which each unknown cost counts as the largest known one, and is never called a cap. Without an estimate it goes on only with `--accept-unknown-cost`. (`src/spend.rs`, `tests/ask.rs`)
- Totals keep what was settled, what is unknown and what went on a plan apart, and count a copied request once. (`tests/ask.rs`)
- A price comes from the route file, with the day it was checked, and each metered request keeps the one that held then. No cost is worked out from it. (`tests/ask.rs`)
- How full the context is, what came out of the provider's cache and what was charged are three figures. What a provider does not report is unknown. (`tests/edit.rs`)

### The record

- What Skein is about to do is written down before it is done, and the result afterwards. A missing result means "outcome unknown": Skein says so and never repeats the action by itself. (`src/journal.rs`, `tests/journal_v2.rs`)
- One process writes a thread at a time. (`tests/journal_v2.rs`)
- Killing Skein at any step loses no finished record and invents none. Tested with SIGKILL; nothing is claimed about power loss. (`tests/b3_b5_invariants.rs`)
- An older or second copy of a thread is refused, and `skein fork` goes on with it. This holds within one home folder only. (`tests/ask.rs`)
- Looking at threads asks no model and writes nothing, except that `diff` completes the record of a command during which Skein was killed. (`tests/journal_v2.rs`, `app/tests/real.py`)
- Nothing is left out of what is sent unless he says so, with `shorten` or for a route with `shorten_at`. Only a helper makes room by itself, as nobody is there to do it: near 80% full it leaves out all but the newest outputs. What goes is pictures and what commands have printed; words, commands and how they ended stay. All of it stays in the thread, each request can be made again from it to the letter, and the model is told what is missing. It costs what the cache held, so it is done seldom and much at once. No model writes a summary, which would put its words in the place of what happened; if Claude Code makes one, the request fails. (`tests/ask.rs`, `tests/route.rs`, `tests/helpers.rs`)
- What a command used is on record: processor time and the most memory one process held, as the system counted it, which can be too little. What isn't known isn't a zero, and energy isn't worked out from it. (`tests/view.rs`, `tests/desk.rs`)
- How full the context is stays in sight as one figure, with `~` if a part is estimated, and a warning from 80% on. (`app/tests/real.py`)
- The owner's words and text from a pipe are recorded as what they are. (`tests/attended.rs`)
- A picture goes along only if he names it, and the application says so before Enter. It is copied into the thread and sent with each request, to whoever answers. The model has no command that shows it one. (`tests/attended.rs`, `tests/subscription.rs`, `tests/claude_code.rs`, `app/tests/real.py`)
- Threads in the first format can still be read, and not continued. (`tests/journal_v2.rs`)

### Commands and keys

- A command reads the named folders and the system's programs, and has no network. It writes to a temporary folder and, only if its role says so, to the files of a folder. (`tests/view.rs`, `tests/edit.rs`)
- What other programs obey unasked stays closed even there, by its name: `.git`, `*.git` and `HEAD`, and the settings of hooks, editors and agents. Nor can it be made in the temporary folder and moved. A bare repository under another name is not recognized. (`tests/edit.rs`)
- What a command changed is on record before its result, as it was and as it is. One turn is undone as a whole, or not at all if a file was changed since, or if Skein can't be sure that all of it was its commands' work. If the system stops it halfway, it names what is back and what is not. What git ignores isn't followed: what is new or gone there is named, and undo leaves it. (`src/changes.rs`, `tests/edit.rs`)
- Whatever a command started ends with it, also what has left its group and session; the kernel tells it by a random name that only that command's sandbox may look up. If one cannot be ended, the result says so. A Skein that is killed outright can leave such a process behind, still confined. (`src/spawn.rs`, `tests/view.rs`)
- A view can't hold the whole home folder or the folders where Skein keeps keys and threads. (`tests/view.rs`, `tests/attended.rs`)
- A key comes from a private file, never from the environment, and no command can read it, also not by cloning a folder around it. (`tests/route.rs`, `tests/view.rs`)
- When output is cut, both the model and the owner are told how much is missing. (`tests/ask.rs`)
- Text from a model or a file can't steer the terminal or pass for Skein's own words. (`tests/ask.rs`, `app/tests/check.py`)

### Helpers

All of these are held by `tests/helpers.rs`.

- A helper reaches no more than its lead: the same folders, on a route that the role names. Only one on the web reaches something else, and nothing of these. It only reads, unless it is sent alone to change files, which are undone with the lead's turn; what he asks of it himself is undone there. It sends no helpers.
- It knows its task and what the lead gives it to the letter: the owner's words, or another helper's answer. Only its last message comes back; if that is cut, both are told.
- A thread and its helpers have one stop line, one time and one count of requests for all helpers. On a route paid by use the lead can send one, or go on with one, only if it goes by that route itself or the role's `helpers` names it. So a helper is deleted and copied only with its lead, and a record that is damaged stops all of them.
- Those he names with a question are sent by Skein, before the lead is asked. To force a model to send them is not possible: Claude Code has no way to, and DeepSeek refuses it while it thinks.
- He can stop one, or all with the lead. They end with a lead that is killed.

### The web

Reading isn't sending. Who reads the web holds nothing of the owner's, and who holds something of his does not reach it. These are held by `tests/web.rs` and `tests/page.rs`.

- Only a helper reads public pages, and only if his own role says `web`. It gets no folder, none of the role's words, nothing piped, no picture, and no answer of a helper that read files. Its commands see the pages it opened and no network, and are a few programs that search text: any other could read the arguments of his programs.
- It picks an address by number and can write none. The numbers come from his own words and from links on pages it has opened. No page can write one.
- An address is `https`, in one spelling, and leads to public numbers only: the one that was checked is the one called. Another site is never followed to, but is a new number. Nothing goes along that says who asks.
- Words of a task that stand only in what the lead has read in private are refused, and named. This catches what is copied without thinking, not what is reworded: common words pass unless several stand in the same order, and what a picture showed isn't known. Which links are picked also tells a site a little.
- A page is kept as it was read, with its address and time. What it hides stays out as far as its own markup says so. What was cut off, can't be read or seems to be made by scripts is said. Lines a helper cites are checked for being there, not for being true.
- Helpers of one turn share what they fetch, and that something failed, so none asks for what another has. Two at a time ask one site; one that is busy or silent is left alone. Trouble at one site holds nobody up for longer than 45 seconds a page. What they share ends with the turn, or is cleared away by the next one if Skein was killed.

### Behaviour

- Closing the window stops no work, and stopping is prompt. (`tests/attended.rs`)
- Waiting for a model, a helper or the owner costs nothing: no polling, and an idle screen is still. Only a command that waits for another thread's turn in its folder looks again, twenty times a second. (`tests/attended.rs`, `app/tests/real.py`)
- Leaving loses none of his words, unsent drafts included. (`app/tests/real.py`)
- After a failure, Skein names a command that goes on from there. (`tests/ask.rs`)
- A conversation is printed, belongs to the terminal and is not changed afterwards. Every other page is chosen from in one way: ↑↓ choose, Enter opens, ← goes back. A name is a link only where it is certain what it leads to. A reference that has moved says from where. (`app/tests/real.py`, `app/tests/check.py`)
- Skein shows sources and does not edit them: Ctrl-G opens his own editor. (`app/tests/real.py`)
- The folder he is in comes first: its threads stand next to the line to type in, and Enter goes on only with one of them. (`app/tests/real.py`)
- The window is used as it is. Prose keeps a width that can be read; lists have more columns where there is room, code and changes take all of it, and a higher window shows more of what was said. Another size loses no text and no place. No panels: what is wide only adds to a row. (`app/tests/check.py`, `app/tests/real.py`)
- The application works without colour, and in ASCII. A goose that was sent away stays away. (`app/tests/check.py`)
- Direct dependencies are on a list, and a licence that is not permissive fails the gate. (`scripts/check.py`)

### Through Claude Code

Here Claude Code sends the requests. It is a replaceable transport: the journal, commands, limits and permissions stay Skein's, and any thread can go on with another route. The rules above hold for the native routes. On this one Skein enforces (`src/claude_code.rs`, `tests/claude_code.rs`):

- It is told nothing unless it reports a Claude plan and no key. Its environment holds none.
- It has no tool but Skein's own: `exec`, `delegate` and `open`. Skein carries out each call, on record first.
- The system lets it start nothing but Apple's Keychain tool, and in home folders open only its own files and keychains.
- It has to say who pays before the first command of a turn runs. Once it reports that extra usage is on, that is an error, and a file in Skein's state folder shuts every route through Claude Code until the owner, having looked at his account, deletes it.
- Stopping ends it. It gets the conversation from the journal and keeps none.

It only observes, or can't see:

- What is sent. The record holds what Skein handed over, and Claude Code adds lines of its own and the date.
- How often. Retries are off, but after a refusal, or a call to a tool it lacks, it may ask again by itself.
- Who pays. Plan, model and extra usage are what it reports, the last only with the first reply and when it changes.
- What a killed Skein leaves: that one reply is finished, and no command runs.
- What its next version does. `AGENTS.md` has a check by hand.

## Decisions in force

### Shape

- Skein is an original program in Rust, with six direct dependencies in the core and no async runtime. `html5gum` takes a page apart. What is made of the pieces is Skein's own, because on thirteen real pages it kept more code, headings and tables in fewer tokens than ready-made converters, and parsers that build a tree took over twenty seconds for a hostile page. It is one function from a page to its text, so another can take its place.
- The application is a separate program with two more, for Unicode. It runs `skein` and reads versioned events, one JSON object per line, so it can do nothing a script can't, and an interface stays out of the program that holds the key. A client refuses a version or an event it doesn't know.
- MCP servers and domain tools stay outside, as programs that a command can call. A search service, when there is one, will be a route of a kind of its own, chosen as whole as one to a model, and what it finds will be numbered addresses that Skein reads itself.
- There is one mechanism for each job. What is replaced is deleted in the same change; old data stays readable.
- Line counts are reported, and above a threshold they ask for a look. They never fail the gate.

### Work

- The engine runs until the thread waits for the owner, and exits. There is no daemon. Work is a forked child in a session of its own that holds a lock on a file called `live`; to stop it is to send it a SIGTERM. Followers sleep in a kqueue until something changes.
- The last request of a turn, and a fifth of its time but at most three minutes, belong to the answer. The model is told so in a message of its own: what stands in the output of a command is data, and DeepSeek took the same words there for an attack. Nothing more is run then. If the model still asks for a command and time is left, it is asked once more, for which one request is kept if the role allows more than two; on chat routes with `tool_choice` `none`. Not sooner: at DeepInfra that word emptied the cache, and with it went the model's earlier reasoning. (`tests/helpers.rs`)
- What he says meanwhile waits as a file beside the journal. The worker puts it on record before its next step or, if he wants, as a new question after its answer, with the settings, sign-in and consent to a cost of its own time. A stop or a limit reads nothing more; what waits goes along when he goes on. (`tests/attended.rs`)
- A thread keeps the folder, prompt and route it began with until he says otherwise. The choice goes on record at once, so the shell and the application share it.
- An effort can be pinned to a thread, and stays, also with another model, until he takes it off.
- A thread keeps its role, because what was read under one may not be seen under another. More reach comes with a copy in another role, and only if the first role allows every route which that one names. What the model asked for under one reach is never run under another. A role without a view gets no tool. (`tests/edit.rs`)
- Only his own role files grant anything: who sees the files, what may be changed, what may be spent. A role of a project, or one that comes with Skein, is *like* one of his and brings words, lower limits and a wished effort. It is only used if he names it, a project's file that is a link is refused, and commands can't write one. One step of likeness and no further, so what a role reaches is found in one other file; `skein role NAME` shows it as it would be. A thread keeps on record whose role it began in, and does not go on in another one of that name until he says so. The model never picks a role: it writes a helper's task itself. (`tests/role.rs`)
- A project's `AGENTS.md` is a file like any other, which the prompt asks the model to read. It has no authority of Skein's.
- A helper is an ordinary thread in its lead's folder, with a process of its own, so what shows, stops, answers and counts a thread does it for a helper too. There is no scheduler and no mailbox: the lead waits for all it sent, which costs nothing, and has their answers in one result. The same name again goes on with that helper.
- A helper begins empty and not with a copy of the conversation, which each would pay for anew: no cache holds it for another model. The lead names the model for each, by what the routes say; `good_for` is the owner's word on that.
- Errors, refusals and timeouts of commands go back to the model as results. They don't end the thread.
- The whole conversation is sent each time, and OpenRouter is told to drop nothing. Reasoning in a form Skein knows goes back as it came, to the model that wrote it and no other. Only Claude's from before a change of prompt, tools or outputs stays out, because Claude refuses it. (`tests/route.rs`)

### Storage

- A thread is a hash-chained log with its larger contents beside it, named by digest and complete before a record refers to them. There is no database.
- Contents are never shared between threads, except public pages for the length of a turn, so deleting a thread's folder deletes what it held. `rm` keeps the day, model and cost of its requests: a total that shrinks would be a lie.
- A small anchor outside the thread holds its last known position. That is how an old copy is noticed.
- A thread's name is its folder's.
- Drafts are the application's, one file for each thread. They are not on record.

### Reach

- The view is the permission. The text of a command isn't judged, because that can't be done reliably. Commands run under macOS's `sandbox-exec`; without such protection they are refused.
- `exec` is the only tool that touches anything, for changes too. An editing tool would be a second way to write, and its undo would miss what a command did. The only others are `delegate`, and `open` for a helper on the web, which has no folder of his.
- Permission to change files is a role. Nothing asks for each change; it is shown where it happened, and can be undone. Such a role should be able to build and test, or its claims stay claims, so it reads the folders where tools keep their parts. Skein says what it saw, such as that nothing ran after the last change, and doesn't judge whether something was tested.
- Two threads in one folder, or in one below it, take turns at commands that may change files. Undo keeps the changed files in the thread, but never one whose name says that it is secret. It never touches git: committing is the owner's.
- Files that usually hold secrets are closed by name. The list is partial. What the model has read goes to the provider, and can turn up in an answer or a later command.
- A file can hold text meant to mislead the model, and no marking of it is reliable. That commands have no network limits the consequences, and that most only read does so further: in a role that writes, it can lead to code the owner runs later.
- A command can see the environment and arguments of the owner's other programs. No sandbox rule prevents it, so secrets don't belong there.

### Paying

- Routing is opinionated about correctness and flexible about configuration. A route is chosen whole: model, provider, tier and who pays (`metered`, `subscription` or `local`). None falls back to another.
- What he chose, what is known about it, and what happened are three things. A changed route is used only after he accepts it. A new price or context size is said before the next request. What happened never changes. Keys are in none of it. (`tests/ask.rs`)
- `add` writes a route from OpenRouter's public list, for the provider he names, and gives it to no role unless he says which. `refresh` changes the price, its day and the context size, and nothing he chose. Both ask without a key. (`tests/add.rs`)
- What a provider takes beside that goes into `request` as it is. Names known to replace what Skein sets, to let another model answer or to have the provider run tools are refused, and so is what looks like a key. No such list is complete, so what is in it is his to answer for. (`tests/ask.rs`)
- There is no hard cap in Skein, because no provider guarantees a maximum price. The only real one is the limit on the provider's own key.
- A ChatGPT plan is used through Skein's own registration, a Claude plan through the installed Claude Code, whose sign-in Skein never sees. The owner confirms first that a plan can cost nothing more, because Skein can't check: only his yes on a terminal is one. The brakes of a plan are the limits on requests, commands and time.
- Signing in is a separate program. The core renews an expired token once; if the outcome is unknown, it asks for a new sign-in.
- OpenRouter takes the nearest effort for one a model lacks and does not say so, so such a route lists those its model takes.
- Prompt caching over OpenRouter is off unless the route asks for it, as those to Claude do that `login` and `add` write. A Claude plan is asked to keep the conversation for an hour, and that of a helper for five minutes, which costs less. With a provider's key of the owner's own, a cost is OpenRouter's fee and the provider's charge together, or unknown. Skein gives its name there and nothing about the owner; OpenRouter may count it in public.
- Skein trusts the certificate roots compiled into it, not the system's.

### Platforms

- macOS on Apple silicon is where all of it works. On Linux and FreeBSD Skein talks, and follows, stops and records work; it runs no commands and uses no Claude Code there, because nothing yet keeps them to their folders, and it says so. Linux's own tools close folders and not names, so a sandbox there would promise less than `SECRETS` does. That is the owner's to decide.
- A release is one archive with a `bin` and a `share`, unpacked in `~/.local`: no installer, no root, nothing that belongs where settings, keys and threads are. It is built from the last commit alone, and twice gives the same bytes. (`scripts/release.py`)
- An older Skein calls a thread damaged that holds something it does not know, changes nothing in it, and a newer one reads it again. So what is new in a record is only written where it is used.

## Goals

Nothing enforces these yet.

- The order of work: a clean install, choosing models and seeing the cost, Claude, roles, Change and Delegate are built. A step is done when he has used it for something real.
- **Steer:** be asked, without the work being stopped.
- **Change:** be asked in the same way for a wider reach. An unknown outcome outside the computer blocks other such actions until he answers.
- **Delegate:** answers from copies of one source count as one. So far the model is only told so.
- **Further:** energy first, which he made an aim of its own: what the work used on this computer, measured and not worked out from processor time, with what the measuring leaves out. What a provider used can't be seen, and is never a zero. Then other computers over ssh with the key staying here, and shorter contexts, judged by all three measures.
- What can be done in the application can be done in the shell, with the same word.
- Skein calls once, and only when it needs him.
- Nothing moves under his hand: not the selection, the order or the scroll position.
