// SPDX-License-Identifier: MIT OR Apache-2.0
//! Build `to:`: a granted `build(unit: F, type: T, at: P, to: J)` in the arbiter waits as an entry on factory `F`
//! (`build_to`); when `F`'s `building` becomes a unit of an entry's type it has not built before, the first such entry
//! links that unit to the task (`born_to`, a handover `why: "build"`, `join via: "build"`); an entry is dropped
//! (`build_to_dropped`) when its task ended, when the factory is lost, or when the factory, with nothing pending,
//! neither builds nor queues the type any more. `ordered_to(J, T)` counts the entries not yet linked. The fixtures copy
//! `tasks_members_tests.rs`: a root, an army `for self` that spawns the tactic `p` `for started`, a `start` rule; the
//! army's rules order factory 50 (an `armvp`, making an `armstump` (the kind `stout`) and an `armflash` (the cheapest
//! `armada` option)) to build `to:` the task. The states are the test's own: the factory's `building`, `pending` and
//! `production` as each think needs them.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime, ThinkOut};

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines and assess given), as in
/// `tasks_members_tests.rs`.
fn texts(p_lines: &str, p_assess: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{p_assess}\n"
    )
}

const GLUE: &str = "binding bar {\n  fact j_two(point);\n  fact j_one(point);\n}\n\n\
rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n";

/// The army orders the idle factory to build a Stout `to:` the task, while the task waits for no build and has
/// no member yet (in the task's first second only, so a dropped entry is not ordered again).
const BUILD_A: &str = "\nrule j_build_a \"the army orders a Stout for the task\"\n  scope    any\n  each     F in own(factory) : F.done and F.idle and live(p, my_start(self)) and started_s(p, my_start(self)) <= bar.one_s and ordered_to(task_of(p, my_start(self)), none) = 0 and count(task_units(task_of(p, my_start(self)))) = 0\n  do       build(unit: F, type: option_of(F, stout), at: pos(F), to: task_of(p, my_start(self)))\n  priority P2\n";

/// Then a second type (the cheapest `armada` option, the flash), once one Stout waits.
const BUILD_B: &str = "\nrule j_build_b \"the army orders a second unit for the task\"\n  scope    any\n  each     F in own(factory) : F.done and F.idle and live(p, my_start(self)) and ordered_to(task_of(p, my_start(self)), option_of(F, stout)) = bar.one and ordered_to(task_of(p, my_start(self)), option_of(F, armada)) = 0 and count(task_units(task_of(p, my_start(self)))) = 0\n  do       build(unit: F, type: option_of(F, armada), at: pos(F), to: task_of(p, my_start(self)))\n  priority P2\n";

/// The task notes the count of builds still waiting for it.
const COUNT: &str = "\nrule p_two \"two builds wait\"\n  scope    any\n  in       p\n  do       mark j_two(P) for bar.think_s if ordered_to(my_task(), none) = bar.two\n  priority P3\n\n\
rule p_one \"one build waits\"\n  scope    any\n  in       p\n  do       mark j_one(P) for bar.think_s if ordered_to(my_task(), none) = bar.one\n  priority P3\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none = 1\ntwo = 2\none_s = 1\ntwo_s = 2\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armvp","factory":true,"builder":true,"metal":500,"max_hp":3000,"build_options":["armstump","armflash"]},{"name":"armstump","speed":70,"weapons":1,"ground_weapons":1,"metal":200,"max_hp":800},{"name":"armflash","speed":100,"weapons":1,"ground_weapons":1,"metal":100,"max_hp":500}]"#;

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

/// Factory 50 as a state shows it: what it builds, its queue, the orders on their way and its production list
/// (`production` a JSON array of `{"def", "n"}`).
fn factory(idle: bool, building: i64, queue: i64, pending: i64, production: &str) -> String {
    format!(
        r#"{{"id":50,"def":"armvp","x":500,"z":2000,"hp":3000,"max_hp":3000,"build":1,"queue":{queue},"pending":{pending},"idle":{idle},"building":{building},"production":{production},"vx":0,"vz":0}}"#
    )
}

/// A unit under construction (not done), as the bridge shows the one a factory builds.
fn born(id: i64, def: &str) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":560,"z":2000,"hp":100,"max_hp":800,"build":0,"queue":0,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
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

/// The task instance `id` of the `start` line of a think.
fn started_id(out: &ThinkOut) -> u32 {
    handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap() as u32
}

/// The factory's waiting entries, by type name.
fn waiting(rt: &Runtime) -> Vec<String> {
    rt.world
        .tasks
        .builds
        .get(&50)
        .map(|v| {
            v.iter()
                .map(|b| rt.world.types[b.ty].def.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The unit is held by the task `id` as its member under `task_member`.
fn member_of(rt: &Runtime, u: i64, id: u32) -> bool {
    rt.world.owners.of.get(&u).is_some_and(|o| {
        o.kind == crate::owners::Kind::Grant
            && o.tag_name == "task_member"
            && o.holder.as_ref().and_then(|h| h.inst) == Some(id)
    })
}

/// Thinks 1 (the start), 2 (the army orders a Stout `to:` the task) and 3 (a flash ordered too, while the
/// Stout waits in the factory's production): the two entries in the arbiter's order.
fn two_entries() -> (Runtime, u32, Vec<ThinkOut>) {
    let mut rt = load(&texts("", "   {}"), &format!("{BUILD_A}{BUILD_B}{COUNT}"));
    let outs: Vec<ThinkOut> = vec![
        rt.think(&state(1, &[factory(true, -1, 0, 0, "[]")])),
        rt.think(&state(2, &[factory(true, -1, 0, 0, "[]")])),
        rt.think(&state(
            3,
            &[factory(true, -1, 1, 1, r#"[{"def":"armstump","n":1}]"#)],
        )),
    ];
    let id = started_id(&outs[0]);
    (rt, id, outs)
}

/// factory 50 ordered `build(..., to: task_of(p, K))`: the next state shows it building 77 of the type: `born_to` 77,
/// `join via: "build"`, and 77 is the task's member under `task_member`.
#[test]
fn a_build_to_a_task_links_the_factorys_next_unit() {
    let mut rt = load(&texts("", "   {}"), BUILD_A);
    let out = rt.think(&state(1, &[factory(true, -1, 0, 0, "[]")]));
    let id = started_id(&out);
    let out = rt.think(&state(2, &[factory(true, -1, 0, 0, "[]")]));
    let orders: Vec<&Value> = out.record["orders"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["unit"] == 50 && o["cmd"] == "build")
        .collect();
    assert_eq!(orders.len(), 1, "{:?}", out.record["orders"]);
    let tos = handoffs(&out.inputs, "build_to");
    assert_eq!(tos.len(), 1, "{:?}", out.inputs);
    assert_eq!(tos[0]["factory"], 50);
    assert_eq!(tos[0]["type"], "armstump");
    assert_eq!(tos[0]["loop"], "p");
    assert_eq!(tos[0]["id"].as_u64(), Some(id as u64));
    assert_eq!(tos[0]["by"], "j_build_a");
    assert_eq!(waiting(&rt), ["armstump"], "the entry waits for its unit");
    let us = [
        factory(false, 77, 1, 0, r#"[{"def":"armstump","n":1}]"#),
        born(77, "armstump"),
    ];
    let out = rt.think(&state(3, &us));
    let borns = handoffs(&out.inputs, "born_to");
    assert_eq!(borns.len(), 1, "{:?}", out.inputs);
    assert_eq!(borns[0]["unit"], 77);
    assert_eq!(borns[0]["factory"], 50);
    assert_eq!(borns[0]["type"], "armstump");
    assert_eq!(borns[0]["loop"], "p");
    assert_eq!(borns[0]["id"].as_u64(), Some(id as u64));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 77);
    assert_eq!(joins[0]["via"], "build");
    let hand: Vec<&Value> = out
        .inputs
        .iter()
        .filter(|v| v["t"] == "handover" && v["unit"] == 77)
        .collect();
    assert_eq!(hand.len(), 1, "{:?}", out.inputs);
    assert_eq!(hand[0]["from"], "free");
    assert_eq!(hand[0]["why"], "build");
    assert!(
        hand[0]["to"].as_str().unwrap().contains("task_member"),
        "{hand:?}"
    );
    assert!(member_of(&rt, 77, id), "77 is the task's member");
    let o = &rt.world.owners.of[&77];
    assert_eq!(o.granted_by, "build");
    assert_eq!(o.form, "p (build)");
    assert!(waiting(&rt).is_empty(), "the entry is linked");
}

/// two entries (types A, B); the factory builds B first: B's entry (the first of its type) links, A's waits; then the
/// factory builds A and A's entry links.
#[test]
fn the_first_entry_of_the_type_is_taken() {
    let (mut rt, id, outs) = two_entries();
    assert_eq!(
        waiting(&rt),
        ["armstump", "armflash"],
        "both entries wait, in order"
    );
    let tos = handoffs(&outs[2].inputs, "build_to");
    assert_eq!(tos.len(), 1, "{:?}", outs[2].inputs);
    assert_eq!(tos[0]["type"], "armflash");
    let us = [
        factory(
            false,
            78,
            2,
            0,
            r#"[{"def":"armflash","n":1},{"def":"armstump","n":1}]"#,
        ),
        born(78, "armflash"),
    ];
    let out = rt.think(&state(4, &us));
    let borns = handoffs(&out.inputs, "born_to");
    assert_eq!(borns.len(), 1, "{:?}", out.inputs);
    assert_eq!(borns[0]["unit"], 78);
    assert_eq!(borns[0]["type"], "armflash");
    assert!(member_of(&rt, 78, id), "the flash is the task's member");
    assert_eq!(waiting(&rt), ["armstump"], "the Stout's entry still waits");
    assert!(!rt.world.owners.of.contains_key(&77));
    let us = [
        factory(false, 77, 1, 0, r#"[{"def":"armstump","n":1}]"#),
        born(77, "armstump"),
        born(78, "armflash"),
    ];
    let out = rt.think(&state(5, &us));
    let borns = handoffs(&out.inputs, "born_to");
    assert_eq!(borns.len(), 1, "{:?}", out.inputs);
    assert_eq!(borns[0]["unit"], 77);
    assert!(member_of(&rt, 77, id), "the Stout is the task's member too");
    assert!(waiting(&rt).is_empty());
}

/// `ordered_to` counts the waiting entries: 2 while both wait, then 1 after the flash links.
#[test]
fn ordered_to_counts_the_waiting_entries() {
    let (mut rt, _id, _outs) = two_entries();
    assert_eq!(waiting(&rt).len(), 2, "two entries wait");
    // The next think, still nothing built: the task's own rules read the count 2.
    let out = rt.think(&state(
        4,
        &[factory(
            true,
            -1,
            2,
            1,
            r#"[{"def":"armstump","n":1},{"def":"armflash","n":1}]"#,
        )],
    ));
    assert_eq!(waiting(&rt).len(), 2, "both entries still wait");
    assert!(marked(&out.record, "j_two"), "{:?}", out.record["marks"]);
    assert!(!marked(&out.record, "j_one"), "{:?}", out.record["marks"]);
    let us = [
        factory(
            false,
            78,
            2,
            0,
            r#"[{"def":"armflash","n":1},{"def":"armstump","n":1}]"#,
        ),
        born(78, "armflash"),
    ];
    let out = rt.think(&state(5, &us));
    assert_eq!(waiting(&rt), ["armstump"], "one entry waits after the link");
    assert!(marked(&out.record, "j_one"), "{:?}", out.record["marks"]);
    assert!(!marked(&out.record, "j_two"), "{:?}", out.record["marks"]);
}

/// the task ends before the factory starts its unit: the entry is dropped `its task ended` at the next think's pre-steps, and the
/// unit the factory then builds is free.
#[test]
fn an_entry_of_an_ended_task_is_dropped() {
    let mut rt = load(
        &texts("", "\n    abort    when started_s() >= bar.two_s"),
        BUILD_A,
    );
    let out = rt.think(&state(1, &[factory(true, -1, 0, 0, "[]")]));
    let id = started_id(&out);
    let _ = id;
    rt.think(&state(2, &[factory(true, -1, 0, 0, "[]")]));
    assert_eq!(waiting(&rt), ["armstump"], "the entry waits");
    let out = rt.think(&state(
        3,
        &[factory(true, -1, 1, 1, r#"[{"def":"armstump","n":1}]"#)],
    ));
    assert_eq!(handoffs(&out.inputs, "end").len(), 1, "{:?}", out.inputs);
    assert_eq!(
        waiting(&rt),
        ["armstump"],
        "the entry is dropped at the next J-pre"
    );
    let us = [
        factory(false, 77, 1, 0, r#"[{"def":"armstump","n":1}]"#),
        born(77, "armstump"),
    ];
    let out = rt.think(&state(4, &us));
    let drops = handoffs(&out.inputs, "build_to_dropped");
    assert_eq!(drops.len(), 1, "{:?}", out.inputs);
    assert_eq!(drops[0]["factory"], 50);
    assert_eq!(drops[0]["type"], "armstump");
    assert_eq!(drops[0]["why"], "its task ended");
    assert!(
        handoffs(&out.inputs, "born_to").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(!rt.world.owners.of.contains_key(&77), "the unit is free");
    assert!(waiting(&rt).is_empty());
}

/// the factory's production empties without the type (nothing pending, nothing built): the entry is dropped `left the
/// queue unbuilt`.
#[test]
fn an_entry_left_unbuilt_is_dropped() {
    let mut rt = load(&texts("", "   {}"), BUILD_A);
    rt.think(&state(1, &[factory(true, -1, 0, 0, "[]")]));
    rt.think(&state(2, &[factory(true, -1, 0, 0, "[]")]));
    assert_eq!(waiting(&rt), ["armstump"], "the entry waits");
    let out = rt.think(&state(3, &[factory(true, -1, 0, 0, "[]")]));
    let drops = handoffs(&out.inputs, "build_to_dropped");
    assert_eq!(drops.len(), 1, "{:?}", out.inputs);
    assert_eq!(drops[0]["factory"], 50);
    assert_eq!(drops[0]["type"], "armstump");
    assert_eq!(drops[0]["loop"], "p");
    assert_eq!(drops[0]["why"], "left the queue unbuilt");
    assert!(waiting(&rt).is_empty(), "no entry waits");
}
