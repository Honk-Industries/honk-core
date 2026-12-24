//! The long conversation, and a stand-in that really looks at the source but cannot think.

use crate::search::{self, Hit};
use skein_app::{cited, code, view};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub enum Step {
    Read(String, String),
    Ran(String, String, u64, String),
    Steer(String),
    Stop(String),
    Route(String),
    Say(String),
}

pub struct Turn {
    pub minute: u64,
    pub words: String,
    pub steps: Vec<Step>,
}

pub fn afternoon() -> &'static [Turn] {
    static ALL: OnceLock<Vec<Turn>> = OnceLock::new();
    ALL.get_or_init(|| parse(include_str!("afternoon.txt")))
}

fn parse(text: &str) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    let finish = |open: &mut Option<(String, Vec<&str>)>, turns: &mut Vec<Turn>| {
        let Some((head, lines)) = open.take() else { return };
        let body = lines.join("\n").trim_matches('\n').to_string();
        let mut at = head.splitn(2, ' ');
        let (kind, rest) = (at.next().unwrap_or(""), at.next().unwrap_or(""));
        let part = |i: usize| rest.rsplitn(3, " | ").nth(i).unwrap_or("").to_string();
        let step = match kind {
            "===" => {
                return turns.push(Turn { minute: rest.trim().parse().unwrap_or(0), words: body, steps: Vec::new() })
            }
            "read" => rest.split_once(" | ").map(|(p, r)| Step::Read(p.into(), r.into())),
            "ran" => Some(Step::Ran(part(2), part(1), part(0).parse().unwrap_or(0), body)),
            "steer" => Some(Step::Steer(body)),
            "stop" => Some(Step::Stop(body)),
            "route" => Some(Step::Route(rest.into())),
            _ => Some(Step::Say(body)),
        };
        if let (Some(s), Some(t)) = (step, turns.last_mut()) {
            t.steps.push(s);
        }
    };
    for l in text.lines() {
        if l.starts_with("=== ") {
            finish(&mut open, &mut turns);
            open = Some((l.into(), Vec::new()));
        } else if let Some(head) = l.strip_prefix("--- ") {
            finish(&mut open, &mut turns);
            open = Some((head.into(), Vec::new()));
        } else if let Some((_, lines)) = &mut open {
            lines.push(l);
        }
    }
    finish(&mut open, &mut turns);
    turns
}

/// What the stand-in does with a question: the command it would run, what that found, the answer.
#[derive(Clone)]
pub struct Found {
    pub command: String,
    pub result: String,
    pub output: String,
    /// What it looked at more closely after that: places and their text.
    pub reads: Vec<(String, String)>,
    pub answer: String,
}

/// Nothing yet while the folder is still being read.
pub fn look(question: &str) -> Option<Found> {
    static SEEN: Mutex<Option<HashMap<String, Found>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if let Some(f) = seen.get(question) {
        return Some(f.clone());
    }
    if !code::ready() && code::refs(question).is_empty() {
        return None;
    }
    let f = find(question);
    seen.insert(question.to_string(), f.clone());
    Some(f)
}

fn find(question: &str) -> Found {
    if let Some(r) = code::refs(question).into_iter().next() {
        let lines = code::read(&r.path).unwrap_or_default();
        if r.line > lines.len() {
            let answer = format!("`{}` has {} lines, so there is no line {}.", r.path, lines.len(), r.line);
            return Found {
                command: String::new(),
                result: "no such line".into(),
                output: String::new(),
                reads: vec![(r.path, String::new())],
                answer,
            };
        }
        let (from, to) = (r.line.saturating_sub(3).max(1), r.end.saturating_add(3).min(lines.len()));
        let shown = lines[from - 1..to].join("\n");
        return Found {
            command: String::new(),
            result: format!("{} lines", to + 1 - from),
            output: String::new(),
            reads: vec![(format!("{}:{from}-{to}", r.path), shown.clone())],
            answer: format!(
                "You are asking about `{}:{}`. Around it:\n\n```\n{shown}\n```\n\nThat is as far as I go: I am a stand-in without a model. A real one would now answer your question, and you would still be one → away from the line.",
                r.path, r.line
            ),
        };
    }
    let words = search::words(question);
    let (hits, total, files) = search::search(&words);
    let command = format!("rg -n '{}'", if words.is_empty() { ".".into() } else { words.join("|") });
    let output = hits.iter().map(|h| format!("{}:{}:{}", h.path, h.line, h.text)).collect::<Vec<_>>().join("\n");
    let around = |h: &Hit| {
        let lines = code::read(&h.path).unwrap_or_default();
        let (from, to) = (h.line.saturating_sub(cited::REACH).max(1), (h.line + cited::REACH).min(lines.len()));
        (format!("{}:{from}-{to}", h.path), lines.get(from - 1..to).unwrap_or(&[]).join("\n"))
    };
    let reads = hits.iter().map(around).collect();
    let (read, skipped) = search::scope();
    let mut not = if skipped > 0 {
        format!(" I could not look into {}: too large, too many or unreadable.", view::plural(skipped, "file"))
    } else {
        String::new()
    };
    if !code::named() {
        not += " This folder also has more files than I listed.";
    }
    let answer = if hits.is_empty() {
        format!("I looked through {} here and found nothing about that.{not} I am a stand-in without a model, so searching is all I can do: ask me with words that occur in the source.", view::plural(read, "file"))
    } else {
        let list: Vec<String> =
            hits.iter().map(|h| format!("- `{}:{}` {}", h.path, h.line, search::plain(&h.text))).collect();
        format!(
            "I am a stand-in without a model, but I did look. These lines come closest to your question:\n\n{}\n\n{}Press → to open one of them. While you are looking at a line, what you type is about that line.",
            list.join("\n"),
            if not.is_empty() { String::new() } else { format!("{}\n\n", not.trim()) }
        )
    };
    Found { command, result: format!("{total} matches in {files} files"), output, reads, answer }
}
