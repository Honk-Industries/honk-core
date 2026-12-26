//! A page as text: what somebody would see of it, with its headings, tables and code. A page is written
//! by strangers, so nothing in it is run or fetched. Left out are scripts, styles, comments and what
//! the page itself hides; what only a style sheet hides cannot be told here.
//!
//! Taking HTML apart is `html5gum`'s work. What is here only decides how the parts look as text.

use crate::web::Links;
use html5gum::{State, Token, Tokenizer};
use std::collections::HashMap;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub title: Option<String>,
    pub text: String,
    /// What is around the part that the page itself calls its main one.
    pub rest: String,
    /// What stands for each link, by its number.
    pub labels: Vec<(usize, String)>,
    /// How many parts the page hides, by its own word.
    pub hidden: u32,
    /// Bytes of data in it that only its scripts would show.
    pub for_scripts: usize,
}

/// Around the number of a link. No page can write these itself.
pub const MARKS: [char; 2] = ['⟦', '⟧'];

/// Nobody sees these, but a model reads them. And nothing here may look like a number of Skein's.
pub(crate) fn plain(c: char) -> Option<char> {
    match c {
        '\n' | '\t' => Some(c),
        '⟦' => Some('['),
        '⟧' => Some(']'),
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' => None,
        '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' => None,
        '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}' => None,
        c if c.is_control() => None,
        c => Some(c),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Gap {
    #[default]
    None,
    Space,
    Line,
    Paragraph,
}

#[derive(Default)]
struct Out {
    text: String,
    /// What has to stand before the next word, and in front of it.
    gap: Gap,
    front: String,
    pre: usize,
    /// The tables around this place.
    tables: Vec<Table>,
    /// So many bytes were said again, because a cell reaches over several rows or columns.
    again: usize,
    lists: usize,
    /// Code has just begun. A line break there is not part of it.
    begins: bool,
    /// What stands higher or lower has just begun: a note at a number is no digit of it.
    raised: Option<char>,
    /// It was marked, so a digit after its end is one of another number.
    marked: bool,
    parted: bool,
}

#[derive(Default)]
struct Table {
    in_cell: bool,
    col: usize,
    /// The cell this stands in: where it began, and over how many rows and columns it reaches.
    cell: Option<(usize, usize, usize)>,
    /// What reaches down to the next rows: its column, how many of them, and what it says.
    down: Vec<(usize, usize, String)>,
}

/// So many bytes a page can have said again, or a small one could be made to fill the memory.
const MOST_AGAIN: usize = 200_000;

impl Out {
    fn in_cell(&self) -> bool {
        self.tables.last().is_some_and(|t| t.in_cell)
    }

    fn row(&mut self) {
        self.end_cell();
        if self.tables.last().is_some_and(|t| t.col > 0) {
            self.reach_down();
        }
        self.tables.last_mut().into_iter().for_each(|t| (t.in_cell, t.col) = (false, 0));
        self.front.clear();
        self.apart(Gap::Line);
    }

    fn next_cell(&mut self) {
        let Some(t) = self.tables.last_mut() else { return };
        let first = !std::mem::replace(&mut t.in_cell, true);
        self.gap = self.gap.max(if first { Gap::Line } else { Gap::Space });
        self.front.push_str("| ");
    }

    /// A cell that belongs to several rows or columns stands in each of them. Otherwise what is right of it
    /// would seem to belong to another column, and a row found by itself would not say what it is about.
    fn say_again(&mut self, words: &str) {
        self.next_cell();
        self.again += words.len() + 3;
        if !words.is_empty() && self.again < MOST_AGAIN {
            self.settle();
            self.text.push_str(words);
        }
    }

    fn reach_down(&mut self) {
        while self.again < MOST_AGAIN {
            let Some(t) = self.tables.last_mut() else { return };
            let Some(at) = t.down.iter().position(|d| d.0 == t.col) else { return };
            t.col += 1;
            t.down[at].1 -= 1;
            let words = if t.down[at].1 == 0 { t.down.swap_remove(at).2 } else { t.down[at].2.clone() };
            self.say_again(&words);
        }
    }

    fn begin_cell(&mut self, rows: usize, cols: usize) {
        self.end_cell();
        self.reach_down();
        self.next_cell();
        let at = self.text.len();
        self.tables.last_mut().into_iter().for_each(|t| t.cell = Some((at, rows.clamp(1, 200), cols.clamp(1, 20))));
    }

    fn end_cell(&mut self) {
        let Some(t) = self.tables.last_mut() else { return };
        let Some((from, rows, cols)) = t.cell.take() else { return };
        let col = t.col;
        t.col += cols;
        if rows == 1 && cols == 1 {
            return;
        }
        let said = self.text.get(from..).unwrap_or("").trim().trim_start_matches("| ");
        // What is long is not said twice, only that it goes on.
        let said = if said.len() > 80 || said.contains('\n') { "″".to_string() } else { said.to_string() };
        if rows > 1 && t.down.len() + cols <= 40 {
            t.down.extend((col..col + cols).map(|c| (c, rows - 1, said.clone())));
        }
        // One that begins a row and goes on is a heading of it.
        for _ in 1..if col == 0 { 1 } else { cols } {
            self.say_again(&said);
        }
    }

    fn apart(&mut self, by: Gap) {
        if !self.front.is_empty() && self.gap != Gap::None {
            // The first block in an item or a cell begins where that does.
            return;
        }
        let in_cell = self.in_cell();
        self.gap = self.gap.max(if in_cell { Gap::Space } else { by });
    }

    fn settle(&mut self) {
        let gap = std::mem::take(&mut self.gap);
        if !self.text.is_empty() {
            self.text.push_str(match gap {
                Gap::None => "",
                Gap::Space => " ",
                Gap::Line => "\n",
                Gap::Paragraph => "\n\n",
            });
        }
        self.text.push_str(&std::mem::take(&mut self.front));
    }

    fn say(&mut self, words: &str) {
        for c in words.chars().filter_map(plain) {
            if std::mem::take(&mut self.begins) && c == '\n' {
                continue;
            }
            if self.pre == 0 && c.is_whitespace() {
                self.gap = self.gap.max(Gap::Space);
            } else {
                if self.gap != Gap::None || !self.front.is_empty() {
                    self.settle();
                }
                if std::mem::take(&mut self.parted) && c.is_ascii_digit() {
                    self.text.push(' ');
                }
                if let Some(mark) = self.raised.take() {
                    let last = self.text.chars().next_back();
                    let is_part = c.is_alphanumeric() || mark == '^' && "+-−".contains(c);
                    if is_part && last.is_some_and(|l| l.is_ascii_digit() || mark == '^' && l.is_alphanumeric()) {
                        self.text.push(mark);
                        self.marked = true;
                    }
                }
                self.text.push(c);
            }
        }
    }
}

/// Whether an element hides itself, by its own word and not by a style sheet.
fn is_hidden(name: &str, attr: &dyn Fn(&str) -> Option<String>) -> bool {
    let styled = |s: String| {
        s.to_ascii_lowercase().split(';').filter_map(|p| p.split_once(':')).any(|(k, v)| {
            let v = v.trim().trim_end_matches("!important").trim();
            let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            match k.trim() {
                "display" => v == "none",
                "visibility" => v == "hidden" || v == "collapse",
                "opacity" | "font-size" => digits.parse::<f32>().is_ok_and(|n| n == 0.0),
                _ => false,
            }
        })
    };
    attr("hidden").is_some() || attr("style").is_some_and(styled) || (name == "dialog" && attr("open").is_none())
}

/// Parts of a formula whose order says how they belong together. In a row they would say something else:
/// one half would be twelve.
const MATH: [&str; 11] =
    ["mfrac", "mover", "mroot", "msqrt", "msub", "msubsup", "msup", "munder", "munderover", "mmultiscripts", "mtable"];

/// Nothing stands in these, so they do not end either.
const EMPTY: [&str; 14] =
    ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
/// Nothing in these is for reading.
const SKIPPED: [&str; 20] = [
    "annotation",
    "annotation-xml",
    "script",
    "style",
    "textarea",
    "iframe",
    "xmp",
    "noembed",
    "noframes",
    "svg",
    "template",
    "select",
    "datalist",
    "object",
    "video",
    "audio",
    "canvas",
    "map",
    "applet",
    "plaintext",
];
/// The next one of its kind ends the one before.
const OPEN_ENDED: [&str; 10] = ["p", "li", "td", "th", "tr", "dt", "dd", "option", "tbody", "thead"];
const BLOCKS: [&str; 32] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "legend",
    "main",
    "nav",
    "ol",
    "p",
    "section",
    "summary",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
    "ul",
    "caption",
    "hgroup",
];

struct Render<'a> {
    links: &'a mut Links,
    out: Out,
    done: Text,
    /// What is open in an element that is left out, that one first.
    skipped: Vec<String>,
    /// How many of each of the `BLOCKS` are open around it.
    around: [u32; BLOCKS.len()],
    in_title: bool,
    in_math: bool,
    /// The link this stands in, and where that began.
    link: Option<(String, usize)>,
    /// The place of what the page calls its main part.
    main: (Option<usize>, Option<usize>),
}

impl<'a> Render<'a> {
    fn new(links: &'a mut Links) -> Self {
        let (out, done) = (Out::default(), Text::default());
        Self {
            links,
            out,
            done,
            skipped: Vec::new(),
            around: [0; BLOCKS.len()],
            in_title: false,
            in_math: false,
            link: None,
            main: (None, None),
        }
    }

    fn say(&mut self, words: &str) {
        if self.in_title {
            self.done.title.get_or_insert_default().extend(words.chars().filter_map(plain));
        } else if self.skipped.is_empty() {
            self.out.say(words);
        }
    }

    /// Whether a tag still belongs to what is left out.
    fn swallows(&mut self, name: &str, closes: bool) -> bool {
        let open = &mut self.skipped;
        let Some(first) = open.first() else { return false };
        if closes {
            let last = open.iter().rposition(|n| n == name);
            // Without its own end it ends with what is around it. An end that nothing began is nothing.
            let around = BLOCKS.iter().position(|b| *b == name).is_some_and(|i| self.around[i] > 0);
            let ends = last.is_none() && around && (name != "p" || !BLOCKS.contains(&first.as_str()));
            open.truncate(if ends { 0 } else { last.unwrap_or(open.len()) });
            return !ends;
        }
        if EMPTY.contains(&name) {
            return true;
        }
        let ends = |last: &String| OPEN_ENDED.contains(&name) && last == name || last == "p" && BLOCKS.contains(&name);
        if open.last().is_some_and(ends) {
            open.pop();
            if open.is_empty() {
                return false;
            }
        }
        // Nobody nests deeper in earnest. What is not counted ends with what is around it.
        if open.len() < 512 {
            open.push(name.to_string());
        }
        true
    }

    fn end_link(&mut self) {
        let Some((href, from)) = self.link.take() else { return };
        let label = self.out.text.get(from..).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            return;
        }
        let Some(n) = self.links.number(&href) else { return };
        if self.out.pre == 0 {
            self.out.text.push_str(&format!("{}{n}{}", MARKS[0], MARKS[1]));
        }
        self.done.labels.push((n, label));
    }

    fn open(&mut self, name: &str, attr: &dyn Fn(&str) -> Option<String>) {
        if self.swallows(name, false) {
            return;
        }
        if name == "math" {
            // Its own short form says more than its parts in a row.
            if let Some(short) = attr("alttext").filter(|_| attr("hidden").is_none()) {
                self.out.say(&format!(" {short} "));
                self.skipped.push(name.to_string());
                return;
            }
            self.in_math = true;
        }
        let hides = is_hidden(name, attr);
        if (hides || SKIPPED.contains(&name)) && !EMPTY.contains(&name) {
            self.done.hidden += u32::from(hides);
            self.skipped.push(name.to_string());
            return;
        }
        if let Some(i) = BLOCKS.iter().position(|b| *b == name) {
            self.around[i] += 1;
        }
        let out = &mut self.out;
        match name {
            "title" => self.in_title = self.done.title.is_none(),
            "base" => attr("href").iter().for_each(|h| self.links.based_on(h)),
            "a" => {
                // One in another is none.
                self.end_link();
                self.link = attr("href").map(|h| (h, self.out.text.len()));
            }
            "br" if out.pre > 0 => out.say("\n"),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !out.in_cell() => {
                out.apart(Gap::Paragraph);
                out.front = "#".repeat(usize::from(name.as_bytes()[1] - b'0')) + " ";
            }
            "pre" | "listing" => {
                out.apart(Gap::Line);
                out.pre += 1;
                if out.pre == 1 {
                    out.front.push_str("```\n");
                    out.begins = true;
                }
            }
            // What no longer holds has to look like it.
            "del" | "s" | "strike" if out.pre == 0 => out.front.push_str("~~"),
            "sup" => out.raised = Some('^'),
            "sub" => out.raised = Some('_'),
            "table" => {
                out.apart(Gap::Paragraph);
                out.tables.push(Table::default());
            }
            "tr" => out.row(),
            "td" | "th" => {
                let span = |n: &str| attr(n).and_then(|v| v.trim().parse().ok()).unwrap_or(1);
                out.begin_cell(span("rowspan"), span("colspan"));
            }
            "ul" | "ol" => {
                out.lists += 1;
                out.apart(Gap::Line);
            }
            "li" if out.in_cell() => {
                out.apart(Gap::Space);
                out.front.push_str("- ");
            }
            "li" => {
                out.apart(Gap::Line);
                out.front = "  ".repeat(out.lists.saturating_sub(1).min(8)) + "- ";
            }
            "img" => {
                let alt = attr("alt").unwrap_or_default();
                let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
                if !alt.is_empty() {
                    out.say(&format!("[picture: {}]", alt.chars().take(300).collect::<String>()));
                }
            }
            "mn" | "mi" | "mo" | "mtext" if self.in_math => out.gap = out.gap.max(Gap::Space),
            _ if self.in_math && MATH.contains(&name) => out.say(&format!(" {}(", &name[1..])),
            "main" => {
                out.apart(Gap::Paragraph);
                self.main.0 = self.main.0.or(Some(out.text.len()));
            }
            _ => self.between(name),
        }
    }

    fn close(&mut self, name: &str) {
        if self.swallows(name, true) {
            return;
        }
        if let Some(i) = BLOCKS.iter().position(|b| *b == name) {
            self.around[i] = self.around[i].saturating_sub(1);
        }
        let out = &mut self.out;
        match name {
            "title" => self.in_title = false,
            "a" => self.end_link(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !out.in_cell() => {
                out.front.clear();
                out.apart(Gap::Paragraph);
            }
            "pre" | "listing" if out.pre > 0 => {
                out.pre -= 1;
                if out.pre == 0 {
                    if out.front.is_empty() {
                        let ends = out.text.trim_end_matches('\n').len();
                        out.text.truncate(ends);
                        out.text.push_str("\n```");
                    }
                    out.front.clear();
                    out.gap = Gap::Line;
                }
            }
            "del" | "s" | "strike" if out.pre == 0 => match out.front.ends_with("~~") {
                true => out.front.truncate(out.front.len() - 2),
                false => out.text.push_str("~~"),
            },
            "sup" | "sub" => {
                out.raised = None;
                out.parted = std::mem::take(&mut out.marked);
            }
            "math" => self.in_math = false,
            _ if self.in_math && MATH.contains(&name) => out.say(")"),
            "td" | "th" => out.end_cell(),
            "table" => {
                out.row();
                out.tables.pop();
                out.front.clear();
                out.apart(Gap::Paragraph);
            }
            "tr" => out.row(),
            "ul" | "ol" => {
                out.lists = out.lists.saturating_sub(1);
                out.apart(Gap::Line);
            }
            "main" => {
                self.main.1 = Some(out.text.len());
                out.apart(Gap::Paragraph);
            }
            _ => self.between(name),
        }
    }

    fn between(&mut self, name: &str) {
        match name {
            "p" | "blockquote" | "dl" | "details" | "figure" | "hr" => self.out.apart(Gap::Paragraph),
            "br" => self.out.apart(Gap::Line),
            _ if BLOCKS.contains(&name) => self.out.apart(Gap::Line),
            _ => {}
        }
    }

    fn end(mut self) -> Text {
        self.end_link();
        let (whole, mut done) = (self.out.text, self.done);
        let main = self.main.0.map(|from| from..self.main.1.unwrap_or(whole.len()).max(from));
        // A main part that says next to nothing is filled by a script.
        let says = |part: &str| part.trim().len() > 200 || part.trim().len() * 2 > whole.trim().len();
        match main.filter(|m| whole.get(m.clone()).is_some_and(says)) {
            Some(main) => {
                done.rest = [whole[..main.start].trim(), whole[main.end..].trim()].join("\n\n").trim().to_string();
                done.text = whole[main].trim().to_string();
            }
            None => done.text = whole.trim().to_string(),
        }
        let title = done.title.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "));
        done.title = title.filter(|t| !t.is_empty());
        done
    }
}

/// A page in HTML. Whoever would rather have another program read it puts that in the place of this one:
/// bytes that are here already go in, and what comes out has no numbers but those `links` gives.
pub fn html(page: &str, links: &mut Links) -> Text {
    // It reports each of these as a mistake, and a page made of nothing else would fill the memory.
    let sound = |c: &char| {
        let is_none = ('\u{fdd0}'..='\u{fdef}').contains(c) || *c as u32 & 0xfffe == 0xfffe;
        matches!(c, '\n' | '\t' | '\r') || !(c.is_control() || is_none)
    };
    let page: String = page.chars().filter(sound).collect();
    let mut parts = Tokenizer::new(&page);
    let mut render = Render::new(links);
    let mut is_data = false;
    while let Some(Ok(token)) = parts.next() {
        match token {
            Token::StartTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name);
                parts.set_state(match &*name {
                    "script" => State::ScriptData,
                    "title" | "textarea" => State::RcData,
                    "style" | "iframe" | "xmp" | "noembed" | "noframes" => State::RawText,
                    "plaintext" => State::PlainText,
                    _ => State::Data,
                });
                let attr = |n: &str| tag.attributes.get(n.as_bytes()).map(|v| String::from_utf8_lossy(v).into_owned());
                is_data = name == "script" && attr("type").is_some_and(|t| t.trim() == "application/json");
                render.open(&name, &attr);
            }
            Token::EndTag(tag) => {
                is_data = false;
                render.close(&String::from_utf8_lossy(&tag.name));
            }
            Token::String(words) if is_data => render.done.for_scripts += words.len(),
            Token::String(words) => render.say(&String::from_utf8_lossy(&words)),
            _ => {}
        }
    }
    render.end()
}

/// Text of any other kind stays as it is. Its links only get numbers.
pub fn other(page: &str, links: &mut Links) -> Text {
    let text: String = page.chars().filter_map(plain).collect();
    let mut labels = Vec::new();
    // A page can be made of nothing but beginnings of links, so none is looked at for long.
    let near = |from: usize, to: usize| {
        let from = (from..=to).find(|i| text.is_char_boundary(*i)).unwrap_or(to);
        let to = (from..=to).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(from);
        &text[from..to]
    };
    for (at, _) in text.match_indices("](").take(20_000) {
        let to = near(at + 2, text.len().min(at + 2002)).split([')', ' ', '\n']).next().unwrap_or("");
        let label = near(at.saturating_sub(200), at).rsplit(['[', '\n']).next().unwrap_or("");
        labels.extend(links.number(to).map(|n| (n, label.to_string())));
    }
    for address in crate::web::written(&text) {
        labels.extend(links.number(address.as_str()).map(|n| (n, String::new())));
    }
    Text { text: text.trim_end().to_string(), labels, ..Text::default() }
}

// ---- what of it is shown first ----

/// Its headings, each with its line, those of the highest ranks if there are many.
pub fn outline(text: &str) -> String {
    const MOST: usize = 40;
    let mut in_code = false;
    let mut all = Vec::new();
    for (i, line) in text.lines().enumerate() {
        in_code ^= line.starts_with("```");
        let rank = line.bytes().take_while(|b| *b == b'#').count();
        if !in_code && (1..=6).contains(&rank) && line.as_bytes().get(rank) == Some(&b' ') {
            all.push((i + 1, rank, line));
        }
    }
    let rank = (1..=6).rev().find(|r| all.iter().filter(|h| h.1 <= *r).count() <= MOST).unwrap_or(1);
    let shown: Vec<_> = all.iter().filter(|h| h.1 <= rank).take(MOST).collect();
    let mut out: Vec<String> = shown.iter().map(|(n, _, line)| format!("{n}: {}", cut(line, 120))).collect();
    if shown.len() < all.len() {
        out.push(format!("({} more: grep -n '^#')", all.len() - shown.len()));
    }
    out.join("\n")
}

fn cut(s: &str, most: usize) -> String {
    match s.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_string(),
    }
}

fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    const COMMON: [&str; 30] = [
        "the", "an", "of", "to", "is", "in", "on", "for", "and", "or", "what", "which", "how", "does", "do", "by",
        "when", "it", "be", "at", "with", "from", "not", "are", "that", "this", "as", "find", "page", "all",
    ];
    // Chinese, Japanese and Thai leave no space between words, so there each two signs are one.
    let is_dense = |c: char| matches!(c, '\u{e00}'..='\u{eff}' | '\u{2e80}'..='\u{9fff}' | '\u{20000}'..='\u{3ffff}');
    let all = s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(str::to_lowercase);
    all.filter(|w| !COMMON.contains(&w.as_str())).flat_map(move |w| match w.chars().any(is_dense) {
        true => {
            let signs: Vec<char> = w.chars().collect();
            signs.windows(2.min(signs.len())).map(|two| two.iter().collect()).collect()
        }
        false => vec![w],
    })
}

/// The parts that have most to do with these words, in their order and each line with its number, as
/// `grep -n` shows them. Counted, not understood: a rare word weighs more than a common one.
pub fn passages(text: &str, wanted: &str, room: usize) -> String {
    const PART: usize = 500;
    // A long line is several parts, or nothing else would fit.
    let mut pieces: Vec<(usize, &str)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some((at, _)) = rest.char_indices().nth(PART) {
            pieces.push((i + 1, &rest[..at]));
            rest = &rest[at..];
        }
        pieces.push((i + 1, rest));
    }
    let mut parts: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut size = PART;
    for piece in pieces.into_iter().filter(|p| !p.1.trim().is_empty()) {
        if size >= PART || piece.1.starts_with("# ") || piece.1.starts_with("## ") {
            parts.push(Vec::new());
            size = 0;
        }
        size += piece.1.len() + 1;
        parts.last_mut().into_iter().for_each(|p| p.push(piece));
    }
    let shown = |p: &[(usize, &str)]| p.iter().map(|(n, l)| format!("{n}: {l}\n")).collect::<String>();
    let whole: String = parts.iter().map(|p| shown(p)).collect();
    if whole.len() <= room {
        return whole.trim_end().to_string();
    }
    let counts = |p: &Vec<(usize, &str)>| {
        let mut c: HashMap<String, f64> = HashMap::new();
        p.iter().flat_map(|l| words(l.1)).for_each(|w| *c.entry(w).or_default() += 1.0);
        c
    };
    let counted: Vec<_> = parts.iter().map(counts).collect();
    let many = counted.len() as f64;
    let mean = counted.iter().map(|c| c.values().sum::<f64>()).sum::<f64>() / many;
    let mut wanted: Vec<String> = words(wanted).collect();
    wanted.sort();
    wanted.dedup();
    let weights: Vec<(String, f64)> = wanted
        .into_iter()
        .map(|w| {
            let has = counted.iter().filter(|c| c.contains_key(&w)).count() as f64;
            (w, (1.0 + (many - has + 0.5) / (has + 0.5)).ln())
        })
        .collect();
    let score = |c: &HashMap<String, f64>| -> f64 {
        let long = 1.2 * (0.25 + 0.75 * c.values().sum::<f64>() / mean.max(1.0));
        weights.iter().filter_map(|(w, weight)| c.get(w).map(|n| weight * n * 2.2 / (n + long))).sum()
    };
    let mut order: Vec<(usize, f64)> = counted.iter().map(score).enumerate().filter(|s| s.1 > 0.0).collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1));
    if order.is_empty() {
        // Nothing of it is there, so how it begins.
        order = (0..parts.len()).map(|i| (i, 0.0)).collect();
    }
    let (mut chosen, mut used) = (Vec::new(), 0);
    for (i, _) in order {
        let len = shown(&parts[i]).len();
        if used + len <= room {
            used += len;
            chosen.push(i);
        } else if used * 5 >= room * 4 {
            break;
        }
    }
    chosen.sort_unstable();
    let mut out = String::new();
    let mut last = None;
    for i in chosen {
        if last.is_some_and(|l| l + 1 != i) {
            out.push_str("…\n");
        }
        out.push_str(&shown(&parts[i]));
        last = Some(i);
    }
    out.trim_end().to_string()
}
