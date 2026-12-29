// SPDX-License-Identifier: MIT OR Apache-2.0
//! Threat-costed paths: `threat_path_step` on hand-made states.

use taclang::compile::{Host, Val, TIER_KIND};

use crate::binding::{self, point, xz, Ctx, Enums};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

const TEXT: &str = "query way(A: point, B: point, D: elmos, X: 1, W: 1, S: elmos): point =\n    threat_path_step(A, B, D, X, W, S, remembered)\n\n\
rule nothing \"orders nothing\"\n  scope    any\n  do       stop(unit: F) for F in own(factory)\n  priority P4\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370},
{"name":"armllt","speed":0,"weapons":1,"ground_weapons":1,"range":430,"ground_range":430,"air_range":0,"dps":100,"metal":85,"max_hp":700},
{"name":"armcom","speed":37,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"dps":400,"metal":1200,"max_hp":3700,"commander":true,"builder":true}]"#;

/// The text with `[host]` lines; our start at (500, 2000) on a 6,144 by 4,096 map.
fn path_runtime(tag: &str, host: &str) -> Runtime {
    let dir = std::env::temp_dir().join(format!("taclang_bar_paths_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    std::fs::write(dir.join("paths.tacl"), TEXT).expect("the text");
    let p = dir.join("params.toml");
    std::fs::write(&p, format!("[bar]\nthink_s = 1\n\n[host]\n{host}")).expect("the parameters");
    let loaded = runtime::load(&dir, &p);
    std::fs::remove_dir_all(&dir).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    assert!(
        loaded.warnings.iter().all(|w| !w.contains("paths.tacl")),
        "{:?}",
        loaded.warnings
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 2000);
    rt.world.map = (6144, 4096);
    rt
}

fn foe(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(r#"{{"id":{id},"def":"{def}","team":1,"x":{x},"z":{z},"vx":0,"vz":0}}"#)
}

fn state(seq: i64, enemies: &[String]) -> State {
    let us = r#"{"id":9,"def":"armpw","x":500,"z":2000,"hp":370,"max_hp":370,"build":1,"queue":0,"pending":0,"idle":true,"building":-1}"#;
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{us}],"enemies":[{}],"defs":{},"events":[]}}"#,
        seq * 30,
        enemies.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// The text's `way` (distances and numbers in plain units: the host's thousandths are made here).
fn way(
    rt: &Runtime,
    a: (i64, i64),
    b: (i64, i64),
    ahead: i64,
    ban: f64,
    weight: f64,
    slack: i64,
) -> Option<(i64, i64)> {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let args = [
        point(a),
        point(b),
        Val::Num(ahead * 1000),
        Val::Num((ban * 1000.0).round() as i64),
        Val::Num((weight * 1000.0).round() as i64),
        Val::Num(slack * 1000),
    ];
    let v = rt.program.defines["way"]
        .call(&ctx, &args)
        .unwrap_or_else(|f| panic!("way: {f:?}"));
    // the text's query is the host's
    let direct = ctx
        .query(
            binding::Q_THREAT_PATH_STEP,
            &[args.to_vec(), vec![Val::Ent(TIER_KIND, 1)]].concat(),
        )
        .unwrap();
    assert_eq!(v, direct);
    match v {
        Val::None => None,
        other => Some(xz(&other).expect("a point")),
    }
}

fn dist(a: (i64, i64), b: (i64, i64)) -> f64 {
    (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
}

const A: (i64, i64) = (500, 2000);
const B: (i64, i64) = (5500, 2000);
const TOWER: (i64, i64) = (3000, 2000);

#[test]
fn with_no_threat_the_way_runs_straight_along_the_cells_and_ends_at_the_goal() {
    let mut rt = path_runtime("open", "");
    rt.think(&state(1, &[]));
    // from (500, 2000) to the next cell's centre (544, 2016), then along the row of cells: 300 along is (797, 2016)
    assert_eq!(way(&rt, A, B, 300, 1000.0, 1.0, 0), Some((797, 2016)));
    // the goal itself where the way is shorter than the distance
    assert_eq!(way(&rt, A, B, 9000, 1000.0, 1.0, 0), Some(B));
    // a distance of 0: the way's second point
    assert_eq!(way(&rt, A, B, 0, 1000.0, 1.0, 0), Some((544, 2016)));
    // the same cell: the goal
    assert_eq!(
        way(&rt, A, (520, 2010), 300, 1000.0, 1.0, 0),
        Some((520, 2010))
    );
}

#[test]
fn the_way_bends_round_a_tower_by_its_weight_and_runs_through_it_at_weight_0() {
    let mut rt = path_runtime("tower", "");
    rt.think(&state(1, &[foe(50, "armllt", TOWER.0, TOWER.1)]));
    // every point of the way from 2,000 to 3,000 along lies outside the tower's reach (430, slack 64)
    for d in (2000..=3000).step_by(100) {
        let p = way(&rt, A, B, d, -1.0, 1.0, 64).expect("a way");
        assert!(dist(p, TOWER) > 480.0, "{d}: {p:?}");
    }
    // the detour is long: 2,500 along has not passed the tower
    let p = way(&rt, A, B, 2500, -1.0, 1.0, 64).unwrap();
    assert!(p.0 < 3000, "{p:?}");
    // at weight 0 the threat costs nothing: straight through the tower
    assert_eq!(way(&rt, A, B, 2500, -1.0, 0.0, 64), Some((2997, 2016)));
    // with a small weight a detour costs more than the threat: straight through as well
    assert_eq!(way(&rt, A, B, 2500, -1.0, 0.0001, 64), Some((2997, 2016)));
}

#[test]
fn a_ban_closes_the_cells_above_it_and_a_closed_wall_leaves_no_way() {
    let mut rt = path_runtime("ban", "");
    // a wall of towers across the map at x 3,000 (every 600 in z: the reaches overlap)
    let wall: Vec<String> = (0..7)
        .map(|k| foe(50 + k, "armllt", 3000, 200 + 600 * k))
        .collect();
    rt.think(&state(1, &wall));
    // the tower's threat is sqrt(100 x 700) = 264.6 (two overlapping: 529.2): a ban of 100 closes the wall, so no way
    assert_eq!(way(&rt, A, B, 2500, 100.0, 1.0, 0), None);
    // a ban above every cell opens it again; a ban below 0 closes nothing
    assert!(way(&rt, A, B, 2500, 600.0, 1.0, 0).is_some());
    assert!(way(&rt, A, B, 2500, -1.0, 1.0, 0).is_some());
    // one tower (a new player: the wall would be remembered): the closed cells are walked round (every point outside
    // its reach) ...
    let mut rt = path_runtime("ban1", "");
    rt.think(&state(1, &[foe(50, "armllt", TOWER.0, TOWER.1)]));
    for d in (2000..=3000).step_by(250) {
        let p = way(&rt, A, B, d, 100.0, 0.0, 0).expect("a way");
        assert!(dist(p, TOWER) > 420.0, "{d}: {p:?}");
    }
    // ... and a goal inside the closed cells is reached only where the ban lets the way in: the goal's own cell is
    // never closed, the cells round it are
    assert_eq!(way(&rt, A, TOWER, 9000, 100.0, 1.0, 0), None);
    assert_eq!(way(&rt, A, TOWER, 9000, 300.0, 1.0, 0), Some(TOWER));
}

#[test]
fn a_commander_counts_by_host_path_comm_share() {
    let mut whole = path_runtime("comm1", "");
    let mut light = path_runtime("comm0", "path_comm_share = 0.003\n");
    let st = state(1, &[foe(60, "armcom", TOWER.0, TOWER.1)]);
    whole.think(&st);
    light.think(&st);
    // whole: sqrt(400 x 3700) = 1,216.6 a cell, a long detour; at 0.003 (3.65 a cell at weight 0.05: 0.18) straight
    let p = way(&whole, A, B, 2500, -1.0, 0.05, 64).unwrap();
    assert!(dist(p, TOWER) > 350.0, "{p:?}");
    assert_eq!(way(&light, A, B, 2500, -1.0, 0.05, 64), Some((2997, 2016)));
}

#[test]
fn the_cell_size_is_a_host_parameter_and_no_map_gives_no_way() {
    let mut rt = path_runtime("cell", "path_cell_elmos = 128\n");
    rt.think(&state(1, &[]));
    // the first cell centre after (500, 2000) on a 128 grid: (576, 1984); 300 along runs on along z 1984
    assert_eq!(way(&rt, A, B, 300, 1000.0, 1.0, 0), Some((798, 1984)));
    rt.world.map = (0, 0);
    assert_eq!(way(&rt, A, B, 300, 1000.0, 1.0, 0), None);
}
