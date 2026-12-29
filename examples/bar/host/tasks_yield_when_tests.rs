// SPDX-License-Identifier: MIT OR Apache-2.0
//! A conditional yield (`yields ... T(X) ... when C`, on the allocation's take and on a claim), a first group's value
//! floor (`min until C`), a task's key (`key_of(J, T)`), and `pace` read every think.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` (it runs the rest) that spawns the tactic `p`, and `q` where given, `for started`.
fn texts(p_lines: &str, q_lines: Option<&str>) -> String {
    let q_spawn = if q_lines.is_some() {
        "  spawn    tactic q for started\n"
    } else {
        ""
    };
    let q = q_lines.map_or_else(String::new, |q| {
        format!("\ntactic q(P: point) \"a second started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{q}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
    });
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n{q_spawn}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{q}"
    )
}

const GLUE: &str = "binding bar {\n  enum j_tag { own_r0, own_r2 };\n}\n\ndefine p_val(G: group): metal = sum over V in G of type_of(V).cost\n\n";

/// `p` started at our start once, at the first think (it runs from the second).
const START_P: &str = "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// `q` started at our start at the first think; `p` at the second (when `q` runs).
const START_QP: &str = "rule j_start_q \"start q once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\n\
rule j_start_p \"start p once q runs\"\n  scope    any\n  do       start p(my_start(self)) if live(q, my_start(self)) and ended_s(p, my_start(self)) = none\n  priority P2\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none = 1\nfive = 5\nneed2_metal = 108\nbig_metal = 1000\npace_s = 1.5\nyes_elmos = 200\nno_elmos = 50\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

/// A finished Pawn of ours at `x` (z 2000; our start is (500, 2000)).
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

fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

/// The running instance of the task loop `name` (the first by id).
fn task(rt: &Runtime, name: &str) -> Option<u32> {
    let li = rt.world.tasks.by_name[name];
    rt.world
        .tasks
        .insts
        .iter()
        .find(|(_, j)| j.li == li)
        .map(|(&id, _)| id)
}

fn members(rt: &Runtime, name: &str) -> Vec<i64> {
    task(rt, name).map_or_else(Vec::new, |id| {
        rt.world.tasks.members_of(&rt.world.owners, id)
    })
}

/// The decisions of `rule` in a think's record.
fn decisions<'a>(record: &'a Value, rule: &str) -> Vec<&'a Value> {
    record["decisions"].as_array().map_or_else(Vec::new, |v| {
        v.iter().filter(|d| d["rule"] == rule).collect()
    })
}

/// The allocation's take: q (P2) holds Pawn 11, 100 elmos from p's key (our start), and `yields only to p(K) when
/// dist(pos(U), K) <= R`. With R 200 p (P1) takes it (`taken by p (alloc) (yields to)`); with R 50 the condition fails,
/// q yields to nobody and p takes nothing.
#[test]
fn a_conditional_yield_lets_the_task_take_only_while_it_holds() {
    for (r, took) in [("yes_elmos", true), ("no_elmos", false)] {
        let q = format!("  priority P2\n  yields   only to p(K) when dist(pos(U), K) <= bar.{r}\n  wants    main_group: bar.one own_unit\n");
        let p = "  priority P1\n  wants    main_group: bar.one own_unit\n";
        let mut rt = load(&texts(p, Some(&q)), START_QP);
        let units = [pawn(11, 600)];
        rt.think(&state(1, &units));
        rt.think(&state(2, &units));
        assert_eq!(members(&rt, "q"), vec![11]);
        let out = rt.think(&state(3, &units));
        assert!(task(&rt, "p").is_some(), "p runs");
        if took {
            assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
            let leaves = handoffs(&out.inputs, "leave");
            assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
            assert_eq!(leaves[0]["why"], "taken by p (alloc) (yields to)");
        } else {
            assert!(members(&rt, "p").is_empty(), "{:?}", out.inputs);
            assert_eq!(members(&rt, "q"), vec![11], "{:?}", out.inputs);
        }
    }
}

/// A claim: p's own rule (P1, in p: its instance's key is our start) claims q's Pawn; q (P2) `yields only to p(K) when
/// ...`. Within R the claim takes it (`taken by p_take (yields to)`); beyond R the claim is refused (`yields only to`)
/// and q keeps it.
#[test]
fn a_conditional_yield_reads_the_claimants_key() {
    let take = "rule p_take \"p claims q's fighters\"\n  scope    any\n  in       p\n  each     U in own(combat) : U.done and task_of_unit(U) != none and instance_of(task_of_unit(U), q)\n  claims   unit(U, as: own_r0)\n  do       stop(unit: U)\n  priority P1\n\n";
    for (r, took) in [("yes_elmos", true), ("no_elmos", false)] {
        let q = format!("  priority P2\n  yields   only to p(K) when dist(pos(U), K) <= bar.{r}\n  wants    main_group: bar.one own_unit\n");
        let mut rt = load(&texts("", Some(&q)), &format!("{START_QP}{take}"));
        let units = [pawn(11, 600)];
        rt.think(&state(1, &units));
        rt.think(&state(2, &units));
        assert_eq!(members(&rt, "q"), vec![11]);
        let out = rt.think(&state(3, &units));
        let d = decisions(&out.record, "p_take");
        assert_eq!(d.len(), 1, "{:?}", out.record["decisions"]);
        if took {
            assert_eq!(d[0]["outcome"], "fired", "{:?}", d[0]);
            assert_eq!(rt.world.owners.of[&11].tag_name, "own_r0");
            let leaves = handoffs(&out.inputs, "leave");
            assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
            assert_eq!(leaves[0]["why"], "taken by p_take (yields to)");
        } else {
            assert_eq!(d[0]["outcome"], "refused", "{:?}", d[0]);
            assert!(
                d[0]["reason"]
                    .as_str()
                    .unwrap_or("")
                    .contains("(yields only to)"),
                "{:?}",
                d[0]
            );
            assert_eq!(members(&rt, "q"), vec![11], "{:?}", out.inputs);
        }
    }
}

/// `min until p_val(main_group) >= 108` (two Pawns) on a want of five: with one Pawn the first group is refused
/// (`tasks_alloc` `refused: "min"`) and p takes nothing; with two it takes both.
#[test]
fn min_until_takes_a_first_group_only_where_it_holds() {
    let p = "  priority P1\n  wants    main_group: bar.five own_unit\n  min      until p_val(main_group) >= bar.need2_metal\n";
    let mut rt = load(&texts(p, None), START_P);
    let one = [pawn(11, 600)];
    rt.think(&state(1, &one));
    let out = rt.think(&state(2, &one));
    assert!(task(&rt, "p").is_some(), "p runs");
    assert!(members(&rt, "p").is_empty(), "{:?}", out.inputs);
    let refused = out.record["tasks_alloc"]
        .as_array()
        .is_some_and(|v| v.iter().any(|e| e["refused"] == "min"));
    assert!(refused, "{}", out.record["tasks_alloc"]);
    let two = [pawn(11, 600), pawn(12, 700)];
    let out = rt.think(&state(3, &two));
    assert_eq!(members(&rt, "p"), vec![11, 12], "{:?}", out.inputs);
}

/// `key_of(task_of_unit(U), p)` is p's key (our start) for p's member, and `key_of(J, q)` of p's task is none (another
/// tactic's).
#[test]
fn key_of_reads_a_tasks_key() {
    let p = "  priority P1\n  wants    main_group: bar.one own_unit\n";
    let q = "  priority P2\n";
    let reads = "rule r_key \"the members of p at our start\"\n  scope    any\n  each     U in own(combat) : key_of(task_of_unit(U), p) = my_start(self)\n  do       stop(unit: U)\n  priority P0\n\n\
rule r_other \"a member of p read as q's\"\n  scope    any\n  each     U in own(combat) : key_of(task_of_unit(U), q) != none\n  do       stop(unit: U)\n  priority P0\n\n";
    let mut rt = load(&texts(p, Some(q)), &format!("{START_QP}{reads}"));
    let units = [pawn(11, 600)];
    rt.think(&state(1, &units));
    rt.think(&state(2, &units));
    rt.think(&state(3, &units));
    assert_eq!(members(&rt, "p"), vec![11]);
    let out = rt.think(&state(4, &units));
    let fired = |rule: &str| {
        decisions(&out.record, rule)
            .iter()
            .any(|d| d["outcome"] == "fired")
    };
    assert!(fired("r_key"), "{}", out.record["decisions"]);
    assert!(!fired("r_other"), "{}", out.record["decisions"]);
}

/// `pace` is read every think in the task's frame with its key, so a query may give it; none is no cap that think. p's
/// pace is 1 while it is younger than `pace_s`, then none: it takes one Pawn at its first run and the other two at the
/// next. This pins the meaning.
#[test]
fn pace_is_read_every_think() {
    let p = "  priority P1\n  pace     p_pace(P)\n  wants    main_group: until p_val(main_group) >= bar.big_metal of own_unit\n";
    let pace = "query p_pace(P: point): 1 =\n    1    if started_s(p, P) < bar.pace_s;\n    none otherwise\n\n";
    let mut rt = load(&texts(p, None), &format!("{START_P}{pace}"));
    let units = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &units));
    let out = rt.think(&state(2, &units));
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    let out = rt.think(&state(3, &units));
    assert_eq!(members(&rt, "p"), vec![11, 12, 13], "{:?}", out.inputs);
}
