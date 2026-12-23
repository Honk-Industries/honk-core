//! What things look like. Pure functions from the model to rows, used by the interface and by
//! the commands alike. Column 1 belongs to Skein; text from anyone else is indented.

use crate::engine::{Ask, Ms};
use crate::model::{Agent, Entry, Model, Spend, State};
use crate::text::{cut, one_line, pad, prose, prose_and_code, row_width, spread, width, wrap_row, Row, S};
use std::collections::BTreeMap;

/// A line of prose longer than this is hard to follow back to the left.
pub const PROSE: usize = 84;
pub const CODE: usize = 120;

/// What a row leads to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Talk(String),
    Worker(String),
    Question(usize),
    Detail(usize),
    /// A file, and the lines of interest.
    Code(String, usize, usize),
    /// A line of the file on the screen.
    Line(usize),
    /// A piece of a conversation, by its first entry.
    Turn(usize),
    /// A turn of a certain conversation.
    At(String, usize),
    /// The n-th open place on the page, so that two that lead to the same file stay two.
    Link(usize, Box<Target>),
    /// The rest of a list that did not fit.
    More,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub row: Row,
    pub to: Option<Target>,
    /// Belongs to the row above it, for selecting.
    pub tail: bool,
    /// Places inside the row that can be opened: which piece, and what it leads to.
    pub links: Vec<(usize, Target)>,
}

pub type Page = Vec<Line>;

fn p(s: S, t: impl Into<String>) -> (S, String) {
    (s, t.into())
}

/// The mark of an agent. A finished one is a knot in its own yarn.
fn mark(a: &Agent) -> (S, String) {
    let s = if matches!(a.state, State::Finished | State::Working) { S::Yarn(a.yarn) } else { state_style(&a.state) };
    p(s, a.state.mark())
}

/// Work runs along the strand of its assignment.
fn on_strand(rows: Vec<Row>, a: &Agent) -> Vec<Row> {
    let bar = |r: Row| [vec![p(S::Yarn(a.yarn), "│ ")], r].concat();
    rows.into_iter().map(bar).collect()
}

fn put(page: &mut Page, rows: Vec<Row>) {
    page.extend(rows.into_iter().map(|row| Line { row, ..Line::default() }));
}

fn link(page: &mut Page, rows: Vec<Row>, to: Target) {
    for (i, row) in rows.into_iter().enumerate() {
        page.push(Line { row, to: Some(to.clone()), tail: i > 0, ..Line::default() });
    }
}

fn gap(page: &mut Page) {
    page.push(Line::default());
}

pub fn state_style(s: &State) -> S {
    match s {
        State::NeedsYou => S::Need,
        State::Failed | State::Silent => S::Bad,
        State::Finished => S::Plain,
        State::Queued(_) | State::Stopped => S::Dim,
        State::Working => S::Plain,
    }
}

// ---- numbers ----

/// Always dollars, always at least two figures, never `$0.00` for something that cost money.
pub fn money(nano: u64) -> String {
    let d = nano as f64 / 1e9;
    if nano == 0 {
        return "$0".into();
    }
    let places = if d >= 0.095 { 2 } else { (1.0 - d.log10().floor()) as usize };
    format!("${d:.places$}")
}

pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn plural(n: usize, one: &str) -> String {
    format!("{} {one}{}", count(n as u64), if n == 1 { "" } else { "s" })
}

/// The same for one answer, in as few words as stay true. `/cost` has the rest.
fn brief(s: &Spend) -> String {
    let mut parts = Vec::new();
    if s.settled_n > 0 {
        parts.push(money(s.settled));
    }
    if s.unknown > 0 {
        parts.push("an unknown cost".into());
    }
    if s.plan > 0 {
        parts.push("on your plan".into());
    }
    if parts.is_empty() { "no request".into() } else { parts.join(" + ") }
}

/// Three different things, never added up.
pub fn cost(s: &Spend) -> String {
    let mut parts = Vec::new();
    if s.settled_n > 0 {
        parts.push(money(s.settled));
    }
    if s.unknown > 0 {
        parts.push(format!("{} at unknown cost", plural(s.unknown as usize, "request")));
    }
    if s.plan > 0 {
        parts.push(format!("{} on your plan", plural(s.plan as usize, "request")));
    }
    if parts.is_empty() {
        parts.push("no cost yet".into());
    }
    parts.join(" + ")
}

/// A clock time, not an age: it stays true while nobody redraws it.
pub fn clock(at: Ms, now: Ms) -> String {
    let tm = |ms: Ms| unsafe {
        let t = (ms / 1000) as libc::time_t;
        let mut out: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut out);
        out
    };
    let (a, n) = (tm(at), tm(now));
    let time = format!("{:02}:{:02}", a.tm_hour, a.tm_min);
    if (a.tm_year, a.tm_yday) == (n.tm_year, n.tm_yday) {
        return time;
    }
    if now.saturating_sub(at) < 6 * 24 * 3600 * 1000 {
        return format!("{} {time}", ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][a.tm_wday as usize % 7]);
    }
    format!("{}-{:02}-{:02}", a.tm_year + 1900, a.tm_mon + 1, a.tm_mday)
}

pub fn month_day(at: Ms) -> (i32, i32) {
    let t = (at / 1000) as libc::time_t;
    let tm = unsafe {
        let mut out: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut out);
        out
    };
    (tm.tm_mon + 1, tm.tm_mday)
}

pub fn dur(ms: Ms) -> String {
    let s = ms / 1000;
    match s {
        0 => format!("{ms} ms"),
        1..=59 => format!("{}.{} s", s, ms % 1000 / 100),
        60..=3599 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// The first paragraph, word for word. Skein never writes a summary of its own (I-3).
fn first_words(text: &str) -> String {
    let mut parts = text.split("\n\n").map(str::trim);
    let first = parts.clone().next().unwrap_or("");
    // A table or a code block says little in one line.
    let t = parts.find(|p| !p.starts_with(['|', '`'])).unwrap_or(first).replace("```", " ").replace("**", "").replace('`', "");
    one_line(&t)
}

// ---- a conversation ----

fn labelled(label: &str, text: &str, s: S, w: usize) -> Vec<Row> {
    const L: usize = 20;
    if w < 60 {
        let mut out = vec![vec![p(S::Dim, format!("  {label}"))]];
        out.extend(prose(text, s, 4, w));
        return out;
    }
    let mut out = prose(text, s, 2 + L, w);
    if let Some(first) = out.first_mut() {
        first[0] = p(S::Dim, format!("  {}", pad(label, L)));
    }
    out
}

/// A question, whole. Nothing in it is ever shortened.
pub fn ask_rows(ask: &Ask, w: usize) -> Vec<Row> {
    let w = w - 2;
    let mut out: Vec<Row> = wrap_row(&vec![p(S::Need, one_line(&ask.title))], w);
    out.push(Row::new());
    for (label, text) in &ask.facts {
        out.extend(labelled(label, text, S::Plain, w).into_iter().map(outdent));
    }
    out.push(Row::new());
    for (i, (name, effect)) in ask.choices.iter().enumerate() {
        for (j, r) in wrap_row(&vec![p(S::Bold, one_line(name))], w - 3).into_iter().enumerate() {
            let mut row = vec![p(S::Need, if j == 0 { format!("{}  ", i + 1) } else { "   ".into() })];
            row.extend(r);
            out.push(row);
        }
        out.extend(prose(effect, S::Plain, 3, w));
    }
    out.push(Row::new());
    out.extend(prose(&ask.waits, S::Dim, 0, w));
    let bar = |(i, r): (usize, Row)| [vec![p(S::Need, if i == 0 { "? " } else { "┃ " })], r].concat();
    out.into_iter().enumerate().map(bar).collect()
}

/// `labelled` leaves two columns for a mark; behind a bar they are not needed.
fn outdent(mut row: Row) -> Row {
    if let Some(first) = row.first_mut() {
        first.1 = first.1.strip_prefix("  ").unwrap_or(&first.1).to_string();
    }
    row
}

fn tool_rows(verb: &str, arg: &str, end: Option<(&str, bool)>, ms: Ms, cut_bytes: u64, detail: Option<usize>, w: usize) -> Vec<Row> {
    let mut right: Row = Vec::new();
    if let Some((e, ok)) = end {
        right.push(p(if ok { S::Dim } else { S::Bad }, cut(&one_line(e), 60)));
        if ms >= 1000 {
            right.push(p(S::Dim, format!(" · {}", dur(ms))));
        }
    }
    if let Some(n) = detail {
        right.push(p(S::Dim, format!(" · /{n}")));
    }
    let arg = one_line(arg);
    let room = w.saturating_sub(9 + 2 + row_width(&right));
    let mut out = if width(&arg) <= room || w < 60 {
        let mut lines = wrap_row(&vec![p(S::Plain, arg)], w.saturating_sub(9));
        if lines.len() > 3 {
            lines.truncate(3);
            lines[2] = vec![p(S::Plain, cut(&lines[2].iter().map(|x| x.1.as_str()).collect::<String>(), w.saturating_sub(11)) + " …")];
        }
        let one = lines.len() == 1;
        let mut out: Vec<Row> = Vec::new();
        for (i, l) in lines.into_iter().enumerate() {
            let mut row = vec![p(S::Dim, if i == 0 { pad(verb, 9) } else { " ".repeat(9) })];
            row.extend(l);
            if one {
                out.extend(spread(row, right.clone(), w));
            } else {
                out.push(row);
            }
        }
        if !one && !right.is_empty() {
            let mut row = vec![p(S::Plain, " ".repeat(9))];
            row.extend(right);
            out.push(row);
        }
        out
    } else {
        spread(vec![p(S::Dim, pad(verb, 9)), p(S::Plain, cut(&arg, room))], right, w)
    };
    if cut_bytes > 0 {
        let t = format!("{} of the output were left out for the model. It has not seen them.", bytes(cut_bytes));
        out.extend(prose(&t, S::Dim, 9, w));
    }
    out
}

fn bytes(n: u64) -> String {
    match n {
        0..=9_999 => plural(n as usize, "byte"),
        10_000..=9_999_999 => format!("{} kB", count(n / 1000)),
        _ => format!("{} MB", count(n / 1_000_000)),
    }
}

/// The number under which the output of a command can be opened.
pub fn detail_no(a: &Agent, idx: usize) -> Option<usize> {
    // Also a command too long to show in full.
    let has = |e: &Entry| matches!(e, Entry::Tool { out, arg, .. } if !out.is_empty() || width(arg) > 50);
    has(&a.entries[idx].1).then(|| a.entries[..=idx].iter().filter(|(_, e)| has(e)).count())
}

pub fn detail(a: &Agent, no: usize) -> Option<usize> {
    (0..a.entries.len()).find(|&i| detail_no(a, i) == Some(no))
}

fn you_rows(text: &str, yarn: u8, w: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for (i, r) in prose(text, S::Bold, 2, w).into_iter().enumerate() {
        let mut r = r;
        if i == 0 {
            r[0] = p(S::YarnBold(yarn), "% ");
        }
        out.push(r);
    }
    out
}

/// How many entries from here on are drawn as one: files read one after another are one step.
pub fn span(a: &Agent, idx: usize) -> usize {
    let quiet = |e: &Entry| matches!(e, Entry::Tool { verb, end: Some((_, true)), cut: 0, .. } if verb == "read");
    a.entries[idx..].iter().take_while(|(_, e)| quiet(e)).count().max(1)
}

pub fn rows_between(a: &Agent, from: usize, to: usize, w: usize) -> Vec<Row> {
    let (mut out, mut i) = (Vec::new(), from);
    while i < to {
        out.extend(entry_rows(a, i, w));
        i += span(a, i).min(to - i);
    }
    out
}

/// One entry as it goes into the scrollback, with the empty line that belongs before it.
pub fn entry_rows(a: &Agent, idx: usize, w: usize) -> Vec<Row> {
    let full = w.min(CODE);
    let w = w.min(PROSE);
    let (_, entry) = &a.entries[idx];
    let after_tool = idx > 0 && matches!(a.entries[idx - 1].1, Entry::Tool { .. });
    let mut out: Vec<Row> = Vec::new();
    let is_tool = matches!(entry, Entry::Tool { .. });
    if !(is_tool && after_tool) {
        out.push(Row::new());
    }
    // Two columns belong to the strand.
    let sw = w.saturating_sub(2);
    let mut steps: Vec<Row> = Vec::new();
    match entry {
        Entry::You { text, steer } => {
            let mut rows = you_rows(text, a.yarn, w);
            // The time beside what he said, for finding his way back. Real threads do not record it.
            if a.timed && !steer {
                let time = p(S::Dim, clock(a.entries[idx].0, a.entries[idx].0));
                let first = rows.remove(0);
                let mut top = spread(first, vec![time], w);
                top.truncate(1);
                rows.splice(0..0, top);
            }
            out.extend(rows);
        }
        Entry::Lost(what) => steps.extend(headed("unknown", S::Bad, what, sw)),
        Entry::Route(r) => steps.extend(headed("model", S::Dim, &format!("from here on {r}"), sw)),
        Entry::Tool { .. } if span(a, idx) > 1 => {
            let n = span(a, idx);
            let names: Vec<String> = a.entries[idx..idx + n].iter().filter_map(|(_, e)| if let Entry::Tool { arg, .. } = e { Some(one_line(arg)) } else { None }).collect();
            steps.extend(headed("read", S::Dim, &names.join("   "), sw));
        }
        Entry::Prose(t) => out.extend(prose_and_code(t, S::Plain, 2, w, full)),
        Entry::Tool { verb, arg, end, out: o, cut, ms, .. } => {
            let end_ref = end.as_ref().map(|(e, ok)| (e.as_str(), *ok));
            steps.extend(tool_rows(verb, arg, end_ref, *ms, *cut, detail_no(a, idx), sw));
            // A change is always shown; other output only when something went wrong.
            let failed = matches!(end, Some((_, false)));
            let show = if verb == "edited" { 8 } else if failed { 4 } else { 0 };
            let tail = o.iter().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>();
            for l in tail.iter().skip(if failed { tail.len().saturating_sub(show) } else { 0 }).take(show) {
                steps.push(vec![p(S::Plain, " ".repeat(9)), p(diff_style(verb, l), cut_line(l, sw.saturating_sub(9)))]);
            }
        }
        Entry::Judged { what, why, back } => {
            steps.extend(headed("decided", S::Bold, what, sw));
            steps.extend(prose(&format!("Because: {why}"), S::Dim, 9, sw));
            steps.extend(prose(&format!("To undo: {back}"), S::Dim, 9, sw));
        }
        Entry::Refused { what, why } => {
            steps.extend(headed("refused", S::Bad, what, sw));
            steps.extend(prose(why, S::Dim, 9, sw));
        }
        Entry::Ask(q) => out.extend(ask_rows(q, w)),
        Entry::Answered { text, granted } => {
            steps.extend(headed("you", S::Bold, text, sw));
            if let Some(g) = granted {
                steps.extend(prose(&format!("Allowed: {g}"), S::Dim, 9, sw));
            }
        }
        Entry::Withdrawn(why) => steps.extend(headed("closed", S::Dim, &format!("the question is withdrawn: {why}"), sw)),
        Entry::Plan(n) => steps.extend(headed("planned", S::Dim, &plural(*n, "question"), sw)),
        Entry::Check { cmd, ok } => {
            let end = if *ok { ("passed", true) } else { ("FAILED", false) };
            steps.extend(tool_rows("checked", cmd, Some(end), 0, 0, None, sw));
        }
        Entry::Failed { why, way } => {
            out.extend(marked("×", S::Bad, why, w));
            out.extend(prose(way, S::Plain, 2, w));
        }
        Entry::Stopped(by) => out.extend(marked("–", S::Bad, &format!("Stopped: {by}. Everything up to here is kept. Say something to go on."), w)),
        Entry::End { ms, waited, spend } => {
            // Time the owner took is not time the work took.
            let mut t = format!("{} · {}", dur(ms.saturating_sub(*waited)), brief(spend));
            if *waited >= 1000 {
                t += &format!(" · waited {} for you", dur(*waited));
            }
            // The knot.
            for (i, r) in wrap_row(&vec![p(S::Dim, t)], w - 2).into_iter().enumerate() {
                out.push([vec![p(S::Yarn(a.yarn), if i == 0 { "● " } else { "  " })], r].concat());
            }
        }
    }
    out.extend(on_strand(steps, a));
    out
}

fn cut_line(l: &str, w: usize) -> String {
    cut(&crate::text::clean(l).replace('\n', " "), w)
}

fn diff_style(verb: &str, l: &str) -> S {
    match l.as_bytes().first() {
        Some(b'+') if verb == "edited" => S::Good,
        Some(b'-') if verb == "edited" => S::Bad,
        _ => S::Dim,
    }
}

/// Text behind a mark in column 1.
fn marked(m: &str, s: S, text: &str, w: usize) -> Vec<Row> {
    let mut out = prose(text, S::Plain, 2, w);
    if let Some(first) = out.first_mut() {
        first[0] = p(s, format!("{m} "));
    }
    out
}

fn headed(word: &str, s: S, text: &str, w: usize) -> Vec<Row> {
    let mut out = prose(text, S::Plain, 9, w);
    match out.first_mut() {
        Some(first) => first[0] = p(s, pad(word, 9)),
        None => out.push(vec![p(s, word)]),
    }
    out
}

/// What it is doing. A lead with nothing to do itself is waiting for its workers.
fn doing(m: &Model, a: &Agent) -> String {
    let busy = m.workers(&a.who).iter().filter(|x| x.busy()).count();
    if a.doing().is_none() && a.spend.open == 0 && busy > 0 {
        return format!("waiting for {}", plural(busy, "worker"));
    }
    one_line(&a.doing_now())
}

/// Turns when something has arrived, and only then.
fn spindle(a: &Agent) -> (S, String) {
    p(S::YarnBold(a.yarn), ["╷ ", "╴ ", "╵ ", "╶ "][a.pulse as usize % 4])
}

/// What is happening right now, for the lines above the input.
pub fn now_rows(m: &Model, a: &Agent, w: usize, goose: Option<Vec<Row>>) -> Vec<Row> {
    let w = w.min(PROSE);
    let mut out: Vec<Row> = Vec::new();
    let workers = m.workers(&a.who);
    if !workers.is_empty() {
        let mut row = vec![p(S::Plain, format!("{}  ", plural(workers.len(), "worker")))];
        row.extend(tally(&workers));
        out.extend(wrap_row(&row, w - 2).into_iter().map(|r| [vec![p(S::Plain, "  ")], r].concat()));
    }
    match &a.state {
        State::Working => {
            let since = format!("since {}", clock(a.turn, m.now));
            // A quiet model is not a thoughtful one: after a while, say what is known.
            let quiet = m.now.saturating_sub(a.last) >= crate::goose::SIT_AFTER && a.doing().is_none() && (a.spend.open > 0 || a.partial.is_some());
            let text = if a.partial.is_some() && !quiet { "writing".to_string() } else if quiet { format!("still waiting for {} · nothing since {}", if a.partial.is_some() { "the rest" } else { "a reply" }, clock(a.last, m.now)) } else { doing(m, a) };
            let since = if quiet { String::new() } else { since };
            let what = |used: usize| p(S::Plain, cut(&text, w.saturating_sub(since.len() + used + 2)));
            match goose.as_deref() {
                Some([top, feet]) => {
                    out.push(top.clone());
                    let used = row_width(feet) + 2;
                    out.extend(spread([feet.clone(), vec![p(S::Plain, "  "), what(used)]].concat(), vec![p(S::Dim, since.clone())], w));
                }
                _ => out.extend(spread(vec![spindle(a), what(2)], vec![p(S::Dim, since.clone())], w)),
            }
        }
        State::Silent => {
            let head = format!("no sign since {} · ", clock(a.last, m.now));
            let room = w.saturating_sub(width(&head) + 2);
            out.push(vec![p(S::Bad, format!("! {head}")), p(S::Plain, cut(&one_line(&a.doing_now()), room))]);
        }
        State::Queued(why) => out.push(vec![p(S::Dim, cut(&format!("· waiting: {why}"), w))]),
        _ => out.extend(goose.unwrap_or_default()),
    }
    for (_, text, after) in &a.pending {
        let when = if *after { "  when it is done: " } else { "  before its next step: " };
        out.push(vec![p(S::Dim, when), p(S::Plain, cut(&one_line(text), w.saturating_sub(when.len() + 11))), p(S::Dim, " · /unsend")]);
    }
    out
}

fn tally(agents: &[&Agent]) -> Row {
    let mut n: Vec<(State, usize)> = Vec::new();
    for s in [State::NeedsYou, State::Failed, State::Silent, State::Working, State::Queued(String::new()), State::Finished, State::Stopped] {
        let k = agents.iter().filter(|a| a.state.word() == s.word()).count();
        if k > 0 {
            n.push((s, k));
        }
    }
    let mut row = Row::new();
    for (i, (s, k)) in n.iter().enumerate() {
        if i > 0 {
            row.push(p(S::Dim, " · "));
        }
        row.push(p(state_style(s), format!("{} {k} {}", s.mark(), s.word())));
    }
    row
}

// ---- the desk ----

fn hour(now: Ms) -> i32 {
    clock(now, now)[..2].parse().unwrap_or(12)
}

fn names(v: &[&Agent]) -> String {
    let mut n: Vec<&str> = v.iter().map(|a| a.name.as_str()).collect();
    let more = n.len().saturating_sub(4);
    n.truncate(4);
    n.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// The one line that says whether he can look away.
pub fn glance(m: &Model) -> Vec<Row> {
    let hello = match hour(m.now) {
        5..=11 => "Good morning. ",
        12..=17 => "Good afternoon. ",
        18..=22 => "Good evening. ",
        _ => "Hello. ",
    };
    glance_after(m, hello)
}

fn glance_after(m: &Model, hello: &str) -> Vec<Row> {
    let asks = m.asks();
    let failed: Vec<&Agent> = m.assignments().filter(|a| a.state == State::Failed && !m.is_earlier(a)).collect();
    let busy = m.assignments().filter(|a| m.is_busy(&a.who)).count();
    let mut out: Vec<Row> = Vec::new();
    let mut row = vec![p(S::Plain, hello)];
    if asks.is_empty() {
        row.push(p(S::Bold, "Nothing needs you."));
    } else {
        row.push(p(S::Need, if asks.len() == 1 { "1 needs you: ".into() } else { format!("{} need you: ", asks.len()) }));
        row.push(p(S::Plain, names(&asks)));
    }
    out.push(row);
    let mut row = Row::new();
    if !failed.is_empty() {
        row.push(p(S::Bad, format!("{} failed: ", failed.len())));
        row.push(p(S::Plain, format!("{}. ", names(&failed))));
    }
    row.push(p(S::Dim, match busy { 0 => "Nothing is running.".into(), n => format!("{n} at work.") }));
    out.push(row);
    out
}

/// The last words on the way out.
pub fn goodbye(m: &Model) -> Vec<Row> {
    let busy = m.assignments().filter(|a| m.is_busy(&a.who)).count();
    let mut out = Vec::new();
    if m.asks().is_empty() {
        let wish = match hour(m.now) {
            5..=11 => "Enjoy the morning.",
            12..=17 => "Enjoy the afternoon.",
            18..=22 => "Enjoy the evening.",
            _ => "Sleep well.",
        };
        out.push(vec![p(S::Bold, "Nothing needs you. "), p(S::Plain, wish)]);
    } else {
        out.push(vec![p(S::Need, format!("{} still need{} you: ", m.asks().len(), if m.asks().len() == 1 { "s" } else { "" })), p(S::Plain, names(&m.asks()))]);
    }
    if busy > 0 {
        out.push(vec![p(S::Dim, format!("{busy} go{} on without you.", if busy == 1 { "es" } else { "" }))]);
    }
    out
}

/// What matters most about an assignment, in someone's own words.
fn gist(m: &Model, a: &Agent) -> (S, String) {
    if let Some(q) = m.asks_of(&a.who).first() {
        let title = q.ask.as_ref().map_or(String::new(), |x| one_line(&x.title));
        let from = if q.is_worker() && q.who != a.who { format!("{}: ", q.short()) } else { String::new() };
        return (S::Need, format!("{from}{title}"));
    }
    match &a.state {
        State::Failed => (S::Plain, a.failure().map_or(String::new(), |f| one_line(f.0))),
        State::Working | State::Silent => (S::Dim, doing(m, a)),
        State::Queued(why) => (S::Dim, why.clone()),
        _ => (S::Dim, a.last_prose().map(first_words).unwrap_or_else(|| one_line(&a.title))),
    }
}

/// How many rows at the top of the desk always stay in sight.
pub fn pinned(m: &Model, w: usize) -> usize {
    glance(m).iter().map(|r| wrap_row(r, w.min(110)).len()).sum()
}

pub fn desk(m: &Model, w: usize, h: usize, goose: bool) -> Page {
    let w = w.min(110);
    let mut page = Page::new();
    let narrow = w < 60;
    for r in glance(m) {
        put(&mut page, wrap_row(&r, w));
    }
    let shown: Vec<&Agent> = m.assignments().filter(|a| !m.is_earlier(a)).collect();
    let name_w = shown.iter().map(|a| width(&a.name)).max().unwrap_or(0).clamp(8, 24);
    // Air between them, as long as it costs nobody a place on the screen.
    let airy = page.len() + shown.len() * 3 + 5 <= h;
    for (i, a) in shown.iter().enumerate() {
        if i == 0 || airy {
            gap(&mut page);
        }
        let workers = m.workers(&a.who);
        let asks = m.asks_of(&a.who).len();
        let (needs, news) = (asks > 0, a.is_new() && asks == 0);
        let mut words = vec![match needs {
            true if a.ask.is_none() => p(S::Need, format!("{asks} worker{} you", if asks == 1 { " needs" } else { "s need" })),
            true => p(S::Need, "needs you"),
            false => p(state_style(&a.state), a.state_words()),
        }];
        if news {
            words.push(p(S::YarnBold(a.yarn), " · new"));
        }
        if !workers.is_empty() && !narrow {
            let busy = workers.iter().filter(|x| x.busy()).count();
            words.push(p(S::Dim, if busy > 0 { format!(" · {busy} of {} at work", plural(workers.len(), "worker")) } else { format!(" · {}", plural(workers.len(), "worker")) }));
        }
        let name_s = if a.is_new() || needs { S::YarnBold(a.yarn) } else { S::Yarn(a.yarn) };
        let m0 = if needs { p(S::Need, "?") } else { mark(a) };
        let mark = [p(S::Plain, "  "), m0, p(S::Plain, " ")];
        let mut rows = if narrow {
            spread([&mark[..], &[p(name_s, a.name.clone())]].concat(), words, w)
        } else {
            let left = [&mark[..], &[p(name_s, pad(&a.name, name_w)), p(S::Plain, "  ")], &words].concat();
            spread(left, vec![p(S::Dim, clock(a.last, m.now))], w)
        };
        let (s, g) = gist(m, a);
        let s = if s == S::Need { S::Plain } else { s };
        rows.push(vec![p(S::Plain, "    "), p(s, cut(&g, w.saturating_sub(4)))]);
        link(&mut page, rows, Target::Talk(a.who.clone()));
    }
    let earlier = m.assignments().filter(|a| m.is_earlier(a)).count();
    if earlier > 0 {
        gap(&mut page);
        put(&mut page, vec![vec![p(S::Dim, format!("    {} put away · /find brings them back", plural(earlier, "assignment")))]]);
    }
    if shown.is_empty() {
        gap(&mut page);
        put(&mut page, vec![vec![p(S::Plain, "    A clear desk.")]]);
    }
    if goose && h >= page.len() + 10 && m.asks().is_empty() && !m.assignments().any(|a| m.is_busy(&a.who)) {
        gap(&mut page);
        put(&mut page, crate::goose::asleep(last_talk(m).map_or(0, |a| a.yarn)).into_iter().map(|r| [vec![p(S::Plain, "    ")], r].concat()).collect());
    }
    page
}

// ---- a swarm ----

pub struct Board {
    pub open: Option<usize>,
    pub more: bool,
}

pub fn board(m: &Model, a: &Agent, st: &Board, w: usize, h: usize) -> Page {
    let w = w.min(110);
    let workers = m.workers(&a.who);
    let mut page = Page::new();
    put(&mut page, spread(vec![mark(a), p(S::YarnBold(a.yarn), format!(" {}", a.name)), p(S::Plain, format!("  {}", a.state_words()))], vec![p(S::Dim, format!("since {}", clock(a.since, m.now)))], w));
    let mut row = vec![p(S::Plain, format!("{}  ", plural(workers.len(), "worker")))];
    row.extend(tally(&workers));
    let inset = |rows: Vec<Row>| rows.into_iter().map(|r| [vec![p(S::Plain, "  ")], r].concat()).collect();
    put(&mut page, inset(wrap_row(&row, w - 2)));
    put(&mut page, inset(wrap_row(&vec![p(S::Dim, purse(m, a))], w - 2)));

    let flying = workers.iter().filter(|x| x.busy()).count();
    if h >= 34 && flying > 0 {
        gap(&mut page);
        put(&mut page, inset(crate::goose::flock(flying, a.pulse, a.yarn, w - 4)));
    }

    // What is wrong comes first, whatever fits on the screen and whether or not it was seen.
    let odd: Vec<&&Agent> = [State::NeedsYou, State::Failed, State::Silent].iter().flat_map(|s| workers.iter().filter(move |x| x.state == *s)).collect();
    if !odd.is_empty() {
        gap(&mut page);
        let room = if st.more { odd.len() } else { (h / 5).max(3) };
        let mut first: Vec<&&Agent> = Vec::new();
        // At least one of each kind before a second of any.
        for s in ["needs you", "failed", "silent"] {
            first.extend(odd.iter().find(|x| x.state.word() == s).copied());
        }
        first.extend(odd.iter().filter(|x| !first.iter().any(|f| f.who == x.who)).take(room.saturating_sub(first.len())).copied().collect::<Vec<_>>());
        for x in odd.iter().filter(|x| first.iter().any(|f| f.who == x.who)) {
            let head = vec![p(state_style(&x.state), format!("  {} ", x.state.mark())), p(S::Bold, x.short().to_string()), p(state_style(&x.state), format!("  {}", x.state.word()))];
            let (_, g) = gist(m, x);
            let g = if x.state == State::Silent { format!("since {} · {g}", clock(x.last, m.now)) } else { g };
            let room = w.saturating_sub(row_width(&head) + 2);
            let rows = if room < 24 { vec![head, vec![p(S::Plain, format!("    {}", cut(&g, w.saturating_sub(4))))]] } else {
                let mut r = head;
                r.push(p(S::Dim, format!("  {}", cut(&g, room))));
                vec![r]
            };
            link(&mut page, rows, Target::Worker(x.who.clone()));
        }
        if odd.len() > first.len() {
            let rest = &odd[..];
            let n = |s: &str| rest.iter().filter(|x| x.state.word() == s && !first.iter().any(|f| f.who == x.who)).count();
            let t: Vec<String> = ["needs you", "failed", "silent"].iter().filter(|s| n(s) > 0).map(|s| format!("{} {}", n(s), if *s == "needs you" && n(s) > 1 { "need you" } else { s })).collect();
            link(&mut page, vec![vec![p(S::Bad, format!("  … and {}, not shown", t.join(", ")))]], Target::More);
        }
    }

    for (i, q) in a.plan.iter().enumerate() {
        let mine: Vec<&&Agent> = workers.iter().filter(|x| x.question == Some(i)).collect();
        gap(&mut page);
        let mut rows = Vec::new();
        for (j, r) in wrap_row(&vec![p(S::Bold, one_line(&q.text))], w - 5).into_iter().enumerate() {
            let mut row = vec![p(S::Bold, if j == 0 { format!("  {}  ", i + 1) } else { "     ".into() })];
            row.extend(r);
            rows.push(row);
        }
        rows.extend(answers(q, &mine, w));
        link(&mut page, rows, Target::Question(i));
        if st.open == Some(i) {
            gap(&mut page);
            let nw = mine.iter().map(|x| width(x.short())).max().unwrap_or(0).min(20);
            for x in &mine {
                let says = match (&x.back, &x.state) {
                    (Some(b), _) => b.answer.clone(),
                    (None, State::Working) => x.doing_now(),
                    (None, _) => gist(m, x).1,
                };
                let head = vec![p(S::Plain, "     "), mark(x), p(S::Plain, format!(" {}  ", pad(x.short(), nw)))];
                let doubt = if x.back.as_ref().is_some_and(|b| b.doubt.is_some()) { " (doubts)" } else { "" };
                let rows = if w < 60 {
                    vec![head, vec![p(S::Dim, format!("       {}", cut(&one_line(&says), w.saturating_sub(7 + doubt.len())))), p(S::Dim, doubt)]]
                } else {
                    let room = w.saturating_sub(row_width(&head) + doubt.len());
                    let mut r = head;
                    r.push(p(S::Dim, cut(&one_line(&says), room)));
                    r.push(p(S::Dim, doubt));
                    vec![r]
                };
                link(&mut page, rows, Target::Worker(x.who.clone()));
            }
        }
    }
    page
}

/// Who says what: one knot for each worker, beside the answer it came to. Knots that rely on the
/// same source are tied together, because they are one witness and not several.
fn answers(q: &crate::engine::Question, workers: &[&&Agent], w: usize) -> Vec<Row> {
    let mut by: BTreeMap<usize, Vec<&Agent>> = BTreeMap::new();
    let mut open: Vec<&Agent> = Vec::new();
    for x in workers {
        match x.back.as_ref().and_then(|b| b.position) {
            Some(at) => by.entry(at).or_default().push(x),
            None => open.push(x),
        }
    }
    fn source(a: &Agent) -> &str {
        a.back.as_ref().and_then(|b| b.sources.first()).map_or("", String::as_str)
    }
    let mut groups: Vec<(Row, String, usize)> = Vec::new();
    let mut tied: Vec<(usize, String)> = Vec::new();
    let mut order: Vec<(usize, Vec<&Agent>)> = by.into_iter().collect();
    order.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    for (at, v) in order {
        let mut bundles: Vec<Vec<&Agent>> = Vec::new();
        for x in &v {
            match bundles.iter_mut().find(|b| source(b[0]) == source(x)) {
                Some(b) => b.push(x),
                None => bundles.push(vec![x]),
            }
        }
        bundles.sort_by_key(|b| std::cmp::Reverse(b.len()));
        let mut row = Row::new();
        for (i, b) in bundles.iter().enumerate() {
            for (j, x) in b.iter().enumerate() {
                match (i, j) {
                    (0, 0) => {}
                    (_, 0) => row.push(p(S::Plain, " ")),
                    _ => row.push(p(S::Need, "─")),
                }
                row.push(mark(x));
            }
            if b.len() > 1 {
                tied.push((b.len(), source(b[0]).to_string()));
            }
        }
        groups.push((row, q.positions.get(at).cloned().unwrap_or_else(|| "something else".into()), v.len()));
    }
    if !open.is_empty() {
        let mut row = Row::new();
        for (i, x) in open.iter().enumerate() {
            if i > 0 {
                row.push(p(S::Plain, " "));
            }
            row.push(mark(x));
        }
        groups.push((row, "no answer yet".into(), open.len()));
    }
    let widest = groups.iter().map(|g| row_width(&g.0)).max().unwrap_or(0);
    let col = widest.min(w / 3);
    let mut out: Vec<Row> = Vec::new();
    for (row, label, n) in groups {
        let quiet = label == "no answer yet";
        let label = p(if quiet { S::Dim } else { S::Plain }, one_line(&label));
        if row_width(&row) <= col {
            let gap = col - row_width(&row) + 3;
            let lines = wrap_row(&vec![label], w.saturating_sub(5 + col + 3));
            for (i, l) in lines.into_iter().enumerate() {
                let lead = if i == 0 { [vec![p(S::Plain, "     ")], row.clone(), vec![p(S::Plain, " ".repeat(gap))]].concat() } else { vec![p(S::Plain, " ".repeat(5 + col + 3))] };
                out.push([lead, l].concat());
            }
        } else {
            // Too many for one line: the number first, then as many rows of knots as it takes.
            out.push(vec![p(S::Plain, format!("     {n}  ")), label]);
            out.extend(row.chunks((w.saturating_sub(5) / 2 * 2).max(2)).map(|c| [vec![p(S::Plain, "     ")], c.to_vec()].concat()));
        }
    }
    tied.sort_by_key(|t| std::cmp::Reverse(t.0));
    for (n, s) in tied.iter().take(1) {
        out.extend(prose(&format!("{n} answers are tied to one source: {}", one_line(s)), S::Need, 5, w));
    }
    if tied.len() > 1 {
        out.extend(prose(&match tied.len() - 1 { 1 => "and 1 more source is shared".to_string(), n => format!("and {n} more sources are shared") }, S::Dim, 5, w));
    }
    let doubts = workers.iter().filter(|w| w.back.as_ref().is_some_and(|b| b.doubt.is_some())).count();
    if doubts > 0 {
        out.extend(prose(&format!("{} a doubt", if doubts == 1 { "1 has".to_string() } else { format!("{doubts} have") }), S::Dim, 5, w));
    }
    out
}

/// Settled, set aside, unknown and the stop line, side by side and never added up.
fn purse(m: &Model, a: &Agent) -> String {
    let s = m.total(&a.who);
    let mut t = vec![cost(&s)];
    if s.open > 0 {
        t.push(format!("{} open, about {} set aside", s.open, money(s.held)));
    }
    if let Some((_, stop)) = a.limits {
        t.push(format!("stop line {}", money(stop)));
    }
    t.join(" · ")
}

// ---- one worker, and readers ----

pub fn worker(m: &Model, a: &Agent, w: usize) -> Page {
    let w = w.min(PROSE);
    let mut page = Page::new();
    put(&mut page, spread(vec![mark(a), p(S::YarnBold(a.yarn), format!(" {}", a.name)), p(state_style(&a.state), format!("  {}", a.state_words()))], vec![p(S::Dim, format!("since {}", clock(a.since, m.now)))], w));
    if let Some(q) = &a.ask {
        gap(&mut page);
        put(&mut page, ask_rows(q, w));
    }
    gap(&mut page);
    put(&mut page, labelled("Assignment", &a.title, S::Plain, w));
    if let Some(q) = a.question.and_then(|i| m.get(a.who.split('/').next()?)?.plan.get(i)) {
        put(&mut page, labelled("For the question", &q.text, S::Plain, w));
    }
    if let Some(b) = &a.back {
        put(&mut page, labelled("Answer", &b.answer, S::Bold, w));
        put(&mut page, labelled("Sources", &b.sources.join("; "), S::Plain, w));
        put(&mut page, labelled("Doubts", b.doubt.as_deref().unwrap_or("it named none"), S::Plain, w));
    }
    if let Some((why, way)) = a.failure().filter(|_| a.state == State::Failed) {
        put(&mut page, labelled("Failed because", why, S::Plain, w));
        put(&mut page, labelled("What now", way, S::Plain, w));
    }
    if a.state == State::Silent {
        put(&mut page, labelled("Silent", &format!("It began this and has given no sign since {}: {}. That is all Skein knows.", clock(a.last, m.now), a.doing().unwrap_or_default()), S::Plain, w));
        put(&mut page, labelled("What now", "/stop it, or say something to it. The others go on either way.", S::Plain, w));
    }
    put(&mut page, labelled("Model", &a.route, S::Plain, w));
    put(&mut page, labelled("Can reach", &a.reach, S::Plain, w));
    put(&mut page, labelled("Cost", &cost(&a.spend), S::Plain, w));
    // The open question is already at the top.
    let ask = a.ask.as_ref().and_then(|_| a.entries.iter().rposition(|(_, e)| matches!(e, Entry::Ask(_))));
    put(&mut page, rows_between(a, 1, ask.unwrap_or(a.entries.len()), w));
    if let Some(i) = ask {
        put(&mut page, rows_between(a, i + 1, a.entries.len(), w));
    }
    gap(&mut page);
    put(&mut page, now_rows(m, a, w, None));
    page
}

pub fn all(m: &Model, a: &Agent, w: usize) -> Page {
    let mut page = Page::new();
    // From the beginning, so with the model it began with. Later changes stand where they happened.
    put(&mut page, head(m, a, &a.first_route, w));
    put(&mut page, rows_between(a, 0, a.entries.len(), w));
    page
}

/// Whose conversation this is and what it may do. Printed above it.
pub fn head(m: &Model, a: &Agent, route: &str, w: usize) -> Vec<Row> {
    let w = w.min(PROSE);
    let began = clock(a.began, m.now);
    let line = "─".repeat(w.saturating_sub(width(&a.name) + width(&began) + 5));
    let mut out = vec![vec![p(S::Yarn(a.yarn), "── "), p(S::YarnBold(a.yarn), a.name.clone()), p(S::Yarn(a.yarn), format!(" {line} ")), p(S::Dim, began)]];
    out.extend(prose(&format!("{route} · {}", a.reach), S::Dim, 3, w));
    out
}

pub fn detail_page(a: &Agent, idx: usize, w: usize) -> Page {
    let mut page = Page::new();
    if let Entry::Tool { verb, arg, end, out, cut, ms, .. } = &a.entries[idx].1 {
        let end = end.as_ref().map(|(e, ok)| (e.as_str(), *ok));
        put(&mut page, vec![vec![p(S::Dim, format!("{verb} "))]]);
        put(&mut page, prose(arg, S::Bold, 2, w));
        if let Some((e, ok)) = end {
            put(&mut page, vec![vec![p(if ok { S::Dim } else { S::Bad }, format!("  {e} · {}", dur(*ms)))]]);
        }
        gap(&mut page);
        for l in out {
            let row = vec![p(diff_style(verb, l), crate::text::clean(l))];
            put(&mut page, wrap_row(&row, w - 2).into_iter().map(|r| [vec![p(S::Plain, "  ")], r].concat()).collect());
        }
        if *cut > 0 {
            gap(&mut page);
            put(&mut page, prose(&format!("This is what the model saw. {} more were left out for it and are kept in the journal.", bytes(*cut)), S::Dim, 2, w));
        }
    }
    page
}

/// What happened while the owner was away, from records alone.
pub fn report(m: &Model, since: Ms, w: usize) -> Page {
    let w = w.min(PROSE);
    let mut page = Page::new();
    put(&mut page, vec![vec![p(S::Bold, format!("Since {}", clock(since, m.now)))]]);
    for r in glance(m) {
        put(&mut page, wrap_row(&r, w));
    }
    let mut quiet = Vec::new();
    for a in m.assignments() {
        let asks = m.asks_of(&a.who);
        let family: Vec<&Agent> = std::iter::once(a).chain(m.workers(&a.who)).collect();
        let last = family.iter().map(|x| x.last).max().unwrap_or(0);
        if last <= since && asks.is_empty() && a.state != State::Failed {
            quiet.push(a.name.clone());
            continue;
        }
        gap(&mut page);
        let head = vec![mark(a), p(S::YarnBold(a.yarn), format!(" {}", a.name)), p(S::Plain, format!("  {}", a.state_words()))];
        link(&mut page, spread(head, vec![p(S::Dim, clock(a.last, m.now))], w), Target::Talk(a.who.clone()));
        for x in &asks {
            let from = if x.is_worker() { format!("{} asks", x.short()) } else { "asks".into() };
            let to = if x.is_worker() { Target::Worker(x.who.clone()) } else { Target::Talk(x.who.clone()) };
            link(&mut page, headed("", S::Need, &format!("? {from}: {}", x.ask.as_ref().map_or("", |q| &q.title)), w), to);
        }
        if let (Some((why, way)), State::Failed) = (a.failure(), &a.state) {
            put(&mut page, headed("", S::Plain, why, w));
            put(&mut page, headed("", S::Plain, way, w));
        } else if a.state == State::Finished {
            if let Some(t) = a.last_prose() {
                put(&mut page, headed("says", S::Dim, &first_words(t), w));
            }
        }
        for x in &family {
            for (at, e) in &x.entries {
                match e {
                    Entry::Judged { what, why, back } if *at > since => {
                        put(&mut page, headed("decided", S::Dim, what, w));
                        put(&mut page, prose(&format!("Because: {why}\nTo undo: {back}"), S::Dim, 9, w));
                    }
                    Entry::Tool { arg, end: Some((e, _)), .. } if *at > since && e == "outcome unknown" => {
                        put(&mut page, headed("unknown", S::Bad, &format!("no receipt for: {arg}"), w));
                    }
                    _ => {}
                }
            }
        }
        let bad: Vec<&&Agent> = family.iter().skip(1).filter(|x| matches!(x.state, State::Failed | State::Silent)).collect();
        for x in bad.iter().take(6) {
            link(&mut page, headed(x.state.word(), S::Bad, &format!("{}: {}", x.short(), gist(m, x).1), w), Target::Worker(x.who.clone()));
        }
        if bad.len() > 6 {
            put(&mut page, headed("", S::Bad, &format!("and {} more workers failed or silent · /workers {}", bad.len() - 6, a.name), w));
        }
        let asked: usize = family.iter().map(|x| x.asked).sum();
        let times = match asked { 0 => "did not ask you anything".to_string(), 1 => "asked you once".into(), n => format!("asked you {n} times") };
        put(&mut page, headed("in all", S::Dim, &format!("{} · {times}", cost(&m.total(&a.who))), w));
    }
    if !quiet.is_empty() {
        gap(&mut page);
        put(&mut page, prose(&format!("No change: {}", quiet.join(", ")), S::Dim, 0, w));
    }
    page
}

pub fn cost_page(m: &Model, a: &Agent, w: usize) -> Page {
    let w = w.min(PROSE);
    let s = m.total(&a.who);
    let mut page = Page::new();
    put(&mut page, vec![vec![p(S::Bold, format!("What {} has used", a.name))]]);
    gap(&mut page);
    let exact = |n: u64| format!("${}.{:09}", n / 1_000_000_000, n % 1_000_000_000);
    let mut say = |label: &str, text: String| put(&mut page, labelled(label, &text, S::Plain, w));
    say("Settled", if s.settled_n > 0 { format!("{} for {}, as the provider reported", exact(s.settled), plural(s.settled_n as usize, "request")) } else { "nothing".into() });
    if s.open > 0 {
        say("Set aside", format!("about {} for {} still open. An estimate, not a maximum", money(s.held), plural(s.open as usize, "request")));
    }
    say("Unknown", if s.unknown > 0 { format!("{}. No price was reported, so the real total is higher than what is settled by an amount nobody here knows", plural(s.unknown as usize, "request")) } else { "none".into() });
    if s.settled_n + s.unknown > 0 {
        say("Estimate", match s.estimate() {
            Some(e) => format!("~{}: settled, plus the largest settled cost for each unknown one. Skein compares this with the stop line; it bounds nothing", money(e)),
            None => "not possible: no cost has been settled yet".into(),
        });
    }
    if s.plan > 0 {
        say("On your plan", format!("{}, not metered. How much of the plan that used is unknown", plural(s.plan as usize, "request")));
    }
    if let Some((warn, stop)) = a.limits {
        say("Limits", format!("warns at {}, sends nothing new from {} on. Not a hard cap: requests already sent still count", money(warn), money(stop)));
    }
    say("Text", format!("{} tokens in, of them {} from the cache · {} out", count(s.tin), count(s.cached), count(s.tout)));
    say("Energy", "not measured".into());
    page
}

pub fn found(m: &Model, query: &str, w: usize) -> Page {
    let w = w.min(110);
    let hits = m.search(query);
    let mut page = Page::new();
    put(&mut page, vec![vec![p(S::Bold, format!("{} for ", plural(hits.len(), "result"))), p(S::Plain, one_line(query))]]);
    gap(&mut page);
    for (a, line) in hits {
        let to = if a.is_worker() { Target::Worker(a.who.clone()) } else { Target::Talk(a.who.clone()) };
        let head = vec![p(S::Plain, "  "), mark(a), p(S::YarnBold(a.yarn), format!(" {}", a.name)), p(S::Plain, format!("  {}", a.state_words()))];
        let mut rows = spread(head, vec![p(S::Dim, clock(a.last, m.now))], w);
        rows.push(vec![p(S::Dim, format!("    {}", cut(&one_line(&line), w.saturating_sub(4))))]);
        link(&mut page, rows, to);
    }
    page
}

pub fn help(verbs: &[crate::Verb], w: usize) -> Page {
    let w = w.min(PROSE);
    let mut page = Page::new();
    let mut rows = vec![vec![p(S::Bold, "Typing is always talking. The line under it says what Enter will do.")], Row::new()];
    for (k, t) in [
        ("Enter", "whatever the line below says. Twice while it works: stop the step and read this now"),
        ("Tab", "send, but only once the work is done. Completes a /command or @file. In a file, marks lines"),
        ("← →", "out and in. → steps into the last answer: files, outputs, workers. From a line of source, to where it came up. ← goes back, and in the end to the desk"),
        ("↑ ↓", "choose, or scroll; in a conversation, what you typed before"),
        ("Ctrl-F", "find anything while you type: what was said, workers, files, lines of the open file"),
        ("Ctrl-T", "the turns of a long conversation, in your own words"),
        ("Ctrl-N", "the next question that needs you, wherever it is"),
        ("/goose", "sends Gossamer away, or calls her back"),
        ("Ctrl-O", "the whole output of the last command"),
        ("Ctrl-C", "clears the line. On an empty line it offers to stop the work, and Enter confirms"),
        ("Ctrl-D", "leave. Work goes on"),
        ("Ctrl-J", "a new line in your text"),
        ("Space", "a page down, where there is something to read"),
    ] {
        rows.extend(labelled(k, t, S::Plain, w));
    }
    rows.push(Row::new());
    rows.push(vec![p(S::Dim, "The same words work here with a slash and in the shell without one.")]);
    rows.push(Row::new());
    for v in verbs {
        rows.extend(labelled(&format!("/{} {}", v.name, v.args), v.does, S::Plain, w));
    }
    rows.push(Row::new());
    rows.push(vec![p(S::Bold, "Marks")]);
    let marks: Vec<String> = [State::Queued(String::new()), State::Working, State::Finished, State::NeedsYou, State::Failed, State::Silent, State::Stopped].iter().map(|s| format!("{} {}", s.mark(), s.word())).collect();
    rows.extend(prose(&marks.join("   "), S::Plain, 2, w));
    put(&mut page, rows);
    page
}

// ---- a conversation, closer ----

/// Makes the places a text names, and the numbered outputs beside its steps, open where they stand.
/// A link can only show something. Nothing that a model writes can become an action.
fn come_alive(page: &mut Page, a: &Agent) {
    let mut named: Vec<Target> = Vec::new();
    let mut link = |t: Target| {
        // The n-th time this very place is named: it stays the same when others appear around it.
        let n = named.iter().filter(|x| **x == t).count();
        named.push(t.clone());
        Target::Link(n, Box::new(t))
    };
    for line in page.iter_mut() {
        let mut out = Row::new();
        for (s, t) in std::mem::take(&mut line.row) {
            let mut rest = t.as_str();
            for r in crate::code::refs(&t) {
                // As it is written, which may name several lines.
                let Some(at) = rest.find(&r.path) else { continue };
                let tail = &rest[at + r.path.len()..];
                let len = tail.find(|c: char| !(c.is_ascii_digit() || ":,-–".contains(c))).unwrap_or(tail.len());
                let end = at + r.path.len() + tail[..len].trim_end_matches([':', ',', '-', '–']).len();
                out.push((s, rest[..at].to_string()));
                line.links.push((out.len(), link(Target::Code(r.path.clone(), r.line, r.end))));
                out.push((S::Link(a.yarn), rest[at..end].to_string()));
                rest = &rest[end..];
            }
            // ` · /3` at the right of a step.
            let output = rest.rfind("· /").and_then(|at| Some((at + "· ".len(), rest[at + "· /".len()..].parse::<usize>().ok()?)));
            if let Some((at, i)) = output.and_then(|(at, no)| Some((at, detail(a, no)?))) {
                out.push((s, rest[..at].to_string()));
                line.links.push((out.len(), link(Target::Detail(i))));
                out.push((S::Link(a.yarn), rest[at..].to_string()));
            } else {
                out.push((s, rest.to_string()));
            }
        }
        line.row = out;
    }
}

/// A file. The strand runs beside the lines this conversation has touched.
pub fn source(a: &Agent, path: &str, marked: Option<(usize, usize)>, w: usize) -> Page {
    let w = w.min(130);
    let Some(lines) = crate::code::read(path) else {
        return vec![Line { row: vec![p(S::Bad, format!("{path} cannot be read"))], ..Line::default() }];
    };
    let mut touched = std::collections::HashSet::new();
    for (_, e) in &a.entries {
        if let Entry::Prose(t) | Entry::You { text: t, .. } = e {
            for r in crate::code::refs(t).into_iter().filter(|r| r.path == path && r.line > 1) {
                touched.extend(r.line..=r.end.min(r.line + 400));
            }
        }
    }
    let mut page = Page::new();
    let n = lines.len();
    put(&mut page, spread(vec![p(S::Plain, "  "), p(S::Bold, path.to_string())], vec![p(S::Dim, format!("{} · as it is now", plural(n, "line")))], w));
    gap(&mut page);
    let digits = n.to_string().len();
    let hash = [".py", ".sh", ".toml", ".rb"].iter().any(|k| path.ends_with(k));
    for (i, l) in lines.iter().enumerate() {
        let no = i + 1;
        let t = l.trim_start();
        let style = if t.starts_with("//") || (hash && t.starts_with('#')) { S::Dim } else { S::Plain };
        let bar = if touched.contains(&no) { p(S::Yarn(a.yarn), "│") } else { p(S::Plain, " ") };
        let inside = marked.is_some_and(|(from, to)| (from..=to).contains(&no));
        let indent = (l.len() - t.len()).min(24) + 2;
        let room = w.saturating_sub(digits + 4);
        let mut first = true;
        for r in wrap_row(&vec![(style, l.clone())], room.saturating_sub(indent).max(20).max(if width(l) <= room { room } else { 0 })) {
            let num = if first { format!(" {no:>digits$}") } else { " ".repeat(digits + 1) };
            let mut row = vec![bar.clone(), p(if inside { S::Here } else { S::Dim }, num), p(S::Plain, if first { "  ".into() } else { " ".repeat(2 + indent) })];
            row.extend(r);
            page.push(Line { row, to: Some(Target::Line(no)), tail: !first, ..Line::default() });
            first = false;
        }
    }
    page
}

/// The way back through a long conversation: his own words, never a summary (I-3).
pub fn turns(a: &Agent, now: Ms, w: usize, only: Option<(&str, usize)>) -> Page {
    let w = w.min(110);
    let mut page = Page::new();
    let starts = a.turns();
    let about = only.map(|(path, line)| about_line(a, path, line));
    let what = match (&about, only) {
        (Some(v), Some((path, line))) => format!("  {path}:{line} came up {}", if v.len() == 1 { "once".into() } else { format!("{} times", v.len()) }),
        _ => format!("  {}", plural(starts.len(), "turn")),
    };
    put(&mut page, vec![vec![p(S::YarnBold(a.yarn), a.name.clone()), p(S::Plain, what)]]);
    gap(&mut page);
    for (k, &i) in starts.iter().enumerate() {
        let (at, Entry::You { text, .. }) = &a.entries[i] else { continue };
        if about.as_ref().is_some_and(|v| !v.contains(&i)) {
            continue;
        }
        let end = starts.get(k + 1).copied().unwrap_or(a.entries.len());
        // A long pause is a landmark.
        if k > 0 && about.is_none() {
            let quiet = at.saturating_sub(a.entries[i - 1].0);
            if a.timed && quiet > 20 * 60 * 1000 {
                put(&mut page, vec![Row::new(), vec![p(S::Dim, format!("  {} later", dur(quiet).split(" min").next().map_or(String::new(), |t| t.to_string() + " min")))], Row::new()]);
            }
        }
        let time = if a.timed { format!("{}  ", clock(*at, now)) } else { String::new() };
        let head = vec![p(S::Plain, "  "), p(S::Dim, time.clone())];
        let room = w.saturating_sub(row_width(&head));
        let says = a.entries[i..end].iter().rev().find_map(|(_, e)| if let Entry::Prose(t) = e { Some(first_words(t)) } else { None }).unwrap_or_default();
        let rows = vec![[head, vec![p(S::Bold, cut(&one_line(text), room))]].concat(), vec![p(S::Plain, " ".repeat(2 + width(&time))), p(S::Dim, cut(&says, room))]];
        link(&mut page, rows, Target::Turn(i));
    }
    page
}

/// One turn as a page to walk around in: the same text as in the scrollback, but alive.
pub fn one_turn(a: &Agent, from: usize, w: usize) -> Page {
    let turns = a.turns();
    let at = turns.iter().position(|&t| t == from).unwrap_or(0);
    let to = turns.get(at + 1).copied().unwrap_or(a.entries.len());
    let mut page = Page::new();
    put(&mut page, rows_between(a, from, to, w));
    page.remove(0);
    come_alive(&mut page, a);
    gap(&mut page);
    // Neighbours, for reading on without going back.
    let near = |i: usize, word: &str| -> (Vec<Row>, Target) {
        let text = if let Entry::You { text, .. } = &a.entries[turns[i]].1 { one_line(text) } else { String::new() };
        (vec![vec![p(S::Dim, format!("  {word}  ")), p(S::Plain, cut(&text, w.min(PROSE).saturating_sub(12)))]], Target::Turn(turns[i]))
    };
    if at > 0 {
        let (rows, to) = near(at - 1, "before");
        link(&mut page, rows, to);
    }
    if at + 1 < turns.len() {
        let (rows, to) = near(at + 1, "after ");
        link(&mut page, rows, to);
    }
    page
}

/// The turns in which a line of source came up.
pub fn about_line(a: &Agent, path: &str, line: usize) -> Vec<usize> {
    let turns = a.turns();
    let names = |e: &Entry| matches!(e, Entry::Prose(t) | Entry::You { text: t, .. } if crate::code::refs(t).iter().any(|r| r.path == path && r.line > 1 && (r.line..=r.end).contains(&line)));
    turns.iter().enumerate().filter(|(k, &t)| a.entries[t..turns.get(k + 1).copied().unwrap_or(a.entries.len())].iter().any(|(_, e)| names(e))).map(|x| *x.1).collect()
}

/// The conversation he was last in, for going on with.
pub fn last_talk(m: &Model) -> Option<&Agent> {
    let said = |a: &Agent| a.entries.iter().rev().find(|(_, e)| matches!(e, Entry::You { .. })).map_or(0, |e| e.0);
    m.assignments().filter(|a| !a.away && m.workers(&a.who).is_empty()).max_by_key(|a| said(a))
}

pub fn welcome(m: &Model, w: usize) -> Vec<Row> {
    let w = w.min(PROSE);
    let mut out: Vec<Row> = glance(m).iter().flat_map(|r| wrap_row(r, w)).collect();
    if let Some(a) = last_talk(m) {
        out.push(Row::new());
        out.extend(spread(vec![p(S::Yarn(a.yarn), "● "), p(S::YarnBold(a.yarn), a.name.clone())], vec![p(S::Dim, clock(a.last, m.now))], w));
        let words = a.entries.iter().rev().find_map(|(_, e)| if let Entry::You { text, .. } = e { Some(one_line(text)) } else { None });
        out.push(vec![p(S::Dim, format!("  {}", cut(&words.unwrap_or_default(), w - 2)))]);
    }
    out
}

/// Everything whose words fit, nearest first: this file, this conversation, other names, what was
/// said elsewhere, files by name. It answers while he types.
pub fn jump(m: &Model, here: Option<&str>, file: Option<&str>, query: &str, w: usize) -> Vec<(Row, Target)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let fits = |t: &str| {
        let t = t.to_lowercase();
        words.iter().all(|w| t.contains(w.as_str()))
    };
    let mut out: Vec<(u32, Row, Target)> = Vec::new();
    let row = |a: Option<&Agent>, name: &str, text: &str| -> Row {
        let name_w = 24.min(w / 3);
        let style = a.map_or(S::Plain, |a| S::Yarn(a.yarn));
        vec![p(S::Plain, "  "), p(style, pad(name, name_w)), p(S::Plain, "  "), p(S::Dim, cut(&one_line(text), w.saturating_sub(name_w + 5)))]
    };
    if let Some(path) = file {
        for (i, l) in crate::code::read(path).unwrap_or_default().iter().enumerate().filter(|(_, l)| fits(l)) {
            out.push((0, row(None, &format!("line {}", i + 1), l.trim()), Target::Code(path.into(), i + 1, i + 1)));
        }
    }
    let top = here.and_then(|h| h.split('/').next());
    for a in &m.agents {
        let mine = a.who.split('/').next() == top;
        let near = if mine { 0 } else { 2 };
        if fits(&a.name) {
            let to = if a.is_worker() { Target::Worker(a.who.clone()) } else { Target::Talk(a.who.clone()) };
            out.push((1 + u32::from(a.is_worker()), row(Some(a), a.short(), &a.title), to));
        }
        if a.is_worker() {
            if let Some(b) = a.back.as_ref().filter(|b| fits(&b.answer) || b.sources.iter().any(|s| fits(s))) {
                out.push((4 + near, row(Some(a), a.short(), &b.answer), Target::Worker(a.who.clone())));
            }
            continue;
        }
        let turns = a.turns();
        for (k, &t) in turns.iter().enumerate().rev() {
            let end = turns.get(k + 1).copied().unwrap_or(a.entries.len());
            let said = a.entries[t..end].iter().find_map(|(_, e)| match e {
                Entry::You { text, .. } if fits(text) => Some((0, text.clone())),
                Entry::Prose(text) => text.lines().find(|l| fits(l)).map(|l| (1, l.to_string())),
                _ => None,
            });
            if let Some((rank, text)) = said {
                let when = if a.timed { format!("{} {}", a.name, clock(a.entries[t].0, m.now)) } else { a.name.clone() };
                out.push((3 + near + rank, row(Some(a), &when, &text), Target::At(a.who.clone(), t)));
            }
        }
    }
    for f in crate::code::all().iter().filter(|f| fits(f)) {
        out.push((4, row(None, f.rsplit('/').next().unwrap_or(f), f), Target::Code(f.clone(), 1, 1)));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| (x.1, x.2)).collect()
}
