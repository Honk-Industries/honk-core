# Can a source reference know what it rests on?

2026-12-23. Offline, no model, no spending. Approved by the owner as an experiment; it changes no product code. The rules and pass marks were committed before each run: [`PROTOCOL.md`](../bench/references/PROTOCOL.md). Numbers, every reference (the private ones without their file name) and every reading: [`results-2026-12-23.json`](../bench/references/results-2026-12-23.json).

## In short

**Yes, for the way these threads read files, and only with a rule that is allowed to say "cannot tell".**

- **Today's way fails on real threads.** Of 28 references to this repository, 12 already show the wrong lines on `main`. One commit was enough: `bd2148b`, 12 lines added in three files under `src/`.
- **Following the text finds all 28,** with no wrong place and no "cannot tell".
- **The rule from the study was not good enough.** On lines picked at large it opened a wrong place 2.0 times in 1,000; the mark was 1. A stricter rule, fixed before its test on data it had not seen, gave 0.2.
- **Four references cover lines the model was never shown.** The study said three, and got the worst one wrong. See the correction below.

## The three questions

### Do real references survive?

| 28 references, on `main` today | Right place | Wrong place | Cannot tell |
|---|---:|---:|---:|
| By number, as in the prototype | 16 | **12** | 0 |
| By text, nearest match | 28 | 0 | 0 |
| By text and neighbours (the study's rule) | 28 | 0 | 0 |
| By text and most neighbours (round two) | 28 | 0 | 0 |

The other 78 references are to the private log, which has not changed. Every rule leaves them where they are.

This is weaker than it looks. Only three of the six cited files have changed since, and the source files once each. Going back through older versions gives 1,358 more comparisons: 569 right, 690 rightly called changed, 99 "cannot tell", none wrong. Nobody follows a reference into the past, so that is a check of the mechanism and not of use.

### How often is a match false?

Four threads cannot show rare mistakes. So the same rules were tried on any 1, 3 or 8 lines of every changed file, 1 and 10 commits later. Where rule and Git disagreed, the place was read.

| | Comparisons | Disagree with Git | Wrong after reading | Per 1,000 |
|---|---:|---:|---:|---:|
| Round one, the study's rule, this repository | 65,210 | 307 | 131 | **2.0, fails** |
| Round two, stricter, this repository, other commits | 76,060 | 84 | 17 | **0.2, passes** |
| Round two, stricter, `idursun/jjui` (Go) | 395,338 | 418 | 92 | **0.2, passes** |

- **The independent reviewer reads three more as wrong in round one,** 134 in all: a comment that stayed with the code when its function was renamed. The mark is missed either way.
- **What went wrong in round one:** 86 of the 131 were a bare brace or a blank line. The other 45 were phrases that code repeats, such as `if rc == 0 {`, followed from a file lock into a sync function because one neighbour happened to agree.
- **What the stricter rule adds:** the cited text must contain a word, and more than half of the neighbours must agree.
- **Its price:** for single lines with words, ten commits later in this repository, 5.5% "cannot tell"; for three lines 4.4%, for eight 3.0%. A bare brace is never placed, which is right.
- **Most disagreements are Git's way of describing a change,** not errors: a passage moved, or was removed and put back.
- The comparisons overlap and share their history. They are not that many independent trials.

### What happens in the hard cases?

Changes made on purpose to all 106 references, 20 draws each, by the stricter rule. How often such changes happen in life is unknown, so there is no total.

| Change | Result |
|---|---|
| Lines added above, or ten edits elsewhere | Always found |
| A cited line that was shown edited, a line added inside, or all deleted | Always "changed" |
| A cited line that was **never shown** edited | The place is found, **the edit goes unnoticed** |
| Both neighbours on each side rewritten | 92% "cannot tell", otherwise right |
| Moved elsewhere alone | 99% "cannot tell", otherwise right |
| Copied with its surroundings | Always "cannot tell" |
| Copied alone, then the original edited | 99% "cannot tell", **1% wrong** |
| Copied with its surroundings, then the original edited | **Always wrong**, as expected |

The last row cannot be repaired. The text that was shown stands there, word for word, in its old surroundings; only the history of the file knows that it is a copy. So a page should say "the same text is now at line 308", and not "this is the line".

## Lines the model was never shown

102 of the 106 references rest wholly on recorded output. Four do not:

| Reference | Lines | Never shown |
|---|---:|---:|
| `src/journal.rs:33-76` | 44 | **38** |
| `src/journal.rs:407-413` | 7 | 5 |
| Private log, two ranges in one answer | 16 and 12 | 3 and 3 |

Together 49 of 1,044 cited lines. The model may still be right about them: it had seen search hits inside the range. But the reference claims more than was read.

**Correction to the craft study.** It counted 3 references of 65 and 23 lines of 608, and said that 17 of the 44 lines were never shown. That count compared line numbers without the file: lines 53 to 76 of `src/ask.rs` passed for lines of `src/journal.rs`. It also said that the ends of every range had been shown; line 413 had not. And it took only the first range after each file name, once per thread, which is why it found 65 references and not the 106 counted here (91 without repeats).

## What follows for Skein

1. **Build it by the stricter rule** when the owner decides to. Four outcomes: here, moved from line N, changed since (show what the model saw), cannot tell. How many lines were never shown is a separate remark that must stand beside any of them: about those lines Skein cannot even say that they are unchanged.
2. **Say what was found, not what it means.** "The same text", never "verified".
3. **"Where this came up" needs the same rule,** or it goes on vouching for the wrong line.
4. **File and number must both be certain.** My own mistake above is the one a careless implementation would make.
5. **The weak part is reading commands.** All references here could be traced because the model chose `nl -ba`, `rg -n` and `grep -n`. Other commands would give "cannot tell". If that becomes common, a way to read files that records path and lines itself is better than a cleverer parser.

## Independent review

A reviewer who had not taken part repeated the runs, read all 84 verdicts of round two for this repository and agreed with each, and sampled 40 each of round one and jjui. The first verdict was FAIL. The program did not stop when its evidence was wrong, though the protocol says it must; it handled vanished braces differently from the written rule; file names were compared too simply; and the counts of unseen lines were not in the published results. All of that is repaired and everything was run again. No wrong place was added or removed; "cannot tell" replaced "changed" for some braces. A deliberately altered file now stops the run. The private threads were not shown to the reviewer.

## Limits

One model, four threads, two languages, one day's drift for the real references. I wrote the rules and also read the disagreements. The reviewer checked a part, as said above; most of the jjui verdicts are mine alone. They are stored one by one for anyone who wants to check. Whether a line supports the claim made about it was not looked at.

**To repeat:** `python3 bench/references/replay.py --exports DIR --files DIR`. The exports are private and not in this repository. The part on any lines needs none: `replay.py --any . c1a4574 src .rs 2`.
