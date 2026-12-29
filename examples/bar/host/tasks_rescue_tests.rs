// SPDX-License-Identifier: MIT OR Apache-2.0
//! Four task behaviours: a rescue above every form, soft squad tactics, a member's join place and the time since it
//! left a tactic, and a squad task the allocation phase empties ends there.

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

/// A loop with no parameter (`for self`), its own lines `lines` (`rescues` for the safety tactic).
fn plain_loop(name: &str, lines: &str) -> String {
    format!("\ntactic {name} \"a loop of the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
}

/// A tactic keyed by `param` (`P: point`, `E: enemy`, `Q: squad`) with its own lines and its assess lines.
fn keyed(name: &str, param: &str, lines: &str, assess: &str) -> String {
    format!("\ntactic {name}({param}) \"a task of the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{lines}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess{assess}\n")
}

const GLUE: &str = "binding bar {\n  enum g_tag { g_held, g_safe, g_safe2, g_grab, g_taken };\n  enum g_mission { t_att, t_def };\n  fact g_t1(player);\n  fact g_resc(own_unit);\n  fact g_at(point);\n  fact g_none(own_unit);\n  fact g_left(own_unit);\n  fact g_never(own_unit);\n  fact g_freesq(own_unit);\n  fact g_byalloc(own_unit);\n  fact k_formed(player);\n  fact k_ran(squad);\n}\n\n\
rule g_clock \"from the second think on, g_t1 holds\"\n  scope    any\n  do       mark g_t1(self) for bar.long_s\n  priority P3\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nlong_s = 1000\none = 1\ntwo_s = 2\nnear_elmos = 150\nfar_elmos = 5000\nreach_elmos = 1500\nleave_s = 3\nout_s = 3\nend_s = 1000\nfive_s = 5\nbig_s = 100000\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn load_with(loops: &str, rules: &str, params: &str) -> Runtime {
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
        runtime::load_sources_021(sources, params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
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

fn load(loops: &str, rules: &str) -> Runtime {
    load_with(loops, rules, PARAMS)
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

/// Our Pawns 11 (near our start) and 12 (farther), no enemy.
fn two(seq: i64) -> State {
    state(seq, &[pawn(11, 600), pawn(12, 700)], &[])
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

/// The arguments of this think's marks of `fact` (each as the trace shows it).
fn marks(record: &Value, fact: &str) -> Vec<Value> {
    record["marks"].as_array().map_or_else(Vec::new, |ms| {
        ms.iter()
            .filter(|m| m["fact"] == fact)
            .map(|m| m["args"][0].clone())
            .collect()
    })
}

fn tag_of(rt: &Runtime, u: i64) -> String {
    rt.world
        .owners
        .of
        .get(&u)
        .map_or_else(String::new, |o| o.tag_name.clone())
}

/// The safety tactic of these tests: a loop `for self` with `rescues`.
fn safe_loop() -> String {
    plain_loop("r_safe", "  rescues\n")
}

const SAFE_SPAWN: &str = "  spawn    tactic r_safe for self\n";

/// The rescue's claim (P1, in the rescuing loop) on our Pawn near the start, every think from `when`.
fn r_take(when: &str) -> String {
    format!("rule r_take \"the rescue takes our Pawn near the start\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : dist(pos(U), my_start(self)) <= bar.near_elmos{when}\n  claims   unit(U, as: g_safe)\n  do       stop(unit: U)\n  priority P1\n\n")
}

/// A rescuing P1 claim (from the second think) takes the unit a P0 rule's claim holds and orders every think (`taken by
/// r_take (rescues)`; the rescue's candidates come first in the arbiter), and the P0 claim is refused from then on
/// (`rescued by r_take`).
#[test]
fn a_rescue_takes_a_p0_rule_claims_unit() {
    let rules = format!("rule r0_hold \"a P0 claim on every fighter\"\n  scope    any\n  each     U in own(combat)\n  claims   unit(U, as: g_held)\n  do       stop(unit: U)\n  priority P0\n\n{}", r_take(" and g_t1(self)"));
    let mut rt = load(&texts(SAFE_SPAWN, &safe_loop()), &rules);
    rt.think(&two(1));
    assert_eq!(tag_of(&rt, 11), "g_held");
    let out = rt.think(&two(2));
    assert_eq!(
        tag_of(&rt, 11),
        "g_safe",
        "{:?} {:?}",
        handovers(&out.inputs, 11),
        decisions(&out.record, "r_take")
    );
    let line = handovers(&out.inputs, 11)
        .into_iter()
        .find(|l| l["to"].as_str().is_some_and(|t| t.contains("g_safe")))
        .unwrap_or_else(|| panic!("{:?}", out.inputs));
    assert_eq!(line["why"], "taken by r_take (rescues)");
    assert!(
        line["from"].as_str().unwrap().contains("g_held"),
        "{line:?}"
    );
    // the unit the rescue does not want stays the P0 claim's
    assert_eq!(tag_of(&rt, 12), "g_held");
    // (c) the P0 claim is refused in the same think and the next
    let rescued = |record: &Value| {
        decisions(record, "r0_hold")
            .iter()
            .any(|d| d.to_string().contains("unit 11 rescued by r_take"))
    };
    assert!(
        rescued(&out.record),
        "{:?}",
        decisions(&out.record, "r0_hold")
    );
    let out = rt.think(&two(3));
    assert_eq!(tag_of(&rt, 11), "g_safe");
    assert!(
        rescued(&out.record),
        "{:?}",
        decisions(&out.record, "r0_hold")
    );
}

/// An order of a rescuing form (no claim) passes the unit a P0 rule's claim holds; the same order of a P1 form outside
/// the rescue is refused by the owner table.
#[test]
fn a_rescuing_order_passes_a_p0_claim() {
    let rules = "rule r0_hold \"a P0 claim on every fighter for its life, at the first think\"\n  scope    any\n  each     U in own(combat) : not g_t1(self)\n  claims   unit(U, as: g_held, life: 1)\n  do       stop(unit: U)\n  priority P0\n\n\
rule r_move \"the rescue moves our Pawn near the start home\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : g_t1(self) and dist(pos(U), my_start(self)) <= bar.near_elmos\n  do       move_to(unit: U, to: my_start(self))\n  priority P1\n\n\
rule x_move \"a P1 rule outside the rescue moves our other Pawn\"\n  scope    any\n  each     U in own(combat) : g_t1(self) and dist(pos(U), my_start(self)) > bar.near_elmos\n  do       move_to(unit: U, to: my_start(self))\n  priority P1\n";
    let mut rt = load(&texts(SAFE_SPAWN, &safe_loop()), rules);
    rt.think(&two(1));
    let out = rt.think(&two(2));
    let orders: Vec<&Value> = out.record["orders"].as_array().unwrap().iter().collect();
    assert!(
        orders
            .iter()
            .any(|o| o["unit"] == 11 && o["rule"] == "r_move"),
        "{orders:?} {:?}",
        decisions(&out.record, "r_move")
    );
    assert!(
        !orders
            .iter()
            .any(|o| o["unit"] == 12 && o["rule"] == "x_move"),
        "{orders:?}"
    );
    let x = decisions(&out.record, "x_move");
    assert_eq!(x[0]["outcome"], "refused", "{x:?}");
    assert!(x[0].to_string().contains("(owner)"), "{x:?}");
    // the order takes no ownership: the P0 claim still holds the unit
    assert_eq!(tag_of(&rt, 11), "g_held");
}

/// A rescued unit is offered to no task's allocation (a P0 task wanting one Pawn takes the free one, never the rescued
/// one), and a P0 rule's claim on it is refused (`rescued by r_take`, listed in `refused_by_policy`).
#[test]
fn a_rescued_unit_is_taken_by_no_task_and_no_claim() {
    let p = keyed(
        "p",
        "P: point",
        "  priority P0\n  wants    main_group: bar.one own_unit\n",
        "   {}",
    );
    let rules = format!("rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n\
rule r0_grab \"a P0 claim on our Pawn near the start, from the second think\"\n  scope    any\n  each     U in own(combat) : g_t1(self) and dist(pos(U), my_start(self)) <= bar.near_elmos\n  claims   unit(U, as: g_grab)\n  do       stop(unit: U)\n  priority P0\n\n{}", r_take(""));
    let mut rt = load(
        &texts(
            &format!("  spawn    tactic p for started\n{SAFE_SPAWN}"),
            &format!("{p}{}", safe_loop()),
        ),
        &rules,
    );
    rt.think(&two(1));
    assert_eq!(tag_of(&rt, 11), "g_safe");
    let out = rt.think(&two(2));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{joins:?}");
    assert_eq!(
        joins[0]["unit"], 12,
        "the task takes the free Pawn, not the rescued one: {joins:?}"
    );
    assert_eq!(tag_of(&rt, 11), "g_safe");
    let grab = decisions(&out.record, "r0_grab");
    assert_eq!(grab[0]["outcome"], "refused", "{grab:?}");
    assert!(
        grab[0].to_string().contains("unit 11 rescued by r_take"),
        "{grab:?}"
    );
    let rp = out.record["refused_by_policy"]
        .as_array()
        .unwrap_or_else(|| panic!("refused_by_policy: {:?}", out.record));
    assert!(
        rp.iter()
            .any(|e| e["form"] == "r0_grab" && e["units"] == serde_json::json!([11])),
        "{rp:?}"
    );
}

/// Between two rescues the priority rule decides: a P1 rescue takes the unit a P2 rescue holds (`priority P1 over P2`),
/// and the P2 rescue's claim is refused afterwards. This pins that a rescue's own entry is no protection against a
/// higher rescue.
#[test]
fn two_rescues_decide_by_priority() {
    let rules = format!("rule r_low \"a P2 rescue on our Pawn near the start\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : dist(pos(U), my_start(self)) <= bar.near_elmos\n  claims   unit(U, as: g_safe2)\n  do       stop(unit: U)\n  priority P2\n\n{}", r_take(" and g_t1(self)"));
    let mut rt = load(&texts(SAFE_SPAWN, &safe_loop()), &rules);
    rt.think(&two(1));
    assert_eq!(tag_of(&rt, 11), "g_safe2");
    let out = rt.think(&two(2));
    assert_eq!(tag_of(&rt, 11), "g_safe");
    let line = handovers(&out.inputs, 11)
        .into_iter()
        .find(|l| l["to"].as_str().is_some_and(|t| t.contains("g_safe ")))
        .unwrap_or_else(|| panic!("{:?}", out.inputs));
    assert_eq!(line["why"], "priority P1 over P2");
    let low = decisions(&out.record, "r_low");
    assert_eq!(low[0]["outcome"], "refused", "{low:?}");
    assert!(
        low[0].to_string().contains("claimed by claim g_safe "),
        "{low:?}"
    );
}

/// `rescued(U)` holds for the unit a rescue's claim holds, not for one a plain claim holds.
#[test]
fn rescued_reads_the_rescues_entry() {
    let rules = format!("rule r2_hold \"a plain P2 claim on our other Pawn\"\n  scope    any\n  each     U in own(combat) : dist(pos(U), my_start(self)) > bar.near_elmos\n  claims   unit(U, as: g_held)\n  do       stop(unit: U)\n  priority P2\n\n\
rule g_read \"the rescued units\"\n  scope    any\n  each     U in own(combat) : rescued(U)\n  do       mark g_resc(U) for bar.think_s\n  priority P3\n\n{}", r_take(""));
    let mut rt = load(&texts(SAFE_SPAWN, &safe_loop()), &rules);
    let out = rt.think(&two(1));
    assert!(
        marks(&out.record, "g_resc").is_empty(),
        "nothing rescued before the first claims"
    );
    let out = rt.think(&two(2));
    assert_eq!(
        marks(&out.record, "g_resc"),
        vec![serde_json::json!("unit 11")]
    );
}

/// The squads: `k_gather` holds the gathering squads (mission `t_def`, `soft`, P4); `k_sq` the attack squads (`t_att`,
/// firm, P1). The free fighters form one gathering squad at the first think.
fn squad_texts(more_spawns: &str, more_loops: &str) -> String {
    let gather = keyed(
        "k_gather",
        "Q: squad",
        "  squad    t_def\n  soft\n  priority P4\n",
        "   {}",
    );
    let sq = keyed(
        "k_sq",
        "Q: squad",
        "  squad    t_att\n  priority P1\n",
        "   {}",
    );
    texts(
        &format!("  spawn    tactic k_gather for started\n  spawn    tactic k_sq for started\n{more_spawns}"),
        &format!("{gather}{sq}{more_loops}"),
    )
}

const K_FORM: &str = "query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters form a gathering squad once\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_def) if count(k_free) > 0 and not k_formed(self);\n           mark k_formed(self) for bar.long_s if count(k_free) > 0 and not k_formed(self)\n  priority P2\n\n";

/// A soft squad's members read as free (`free(U)` with `squad_of(U)` its squad); a P3 claim takes one: it leaves the
/// squad's task (`taken by k_take (soft)`) and the squad (`release`), the other stays.
#[test]
fn a_soft_squads_member_reads_free_and_a_claim_takes_it_out() {
    let rules = format!("{K_FORM}rule g_free \"the free squad members\"\n  scope    any\n  each     U in own(combat) : free(U) and squad_of(U) != none\n  do       mark g_freesq(U) for bar.think_s\n  priority P3\n\n\
rule k_take \"a P3 claim on our Pawn near the start, from the second think\"\n  scope    any\n  each     U in own(combat) : g_t1(self) and dist(pos(U), my_start(self)) <= bar.near_elmos\n  claims   unit(U, as: g_taken)\n  do       stop(unit: U)\n  priority P3\n");
    let mut rt = load(&squad_texts("", ""), &rules);
    rt.think(&two(1));
    assert_eq!(rt.world.squad_of_unit(11), Some(1));
    assert!(
        rt.world.owners.of[&11].soft,
        "{:?}",
        rt.world.owners.of[&11]
    );
    let out = rt.think(&two(2));
    let mut free = marks(&out.record, "g_freesq");
    free.sort_by_key(|v| v.to_string());
    assert_eq!(
        free,
        vec![serde_json::json!("unit 11"), serde_json::json!("unit 12")]
    );
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{leaves:?}");
    assert_eq!(leaves[0]["why"], "taken by k_take (soft)");
    let lines = out.record["squads"].as_array().cloned().unwrap_or_default();
    assert!(
        lines.iter().any(|s| s["cmd"] == "release"
            && s["squad"] == 1
            && s["units"] == serde_json::json!([11])),
        "{lines:?}"
    );
    assert_eq!(rt.world.squad_of_unit(11), None);
    assert_eq!(rt.world.squad_of_unit(12), Some(1));
    assert_eq!(tag_of(&rt, 11), "g_taken");
}

/// A soft task's `wants` takes a soft squad's member: the started soft task `p` takes the nearer gathering Pawn; it
/// leaves the squad, and it joined by the allocation (`task_joined_by(U) = joined_alloc`).
#[test]
fn a_soft_tasks_wants_takes_a_soft_squads_member() {
    let p = keyed(
        "p",
        "P: point",
        "  priority P2\n  soft\n  wants    main_group: bar.one own_unit\n",
        "   {}",
    );
    let rules = format!("{K_FORM}rule j_start \"start p at our start once, from the second think\"\n  scope    any\n  do       start p(my_start(self)) if g_t1(self) and ended_s(p, my_start(self)) = none\n  priority P2\n\n\
rule g_via \"the units the allocation gave their task\"\n  scope    any\n  each     U in own(combat) : task_joined_by(U) = joined_alloc\n  do       mark g_byalloc(U) for bar.think_s\n  priority P3\n");
    let mut rt = load(
        &squad_texts("  spawn    tactic p for started\n", &p),
        &rules,
    );
    rt.think(&two(1));
    rt.think(&two(2));
    let out = rt.think(&two(3));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["loop"], "p");
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{leaves:?}");
    assert_eq!(leaves[0]["loop"], "k_gather");
    assert_eq!(leaves[0]["why"], "taken by p (alloc) (soft)");
    assert_eq!(rt.world.squad_of_unit(11), None);
    assert_eq!(rt.world.squad_of_unit(12), Some(1));
    assert!(rt.world.owners.of[&11].soft, "a soft task's member");
    // (g) the squad's members joined by the squad command (`joined_grant`), the task's by the allocation
    assert_eq!(
        marks(&out.record, "g_byalloc"),
        vec![serde_json::json!("unit 11")]
    );
}

/// A promotion (`squad_mission` into the firm squad tactic) makes the soft members firm: they are `k_sq`'s at P1 and a
/// P3 claim is refused.
#[test]
fn a_promotion_into_a_firm_squad_tactic_makes_its_members_firm() {
    let rules = format!("{K_FORM}rule k_promote \"the gathering squad becomes an attack squad at the second think\"\n  scope    any\n  each     Q in squads_with(t_def) : g_t1(self)\n  do       squad_mission(squad: Q, mission: t_att)\n  priority P2\n\n\
rule k_poke \"a P3 claim on every fighter, from the third think\"\n  scope    any\n  each     U in own(combat) : g_t1(self) and squad_of(U) != none and squad_mission_of(squad_of(U)) = t_att\n  claims   unit(U, as: g_taken)\n  do       stop(unit: U)\n  priority P3\n");
    let mut rt = load(&squad_texts("", ""), &rules);
    rt.think(&two(1));
    assert!(rt.world.owners.of[&11].soft);
    rt.think(&two(2));
    for u in [11, 12] {
        let o = &rt.world.owners.of[&u];
        assert!(!o.soft, "firm after the promotion: {o:?}");
        assert_eq!(o.priority, 1, "{o:?}");
        assert!(o.describe().contains("(k_sq[squad 1]"), "{}", o.describe());
    }
    let out = rt.think(&two(3));
    let poke = decisions(&out.record, "k_poke");
    assert_eq!(poke[0]["outcome"], "refused", "{poke:?}");
    assert!(poke[0].to_string().contains("granted to k_sq["), "{poke:?}");
}

/// The hunt of the tests: a task per enemy in sight (P2), one Pawn nearest the enemy within `bar.reach_elmos` (our
/// Pawn 12 at 4000 is out of reach of the enemy at 2000), not one that left a hunt less than `bar.out_s` ago; a member
/// leaves `bar.leave_s` after the hunt's start; the hunt ends `bar.end_s` after it.
fn hunt_texts() -> String {
    let h = keyed(
        "h",
        "E: enemy",
        "  priority P2\n  wants    main_group: bar.one own_unit\n  give by  dist(pos(U), enemy_pos(E, seen)) if task_left_s(U, h) >= bar.out_s and dist(pos(U), enemy_pos(E, seen)) <= bar.reach_elmos\n  leaves   when started_s() >= bar.leave_s\n",
        "\n    continue while started_s() < bar.end_s",
    );
    texts("  spawn    tactic h for started\n", &h)
}

const HUNT_START: &str = "rule h_start \"a hunt for each enemy in sight\"\n  scope    any\n  each     E in enemies(seen)\n  do       start h(E) if not live(h, E)\n  priority P2\n\n";

/// `joined_at(U)` is the place of the hunt's enemy, in sight, at the join (2000, 2000), and stays while the enemy moves
/// (to 1900); after the leave it is none, as for a unit in no task.
#[test]
fn joined_at_is_the_keys_seen_place_at_the_join() {
    let rules = format!("{HUNT_START}rule g_where \"the hunt's members' join place\"\n  scope    any\n  in       h\n  each     U in own(combat) : task_of_unit(U) = my_task()\n  do       mark g_at(joined_at(U)) for bar.think_s\n  priority P3\n\n\
rule g_gone \"the units with no join place\"\n  scope    any\n  each     U in own(combat) : joined_at(U) = none\n  do       mark g_none(U) for bar.think_s\n  priority P3\n");
    let mut rt = load(&hunt_texts(), &rules);
    let ours = [pawn(11, 600), pawn(12, 4000)];
    rt.think(&state(1, &ours, &[raider(901, 2000)]));
    let out = rt.think(&state(2, &ours, &[raider(901, 2000)]));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(
        marks(&out.record, "g_at"),
        vec![serde_json::json!([2000, 2000])]
    );
    assert_eq!(
        marks(&out.record, "g_none"),
        vec![serde_json::json!("unit 12")]
    );
    let out = rt.think(&state(3, &ours, &[raider(901, 1900)]));
    assert_eq!(
        marks(&out.record, "g_at"),
        vec![serde_json::json!([2000, 2000])]
    );
    // think 4: the hunt is 3 s old, its member leaves (and stays out for `bar.out_s`)
    let out = rt.think(&state(4, &ours, &[raider(901, 1900)]));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "leaves when");
    assert!(marks(&out.record, "g_at").is_empty(), "{:?}", out.inputs);
    let mut none = marks(&out.record, "g_none");
    none.sort_by_key(|v| v.to_string());
    assert_eq!(
        none,
        vec![serde_json::json!("unit 11"), serde_json::json!("unit 12")]
    );
}

/// `task_left_s(U, h)` counts from the leave (`leaves when` at think 4: 0 there), is a large value for a unit that
/// never left a hunt, and keeps a let-go hunter out of the hunt's `give by` until `bar.out_s` passed: it joins again at
/// think 7.
#[test]
fn task_left_s_counts_from_the_leave_and_is_large_when_never() {
    let rules = format!("{HUNT_START}rule g_lefts \"the units that left a hunt lately\"\n  scope    any\n  each     U in own(combat) : task_left_s(U, h) <= bar.five_s\n  do       mark g_left(U) for bar.think_s\n  priority P3\n\n\
rule g_nevers \"the units that never left a hunt\"\n  scope    any\n  each     U in own(combat) : task_left_s(U, h) >= bar.big_s\n  do       mark g_never(U) for bar.think_s\n  priority P3\n");
    let mut rt = load(&hunt_texts(), &rules);
    let ours = [pawn(11, 600), pawn(12, 4000)];
    let foe = [raider(901, 2000)];
    for seq in 1..=3 {
        rt.think(&state(seq, &ours, &foe));
    }
    let out = rt.think(&state(4, &ours, &foe));
    assert_eq!(handoffs(&out.inputs, "leave").len(), 1, "{:?}", out.inputs);
    assert_eq!(
        marks(&out.record, "g_left"),
        vec![serde_json::json!("unit 11")]
    );
    assert_eq!(
        marks(&out.record, "g_never"),
        vec![serde_json::json!("unit 12")]
    );
    for seq in 5..=6 {
        let out = rt.think(&state(seq, &ours, &foe));
        assert!(
            handoffs(&out.inputs, "join").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
    }
    let out = rt.think(&state(7, &ours, &foe));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
}

/// The end: a member that leaves because its hunt ends (`continue while` fails at 2 s) left it then: `task_left_s` is
/// small at the next think.
#[test]
fn task_left_s_counts_from_the_tasks_end() {
    let rules = format!("{HUNT_START}rule g_lefts \"the units that left a hunt lately\"\n  scope    any\n  each     U in own(combat) : task_left_s(U, h) <= bar.five_s\n  do       mark g_left(U) for bar.think_s\n  priority P3\n");
    let params = PARAMS
        .replace("leave_s = 3", "leave_s = 1000")
        .replace("end_s = 1000", "end_s = 2");
    let mut rt = load_with(&hunt_texts(), &rules, &params);
    let ours = [pawn(11, 600), pawn(12, 4000)];
    let foe = [raider(901, 2000)];
    rt.think(&state(1, &ours, &foe));
    let out = rt.think(&state(2, &ours, &foe));
    assert_eq!(handoffs(&out.inputs, "join").len(), 1, "{:?}", out.inputs);
    assert!(marks(&out.record, "g_left").is_empty());
    let out = rt.think(&state(3, &ours, &foe));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "ended");
    let out = rt.think(&state(4, &ours, &foe));
    assert_eq!(
        marks(&out.record, "g_left"),
        vec![serde_json::json!("unit 11")]
    );
}

/// The hunt's fit read through a define, with no other form reading `task_left_s`. The member `leaves when` at think 4;
/// the same think's allocation sees the leave (`task_left_s` 0 < `bar.out_s`) and does not take it back; it joins again
/// at think 7, as with the fit written in the `give by`. The define's read must mark its tactic, or no leave time is
/// kept.
#[test]
fn a_leave_is_seen_by_the_same_thinks_allocation_through_a_define() {
    let h = keyed(
        "h",
        "E: enemy",
        "  priority P2\n  wants    main_group: bar.one own_unit\n  give by  dist(pos(U), enemy_pos(E, seen)) if h_fit(U, E)\n  leaves   when started_s() >= bar.leave_s\n",
        "\n    continue while started_s() < bar.end_s",
    );
    let rules = format!("{HUNT_START}define h_fit(U: own_unit, E: enemy): bool = task_left_s(U, h) >= bar.out_s and dist(pos(U), enemy_pos(E, seen)) <= bar.reach_elmos\n");
    let mut rt = load(&texts("  spawn    tactic h for started\n", &h), &rules);
    let ours = [pawn(11, 600), pawn(12, 4000)];
    let foe = [raider(901, 2000)];
    rt.think(&state(1, &ours, &foe));
    let out = rt.think(&state(2, &ours, &foe));
    assert_eq!(handoffs(&out.inputs, "join").len(), 1, "{:?}", out.inputs);
    rt.think(&state(3, &ours, &foe));
    let out = rt.think(&state(4, &ours, &foe));
    let leaves = handoffs(&out.inputs, "leave");
    assert_eq!(leaves.len(), 1, "{:?}", out.inputs);
    assert_eq!(leaves[0]["why"], "leaves when");
    assert!(
        handoffs(&out.inputs, "join").is_empty(),
        "taken back in the think it left: {:?}",
        out.inputs
    );
    for seq in 5..=6 {
        let out = rt.think(&state(seq, &ours, &foe));
        assert!(
            handoffs(&out.inputs, "join").is_empty(),
            "think {seq}: {:?}",
            out.inputs
        );
    }
    let out = rt.think(&state(7, &ours, &foe));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
}

/// An attack squad's task whose members all leave in phase 2a (`leaves when`, 2 s after its start) ends there, before
/// the orient: its forms do not run in that think (no `k_runs` decision) and its `end` comes in the same think (`no
/// unit left`).
#[test]
fn a_squad_task_emptied_in_phase_2a_ends_there() {
    let sq = keyed(
        "k_sq",
        "Q: squad",
        "  squad    t_att\n  priority P1\n  leaves   when started_s() >= bar.two_s\n",
        "   {}",
    );
    let rules = "query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters form an attack squad once\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_att) if count(k_free) > 0 and not k_formed(self);\n           mark k_formed(self) for bar.long_s if count(k_free) > 0 and not k_formed(self)\n  priority P2\n\n\
rule k_runs \"the squad's task runs\"\n  scope    any\n  in       k_sq\n  do       mark k_ran(Q) for bar.think_s\n  priority P3\n";
    let mut rt = load(&texts("  spawn    tactic k_sq for started\n", &sq), rules);
    rt.think(&two(1));
    let inst = rt.world.tasks.squads[&1].inst;
    let out = rt.think(&two(2));
    assert_eq!(
        decisions(&out.record, "k_runs").len(),
        1,
        "{:?}",
        out.record["decisions"]
    );
    let out = rt.think(&two(3));
    assert_eq!(handoffs(&out.inputs, "leave").len(), 2, "{:?}", out.inputs);
    assert!(
        decisions(&out.record, "k_runs").is_empty(),
        "no decide for an ended squad task: {:?}",
        decisions(&out.record, "k_runs")
    );
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["id"].as_u64(), Some(u64::from(inst)));
    assert!(
        ends[0]["reason"].as_str().unwrap().contains("no unit left"),
        "{:?}",
        ends[0]
    );
    assert!(rt.world.tasks.squads.is_empty());
}

/// A micro hold on unit `u` (cause `low`, as the micro's retreat of a hurt unit), with no micro loop: the hold stands
/// until the test removes it.
fn micro_hold(rt: &mut Runtime, u: i64) {
    rt.world.micro_holds.insert(
        u,
        crate::world::MicroHold {
            since: 30,
            at: (500, 2000),
            repairer: None,
            ordered: false,
            cause: "low".into(),
            kind: "pull",
        },
    );
}

/// The rescue's claim outlives a micro hold. The rescue claims our Pawn 11 at the first think and keeps it while it
/// holds it (`rescued(U)`), never while the micro holds it (`not micro_held(U)`). The micro holds 11 at thinks 2 and 3:
/// the entry stays `g_safe` (its handover lines: `micro hold` at 2, back to `claim g_safe` at 4, no `lapsed`); after
/// the release the rescue renews it at think 4 and the P0 claim `r0_grab` is refused there (`rescued by r_take`).
/// Without the hold-through the entry lapses at think 3 and `r0_grab` takes the unit.
#[test]
fn a_rescues_claim_outlives_a_micro_hold() {
    let rules = "rule r_take \"the rescue takes our Pawn near the start once and keeps it while it holds it\"\n  scope    any\n  in       r_safe\n  each     U in own(combat) : dist(pos(U), my_start(self)) <= bar.near_elmos and not micro_held(U) and (not g_t1(self) or rescued(U))\n  claims   unit(U, as: g_safe)\n  do       stop(unit: U)\n  priority P1\n\n\
rule r0_grab \"a P0 claim on our Pawn near the start, from the second think\"\n  scope    any\n  each     U in own(combat) : g_t1(self) and dist(pos(U), my_start(self)) <= bar.near_elmos\n  claims   unit(U, as: g_grab)\n  do       stop(unit: U)\n  priority P0\n";
    let mut rt = load(&texts(SAFE_SPAWN, &safe_loop()), rules);
    rt.think(&two(1));
    assert_eq!(tag_of(&rt, 11), "g_safe");
    assert!(rt.world.owners.of[&11].rescue);
    micro_hold(&mut rt, 11);
    let mut lines: Vec<Value> = Vec::new();
    for seq in 2..=3 {
        let out = rt.think(&two(seq));
        lines.extend(handovers(&out.inputs, 11).into_iter().cloned());
        assert_eq!(tag_of(&rt, 11), "g_safe", "think {seq}: {lines:?}");
    }
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["to"], "micro hold");
    rt.world.micro_holds.remove(&11);
    let out = rt.think(&two(4));
    let at4: Vec<&Value> = handovers(&out.inputs, 11);
    assert_eq!(at4.len(), 1, "{at4:?}");
    assert_eq!(at4[0]["from"], "micro hold");
    assert!(at4[0]["to"].as_str().unwrap().contains("g_safe"), "{at4:?}");
    assert_eq!(
        tag_of(&rt, 11),
        "g_safe",
        "{:?}",
        decisions(&out.record, "r_take")
    );
    let take = decisions(&out.record, "r_take");
    assert_eq!(
        take.len(),
        1,
        "the rescue renews its claim after the release: {take:?}"
    );
    let grab = decisions(&out.record, "r0_grab");
    assert_eq!(grab[0]["outcome"], "refused", "{grab:?}");
    assert!(
        grab[0].to_string().contains("unit 11 rescued by r_take"),
        "{grab:?}"
    );
    let out = rt.think(&two(5));
    assert!(handovers(&out.inputs, 11).is_empty(), "{:?}", out.inputs);
    assert_eq!(tag_of(&rt, 11), "g_safe");
}

/// A squad command into a task leaves a micro-held unit out. The free Pawns form a soft gathering squad at the first
/// think and `k_join` joins every free Pawn to it every think; the micro holds Pawn 11 at thinks 1-3: it joins nothing
/// and leaves nothing there (no owner entry, in no squad), and joins at think 4 after the release. Without this it
/// would join the squad's task, leave it at the next think (`micro hold CAUSE`) and be joined again every think.
#[test]
fn a_squad_command_into_a_task_leaves_a_micro_held_unit_out() {
    let rules = format!("{K_FORM}rule k_join \"the free fighters join the gathering squad every think\"\n  scope    any\n  do       squad_join(squad: Q, unit: k_free) for Q in squads_with(t_def) if count(k_free) > 0\n  priority P2\n");
    let mut rt = load(&squad_texts("", ""), &rules);
    micro_hold(&mut rt, 11);
    for seq in 1..=3 {
        let out = rt.think(&two(seq));
        let of11: Vec<&Value> = out
            .inputs
            .iter()
            .filter(|v| v["t"] == "handoff" && v["unit"] == 11)
            .collect();
        assert!(of11.is_empty(), "think {seq}: {of11:?}");
        assert!(
            !rt.world.owners.of.contains_key(&11),
            "think {seq}: {:?}",
            rt.world.owners.of.get(&11)
        );
        assert_eq!(rt.world.squad_of_unit(11), None, "think {seq}");
        assert_eq!(rt.world.squad_of_unit(12), Some(1), "think {seq}");
    }
    rt.world.micro_holds.remove(&11);
    let out = rt.think(&two(4));
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 1, "{:?}", out.inputs);
    assert_eq!(joins[0]["unit"], 11);
    assert_eq!(joins[0]["loop"], "k_gather");
    assert_eq!(rt.world.squad_of_unit(11), Some(1));
}
