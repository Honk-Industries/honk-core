# honk-core

A small, auditable execution runtime for language model agents.

`honk-core` is not an assistant. It is the foundation an assistant could be built on, without inheriting the operational complexity of one. It mediates between four parties:

- the human, who provides intent and authority
- the model, which provides reasoning
- the host, which provides execution capabilities
- the ledger, which records what actually happened

Models and interfaces are interchangeable; the runtime is the trusted intermediary. Its job is to make probabilistic intelligence operate within deterministic boundaries.

The intended experience is almost boring. You give it a task. It does the work within its authority, asks when it must, tells you what happened and what it cost, and stops.

## In practice

- **Every cost is billed or unknown.** Each request records what the provider actually charged, or is marked unknown. Costs are never estimated from a price catalog, and never written down as $0.00 by default (`I-6`).
- **Nothing runs that you didn't ask for.** No background calls, no auto-generated titles, no cache warmers, no silent fallback to another model or provider (`I-2`, `I-3`, `I-5`, `I-18`).
- **What it can't verify, it refuses.** Unknown config keys, unpinned routes and unsupported sandboxes stop the run instead of degrading quietly (`I-4`, `I-13`).
- **Effectiveness is measured, not assumed.** Work counts only when it is verified correct. Cost, energy and time are reported separately, never folded into one score.

All 18 binding invariants live in [`INVARIANTS.md`](INVARIANTS.md).

Written in Rust for macOS (arm64) and FreeBSD (amd64). Linux is planned but unverified.

## What honk-core will not become

A personal assistant platform, an orchestration framework, a messaging gateway, a vector database or a plugin marketplace. It will not use a model to decide which model to call, or a background request to decide whether a background request is needed. It will not add features because other harnesses have them.

A capability gets in when evidence shows it is worth its permanent cost. How far that minimalism can go without hurting task effectiveness is still an open question; answering it is the purpose of Experiment B in [`BENCHMARK.md`](BENCHMARK.md).

## Status

Early. Phase 1 is complete: the single-request client, multi-turn threads, crash-safe storage and the spending ledger. Phase 2A (one confined read-only tool round trip) is complete and merged; Phase 2B requires explicit owner start. Current state and the next gate are in [`HANDOFF.md`](HANDOFF.md), the only document that tracks live status.

**Works today**

- `honk run`: one request, one response, attributable cost. Threads are stored optionally.
- A crash-safe thread log and spending ledger, with inspect, recover and reconcile commands.
- Strict spending caps on local and loopback routes.

**Not yet**

- Write/edit/exec tools, sandboxed execution beyond the bounded read-only round trip, an interactive TUI (its design is specified in [`honk-tui-golden/`](honk-tui-golden/)), Linux support.
- Strict caps on live provider routes. These are refused by design until a provider offers an enforceable upper bound on cost.

## Build

```sh
cargo build --release --locked
cargo test --offline --locked
```

Five direct dependencies. Tested with Rust 1.98.1. The core's size and dependency limits are checked by [`scripts/check_adr0005.py`](scripts/check_adr0005.py).

## Use

Configuration is a single JSON file. Unknown or duplicate keys are rejected, and the API key is read only from the environment variable the config names:

```json
{
  "route": {
    "base_url": "https://openrouter.ai/api/v1",
    "model": "deepseek/deepseek-v4.1-flash-1214",
    "provider_only": ["fireworks/spot/flex"],
    "expected_response_provider": "Fireworks",
    "allow_fallbacks": false,
    "api_key_env": "OPENROUTER_API_KEY"
  }
}
```

```sh
honk run --config route.json --prompt "Summarize RFC 9110 in one line" --no-store
honk run --config route.json --prompt "..." --thread ./threads/demo
honk inspect --thread ./threads/demo
honk recover --thread ./threads/demo
honk ledger status --ledger ./ledger
```

`honk run` prints a JSON outcome that includes the billing state: settled, verified zero, or unknown.

## Evidence

Claims in this repository are tagged as verified, unmeasured or hypothesis. Evidence lives in [`bench/`](bench/), and independent reviews live in [`reviews/`](reviews/).

One headline number, with its scope: a single blank request against a local mock server, on macOS arm64 under Seatbelt containment, took a median of 55 ms cold and 89 ms warm. A minimal Python client took 178 ms and 171 ms; a minimal stock-agent baseline took about 1.8 s. This measures runtime overhead only, not task performance. ([results](bench/phase1/results/2026-12-20-m1c-macos-r2/))

## Documents

| | |
|---|---|
| [`INVARIANTS.md`](INVARIANTS.md) | The 18 binding invariants (`I-1`–`I-18`) |
| [`PRD.md`](PRD.md) | What honk is for, capabilities, targets, and non-goals |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | The four-layer runtime and rejected alternatives |
| [`ADR/`](ADR/) | Architecture decisions, with dated amendments |
| [`BENCHMARK.md`](BENCHMARK.md) | Measurement methodology and acceptance gates |
| [`RESEARCH.md`](RESEARCH.md) | Survey of eight agent harnesses and lessons learned |
| [`HANDOFF.md`](HANDOFF.md) | Current state and stop gates |
| [`AGENTS.md`](AGENTS.md) | Operating rules for agents working in this repository |
| [`honk-tui-golden/`](honk-tui-golden/) | The terminal interface's design, as golden transcripts |

## Relationship to Hermes Agent

honk is independent of [Hermes Agent](https://github.com/NousResearch/hermes-agent) and does not modify it. A minimal Hermes configuration served as the experimental control in Phase 0.

## License

Apache-2.0.
