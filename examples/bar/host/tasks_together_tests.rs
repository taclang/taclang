// SPDX-License-Identifier: MIT OR Apache-2.0
//! `together`: in phase 2a, after the allocation, a task whose counted members stand too far from the gather point (the
//! median, or the `at` point) keeps a gather point; in the arbiter its forms' moves and fights to a target beyond the
//! radius become moves to that point, a member standing within the radius gets no move, and the decision says `regroup
//! (N far)`. A member dodging (a micro hold on it) is counted while its dodge is young, so the group waits for it, and
//! is not counted once the dodge passes `host.tasks_dodge_wait_s`. The fixtures copy `tasks_alloc_tests.rs`: a root, an
//! army `for self` that spawns the tactic `p` `for started`, a `start` rule; `p`'s members come from its `wants`
//! allocation.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines given).
fn texts(p_lines: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic that fights together\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

const GLUE: &str = "binding bar {\n  enum j_mission { t_low };\n  fact j_miss(own_unit);\n}\n\n";

/// `p` started at our start once, at the first think.
const START_P: &str = "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// The task's own rule: its members fight to the enemy start (far east of every gather point here).
const GO: &str = "rule p_go \"the members fight to the enemy start\"\n  scope    any\n  in       p\n  each     U in task_units(my_task())\n  do       fight_to(unit: U, to: enemy_start())\n  priority P1\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none_s = 1\nn = 2\nthree = 3\nthree_s = 3\nr_elmos = 300\nrch_miss_far_elmos = 500\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\ntasks_dodge_wait_s = 6\nmicro_hold_s = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn load(loops: &str, rules: &str) -> Runtime {
    let sources = vec![
        taclang::Source {
            path: "loops.tacl".into(),
            text: loops.into(),
            first_line: 1,
        },
        taclang::Source {
            path: "glue.tacl".into(),
            text: format!("{GLUE}{rules}"),
            first_line: 1,
        },
    ];
    let loaded =
        runtime::load_sources_021(sources, PARAMS).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).unwrap_or_else(|e| panic!("{e}"));
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.1","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":2000},{"x":5500,"z":2000}],"start":{"x":500,"z":2000}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    rt
}

fn pawn(id: i64, x: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":2000,"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn state(seq: i64, units: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[],"defs":{},"events":[]}}"#,
        seq * 30,
        units.join(","),
        DEFS
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A state whose `events` are the given JSON list (the bridge's events).
fn state_events(seq: i64, units: &[String], events: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[],"defs":{},"events":{events}}}"#,
        seq * 30,
        units.join(","),
        DEFS
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// The started instance of `p` (by the store), if it runs.
fn task_inst(rt: &Runtime) -> Option<&crate::tasks::TaskInst> {
    let li = rt.world.tasks.by_name["p"];
    rt.world.tasks.insts.values().find(|j| j.li == li)
}

/// A think's orders to one unit: (cmd, x, z).
fn orders_to(out: &crate::runtime::ThinkOut, unit: i64) -> Vec<(String, Option<(i64, i64)>)> {
    out.orders
        .iter()
        .filter(|o| o.unit == unit)
        .map(|o| (o.cmd.to_string(), o.at))
        .collect()
}

/// The `p_go` decision of a think.
fn go_decision<'a>(record: &'a Value, ctx: &str) -> &'a Value {
    record["decisions"]
        .as_array()
        .expect("decisions")
        .iter()
        .find(|d| d["rule"] == "p_go")
        .unwrap_or_else(|| panic!("no p_go decision ({ctx}): {:?}", record["decisions"]))
}

/// Holds unit `u` in the micro layer until far ahead, as a micro step aside does (`Runtime::micro_hold` holds
/// it). The hold's priority is the weakest (4), below `p_go`'s P1, so the full think's order to the unit is not
/// refused by the hold itself: a step aside is an overlay, which holds nothing against the full think.
fn dodge(rt: &mut Runtime, u: i64) {
    rt.micro_hold.insert(
        u,
        runtime::Hold {
            until: 1_000_000,
            priority: 4,
            form: "mr_dodge".into(),
        },
    );
}

/// the members `p` allocates stand 2,000 elmos from outer to outer member (`together bar.r_elmos`, 300): the two far
/// from the median (the middle member's place, the host's lower-median per axis) get a `move` to the median instead of
/// their `fight`, the member at the median gets none, and the decision says `regroup (2 far)`.
#[test]
fn a_scattered_group_moves_to_its_gather_point() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.three own_unit\n  together bar.r_elmos\n",
        ),
        &format!("{START_P}{GO}"),
    );
    let us = [pawn(11, 1000), pawn(12, 2000), pawn(13, 3000)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert!(
        task_inst(&rt).is_some_and(|j| j.gather.is_some()),
        "not gathered: its gather point is set"
    );
    assert_eq!(
        orders_to(&out, 11),
        vec![("move".to_string(), Some((2000, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    assert_eq!(
        orders_to(&out, 12),
        Vec::<(String, Option<(i64, i64)>)>::new(),
        "the member at the gather point gets no move: {:?}",
        out.record["orders"]
    );
    assert_eq!(
        orders_to(&out, 13),
        vec![("move".to_string(), Some((2000, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    assert_eq!(
        go_decision(&out.record, "scattered")["together"],
        "regroup (2 far)"
    );
}

/// A radius of 0 or less keeps no gather point: the scattered members' fights go as written.
#[test]
fn a_radius_of_none_rewrites_no_order() {
    for radius in ["0", "0 - bar.r_elmos"] {
        let mut rt = load(
            &texts(&format!(
                "  priority P1\n  wants    main_group: bar.three own_unit\n  together {radius} at P\n"
            )),
            &format!("{START_P}{GO}"),
        );
        let us = [pawn(11, 1000), pawn(12, 2000), pawn(13, 3000)];
        rt.think(&state(1, &us));
        let out = rt.think(&state(2, &us));
        assert_eq!(task_inst(&rt).expect("p runs").gather, None, "{radius}");
        for u in [11, 12, 13] {
            assert_eq!(
                orders_to(&out, u),
                vec![("fight".to_string(), Some((5500, 2000)))],
                "{radius}, unit {u}: {:?}",
                out.record["orders"]
            );
        }
    }
}

/// with `together bar.r_elmos at P`, the member standing at the gather point `P` gets no move order (its `fight` is
/// dropped); the far member's becomes a `move` to `P`.
#[test]
fn a_member_at_the_gather_point_gets_no_move() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos at P\n",
        ),
        &format!("{START_P}{GO}"),
    );
    let us = [pawn(11, 500), pawn(12, 1500)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert!(
        task_inst(&rt).is_some_and(|j| j.gather.is_some()),
        "not gathered: the gather point is P"
    );
    assert!(
        orders_to(&out, 11).is_empty(),
        "the member at P keeps its last order: {:?}",
        out.record["orders"]
    );
    assert_eq!(
        orders_to(&out, 12),
        vec![("move".to_string(), Some((500, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    assert_eq!(
        go_decision(&out.record, "at P")["together"],
        "regroup (1 far)"
    );
}

/// members within the radius of the median are gathered: the `fight` is given as written, with no `together` on the
/// decision. (First scattered, so the test must see the gather point come and go.)
#[test]
fn a_gathered_group_fights() {
    let mut rt = load(
        &texts("  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos\n"),
        &format!("{START_P}{GO}"),
    );
    let us = [pawn(11, 1000), pawn(12, 3000)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert!(
        task_inst(&rt).is_some_and(|j| j.gather.is_some()),
        "scattered first: a gather point is set"
    );
    assert_eq!(
        orders_to(&out, 12),
        vec![("move".to_string(), Some((1000, 2000)))],
        "the far member is moved to the median first: {:?}",
        out.record["orders"]
    );
    let us = [pawn(11, 1000), pawn(12, 1100)];
    let out = rt.think(&state(3, &us));
    assert_eq!(task_inst(&rt).and_then(|j| j.gather), None, "gathered");
    for u in [11, 12] {
        assert_eq!(
            orders_to(&out, u),
            vec![("fight".to_string(), Some((5500, 2000)))],
            "unit {u}: {:?}",
            out.record["orders"]
        );
    }
    assert!(
        go_decision(&out.record, "gathered")
            .get("together")
            .is_none(),
        "{:?}",
        out.record["decisions"]
    );
}

/// a member with a micro step aside this think, 1,000 elmos from the median, is still counted: the group is not
/// gathered (the two standing members are within the radius, but not all the value), the dodging member is moved to the
/// median and the others get no move.
#[test]
fn the_group_waits_for_a_dodging_member() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.three own_unit\n  together bar.r_elmos\n",
        ),
        &format!("{START_P}{GO}"),
    );
    let us = [pawn(11, 1000), pawn(12, 1100), pawn(13, 2100)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    dodge(&mut rt, 13);
    let out = rt.think(&state(3, &us));
    assert!(
        task_inst(&rt).is_some_and(|j| j.gather.is_some()),
        "not gathered: the dodging member is counted"
    );
    assert!(
        rt.world.tasks.dodge.contains_key(&13),
        "its dodge began in J-pre"
    );
    assert_eq!(
        orders_to(&out, 13),
        vec![("move".to_string(), Some((1100, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    for u in [11, 12] {
        assert!(
            orders_to(&out, u).is_empty(),
            "the member within the radius gets no move: {:?}",
            out.record["orders"]
        );
    }
    assert_eq!(
        go_decision(&out.record, "dodging")["together"],
        "regroup (1 far)"
    );
}

/// the same member dodging on, at 7 s past its dodge's start (`host.tasks_dodge_wait_s` 6): it is no longer counted,
/// the two standing members are gathered among themselves, and every member's `fight` is given.
#[test]
fn the_group_stops_waiting_after_the_dodge_wait() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.three own_unit\n  together bar.r_elmos\n",
        ),
        &format!("{START_P}{GO}"),
    );
    let us = [pawn(11, 1000), pawn(12, 1100), pawn(13, 2100)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    // The micro layer keeps stepping the member aside each think. Its dodge began at the third think (frame
    // 90): at the ninth (frame 270) it has dodged 6 s, not longer, and the group still waits; at the tenth
    // (frame 300), 7 s, the member is not counted any more.
    let mut ninth = None;
    for seq in 3..=10 {
        dodge(&mut rt, 13);
        let out = rt.think(&state(seq, &us));
        if seq == 9 {
            ninth = Some(out);
        } else if seq == 10 {
            assert_eq!(
                task_inst(&rt).and_then(|j| j.gather),
                None,
                "gathered at 7 s"
            );
            for u in [11, 12, 13] {
                assert_eq!(
                    orders_to(&out, u),
                    vec![("fight".to_string(), Some((5500, 2000)))],
                    "seq {seq} unit {u}: {:?}",
                    out.record["orders"]
                );
            }
            assert!(
                go_decision(&out.record, "past the wait")
                    .get("together")
                    .is_none(),
                "{:?}",
                out.record["decisions"]
            );
        }
    }
    let ninth = ninth.expect("the ninth think");
    assert_eq!(
        orders_to(&ninth, 13),
        vec![("move".to_string(), Some((1100, 2000)))],
        "at 6 s the group still waits: {:?}",
        ninth.record["orders"]
    );
}

/// `unreached`: the members got their fight to the enemy start (5500, 2000); member 12, idle 4,000 elmos short of it
/// (the bridge's `idle`; `bar.rch_miss_far_elmos` 500), brings `unreached(12) at` that goal and the text's reaction
/// fires on it; member 11, idle 100 elmos from it, brings none.
#[test]
fn an_idle_short_of_the_goal_is_unreached() {
    let mut rt = load(
        &texts("  priority P1\n  wants    main_group: bar.n own_unit\n"),
        &format!(
            "{START_P}{GO}\nreaction j_miss_note\n  on       unreached(U) at P\n  when     P != none\n  do       mark j_miss(U) for bar.three_s\n  within   1 thinks\n  priority P1\n"
        ),
    );
    let us = [pawn(11, 1000), pawn(12, 1500)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert_eq!(
        orders_to(&out, 12),
        vec![("fight".to_string(), Some((5500, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    let us = [pawn(11, 5400), pawn(12, 1500)];
    let idle = r#"[{"type":"idle","unit":11,"def":"armpw","frame":89},{"type":"idle","unit":12,"def":"armpw","frame":89}]"#;
    let out = rt.think(&state_events(3, &us, idle));
    let unreached: Vec<&Value> = out.record["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["event"] == "unreached")
        .collect();
    assert_eq!(unreached.len(), 1, "{:?}", out.record["events"]);
    assert_eq!(unreached[0]["unit"], 12);
    assert_eq!(unreached[0]["at"], serde_json::json!([5500, 2000]));
    assert!(
        out.record["reactions"].to_string().contains("j_miss_note"),
        "{:?}",
        out.record["reactions"]
    );
}

/// The move `together` makes of a member's fight meets the constraints as that move. `c_gp` refuses moves within
/// `bar.r_elmos` of our start, the gather point `P`: the far member gets no order this think. (The text's own fight to
/// the enemy start is one `c_gp` does not refuse.)
#[test]
fn a_together_move_meets_the_constraints() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos at P\n",
        ),
        &format!(
            "{START_P}{GO}\nconstraint c_gp \"no move to our start\"\n  scope    any\n  refuse   move_to(unit: U, to: Q) where dist(Q, my_start(self)) < bar.r_elmos\n  priority P0\n"
        ),
    );
    let us = [pawn(11, 500), pawn(12, 1500)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert!(
        task_inst(&rt).is_some_and(|j| j.gather.is_some()),
        "not gathered: the gather point is P"
    );
    assert!(
        orders_to(&out, 12).is_empty(),
        "the far member's move to P is refused by c_gp: {:?}",
        out.record["orders"]
    );
    assert!(
        out.record
            .to_string()
            .contains("refused by constraint c_gp (together: the gathering point)"),
        "{:?}",
        out.record["decisions"]
    );
}
