//! The forms that make texts compact: `each` on a rule (one firing per binder tuple), a form's switch (`enabled by`) and
//! `override` with `super`. The toy binding, its texts and its numbers are these tests' own.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::check::Sev;
use super::compile::{Effect, Host, HostTable, Val, MILLI};
use super::tests_util::{self, milli, not_asked, numbers, source};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information perfect;
  unit        credits: value;
  kind        piece: asset { worth: credits; busy: bool; };
  query       pieces(): set(piece);
  fact        chosen(piece);
  param       toy.*;
  param       toy.*_credits: number credits;
  param       toy.*_s: number s;
}
";

const PIECE: u16 = 0;

static TABLE: HostTable = HostTable {
    queries: &[("pieces", 0)],
    fields: &[("piece", "worth", 0), ("piece", "busy", 1)],
    facts: &[("chosen", 0)],
    actions: &[],
    kinds: &["piece", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// Pieces 1-5, worth 10 credits per id; the even ones busy.
struct Toy;

impl Host for Toy {
    fn query(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Ok(Val::Set(Arc::new(
            (1..=5).map(|i| Val::Ent(PIECE, i)).collect(),
        )))
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        let Val::Ent(PIECE, i) = obj else {
            return Err(format!("no piece: {obj:?}"));
        };
        Ok(match id {
            0 => Val::Num(i * 10 * MILLI),
            _ => Val::Bool(i % 2 == 0),
        })
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        7
    }
}

fn params(on: f64) -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.bar_credits", 30.0),
        ("toy.keep_s", 5.0),
        ("toy.switch", on),
    ])
}

fn sources(texts: &[&str]) -> Vec<Source> {
    let mut v = vec![source("toy.tacl", BINDING)];
    v.extend(
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| source(format!("t{i}.tacl"), t)),
    );
    v
}

fn program(texts: &[&str], on: f64) -> Program {
    Program::compile(&sources(texts), &params(on), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

fn errors(texts: &[&str]) -> Vec<String> {
    tests_util::findings(&sources(texts), params(1.0), &TABLE, 1, Sev::Error)
}

const EACH_RULE: &str = "rule pick_rich \"every piece worth the bar is chosen\"
  scope    any
  each     P in pieces() : P.worth >= toy.bar_credits
  where    W = P.worth
  when     W > 0
  do       mark chosen(P) for toy.keep_s
  priority P2
";

fn marked(effects: &[Effect]) -> Vec<Val> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Mark { args, .. } => args.first().cloned(),
            _ => None,
        })
        .collect()
}

#[test]
fn a_rule_with_each_fires_once_per_binder_tuple_in_the_sets_order() {
    let p = program(&[EACH_RULE], 1.0);
    let r = &p.rules["pick_rich"];
    assert!(r.has_each());
    let f = r.firings(&Toy).expect("firings");
    let keys: Vec<Val> = f.iter().map(|x| x.key.clone()).collect();
    assert_eq!(
        keys,
        vec![Val::Ent(PIECE, 3), Val::Ent(PIECE, 4), Val::Ent(PIECE, 5)]
    );
    assert!(f.iter().all(|x| x.effects.len() == 1));
    assert_eq!(f[0].binds[0], ("P".to_string(), Val::Ent(PIECE, 3)));
    // `fire` gives every firing's effects in the tuples' order.
    let all = r.fire(&Toy).expect("fire").expect("fired");
    assert_eq!(marked(&all), keys);
}

#[test]
fn a_switch_turns_a_form_off_at_0_and_on_above_it() {
    let text = EACH_RULE.replace(
        "  scope    any\n",
        "  scope    any\n  enabled  by toy.switch\n",
    );
    let on = program(&[&text], 1.0);
    assert_eq!(on.rules["pick_rich"].firings(&Toy).expect("on").len(), 3);
    let off = program(&[&text], 0.0);
    assert!(off.rules["pick_rich"]
        .firings(&Toy)
        .expect("off")
        .is_empty());
    assert_eq!(off.rules["pick_rich"].fire(&Toy).expect("off"), None);
    // A switch is a parameter, never a condition.
    let bad = EACH_RULE.replace(
        "  scope    any\n",
        "  scope    any\n  enabled  by toy.switch > 0\n",
    );
    assert!(
        errors(&[&bad])
            .iter()
            .any(|m| m.contains("`enabled by` names a parameter")),
        "{:?}",
        errors(&[&bad])
    );
}

const BASE: &str = "query ready(P: piece): bool = P.worth >= toy.bar_credits\n";

#[test]
fn an_override_replaces_a_query_and_reads_the_replaced_one_as_super() {
    let p = program(
        &[
            BASE,
            "override query ready(P: piece): bool = super(P) and not P.busy\n",
        ],
        1.0,
    );
    let ready = &p.defines["ready"];
    assert_eq!(
        ready.call(&Toy, &[Val::Ent(PIECE, 3)]).expect("3"),
        Val::Bool(true)
    );
    assert_eq!(
        ready.call(&Toy, &[Val::Ent(PIECE, 4)]).expect("4"),
        Val::Bool(false)
    );
    assert_eq!(
        ready.call(&Toy, &[Val::Ent(PIECE, 2)]).expect("2"),
        Val::Bool(false)
    );
    assert_eq!(
        p.defines[&super_name("ready")]
            .call(&Toy, &[Val::Ent(PIECE, 4)])
            .expect("base"),
        Val::Bool(true)
    );
    // A define without parameters reads the replaced one as `super`, in any file order.
    let q = program(
        &[
            "override define rich_bar: bool = super and toy.bar_credits > 0\n",
            "define rich_bar: bool = toy.keep_s > 0\n",
        ],
        1.0,
    );
    assert_eq!(
        q.defines["rich_bar"].call(&Toy, &[]).expect("define"),
        Val::Bool(true)
    );
}

#[test]
fn an_override_without_a_base_twice_or_of_another_type_is_refused() {
    let none = errors(&["override query ready(P: piece): bool = super(P)\n"]);
    assert!(
        none.iter()
            .any(|m| m.contains("no query or define of that name")),
        "{none:?}"
    );
    let twice = errors(&[
        BASE,
        "override query ready(P: piece): bool = super(P)\n",
        "override query ready(P: piece): bool = not super(P)\n",
    ]);
    assert!(
        twice.iter().any(|m| m.contains("overridden twice")),
        "{twice:?}"
    );
    let other = errors(&[BASE, "override query ready(P: piece): credits = P.worth\n"]);
    assert!(
        other
            .iter()
            .any(|m| m.contains("another parameter list or result type")),
        "{other:?}"
    );
    let stray = errors(&["query lone(P: piece): bool = super(P)\n"]);
    assert!(
        stray.iter().any(|m| m.contains("overrides nothing")),
        "{stray:?}"
    );
    let rule = errors(&[
        "override rule r \"x\"\n  scope any\n  do mark chosen(P) for toy.keep_s\n  priority P2\n",
    ]);
    assert!(
        rule.iter()
            .any(|m| m.contains("replaces a query or a define")),
        "{rule:?}"
    );
}

// ---------------------------------------------------------------- claims on single units

const CLAIM_BINDING: &str = "binding toy {
  time        steps 50 ms;
  information perfect;
  unit        credits: value;
  kind        piece: asset { worth: credits; busy: bool; };
  query       pieces(): set(piece);
  fact        chosen(piece);
  enum        holder { keeper };
  command     claim_unit(unit: piece, as: enum, hold: s);
  param       toy.*;
  param       toy.*_credits: number credits;
  param       toy.*_s: number s;
}
";

static CLAIM_TABLE: HostTable = HostTable {
    queries: &[("pieces", 0)],
    fields: &[("piece", "worth", 0), ("piece", "busy", 1)],
    facts: &[("chosen", 0)],
    actions: &[("claim_unit", 0)],
    kinds: &["piece", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

const CLAIM_RULE: &str = "rule keep_rich \"every piece worth the bar is the keeper's\"
  scope    any
  each     P in pieces() : P.worth >= toy.bar_credits
  claims   unit(P, as: keeper, hold: toy.keep_s)
  do       mark chosen(P) for toy.keep_s
  priority P2
";

#[test]
fn a_claim_on_a_single_unit_is_the_bindings_claim_command_before_the_do() {
    let srcs = vec![
        Source {
            path: "toy.tacl".into(),
            text: CLAIM_BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "t0.tacl".into(),
            text: CLAIM_RULE.into(),
            first_line: 1,
        },
    ];
    let sets = [("the toy data".to_string(), params(1.0))];
    let env = CheckEnv {
        params: &sets,
        host: &CLAIM_TABLE,
        acting_max: 1,
    };
    let errs: Vec<String> = check_sources(&srcs, &env)
        .iter()
        .flat_map(|v| {
            v.diags
                .iter()
                .filter(|d| d.sev == Sev::Error)
                .map(|d| d.msg.clone())
        })
        .collect();
    assert!(errs.is_empty(), "{errs:?}");
    let p =
        Program::compile(&srcs, &params(1.0), &CLAIM_TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let f = p.rules["keep_rich"].firings(&Toy).expect("firings");
    assert_eq!(f.len(), 3);
    // Each firing: the claim of its piece first (labelled `unit`, its tag and its hold as written), then the `do`.
    for x in &f {
        match &x.effects[..] {
            [Effect::Call { name, args, .. }, Effect::Mark { .. }] => {
                assert_eq!(name, "claim_unit");
                assert_eq!(args[0], (Some("unit".to_string()), x.key.clone()));
                assert_eq!(args[1].0.as_deref(), Some("as"));
                assert_eq!(args[2], (Some("hold".to_string()), Val::Num(5 * MILLI)));
            }
            other => panic!("the claim, then the mark: {other:?}"),
        }
    }
    // A binding without the command: the claim is refused by the checker.
    let missing = errors(&["rule r \"x\"\n  scope any\n  each P in pieces()\n  claims unit(P)\n  do mark chosen(P) for toy.keep_s\n  priority P2\n"]);
    assert!(
        missing
            .iter()
            .any(|m| m.contains("needs the binding's command `claim_unit`")),
        "{missing:?}"
    );
}
