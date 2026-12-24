# Independent reviews of the capability audit

Two reviewers who had not taken part, on 2026-12-23. **D:** design, GPT-6.3 Astra. **F:** facts and scripts, Mistral 5 Flash. Neither was given private sources. Both first verdicts were **FAIL**.

## First round

| | Severity | Finding | What was done |
|---|---|---|---|
| D1 | Blocker | A message is lost if the process dies before reading it; its sender waits for ever | **Right.** Shown: 12 of 900 lost. New rule 4 in ADR-0011, tested in `probe_inbox.py`: none lost |
| D2 | Blocker | Looking whether a process lives took the writer's lock | **Right.** Asked without a lock now, tested |
| D3 | Blocker | An older copy could bring back a withdrawn permission | **Right.** Giving and withdrawing move the anchor. Messages name their thread |
| D4 | Major | Answers are not tied to questions | **Right.** ADR-0011, rule 8 |
| D5 | Major | Pipeline against running work, `ssh` without a terminal, stopping | **Right.** Rules 2 and 9. How a stop reaches a request stays open and is said to be |
| D6 | Major | `ADR-0008` asks for a pipe, not for a parent | **Right.** The draft now supersedes one sentence only |
| D7 | Blocker | Separate arguments do not confine a program | **Right.** ADR-0012, rules 1 to 4. `ssh` as it is was a bad example |
| D8 | Blocker | A tool's name is not what it affects; a general fetch is not safe to repeat | **Right.** Today's rule stays unless the owner declares more. The example is a search now |
| D9 | Blocker | A helper started as a tool escapes its lead | **Right.** A helper is an effect of the core from M3, with 200 more lines. Review in M2 is started by the owner |
| D10 | Major | Folder locks miss folders inside each other | **Right.** Inventory and M2's test |
| D11 | Blocker | Reservations vanish with the lead | **Right.** Allowances on record, sum from the journals, ADR-0013 rules 1, 4 and 5 |
| D12 | Major | The replay does not prove the rule | **Right.** Called a comparison now, with its two simplifications. Added: prices learned from earlier requests |
| D13 | Major | `ADR-0008`'s placeholder is for unknown costs and asks for consent; plans need another rule | **Right.** Said so; rule 6 |
| D14 | Blocker | Removing `run` and the ledger loses `--no-store` and required tests | **Right.** Conditions in the report, section 8, and in Ground |
| D15 | Major | A shorter `HANDOFF.md` would lose live restrictions | **Right.** The opening stays |
| D16 | Major | Hermes Zero is `ADR-0004`'s control | **Right.** omp is one more arm |
| D17 | Major | Ground is argued too broadly | **Right.** Three groups, and only the first is called necessary. Order in the inventory corrected, the checker made stricter |
| D18 | Major | Acceptance criteria missing | **Mostly right.** Added for tools, handoff, workers and sources. Terms of a route are refused where a provider is known not to support them |
| D19 | Minor | Three inexact statements | **Right.** Every failure of `skein ask` ends with 1, but bare `skein` with 2 (report, "In short", 6); checking before claiming widens I-5 only, not I-6 (report, section 6); "Words grant nothing" is the prototype's wording, not the study's (same table) |
| F1 | Minor | The growth probe's default sizes were not those reported | **Right.** Changed |
| F2 | Major | "No way to refuse data collection" is too broad | **Right.** Holds for metered routes only |
| F3 | Minor | Lines to delete not reproducible | **Right.** `count_old.py`; 2,203 instead of about 2,150 |
| F4 | Minor | "28 need no new code" unexplained | **Right.** The rule is in the sentence, and the checker counts |
| F5 | Blocker | The budget rule should use the cached tokens actually reported | **Declined.** They are known only afterwards. The rule has to assume before sending that the earlier prompt is cached; where it was not, the request cost more, and the replay counts that as a miss. The wording was unclear and says this now |
| F6 | Major | The filter does not exclude the 229-minute turn | **Half right.** The wait was 229 minutes, its turn 244. The filter is right; the text was not |
| F7 | Major | Zero costs and repeated answers are miscounted | **Right in principle.** Requests and answers are counted separately now. The numbers did not change. Every cost row holds a zero |
| F8 | Minor | Percentiles not by nearest rank | **Right.** One median changed by 0.01 |
| F9 | Minor | Two outside statements too broad | **Right.** Corrected |
| F10 | Minor | Line numbers off by one | **Right.** Four corrected |
| F11 | Blocker | Private content | **Partly right.** The words of a message and the names of private programs are gone. Machine and tool names that this repository already publishes stay. The owner allowed the counts marked † on 2026-12-24 |

**Found by me while correcting:** under omp the middle number of children per lead is 1, not 8.

## Second round

Two fresh reviewers, same models, same rules. Both again **FAIL**. The fact reviewer ran the probe three times (0 lost) and built the first version again (12 of 900 lost). He confirmed F1 to F8, F10 and F11, and that declining F5 was right.

| | Severity | Finding | What was done |
|---|---|---|---|
| DV1 | Blocker | A fork carries a withdrawn permission along; the anchor protects only within one registry | **Right.** Permissions hold for one thread; the limit of `ADR-0010` is named |
| DV2 | Blocker | A command that can write into the thread's folder could speak as the owner | **Right.** No view can write there. A test in M2 |
| DV3 | Blocker | The sum depends on journals of workers that can be deleted | **Right.** An open worker counts with its whole allowance, and a missing journal counts as that |
| DV4 | Blocker | The lead's own requests were not counted | **Right.** One sum, each thing once: ADR-0013, rule 1 |
| DV5 | Major | A waiting message would start work again that was stopped on purpose | **Right.** The stop is on record. Tried, with a control that fails without the rule |
| DV6 | Major | An exception for hyphens contradicted the test in M2 | **Right.** No exception |
| DV7 | Major | I-9 and the inventory disagreed about repeating | **Right.** I-9 is written out whole and separates three cases |
| DV8 | Major | ADR-0012 replaces more of `ADR-0008` than it said | **Right.** Sections 1, 2, 3 and 6 named; no tool gets a provider's key |
| DV9 | Major | Piped input and files missing from I-20; a data policy could be found out too late | **Right.** Added; refused before sending unless support is established |
| DV10 | Major | Report, draft and inventory differed on Ground and on tests | **Right.** Made the same |
| DV11 | Major | Decision 6 turned a past share into a forecast; the cause of misses is not known | **Right.** Reworded, also in the script |
| DV12, FV2 | Major | Looking created a file | **Right.** The probe looks without creating, and tests it |
| FV1 | Major | Senders who cannot stay were promised too much | **Right.** Nothing is promised about when. Tried: none lost, about 810 of 900 heard only at the next start |
| FV3 | Minor | "First half" is per model | **Right.** Said so |
| FV4 | Minor | The checker would accept rows without a cost | **Right.** Stricter |
| FV5, FV6 | Minor | "Questions wait for ever" and "most" cloud budgets were too general; OpenCode's one second stands in `run.ts:52` | **Right.** Corrected (evidence, section 8) |

## Third round

One fresh reviewer (design model). **FAIL**, with four major and three minor findings. Most earlier corrections held.

| | Severity | Finding | What was done |
|---|---|---|---|
| T1 | Major | The stop can fall between the sender's look and his taking the lock | **Right.** Asked again under the lock. Tried at exactly that moment |
| T2 | Major | An unconfined tool could write thread state and read keys | **Right.** No tool runs without a view, and every view denies these. What a wide tool can still do is said |
| T3 | Major | Three wordings on repeating | **Right.** By itself only a safe reading tool; anything else when the owner says so. The exception to `ADR-0003` is named |
| T4 | Major | Nothing said that an allowance must fit into what is left | **Right.** My second version had lost that sentence. Known excess counts at once |
| T5 | Minor | Test of M3b differed | **Right.** Same in both |
| T6 | Minor | The script still explained the misses | **Right.** It only counts now |
| T7 | Minor | Network share is not a lower bound; 5.9 ms is not 5 | **Right.** Corrected |

## Last look

The third reviewer read each correction again, in three steps.

1. T1, T2, T5, T6 and T7 held. **FAIL** on T4: workers were forbidden to use allowances they already had, and an excess could be forgotten in a crash. One line on `ADR-0003` was still wrong (T3). All corrected.
2. **FAIL**: with a worker's journal gone for good, the assignment could never go on, against `I-19`. Corrected: the owner can close such a worker, and its allowance stays counted.
3. **PASS**: no blocker or major contradiction left in the rules on budgets. Everything else had held before.

The second fact reviewer then checked the final state: probe run again (0 lost, 0 doubled), the control without the check under the lock fails as it should, FV1 to FV6 hold. **PASS**, with one note on wording, taken over.

## Fourth round: models

The owner found that native Claude and most of model management were missing. **No reviewer had, and neither had I.** Two fresh reviewers read the addition (evidence, section 10; ADR-0014 and ADR-0015) and the throwaway build. Both **FAIL**.

| | Severity | Finding | What was done |
|---|---|---|---|
| MD1 | Blocker | Consent hung on a route's name; an edited file could redirect a thread | **Right.** Consent belongs to a recipient: address, provider, payer, data policy |
| MD2 | Blocker | Delegation did not say what flows back | **Right.** Three flows, each with its consent; what cannot be prevented is said |
| MD3, MF2 | Blocker | Computed costs were missing from the rules for budgets, and merged with settled ones | **Right.** I-7 and ADR-0013 name them; kept apart in the build too |
| MD4 | Major | A message cannot take back a revoked instruction | **Right.** Fresh thread offered, no silent going on |
| MD5 | Major | `:low` reset the tier; defaults could shift; forks carried choices along | **Right.** Fixed in the build. A fork keeps the choice of its origin on purpose, and says so |
| MD6 | Major | Thinking could go to another address with the same format | **Right.** Fixed, with a test |
| MD7 | Major | "Anything goes on this computer" let a local program forward it | **Right.** One rule everywhere |
| MD8 | Major | A reply from another tier could still have run its tool calls | **Right.** Nothing is run; the owner decides about the text |
| MD9 | Major | Cache marks, waiting and `ADR-0009` were not reconciled | **Right.** Named where they are replaced |
| MD10 | Major | One helper in M3 needs a budget too | **Right.** Rules of ADR-0013 for one worker move to M3; nobody takes over a worker |
| MF1 | Major | The build refused a tool call the documents allow | **Right.** Fixed, with a test |
| MF3 | Major | The match with published prices assumed the kind of cache | **Declined with evidence.** Every write is recorded as one for an hour; the script now insists on it |
| MF4 | Major | The table mixed today's Skein with the build | **Right.** It describes `main` only |
| MF5 | Major | Exact sums of his spending, against this audit's own promise | **Right, and my slip.** Removed; the checker looks for them |
| MF6 to MF9 | Minor | An output limit of zero; mislabelled counts; three statements too general; retention can be arranged | **Right.** Corrected |

At the second look five of the ten design corrections did not hold yet, and one table was wrong. **FAIL** again. Corrected: a route's name in a script is no consent to a changed recipient; the placeholder for unknown costs may rest on computed ones, said outright; the older effort field broke the next question; the cache is asked for and not assumed; a single helper needs the rule on setting aside as well. A third look found two sentences missing, for forks and for requests without a cache; both were added. The fourth look at the design: **PASS**, "at the design level", with the note that nothing has met a real provider. The facts passed at their third look: the checker agrees, 32 of 32 tests, line counts confirmed.

## Fifth round: the roadmap

**The owner** objected that the roadmap served the runtime and put the application last. He was right; section 7 of the report was written anew. One reviewer checked the new one, once: **FAIL**, five major and three minor findings, all accepted. The gravest: the first step would have broken the owner's own rule that closing stops no work. The work now outlives its window from the first step. Also: the application itself must start work detached; decisions and records belonged to the wrong steps; one word meant two things; copying, starting another assignment and sending Gossamer away were missing. The corrections were checked by `check.py` (every step has what it needs) and by me, not by another reviewer.

**What this means and what not.** Three rounds found faults in drafts of protocols, each time smaller ones, and always in the same places: ending, stopping, crashing, counting. No draft has been built. Whoever builds ADR-0011 or ADR-0013 should expect more of them there, and test by killing.

## The corrected roadmap, 2026-12-23

One focused look by a fresh reviewer (`gpt-6.3-astra`), at section 7 and at how `ADR-0016` carried it into the authoritative documents. **Failed: 5 major, 5 minor. All ten accepted and corrected,** without a further round: I-6 forbade the sum I-7 needs; the superseded sections were named wrongly; removing old parts read as decided; "merged" was lost from the condition of Change; opening the desk collided with the wording of I-1; `/copy` and `/goose` had no shell counterpart; the test of Claude still stood among the conditions of Open; the line limit read as the owner's; an explicit handoff and the other contents of M2 were lost; retired names in the present tense.
