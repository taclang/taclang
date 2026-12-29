//! The runtime of response tables: band sets with hysteresis, hold and `unknown`, row matching with fit and specificity,
//! ranking by the default tuple and by a policy with a veto, inertia and a throttle, a shared table filtered for the
//! binding, `propose from`, `takes` and `choose ... from`, the reads, the row record. A toy binding with its own
//! numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::compile::{Effect, Host, HostTable, Val, ENUM_KIND, MILLI};
use super::outcome::{self, Kind};
use super::respond::{self, BandState, Cand, Curve, Input, OHost, Policy, States, EDGE};
use super::situ::{self, Assessment, LHost};
use super::tests_util::{not_asked, numbers, steps_50, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        credits: value;
  claim       slot;
  kind        piece: asset;
  enum        posture { calm, tense };
  query       fronts_of(player): set(boundary), own_v(boundary): credits, foe_v(boundary, tier): credits,
              army(player): credits, foe_army(player): credits, posture_at(situation): posture,
              reserve_of(situation): group, lost(player): bool;
  param       toy.*;
  param       toy.*.*;
  param       toy.*_s: number s;
  subset      actions hold, garrison, choose;
  movement    fall_back by command;
  subset      reads situation, root, places, parent, children, was, tier, capped, confidence, band, matched, fit, rank;
  subset      clauses scope, priority, cycle, observe, orient, decide, act, assess, continue, abort, change, record,
              propose, escalate, inform, report, spawn, each, score, wants, when, where, do, claims, goals, weights,
              serves, bands, responses, policy, takes;
  situation   whole { sides self, opponent; anchor player; window back toy.long_s ahead toy.long_s; }
  situation   front in whole { sides self, opponent; anchor boundary; found by fronts_of(self); siblings partition;
                               window back toy.slow_s ahead toy.slow_s; }
  metric      force(front, self) by native own_v;
  metric      force(front, opponent, tier) by native foe_v;
  metric      force(whole, self) by native army;
  metric      force(whole, opponent, seen) by native foe_army;
  metric      force_ratio by reference;
  bands       force_band of force_ratio(s, opponent, remembered) : ratio {
                cuts       low | toy.r_low | even | toy.r_high | high;
                hysteresis toy.r_hyst;
                need       at least remembered;
              }
  bands       held_band of force_ratio(s, opponent, remembered) : ratio {
                cuts       low | toy.r_low | even | toy.r_high | high;
                hysteresis toy.r_hyst;
                hold       toy.hold_s;
                need       at least remembered;
              }
  bands       strict_band of force_ratio(s, opponent, remembered) : ratio {
                cuts       low | toy.r_low | high;
                hysteresis toy.r_hyst;
                need       at least seen;
              }
  bands       mood of posture_at(s) : exact;
  responses   answers for front \"standard answers at a front\" {
                key force: force_band;
                key mood: mood;
                row back \"losing: fall back\"
                  when      force is low
                  respond   fall_back(reserve_of(s))
                  cost      force(s, self)
                  effect    force_ratio(s, opponent, remembered) becomes force_ratio(s, opponent, remembered) * toy.refuge
                            within toy.back_s
                  authority own;
                row ask \"losing: ask the parent\"
                  when      force is low
                  respond   escalate to parent ask assets toy.ask_n * force(s, opponent, remembered) of piece
                  authority parent;
                row hold_on \"even: hold\"
                  when      force is even
                  respond   hold(reserve_of(s))
                  effect    force_ratio(s, opponent, remembered) becomes toy.hold_ratio
                  authority own;
                row tense_hold \"even and tense: garrison\"
                  when      force is even, mood is tense
                  respond   garrison(reserve_of(s))
                  effect    force_ratio(s, opponent, remembered) becomes toy.hold_ratio
                  authority own;
                row look \"no reading: hold and look\"
                  when      force is unknown
                  respond   hold(reserve_of(s))
                  authority own;
                otherwise   hold(reserve_of(s));
                rank by     toy.which;
              }
  policy      many \"many small tasks at once\" {
                consider fit:   fit   by toy.fit_curve;
                consider small: units by toy.small_curve;
                inertia         toy.inertia;
                at most         toy.parallel at once;
              }
}
";

fn params(which: f64) -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.slow_s", 5.0),
        ("toy.long_s", 60.0),
        ("toy.r_low", 0.8),
        ("toy.r_high", 1.5),
        ("toy.r_hyst", 1.1),
        ("toy.hold_s", 2.0),
        ("toy.refuge", 1.5),
        ("toy.back_s", 20.0),
        ("toy.ask_n", 2.0),
        ("toy.hold_ratio", 1.5),
        ("toy.fit_curve.x0", 0.0),
        ("toy.fit_curve.y0", 0.0),
        ("toy.fit_curve.x1", 1.0),
        ("toy.fit_curve.y1", 1.0),
        ("toy.small_curve.x0", 0.0),
        ("toy.small_curve.y0", 1.0),
        ("toy.small_curve.x1", 10.0),
        ("toy.small_curve.y1", 0.1),
        ("toy.inertia", 1.2),
        ("toy.parallel", 2.0),
        ("toy.which", which),
        ("toy.bar", 1.5),
        ("toy.bring", 3.0),
        ("toy.one", 1.0),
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
        ("posture_at", 5),
        ("reserve_of", 6),
        ("lost", 7),
    ],
    fields: &[],
    facts: &[],
    actions: &[("hold", 0), ("garrison", 1), ("fall_back", 2)],
    kinds: &["region", "player", "boundary", "group"],
    events: &[],
    precision: steps_50,
    literal: steps_50,
};

const BOUNDARY: u16 = 2;
const GROUP: u16 = 3;

/// The toy's world: fronts by key, the own and the opponent's force at each (the opponent's `None`: out of sight), the
/// tense fronts.
#[derive(Clone)]
struct Toy {
    fronts: Vec<i64>,
    own: BTreeMap<i64, i64>,
    foe: BTreeMap<i64, Option<i64>>,
    tense: BTreeSet<i64>,
    now: i64,
}

fn toy(own: &[(i64, i64)]) -> Toy {
    Toy {
        fronts: own.iter().map(|x| x.0).collect(),
        own: own.iter().copied().collect(),
        foe: own.iter().map(|x| (x.0, Some(1000))).collect(),
        tense: BTreeSet::new(),
        now: 1000,
    }
}

fn anchor(v: &Val) -> Result<i64, String> {
    match v {
        Val::Ent(BOUNDARY, k) => Ok(*k),
        x => match situ::situation_of(x) {
            Some((_, Val::Ent(BOUNDARY, k))) => Ok(*k),
            _ => Err(format!("a front expected, found {x:?}")),
        },
    }
}

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => Val::Set(Arc::new(
                self.fronts.iter().map(|&k| Val::Ent(BOUNDARY, k)).collect(),
            )),
            1 => Val::Num(self.own.get(&anchor(&args[0])?).copied().unwrap_or(0) * MILLI),
            2 => self
                .foe
                .get(&anchor(&args[0])?)
                .copied()
                .flatten()
                .map_or(Val::None, |v| Val::Num(v * MILLI)),
            3 | 4 => Val::Num(5000 * MILLI),
            // posture: calm 0, tense 1 (the enum's values as declared).
            5 => Val::Ent(
                ENUM_KIND,
                i64::from(self.tense.contains(&anchor(&args[0])?)),
            ),
            6 => Val::Ent(GROUP, anchor(&args[0])?),
            7 => Val::Bool(false),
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

fn compile_with(binding: &str, text: &str, which: f64) -> Program {
    let s = two(binding, text);
    Program::compile(&s, &params(which), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn the_binding(text: &str) -> binding::Binding {
    let s = [Source {
        path: "b".into(),
        text: text.into(),
        first_line: 1,
    }];
    binding::Binding::from_forms(parse_all(&s).iter().filter_map(|p| p.form.as_ref().ok()))
}

/// Front `k`'s situation (the kinds in name order: front 0, whole 1).
fn front(k: i64) -> Val {
    situ::situation_val(0, Val::Ent(BOUNDARY, k))
}

/// A band set's hysteresis (a factor for a ratio), the jump of several bands at once, the depth near a cut.
#[test]
fn bands_keep_their_band_by_hysteresis_and_jump_at_once() {
    let b = the_binding(BINDING);
    let bf = compile::band_func(&b, &TABLE, &params(0.0), "force_band").unwrap();
    let mut h = toy(&[(3, 1000)]);
    let mut st = BandState::default();
    let names = |k: &respond::KeyEval| {
        k.band
            .map(|i| bf.names[i].clone())
            .unwrap_or("unknown".into())
    };
    let mut seq = Vec::new();
    for own in [1000, 750, 700, 850, 900, 1600, 1700, 500] {
        h.own.insert(3, own);
        h.now += 1;
        let k = bf.step(&h, &front(3), &mut st, h.now, EDGE).unwrap();
        seq.push(names(&k));
    }
    // 0.75 stays even (it must fall below 0.8 / 1.1), 0.70 falls; 0.85 stays low (up at 0.8 x 1.1), 0.90 rises; 1.6 stays
    // even (up at 1.5 x 1.1), 1.7 is high; 0.5 jumps from high to low at once.
    assert_eq!(
        seq,
        ["even", "even", "low", "low", "even", "even", "high", "low"]
    );
    // The depth: one hysteresis inside, 1; held below its cut by the hysteresis, between 0 and the edge.
    h.own.insert(3, 1000);
    let mut st = BandState::default();
    assert_eq!(
        bf.step(&h, &front(3), &mut st, 0, EDGE).unwrap().depth,
        MILLI
    );
    h.own.insert(3, 750);
    let d = bf.step(&h, &front(3), &mut st, 1, EDGE).unwrap().depth;
    assert!(
        (100..EDGE).contains(&d),
        "0.75 held in `even` below its cut 0.8: {d}"
    );
    h.own.insert(3, 820);
    let d = bf.step(&h, &front(3), &mut st, 2, EDGE).unwrap().depth;
    assert!((EDGE..MILLI).contains(&d), "0.82 just above its cut: {d}");
    // The band as a value: `band(B, s)` compares with a band's name.
    assert_eq!(
        bf.value_of(Some(0)),
        Val::Ent(
            respond::BAND_KIND,
            b.band_names().iter().position(|n| n == "low").unwrap() as i64
        )
    );
}

/// `hold d` delays a change until the new band has held for d; a reading that returns resets the pending band.
#[test]
fn a_hold_delays_the_change() {
    let b = the_binding(BINDING);
    let bf = compile::band_func(&b, &TABLE, &params(0.0), "held_band").unwrap();
    assert_eq!(bf.hold, Some(40), "2 s in ticks of 50 ms");
    let mut h = toy(&[(3, 1000)]);
    let mut st = BandState::default();
    let mut at = |own: i64, now: i64, st: &mut BandState| {
        h.own.insert(3, own);
        bf.step(&h, &front(3), st, now, EDGE)
            .unwrap()
            .band
            .map(|i| bf.names[i].clone())
    };
    assert_eq!(at(1000, 0, &mut st).as_deref(), Some("even"));
    assert_eq!(
        at(700, 10, &mut st).as_deref(),
        Some("even"),
        "pending `low` from tick 10"
    );
    assert_eq!(st.pending, Some((0, 10)));
    assert_eq!(at(700, 49, &mut st).as_deref(), Some("even"));
    assert_eq!(
        at(700, 50, &mut st).as_deref(),
        Some("low"),
        "held for 40 ticks"
    );
    // A flicker back resets the pending band.
    assert_eq!(at(1000, 60, &mut st).as_deref(), Some("low"));
    assert_eq!(at(700, 70, &mut st).as_deref(), Some("low"));
    assert_eq!(st.pending, None);
    assert_eq!(at(1000, 80, &mut st).as_deref(), Some("low"));
    assert_eq!(at(1000, 119, &mut st).as_deref(), Some("low"));
    assert_eq!(at(1000, 120, &mut st).as_deref(), Some("even"));
}

/// Below the reading requirement, or with no reading, the key is `unknown` for the think and the held band is kept;
/// when a good reading returns, hysteresis resumes from the held band.
#[test]
fn unknown_below_the_requirement_keeps_the_held_band() {
    let b = the_binding(BINDING);
    let bf = compile::band_func(&b, &TABLE, &params(0.0), "force_band").unwrap();
    let mut h = toy(&[(3, 1000)]);
    let mut st = BandState::default();
    assert_eq!(
        bf.step(&h, &front(3), &mut st, 0, EDGE).unwrap().band,
        Some(1)
    );
    // The opponent out of sight: no reading.
    h.foe.insert(3, None);
    let k = bf.step(&h, &front(3), &mut st, 1, EDGE).unwrap();
    assert_eq!(
        (k.band, k.held, st.held),
        (None, Some(1), Some(1)),
        "unknown, `even` kept underneath"
    );
    // Back in sight at 0.76: plain cuts would say `low`; from the held `even` it stays `even`.
    h.foe.insert(3, Some(1000));
    h.own.insert(3, 760);
    assert_eq!(
        bf.step(&h, &front(3), &mut st, 2, EDGE).unwrap().band,
        Some(1)
    );
    // A band set that needs `seen`, over a remembered read: always unknown, nothing held.
    let strict = compile::band_func(&b, &TABLE, &params(0.0), "strict_band").unwrap();
    let mut st = BandState::default();
    let k = strict.step(&h, &front(3), &mut st, 0, EDGE).unwrap();
    assert_eq!((k.band, st.held), (None, None));
    assert_eq!(
        strict.value_of(k.band),
        Val::Ent(
            respond::BAND_KIND,
            b.band_names().iter().position(|n| n == "unknown").unwrap() as i64
        )
    );
}

/// The rows that match, with their fit, specificity, cost, gain; the default tuple's order; `unknown` rows; an exact
/// key; the `otherwise` only where no row matches.
#[test]
fn rows_match_and_rank_by_the_default_tuple() {
    let p = compile_with(BINDING, "", 0.0);
    let t = p
        .tables
        .get("answers")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    let states = States::default();
    let mut toy_h = toy(&[(3, 700)]);
    let rows = |h: &Toy| {
        let oh = OHost {
            inner: h,
            states: &states,
        };
        t.evaluate(&oh, &front(3)).unwrap().cands
    };
    // Losing (0.7): the fall back and the ask; the own row with a gain first.
    let c = rows(&toy_h);
    assert_eq!(
        c.iter()
            .map(|c| (c.row.as_str(), c.own))
            .collect::<Vec<_>>(),
        [("back", true), ("ask", false)]
    );
    let back = &c[0];
    assert_eq!(
        (back.fit, back.specificity, back.cost, back.cost_norm),
        (MILLI, 1, Some(700 * MILLI), Some(411)),
        "700 of 700 + 1000 at stake"
    );
    assert_eq!(
        (
            back.effects[0].metric.as_str(),
            back.effects[0].expected,
            back.effects[0].current,
            back.effects[0].within
        ),
        ("force_ratio", 1050, Some(700), Some(400))
    );
    assert!(back.gain > 0 && back.gain_per_cost > 0, "{back:?}");
    assert_eq!(
        c[1].escalate,
        Some((
            "parent".to_string(),
            vec!["assets 2000 of piece".to_string()]
        ))
    );
    assert!(
        matches!(&back.effect, Some(Effect::Call { name, args, .. }) if name == "fall_back" && args[0].1 == Val::Ent(GROUP, 3))
    );
    // Even and tense: the more specific row first (the gains and costs tie).
    toy_h.own.insert(3, 1000);
    toy_h.tense.insert(3);
    assert_eq!(
        rows(&toy_h)
            .iter()
            .map(|c| (c.row.as_str(), c.specificity))
            .collect::<Vec<_>>(),
        [("tense_hold", 2), ("hold_on", 1)]
    );
    toy_h.tense.clear();
    assert_eq!(
        rows(&toy_h)
            .iter()
            .map(|c| c.row.as_str())
            .collect::<Vec<_>>(),
        ["hold_on"]
    );
    // High: no row matches: the `otherwise`.
    toy_h.own.insert(3, 2000);
    assert_eq!(
        rows(&toy_h)
            .iter()
            .map(|c| c.row.as_str())
            .collect::<Vec<_>>(),
        ["otherwise"]
    );
    // Out of sight: the `unknown` row.
    toy_h.foe.insert(3, None);
    assert_eq!(
        rows(&toy_h)
            .iter()
            .map(|c| c.row.as_str())
            .collect::<Vec<_>>(),
        ["look"]
    );
    // Deterministic: the same inputs, the same candidates.
    let h2 = toy(&[(3, 700)]);
    let (s1, s2) = (States::default(), States::default());
    let a = t
        .evaluate(
            &OHost {
                inner: &h2,
                states: &s1,
            },
            &front(3),
        )
        .unwrap();
    let b = t
        .evaluate(
            &OHost {
                inner: &h2,
                states: &s2,
            },
            &front(3),
        )
        .unwrap();
    assert_eq!(a, b);
}

fn cand(row: &str, order: usize, fit: i64, gpc: i64, spec: i64, own: bool, units: i64) -> Cand {
    Cand {
        table: "t".into(),
        row: row.into(),
        order,
        instance: Val::None,
        fit,
        specificity: spec,
        own,
        cost: None,
        cost_norm: None,
        effects: Vec::new(),
        gain: gpc,
        gain_per_cost: gpc,
        score: None,
        what: String::new(),
        escalate: None,
        units,
        orders: 1,
        effect: None,
        goal: None,
    }
}

/// The default tuple (fit in steps of 1/10, gain per cost, specificity, authority, order, name); a policy's score
/// (considerations through curves, a zero vetoes, the running row's inertia), its ties by the tuple's tail.
#[test]
fn ranking_by_the_default_tuple_and_by_a_policy() {
    let names = |v: &[Cand]| v.iter().map(|c| c.row.clone()).collect::<Vec<_>>();
    // Fit 0.95 and 0.91 are one step: the gain per cost decides; then specificity; then authority; then order.
    let mut v = vec![
        cand("a", 0, 910, 900, 1, true, 0),
        cand("b", 1, 950, 500, 1, true, 0),
        cand("c", 2, 990, 900, 2, true, 0),
        cand("d", 3, 990, 900, 2, false, 0),
        cand("e", 4, 800, 9999, 3, true, 0),
    ];
    respond::rank(&mut v, None, None);
    assert_eq!(names(&v), ["c", "d", "a", "b", "e"]);
    // A policy: fit x a falling curve over the units; units 10 scores 0.1 of units 0; a fit of 0 vetoes.
    let p = Policy {
        name: "many".into(),
        considers: vec![
            ("fit".into(), Input::Fit, Curve(vec![(0, 0), (1000, 1000)])),
            (
                "small".into(),
                Input::Units,
                Curve(vec![(0, 1000), (10_000, 100)]),
            ),
        ],
        weight: None,
        inertia: Some(1200),
        edge: EDGE,
        at_most: Some(2),
    };
    let mut v = vec![
        cand("big", 0, 1000, 0, 1, true, 10),
        cand("small", 1, 900, 0, 1, true, 1),
        cand("none", 2, 0, 0, 3, true, 0),
    ];
    respond::rank(&mut v, Some(&p), None);
    assert_eq!(names(&v), ["small", "big"], "`none` vetoed by its fit of 0");
    assert_eq!(
        v.iter().map(|c| c.score).collect::<Vec<_>>(),
        [Some(819), Some(100)]
    );
    // Inertia: the running row's score x 1.2.
    let mut v = vec![
        cand("x", 0, 1000, 0, 1, true, 1),
        cand("y", 1, 850, 0, 1, true, 0),
    ];
    respond::rank(&mut v, Some(&p), None);
    assert_eq!(names(&v), ["x", "y"]);
    respond::rank(&mut v, Some(&p), Some("y"));
    assert_eq!(names(&v), ["y", "x"], "0.85 x 1.2 = 1.02 over 0.91");
    // Equal scores: own authority, then the declaration order.
    let mut v = vec![
        cand("q", 1, 1000, 0, 1, true, 0),
        cand("p", 0, 1000, 0, 1, false, 0),
        cand("r", 0, 1000, 0, 1, true, 0),
    ];
    respond::rank(&mut v, Some(&p), None);
    assert_eq!(names(&v), ["r", "q", "p"]);
    // A curve read piecewise linearly, clamped beyond its ends.
    let c = Curve(vec![(0, 0), (1000, 1000), (2000, 500)]);
    assert_eq!(
        (c.at(-5), c.at(500), c.at(1500), c.at(9000)),
        (0, 500, 750, 500)
    );
}

/// The goal that takes the table's fall back for each front.
const TAKER: &str = "goal answer_fronts \"answer each front from the table\"
  scope    any
  each     F in fronts_of(self)
  score    0
  wants    none
  takes    answers rows back
  claims   slot
  priority P2
";

/// `takes` adopts within the throttle across the goal's instances (`rank by` a parameter naming the policy: 1 `many`,
/// at most 2 at once; 0 the default tuple, no throttle); an adopted action joins the instance's effects; the row
/// record measures the expected effect after its time and keeps the forecast error.
#[test]
fn takes_adopts_within_the_throttle_and_the_row_record_measures() {
    let h = toy(&[(1, 700), (2, 700), (3, 700)]);
    let adopted = |which: f64| {
        let p = compile_with(BINDING, TAKER, which);
        let g = p
            .goals
            .get("answer_fronts")
            .unwrap_or_else(|| panic!("{:?}", p.not_executable));
        let states = States::default();
        let insts = g
            .instances(&OHost {
                inner: &h,
                states: &states,
            })
            .unwrap();
        (
            insts
                .iter()
                .map(|i| {
                    (
                        i.key.clone(),
                        i.adopted.iter().map(|c| c.row.clone()).collect::<Vec<_>>(),
                        i.effects.len(),
                    )
                })
                .collect::<Vec<_>>(),
            states,
        )
    };
    let (v, _) = adopted(1.0);
    assert_eq!(
        v,
        vec![
            (Val::Ent(BOUNDARY, 1), vec!["back".to_string()], 1),
            (Val::Ent(BOUNDARY, 2), vec!["back".to_string()], 1),
            (Val::Ent(BOUNDARY, 3), vec![], 0)
        ],
        "at most 2 at once, in instance order"
    );
    let (v, states) = adopted(0.0);
    assert!(
        v.iter().all(|x| x.1 == ["back"] && x.2 == 1),
        "the default tuple has no throttle: {v:?}"
    );
    // The running rows (inertia's) and the record: each adopted fall back expects 1.05 within 20 s (400 ticks).
    assert_eq!(
        states
            .running
            .borrow()
            .get(&("answers".to_string(), front(2)))
            .map(String::as_str),
        Some("back")
    );
    assert_eq!(
        states
            .log
            .borrow()
            .entries
            .iter()
            .map(|r| (r.row.as_str(), r.expected, r.due))
            .collect::<Vec<_>>(),
        [
            ("back", 1050, 1400),
            ("back", 1050, 1400),
            ("back", 1050, 1400)
        ]
    );
    // 400 ticks later the ratio at front 2 reads 1.0: measured when the table is read for it, the forecast error the
    // log-ratio of measured against expected (log2(1.0) - log2(1.05) < 0).
    let p = compile_with(BINDING, TAKER, 0.0);
    let t = &p.tables["answers"];
    let mut later = h.clone();
    later.now = 1400;
    later.own.insert(2, 1000);
    t.evaluate(
        &OHost {
            inner: &later,
            states: &states,
        },
        &front(2),
    )
    .unwrap();
    let log = states.log.borrow();
    let r = log.entries.iter().find(|r| r.instance == front(2)).unwrap();
    assert_eq!(r.measured.as_ref().and_then(|m| m.v), Some(1000));
    assert!(r.error.is_some_and(|e| (-80..=-60).contains(&e)), "{r:?}");
    assert!(
        log.entries
            .iter()
            .filter(|r| r.instance != front(2))
            .all(|r| r.measured.is_none()),
        "the others are read later"
    );
    assert!(
        log.lines()
            .iter()
            .any(|l| l.contains("row answers.back") && l.contains("forecast error")),
        "{:?}",
        log.lines()
    );
}

/// `choose P from T default first` picks the first candidate by rank (no late decider attached); a named default where
/// it is a candidate.
#[test]
fn choose_from_a_table_takes_its_default() {
    let text = |default: &str| {
        format!("goal pick \"a late decider picks a row\"\n  scope    any\n  each     F in fronts_of(self)\n  score    0\n  wants    none\n  do       choose answer from answers default {default}\n  priority P2\n")
    };
    let mut h = toy(&[(3, 700)]);
    let run = |h: &Toy, default: &str| {
        let p = compile_with(BINDING, &text(default), 0.0);
        let g = p
            .goals
            .get("pick")
            .unwrap_or_else(|| panic!("{:?}", p.not_executable));
        let states = States::default();
        g.instances(&OHost {
            inner: h,
            states: &states,
        })
        .unwrap()
        .remove(0)
        .effects
    };
    assert!(matches!(&run(&h, "first")[..], [Effect::Call { name, .. }] if name == "fall_back"));
    h.own.insert(3, 1000);
    h.tense.insert(3);
    assert!(matches!(&run(&h, "first")[..], [Effect::Call { name, .. }] if name == "garrison"));
    assert!(
        matches!(&run(&h, "hold_on")[..], [Effect::Call { name, .. }] if name == "hold"),
        "the named row, a candidate"
    );
}

/// `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)` in a form.
#[test]
fn the_reads_band_matched_fit_rank() {
    let text = "goal losing \"fronts banded low\"
  scope    any
  each     F in fronts_of(self)
  when     band(force_band, situation(F)) = low and answers.back in matched(answers, situation(F))
  score    fit(answers.back, situation(F)) + rank(answers.ask, situation(F))
  wants    none
  priority P2
";
    let p = compile_with(BINDING, text, 0.0);
    let g = p
        .goals
        .get("losing")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    let h = toy(&[(1, 700), (2, 1000)]);
    let states = States::default();
    let insts = g
        .instances(&OHost {
            inner: &h,
            states: &states,
        })
        .unwrap();
    assert_eq!(
        insts
            .iter()
            .map(|i| (i.key.clone(), i.score))
            .collect::<Vec<_>>(),
        vec![(Val::Ent(BOUNDARY, 1), MILLI + 2 * MILLI)],
        "front 1: fit 1, the ask ranked 2nd"
    );
}

/// The front's tactic with a proposal from the table.
const LOOPS: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.long_s
  goals
    keep_on: any
  weights  {}
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    tactic hold_front for fronts_of(self)

tactic hold_front(F: boundary) \"hold a front while its force ratio holds; otherwise propose from the table\"
  scope    any
  cycle    toy.slow_s
  serves   keep_on
  observe
    record front every think keep toy.keep_s max toy.n
  orient   {}
  decide   {}
  act      {}
  assess
    continue while not lost(self)
    change   when force_ratio(situation(F), opponent, remembered) < toy.bar
             propose from answers {
               deficit force_ratio(situation(F), opponent, remembered) >= toy.bar;
               option bring: hold(self) effect toy.bring authority own;
             }
";

/// `propose from T` adds the table's matching rows with an effect on the deficit's metric (an escalation always) after
/// the written options, up to `proposal max` or `max k` in all; the proposal lists them in the fixed order.
#[test]
fn propose_from_feeds_assess_proposal() {
    let run = |loops: &str| {
        let p = compile_with(BINDING, loops, 0.0);
        let l = p.tree.as_ref().unwrap().get("hold_front").unwrap();
        let o = l.outcomes.as_ref().expect("its outcomes").clone();
        let h = toy(&[(3, 700)]);
        let states = States::default();
        let oh = OHost {
            inner: &h,
            states: &states,
        };
        let a = Assessment::new(Vec::new());
        let lh = LHost {
            inner: &oh,
            assessment: Some(&a),
            records: Vec::new(),
        };
        outcome::evaluate(
            &o,
            Some(true),
            &lh,
            &[Val::Ent(BOUNDARY, 3)],
            &[],
            h.now,
            50,
        )
    };
    let r = run(LOOPS);
    assert_eq!(r.kind, Kind::Change, "{r:?}");
    let pr = r.proposal.as_ref().unwrap();
    assert_eq!(
        pr.candidates
            .iter()
            .map(|c| (c.name.as_str(), c.own, c.effect))
            .collect::<Vec<_>>(),
        [
            ("bring", true, Some(3000)),
            ("answers.back", true, Some(1050)),
            ("answers.ask", false, None)
        ]
    );
    assert_eq!(
        pr.candidates[2].escalate.as_ref().map(|e| e.asks.clone()),
        Some(vec!["assets 2000 of piece".to_string()])
    );
    assert_eq!(pr.candidates[1].what, "fall_back(reserve_of(s))");
    // `max 1`: the written option fills it.
    let r = run(&LOOPS.replace(
        "propose from answers {",
        "propose from answers max toy.one {",
    ));
    assert_eq!(
        r.proposal
            .unwrap()
            .candidates
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        ["bring"]
    );
}

/// A shared table (in a pattern) is filtered for the binding: its row outside the subset is dropped at compile time and
/// listed; the rest run.
#[test]
fn a_shared_table_is_filtered_for_the_binding() {
    let start = BINDING.find("  responses   answers").unwrap();
    let end = BINDING.find("  policy      many").unwrap();
    let table = BINDING[start..end].replacen("                otherwise", "                row pinch \"two arms\"\n                  when      force is high\n                  respond   pincer(reserve_of(s), reserve_of(s), s, window: toy.slow_s)\n                  authority own;\n                otherwise", 1);
    let binding = BINDING.replace(&BINDING[start..end], "");
    let shared = format!("pattern shared_answers {{\n{table}}}\n");
    let p = compile_with(&binding, &shared, 0.0);
    let t = p
        .tables
        .get("answers")
        .unwrap_or_else(|| panic!("{:?}", p.not_executable));
    assert_eq!(
        t.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["back", "ask", "hold_on", "tense_hold", "look"],
        "`pinch` dropped"
    );
    assert!(
        p.not_executable.is_empty(),
        "a shared pattern declares, its tables run: {:?}",
        p.not_executable
    );
    let sets = [("the toy data".to_string(), params(0.0))];
    let src = vec![
        Source {
            path: "binding.tacl".into(),
            text: binding.clone(),
            first_line: 1,
        },
        Source {
            path: "shared.tacl".into(),
            text: shared.clone(),
            first_line: 1,
        },
    ];
    let dropped = dropped_rows(
        &src,
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        },
    );
    assert_eq!(
        dropped
            .iter()
            .map(|d| format!("{}.{}", d.0, d.1))
            .collect::<Vec<_>>(),
        ["answers.pinch"]
    );
    // The rest run as the binding's own would.
    let h = toy(&[(3, 700)]);
    let states = States::default();
    assert_eq!(
        t.evaluate(
            &OHost {
                inner: &h,
                states: &states
            },
            &front(3)
        )
        .unwrap()
        .cands
        .iter()
        .map(|c| c.row.as_str())
        .collect::<Vec<_>>(),
        ["back", "ask"]
    );
}
