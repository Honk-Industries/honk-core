#!/usr/bin/env python3
"""Do the audit's parts agree with each other, with the repository and with the measurements?

    python3 check.py            from anywhere; the private counts are compared if they are there

Checks: the inventory's words, links and order; that every file, line and section it names exists;
numbers in the texts against the result files; links between the documents; private things that must
not be in here. It does not check that a judgment is right. "The repository" is the revision that was
judged, taken out of Git, so later work does not make the audit wrong.
"""

import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
REPORT = HERE.with_suffix(".md") if HERE.suffix else HERE.parent / (HERE.name + ".md")
JUDGED = "d9f36e4"
folder = tempfile.TemporaryDirectory()
THEN = Path(folder.name)
tar = subprocess.run(["git", "-C", REPO, "archive", JUDGED], capture_output=True, check=True).stdout
subprocess.run(["tar", "-x", "-C", THEN], input=tar, check=True)
wrong = []


def need(ok, what):
    if not ok:
        wrong.append(what)


inv = json.loads((HERE / "capabilities.json").read_text())
order = inv["legend"]["milestones"]
rank = {m: i for i, m in enumerate(order)}
caps = {c["id"]: c for c in inv["capabilities"]}
need(len(caps) == len(inv["capabilities"]), "an id is used twice")
evidence = (HERE / "evidence.md").read_text()
sections = set(re.findall(r"^## (\d+)\.", evidence, re.M))
for i, c in caps.items():
    need(c["owner_use"] in inv["legend"]["owner_use"], f"{i}: owner_use")
    need(c["where"] in inv["legend"]["where"], f"{i}: where")
    need(c["milestone"] in rank, f"{i}: milestone")
    need(c["today"] in ("yes", "part", "no"), f"{i}: today")
    need(c["confidence"] in ("high", "medium", "low"), f"{i}: confidence")
    need(all(0 <= v <= 3 for v in c["cost"].values()) and len(c["cost"]) == 7, f"{i}: cost")
    need(c["evidence"], f"{i}: no evidence")
    need((c["where"] == "decline") <= (c["milestone"] in ("never", "after")), f"{i}: declined but scheduled")
    need((c["milestone"] == "built") <= (c["today"] == "yes" or i == "exec"), f"{i}: built but not there")
    for n in c["needs"]:
        need(n in caps, f"{i}: needs unknown {n}")
        if n in caps and c["milestone"] != "never":
            need(rank[caps[n]["milestone"]] <= rank[c["milestone"]], f"{i} comes before {n}, which it needs")
            need(caps[n]["where"] != "decline", f"{i}: needs {n}, which is declined")
    for e in c["evidence"]:
        if e.startswith("evidence.md#"):
            need(e.split("#")[1] in sections, f"{i}: no section {e}")
            continue
        name, _, line = e.partition(":")
        f = next((p for p in (THEN / name, HERE / name) if p.is_file()), None)
        need(f, f"{i}: no file {name}")
        if f and line:
            text = f.read_text().splitlines()
            need(int(line) <= len(text) and text[int(line) - 1].strip(), f"{i}: nothing at {e}")
    for t in c["touches"]:
        if re.fullmatch(r"I-\d+", t):
            need(re.search(rf"\*\*{t} ", (THEN / "INVARIANTS.md").read_text()), f"{i}: no {t}")
        elif t.startswith("ADR-"):
            need(list((THEN / "ADR").glob(t[4:] + "-*.md")), f"{i}: no {t}")
        else:
            need((THEN / t).is_file(), f"{i}: no {t}")


def circle(i, seen=()):
    if i in seen:
        wrong.append("circle: " + " > ".join((*seen, i)))
        return
    for n in caps[i]["needs"]:
        circle(n, (*seen, i))


for i in caps:
    circle(i)

# Numbers in the texts, against what was measured
texts = {p.name: p.read_text() for p in (REPORT, HERE / "evidence.md", HERE / "proposed-changes.md") if p.is_file()}
need(len(texts) == 3, "a document is missing")
said = "\n".join(texts.values())
holds = json.loads((HERE / "holds.json").read_text())
growth = json.loads((HERE / "probe_growth.json").read_text())
unix = json.loads((HERE / "probe_unix.json").read_text())
inbox = json.loads((HERE / "probe_inbox.json").read_text())
spike = json.loads((HERE / "spike.json").read_text())
route = json.loads((HERE / "probe_route.json").read_text())
old = subprocess.run([sys.executable, HERE / "count_old.py", THEN], capture_output=True, text=True, check=True).stdout
old_total, old_share = re.search(r"sum +(\d+).*\((\d+)%\)", old).groups()
lines = {m: sum(c["core_lines"] or 0 for c in caps.values() if c["milestone"] == m) for m in order}
core = sum(len(p.read_text().splitlines()) for p in (THEN / "src").glob("*.rs"))
after, sofar = {}, core - int(old_total)
for m in ("open", "steer", "change", "delegate", "energy", "further"):
    sofar += lines[m]
    after[m] = sofar
later = [c for c in caps.values() if c["milestone"] != "built"]
free = [c for c in later if not c["core_lines"]]
second = holds["preferred_rule_with_prices_from_earlier_requests"]
about = lambda n: f"{round(n, -2):,}"
rules = list(holds["rules"].values())
facts = [
    f"{holds['requests']:,} recorded requests of {holds['threads']} threads",
    f"| {rules[0]['requests_that_cost_more_than_was_set_aside']:.1%} | {rules[0]['set_aside_per_dollar_spent']} |",
    f"| **{rules[3]['requests_that_cost_more_than_was_set_aside']:.2%}** | **{rules[3]['set_aside_per_dollar_spent']}** |",
    f"{growth[-1]['ms_from_start_to_first_request']:.0f} ms pass from the start",
    f"exit {unix['closed_pipe']['skein_exit']}",
    f"Of the {len(caps)} capabilities, {len(later)} are not built. {len(free)} of these need no new code in the core, and "
    f"{sum(c['where'] == 'decline' for c in free)} of the {len(free)} should not be built",
    f"| Open | +{lines['open']:,}, and about {about(int(old_total))} old ones go | about {about(after['open'])} |",
    f"| Steer | +{lines['steer']:,} | about {about(after['steer'])} |", f"| Change | +{lines['change']:,} | about {about(after['change'])} |",
    f"| Delegate | +{lines['delegate']:,} | about {about(after['delegate'])} |",
    f"| Energy, Further | +{lines['energy'] + lines['further']} | about {about(after['further'])} |",
    f"cost by price list, effort, errors | {spike['anthropic_format']['core_lines_net']} | {spike['anthropic_format']['test_lines_net']} | 0 |",
    f"harmless parameters, reported tier | {spike['routing_choices']['core_lines_net']} | {spike['routing_choices']['test_lines_net']} | 0 |",
    "They went to " + ", ".join(f"`{m}`" for m in route["models_of_three_questions_after_switching_at_the_second"]),
    f"about {about(int(old_total))} lines, {old_share}% (`count_old.py`",
    f"{second['requests']:,} requests, the last rule set aside too little in {second['cost_more_than_was_set_aside']:.2%}. "
    f"All {second['of_these_less_than_half_the_expected_cache_reads']} cases had less than half",
    f"| Messages lost, of {3 * inbox['rounds_with_three_clients']} | {inbox['messages_lost']} |",
    f"| Heard twice | {inbox['messages_heard_twice']} |",
    f"{inbox['vanished_senders_waiting_for_the_next_start']} were heard only at the next start, none was lost",
]
need(all(inbox[k] is True for k in ("stopped_work_stays_stopped", "stopped_between_look_and_lock_stays_stopped", "and_goes_on_when_told_something_new", "looking_creates_nothing"))
     and inbox["vanished_senders_lost_or_doubled"] == 0, "the inbox probe does not hold")
need(round(second["requests"] * second["cost_more_than_was_set_aside"]) == second["of_these_less_than_half_the_expected_cache_reads"],
     "not every miss of the second half had few cache reads")
need(route["the_third_request_carried_the_whole_conversation"] and route["provider_sent"]["only"] == ["google-ai-studio/flex"]
     and route["a_reply_from_another_tier"] == {"exit": 0, "mentioned": False}
     and route["an_edited_role_changes_the_prompt_of_a_running_thread"] and route["another_folder_changes_its_tool_description"],
     "the route probe does not show what the texts say")
private = REPO / "scratch/private/use.json"
if private.is_file():
    use = json.loads(private.read_text())
    a, b, o = use["hermes 2026-12-12"], use["hermes 2026-12-21"], use["omp"]
    ap = o["approvals"]
    facts += [
        f"{a['sessions']:,} sessions, {a['messages']:,} messages", f"{b['sessions']} sessions, {b['messages']:,} messages",
        f"| Turns with at least one model call | {a['turns']['turns']:,} | {b['turns']['turns']} | {o['turns']['turns']} |",
        "| **" + "%** | **".join(str(round(100 * x["turns"]["of_turns_under_4_h"]["share_of_time_in_turns_over_30_min"]))
                                 for x in (a, b, o)) + "%** |",
        f"| Child agents | {a['children']['count']:,} | {b['children']['count']} | {o['children']} |",
        f"| {a['children']['most_at_once']} | {b['children']['most_at_once']} | {o['children_most_at_once']} |",
        "| Children per parent, median and highest | " + " | ".join(
            f"{x:.0f}, {y:.0f}" for x, y in (*((h["children"]["per_parent"]["p50"], h["children"]["per_parent"]["p100"])
                                              for h in (a, b)),
                                             (o["children_per_parent"][(len(o["children_per_parent"]) - 1) // 2],
                                              o["children_per_parent"][-1]))) + " |",
        f"All {a['usage_rows'] + b['usage_rows']:,} rows of both archives hold a zero",
        f"| Asked | {ap['asked']} |", f"| Approved | {ap['approved']} |", f"| **{ap['refused']}** |",
        f"| {ap['answered_within_3_s']} of {ap['approved'] + ap['refused']} |", f"**{ap['longest_minutes']} min**",
        f"All {o['midway_messages']} messages under omp",
        f"| **Claude Opus 5.6** | **{o['claude']['replies']}** |", f"Replies of {o['replies']['all']:,} |",
        f"by hand {o['models_switched_by_hand'][0]} times, in {o['models_switched_by_hand'][1]} conversations",
        f"{a['tool_results']['browser_exec'] + b['tool_results']['browser_exec']} calls in "
        f"{a['sessions_using']['browser_exec'] + b['sessions_using']['browser_exec']} conversations",
        f"{len(o['shortened_at_tokens'])} times, seven of them at {round(o['shortened_at_tokens'][1], -3):,} to {round(o['shortened_at_tokens'][-1], -3):,}",
        f"{a['cron']['cron_suppressed']} of them had nothing to do",
        f"{o['conversations_by_largest_request_tokens']['over_272k']} of "
        f"{o['conversations_by_largest_request_tokens']['all']} omp conversations",
        f"{o['remote_client']['connection_lost']} with a lost connection, {o['remote_client']['timed_out']} by timing out",
    ]
    need(o["claude"]["usd"] == o["claude"]["usd_by_the_published_list"], "omp's cost of Claude is not that of the published list")
    need(not re.search(rf"\${o['claude']['usd']}|\${o['claude']['usd_with_a_cache_of_5_min']}", said), "a total of his spending is in the texts")
    need(all(h["usage_rows"] == h["usage_rows_with_an_actual_cost"] for h in (a, b)), "a row without a cost")
    need(a["usage_rows_with_an_actual_cost_above_zero"] + b["usage_rows_with_an_actual_cost_above_zero"] == 0, "a real cost")
else:
    print("note: the private counts are not here, so the numbers marked † were not compared")
for f in facts:
    need(f in said, f"not in the texts as measured: {f}")
# Links and things that must not be here
for name, text in texts.items():
    base = REPORT.parent if name == REPORT.name else HERE
    for link in re.findall(r"\]\((?!https?:|#)([^)#]+)", text):
        need((base / link).exists(), f"{name}: broken link {link}")
    need("\u2014" not in text, f"{name}: em dash")
for f in [REPORT, *HERE.iterdir()]:
    if f.is_file():
        for what, pattern in {"mail address": r"[\w.]+@[\w-]+\.(me|com|net)", "home folder": r"/Users/(?!\.\.\.)\w",
                              "address on the private network": r"\b100\.\d+\.\d+\.\d+\b",
                              "private program": r"route_specialist|fleet_spend|rea-update|coordination\.db",
                              "key": r"sk-[A-Za-z0-9]{8}|SHA256:"}.items():
            hit = re.search(pattern, f.read_text())
            need(not hit or f.name == "check.py", f"{f.name}: {what}")

print(f"{len(caps)} capabilities, {len(facts)} numbers compared, estimated core lines {lines}, sum {sum(lines.values())}")
print("\n".join("WRONG " + w for w in wrong) or "agrees")
sys.exit(bool(wrong))
