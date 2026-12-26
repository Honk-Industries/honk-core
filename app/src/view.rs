//! What things look like. Pure functions from the model to rows, used by the interface and by
//! the commands alike. Column 1 belongs to Skein; text from anyone else is indented.

use crate::cited::{follow, Seen, Stands};
use crate::code::Ref;
use crate::event::{Ask, Ms, Sent};
use crate::model::{Agent, Entry, Model, Spend, State};
use crate::text::{clean, cut, one_line, pad, prose, prose_and_code, row_width, spread, width, wrap_row, Row, S};

// How wide things are in a window is decided here and nowhere else. Code, tables, changes and what
// commands print take all there is.

/// From here on a window has room to spare: a row of a list has its words in the middle and its facts
/// at the right, and source says beside a line who spoke of it.
pub const WIDE: usize = 140;

/// Prose. A longer line is hard to follow back to the left.
pub fn measure(w: usize) -> usize {
    w.min(if w < WIDE { 84 } else { 96 })
}

/// Lists and what stands above and below them. Further apart, a name and its facts are not one row.
pub fn breadth(w: usize) -> usize {
    w.min(160)
}

/// What a row leads to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Talk(String),
    /// The other threads about a folder.
    Folder(String),
    Detail(usize),
    /// A file, the lines of interest, and the entry that names them, if one does.
    Code(String, usize, usize, Option<usize>),
    /// A page of the web as a helper read it: who, what it calls it, and the lines. 0: none is named.
    Page(String, String, usize, usize),
    /// A line of the file on the screen.
    Line(usize),
    /// A piece of a conversation, by its first entry.
    Turn(usize),
    /// A turn of a certain conversation, and the words in it that were looked for.
    At(String, usize, String),
    /// The n-th open place on the page, so that two that lead to the same file stay two. In a file
    /// and in an output it is the line that names it.
    Link(usize, Box<Target>),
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
        State::Failed | State::Damaged | State::Unknown | State::Silent => S::Bad,
        State::Finished => S::Plain,
        State::Stopped => S::Dim,
        State::Working => S::Plain,
    }
}

// ---- numbers ----

/// Always dollars, always at least two figures, never `$0.00` for something that cost money.
pub fn money(pico: u64) -> String {
    let d = pico as f64 / 1e12;
    if pico == 0 {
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

fn searches(n: u64) -> String {
    format!("{} {}", count(n), if n == 1 { "search" } else { "searches" })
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
    if s.searches > 0 {
        parts.push(searches(s.searches));
    }
    if parts.is_empty() {
        "no request".into()
    } else {
        parts.join(" + ")
    }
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
    if s.searches > 0 {
        // That no price is known stands on the page of its costs.
        parts.push(searches(s.searches));
    }
    if parts.is_empty() {
        parts.push("no cost yet".into());
    }
    parts.join(" + ")
}

/// A clock time, not an age: it stays true while nobody redraws it.
pub fn clock(at: Ms, now: Ms) -> String {
    let tm = |ms: Ms| unsafe {
        let t = (ms / 1000) as _;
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
    let t = (at / 1000) as _;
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

/// The first paragraph, word for word. Skein never writes a summary of its own.
fn first_words(text: &str) -> String {
    let mut parts = text.split("\n\n").map(str::trim);
    let first = parts.clone().next().unwrap_or("");
    // A heading, a table or a code block says little in one line.
    let t = parts
        .find(|p| !p.starts_with(['|', '`', '#']))
        .unwrap_or(first)
        .replace("```", " ")
        .replace("**", "")
        .replace('`', "");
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

fn tool_rows(
    verb: &str,
    arg: &str,
    end: Option<(&str, bool)>,
    ms: Ms,
    cut_bytes: u64,
    detail: Option<usize>,
    (w, most): (usize, usize),
) -> Vec<Row> {
    let mut right: Row = Vec::new();
    let mut long = None;
    if let Some((e, ok)) = end {
        let e = one_line(e);
        if width(&e) > 30 {
            // A sentence has a row of its own, and the command keeps its room.
            long = Some(e);
        } else {
            // What he did himself is no failure.
            let style = if ok || e.starts_with("you stopped it") { S::Dim } else { S::Bad };
            right.extend((!e.is_empty()).then(|| p(style, e)));
        }
        if ms >= 1000 {
            right.push(p(S::Dim, dur(ms)));
        }
    }
    right.extend(detail.map(|n| p(S::Dim, format!("/{n}"))));
    for i in (1..right.len()).rev() {
        right.insert(i, p(S::Dim, " · "));
    }
    let arg = one_line(arg);
    // He types at a `%`, and the model at a `$`.
    let style = if is_change(verb) { S::Plain } else { S::Dim };
    let (verb, col) = if verb == "ran" { ("$", 2) } else { (verb, 9) };
    // A long one goes past the measure of the text, as code does, before anything of it is cut.
    let prose_w = w;
    let w = w.max(most.min(col + width(&arg) + 2 + row_width(&right)));
    let room = w.saturating_sub(col + 2 + row_width(&right));
    let mut out = if width(&arg) <= room || w < 60 {
        let mut lines = wrap_row(&vec![p(S::Plain, arg)], w.saturating_sub(col));
        if lines.len() > 3 {
            lines.truncate(3);
            lines[2] = vec![p(
                S::Plain,
                cut(&lines[2].iter().map(|x| x.1.as_str()).collect::<String>(), w.saturating_sub(col + 2)) + " …",
            )];
        }
        let last = lines.len() - 1;
        let mut out: Vec<Row> = Vec::new();
        for (i, l) in lines.into_iter().enumerate() {
            let mut row = vec![p(style, if i == 0 { pad(verb, col) } else { " ".repeat(col) })];
            row.extend(l);
            out.extend(spread(row, if i == last { right.clone() } else { Row::new() }, w));
        }
        out
    } else {
        spread(vec![p(style, pad(verb, col)), p(S::Plain, cut(&arg, room))], right, w)
    };
    if let Some(e) = long {
        out.extend(prose(&e, S::Bad, col, prose_w));
    }
    if cut_bytes > 0 {
        let t = format!("{} of the output were left out for the model. It has not seen them.", bytes(cut_bytes));
        out.extend(prose(&t, S::Dim, col, w));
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
    // Also a command too long to show in full. Files that were read open from their names.
    let has =
        |e: &Entry| matches!(e, Entry::Tool { out, arg, .. } if !quiet(e) && (!out.is_empty() || width(arg) > 50));
    has(&a.entries[idx].1).then(|| a.entries[..=idx].iter().filter(|(_, e)| has(e)).count())
}

pub fn detail(a: &Agent, no: usize) -> Option<usize> {
    (0..a.entries.len()).find(|&i| detail_no(a, i) == Some(no))
}

/// `lead`: what the model that sends a helper says to it. The mark of his own words is not on it.
fn you_rows(text: &str, lead: bool, yarn: u8, w: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for (i, r) in prose(text, S::Bold, 2, w).into_iter().enumerate() {
        let mut r = r;
        if i == 0 {
            r[0] = p(S::YarnBold(yarn), if lead { "> " } else { "% " });
        }
        out.push(r);
    }
    out
}

fn quiet(e: &Entry) -> bool {
    matches!(e, Entry::Tool { verb, end: Some((_, true)), cut: 0, .. } if verb == "read")
}

/// How many entries from here on are drawn as one: files read one after another are one step.
pub fn span(a: &Agent, idx: usize) -> usize {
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

/// A reply that is still being written, as it will stand there when it is an entry.
pub fn written(t: &str, w: usize) -> Vec<Row> {
    [vec![Row::new()], prose_and_code(t, S::Plain, 2, measure(w), w)].concat()
}

/// One entry as it goes into the scrollback, with the empty line that belongs before it.
pub fn entry_rows(a: &Agent, idx: usize, w: usize) -> Vec<Row> {
    let full = w;
    let w = measure(w);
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
        Entry::You { text, steer, lead } => {
            let mut rows = you_rows(text, *lead, a.yarn, w);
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
        Entry::Differs(what) => steps.extend(headed("reported", S::Bad, what, sw)),
        Entry::Undone { what, .. } => steps.extend(headed("undone", S::Bold, what, sw)),
        Entry::Moved(what, now) => steps.extend(headed(what, S::Dim, now, sw)),
        Entry::Tool { .. } if span(a, idx) > 1 => {
            let n = span(a, idx);
            let names: Vec<String> = a.entries[idx..idx + n]
                .iter()
                .filter_map(|(_, e)| if let Entry::Tool { arg, .. } = e { Some(one_line(arg)) } else { None })
                .collect();
            steps.extend(headed("read", S::Dim, &names.join("   "), sw));
        }
        Entry::Prose(t) => out.extend(prose_and_code(t, S::Plain, 2, w, full)),
        Entry::Tool { verb, arg, end, out: o, cut, ms, sent, .. } => {
            // That it went well shows in what came of it.
            let came = if o.is_empty() { "no output".into() } else { plural(o.len(), "line") };
            let end_ref = end.as_ref().map(|(e, ok)| match () {
                // Its rows say how each of them ended.
                () if sent.iter().any(|s| !s.state.is_empty()) => ("", true),
                () if *ok && e == "exit 0" => (came.as_str(), true),
                () => (e.as_str(), *ok),
            });
            steps.extend(tool_rows(verb, arg, end_ref, *ms, *cut, detail_no(a, idx), (sw, full.saturating_sub(2))));
            if is_change(verb) {
                steps.extend(small_change(o, full.saturating_sub(11)).into_iter().map(|r| {
                    let mut row = vec![p(S::Plain, " ".repeat(9))];
                    row.extend(r);
                    row
                }));
            } else if !sent.is_empty() {
                steps.extend(sent_rows(sent, a.yarn, sw.saturating_sub(9)).into_iter().map(|r| {
                    let mut row = vec![p(S::Plain, " ".repeat(9))];
                    row.extend(r);
                    row
                }));
            } else if let Some((_, false)) = end {
                // Other output is shown only when something went wrong.
                let col = if verb == "ran" { 2 } else { 9 };
                let tail = o.iter().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>();
                for l in &tail[tail.len().saturating_sub(4)..] {
                    steps
                        .push(vec![p(S::Plain, " ".repeat(col)), p(S::Dim, cut_line(l, full.saturating_sub(col + 2)))]);
                }
            }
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
        Entry::Withdrawn(why) => {
            steps.extend(headed("closed", S::Dim, &format!("the question is withdrawn: {why}"), sw))
        }
        Entry::Failed { why, way } => {
            out.extend(marked("×", S::Bad, why, w));
            if !way.is_empty() {
                out.extend(prose(way, S::Plain, 2, w));
            }
            // Work that breaks off leaves files as they are at that moment.
            if matches!(a.entries.get(idx + 1), None | Some((_, Entry::You { steer: false, .. }))) {
                out.extend(changed(a, idx).into_iter().flat_map(|c| prose(&format!("{c}."), S::Dim, 2, w)));
            }
            out.extend(goes_on(a, idx, w));
        }
        Entry::Stopped(by) => {
            let say = if a.timed && !a.here && a.go_on.is_none() { " Say something to go on." } else { "" };
            let (style, by) = match by.strip_prefix(crate::real::STOPPED) {
                Some(when) => (S::Dim, format!("You stopped it{when}")),
                None => (S::Bad, format!("Stopped: {by}")),
            };
            let seen = changed(a, idx).map_or(String::new(), |c| c + ". ");
            out.extend(marked("–", style, &format!("{by}. {seen}Everything up to here is kept.{say}"), w));
            out.extend(goes_on(a, idx, w));
        }
        Entry::End { ms, waited, spend } => {
            // Time the owner took is not time the work took.
            let seen = changed(a, idx).map_or(String::new(), |c| c + " · ");
            let mut t = seen + &format!("{} · {}", dur(ms.saturating_sub(*waited)), brief(spend));
            if *waited >= 1000 {
                t += &format!(" · waited {} for you", dur(*waited));
            }
            let turn = a.entries[..idx].iter().rev().take_while(|(_, e)| !matches!(e, Entry::You { steer: false, .. }));
            if turn.into_iter().any(|(_, e)| matches!(e, Entry::Tool { sent, .. } if !sent.is_empty())) {
                t += " · without its helpers";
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

/// How to go on with work that ended without an answer.
fn goes_on(a: &Agent, idx: usize, w: usize) -> Vec<Row> {
    if idx + 1 < a.entries.len() {
        return Vec::new();
    }
    // Here the line below says it, as long as it is true.
    if a.here {
        return Vec::new();
    }
    a.go_on.iter().flat_map(|way| prose(&format!("try: {way}"), S::Dim, 2, w)).collect()
}

fn cut_line(l: &str, w: usize) -> String {
    cut(&crate::text::clean(l).replace('\n', " "), w)
}

/// The lines of a small change, whole: cut off, two that differ further on would look the same. Of a
/// larger one there is only its size, and its number opens it with the lines around it.
fn small_change(patch: &[String], w: usize) -> Vec<Row> {
    let lines: Vec<_> = patch.iter().filter(|l| l.starts_with(['+', '-'])).map(|l| crate::text::clean(l)).collect();
    if lines.len() > 10 {
        return Vec::new();
    }
    // What all are indented by goes first when there is no room for it.
    let indent = |l: &String| l[1..].len() - l[1..].trim_start_matches(' ').len();
    let full = lines.iter().filter(|l| !l[1..].trim().is_empty());
    let shared = if lines.iter().any(|l| width(l) > w) { full.map(indent).min().unwrap_or(0) } else { 0 };
    let mut out = Vec::new();
    for l in &lines {
        let text = l[1..].get(shared..).unwrap_or("");
        for (i, r) in wrap_row(&vec![p(diff_style("edited", l), text)], w.saturating_sub(1)).into_iter().enumerate() {
            let sign = p(diff_style("edited", l), if i == 0 { &l[..1] } else { " " });
            out.push([vec![sign], r].concat());
        }
    }
    if out.len() > 16 {
        return Vec::new();
    }
    out
}

fn diff_style(verb: &str, l: &str) -> S {
    match l.as_bytes().first() {
        Some(b'+') if is_change(verb) => S::Good,
        Some(b'-') if is_change(verb) => S::Bad,
        _ => S::Dim,
    }
}

/// Whether a step says what became of a file, and not what the model did.
fn is_change(verb: &str) -> bool {
    matches!(verb, "created" | "edited" | "deleted")
}

/// Whether the change with this number was undone since.
fn taken_back(a: &Agent, id: &str) -> bool {
    let command = id.split(' ').next().unwrap_or("");
    a.entries.iter().any(|(_, e)| matches!(e, Entry::Undone { of, .. } if of.iter().any(|c| c == command)))
}

/// How often he has taken something back.
pub fn undone(a: &Agent) -> usize {
    a.entries.iter().filter(|(_, e)| matches!(e, Entry::Undone { .. })).count()
}

/// Lines that are new, and lines that are gone.
pub fn counts(added: u64, removed: u64) -> String {
    let some = [("+", added), ("\u{2212}", removed)].into_iter().filter(|l| l.1 > 0);
    some.map(|(sign, n)| format!("{sign}{n}")).collect::<Vec<_>>().join(" ")
}

/// What Skein itself saw of the turn that ends here: how many files were changed, and if no other
/// command ran after the one that changed them last. Whatever the answer says of tests, only that same
/// command can have tested it then.
fn changed(a: &Agent, end: usize) -> Option<String> {
    let (mut files, mut ran) = (std::collections::HashSet::new(), false);
    for (_, e) in a.entries[..end].iter().rev() {
        match e {
            Entry::You { steer: false, .. } => break,
            Entry::Tool { verb, arg, out, .. } if is_change(verb) => match arg.ends_with(" more files") {
                // `edited src/a.rs  +1 −1`
                true => files.extend(out.iter().filter_map(|l| Some(l.split_once(' ')?.1.rsplit_once("  ")?.0))),
                false => files.extend([arg.as_str()]),
            },
            Entry::Tool { .. } => ran |= files.is_empty(),
            _ => {}
        }
    }
    match files.len() {
        0 => None,
        n => Some(format!("{} changed{}", plural(n, "file"), if ran { "" } else { ", no command since" })),
    }
}

/// Text behind a mark in column 1.
pub fn marked(m: &str, s: S, text: &str, w: usize) -> Vec<Row> {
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

/// What it is doing. A lead does nothing itself while its helpers work.
fn doing(m: &Model, a: &Agent) -> String {
    let sent = a.waits_for();
    if !sent.is_empty() {
        let over = |x: &&&Agent| !x.busy() && x.ask.is_none() && sent.iter().any(|s| s.name == x.short());
        let left = sent.len() - m.helpers(&a.who).iter().filter(over).count().min(sent.len());
        return format!("waiting for {}", plural(left.max(1), "helper"));
    }
    one_line(&a.doing_now())
}

/// Turns when something has arrived, and only then.
fn spindle(a: &Agent) -> (S, String) {
    p(S::YarnBold(a.yarn), ["╷ ", "╴ ", "╵ ", "╶ "][a.pulse as usize % 4])
}

/// What is happening right now, for the lines above the input.
/// `most`: how many rows there are for its helpers.
pub fn now_rows(m: &Model, a: &Agent, w: usize, most: usize, goose: Option<Vec<Row>>) -> Vec<Row> {
    let w = measure(w);
    let mut out: Vec<Row> = Vec::new();
    let helpers = at_work(m, a, w, most);
    if !helpers.is_empty() {
        out.extend(helpers);
        out.push(Row::new());
    }
    match &a.state {
        State::Working => {
            // Without news of its own the screen speaks of the moment it was asked, and says so.
            let then = a.looked.unwrap_or(m.now);
            let since = match a.looked {
                Some(at) => format!("last checked {} · Ctrl-L looks again", clock(at, m.now)),
                None => format!("since {}", clock(a.turn, m.now)),
            };
            // A quiet model is not a thoughtful one: after a while, say what is known.
            let quiet = then.saturating_sub(a.last) >= crate::goose::SIT_AFTER
                && a.doing().is_none()
                && (a.spend.open > 0 || a.partial.is_some());
            let text = if a.partial.is_some() && !quiet {
                "writing".to_string()
            } else if quiet {
                format!(
                    "still waiting for {} · nothing since {}",
                    if a.partial.is_some() { "the rest" } else { "a reply" },
                    clock(a.last, m.now)
                )
            } else {
                doing(m, a)
            };
            let since = if quiet && a.looked.is_none() { String::new() } else { since };
            let what = |used: usize| p(S::Plain, cut(&text, w.saturating_sub(since.len() + used + 2)));
            match goose.as_deref() {
                Some([top, feet]) => {
                    out.push(top.clone());
                    let used = row_width(feet) + 2;
                    out.extend(spread(
                        [feet.clone(), vec![p(S::Plain, "  "), what(used)]].concat(),
                        vec![p(S::Dim, since.clone())],
                        w,
                    ));
                }
                _ => out.extend(spread(vec![spindle(a), what(2)], vec![p(S::Dim, since.clone())], w)),
            }
        }
        State::Silent => {
            let head = format!("no sign since {} · ", clock(a.last, m.now));
            let room = w.saturating_sub(width(&head) + 2);
            out.push(vec![p(S::Bad, format!("! {head}")), p(S::Plain, cut(&one_line(&a.doing_now()), room))]);
        }
        _ => out.extend(goose.unwrap_or_default()),
    }
    // His words as they will stand once they are read, and where the time will be, when.
    if !a.pending.is_empty() && row_width(out.last().unwrap_or(&Row::new())) > 0 {
        out.push(Row::new());
    }
    for (i, (_, text, after)) in a.pending.iter().enumerate() {
        let when = match after {
            _ if !a.busy() => "when you go on",
            true => "when it is done",
            false => "before its next step",
        };
        let last = if i + 1 == a.pending.len() { " · /unsend" } else { "" };
        let when = format!("{when}{last}");
        // In a narrow window that goes below.
        let room = w.saturating_sub(width(&when) + 4);
        let room = if room < 24 { w.saturating_sub(2) } else { room };
        out.extend(spread(vec![p(S::Dim, "% "), p(S::Plain, cut(&one_line(text), room))], vec![p(S::Dim, when)], w));
    }
    out
}

fn tally(agents: &[&Agent]) -> Row {
    let mut n: Vec<(State, usize)> = Vec::new();
    for s in [State::NeedsYou, State::Failed, State::Silent, State::Working, State::Finished, State::Stopped] {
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

fn helpers_failed(n: usize) -> String {
    format!("{} failed", plural(n, "helper"))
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
    // What failed long ago is marked in the list, and is no news.
    let news = |a: &Agent| m.looked.is_none() || m.now.saturating_sub(a.last) < 24 * 3600 * 1000;
    let failed: Vec<&Agent> =
        m.assignments().filter(|a| a.state == State::Failed && !m.is_earlier(a) && news(a)).collect();
    let busy = m.assignments().filter(|a| m.is_busy(&a.who)).count();
    let mut out: Vec<Row> = Vec::new();
    let mut row = vec![p(S::Plain, hello)];
    let damaged: Vec<&Agent> = m.assignments().filter(|a| a.state == State::Damaged).collect();
    // It would be no comfort before what went wrong.
    let calm = failed.is_empty() && damaged.is_empty();
    if asks.is_empty() && calm {
        row.push(p(S::Bold, NOTHING));
    } else if !asks.is_empty() {
        row.push(p(
            S::Need,
            if asks.len() == 1 { "1 needs you: ".into() } else { format!("{} need you: ", asks.len()) },
        ));
        row.push(p(S::Plain, names(&asks)));
    }
    if calm || !asks.is_empty() {
        out.push(std::mem::take(&mut row));
    }
    if !failed.is_empty() {
        row.push(p(S::Bad, format!("{} failed: ", failed.len())));
        row.push(p(S::Plain, format!("{}. ", names(&failed))));
    }
    let unknown: Vec<&Agent> = m.assignments().filter(|a| a.state == State::Unknown).collect();
    if !unknown.is_empty() {
        row.push(p(S::Bad, format!("{} unknown: ", unknown.len())));
        row.push(p(S::Plain, format!("{}. ", names(&unknown))));
    }
    if !damaged.is_empty() {
        row.push(p(S::Bad, format!("{} damaged: ", damaged.len())));
        row.push(p(S::Plain, format!("{}. ", names(&damaged))));
    }
    row.push(p(
        S::Dim,
        match busy {
            0 if !unknown.is_empty() => "Nothing else is known to run.".into(),
            0 => "Nothing is running.".into(),
            n => format!("{n} at work."),
        },
    ));
    // No failure of the thread, which may well do without. Said once it is known, and not in red.
    let short: Vec<(&Agent, usize)> =
        m.assignments().map(|a| (a, m.failed_helpers(a))).filter(|x| x.1 > 0 && !m.is_earlier(x.0)).collect();
    if !short.is_empty() {
        let leads: Vec<&Agent> = short.iter().map(|x| x.0).collect();
        row.push(p(S::Plain, format!(" {} in {}.", helpers_failed(short.iter().map(|x| x.1).sum()), names(&leads))));
    }
    // Work goes on elsewhere, and this page does not follow it by itself.
    if let (Some(at), true) = (m.looked, busy > 0) {
        row.push(p(S::Dim, format!(" As of {}. Ctrl-L looks again.", clock(at, m.now))));
    }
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
        out.push(vec![
            p(S::Need, format!("{} still need{} you: ", m.asks().len(), if m.asks().len() == 1 { "s" } else { "" })),
            p(S::Plain, names(&m.asks())),
        ]);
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
        let from = if q.is_helper() && q.who != a.who { format!("{}: ", q.short()) } else { String::new() };
        return (S::Need, format!("{from}{title}"));
    }
    match &a.state {
        State::Failed | State::Damaged | State::Unknown | State::Stopped if !a.detail.is_empty() => {
            (S::Plain, one_line(&a.detail))
        }
        State::Failed | State::Damaged => (S::Plain, a.failure().map_or(String::new(), |f| one_line(f.0))),
        State::Working if m.looked.is_some() => (S::Dim, String::new()),
        State::Working | State::Silent => (S::Dim, doing(m, a)),
        _ => (S::Dim, a.last_prose().map(first_words).unwrap_or_else(|| one_line(&a.title))),
    }
}

/// What stands above the list. In a low window only how many, as the list itself says who.
fn above(m: &Model, h: usize) -> Vec<Row> {
    let all: Vec<&Agent> = m.assignments().filter(|a| !m.is_earlier(a)).collect();
    if h >= 16 || all.is_empty() {
        return glance(m);
    }
    let asks = m.asks().len();
    let failed = all.iter().map(|a| m.failed_helpers(a)).sum();
    let mut row = tally(&all.into_iter().filter(|a| a.state != State::NeedsYou).collect::<Vec<_>>());
    if failed > 0 {
        row.push(p(S::Plain, format!(" · {}", helpers_failed(failed))));
    }
    if asks > 0 {
        row.splice(
            0..0,
            [p(S::Need, format!("? {asks} need{} you", if asks == 1 { "s" } else { "" })), p(S::Dim, " · ")],
        );
    }
    vec![row]
}

/// How many rows at the top of the desk always stay in sight.
pub fn pinned(m: &Model, w: usize, h: usize) -> usize {
    above(m, h).iter().map(|r| wrap_row(r, breadth(w)).len()).sum::<usize>() + 1
}

/// The first rows of a text. That there is more shows at the end of the last.
fn at_most(style: S, text: &str, w: usize, most: usize) -> Vec<Row> {
    if most < 2 {
        return vec![vec![p(style, cut(text, w))]];
    }
    let mut rows = wrap_row(&vec![p(style, text)], w.saturating_sub(2));
    if rows.len() > most {
        rows.truncate(most);
        rows[most - 1].push(p(style, " …"));
    }
    rows
}

/// What it said last, or what else matters most. With more than one row for it, an answer stands
/// there as it was written.
fn last_said(m: &Model, a: &Agent, w: usize, most: usize) -> Vec<Row> {
    let (s, g) = gist(m, a);
    let answer = a.last_prose().filter(|t| most > 1 && s == S::Dim && !a.busy() && first_words(t) == g);
    let Some(text) = answer else {
        return at_most(if s == S::Need { S::Plain } else { s }, &g, w, most);
    };
    let mut rows = prose(text, S::Dim, 0, measure(w).saturating_sub(2));
    rows.retain(|r| row_width(r) > 0);
    if rows.len() > most {
        rows.truncate(most);
        rows[most - 1].push(p(S::Dim, " …"));
    }
    rows
}

/// A row of a list where there is room to spare: who, what was said, and what is known of it.
fn across(who: [Row; 2], words: Vec<Row>, facts: Vec<String>, at: usize, w: usize) -> Vec<Row> {
    let mut who = who.into_iter();
    let (mut words, mut facts) = (words.into_iter(), facts.into_iter().filter(|f| !f.is_empty()));
    let mut out = Vec::new();
    loop {
        let (left, mid, right) = (who.next(), words.next(), facts.next());
        if left.is_none() && mid.is_none() && right.is_none() {
            return out;
        }
        let mut row = left.unwrap_or_default();
        if let Some(mid) = mid {
            row.push(p(S::Plain, " ".repeat(at.saturating_sub(row_width(&row)))));
            row.extend(mid);
        }
        out.extend(spread(row, right.map_or(Row::new(), |f| vec![p(S::Dim, f)]), w));
    }
}

/// How much of it the facts at the right of such a row take.
const FACTS: usize = 30;

/// A thread with all there is to say about it in a list. `most`: rows for what was said last.
fn card(m: &Model, a: &Agent, name_w: usize, w: usize, most: usize) -> Vec<Row> {
    let helpers = m.helpers(&a.who);
    let asks = m.asks_of(&a.who).len();
    let (needs, news) = (asks > 0, a.is_new() && asks == 0);
    let mut state = vec![match needs {
        true if a.ask.is_none() => {
            p(S::Need, format!("{asks} helper{} you", if asks == 1 { " needs" } else { "s need" }))
        }
        true => p(S::Need, "needs you"),
        false => p(state_style(&a.state), a.state.word()),
    }];
    if news {
        state.push(p(S::YarnBold(a.yarn), " · new"));
    }
    let failed = helpers.iter().filter(|x| x.state == State::Failed).count();
    let sent = match (helpers.len(), failed, helpers.iter().filter(|x| x.busy()).count()) {
        (0, ..) => String::new(),
        (n, 0, 0) => plural(n, "helper"),
        (n, 0, busy) => format!("{busy} of {} at work", plural(n, "helper")),
        (n, failed, 0) => format!("{}, {failed} failed", plural(n, "helper")),
        (n, failed, busy) => format!("{}, {failed} failed, {busy} at work", plural(n, "helper")),
    };
    let name_s = if a.is_new() || needs { S::YarnBold(a.yarn) } else { S::Yarn(a.yarn) };
    let mark = [p(S::Plain, "  "), if needs { p(S::Need, "?") } else { mark(a) }, p(S::Plain, " ")];
    let when = clock(a.last, m.now);
    let g = gist(m, a).1;
    // Until he can name them, his first words say more than the name does.
    let title = one_line(&a.title);
    let said = |w: usize| {
        let mut rows = Vec::new();
        if m.looked.is_some() && !title.is_empty() {
            rows.extend(at_most(S::Plain, &title, w, most.div_ceil(2)));
        }
        if m.looked.is_none() || !(g.is_empty() || g == title) {
            rows.extend(last_said(m, a, w, most));
        }
        rows
    };
    if w >= WIDE {
        let at = name_w.max(22) + 6;
        let who = [[&mark[..], &[p(name_s, a.name.clone())]].concat(), [vec![p(S::Plain, "    ")], state].concat()];
        let spent = m.total(&a.who);
        let spent = if spent.settled_n + spent.unknown + spent.plan + spent.searches == 0 {
            String::new()
        } else {
            cost(&spent)
        };
        return across(who, said(w - at - FACTS), vec![when, sent, spent], at, w);
    }
    let mut rows = if w < 60 {
        if m.failed_helpers(a) > 0 {
            state.push(p(S::Plain, format!(" · {}", helpers_failed(m.failed_helpers(a)))));
        }
        spread([&mark[..], &[p(name_s, a.name.clone())]].concat(), state, w)
    } else {
        if !sent.is_empty() {
            state.push(p(S::Dim, format!(" · {sent}")));
        }
        let left = [&mark[..], &[p(name_s, pad(&a.name, name_w)), p(S::Plain, "  ")], &state].concat();
        spread(left, vec![p(S::Dim, when)], w)
    };
    rows.extend(said(w.saturating_sub(4)).into_iter().map(|r| [vec![p(S::Plain, "    ")], r].concat()));
    rows
}

/// A thread in one row: his own words say more than its name. Its answer too, if he is at it.
fn in_brief(m: &Model, a: &Agent, name_w: usize, w: usize, at: bool) -> Vec<Row> {
    let (asks, failed) = (!m.asks_of(&a.who).is_empty(), m.failed_helpers(a));
    let left = [
        p(S::Plain, "  "),
        if asks { p(S::Need, "?") } else { mark(a) },
        p(S::Plain, " "),
        // Two dozen names in as many colours would be noise.
        p(S::Dim, pad(&a.name, name_w)),
        p(S::Plain, "  "),
    ];
    let (mut row, mut title) = (left.to_vec(), one_line(&a.title));
    if asks {
        row.push(p(S::Need, "needs you · "));
    } else if a.state != State::Finished && (w >= 72 || failed == 0) {
        row.push(p(state_style(&a.state), format!("{} · ", a.state.word())));
    }
    // Where there is little room this comes first: that it is at work shows in its mark.
    if failed > 0 {
        row.push(p(S::Plain, helpers_failed(failed)));
        // What he asked follows if more than a word of it fits.
        if row_width(&row) + 20 < w {
            row.push(p(S::Plain, " · "));
        } else {
            title.clear();
        }
    }
    let time = if w < 60 { String::new() } else { clock(a.last, m.now) };
    let room = w.saturating_sub(row_width(&row) + width(&time) + 2);
    let (s, words) = gist(m, a);
    let answered = !words.is_empty() && words != one_line(&a.title);
    if w >= WIDE && answered {
        // Both stand side by side, for every one of them.
        let to = name_w + 6 + 60;
        row.push(p(S::Plain, cut(&title, to.saturating_sub(row_width(&row) + 2))));
        row.push(p(S::Plain, " ".repeat(to.saturating_sub(row_width(&row)))));
        let room = w.saturating_sub(to + width(&time) + 2);
        row.push(p(if s == S::Need { S::Plain } else { s }, cut(&words, room)));
        return spread(row, vec![p(S::Dim, time)], w);
    }
    row.push(p(S::Plain, cut(&title, room)));
    let mut rows = spread(row, vec![p(S::Dim, time)], w);
    if at && answered {
        rows.push(vec![
            p(S::Plain, "    "),
            p(if s == S::Need { S::Plain } else { s }, cut(&words, w.saturating_sub(4))),
        ]);
    }
    rows
}

/// The threads about one folder, the latest last.
struct Pile<'a> {
    folder: Option<&'a str>,
    here: bool,
    shown: Vec<&'a Agent>,
    older: usize,
}

/// This folder comes last, next to the line to type in. Of another there are the latest few and
/// whatever goes on or needs him, until he unfolds it.
fn piles<'a>(m: &'a Model, unfolded: &[String]) -> Vec<Pile<'a>> {
    const FEW: usize = 3;
    let mut out: Vec<Pile> = Vec::new();
    for a in m.assignments().filter(|a| !m.is_earlier(a)) {
        let folder = a.folder.as_deref();
        match out.iter_mut().find(|x| x.folder == folder) {
            Some(x) => x.shown.push(a),
            None => {
                let here = folder.is_some_and(crate::code::starts_in);
                out.push(Pile { folder, here, shown: vec![a], older: 0 });
            }
        }
    }
    // Where Skein is only asked now and then, nothing moves under his eyes.
    if m.looked.is_some() {
        for x in &mut out {
            x.shown.sort_by_key(|a| a.last);
        }
    }
    out.sort_by_key(|x| (x.here, x.shown.last().map(|a| a.last)));
    if out.len() > 1 {
        for x in out.iter_mut().filter(|x| !x.here && !unfolded.iter().any(|f| f == x.folder.unwrap_or(""))) {
            let (n, mut i) = (x.shown.len(), 0);
            // One alone is shown, for the row that would say so.
            if n == FEW + 1 {
                continue;
            }
            x.shown.retain(|a| {
                i += 1;
                i + FEW > n || m.is_busy(&a.who) || !m.asks_of(&a.who).is_empty()
            });
            x.older = n - x.shown.len();
        }
    }
    out
}

/// `unfolded`: the folders of which he wants to see every thread. `sel`: where he is.
/// The higher the window, the more of what was said.
pub fn desk(m: &Model, w: usize, h: usize, goose: bool, unfolded: &[String], sel: Option<&Target>) -> Page {
    let of = |most| desk_with(m, breadth(w), h, goose, unfolded, sel, most);
    [6, 4, 2].into_iter().map(of).find(|page| page.len() + 6 <= h).unwrap_or_else(|| of(1))
}

fn desk_with(
    m: &Model,
    w: usize,
    h: usize,
    goose: bool,
    unfolded: &[String],
    sel: Option<&Target>,
    most: usize,
) -> Page {
    let mut page = Page::new();
    let narrow = w < 60;
    for r in above(m, h) {
        put(&mut page, wrap_row(&r, w));
    }
    gap(&mut page);
    let piles = piles(m, unfolded);
    let headed = piles.len() > 1 || piles.iter().any(|x| !x.here && x.folder.is_some());
    let count: usize = piles.iter().map(|x| x.shown.len()).sum();
    let widest = piles.iter().flat_map(|x| &x.shown).map(|a| width(&a.name)).max().unwrap_or(0);
    // Everything about each of them, with air between, as long as it costs nobody a place on the
    // screen. Otherwise a row for each, and more about the one he is at.
    let tall = if m.looked.is_some() { 4 } else { 3 };
    let airy = page.len() + count * tall + if headed { piles.len() * 3 } else { 0 } + 5 <= h;
    let brief = !airy && m.looked.is_some();
    let name_w = widest.clamp(8, if brief && narrow { 14 } else { 24 });
    for (n, x) in piles.iter().enumerate() {
        if headed {
            if n > 0 {
                gap(&mut page);
            }
            let folder = x.folder.map_or("no folder on record".into(), crate::real::short);
            let total = plural(x.shown.len() + x.older, "thread");
            let right = vec![p(S::Dim, if narrow { String::new() } else { total })];
            let style = if x.here { S::Bold } else { S::Plain };
            let left = vec![p(S::Plain, "  "), p(style, crate::text::cut_front(&folder, w.saturating_sub(16)))];
            put(&mut page, spread(left, right, w));
            let key = x.folder.unwrap_or("");
            let open = unfolded.iter().any(|f| f == key);
            if x.older > 0 || open && !x.here {
                let words = if open { "    the latest only".into() } else { format!("    {} older", x.older) };
                link(&mut page, vec![vec![p(S::Dim, words)]], Target::Folder(key.to_string()));
            }
        }
        for (i, a) in x.shown.iter().enumerate() {
            if airy && (i > 0 || headed) {
                gap(&mut page);
            }
            let to = Target::Talk(a.who.clone());
            let rows = if brief { in_brief(m, a, name_w, w, sel == Some(&to)) } else { card(m, a, name_w, w, most) };
            link(&mut page, rows, to);
        }
    }
    let earlier = m.assignments().filter(|a| m.is_earlier(a)).count();
    if earlier > 0 {
        gap(&mut page);
        put(
            &mut page,
            vec![vec![p(S::Dim, format!("    {} put away · /search finds them", plural(earlier, "thread")))]],
        );
    }
    if piles.is_empty() {
        put(&mut page, vec![vec![p(S::Plain, "    A clear desk.")]]);
        if m.looked.is_some() {
            put(&mut page, prose("What you ask with `skein ask` in the shell is here afterwards.", S::Dim, 4, w));
        }
    }
    if goose && h >= page.len() + 10 && m.asks().is_empty() && !m.assignments().any(|a| m.is_busy(&a.who)) {
        gap(&mut page);
        put(
            &mut page,
            crate::goose::asleep(last_talk(m).map_or(0, |a| a.yarn))
                .into_iter()
                .map(|r| [vec![p(S::Plain, "    ")], r].concat())
                .collect(),
        );
    }
    page
}

// ---- helpers ----

/// Whoever a thread has sent: what each was told, what it does or says, and what it costs. Each
/// opens as the conversation it is.
pub fn helpers(m: &Model, a: &Agent, w: usize, h: usize) -> Page {
    let w = breadth(w);
    let mut all = m.helpers(&a.who);
    // As they were sent, and not as news of them came.
    let order: Vec<&str> = steps_of(a).map(|s| s.name.as_str()).collect();
    all.sort_by_key(|x| order.iter().position(|name| *name == x.short()));
    let mut page = Page::new();
    let title = vec![p(S::Bold, "The helpers of "), p(S::YarnBold(a.yarn), a.name.clone())];
    let mut sum = Spend::default();
    all.iter().for_each(|x| sum.add(&x.spend));
    put(&mut page, spread(title, vec![p(S::Dim, cost(&sum))], w));
    let mut row = vec![p(S::Plain, "  ")];
    row.extend(tally(&all));
    put(&mut page, vec![row]);
    let flying = all.iter().filter(|x| x.busy()).count();
    if h >= 20 + 3 * all.len() && flying > 1 {
        gap(&mut page);
        let birds = crate::goose::flock(flying, a.pulse, a.yarn, w - 4);
        put(&mut page, birds.into_iter().map(|r| [vec![p(S::Plain, "  ")], r].concat()).collect());
    }
    // As in the list: the higher the window, the more of each.
    let of = |x: &Agent, most: usize| {
        let words = match x.ask {
            Some(_) => p(S::Need, "needs you"),
            None => p(state_style(&x.state), x.state.word()),
        };
        let mark = [p(S::Plain, "  "), mark(x), p(S::Plain, " ")];
        let name = p(S::YarnBold(a.yarn), x.short());
        let (model, spent, when) = (model_name(&x.route), cost(&x.spend), clock(x.last, m.now));
        let g = if x.busy() { one_line(&x.doing_now()) } else { gist(m, x).1 };
        let said = |w: usize| {
            let mut rows = at_most(S::Plain, &one_line(&x.title), w, most);
            if !g.is_empty() && g != one_line(&x.title) {
                rows.extend(match x.busy() {
                    true => at_most(S::Dim, &g, w, most),
                    false => last_said(m, x, w, most),
                });
            }
            // What its answer calls 1.txt, and nobody else does.
            let last = steps_of(a).filter(|s| s.name == x.short() && !x.busy()).last();
            for (file, url) in last.iter().filter(|_| most > 1).flat_map(|s| &s.sources) {
                let what = if url.is_empty() { "what a search showed" } else { url.trim_start_matches("https://") };
                rows.push(vec![p(S::Dim, cut(&format!("{file}  {what}"), w))]);
            }
            rows.extend(last.into_iter().flat_map(|s| &s.wrong).map(|t| vec![p(S::Bad, cut(t, w))]));
            rows
        };
        if w >= WIDE {
            let who = [[&mark[..], &[name]].concat(), vec![p(S::Plain, "    "), words]];
            return across(who, said(w - 28 - FACTS), vec![format!("{model} · {when}"), spent], 28, w);
        }
        let head = [&mark[..], &[name, p(S::Plain, "  "), words]].concat();
        // Before the facts need a row of their own, the model is left out: its own page says it.
        let facts = format!("{model} · {spent} · {when}");
        let fits = row_width(&head) + width(&facts) + 2 <= w;
        let facts = if fits { facts } else { format!("{spent} · {when}") };
        let mut rows = spread(head, vec![p(S::Dim, facts)], w);
        rows.extend(said(w.saturating_sub(4)).into_iter().map(|r| [vec![p(S::Plain, "    ")], r].concat()));
        rows
    };
    let room = h.saturating_sub(page.len() + 6);
    let mut each: Vec<Vec<Row>> = all.iter().map(|x| of(x, 1)).collect();
    // More of all of them, step by step and from the first on, as long as there is room.
    let mut used: usize = each.iter().map(|r| r.len() + 1).sum();
    for most in [2, 3, 4, 6] {
        for (x, rows) in all.iter().zip(&mut each) {
            let more = of(x, most);
            if used + more.len() <= room + rows.len() {
                used = used + more.len() - rows.len();
                *rows = more;
            }
        }
    }
    for (x, rows) in all.iter().zip(each) {
        gap(&mut page);
        link(&mut page, rows, Target::Talk(x.who.clone()));
    }
    page
}

/// All that this thread ever sent.
fn steps_of(a: &Agent) -> impl Iterator<Item = &Sent> {
    a.entries.iter().filter_map(|(_, e)| if let Entry::Tool { sent, .. } = e { Some(sent) } else { None }).flatten()
}

/// Without who provides it, who pays and how hard it thinks.
fn model_name(route: &str) -> &str {
    route.split([',', '·']).next().unwrap_or("").trim()
}

/// What came of those that a step sent, one row for each.
fn sent_rows(sent: &[Sent], yarn: u8, w: usize) -> Vec<Row> {
    let name_w = sent.iter().map(|s| width(&s.name)).max().unwrap_or(0).min(20);
    let mut out = Vec::new();
    for s in sent.iter().filter(|s| !s.state.is_empty()) {
        let state = State::of(&s.state);
        let good = state == State::Finished;
        let style = if good { S::Yarn(yarn) } else { state_style(&state) };
        let name = [p(style, format!("{} ", state.mark())), p(S::Plain, pad(&s.name, name_w)), p(S::Plain, "  ")];
        let mut words = Vec::new();
        if !good {
            words.push(s.why.as_ref().map_or(s.state.clone(), |why| format!("{}: {}", s.state, one_line(why))));
        }
        if s.requests > 0 {
            words.extend([s.model.clone(), plural(s.requests as usize, "request"), s.cost.clone()]);
        }
        let col = name_w + 4;
        if good && s.requests > 0 && width(&words.join(" · ")) > w.saturating_sub(col) {
            words.remove(0);
        }
        for (i, r) in wrap_row(&vec![p(S::Dim, words.join(" · "))], w.saturating_sub(col)).into_iter().enumerate() {
            let lead = if i == 0 { name.to_vec() } else { vec![p(S::Plain, " ".repeat(col))] };
            out.push([lead, r].concat());
        }
    }
    out
}

/// Those that are at work for it now, one row for each, or how many if there is no room.
fn at_work(m: &Model, a: &Agent, w: usize, most: usize) -> Vec<Row> {
    let sent = a.waits_for();
    let all = m.helpers(&a.who);
    let mut rows: Vec<(&str, Option<&Agent>)> =
        sent.iter().map(|s| (s.name.as_str(), all.iter().find(|x| x.short() == s.name).copied())).collect();
    let others = all.iter().filter(|x| (x.busy() || x.ask.is_some()) && !sent.iter().any(|s| s.name == x.short()));
    rows.extend(others.map(|x| (x.short(), Some(*x))));
    if rows.is_empty() {
        return Vec::new();
    }
    if rows.len() > most {
        let known: Vec<&Agent> = rows.iter().filter_map(|r| r.1).collect();
        let row = [vec![p(S::Plain, format!("  {}  ", plural(rows.len(), "helper")))], tally(&known)].concat();
        return vec![row];
    }
    let name_w = rows.iter().map(|r| width(r.0)).max().unwrap_or(0).min(20);
    let mut out = Vec::new();
    for (name, x) in rows {
        let name = p(S::Plain, format!(" {}  ", pad(name, name_w)));
        let Some(x) = x else {
            out.push(vec![p(S::Plain, "  "), p(S::Dim, "·"), name, p(S::Dim, "beginning")]);
            continue;
        };
        let model = Some(model_name(&x.route)).filter(|m| !m.is_empty()).map_or(String::new(), |m| format!("{m} · "));
        let right = vec![p(S::Dim, format!("{model}{}", cost(&x.spend)))];
        let (style, what) = match &x.ask {
            Some(q) => (S::Need, format!("needs you: {}", one_line(&q.title))),
            None if x.busy() => (S::Plain, one_line(&x.doing_now())),
            None => (state_style(&x.state), x.state.word().into()),
        };
        let left = vec![p(S::Plain, "  "), mark(x), name];
        let used = row_width(&left);
        let right = if w < used + row_width(&right) + 26 { Row::new() } else { right };
        let room = w.saturating_sub(used + row_width(&right) + 2);
        out.extend(spread([left, vec![p(style, cut(&what, room))]].concat(), right, w));
    }
    out
}

/// A question that has to be read before it is decided, whole and from its beginning.
pub fn question(a: &Agent, w: usize) -> Page {
    let mut page = Page::new();
    put(&mut page, vec![vec![mark(a), p(S::YarnBold(a.yarn), format!(" {}", a.name)), p(S::Need, "  needs you")]]);
    gap(&mut page);
    match &a.ask {
        Some(q) => put(&mut page, ask_rows(q, measure(w))),
        None => put(&mut page, vec![vec![p(S::Dim, "This question is closed.")]]),
    }
    page
}

// ---- readers ----

pub fn all(m: &Model, a: &Agent, w: usize) -> Page {
    let mut page = Page::new();
    // From the beginning, so with the model it began with. Later changes stand where they happened.
    put(&mut page, head(m, a, &a.first_route, w));
    put(&mut page, rows_between(a, 0, a.entries.len(), w));
    page
}

/// Whose conversation this is and what it may do. Printed above it.
pub fn head(m: &Model, a: &Agent, route: &str, w: usize) -> Vec<Row> {
    let w = measure(w);
    let began = clock(a.began, m.now);
    let line = "─".repeat(w.saturating_sub(width(&a.name) + width(&began) + 5));
    let mut out = vec![vec![
        p(S::Yarn(a.yarn), "── "),
        p(S::YarnBold(a.yarn), a.name.clone()),
        p(S::Yarn(a.yarn), format!(" {line} ")),
        p(S::Dim, began),
    ]];
    out.extend(prose(&format!("{} · {route}", a.reach), S::Dim, 3, w));
    out
}

pub fn detail_page(a: &Agent, idx: usize, w: usize) -> Page {
    let mut page = Page::new();
    if let Entry::Tool { id, verb, arg, end, out, cut, ms, used, .. } = &a.entries[idx].1 {
        let end = end.as_ref().map(|(e, ok)| (e.as_str(), *ok));
        let back = is_change(verb) && taken_back(a, id);
        put(&mut page, vec![vec![p(S::Dim, format!("{verb} "))]]);
        put(&mut page, prose(arg, S::Bold, 2, w));
        if let Some((e, ok)) = end {
            put(
                &mut page,
                vec![vec![p(
                    if ok { S::Dim } else { S::Bad },
                    match e {
                        crate::event::UNKNOWN_END => format!("  {e}"),
                        _ if is_change(verb) => format!("  {e}{}", if back { " · undone since" } else { "" }),
                        _ => {
                            let used = used.map_or(String::new(), |u| {
                                let peak = u.peak.map_or("unknown".into(), bytes);
                                format!(" · processor {} · memory {peak}", dur(u.cpu))
                            });
                            format!("  {e} · {}{used}", dur(*ms))
                        }
                    },
                )]],
            );
        }
        gap(&mut page);
        if is_change(verb) && out.iter().any(|l| l.starts_with("@@")) {
            hunks(&mut page, a, out.iter().map(String::as_str), (verb != "deleted").then_some(arg.as_str()), false, w);
            return page;
        }
        // Only a line that this command is known to have shown, or a file it listed. Whatever else looks
        // like a place may be a count, half a name, or a name in another folder.
        let lists = verb == "ran" && crate::cited::lists(arg);
        for (n, l) in out.iter().enumerate() {
            let row = vec![p(diff_style(verb, l), crate::text::clean(l))];
            // Where the row itself comes from, and not what is named in its text.
            let own = |r: &Ref| {
                let mut at = l.splitn(3, ':');
                let path = at.next().map(crate::cited::plain);
                path.as_ref() == Some(&r.path)
                    && at.next().and_then(crate::cited::number) == Some(r.line)
                    && r.line == r.end
            };
            let place = |r: &Ref| {
                let near = [n.checked_sub(1), Some(n + 1)].into_iter().flatten().filter_map(|i| out.get(i));
                let sure = match r.file {
                    true => {
                        lists && crate::cited::plain(l) == r.path && !near.into_iter().any(|l| crate::cited::is_cut(l))
                    }
                    false => own(r) && a.evidence().shown_by(idx, &r.path, r.line),
                };
                let to = Target::Code(r.path.clone(), r.line, r.end, (!r.file).then_some(idx));
                sure.then(|| Target::Link(n, Box::new(to)))
            };
            for mut line in alive(row, a, w - 2, place) {
                line.row.insert(0, p(S::Plain, "  "));
                line.links.iter_mut().for_each(|x| x.0 += 1);
                page.push(line);
            }
        }
        if *cut > 0 {
            gap(&mut page);
            put(
                &mut page,
                prose(
                    &format!(
                        "This is what the model saw. {} more were left out for it and are kept in the journal.",
                        bytes(*cut)
                    ),
                    S::Dim,
                    2,
                    measure(w),
                ),
            );
        }
    }
    page
}

/// Whether the last turn names something that can be opened.
pub fn leads(a: &Agent) -> bool {
    let from = a.turns().last().copied().unwrap_or(0);
    let names = |t: &str| !crate::code::refs_in(t, |p| a.evidence().knows(p)).is_empty();
    (from..a.entries.len()).any(|i| match &a.entries[i].1 {
        Entry::Tool { arg, .. } => names(arg) || detail_no(a, i).is_some(),
        Entry::Prose(t) | Entry::You { text: t, .. } => names(t) || !pages_in(t, a, None).is_empty(),
        _ => false,
    })
}

/// What `copy` takes, exactly as it was written, and what to call it.
pub fn copied(a: &Agent, what: &str) -> Result<(String, String), String> {
    if let Ok(n) = what.parse::<usize>() {
        return match detail(a, n).map(|i| &a.entries[i].1) {
            Some(Entry::Tool { arg, out, .. }) => {
                Ok((if out.is_empty() { arg.clone() } else { out.join("\n") }, format!("the output of number {n}")))
            }
            _ => Err("There is no output with that number here.".into()),
        };
    }
    let t = a.last_prose().ok_or("There is no answer to copy here.")?;
    match what {
        "" => Ok((
            t.to_string(),
            "the last answer as it was written · /copy code takes only its code · /copy 2 an output".into(),
        )),
        "code" => match code_of(t) {
            c if c.is_empty() => Err("The last answer has no code block.".into()),
            c => Ok((c, "the code in the last answer".into())),
        },
        _ => Err("/copy, /copy code or /copy and a number".into()),
    }
}

/// The fenced parts of a text, without the fences.
fn code_of(text: &str) -> String {
    let mut code = false;
    let mut out = Vec::new();
    for l in text.lines() {
        if l.trim_start().starts_with("```") {
            code = !code;
        } else if code {
            out.push(l);
        }
    }
    out.join("\n")
}

/// The model that answers and what the thread has cost, always in sight, and how full its context is
/// where no seam shows that. `rows`: how many there is room for.
pub fn standing(m: &Model, a: &Agent, w: usize, rows: usize, seam: bool) -> Vec<Row> {
    // Where there is little room: the model, and the effort with its pin.
    let short = |(i, part): &(usize, &str)| *i == 0 || part.starts_with("effort ");
    let some: Vec<&str> = a.route.split(" · ").enumerate().filter(|p| rows > 2 || short(p)).map(|p| p.1).collect();
    let used = a.effort_used.as_ref().map_or(String::new(), |e| format!(" · provider reports effort {e}"));
    let s = m.total(&a.who);
    // Who pays stands before it.
    let cost = match (s.plan, s.settled_n + s.unknown + s.searches) {
        (1.., 0) => plural(s.plan as usize, "request"),
        _ => cost(&s),
    };
    let context = a.context.filter(|_| !seam).map(|(c, limit)| format!("context {} · ", c.brief(limit)));
    let cost = context.unwrap_or_default() + &cost;
    let who = p(S::Dim, format!("{}{}", one_line(&some.join(" · ")), one_line(&used)));
    let mut out = if width(&who.1) + width(&cost) + 3 <= w {
        spread(vec![who], vec![p(S::Dim, cost)], w)
    } else {
        wrap_row(&vec![who, p(S::Dim, format!(" · {cost}"))], w)
    };
    if let Some((c, limit, why)) = a.context.and_then(|(c, limit)| Some((c, limit, c.warning(limit)?))) {
        // Rather this than all of the names.
        let what = match seam {
            true => format!("! {why}. /shorten makes room."),
            false if why == crate::context::OVER => {
                format!("! context {}. {why}. /shorten makes room.", c.brief(limit))
            }
            false => format!("! context {}: when it is full, requests fail. /shorten makes room.", c.brief(limit)),
        };
        // It must not push the model and the cost out of a small window, nor be cut before the way out.
        let what = match why == crate::context::OVER {
            _ if rows > 2 || width(&what) <= w => what,
            true => "! Too full to ask. /shorten makes room.".into(),
            false => "! Nearly full. /shorten makes room.".into(),
        };
        out.splice(0..0, wrap_row(&vec![p(S::Need, what)], w));
    }
    out.truncate(rows);
    out
}

/// Between what was said and what he types: a thread, wound as far as the context is full. Without
/// colour the used part is the heavier one.
pub fn seam(a: Option<&Agent>, left: &str, w: usize) -> Row {
    let (context, yarn) = (a.and_then(|a| a.context), a.map_or(0, |a| a.yarn));
    let mut right = context.map_or(String::new(), |(c, limit)| format!("context {}", c.brief(limit)));
    let head = if left.is_empty() { String::new() } else { format!("{left} ") };
    // What it holds, and how much of that the provider had ready. Neither is a cost.
    let cache = a.and_then(|a| a.cache).filter(|_| !right.is_empty()).map(|p| format!(" · cache {p}%"));
    let cache = cache.filter(|c| width(&head) + width(&right) + width(c) + 16 <= w).unwrap_or_default();
    if width(&head) + width(&right) + 8 > w {
        right = right.replace("context ", "");
    }
    right += &cache;
    let room = w.saturating_sub(width(&head) + if right.is_empty() { 0 } else { width(&right) + 1 });
    let part = context.and_then(|(c, limit)| c.part(limit)).unwrap_or(0.0).clamp(0.0, 1.0);
    let full = context.is_some_and(|(c, limit)| c.is_nearly_full(limit));
    // Something is something, however little.
    let wound = if part > 0.0 { ((room as f64 * part).round() as usize).clamp(1, room.max(1)) } else { 0 };
    let mut row = vec![
        p(S::Dim, head),
        p(if full { S::Need } else { S::Yarn(yarn) }, "━".repeat(wound)),
        p(S::Dim, "─".repeat(room - wound.min(room))),
    ];
    if !right.is_empty() {
        row.push(p(if full { S::Need } else { S::Dim }, format!(" {right}")));
    }
    row
}

/// A row whose second piece opens a file, unless there is none any more.
fn opens_file(page: &mut Page, a: &Agent, row: Row, file: Option<&str>, line: usize) {
    let mut row = Line { row, ..Line::default() };
    if let Some(path) = file {
        let to = Target::Code(path.into(), line, line, None);
        row.links.push((1, Target::Link(page.len(), Box::new(to))));
        row.row[1].0 = S::Link(a.yarn);
    }
    page.push(row);
}

/// Where a line of a patch is now, if that is certain: still in its place, or the only one like it.
fn is_at(file: &[String], n: usize, text: &str) -> Option<usize> {
    if file.get(n.checked_sub(1)?).is_some_and(|l| l == text) {
        return Some(n);
    }
    let mut same = file.iter().enumerate().filter(|(_, l)| *l == text);
    match (same.next(), same.next()) {
        (Some((i, _)), None) => Some(i + 1),
        _ => None,
    }
}

/// The lines of a patch behind its names, numbered as they were after the change. In each part of it
/// the number where the change begins opens the file there, wherever that line is by now. The first
/// of them is returned; under the name of the file (`named`) it is no link, as the name leads there.
fn hunks<'a>(
    page: &mut Page,
    a: &Agent,
    lines: impl Iterator<Item = &'a str>,
    file: Option<&str>,
    named: bool,
    w: usize,
) -> Option<usize> {
    const NO: usize = 5;
    // The number of the next line, and whether the way to the file is still to be shown.
    let (mut n, mut first, mut to_come) = (0, true, false);
    let there = file.and_then(crate::code::read);
    let mut top = None;
    for l in lines {
        // `@@ -12,7 +12,8 @@`
        if let Some(from) =
            l.strip_prefix("@@ -").and_then(|l| l.split('+').nth(1)?.split([',', ' ']).next()?.parse().ok())
        {
            if !std::mem::take(&mut first) {
                put(page, vec![vec![p(S::Dim, format!("{:>NO$}", "⋮"))]]);
            }
            (n, to_come) = (from, false);
            continue;
        }
        let (style, text) = (diff_style("edited", l), crate::text::clean(l));
        to_come |= l.starts_with(['+', '-']);
        let is_now = n > 0 && l.starts_with(['+', ' ']);
        let no = if is_now { n.to_string() } else { String::new() };
        let mut rows = wrap_row(&vec![p(style, text.clone())], w.saturating_sub(NO + 1)).into_iter();
        let pad = " ".repeat(NO.saturating_sub(no.len()));
        let row = [vec![p(S::Plain, pad), p(S::Dim, no), p(S::Plain, " ")], rows.next().unwrap_or_default()].concat();
        let begins = is_now && std::mem::take(&mut to_come);
        let line = there.as_ref().filter(|_| begins).and_then(|f| is_at(f, n, text.get(1..)?));
        let more = line.is_some() && (top.is_some() || !named);
        top = top.or(line);
        opens_file(page, a, row, file.filter(|_| more), line.unwrap_or(1));
        put(page, rows.map(|r| [vec![p(S::Plain, " ".repeat(NO + 1))], r].concat()).collect());
        n += usize::from(is_now);
    }
    top
}

/// What `skein diff` says, and then prints. `undone`: since it said so.
pub fn diff(a: &Agent, text: &str, undone: bool, w: usize) -> Page {
    /// A file of a patch: its name, what became of it, and its lines.
    type File<'a> = (String, &'static str, Vec<&'a str>);
    let (mut about, mut files): (Vec<&str>, Vec<File>) = Default::default();
    // How many lines of the old and of the new file are still to come. Only then a name can begin.
    let (mut old, mut new) = (0, 0);
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        if (old, new) == (0, 0) {
            if let Some(to) = lines.next_if(|n| l.starts_with("--- ") && n.starts_with("+++ ")) {
                let name = |side: &str| crate::text::clean(side.get(6..).unwrap_or(""));
                files.push(match (l, to) {
                    ("--- /dev/null", _) => (name(to), "created", Vec::new()),
                    (_, "+++ /dev/null") => (name(l), "deleted", Vec::new()),
                    _ => (name(to), "edited", Vec::new()),
                });
                continue;
            }
        }
        if let Some(at) = l.strip_prefix("@@ -") {
            let many = |side: Option<&str>| {
                let side = side.and_then(|s| s.split(' ').next()).unwrap_or("");
                side.split_once(',').map_or(1, |n| n.1.parse::<usize>().unwrap_or(0))
            };
            (old, new) = (many(Some(at)), many(at.split_once('+').map(|x| x.1)));
        } else {
            old = old.saturating_sub(usize::from(l.starts_with(['-', ' '])));
            new = new.saturating_sub(usize::from(l.starts_with(['+', ' '])));
        }
        match files.last_mut() {
            Some(f) => f.2.push(l),
            None if !l.trim().is_empty() => about.push(l.trim()),
            None => {}
        }
    }
    let count = |lines: &[&str], sign: char| lines.iter().filter(|l| l.starts_with(sign)).count() as u64;
    let sum = |sign| files.iter().map(|f| count(&f.2, sign)).sum();
    let mut page = Page::new();
    let mut title = format!("  {}", plural(files.len(), "file"));
    let all = counts(sum('+'), sum('-'));
    if !all.is_empty() {
        title += &format!(" · {all}");
    }
    put(&mut page, vec![vec![p(S::Bold, "Last change"), p(S::Dim, title)]]);
    if undone {
        // Of what it said, only what it was for still holds.
        about.retain(|l| l.starts_with("for "));
        about.push("undone since");
    }
    for l in about {
        // Whether it still stands is what he comes for.
        let style = if l.starts_with("for ") { S::Dim } else { S::Plain };
        put(&mut page, prose(l, style, 0, measure(w)));
    }
    for (name, how, lines) in &files {
        gap(&mut page);
        let there = (*how != "deleted").then_some(name.as_str());
        let row = vec![
            p(S::Plain, format!("{how} ")),
            p(S::Bold, name.as_str()),
            p(S::Dim, format!("  {}", counts(count(lines, '+'), count(lines, '-')))),
        ];
        let head = page.len();
        page.push(Line::default());
        let top = hunks(&mut page, a, lines.iter().copied(), there, true, w);
        let below = page.split_off(head + 1);
        page.pop();
        opens_file(&mut page, a, row, there, top.unwrap_or(1));
        page.extend(below);
    }
    page
}

/// What `skein cost` prints, as it stands there.
pub fn costs(text: &str, w: usize) -> Page {
    let mut page = Page::new();
    let table = text.lines().take_while(|l| !l.is_empty());
    let narrow = table.clone().any(|l| width(l) > w);
    let mut day = "";
    // Cells stand two blanks apart. Where they do not fit side by side, each row becomes two.
    for l in table.filter(|_| narrow).skip(1) {
        let cells: Vec<&str> = l.split("  ").map(str::trim).filter(|c| !c.is_empty()).collect();
        let [head @ .., settled, unknown, plan] = &cells[..] else { continue };
        let counts = [(unknown, "unknown"), (plan, "on your plan")];
        let more = counts.iter().filter(|c| *c.0 != "-").map(|c| format!("{} {}", c.0, c.1));
        let settled = if *settled == "-" { "" } else { settled };
        let (name, through) = match head {
            [on, model, through] => {
                if *on != day {
                    put(&mut page, vec![vec![p(S::Bold, crate::text::clean(on))]]);
                    day = on;
                }
                (format!("  {model}"), Some(through.to_string()))
            }
            _ => (head.join(" "), None),
        };
        let style = if through.is_some() { S::Plain } else { S::Bold };
        put(&mut page, spread(vec![p(style, crate::text::clean(&name))], vec![p(style, settled.to_string())], w));
        let more = through.into_iter().chain(more).collect::<Vec<_>>().join(" · ");
        put(&mut page, prose(&crate::text::clean(&more), S::Dim, 4, w));
    }
    let rest = if narrow { text.lines().position(str::is_empty).unwrap_or(usize::MAX) } else { 0 };
    for (i, l) in text.lines().enumerate().skip(rest) {
        let style = if i == 0 || l.starts_with("total") { S::Bold } else { S::Plain };
        put(&mut page, wrap_row(&vec![p(style, crate::text::clean(l))], w));
    }
    gap(&mut page);
    let what = "THROUGH is who was asked. SETTLED is what providers reported. UNKNOWN counts requests whose cost nobody reported. PLAN counts requests on your plan. /cost and a name shows one thread.";
    let brief = "The sums are what providers reported. Unknown are requests whose cost nobody reported. /cost and a name shows one thread.";
    let what = if narrow { brief } else { what };
    put(&mut page, prose(what, S::Dim, 0, measure(w)));
    page
}

/// What a role can do comes first, then what the model is told in it.
pub fn role(name: &str, (facts, told): &(Vec<(String, String)>, String), w: usize) -> Page {
    let w = measure(w);
    let mut page = Page::new();
    put(&mut page, vec![vec![p(S::Bold, format!("The role {name}"))]]);
    gap(&mut page);
    let mut before = "";
    for (what, is) in facts {
        put(&mut page, labelled(if what == before { "" } else { what }, &clean(is), S::Plain, w));
        before = what;
    }
    gap(&mut page);
    let head = if told.is_empty() { "The model is told nothing before your words." } else { "The model is told" };
    put(&mut page, vec![vec![p(S::Dim, format!("  {head}"))], Row::new()]);
    put(&mut page, prose(&clean(told), S::Plain, 2, w));
    page
}

pub fn cost_page(m: &Model, a: &Agent, w: usize) -> Page {
    let w = measure(w);
    let s = m.total(&a.who);
    let mut page = Page::new();
    put(&mut page, vec![vec![p(S::Bold, format!("What {} has used", a.name))]]);
    gap(&mut page);
    let exact = |n: u64| {
        format!(
            "${}.{}",
            n / 1_000_000_000_000,
            if n.is_multiple_of(1000) {
                format!("{:09}", n / 1000 % 1_000_000_000)
            } else {
                format!("{:012}", n % 1_000_000_000_000)
            }
        )
    };
    let mut say = |label: &str, text: String| put(&mut page, labelled(label, &text, S::Plain, w));
    say(
        "Settled",
        if s.settled_n > 0 {
            format!("{} for {}, as the provider reported", exact(s.settled), plural(s.settled_n as usize, "request"))
        } else {
            "nothing".into()
        },
    );
    if s.open > 0 {
        let paid = if s.owed > 0 { ". What they cost is known when they are answered" } else { "" };
        say("Under way", format!("{}{paid}", plural(s.open as usize, "request")));
    }
    say(
        "Unknown",
        if s.unknown > 0 {
            format!("{}. No price was reported, so the real total is higher than what is settled by an amount nobody here knows", plural(s.unknown as usize, "request"))
        } else {
            "none".into()
        },
    );
    if s.searches > 0 {
        say(
            "Searches",
            format!(
                "{}. The service reports no price; by your settings they come to about {}, which is in no other figure but the estimate",
                searches(s.searches),
                money(s.searched)
            ),
        );
    }
    // Where all is settled, that is the sum, and there is nothing to estimate.
    if s.unknown + s.searches > 0 {
        say("Estimate", match s.estimate() {
            Some(e) => format!("~{}: settled, plus the largest settled cost for each unknown one and what searches come to by your settings. Skein compares this with the stop line; it bounds nothing", money(e)),
            None => "not possible: no cost has been settled yet".into(),
        });
    }
    if s.plan > 0 {
        say(
            "On your plan",
            format!("{}, not metered. How much of the plan that used is unknown", plural(s.plan as usize, "request")),
        );
    }
    let (mut theirs, sent) = (Spend::default(), m.helpers(&a.who));
    sent.iter().for_each(|x| theirs.add(&x.spend));
    if !sent.is_empty() {
        say("Of that, helpers", format!("{}. /helpers shows each", cost(&theirs)));
    }
    let some = |c: crate::model::Count| match (c.reported, c.missing) {
        (0, 1..) => "an unknown number".to_string(),
        (_, 0) => count(c.sum),
        _ => format!("at least {}", count(c.sum)),
    };
    say("Text", format!("{} tokens in · {} out", some(s.tin), some(s.tout)));
    if s.cached.reported > 0 {
        let whole = s.tin.missing + s.cached.missing == 0 && s.tin.sum > 0;
        let part = if whole { format!(", {}% of what went in", s.cached.sum * 100 / s.tin.sum) } else { String::new() };
        let written =
            if s.written.reported > 0 { format!(" · {} written to it", some(s.written)) } else { String::new() };
        let rest = s.tin.sum.checked_sub(s.cached.sum + s.written.sum).filter(|_| whole && s.written.missing == 0);
        let rest = rest.map_or(String::new(), |n| format!(" · {} neither", count(n)));
        say("Cache", format!("{} tokens read from it{part}{written}{rest}, as the provider counted", some(s.cached)));
    }
    if let Some((c, limit)) = a.context {
        // Here what was counted and what is estimated stand apart.
        say("Context", c.words(limit).trim_start_matches("context ").into());
    }
    if let Some(all) = commands(m, a) {
        say("Commands", all);
    }
    say("Energy", "not measured".into());
    page
}

/// What the commands of a thread and its helpers used together. What was refused is none.
fn commands(m: &Model, a: &Agent) -> Option<String> {
    let (mut n, mut unknown, mut cpu, mut peak) = (0, 0, 0, None);
    for (_, e) in m.helpers(&a.who).into_iter().chain([a]).flat_map(|a| &a.entries) {
        let Entry::Tool { verb, end: Some((end, _)), ms, used, .. } = e else { continue };
        if verb != "ran" || used.is_none() && *ms == 0 && end != crate::event::UNKNOWN_END {
            continue;
        }
        n += 1;
        match used {
            Some(u) => (cpu, peak) = (cpu + u.cpu, peak.max(u.peak)),
            None => unknown += 1,
        }
    }
    let time = match (n - unknown, unknown) {
        (0, 0) => return None,
        (0, _) => "how much processor time is not known".to_string(),
        (_, 0) => format!("{} of processor time", dur(cpu)),
        _ => format!("at least {} of processor time, as it is not known for {unknown}", dur(cpu)),
    };
    let peak = peak.map_or(String::new(), |b| format!(" · one process held {}", bytes(b)));
    Some(format!("{n} · {time}{peak}"))
}

/// Rows beside others that begin in column `at`.
pub fn columns(left: Vec<Row>, right: Vec<Row>, at: usize) -> Vec<Row> {
    let n = left.len().max(right.len());
    let (mut left, mut right) = (left.into_iter(), right.into_iter());
    let row = |_| {
        let mut row = left.next().unwrap_or_default();
        if let Some(more) = right.next().filter(|r| !r.is_empty()) {
            row.push(p(S::Plain, " ".repeat(at.saturating_sub(row_width(&row)))));
            row.extend(more);
        }
        row
    };
    (0..n).map(row).collect()
}

/// `steers`: whether work can be hurried, has helpers and can ask back.
/// `here`: the keys and commands that matter where he came from. They stand first.
pub fn help(verbs: &[&crate::Verb], here: &[&str], steers: bool, w: usize) -> Page {
    // Side by side, where both can be read: the keys, and the commands.
    let two = w >= WIDE;
    let w = if two { (breadth(w) - 4) / 2 } else { measure(w) };
    let mut page = Page::new();
    let first = "Typing is always talking. The line under it says what Enter will do.";
    let mut rows = wrap_row(&vec![p(S::Bold, first)], w);
    rows.push(Row::new());
    let (mut near, mut rest) = (Vec::new(), Vec::new());
    // What is said of a key, and what is left of it where work under way cannot be steered.
    for (k, t, without) in [
        ("Enter", "whatever the line below says. Twice while it works: stop the step and read this now", "whatever the line below says"),
        ("Tab", "send, but only once the work is done. Completes a /command, a path, or a file's name after @. In a file, marks lines, and again unmarks them", "="),
        ("│ ┊", "beside a line of source: it came up in this thread. Broken: only its number did, and nothing shows that it is the same line", "="),
        ("← →", "out and in. → steps into the last answer, to choose what it names: files, outputs, helpers. While helpers work, to them. From a line of source, to where it came up. ← goes back, and in the end to the list", "out and in. → steps into the last answer, to choose what it names: files, outputs, helpers. While helpers work, to them. From a line of source, to where it came up. ← goes back, and in the end to the list"),
        ("↑ ↓", "choose, or scroll; in a thread, what you typed before", "="),
        ("Ctrl-F", "find anything while you type: what was said, helpers, files, lines of the open file", "find anything while you type: what was said, helpers, files, lines of the open file"),
        ("Ctrl-T", "the turns of a long thread, in your own words", "="),
        ("Ctrl-L", "", "look again: the list is as it was when you came. The open thread follows by itself"),
        ("Ctrl-N", "what needs you, or what ended after you left it", "what ended after you left it"),
        ("/goose", "sends Gossamer away, or calls her back", "="),
        ("Ctrl-O", "the whole output of the last command", "="),
        ("Ctrl-C", "clears the line. On an empty line it offers to stop the work, and Enter or Ctrl-C again confirms", "="),
        ("Ctrl-D", "leave. Work goes on", "="),
        ("Ctrl-J", "a new line in your text", "="),
        ("Ctrl-G", "your own editor, $VISUAL or $EDITOR: for what you are writing, for the file that is open, at its line, or for a role you choose in /role", "="),
        ("Alt-← →", "by whole words. Ctrl-W, Ctrl-U and Ctrl-K cut, and Ctrl-Y puts back what was cut, as in a shell", "="),
        ("Space", "a page down, where there is something to read", "="),
    ] {
        let t = if steers || without == "=" { t } else { without };
        if !t.is_empty() {
            if here.contains(&k) { &mut near } else { &mut rest }.extend(labelled(k, t, S::Plain, w));
        }
    }
    let mut commands = Vec::new();
    for v in verbs {
        if here.contains(&v.name) { &mut near } else { &mut commands }.extend(labelled(
            &format!("/{} {}", v.name, v.args),
            v.does,
            S::Plain,
            w,
        ));
    }
    if !near.is_empty() {
        rows.push(vec![p(S::Bold, "Here")]);
        rows.append(&mut near);
        rows.push(Row::new());
        rows.push(vec![p(S::Bold, "Everything else")]);
    }
    if two {
        rows.extend(columns(rest, commands, w + 4));
    } else {
        rows.append(&mut rest);
        rows.push(Row::new());
        rows.append(&mut commands);
    }
    rows.push(Row::new());
    rows.push(vec![p(S::Dim, "What Skein does with threads, the shell can do by the same names. See skein(1).")]);
    rows.push(Row::new());
    rows.push(vec![p(S::Bold, "Marks")]);
    let marks: Vec<String> = [
        State::Working,
        State::Finished,
        State::NeedsYou,
        State::Failed,
        State::Damaged,
        State::Unknown,
        State::Silent,
        State::Stopped,
    ]
    .iter()
    .map(|s| format!("{} {}", s.mark(), s.word()))
    .collect();
    rows.extend(prose(&marks.join("   "), S::Plain, 2, w));
    put(&mut page, rows);
    page
}

// ---- a conversation, closer ----

/// A reference, and what can be said about it now.
#[derive(Clone, Debug)]
pub struct Cite {
    pub line: usize,
    pub end: usize,
    pub stands: Stands,
    /// Those of its lines that had been shown when it was written, by their numbers then. `stands`
    /// speaks of these and of no others.
    pub seen: Vec<usize>,
    /// How many had not, and of how many that cannot be told. Only a model's own claims are held
    /// to that.
    pub unseen: usize,
    pub vague: usize,
    /// When the lines were last shown.
    pub when: Option<Ms>,
}

/// The entry before which something must have been shown to count.
fn until(a: &Agent, by: usize) -> usize {
    match a.entries.get(by) {
        // The owner points at lines, and they are read after that.
        Some((_, Entry::You { .. })) => a.turns().into_iter().find(|&t| t > by).unwrap_or(a.entries.len()),
        Some((_, Entry::Tool { .. })) => by + 1,
        _ => by,
    }
}

pub fn cite(a: &Agent, path: &str, line: usize, end: usize, by: usize) -> Cite {
    let line = line.min(crate::cited::MOST_LINES);
    let end = end.clamp(line, crate::cited::MOST_LINES);
    let (around, last) = a.evidence().before(path, line, end, until(a, by));
    let seen: Vec<usize> = around.range(line..=end).map(|x| *x.0).collect();
    let stands = match crate::code::read(path) {
        _ if seen.is_empty() => Stands::Unseen,
        Some(now) => match follow(&around, line, end, &now) {
            // Read once more after that, and nobody can tell what stood there then.
            Stands::Changed if last.is_some_and(|l| a.evidence().reread(path, (line, end), l, until(a, by))) => {
                Stands::Unsure
            }
            stands => stands,
        },
        None if crate::code::missing(path) => Stands::Absent,
        None => Stands::Closed,
    };
    let claim = matches!(a.entries.get(by), Some((_, Entry::Prose(_))));
    let missing = if claim || seen.is_empty() { (end + 1).saturating_sub(line).saturating_sub(seen.len()) } else { 0 };
    let vague = a.evidence().vague(path, (line, end), &seen, missing, until(a, by));
    let when = last.filter(|_| a.timed).map(|i| a.entries[i].0);
    Cite { line, end, stands, seen, unseen: missing - vague, vague, when }
}

impl Cite {
    /// Where the lines that were shown stand now, first and last.
    pub fn now(&self) -> Option<(usize, usize)> {
        let Stands::Here(by) = self.stands else { return None };
        Some((self.seen.first()?.checked_add_signed(by)?, self.seen.last()?.checked_add_signed(by)?))
    }

    fn whole(&self) -> bool {
        self.seen.len() == (self.end + 1).saturating_sub(self.line)
    }

    /// Whether it meant the line that stands at `no` now. Nothing, if it did not.
    fn means(&self, no: usize) -> Option<bool> {
        let then = match self.stands {
            Stands::Here(by) => no.checked_add_signed(-by)?,
            Stands::Unsure | Stands::Unseen => no,
            Stands::Changed | Stands::Absent | Stands::Closed => return None,
        };
        (self.line..=self.end)
            .contains(&then)
            .then(|| matches!(self.stands, Stands::Here(_)) && self.seen.binary_search(&then).is_ok())
    }
}

fn at_lines(line: usize, end: usize) -> String {
    if end > line {
        format!("lines {line}-{end}")
    } else {
        format!("line {line}")
    }
}

/// What to say about a reference. Nothing, if it stands where it was and was shown in full.
pub fn cite_words(c: &Cite, now: Ms) -> Vec<String> {
    let (it, was) =
        (at_lines(c.line, c.end), c.when.map_or("when the model read it".into(), |t| format!("at {}", clock(t, now))));
    let mut out = Vec::new();
    match c.stands {
        Stands::Here(0) => {}
        Stands::Here(_) => {
            let (from, to) = c.now().unwrap_or((c.line, c.end));
            out.push(if c.whole() { format!("This was {it} {was}. The same text is now at {}.", at_lines(from, to)) } else { format!("What was shown of {it} is now at {}.", at_lines(from, to)) });
        }
        Stands::Changed => out.push(format!("What stood at {it} {was} is not in this file any more as it was shown.")),
        Stands::Unsure => out.push(format!("Cannot tell whether this is still what {it} meant. Only the number led here.")),
        Stands::Unseen if c.vague > 0 => out.push(format!("It cannot be told from the outputs here whether they show {it}, so nothing confirms it. Only the number led here.")),
        Stands::Unseen => out.push(format!("No output here shows {it}, so nothing confirms it. Only the number led here.")),
        Stands::Absent => out.push("This file is not here, so there is nothing to compare.".into()),
        Stands::Closed => out.push("Skein does not open this file itself, so it cannot tell whether it has changed.".into()),
    }
    if c.stands != Stands::Unseen {
        let all = c.end - c.line + 1;
        if c.unseen > 0 {
            out.push(format!(
                "{} of these {all} lines {} never shown to the model.",
                c.unseen,
                if c.unseen == 1 { "was" } else { "were" }
            ));
        }
        if c.vague > 0 {
            out.push(format!(
                "Whether the model was shown {} of these {all} lines cannot be told from the outputs.",
                c.vague
            ));
        }
    }
    out
}

pub fn cite_rows(c: &Cite, now: Ms, w: usize) -> Vec<Row> {
    let style = if matches!(c.stands, Stands::Here(_)) && c.unseen + c.vague == 0 { S::Dim } else { S::Bold };
    cite_words(c, now).iter().flat_map(|t| prose(t, style, 2, measure(w))).collect()
}

/// What Enter does with a place that a text names.
pub fn opens(a: Option<&Agent>, path: &str, line: usize, end: usize, by: Option<usize>) -> String {
    let c = a.zip(by).map(|(a, by)| cite(a, path, line, end, by));
    match c {
        Some(Cite { stands: Stands::Changed | Stands::Absent | Stands::Closed, .. }) => {
            format!("Enter shows what the model saw of {path}:{line}")
        }
        Some(_) if crate::code::read(path).is_none() => format!("Enter says what is known of {path}:{line}"),
        Some(c) => match (c.now(), c.seen.first()) {
            (Some((to, _)), Some(&from)) if to != from => format!("Enter opens {path} at {to}, where {from} is now"),
            (Some((to, _)), _) => format!("Enter opens {path} at {to}"),
            _ => format!("Enter opens {path} at {line}"),
        },
        None if line > 1 => format!("Enter opens {path} at {line}"),
        None => format!("Enter opens {path}"),
    }
}

/// Every place in a file that this conversation names, and what is known of each.
fn named(a: &Agent, path: &str) -> Vec<(usize, Ref, Cite)> {
    let mut out = Vec::new();
    for (i, (_, e)) in a.entries.iter().enumerate() {
        let (Entry::Prose(t) | Entry::You { text: t, .. }) = e else { continue };
        // Its last part, however the rest is written.
        if !t.contains(path.rsplit('/').next().unwrap_or(path)) {
            continue;
        }
        for r in crate::code::refs(t).into_iter().filter(|r| r.path == path && !r.file) {
            let c = cite(a, path, r.line, r.end, i);
            out.push((i, r, c));
        }
    }
    out
}

/// The references of a conversation as text, all or only those that do not hold any more, and
/// whether each was found again.
pub fn refs_page(a: &Agent, now: Ms, w: usize, all: bool) -> (Page, bool) {
    refs_with(a, now, w, all, None)
}

/// The pages that answers name, as they were read. `None`: there is no such page.
pub type Pages = std::collections::HashMap<(String, String), Option<Bare>>;

fn refs_with(a: &Agent, now: Ms, w: usize, all: bool, pages: Option<&Pages>) -> (Page, bool) {
    let (mut page, mut sound, mut n) = (Page::new(), true, 0);
    let mut never: Vec<String> = Vec::new();
    for (i, (_, e)) in a.entries.iter().enumerate() {
        let Entry::Prose(t) = e else { continue };
        for r in crate::code::refs_in(t, |p| a.evidence().knows(p)).into_iter().filter(|r| is_file(a, r)) {
            let c = cite(a, &r.path, r.line, r.end, i);
            let holds = matches!(c.stands, Stands::Here(_)) && c.unseen + c.vague == 0;
            sound &= holds;
            n += 1;
            if holds && !all {
                continue;
            }
            let words = cite_words(&c, now);
            let lines = if r.end > r.line { format!("{}-{}", r.line, r.end) } else { r.line.to_string() };
            if c.stands == Stands::Unseen && !all {
                // One sentence for all of them: it is the same for each.
                never.push(format!("{}:{lines}", r.path));
                continue;
            }
            let row = vec![vec![p(S::Bold, format!("{}:{lines}", r.path))]];
            link(&mut page, row, Target::Code(r.path, r.line, r.end, Some(i)));
            put(
                &mut page,
                prose(
                    &if words.is_empty() { "The same text stands there.".into() } else { words.join(" ") },
                    if holds { S::Dim } else { S::Plain },
                    2,
                    measure(w),
                ),
            );
        }
    }
    n += pages_read(&mut page, a, w, all, pages);
    if !never.is_empty() {
        never.dedup();
        let words =
            format!("No output here is certain to show these, so there is nothing to compare: {}.", never.join(", "));
        put(&mut page, prose(&words, S::Plain, 0, measure(w)));
    }
    if n == 0 && all {
        put(
            &mut page,
            vec![vec![p(
                S::Plain,
                "No answer here names a line of a file that is here or was read, or a page of the web.",
            )]],
        );
    } else if !sound && !a.timed {
        gap(&mut page);
        put(&mut page, prose("A recorded thread does not say which folder it read. Start this where it was, or files of the same name are compared.", S::Dim, 0, measure(w)));
    }
    (page, sound)
}

/// The same with a margin, where the one that is chosen gets its mark.
pub fn refs_in_app(a: &Agent, now: Ms, w: usize, pages: Option<&Pages>) -> Page {
    let mut page = refs_with(a, now, w.saturating_sub(2), true, pages).0;
    for l in page.iter_mut().filter(|l| !l.row.is_empty()) {
        l.row.insert(0, p(S::Plain, "  "));
        l.links.iter_mut().for_each(|x| x.0 += 1);
    }
    page
}

/// The pages of the web behind a conversation: those its answers name, and those its helpers rest on.
fn pages_read(page: &mut Page, a: &Agent, w: usize, all: bool, pages: Option<&Pages>) -> usize {
    let own = reaches(a).then_some(a.who.as_str());
    let said: Vec<&String> =
        a.entries.iter().filter_map(|(_, e)| if let Entry::Prose(t) = e { Some(t) } else { None }).collect();
    let mut named: Vec<Target> = said.iter().flat_map(|t| pages_in(t, a, own)).collect();
    let (mut wrong, mut loose) = (Vec::new(), Vec::new());
    let is = |t: &Target, who: &str, file: &str| matches!(t, Target::Page(w, f, ..) if w == who && f == file);
    let mut found = Vec::new();
    for s in steps_of(a) {
        for (file, url) in &s.sources {
            let who = format!("{}/{}", a.who, s.name);
            let by = if named.iter().any(|t| is(t, &who, file)) { "" } else { ", and no answer here names it" };
            named.retain(|t| !is(t, &who, file));
            let what = if url.is_empty() { format!("{file} of {}", s.name) } else { url.clone() };
            let words = match url.is_empty() {
                true => format!("What a search showed to {}, and no page that was opened.", s.name),
                false => format!("{} read it as {file}{by}.", s.name),
            };
            found.push((what, words, Target::Page(who, file.clone(), 0, 0)));
        }
    }
    for t in named {
        if let Target::Page(_, file, line, end) = &t {
            let lines = if end > line { format!("{line}-{end}") } else { line.to_string() };
            let (what, words) = match line {
                0 => (file.clone(), "It was read."),
                _ => (format!("{file}:{lines}"), "It was read, and has that line."),
            };
            let page = pages.and_then(|p| p.get(&(a.who.clone(), file.clone())));
            match page.map(|t| t.as_ref().map(|t| t.ends.len())) {
                None => found.push((what, "Not looked up here.".into(), t)),
                Some(None) if file.starts_with('s') => wrong.push(format!("{file}: it made no such search.")),
                Some(None) => wrong.push(format!("{file}: it opened no such page.")),
                Some(Some(n)) if *end.max(line) > n => {
                    wrong.push(format!("{file}:{lines}: that page ends with line {n}."))
                }
                Some(_) => found.push((what, words.into(), t)),
            }
        }
    }
    found.dedup_by(|a, b| a.2 == b.2);
    // Where helpers were on the web, an address that none of them cites came from somewhere else.
    if steps_of(a).any(|s| !s.sources.is_empty() || !s.wrong.is_empty()) {
        for url in said.iter().flat_map(|t| addresses(t)).flatten().filter(|x| read_there(a, x).is_none()) {
            loose.push(format!("{}: no helper cites it as a page it read.", url.trim_end_matches(CLOSING)));
        }
    }
    for t in pages.iter().flat_map(|p| said.iter().map(move |t| (t, p))) {
        check_quotes(t.0, a, own, t.1, &mut found);
    }
    let mut once = std::collections::HashSet::new();
    wrong.retain(|t| once.insert(t.clone()));
    loose.retain(|t| once.insert(t.clone()));
    let n = found.len() + wrong.len() + loose.len();
    for (what, words, to) in found.into_iter().filter(|_| all) {
        link(page, wrap_row(&vec![p(S::Bold, what)], measure(w)), to);
        put(page, prose(&words, S::Dim, 2, measure(w)));
    }
    for (name, t) in steps_of(a).filter(|_| all).flat_map(|s| s.wrong.iter().map(|t| (&s.name, t))) {
        put(page, prose(&format!("{name} names {t}."), S::Bad, 0, measure(w)));
    }
    for t in wrong.iter().filter(|_| all) {
        put(page, prose(t, S::Bad, 0, measure(w)));
    }
    // That may still be a good one: his own, or one that a helper cites by its address.
    for t in loose.iter().filter(|_| all) {
        put(page, prose(t, S::Plain, 0, measure(w)));
    }
    n
}

/// Says where words like those that an answer quotes stand on a page it names in the same paragraph. Whether they are
/// the same, and that they stand nowhere, is not said: `C` and `C++` or `[T]he` and `the` are for a reader to compare.
fn check_quotes(t: &str, a: &Agent, own: Option<&str>, pages: &Pages, found: &mut [(String, String, Target)]) {
    for t in t.split("\n\n") {
        let named: Vec<_> = pages_in(t, a, own)
            .into_iter()
            .filter_map(|x| if let Target::Page(who, file, ..) = x { Some((who, file)) } else { None })
            .collect();
        for q in quotes(t) {
            let Some(((who, file), line)) = named.iter().find_map(|n| Some((n, pages.get(n)?.as_ref()?.line_of(&q)?)))
            else {
                continue;
            };
            let its =
                |x: &&mut (String, String, Target)| matches!(&x.2, Target::Page(w, f, ..) if w == who && f == file);
            if let Some(x) = found.iter_mut().find(its).filter(|x| !x.1.contains(" quoted ")) {
                x.1 += &format!(" Words like those quoted stand at line {line}.");
            }
        }
    }
}

/// The places named from `from` on that do not have the text any more that the model was shown there.
/// What only moved is found by itself, and what was never shown was no evidence.
pub fn gone(a: &Agent, from: usize) -> Vec<String> {
    let mut named = Vec::new();
    for (i, (_, e)) in a.entries.iter().enumerate().skip(from) {
        let Entry::Prose(t) = e else { continue };
        for r in crate::code::refs_in(t, |p| a.evidence().knows(p)).into_iter().filter(|r| is_file(a, r)) {
            let place = format!("{}:{}", r.path, r.line);
            let stands = cite(a, &r.path, r.line, r.end, i).stands;
            if matches!(stands, Stands::Changed | Stands::Absent) && !named.contains(&place) {
                named.push(place);
            }
        }
    }
    named
}

/// What the model was shown of some lines, for when the file does not have them any more.
pub fn saw(a: &Agent, path: &str, line: usize, end: usize, by: usize, now: Ms, w: usize) -> Page {
    let c = cite(a, path, line, end, by);
    let (seen, _): (Seen, _) = a.evidence().before(path, line, end, until(a, by));
    let mut page = Page::new();
    put(
        &mut page,
        spread(
            vec![
                p(S::Plain, "  "),
                p(S::Bold, format!("{path}:{}", if end > line { format!("{line}-{end}") } else { line.to_string() })),
            ],
            vec![p(S::Dim, "what the model was shown")],
            breadth(w),
        ),
    );
    put(&mut page, cite_rows(&c, now, w));
    if !a.timed && c.stands == Stands::Changed {
        put(
            &mut page,
            prose(
                "A recorded thread does not say which folder it read. This may be another file of that name.",
                S::Dim,
                2,
                measure(w),
            ),
        );
    }
    gap(&mut page);
    if c.seen.is_empty() {
        return page;
    }
    let digits = seen.keys().last().map_or(1, |n| n.to_string().len());
    let mut last = None;
    for (n, t) in &seen {
        if last.is_some_and(|l| n - l > 1) {
            let (from, to) = (last.unwrap_or(0) + 1, n - 1);
            let vague = a.evidence().vague(path, (from, to), &[], to + 1 - from, until(a, by)) > 0;
            put(
                &mut page,
                vec![vec![p(
                    S::Dim,
                    format!("  {} not {}shown", at_lines(from, to), if vague { "all certainly " } else { "" }),
                )]],
            );
        }
        last = Some(*n);
        let bar = if (line..=end).contains(n) { p(S::Yarn(a.yarn), "│") } else { p(S::Plain, " ") };
        for (i, r) in wrap_row(&vec![(S::Plain, t.clone())], w.saturating_sub(digits + 6)).into_iter().enumerate() {
            let num = if i == 0 { format!(" {n:>digits$}  ") } else { " ".repeat(digits + 5) };
            put(&mut page, vec![[vec![bar.clone(), p(S::Dim, num)], r].concat()]);
        }
    }
    page
}

/// Whether this thread went to the web. Then the names of files in it are those of pages.
fn reaches(a: &Agent) -> bool {
    a.entries.iter().any(|(_, e)| matches!(e, Entry::Tool { verb, .. } if verb == "opened" || verb == "searched"))
}

/// Whether that is a line of a file here, and not of a page.
fn is_file(a: &Agent, r: &Ref) -> bool {
    !r.file && !(is_page(&r.path) && reaches(a))
}

/// A page of the web that is open, as it was when it was read.
#[derive(Default)]
pub struct Read {
    what: Vec<String>,
    lines: Vec<String>,
    at: (usize, usize),
    /// Words that an answer quotes stand there.
    quoted: bool,
    yarn: u8,
}

impl Read {
    /// `near`: who gave the answer that led here, and that answer. Where it names no line, its quotations say which.
    pub fn of(what: &str, text: &str, at: (usize, usize), near: Option<(&Agent, String)>) -> Self {
        let lines: Vec<String> = text.lines().map(crate::text::clean).collect();
        let what = what.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        let yarn = near.as_ref().map_or(0, |x| x.0.yarn);
        let quotes = near.map(|x| quotes(&x.1)).unwrap_or_default();
        let plain = Bare::of(if at.0 == 0 && !quotes.is_empty() { text } else { "" });
        let found = quotes.iter().find_map(|q| plain.line_of(q));
        match found {
            Some(n) => Self { what, lines, at: (n, n), quoted: true, yarn },
            None => Self { what, lines, at, quoted: false, yarn },
        }
    }
}

/// Without what differs between two ways to set the same words.
fn even(t: &str) -> String {
    let t = t.replace(['“', '”'], "\"").replace(['‘', '’'], "'").to_lowercase();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a text has in quotation marks and is long enough to be found again. A mark opens before a word and closes
/// behind one: the one in `14" wide` does neither.
fn quotes(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in t.split("\n\n").map(even) {
        let mut open = None;
        for (i, _) in t.match_indices('"') {
            let (before, after) = (t[..i].chars().next_back(), t[i + 1..].chars().next());
            let opens = before.is_none_or(|c| c == ' ' || "([—*".contains(c)) && after.is_some_and(|c| c != ' ');
            let closes = before.is_some_and(|c| c != ' ') && after.is_none_or(|c| !c.is_alphanumeric());
            if opens {
                open = Some(i + 1);
            } else if let Some(from) = open.take_if(|_| closes) {
                out.push(t[from..i].replace(". . .", "…").replace("...", "…"));
            }
        }
    }
    let letters = |q: &str| q.chars().filter(|c| c.is_alphanumeric()).count();
    out.retain(|q| q.split('…').any(|q| q.trim().chars().count() >= 20 && letters(q) >= 12));
    out
}

/// The answer that names a page: in the turn that begins at `turn`, or else the last one that does.
pub fn names_page(a: &Agent, turn: Option<usize>, who: &str, file: &str) -> Option<String> {
    let (from, to) =
        turn.map_or((0, a.entries.len()), |t| (t, a.turns().into_iter().find(|&x| x > t).unwrap_or(a.entries.len())));
    let own = reaches(a).then_some(a.who.as_str());
    a.entries[from.min(to)..to].iter().rev().find_map(|(_, e)| {
        let Entry::Prose(t) = e else { return None };
        let is = |x: &Target| matches!(x, Target::Page(w, f, ..) if w == who && f == file);
        pages_in(t, a, own).iter().any(is).then(|| t.clone())
    })
}

/// The pages that the answers here name: whose, and what that one calls it.
pub fn rests_on(a: &Agent) -> Vec<(String, String)> {
    let own = reaches(a).then_some(a.who.as_str());
    let said = a.entries.iter().filter_map(|(_, e)| if let Entry::Prose(t) = e { Some(t) } else { None });
    let mut out: Vec<_> = said
        .flat_map(|t| pages_in(t, a, own))
        .filter_map(|x| if let Target::Page(who, file, ..) = x { Some((who, file)) } else { None })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The words of a text, one blank between two and small, and not where a link leads. Marks that only set a sentence are
/// left out. Every other sign stays, as it can make something else of a word or a number.
fn bare(t: &str) -> String {
    let t = t.to_lowercase();
    let mut plain = String::new();
    for (i, part) in t.split("](").enumerate() {
        plain.push_str(if i == 0 { part } else { part.split_once(')').map_or(part, |x| x.1) });
    }
    // `⟦3⟧` is what Skein writes behind a link.
    let mut parts = plain.split('⟦');
    let mut text = parts.next().unwrap_or("").to_string();
    for part in parts {
        let rest = part.split_once('⟧').filter(|x| x.0.bytes().all(|b| b.is_ascii_digit()));
        text.push_str(rest.map_or(part, |x| x.1));
    }
    let is = |c: Option<&char>, f: fn(&char) -> bool| c.is_some_and(f);
    let digit = |c: &char| c.is_ascii_digit();
    let word = |c: &char| c.is_alphanumeric();
    let mut all: Vec<char> = text.trim_start().trim_start_matches(['>', '#', ' ']).chars().collect();
    let beside = |all: &[char], i: usize| (i.checked_sub(1).and_then(|i| all.get(i)).copied(), all.get(i + 1).copied());
    let set = |i: usize| {
        let (before, after) = beside(&all, i);
        "*`\\".contains(all[i]) && !(is(before.as_ref(), digit) && is(after.as_ref(), digit))
    };
    all = (0..all.len()).filter(|&i| !set(i)).map(|i| all[i]).collect();
    let mut out = String::new();
    for (i, &c) in all.iter().enumerate() {
        let (before, after) = beside(&all, i);
        let (before, after) = (before.as_ref(), after.as_ref());
        if word(&c)
            || c == '_' && is(before, word) && is(after, word)
            || ".,:/".contains(c) && is(before, digit) && is(after, digit)
            || c == '.' && is(after, digit) && !is(before, word)
            || c == '#' && (is(before, word) || is(after, word))
        {
            out.push(c);
        } else if "-−–".contains(c) && is(after, |c| c.is_ascii_digit() || "$€£¥.".contains(*c)) && !is(before, word)
        {
            out.push_str(" -");
        } else if c.is_whitespace()
            || c == '!' && !is(after, |c| *c == '=')
            || ".,:;/?'\"‘’“”„«»()[]{}|—–-−‐‑#_…•·".contains(c)
        {
            out.push(' ');
        } else {
            out.extend([' ', c, ' ']);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page to look for words in: its words, and where each line of it ends among them.
pub struct Bare {
    all: String,
    ends: Vec<usize>,
}

impl Bare {
    pub fn of(text: &str) -> Self {
        let mut b = Self { all: " ".into(), ends: Vec::new() };
        for l in text.lines() {
            let words = bare(l);
            if !words.is_empty() {
                b.all += &words;
                b.all.push(' ');
            }
            b.ends.push(b.all.len());
        }
        b
    }

    /// The line at which these words begin, if they stand there, whole: each part between two `…`, one after the other.
    fn line_of(&self, words: &str) -> Option<usize> {
        let (mut first, mut from) = (None, 0);
        for part in words.split('…').map(bare).filter(|p| !p.is_empty()) {
            let at = from + self.all[from..].find(&format!(" {part} "))? + 1;
            first = first.or(Some(at));
            from = at + part.len();
        }
        let first = first?;
        self.ends.iter().position(|&end| first < end).map(|i| i + 1)
    }
}

/// The page, and the row at which the cited lines begin.
pub fn read_page(r: &Read, w: usize) -> (Page, usize) {
    let mut page = Page::new();
    for (i, t) in r.what.iter().enumerate() {
        put(&mut page, prose(t, if i == 0 { S::Bold } else { S::Dim }, 2, measure(w)));
    }
    if r.at.0 > r.lines.len() {
        let t = format!("There is no line {} here: it ends with line {}.", r.at.0, r.lines.len());
        put(&mut page, prose(&t, S::Bad, 2, measure(w)));
    }
    if r.quoted {
        let t = format!("Words like those that the answer quotes stand at line {}.", r.at.0);
        put(&mut page, prose(&t, S::Plain, 2, measure(w)));
    }
    gap(&mut page);
    let (digits, mut at) = (r.lines.len().max(1).to_string().len(), 0);
    for (i, t) in r.lines.iter().enumerate() {
        let is = (r.at.0..=r.at.1).contains(&(i + 1));
        if is && at == 0 {
            at = page.len();
        }
        let style = if is { S::Bold } else { S::Plain };
        for (k, row) in wrap_row(&vec![p(style, t)], measure(w).saturating_sub(digits + 5)).into_iter().enumerate() {
            let bar = if is { p(S::Yarn(r.yarn), "│") } else { p(S::Plain, " ") };
            let n = if k == 0 { format!(" {:>digits$}  ", i + 1) } else { " ".repeat(digits + 3) };
            put(&mut page, vec![[vec![p(S::Plain, " "), bar, p(S::Dim, n)], row].concat()]);
        }
    }
    (page, at)
}

pub fn opens_page(file: &str, line: usize) -> String {
    match (file.starts_with('s'), line) {
        (true, _) => "Enter shows what the search brought".into(),
        (_, 0) => "Enter opens the page as it was read".into(),
        (_, n) => format!("Enter opens line {n} of the page as it was read"),
    }
}

/// Whether a helper calls a page or a search that: `7.txt`, `s2.txt`.
fn is_page(file: &str) -> bool {
    let n = file.strip_suffix(".txt").map(|n| n.strip_prefix('s').unwrap_or(n));
    n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The addresses in a text as it was written, each whole, with whatever closes behind it. One that stands within
/// something else belongs to that, and is nothing by itself: an archive names what it keeps.
fn addresses(t: &str) -> Vec<Option<&str>> {
    let mut out: Vec<Option<&str>> = Vec::new();
    for (at, _) in t.match_indices("https://") {
        let begin = t[..at].rfind(char::is_whitespace).map_or(0, |n| n + 1);
        let end = t[at..].find(char::is_whitespace).map_or(t.len(), |n| at + n);
        let (before, said) = (&t[begin..at], &t[at..end]);
        // `[address](address)` is shown once.
        let linked = before.ends_with("](");
        if linked && out.last().is_some_and(|x| x.is_some_and(|x| said.starts_with(&format!("{x})")))) {
            continue;
        }
        let alone = linked || before.chars().all(|c| "([{<\"'“‘*_`|—-".contains(c));
        out.push(alone.then(|| said.split("](").next().unwrap_or(said)));
    }
    out
}

/// The page behind an address, if a helper of this thread read that very one, and the address without what closes
/// behind it.
fn read_there<'t>(a: &Agent, mut said: &'t str) -> Option<(Target, &'t str)> {
    let read: Vec<_> = steps_of(a).flat_map(|s| s.sources.iter().map(move |(f, url)| (&s.name, f, url))).collect();
    loop {
        let is = |url: &str| !url.is_empty() && url.trim_end_matches('/') == said.trim_end_matches('/');
        if let Some((name, file, _)) = read.iter().rev().find(|x| is(x.2)) {
            return Some((Target::Page(format!("{}/{name}", a.who), file.to_string(), 0, 0), said));
        }
        said = said.strip_suffix(CLOSING)?;
    }
}

const CLOSING: fn(char) -> bool = |c| ".,:;!?)]>*_`'\"”’…".contains(c);

/// The pages a text names: by address, or by the name a helper has for it, if `own` read pages.
fn pages_in(t: &str, a: &Agent, own: Option<&str>) -> Vec<Target> {
    let there = addresses(t).into_iter().flatten().filter_map(|said| read_there(a, said)).map(|x| x.0);
    own_pages(t, own).into_iter().map(|x| x.0).chain(there).collect()
}

fn own_pages(t: &str, own: Option<&str>) -> Vec<(Target, std::ops::Range<usize>)> {
    let Some(who) = own else { return Vec::new() };
    let named = crate::code::refs_at(t, is_page).into_iter().filter(|(r, _)| is_page(&r.path));
    let lines = |r: &Ref| if r.file { (0, 0) } else { (r.line, r.end) };
    named.map(|(r, at)| (Target::Page(who.to_string(), r.path.clone(), lines(&r).0, lines(&r).1), at)).collect()
}

/// The addresses of one entry, while its rows go by. A row may have only a part of one, and half an address is
/// another, so each is taken from the text as it was written.
#[derive(Default)]
struct Named {
    all: Vec<(String, Option<Target>)>,
    /// In a table they need not come in the order in which they were written.
    table: bool,
    next: usize,
}

impl Named {
    /// `shown`: how many begin in its rows. If that is another number, nothing is certain.
    fn of(a: &Agent, e: &Entry, shown: usize) -> Self {
        let (Entry::Prose(t) | Entry::You { text: t, .. }) = e else { return Self::default() };
        let all = addresses(t).into_iter().map(|said| match said.map(|said| (said, read_there(a, said))) {
            Some((_, Some((to, url)))) => (url.to_string(), Some(to)),
            Some((said, None)) => (said.to_string(), None),
            None => (String::new(), None),
        });
        let all: Vec<_> = all.collect();
        let table = t.lines().any(|l| l.trim_start().starts_with('|'));
        Self { all: if all.len() == shown { all } else { Vec::new() }, table, next: 0 }
    }

    fn in_row(&mut self, t: &str) -> Vec<(Target, std::ops::Range<usize>)> {
        let mut out = Vec::new();
        for (from, _) in t.match_indices("https://") {
            let same = |url: &str| -> usize {
                t[from..].chars().zip(url.chars()).take_while(|(x, y)| x == y).map(|x| x.0.len_utf8()).sum()
            };
            // It goes on to its end, or to the end of the row.
            let fits = |url: &str| {
                let n = same(url);
                let rest = &t[from + n..];
                let rest = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
                if n == url.len() {
                    rest.chars().all(CLOSING)
                } else {
                    t[from + n..].trim().is_empty()
                }
            };
            let one = self.all.get(self.next).filter(|x| fits(&x.0));
            self.next += 1;
            let sure = !self.table || self.all.iter().filter(|x| fits(&x.0)).all(|x| Some(&x.1) == one.map(|x| &x.1));
            if let Some((url, Some(to))) = one.filter(|_| sure) {
                out.push((to.clone(), from..from + same(url)));
            }
        }
        out
    }
}

/// Makes the places a text names, and the numbered outputs beside its steps, open where they stand.
/// A link can only show something. Nothing that a model writes can become an action. `from`: the
/// entry each row belongs to.
fn come_alive(page: &mut Page, a: &Agent, from: &[usize]) {
    let mut named: Vec<Target> = Vec::new();
    let mut link = |t: Target| {
        // The n-th time this very place is named: it stays the same when others appear around it.
        let n = named.iter().filter(|x| **x == t).count();
        named.push(t.clone());
        Target::Link(n, Box::new(t))
    };
    // A file that was changed need not have been read.
    let is_now = |e: &'_ Entry| match e {
        Entry::Tool { verb, arg, .. } if is_change(verb) && verb != "deleted" => Some(arg.clone()),
        _ => None,
    };
    let changed: std::collections::HashSet<String> = a.entries.iter().filter_map(|(_, e)| is_now(e)).collect();
    let refs_at = |t: &str| crate::code::refs_at(t, |p| changed.contains(p) || a.evidence().knows(p));
    let own = reaches(a).then_some(a.who.as_str());
    // Files read one after another stand in one row. Each name belongs to its own step.
    let mut taken = std::collections::HashSet::new();
    let mut step = |by: usize, r: &Ref| {
        let own = |j: &usize| matches!(&a.entries[*j].1, Entry::Tool { arg, .. } if crate::code::refs_in(arg, |p| a.evidence().knows(p)).contains(r));
        let mut steps = (by..by + span(a, by)).filter(own);
        let j = steps.clone().find(|j| !taken.contains(j)).or(steps.next()).unwrap_or(by);
        taken.insert(j);
        j
    };
    // A list of lines that goes on in the next row: `a.rs:3-5,` and there `9-12`.
    let mut open: Option<(String, usize)> = None;
    let mut shown = std::collections::HashMap::<usize, usize>::new();
    for (l, &by) in page.iter().zip(from) {
        *shown.entry(by).or_default() += l.row.iter().map(|x| x.1.matches("https://").count()).sum::<usize>();
    }
    let mut web: std::collections::HashMap<usize, Named> =
        shown.into_iter().filter(|x| x.1 > 0).map(|(by, n)| (by, Named::of(a, &a.entries[by].1, n))).collect();
    for (line, &by) in page.iter_mut().zip(from) {
        let mut out = Row::new();
        for (s, t) in std::mem::take(&mut line.row) {
            let mut done = 0;
            // The text of a change names nothing for him.
            let mut refs = if matches!(s, S::Good | S::Bad) { Vec::new() } else { refs_at(&t) };
            if !t.trim().is_empty() {
                if let Some((path, _)) = open.take().filter(|o| o.1 == by) {
                    let (start, first) = (t.len() - t.trim_start().len(), format!("{path}:1, "));
                    let more = refs_at(&format!("{first}{}", t.trim_start()));
                    let more = more.into_iter().skip(1).take_while(|(r, at)| {
                        r.path == path && !t[start + at.start - first.len()..].starts_with(&path)
                    });
                    refs.splice(
                        0..0,
                        more.map(|(r, at)| (r, at.start - first.len() + start..at.end - first.len() + start)),
                    );
                }
                open = refs
                    .last()
                    .filter(|(r, at)| !r.file && t[at.end..].trim_end() == ",")
                    .map(|(r, _)| (r.path.clone(), by));
            }
            let mut pages = own_pages(&t, own);
            pages.extend(web.get_mut(&by).map(|n| n.in_row(&t)).unwrap_or_default());
            pages.sort_by_key(|x| x.1.start);
            let mut pages = pages.into_iter().peekable();
            for (r, at) in refs.into_iter().filter(|(r, _)| own.is_none() || !is_page(&r.path)) {
                while let Some((to, at)) = pages.next_if(|x| x.1.start < at.start) {
                    out.push((s, t[done..at.start].to_string()));
                    line.links.push((out.len(), link(to)));
                    out.push((S::Link(a.yarn), t[at.clone()].to_string()));
                    done = at.end;
                }
                if at.start < done {
                    continue;
                }
                out.push((s, t[done..at.start].to_string()));
                // A file named without a line is only a file.
                let by = (!r.file).then(|| if quiet(&a.entries[by].1) { step(by, &r) } else { by });
                line.links.push((out.len(), link(Target::Code(r.path, r.line, r.end, by))));
                out.push((S::Link(a.yarn), t[at.clone()].to_string()));
                done = at.end;
            }
            for (to, at) in pages {
                out.push((s, t[done..at.start].to_string()));
                line.links.push((out.len(), link(to)));
                out.push((S::Link(a.yarn), t[at.clone()].to_string()));
                done = at.end;
            }
            let rest = &t[done..];
            // ` · /3` at the right of a step.
            let output = rest
                .rfind("· /")
                .and_then(|at| Some((at + "· ".len(), rest[at + "· /".len()..].parse::<usize>().ok()?)));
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

/// A line of text that nobody wrote as an answer, wrapped, with the places it names open. They are
/// looked for before it is wrapped: half a name is another name. `place` says what one leads to.
fn alive(row: Row, a: &Agent, w: usize, place: impl Fn(&Ref) -> Option<Target>) -> Vec<Line> {
    let (mut whole, mut to) = (Row::new(), Vec::new());
    for (s, t) in row {
        let mut done = 0;
        if t.contains(['/', ':']) {
            for (r, at) in crate::code::refs_at(&t, |_| false) {
                let Some(target) = place(&r).filter(|x| !to.iter().any(|(_, y)| x == y)) else { continue };
                whole.extend([(s, t[done..at.start].to_string()), p(S::Link(a.yarn), &t[at.clone()])]);
                to.push((at.len(), target));
                done = at.end;
            }
        }
        whole.push((s, t[done..].to_string()));
    }
    let (mut to, mut left) = (to.into_iter(), 0);
    let rows = wrap_row(&whole, w).into_iter().enumerate();
    rows.map(|(i, row)| {
        let mut line = Line { tail: i > 0, ..Line::default() };
        for (n, (s, t)) in row.iter().enumerate() {
            if !matches!(s, S::Link(_)) {
                continue;
            }
            // The rest of a name that did not fit into the row above belongs to it.
            if left == 0 {
                if let Some((len, target)) = to.next() {
                    left = len;
                    line.links.push((n, target));
                }
            }
            left = left.saturating_sub(t.len());
        }
        line.row = row;
        line
    })
    .collect()
}

/// A file. The strand runs beside the lines this conversation has touched, where they stand now.
/// It is broken where only the number says so.
pub fn source(a: &Agent, path: &str, marked: Option<(usize, usize)>, cited: Option<&Cite>, now: Ms, w: usize) -> Page {
    let Some(lines) = crate::code::read(path) else {
        return vec![Line { row: vec![p(S::Bad, format!("{path} cannot be read"))], ..Line::default() }];
    };
    let (mut touched, mut spoke) = (std::collections::HashMap::new(), std::collections::HashMap::new());
    let turns = a.turns();
    for (i, r, c) in named(a, path) {
        let by = if let Stands::Here(by) = c.stands { by } else { 0 };
        // Beside the first line of what was named, what he had asked then. → leads there.
        let first = r.line.checked_add_signed(by).filter(|n| c.means(*n) == Some(true));
        if let (true, Some(n), Some(&t)) = (w >= WIDE, first, turns.iter().rev().find(|&&t| t <= i)) {
            if let Entry::You { text, .. } = &a.entries[t].1 {
                let when = if a.timed { format!("{}  ", clock(a.entries[t].0, now)) } else { String::new() };
                spoke.insert(n, when + &one_line(text));
            }
        }
        for no in (r.line..=r.end.min(r.line + 400)).filter_map(|n| n.checked_add_signed(by)) {
            if let Some(sure) = c.means(no) {
                *touched.entry(no).or_insert(false) |= sure;
            }
        }
    }
    let mut page = Page::new();
    let n = lines.len();
    put(
        &mut page,
        spread(
            vec![p(S::Plain, "  "), p(S::Bold, path.to_string())],
            vec![p(S::Dim, format!("{} · as it is now", plural(n, "line")))],
            breadth(w),
        ),
    );
    if let Some(c) = cited {
        put(&mut page, cite_rows(c, now, w));
    }
    gap(&mut page);
    let digits = n.to_string().len();
    let hash = [".py", ".sh", ".toml", ".rb"].iter().any(|k| path.ends_with(k));
    for (i, l) in lines.iter().enumerate() {
        let no = i + 1;
        let t = l.trim_start();
        let style = if t.starts_with("//") || (hash && t.starts_with('#')) { S::Dim } else { S::Plain };
        let bar = match touched.get(&no) {
            Some(true) => p(S::Yarn(a.yarn), "│"),
            Some(false) => p(S::Yarn(a.yarn), "┊"),
            None => p(S::Plain, " "),
        };
        let inside = marked.is_some_and(|(from, to)| (from..=to).contains(&no));
        let indent = (l.len() - t.len()).min(24) + 2;
        let room = w.saturating_sub(digits + 4);
        let mut first = true;
        // Named from the folder of the thread. Where a folder on the way to this file has one too, nobody
        // can tell.
        let place = |r: &Ref| {
            let mut nearer = path.match_indices('/').map(|(i, _)| format!("{}/{}", &path[..i], r.path));
            let sure = r.path != path && !nearer.any(|n| crate::code::is_here(&n));
            sure.then(|| Target::Link(no, Box::new(Target::Code(r.path.clone(), r.line, r.end, None))))
        };
        let most = room.saturating_sub(indent).max(20).max(if width(l) <= room { room } else { 0 });
        for line in alive(vec![(style, l.clone())], a, most, place) {
            let num = if first { format!(" {no:>digits$}") } else { " ".repeat(digits + 1) };
            let mut row = vec![
                bar.clone(),
                p(if inside { S::Here } else { S::Dim }, num),
                p(S::Plain, if first { "  ".into() } else { " ".repeat(2 + indent) }),
            ];
            let links = line.links.into_iter().map(|(i, t)| (i + row.len(), t)).collect();
            row.extend(line.row);
            if let Some(words) = spoke.remove(&no) {
                let at = row_width(&row).max(digits + 104) + 2;
                if w >= at + 24 {
                    row.push(p(S::Plain, " ".repeat(at - row_width(&row))));
                    row.push(p(S::Dim, cut(&words, (w - at).min(84))));
                }
            }
            page.push(Line { row, to: Some(Target::Line(no)), tail: !first, links });
            first = false;
        }
    }
    page
}

/// The way back through a long conversation: his own words, never a summary.
pub fn turns(a: &Agent, now: Ms, w: usize, only: Option<(&str, usize)>) -> Page {
    let w = breadth(w);
    let mut page = Page::new();
    let starts = a.turns();
    let about = only.map(|(path, line)| about_line(a, path, line));
    let what = match (&about, only) {
        (Some(v), Some((path, line))) => {
            let times = |n: usize| if n == 1 { "once".to_string() } else { format!("{n} times") };
            match (v.iter().filter(|x| x.sure).count(), v.iter().filter(|x| x.doubt).count()) {
                (sure, 0) => format!("  {path}:{line} came up {}", times(sure)),
                (0, n) => format!("  {path}:{line} came up {}, by its number only", times(n)),
                (sure, n) => format!("  {path}:{line} came up {}, and {} by its number only", times(sure), times(n)),
            }
        }
        _ => format!("  {}", plural(starts.len(), "turn")),
    };
    put(&mut page, vec![vec![p(S::YarnBold(a.yarn), a.name.clone()), p(S::Plain, what)]]);
    gap(&mut page);
    for (k, &i) in starts.iter().enumerate() {
        let (at, Entry::You { text, .. }) = &a.entries[i] else { continue };
        let came = about.as_ref().map(|v| v.iter().find(|x| x.turn == i));
        if matches!(came, Some(None)) {
            continue;
        }
        let end = starts.get(k + 1).copied().unwrap_or(a.entries.len());
        // A long pause is a landmark.
        if k > 0 && about.is_none() {
            let quiet = at.saturating_sub(a.entries[i - 1].0);
            if a.timed && quiet > 20 * 60 * 1000 {
                put(
                    &mut page,
                    vec![
                        Row::new(),
                        vec![p(
                            S::Dim,
                            format!(
                                "  {} later",
                                dur(quiet).split(" min").next().map_or(String::new(), |t| t.to_string() + " min")
                            ),
                        )],
                        Row::new(),
                    ],
                );
            }
        }
        let time = if a.timed { format!("{}  ", clock(*at, now)) } else { String::new() };
        let head = vec![p(S::Plain, "  "), p(S::Dim, time.clone())];
        let room = w.saturating_sub(row_width(&head));
        let says = a.entries[i..end]
            .iter()
            .rev()
            .find_map(|(_, e)| if let Entry::Prose(t) = e { Some(first_words(t)) } else { None })
            .unwrap_or_default();
        let says = match came.flatten() {
            Some(x) if !x.sure => format!("cannot tell whether it meant this line · {says}"),
            Some(x) if x.doubt => format!("one place meant this line, of another it cannot be told · {says}"),
            _ => says,
        };
        let rows = vec![
            [head, vec![p(S::Bold, cut(&one_line(text), room))]].concat(),
            vec![p(S::Plain, " ".repeat(2 + width(&time))), p(S::Dim, cut(&says, room))],
        ];
        link(&mut page, rows, Target::Turn(i));
    }
    page
}

/// One turn as a page to walk around in: the same text as in the scrollback, but alive.
pub fn one_turn(a: &Agent, from: usize, w: usize) -> Page {
    let turns = a.turns();
    let at = turns.iter().position(|&t| t == from).unwrap_or(0);
    let to = turns.get(at + 1).copied().unwrap_or(a.entries.len());
    let (mut page, mut belongs, mut i) = (Page::new(), Vec::new(), from);
    while i < to {
        let n = span(a, i).min(to - i);
        put(&mut page, entry_rows(a, i, w));
        belongs.resize(page.len(), i);
        i += n;
    }
    page.remove(0);
    belongs.remove(0);
    come_alive(&mut page, a, &belongs);
    for (line, &i) in page.iter_mut().zip(&belongs) {
        let Entry::Tool { sent, .. } = &a.entries[i].1 else { continue };
        // Its name stands behind the mark of how it ended.
        let at = line.row.iter().position(|x| !x.1.trim().is_empty() && sent.iter().any(|s| s.name == x.1.trim()));
        if let (Some(at), false) = (at, a.is_helper()) {
            let to = Target::Talk(format!("{}/{}", a.who, line.row[at].1.trim()));
            line.links = vec![(at, Target::Link(i, Box::new(to)))];
            line.row[at].0 = S::Link(a.yarn);
            // What only fills the column is no part of the name.
            let name = line.row[at].1.trim_end().len();
            let fill = line.row[at].1.split_off(name);
            line.row.insert(at + 1, p(S::Plain, fill));
        }
    }
    gap(&mut page);
    // Neighbours, for reading on without going back.
    let near = |i: usize, word: &str| -> (Vec<Row>, Target) {
        let text = if let Entry::You { text, .. } = &a.entries[turns[i]].1 { one_line(text) } else { String::new() };
        (
            vec![vec![p(S::Dim, format!("  {word}  ")), p(S::Plain, cut(&text, measure(w).saturating_sub(12)))]],
            Target::Turn(turns[i]),
        )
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

/// A turn in which a line came up: for certain, by its number only, or both.
pub struct Came {
    pub turn: usize,
    pub sure: bool,
    pub doubt: bool,
}

/// The turns in which a line came up, as it stands now.
pub fn about_line(a: &Agent, path: &str, line: usize) -> Vec<Came> {
    let turns = a.turns();
    let mut out: Vec<Came> = Vec::new();
    for (i, _, c) in named(a, path) {
        let Some(sure) = c.means(line) else { continue };
        let Some(&turn) = turns.iter().rev().find(|&&t| t <= i) else { continue };
        match out.iter_mut().find(|x| x.turn == turn) {
            Some(x) => (x.sure, x.doubt) = (x.sure | sure, x.doubt | !sure),
            None => out.push(Came { turn, sure, doubt: !sure }),
        }
    }
    out
}

/// The conversation he was last in, for going on with.
pub fn last_talk(m: &Model) -> Option<&Agent> {
    last_talk_of(m, |_| true)
}

/// The one he would go on with where he is.
pub fn last_talk_here(m: &Model) -> Option<&Agent> {
    last_talk_of(m, |a| a.folder.as_deref().is_none_or(crate::code::starts_in))
}

pub fn last_talk_of(m: &Model, fits: impl Fn(&Agent) -> bool) -> Option<&Agent> {
    let said = |a: &Agent| a.entries.iter().rev().find(|(_, e)| matches!(e, Entry::You { .. })).map_or(0, |e| e.0);
    m.assignments().filter(|a| !a.away && fits(a)).max_by_key(|a| said(a))
}

const NOTHING: &str = "Nothing needs you.";

/// `lacks`: why nothing could be asked yet. `role`: the one he chose, of which more is said below the line.
/// `writes`: whether a new thread may change files.
pub fn welcome(m: &Model, lacks: Option<&str>, role: Option<&str>, writes: bool, w: usize) -> Vec<Row> {
    let w = measure(w);
    let mut all = glance(m);
    if lacks.is_some() {
        // It would be true of the threads, and no help.
        all.iter_mut().for_each(|r| r.retain(|part| part.1 != NOTHING));
    }
    let mut out: Vec<Row> = all.iter().flat_map(|r| wrap_row(r, w)).collect();
    if let Some(why) = lacks {
        if m.agents.is_empty() {
            out.clear();
        } else {
            out.push(Row::new());
        }
        out.push(vec![p(S::Need, "Skein cannot ask yet.")]);
        let mut why = why.to_string();
        if let Some(first) = why.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        out.extend(prose(&format!("{why}."), S::Plain, 0, w));
    } else if m.agents.is_empty() {
        out.truncate(1);
        if writes {
            out.extend(prose(
                "Say what to do in this folder. Its files can be changed, except .git, keys and the settings of editors and agents. /undo takes a change back.",
                S::Dim,
                0,
                w,
            ));
        } else if role.is_none() {
            let words =
                "Ask something about this folder. It is read, and not changed unless you choose that with /role.";
            out.extend(prose(words, S::Dim, 0, w));
        }
    }
    if let Some(a) = last_talk_here(m) {
        out.push(Row::new());
        out.extend(spread(
            vec![mark(a), p(S::Plain, " "), p(S::YarnBold(a.yarn), a.name.clone())],
            vec![p(S::Dim, clock(a.last, m.now))],
            w,
        ));
        let words =
            a.entries
                .iter()
                .rev()
                .find_map(|(_, e)| if let Entry::You { text, .. } = e { Some(one_line(text)) } else { None });
        out.push(vec![p(S::Dim, format!("  {}", cut(&words.unwrap_or_default(), w - 2)))]);
    }
    out
}

/// Everything whose words fit, nearest first: this file, this conversation, other names, what was
/// said elsewhere, files by name. It answers while he types.
pub fn jump(m: &Model, here: Option<&str>, file: Option<&str>, query: &str, w: usize) -> Vec<(Row, Target)> {
    // As `skein search` looks for it.
    let wanted = query.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    let fits = |t: &str| t.to_lowercase().contains(&wanted);
    let mut out: Vec<(u32, Row, Target)> = Vec::new();
    let row = |a: Option<&Agent>, name: &str, text: &str| -> Row {
        let name_w = 24.min(w / 3);
        let style = a.map_or(S::Plain, |a| S::Yarn(a.yarn));
        vec![
            p(S::Plain, "  "),
            p(style, pad(name, name_w)),
            p(S::Plain, "  "),
            p(S::Dim, cut(&one_line(text), w.saturating_sub(name_w + 5))),
        ]
    };
    if let Some(path) = file {
        for (i, l) in crate::code::read(path).unwrap_or_default().iter().enumerate().filter(|(_, l)| fits(l)) {
            out.push((
                0,
                row(None, &format!("line {}", i + 1), l.trim()),
                Target::Code(path.into(), i + 1, i + 1, None),
            ));
        }
    }
    let top = here.and_then(|h| h.split('/').next());
    for a in &m.agents {
        let mine = a.who.split('/').next() == top;
        let near = if mine { 0 } else { 2 };
        // It is on the screen already.
        let open = file.is_none() && here == Some(a.who.as_str());
        if fits(&a.name) && !open {
            out.push((1 + u32::from(a.is_helper()), row(Some(a), &a.name, &a.title), Target::Talk(a.who.clone())));
        }
        let turns = a.turns();
        if turns.len() == 1 && fits(&a.name) && !open {
            // It is all there is of it, and stands above.
            continue;
        }
        for (k, &t) in turns.iter().enumerate().rev() {
            let end = turns.get(k + 1).copied().unwrap_or(a.entries.len());
            let said = a.entries[t..end].iter().find_map(|(_, e)| match e {
                Entry::You { text, .. } if fits(text) => Some((0, text.clone())),
                Entry::Prose(text) => text.lines().find(|l| fits(l)).map(|l| (1, l.to_string())),
                _ => None,
            });
            if let Some((rank, text)) = said {
                let when =
                    if a.timed { format!("{} {}", a.name, clock(a.entries[t].0, m.now)) } else { a.name.clone() };
                out.push((3 + near + rank, row(Some(a), &when, &text), Target::At(a.who.clone(), t, wanted.clone())));
            }
        }
    }
    for f in crate::code::all().iter().filter(|f| fits(f)) {
        out.push((4, row(None, f.rsplit('/').next().unwrap_or(f), f), Target::Code(f.clone(), 1, 1, None)));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| (x.1, x.2)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Act, Did, Ev, Event, World};

    struct Nobody;
    impl World for Nobody {
        fn events(&self) -> Vec<Event> {
            Vec::new()
        }
        fn act(&mut self, _: Act) -> Result<Did, String> {
            Err("nothing happens here".into())
        }
    }

    fn step(verb: &str, arg: &str, out: &[&str]) -> Vec<Ev> {
        let id = format!("{verb} {arg}");
        let out = out.iter().map(|l| l.to_string()).collect();
        let end = Ev::ToolEnd { id: id.clone(), end: "ok".into(), ok: true, out, cut: 0, ms: 1, used: None };
        vec![Ev::Tool { id, verb: verb.into(), arg: arg.into() }, end]
    }

    #[test]
    fn a_failed_helper_is_said_in_a_row_of_every_width() {
        let mut m = swarm("Yes.");
        for a in &mut m.agents {
            a.state = if a.is_helper() { State::Failed } else { State::Working };
            (a.last, a.name) = (1000, if a.is_helper() { a.name.clone() } else { "a-name-of-24-letters-here".into() });
        }
        m.looked = Some(1000);
        let a = m.get("t").unwrap();
        for w in 46..200 {
            let rows = in_brief(&m, a, 25, w, true);
            let row: String = rows[0].iter().map(|x| x.1.as_str()).collect();
            assert!(row.contains("1 helper failed") && !row.trim_end().ends_with('·'), "{w}: {row:?}");
            assert!(rows.len() == 1 && row_width(&rows[0]) <= w, "{w}: {rows:?}");
            assert!(w < 60 || row.ends_with(&clock(a.last, m.now)), "{w}: {row:?}");
        }
    }

    /// A thread, and `kernel`, a helper of it that read a page.
    fn swarm(answer: &str) -> Model {
        let url = "https://docs.example/landlock.html";
        let open = |title: &str, lead| Ev::Open {
            title: title.into(),
            role: "look".into(),
            route: "m".into(),
            reach: String::new(),
            lead,
            timed: true,
        };
        let sent = Sent {
            name: "kernel".into(),
            task: "Look".into(),
            state: "finished".into(),
            sources: vec![("1.txt".into(), url.into()), ("s1.txt".into(), String::new())],
            wrong: vec!["7.txt: it opened no such page".into()],
            ..Sent::default()
        };
        let mut all = vec![("t", open("Is it inherited?", false)), ("t", Ev::Turn)];
        all.extend(step("sent", "1 helper", &[]).into_iter().map(|e| ("t", e)));
        all.push(("t", Ev::Sent { id: "sent 1 helper".into(), all: vec![sent] }));
        all.extend([("t/kernel", open("Look", true)), ("t/kernel", Ev::Turn)]);
        let read = [
            step("opened", url, &["A child inherits them."]),
            step("ran", "grep -n child 1.txt", &["5:A child inherits them."]),
        ];
        all.extend(read.into_iter().flatten().map(|e| ("t/kernel", e)));
        all.extend([("t/kernel", Ev::Text("They are (1.txt:5).".into())), ("t/kernel", Ev::Done)]);
        all.extend([("t", Ev::Text(answer.into())), ("t", Ev::Done)]);
        let events: Vec<Event> =
            all.into_iter().enumerate().map(|(i, (who, ev))| Event { at: i as Ms, who: who.into(), ev }).collect();
        Model::build(&Nobody, &events, 1000)
    }

    fn pages(page: &Page) -> Vec<(String, &Target)> {
        let links = page.iter().flat_map(|l| l.links.iter().map(move |(i, t)| (l.row[*i].1.clone(), t)));
        links
            .filter_map(|(s, t)| if let Target::Link(_, t) = t { Some((s, &**t)) } else { None })
            .filter(|(_, t)| matches!(t, Target::Page(..)))
            .collect()
    }

    fn all_of(page: &Page) -> String {
        page.iter().map(|l| l.row.iter().map(|x| x.1.as_str()).collect::<String>() + "\n").collect()
    }

    #[test]
    fn what_an_answer_calls_a_page_opens_that_page() {
        let m = swarm(
            "Yes: \"a child inherits  them\" (https://docs.example/landlock.html). See https://other.example/x too.",
        );
        let (lead, kernel) = (m.get("t").unwrap(), m.get("t/kernel").unwrap());
        // By its address, where a helper read it. An address that nobody read leads nowhere.
        let page = one_turn(lead, lead.turns()[0], 100);
        let to = Target::Page("t/kernel".into(), "1.txt".into(), 0, 0);
        assert_eq!(pages(&page), [("https://docs.example/landlock.html".to_string(), &to)]);
        // And by the name that the helper has for it.
        let page = one_turn(kernel, kernel.turns()[0], 100);
        let to = Target::Page("t/kernel".into(), "1.txt".into(), 5, 5);
        assert_eq!(pages(&page), [("1.txt:5".to_string(), &to)]);
        // It is a page, so no file is looked for that could have changed since.
        assert_eq!(gone(kernel, 0), Vec::<String>::new());
        assert!(leads(lead));
    }

    #[test]
    fn a_long_address_is_found_in_the_first_of_its_rows() {
        let m = swarm("It is https://docs.example/landlock.html.");
        let lead = m.get("t").unwrap();
        for w in [24, 34, 40, 80] {
            assert_eq!(pages(&one_turn(lead, lead.turns()[0], w)).len(), 1, "{w}");
        }
    }

    #[test]
    fn what_all_threads_used_is_read_in_a_narrow_window_too() {
        let table = "DAY         MODEL       THROUGH                  SETTLED  UNKNOWN   PLAN\n\
                     2026-12-25  luna        openrouter.ai              $0.12        2      -\n\
                     2026-12-26  luna        openrouter.ai              $0.01        -      -\n\
                     2026-12-26  web search  parallel at eu.parallel.ai     -        5      -\n\
                     total                                              $0.13        7      -\n";
        assert!(all_of(&costs(table, 100)).starts_with(table));
        let rows = all_of(&costs(table, 44));
        let head = "2026-12-25\n  luna                                 $0.12\n    openrouter.ai · 2 unknown\n2026-12-26\n  luna                                 $0.01\n    openrouter.ai\n  web search\n    parallel at eu.parallel.ai · 5 unknown\n";
        assert!(rows.starts_with(head), "{rows}");
        assert!(rows.contains("total                                  $0.13\n    7 unknown\n"), "{rows}");
        assert!(!rows.contains("DAY"), "{rows}");
    }

    #[test]
    fn a_table_of_nothing_but_rules_is_no_reason_to_stop() {
        for text in ["|---|\n|---|", "|---|---|\n|---|---|\n|---|---|", "|\n|---|"] {
            let m = swarm(text);
            let a = m.get("t").unwrap();
            for w in [20, 80, 200] {
                one_turn(a, a.turns()[0], w);
            }
        }
    }

    #[test]
    fn a_quotation_is_looked_for_on_the_page_beside_it() {
        let page =
            "# Rules\n\nA child [inherits](https://docs.example/x) *all* of these rules,\nand cannot undo them.\n";
        let its = |answer: &str| {
            let m = swarm(answer);
            let pages: Pages = [(("t/kernel".to_string(), "1.txt".to_string()), Some(Bare::of(page)))].into();
            all_of(&refs_in_app(m.get("t").unwrap(), 1000, 100, Some(&pages)))
        };
        let url = "https://docs.example/landlock.html";
        // However it is set, over two lines, and with something left out.
        for q in [
            "a child inherits all of these rules, and cannot undo them",
            "A child inherits all of … rules, and cannot undo them.",
        ] {
            let rows = its(&format!("It says “{q}” ({url})."));
            assert!(rows.contains("Words like those quoted stand at line 3."), "{rows}");
        }
        // Of what stands there in no such words, nothing is said. Each part of a quotation counts.
        for q in ["a child can undo all of these rules", "a child inherits all of these rules … unless it is root"] {
            assert!(!its(&format!("It says \"{q}\" ({url}).")).contains("quoted"), "{q}");
        }
        // Words, and not only their letters: half a word, another number and another sign are something else.
        let page = "A child is unable to write to files in this folder.\nThe limit is 15 GB for each process.\nSet the value to 20 before you start it.\nEvery rule of its parent⟦3⟧ holds for a child too.\nThe cafe\u{301} is open for every child on that day.\nIt was –20 °C on that day in the north.\nThey had a net income of -$5.2 million.\nThe price rose by .5 percent in a year.\nThe tool was written in C# for that day.\n";
        let says = |answer: &str| {
            let m = swarm(answer);
            let pages: Pages = [(("t/kernel".to_string(), "1.txt".to_string()), Some(Bare::of(page)))].into();
            all_of(&refs_in_app(m.get("t").unwrap(), 1000, 100, Some(&pages)))
        };
        assert!(says(&format!("\"every rule of its parent holds for a child\" ({url})")).contains("stand at line 4."));
        for q in [
            "able to write to files in this folder",
            "the limit is 1.5 GB for each process",
            "set the value to -20 before you start it",
            "—————————————————————— yes",
            "the cafe is open for every child on that day",
            "it was 20 °C on that day in the north",
            "they had a net income of $5.2 million",
            "the price rose by 5 percent in a year",
            "the tool was written in C for that day",
        ] {
            assert!(!says(&format!("\"{q}\" ({url})")).contains("stand at"), "{q}");
        }
        assert!(says(&format!("\"it was -20 °C on that day in the north\" ({url})")).contains("stand at line 6."));
        // In another paragraph it may be quoted from anywhere.
        assert!(!its(&format!("\"A child inherits all of these rules\".\n\nSee {url}.")).contains("quoted"));
    }

    #[test]
    fn half_an_address_leads_nowhere() {
        let base = "https://docs.example/landlock.html";
        for more in [
            "https://web.archive.org/web/2020/{U}",
            "https://evil.example/?u={U}",
            "http://evil.example/{U}",
            "```{U}\ncode\n```\n\nSee https:**//x.y** and {U}/evil here.",
        ] {
            let m = swarm(&more.replace("{U}", base));
            let a = m.get("t").unwrap();
            for w in 20..110 {
                let page = one_turn(a, a.turns()[0], w);
                assert!(pages(&page).is_empty(), "{more} at {w}: {}", all_of(&page));
            }
            assert!(more.starts_with('`') || !all_of(&refs_page(a, 1000, 100, true).0).contains("1.txt.\n"), "{more}");
        }
        for more in [
            "/another/document/that-is-long.html",
            "/evil/other",
            "?x=evil",
            "5-is-another",
            ";v=2",
            ",b",
            "'s",
            "**/evil",
        ] {
            for lead in ["", "Some words before it: ", "Some words before it and then a few more of them: "] {
                let m = swarm(&format!("{lead}{base}{more}"));
                let a = m.get("t").unwrap();
                for w in 20..110 {
                    let page = one_turn(a, a.turns()[0], w);
                    assert!(pages(&page).is_empty(), "{lead}{more} at {w}: {}", all_of(&page));
                }
            }
        }
        // What only closes behind it is no part of it, and a link that is written twice is one.
        for text in [
            "({U}).",
            "**{U}**",
            "\u{201c}{U}\u{201d}",
            "[the page]({U})",
            "[{U}]({U}).",
            "<{U}>, {U}/",
            "| a | b |\n|---|---|\n| x | {U} |",
        ] {
            let m = swarm(&text.replace("{U}", base));
            let a = m.get("t").unwrap();
            assert!(
                !pages(&one_turn(a, a.turns()[0], 100)).is_empty(),
                "{text}: {}",
                all_of(&one_turn(a, a.turns()[0], 100))
            );
        }
    }

    #[test]
    fn a_page_opens_at_the_words_that_are_quoted() {
        let m = swarm("Another page: \"a short line and nothing more\".\n\nA 14\" screen. Yes: “a child\ninherits these, and it cannot undo them” (https://docs.example/landlock.html).");
        let a = m.get("t").unwrap();
        let text = "# Title\n\nA short line.\nA child inherits these,   and it cannot undo them. Ever.\n";
        let near = || Some((a, names_page(a, None, "t/kernel", "1.txt").unwrap()));
        let r = Read::of("  https://a.example/\n  as it was\n", text, (0, 0), near());
        let (page, at) = read_page(&r, 80);
        assert!(
            all_of(&page).contains("Words like those that the answer quotes stand at line 4."),
            "{}",
            all_of(&page)
        );
        assert!(all_of(&page[at..].to_vec()).starts_with(" │ 4  A child inherits"), "{}", all_of(&page));
        // Where a line is named, that counts, and nothing is said of quotations.
        let (page, at) = read_page(&Read::of("https://a.example/", text, (3, 3), near()), 80);
        assert!(all_of(&page[at..].to_vec()).starts_with(" │ 3  A short line."));
        assert!(!all_of(&page).contains("quotes"));
        // And one that is not there is said not to be.
        let page = read_page(&Read::of("https://a.example/", text, (99, 99), near()), 80).0;
        assert!(all_of(&page).contains("There is no line 99 here: it ends with line 4."), "{}", all_of(&page));
        // An answer that does not name this page quotes something else.
        assert_eq!(names_page(a, None, "t/kernel", "2.txt"), None);
        // The mark of an inch opens nothing.
        assert!(quotes(
            "Screens of 14\" are common. It said \"no\" and a child inherits these rights always, \"yes\"."
        )
        .is_empty());
    }

    #[test]
    fn what_a_helper_names_and_never_read_is_said() {
        let m = swarm("Yes.");
        let lead = m.get("t").unwrap();
        let rows = all_of(&helpers(&m, lead, 100, 40));
        assert!(
            rows.contains("1.txt  docs.example/landlock.html") && rows.contains("7.txt: it opened no such page"),
            "{rows}"
        );
        let kernel = m.get("t/kernel").unwrap();
        assert_eq!(rests_on(kernel), [("t/kernel".to_string(), "1.txt".to_string())]);
        let its = |lines: usize| {
            let text = (lines > 0).then(|| Bare::of(&"x\n".repeat(lines)));
            all_of(&refs_in_app(
                kernel,
                1000,
                100,
                Some(&[(("t/kernel".to_string(), "1.txt".to_string()), text)].into()),
            ))
        };
        assert!(its(9).contains("1.txt:5\n    It was read, and has that line."), "{}", its(9));
        assert!(its(3).contains("1.txt:5: that page ends with line 3."));
        assert!(its(0).contains("1.txt: it opened no such page."));
        let m = swarm("Also https://docs.example/never-read says so.");
        let rows = all_of(&refs_page(m.get("t").unwrap(), 1000, 100, true).0);
        assert!(rows.contains("https://docs.example/never-read: no helper cites it as a page it read."), "{rows}");
        let rows = all_of(&refs_page(lead, 1000, 100, true).0);
        assert!(rows.contains("kernel read it as 1.txt, and no answer here names it."), "{rows}");
        assert!(rows.contains("What a search showed to kernel, and no page that was opened."), "{rows}");
        assert!(rows.contains("kernel names 7.txt: it opened no such page."), "{rows}");
    }
}
