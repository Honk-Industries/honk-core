//! What the stand-in that cannot think does instead: it looks for the words of a question.

use skein_app::code;
use std::sync::{Arc, OnceLock};

type Lines = Arc<Vec<String>>;

pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

const MOST_BYTES: usize = 40_000_000;
const KINDS: [&str; 14] = ["rs", "py", "c", "h", "md", "toml", "sh", "js", "ts", "tsx", "swift", "go", "rb", "txt"];

struct Folder {
    texts: Vec<(String, Lines)>,
    /// Source files that were too large, too many or unreadable.
    skipped: usize,
}

fn folder() -> &'static Folder {
    static FOLDER: OnceLock<Folder> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let mut f = Folder { texts: Vec::new(), skipped: 0 };
        let mut left = MOST_BYTES;
        for n in code::all().iter().filter(|n| n.rsplit('.').next().is_some_and(|k| KINDS.contains(&k))) {
            let lines = code::read(n).and_then(|l| {
                left = left.checked_sub(l.iter().map(String::len).sum())?;
                Some(l)
            });
            match lines {
                Some(lines) => f.texts.push((n.clone(), lines)),
                None => f.skipped += 1,
            }
        }
        f
    })
}

/// How many files a search looks through, and how many it cannot.
pub fn scope() -> (usize, usize) {
    (folder().texts.len(), folder().skipped)
}

/// The words of a question worth looking for.
pub fn words(question: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in question.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let w = w.to_lowercase();
        if w.len() > 3 && !skein_app::name::SKIP.contains(&w.as_str()) && !out.contains(&w) {
            out.push(w);
        }
    }
    out.truncate(6);
    out
}

/// The lines in which most of the words occur, rare words first, at most two from one file.
pub fn search(words: &[String]) -> (Vec<Hit>, usize, usize) {
    let (mut hits, mut seen, mut in_files) = (Vec::<(f64, Hit)>::new(), 0, 0);
    let texts = &folder().texts;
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
    skein_app::text::cut(&t, 70)
}
