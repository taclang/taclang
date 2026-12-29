// SPDX-License-Identifier: MIT OR Apache-2.0
//! The switch, the binding file and the store: `host.tasks = 1` loads `tasks.tacl` after the texts' enum values, the
//! task reads answer from `World::tasks`, and `task_units`/`task_value` read the grants a task instance holds.

use serde_json::Value;
use taclang::compile::{Val, ENUM_KIND};

use crate::binding;
use crate::owners::{Holder, Kind, Owner};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::tasks::TaskInst;

/// A root, an army `for self`, and a tactic spawned `for started` (its instances begin with `start`).
const LOOPS: &str = "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";

/// Facts the reads mark, and rules (in `rest`) that mark them from the task reads and queries.
const GLUE: &str = "binding bar {\n  fact j_notlive(point);\n  fact j_notask(point);\n  fact j_noended(point);\n  fact j_nokeys(point);\n  fact j_member(point);\n  fact j_value(point);\n}\n\n\
rule j_reads \"the task reads with no instance\"\n  scope    any\n  do       mark j_notlive(my_start(self)) for bar.think_s if not live(p, my_start(self));\n           mark j_notask(my_start(self)) for bar.think_s if task_of(p, my_start(self)) = none;\n           mark j_noended(my_start(self)) for bar.think_s if ended_s(p, my_start(self)) = none;\n           mark j_nokeys(my_start(self)) for bar.think_s if count(live_keys(p)) = 0\n  priority P3\n\n\
rule j_members \"the task's members and their value\"\n  scope    any\n  do       mark j_member(my_start(self)) for bar.think_s if count(task_units(task_of(p, my_start(self)))) = 1;\n           mark j_value(my_start(self)) for bar.think_s if task_value(task_of(p, my_start(self))) = bar.jcost_metal\n  priority P3\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\njcost_metal = 54\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

fn runtime() -> Runtime {
    load(LOOPS, GLUE, PARAMS).unwrap_or_else(|e| panic!("{e}"))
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

/// Was `fact` marked in this think's record?
fn marked(record: &Value, fact: &str) -> bool {
    record["marks"]
        .as_array()
        .is_some_and(|ms| ms.iter().any(|m| m["fact"] == fact))
}

/// `host.tasks = 1` without the handovers is refused at load.
#[test]
fn tasks_needs_the_handovers() {
    let params = PARAMS.replace("handover = 1\n", "");
    let e = runtime::load_sources_021(sources(LOOPS, GLUE), &params)
        .err()
        .expect("refused without the handovers")
        .join("\n");
    assert!(
        e.contains("the parameters: host.tasks = 1 needs the handovers (host.handover = 1)"),
        "{e}"
    );
}

/// a tactic spawned `for started` with the switch off is refused by `Runtime::new`.
#[test]
fn a_started_tactic_needs_the_switch() {
    let params = PARAMS.replace("tasks = 1\n", "");
    let loaded = runtime::load_sources_021(sources(LOOPS, ""), &params)
        .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let e = Runtime::new(loaded)
        .err()
        .expect("refused without the switch");
    assert!(
        e.contains(
            "the tactic p is a task (`for started`), which needs host.tasks = 1 (this host)"
        ),
        "{e}"
    );
}

/// The switch moves no number of the texts (the handover test's case): a text enum value keeps its number, and its
/// `micro_note` state's number, with and without `tasks`.
#[test]
fn the_switch_moves_no_number_of_the_texts() {
    let text = "rule j_noting \"every fighter is noted\"\n  scope    any\n  do       micro_note(unit: U, as: j_here, at: pos(U)) for U in own(combat)\n  priority P2\n";
    let glue = "binding bar {\n  enum j_note { j_here, j_there };\n}\n";
    let mut numbers = Vec::new();
    for params in [
        "[host]\nowners = 1\nhandover = 1\n",
        "[host]\nowners = 1\nhandover = 1\ntasks = 1\n",
    ] {
        let mut rt = load(text, glue, params).unwrap_or_else(|e| panic!("{e}"));
        let n = rt.program.enum_code("j_here").unwrap();
        let out = rt.think(&state(1, &[pawn(11, 600)]));
        let states: Vec<String> = out
            .orders
            .iter()
            .filter(|o| o.cmd == "micro_note")
            .map(|o| format!("{:?}", o.state))
            .collect();
        assert_eq!(states.len(), 1, "{:?}", out.orders);
        numbers.push((n, states, rt.program.enums.clone()));
    }
    // a value's code is its name's (`enum_code`), whatever else is loaded
    assert_eq!(numbers[0].0, taclang::binding::enum_code("j_here"));
    assert_eq!(numbers[0].0, numbers[1].0);
    assert_eq!(
        numbers[0].1, numbers[1].1,
        "the switch moves no number of the texts"
    );
    assert!(!numbers[0].2.contains(&"task_member".to_string()));
}

/// with no instance anywhere, the task reads answer false, none, none and empty.
#[test]
fn task_reads_answer_none_with_no_instance() {
    let mut rt = runtime();
    let out = rt.think(&state(1, &[pawn(11, 600)]));
    for fact in ["j_notlive", "j_notask", "j_noended", "j_nokeys"] {
        assert!(
            marked(&out.record, fact),
            "{fact} marked: {:?}",
            out.record["marks"]
        );
    }
    assert!(!marked(&out.record, "j_member") && !marked(&out.record, "j_value"));
}

/// An owner entry `Kind::Grant` held by a task instance (set up here directly, as `start` and claims do) is a member:
/// `task_units(task_of(p, K))` holds its unit and `task_value` is its type's cost.
#[test]
fn task_units_reads_the_grants_of_an_instance() {
    let mut rt = runtime();
    let li = rt.world.tasks.by_name["p"];
    let key = binding::point((500, 2000));
    let id = 9001u32;
    rt.world.tasks.live.insert((li, key.clone()), id);
    rt.world.tasks.insts.insert(
        id,
        TaskInst {
            li,
            key: key.clone(),
            started: 0,
            peak: 54_000,
            lost: 0,
            had_member: true,
            members_last: Default::default(),
            new_this_think: 0,
            gather: None,
            through: None,
            joined: Default::default(),
            joined_at: Default::default(),
        },
    );
    let tag = rt
        .program
        .enum_code("task_member")
        .expect("tasks.tacl's tag");
    rt.world.owners.of.insert(
        11,
        Owner {
            kind: Kind::Grant,
            tag: Val::Ent(ENUM_KIND, tag),
            tag_name: "task_member".into(),
            form: "j_army".into(),
            priority: 1,
            since: 0,
            until: 0,
            think: 0,
            holder: Some(Holder {
                li,
                inst: Some(id),
                label: "p[point 500,2000]".into(),
                loop_name: "p".into(),
                key: Value::String("point 500,2000".into()),
            }),
            granted: true,
            granted_by: "j_army".into(),
            soft: false,
            rescue: false,
        },
    );
    let out = rt.think(&state(1, &[pawn(11, 600)]));
    assert!(marked(&out.record, "j_member"), "{:?}", out.record["marks"]);
    assert!(marked(&out.record, "j_value"), "{:?}", out.record["marks"]);
    // and the reads now see the instance (the same think's, after the setup)
    assert!(!marked(&out.record, "j_notlive") && !marked(&out.record, "j_notask"));
    assert!(!marked(&out.record, "j_nokeys"));
}

/// The task words check with the switch only: `start` loads with `host.tasks = 1` and is check 51 without it (its
/// `subset actions start;` is in `tasks.tacl`).
#[test]
fn the_task_words_check_with_the_switch_only() {
    let start_rule = "\nrule j_start \"start a probe\"\n  scope    any\n  do       start p(my_start(self))\n  priority P2\n";
    let glue = format!("{GLUE}{start_rule}");
    // with the switch: loads, and the store knows the started loop `p`
    let rt = load(LOOPS, &glue, PARAMS).unwrap_or_else(|e| panic!("{e}"));
    assert!(rt.world.tasks.on);
    let li = rt.world.tasks.by_name["p"];
    assert!(
        rt.world.tasks.loops[&li].started,
        "p is a started task loop"
    );
    // without: check 51 names `start`
    let params = PARAMS.replace("tasks = 1\n", "");
    let e = runtime::load_sources_021(sources(LOOPS, &glue), &params)
        .err()
        .expect("refused without the switch")
        .join("\n");
    assert!(e.contains("`start` is a core action"), "{e}");
    assert!(e.contains("subset"), "{e}");
}

// ---- the task reads in the think's cache ----

/// Two rules read a query that iterates and reaches the task reads.
const GLUE_KEPT: &str = "binding bar {\n  fact j_a(point);\n  fact j_b(point);\n}\n\n\
query j_task_units(P: point): set(own_unit) = {U in own(combat) : not live(p, P) and task_of(p, P) = none and U.done}\n\n\
rule j_one \"reads it\"\n  scope    any\n  do       mark j_a(my_start(self)) for bar.think_s if count(j_task_units(my_start(self))) > 0\n  priority P3\n\n\
rule j_two \"reads it again\"\n  scope    any\n  do       mark j_b(my_start(self)) for bar.think_s if count(j_task_units(my_start(self))) > 0\n  priority P3\n";

/// A query that reads the tasks (`live`, `task_of`) is kept by the think's versioned cache as one that reads `since`
/// is: two forms read it, it is computed once (computing it again for each reader costs too much late in a game).
#[test]
fn a_query_that_reads_the_tasks_is_computed_once_a_think() {
    let mut rt = load(LOOPS, GLUE_KEPT, PARAMS).unwrap_or_else(|e| panic!("{e}"));
    // (one thread: the reads are counted on this one)
    rt.decide_threads = 1;
    crate::binding::TEST_READS.with(|r| r.borrow_mut().clear());
    let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    assert!(
        marked(&out.record, "j_a") && marked(&out.record, "j_b"),
        "{:?}",
        out.record["marks"]
    );
    let own =
        crate::binding::TEST_READS.with(|r| r.borrow().get(&binding::Q_OWN).copied().unwrap_or(0));
    assert_eq!(own, 1, "computed once, kept for the second reader");
}

/// A task for every fighter's place; each notes whether it is young (`started_s()`, the evaluating instance's own age)
/// through a query that iterates.
const GLUE_AGE: &str = "binding bar {\n  fact j_young(point);\n  fact j_old(point);\n}\n\n\
query j_fresh: set(own_unit) = {U in own(combat) : started_s() < bar.jfresh_s}\n\n\
rule j_begin \"a task a fighter\"\n  scope    any\n  do       start p(pos(U)) for U in own(combat) if not live(p, pos(U))\n  priority P3\n\n\
rule j_note \"each task's age\"\n  scope    any\n  in       p\n  do       mark j_young(P) for bar.think_s if count(j_fresh) > 0;\n           mark j_old(P) for bar.think_s if count(j_fresh) = 0\n  priority P3\n";

/// `started_s()` without arguments answers for the evaluating instance, so a query reading it is kept for no other
/// form: an old and a young task each read their own age in the same think.
#[test]
fn a_query_that_reads_its_tasks_own_age_is_not_shared() {
    let params = PARAMS.replace("jcost_metal = 54\n", "jcost_metal = 54\njfresh_s = 3\n");
    let mut rt = load(LOOPS, GLUE_AGE, &params).unwrap_or_else(|e| panic!("{e}"));
    rt.decide_threads = 1;
    for k in 1..=4 {
        rt.think(&state(k, &[pawn(11, 600)]));
    }
    rt.think(&state(5, &[pawn(11, 600), pawn(12, 900)]));
    let out = rt.think(&state(6, &[pawn(11, 600), pawn(12, 900)]));
    let at = |fact: &str| -> Vec<String> {
        out.record["marks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["fact"] == fact)
            .map(|m| m.to_string())
            .collect()
    };
    let (young, old) = (at("j_young"), at("j_old"));
    assert!(
        young.len() == 1 && young[0].contains("900"),
        "{young:?} {old:?}"
    );
    assert!(
        old.len() == 1 && old[0].contains("600"),
        "{young:?} {old:?}"
    );
}

// ---- the constraints in the think's cache, the traced values on the decide threads ----

/// A constraint reads a query that iterates our fighters; a rule with `each` stops every fighter (three orders, each
/// asked of the constraint).
const GLUE_CONS: &str = "query j_crowd: 1 = count({U in own(combat) : U.done})\n\n\
constraint j_keep \"no fighter stops in a crowd\"\n  scope    any\n  refuse   stop(unit: U) where j_crowd > bar.j_crowd_n\n  priority P0\n\n\
rule j_all \"every fighter stops\"\n  scope    any\n  each     U in own(combat)\n  do       stop(unit: U)\n  priority P3\n";

/// The constraints read the think's cache: a query a constraint reads is computed once for the three orders it is asked
/// about. Late in a game the constraints otherwise take far more time.
#[test]
fn a_constraints_query_is_computed_once_for_all_orders() {
    for (n, granted) in [(5, 3), (2, 0)] {
        let params = PARAMS.replace(
            "jcost_metal = 54\n",
            &format!("jcost_metal = 54\nj_crowd_n = {n}\n"),
        );
        let mut rt = load(LOOPS, GLUE_CONS, &params).unwrap_or_else(|e| panic!("{e}"));
        rt.decide_threads = 1;
        crate::binding::TEST_READS.with(|r| r.borrow_mut().clear());
        let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 700), pawn(13, 800)]));
        let own = crate::binding::TEST_READS
            .with(|r| r.borrow().get(&binding::Q_OWN).copied().unwrap_or(0));
        assert_eq!(out.orders.len(), granted, "{n}: {:?}", out.orders);
        // the rule's `each` reads our fighters once; the constraint's query once a think, not once an order
        assert_eq!(own, 2, "{n}: own() read");
    }
}

/// Every fighter's place a task; two traced values, one through a task read.
const GLUE_VALUES: &str = "query j_crowd: 1 = count({U in own(combat) : U.done})\n\
query j_tasks: 1 = count(live_keys(p))\n\n\
rule j_begin \"a task a fighter\"\n  scope    any\n  do       start p(pos(U)) for U in own(combat) if not live(p, pos(U))\n  priority P3\n";

/// The traced values evaluated on the decide threads are those evaluated one after another (one thread) at every
/// think, and the threaded path ran.
#[test]
fn the_threaded_traced_values_are_the_sequential_ones() {
    let run = |seq: bool| {
        let mut rt = load(LOOPS, GLUE_VALUES, PARAMS).unwrap_or_else(|e| panic!("{e}"));
        rt.decide_threads = if seq { 1 } else { 4 };
        rt.trace_values = Some(vec!["j_crowd".into(), "j_tasks".into(), "j_none".into()]);
        let mut values = Vec::new();
        let mut us = vec![pawn(11, 600)];
        for k in 1..=4 {
            us.push(pawn(11 + k, 600 + 100 * k));
            values.push(rt.think(&state(k, &us)).record["values"].clone());
        }
        (values, rt.values_parallel)
    };
    let (seq, par) = (run(true), run(false));
    assert_eq!(par.0, seq.0);
    assert_eq!(seq.0[3]["j_crowd"], 5, "{:?}", seq.0);
    assert!(
        seq.0[3]["j_tasks"].as_i64().is_some_and(|n| n > 0),
        "{:?}",
        seq.0
    );
    assert_eq!(
        (seq.1, par.1),
        (0, 4),
        "the threads ran at every think, only with several"
    );
}

/// With `values_after_send` (main's early send) a full think leaves its traced values out of its record and
/// `later_values` reads them after it, before the next state: the values the think records without the switch, at every
/// think; a think that kept none answers none.
#[test]
fn the_traced_values_read_after_the_send_are_the_thinks() {
    let run = |after: bool| {
        let mut rt = load(LOOPS, GLUE_VALUES, PARAMS).unwrap_or_else(|e| panic!("{e}"));
        rt.record_parts = true;
        rt.values_after_send = after;
        rt.trace_values = Some(vec!["j_crowd".into(), "j_tasks".into()]);
        let mut values = Vec::new();
        let mut us = vec![pawn(11, 600)];
        for k in 1..=4 {
            us.push(pawn(11 + k, 600 + 100 * k));
            let out = rt.think(&state(k, &us));
            let in_think = out.parts.as_ref().and_then(|p| p.values.clone());
            assert_eq!(
                in_think.is_none(),
                after,
                "think {k}: in the record only without the switch"
            );
            values.push(if after { rt.later_values() } else { in_think });
            assert!(rt.later_values().is_none(), "think {k}: read once");
        }
        values
    };
    let (now, later) = (run(false), run(true));
    assert!(now.iter().all(Option::is_some), "{now:?}");
    assert_eq!(later, now);
}
