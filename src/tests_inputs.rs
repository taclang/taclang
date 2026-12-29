//! The decision-input log (`inputs.rs`): a rule's named reads with their values, kept once each in the order they
//! started, the depth, the binding's queries only where the form reads them itself, the cap, and no change to what the
//! rule decides. The toy binding, its texts and its numbers are the tests' own.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::compile::{Host, HostTable, Val, MILLI};
use super::inputs::{Input, InputHost, InputKind, InputLog};
use super::tests_util::{not_asked, numbers};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        cells: distance, credits: value;
  kind        thing: asset;
  query       things(): set(region), worth_of(region): credits, far(region): cells;
  command     station;
  fact        exposed(region);
  param       toy.*;
  param       toy.*_credits: number credits;
}
";

/// The rule `go`: its `when` reads a define (which reads a text query), a text query as an argument of a binding query
/// and of a fact, and a text query with an argument; its `do` reads `best` again.
const TEXT: &str = "query rich: set(region) = {R in things() : worth_of(R) >= toy.bar_credits}
query top_worth: credits = sum over R in rich of worth_of(R)
query best: region = argmax over X in things() of worth_of(X)
query doubled(R: region): credits = worth_of(R) * toy.factor
define ready: bool = count(rich) >= toy.needed

rule go \"x\"
  scope    any
  when     ready and far(best) > 0 and not exposed(best) and top_worth >= doubled(best)
  do       station(best)
  priority P1

rule stay \"x\"
  scope    any
  when     not ready or exposed(best)
  do       station(best)
  priority P1
";

/// The tests' own numbers: the bar 7 credits (all three regions are rich), a factor of 2, two rich regions needed.
fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.bar_credits", 7.0),
        ("toy.factor", 2.0),
        ("toy.needed", 2.0),
    ])
}

fn precision(d: &binding::Dim, v: f64) -> i64 {
    if *d == binding::Dim::of("value") {
        v.round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

static TABLE: HostTable = HostTable {
    queries: &[("things", 0), ("worth_of", 1), ("far", 2)],
    fields: &[],
    facts: &[("exposed", 0)],
    actions: &[("station", 0)],
    kinds: &["region", "player", "thing"],
    events: &[],
    precision,
    literal: precision,
};

/// Regions 3, 5, 9 worth 10, 30, 20 credits; `far(R)` is R cells; region 9 is exposed.
struct Toy;

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let r = args.first().and_then(Val::ent).unwrap_or(0);
        Ok(match id {
            0 => Val::Set(Arc::new(
                [3, 5, 9].iter().map(|&r| Val::Ent(0, r)).collect(),
            )),
            1 => Val::Num(
                match r {
                    3 => 10,
                    5 => 30,
                    _ => 20,
                } * MILLI,
            ),
            _ => Val::Num(r * MILLI),
        })
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("no fields".into())
    }
    fn fact(&self, _: u16, args: &[Val]) -> Result<Val, String> {
        Ok(Val::Bool(args.first() == Some(&Val::Ent(0, 9))))
    }
    fn now(&self) -> i64 {
        40
    }
    not_asked!(instance);
}

fn program() -> Program {
    let src = vec![
        Source {
            path: "binding.tacl".into(),
            text: BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "rules.tacl".into(),
            text: TEXT.into(),
            first_line: 1,
        },
    ];
    Program::compile(&src, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn input(kind: InputKind, name: &str, args: Vec<Val>, value: Val, depth: u32) -> Input {
    Input {
        kind,
        name: name.into(),
        args,
        value: Some(value),
        depth,
    }
}

#[test]
fn vignette_inputs_a_rule_logs_each_named_read_once_with_its_value_and_depth() {
    let p = program();
    let log = InputLog::new(16, 3);
    let fired = p.rules["go"]
        .fire(&InputHost {
            inner: &Toy,
            log: &log,
        })
        .unwrap();
    assert!(
        fired.is_some(),
        "go fires: 3 rich, region 5 far 5, not exposed, 60 >= 60"
    );
    let (kept, more) = log.take();
    let region = |r| Val::Ent(0, r);
    let rich = Val::Set(Arc::new(vec![region(3), region(5), region(9)]));
    assert_eq!(
        kept,
        vec![
            // `ready` is computed where it is read; inside it, `rich` (and the binding's `things`, not logged there).
            input(InputKind::Define, "ready", vec![], Val::Bool(true), 0),
            input(InputKind::Query, "rich", vec![], rich, 1),
            // `best` as the argument of the binding's `far`, which the rule reads itself.
            input(InputKind::Query, "best", vec![], region(5), 0),
            input(
                InputKind::Binding,
                "far",
                vec![region(5)],
                Val::Num(5 * MILLI),
                0
            ),
            input(
                InputKind::Fact,
                "exposed",
                vec![region(5)],
                Val::Bool(false),
                0
            ),
            // `top_worth` reads `rich` again (kept once) and the binding's `worth_of` inside it (not logged).
            input(
                InputKind::Query,
                "top_worth",
                vec![],
                Val::Num(60 * MILLI),
                0
            ),
            input(
                InputKind::Query,
                "doubled",
                vec![region(5)],
                Val::Num(60 * MILLI),
                0
            ),
        ]
    );
    assert_eq!(more, 0);
    // `take` empties the log.
    assert_eq!(log.take(), (Vec::new(), 0));
}

#[test]
fn vignette_inputs_a_short_circuit_reads_only_what_decided_and_the_cap_counts_the_rest() {
    let p = program();
    // `stay`: `not ready` is false, so `exposed(best)` decides (false): held.
    let log = InputLog::new(16, 3);
    let held = p.rules["stay"]
        .fire(&InputHost {
            inner: &Toy,
            log: &log,
        })
        .unwrap();
    assert_eq!(held, None);
    let (kept, _) = log.take();
    let names: Vec<(&str, &str)> = kept.iter().map(|i| (i.kind.word(), &*i.name)).collect();
    assert_eq!(
        names,
        [
            ("define", "ready"),
            ("query", "rich"),
            ("query", "best"),
            ("fact", "exposed")
        ]
    );
    // A cap of three keeps the first three distinct reads of `go` and counts the four others.
    let log = InputLog::new(3, 3);
    p.rules["go"]
        .fire(&InputHost {
            inner: &Toy,
            log: &log,
        })
        .unwrap();
    let (kept, more) = log.take();
    assert_eq!(kept.len(), 3);
    assert_eq!(more, 4);
    // A depth of 0 keeps only what `go` reads itself: `rich` sits inside `ready`.
    let log = InputLog::new(16, 0);
    p.rules["go"]
        .fire(&InputHost {
            inner: &Toy,
            log: &log,
        })
        .unwrap();
    let (kept, more) = log.take();
    let names: Vec<&str> = kept.iter().map(|i| &*i.name).collect();
    assert_eq!(
        names,
        ["ready", "best", "far", "exposed", "top_worth", "doubled"]
    );
    assert_eq!(more, 0);
}

#[test]
fn vignette_inputs_the_log_changes_no_decision() {
    let p = program();
    for rule in ["go", "stay"] {
        let log = InputLog::new(2, 3);
        let with = p.rules[rule]
            .fire(&InputHost {
                inner: &Toy,
                log: &log,
            })
            .unwrap();
        assert_eq!(with, p.rules[rule].fire(&Toy).unwrap(), "{rule}");
    }
    // Without a log nothing is noted (the host's default).
    assert!(Toy.inputs().is_none());
}
