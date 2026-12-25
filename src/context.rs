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
    /// How much of that is what commands printed, by its length, and pictures. `skein shorten` leaves it out.
    pub outputs: u64,
    /// How much would be left then, by its length.
    pub rest: u64,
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

/// In thousands, with one figure behind the point only where it says something.
fn round(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}k", n as f64 / 1e3).replace(".0k", "k"),
        10_000..=999_499 => format!("{}k", (n + 500) / 1_000),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

impl Context {
    /// Text nobody has counted. Four bytes to a token is usual for English and for code.
    pub fn add(&mut self, bytes: usize) {
        self.estimated = self.estimated.saturating_add((bytes as u64).div_ceil(4));
        self.rest = self.rest.saturating_add((bytes as u64).div_ceil(4));
    }

    fn percent(&self, limit: Option<u64>) -> Option<u64> {
        let all = self.measured.unwrap_or(0).saturating_add(self.estimated);
        limit.filter(|l| *l > 0).map(|l| (u128::from(all) * 100 / u128::from(l)).min(999) as u64)
    }

    pub fn is_nearly_full(&self, limit: Option<u64>) -> bool {
        self.percent(limit).is_some_and(|p| p >= WARN)
    }

    /// What has to be said about it before the next request.
    pub fn warning(&self, limit: Option<u64>) -> Option<&'static str> {
        self.percent(limit).filter(|p| *p >= WARN).map(|p| if p > 100 { OVER } else { NEARLY })
    }

    /// The part of the model that is used, if its route says how much it takes in.
    pub fn part(&self, limit: Option<u64>) -> Option<f64> {
        let all = self.measured.unwrap_or(0).saturating_add(self.estimated);
        limit.filter(|l| *l > 0).map(|l| all as f64 / l as f64)
    }

    /// The same at a glance. `~`: an estimate has a part in this figure. `words` keeps them apart.
    /// Less than one in a hundred is vague enough by itself.
    pub fn brief(&self, limit: Option<u64>) -> String {
        let all = self.measured.unwrap_or(0).saturating_add(self.estimated);
        let show = |c: &Self, n: u64| match (limit, c.percent(limit)) {
            (Some(_), Some(0)) if n > 0 => "<1%".to_string(),
            (Some(_), Some(p)) => format!("{p}%"),
            _ => format!("{} tokens", round(n)),
        };
        let counted = self.measured.map(|m| show(&Self { measured: Some(m), ..Self::default() }, m));
        match show(self, all) {
            _ if all == 0 => "empty".into(),
            whole if counted.as_ref() == Some(&whole) || whole.starts_with('<') => whole,
            whole => format!("~{whole}"),
        }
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
pub const NEARLY: &str = "When the context is full, requests fail";
/// And when it is more than that, perhaps because another model takes in less.
pub const OVER: &str = "That is more than this model takes in, so a request will most likely fail";
