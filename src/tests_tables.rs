//! Response tables in the parser and the checker: band sets (check 61), response tables and rows (checks 60 and
//! 62), policies and the uses `takes`, `propose from`, `choose ... from` (check 63), the subset's filter of a shared
//! table, `complete`'s warning. Toy texts with their own parameters.

use std::collections::BTreeMap;

use super::check::Sev;
use super::compile::HostTable;
use super::tests_util::{self, milli, numbers, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        credits: value;
  claim       slot, gold;
  kind        piece: asset;
  enum        phase { opening, middle, late };
  query       fronts_of(player): set(boundary), own_v(boundary): credits, foe_v(boundary, tier): credits,
              army(player): credits, foe_army(player): credits, holders_of(situation): group,
              reserve_of(situation): group, phase_at(situation): phase, worth(region): 1, age(region): s;
  param       toy.*;
  param       toy.*.*;
  param       toy.*_s: number s;
  param       toy.*_rate: number 1 / s;
  subset      actions hold, garrison, choose;
  movement    fall_back by command, withdraw by command;
  subset      reads situation, root, places, parent, children, was, trend, tier, capped, confidence, band, matched, fit, rank;
  subset      clauses scope, priority, cycle, observe, orient, decide, act, assess, attend, plan, continue, abort, change,
              record, propose, escalate, inform, report, spawn, each, score, wants, when, where, do, claims, bands,
              responses, policy, takes;
  situation   whole { sides self, opponent; anchor player; window back toy.long_s ahead toy.long_s; }
  situation   front in whole { sides self, opponent; anchor boundary; found by fronts_of(self); siblings overlap;
                               window back toy.slow_s ahead toy.slow_s; }
  metric      force(front, self) by native own_v;
  metric      force(front, opponent, tier) by native foe_v;
  metric      force(whole, self) by native army;
  metric      force(whole, opponent, seen) by native foe_army;
  metric      force_ratio by reference;
  metric      coverage by reference;
  bands       force_band of force_ratio(s, opponent, remembered) : ratio {
                cuts       low | toy.ratio_low | even | toy.ratio_high | high;
                hysteresis toy.ratio_hyst;
                hold       toy.band_hold_s;
                need       at least remembered confidence toy.band_conf;
              }
  bands       phase_key of phase_at(s) : exact;
  responses   front_answers for front \"standard answers at a front\" {
                key force: force_band;
                key phase: phase_key;
                row back \"losing: fall back\"
                  when      force is low
                  respond   fall_back(holders_of(s), from: opponent)
                  cost      force(s, self)
                  effect    force_ratio(s, opponent, remembered) becomes force_ratio(s, opponent, remembered) * toy.refuge
                            within toy.back_s
                  authority own;
                row hold_on \"even: hold\"
                  when      force is even
                  respond   hold(reserve_of(s))
                  authority own;
                row late_hold \"even and late: garrison\"
                  when      force in {even, high}, phase is late
                  respond   garrison(reserve_of(s))
                  authority own;
                row ask \"losing: ask the parent\"
                  when      force is low
                  respond   escalate to parent ask assets toy.ask_n * force(s, opponent, remembered) of piece
                  authority parent;
                otherwise   hold(reserve_of(s));
                rank by     paced;
              }
  policy      paced \"one task at a time\" {
                consider fit:  fit   by toy.fit_curve;
                consider many: units by toy.units_curve;
                inertia        toy.inertia;
                at most        toy.parallel at once;
              }
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.slow_s", 5.0),
        ("toy.long_s", 60.0),
        ("toy.ratio_low", 0.8),
        ("toy.ratio_high", 1.5),
        ("toy.ratio_hyst", 1.1),
        ("toy.band_hold_s", 2.0),
        ("toy.band_conf", 0.5),
        ("toy.refuge", 1.5),
        ("toy.back_s", 20.0),
        ("toy.ask_n", 2.0),
        ("toy.fit_curve.x0", 0.0),
        ("toy.fit_curve.y0", 0.0),
        ("toy.fit_curve.x1", 1.0),
        ("toy.fit_curve.y1", 1.0),
        ("toy.units_curve.x0", 0.0),
        ("toy.units_curve.y0", 1.0),
        ("toy.units_curve.x1", 10.0),
        ("toy.units_curve.y1", 0.1),
        ("toy.inertia", 1.2),
        ("toy.parallel", 2.0),
        ("toy.which", 1.0),
        ("toy.bad_which", 5.0),
        ("toy.fall_rate", -0.01),
        ("toy.rise_rate", 0.01),
        ("toy.hold_ratio", 1.5),
        ("toy.cover_min", 0.3),
        ("toy.share_cut", 0.4),
        ("toy.big_share", 1.5),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[],
    fields: &[],
    facts: &[],
    actions: &[("hold", 0), ("garrison", 1), ("fall_back", 2)],
    kinds: &["region", "player", "boundary", "group"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// A goal over the fronts that takes the toy's table (the table's use: no dead-table warning).
const TAKER: &str = "goal answer_fronts \"answer each front from the table\"
  scope    any
  each     F in fronts_of(self)
  score    0
  wants    none
  takes    front_answers
  claims   slot
  priority P2
";

fn found(binding: &str, text: &str, sev: Sev) -> Vec<String> {
    tests_util::findings(&two(binding, text), params(), &TABLE, 1, sev)
}

#[track_caller]
fn has(binding: &str, text: &str, sev: Sev, what: &str) {
    tests_util::has(&found(binding, text, sev), what);
}

#[track_caller]
fn lacks(binding: &str, text: &str, sev: Sev, what: &str) {
    let e = found(binding, text, sev);
    assert!(
        !e.iter().any(|m| m.contains(what)),
        "expected no {sev:?} with `{what}` in {e:?}"
    );
}

#[track_caller]
fn clean(binding: &str, text: &str) {
    tests_util::clean(&found(binding, text, Sev::Error));
}

fn with(line: &str) -> String {
    BINDING.replace(
        "  policy      paced",
        &format!("  {line}\n  policy      paced"),
    )
}

/// The toy's band sets, table and policy read and check clean; the declarations as the binding holds them.
#[test]
fn table_declarations_read_and_check_clean() {
    clean(BINDING, TAKER);
    lacks(BINDING, TAKER, Sev::Warning, "check 63");
    let s = [Source {
        path: "b".into(),
        text: BINDING.into(),
        first_line: 1,
    }];
    let b = binding::Binding::from_forms(parse_all(&s).iter().filter_map(|p| p.form.as_ref().ok()));
    assert_eq!(
        b.bands.keys().cloned().collect::<Vec<_>>(),
        ["force_band", "phase_key"]
    );
    let (fb, _, shared) = &b.bands["force_band"];
    assert!(!shared, "a binding's own band set");
    assert_eq!(fb.names(), ["low", "even", "high"]);
    assert!(
        matches!(&fb.shape, ast::BandShape::Cuts { cuts, .. } if cuts.len() == 2)
            && fb.hysteresis.is_some()
            && fb.hold.is_some()
    );
    assert!(matches!(fb.need, Some((ast::Tier::Remembered, Some(_)))));
    assert!(matches!(
        b.bands["phase_key"].0.shape,
        ast::BandShape::Exact
    ));
    let (t, _, _) = &b.tables["front_answers"];
    assert_eq!(
        (
            t.kind.as_str(),
            t.keys.len(),
            t.rows.len(),
            t.otherwise.is_some(),
            t.rank.clone()
        ),
        ("front", 2, 4, true, Some(vec!["paced".to_string()]))
    );
    assert!(matches!(&t.rows[2].when[0].1, ast::KeyMatch::In(x) if x.len() == 2));
    assert!(
        matches!(&t.rows[3].respond, ast::Response::Escalate(_)) && t.rows[3].authority == "parent"
    );
    assert_eq!(t.rows[0].effects.len(), 1);
    assert_eq!(b.policies["paced"].0.considers.len(), 2);
    assert_eq!(
        b.row_names(),
        [
            "front_answers.ask",
            "front_answers.back",
            "front_answers.hold_on",
            "front_answers.late_hold",
            "front_answers.otherwise"
        ]
    );
    assert!(b.band_names().contains(&"unknown".to_string()));
}

/// The uses and the reads in forms, in the texts' layout: `takes`, `propose from`, `choose ... from`, `band`,
/// `matched`, `fit`, `rank`.
#[test]
fn the_uses_and_reads_check_clean() {
    let text = "campaign fronts_campaign \"the fronts\"
  scope    any
  cycle    toy.long_s
  orient
    attend a: self weak at self when 0 > 1
  decide
    plan hold(self) gain 0
  act
    hold(self)
  assess
    continue while 0 > 1
  spawn    tactic hold_front for fronts_of(self)

tactic hold_front(F: boundary) \"hold a front; otherwise propose from the table\"
  scope    any
  cycle    toy.slow_s
  observe
    record front every think keep toy.long_s
  orient
    attend weak: self weak at F when band(force_band, situation(F)) = low
  decide
    plan hold(self, at: F) gain 0 claims slot
  act
    hold(self)
  assess
    continue while 0 > 1
    change   when force_ratio(situation(F), opponent, remembered) < toy.hold_ratio
             propose from front_answers max toy.parallel {
               deficit force_ratio(situation(F), opponent, remembered) >= toy.hold_ratio;
             }

goal pick_answer \"a late decider picks a row\"
  scope    any
  each     F in fronts_of(self)
  when     front_answers.back in matched(front_answers, situation(F)) or fit(front_answers.hold_on, situation(F)) > 0
  score    rank(front_answers.back, situation(F))
  wants    none
  do       choose answer from front_answers default first
  priority P2
";
    clean(BINDING, &format!("{TAKER}\n{text}"));
    let s = [Source {
        path: "r".into(),
        text: text.into(),
        first_line: 1,
    }];
    let parsed = parse_all(&s);
    let tactic = parsed
        .iter()
        .find(|p| p.head.starts_with("tactic"))
        .unwrap()
        .form
        .as_ref()
        .unwrap();
    let assess = tactic
        .find(|c| {
            if let ast::C::Block(k, i) = c {
                (k == "assess").then(|| i.clone())
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        matches!(&assess[1], ast::LoopItem::Propose(_, p, _) if p.from.as_ref().is_some_and(|f| f.0 == "front_answers" && f.1.is_some()))
    );
    let goal = parsed
        .iter()
        .find(|p| p.head.starts_with("goal"))
        .unwrap()
        .form
        .as_ref()
        .unwrap();
    assert!(goal.find(|c| if let ast::C::Do(a) = c { Some(matches!(&a.items[0].action, ast::Action::Choose { from: Some(t), default, .. } if t == "front_answers" && default == "first")) } else { None }).unwrap());
    let s = [Source {
        path: "t".into(),
        text: TAKER.replace(
            "takes    front_answers",
            "takes    front_answers except ask, back",
        ),
        first_line: 1,
    }];
    let g = parse_all(&s).remove(0).form.unwrap();
    assert!(g
        .find(|c| {
            if let ast::C::Takes {
                table,
                rows,
                except,
            } = c
            {
                Some(table == "front_answers" && rows.len() == 2 && *except)
            } else {
                None
            }
        })
        .unwrap());
}

/// Check 60: a response outside the subset in a binding's own table is an error; the same row in a shared pattern is
/// dropped for the binding (listed, no error), and a shared table left with no row is a warning.
#[test]
fn check_60_own_table_refused_shared_table_filtered() {
    let pincer = "row pinch \"two arms\"
                  when      force is high
                  respond   pincer(holders_of(s), reserve_of(s), s, window: toy.slow_s)
                  authority own;
                otherwise";
    let own = BINDING.replacen("otherwise", pincer, 1);
    has(&own, TAKER, Sev::Error, "check 60: the row `pinch` of the response table `front_answers` responds with pincer(...), which the binding `toy` does not support: `pincer` is a movement pattern");
    // The same table in a shared pattern (no parameters): filtered, not refused.
    let start = own.find("  responses   front_answers").unwrap();
    let end = own.find("  policy      paced").unwrap();
    let table = &own[start..end];
    let binding = own.replace(table, "");
    let shared = format!("pattern shared_answers {{\n{table}}}\n");
    let text = format!("{shared}\n{TAKER}");
    lacks(&binding, &text, Sev::Error, "check 60");
    clean(&binding, &text);
    let sets = [("the toy data".to_string(), params())];
    let src = vec![
        Source {
            path: "binding.tacl".into(),
            text: binding.clone(),
            first_line: 1,
        },
        Source {
            path: "shared.tacl".into(),
            text: text.clone(),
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
            .map(|d| (d.0.as_str(), d.1.as_str(), d.2.as_str()))
            .collect::<Vec<_>>(),
        [("front_answers", "pinch", "shared.tacl")]
    );
    assert!(
        dropped[0]
            .4
            .contains("`pincer` is a movement pattern the binding `toy` does not support"),
        "{dropped:?}"
    );
    let s = [Source {
        path: "s".into(),
        text: shared.clone(),
        first_line: 1,
    }];
    let b = binding::Binding::from_forms(parse_all(&s).iter().filter_map(|p| p.form.as_ref().ok()));
    assert!(b.tables["front_answers"].2, "a pattern's table is shared");
    // Every row outside: a warning.
    let only = BINDING
        .replace(
            "subset      actions hold, garrison, choose;",
            "subset      actions watch;",
        )
        .replace("propose, escalate, inform", "propose, inform")
        .replace(
            "movement    fall_back by command, withdraw by command;",
            "movement    withdraw by command;",
        );
    let start = only.find("  responses   front_answers").unwrap();
    let end = only.find("  policy      paced").unwrap();
    let t2 = only[start..end].to_string();
    let b2 = only.replace(&t2, "").replace("rank by     paced;", "");
    has(
        &b2,
        &format!("pattern shared_answers {{\n{t2}}}\n{TAKER}"),
        Sev::Warning,
        "check 60: the shared table `front_answers` is left with no row",
    );
    // A shared pattern holds declarations only, with no parameters.
    let e = found(
        &binding,
        &format!("pattern p(x) {{\n{table}}}\n"),
        Sev::Error,
    );
    assert!(e.iter().any(|m| m.contains("not both")), "{e:?}");
}

/// Check 61: bands (an undeclared metric, the wrong type, a literal, the order, ranges, the requirement over the
/// opponent, a trend with no record; the warnings).
#[test]
fn check_61_bands() {
    let e = |b: &str| found(b, TAKER, Sev::Error);
    let w = |b: &str| found(b, TAKER, Sev::Warning);
    let x = e(&with(
        "bands       worth_band of own_v(s) : value { cuts small | toy.ratio_low | big; }",
    ));
    assert!(
        x.iter().any(|m| m.contains(
            "check 61: a key over an undeclared metric: the band set `worth_band` reads no metric"
        )),
        "{x:?}"
    );
    let x = e(&BINDING.replace(
        "of force_ratio(s, opponent, remembered) : ratio",
        "of force_ratio(s, opponent, remembered) : share",
    ));
    assert!(x.iter().any(|m| m.contains("a band in the wrong type: the band set `force_band` is written in share, its read `force_ratio` is a ratio")), "{x:?}");
    let x = e(&BINDING.replace("low | toy.ratio_low | even", "low | 0.8 | even"));
    assert!(
        x.iter()
            .any(|m| m.contains("the band set `force_band`'s cut is a literal")),
        "{x:?}"
    );
    let x = e(&BINDING.replace(
        "low | toy.ratio_low | even | toy.ratio_high | high",
        "low | toy.ratio_high | even | toy.ratio_low | high",
    ));
    assert!(
        x.iter()
            .any(|m| m.contains("cuts are out of rising order (1.5 before 0.8)")),
        "{x:?}"
    );
    let x = e(&BINDING.replace("hysteresis toy.ratio_hyst", "hysteresis toy.band_conf"));
    assert!(
        x.iter().any(
            |m| m.contains("hysteresis is 0.5, a ratio's hysteresis is a factor of at least 1")
        ),
        "{x:?}"
    );
    let x = e(&BINDING.replace("hysteresis toy.ratio_hyst", "hysteresis toy.slow_s"));
    assert!(
        x.iter()
            .any(|m| m.contains("the band set `force_band`'s hysteresis is in time")),
        "{x:?}"
    );
    // The opponent's members: the band set names its requirement.
    let x = e(&BINDING.replace(
        "                need       at least remembered confidence toy.band_conf;\n",
        "",
    ));
    assert!(
        x.iter().any(|m| m.contains(
            "the band set `force_band` reads the opponent's members: name its reading requirement"
        )),
        "{x:?}"
    );
    // A share's cut within 0 to 1.
    let share = with("bands       cover_band of coverage(s, toy.slow_s) : share { cuts thin | toy.big_share | full; }");
    assert!(
        e(&share)
            .iter()
            .any(|m| m
                .contains("the band set `cover_band`'s cut is 1.5, a share lies within 0 to 1")),
        "{:?}",
        e(&share)
    );
    // Ranges: an overlap needs a tie rule; a gap is a warning.
    let ranges = |extra: &str| {
        with(&format!("bands       r_band of force_ratio(s, opponent, remembered) : ratio {{ band weak: below toy.ratio_high; band strong: at_least toy.ratio_low; {extra} need at least remembered; }}"))
    };
    assert!(
        e(&ranges(""))
            .iter()
            .any(|m| m.contains("ranges `weak` and `strong` overlap without a tie rule")),
        "{:?}",
        e(&ranges(""))
    );
    assert!(
        !e(&ranges("overlap first;"))
            .iter()
            .any(|m| m.contains("overlap")),
        "{:?}",
        e(&ranges("overlap first;"))
    );
    let gap = with("bands       g_band of force_ratio(s, opponent, remembered) : ratio { band weak: below toy.ratio_low; band strong: at_least toy.ratio_high; need at least remembered; }");
    assert!(
        w(&gap).iter().any(|m| m
            .contains("check 61: the band set `g_band` leaves a gap below `strong` (0.8 to 1.5)")),
        "{:?}",
        w(&gap)
    );
    // A hysteresis wider than a band; a `seen` read with neither hysteresis nor hold.
    let wide = BINDING.replace("hysteresis toy.ratio_hyst", "hysteresis toy.ask_n");
    assert!(
        w(&wide)
            .iter()
            .any(|m| m.contains("hysteresis is wider than the band `even`")),
        "{:?}",
        w(&wide)
    );
    let seen = with("bands       s_band of force_ratio(s, opponent, seen) : ratio { cuts low | toy.ratio_low | high; need at least seen; }");
    assert!(
        w(&seen)
            .iter()
            .any(|m| m
                .contains("the band set `s_band` reads `seen` with neither hysteresis nor hold")),
        "{:?}",
        w(&seen)
    );
    // A trend band on a kind no loop records.
    let trend = with("bands       t_band of trend(force_ratio(s, opponent, remembered), toy.slow_s) : rate(1 / s) { cuts falling | toy.fall_rate | flat | toy.rise_rate | rising; need at least remembered; }").replace("key phase: phase_key;", "key phase: phase_key;\n                key trend: t_band;");
    assert!(e(&trend).iter().any(|m| m.contains("the band set `t_band` bands a trend, but no loop records `front`")), "{:?}", e(&trend));
    // Exact keys read an enum.
    let x = e(&BINDING.replace("of phase_at(s) : exact", "of own_v(s) : exact"));
    assert!(
        x.iter()
            .any(|m| m.contains("the exact key `phase_key` reads")),
        "{x:?}"
    );
    // A key over a metric the binding does not support on the table's kind.
    let x = e(&BINDING.replace(
        "  metric      force_ratio by reference;",
        "  metric      force_ratio(whole) by reference;",
    ));
    assert!(x.iter().any(|m| m.contains("check 61: a key over an undeclared metric: the band set `force_band` reads `force_ratio`, which the binding `toy` does not support on `front`")), "{x:?}");
}

/// Check 62: rows (a band the set lacks, an effect on a metric the kind lacks or of the wrong type, `escalate` in a root
/// kind's table, a literal; the warnings: redundant, completeness, an effect no record measures).
#[test]
fn check_62_rows() {
    let e = |b: &str, t: &str| found(b, t, Sev::Error);
    let w = |b: &str, t: &str| found(b, t, Sev::Warning);
    let x = e(
        &BINDING.replace("when      force is even", "when      force is middling"),
        TAKER,
    );
    assert!(x.iter().any(|m| m.contains("check 62: the row `hold_on`: `force is middling`: the band set `force_band` has no band `middling` (its bands: low, even, high)")), "{x:?}");
    let x = e(
        &BINDING.replace(
            "when      force in {even, high}, phase is late",
            "when      force in {even, high}, phase is endgame",
        ),
        TAKER,
    );
    assert!(x.iter().any(|m| m.contains("`phase is endgame`: the band set `phase_key` has no band `endgame` (its bands: opening, middle, late)")), "{x:?}");
    let x = e(
        &BINDING.replace("when      force is even", "when      mood is even"),
        TAKER,
    );
    assert!(
        x.iter()
            .any(|m| m.contains("the row `hold_on`: `mood` is no key of `front_answers`")),
        "{x:?}"
    );
    let x = e(&BINDING.replace("effect    force_ratio(s, opponent, remembered) becomes force_ratio(s, opponent, remembered) * toy.refuge", "effect    force_ratio(s, opponent, remembered) becomes force(s, self)"), TAKER);
    assert!(
        x.iter().any(|m| m.contains(
            "check 62: the row `back`'s effect becomes value, the metric is in a plain number"
        )),
        "{x:?}"
    );
    let x = e(&BINDING.replace("effect    force_ratio(s, opponent, remembered) becomes force_ratio(s, opponent, remembered) * toy.refuge", "effect    exchange_rate(s, opponent, remembered) becomes toy.refuge"), TAKER);
    assert!(
        x.iter().any(|m| m.contains(
            "check 62: the row `back` expects an effect on `exchange_rate`, a metric `front` lacks"
        )),
        "{x:?}"
    );
    let x = e(
        &BINDING.replace("cost      force(s, self)", "cost      force(s, self) * 2"),
        TAKER,
    );
    assert!(
        x.iter()
            .any(|m| m.contains("check 62: the row `back` holds the literal 2")),
        "{x:?}"
    );
    let x = e(&BINDING.replace("respond   escalate to parent ask assets toy.ask_n * force(s, opponent, remembered) of piece\n                  authority parent", "respond   escalate to parent ask assets toy.ask_n * force(s, opponent, remembered) of piece\n                  authority own"), TAKER);
    assert!(
        x.iter()
            .any(|m| m
                .contains("the row `ask` escalates: an `escalate` row is of `authority parent`")),
        "{x:?}"
    );
    // An escalation in a table for the root kind (no ancestor).
    let root = BINDING.replace(
        "responses   front_answers for front",
        "responses   front_answers for whole",
    );
    let x = e(
        &root,
        &TAKER.replace("  each     F in fronts_of(self)\n", ""),
    );
    assert!(
        x.iter().any(|m| m.contains(
            "check 62: the row `ask` of `front_answers` escalates, but its kind has no ancestor"
        )),
        "{x:?}"
    );
    // Warnings: redundant rows; an effect `within` a time on a kind no loop records.
    let twice = BINDING.replace("                otherwise", "                row hold_again \"twice\"\n                  when      force is even\n                  respond   hold(reserve_of(s))\n                  authority own;\n                otherwise");
    assert!(
        w(&twice, TAKER)
            .iter()
            .any(|m| m.contains("check 62: the row `hold_again` repeats `hold_on`")),
        "{:?}",
        w(&twice, TAKER)
    );
    assert!(w(BINDING, TAKER).iter().any(|m| m.contains("check 62: the row `back` expects its effect `within` a time on `front`, a kind no loop records")), "{:?}", w(BINDING, TAKER));
}

/// `complete`: optional; when set, a cell no row covers (and no `otherwise`) is a warning naming the first cells.
#[test]
fn complete_warns_of_uncovered_cells() {
    let marked = BINDING.replace(
        "                otherwise   hold(reserve_of(s));\n",
        "                complete;\n",
    );
    let ws = found(&marked, TAKER, Sev::Warning);
    let m = ws
        .iter()
        .find(|m| m.contains("is marked `complete`"))
        .unwrap_or_else(|| panic!("{ws:?}"));
    assert!(m.contains("the table `front_answers` is marked `complete`, but no row covers the cells (force high, phase opening), (force high, phase middle)"), "{m}");
    // With an `otherwise`, or unmarked, no warning.
    lacks(BINDING, TAKER, Sev::Warning, "is marked `complete`");
    lacks(
        &BINDING.replace(
            "                otherwise",
            "                complete;\n                otherwise",
        ),
        TAKER,
        Sev::Warning,
        "is marked `complete`",
    );
    lacks(
        &BINDING.replace("                otherwise   hold(reserve_of(s));\n", ""),
        TAKER,
        Sev::Warning,
        "is marked `complete`",
    );
    // A row covering the rest: complete.
    let full = marked.replace("                complete;\n", "                row high_rest \"the rest\"\n                  when      force is high\n                  respond   hold(reserve_of(s))\n                  authority own;\n                complete;\n");
    lacks(&full, TAKER, Sev::Warning, "is marked `complete`");
}

/// Check 63: the uses' kinds, the rows named, policies' inputs and literals, `rank by`, a dead table, a policy without a
/// throttle on a table a form takes.
#[test]
fn check_63_uses_and_policies() {
    let e = |b: &str, t: &str| found(b, t, Sev::Error);
    let w = |b: &str, t: &str| found(b, t, Sev::Warning);
    // A goal over the whole (no `each`) may take a front table (a kind within it); a front's goal may not take a whole table.
    clean(
        BINDING,
        &TAKER.replace("  each     F in fronts_of(self)\n", ""),
    );
    let root = BINDING.replace("responses   front_answers for front", "responses   front_answers for whole").replace("                row ask \"losing: ask the parent\"\n                  when      force is low\n                  respond   escalate to parent ask assets toy.ask_n * force(s, opponent, remembered) of piece\n                  authority parent;\n", "");
    let x = e(&root, TAKER);
    assert!(x.iter().any(|m| m.contains("check 63: `takes front_answers`: the table is for `whole`, neither the form's situation kind (front) nor a kind within it")), "{x:?}");
    let x = e(
        BINDING,
        &TAKER.replace(
            "takes    front_answers",
            "takes    front_answers rows back, encircle",
        ),
    );
    assert!(
        x.iter().any(|m| m.contains(
            "`takes front_answers rows encircle`: `front_answers` has no row `encircle`"
        )),
        "{x:?}"
    );
    let x = e(
        BINDING,
        &TAKER.replace("takes    front_answers", "takes    nothing_here"),
    );
    assert!(
        x.iter()
            .any(|m| m.contains("check 63: `takes nothing_here`: no response table")),
        "{x:?}"
    );
    // Policies.
    let x = e(
        &BINDING.replace(
            "consider many: units by toy.units_curve",
            "consider many: worth by toy.units_curve",
        ),
        TAKER,
    );
    assert!(x.iter().any(|m| m.contains("`consider many: worth`: a policy input is one of fit, gain, cost, gain_per_cost, specificity, units, orders, authority")), "{x:?}");
    let x = e(
        &BINDING.replace(
            "at most        toy.parallel at once",
            "at most        2 at once",
        ),
        TAKER,
    );
    assert!(
        x.iter()
            .any(|m| m.contains("check 63: the policy `paced`'s throttle is a literal")),
        "{x:?}"
    );
    let x = e(
        &BINDING.replace("inertia        toy.inertia", "inertia        toy.band_conf"),
        TAKER,
    );
    assert!(
        x.iter().any(|m| m
            .contains("the policy `paced`'s inertia is 0.5: an inertia is a factor of at least 1")),
        "{x:?}"
    );
    let x = e(
        &BINDING.replace("by toy.fit_curve", "by toy.no_curve"),
        TAKER,
    );
    assert!(
        x.iter()
            .any(|m| m.contains("check 12: the curve `toy.no_curve` has no points")),
        "{x:?}"
    );
    // `rank by`: a policy, or a parameter counting one (per level).
    let x = e(
        &BINDING.replace("rank by     paced", "rank by     hurried"),
        TAKER,
    );
    assert!(
        x.iter().any(|m| m.contains(
            "check 63: `rank by hurried` names no policy (the binding's policies: paced)"
        )),
        "{x:?}"
    );
    clean(
        &BINDING.replace("rank by     paced", "rank by     toy.which"),
        TAKER,
    );
    let x = e(
        &BINDING.replace("rank by     paced", "rank by     toy.bad_which"),
        TAKER,
    );
    assert!(x.iter().any(|m| m.contains("`toy.bad_which` is 5 in the toy data, which names no policy (0: the default tuple; 1-1: the policies in declaration order, paced)")), "{x:?}");
    // A dead table; a policy with no throttle on a table a form takes.
    assert!(
        w(BINDING, "")
            .iter()
            .any(|m| m.contains("check 63: the response table `front_answers` is used by no form")),
        "{:?}",
        w(BINDING, "")
    );
    let free = BINDING.replace("                at most        toy.parallel at once;\n", "");
    assert!(
        w(&free, TAKER).iter().any(|m| m
            .contains("check 63: `front_answers` ranks by `paced`, a policy without a throttle")),
        "{:?}",
        w(&free, TAKER)
    );
    lacks(BINDING, TAKER, Sev::Warning, "a policy without a throttle");
    // `choose ... from`: the default is `first` or a row.
    let ch = "goal pick \"x\"\n  scope    any\n  each     F in fronts_of(self)\n  score    0\n  wants    none\n  do       choose answer from front_answers default best\n  priority P2\n";
    assert!(
        e(BINDING, ch).iter().any(|m| m
            .contains("the default is `first` (the first by rank) or a row of `front_answers`")),
        "{:?}",
        e(BINDING, ch)
    );
    clean(BINDING, &ch.replace("default best", "default back"));
}

/// The subset: response tables are a part of the language a binding accepts or not: a binding with a subset that lacks `bands`,
/// `responses`, `policy`, `takes` or the reads refuses them (check 51).
#[test]
fn the_subset_lists_the_table_features() {
    let no = BINDING
        .replace(", bands,\n              responses, policy, takes;", ";")
        .replace(", band, matched, fit, rank;", ";");
    let x = found(&no, &format!("{TAKER}\ngoal g2 \"x\"\n  scope any\n  each F in fronts_of(self)\n  when band(force_band, situation(F)) = low\n  score 0\n  wants none\n  priority P2\n"), Sev::Error);
    for w in [
        "`bands` is a clause outside",
        "`responses` is a clause outside",
        "`policy` is a clause outside",
        "`takes` is a clause outside",
        "`band` is a core read outside",
    ] {
        assert!(
            x.iter().any(|m| m.starts_with("check 51") && m.contains(w)),
            "{w}: {x:?}"
        );
    }
}
