# Skein: the design

The authority on what Skein is. A decision changes a sentence here, and the commit message says why. How to use a thing stands in `skein.1`; why it came to be, in the history and under the tag `docs-archive-2026-12`.

## What it is

An agent you can leave alone. Skein sends one person's questions to a language model he chose, lets the model run commands within a reach he gave, and records what was intended, what happened and what it cost. It is a personal Unix application: one user, one computer, a working operating system.

Correct work is the condition and is never traded. After it come three measures: correct work per dollar, per joule and per second. They are never made into one number. No comparison on real tasks has been run yet, so nothing is claimed.

- **Journal:** the append-only record of a thread, the only authority for what happened and what it cost.
- **View:** the folders a command can reach, enforced by the operating system.
- **Loop:** reads the journal and picks the next step.
- **Route:** one pinned way to reach one model.
- **Role:** files that name a purpose, a prompt, a view, limits, and the routes that may see the data.
- **Helper:** a thread that a model, its lead, sends to do a part of the work.

It isn't an assistant platform, a chat gateway, a plugin marketplace or a resident service.

## Rules

Each is held by the tests named with its section. What nothing holds is a goal.

### Requests

`tests/route.rs`, `tests/ask.rs`, `tests/attended.rs`, `tests/subscription.rs`, `tests/b3_b5_invariants.rs`

- One step sends one request: no redirect, no proxy, no hidden second call. A lost answer is never asked for again. Only OpenRouter or a model on this computer is, if it says it is busy: three times at most, each on record.
- A reply from another model or provider than the route names is refused, and its cost kept.
- What is unknown or missing is refused before anything is sent: settings, options, protection, an effort the model does not take. Nothing is quietly turned into something else.
- A role works only with the routes it names, and a provider that has not seen a thread is named before it is sent one.
- The same request sent twice by accident counts once.

### Money

`tests/ask.rs`, `tests/edit.rs`, `tests/add.rs`, `tests/b3_b5_invariants.rs`

- A cost is what the provider reported, a zero with a reason, "not metered" on a plan, or unknown. Unknown is never shown as zero, and no cost is worked out from a price.
- A paid thread warns at $1 and stops at $5 unless its role says otherwise. That goes by an estimate and is never called a cap: only the limit on the provider's own key is one.
- What is settled, unknown and on a plan are never added up. A copied request counts once.
- How full the context is, what came from the provider's cache and what was charged are three figures.

### The record

`tests/journal_v2.rs`, `tests/b3_b5_invariants.rs`, `tests/ask.rs`, `tests/view.rs`

- What Skein is about to do is written down before it is done, and the result afterwards. A missing result means "outcome unknown", and the action is never repeated by itself.
- One process writes a thread at a time. Killing Skein at any step loses no finished record and invents none. Nothing is claimed about power loss.
- An old or second copy of a thread is refused, within one home folder; `skein fork` goes on with it. Looking at threads asks no model and changes nothing, except that `diff` completes the record of a command that was killed.
- Nothing is left out of what is sent unless he says so. Only helpers make room by themselves, as nobody is there to do it. What goes is pictures and what commands printed, all of it stays in the thread, and the model is told. No model writes a summary in the place of what happened.
- What a command used is on record as the system counted it. What isn't known isn't a zero, and energy isn't worked out from it.
- The owner's words, text from a pipe and pictures are recorded as what they are. A picture goes along only if he names it.

### Commands and keys

`tests/view.rs`, `tests/edit.rs`, `tests/desk.rs`

- A command reads the named folders and the system's programs, and has no network. It writes to a temporary folder and, only if its role says so, to the files of a folder.
- What other programs obey unasked stays closed even there: `.git`, and the settings of hooks, editors and agents.
- What a command changed is on record before its result. A turn is undone as a whole, or not at all if a file was changed since. What undo can't bring back it names. Threads in one folder take turns.
- Whatever a command started ends with it, or the result says that it didn't. Only a Skein that is killed outright can leave something behind, still confined.
- No view holds the whole home folder, or where Skein keeps keys and threads. A key comes from a private file, and no command can read it.
- Text from a model or a file can't steer the terminal or pass for Skein's own words. When output is cut, model and owner are told.

### Helpers

`tests/helpers.rs`

- A helper reaches no more than its lead. It only reads, unless it is sent alone to change files, and that is undone with the lead's turn. It sends no helpers. One on the web reaches something else, and nothing of the lead's.
- It knows its task and what the lead gives it, to the letter. Only its last message comes back.
- A thread and its helpers have one stop line and one time, and all helpers together one count of requests. On a route paid by use the lead sends one only where that costs him no more than he agreed to: by that route itself, or one the role names for helpers.
- He can send them himself, and stop one or all. They end with their lead.

### The web

`tests/web.rs`, `tests/page.rs`

- Reading isn't sending. Who reads the web holds nothing of the owner's, and who holds something of his does not reach it. Only a helper does, and only if his own role says `web`.
- It gets no folder, none of the role's words, nothing piped, no picture, and no answer of a helper that read files. Its commands see its pages, have no network, and are a few programs that search text.
- It picks an address by number and can write none. The numbers come from his words and from links on pages it opened. No page can write one.
- An address is `https` and leads to public numbers only: the one checked is the one called. Another site is never followed to.
- A task that copies what stands only in private material is refused. This catches carelessness, not intent: a lead can say it in other words, and which links are picked tells a site a little.
- A page is kept with its address and time. What was cut off, can't be read or seems to be made by scripts is said. What an answer calls it, name or address, opens it as it was read; nothing is fetched. Where words like the quoted ones stand is shown. Whether they are the same, a reader compares. A cited page nobody opened is shown as that.
- Helpers of one turn share what they fetch and what failed. Trouble at one site holds nobody up for longer than 45 seconds a page.

### Searching

`tests/search.rs`

- Searching is sending, so it is a permission of its own: his own role names the service, and each helper is sent with it or without.
- What counts is what the writer knows, not how the words look. A lead writes a searcher's task only while it has seen no file, output, pipe, picture or answer made of these; after that it can only pass on his words, to the letter. The role's words and the folders' names it always knows, and only the look for copied words holds those back.
- One search is one request to one address, on record before it goes. Skein never repeats it, and what one helper asked no other asks again in that turn.
- All helpers share one count of searches. Services report no price, so searches stand beside the cost and never in it; only the stop line goes by the price in his settings.
- An address a search brings gets a number like a link. An answer that cites a search and not a page is said to.

### Behaviour

`app/tests/real.py`, `app/tests/check.py`, `tests/attended.rs`

- Closing the window stops no work, stopping is prompt, and leaving loses none of his words. What he says meanwhile is read before the next step.
- Waiting costs nothing, and an idle screen is still. Nothing looks again and again, except a command that waits for its folder. Work he left in an open window says once, at the edge, that it has ended. The end of a helper is shown by the thread that sent it. Only that one failed is also said on the start screen and above the list, quietly, until that thread goes on: it may do well without. Where a thread's row has room, it keeps the count.
- After a failure, Skein names a command that goes on from there.
- A conversation is printed and not changed afterwards. Every other page is chosen from in one way: ↑↓, Enter, ←. A name is a link only where it is certain what it leads to.
- The window is used as it is. Another size loses no text and no place. No panels. It works without colour and in ASCII.
- Skein shows sources and does not edit them. A goose that was sent away stays away.

### Through Claude Code

`tests/claude_code.rs`

Claude Code sends the requests and is a replaceable transport; the journal, commands and limits stay Skein's. Enforced: it is told nothing unless it reports a Claude plan and no key; it has no tool but Skein's, each call on record first; the system lets it start and open next to nothing; once it reports extra usage, every route through it is shut until the owner has looked. A reply that is under way when Skein is killed is still finished, and used up. Only observed: what exactly is sent, how often after a refusal, and who pays in the end.

## Decisions

- **A program in Rust** with few dependencies, each on a list with a licence that is permissive, and no async runtime. The application is a second program that runs `skein` and reads its events, so it can do nothing a script can't.
- **No service.** The engine runs until the thread waits for the owner, and exits. Work is a process that holds a lock; locks and files of the system do what a daemon would.
- **One mechanism for each job.** What is replaced is deleted in the same change; old data stays readable. MCP servers and domain tools stay outside, as programs a command can call.
- **Files are the interface.** A thread is a hash-chained log in a folder, and deleting the folder deletes what it held, except day, model and cost. An older Skein refuses what it does not know, so what is new is only written where it is used.
- **The view is the permission.** The text of a command isn't judged, because that can't be done reliably. No tool does what the system can't confine and the record can't show. Permission to change files is a role; nothing asks each time, and each change can be undone.
- **Misleading text is expected.** No marking of it is reliable, so its consequences are limited: no network for commands, no files for who reads the web. A role that writes can still produce code the owner runs later. Closing secrets by name is partial, and a command can see the arguments of other programs.
- **Only his own roles grant anything** (`tests/role.rs`). A project's role is *like* one of his and brings words and lower limits. A thread keeps its role; more reach is a copy in another one. No model picks a role, and one without a view gets no tool.
- **A route is chosen whole**: model, provider, tier and who pays. None falls back to another. What he chose, what is known about it and what happened are three things. A search service is one too, of a kind of its own; another is another file like `parallel.rs`. Its results stay in their thread, as services forbid collecting them.
- **A turn ends by itself**: after ten minutes, or up to eight hours if his role says so. Its last request is for the answer, and so is the last fifth of its time, at most three minutes.
- **A helper is an ordinary thread** with a process of its own and begins empty. There is no scheduler: the lead waits for all it sent.
- **The whole conversation is sent each time.** Reasoning goes back only to the model that wrote it, and not where that refuses it. Caches are asked for where they pay.
- **Signing in is a separate program.** An expired token is renewed before the request that needs it, and never again if the outcome is unknown. That a plan can cost nothing more is the owner's word, as Skein can't check it.
- **A page is taken apart by `html5gum`, and its text is made by Skein.** That kept more in fewer tokens than ready-made converters, and parsers that build a tree needed over twenty seconds for a hostile page. Another reader can take its place.
- **macOS on Apple silicon is where all of it works.** Elsewhere Skein talks and runs no commands, because nothing yet keeps them to their folders. A release is one archive, built from a commit, and twice the same.

## Goals

- **Proof first:** a comparison on real tasks, by all three measures. Until then more features are guesses.
- **Use:** a step is done when he has used it for something real. By that word Change, Delegate and the web are built and not done.
- **Energy:** what the work used on this computer, measured, with what the measuring leaves out.
- **Steer:** be asked, without the work being stopped; also for a wider reach.
- **Delegate:** answers from copies of one source count as one.
- What can be done in the application can be done in the shell. Skein calls once, and only when it needs him. Nothing moves under his hand.
