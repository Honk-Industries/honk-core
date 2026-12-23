# Source references: what is measured, and what counts as a pass

Written on 2026-12-23, before the first run. Approved by the owner as an offline experiment; no product change follows from it by itself. No model, no network, no spending.

**Question.** When a reference like `src/exec.rs:301` is followed later, can Skein tell from its own record whether that is still the line that was meant, and whether the model was ever shown it?

**Material.** The four real threads of M1. Two are about this repository at `ef97e40`, two about a private diagnostic log that is not published and has not changed. Nothing from that log may appear in the results. The study of 2026-12-23 counted 65 references in them; a different count here must be explained.

**Evidence.** Only lines whose file and number are certain from the command and its output: `nl -ba`, with or without `sed -n`, and `rg -n` or `grep -n`. The lines on both sides of a cut are not counted as shown. Every shown line is compared with the file as it was. If they do not agree, the reading is wrong and the run is void.

**Three rules are compared.**

| Rule | Opens at |
|---|---|
| Number | The number, as the prototype does today |
| Text | The nearest place with the same text |
| Text and neighbours | The one place with the same text that the most neighbours vouch for. Up to two shown lines of more than 8 characters on each side, at most 6 lines away. If neighbours were shown, at least one must agree. A tie, or fewer than two telling lines in all, gives "cannot tell" |

**Truth does not come from the rules.** In the history it is Git's comparison, commit by commit. For changes made on purpose it is known by construction. Where a rule and Git disagree, a person reads the place, and both counts are given: before and after reading.

**Three tests.**

1. The references about this repository, against every version of `main`. Versions before `ef97e40` count too, but are named separately, because nobody follows a reference into the past.
2. All references against twelve changes made on purpose, 20 random draws each: shifted, edited, deleted, moved, copied. Their frequencies are invented, so only the result for each kind means anything, never a total.
3. Any lines of `src/*.rs`, 1 and 10 commits later, as if the whole file had been shown. Four threads are too few to find rare mistakes.

**A wrong place is worse than no answer.** The two are never added up into one score.

| | Pass, for "text and neighbours" |
|---|---|
| Wrong places in test 1, later versions | 0 |
| Wrong places in test 3, after reading | At most 1 in 1,000 |
| "Cannot tell" in test 1, today | At most 1 in 10, as the study proposed |
| Partly shown references | All found, with the number of lines never shown |

**Expected to fail, and to be reported as such:** a passage copied together with its surroundings, whose original is then edited. The text alone cannot tell the copy from the original.

## Round two, written after round one and before its own first run

Round one: "text and neighbours" put no real reference in a wrong place, but failed the mark of test 3. After reading, 131 of 65,210 were wrong, 2.0 in 1,000. Of these, 86 were bare braces or blank lines, 45 had words. Two causes: a line that names nothing, and one agreeing neighbour against several that do not.

**Fourth rule, "most neighbours".** As before, but a reference without a single word in it gives "cannot tell", and more than half of the neighbours that were shown must agree.

It was made from the mistakes of round one, so those numbers do not test it. It is tested on:

1. This repository, from other starting commits (2, 7, 12 and so on, instead of 0, 5, 10).
2. The Go files of `idursun/jjui` at `ecab8ae`, which neither the rule nor its author has been fitted to.

The marks stay as they are. There is no round three: if it fails, that is the result.

## Repairs after the independent review

No rule and no mark was changed, so this is not a round three. The program was made to do what this page says: it stops when the evidence does not agree with the files, and a reference without a word always gives "cannot tell", also when its text is gone. File names are compared in one form, a command that changes the folder is not trusted, and a file may end without a line break. Everything was run again.

"Right place" is judged by the lines that were shown. An edit in a line that was never shown goes unnoticed by every rule, and is counted in a row of its own.

**What it cannot show:** that a line supports the claim made about it; how other models cite; how other commands print; other languages than Rust and Markdown.
