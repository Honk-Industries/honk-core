//! Real threads, from what `skein export` prints. Reads only, and only what it is given.
//! The journal has no time for single records, only the beginning of the thread and how long each
//! step took. Times shown for a real thread are the sum of these and leave out any pauses.

use crate::engine::{Cost, Ev, Event, World};
use crate::model::Model;
use crate::text::{Row, S};
use crate::view;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// `play`: begin now instead of when it happened, this many times faster, and write replies out
/// at the pace their length and duration give.
pub fn events(text: &str, name: &str, play: Option<(u64, u64)>) -> Result<(Vec<Event>, String), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("this is not what `skein export` prints: {e}"))?;
    if v["skein_export"] != 1 || v["format"] != 2 {
        return Err("only the current export format can be shown here".into());
    }
    let records = v["records"].as_array().filter(|r| !r.is_empty()).ok_or("the export has no records")?;
    let mut out: Vec<Event> = Vec::new();
    let (mut at, mut calls, mut n) = (0, HashMap::new(), 0);
    let mut push = |at: u64, ev: Ev| out.push(Event { at, who: name.into(), ev });
    let (mut asked, mut answered) = (HashSet::new(), HashSet::new());
    let speed = play.map_or(1, |p| p.1.max(1));
    let (mut opened, mut busy) = (false, false);
    let mut route = String::from("route not recorded yet");
    let named = |r: &Value| r["effect"]["params"]["model"].as_str().map(|m| format!("{m} at {}", r["effect"]["base_url"].as_str().unwrap_or("an unknown address")));
    if let Some(first) = records.iter().find_map(named) {
        // The first model asked. What was said before it was said to nobody in particular.
        route = first;
    }
    let plan = records.iter().any(|r| r["outcome"]["billing"]["status"] == "not_metered");
    let lost = |calls: &mut HashMap<String, bool>, at: u64, push: &mut dyn FnMut(u64, Ev)| {
        for (id, tool) in calls.drain() {
            if !tool {
                push(at, Ev::Reply { id, cost: if plan { Cost::NotMetered } else { Cost::Unknown }, tin: 0, cached: 0, tout: 0 });
            }
            let what = if tool { "a command was started" } else { "a request was sent" };
            push(at, Ev::Lost(format!("{what}, and nothing is recorded about how it ended.")));
        }
    };
    let role = records[0]["role"].as_str().map_or("no role recorded".to_string(), |r| format!("role {r}"));
    for r in records {
        let id = r["id"].as_str().unwrap_or("").to_string();
        // Work went on without a receipt for the step before: that one is lost.
        if matches!(r["kind"].as_str(), Some("say")) || r["effect"]["effect"] == "model" {
            lost(&mut calls, at, &mut push);
        }
        match r["kind"].as_str() {
            Some("open") => at = play.map_or(r["unix_ms"].as_u64().unwrap_or(0), |p| p.0),
            Some("say") => {
                let text = r["text"].as_str().unwrap_or("").to_string();
                if busy {
                    push(at, Ev::Done);
                }
                if opened {
                    push(at, Ev::Turn);
                    n += 1;
                    push(at, Ev::Heard { id: format!("say{n}"), text });
                } else {
                    push(at, Ev::Open { title: text, role: role.clone(), route: format!("first asked: {route}"), reach: role.clone(), question: None });
                    push(at, Ev::Turn);
                }
                (opened, busy) = (true, true);
            }
            Some("intent") if !asked.insert(id.clone()) => return Err(format!("the export asks twice under the same number: {}", crate::text::one_line(&id))),
            Some("receipt") if !asked.contains(&id) || !answered.insert(id.clone()) => return Err(format!("the export has a receipt for nothing that was asked, or a second one: {}", crate::text::one_line(&id))),
            Some("intent") if r["effect"]["effect"] == "tool" => {
                let f = &r["effect"]["function"];
                let args: Value = serde_json::from_str(f["arguments"].as_str().unwrap_or("")).unwrap_or_default();
                let (verb, arg) = match f["name"].as_str() {
                    Some("exec") => ("ran", args["command"].as_str()),
                    Some("read") => ("read", args["path"].as_str()),
                    _ => ("used", f["name"].as_str()),
                };
                calls.insert(id.clone(), true);
                push(at, Ev::Tool { id, verb: verb.into(), arg: arg.unwrap_or("?").into() });
            }
            Some("intent") if r["effect"]["effect"] == "model" => {
                if let Some(now) = named(r).filter(|n| *n != route) {
                    route = now.clone();
                    push(at, Ev::Route(now));
                }
                calls.insert(id.clone(), false);
                push(at, Ev::Request { id, hold: 0 });
            }
            Some("receipt") => {
                let ms = r["duration_ms"].as_u64().unwrap_or(0);
                let (began, o) = (at, &r["outcome"]);
                at += ms / speed;
                if let (Some(_), Some(t)) = (play, o["text"].as_str().filter(|t| t.len() > 1)) {
                    // The first third is spent waiting for the first word.
                    let parts = (t.len() / 24).clamp(1, 400);
                    let (from, span) = (began + ms / speed / 3, ms / speed * 2 / 3);
                    for i in 1..parts {
                        let mut end = t.len() * i / parts;
                        while !t.is_char_boundary(end) {
                            end += 1;
                        }
                        push(from + span * i as u64 / parts as u64, Ev::Partial(t[..end].to_string()));
                    }
                }
                let o = &r["outcome"];
                calls.remove(&id);
                match o["outcome"].as_str() {
                    Some("model") => {
                        let b = &o["billing"];
                        let picos = b["cost_picos"].as_u64().or_else(|| b["cost_picos"].as_str().and_then(|s| s.parse().ok()));
                        let cost = match (b["status"].as_str(), picos) {
                            (Some("not_metered"), _) => Cost::NotMetered,
                            (Some("settled"), Some(p)) => Cost::Settled(p / 1000),
                            (Some("verified_zero"), _) => Cost::Settled(0),
                            _ => Cost::Unknown,
                        };
                        let t = |k: &str| o[k].as_u64().unwrap_or(0);
                        push(at, Ev::Reply { id: id.clone(), cost, tin: t("prompt_tokens"), cached: t("cached_tokens"), tout: t("completion_tokens") });
                        if let Some(text) = o["text"].as_str().filter(|t| !t.trim().is_empty()) {
                            push(at, Ev::Text(text.into()));
                        }
                        if let Some(e) = o["error"].as_str() {
                            push(at, Ev::Failed { why: e.into(), way: "The thread is kept.".into() });
                        }
                    }
                    Some("tool") => {
                        let c: Value = o["content"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
                        let code = c["exit_code"].as_i64();
                        let err = o["error"].as_str();
                        let end = err.map(str::to_string).or(code.map(|c| format!("exit {c}"))).unwrap_or_else(|| "ok".into());
                        let text = ["stdout", "stderr", "output", "content"].iter().filter_map(|k| c[*k].as_str()).collect::<Vec<_>>().join("\n");
                        let out = text.lines().map(str::to_string).collect();
                        // Commands say how much was left out, a read says that it stopped.
                        let left = c["file_size"].as_u64().unwrap_or(0).saturating_sub(c["bytes_read"].as_u64().unwrap_or(0)).max(1);
                        let cut = c["omitted_bytes"].as_u64().unwrap_or(if c["truncated"] == true { left } else { 0 });
                        push(at, Ev::ToolEnd { id, end, ok: err.is_none() && code.unwrap_or(0) == 0, out, cut, ms });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if busy && !calls.is_empty() {
        lost(&mut calls, at, &mut push);
    } else if busy {
        push(at, Ev::Done);
    }
    if !opened {
        return Err("nothing was said in this thread".into());
    }
    Ok((out, v["tail"].as_str().unwrap_or("?").to_string()))
}

/// A moment after the last record, so that nothing counts as silent.
fn model(text: &str) -> Result<(Model, String), String> {
    let (events, tail) = events(text, "thread", None)?;
    let at = events.last().map_or(0, |e| e.at);
    let world = World { dir: Default::default(), t0: 0, workers: 0, did: Vec::new(), recorded: Some(Vec::new()) };
    Ok((Model::build(&world, &events, at), tail))
}

/// Its references, and whether each was found again.
pub fn refs(text: &str, w: usize) -> Result<(Vec<Row>, bool), String> {
    let (m, _) = model(text)?;
    let (page, sound) = view::refs_page(m.get("thread").ok_or("nothing to show")?, m.now, w);
    Ok((page.into_iter().map(|l| l.row).collect(), sound))
}

pub fn show(text: &str, w: usize) -> Result<Vec<Row>, String> {
    let (m, tail) = model(text)?;
    let a = m.get("thread").ok_or("nothing to show")?;
    let mut rows: Vec<Row> = view::all(&m, a, w).into_iter().map(|l| l.row).collect();
    if tail != "clean" {
        rows.push(vec![(S::Bad, format!("damaged  {}", crate::text::one_line(&tail)))]);
    }
    Ok(rows)
}
