# What Skein's interface refuses to become

Skein works for one person who has other things to do. Its interface tells him what is true, waits when it has nothing to say, and is good company without asking for any.

These refusals are the owner's (2026-12-23). They hold for every front end. A good reason is not enough to break one; that takes his decision, written down here. Where one touches an invariant, `INVARIANTS.md` comes first.

1. **It never competes with its user for attention.** It calls once, and only when something needs him. A question waits in its place; it does not take over the screen, repeat itself or grow louder. No badges, streaks, tips or news.
2. **It never manufactures activity to appear busy.** What stands for work moves only when work happens. If nothing has been heard for a while, it says that. The animals stir when something happens or somebody comes back, and then they settle: an idle screen is still (`I-18`). They never stand for progress.
3. **It never presents uncertainty as certainty.** Unknown, silent, failed, finished and checked are different words. A cost nobody knows is not zero. If Skein cannot tell whether a line is still the line that was meant, it says "cannot tell".
4. **It never manufactures consensus through duplication.** It counts sources before workers. Fourteen workers who read one page are one witness, and what a worker says it read is not yet confirmed.
5. **It never silently relocates the user's selection.** Nothing moves under his hand: not the choice, the order or the scroll position. When something had to move, such as a line in an edited file, it says from where.
6. **It never requires decoration to understand operational state.** Without colour, animation, symbols or animals, every state can still be read in words.
7. **It never makes a dismissed companion return uninvited.** Not at the next start, not after a reset, not after an update. The same holds for anything else he has sent away, except a problem that still exists: that goes quiet and stays visible. Remembering this takes one stored setting, read at the start like any other. It is how Skein knows that the companion is off; nothing else of it runs (`I-2`).
8. **It remains useful through ordinary Unix interfaces.** Whatever can be seen or decided on the screen can be read as text, piped and answered from a shell, with exit codes that mean something. The same word means the same after a slash and in the shell, and both arrive together (`ADR-0016`). Decisions ask for the same care there as on the screen.
9. **It allows the user to leave and return without losing his place.** Closing it stops no work and loses no words. On his return it shows what happened, from the record and not from a model's memory of it.

## Using this page

- **Before adding something,** ask which of these it strains. "None" is a common answer. "It is only small" is not an answer.
- **A refusal counts once something can catch it being broken.** The seventh has a test that sends the goose away, restarts, resets, empties the temporary folder and calls her back (`app/tests`). The others should get theirs when the part they concern is built.
- **It does not forbid delight.** Craft, warmth and three animals are welcome, as long as they ask for nothing and claim nothing.
- **It costs something.** No sorting by urgency, no summary written on his return, sometimes "cannot tell" where another program would guess. That is the price, and it is accepted.

The application does not keep all of these yet. Where the prototype it grew from fell short is in section 4 of the [craft study](reviews/2026-12-23-craft-study.md).
