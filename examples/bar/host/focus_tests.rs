// SPDX-License-Identifier: MIT OR Apache-2.0
//! Focus fire: the host's weapon-target assignment (focus.rs) and micro/focus.tacl on hand-made micro states.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, Order, State};
use crate::runtime::{self, Runtime};

const LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\ncampaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  spawn    tactic micro_focus for self\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";

// A Pawn (range 180, 55 a second, reload 0.6 s: its horizon is the 1 s of ff_horizon_tenths), a Blitz (range 180, 120
// a second), a Tick (100 health), a Janus (1,700 health, 88 a second, 240 metal), a Stout (range 350, 1,900 health).
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370,"reload_time":0.6,"radius":12},
{"name":"armflash","speed":101,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":120,"metal":110,"max_hp":730,"reload_time":0.2,"radius":16},
{"name":"armflea","speed":132,"weapons":1,"ground_weapons":1,"range":140,"ground_range":140,"air_range":0,"dps":30,"metal":21,"max_hp":100,"reload_time":0.5,"radius":8},
{"name":"armjanus","speed":40,"weapons":2,"ground_weapons":2,"range":380,"ground_range":380,"air_range":0,"dps":88,"metal":240,"max_hp":1700,"reload_time":7.5,"radius":20},
{"name":"armstump","speed":75,"weapons":1,"ground_weapons":1,"range":350,"ground_range":350,"air_range":0,"dps":90,"metal":225,"max_hp":1900,"reload_time":1.6,"radius":20},
{"name":"armck","speed":40,"builder":true,"build_speed":80,"build_distance":130,"weapons":0,"metal":110,"max_hp":690},
{"name":"armart","speed":54,"weapons":1,"ground_weapons":1,"range":710,"ground_range":710,"air_range":0,"dps":42.3,"metal":135,"max_hp":620,"reload_time":4.3,"radius":16},
{"name":"corhlt","speed":0,"weapons":1,"ground_weapons":1,"range":620,"ground_range":620,"air_range":0,"dps":200,"metal":400,"max_hp":2600,"reload_time":1.5,"radius":30,"height":40},
{"name":"armbeamer","speed":0,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"dps":100,"metal":200,"max_hp":1500,"reload_time":0.1,"radius":20,"height":40},
{"name":"armmex","speed":0,"weapons":0,"metal":50,"max_hp":280,"radius":24,"height":41}]"#;

fn focus_runtime(extra: &str) -> Runtime {
    focus_runtime_with(extra, "")
}

/// The focus runtime with a text of the test's own whose rules a tactic `t_extra` runs every micro tick.
fn focus_runtime_with(extra: &str, more: &str) -> Runtime {
    let mut texts = vec![
        Source {
            path: "loops.tacl".into(),
            text: if more.is_empty() {
                LOOPS.into()
            } else {
                LOOPS.replace(
                    "  spawn    tactic micro_focus for self\n",
                    "  spawn    tactic micro_focus for self\n  spawn    tactic t_extra for self\n",
                )
            },
            first_line: 1,
        },
        Source {
            path: "focus.tacl".into(),
            text: include_str!("micro/focus.tacl").replace("\r\n", "\n"),
            first_line: 1,
        },
    ];
    if !more.is_empty() {
        texts.push(Source {
            path: "extra.tacl".into(),
            text: more.into(),
            first_line: 1,
        });
    }
    // root_s = 1: at 2 the root (stagger phase 0) first runs at think 2 and spawns nothing at think 1
    let mut params = include_str!("micro/focus_params.toml")
        .replace("\r\n", "\n")
        .replace("[bar]\n", "[bar]\nroot_s = 1\nthink_s = 1\nmicro_s = 0.1\n");
    params.push_str("\n[host]\nmicro_units = \"pawn\"\nmicro_units_bz = \"blitz\"\n");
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

/// One of ours; `aims` is the enemy its weapon aims at now (0: none).
fn unit(id: i64, def: &str, x: i64, z: i64, aims: i64) -> String {
    let w = if aims > 0 {
        format!(r#","wtarget":{aims},"wtarget_set":false"#)
    } else {
        String::new()
    };
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0,"reload_s":0,"reloaded":true{w}}}"#
    )
}

fn enemy(id: i64, def: &str, x: i64, z: i64, hp: f64) -> String {
    format!(r#"{{"id":{id},"def":"{def}","team":1,"x":{x},"z":{z},"vx":0,"vz":0,"hp":{hp}}}"#)
}

fn msg(kind: &str, seq: i64, frame: i64, units: &[String], enemies: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"{kind}","seq":{seq},"frame":{frame},"micro_units":true,"units":[{}],"enemies":[{}],"defs":{}}}"#,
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
fn first(rt: &mut Runtime, units: &[String], enemies: &[String]) -> crate::runtime::ThinkOut {
    rt.think(&msg("state", 1, 30, units, &[]));
    rt.micro_think(&msg("micro", 1, 33, units, enemies))
}

/// The set-targets of a think: (unit, target), sorted.
fn targets(orders: &[Order]) -> Vec<(i64, i64)> {
    let mut v: Vec<_> = orders
        .iter()
        .filter(|o| o.cmd == "set_target")
        .map(|o| (o.unit, o.target.expect("a set-target's target")))
        .collect();
    v.sort();
    v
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

fn per_target(rt: &Runtime) -> std::collections::BTreeMap<i64, usize> {
    let mut m = std::collections::BTreeMap::new();
    for e in rt.world.focus.values() {
        *m.entry(*e).or_insert(0) += 1;
    }
    m
}

#[test]
fn without_ff_cover_nothing_is_assigned_and_with_the_switch_off_no_order_goes() {
    let units = [
        unit(1, "armpw", 1000, 1000, 0),
        unit(2, "armpw", 1000, 1020, 0),
    ];
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1030, 100.0),
    ];
    let mut rt = focus_runtime("ff_cover = 0\nmk_focus = 1");
    let out = first(&mut rt, &units, &foes);
    assert!(rt.world.focus.is_empty());
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
    // the assignment computed, the text switched off
    let mut rt = focus_runtime("mk_focus = 0");
    let out = first(&mut rt, &units, &foes);
    assert_eq!(rt.world.focus.len(), 2);
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn many_cheap_targets_get_just_enough_shooters_each_no_overkill() {
    // Five Pawns (55 a second over 1 s each) and three Ticks of 100 health (need 110): two Pawns a Tick, the fifth on
    // the least covered (the third Tick), never three on one.
    let mut rt = focus_runtime("mk_focus = 1");
    let units: Vec<String> = (0..5)
        .map(|i| unit(1 + i, "armpw", 1000, 1000 + 10 * i, 0))
        .collect();
    let foes = [
        enemy(900, "armflea", 1120, 990, 100.0),
        enemy(901, "armflea", 1120, 1020, 100.0),
        enemy(902, "armflea", 1120, 1050, 100.0),
    ];
    let out = first(&mut rt, &units, &foes);
    let per = per_target(&rt);
    assert_eq!(
        per.values().copied().collect::<Vec<_>>(),
        vec![2, 2, 1],
        "{per:?}"
    );
    // the damage on its way: 110 on two of them, 55 on the third
    let dmg = |e: i64| ask(&rt, binding::Q_FOCUS_DAMAGE, &[Val::Ent(binding::ENEMY, e)]);
    let mut d: Vec<Val> = [900, 901, 902].iter().map(|&e| dmg(e)).collect();
    d.sort();
    assert_eq!(
        d,
        vec![Val::Num(55_000), Val::Num(110_000), Val::Num(110_000)]
    );
    // every Pawn gets its set-target (none aims anywhere yet)
    assert_eq!(targets(&out.orders).len(), 5, "{:?}", out.orders);
}

#[test]
fn the_most_dangerous_per_health_goes_first_and_a_big_target_takes_everyone_in_reach() {
    // Three Pawns reach a Janus (weight 88 + 0.33 x 240 = 167 over 1,700 health) and a Tick (30 + 7 = 37 over 100: more
    // per health): the Tick needs 110, two Pawns; the third goes to the Janus.
    let mut rt = focus_runtime("mk_focus = 1");
    let units: Vec<String> = (0..3)
        .map(|i| unit(1 + i, "armpw", 1000, 1000 + 10 * i, 0))
        .collect();
    let foes = [
        enemy(900, "armjanus", 1150, 1000, 1700.0),
        enemy(901, "armflea", 1150, 1030, 100.0),
    ];
    first(&mut rt, &units, &foes);
    let per = per_target(&rt);
    assert_eq!(per.get(&901), Some(&2), "{per:?}");
    assert_eq!(per.get(&900), Some(&1), "{per:?}");
    // A hurt Janus (200 health, without the value weight: 88 / 200 > 30 / 100) goes first and takes all three (its
    // need 220 is more than their 165).
    let mut rt = focus_runtime("mk_focus = 1\nff_value_dps = 0");
    let foes = [
        enemy(900, "armjanus", 1150, 1000, 200.0),
        enemy(901, "armflea", 1150, 1030, 100.0),
    ];
    first(&mut rt, &units, &foes);
    assert_eq!(per_target(&rt).get(&900), Some(&3), "{:?}", rt.world.focus);
}

#[test]
fn a_unit_keeps_the_target_its_weapon_aims_at_while_it_needs_the_fire_and_leaves_it_once_covered() {
    // Three Pawns all aim at one Tick (need 110): the two nearest keep it (no order: their weapons aim there already),
    // the farthest goes to the other Tick.
    let mut rt = focus_runtime("mk_focus = 1");
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1010, 1000, 900),
        unit(3, "armpw", 980, 1000, 900),
    ];
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1060, 100.0),
    ];
    let out = first(&mut rt, &units, &foes);
    assert_eq!(targets(&out.orders), vec![(3, 901)], "{:?}", out.orders);
    // The next tick, the Tick at 40 health (need 44): one Pawn is enough; the nearer keeps it, the other leaves it.
    let foes = [
        enemy(900, "armflea", 1150, 1000, 40.0),
        enemy(901, "armflea", 1150, 1060, 100.0),
    ];
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1010, 1000, 900),
        unit(3, "armpw", 980, 1000, 901),
    ];
    let out = rt.micro_think(&msg("micro", 2, 36, &units, &foes));
    assert_eq!(targets(&out.orders), vec![(1, 901)], "{:?}", out.orders);
    assert_eq!(rt.world.focus.get(&2), Some(&900));
}

#[test]
fn a_unit_aiming_at_a_durable_target_leaves_it_for_one_much_nearer_death_but_not_for_one_a_little_nearer(
) {
    // Two Stouts (90 a second + 0.33 x 225 = 164 a weight): one at 1,900 health, one at 1,200 (1.58 times the score,
    // above ff_switch 1.25). The two Pawns the engine aimed at the healthy one go to the hurt one: both Stouts need
    // more than they have, so every Pawn ends on the hurt one.
    let mut rt = focus_runtime("mk_focus = 1");
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1000, 1020, 900),
        unit(3, "armpw", 1000, 1040, 901),
    ];
    let foes = [
        enemy(900, "armstump", 1150, 1000, 1900.0),
        enemy(901, "armstump", 1150, 1060, 1200.0),
    ];
    let out = first(&mut rt, &units, &foes);
    assert_eq!(per_target(&rt).get(&901), Some(&3), "{:?}", rt.world.focus);
    assert_eq!(
        targets(&out.orders),
        vec![(1, 901), (2, 901)],
        "{:?}",
        out.orders
    );
    // At 1,700 against 1,900 (1.12 times): they keep the Stout their weapons aim at.
    let mut rt = focus_runtime("mk_focus = 1");
    let foes = [
        enemy(900, "armstump", 1150, 1000, 1900.0),
        enemy(901, "armstump", 1150, 1060, 1700.0),
    ];
    let out = first(&mut rt, &units, &foes);
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn in_the_trade_posture_holders_keep_their_target_past_its_need() {
    // ff_stick 1.5 (a push, a planned hard trade): the three Pawns aiming at one Tick, each under a model order with
    // posture trade (World::model_posture 2), keep it while the damage on its way is under 1.5 x 110; no order goes.
    let mut rt = focus_runtime("mk_focus = 1\nff_stick = 1.5");
    for u in [1, 2, 3] {
        rt.world.model_posture.insert(u, 2);
    }
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1010, 1000, 900),
        unit(3, "armpw", 980, 1000, 900),
    ];
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1060, 100.0),
    ];
    let out = first(&mut rt, &units, &foes);
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
    assert_eq!(per_target(&rt).get(&900), Some(&3), "{:?}", rt.world.focus);
}

#[test]
fn ff_stick_applies_only_to_units_whose_model_order_posture_is_trade() {
    // The same three Pawns on one Tick (need 110; the holders by distance: 2 at 140, 1 at 150, 3 at 170) with ff_stick
    // 1.5. Without a model order (posture 0) or in the survive posture (1) a holder keeps its target only while the
    // fire on it is under 1 x the need, so the farthest leaves for the other Tick.
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1010, 1000, 900),
        unit(3, "armpw", 980, 1000, 900),
    ];
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1060, 100.0),
    ];
    for survive in [false, true] {
        let mut rt = focus_runtime("mk_focus = 1\nff_stick = 1.5");
        if survive {
            for u in [1, 2, 3] {
                rt.world.model_posture.insert(u, 1);
            }
        }
        let out = first(&mut rt, &units, &foes);
        assert_eq!(
            targets(&out.orders),
            vec![(3, 901)],
            "survive {survive}: {:?}",
            out.orders
        );
    }
    // Per unit: the two nearer trade and the farthest survives: it still leaves (110 of fire on its way covers 1 x 110).
    let mut rt = focus_runtime("mk_focus = 1\nff_stick = 1.5");
    rt.world.model_posture.insert(1, 2);
    rt.world.model_posture.insert(2, 2);
    rt.world.model_posture.insert(3, 1);
    let out = first(&mut rt, &units, &foes);
    assert_eq!(targets(&out.orders), vec![(3, 901)], "{:?}", out.orders);
    // The two nearer survive and the farthest trades: it keeps the Tick (110 under 1.5 x 110); no order goes.
    let mut rt = focus_runtime("mk_focus = 1\nff_stick = 1.5");
    rt.world.model_posture.insert(1, 1);
    rt.world.model_posture.insert(2, 1);
    rt.world.model_posture.insert(3, 2);
    let out = first(&mut rt, &units, &foes);
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
    assert_eq!(per_target(&rt).get(&900), Some(&3), "{:?}", rt.world.focus);
}

#[test]
fn a_target_out_of_reach_is_never_given_and_a_held_unit_takes_none() {
    // The Pawn's reach to a Tick: 180 + its radius 8 = 188; the second Tick stands 189 away.
    let mut rt = focus_runtime("mk_focus = 1");
    let units = [
        unit(1, "armpw", 1000, 1000, 0),
        unit(2, "armpw", 1000, 1300, 0),
    ];
    let foes = [
        enemy(900, "armflea", 1188, 1000, 100.0),
        enemy(901, "armflea", 1189, 1000, 100.0),
    ];
    first(&mut rt, &units, &foes);
    assert_eq!(rt.world.focus.get(&1), Some(&900));
    assert_eq!(
        ask(&rt, binding::Q_FOCUS_OPTIONS, &[Val::Ent(binding::OWN, 1)]),
        Val::Num(1000)
    );
    assert_eq!(rt.world.focus.get(&2), None);
    assert_eq!(
        ask(&rt, binding::Q_FOCUS_PICK, &[Val::Ent(binding::OWN, 2)]),
        Val::None
    );
    // A held unit (a retreat) is no shooter: the next state gives it nothing and its fire is not counted.
    rt.world.micro_holds.insert(
        1,
        crate::world::MicroHold {
            since: 33,
            at: (500, 500),
            repairer: None,
            ordered: false,
            cause: "low".into(),
            kind: "pull",
        },
    );
    rt.micro_think(&msg("micro", 2, 36, &units, &foes));
    assert_eq!(rt.world.focus.get(&1), None);
    assert!(
        rt.world.focus_damage.is_empty(),
        "{:?}",
        rt.world.focus_damage
    );
}

#[test]
fn a_lone_unit_or_a_unit_with_one_target_gets_no_order() {
    // N = 1: one Pawn, two Ticks: assigned, but no order (no other unit of ours reaches them).
    let mut rt = focus_runtime("mk_focus = 1");
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1030, 100.0),
    ];
    let out = first(&mut rt, &[unit(1, "armpw", 1000, 1000, 0)], &foes);
    assert_eq!(
        ask(&rt, binding::Q_FOCUS_MATES, &[Val::Ent(binding::OWN, 1)]),
        Val::Num(0)
    );
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
    // M = 1: two Pawns, one Tick: no order either (the engine fires at the only target anyway).
    let mut rt = focus_runtime("mk_focus = 1");
    let units = [
        unit(1, "armpw", 1000, 1000, 0),
        unit(2, "armpw", 1000, 1020, 0),
    ];
    let out = first(&mut rt, &units, &foes[..1]);
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
}

#[test]
fn the_hit_share_of_the_generated_table_sizes_the_fire() {
    // At half a Pawn's damage landing on a Tick (ff_hit_armpw_armflea = 0.5) a Tick takes four Pawns; on the Blitz's
    // shooter default (ff_hit_armflash = 1) one Blitz is enough.
    let mut rt = focus_runtime("mk_focus = 1\nff_hit_armpw_armflea = 0.5\nff_hit_armpw = 0.9");
    let units: Vec<String> = (0..5)
        .map(|i| unit(1 + i, "armpw", 1000, 1000 + 10 * i, 0))
        .collect();
    let foes = [
        enemy(900, "armflea", 1120, 1000, 100.0),
        enemy(901, "armstump", 1120, 1100, 1900.0),
    ];
    first(&mut rt, &units, &foes);
    // the Tick (37 / 100 per health) first: 4 x 27.5 = 110; the fifth Pawn on the Stout
    assert_eq!(per_target(&rt).get(&900), Some(&4), "{:?}", rt.world.focus);
    let dmg = ask(
        &rt,
        binding::Q_FOCUS_DAMAGE,
        &[Val::Ent(binding::ENEMY, 901)],
    );
    assert_eq!(dmg, Val::Num(49_500)); // 55 x 0.9 x 1 s
}

/// The time of a micro tick with 20 and 60 Pawns against as many enemies, focus fire on and off. Run with `cargo test
/// --bin bar focus_tick_cost -- --ignored --nocapture` (a release build gives the real times).
#[test]
#[ignore = "a time measurement"]
fn focus_tick_cost() {
    for n in [20i64, 60] {
        for on in [false, true] {
            let extra = if on {
                "mk_focus = 1"
            } else {
                "mk_focus = 0\nff_cover = 0"
            };
            let mut rt = focus_runtime(extra);
            let units: Vec<String> = (0..n)
                .map(|i| {
                    unit(
                        1 + i,
                        "armpw",
                        1000 + 25 * (i % 10),
                        1000 + 25 * (i / 10),
                        0,
                    )
                })
                .collect();
            let foes: Vec<String> = (0..n)
                .map(|i| {
                    let def = if i % 3 == 0 { "armstump" } else { "armflea" };
                    enemy(
                        1900 + i,
                        def,
                        1300 + 25 * (i % 10),
                        1000 + 25 * (i / 10),
                        100.0,
                    )
                })
                .collect();
            rt.think(&msg("state", 1, 30, &units, &[]));
            let reps = 200;
            let states: Vec<State> = (0..reps)
                .map(|k| msg("micro", 1 + k, 33 + 3 * k, &units, &foes))
                .collect();
            let t0 = std::time::Instant::now();
            for st in &states {
                rt.micro_think(st);
            }
            let per = t0.elapsed().as_secs_f64() * 1000.0 / reps as f64;
            println!(
                "focus tick: {n} units, {n} enemies, focus {}: {per:.3} ms a micro think",
                if on { "on" } else { "off" }
            );
        }
    }
}

// ---- the trade posture through a group, the long-range units' targets, no target it cannot damage ----

/// A text of the test's own: every micro unit is put in the trade posture at every micro tick (as a push's rule does).
const TRADE_ALL: &str = "tactic t_extra \"the test's trade posture\"\n  scope    any\n  cycle    bar.micro_s\n  serves   fight\n  runs     zz_trade\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\nrule zz_trade \"every micro unit trades\"\n  scope    any\n  do       micro_trade(unit: U) for U in micro_units()\n  priority P1\n";

/// The three Pawns of `in_the_trade_posture_holders_keep_their_target_past_its_need` on one Tick (need 110), ff_stick
/// 1.5; the text stamps them in a micro state with no enemy (frame 33), the Ticks come at `frame`.
fn stamped_then_fight(
    extra: &str,
    frame: i64,
) -> (Runtime, crate::runtime::ThinkOut, crate::runtime::ThinkOut) {
    let mut rt = focus_runtime_with(extra, TRADE_ALL);
    let units = [
        unit(1, "armpw", 1000, 1000, 900),
        unit(2, "armpw", 1010, 1000, 900),
        unit(3, "armpw", 980, 1000, 900),
    ];
    let foes = [
        enemy(900, "armflea", 1150, 1000, 100.0),
        enemy(901, "armflea", 1150, 1060, 100.0),
    ];
    rt.think(&msg("state", 1, 30, &units, &[]));
    let quiet = rt.micro_think(&msg("micro", 1, 33, &units, &[]));
    let out = rt.micro_think(&msg("micro", 2, frame, &units, &foes));
    (rt, quiet, out)
}

#[test]
fn micro_trade_puts_a_group_in_the_trade_posture_for_ff_trade_s() {
    // The text's stamp (the trade posture, one for each unit) is an overlay of the host's own: it goes in the think's
    // orders and never to the bridge.
    let (rt, quiet, out) = stamped_then_fight("mk_focus = 1\nff_stick = 1.5\nff_trade_s = 1", 36);
    let stamps: Vec<i64> = quiet
        .orders
        .iter()
        .filter(|o| o.cmd == "micro_trade")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stamps, vec![1, 2, 3], "{:?}", quiet.orders);
    let line = protocol::orders_line(1, &quiet.orders);
    assert!(!line.contains("micro_trade"), "{line}");
    // In the trade posture they keep the Tick their weapons aim at (330 on its way under 1.5 x 110): no order goes.
    assert!(targets(&out.orders).is_empty(), "{:?}", out.orders);
    assert_eq!(per_target(&rt).get(&900), Some(&3), "{:?}", rt.world.focus);
    // Without ff_trade_s the stamp counts for nothing: the farthest leaves for the other Tick, as in the survive posture.
    let (_, _, out) = stamped_then_fight("mk_focus = 1\nff_stick = 1.5", 36);
    assert_eq!(targets(&out.orders), vec![(3, 901)], "{:?}", out.orders);
    // A stamp older than ff_trade_s (0.1 s: 3 frames; the Ticks come 12 frames after it) has run out.
    let (_, _, out) = stamped_then_fight("mk_focus = 1\nff_stick = 1.5\nff_trade_s = 0.1", 45);
    assert_eq!(targets(&out.orders), vec![(3, 901)], "{:?}", out.orders);
}

/// A Shellshocker (10, range 710) behind the `front` (Pawns 1, 2, range 180; a Stout 3), all of ours micro units; two
/// Blitzes (900, 901) at the Pawns' front and `tower` (950) farther; the units are in the trade posture when `trade`
/// (stamped at frame 30, the micro state at 33).
fn artillery_fight(extra: &str, trade: bool, front: &[String], tower: String) -> Runtime {
    let mut rt = focus_runtime(extra);
    rt.world.micro_defs.insert("armart".into());
    rt.world.micro_defs.insert("armstump".into());
    let mut units = vec![unit(10, "armart", 1000, 1000, 0)];
    units.extend(front.iter().cloned());
    let foes = [
        enemy(900, "armflash", 1550, 1000, 730.0),
        enemy(901, "armflash", 1560, 1060, 730.0),
        tower,
    ];
    if trade {
        for u in [10, 1, 2, 3] {
            rt.world.trade_posture.insert(u, 30);
        }
    }
    first(&mut rt, &units, &foes);
    rt
}

#[test]
fn in_the_trade_posture_the_artillery_takes_what_outranges_the_front() {
    // Not all units go for the same opponent at once; long-range units take the targets they outrange, direct-fire
    // units what reaches the front. The Pawns at (1,400, 1,000) reach the Blitzes (150 and 175 away), not the HLT at
    // (1,650, 1,000) (250 away; its range 620 holds them). The Shellshocker reaches all three (550, 563 and 650 away).
    // By Smith's order the Blitzes come first (the HLT's 2,600 health against the Shellshocker's 42 a second alone), so
    // without the posture every unit fires at Blitz 900. In the trade posture with ff_lr_range 700 the Shellshocker
    // takes the HLT, whose range (620) passes the front's longest (the Pawns' 180), and the Pawns keep the Blitz.
    let front = [
        unit(1, "armpw", 1400, 1000, 0),
        unit(2, "armpw", 1400, 1010, 0),
    ];
    let hlt = || enemy(950, "corhlt", 1650, 1000, 2600.0);
    let on = "mk_focus = 1\nff_trade_s = 1\nff_lr_range = 700";
    let rt = artillery_fight(on, false, &front, hlt());
    assert_eq!(rt.world.focus.get(&10), Some(&900), "{:?}", rt.world.focus);
    let rt = artillery_fight("mk_focus = 1\nff_trade_s = 1", true, &front, hlt());
    assert_eq!(
        rt.world.focus.get(&10),
        Some(&900),
        "ff_lr_range 0: {:?}",
        rt.world.focus
    );
    let rt = artillery_fight(on, true, &front, hlt());
    assert_eq!(rt.world.focus.get(&10), Some(&950), "{:?}", rt.world.focus);
    assert_eq!(rt.world.focus.get(&1), Some(&900), "{:?}", rt.world.focus);
    assert_eq!(rt.world.focus.get(&2), Some(&900), "{:?}", rt.world.focus);
    // The text still sees the whole fight: three enemies in its reach, two Pawns beside it.
    assert_eq!(rt.world.focus_options.get(&10), Some(&3));
    assert_eq!(rt.world.focus_mates.get(&10), Some(&2));
}

#[test]
fn the_artillery_takes_a_building_shelling_the_front_that_no_direct_fire_reaches() {
    // An enemy building that hits the group counts even with a range under ff_lr_range where no direct-fire unit of
    // ours can reach it. A Stout (3, range 350) joins the front at (1,000, 1,400) out of every fight's reach, so the
    // front's longest range is 350. A Beamer (range 300, under it) at (1,650, 1,000) holds the Pawns (250 away) and
    // none of our direct-fire shooters reaches it (the Pawns' reach is 200): the Shellshocker (650 away) takes it.
    // Moved to (1,595, 1,000), 195 from the Pawns, they reach it themselves (180 + its radius 20): the Shellshocker
    // stays on the Blitz, the Beamer being no target the front cannot answer.
    let front = [
        unit(1, "armpw", 1400, 1000, 0),
        unit(2, "armpw", 1400, 1010, 0),
        unit(3, "armstump", 1000, 1400, 0),
    ];
    let on = "mk_focus = 1\nff_trade_s = 1\nff_lr_range = 700";
    let rt = artillery_fight(
        on,
        true,
        &front,
        enemy(950, "armbeamer", 1650, 1000, 1500.0),
    );
    assert_eq!(rt.world.focus.get(&10), Some(&950), "{:?}", rt.world.focus);
    let rt = artillery_fight(
        on,
        true,
        &front,
        enemy(950, "armbeamer", 1595, 1000, 1500.0),
    );
    assert_eq!(rt.world.focus.get(&10), Some(&900), "{:?}", rt.world.focus);
}

#[test]
fn no_shooter_takes_a_building_under_the_water() {
    // A target the weapon cannot damage is no target. The whole map lies 60 under the water. An extractor (41 high) at
    // (1,100, 1,000) is under it; a Tick at (1,150, 1,000) swims (a mobile unit is no building). The Pawns' options are
    // the Tick alone and no pick is the extractor.
    let flood = |rt: &mut Runtime| {
        let n = 6 * 4;
        rt.world
            .terrain
            .set(protocol::TerrainMsg {
                frame: 30,
                cell: 1024,
                nx: 6,
                nz: 4,
                water_damage: 0.0,
                h: vec![-60.0; n],
                lo: vec![-60.0; n],
                hi: vec![-60.0; n],
                slope: vec![0.0; n],
                block: Vec::new(),
                classes: Default::default(),
                ms: 12.5,
            })
            .expect("a terrain");
    };
    let units = [
        unit(1, "armpw", 1000, 1000, 0),
        unit(2, "armpw", 1000, 1010, 0),
    ];
    let foes = [
        enemy(960, "armmex", 1100, 1000, 280.0),
        enemy(900, "armflea", 1150, 1000, 100.0),
    ];
    let mut rt = focus_runtime("mk_focus = 1");
    flood(&mut rt);
    first(&mut rt, &units, &foes);
    assert_eq!(rt.world.focus_options.get(&1), Some(&1));
    assert!(
        rt.world.focus.values().all(|&t| t != 960),
        "{:?}",
        rt.world.focus
    );
}

/// The picks of three Pawns at (1,000, 1,000) against `foes`, the first of them aiming at `aims` (0: none).
fn pawns_picks(extra: &str, aims: i64, foes: &[String]) -> Runtime {
    let units = [
        unit(1, "armpw", 1000, 1000, aims),
        unit(2, "armpw", 1000, 1010, 0),
        unit(3, "armpw", 1000, 1020, 0),
    ];
    let mut rt = focus_runtime(extra);
    first(&mut rt, &units, foes);
    rt
}

#[test]
fn what_can_shoot_is_picked_though_an_extractor_scores_higher_or_it_is_covered() {
    // With ff_value_dps 10 the extractor's weight 500 over 280 health beats the Janus's 2,488 over 1,700, and the
    // Tick's 240 over 100 beats both.
    let p = "mk_focus = 1\nff_value_dps = 10";
    let mex = || enemy(960, "armmex", 1150, 1030, 280.0);
    // the extractor scores higher and one Pawn aims at it: all three fire at the Janus
    let foes = [enemy(900, "armjanus", 1150, 1000, 1700.0), mex()];
    let rt = pawns_picks(p, 960, &foes);
    assert_eq!(per_target(&rt).get(&900), Some(&3), "{:?}", rt.world.focus);
    // the text still sees the whole fight
    assert_eq!(rt.world.focus_options.get(&1), Some(&2));
    assert_eq!(rt.world.focus_mates.get(&1), Some(&2));
    // two Pawns cover the Tick: the third takes it too, not the extractor
    let foes = [enemy(901, "armflea", 1150, 1000, 100.0), mex()];
    let rt = pawns_picks(p, 0, &foes);
    assert_eq!(per_target(&rt).get(&901), Some(&3), "{:?}", rt.world.focus);
}

#[test]
fn with_no_armed_enemy_in_reach_the_shooters_still_pick() {
    // Two extractors, and a Janus out of the Pawns' reach (500 away, their reach about 200).
    let foes = [
        enemy(960, "armmex", 1150, 1000, 280.0),
        enemy(961, "armmex", 1150, 1030, 100.0),
        enemy(900, "armjanus", 1500, 1000, 1700.0),
    ];
    let rt = pawns_picks("mk_focus = 1", 960, &foes);
    assert!(!rt.world.focus.is_empty());
}
