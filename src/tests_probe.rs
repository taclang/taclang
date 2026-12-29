//! `probe.rs`: a program compiled under `Probing` decides what it decides without, and the record of an evaluation
//! names the condition that failed. Toy texts with their own parameters.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use super::check::Sev;
use super::compile::{Host, HostTable, Val, MILLI};
use super::probe::{ProbeHost, Probing};
use super::tests_util::{milli, not_asked, numbers};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  unit        cells: distance, credits: value;
  kind        piece: asset { worth: credits; };
  kind        spot: position;
  command     go(unit: piece, to: spot);
  query       spots(): set(spot), pieces(): set(piece), worth_of(piece): credits;
  param       toy.*;
  param       toy.*_credits: number credits;
}
";

const TEXTS: &str = "define over(X: credits): bool = X > toy.low_credits

query arm: credits =
    toy.high_credits   if count(spots()) > toy.n
    toy.low_credits    if count(pieces()) > 0
    toy.high_credits   otherwise

rule abc \"a, b and c\"
  scope    any
  when     count(spots()) > 0 and count(pieces()) < toy.n and over(toy.high_credits)
  do       go(unit: first(pieces()), to: first(spots()))
  priority P2

rule send \"the worthy pieces that are not too worthy\"
  scope    any
  when     count(pieces()) > 0
  do       go(unit: U, to: first(spots())) for U in {U in pieces() : worth_of(U) > toy.low_credits} if worth_of(U) < toy.high_credits
  priority P2
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.n", 2.0),
        ("toy.low_credits", 50.0),
        ("toy.high_credits", 60.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[("spots", 0), ("pieces", 1), ("worth_of", 2)],
    fields: &[("piece", "worth", 0)],
    facts: &[],
    actions: &[("go", 0)],
    kinds: &["piece", "spot", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// Pieces 1..=10 worth 10 x their id; one spot.
struct Toy;

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => Val::Set(Arc::new(vec![Val::Ent(1, 7)])),
            1 => Val::Set(Arc::new((1..=10).map(|i| Val::Ent(0, i)).collect())),
            _ => Val::Num(10 * args.first().and_then(Val::ent).unwrap_or(0) * MILLI),
        })
    }
    fn field(&self, obj: &Val, _: u16) -> Result<Val, String> {
        Ok(Val::Num(10 * obj.ent().unwrap_or(0) * MILLI))
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        1
    }
}

fn program(probing: bool) -> Program {
    let src = vec![
        Source {
            path: "binding.tacl".into(),
            text: BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "probe.tacl".into(),
            text: TEXTS.into(),
            first_line: 1,
        },
    ];
    let sets = [("the toy data".to_string(), params())];
    let errors: Vec<String> = check_sources(
        &src,
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        },
    )
    .iter()
    .flat_map(|v| {
        v.diags
            .iter()
            .filter(|d| d.sev == Sev::Error)
            .map(|d| format!("{}: {}", d.line, d.msg))
    })
    .collect();
    assert_eq!(errors, Vec::<String>::new());
    let _probing = Probing::begin(probing);
    Program::compile(&src, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn show(v: &Val) -> Value {
    match v {
        Val::Num(n) => (*n as f64 / MILLI as f64).into(),
        Val::Bool(b) => (*b).into(),
        Val::Ent(_, i) => (*i).into(),
        Val::Tuple(xs) => xs.iter().map(show).collect(),
        Val::Set(xs) => xs.iter().map(show).collect(),
        Val::None => Value::Null,
    }
}

/// Every node of a tree (elements themselves are none).
fn all<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    if v.get("i").is_some() {
        out.push(v);
    }
    for c in v.get("c").and_then(Value::as_array).into_iter().flatten() {
        all(c, out);
    }
}

fn nodes(v: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    all(v, &mut out);
    out
}

fn by_id(tree: &Value, i: u32) -> &Value {
    nodes(tree)
        .into_iter()
        .find(|n| n["i"] == i)
        .unwrap_or_else(|| panic!("no node {i} in {tree}"))
}

/// The elements kept under a node: their values.
fn elements(node: &Value) -> Vec<i64> {
    node["c"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("of"))
        .filter_map(Value::as_i64)
        .collect()
}

#[test]
fn a_probed_program_decides_the_same_and_names_the_failing_condition_and_the_arm() {
    let (plain, probed) = (program(false), program(true));
    let h = ProbeHost::new(&Toy, Vec::new());
    let decided = plain.rules["abc"].fire(&Toy);
    assert_eq!(decided, Ok(None));
    assert_eq!(probed.rules["abc"].fire(&Toy), decided);
    assert_eq!(probed.rules["abc"].fire(&h), decided);
    let r = h.tree().form_record("abc", &show);
    assert_eq!(r.first.len(), 1, "{}", r.tree);
    let failed = by_id(&r.tree, r.first[0]);
    assert_eq!(failed["text"], "count(pieces()) < toy.n", "{}", r.tree);
    assert_eq!(failed["v"], false);
    // (the third condition is not read, as without a probe)
    assert!(
        !nodes(&r.tree).iter().any(|n| n["name"] == "over"),
        "{}",
        r.tree
    );

    let h = ProbeHost::new(&Toy, Vec::new());
    let value = plain.defines["arm"].call(&Toy, &[]);
    assert_eq!(value, Ok(Val::Num(50 * MILLI)));
    assert_eq!(probed.defines["arm"].call(&h, &[]), value);
    let r = h.tree().part_record("arm", false, &show);
    assert_eq!(r.tree["k"], "arms", "{}", r.tree);
    assert_eq!(r.tree["arm"], 2, "{}", r.tree);
    let then: Vec<_> = nodes(&r.tree)
        .into_iter()
        .filter(|n| n["as"] == "then")
        .collect();
    assert_eq!(then.len(), 1, "{}", r.tree);
    assert_eq!(then[0]["text"], "toy.low_credits");
}

#[test]
fn a_for_over_ten_keeps_the_asked_element_whole_and_counts_the_others() {
    let (plain, probed) = (program(false), program(true));
    let h = ProbeHost::new(&Toy, vec![Val::Ent(0, 9)]);
    let decided = plain.rules["send"].fire(&Toy);
    assert_eq!(probed.rules["send"].fire(&Toy), decided);
    assert_eq!(probed.rules["send"].fire(&h), decided);
    assert!(h.tree().focus_seen());
    let r = h.tree().form_record("send", &show);
    let filter = nodes(&r.tree)
        .into_iter()
        .find(|n| n["k"] == "filter")
        .expect("the filter");
    // Five of ten fall out (worth 50 or less): the first three kept, and the asked one, which holds.
    assert_eq!(
        (&filter["n"], &filter["true"], &filter["false"]),
        (&10.into(), &5.into(), &5.into()),
        "{}",
        r.tree
    );
    assert_eq!(elements(filter), [1, 2, 3, 9]);
    let fails = filter["fails"].as_object().expect("fails");
    assert_eq!(fails.values().collect::<Vec<_>>(), [&Value::from(5)]);
    let failing: u32 = fails.keys().next().unwrap().parse().unwrap();
    assert_eq!(
        by_id(&r.tree, failing)["text"],
        "worth_of(U) > toy.low_credits"
    );

    let action = nodes(&r.tree)
        .into_iter()
        .find(|n| {
            n["label"]
                .as_str()
                .is_some_and(|l| l.starts_with("do line"))
        })
        .expect("the action");
    // All five that pass fail the guard: the first three kept, and the asked one (the fourth of them).
    assert_eq!(
        (&action["n"], &action["false"]),
        (&5.into(), &5.into()),
        "{}",
        r.tree
    );
    assert_eq!(elements(action), [6, 7, 8, 9]);
    assert_eq!(r.first.len(), 1, "{}", r.tree);
    let failed = by_id(&r.tree, r.first[0]);
    assert_eq!(
        failed["text"], "worth_of(U) < toy.high_credits",
        "{}",
        r.tree
    );
    // (a call's argument is marked)
    assert!(nodes(&r.tree)
        .iter()
        .any(|n| n["as"] == "arg" && n["p"] == 0));
}
