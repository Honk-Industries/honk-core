//! Real threads, from what Skein prints of them. Reads only, and only what it is given.
//! The journal has no time for single records, only the beginning of the thread and how long each
//! step took. Times shown for a real thread are the sum of these and leave out any pauses.

use crate::event::{now, UNKNOWN_END, Cost, Ev, Event, Ms};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

enum Call {
    Command,
    Request { plan: bool },
}

/// `play`: begin now instead of when it happened, this many times faster, and write replies out
/// at the pace their length and duration give. `working`: it has not ended yet.
pub fn events(v: &Value, name: &str, play: Option<(Ms, u64)>, working: bool) -> Result<Vec<Event>, String> {
    if v["skein_export"] != 1 || v["format"] != 2 {
        return Err("only the current export format can be shown here".into());
    }
    let records = v["records"].as_array().filter(|r| !r.is_empty()).ok_or("the export has no records")?;
    let mut out: Vec<Event> = Vec::new();
    let (mut at, mut calls, mut n) = (0, HashMap::new(), 0);
    let mut push = |at: u64, ev: Ev| out.push(Event { at, who: name.into(), ev });
    let (mut asked, mut answered) = (HashSet::new(), HashSet::new());
    let speed = play.map_or(1, |p| p.1.max(1));
    // Whether a piece of work was begun, and whether it came to an answer or to an error.
    let (mut opened, mut busy, mut over) = (false, false, false);
    let mut route = String::from("route not recorded yet");
    let named = |r: &Value| r["effect"]["params"]["model"].as_str().map(|m| format!("{m} at {}", r["effect"]["base_url"].as_str().unwrap_or("an unknown address")));
    if let Some(first) = records.iter().find_map(named) {
        // The first model asked. What was said before it was said to nobody in particular.
        route = first;
    }
    let lost = |calls: &mut HashMap<String, Call>, at: u64, push: &mut dyn FnMut(u64, Ev)| {
        let any = !calls.is_empty();
        for (id, call) in calls.drain() {
            let what = match call {
                Call::Command => {
                    push(at, Ev::ToolEnd { id, end: UNKNOWN_END.into(), ok: false, out: Vec::new(), cut: 0, ms: 0 });
                    "a command was started"
                }
                Call::Request { plan } => {
                    push(at, Ev::Reply { id, cost: if plan { Cost::NotMetered } else { Cost::Unknown }, tin: None, cached: None, tout: None });
                    "a request was sent"
                }
            };
            push(at, Ev::Lost(format!("{what}, and nothing is recorded about how it ended.")));
        }
        any
    };
    let ends = |lost: bool| Ev::Stopped(if lost { "nothing went on from there" } else { "it ended before there was an answer" }.into());
    let role = records[0]["role"].as_str().map_or("no role recorded".to_string(), |r| format!("role {r}"));
    for r in records {
        let id = r["id"].as_str().unwrap_or("").to_string();
        // Work went on without a receipt for the step before: that one is lost.
        let gone = (r["kind"] == "say" || r["effect"]["effect"] == "model") && lost(&mut calls, at, &mut push);
        match r["kind"].as_str() {
            Some("open") => at = play.map_or(r["unix_ms"].as_u64().unwrap_or(0).min(now()), |p| p.0),
            Some("say") => {
                let text = r["text"].as_str().unwrap_or("").to_string();
                if busy && !over {
                    push(at, ends(gone));
                }
                if opened {
                    push(at, Ev::Turn);
                    n += 1;
                    push(at, Ev::Heard { id: format!("say{n}"), text });
                } else {
                    push(at, Ev::Open { title: text, role: role.clone(), route: format!("first asked: {route}"), reach: role.clone(), question: None, timed: false });
                    push(at, Ev::Turn);
                }
                (opened, busy, over) = (true, true, false);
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
                calls.insert(id.clone(), Call::Command);
                push(at, Ev::Tool { id, verb: verb.into(), arg: arg.unwrap_or("?").into() });
            }
            Some("intent") if r["effect"]["effect"] == "model" => {
                if let Some(now) = named(r).filter(|n| *n != route) {
                    route = now.clone();
                    push(at, Ev::Route(now));
                }
                // Only a plan is spoken to in this format (`ADR-0009`), so nothing was billed.
                calls.insert(id.clone(), Call::Request { plan: r["effect"]["api"] == "responses" });
                over = false;
                push(at, Ev::Request { id, hold: 0 });
            }
            Some("receipt") => {
                let ms = r["duration_ms"].as_u64().unwrap_or(0);
                let (began, o) = (at, &r["outcome"]);
                at = at.saturating_add(ms / speed);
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
                            (Some("settled"), Some(p)) => Cost::Settled(p),
                            (Some("verified_zero"), _) => Cost::Settled(0),
                            _ => Cost::Unknown,
                        };
                        // What was never sent took nothing.
                        let t = |k: &str| o[k].as_u64().or((o["status"] == "not_sent").then_some(0));
                        push(at, Ev::Reply { id: id.clone(), cost, tin: t("prompt_tokens"), cached: t("cached_tokens"), tout: t("completion_tokens") });
                        if let Some(text) = o["text"].as_str().filter(|t| !t.trim().is_empty()) {
                            push(at, Ev::Text(text.into()));
                        }
                        let whole = o["status"].as_str().is_none_or(|s| s == "completed");
                        let said = o["error"].as_str().filter(|e| !e.is_empty());
                        if said.is_some() || !whole {
                            let why = match (o["http_status"].as_u64().filter(|_| o["status"] == "refused"), said) {
                                (Some(n), Some(e)) => format!("The provider refused the request, HTTP {n}: {e}"),
                                (Some(n), None) => format!("The provider refused the request, HTTP {n}"),
                                (None, e) => e.unwrap_or("The last request gave no usable reply.").into(),
                            };
                            push(at, Ev::Failed { why, way: "The thread is kept.".into() });
                            over = true;
                        } else if o["tool_calls"].as_array().is_none_or(Vec::is_empty) {
                            push(at, Ev::Done);
                            over = true;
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
                    Some("renewal") => {
                        if let Some(e) = o["error"].as_str() {
                            push(at, Ev::Failed { why: e.into(), way: "The thread is kept.".into() });
                            over = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if busy && !working {
        let gone = lost(&mut calls, at, &mut push);
        if gone || !over {
            push(at, ends(gone));
        }
    }
    if !opened {
        return Err("nothing was said in this thread".into());
    }
    Ok(out)
}
