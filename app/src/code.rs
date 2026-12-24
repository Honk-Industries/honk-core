//! Source files, as the operator could read them himself. Nothing here writes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// `src/exec.rs:258` or `src/exec.rs:7-15`, found in a text and there on disk.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ref {
    pub path: String,
    pub line: usize,
    pub end: usize,
    /// No line was named, only the file.
    pub file: bool,
}

/// The repository this was started in, and whether it is one. Otherwise the folder itself, whose
/// files are read when they are named but never listed: it could be a whole home folder.
fn root() -> &'static (PathBuf, bool) {
    static ROOT: OnceLock<(PathBuf, bool)> = OnceLock::new();
    ROOT.get_or_init(|| {
        let here = std::env::current_dir().and_then(|d| d.canonicalize()).unwrap_or_default();
        let own = here.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf);
        let found = own.is_some();
        (own.unwrap_or(here), found)
    })
}

/// Only ordinary files inside that folder, by a relative path that does not climb.
fn resolve(path: &str) -> Option<PathBuf> {
    let plain = Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain || path.split('/').any(|p| p.starts_with('.')) {
        return None;
    }
    let r = &root().0;
    let full = r.join(path).canonicalize().ok()?;
    (full.starts_with(r) && full.is_file()).then_some(full)
}

type Lines = Arc<Vec<String>>;

/// A file as it is now. Read again only if it has changed since.
pub fn read(path: &str) -> Option<Lines> {
    static SEEN: Mutex<Option<HashMap<PathBuf, (SystemTime, u64, Lines)>>> = Mutex::new(None);
    let full = resolve(path)?;
    let meta = full.metadata().ok()?;
    let stamp = (meta.modified().ok()?, meta.len());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if let Some((at, len, lines)) = seen.get(&full) {
        if (*at, *len) == stamp {
            return Some(lines.clone());
        }
    }
    if meta.len() > 2_000_000 {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(&full).ok()?).into_owned();
    let lines: Lines = Arc::new(crate::text::clean(&text).lines().map(str::to_string).collect());
    seen.insert(full, (stamp.0, stamp.1, lines.clone()));
    Some(lines)
}

pub fn refs(text: &str) -> Vec<Ref> {
    refs_in(text, |_| false)
}

/// Also files that are not here, if something else is `known` of them.
pub fn refs_in(text: &str, known: impl Fn(&str) -> bool) -> Vec<Ref> {
    let mut out: Vec<Ref> = Vec::new();
    for (r, _) in refs_at(text, known) {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// Each with the part of the text that names it. In `a.rs:3-5, 9-12` these are two.
pub fn refs_at(text: &str, known: impl Fn(&str) -> bool) -> Vec<(Ref, std::ops::Range<usize>)> {
    let part = |c: char| c.is_ascii_alphanumeric() || "_./:-–,".contains(c);
    // `3` or `3-5`. Anything else is no line, and is not made into one.
    let lines = |t: &str| {
        let (a, b) = t.split_once(['-', '–']).unwrap_or((t, t));
        let (line, end) = (crate::cited::number(a)?, crate::cited::number(b)?);
        (line <= end).then_some((line, end))
    };
    let offset = |t: &str| t.as_ptr() as usize - text.as_ptr() as usize;
    let mut out: Vec<(Ref, std::ops::Range<usize>)> = Vec::new();
    // A path whose list of lines may go on after a comma and a space.
    let mut open: Option<(String, usize)> = None;
    for whole in text.split(|c| !part(c)).filter(|w| !w.is_empty()) {
        let word = whole.trim_end_matches(|c| ".:,-–".contains(c)).trim_start_matches(|c| ":,-–".contains(c));
        let at = offset(word);
        let goes_on = |end: usize| text.get(end..at).and_then(|t| t.strip_prefix(',')).is_some_and(|t| !t.is_empty() && t.chars().all(char::is_whitespace));
        if let Some((path, _)) = open.take().filter(|o| goes_on(o.1)) {
            // `, 3 of them` is no line. A range is one, and so is a number that ends the list.
            let rest = &text[at + word.len()..];
            let closed = !rest.starts_with(char::is_whitespace) || !rest.trim_start().starts_with(char::is_alphanumeric);
            if !word.is_empty() && word.chars().all(|c| c.is_ascii_digit() || "-–,".contains(c)) && (closed || word.contains(['-', '–'])) {
                for place in word.split(',') {
                    if let Some((line, end)) = lines(place) {
                        out.push((Ref { path: path.clone(), line, end, file: false }, offset(place)..offset(place) + place.len()));
                    }
                }
                open = Some((path, at + word.len()));
                continue;
            }
        }
        if !word.contains('.') || word.len() <= 3 {
            continue;
        }
        let (path, places) = word.split_once(':').unwrap_or((word, ""));
        // One name for one file, however it is written.
        let path = crate::cited::plain(path);
        // Without a line only a path counts: `foo.rs` alone could be anything.
        if (places.is_empty() && !word.contains('/')) || !(resolve(&path).is_some() || known(&path)) {
            continue;
        }
        if places.is_empty() {
            out.push((Ref { path, line: 1, end: 1, file: true }, at..at + word.len()));
            continue;
        }
        let mut from = at;
        for place in places.split(',') {
            let end_of = offset(place) + place.len();
            if let Some((line, end)) = lines(place) {
                out.push((Ref { path: path.clone(), line, end, file: false }, from..end_of));
                open = Some((path.clone(), end_of));
            }
            from = end_of + 1;
        }
    }
    out
}

const MOST_FILES: usize = 4_000;

struct Folder {
    names: Vec<String>,
    /// Every file has its name here.
    named: bool,
}

static FOLDER: OnceLock<Folder> = OnceLock::new();

/// Reads the folder beside the interface, which never waits for it.
pub fn begin() {
    std::thread::spawn(|| {
        FOLDER.get_or_init(load);
        crate::term::nudge();
    });
}

/// For commands, which have nothing else to do.
pub fn wait() {
    FOLDER.get_or_init(load);
}

pub fn ready() -> bool {
    FOLDER.get().is_some()
}

/// Whether every file name is known.
pub fn named() -> bool {
    FOLDER.get().is_some_and(|f| f.named)
}

fn load() -> Folder {
    let mut f = Folder { names: Vec::new(), named: true };
    let (root, true) = root() else { return f };
    let mut todo = vec![root.clone()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            f.named = false;
            continue;
        };
        for e in entries.flatten() {
            let (name, kind) = (e.file_name().to_string_lossy().into_owned(), e.file_type());
            if name.starts_with('.') || ["target", "node_modules", "vendor"].contains(&name.as_str()) {
                continue;
            }
            let path = e.path();
            if kind.as_ref().is_ok_and(|k| k.is_dir()) {
                todo.push(path);
            } else if kind.is_ok_and(|k| k.is_file()) {
                if f.names.len() == MOST_FILES {
                    f.named = false;
                } else if let Some(p) = path.strip_prefix(root).ok().and_then(Path::to_str) {
                    f.names.push(p.to_string());
                }
            }
        }
    }
    f.names.sort();
    f
}

fn files() -> &'static [String] {
    FOLDER.get().map_or(&[], |f| &f.names)
}

pub fn all() -> &'static [String] {
    files()
}

/// For `@src/ex` and Tab.
pub fn complete(start: &str) -> Vec<&'static str> {
    files().iter().filter(|f| f.starts_with(start) || (!start.is_empty() && f.rsplit('/').next().is_some_and(|n| n.starts_with(start)))).map(String::as_str).take(200).collect()
}
