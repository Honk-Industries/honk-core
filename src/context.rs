//! How full a model's context is. What a provider counted and what Skein estimates stay apart. The
//! application shows it in the same words, so it is built with this same file.

/// From here on, in percent, it is said before the next question.
pub const WARN: u64 = 80;

/// What the next request holds, in tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Context {
    /// As the provider counted it with the last reply.
    pub measured: Option<u64>,
    /// What came after that, or was never counted, by its length.
    pub estimated: u64,
}

fn count(n: u64) -> String {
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

impl Context {
    /// Text nobody has counted. Four bytes to a token is usual for English and for code.
    pub fn add(&mut self, bytes: usize) {
        self.estimated = self.estimated.saturating_add((bytes as u64).div_ceil(4));
    }

    fn percent(&self, limit: Option<u64>) -> Option<u64> {
        let all = self.measured.unwrap_or(0).saturating_add(self.estimated);
        limit.filter(|l| *l > 0).map(|l| (u128::from(all) * 100 / u128::from(l)).min(999) as u64)
    }

    pub fn is_nearly_full(&self, limit: Option<u64>) -> bool {
        self.percent(limit).is_some_and(|p| p >= WARN)
    }

    /// `limit`: how much the model takes in, if its route says so.
    pub fn words(&self, limit: Option<u64>) -> String {
        let what = match (self.measured, self.estimated) {
            (Some(m), 0) => count(m),
            (Some(m), e) => format!("{} measured + about {}", count(m), count(e)),
            (None, 0) => return "context empty".into(),
            (None, e) => format!("about {}", count(e)),
        };
        match (limit, self.percent(limit)) {
            (Some(l), Some(p)) => format!("context {p}% full: {what} of {} tokens", count(l)),
            _ => format!("context {what} tokens, limit not in the route file"),
        }
    }
}

/// What to say when it is nearly full.
pub const NEARLY: &str = "Skein leaves nothing out: once it is full, requests fail. Begin a new thread before that";
