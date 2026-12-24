# Review of the first slice of Open, 2026-12-23

What was reviewed: `skein desk` and `skein open` in the core, the client `app/src/skein.rs`, what changed in the interface since the prototype's last review, and the gate. By an independent reviewer (`mistral-5-flash`) that saw the diffs and could run the programs, in a home folder of its own.

| Look | Verdict | Findings | Outcome |
|---|---|---|---|
| 1 | FAIL | 13 | 10 corrected, 3 declined |
| 2, corrections only | FAIL | 8 | all corrected |
| 3, corrections only | FAIL | 2: a check that never reached its page, and a recorded 0 ms that was hidden | both corrected, each with a check. **Not looked at again** |

The gate passed after the last correction: 119 Rust tests, 13 sign-in tests, 268 checks of the application.

**The gravest ones.** A command that was lost hid everything said after it. A lock that could not be read counted as free, so Skein proposed to send a request again that was still under way. An older reading could replace a newer one. A number nobody had reported was shown as zero.

**Declined**

- *FreeBSD does not show a `flock` to `fcntl`.* Its manual says that it does (`flock(2)`, NOTES), and the reviewer withdrew it. Untested, and FreeBSD is parked.
- *A journal is read whole into memory, whatever its size,* and *links in the threads folder are followed.* `skein ask` does both. Only the owner's own programs write there, and whoever can do that can already act as him. The first is listed as a known limit in `app/README.md`.
