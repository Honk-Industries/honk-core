#!/usr/bin/env python3
"""How the owner worked, as counts. Prints and writes aggregates only: no text, title, path or name.
The result goes to scratch/private, which Git ignores: counts of private use are not published (L-21).

Reads two archived Hermes databases (opened read-only and immutable) and omp's session files.
Everything after CUTOFF is left out, so that this audit does not measure itself.

    python3 measure_use.py --hermes DB [DB ...] --omp SESSIONS_FOLDER [--remote-log FILE]

Definitions
  turn      from one message of the owner to the last thing that happened before his next one.
            Waiting for an approval or for a child is inside it. Turns with no model call are left out.
  midway    a message that arrived while a turn was running (Hermes: display_kind 'steer';
            omp: the flag 'steering')
"""

import argparse
import collections
import datetime as dt
import glob
import json
import math
import os
import re
import sqlite3
from pathlib import Path

CUTOFF = dt.datetime(2026, 12, 23, 22, 20, tzinfo=dt.timezone.utc).timestamp()
REMOTE_LINES = 217
INTERACTIVE = "('local','cli','desktop','tui','gui')"
NETWORK = re.compile(r"\bgit\b[^|;&\n]*\b(push|pull|fetch|clone|ls-remote)\b"
                     r"|(^|[\s;&|(])(gh|ssh|scp|rsync|mosh|curl|wget|npm|npx|pnpm|brew|pip3?|uv)\s", re.M)
SELF = re.compile(r"hermes|honk|skein|model stack|testbench|tmux|gateway|openrouter|delegat|subagent|"
                  r"compression|codex|omp\b|tern|agent", re.I)


def pct(values, ps=(50, 90, 95, 99, 100)):
    v = sorted(values)
    # nearest rank
    return {f"p{p}": round(v[max(0, math.ceil(p / 100 * len(v)) - 1)], 2) for p in ps} if v else None


def most_at_once(spans):
    now = most = 0
    for _, step in sorted([(a, 1) for a, _ in spans] + [(b, -1) for _, b in spans]):
        now += step
        most = max(most, now)
    return most


def turn_facts(turns):
    turns = [t for t in turns if t["model"]]
    minutes = [(t["t1"] - t["t0"]) / 60 for t in turns]
    # A span of four hours or more is a turn that was left lying, or one that waited all night.
    whole = [m for m in minutes if m < 240]
    return {
        "turns": len(turns), "minutes": pct(minutes),
        "longer_than_30_min": sum(m > 30 for m in minutes),
        "of_turns_under_4_h": {"hours": round(sum(whole) / 60, 1),
                               "share_of_time_in_turns_over_30_min":
                                   round(sum(m for m in whole if m > 30) / max(1e-9, sum(whole)), 2)},
        "model_calls": pct([t["model"] for t in turns]), "tool_calls": pct([t["tool"] for t in turns]),
        "midway_messages": sum(t["midway"] for t in turns),
        "turns_with_a_midway_message": sum(t["midway"] > 0 for t in turns),
    }


def tool_calls(raw):
    try:
        calls = json.loads(raw)
    except (TypeError, ValueError):
        return
    for c in calls:
        f = c.get("function", c)
        try:
            a = json.loads(f.get("arguments") or "{}")
        except (TypeError, ValueError):
            a = {}
        yield f.get("name"), a if isinstance(a, dict) else {}


def hermes(path):
    db = sqlite3.connect(f"file:{path}?mode=ro&immutable=1", uri=True)
    q = lambda s: db.execute(s).fetchall()
    day = lambda t: dt.datetime.fromtimestamp(t).strftime("%Y-%m-%d")
    out = {"sessions": q("select count(*) from sessions")[0][0],
           "messages": q("select count(*) from messages")[0][0],
           "from_to": [day(x) for x in q("select min(started_at),max(started_at) from sessions")[0]],
           "sessions_by_source": dict(q("select source,count(*) from sessions group by 1 order by 2 desc"))}
    turns, cur, last = [], None, None
    for s, role, kind, t in db.execute(
            f"""select m.session_id,m.role,m.display_kind,m.timestamp from messages m
                join sessions x on x.id=m.session_id where x.source in {INTERACTIVE}
                order by m.session_id,m.id"""):
        if s != last:
            cur, last = None, s
        if role == "user" and kind is None:
            cur = {"t0": t, "t1": t, "model": 0, "tool": 0, "midway": 0}
            turns.append(cur)
        elif cur:
            cur["model"] += role == "assistant"
            cur["tool"] += role == "tool"
            cur["midway"] += kind == "steer"
            cur["t1"] = max(cur["t1"], t or 0)
    out["turns"] = turn_facts(turns)
    kids = q("select started_at,coalesce(ended_at,last_activity_at) from sessions where source='subagent'")
    spans = [(a, b) for a, b in kids if a and b and b > a]
    out["children"] = {
        "count": len(kids), "most_at_once": most_at_once(spans),
        "minutes": pct([(b - a) / 60 for a, b in spans]),
        "per_parent": pct([n for n, in q("select count(*) from sessions where source='subagent' group by parent_session_id")]),
        "on_the_same_model_as_the_parent": dict(
            ("yes" if k else "unknown" if k is None else "no", n) for k, n in
            q("""select s.model=p.model,count(*) from sessions s join sessions p on p.id=s.parent_session_id
                 where s.source='subagent' group by 1"""))}
    args, shell, net = collections.Counter(), 0, 0
    background = over_ten = 0
    for raw, in db.execute("select tool_calls from messages where role='assistant' and tool_calls is not null"):
        for name, a in tool_calls(raw):
            if name == "delegate_task":
                for t in a["tasks"] if isinstance(a.get("tasks"), list) else []:
                    args.update(t.keys() if isinstance(t, dict) else [])
                if a.get("message"):
                    args["(message to a running child)"] += 1
            if name == "terminal":
                shell += 1
                net += bool(NETWORK.search(str(a.get("command", ""))))
                background += bool(a.get("background"))
                over_ten += (a.get("timeout") or 0) > 600
    out["what_a_child_was_given"] = dict(args.most_common(8))
    out["shell"] = {"commands": shell, "naming_a_network_program": round(net / max(1, shell), 3),
                    "in_the_background": background, "asked_for_more_than_10_min": over_ten}
    used = dict(q("select tool_name,count(*) from messages where role='tool' group by 1"))
    pick = ["session_search", "vision_analyze", "clarify", "memory", "journal", "skill_view", "web_search",
            "web_extract", "browser_exec", "computer_use", "delegate_task", "todo_list"]
    out["tool_results"] = {k: used.get(k, 0) for k in pick}
    out["tool_results"]["any fastmail"] = sum(n for k, n in used.items() if k and "fastmail" in k)
    out["tool_results"]["any rea"] = sum(n for k, n in used.items() if k and "__rea__" in k)
    out["sessions_using"] = {k: q(f"select count(distinct session_id) from messages where tool_name='{k}'")[0][0]
                             for k in ("session_search", "vision_analyze", "clarify", "journal", "browser_exec")}
    out["model_calls_by_purpose"] = {(k or "main"): n for k, n in q(
        "select task,sum(api_call_count) from session_model_usage group by 1 order by 2 desc")}
    out["usage_rows"] = q("select count(*) from session_model_usage")[0][0]
    # Any value at all, zero included
    out["usage_rows_with_an_actual_cost"] = q("select count(*) from session_model_usage where actual_cost_usd is not null")[0][0]
    out["usage_rows_with_an_actual_cost_above_zero"] = q("select count(*) from session_model_usage where actual_cost_usd>0")[0][0]
    out["cron"] = dict(q("select end_reason,count(*) from sessions where source='cron' group by 1"))
    out["marked_outcome_unknown"] = q("select count(*) from messages where effect_disposition='unknown'")[0][0]
    models = collections.defaultdict(set)
    for s, m in q(f"""select u.session_id,u.model from session_model_usage u join sessions x on x.id=u.session_id
                      where u.task='' and x.source in {INTERACTIVE}"""):
        models[s].add((m or "").split(":")[0])
    out["interactive_sessions_with_more_than_one_main_model"] = [sum(len(v) > 1 for v in models.values()), len(models)]
    titles = [t or "" for t, in q(f"select title from sessions where source in {INTERACTIVE} and message_count>2")]
    out["titles_naming_the_harness_itself"] = [sum(bool(SELF.search(t)) for t in titles), len(titles)]
    ids = {i for i, in q("select id from sessions")}
    return out, ids


def omp(folder, remote):
    files = glob.glob(os.path.join(folder, "**/*.jsonl"), recursive=True)
    when = lambda r: dt.datetime.fromisoformat(r["timestamp"].replace("Z", "+00:00")).timestamp()
    depth = os.path.join(folder, "x/y").count("/")
    out, turns, waits, answers, kinds = {}, [], [], collections.Counter(), collections.Counter()
    children, shell, net, biggest = collections.defaultdict(list), 0, 0, {}
    tools, purpose = collections.Counter(), collections.Counter()
    replies, claude, switched, full = collections.Counter(), collections.Counter(), [], []
    count, requests = collections.Counter(), 0
    for f in files:
        rs = []
        for line in open(f, errors="replace"):
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if "timestamp" not in r or when(r) < CUTOFF:
                rs.append(r)
        stamps = [when(r) for r in rs if "timestamp" in r]
        if not stamps:
            continue
        lead = f.count("/") == depth
        count["conversations" if lead else "children"] += 1
        if not lead:
            children[os.path.dirname(f)].append((stamps[0], stamps[-1]))
        cur, asked = None, {}
        for r in rs:
            data = r.get("data") or {}
            if r.get("customType") == "tool_approval_requested":
                asked[data.get("toolCallId")] = when(r)
                requests += 1
            if r.get("customType") == "tool_approval_resolved" and data.get("toolCallId") in asked:
                how = ("approved" if data.get("approved") else
                       "nobody there to ask" if "no interactive" in str(data.get("reason")) else "refused")
                answers[how] += 1
                if how != "nobody there to ask":
                    waits.append(when(r) - asked[data["toolCallId"]])
                del asked[data["toolCallId"]]  # an answer counts once
            if r.get("type") in ("model_change", "compaction"):
                kinds[r["type"]] += 1
                if r["type"] == "compaction":
                    full.append(r.get("tokensBefore"))
                elif lead and r.get("role") in ("temporary", "default"):
                    switched.append(f)
            if r.get("type") == "model_usage":
                purpose[r.get("purpose")] += 1
            if r.get("type") != "message":
                continue
            m, t = r["message"], when(r)
            if m["role"] == "assistant":
                u = m.get("usage") or {}
                replies[m.get("model")] += 1
                if m.get("api") == "anthropic-messages":
                    claude["replies"] += 1
                    for k in ("input", "output", "cacheRead", "cacheWrite"):
                        claude[k] += u.get(k) or 0
                    claude["kept_1h"] += (u.get("cttl") or {}).get("ephemeral1h") or 0
                    claude["usd"] += (u.get("cost") or {}).get("total") or 0
                size = sum(u.get(k) or 0 for k in ("input", "cacheRead", "cacheWrite"))
                biggest[f] = max(biggest.get(f, 0), size)
                for c in m["content"]:
                    if isinstance(c, dict) and c.get("type") == "toolCall":
                        tools[c["name"]] += 1
                        if c["name"] == "bash":
                            shell += 1
                            net += bool(NETWORK.search(str(c["arguments"].get("command", ""))))
            if not lead:
                continue
            if m["role"] == "user" and m.get("attribution") == "user":
                if m.get("steering"):
                    if cur:
                        cur["midway"] += 1
                    count["midway_messages"] += 1
                    continue
                count["other_messages_of_the_owner"] += 1
                cur = {"t0": t, "t1": t, "model": 0, "tool": 0, "midway": 0}
                turns.append(cur)
            elif cur:
                cur["model"] += m["role"] == "assistant"
                cur["tool"] += m["role"] == "toolResult"
                cur["t1"] = max(cur["t1"], t)
    out.update(count)
    out["turns"] = turn_facts(turns)
    out["children_most_at_once"] = max((most_at_once(v) for v in children.values()), default=0)
    out["children_per_parent"] = sorted(len(v) for v in children.values())
    out["approvals"] = {"asked": requests, **answers, "seconds": pct(waits),
                        "answered_within_3_s": sum(w < 3 for w in waits),
                        "hours_waited": round(sum(waits) / 3600, 1), "longest_minutes": round(max(waits) / 60)}
    out["shell"] = {"commands": shell, "naming_a_network_program": round(net / shell, 3)}
    lead = [v for f, v in biggest.items() if f.count("/") == depth and v]
    out["conversations_by_largest_request_tokens"] = {
        "all": len(lead), "over_200k": sum(v > 200e3 for v in lead), "over_272k": sum(v > 272e3 for v in lead)}
    out["events"] = dict(kinds)
    out["replies"] = {"all": sum(replies.values()), "by_model": dict(replies.most_common())}
    # Anthropic's list for Opus 5.6 on 2026-12-23, dollars per million: new, kept for 1 h, read again, written
    assert claude["cacheWrite"] == claude["kept_1h"], "not every cache write was for an hour"
    listed = sum(claude[k] * p for k, p in (("input", 4), ("cacheWrite", 8), ("cacheRead", 0.2), ("output", 20))) / 1e6
    out["claude"] = {**claude, "usd": round(claude["usd"], 2), "usd_by_the_published_list": round(listed, 2),
                     "usd_with_a_cache_of_5_min": round(listed - claude["cacheWrite"] * 3 / 1e6, 2)}
    out["models_switched_by_hand"] = [len(switched), len(set(switched))]
    out["shortened_at_tokens"] = sorted(full)
    out["tools"] = dict(tools.most_common(14))
    out["model_calls_nobody_typed_for"] = dict(purpose.most_common(12))
    if remote:
        # The log has no dates, and this audit itself was watched from elsewhere: only what was there at first
        log = "\n".join(Path(remote).read_text(errors="replace").split("\n")[:REMOTE_LINES])
        out["remote_client"] = {"logins": log.count(" logged in"), "said_goodbye": log.count("bye (code 0)"),
                                "connection_lost": log.count("left (connection lost)"),
                                "timed_out": log.count("left (timed out)")}
    return out


p = argparse.ArgumentParser()
p.add_argument("--hermes", nargs="+", required=True)
p.add_argument("--omp", required=True)
p.add_argument("--remote-log")
a = p.parse_args()
result, seen = {"cutoff_utc": "2026-12-23T22:20"}, []
for path in a.hermes:
    facts, ids = hermes(path)
    result["hermes " + facts["from_to"][1]] = facts
    seen.append(ids)
result["sessions_in_more_than_one_hermes_archive"] = len(set.intersection(*seen)) if len(seen) > 1 else 0
result["omp"] = omp(a.omp.rstrip("/"), a.remote_log)
(Path(__file__).parents[2] / "scratch/private/use.json").write_text(json.dumps(result, indent=1) + "\n")
print(json.dumps(result, indent=1))
