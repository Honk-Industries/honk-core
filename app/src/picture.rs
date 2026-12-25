//! A picture that is dragged into a terminal arrives as its path. Whoever writes the whole path of
//! one in what he says sends it along, and is told so before he does.

use serde_json::Value;
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The whole paths in a text that name a picture, written as a shell would take them.
fn paths(text: &str) -> Vec<(Range<usize>, PathBuf)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        // Only these part words: macOS puts a narrow space of its own into the names of screenshots.
        let Some(start) = text[at..].find(|c| !matches!(c, ' ' | '\n' | '\t')).map(|i| at + i) else { break };
        let quote = text[start..].chars().next().filter(|c| matches!(c, '\'' | '"'));
        let from = start + quote.map_or(0, char::len_utf8);
        let (mut path, mut end, mut bare) = (String::new(), text.len(), false);
        for (i, c) in text[from..].char_indices() {
            let is_end = quote.map_or(matches!(c, ' ' | '\n' | '\t'), |q| c == q);
            if !bare && is_end {
                end = from + i + quote.map_or(0, char::len_utf8);
                break;
            }
            bare = !bare && quote.is_none() && c == '\\';
            if !bare {
                path.push(c);
            }
        }
        at = end.max(start + 1);
        if quote.is_none() {
            // The end of a sentence is not the end of a name.
            let kept = path.trim_end_matches([',', '.', ';', ':', '!', '?', ')']).len();
            end -= path.len() - kept;
            path.truncate(kept);
        }
        let is_whole = path.starts_with('/') || path.starts_with("~/");
        let ending = Path::new(&path).extension().map(|e| e.to_string_lossy().to_lowercase());
        if is_whole && ending.is_some_and(|e| ["png", "jpg", "jpeg", "gif", "webp"].contains(&e.as_str())) {
            let home = path.strip_prefix("~/").and_then(|p| Some(Path::new(&std::env::var_os("HOME")?).join(p)));
            out.push((start..end, home.unwrap_or(path.into())));
        }
    }
    out
}

/// By its first bytes, as `skein` tells it. What only ends like a picture is a word like any other.
fn is_picture(path: &Path) -> bool {
    let mut raw = Vec::new();
    // Opening a pipe would wait for whoever writes to it.
    let read = path.is_file() && File::open(path).is_ok_and(|f| f.take(12).read_to_end(&mut raw).is_ok());
    let starts = |with: &[&[u8]]| with.iter().any(|w| raw.starts_with(w));
    read && (starts(&[b"\x89PNG", b"\xff\xd8\xff", b"GIF8"]) || (starts(&[b"RIFF"]) && raw.ends_with(b"WEBP")))
}

/// Those that go along.
pub fn named(text: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (_, path) in paths(text) {
        if !out.contains(&path) && is_picture(&path) {
            out.push(path);
        }
    }
    out
}

/// Whether a line is a command, and not words that begin with the path of a picture. Whether that
/// one is there makes no difference: it may vanish while he types.
pub fn is_command(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('/') && paths(line).first().is_none_or(|(at, _)| at.start > 0)
}

pub fn name(path: &Path) -> String {
    path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

/// Puts something else in the place of each path whose picture has one of these names.
fn each(text: &str, sent: impl Fn(&str) -> bool, put: impl Fn(&str) -> String) -> String {
    let mut out = text.to_string();
    for (at, path) in paths(text).into_iter().rev() {
        let name = name(&path);
        if sent(&name) {
            out.replace_range(at, &put(&name));
        }
    }
    out
}

/// The words as a thread shows them: what was sent along by its name alone, wherever it was named.
pub fn brief(text: &str, sent: &[&str]) -> String {
    let out = each(text, |n| sent.contains(&n), |name| format!("[{name}]"));
    aside(&out, sent, "\n\n")
}

/// With the names of those that the words do not name. In the shell they stand beside them.
pub fn aside(text: &str, sent: &[&str], gap: &str) -> String {
    let named: Vec<String> = paths(text).iter().map(|(_, p)| name(p)).collect();
    let is_there = |n: &str| named.iter().any(|m| m == n) || text.contains(&format!("[{n}]"));
    let more: Vec<&str> = sent.iter().copied().filter(|n| !is_there(n)).collect();
    if more.is_empty() {
        return text.to_string();
    }
    format!("{text}{gap}[with {}]", more.join(", "))
}

/// The names in what `skein` tells of the pictures.
pub fn names(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect()
}

/// What he says apart from them.
pub fn without(text: &str) -> String {
    each(text, |_| true, |_| String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_picture_is_found_and_other_words_are_not() {
        for (text, short) in [
            ("/a/Screen\\ Shot.png what is wrong?", "[Screen Shot.png] what is wrong?"),
            ("see '/a/b c.JPG', please", "see [b c.JPG], please"),
            ("compare /a/1.png and ~/2.webp.", "compare [1.png] and [2.webp]."),
            ("/a/at 3.15\u{202f}PM.png", "/a/at 3.15\u{202f}PM.png"),
            ("/a/at\\ 3.15\u{202f}PM.png", "[at 3.15\u{202f}PM.png]"),
            ("why is logo.png blurry", "why is logo.png blurry"),
            ("/show png", "/show png"),
            ("it's in /a/b.txt \\", "it's in /a/b.txt \\"),
            ("\"/open.png", "[open.png]"),
            ("é /ü/ß.png é", "é [ß.png] é"),
        ] {
            let all: Vec<String> = paths(text).iter().map(|(_, p)| name(p)).collect();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            assert_eq!(brief(text, &all), short, "{text:?}");
        }
        assert_eq!(without("/a/1.png Why?").trim(), "Why?");
        assert!(named("/nowhere/1.png").is_empty());
        assert_eq!(brief("write to /a/out.png", &[]), "write to /a/out.png", "it was not sent");
        assert_eq!(brief("Why?", &["1.png"]), "Why?\n\n[with 1.png]");
        assert!(is_command("/show /a/1.png") && is_command("/stop") && !is_command("/a/1.png why?"));
    }
}
