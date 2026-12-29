//! Abilities, roles, defines and engagements in the parser, the checker and the compiler: each form read and checked,
//! and refused where it is used wrongly. Toy texts with their own parameters.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::check::Sev;
use super::compile::{Host, HostTable, Val, MILLI};
use super::tests_util::{self, not_asked, numbers, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        cells: distance, credits: value, hp: durability;
  level       easy, hard;
  mode        quiet, other;
  role        guard;
  claim       slot;
  command     station(group: group, at: region, lanes: 1), raise_flag;
  event       sighting(thing, at: region), alarm;
  enum        bearing { north, south };
  kind        thing: asset { worth: credits; near: bool; };
  kind        piece: asset;
  kind        rook: asset;
  kind        op: asset { priority: priority; };
  query       things(): set(region), worth_of(region): credits, threat(region, player, tier, within: s): credits,
              far(region): cells, near_set(): set(region), ops(): set(op), units_of(group): set(unit) \"the group's units\";
  fact        exposed(region);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_credits: number credits;
  param       toy.*_cells: number cells;
  param       toy.*.*_s: number s;
  attribute   speed: cells / s;
  removal     light;
  state       stunned \"cannot move or act\" { negative; lasts toy.stun_s; suppresses mobility, effector; removal light; shown; }
  state       veiled { positive; hidden; lasts until ended; }
  ability     blink \"a jump within reach\" { of piece; activation activated; by station; target location; reach max toy.blink_cells;
                cooldown toy.blink_s; effect set position(self) to target; shows in sight; }
  effector    bolt of piece;
  engagement  bolt \"weakest first\" { of piece; prefer (left(T), id(T)); keep none; skip left(T) = 0; lock toy.lock_s; pursue to reach; }
  mechanic    M1 \"a mechanic of the executor\" reads toy.keep_s affects command;
  trace       log1(region: region, why: reason) in act;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.ratio", 0.5),
        ("toy.keep_s", 12.0),
        ("toy.easy.keep_s", 2.0),
        ("toy.hard.keep_s", 3.0),
        ("toy.guard_credits", 7.0),
        ("toy.units", 2.0),
        ("toy.lanes", 3.0),
        ("toy.stun_s", 4.0),
        ("toy.blink_cells", 5.0),
        ("toy.blink_s", 6.0),
        ("toy.lock_s", 1.0),
        ("toy.window_s", 9.0),
    ])
}

fn precision(d: &binding::Dim, v: f64) -> i64 {
    if *d == binding::Dim::of("time") {
        (v * 20.0).round() as i64 * MILLI
    } else if *d == binding::Dim::of("value") {
        v.round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

static TABLE: HostTable = HostTable {
    queries: &[
        ("things", 0),
        ("worth_of", 1),
        ("threat", 2),
        ("far", 3),
        ("near_set", 4),
        ("ops", 5),
    ],
    fields: &[
        ("thing", "worth", 0),
        ("thing", "near", 1),
        ("op", "priority", 2),
    ],
    facts: &[("exposed", 0)],
    actions: &[("station", 0)],
    kinds: &["region", "player", "thing", "op"],
    events: &[("sighting", &["thing"], Some("region"))],
    precision,
    literal: precision,
};

/// A toy host: regions 3, 5, 9 with worth 10, 30, 20 and threat 4, 4, 0; `near_set()` is {3, 9}; operations 1 and 2
/// at P1 and P2; the player's level `level`.
struct Toy {
    level: Option<&'static str>,
}

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let r = args.first().and_then(Val::ent).unwrap_or(0);
        let set = |kind: u16, ids: &[i64]| {
            Val::Set(Arc::new(ids.iter().map(|&x| Val::Ent(kind, x)).collect()))
        };
        Ok(match id {
            0 => set(0, &[3, 5, 9]),
            1 => Val::Num(
                match r {
                    3 => 10,
                    5 => 30,
                    _ => 20,
                } * MILLI,
            ),
            2 => Val::Num(if r == 9 { 0 } else { 4 * MILLI }),
            4 => set(0, &[3, 9]),
            5 => set(3, &[1, 2]),
            _ => Val::Num(r * MILLI),
        })
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        Ok(match id {
            0 => Val::Num(9 * MILLI),
            2 => Val::Num(obj.ent().unwrap_or(0) * MILLI),
            _ => Val::Bool(true),
        })
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        100
    }
    fn level(&self) -> Option<&'static str> {
        self.level
    }
    /// The toy player is in the mode `quiet`, never `other`.
    fn scope(&self, name: &str) -> bool {
        name != "other"
    }
}

fn src(text: &str) -> Vec<Source> {
    two(BINDING, text)
}

fn verdicts_with(binding: &str, text: &str) -> Vec<Verdict> {
    let sets = [("the toy data".to_string(), params())];
    let s = two(binding, text);
    check_sources(
        &s,
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        },
    )
}

fn verdicts(text: &str) -> Vec<Verdict> {
    verdicts_with(BINDING, text)
}

fn findings(text: &str, sev: Sev) -> Vec<String> {
    tests_util::findings(&two(BINDING, text), params(), &TABLE, 1, sev)
}

#[track_caller]
fn has_error(text: &str, what: &str) {
    let e = findings(text, Sev::Error);
    assert!(
        e.iter().any(|m| m.contains(what)),
        "expected an error with `{what}` in {e:?}"
    );
}

#[track_caller]
fn has_warning(text: &str, what: &str) {
    let e = findings(text, Sev::Warning);
    assert!(
        e.iter().any(|m| m.contains(what)),
        "expected a warning with `{what}` in {e:?}"
    );
}

#[track_caller]
fn clean(text: &str) {
    tests_util::clean(&findings(text, Sev::Error));
}

fn compile(text: &str) -> Program {
    Program::compile(&src(text), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The toy binding's own declarations check clean: signatures, levels, a named enum, attributes, removal classes,
/// states, an ability, an effector and its engagement, a mechanic and a trace (and a description string).
#[test]
fn the_ability_binding_checks_clean() {
    let v = verdicts("");
    assert_eq!(v[0].errors(), 0, "{}", v[0]);
    // A name-only event is a warning (its arguments go unchecked).
    assert!(
        v[0].diags
            .iter()
            .any(|d| d.sev == Sev::Warning && d.msg.contains("`alarm` is declared by name only")),
        "{}",
        v[0]
    );
}

/// A define is read by a goal, typed, and lowered inline; cycles, a wrong type and a shadowing `where` are found.
#[test]
fn a_define_is_read_checked_and_run() {
    let text = "define rich(R: region): bool = worth_of(R) > toy.guard_credits\ndefine half: 1 = toy.ratio\n\ngoal G1 \"x\"\n  scope    any\n  each     R in things() : rich(R)\n  score    worth_of(R) * half\n  wants    none\n  priority P2\n";
    clean(text);
    let p = compile(text);
    let all = p.goals["G1"].instances(&Toy { level: None }).unwrap();
    // Worth 10, 30, 20 against 7: all rich; the score is worth x 0.5.
    assert_eq!(
        all.iter().map(|i| i.score).collect::<Vec<_>>(),
        vec![5 * MILLI, 15 * MILLI, 10 * MILLI]
    );
    has_error(
        "define a: 1 = b\ndefine b: 1 = a\n",
        "the defines form a cycle",
    );
    has_error(
        "define w: cells = toy.guard_credits\n",
        "distance against value",
    );
    has_warning("define half: 1 = toy.ratio\n\ngoal G1 \"x\"\n  scope any\n  where half = toy.ratio\n  score half\n  wants none\n  priority P2\n", "shadows the define");
    has_error("define surplus: 1 = toy.ratio\ndefine b(R: region): 1 = toy.ratio\n\ngoal G1 \"x\"\n  scope any\n  score b(toy.ratio, toy.ratio)\n  wants none\n  priority P2\n", "takes 1 arguments, given 2");
}

/// A `role` form declares a role and what may hold it; its fill's kinds must be declared, and a want of a kind it does
/// not take is dead.
#[test]
fn a_role_form_declares_a_role_and_its_fill() {
    let role = "role scouts \"x\"\n  fill     piece\n  max      toy.units\n  yields   margin 0\n\n";
    clean(&format!("{role}goal G1 \"x\"\n  scope any\n  score 0\n  wants scouts: toy.units piece\n  priority P2\n"));
    has_warning(&format!("{role}goal G1 \"x\"\n  scope any\n  score 0\n  wants scouts: toy.units rook\n  priority P2\n"), "the want is dead");
    has_error(
        "role scouts \"x\"\n  fill     knight\n",
        "the kind `knight` is not declared",
    );
    has_error("role scouts \"x\"\n  max      toy.units\n", "needs `fill`");
}

/// No form reads a trace; a trace with a query's name is refused; a mechanic reads existing keys only.
#[test]
fn a_trace_is_never_read_and_a_mechanic_reads_existing_keys() {
    has_error("goal G1 \"x\"\n  scope any\n  when log1(toy.ratio)\n  score 0\n  wants none\n  priority P2\n", "is a trace of the OODAA record");
    let b = BINDING.replace("trace       log1(", "trace       far(");
    let e: Vec<String> = verdicts_with(&b, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter().any(|m| m.contains("has the name of a query")),
        "{e:?}"
    );
    let b = BINDING.replace("reads toy.keep_s", "reads toy.missing_s");
    let e: Vec<String> = verdicts_with(&b, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter()
            .any(|m| m.contains("the mechanic M1 reads `toy.missing_s`")),
        "{e:?}"
    );
}

/// A reaction binds its event's arguments by the binding's signature; a mismatch with the executor's is an error; an
/// event the binding types differently from the reaction's use is found.
#[test]
fn event_signatures_type_a_reaction() {
    clean("reaction exposure\n  on sighting(T) at R\n  when T.near and T.worth >= toy.guard_credits\n  do mark exposed(R) for toy.keep_s\n  priority P2\n");
    has_error("reaction exposure\n  on sighting(T, U) at R\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "has 1 arguments, given 2");
    has_warning(
        "reaction exposure\n  on alarm(T)\n  do mark exposed(T) for toy.keep_s\n  priority P2\n",
        "has no signature in the binding",
    );
    let b = BINDING.replace(
        "sighting(thing, at: region)",
        "sighting(region, at: region)",
    );
    let e: Vec<String> = verdicts_with(&b, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter()
            .any(|m| m.contains("the executor's `sighting` takes (thing, at: region)")),
        "{e:?}"
    );
}

/// A refusal binds the refused action's arguments by the command's signature; a `fix` sets one argument of a declared
/// command and never adds, retargets or leaves its domain.
#[test]
fn refusals_bind_arguments_and_fix_sets_one() {
    clean("constraint C1 \"x\"\n  scope any\n  refuse station(at: R) where worth_of(R) > toy.guard_credits\n  priority P1\n");
    has_error("constraint C1 \"x\"\n  scope any\n  refuse station(at: R) where R > toy.guard_credits\n  priority P1\n", "must be a number");
    has_error(
        "constraint C1 \"x\"\n  scope any\n  refuse station(spot: R)\n  priority P1\n",
        "`station` has no argument `spot`",
    );
    has_error(
        "constraint C1 \"x\"\n  scope any\n  refuse raise_flag(at: R)\n  priority P1\n",
        "without its signature",
    );
    let fix = "constraint C2 \"x\"\n  scope any\n  fix station(G, at: R, lanes: _) where worth_of(R) > toy.guard_credits to lanes: toy.lanes\n  priority P0\n";
    clean(fix);
    has_error(
        "constraint C2 \"x\"\n  scope any\n  fix station(G) to speed: toy.lanes\n  priority P0\n",
        "has no argument `speed`",
    );
    has_error(
        "constraint C2 \"x\"\n  scope any\n  fix fly(G) to lanes: toy.lanes\n  priority P0\n",
        "a fix never adds an action",
    );
    has_error(
        "constraint C2 \"x\"\n  scope any\n  fix station(G) to lanes: station(G)\n  priority P0\n",
        "is an action",
    );
    has_error(
        "constraint C2 \"x\"\n  scope any\n  fix station(G) to at: toy.lanes\n  priority P0\n",
        "would retarget",
    );
    has_error("constraint C2 \"x\"\n  scope any\n  fix station(G) to lanes: toy.guard_credits\n  priority P0\n", "the fixed `lanes`");
    has_warning("constraint C2 \"x\"\n  scope any\n  fix station(G) to lanes: toy.lanes\n  fix station(G) to lanes: toy.units\n  priority P0\n", "a second `fix`");
    // A command call's labels are checked against its signature.
    has_error(
        "rule R1 \"x\"\n  scope any\n  priority P2\n  do station(group, spot: toy.ratio)\n",
        "has no argument `spot`",
    );
}

/// A rule runs (`scope`, `where`, `when`, `do` with repeated `for` and guarded `if` / `otherwise`
/// actions; its claims are the runtime's), an enum value is a value, and a top-level define is called by the host.
#[test]
fn a_rule_runs_with_guarded_and_repeated_actions_and_a_define_is_called_by_the_host() {
    use super::compile::Effect;
    let text = "define rich(R: region): bool = worth_of(R) > toy.guard_credits + toy.guard_credits\n\
                define bearing_differs: bool = north != south\n\n\
                rule R1 \"x\"\n  scope    any\n  priority P2\n  where    T = toy.ratio\n  when     T > 0\n\
                \x20 do       station(at: R) for R in things() if rich(R)\n           station(at: R, lanes: toy.lanes) for R in near_set()\n  claims   slot\n\n\
                rule R2 \"x\"\n  scope    any\n  priority P2\n  do       station(at: R) for R in things() if worth_of(R) > toy.guard_credits * toy.lanes * toy.lanes\n           station(lanes: toy.lanes) otherwise\n  claims   slot\n\n\
                rule R3 \"x\"\n  scope    any\n  priority P2\n  when     toy.ratio > toy.lanes\n  do       station(lanes: toy.lanes)\n  claims   slot\n\n\
                rule R4 \"x\"\n  scope    quiet, other\n  priority P2\n  do       station(lanes: toy.lanes)\n  claims   slot\n";
    clean(text);
    let p = compile(text);
    let toy = Toy { level: None };
    let at = |e: &[Effect]| -> Vec<i64> {
        e.iter()
            .filter_map(|x| {
                if let Effect::Call { args, .. } = x {
                    args.iter()
                        .find(|a| a.0.as_deref() == Some("at"))
                        .and_then(|a| a.1.ent())
                } else {
                    None
                }
            })
            .collect()
    };
    // Worth 10, 30, 20 against 14: regions 5 and 9 rich; then near_set's 3 and 9 with their lanes.
    let e = p.rules["R1"].fire(&toy).unwrap().expect("R1 fires");
    assert_eq!(at(&e), vec![5, 9, 3, 9]);
    assert!(
        matches!(&e[2], Effect::Call { args, .. } if args.iter().any(|a| a.0.as_deref() == Some("lanes") && a.1 == Val::Num(3 * MILLI)))
    );
    // Nothing worth more than 63, so `otherwise` gives its one action.
    let e = p.rules["R2"].fire(&toy).unwrap().expect("R2 fires");
    assert_eq!(e.len(), 1);
    assert!(at(&e).is_empty());
    // Its `when` fails; R4: a scope word fails (the toy host holds `quiet` only).
    assert_eq!(p.rules["R3"].fire(&toy).unwrap(), None);
    assert_eq!(p.rules["R4"].fire(&toy).unwrap(), None);
    // The defines, called by the host: `rich` per region, `bearing_differs` with an enum's values.
    assert_eq!(p.defines["rich"].arity(), 1);
    let rich: Vec<Val> = [3, 5, 9]
        .iter()
        .map(|&r| p.defines["rich"].call(&toy, &[Val::Ent(0, r)]).unwrap())
        .collect();
    assert_eq!(
        rich,
        vec![Val::Bool(false), Val::Bool(true), Val::Bool(true)]
    );
    assert_eq!(
        p.defines["bearing_differs"].call(&toy, &[]).unwrap(),
        Val::Bool(true)
    );
    // An enum value is the binding's enum name's index (`north`, `south` among the toy's enum names).
    let d = "define n: bool = north = north\n";
    let p = compile(d);
    assert_eq!(p.defines["n"].call(&toy, &[]).unwrap(), Val::Bool(true));
}

/// Membership and set literals type and run; a named enum's values.
#[test]
fn membership_and_set_literals() {
    let text = "goal G1 \"x\"\n  scope    any\n  each     R in things() : R in near_set()\n  where    B = argmin over X in things() of threat(X, self, remembered)\n  when     R not in {B}\n  score    worth_of(R)\n  wants    none\n  priority P2\n";
    clean(text);
    let p = compile(text);
    let keys: Vec<Val> = p.goals["G1"]
        .instances(&Toy { level: None })
        .unwrap()
        .into_iter()
        .map(|i| i.key)
        .collect();
    // near_set() is {3, 9}; 9 has no threat, so it is B and left out.
    assert_eq!(keys, vec![Val::Ent(0, 3)]);
    has_error("goal G1 \"x\"\n  scope any\n  each R in things() : R in worth_of(R)\n  score 0\n  wants none\n  priority P2\n", "needs a set");
    has_error("goal G1 \"x\"\n  scope any\n  each R in things() : R in {R, toy.units}\n  score 0\n  wants none\n  priority P2\n", "of one sort");
    clean("goal G1 \"x\"\n  scope any\n  each D in values(bearing) : D in {north}\n  score 0\n  wants none\n  priority P2\n");
    has_error("goal G1 \"x\"\n  scope any\n  each D in values(colour)\n  score 0\n  wants none\n  priority P2\n", "names an enum");
}

/// `section.level.key` is checked for every declared level and reads the player's level at run time.
#[test]
fn a_level_key_reads_the_players_level() {
    let text = "reaction exposure\n  on sighting(T) at R\n  do mark exposed(R) for toy.level.keep_s\n  priority P2\n";
    clean(text);
    let p = compile(text);
    let ticks = |level| match p.reactions["exposure"]
        .fire(&Toy { level }, &[Val::Ent(2, 1)], Some(Val::Ent(0, 5)))
        .unwrap()
        .unwrap()[0]
        .clone()
    {
        compile::Effect::Mark { ticks, .. } => ticks,
        e => panic!("{e:?}"),
    };
    assert_eq!((ticks(Some("easy")), ticks(Some("hard"))), (2 * 20, 3 * 20));
    has_error("reaction exposure\n  on sighting(T) at R\n  do mark exposed(R) for toy.level.stun_s\n  priority P2\n", "the level `easy` has no `toy.easy.stun_s`");
    let b = BINDING.replace("level       easy, hard;", "");
    let e: Vec<String> = verdicts_with(&b, text)
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter()
            .any(|m| m.contains("the binding declares no levels")),
        "{e:?}"
    );
}

/// `priority as O` takes the priority of the instance's operation; it needs an `each` name whose kind carries one.
#[test]
fn priority_as_takes_the_operations_priority() {
    let text = "goal G1 \"x\"\n  scope    any\n  each     O in ops()\n  score    0\n  wants    none\n  priority as O\n";
    clean(text);
    let p = compile(text);
    let prios: Vec<u8> = p.goals["G1"]
        .instances(&Toy { level: None })
        .unwrap()
        .into_iter()
        .map(|i| i.priority)
        .collect();
    assert_eq!(prios, vec![1, 2]);
    has_error("goal G1 \"x\"\n  scope any\n  each R in things()\n  score 0\n  wants none\n  priority as X\n", "is not an instance's `each` name");
    has_error("goal G1 \"x\"\n  scope any\n  each R in things()\n  score 0\n  wants none\n  priority as R\n", "carries no priority");
    has_error(
        "rule R1 \"x\"\n  scope any\n  priority as O\n  do station(group)\n",
        "not one of a rule form",
    );
}

/// A loop with parameters binds them, and so does a form placed in it; `spawn` and `sub` give its arguments.
#[test]
fn loops_take_parameters() {
    let tactic = "tactic cover(F: region) \"x\"\n  scope any\n  cycle toy.keep_s\n  observe\n    w = worth_of(F)\n  orient\n    attend a: self weak at F when w > toy.guard_credits\n  decide\n    plan hold(self, at: F) gain w\n  act\n    station(self, at: F)\n  assess\n    continue while w > 0\n\n";
    clean(tactic);
    clean(&format!("{tactic}goal G1 \"x\"\n  scope any\n  in cover\n  score worth_of(F)\n  wants none\n  priority P2\n"));
    has_error(&format!("{tactic}goal G1 \"x\"\n  scope any\n  score 0\n  wants none\n  sub cover\n  priority P2\n"), "the loop `cover` takes 1 arguments, given 0");
    clean(&format!("{tactic}goal G1 \"x\"\n  scope any\n  each R in things()\n  score 0\n  wants none\n  sub cover(R)\n  priority P2\n"));
    has_error(&format!("{tactic}campaign C \"x\"\n  scope any\n  cycle toy.keep_s\n  orient\n    attend a: self weak at self when 0 > 1\n  decide\n    plan hold(self) gain 0\n  act\n    station(self)\n  assess\n    continue while 0 > 1\n  spawn tactic cover(toy.ratio, toy.ratio)\n"), "takes 1 arguments, given 2");
    has_error("rule air_intercept (P1, loop air_operations):\n  scope any\n  priority P1\n  do station(group)\n", "one heading form");
}

/// Abilities and states are declared and read; a wrong use, an undeclared state, a hidden state read with a tier and a
/// toggled ability without `by` are found.
#[test]
fn abilities_and_states() {
    let ok = "goal G1 \"x\"\n  scope any\n  each R in things()\n  when ready(group, blink) and not has(group, stunned)\n  score 0\n  wants guard: toy.units piece\n  do use(guard, blink, at: R)\n  claims units(guard), charge(guard, blink)\n  priority P2\n";
    clean(ok);
    has_warning(
        &ok.replace("ready(group, blink) and ", ""),
        "a `use` with no `ready`",
    );
    has_error(
        &ok.replace("at: R", "on: R"),
        "the ability's target is another sort",
    );
    has_error(
        &ok.replace("use(guard, blink", "use(guard, leap"),
        "`use` of `leap`: no ability",
    );
    has_error(
        &ok.replace("has(group, stunned)", "has(group, frozen)"),
        "`has` of `frozen`: no state",
    );
    has_error(
        &ok.replace("has(group, stunned)", "has(group, veiled, seen)"),
        "is a hidden state",
    );
    has_error(
        &ok.replace("use(guard, blink, at: R)", "toggle(guard, blink, on)"),
        "the ability is not toggled",
    );
    let bad = BINDING
        .replace("activation activated; by station;", "activation toggled;")
        .replace("of piece; activation", "of knight; activation");
    let e: Vec<String> = verdicts_with(&bad, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter().any(|m| m.contains("it needs `by` a command")),
        "{e:?}"
    );
    assert!(
        e.iter()
            .any(|m| m.contains("the kind `knight` is not declared")),
        "{e:?}"
    );
    let bad = BINDING.replace("reach max toy.blink_cells", "reach max toy.blink_s");
    let e: Vec<String> = verdicts_with(&bad, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter().any(|m| m.contains("a reach must be in distance")),
        "{e:?}"
    );
    let bad = BINDING.replace("suppresses mobility, effector", "suppresses flying");
    let e: Vec<String> = verdicts_with(&bad, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(e.iter().any(|m| m.contains("suppresses `flying`")), "{e:?}");
}

/// `give by` binds the unit handed out; `standoff` is an action; an engagement's `prefer` ends with `id(T)` and its
/// `lock` is a time parameter; a want bounded by `left(E)` needs an end.
#[test]
fn focus_standoff_and_engagements() {
    let ff = "goal FF1 \"x\"\n  scope any\n  each R in things()\n  score worth_of(R)\n  wants guard: until rate(guard, R) * toy.window_s >= left(R) of piece\n  give by far(R) if far(R) <= far(R)\n  do standoff(guard, R)\n  until left(R) = 0\n  claims units(guard)\n  priority P2\n";
    clean(ff);
    has_warning(
        &ff.replace("  until left(R) = 0\n", ""),
        "the instance outlives its target",
    );
    let bad = BINDING
        .replace("prefer (left(T), id(T))", "prefer (id(T), left(T))")
        .replace("lock toy.lock_s", "lock 1");
    let e: Vec<String> = verdicts_with(&bad, "")
        .iter()
        .flat_map(|v| v.diags.iter().map(|d| d.msg.clone()))
        .collect();
    assert!(
        e.iter().any(|m| m.contains("must end with `id(T)`")),
        "{e:?}"
    );
    assert!(
        e.iter().any(|m| m.contains("a `lock` must be a parameter")),
        "{e:?}"
    );
}

/// The library's `breaks` and `required_force` need the binding's frontage queries; check 50 warns on a defended place
/// engaged without a gate on `arriving_value` or `breaks`.
#[test]
fn frontage_reads_and_check_50() {
    let go = "goal BP1 \"x\"\n  scope any\n  each R in things()\n  when breaks(group, R, opponent, toy.window_s)\n  score 0\n  wants none\n  do engage(group, R)\n  priority P2\n";
    has_error(
        go,
        "the library's `breaks` needs what the binding does not declare",
    );
    let with_f = BINDING.replace("units_of(group): set(unit)", "units_of(group): set(unit), defender_multiplier(region, player): 1, ratio_bar(region, player): 1, frontage(region): cells");
    let errs = |b: &str, t: &str| -> Vec<String> {
        verdicts_with(b, t)
            .iter()
            .flat_map(|v| {
                v.diags
                    .iter()
                    .filter(|d| d.sev == Sev::Error)
                    .map(|d| d.msg.clone())
            })
            .collect()
    };
    assert_eq!(errs(&with_f, go), Vec::<String>::new());
    let feed = "goal BP2 \"x\"\n  scope any\n  each R in things()\n  when defender_multiplier(R, opponent) > 1 and frontage(R) > toy.blink_cells\n  score 0\n  wants none\n  do engage(group, R)\n  priority P2\n";
    let warns: Vec<String> = verdicts_with(&with_f, feed)
        .iter()
        .flat_map(|v| {
            v.diags
                .iter()
                .filter(|d| d.sev == Sev::Warning)
                .map(|d| d.msg.clone())
        })
        .collect();
    assert!(
        warns
            .iter()
            .any(|m| m.contains("a possible piecemeal feed")),
        "{warns:?}"
    );
    let gated = feed.replace(
        "when defender_multiplier",
        "when arriving_value(group, R, toy.window_s) > 0 and defender_multiplier",
    );
    let warns: Vec<String> = verdicts_with(&with_f, &gated)
        .iter()
        .flat_map(|v| {
            v.diags
                .iter()
                .filter(|d| d.sev == Sev::Warning)
                .map(|d| d.msg.clone())
        })
        .collect();
    assert!(!warns.iter().any(|m| m.contains("piecemeal")), "{warns:?}");
}

/// An ability in a layout binding reads as in braces; tabs are an error; a clause written twice is an error; `group of`
/// needs a `units(...)` claim.
#[test]
fn layout_tabs_clauses_and_group_of() {
    let layout = "binding toy\n  unit cells: distance\n  kind piece: asset\n  command station(group: group)\n  param toy.*_cells: number cells\n  ability blink \"a jump\"\n    of         piece\n    activation activated\n    by         station\n    reach      max toy.blink_cells\n";
    let braces = "binding toy { unit cells: distance; kind piece: asset; command station(group: group); param toy.*_cells: number cells; ability blink \"a jump\" { of piece; activation activated; by station; reach max toy.blink_cells; } }\n";
    let read = |t: &str| {
        let s = [Source {
            path: "b".into(),
            text: t.into(),
            first_line: 1,
        }];
        let f = parse_all(&s).remove(0).form.expect("parses");
        let b = binding::Binding::from_forms(std::iter::once(&f));
        let a = &b.abilities["blink"].0;
        (
            a.of.clone(),
            a.by.clone(),
            a.reach
                .as_ref()
                .map(|r| format!("{:?}", r.1).split("line").next().map(String::from)),
        )
    };
    assert_eq!(read(layout), read(braces));
    has_error(
        "goal G1 \"x\"\n\tscope any\n  score 0\n  wants none\n  priority P2\n",
        "a tab",
    );
    has_error("goal G1 \"x\"\n  scope any\n  score 0\n  wants none\n  claims slot\n  claims slot\n  priority P2\n", "`claims` written twice");
    has_error(
        "rule R1 \"x\"\n  scope any\n  priority P2\n  do station(group of toy.units piece)\n",
        "no `units(...)` claim",
    );
    clean("rule R1 \"x\"\n  scope any\n  priority P2\n  do station(group of toy.units piece)\n  claims units(guard)\n");
}

/// Critical orders: `critical part, ... [if C]` marks which of a form's orders are critical: the parts are
/// the binding's `enum order_part`; a goal's `if` qualifies its `start` per instance; refused with an undeclared part, an
/// `if` without `start` or outside a goal, written twice, or in a form that gives no orders.
#[test]
fn critical_marks_a_forms_orders_by_the_bindings_parts() {
    let b = BINDING.replace(
        "enum        bearing { north, south };",
        "enum        bearing { north, south };\n  enum        order_part { start, end };",
    );
    let errs = |t: &str| -> Vec<String> {
        verdicts_with(&b, t)
            .iter()
            .flat_map(|v| {
                v.diags
                    .iter()
                    .filter(|d| d.sev == Sev::Error)
                    .map(|d| d.msg.clone())
            })
            .collect()
    };
    let goal = "goal G1 \"x\"\n  scope    any\n  each     R in things()\n  score    worth_of(R)\n  wants    none\n  critical start, end if R in near_set()\n  priority P1\n";
    let rule = "rule R1 \"x\"\n  scope    any\n  priority P1\n  critical end\n  do       station(lanes: toy.lanes)\n";
    assert_eq!(errs(goal), Vec::<String>::new());
    assert_eq!(errs(rule), Vec::<String>::new());
    let s = vec![
        Source {
            path: "binding.tacl".into(),
            text: b.clone(),
            first_line: 1,
        },
        Source {
            path: "rules.tacl".into(),
            text: format!("{goal}\n{rule}"),
            first_line: 1,
        },
    ];
    let p = Program::compile(&s, &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        p.goals["G1"].critical,
        vec!["start".to_string(), "end".to_string()]
    );
    assert_eq!(p.rules["R1"].critical, vec!["end".to_string()]);
    // Regions 3, 5, 9; `near_set()` is {3, 9}: the start is critical there only.
    let all = p.goals["G1"].instances(&Toy { level: None }).unwrap();
    assert_eq!(
        all.iter()
            .map(|i| (i.key.ent().unwrap(), i.critical_start))
            .collect::<Vec<_>>(),
        vec![(3, true), (5, false), (9, true)]
    );
    let has = |t: &str, what: &str| {
        let e = errs(t);
        assert!(
            e.iter().any(|m| m.contains(what)),
            "expected an error with `{what}` in {e:?}"
        );
    };
    has(
        &goal.replace("critical start, end if", "critical start, sideways if"),
        "has no `sideways`",
    );
    has(
        &goal.replace("critical start, end if", "critical end if"),
        "qualifies the `start`",
    );
    has(
        &rule.replace("critical end", "critical start if toy.ratio > 0"),
        "needs a goal's instance",
    );
    has(
        &rule.replace("critical end", "critical end\n  critical start"),
        "`critical` written twice",
    );
    has("constraint C1 \"x\"\n  scope    any\n  refuse   station(lanes: L)\n  critical start\n  priority P1\n", "not one of a constraint form");
    // Without the binding's enum no part is known.
    let plain: Vec<String> = verdicts(rule)
        .iter()
        .flat_map(|v| {
            v.diags
                .iter()
                .filter(|d| d.sev == Sev::Error)
                .map(|d| d.msg.clone())
        })
        .collect();
    assert!(
        plain.iter().any(|m| m.contains("has no `end`")),
        "{plain:?}"
    );
}
