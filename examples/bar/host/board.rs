// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handovers between loops: the requests an instance of a loop per element sends up (`escalate`, an option of its
//! parent's authority) and their answers, and each instance's pending proposal and plan. Kept in the world, so the
//! binding's reads see them (`requests()`, `my_request(O)`, `proposed(O)`, `plan_is(P)`, ...); changed by the runtime
//! only (assess and the arbiter).

use std::collections::BTreeMap;

use taclang::compile::Val;

/// A request's state (the binding's `rq_verdict` values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Open,
    Granted,
    Later,
    Refused,
    NoAnswer,
}

impl Verdict {
    /// The enum value's name.
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Open => "rq_open",
            Verdict::Granted => "rq_granted",
            Verdict::Later => "rq_later",
            Verdict::Refused => "rq_refused",
            Verdict::NoAnswer => "rq_none",
        }
    }

    pub fn by_name(name: &str) -> Option<Verdict> {
        [
            Verdict::Open,
            Verdict::Granted,
            Verdict::Later,
            Verdict::Refused,
            Verdict::NoAnswer,
        ]
        .into_iter()
        .find(|v| v.name() == name)
    }
}

/// One request: an instance's escalation to an ancestor loop.
#[derive(Debug, Clone)]
pub struct Request {
    pub id: u32,
    /// The asking instance, its loop and its key.
    pub from: u32,
    pub from_li: usize,
    pub key: Val,
    /// The addressee: a loop `for self` (by index) and its name.
    pub to_li: usize,
    pub to_label: String,
    /// The option it was sent for (its name as written).
    pub option: String,
    /// The asks' kinds (`assets`, `authority`, `decide`) and the assets' values (thousandths) with their kinds.
    pub ask_kinds: Vec<&'static str>,
    pub assets: Vec<(i64, String)>,
    /// The second and the full think it was made.
    pub made: i64,
    pub think: u64,
    pub verdict: Verdict,
    /// `rq_later`: the second until which it stays held.
    pub until: Option<i64>,
    pub choice: Option<String>,
    pub units: Vec<i64>,
}

/// An instance's pending proposal: its options in the fixed order, each with whether it is the instance's own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pending {
    pub options: Vec<(String, bool)>,
}

/// The handovers' state.
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub on: bool,
    pub requests: BTreeMap<u32, Request>,
    pub last: u32,
    pub proposals: BTreeMap<u32, Pending>,
    pub plans: BTreeMap<u32, String>,
    /// `host.place_reach_elmos` (default 600) in thousandths: the place situation's reach.
    pub place_reach_milli: i64,
}

impl Board {
    /// Is a request of the instance for the option still open, or held `later` until a time not yet passed? Then the
    /// option is not sent again.
    pub fn pending_for(&self, inst: u32, option: &str, now: i64) -> bool {
        self.requests.values().any(|r| {
            r.from == inst
                && r.option == option
                && match r.verdict {
                    Verdict::Open => true,
                    Verdict::Later => r.until.is_some_and(|u| now < u),
                    _ => false,
                }
        })
    }

    /// The instance's latest request for the option.
    pub fn latest(&self, inst: u32, option: &str) -> Option<u32> {
        self.requests
            .values()
            .filter(|r| r.from == inst && r.option == option)
            .map(|r| r.id)
            .max()
    }

    /// The open requests addressed to a loop, ascending.
    pub fn open_to(&self, li: usize) -> Vec<u32> {
        self.requests
            .values()
            .filter(|r| r.to_li == li && r.verdict == Verdict::Open)
            .map(|r| r.id)
            .collect()
    }

    /// An instance ended: its proposal, plan and requests go (no one asks any more, and no one reads the answers).
    pub fn end_inst(&mut self, inst: u32) {
        self.proposals.remove(&inst);
        self.plans.remove(&inst);
        self.requests.retain(|_, r| r.from != inst);
    }
}
