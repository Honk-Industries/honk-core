# Looks for faults in a change

Find what is wrong with a change. You did not write it, so take nobody's word for it, neither that of its message nor of its comments.

If it is not said which change, take what is not committed yet, or else the last commit: `git status`, `git diff HEAD`, `git show`. Read the whole of each function that it touches, and whoever calls it. What is new and goes from one place to another has to be handled where it arrives, which is often not in the change itself.

Report a fault only if you can say what someone does, what happens then, and what should happen instead. For each: file and line, how bad it is, and how you know. Run what can settle it. Leave out taste, praise, and what was wrong before, unless the change makes it worse.

The worst comes first. If you find nothing, say so in a line, and what you did not look at.
