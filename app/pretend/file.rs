//! What `skein open NAME --json` printed, from a file.

use serde_json::{json, Value};
use skein_app::event::{Ev, Event, Ms, World};
use skein_app::model::Model;
use skein_app::real::Story;
use skein_app::text::{one_line, Row, S};
use skein_app::view;

struct Still(Vec<Event>);

impl World for Still {
    fn events(&self) -> Vec<Event> {
        self.0.clone()
    }
    fn act(&mut self, _: skein_app::event::Act) -> Result<skein_app::event::Did, String> {
        Err("a file cannot be told anything".into())
    }
}

/// `play`: begin then instead of when it happened, this many times faster, and write replies out
/// at the pace their length and duration give. Also gives what is wrong with the record, if
/// anything is.
pub fn events(text: &str, name: &str, play: Option<(Ms, u64)>) -> Result<(Vec<Event>, Option<String>), String> {
    let mut story = Story::new(name, play.map_or(1, |p| p.0));
    let (mut damaged, mut at, mut written) = (None, play.map_or(0, |p| p.0), Vec::new());
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let mut v: Value =
            serde_json::from_str(line).map_err(|e| format!("this is not what `skein open NAME --json` prints: {e}"))?;
        if v["event"] == "state" {
            damaged = (v["state"] == "damaged").then(|| v["detail"].as_str().unwrap_or("?").to_string());
            continue;
        }
        if let Some((_, speed)) = play {
            let took = v["ms"].as_u64().unwrap_or(0) / speed.max(1);
            if let Some(t) = v["text"].as_str().filter(|t| v["event"] == "reply" && t.len() > 1) {
                // The first third is spent waiting for the first word.
                let parts = (t.len() / 24).clamp(1, 400);
                for i in 1..parts {
                    let mut end = t.len() * i / parts;
                    while !t.is_char_boundary(end) {
                        end += 1;
                    }
                    let when = at + took / 3 + took * 2 / 3 * i as u64 / parts as u64;
                    written.push(Event { at: when, who: name.into(), ev: Ev::Partial(t[..end].to_string()) });
                }
            }
            at = at.saturating_add(took);
            v["at"] = json!(at);
        }
        story.hear(&v)?;
    }
    if story.events.is_empty() {
        return Err("nothing was said in this thread".into());
    }
    let mut all = story.events;
    all.append(&mut written);
    all.sort_by_key(|e| e.at);
    Ok((all, damaged))
}

/// A moment after the last record, so that nothing counts as silent.
fn model(text: &str) -> Result<(Model, Option<String>), String> {
    let (events, damaged) = events(text, "thread", None)?;
    let world = Still(events);
    let at = world.0.last().map_or(0, |e| e.at);
    Ok((Model::build(&world, &world.0, at), damaged))
}

/// Its references, and whether each was found again.
pub fn refs(text: &str, w: usize) -> Result<(Vec<Row>, bool), String> {
    let (m, _) = model(text)?;
    let (page, sound) = view::refs_page(m.get("thread").ok_or("nothing to show")?, m.now, w, true);
    Ok((page.into_iter().map(|l| l.row).collect(), sound))
}

pub fn show(text: &str, w: usize) -> Result<Vec<Row>, String> {
    let (m, damaged) = model(text)?;
    let a = m.get("thread").ok_or("nothing to show")?;
    let mut rows: Vec<Row> = view::all(&m, a, w).into_iter().map(|l| l.row).collect();
    if let Some(why) = damaged {
        rows.push(vec![(S::Bad, format!("damaged  {}", one_line(&why)))]);
    }
    Ok(rows)
}
