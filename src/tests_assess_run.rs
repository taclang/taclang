//! The assessment's runtime: the fixed-point types (quotients, `none`, `capped`, the log2 table, margins), the roll-ups
//! and the propagation, Orient's procedure over a toy binding (delimit, the vectors, native reads, the reference
//! formulas with their `using` adapters, the budget, determinism), the record (`was`, `trend`, its window and maximum),
//! metric reads in a form, and Assess's outcomes (a margin with its trend, a proposal's candidates in their fixed
//! order, an escalation, a report). Toy texts with their own numbers.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::ast::{Aggregation, Expr, StdType};
use super::compile::{Host, HostTable, Val, MILLI, TIER_KIND};
use super::outcome::{self, Kind};
use super::situ::{self, Assessment, LHost, Meta, Reading, Record, Vector};
use super::tests_util::{not_asked, numbers, steps_50, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        credits: value;
  query       fronts_of(player): set(boundary), own_v(boundary): credits, foe_v(boundary, tier): credits,
              army(player): credits, foe_army(player): credits, stock(): credits, worth(region): 1,
              held(player): set(region), seen_at(region): s, zones(): set(region), zone_of(boundary): set(region),
              lost(player): bool;
  param       toy.*;
  param       toy.*_s: number s;
  subset      actions hold;
  subset      reads situation, root, places, parent, children, was, tier, capped, confidence, score;
  subset      clauses scope, priority, cycle, observe, orient, decide, act, assess, continue, abort, change, record,
              propose, escalate, inform, report, spawn, each, score, wants, when, where, do, claims, goals, weights, serves;
  ratio       cap 8;
  situation   whole { sides self, opponent; anchor player; places zones(); }
  situation   front in whole { sides self, opponent; anchor boundary; found by fronts_of(self); siblings partition;
                               places zone_of(anchor); }
  metric      force(front, self) by native own_v;
  metric      force(front, opponent, tier) by native foe_v;
  metric      force(whole, self) by native army;
  metric      force(whole, opponent, seen) by native foe_army;
  metric      force_ratio by reference;
  metric      commitment_share by reference confidence weighted;
  metric      control_share by reference using controls: held;
  metric      coverage(whole, toy.fresh_s) by reference using age: seen_at;
  metric      coverage(front, toy.fresh_s) by reference using age: seen_at;
  metric      bank(self) by native stock;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.fresh_s", 10.0),
        ("toy.slow_s", 5.0),
        ("toy.long_s", 60.0),
        ("toy.bar", 1.5),
        ("toy.bring", 3.0),
        ("toy.trend_s", 30.0),
        ("toy.cover_min", 0.5),
        ("toy.keep_s", 20.0),
        ("toy.n", 3.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[
        ("fronts_of", 0),
        ("own_v", 1),
        ("foe_v", 2),
        ("army", 3),
        ("foe_army", 4),
        ("stock", 5),
        ("worth", 6),
        ("held", 7),
        ("seen_at", 8),
        ("zones", 9),
        ("zone_of", 10),
        ("lost", 11),
    ],
    fields: &[],
    facts: &[],
    actions: &[("hold", 0)],
    kinds: &["region", "player", "boundary"],
    events: &[],
    precision: steps_50,
    literal: steps_50,
};

const REGION: u16 = 0;
const PLAYER: u16 = 1;
const BOUNDARY: u16 = 2;

/// The toy's world: two fronts (keys 7 and 3), four regions (0, 1 at front 3; 2, 3 at front 7), the own side holding 0
/// and 2, the opponent 1 and 3.
#[derive(Clone)]
struct Toy {
    fronts: Vec<i64>,
    own: BTreeMap<i64, i64>,
    foe: BTreeMap<i64, i64>,
    army: i64,
    foe_army: i64,
    now: i64,
    seen: BTreeMap<i64, i64>,
    lost: bool,
}

fn toy() -> Toy {
    Toy {
        fronts: vec![7, 3],
        own: [(3, 900), (7, 300)].into(),
        foe: [(3, 600), (7, 0)].into(),
        army: 2400,
        foe_army: 1200,
        now: 1000,
        seen: [(0, 1000), (1, 900), (2, 500), (3, 0)].into(),
        lost: false,
    }
}

fn rset(rs: &[i64]) -> Val {
    let mut v: Vec<Val> = rs.iter().map(|&r| Val::Ent(REGION, r)).collect();
    v.sort();
    Val::Set(Arc::new(v))
}

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let key = || match &args[0] {
            Val::Ent(BOUNDARY, k) => Ok(*k),
            x => Err(format!("a boundary expected, found {x:?}")),
        };
        Ok(match id {
            0 => {
                let mut v: Vec<Val> = self.fronts.iter().map(|&k| Val::Ent(BOUNDARY, k)).collect();
                v.sort();
                Val::Set(Arc::new(v))
            }
            1 => Val::Num(self.own.get(&key()?).copied().unwrap_or(0) * MILLI),
            2 => Val::Num(self.foe.get(&key()?).copied().unwrap_or(0) * MILLI),
            3 => Val::Num(self.army * MILLI),
            4 => Val::Num(self.foe_army * MILLI),
            5 => Val::Num(450 * MILLI),
            // worth(R): region r is worth r + 1.
            6 => match &args[0] {
                Val::Ent(REGION, r) => Val::Num((r + 1) * MILLI),
                x => return Err(format!("a region expected, found {x:?}")),
            },
            7 => match &args[0] {
                Val::Ent(PLAYER, -1) => rset(&[0, 2]),
                Val::Ent(PLAYER, -2) => rset(&[1, 3]),
                x => return Err(format!("a side expected, found {x:?}")),
            },
            8 => match &args[0] {
                Val::Ent(REGION, r) => Val::Num(self.seen.get(r).copied().unwrap_or(0) * MILLI),
                x => return Err(format!("a region expected, found {x:?}")),
            },
            9 => rset(&[0, 1, 2, 3]),
            10 => match key()? {
                3 => rset(&[0, 1]),
                _ => rset(&[2, 3]),
            },
            11 => Val::Bool(self.lost),
            _ => return Err(format!("no query {id}")),
        })
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("no field".into())
    }
    fn fact(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Err("no fact".into())
    }
    fn now(&self) -> i64 {
        self.now
    }
    not_asked!(instance);
}

fn compile_toy(text: &str) -> Program {
    let s = two(BINDING, text);
    Program::compile(&s, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn tier(t: u8) -> Val {
    Val::Ent(TIER_KIND, t as i64)
}

const ME: Val = Val::Ent(PLAYER, -1);
const THEM: Val = Val::Ent(PLAYER, -2);

/// One think's Orient over every instance: the assessment and each kind's vectors.
fn orient(p: &Program, h: &Toy) -> (Assessment, Vec<Vector>) {
    let plan = p.situations.as_ref().expect("the toy declares situations");
    let all: Vec<String> = plan.kinds.iter().map(|k| k.name.clone()).collect();
    let (inst, faults) = plan.delimit(h, &plan.with_ancestors(&all));
    assert!(faults.is_empty(), "{faults:?}");
    let a = Assessment::new(inst);
    let lh = LHost {
        inner: h,
        assessment: Some(&a),
        records: Vec::new(),
    };
    let kinds: Vec<usize> = (0..plan.kinds.len()).collect();
    let (vs, faults) = plan.vectors(&lh, &a, None, &kinds);
    assert!(faults.is_empty(), "{faults:?}");
    (a, vs)
}

#[test]
fn the_standard_types_quotients_capped_none_and_the_log2_table() {
    // A ratio over a zero denominator: capped at the cap when the numerator is above 0, none when both are 0; beyond the
    // cap capped too; a share over a zero whole none; toward zero.
    let cap = 8 * MILLI;
    assert_eq!(
        situ::quotient(&StdType::Ratio, 900, 600, cap),
        (Some(1500), false)
    );
    assert_eq!(
        situ::quotient(&StdType::Ratio, 900, 0, cap),
        (Some(cap), true)
    );
    assert_eq!(situ::quotient(&StdType::Ratio, 0, 0, cap), (None, false));
    assert_eq!(
        situ::quotient(&StdType::Ratio, 9000, 100, cap),
        (Some(cap), true)
    );
    assert_eq!(situ::quotient(&StdType::Share, 5, 0, cap), (None, false));
    assert_eq!(
        situ::quotient(&StdType::Share, 2, 3, cap),
        (Some(666), false)
    );
    // log2 in thousandths from the bit length and the fixed table: symmetric, exact at powers of two, within a
    // thousandth of the true value (the test's float only checks the table).
    assert_eq!(
        (
            situ::log2_milli(1000),
            situ::log2_milli(2000),
            situ::log2_milli(500),
            situ::log2_milli(8000)
        ),
        (Some(0), Some(1000), Some(-1000), Some(3000))
    );
    assert_eq!((situ::log2_milli(0), situ::log2_milli(-5)), (None, None));
    for x in (1..4000).step_by(7).chain([12345, 99_999, 1_000_000_007]) {
        let want = ((x as f64) / 1000.0).log2() * 1000.0;
        let got = situ::log2_milli(x).unwrap() as f64;
        assert!(
            (got - want).abs() <= 1.5,
            "log2({x}/1000): {got} against {want}"
        );
    }
    // Normalised: a log-ratio clamped at ±log2(cap); a margin of a ratio is its log-ratio against the bar (2.1 against
    // 1.5 is +0.485), of any other type the difference.
    assert_eq!(situ::log_norm(&Reading::seen(64 * MILLI), cap), Some(3000));
    assert_eq!(situ::log_norm(&Reading::seen(MILLI / 64), cap), Some(-3000));
    assert_eq!(situ::log_norm(&Reading::none(), cap), None);
    assert_eq!(situ::margin(&StdType::Ratio, Some(2100), 1500), Some(485));
    assert_eq!(situ::margin(&StdType::Ratio, Some(600), 1500), Some(-1321));
    assert_eq!(situ::margin(&StdType::Share, Some(300), 500), Some(-200));
    assert_eq!(situ::margin(&StdType::Time, None, 500), None);
}

#[test]
fn roll_ups_and_propagation_follow_the_types() {
    let cap = 16 * MILLI;
    let q = |n: i64, d: i64, t: u8, conf: i64| Reading {
        v: situ::quotient(&StdType::Ratio, n, d, cap).0,
        capped: false,
        tier: t,
        age: n / 100,
        conf,
        parts: Some((n, d)),
    };
    // Three encounters at 3:1, 3:1 and 0.6:1 of one size: the ratio of the summed parts, or the weakest link (which names
    // the third for Decide).
    let kids = [
        q(3000, 1000, situ::SEEN, 1000),
        q(3000, 1000, situ::REMEMBERED, 700),
        q(600, 1000, situ::SEEN, 900),
    ];
    let sums = situ::roll(
        &StdType::Ratio,
        &Aggregation::RatioOfSums,
        &kids,
        &[],
        cap,
        false,
    );
    assert_eq!((sums.v, sums.parts), (Some(2200), Some((6600, 3000))));
    let weakest = situ::roll(&StdType::Ratio, &Aggregation::Min, &kids, &[], cap, false);
    assert_eq!(weakest.v, Some(600));
    // Propagation: the weakest tier, the largest age, the smallest confidence; weighted: by value.
    assert_eq!(
        (sums.tier, sums.age, sums.conf),
        (situ::REMEMBERED, 30, 700)
    );
    let w = situ::roll(&StdType::Ratio, &Aggregation::Min, &kids, &[], cap, true);
    assert_eq!(
        w.conf,
        (3000 * 1000 + 3000 * 700 + 600 * 900) / 6600,
        "the value-weighted mean of the inputs' confidences"
    );
    // A sum with a child without data is none (absence is not zero); min and max take the children that have data.
    let vals = [Reading::seen(400), Reading::none(), Reading::seen(100)];
    assert_eq!(
        situ::roll(&StdType::Value, &Aggregation::Sum, &vals, &[], cap, false).v,
        None
    );
    assert_eq!(
        situ::roll(&StdType::Value, &Aggregation::Max, &vals, &[], cap, false).v,
        Some(400)
    );
    assert_eq!(
        situ::roll(
            &StdType::Value,
            &Aggregation::Sum,
            &[Reading::seen(400), Reading::seen(100)],
            &[],
            cap,
            false
        )
        .v,
        Some(500)
    );
    // Scores weighted by stakes; no child: none.
    assert_eq!(
        situ::roll(
            &StdType::Score,
            &Aggregation::Weighted(Expr::Num {
                text: "0".into(),
                unit: None,
                line: 1
            }),
            &[Reading::seen(800), Reading::seen(200)],
            &[3000, 1000],
            cap,
            false
        )
        .v,
        Some(650)
    );
    assert_eq!(
        situ::roll(&StdType::Value, &Aggregation::Max, &[], &[], cap, false).v,
        None
    );
    // The meta of a formula's inputs, through a frame slot and back.
    let mut m = Meta::default();
    m.add(&Reading {
        tier: situ::BELIEVED,
        age: 40,
        conf: 300,
        ..Reading::seen(5)
    });
    m.add(&Reading::seen(7));
    assert_eq!(Meta::from_val(&m.to_val()), m);
    assert_eq!(
        (m.tier, m.age, m.conf, m.none),
        (situ::BELIEVED, 40, 300, false)
    );
}

#[test]
fn orient_delimits_the_situations_and_fills_each_kinds_vector() {
    let p = compile_toy("");
    let plan = p.situations.as_ref().unwrap();
    assert_eq!(
        plan.kinds
            .iter()
            .map(|k| k.name.as_str())
            .collect::<Vec<_>>(),
        ["front", "whole"],
        "the kinds in name order"
    );
    assert_eq!(plan.cap, 8 * MILLI, "the binding's ratio cap");
    // The vectors: the support lines covering the kind in order, a side left open as the own side and the opponent (a
    // ratio the opponent only), the own side with no tier, a tier left open remembered, coverage's window the line's.
    let labels = |k: &str| {
        plan.vectors[plan.kind_index(k).unwrap()]
            .iter()
            .map(|e| e.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels("front"),
        [
            "force(self)",
            "force(opponent, remembered)",
            "force_ratio(opponent, remembered)",
            "commitment_share(self)",
            "commitment_share(opponent, remembered)",
            "control_share(self)",
            "control_share(opponent)",
            "coverage(toy.fresh_s)"
        ]
    );
    assert_eq!(
        labels("whole"),
        [
            "force(self)",
            "force(opponent, seen)",
            "force_ratio(opponent, remembered)",
            "commitment_share(self)",
            "commitment_share(opponent, remembered)",
            "control_share(self)",
            "control_share(opponent)",
            "coverage(toy.fresh_s)",
            "bank(self)"
        ]
    );
    // Delimit: the whole, then its fronts by their keys (stable IDs: the anchors), each under the whole.
    let h = toy();
    let (a, vs) = orient(&p, &h);
    let whole = plan.kind_index("whole").unwrap();
    let front = plan.kind_index("front").unwrap();
    assert_eq!(
        a.instances
            .iter()
            .map(|i| (i.kind, i.anchor.clone(), i.parent, i.depth))
            .collect::<Vec<_>>(),
        vec![
            (whole, ME, None, 0),
            (front, Val::Ent(BOUNDARY, 3), Some(0), 1),
            (front, Val::Ent(BOUNDARY, 7), Some(0), 1)
        ]
    );
    assert_eq!(vs.len(), 3);
    let get = |v: &Vector, m: &str, args: &[Val]| {
        v.get(m, args)
            .cloned()
            .unwrap_or_else(|| panic!("{m}{args:?} in {v:?}"))
    };
    // Front 3: own 900, the opponent 600 at the tier read; the ratio by the reference formula, its tier the weakest input's.
    let f3 = &vs[1];
    assert_eq!(get(f3, "force", &[ME]), Reading::seen(900 * MILLI));
    assert_eq!(
        get(f3, "force", &[THEM.clone(), tier(situ::REMEMBERED)]),
        Reading {
            tier: situ::REMEMBERED,
            ..Reading::seen(600 * MILLI)
        }
    );
    let r3 = get(f3, "force_ratio", &[THEM.clone(), tier(situ::REMEMBERED)]);
    assert_eq!(
        (r3.v, r3.capped, r3.tier, r3.parts),
        (
            Some(1500),
            false,
            situ::REMEMBERED,
            Some((900 * MILLI, 600 * MILLI))
        )
    );
    // Commitment: the front's force over the whole's (900 of 2400 own; the opponent's 600 of 1200, the whole's read at
    // remembered served by its `seen` line, which keeps its tier).
    assert_eq!(get(f3, "commitment_share", &[ME]).v, Some(375));
    let c3 = get(
        f3,
        "commitment_share",
        &[THEM.clone(), tier(situ::REMEMBERED)],
    );
    assert_eq!((c3.v, c3.tier), (Some(500), situ::REMEMBERED));
    // Control share (the `using controls: held` adapter: membership in the set): front 3 covers regions 0 (worth 1, own) and
    // 1 (worth 2, the opponent's).
    assert_eq!(
        (
            get(f3, "control_share", &[ME]).v,
            get(f3, "control_share", std::slice::from_ref(&THEM)).v
        ),
        (Some(333), Some(666))
    );
    // Coverage (the `using age: seen_at` adapter: now less the stamp): at tick 1000 with 10 s = 200 ticks, regions 0 and 1
    // were seen within it (worth 1 + 2 of 3).
    assert_eq!(get(f3, "coverage", &[Val::Num(200 * MILLI)]).v, Some(1000));
    // Front 7: no opponent there: the ratio is capped at the cap (8), commitment 0 of the opponent's 1200.
    let f7 = &vs[2];
    let r7 = get(f7, "force_ratio", &[THEM.clone(), tier(situ::REMEMBERED)]);
    assert_eq!((r7.v, r7.capped), (Some(8 * MILLI), true));
    assert_eq!(
        get(f7, "coverage", &[Val::Num(200 * MILLI)]).v,
        Some(0),
        "regions 2 and 3 last seen 500 and never"
    );
    // The whole: the opponent's army as seen (its line fixes the tier), the ratio 2400 : 1200 (seen, the weakest input),
    // the bank on the root kind.
    let w = &vs[0];
    let rw = get(w, "force_ratio", &[THEM.clone(), tier(situ::REMEMBERED)]);
    assert_eq!((rw.v, rw.tier), (Some(2000), situ::SEEN));
    assert_eq!(get(w, "commitment_share", &[ME]).v, Some(1000));
    assert_eq!(
        get(w, "control_share", &[ME]).v,
        Some(400),
        "regions 0 and 2: worth 1 + 3 of 10"
    );
    assert_eq!(get(w, "bank", &[ME]).v, Some(450 * MILLI));
    // Both sides without force at a front: none, never 0.
    let mut quiet = toy();
    quiet.own.insert(7, 0);
    let (_, vs) = orient(&p, &quiet);
    assert_eq!(
        get(
            &vs[2],
            "force_ratio",
            &[THEM.clone(), tier(situ::REMEMBERED)]
        )
        .v,
        None
    );
}

#[test]
fn orient_is_deterministic_and_shares_each_reading_once_per_think() {
    let p = compile_toy("");
    let h = toy();
    let (a1, v1) = orient(&p, &h);
    let (a2, v2) = orient(&p, &h);
    assert_eq!(
        v1, v2,
        "the same inputs give the same readings, bit for bit"
    );
    assert_eq!(a1.instances, a2.instances);
    // Computed once per think: reading the vectors again costs no evaluation.
    let plan = p.situations.as_ref().unwrap();
    let n = a1.evaluated.get();
    let lh = LHost {
        inner: &h,
        assessment: Some(&a1),
        records: Vec::new(),
    };
    let kinds: Vec<usize> = (0..plan.kinds.len()).collect();
    let (again, _) = plan.vectors(&lh, &a1, None, &kinds);
    assert_eq!((again, a1.evaluated.get()), (v1, n));
    // A loop's situation: only its own instance (a front loop's), the whole's every instance.
    let front = plan.kind_index("front").unwrap();
    let mine = plan.situation_for(&Val::Ent(BOUNDARY, 7)).unwrap();
    assert_eq!(situ::situation_of(&mine).map(|x| x.0), Some(front));
    let (only, _) = plan.vectors(&lh, &a1, Some(&mine), &[front]);
    assert_eq!(
        only.iter().map(|v| v.anchor.clone()).collect::<Vec<_>>(),
        vec![Val::Ent(BOUNDARY, 7)]
    );
}

#[test]
fn the_assess_budget_brakes_and_the_vector_marks_the_breach() {
    let src = vec![Source {
        path: "binding.tacl".into(),
        text: BINDING.replace(
            "  ratio       cap 8;",
            "  ratio       cap 8;\n  assess      budget 3;",
        ),
        first_line: 1,
    }];
    let p = Program::compile(&src, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let plan = p.situations.as_ref().unwrap();
    assert_eq!(plan.budget, 3);
    let h = toy();
    let (inst, _) = plan.delimit(&h, &plan.with_ancestors(&["front".to_string()]));
    let a = Assessment::new(inst);
    let lh = LHost {
        inner: &h,
        assessment: Some(&a),
        records: Vec::new(),
    };
    let (vs, _) = plan.vectors(&lh, &a, None, &[plan.kind_index("front").unwrap()]);
    assert!(vs.iter().all(|v| v.breach), "the budget ran out: {vs:?}");
    assert!(
        vs[0].items.iter().any(|(_, r)| r.v.is_some())
            && vs[0].items.iter().any(|(_, r)| r.v.is_none()),
        "the first metrics computed, the rest none"
    );
}

/// For a host that evaluates a phase's forms on several threads: a frozen assessment answers from the readings it
/// holds, computes none and spends no budget; a read that would compute is noted (`missed`), so the host evaluates the
/// phase again in order. Unfrozen it reads as usual. The assessment may be shared by threads.
#[test]
fn a_frozen_assessment_computes_nothing_and_notes_the_miss() {
    fn shared<T: Sync>() {}
    shared::<Assessment>();
    shared::<crate::compile::ThinkCache>();
    shared::<crate::compile::DrawState>();
    let p = compile_toy("");
    let plan = p.situations.as_ref().unwrap();
    let h = toy();
    let kinds: Vec<usize> = (0..plan.kinds.len()).collect();
    let (inst, _) = plan.delimit(&h, &kinds.iter().copied().collect());
    let a = Assessment::new(inst);
    let lh = LHost {
        inner: &h,
        assessment: Some(&a),
        records: Vec::new(),
    };
    a.freeze(true);
    let (cold, _) = plan.vectors(&lh, &a, None, &kinds);
    assert!(a.missed(), "the reads wanted readings not yet computed");
    assert_eq!(a.evaluated.get(), 0, "frozen: nothing computed");
    assert!(cold
        .iter()
        .all(|v| v.items.iter().all(|(_, r)| r.v.is_none())));
    a.freeze(false);
    let (warm, _) = plan.vectors(&lh, &a, None, &kinds);
    let n = a.evaluated.get();
    assert!(n > 0);
    // frozen again: every reading is held now, so nothing is missed and the vectors are the same
    a.freeze(true);
    assert!(!a.missed(), "freezing clears the note");
    let (again, _) = plan.vectors(&lh, &a, None, &kinds);
    a.freeze(false);
    assert!(!a.missed());
    assert_eq!((again, a.evaluated.get()), (warm, n));
}

/// A vector of front 3 with its force ratio `r` (thousandths).
fn ratio_vector(r: i64) -> Vector {
    let e = situ::VecEntry {
        metric: "force_ratio".into(),
        args: vec![THEM, tier(situ::REMEMBERED)],
        label: "force_ratio(opponent, remembered)".into(),
    };
    Vector {
        kind: 0,
        anchor: Val::Ent(BOUNDARY, 3),
        items: vec![(e, Reading::seen(r))],
        breach: false,
    }
}

#[test]
fn the_record_keeps_every_n_thinks_within_its_window_and_reads_was_and_trend() {
    let s = situ::situation_val(0, Val::Ent(BOUNDARY, 3));
    let args = [THEM, tier(situ::REMEMBERED)];
    // Every 2nd think, at most 3 entries, a window of 400 ticks.
    let mut r = Record::new(vec![0], 2, Some(400), 3);
    let mut kept = Vec::new();
    for (i, tick) in (0..8).map(|i| (i, i * 100)) {
        if r.is_due() {
            r.push(tick, vec![ratio_vector(2000 - i * 100)]);
            kept.push(tick);
        }
        r.advance();
    }
    assert_eq!(kept, vec![0, 200, 400, 600], "every 2nd think");
    assert_eq!(
        r.entries.iter().map(|e| e.tick).collect::<Vec<_>>(),
        vec![200, 400, 600],
        "the maximum drops the oldest"
    );
    // `was`: the newest entry at least `ago` back, aged by the time since.
    let w = r.was(&s, "force_ratio", &args, 300, 700).unwrap();
    assert_eq!(
        (w.v, w.age),
        (Some(1600), 300),
        "the entry of tick 400, 300 ticks old"
    );
    assert_eq!(
        r.was(&s, "force_ratio", &args, 900, 700),
        None,
        "nothing kept that far back"
    );
    // `trend`: the slope of the oldest and newest values within the window, per second (thousandths): -400 over 400 ticks
    // of 50 ms is -20 a second.
    assert_eq!(
        situ::trend(&[&r], &s, "force_ratio", &args, 1000, 700, 50),
        Some(-20)
    );
    assert_eq!(
        situ::trend(&[&r], &s, "force_ratio", &args, 50, 700, 50),
        None,
        "one value in the window: no trend"
    );
    // The window: an entry older than `keep` goes at the next push.
    r.push(1100, vec![ratio_vector(1000)]);
    assert_eq!(
        r.entries.iter().map(|e| e.tick).collect::<Vec<_>>(),
        vec![1100],
        "200, 400 and 600 lie beyond 400 ticks"
    );
}

#[test]
fn a_form_reads_metrics_and_their_parts_and_none_compares_false() {
    let text = "goal G1 \"push where the force ratio holds\"
  scope    any
  each     F in fronts_of(self)
  where    S = situation(F)
  when     force_ratio(S, opponent, remembered) >= toy.bar and tier(force_ratio(S, opponent, remembered)) = remembered
  score    confidence(force_ratio(S, opponent, remembered)) + control_share(S, self)
  wants    none
  priority P2
";
    let p = compile_toy(text);
    let g = p
        .goals
        .get("G1")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    let h = toy();
    // Front 3 at 1.5 holds; front 7 capped at the cap holds too (its own share: region 2's worth 3 of 7).
    let keys = |h: &dyn Host| {
        g.instances(h)
            .unwrap()
            .iter()
            .map(|i| (i.key.clone(), i.score))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(&h),
        vec![
            (Val::Ent(BOUNDARY, 3), 1000 + 333),
            (Val::Ent(BOUNDARY, 7), 1000 + 428)
        ]
    );
    // No force on either side at front 7: the ratio is none, and `none >= bar` is false (no fault, no instance).
    let mut quiet = h.clone();
    quiet.own.insert(7, 0);
    assert_eq!(keys(&quiet), vec![(Val::Ent(BOUNDARY, 3), 1000 + 333)]);
}

/// A record term (`was`) with no older reading is `none`, a formula with it is `none`, and a comparison with it is
/// false: the instances come from the other clause, with no fault.
#[test]
fn a_record_term_with_no_older_reading_and_arithmetic_over_it_compare_false() {
    let text = "goal G2 \"a slide test on fronts with no record yet\"
  scope    any
  each     F in fronts_of(self)
  where    S = situation(F)
  when     force_ratio(S, opponent, remembered) >= toy.bar
           or was(force_ratio(S, opponent, remembered), ago: toy.slow_s) > 0
              and force_ratio(S, opponent, remembered) * force_ratio(S, opponent, remembered)
                  <= was(force_ratio(S, opponent, remembered), ago: toy.slow_s) * toy.bar
  score    control_share(S, self)
  wants    none
  priority P2
";
    let p = compile_toy(text);
    let g = p
        .goals
        .get("G2")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    let h = toy();
    let keys = g
        .instances(&h)
        .expect("no fault")
        .iter()
        .map(|i| i.key.clone())
        .collect::<Vec<_>>();
    assert_eq!(keys, vec![Val::Ent(BOUNDARY, 3), Val::Ent(BOUNDARY, 7)]);
    // Only the slide clause, no record: false for every front, still no fault.
    let slide = text.replace(
        "force_ratio(S, opponent, remembered) >= toy.bar\n           or ",
        "",
    );
    let p = compile_toy(&slide);
    let g = p
        .goals
        .get("G2")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    assert_eq!(g.instances(&h).expect("no fault").len(), 0);
}

/// A front's tactic with Assess's structured outcomes.
const LOOPS: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.long_s
  goals
    hold_on: any
  weights  {}
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    tactic hold_front for fronts_of(self)

tactic hold_front(F: boundary) \"hold a front while its force ratio holds; otherwise propose\"
  scope    any
  cycle    toy.slow_s
  serves   hold_on
  observe
    record front every think keep toy.keep_s max toy.n
    report thin_cover(front: boundary) from on rise(own_v(F) > foe_v(F, seen)) sampled toy.slow_s up
  orient   {}
  decide   {}
  act      {}
  assess
    continue while not lost(self) margin force_ratio(situation(F), opponent, remembered) against toy.bar trend toy.trend_s
             inform thin_cover(F) if coverage(situation(F), toy.fresh_s) < toy.cover_min
    abort    when lost(self) frees units(F)
    change   when force_ratio(situation(F), opponent, remembered) < toy.bar
             propose {
               deficit force_ratio(situation(F), opponent, remembered) >= toy.bar;
               option ask: escalate to parent ask assets toy.bar * force(situation(F), opponent, remembered) of piece authority parent;
               option back: hold(self) cost own_v(F) effect toy.bar authority own;
               option bring: hold(self) cost own_v(F) effect toy.bring authority own;
             }
";

#[test]
fn assess_gives_a_margin_with_its_trend_a_proposal_in_order_and_reports() {
    let binding = BINDING.replace(
        "  ratio       cap 8;",
        "  ratio       cap 8;\n  kind        piece: asset;",
    );
    let s = vec![
        Source {
            path: "binding.tacl".into(),
            text: binding,
            first_line: 1,
        },
        Source {
            path: "loops.tacl".into(),
            text: LOOPS.into(),
            first_line: 1,
        },
    ];
    let p = Program::compile(&s, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let t = p.tree.as_ref().unwrap();
    let l = t.get("hold_front").unwrap();
    let rec = l.record.as_ref().expect("its record");
    assert_eq!(
        (rec.kinds.clone(), rec.every, rec.keep, rec.max),
        (vec!["front".to_string()], 1, Some(400), Some(3)),
        "keep 20 s = 400 ticks, max 3"
    );
    let o = l.outcomes.as_ref().expect("its outcomes");
    let args = [Val::Ent(BOUNDARY, 3)];
    let plan = p.situations.as_ref().unwrap();
    let s3 = plan.situation_for(&args[0]).unwrap();
    // A record of front 3's ratio falling 2.0 -> 1.8 over 400 ticks (20 s).
    let mut r = Record::new(vec![0], 1, Some(10_000), 8);
    for (tick, v) in [(600, 2000), (1000, 1800)] {
        let mut x = ratio_vector(v);
        x.kind = situ::situation_of(&s3).unwrap().0;
        r.push(tick, vec![x]);
    }
    // Continue: front 3's ratio of 1.67 lies above the bar of 1.5 and falls by 0.01 a second in the record; its
    // coverage (1.0) is above its bar: no report.
    let mut h = toy();
    h.own.insert(3, 1000);
    let ev = |h: &Toy| {
        let a = Assessment::new(Vec::new());
        let lh = LHost {
            inner: h,
            assessment: Some(&a),
            records: vec![&r],
        };
        outcome::evaluate(o, Some(true), &lh, &args, &[], h.now, 50)
    };
    let c = ev(&h);
    assert_eq!(c.kind, Kind::Continue, "{c:?}");
    let m = c.margin.as_ref().unwrap();
    assert_eq!(
        (m.reading.v, m.bar, m.margin, m.trend),
        (Some(1666), 1500, Some(151), Some(-10)),
        "{m:?}"
    );
    assert_eq!(
        m.cross_s,
        Some(16),
        "(1.666 - 1.5) at -0.010 a second: 16 s to the bar"
    );
    assert!(c.informs.is_empty());
    // Change: the ratio is below the bar (own 600 against 600: 1.0), so there is a proposal with its deficit and the
    // candidates in the fixed order: own authority first by the larger expected effect (bring 3.0, back 1.5), then the
    // escalation to the parent with its ask (1.5 x 600 = 900 of piece).
    h.own.insert(3, 600);
    let ch = ev(&h);
    assert_eq!(ch.kind, Kind::Change, "{ch:?}");
    let pr = ch.proposal.as_ref().unwrap();
    assert_eq!(
        (pr.metric.as_str(), pr.reading.v, pr.needed, pr.at_least),
        (
            "force_ratio(situation(F), opponent, remembered)",
            Some(1000),
            1500,
            true
        )
    );
    assert_eq!(
        pr.candidates
            .iter()
            .map(|c| (c.name.as_str(), c.own, c.effect))
            .collect::<Vec<_>>(),
        vec![
            ("bring", true, Some(3000)),
            ("back", true, Some(1500)),
            ("ask", false, None)
        ]
    );
    assert_eq!(pr.candidates[0].cost, Some(600 * MILLI));
    let esc = pr.candidates[2].escalate.as_ref().unwrap();
    assert_eq!(
        (esc.to.as_str(), esc.asks.clone()),
        ("parent", vec!["assets 900 of piece".to_string()])
    );
    // Abort: its reason first, with what it frees.
    h.lost = true;
    let ab = ev(&h);
    assert_eq!(
        (ab.kind, ab.frees.clone()),
        (Kind::Abort, vec!["units(F)".to_string()])
    );
    // A report up with the continue: front 7's coverage is 0, below the bar.
    let mut h7 = toy();
    h7.own.insert(7, 900);
    h7.foe.insert(7, 100);
    let a = Assessment::new(Vec::new());
    let lh = LHost {
        inner: &h7,
        assessment: Some(&a),
        records: Vec::new(),
    };
    let c7 = outcome::evaluate(
        o,
        Some(true),
        &lh,
        &[Val::Ent(BOUNDARY, 7)],
        &[],
        h7.now,
        50,
    );
    assert_eq!(
        (
            c7.kind,
            c7.informs
                .iter()
                .map(|i| (i.name.clone(), i.args.clone()))
                .collect::<Vec<_>>()
        ),
        (
            Kind::Continue,
            vec![("thin_cover".to_string(), vec![Val::Ent(BOUNDARY, 7)])]
        )
    );
    assert_eq!(
        c7.margin.as_ref().unwrap().trend,
        None,
        "no record: no trend"
    );
}

#[test]
fn the_candidates_order_is_own_authority_then_effect_then_name() {
    let c = |name: &str, own: bool, effect: Option<i64>| outcome::Candidate {
        name: name.into(),
        what: String::new(),
        own,
        cost: None,
        effect,
        escalate: None,
    };
    let mut v = vec![
        c("zeta", false, Some(9)),
        c("beta", true, None),
        c("alpha", true, Some(2)),
        c("gamma", true, Some(2)),
        c("delta", true, Some(5)),
    ];
    outcome::order(&mut v, true);
    assert_eq!(
        v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["delta", "alpha", "gamma", "beta", "zeta"]
    );
    // A deficit `<=`: the smaller expected effect first.
    outcome::order(&mut v, false);
    assert_eq!(
        v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["alpha", "gamma", "delta", "beta", "zeta"]
    );
}
