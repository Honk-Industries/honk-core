//! What a thread has cost, and when to stop.
//!
//! Three amounts, never merged: what providers reported, how many costs are unknown, and an
//! estimate that exists only to decide whether to go on. The stop line is not a cap. A request
//! already sent, or a cost nobody reported, can take the real total past it by any amount.

use crate::config::{Billing, StopConfig};
use crate::context::Context;
use crate::frame::Tail;
use crate::http_client::ReplyStatus;
use crate::journal::{shortened, Effect, Outcome, Record, Thread};
use crate::money::{BillingOutcome, PicoUsd};
use crate::picture::TOKENS;
use crate::{follow, helpers, journal};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spend {
    pub settled: PicoUsd,
    /// Calls that may have cost something nobody reported.
    pub unknown: u32,
    /// Calls of helpers that are still going on.
    pub under_way: u32,
    /// Searches that were sent. No service says what one costs, so this stands beside the costs and is in none.
    pub searches: u32,
    /// What they come to by the price in the settings of the day. For the stop line alone.
    searched: PicoUsd,
    largest: PicoUsd,
}

/// `1 search`, `3 searches`.
pub fn searches(n: u32) -> String {
    format!("{n} {}", if n == 1 { "search" } else { "searches" })
}

impl Spend {
    pub fn of(thread: &Thread) -> Result<Self, String> {
        Self::of_records(&thread.records, thread)
    }

    /// Of some records of a thread.
    pub fn of_records(records: &[Record], thread: &Thread) -> Result<Self, String> {
        let mut s = Self::default();
        for r in records {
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
                Record::Intent { id, effect: Effect::Search(sent) } => {
                    let of_it = |r: &&Record| matches!(r, Record::Receipt { id: of, .. } if of == id);
                    let end = records.iter().find(of_it);
                    if !matches!(end, Some(Record::Receipt { outcome: Outcome::Search(e), .. }) if !e.sent) {
                        s.searches += 1;
                        s.searched = s.searched.checked_add(PicoUsd::parse_decimal_str(&sent.price_usd, false)?)?;
                    }
                }
                Record::Intent { id, effect: Effect::Model(m) } if m.may_cost() && thread.is_open(id) => s.unknown += 1,
                _ => {}
            }
        }
        Ok(s)
    }

    /// Of a thread together with everybody who shares its stop line: its helpers or, for a helper, its
    /// lead and the others. What one of them has under way is not unknown yet.
    pub fn of_all(thread: &Thread, dir: &Path) -> Result<Self, String> {
        let mut all = Self::of(thread)?;
        for other in helpers::family(dir).iter().filter(|d| *d != dir) {
            let bad = |e: String| format!("what {} cost cannot be read: {e}", helpers::called(other));
            let busy = follow::at_work(other).map_err(bad)?;
            // One that was only just begun has nothing on record.
            if !other.join(journal::FILE).is_file() {
                continue;
            }
            let (t, tail) = journal::read(other).map_err(bad)?;
            if let Tail::Corrupt { detail, .. } = tail {
                return Err(bad(detail));
            }
            let mut s = Self::of(&t)?;
            if busy && s.unknown > 0 && t.awaits_reply() {
                (s.unknown, s.under_way) = (s.unknown - 1, 1);
            }
            all.settled = all.settled.checked_add(s.settled)?;
            all.largest = all.largest.max(s.largest);
            all.unknown += s.unknown;
            all.under_way += s.under_way;
            all.searches += s.searches;
            all.searched = all.searched.checked_add(s.searched)?;
        }
        Ok(all)
    }

    /// Whether a model on this computer has answered here, and always for nothing. Something there
    /// may pass requests on to somebody who is paid, and only its answers tell.
    pub fn local_is_free(thread: &Thread) -> bool {
        let (mut local, mut free) = (false, false);
        for r in &thread.records {
            match r {
                Record::Intent { effect: Effect::Model(m), .. } => local = m.billing == Some(Billing::Local),
                Record::Receipt { outcome: Outcome::Model(m), .. } if local => {
                    let answered = m.status == ReplyStatus::Completed;
                    match &m.billing {
                        BillingOutcome::VerifiedZero { .. } => free |= answered,
                        BillingOutcome::Unknown { reported_cost_picos: None, .. } if !answered => {}
                        _ => return false,
                    }
                }
                _ => {}
            }
        }
        free
    }

    /// Settled cost, plus the largest known cost for each unknown one and what searches come to. `None` if nothing is known
    /// to estimate by. Too large to compute is an error, not `None`.
    pub fn estimate(&self) -> Result<Option<PicoUsd>, String> {
        if self.unknown > 0 && self.largest.is_zero() {
            return Ok(None);
        }
        let placeholders = self
            .largest
            .as_picos()
            .checked_mul(i128::from(self.unknown) + i128::from(self.under_way))
            .ok_or("the estimated spending is too large to compute")?;
        self.settled.checked_add(PicoUsd::from_picos(placeholders)?)?.checked_add(self.searched).map(Some)
    }

    /// As it stands beside a cost.
    pub fn searched_for(&self) -> String {
        format!("{} at a price nobody reported", searches(self.searches))
    }

    pub fn is_nothing(&self) -> bool {
        self.settled.is_zero() && self.unknown == 0 && self.under_way == 0 && self.searches == 0
    }

    /// Whether another request may start. `consent` is the operator's word for this run only.
    pub fn may_go_on(&self, stop: &StopConfig, consent: bool) -> Result<(), String> {
        let (_, line) = stop.amounts()?;
        match self.estimate()? {
            None if consent => Ok(()),
            None => Err(format!(
                "the cost of {} is unknown and cannot be estimated: check the \
                 provider's record, then accept it with --accept-unknown-cost",
                crate::engine::counted(self.unknown.into(), "earlier request")
            )),
            Some(e) if e >= line => Err(format!(
                "this thread's estimated spending {e} has reached the stop line {line} of its role. \
                 Settled: {}. Unknown costs: {}{}",
                self.settled,
                self.unknown,
                match self.searches {
                    0 => String::new(),
                    n => format!(". {} at the price in the settings", searches(n)),
                }
            )),
            Some(_) => Ok(()),
        }
    }
}

impl Context {
    /// A thread as the next request would hold it.
    pub fn of(thread: &Thread) -> Self {
        let mut c = Self::default();
        thread.records.iter().for_each(|r| c.take(r));
        c
    }

    /// Whether leaving out what commands printed makes room. Less than this is not worth what the
    /// model forgets by it.
    pub fn can_be_shortened(&self) -> bool {
        self.outputs > 0 && self.outputs * 20 >= self.measured.unwrap_or(0) + self.estimated
    }

    pub fn take(&mut self, r: &Record) {
        match r {
            // Another model may count the same text differently.
            Record::Terms(t) => {
                if *self == Self::default() {
                    self.add(t.system.as_ref().map_or(0, String::len));
                }
                self.estimated = self.estimated.saturating_add(self.measured.take().unwrap_or(0));
            }
            Record::Say { text, piped, pictures, .. } => {
                self.add(text.len() + piped.as_ref().map_or(0, String::len));
                let shown = pictures.len() as u64 * TOKENS;
                self.estimated = self.estimated.saturating_add(shown);
                self.outputs = self.outputs.saturating_add(shown);
            }
            Record::Receipt { outcome: Outcome::Tool(t), .. } => {
                self.add(t.content.len());
                let saved =
                    shortened(&t.content, true).map_or(0, |s| t.content.len().saturating_sub(s.len())) as u64 / 4;
                self.outputs = self.outputs.saturating_add(saved);
                self.rest = self.rest.saturating_sub(saved);
            }
            // What was counted holds more than can be told by length, but never less than is left.
            Record::Shortened { kept } => {
                let all = self.estimated.saturating_add(self.measured.take().unwrap_or(0));
                let kept = kept.map_or(0, |k| k.tokens);
                let gone = std::mem::replace(&mut self.outputs, kept).saturating_sub(kept);
                self.estimated = all.saturating_sub(gone).max(self.rest.saturating_add(kept));
            }
            // With the sentence around them.
            Record::Undone { files, asked, .. } => {
                self.add(130 + asked.len() + files.iter().map(|f| f.len() + 2).sum::<usize>())
            }
            Record::Receipt { outcome: Outcome::Model(m), .. } if m.status == ReplyStatus::Completed => {
                let calls = m.tool_calls.iter().map(|c| c.function.arguments.len()).sum::<usize>();
                self.add(m.text.len() + calls);
                if let Some(sent) = m.prompt_tokens {
                    self.measured = Some(sent.saturating_add(m.completion_tokens.unwrap_or(0)));
                    self.estimated =
                        if m.completion_tokens.is_some() { 0 } else { (m.text.len() + calls).div_ceil(4) as u64 };
                }
            }
            _ => {}
        }
    }
}
