//! Source files, as the operator could read them himself. Nothing here writes.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

pub fn read(path: &str) -> Option<Vec<String>> {
    let full = resolve(path)?;
    if full.metadata().ok()?.len() > 2_000_000 {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(full).ok()?).into_owned();
    Some(crate::text::clean(&text).lines().map(str::to_string).collect())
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

fn files() -> &'static [String] {
    static FILES: OnceLock<Vec<String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut out = Vec::new();
        let Some(root) = roots().first() else { return out };
        let mut todo = vec![root.clone()];
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (name, kind) = (e.file_name().to_string_lossy().into_owned(), e.file_type());
                if name.starts_with('.') || ["target", "node_modules", "bench", "reviews", "prototype", "vendor"].contains(&name.as_str()) || out.len() > 4000 {
                    continue;
                }
                let path = e.path();
                if kind.as_ref().is_ok_and(|k| k.is_dir()) {
                    todo.push(path);
                } else if kind.is_ok_and(|k| k.is_file()) {
                    if let Some(p) = path.strip_prefix(root).ok().and_then(Path::to_str) {
                        out.push(p.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    })
}

/// For `@src/ex` and Tab.
pub fn complete(start: &str) -> Vec<&'static str> {
    files().iter().filter(|f| f.starts_with(start) || (!start.is_empty() && f.rsplit('/').next().is_some_and(|n| n.starts_with(start)))).map(String::as_str).take(200).collect()
}

/// The lines in which most of the words occur, rare words first, at most two from one file.
pub fn search(words: &[String]) -> (Vec<Hit>, usize, usize) {
    const KINDS: [&str; 14] = ["rs", "py", "c", "h", "md", "toml", "sh", "js", "ts", "tsx", "swift", "go", "rb", "txt"];
    let (mut hits, mut seen, mut in_files) = (Vec::<(f64, Hit)>::new(), 0, 0);
    let mut texts: Vec<(&String, Vec<String>)> = Vec::new();
    for f in files().iter().filter(|f| f.rsplit('.').next().is_some_and(|k| KINDS.contains(&k))) {
        if let Some(lines) = read(f) {
            texts.push((f, lines));
        }
    }
    let count = |w: &str| texts.iter().flat_map(|t| &t.1).filter(|l| l.to_lowercase().contains(w)).count();
    let weight: Vec<f64> = words.iter().map(|w| 1.0 / (1.0 + count(w) as f64).ln_1p()).collect();
    for (f, lines) in &texts {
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
