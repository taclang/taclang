//! Resources must be spent: the OODAA loop's spend rule (docs/LOOP.md "Resources must be spent", REFERENCE.md sections 3
//! and 12, checks 70 and 71).
//!
//! Every strategy or tactics game has resources that must be spent to win. A store left full while its income runs on
//! is lost tempo (BAR's metal and energy, renewable); a finite field mined too slowly is a lead given away (depletable);
//! and where nothing comes back (finite: munitions, fuel, airframes) a resource left unused while something dearer is
//! lost was spent for nothing: a flight group that still carries its missiles when it loses an aircraft should have used
//! them more generously. What counts as unspent depends on the game and the situation; that the program says so, and
//! answers it, does not. So where a binding declares spendable resources (`resource metal: renewable stock metal_stock
//! worth 1;`), the language makes the rule part of every player's loop:
//!
//! - **the policy exists** (check 70): the root strategy declares, for every resource of its binding, when it counts as
//!   unspent: `spend R above e [for d] [unless C]` (its stock above a threshold, the renewable shape) or `spend R when T
//!   [for d] [unless C]` (any trigger: a loss while the resource stood unused, a carrier under threat, a stock that
//!   cannot be spent before the end). Threshold, trigger and duration are the program's (expressions and a time: game-
//!   and situation-dependent); the reserve `C` is the one accepted reason to hold: a larger investment saved for, the
//!   munitions kept for the threat still to come. It must be written where it is meant;
//! - **it is answered** (check 71): for every resource some decision form reads `unspent(R)` (a rule, a goal, a
//!   reaction, directly or through its defines and text queries, or a loop's assess), or a reaction answers the event
//!   `on unspent(R)`;
//! - **the runtime raises it** (observe): at the start of each full think the host calls `Floats::update`. A resource
//!   whose trigger has held for the duration, with no reserve holding, is unspent: the event `unspent(R)` is raised as
//!   it starts and again each further duration while it lasts (at once and at every think where the duration is 0), and
//!   the fact `unspent(R)` holds while it lasts (the host keeps it, `Spend::fact`). The reserve holding, or the trigger
//!   failing, ends it and starts the duration again;
//! - **assess's evidence**: each `Reading` (per think: the trigger's reading, the reserve, how long) and each `Float`
//!   (per game: the ticks unspent, the ticks held in reserve, the times it began) go into the host's decision record.
//!
//! The binding's `worth` gives each resource a value relative to the others (`resource_worth(R)`, a plain number), so a
//! policy can weigh the cheap against the dear. A binding without resources (a board game, say) is not touched, and a
//! text set without a root strategy (a library, a test's rule set) runs no loop and needs no policy.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::ast::{Expr, Form, FormKind, LoopItem, Reason, ResourceKind, C};
use super::binding::{Binding, UNSPENT};
use super::check::{all_exprs, Class, Diag, Sev};
use super::compile::{Fault, Func, Host, Val, MILLI};

/// A spend policy's trigger as the runtime calls it.
pub enum Trigger {
    /// `above e`: the stock `q(self)` above the threshold.
    Above { stock: Arc<Func>, above: Arc<Func> },
    /// `when T`: the condition.
    When(Arc<Func>),
}

/// One spend policy as the runtime reads it: the root's `spend` line, lowered (`tree.rs`).
pub struct Spend {
    pub resource: String,
    pub kind: ResourceKind,
    /// The resource as a value (`Val::Ent(ENUM_KIND, i)`, a value of the enum `resource`): the argument of the event
    /// and of the fact `unspent`.
    pub value: Val,
    pub trigger: Trigger,
    /// The duration, in the binding's time precision (thousandths of a tick; `None`: at once).
    pub dur: Option<Arc<Func>>,
    /// The reserve.
    pub unless: Option<Arc<Func>>,
    /// The host's id of the fact `unspent` (`None`: its table keeps no such fact).
    pub fact: Option<u16>,
    pub line: u32,
}

impl std::fmt::Debug for Spend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spend")
            .field("resource", &self.resource)
            .field("kind", &self.kind)
            .field("value", &self.value)
            .field(
                "trigger",
                &match self.trigger {
                    Trigger::Above { .. } => "above",
                    Trigger::When(_) => "when",
                },
            )
            .field("reserve", &self.unless.is_some())
            .field("fact", &self.fact)
            .field("line", &self.line)
            .finish()
    }
}

/// One resource's spending as the runtime keeps it, over the game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Float {
    /// Since when the trigger has held with no reserve (`None`: it does not).
    pub over_since: Option<i64>,
    /// Since when it is unspent (the duration passed; `None`: it is not).
    pub since: Option<i64>,
    /// When `unspent(R)` was last raised.
    pub raised: Option<i64>,
    /// Ticks it was unspent, ticks its trigger held while the reserve held, the times it began to be unspent.
    pub unspent: i64,
    pub reserved: i64,
    pub episodes: u32,
    /// The last update and whether the reserve held its trigger then (the time since counts to the state found then).
    pub last: Option<i64>,
    pub reserving: bool,
}

/// One resource at one think: what the record shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub resource: String,
    pub value: Val,
    /// The stock and the threshold of an `above` trigger (thousandths; `None`: no value, or a `when` trigger).
    pub stock: Option<i64>,
    pub above: Option<i64>,
    /// The trigger held; the reserve held; it is unspent; ticks since it began (0: it is not).
    pub over: bool,
    pub reserve: bool,
    pub unspent: bool,
    pub for_ticks: i64,
    /// `unspent(R)` was raised this think.
    pub raised: bool,
    /// A fault in the trigger, the duration or the reserve (the resource keeps its state).
    pub fault: Option<Fault>,
}

/// The spending of one player's resources (the host keeps one per player and calls `update` at each full think).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Floats {
    pub by: BTreeMap<String, Float>,
}

impl Floats {
    /// Updates every resource at `now` (the host's ticks) and gives this think's readings, in the policies' order. A
    /// reading with `raised` is an event `unspent(R)` for the host to raise; one with `unspent` is the fact
    /// `unspent(R)` holding this think.
    pub fn update(&mut self, spends: &[Spend], h: &dyn Host, now: i64) -> Vec<Reading> {
        let mut out = Vec::new();
        for s in spends {
            let st = self.by.entry(s.resource.clone()).or_default();
            let dt = st.last.map_or(0, |l| (now - l).max(0));
            if st.since.is_some() {
                st.unspent += dt;
            }
            if st.reserving {
                st.reserved += dt;
            }
            st.last = Some(now);
            let mut r = Reading {
                resource: s.resource.clone(),
                value: s.value.clone(),
                stock: None,
                above: None,
                over: false,
                reserve: false,
                unspent: st.since.is_some(),
                for_ticks: st.since.map_or(0, |t| now - t),
                raised: false,
                fault: None,
            };
            // (trigger held, stock, threshold, reserve held, duration in ticks)
            type Read = (bool, Option<i64>, Option<i64>, bool, i64);
            let read = || -> Result<Read, Fault> {
                let (over, stock, above) = match &s.trigger {
                    Trigger::Above { stock, above } => {
                        let stock = stock.call(h, &[])?.num();
                        let above = above.call(h, &[])?.num();
                        (
                            matches!((stock, above), (Some(a), Some(b)) if a > b),
                            stock,
                            above,
                        )
                    }
                    Trigger::When(c) => (matches!(c.call(h, &[])?, Val::Bool(true)), None, None),
                };
                let reserve = match &s.unless {
                    Some(u) => matches!(u.call(h, &[])?, Val::Bool(true)),
                    None => false,
                };
                let dur = match &s.dur {
                    Some(d) => d.call(h, &[])?.num().unwrap_or(0) / MILLI,
                    None => 0,
                };
                Ok((over, stock, above, reserve, dur.max(0)))
            };
            match read() {
                // A fault decides nothing: the resource keeps its state.
                Err(f) => r.fault = Some(f),
                Ok((over, stock, above, reserve, dur)) => {
                    r.stock = stock;
                    r.above = above;
                    r.over = over;
                    r.reserve = reserve;
                    st.reserving = over && reserve;
                    if over && !reserve {
                        let from = *st.over_since.get_or_insert(now);
                        if now - from >= dur {
                            match st.since {
                                None => {
                                    st.since = Some(now);
                                    st.episodes += 1;
                                    st.raised = Some(now);
                                    r.raised = true;
                                }
                                Some(_) => {
                                    // Again each further duration (every think for a duration of 0).
                                    if st.raised.is_none_or(|t| now - t >= dur.max(1)) {
                                        st.raised = Some(now);
                                        r.raised = true;
                                    }
                                }
                            }
                        }
                    } else {
                        st.over_since = None;
                        st.since = None;
                        st.raised = None;
                    }
                    r.unspent = st.since.is_some();
                    r.for_ticks = st.since.map_or(0, |t| now - t);
                }
            }
            out.push(r);
        }
        out
    }

    /// Is the resource unspent now?
    pub fn unspent(&self, resource: &str) -> bool {
        self.by.get(resource).is_some_and(|f| f.since.is_some())
    }
}

/// Which resources a form's reads of `unspent` answer: every resource (a read whose argument is not a resource named as
/// a value, a reaction `on unspent(R)`), or the ones named.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    pub all: bool,
    pub named: BTreeSet<String>,
}

impl Answers {
    pub fn covers(&self, r: &str) -> bool {
        self.all || self.named.contains(r)
    }

    fn is_empty(&self) -> bool {
        !self.all && self.named.is_empty()
    }
}

/// The reads of `unspent` in an expression, through the defines and text queries it reads.
fn reads(e: &Expr, b: &Binding, seen: &mut BTreeSet<String>, out: &mut Answers) {
    match e {
        Expr::Call { name, args, .. } if name == UNSPENT => match args.first().map(|a| &a.e) {
            Some(Expr::Path { parts, .. })
                if parts.len() == 1 && b.resources.iter().any(|r| r.name == parts[0]) =>
            {
                out.named.insert(parts[0].clone());
            }
            _ => out.all = true,
        },
        Expr::Call { name, .. } => {
            if let Some(d) = b.defines.get(name) {
                if seen.insert(name.clone()) {
                    reads(&d.e, b, seen, out);
                }
            }
        }
        Expr::Path { parts, .. } if parts.len() == 1 => {
            if let Some(d) = b.defines.get(&parts[0]) {
                if seen.insert(parts[0].clone()) {
                    reads(&d.e, b, seen, out);
                }
            }
        }
        _ => {}
    }
    for c in e.children() {
        reads(c, b, seen, out);
    }
}

/// What a form answers: a rule's, a goal's or a reaction's reads of `unspent` (a reaction on `unspent` answers every
/// resource), a loop's assess's (its `continue while`, `abort` and `change`; `abort on unspent` and `change on unspent`
/// every resource). Constraints and the root's own spend lines answer nothing.
pub fn answers(f: &Form, b: &Binding) -> Answers {
    let mut out = Answers::default();
    let mut seen = BTreeSet::new();
    match f.kind {
        FormKind::Rule | FormKind::Goal | FormKind::Reaction => {
            if f.event.as_ref().is_some_and(|e| e.0 == UNSPENT) {
                out.all = true;
            }
            for e in all_exprs(f) {
                reads(e, b, &mut seen, &mut out);
            }
        }
        FormKind::Strategy | FormKind::Campaign | FormKind::Tactic => {
            for c in &f.clauses {
                let C::Block(kw, items) = &c.c else { continue };
                if kw != "assess" {
                    continue;
                }
                for i in items {
                    match i {
                        LoopItem::Continue(e, _)
                        | LoopItem::Abort(Reason::When(e), _)
                        | LoopItem::Change(Reason::When(e), _, _)
                        | LoopItem::Propose(Reason::When(e), _, _) => {
                            reads(e, b, &mut seen, &mut out)
                        }
                        LoopItem::Abort(Reason::On(ns), _)
                        | LoopItem::Change(Reason::On(ns), _, _)
                        | LoopItem::Propose(Reason::On(ns), _, _)
                            if ns.iter().any(|n| n == UNSPENT) =>
                        {
                            out.all = true
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Each resource of the binding with the forms that answer it, in the texts' order.
pub fn answering(forms: &[&Form], b: &Binding) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = b
        .resources
        .iter()
        .map(|r| (r.name.clone(), Vec::new()))
        .collect();
    for f in forms {
        let a = answers(f, b);
        if a.is_empty() {
            continue;
        }
        for (r, v) in out.iter_mut() {
            if a.covers(r) && !v.contains(&f.name) {
                v.push(f.name.clone());
            }
        }
    }
    out
}

/// Checks 70 and 71 over the loaded texts (each finding with the form it belongs to: its name and line). Where the
/// binding declares resources and the texts have a root strategy: every resource has a spend policy in the root (70),
/// and some form answers each resource's `unspent` (71). Both are errors.
pub fn check_set(forms: &[&Form], b: &Binding) -> Vec<(String, u32, Diag)> {
    let mut out = Vec::new();
    if b.resources.is_empty() {
        return out;
    }
    let Some(root) = forms.iter().find(|f| f.kind == FormKind::Strategy) else {
        return out;
    };
    let spend_line = |r: &str| {
        root.clauses.iter().find_map(|c| match &c.c {
            C::Spend { resource, .. } if resource == r => Some(c.line),
            _ => None,
        })
    };
    let answered = answering(forms, b);
    for r in &b.resources {
        let (n, kind) = (&r.name, r.kind.word());
        let Some(line) = spend_line(n) else {
            let shape = match r.kind {
                ResourceKind::Renewable => format!("`spend {n} above <threshold> for <duration> [unless <reserve>]` (its stock `{}(self)`)", r.stock),
                _ => format!("`spend {n} when <trigger> [for <duration>] [unless <reserve>]` (for example: a dearer asset lost while it stood unused)"),
            };
            out.push((
                root.name.clone(),
                root.line,
                Diag {
                    line: root.line,
                    sev: Sev::Error,
                    class: Class::Check,
                    check: Some(70),
                    msg: format!("the binding's {kind} resource `{n}` has no spend policy: the root `{}` declares {shape} (resources must be spent: when it counts as unspent is the program's, that it says so the language's)", root.name),
                },
            ));
            continue;
        };
        if answered.get(n).is_none_or(|v| v.is_empty()) {
            out.push((
                root.name.clone(),
                root.line,
                Diag {
                    line,
                    sev: Sev::Error,
                    class: Class::Check,
                    check: Some(71),
                    msg: format!("no form answers `unspent({n})`: a rule, goal or reaction reads it (directly or through a define or text query), a reaction answers `on unspent(R)`, or a loop's assess reads it (the runtime raises it when the spend policy's trigger holds; an unspent resource nothing answers is a defect)"),
                },
            ));
        }
    }
    out
}
