//! Whether a source reference still names what it named. Judged by the text the model was shown,
//! never by the number alone. Nothing here says that a line supports a claim.

use crate::model::{Entry, Ms};
use crate::text::clean;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Neighbours asked on each side, and how far away they may stand.
const NEAR: usize = 2;
pub const REACH: usize = 6;
/// No file that is read here has more lines, so a larger number is no line.
pub const MOST_LINES: usize = 10_000_000;

/// Lines of one file by their number, as they were shown.
pub type Seen = BTreeMap<usize, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stands {
    /// The same text, this many lines further down.
    Here(isize),
    /// The text that was shown does not stand in the file any more.
    Changed,
    /// More than one place fits, or too little was shown to tell.
    Unsure,
    /// No output shows any of these lines.
    Unseen,
    /// There is no such file here.
    Absent,
    /// It may well be there, but the application does not open it.
    Closed,
}

/// Every line of a file that an output showed, each with the entries that showed it.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    lines: HashMap<String, BTreeMap<usize, Vec<(usize, String)>>>,
    /// Lines beside a cut: shown, but perhaps not whole.
    partly: HashMap<String, Vec<(usize, usize)>>,
    /// Entries whose output may have shown lines that cannot be told from it.
    hazy: Vec<(usize, Hazy)>,
}

impl Evidence {
    pub fn of(entries: &[(Ms, Entry)]) -> Self {
        let mut all = Self::default();
        for (i, (_, e)) in entries.iter().enumerate() {
            let Entry::Tool { verb, arg, out, cut, .. } = e else { continue };
            if out.is_empty() {
                continue;
            }
            let got = match verb.as_str() {
                "ran" => shown(arg, out, *cut > 0),
                "read" => whole(arg, out, *cut > 0),
                _ => continue,
            };
            for (path, n, text) in got.lines {
                all.lines.entry(path).or_default().entry(n).or_default().push((i, text));
            }
            for (path, n) in got.partly {
                all.partly.entry(path).or_default().push((i, n));
            }
            if got.hazy != Hazy::Nothing {
                all.hazy.push((i, got.hazy));
            }
        }
        all
    }

    /// Whether entry `by` itself showed this line of this file, and whole.
    pub fn shown_by(&self, by: usize, path: &str, line: usize) -> bool {
        self.lines.get(path).and_then(|f| f.get(&line)).is_some_and(|v| v.iter().any(|(i, _)| *i == by))
    }

    /// Whether a file of this name was read, as far as anything says so.
    pub fn knows(&self, path: &str) -> bool {
        self.lines.contains_key(path) || self.partly.contains_key(path) || self.hazy.iter().any(|h| h.1.names(path))
    }

    /// Whether lines `a` to `b` were, or may have been, read between two entries in a way that
    /// cannot be compared.
    pub fn reread(&self, path: &str, (a, b): (usize, usize), after: usize, by: usize) -> bool {
        let between = |i: &usize| (after + 1..by).contains(i);
        self.hazy.iter().any(|(i, h)| between(i) && h.names(path))
            || self.partly.get(path).into_iter().flatten().any(|(i, n)| between(i) && (a..=b).contains(n))
    }

    /// Of the `missing` lines between `a` and `b` that are not in `seen`: how many may have been
    /// shown before entry `by` all the same.
    pub fn vague(&self, path: &str, (a, b): (usize, usize), seen: &[usize], missing: usize, by: usize) -> usize {
        if self.hazy.iter().any(|(i, h)| *i < by && (matches!(h, Hazy::Any(_)) || h.names(path))) {
            return missing;
        }
        let lines = self
            .partly
            .get(path)
            .into_iter()
            .flatten()
            .filter(|(i, n)| *i < by && (a..=b).contains(n) && !seen.contains(n));
        lines.map(|x| x.1).collect::<HashSet<_>>().len().min(missing)
    }

    /// What had been shown of the lines `a` to `b` and around them before entry `by`, and the
    /// last entry that showed one of the lines themselves.
    pub fn before(&self, path: &str, a: usize, b: usize, by: usize) -> (Seen, Option<usize>) {
        let (mut seen, mut last) = (Seen::new(), None);
        for (n, v) in
            self.lines.get(path).into_iter().flat_map(|f| f.range(a.saturating_sub(REACH)..=b.saturating_add(REACH)))
        {
            if let Some((i, t)) = v.iter().rev().find(|(i, _)| *i < by) {
                seen.insert(*n, t.clone());
                if (a..=b).contains(n) {
                    last = last.max(Some(*i));
                }
            }
        }
        (seen, last)
    }
}

/// Follows lines `a` to `b` to where they stand `now`.
pub fn follow(seen: &Seen, a: usize, b: usize, now: &[String]) -> Stands {
    if a == 0 || a > b || b > MOST_LINES {
        return Stands::Unsure;
    }
    let telling = |t: &str| t.trim().chars().count() > 8;
    let want: Vec<(usize, &str)> = seen.range(a..=b).map(|(n, t)| (*n, t.as_str())).collect();
    // The longest line first: it stands in the fewest places.
    let Some(&(n0, t0)) = want.iter().rev().max_by_key(|w| w.1.chars().count()) else { return Stands::Unseen };
    if !want.iter().any(|w| w.1.contains(|c: char| c.is_alphanumeric() || c == '_')) {
        return Stands::Unsure;
    }
    let at = |n: usize, by: isize| {
        n.checked_add_signed(by).and_then(|n| n.checked_sub(1)).and_then(|i| now.get(i)).map(|l| l.trim_end())
    };
    let places = now.iter().enumerate().filter(|(_, l)| l.trim_end() == t0).map(|(i, _)| i as isize + 1 - n0 as isize);
    let places: Vec<isize> = places.filter(|&by| want.iter().all(|&(n, t)| at(n, by) == Some(t))).collect();
    if places.is_empty() {
        return Stands::Changed;
    }
    let above = seen.range(a.saturating_sub(REACH)..a).rev().filter(|x| telling(x.1)).take(NEAR);
    let below = seen.range(b.saturating_add(1)..=b.saturating_add(REACH)).filter(|x| telling(x.1)).take(NEAR);
    let near: Vec<(usize, &str)> = above.chain(below).map(|(n, t)| (*n, t.as_str())).collect();
    let agree = |by: isize| near.iter().filter(|&&(n, t)| at(n, by) == Some(t)).count();
    let mut best: Vec<(usize, isize)> = places.into_iter().map(|by| (agree(by), by)).collect();
    best.sort_unstable_by(|x, y| y.cmp(x));
    let (score, by) = best[0];
    let tie = best.get(1).is_some_and(|b| b.0 == score);
    let few = want.iter().filter(|w| telling(w.1)).count() + score < 2;
    // Most of the neighbours that were shown must agree, not only one of them.
    let doubted = !near.is_empty() && 2 * score <= near.len();
    if tie || few || doubted {
        Stands::Unsure
    } else {
        Stands::Here(by)
    }
}

// ---- What an output showed ----

/// What one part of a command prints, as far as that is certain.
#[derive(Debug, PartialEq)]
enum Piece {
    /// Numbered lines of a file, from the first to the last if there is one.
    Lines(String, usize, Option<usize>),
    /// The same lines without their numbers, all of them or fewer.
    Span(String, usize, usize),
    /// Matches with their numbers, in this file or folder or, without one, in any.
    Hits(Option<String>),
    /// These files, without numbers.
    Raw(Vec<String>),
    /// Its own words, which are known.
    Words(String),
    /// Names of files. Harmless alone, but a name can look like anything.
    Names,
    Other,
}

/// Which files an output may have shown lines of that cannot be told from it.
#[derive(Clone, Debug, PartialEq)]
enum Hazy {
    Nothing,
    Files(HashSet<String>),
    /// Any file. What ran, because it may name one.
    Any(String),
}

impl Hazy {
    fn names(&self, path: &str) -> bool {
        match self {
            Hazy::Nothing => false,
            Hazy::Files(f) => f.contains(path),
            Hazy::Any(command) => command.contains(path.rsplit('/').next().unwrap_or(path)),
        }
    }
}

/// What an output showed: whole lines whose file and number are certain, `(file, number, text)`,
/// lines that may not be whole, and what else there may have been.
#[derive(Debug, PartialEq)]
struct Shown {
    lines: Vec<(String, usize, String)>,
    partly: Vec<(String, usize)>,
    hazy: Hazy,
}

/// `./src//a.rs` and `src/a.rs` are one file.
pub fn plain(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    format!("{}{}", if path.starts_with('/') { "/" } else { "" }, parts.join("/"))
}

/// The words of a command, with `;`, `|` and `&` apart. Nothing if it holds more than plain words.
fn words(command: &str) -> Option<Vec<String>> {
    let (mut out, mut word, mut chars) = (Vec::new(), None::<String>, command.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => out.extend(word.take()),
            ';' | '|' | '&' => {
                out.extend(word.take());
                let mut mark = String::from(c);
                while let Some(m) = chars.next_if(|m| ";|&".contains(*m)) {
                    mark.push(m);
                }
                // Not to be taken for the same characters in quotes.
                out.push(format!("\0{mark}"));
            }
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => w.push(c),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\') => w.push(c),
                            c => w.extend(['\\', c]),
                        },
                        '`' | '$' if chars.peek().is_some_and(|c| *c == '(') => return None,
                        c => w.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_with(String::new).push(chars.next()?),
            // What these print, or where it goes, cannot be read off the command.
            '#' | '<' | '>' | '`' | '(' | ')' => return None,
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(word);
    Some(out)
}

fn pieces(command: &str) -> Vec<Piece> {
    // After a change of folder no file name is certain.
    let mut names = command.split(|c: char| !c.is_alphanumeric() && c != '_');
    if names.any(|w| ["cd", "pushd", "popd"].contains(&w)) {
        return vec![Piece::Other];
    }
    let Some(words) = words(command) else { return vec![Piece::Other] };
    let mut out = Vec::new();
    for part in words.split(|w| w == "\0;" || w == "\0&&") {
        let stages: Vec<Vec<&str>> =
            part.split(|w| w == "\0|").map(|s| s.iter().map(String::as_str).collect()).collect();
        match piece(&stages) {
            Some(p) => out.extend(p),
            None => out.push(Piece::Other),
        }
    }
    out
}

/// Whether all that a command prints are names of files, from the folder it began in.
pub fn lists(command: &str) -> bool {
    pieces(command).iter().all(|p| *p == Piece::Names)
}

/// `head`, `head -40` or `head -n 40`: whole lines from the start. How many, if it says.
fn head(stage: &[&str]) -> Option<Option<usize>> {
    match stage {
        ["head"] => Some(Some(10)),
        ["head", "-n", n] => n.parse().ok().map(Some),
        ["head", n] => n.strip_prefix('-')?.parse().ok().map(Some),
        _ => None,
    }
}

/// The ranges of `sed -n '3,9p;12p'`.
fn ranges(spans: &str) -> Option<Vec<(usize, usize)>> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for s in spans.split(';') {
        let s = s.strip_suffix('p')?;
        let (a, b) = s.split_once(',').unwrap_or((s, s));
        let (a, b) = (number(a)?, number(b)?);
        // It prints in the order of the file, whatever the order of the ranges.
        if a > b || a <= out.last().map_or(0, |l| l.1) {
            return None;
        }
        // Ranges that touch are printed as one.
        match out.last_mut() {
            Some(last) if last.1 + 1 == a => last.1 = b,
            _ => out.push((a, b)),
        }
    }
    Some(out)
}

fn piece(stages: &[Vec<&str>]) -> Option<Vec<Piece>> {
    let (first, rest) = stages.split_first()?;
    match first.as_slice() {
        ["nl", "-ba", file] | ["cat", "-n", file] if !file.starts_with('-') => match rest {
            [] => Some(vec![Piece::Lines(plain(file), 1, None)]),
            [one] if one.first() == Some(&"head") => Some(vec![Piece::Lines(plain(file), 1, head(one)?)]),
            [sed] => {
                let ["sed", "-n", spans] = sed.as_slice() else { return None };
                Some(ranges(spans)?.into_iter().map(|(a, b)| Piece::Lines(plain(file), a, Some(b))).collect())
            }
            _ => None,
        },
        ["sed", "-n", spans, file] if rest.is_empty() && !file.starts_with('-') => {
            Some(ranges(spans)?.into_iter().map(|(a, b)| Piece::Span(plain(file), a, b)).collect())
        }
        [program @ ("rg" | "grep"), args @ ..] if rest.iter().all(|r| head(r).is_some()) => {
            let (mut numbered, mut names, mut args) = (false, Vec::new(), args.iter());
            let (mut pattern, mut listed) = (false, false);
            while let Some(&w) = args.next() {
                if let Some(long) = w.strip_prefix("--") {
                    let (name, value) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v)));
                    match name {
                        "glob" | "include" | "exclude" | "exclude-dir" if value.is_some() => {}
                        "glob" => drop(args.next()?),
                        "line-number" => numbered = true,
                        "files-with-matches" => listed = true,
                        "hidden" | "no-ignore" | "ignore-case" | "fixed-strings" | "no-heading" => {}
                        // Others may print something else than whole lines.
                        _ => return None,
                    }
                } else if let Some(short) = w.strip_prefix('-').filter(|s| !s.is_empty()) {
                    let (plain, valued) = if *program == "rg" { ("nliFwSsPx", "egt") } else { ("nliFwExPrRHI", "e") };
                    // One that takes a value may stand last, and its value next.
                    let last = short.chars().last().filter(|c| valued.contains(*c));
                    if !short[..short.len() - usize::from(last.is_some())].chars().all(|c| plain.contains(c)) {
                        return None;
                    }
                    if last.is_some() {
                        args.next()?;
                        pattern |= last == Some('e');
                    }
                    numbered |= short.contains('n');
                    listed |= short.contains('l');
                } else {
                    names.push(w);
                }
            }
            if listed {
                return Some(vec![Piece::Names]);
            }
            let places = if pattern { names.as_slice() } else { names.get(1..)? };
            numbered.then(|| {
                vec![Piece::Hits(if let [one] = places { Some(plain(one)).filter(|p| !p.is_empty()) } else { None })]
            })
        }
        ["cat", files @ ..]
            if rest.is_empty()
                && files.iter().all(|f| !f.starts_with('-') && !f.contains(['*', '?', '[', '{', '$'])) =>
        {
            Some(vec![Piece::Raw(files.iter().map(|f| plain(f)).collect())])
        }
        ["echo" | "wc", words @ ..] if rest.is_empty() && !words.iter().any(|w| w.contains(['*', '?', '$', '\\'])) => {
            Some(vec![Piece::Words(words.join(" "))])
        }
        ["ls" | "find" | "pwd" | "date" | "stat" | "du", args @ ..]
            if !args.iter().any(|a| ["-exec", "-ok", "-printf", "-fprintf"].iter().any(|x| a.starts_with(x)))
                && rest.iter().all(|r| {
                    ["sort", "wc", "uniq"].contains(&r.first().copied().unwrap_or("")) || head(r).is_some()
                }) =>
        {
            Some(vec![Piece::Names])
        }
        _ => None,
    }
}

/// `   12<tab>text`, as `nl` prints it.
fn numbered(l: &str) -> Option<(usize, &str)> {
    let (n, text) = l.split_once('\t')?;
    Some((number(n.trim_start())?, text))
}

pub fn number(t: &str) -> Option<usize> {
    let digits = !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    t.parse().ok().filter(|n| digits && (1..=MOST_LINES).contains(n))
}

pub fn is_cut(l: &str) -> bool {
    l.trim()
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(" bytes omitted]"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Lines without numbers, if every one that was asked for is there: with one missing, nobody knows
/// where. An error of `sed` would be a line as well.
fn counted(plan: &[Piece], out: &[String]) -> Option<Vec<(String, usize, String)>> {
    let (mut got, mut left) = (Vec::new(), out);
    for p in plan {
        match p {
            Piece::Span(file, a, b) => {
                let (these, rest) = left.split_at_checked(b - a + 1)?;
                if these.iter().any(|l| l.starts_with("sed: ") || is_cut(l)) {
                    return None;
                }
                got.extend(these.iter().enumerate().map(|(i, l)| (file.clone(), a + i, text(l))));
                left = rest;
            }
            Piece::Words(w) => left = left.split_first().filter(|(l, _)| l.trim() == w)?.1,
            _ => return None,
        }
    }
    left.is_empty().then_some(got)
}

fn shown(command: &str, out: &[String], cut: bool) -> Shown {
    let plan = pieces(command);
    if let Some(lines) = counted(&plan, out).filter(|l| !cut && !l.is_empty()) {
        return Shown { lines, partly: Vec::new(), hazy: Hazy::Nothing };
    }
    let any = || Shown { lines: Vec::new(), partly: Vec::new(), hazy: Hazy::Any(command.to_string()) };
    let nothing = Shown { lines: Vec::new(), partly: Vec::new(), hazy: Hazy::Nothing };
    let mut nl: Vec<(&str, usize, usize)> = Vec::new();
    let (mut searches, mut raw, mut words, mut names) = (Vec::new(), Vec::new(), Vec::new(), false);
    for p in &plan {
        match p {
            Piece::Lines(f, a, b) => nl.push((f, *a, b.unwrap_or(MOST_LINES))),
            Piece::Hits(at) => searches.push(at.as_deref()),
            Piece::Raw(files) => raw.extend(files.iter().cloned()),
            Piece::Span(file, ..) => raw.push(file.clone()),
            Piece::Words(w) => words.push(w.as_str()),
            Piece::Names => names = true,
            Piece::Other => return any(),
        }
    }
    if nl.is_empty() && searches.is_empty() {
        return if raw.is_empty() {
            nothing
        } else {
            Shown { hazy: Hazy::Files(raw.into_iter().collect()), ..nothing }
        };
    }
    // Numbers and matches count only if nothing else in the command can print what looks like one.
    let forged = |mark: char| words.iter().any(|w| w.contains(mark));
    if names || !raw.is_empty() || searches.len() > 1 || forged('\t') || (!searches.is_empty() && forged(':')) {
        return any();
    }
    let cuts: Vec<usize> = (0..out.len()).filter(|&i| is_cut(&out[i])).collect();
    // The lines beside a cut may be parts of lines.
    let (head, tail, beside) = match cuts.as_slice() {
        [] if !cut => (out, &out[..0], Vec::new()),
        [at] => (
            &out[..at.saturating_sub(1)],
            out.get(at + 2..).unwrap_or(&[]),
            [at.checked_sub(1), Some(at + 1)].into_iter().flatten().filter_map(|i| out.get(i)).collect(),
        ),
        _ => return any(),
    };
    let mut got = nothing;
    let mut hazy = HashSet::new();

    // Each numbered line, and whether it follows right after the one before it.
    let mut lines: Vec<(usize, &str, bool)> = Vec::new();
    let mut behind = usize::MAX;
    for (l, first) in head.iter().map(|l| (l, false)).chain(tail.iter().enumerate().map(|(i, l)| (l, i == 0))) {
        if first {
            behind = lines.len();
        }
        match numbered(l) {
            Some((n, t)) => lines.push((n, t, true)),
            None => {
                if let Some(last) = lines.last_mut() {
                    last.2 = false;
                }
            }
        }
    }
    // A line belongs to a file only if every way to give the lines to the parts of the command, in
    // their order, gives it to that file. A part may print nothing, or stop early.
    let begins =
        |l: usize, p: usize| lines[l].0 <= nl[p].2 && (lines[l].0 == nl[p].1 || (l == behind && lines[l].0 > nl[p].1));
    let goes_on = |l: usize, p: usize| {
        let (last, n) = (&lines[l - 1], lines[l].0);
        n <= nl[p].2 && if l == behind { n > last.0 } else { last.2 && n == last.0 + 1 }
    };
    let (n, m) = (lines.len(), nl.len());
    let mut before = vec![vec![false; m]; n];
    for l in 0..n {
        let mut earlier = l == 0;
        for p in 0..m {
            before[l][p] = (earlier && begins(l, p)) || (l > 0 && before[l - 1][p] && goes_on(l, p));
            earlier |= l > 0 && before[l - 1][p];
        }
    }
    let mut after = vec![true; m];
    for l in (0..n).rev() {
        let of: HashSet<&str> = (0..m).filter(|&p| before[l][p] && after[p]).map(|p| nl[p].0).collect();
        match of.iter().next() {
            Some(file) if of.len() == 1 => got.lines.push((file.to_string(), lines[l].0, text(lines[l].1))),
            _ => hazy.extend(nl.iter().map(|x| x.0.to_string())),
        }
        if l > 0 {
            let next: Vec<bool> =
                (0..m).map(|p| (after[p] && goes_on(l, p)) || (p + 1..m).any(|q| after[q] && begins(l, q))).collect();
            after = next;
        }
    }
    got.lines.reverse();
    got.partly.extend(
        beside.iter().filter_map(|l| numbered(l)).flat_map(|(n, _)| nl.iter().map(move |f| (f.0.to_string(), n))),
    );

    if let [place] = searches.as_slice() {
        let own = |l: &str| {
            words.iter().any(|w| {
                l.trim() == *w || w.split(' ').next_back().is_some_and(|f| !f.is_empty() && l.trim_end().ends_with(f))
            })
        };
        for l in head.iter().chain(tail).filter(|l| nl.is_empty() || numbered(l).is_none()) {
            match hit(l, *place) {
                Some((path, n, t)) => got.lines.push((path, n, text(t))),
                None if l.trim().is_empty() || own(l) => {}
                // Something was printed that is not understood.
                None => return Shown { hazy: Hazy::Any(command.to_string()), ..got },
            }
        }
        got.partly.extend(beside.iter().filter_map(|l| hit(l, *place)).map(|(path, n, _)| (path, n)));
    }
    if !hazy.is_empty() {
        got.hazy = Hazy::Files(hazy);
    }
    got
}

fn text(t: &str) -> String {
    clean(t).trim_end().to_string()
}

/// A match with its number: `12:text` from one file, or `src/a.rs:12:text`.
fn hit<'a>(l: &'a str, place: Option<&str>) -> Option<(String, usize, &'a str)> {
    let (name, rest) = l.split_once(':')?;
    if let (Some(file), Some(n)) = (place, number(name)) {
        return Some((file.to_string(), n, rest));
    }
    let (n, t) = rest.split_once(':')?;
    let path = plain(name);
    let inside = place.is_none_or(|p| path == p || path.strip_prefix(p).is_some_and(|r| r.starts_with('/')));
    let named = !name.contains(char::is_whitespace) && name.contains(|c: char| c.is_ascii_alphabetic());
    (inside && named).then_some((path, number(n)?, t))
}

/// A file that was read as it is: `src/a.rs`, or `src/a.rs:20-40`.
fn whole(arg: &str, out: &[String], cut: bool) -> Shown {
    let (path, part) = match arg.rsplit_once(':') {
        None => (arg, Some((1, MOST_LINES))),
        Some((path, lines)) => {
            let (a, b) = lines.split_once('-').unwrap_or((lines, lines));
            (path, number(a).zip(number(b)))
        }
    };
    // More lines than were asked for are something else.
    match part.filter(|(a, b)| !cut && a <= b && out.len() <= b - a + 1) {
        Some((from, _)) => Shown {
            lines: out.iter().enumerate().map(|(i, l)| (plain(path), from + i, text(l))).collect(),
            partly: Vec::new(),
            hazy: Hazy::Nothing,
        },
        None => Shown { lines: Vec::new(), partly: Vec::new(), hazy: Hazy::Files(HashSet::from([plain(path)])) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(t: &str) -> Vec<String> {
        t.lines().map(str::to_string).collect()
    }

    const FILE: &str = "use std::fs;\n\nfn lock(path: &str) {\n    if rc == 0 {\n        return Ok(guard);\n    }\n    let err = last_error();\n}\n\nfn sync(path: &str) {\n    if rc == 0 {\n        return Ok(FullSync);\n    }\n    let raw = err.code();\n}\n";

    fn seen(of: std::ops::RangeInclusive<usize>) -> Seen {
        lines(FILE).into_iter().enumerate().map(|(i, l)| (i + 1, l)).filter(|x| of.contains(&x.0)).collect()
    }

    #[test]
    fn a_line_is_followed_when_the_file_grows_above_it() {
        let now = lines(&format!("// one\n// two\n// three\n{FILE}"));
        assert_eq!(follow(&seen(1..=15), 4, 4, &now), Stands::Here(3));
        assert_eq!(follow(&seen(1..=15), 3, 8, &now), Stands::Here(3));
        assert_eq!(follow(&seen(1..=15), 4, 4, &lines(FILE)), Stands::Here(0));
    }

    #[test]
    fn the_same_words_in_another_function_are_not_the_line() {
        // `lock` is gone. `if rc == 0 {` still stands in `sync`, for something else.
        let now: Vec<String> = lines(FILE).split_off(8);
        assert_eq!(follow(&seen(1..=8), 4, 4, &now), Stands::Unsure);
    }

    #[test]
    fn a_changed_line_is_not_looked_for_elsewhere() {
        let now = lines(&FILE.replace("last_error", "first_error"));
        assert_eq!(follow(&seen(1..=15), 7, 7, &now), Stands::Changed);
        assert_eq!(follow(&seen(1..=15), 3, 8, &now), Stands::Changed);
        assert_eq!(follow(&seen(1..=15), 3, 3, &now), Stands::Here(0));
    }

    #[test]
    fn too_little_to_go_by_is_said_and_not_guessed() {
        assert_eq!(follow(&seen(8..=8), 8, 8, &lines(FILE)), Stands::Unsure, "a brace");
        assert_eq!(follow(&seen(7..=7), 7, 7, &lines(FILE)), Stands::Unsure, "one line without neighbours");
        assert_eq!(follow(&seen(1..=2), 7, 7, &lines(FILE)), Stands::Unseen);
        let twice = lines(&format!("{FILE}{FILE}"));
        assert_eq!(follow(&seen(1..=15), 4, 6, &twice), Stands::Unsure, "a copy with its surroundings");
    }

    #[test]
    fn numbered_output_is_told_apart_by_file() {
        let out = lines("    20\tlet a;\n    21\tlet b;\n     5\tfn c() {}\nREADME\nsrc/z.rs:9:not from a search");
        let got =
            shown("nl -ba src/x.rs | sed -n '20,21p'; nl -ba ./src/y.rs | sed -n '5,5p'; echo README", &out, false)
                .lines;
        let want = [("src/x.rs", 20, "let a;"), ("src/x.rs", 21, "let b;"), ("src/y.rs", 5, "fn c() {}")];
        assert_eq!(got, want.map(|(f, n, t)| (f.to_string(), n, t.to_string())));
    }

    fn all(cmd: &str, out: &str, cut: bool) -> Vec<(String, usize, String)> {
        shown(cmd, &lines(out), cut).lines
    }

    fn some(want: &[(&str, usize, &str)]) -> Vec<(String, usize, String)> {
        want.iter().map(|(f, n, t)| (f.to_string(), *n, t.to_string())).collect()
    }

    #[test]
    fn lines_without_numbers_count_if_none_is_missing() {
        let two = some(&[("a.rs", 3, "three"), ("a.rs", 4, "four"), ("a.rs", 9, "nine"), ("b.rs", 1, "one")]);
        let cmd = "sed -n '3,4p;9p' a.rs; echo ----; sed -n 1p ./b.rs";
        assert_eq!(all(cmd, "three\nfour\nnine\n----\none", false), two);
        assert_eq!(all("cat -n a.rs | sed -n '3,4p;9p'", "     3\tthree\n     4\tfour\n     9\tnine", false), two[..3]);
        for (cmd, out, cut) in [
            (cmd, "three\nfour\n----\none", false),
            (cmd, "three\nfour\nnine\n----\none", true),
            ("sed -n 3,4p a.rs; sed -n 1p b.rs", "sed: a.rs: No such file or directory\nx\none", false),
            ("sed -n 3,4p a.rs; sed -n 1p b.rs", "three\none", false),
        ] {
            let got = shown(cmd, &lines(out), cut);
            assert!(got.lines.is_empty() && got.hazy.names("a.rs"), "{cmd}: {got:?}");
        }
        assert_eq!(all("sed -n 3,4p a.rs | cat -n", "     1\tthree\n     2\tfour", false), [], "not its numbers");
    }

    #[test]
    fn beside_a_cut_nothing_counts() {
        let out = "     1\tone\n     2\ttwo\n     3\tthr\n[900 bytes omitted]\new\n     8\teight\n     1\tother\n     2\tlast";
        // Three runs and two files: only one way to share them out.
        assert_eq!(
            all("nl -ba a.rs; nl -ba b.rs", out, true),
            some(&[
                ("a.rs", 1, "one"),
                ("a.rs", 2, "two"),
                ("a.rs", 8, "eight"),
                ("b.rs", 1, "other"),
                ("b.rs", 2, "last")
            ])
        );
        assert_eq!(all("nl -ba a.rs", "     1\tone\n     2\ttw", true), [], "cut, and nobody knows where");
        // They may be whole all the same, so it is not said that they were never shown.
        let beside = "     1\tone\n     2\ttwo\n[9 bytes omitted]\n     7\tseven\n     8\teight";
        assert_eq!(
            shown("nl -ba a.rs", &lines(beside), true).partly,
            [("a.rs".to_string(), 2), ("a.rs".to_string(), 7)]
        );
        assert_eq!(
            shown("rg -n t src", &lines("src/a.rs:1:t\nsrc/a.rs:2:tw\n[9 bytes omitted]\nrs:7:t\nsrc/b.rs:8:t"), true)
                .partly,
            [("src/a.rs".to_string(), 2)]
        );
    }

    #[test]
    fn a_file_that_printed_nothing_does_not_lend_its_name() {
        assert_eq!(all("nl -ba empty.rs; nl -ba b.rs", "     1\tone\n     2\ttwo", false), []);
        assert_eq!(
            all("nl -ba empty.rs; nl -ba b.rs", "     1\tone\n     2\tt\n[900 bytes omitted]\nx\n     9\tnine", true),
            []
        );
        assert_eq!(all("nl -ba gone.rs; nl -ba b.rs", "nl: gone.rs: No such file\n     1\tone", false), []);
        // Beyond the end of the first file, but only one of them can begin at 5.
        assert_eq!(
            all("nl -ba a.rs | sed -n '900,950p'; nl -ba b.rs | sed -n '5,6p'", "     5\tfive\n     6\tsix", false),
            some(&[("b.rs", 5, "five"), ("b.rs", 6, "six")])
        );
        for spans in ["3,4p;1,2p", "1,4p;2,6p", "4,2p"] {
            assert_eq!(
                pieces(&format!("nl -ba a.rs | sed -n '{spans}'")),
                [Piece::Other],
                "sed prints in the order of the file"
            );
        }
        // One unbroken row of numbers can still be two files.
        let row = "     2\ta\n     3\tb\n     4\tc\n     5\td\n     6\te";
        assert_eq!(
            all("nl -ba a.rs | sed -n '2,10p'; nl -ba b.rs | sed -n '5,6p'", row, false),
            some(&[("a.rs", 2, "a"), ("a.rs", 3, "b"), ("a.rs", 4, "c")])
        );
        assert_eq!(
            all("nl -ba a.rs | sed -n '2,4p'; nl -ba b.rs | sed -n '5,6p'", row, false)[3],
            ("b.rs".to_string(), 5, "d".to_string())
        );
        assert_eq!(
            all("nl -ba a.rs | sed -n '1,2p;3,4p'", "     1\ta\n     2\tb\n     3\tc", false).len(),
            3,
            "ranges that touch"
        );
    }

    #[test]
    fn matches_keep_their_file() {
        let at = |cmd: &str, out: &str| all(cmd, out, false);
        assert_eq!(at("rg -n 'a|b' src", "src/x.rs:12:13:35 a"), some(&[("src/x.rs", 12, "13:35 a")]));
        assert_eq!(at("grep -n a call.log", "7:13:35:14 a"), some(&[("call.log", 7, "13:35:14 a")]));
        assert_eq!(at("rg -n a . | head -5", "./src/x.rs:12:a"), some(&[("src/x.rs", 12, "a")]));
        assert_eq!(at("rg -n a src", "lib/x.rs:12:a"), [], "outside what was searched");
        assert_eq!(at("rg -n a .; printf 'x.rs:9:a'", "x.rs:9:a"), [], "somebody else may have printed it");
        assert_eq!(at("rg -n a .; cat notes.txt", "x.rs:9:a"), []);
        assert_eq!(at("rg -n a x.rs; echo '9:a'", "9:a"), []);
        assert_eq!(at("nl -ba a.rs; echo '2\ttwo'", "     1\tone\n2\ttwo"), []);
        assert_eq!(at("nl -ba a.rs; cat b.rs", "     1\tone\n2\ttwo"), []);
        assert_eq!(at("nl -ba a.rs; du .", "     1\tone\n2\t./src"), []);
        assert_eq!(at("rg -n -g '*.rs' a x.rs", "9:a"), some(&[("x.rs", 9, "a")]));
        assert_eq!(at("rg -tpy -n a x.rs", "9:a"), [], "an option that is not understood");
        assert_eq!(at("grep -n -e a -e b x.rs", "9:a"), some(&[("x.rs", 9, "a")]));
        assert_eq!(at("wc -l x.rs; rg -n a x.rs", "      12 x.rs\n9:a"), some(&[("x.rs", 9, "a")]));
        assert_eq!(
            shown("rg -n a lib", &lines("src/x.rs:9:a"), false).hazy,
            Hazy::Any("rg -n a lib".into()),
            "not understood is not denied"
        );
    }

    #[test]
    fn what_cannot_be_traced_is_left_out_and_not_denied() {
        for cmd in [
            "cd src && nl -ba a.rs",
            "nl -ba a.rs > b",
            "nl -ba $(ls)",
            "rg -on a a.rs",
            "rg -n --column a a.rs",
            "rg -n -r b a a.rs",
            "nl -ba 'a.rs",
            "nl -ba a.rs | sort",
            "rg -n a a.rs | head -c 12",
            "rg -n -U 'a\\nb' a.rs",
            "grep -zn a a.rs",
            "python3 show.py",
        ] {
            assert_eq!(
                shown(cmd, &lines("     1\tone\n1:one\na.rs:1:one"), false),
                Shown { lines: vec![], partly: vec![], hazy: Hazy::Any(cmd.to_string()) },
                "{cmd}"
            );
        }
        assert_eq!(shown("cat a.rs", &lines("one"), false).hazy, Hazy::Files(HashSet::from(["a.rs".to_string()])));
        assert_eq!(shown("find . -name '*.rs' | sort | head -n 9", &lines("a.rs"), false).hazy, Hazy::Nothing);
        assert!(matches!(shown("find . -exec cat {} +", &lines("one"), false).hazy, Hazy::Any(_)));
    }

    #[test]
    fn numbers_beyond_any_file_are_no_lines() {
        assert_eq!(
            all("nl -ba a.rs | sed -n '9223372036854775808,9223372036854775809p'", "9223372036854775808\tone", false),
            []
        );
        assert_eq!(number("0"), None);
        assert_eq!(number("+3"), None);
        let far = Seen::from([(MOST_LINES, "let end = of_everything();".to_string())]);
        assert_eq!(follow(&far, MOST_LINES, MOST_LINES, &lines(FILE)), Stands::Changed);
        for n in [1 << 63, usize::MAX] {
            assert_eq!(follow(&Seen::from([(n, FILE.to_string())]), n, n, &lines(FILE)), Stands::Unsure);
            assert_eq!(whole(&format!("a.rs:{n}"), &lines("one\ntwo"), false).lines, []);
        }
        for place in ["a.rs:20-10", "a.rs:20-20", "a.rs:0-3", "a.rs:20-"] {
            assert_eq!(whole(place, &lines("one\ntwo"), false).lines, [], "{place}");
        }
        assert_eq!(
            whole("a.rs:20-21", &lines("one\ntwo"), false).lines,
            some(&[("a.rs", 20, "one"), ("a.rs", 21, "two")])
        );
    }
}
