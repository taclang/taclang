// SPDX-License-Identifier: MIT OR Apache-2.0
//! Three clauses of the holder policies: `soft except L until C` (a named loop meets a soft member as held; while C
//! holds every form does), one `when` per keyed name in `yields`, and `yields never to L`. Each test fails without its
//! feature's code path (its comment says what it would see then).

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` (it runs the rest) that spawns each given tactic `for started` (name, extra lines).
fn texts(tactics: &[(&str, &str)]) -> String {
    let spawns: String = tactics
        .iter()
        .map(|(n, _)| format!("  spawn    tactic {n} for started\n"))
        .collect();
    let loops: String = tactics
        .iter()
        .map(|(n, l)| {
            format!("\ntactic {n}(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{l}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
        })
        .collect();
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n{spawns}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{loops}"
    )
}

const GLUE: &str = "binding bar {\n  enum j_tag { own_r0, own_r2 };\n}\n\n";

/// `first` started at our start at the first think; `then` once `first` runs (the second think).
fn start_rules(first: &str, then: &str) -> String {
    format!(
        "rule j_start_{first} \"start {first} once\"\n  scope    any\n  do       start {first}(my_start(self)) if ended_s({first}, my_start(self)) = none\n  priority P2\n\n\
rule j_start_{then} \"start {then} once {first} runs\"\n  scope    any\n  do       start {then}(my_start(self)) if live({first}, my_start(self)) and ended_s({then}, my_start(self)) = none\n  priority P2\n\n"
    )
}

/// A rule of priority `prio` (in the loop `in_loop`, where given) that claims our fighters once `p` has run
/// `bar.early_s`.
fn claim_rule(name: &str, prio: &str, in_loop: Option<&str>) -> String {
    let in_line = in_loop.map_or_else(String::new, |l| format!("  in       {l}\n"));
    format!(
        "rule {name} \"a {prio} claim on our fighters\"\n  scope    any\n{in_line}  each     U in own(combat) : U.done and started_s(p, my_start(self)) >= bar.early_s\n  claims   unit(U, as: own_r2)\n  do       stop(unit: U)\n  priority {prio}\n\n"
    )
}

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none = 1\nnever = 0\nearly_s = 1.5\nlate_s = 2.5\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

/// One finished Pawn of ours, 11.
fn state(seq: i64) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{{"id":11,"def":"armpw","x":600,"z":2000,"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}],"enemies":[],"defs":{},"events":[]}}"#,
        seq * 30,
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

fn members(rt: &Runtime, name: &str) -> Vec<i64> {
    let li = rt.world.tasks.by_name[name];
    rt.world
        .tasks
        .insts
        .iter()
        .find(|(_, j)| j.li == li)
        .map_or_else(Vec::new, |(&id, _)| {
            rt.world.tasks.members_of(&rt.world.owners, id)
        })
}

/// `soft until`: p (P1, `soft until` p has run 1.5 s to 2.5 s) takes Pawn 11 softly at the second think; at the third C
/// holds: the member is held (`held` line, a firm entry) and the P2 claim on it is refused (the priority rule); at the
/// fourth C fails: soft again (`soft` line) and the P2 claim takes it (`taken by r2_take (soft)`). Without the `until`
/// step the member stays soft and the claim takes it at the third think.
#[test]
fn soft_until_holds_the_members_while_c_holds() {
    let p = "  priority P1\n  soft     until started_s(p, P) >= bar.early_s and started_s(p, P) < bar.late_s\n  wants    main_group: bar.one own_unit\n";
    let rules = format!(
        "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n{}",
        claim_rule("r2_take", "P2", None)
    );
    let mut rt = load(&texts(&[("p", p)]), &rules);
    rt.think(&state(1));
    let out = rt.think(&state(2));
    assert_eq!(members(&rt, "p"), vec![11], "{:?}", out.inputs);
    assert!(rt.world.owners.of[&11].soft, "soft before C holds");
    let out = rt.think(&state(3));
    assert_eq!(handoffs(&out.inputs, "held").len(), 1, "{:?}", out.inputs);
    assert_eq!(
        members(&rt, "p"),
        vec![11],
        "{:?} {}",
        out.inputs,
        out.record
    );
    assert!(!rt.world.owners.of[&11].soft, "held while C holds");
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
    let out = rt.think(&state(4));
    assert_eq!(handoffs(&out.inputs, "soft").len(), 1, "{:?}", out.inputs);
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "taken by r2_take (soft)");
    assert_eq!(rt.world.owners.of[&11].tag_name, "own_r2");
}

/// `except` on the claim path: p (P1, `soft except q`) holds Pawn 11 softly; a P2 claim of a rule `in q` is
/// refused (it meets a P1 member), while the same claim of a rule outside q takes it (`soft`). Without the viewer
/// the claim `in q` takes it as free.
#[test]
fn soft_except_a_loop_claims_a_soft_member_as_held() {
    let p = "  priority P1\n  soft     except q\n  wants    main_group: bar.one own_unit\n";
    let q = "  priority P2\n";
    for (in_loop, taken) in [(Some("q"), false), (None, true)] {
        let rules = format!(
            "{}{}",
            start_rules("p", "q"),
            claim_rule("r2_take", "P2", in_loop)
        );
        let mut rt = load(&texts(&[("p", p), ("q", q)]), &rules);
        rt.think(&state(1));
        rt.think(&state(2));
        assert_eq!(members(&rt, "p"), vec![11]);
        let mut leaves = Vec::new();
        for seq in 3..=4 {
            let out = rt.think(&state(seq));
            leaves.extend(handoffs(&out.inputs, "leave").into_iter().cloned());
        }
        let got = rt.world.owners.of[&11].tag_name == "own_r2";
        assert_eq!(got, taken, "in {in_loop:?}: {leaves:?}");
        assert_eq!(members(&rt, "p").is_empty(), taken, "in {in_loop:?}");
    }
}

/// `except` on the allocation path: q (P2, `wants` one unit) starts when p (P1, soft) holds Pawn 11. With
/// `soft except q` q's allocation meets a P1 member and takes nothing; without it q takes the soft member.
#[test]
fn soft_except_a_loop_allocates_no_soft_member() {
    let q = "  priority P2\n  wants    main_group: bar.one own_unit\n";
    for (except, want_q) in [(true, vec![]), (false, vec![11])] {
        let p = format!(
            "  priority P1\n  soft{}\n  wants    main_group: bar.one own_unit\n",
            if except { "     except q" } else { "" }
        );
        let mut rt = load(&texts(&[("p", &p), ("q", q)]), &start_rules("p", "q"));
        rt.think(&state(1));
        rt.think(&state(2));
        assert_eq!(members(&rt, "p"), vec![11]);
        let out = rt.think(&state(3));
        let out4 = rt.think(&state(4));
        assert_eq!(
            members(&rt, "q"),
            want_q,
            "except {except}: {:?} {:?}",
            out.inputs,
            out4.inputs
        );
    }
}

/// `yields never to`: p (P2) holds Pawn 11 (its allocation); a P0 claim of the rule it names is refused at any
/// priority (`yields never to` in the reason), and the same P0 claim of a rule it does not name takes the unit (the
/// priority rule). Without the refusal the named rule takes it too.
#[test]
fn yields_never_to_refuses_the_named_rule_only() {
    for (named, taken) in [("r0_take", false), ("r0_other", true)] {
        let p = format!(
            "  priority P2\n  yields   never to {named}\n  wants    main_group: bar.one own_unit\n"
        );
        let rules = format!(
            "rule j_start_p \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n{}\
rule r0_other \"never fires\"\n  scope    any\n  each     U in own(combat) : bar.never > 0\n  claims   unit(U)\n  do       stop(unit: U)\n  priority P0\n\n",
            claim_rule("r0_take", "P0", None)
        );
        let mut rt = load(&texts(&[("p", &p)]), &rules);
        rt.think(&state(1));
        rt.think(&state(2));
        assert_eq!(members(&rt, "p"), vec![11]);
        let out = rt.think(&state(3));
        assert_eq!(
            members(&rt, "p").is_empty(),
            taken,
            "never to {named}: {:?}",
            out.inputs
        );
        if !taken {
            let d: Vec<&Value> = out.record["decisions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["rule"] == "r0_take")
                .collect();
            assert!(
                d.iter().any(|d| d["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("yields never to"))),
                "{d:?}"
            );
        }
    }
}

/// One `when` per name: h (P1) holds Pawn 11 and `yields to p(K) when <false>, q(Y) when <true>`; the lower q (P2,
/// `wants`; `yields never`, so h does not take it back) takes it by q's own condition. If the first `when` (p's, false)
/// held for every keyed name, q's take would be denied and the priority rule would keep the unit with h.
#[test]
fn each_when_governs_its_own_names() {
    let h = "  priority P1\n  yields   to p(K) when K != none and bar.never > 0, q(Y) when Y != none and bar.one > 0\n  wants    main_group: bar.one own_unit\n";
    let q = "  priority P2\n  yields   never\n  wants    main_group: bar.one own_unit\n";
    let p = "  priority P2\n";
    let mut rt = load(
        &texts(&[("h", h), ("q", q), ("p", p)]),
        &start_rules("h", "q"),
    );
    rt.think(&state(1));
    rt.think(&state(2));
    assert_eq!(members(&rt, "h"), vec![11]);
    let out = rt.think(&state(3));
    let out4 = rt.think(&state(4));
    assert_eq!(
        members(&rt, "q"),
        vec![11],
        "{:?} {:?}",
        out.inputs,
        out4.inputs
    );
    assert!(members(&rt, "h").is_empty());
}
