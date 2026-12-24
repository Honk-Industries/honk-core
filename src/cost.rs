//! `skein cost`: what the stored threads have used, by day and model. What was settled, what nobody
//! reported and what went on a plan stand beside each other and are never added up.

use crate::ask::Fail;
use crate::desk::{part, places, when};
use crate::voice::{one_line, say};
use crate::Given;
use skein::config::Billing;
use skein::http_client::ReplyStatus;
use skein::journal::{self, Effect, ModelRequest, Outcome, Record};
use skein::money::{BillingOutcome, PicoUsd};
use std::collections::{BTreeMap, HashMap};

/// One request that was sent, or may have been.
struct Call {
    day: String,
    model: String,
    /// `None`: nothing is recorded about how it ended.
    billing: Option<BillingOutcome>,
    on_a_plan: bool,
    local: bool,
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
            // Nobody is paid for it, however it ended.
            None if c.local => PicoUsd::ZERO,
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
fn calls(records: &[Record], times: &[Option<u64>], all: &mut HashMap<String, Option<Call>>) {
    let mut open: HashMap<&str, (&ModelRequest, String)> = HashMap::new();
    for (r, at) in records.iter().zip(times) {
        match r {
            Record::Intent { id, effect: Effect::Model(m) } => {
                // Older records do not say when they were written.
                let day = at.map_or("undated".to_string(), |at| when(at)[..10].to_string());
                open.insert(id, (m, day));
            }
            Record::Receipt { id, outcome: Outcome::Model(reply), .. } => {
                if let Some((m, day)) = open.remove(id.as_str()) {
                    let sent = reply.status != ReplyStatus::NotSent;
                    all.insert(id.clone(), sent.then(|| call(m, day, Some(reply.billing.clone()))));
                }
            }
            _ => {}
        }
    }
    for (id, (m, day)) in open {
        all.entry(id.to_string()).or_insert_with(|| Some(call(m, day, None)));
    }
}

fn call(m: &ModelRequest, day: String, billing: Option<BillingOutcome>) -> Call {
    let model = one_line(m.params["model"].as_str().unwrap_or("unknown model"));
    Call { day, model, billing, on_a_plan: !m.may_cost(), local: m.billing == Some(Billing::Local) }
}

pub fn cost(_: &Given) -> Result<i32, Fail> {
    let (mut all, mut whole) = (HashMap::new(), true);
    let places = places()?;
    for p in &places {
        let missing = match journal::read(&p.dir) {
            Ok((t, tail)) => {
                calls(&t.records, &t.times, &mut all);
                part(&tail).filter(|_| journal::in_use(&p.dir) != Ok(true))
            }
            Err(e) => Some(e),
        };
        if let Some(why) = missing {
            whole = false;
            eprintln!("{}", Fail::from(format!("not all of {} could be counted: {why}", p.typed())));
        }
    }
    let (mut rows, mut total) = (BTreeMap::<(&str, &str), Sum>::new(), Sum::default());
    for c in all.values().flatten() {
        rows.entry((&c.day, &c.model)).or_default().add(c)?;
        total.add(c)?;
    }
    let mut table = vec![["DAY", "MODEL", "SETTLED", "UNKNOWN", "PLAN"].map(str::to_string)];
    let line = |day: &str, model: &str, sum: &Sum| {
        let [settled, unknown, plan] = sum.cells();
        [day.to_string(), model.to_string(), settled, unknown, plan]
    };
    // Those without a date are older than any that has one.
    let (old, dated): (Vec<_>, Vec<_>) = rows.iter().partition(|((day, _), _)| *day == "undated");
    table.extend(old.into_iter().chain(dated).map(|((day, model), sum)| line(day, model, sum)));
    table.push(line("total", "", &total));
    let wide = |i: usize| table.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let (m, s) = (wide(1), wide(2));
    let text: String = table
        .iter()
        .map(|[day, model, settled, unknown, plan]| {
            format!("{day:10}  {model:m$}  {settled:>s$}  {unknown:>7}  {plan:>5}\n")
        })
        .collect();
    say(&text)?;
    Ok(i32::from(!whole))
}
