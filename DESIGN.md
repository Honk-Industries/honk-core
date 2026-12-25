# Skein: the design

This file is the authority on what Skein is. A decision changes a sentence here, and the commit message says why. The documents it replaced are at the tag `docs-archive-2026-12`.

## What it is

An agent you can leave alone. Skein sends one person's questions to a language model he chose, lets the model run shell commands within a reach he gave, and keeps a record of what was intended, what happened and what it cost. It is a personal Unix application: one user, one computer, a working operating system.

It has four parts:

- **Journal:** the append-only record of one thread, and the only authority for what happened and what it cost.
- **View:** the folders a command can read. The operating system enforces it.
- **Loop:** reads the journal and picks the next step.
- **Route:** one pinned way to reach one model.

A **role** is a file that names a prompt, a view, limits and the routes that may see the data.

## What it isn't

A personal assistant platform, a chat gateway, a plugin marketplace, a vector database or a resident service. It isn't a wrapper around another agent: Claude Code carries requests on one route and decides nothing. It doesn't gain a feature because another agent has it.

## Rules

Each is held by the code or test named with it. A rule that nothing holds is a goal, further down.

### Requests

- One step sends one request: no redirect, no proxy, no hidden second call. An answer that was lost is never asked for again. Only OpenRouter or a model on this computer is, and only if it says that it is busy (429, 503): three times in a row at most, within the limits of the role, each one shown and on record. (`src/http_client.rs`, `tests/b3_b5_invariants.rs`, `tests/route.rs`)
- A reply from another model or provider than the route names is refused, and its cost is kept. (`tests/route.rs`)
- Unknown settings, unknown options and missing protection are refused before anything is sent. (`src/config.rs`, `src/exec.rs`, `tests/ask.rs`)
- An effort the model does not take is refused before anything is sent, and never turned into another. What a provider reports to have used instead is shown. (`tests/ask.rs`, `tests/subscription.rs`)
- A role works only with the routes it names. (`tests/ask.rs`)
- A provider that has not seen a thread is named before it is sent one, once. What the application did not show, Skein does not send. (`tests/attended.rs`, `tests/ask.rs`)
- The same request, sent twice by accident, counts once. (`tests/attended.rs`)

### Money

- A cost is what the provider reported, a zero with a reason, "not metered" on a plan, or unknown. Unknown is never shown as zero. OpenRouter's word that it charges nothing for what it refused is such a reason. A failed request to a `local` route is a zero only if such routes have answered in the thread, and never at a cost. (`tests/b3_b5_invariants.rs`, `app/tests/real.py`)
- A paid thread warns at $1 and stops at $5 unless its role says otherwise. This goes by an estimate and is never called a cap. (`src/spend.rs`, `tests/ask.rs`)
- Totals keep what was settled, what is unknown and what went on a plan apart, and count a copied request once. (`tests/ask.rs`)
- A price comes from the route file, with the day it was checked, and each metered request keeps the one that held then. No cost is worked out from it, and a new price changes no old record. (`tests/ask.rs`)
- Three things are kept apart: how full the context is, how much of the last request came out of the provider's cache, and what was charged. What a provider reports as read from and written to its cache is on record for each request; what it does not report is unknown. (`tests/edit.rs`)
- If an unknown cost can't be estimated, a paid thread goes on only with `--accept-unknown-cost`. (`tests/ask.rs`)

### The record

- What Skein is about to do is written down before it is done, and the result afterwards. (`src/journal.rs`)
- A missing result means "outcome unknown". Skein says so and never repeats the action by itself. (`tests/journal_v2.rs`)
- One process writes a thread at a time. (`tests/journal_v2.rs`)
- Killing Skein at any step loses no finished record and invents none. Tested with SIGKILL; nothing is claimed about power loss. (`tests/b3_b5_invariants.rs`)
- An older or second copy of a thread is refused, and `skein fork` goes on with it. This holds within one home folder only. (`tests/ask.rs`)
- Looking at threads asks no model and writes nothing, except that `diff` completes the record of a command during which Skein was killed. (`tests/journal_v2.rs`, `app/tests/real.py`)
- Nothing is left out of what is sent, unless he says so. `shorten` leaves out pictures and what commands have printed so far, which is nearly all of a full context. What he and the model said, the commands and how they ended stay. That is a record like any other: the outputs stay in the thread, each request can be made again from it to the letter, the model is told what is missing, and it can read files again. It costs what the cache held from the first such output on, so it is never done unasked: when a request fails because the thread is too long, Skein names it, and the same turn goes on afterwards. There is no summary by a model, because it would cost a request and put its words in the place of what happened. If Claude Code makes one all the same, the request fails. How full the context is is always in sight as one figure, with `~` if an estimate has a part in it. The exact counts, measured and estimated apart, are on the page of what the thread has used. From 80% on there is a warning. (`tests/ask.rs`, `tests/route.rs`, `app/tests/real.py`)
- The owner's words and text from a pipe are recorded as what they are. (`tests/attended.rs`)
- A picture goes along only if he names it: with `-p`, or by its whole path in the application, which says so before Enter. It is copied into the thread and sent as it is, with each request, to whoever answers. The model has no command that shows it one. (`tests/attended.rs`, `tests/subscription.rs`, `tests/claude_code.rs`, `app/tests/real.py`)
- Threads in the first format can still be read, and not continued. (`tests/journal_v2.rs`)

### Commands and keys

- A command reads the named folders and the system's programs, and has no network. It writes to a temporary folder and, only if its role says so, to the files of a folder. (`tests/view.rs`, `tests/edit.rs`)
- What other programs obey unasked stays closed even there, by its name: `.git`, `*.git` and `HEAD`, and the settings of hooks, editors and agents. Nor can it be made in the temporary folder and moved. A bare repository under another name is not recognized. (`tests/edit.rs`)
- What a command changed is on record before its result, as it was and as it is. One turn is undone as a whole, or not at all if one of its files was changed since, or if Skein can't be sure that all of it was its commands' work: his edit between two commands, or a kill. What git ignores isn't followed: what is new or gone there is named, and undo leaves it. Nor is a file taken for new because it only became visible. If the system stops it halfway, it names what is back and what is not. (`src/changes.rs`, `tests/edit.rs`)
- Whatever a command started ends with it, also what has left its group and session. The kernel tells it by a random name that only the sandbox of that command may look up. If one cannot be ended, the result of the command says so. A Skein that is killed outright can leave such a process behind, still confined. (`src/spawn.rs`, `tests/view.rs`)
- A view can't hold the whole home folder or the folders where Skein keeps keys and threads. (`tests/view.rs`, `tests/attended.rs`)
- A key comes from a private file, never from the environment, and no command can read it, also not by cloning a folder around it, which goes past every rule about what is inside. Single files can be cloned, since that is asked about like reading them. (`tests/route.rs`, `tests/view.rs`)
- When output is cut, both the model and the owner are told how much is missing. (`tests/ask.rs`)
- Text from a model or a file can't steer the terminal or pass for Skein's own words. (`tests/ask.rs`, `app/tests/check.py`)

### Behaviour

- Closing the window stops no work, and stopping is prompt. (`tests/attended.rs`)
- Waiting costs nothing: no polling, and an idle screen is still. (`tests/attended.rs`, `app/tests/real.py`)
- Leaving loses none of his words, unsent drafts included. (`app/tests/real.py`)
- After a failure, Skein names a command that goes on from there. (`tests/ask.rs`)
- A conversation is printed and belongs to the terminal. Every other page is chosen from in one way: ↑↓ choose, Enter opens, ← goes back. A name in an output is a link only if that command is known to have shown the line or listed the file, and a name in a file only if no folder on the way to it has such a file too. (`app/tests/real.py`)
- What has been printed is not changed, and a moved reference says from where it moved. (`app/tests/real.py`, `app/tests/check.py`)
- The folder he is in comes first: its threads stand next to the line to type in, and Enter goes on only with one of them. (`app/tests/real.py`)
- The application works without colour, and in ASCII. (`app/tests/check.py`)
- A goose that was sent away stays away. (`app/tests/check.py`)
- Direct dependencies are on a list, and a licence that is not permissive fails the gate. (`scripts/check.py`)

### Through Claude Code

Here Claude Code sends the requests. It is a replaceable transport: the journal, commands, limits and permissions stay Skein's, and any thread can go on with another route. The rules above hold for the native routes. On this one Skein enforces (`src/claude_code.rs`, `tests/claude_code.rs`):

- It is told nothing unless it reports a Claude plan and no key. Its environment holds none.
- `exec` is its only tool. Skein runs each command, on record first.
- The system lets it start nothing but Apple's Keychain tool, and in home folders open only its own files and keychains.
- Once it reports that extra usage is on, that is an error, and a file in Skein's state folder shuts every route through Claude Code. The owner opens them again by deleting it, after he has looked at his account.
- It has to say who pays before the first command of a turn runs.
- Stopping ends it. It gets the conversation from the journal and keeps none.

It only observes, or can't see:

- What is sent. The record holds what Skein handed over, and Claude Code adds lines of its own and the date.
- How often. Retries are off, but after a refusal, or a call to a tool it lacks, it may ask again by itself.
- Who pays. Plan, model and extra usage are what it reports, the last only with the first reply and when it changes.
- What a killed Skein leaves: that one reply is finished, and no command runs.
- What its next version does. `AGENTS.md` has a check by hand.

## Decisions in force

### Shape

- Skein is an original program in Rust, with five direct dependencies in the core and no async runtime.
- The application is a separate program with two more dependencies, for Unicode. It runs `skein` and reads what it prints, so it can do nothing a script can't, and the size of an interface stays out of the program that holds the key.
- Front ends read versioned events, one JSON object per line. A client refuses a version or an event it doesn't know.
- MCP servers and domain tools stay outside the core, as ordinary programs that a command can call.
- There is one mechanism for each job. What is replaced is deleted in the same change, with no compatibility layer; old data stays readable.
- Line counts are reported, and above a threshold they ask for a look. They never fail the gate.

### Work

- The engine runs until the thread waits for the owner, and exits. There is no daemon.
- What he says meanwhile waits as a file beside the journal, which has one writer. The worker puts it on record before its next step or, if he wants, as a new question after its answer. Such a question is planned anew: settings, sign-in and consent to a cost are those of its own time. A stop or a limit reads nothing more; what waits goes along when he goes on. (`tests/attended.rs`)
- Work is a forked child in a session of its own. It holds a lock on a file called `live`, and the kernel says which process that is.
- To stop work is to send that process a SIGTERM. Followers sleep in a kqueue until something changes.
- A thread keeps the folder, prompt and route it began with until the owner says otherwise. A route is chosen whole: model, provider, tier and who pays. The choice goes on record at once, so the shell and the application share it.
- An effort can be pinned to a thread. The pin outlasts messages, other models and changed files until he takes it off, and it is always shown as one. A tier has a price of its own, so it belongs to the route.
- A role is chosen for a new thread, and the thread keeps it, because what was read under one may not be seen under another. So more reach, such as changing files after a talk about them, comes with a copy of the thread in another role, and only if every route which that role names at that moment is one the first role allows. What the model asked for under one reach is never run under another. (`tests/edit.rs`) A role without a view gets no tool.
- A project's `AGENTS.md` is a file like any other. The prompt of `look` asks the model to read it first, so that it is seen on the screen and speaks with no authority of Skein's.
- Ordinary errors, refusals and timeouts of commands go back to the model as results. They don't end the thread.
- The whole conversation is sent each time, but for outputs he has left out with `shorten`. Nothing is summarized, or dropped unasked, and OpenRouter is told not to either. Reasoning in a form Skein knows goes back as it came, to the model that wrote it and no other. Only Claude's from before a change of prompt, tools or outputs stays out, because Claude refuses it. (`tests/route.rs`)

### Storage

- A thread is a hash-chained log with its larger contents beside it, named by digest. There is no database.
- Stored contents are never shared between threads, so deleting a thread's folder deletes what it held. `rm` keeps the day, model and cost of its requests: a total that shrinks would be a lie.
- A content file is complete before a record refers to it.
- A small anchor outside the thread holds its last known position. That is how an old copy is noticed.
- A thread's name is its folder's. A thread that is put away holds a mark with its number of records, so whatever happens next brings it back.
- Drafts are the application's, one file for each thread, by its id. They are not on record.

### Reach

- The view is the permission. The text of a command isn't judged, because that can't be done reliably.
- `exec` is the only tool, for changes too. An editing tool would be a second way to write with rules of its own, and its undo would miss what a command did.
- Permission to change files is a role, chosen before the thread begins or for a copy of it. Nothing asks for each change; it is shown where it happened, and can be undone. A role that may change files should be able to build and test, or its claims stay claims. For that it reads the folders where tools keep their parts, by name in the role, and builds where the owner builds. A build folder of its own would protect nothing, because the project is writable anyway. There is still no network. Skein says what it saw, such as that no other command ran after the last change. It doesn't judge whether something was tested, and what the model says about that stays the model's word.
- Two threads in one folder, or in one and another below it, take turns at commands that may change files, by a lock on the folder itself. Waiting counts as time of the turn. Undo keeps copies of all files for one turn, made anew each time so that what was not changed does not stay with Skein, and the changed files in the thread, but never a file whose name says that it is secret. It knows what git knows or would add, not what git ignores, and it never touches git itself: committing is the owner's.
- Commands run under macOS's `sandbox-exec`. Where there is no such protection, they are refused.
- Files that usually hold secrets are closed by name. The list is partial, and a secret in any other file is sent.
- A file can hold text meant to mislead the model, and no marking of it is reliable. Commands without a network limit the consequences, and commands that only read limit them further: in a role that writes, such a file can lead to code that the owner runs later. Neither prevents disclosure: whatever the model has read is in its context, goes to the provider, and can turn up in an answer or a later command.
- A command can see the environment and arguments of the owner's other programs. No sandbox rule prevents it, so secrets don't belong there.

### Paying

- Routing is opinionated about correctness and flexible about configuration. A route is one pinned way to one model, in a file of its own, and says how it is paid for: `metered`, `subscription` or `local`. No route falls back to another.
- What he chose, what is known about it, and what happened are three things. A thread keeps its route to the letter, and a changed one is used only after he accepts it. A new price or context size is no change of route: it is said before the next request. What happened never changes. Keys are in none of it, so another key needs no yes. (`tests/ask.rs`)
- `add` writes a route from OpenRouter's public list, for the provider he names, and gives it to no role unless he says which. `refresh` changes the price, its day and the context size, and nothing he chose. Both ask without a key. (`tests/add.rs`)
- What a provider takes beside that goes into `request` as it is. Names known to replace what Skein sets, to let another model answer or to have the provider run tools are refused, and so is what looks like a key. No list of names is complete, so what is in it is his to answer for. (`tests/ask.rs`)
- There is no hard cap in Skein, because no provider guarantees a maximum price. The only real cap is the limit on the provider's own key.
- In the estimate, each unknown cost counts as the largest one known in the thread.
- A ChatGPT plan is used through Skein's own registration, never through another tool's sign-in. The owner confirms first that credits are blocked, because Skein can't check: `config` asks, and only his yes on a terminal is one.
- Money limits don't apply to a plan. Its brakes are the limits on requests, commands and time.
- A Claude plan is used through the installed Claude Code and its own sign-in, which Skein never sees.
- Signing in is a separate program, which `skein login` starts. The core renews an expired token once, before a request that needs it. If the outcome is unknown, it asks for a new sign-in.
- OpenRouter takes the nearest effort for one a model lacks and does not say so. Such a route lists the efforts its model takes. A ChatGPT plan refuses the wrong one itself, and its report of the tier says nothing.
- Prompt caching over OpenRouter is off unless the route asks for it, as those to Claude that `login` and `add` write do. A Claude plan is asked to keep the conversation for an hour, OpenAI does so by itself. With a provider's key of the owner's own, a cost is OpenRouter's fee and the provider's charge together, or unknown. Skein gives its name, so that its requests can be told apart there. That name says nothing about the owner, and OpenRouter may count it in public.
- Skein trusts the certificate roots compiled into it, not the system's.

### Platforms

- macOS on Apple silicon is what is built and tested. Linux is wanted and untested. FreeBSD is parked until the owner says otherwise.

## Goals

Nothing enforces these yet.

- The order of work: first a clean install (defaults, OpenRouter, `login`, `config`, `rm`), then choosing models and seeing the cost, then Claude, then roles, then Change, which the owner chose before Delegate. Now a week of his use.
- A step is done when he has used it for something real; passing the gate means it is ready for him to try. At the end of Change he decides whether to go on at all.
- **Steer:** speak while it works, and be asked without being stopped.
- **Change:** be asked, without being stopped, for a wider reach. An unknown outcome outside the computer blocks other such actions until he answers.
- **Delegate:** a helper never has more reach than whoever sent it, all share one budget, and copies of one source count as one.
- **Further:** energy per task, other computers over ssh with the key staying here, shorter contexts.
- Dollars, joules and seconds are reported separately and never merged into one score. A wrong answer is not made good by being cheap.
- What can be done in the application can be done in the shell, with the same word.
- Skein calls once, only when it needs him, and never invents activity.
- Nothing moves under his hand: not the selection, the order or the scroll position.
