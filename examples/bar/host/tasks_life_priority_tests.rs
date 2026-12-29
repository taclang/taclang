// SPDX-License-Identifier: MIT OR Apache-2.0
//! A task's own life claim (`claims unit(U, as: T, life: 1)` in a form evaluated in a task instance) holds at the
//! priority of the form that claimed it, not at its tactic's.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self` (it runs the rest) with the spawn lines `spawns`, and the loops' texts `loops`.
fn texts(spawns: &str, loops: &str) -> String {
    format!(
        "strategy g_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign g_army for self\n\n\
campaign g_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n{spawns}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{loops}"
    )
}

/// A tactic keyed by a point with its own lines `lines`.
fn keyed(name: &str, lines: &str) -> String {
    format!("\ntactic {name}(P: point) \"a task of the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
}

/// The builder task of these tests (a P4 build job), with its own lines `lines`.
fn w_task(lines: &str) -> String {
    keyed("w", &format!("  priority P4\n{lines}"))
}

const W_SPAWN: &str = "  spawn    tactic w for started\n";

/// `g_t1` holds from the second think on, `g_t2` from the third, `g_t3` from the fourth.
const GLUE: &str = "binding bar {\n  enum g23_tag { g_walk, g_other, g_ask, g_safe };\n  fact g_t1(player);\n  fact g_t2(player);\n  fact g_t3(player);\n  fact g_p0(own_unit);\n  fact g_p4(own_unit);\n}\n\n\
rule g_clock \"from the second think on, g_t1 holds\"\n  scope    any\n  do       mark g_t1(self) for bar.long_s\n  priority P3\n\n\
rule g_clock2 \"from the third think on, g_t2 holds\"\n  scope    any\n  when     g_t1(self)\n  do       mark g_t2(self) for bar.long_s\n  priority P3\n\n\
rule g_clock3 \"from the fourth think on, g_t3 holds\"\n  scope    any\n  when     g_t2(self)\n  do       mark g_t3(self) for bar.long_s\n  priority P3\n\n";

/// The rule that starts w at our start once (the tests with w).
const W_START: &str = "rule w_start \"start w at our start once\"\n  scope    any\n  do       start w(my_start(self)) if ended_s(w, my_start(self)) = none and not live(w, my_start(self))\n  priority P2\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nlong_s = 1000\none = 1\none_s = 1\ntwo_s = 2\nthree_s = 3\np4 = 4\nb1_elmos = 150\nb2_elmos = 250\nnear_elmos = 350\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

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

/// `load` with w's start rule.
fn load_w(loops: &str, rules: &str) -> Runtime {
    load(loops, &format!("{W_START}{rules}"))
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

/// Our Pawns 11 (100 from our start), 12 (200) and 13 (300).
fn three(seq: i64) -> State {
    state(seq, &[pawn(11, 600), pawn(12, 700), pawn(13, 800)])
}

/// Our Pawns 11 and 12 only.
fn two(seq: i64) -> State {
    state(seq, &[pawn(11, 600), pawn(12, 700)])
}

fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

fn handovers(inputs: &[Value], unit: i64) -> Vec<&Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handover" && v["unit"] == unit)
        .collect()
}

fn decisions<'a>(record: &'a Value, rule: &str) -> Vec<&'a Value> {
    record["decisions"].as_array().map_or_else(Vec::new, |v| {
        v.iter().filter(|d| d["rule"] == rule).collect()
    })
}

/// This think's orders of `rule` to `unit`.
fn orders_of(record: &Value, rule: &str, unit: i64) -> usize {
    record["orders"].as_array().map_or(0, |os| {
        os.iter()
            .filter(|o| o["rule"] == rule && o["unit"] == unit)
            .count()
    })
}

/// The arguments of this think's marks of `fact` (each as the trace shows it).
fn marks(record: &Value, fact: &str) -> Vec<Value> {
    record["marks"].as_array().map_or_else(Vec::new, |ms| {
        ms.iter()
            .filter(|m| m["fact"] == fact)
            .map(|m| m["args"][0].clone())
            .collect()
    })
}

/// The running instance of the loop `name` (one in these tests).
fn inst_of(rt: &Runtime, name: &str) -> u32 {
    let li = rt.world.tasks.by_name[name];
    let ids: Vec<u32> = rt
        .world
        .tasks
        .live
        .iter()
        .filter(|((l, _), _)| *l == li)
        .map(|(_, id)| *id)
        .collect();
    assert_eq!(ids.len(), 1, "{name}: {ids:?}");
    ids[0]
}

/// The unit is a member of the task `id`: a grant held by the instance.
fn member_of(rt: &Runtime, u: i64, id: u32) -> bool {
    rt.world.owners.of.get(&u).is_some_and(|o| {
        o.kind == crate::owners::Kind::Grant && o.holder.as_ref().and_then(|h| h.inst) == Some(id)
    })
}

/// The owner entry's priority and tag.
fn prio_tag(rt: &Runtime, u: i64) -> (u8, String) {
    rt.world
        .owners
        .of
        .get(&u)
        .map_or((9, String::new()), |o| (o.priority, o.tag_name.clone()))
}

/// w's form at `prio` that gives our Pawns within `bar.near_elmos` of our start a walk for their life at its first run
/// only (no renewal after), as a factory-fort or recruit form in a P4 builder task.
fn w_life(name: &str, prio: u8, band: &str) -> String {
    format!("rule {name} \"w's P{prio} form gives a walk for the unit's life at its first run\"\n  scope    any\n  in       w\n  each     U in own(combat) : started_s() <= bar.one_s and {band}\n  claims   unit(U, as: g_walk, life: 1)\n  do       stop(unit: U)\n  priority P{prio}\n\n")
}

const NEAR: &str = "dist(pos(U), my_start(self)) <= bar.near_elmos";

/// (a) and (c): a P0 form's life claim in the P4 task w (think 2, its first run only) refuses a P1 rule's claim
/// (`x_claim` on Pawn 11) and a P1 rule's order (`x_order` on Pawn 12) outside w, at think 3 and at every think after,
/// though the P0 form claims nothing after think 2 (the entry is the one it made: its think stays). Both stay w's
/// members under `g_walk` at P0.
#[test]
fn a_p0_life_in_a_p4_task_refuses_a_p1_claim_and_order() {
    let rules = format!("{}\
rule x_claim \"a P1 rule outside w claims our Pawn nearest the start from the third think\"\n  scope    any\n  each     U in own(combat) : g_t2(self) and dist(pos(U), my_start(self)) < bar.b1_elmos\n  claims   unit(U, as: g_ask)\n  do       stop(unit: U)\n  priority P1\n\n\
rule x_order \"a P1 rule outside w orders our second Pawn from the third think\"\n  scope    any\n  each     U in own(combat) : g_t2(self) and dist(pos(U), my_start(self)) >= bar.b1_elmos and dist(pos(U), my_start(self)) < bar.b2_elmos\n  do       move_to(unit: U, to: my_start(self))\n  priority P1\n", w_life("w_p0", 0, NEAR));
    let mut rt = load_w(&texts(W_SPAWN, &w_task("")), &rules);
    rt.think(&two(1));
    let out = rt.think(&two(2));
    assert_eq!(handoffs(&out.inputs, "join").len(), 2, "{:?}", out.inputs);
    let w = inst_of(&rt, "w");
    let made = rt.world.owners.of[&11].think;
    for u in [11, 12] {
        assert!(member_of(&rt, u, w), "{u}");
    }
    for seq in 3..=5 {
        let out = rt.think(&two(seq));
        let x = decisions(&out.record, "x_claim");
        assert_eq!(x.len(), 1, "think {seq}: {x:?}");
        assert_eq!(
            x[0]["outcome"],
            "refused",
            "think {seq}: {x:?} {:?}",
            handovers(&out.inputs, 11)
        );
        assert!(
            x[0].to_string().contains("unit 11 granted to w"),
            "think {seq}: {x:?}"
        );
        let y = decisions(&out.record, "x_order");
        assert_eq!(y.len(), 1, "think {seq}: {y:?}");
        assert_eq!(y[0]["outcome"], "refused", "think {seq}: {y:?}");
        assert!(
            y[0].to_string().contains("unit 12 granted to w"),
            "think {seq}: {y:?}"
        );
        assert_eq!(orders_of(&out.record, "x_claim", 11), 0, "think {seq}");
        assert_eq!(orders_of(&out.record, "x_order", 12), 0, "think {seq}");
        assert!(
            handoffs(&out.inputs, "leave").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
        for u in [11, 12] {
            assert!(member_of(&rt, u, w), "think {seq}: {u}");
            assert_eq!(
                prio_tag(&rt, u),
                (0, "g_walk".to_string()),
                "think {seq}: {u}"
            );
        }
        // (c) no renewal: the entry is think 2's
        assert_eq!(rt.world.owners.of[&11].think, made, "think {seq}");
    }
}

/// (b): a P1 form's life (a recruit form, P1 in a P4 build job) is refused to a P2 rule outside its task (`y_p2`, from
/// think 3) and taken by a P0 rule (`z_p0`, from think 4: `priority P0 over P1`, the unit leaves w `taken by z_p0
/// (priority)`).
#[test]
fn a_p1_life_is_refused_to_a_p2_rule_and_taken_by_a_p0_rule() {
    let band = "dist(pos(U), my_start(self)) < bar.b1_elmos";
    let rules = format!("{}\
rule y_p2 \"a P2 rule outside w claims our Pawn nearest the start from the third think\"\n  scope    any\n  each     U in own(combat) : g_t2(self) and {band}\n  claims   unit(U, as: g_ask)\n  do       stop(unit: U)\n  priority P2\n\n\
rule z_p0 \"a P0 rule outside w claims it from the fourth think\"\n  scope    any\n  each     U in own(combat) : g_t3(self) and {band}\n  claims   unit(U, as: g_other)\n  do       stop(unit: U)\n  priority P0\n", w_life("w_p1", 1, band));
    let mut rt = load_w(&texts(W_SPAWN, &w_task("")), &rules);
    rt.think(&two(1));
    rt.think(&two(2));
    let w = inst_of(&rt, "w");
    assert!(member_of(&rt, 11, w));
    let out = rt.think(&two(3));
    let y = decisions(&out.record, "y_p2");
    assert_eq!(y.len(), 1, "{y:?}");
    assert_eq!(
        y[0]["outcome"],
        "refused",
        "{y:?} {:?}",
        handovers(&out.inputs, 11)
    );
    assert!(y[0].to_string().contains("unit 11 granted to w"), "{y:?}");
    assert!(member_of(&rt, 11, w));
    assert_eq!(prio_tag(&rt, 11), (1, "g_walk".to_string()));
    let out = rt.think(&two(4));
    assert_eq!(
        prio_tag(&rt, 11),
        (0, "g_other".to_string()),
        "{:?}",
        out.inputs
    );
    let line = handovers(&out.inputs, 11)
        .into_iter()
        .find(|l| l["to"].as_str().is_some_and(|t| t.contains("g_other")))
        .unwrap_or_else(|| panic!("{:?}", out.inputs));
    assert_eq!(line["why"], "priority P0 over P1");
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{leaves:?}");
    assert_eq!(leaves[0]["unit"], 11);
    assert_eq!(leaves[0]["why"], "taken by z_p0 (priority)");
}

/// (d): `owner_priority(U)` reads the life claim's priority: Pawn 11's life from w's P0 form reads 0, Pawn 12's from
/// w's P4 form 4 (a form at the task's own priority), from think 3 (the reads after think 2's claims); the binding's
/// `owner_priority` the same.
#[test]
fn owner_priority_reads_the_life_claims_form_priority() {
    let rules = format!("{}{}\
rule g_read \"the units held at P0 and at P4\"\n  scope    any\n  each     U in own(combat) : g_t1(self)\n  do       mark g_p0(U) for bar.think_s if owner_priority(U) = 0;\n           mark g_p4(U) for bar.think_s if owner_priority(U) = bar.p4\n  priority P3\n",
        w_life("w_p0", 0, "dist(pos(U), my_start(self)) < bar.b1_elmos"),
        w_life("w_p4", 4, "dist(pos(U), my_start(self)) >= bar.b1_elmos and dist(pos(U), my_start(self)) < bar.b2_elmos"));
    let mut rt = load_w(&texts(W_SPAWN, &w_task("")), &rules);
    rt.think(&two(1));
    rt.think(&two(2));
    assert_eq!(crate::binding::owner_priority(&rt.world, 11), Some(0));
    assert_eq!(crate::binding::owner_priority(&rt.world, 12), Some(4));
    let out = rt.think(&two(3));
    assert_eq!(
        marks(&out.record, "g_p0"),
        vec![serde_json::json!("unit 11")],
        "{:?}",
        out.record["marks"]
    );
    assert_eq!(
        marks(&out.record, "g_p4"),
        vec![serde_json::json!("unit 12")],
        "{:?}",
        out.record["marks"]
    );
}

/// The same unit claimed again by a form of another priority in its task. At think 2 w's P0 form gives Pawns 11, 12 and
/// 13 a life under `g_walk` (P0). From think 3 w's P2 forms claim them again: `w_same` 11 for its life under the same
/// tag (a renewal: the life keeps P0, the higher of the two), `w_retag` 12 for its life under `g_other` (a re-tag, a
/// new join: the new life is held at its own form's P2), `w_plain` 13 under `g_other` without `life` (a claim on the
/// task's member: the tactic's P4).
#[test]
fn a_life_claimed_again_in_its_task_keeps_its_tags_highest_priority_and_a_retag_takes_the_new_forms(
) {
    let again = |name: &str, band: &str, tail: &str| {
        format!("rule {name} \"w's P2 form claims a member again from w's third second\"\n  scope    any\n  in       w\n  each     U in own(combat) : started_s() >= bar.two_s and {band}\n  claims   unit(U, {tail})\n  do       stop(unit: U)\n  priority P2\n\n")
    };
    let rules = format!(
        "{}{}{}{}",
        w_life("w_p0", 0, NEAR),
        again("w_same", "dist(pos(U), my_start(self)) < bar.b1_elmos", "as: g_walk, life: 1"),
        again("w_retag", "dist(pos(U), my_start(self)) >= bar.b1_elmos and dist(pos(U), my_start(self)) < bar.b2_elmos", "as: g_other, life: 1"),
        again("w_plain", "dist(pos(U), my_start(self)) >= bar.b2_elmos and dist(pos(U), my_start(self)) <= bar.near_elmos", "as: g_other"),
    );
    let mut rt = load_w(&texts(W_SPAWN, &w_task("")), &rules);
    rt.think(&three(1));
    rt.think(&three(2));
    let w = inst_of(&rt, "w");
    for u in [11, 12, 13] {
        assert_eq!(prio_tag(&rt, u), (0, "g_walk".to_string()), "{u}");
    }
    let out = rt.think(&three(3));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 12);
    assert_eq!(joins[0]["retag"], "g_walk");
    for seq in 3..=4 {
        if seq == 4 {
            rt.think(&three(4));
        }
        for u in [11, 12, 13] {
            assert!(member_of(&rt, u, w), "think {seq}: {u}");
        }
        assert_eq!(prio_tag(&rt, 11), (0, "g_walk".to_string()), "think {seq}");
        assert_eq!(rt.world.owners.of[&11].form, "w_same", "think {seq}");
        assert_eq!(prio_tag(&rt, 12), (2, "g_other".to_string()), "think {seq}");
        assert_eq!(prio_tag(&rt, 13), (4, "g_other".to_string()), "think {seq}");
    }
}

/// A life held above its task's priority meets the task's `leaves when`, another task's allocation and a rescue. w's P0
/// form gives Pawns 11 and 12 a life at think 2; the P2 task p (`wants` one unit, started at think 3) is refused both
/// by its allocation (no `lower`: P0 is not lower than P2) at think 4; at think 4 the rescue (`r_take`, P3) takes 12
/// from w (`taken by r_take (rescues)`, a rescue passes a life at any priority); at think 5 w's `leaves when` lets 11
/// go (3 s after its join) whatever its priority, and p's allocation takes it in the same think (`join` `via:
/// "alloc"`).
#[test]
fn a_life_above_its_task_meets_leaves_when_an_allocation_and_a_rescue() {
    let p = keyed(
        "p",
        "  priority P2\n  wants    main_group: bar.one own_unit\n",
    );
    let safe = "\ntactic r_safe \"the rescue\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  rescues\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let w = w_task("  leaves   when task_joined_s(U) >= bar.three_s and dist(pos(U), my_start(self)) < bar.b1_elmos\n");
    let rules = format!("{}\
rule p_start \"start p at our start from the third think\"\n  scope    any\n  do       start p(my_start(self)) if g_t2(self) and ended_s(p, my_start(self)) = none and not live(p, my_start(self))\n  priority P2\n\n\
rule r_take \"the rescue takes our second Pawn from the fourth think\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : g_t3(self) and dist(pos(U), my_start(self)) >= bar.b1_elmos\n  claims   unit(U, as: g_safe)\n  do       stop(unit: U)\n  priority P3\n", w_life("w_p0", 0, NEAR));
    let mut rt = load_w(
        &texts(
            &format!(
                "{W_SPAWN}  spawn    tactic p for started\n  spawn    tactic r_safe for self\n"
            ),
            &format!("{w}{p}{safe}"),
        ),
        &rules,
    );
    rt.think(&two(1));
    rt.think(&two(2));
    let wi = inst_of(&rt, "w");
    rt.think(&two(3));
    let pi = inst_of(&rt, "p");
    let out = rt.think(&two(4));
    assert!(
        !handoffs(&out.inputs, "join")
            .iter()
            .any(|j| j["loop"] == "p"),
        "{:?}",
        out.inputs
    );
    assert!(member_of(&rt, 11, wi));
    assert_eq!(prio_tag(&rt, 11), (0, "g_walk".to_string()));
    // the rescue takes 12 from w
    assert_eq!(prio_tag(&rt, 12).1, "g_safe", "{:?}", out.inputs);
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{leaves:?}");
    assert_eq!(leaves[0]["unit"], 12);
    assert_eq!(leaves[0]["why"], "taken by r_take (rescues)");
    // `leaves when` lets 11 go; p's allocation takes it in the same think
    let out = rt.think(&two(5));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["unit"], 11);
    assert_eq!(leaves[0]["why"], "leaves when");
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["loop"], "p");
    assert_eq!(joins[0]["via"], "alloc");
    assert!(member_of(&rt, 11, pi));
    assert_eq!(prio_tag(&rt, 11).0, 2);
}

/// A life claim on a set holds every unit of it at the claiming form's priority, and a twin copy's life claim at the
/// copy's (the job's: a twin sets no priority). The P0 rule `b_claim` in the P4 task bj (twin `tw`, split `tw_lead`,
/// copies `in cj`, P4) claims the set of our Pawns away from the start for their life at its first run; its copy
/// `tw_b_claim` in cj the set near it. Pawns 12 and 13 join bj, 11 joins cj, each at P0; a P1 rule outside both
/// (`x_claim`, from think 3) is refused on all three.
#[test]
fn a_life_claim_on_a_set_and_in_a_twin_copy_holds_at_the_claiming_forms_priority() {
    let loops = format!(
        "{}{}",
        keyed("bj", "  priority P4\n"),
        keyed("cj", "  priority P4\n")
    );
    let rules = "twin tw \"the lead's copy\"\n  split    tw_lead\n  in       cj\n  title    \"(tw) {title}\"\n\n\
define tw_lead(U: own_unit): bool = dist(pos(U), my_start(self)) <= bar.b1_elmos\n\n\
rule j_start \"start bj and cj at our start once\"\n  scope    any\n  do       start bj(my_start(self)) if ended_s(bj, my_start(self)) = none and not live(bj, my_start(self));\n           start cj(my_start(self)) if ended_s(cj, my_start(self)) = none and not live(cj, my_start(self))\n  priority P2\n\n\
rule b_claim \"bj claims our Pawns away from the start for their life at its first run\"\n  scope    any\n  twin     tw\n  in       bj\n  when     started_s() <= bar.one_s\n  claims   unit({RX in own(combat) : not tw_lead(RX)}, as: g_walk, life: 1)\n  do       stop(unit: U) for U in {RX in own(combat) : not tw_lead(RX)}\n  priority P0\n\n\
rule x_claim \"a P1 rule outside bj and cj claims every Pawn from the third think\"\n  scope    any\n  each     U in own(combat) : g_t2(self)\n  claims   unit(U, as: g_ask)\n  do       stop(unit: U)\n  priority P1\n";
    let mut rt = load(
        &texts(
            "  spawn    tactic bj for started\n  spawn    tactic cj for started\n",
            &loops,
        ),
        rules,
    );
    let ours = [pawn(11, 600), pawn(12, 1500), pawn(13, 1600)];
    rt.think(&state(1, &ours));
    let out = rt.think(&state(2, &ours));
    assert_eq!(handoffs(&out.inputs, "join").len(), 3, "{:?}", out.inputs);
    let (bj, cj) = (inst_of(&rt, "bj"), inst_of(&rt, "cj"));
    assert!(member_of(&rt, 11, cj) && member_of(&rt, 12, bj) && member_of(&rt, 13, bj));
    assert_eq!(rt.world.owners.of[&11].form, "tw_b_claim");
    assert_eq!(rt.world.owners.of[&12].form, "b_claim");
    let out = rt.think(&state(3, &ours));
    let x = decisions(&out.record, "x_claim");
    assert_eq!(x.len(), 1, "{x:?}");
    assert_eq!(x[0]["outcome"], "refused", "{x:?}");
    let why = x[0].to_string();
    for (u, t) in [(11, "cj"), (12, "bj"), (13, "bj")] {
        assert!(
            why.contains(&format!("unit {u} granted to {t}")),
            "{u}: {x:?}"
        );
    }
    assert_eq!(orders_of(&out.record, "x_claim", 11), 0);
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(member_of(&rt, 11, cj) && member_of(&rt, 12, bj) && member_of(&rt, 13, bj));
    for u in [11, 12, 13] {
        assert_eq!(prio_tag(&rt, u), (0, "g_walk".to_string()), "{u}");
    }
}
