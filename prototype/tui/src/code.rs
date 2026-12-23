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
}

pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// The repository this was started in, and the one the prototype belongs to.
fn roots() -> &'static [PathBuf] {
    static ROOTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let here = std::env::current_dir().unwrap_or_default();
        let own = here.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf);
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().ok();
        let mut all: Vec<PathBuf> = own.into_iter().chain(home).collect();
        all.dedup();
        all
    })
}

/// Only ordinary files inside those folders, by a relative path that does not climb.
fn resolve(path: &str) -> Option<PathBuf> {
    let plain = Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain || path.split('/').any(|p| p.starts_with('.')) {
        return None;
    }
    roots().iter().find_map(|r| {
        let full = r.join(path).canonicalize().ok()?;
        (full.starts_with(r) && full.is_file()).then_some(full)
    })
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
    let part = |c: char| c.is_ascii_alphanumeric() || "_./:-–,".contains(c);
    let mut out: Vec<Ref> = Vec::new();
    for word in text.split(|c| !part(c)).filter(|w| w.contains('.') && w.len() > 3) {
        let word = word.trim_matches(|c| ".:,-–".contains(c));
        let (path, places) = word.split_once(':').unwrap_or((word, ""));
        // Without a line only a path counts: `foo.rs` alone could be anything.
        if (places.is_empty() && !path.contains('/')) || resolve(path).is_none() {
            continue;
        }
        let places: Vec<&str> = if places.is_empty() { vec!["1"] } else { places.split(',').collect() };
        for place in places {
            let mut ends = place.split(['-', '–']).filter_map(|n| n.parse::<usize>().ok()).filter(|n| *n > 0);
            let Some(line) = ends.next() else { continue };
            let r = Ref { path: path.into(), line, end: ends.next().unwrap_or(line).max(line) };
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

/// The words of a question worth looking for.
pub fn words(question: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in question.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let w = w.to_lowercase();
        if w.len() > 3 && !crate::app::SKIP.contains(&w.as_str()) && !out.contains(&w) {
            out.push(w);
        }
    }
    out.truncate(6);
    out
}

const MOST_FILES: usize = 4_000;
const MOST_BYTES: u64 = 40_000_000;
const KINDS: [&str; 14] = ["rs", "py", "c", "h", "md", "toml", "sh", "js", "ts", "tsx", "swift", "go", "rb", "txt"];

struct Folder {
    names: Vec<String>,
    texts: Vec<(String, Lines)>,
    /// Every file has its name here.
    named: bool,
    /// Source files that were too large, too many or unreadable.
    skipped: usize,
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

/// How many files a search looks through, and how many it cannot.
pub fn scope() -> (usize, usize) {
    FOLDER.get().map_or((0, 0), |f| (f.texts.len(), f.skipped))
}

fn load() -> Folder {
    let mut f = Folder { names: Vec::new(), texts: Vec::new(), named: true, skipped: 0 };
    let Some(root) = roots().first() else { return f };
    let mut todo = vec![root.clone()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            f.named = false;
            continue;
        };
        for e in entries.flatten() {
            let (name, kind) = (e.file_name().to_string_lossy().into_owned(), e.file_type());
            if name.starts_with('.') || ["target", "node_modules", "bench", "reviews", "prototype", "vendor"].contains(&name.as_str()) {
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
    let mut left = MOST_BYTES;
    for n in f.names.iter().filter(|n| n.rsplit('.').next().is_some_and(|k| KINDS.contains(&k))) {
        let size = std::fs::metadata(root.join(n)).map_or(0, |m| m.len());
        let lines = left.checked_sub(size).and_then(|l| read(n).inspect(|_| left = l));
        match lines {
            Some(lines) => f.texts.push((n.clone(), lines)),
            None => f.skipped += 1,
        }
    }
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

/// The lines in which most of the words occur, rare words first, at most two from one file.
pub fn search(words: &[String]) -> (Vec<Hit>, usize, usize) {
    let (mut hits, mut seen, mut in_files) = (Vec::<(f64, Hit)>::new(), 0, 0);
    let texts: &[(String, Lines)] = FOLDER.get().map_or(&[], |f| &f.texts);
    let count = |w: &str| texts.iter().flat_map(|t| t.1.iter()).filter(|l| l.to_lowercase().contains(w)).count();
    let weight: Vec<f64> = words.iter().map(|w| 1.0 / (1.0 + count(w) as f64).ln_1p()).collect();
    for (f, lines) in texts {
        let mut any = false;
        for (i, l) in lines.iter().enumerate() {
            let low = l.to_lowercase();
            let mut score: f64 = words.iter().zip(&weight).filter(|(w, _)| low.contains(w.as_str())).map(|x| x.1).sum();
            if score > 0.0 {
                seen += 1;
                any = true;
                if f.ends_with(".md") {
                    score *= 0.6;
                }
                hits.push((score, Hit { path: f.to_string(), line: i + 1, text: l.clone() }));
            }
        }
        in_files += usize::from(any);
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<Hit> = Vec::new();
    for (_, h) in hits {
        if out.iter().filter(|o| o.path == h.path).count() < 2 {
            out.push(h);
        }
        if out.len() == 4 {
            break;
        }
    }
    (out, seen, in_files)
}

/// A line of source inside prose: short, and without marks that prose would interpret.
pub fn plain(l: &str) -> String {
    let t: String = l.trim().chars().filter(|c| !"`*|".contains(*c)).collect();
    crate::text::cut(&t, 70)
}
