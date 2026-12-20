# honk-core Session Handoff

**Date:** 2026-12-19
**Repository state:** Documentation-only initial commit. Zero harness code implemented. Zero changes to stock Hermes or live fleet hosts.

---

## 1. Current State

### Completed & Accepted
- Evaluated Hermes Zero feasibility against stock Hermes (`NousResearch/hermes-agent` @ `2d275bd138`).
- Evaluated 8 systems (`Hermes`, `Pi`, `T3 Code`, `Codex`, `Claude Code`, `OpenCode`, `Aider`, `Goose`) across source/license, architecture, execution model, extensibility, context management, security boundaries, and inference economics.
- Evaluated 7 distributed/specialist architectures (declarative profiles, ephemeral workers, persistent agents, actor models, external harness adapters, capability routing, workflow graphs) and 5-axis decoupling (Identity, State, Execution, Model, Host).
- Reconciled all owner corrections (`ADR-0003`):
  1. Resource leases are coordinator-enforced, not automatically kernel-enforced; all access paths must respect them or be isolated behind the broker.
  2. Persistent host nodes still consume unmeasured idle RAM and control-plane/OS network traffic; the invariant is zero idle inference and zero unsolicited provider/catalog egress.
  3. Durable messaging + idempotency keys yield at-most-once coordinator replay, not exactly-once external side effects.
  4. All projected `honk-core` resource metrics remain unmeasured design targets until profiled.
- Consolidated authoritative project docs in `Honk-Industries/honk-core` (`README.md`, `ARCHITECTURE.md`, `RESEARCH.md`, `BENCHMARK.md`, `HANDOFF.md`, `ADR/0001-0004`).

### Preserved Local Research Artifacts (Outside This Repo)
Original local investigation reports were left untouched in their original locations on the workstation (not copied here to avoid duplicating superseded drafts or leaking private session IDs):
- `~/Hermes Projects/openrouter-cost-accounting-audit-2026-12-18.md`
- `~/Hermes Projects/honk-industries/UPSTREAM-FEATURE-REQUEST-STATEFUL-MCP-SESSION-EXCLUSIVITY.md`
- `~/Hermes Projects/honk-industries/REA-SPECIALIST-PROFILE-ARCHITECTURE.md`
- `~/Hermes Projects/honk-industries/REA-PROFILE-CONFIG-DRIFT-20261218.md`
- `~/Hermes Projects/honk-industries/HONK-INDUSTRIES-INFRASTRUCTURE-ASSET-REGISTER.md`
- `~/Hermes Projects/honk-industries/hermes-specialist-fleet/`
- `~/Hermes Projects/honk-industries/fleet-optimization-2026-12-18/`

---

## 2. Unresolved Questions & Verification Gaps

1. **Empirically unmeasured S0 metrics:** Live cold/warm spawn latency, peak/idle RSS, CPU time, disk writes, wire JSON byte dumps, and 15-minute idle egress for `H0-Py`, `H0-CLI`, `CR-0`, `H-Stock`, `H-Prod`, `Ref-Pi`, `Ref-OC`, and `Ref-Codex`.
2. **Unconfirmed Hermes edge paths (verify in S0):**
   - Exact detach behavior of `hermes chat -Q` in `hermes_cli/gateway_chat.py` and exact parser flag spelling (`--ignore-rules`).
   - Exact wire effect of `prompt_caching.idle_warming` vs `cache_ttl: "off"`.
   - Exact non-inference startup/idle egress destinations under isolated `HERMES_HOME`.
3. **Unverified OpenRouter wire fields (verify in S1):** Exact presence and schema of `usage.cost`, `usage.cost_details.upstream_inference_cost`, `X-OpenRouter-Cache-Status`, and `response.provider` under streaming vs non-streaming pinned Flex/Spot routes.
4. **Rust vs Go final confirmation (gate at end of Phase 0):** Rust is the accepted primary target for Phase 1+ (`ARCHITECTURE.md`, `ADR-0001`); confirm cross-compilation ergonomics for FreeBSD 15.2 (`amd64`) and macOS (`arm64`) before writing Phase 1 code.
5. **Brokered resource isolation design (Phase 3):** Define the exact local credential/socket isolation mechanism (e.g., dedicated socket permissions or broker-owned MCP child) so direct CLI/shell paths cannot bypass `honk-node` leases for stateful MCP servers.

---

## 3. Exact Next Steps (Phase 0 / Stage S0 First)

Do **not** skip directly to Phase 1 Rust code or paid API runs. Execute in strict order upon owner authorization:

1. **Create a clean Phase 0 harness directory** inside this repo (e.g., `bench/phase0/`) or an isolated scratch dir (per owner preference):
   - `proxy.py`: zero-dependency Python 3 stdlib loopback recording proxy (`127.0.0.1`) with mock OpenRouter mode (S0), live OpenRouter forwarder (S1-S2), header-secret stripping, JSONL wire capture, and hard USD circuit breaker.
   - `clean_room_t0.py`: ~250 LOC zero-dependency Python 3 stdlib stateless inference runner (`CR-0`).
   - `hermes_zero_config.yaml`: isolated `HERMES_HOME` config for `H0-Py` and `H0-CLI`.
   - `run_s0.py`: reproducible Stage S0 runner measuring all 9 metrics in `BENCHMARK.md` across `CR-0`, `H0-Py`, `H0-CLI`, `H-Stock`, `H-Prod` (read-only snapshot), and local `pi` / `opencode` / `codex`.
2. **Execute Stage S0 (`$0.00` spend):** Record real measurements, resolve the 3 unconfirmed Hermes edge cases above, and update `RESEARCH.md` and `ADR-0004` verification status with exact command outputs and artifacts.
3. **Request owner sign-off before Stage S1** (pinned OpenRouter DeepSeek run, `$1.50` proxy-enforced hard cap).
4. **Review Phase 0 Go/No-Go gate** (`BENCHMARK.md` section 5) before starting Phase 1 Rust `honk-core` implementation.

---

## 4. Constraints Carrying Forward

- **Do not modify stock Hermes** (`~/.hermes/hermes-agent`, live `~/.hermes/config.yaml`, or specialist profiles) and do not integrate the uncommitted `fix/openrouter-variant-cost-accounting` worktree.
- **No paid API calls without explicit owner authorization and proxy hard cap enabled.**
- **Never commit secrets, API keys, raw session IDs, Tailscale IPs, or personal data** to this repository.
- **Update ADR verification status** using real execution outputs; supersede rather than silently rewriting accepted ADRs.
