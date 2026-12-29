// SPDX-License-Identifier: MIT OR Apache-2.0
//! The allocation of the tasks' `wants` in phase 2a: a task gets its wanted units before the decide, by priority, never
//! a protected member, a loan within its lender's `lends`, a first group all of its `min wants` or none, at most `pace`
//! new members a think, the candidates by `give by`, and a squad's unit of a lower priority.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` that spawns the tactics `p` and `q` `for started` (their extra lines given).
fn texts(p_lines: &str, q_lines: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  spawn    tactic q for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic that wants units\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic q(P: point) \"another started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{q_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

const GLUE: &str = "binding bar {\n  enum j_mission { t_low };\n}\n\n";

/// `p` started at our start once, at the first think.
const START_P: &str = "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// `q` started at our start once, at the first think.
const START_Q: &str = "rule j_start_q \"start q once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\n";

/// `p` started once `q` runs (the second think).
const START_P_LATE: &str = "rule j_start_p \"start p once q runs\"\n  scope    any\n  do       start p(my_start(self)) if live(q, my_start(self)) and ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// `q`'s own claim on our fighters for their life, in its first run only.
const Q_CLAIM: &str = "rule q_claim \"q claims our fighters for their life\"\n  scope    any\n  in       q\n  each     U in own(combat) : started_s() <= bar.one_s\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P2\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none_s = 1\nn = 2\nthree = 3\none = 1\np = 1\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\ngroup_prio_t_low = 3\n";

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

/// The handoff lines of a think, of one kind.
fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

/// The units that joined `p` (or `q`) this think by the allocation.
fn alloc_joins(inputs: &[Value], lp: &str) -> Vec<i64> {
    handoffs(inputs, "join")
        .into_iter()
        .filter(|j| j["loop"] == lp && j["via"] == "alloc")
        .map(|j| j["unit"].as_i64().unwrap())
        .collect()
}

/// The think line's `tasks_alloc` entries of a loop.
fn alloc_rec<'a>(record: &'a Value, lp: &str) -> Vec<&'a Value> {
    record["tasks_alloc"]
        .as_array()
        .map(|a| a.iter().filter(|e| e["loop"] == lp).collect())
        .unwrap_or_default()
}

/// The members of the started instance of `lp` (by the store).
fn members(rt: &Runtime, lp: &str) -> Vec<i64> {
    let li = rt.world.tasks.by_name[lp];
    let Some((&id, _)) = rt.world.tasks.insts.iter().find(|(_, j)| j.li == li) else {
        return Vec::new();
    };
    rt.world.tasks.members_of(&rt.world.owners, id)
}

/// `wants main_group: bar.n own_unit` (2): two free fighters join `via: "alloc"` in 2a, and the task's rule orders them
/// the same think.
#[test]
fn a_task_gets_its_wanted_units_before_the_decide() {
    let go = "rule p_go \"the task stops its members\"\n  scope    any\n  in       p\n  each     U in task_units(my_task())\n  do       stop(unit: U)\n  priority P2\n";
    let mut rt = load(
        &texts("  priority P1\n  wants    main_group: bar.n own_unit\n", ""),
        &format!("{START_P}{go}"),
    );
    let us = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert_eq!(
        alloc_joins(&out.inputs, "p"),
        vec![11, 12],
        "{:?}",
        out.inputs
    );
    let rec = alloc_rec(&out.record, "p");
    assert_eq!(rec.len(), 1, "{:?}", out.record["tasks_alloc"]);
    assert_eq!(
        rec[0]["units"],
        serde_json::json!([[11, "free"], [12, "free"]])
    );
    let o = &rt.world.owners.of[&11];
    assert_eq!(
        (o.tag_name.as_str(), o.form.as_str(), o.priority),
        ("task_member", "p (alloc)", 1)
    );
    let stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stopped, vec![11, 12], "{:?}", out.record["orders"]);
    // the next think: it has them, nothing new
    let out = rt.think(&state(3, &us));
    assert!(alloc_joins(&out.inputs, "p").is_empty());
    assert_eq!(members(&rt, "p"), vec![11, 12]);
}

/// a P0 task and a P2 task want 2 each from 3 units: the P0 task gets 2, the P2 task 1.
#[test]
fn two_tasks_by_priority() {
    let want = |prio: &str| format!("  priority {prio}\n  wants    main_group: bar.n own_unit\n");
    let mut rt = load(
        &texts(&want("P2"), &want("P0")),
        &format!("{START_P}{START_Q}"),
    );
    let us = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    assert_eq!(
        alloc_joins(&out.inputs, "q"),
        vec![11, 12],
        "{:?}",
        out.inputs
    );
    assert_eq!(alloc_joins(&out.inputs, "p"), vec![13], "{:?}", out.inputs);
}

/// a P0 task does not take a member of a P2 `yields never` task; it takes the free one.
#[test]
fn never_a_protected_member() {
    let mut rt = load(
        &texts(
            "  priority P0\n  wants    main_group: bar.n own_unit\n",
            "  priority P2\n  yields   never\n",
        ),
        &format!("{START_Q}{START_P_LATE}{Q_CLAIM}"),
    );
    rt.think(&state(1, &[pawn(11, 600)]));
    rt.think(&state(2, &[pawn(11, 600)]));
    assert_eq!(members(&rt, "q"), vec![11]);
    let out = rt.think(&state(3, &[pawn(11, 600), pawn(12, 700)]));
    assert_eq!(alloc_joins(&out.inputs, "p"), vec![12], "{:?}", out.inputs);
    assert_eq!(members(&rt, "q"), vec![11]);
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
}

/// a P2 task with `lends bar.one` holds two fighters; the P0 task that wants 2 takes one (`via: "loan"`), not two.
#[test]
fn a_loan_from_a_lending_task() {
    let mut rt = load(
        &texts(
            "  priority P0\n  wants    main_group: bar.n own_unit\n",
            "  priority P2\n  lends    bar.one\n",
        ),
        &format!("{START_Q}{START_P_LATE}{Q_CLAIM}"),
    );
    let us = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &us));
    rt.think(&state(2, &us));
    assert_eq!(members(&rt, "q"), vec![11, 12]);
    let out = rt.think(&state(3, &us));
    assert_eq!(alloc_joins(&out.inputs, "p"), vec![11], "{:?}", out.inputs);
    let rec = alloc_rec(&out.record, "p");
    assert_eq!(
        rec[0]["units"],
        serde_json::json!([[11, "loan"]]),
        "{rec:?}"
    );
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["loop"], "q");
    assert_eq!(leaves[0]["why"], "taken by p (alloc) (lends)");
    assert_eq!(rt.world.tasks.lent.len(), 1);
    assert_eq!(members(&rt, "q"), vec![12]);
}

/// `min wants` with 1 of 2 free: no member, `refused: "min"`; with 2 it gets both; a task with members keeps them below
/// its minimum.
#[test]
fn min_wants_refuses_a_new_task_that_gets_fewer() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  min      wants\n",
            "",
        ),
        START_P,
    );
    rt.think(&state(1, &[pawn(11, 600)]));
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    assert!(alloc_joins(&out.inputs, "p").is_empty(), "{:?}", out.inputs);
    let rec = alloc_rec(&out.record, "p");
    assert_eq!(rec.len(), 1, "{:?}", out.record["tasks_alloc"]);
    assert_eq!(rec[0]["refused"], "min");
    assert!(!rt.world.owners.of.contains_key(&11));
    let out = rt.think(&state(3, &[pawn(11, 600), pawn(12, 700)]));
    assert_eq!(
        alloc_joins(&out.inputs, "p"),
        vec![11, 12],
        "{:?}",
        out.inputs
    );
    // one dies: the task keeps the other, below its minimum
    let out = rt.think(&state(4, &[pawn(12, 700)]));
    assert_eq!(members(&rt, "p"), vec![12]);
    assert!(
        alloc_rec(&out.record, "p").is_empty(),
        "{:?}",
        out.record["tasks_alloc"]
    );
}

/// `pace bar.p` (1) with 3 free: one new member a think.
#[test]
fn pace_limits_new_members_a_think() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.three own_unit\n  pace     bar.p\n",
            "",
        ),
        START_P,
    );
    let us = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &us));
    for (seq, unit) in [(2, 11), (3, 12), (4, 13)] {
        let out = rt.think(&state(seq, &us));
        assert_eq!(
            alloc_joins(&out.inputs, "p"),
            vec![unit],
            "think {seq}: {:?}",
            out.inputs
        );
    }
    assert_eq!(members(&rt, "p"), vec![11, 12, 13]);
}

/// `give by dist(pos(U), P)`: the nearest to the key join first (not the lowest ids).
#[test]
fn give_by_orders_the_candidates() {
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.n own_unit\n  give by  dist(pos(U), P)\n",
            "",
        ),
        START_P,
    );
    let us = [pawn(11, 1500), pawn(12, 1100), pawn(13, 700), pawn(14, 900)];
    rt.think(&state(1, &us));
    let out = rt.think(&state(2, &us));
    let mut got = alloc_joins(&out.inputs, "p");
    got.sort_unstable();
    assert_eq!(got, vec![13, 14], "{:?}", out.inputs);
}

/// Phase 2a's classes and `give by` keys read first on the decide threads give the allocation of the keys read in each
/// choice one after another (one thread), think by think: a P2 task `q` with `lends 1` holds two fighters, a P0
/// task `p` that wants two by distance takes a loan and the nearest free ones as they come. The threaded path ran at
/// every think with a want, the sequential never.
#[test]
fn the_threaded_keys_give_the_sequential_allocation() {
    let run = |seq: bool| {
        let mut rt = load(
            &texts(
                "  priority P0\n  wants    main_group: bar.n own_unit\n  give by  dist(pos(U), P)\n",
                "  priority P2\n  lends    bar.one\n",
            ),
            &format!("{START_Q}{START_P_LATE}{Q_CLAIM}"),
        );
        rt.decide_threads = if seq { 1 } else { 4 };
        let mut seen = Vec::new();
        let mut us = vec![pawn(11, 600), pawn(12, 700)];
        for k in 1..=6 {
            us.push(pawn(20 + k, 1500 - 100 * k));
            let out = rt.think(&state(k, &us));
            let orders: Vec<String> = out.orders.iter().map(|o| o.to_json().to_string()).collect();
            let lines: Vec<String> = out.inputs.iter().map(|v| v.to_string()).collect();
            seen.push((orders, out.record["tasks_alloc"].to_string(), lines));
        }
        (seen, members(&rt, "p"), members(&rt, "q"), rt.keys_parallel)
    };
    let (seq, par) = (run(true), run(false));
    for (k, (a, b)) in seq.0.iter().zip(&par.0).enumerate() {
        assert_eq!(a, b, "think {}", k + 1);
    }
    assert_eq!((&seq.1, &seq.2), (&par.1, &par.2), "the members at the end");
    assert_eq!(seq.1.len(), 2, "p holds two: {:?}", seq.1);
    assert!(
        seq.0.iter().any(|t| t.1.contains("loan")),
        "a loan was taken: {:?}",
        seq.0
    );
    assert_eq!(seq.3, 0, "one thread reads every key in its choice");
    assert!(
        par.3 >= 4,
        "the threads read the keys at every think p ran: {}",
        par.3
    );
}

/// a member of a P3 squad mission joins a P1 task (`via: "lower"`) and leaves its squad by the think's end (the owner
/// table's release, as a claim's).
#[test]
fn a_squad_member_of_a_lower_priority_is_taken() {
    let form = "query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters form a low squad before p runs\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_low) if count(k_free) > 0 and count(live_keys(p)) = 0\n  priority P2\n\n";
    let mut rt = load(
        &texts(
            "  priority P1\n  wants    main_group: bar.one own_unit\n",
            "",
        ),
        &format!("{START_P}{form}"),
    );
    rt.think(&state(1, &[pawn(11, 600)]));
    assert!(rt.world.squads.of_unit(11).is_some(), "the squad formed");
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    assert_eq!(alloc_joins(&out.inputs, "p"), vec![11], "{:?}", out.inputs);
    let rec = alloc_rec(&out.record, "p");
    assert_eq!(
        rec[0]["units"],
        serde_json::json!([[11, "lower"]]),
        "{rec:?}"
    );
    assert!(rt.world.squads.of_unit(11).is_none(), "it left its squad");
    assert_eq!(members(&rt, "p"), vec![11]);
}
