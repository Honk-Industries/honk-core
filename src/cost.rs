//! `skein cost`: what the stored threads have used, by day, model and who was asked. What was settled, what nobody
//! reported and what went on a plan stand beside each other and are never added up.

use crate::ask::{state_folder, Fail};
use crate::desk::{part, places, when};
use crate::voice::{one_line, say};
use crate::Given;
use serde::{Deserialize, Serialize};
use skein::config::is_loopback_base_url;
use skein::durability::durable_sync_dir;
use skein::http_client::{Api, ReplyStatus};
use skein::journal::{self, Effect, ModelRequest, Outcome, Record, Thread};
use skein::money::{BillingOutcome, PicoUsd};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// One request that was sent, or may have been.
#[derive(Serialize, Deserialize)]
struct Call {
    day: String,
    model: String,
    /// Who was asked. Not kept by older versions.
    #[serde(default)]
    through: String,
    /// `None`: nothing is recorded about how it ended.
    billing: Option<BillingOutcome>,
    on_a_plan: bool,
}

#[derive(Default)]
struct Sum {
    settled: Option<PicoUsd>,
    unknown: u64,
    plan: u64,
}

impl Sum {
    fn add(&mut self, c: &Call) -> Result<(), String> {
        let known = match &c.billing {
            Some(BillingOutcome::Settled { cost_picos }) => *cost_picos,
            Some(BillingOutcome::VerifiedZero { .. }) => PicoUsd::ZERO,
            Some(BillingOutcome::NotMetered) => {
                self.plan += 1;
                return Ok(());
            }
            None if c.on_a_plan => {
                self.plan += 1;
                return Ok(());
            }
            None | Some(BillingOutcome::Unknown { .. }) => {
                self.unknown += 1;
                return Ok(());
            }
        };
        self.settled = Some(self.settled.unwrap_or_default().checked_add(known)?);
        Ok(())
    }

    fn cells(&self) -> [String; 3] {
        let some = |n: u64| if n == 0 { "-".to_string() } else { n.to_string() };
        [self.settled.map_or("-".to_string(), |s| s.to_string()), some(self.unknown), some(self.plan)]
    }
}

/// A fork holds copies of requests that were made once. The number of a request is its own, and a
/// copy that knows how it ended says more than one that does not.
fn calls(records: &[Record], times: &[Option<u64>], all: &mut Calls) {
    let mut open: HashMap<&str, (&ModelRequest, String)> = HashMap::new();
    let mut searches: HashMap<&str, Call> = HashMap::new();
    let day = |at: &Option<u64>| at.map_or("undated".to_string(), |at| when(at)[..10].to_string());
    for (r, at) in records.iter().zip(times) {
        match r {
            Record::Intent { id, effect: Effect::Model(m) } => {
                // Older records do not say when they were written.
                open.insert(id, (m, day(at)));
            }
            Record::Receipt { id, outcome: Outcome::Model(reply), .. } => {
                if let Some((m, day)) = open.remove(id.as_str()) {
                    let sent = reply.status != ReplyStatus::NotSent;
                    count(all, id.clone(), sent.then(|| call(m, day, Some(reply.billing.clone()))));
                }
            }
            Record::Intent { id, effect: Effect::Search(s) } => {
                let through = one_line(&format!("{} at {}", s.by, s.url.split('/').nth(2).unwrap_or(&s.url)));
                let (day, model) = (day(at), "web search".to_string());
                searches.insert(id, Call { day, model, through, billing: None, on_a_plan: false });
            }
            Record::Receipt { id, outcome: Outcome::Search(end), .. } => {
                if let Some(mut c) = searches.remove(id.as_str()) {
                    let reason = "the service reports no price".to_string();
                    c.billing = Some(BillingOutcome::Unknown { reason, reported_cost_picos: None });
                    count(all, id.clone(), end.sent.then_some(c));
                }
            }
            _ => {}
        }
    }
    for (id, (m, day)) in open {
        count(all, id.to_string(), Some(call(m, day, None)));
    }
    searches.into_iter().for_each(|(id, c)| count(all, id.to_string(), Some(c)));
}

fn call(m: &ModelRequest, day: String, billing: Option<BillingOutcome>) -> Call {
    let model = one_line(m.params["model"].as_str().unwrap_or("unknown model"));
    let host = m.base_url.split('/').nth(2).unwrap_or(&m.base_url);
    // Nobody else than the named ones may answer, so these also say who a lost request was for.
    let named = m.params["provider"]["only"].as_array().into_iter().flatten().filter_map(|p| p.as_str());
    let named = named.collect::<Vec<_>>().join(", ");
    let through = match m.api {
        Api::Responses => "ChatGPT plan".to_string(),
        Api::ClaudeCode => "Claude plan".to_string(),
        Api::Chat if is_loopback_base_url(&m.base_url) => "this computer".to_string(),
        Api::Chat if named.is_empty() => one_line(host).to_string(),
        Api::Chat => one_line(&format!("{named} at {host}")).to_string(),
    };
    Call { day, model, through, billing, on_a_plan: !m.may_cost() }
}

/// Where the requests of deleted threads are: the day, the model and the cost of each, no words.
fn spent() -> Result<PathBuf, String> {
    Ok(state_folder()?.join("spent"))
}

type Calls = HashMap<String, Option<Call>>;

/// A request that is in several places counts once, and whoever knows how it ended is believed.
/// `None`: it was never sent.
fn count(all: &mut Calls, id: String, call: Option<Call>) {
    let open = |c: &Option<Call>| c.as_ref().is_some_and(|c| c.billing.is_none());
    if all.get(&id).is_none_or(open) {
        all.insert(id, call);
    }
}

fn read_spent(file: &Path) -> Result<Calls, String> {
    let text = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", file.display()))
}

/// Before a thread is deleted. A copy of it has the same id, and may know of other requests.
pub fn keep(t: &Thread) -> Result<(), String> {
    let dir = spent()?;
    let file = dir.join(format!("{}.json", t.id()));
    let bad = |e: std::io::Error| format!("what it cost could not be kept: {}: {e}", file.display());
    let mut all = if file.exists() { read_spent(&file)? } else { Calls::new() };
    calls(&t.records, &t.times, &mut all);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(bad)?;
    let part = file.with_extension("part");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part).map_err(bad)?;
    f.write_all(serde_json::to_string(&all).map_err(|e| e.to_string())?.as_bytes()).map_err(bad)?;
    f.sync_all().and_then(|()| fs::rename(&part, &file)).map_err(bad)?;
    durable_sync_dir(&dir).map(|_| ()).map_err(bad)
}

/// What is missing is said, and the rest is counted.
fn deleted(all: &mut Calls) -> Vec<String> {
    let files = spent().map(|dir| fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()));
    let files = match files {
        Ok(files) => files.filter(|p| p.extension().is_some_and(|e| e == "json")),
        Err(e) => return vec![e],
    };
    let mut missing = Vec::new();
    for file in files {
        match read_spent(&file) {
            Ok(some) => some.into_iter().for_each(|(id, c)| count(all, id, c)),
            Err(e) => missing.push(e),
        }
    }
    missing
}

pub fn cost(_: &Given) -> Result<i32, Fail> {
    let (mut all, mut whole) = (Calls::new(), true);
    let places = places()?;
    for p in &places {
        let missing = match journal::read(&p.dir) {
            Ok((t, tail)) => {
                calls(&t.records, &t.times, &mut all);
                part(&tail).filter(|_| journal::in_use(&p.dir) != Ok(true))
            }
            // It was deleted since, and is counted below.
            Err(_) if !p.dir.exists() => None,
            Err(e) => Some(e),
        };
        if let Some(why) = missing {
            whole = false;
            eprintln!("{}", Fail::from(format!("not all of {} could be counted: {why}", p.typed())));
        }
    }
    for why in deleted(&mut all) {
        whole = false;
        eprintln!("{}", Fail::from(format!("not all of what was deleted could be counted: {why}")));
    }
    let (mut rows, mut total) = (BTreeMap::<(&str, &str, &str), Sum>::new(), Sum::default());
    for c in all.values().flatten() {
        rows.entry((&c.day, &c.model, &c.through)).or_default().add(c)?;
        total.add(c)?;
    }
    let mut table = vec![["DAY", "MODEL", "THROUGH", "SETTLED", "UNKNOWN", "PLAN"].map(str::to_string)];
    let line = |day: &str, model: &str, through: &str, sum: &Sum| {
        let [settled, unknown, plan] = sum.cells();
        [day.to_string(), model.to_string(), through.to_string(), settled, unknown, plan]
    };
    // Those without a date are older than any that has one.
    let (old, dated): (Vec<_>, Vec<_>) = rows.iter().partition(|((day, ..), _)| *day == "undated");
    table.extend(old.into_iter().chain(dated).map(|((day, model, through), sum)| line(day, model, through, sum)));
    table.push(line("total", "", "", &total));
    let wide = |i: usize| table.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let (m, t, s) = (wide(1), wide(2), wide(3));
    let text: String = table
        .iter()
        .map(|[day, model, through, settled, unknown, plan]| {
            format!("{day:10}  {model:m$}  {through:t$}  {settled:>s$}  {unknown:>7}  {plan:>5}\n")
        })
        .collect();
    say(&text)?;
    Ok(i32::from(!whole))
}
