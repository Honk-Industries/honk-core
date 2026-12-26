//! Text for a terminal: cleaning, measuring, wrapping, styling.

use std::sync::atomic::{AtomicBool, Ordering};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// What a piece of text means. Never carried by colour alone: a word or a mark says it too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum S {
    Plain,
    /// Secondary.
    Dim,
    Bold,
    Italic,
    /// Code inside a sentence.
    Code,
    /// The one accent: the owner is needed.
    Need,
    Bad,
    Good,
    /// Where the keyboard is.
    Here,
    /// Words he looked for.
    Found,
    /// The colour of one assignment, wherever it appears. Says nothing its name does not.
    Yarn(u8),
    YarnBold(u8),
    /// Something that can be opened from where it stands.
    Link(u8),
    /// One character that shows two pixels, one above the other. 0 is no pixel.
    Pixel(u8, u8),
}

/// Seven quiet colours, all at least 3.4 to 1 against both a white and a dark terminal. No red,
/// green or orange: those mean something.
const YARN: [u8; 7] = [31, 133, 100, 98, 30, 132, 67];
/// Apart from the text around it, and quieter than any yarn.
const CODE: &str = "38;5;66";
const YARN_DARK: [u8; 7] = [24, 96, 58, 61, 23, 89, 60];

pub fn yarn_pair(n: u8) -> (u8, u8) {
    let i = n as usize % YARN.len();
    (YARN[i], YARN_DARK[i])
}

pub type Row = Vec<(S, String)>;

/// Whether code in a sentence has a colour of its own. Where it has none, its backticks stay.
static TINTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
pub struct Look {
    pub color: bool,
    pub attrs: bool,
    pub ascii: bool,
}

impl Look {
    pub fn detect(tty: bool) -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let dumb = var("TERM").is_none_or(|t| t == "dumb");
        let locale = var("LC_ALL").or_else(|| var("LC_CTYPE")).or_else(|| var("LANG"));
        let utf8 = locale.is_none_or(|l| l.to_lowercase().replace('-', "").contains("utf8"));
        let color = tty && !dumb && var("NO_COLOR").is_none();
        TINTED.store(color, Ordering::Relaxed);
        Self { color, attrs: tty && !dumb, ascii: var("SKEIN_ASCII").is_some() || !utf8 }
    }

    fn pixel(&self, top: u8, bottom: u8) -> String {
        if self.color && self.attrs && !self.ascii {
            return match (top, bottom) {
                (0, 0) => " ".into(),
                (t, 0) => format!("\x1b[38;5;{t}m▀\x1b[0m"),
                (0, b) => format!("\x1b[38;5;{b}m▄\x1b[0m"),
                (t, b) if t == b => format!("\x1b[38;5;{t}m█\x1b[0m"),
                (t, b) => format!("\x1b[38;5;{t};48;5;{b}m▀\x1b[0m"),
            };
        }
        // Without colour she is a silhouette, and eyes are holes in it.
        let on = |p: u8| !matches!(p, 0 | 130 | 234 | 235);
        match (on(top), on(bottom), self.ascii) {
            (false, false, _) => " ",
            (true, true, false) => "█",
            (true, false, false) => "▀",
            (false, true, false) => "▄",
            (true, true, true) => "#",
            (true, false, true) => "\"",
            (false, true, true) => ",",
        }
        .into()
    }

    pub fn paint(&self, row: &Row) -> String {
        let mut out = String::new();
        for (s, text) in row {
            if let S::Pixel(top, bottom) = *s {
                out += &self.pixel(top, bottom);
                continue;
            }
            // The last guard: whatever got this far cannot steer the terminal or start a line.
            let text = if text.chars().any(harmful) { one_line(text) } else { text.clone() };
            let text = if self.ascii { ascii(&text) } else { text };
            let yarn = |n: &u8| YARN[*n as usize % YARN.len()];
            let code = match s {
                S::Yarn(n) if self.color => &format!("38;5;{}", yarn(n)),
                S::YarnBold(n) if self.color => &format!("1;38;5;{}", yarn(n)),
                S::Link(n) if self.color => &format!("4;38;5;{}", yarn(n)),
                S::Link(_) => "4",
                S::Yarn(_) => "",
                S::YarnBold(_) => "1",
                S::Plain | S::Pixel(..) => "",
                S::Dim => "2",
                S::Bold => "1",
                S::Italic => "3",
                S::Code if self.color => CODE,
                S::Code => "",
                // Legible on white too: 208, the usual orange, is 2.4 to 1 there.
                S::Need if self.color => "1;38;5;166",
                S::Need => "1",
                S::Bad if self.color => "31",
                S::Good if self.color => "32",
                S::Bad | S::Good => "",
                S::Here => "7",
                S::Found => "1;4",
            };
            if code.is_empty() || !self.attrs {
                out += &text;
            } else {
                out += &format!("\x1b[{code}m{text}\x1b[0m");
            }
        }
        out
    }
}

/// The same in ASCII, in exactly as many columns: rows are measured before this.
fn ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (g, w) in clusters(text) {
        let mut chars = g.chars();
        let c = chars.next().unwrap_or(' ');
        // Content in other scripts is kept: it is the owner's text, not our drawing.
        if g.is_ascii() || c.is_alphabetic() {
            out += g;
            continue;
        }
        let mark = match c {
            '─' | '━' | '–' | '−' | '╵' => '-',
            '┄' | '·' => '.',
            '│' | '┃' | '╷' => '|',
            '╴' => '/',
            '╶' => '\\',
            '←' | '≤' => '<',
            '●' => '*',
            '○' => 'o',
            '×' => 'x',
            '✓' | '↓' => 'v',
            '›' | '→' | '≥' => '>',
            '↑' => '^',
            '…' => '~',
            _ => '?',
        };
        out.extend(std::iter::repeat_n(mark, w));
    }
    out
}

/// Made harmless before it is measured, since a replacement can be wider than what it replaces.
fn harmless(mut row: Row) -> Row {
    for (_, t) in row.iter_mut().filter(|x| x.1.chars().any(harmful)) {
        *t = one_line(t);
    }
    row
}

/// Characters that move the cursor, change colours, hide themselves or reorder a line.
fn harmful(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// Text from a model, a program or a file, made harmless: it cannot move the cursor, change
/// colours, hide itself or reorder a line.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push(c),
            '\t' => out += "    ",
            '\r' => {}
            c if harmful(c) => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

pub fn one_line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Pieces that must stay together, with the columns each takes.
pub fn clusters(text: &str) -> impl DoubleEndedIterator<Item = (&str, usize)> {
    text.graphemes(true).map(|g| (g, g.width()))
}

pub fn width(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.width()
}

/// How many slips of the finger lie between two words: a letter too many, too few or wrong, or
/// two neighbours the wrong way round.
pub fn slips(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                (d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1])).min(d[i - 1][j] + 1).min(d[i][j - 1] + 1)
            };
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

pub fn row_width(row: &Row) -> usize {
    row.iter().map(|(_, t)| width(t)).sum()
}

/// Shortens a label and says so. Never used for text the owner is asked to agree to.
pub fn cut(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    let (mut out, mut w) = (String::new(), 0);
    for (g, n) in clusters(text) {
        if w + n + 1 > max {
            break;
        }
        out += g;
        w += n;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// The end of it, as of a path.
pub fn cut_front(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    let mut from = text.char_indices().map(|(i, _)| i).skip(1);
    let rest = from.find(|&i| width(&text[i..]) < max).map_or("", |i| &text[i..]);
    format!("…{rest}")
}

/// The last guard before the screen: a row that is too long would push everything below it down.
/// A row that is wider than the screen, as rows that are not. The terminal must never break one by
/// itself: what follows would begin in column 1, where only Skein's own marks stand, and would take
/// rows nobody counted.
pub fn within(row: Row, max: usize) -> Vec<Row> {
    let row = harmless(row);
    if row_width(&row) <= max {
        return vec![row];
    }
    let mut out = wrap_row(&row, max.saturating_sub(2));
    for r in out.iter_mut().skip(1) {
        r.insert(0, (S::Plain, "  ".into()));
    }
    out
}

pub fn fit(row: &Row, max: usize) -> Row {
    let row = harmless(row.clone());
    if row_width(&row) <= max {
        return row;
    }
    let (mut out, mut left) = (Row::new(), max);
    for (s, t) in row {
        let c = cut(&t, left);
        left -= width(&c);
        out.push((s, c));
        if left == 0 {
            break;
        }
    }
    out
}

pub fn pad(text: &str, to: usize) -> String {
    let t = cut(text, to);
    let gap = to.saturating_sub(width(&t));
    t + &" ".repeat(gap)
}

/// Wraps styled text at words. A word may change style inside and still stays in one piece. One
/// longer than the line is broken, never dropped.
pub fn wrap_row(row: &Row, max: usize) -> Vec<Row> {
    let max = max.max(4);
    let add = |line: &mut Row, s: S, t: &str| match line.last_mut() {
        Some((ls, lt)) if *ls == s => lt.push_str(t),
        _ => line.push((s, t.to_string())),
    };
    // Runs of spaces and runs of anything else, across the borders between styles.
    let mut words: Vec<(bool, Row)> = Vec::new();
    for (s, text) in row {
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let space = rest.starts_with(' ');
            let end = rest.find(|c| (c == ' ') != space).unwrap_or(rest.len());
            match words.last_mut() {
                Some((sp, w)) if *sp == space => add(w, *s, &rest[..end]),
                _ => words.push((space, vec![(*s, rest[..end].to_string())])),
            }
            rest = &rest[end..];
        }
    }
    let (mut out, mut line, mut w): (Vec<Row>, Row, usize) = (Vec::new(), Vec::new(), 0);
    for (space, word) in words {
        let n = row_width(&word);
        if w + n <= max {
            word.iter().for_each(|(s, t)| add(&mut line, *s, t));
            w += n;
        } else if space {
            out.push(std::mem::take(&mut line));
            w = 0;
        } else {
            if w > 0 && n <= max {
                trim_end(&mut line);
                out.push(std::mem::take(&mut line));
                w = 0;
            }
            let all: Vec<(S, &str, usize)> =
                word.iter().flat_map(|(s, t)| clusters(t).map(|(g, gw)| (*s, g, gw))).collect();
            let mut rest = all.as_slice();
            while !rest.is_empty() {
                let mut room = max - w;
                let fits = rest
                    .iter()
                    .take_while(|c| {
                        c.2 <= room && {
                            room -= c.2;
                            true
                        }
                    })
                    .count();
                // Rather after a mark in its last third than in the middle of a name.
                let mark = |c: &(S, &str, usize)| "/.,:;(=&?|".contains(c.1);
                let at = rest[..fits].iter().rposition(mark).map_or(0, |i| i + 1);
                let take = if fits < rest.len() && at > fits * 2 / 3 { at } else { fits.max(usize::from(w == 0)) };
                rest[..take].iter().for_each(|(s, g, gw)| {
                    add(&mut line, *s, g);
                    w += gw;
                });
                rest = &rest[take..];
                if !rest.is_empty() {
                    out.push(std::mem::take(&mut line));
                    w = 0;
                }
            }
        }
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

fn trim_end(line: &mut Row) {
    if let Some((_, t)) = line.last_mut() {
        t.truncate(t.trim_end().len());
    }
}

/// Bold is shown as bold, without its stars. Code has a colour or, where there is none, keeps its
/// backticks, dimmed. A mark without its partner is ordinary text, and `/copy` gives back
/// everything as it was written.
pub fn inline(text: &str, base: S) -> Row {
    let mut out: Row = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(['*', '`', '[']) {
        if rest[i..].starts_with('[') {
            // A link: its words, and where it leads unless they say that already.
            let link = rest[i + 1..].split_once("](").and_then(|(words, on)| {
                let (to, on) = on.split_once(')')?;
                let whole = !words.is_empty() && !words.contains(['[', ']', '\n']) && !to.contains(char::is_whitespace);
                (whole && to.contains(['/', '.', '#'])).then_some((words, to, on))
            });
            let Some((words, to, on)) = link else {
                out.push((base, rest[..=i].to_string()));
                rest = &rest[i + 1..];
                continue;
            };
            out.push((base, rest[..i].to_string()));
            out.extend(inline(words, base));
            if !words.contains(to) {
                out.push((S::Dim, format!(" ({to})")));
            }
            rest = on;
            continue;
        }
        // A single star counts only where a word begins and another ends: `2 * 3` is arithmetic.
        let single = rest[i..].starts_with('*')
            && rest[i + 1..].starts_with(char::is_alphanumeric)
            && !rest[..i].ends_with(char::is_alphanumeric);
        let mark = if rest[i..].starts_with("**") {
            "**"
        } else if rest[i..].starts_with('`') {
            "`"
        } else if single {
            "*"
        } else {
            ""
        };
        let inner = &rest[i + mark.len()..];
        let end = if mark.is_empty() {
            None
        } else {
            inner.find(mark).filter(|&e| e > 0 && (mark != "*" || !inner[..e].ends_with(' ')))
        };
        match end {
            Some(e) => {
                out.push((base, rest[..i].to_string()));
                if mark == "`" && TINTED.load(Ordering::Relaxed) {
                    out.push((S::Code, inner[..e].to_string()));
                } else if mark == "`" {
                    out.extend([(S::Dim, "`".to_string()), (base, inner[..e].to_string()), (S::Dim, "`".to_string())]);
                } else {
                    // Code inside bold keeps its marks.
                    out.extend(inline(&inner[..e], if mark == "*" { S::Italic } else { S::Bold }));
                }
                rest = &inner[e + mark.len()..];
            }
            None => {
                let next = i + rest[i..].chars().take(mark.len().max(1)).map(char::len_utf8).sum::<usize>();
                out.push((base, rest[..next].to_string()));
                rest = &rest[next..];
            }
        }
    }
    out.push((base, rest.to_string()));
    out.retain(|x| !x.1.is_empty());
    out
}

/// Prose with light Markdown: headings, lists, quotes, code blocks and tables stay readable.
pub fn prose(text: &str, base: S, indent: usize, max: usize) -> Vec<Row> {
    prose_and_code(text, base, indent, max, max)
}

/// The same, with more room for code and tables, which suffer from being wrapped.
pub fn prose_and_code(text: &str, base: S, indent: usize, max: usize, code_max: usize) -> Vec<Row> {
    let mut out = Vec::new();
    let mut code = false;
    let (mut diff, mut hash) = (false, false);
    let room = max.saturating_sub(indent).max(8);
    let text = clean(text);
    let mut lines = text.lines().peekable();
    while let Some(raw) = lines.next() {
        let trimmed = raw.trim_start();
        if !code && trimmed.starts_with('|') {
            let mut t = vec![cells(trimmed)];
            while let Some(l) = lines.next_if(|l| l.trim_start().starts_with('|')) {
                t.push(cells(l.trim_start()));
            }
            for r in table(t, base, code_max.saturating_sub(indent).max(room)) {
                let mut line = vec![(S::Plain, " ".repeat(indent))];
                line.extend(r);
                out.push(line);
            }
            continue;
        }
        if let Some(lang) = trimmed.strip_prefix("```") {
            code = !code;
            diff = lang.starts_with("diff");
            let word = lang.trim();
            hash = ["sh", "bash", "zsh", "python", "py", "toml", "yaml", "yml", "ruby", "rb", "make", "perl"]
                .contains(&word);
            continue;
        }
        let lead = raw.len() - trimmed.len();
        if code {
            let style = match raw.as_bytes().first() {
                Some(b'+') if diff => S::Good,
                Some(b'-') if diff => S::Bad,
                _ if trimmed.starts_with("//") || (hash && trimmed.starts_with('#')) => S::Dim,
                _ => S::Plain,
            };
            let room = code_max.saturating_sub(indent + 2).max(8);
            // What does not fit goes on under its own beginning.
            let lead = lead.min(room / 2);
            let hang = if lead + width(trimmed) > room { 2 } else { 0 };
            let whole = vec![(style, trimmed.to_string())];
            for (i, r) in wrap_row(&whole, room - lead - hang).into_iter().enumerate() {
                let mut line = vec![(S::Plain, " ".repeat(indent + 2 + lead + if i > 0 { hang } else { 0 }))];
                line.extend(r);
                out.push(line);
            }
            continue;
        }
        if let Some(quoted) = trimmed.strip_prefix('>') {
            for r in wrap_row(&inline(quoted.trim_start(), base), room.saturating_sub(2)) {
                out.push([vec![(S::Plain, " ".repeat(indent)), (S::Dim, "│ ".into())], r].concat());
            }
            continue;
        }
        let (hang, row) = if trimmed.is_empty() {
            (0, Row::new())
        } else if trimmed.len() > 2 && ['-', '*', '_'].iter().any(|c| trimmed.trim_end().chars().all(|x| x == *c)) {
            (0, vec![(S::Dim, "───".into())])
        } else if trimmed.starts_with('#') {
            (0, vec![(S::Bold, trimmed.trim_start_matches('#').trim().replace("**", ""))])
        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            let mut r = vec![(S::Plain, raw[..lead + 2].to_string())];
            r.extend(inline(&trimmed[2..], base));
            (lead + 2, r)
        } else {
            let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
            let listed = digits > 0 && trimmed[digits..].starts_with(". ");
            (if listed { lead + digits + 2 } else { lead }, inline(raw, base))
        };
        for (i, r) in wrap_row(&row, room.saturating_sub(hang.min(room / 2))).into_iter().enumerate() {
            let by = indent + if i > 0 { hang.min(room / 2) } else { 0 };
            let mut line = vec![(S::Plain, " ".repeat(by))];
            line.extend(r);
            out.push(line);
        }
    }
    out
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim().trim_start_matches('|');
    let line = line.strip_suffix('|').unwrap_or(line);
    line.replace("\\|", "\u{1}").split('|').map(|c| c.trim().replace('\u{1}', "|")).collect()
}

/// Columns if they fit, the widest of them wrapped where they must be. Otherwise one block for each
/// row, so that a narrow terminal loses nothing.
fn table(mut t: Vec<Vec<String>>, base: S, room: usize) -> Vec<Row> {
    let rule = |r: &Vec<String>| r.iter().all(|c| !c.is_empty() && c.chars().all(|x| matches!(x, '-' | ':' | ' ')));
    let headed = t.len() > 1 && rule(&t[1]);
    t.retain(|r| !rule(r));
    let n = t.iter().map(Vec::len).max().unwrap_or(0);
    let seen = |c: &str| row_width(&inline(c, base));
    let mut wide: Vec<usize> =
        (0..n).map(|i| t.iter().filter_map(|r| r.get(i)).map(|c| seen(c)).max().unwrap_or(0)).collect();
    // No column gets so narrow that it breaks an ordinary word, or that it is hard to read.
    let least = |i: usize| {
        let word = |c: &String| inline(c, base).iter().flat_map(|x| x.1.split_whitespace()).map(width).max();
        t.iter().filter_map(|r| r.get(i)).filter_map(word).max().unwrap_or(0).clamp(wide[i].min(14), wide[i].min(28))
    };
    let least: Vec<usize> = (0..n).map(least).collect();
    let gaps = 2 * n.saturating_sub(1);
    while wide.iter().sum::<usize>() + gaps > room {
        let Some(i) = (0..n).filter(|&i| wide[i] > least[i]).max_by_key(|&i| wide[i]) else { break };
        wide[i] -= 1;
    }
    let mut out: Vec<Row> = Vec::new();
    if n > 0 && wide.iter().sum::<usize>() + gaps <= room {
        for (i, r) in t.iter().enumerate() {
            let s = if headed && i == 0 { S::Bold } else { base };
            let cell = |j: usize| wrap_row(&inline(r.get(j).map_or("", String::as_str), s), wide[j]);
            let cells: Vec<Vec<Row>> = (0..n).map(cell).collect();
            for k in 0..cells.iter().map(Vec::len).max().unwrap_or(0) {
                let (mut row, mut gap) = (Row::new(), 0);
                for (c, w) in cells.iter().zip(&wide) {
                    let Some(l) = c.get(k).filter(|l| row_width(l) > 0) else {
                        gap += w + 2;
                        continue;
                    };
                    if gap > 0 {
                        row.push((S::Plain, " ".repeat(gap)));
                    }
                    row.extend(l.iter().cloned());
                    gap = (w + 2).saturating_sub(row_width(l));
                }
                out.push(row);
            }
        }
        return out;
    }
    // A table can have nothing but rules.
    let head = if headed && !t.is_empty() { t.remove(0) } else { Vec::new() };
    for r in &t {
        for (j, c) in r.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
            let label = head.get(j).filter(|h| j > 0 && !h.is_empty() && n > 2).map(|h| format!("{h}: "));
            let mut row = vec![(S::Dim, label.unwrap_or_default())];
            row.extend(inline(c, if j == 0 { S::Bold } else { base }));
            let by = if j == 0 { 0 } else { 2 };
            for l in wrap_row(&row, room - by) {
                let mut whole = vec![(S::Plain, " ".repeat(by))];
                whole.extend(l);
                out.push(whole);
            }
        }
    }
    out
}

/// The part of a reply under way whose rows will not change any more. A table is not settled
/// until something follows it: its columns still move. Nor are empty lines, which may be the end.
pub fn settled(t: &str) -> &str {
    let last = |end: usize| t[..end].rfind('\n').map_or(0, |i| i + 1);
    let mut end = t.rfind('\n').unwrap_or(0);
    while end > 0 && (t[last(end)..end].trim_start().starts_with('|') || t[last(end)..end].trim().is_empty()) {
        end = last(end).saturating_sub(1);
    }
    &t[..end]
}

/// A label on the left, a value on the right. If both do not fit, the value goes below.
pub fn spread(left: Row, right: Row, max: usize) -> Vec<Row> {
    let (l, r) = (row_width(&left), row_width(&right));
    if r == 0 {
        return vec![left];
    }
    if l + 2 + r <= max {
        let mut row = left;
        row.push((S::Plain, " ".repeat(max - l - r)));
        row.extend(right);
        return vec![row];
    }
    // Under it, and still at the right if there is room.
    let mut below = vec![(S::Plain, " ".repeat(max.saturating_sub(r).max(4)))];
    below.extend(right);
    vec![left, below]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_may_still_change_is_not_settled() {
        for (t, whole) in [
            ("one", ""),
            ("one\n", "one"),
            ("one\n\n\n", "one"),
            ("one\n\ntwo\nth", "one\n\ntwo"),
            ("one\n| a |\n|---|\n", "one"),
            ("| a |\n|---|\n\nx", ""),
            ("| a |\n|---|\n\nx\n", "| a |\n|---|\n\nx"),
            ("\n\n", ""),
        ] {
            assert_eq!(settled(t), whole, "{t:?}");
        }
    }

    #[test]
    fn a_table_keeps_its_columns_where_one_has_no_place_to_break() {
        for long in ["这".repeat(75), format!("https://example.com/{}", "a".repeat(90))] {
            let text = format!("| What | Where |\n|---|---|\n| one | {long} |\n");
            let rows: Vec<String> =
                prose(&text, S::Plain, 2, 80).iter().map(|r| r.iter().map(|x| x.1.as_str()).collect()).collect();
            assert!(rows[0].starts_with("  What  Where"), "{rows:?}");
            assert!(rows.len() > 2 && rows.iter().all(|r| width(r) <= 80), "{rows:?}");
        }
    }
}
