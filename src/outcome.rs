//! Assess's structured outcomes: a loop's `continue while C [margin m(...) against e] [trend d]`,
//! `abort (when C | on e) [frees ...]`, `change (when C | on e) (to plan ... | propose { deficit ...; option ...; })`,
//! each with `inform report(...) [if C]`, lowered once with the loop (`tree::lower_loop`) and evaluated at the end of
//! the loop's cycle (`evaluate`). Game-free: the binding's runtime applies the result.
//!
//! - **The order**: the first `abort` whose reason holds ends the loop (its result says what it frees); else the first
//!   `change` whose reason holds makes a change (to a plan, or a proposal); else the loop continues while its `continue
//!   while` holds (with the margin and the trend), and ends when it fails. An `on e` reason holds when an event of that
//!   name came this think.
//! - **A proposal**: the deficit (the metric's reading against the needed value) and its options, **listed** in a
//!   fixed order: own authority first, then by the expected effect (the larger first for a deficit `>=`, the smaller for
//!   `<=`; none last), then by name. Assess never ranks them by a score and never chooses: the next cycle's Decide does.
//! - **escalate** is one option's body: the runtime wakes the ancestor it names for an early cycle; the ancestor's Decide
//!   answers (granted, chosen or refused), the child hears `escalation_answered` at its next cycle.
//! - **inform** carries a report up with any outcome (the outcome taken's own `inform`s).

use std::sync::Arc;

use super::ast::StdType;
use super::compile::{Fault, Func, Host, Val};
use super::situ::{self, MetricFunc, Reading};

/// A metric read the outcome evaluates as a reading (a margin's, a deficit's).
pub struct MetricCall {
    /// `force_ratio(situation(F), opponent, remembered)` as written.
    pub label: String,
    pub metric: Arc<MetricFunc>,
    pub args: Vec<Func>,
}

impl MetricCall {
    /// The reading and the read's arguments (the situation first).
    pub fn read(&self, h: &dyn Host, loop_args: &[Val]) -> Result<(Reading, Vec<Val>), Fault> {
        let vals = self
            .args
            .iter()
            .map(|a| a.call(h, loop_args))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((self.metric.read(h, &vals)?, vals))
    }
}

pub enum Reason {
    When(Func),
    On(Vec<String>),
}

pub struct InformDef {
    pub report: String,
    pub args: Vec<Func>,
    pub cond: Option<Func>,
}

pub enum AskDef {
    /// `assets e of kind`.
    Assets(Func, String),
    /// `authority claim` (the claim as written).
    Authority(String),
    /// `decide { a, b }`.
    Decide(Vec<String>),
}

pub struct EscalateDef {
    /// `parent`, `root` or an ancestor loop's name.
    pub to: String,
    pub asks: Vec<AskDef>,
}

pub struct OptionDef {
    pub name: String,
    /// The option's action or plan as written (`concentrate(reserve, at: H)`), or `escalate`.
    pub what: String,
    pub escalate: Option<EscalateDef>,
    pub cost: Option<Func>,
    pub effect: Option<Func>,
    pub own: bool,
}

pub struct ProposalDef {
    pub deficit: MetricCall,
    /// `>=` (the reading must reach the needed value) or `<=`.
    pub at_least: bool,
    pub needed: Func,
    pub options: Vec<OptionDef>,
    /// `propose from T [max k]`.
    pub from: Option<FromDef>,
}

/// `propose from T [max k]`: after the written options, T's matching rows for the deficit's situation (or the instances
/// within it) with an effect on the deficit's metric, in rank order, up to k (else `proposal max`) in all.
pub struct FromDef {
    pub table: Arc<super::respond::Table>,
    pub max: Option<Func>,
    /// The binding's `proposal max` (3 when none).
    pub limit: usize,
}

pub struct ContinueDef {
    pub margin: Option<(MetricCall, Func)>,
    /// The trend's window, ticks.
    pub trend: Option<i64>,
    pub informs: Vec<InformDef>,
}

pub struct AbortDef {
    pub reason: Reason,
    pub frees: Vec<String>,
    pub informs: Vec<InformDef>,
}

pub struct ChangeDef {
    pub reason: Reason,
    /// `change ... to plan ...` (the plan as written).
    pub to: Option<String>,
    pub proposal: Option<ProposalDef>,
    pub informs: Vec<InformDef>,
}

/// A loop's assess outcomes besides its plain `continue while` (which stays `TreeLoop::alive`).
#[derive(Default)]
pub struct Outcomes {
    pub cont: Option<ContinueDef>,
    pub aborts: Vec<AbortDef>,
    pub changes: Vec<ChangeDef>,
}

impl std::fmt::Debug for Outcomes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Outcomes {{ continue: {}, aborts: {}, changes: {} }}",
            self.cont.is_some(),
            self.aborts.len(),
            self.changes.len()
        )
    }
}

impl Outcomes {
    pub fn is_empty(&self) -> bool {
        self.cont.is_none() && self.aborts.is_empty() && self.changes.is_empty()
    }
}

// ----------------------------------------------------------------------------- results

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Continue,
    Abort,
    Change,
    /// The `continue while` failed: the loop ends.
    End,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Continue => "continue",
            Kind::Abort => "abort",
            Kind::Change => "change",
            Kind::End => "end",
        }
    }
}

/// A margin: the reading against its bar, normalised (a ratio's log-ratio), and its trend over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Margin {
    pub metric: String,
    pub reading: Reading,
    pub bar: i64,
    /// Thousandths of the normalised form (`None`: no data).
    pub margin: Option<i64>,
    /// The metric's slope per second over the trend's window (thousandths of its unit; `None`: no trend asked, or too
    /// few recorded values).
    pub trend: Option<i64>,
    /// While the margin is positive and falling: the seconds until it crosses 0 at this slope (an early warning).
    pub cross_s: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Escalation {
    /// `parent`, `root` or the ancestor's name.
    pub to: String,
    /// What it asks, as the record prints it (`assets 600 of effector_unit`, `authority units(holders)`, `decide {a, b}`).
    pub asks: Vec<String>,
    /// Its `assets e of k` asks as values: (e in thousandths of its unit, k), for the ancestor's decide (a grant, say);
    /// one whose value had no number is left out.
    pub assets: Vec<(i64, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub what: String,
    pub own: bool,
    pub cost: Option<i64>,
    pub effect: Option<i64>,
    pub escalate: Option<Escalation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// The deficit: the metric, its reading, the needed value, `>=` or `<=`.
    pub metric: String,
    pub reading: Reading,
    pub needed: i64,
    pub at_least: bool,
    /// In the fixed order (own authority first, then the expected effect, then the name).
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub name: String,
    pub args: Vec<Val>,
}

/// What a loop's assess gave this cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssessResult {
    pub kind: Kind,
    /// The reason as written (`when ...` / `on e`), or the continue's.
    pub reason: String,
    pub margin: Option<Margin>,
    /// abort's `frees`, as written.
    pub frees: Vec<String>,
    /// change's `to plan`, as written.
    pub to: Option<String>,
    pub proposal: Option<Proposal>,
    pub informs: Vec<Report>,
    pub faults: Vec<String>,
}

impl AssessResult {
    /// An assessment that says only its kind and why.
    fn new(kind: Kind, reason: String) -> AssessResult {
        AssessResult {
            kind,
            reason,
            margin: None,
            frees: Vec::new(),
            to: None,
            proposal: None,
            informs: Vec::new(),
            faults: Vec::new(),
        }
    }
}

fn holds(
    r: &Reason,
    h: &dyn Host,
    args: &[Val],
    events: &[&str],
    faults: &mut Vec<String>,
) -> bool {
    match r {
        Reason::On(names) => names.iter().any(|n| events.contains(&n.as_str())),
        Reason::When(f) => match f.call(h, args) {
            Ok(v) => v == Val::Bool(true),
            Err(e) => {
                faults.push(format!("line {}: {}", e.line, e.msg));
                false
            }
        },
    }
}

fn reason_text(r: &Reason) -> String {
    match r {
        Reason::On(n) => format!("on {}", n.join(", ")),
        Reason::When(f) => format!("when (line {})", f.line),
    }
}

fn informs(
    defs: &[InformDef],
    h: &dyn Host,
    args: &[Val],
    faults: &mut Vec<String>,
) -> Vec<Report> {
    let mut out = Vec::new();
    for d in defs {
        if let Some(c) = &d.cond {
            match c.call(h, args) {
                Ok(Val::Bool(true)) => {}
                Ok(_) => continue,
                Err(e) => {
                    faults.push(format!("line {}: {}", e.line, e.msg));
                    continue;
                }
            }
        }
        let vals: Result<Vec<Val>, Fault> = d.args.iter().map(|a| a.call(h, args)).collect();
        match vals {
            Ok(v) => out.push(Report {
                name: d.report.clone(),
                args: v,
            }),
            Err(e) => faults.push(format!("line {}: {}", e.line, e.msg)),
        }
    }
    out
}

fn num(f: &Func, h: &dyn Host, args: &[Val], faults: &mut Vec<String>) -> Option<i64> {
    match f.call(h, args) {
        Ok(Val::Num(n)) => Some(n),
        Ok(_) => None,
        Err(e) => {
            faults.push(format!("line {}: {}", e.line, e.msg));
            None
        }
    }
}

/// The candidates of a proposal in the fixed order: own authority first, then the expected effect (the larger first
/// for a deficit `>=`, the smaller for `<=`; none last), then the name.
pub fn order(cands: &mut [Candidate], at_least: bool) {
    cands.sort_by(|a, b| {
        let eff = |c: &Candidate| match c.effect {
            Some(e) => (0, if at_least { -e } else { e }),
            None => (1, 0),
        };
        (!a.own, eff(a), &a.name).cmp(&(!b.own, eff(b), &b.name))
    });
}

/// Evaluates a loop's outcomes at the end of its cycle (see the module comment). `alive`: its `continue while` (`None`:
/// it has none); `args`: the loop's parameters; `events`: the event names of this think; `now` in ticks.
pub fn evaluate(
    o: &Outcomes,
    alive: Option<bool>,
    h: &dyn Host,
    args: &[Val],
    events: &[&str],
    now: i64,
    step_ms: i64,
) -> AssessResult {
    let mut faults = Vec::new();
    let base = AssessResult::new;
    for a in &o.aborts {
        if holds(&a.reason, h, args, events, &mut faults) {
            let mut r = base(Kind::Abort, reason_text(&a.reason));
            r.frees = a.frees.clone();
            r.informs = informs(&a.informs, h, args, &mut faults);
            r.faults = faults;
            return r;
        }
    }
    for c in &o.changes {
        if !holds(&c.reason, h, args, events, &mut faults) {
            continue;
        }
        let mut r = base(Kind::Change, reason_text(&c.reason));
        r.to = c.to.clone();
        if let Some(p) = &c.proposal {
            match p.deficit.read(h, args) {
                Ok((reading, vals)) => {
                    let needed = num(&p.needed, h, args, &mut faults).unwrap_or(0);
                    let mut cands: Vec<Candidate> = p
                        .options
                        .iter()
                        .map(|op| Candidate {
                            name: op.name.clone(),
                            what: op.what.clone(),
                            own: op.own,
                            cost: op.cost.as_ref().and_then(|f| num(f, h, args, &mut faults)),
                            effect: op
                                .effect
                                .as_ref()
                                .and_then(|f| num(f, h, args, &mut faults)),
                            escalate: op.escalate.as_ref().map(|x| {
                                let mut assets = Vec::new();
                                let asks = x
                                    .asks
                                    .iter()
                                    .map(|a| {
                                        let n = match a {
                                            AskDef::Assets(f, k) => {
                                                let n = num(f, h, args, &mut faults);
                                                if let Some(n) = n {
                                                    assets.push((n, k.clone()));
                                                }
                                                n
                                            }
                                            _ => None,
                                        };
                                        ask_text(a, n)
                                    })
                                    .collect();
                                Escalation {
                                    to: x.to.clone(),
                                    asks,
                                    assets,
                                }
                            }),
                        })
                        .collect();
                    // The table's rows after the written options: the rank chose which enter, the fixed order lists
                    // them.
                    if let (Some(fd), Some(s)) = (&p.from, vals.first()) {
                        let limit = fd
                            .max
                            .as_ref()
                            .and_then(|f| num(f, h, args, &mut faults))
                            .map_or(fd.limit, |v| (v / super::compile::MILLI).max(0) as usize);
                        match fd
                            .table
                            .proposal_rows(h, s, &p.deficit.metric.name, p.at_least)
                        {
                            Ok(rows) => {
                                for c in rows.into_iter().take(limit.saturating_sub(cands.len())) {
                                    let effect = c
                                        .effects
                                        .iter()
                                        .find(|e| e.metric == p.deficit.metric.name)
                                        .map(|e| e.expected);
                                    cands.push(Candidate {
                                        name: format!("{}.{}", c.table, c.row),
                                        what: c.what,
                                        own: c.own,
                                        cost: c.cost,
                                        effect,
                                        escalate: c.escalate.map(|(to, asks)| Escalation {
                                            to,
                                            asks,
                                            assets: Vec::new(),
                                        }),
                                    });
                                }
                            }
                            Err(e) => faults.push(format!("line {}: {}", e.line, e.msg)),
                        }
                    }
                    order(&mut cands, p.at_least);
                    r.proposal = Some(Proposal {
                        metric: p.deficit.label.clone(),
                        reading,
                        needed,
                        at_least: p.at_least,
                        candidates: cands,
                    });
                }
                Err(e) => faults.push(format!("line {}: {}", e.line, e.msg)),
            }
        }
        r.informs = informs(&c.informs, h, args, &mut faults);
        r.faults = faults;
        return r;
    }
    if alive == Some(false) {
        let mut r = base(Kind::End, "continue while failed".into());
        r.faults = faults;
        return r;
    }
    let mut r = base(Kind::Continue, "continue".into());
    if let Some(c) = &o.cont {
        if let Some((m, against)) = &c.margin {
            match m.read(h, args) {
                Ok((reading, vals)) => {
                    let bar = num(against, h, args, &mut faults).unwrap_or(0);
                    let mg = situ::margin(&m.metric.ty, reading.v, bar);
                    let records = h
                        .assess_view()
                        .map(|p| p.records.to_vec())
                        .unwrap_or_default();
                    let trend = c.trend.and_then(|w| {
                        vals.first().and_then(|s| {
                            situ::trend(&records, s, &m.metric.name, &vals[1..], w, now, step_ms)
                        })
                    });
                    // At this slope (thousandths per s), the seconds until the reading meets its bar.
                    let cross_s = match (reading.v, trend) {
                        (Some(v), Some(t)) if t < 0 && v > bar && m.metric.ty != StdType::Score => {
                            Some((v - bar) / -t)
                        }
                        _ => None,
                    };
                    r.margin = Some(Margin {
                        metric: m.label.clone(),
                        reading,
                        bar,
                        margin: mg,
                        trend,
                        cross_s,
                    });
                }
                Err(e) => faults.push(format!("line {}: {}", e.line, e.msg)),
            }
        }
        r.informs = informs(&c.informs, h, args, &mut faults);
    }
    r.faults = faults;
    r
}

/// A young started instance's outcomes (`at least`): the `abort on E` reasons only (no `continue while`, no
/// `abort when`, no `change`), for an instance younger than its `at least`. The first `abort on` whose event came this
/// think aborts it (its `frees` and `inform`s as in `evaluate`); else it continues.
pub fn evaluate_young(o: &Outcomes, h: &dyn Host, args: &[Val], events: &[&str]) -> AssessResult {
    let mut faults = Vec::new();
    for a in &o.aborts {
        if let Reason::On(names) = &a.reason {
            if names.iter().any(|n| events.contains(&n.as_str())) {
                let mut r = AssessResult::new(Kind::Abort, reason_text(&a.reason));
                r.frees = a.frees.clone();
                r.informs = informs(&a.informs, h, args, &mut faults);
                r.faults = faults;
                return r;
            }
        }
    }
    let mut r = AssessResult::new(Kind::Continue, "continue".into());
    r.faults = faults;
    r
}

/// An ask as the record writes it; `n`: what its assets come to (none: `?`).
pub fn ask_text(a: &AskDef, n: Option<i64>) -> String {
    match a {
        AskDef::Assets(_, k) => format!("assets {} of {k}", n.map_or("?".into(), milli_text)),
        AskDef::Authority(c) => format!("authority {c}"),
        AskDef::Decide(words) => format!("decide {{{}}}", words.join(", ")),
    }
}

/// A number in thousandths as the record prints it (`1.5`, `600`).
pub fn milli_text(n: i64) -> String {
    let (w, f) = (n / 1000, (n % 1000).abs());
    let sign = if n < 0 && w == 0 { "-" } else { "" };
    if f == 0 {
        format!("{sign}{w}")
    } else {
        format!("{sign}{w}.{}", format!("{f:03}").trim_end_matches('0'))
    }
}
