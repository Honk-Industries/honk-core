# ADR-0009: A Subscription Route for M1, and Money, Quota and Estimates Kept Apart

- Status: accepted
- Date: 2026-12-23
- Deciders: Sein
- Supersedes: in part, `ADR-0003` amendment D-1 (exactly three billing outcomes, and the statement that nothing in Skein can produce subscription usage) and `ADR-0008` section 5 (the stop line and its per-thread defaults cover metered routes only)
- Superseded by: none

Acceptance covers the design. It does not authorize implementation or new dependencies. One authorized live experiment is complete (see "Live experiment").

## Context and problem

The owner wants GPT Luna, paid for by his ChatGPT subscription, as the preferred live route for M1. Skein's accounting knows only money: a cost is settled, verified zero, or unknown. None of these is true of a subscription request. Calling it zero would be false, and calling it unknown would open a liability that can never close and would eventually trip the stop line.

## Constraints and requirements

**Owner decisions, 2026-12-23:**

- Money spent, subscription quota used, and estimated API-equivalent cost are separate.
- A subscription request never triggers a monetary limit because of estimated API pricing.
- The $5 experimental budget covers metered API routes only. It is cumulative across all metered experiments and enforced by a dedicated provider-limited key.
- No metered fallback without the owner's authorization. No silent fallback of any kind.
- Routing is explicit and inference observable.
- DeepSeek through Cloudflare stays as the inexpensive metered reference for later comparison.
- Only officially supported authentication and integration.

**Existing rules:** `I-3`, `I-4`, `I-5`, `I-6`, `I-9`, and `ADR-0005` rule 3, which forbids borrowing another tool's sign-in.

## What OpenAI supports

Read from OpenAI's documentation on 2026-12-23. Nothing was tested live.

- **Sign in with ChatGPT** offers plan usage to open-source and locally run apps. The app registers its own client, the user consents in a browser, and the app calls `POST https://api.openai.com/v1/responses` with an access token. No API key or partner approval is needed [1][2].
- These requests count toward the same allowance the plan includes for Codex [3].
- **OpenAI does not switch a failed plan request to another way of paying** [4].
- **Remaining quota cannot be read.** OpenAI staff answered in October that this "is not supported at the moment" [5]. A request for it is still open [6]. The app can only link to the ChatGPT usage page.
- **Credits are the one path from a plan to real money.** If the user allows apps to use credits, requests continue on credits after the allowance runs out, and automatic purchases can then charge a card. This is off by default. An app limit below 100% also prevents it [7].
- **The request is restricted.** `store: false` and `stream: true` are required. `max_output_tokens`, `temperature`, `previous_response_id` and others must be omitted. System-role messages are rejected. Function tools must be grouped in namespaces or sent as `additional_tools` [8].
- A request has succeeded only when `response.completed` arrives. A usage-limit error can arrive after text has already streamed [13].
- Access tokens last one hour. Refresh tokens last 30 days and are replaced on every use [9].
- Terms: tokens stay on storage the user controls, requests serve only that user, and the plan is used only for the connected app [10].
- The model is `gpt-6-luna`. OpenAI recommends Luna for "clear, repeatable tasks" and GPT-6.2 Sol for everyday coding [11].

## Alternatives considered

| Alternative | Supported by OpenAI | Why it lost |
|---|---|---|
| **Skein's own Sign in with ChatGPT client, direct to the Responses API** | Yes, documented for this case | **Chosen** |
| The same sign-in, with `codex app-server` as a child process | Yes, documented | Codex brings its own prompts, tools and loop, so Skein could not vouch for what is sent |
| Codex's own sign-in, through `codex exec` or its SDK | Yes, for driving Codex | The same problem, and Skein would be a wrapper around another agent |
| Reading Codex's saved token and calling the ChatGPT backend | No. The documentation says not to point this flow at those endpoints | Unsupported, and forbidden by `ADR-0005` rule 3 |
| An OpenAI API key | Yes | Metered. Not what was asked for |

## Decision

### 1. Every route declares how it is paid for

`billing` is a required route setting with three values. It replaces `verified_free_or_local`, which is removed.

| Value | Meaning | Allowed where |
|---|---|---|
| `metered` | A request can cost money | Any provider that reports cost |
| `subscription` | Each request uses a plan allowance | Only `https://api.openai.com/v1`, with a Sign in with ChatGPT token |
| `local` | No provider is paid | Loopback addresses only |

An API key on a `subscription` route, or a plan token on a `metered` one, is refused before anything is sent.

**Credits must be blocked first.** With credits allowed, a plan request could spend money without Skein seeing it. That would be a metered fallback. The subscription route is therefore refused until the owner confirms, in a dated route setting, that in ChatGPT:

1. apps may not use credits;
2. Skein's app limit is below 100%, which blocks credits on its own [7];
3. automatic credit purchases are off.

Skein cannot check these settings and says so. An account that can only use credits cannot use this route.

### 2. Three measures, never combined

| Measure | Metered route | Subscription route | Can stop work |
|---|---|---|---|
| **Money spent** | Settled, verified zero with a reason, or unknown | `not metered`. Never shown as $0.00 | Yes, metered routes only |
| **Quota used** | Does not apply | `unknown`. Tokens are recorded; the share of the allowance is not reported | Only when OpenAI refuses the request |
| **API-equivalent estimate** | Optional, for comparison | Tokens at a dated public price, labelled as an estimate | **Never** |

- `not metered` is a new billing outcome. It adds nothing to settled cost, open liability or estimated exposure.
- The estimate is computed when displayed, from recorded tokens and a price with its date. It is never written to a receipt.
- "Not metered" means the route bills no money per request, given the confirmed credit settings. It is not evidence that a request was free.
- The estimate prices ordinary input, cached input, cache writes and output separately. Ordinary input is the total minus cached and cache-write tokens. Above 272,000 input tokens the whole request costs 2 times the input and cache prices and 1.5 times the output price [14].
- Skein uses only the default 30-minute cache lifetime. It never requests the 12-hour one, whose writes cost more [16]. If a needed count is missing, or a 12-hour write is reported, Skein shows no estimate.

On screen: `plan · 41k in, 2k out · quota share unknown · API-equivalent est. $0.005`.

### 3. The stop line covers metered routes only

- The $5 experimental budget is cumulative. Its hard stop is a dedicated provider key with a $5 limit that never resets. The per-thread warning and stop line of `ADR-0008` section 5 still apply to metered threads, and guarantee no bound.
- A monetary limit configured on a `subscription` route is refused as a configuration error, so nobody believes it protects them.
- Subscription runs need another brake, because the plan's allowance is finite and shared with ChatGPT and Codex. Skein limits **model requests** and elapsed time per run, as the existing `max_requests` and `max_wall_seconds` settings already do. Beyond that, OpenAI enforces the plan's own limits and the weekly app limit set in ChatGPT.

### 4. No fallback

- One route, one model, one attempt. No automatic retry, including where OpenAI's guide suggests one.
- A refused model request stops the turn and keeps its state. The receipt records the HTTP status, error code and request id. Skein tells these cases apart, because each needs a different action:

  | Reported by OpenAI | What Skein says |
  |---|---|
  | Usage limit reached | A plan, workspace or app limit was reached; which one is unknown. Links to the usage page. Never guesses a reset time |
  | Usage could not be checked | A temporary fault, not an empty allowance. The operator may send again |
  | Sign-in or permission refused | Sign in again, or grant plan use |
  | Unsupported request | A fault in Skein. The same request is not sent again |
- Changing route is an operator action, recorded in the journal. Moving to a metered route also states that money will be spent. A role, a child agent or a model can never do it.
- The response's model must match the pinned model, or the run stops. OpenAI offers some accounts a "Luna Reserve" that continues on GPT-5.6 Luna after regular usage ends [12]. It is documented for OpenAI's own apps, and this check would catch it here.

### 5. The wire contract

- The system prompt is the first `developer` message in `input`. OpenAI recommends this for reusable instructions, because newer models do not cache `instructions` [16]. Each request carries the full history in `input`.
- Tools are grouped in one namespace.
- The request id is read from `x-oai-request-id`. `x-request-id` was absent.
- Each thread sends a stable random `session-id` header. The owner approved it as an **optional optimization**, because OpenAI does not document it. Nothing else may depend on it: if it stops working or is refused, it is removed and Skein loses only caching.
- A route setting this API does not accept is a configuration error. It is never dropped silently.
- Only `response.completed` settles a request as successful. `response.failed`, `response.incomplete` and an explicit error settle it as failed, with any partial text kept and marked partial. A stream that ends without one of these has an unknown outcome (`I-9`).
- Offline tests cover each ending, a limit error after partial text, a tool call and its result, and a refused redirect.

### 6. Sign-in is a separate program

- `skein-login` opens the browser and receives the callback on `127.0.0.1`, with fresh state, nonce and PKCE values for each attempt. The core never contains sign-in code.
- It verifies the identity token and requires the granted scope `chatgpt.tokens.use.direct`. Signing in without that scope does not enable the route [2].
- It creates one stable, opaque host id before the first sign-in, and keeps the client id OpenAI issues together with the verified identity [2].
- It sends no `id_token_hint` and does not keep the identity token: the browser address is visible to other programs. A later sign-in may ask which account to use.
- It writes one credential file with mode `0600`. The whole record is replaced atomically.
- The core reads that file and renews the access token when it has expired, under a lock, before a request and never on a timer (`I-18`). Renewal is recorded as a network action and is not inference.
- If a renewal's outcome is unknown, Skein asks for a new sign-in. It does not try the old token again.
- Tokens are stored only on the operator's machine and sent only to OpenAI: its sign-in endpoints (`auth.openai.com`), the model catalog (`/v1/models`) and the Responses API (`/v1/responses`). They never enter an environment, an argument, a journal or a confined command.
- Skein registers under its own name and never presents itself as Codex.
- **OpenAI's development kit is under a noncommercial license.** Skein is Apache-2.0, so no code is copied from it. The implementation follows the public documentation.

### 7. The metered reference route

DeepSeek `deepseek/deepseek-v4.1-flash-1214` through OpenRouter, with `provider_only: ["cloudflare"]`, expected provider `Cloudflare`, and fallbacks off. It is for comparison, not a fallback. No comparison is authorized yet.

Public base prices on 2026-12-23, per million tokens [14][15]:

| Model | Input | Cached input | Cache write, 30 minutes | Output |
|---|---:|---:|---:|---:|
| DeepSeek V4.1 Flash on Cloudflare | $0.075 | $0.0001 | none listed | $0.30 |
| GPT-6 Luna, API price (estimate only) | $0.10 | $0.01 | $0.125 | $0.50 |

A later comparison reports correctness, time and tokens for both, money for DeepSeek, and "quota, share unknown" for Luna. It never says Luna was free. Cloudflare does not report this model's quantization, which limits conclusions about quality.

`I-6` and `I-7` are amended to match.

## Tradeoffs and consequences

- **Easier:** M1 can run on a capable model without per-request spending.
- **Harder:** a second wire format (Responses, streaming only), tool calls over streams, and token renewal. The core grows; the amount is unmeasured. The four admission gates of `ADR-0005` rule 6 must be answered before implementation. The wire format belongs in the core because every inference passes through its one dispatch path; sign-in does not, so it stays outside.
- **Lost:** a limit on output length. The route forbids `max_output_tokens`, so Skein can only stop reading. Whether an abandoned response still counts in full is unknown.
- **Lost:** a warning before the allowance runs out.
- **Risk:** the feature is described as a preview and may change. The metered route exercises the same loop, so M1 would lose its preferred route, not its design.
- **Dependencies:** none for the core. Verifying the identity token needs RSA verification in `skein-login`. The `ring` crate is already in the lockfile through `rustls`, but using it directly needs the owner's approval.

## Live experiment

Run on 2026-12-23 with the owner's authorization, after he signed in and confirmed the credit settings. Ten small requests, the agreed maximum. No retry, no fallback, no metered request. Nine completed; the tenth was a deliberate wrong-model test. The script is disposable and is not in this repository.

| Question | Result |
|---|---|
| Is Luna available? | Yes. `gpt-6-luna` was in the authenticated catalog before any inference |
| Which model answers? | The response names exactly `gpt-6-luna`, so the `I-5` check can be exact |
| What usage is reported? | Input, cached, cache-write, output and reasoning tokens. Cache writes were always 0 |
| Is quota reported? | No. No response header or usage field did so |
| Do tool calls work over a stream? | Yes, one call and its result, with the tool in a namespace |
| What does a wrong model return? | HTTP 400, code `model_not_found`. No substitute model |
| How fast? | 0.9 to 1.5 seconds in total for answers of 5 to 18 tokens |
| API-equivalent estimate | $0.0015 for 16,708 input and 67 output tokens |

**Caching needs a header that OpenAI does not document.** Without it, a repeated 2,749-token prompt was never cached. With a stable `session-id` request header, the next turn read 2,746 of 2,766 tokens from the cache. The same turn without the header read none. Each case ran once. Other developers report the same dependence, and occasional misses even with the header [17].

This matters because each request resends the whole history. Without caching, a long thread sends all of it as ordinary input every turn. How cached tokens count against the plan is not documented.

**Not tested:** reasoning items (none were produced at low effort), long answers, a usage-limit error, an interrupted stream, token renewal, and whether Luna is good enough for real work.

## Live check of the implementation

Run on 2026-12-23 with Skein itself at `5c4884f`, one account, after a new sign-in and the owner's confirmation of the credit settings. Five requests were allowed. Four were used at first, in one thread, and the fifth an hour later at `6fd18cd`, after the owner agreed. No retry, no metered request. Each case ran once, so this shows that the route works, not how well or how fast.

| Checked | Result |
|---|---|
| Sign-in through the browser, as a new app named Skein | Worked. The saved file has mode `0600` |
| HTTPS with the compiled-in roots | Worked |
| Model | All five replies name exactly `gpt-6-luna` |
| Stream | All five ended with `response.completed` |
| Tool call | Luna called `read` on an 8 KB file, the sandbox ran it, and the answer used its content |
| History | A later turn quoted a line of that file without reading it again |
| Caching with `session-id` | The later turn read 1,876 of 1,920 prompt tokens from the cache |
| Token renewal | The expired token was renewed once, in 0.9 seconds, right before the fifth request, and recorded as its own effect |
| Read-only `exec` | Luna asked for one command. It ran in the view, and the run stopped at its limit of one request |
| Accounting | Every reply is recorded as `not metered`, with tokens and OpenAI's request id |
| Journal | Clean, no open effects. The first four requests were rebuilt and match their recorded hash. No token in the journal or the output |

**Still not tested live:** a usage-limit or permission error; an interrupted or very long stream; replaying encrypted reasoning, because Luna produced none at low effort; several tool calls in one reply; and what happens when the app limit is reached. Whether the credit settings really prevent spending rests on OpenAI's documentation and the owner's confirmation.

**Noticed:** OpenAI adds safety-classification metadata about the prompt to the stream. Skein keeps it with the raw reply in the local journal and never sends it back.

## Verification status

`accepted; the route, the sign-in and the renewal are built and checked live. Provider behavior is from OpenAI documentation and public GitHub issues read on 2026-12-23. The results under "Live experiment" are from ten live requests on one account that day. Prices are from public listings on that date.`

**M1's exit test, 2026-12-23:** the owner allowed 30 more requests; 23 were used, 22 recorded as `not metered` and one, killed on purpose, left unknown. Luna answered a real question about this repository with references that all hold, and finished a run that was killed during a request. On a task from outside Skein it made two attempts, and neither was fully correct. The first was incorrect, and its follow-up claimed to have read lines it was never shown (`RESEARCH.md` L-24). The second, after a fix in Skein, was materially better but still contained a factual error. The owner accepted M1 as an engineering milestone. That is not evidence that Luna completes such tasks correctly; its answers need checking.

## Revisit this decision if

- OpenAI provides a supported way to read quota. Then report it, still separately from money.
- OpenAI ends or restricts plan usage for open-source apps.
- Luna fails M1's test question. Try another model on the same plan before another provider.

## Sources

1. [Plan usage for open-source apps](https://developers.openai.com/siwc/token-sharing-open-source)
2. [Registration and sign-in](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)
3. [Sign in with ChatGPT, user guide](https://learn.chatgpt.com/docs/sign-in-with-chatgpt)
4. [Errors and recovery](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery)
5. [Development kit issue 3, OpenAI staff reply](https://github.com/openai/sign-in-with-chatgpt-devkit/issues/3)
6. [Codex issue 54219](https://github.com/openai/codex/issues/54219)
7. [Using your ChatGPT plan in other apps](https://help.openai.com/en/articles/20001542-using-your-chatgpt-plan-in-other-apps-and-sites)
8. [Preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)
9. [Token reference](https://developers.openai.com/siwc/token-sharing-open-source/token-reference)
10. [Sign in with ChatGPT terms](https://openai.com/policies/sign-in-with-chatgpt-terms)
11. [Models](https://learn.chatgpt.com/docs/models)
12. [Luna Reserve](https://help.openai.com/en/articles/20001499-luna-reserve-in-codex-and-chatgpt)
13. [Models and inference](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
14. [GPT-6 Luna model and pricing](https://developers.openai.com/api/docs/models/gpt-6-luna)
15. [OpenRouter endpoints for DeepSeek V4.1 Flash](https://openrouter.ai/api/v1/models/deepseek/deepseek-v4.1-flash-1214/endpoints)
16. [Prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching)
17. [Development kit issue 9, caching reports](https://github.com/openai/sign-in-with-chatgpt-devkit/issues/9)

## Related decisions

- `ADR-0003`: `Settled`, `VerifiedZero` and `Unknown` are unchanged for metered routes. `not metered` is added for subscription routes.
- `ADR-0005`: rule 3 stands. Skein uses its own registration and borrows no other tool's sign-in.
- `ADR-0008`: sections 2, 3, 6 and 8 are unchanged. Its rule that errors return to the model covers tool results; a refused model request has no model to return to.
