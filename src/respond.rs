//! The runtime of response tables: band sets with hysteresis, hold and `unknown`, the tables' row matching, ranking
//! by the default tuple or a policy with inertia and a throttle, the candidates `propose from`, `takes` and `choose ...
//! from` take, the reads `band`, `matched`, `fit`, `rank`, and the row record (analysis only: nothing adjusts a
//! row). Game-free: a binding's runtime keeps the state (`States`) and offers it through `Host::table_states` (`OHost` wraps
//! any host with it).
//!
//! A table is **never a decider**: `Table::evaluate` lists an instance's candidates, `Table::adopt` says which of them a
//! form's Decide may adopt in one think (the throttle), and the form's own conditions, claims and priority still decide.
//!
//! **Determinism**: integers only (thousandths), a fixed `log2` table (`situ::log2_milli`), instances and rows in their
//! order, every tie by the default tuple's tail (authority, declaration order, name), then the instance.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::ast::StdType;
use super::compile::{ActFunc, Effect, Fault, Func, Host, Val, ENUM_KIND, MILLI};
use super::outcome::{ask_text, AskDef};
use super::situ::{self, MetricFunc, Reading};

/// The `Val::Ent` kind of a band named as a value: its index among the binding's band names (`Binding::band_names`).
pub const BAND_KIND: u16 = u16::MAX - 4;
/// The `Val::Ent` kind of a row named as a value (`T.r`): its index among the binding's rows (`Binding::row_names`).
pub const ROW_KIND: u16 = u16::MAX - 5;
/// The default `edge`: the fit of a reading at its band's cut.
pub const EDGE: i64 = 500;
/// The row record's maximum: the oldest entry goes first.
pub const ROW_LOG_MAX: usize = 256;

// ----------------------------------------------------------------------------- band sets

/// How a band set cuts its reading.
pub enum Cut {
    /// Rising cut points (thousandths): band i lies between cut i-1 and cut i; a tie at a cut belongs to the upper band.
    Cuts(Vec<i64>),
    /// Ranges (lower bound inclusive, upper exclusive; `None` open), with the tie rule for overlaps.
    Ranges {
        ranges: Vec<(Option<i64>, Option<i64>)>,
        narrowest: bool,
    },
    /// An enum read: each value's band.
    Exact(Vec<(Val, usize)>),
}

pub enum BandRead {
    /// A metric read of the situation, its arguments after `s` as functions of `s`; `trend`: the window in ticks.
    Metric {
        metric: Arc<MetricFunc>,
        args: Vec<Func>,
        trend: Option<i64>,
    },
    /// An enum read of the situation.
    Exact(Func),
}

/// A band set as the runtime reads it.
pub struct BandFunc {
    pub name: String,
    pub names: Vec<String>,
    /// Each band's value (`Val::Ent(BAND_KIND, i)`; an exact key's: the enum value), and `unknown`'s.
    pub values: Vec<Val>,
    pub unknown: Val,
    pub read: BandRead,
    pub cut: Cut,
    /// A ratio's hysteresis is a factor (thousandths, at least 1000); any other type's an amount in its unit.
    pub ratio: bool,
    pub hysteresis: Option<i64>,
    /// Ticks a new band must hold before it is entered.
    pub hold: Option<i64>,
    /// `need at least T [confidence c]`: the weakest tier (0 seen, 1 remembered, 2 believed) and the least confidence.
    pub need: Option<(u8, Option<i64>)>,
    pub step_ms: i64,
}

/// A band set's state per situation instance: the held band, the tick it was entered, a pending band under a hold and
/// the tick it was first read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BandState {
    pub held: Option<usize>,
    pub since: i64,
    pub pending: Option<(usize, i64)>,
}

/// One key's banding at one think.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEval {
    /// The band this think (`None`: `unknown`: no reading, below the requirement, or in a gap).
    pub band: Option<usize>,
    /// The held band underneath (kept through an `unknown`).
    pub held: Option<usize>,
    /// The reading's depth in its band (thousandths: 1000 at least one hysteresis inside, `edge` at the cut).
    pub depth: i64,
    pub conf: i64,
    pub value: Option<i64>,
}

/// A value normalised for distances: a ratio as its log-ratio, any other as itself.
fn norm(ratio: bool, v: i64) -> i64 {
    if ratio {
        situ::log2_milli(v.max(1)).unwrap_or(i64::MIN / 4)
    } else {
        v
    }
}

impl BandFunc {
    /// The band name's value.
    pub fn value_of(&self, band: Option<usize>) -> Val {
        band.and_then(|b| self.values.get(b).cloned())
            .unwrap_or_else(|| self.unknown.clone())
    }

    /// The reading (value, tier, confidence) of `s`; an exact read gives the band directly.
    fn reading(&self, h: &dyn Host, s: &Val) -> Result<(Option<Reading>, Option<usize>), Fault> {
        match &self.read {
            BandRead::Exact(f) => {
                let v = f.call(h, std::slice::from_ref(s))?;
                let Cut::Exact(map) = &self.cut else {
                    return Ok((None, None));
                };
                Ok((
                    Some(Reading::seen(0)),
                    map.iter().find(|x| x.0 == v).map(|x| x.1),
                ))
            }
            BandRead::Metric {
                metric,
                args,
                trend,
            } => {
                let mut vals = vec![s.clone()];
                for a in args {
                    vals.push(a.call(h, std::slice::from_ref(s))?);
                }
                if !metric.situated {
                    vals.remove(0);
                }
                let r = metric.read(h, &vals)?;
                let Some(w) = trend else {
                    return Ok((Some(r), None));
                };
                // A trend: the slope over the record within the window; its tier and confidence the current reading's.
                let records = h
                    .assess_view()
                    .map(|p| p.records.to_vec())
                    .unwrap_or_default();
                let after = if metric.situated {
                    &vals[1..]
                } else {
                    &vals[..]
                };
                let t = situ::trend(&records, s, &metric.name, after, *w, h.now(), self.step_ms);
                Ok((
                    Some(Reading {
                        v: t,
                        capped: false,
                        parts: None,
                        ..r
                    }),
                    None,
                ))
            }
        }
    }

    /// The bands of `v` by the plain cuts or ranges (a gap: `None`).
    fn plain(&self, v: i64, capped: bool) -> Option<usize> {
        match &self.cut {
            Cut::Cuts(cs) if capped => Some(cs.len()),
            Cut::Cuts(cs) => Some(cs.iter().filter(|c| v >= **c).count()),
            Cut::Ranges { ranges, narrowest } => {
                let inside = |r: &(Option<i64>, Option<i64>)| {
                    r.0.is_none_or(|lo| v >= lo) && r.1.is_none_or(|hi| v < hi)
                        || (capped && r.1.is_none())
                };
                let mut best: Option<(usize, i128)> = None;
                for (i, r) in ranges.iter().enumerate() {
                    if !inside(r) {
                        continue;
                    }
                    let width = match r {
                        (Some(lo), Some(hi)) => (*hi as i128) - (*lo as i128),
                        _ => i128::MAX,
                    };
                    match best {
                        None => best = Some((i, width)),
                        Some((_, w)) if *narrowest && width < w => best = Some((i, width)),
                        _ => {}
                    }
                }
                best.map(|b| b.0)
            }
            Cut::Exact(_) => None,
        }
    }

    /// The threshold to pass cut `c` upward (c x h for a ratio, c + h else) and downward (c / h, c - h).
    fn up(&self, c: i64) -> i64 {
        match self.hysteresis {
            None => c,
            Some(h) if self.ratio => (c as i128 * h as i128 / MILLI as i128) as i64,
            Some(h) => c.saturating_add(h),
        }
    }

    fn down(&self, c: i64) -> i64 {
        match self.hysteresis {
            None => c,
            Some(h) if self.ratio => (c as i128 * MILLI as i128 / (h.max(1) as i128)) as i64,
            Some(h) => c.saturating_sub(h),
        }
    }

    /// The band of `v` from the held one: a held band is left only past its cut by the hysteresis; a reading may jump
    /// several bands at once.
    fn band_from_held(&self, held: usize, v: i64, capped: bool) -> Option<usize> {
        match &self.cut {
            Cut::Cuts(cs) => {
                if capped {
                    return Some(cs.len());
                }
                for k in (held + 1..=cs.len()).rev() {
                    if v >= self.up(cs[k - 1]) {
                        return Some(k);
                    }
                }
                for (k, &c) in cs.iter().enumerate().take(held) {
                    if v < self.down(c) {
                        return Some(k);
                    }
                }
                Some(held)
            }
            Cut::Ranges { ranges, .. } => {
                let (lo, hi) = ranges[held];
                let keep =
                    lo.is_none_or(|l| v >= self.down(l)) && hi.is_none_or(|h| v < self.up(h));
                if keep {
                    Some(held)
                } else {
                    self.plain(v, capped)
                }
            }
            Cut::Exact(_) => Some(held),
        }
    }

    /// The bounds of band `b` (`None`: open).
    fn bounds(&self, b: usize) -> (Option<i64>, Option<i64>) {
        match &self.cut {
            Cut::Cuts(cs) => (
                if b == 0 { None } else { cs.get(b - 1).copied() },
                cs.get(b).copied(),
            ),
            Cut::Ranges { ranges, .. } => ranges[b],
            Cut::Exact(_) => (None, None),
        }
    }

    /// The depth of `v` in band `b`: 1 at least one hysteresis inside from the nearest cut, linearly to `edge` at the
    /// cut, and on to 0 at the far end of a band held only by hysteresis.
    pub fn depth(&self, b: usize, v: i64, capped: bool, edge: i64) -> i64 {
        if capped || matches!(self.cut, Cut::Exact(_)) {
            return MILLI;
        }
        let (lo, hi) = self.bounds(b);
        let nv = norm(self.ratio, v);
        let d = [
            lo.map(|l| nv - norm(self.ratio, l)),
            hi.map(|h| norm(self.ratio, h) - nv),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(d) = d else { return MILLI };
        let w = match self.hysteresis {
            None => 0,
            Some(h) if self.ratio => situ::log2_milli(h).unwrap_or(0).max(0),
            Some(h) => h,
        };
        if w <= 0 {
            return if d >= 0 { MILLI } else { 0 };
        }
        if d >= w {
            MILLI
        } else if d >= 0 {
            edge + (MILLI - edge) * d / w
        } else if d >= -w {
            edge * (w + d) / w
        } else {
            0
        }
    }

    /// One think's banding of `s`: the requirement (below it, or no data: `unknown`, the held band kept), the first
    /// reading by the plain cuts, then hysteresis from the held band, a hold delaying a change.
    pub fn step(
        &self,
        h: &dyn Host,
        s: &Val,
        st: &mut BandState,
        now: i64,
        edge: i64,
    ) -> Result<KeyEval, Fault> {
        let (r, exact) = self.reading(h, s)?;
        let unknown = |st: &BandState, r: &Option<Reading>| KeyEval {
            band: None,
            held: st.held,
            depth: MILLI,
            conf: r.as_ref().map_or(0, |r| r.conf),
            value: r.as_ref().and_then(|r| r.v),
        };
        let Some(rd) = r.as_ref() else {
            return Ok(unknown(st, &r));
        };
        if let BandRead::Exact(_) = self.read {
            let Some(bd) = exact else {
                return Ok(unknown(st, &r));
            };
            st.held = Some(bd);
            st.since = now;
            return Ok(KeyEval {
                band: Some(bd),
                held: Some(bd),
                depth: MILLI,
                conf: MILLI,
                value: None,
            });
        }
        let Some(v) = rd.v else {
            return Ok(unknown(st, &r));
        };
        if let Some((tier, conf)) = self.need {
            if rd.tier > tier || conf.is_some_and(|c| rd.conf < c) {
                return Ok(unknown(st, &r));
            }
        }
        let cand = match st.held {
            None => self.plain(v, rd.capped),
            Some(hd) => self.band_from_held(hd, v, rd.capped),
        };
        let Some(c) = cand else {
            return Ok(unknown(st, &r));
        };
        match st.held {
            None => {
                *st = BandState {
                    held: Some(c),
                    since: now,
                    pending: None,
                };
            }
            Some(hd) if hd == c => st.pending = None,
            Some(_) => match self.hold {
                None => {
                    *st = BandState {
                        held: Some(c),
                        since: now,
                        pending: None,
                    }
                }
                Some(d) => match st.pending {
                    Some((p, t)) if p == c => {
                        if now - t >= d {
                            *st = BandState {
                                held: Some(c),
                                since: now,
                                pending: None,
                            };
                        }
                    }
                    _ => st.pending = Some((c, now)),
                },
            },
        }
        let band = st.held.unwrap_or(c);
        Ok(KeyEval {
            band: Some(band),
            held: st.held,
            depth: self.depth(band, v, rd.capped, edge),
            conf: rd.conf,
            value: Some(v),
        })
    }
}

// ----------------------------------------------------------------------------- policies

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Fit,
    Gain,
    Cost,
    GainPerCost,
    Specificity,
    Units,
    Orders,
    Authority,
}

impl Input {
    pub fn of(w: &str) -> Option<Input> {
        Some(match w {
            "fit" => Input::Fit,
            "gain" => Input::Gain,
            "cost" => Input::Cost,
            "gain_per_cost" => Input::GainPerCost,
            "specificity" => Input::Specificity,
            "units" => Input::Units,
            "orders" => Input::Orders,
            "authority" => Input::Authority,
            _ => return None,
        })
    }
}

/// A response curve: points (x, y) in thousandths, read piecewise linearly and clamped beyond its ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Curve(pub Vec<(i64, i64)>);

impl Curve {
    pub fn at(&self, x: i64) -> i64 {
        let p = &self.0;
        let Some(first) = p.first() else { return 0 };
        if x <= first.0 {
            return first.1;
        }
        for w in p.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            if x <= x1 {
                return if x1 == x0 {
                    y1
                } else {
                    y0 + ((y1 - y0) as i128 * (x - x0) as i128 / (x1 - x0) as i128) as i64
                };
            }
        }
        p.last().map_or(0, |l| l.1)
    }
}

/// A binding's ranking policy: considerations over the fixed inputs through curves, a weight, inertia, an edge, a
/// throttle.
pub struct Policy {
    pub name: String,
    pub considers: Vec<(String, Input, Curve)>,
    pub weight: Option<i64>,
    pub inertia: Option<i64>,
    pub edge: i64,
    pub at_most: Option<usize>,
}

impl Policy {
    /// A candidate's score: weight x the product of its considerations, each clamped to [0, 1]; a zero vetoes (`None`).
    pub fn score(&self, c: &Cand, running: bool) -> Option<i64> {
        let mut s = MILLI;
        for (_, input, curve) in &self.considers {
            let x = match input {
                Input::Fit => c.fit,
                Input::Gain => c.gain,
                Input::Cost => c.cost_norm.or(c.cost).unwrap_or(0),
                Input::GainPerCost => c.gain_per_cost,
                Input::Specificity => c.specificity * MILLI,
                Input::Units => c.units * MILLI,
                Input::Orders => c.orders * MILLI,
                Input::Authority => {
                    if c.own {
                        MILLI
                    } else {
                        0
                    }
                }
            };
            let f = curve.at(x).clamp(0, MILLI);
            s = s * f / MILLI;
        }
        if s == 0 {
            return None;
        }
        if let Some(w) = self.weight {
            s = (s as i128 * w as i128 / MILLI as i128) as i64;
        }
        if running {
            if let Some(k) = self.inertia {
                s = (s as i128 * k as i128 / MILLI as i128) as i64;
            }
        }
        Some(s)
    }
}

// ----------------------------------------------------------------------------- tables

/// A row's key match: any, `unknown`, or a set of the band set's bands.
pub enum KeyM {
    Any,
    Unknown,
    In(Vec<usize>),
}

pub enum RespFunc {
    /// An action of the binding's executor (a core action or movement pattern it maps, or its command), of `s`.
    Action(ActFunc),
    /// `goal G(args)`: G's instance for the situation, adopted only if G's own conditions hold (the binding's runtime).
    Goal(String, Vec<Func>),
    /// `plan ...`, as written: a plan entry the loop's Decide may adopt.
    Plan(String),
    Escalate {
        to: String,
        asks: Vec<AskDef>,
    },
}

/// `effect m(s, ...) becomes E [within d]`, lowered.
pub struct EffectFunc {
    pub metric: Arc<MetricFunc>,
    pub args: Vec<Func>,
    pub becomes: Func,
    /// Ticks.
    pub within: Option<i64>,
}

/// What a row's cost is (normalised): a value as a share of the instance's stakes, a time as a share of
/// the window ahead, anything else (orders, a count) as itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostKind {
    Value,
    Time,
    Other,
}

pub struct RowFunc {
    pub name: String,
    pub order: usize,
    pub keys: Vec<KeyM>,
    pub specificity: i64,
    pub cond: Option<Func>,
    pub cost: Option<(Func, CostKind)>,
    pub effects: Vec<EffectFunc>,
    pub own: bool,
    pub what: String,
    pub resp: RespFunc,
}

pub enum Rank {
    Default,
    Policy(Arc<Policy>),
    /// A parameter whose value counts the policy (1-n in declaration order; 0 the default tuple), per level.
    Param(Func),
}

/// A response table as the runtime reads it.
pub struct Table {
    pub name: String,
    /// Its situation kind (`situation_val`'s index) and whether it is a root kind.
    pub kind: usize,
    pub root: bool,
    pub keys: Vec<(String, Arc<BandFunc>)>,
    pub rows: Vec<RowFunc>,
    pub otherwise: Option<RowFunc>,
    pub rank: Rank,
    /// The binding's policies in declaration order (a `rank by` parameter's choice).
    pub policies: Vec<Arc<Policy>>,
    /// The force metric that gives an instance's stakes (a value cost's normaliser), with the own side and the opponent.
    pub stakes: Option<(Arc<MetricFunc>, Val, Val)>,
    /// The kind's window ahead (ticks): a time cost's normaliser.
    pub ahead: Option<i64>,
    /// Each row's value index (`T.r` among the binding's rows).
    pub row_index: BTreeMap<String, i64>,
    pub me: Val,
    pub cap: i64,
}

/// One expected effect of a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected {
    pub metric: String,
    /// The read's arguments after the situation.
    pub args: Vec<Val>,
    pub ty: StdType,
    pub expected: i64,
    pub current: Option<i64>,
    pub within: Option<i64>,
}

/// A candidate: row r at instance s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cand {
    pub table: String,
    pub row: String,
    pub order: usize,
    pub instance: Val,
    pub fit: i64,
    pub specificity: i64,
    pub own: bool,
    pub cost: Option<i64>,
    pub cost_norm: Option<i64>,
    pub effects: Vec<Expected>,
    pub gain: i64,
    pub gain_per_cost: i64,
    /// A policy's score (`None`: ranked by the default tuple).
    pub score: Option<i64>,
    pub what: String,
    /// An escalation's target and asks as the record prints them.
    pub escalate: Option<(String, Vec<String>)>,
    pub units: i64,
    pub orders: i64,
    pub effect: Option<Effect>,
    pub goal: Option<(String, Vec<Val>)>,
}

/// One instance's evaluation of a table: its keys' bands and its candidates in rank order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eval {
    pub instance: Val,
    pub keys: Vec<(String, KeyEval)>,
    pub cands: Vec<Cand>,
}

/// The response-table state a binding's runtime keeps per player: the band states per (band set, instance), the row
/// adopted last per (table, instance) (a policy's inertia), the row record.
#[derive(Debug, Default)]
pub struct States {
    pub bands: RefCell<BTreeMap<(String, Val), BandState>>,
    pub running: RefCell<BTreeMap<(String, Val), String>>,
    pub log: RefCell<RowLog>,
}

/// A host with response-table state (`Host::table_states`), every other call the inner host's.
pub struct OHost<'a> {
    pub inner: &'a dyn Host,
    pub states: &'a States,
}

impl Host for OHost<'_> {
    fn inner(&self) -> Option<&dyn Host> {
        Some(self.inner)
    }
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.inner.query(id, args)
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        self.inner.field(obj, id)
    }
    fn fact(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.inner.fact(id, args)
    }
    fn now(&self) -> i64 {
        self.inner.now()
    }
    fn instance(&self, goal: &str, key: &Val) -> (bool, Option<i64>) {
        self.inner.instance(goal, key)
    }
    fn table_states(&self) -> Option<&States> {
        Some(self.states)
    }
}

/// A reading's normalised form for a gain or a forecast error: a ratio's log-ratio, else the value.
pub fn normalised(ty: &StdType, v: i64, cap: i64) -> i64 {
    match ty {
        StdType::Ratio => situ::log_norm(&Reading::seen(v), cap).unwrap_or(0),
        _ => v,
    }
}

impl Table {
    /// The instances a use of the table covers from the form's situation `s`: `s` itself (of the table's kind), the root
    /// (a root kind's table), or this think's instances of the table's kind within `s` (Orient's assessment).
    pub fn instances_for(&self, h: &dyn Host, s: &Val) -> Vec<Val> {
        if situ::situation_of(s).is_some_and(|(k, _)| k == self.kind) {
            return vec![s.clone()];
        }
        if self.root {
            return vec![situ::situation_val(self.kind, self.me.clone())];
        }
        let Some(a) = h.assess_view().and_then(|p| p.assessment) else {
            return Vec::new();
        };
        (0..a.instances.len())
            .filter(|&i| a.instances[i].kind == self.kind && a.within(i, s))
            .map(|i| a.instances[i].val())
            .collect()
    }

    /// The policy this think ranks by (`None`: the default tuple).
    pub fn policy(&self, h: &dyn Host) -> Result<Option<Arc<Policy>>, Fault> {
        Ok(match &self.rank {
            Rank::Default => None,
            Rank::Policy(p) => Some(p.clone()),
            Rank::Param(f) => {
                let n = f.call(h, &[])?.num().unwrap_or(0) / MILLI;
                if n <= 0 {
                    None
                } else {
                    Some(self.policies.get(n as usize - 1).cloned().ok_or(Fault {
                        line: f.line,
                        msg: format!("`rank by`: {n} names no policy"),
                    })?)
                }
            }
        })
    }

    /// The bands of `s` at this think, one per key of the table: from the host's band state where it keeps one, else as
    /// a first reading.
    pub fn band_keys(
        &self,
        h: &dyn Host,
        s: &Val,
        edge: i64,
    ) -> Result<Vec<(String, KeyEval)>, Fault> {
        let mut out = Vec::new();
        for (k, b) in &self.keys {
            let key = (b.name.clone(), s.clone());
            let mut st = h
                .table_states()
                .and_then(|o| o.bands.borrow_mut().remove(&key))
                .unwrap_or_default();
            let e = b.step(h, s, &mut st, h.now(), edge);
            if let Some(o) = h.table_states() {
                o.bands.borrow_mut().insert(key, st);
            }
            out.push((k.clone(), e?));
        }
        Ok(out)
    }

    /// One instance's candidates in rank order: the rows whose keys match and whose `if` holds (else the `otherwise`),
    /// each with its fit, specificity, cost, expected effects, gain and authority.
    pub fn evaluate(&self, h: &dyn Host, s: &Val) -> Result<Eval, Fault> {
        let policy = self.policy(h)?;
        let edge = policy.as_ref().map_or(EDGE, |p| p.edge);
        let keys = self.band_keys(h, s, edge)?;
        if let Some(o) = h.table_states() {
            o.log.borrow_mut().measure(self, h, s);
        }
        let mut cands = Vec::new();
        for r in &self.rows {
            if let Some(c) = self.candidate(h, s, r, &keys)? {
                cands.push(c);
            }
        }
        if cands.is_empty() {
            if let Some(o) = &self.otherwise {
                if let Some(c) = self.candidate(h, s, o, &keys)? {
                    cands.push(c);
                }
            }
        }
        let running = self.running(h, s);
        rank(&mut cands, policy.as_deref(), running.as_deref());
        Ok(Eval {
            instance: s.clone(),
            keys,
            cands,
        })
    }

    /// The row `s` runs now, for a policy's inertia.
    fn running(&self, h: &dyn Host, s: &Val) -> Option<String> {
        let states = h.table_states()?;
        let running = states.running.borrow();
        running.get(&(self.name.clone(), s.clone())).cloned()
    }

    fn candidate(
        &self,
        h: &dyn Host,
        s: &Val,
        r: &RowFunc,
        keys: &[(String, KeyEval)],
    ) -> Result<Option<Cand>, Fault> {
        let mut fit = MILLI;
        let mut conf = MILLI;
        for (m, (_, k)) in r.keys.iter().zip(keys) {
            match m {
                KeyM::Any => {}
                KeyM::Unknown => {
                    if k.band.is_some() {
                        return Ok(None);
                    }
                }
                KeyM::In(bs) => {
                    let Some(b) = k.band else { return Ok(None) };
                    if !bs.contains(&b) {
                        return Ok(None);
                    }
                    fit = fit.min(k.depth);
                    conf = conf.min(k.conf);
                }
            }
        }
        if let Some(c) = &r.cond {
            if c.call(h, std::slice::from_ref(s))? != Val::Bool(true) {
                return Ok(None);
            }
        }
        let fit = fit * conf / MILLI;
        let cost = match &r.cost {
            Some((f, _)) => f.call(h, std::slice::from_ref(s))?.num(),
            None => None,
        };
        let cost_norm = match (&r.cost, cost) {
            (Some((_, CostKind::Value)), Some(c)) => match &self.stakes {
                Some((f, me, them)) => {
                    let stakes = f.stakes(h, s, me, them)?;
                    situ::quotient(&StdType::Share, c, stakes, self.cap)
                        .0
                        .or(Some(c))
                }
                None => Some(c),
            },
            (Some((_, CostKind::Time)), Some(c)) => match self.ahead {
                Some(a) if a > 0 => situ::quotient(&StdType::Share, c / MILLI, a, self.cap).0,
                _ => Some(c),
            },
            (_, c) => c,
        };
        let mut effects = Vec::new();
        for e in &r.effects {
            let mut vals = vec![s.clone()];
            for a in &e.args {
                vals.push(a.call(h, std::slice::from_ref(s))?);
            }
            if !e.metric.situated {
                vals.remove(0);
            }
            let current = e.metric.read(h, &vals)?.v;
            let expected = e
                .becomes
                .call(h, std::slice::from_ref(s))?
                .num()
                .unwrap_or(0);
            let after = if e.metric.situated {
                vals[1..].to_vec()
            } else {
                vals
            };
            effects.push(Expected {
                metric: e.metric.name.clone(),
                args: after,
                ty: e.metric.ty.clone(),
                expected,
                current,
                within: e.within,
            });
        }
        let (mut effect, mut goal, mut escalate) = (None, None, None);
        let mut units = 0;
        let mut orders = 0;
        match &r.resp {
            RespFunc::Action(a) => {
                effect = a.run(h, std::slice::from_ref(s))?;
                orders = 1;
                if let Some(Effect::Call { args, .. }) = &effect {
                    units = match args.first().map(|a| &a.1) {
                        Some(Val::Set(x)) => x.len() as i64,
                        Some(Val::Ent(..)) => 1,
                        _ => 0,
                    };
                }
            }
            RespFunc::Goal(g, args) => {
                let vals = args
                    .iter()
                    .map(|a| a.call(h, std::slice::from_ref(s)))
                    .collect::<Result<Vec<_>, _>>()?;
                goal = Some((g.clone(), vals));
            }
            RespFunc::Plan(_) => orders = 1,
            RespFunc::Escalate { to, asks } => {
                let mut out = Vec::new();
                for a in asks {
                    let n = match a {
                        AskDef::Assets(f, _) => f.call(h, std::slice::from_ref(s))?.num(),
                        _ => None,
                    };
                    out.push(ask_text(a, n));
                }
                escalate = Some((to.clone(), out));
            }
        }
        let mut c = Cand {
            table: self.name.clone(),
            row: r.name.clone(),
            order: r.order,
            instance: s.clone(),
            fit,
            specificity: r.specificity,
            own: r.own,
            cost,
            cost_norm,
            effects,
            gain: 0,
            gain_per_cost: 0,
            score: None,
            what: r.what.clone(),
            escalate,
            units,
            orders,
            effect,
            goal,
        };
        self.set_gain(&mut c, None);
        Ok(Some(c))
    }

    /// The gain: the expected improvement of the deficit metric (in a proposal: `Some((metric, at_least))`), else of
    /// the row's first effect, normalised, at least 0; the gain per cost (a cost of 0 or none: capped).
    pub fn set_gain(&self, c: &mut Cand, deficit: Option<(&str, bool)>) {
        let e = match deficit {
            Some((m, _)) => c.effects.iter().find(|e| e.metric == m),
            None => c.effects.first(),
        };
        let up = deficit.is_none_or(|d| d.1);
        c.gain = e
            .and_then(|e| {
                e.current.map(|cur| {
                    (
                        normalised(&e.ty, e.expected, self.cap),
                        normalised(&e.ty, cur, self.cap),
                    )
                })
            })
            .map_or(0, |(x, cur)| if up { x - cur } else { cur - x })
            .max(0);
        // (No gain: no gain per cost, whatever the cost; a gain at no cost: capped.)
        c.gain_per_cost = match c.cost_norm.or(c.cost) {
            _ if c.gain == 0 => 0,
            Some(k) if k > 0 => (c.gain as i128 * MILLI as i128 / k as i128) as i64,
            _ => i64::MAX / 4,
        };
    }

    /// The candidates of several instances a form may adopt this think (one per instance, its first by rank; across
    /// the instances by the same order, up to the policy's throttle `at most k at once`).
    pub fn adopt(&self, h: &dyn Host, evals: &[Eval]) -> Result<Vec<Cand>, Fault> {
        Ok(self
            .adopt_indexed(h, evals)?
            .into_iter()
            .map(|x| x.1)
            .collect())
    }

    /// `adopt` with each candidate's evaluation (its index in `evals`).
    pub fn adopt_indexed(&self, h: &dyn Host, evals: &[Eval]) -> Result<Vec<(usize, Cand)>, Fault> {
        let policy = self.policy(h)?;
        let mut firsts: Vec<(usize, Cand)> = evals
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.cands.first().cloned().map(|c| (i, c)))
            .collect();
        firsts.sort_by(|a, b| {
            rank_key(&a.1, policy.is_some())
                .cmp(&rank_key(&b.1, policy.is_some()))
                .then_with(|| a.1.instance.cmp(&b.1.instance))
                .then_with(|| a.0.cmp(&b.0))
        });
        if let Some(k) = policy.as_ref().and_then(|p| p.at_most) {
            firsts.truncate(k);
        }
        Ok(firsts)
    }

    /// A proposal's table rows: for the deficit's metric, the matching rows of the instances `s` covers with an effect
    /// on it (an `escalate` row always), their gain on the deficit, in rank order.
    pub fn proposal_rows(
        &self,
        h: &dyn Host,
        s: &Val,
        metric: &str,
        at_least: bool,
    ) -> Result<Vec<Cand>, Fault> {
        let policy = self.policy(h)?;
        let mut out = Vec::new();
        for i in self.instances_for(h, s) {
            for mut c in self.evaluate(h, &i)?.cands {
                if c.escalate.is_none() && !c.effects.iter().any(|e| e.metric == metric) {
                    continue;
                }
                self.set_gain(&mut c, Some((metric, at_least)));
                out.push(c);
            }
        }
        let running = self.running(h, s);
        rank(&mut out, policy.as_deref(), running.as_deref());
        Ok(out)
    }

    /// The form adopted `c` (Decide's choice, through its own conditions): the running row for the policy's inertia,
    /// and its expected effects in the row record.
    pub fn adopted(&self, h: &dyn Host, c: &Cand) {
        if let Some(o) = h.table_states() {
            o.running
                .borrow_mut()
                .insert((self.name.clone(), c.instance.clone()), c.row.clone());
            o.log.borrow_mut().adopt(c, h.now());
        }
    }

    /// A row as a value (`Val::Ent(ROW_KIND, i)`).
    pub fn row_val(&self, row: &str) -> Val {
        Val::Ent(ROW_KIND, self.row_index.get(row).copied().unwrap_or(-1))
    }
}

/// The default tuple's key or a policy's: smaller first. Ties: authority own first, declaration order, name.
fn rank_key(c: &Cand, by_policy: bool) -> (i64, i64, i64, bool, usize, String) {
    if by_policy {
        (-c.score.unwrap_or(0), 0, 0, !c.own, c.order, c.row.clone())
    } else {
        (
            -(c.fit / 100),
            -c.gain_per_cost,
            -c.specificity,
            !c.own,
            c.order,
            c.row.clone(),
        )
    }
}

/// Ranks one instance's candidates: by the default tuple, or by a policy's score (a zero vetoes; the running row's
/// score times the inertia), each followed by the default tuple's tail.
pub fn rank(cands: &mut Vec<Cand>, policy: Option<&Policy>, running: Option<&str>) {
    if let Some(p) = policy {
        for c in cands.iter_mut() {
            c.score = p.score(c, running == Some(c.row.as_str()));
        }
        cands.retain(|c| c.score.is_some());
    }
    cands.sort_by(|a, b| {
        rank_key(a, policy.is_some())
            .cmp(&rank_key(b, policy.is_some()))
            .then_with(|| a.instance.cmp(&b.instance))
    });
}

// ----------------------------------------------------------------------------- the row record

/// One adopted row's expected effect against its measured one: analysis only, nothing adjusts a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowRecord {
    pub table: String,
    pub row: String,
    pub instance: Val,
    pub start: i64,
    pub due: i64,
    pub metric: String,
    pub args: Vec<Val>,
    pub ty: StdType,
    pub expected: i64,
    pub measured: Option<Reading>,
    /// n(measured) - n(expected), normalised (the forecast error, per row).
    pub error: Option<i64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RowLog {
    pub entries: Vec<RowRecord>,
}

impl RowLog {
    /// An adopted candidate's timed effects (`within d`).
    pub fn adopt(&mut self, c: &Cand, now: i64) {
        for e in &c.effects {
            let Some(d) = e.within else { continue };
            self.entries.push(RowRecord {
                table: c.table.clone(),
                row: c.row.clone(),
                instance: c.instance.clone(),
                start: now,
                due: now + d,
                metric: e.metric.clone(),
                args: e.args.clone(),
                ty: e.ty.clone(),
                expected: e.expected,
                measured: None,
                error: None,
            });
        }
        if self.entries.len() > ROW_LOG_MAX {
            let n = self.entries.len() - ROW_LOG_MAX;
            self.entries.drain(..n);
        }
    }

    /// Measures the due records of `t` at `s` (Assess reads the metric d after the response started).
    pub fn measure(&mut self, t: &Table, h: &dyn Host, s: &Val) {
        let now = h.now();
        for r in self.entries.iter_mut().filter(|r| {
            r.table == t.name && r.instance == *s && r.measured.is_none() && r.due <= now
        }) {
            let Some(e) = t
                .rows
                .iter()
                .chain(t.otherwise.iter())
                .find(|x| x.name == r.row)
                .and_then(|x| x.effects.iter().find(|e| e.metric.name == r.metric))
            else {
                continue;
            };
            let mut vals = Vec::new();
            if e.metric.situated {
                vals.push(s.clone());
            }
            vals.extend(r.args.iter().cloned());
            if let Ok(m) = e.metric.read(h, &vals) {
                r.error =
                    m.v.map(|v| normalised(&r.ty, v, t.cap) - normalised(&r.ty, r.expected, t.cap));
                r.measured = Some(m);
            }
        }
    }

    /// The record as lines of text, for a host that shows it.
    pub fn lines(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|r| {
                let m = r
                    .measured
                    .as_ref()
                    .map_or("not measured yet".to_string(), |m| {
                        format!(
                            "measured {} ({}, confidence {})",
                            m.v.map_or("none".into(), super::outcome::milli_text),
                            situ::tier_name(m.tier),
                            super::outcome::milli_text(m.conf)
                        )
                    });
                let e = r.error.map_or(String::new(), |e| {
                    format!(", forecast error {}", super::outcome::milli_text(e))
                });
                format!(
                    "row {}.{} at {:?}: expected {} = {} by tick {}, {m}{e}",
                    r.table,
                    r.row,
                    r.instance,
                    r.metric,
                    super::outcome::milli_text(r.expected),
                    r.due
                )
            })
            .collect()
    }
}

/// An enum read's value (`Val::Ent(ENUM_KIND, code)`; see `binding::enum_code`).
pub fn enum_val(code: i64) -> Val {
    Val::Ent(ENUM_KIND, code)
}
