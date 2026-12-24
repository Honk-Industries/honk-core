#!/usr/bin/env python3
"""How many lines of the core serve only the old read tool, the strict local cap and its ledger?

Counts whole files, less what the view still uses, and named items from their first line to their
closing brace. Give it a folder with another revision, or it counts this one. Nothing was removed or compiled: this is a list to begin with, not a result.
"""

import re
import sys
from pathlib import Path

SRC = (Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[2]) / "src"
KEEP = {"sandbox.rs": ["struct HomeConfinementParams", "fn normalize_confinement_path_param", "fn resolve_passwd_home",
                       "fn canonicalize_home_param", "fn resolve_home_params_with_env", "fn resolve_home_params"]}
ITEMS = {
    "engine.rs": ["struct ToolExecutionSummary", "struct ReconcileReport", "struct ReadToolArgs", "fn parse_read_tool_args",
                  "fn conservative_prompt_tokens_upper", "fn apply_prompt_transform_overhead", "struct Bound",
                  "fn strict_cap_bound", "fn find_breach", "fn ledger_lineage", "fn run_read", "fn reconcile_thread_to_ledger"],
    "main.rs": ["fn cmd_confined_read", "fn cmd_ledger"],
    "config.rs": ["struct ToolsConfig", "struct ReadToolConfig", "enum PolicyAction", "struct PolicyConfig",
                  "enum ExecutionBackendKind", "impl ExecutionBackendKind", "struct ExecutionConfig",
                  "struct PricingBoundConfig", "struct BudgetConfig", "struct ValidatedPricingBound",
                  "fn validate_policy_config", "fn parse_pricing_bound"],
    "money.rs": ["fn compute_candidate_max_picos"], "http_client.rs": ["fn read_tool_wire_schema"]}


def size(file, item):
    lines = (SRC / file).read_text().splitlines()
    word = item.split()[-1]
    start = next(i for i, x in enumerate(lines) if re.match(rf"(pub(\(crate\))? )?{item.replace(' ', ' +')}\b", x))
    end = next(i for i in range(start, len(lines)) if lines[i] == "}")
    assert word
    return end - start + 1


total = 0
for f in ("ledger.rs", "policy.rs", "sandbox.rs"):
    n = len((SRC / f).read_text().splitlines()) - sum(size(f, i) for i in KEEP.get(f, []))
    total += n
    print(f"{f:16}{n:6}")
for f, items in ITEMS.items():
    n = sum(size(f, i) for i in items)
    total += n
    print(f"{f:16}{n:6}  {len(items)} items")
core = sum(len(p.read_text().splitlines()) for p in SRC.glob("*.rs"))
print(f"{'sum':16}{total:6}  of {core} ({100 * total / core:.0f}%)")
