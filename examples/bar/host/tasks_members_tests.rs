// SPDX-License-Identifier: MIT OR Apache-2.0
//! A task's members: a unit joins by the task's own claim `life: 1` or by a grant `to:` the task, and leaves when it
//! dies (`member_lost`, `task_lost`), when a micro hold takes it, by `leaves when`, by the task's `task_release`, and
//! when the task ends; the last member's leaving raises `emptied`.

use serde_json::Value;
use taclang::compile::{Host, Val};

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::MicroHold;

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines and assess given), the rule
/// that starts `p` at our start once, and the rules given (`rules`, after the texts' binding block `glue`).
fn texts(p_lines: &str, p_assess: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{p_assess}\n"
    )
}

const GLUE: &str = "binding bar {\n  enum j_tag { j_given };\n  fact j_lost(point);\n  fact j_none(point);\n}\n\n\
rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n";

/// The task's own claim on our fighters for their life, in its first run only (it is 1 s old then).
const CLAIM: &str = "\nrule p_claim \"the task claims our fighters for their life\"\n  scope    any\n  in       p\n  each     U in own(combat) : started_s() <= bar.one_s\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P2\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none_s = 1\ntwo_s = 2\nh = 0.5\nnever = 0\njcost_metal = 54\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

fn pawn_hp(id: i64, x: i64, hp: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":2000,"hp":{hp},"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn pawn(id: i64, x: i64) -> String {
    pawn_hp(id, x, 370)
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

/// Thinks 1 (the start) and 2 (the instance's first run: `p_claim` takes our fighter 11): answers the instance's
/// id and think 2's lines.
fn joined(rt: &mut Runtime) -> (u32, Vec<Value>) {
    let us = [pawn(11, 600)];
    let out = rt.think(&state(1, &us));
    let id = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap() as u32;
    let out = rt.think(&state(2, &us));
    (id, out.inputs)
}

/// The unit is held by the task `id` as its member: a grant held by the instance.
fn member_of(rt: &Runtime, u: i64, id: u32) -> bool {
    rt.world.owners.of.get(&u).is_some_and(|o| {
        o.kind == crate::owners::Kind::Grant && o.holder.as_ref().and_then(|h| h.inst) == Some(id)
    })
}

/// the task's own `claims unit(U, life: 1)` with no `as:` makes the unit its member under `task_member` (`join via:
/// "claim"`), and it stays one after the rule stops claiming.
#[test]
fn a_life_claim_in_a_task_is_a_member() {
    let mut rt = load(&texts("", "   {}"), CLAIM);
    let (id, inputs) = joined(&mut rt);
    let joins = handoffs(&inputs, "join");
    assert_eq!(joins.len(), 1, "{inputs:?}");
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["loop"], "p");
    assert_eq!(joins[0]["id"].as_u64(), Some(id as u64));
    assert_eq!(joins[0]["via"], "claim");
    assert!(member_of(&rt, 11, id));
    assert_eq!(rt.world.owners.of[&11].tag_name, "task_member");
    for seq in 3..=4 {
        let out = rt.think(&state(seq, &[pawn(11, 600)]));
        assert!(member_of(&rt, 11, id), "think {seq}");
        assert!(handoffs(&out.inputs, "join").is_empty());
        assert!(handoffs(&out.inputs, "leave").is_empty());
    }
}

/// a grant `to:` the task from its spawning loop makes the unit its member (`join via: "grant"`).
#[test]
fn a_grant_to_a_task_is_a_member() {
    let grant = "\nrule j_give \"the army grants our fighters to the task\"\n  scope    any\n  each     U in own(combat) : live(p, my_start(self))\n  claims   unit(U, as: j_given, to: my_start(self))\n  do       stop(unit: U) if bar.never > 0\n  priority P2\n";
    let mut rt = load(&texts("", "   {}"), grant);
    let (id, inputs) = joined(&mut rt);
    let joins = handoffs(&inputs, "join");
    assert_eq!(joins.len(), 1, "{inputs:?}");
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["id"].as_u64(), Some(id as u64));
    assert_eq!(joins[0]["via"], "grant");
    assert!(member_of(&rt, 11, id));
}

/// a member that leaves the state leaves its task `died` (one line, no handover line besides), the task's `task_lost`
/// is its cost, and `member_lost` reaches the task's assess the same think.
#[test]
fn a_dead_member_leaves_and_counts_lost() {
    let lost = "\nrule p_lost \"the task's loss\"\n  scope    any\n  in       p\n  do       mark j_lost(P) for bar.think_s if task_lost(my_task()) = bar.jcost_metal\n  priority P3\n";
    let mut rt = load(
        &texts("", "\n    abort    on member_lost"),
        &format!("{CLAIM}{lost}"),
    );
    let (id, _) = joined(&mut rt);
    let out = rt.think(&state(3, &[]));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["unit"], 11);
    assert_eq!(leaves[0]["why"], "died");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert!(
        !out.inputs
            .iter()
            .any(|v| v["t"] == "handover" && v["unit"] == 11),
        "{:?}",
        out.inputs
    );
    assert!(marked(&out.record, "j_lost"), "{:?}", out.record["marks"]);
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    assert!(
        ends[0]["reason"].as_str().unwrap().contains("member_lost"),
        "{:?}",
        ends[0]
    );
}

/// the last member's leaving raises `emptied` in 2a; `abort on emptied` ends the task the same think, `failed`.
#[test]
fn the_last_member_leaving_raises_emptied() {
    let mut rt = load(&texts("", "\n    abort    on emptied"), CLAIM);
    let (id, _) = joined(&mut rt);
    let out = rt.think(&state(3, &[]));
    let emptied = handoffs(&out.inputs, "emptied");
    assert_eq!(emptied.len(), 1, "{:?}", out.inputs);
    assert_eq!(emptied[0]["id"].as_u64(), Some(id as u64));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["ended"], "failed");
    assert!(ends[0]["reason"].as_str().unwrap().contains("emptied"));
}

/// A micro hold (cause `mend`) on a member takes it out (`leave why: "micro hold mend"`); after the hold ends the unit
/// is free.
#[test]
fn a_micro_hold_takes_a_member_out() {
    let mut rt = load(&texts("", "   {}"), CLAIM);
    let (id, _) = joined(&mut rt);
    rt.world.micro_holds.insert(
        11,
        MicroHold {
            since: 60,
            at: (500, 2000),
            repairer: None,
            ordered: false,
            cause: "mend".into(),
            kind: "pull",
        },
    );
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "micro hold mend");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert!(!rt.world.owners.of.contains_key(&11));
    // the hold ends (micro_release): the unit is free
    rt.world.micro_holds.remove(&11);
    let out = rt.think(&state(4, &[pawn(11, 600)]));
    assert!(!rt.world.owners.of.contains_key(&11), "free");
    assert!(handoffs(&out.inputs, "join").is_empty());
}

/// `task_lost_left(T, W)`: what a micro hold took out of the task and died within W seconds of leaving it, in no task
/// since. Thinks 1 and 2 join our fighter 11; at think 3 a hold `low` takes it out (second 3).
fn held_out(rt: &mut Runtime) -> u32 {
    let (id, _) = joined(rt);
    rt.world.micro_holds.insert(
        11,
        MicroHold {
            since: 60,
            at: (500, 2000),
            repairer: None,
            ordered: false,
            cause: "low".into(),
            kind: "pull",
        },
    );
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    assert_eq!(handoffs(&out.inputs, "leave")[0]["why"], "micro hold low");
    id
}

/// The state of think `seq` in which our fighter 11 is destroyed.
fn destroyed(seq: i64) -> State {
    let mut st = state(seq, &[]);
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{f},"units":[],"enemies":[],"defs":[],"events":[{{"type":"destroyed","unit":11,"def":"armpw","frame":{f}}}]}}"#,
        f = seq * 30
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(e) => st.events = e.events,
        other => panic!("a state, not {other:?}"),
    }
    st
}

/// (`task_lost`, `task_lost_left` within 5 s, within 2 s) of the task `id`, in metal thousandths.
fn losses_of(rt: &Runtime, id: u32) -> (Val, Val, Val) {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let task = Val::Ent(binding::TASK, id as i64);
    let q = |id, args: &[Val]| ctx.query(id, args).unwrap();
    (
        q(binding::Q_TASK_LOST, std::slice::from_ref(&task)),
        q(binding::Q_TASK_LOST_LEFT, &[task.clone(), Val::Num(5000)]),
        q(binding::Q_TASK_LOST_LEFT, &[task.clone(), Val::Num(2000)]),
    )
}

#[test]
fn a_held_out_member_that_dies_in_time_counts_as_lost_left() {
    let mut rt = load(&texts("", "   {}"), CLAIM);
    let id = held_out(&mut rt);
    rt.think(&state(4, &[pawn(11, 600)]));
    assert_eq!(
        losses_of(&rt, id),
        (Val::Num(0), Val::Num(0), Val::Num(0)),
        "alive: nothing"
    );
    // destroyed 3 s after it left: within 5 s, not within 2 s, and never in task_lost
    rt.think(&destroyed(6));
    assert_eq!(
        losses_of(&rt, id),
        (Val::Num(0), Val::Num(54_000), Val::Num(0))
    );
    rt.think(&state(7, &[]));
    assert_eq!(
        losses_of(&rt, id),
        (Val::Num(0), Val::Num(54_000), Val::Num(0)),
        "once"
    );
}

#[test]
fn a_held_out_member_that_dies_later_does_not_count() {
    let mut rt = load(&texts("", "   {}"), CLAIM);
    let id = held_out(&mut rt);
    for seq in 4..=10 {
        rt.think(&state(seq, &[pawn(11, 600)]));
    }
    // destroyed 8 s after it left
    rt.think(&destroyed(11));
    assert_eq!(losses_of(&rt, id), (Val::Num(0), Val::Num(0), Val::Num(0)));
}

#[test]
fn a_held_out_member_that_joins_another_task_does_not_count() {
    // a second tactic `q`, started beside `p`, claims our fighters for its life at P3: `p`'s P2 claim wins at first,
    // and `q` takes the unit once the hold has ended
    let loops = texts("", "   {}").replace(
        "  spawn    tactic p for started\n",
        "  spawn    tactic p for started\n  spawn    tactic q for started\n",
    ) + "\ntactic q(P: point) \"another started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let q = "\nrule j_start_q \"start q at our start once\"\n  scope    any\n  do       start q(my_start(self)) if ended_s(q, my_start(self)) = none\n  priority P2\n\nrule q_claim \"q claims our fighters for their life\"\n  scope    any\n  in       q\n  each     U in own(combat)\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P3\n";
    let mut rt = load(&loops, &format!("{CLAIM}{q}"));
    let id = held_out(&mut rt);
    rt.world.micro_holds.remove(&11);
    let out = rt.think(&state(4, &[pawn(11, 600)]));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["loop"], "q");
    // destroyed within the seconds, but as q's member
    rt.think(&destroyed(5));
    assert_eq!(losses_of(&rt, id), (Val::Num(0), Val::Num(0), Val::Num(0)));
}

#[test]
fn a_member_that_dies_as_a_member_is_not_counted_twice() {
    let grant = "\nrule j_give \"the army grants our fighters to the task\"\n  scope    any\n  each     U in own(combat) : live(p, my_start(self))\n  claims   unit(U, as: j_given, to: my_start(self))\n  do       stop(unit: U) if bar.never > 0\n  priority P2\n";
    let mut rt = load(&texts("", "   {}"), grant);
    let id = held_out(&mut rt);
    // back in the task after the hold, then destroyed as its member: in task_lost alone
    rt.world.micro_holds.remove(&11);
    rt.think(&state(4, &[pawn(11, 600)]));
    rt.think(&destroyed(5));
    assert_eq!(
        losses_of(&rt, id),
        (Val::Num(54_000), Val::Num(0), Val::Num(0))
    );
}

/// `leaves when hp_share(U) < bar.h`: a hurt member is free in 2a, and a rule of the task sees it gone in the same
/// think's decide.
#[test]
fn leaves_when_lets_a_member_go_before_the_decide() {
    let none = "\nrule p_none \"the task sees no member\"\n  scope    any\n  in       p\n  do       mark j_none(P) for bar.think_s if count(task_units(my_task())) = 0\n  priority P3\n";
    let mut rt = load(
        &texts("  leaves   when hp_share(U) < bar.h\n", "   {}"),
        &format!("{CLAIM}{none}"),
    );
    let (id, _) = joined(&mut rt);
    let out = rt.think(&state(3, &[pawn_hp(11, 600, 100)]));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "leaves when");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert!(!rt.world.owners.of.contains_key(&11));
    assert!(marked(&out.record, "j_none"), "{:?}", out.record["marks"]);
}

/// the task's own `task_release` lets its member go (`leave why: "released"`, free); another loop's rule's
/// `task_release` of the member is refused.
#[test]
fn task_release_frees_only_from_the_task() {
    let rules = "\nrule p_free \"the task lets its members go at 2 s\"\n  scope    any\n  in       p\n  each     U in task_units(my_task()) : started_s() >= bar.two_s\n  do       task_release(unit: U)\n  priority P3\n\n\
rule j_steal \"the army's rule tries to let the task's members go\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none\n  do       task_release(unit: U)\n  priority P3\n";
    let mut rt = load(&texts("", "   {}"), &format!("{CLAIM}{rules}"));
    let (id, _) = joined(&mut rt);
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    let steal: Vec<&Value> = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"] == "j_steal")
        .collect();
    assert_eq!(steal.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!(steal[0]["outcome"], "refused", "{steal:?}");
    assert!(steal[0]["reason"]
        .as_str()
        .unwrap()
        .contains("not its task"));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "released");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert!(!rt.world.owners.of.contains_key(&11));
}

/// an `abort` without `frees` ends the task: each member leaves `ended` (before the `end` line) and is free.
#[test]
fn the_end_frees_the_members() {
    let mut rt = load(
        &texts("", "\n    abort    when started_s() >= bar.two_s"),
        CLAIM,
    );
    let (id, _) = joined(&mut rt);
    let out = rt.think(&state(3, &[pawn(11, 600)]));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "ended");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    let at = |kind: &str| out.inputs.iter().position(|v| v["kind"] == kind).unwrap();
    assert!(at("leave") < at("end"), "{:?}", out.inputs);
    assert_eq!(handoffs(&out.inputs, "end")[0]["ended"], "failed");
    assert!(!rt.world.owners.of.contains_key(&11));
}
