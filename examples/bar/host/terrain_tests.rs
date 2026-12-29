// SPDX-License-Identifier: MIT OR Apache-2.0
//! The terrain and our units' fire (terrain.rs): the terrain message, reach by movement class as the engine's speed
//! test passes the ground (slope, water depth, water damage, terrain types, footprint), the ground's height and the
//! line of fire out of a crater, our units' firings and damage dealt, the texts' reads, and what each read gives while
//! the host has no terrain.
//!
//! The expectations come from the engine's move rules (Recoil `CMoveMath::GroundSpeedMod`, `HoverSpeedMod`,
//! `ShipSpeedMod`, `MoveDef::TestMoveSquareRange` over the footprint) and the geometry of the made-up maps below,
//! worked out by hand in the comments; the movement classes' numbers are those the engine reports for BAR's bot2, bot3,
//! sbot2, tank2, hover2, abot3 and boat3.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, State, TerrainMsg};
use crate::runtime::{self, Runtime};
use crate::terrain::Snap;
use crate::world::World;

/// The host's default snap.
const WIDE: Snap = Snap {
    elmos: 64.0,
    unit: 160.0,
    share: 0.01,
};

const CLASSES: &str = r#"[{"name":"bot2","family":1,"max_slope":0.4122,"depth":20,"xsize":3,"zsize":3},
{"name":"bot3","family":1,"max_slope":0.4122,"depth":20,"xsize":5,"zsize":5},
{"name":"sbot2","family":1,"max_slope":0.4122,"depth":5,"xsize":3,"zsize":3},
{"name":"tank2","family":0,"max_slope":0.109,"depth":20,"xsize":3,"zsize":3},
{"name":"hover2","family":2,"max_slope":0.1613,"depth":1000000,"xsize":3,"zsize":3},
{"name":"abot3","family":1,"max_slope":0.4122,"depth":5000,"xsize":5,"zsize":5},
{"name":"boat3","family":3,"max_slope":1,"depth":8,"xsize":5,"zsize":5},
{"name":"sub3","family":3,"max_slope":1,"depth":5,"xsize":3,"zsize":3,"submerged":true}]"#;

// A legged builder, a wider legged unit, a small one, a vehicle, a hovercraft, an amphibious unit, a ship, an aircraft,
// a tower (range 430, 77 high, as the Sentry), a unit of a class the terrain does not name, an armed unit of ours, and
// buildings by their water depths: tsea stands in water at least 30 deep, tland on land only, tdeep in water at least
// 70 deep (deeper than the channel), twide like tsea with a footprint radius of 32.
const DEFS: &str = r#"[{"name":"tbot","speed":40,"builder":true,"build_options":[],"metal":110,"max_hp":600,"move":"bot2"},
{"name":"tbot5","speed":40,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"metal":200,"max_hp":900,"move":"bot3"},
{"name":"tsmall","speed":60,"weapons":1,"ground_weapons":1,"range":150,"ground_range":150,"metal":20,"max_hp":60,"move":"sbot2"},
{"name":"ttank","speed":60,"weapons":1,"ground_weapons":1,"range":250,"ground_range":250,"metal":150,"max_hp":900,"move":"tank2"},
{"name":"thover","speed":70,"builder":true,"metal":130,"max_hp":500,"move":"hover2"},
{"name":"tamph","speed":45,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"metal":200,"max_hp":900,"move":"abot3"},
{"name":"tship","speed":60,"weapons":1,"ground_weapons":1,"range":400,"ground_range":400,"metal":300,"max_hp":1500,"water":true,"move":"boat3"},
{"name":"tsub","speed":50,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"metal":200,"max_hp":800,"water":true,"move":"sub3"},
{"name":"tplane","speed":200,"air":true,"builder":true,"metal":100,"max_hp":200},
{"name":"ttower","weapons":1,"ground_weapons":1,"range":430,"ground_range":430,"dps":160,"metal":85,"max_hp":620,"height":77},
{"name":"tstrange","speed":50,"metal":50,"max_hp":100,"move":"nosuchclass"},
{"name":"tgun","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370},
{"name":"tfac","speed":0,"builder":true,"factory":true,"build_options":["tbot"],"metal":500,"max_hp":2900},
{"name":"tsea","min_water_depth":30,"max_water_depth":10000000,"metal":450,"max_hp":2900},
{"name":"tland","min_water_depth":-10000000,"max_water_depth":0,"metal":300,"max_hp":1000},
{"name":"tdeep","min_water_depth":70,"max_water_depth":10000000,"metal":450,"max_hp":2900},
{"name":"twide","min_water_depth":30,"max_water_depth":10000000,"radius":32,"metal":450,"max_hp":2900}]"#;

fn unit(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
    )
}

fn msg(frame: i64, units: &[String], extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":{}{extra}}}"#,
        frame / 30,
        units.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A terrain message of `nx` x `nz` cells of 16 elmos: per cell (h, lo, hi, slope) from `cell`, and the families a
/// terrain type stops there from `block` (none: no `b`).
fn terrain_line(
    nx: usize,
    nz: usize,
    water_damage: f64,
    cell: impl Fn(usize, usize) -> (f64, f64, f64, f64),
    block: Option<&dyn Fn(usize, usize) -> u8>,
) -> String {
    let field = |k: usize| -> String {
        let rows: Vec<String> = (0..nz)
            .map(|z| {
                let v: Vec<String> = (0..nx)
                    .map(|x| {
                        let c = cell(x, z);
                        match k {
                            0 => format!("{}", c.0.round()),
                            1 => format!("{}", c.1.floor()),
                            2 => format!("{}", c.2.ceil()),
                            _ => format!("{}", (c.3 * 1000.0).ceil()),
                        }
                    })
                    .collect();
                format!("[{}]", v.join(","))
            })
            .collect();
        rows.join(",")
    };
    let b = match block {
        Some(f) => {
            let rows: Vec<String> = (0..nz)
                .map(|z| {
                    let v: Vec<String> = (0..nx).map(|x| f(x, z).to_string()).collect();
                    format!("[{}]", v.join(","))
                })
                .collect();
            format!(r#","b":[{}]"#, rows.join(","))
        }
        None => String::new(),
    };
    format!(
        r#"{{"v":1,"type":"terrain","frame":30,"cell":16,"nx":{nx},"nz":{nz},"water_damage":{water_damage},"classes":{},"h":[{}],"lo":[{}],"hi":[{}],"s":[{}]{b},"ms":12.5}}"#,
        CLASSES.replace('\n', " "),
        field(0),
        field(1),
        field(2),
        field(3)
    )
}

fn terrain_msg(line: &str) -> TerrainMsg {
    match protocol::parse(line).expect("a message") {
        Msg::Terrain(t) => *t,
        other => panic!("a terrain message, not {other:?}"),
    }
}

/// The reach map: 40 x 20 cells of 16 elmos (640 x 320). Land at 10 elmos, slope 0.05. A deep channel (60 under water)
/// over the cells x 16-23, crossed by a ford 12 deep at z 2-4; an island (5 above water) in it at x 19-20, z 14-16; a
/// ridge of slope 0.3 along x 30; a wall of slope 0.9 along z 10 over x 0-15 with a gap of one cell at x 5.
fn reach_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
    if (16..=23).contains(&x) {
        if (19..=20).contains(&x) && (14..=16).contains(&z) {
            return (5.0, 5.0, 5.0, 0.05);
        }
        if (2..=4).contains(&z) {
            return (-12.0, -12.0, -12.0, 0.0);
        }
        return (-60.0, -60.0, -60.0, 0.0);
    }
    if x == 30 {
        return (10.0, 10.0, 10.0, 0.3);
    }
    if z == 10 && x <= 15 && x != 5 {
        return (10.0, 10.0, 10.0, 0.9);
    }
    (10.0, 10.0, 10.0, 0.05)
}

/// Elmos of a cell's centre.
fn c(x: usize, z: usize) -> (f64, f64) {
    (x as f64 * 16.0 + 8.0, z as f64 * 16.0 + 8.0)
}

fn pt(a: (f64, f64)) -> Val {
    binding::point((a.0 as i64, a.1 as i64))
}

/// A runtime whose texts read every new query (so they compile with their declared types), our builder at (88, 88).
fn runtime(params: &str) -> Runtime {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_h(P: point): elmos = ground_height(P)\nquery t_r(T: unit_type, A: point, B: point): bool = reachable(T, A, B)\nquery t_rn(T: unit_type, A: point, B: point): bool = reachable_near(T, A, B, bar.t_near_elmos)\nquery t_a(T: unit_type, P: point): 1 = move_area(T, P)\nquery t_fs(T: unit_type, P: point): 1 = fire_share(T, P)\nquery t_fc(T: unit_type, A: point, B: point): bool = fire_clear(T, A, B)\nquery t_fp(T: unit_type, P: point): point = fire_place(T, P, bar.t_place_elmos)\nquery t_s(U: own_unit): 1 = shots(U)\nquery t_f(U: own_unit): s = fired_s(U)\nquery t_d(U: own_unit): s = dealt_s(U)\nquery t_m: point = map_size()\nquery t_mw: elmos = map_width()\nquery t_mh: elmos = map_height()\nquery t_md(T: unit_type): 1 = move_domain(T)\nquery t_wd(T: unit_type, A: point, B: point): elmos = walk_dist(T, A, B)\nquery t_wt(T: unit_type, A: point, B: point): point = walk_toward(T, A, B, bar.t_wd_elmos)\nquery t_we(T: unit_type, A: point, B: point, L: unit_type): point = walk_enter(T, A, B, L)\nquery t_bp(T: unit_type, P: point): point = build_place(T, P, bar.t_place_elmos)\nquery t_ap(T: unit_type, A: point, B: point): point = area_point(T, A, B, bar.t_place_elmos)\nquery t_ac(T: unit_type, A: point, B: point): bool = arc_clear(T, A, B)\nquery t_as(T: unit_type, B: unit_type, W: point, P: point, A: point): point = arc_site(T, B, W, P, bar.t_place_elmos, A)\nquery t_on(C: unit_class, P: point): 1 = count(own_within(C, P, bar.t_place_elmos))\n";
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
        // the parameters end in their [bar] table
        &format!("{params}t_near_elmos = 80\nt_place_elmos = 300\nt_wd_elmos = 100\n"),
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.map = (640, 320);
    rt.world.start = (88, 88);
    rt.think(&msg(30, &[unit(5, "tbot", 88, 88)], ""));
    rt
}

/// Answers one query of the binding in the runtime's world.
fn q(rt: &Runtime, id: u16, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    ctx.query(id, args).unwrap()
}

fn ty(rt: &Runtime, name: &str) -> Val {
    Val::Ent(binding::TYPE, rt.world.type_of_name(name).unwrap() as i64)
}

fn reach_world(water_damage: f64, block: Option<&dyn Fn(usize, usize) -> u8>) -> World {
    let mut w = World::new(60, 60);
    w.map = (640, 320);
    w.start = (88, 88);
    w.update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    let t = terrain_msg(&terrain_line(40, 20, water_damage, reach_cell, block));
    w.terrain.set(t).expect("a terrain");
    w
}

#[test]
fn the_terrain_message_is_read_and_a_malformed_one_refused() {
    let line = terrain_line(
        3,
        2,
        0.0,
        |x, z| (x as f64 - z as f64, -1.4, 2.2, 0.1234),
        None,
    );
    let t = terrain_msg(&line);
    assert_eq!((t.cell, t.nx, t.nz, t.frame), (16, 3, 2, 30));
    assert_eq!(t.h, vec![0.0, 1.0, 2.0, -1.0, 0.0, 1.0]);
    // lo floored, hi ceiled, the slope in thousandths ceiled: 0.124
    assert_eq!((t.lo[0], t.hi[0]), (-2.0, 3.0));
    assert!((t.slope[0] - 0.124).abs() < 1e-6);
    assert!(t.block.is_empty());
    assert_eq!(t.classes.len(), 8);
    assert_eq!(t.classes["bot2"].family, 1);
    assert_eq!(t.classes["boat3"].depth, 8.0);
    assert_eq!(t.ms, 12.5);
    let mut w = World::new(60, 60);
    assert!(w.terrain.set(t).is_ok() && w.terrain.known());
    // A row of another length: its field is empty, and the host refuses the whole message and keeps what it had.
    let bad = line.replacen("[0,1,2]", "[0,1]", 1);
    let t2 = terrain_msg(&bad);
    assert!(t2.h.is_empty());
    let mut w2 = World::new(60, 60);
    assert!(w2.terrain.set(t2).is_err() && !w2.terrain.known());
    // The ask the host sends.
    let ask: serde_json::Value = serde_json::from_str(&protocol::terrain_ask_line(16)).unwrap();
    assert_eq!(
        (ask["type"].as_str(), ask["cell"].as_i64()),
        (Some("terrain_ask"), Some(16))
    );
    // A definition's movement class and height; where not sent: none and 0.
    let st = msg(30, &[], "");
    let tower = st.defs.iter().find(|d| d.name == "ttower").unwrap();
    assert_eq!((tower.move_class.as_str(), tower.height), ("", 77.0));
    let bot = st.defs.iter().find(|d| d.name == "tbot").unwrap();
    assert_eq!((bot.move_class.as_str(), bot.height), ("bot2", 0.0));
}

#[test]
fn each_movement_class_reaches_what_the_engines_rules_let_it() {
    let w = reach_world(0.0, None);
    let t = &w.terrain;
    let snap = 64.0;
    let west = c(5, 5);
    let east = c(27, 5);
    let beyond_ridge = c(35, 5);
    let island = c(19, 15);
    let west_south = c(5, 15);
    let r =
        |cl: &str, a: (f64, f64), b: (f64, f64)| t.reachable(cl, a, b, Snap::within(snap)).unwrap();
    // The ford is 12 deep: legged and tracked classes of depth 20 wade it, the small bot (depth 5) does not.
    assert!(r("bot2", west, east));
    assert!(r("tank2", west, east));
    assert!(!r("sbot2", west, east));
    // The ridge (slope 0.3) stops the vehicle (0.109), not the legged ones (0.4122).
    assert!(!r("tank2", east, beyond_ridge));
    assert!(r("bot2", east, beyond_ridge));
    // The island across 60 deep water: no wading class reaches it; the hovercraft and the amphibious unit do.
    assert!(!r("bot2", west, island));
    assert!(!r("tank2", west, island));
    assert!(r("hover2", west, island));
    assert!(r("abot3", west, island));
    // The wall's gap is one cell (16 elmos): a footprint of 3 squares (24 elmos, half of it under half a cell) passes,
    // one of 5 squares (40) does not; the wider unit has no other way south.
    assert!(r("bot2", west, west_south));
    assert!(!r("bot3", west, west_south));
    // The ship (at least 8 deep, a footprint of 5 squares) sails the channel and the ford, never onto land.
    assert!(r("boat3", c(18, 8), c(21, 18)));
    assert!(r("boat3", c(18, 8), c(19, 3)));
    assert!(!r("boat3", c(18, 8), west));
    // A builder at the shore: the island's cell (19, 15) has its centre 64 from the nearest west shore cell's (15, 15)
    // (and 80 from the east shore's): within 70 of it the shore is reached, within 60 not.
    assert_eq!(
        t.reachable_near("bot2", west, island, 70.0, Snap::within(snap)),
        Some(true)
    );
    assert_eq!(
        t.reachable_near("bot2", west, island, 60.0, Snap::within(snap)),
        Some(false)
    );
    // The areas by size: the land on both sides of the ford is the largest for the legged builder; the island small.
    assert_eq!(t.area_rank("bot2", west, snap), Some(1));
    assert!(t.area_rank("bot2", island, snap).unwrap() > 1);
    // Deep in the channel at (312, 136): 64 from the west shore and from the ford, 80 from the east shore, 96 from the
    // island: no area within 32, the largest within 64.
    assert_eq!(t.area_rank("bot2", c(19, 8), 32.0), Some(0));
    assert_eq!(t.area_rank("bot2", c(19, 8), 64.0), Some(1));
    // A class the terrain does not name: no answer (the reads take it as without terrain).
    assert_eq!(
        t.reachable("nosuchclass", west, east, Snap::within(snap)),
        None
    );
}

#[test]
fn water_that_hurts_keeps_ground_units_out_and_hovercraft_too_when_it_hurts_more() {
    // The engine: from a water damage of 1,000 ground units keep out of any water, from 10,000 hovercraft too.
    let w = reach_world(1000.0, None);
    assert_eq!(
        w.terrain
            .reachable("bot2", c(5, 5), c(27, 5), Snap::within(64.0)),
        Some(false)
    );
    assert_eq!(
        w.terrain
            .reachable("hover2", c(5, 5), c(27, 5), Snap::within(64.0)),
        Some(true)
    );
    let w = reach_world(10000.0, None);
    assert_eq!(
        w.terrain
            .reachable("hover2", c(5, 5), c(27, 5), Snap::within(64.0)),
        Some(false)
    );
    assert_eq!(
        w.terrain
            .reachable("hover2", c(5, 5), c(5, 15), Snap::within(64.0)),
        Some(true)
    );
}

#[test]
fn a_terrain_type_that_stops_a_family_stops_it_there() {
    // The ford's cells of a type that stops legged units (bit 2): the bot no longer crosses, the vehicle (bit 1) does.
    let ford = |x: usize, z: usize| -> u8 {
        if (16..=23).contains(&x) && (2..=4).contains(&z) {
            2
        } else {
            0
        }
    };
    let w = reach_world(0.0, Some(&ford));
    assert_eq!(
        w.terrain
            .reachable("bot2", c(5, 5), c(27, 5), Snap::within(64.0)),
        Some(false)
    );
    assert_eq!(
        w.terrain
            .reachable("tank2", c(5, 5), c(27, 5), Snap::within(64.0)),
        Some(true)
    );
}

/// The crater map: 80 x 80 cells of 16 elmos (1280 x 1280), a plain 100 high and a crater centred (648, 648): its
/// floor at 20 within 144 of the centre, its inner wall rising to a rim at 120 at 208, falling back to the plain at 248.
fn hollow_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
    let (cx, cz) = c(x, z);
    let r = ((cx - 648.0).powi(2) + (cz - 648.0).powi(2)).sqrt();
    let (h, g): (f64, f64) = if r < 144.0 {
        (20.0, 0.0)
    } else if r < 208.0 {
        (20.0 + (r - 144.0) / 64.0 * 100.0, 100.0 / 64.0)
    } else if r < 248.0 {
        (120.0 - (r - 208.0) / 40.0 * 20.0, 0.5)
    } else {
        (100.0, 0.0)
    };
    // the engine's slope measure: 1 - the normal's y
    let slope = 1.0 - 1.0 / (1.0 + g * g).sqrt();
    (h, h, h, slope)
}

#[test]
fn a_tower_in_a_hollow_reaches_less_ground_than_one_on_its_rim() {
    use crate::terrain::{Aim, PlaceRule};
    let mut w = World::new(60, 60);
    w.map = (1280, 1280);
    w.terrain
        .set(terrain_msg(&terrain_line(80, 80, 0.0, hollow_cell, None)))
        .expect("a terrain");
    let t = &w.terrain;
    // The tower: range 430, its weapon at 0.8 of its 77 (61.6) above the ground, aiming 16 above the target's ground.
    let aim = Aim {
        range: 430.0,
        muzzle: 61.6,
        aim: 16.0,
    };
    let centre = (648.0, 648.0);
    let rim = (856.0, 648.0);
    assert_eq!(t.height(centre.0, centre.1), Some(20.0));
    assert_eq!(t.height(rim.0, rim.1), Some(120.0));
    assert_eq!(t.height(-1.0, 5.0), None);
    // On the floor the weapon stands at 20 + 61.6 = 81.6. Its quarter ring (107 away) lies on the floor: clear. Its
    // half ring (215) lies on the outer slope at 116.5 (aim 132.5); the line passes the rim at 0.97 of its way at 130.9,
    // over the rim's 120: clear. The three-quarter ring (322, the plain, aim 116) passes the rim at 0.65 of its way at
    // 103.8 and the whole ring at 0.48 at 98.2: under the rim, blocked. Half the points: 0.5.
    let floor = t.fire_share(centre, aim).unwrap();
    assert!((floor - 0.5).abs() < 0.07, "{floor}");
    // On the rim (120 + 61.6 = 181.6) every line clears the ground: into the crater the ground falls away, outward it
    // is lower, and across it the far rim (at 0.97 of the way to the far ring's 113 + 16) passes under 130.7.
    let top = t.fire_share(rim, aim).unwrap();
    assert!(top >= 0.95, "{top}");
    assert_eq!(
        t.line_clear(centre, 61.6, (648.0 + 430.0, 648.0), 16.0),
        Some(false)
    );
    assert_eq!(
        t.line_clear(rim, 61.6, (856.0 + 230.0, 648.0), 16.0),
        Some(true)
    );
    // The place within 300 of the centre with the best share (the walls, slope 0.46, left out): no nearer than the rim.
    let rule = PlaceRule {
        step: 32.0,
        max_slope: 0.3,
        tol: 0.05,
        water: false,
    };
    let p = t.fire_place(centre, 300.0, aim, rule).expect("a place");
    let d = ((p.0 as f64 - 648.0).powi(2) + (p.1 as f64 - 648.0).powi(2)).sqrt();
    let best = t.fire_share((p.0 as f64, p.1 as f64), aim).unwrap();
    assert!(d >= 200.0 && best >= 0.95, "{p:?} {d} {best}");
    // A ship's places are on water: none here.
    assert_eq!(
        t.fire_place(
            centre,
            300.0,
            aim,
            PlaceRule {
                water: true,
                ..rule
            }
        ),
        None
    );
}

#[test]
fn without_the_terrain_every_place_is_reachable_and_every_line_clear() {
    // Without a terrain message (host.terrain_cell 0 asks for none) every read answers as without terrain.
    let rt = runtime("[bar]\nthink_s = 1\n");
    assert!(!rt.world.terrain.known());
    assert_eq!(rt.world.terrain.height(10.0, 10.0), None);
    assert_eq!(
        rt.world
            .terrain
            .reachable("bot2", c(5, 5), c(19, 15), Snap::within(64.0)),
        None
    );
    let p = |x, z| binding::point((x, z));
    assert_eq!(q(&rt, binding::Q_GROUND_HEIGHT, &[p(10, 10)]), Val::None);
    for t in ["tbot", "tship", "ttower"] {
        assert_eq!(
            q(
                &rt,
                binding::Q_REACHABLE,
                &[ty(&rt, t), p(88, 88), p(312, 248)]
            ),
            Val::Bool(true)
        );
        assert_eq!(
            q(&rt, binding::Q_MOVE_AREA, &[ty(&rt, t), p(88, 88)]),
            Val::Num(1000)
        );
    }
    let tower = ty(&rt, "ttower");
    assert_eq!(
        q(&rt, binding::Q_FIRE_SHARE, &[tower.clone(), p(88, 88)]),
        Val::Num(1000)
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_FIRE_CLEAR,
            &[tower.clone(), p(88, 88), p(300, 88)]
        ),
        Val::Bool(true)
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_FIRE_PLACE,
            &[tower, p(88, 88), Val::Num(300_000)]
        ),
        p(88, 88)
    );
    // A type without a ground weapon fires at nothing.
    assert_eq!(
        q(&rt, binding::Q_FIRE_SHARE, &[ty(&rt, "tbot"), p(88, 88)]),
        Val::Num(0)
    );
}

#[test]
fn the_reads_answer_by_type_flying_and_fixed_ones_too() {
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let (west, island) = (pt(c(5, 5)), pt(c(19, 15)));
    let reach = |rt: &Runtime, t: &str| {
        q(
            rt,
            binding::Q_REACHABLE,
            &[ty(rt, t), west.clone(), island.clone()],
        )
    };
    assert_eq!(reach(&rt, "tbot"), Val::Bool(false));
    assert_eq!(reach(&rt, "thover"), Val::Bool(true));
    assert_eq!(reach(&rt, "tsmall"), Val::Bool(false));
    // An aircraft reaches every place; a tower none; a class the terrain does not name: as without terrain.
    assert_eq!(reach(&rt, "tplane"), Val::Bool(true));
    assert_eq!(reach(&rt, "ttower"), Val::Bool(false));
    assert_eq!(reach(&rt, "tstrange"), Val::Bool(true));
    assert_eq!(
        q(
            &rt,
            binding::Q_MOVE_AREA,
            &[ty(&rt, "ttower"), west.clone()]
        ),
        Val::Num(0)
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_MOVE_AREA,
            &[ty(&rt, "tplane"), island.clone()]
        ),
        Val::Num(1000)
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_REACHABLE_NEAR,
            &[
                ty(&rt, "tbot"),
                west.clone(),
                island.clone(),
                Val::Num(70_000)
            ]
        ),
        Val::Bool(true)
    );
    // The ground's height, in thousandths; a point that is none gives none.
    assert_eq!(
        q(&rt, binding::Q_GROUND_HEIGHT, &[pt(c(19, 8))]),
        Val::Num(-60_000)
    );
    assert_eq!(q(&rt, binding::Q_GROUND_HEIGHT, &[Val::None]), Val::None);
    assert_eq!(
        q(
            &rt,
            binding::Q_REACHABLE,
            &[ty(&rt, "tbot"), Val::None, west.clone()]
        ),
        Val::None
    );
    // bar.reach_snap_elmos: deep in the channel, no area within 32; within the default 64 the largest.
    assert_eq!(
        q(&rt, binding::Q_MOVE_AREA, &[ty(&rt, "tbot"), pt(c(19, 8))]),
        Val::Num(1000)
    );
    rt.world
        .type_params
        .insert("bar.reach_snap_elmos".into(), 32.0);
    assert_eq!(
        q(&rt, binding::Q_MOVE_AREA, &[ty(&rt, "tbot"), pt(c(19, 8))]),
        Val::Num(0)
    );
}

#[test]
fn our_units_fire_is_kept_from_the_full_states() {
    let mut w = World::new(60, 60);
    let ours = vec![unit(5, "tgun", 400, 400), unit(6, "ttower", 500, 400)];
    w.update(&msg(30, &ours, ""), &[]);
    assert!(w.fire_log.is_empty());
    // The gun fired 3 times, the last at frame 85, and dealt damage (it gained experience); the tower fired once and
    // hit nothing.
    let fire =
        r#","fire":[{"unit":5,"shots":3,"last":85,"xp":0.0012},{"unit":6,"shots":1,"last":70}]"#;
    w.update(&msg(90, &ours, fire), &[]);
    w.update(&msg(120, &ours, ""), &[]);
    let m5 = w.fire_log[&5].clone();
    assert_eq!((m5.shots, m5.last_shot, m5.last_dealt), (3, 85, 90));
    let m6 = w.fire_log[&6].clone();
    assert_eq!((m6.shots, m6.last_shot, m6.last_dealt), (1, 70, 0));
    // More: the counts add up.
    let fire = r#","fire":[{"unit":5,"shots":2,"last":140,"xp":0.0005}]"#;
    w.update(&msg(150, &ours, fire), &[]);
    assert_eq!(w.fire_log[&5].shots, 5);
    assert_eq!(w.fire_log[&5].last_shot, 140);
    assert!((w.fire_log[&5].xp - 0.0017).abs() < 1e-9);
    // A unit no longer ours is forgotten; a state without `fire` changes nothing.
    w.update(&msg(180, &[unit(6, "ttower", 500, 400)], ""), &[]);
    assert!(!w.fire_log.contains_key(&5) && w.fire_log.contains_key(&6));
}

/// A probe on a recorded game, not run by default (`cargo test --release --bin bar terrain_probe -- --ignored
/// --nocapture`): `TACL_PROBE_RECORD`, a host's `--record` file (plain JSON lines) with a terrain message, is read to its
/// terrain; it prints, per movement class of our unit types, the metal spots no unit of the class reaches from our start
/// (with `bar.reach_snap_elmos` 64, and within 128 of the spot as a builder would), at the places of
/// `TACL_PROBE_POINTS` ("x,z;x,z;...") the ground's height and the fire share and the best place within 300 of
/// `TACL_PROBE_TOWER` (default armllt), and what the reads cost.
#[test]
#[ignore = "needs a recorded game, its file named by TACL_PROBE_RECORD"]
fn terrain_probe_on_a_record() {
    use crate::terrain::{Aim, PlaceRule};
    use std::time::Instant;
    let Ok(path) = std::env::var("TACL_PROBE_RECORD") else {
        println!("TACL_PROBE_RECORD is not set");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the record");
    let mut w = World::new(60, 60);
    let (mut parse_ms, mut set_ms, mut states) = (0.0, 0.0, 0);
    for line in text.lines() {
        if line.contains("\"type\":\"terrain\"") {
            let t0 = Instant::now();
            let m = protocol::parse(line).expect("a message");
            parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if let Msg::Terrain(t) = m {
                println!(
                    "terrain: {} x {} cells of {} elmos, {} classes, {} bytes, the bridge {:.0} ms, b {}",
                    t.nx,
                    t.nz,
                    t.cell,
                    t.classes.len(),
                    line.len(),
                    t.ms,
                    !t.block.is_empty()
                );
                let t1 = Instant::now();
                w.terrain.set(*t).expect("a terrain");
                set_ms = t1.elapsed().as_secs_f64() * 1000.0;
            }
            continue;
        }
        match protocol::parse(line) {
            Ok(Msg::Hello(h)) => w.hello(&h),
            Ok(Msg::State(st)) => {
                w.update(&st, &[]);
                states += 1;
            }
            _ => {}
        }
        if w.terrain.known() && states > 0 {
            break;
        }
    }
    assert!(w.terrain.known(), "no terrain in the record");
    println!(
        "host: parse {parse_ms:.1} ms, take {set_ms:.1} ms; our start {:?}, {} spots",
        w.start,
        w.spots.len()
    );
    let start = (w.start.0 as f64, w.start.1 as f64);
    // the types the first state described (ours and what we can build), by movement class
    let mut by_class: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for t in &w.types {
        if !t.def.move_class.is_empty() {
            by_class
                .entry(t.def.move_class.clone())
                .or_default()
                .push(t.def.name.clone());
        }
    }
    for (class, names) in &by_class {
        let t0 = Instant::now();
        let Some(ar) = w.terrain.areas(class) else {
            continue;
        };
        let areas_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut un = Vec::new();
        let mut un_near = Vec::new();
        for s in &w.spots {
            let p = (s.x as f64, s.z as f64);
            if !w
                .terrain
                .reachable(class, start, p, Snap::within(64.0))
                .unwrap()
            {
                un.push((s.x, s.z));
            }
            if !w
                .terrain
                .reachable_near(class, start, p, 128.0, Snap::within(64.0))
                .unwrap()
            {
                un_near.push((s.x, s.z));
            }
        }
        let n_areas = ar.rank.len().saturating_sub(1);
        let mut sample: Vec<&String> = names.iter().take(4).collect();
        sample.sort();
        println!(
            "{class} ({sample:?}{}): {n_areas} areas (made in {areas_ms:.1} ms); start in area rank {}; unreachable {}: {:?}; not within 128: {}: {:?}",
            if names.len() > 4 { ", ..." } else { "" },
            w.terrain.area_rank(class, start, 64.0).unwrap(),
            un.len(),
            un,
            un_near.len(),
            un_near
        );
    }
    // the reads' cost
    let classes: Vec<&String> = by_class.keys().collect();
    if let Some(class) = classes.first() {
        let n = 20_000;
        let t0 = Instant::now();
        let mut k = 0;
        for i in 0..n {
            let s = &w.spots[i % w.spots.len()];
            k += w
                .terrain
                .reachable(class, start, (s.x as f64, s.z as f64), Snap::within(64.0))
                .unwrap() as usize;
        }
        let us = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        let t0 = Instant::now();
        for i in 0..n {
            let s = &w.spots[i % w.spots.len()];
            k += w
                .terrain
                .reachable_near(
                    class,
                    start,
                    (s.x as f64, s.z as f64),
                    128.0,
                    Snap::within(64.0),
                )
                .unwrap() as usize;
        }
        let us_near = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("cost: reachable {us:.2} us, reachable_near (128) {us_near:.2} us a read ({k})");
    }
    let tower = std::env::var("TACL_PROBE_TOWER").unwrap_or_else(|_| "armllt".into());
    if let Some(ti) = w.type_of_name(&tower) {
        let d = w.types[ti].def.clone();
        let aim = Aim {
            range: d.ground_range,
            muzzle: d.height * 0.8,
            aim: 16.0,
        };
        let rule = PlaceRule {
            step: 32.0,
            max_slope: 0.3,
            tol: 0.05,
            water: d.water,
        };
        println!(
            "{tower}: ground range {}, height {} (weapon at {:.1})",
            d.ground_range, d.height, aim.muzzle
        );
        let pts = std::env::var("TACL_PROBE_POINTS").unwrap_or_default();
        for p in pts.split(';').filter(|s| !s.trim().is_empty()) {
            let v: Vec<f64> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() != 2 {
                continue;
            }
            let at = (v[0], v[1]);
            let t0 = Instant::now();
            let share = w.terrain.fire_share(at, aim).unwrap_or(f64::NAN);
            let share_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t0 = Instant::now();
            let best = w.terrain.fire_place(at, 300.0, aim, rule);
            let place_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let best_share = best
                .and_then(|b| w.terrain.fire_share((b.0 as f64, b.1 as f64), aim))
                .unwrap_or(f64::NAN);
            println!(
                "  at ({}, {}): ground {:.1}, fire share {share:.3} ({share_ms:.2} ms); best within 300: {best:?} at ground {:.1}, share {best_share:.3} ({place_ms:.1} ms)",
                at.0,
                at.1,
                w.terrain.height(at.0, at.1).unwrap_or(f64::NAN),
                best.and_then(|b| w.terrain.height(b.0 as f64, b.1 as f64)).unwrap_or(f64::NAN)
            );
        }
    }
}

#[test]
fn texts_read_our_units_fire_and_the_host_asks_for_the_terrain() {
    // The ask: 16 elmos unless the parameters say otherwise (0: never).
    let rt0 = runtime("[host]\nterrain_cell = 0\n[bar]\nthink_s = 1\n");
    assert_eq!(rt0.terrain_cell, 0);
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    assert_eq!(rt.terrain_cell, 16);
    let ours = vec![unit(5, "tbot", 88, 88), unit(7, "tgun", 400, 400)];
    rt.think(&msg(60, &ours, ""));
    let fire = r#","fire":[{"unit":7,"shots":4,"last":80,"xp":0.003}]"#;
    rt.think(&msg(90, &ours, fire));
    rt.think(&msg(150, &ours, ""));
    let gun = Val::Ent(binding::OWN, 7);
    assert_eq!(q(&rt, binding::Q_SHOTS, &[gun.clone()]), Val::Num(4000));
    // fired (150 - 80) / 30 = 2.333 s ago; dealt at the state of frame 90: 2 s ago
    assert_eq!(q(&rt, binding::Q_FIRED_S, &[gun.clone()]), Val::Num(2333));
    assert_eq!(q(&rt, binding::Q_DEALT_S, &[gun]), Val::Num(2000));
    // The builder never fired: none, and 1,000,000 s.
    let bot = Val::Ent(binding::OWN, 5);
    assert_eq!(q(&rt, binding::Q_SHOTS, &[bot.clone()]), Val::Num(0));
    assert_eq!(
        q(&rt, binding::Q_FIRED_S, &[bot.clone()]),
        Val::Num(1_000_000_000)
    );
    assert_eq!(q(&rt, binding::Q_DEALT_S, &[bot]), Val::Num(1_000_000_000));
}

#[test]
fn xp_of_sums_the_units_experience_from_the_fire_records() {
    // xp_of(U): the xp of the bridge's fire records for U, summed (World::fire_log), as a plain number in the
    // thousandths (num, like shots' count): 0.0012 and 0.0005 sum to 0.0017, which reads 0.002.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    let ours = vec![unit(5, "tbot", 88, 88), unit(7, "tgun", 400, 400)];
    rt.think(&msg(60, &ours, ""));
    let fire = r#","fire":[{"unit":7,"shots":3,"last":85,"xp":0.0012}]"#;
    rt.think(&msg(90, &ours, fire));
    let fire = r#","fire":[{"unit":7,"shots":2,"last":110,"xp":0.0005}]"#;
    rt.think(&msg(120, &ours, fire));
    assert!((rt.world.fire_log[&7].xp - 0.0017).abs() < 1e-9);
    let gun = Val::Ent(binding::OWN, 7);
    assert_eq!(q(&rt, binding::Q_XP_OF, &[gun]), Val::Num(2));
    // The builder has no fire record: 0.
    let bot = Val::Ent(binding::OWN, 5);
    assert_eq!(q(&rt, binding::Q_XP_OF, &[bot]), Val::Num(0));
}

#[test]
fn map_size_is_the_hellos_size_as_a_point_and_none_before_a_hello() {
    // map_size(): x = width, z = height, in elmos, from the hello's map_size; before a hello the map is (0, 0) and the
    // read is none.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world.map = (0, 0);
    assert_eq!(q(&rt, binding::Q_MAP_SIZE, &[]), Val::None);
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.13.0","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":500},{"x":5500,"z":3500}],"start":{"x":500,"z":500}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    assert_eq!(
        q(&rt, binding::Q_MAP_SIZE, &[]),
        binding::point((6144, 4096))
    );
}

#[test]
fn map_width_and_height_are_the_hellos_size_as_numbers_and_none_before_a_hello() {
    // map_width() and map_height(): the same w.map as map_size(), each as a number in elmos (a texts cannot take a
    // point apart); before a hello the map is (0, 0) and both reads are none.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world.map = (0, 0);
    assert_eq!(q(&rt, binding::Q_MAP_WIDTH, &[]), Val::None);
    assert_eq!(q(&rt, binding::Q_MAP_HEIGHT, &[]), Val::None);
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.13.0","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":500},{"x":5500,"z":3500}],"start":{"x":500,"z":500}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    assert_eq!(q(&rt, binding::Q_MAP_WIDTH, &[]), Val::Num(6144 * 1000));
    assert_eq!(q(&rt, binding::Q_MAP_HEIGHT, &[]), Val::Num(4096 * 1000));
}

#[test]
fn move_domain_tells_each_movement_domain_and_falls_back_without_terrain() {
    // move_domain(T): 0 no movement, 1 land, 2 moves over the sea floor, 3 moves over land and water, 4 floats on the
    // surface, 5 moves under water, 6 flies. With terrain: from the movement class (family, depth, whether it moves
    // under water). Without: from the definition's flags as far as known, else 1. A submarine reads 5 with
    // `bar.nu_sub_dom` above 0.
    let mut rt = runtime("[bar]\nthink_s = 1\nnu_sub_dom = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let dom = |rt: &Runtime, t: &str| q(rt, binding::Q_MOVE_DOMAIN, &[ty(rt, t)]);
    assert_eq!(dom(&rt, "tbot"), Val::Num(1000)); // legged, depth 20
    assert_eq!(dom(&rt, "ttank"), Val::Num(1000)); // tracked, depth 20
    assert_eq!(dom(&rt, "tsmall"), Val::Num(1000)); // legged, depth 5
    assert_eq!(dom(&rt, "tamph"), Val::Num(2000)); // legged, depth 5000 over bar.amph_depth_elmos (200)
    assert_eq!(dom(&rt, "thover"), Val::Num(3000)); // hovering
    assert_eq!(dom(&rt, "tship"), Val::Num(4000)); // floating, not under water
    assert_eq!(dom(&rt, "tsub"), Val::Num(5000)); // floating, moves under water
    assert_eq!(dom(&rt, "tplane"), Val::Num(6000)); // flies
    assert_eq!(dom(&rt, "ttower"), Val::Num(0)); // does not move
                                                 // A class the terrain does not name: as without terrain (here: moves, not marked for water, so 1).
    assert_eq!(dom(&rt, "tstrange"), Val::Num(1000));
    // bar.amph_depth_elmos: at 10000 the amphibious class is land.
    rt.world
        .type_params
        .insert("bar.amph_depth_elmos".into(), 10000.0);
    assert_eq!(dom(&rt, "tamph"), Val::Num(1000));
    // Without terrain: flying and fixed as above, a water type floats, all else land.
    let rt2 = runtime("[bar]\nthink_s = 1\n");
    assert!(!rt2.world.terrain.known());
    let dom2 = |rt: &Runtime, t: &str| q(rt, binding::Q_MOVE_DOMAIN, &[ty(rt, t)]);
    assert_eq!(dom2(&rt2, "tbot"), Val::Num(1000));
    assert_eq!(dom2(&rt2, "ttank"), Val::Num(1000));
    assert_eq!(dom2(&rt2, "tamph"), Val::Num(1000));
    assert_eq!(dom2(&rt2, "thover"), Val::Num(1000));
    assert_eq!(dom2(&rt2, "tship"), Val::Num(4000));
    assert_eq!(dom2(&rt2, "tsub"), Val::Num(4000));
    assert_eq!(dom2(&rt2, "tplane"), Val::Num(6000));
    assert_eq!(dom2(&rt2, "ttower"), Val::Num(0));
}

#[test]
fn move_domain_reads_submarines_behind_nu_sub_dom() {
    // move_domain with bar.nu_sub_dom: a floating class named as a built-in submarine class (uboat4, no `submerged`
    // key) reads 5 only above 0; the same class under a name not in the table reads 4; a class the bridge
    // marks `submerged` reads 5 above 0 and 4 at 0; the surface boat3 reads 4 in every case.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    let base = terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None));
    let class_of = |name: &str, submerged: Option<bool>| {
        let mut t = base.clone();
        t.classes.remove("sub3");
        t.classes.insert(
            name.to_string(),
            protocol::MoveClassMsg {
                family: 3,
                max_slope: 1.0,
                depth: 5.0,
                xsize: 3,
                zsize: 3,
                submerged,
            },
        );
        t
    };
    let tsub = rt.world.type_of_name("tsub").unwrap();
    let set_param = |rt: &mut Runtime, v: Option<f64>| match v {
        Some(v) => {
            rt.world.type_params.insert("bar.nu_sub_dom".into(), v);
        }
        None => {
            rt.world.type_params.remove("bar.nu_sub_dom");
        }
    };
    // uboat4, no submerged key.
    rt.world.types[tsub].def.move_class = "uboat4".into();
    rt.world.terrain.set(class_of("uboat4", None)).unwrap();
    set_param(&mut rt, None);
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(4000),
        "absent: the plain rule"
    );
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tship")]),
        Val::Num(4000)
    );
    set_param(&mut rt, Some(0.0));
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(4000),
        "0: the plain rule"
    );
    set_param(&mut rt, Some(1.0));
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(5000),
        "1: a submarine"
    );
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tship")]),
        Val::Num(4000),
        "boat3 always floats"
    );
    // The same class named boatx (not in the built-in table): still floats at 1.
    rt.world.types[tsub].def.move_class = "boatx".into();
    rt.world.terrain.set(class_of("boatx", None)).unwrap();
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(4000),
        "boatx at 1"
    );
    // boatx with the bridge's submerged true: 5 at 1, 4 at 0.
    rt.world.terrain.set(class_of("boatx", Some(true))).unwrap();
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(5000),
        "submerged at 1"
    );
    set_param(&mut rt, Some(0.0));
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tsub")]),
        Val::Num(4000),
        "submerged at 0"
    );
    assert_eq!(
        q(&rt, binding::Q_MOVE_DOMAIN, &[ty(&rt, "tship")]),
        Val::Num(4000)
    );
}

#[test]
fn shore_dist_from_the_nearest_dry_cell() {
    // shore_dist(P): the length of the shortest way from P's cell to the nearest dry cell (centre at or above the
    // surface), over the cells (8-connected, a diagonal sqrt(2) cells): 0 on dry ground; none without terrain, off the
    // map, or with no dry cell.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    let heights = [
        5.0, 5.0, -10.0, -10.0, -10.0, -10.0, -10.0, -10.0, -10.0, 5.0,
    ];
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(
            10,
            1,
            0.0,
            |x, _| {
                let h = heights[x];
                (h, h, h, 0.0)
            },
            None,
        )))
        .unwrap();
    let at = |rt: &Runtime, x: usize| q(rt, binding::Q_SHORE_DIST, &[pt(c(x, 0))]);
    assert_eq!(at(&rt, 0), Val::Num(0), "dry");
    assert_eq!(at(&rt, 2), Val::Num(16_000), "one cell from dry cell 1");
    assert_eq!(
        at(&rt, 5),
        Val::Num(64_000),
        "four cells from either dry end"
    );
    assert_eq!(at(&rt, 9), Val::Num(0), "dry");
    // A point that is none gives none; off the map gives none.
    assert_eq!(q(&rt, binding::Q_SHORE_DIST, &[Val::None]), Val::None);
    assert_eq!(
        rt.world.terrain.shore_dist((-1.0, 8.0)),
        None,
        "off the map"
    );
    // Diagonal: only the corner (0,0) dry on a 3 x 3 map; cell (2,2) is two diagonal steps away.
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(
            3,
            3,
            0.0,
            |x, z| {
                if x == 0 && z == 0 {
                    (5.0, 5.0, 5.0, 0.0)
                } else {
                    (-10.0, -10.0, -10.0, 0.0)
                }
            },
            None,
        )))
        .unwrap();
    let d = rt.world.terrain.shore_dist(c(2, 2)).expect("a distance");
    assert!(
        (d - 2.0 * 16.0 * std::f64::consts::SQRT_2).abs() < 1.0,
        "{d}"
    );
    // No dry cell at all: none everywhere. And no terrain: none.
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(
            3,
            3,
            0.0,
            |_, _| (-10.0, -10.0, -10.0, 0.0),
            None,
        )))
        .unwrap();
    assert_eq!(rt.world.terrain.shore_dist(c(1, 1)), None);
    assert_eq!(
        World::new(60, 60).terrain.shore_dist((8.0, 8.0)),
        None,
        "no terrain"
    );
    // The first read's cost on a real size (448 x 384 cells of 16, as the walk field timings): one Dijkstra.
    let big = terrain_msg(&terrain_line(
        448,
        384,
        0.0,
        |x, _| {
            if x < 224 {
                (5.0, 5.0, 5.0, 0.0)
            } else {
                (-10.0, -10.0, -10.0, 0.0)
            }
        },
        None,
    ));
    let mut terr = crate::terrain::Terrain::default();
    terr.set(big).unwrap();
    let t0 = std::time::Instant::now();
    let d = terr.shore_dist((400.0 * 16.0, 8.0)).expect("a distance");
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("shore_dist first read on 448 x 384: {ms:.2} ms (distance {d})");
    assert!(d > 0.0);
}

#[test]
fn area_cells_of_a_sea() {
    // area_cells(T, P, step): the lattice places of that step (at least 128) the type can reach from P, each moved to
    // the nearest cell centre of P's movement area within half the step. On a 40 x 20 cell map (640 x 320 elmos) with a
    // sea at each side (cells x 0-12 and 27-39, 60 under water) and land between: a ship from the left sea lists only
    // that sea's cells, a legged unit from the land only land cells, a flying type every lattice point, a static type
    // none; step 100 is taken as 128.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(
            40,
            20,
            0.0,
            |x, _| {
                if x <= 12 || x >= 27 {
                    (-60.0, -60.0, -60.0, 0.0)
                } else {
                    (10.0, 10.0, 10.0, 0.0)
                }
            },
            None,
        )))
        .unwrap();
    let cells = |rt: &Runtime, t: &str, p: (f64, f64), step: i64| -> Option<Vec<(i64, i64)>> {
        match q(
            rt,
            binding::Q_AREA_CELLS,
            &[ty(rt, t), pt(p), Val::Num(step * 1000)],
        ) {
            Val::Set(s) => Some(s.iter().filter_map(|v| binding::xz(v)).collect()),
            Val::None => None,
            other => panic!("a set or none, not {other:?}"),
        }
    };
    // The ship from the left sea: only wet cells of that sea (centres at x <= 200), none of the right sea's.
    let ship = cells(&rt, "tship", c(4, 4), 128).expect("a set");
    assert!(!ship.is_empty());
    assert!(
        ship.iter().all(|p| p.0 <= 12 * 16 + 8),
        "only the left sea: {ship:?}"
    );
    assert!(
        !ship.iter().any(|p| p.0 >= 27 * 16),
        "the second sea is absent"
    );
    // The legged unit from the land: only land cells (centres in the strip x 208..432).
    let land = cells(&rt, "tbot", c(20, 10), 128).expect("a set");
    assert!(!land.is_empty());
    assert!(
        land.iter().all(|p| p.0 >= 13 * 16 && p.0 < 27 * 16),
        "only the land: {land:?}"
    );
    // A flying type: every lattice point on the map (5 x 2 at step 128 over 640 x 320).
    let fly = cells(&rt, "tplane", c(4, 4), 128).expect("a set");
    let mut want: Vec<(i64, i64)> = Vec::new();
    for k in 0..2 {
        for i in 0..5 {
            want.push((i as i64 * 128 + 64, k as i64 * 128 + 64));
        }
    }
    let mut got = fly.clone();
    got.sort();
    want.sort();
    assert_eq!(got, want, "every lattice point");
    // A static type: none of them.
    assert_eq!(cells(&rt, "ttower", c(20, 10), 128), Some(Vec::new()));
    // No area at the point (a ship on land, farther than the snap from any sea cell): none of them.
    assert_eq!(cells(&rt, "tship", c(20, 10), 128), Some(Vec::new()));
    // Step 100 is taken as 128: the same set.
    assert_eq!(
        cells(&rt, "tship", c(4, 4), 100),
        cells(&rt, "tship", c(4, 4), 128)
    );
    // A point that is none gives none.
    assert_eq!(
        q(
            &rt,
            binding::Q_AREA_CELLS,
            &[ty(&rt, "tship"), Val::None, Val::Num(128_000)]
        ),
        Val::None
    );
}

#[test]
fn walks_along_straight_corridors_and_round_wide_gaps() {
    // On the reach map (40 x 20 cells of 16 elmos): the ford row z 2-4 is a straight corridor a legged unit wades; the
    // wall along z 10 with a one-cell gap at x 5 lets a 3-square unit straight through and stops a 5-square unit
    // outright (its east end is in the deep channel, so there is no way round there).
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let wd = |rt: &Runtime, t: &str, a: (f64, f64), b: (f64, f64)| {
        q(rt, binding::Q_WALK_DIST, &[ty(rt, t), pt(a), pt(b)])
    };
    // Straight corridor: (5,3) to (27,3) along the ford, 22 cells east, 352 elmos straight and walk alike.
    let a = c(5, 3);
    let b = c(27, 3);
    assert_eq!(wd(&rt, "tbot", a, b), Val::Num(352_000));
    assert_eq!(wd(&rt, "ttank", a, b), Val::Num(352_000));
    // The toward point 100 along lies on the corridor row (z 56) between the ends, east of the start.
    let wt = |rt: &Runtime, t: &str, a: (f64, f64), b: (f64, f64), d: i64| {
        q(
            rt,
            binding::Q_WALK_TOWARD,
            &[ty(rt, t), pt(a), pt(b), Val::Num(d)],
        )
    };
    let p = wt(&rt, "tbot", a, b, 100_000);
    // 100 east of the start's centre (88, 56): (188, 56).
    assert_eq!(p, pt((188.0, 56.0)));
    // Beyond the way's length: the second point itself.
    assert_eq!(wt(&rt, "tbot", a, b, 10_000_000), pt(b));
    // The gap passer (3 squares) goes straight through the gap: 160 straight and walk alike.
    let w = c(5, 5);
    let s = c(5, 15);
    assert_eq!(wd(&rt, "tbot", w, s), Val::Num(160_000));
    // The wide unit (5 squares) has no way on this map: its east end is in 60-deep water.
    assert_eq!(wd(&rt, "tbot5", w, s), Val::None);
    // No way: with a snap of 0 deep in the channel there is no cell for either end (the wider unit snap is off here
    // too, as the source would otherwise be snapped to the shore).
    rt.world
        .type_params
        .insert("bar.reach_snap_elmos".into(), 0.0);
    rt.world
        .type_params
        .insert("bar.reach_snap_unit_elmos".into(), 0.0);
    assert_eq!(wd(&rt, "tbot", c(19, 8), c(5, 5)), Val::None);
    // A detour on an open map: a wall along z 5 over x 0-20 with a one-cell gap at x 5 (30 x 15 cells of 16 elmos,
    // flat land). A wide unit walks round the east end (x 21 on), longer than the 64 straight (4 cells south), and
    // its way crosses z 5 east of x 20, not at the gap. A vehicle over a ridge does the same on that ridged map
    // below: the ridge along x 15 (slope 0.3) stops the vehicle (0.109) but not the legged one (0.4122), and the
    // vehicle walks round its south end.
    let wall = |x: usize, z: usize| -> (f64, f64, f64, f64) {
        if z == 5 && x <= 20 && x != 5 {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    };
    let mut rt2 = runtime("[bar]\nthink_s = 1\n");
    rt2.world
        .terrain
        .set(terrain_msg(&terrain_line(30, 15, 0.0, wall, None)))
        .unwrap();
    let cc = |x: usize, z: usize| (x as f64 * 16.0 + 8.0, z as f64 * 16.0 + 8.0);
    let n = cc(5, 3);
    let st = cc(5, 7);
    let straight = 64_000;
    let wide = q(
        &rt2,
        binding::Q_WALK_DIST,
        &[ty(&rt2, "tbot5"), pt(n), pt(st)],
    );
    assert_ne!(wide, Val::None);
    let Val::Num(walk) = wide else {
        panic!("a number")
    };
    assert!(walk > straight, "{walk} <= {straight}");
    let det = q(
        &rt2,
        binding::Q_WALK_TOWARD,
        &[ty(&rt2, "tbot5"), pt(n), pt(st), Val::Num(300_000)],
    );
    let Val::Ent(_, pid) = det else {
        panic!("a point, not {det:?}")
    };
    let (px, pz) = (pid / 65536, pid % 65536);
    // 300 along the detour is east of the wall's end (x > 20*16+8 = 328) or on the way back across.
    assert!(px > 200, "toward on the detour, not ({px}, {pz})");
    // The gap passer on the open wall goes straight through the gap: 64 and walk alike.
    assert_eq!(
        q(
            &rt2,
            binding::Q_WALK_DIST,
            &[ty(&rt2, "tbot"), pt(n), pt(st)]
        ),
        Val::Num(64_000)
    );
    // The ridge the vehicle walks round: a ridge along x 15 over z 0-9 with a gap at z 10 (30 x 15 cells).
    let ridge = |x: usize, z: usize| -> (f64, f64, f64, f64) {
        if x == 15 && z <= 9 {
            (10.0, 10.0, 10.0, 0.3)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    };
    let mut rt3 = runtime("[bar]\nthink_s = 1\n");
    rt3.world
        .terrain
        .set(terrain_msg(&terrain_line(30, 15, 0.0, ridge, None)))
        .unwrap();
    let west = cc(5, 5);
    let east = cc(25, 5);
    let straight3 = 320_000;
    // A legged unit climbs the ridge: the straight 320 and walk alike (a diagonal never beats 20 cells east).
    assert_eq!(
        q(
            &rt3,
            binding::Q_WALK_DIST,
            &[ty(&rt3, "tbot"), pt(west), pt(east)]
        ),
        Val::Num(320_000)
    );
    // A vehicle walks round the south end: longer than straight, first crossing x 15 at z 10.
    let veh = q(
        &rt3,
        binding::Q_WALK_DIST,
        &[ty(&rt3, "ttank"), pt(west), pt(east)],
    );
    assert_ne!(veh, Val::None);
    let Val::Num(walk3) = veh else {
        panic!("a number")
    };
    assert!(walk3 > straight3, "{walk3} <= {straight3}");
    let mid = q(
        &rt3,
        binding::Q_WALK_TOWARD,
        &[ty(&rt3, "ttank"), pt(west), pt(east), Val::Num(200_000)],
    );
    let Val::Ent(_, pid3) = mid else {
        panic!("a point, not {mid:?}")
    };
    // 400 along the detour is south of the ridge row (z 88) near its end (z 168) or on the way back north.
    let (mx, mz) = (pid3 / 65536, pid3 % 65536);
    assert!(mz > 100, "toward on the detour, not ({mx}, {mz})");
}

#[test]
fn walks_to_islands_and_enters_at_their_shore() {
    // The island (x 19-20, z 14-16, 5 high) in 60-deep water: no land class walks there; a hovercraft and an amphibious
    // unit walk a finite way and first cross onto the island's land area at its shore.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let wd = |rt: &Runtime, t: &str| {
        q(
            rt,
            binding::Q_WALK_DIST,
            &[ty(rt, t), pt(c(5, 5)), pt(c(19, 15))],
        )
    };
    assert_eq!(wd(&rt, "tbot"), Val::None);
    assert_eq!(wd(&rt, "ttank"), Val::None);
    for t in ["thover", "tamph"] {
        let v = wd(&rt, t);
        assert_ne!(v, Val::None, "{t}");
        let Val::Num(n) = v else { panic!("a number") };
        // West (88, 88) to island (312, 248): straight is 276 elmos; the hover walk crosses open water nearly
        // straight but on cells, so finite and near the straight line (under 1.3x).
        assert!(n > 200_000 && n < 400_000, "{t} {n}");
    }
    // No way for the land class either way round.
    let wt = |rt: &Runtime, t: &str| {
        q(
            rt,
            binding::Q_WALK_TOWARD,
            &[ty(rt, t), pt(c(5, 5)), pt(c(19, 15)), Val::Num(100_000)],
        )
    };
    assert_eq!(wt(&rt, "tbot"), Val::None);
    // The entry shore for a hovercraft: the first island cell on its way, at an island cell's centre (x 312 or 328,
    // z 232, 248 or 264), in the island land area of a legged builder.
    let we = |rt: &Runtime, t: &str, l: &str| {
        q(
            rt,
            binding::Q_WALK_ENTER,
            &[ty(rt, t), pt(c(5, 5)), pt(c(19, 15)), ty(rt, l)],
        )
    };
    let shore = we(&rt, "thover", "tbot");
    let Val::Ent(_, pid) = shore else {
        panic!("a point, not {shore:?}")
    };
    let (sx, sz) = (pid / 65536, pid % 65536);
    assert!(
        (312..=328).contains(&sx) && (232..=264).contains(&sz),
        "the island shore, not ({sx}, {sz})"
    );
    // It is an island cell of the land areas (only the island's own area reaches there): its rank is not the largest.
    assert!(
        rt.world
            .terrain
            .area_rank("bot2", (sx as f64, sz as f64), 64.0)
            .unwrap()
            > 1
    );
    // A land class toward its own island area never leaves it: the far point when the way is inside it. From the
    // island to itself the entry is the start (already on that ground); unreachable for a land class from the west.
    assert_eq!(we(&rt, "tbot", "tbot"), Val::None);
    // Already on the ground: west to west is the start itself for a class that lands there.
    assert_eq!(
        q(
            &rt,
            binding::Q_WALK_ENTER,
            &[ty(&rt, "thover"), pt(c(5, 5)), pt(c(5, 5)), ty(&rt, "tbot")]
        ),
        pt(c(5, 5))
    );
}

#[test]
fn walks_fall_back_without_terrain_and_for_flying_and_fixed_types() {
    // Without terrain, and for a type that flies or whose class the terrain does not name, the walk is the straight
    // line (dist, toward, the second point); a type that does not move walks nowhere.
    let rt = runtime("[bar]\nthink_s = 1\n");
    assert!(!rt.world.terrain.known());
    let a = pt((88.0, 88.0));
    let b = pt((312.0, 248.0));
    for t in ["tbot", "tship", "tplane", "tstrange"] {
        assert_eq!(
            q(
                &rt,
                binding::Q_WALK_DIST,
                &[ty(&rt, t), a.clone(), b.clone()]
            ),
            Val::Num(crate::world::dist_milli((88, 88), (312, 248)))
        );
        // toward 100 east: (188, 88) lies on the way to b only as the straight line; check the endpoint rule and
        // that it is a point near the straight line (the far point for a long distance).
        assert_eq!(
            q(
                &rt,
                binding::Q_WALK_TOWARD,
                &[ty(&rt, t), a.clone(), b.clone(), Val::Num(100_000)]
            ),
            binding::point(crate::world::toward(
                (88, 88),
                (312, 248),
                100_000,
                rt.world.map
            ))
        );
        assert_eq!(
            q(
                &rt,
                binding::Q_WALK_ENTER,
                &[ty(&rt, t), a.clone(), b.clone(), ty(&rt, "tbot")]
            ),
            b.clone()
        );
    }
    for id in [
        binding::Q_WALK_DIST,
        binding::Q_WALK_TOWARD,
        binding::Q_WALK_ENTER,
    ] {
        // Without terrain every type is treated as reachable (as `reachable` does), so even a fixed one walks
        // straight; with terrain it walks nowhere (checked below).
        let want = match id {
            binding::Q_WALK_DIST => Val::Num(crate::world::dist_milli((88, 88), (312, 248))),
            binding::Q_WALK_TOWARD => binding::point(crate::world::toward(
                (88, 88),
                (312, 248),
                100_000,
                rt.world.map,
            )),
            _ => b.clone(),
        };
        let args: Vec<Val> = match id {
            binding::Q_WALK_DIST => vec![ty(&rt, "ttower"), a.clone(), b.clone()],
            binding::Q_WALK_TOWARD => {
                vec![ty(&rt, "ttower"), a.clone(), b.clone(), Val::Num(100_000)]
            }
            _ => vec![ty(&rt, "ttower"), a.clone(), b.clone(), ty(&rt, "tbot")],
        };
        assert_eq!(q(&rt, id, &args), want, "{id}");
    }
    // With terrain: a flying type still walks straight; a fixed one nowhere; an unknown class as without terrain.
    let mut rt2 = runtime("[bar]\nthink_s = 1\n");
    rt2.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let west = pt(c(5, 5));
    let isl = pt(c(19, 15));
    let straight = Val::Num(crate::world::dist_milli((88, 88), (312, 248)));
    assert_eq!(
        q(
            &rt2,
            binding::Q_WALK_DIST,
            &[ty(&rt2, "tplane"), west.clone(), isl.clone()]
        ),
        straight
    );
    assert_eq!(
        q(
            &rt2,
            binding::Q_WALK_DIST,
            &[ty(&rt2, "tstrange"), west.clone(), isl.clone()]
        ),
        straight
    );
    assert_eq!(
        q(
            &rt2,
            binding::Q_WALK_DIST,
            &[ty(&rt2, "ttower"), west.clone(), isl.clone()]
        ),
        Val::None
    );
    assert_eq!(
        q(
            &rt2,
            binding::Q_WALK_ENTER,
            &[
                ty(&rt2, "tplane"),
                west.clone(),
                isl.clone(),
                ty(&rt2, "tbot")
            ]
        ),
        isl.clone()
    );
    // A point that is none gives none, for all three reads.
    for id in [
        binding::Q_WALK_DIST,
        binding::Q_WALK_TOWARD,
        binding::Q_WALK_ENTER,
    ] {
        let base: Vec<Val> = match id {
            binding::Q_WALK_DIST => vec![ty(&rt2, "tbot"), west.clone(), isl.clone()],
            binding::Q_WALK_TOWARD => vec![
                ty(&rt2, "tbot"),
                west.clone(),
                isl.clone(),
                Val::Num(100_000),
            ],
            _ => vec![
                ty(&rt2, "tbot"),
                west.clone(),
                isl.clone(),
                ty(&rt2, "tbot"),
            ],
        };
        let mut with_none = base.clone();
        with_none[1] = Val::None;
        assert_eq!(q(&rt2, id, &with_none), Val::None, "{id}");
    }
}

#[test]
fn build_place_finds_water_and_land_places_and_none_within_reach() {
    // build_place(T, P, 300): the nearest lattice place of 32 within 300 of P where T may stand by its water depths and
    // the slope. On the reach map the channel is 60 deep, land is 10 high.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let bp = |rt: &Runtime, t: &str, p: (f64, f64)| {
        q(
            rt,
            binding::Q_BUILD_PLACE,
            &[ty(rt, t), pt(p), Val::Num(300_000)],
        )
    };
    let west = c(15, 8);
    let chan = c(19, 8);
    // A water building at the west shore goes into the channel, 32 east of the shore, not onto land.
    assert_eq!(bp(&rt, "tsea", west), pt((280.0, 136.0)));
    // A land building in the channel goes onto the west shore, 64 west, not into the water.
    assert_eq!(bp(&rt, "tland", chan), pt((248.0, 136.0)));
    // A building needing 70 deep stands nowhere on this map (the channel is 60): none.
    assert_eq!(bp(&rt, "tdeep", chan), Val::None);
    // A type whose definition sent no depths stands anywhere the slope allows: itself, falling back within reach.
    assert_eq!(bp(&rt, "tfac", chan), pt(chan));
}

#[test]
fn build_place_respects_the_types_footprint_radius() {
    // The footprint: cells, over the type's radius where the bridge sent it, must also satisfy the depths and the
    // slope. At the channel's west edge (264, 136) a building with no radius stands on the edge cell; one of radius 32
    // stands a lattice step in, where its ground is all water.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let edge = c(16, 8);
    assert_eq!(
        q(
            &rt,
            binding::Q_BUILD_PLACE,
            &[ty(&rt, "tsea"), pt(edge), Val::Num(300_000)]
        ),
        pt(edge)
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_BUILD_PLACE,
            &[ty(&rt, "twide"), pt(edge), Val::Num(300_000)]
        ),
        pt((296.0, 136.0))
    );
}

#[test]
fn area_point_finds_a_ship_cell_near_an_island_shore() {
    // area_point(T, A, B, 300): the cell of A's area for T nearest B. The ship in the channel toward the island gets a
    // water cell of its area, inside the distance, in its own area.
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    let chan = c(19, 8);
    let isl = c(19, 15);
    let v = q(
        &rt,
        binding::Q_AREA_POINT,
        &[ty(&rt, "tship"), pt(chan), pt(isl), Val::Num(300_000)],
    );
    let Val::Ent(_, pid) = v else {
        panic!("a point, not {v:?}")
    };
    let (px, pz) = (pid / 65536, pid % 65536);
    let d = ((px as f64 - isl.0).powi(2) + (pz as f64 - isl.1).powi(2)).sqrt();
    assert!(d <= 300.0, "within R, not {d}");
    // A water cell of the ship's area: under water and in the channel's area for the ship's class.
    assert!(rt.world.terrain.height(px as f64, pz as f64).unwrap() < 0.0);
    assert!(
        rt.world
            .terrain
            .area_rank("boat3", (px as f64, pz as f64), 64.0)
            .unwrap()
            > 0
    );
    // A's area none: the land at (88, 88) is no ship's area.
    assert_eq!(
        q(
            &rt,
            binding::Q_AREA_POINT,
            &[ty(&rt, "tship"), pt(c(5, 5)), pt(isl), Val::Num(300_000)]
        ),
        Val::None
    );
}

#[test]
fn build_place_and_area_point_fall_back_without_terrain() {
    // Without terrain, build_place answers its point and area_point the second point; a type that does not move has no
    // area point; a point that is none gives none.
    let rt = runtime("[bar]\nthink_s = 1\n");
    assert!(!rt.world.terrain.known());
    let p = pt((88.0, 88.0));
    let b = pt((312.0, 248.0));
    assert_eq!(
        q(
            &rt,
            binding::Q_BUILD_PLACE,
            &[ty(&rt, "tsea"), p.clone(), Val::Num(300_000)]
        ),
        p
    );
    assert_eq!(
        q(
            &rt,
            binding::Q_AREA_POINT,
            &[ty(&rt, "tship"), p.clone(), b.clone(), Val::Num(300_000)]
        ),
        b
    );
    let mut rt2 = runtime("[bar]\nthink_s = 1\n");
    rt2.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, reach_cell, None)))
        .unwrap();
    // A type that does not move has no area point (with terrain it stands nowhere).
    assert_eq!(
        q(
            &rt2,
            binding::Q_AREA_POINT,
            &[
                ty(&rt2, "ttower"),
                pt(c(5, 5)),
                pt(c(19, 15)),
                Val::Num(300_000)
            ]
        ),
        Val::None
    );
    // A point that is none gives none, for both reads.
    assert_eq!(
        q(
            &rt2,
            binding::Q_BUILD_PLACE,
            &[ty(&rt2, "tsea"), Val::None, Val::Num(300_000)]
        ),
        Val::None
    );
    assert_eq!(
        q(
            &rt2,
            binding::Q_AREA_POINT,
            &[
                ty(&rt2, "tship"),
                pt(c(19, 8)),
                Val::None,
                Val::Num(300_000)
            ]
        ),
        Val::None
    );
}

#[test]
fn a_factory_faces_along_its_open_side_when_the_centre_lane_is_cliffed() {
    // The factory's facing is by its free way out: of the four facings the one toward the map's centre when its exit
    // lane (the keep-clear zone: the factory's width plus bar.fx_side_elmos to each side, bar.fx_lane_elmos deep from
    // its front edge) is passable for the factory's own movement class and leads into the factory's own movement area;
    // else the nearest such facing to the centre's direction; none: the centre's facing. Without terrain: the centre's
    // facing. The made-up map is 40 x 20 cells of 16 elmos (640 x 320), flat land at 10 elmos with slope 0.05 that a
    // legged class (bot2, max slope 0.4122) climbs, and a cliff of slope 0.9 along column 17 (centre 280) over rows
    // 3-11. The factory tfac (which builds tbot, bot2) stands at (200, 120), west-northwest of the centre (320, 160):
    // the centre-ward facing is east (1) and south (0) is nearer the centre's direction than north. Its size is 64,
    // lane 80, side 32, so the east lane is x 232-312, z 56-184 (it holds the cliff column) and the south lane is x
    // 136-264, z 152-232 (it does not).
    fn flat_cell(_x: usize, _z: usize) -> (f64, f64, f64, f64) {
        (10.0, 10.0, 10.0, 0.05)
    }
    fn cliff_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
        if x == 17 && (3..=11).contains(&z) {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    fn at_factory(with_terrain: bool, cliff: bool) -> World {
        let mut w = World::new(60, 60);
        w.map = (640, 320);
        w.start = (88, 88);
        w.update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
        for (k, v) in [
            ("bar.fx_size_tfac", 64.0),
            ("bar.fx_lane_elmos", 80.0),
            ("bar.fx_side_elmos", 32.0),
            ("bar.fx_slot_elmos", 220.0),
            ("bar.reach_snap_elmos", 64.0),
        ] {
            w.type_params.insert(k.into(), v);
        }
        // The factory at (200, 120), cloned from the builder's unit.
        let template = w.units.values().next().cloned().expect("a unit");
        let fac = w.type_of_name("tfac").expect("tfac");
        let mut x = template.clone();
        (x.id, x.ty, x.x, x.z) = (999, fac, 200, 120);
        x.done = true;
        w.units.insert(x.id, x);
        if with_terrain {
            let cell: &dyn Fn(usize, usize) -> (f64, f64, f64, f64) =
                if cliff { &cliff_cell } else { &flat_cell };
            w.terrain
                .set(terrain_msg(&terrain_line(40, 20, 0.0, cell, None)))
                .expect("a terrain");
        }
        w
    }
    // The keep-clear zone is by the facing: a tower south of the factory (200, 240) is in the south
    // zone but not the east zone, and one east of it (320, 120) is in the east zone but not the south.
    let south_far = (200, 240);
    let east_far = (320, 120);
    // Cliffed centre lane: the factory faces south, so the south tower is moved out and the east stays.
    let w = at_factory(true, true);
    let fac = w.type_of_name("tfac").expect("tfac");
    assert_eq!(
        crate::factory::factory_facing(&w, fac, (200, 120)),
        0,
        "south"
    );
    let tower = w.type_of_name("ttower").expect("ttower");
    assert_ne!(
        crate::factory::fx_place(&w, tower, south_far),
        south_far,
        "a tower in the south lane is moved out (the factory faces south)"
    );
    assert_eq!(
        crate::factory::fx_place(&w, tower, east_far),
        east_far,
        "a tower east of the factory stays (the factory does not face east)"
    );
    // Open centre lane: the factory faces the centre (east).
    let w = at_factory(true, false);
    assert_eq!(crate::factory::fx_place(&w, tower, south_far), south_far);
    assert_ne!(
        crate::factory::fx_place(&w, tower, east_far),
        east_far,
        "a tower in the east lane is moved out (the factory faces east)"
    );
    // Without terrain: the centre's facing.
    let w = at_factory(false, false);
    assert_eq!(crate::factory::fx_place(&w, tower, south_far), south_far);
    assert_ne!(crate::factory::fx_place(&w, tower, east_far), east_far);
}

#[test]
fn a_factory_with_no_open_lane_keeps_the_centre_facing() {
    // With no exit lane open (every lane holds a cliff cell for the factory's movement class), the factory keeps the
    // centre's facing. Same made-up map and factory as the test above (tfac building tbot, bot2, at (200, 120), size
    // 64, lane 80, side 32: east lane x 232-312, z 56-184; south lane x 136-264, z 152-232; west lane x 88-168, z
    // 56-184; north lane x 136-264, z 8-88), with cliffs of slope 0.9 in each lane: column 17 rows 3-11 (east), column
    // 9 rows 3-11 (west), row 14 columns 8-16 (south), row 5 columns 8-16 (north).
    fn all_blocked_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
        let cliff = (x == 17 && (3..=11).contains(&z))
            || (x == 9 && (3..=11).contains(&z))
            || (z == 14 && (8..=16).contains(&x))
            || (z == 5 && (8..=16).contains(&x));
        if cliff {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    let mut w = World::new(60, 60);
    w.map = (640, 320);
    w.start = (88, 88);
    w.update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    for (k, v) in [
        ("bar.fx_size_tfac", 64.0),
        ("bar.fx_lane_elmos", 80.0),
        ("bar.fx_side_elmos", 32.0),
        ("bar.fx_slot_elmos", 220.0),
        ("bar.reach_snap_elmos", 64.0),
    ] {
        w.type_params.insert(k.into(), v);
    }
    let template = w.units.values().next().cloned().expect("a unit");
    let fac = w.type_of_name("tfac").expect("tfac");
    let mut x = template.clone();
    (x.id, x.ty, x.x, x.z) = (999, fac, 200, 120);
    x.done = true;
    w.units.insert(x.id, x);
    w.terrain
        .set(terrain_msg(&terrain_line(
            40,
            20,
            0.0,
            all_blocked_cell,
            None,
        )))
        .expect("a terrain");
    // The centre's facing is east: the east tower is moved out, the south one stays.
    let tower = w.type_of_name("ttower").expect("ttower");
    assert_eq!(crate::factory::fx_place(&w, tower, (200, 240)), (200, 240));
    assert_ne!(
        crate::factory::fx_place(&w, tower, (320, 120)),
        (320, 120),
        "no lane open: the centre's facing (east)"
    );
}

#[test]
fn a_unit_on_a_pocket_or_a_ledge_beside_a_large_area_reaches_it() {
    // (`bar.reach_snap_unit_elmos`, `bar.reach_snap_unit_share`) The stranded unit: on the made-up map (40 x 20 cells
    // of 16 elmos, flat land at 10 elmos with slope 0.05 that a legged class (bot2, max slope 0.4122, footprint 0
    // cells) climbs, and a cliff of slope 0.9 over columns 15-25) the west land (columns 0-14, 300 cells) and the east
    // land (columns 26-39, 280 cells) are large areas, and cell (20, 10) is a single flat cell in the cliff band: a
    // one-cell pocket, 96 elmos from either large area's edge (cell centres x 232 and x 424, pocket centre 328), beyond
    // the 64-elmo snap. A point at cell (20, 5) (328, 88) lies in a cliff cell with no passable cell within 64 (the
    // pocket is 80 away, the large areas 96), but a large area within the 160-elmo unit snap. Every reach read from
    // either place finds the west large area beside it (the source side is snapped wider); the destination side keeps
    // the 64-elmo snap, `move_area` keeps naming the pocket and the ledge as they are, and with
    // `bar.reach_snap_unit_elmos` 0 nothing is found from either place.
    fn ledge_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
        if (15..=25).contains(&x) && !(x == 20 && z == 10) {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, ledge_cell, None)))
        .unwrap();
    let pocket = c(20, 10);
    let ledge = c(20, 5);
    let west = c(5, 10);
    let reach = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(rt, binding::Q_REACHABLE, &[ty(rt, "tbot"), pt(a), pt(b)])
    };
    let reach_near = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(
            rt,
            binding::Q_REACHABLE_NEAR,
            &[ty(rt, "tbot"), pt(a), pt(b), Val::Num(80_000)],
        )
    };
    let wd = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(rt, binding::Q_WALK_DIST, &[ty(rt, "tbot"), pt(a), pt(b)])
    };
    let wt = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(
            rt,
            binding::Q_WALK_TOWARD,
            &[ty(rt, "tbot"), pt(a), pt(b), Val::Num(100_000)],
        )
    };
    let we = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(
            rt,
            binding::Q_WALK_ENTER,
            &[ty(rt, "tbot"), pt(a), pt(b), ty(rt, "tbot")],
        )
    };
    // From the pocket and from the ledge: destinations in the large area beside them are found.
    for a in [pocket, ledge] {
        assert_eq!(reach(&rt, a, west), Val::Bool(true), "from {a:?}");
        assert_eq!(reach_near(&rt, a, west), Val::Bool(true), "from {a:?}");
        assert_ne!(wd(&rt, a, west), Val::None, "from {a:?}");
        assert_ne!(wt(&rt, a, west), Val::None, "from {a:?}");
        assert_eq!(we(&rt, a, west), pt(a), "from {a:?}");
    }
    // The destination side keeps the 64-elmo snap: into the pocket from the large area, and onto the ledge
    // (no area within 64 of it), nothing is found.
    assert_eq!(reach(&rt, west, pocket), Val::Bool(false));
    assert_eq!(wd(&rt, west, pocket), Val::None);
    assert_eq!(reach(&rt, west, ledge), Val::Bool(false));
    // `move_area` names the place as it is, not as the unit's snapped source: the pocket is not the largest,
    // the ledge has none.
    let area = |rt: &Runtime, p: (f64, f64)| q(rt, binding::Q_MOVE_AREA, &[ty(rt, "tbot"), pt(p)]);
    assert_ne!(area(&rt, pocket), Val::Num(1000));
    assert_eq!(area(&rt, ledge), Val::Num(0));
    // With the wider snap off the pocket and the ledge find nothing.
    rt.world
        .type_params
        .insert("bar.reach_snap_unit_elmos".into(), 0.0);
    for a in [pocket, ledge] {
        assert_eq!(reach(&rt, a, west), Val::Bool(false), "off, from {a:?}");
        assert_eq!(
            reach_near(&rt, a, west),
            Val::Bool(false),
            "off, from {a:?}"
        );
        assert_eq!(wd(&rt, a, west), Val::None, "off, from {a:?}");
        assert_eq!(wt(&rt, a, west), Val::None, "off, from {a:?}");
        assert_eq!(we(&rt, a, west), Val::None, "off, from {a:?}");
    }
}

#[test]
fn a_unit_far_from_any_large_area_still_finds_no_way() {
    // (`bar.reach_snap_unit_elmos`) The other half of the stranded unit: with no large area within the wider radius
    // there is still no way. On the made-up map (60 x 20 cells of 16 elmos, flat land with a cliff of slope 0.9 over
    // columns 10-49) the west land (columns 0-9) and the east land (columns 50-59) are the large areas; a point at cell
    // (30, 10) (488, 168) is 336 from the west edge's nearest cell centre (152) and 320 from the east's (808), beyond
    // the 160-elmo unit snap. With the default nothing is found for either large area; with a 400-elmo unit snap the
    // nearest large area (the east) is found, and only it.
    fn wide_cell(x: usize, _z: usize) -> (f64, f64, f64, f64) {
        if (10..=49).contains(&x) {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world.map = (960, 320);
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(60, 20, 0.0, wide_cell, None)))
        .unwrap();
    let far = c(30, 10);
    let west = c(5, 10);
    let east = c(55, 10);
    let reach = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(rt, binding::Q_REACHABLE, &[ty(rt, "tbot"), pt(a), pt(b)])
    };
    let reach_near = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(
            rt,
            binding::Q_REACHABLE_NEAR,
            &[ty(rt, "tbot"), pt(a), pt(b), Val::Num(80_000)],
        )
    };
    let wd = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(rt, binding::Q_WALK_DIST, &[ty(rt, "tbot"), pt(a), pt(b)])
    };
    let we = |rt: &Runtime, a: (f64, f64), b: (f64, f64)| {
        q(
            rt,
            binding::Q_WALK_ENTER,
            &[ty(rt, "tbot"), pt(a), pt(b), ty(rt, "tbot")],
        )
    };
    for b in [west, east] {
        assert_eq!(reach(&rt, far, b), Val::Bool(false), "to {b:?}");
        assert_eq!(reach_near(&rt, far, b), Val::Bool(false), "to {b:?}");
        assert_eq!(wd(&rt, far, b), Val::None, "to {b:?}");
        assert_eq!(we(&rt, far, b), Val::None, "to {b:?}");
    }
    // The radius gates it: at 400 elmos the nearest large area (the east, 320 away) is found.
    rt.world
        .type_params
        .insert("bar.reach_snap_unit_elmos".into(), 400.0);
    assert_eq!(reach(&rt, far, east), Val::Bool(true));
    assert_eq!(reach(&rt, far, west), Val::Bool(false));
}

#[test]
fn fx_search_places_a_new_factory_out_of_another_factorys_yard_on_standing_ground() {
    // The host searches a factory's place itself: the nearest lattice place within the order's search
    // where the factory stands by the terrain, its facing's lane is open and leads into our start's area, out of every
    // other factory's keep-clear zone. Without it a factory can be dropped into another factory's yard. Same made-up
    // map as `a_factory_faces_along_its_open_side_when_the_centre_lane_is_cliffed` (40 x 20 cells of 16 elmos, tfac
    // building tbot (bot2) at (200, 120), size 64, lane 80, side 32); flat land, or the cliff column 17 rows 3-11.
    fn flat_cell(_x: usize, _z: usize) -> (f64, f64, f64, f64) {
        (10.0, 10.0, 10.0, 0.05)
    }
    fn cliff_cell(x: usize, z: usize) -> (f64, f64, f64, f64) {
        if x == 17 && (3..=11).contains(&z) {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    // a wall from edge to edge at column 17 (x 272-288): east of it is another area
    fn wall_cell(x: usize, _z: usize) -> (f64, f64, f64, f64) {
        if x == 17 {
            (10.0, 10.0, 10.0, 0.9)
        } else {
            (10.0, 10.0, 10.0, 0.05)
        }
    }
    fn world(cliff: u8) -> World {
        let mut w = World::new(60, 60);
        w.map = (640, 320);
        w.start = (88, 88);
        w.update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
        for (k, v) in [
            ("bar.fx_size_tfac", 64.0),
            ("bar.fx_lane_elmos", 80.0),
            ("bar.fx_side_elmos", 32.0),
            ("bar.fx_slot_elmos", 220.0),
            ("bar.reach_snap_elmos", 64.0),
        ] {
            w.type_params.insert(k.into(), v);
        }
        let template = w.units.values().next().cloned().expect("a unit");
        let fac = w.type_of_name("tfac").expect("tfac");
        let mut x = template.clone();
        (x.id, x.ty, x.x, x.z) = (999, fac, 200, 120);
        x.done = true;
        w.units.insert(x.id, x);
        let cell: &dyn Fn(usize, usize) -> (f64, f64, f64, f64) = match cliff {
            1 => &cliff_cell,
            2 => &wall_cell,
            _ => &flat_cell,
        };
        w.terrain
            .set(terrain_msg(&terrain_line(40, 20, 0.0, cell, None)))
            .expect("a terrain");
        w
    }
    let in_zone = |w: &World, q: (i64, i64)| {
        let fac = w.type_of_name("tfac").expect("tfac");
        let face = crate::factory::factory_facing(w, fac, (200, 120));
        // the first factory's zone, for a building of half 32 at q: along its facing -32-32 .. 32+80+32, across 32+32+32
        let (dx, dz) = match face {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        };
        let (px, pz) = ((q.0 - 200) as f64, (q.1 - 120) as f64);
        let a = px * dx + pz * dz;
        let b = px * (-dz) + pz * dx;
        a > -64.0 && a < 144.0 && b.abs() < 96.0
    };
    // Flat land: the first factory faces east; a second asked in its east lane goes out of its zone, within the search.
    let w = world(0);
    let fac = w.type_of_name("tfac").expect("tfac");
    assert!(
        in_zone(&w, (300, 120)),
        "the place asked lies in the first factory's yard"
    );
    let q = crate::factory::fx_search(&w, fac, (300, 120), 200.0, None).expect("a place");
    assert!(
        !in_zone(&w, q),
        "the place found {q:?} lies out of the first factory's yard"
    );
    let d = (((q.0 - 300).pow(2) + (q.1 - 120).pow(2)) as f64).sqrt();
    assert!(d <= 200.0, "within the search: {q:?} at {d}");
    // Its own lane is open (its facing at the place found is a free way out).
    let face = crate::factory::factory_facing(&w, fac, q);
    assert!((0..4).contains(&face));
    // The cliff: a place asked on the cliff column is moved off it and out of the first factory's yard.
    let w = world(1);
    let q = crate::factory::fx_search(&w, fac, (280, 112), 200.0, None).expect("a place");
    assert!(
        !(272..=288).contains(&q.0) || !(48..=192).contains(&q.1),
        "off the cliff: {q:?}"
    );
    assert!(!in_zone(&w, q), "out of the yard: {q:?}");
    // No place within a tiny search: none (the order takes its slot, `fx_place`).
    let w = world(0);
    assert_eq!(
        crate::factory::fx_search(&w, fac, (230, 120), 8.0, None),
        None
    );
    // A wall from edge to edge east of the first factory: a place east of it opens into no area of our start, so the
    // place goes west of it; a builder standing east of the wall with a short reach (40: it cannot build across the
    // wall onto a factory that must stand clear of it) reaches no such place: none.
    let w = world(2);
    let q = crate::factory::fx_search(&w, fac, (300, 120), 200.0, None)
        .expect("a place west of the wall");
    assert!(q.0 < 272, "west of the wall: {q:?}");
    assert_eq!(
        crate::factory::fx_search(
            &w,
            fac,
            (300, 120),
            200.0,
            Some(("bot2", (500.0, 200.0), 40.0))
        ),
        None,
        "the builder east of the wall reaches no place west of it"
    );
    let q = crate::factory::fx_search(
        &w,
        fac,
        (300, 120),
        200.0,
        Some(("bot2", (100.0, 280.0), 40.0)),
    )
    .expect("a builder west of the wall reaches it");
    assert!(q.0 < 272, "west of the wall: {q:?}");
    // A crowded place (a tower on the place asked, in the zone of every place near it): a place is still found (the
    // second pass), never on the tower's own ground.
    let mut w = world(0);
    let tower = w.type_of_name("ttower").expect("ttower");
    let mut t = w.units.get(&999).cloned().expect("the factory");
    (t.id, t.ty, t.x, t.z) = (998, tower, 460, 200);
    w.units.insert(t.id, t);
    let q = crate::factory::fx_search(&w, fac, (460, 200), 64.0, None)
        .expect("a place in a crowded base");
    let br = (w.types[tower].def.radius * 0.75).max(24.0);
    let d = (((q.0 - 460).pow(2) + (q.1 - 200).pow(2)) as f64).sqrt();
    assert!(d >= 32.0 + br, "off the tower's ground: {q:?} at {d}");
    assert!(!in_zone(&w, q), "out of the first factory's yard: {q:?}");
}

#[test]
fn fx_search_keeps_the_door_of_a_new_factory_free_in_a_crowded_base() {
    // Flat land, facing east. A first factory at (214, 160): within 72 of the place asked (150, 160) no place keeps its
    // own zone free, and the first factory stands before the door of the nearest places. Its own zone allows them (they
    // lie behind it): a factory set just behind another one's back holds its units for good.
    fn flat_cell(_x: usize, _z: usize) -> (f64, f64, f64, f64) {
        (10.0, 10.0, 10.0, 0.05)
    }
    let world = |params: &[(&str, f64)]| {
        let mut w = fx_world(&flat_cell, params);
        let mut x = w.units.values().next().cloned().expect("a unit");
        (x.id, x.ty, x.x, x.z) = (999, w.type_of_name("tfac").expect("tfac"), 214, 160);
        x.done = true;
        w.units.insert(x.id, x);
        w
    };
    let find = |w: &World, r: f64| {
        let fac = w.type_of_name("tfac").expect("tfac");
        crate::factory::fx_search(w, fac, (150, 160), r, None)
    };
    // Without the door rule (0): the place asked, the first factory straight before its door.
    assert_eq!(
        find(&world(&[("bar.fx_door_elmos", 0.0)]), 72.0),
        Some((150, 160))
    );
    // With it (96 by default): the nearest place with a free door, beside the first factory.
    assert_eq!(find(&world(&[]), 72.0), Some((150, 96)));
    // A search too small for any free door: the place asked.
    assert_eq!(find(&world(&[]), 56.0), Some((150, 160)));
}

/// A world for the factory search's footprint and refusal tests: 40 x 20 cells of 16 elmos (640 x 320), our builder
/// tbot at (88, 88), the given cells, the factory search on, tfac's footprint half 32 (4 x 4 cells).
fn fx_world(cell: &dyn Fn(usize, usize) -> (f64, f64, f64, f64), params: &[(&str, f64)]) -> World {
    let mut w = World::new(60, 60);
    w.map = (640, 320);
    w.start = (88, 88);
    w.update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    for (k, v) in [
        ("bar.fx_size_tfac", 64.0),
        ("bar.fx_lane_elmos", 80.0),
        ("bar.fx_side_elmos", 32.0),
        ("bar.fx_slot_elmos", 220.0),
        ("bar.reach_snap_elmos", 64.0),
        ("bar.fx_foot_tfac", 32.0),
    ] {
        w.type_params.insert(k.into(), v);
    }
    for (k, v) in params {
        w.type_params.insert((*k).into(), *v);
    }
    w.terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, cell, None)))
        .expect("a terrain");
    w
}

#[test]
fn fx_search_skips_a_slope_the_engine_refuses() {
    // A definition without a radius lets the search test the centre cell alone, so a factory can be
    // sent onto a slope whose footprint cells stand well above the centre; the engine then refuses the build again and
    // again and the team makes no unit. The engine's rule (CheckTerrainConstraints for an immobile unit): every
    // footprint square within maxHeightDif (40 tan(maxSlope); 17.0 for the platform, whose maxslope 15 the game's
    // definitions raise to 23) of the build height. Made-up ground: a ramp rising 20 a cell (each cell's own slope
    // reported 0.05, as a smooth ramp's cells are) over the rows 0-9, a plateau at 210 from row 10; the definition tfac
    // has no radius, as the platform's.
    fn ramp(_x: usize, z: usize) -> (f64, f64, f64, f64) {
        let h = if z <= 9 {
            10.0 + 20.0 * z as f64
        } else {
            210.0
        };
        (h, h, h, 0.05)
    }
    let w = fx_world(&ramp, &[]);
    let fac = w.type_of_name("tfac").expect("tfac");
    let rule = taclang_bar_rule(&w, fac);
    // The place asked lies on the ramp: its cell is not steep, its footprint is not flat.
    assert_eq!(
        w.terrain
            .footprint_flat((300.0, 72.0), 32.0, 16.0, rule, false),
        Some(false)
    );
    // The place moves up onto the plateau, where the footprint is flat.
    let q =
        crate::factory::fx_search(&w, fac, (300, 72), 200.0, None).expect("a place on the plateau");
    assert!(q.1 >= 184, "every footprint cell on the plateau: {q:?}");
    assert_eq!(
        w.terrain
            .footprint_flat((q.0 as f64, q.1 as f64), 32.0, 16.0, rule, false),
        Some(true)
    );
    // On flat ground the place asked stays.
    let q = crate::factory::fx_search(&w, fac, (300, 250), 200.0, None).expect("a place");
    assert_eq!(q, (300, 250), "flat ground: the place asked");
    // A footprint reaching into water fails for a land building (no water depth allowed), not for a floating one.
    fn shore(x: usize, _z: usize) -> (f64, f64, f64, f64) {
        if x >= 20 {
            (-20.0, -20.0, -20.0, 0.0)
        } else {
            (5.0, 5.0, 5.0, 0.05)
        }
    }
    let w = fx_world(&shore, &[]);
    let land = crate::terrain::BuildRule {
        step: 1.0,
        max_slope: 0.3,
        min_depth: None,
        max_depth: Some(0.0),
        radius: 0.0,
    };
    assert_eq!(
        w.terrain
            .footprint_flat((310.0, 160.0), 32.0, 16.0, land, false),
        Some(false)
    );
    assert_eq!(
        w.terrain
            .footprint_flat((250.0, 160.0), 32.0, 16.0, land, false),
        Some(true)
    );
    let float = crate::terrain::BuildRule {
        step: 1.0,
        max_slope: 0.3,
        min_depth: Some(10.0),
        max_depth: None,
        radius: 0.0,
    };
    assert_eq!(
        w.terrain
            .footprint_flat((400.0, 160.0), 32.0, 16.0, float, true),
        Some(true)
    );
    assert_eq!(
        w.terrain
            .footprint_flat((310.0, 160.0), 32.0, 16.0, float, true),
        Some(false)
    );
    // Off the map's edge: fails.
    assert_eq!(
        w.terrain
            .footprint_flat((20.0, 160.0), 32.0, 16.0, land, false),
        Some(false)
    );
}

/// The build rule `fx_search` uses for a type (its water depths; slope and radius as there).
fn taclang_bar_rule(w: &World, ty: usize) -> crate::terrain::BuildRule {
    let d = &w.types[ty].def;
    crate::terrain::BuildRule {
        step: 1.0,
        max_slope: 0.3,
        min_depth: d.min_water_depth,
        max_depth: d.max_water_depth,
        radius: d.radius,
    }
}

#[test]
fn fx_search_skips_a_place_the_bridge_refused() {
    // (`bar.fx_refused_s`) A factory ordered at a place the bridge refuses is ordered there again and again. With
    // fx_refused_s the refused build's place is kept that long, and the next search leaves out every place within the
    // nudge of it.
    fn flat(_x: usize, _z: usize) -> (f64, f64, f64, f64) {
        (10.0, 10.0, 10.0, 0.05)
    }
    let refuse = |w: &mut World, frame: i64, at: (i64, i64)| {
        let ev = r#","events":[{"type":"order_rejected","order":1,"unit":5,"cmd":"build","reason":"no free build position within the search radius"}]"#;
        w.update(
            &msg(frame, &[unit(5, "tbot", 88, 88)], ev),
            &[(5, Some(at))],
        );
    };
    // The switch at 0: the refusal is not kept, the same place comes again.
    let mut w = fx_world(&flat, &[]);
    let fac = w.type_of_name("tfac").expect("tfac");
    let q0 = crate::factory::fx_search(&w, fac, (300, 120), 200.0, None).expect("a place");
    assert_eq!(q0, (300, 120));
    refuse(&mut w, 60, q0);
    assert!(w.refused_builds.is_empty());
    assert_eq!(
        crate::factory::fx_search(&w, fac, (300, 120), 200.0, None),
        Some(q0)
    );
    // fx_refused_s 60: the next place lies beyond the nudge (64) of the refused one.
    let mut w = fx_world(&flat, &[("bar.fx_refused_s", 60.0)]);
    refuse(&mut w, 60, q0);
    assert_eq!(w.refused_builds, vec![(60, q0)]);
    let q1 = crate::factory::fx_search(&w, fac, (300, 120), 200.0, None).expect("another place");
    let d = (((q1.0 - q0.0).pow(2) + (q1.1 - q0.1).pow(2)) as f64).sqrt();
    assert!(
        d > 64.0,
        "beyond the nudge of the refused place: {q1:?} at {d}"
    );
    // 61 s later the refusal is forgotten and the place may come again.
    w.update(&msg(60 + 61 * 30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    assert!(w.refused_builds.is_empty());
    assert_eq!(
        crate::factory::fx_search(&w, fac, (300, 120), 200.0, None),
        Some(q0)
    );
    // A refused order that is no build (a move) is not kept.
    let mut w = fx_world(&flat, &[("bar.fx_refused_s", 60.0)]);
    let ev = r#","events":[{"type":"order_rejected","order":1,"unit":5,"cmd":"move","reason":"needs x and z"}]"#;
    w.update(&msg(60, &[unit(5, "tbot", 88, 88)], ev), &[(5, Some(q0))]);
    assert!(w.refused_builds.is_empty());
}

#[test]
fn fx_place_keeps_a_water_factory_on_water_where_the_terrain_says() {
    // A slot is kept only where the type may stand by Terrain::build_place's rule (its water depths and slope over
    // its radius), as fx_search does; else the place asked. Made-up map: 40 x 20 cells of 16 elmos (640 x 320), sea 60 deep north of z 160, land 5 high
    // south of it; a shipyard tsyard (a factory standing in water at least 30 deep, size 144 by default) asked at (100,
    // 80) at sea, beside our tower there (its own zone holds a building, so the first slot is not free). Its facing
    // is the centre's (east), so the slots run along z every 220: k 1 at z 300 (land), k -1
    // at z 0 (the tower in its zone), then the map's edges again.
    fn sea_north(_x: usize, z: usize) -> (f64, f64, f64, f64) {
        if z < 10 {
            (-60.0, -60.0, -60.0, 0.0)
        } else {
            (5.0, 5.0, 5.0, 0.05)
        }
    }
    let defs = format!(
        "{},{}]",
        &DEFS[..DEFS.len() - 1],
        r#"{"name":"tsyard","speed":0,"builder":true,"factory":true,"build_options":["tship"],"min_water_depth":30,"max_water_depth":10000000,"metal":600,"max_hp":3000}"#
    )
    .replace('\n', " ");
    let line = format!(
        r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{},{}],"enemies":[],"defs":{defs}}}"#,
        unit(5, "tbot", 300, 280),
        unit(998, "ttower", 100, 80)
    );
    let st = match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    };
    let mut w = World::new(60, 60);
    w.map = (640, 320);
    w.start = (300, 280);
    w.update(&st, &[]);
    w.type_params.insert("bar.fx_slot_elmos".into(), 220.0);
    w.terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, sea_north, None)))
        .expect("a terrain");
    let yard = w.type_of_name("tsyard").expect("tsyard");
    // The land slot is skipped; no slot at sea is free, so the place asked, at sea.
    let q = crate::factory::fx_place(&w, yard, (100, 80));
    assert!(q.1 < 160, "at sea (north of z 160): {q:?}");
    assert_eq!(q, (100, 80), "no free slot at sea: the place asked");
}

// ---------------------------------------------------------------- ways clear of the walls (`walk_clear`)
//
// The expectations are the read's own rules on made-up maps of 60 x 60 cells of 16 elmos, a closed cell a slope of 0.9,
// for the legged builder (bot2, a footprint of one cell). The clearance asked is 150 elmos, so the line a unit walks
// keeps 100 where there is that much room.

fn walled(closed: &dyn Fn(usize, usize) -> bool) -> World {
    let mut w = World::new(60, 60);
    let cell = |x: usize, z: usize| (10.0, 10.0, 10.0, if closed(x, z) { 0.9 } else { 0.05 });
    w.terrain
        .set(terrain_msg(&terrain_line(60, 60, 0.0, cell, None)))
        .expect("a terrain");
    w
}

fn clear_at(w: &World, a: (f64, f64), b: (f64, f64), lane: f64) -> (f64, f64) {
    let ask = crate::terrain::Clear {
        clearance: 150.0,
        lane,
        half: 140.0,
        ahead: 600.0,
        think: w.gen,
    };
    w.terrain.walk_clear("bot2", a, b, ask, WIDE)
}

/// The clearance at a point, in elmos.
fn room_of(w: &World, p: (f64, f64)) -> f64 {
    w.terrain.wall_dist("bot2", p).expect("on the map") as f64 / 1000.0
}

/// The read's own clear line from `a`: nowhere less room than 100 (2/3 of 150) or than at either end.
fn line_clear(w: &World, a: (f64, f64), p: (f64, f64)) -> bool {
    let need = 100f64.min(room_of(w, a)).min(room_of(w, p));
    let n = (((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt() / 4.0)
        .ceil()
        .max(1.0) as usize;
    (0..=n).all(|k| {
        let t = k as f64 / n as f64;
        room_of(w, (a.0 + (p.0 - a.0) * t, a.1 + (p.1 - a.1) * t)) >= need
    })
}

/// Whether the legged class stands on the cell of a point.
fn stands(w: &World, p: (f64, f64)) -> bool {
    let room = w.terrain.clearance("bot2").expect("a clearance");
    room[(p.1 / 16.0) as usize * 60 + (p.0 / 16.0) as usize] > 0
}

/// A unit that asks again wherever it arrives and walks straight to the answer: the places it passes (every 4 elmos),
/// ending at `b`.
fn walk_it(w: &World, a: (f64, f64), b: (f64, f64)) -> Vec<(f64, f64)> {
    let mut at = a;
    let mut path = vec![a];
    for _ in 0..300 {
        let p = clear_at(w, at, b, 0.0);
        let d = ((p.0 - at.0).powi(2) + (p.1 - at.1).powi(2)).sqrt();
        assert!(d > 0.0, "no progress at {at:?}");
        let n = (d / 4.0).ceil() as usize;
        path.extend((1..=n).map(|k| {
            let t = k as f64 / n as f64;
            (at.0 + (p.0 - at.0) * t, at.1 + (p.1 - at.1) * t)
        }));
        at = p;
        if at == b {
            return path;
        }
    }
    panic!("not there after 300 asks, at {at:?}");
}

/// A point's distance to the nearest closed cell's centre.
fn to_wall(p: (f64, f64), closed: &dyn Fn(usize, usize) -> bool) -> f64 {
    let mut best = f64::MAX;
    for z in 0..60 {
        for x in 0..60 {
            if closed(x, z) {
                let (cx, cz) = c(x, z);
                best = best.min(((p.0 - cx).powi(2) + (p.1 - cz).powi(2)).sqrt());
            }
        }
    }
    best
}

#[test]
fn a_corner_is_passed_at_the_clearance() {
    // A wall one cell wide down column 30 from the top edge to row 29: its open end is the corner to go round.
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let w = walled(&wall);
    let (a, b) = (c(12, 14), c(48, 14));
    let path = walk_it(&w, a, b);
    let nearest = path
        .iter()
        .map(|&p| to_wall(p, &wall))
        .fold(f64::MAX, f64::min);
    assert!(
        nearest >= 85.0,
        "the walk keeps 2/3 of the clearance (a cell's grain): {nearest}"
    );
    assert!(nearest <= 200.0, "and does not swing wide: {nearest}");
    // the shortest way, as the engine's pulled tight, passes the end at one cell
    let tight = (0..=60)
        .map(|k| {
            let p = w.terrain.walk_toward("bot2", a, b, 16.0 * k as f64, WIDE);
            to_wall(p.expect("a way"), &wall)
        })
        .fold(f64::MAX, f64::min);
    assert!(tight < 40.0, "{tight}");
    // a clear straight line: the goal itself
    assert_eq!(clear_at(&w, c(12, 45), c(48, 45), 140.0), c(48, 45));
}

#[test]
fn a_passage_narrower_than_twice_the_clearance_stays_open() {
    // A wall down column 30 with a passage of 8 cells (rows 26 to 33, 128 elmos of 300 wanted).
    let wall = |x: usize, z: usize| x == 30 && !(26..=33).contains(&z);
    let w = walled(&wall);
    let path = walk_it(&w, c(12, 12), c(48, 12));
    let through: Vec<&(f64, f64)> = path
        .iter()
        .filter(|p| (p.0 - c(30, 0).0).abs() < 8.0)
        .collect();
    assert!(!through.is_empty(), "the walk passes the wall's column");
    for p in through {
        // near the passage's middle: at least 3 cells from either side of it
        assert!(to_wall(*p, &wall) >= 44.0, "{p:?}");
    }
}

#[test]
fn no_way_gives_the_goal() {
    let wall = |x: usize, _z: usize| x == 30;
    let w = walled(&wall);
    let (a, b) = (c(12, 30), c(48, 30));
    assert_eq!(clear_at(&w, a, b, 0.0), b);
    assert_eq!(clear_at(&w, a, b, 140.0), b, "and no lane beside it");
    // through the texts: the same; without terrain and for a type that flies the goal; for one that does not move none
    let text = "query t_wc(T: unit_type, A: point, B: point): point = walk_clear(T, A, B, bar.t_c_elmos, bar.t_l_elmos, bar.t_h_elmos)\n";
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let source = |path: &str, text: &str| Source {
        path: path.into(),
        text: text.into(),
        first_line: 1,
    };
    let loaded = runtime::load_sources_021(
        vec![source("loops.tacl", loops), source("t.tacl", text)],
        "[bar]\nthink_s = 1\nt_c_elmos = 150\nt_l_elmos = 70\nt_h_elmos = 140\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world
        .update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    let ask = |rt: &Runtime, t: &str| {
        q(
            rt,
            binding::Q_WALK_CLEAR,
            &[
                ty(rt, t),
                pt(a),
                pt(b),
                Val::Num(150_000),
                Val::Num(70_000),
                Val::Num(140_000),
            ],
        )
    };
    assert_eq!(ask(&rt, "tbot"), pt(b), "no terrain");
    rt.world.terrain = walled(&wall).terrain;
    assert_eq!(ask(&rt, "tbot"), pt(b), "no way");
    assert_eq!(ask(&rt, "tplane"), pt(b));
    assert_eq!(ask(&rt, "ttower"), Val::None);
}

#[test]
fn lanes_differ_and_stay_on_ground_the_type_stands_on() {
    // the corner of `a_corner_is_passed_at_the_clearance`: from west of the wall the way heads south-east
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let w = walled(&wall);
    let (a, b) = (c(12, 14), c(48, 14));
    let (left, mid, right) = (
        clear_at(&w, a, b, -140.0),
        clear_at(&w, a, b, 0.0),
        clear_at(&w, a, b, 140.0),
    );
    // to the right of travel (x east, z south: the right of heading (dx, dz) is (-dz, dx))
    let (dx, dz) = (mid.0 - a.0, mid.1 - a.1);
    let len = (dx * dx + dz * dz).sqrt();
    let across = |p: (f64, f64)| ((p.0 - mid.0) * -dz + (p.1 - mid.1) * dx) / len;
    assert!(
        across(right) > 60.0,
        "{right:?} right of {mid:?}: {}",
        across(right)
    );
    // the inner side: the line to the unmoved place already passes the corner at the floor, so the lane is shortened
    assert!(
        across(left) <= 0.0 && across(left) > -60.0,
        "{left:?} left of {mid:?}: {}",
        across(left)
    );
    for p in [left, mid, right] {
        assert!(stands(&w, p), "{p:?}");
        // the floor, and the straight line to the moved place
        assert!(room_of(&w, p) >= 100f64.min(room_of(&w, mid)), "{p:?}");
        assert!(line_clear(&w, a, p), "{p:?}");
    }
    // half the lane moves about half as far
    let half = across(clear_at(&w, a, b, 70.0));
    assert!(
        half > 0.3 * across(right) && half < 0.7 * across(right),
        "{half}"
    );
    // a corridor of 20 cells (rows 20 to 39) that turns north at its far east end: 600 ahead is still in its straight
    // part, where the way runs east in its middle and the lanes close up to 100 from the sides
    let corridor = |x: usize, z: usize| {
        !((20..=39).contains(&z) && x <= 57 || (38..=57).contains(&x) && z <= 39)
    };
    let n = walled(&corridor);
    let (a, b) = (c(2, 29), c(47, 4));
    let (left, mid, right) = (
        clear_at(&n, a, b, -140.0),
        clear_at(&n, a, b, 0.0),
        clear_at(&n, a, b, 140.0),
    );
    assert!(
        left.1 < mid.1 && mid.1 < right.1,
        "north and south of an eastward way: {left:?} {mid:?} {right:?}"
    );
    for p in [left, mid, right] {
        assert!(room_of(&n, p) >= 100f64.min(room_of(&n, mid)), "{p:?}");
        assert!(line_clear(&n, a, p), "{p:?}");
    }
}

#[test]
fn one_new_way_map_a_think_from_its_own_cache() {
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let mut w = walled(&wall);
    let (a, b, b2) = (c(12, 14), c(48, 14), c(48, 10));
    let src = 45 * 60 + 5;
    let plain = w.terrain.walk_field("bot2", src).expect("a field");
    // a frame beside others makes none: the goal, and the want is noted
    assert_eq!(crate::terrain::in_parallel(|| clear_at(&w, a, b, 0.0)), b);
    assert!(w.terrain.take_way_wanted());
    let first = clear_at(&w, a, b, 0.0);
    assert_ne!(first, b);
    // the think's one map is made: another goal reads as no way, the first is still answered (beside others too)
    assert_eq!(clear_at(&w, a, b2, 0.0), b2);
    assert_eq!(
        crate::terrain::in_parallel(|| clear_at(&w, a, b, 0.0)),
        first
    );
    assert_eq!(crate::terrain::in_parallel(|| clear_at(&w, a, b2, 0.0)), b2);
    assert!(
        !w.terrain.take_way_wanted(),
        "nothing to gain by evaluating again"
    );
    w.gen += 1;
    assert_ne!(clear_at(&w, a, b2, 0.0), b2, "a later think makes it");
    // 17 more maps do not push out the other walk reads' field
    for k in 0..17 {
        w.gen += 1;
        clear_at(&w, a, c(48, 16 + k), 0.0);
    }
    assert!(std::sync::Arc::ptr_eq(
        &plain,
        &w.terrain.walk_field("bot2", src).expect("a field")
    ));
}

#[test]
fn lanes_in_a_corridor_keep_the_places_whole_clearance() {
    // a corridor of 8 cells (rows 26 to 33): its middle has 64 elmos of room, so no lane may have less
    let narrow = |x: usize, z: usize| {
        !((26..=33).contains(&z) && x <= 57 || (50..=57).contains(&x) && z <= 33)
    };
    let n = walled(&narrow);
    let (a, b) = (c(2, 29), c(53, 4));
    let mid = clear_at(&n, a, b, 0.0);
    assert_ne!(mid, b);
    for lane in [-140.0, 140.0] {
        let p = clear_at(&n, a, b, lane);
        assert!(
            room_of(&n, p) >= room_of(&n, mid),
            "{p:?} {} beside {mid:?} {}",
            room_of(&n, p),
            room_of(&n, mid)
        );
    }
}

#[test]
fn wall_dist_is_the_clearance() {
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    rt.world
        .update(&msg(30, &[unit(5, "tbot", 88, 88)], ""), &[]);
    let ask =
        |rt: &Runtime, t: &str, p: (f64, f64)| q(rt, binding::Q_WALL_DIST, &[ty(rt, t), pt(p)]);
    assert_eq!(ask(&rt, "tbot", c(29, 14)), Val::None, "no terrain");
    rt.world.terrain = walled(&wall).terrain;
    assert_eq!(ask(&rt, "tbot", c(30, 14)), Val::Num(0), "the wall");
    assert_eq!(ask(&rt, "tbot", c(29, 14)), Val::Num(16_000), "beside it");
    // the map's edge: 16 at the border cells, 13 cells on from the west one
    assert_eq!(ask(&rt, "tbot", c(12, 14)), Val::Num(208_000));
    assert_eq!(ask(&rt, "tbot", (2000.0, 100.0)), Val::None, "off the map");
    assert_eq!(ask(&rt, "tplane", c(12, 14)), Val::None);
    assert_eq!(ask(&rt, "ttower", c(12, 14)), Val::None);
}

/// One measurement, not run by default: the clearance and one way's field on a large map's size (1024 x 640 cells of 16
/// elmos), open but for one wall between the two places (on open ground the straight line is the answer and no field is
/// made).
#[test]
#[ignore = "a time measurement"]
fn walk_clear_time_on_a_large_map() {
    use std::time::Instant;
    let mut w = World::new(60, 60);
    let walled = |x: usize, z: usize| {
        (
            10.0,
            10.0,
            10.0,
            if x == 512 && z <= 600 { 0.9 } else { 0.05 },
        )
    };
    w.terrain
        .set(terrain_msg(&terrain_line(1024, 640, 0.0, walled, None)))
        .unwrap();
    w.terrain.areas("bot2").unwrap();
    let t0 = Instant::now();
    w.terrain.clearance("bot2").unwrap();
    let room_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ask = crate::terrain::Clear {
        clearance: 150.0,
        lane: 0.0,
        half: 140.0,
        ahead: 600.0,
        think: w.gen,
    };
    let (a, b) = ((400.0, 2000.0), (15_984.0, 2000.0));
    let t0 = Instant::now();
    let p = w.terrain.walk_clear("bot2", a, b, ask, WIDE);
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t0 = Instant::now();
    w.terrain.walk_clear("bot2", a, b, ask, WIDE);
    let next_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("clearance {room_ms:.0} ms; a read with its field {first_ms:.0} ms; a read after {next_ms:.3} ms; {p:?}");
}

#[test]
#[ignore = "a time measurement"]
fn walk_field_time_on_made_up_and_real_mapsizes() {
    use std::time::Instant;
    // A single distance field's time on the made-up map (40 x 20 cells) and on a real size (448 x 384 cells of 16).
    // Not run by default; run with --release --ignored to time it.
    let w = reach_world(0.0, None);
    let src = 5 * 40 + 5;
    let t0 = Instant::now();
    let f = w.terrain.walk_field("bot2", src).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "walk_field bot2 on 40 x 20: {ms:.3} ms, cells {}",
        f.dist.len()
    );
    // A real size: 448 x 384 cells of 16 elmos, flat land (all cells pass for a legged class).
    let flat = |_x: usize, _z: usize| (10.0, 10.0, 10.0, 0.05);
    let mut w2 = World::new(60, 60);
    w2.terrain
        .set(terrain_msg(&terrain_line(448, 384, 0.0, flat, None)))
        .unwrap();
    let src2 = 192 * 448 + 224;
    let t0 = Instant::now();
    let f2 = w2.terrain.walk_field("bot2", src2).unwrap();
    let ms2 = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "walk_field bot2 on 448 x 384: {ms2:.2} ms, cells {}",
        f2.dist.len()
    );
    assert!(f.dist.is_empty() || f2.dist.len() == 448 * 384);
}

// ---- arc_clear and arc_site ----

// Cannons of shot speed 900 (30 a frame) and height 10, one with a gravity of its own, one of reach 200, a type whose
// weapon is no cannon, and the Basilica's numbers.
const ARC_DEFS: &str = r#"[{"name":"tcan","weapons":1,"ground_weapons":1,"range":1000,"ground_range":1000,"metal":500,"max_hp":3000,"height":10,"shot_speed":900,"ballistic":true,"shot_gravity":0},
{"name":"tcanown","weapons":1,"ground_weapons":1,"range":1000,"ground_range":1000,"metal":500,"max_hp":3000,"height":10,"shot_speed":900,"ballistic":true,"shot_gravity":130},
{"name":"tshort","weapons":1,"ground_weapons":1,"range":200,"ground_range":200,"metal":500,"max_hp":3000,"height":10,"shot_speed":900,"ballistic":true},
{"name":"tstraight","weapons":1,"ground_weapons":1,"range":1000,"ground_range":1000,"metal":500,"max_hp":3000,"height":10,"shot_speed":900,"ballistic":false},
{"name":"tbrtha","weapons":1,"ground_weapons":1,"range":4650,"ground_range":4650,"metal":4700,"max_hp":4200,"height":88,"shot_speed":900,"ballistic":true}]"#;

/// `runtime` with the cannons' definitions, the map's gravity 100 and the muzzle at the type's full height.
fn arc_runtime() -> Runtime {
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    let line = format!(
        r#"{{"v":1,"type":"state","seq":2,"frame":60,"units":[],"enemies":[],"defs":{}}}"#,
        ARC_DEFS.replace('\n', " ")
    );
    let Msg::State(st) = protocol::parse(&line).expect("a message") else {
        panic!("a state");
    };
    rt.world.update(&st, &[]);
    rt.world.gravity = Some(100.0);
    rt.world
        .type_params
        .insert("bar.arc_muzzle_share".into(), 1.0);
    rt
}

fn set_map(rt: &mut Runtime, cell: impl Fn(usize, usize) -> (f64, f64, f64, f64)) {
    rt.world
        .terrain
        .set(terrain_msg(&terrain_line(40, 20, 0.0, cell, None)))
        .expect("a terrain");
}

/// Ground at 0 but for a wall of `height` across the map at x 304 to 336.
fn wall_map(height: f64) -> impl Fn(usize, usize) -> (f64, f64, f64, f64) {
    move |x, _| {
        let h = if x == 19 || x == 20 { height } else { 0.0 };
        (h, h, h, 0.0)
    }
}

/// Land at 10 with a channel 60 deep at x 320 to 352 (two areas for bot2).
fn channel_map(x: usize, _: usize) -> (f64, f64, f64, f64) {
    let h = if x == 20 || x == 21 { -60.0 } else { 10.0 };
    (h, h, h, 0.0)
}

/// Land at 10 with a ridge of 100 at x 480 to 496.
fn ridge_map(x: usize, _: usize) -> (f64, f64, f64, f64) {
    let h = if x == 30 { 100.0 } else { 10.0 };
    (h, h, h, 0.0)
}

fn arc_clear_of(rt: &Runtime, name: &str, a: (f64, f64), b: (f64, f64)) -> Val {
    q(rt, binding::Q_ARC_CLEAR, &[ty(rt, name), pt(a), pt(b)])
}

/// `arc_site` within 300 of `p`.
fn arc_site_of(
    rt: &Runtime,
    name: &str,
    builder: &str,
    w: (f64, f64),
    p: (f64, f64),
    a: (f64, f64),
) -> Val {
    let r = Val::Num(300_000);
    q(
        rt,
        binding::Q_ARC_SITE,
        &[ty(rt, name), ty(rt, builder), pt(w), pt(p), r, pt(a)],
    )
}

#[test]
fn arc_clear_passes_a_low_wall_and_not_a_high_one() {
    // 640 long, 30 a frame, gravity 100, muzzle 10: the arc passes the middle at about 10.6.
    let mut rt = arc_runtime();
    let (a, b) = ((0.0, 40.0), (640.0, 40.0));
    set_map(&mut rt, wall_map(9.0));
    assert_eq!(arc_clear_of(&rt, "tcan", a, b), Val::Bool(true));
    set_map(&mut rt, wall_map(14.0));
    assert_eq!(arc_clear_of(&rt, "tcan", a, b), Val::Bool(false));
    // a wall of 12 stops the shell at the map's gravity; a weapon of its own gravity, 130, arcs higher (about 12.3)
    set_map(&mut rt, wall_map(12.0));
    assert_eq!(arc_clear_of(&rt, "tcan", a, b), Val::Bool(false));
    assert_eq!(arc_clear_of(&rt, "tcanown", a, b), Val::Bool(true));
    // bar.arc_margin_elmos keeps the ground that far under the arc
    rt.world
        .type_params
        .insert("bar.arc_margin_elmos".into(), 2.0);
    set_map(&mut rt, wall_map(9.0));
    assert_eq!(arc_clear_of(&rt, "tcan", a, b), Val::Bool(false));
    // places less than 16 apart are not tested
    set_map(&mut rt, wall_map(100.0));
    assert_eq!(
        arc_clear_of(&rt, "tcan", (312.0, 40.0), (324.0, 40.0)),
        Val::Bool(true)
    );
}

#[test]
fn the_arc_reads_test_nothing_without_their_facts() {
    let mut rt = arc_runtime();
    let (w, p, a) = ((88.0, 88.0), (408.0, 88.0), (600.0, 88.0));
    let (e0, e1) = ((0.0, 40.0), (640.0, 40.0));
    // no terrain
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(true));
    assert_eq!(arc_site_of(&rt, "tcan", "tbot", w, p, a), Val::None);
    set_map(&mut rt, wall_map(100.0));
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(false));
    // no cannon, and a definition that says nothing of its shot
    assert_eq!(arc_clear_of(&rt, "tstraight", e0, e1), Val::Bool(true));
    assert_eq!(arc_site_of(&rt, "tstraight", "tbot", w, p, a), Val::None);
    assert_eq!(arc_clear_of(&rt, "ttower", e0, e1), Val::Bool(true));
    // no gravity in the hello, a weapon's own notwithstanding
    rt.world.gravity = None;
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(true));
    assert_eq!(arc_clear_of(&rt, "tcanown", e0, e1), Val::Bool(true));
    assert_eq!(arc_site_of(&rt, "tcan", "tbot", w, p, a), Val::None);
    // no place: none
    assert_eq!(
        q(
            &rt,
            binding::Q_ARC_CLEAR,
            &[ty(&rt, "tcan"), Val::None, pt(a)]
        ),
        Val::None
    );
}

#[test]
fn an_older_bridge_sends_no_gravity_and_no_arc_fields() {
    let hello = |extra: &str| {
        let line = format!(r#"{{"v":1,"type":"hello","map_size":[640,320]{extra}}}"#);
        match protocol::parse(&line).expect("a hello") {
            Msg::Hello(h) => h,
            other => panic!("a hello, not {other:?}"),
        }
    };
    assert_eq!(hello("").gravity, None);
    assert_eq!(hello(r#","gravity":100"#).gravity, Some(100.0));
    let mut w = World::new(60, 60);
    w.hello(&hello(r#","gravity":130"#));
    assert_eq!(w.gravity, Some(130.0));
    let rt = arc_runtime();
    let def = |name: &str| {
        rt.world.types[rt.world.type_of_name(name).unwrap()]
            .def
            .clone()
    };
    assert_eq!(
        (def("ttower").ballistic, def("ttower").shot_gravity),
        (false, 0.0)
    );
    assert_eq!(
        (def("tcanown").ballistic, def("tcanown").shot_gravity),
        (true, 130.0)
    );
}

#[test]
fn arc_site_takes_the_nearest_place_the_builder_walks_to_and_the_shell_leaves_from() {
    let mut rt = arc_runtime();
    let (west, east, p, a) = ((88.0, 88.0), (500.0, 88.0), (408.0, 88.0), (600.0, 88.0));
    set_map(&mut rt, channel_map);
    // east of the channel P is free, but a builder in the west cannot walk there
    assert_eq!(
        arc_site_of(&rt, "tcan", "tbot", west, p, a),
        pt((280.0, 88.0))
    );
    assert_eq!(arc_site_of(&rt, "tcan", "tbot", east, p, a), pt(p));
    assert_eq!(arc_site_of(&rt, "tcan", "tplane", west, p, a), pt(p));
    // a builder that does not move, and a target out of the weapon's reach
    assert_eq!(arc_site_of(&rt, "tcan", "tfac", west, p, a), Val::None);
    assert_eq!(arc_site_of(&rt, "tshort", "tbot", west, p, a), Val::None);
    // P in the water: the nearest dry place (of two as near, the earlier column)
    assert_eq!(
        arc_site_of(&rt, "tcan", "tplane", west, (328.0, 88.0), a),
        pt((264.0, 88.0))
    );
    // behind a ridge the shell does not pass: the nearest place it passes from is past the ridge
    set_map(&mut rt, ridge_map);
    assert_eq!(arc_clear_of(&rt, "tcan", p, a), Val::Bool(false));
    assert_eq!(
        arc_site_of(&rt, "tcan", "tplane", west, p, a),
        pt((536.0, 88.0))
    );
    assert_eq!(arc_clear_of(&rt, "tcan", (536.0, 88.0), a), Val::Bool(true));
}

#[test]
fn the_arc_answers_are_kept_until_the_terrain_changes() {
    let mut rt = arc_runtime();
    let (e0, e1) = ((0.0, 40.0), (640.0, 40.0));
    let (w, p, a) = ((88.0, 88.0), (408.0, 88.0), (600.0, 88.0));
    set_map(&mut rt, wall_map(14.0));
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(false));
    // the grid changed behind the cache's back: the kept answer
    let flat = terrain_msg(&terrain_line(40, 20, 0.0, wall_map(0.0), None));
    rt.world.terrain.grid = Some(std::sync::Arc::new(flat.clone()));
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(false));
    rt.world.terrain.set(flat).expect("a terrain");
    assert_eq!(arc_clear_of(&rt, "tcan", e0, e1), Val::Bool(true));
    set_map(&mut rt, channel_map);
    assert_eq!(arc_site_of(&rt, "tcan", "tplane", w, p, a), pt(p));
    let ridge = terrain_msg(&terrain_line(40, 20, 0.0, ridge_map, None));
    rt.world.terrain.grid = Some(std::sync::Arc::new(ridge.clone()));
    assert_eq!(arc_site_of(&rt, "tcan", "tplane", w, p, a), pt(p));
    rt.world.terrain.set(ridge).expect("a terrain");
    assert_eq!(
        arc_site_of(&rt, "tcan", "tplane", w, p, a),
        pt((536.0, 88.0))
    );
}

#[test]
fn arc_clear_of_the_lab_runs_two_pairs_over_a_ridge() {
    // A made-up map with one ridge of 220 across it (x 3584 to 3712), and the Basilica's numbers. The ridge stands above
    // the straight line from the muzzle to the target from both places. From 2,000 elmos before it the low arc is high
    // enough by the ridge; from 400 elmos before it the arc has not risen that far yet.
    let v: serde_json::Value =
        serde_json::from_str(include_str!("testdata/arc_ridge_heights.json")).expect("json");
    let (nx, nz) = (384usize, 64usize);
    let mut h = vec![0f32; nx * nz];
    for c in v["h"].as_array().expect("cells") {
        h[c[0].as_u64().expect("a cell") as usize] = c[1].as_f64().expect("a height") as f32;
    }
    let mut rt = arc_runtime();
    rt.world.type_params.remove("bar.arc_muzzle_share");
    rt.world
        .terrain
        .set(TerrainMsg {
            frame: 30,
            cell: 16,
            nx,
            nz,
            water_damage: 0.0,
            lo: h.clone(),
            hi: h.clone(),
            slope: vec![0.0; nx * nz],
            block: Vec::new(),
            classes: Default::default(),
            ms: 0.0,
            h,
        })
        .expect("a terrain");
    assert_eq!(
        arc_clear_of(&rt, "tbrtha", (3200.0, 512.0), (5600.0, 512.0)),
        Val::Bool(false)
    );
    assert_eq!(
        arc_clear_of(&rt, "tbrtha", (1600.0, 512.0), (5600.0, 512.0)),
        Val::Bool(true)
    );
}

// ---------------------------------------------------------------- the maps kept, and our units near a place

#[test]
fn walk_fields_of_twenty_places_asked_in_turn_are_made_once() {
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let w = walled(&wall);
    let made = || {
        w.terrain
            .walks_made
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    for _ in 0..3 {
        for k in 0..20 {
            w.terrain.walk_field("bot2", 10 * 60 + k).expect("a field");
        }
    }
    assert_eq!(made(), 20, "kept through the rounds, not made again");
    // threads that want the same new field at once: one makes it, the others wait for it
    let at_once = std::sync::Barrier::new(8);
    let fields: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    at_once.wait();
                    w.terrain.walk_field("bot2", 40 * 60 + 5).expect("a field")
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(made(), 21);
    assert!(fields.iter().all(|f| std::sync::Arc::ptr_eq(f, &fields[0])));
}

#[test]
fn own_within_gives_the_units_of_a_search_through_all_in_the_same_order() {
    let mut rt = runtime("[bar]\nthink_s = 1\n");
    // a made-up crowd of every kind of ours, over several cells of the grid and a few left of the map's edge
    let mut seed = 12345_i64;
    let mut draw = |n: i64| {
        seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
        (seed / 65_536) % n
    };
    let defs = ["tbot", "tbot5", "tsmall", "tplane", "ttower", "tfac"];
    let units: Vec<String> = (1..=90)
        .map(|i| {
            let (x, z) = (draw(3000) - 100, draw(3000) - 100);
            unit(100 - i, defs[draw(6) as usize], x, z)
        })
        .collect();
    rt.world.update(&msg(60, &units, ""), &[]);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let classes: Vec<_> = enums
        .by_class
        .iter()
        .map(|(c, v)| (*c, v.clone()))
        .collect();
    // (a `point` value holds no negative coordinate)
    let spots: Vec<(i64, i64)> = (0..60).map(|_| (draw(3200), draw(3200))).collect();
    let radii: Vec<i64> = (0..60).map(|_| draw(1500) * 1000).collect();
    let every: Vec<(i64, i64, i64)> = rt.world.units.values().map(|u| (u.id, u.x, u.z)).collect();
    let mut found = 0;
    for (i, &p) in spots.iter().enumerate() {
        // a radius drawn, one with a unit exactly on the edge, one just short of it, none, and the whole map
        let (_, x, z) = every[i % every.len()];
        let edge = crate::world::dist_milli(p, (x, z));
        for r in [radii[i], edge, edge - 1, 0, 9_000_000] {
            for (class, v) in &classes {
                let Val::Set(all) = q(&rt, binding::Q_OWN, std::slice::from_ref(v)) else {
                    panic!("a set")
                };
                let brute: Vec<Val> = all
                    .iter()
                    .filter(|u| {
                        let Val::Ent(_, id) = u else { panic!("a unit") };
                        let u = &rt.world.units[id];
                        crate::world::dist_milli(p, (u.x, u.z)) <= r
                    })
                    .cloned()
                    .collect();
                let Val::Set(near) = q(
                    &rt,
                    binding::Q_OWN_WITHIN,
                    &[v.clone(), binding::point(p), Val::Num(r)],
                ) else {
                    panic!("a set")
                };
                assert_eq!(
                    near.iter().cloned().collect::<Vec<_>>(),
                    brute,
                    "{class:?} within {r} of {p:?}"
                );
                found += brute.len();
            }
        }
    }
    assert!(found > 1000, "{found}");
}

#[test]
fn only_the_forms_that_wanted_a_way_map_are_evaluated_again() {
    // Three rules ask for a way round the wall (two to one goal through one kept query, one to another), a fourth asks
    // for none.
    let text = "query way_a(U: own_unit): point kept = walk_clear(type_of(U), pos(U), my_start(self), bar.t_c_elmos, bar.t_l_elmos, bar.t_h_elmos)\n\
                rule a_goes \"one goal\"\n  scope    any\n  do       move_to(unit: U, to: way_a(U)) for U in own(combat)\n  priority P2\n\n\
                rule b_goes \"another goal\"\n  scope    any\n  do       fight_to(unit: U, to: walk_clear(type_of(U), pos(U), toward(my_start(self), map_size(), bar.t_off_elmos), bar.t_c_elmos, bar.t_l_elmos, bar.t_h_elmos)) for U in own(combat)\n  priority P2\n\n\
                rule c_goes \"no way asked\"\n  scope    any\n  do       move_to(unit: C, to: my_start(self)) for C in own(constructor)\n  priority P2\n\n\
                rule d_goes \"the first goal, as kept\"\n  scope    any\n  do       fight_to(unit: U, to: way_a(U)) for U in own(combat)\n  priority P2\n";
    let params =
        "[bar]\nthink_s = 1\nt_c_elmos = 150\nt_l_elmos = 0\nt_h_elmos = 0\nt_off_elmos = 160\n";
    let wall = |x: usize, z: usize| x == 30 && z <= 29;
    let run = |threads: usize| {
        let sources = vec![Source {
            path: "t.tacl".into(),
            text: text.into(),
            first_line: 1,
        }];
        let loaded =
            runtime::load_sources(sources, params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        assert!(
            loaded.program.not_executable.is_empty(),
            "{:?}",
            loaded.program.not_executable
        );
        let mut rt = Runtime::new(loaded).expect("a runtime");
        rt.world.map = (960, 960);
        rt.world.start = (776, 232);
        rt.world.terrain = walled(&wall).terrain;
        rt.decide_threads = threads;
        let units = [
            unit(5, "tbot", 88, 88),
            unit(6, "tbot5", 200, 232),
            unit(7, "tbot5", 200, 300),
        ];
        let thinks: Vec<_> = (1..=3)
            .map(|s| {
                let orders = rt.think(&msg(30 * s, &units, "")).orders;
                (orders, rt.decide_way_forms)
            })
            .collect();
        (thinks, rt.decide_parallel_phases, rt.decide_again_phases)
    };
    let (one, _, _) = run(1);
    let (four, parallel, again) = run(4);
    assert!(!one[0].0.is_empty(), "the rules give orders");
    for (i, (a, b)) in one.iter().zip(&four).enumerate() {
        assert_eq!(a.0, b.0, "think {i}: the orders of one thread");
    }
    assert_eq!((parallel, again), (3, 0), "no phase evaluated again whole");
    // think 1: a, b and d want a map (d by the query a may have computed for it), c does not; think 2: only b, whose
    // map the think before could not make; think 3: every map is there
    let way_forms: Vec<u64> = four.iter().map(|t| t.1).collect();
    assert_eq!(way_forms, vec![3, 4, 4]);
}
