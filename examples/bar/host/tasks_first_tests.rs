// SPDX-License-Identifier: MIT OR Apache-2.0
//! "P0 claims first": a task's allocation in phase 2a and the rules' claims in decide keep the priority order as if
//! both were decided together: a unit the allocation took this think is free to the owner reads of a form of a strictly
//! higher priority than the task's (`free(U)` true), and that form's claim takes it from the task in the arbiter
//! (`leave why: "taken by FORM (claims first)"`) whatever the task's policy; a form of the task's or a lower priority
//! reads the table as the allocation left it.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines given).
fn texts(p_lines: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic that wants units\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

const GLUE: &str = "binding bar {\n  enum j_tag { own_r0, own_r2 };\n}\n\n";

/// `p` started at our start once, at the first think (it runs from the second).
const START_P: &str = "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// Our finished free fighters, read by both claiming rules (one query: the think cache keeps one value per reader
/// class).
const T_FREE: &str = "query t_free: set(own_unit) = {U in own(combat) : U.done and free(U)}\n\n";

/// A P0 rule claims our finished free fighters (and keeps those it holds).
const R0: &str = "rule r0_take \"a P0 claim on our free fighters\"\n  scope    any\n  each     U in own(combat) : U in t_free or owned_by(U, own_r0)\n  claims   unit(U, as: own_r0)\n  do       stop(unit: U)\n  priority P0\n\n";

/// A P2 rule claims our finished free fighters.
const R2: &str = "rule r2_take \"a P2 claim on our free fighters\"\n  scope    any\n  each     U in t_free\n  claims   unit(U, as: own_r2)\n  do       stop(unit: U)\n  priority P2\n\n";

const PARAMS: &str =
    "[bar]\nroot_s = 1\nthink_s = 1\none = 1\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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
            text: format!("{GLUE}{T_FREE}{rules}"),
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

/// A Pawn of ours, finished (`build` 1) or still being built.
fn pawn(id: i64, x: i64, build: f64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":2000,"hp":370,"max_hp":370,"build":{build},"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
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

/// The members of the started instance of `p` (by the store).
fn members(rt: &Runtime) -> Vec<i64> {
    let li = rt.world.tasks.by_name["p"];
    let Some((&id, _)) = rt.world.tasks.insts.iter().find(|(_, j)| j.li == li) else {
        return Vec::new();
    };
    rt.world.tasks.members_of(&rt.world.owners, id)
}

/// Pawn 11 still being built at the first think (p starts), finished at the second: freed this think, p's
/// allocation (P1, room for one) takes it in phase 2a, and `p_lines`' task meets `rules` in decide.
fn second_think(p_lines: &str, rules: &str) -> (Runtime, crate::runtime::ThinkOut) {
    let mut rt = load(&texts(p_lines), &format!("{START_P}{rules}"));
    rt.think(&state(1, &[pawn(11, 600, 0.5)]));
    assert!(members(&rt).is_empty());
    let out = rt.think(&state(2, &[pawn(11, 600, 1.0)]));
    let joins: Vec<i64> = handoffs(&out.inputs, "join")
        .into_iter()
        .filter(|j| j["loop"] == "p" && j["via"] == "alloc")
        .map(|j| j["unit"].as_i64().unwrap())
        .collect();
    assert_eq!(
        joins,
        vec![11],
        "p's allocation took it in 2a: {:?}",
        out.inputs
    );
    (rt, out)
}

/// A unit freed this think, a P1 task with room, a P0 rule that claims it: the P0 rule gets it the same think (without
/// the claims-first rule its `free(U)` reads false after the allocation, so its claim never forms and the task keeps
/// the unit). The task that never kept a member raises no `emptied` at the next think.
#[test]
fn a_p0_claim_takes_the_unit_a_p1_task_was_allocated_this_think() {
    let (mut rt, out) = second_think(
        "  priority P1\n  wants    main_group: bar.one own_unit\n",
        R0,
    );
    let o = &rt.world.owners.of[&11];
    assert_eq!(
        (o.tag_name.as_str(), o.priority),
        ("own_r0", 0),
        "the P0 claim holds it: {:?}",
        out.inputs
    );
    assert!(members(&rt).is_empty());
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["loop"], "p");
    assert_eq!(leaves[0]["unit"], 11);
    assert_eq!(leaves[0]["why"], "taken by r0_take (claims first)");
    let stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stopped, vec![11], "{:?}", out.record["orders"]);
    // the next think: the P0 claim keeps it, the task does not take it, and no `emptied`
    let out = rt.think(&state(3, &[pawn(11, 600, 1.0)]));
    assert_eq!(rt.world.owners.of[&11].tag_name, "own_r0");
    assert!(members(&rt).is_empty());
    assert!(
        handoffs(&out.inputs, "emptied").is_empty(),
        "{:?}",
        out.inputs
    );
}

/// Lower priorities stay as they are: in the same think a P2 rule reading the same query sees the unit the P1 task
/// took (no claim, so no refusal), while the P0 rule sees it free and takes it.
#[test]
fn a_lower_claim_still_reads_the_allocation() {
    let (rt, out) = second_think(
        "  priority P1\n  wants    main_group: bar.one own_unit\n",
        &format!("{R0}{R2}"),
    );
    assert_eq!(
        rt.world.owners.of[&11].tag_name, "own_r0",
        "{:?}",
        out.inputs
    );
    assert_eq!(
        rt.world.owners.stats.refused, 0,
        "the P2 rule made no claim: {:?}",
        out.record
    );
    // the P2 rule alone: the task keeps its member (a P1 task takes a unit a P2 rule wanted)
    let (rt, out) = second_think(
        "  priority P1\n  wants    main_group: bar.one own_unit\n",
        R2,
    );
    assert_eq!(members(&rt), vec![11], "{:?}", out.inputs);
    assert_eq!(rt.world.owners.stats.refused, 0, "{:?}", out.record);
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
}

/// A task's policy protects members it holds, not this think's allocation: a P0 claim takes the unit a P1
/// `yields never` task was allocated this think.
#[test]
fn claims_first_passes_the_tasks_policy() {
    let (rt, out) = second_think(
        "  priority P1\n  yields   never\n  wants    main_group: bar.one own_unit\n",
        R0,
    );
    assert_eq!(
        rt.world.owners.of[&11].tag_name, "own_r0",
        "{:?}",
        out.inputs
    );
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by r0_take (claims first)");
}
