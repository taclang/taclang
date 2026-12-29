//! The allocation's clauses in the compiler (`Goal::give_by`, `until_holds`, `effects_with`, `max_units`, `pick`,
//! `switch_margin`, `inertia`): a host hands out units with them. Toy texts with their own parameters.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::check::Sev;
use super::compile::{Effect, Host, HostTable, Val, MILLI, UNTIL_COUNT};
use super::tests_util::{self, files, milli, not_asked, numbers};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  unit        cells: distance, credits: value;
  kind        piece: asset { worth: credits; };
  kind        spot: position;
  command     go(unit: piece, to: spot);
  query       spots(): set(spot), dist(piece, spot): cells, worth_of(piece): credits, need(spot): credits;
  param       toy.*;
  param       toy.*_credits: number credits;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.n", 2.0),
        ("toy.margin", 3.0),
        ("toy.pick", 1.0),
        ("toy.ratio", 2.0),
        ("toy.low_credits", 10.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[("spots", 0), ("dist", 1), ("worth_of", 2), ("need", 3)],
    fields: &[("piece", "worth", 0)],
    facts: &[],
    actions: &[("go", 0)],
    kinds: &["piece", "spot", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// Pieces 1..=5 worth 10 x their id, standing at their id; spots 10 (needs 25) and 20 (needs 100).
struct Toy;

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let n = |i: usize| args.get(i).and_then(Val::ent).unwrap_or(0);
        Ok(match id {
            0 => Val::Set(Arc::new(vec![Val::Ent(1, 10), Val::Ent(1, 20)])),
            1 => Val::Num((n(1) - n(0)).abs() * MILLI),
            2 => Val::Num(10 * n(0) * MILLI),
            _ => Val::Num(if n(0) == 10 { 25 } else { 100 } * MILLI),
        })
    }
    fn field(&self, obj: &Val, _: u16) -> Result<Val, String> {
        Ok(Val::Num(10 * obj.ent().unwrap_or(0) * MILLI))
    }
    not_asked!(fact, now, instance);
}

fn src(text: &str) -> Vec<Source> {
    files(&[("binding.tacl", BINDING), ("goals.tacl", text)])
}

fn errors(text: &str) -> Vec<String> {
    tests_util::findings(&src(text), params(), &TABLE, 1, Sev::Error)
}

fn compile(text: &str) -> Program {
    assert_eq!(errors(text), Vec::<String>::new());
    Program::compile(&src(text), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn pieces(ids: &[i64]) -> Val {
    Val::Set(Arc::new(ids.iter().map(|&i| Val::Ent(0, i)).collect()))
}

const SEND: &str = "define value(G: group): credits = sum over P in G of worth_of(P)

goal send \"pieces to each spot until they are worth twice its need\"
  scope    any
  each     S in spots()
  score    need(S)
  wants    main_group: until value(main_group) >= need(S) * toy.ratio of piece
  give by  dist(U, S) if worth_of(U) > toy.low_credits
  max      toy.n
  pick     toy.pick
  switch margin toy.margin
  inertia  toy.margin
  do       go(unit: P, to: S) for P in main_group
  priority P2
";

/// `give by` with `U` the unit handed out (of the wanted kind: `dist(U, S)` reads a piece), its `if`; `until` with
/// the role bound to the units assigned; `max`, `pick`, `switch margin`, `inertia`; the `do` with the units granted.
#[test]
fn the_allocation_s_clauses_run_for_the_host() {
    let p = compile(SEND);
    let g = &p.goals["send"];
    assert!(g.allocates() && g.has_give_by() && !g.min_wants());
    let insts = g.instances(&Toy).expect("instances");
    assert_eq!(insts.len(), 2);
    let i10 = &insts[0];
    assert_eq!(
        i10.wants,
        [("main_group".to_string(), "piece".to_string(), UNTIL_COUNT)]
    );
    // The key: distance from the spot; piece 1 (worth 10) is left out by the `if`.
    assert_eq!(g.give_by(&Toy, i10, &Val::Ent(0, 3)), Ok(Some(7 * MILLI)));
    assert_eq!(g.give_by(&Toy, i10, &Val::Ent(0, 1)), Ok(None));
    // Spot 10 needs 25, twice 50: pieces 2 and 3 (50) are enough, piece 2 alone (20) is not.
    assert_eq!(
        g.until_holds(&Toy, i10, "main_group", &pieces(&[2])),
        Ok(Some(false))
    );
    assert_eq!(
        g.until_holds(&Toy, i10, "main_group", &pieces(&[2, 3])),
        Ok(Some(true))
    );
    assert_eq!(
        g.until_holds(&Toy, i10, "other", &pieces(&[2, 3])),
        Ok(None)
    );
    assert_eq!(g.max_units(&Toy, i10), Ok(Some(2)));
    assert_eq!(g.pick(&Toy, i10), Ok(Some(1)));
    assert_eq!(g.switch_margin(&Toy, i10), Ok(Some(3 * MILLI)));
    assert_eq!(g.inertia(&Toy, i10), Ok(Some(3 * MILLI)));
    // The instance's own effects have the role none: no unit to order; with the units granted, one call each.
    assert!(i10.effects.is_empty());
    let fx = g
        .effects_with(&Toy, i10, &[("main_group".into(), pieces(&[2, 3]))])
        .expect("effects");
    let units: Vec<Val> = fx
        .iter()
        .map(|e| match e {
            Effect::Call { args, .. } => args[0].1.clone(),
            other => panic!("a call, not {other:?}"),
        })
        .collect();
    assert_eq!(units, [Val::Ent(0, 2), Val::Ent(0, 3)]);
}

/// A goal with no allocation clause gives the defaults; `min wants` is all or nothing.
#[test]
fn without_the_clauses_the_defaults() {
    let text = "goal two \"two pieces to each spot\"\n  scope    any\n  each     S in spots()\n  score    0\n  wants    main_group: toy.n piece\n  min      wants\n  do       go(unit: main_group, to: S)\n  priority P2\n";
    let p = compile(text);
    let g = &p.goals["two"];
    let i = &g.instances(&Toy).expect("instances")[0];
    assert!(g.allocates() && g.min_wants() && !g.has_give_by());
    assert_eq!(i.min, 2);
    assert_eq!(g.give_by(&Toy, i, &Val::Ent(0, 1)), Ok(Some(0)));
    assert_eq!(g.max_units(&Toy, i), Ok(None));
    assert_eq!(g.until_holds(&Toy, i, "main_group", &pieces(&[])), Ok(None));
    // `group` is every unit granted.
    let fx = g
        .effects_with(&Toy, i, &[("main_group".into(), pieces(&[4, 5]))])
        .expect("effects");
    assert!(matches!(&fx[0], Effect::Call { args, .. } if args[0].1 == pieces(&[4, 5])));
    // A goal that wants nothing hands out nothing.
    let none = compile("goal idle \"x\"\n  scope    any\n  each     S in spots()\n  score    0\n  wants    none\n  priority P4\n");
    assert!(!none.goals["idle"].allocates());
}

/// `U` takes the wanted kind only where every want names the same kind of the binding; otherwise it stays a `unit`,
/// which a query of a declared kind does not take.
#[test]
fn give_by_s_unit_is_of_the_wanted_kind() {
    let bad = SEND.replace("of piece", "of any");
    assert!(
        errors(&bad).iter().any(|e| e.contains("dist")),
        "{:?}",
        errors(&bad)
    );
}
