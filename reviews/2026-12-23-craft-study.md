# What makes software worth loving: a craft study for Skein

**Date:** 2026-12-23. **Status:** research only. Nothing here is implemented, decided or authorized.
**Judged against:** the interface prototype at `c3a1a17` on `proto/tui`, unchanged. Paths beginning `prototype/` are on that branch.
**Pictures:** `prototype/tui/shots/7-study-*` (this evaluation) and `art-*` (drawing sheets), on the same branch.

**Labels.** *Source*: read in the program's code at the revision in section 7. *Documented*: the maintainers' words, linked. *Observed*: run by hand for this study. *Measured*: counted by a script. *Judgment*: mine.

## In short

Five qualities recur in the programs people stay fond of. None is a feature.

1. **They check before they claim.** fish will not suggest a `cd` into a folder that no longer exists.
2. **Things stay where you left them.** htop stops sorting while your fingers move.
3. **They are quiet on purpose, with numbers.** lnav waits one second before it shows progress, and gives the reason in a comment.
4. **They prepare for your mistakes, not only for theirs.** Crush ignores keys for 425 ms after a permission question appears by itself.
5. **Somebody is recognizably there.** The voice is in the prose, the defaults and one or two odd corners, and never in the error messages.

Skein is strong on 2 to 5 and has one serious hole in 1: **a source reference trusts a line number.** In this repository only 52% of line numbers still name the same text ten commits later. Others have met the same problem and answered it with care and with limits: GDB with optional breakpoints that follow their line, Hypothesis with approximate text matching.

Most of the changes worth considering are small, and one of them should delete code (section 5).

---

## 1. The original checklist, reconciled

The checklist survives in the record of the prototype session: 13 items at the start, and a "Craft" phase of 6 added when the owner asked for the study. **Seven items, five of them in the Craft phase, were ticked in a single call at 19:28:30 UTC, just before the goal was closed.** The handover did not mention the research at all. That was wrong: the studies had been done, but the owner could not know that, and four of the ticked or earlier items were only partly finished, as the table shows.

| Original item | True state before today | Now |
|---|---|---|
| Read current docs and goldens | Completed | Completed |
| Collect and challenge four investigations (interaction, ergonomics, swarm, feasibility) | **Partial.** All four returned and shaped the design. The reasons for accepting or declining were never written down, apart from the README's table of choices | Partial; superseded by this study where they overlap |
| Simulated engine, conversation, desk and swarm, decisions, shell commands, reader for real threads (6 items) | Completed | Completed |
| Real terminals at several sizes; idle cost; hostile text; independent review (4 items) | Completed in tmux on macOS. Terminal.app, Ghostty, phones, Linux and FreeBSD were not tested | Unchanged. **Deferred** |
| Short README | Completed | Completed |
| Craft: preserve the first prototype | Completed (`prototype/tui-first`) | Completed |
| Craft: delegate four hands-on investigations | **Partial.** All four returned, 790 to 1,030 words each, and were read. One of them inspected pictures and code only and did not run the prototype | Completed by section 2 |
| Craft: challenge findings, decide what matters | **Partial.** Visible only as code changes; no synthesis reached the owner | Completed by sections 4 to 6 |
| Craft: demonstrate justified changes | Completed (list below) | Completed |
| Craft: re-verify, save shots, hand over | **Partial.** The handover omitted the study, and nine drawing sheets had not been saved | Completed |
| Craft: Gossamer | Completed | Completed. One broken promise found (section 4) |

**What became of the earlier findings**

- **Adopted:** a legible orange on white; "writing" instead of "thinking" once words arrive; "still waiting for a reply, nothing since 13:38" after ten seconds; Enter on the empty opening screen goes on with the last conversation; `/model` as a list; Ctrl-N names where it leads; answers count only where the question stands; `/find` while typing, reaching turns, workers, files and lines; most of the reworded sentences.
- **Declined, with a reason:** sorting the desk by urgency. Section 2.7 supports that decision.
- **Lost without a word:** help that depends on where you are; a plain statement for groups of dots; pacing of streamed text by lines.

**The subjects you named**

| Subject | Before today | Now |
|---|---|---|
| Claude Code and Clawd | Partial. The earlier study cited an unofficial reconstruction of the source, so its frame timings are **not used here** | Completed from official pages, the changelog and issues |
| Codex | Partial (one study, plus the architecture review of 2026-12-21) | Completed from source |
| Fastfetch, ASCII art | Partial: run once | Completed from source, and run |
| Charm | Partial: spinner speeds only | Completed for seven repositories |
| bat, fzf, yazi, lnav, Starship, k9s, tmux | Partial: documentation or one mechanism each | Completed from source |
| jjui, fx, Helix, btop, htop, fish, Posting, glow | **Untouched** | Completed from source |
| mutt | **Untouched** | Completed from the source of NeoMutt, its living descendant. The original's source was not read |
| BSD utilities | **Untouched** | Completed for SIGINFO and `less`. **Deferred:** `top`, `systat` and the rest |
| Calm Technology | Partial: read by one delegate | Completed from the paper |
| TempleOS and DolDoc | **Untouched as research.** The prototype had taken up the idea of living pages, which is not the same | Completed from source and Davis's own documents |
| Spatial memory, local-first, attention | **Untouched** | Completed from primary papers and essays |
| Personality against decoration; how software matures | **Untouched** | Completed |
| Lazygit, Atuin, Television, Broot, Zellij, VisiData, Nushell, Micro, delta (first brief) | Atuin partial, delta run; the rest untouched | **Deferred.** The programs above answered the same questions |

**Limits.** Only programs already on this Mac were run (bat, fastfetch, less, top, dd, vim, git, tmux). The others were read, not used: nothing was installed. Source shows what a program does, not how it feels after a month. Most design conclusions are therefore judgments, and are labelled so.

---

## 2. The investigations

### 2.1 Reading: bat, fx, glow, Posting, less

**bat** asks one question, "is the output a terminal?", and lets the answer decide five things at once: paging, frame, wrapping, colour and whether to query the background colour (*source*: `src/bin/bat/app.rs:302-426`, `src/theme.rs:265`). In a pipe it becomes `cat`, and a closed pipe counts as success (`src/error.rs:80`). Below a minimum width it drops its whole side panel instead of squeezing it (`src/printer.rs:303`). *Observed:* the frame costs four rows, and at 100 columns it breaks a word in the middle.

**fx** shows JSON while still reading it (`reload.go:70`). Folding selects the folded node and records the jump (`main.go:1082`), and the full path of the cursor stands in the last row (`view.go:195`). A search stops at any key (`main.go:474`). Its status row counts bytes instead of columns, so a Chinese file name pushes it off the screen (`utils.go:123`).

**glow** by default caps text at 120 columns with a margin of 2 (`main.go:214`, `glamour/styles/dark.json:6`) and has a real style for pipes instead of a stripped one (`main.go:202`). In its automatic mode it assumes a dark terminal for Markdown (`utils/utils.go:94`), and its pager cuts long code lines without saying so (`ui/pager.go:633`).

**Posting** has a jump mode: one key puts a letter on every field, a second key goes there, Esc returns you to where you were (`src/posting/jump_overlay.py:49-66`, `app.py:1210-1230`). F1 explains only the field you are in (`help_screen.py:133`). Its author documented work to bring the start from [about 580 ms to 360 to 390 ms](https://darren.codes/posts/python-startup-time/).

**less** still sets the standard. `''` returns to where you were before the last *large* movement. `&pattern` hides lines that do not match, and then keeps `&` in the prompt "as a reminder that some lines in the file may be hidden" (*observed*, and in its manual). A view that leaves something out says so for as long as it does.

*Judgment.* Good readers separate three things: where you are, what is hidden, and how to get back. Decoration is what they lose first when space runs short.

### 2.2 Keys: Helix, fish, fzf

**Helix** builds its hints from the key table itself (`helix-term/src/keymap.rs:57`), so they cannot be out of date, and shows them only while a key sequence is open (`ui/editor.rs:973`). Its preview appears only above 72 columns or 36 rows (`ui/picker.rs:59`), and says `<File too large to preview>` instead of staying empty (`ui/picker.rs:128`). The [vision document](https://github.com/helix-editor/helix/blob/master/docs/vision.md) says no in advance: "Don't try to be everything for everyone."

**fish** suggests from history but checks each suggestion against the world first: the folder must exist, the command must exist, paths that used to be valid must still be (`src/highlight/highlight.rs:380-404`). All of it runs beside the typing, and an answer to an outdated question is dropped (`src/reader/reader.rs:5562`). A mistyped command is red before Enter. Its [design document](https://fishshell.com/docs/current/design.html) holds the best sentence in this study on slowness: bad performance "trains users to recognize and route around slow use cases." It also says "Configurability is the root of all evil", and then honestly gives the example where fish had to give in.

**fzf** drops a running search the moment you type (`src/core.go:588`), shows progress only after 200 ms (`src/constants.go:37`) and lets new input collect for up to 100 ms before it redraws (`src/constants.go:12`). With tracking on, the marked item stays marked as the list grows (`src/terminal.go:2110`). The price of many options shows: some are rejected in combination, others silently reordered (`src/options.go:3686`, `:3857`).

### 2.3 Finding your way: jjui, k9s, yazi, lnav

**jjui** remembers the selected *change*, not the row. If the change is not loaded yet, it goes looking for it. When more rows arrive, it leaves the view alone, because "recentering would undo the user's scrolling" (`internal/ui/revisions/revisions.go:825-852`). A preview starts 50 ms after you stop moving and is cancelled if you go on. Successful commands disappear by themselves; failures stay (`internal/ui/flash/flash.go:111`).

**k9s** does the opposite: after each refresh it selects the same row *number* (`internal/ui/select_table.go:114`), so the cursor can come to rest on another resource. Its header takes seven rows unless you hide it. A plugin's confirmation prints the exact command (`internal/view/actions.go:263`).

**yazi** cancels a preview when you scroll on, and otherwise waits until it knows the file type "to avoid flickering" (`yazi-core/src/tab/preview_mut.rs:35-55`). It prepares only the pages before, at and after the cursor.

**lnav** contains the most considerate comments of all (`src/bottom_status_source.cc:309-327`): progress appears after 1 s, in a field of fixed width so that nothing beside it moves, and the activity mark stays 2 s because otherwise "the indicator would flicker on and off". Its help is a Markdown page whose example commands can be run. That is DolDoc in another place, and safe there only because the page comes from lnav itself.

### 2.4 Staying steady: btop, htop, mutt, tmux

**htop** delays sorting while you navigate (`ScreenManager.c:138`, `:474`) and follows a process by its number. With an option that is off by default, a process that has ended stays for a few seconds as a dead row instead of vanishing (`Table.c:503`).

**NeoMutt** continues mutt, which is 31 years old. After new mail or a new sort order, the cursor returns to the same *message* (`index/dlg_index.c:585`). The help line is made from the keys as currently bound (`helpbar/helpbar.c:92`). Deleting only marks; `sync-mailbox` commits. Mutt's own [motto](http://www.mutt.org/), "All mail clients suck. This one just sucks less.", is a promise a program can keep.

**tmux** treats the terminal as a cache. If a client is too slow, tmux throws the queued output away and repaints from what it knows (`tty.c:80-82`, `:234`). The viewer loses frames, never truth. Every binding can carry a sentence of explanation, and `?` lists those sentences instead of command names (`cmd-list-keys.c:210`).

**btop** is the beautiful one. The beauty has a structure: the gradient follows the value, the highlighted letter in a title is the key, each colour belongs to one box. When the window is too small it gives the size it has and the size it needs, and marks the wrong one red (`src/btop.cpp:163-170`). The rest is ornament, and well-made ornament.

### 2.5 BSD: answer when asked

*Observed:* press Ctrl-T while `dd` runs on this Mac:

```
load: 1.77  cmd: dd 53207 running 0.01u 0.99s
44187+0 records in
44187+0 records out
46333427712 bytes transferred in 1.005926 secs (46060473347 bytes/sec)
```

The first line comes from the kernel, the others from `dd`. FreeBSD's `cp`, `dd`, `sleep` and `ping` all handle it (`bin/cp/cp.c:200`, `bin/dd/misc.c:129`, `sbin/ping/ping.c:852`). Even `sleep` tells you how much is left (`bin/sleep/sleep.c:118`). It costs nothing until you ask, needs no progress bar and no option. The kernel also chooses the one process worth mentioning, by documented rules (`sys/kern/tty_info.c:67-80`).

*Judgment.* This is Calm Technology without the name. I know no better answer to "is it still working?".

### 2.6 TempleOS and DolDoc

Terry Davis wrote TempleOS alone. His charter caps it at 100,000 lines, comments included, so that users "should see the light at the end of the tunnel" (`Doc/Charter.DD:32-34`). His illness and beliefs run through the documents. The engineering ideas stand on their own.

- **One kind of document.** "One editor/word processor/browser for the command-line window, source code, documentation browser, dialog forms" (`Doc/Strategy.DD:47`). A listing in the shell *is* the file manager, because every name in it opens.
- **Links say what to look for, not only where.** Besides file and line there is `FF:file,text:occurrence`, a search made when you follow the link (`Adam/DolDoc/DocLink.HC:7-8`). Davis used this form throughout his own documentation.
- **He checked his links.** `LinkChk` goes through the documentation and tests every one. For links by line number the code admits: "We don't check line number" (`DocLink.HC:313`). It only sees that the file exists. *Judgment:* **a bare line number gives a checker nothing to compare. A piece of text does.**
- **The source is one key away.** Ctrl-T switches any document between its living form and its plain text.
- **Numbers in the documentation are looked up**, among them the current line count in the charter.
- **What not to take:** a document may contain macros that run code when used. TempleOS had no networking, and Davis compared it to a motorcycle: "if you lean-over too far, a motorcycle will crash." Skein shows text written by a model that reads the internet.

Rob Pike's **[Acme](https://9p.io/sys/doc/acme/acme.html)** reached the same place from another side. One button means "look": on a file name it opens the file, on `dat.h:27` it goes there, on any other word it searches the current window. An address may also be a pattern. Pike's aim was an interface that "should almost not be felt at all".

You wrote that Skein reminds you of Acme, DolDoc, a debugger's source browser and a mail reader with one set of navigation conventions. I think that is accurate, and it names the asset worth protecting: **→ means "look closer" everywhere, and ← means "back".** Three of the four also have an answer to a source that has changed. DolDoc and Acme can address by text. Debuggers have long warned, "Source file is more recent than executable." Skein does neither yet.

### 2.7 Spatial memory

- With 27 people, Findlater and McGrenere compared three menus with four favoured items on top. The one whose favourites were chosen well in advance and never changed was **significantly faster** than the one that rearranged itself by use. Most people preferred the one they could arrange *themselves* ([CHI 2004](https://www.cs.ubc.ca/labs/edapt/papers/findlater2004.pdf)).
- Siracusa's two rules for the old Finder: **coherence**, one window is one folder, and **stability**, things "go where you move them, stay where you put them" ([Ars Technica, 2003](https://arstechnica.com/gadgets/2003/04/finder/)).
- Spatial memory is approximate: people remember the neighbourhood and need landmarks for the rest ([Nielsen Norman Group](https://www.nngroup.com/articles/spatial-memory/)).

*Judgment.* This supports the desk's fixed order, its colours as landmarks, and naming what is urgent at the top without moving it. It is evidence about menus, not about forty assignments. That remains for the separate exercise.

### 2.8 Attention

- Weiser and Brown: a calm technology "will move easily from the periphery of our attention, to the center, and back", and "The individual, not the environment, must be in charge" of that movement ([1995](https://calmtech.com/papers/designing-calm-technology)). They add: "Not all technology need be calm."
- In a two-week field study of 27 people at Microsoft, those who turned to their mail after an alert took about 9½ minutes on average to come back to any of the programs they had left. Windows that stayed mostly visible were returned to sooner ([Iqbal and Horvitz, CHI 2007](http://erichorvitz.com/CHI_2007_Iqbal_Horvitz.pdf)). The spread is very wide, and the study observed; it did not test causes.
- [Mosh](https://mosh.org/mosh-paper.pdf) shows many typed letters before the server confirms them. On slow connections it **underlines them until it does**, "so the user doesn't become misled". Fast and honest at once, by means of one line.
- Git tells beginners what went wrong and, in the same message, how to switch that message off for good (`advice.*` in `git help config`). Help that knows how to leave.

### 2.9 Local-first and deterministic

The [seven ideals](https://www.inkandswitch.com/essay/local-first/) of Kleppmann and his co-authors, against Skein's design (*judgment*):

| Ideal | Skein |
|---|---|
| No spinners | Cannot hold for a remote model. Holds for everything else in the prototype |
| Not trapped on one device | Open. A copied thread needs `skein fork` |
| The network is optional | For reading, yes. For asking, no |
| Collaboration | Not a goal: one user |
| The long now | Partly. `skein export` writes JSON today; nobody has tested reading a thread without Skein |
| Security and privacy | Partly. Threads stay on the machine, but the provider receives every conversation |
| Ownership and control | Yes. The owner's copy is the real one |

Determinism has a visible side as well: the same thread drawn twice looks the same. The prototype tests this. Crush seeds its random animation for the same reason (`internal/ui/anim/anim.go`).

### 2.10 Delight: Charm, fastfetch, Starship, Codex, Claude Code

**Charm** treats defaults as the product. Its progress bar moves on a spring damped so that it never overshoots (`bubbles/progress/progress.go:51`), and its renderer stops ticking after half a second without change (`bubbletea/tea.go:1745`). The voice is in the prose ("Your new coding bestie"). The errors are plain ("could not render file"). *Judgment:* that split is much of why it feels like a person with manners.

**fastfetch** holds 545 logo entries, 78 of them small variants (*measured*). It puts the logo beside the facts only if 32 columns remain for them, and above them otherwise (`src/logo/logo.c:31`). It ran in 0.07 s here. Nobody needs the logo. It is the only line that is not data, and the one people show each other: a flag over their own machine.

**Starship** shows a module only when it applies, the duration only above two seconds (`src/configs/cmd_duration.rs:26`), and by default gives up on a tool after 500 ms. Outside its Vim modes, success and failure use the same sign in different colours, so the shape stays put. For readers who cannot tell green from red that is a weakness.

**Codex** paces streamed text in two gears: one line per tick, or everything at once when 8 lines are waiting or one is older than 120 ms, with a rule against switching back and forth (`codex-rs/tui/src/streaming/chunking.rs:85-116`). Its pets have layout manners: they ["cannot cover transcript text, composer input, approvals, or picker content"](https://github.com/openai/codex/pull/21206).

**Claude Code** is the best-documented experiment in personality there is, because its users write to it.

| What | What happened |
|---|---|
| Clawd on the start screen | Liked: ["a really fun touch"](https://github.com/anthropics/claude-code/issues/118873), wrote a user of the VS Code extension, who wished he would stay. Also ["what is that? Who is that? What it does?"](https://github.com/anthropics/claude-code/issues/8536): he was never introduced |
| Rotating words while waiting | The sharpest dispute. ["I cannot be the only one who hates the current overly creative progress messages"](https://github.com/anthropics/claude-code/issues/6814). Became a setting, later a switchable part |
| `/buddy`, a pet for April 1 | Removed about a week later. Its off switch ["works for only a few minutes then pops back up"](https://github.com/anthropics/claude-code/issues/42212), a user wrote. Returned in December as a seasonal feature that [sends a short excerpt of the session](https://code.claude.com/docs/en/buddy) so that it can comment |
| Moving parts | Fixes for "Reduce motion" recur over many versions of the [changelog](https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md): every new animation has to be taught again |

These are the voices of people who open issues, not a survey.

### 2.11 Personality or decoration?

Four cases mark the border.

- **Clippy.** Luke Swartz's thesis found him ["almost a textbook case of what not to do"](https://www.thecrimson.com/article/2005/4/28/what-not-to-do-with-a/): he offered help unasked and left people feeling out of control. The same study found users who thought him entertaining. The fault lay in his manners more than in his face.
- **`man` at half past midnight.** For six years `man`, called without a page at 00:30, printed "gimme gimme gimme", after the ABBA song. Then it broke somebody's automated tests, because `man -w` printed it too. The maintainer [took it out](https://unix.stackexchange.com/questions/405783/why-does-man-print-gimme-gimme-gimme-at-0030): "I'm glad that it made some people smile ... six years seems like a pretty good run." A joke belongs where only a person can meet it.
- **Mister Macintosh.** Steve Jobs wanted a little man who would appear in one of every thousand or two thousand menus, wave, and be gone. He never fitted into the ROM. The [hook for him](https://www.folklore.org/Mister_Macintosh.html) shipped anyway.
- **BoopSnoop.** Robin Sloan wrote a messaging app for his family of four. His yearly notes read: "I have changed literally nothing in the app, and it's glorious." He calls it [a home-cooked meal](https://www.robinsloan.com/notes/home-cooked-app/).

*Judgment,* as a test for anything playful. It is personality if all five hold:

1. It never asks for anything and never comments on you.
2. It never stands between you and the truth, a decision or an error.
3. It leaves when told, **and stays gone**.
4. It costs nothing while nothing happens.
5. Removing it would make somebody a little sad, and break nothing.

### 2.12 How software grows old well

*Judgment.* In the programs here that aged well, one habit recurs: **somebody wrote down what the program would not become**. fish has its laws, Helix its "Don't try to be everything for everyone", Davis his line limit, mutt its modest motto. Whether the habit caused the character I cannot show. Vim still opens with an invitation to help, and has `:smile`. Skein already has such documents (`I-17`, `ADR-0005`). What it does not have is one for the interface.

Craig Mod's image is the best I found: the longer software is around, the more elegant it should become. ["Smooth over like a river stone."](https://craigmod.com/essays/fast_software/)

---

## 3. Exceptional pieces of craftsmanship

| | What | Why it is exceptional |
|---|---|---|
| 1 | **FreeBSD: Ctrl-T** | Answers exactly when asked, costs nothing otherwise. Even `sleep` does it |
| 2 | **Crush: the permission question** (`internal/ui/dialog/permissions.go:171`, `dialog.go:102`) | A flagged request starts on Deny, "so that answering the prompt by reflex refuses". Keys are ignored until 425 ms of quiet, at most 1.5 s. One shortcut is "deliberately absent", with the reason. None of it shows in a screenshot |
| 3 | **fish: checked suggestions** | It would rather suggest nothing than something false |
| 4 | **DolDoc: links by text, and a program that tests them** | One person, working alone, and he still built the checker |
| 5 | **GDB: breakpoints that follow their line** ([manual](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Breakpoints.html); an option you switch on) | Remembers the lines around the breakpoint, looks for them again, insists that a majority agree, and warns when they do not |
| 6 | **Mosh: the underline** | Speed without a lie |
| 7 | **htop and jjui: hands off** | The list waits for the person |
| 8 | **tmux: dropping frames** | When it cannot show everything, it shows the present and not a backlog |
| 9 | **lnav: one second, fifteen columns, two seconds** | Three constants, each with its reason beside it |
| 10 | **Git: advice that can be dismissed for good** | Teaches, then leaves |

---

## 4. Where Skein stands

### What it already has

| Quality | In the prototype |
|---|---|
| Answers cannot be given by accident | A number counts only where the whole question has been on the screen; a number and Enter in one burst are refused; no answer is preselected; words never grant anything |
| Selection by identity | The marked thing stays marked while the world changes. The error found in k9s is designed out |
| One convention for depth | → closer, ← back, in conversations, turns, outputs, source, workers and questions |
| Honest waiting | The clock time of the last sign of life, and after ten seconds "still waiting" |
| Quiet when idle | 0.0 wakeups per second in a conversation where nothing happens, and once Gossamer sleeps; 0.5 on the opening screen while she is awake (measured for the prototype's README) |
| Good manners in a shell | Pipes, exit codes, plain text and JSON behaved in every case tried here |
| Finished text never changes | "Ink dries" gives the terminal's own search, selection and scrollback back to the reader |

**Gossamer, Frank and Wayne** pass four of the five tests in 2.11. They say nothing, ask nothing, never stand beside a question, and sleep at no cost. Typing during Gossamer's entrance works (*observed*). Gossamer fits beside Acme and mail readers for a simple reason: what she does follows from what is true, and she never claims to say more than that. The dogs have no purpose, and the program says so.

### Surface by surface

| Surface | Holds up | Falls short |
|---|---|---|
| **Desk** | Fixed order, colours as landmarks, what needs you named on top and already selected. The air between rows goes first when space is short | Two lines for each assignment, three with air: seven fill 21 rows. Whether that carries forty is the separate exercise |
| **Pager** (turns, outputs, source) | Like `less`, it says how much lies above and below, and that a file is shown "as it is now" | Finding A. `/find` puts the file you named last |
| **Authorization** | What it can do now, what it wants, what cannot be undone, what each answer gives and until when. The strongest surface | Nothing found in this study. It was not attacked again; the earlier safety review stands |
| **Workers** | Questions first, workers second. Trouble on top. Shared sources are drawn, which I saw nowhere else | Finding B |
| **Documents and navigation** | From an answer to the source, to the line, to every turn where it came up, and back the same way | Finding A, and help that ignores where you are (D) |
| **Gossamer, Frank and Wayne** | Above | Finding C |

### Where it falls short

**A. A source reference can point at the wrong line and vouch for it.** *Observed*, in `7-study-05`. An answer cites `src/exec.rs:301`, where `exec` is refused outside macOS. I inserted seven lines at the top of a copy of the file and followed the link. Skein opened line 301, by then an unrelated call, marked it as the cited line, and → confirmed: "`src/exec.rs:301` came up once". The heading does say "as it is now". Nothing on the page says that this may no longer be the line that was meant.

*Measured* over the 90 first-parent commits of `main`, for every line of `src/*.rs` longer than 8 characters:

| | After 1 commit | After 10 commits |
|---|---:|---:|
| The number still shows the same text | 91.9% | 52.4% |
| The text has moved, and a neighbouring line agrees | 7.0% | 36.1% |
| Text or file is gone, or it cannot be decided | 1.1% | 11.5% |

Every line counts equally here, whether or not anybody would cite it, and ten commits can be a single day in this repository.

**Skein already holds the evidence.** The journal records for each command "exactly what the model is shown" (`src/journal.rs:95`). So a reference can be checked twice: is it still there, and **was the model ever shown it?**

**Corrected the same day** by the [reference experiment](2026-12-23-reference-experiment.md): the figures in the next paragraph are wrong. They compared line numbers without checking the file. Right is: 4 of 106 references, 49 of 1,044 lines, and 38 of the 44 lines never shown.

The second question is lesson L-24, and it is not a rare case. The four real threads kept from M1 contain 65 references. The first and last line of every one had appeared in earlier output. Counting every line in between, **3 of the 65 cover lines the model was never shown**, 23 of 608 lines (*measured*, one model, matched by line number). One names 44 lines, of which 17 were never on any screen. Such a reference can still be right, but it claims more than was read, and nothing tells the owner. In most cases the file name stands only in the command and not in the output, so a check needs both.

**B. Large groups are drawn as dots.** *Observed* in `7-study-06`, with 400 pretend workers.

- People recognize up to four things at a glance. From five on they count, slowly and with errors ([Trick and Pylyshyn, 1993](https://pubmed.ncbi.nlm.nih.gov/8473843)). The prototype prints a number only when the dots no longer fit in their column. Fourteen dots stand there without one.
- **The count that matters is not workers but sources.** Fourteen workers who read the same page are one witness. The prototype ties such answers together, but compares only the *first* source of each (`prototype/tui/src/view.rs`, `answers`). Two workers who share their second source look independent. That is the kind of false impression Skein exists to avoid.
- **The flock is wrong at scale.** Its rule is one bird for each worker at work. In a window 100 columns wide it stops at 80 while 247 are working, without saying so, and takes six rows above the failures.
- Expansion works as you described: it names every worker. At 400 that made one list of about 100 names.

**C. `/goose` breaks its word.** It says: "Enter sends Gossamer away until you call her." At the next start she is back (*observed*). The same broken promise drew the complaints about `/buddy`.

**D. Help is one long page.** `?` lists everything, 40 lines and more, wherever you are. jjui, Helix, mutt and Posting show what works *here*. The prototype already computes the right hint for its bottom line.

**E. Small things.** A mistyped name gets a correct but unhelpful answer (`nothing here is called "exec-limt"`). `/find spawn` lists `src/spawn.rs` last. The hint line breaks in the middle of "? help", at 100 columns too. At 60 columns a time can fall onto a line of its own. Esc clears a half-typed command but leaves the page if the text is ordinary. The system's Reduce Motion setting is not read.

**Not judged:** how it feels after a month, in Terminal.app or Ghostty, on a phone, or with a screen reader. And the desk with forty assignments: that is the separate exercise, and nothing here should be read as its result.

---

## 5. Possible improvements

In order of value. Sizes are estimates. Each stands alone, and none is authorized. **Borrowed** nearly as they are: 5 (Git), 6 (BSD), 8 (the system's own setting). **Adapted:** 1 (DolDoc, GDB), 2 (the counting research), 4 (jjui, Helix, Posting), 7 (bat, fastfetch), 9 (fish, Helix). 3 is only a repair. **Avoided:** section 6.

| | Improvement | Why | Size | Price |
|---|---|---|---|---|
| **1** | **References that know what they rest on** (below) | The only finding that touches correctness | 150 to 250 lines | Reads common numbered output (`rg -n`, `nl`); for anything else it must say "cannot tell" |
| **2** | **Numbers first, and count sources** (below) | Agreement must not look stronger than it is | Smaller than today's code | Loses some of the pleasure of the dots |
| **3** | **`/goose` stays gone** | A promise is a promise | A few lines and one stored setting | The interface's first setting; it needs a home |
| **4** | **`?` begins with what works here** | Learning in place | 40 to 60 lines, made from the existing hints | The page differs from place to place |
| **5** | **"Did you mean exec-limit?"** for names and commands | Kindness at the moment of failure. Never runs the guess | About 25 lines | None worth naming |
| **6** | **Ctrl-T in the shell**: one line of status from `skein ask`, and from `watch` if it is ever built | The BSD answer to "is it alive?", at no idle cost | About 20 lines | macOS and FreeBSD; Linux has no such signal |
| **7** | **The hint line sheds, never breaks** | Programs that behave well when narrow decide what goes first: bat drops its panel, fastfetch moves its logo out of the way | About 15 lines | Something is not shown |
| **8** | **Honour Reduce Motion** | It is the owner's setting, already made | Small, but differs per system | One more thing to test for each animation |
| **9** | **A page on what the interface will not become** | How character survives growth (2.12) | One page | Binds us |

### 1. References that know what they rest on

When a reference is followed, compare the file with the recorded output and say one of five things:

| State | What the page says | What it does |
|---|---|---|
| Same text at the same line | nothing | Opens there |
| Same text elsewhere, neighbours agree | `was line 301 at 13:33` | Opens at the new place |
| The text has changed or is gone | `changed since 13:33` | Shows **what the model saw**; → goes to the file as it is now |
| The model was never shown it, or only part of it | `38 of these 44 lines were never shown to it` | Opens there, and marks only what was shown |
| Cannot be decided | `cannot tell whether this is the same line` | Opens at the number, marks nothing |

- **Prefer "cannot tell" to a guess.** Hypothesis can attach a note to a similar sentence elsewhere, and a former maintainer defends this as [a trade between precision and recall](https://github.com/hypothesis/client/issues/7571). On a web page that is reasonable. For evidence, the wrong line is worse than none. GDB's rule, that the surrounding lines must agree, is the better model.
- **Why not the Git revision?** Work happens in files that are not committed, and a revision says what the file was, not what the model read. The recorded output says exactly that. A revision could be added as a convenience.
- **What it does not prove:** that the line *supports* the claim. Unchanged text can still be misread.
- **Smallest experiment:** replay the four M1 threads against today's `main`, count the five states, and check each by hand. If more than about one in ten is "cannot tell", the reading of command output is too weak, and a dedicated way to read files would be the better road.
- **"Where this came up" needs the same comparison,** or it goes on vouching for the wrong line.

### 2. Numbers first, and count sources

```
  2  Would it get us through the coldest week without backup heat?
     16  only a cold-climate model    from 9 sources
     14  yes                          from 14 sources
      6  no                           from 6 sources
     64  no answer yet                2 failed
```

- The number always comes first. The numbers above only illustrate the form.
- Group workers by *any* shared source. The page still names the source most of them rest on.
- Dots only while a whole question has few workers. The evidence says four at a glance; I would try eight, because each dot also shows a state.
- **Identities stay one key away,** as today, with failures and doubts first. In a list of a hundred names, today's `/find` can locate a worker, but it searches everything and not only that list.
- The flock appears when it can be complete, and otherwise not at all.
- Sources are what a worker *says* it used. "From 9 sources" must never read as "confirmed 9 times".

---

## 6. Interesting, and better left unbuilt

| Idea | From | Why not |
|---|---|---|
| Links that run something | DolDoc, lnav | The text comes from a model. "A link can only show" is worth more than any convenience |
| Rotating funny words while waiting | Claude Code | The first thing to wear out, and it covers the one fact you want |
| A companion that comments | `/buddy` | It costs inference nobody asked for (`I-3`) and attention nobody offered |
| Feeding, levels, streaks | Games | Turns affection into duty |
| The cat | This project | The owner chose his dogs. She is kept in `art-9` |
| More animals, more poses | This project | Three characters are company, more are a feature |
| Springs, shimmer, gradients | Charm, Codex | Need a steady frame rate. Gossamer moves on events and can sleep |
| Sorting by urgency | Alarm systems | Contradicts 2.7. Revisit only if the desk exercise shows people missing things |
| Letters on every target | Posting, Helix | Excellent for forms. Skein has few targets per page, and letters are for talking |
| Pop-up key menus, vim modes | Helix, yazi | "No letter is ever a command" removes the problem they solve |
| Preview panes, breadcrumbs, tabs | yazi, k9s, lnav | Each is a second place to look. ← already knows the way |
| SQL over threads | lnav | Splendid. `skein export` and `jq` do it from outside, where it belongs (`ADR-0005`) |
| Themes | btop, Posting | fish's argument: the terminal knows the colours. One palette, legible on both grounds |
| Suggesting the owner's next sentence | fish, applied to prose | Needs a model call per turn, and puts words in his mouth |
| A summary written on his return | Many | Costs a request and can be wrong. The report from recorded events is enough |
| High-resolution pictures | Codex, yazi | Terminal-dependent. Half-blocks, with the ASCII form as a fallback, reach further and have more charm |
| Mister Macintosh | Jobs, 1982 | The most tempting one. Rare events that mean nothing are lovely, but in a program whose promise is that everything on the screen is true, "did I just see that?" is the wrong question |

---

## 7. Sources and method

**Method.** Five delegates read 25 repositories under one rule: every claim about code needs a file, a line and the exact words. A script then compared all 667 quotations with the files, and all matched. Of 47 quotations from the web, 38 were confirmed by script; the other nine lie deep in two long pages, and the ones used here were checked by search in the originals. A matching quotation proves that the words are there, not that the reading is right, so I re-read the code behind the claims that carry weight. One delegate's claim was corrected: the version it gave for Clawd's first appearance rests on a user's comment, and earlier comments already mention him in the terminal. DolDoc, the BSD tools, the literature, the measurements and the use of the prototype are my own work.

**Independent review.** A reviewer who had not taken part checked 62 code references, 27 quotations, the measurements and section 4, and failed the first version with 20 findings. The most important: the citation count had looked only at the ends of each range, and one picture showed the wrong screen. All 20 were dealt with in this version. The corrected version was not reviewed a second time.

**Revisions.** jjui `ecab8ae`, k9s `01a9d87`, yazi `cc02615`, lnav `0d6dd5e`, bat `61398f0`, fx `7621f0f`, glow `6ede681`, glamour `aa472bc`, posting `0ce7d88`, helix `ffcec2e`, fish-shell `f3a3842`, fzf `9438a91`, btop `d6bc536`, htop `069c4dd`, neomutt `3a37fd8`, tmux `f1cad95`, bubbletea `5fa6015`, bubbles `e209d47`, lipgloss `86d5f7a`, harmonica `0ff76e4`, gum `b4a8ece`, crush `815e019`, fastfetch `82f0575`, starship `05a25d1`, codex `4681928`, TempleOS `c26482b` (archive), freebsd-src `be7ed46`.

**Not reached.** Swartz's thesis itself (the site refused; a newspaper report was used), and the ACM pages (the authors' copies were used). Claude Code is closed: nothing here rests on reconstructed source.

**The drift measurement** compares each first-parent commit on `main` with the one 1 or 10 later: 289,449 and 240,297 line comparisons. "Neighbour agrees" means that at least one of the two lines above or below has the same text, and that no other place fits equally well.
