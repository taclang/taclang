// SPDX-License-Identifier: MIT OR Apache-2.0
//! The micro layer's repair rule set (micro/repair.tacl with micro/repair_params.toml) on hand-made states and micro
//! states, the hold commands and their checks.

use taclang::Source;

use crate::protocol::{self, Msg, Order, State};
use crate::runtime::{self, Runtime};

const LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\ncampaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  spawn    tactic micro_repair for self\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370},
{"name":"armck","speed":40,"builder":true,"build_speed":80,"build_distance":130,"weapons":0,"metal":110,"max_hp":690},
{"name":"armnanotc","speed":0,"builder":true,"build_speed":200,"build_distance":400,"weapons":0,"metal":210,"max_hp":560}]"#;

fn repair_runtime(extra: &str) -> Runtime {
    repair_runtime_full(extra, ("", ""))
}

/// The runtime with one line of the parameters replaced.
fn repair_runtime_with(swap: (&str, &str)) -> Runtime {
    repair_runtime_full("", swap)
}

fn repair_runtime_full(extra: &str, swap: (&str, &str)) -> Runtime {
    let texts = vec![
        Source {
            path: "loops.tacl".into(),
            text: LOOPS.into(),
            first_line: 1,
        },
        Source {
            path: "repair.tacl".into(),
            text: include_str!("micro/repair.tacl").replace("\r\n", "\n"),
            first_line: 1,
        },
        Source {
            path: "table.tacl".into(),
            text: include_str!("micro/table.tacl").replace("\r\n", "\n"),
            first_line: 1,
        },
    ];
    // root_s = 1: at 2 the root (stagger phase 0) first runs at think 2 and spawns nothing at think 1
    let mut params = include_str!("micro/repair_params.toml")
        .replace("\r\n", "\n")
        .replace(
            "[bar]\n",
            &format!("[bar]\nroot_s = 1\nthink_s = 1\n{extra}\n"),
        );
    if !swap.0.is_empty() {
        assert!(params.contains(swap.0), "{}", swap.0);
        params = params.replace(swap.0, swap.1);
    }
    let loaded =
        runtime::load_sources_021(texts, &params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.0","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":500},{"x":5500,"z":3500}],"start":{"x":500,"z":500}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    rt
}

fn pawn(id: i64, x: i64, z: i64, hp: f64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":{z},"hp":{hp},"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn builder(id: i64, def: &str, x: i64, z: i64, jobs: &str) -> String {
    let queue = if jobs.is_empty() { 0 } else { 1 };
    let jobs = if jobs.is_empty() {
        String::new()
    } else {
        format!(r#","jobs":[{jobs}]"#)
    };
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":690,"max_hp":690,"build":1,"queue":{queue},"pending":0,"idle":{},"building":-1,"vx":0,"vz":0{jobs}}}"#,
        queue == 0
    )
}

fn enemy(id: i64, x: i64, z: i64) -> String {
    format!(r#"{{"id":{id},"def":"armpw","team":1,"x":{x},"z":{z},"vx":0,"vz":0,"hp":370}}"#)
}

fn msg(
    kind: &str,
    seq: i64,
    frame: i64,
    units: &[String],
    enemies: &[String],
    extra: &str,
) -> State {
    let line = format!(
        r#"{{"v":1,"type":"{kind}","seq":{seq},"frame":{frame},"micro_units":true,"units":[{}],"enemies":[{}],"defs":{}{extra}}}"#,
        units.join(","),
        enemies.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) | Msg::Micro(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn micro_orders(orders: &[Order]) -> Vec<&Order> {
    orders
        .iter()
        .filter(|o| o.cmd.starts_with("micro_"))
        .collect()
}

/// Three Pawns (1 hurt to `hp1`, 2 and 3 healthy near it), a Construction Bot (50) far behind; the first state has no
/// enemy, then an enemy Pawn comes within reach of 1.
fn opening(rt: &mut Runtime, hp1: f64, damage: f64) -> Vec<Order> {
    let units = [
        pawn(1, 1000, 1000, 370.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let out = rt.think(&msg("state", 1, 30, &units, &[], ""));
    assert!(micro_orders(&out.orders).is_empty(), "{:?}", out.orders);
    let units = [
        pawn(1, 1000, 1000, hp1),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let hits = format!(r#","hits":[{{"unit":1,"damage":{damage},"frame":32}}]"#);
    rt.micro_think(&msg(
        "micro",
        2,
        33,
        &units,
        &[enemy(900, 1150, 1000)],
        &hits,
    ))
    .orders
}

#[test]
fn a_hurt_pawn_in_a_fight_goes_to_the_nearest_free_repairer_which_repairs_it_until_it_is_back() {
    let mut rt = repair_runtime("");
    assert_eq!(rt.micro_config(), Some((3, 200)));
    assert_eq!(
        rt.world.micro_defs.iter().cloned().collect::<Vec<_>>(),
        vec!["armpw".to_string()]
    );
    // 1 at 40 % (148 of 370), hit for 20 in the last frames: it outlives the walk out (148 x 1.5 >= 2.5 x 20); two
    // healthy Pawns near; the Construction Bot 1,500 away and out of reach: the meeting point halfway is safe (the enemy
    // 765 away, its reach 180 + 150).
    let orders = opening(&mut rt, 148.0, 20.0);
    let m = micro_orders(&orders);
    assert_eq!(m.len(), 1, "{orders:?}");
    assert_eq!(
        (
            m[0].cmd,
            m[0].unit,
            m[0].at,
            m[0].target,
            m[0].why.as_deref()
        ),
        ("micro_hold", 1, Some((1000, 1750)), Some(50), Some("low"))
    );
    let h = rt.world.micro_holds.get(&1).expect("held");
    assert_eq!(
        (h.since, h.repairer, h.ordered, h.kind),
        (33, Some(50), false, "repair")
    );
    let j = m[0].to_json();
    assert_eq!(j["why"], "low");
    assert_eq!(j["target"], 50);
    // Walking back, out of the enemy's reach: the repairer is told to repair it.
    let units = [
        pawn(1, 1000, 1500, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let out = rt.micro_think(&msg("micro", 3, 36, &units, &[enemy(900, 1150, 1000)], ""));
    let m = micro_orders(&out.orders);
    assert_eq!(m.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (m[0].cmd, m[0].unit, m[0].target),
        ("micro_repair", 50, Some(1))
    );
    assert!(rt.world.micro_holds[&1].ordered);
    // The repairer has the repair: nothing to do.
    let rep = r#"{"cmd":"repair","target":1}"#;
    let units = [
        pawn(1, 1000, 1700, 200.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2000, rep),
    ];
    let out = rt.micro_think(&msg("micro", 4, 39, &units, &[enemy(900, 1150, 1000)], ""));
    assert!(micro_orders(&out.orders).is_empty(), "{:?}", out.orders);
    // Back at 95 %: its orders back.
    let units = [
        pawn(1, 1000, 1750, 360.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 1800, rep),
    ];
    let out = rt.micro_think(&msg("micro", 5, 42, &units, &[enemy(900, 1150, 1000)], ""));
    let m = micro_orders(&out.orders);
    assert_eq!(m.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (m[0].cmd, m[0].unit, m[0].target, m[0].why.as_deref()),
        ("micro_release", 1, Some(50), Some("healed"))
    );
    assert!(rt.world.micro_holds.is_empty());
}

#[test]
fn a_repairer_that_lost_the_repair_leaves_the_hold_and_the_pawn_finds_another_a_second_later() {
    let mut rt = repair_runtime("");
    opening(&mut rt, 148.0, 20.0);
    let units = [
        pawn(1, 1000, 1500, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
        builder(
            51,
            "armck",
            600,
            1500,
            r#"{"cmd":"build","def":"armck","x":1,"z":2}"#,
        ),
    ];
    let out = rt.micro_think(&msg("micro", 3, 36, &units, &[enemy(900, 1150, 1000)], ""));
    assert_eq!(micro_orders(&out.orders)[0].cmd, "micro_repair");
    // 50's queue has no repair of 1 (another order replaced it): rep_lost.
    let build = r#"{"cmd":"build","def":"armck","x":1,"z":2}"#;
    let units = [
        pawn(1, 1000, 1600, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, build),
        builder(51, "armck", 600, 1500, ""),
    ];
    let out = rt.micro_think(&msg("micro", 4, 39, &units, &[enemy(900, 1150, 1000)], ""));
    // (the drop, and in the same tick the hold's clock of the enemy near)
    let m: Vec<&Order> = micro_orders(&out.orders)
        .into_iter()
        .filter(|o| o.cmd != "micro_stamp")
        .collect();
    assert_eq!(m.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (m[0].cmd, m[0].unit, m[0].target, m[0].why.as_deref()),
        ("micro_drop", 1, Some(50), Some("rep_lost"))
    );
    assert_eq!(rt.world.micro_holds[&1].repairer, None);
    // Without a repairer: the search waits a second from the hold's start (33); at 63 the free 51 is found.
    let units = [
        pawn(1, 1000, 1600, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, build),
        builder(51, "armck", 600, 1500, ""),
    ];
    let out = rt.micro_think(&msg("micro", 5, 57, &units, &[enemy(900, 1150, 1000)], ""));
    let m = micro_orders(&out.orders);
    assert!(m.iter().all(|o| o.cmd == "micro_stamp"), "{m:?}");
    // (51 came in the micro states only: the host takes a new unit from a full state.)
    assert!(!rt.world.units.contains_key(&51));
    let out = rt.think(&msg("state", 6, 60, &units, &[enemy(900, 1150, 1000)], ""));
    assert!(micro_orders(&out.orders)
        .iter()
        .all(|o| o.cmd == "micro_stamp"));
    let out = rt.micro_think(&msg("micro", 7, 63, &units, &[enemy(900, 1150, 1000)], ""));
    let hold: Vec<&Order> = micro_orders(&out.orders)
        .into_iter()
        .filter(|o| o.cmd == "micro_hold")
        .collect();
    assert_eq!(hold.len(), 1, "{:?} {:?}", out.orders, rt.take_micro());
    assert_eq!(
        (hold[0].unit, hold[0].target, hold[0].why.as_deref()),
        (1, Some(51), Some("found"))
    );
    let h = &rt.world.micro_holds[&1];
    assert_eq!(
        (h.since, h.repairer, h.cause.as_str()),
        (33, Some(51), "low")
    );
}

#[test]
fn a_repairer_still_repairing_the_patient_is_found_again() {
    let mut rt = repair_runtime("");
    opening(&mut rt, 148.0, 20.0);
    let ck = |jobs: &str| {
        [
            pawn(1, 1000, 1600, 148.0),
            pawn(2, 1050, 1000, 370.0),
            pawn(3, 1000, 1050, 370.0),
            builder(50, "armck", 1000, 2500, jobs),
        ]
    };
    rt.micro_think(&msg("micro", 3, 36, &ck(""), &[enemy(900, 1150, 1000)], ""));
    let build = r#"{"cmd":"build","def":"armck","x":1,"z":2}"#;
    let out = rt.micro_think(&msg(
        "micro",
        4,
        39,
        &ck(build),
        &[enemy(900, 1150, 1000)],
        "",
    ));
    assert!(out.orders.iter().any(|o| o.cmd == "micro_drop"));
    // a second after the hold began, 50 repairs 1 (as its queue shows): it is free for 1 and found again
    let rep = r#"{"cmd":"repair","target":1}"#;
    let out = rt.micro_think(&msg(
        "micro",
        5,
        63,
        &ck(rep),
        &[enemy(900, 1150, 1000)],
        "",
    ));
    let hold: Vec<&Order> = micro_orders(&out.orders)
        .into_iter()
        .filter(|o| o.cmd == "micro_hold")
        .collect();
    assert_eq!(hold.len(), 1, "{:?} {:?}", out.orders, rt.take_micro());
    assert_eq!(
        (hold[0].target, hold[0].why.as_deref()),
        (Some(50), Some("found"))
    );
}

#[test]
fn the_escape_gate_and_the_cover_keep_a_pawn_in_the_fight() {
    // Hit for 200 lately: 148 x 1.5 < 2.5 x 200, it would die on the way.
    let mut rt = repair_runtime("");
    let orders = opening(&mut rt, 148.0, 200.0);
    assert!(micro_orders(&orders).is_empty(), "{orders:?}");
    // With the gate off (0) it goes.
    let mut rt = repair_runtime_with(("mr_escape_time = 2.5", "mr_escape_time = 0"));
    let orders = opening(&mut rt, 148.0, 200.0);
    assert_eq!(micro_orders(&orders).len(), 1, "{orders:?}");
    // One healthy Pawn near only: no line to step behind.
    let mut rt = repair_runtime("");
    let units = [
        pawn(1, 1000, 1000, 370.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 3000, 3000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let units = [
        pawn(1, 1000, 1000, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 3000, 3000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let out = rt.micro_think(&msg("micro", 2, 33, &units, &[enemy(900, 1150, 1000)], ""));
    assert!(micro_orders(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn one_patient_a_repairer_and_the_second_goes_behind_the_healthy_ones() {
    let mut rt = repair_runtime("");
    let units = [
        pawn(1, 1000, 1000, 370.0),
        pawn(4, 1000, 950, 370.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let units = [
        pawn(1, 1000, 1000, 148.0),
        pawn(4, 1000, 950, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let out = rt.micro_think(&msg("micro", 2, 33, &units, &[enemy(900, 1150, 1000)], ""));
    let m = micro_orders(&out.orders);
    // Both chose 50; the host grants the first (unit 1) and refuses the second (50 has its patient).
    assert_eq!(m.len(), 1, "{:?}", out.orders);
    assert_eq!((m[0].unit, m[0].target), (1, Some(50)));
    // A tick later 50 is taken: 4 steps behind 2 and 3 (their centre, away from the enemy), a hold without repairer.
    let out = rt.micro_think(&msg("micro", 3, 36, &units, &[enemy(900, 1150, 1000)], ""));
    let m = micro_orders(&out.orders);
    let hold: Vec<&&Order> = m.iter().filter(|o| o.cmd == "micro_hold").collect();
    assert_eq!(hold.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (hold[0].unit, hold[0].target, hold[0].why.as_deref()),
        (4, None, Some("low"))
    );
    assert_eq!(rt.world.micro_holds[&4].kind, "pull");
    // behind the centre (1025, 1025) of 2 and 3, 250 away from the enemy at (1150, 1000)
    let (x, z) = hold[0].at.unwrap();
    assert!(
        (x - 780).abs() <= 2 && (z - 1074).abs() <= 2,
        "{:?}",
        hold[0].at
    );
}

#[test]
fn a_hurt_pawn_out_of_a_fight_is_mended_once_a_second_and_a_static_repairer_takes_it_in_its_range()
{
    let mut rt = repair_runtime("");
    let units = [
        pawn(1, 1000, 1000, 370.0),
        builder(60, "armnanotc", 1000, 1800, ""),
    ];
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let units = [
        pawn(1, 1000, 1000, 250.0),
        builder(60, "armnanotc", 1000, 1800, ""),
    ];
    let out = rt.micro_think(&msg("micro", 2, 33, &units, &[], ""));
    let m = micro_orders(&out.orders);
    let hold: Vec<&&Order> = m.iter().filter(|o| o.cmd == "micro_hold").collect();
    assert!(m.iter().any(|o| o.cmd == "micro_stamp"), "{m:?}");
    assert_eq!(hold.len(), 1, "{m:?}");
    // within 0.6 of the turret's build range (400) toward the Pawn: 240 from it
    assert_eq!(
        (
            hold[0].unit,
            hold[0].target,
            hold[0].at,
            hold[0].why.as_deref()
        ),
        (1, Some(60), Some((1000, 1560)), Some("mend"))
    );
}

#[test]
fn a_micro_state_with_the_micro_units_drops_the_ones_it_does_not_carry_and_a_hold_of_a_unit_gone_ends(
) {
    let mut rt = repair_runtime("");
    opening(&mut rt, 148.0, 20.0);
    assert!(rt.world.micro_holds.contains_key(&1));
    let units = [
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    rt.micro_think(&msg("micro", 3, 36, &units, &[], ""));
    assert!(!rt.world.units.contains_key(&1));
    assert!(rt.world.micro_holds.is_empty());
}

#[test]
fn a_pawn_steps_across_the_line_of_a_slow_shot_that_would_hit_it_and_not_again_within_a_second() {
    let mut rt = repair_runtime_with(("mr_dodge = 0", "mr_dodge = 1"));
    let units = [
        pawn(1, 1000, 1000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    // a missile 250 east flying west at 190 elmos a second: it passes the Pawn in 1.3 s, straight at it
    let shot = |x: i64, tracks: bool| {
        format!(
            r#","projectiles":[{{"id":7001,"x":{x},"z":1000,"vx":-190,"vz":0,"speed":190,"tracks":{tracks},"beam":false,"aoe":24}}]"#
        )
    };
    let out = rt.micro_think(&msg("micro", 2, 33, &units, &[], &shot(1250, false)));
    let step: Vec<&Order> = micro_orders(&out.orders)
        .into_iter()
        .filter(|o| o.cmd == "micro_step")
        .collect();
    assert_eq!(step.len(), 1, "{:?}", out.orders);
    // across the line (west): to the north (the left of its flight), 70 away
    assert_eq!((step[0].unit, step[0].at), (1, Some((1000, 930))));
    assert!(runtime::overlay(step[0]));
    // not again within a second
    let out = rt.micro_think(&msg("micro", 3, 36, &units, &[], &shot(1230, false)));
    assert!(
        micro_orders(&out.orders)
            .iter()
            .all(|o| o.cmd != "micro_step"),
        "{:?}",
        out.orders
    );
    // a homing missile, or one 1.6 s away: no step
    let mut rt = repair_runtime_with(("mr_dodge = 0", "mr_dodge = 1"));
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    for (x, tracks) in [(1250, true), (1310, false)] {
        let out = rt.micro_think(&msg("micro", 2, 33, &units, &[], &shot(x, tracks)));
        assert!(
            micro_orders(&out.orders)
                .iter()
                .all(|o| o.cmd != "micro_step"),
            "{x} {tracks}"
        );
    }
    // the dodge off (the default): no step
    let mut rt = repair_runtime("");
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let out = rt.micro_think(&msg("micro", 2, 33, &units, &[], &shot(1250, false)));
    assert!(micro_orders(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn with_the_repairers_margin_a_repairer_near_the_enemy_is_not_taken_and_the_meeting_point_keeps_away(
) {
    // The enemy at (1150, 1000) reaches 180: 50 at (1000, 1500) is 522 away, safe by 150 but not by 400.
    let units = [
        pawn(1, 1000, 1000, 370.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 1500, ""),
    ];
    let hurt = [
        pawn(1, 1000, 1000, 148.0),
        pawn(2, 1050, 1000, 370.0),
        pawn(3, 1000, 1050, 370.0),
        builder(50, "armck", 1000, 1500, ""),
    ];
    let hits = r#","hits":[{"unit":1,"damage":20,"frame":32}]"#;
    let mut rt = repair_runtime("");
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let out = rt.micro_think(&msg("micro", 2, 33, &hurt, &[enemy(900, 1150, 1000)], hits));
    assert_eq!(micro_orders(&out.orders)[0].target, Some(50));
    let mut rt = repair_runtime_with(("mr_rep_margin_elmos = 0", "mr_rep_margin_elmos = 400"));
    rt.think(&msg("state", 1, 30, &units, &[], ""));
    let out = rt.micro_think(&msg("micro", 2, 33, &hurt, &[enemy(900, 1150, 1000)], hits));
    let m = micro_orders(&out.orders);
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!((m[0].target, m[0].why.as_deref()), (None, Some("low")));
}

/// (not a test: a tool) Replays a recorded bridge stream (`TM_STREAM`) through the repair rules with the parameters
/// `TM_PARAMS` (default micro/repair_params.toml) and prints the inputs of the forms `TM_FORMS` (default mr_mend,
/// mr_retreat) in the full thinks from `TM_FROM` (a frame), at most `TM_N` thinks.
#[test]
#[ignore = "needs a recorded game, its file named by TM_STREAM"]
fn replay_a_recording() {
    let path = std::env::var("TM_STREAM").expect("TM_STREAM");
    let mut rt = match std::env::var("TM_PARAMS") {
        Ok(p) => {
            let texts = vec![
                Source {
                    path: "loops.tacl".into(),
                    text: LOOPS.into(),
                    first_line: 1,
                },
                Source {
                    path: "repair.tacl".into(),
                    text: include_str!("micro/repair.tacl").replace("\r\n", "\n"),
                    first_line: 1,
                },
                Source {
                    path: "table.tacl".into(),
                    text: include_str!("micro/table.tacl").replace("\r\n", "\n"),
                    first_line: 1,
                },
            ];
            let params = std::fs::read_to_string(p).expect("the parameters");
            Runtime::new(runtime::load_sources_021(texts, &params).expect("texts"))
                .expect("a runtime")
        }
        Err(_) => repair_runtime(""),
    };
    let forms = std::env::var("TM_FORMS").unwrap_or("mr_mend,mr_retreat".into());
    rt.set_log_inputs(runtime::LogInputs::parse(&forms, 200, 4).expect("forms"))
        .expect("log inputs");
    let from: i64 = std::env::var("TM_FROM")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut n: i64 = std::env::var("TM_N")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    // (TM_TRACE) the hold orders of every tick, as the host's micro lines carry them
    let mut trace = std::env::var("TM_TRACE")
        .ok()
        .map(|p| std::io::BufWriter::new(std::fs::File::create(p).expect("the trace")));
    // (TM_AT) at this micro state's frame: the inputs of a think on it (its message taken as a state), then stop
    let at: i64 = std::env::var("TM_AT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(-1);
    let text = std::fs::read_to_string(path).expect("the stream");
    for line in text.lines() {
        let (frame, out) = match protocol::parse(line) {
            Ok(Msg::Hello(h)) => {
                rt.world.hello(&h);
                continue;
            }
            Ok(Msg::Micro(st)) if st.frame == at => {
                let _ = rt.take_micro();
                let out = rt.micro_think(&st);
                println!("frame {}: {:?}", st.frame, out.orders);
                println!(
                    "frame {}: {}",
                    st.frame,
                    serde_json::to_string(&out.inputs).unwrap()
                );
                println!("frame {}: {:?}", st.frame, rt.take_micro().map(|m| m.0));
                for (u, h) in &rt.world.micro_holds {
                    println!("frame {}: hold {u} {h:?}", st.frame);
                }
                break;
            }
            Ok(Msg::Micro(st)) => (st.frame, rt.micro_think(&st)),
            Ok(Msg::State(st)) => {
                let out = rt.think(&st);
                if st.frame >= from && n > 0 {
                    n -= 1;
                    println!(
                        "frame {}: {}",
                        st.frame,
                        serde_json::to_string(&out.inputs).unwrap()
                    );
                }
                (st.frame, out)
            }
            _ => continue,
        };
        if let Some(t) = trace.as_mut() {
            use std::io::Write;
            let orders: Vec<serde_json::Value> = out
                .orders
                .iter()
                .filter(|o| runtime::overlay(o) && o.cmd != "micro_stamp")
                .map(|o| serde_json::json!([frame, o.unit, o.cmd, o.target, "", o.to_json()]))
                .collect();
            if !orders.is_empty() {
                writeln!(t, "{}", serde_json::json!({"t": "micro", "orders": orders}))
                    .expect("a line");
            }
        }
    }
}

#[test]
fn the_hold_commands_are_overlays_and_checked_against_the_holds() {
    let mut rt = repair_runtime("");
    opening(&mut rt, 148.0, 20.0);
    let o = Order {
        unit: 1,
        cmd: "micro_hold",
        ..Order::default()
    };
    assert!(runtime::overlay(&o));
    let units = [pawn(1, 1000, 1000, 370.0)];
    let _ = rt.think(&msg("state", 3, 60, &units, &[], ""));
    // The hold of 1 is released (healed) at the full think, through the micro loop that runs there too.
    assert!(rt.world.micro_holds.is_empty());
}

/// The thresholds at the health's precision: a Pawn whose experience raised its maximum to 385.4 stands at 192.6,
/// 0.49974 of it (hp_share, kept in thousandths, reads 0.500). It retreats under 0.5; at 192.8 (0.50026) it does not.
#[test]
fn a_share_just_under_a_threshold_counts_at_the_healths_precision() {
    let p1 = |hp: f64| {
        format!(
            r#"{{"id":1,"def":"armpw","x":1000,"z":1000,"hp":{hp},"max_hp":385.4,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
        )
    };
    let holds = |hp: f64| {
        let mut rt = repair_runtime("");
        let units = [
            p1(385.4),
            pawn(2, 1050, 1000, 370.0),
            pawn(3, 1000, 1050, 370.0),
            builder(50, "armck", 1000, 2500, ""),
        ];
        let _ = rt.think(&msg("state", 1, 30, &units, &[], ""));
        let units = [
            p1(hp),
            pawn(2, 1050, 1000, 370.0),
            pawn(3, 1000, 1050, 370.0),
            builder(50, "armck", 1000, 2500, ""),
        ];
        let hits = r#","hits":[{"unit":1,"damage":20,"frame":32}]"#;
        let out = rt.micro_think(&msg(
            "micro",
            2,
            33,
            &units,
            &[enemy(900, 1150, 1000)],
            hits,
        ));
        micro_orders(&out.orders)
            .iter()
            .map(|o| (o.cmd, o.unit, o.why.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        holds(192.6),
        vec![("micro_hold", 1, Some("low".to_string()))]
    );
    assert!(holds(192.8).is_empty());
}

/// The full thinks see what they would see without the micro states: an enemy only a micro state showed, and the units'
/// places it moved, are not in the world the next full state leaves; the hits and the enemies gone come with that full
/// state, as without micro states.
#[test]
fn a_full_think_sees_the_world_as_without_the_micro_states() {
    let units_a = [
        pawn(1, 1000, 1000, 370.0),
        pawn(2, 1050, 1000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let units_m = [
        pawn(1, 1010, 1000, 360.0),
        pawn(2, 1060, 1000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let units_b = [
        pawn(1, 1020, 1000, 350.0),
        pawn(2, 1070, 1000, 370.0),
        builder(50, "armck", 1000, 2500, ""),
    ];
    let hits = r#","hits":[{"unit":1,"damage":20,"frame":40}],"gone":[901]"#;
    // With a micro state between (an enemy only it shows, the hit and an enemy gone), and without.
    let mut with = repair_runtime("");
    let _ = with.think(&msg(
        "state",
        1,
        30,
        &units_a,
        &[enemy(901, 3000, 3000)],
        "",
    ));
    let _ = with.micro_think(&msg(
        "micro",
        2,
        42,
        &units_m,
        &[enemy(900, 1400, 1000)],
        hits,
    ));
    assert!(with.world.full_view.is_some());
    assert!(with.world.enemies.contains_key(&900));
    let _ = with.think(&msg("state", 3, 60, &units_b, &[], hits));
    assert!(with.world.full_view.is_none());
    let mut without = repair_runtime("");
    let _ = without.think(&msg(
        "state",
        1,
        30,
        &units_a,
        &[enemy(901, 3000, 3000)],
        "",
    ));
    let _ = without.think(&msg("state", 2, 60, &units_b, &[], hits));
    assert!(!with.world.enemies.contains_key(&900));
    assert_eq!(
        format!("{:?}", with.world.enemies),
        format!("{:?}", without.world.enemies)
    );
    assert_eq!(
        format!("{:?}", with.world.hits),
        format!("{:?}", without.world.hits)
    );
    assert_eq!(
        format!("{:?}", with.world.units),
        format!("{:?}", without.world.units)
    );
    assert_eq!(
        format!("{:?}", with.world.identified),
        format!("{:?}", without.world.identified)
    );
    // the micro's hits keep the micro states' grain: the full state's sum adds nothing the micro state carried
    assert_eq!(with.world.micro_hits.get(&1), Some(&vec![(40, 20.0)]));
    // a full state's sum beyond the micro states' (a hit after the last micro state) comes at its last frame
    let more = r#","hits":[{"unit":1,"damage":32,"frame":58}]"#;
    let _ = with.micro_think(&msg("micro", 4, 63, &units_b, &[], hits));
    let _ = with.think(&msg("state", 5, 90, &units_b, &[], more));
    assert_eq!(
        with.world.micro_hits.get(&1),
        Some(&vec![(40, 20.0), (40, 20.0), (58, 12.0)])
    );
}
