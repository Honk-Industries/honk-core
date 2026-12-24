# Checklist of the capability audit

The owner's objective of 2026-12-23, item by item. Ticked only with the evidence named beside it. "Partial" is a permitted answer; silence is not.

**Bounds kept:** research and documents only. No change to `src/`, `prototype/` or any configuration; no paid experiments; no commit, no push. Hermes was not restored, started or changed. No private text in here. The desk exercise stays separate.

| | Asked for | State | Where |
|---|---|---|---|
| 1 | Read the authoritative documents, implementation, prototype, craft study, reviews, reference experiment, interface principles | Done. Four older source files only skimmed | evidence 1 |
| 2 | Craft study: findings sorted into invariant, principle, requirement, technique, experiment, exclusion; its method and mistakes | Done | report 6 |
| 3 | omp and Tern: installation, settings, skills, agents, approvals, routing, use | Done for omp. Tern: settings, services, log; its internal state not opened | evidence 2, 3 |
| 4 | Hermes backups: found through the migration records, read-only, compared | Done for both archives. **Partial** for specialists: their profiles were deleted without an archive | evidence 1, 2, 4 |
| 5 | Lost, regressed, abandoned, worth another look; why custom tools were built | Done | evidence 4, 5 |
| 6 | Used, configured, abandoned, worked around, needed; needs not articulated | Done | evidence 3, 6 |
| 7 | Competing software and mature systems | Done for the questions that mattered here. Not a survey | evidence 8 |
| 8 | Persistent work; routing, tiers, privacy; concurrency, budgets; midway instructions, questions, advisor; context and evidence; memory; independent evidence; native and external; early requirements | Done | report 3, 4, 8; `decide_early` |
| 9 | Application and command alike | Done, with a probe | report 4, evidence 7 |
| 10 | Complete workflows; what prevents replacement now, at each milestone, finally | Done, as judgment | report 5 |
| 11 | Decisions, invariants, milestones, exclusions revisited; contradictions, simplifications | Done | report 7 to 9, changes 1 |
| 12 | Cost of every capability in seven respects | Done, as judgment | `capabilities.json` |
| 13 | Machine-readable inventory | Done, checked by `check.py` | |
| 14 | Consolidated changes to the documents, without a second truth | Done as proposals | changes |
| 15 | Decisions that need the owner | Eight, and one wish. The eighth is decided in substance | report 10 |
| 16 | Independent adversarial review, corrections, second look | Done. Three rounds failed, the last look at the corrections passed | `review.md`, report 11 |
| 17 | Privacy | Checked by script and by hand. The owner allowed the counts marked † on 2026-12-24 | |

## Added on 2026-12-23: models

The owner's second request, after he had found the gap himself.

| | Asked for | State | Where |
|---|---|---|---|
| 18 | Correct the two errors | Done | evidence 7, 10 |
| 19 | Native Claude: sign-in, streaming, tools, effort, cache, usage, moving between providers; size and dependencies first, then a milestone | Done, with a throwaway build. **Nothing was sent to Anthropic** | evidence 10, ADR-0014, `spike.json` |
| 20 | Claude not sacrificed to 10,000 lines, and before the swarm | Done | report 7, ADR-0014 rule 8 |
| 21 | Model, routing, responsibilities and temporary settings distinguishable; nothing copied to change an effort | Done, partly built | ADR-0015 |
| 22 | A lead delegates to a model it may not use; the owner overrules within the policy | Done, partly built | ADR-0015 rules 4 to 6 |
| 23 | Picker, inspection, switching as daily tools | Done. Switching and inspection in Ground, the picker in M3 | report 3 I, 7 |
| 24 | Parameters that override nothing | Done, names built | ADR-0015 rule 8 |
| 25 | Requested, transmitted, reported, verified | Done | evidence 10 |
| 26 | Other overlooked capabilities | Done for tools used 20 times or more, and omp's events. **Partial**: what he does in omp's menus leaves no trace | evidence 10 |
| 28 | The roadmap as an application he uses every day; craft study, prototype and shell reconciled | Done. One review, corrected, not looked at again | report 5, 7, 10; `review.md` |
| 27 | Review, corrections, second look | Done. Design passed at the fourth look, facts at the third | `review.md` |
