// SPDX-License-Identifier: MIT OR Apache-2.0
//! Started instances: `start T(K)` makes an instance with no set, applied after the arbiter's last candidate in its
//! order; it runs from the next full think (due `started`); `for` ends it with `timeout` before the due set, `at least`
//! holds back its `continue while` (its `abort on` still ends it), the cooldown rests its key, and every end keeps its
//! outcome for `ended_as` and `ended_s`.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` (its `assess` given) that spawns the tactic `p` `for started` (its hold lines and
/// assess given), a rule placed in `p` that stops our fighters, and the rest's `glue`.
fn texts(army_assess: &str, p_lines: &str, p_assess: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{army_assess}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{p_assess}\n\n\
rule p_go \"each instance stops our fighters\"\n  scope    any\n  in       p\n  do       stop(unit: U) for U in own(combat)\n  priority P2\n"
    )
}

/// The rule (in the army's `rest`) that starts `p` at our start every think.
const START: &str = "rule j_start \"start p at our start\"\n  scope    any\n  do       start p(my_start(self))\n  priority P2\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nrest_s = 2\nt_s = 2\na_s = 3\na5_s = 5\none_s = 1\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn load(loops: &str, glue: &str) -> Runtime {
    let sources = vec![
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

/// The decisions of a form in a think's record.
fn decisions<'a>(record: &'a Value, rule: &str) -> Vec<&'a Value> {
    record["decisions"]
        .as_array()
        .map(|ds| ds.iter().filter(|d| d["rule"] == rule).collect())
        .unwrap_or_default()
}

/// Was `fact` marked in this think's record?
fn marked(record: &Value, fact: &str) -> bool {
    record["marks"]
        .as_array()
        .is_some_and(|ms| ms.iter().any(|m| m["fact"] == fact))
}

/// a rule's `start p(X)` at think 1 gives a `start` line naming the rule; the instance's form runs at think 2, due
/// `started`; a start of the live key at the next thinks writes no line.
#[test]
fn a_start_makes_an_instance_without_a_set() {
    let mut rt = load(&texts("   {}", "", "   {}"), START);
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let starts = handoffs(&out.inputs, "start");
    assert_eq!(starts.len(), 1, "{:?}", out.inputs);
    assert_eq!(starts[0]["loop"], "p");
    assert_eq!(starts[0]["by"], "j_start");
    assert_eq!(starts[0]["parent"], "j_army");
    let id = starts[0]["id"].as_u64().expect("an id");
    assert!(
        decisions(&out.record, "p_go").is_empty(),
        "no instance runs in the think of its start: {:?}",
        out.record["decisions"]
    );
    let out = rt.think(&state(2, &us));
    let due: Vec<&Value> = out.record["loops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["loop"] == "p")
        .collect();
    assert_eq!(due.len(), 1, "{:?}", out.record["loops"]);
    assert_eq!(due[0]["due"], "started");
    assert_eq!(due[0]["id"].as_u64(), Some(id));
    let ds = decisions(&out.record, "p_go");
    assert_eq!(ds.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!(ds[0]["id"].as_u64(), Some(id));
    assert!(
        handoffs(&out.inputs, "start").is_empty(),
        "{:?}",
        out.inputs
    );
    let out = rt.think(&state(3, &us));
    assert!(
        handoffs(&out.inputs, "start").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(handoffs(&out.inputs, "start_refused").is_empty());
}

/// with `cooldown bar.rest_s` (2 s), the instance aborts at think 2; a start at think 3 is refused "resting until" its
/// end plus 2 s; the start at that second makes a new instance with a new id.
#[test]
fn a_start_in_the_rest_is_refused() {
    let p = "  cooldown bar.rest_s\n";
    let mut rt = load(
        &texts("   {}", p, "\n    abort    when count(own(combat)) > 0"),
        START,
    );
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let id1 = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap();
    let out = rt.think(&state(2, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    let ended_at = ends[0]["now"].as_i64().unwrap();
    let out = rt.think(&state(3, &us));
    let refused = handoffs(&out.inputs, "start_refused");
    assert_eq!(refused.len(), 1, "{:?}", out.inputs);
    assert_eq!(refused[0]["by"], "j_start");
    assert_eq!(
        refused[0]["why"],
        format!("resting until {}", ended_at + 2).as_str()
    );
    assert!(handoffs(&out.inputs, "start").is_empty());
    let out = rt.think(&state(4, &us));
    let starts = handoffs(&out.inputs, "start");
    assert_eq!(starts.len(), 1, "{:?}", out.inputs);
    assert!(starts[0]["id"].as_u64().unwrap() > id1);
}

/// with `for bar.t` (2 s), the think 2 s after the start ends the instance with `timeout` before any of that think's
/// decisions: its form does not run, and its `end` line comes before the think's new start.
#[test]
fn for_ends_an_instance_with_timeout() {
    let mut rt = load(&texts("   {}", "  for      bar.t_s\n", "   {}"), START);
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let id = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap();
    let started = out.record["now"].as_i64().unwrap();
    let out = rt.think(&state(2, &us));
    assert!(handoffs(&out.inputs, "end").is_empty(), "{:?}", out.inputs);
    let out = rt.think(&state(3, &us));
    assert_eq!(out.record["now"].as_i64().unwrap(), started + 2);
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["id"].as_u64(), Some(id));
    assert_eq!(ends[0]["ended"], "timeout");
    assert_eq!(ends[0]["outcome"], "timeout");
    assert_eq!(ends[0]["age_s"], 2);
    assert!(
        decisions(&out.record, "p_go")
            .iter()
            .all(|d| d["id"].as_u64() != Some(id)),
        "{:?}",
        out.record["decisions"]
    );
    let at = |kind: &str| out.inputs.iter().position(|v| v["kind"] == kind).unwrap();
    assert!(at("end") < at("start"), "{:?}", out.inputs);
}

/// with `at least bar.a` (3 s), a `continue while` that fails is not read before the instance is 3 s old; at 3 s it
/// ends `done`.
#[test]
fn at_least_holds_back_continue_while() {
    let mut rt = load(
        &texts(
            "   {}",
            "  at least bar.a_s\n",
            "\n    continue while count(own(combat)) = 0",
        ),
        START,
    );
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let started = out.record["now"].as_i64().unwrap();
    for seq in 2..=3 {
        let out = rt.think(&state(seq, &us));
        assert!(
            handoffs(&out.inputs, "end").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
    }
    let out = rt.think(&state(4, &us));
    assert_eq!(out.record["now"].as_i64().unwrap(), started + 3);
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "done");
}

/// `at least bar.a5` (5 s) and `abort on member_lost`: the event ends the instance before 5 s, `failed`.
#[test]
fn abort_on_ends_a_young_instance() {
    let mut rt = load(
        &texts(
            "   {}",
            "  at least bar.a5_s\n",
            "\n    continue while count(own(combat)) = 0\n    abort    on member_lost",
        ),
        START,
    );
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let id = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap() as u32;
    // the task's own event, as a member's death raises it: for the instance's next full think
    rt.insts
        .by_id
        .get_mut(&id)
        .expect("the instance")
        .inbox
        .push(("member_lost".into(), 0));
    let out = rt.think(&state(2, &us));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    assert_eq!(ends[0]["outcome"], "abort");
    assert_eq!(ends[0]["age_s"], 1);
}

/// after the timeout, `ended_as(p, K, timeout)` holds and `ended_s(p, K)` counts up from 0.
#[test]
fn outcomes_are_read_after_the_end() {
    let glue = "binding bar {\n  fact j_to(point);\n  fact j_es0(point);\n  fact j_esup(point);\n}\n\n\
rule j_start \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n\
rule j_read \"the outcome reads\"\n  scope    any\n  do       mark j_to(my_start(self)) for bar.think_s if ended_as(p, my_start(self), timeout);\n           mark j_es0(my_start(self)) for bar.think_s if ended_s(p, my_start(self)) = 0;\n           mark j_esup(my_start(self)) for bar.think_s if ended_s(p, my_start(self)) >= bar.one_s\n  priority P3\n";
    let mut rt = load(&texts("   {}", "  for      bar.t_s\n", "   {}"), glue);
    let us = [pawn(11, 600)];
    for seq in 1..=2 {
        let out = rt.think(&state(seq, &us));
        assert!(!marked(&out.record, "j_to"), "{:?}", out.record["marks"]);
    }
    let out = rt.think(&state(3, &us));
    assert_eq!(handoffs(&out.inputs, "end")[0]["ended"], "timeout");
    assert!(marked(&out.record, "j_to"), "{:?}", out.record["marks"]);
    assert!(marked(&out.record, "j_es0"), "{:?}", out.record["marks"]);
    assert!(!marked(&out.record, "j_esup"));
    let out = rt.think(&state(4, &us));
    assert!(marked(&out.record, "j_to"), "{:?}", out.record["marks"]);
    assert!(marked(&out.record, "j_esup"), "{:?}", out.record["marks"]);
    assert!(!marked(&out.record, "j_es0"));
    assert!(handoffs(&out.inputs, "start").is_empty(), "started once");
}

/// the spawning campaign ends (its `continue while` fails): its started instance ends `parent`.
#[test]
fn a_parents_end_ends_started_instances() {
    let mut rt = load(
        &texts("\n    continue while count(own(combat)) > 0", "", "   {}"),
        START,
    );
    let out = rt.think(&state(1, &[pawn(11, 600)]));
    let id = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap();
    let out = rt.think(&state(2, &[]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["id"].as_u64(), Some(id));
    assert_eq!(ends[0]["outcome"], "parent ended");
    assert_eq!(ends[0]["ended"], "parent");
}

/// two rules start two keys in one think, the P2 rule first in the texts: the P1 rule's start is applied first and gets
/// the lower id (the arbiter's order, not the texts' or the keys').
#[test]
fn starts_are_given_ids_in_arbiter_order() {
    let glue = "rule j_late \"P2: start p at our start\"\n  scope    any\n  do       start p(my_start(self))\n  priority P2\n\n\
rule j_early \"P1: start p at the enemy's start\"\n  scope    any\n  do       start p(enemy_start())\n  priority P1\n";
    let mut rt = load(&texts("   {}", "", "   {}"), glue);
    let out = rt.think(&state(1, &[pawn(11, 600)]));
    let starts = handoffs(&out.inputs, "start");
    assert_eq!(starts.len(), 2, "{:?}", out.inputs);
    assert_eq!(starts[0]["by"], "j_early");
    assert_eq!(starts[1]["by"], "j_late");
    assert!(
        starts[0]["id"].as_u64().unwrap() < starts[1]["id"].as_u64().unwrap(),
        "{starts:?}"
    );
}
