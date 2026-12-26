//! Whose words a task is made of, before it goes to a helper that reads the web.
//!
//! What a helper is told can get out: to whoever answers for its model, and a little of it by the pages
//! it picks. So a word the lead has only seen in what commands printed, in what was piped in or in
//! what another helper told of files stays here, and the lead is told which. The owner lets it go by
//! writing it. This holds back what is copied, as a lead does without thinking of it. Common words pass, unless
//! several stand in a row as they do there, and so does what a lead says in other words or spells apart.

use crate::helpers;
use crate::journal::{Effect, Outcome, Record, Speaker, Thread};
use std::collections::HashSet;
use std::fs;

/// Words anybody could have. Those with a capital are mostly names, and left out.
const DICTIONARY: &str = "/usr/share/dict/words";
/// What it lacks, and what tells nobody anything.
const COMMON: &str = "ve ll re don doesn didn isn wasn aren weren hasn haven hadn couldn wouldn shouldn won ain \
    january february march april june july august september october november december monday tuesday wednesday \
    thursday friday saturday sunday english german french spanish italian dutch chinese japanese arabic russian \
    america american europe european api apis app apps async backend blog boolean browser bsd cli cpu css csv dns docs \
    email faq filename frontend freebsd ftp github gitlab google gpu gui html http https ide ios ip iphone java \
    javascript json jwt kb kernel linux localhost login mac macos malware markdown mb middleware metadata microsoft \
    mozilla mysql namespace nodejs npm oauth ok online openbsd openssl os pdf php plugin postgres postgresql python \
    ram readme repo rfc rust sandbox sdk sha256 sql sqlite ssd ssh stdin stdout sudo svg swift tcp timeout tls tokenizer \
    toml typescript udp ui unicode unix uri url urls usb username utf uuid ux vs web webpage website wifi wikipedia \
    windows workflow xml yaml zip";
/// From this length on a word is also looked for inside of others, and others in it.
const LONG: usize = 8;
/// So many words that stand in the same order there are a copy, however common each is.
const RUN: usize = 4;

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && !is_mark(c)).filter(|w| !w.is_empty())
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    split(text).map(str::to_lowercase)
}

/// What stands on the letter before it: the same word can be written with it or as one letter.
fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// Numbers in a row, as those of a card or a telephone, are one.
fn long_numbers(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut apart = 0;
    for c in text.chars() {
        match c.is_ascii_digit() {
            true => {
                if apart > 1 {
                    out.push(String::new());
                }
                out.last_mut().into_iter().for_each(|n| n.push(c));
                apart = 0;
            }
            false => apart += if c.is_alphabetic() { 2 } else { 1 },
        }
    }
    out
}

/// Whether a number says nothing: a round one, or a day.
fn is_plain(number: &str) -> bool {
    let day = number.len() == 8 && (number.starts_with("19") || number.starts_with("20"));
    number.len() <= 4 || number.trim_end_matches('0').len() <= 2 || day
}

/// What a lead had before it when it wrote its last words, besides the owner's words and what was public. `None`:
/// nothing, so what it wrote can hold nothing of that. This is what a search goes by: not how a task looks, but
/// what whoever wrote it could know. The words of its role and the names of its folders are left, and `private`
/// looks for those.
pub(crate) fn seen(t: &Thread) -> Option<&'static str> {
    let wrote = |r: &Record| matches!(r, Record::Receipt { outcome: Outcome::Model(_), .. });
    let until = t.records.iter().rposition(wrote).unwrap_or(t.records.len());
    let mut sends = "";
    t.records[..until].iter().find_map(|r| match r {
        Record::Say { by: Some(Speaker::Owner), piped: None, pictures, .. } if pictures.is_empty() => None,
        Record::Say { .. } => Some("what was piped in, a picture or words that may not be the user's"),
        Record::Undone { .. } => Some("which files were changed"),
        Record::Intent { id, effect: Effect::Tool(call) } if call.function.name == helpers::NAME => {
            sends = id;
            None
        }
        // Also a command that did not run may say what a file is called. A refusal to send says nothing new.
        Record::Receipt { id, outcome: Outcome::Tool(result), .. } if result.ran || id != sends => {
            let all = helpers::backs(&result.content);
            let public = !all.is_empty() && all.iter().all(|b| b.requests == 0 || b.outside);
            (!public).then_some("files, what commands printed, or what a helper brought from there")
        }
        _ => None,
    })
}

/// Whether these are the owner's own words, in a row and to the letter.
pub(crate) fn of_owner(t: &Thread, task: &str) -> bool {
    let plain = |s: &str| format!(" {} ", s.split_whitespace().collect::<Vec<_>>().join(" "));
    let task = plain(task);
    t.records
        .iter()
        .any(|r| matches!(r, Record::Say { text, by: Some(Speaker::Owner), .. } if plain(text).contains(&task)))
}

/// The words of this task that stand only in what is private, as the lead wrote them.
pub(crate) fn private(t: &Thread, task: &str) -> Vec<String> {
    // What nobody can see would only part a word.
    let task: &str = &task.chars().filter_map(crate::page::plain).collect::<String>();
    let mut own: HashSet<String> = HashSet::new();
    let (mut hidden, mut said) = (String::new(), String::new());
    let mut hide = |text: &str| {
        hidden.push_str(&text.to_lowercase());
        hidden.push('\n');
    };
    for r in &t.records {
        match r {
            Record::Say { text, by, piped, .. } => {
                match by {
                    None | Some(Speaker::Owner) => {
                        own.extend(words(text));
                        said.push_str(&format!("{text}\n"));
                    }
                    _ => hide(text),
                }
                piped.iter().for_each(|p| hide(p));
            }
            // The model is told these too.
            Record::Terms(t) => {
                [&t.folder].into_iter().chain(&t.system).chain(&t.reads).chain(&t.writes).for_each(|w| hide(w));
            }
            Record::Receipt { outcome: Outcome::Tool(result), .. } => match helpers::backs(&result.content) {
                all if all.is_empty() => {
                    // As it was printed, not as it is written down.
                    let v: serde_json::Value = serde_json::from_str(&result.content).unwrap_or_default();
                    hide(v["output"].as_str().unwrap_or(&result.content));
                }
                all => {
                    for b in all {
                        // Answers of those that reached the world are public, and of nobody else.
                        for text in [&b.answer, &b.unfinished].into_iter().flatten() {
                            if b.outside {
                                own.extend(words(text));
                                said.push_str(&format!("{text}\n"));
                            } else {
                                hide(text);
                            }
                        }
                    }
                }
            },
            _ => {}
        }
    }
    let all = fs::read_to_string(DICTIONARY).unwrap_or_default();
    let mut dictionary: HashSet<&str> = all.lines().filter(|w| !w.starts_with(char::is_uppercase)).collect();
    dictionary.extend(COMMON.split_whitespace());
    let is_common = |w: &str| forms(w).iter().any(|f| dictionary.contains(f.as_str()));
    let known: HashSet<String> = words(&hidden).collect();
    // Of these also what holds one of them is held back.
    let long: Vec<&String> = known.iter().filter(|w| w.len() >= LONG && !own.contains(*w) && !is_common(w)).collect();
    let all: Vec<&str> = split(task).collect();
    let low: Vec<String> = all.iter().map(|w| w.to_lowercase()).collect();
    let mut found: Vec<String> = Vec::new();
    let mut hold = |what: String| {
        if !found.iter().any(|f| f.eq_ignore_ascii_case(&what)) {
            found.push(what);
        }
    };
    for (i, w) in low.iter().enumerate() {
        // One taken apart. Two common words that also make one are no such thing.
        for n in 2..=4.min(low.len() - i) {
            let whole = low[i..i + n].concat();
            if whole.len() > 5
                && whole.contains(|c: char| c.is_ascii_digit())
                && whole.contains(char::is_alphabetic)
                && known.contains(&whole)
                && !own.contains(&whole)
            {
                hold(all[i..i + n].join(" "));
            }
        }
        let number = w.bytes().all(|b| b.is_ascii_digit());
        if w.chars().count() < 2 || number && is_plain(w) || own.contains(w) || is_common(w) {
            continue;
        }
        let inside = w.len() >= LONG && (hidden.contains(w.as_str()) || long.iter().any(|l| w.contains(*l)));
        // The same letter can be written in two ways, and only one of them would be found.
        if known.contains(w) || inside || w.contains(is_mark) {
            hold(all[i].to_string());
        }
    }
    let theirs: String = long_numbers(&hidden).join(" ");
    let his: String = long_numbers(&said).join(" ");
    for n in long_numbers(task).into_iter().filter(|n| !is_plain(n)) {
        if theirs.contains(&n) && !his.contains(&n) {
            hold(n);
        }
    }
    // The words of a sentence, a verse or a pass phrase: each is common, and the row of them is not.
    let line = |words: &mut dyn Iterator<Item = String>| {
        " ".to_string() + &words.filter(|w| w.len() > 3).collect::<Vec<_>>().join(" ") + " "
    };
    let (theirs, his) = (line(&mut words(&hidden)), line(&mut words(&said)));
    let of_task: Vec<&String> = low.iter().filter(|w| w.len() > 3).collect();
    let copied = |run: &&[&String]| {
        let run = format!(" {} ", run.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "));
        theirs.contains(&run) && !his.contains(&run)
    };
    if let Some(run) = of_task.windows(RUN).find(copied) {
        hold(run.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "));
    }
    found
}

/// A dictionary has a word in one form only.
fn forms(word: &str) -> Vec<String> {
    let mut out = vec![word.to_string()];
    for end in ["s", "es", "d", "ed", "ing", "er", "ly"] {
        if let Some(stem) = word.strip_suffix(end).filter(|s| s.len() > 1) {
            out.extend([stem.to_string(), format!("{stem}e")]);
            // As in `running`.
            let mut letters = stem.chars().rev();
            if letters.next().is_some_and(|l| letters.next() == Some(l)) {
                out.push(stem[..stem.len() - stem.chars().next_back().map_or(0, char::len_utf8)].to_string());
            }
        }
    }
    if let Some(stem) = word.strip_suffix("ies") {
        out.push(format!("{stem}y"));
    }
    out
}
