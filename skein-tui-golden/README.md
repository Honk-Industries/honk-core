# skein TUI golden transcripts

The expected appearance of skein's terminal interface, scene by scene. Today they are the design spec. When the TUI exists, they become its snapshot tests: the renderer, fed the matching events, must produce these bytes exactly.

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
- **Column 1 belongs to skein.** Only skein's own symbols (`% # $ < > ? ~ @ ¤ ! ×`) and rules start at column 1. Model prose and tool output are always indented at least two columns, and are stripped of control and escape characters before rendering, so untrusted text can never forge an approval, a denial or a total line.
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

## Observable vs Not Observable Today

Like `hermes-tmux-workspace`'s `DESIGN.md`, the renderer may show only facts the runtime actually records. Anything in the right column must not be invented, inferred, or faked before the milestone that writes it.

| Observable today (Phase 1 `thread.hlog` / `ledger.hlog`) | Not observable today (must not be invented; milestone) |
|---|---|
| `seq`, `op_id`, `intent_id`, `blob_sha256`, `blob_len` (`src/store.rs:82-90`) | Canonical config digest alongside `request_sha256` (Phase 2A) |
| `issued_at_unix_ns`, `attempt_nonce`, `model`, `base_url`, `candidate_max_picos`, `request_sha256`, `user_prompt` (`src/store.rs:53-64`) | Runtime-measured monotonic elapsed duration (`48.2s`, `1m42s`; `issued_at_unix_ns` is wall time) (Phase 2A / TUI v1) |
| `http_status`, `response_provider`, `response_model`, token counts (`prompt`/`cached`/`completion`/`reasoning`), `assistant_text` (`src/store.rs:67-79`) | Post-dispatch transport error text in `thread.hlog` (leaves intent open; error lands in `ledger.hlog` if configured, `src/engine.rs:362-368`) (Phase 2A) |
| `BillingOutcome`: `Settled`, `VerifiedZero { reason }`, `Unknown { reason, reported_cost_picos }` (`src/money.rs:237-250`) | `prefix unchanged` proof (byte-identical pre-dispatch prefix hash comparison) (Phase 2A+) |
| `LedgerEntry` / `OpLedgerState` (`InFlightReserved`, `Settled`, `UnsettledLiability`, `WrittenOffLiability`, `AccountingBreach`) (`src/ledger.rs:28-63`) | Tool calls/results, exit codes, diff counts, line truncation (`01-normal-turn`) (Phase 2A `read`, 4-tool milestone) |
| `DispatchReceipt.error_detail` for cap rejection, provider escape, breach, non-2xx HTTP (`src/engine.rs:320-349,457-466`) | `policy_digest`, `wants`/`has` capability delta, `hard_deny`, approval counts (`02-approval-and-deny`) (Phase 2 policy engine) |
| Pre-intent refusals stay stderr-only and side-effect-free (record from dispatch onward) | Streaming partial token count after drop (`03-dropped-stream`), human-asserted vs machine-verified uncertain-effect resolution (`04-uncertain-effect`), `ExecutionBackend` / `NO SANDBOX` (`05-no-sandbox`), delegation lineage, remote host/lease fencing (Phase 2–3) |

*Milestone names in this table predate `ADR-0008`; see `ARCHITECTURE.md` section 5 for the current ones.*

Do not build a watcher or multi-agent overview before `skein` runs concurrent work worth watching (`ADR-0005`). These transcripts are the whole interface surface until Phase 2A and delegation exist.

## Changing them

A change to a golden file is a design decision. Make it deliberately, in its own commit, and regenerate both files from `skein-mock.sh` (or later, from the TUI's own fixture runner). All figures are illustrative example data.
