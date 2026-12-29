//! Ladders and movement in the parser and the checker: the binding's subset and check 51, the movement patterns'
//! arguments, the `ladder` clause and check 52, the patterns' preconditions (check 53), and the reads
//! `threat(..., by: area)`, `closing` and `act_left`. Toy texts with their own parameters.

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
  role        guard;
  claim       slot, evasion;
  command     station(group: group, at: region);
  kind        piece: asset;
  kind        effector_unit: asset;
  query       things(): set(region), units_of(group): set(unit), group_of(unit): group, spot(region): position,
              threat(place, player, tier, within: s, by: area): credits, fallback_points(group): set(position),
              assets(player, kind, tier): set(unit), engage_time(unit, unit, tier): s, reach(unit): cells;
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_cells: number cells;
  ability     blast \"an area effect\" { of piece; activation activated; by station; target area(toy.blast_cells); cooldown toy.blast_s; }
  subset      actions watch, mark, hold;
  subset      reads closing, act_left, cooldown_left;
  subset      clauses scope, priority, each, where, when, score, wants, do, ladder, cap, relax, claims, in, at_least,
              cycle, orient, decide, act, assess, attend, plan, continue;
  movement    offset by text, withdraw by command, disengage by command, chase by standing, spread by command,
              pincer by command, hit_and_run by command, bait by command, screen by command, standoff by text;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.offset_s", 9.0),
        ("toy.open_s", 6.0),
        ("toy.break_s", 3.0),
        ("toy.relax_s", 2.0),
        ("toy.deep", 1.0),
        ("toy.slow_s", 5.0),
        ("toy.blast_s", 4.0),
        ("toy.blast_cells", 2.0),
        ("toy.leash_cells", 8.0),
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

/// A goal over the things with one action.
fn goal_doing(action: &str) -> String {
    format!("goal G1 \"x\"\n  scope    any\n  each     R in things()\n  score    0\n  wants    none\n  do       {action}\n  priority P2\n")
}

/// A graded evasion ladder, as a goal over a group's units.
const LADDER: &str = "goal EV1 \"graded evasion: the deepest rung whose time and indications hold\"
  scope    any
  each     U in units_of(group)
  where    t    = exposure_time(U, opponent, believed)
           near = closing(U, U, believed) > 0
           busy = act_left(U) > 0
  score    0
  wants    none
  ladder   offset(U, from: opponent)                  if t <= toy.offset_s and near
           withdraw(U, to: refuge(group, opponent))   if t <= toy.open_s and near
                                                      claims evasion(group_of(U)) max toy.deep;
           disengage(U, to: refuge(group, opponent))  if t <= toy.break_s and near
  cap      offset if busy
  relax    after toy.relax_s
  claims   command(U)
  priority P1
";

/// The binding's subset lines are read and collected; a binding with none accepts the whole language.
#[test]
fn the_subset_lines_are_read() {
    let s = [Source {
        path: "b".into(),
        text: BINDING.into(),
        first_line: 1,
    }];
    let f = parse_all(&s).remove(0).form.expect("parses");
    let b = binding::Binding::from_forms(std::iter::once(&f));
    let sub = b.subset.expect("a subset");
    assert!(
        sub.actions.contains("hold")
            && sub.reads.contains("closing")
            && sub.clauses.contains("ladder")
    );
    assert_eq!(sub.movement["offset"].0, "text");
    assert_eq!(sub.movement["chase"].0, "standing");
    assert_eq!(found(BINDING, "", Sev::Error), Vec::<String>::new());
    let none = BINDING.split("  subset").next().unwrap().to_string() + "}\n";
    let b2 = binding::Binding::from_forms(
        parse_all(&[Source {
            path: "b".into(),
            text: none.clone(),
            first_line: 1,
        }])
        .iter()
        .filter_map(|p| p.form.as_ref().ok()),
    );
    assert!(b2.subset.is_none());
    // Without a subset every core feature is accepted: a flank, an engage, a pick.
    clean(&none, &goal_doing("flank(group, R)"));
    clean(&none, &goal_doing("engage(group, R)"));
}

/// Check 51: a core action, a movement pattern, a read or a clause outside the subset is an error at compile time, and
/// the message names what the binding supports and how to go on.
#[test]
fn check_51_refuses_what_the_subset_lacks() {
    has(BINDING, &goal_doing("engage(group, R)"), Sev::Error, "check 51: `engage` is a core action outside the binding `toy`'s subset (its actions: hold, mark, watch)");
    has(
        BINDING,
        &goal_doing("flank(group, R)"),
        Sev::Error,
        "`flank` is a movement pattern the binding `toy` does not support (it supports: bait, chase, disengage, hit_and_run, offset, pincer, screen, spread, standoff, withdraw); write the movement with the binding's commands, or declare `movement flank by ...`",
    );
    let read = "goal G1 \"x\"\n  scope    any\n  each     R in things()\n  when     arrival(group, R) < toy.offset_s\n  score    0\n  wants    none\n  priority P2\n";
    has(
        BINDING,
        read,
        Sev::Error,
        "`arrival` is a core read outside the binding `toy`'s subset",
    );
    let pick = "goal G1 \"x\"\n  scope    any\n  each     R in things()\n  score    0\n  pick     toy.deep\n  wants    none\n  priority P2\n";
    has(
        BINDING,
        pick,
        Sev::Error,
        "`pick` is a clause outside the binding `toy`'s subset",
    );
    // The binding's own commands are always in; the declared patterns and actions pass.
    clean(BINDING, &goal_doing("station(group, at: R)"));
    clean(BINDING, &goal_doing("withdraw(group, to: spot(R))"));
    clean(BINDING, &goal_doing("hold(group, at: R)"));
}

/// The subset at the binding (check 51): every subset name is a core word of its category; a movement pattern is declared with
/// `movement`; a pattern `by text` needs what its reference text reads.
#[test]
fn check_51_reads_the_subset_lines() {
    let errs = |b: &str| found(b, "", Sev::Error);
    let e = errs(&BINDING.replace(
        "actions watch, mark, hold",
        "actions watch, mark, hold, pincer",
    ));
    assert!(
        e.iter().any(|m| m.contains(
            "`pincer` is a movement pattern: declare it `movement pincer by standing|command|text`"
        )),
        "{e:?}"
    );
    let e = errs(&BINDING.replace(
        "reads closing, act_left,",
        "reads closing, act_left, nonsense,",
    ));
    assert!(
        e.iter()
            .any(|m| m.contains("`subset reads`: `nonsense` is no core read of Taclang")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("cycle, orient", "frobnicate, cycle, orient"));
    assert!(
        e.iter()
            .any(|m| m.contains("`frobnicate` is no core clause")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("offset by text,", "offset by text, jump by command,"));
    assert!(
        e.iter()
            .any(|m| m.contains("`movement jump`: no movement pattern of Taclang")),
        "{e:?}"
    );
    let e = errs(&BINDING.replace("reach(unit): cells", "range(unit): cells"));
    assert!(e.iter().any(|m| m.contains("`movement offset by text`: its reference text reads `reach`, which the binding does not provide")), "{e:?}");
    let syntax = |b: &str| {
        verdicts_with(b, "")[0]
            .diags
            .iter()
            .map(|d| d.msg.clone())
            .collect::<Vec<_>>()
    };
    assert!(
        syntax(&BINDING.replace("offset by text", "offset by magic"))
            .iter()
            .any(|m| m.contains("by standing, by command or by text"))
    );
    assert!(
        syntax(&BINDING.replace("subset      actions", "subset      forms"))
            .iter()
            .any(|m| m.contains("lists actions, reads or clauses"))
    );
}

/// A movement pattern's labels against its signature.
#[test]
fn movement_patterns_take_their_arguments() {
    has(
        BINDING,
        &goal_doing("chase(group, R, length: toy.leash_cells)"),
        Sev::Error,
        "`chase` has no argument `length` (`chase(g, x, leash: d [, from: A])`)",
    );
    clean(
        BINDING,
        &goal_doing("chase(group, R, leash: toy.leash_cells)"),
    );
    has(
        BINDING,
        &goal_doing("offset(group, R, R, R)"),
        Sev::Error,
        "`offset` takes at most 2 arguments in place",
    );
}

/// The ladder above reads and checks clean: rungs with times and two indications, a mutual-support claim, a cap, a
/// relax. It is read and checked only: no program runs it.
#[test]
fn the_evasion_ladder_reads_and_checks_clean() {
    let v = verdicts_with(BINDING, LADDER);
    let g = v
        .iter()
        .find(|v| v.name.as_deref() == Some("EV1"))
        .expect("EV1");
    assert!(g.diags.is_empty(), "{g}");
    // (It checks clean, but the compiler refuses to run a ladder.)
    assert!(matches!(&g.runs, Some(Err(_))), "{:?}", g.runs);
    let s = [Source {
        path: "r".into(),
        text: LADDER.into(),
        first_line: 1,
    }];
    let f = parse_all(&s).remove(0).form.expect("parses");
    let rungs = f
        .find(|c| {
            if let ast::C::Ladder(r) = c {
                Some(r.clone())
            } else {
                None
            }
        })
        .expect("a ladder");
    assert_eq!(rungs.len(), 3);
    assert!(
        rungs[0].claim.is_none()
            && rungs[1]
                .claim
                .as_ref()
                .is_some_and(|c| c.name == "evasion" && c.max.is_some())
            && rungs[2].claim.is_none()
    );
    assert!(f
        .clauses
        .iter()
        .any(|c| matches!(&c.c, ast::C::Cap(a, _) if a == "offset")));
}

/// Check 52: the ladder's warnings and its one error.
#[test]
fn check_52_finds_weak_ladders() {
    let w = Sev::Warning;
    has(
        BINDING,
        &LADDER.replace(
            "if t <= toy.break_s and near",
            "if t <= toy.offset_s and near",
        ),
        w,
        "the rung `disengage` is dead: its threshold is not below the shallower rung `offset`'s",
    );
    lacks(BINDING, LADDER, w, "is dead");
    has(
        BINDING,
        &LADDER.replace("if t <= toy.offset_s and near", "if t <= toy.offset_s"),
        w,
        "the rung `offset` enters on a single indication",
    );
    has(
        BINDING,
        &LADDER.replace("if t <= toy.offset_s and near", "if near and busy"),
        w,
        "the rung `offset` is keyed to a sighting",
    );
    has(
        BINDING,
        &LADDER.replace("  relax    after toy.relax_s\n", ""),
        w,
        "a ladder with no `relax after`",
    );
    has(
        BINDING,
        &LADDER.replace("cap      offset if busy", "cap      chase if busy"),
        Sev::Error,
        "`cap chase` names no rung of the ladder (its rungs: offset, withdraw, disengage)",
    );
    // Blocked escalation: another form dwells on `command(...)` at the same priority.
    let dwell = "goal ST1 \"x\"\n  scope    any\n  each     U in units_of(group)\n  score    0\n  wants    none\n  do       hold(U, at: U)\n  at least toy.relax_s\n  claims   command(U)\n  priority P1\n";
    has(
        BINDING,
        &format!("{LADDER}\n{dwell}"),
        w,
        "`ST1` claims `command(...)` at P1 with a dwell",
    );
    has(
        BINDING,
        &format!("{LADDER}\n{}", dwell.replace("P1", "P0")),
        w,
        "`ST1` claims `command(...)` at P0",
    );
    lacks(
        BINDING,
        &format!("{LADDER}\n{}", dwell.replace("P1", "P3")),
        w,
        "with a dwell",
    );
    // A rung skipped by the cycle: in a loop thinking every 5 s, the thresholds 9, 6, 3 s lie 3 s apart.
    let tactic = "tactic slow \"x\"\n  scope any\n  cycle toy.slow_s\n  orient\n    attend a: self weak at self when 0 > 1\n  decide\n    plan hold(self) gain 0\n  act\n    station(self)\n  assess\n    continue while 0 > 1\n\n";
    let placed = LADDER.replace("  scope    any\n", "  scope    any\n  in       slow\n");
    has(BINDING, &format!("{tactic}{placed}"), w, "the ladder's loop thinks every 5 s, longer than the smallest gap between two rungs' thresholds (3 s)");
}

/// The ladder's placement: in place of `do`, in a rule or a goal; `cap` and `relax` only with it.
#[test]
fn a_ladder_stands_in_place_of_do() {
    let errs = |t: &str| found(BINDING, t, Sev::Error);
    assert!(errs(&LADDER.replace(
        "  claims   command(U)\n",
        "  do       hold(U, at: U)\n  claims   command(U)\n"
    ))
    .iter()
    .any(|m| m.contains("a `ladder` stands in place of `do`")));
    assert!(errs(
        "rule R1 \"x\"\n  scope any\n  priority P2\n  do hold(self)\n  relax after toy.relax_s\n"
    )
    .iter()
    .any(|m| m.contains("this clause is not one of a rule form")));
    assert!(errs("constraint C1 \"x\"\n  scope any\n  refuse station(at: R)\n  ladder hold(self) if 0 > 1\n  priority P1\n").iter().any(|m| m.contains("not one of a constraint form")));
    assert!(errs("rule R3 \"x\"\n  scope any\n  priority P2\n  ladder hold(self) if 0 > 1 and 1 > 0\n  relax after toy.relax_s\n").is_empty());
    assert!(
        errs("rule R4 \"x\"\n  scope any\n  priority P2\n  ladder hold(self) 0 > 1\n")
            .iter()
            .any(|m| m.contains("a ladder's rung is `action if condition`"))
    );
}

/// Check 53 (warnings): the movement patterns' preconditions.
#[test]
fn check_53_finds_patterns_missing_their_preconditions() {
    let w = Sev::Warning;
    has(
        BINDING,
        &goal_doing("chase(group, R)"),
        w,
        "check 53: a `chase` with no `leash`",
    );
    lacks(
        BINDING,
        &goal_doing("chase(group, R, leash: toy.leash_cells)"),
        w,
        "no `leash`",
    );
    has(
        BINDING,
        &goal_doing("pincer(group, group, R)"),
        w,
        "a `pincer` with no `window`",
    );
    has(
        BINDING,
        &goal_doing("pincer(group, group, R)"),
        w,
        "a `pincer` whose two arms can hold the same units",
    );
    has(
        BINDING,
        &goal_doing("hit_and_run(group, R, to: spot(R))"),
        w,
        "a `hit_and_run` with no `window`",
    );
    has(
        BINDING,
        &goal_doing("bait(group, R, into: spot(R))"),
        w,
        "a `bait` whose `into:` is not read through own threat",
    );
    lacks(
        BINDING,
        &goal_doing("bait(group, R, into: refuge(group, opponent))"),
        w,
        "a `bait`",
    );
    has(
        BINDING,
        &goal_doing("screen(group, for: group, from: opponent)"),
        w,
        "a `screen` whose screen and protected group can hold the same units",
    );
    lacks(
        BINDING,
        &goal_doing("spread(group, against: opponent)"),
        w,
        "a `spread`",
    );
    has(
        &BINDING.replace("target area(toy.blast_cells)", "target location"),
        &goal_doing("spread(group, against: opponent)"),
        w,
        "a `spread` in a binding that declares no area effect",
    );
    // standoff by text in a loop thinking every 5 s, the shortest cooldown 4 s.
    let tactic = "tactic slow \"x\"\n  scope any\n  cycle toy.slow_s\n  orient\n    attend a: self weak at self when 0 > 1\n  decide\n    plan hold(self) gain 0\n  act\n    station(self)\n  assess\n    continue while 0 > 1\n\n";
    let placed = goal_doing("standoff(group, R)")
        .replace("  scope    any\n", "  scope    any\n  in       slow\n");
    has(BINDING, &format!("{tactic}{placed}"), w, "`standoff` runs by text in a loop thinking every 5 s, longer than the shortest cooldown (4 s)");
}

/// `threat(..., by: area)`, `closing` and `act_left` are typed; the library's `exposure_time` and `refuge` are checked
/// against the binding where read.
#[test]
fn threat_and_movement_reads() {
    let when = |c: &str| {
        format!("goal G1 \"x\"\n  scope    any\n  each     R in things()\n  when     {c}\n  score    0\n  wants    none\n  priority P2\n")
    };
    clean(BINDING, &when("threat(R, opponent, seen, by: area) > 0"));
    has(
        BINDING,
        &when("threat(R, opponent, seen, by: fire) > 0"),
        Sev::Error,
        "`by:` takes `area`",
    );
    has(
        &BINDING.replace(", by: area): credits", "): credits"),
        &when("threat(R, opponent, seen, by: area) > 0"),
        Sev::Error,
        "`threat` has no argument `by`",
    );
    has(
        BINDING,
        &when("some U in units_of(group) : closing(U, U, seen) > toy.offset_s"),
        Sev::Error,
        "against time",
    );
    clean(BINDING, &when("some U in units_of(group) : act_left(U) < toy.offset_s and exposure_time(U, opponent, seen) > act_left(U)"));
    has(
        &BINDING.replace("fallback_points(group): set(position),", ""),
        &goal_doing("withdraw(group, to: refuge(group, opponent))"),
        Sev::Error,
        "the library's `refuge` needs what the binding does not declare",
    );
}
