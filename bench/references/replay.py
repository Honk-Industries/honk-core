#!/usr/bin/env python3
"""Can a source reference be followed by what the model was shown, instead of by its number?

usage: replay.py --exports DIR --files DIR [--repo DIR] [--json FILE]
       replay.py --any REPO REVISION FOLDER ENDING FIRST [--json FILE]    test 3 alone, from commit FIRST

  --exports  threads as `skein export` prints them, one .json each
  --files    the files outside the repository that the threads read
No model, no network. PROTOCOL.md says what is measured and was written before the first run.
"""
import argparse, collections, json, os, random, re, shlex, subprocess, sys

SEEN_AT = "ef97e40"  # main when the four threads ran
NEAR, REACH = 2, 6  # neighbours asked on each side, and how far away they may stand
CUT = re.compile(r"\[\d+ bytes omitted\]")
REF = re.compile(r"((?:[\w.-]+/)*[\w.-]+\.(?:rs|md|log|toml|py)):(\d+(?:\s*[-–]\s*\d+)?(?:,\s*\d+(?:\s*[-–]\s*\d+)?)*)")


def substantial(s):
    return len(s.strip()) > 8


# ---- What the model was shown ----


def pieces(command):
    """What each part of a command prints, as far as it is certain: ('nl', file, lo, hi),
    ('hits', file or None) or ('other',). After a change of folder no file is certain."""
    if re.search(r"\b(cd|pushd|popd)\b", command):
        return [("other",)]
    lex = shlex.shlex(command, posix=True, punctuation_chars=";|&")
    lex.whitespace_split = True
    parts, words = [], [[]]
    for t in list(lex) + [";"]:
        if t in (";", "&&"):
            parts.append(words)
            words = [[]]
        elif t == "|":
            words.append([])
        else:
            words[-1].append(t)
    out = []
    for stages in parts:
        first, rest = stages[0], stages[1:]
        if first[:2] == ["nl", "-ba"] and len(first) == 3 and not rest:
            out.append(("nl", first[2], 1, None))
        elif first[:2] == ["nl", "-ba"] and len(first) == 3 and len(rest) == 1 and rest[0][:2] == ["sed", "-n"]:
            spans = [re.fullmatch(r"(\d+),(\d+)p", s) for s in rest[0][2].split(";")]
            if all(spans):
                out += [("nl", first[2], int(m[1]), int(m[2])) for m in spans]
            else:
                out.append(("other",))
        elif first and first[0] in ("rg", "grep") and any(re.fullmatch(r"-\w*n\w*", w) for w in first[1:]) and all(r and r[0] == "head" for r in rest):
            args, skip = [], False
            for w in first[1:]:
                if skip:
                    skip = False
                elif w == "--glob":
                    skip = True
                elif not w.startswith("-"):
                    args.append(w)
            files = args[1:]
            out.append(("hits", files[0] if len(files) == 1 and files[0] != "." else None))
        else:
            out.append(("other",))
    return out


def shown(command, output):
    """[(file, line, text)] for every whole line whose file and number are certain."""
    lines = output.split("\n")
    cut = [i for i, l in enumerate(lines) if CUT.fullmatch(l.strip())]
    if len(cut) > 1:
        return []
    head, tail = (lines[: max(0, cut[0] - 1)], lines[cut[0] + 2 :]) if cut else (lines, [])
    plan = pieces(command)
    got = []
    nl = [p for p in plan if p[0] == "nl"]
    number = lambda l: (lambda m: (int(m[1]), m[2]) if m else None)(re.fullmatch(r"\s*(\d+)\t(.*)", l, re.S))
    # Forward from the start: a line continues its piece or begins the next one.
    at, last = -1, None
    for l in head:
        if not (m := number(l)) or not nl:
            continue
        n, text = m
        if at >= 0 and last is not None and n == last + 1 and (nl[at][3] is None or n <= nl[at][3]):
            pass
        elif at + 1 < len(nl) and n == nl[at + 1][2]:
            at += 1
        else:
            break
        last = n
        got.append((nl[at][1], n, text))
    # Backward from the end, behind a cut.
    at, last = len(nl), None
    for l in reversed(tail):
        if not (m := number(l)) or not nl:
            continue
        n, text = m
        if last is not None and n == last - 1 and n >= nl[at][2]:
            pass
        elif at - 1 >= 0 and (last is None or last == nl[at][2]) and n >= nl[at - 1][2] and (nl[at - 1][3] is None or n <= nl[at - 1][3]):
            at -= 1
        else:
            break
        last = n
        got.append((nl[at][1], n, text))
    hits = [p for p in plan if p[0] == "hits"]
    if len(hits) == 1:
        for l in head + tail:
            if number(l):
                continue
            if hits[0][1]:
                # One file: with or without its name, depending on the program.
                m = re.match(re.escape(hits[0][1]) + r":(\d+):(.*)", l) or re.match(r"(\d+):(.*)", l)
                if m:
                    got.append((hits[0][1], int(m[1]), m[2]))
            elif m := re.match(r"([^\s:]*[A-Za-z][^\s:]*):(\d+):(.*)", l):
                got.append((m[1], int(m[2]), m[3]))
    return [(os.path.normpath(f), n, t.rstrip()) for f, n, t in got]


def references(export):
    """Each reference of a thread once per reply, with every line shown before that reply."""
    seen, commands, out = collections.defaultdict(dict), {}, []
    for r in export["records"]:
        e, o = r.get("effect", {}), r.get("outcome", {})
        if r["kind"] == "intent" and e["effect"] == "tool":
            commands[r["id"]] = json.loads(e["function"]["arguments"]).get("command", "")
        elif r["kind"] == "receipt" and o["outcome"] == "tool":
            body = json.loads(o["content"])
            for f, n, t in shown(commands[r["id"]], body.get("output", "")):
                seen[f][n] = t
        elif r["kind"] == "receipt" and o["outcome"] == "model" and o.get("text"):
            found = []
            for m in REF.finditer(o["text"]):
                for part in m[2].split(","):
                    ends = [int(x) for x in re.findall(r"\d+", part)]
                    ref = (os.path.normpath(m[1]), ends[0], ends[-1])
                    if ref not in found:
                        found.append(ref)
            out += [(f, a, b, dict(seen[f])) for f, a, b in found]
    return out


# ---- The rules. Each gives ('here', shift), ('changed',) or ('unsure',). ----


def places(ref, now):
    """Shifts at which every shown line of the reference stands, word for word."""
    _, a, b, seen = ref
    want = [(n, seen[n]) for n in range(a, b + 1) if n in seen]
    n0, t0 = max(want, key=lambda w: len(w[1]))
    line = lambda n: now[n - 1] if 1 <= n <= len(now) else None
    return [d for d in (i + 1 - n0 for i, t in enumerate(now) if t == t0) if all(line(n + d) == t for n, t in want)]


def by_number(ref, now):
    return ("here", 0) if ref[2] <= len(now) else ("unsure",)


def by_text(ref, now):
    """The nearest place that has the text."""
    at = places(ref, now)
    return ("here", min(at, key=abs)) if at else ("changed",)


def by_most_neighbours(ref, now):
    """Round two: the cited text must name something, and most neighbours must agree."""
    _, a, b, seen = ref
    if not any(re.search(r"\w", seen.get(n, "")) for n in range(a, b + 1)):
        return ("unsure",)
    return by_text_and_neighbours(ref, now, most=True)


def by_text_and_neighbours(ref, now, most=False):
    """One place only, vouched for by lines around it. Otherwise it does not say."""
    _, a, b, seen = ref
    at = places(ref, now)
    if not at:
        return ("changed",)
    near = []
    for way in (range(a - 1, a - 1 - REACH, -1), range(b + 1, b + 1 + REACH)):
        near += [n for n in way if substantial(seen.get(n, ""))][:NEAR]
    agree = lambda d: sum(1 <= n + d <= len(now) and now[n + d - 1] == seen[n] for n in near)
    best = sorted(((agree(d), d) for d in at), reverse=True)
    score, d = best[0]
    own = sum(substantial(seen.get(n, "")) for n in range(a, b + 1))
    if len(best) > 1 and best[1][0] == score or near and not score or own + score < 2:
        return ("unsure",)
    if most and 2 * score <= len(near) and near:
        return ("unsure",)
    return ("here", d)


RULES = {"number": by_number, "text": by_text, "text and neighbours": by_text_and_neighbours, "most neighbours": by_most_neighbours}


# ---- What is true ----


def truth(ref, where):
    """`where(n)` is the line's place now, or None if it was removed or edited. Only lines that
    were shown count: about the others a rule can say nothing, and must say that it cannot."""
    _, a, b, seen = ref
    to = {(where(n) or 10**9 * n) - n for n in range(a, b + 1) if n in seen}
    return ("here", to.pop()) if len(to) == 1 and max(map(abs, to), default=0) < 10**8 else ("changed",)


def judge(said, true):
    if said == ("unsure",):
        return "did not say"
    if said[0] == "here":
        return "right place" if said == true else "WRONG PLACE"
    return "rightly changed" if true == ("changed",) else "wrongly changed"


def git(repo, *a):
    return subprocess.run(["git", "--no-pager", "-C", repo, *a], capture_output=True, text=True, check=True).stdout


def split(text):
    """The lines of a file, whether or not it ends with a line break."""
    return [l.rstrip() for l in (text[:-1] if text.endswith("\n") else text).split("\n")]


class History:
    def __init__(self, repo, tip="c1a4574"):
        self.repo, self.files, self.steps = repo, {}, {}
        self.commits = git(repo, "rev-list", "--first-parent", "--reverse", tip).split()
        self.seen = next((i for i, c in enumerate(self.commits) if c.startswith(SEEN_AT)), None)

    def file(self, i, f):
        if (i, f) not in self.files:
            r = subprocess.run(["git", "-C", self.repo, "show", f"{self.commits[i]}:{f}"], capture_output=True)
            self.files[i, f] = None if r.returncode else split(r.stdout.decode())
        return self.files[i, f]

    def step(self, i, j, f):
        """Lines of f in i to lines in j, by Git's own comparison. Independent of the rules."""
        if (i, j, f) not in self.steps:
            text = git(self.repo, "diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--patience", "-U0", self.commits[i], self.commits[j], "--", f)
            moved, at, shift = {}, 1, 0
            for m in re.finditer(r"(?m)^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", text):
                old, n, new, k = int(m[1]), int(m[2] or 1), int(m[3]), int(m[4] or 1)
                first = old if n else old + 1
                moved.update({x: x + shift for x in range(at, first)})
                at, shift = first + n, shift + k - n
            moved.update({x: x + shift for x in range(at, len(self.file(i, f)) + 1)})
            self.steps[i, j, f] = moved
        return self.steps[i, j, f]

    def where(self, i, j, f):
        way = 1 if j > i else -1
        def go(n):
            for k in range(i, j, way):
                n = self.step(k, k + way, f).get(n)
                if n is None:
                    return None
            return n
        return go


# ---- Changes made on purpose. Each gives the new lines as (origin or None, text). ----


def changes(ref, lines, rng):
    _, a, b, seen = ref
    base = list(enumerate(lines, 1))
    i, j = a - 1, b
    block = base[i:j]
    other = lambda: (None, rng.choice(lines))
    new = lambda: (None, f"// added {rng.random()}")
    copy = lambda part: [(None, t) for _, t in part]
    edit = lambda x: (None, x[1] + "x")
    known = [n for n in range(a, b + 1) if n in seen]
    hidden = [n for n in range(a, b + 1) if n not in seen]
    replace = lambda n: base[: n - 1] + [edit(base[n - 1])] + base[n:]
    outside = [k for k in range(len(base) + 1) if k < i - REACH or k > j + REACH] or [0, len(base)]
    spot = lambda: rng.choice(outside)
    yield "untouched", base
    yield "seven lines added on top", [new() for _ in range(7)] + base
    far = list(base)
    for k in sorted(rng.sample(outside, min(10, len(outside))), reverse=True):
        if rng.random() < 0.5 or k >= len(far):
            far.insert(k, other())
        else:
            del far[k]
    yield "ten edits elsewhere in the file", far
    yield "both neighbours on each side rewritten", base[: max(0, i - 2)] + [edit(x) for x in base[max(0, i - 2) : i]] + block + [edit(x) for x in base[j : j + 2]] + base[j + 2 :]
    yield "one character changed in a cited line", replace(rng.choice(known))
    if hidden:
        yield "one character changed in a line never shown", replace(rng.choice(hidden))
    if len(known) > 1:
        k = rng.randrange(known[0], known[-1])
        yield "a line added inside", base[:k] + [new()] + base[k:]
    yield "deleted", base[:i] + base[j:]
    k = spot()
    yield "moved elsewhere alone", base[:k] + block + base[k:i] + base[j:] if k <= i else base[:i] + base[j:k] + block + base[k:]
    wide = base[max(0, i - REACH) : j + REACH]
    yield "copied with its surroundings, above", copy(wide) + base
    k = spot()
    touched = replace(rng.choice(known))
    yield "copied alone, then the original edited", touched[:k] + copy(block) + touched[k:]
    yield "copied with its surroundings, then the original edited", copy(wide) + touched


def any_lines(h, gap, folder, ending, first, every, disagree):
    """Test 3: any lines at all, as if the whole file had been shown."""
    tallies = {(r, n): collections.Counter() for r in RULES for n in (1, 3, 8)}
    for i in range(first, len(h.commits) - gap, every):
        for f in git(h.repo, "ls-tree", "-r", "--name-only", h.commits[i], folder).split("\n"):
            old = h.file(i, f) if f.endswith(ending) else None
            if old is None or any(h.file(k, f) is None for k in range(i, i + gap + 1)) or h.file(i + gap, f) == old:
                continue
            seen, where = dict(enumerate(old, 1)), h.where(i, i + gap, f)
            for n in (1, 3, 8):
                for a in range(1, len(old) - n + 2, n):
                    ref = (f, a, a + n - 1, seen)
                    true = truth(ref, where)
                    for name, rule in RULES.items():
                        said = rule(ref, h.file(i + gap, f))
                        v = judge(said, true)
                        tallies[name, n][v] += 1
                        if "neighbours" in name and v == "WRONG PLACE":
                            disagree.append((f"any lines, {gap} later", name, f"{h.commits[i][:7]}..{h.commits[i + gap][:7]}", f, a, a + n - 1, said, true))
    return tallies


def main():
    if sys.argv[1:2] == ["--any"]:
        repo, tip, folder, ending, first = sys.argv[2:7]
        h, disagree, tables = History(repo, tip), [], {}
        every = 5 if len(h.commits) < 200 else len(h.commits) // 40
        print(f"{len(h.commits)} commits, one start in every {every}")
        for gap in (1, 10):
            tables[gap] = {str(k): dict(v) for k, v in any_lines(h, gap, folder, ending, int(first), every, disagree).items()}
            print(f"\nany lines of changed files, {gap} commits later")
            for k, v in tables[gap].items():
                print(f"  {k}: " + ", ".join(f"{a} {b}" for a, b in sorted(v.items())))
        if sys.argv[7:8] == ["--json"]:
            json.dump({"tables": tables, "disagree": disagree}, open(sys.argv[8], "w"), indent=1)
        return
    p = argparse.ArgumentParser()
    p.add_argument("--exports", required=True)
    p.add_argument("--files", required=True)
    p.add_argument("--repo", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "../.."))
    p.add_argument("--json")
    o = p.parse_args()
    h = History(o.repo)
    refs, result = [], {}
    for f in sorted(os.listdir(o.exports)):
        if f.endswith(".json"):
            refs += [(f[:-5], r) for r in references(json.load(open(os.path.join(o.exports, f))))]

    # Two threads read the repository, two a private folder. A name can exist in both.
    outside = {t for t, r in refs if h.file(h.seen, r[0]) is None}

    def original(thread, f):
        return split(open(os.path.join(o.files, f), errors="replace").read()) if thread in outside else h.file(h.seen, f)

    print(f"{len(refs)} references in {len({t for t, _ in refs})} threads")
    # The evidence must agree with the file as it was, or nothing after this means anything.
    bad = total = 0
    for t, (f, a, b, seen) in refs:
        lines = original(t, f)
        total += len(seen)
        bad += sum(n > len(lines) or lines[n - 1] != s for n, s in seen.items())
    print(f"shown lines that differ from the file as it was: {bad} of {total}")
    if bad:
        sys.exit("void: the evidence was read wrongly, or is not about these files")
    share = lambda r: sum(n in r[3] for n in range(r[1], r[2] + 1))
    whole = [x for x in refs if share(x[1]) == x[1][2] - x[1][1] + 1]
    none = [x for x in refs if share(x[1]) == 0]
    part = [x for x in refs if x not in whole and x not in none]
    print(f"shown whole {len(whole)}, in part {len(part)}, never {len(none)}")
    for t, r in part + none:
        print(f"  {t} {r[0]}:{r[1]}-{r[2]}: {share(r)} of {r[2] - r[1] + 1} lines shown")
    threads = sorted({t for t, _ in refs})
    cited = [{"thread": threads.index(t) + 1, "file": "private" if t in outside else r[0], "first": r[1], "last": r[2], "shown": share(r)} for t, r in refs]
    refs = [x for x in refs if x not in none]

    def table(title, tallies):
        print(f"\n{title}")
        for key, tally in tallies.items():
            print(f"  {key}: " + ", ".join(f"{k} {v}" for k, v in sorted(tally.items())))
        result[title] = {str(k): dict(v) for k, v in tallies.items()}

    # 1. Today, and every version of the repository.
    here = [x for x in refs if x[0] not in outside]
    disagree = []
    for title, span in [("today", [len(h.commits) - 1]), ("every later version", range(h.seen + 1, len(h.commits))), ("every earlier version", range(h.seen))]:
        tallies = {r: collections.Counter() for r in RULES}
        for t, ref in here:
            for j in span:
                now = h.file(j, ref[0])
                if now is None or any(h.file(k, ref[0]) is None for k in range(min(j, h.seen), max(j, h.seen))):
                    continue
                true = truth(ref, h.where(h.seen, j, ref[0]))
                for name, rule in RULES.items():
                    said = rule(ref, now)
                    v = judge(said, true)
                    tallies[name][v] += 1
                    if name != "number" and v in ("WRONG PLACE", "wrongly changed"):
                        disagree.append((title, name, h.commits[j][:7], *ref[:3], said, true))
        table(f"history, {title}, {len(here)} references", tallies)
    tallies = {r: collections.Counter() for r in RULES}
    for t, ref in refs:
        if t in outside:
            for name, rule in RULES.items():
                tallies[name][judge(rule(ref, original(t, ref[0])), ("here", 0))] += 1
    table("files that did not change", tallies)

    # 2. Changes made on purpose, where the truth is known by construction.
    by = {r: collections.defaultdict(collections.Counter) for r in RULES}
    rng = random.Random(20261223)
    for t, ref in refs:
        for _ in range(20):
            for what, lines in changes(ref, original(t, ref[0]), rng):
                now, at = [x[1] for x in lines], {x[0]: k for k, x in enumerate(lines, 1) if x[0]}
                for name, rule in RULES.items():
                    by[name][what][judge(rule(ref, now), truth(ref, at.get))] += 1
    for name in RULES:
        table(f"changes made on purpose, by {name}", by[name])

    # 3. Any lines at all: many more chances to be wrong.
    for gap in (1, 10):
        table(f"any lines of changed files, {gap} commits later", any_lines(h, gap, "src", ".rs", 0, 5, disagree))

    print(f"\n{len(disagree)} places where a rule and Git disagree, to be read by a person")
    if o.json:
        json.dump({"evidence": {"lines compared": total, "lines that differ": bad}, "references": cited, "tables": result, "disagree": disagree}, open(o.json, "w"), indent=1)


if __name__ == "__main__":
    main()
