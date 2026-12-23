//! What a thread has cost, and when to stop (`I-7`, `ADR-0008` section 5).
//!
//! Three amounts, never merged: what providers reported, how many costs are unknown, and an
//! estimate that exists only to decide whether to go on. The stop line is not a cap. A request
//! already sent, or a cost nobody reported, can take the real total past it by any amount.

use crate::config::StopConfig;
use crate::http_client::{Api, ReplyStatus};
use crate::journal::{Effect, Outcome, Record, Thread};
use crate::money::{BillingOutcome, PicoUsd};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spend {
    pub settled: PicoUsd,
    /// Calls that may have cost something nobody reported.
    pub unknown: u32,
    largest: PicoUsd,
}

impl Spend {
    pub fn of(thread: &Thread) -> Result<Self, String> {
        let mut s = Self::default();
        for r in &thread.records {
            match r {
                Record::Receipt { outcome: Outcome::Model(m), .. } if m.status != ReplyStatus::NotSent => {
                    match m.billing {
                        BillingOutcome::Settled { cost_picos } => {
                            s.settled = s.settled.checked_add(cost_picos)?;
                            s.largest = s.largest.max(cost_picos);
                        }
                        BillingOutcome::Unknown { reported_cost_picos, .. } => {
                            s.unknown += 1;
                            s.largest = s.largest.max(reported_cost_picos.unwrap_or_default());
                        }
                        BillingOutcome::VerifiedZero { .. } | BillingOutcome::NotMetered => {}
                    }
                }
                Record::Intent { id, effect: Effect::Model(m) }
                    if m.api == Api::Chat && thread.is_open(id) =>
                {
                    s.unknown += 1
                }
                _ => {}
            }
        }
        Ok(s)
    }

    /// Settled cost, plus the largest known cost for each unknown one. `None` if nothing is known
    /// to estimate by. Too large to compute is an error, not `None`.
    pub fn estimate(&self) -> Result<Option<PicoUsd>, String> {
        if self.unknown > 0 && self.largest.is_zero() {
            return Ok(None);
        }
        let placeholders = self
            .largest
            .as_picos()
            .checked_mul(i128::from(self.unknown))
            .ok_or("the estimated spending is too large to compute")?;
        self.settled.checked_add(PicoUsd::from_picos(placeholders)?).map(Some)
    }

    pub fn is_nothing(&self) -> bool {
        self.settled.is_zero() && self.unknown == 0
    }

    /// Whether another request may start. `consent` is the operator's word for this run only.
    pub fn may_go_on(&self, stop: &StopConfig, consent: bool) -> Result<(), String> {
        let (_, line) = stop.amounts()?;
        match self.estimate()? {
            None if consent => Ok(()),
            None => Err(format!(
                "stopped: {} earlier call(s) have an unknown cost, and no known cost to estimate \
                 it by. Check the provider's record, then use --accept-unknown-cost to go on",
                self.unknown
            )),
            Some(e) if e >= line => Err(format!(
                "stopped: this thread's estimated spending {e} has reached the stop line {line}. \
                 Settled: {}. Unknown costs: {}",
                self.settled, self.unknown
            )),
            Some(_) => Ok(()),
        }
    }
}
