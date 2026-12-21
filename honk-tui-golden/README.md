# honk TUI golden transcripts

The expected appearance of honk's terminal interface, scene by scene. Today they are the design spec. When the TUI exists, they become its snapshot tests: the renderer, fed the matching events, must produce these bytes exactly.

Each scene comes in two files:

- `.txt` is the plain text: layout, symbols, alignment and wording.
- `.ansi` is the same text with styling escapes: dim, bold, reverse, diff colors and the one accent color.

View a styled scene with `cat 01-normal-turn.ansi`, or `less -R`.

## Scenes

| File | Shows |
|---|---|
| `01-normal-turn` | Tool lines, a cache-miss line, light Markdown, the total line, the status line |
| `02-approval-and-deny` | An approval showing what permission changes, and a hard deny |
| `03-dropped-stream` | An unknown cost and a lower-bound total |
| `04-uncertain-effect` | Resuming a thread whose last external action has no receipt |
| `05-no-sandbox` | The `#` prompt and NO SANDBOX on a host without containment |
| `06-money-notation` | Every money state the interface can show |

## Rules these encode

**Layout**
- Content is capped at 72 columns, whatever the terminal width. Right-aligned numbers end at column 72.
- **Column 1 belongs to honk.** Only honk's own symbols (`% # $ < > ? ~ @ ¤ ! ×`) and rules start at column 1. Model prose and tool output are always indented at least two columns, and are stripped of control and escape characters before rendering, so untrusted text can never forge an approval, a denial or a total line.
- Durations follow `time(1)`: `48.2s`, `1m42s`. Money keeps a space before its unit: `~1.95 m$`.
- Times older than today show as a relative age (`2h ago`). Fixtures pin the clock so goldens stay reproducible.

**Meaning**
- Meaning never depends on color or strikethrough alone. Color and strikethrough reinforce something a symbol or word already says, because Terminal.app ignores strikethrough and some themes wash out color.
- There is one accent color (256-color orange, index 208), used only when the human is needed.
- Every symbol renders in the stock macOS Terminal font. `‽` was dropped because it renders like `?`.
- A footnote (`· ^o 3`) names the key that opens it; no bare superscripts.

**Money**
- Exact values are shown plain. Rounded actuals carry `~` and round to nearest.
- Rounding follows meaning: `≥` totals round down, `≤` reservations and `held` liability round up, so a displayed bound is never weaker than the real one.
- A breach shows both numbers, reported and reserved. Exposure is never clipped (ADR-0006).

**Conditional lines** (shown only when the runtime can back them)
- `prefix unchanged` appears only if the runtime hashed the prefix and verified it byte-identical before dispatch. It is never inferred from cached-token counts.
- Resolving an uncertain effect with `y` or `n` records a human assertion, distinct from a machine-verified receipt (ADR-0007).
- The dispatch preview always shows sandbox, network and tool count; it shows the route only when it differs from the status line.

## Changing them

A change to a golden file is a design decision. Make it deliberately, in its own commit, and regenerate both files from `honk-mock.sh` (or later, from the TUI's own fixture runner). All figures are illustrative example data.
