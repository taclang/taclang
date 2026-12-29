// SPDX-License-Identifier: MIT OR Apache-2.0
//! The reads of when a member joined and of the last start, and a rest counted from the start: `task_joined_s` and
//! `task_joined_by` count from the `join` line in the store, `last_started_s` reads a running or ended instance's
//! start, `cooldown D from start` rests a key from that start, and these words check with the switch only. Fixtures
//! copy `tasks_start_tests.rs`, `tasks_members_tests.rs` and `tasks_alloc_tests.rs`.
//!
//! The gathering that ends (`together ... at` / `until`: through once, a `gathered` line, no regroup after; `at E until
//! C` held at E before) and the hand at a task's end (`hands to T(K) [on ...]`: the assess's end and the timeout's, a
//! loan freed, no target freed). Their fixtures copy `tasks_together_tests.rs` (`p_go`, the orders to a unit, the
//! decision).

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines and assess given).
fn texts(p_lines: &str, p_assess: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{p_assess}\n"
    )
}

/// A root, an army `for self` that spawns the tactics `p` and `q` `for started` (their extra lines given).
fn texts2(p_lines: &str, q_lines: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  spawn    tactic q for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic that wants units\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic q(P: point) \"another started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{q_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

/// `p` started at our start once.
const START_P: &str = "rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n";

/// `p` started every think (a live key starts nothing; a resting one is refused).
const START_EVERY: &str = "rule j_start \"start p at our start\"\n  scope    any\n  do       start p(my_start(self))\n  priority P2\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nrest_s = 2\nt_s = 2\none_s = 1\nthree_s = 3\nfour_s = 4\nfive_s = 5\nrest6_s = 6\nten_s = 10\nnever = 0\nnear_elmos = 500\nr_elmos = 300\none = 1\nn = 2\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn sources(loops: &str, glue: &str) -> Vec<taclang::Source> {
    vec![
        taclang::Source {
            path: "loops.tacl".into(),
            text: loops.into(),
            first_line: 1,
        },
        taclang::Source {
            path: "glue.tacl".into(),
            text: glue.into(),
            first_line: 1,
        },
    ]
}

fn load(loops: &str, glue: &str, params: &str) -> Result<Runtime, String> {
    let loaded =
        runtime::load_sources_021(sources(loops, glue), params).map_err(|e| e.join("\n"))?;
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded)?;
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.1","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":2000},{"x":5500,"z":2000}],"start":{"x":500,"z":2000}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    Ok(rt)
}

fn runtime(loops: &str, glue: &str) -> Runtime {
    load(loops, glue, PARAMS).unwrap_or_else(|e| panic!("{e}"))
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

/// The handoff lines of a think, of one kind.
fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

/// Was `fact` marked in this think's record?
fn marked(record: &Value, fact: &str) -> bool {
    record["marks"]
        .as_array()
        .is_some_and(|ms| ms.iter().any(|m| m["fact"] == fact))
}

/// a member granted at the second think reads, four seconds later, `task_joined_s` 4 and `task_joined_by`
/// `joined_grant`; a unit in no task (the far fighter, never granted) reads none.
#[test]
fn joined_s_counts_from_the_join() {
    let glue = "binding bar {\n  enum j_tag { j_given };\n  fact j_s4(own_unit);\n  fact j_bygrant(own_unit);\n  fact j_nojoin(own_unit);\n}\n\n\
rule j_give \"the army grants the near fighters to the task\"\n  scope    any\n  each     U in own(combat) : live(p, my_start(self)) and dist(pos(U), my_start(self)) < bar.near_elmos\n  claims   unit(U, as: j_given, to: my_start(self))\n  do       stop(unit: U) if bar.never > 0\n  priority P2\n\n\
rule j_read \"the joined reads\"\n  scope    any\n  each     U in own(combat)\n  do       mark j_s4(U) for bar.think_s if task_joined_s(U) = bar.four_s;\n           mark j_bygrant(U) for bar.think_s if task_joined_s(U) = bar.four_s and task_joined_by(U) = joined_grant;\n           mark j_nojoin(U) for bar.think_s if task_joined_s(U) = none\n  priority P3\n";
    let mut rt = runtime(&texts("", "   {}"), &format!("{START_P}{glue}"));
    let us = [pawn(11, 600), pawn(12, 3000)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(
        joins.len(),
        1,
        "the near fighter joins, the far one does not: {:?}",
        out.inputs
    );
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["via"], "grant");
    for seq in 3..=5 {
        let out = rt.think(&state(seq, &us));
        assert!(
            handoffs(&out.inputs, "join").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
        assert!(
            !marked(&out.record, "j_s4"),
            "think {seq}: {:?}",
            out.record["marks"]
        );
    }
    let out = rt.think(&state(6, &us));
    assert!(
        marked(&out.record, "j_s4"),
        "four seconds after the join: {:?}",
        out.record["marks"]
    );
    assert!(
        marked(&out.record, "j_bygrant"),
        "{:?}",
        out.record["marks"]
    );
    assert!(
        marked(&out.record, "j_nojoin"),
        "the unit in no task reads none (the joined fighter reads 4 now): {:?}",
        out.record["marks"]
    );
}

/// a member that leaves `q` (its claim) and joins `p` by `p`'s allocation reads `joined_alloc`, counted from the new
/// join, not the old one.
#[test]
fn joined_s_starts_again_in_a_new_task() {
    let glue = "binding bar {\n  fact j_alloc1(own_unit);\n  fact j_allocby(own_unit);\n}\n\n\
rule j_start_q \"start q once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\n\
rule j_start_p \"start p once q runs\"\n  scope    any\n  do       start p(my_start(self)) if live(q, my_start(self)) and ended_s(p, my_start(self)) = none\n  priority P2\n\n\
rule q_claim \"q claims our fighters for their life\"\n  scope    any\n  in       q\n  each     U in own(combat) : started_s() <= bar.one_s\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P2\n\n\
rule j_read \"the joined reads\"\n  scope    any\n  each     U in own(combat)\n  do       mark j_alloc1(U) for bar.think_s if task_joined_by(U) = joined_alloc and task_joined_s(U) = bar.one_s;\n           mark j_allocby(U) for bar.think_s if task_joined_by(U) = joined_alloc\n  priority P3\n";
    let mut rt = runtime(
        &texts2(
            "  priority P0\n  wants    main_group: bar.one own_unit\n",
            "",
        ),
        glue,
    );
    let us = [pawn(11, 600)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(
        joins.len(),
        1,
        "the fighter joins q by its claim: {:?}",
        out.inputs
    );
    assert_eq!(joins[0]["loop"], "q");
    assert_eq!(joins[0]["via"], "claim");
    let out = rt.think(&state(3, &us));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "p's allocation takes it: {:?}", out.inputs);
    assert_eq!(joins[0]["loop"], "p");
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["via"], "alloc");
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["loop"], "q");
    assert_eq!(leaves[0]["unit"], 11);
    assert!(
        marked(&out.record, "j_allocby") && !marked(&out.record, "j_alloc1"),
        "the new join is 0 s old this think: {:?}",
        out.record["marks"]
    );
    let out = rt.think(&state(4, &us));
    assert!(
        marked(&out.record, "j_alloc1"),
        "one second after the new join (not the claim's third): {:?}",
        out.record["marks"]
    );
}

/// `p(K)` started at t and timed out at t+2 reads at t+5 `last_started_s` 5, `started_s` none and `ended_s` 3.
#[test]
fn last_started_s_reads_the_ended_instance() {
    let glue = "binding bar {\n  fact j_last5(point);\n  fact j_es3(point);\n  fact j_startnone(point);\n}\n\n\
rule j_read \"the start and end reads\"\n  scope    any\n  do       mark j_last5(my_start(self)) for bar.think_s if last_started_s(p, my_start(self)) = bar.five_s;\n           mark j_es3(my_start(self)) for bar.think_s if ended_s(p, my_start(self)) = bar.three_s;\n           mark j_startnone(my_start(self)) for bar.think_s if started_s(p, my_start(self)) = none\n  priority P3\n";
    let mut rt = runtime(
        &texts("  for      bar.t_s\n", "   {}"),
        &format!("{START_P}{glue}"),
    );
    let us = [pawn(11, 600)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    let out = rt.think(&state(3, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "timeout");
    let out = rt.think(&state(5, &us));
    assert!(
        !marked(&out.record, "j_last5"),
        "four seconds after the start, not five: {:?}",
        out.record["marks"]
    );
    let out = rt.think(&state(6, &us));
    assert!(
        marked(&out.record, "j_last5"),
        "last start five seconds ago: {:?}",
        out.record["marks"]
    );
    assert!(
        marked(&out.record, "j_es3"),
        "ended three seconds ago: {:?}",
        out.record["marks"]
    );
    assert!(
        marked(&out.record, "j_startnone"),
        "no instance runs: {:?}",
        out.record["marks"]
    );
}

/// `cooldown bar.rest6_s from start` (6 s): started at t, aborted at t+4, a start at t+5 is refused "resting until" t+6
/// and a start at t+6 makes a new instance.
#[test]
fn cooldown_from_start_rests_from_the_start() {
    let mut rt = runtime(
        &texts(
            "  cooldown bar.rest6_s from start\n",
            "\n    abort    when started_s() >= bar.four_s",
        ),
        START_EVERY,
    );
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let started = out.record["now"].as_i64().unwrap();
    let id1 = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap();
    for seq in 2..=4 {
        let out = rt.think(&state(seq, &us));
        assert!(
            handoffs(&out.inputs, "end").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
    }
    let out = rt.think(&state(5, &us));
    assert_eq!(out.record["now"].as_i64().unwrap(), started + 4);
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    let out = rt.think(&state(6, &us));
    let refused = handoffs(&out.inputs, "start_refused");
    assert_eq!(refused.len(), 1, "{:?}", out.inputs);
    assert_eq!(
        refused[0]["why"],
        format!("resting until {}", started + 6).as_str(),
        "the rest counts from the start (t+6), not the end (t+10)"
    );
    assert!(handoffs(&out.inputs, "start").is_empty());
    let out = rt.think(&state(7, &us));
    let starts = handoffs(&out.inputs, "start");
    assert_eq!(starts.len(), 1, "{:?}", out.inputs);
    assert!(starts[0]["id"].as_u64().unwrap() > id1);
}

/// These words check with the switch only: a tactic with `hands to p(K)` and a query reading `last_started_s` load with
/// `host.tasks = 1`; with 0 the load gives check 51 naming them.
#[test]
fn hands_to_and_last_started_s_need_the_switch() {
    let loops = texts("  for      bar.t_s\n  hands to p(P)\n", "   {}");
    let glue = "binding bar {\n  fact j_x(point);\n}\n\n\
query j_last(K: point): s = last_started_s(p, K)\n\n\
rule j_start \"start p at our start\"\n  scope    any\n  do       start p(my_start(self))\n  priority P2\n";
    let rt = load(&loops, glue, PARAMS).unwrap_or_else(|e| panic!("{e}"));
    assert!(rt.world.tasks.on);
    let params = PARAMS.replace("tasks = 1\n", "");
    let e = runtime::load_sources_021(sources(&loops, glue), &params)
        .err()
        .expect("refused without the switch")
        .join("\n");
    assert!(e.contains("hands"), "check 51 names `hands`: {e}");
    assert!(
        e.contains("last_started_s"),
        "check 51 names `last_started_s`: {e}"
    );
}

// ---- the gathering's end ----

/// `p`'s own rule: its members fight to the enemy start (far east of every gather point here).
const GO: &str = "rule p_go \"the members fight to the enemy start\"\n  scope    any\n  in       p\n  each     U in task_units(my_task())\n  do       fight_to(unit: U, to: enemy_start())\n  priority P1\n\n";

/// `go(P)`, marked for long from the task's first second on (read by `until` from the next think), and
/// `j_gs2`: the task's `task_gathered_s` is 2.
const GO_MARK: &str = "binding bar {\n  fact j_go(point);\n  fact j_gs2(point);\n}\n\n\
rule j_mark \"go from the task's first second on; the gathered read\"\n  scope    any\n  do       mark j_go(my_start(self)) for bar.ten_s if started_s(p, my_start(self)) >= bar.one_s;\n           mark j_gs2(my_start(self)) for bar.think_s if task_gathered_s(task_of(p, my_start(self))) = bar.t_s\n  priority P3\n\n";

/// A think's orders to one unit: (cmd, at).
fn orders_to(out: &runtime::ThinkOut, unit: i64) -> Vec<(String, Option<(i64, i64)>)> {
    out.orders
        .iter()
        .filter(|o| o.unit == unit)
        .map(|o| (o.cmd.to_string(), o.at))
        .collect()
}

const FIGHT: (i64, i64) = (5500, 2000);

fn fight() -> Vec<(String, Option<(i64, i64)>)> {
    vec![("fight".to_string(), Some(FIGHT))]
}

/// `together bar.r_elmos at P` (300): the two members stand at E when the task gets them, so it is through at once
/// (`gathered`, `by: "gathered"`); a think later they stand 2,000 elmos east of E and their `fight` beyond E is given
/// as written.
#[test]
fn a_group_gathered_at_e_is_not_pulled_back() {
    let mut rt = runtime(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos at P\n",
            "   {}",
        ),
        &format!("{START_P}\n{GO}"),
    );
    let us = [pawn(11, 500), pawn(12, 600)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    let g = handoffs(&out.inputs, "gathered");
    assert_eq!(g.len(), 1, "{:?}", out.inputs);
    assert_eq!(g[0]["loop"], "p");
    assert_eq!(g[0]["by"], "gathered");
    assert_eq!(g[0]["age_s"], 1);
    let us = [pawn(11, 2500), pawn(12, 2600)];
    let out = rt.think(&state(3, &us));
    assert!(handoffs(&out.inputs, "gathered").is_empty(), "once only");
    for u in [11, 12] {
        assert_eq!(
            orders_to(&out, u),
            fight(),
            "unit {u}, through: not pulled back to E: {:?}",
            out.record["orders"]
        );
    }
}

/// `together bar.r_elmos at P until j_go(P)`, both members within R of E: at think 2 (`j_go` not yet) the group is held
/// at E, its `fight` beyond E dropped for both; at think 3 `j_go` holds: a `gathered` line `by: "until"` and the
/// `fight` is given; at think 5 `task_gathered_s` reads 2.
#[test]
fn until_holds_the_group_at_e() {
    let mut rt = runtime(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos at P until j_go(P)\n",
            "   {}",
        ),
        &format!("{GO_MARK}{START_P}\n{GO}"),
    );
    let us = [pawn(11, 500), pawn(12, 600)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert!(
        handoffs(&out.inputs, "gathered").is_empty(),
        "{:?}",
        out.inputs
    );
    for u in [11, 12] {
        assert!(
            orders_to(&out, u).is_empty(),
            "unit {u} held at E: {:?}",
            out.record["orders"]
        );
    }
    let out = rt.think(&state(3, &us));
    let g = handoffs(&out.inputs, "gathered");
    assert_eq!(g.len(), 1, "{:?}", out.inputs);
    assert_eq!(g[0]["by"], "until");
    assert_eq!(g[0]["age_s"], 2);
    for u in [11, 12] {
        assert_eq!(
            orders_to(&out, u),
            fight(),
            "unit {u}: {:?}",
            out.record["orders"]
        );
    }
    let out = rt.think(&state(4, &us));
    assert!(!marked(&out.record, "j_gs2"), "{:?}", out.record["marks"]);
    let out = rt.think(&state(5, &us));
    assert!(
        marked(&out.record, "j_gs2"),
        "two seconds since through: {:?}",
        out.record["marks"]
    );
}

/// `together bar.r_elmos until j_go(P)` (no `at`), members 2,000 elmos apart: at think 2 the far member's `fight`
/// becomes a move to the median (the near one gets none); from think 3 (`j_go`) both get their `fight` unchanged, at
/// think 4 too.
#[test]
fn the_median_together_until_stops_regrouping() {
    let mut rt = runtime(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  together bar.r_elmos until j_go(P)\n",
            "   {}",
        ),
        &format!("{GO_MARK}{START_P}\n{GO}"),
    );
    let us = [pawn(11, 1000), pawn(12, 3000)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert_eq!(
        orders_to(&out, 12),
        vec![("move".to_string(), Some((1000, 2000)))],
        "{:?}",
        out.record["orders"]
    );
    assert!(orders_to(&out, 11).is_empty(), "{:?}", out.record["orders"]);
    for seq in 3..=4 {
        let out = rt.think(&state(seq, &us));
        assert_eq!(
            handoffs(&out.inputs, "gathered").len(),
            usize::from(seq == 3),
            "think {seq}: {:?}",
            out.inputs
        );
        for u in [11, 12] {
            assert_eq!(
                orders_to(&out, u),
                fight(),
                "think {seq} unit {u}: {:?}",
                out.record["orders"]
            );
        }
    }
}

// ---- the hand ----

/// A root, an army that spawns `p` and `q` `for started`; `p`'s lines and assess given, `q`'s lines given.
fn texts_pq(p_lines: &str, p_assess: &str, q_lines: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  spawn    tactic q for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic that wants units and hands them on\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{p_assess}\n\n\
tactic q(P: point) \"the next task\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{q_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

/// `q` started at our start once.
const START_Q: &str = "rule j_start_q \"start q at our start once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\n";

/// `p` wants two units and hands them to `q` at our start (its outcomes given).
fn p_hands(on: &str) -> String {
    format!("  priority P1\n  wants    main_group: bar.n own_unit\n  hands    to q(P){on}\n")
}

/// `p` ends done (its `continue while` fails) three seconds after its start.
const DONE_AT_3: &str = "\n    continue while started_s() < bar.three_s";

/// The running instance of `name` keyed at (x, z).
fn inst_at(rt: &Runtime, name: &str, at: (i64, i64)) -> Option<u32> {
    let li = rt.world.tasks.by_name[name];
    rt.world
        .tasks
        .insts
        .iter()
        .find(|(_, j)| j.li == li && crate::binding::xz(&j.key) == Some(at))
        .map(|(&id, _)| id)
}

/// A think's handoff lines (index, line) of a unit, of one kind.
fn unit_lines<'a>(inputs: &'a [Value], kind: &str, unit: i64) -> Vec<(usize, &'a Value)> {
    inputs
        .iter()
        .enumerate()
        .filter(|(_, v)| v["t"] == "handoff" && v["kind"] == kind && v["unit"] == unit)
        .collect()
}

/// `p` with `hands to q(P) on done`, `q(P)` running; `p` ends done: per member a `handover` `handed by p[...]`, a
/// `leave` `handed to q[...]` from `p` and a `join` `via: "handed"` on `q`, before the `end` line, whose `handed` lists
/// them; the member's owner entry is `q`'s grant (`task_member`); a think later the texts read `task_of_unit(U)` as
/// `q`'s task and `task_joined_by(U)` as `joined_handed`.
#[test]
fn hands_gives_the_members_to_the_next_task() {
    let glue = "binding bar {\n  fact j_inq(own_unit);\n}\n\n\
rule j_read \"the hand's reads\"\n  scope    any\n  each     U in own(combat)\n  do       mark j_inq(U) for bar.think_s if task_of_unit(U) = task_of(q, my_start(self)) and task_joined_by(U) = joined_handed\n  priority P3\n\n";
    let mut rt = runtime(
        &texts_pq(&p_hands(" on done"), DONE_AT_3, ""),
        &format!("{glue}{START_Q}{START_P}"),
    );
    let us = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    rt.think(&state(3, &us));
    let qid = inst_at(&rt, "q", (500, 2000)).expect("q runs");
    let out = rt.think(&state(4, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    let end = ends[0];
    assert_eq!(end["loop"], "p");
    assert_eq!(end["ended"], "done");
    assert_eq!(end["handed"]["id"], qid);
    assert_eq!(end["handed"]["units"], serde_json::json!([11, 12]));
    let to = end["handed"]["to"].as_str().expect("to").to_string();
    assert!(to.starts_with("q["), "{to}");
    let end_at = out
        .inputs
        .iter()
        .position(|v| v["t"] == "handoff" && v["kind"] == "end")
        .unwrap();
    for u in [11, 12] {
        let leave = unit_lines(&out.inputs, "leave", u);
        let join = unit_lines(&out.inputs, "join", u);
        assert_eq!(
            (leave.len(), join.len()),
            (1, 1),
            "unit {u}: {:?}",
            out.inputs
        );
        assert_eq!(leave[0].1["loop"], "p");
        assert_eq!(leave[0].1["why"], format!("handed to {to}").as_str());
        assert_eq!(join[0].1["loop"], "q");
        assert_eq!(join[0].1["id"], qid);
        assert_eq!(join[0].1["via"], "handed");
        assert!(
            leave[0].0 < join[0].0 && join[0].0 < end_at,
            "the order: leave, join, end"
        );
        let hov: Vec<&Value> = out
            .inputs
            .iter()
            .filter(|v| v["t"] == "handover" && v["unit"] == u)
            .collect();
        assert_eq!(hov.len(), 1, "unit {u}: {:?}", hov);
        assert!(
            hov[0]["why"].as_str().unwrap().starts_with("handed by p["),
            "{:?}",
            hov[0]
        );
        let o = &rt.world.owners.of[&u];
        assert_eq!(o.tag_name, "task_member");
        assert_eq!(o.form, "q (handed)");
        assert_eq!(o.granted_by, "handed");
        assert_eq!(o.holder.as_ref().and_then(|h| h.inst), Some(qid));
    }
    let out = rt.think(&state(5, &us));
    assert!(
        marked(&out.record, "j_inq"),
        "in q's task, joined by the hand: {:?}",
        out.record["marks"]
    );
}

/// No `q(P)` runs: `p`'s end frees its members (`leave why: "ended"`), `handed.id` null.
#[test]
fn hands_frees_when_no_target_runs() {
    let mut rt = runtime(&texts_pq(&p_hands(" on done"), DONE_AT_3, ""), START_P);
    let us = [pawn(11, 600), pawn(12, 700)];
    for seq in 1..=3 {
        rt.think(&state(seq, &us));
    }
    let out = rt.think(&state(4, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["handed"]["id"], Value::Null);
    assert_eq!(ends[0]["handed"]["units"], serde_json::json!([]));
    assert!(handoffs(&out.inputs, "join").is_empty());
    for u in [11, 12] {
        let leave = unit_lines(&out.inputs, "leave", u);
        assert_eq!(leave.len(), 1, "unit {u}: {:?}", out.inputs);
        assert_eq!(leave[0].1["why"], "ended");
        assert!(!rt.world.owners.of.contains_key(&u), "unit {u} is free");
    }
}

/// `hands to q(P) on done`; `p` aborts (`failed`): its members are freed, its `end` line has no `handed`.
#[test]
fn hands_follows_its_outcomes() {
    let mut rt = runtime(
        &texts_pq(
            &p_hands(" on done"),
            "\n    abort    when started_s() >= bar.three_s",
            "",
        ),
        &format!("{START_Q}{START_P}"),
    );
    let us = [pawn(11, 600), pawn(12, 700)];
    for seq in 1..=3 {
        rt.think(&state(seq, &us));
    }
    let out = rt.think(&state(4, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    assert!(ends[0].get("handed").is_none(), "{:?}", ends[0]);
    assert!(handoffs(&out.inputs, "join").is_empty());
    for u in [11, 12] {
        let leave = unit_lines(&out.inputs, "leave", u);
        assert_eq!(leave.len(), 1, "unit {u}: {:?}", out.inputs);
        assert_eq!(leave[0].1["why"], "ended");
        assert!(!rt.world.owners.of.contains_key(&u), "unit {u} is free");
    }
}

/// `p`'s member 12 is a loan taken from another running task (`q` at the enemy start, in `Tasks::lent`): at `p`'s end
/// it is freed (`leave why: "ended"`), member 11 is handed to `q(P)`.
#[test]
fn a_lent_member_is_not_handed() {
    let start_q2 = "rule j_start_q2 \"start q at the enemy start once\"\n  scope    any\n  do       start q(enemy_start()) if ended_s(q, enemy_start()) = none\n  priority P2\n\n";
    let mut rt = runtime(
        &texts_pq(&p_hands(" on done"), DONE_AT_3, ""),
        &format!("{START_Q}{start_q2}{START_P}"),
    );
    let us = [pawn(11, 600), pawn(12, 700)];
    for seq in 1..=3 {
        rt.think(&state(seq, &us));
    }
    let qid = inst_at(&rt, "q", (500, 2000)).expect("q runs");
    let lender = inst_at(&rt, "q", FIGHT).expect("the lender runs");
    rt.world.tasks.lent.insert(12, lender);
    let out = rt.think(&state(4, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["handed"]["id"], qid);
    assert_eq!(ends[0]["handed"]["units"], serde_json::json!([11]));
    assert_eq!(ends[0]["units"], serde_json::json!([[12, "free"]]));
    assert_eq!(unit_lines(&out.inputs, "leave", 12)[0].1["why"], "ended");
    assert!(unit_lines(&out.inputs, "join", 12).is_empty());
    assert!(!rt.world.owners.of.contains_key(&12), "the loan is free");
    assert_eq!(
        rt.world.owners.of[&11].holder.as_ref().and_then(|h| h.inst),
        Some(qid)
    );
}

/// `for bar.t_s` (2 s) and `hands to q(P) on timeout`: the timeout ends `p` at think 3 before the decide, so `q`'s own
/// rule orders the handed members in that same think.
#[test]
fn hands_at_timeout() {
    let q_go = "rule q_go \"q's members fight to the enemy start\"\n  scope    any\n  in       q\n  each     U in task_units(my_task())\n  do       fight_to(unit: U, to: enemy_start())\n  priority P1\n\n";
    let mut rt = runtime(
        &texts_pq(
            &format!("  for      bar.t_s\n{}", p_hands(" on timeout")),
            "   {}",
            "",
        ),
        &format!("{START_Q}{START_P}{q_go}"),
    );
    let us = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    let out = rt.think(&state(3, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "timeout");
    assert_eq!(ends[0]["handed"]["units"], serde_json::json!([11, 12]));
    for u in [11, 12] {
        assert_eq!(
            orders_to(&out, u),
            fight(),
            "unit {u}: q's rule orders it in the think of the hand: {:?}",
            out.record["orders"]
        );
    }
}
