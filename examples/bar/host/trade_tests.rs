// SPDX-License-Identifier: MIT OR Apache-2.0
//! The value trade (world.rs `take_trade`): a continuous evaluation of the trade of a push, so that it can be called
//! off when the loss rates get too high. The damage our side dealt as metal (the enemies' health drops our side read, a
//! death seen once with the share left), every hit taken, their windows and places, the texts' reads, and the switch
//! that keeps it all off. The expectations are the ledger's own definitions.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::World;

// Our Pawn (range 180); a tower of 480 metal and 2,400 health; a long-range tower of 1,500 metal.
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armhlt","weapons":1,"ground_weapons":1,"range":620,"ground_range":620,"dps":150,"metal":480,"max_hp":2400,"sight":500},
{"name":"tlong","weapons":1,"ground_weapons":1,"range":1300,"ground_range":1300,"dps":80,"metal":1500,"max_hp":3000,"sight":500}]"#;

fn unit(id: i64, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
    )
}

fn full(frame: i64, enemies: &str, extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":{enemies},"defs":{}{extra}}}"#,
        frame / 30,
        unit(5, 1500, 1500),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A micro state: our Pawn, the tower #10 at (2000, 2000) with the health given (none: not listed), and `extra`.
fn micro(frame: i64, hp: Option<f64>, extra: &str) -> State {
    let enemies = match hp {
        Some(h) => format!(
            r#"[{{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000,"hp":{h},"max_hp":2400}}]"#
        ),
        None => "[]".into(),
    };
    let line = format!(
        r#"{{"v":1,"type":"micro","seq":{frame},"frame":{frame},"units":[{{"id":5,"def":"armpw","x":1500,"z":1500,"hp":300,"max_hp":300}}],"enemies":{enemies}{extra}}}"#
    );
    match protocol::parse(&line).expect("a message") {
        Msg::Micro(st) => *st,
        other => panic!("a micro state, not {other:?}"),
    }
}

const TOWER: &str = r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000}]"#;

/// The micro layer on (so a full view is kept between full states, as in a game), the trade on (or not).
fn world(on: bool) -> World {
    let mut w = World::new(60, 60);
    w.micro_defs.insert("armpw".into());
    if on {
        w.type_params.insert("bar.gl".into(), 1.0);
    }
    w
}

const NEAR: i64 = 100_000; // 100 elmos, in thousandths

#[test]
fn the_trade_keeps_nothing_without_its_switch() {
    let mut w = world(false);
    w.update(&full(30, TOWER, ""), &[]);
    w.update_micro(&micro(33, Some(2400.0), ""));
    w.update_micro(&micro(36, Some(1200.0), r#","gone":[10]"#));
    let hit = r#","hits":[{"unit":5,"damage":60,"frame":59}]"#;
    w.update(&full(60, "[]", hit), &[]);
    assert!(
        w.gl_hp.is_empty() && w.gl_dealt.is_empty() && w.gl_gone.is_empty() && w.gl_hits.is_empty()
    );
    assert_eq!(w.dealt_near((2000, 2000), NEAR, 60.0), 0.0);
    assert_eq!(w.taken_near((1500, 1500), NEAR, 60.0), 0.0);
}

#[test]
fn a_health_drop_is_the_share_lost_times_the_cost_a_repair_only_sets_the_reading() {
    let mut w = world(true);
    w.update(&full(30, TOWER, ""), &[]);
    // The first reading gives nothing (nothing to compare it with).
    w.update_micro(&micro(33, Some(2400.0), ""));
    assert_eq!(w.dealt_near((2000, 2000), NEAR, 60.0), 0.0);
    // 2,400 -> 1,800: a quarter of 480 metal.
    w.update_micro(&micro(36, Some(1800.0), ""));
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 120.0).abs() < 1e-6);
    // Repaired to 2,000: no credit; then 1,200: (2,000 - 1,200) / 2,400 x 480 = 160.
    w.update_micro(&micro(39, Some(2000.0), ""));
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 120.0).abs() < 1e-6);
    w.update_micro(&micro(42, Some(1200.0), ""));
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 280.0).abs() < 1e-6);
    // A full state between (it carries no health) neither credits nor forgets the reading.
    w.update(&full(60, TOWER, ""), &[]);
    w.update_micro(&micro(63, Some(600.0), ""));
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 400.0).abs() < 1e-6);
}

#[test]
fn a_death_counts_once_with_the_share_it_had_left() {
    let mut w = world(true);
    w.update(&full(30, TOWER, ""), &[]);
    w.update_micro(&micro(33, Some(2400.0), ""));
    w.update_micro(&micro(36, Some(1200.0), ""));
    // Seen destroyed in a micro state: the half it had left, 240; the full state after it reports it again (the full view
    // had brought it back): nothing more.
    w.update_micro(&micro(39, None, r#","gone":[10]"#));
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 480.0).abs() < 1e-6);
    w.update(&full(60, "[]", r#","gone":[10]"#), &[]);
    assert!((w.dealt_near((2000, 2000), NEAR, 60.0) - 480.0).abs() < 1e-6);
    assert!(!w.gl_hp.contains_key(&10));
}

#[test]
fn a_death_never_read_counts_the_whole_times_its_build_share() {
    let mut w = world(true);
    let two = r#"[{"id":11,"def":"tlong","team":1,"x":3000,"z":1000},{"id":12,"def":"armhlt","team":1,"x":1000,"z":3000,"bp":0.5}]"#;
    w.update(&full(30, two, ""), &[]);
    w.update(&full(60, "[]", r#","gone":[11,12]"#), &[]);
    assert!((w.dealt_near((3000, 1000), NEAR, 60.0) - 1500.0).abs() < 1e-6);
    assert!((w.dealt_near((1000, 3000), NEAR, 60.0) - 240.0).abs() < 1e-6);
    // An enemy of unknown type (a radar blip) gives nothing.
    let blip = r#"[{"id":13,"team":1,"x":500,"z":500}]"#;
    w.update(&full(90, blip, ""), &[]);
    w.update(&full(120, "[]", r#","gone":[13]"#), &[]);
    assert_eq!(w.dealt_near((500, 500), NEAR, 60.0), 0.0);
}

#[test]
fn the_window_the_distance_and_what_is_kept() {
    let mut w = world(true);
    w.type_params.insert("bar.gl_keep_s".into(), 120.0);
    w.update(&full(30, TOWER, ""), &[]);
    w.update_micro(&micro(33, Some(2400.0), ""));
    w.update_micro(&micro(36, Some(1200.0), ""));
    // Elsewhere: nothing; within 600 of (2400, 2000): all of it.
    assert_eq!(w.dealt_near((3000, 3000), NEAR, 60.0), 0.0);
    assert!((w.dealt_near((2400, 2000), 600_000, 60.0) - 240.0).abs() < 1e-6);
    // 90 s later the last 60 s hold nothing, the last 100 s all of it; 150 s later it is no longer kept.
    w.update(&full(36 + 30 * 90, TOWER, ""), &[]);
    assert_eq!(w.dealt_near((2000, 2000), NEAR, 60.0), 0.0);
    assert!((w.dealt_near((2000, 2000), NEAR, 100.0) - 240.0).abs() < 1e-6);
    w.update(&full(36 + 30 * 150, TOWER, ""), &[]);
    assert!(w.gl_dealt.is_empty());
}

#[test]
fn every_hit_is_taken_the_blind_part_as_before() {
    let mut w = world(true);
    // On our Pawn at (1500, 1500): 60 from an attacker not seen, 40 from a Pawn 50 away (in its reach: answerable).
    let hits = r#","hits":[{"unit":5,"damage":60,"frame":29},{"unit":5,"damage":40,"frame":29,"attacker":30,"attacker_def":"armpw","ax":1550,"az":1500}]"#;
    w.update(&full(30, "[]", hits), &[]);
    assert!((w.taken_near((1500, 1500), NEAR, 30.0) - 100.0).abs() < 1e-6);
    assert!((w.blind_fire_near((1500, 1500), NEAR, 30.0) - 60.0).abs() < 1e-6);
    assert_eq!(w.taken_near((3000, 3000), NEAR, 30.0), 0.0);
    // A micro state's hits are not taken again (the full state reports every hit since the last full state).
    let again = r#","hits":[{"unit":5,"damage":40,"frame":32}]"#;
    w.update_micro(&micro(33, None, again));
    assert!((w.taken_near((1500, 1500), NEAR, 30.0) - 100.0).abs() < 1e-6);
}

// ---------------------------------------------------------------- losses and kills by domain
//
// The expectations are the reads' own definitions: the domain is the unit's own, a building's by whether it stands in
// the water; a finished unit's whole metal; each seen death once, the whole metal times the build share.

// A ship, a submarine, an amphibious unit, a hovercraft, an aircraft and two buildings.
const DOMAIN_DEFS: &str = r#"[{"name":"tship","speed":60,"water":true,"move":"boat3","metal":300,"max_hp":1500},
{"name":"tsub","speed":50,"water":true,"move":"sub3","metal":200,"max_hp":800},
{"name":"tamph","speed":45,"move":"abot3","metal":150,"max_hp":900},
{"name":"thover","speed":70,"move":"hover2","metal":130,"max_hp":500},
{"name":"tplane","speed":200,"air":true,"metal":100,"max_hp":200},
{"name":"tfloat","water":true,"metal":450,"max_hp":2900},
{"name":"tland","metal":600,"max_hp":1000}]"#;

/// 16 x 16 cells of 16 elmos: under water (30 deep) west of x = 128, land (5 high) east of it.
fn shore() -> protocol::TerrainMsg {
    let row: Vec<&str> = (0..16).map(|x| if x < 8 { "-30" } else { "5" }).collect();
    let h = vec![format!("[{}]", row.join(",")); 16].join(",");
    let flat = vec![format!("[{}]", vec!["0"; 16].join(",")); 16].join(",");
    let classes = r#"[{"name":"boat3","family":3,"max_slope":1,"depth":8,"xsize":5,"zsize":5},{"name":"sub3","family":3,"max_slope":1,"depth":5,"xsize":3,"zsize":3,"submerged":true},{"name":"abot3","family":1,"max_slope":0.4122,"depth":5000,"xsize":5,"zsize":5},{"name":"hover2","family":2,"max_slope":0.1613,"depth":1000000,"xsize":3,"zsize":3}]"#;
    let line = format!(
        r#"{{"v":1,"type":"terrain","frame":30,"cell":16,"nx":16,"nz":16,"water_damage":0,"classes":{classes},"h":[{h}],"lo":[{h}],"hi":[{h}],"s":[{flat}]}}"#
    );
    match protocol::parse(&line).expect("a message") {
        Msg::Terrain(t) => *t,
        other => panic!("a terrain message, not {other:?}"),
    }
}

fn domain_state(frame: i64, units: &[(i64, &str, i64, i64)], extra: &str) -> State {
    let units: Vec<String> = units
        .iter()
        .map(|(id, def, x, z)| {
            format!(
                r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
            )
        })
        .collect();
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":{}{extra}}}"#,
        frame / 30,
        units.join(","),
        DOMAIN_DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn a_ship_lost_at_the_shore_counts_as_water_and_not_as_land() {
    let mut w = World::new(60, 60);
    w.terrain.set(shore()).expect("a terrain");
    // the ship (#1) lies where the ground is land, the amphibious unit and the hovercraft (#3, #4) over the water, one
    // building (#6) in the water and one (#7) on land
    let ours = [
        (1, "tship", 136, 100),
        (2, "tsub", 40, 100),
        (3, "tamph", 40, 140),
        (4, "thover", 40, 180),
        (5, "tplane", 200, 100),
        (6, "tfloat", 40, 220),
        (7, "tland", 200, 220),
    ];
    w.update(&domain_state(30, &ours, ""), &[]);
    let ship = r#","events":[{"type":"destroyed","unit":1,"def":"tship","frame":59}]"#;
    w.update(&domain_state(60, &ours[1..], ship), &[]);
    assert_eq!(w.lost_in(2, 60.0), 300.0, "a ship is water");
    assert_eq!(w.lost_in(1, 60.0), 0.0, "and not land, wherever it lies");
    let names = ["tsub", "tamph", "thover", "tplane", "tfloat", "tland"];
    let events: Vec<String> = names
        .iter()
        .zip(2..)
        .map(|(n, id)| format!(r#"{{"type":"destroyed","unit":{id},"def":"{n}","frame":89}}"#))
        .collect();
    w.update(
        &domain_state(90, &[], &format!(r#","events":[{}]"#, events.join(","))),
        &[],
    );
    assert_eq!(
        w.lost_in(1, 60.0),
        150.0 + 130.0 + 600.0,
        "amphibious, hovering, a building on land"
    );
    assert_eq!(
        w.lost_in(2, 60.0),
        300.0 + 200.0 + 450.0,
        "ship, submarine, a building in the water"
    );
    assert_eq!(w.lost_in(3, 60.0), 100.0, "the aircraft");
    assert_eq!(w.lost_in(0, 60.0), 0.0, "no domain");
    assert_eq!(w.lost_in(4, 60.0), 0.0, "no domain");
    assert_eq!(w.lost_in(1, 0.0), 0.0, "no seconds");
    // kept bar.lost_keep_s (600) seconds, read over the last s of them
    w.update(&domain_state(90 + 30 * 100, &[], ""), &[]);
    assert_eq!(w.lost_in(3, 60.0), 0.0);
    assert_eq!(w.lost_in(3, 120.0), 100.0);
    w.update(&domain_state(90 + 30 * 601, &[], ""), &[]);
    assert_eq!(w.lost_in(3, 1000.0), 0.0);
    assert!(w.lost_dom.is_empty());
}

#[test]
fn repaired_damage_is_no_kill_and_a_seen_death_counts_once() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_lost(D: 1): metal = lost_in(D, bar.t_s)\nquery t_killed(D: 1): metal = killed_in(D, bar.t_s)\n";
    let source = |path: &str, text: &str| Source {
        path: path.into(),
        text: text.into(),
        first_line: 1,
    };
    let loaded = runtime::load_sources_021(
        vec![source("loops.tacl", loops), source("t.tacl", text)],
        "[bar]\nthink_s = 1\ngl = 1\nt_s = 60\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    // (the micro layer on, as `world` sets it: the full view is kept between full states)
    rt.world.micro_defs.insert("armpw".into());
    rt.think(&full(30, TOWER, ""));
    // damaged to half, then repaired: nothing
    rt.world.update_micro(&micro(33, Some(2400.0), ""));
    rt.world.update_micro(&micro(36, Some(1200.0), ""));
    rt.world.update_micro(&micro(39, Some(2400.0), ""));
    assert_eq!(rt.world.killed_in(1, 60.0), 0.0);
    // damaged again and seen destroyed: the tower's whole 480 metal, not the share it had left
    rt.world.update_micro(&micro(42, Some(600.0), ""));
    rt.world.update_micro(&micro(45, None, r#","gone":[10]"#));
    assert_eq!(rt.world.killed_in(1, 60.0), 480.0);
    // the next full state reports the same death again: once
    rt.think(&full(60, "[]", r#","gone":[10]"#));
    assert_eq!(rt.world.killed_in(1, 60.0), 480.0);
    assert_eq!(rt.world.killed_in(2, 60.0), 0.0);
    // a frame half built counts its build share
    let frame = r#"[{"id":12,"def":"armhlt","team":1,"x":1000,"z":3000,"bp":0.5}]"#;
    rt.think(&full(90, frame, ""));
    rt.think(&full(120, "[]", r#","gone":[12]"#));
    assert_eq!(rt.world.killed_in(1, 60.0), 480.0 + 240.0);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let q = |id, d| ctx.query(id, &[Val::Num(d), Val::Num(60_000)]).unwrap();
    assert_eq!(q(binding::Q_KILLED_IN, 1000), Val::Num(720_000));
    assert_eq!(q(binding::Q_KILLED_IN, 1500), Val::Num(0), "no domain");
    assert_eq!(q(binding::Q_LOST_IN, 1000), Val::Num(0));
}

#[test]
fn texts_read_the_trade() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_dealt(P: point): metal = dealt_near(P, bar.t_r_elmos, bar.t_s)\nquery t_taken(P: point): health = taken_near(P, bar.t_r_elmos, bar.t_s)\n";
    let loaded = runtime::load_sources_021(
        vec![
            Source {
                path: "loops.tacl".into(),
                text: loops.into(),
                first_line: 1,
            },
            Source {
                path: "t.tacl".into(),
                text: text.into(),
                first_line: 1,
            },
        ],
        "[bar]\nthink_s = 1\ngl = 1\nt_r_elmos = 100\nt_s = 60\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.think(&full(30, TOWER, ""));
    rt.world.update_micro(&micro(33, Some(2400.0), ""));
    rt.world.update_micro(&micro(36, Some(1800.0), ""));
    let hit = r#","hits":[{"unit":5,"damage":60,"frame":59}]"#;
    rt.think(&full(60, TOWER, hit));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let p = |x, z| binding::point((x, z));
    let q = |id, args: &[Val]| ctx.query(id, args).unwrap();
    assert_eq!(
        q(
            binding::Q_DEALT_NEAR,
            &[p(2000, 2000), Val::Num(NEAR), Val::Num(60_000)]
        ),
        Val::Num(120_000)
    );
    assert_eq!(
        q(
            binding::Q_TAKEN_NEAR,
            &[p(1500, 1500), Val::Num(NEAR), Val::Num(60_000)]
        ),
        Val::Num(60_000)
    );
}
