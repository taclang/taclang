// SPDX-License-Identifier: MIT OR Apache-2.0
//! Two reads:
//! - `factory_slot(T, P)`: the place fx_place would give, so the texts place the defences beside the real frame;
//! - `seen_age_s(P)`: the host's seen age of a point over our sight (buildings' sight counts: armed units are not the
//!   only eyes), off unless `host.seen_cell_elmos` is above 0.
//!
//! The place a build order gets is `order_of`'s (the same `fx_place`).

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, State, TerrainMsg};
use crate::runtime::{self, Runtime};

// A Pawn (sight 400), a solar collector (a building, sight 200), the vehicle plant (a factory), the bot lab (a factory)
// and the extractor.
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armsolar","metal":155,"max_hp":500,"sight":200},
{"name":"armvp","factory":true,"builder":true,"metal":620,"max_hp":3000,"sight":300},
{"name":"armlab","factory":true,"builder":true,"metal":600,"max_hp":3000,"sight":300},
{"name":"armmex","extractor":true,"metal":50,"max_hp":300,"sight":100}]"#;

fn own(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
    )
}

fn full(frame: i64, units: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":{}}}"#,
        frame / 30,
        units.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A runtime on texts that read both queries (so the binding declares them), with the parameters' extra lines.
fn rt(params: &str) -> Runtime {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_age(P: point): s = seen_age_s(P)\nquery t_slot(T: unit_type, P: point): point = factory_slot(T, P)\n";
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
        &format!("[bar]\nthink_s = 1\n{params}"),
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.map = (6144, 4096);
    rt
}

fn ask(rt: &Runtime, id: u16, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    ctx.query(id, args).unwrap()
}

fn p(x: i64, z: i64) -> Val {
    binding::point((x, z))
}

fn secs(s: i64) -> Val {
    Val::Num(s * 1000)
}

#[test]
fn the_seen_age_counts_from_the_last_second_a_unit_or_a_building_saw_the_place() {
    let mut rt = rt("[host]\nseen_cell_elmos = 100\n");
    // 0:01 the Pawn at (1500, 1500) and a solar at (3000, 1000); 0:10 the Pawn has walked to (3500, 3000)
    rt.think(&full(
        30,
        &[own(5, "armpw", 1500, 1500), own(6, "armsolar", 3000, 1000)],
    ));
    rt.think(&full(
        300,
        &[own(5, "armpw", 3500, 3000), own(6, "armsolar", 3000, 1000)],
    ));
    assert_eq!(rt.faults, 0);
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(1500, 1500)]),
        secs(9),
        "seen at 0:01, now 0:10"
    );
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(1800, 1500)]),
        secs(9),
        "within the Pawn's 400"
    );
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(3500, 3000)]),
        secs(0),
        "seen now"
    );
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(3000, 1100)]),
        secs(0),
        "a building's sight counts"
    );
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(100, 100)]),
        Val::None,
        "never seen"
    );
    assert_eq!(
        ask(&rt, binding::Q_SEEN_AGE_S, &[p(9000, 100)]),
        Val::None,
        "off the map"
    );
    assert_eq!(ask(&rt, binding::Q_SEEN_AGE_S, &[Val::None]), Val::None);
}

#[test]
fn without_its_cell_the_seen_age_is_none_and_keeps_nothing() {
    let mut rt = rt("");
    rt.think(&full(30, &[own(5, "armpw", 1500, 1500)]));
    assert_eq!(ask(&rt, binding::Q_SEEN_AGE_S, &[p(1500, 1500)]), Val::None);
    assert!(rt.world.seen.at.is_empty());
}

#[test]
fn sonar_age_counts_wet_cells_only() {
    // sonar_age_s(P): wet cells within a finished unit's sonar range count; dry ones do not, a unit without sonar
    // counts nothing, and with host.seen_cell_elmos 0 both arrays stay empty. The map 6144 x 4096 with a seen grid of
    // 100 elmos (62 x 41), and terrain of 100-elmo cells: dry (5 above water) for x cells 0-14, wet (10 under) from
    // cell 15 on. A sonar unit (sonar 400, no sight) stands at (1600, 1500), at the shore.
    let defs = r#"[{"name":"tsonar","speed":50,"weapons":1,"ground_weapons":1,"range":400,"ground_range":0,"water_range":400,"sight":0,"sonar":400,"metal":200,"max_hp":800},
{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400}]"#;
    let state = |frame: i64, units: &[String]| -> State {
        let line = format!(
            r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":{}}}"#,
            frame / 30,
            units.join(","),
            defs
        );
        match protocol::parse(&line).expect("a message") {
            Msg::State(st) => *st,
            other => panic!("a state, not {other:?}"),
        }
    };
    let terrain = || {
        let (nx, nz) = (62usize, 41usize);
        let mut h = vec![0f32; nx * nz];
        for z in 0..nz {
            for x in 0..nx {
                h[z * nx + x] = if x < 15 { 5.0 } else { -10.0 };
            }
        }
        TerrainMsg {
            frame: 30,
            cell: 100,
            nx,
            nz,
            water_damage: 0.0,
            lo: h.clone(),
            hi: h.clone(),
            h,
            slope: vec![0.0; nx * nz],
            block: Vec::new(),
            classes: std::collections::BTreeMap::new(),
            ms: 0.0,
        }
    };
    let mut s1 = rt("[host]\nseen_cell_elmos = 100\n");
    s1.world.terrain.set(terrain()).unwrap();
    s1.think(&state(30, &[own(5, "tsonar", 1600, 1500)]));
    assert_eq!(s1.faults, 0);
    // Wet cells within 400 of the unit (its cell (15,15)'s centre (1550,1550) among them): age 0.
    assert_eq!(
        ask(&s1, binding::Q_SONAR_AGE_S, &[p(1700, 1500)]),
        secs(0),
        "wet, within sonar"
    );
    assert_eq!(ask(&s1, binding::Q_SONAR_AGE_S, &[p(1600, 1500)]), secs(0));
    // Dry cells within 400 (centre (1450,1550), cell 14): none.
    assert_eq!(
        ask(&s1, binding::Q_SONAR_AGE_S, &[p(1400, 1500)]),
        Val::None,
        "dry: no sonar age"
    );
    assert_eq!(
        ask(&s1, binding::Q_SONAR_AGE_S, &[p(100, 100)]),
        Val::None,
        "never in sonar range"
    );
    assert_eq!(ask(&s1, binding::Q_SONAR_AGE_S, &[Val::None]), Val::None);
    // A unit without sonar (the Pawn, sight only) changes nothing in sonar_at.
    let mut rt2 = rt("[host]\nseen_cell_elmos = 100\n");
    rt2.world.terrain.set(terrain()).unwrap();
    rt2.think(&state(30, &[own(5, "armpw", 1600, 1500)]));
    assert!(
        rt2.world.seen.sonar_at.iter().all(|c| c.is_none()),
        "no sonar: nothing kept"
    );
    assert_eq!(
        ask(&rt2, binding::Q_SONAR_AGE_S, &[p(1700, 1500)]),
        Val::None
    );
    // seen_cell_elmos 0 leaves both arrays empty.
    let mut rt3 = rt("");
    rt3.world.terrain.set(terrain()).unwrap();
    rt3.think(&state(30, &[own(5, "tsonar", 1600, 1500)]));
    assert!(rt3.world.seen.at.is_empty() && rt3.world.seen.sonar_at.is_empty());
    assert_eq!(
        ask(&rt3, binding::Q_SONAR_AGE_S, &[p(1700, 1500)]),
        Val::None
    );
}

#[test]
fn the_factory_slot_is_the_place_a_build_order_gets() {
    let fx = "fx_size_armvp = 96\nfx_size_armlab = 96\nfx_lane_elmos = 160\nfx_side_elmos = 48\nfx_slot_elmos = 220\n";
    let mut on = rt(fx);
    on.think(&full(30, &[own(7, "armvp", 1168, 3440)]));
    let ty = |r: &Runtime, n: &str| r.world.type_of_name(n).expect(n);
    let tv = |r: &Runtime, n: &str| Val::Ent(binding::TYPE, ty(r, n) as i64);
    // a solar asked in the plant's exit lane (it faces east, toward the centre) moves out of it, as fx_place moves
    // the build order
    let solar = ty(&on, "armsolar");
    let moved = crate::factory::fx_place(&on.world, solar, (1300, 3440));
    assert_ne!(moved, (1300, 3440));
    assert_eq!(
        ask(
            &on,
            binding::Q_FACTORY_SLOT,
            &[tv(&on, "armsolar"), p(1300, 3440)]
        ),
        binding::point(moved)
    );
    // a new factory in front of the exit: its own slot across the facing
    let lab = crate::factory::fx_place(&on.world, ty(&on, "armlab"), (1304, 3448));
    assert_eq!(lab.0, 1304);
    assert!((lab.1 - 3448).abs() >= 220);
    assert_eq!(
        ask(
            &on,
            binding::Q_FACTORY_SLOT,
            &[tv(&on, "armlab"), p(1304, 3448)]
        ),
        binding::point(lab)
    );
    // an extractor stays on its spot, a mobile unit has no slot, a point that is none gives none
    assert_eq!(
        ask(
            &on,
            binding::Q_FACTORY_SLOT,
            &[tv(&on, "armmex"), p(1300, 3440)]
        ),
        p(1300, 3440)
    );
    assert_eq!(
        ask(
            &on,
            binding::Q_FACTORY_SLOT,
            &[tv(&on, "armpw"), p(1300, 3440)]
        ),
        p(1300, 3440)
    );
    assert_eq!(
        ask(
            &on,
            binding::Q_FACTORY_SLOT,
            &[tv(&on, "armsolar"), Val::None]
        ),
        Val::None
    );
}
