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

**What it cannot show:** that a line supports the claim made about it; how other models cite; how other commands print; other languages than Rust and Markdown.
