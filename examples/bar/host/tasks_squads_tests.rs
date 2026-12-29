// SPDX-License-Identifier: MIT OR Apache-2.0
//! Squads as tasks: a started tactic with `squad MISSION, ...` holds the squads of those missions as its instances.
//! Most tests run a text twice, its squads in the squad store (a tactic per squad `for k_squads(self)`, the missions'
//! group priority `host.group_prio_*` 1) and as tasks (the same tactic `for started` with `squad t_att, t_raid` and
//! `priority P1`): the squads, their units and the orders and refusals of the other forms must be the same (a squad
//! text and its task twin on fixed states). The rest pin what only the tasks have.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// The root, the army (it runs the rest and the squad tactic), a campaign beside it, and `k_sq(Q: squad)`: per squad
/// of `k_squads(self)` (`task` false), or started, the squad tactic of `t_att` and `t_raid` (`task` true). `extra`: the
/// squad tactic's own clauses.
fn loops(task: bool, extra: &str) -> String {
    let (spawn, tactic, assess) = if task {
        (
            "  spawn    tactic k_sq for started\n",
            format!("  squad    t_att, t_raid\n  priority P1\n{extra}"),
            "  assess   {}\n",
        )
    } else {
        (
            "  spawn    tactic k_sq for k_squads(self)\n",
            extra.to_string(),
            "  assess\n    continue while Q in k_squads(self)\n",
        )
    };
    format!(
        "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign t_army for self\n  spawn    campaign t_eco for self\n\n\
campaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n{spawn}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
campaign t_eco \"beside the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic k_sq(Q: squad) \"one per attack or raid squad\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n{tactic}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n{assess}"
    )
}

/// The missions (`t_def` gathers: no group priority, no squad tactic), the squads the store's tactic is spawned for, the
/// free fighters near the start.
const GLUE: &str = "binding bar {\n  enum k_mission { t_att, t_raid, t_def };\n}\n\n\
query k_squads(Pl: player): set(squad) = squads_with(t_att) + squads_with(t_raid)\n\
query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none and dist(pos(U), my_start(self)) <= bar.far_elmos}\n\n";

/// The free fighters form an attack squad when there is none.
const FORM: &str = "rule k_form \"the free fighters form an attack squad\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_att) if count(k_free) > 0 and count(squads()) = 0\n  priority P2\n\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nfar_elmos = 1500\none = 1\ntwo = 2\nthree = 3\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\ngroup_prio_t_att = 1\ngroup_prio_t_raid = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn load_texts(loops: &str, rules: &str) -> Result<Runtime, String> {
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
    let loaded = runtime::load_sources_021(sources, PARAMS).map_err(|e| e.join("\n"))?;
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

fn load(task: bool, extra: &str, rules: &str) -> Runtime {
    load_texts(&loops(task, extra), rules).unwrap_or_else(|e| panic!("task {task}: {e}"))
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

fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

fn decisions<'a>(record: &'a Value, rule: &str) -> Vec<&'a Value> {
    record["decisions"].as_array().map_or_else(Vec::new, |v| {
        v.iter().filter(|d| d["rule"] == rule).collect()
    })
}

/// A think's `squads` lines as the store writes them: (cmd, squad, mission, units); the tasks' `task` field left out.
fn squad_lines(out: &runtime::ThinkOut) -> Vec<(String, i64, String, Vec<i64>)> {
    out.record["squads"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|s| {
            (
                s["cmd"].as_str().unwrap_or("").to_string(),
                s["squad"].as_i64().unwrap_or(-1),
                s["mission"].as_str().unwrap_or("").to_string(),
                s["units"]
                    .as_array()
                    .map_or_else(Vec::new, |v| v.iter().filter_map(|x| x.as_i64()).collect()),
            )
        })
        .collect()
}

/// Every squad as the reads see it: (number, mission, units, parent).
fn squads(rt: &Runtime) -> Vec<(i64, String, Vec<i64>, Option<i64>)> {
    rt.world
        .squad_missions()
        .into_iter()
        .map(|(q, _)| {
            let s = rt.world.squad_record(q).expect("stands");
            let mission = match &s.mission {
                taclang::compile::Val::Ent(_, i) => rt.program.enum_name(*i).unwrap().to_string(),
                _ => String::new(),
            };
            (q, mission, s.units.clone(), s.parent)
        })
        .collect()
}

/// The form: the squad of 11 and 12 is the squad tactic's task (its members granted to `k_sq[squad 1]` at P1, the
/// tactic's priority), as the store's squad was granted to its tactic's instance at the group priority 1: the P3
/// orders beside the army are refused for both alike; the store holds no squad.
#[test]
fn a_squad_tactics_squad_is_its_task_and_holds_its_members_as_the_store_did() {
    let poke = "rule k_poke \"beside the army: every fighter stops\"\n  scope    any\n  in       t_eco\n  do       stop(unit: U) for U in own(combat)\n  priority P3\n";
    let mut seen = Vec::new();
    for task in [false, true] {
        let mut rt = load(task, "", &format!("{FORM}{poke}"));
        let units = [pawn(11, 600), pawn(12, 700)];
        let first = rt.think(&state(1, &units));
        let out = rt.think(&state(2, &units));
        for u in [11, 12] {
            assert_eq!(rt.world.squad_of_unit(u), Some(1), "task {task}");
            let o = &rt.world.owners.of[&u];
            assert!(o.granted && o.priority == 1, "task {task}: {o:?}");
            assert!(
                o.describe().contains("(k_sq[squad 1]"),
                "task {task}: {}",
                o.describe()
            );
        }
        let p = decisions(&out.record, "k_poke");
        assert_eq!(p[0]["outcome"], "refused", "task {task}: {p:?}");
        assert!(
            p[0]["reason"]
                .as_str()
                .unwrap()
                .contains("granted to k_sq["),
            "task {task}: {p:?}"
        );
        if task {
            assert!(rt.world.squads.by_id.is_empty(), "no store squad");
            let js = &rt.world.tasks.squads[&1];
            assert_eq!(
                rt.world.tasks.members_of(&rt.world.owners, js.inst),
                vec![11, 12]
            );
            let starts = handoffs(&first.inputs, "start");
            assert_eq!(starts.len(), 1, "{:?}", first.inputs);
            assert_eq!(starts[0]["by"], "k_form");
            let lines = first.record["squads"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            assert!(
                lines
                    .iter()
                    .any(|s| s["cmd"] == "form" && s["task"] == js.inst),
                "{lines:?}"
            );
        } else {
            assert!(rt.world.tasks.squads.is_empty());
        }
        seen.push((squad_lines(&first), squads(&rt)));
    }
    assert_eq!(seen[0], seen[1], "the store and the tasks");
}

/// The reads: `squads()`, `squads_with`, `squad_units`, `squad_of`, `squad_mission_of`, `squad_mission_s`,
/// `squad_power`, `squad_centre`, `group_of` and `group_priority` read a task squad as the store's: the P0 rule that
/// tests them all fires at think 2 in both texts (none at think 1: no squad yet).
#[test]
fn the_squad_reads_read_a_task_squad_as_a_store_squad() {
    let check = "rule k_check \"every squad read of its members\"\n  scope    any\n  do       stop(unit: U) for U in own(combat) if squad_of(U) != none and squad_mission_of(squad_of(U)) = t_att\n    and U in squad_units(squad_of(U)) and squad_of(U) in squads_with(t_att) and count(squads()) = 1\n    and group_of(U) = squad_of(U) and group_priority(squad_of(U)) = 1 and squad_power(squad_of(U)) > 0\n    and squad_centre(squad_of(U)) != none and squad_mission_s(squad_of(U)) >= 0 and count(squad_units(squad_of(U))) = bar.two\n  priority P0\n";
    for task in [false, true] {
        let mut rt = load(task, "", &format!("{FORM}{check}"));
        let units = [pawn(11, 600), pawn(12, 700)];
        let out = rt.think(&state(1, &units));
        assert!(
            decisions(&out.record, "k_check")
                .iter()
                .all(|d| d["outcome"] != "fired"),
            "task {task}"
        );
        let out = rt.think(&state(2, &units));
        let d = decisions(&out.record, "k_check");
        assert_eq!(d[0]["outcome"], "fired", "task {task}: {d:?}");
    }
}

/// Join, release, mission and end: 13 joins (think 2), the squad turns to a raid (think 3, both missions the tactic's:
/// the task stays), 12 walks off and is released (think 4), the raid of two ends (think 5, its members free). The
/// squads' lines and the squads as read are the same in both texts after every think.
#[test]
fn join_release_mission_and_end_take_effect_on_a_task_squad_as_on_a_store_squad() {
    let rules = format!(
        "{FORM}rule k_join \"a free fighter joins the attack\"\n  scope    any\n  do       squad_join(squad: Q, unit: k_free) for Q in squads_with(t_att) if count(k_free) > 0\n  priority P2\n\n\
rule k_rel \"a member far off leaves\"\n  scope    any\n  do       squad_release(squad: squad_of(U), unit: U) for U in own(combat) if squad_of(U) != none and dist(pos(U), my_start(self)) > bar.far_elmos\n  priority P2\n\n\
rule k_mission \"three attackers raid\"\n  scope    any\n  do       squad_mission(squad: Q, mission: t_raid) for Q in squads_with(t_att) if count(squad_units(Q)) >= bar.three\n  priority P2\n\n\
rule k_end \"a raid under three ends\"\n  scope    any\n  do       squad_end(squad: Q) for Q in squads_with(t_raid) if count(squad_units(Q)) < bar.three\n  priority P2\n"
    );
    let steps: [Vec<String>; 5] = [
        vec![pawn(11, 600), pawn(12, 700)],
        vec![pawn(11, 600), pawn(12, 700), pawn(13, 800)],
        vec![pawn(11, 600), pawn(12, 700), pawn(13, 800)],
        vec![pawn(11, 600), pawn(12, 2500), pawn(13, 800)],
        vec![pawn(11, 600), pawn(12, 2500), pawn(13, 800)],
    ];
    let mut runs: Vec<
        Vec<(
            Vec<(String, i64, String, Vec<i64>)>,
            Vec<(i64, String, Vec<i64>, Option<i64>)>,
        )>,
    > = Vec::new();
    for task in [false, true] {
        let mut rt = load(task, "", &rules);
        let mut run = Vec::new();
        for (i, units) in steps.iter().enumerate() {
            let out = rt.think(&state(i as i64 + 1, units));
            run.push((squad_lines(&out), squads(&rt)));
            if task && i == 3 {
                let leaves = handoffs(&out.inputs, "leave");
                assert!(
                    leaves
                        .iter()
                        .any(|l| l["unit"] == 12 && l["why"] == "squad_release by k_rel"),
                    "{:?}",
                    out.inputs
                );
            }
        }
        // the end frees the members: no owner entry is left
        for u in [11, 12, 13] {
            assert!(
                rt.world.owners.of.get(&u).is_none(),
                "task {task}: {u} {:?}",
                rt.world.owners.of.get(&u)
            );
        }
        if task {
            assert!(rt.world.tasks.squads.is_empty() && rt.world.tasks.insts.is_empty());
        }
        runs.push(run);
    }
    // the expectations, from the commands: join, mission, release, end
    let cmds: Vec<Vec<String>> = runs[1]
        .iter()
        .map(|(lines, _)| lines.iter().map(|l| l.0.clone()).collect())
        .collect();
    assert_eq!(
        cmds,
        vec![
            vec!["form"],
            vec!["join"],
            vec!["mission"],
            vec!["release"],
            vec!["end"]
        ]
    );
    assert_eq!(
        runs[1][2].1,
        vec![(1, "t_raid".to_string(), vec![11, 12, 13], None)]
    );
    assert_eq!(
        runs[1][3].1,
        vec![(1, "t_raid".to_string(), vec![11, 13], None)]
    );
    assert_eq!(runs[0], runs[1], "the store and the tasks");
}

/// Merge and split: two squads of one fighter each merge (think 2: squad 2 ends into 1, the task of squad 2 ends
/// and hands its member), then the fighter that walked off splits into a new squad whose parent is squad 1 (think 3).
#[test]
fn merge_and_split_take_effect_on_task_squads_as_on_store_squads() {
    let rules = "rule k_form \"each free fighter an attack squad of its own\"\n  scope    any\n  do       squad_form(units: U, mission: t_att) for U in k_free if count(squads()) = 0\n  priority P2\n\n\
rule k_merge \"the squads merge while all stand near\"\n  scope    any\n  do       squad_merge(from: Q, into: first(squads())) for Q in squads() if Q != first(squads()) and count(squads()) = bar.two\n    and (all U in own(combat) : dist(pos(U), my_start(self)) <= bar.far_elmos)\n  priority P2\n\n\
rule k_split \"a member far off splits off\"\n  scope    any\n  do       squad_split(squad: squad_of(U), unit: U, mission: t_att) for U in own(combat) if squad_of(U) != none\n    and dist(pos(U), my_start(self)) > bar.far_elmos and count(squad_units(squad_of(U))) > 1\n  priority P2\n";
    let steps: [Vec<String>; 4] = [
        vec![pawn(11, 600), pawn(12, 700)],
        vec![pawn(11, 600), pawn(12, 700)],
        vec![pawn(11, 600), pawn(12, 2500)],
        vec![pawn(11, 600), pawn(12, 2500)],
    ];
    let mut runs = Vec::new();
    for task in [false, true] {
        let mut rt = load(task, "", rules);
        let mut run = Vec::new();
        for (i, units) in steps.iter().enumerate() {
            let out = rt.think(&state(i as i64 + 1, units));
            run.push((squad_lines(&out), squads(&rt)));
            if task && i == 1 {
                let ends = handoffs(&out.inputs, "end");
                assert_eq!(ends.len(), 1, "{:?}", out.inputs);
                assert_eq!(ends[0]["key"], "squad 2");
                assert_eq!(rt.world.tasks.squads[&1].merged, vec![2]);
            }
        }
        runs.push(run);
    }
    assert_eq!(
        runs[1][1].1,
        vec![(1, "t_att".to_string(), vec![11, 12], None)],
        "merged"
    );
    assert_eq!(
        runs[1][2].1,
        vec![
            (1, "t_att".to_string(), vec![11], None),
            (3, "t_att".to_string(), vec![12], Some(1))
        ],
        "split"
    );
    assert_eq!(runs[0], runs[1], "the store and the tasks");
}

/// A gathering squad (`t_def`, the store's: no tactic names it) promoted to an attack moves into the tasks under its
/// number (its members granted to `k_sq[squad 1]`), and back to the store when it gathers again.
#[test]
fn a_mission_of_the_other_place_moves_the_squad_between_the_store_and_the_tasks() {
    let rules = "rule k_form \"the free fighters gather\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_def) if count(k_free) > 0 and count(squads()) = 0\n  priority P2\n\n\
rule k_promote \"a gathering squad near the start attacks\"\n  scope    any\n  do       squad_mission(squad: Q, mission: t_att) for Q in squads_with(t_def) if (all U in own(combat) : dist(pos(U), my_start(self)) <= bar.far_elmos)\n  priority P2\n\n\
rule k_back \"an attack with a fighter far off gathers again\"\n  scope    any\n  do       squad_mission(squad: Q, mission: t_def) for Q in squads_with(t_att) if (some U in own(combat) : dist(pos(U), my_start(self)) > bar.far_elmos)\n  priority P2\n";
    let mut rt = load(true, "", rules);
    let near = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &near));
    assert_eq!(rt.world.squads.of_unit(11), Some(1), "a store squad");
    assert!(rt.world.tasks.squads.is_empty() && rt.world.owners.of.is_empty());
    let out = rt.think(&state(2, &near));
    assert!(rt.world.squads.by_id.is_empty(), "out of the store");
    let js = rt.world.tasks.squads[&1].clone();
    assert_eq!(
        rt.world.tasks.members_of(&rt.world.owners, js.inst),
        vec![11, 12]
    );
    assert_eq!(
        squad_lines(&out),
        vec![("mission".to_string(), 1, "t_att".to_string(), vec![11, 12])]
    );
    let out = rt.think(&state(3, &[pawn(11, 600), pawn(12, 2500)]));
    assert_eq!(
        rt.world.squads.get(1).map(|s| s.units.clone()),
        Some(vec![11, 12]),
        "{:?}",
        out.record["squads"]
    );
    assert!(rt.world.tasks.squads.is_empty() && rt.world.tasks.insts.is_empty());
    assert!(
        rt.world.owners.of.is_empty(),
        "a gathering squad holds nothing"
    );
}

/// A gathering squad promoted into the squad tactic whose member a P1 task holds: the P1 tactic `k_hold`'s allocation
/// takes one member of the gathering squad 1 at think 2 (a squad's unit leaves its squad only at the think's end) and
/// the promotion at that think's end moves the squad into the tasks. The member stays the P1 task's and leaves the
/// squad (a `release` line, why `held by` its owner); the squad task has the other two.
#[test]
fn a_promotion_leaves_a_member_another_task_holds_with_its_holder() {
    let loops = loops(true, "").replace(
        "  spawn    tactic k_sq for started\n",
        "  spawn    tactic k_sq for started\n  spawn    tactic k_hold for started\n",
    );
    let loops = format!(
        "{loops}\ntactic k_hold(P: point) \"a P1 task that wants one unit\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  priority P1\n  wants    main_group: bar.one own_unit\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    );
    let rules = "rule k_start \"start the P1 task once\"\n  scope    any\n  do       start k_hold(my_start(self)) if ended_s(k_hold, my_start(self)) = none\n  priority P2\n\n\
rule k_form \"the free fighters gather\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_def) if count(k_free) > 0 and count(squads()) = 0\n  priority P2\n\n\
rule k_promote \"a gathering squad attacks\"\n  scope    any\n  do       squad_mission(squad: Q, mission: t_att) for Q in squads_with(t_def)\n  priority P2\n";
    let mut rt = load_texts(&loops, rules).unwrap_or_else(|e| panic!("{e}"));
    let units = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &units));
    assert_eq!(
        rt.world.squads.get(1).map(|s| s.units.clone()),
        Some(vec![11, 12, 13]),
        "a gathering squad"
    );
    let out = rt.think(&state(2, &units));
    let hold = rt.world.tasks.by_name["k_hold"];
    let held: Vec<i64> = rt
        .world
        .owners
        .of
        .iter()
        .filter(|(_, o)| o.holder.as_ref().is_some_and(|h| h.li == hold))
        .map(|(u, _)| *u)
        .collect();
    assert_eq!(
        held.len(),
        1,
        "the P1 task keeps its member: {:?} {:?}",
        out.inputs,
        out.record["squads"]
    );
    let h = held[0];
    let others: Vec<i64> = [11, 12, 13].into_iter().filter(|&u| u != h).collect();
    let js = rt.world.tasks.squads[&1].clone();
    assert_eq!(
        rt.world.tasks.members_of(&rt.world.owners, js.inst),
        others,
        "{:?}",
        out.inputs
    );
    assert!(rt.world.squads.by_id.is_empty(), "out of the store");
    assert_eq!(rt.world.squad_of_unit(h), None, "one place: in no squad");
    let lines = out.record["squads"].as_array().cloned().unwrap_or_default();
    assert!(
        lines.iter().any(|s| s["cmd"] == "release"
            && s["squad"] == 1
            && s["units"] == serde_json::json!([h])
            && s["why"]
                .as_str()
                .is_some_and(|w| w.starts_with("held by") && w.contains("k_hold"))),
        "{lines:?}"
    );
    assert_eq!(
        squad_lines(&out).last(),
        Some(&("mission".to_string(), 1, "t_att".to_string(), others))
    );
    assert!(
        handoffs(&out.inputs, "leave")
            .iter()
            .all(|l| l["unit"] != h),
        "{:?}",
        out.inputs
    );
}

/// The join's path the same way: a P2 `squad_join` passes the arbiter for a unit a P3 claim holds (a lower priority),
/// but a squad command does not move a unit a claim owns: 13 stays the claim's and joins nothing (no `join` line, a
/// squad move refused), the squad keeps 11 and 12.
#[test]
fn a_join_leaves_a_unit_a_claim_holds_with_the_claim() {
    let rules = format!(
        "{FORM}rule k_far \"a P3 claim on the fighters far off\"\n  scope    any\n  each     U in own(combat) : dist(pos(U), my_start(self)) > bar.far_elmos\n  claims   unit(U, as: t_def)\n  do       stop(unit: U)\n  priority P3\n\n\
rule k_join \"every fighter in no squad joins the attack\"\n  scope    any\n  do       squad_join(squad: Q, unit: {{U in own(combat) : squad_of(U) = none}}) for Q in squads_with(t_att)\n  priority P2\n"
    );
    let mut rt = load(true, "", &rules);
    let units = [pawn(11, 600), pawn(12, 700), pawn(13, 2500)];
    rt.think(&state(1, &units));
    assert_eq!(
        squads(&rt),
        vec![(1, "t_att".to_string(), vec![11, 12], None)]
    );
    assert_eq!(
        rt.world.owners.of[&13].tag_name, "t_def",
        "the P3 claim holds it"
    );
    let refused = rt.world.owners.stats.moves_refused;
    let out = rt.think(&state(2, &units));
    assert_eq!(
        squads(&rt),
        vec![(1, "t_att".to_string(), vec![11, 12], None)],
        "{:?}",
        out.record["squads"]
    );
    assert_eq!(
        rt.world.owners.of[&13].tag_name, "t_def",
        "{:?}",
        out.inputs
    );
    assert!(squad_lines(&out).is_empty(), "{:?}", out.record["squads"]);
    assert_eq!(rt.world.owners.stats.moves_refused, refused + 1);
}

/// The squad tactic's `wants` fills its squad (the allocation's take is the squad's join): a squad of one formed at
/// think 1 holds three from think 2 (`via: "alloc"`).
#[test]
fn a_squad_tactics_wants_fills_its_squad() {
    let rules = "rule k_form \"the first fighter forms an attack squad\"\n  scope    any\n  do       squad_form(units: U, mission: t_att) for U in own(combat) if U = first(own(combat)) and count(squads()) = 0\n  priority P2\n";
    let mut rt = load(true, "  wants    main_group: bar.three own_unit\n", rules);
    let units = [pawn(11, 600), pawn(12, 700), pawn(13, 800)];
    rt.think(&state(1, &units));
    assert_eq!(squads(&rt), vec![(1, "t_att".to_string(), vec![11], None)]);
    let out = rt.think(&state(2, &units));
    assert_eq!(
        squads(&rt),
        vec![(1, "t_att".to_string(), vec![11, 12, 13], None)]
    );
    let joins = handoffs(&out.inputs, "join");
    assert_eq!(joins.len(), 2, "{:?}", out.inputs);
    assert!(joins
        .iter()
        .all(|j| j["via"] == "alloc" && j["key"] == "squad 1"));
}

/// A squad whose last members died ends at the next full think's start (`no unit left`), in either place.
#[test]
fn a_squad_whose_members_died_ends_in_either_place() {
    for task in [false, true] {
        let mut rt = load(task, "", FORM);
        rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
        let out = rt.think(&state(2, &[]));
        let lines = squad_lines(&out);
        assert_eq!(
            lines,
            vec![("end".to_string(), 1, "t_att".to_string(), vec![])],
            "task {task}"
        );
        assert!(squads(&rt).is_empty(), "task {task}");
    }
}

/// The checker: `squad` on a tactic not started, on one not keyed by a squad, a mission of two tactics, a name that is no
/// enum value, and a `start` of a squad tactic are refused.
#[test]
fn the_checker_refuses_a_squad_clause_out_of_place() {
    let base = loops(true, "");
    let cases: Vec<(String, &str, &str)> = vec![
        (
            base.replace("spawn    tactic k_sq for started", "spawn    tactic k_sq for k_squads(self)"),
            FORM,
            "a squad tactic is spawned `for started`",
        ),
        (
            base.replace("tactic k_sq(Q: squad)", "tactic k_sq(Q: point)"),
            FORM,
            "one parameter of the kind `squad`",
        ),
        (
            base.replace("squad    t_att, t_raid", "squad    t_att, t_nope"),
            FORM,
            "`t_nope` is no value of an enum",
        ),
        (
            format!("{base}\ntactic k_sq2(Q: squad) \"a second\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  squad    t_att\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n")
                .replace("  spawn    tactic k_sq for started\n", "  spawn    tactic k_sq for started\n  spawn    tactic k_sq2 for started\n"),
            FORM,
            "a mission is one tactic's",
        ),
        (
            base.clone(),
            "rule k_start \"a start\"\n  scope    any\n  do       start k_sq(first(squads())) if count(squads()) > 0\n  priority P2\n",
            "`squad_form(units: ..., mission: ...)` starts its instances",
        ),
    ];
    for (loops, rules, want) in cases {
        match load_texts(&loops, rules) {
            Ok(_) => panic!("loaded; wanted {want}"),
            Err(e) => assert!(e.contains(want), "wanted {want}: {e}"),
        }
    }
}
