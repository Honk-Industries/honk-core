//! What `skein export` printed, from a file.

use serde_json::Value;
use skein_app::event::{Event, World};
use skein_app::model::Model;
use skein_app::text::{one_line, Row, S};
use skein_app::{real, view};

struct Still(Vec<Event>);

impl World for Still {
    fn events(&self) -> Vec<Event> {
        self.0.clone()
    }
    fn act(&mut self, _: skein_app::event::Act) -> Result<skein_app::event::Did, String> {
        Err("a file cannot be told anything".into())
    }
}

pub fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("this is not what `skein export` prints: {e}"))
}

/// A moment after the last record, so that nothing counts as silent.
fn model(text: &str) -> Result<(Model, Value), String> {
    let v = parse(text)?;
    let world = Still(real::events(&v, "thread", None, false)?);
    let at = world.0.last().map_or(0, |e| e.at);
    Ok((Model::build(&world, &world.0, at), v))
}

/// Its references, and whether each was found again.
pub fn refs(text: &str, w: usize) -> Result<(Vec<Row>, bool), String> {
    let (m, _) = model(text)?;
    let (page, sound) = view::refs_page(m.get("thread").ok_or("nothing to show")?, m.now, w);
    Ok((page.into_iter().map(|l| l.row).collect(), sound))
}

pub fn show(text: &str, w: usize) -> Result<Vec<Row>, String> {
    let (m, v) = model(text)?;
    let a = m.get("thread").ok_or("nothing to show")?;
    let mut rows: Vec<Row> = view::all(&m, a, w).into_iter().map(|l| l.row).collect();
    let tail = v["tail"].as_str().unwrap_or("?");
    if tail != "clean" {
        rows.push(vec![(S::Bad, format!("damaged  {}", one_line(tail)))]);
    }
    Ok(rows)
}
