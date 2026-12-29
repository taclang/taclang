// SPDX-License-Identifier: MIT OR Apache-2.0
//! Further task words in the language and the host: an `until` that holds takes nothing; `yields [only] to` a rule;
//! `task:` grants; `soft` members; `restart`; free units before loans and yields; `takes free`; `wants ... as: TAG`;
//! `trims`.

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

const GLUE: &str = "binding bar {\n  enum j_tag { own_r0, own_r2 };\n}\n\nquery t_free: set(own_unit) = {U in own(combat) : U.done and free(U)}\n\ndefine p_val(G: group): metal = sum over V in G of type_of(V).cost\n\n";

/// `p` started at our start once, at the first think (it runs from the second).
const START_P: &str = "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// `q` started at our start at the first think; `p` at the second (when `q` runs).
const START_QP: &str = "rule j_start_q \"start q once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\n\
rule j_start_p \"start p once q runs\"\n  scope    any\n  do       start p(my_start(self)) if live(q, my_start(self)) and ended_s(p, my_start(self)) = none\n  priority P2\n\n";

/// A P2 rule claims our finished free fighters.
const R2: &str = "rule r2_take \"a P2 claim on our free fighters\"\n  scope    any\n  each     U in t_free\n  claims   unit(U, as: own_r2)\n  do       stop(unit: U)\n  priority P2\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none = 1\nzero_metal = 0\nneed_metal = 54\nearly_s = 1.5\nrestart_s = 1.5\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

/// A finished Pawn of ours.
fn pawn(id: i64, x: i64) -> String {
    pawn_at(id, x, 1.0)
}

/// A Pawn of ours, finished (`build` 1) or still being built.
fn pawn_at(id: i64, x: i64, build: f64) -> String {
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

/// A task whose `until` holds before it takes a unit takes nothing.
#[test]
fn an_until_that_holds_takes_nothing() {
    let p = "  priority P1\n  wants    main_group: until p_val(main_group) >= bar.zero_metal of own_unit\n";
    let mut rt = load(&texts(p, None), START_P);
    let units = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &units));
    let out = rt.think(&state(2, &units));
    assert!(task(&rt, "p").is_some(), "p runs");
    assert!(members(&rt, "p").is_empty(), "{:?}", out.inputs);
    assert!(handoffs(&out.inputs, "join").is_empty(), "{:?}", out.inputs);
}

/// `yields only to r2_take` (a rule): the P2 rule's claim takes the P1 task's member.
#[test]
fn a_task_yields_to_a_rule() {
    let p = "  priority P1\n  yields   only to r2_own\n  wants    main_group: bar.one own_unit\n";
    let r2_own = "rule r2_own \"a P2 claim on every fighter\"\n  scope    any\n  each     U in own(combat) : U.done and live(p, my_start(self)) and started_s(p, my_start(self)) >= bar.early_s\n  claims   unit(U, as: own_r2)\n  do       stop(unit: U)\n  priority P2\n\n";
    let mut rt = load(&texts(p, None), &format!("{START_P}{r2_own}"));
    let units = [pawn(11, 600)];
    rt.think(&state(1, &units));
    rt.think(&state(2, &units));
    assert_eq!(members(&rt, "p"), vec![11]);
    let out = rt.think(&state(3, &units));
    assert_eq!(
        rt.world.owners.of[&11].tag_name, "own_r2",
        "{:?}",
        out.inputs
    );
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by r2_own (yields to)");
}

/// `claims unit(U, as: T, task: task_of(p, K))` grants to that running task.
#[test]
fn a_grant_names_its_task() {
    let grant = "rule r_grant \"grant our fighters to p\"\n  scope    any\n  each     U in own(combat) : U.done and live(p, my_start(self))\n  claims   unit(U, as: own_r0, task: task_of(p, my_start(self)))\n  do       stop(unit: U)\n  priority P1\n\n";
    let mut rt = load(&texts("", None), &format!("{START_P}{grant}"));
    let out1 = rt.think(&state(1, &[pawn(11, 600)]));
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    let id = task(&rt, "p").unwrap_or_else(|| {
        panic!(
            "p runs: {:?} {:?} {}",
            handoffs(&out1.inputs, "start"),
            handoffs(&out.inputs, "end"),
            out.record["faults"]
        )
    });
    let o = &rt.world.owners.of[&11];
    assert_eq!(o.tag_name, "own_r0");
    assert_eq!(o.holder.as_ref().and_then(|h| h.inst), Some(id));
    assert_eq!(o.granted_by, "r_grant");
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["via"], "grant");
}

/// A `soft` task's member reads as free to every form: a P2 claim (lower than the P1 task) takes it (`leave` `taken by
/// r2_take (soft)`), and the soft task does not take it back.
#[test]
fn a_soft_member_reads_as_free() {
    let p = "  priority P1\n  soft\n  wants    main_group: bar.one own_unit\n";
    // without a claim: the task holds it softly
    let mut rt = load(&texts(p, None), START_P);
    rt.think(&state(1, &[pawn(11, 600)]));
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    assert!(rt.world.owners.of[&11].soft);
    assert!(rt.world.owners.claim_of(11, rt.world.now, 0).is_none());
    // a P2 claim on free units takes it the same think (Pawn 11 finished at the second think)
    let mut rt = load(&texts(p, None), &format!("{START_P}{R2}"));
    rt.think(&state(1, &[pawn_at(11, 600, 0.5)]));
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    assert_eq!(
        rt.world.owners.of[&11].tag_name, "own_r2",
        "{:?}",
        out.inputs
    );
    assert!(!rt.world.owners.of[&11].soft);
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?} {}", out.inputs, out.record);
    assert_eq!(leaves[0]["why"], "taken by r2_take (soft)");
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    assert!(members(&rt, "p").is_empty(), "{:?}", out.inputs);
    assert_eq!(rt.world.owners.of[&11].tag_name, "own_r2");
}

/// `restart p(K)` of a running key begins a new instance, ends the old one `restarted` and hands it every member.
#[test]
fn a_restart_hands_the_members_on() {
    let p = "  priority P1\n  wants    main_group: bar.one own_unit\n";
    let again = "rule j_again \"restart p\"\n  scope    any\n  do       restart p(my_start(self)) if live(p, my_start(self)) and started_s(p, my_start(self)) >= bar.restart_s\n  priority P2\n\n";
    let mut rt = load(&texts(p, None), &format!("{START_P}{again}"));
    rt.think(&state(1, &[pawn(11, 600)]));
    rt.think(&state(2, &[pawn(11, 600)]));
    let old = task(&rt, "p").expect("p runs");
    assert_eq!(members(&rt, "p"), vec![11]);
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    let new = task(&rt, "p").expect("p runs");
    assert_ne!(new, old, "{:?}", out.inputs);
    assert_eq!(rt.world.tasks.insts.len(), 1, "the old instance ended");
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    let starts = handoffs(&out.inputs, "start");
    assert_eq!(starts.len(), 1, "{:?}", out.inputs);
    assert_eq!(starts[0]["restarts"], old);
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["outcome"], "restarted");
    assert_eq!(ends[0]["handed"]["units"], serde_json::json!([11]));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["via"], "handed");
    assert_eq!(joins[0]["id"], new);
}

/// With `takes free` a free unit ranks before a unit a policy yields, whatever the key: q (P2, `yields to p`) holds the
/// nearer Pawn 11; p (P1, `takes free`) takes the free Pawn 12. Without `takes free` p takes 11 (the nearer, both
/// ranked alike).
#[test]
fn a_free_unit_before_a_yield() {
    let q = "  priority P2\n  yields   to p\n  wants    main_group: bar.one own_unit\n";
    for (free, want) in [(false, 11), (true, 12)] {
        let p = format!(
            "  priority P1\n{}  wants    main_group: bar.one own_unit\n",
            if free { "  takes    free\n" } else { "" }
        );
        let mut rt = load(&texts(&p, Some(q)), START_QP);
        let units = [pawn(11, 600), pawn(12, 900)];
        rt.think(&state(1, &[pawn(11, 600)]));
        rt.think(&state(2, &units));
        assert_eq!(members(&rt, "q"), vec![11]);
        let out = rt.think(&state(3, &units));
        assert_eq!(
            members(&rt, "p"),
            vec![want],
            "takes free {free}: {:?}",
            out.inputs
        );
    }
}

/// `takes free`: p (P1) takes no unit of the lower q (P2, no policy); without it p takes q's Pawn.
#[test]
fn takes_free_takes_no_lower_unit() {
    let q = "  priority P2\n  wants    main_group: bar.one own_unit\n";
    for (free, want) in [(false, vec![11]), (true, vec![])] {
        let p = format!(
            "  priority P1\n{}  wants    main_group: bar.one own_unit\n",
            if free { "  takes    free\n" } else { "" }
        );
        let mut rt = load(&texts(&p, Some(q)), START_QP);
        rt.think(&state(1, &[pawn(11, 600)]));
        rt.think(&state(2, &[pawn(11, 600)]));
        assert_eq!(members(&rt, "q"), vec![11]);
        let out = rt.think(&state(3, &[pawn(11, 600)]));
        assert_eq!(
            members(&rt, "p"),
            want,
            "takes free {free}: {:?}",
            out.inputs
        );
    }
}

/// `wants ... as: own_r0` tags the allocation's new member `own_r0`.
#[test]
fn the_allocation_tags_as_written() {
    let p = "  priority P1\n  wants    main_group: bar.one own_unit as: own_r0\n";
    let mut rt = load(&texts(p, None), START_P);
    rt.think(&state(1, &[pawn(11, 600)]));
    let out = rt.think(&state(2, &[pawn(11, 600)]));
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    assert_eq!(rt.world.owners.of[&11].tag_name, "own_r0");
}

/// `trims`: three members (taken by the task's own claim at its first run), an `until` one Pawn meets: the next think
/// gives back the two ranked last (the farthest), `leave` `trimmed`.
#[test]
fn trims_gives_back_what_the_until_does_not_need() {
    let p = "  priority P1\n  trims\n  wants    main_group: until p_val(main_group) >= bar.need_metal of own_unit\n";
    let grab = "rule p_grab \"p holds every fighter at its first run\"\n  scope    any\n  in       p\n  each     U in own(combat) : U.done and started_s() < bar.early_s\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P1\n\n";
    let mut rt = load(&texts(p, None), &format!("{START_P}{grab}"));
    let units = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &units));
    rt.think(&state(2, &units));
    assert_eq!(members(&rt, "p"), vec![11, 12, 13]);
    let out = rt.think(&state(3, &units));
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    let mut trimmed: Vec<i64> = handoffs(&out.inputs, "leave")
        .into_iter()
        .filter(|l| l["why"] == "trimmed")
        .map(|l| l["unit"].as_i64().unwrap())
        .collect();
    trimmed.sort_unstable();
    assert_eq!(trimmed, vec![12, 13], "{:?}", out.inputs);
    assert!(!rt.world.owners.of.contains_key(&12));
}
