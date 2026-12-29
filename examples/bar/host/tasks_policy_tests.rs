// SPDX-License-Identifier: MIT OR Apache-2.0
//! A task's policies over its members: the micro layer and a rescuing loop pass every policy, `yields never` protects a
//! member from a higher claim and a higher order, `lends` lends to a claim of a higher priority and the loan ends with
//! the borrower's claim (the unit stays free), and a task without policy clauses keeps the usual rule.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` that spawns the tactic `p` `for started` (its extra lines given) and the loops in
/// `more` (each line a `spawn` line of the army), and the loops' texts `loops`.
fn texts(p_lines: &str, spawns: &str, loops: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n{spawns}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{p_lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{loops}"
    )
}

/// The binding's tags and facts, the start of `p` once, and the task's claim on our fighters in its first run.
const GLUE: &str = "binding bar {\n  enum j_tag { j_safe, j_borrowed, j_taken };\n  fact j_lent1(point);\n  fact j_lent0(point);\n}\n\n\
rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n\
rule p_claim \"the task claims our fighters for their life\"\n  scope    any\n  in       p\n  each     U in own(combat) : started_s() <= bar.one_s\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P2\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nmicro_s = 0.5\none_s = 1\ntwo_s = 2\nthree_s = 3\nfour_s = 4\none = 1\nnever = 0\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

fn state(seq: i64) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[],"defs":{},"events":[]}}"#,
        seq * 30,
        pawn(11, 600),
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

/// The one decision of a form in a think's record.
fn decision<'a>(record: &'a Value, rule: &str) -> &'a Value {
    let ds: Vec<&Value> = record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"] == rule)
        .collect();
    assert_eq!(ds.len(), 1, "{rule}: {:?}", record["decisions"]);
    ds[0]
}

/// Was `fact` marked in this think's record?
fn marked(record: &Value, fact: &str) -> bool {
    record["marks"]
        .as_array()
        .is_some_and(|ms| ms.iter().any(|m| m["fact"] == fact))
}

/// Thinks 1 (the start) and 2 (the task's claim takes our fighter 11): the instance's id.
fn joined(rt: &mut Runtime) -> u32 {
    let out = rt.think(&state(1));
    let id = handoffs(&out.inputs, "start")[0]["id"].as_u64().unwrap() as u32;
    let out = rt.think(&state(2));
    assert_eq!(handoffs(&out.inputs, "join").len(), 1, "{:?}", out.inputs);
    id
}

fn member_of(rt: &Runtime, u: i64, id: u32) -> bool {
    rt.world.owners.of.get(&u).is_some_and(|o| {
        o.kind == crate::owners::Kind::Grant && o.holder.as_ref().and_then(|h| h.inst) == Some(id)
    })
}

/// a micro loop's order to a member of a P2 `yields never` task is given; a P0 rule's order is not.
#[test]
fn the_micro_layer_passes_yields_never() {
    let micro = "\ntactic m_micro \"a micro loop\"\n  scope    any\n  cycle    bar.micro_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let rules = "\nrule m_hold \"the micro loop stops the task's members\"\n  scope    any\n  in       m_micro\n  each     U in own(combat) : task_of_unit(U) != none\n  do       stop(unit: U)\n  priority P2\n\n\
rule j_push \"a P0 rule moves the task's members\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none\n  do       move_to(unit: U, to: my_start(self))\n  priority P0\n";
    let mut rt = load(
        &texts(
            "  priority P2\n  yields   never\n",
            "  spawn    tactic m_micro for self\n",
            micro,
        ),
        rules,
    );
    let id = joined(&mut rt);
    let out = rt.think(&state(3));
    assert!(member_of(&rt, 11, id));
    let m = decision(&out.record, "m_hold");
    assert_eq!(m["outcome"], "fired", "{m:?}");
    let push = decision(&out.record, "j_push");
    assert_eq!(push["outcome"], "refused", "{push:?}");
    assert!(
        push["reason"].as_str().unwrap().contains("protected by"),
        "{push:?}"
    );
    let orders: Vec<&Value> = out.record["orders"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["unit"] == 11)
        .collect();
    assert!(orders.iter().any(|o| o["rule"] == "m_hold"), "{orders:?}");
    assert!(!orders.iter().any(|o| o["rule"] == "j_push"), "{orders:?}");
}

/// A P1 claim of a loop under a `rescues` tactic takes a member of a P0 `yields never` task (`leave why: "taken by FORM
/// (rescues)"`).
#[test]
fn rescues_passes_every_policy() {
    let safe = "\ntactic r_safe \"the safety tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  rescues\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let rules = "\nrule r_take \"the safety takes the task's members\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : task_of_unit(U) != none\n  claims   unit(U, as: j_safe)\n  do       stop(unit: U)\n  priority P1\n";
    let mut rt = load(
        &texts(
            "  priority P0\n  yields   never\n",
            "  spawn    tactic r_safe for self\n",
            safe,
        ),
        rules,
    );
    let id = joined(&mut rt);
    let out = rt.think(&state(3));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by r_take (rescues)");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert_eq!(rt.world.owners.of[&11].tag_name, "j_safe");
}

/// a P0 rule's `move_to` (no claim) to a member of a P2 `yields never` task is refused, and the think line's
/// `refused_by_policy` lists it.
#[test]
fn a_protected_member_refuses_a_higher_order_without_a_claim() {
    let rules = "\nrule j_push \"a P0 rule moves the task's members\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none\n  do       move_to(unit: U, to: my_start(self))\n  priority P0\n";
    let mut rt = load(&texts("  priority P2\n  yields   never\n", "", ""), rules);
    let id = joined(&mut rt);
    let out = rt.think(&state(3));
    assert!(member_of(&rt, 11, id));
    let push = decision(&out.record, "j_push");
    assert_eq!(push["outcome"], "refused", "{push:?}");
    let rp = out.record["refused_by_policy"]
        .as_array()
        .unwrap_or_else(|| panic!("refused_by_policy: {:?}", out.record));
    assert_eq!(rp.len(), 1, "{rp:?}");
    assert_eq!(rp[0]["form"], "j_push");
    assert!(
        rp[0]["holder"].as_str().unwrap().starts_with("p["),
        "{rp:?}"
    );
    assert!(
        rp[0]["why"].as_str().unwrap().contains("yields never"),
        "{rp:?}"
    );
    assert_eq!(rp[0]["n"], 1);
    assert_eq!(rp[0]["units"], serde_json::json!([11]));
}

/// a P2 task with `lends bar.one` lends its member to a P0 claim (`taken by ... (lends)`, `task_lent` 1); the
/// borrower's claim lapses: the unit is free, `task_lent` falls to 0, and the lender may take it again (its own claim
/// here: the allocation is another step).
#[test]
fn a_lent_unit_let_go_stays_free() {
    let rules = "\nrule j_borrow \"a P0 rule borrows the task's member once\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none and started_s(p, my_start(self)) = bar.two_s\n  claims   unit(U, as: j_borrowed)\n  do       stop(unit: U)\n  priority P0\n\n\
rule j_count \"the task's loans out\"\n  scope    any\n  do       mark j_lent1(my_start(self)) for bar.think_s if task_lent(task_of(p, my_start(self))) = 1;\n           mark j_lent0(my_start(self)) for bar.think_s if task_lent(task_of(p, my_start(self))) = 0\n  priority P3\n\n\
rule p_again \"the task takes its free fighters again\"\n  scope    any\n  in       p\n  each     U in own(combat) : started_s() >= bar.four_s and free(U)\n  claims   unit(U, life: 1)\n  do       stop(unit: U)\n  priority P2\n";
    let mut rt = load(&texts("  priority P2\n  lends    bar.one\n", "", ""), rules);
    let id = joined(&mut rt);
    let out = rt.think(&state(3));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by j_borrow (lends)");
    assert_eq!(rt.world.tasks.lent.get(&11), Some(&id));
    let out = rt.think(&state(4));
    assert!(marked(&out.record, "j_lent1"), "{:?}", out.record["marks"]);
    // think 5: the borrower's claim lapsed; the unit is free, no loan is left, the lender takes it again
    let out = rt.think(&state(5));
    assert!(rt.world.tasks.lent.is_empty());
    assert!(marked(&out.record, "j_lent0"), "{:?}", out.record["marks"]);
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["via"], "claim");
    assert!(member_of(&rt, 11, id));
}

/// A member of a task without policy clauses (P2) follows the priority rule: a P3 and a P2 claim of another loop are
/// refused (`granted to`), a P1 claim takes it the next think (`taken by ... (priority)`).
#[test]
fn no_policy_is_the_priority_rule() {
    let rules = "\nrule j_low \"a P3 claim\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none\n  claims   unit(U, as: j_taken)\n  do       stop(unit: U)\n  priority P3\n\n\
rule j_eq \"a P2 claim\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none\n  claims   unit(U, as: j_taken)\n  do       stop(unit: U)\n  priority P2\n\n\
rule j_high \"a P1 claim, from think 4\"\n  scope    any\n  each     U in own(combat) : task_of_unit(U) != none and started_s(p, my_start(self)) >= bar.three_s\n  claims   unit(U, as: j_taken)\n  do       stop(unit: U)\n  priority P1\n";
    let mut rt = load(&texts("  priority P2\n", "", ""), rules);
    let id = joined(&mut rt);
    let out = rt.think(&state(3));
    for rule in ["j_low", "j_eq"] {
        let d = decision(&out.record, rule);
        assert_eq!(d["outcome"], "refused", "{d:?}");
        assert!(
            d["reason"].as_str().unwrap().contains("granted to p["),
            "{d:?}"
        );
    }
    assert!(member_of(&rt, 11, id));
    assert!(
        out.record.get("refused_by_policy").is_none(),
        "no policy refused"
    );
    // think 4: the P1 claim (the arbiter's first) takes it
    let out = rt.think(&state(4));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by j_high (priority)");
    assert_eq!(leaves[0]["id"].as_u64(), Some(id as u64));
    assert!(
        out.record.get("refused_by_policy").is_none(),
        "no policy refused"
    );
}
