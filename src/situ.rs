//! The assessment's runtime: Orient's metric procedure and the record Assess reads. Game-free: a binding's runtime
//! calls it at the start of a loop's orient and keeps each loop's record.
//!
//! Its eight steps:
//! 1. **Delimit** (`Plan::delimit`): the root kinds' instances (anchored on the player, `self`), then every kind's
//!    `found by` query per parent instance; IDs are the anchors (stable while the anchor is), the order (depth, kind,
//!    anchor). Kinds no query finds have no instance (a loop's own situation is `situation(x)` of its parameter).
//! 2. **Gather** and 3. **compute**: demand-driven. A metric is read only where a form or a record asks for it
//!    (`MetricFunc::read`): the first support line whose arguments match the read (a kind, a fixed side, a fixed tier,
//!    which also serves a read at a weaker tier and keeps its own) gives a native query's value, the library's reference
//!    formula over the binding's readings (the `using` adapters: a set as membership, a time stamp as an age), or the
//!    roll-up of the children. No input gives `none`, never 0; a zero denominator gives `capped` (a ratio whose
//!    numerator is above 0) or `none`; a ratio beyond the cap is `capped` at the cap.
//! 4. **Normalise** (`log2_milli`, `margin`, `log_norm`): a ratio as a log-ratio from the integer bit length and a fixed
//!    table (no platform `log`), clamped at ±log2 of the cap; a time or a share against its bar as a difference.
//! 5. **Roll up** (`roll`): the legal aggregations of check 54 (the ratio of the summed parts, min, max, sum, the
//!    recomputed share, weighted by stakes).
//! 6. **Propagate** (`Meta`): the weakest tier, the largest age, the smallest confidence; `confidence weighted` takes
//!    the value-weighted mean of the inputs' confidences.
//! 7. **Vector** (`Plan::vectors`): a kind's metrics in its support lines' order; the optional evaluation is a read
//!    (`score(e, s)`) like any metric.
//! 8. **Record** (`Record`): a loop's `record` keeps the vectors of the kinds it names every n thinks, within its window
//!    (`keep`) and its maximum; `was` and `trend` read it.
//!
//! **Determinism**: integers only (thousandths, the binding's precision), division toward zero in `i128`, instances in
//! (depth, kind, anchor) order, sets in the host's ascending order, no clock (the budget counts evaluations, not time).
//! The record is derived state of the agent, never part of the game's own state.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::ast::{Aggregation, StdType};
use super::compile::{Fault, Frame, Func, Host, Val, MILLI, TIER_KIND};

/// The `Val::Ent` kind of a situation kind named as a value; a situation instance is `Val::Tuple([Ent(SITUATION_KIND,
/// kind), anchor])` (`situation_val`).
pub const SITUATION_KIND: u16 = u16::MAX - 3;
/// The default ratio cap (a binding's `ratio cap n;`): a ratio beyond it, or over a zero denominator, is `capped` at it.
pub const RATIO_CAP: i64 = 16;
/// The default assess budget (a binding's `assess budget n;`): metric evaluations per loop and think.
pub const ASSESS_BUDGET: u32 = 256;
/// The default record maximum (a record's `max n`, else this): entries per loop.
pub const RECORD_MAX: usize = 64;

/// The tiers as `Val::Ent(TIER_KIND, t)` holds them: seen 0, remembered 1, believed 2 (weaker is larger).
pub const SEEN: u8 = 0;
pub const REMEMBERED: u8 = 1;
pub const BELIEVED: u8 = 2;

pub fn tier_name(t: u8) -> &'static str {
    match t {
        SEEN => "seen",
        REMEMBERED => "remembered",
        _ => "believed",
    }
}

/// A situation instance as a value.
pub fn situation_val(kind: usize, anchor: Val) -> Val {
    Val::Tuple(vec![Val::Ent(SITUATION_KIND, kind as i64), anchor])
}

/// A situation value's kind and anchor.
pub fn situation_of(v: &Val) -> Option<(usize, &Val)> {
    match v {
        Val::Tuple(x) if x.len() == 2 => match &x[0] {
            Val::Ent(SITUATION_KIND, k) if *k >= 0 => Some((*k as usize, &x[1])),
            _ => None,
        },
        _ => None,
    }
}

// ----------------------------------------------------------------------------- readings

/// A metric's value with its tier, age and confidence: `v` in thousandths of the type's canonical unit (the binding's
/// precision; `None`: `none`, no data); `capped` (a ratio beyond the cap, `v` the cap); `age` in ticks; `conf` a share
/// in per mille; `parts` a quotient's numerator and denominator (for the ratio of sums and recomputed shares).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub v: Option<i64>,
    pub capped: bool,
    pub tier: u8,
    pub age: i64,
    pub conf: i64,
    pub parts: Option<(i64, i64)>,
}

impl Reading {
    /// An own or a public reading: seen, age 0, confidence 1.
    pub fn seen(v: i64) -> Reading {
        Reading {
            v: Some(v),
            capped: false,
            tier: SEEN,
            age: 0,
            conf: MILLI,
            parts: None,
        }
    }

    /// No data.
    pub fn none() -> Reading {
        Reading {
            v: None,
            capped: false,
            tier: SEEN,
            age: 0,
            conf: 0,
            parts: None,
        }
    }

    /// As a value in an expression (`none` is no value).
    pub fn val(&self) -> Val {
        self.v.map_or(Val::None, Val::Num)
    }

    /// The same, `ticks` older (a recorded reading read later, step 6).
    pub fn older(&self, ticks: i64) -> Reading {
        Reading {
            age: self.age + ticks.max(0),
            ..self.clone()
        }
    }
}

/// The propagation of tier, age and confidence over a derived reading's inputs: the weakest tier, the largest age, the
/// smallest confidence; with `confidence weighted` the inputs' value-weighted mean. `none`: some input had no data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub tier: u8,
    pub age: i64,
    pub conf: i64,
    pub wsum: i64,
    pub wconf: i64,
    pub none: bool,
}

impl Default for Meta {
    fn default() -> Meta {
        Meta {
            tier: SEEN,
            age: 0,
            conf: MILLI,
            wsum: 0,
            wconf: 0,
            none: false,
        }
    }
}

impl Meta {
    pub fn add(&mut self, r: &Reading) {
        match r.v {
            None => self.none = true,
            Some(v) => {
                let w = v.saturating_abs();
                self.wsum = self.wsum.saturating_add(w);
                self.wconf = self.wconf.saturating_add(w.saturating_mul(r.conf));
            }
        }
        self.tier = self.tier.max(r.tier);
        self.age = self.age.max(r.age);
        self.conf = self.conf.min(r.conf);
    }

    /// The confidence: the weakest input, or (weighted) the value-weighted mean (the weakest where no input has a value).
    pub fn confidence(&self, weighted: bool) -> i64 {
        if weighted && self.wsum > 0 {
            self.wconf / self.wsum
        } else {
            self.conf
        }
    }

    /// The meta of a set of readings.
    pub fn of<'a>(rs: impl IntoIterator<Item = &'a Reading>) -> Meta {
        let mut m = Meta::default();
        for r in rs {
            m.add(r);
        }
        m
    }

    /// As a frame slot holds it (a formula's sub-reads add to it while it runs).
    pub fn to_val(&self) -> Val {
        Val::Tuple(vec![
            Val::Num(self.tier as i64),
            Val::Num(self.age),
            Val::Num(self.conf),
            Val::Num(self.wsum),
            Val::Num(self.wconf),
            Val::Bool(self.none),
        ])
    }

    pub fn from_val(v: &Val) -> Meta {
        match v {
            Val::Tuple(x) if x.len() == 6 => Meta {
                tier: x[0].num().unwrap_or(0) as u8,
                age: x[1].num().unwrap_or(0),
                conf: x[2].num().unwrap_or(MILLI),
                wsum: x[3].num().unwrap_or(0),
                wconf: x[4].num().unwrap_or(0),
                none: x[5] == Val::Bool(true),
            },
            _ => Meta::default(),
        }
    }

    /// A reading of value `v` with this meta (`none` when an input had none).
    pub fn reading(&self, v: Option<i64>, weighted: bool) -> Reading {
        Reading {
            v: if self.none { None } else { v },
            capped: false,
            tier: self.tier,
            age: self.age,
            conf: self.confidence(weighted),
            parts: None,
        }
    }
}

// ----------------------------------------------------------------------------- the standard types' arithmetic

/// `n / d` of a metric's type: a ratio over a zero denominator is `capped` at `cap` (thousandths) when `n` is above 0,
/// else `none`; a ratio beyond the cap is capped; a share over a zero whole is `none`. Toward zero.
pub fn quotient(ty: &StdType, n: i64, d: i64, cap: i64) -> (Option<i64>, bool) {
    if d == 0 {
        return match ty {
            StdType::Ratio if n > 0 => (Some(cap), true),
            _ => (None, false),
        };
    }
    let q =
        (n as i128 * MILLI as i128 / d as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
    match ty {
        StdType::Ratio if q > cap => (Some(cap), true),
        _ => (Some(q), false),
    }
}

/// log2(1 + i/64) in millionths, i = 0..=64 (a fixed table, so that the runtime is deterministic).
const LOG2_TABLE: [i64; 65] = [
    0, 22368, 44394, 66089, 87463, 108524, 129283, 149747, 169925, 189825, 209453, 228819, 247928,
    266787, 285402, 303781, 321928, 339850, 357552, 375039, 392317, 409391, 426265, 442943, 459432,
    475733, 491853, 507795, 523562, 539159, 554589, 569856, 584963, 599913, 614710, 629357, 643856,
    658211, 672425, 686501, 700440, 714246, 727920, 741467, 754888, 768184, 781360, 794416, 807355,
    820179, 832890, 845490, 857981, 870365, 882643, 894818, 906891, 918863, 930737, 942515, 954196,
    965784, 977280, 988685, 1000000,
];
/// log2(1000) in millionths: a value in thousandths divides by 1000.
const LOG2_1000_MICRO: i64 = 9_965_784;

/// log2(x) in millionths for an integer x > 0: the bit length, then the table with a linear step between its entries.
fn log2_micro_int(x: i64) -> i64 {
    let n = 63 - x.leading_zeros() as i64;
    // x / 2^n in [1, 2) as a fraction of 2^16.
    let m: i64 = if n >= 16 {
        (x >> (n - 16)) - (1 << 16)
    } else {
        (x << (16 - n)) - (1 << 16)
    };
    let i = (m >> 10) as usize;
    let rest = m & 1023;
    let frac = LOG2_TABLE[i] + (LOG2_TABLE[i + 1] - LOG2_TABLE[i]) * rest / 1024;
    n * 1_000_000 + frac
}

/// log2 of a value in thousandths (`x` = 1500 is 1.5), in thousandths; `None` for x <= 0.
pub fn log2_milli(x: i64) -> Option<i64> {
    if x > 0 {
        Some((log2_micro_int(x) - LOG2_1000_MICRO) / 1000)
    } else {
        None
    }
}

/// A ratio reading normalised: its log-ratio, clamped at ±log2(cap); `none` stays `none`.
pub fn log_norm(r: &Reading, cap: i64) -> Option<i64> {
    let bound = log2_milli(cap).unwrap_or(0);
    let v = r.v?;
    Some(if v <= 0 {
        -bound
    } else {
        log2_milli(v).unwrap_or(0).clamp(-bound, bound)
    })
}

/// A reading's margin against its bar: a ratio as the log-ratio of the two (2.1 against 1.5 is +0.485), any other type
/// as the difference, in the type's thousandths. `None`: no data, or a ratio bar at or below 0.
pub fn margin(ty: &StdType, v: Option<i64>, bar: i64) -> Option<i64> {
    let v = v?;
    match ty {
        StdType::Ratio => {
            if v <= 0 || bar <= 0 {
                return None;
            }
            Some((log2_micro_int(v) - log2_micro_int(bar)) / 1000)
        }
        _ => Some(v - bar),
    }
}

/// A roll-up of the children's readings (step 5; check 54 holds the legal ones): `stakes` per child weighs `weighted`.
/// `none` where no child has data (sum: any child has none: absence is not zero).
pub fn roll(
    ty: &StdType,
    agg: &Aggregation,
    kids: &[Reading],
    stakes: &[i64],
    cap: i64,
    weighted: bool,
) -> Reading {
    let m = Meta::of(kids);
    let with = |v: Option<i64>| Reading {
        v,
        capped: false,
        tier: m.tier,
        age: m.age,
        conf: m.confidence(weighted),
        parts: None,
    };
    let have: Vec<&Reading> = kids.iter().filter(|r| r.v.is_some()).collect();
    if have.is_empty() {
        return with(None);
    }
    match agg {
        Aggregation::Sum => {
            if m.none {
                return with(None);
            }
            with(Some(
                have.iter()
                    .map(|r| r.v.unwrap_or(0))
                    .fold(0i64, |a, b| a.saturating_add(b)),
            ))
        }
        Aggregation::Min => with(have.iter().filter_map(|r| r.v).min()),
        Aggregation::Max => with(have.iter().filter_map(|r| r.v).max()),
        Aggregation::RatioOfSums | Aggregation::Recompute => {
            if kids.iter().any(|r| r.parts.is_none()) {
                return with(None);
            }
            let (n, d) = kids
                .iter()
                .filter_map(|r| r.parts)
                .fold((0i64, 0i64), |a, p| {
                    (a.0.saturating_add(p.0), a.1.saturating_add(p.1))
                });
            let (v, capped) = quotient(ty, n, d, cap);
            Reading {
                capped,
                parts: Some((n, d)),
                ..with(v)
            }
        }
        Aggregation::Weighted(_) => {
            let mut num: i128 = 0;
            let mut den: i128 = 0;
            for (i, r) in kids.iter().enumerate() {
                if let Some(v) = r.v {
                    let w = stakes.get(i).copied().unwrap_or(MILLI).max(0) as i128;
                    num += v as i128 * w;
                    den += w;
                }
            }
            with(if den == 0 {
                None
            } else {
                Some((num / den) as i64)
            })
        }
        Aggregation::None => with(None),
    }
}

// ----------------------------------------------------------------------------- the plan: kinds, metrics, vectors

/// A situation kind as the runtime reads it (`situation k [in p] { ... }`): its parent, its anchor's kind, how its
/// instances are found, its places and members (each a function of the anchor).
pub struct KindDef {
    pub name: String,
    pub parent: Option<usize>,
    pub depth: u32,
    pub anchor: Option<String>,
    /// The anchor's kind in the host's table (`situation(x)` of a value of that kind).
    pub anchor_host: Option<u16>,
    pub partition: bool,
    pub found_by: Option<Arc<Func>>,
    pub places: Option<Arc<Func>>,
    pub members: Option<Arc<Func>>,
}

/// One entry of a kind's vector: a metric read with its arguments after the situation (`args`), as the support line
/// fills them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VecEntry {
    pub metric: String,
    pub args: Vec<Val>,
    /// Its name in the records: `force_ratio(opponent, remembered)`.
    pub label: String,
}

/// How a support line matches one argument of a read.
pub enum Match {
    Any,
    /// The situation's kind.
    Kind(usize),
    /// A fixed side or value.
    Is(Val),
    /// A fixed tier: it serves a read at that tier or a weaker one, and keeps its own.
    Tier(u8),
}

/// Where a native query's argument comes from.
pub enum Src {
    /// The situation's anchor.
    Anchor,
    /// The read's argument (its index among the metric's parameters).
    Arg(usize),
}

pub enum Imp {
    /// `by native q`: the query, its arguments, the tier it reads (fixed by the line, or the read's tier argument).
    Native {
        query: u16,
        args: Vec<Src>,
        fixed_tier: Option<u8>,
        tier_arg: Option<usize>,
    },
    /// `by reference`: the library's formula lowered with the binding's readings; its parameters' slots, the meta slot
    /// its sub-reads add to, and its body (a top-level quotient kept apart for its edge cases and its parts).
    Reference {
        slots: usize,
        params: Vec<usize>,
        meta: usize,
        body: Body,
    },
    /// `by roll agg`: the children's readings rolled up; `stakes` the force metric that weighs them, with the own side
    /// and the opponent as values.
    Roll {
        agg: Aggregation,
        stakes: Option<(Arc<MetricFunc>, Val, Val)>,
    },
}

pub enum Body {
    Quotient(super::compile::Ex, super::compile::Ex),
    Plain(super::compile::Ex),
}

pub struct LineImpl {
    pub matcher: Vec<Match>,
    pub imp: Imp,
    pub weighted: bool,
    pub line: u32,
}

/// One metric of the binding as the runtime reads it: its type and its support lines in order (the first that matches
/// a read answers it).
pub struct MetricFunc {
    pub name: String,
    pub ty: StdType,
    pub lines: Vec<LineImpl>,
    pub cap: i64,
    /// Its first parameter is a situation.
    pub situated: bool,
}

impl MetricFunc {
    /// The reading of this metric for `args` (the metric's parameters in order; the situation first where it has one):
    /// this think's shared reading where Orient computed it already, else computed now (and shared), within the loop's
    /// budget (spent: `none`, the record marks the breach).
    pub fn read(&self, h: &dyn Host, args: &[Val]) -> Result<Reading, Fault> {
        let key = (self.name.clone(), args.to_vec());
        let assessment = h.assess_view().and_then(|p| p.assessment);
        if let Some(a) = assessment {
            if let Some(r) = a.cached(&key) {
                return Ok(r);
            }
            if a.frozen.load(Ordering::Relaxed) {
                // a frozen assessment computes nothing (`freeze`): its owner evaluates again in order
                a.missed.store(true, Ordering::Relaxed);
                return Ok(Reading::none());
            }
            if !a.spend() {
                return Ok(Reading::none());
            }
        }
        let r = self.compute(h, args)?;
        if let Some(a) = assessment {
            a.state().cache.insert(key, r.clone());
        }
        Ok(r)
    }

    /// The stakes of situation `s`: the own force in it (`me`) plus the opponent's (`them`), remembered, neither below 0.
    pub(crate) fn stakes(&self, h: &dyn Host, s: &Val, me: &Val, them: &Val) -> Result<i64, Fault> {
        let own = self.read(h, &[s.clone(), me.clone()])?.v.unwrap_or(0);
        let remembered = Val::Ent(TIER_KIND, REMEMBERED as i64);
        let foe = self
            .read(h, &[s.clone(), them.clone(), remembered])?
            .v
            .unwrap_or(0);
        Ok(own.max(0).saturating_add(foe.max(0)))
    }

    fn matches(m: &[Match], args: &[Val]) -> bool {
        m.iter().enumerate().all(|(i, x)| match (x, args.get(i)) {
            (Match::Any, _) => true,
            (Match::Kind(k), Some(v)) => situation_of(v).is_some_and(|(kk, _)| kk == *k),
            (Match::Is(want), Some(v)) => v == want,
            (Match::Tier(t), Some(Val::Ent(TIER_KIND, got))) => *got as u8 >= *t,
            (Match::Tier(t), None | Some(Val::None)) => *t == SEEN,
            _ => false,
        })
    }

    fn compute(&self, h: &dyn Host, args: &[Val]) -> Result<Reading, Fault> {
        let Some(line) = self.lines.iter().find(|l| Self::matches(&l.matcher, args)) else {
            // No support line serves these arguments: no data.
            return Ok(Reading::none());
        };
        let fault = |msg: String| Fault {
            line: line.line,
            msg,
        };
        match &line.imp {
            Imp::Native {
                query,
                args: src,
                fixed_tier,
                tier_arg,
            } => {
                let mut qa = Vec::with_capacity(src.len());
                for s in src {
                    qa.push(match s {
                        Src::Anchor => args
                            .first()
                            .and_then(situation_of)
                            .map(|x| x.1.clone())
                            .ok_or_else(|| {
                                fault(format!(
                                    "`{}`: its first argument is no situation",
                                    self.name
                                ))
                            })?,
                        Src::Arg(i) => args.get(*i).cloned().unwrap_or(Val::None),
                    });
                }
                let tier = fixed_tier
                    .or_else(|| {
                        tier_arg.and_then(|i| match args.get(i) {
                            Some(Val::Ent(TIER_KIND, t)) => Some(*t as u8),
                            _ => None,
                        })
                    })
                    .unwrap_or(SEEN);
                match h.query(*query, &qa).map_err(fault)? {
                    Val::Num(v) => Ok(Reading {
                        v: Some(v),
                        capped: false,
                        tier,
                        age: 0,
                        conf: MILLI,
                        parts: None,
                    }),
                    Val::None => Ok(Reading::none()),
                    other => Err(fault(format!(
                        "`{}`'s native query gave {other:?}, no number",
                        self.name
                    ))),
                }
            }
            Imp::Reference {
                slots,
                params,
                meta,
                body,
            } => {
                let mut fr = Frame::new(*slots);
                for (s, a) in params
                    .iter()
                    .zip(args.iter().chain(std::iter::repeat(&Val::None)))
                {
                    fr.slots[*s] = a.clone();
                }
                fr.slots[*meta] = Meta::default().to_val();
                match body {
                    Body::Quotient(n, d) => {
                        let (nv, dv) = (n(&mut fr, h)?, d(&mut fr, h)?);
                        let m = Meta::from_val(&fr.slots[*meta]);
                        let (Val::Num(nv), Val::Num(dv)) = (nv, dv) else {
                            return Ok(m.reading(None, line.weighted));
                        };
                        if m.none {
                            return Ok(m.reading(None, line.weighted));
                        }
                        let (v, capped) = quotient(&self.ty, nv, dv, self.cap);
                        Ok(Reading {
                            capped,
                            parts: Some((nv, dv)),
                            ..m.reading(v, line.weighted)
                        })
                    }
                    Body::Plain(e) => {
                        let v = e(&mut fr, h)?;
                        let m = Meta::from_val(&fr.slots[*meta]);
                        Ok(m.reading(v.num(), line.weighted))
                    }
                }
            }
            Imp::Roll { agg, stakes } => {
                let s = args
                    .first()
                    .ok_or_else(|| fault(format!("`{}`: a roll-up of no situation", self.name)))?;
                let a = h.assess_view().and_then(|p| p.assessment).ok_or_else(|| {
                    fault(format!(
                        "`{}` rolls up its children: Orient's situations are not in this hook",
                        self.name
                    ))
                })?;
                let me = a.index_of(s).ok_or_else(|| {
                    fault(format!(
                        "`{}`: the situation {s:?} is not among this think's",
                        self.name
                    ))
                })?;
                let mut kids = Vec::new();
                let mut weights = Vec::new();
                for (i, c) in a.instances.iter().enumerate() {
                    if c.parent != Some(me) {
                        continue;
                    }
                    let mut ca = args.to_vec();
                    ca[0] = a.instances[i].val();
                    kids.push(self.read(h, &ca)?);
                    // A child's stakes: the own force in it plus the opponent's, remembered.
                    if let Some((f, me, them)) = stakes {
                        weights.push(f.stakes(h, &ca[0], me, them)?);
                    }
                }
                Ok(roll(
                    &self.ty,
                    agg,
                    &kids,
                    &weights,
                    self.cap,
                    line.weighted,
                ))
            }
        }
    }
}

/// The binding's situations and metrics as the runtime reads them (built from its declarations once, with the program).
pub struct Plan {
    /// The kinds in name order (`situation_val`'s index).
    pub kinds: Vec<KindDef>,
    /// Per kind, its vector.
    pub vectors: Vec<Vec<VecEntry>>,
    pub metrics: BTreeMap<String, Arc<MetricFunc>>,
    /// The cap of ratios (thousandths), the assess budget per loop and think, the record's default maximum.
    pub cap: i64,
    pub budget: u32,
    pub record_max: usize,
    /// The binding's time step (ms, `Binding::trend_step_ms`): a trend is per second, or per turn in a binding with `time
    /// turns` (1000: a step counts as one unit).
    pub step_ms: i64,
    /// The player `self` as a value (the root kinds' anchor).
    pub me: Val,
    /// Support lines that could not be lowered, and why (they serve no read).
    pub refused: Vec<(String, String)>,
}

impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Plan {{ kinds: {:?}, metrics: {:?}, vectors: {:?} }}",
            self.kinds.iter().map(|k| &k.name).collect::<Vec<_>>(),
            self.metrics.keys().collect::<Vec<_>>(),
            self.vectors
        )
    }
}

/// One situation instance of this think.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub kind: usize,
    pub anchor: Val,
    pub parent: Option<usize>,
    pub depth: u32,
}

impl Instance {
    pub fn val(&self) -> Val {
        situation_val(self.kind, self.anchor.clone())
    }
}

/// One think's situations and the readings computed so far (each once per think, in Orient), shared by every form and
/// loop of the think, with the running loop's budget.
///
/// Behind a lock (`Sync`), so that a host may evaluate forms on several threads while they read it. The budget makes
/// the readings depend on the order of the evaluations (a read past it gives `none`), so such a host `freeze`s it: a
/// frozen assessment answers from the readings it holds and computes none; a read that would compute is noted
/// (`missed`), and the host evaluates the phase again in order, unfrozen.
#[derive(Debug, Default)]
pub struct Assessment {
    pub instances: Vec<Instance>,
    state: Mutex<AssessState>,
    /// Metric evaluations over the think (the cost's count).
    pub evaluated: Count,
    frozen: AtomicBool,
    missed: AtomicBool,
}

/// The readings computed so far and the running loop's budget (`Assessment`).
#[derive(Debug, Default)]
struct AssessState {
    cache: BTreeMap<(String, Vec<Val>), Reading>,
    spent: u32,
    budget: u32,
    breach: bool,
}

/// A count that threads may share (`Assessment::evaluated`).
#[derive(Debug, Default)]
pub struct Count(AtomicU32);

impl Count {
    pub fn get(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    fn add(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl Assessment {
    pub fn new(instances: Vec<Instance>) -> Assessment {
        let a = Assessment {
            instances,
            ..Default::default()
        };
        a.state().budget = u32::MAX;
        a
    }

    fn state(&self) -> MutexGuard<'_, AssessState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cached(&self, key: &(String, Vec<Val>)) -> Option<Reading> {
        self.state().cache.get(key).cloned()
    }

    /// Frozen (`on`): a read answers from the readings already computed; one that would compute gives `none` and is
    /// noted (`missed`), and nothing of the assessment changes. Not frozen: reads compute. Freezing clears the note.
    pub fn freeze(&self, on: bool) {
        if on {
            self.missed.store(false, Ordering::Relaxed);
        }
        self.frozen.store(on, Ordering::Relaxed);
    }

    /// Did a read while frozen want a reading not yet computed?
    pub fn missed(&self) -> bool {
        self.missed.load(Ordering::Relaxed)
    }

    /// A loop's evaluation starts, with `budget` metric evaluations to spend.
    pub fn start_loop(&self, budget: u32) {
        let mut s = self.state();
        s.spent = 0;
        s.budget = budget;
        s.breach = false;
    }

    /// One more evaluation; false when the budget is spent (the breach is noted).
    fn spend(&self) -> bool {
        let mut s = self.state();
        if s.spent >= s.budget {
            s.breach = true;
            return false;
        }
        s.spent += 1;
        self.evaluated.add();
        true
    }

    /// Did the running loop spend its budget?
    pub fn breached(&self) -> bool {
        self.state().breach
    }

    pub fn index_of(&self, s: &Val) -> Option<usize> {
        self.instances.iter().position(|i| i.val() == *s)
    }

    /// The parent instance of `s`.
    pub fn parent_of(&self, s: &Val) -> Option<Val> {
        let i = self.index_of(s)?;
        self.instances[i].parent.map(|p| self.instances[p].val())
    }

    /// Is instance `i` the situation `within` or below it?
    pub fn within(&self, i: usize, within: &Val) -> bool {
        let mut cur = Some(i);
        let mut steps = 0;
        while let Some(c) = cur {
            if self.instances[c].val() == *within {
                return true;
            }
            cur = self.instances[c].parent;
            steps += 1;
            if steps > self.instances.len() {
                return false;
            }
        }
        false
    }
}

/// What a host offers the assessment besides its queries (`Host::assess_view`): this think's assessment and the records the
/// evaluating loop reads (its own first, then its ancestors').
pub struct AssessView<'a> {
    pub assessment: Option<&'a Assessment>,
    pub records: &'a [&'a Record],
}

/// A host with assessment state: the binding's host for every query, this think's assessment, the loop's records.
pub struct LHost<'a> {
    pub inner: &'a dyn Host,
    pub assessment: Option<&'a Assessment>,
    pub records: Vec<&'a Record>,
}

impl Host for LHost<'_> {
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
    fn assess_view(&self) -> Option<AssessView<'_>> {
        Some(AssessView {
            assessment: self.assessment,
            records: &self.records,
        })
    }
}

/// One situation's vector as computed this think.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vector {
    pub kind: usize,
    pub anchor: Val,
    pub items: Vec<(VecEntry, Reading)>,
    /// The loop's budget ran out before the vector was complete (the hard brake).
    pub breach: bool,
}

impl Vector {
    pub fn situation(&self) -> Val {
        situation_val(self.kind, self.anchor.clone())
    }

    /// The reading of `metric` with `args` (after the situation).
    pub fn get(&self, metric: &str, args: &[Val]) -> Option<&Reading> {
        self.items
            .iter()
            .find(|(e, _)| e.metric == metric && e.args == args)
            .map(|x| &x.1)
    }
}

impl Plan {
    pub fn kind_index(&self, name: &str) -> Option<usize> {
        self.kinds.iter().position(|k| k.name == name)
    }

    /// `situation(x)` for an anchor value: the kind anchored on its kind (the first by depth and name).
    pub fn situation_for(&self, anchor: &Val) -> Option<Val> {
        let Val::Ent(hk, _) = anchor else { return None };
        let k = (0..self.kinds.len())
            .filter(|&i| self.kinds[i].anchor_host == Some(*hk))
            .min_by_key(|&i| (self.kinds[i].depth, self.kinds[i].name.clone()))?;
        Some(situation_val(k, anchor.clone()))
    }

    /// The kinds `names` and every kind above them (their instances need their parents).
    pub fn with_ancestors(&self, names: &[String]) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for n in names {
            let mut k = self.kind_index(n);
            while let Some(i) = k {
                if !out.insert(i) {
                    break;
                }
                k = self.kinds[i].parent;
            }
        }
        out
    }

    /// Step 1, delimit: this think's instances of `kinds` (each with its parents): the root kinds' (anchored on the
    /// player), then the found ones per parent instance; in (depth, kind, anchor) order, each once. A finder's fault is
    /// returned with the instances found so far.
    pub fn delimit(&self, h: &dyn Host, kinds: &BTreeSet<usize>) -> (Vec<Instance>, Vec<Fault>) {
        let mut out: Vec<Instance> = Vec::new();
        let mut faults = Vec::new();
        let mut order: Vec<usize> = kinds.iter().copied().collect();
        order.sort_by_key(|&k| (self.kinds[k].depth, self.kinds[k].name.clone()));
        for k in order {
            let kd = &self.kinds[k];
            match kd.parent {
                None => out.push(Instance {
                    kind: k,
                    anchor: self.me.clone(),
                    parent: None,
                    depth: 0,
                }),
                Some(p) => {
                    let Some(f) = &kd.found_by else { continue };
                    let parents: Vec<usize> =
                        (0..out.len()).filter(|&i| out[i].kind == p).collect();
                    for pi in parents {
                        match f.call(h, &[out[pi].anchor.clone()]) {
                            Ok(Val::Set(s)) => {
                                for a in s.iter() {
                                    if !out.iter().any(|x| x.kind == k && x.anchor == *a) {
                                        out.push(Instance {
                                            kind: k,
                                            anchor: a.clone(),
                                            parent: Some(pi),
                                            depth: kd.depth,
                                        });
                                    }
                                }
                            }
                            Ok(Val::None) => {}
                            Ok(other) => faults.push(Fault {
                                line: f.line,
                                msg: format!(
                                    "`situation {}`'s `found by` gave {other:?}, no set",
                                    kd.name
                                ),
                            }),
                            Err(e) => faults.push(e),
                        }
                    }
                }
            }
        }
        // (depth, kind, anchor); the parents' indices follow the sort.
        let mut idx: Vec<usize> = (0..out.len()).collect();
        idx.sort_by(|&a, &b| {
            (out[a].depth, &self.kinds[out[a].kind].name, &out[a].anchor).cmp(&(
                out[b].depth,
                &self.kinds[out[b].kind].name,
                &out[b].anchor,
            ))
        });
        let pos: BTreeMap<usize, usize> = idx
            .iter()
            .enumerate()
            .map(|(new, &old)| (old, new))
            .collect();
        let sorted = idx
            .iter()
            .map(|&i| Instance {
                parent: out[i].parent.map(|p| pos[&p]),
                ..out[i].clone()
            })
            .collect();
        (sorted, faults)
    }

    /// Steps 2-7 for one loop: the vectors of `kinds` within `within` (the loop's situation; `None`: every instance),
    /// computed through `h` (a host whose `assess` holds `a`), within the plan's budget. A metric's fault gives `none`
    /// and is returned.
    pub fn vectors(
        &self,
        h: &dyn Host,
        a: &Assessment,
        within: Option<&Val>,
        kinds: &[usize],
    ) -> (Vec<Vector>, Vec<Fault>) {
        a.start_loop(self.budget);
        let mut out = Vec::new();
        let mut faults = Vec::new();
        for (i, inst) in a.instances.iter().enumerate() {
            if !kinds.contains(&inst.kind) || within.is_some_and(|w| !a.within(i, w)) {
                continue;
            }
            let s = inst.val();
            let mut items = Vec::new();
            for e in &self.vectors[inst.kind] {
                let Some(m) = self.metrics.get(&e.metric) else {
                    continue;
                };
                let mut args = Vec::with_capacity(e.args.len() + 1);
                if m.situated {
                    args.push(s.clone());
                }
                args.extend(e.args.iter().cloned());
                let r = m.read(h, &args).unwrap_or_else(|f| {
                    faults.push(f);
                    Reading::none()
                });
                items.push((e.clone(), r));
            }
            out.push(Vector {
                kind: inst.kind,
                anchor: inst.anchor.clone(),
                items,
                breach: a.breached(),
            });
        }
        (out, faults)
    }
}

// ----------------------------------------------------------------------------- the record

/// One entry of a loop's record: the vectors kept at one think.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub tick: i64,
    pub vectors: Vec<Vector>,
}

/// A loop's record: the vectors of the kinds its `record` names, every `every` thinks, within `keep` ticks (`None`: by
/// the maximum only) and at most `max` entries, the oldest dropped first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub kinds: Vec<usize>,
    pub every: u32,
    pub keep: Option<i64>,
    pub max: usize,
    pub entries: VecDeque<Entry>,
    thinks: u32,
    /// An entry was kept with the budget spent (the record marks the breach).
    pub breaches: u32,
}

impl Record {
    pub fn new(kinds: Vec<usize>, every: u32, keep: Option<i64>, max: usize) -> Record {
        Record {
            kinds,
            every: every.max(1),
            keep,
            max: max.max(1),
            entries: VecDeque::new(),
            thinks: 0,
            breaches: 0,
        }
    }

    /// A record rebuilt from everything it holds (as its parts and `thinks()` give them out): a host that writes a record
    /// out reads it back with this, and the rebuilt record equals the original and goes on the same way.
    pub fn from_parts(
        kinds: Vec<usize>,
        every: u32,
        keep: Option<i64>,
        max: usize,
        entries: VecDeque<Entry>,
        thinks: u32,
        breaches: u32,
    ) -> Record {
        Record {
            kinds,
            // (As `new`: a record never has 0 for these, so a rebuilt one equals its original.)
            every: every.max(1),
            keep,
            max: max.max(1),
            entries,
            thinks,
            breaches,
        }
    }

    /// How many of the loop's thinks went by since the record began (what `is_due` counts).
    pub fn thinks(&self) -> u32 {
        self.thinks
    }

    /// Is a vector due at the loop's next think (every n of its thinks, the first at once)?
    pub fn is_due(&self) -> bool {
        self.thinks % self.every == 0
    }

    /// One of the loop's thinks went by.
    pub fn advance(&mut self) {
        self.thinks += 1;
    }

    /// Keeps the vectors of `now`, then drops what lies beyond the window and the maximum.
    pub fn push(&mut self, now: i64, vectors: Vec<Vector>) {
        if vectors.iter().any(|v| v.breach) {
            self.breaches += 1;
        }
        self.entries.push_back(Entry { tick: now, vectors });
        if let Some(k) = self.keep {
            while self.entries.front().is_some_and(|e| e.tick < now - k) {
                self.entries.pop_front();
            }
        }
        while self.entries.len() > self.max {
            self.entries.pop_front();
        }
    }

    /// The reading of `metric(args)` of situation `s` as recorded at the newest entry at least `ago` ticks before `now`,
    /// aged by the time since (`was(m(s), ago: d)`).
    pub fn was(&self, s: &Val, metric: &str, args: &[Val], ago: i64, now: i64) -> Option<Reading> {
        self.entries
            .iter()
            .rev()
            .filter(|e| e.tick <= now - ago)
            .find_map(|e| {
                e.vectors
                    .iter()
                    .find(|v| v.situation() == *s)
                    .and_then(|v| v.get(metric, args))
                    .map(|r| r.older(now - e.tick))
            })
    }

    /// The values of `metric(args)` of `s` within `window` ticks before `now`, oldest first: (tick, value).
    pub fn series(
        &self,
        s: &Val,
        metric: &str,
        args: &[Val],
        window: i64,
        now: i64,
    ) -> Vec<(i64, i64)> {
        self.entries
            .iter()
            .filter(|e| e.tick >= now - window)
            .filter_map(|e| {
                e.vectors
                    .iter()
                    .find(|v| v.situation() == *s)
                    .and_then(|v| v.get(metric, args))
                    .and_then(|r| r.v)
                    .map(|v| (e.tick, v))
            })
            .collect()
    }

    /// The vector of `s` at the newest entry.
    pub fn last(&self, s: &Val) -> Option<&Vector> {
        self.entries
            .back()
            .and_then(|e| e.vectors.iter().find(|v| v.situation() == *s))
    }
}

/// `trend(m(s), w)` (over the record): the slope of the oldest and the newest recorded values within `window` ticks, in
/// the metric's thousandths per second; `None` with fewer than two values.
pub fn trend(
    records: &[&Record],
    s: &Val,
    metric: &str,
    args: &[Val],
    window: i64,
    now: i64,
    step_ms: i64,
) -> Option<i64> {
    let series = records
        .iter()
        .map(|r| r.series(s, metric, args, window, now))
        .find(|x| x.len() >= 2)?;
    let (t0, v0) = series[0];
    let (t1, v1) = *series.last()?;
    (t1 > t0)
        .then(|| ((v1 - v0) as i128 * 1000 / ((t1 - t0) as i128 * step_ms.max(1) as i128)) as i64)
}

/// `was(m(s), ago: d)` over the records the loop reads (its own first).
pub fn was(
    records: &[&Record],
    s: &Val,
    metric: &str,
    args: &[Val],
    ago: i64,
    now: i64,
) -> Option<Reading> {
    records
        .iter()
        .find_map(|r| r.was(s, metric, args, ago, now))
}
