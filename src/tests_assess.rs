//! Assessment in the parser and the checker: situation kinds and nesting (check 56), the standard types' arithmetic and
//! roll-ups (check 54), metric reads and tiers (check 55), the binding's support of metrics (check 57), evaluations
//! (check 58), the record, Assess's outcomes, proposals and escalations (check 59). Toy texts with their own
//! parameters.

use std::collections::BTreeMap;

use super::check::Sev;
use super::compile::HostTable;
use super::tests_util::{self, milli, numbers, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        cells: distance, credits: value;
  mode        quiet;
  claim       slot;
  command     station(group: group, at: region);
  kind        piece: asset;
  query       fronts_of(player): set(boundary), things(): set(region), own_v(boundary): credits, foe_v(boundary, tier): credits,
              army(player): credits, foe_army(player): credits, stock(): credits, walk(player): s, grp_v(group): credits,
              worth(region): 1, age(region): s;
  param       toy.*;
  param       toy.*_s: number s;
  subset      actions hold;
  subset      reads situation, root, places, parent, children, members, was, tier, capped, score, confidence;
  subset      clauses scope, priority, cycle, observe, orient, decide, act, assess, attend, plan, continue, abort, change,
              record, propose, escalate, inform, report, spawn, each, score, wants, when, where, do, claims;
  situation   whole { sides self, opponent; anchor player; window back toy.long_s ahead toy.long_s; }
  situation   front in whole { sides self, opponent; anchor boundary; found by fronts_of(self); siblings overlap;
                               window back toy.slow_s ahead toy.slow_s; }
  situation   fight in front { sides self, opponent; anchor group; siblings partition; }
  metric      force(front, self) by native own_v;
  metric      force(front, opponent, tier) by native foe_v;
  metric      force(whole, self) by native army;
  metric      force(whole, opponent, seen) by native foe_army;
  metric      force(fight, self) by native grp_v;
  metric      force_ratio by reference;
  metric      commitment_share by reference confidence weighted;
  metric      coverage by reference;
  metric      depth(whole, opponent, believed) by native walk;
  metric      bank(self) by native stock;
  evaluation  standing for front {
                term ratio: force_ratio(s, opponent, seen) norm log weight toy.w_ratio;
                term cover: coverage(s, toy.slow_s) norm as_is by toy.cover_curve weight toy.w_cover;
                taper by commitment_share(s, opponent, seen) to toy.late;
              }
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.slow_s", 5.0),
        ("toy.long_s", 60.0),
        ("toy.hold_ratio", 1.5),
        ("toy.trend_s", 20.0),
        ("toy.cover_min", 0.3),
        ("toy.w_ratio", 0.6),
        ("toy.w_cover", 0.4),
        ("toy.cover_curve", 1.0),
        ("toy.late", 1.0),
        ("toy.n", 8.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[],
    fields: &[],
    facts: &[],
    actions: &[("station", 0)],
    kinds: &["region", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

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

/// A goal over the fronts with one condition.
fn when(c: &str) -> String {
    format!("goal G1 \"x\"\n  scope    any\n  each     F in fronts_of(self)\n  when     {c}\n  score    0\n  wants    none\n  priority P2\n")
}

/// The campaign that spawns a front's tactic (its ancestor), and the tactic with Assess's structured outcomes.
const LOOPS: &str = "campaign fronts_campaign \"the fronts\"
  scope    any
  cycle    toy.long_s
  orient
    attend a: self weak at self when 0 > 1
  decide
    plan hold(self) gain 0
  act
    station(self)
  assess
    continue while 0 > 1
  spawn    tactic hold_front for fronts_of(self)

tactic hold_front(F: boundary) \"hold a front while its force ratio holds; otherwise propose\"
  scope    any
  cycle    toy.slow_s
  observe
    record front every think keep toy.long_s max toy.n
    report front_weak(front: boundary) from on rise(foe_v(F, seen) > own_v(F)) sampled toy.slow_s up
  orient
    attend weak: self weak at F when force_ratio(situation(F), opponent, believed) < toy.hold_ratio
  decide
    plan hold(self, at: F) gain own_v(F) claims slot
  act
    station(self, at: F)
  assess
    continue while own_v(F) > 0 margin force_ratio(situation(F), opponent, believed) against toy.hold_ratio
             trend toy.trend_s
    abort    when own_v(F) = 0 frees slot
    change   when force_ratio(situation(F), opponent, believed) < toy.hold_ratio
             propose {
               deficit force_ratio(situation(F), opponent, believed) >= toy.hold_ratio;
               option back: hold(self, at: F) cost own_v(F) authority own;
               option ask: escalate to parent ask assets toy.hold_ratio * force(situation(F), opponent, believed) of piece
                 authority parent
             }
             inform front_weak(F) if coverage(situation(F), toy.slow_s) < toy.cover_min
";

/// The toy binding's situations, metric lines and evaluation read and check clean; the library's catalogue parses,
/// each metric's default roll-up is legal for its type.
#[test]
fn assessment_declarations_read_and_check_clean() {
    clean(BINDING, "");
    let s = [Source {
        path: "b".into(),
        text: BINDING.into(),
        first_line: 1,
    }];
    let b = binding::Binding::from_forms(parse_all(&s).iter().filter_map(|p| p.form.as_ref().ok()));
    assert_eq!(
        b.situations.keys().cloned().collect::<Vec<_>>(),
        vec!["fight", "front", "whole"]
    );
    assert_eq!(b.situations["front"].0.parent.as_deref(), Some("whole"));
    assert_eq!(b.metric_support.len(), 10);
    assert!(matches!(&b.metric_support[6].0.by, ast::Support::Reference(u) if u.is_empty()));
    assert_eq!(
        b.metric_support[6].0.confidence.as_deref(),
        Some("weighted")
    );
    assert_eq!(b.evaluations["standing"].0.terms.len(), 2);
    let lib = check::assess::assess_library();
    assert_eq!(lib.situations.len(), 6);
    assert!(lib.metrics.len() >= 48, "{}", lib.metrics.len());
    for (n, m) in &lib.metrics {
        assert!(
            check::assess::legal_roll(&m.ty, &m.roll, true),
            "{n}: roll {} of a {}",
            m.roll.name(),
            m.ty.name()
        );
    }
    for n in [
        "force",
        "force_ratio",
        "commitment_share",
        "control_share",
        "coverage",
        "opponent_commitment",
    ] {
        assert!(lib.metrics[n].formula.is_some(), "{n}");
    }
    assert!(lib.metrics["morale"].formula.is_none());
}

/// Check 56: nesting (a cycle, the depth, `found by`'s type, an undeclared parent, a child's window wider than its
/// parent's).
#[test]
fn check_56_nesting() {
    let errs = |b: &str| found(b, "", Sev::Error);
    let e = errs(&BINDING.replace("situation   whole {", "situation   whole in fight {"));
    assert!(
        e.iter()
            .any(|m| m.contains("check 56: the situation kinds form a cycle")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("anchor player;", "anchor player; depth max 2;"));
    assert!(
        e.iter()
            .any(|m| m.contains("`situation fight` lies 3 kinds deep, beyond `depth max` 2")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("found by fronts_of(self)", "found by things()"));
    assert!(
        e.iter().any(|m| m.contains(
            "`found by` gives a set of a region, not a set of the anchor's kind `boundary`"
        )),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("situation   fight in front", "situation   fight in battle"));
    assert!(
        e.iter()
            .any(|m| m.contains("`situation fight in battle`: no situation kind `battle`")),
        "{e:?}"
    );
    has(
        &BINDING
            .replace(
                "window back toy.slow_s ahead toy.slow_s",
                "window back toy.slow_s ahead toy.long_s",
            )
            .replace(
                "ahead toy.long_s; }\n  situation   front",
                "ahead toy.slow_s; }\n  situation   front",
            ),
        "",
        Sev::Warning,
        "`situation front`'s window exceeds its parent's",
    );
}

/// Check 57 at the binding: the metric's name, a native query's signature and type, a reference's minimum readings and
/// formula, `using`.
#[test]
fn check_57_support_lines() {
    let errs = |b: &str| found(b, "", Sev::Error);
    let e = errs(&BINDING.replace(
        "metric      bank(self) by native stock;",
        "metric      bank(self) by native stock;\n  metric      fame by reference;",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`metric fame`: no metric of that name")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "force(front, self) by native own_v",
        "force(front, self) by native stock",
    ));
    assert!(e.iter().any(|m| m.contains("check 57: `metric force by native stock`: `stock` takes (), the metric's line wants (boundary)")), "{e:?}");
    let e = errs(&BINDING.replace(
        "force(whole, self) by native army",
        "force(whole, self) by native walk",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`walk` gives time, the metric is a value")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "bank(self) by native stock",
        "bank(self) by native nothing_here",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`nothing_here` is no query or define of the binding")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "metric      coverage by reference;",
        "metric      coverage by reference;\n  metric      morale by reference;",
    ));
    assert!(
        e.iter().any(|m| m.contains(
            "`metric morale by reference`: the metric has no reference formula yet (native only)"
        )),
        "{e:?}"
    );
    // The minimum readings: coverage needs `age` and `worth`; without `age`, a `using` names the query that supplies it.
    let no_age = BINDING.replace(", age(region): s;", ", seen_at(region): s;");
    let e = errs(&no_age);
    assert!(e.iter().any(|m| m.contains("`metric coverage by reference` needs `age`, which the binding's subset does not provide")), "{e:?}");
    assert_eq!(
        errs(&no_age.replace(
            "metric      coverage by reference;",
            "metric      coverage by reference using age: seen_at;"
        )),
        Vec::<String>::new()
    );
    let e = errs(&no_age.replace(
        "metric      coverage by reference;",
        "metric      coverage by reference using age: seen_at, speed: seen_at;",
    ));
    assert!(
        e.iter()
            .any(|m| m
                .contains("`speed` is no minimum reading of `coverage` (its needs: age, worth)")),
        "{e:?}"
    );
    // The formula is checked against the binding: commitment_share reads `root`, which the subset must list.
    let e = errs(&BINDING.replace("situation, root, places", "situation, places"));
    assert!(e.iter().any(|m| m.contains("the reference formula of `commitment_share` needs what the binding does not declare: `root` is a core read outside")), "{e:?}");
    // A binding's own metric has no formula.
    let e = errs(&BINDING.replace(
        "metric      bank(self)",
        "metric      zeal(s: situation): share roll min = 0;\n  metric      bank(self)",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`metric zeal`: a reference formula is the library's")),
        "{e:?}"
    );
}

/// Check 55 (tiers) at the binding and at a read.
#[test]
fn check_55_tiers() {
    let e = found(
        &BINDING.replace(
            "force(whole, opponent, seen) by native foe_army",
            "force(whole, opponent) by native foe_army",
        ),
        "",
        Sev::Error,
    );
    assert!(e.iter().any(|m| m.contains("check 55: `metric force by native foe_army`: the metric reads the opponent's members, but `foe_army` takes no tier")), "{e:?}");
    clean(
        BINDING,
        &when("force_ratio(situation(F), opponent, remembered) > toy.hold_ratio"),
    );
    has(
        BINDING,
        &when("force_ratio(situation(F), opponent) > toy.hold_ratio"),
        Sev::Error,
        "check 55: `force_ratio` reads the opponent's members: give its tier",
    );
    has(
        BINDING,
        &when("force(situation(F), self, seen) > 0"),
        Sev::Warning,
        "a tier given to `force` over own members",
    );
    clean(BINDING, &when("force(situation(F), self) > 0"));
}

/// Check 57 at a read: a metric the binding does not support; a reading's parts, `was`, the situation terms.
#[test]
fn metric_reads() {
    has(BINDING, &when("exchange_rate(situation(F), opponent, seen) > toy.hold_ratio"), Sev::Error, "check 57: `exchange_rate` is a metric the binding `toy` does not support (it supports: bank, commitment_share, coverage, depth, force, force_ratio)");
    clean(BINDING, &when("confidence(force_ratio(situation(F), opponent, believed)) > toy.cover_min and not capped(force_ratio(situation(F), opponent, believed))"));
    clean(BINDING, &when("was(force_ratio(situation(F), opponent, believed), ago: toy.slow_s) > force_ratio(situation(F), opponent, believed)"));
    has(
        BINDING,
        &when("was(own_v(F), ago: toy.slow_s) > 0"),
        Sev::Error,
        "`was(m(...), ago: d)` reads a metric",
    );
    clean(BINDING, &when("some X in children(situation(F), fight) : force(X, self) > 0 and force(parent(X), self) > 0"));
    clean(
        BINDING,
        &when("score(standing, situation(F)) > toy.cover_min"),
    );
    has(
        BINDING,
        &when("force_ratio(situation(F), opponent, seen) > toy.slow_s"),
        Sev::Error,
        "against time",
    );
    // A metric's arguments: the situation first.
    has(
        BINDING,
        &when("force_ratio(F, opponent, seen) > 0"),
        Sev::Error,
        "unknown query `force_ratio`",
    );
    // A binding's query of a metric's name keeps its reads (no situation first): `bank` is no query here, so a read is the metric.
    clean(BINDING, &when("bank(self) > 0"));
}

/// Check 54: the readings' arithmetic and roll-ups.
#[test]
fn check_54_types_and_roll_ups() {
    let r = "force_ratio(situation(F), opponent, seen)";
    has(
        BINDING,
        &when(&format!("{r} + {r} > toy.hold_ratio")),
        Sev::Error,
        "check 54: `+` of a ratio",
    );
    has(
        BINDING,
        &when(&format!(
            "commitment_share(situation(F), opponent, seen) > {r}"
        )),
        Sev::Error,
        "a share compared with a ratio",
    );
    let sum = "goal G1 \"x\"\n  scope    any\n  each     W in {self}\n  when     (sum over F in fronts_of(self) of force_ratio(situation(F), opponent, seen)) > toy.hold_ratio\n  score    0\n  wants    none\n  priority P2\n";
    has(BINDING, sum, Sev::Error, "a sum of ratios");
    has(
        BINDING,
        &sum.replace("force_ratio", "commitment_share"),
        Sev::Error,
        "a sum of shares",
    );
    clean(BINDING, &sum.replace("sum over", "max over"));
    // Roll-ups: the front's fights are a partition (a sum of values is legal), the whole's fronts overlap (it is not).
    let errs = |b: &str| found(b, "", Sev::Error);
    let roll = |line: &str| {
        BINDING.replace(
            "metric      bank(self) by native stock;",
            &format!("metric      bank(self) by native stock;\n  {line}"),
        )
    };
    assert_eq!(
        errs(&roll("metric      force(front) by roll sum;")),
        Vec::<String>::new()
    );
    let e = errs(&roll("metric      force(whole) by roll sum;"));
    assert!(e.iter().any(|m| m.contains("check 54: `roll sum` of a value over the overlap siblings of `whole` (front) is no legal roll-up")), "{e:?}");
    let e = errs(&roll("metric      force_ratio(front) by roll sum;"));
    assert!(
        e.iter()
            .any(|m| m.contains("`roll sum` of a ratio over the partition siblings of `front`")),
        "{e:?}"
    );
    let e = errs(&roll("metric      force(fight) by roll max;"));
    assert!(
        e.iter()
            .any(|m| m.contains("a roll-up on `fight`, a kind with no child kind")),
        "{e:?}"
    );
    let e = errs(&roll("metric      depth(front) by roll min;"));
    assert!(e.iter().any(|m| m.contains("check 57: `metric depth` rolls up `front`'s children, but the binding does not support it on `fight`")), "{e:?}");
    let e = errs(&BINDING.replace(
        "metric      bank(self)",
        "metric      zeal(s: situation): ratio roll sum;\n  metric      bank(self)",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`metric zeal`: `roll sum` is no roll-up of a ratio")),
        "{e:?}"
    );
}

/// Check 58 (and 54's raw value): an evaluation's weights, ranges and taper.
#[test]
fn check_58_evaluations() {
    let errs = |b: &str| found(b, "", Sev::Error);
    let e = errs(&BINDING.replace("weight toy.w_ratio", "weight 1"));
    assert!(
        e.iter()
            .any(|m| m.contains("check 58: the term `ratio`'s weight is a literal")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "taper by commitment_share(s, opponent, seen)",
        "taper by force_ratio(s, opponent, seen)",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("the evaluation `standing`'s taper is no share")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "term cover: coverage(s, toy.slow_s) norm as_is by toy.cover_curve",
        "term cover: force(s, self) norm as_is",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("check 54: the term `cover` is a raw value with no norm")),
        "{e:?}"
    );
    has(&BINDING.replace(" by toy.cover_curve", ""), "", Sev::Warning, "the evaluation `standing` sums terms of different ranges (a log-ratio, a share) without a curve");
    lacks(BINDING, "", Sev::Warning, "different ranges");
}

/// The record and Assess's outcomes in a loop read and check clean, in the texts' layout.
#[test]
fn the_record_and_assess_outcomes_read_and_check_clean() {
    clean(BINDING, LOOPS);
    let s = [Source {
        path: "r".into(),
        text: LOOPS.into(),
        first_line: 1,
    }];
    let t = parse_all(&s)
        .into_iter()
        .find(|p| p.head.starts_with("tactic"))
        .expect("the tactic")
        .form
        .expect("parses");
    let assess = t
        .find(|c| {
            if let ast::C::Block(k, i) = c {
                (k == "assess").then(|| i.clone())
            } else {
                None
            }
        })
        .expect("assess");
    assert!(
        matches!(&assess[0], ast::LoopItem::Continue(_, x) if x.margin.is_some() && x.trend.is_some())
    );
    assert!(matches!(&assess[1], ast::LoopItem::Abort(_, x) if x.frees.len() == 1));
    let ast::LoopItem::Propose(_, p, x) = &assess[2] else {
        panic!("{:?}", assess[2])
    };
    assert!(p.deficit.is_some() && p.options.len() == 2 && x.informs.len() == 1);
    assert!(
        matches!(&p.options[1].body, ast::OptionBody::Escalate(e) if e.to == "parent" && e.asks.len() == 1)
    );
    assert_eq!(p.options[0].authority, "own");
    let observe = t
        .find(|c| {
            if let ast::C::Block(k, i) = c {
                (k == "observe").then(|| i.clone())
            } else {
                None
            }
        })
        .expect("observe");
    assert!(
        matches!(&observe[0], ast::LoopItem::Record { kinds, every: None, max: Some(_), .. } if kinds == &vec!["front".to_string()])
    );
    // `margin` stays a definition's name in a `where` (the layout continues an outcome's part only).
    clean(
        BINDING,
        &when("own_v(F) > margin").replace(
            "  when",
            "  where    lack = own_v(F)\n           margin = own_v(F)\n  when",
        ),
    );
}

/// Check 59: the proposals, escalations and reports.
#[test]
fn check_59_assess_proposals() {
    let e = |t: &str| found(BINDING, t, Sev::Error);
    let x = e(&LOOPS.replace(
        "               deficit force_ratio(situation(F), opponent, believed) >= toy.hold_ratio;\n",
        "",
    ));
    assert!(
        x.iter()
            .any(|m| m.contains("check 59: a `propose` with no `deficit`")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace(
        "deficit force_ratio(situation(F), opponent, believed) >= toy.hold_ratio",
        "deficit own_v(F) >= toy.hold_ratio",
    ));
    assert!(
        x.iter()
            .any(|m| m.contains("a deficit is a metric's reading against the needed one")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace("escalate to parent", "escalate to fronts_campaign"));
    assert!(x.is_empty(), "{x:?}");
    let x = e(&LOOPS.replace("escalate to parent", "escalate to elsewhere"));
    assert!(x.iter().any(|m| m.contains("`escalate to elsewhere`: `elsewhere` is no ancestor of `hold_front` (its ancestors: fronts_campaign)")), "{x:?}");
    let x = e(&LOOPS.replace("  spawn    tactic hold_front for fronts_of(self)\n", ""));
    assert!(
        x.iter()
            .any(|m| m.contains("`escalate to parent`: `hold_front` has no ancestor")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace("of piece", "of knight"));
    assert!(
        x.iter()
            .any(|m| m.contains("`ask assets ... of knight`: no kind the binding declares")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace("inform front_weak(F)", "inform front_lost(F)"));
    assert!(
        x.iter()
            .any(|m| m.contains("`inform front_lost`: no report of that name")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace(
        "margin force_ratio(situation(F), opponent, believed) against",
        "margin own_v(F) against",
    ));
    assert!(
        x.iter().any(|m| m.contains("a margin reads a metric")),
        "{x:?}"
    );
    let w = |t: &str| found(BINDING, t, Sev::Warning);
    let more = LOOPS.replace("option back:", "option b1: hold(self, at: F) authority own;\n               option b2: hold(self, at: F) authority own;\n               option back:");
    assert!(
        w(&more)
            .iter()
            .any(|m| m.contains("a proposal with 4 options, more than `proposal max` (3)")),
        "{:?}",
        w(&more)
    );
    let beyond = LOOPS.replace(
        "option back: hold(self, at: F) cost own_v(F) authority own;",
        "option back: plan hold(self, at: F) gain own_v(F) claims gold authority own;",
    );
    let bind = BINDING.replace("claim       slot;", "claim       slot, gold;");
    let ws = found(&bind, &beyond, Sev::Warning);
    assert!(
        ws.iter().any(|m| m.contains(
            "the option `back` is of `authority own` but claims beyond the form's own claims"
        )),
        "{ws:?}"
    );
    // A response outside the binding's subset is check 51's (here an action the subset lacks).
    let x = e(&LOOPS.replace(
        "option back: hold(self, at: F)",
        "option back: engage(self, F)",
    ));
    assert!(
        x.iter()
            .any(|m| m.contains("check 51: `engage` is a core action outside")),
        "{x:?}"
    );
    let x = e(&LOOPS.replace(
        "    record front every think keep toy.long_s max toy.n\n",
        "    record battle every think keep toy.long_s\n",
    ));
    assert!(
        x.iter()
            .any(|m| m.contains("`record battle`: no situation kind `battle`")),
        "{x:?}"
    );
}

/// A binding with no subset is the whole language: the library's kinds are in scope and every metric reads.
#[test]
fn without_a_subset_the_library_kinds_and_metrics_read() {
    let none = "binding open {\n  information hidden;\n  unit credits: value;\n  query things(): set(region), worth(region): 1;\n}\n";
    clean(none, "goal G1 \"x\"\n  scope    any\n  each     R in things()\n  when     control_share(situation(R), self) > 0 and some E in children(situation(R), encounter) : force(E, opponent, seen) > 0\n  score    0\n  wants    none\n  priority P2\n");
}
