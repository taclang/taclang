// SPDX-License-Identifier: MIT OR Apache-2.0
//! A life claim under another tag is a new join; and three semantics the texts lean on: a life claim in a twin copy
//! joins the copy's task, a life claim on a set joins every unit of it, a build `to:` from a loop of one campaign joins
//! a task of another.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root and an army `for self` (it runs the rest) with the spawn lines `spawns`, and the loops' texts `loops`.
fn texts(spawns: &str, loops: &str) -> String {
    format!(
        "strategy g_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign g_army for self\n\n\
campaign g_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n{spawns}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{loops}"
    )
}

/// A tactic keyed by `param` with its own lines `lines` (no assess line of its own).
fn keyed(name: &str, param: &str, lines: &str) -> String {
    format!("\ntactic {name}({param}) \"a task of the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
}

const GLUE: &str = "binding bar {\n  enum g6_tag { g_a, g_b };\n}\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none_s = 1\nthree_s = 3\nnear_elmos = 150\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370},{"name":"armvp","factory":true,"builder":true,"metal":500,"max_hp":3000,"build_options":["armstump"]},{"name":"armstump","speed":70,"weapons":1,"ground_weapons":1,"metal":200,"max_hp":800}]"#;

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

/// An enemy Pawn at `x` (z 2000), in sight.
fn raider(id: i64, x: i64) -> String {
    format!(r#"{{"id":{id},"def":"armpw","team":1,"x":{x},"z":2000,"vx":0,"vz":0,"hp":370}}"#)
}

fn state(seq: i64, units: &[String], enemies: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[{}],"defs":{},"events":[]}}"#,
        seq * 30,
        units.join(","),
        enemies.join(","),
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

/// The task `g(E)` per enemy in sight (P1); its rule `g_first` claims our fighters for their life under `g_a` at its
/// first run (1 s old), its rule `g_again` claims them under `g_b` (with `again`'s extra arguments) from 3 s on.
fn g22(again: &str) -> Runtime {
    let g = keyed("g", "E: enemy", "  priority P1\n");
    let rules = format!("rule g_start \"a task per enemy in sight\"\n  scope    any\n  each     E in enemies(seen)\n  do       start g(E) if not live(g, E)\n  priority P2\n\n\
rule g_first \"g claims our fighters for their life at its first run\"\n  scope    any\n  in       g\n  each     U in own(combat) : started_s() <= bar.one_s\n  claims   unit(U, as: g_a, life: 1)\n  do       stop(unit: U)\n  priority P2\n\n\
rule g_again \"g claims them again under another tag from its third second\"\n  scope    any\n  in       g\n  each     U in own(combat) : started_s() >= bar.three_s\n  claims   unit(U, as: g_b{again})\n  do       stop(unit: U)\n  priority P2\n");
    load(&texts("  spawn    tactic g for started\n", &g), &rules)
}

/// At think 4 `g_again`'s life claim re-tags g's member 11 (held `g_a` since its join at think 2): one `join` line
/// `via: "claim"`, `retag: "g_a"`, no `leave`; it stays g's member under `g_b` (held at the re-tagging form's P2, below
/// g's P1); its join restarts: `joined` (4, claim) (what `task_joined_s` and `task_joined_by` read) and `joined_at` the
/// enemy's place now (1900, it stood at 2000 at the first join). At think 5 the same claim under the same tag is a
/// renewal: no line, the join stays at 4.
#[test]
fn a_life_claim_under_another_tag_is_a_new_join() {
    let mut rt = g22(", life: 1");
    let ours = [pawn(11, 600)];
    rt.think(&state(1, &ours, &[raider(901, 2000)]));
    let out = rt.think(&state(2, &ours, &[raider(901, 2000)]));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["via"], "claim");
    assert!(joins[0].get("retag").is_none(), "{:?}", joins[0]);
    let id = inst_of(&rt, "g");
    rt.think(&state(3, &ours, &[raider(901, 2000)]));
    let out = rt.think(&state(4, &ours, &[raider(901, 1900)]));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["loop"], "g");
    assert_eq!(joins[0]["id"].as_u64(), Some(u64::from(id)));
    assert_eq!(joins[0]["via"], "claim");
    assert_eq!(joins[0]["retag"], "g_a");
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(member_of(&rt, 11, id));
    let o = &rt.world.owners.of[&11];
    assert_eq!(o.tag_name, "g_b");
    assert_eq!(o.priority, 2, "{o:?}");
    let ji = &rt.world.tasks.insts[&id];
    assert_eq!(ji.joined.get(&11), Some(&(4, "claim")));
    assert_eq!(
        ji.joined_at.get(&11),
        Some(&crate::binding::point((1900, 2000)))
    );
    // (d) the same tag again: a renewal
    let out = rt.think(&state(5, &ours, &[raider(901, 1800)]));
    assert!(handoffs(&out.inputs, "join").is_empty(), "{:?}", out.inputs);
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
    let ji = &rt.world.tasks.insts[&id];
    assert_eq!(ji.joined.get(&11), Some(&(4, "claim")));
    assert_eq!(
        ji.joined_at.get(&11),
        Some(&crate::binding::point((1900, 2000)))
    );
}

/// The same re-tag by a claim without `life: 1` changes nothing of the join: no `join` line, the member is held `g_b`,
/// its join stays (2, claim) at (2000, 2000).
#[test]
fn a_claim_without_life_under_another_tag_is_no_new_join() {
    let mut rt = g22("");
    let ours = [pawn(11, 600)];
    for seq in 1..=3 {
        rt.think(&state(seq, &ours, &[raider(901, 2000)]));
    }
    let id = inst_of(&rt, "g");
    let out = rt.think(&state(4, &ours, &[raider(901, 1900)]));
    assert!(handoffs(&out.inputs, "join").is_empty(), "{:?}", out.inputs);
    assert!(
        handoffs(&out.inputs, "leave").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(member_of(&rt, 11, id));
    assert_eq!(rt.world.owners.of[&11].tag_name, "g_b");
    let ji = &rt.world.tasks.insts[&id];
    assert_eq!(ji.joined.get(&11), Some(&(2, "claim")));
    assert_eq!(
        ji.joined_at.get(&11),
        Some(&crate::binding::point((2000, 2000)))
    );
}

/// A life claim in a twin copy joins the copy's task. The rule `b_claim` in `bj` (twin `tw`, split `tw_lead`, copies
/// `in cj`) claims our fighters away from the start for their life; its copy `tw_b_claim` in `cj` claims the one near
/// the start. At their first run (think 2) Pawn 12 joins `bj`, Pawn 11 joins `cj`, both `via: "claim"` under `g_a`.
#[test]
fn a_life_claim_in_a_twin_copy_joins_the_copys_task() {
    let loops = format!(
        "{}{}",
        keyed("bj", "P: point", "  priority P2\n"),
        keyed("cj", "P: point", "  priority P2\n")
    );
    let rules = "twin tw \"the lead's copy\"\n  split    tw_lead\n  in       cj\n  title    \"(tw) {title}\"\n\n\
define tw_lead(U: own_unit): bool = dist(pos(U), my_start(self)) <= bar.near_elmos\n\n\
rule j_start \"start bj and cj at our start once\"\n  scope    any\n  do       start bj(my_start(self)) if ended_s(bj, my_start(self)) = none and not live(bj, my_start(self));\n           start cj(my_start(self)) if ended_s(cj, my_start(self)) = none and not live(cj, my_start(self))\n  priority P2\n\n\
rule b_claim \"bj claims our fighters for their life at its first run\"\n  scope    any\n  twin     tw\n  in       bj\n  each     U in {RX in own(combat) : not tw_lead(RX)} : started_s() <= bar.one_s\n  claims   unit(U, as: g_a, life: 1)\n  do       stop(unit: U)\n  priority P2\n";
    let mut rt = load(
        &texts(
            "  spawn    tactic bj for started\n  spawn    tactic cj for started\n",
            &loops,
        ),
        rules,
    );
    let ours = [pawn(11, 600), pawn(12, 1500)];
    rt.think(&state(1, &ours, &[]));
    let out = rt.think(&state(2, &ours, &[]));
    let (bj, cj) = (inst_of(&rt, "bj"), inst_of(&rt, "cj"));
    let mut joins: Vec<(i64, String, String)> = handoffs(&out.inputs, "join")
        .iter()
        .map(|j| {
            (
                j["unit"].as_i64().unwrap(),
                j["loop"].as_str().unwrap().to_string(),
                j["via"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    joins.sort();
    assert_eq!(
        joins,
        vec![
            (11, "cj".to_string(), "claim".to_string()),
            (12, "bj".to_string(), "claim".to_string())
        ],
        "{:?}",
        out.inputs
    );
    assert!(member_of(&rt, 11, cj) && member_of(&rt, 12, bj));
    assert_eq!(rt.world.owners.of[&11].form, "tw_b_claim");
    assert_eq!(rt.world.owners.of[&11].tag_name, "g_a");
}

/// A rule's life claim on a set (`claims unit(SET, ..., life: 1)`) joins every unit of the set it orders: at p's first
/// run both Pawns join p `via: "claim"` under `g_a`.
#[test]
fn a_life_claim_on_a_set_joins_every_unit_of_it() {
    let p = keyed("p", "P: point", "  priority P2\n");
    let rules = "rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none and not live(p, my_start(self))\n  priority P2\n\n\
rule p_all \"p claims all our fighters for their life and stops them at its first run\"\n  scope    any\n  in       p\n  when     started_s() <= bar.one_s\n  claims   unit(own(combat), as: g_a, life: 1)\n  do       stop(unit: U) for U in own(combat)\n  priority P2\n";
    let mut rt = load(&texts("  spawn    tactic p for started\n", &p), rules);
    let ours = [pawn(11, 600), pawn(12, 1500)];
    rt.think(&state(1, &ours, &[]));
    let out = rt.think(&state(2, &ours, &[]));
    let id = inst_of(&rt, "p");
    let mut units: Vec<i64> = handoffs(&out.inputs, "join")
        .iter()
        .filter(|j| j["via"] == "claim" && j["loop"] == "p")
        .map(|j| j["unit"].as_i64().unwrap())
        .collect();
    units.sort_unstable();
    assert_eq!(units, vec![11, 12], "{:?}", out.inputs);
    for u in [11, 12] {
        assert!(member_of(&rt, u, id), "{u}");
        assert_eq!(rt.world.owners.of[&u].tag_name, "g_a");
    }
}

/// A build `to:` from a loop of one campaign into a task of another joins. The root spawns `c_prod` (it runs `j_build`)
/// and the army (it runs the rest and spawns `p`); `j_build` orders factory 50 to build a Stout `to:` p's task; when
/// the factory builds 77, 77 is `born_to` p and joins it `via: "build"`.
#[test]
fn a_build_to_a_task_of_another_campaign_joins() {
    let p = keyed("p", "P: point", "  priority P2\n");
    let loops = format!(
        "strategy g_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign c_prod for self\n  spawn    campaign g_army for self\n\n\
campaign c_prod \"the production\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     j_build\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
campaign g_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{p}"
    );
    let rules = "rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none and not live(p, my_start(self))\n  priority P2\n\n\
rule j_build \"the production orders a Stout for the army's task\"\n  scope    any\n  each     F in own(factory) : F.done and F.idle and live(p, my_start(self)) and ordered_to(task_of(p, my_start(self)), none) = 0 and count(task_units(task_of(p, my_start(self)))) = 0\n  do       build(unit: F, type: option_of(F, stout), at: pos(F), to: task_of(p, my_start(self)))\n  priority P2\n";
    let factory = |idle: bool, building: i64, queue: i64, production: &str| {
        format!(
            r#"{{"id":50,"def":"armvp","x":500,"z":2000,"hp":3000,"max_hp":3000,"build":1,"queue":{queue},"pending":0,"idle":{idle},"building":{building},"production":{production},"vx":0,"vz":0}}"#
        )
    };
    let mut rt = load(&loops, rules);
    rt.think(&state(1, &[factory(true, -1, 0, "[]")], &[]));
    let id = inst_of(&rt, "p");
    let out = rt.think(&state(2, &[factory(true, -1, 0, "[]")], &[]));
    let tos = handoffs(&out.inputs, "build_to");
    assert_eq!(tos.len(), 1, "{:?}", out.inputs);
    assert_eq!(tos[0]["loop"], "p");
    assert_eq!(tos[0]["by"], "j_build");
    let born = r#"{"id":77,"def":"armstump","x":560,"z":2000,"hp":100,"max_hp":800,"build":0,"queue":0,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}"#;
    let us = [
        factory(false, 77, 1, r#"[{"def":"armstump","n":1}]"#),
        born.to_string(),
    ];
    let out = rt.think(&state(3, &us, &[]));
    assert_eq!(
        handoffs(&out.inputs, "born_to").len(),
        1,
        "{:?}",
        out.inputs
    );
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 77);
    assert_eq!(joins[0]["loop"], "p");
    assert_eq!(joins[0]["via"], "build");
    assert!(member_of(&rt, 77, id));
}
