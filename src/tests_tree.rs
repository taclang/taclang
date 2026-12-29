//! The loop tree read from the texts (`tree.rs`): `serves` as a list, `runs`, `wakes on`, a root goal's scope word, the
//! lowering a runtime reads (what it refuses), and the loop set's checks (9, 10, 11, 15, `runs`). Toy texts with their
//! own parameters.

use std::collections::BTreeMap;

use super::check::Sev;
use super::compile::{HostTable, Val};
use super::tests_util::{self, files, milli, not_asked, numbers};
use super::tree::SpawnFor;
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  mode        calm, busy;
  event       alarm(region), shout(region);
  query       zones(player): set(region), done(player): bool;
  param       toy.*;
  param       toy.*_s: number s;
}
";

/// A root with its goals by scope word, a standing campaign that ends by its `continue while`, and one per zone with
/// its tactic.
const TREE: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.slow_s
  goals
    win: calm
    grow: any
  weights  {}
  wakes    on alarm
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    campaign start for self
  spawn    campaign zone for zones(self)

campaign start \"ends when done\"
  scope    any
  cycle    toy.fast_s
  serves   grow, win
  runs     a.first, b
  orient   {}
  decide   {}
  act      {}
  assess
    continue while not done(self)

campaign zone(Z: region) \"one per zone\"
  scope    any
  cycle    toy.fast_s
  serves   win, grow
  wakes    on alarm, shout
  runs     rest
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    tactic watch_zone(Z)

tactic watch_zone(Z: region) \"under its zone\"
  scope    any
  cycle    toy.fastest_s
  serves   win
  orient   {}
  decide   {}
  act      {}
  assess   {}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.slow_s", 10.0),
        ("toy.fast_s", 2.0),
        ("toy.fastest_s", 1.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[("zones", 0), ("done", 1)],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["region", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

fn sources(text: &str) -> Vec<Source> {
    files(&[("binding.tacl", BINDING), ("loops.tacl", text)])
}

fn found(text: &str, sev: Sev) -> Vec<String> {
    tests_util::findings(&sources(text), params(), &TABLE, 1, sev)
}

#[track_caller]
fn has(text: &str, sev: Sev, what: &str) {
    tests_util::has(&found(text, sev), what);
}

/// The host of the toy: `done(self)` as given.
struct Done(bool);

impl compile::Host for Done {
    fn query(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        match id {
            1 => Ok(Val::Bool(self.0)),
            _ => Err("no".into()),
        }
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("no".into())
    }
    fn fact(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Err("no".into())
    }
    not_asked!(now, instance);
}

#[test]
fn the_tree_lowers_with_its_goals_spawns_wakes_records_and_continue() {
    assert!(
        found(TREE, Sev::Error).is_empty(),
        "{:?}",
        found(TREE, Sev::Error)
    );
    assert!(
        found(TREE, Sev::Warning).is_empty(),
        "{:?}",
        found(TREE, Sev::Warning)
    );
    let p =
        Program::compile(&sources(TREE), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let t = p.tree.as_ref().expect("a root: a tree");
    assert_eq!(
        t.loops.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["top", "start", "zone", "watch_zone"],
        "the root first, then what its spawns reach"
    );
    let root = t.root();
    assert_eq!(
        root.goals,
        vec![
            ("win".to_string(), "calm".to_string()),
            ("grow".to_string(), "any".to_string())
        ]
    );
    assert_eq!(
        (root.cycle.as_str(), root.wakes.clone()),
        ("toy.slow_s", vec!["alarm".to_string()])
    );
    assert_eq!(
        root.spawns
            .iter()
            .map(|s| (s.name.as_str(), s.how.clone()))
            .collect::<Vec<_>>(),
        [
            ("start", SpawnFor::Once),
            ("zone", SpawnFor::Each("zones".into()))
        ]
    );
    let start = t.get("start").unwrap();
    assert_eq!(
        (start.serves.clone(), start.runs.clone()),
        (
            vec!["grow".to_string(), "win".to_string()],
            vec!["a.first".to_string(), "b".to_string()]
        )
    );
    let alive = start.alive.as_ref().expect("its continue while");
    assert_eq!(
        (alive.call(&Done(false), &[]), alive.call(&Done(true), &[])),
        (Ok(Val::Bool(true)), Ok(Val::Bool(false)))
    );
    let zone = t.get("zone").unwrap();
    assert_eq!(
        (
            zone.params.len(),
            zone.runs.clone(),
            zone.wakes.len(),
            zone.alive.is_none()
        ),
        (1, vec!["rest".to_string()], 2, true)
    );
    assert_eq!(zone.spawns[0].how, SpawnFor::Params(vec!["Z".into()]));
    // Braces read the same as the layout.
    let braces = "campaign start \"ends when done\" {\n  scope any; cycle toy.fast_s; serves grow, win; runs a.first, b;\n  orient {} decide {} act {}\n  assess { continue while not done(self); }\n}\n";
    let with = TREE.replace(
        TREE[TREE.find("campaign start \"").unwrap()..TREE.find("campaign zone(").unwrap()]
            .trim_end(),
        braces.trim_end(),
    );
    let q =
        Program::compile(&sources(&with), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let s2 = q.tree.as_ref().unwrap().get("start").unwrap();
    assert_eq!(
        (s2.serves.clone(), s2.runs.clone(), s2.alive.is_some()),
        (start.serves.clone(), start.runs.clone(), true)
    );
    // No root: no tree, the loops only checked.
    let none = Program::compile(
        &sources(&TREE[TREE.find("campaign start \"").unwrap()..]),
        &params(),
        &TABLE,
        1,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(none.tree.is_none() && none.not_executable.iter().any(|n| n.0 == "start"));
}

#[test]
fn the_runtime_refuses_what_it_does_not_run_and_says_why() {
    let refused = |text: &str| {
        Program::compile(&sources(text), &params(), &TABLE, 1)
            .err()
            .unwrap_or_default()
            .join("\n")
    };
    assert!(refused(&TREE.replace("campaign start \"ends when done\"\n  scope    any\n  cycle    toy.fast_s\n  serves   grow, win\n  runs     a.first, b\n  orient   {}", "campaign start \"ends when done\"\n  scope    any\n  cycle    toy.fast_s\n  serves   grow, win\n  runs     a.first, b\n  orient\n    attend a: self weak at self when done(self)")).contains("a loop's `orient` items have no compiled form"));
    // (An abort lowers into the loop's outcomes; a second `continue while` is refused.)
    let p = Program::compile(
        &sources(&TREE.replace(
            "    continue while not done(self)",
            "    abort when done(self)",
        )),
        &params(),
        &TABLE,
        1,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(p
        .tree
        .as_ref()
        .and_then(|t| t.get("start"))
        .and_then(|l| l.outcomes.as_ref())
        .is_some_and(|o| o.aborts.len() == 1));
    assert!(refused(&TREE.replace(
        "    continue while not done(self)",
        "    continue while not done(self)\n    continue while done(self)"
    ))
    .contains("one `continue while C` per loop"));
    assert!(refused(&TREE.replace(
        "  assess   {}\n  spawn    campaign start",
        "  assess\n    continue while done(self)\n  spawn    campaign start"
    ))
    .contains("the root lives as long as its player"));
    assert!(refused(&TREE.replace(
        "campaign zone(Z: region) \"one per zone\"\n  scope    any",
        "campaign zone(Z: region) \"one per zone\"\n  scope    busy"
    ))
    .contains("the runtime reads a loop's scope `any` only"));
    assert!(
        refused(&TREE.replace("  weights  {}", "  weights\n    land: 1"))
            .contains("value weights have no compiled form")
    );
}

#[test]
fn the_loop_set_checks_roots_orphans_slow_children_goals_records_and_wakes() {
    has(&format!("{TREE}\nstrategy second \"x\"\n  scope any\n  cycle toy.slow_s\n  goals\n    win: any\n  weights {{}}\n  orient {{}}\n  decide {{}}\n  act {{}}\n  assess {{}}\n"), Sev::Error, "check 10: 2 root strategies in the loaded texts");
    has(
        &TREE.replace("  cycle    toy.fastest_s", "  cycle    toy.slow_s"),
        Sev::Error,
        "check 15: `watch_zone` (cycle 10 s, the toy data) is slower than its caller `zone` (2 s)",
    );
    has(
        &TREE.replace("  serves   win\n", "  serves   glory\n"),
        Sev::Error,
        "check 11: `serves glory`: no goal of the root `top` (its goals: win, grow)",
    );
    has(
        &TREE.replace("  runs     rest", "  runs     rest, b"),
        Sev::Error,
        "`b` runs in `start` and in `zone`: a record belongs to one loop",
    );
    has(
        &TREE.replace("  spawn    campaign start for self\n", ""),
        Sev::Warning,
        "check 11: `start` is spawned by no loop of the root `top`'s tree: it does not run",
    );
    has(
        &TREE
            .replace("  spawn    campaign start for self\n", "")
            .replace("    continue while not done(self)", "")
            .replace("  assess\n", "  assess   {}\n"),
        Sev::Warning,
        "check 9: an executable loop whose assess has no criteria and that no loop spawns",
    );
    has(
        &TREE.replace("wakes    on alarm, shout", "wakes    on alarm, whistle"),
        Sev::Error,
        "`wakes on whistle`: the event `whistle` is not declared by the binding",
    );
    has(
        &TREE.replace("    win: calm", "    win: stormy"),
        Sev::Error,
        "the scope `stormy` is not declared by the binding",
    );
}

// ------------------------------------------------------------------ loops per element

/// A toy with fronts and pieces: `fronts(self)` gives fronts 1-3, `near(F)` the piece 10 x F.
const KEYED_BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  kind        piece: asset;
  kind        front: position;
  command     go(unit: piece, to: front);
  query       fronts(player): set(front), near(front): set(piece);
  param       toy.*;
  param       toy.*_s: number s;
}
";

/// A root that spawns a tactic per front; a rule and a goal placed in it read its parameter `F`; a rule in no loop.
const KEYED: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.slow_s
  goals
    hold: any
  weights  {}
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    tactic hold_front for fronts(self)

tactic hold_front(F: front) \"one per front\"
  scope    any
  cycle    toy.fast_s
  serves   hold
  orient   {}
  decide   {}
  act      {}
  assess
    continue while F in fronts(self)

rule push \"the pieces near its front go to it\"
  scope    any
  in       hold_front
  do       go(unit: P, to: F) for P in near(F)
  priority P2

goal guard \"one piece guards its front\"
  scope    any
  in       hold_front
  score    1
  wants    main_group: 1 piece
  do       go(unit: P, to: F) for P in main_group
  priority P2

rule idle \"in no loop: the pieces near each front go to it\"
  scope    any
  each     G in fronts(self)
  do       go(unit: P, to: G) for P in near(G)
  priority P3
";

static KEYED_TABLE: HostTable = HostTable {
    queries: &[("fronts", 0), ("near", 1)],
    fields: &[],
    facts: &[],
    actions: &[("go", 0)],
    kinds: &["piece", "front", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

fn keyed_sources(text: &str) -> Vec<Source> {
    vec![
        Source {
            path: "binding.tacl".into(),
            text: KEYED_BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "loops.tacl".into(),
            text: text.into(),
            first_line: 1,
        },
    ]
}

fn keyed_errors(text: &str) -> Vec<String> {
    let sets = [("the toy data".to_string(), params())];
    check_sources(
        &keyed_sources(text),
        &CheckEnv {
            params: &sets,
            host: &KEYED_TABLE,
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
    .collect()
}

fn keyed_program(text: &str) -> Program {
    assert_eq!(keyed_errors(text), Vec::<String>::new());
    Program::compile(&keyed_sources(text), &params(), &KEYED_TABLE, 1)
        .unwrap_or_else(|e| panic!("{e:?}"))
}

/// Fronts 1-3; the piece near front F is 10 x F.
struct Fronts;

impl compile::Host for Fronts {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        match id {
            0 => Ok(Val::Set(std::sync::Arc::new(
                (1..=3).map(|i| Val::Ent(1, i)).collect(),
            ))),
            1 => Ok(match args.first() {
                Some(Val::Ent(1, f)) => Val::Set(std::sync::Arc::new(vec![Val::Ent(0, 10 * f)])),
                _ => Val::Set(std::sync::Arc::new(Vec::new())),
            }),
            _ => Err("no".into()),
        }
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("no".into())
    }
    fn fact(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Err("no".into())
    }
    not_asked!(now, instance);
}

/// The calls' (unit, to) pairs of a list of effects.
fn gos(fx: &[compile::Effect]) -> Vec<(Val, Val)> {
    fx.iter()
        .map(|e| match e {
            compile::Effect::Call { args, .. } => (args[0].1.clone(), args[1].1.clone()),
            other => panic!("a call, not {other:?}"),
        })
        .collect()
}

/// A form placed `in L` reads L's parameters: the rule and the goal `in hold_front` compile, and with front 3's value
/// they give front 3's orders; with no value the parameter is none and the rule gives no order; a rule in no loop just
/// fires.
#[test]
fn a_form_placed_in_a_keyed_loop_reads_its_parameter() {
    let p = keyed_program(KEYED);
    let push = &p.rules["push"];
    assert_eq!(push.in_loop.as_deref(), Some("hold_front"));
    let f3 = Val::Ent(1, 3);
    let fx = push
        .fire_in(&Fronts, std::slice::from_ref(&f3))
        .unwrap()
        .expect("it fires");
    assert_eq!(gos(&fx), [(Val::Ent(0, 30), f3.clone())]);
    let firings = push.firings_in(&Fronts, std::slice::from_ref(&f3)).unwrap();
    assert_eq!(firings.len(), 1);
    assert_eq!(gos(&firings[0].effects), [(Val::Ent(0, 30), f3.clone())]);
    // Front 1's instance gives front 1's orders: the value is the instance's, not the form's.
    let fx1 = push
        .fire_in(&Fronts, &[Val::Ent(1, 1)])
        .unwrap()
        .expect("it fires");
    assert_eq!(gos(&fx1), [(Val::Ent(0, 10), Val::Ent(1, 1))]);
    // Without the instance's value `F` is none: `near(none)` is empty, no order.
    assert_eq!(push.fire(&Fronts).unwrap().map(|f| gos(&f)), Some(vec![]));
    let guard = &p.goals["guard"];
    assert_eq!(guard.in_loop.as_deref(), Some("hold_front"));
    let insts = guard
        .instances_in(&Fronts, std::slice::from_ref(&f3))
        .unwrap();
    assert_eq!(insts.len(), 1);
    // The instance keeps the loop's value among its own: its `do` with the units granted orders to front 3.
    assert_eq!(insts[0].binds.last(), Some(&("F".to_string(), f3.clone())));
    let fx = guard
        .effects_with(
            &Fronts,
            &insts[0],
            &[(
                "main_group".into(),
                Val::Set(std::sync::Arc::new(vec![Val::Ent(0, 7)])),
            )],
        )
        .unwrap();
    assert_eq!(gos(&fx), [(Val::Ent(0, 7), f3)]);
    // A rule in no loop: each front, its piece.
    let idle = &p.rules["idle"];
    assert_eq!(idle.in_loop, None);
    assert_eq!(
        gos(&idle.fire(&Fronts).unwrap().expect("it fires")),
        (1..=3)
            .map(|i| (Val::Ent(0, 10 * i), Val::Ent(1, i)))
            .collect::<Vec<_>>()
    );
}

/// `spawn tactic hold_front for fronts(self)` keeps its set as a function the runtime calls; a text query works as the
/// set too.
#[test]
fn a_keyed_spawns_set_lowers_to_a_function_of_the_player() {
    let fronts = Val::Set(std::sync::Arc::new(
        (1..=3).map(|i| Val::Ent(1, i)).collect(),
    ));
    let p = keyed_program(KEYED);
    let s = &p.tree.as_ref().unwrap().root().spawns[0];
    assert_eq!(s.how, SpawnFor::Each("fronts".into()));
    assert_eq!(s.set_error, None);
    assert_eq!(
        s.set.as_ref().expect("its set").call(&Fronts),
        Ok(fronts.clone())
    );
    // A text query of the player as the set.
    let text = KEYED
        .replace(
            "spawn    tactic hold_front for fronts(self)",
            "spawn    tactic hold_front for held_fronts(self)",
        )
        .replace(
            "tactic hold_front(F: front)",
            "query held_fronts(P: player): set(front) = {F in fronts(P) : F != none}\n\ntactic hold_front(F: front)",
        );
    let q = keyed_program(&text);
    let s = &q.tree.as_ref().unwrap().root().spawns[0];
    assert_eq!(s.how, SpawnFor::Each("held_fronts".into()));
    assert_eq!(s.set.as_ref().expect("its set").call(&Fronts), Ok(fronts));
    // A `for self` spawn has no set.
    let p0 = Program::compile(&sources(TREE), &params(), &TABLE, 1).unwrap();
    assert!(p0.tree.as_ref().unwrap().root().spawns[0].set.is_none());
}

/// One form, one loop: a form placed `in hold_front` and named by the root's `runs` is refused, and the error names
/// both loops.
#[test]
fn a_form_in_one_loop_named_by_anothers_runs_is_refused() {
    let text = KEYED.replace(
        "  weights  {}\n  orient   {}",
        "  weights  {}\n  runs     push\n  orient   {}",
    );
    let e = keyed_errors(&text);
    assert!(
        e.iter().any(|m| m.contains(
            "`push` is placed `in hold_front` and runs in `top`: a form belongs to one loop"
        )),
        "{e:?}"
    );
    // Its own loop's `runs` naming it is no conflict.
    let own = KEYED.replace(
        "  serves   hold\n  orient   {}",
        "  serves   hold\n  runs     push\n  orient   {}",
    );
    assert!(
        !keyed_errors(&own)
            .iter()
            .any(|m| m.contains("a form belongs to one loop")),
        "{:?}",
        keyed_errors(&own)
    );
}
