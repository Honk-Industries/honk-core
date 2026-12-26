//! Parallel, as a search service: only how it is asked and how its replies are read. All that holds for any
//! service is in `search`.
//!
//! From its published API description of 2026-12-26. A reply says how many units were counted and no price.

use crate::search::{Found, Question, Reply, Service};
use serde::Deserialize;
use serde_json::{json, Value};

/// So many wordings go in one request, which is paid once. Those after the fifth it drops.
pub const WORDINGS: usize = 3;
pub const KEY: &str = "x-api-key";
/// The only addresses the key is sent to, and what becomes of the words there, by the terms of that day.
const PLACES: [(&str, &str); 2] = [
    ("https://eu.parallel.ai/v1/search", "says it keeps neither queries nor results"),
    ("https://api.parallel.ai/v1/search", "may keep queries and results and train on them"),
];
const MODES: [&str; 4] = ["fast", "turbo", "basic", "advanced"];
/// More than ten cost more.
const MOST: usize = 10;
/// Of all excerpts together, in letters.
const EXCERPTS: usize = 12_000;

pub fn check(s: &Service) -> Result<(), String> {
    if !PLACES.iter().any(|p| p.0 == s.url) {
        return Err(format!("\"url\" has to be {} or {}", PLACES[0].0, PLACES[1].0));
    }
    if !MODES.contains(&s.mode.as_str()) {
        return Err(format!("there is no mode {:?}; there is {}", s.mode, MODES.join(", ")));
    }
    // It would refuse each request.
    if s.mode == "advanced" && s.url == PLACES[0].0 {
        return Err("mode \"advanced\" is not offered at the address in the EU".into());
    }
    Ok(())
}

pub fn keeps(s: &Service) -> &'static str {
    PLACES.iter().find(|p| p.0 == s.url).map_or("", |p| p.1)
}

pub fn body(s: &Service, q: &Question) -> Value {
    // Without a mode it takes the slowest and dearest.
    let mut body = json!({
        "search_queries": q.queries,
        "mode": s.mode,
        "max_chars_total": EXCERPTS,
        "advanced_settings": {"max_results": MOST},
    });
    if let Some(goal) = &q.goal {
        body["objective"] = json!(goal);
    }
    body
}

pub fn read(raw: &[u8]) -> Result<Reply, String> {
    #[derive(Deserialize)]
    struct Whole {
        search_id: String,
        results: Vec<One>,
        #[serde(default)]
        warnings: Option<Vec<Warning>>,
        #[serde(default)]
        usage: Option<Value>,
    }
    #[derive(Deserialize)]
    struct One {
        url: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        publish_date: Option<String>,
        excerpts: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Warning {
        message: String,
    }
    let all: Whole = serde_json::from_slice(raw).map_err(|e| {
        // Not in the words of the reader of JSON, which would repeat what stands there.
        format!("its reply cannot be read, from line {}, column {}", e.line(), e.column())
    })?;
    let one = |r: One| Found { url: r.url, title: r.title, dated: r.publish_date, words: r.excerpts.join("\n\n") };
    Ok(Reply {
        id: all.search_id,
        counted: all.usage,
        warnings: all.warnings.unwrap_or_default().into_iter().map(|w| w.message).collect(),
        found: all.results.into_iter().map(one).collect(),
    })
}

/// What it says to a request it refuses. A wrong key is answered in another form than all else.
pub fn why(raw: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    v["error"]["message"].as_str().or(v["message"].as_str()).map(str::to_string)
}
