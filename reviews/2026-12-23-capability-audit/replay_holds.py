#!/usr/bin/env python3
"""How much to set aside for a request whose cost nobody can bound? Replayed on recorded requests.

Offline. Reads omp's session files, writes aggregates only. Costs are omp's own figures, computed
from a price table: they show how well a rule predicts that table, not what a provider billed.
A request without a price or a cost is left out.
Sizes are the token counts reported afterwards. Before sending, Skein would have to estimate them.
What was sent before is ASSUMED to be cached, as it would have to be beforehand. A miss of the rule is
a request that cost more than was set aside, for whatever reason. Usage: python3 replay_holds.py SESSIONS_FOLDER
"""

import collections
import datetime as dt
import glob
import json
import os
import random
import statistics
import sys
from pathlib import Path

CUTOFF = dt.datetime(2026, 12, 23, 22, 20, tzinfo=dt.timezone.utc).timestamp()
OUTPUT = 32_000  # an output limit a route could send

threads = {}
for f in glob.glob(os.path.join(sys.argv[1], "**/*.jsonl"), recursive=True):
    rows = []
    for line in open(f, errors="replace"):
        try:
            r = json.loads(line)
        except ValueError:
            continue
        m = r.get("message") or {}
        if r.get("type") != "message" or m.get("role") != "assistant":
            continue
        if dt.datetime.fromisoformat(r["timestamp"].replace("Z", "+00:00")).timestamp() >= CUTOFF:
            continue
        u = m.get("usage") or {}
        c = u.get("cost") or {}
        n = lambda d, k: d.get(k) or 0
        rows.append({"at": r["timestamp"], "model": m.get("model"), "new": n(u, "input"), "read": n(u, "cacheRead"),
                     "written": n(u, "cacheWrite"), "out": n(u, "output"), "cost": n(c, "total"),
                     "c_new": n(c, "input"), "c_read": n(c, "cacheRead"),
                     "c_written": n(c, "cacheWrite"), "c_out": n(c, "output")})
    threads[f] = [x for x in rows if x["cost"] > 0]

by_model = collections.defaultdict(list)
for rows in threads.values():
    for x in rows:
        by_model[x["model"]].append(x)


def unit(rows, cost, tokens):
    per = [x[cost] / x[tokens] for x in rows if x[tokens] > 50 and x[cost] > 0]
    return statistics.median(per) if per else 0.0


def prices(rows_by_model):
    return {m: {"in": max(unit(v, "c_new", "new"), unit(v, "c_written", "written")),
                "cached": unit(v, "c_read", "read"), "out": unit(v, "c_out", "out")}
            for m, v in rows_by_model.items()}


price = prices(by_model)
rules = collections.defaultdict(list)
for rows in threads.values():
    largest = previous = 0
    before = 0
    for i, x in enumerate(rows):
        p = price[x["model"]]
        size = x["new"] + x["read"] + x["written"]
        known = min(before, size)
        rules["largest cost so far in the thread (ADR-0008 placeholder)"].append((largest, x["cost"], i))
        rules["twice the last cost"].append((2 * previous, x["cost"], i))
        rules["whole prompt as new, output limit"].append((size * p["in"] + OUTPUT * p["out"], x["cost"], i))
        rules["only what was added as new, output limit"].append(
            ((size - known) * p["in"] + known * p["cached"] + OUTPUT * p["out"], x["cost"], i))
        largest, previous, before = max(largest, x["cost"]), x["cost"], size

# The preferred rule again, with prices learned on the first half of each model's requests (by time)
# and tried on the second half
early, later, missed = collections.defaultdict(list), [], 0
for m, v in by_model.items():
    v.sort(key=lambda x: x["at"])
    early[m] = v[:len(v) // 2]
learned = prices(early)
half = {id(x) for v in early.values() for x in v}
for rows in threads.values():
    before = 0
    for x in rows:
        size, p = x["new"] + x["read"] + x["written"], learned[x["model"]]
        known = min(before, size)
        if id(x) not in half and p["out"]:
            hold = (size - known) * p["in"] + known * p["cached"] + OUTPUT * p["out"]
            later.append((hold, x["cost"]))
            # Cost more, and less than half of what was expected from the cache was read from it
            missed += hold < x["cost"] and x["read"] < known / 2
        before = size

out = {"threads": sum(bool(v) for v in threads.values()), "requests": sum(map(len, threads.values())), "rules": {}}
for name, rows in rules.items():
    rng = random.Random(1)
    first = [r for r in rows if r[2] == 0]
    short = lambda pool, k: sum(
        sum(r[0] for r in s) < sum(r[1] for r in s) for s in (rng.sample(pool, k) for _ in range(5000))) / 5000
    out["rules"][name] = {
        "requests_that_cost_more_than_was_set_aside": round(sum(h < c for h, c, _ in rows) / len(rows), 4),
        "set_aside_per_dollar_spent": round(sum(r[0] for r in rows) / sum(r[1] for r in rows), 1),
        "16_drawn_at_random_together_cost_more": short(rows, 16),
        "16_first_requests_together_cost_more": short(first, 16),
        "largest_shortfall_usd": round(max(c - h for h, c, _ in rows), 3)}
short_later = [(h, c) for h, c in later if h < c]
out["preferred_rule_with_prices_from_earlier_requests"] = {
    "requests": len(later), "cost_more_than_was_set_aside": round(len(short_later) / len(later), 4),
    "of_these_less_than_half_the_expected_cache_reads": missed,
    "set_aside_per_dollar_spent": round(sum(h for h, _ in later) / sum(c for _, c in later), 1)}
Path(__file__).with_name("holds.json").write_text(json.dumps(out, indent=1) + "\n")
print(json.dumps(out, indent=1))
