// SPDX-License-Identifier: MIT OR Apache-2.0
//! The micro layer: several micro unit kinds, an enemy's last hit (`enemy_hit_s`), and the moves of micro/moves.tacl
//! (bait and dive, kite, spread) beside micro/repair.tacl on hand-made micro states.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, Order, State};
use crate::runtime::{self, Runtime};

const LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\ncampaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  spawn    tactic micro_repair for self\n  spawn    tactic micro_moves for self\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";

// A Pawn (range 180, reload 0.6 s), a Rocketeer (range 475, 45 elmos/s, reload 2.4 s) and a Janus (range 380, reload
// 7.5 s), the Construction Bot.
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370,"reload_time":0.6,"radius":12},
{"name":"armrock","speed":45,"weapons":1,"ground_weapons":1,"range":475,"ground_range":475,"air_range":0,"dps":40,"metal":110,"max_hp":600,"reload_time":2.4,"radius":14},
{"name":"armjanus","speed":40,"weapons":2,"ground_weapons":2,"range":380,"ground_range":380,"air_range":0,"dps":88,"metal":240,"max_hp":1700,"reload_time":7.5,"radius":20},
{"name":"armck","speed":40,"builder":true,"build_speed":80,"build_distance":130,"weapons":0,"metal":110,"max_hp":690}]"#;

fn layer_runtime(extra: &str) -> Runtime {
    layer_runtime_ordered(extra, false)
}

/// With `moves_first` the moves' text comes before the loops' (as a file `layer.tacl` sorts before `loops.tacl`).
fn layer_runtime_ordered(extra: &str, moves_first: bool) -> Runtime {
    let mut texts = vec![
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
        Source {
            path: "moves.tacl".into(),
            text: include_str!("micro/moves.tacl").replace("\r\n", "\n"),
            first_line: 1,
        },
    ];
    if moves_first {
        let m = texts.pop().unwrap();
        texts.insert(0, m);
    }
    let layer = include_str!("micro/moves_params.toml")
        .replace("\r\n", "\n")
        .replace("[bar]\n", "");
    // root_s = 1: at 2 the root (stagger phase 0) first runs at think 2 and spawns nothing at think 1
    let mut params = include_str!("micro/repair_params.toml")
        .replace("\r\n", "\n")
        .replace(
            "[bar]\n",
            &format!("[bar]\nroot_s = 1\nthink_s = 1\n{layer}\n"),
        )
        .replace(
            "micro_units = \"pawn\"",
            "micro_units = \"pawn\"\nmicro_units_rk = \"rocketeer\"",
        );
    // each `key = value` of `extra` replaces the key's line (a new key goes into [bar])
    for line in extra.lines().filter(|l| !l.trim().is_empty()) {
        let key = line.split('=').next().unwrap().trim();
        match params
            .lines()
            .find(|l| l.split('=').next().is_some_and(|k| k.trim() == key))
            .map(str::to_string)
        {
            Some(at) => params = params.replace(&at, line),
            None => params = params.replacen("[bar]\n", &format!("[bar]\n{line}\n"), 1),
        }
    }
    let loaded =
        runtime::load_sources_021(texts, &params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.1","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":500},{"x":5500,"z":3500}],"start":{"x":500,"z":500}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    rt
}

fn unit(id: i64, def: &str, x: i64, z: i64, hp: f64, max_hp: f64, reload_s: f64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":{hp},"max_hp":{max_hp},"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0,"reload_s":{reload_s},"reloaded":{}}}"#,
        reload_s <= 0.0
    )
}

fn enemy(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(r#"{{"id":{id},"def":"{def}","team":1,"x":{x},"z":{z},"vx":0,"vz":0,"hp":1000}}"#)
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

/// A full state with the units (no enemy) at frame 30, then the first micro state at frame 33.
fn first(
    rt: &mut Runtime,
    units: &[String],
    enemies: &[String],
    extra: &str,
) -> crate::runtime::ThinkOut {
    rt.think(&msg("state", 1, 30, units, &[], ""));
    rt.micro_think(&msg("micro", 1, 33, units, enemies, extra))
}

fn steps(orders: &[Order]) -> Vec<(i64, (i64, i64))> {
    let mut v: Vec<_> = orders
        .iter()
        .filter(|o| o.cmd == "micro_step")
        .map(|o| (o.unit, o.at.expect("a step's place")))
        .collect();
    v.sort();
    v
}

fn dist(a: (i64, i64), b: (i64, i64)) -> f64 {
    (((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)) as f64).sqrt()
}

fn ask(rt: &Runtime, q: u16, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    ctx.query(q, args).unwrap()
}

#[test]
fn the_micro_units_are_the_union_of_every_micro_units_parameter() {
    let rt = layer_runtime("");
    assert_eq!(
        rt.world.micro_defs.iter().cloned().collect::<Vec<_>>(),
        vec!["armpw".to_string(), "armrock".to_string()]
    );
}

#[test]
fn an_enemy_s_last_hit_on_ours_is_dated_at_frame_precision() {
    let mut rt = layer_runtime("");
    let units = [unit(1, "armpw", 1000, 1000, 370.0, 370.0, 0.0)];
    let hits = r#","hits":[{"unit":1,"damage":40,"frame":32,"attacker":900,"attacker_def":"armjanus","ax":1300,"az":1000}]"#;
    first(
        &mut rt,
        &units,
        &[
            enemy(900, "armjanus", 1300, 1000),
            enemy(901, "armjanus", 1400, 1000),
        ],
        hits,
    );
    rt.micro_think(&msg(
        "micro",
        2,
        62,
        &units,
        &[
            enemy(900, "armjanus", 1300, 1000),
            enemy(901, "armjanus", 1400, 1000),
        ],
        "",
    ));
    // 30 frames after the hit at frame 32: one second; the other Janus never hit: never.
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_HIT_S,
            &[Val::Ent(binding::ENEMY, 900)]
        ),
        Val::Num(1000)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_HIT_S,
            &[Val::Ent(binding::ENEMY, 901)]
        ),
        Val::Num(1_000_000_000)
    );
}

#[test]
fn the_moves_are_off_by_default() {
    let mut rt = layer_runtime("");
    let units = [
        unit(1, "armrock", 1000, 1000, 600.0, 600.0, 2.0),
        unit(2, "armpw", 1010, 1000, 370.0, 370.0, 0.0),
    ];
    let out = first(&mut rt, &units, &[enemy(900, "armpw", 1200, 1000)], "");
    assert!(steps(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn a_reloading_rocketeer_backs_off_from_a_slower_enemy_about_to_reach_it_not_while_loaded_nor_from_a_faster_one(
) {
    let mut rt = layer_runtime("mk_kite = 1");
    // A Janus (range 380, 40 elmos/s; the Rocketeer 475, 45) 420 away, within its range + the keep 60: the Rocketeer,
    // reloading, backs off at least the shortest step (40) away from it.
    let e = [enemy(900, "armjanus", 1420, 1000)];
    let out = first(
        &mut rt,
        &[unit(1, "armrock", 1000, 1000, 600.0, 600.0, 2.0)],
        &e,
        "",
    );
    let s = steps(&out.orders);
    assert_eq!(s.len(), 1, "{:?}", out.orders);
    assert_eq!(s[0].0, 1);
    assert!(
        s[0].1 .0 < 1000 && (dist(s[0].1, (1420, 1000)) - 460.0).abs() < 3.0,
        "{s:?}"
    );
    // Loaded: it fires instead (no step).
    let mut rt = layer_runtime("mk_kite = 1");
    let out = first(
        &mut rt,
        &[unit(1, "armrock", 1000, 1000, 600.0, 600.0, 0.0)],
        &e,
        "",
    );
    assert!(steps(&out.orders).is_empty(), "{:?}", out.orders);
    // A Pawn (87 elmos/s) outruns it: no kite (backing off only loses fire); nor does a Pawn kite a Pawn.
    let p = [enemy(900, "armpw", 1220, 1000)];
    let mut rt = layer_runtime("mk_kite = 1");
    let out = first(
        &mut rt,
        &[unit(1, "armrock", 1000, 1000, 600.0, 600.0, 2.0)],
        &p,
        "",
    );
    assert!(steps(&out.orders).is_empty(), "{:?}", out.orders);
    let mut rt = layer_runtime("mk_kite = 1");
    let out = first(
        &mut rt,
        &[unit(1, "armpw", 1000, 1000, 370.0, 370.0, 0.5)],
        &p,
        "",
    );
    assert!(steps(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn two_pawns_close_together_in_a_splash_weapon_s_reach_step_apart() {
    let mut rt = layer_runtime("mk_spread = 1\nmt_splash_elmos = 50");
    // The spacing: blast 50 + 2 x 12 + 10 = 84; they stand 20 apart, the Janus 350 away (its range 380).
    let units = [
        unit(1, "armpw", 1000, 1000, 370.0, 370.0, 0.0),
        unit(2, "armpw", 1000, 1020, 370.0, 370.0, 0.0),
    ];
    let out = first(&mut rt, &units, &[enemy(900, "armjanus", 1350, 1010)], "");
    let s = steps(&out.orders);
    assert_eq!(s.len(), 2, "{:?}", out.orders);
    assert!(s[0].1 .1 < 1000 && s[1].1 .1 > 1020, "{s:?}");
    // Out of the Janus's reach (380 + 150): no spread.
    let mut rt = layer_runtime("mk_spread = 1\nmt_splash_elmos = 50");
    let out = first(&mut rt, &units, &[enemy(900, "armjanus", 1600, 1010)], "");
    assert!(steps(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn pawns_wait_outside_a_loaded_janus_but_the_nearest_and_all_dive_once_it_fired() {
    let mut rt = layer_runtime("mk_dive = 1");
    let janus = [enemy(900, "armjanus", 1400, 1000)];
    // Three Pawns 390, 400 and 410 from the Janus (its reach 380 + 80 = 460): the nearest goes on, the others step back
    // to 460.
    let units = [
        unit(1, "armpw", 1010, 1000, 370.0, 370.0, 0.0),
        unit(2, "armpw", 1000, 1000, 370.0, 370.0, 0.0),
        unit(3, "armpw", 990, 1000, 370.0, 370.0, 0.0),
    ];
    let out = first(&mut rt, &units, &janus, "");
    let s = steps(&out.orders);
    assert_eq!(
        s.iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![2, 3],
        "{:?}",
        out.orders
    );
    for (_, p) in &s {
        assert!((dist(*p, (1400, 1000)) - 460.0).abs() < 2.0, "{s:?}");
    }
    // The Janus hit the bait at frame 40: it reloads (7.5 - 1 - 0.1 s left); every Pawn dives to 0.8 x 180 = 144 of it.
    let units = [
        unit(1, "armpw", 1050, 1000, 200.0, 370.0, 0.0),
        unit(2, "armpw", 980, 1000, 370.0, 370.0, 0.0),
        unit(3, "armpw", 980, 1010, 370.0, 370.0, 0.0),
    ];
    let hits = r#","hits":[{"unit":1,"damage":170,"frame":40,"attacker":900,"attacker_def":"armjanus","ax":1400,"az":1000}]"#;
    let out = rt.micro_think(&msg("micro", 2, 43, &units, &janus, hits));
    let s = steps(&out.orders);
    assert_eq!(
        s.iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "{:?}",
        out.orders
    );
    for (_, p) in &s {
        assert!((dist(*p, (1400, 1000)) - 144.0).abs() < 2.0, "{s:?}");
    }
}

#[test]
fn a_tactic_whose_text_comes_before_its_campaign_s_runs_too() {
    // The loops in the texts' order, parents first: a tactic in a file that sorts before its campaign's is spawned all
    // the same, and its micro rules run.
    let mut rt = layer_runtime_ordered("mk_dive = 1", true);
    let units = [
        unit(1, "armpw", 1010, 1000, 370.0, 370.0, 0.0),
        unit(2, "armpw", 1000, 1000, 370.0, 370.0, 0.0),
    ];
    let out = first(&mut rt, &units, &[enemy(900, "armjanus", 1400, 1000)], "");
    assert_eq!(
        steps(&out.orders).iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![2],
        "{:?}",
        out.orders
    );
}

#[test]
fn a_hit_that_killed_its_target_still_dates_the_attacker_s_volley() {
    let mut rt = layer_runtime("");
    let units = [
        unit(1, "armpw", 1000, 1000, 370.0, 370.0, 0.0),
        unit(2, "armpw", 1020, 1000, 370.0, 370.0, 0.0),
    ];
    first(&mut rt, &units, &[enemy(900, "armjanus", 1300, 1000)], "");
    // unit 1 is gone from this micro state (killed by the hit it names)
    let hits = r#","hits":[{"unit":1,"damage":400,"frame":40,"attacker":900,"attacker_def":"armjanus","ax":1300,"az":1000}]"#;
    rt.micro_think(&msg(
        "micro",
        3,
        42,
        &units[1..],
        &[enemy(900, "armjanus", 1300, 1000)],
        hits,
    ));
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_HIT_S,
            &[Val::Ent(binding::ENEMY, 900)]
        ),
        Val::Num(67)
    );
}

#[test]
fn a_per_type_parameter_is_read_by_the_enum_value_s_name_with_a_default() {
    let mut rt = layer_runtime("tp_low_armpw = 0.4\ntp_low_default = 0.6\nmt_tenths = 10");
    first(
        &mut rt,
        &[
            unit(1, "armpw", 1000, 1000, 370.0, 370.0, 0.0),
            unit(2, "armrock", 1100, 1000, 600.0, 600.0, 0.0),
        ],
        &[],
        "",
    );
    // an enum of the texts' whose value names the parameter: mk_step (moves.tacl) reads bar.mk_step_<def>, none here
    let e = |n: &str| {
        Val::Ent(
            taclang::compile::ENUM_KIND,
            rt.program.enum_code(n).unwrap(),
        )
    };
    let t = |d: &str| {
        Val::Ent(
            binding::TYPE,
            rt.world.types.iter().position(|x| x.def.name == d).unwrap() as i64,
        )
    };
    assert_eq!(
        ask(&rt, binding::Q_TYPE_PARAM, &[t("armpw"), e("mk_step")]),
        Val::Num(0)
    );
    rt.world.type_params.insert("bar.mk_step_armpw".into(), 0.4);
    rt.world
        .type_params
        .insert("bar.mk_step_default".into(), 0.6);
    assert_eq!(
        ask(&rt, binding::Q_TYPE_PARAM, &[t("armpw"), e("mk_step")]),
        Val::Num(400)
    );
    assert_eq!(
        ask(&rt, binding::Q_TYPE_PARAM, &[t("armrock"), e("mk_step")]),
        Val::Num(600)
    );
    // the parameters' bar.* keys are the table
    assert_eq!(rt.world.type_params.get("bar.tp_low_armpw"), Some(&0.4));
}
