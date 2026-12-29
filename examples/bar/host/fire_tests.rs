// SPDX-License-Identifier: MIT OR Apache-2.0
//! Fire we cannot answer and the aimed kill: where an enemy shot came from (`shot_from`), the health our units lost
//! near a place to fire they could not answer (`blind_fire_near`), and a building killed by our fire while it was a
//! radar blip, forgotten.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::World;

// Our Shellshocker (range 710) and Pawn (range 180), the enemy's Overwatch (a tower: no speed, range 620), Hound and
// Solar Collector (a building without weapons).
const DEFS: &str = r#"[{"name":"armart","speed":45,"weapons":1,"ground_weapons":1,"range":710,"ground_range":710,"dps":60,"metal":135,"max_hp":600,"sight":400},
{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armhlt","weapons":1,"ground_weapons":1,"range":620,"ground_range":620,"dps":150,"metal":480,"max_hp":2400,"sight":500},
{"name":"armfido","speed":50,"weapons":1,"ground_weapons":1,"range":650,"ground_range":650,"dps":70,"metal":220,"max_hp":1000,"sight":500},
{"name":"armsolar","metal":155,"max_hp":500,"sight":200}]"#;

fn unit(id: i64, def: &str, x: i64, z: i64, wtarget: Option<i64>) -> String {
    let aim = wtarget.map_or(String::new(), |t| {
        format!(r#","wtarget":{t},"wtarget_set":false"#)
    });
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1{aim}}}"#
    )
}

fn msg(kind: &str, seq: i64, frame: i64, units: &[String], enemies: &str, extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"{kind}","seq":{seq},"frame":{frame},"units":[{}],"enemies":{enemies},"defs":{}{extra}}}"#,
        units.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) | Msg::Micro(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn remembered(w: &World) -> Vec<i64> {
    w.enemies_at(false).map(|m| m.id).collect()
}

/// A Solar Collector (10) seen at (2000, 2000) at frame 30, then a radar blip of it at frame 60; our Shellshocker 900
/// away at (2000, 2900), far beyond host.building_check_elmos (250) and its sight (400). The aim is given at `aim_frame`
/// in a micro state (none: no aim); then a full state at frame 90 that does not report it.
fn solar_case(aim_frame: Option<i64>) -> World {
    let mut w = World::new(60, 60);
    w.until_seen_gone = true;
    w.unit_until_seen_gone = true;
    let ours = |aim: Option<i64>| vec![unit(5, "armart", 2000, 2900, aim)];
    let seen = r#"[{"id":10,"def":"armsolar","team":1,"x":2000,"z":2000}]"#;
    let blip = r#"[{"id":10,"team":1,"x":2000,"z":2000}]"#;
    w.update(&msg("state", 1, 30, &ours(None), seen, ""), &[]);
    if let Some(f) = aim_frame.filter(|f| *f < 60) {
        w.update_micro(&msg("micro", 1, f, &ours(Some(10)), "[]", ""));
    }
    w.update(&msg("state", 2, 60, &ours(None), blip, ""), &[]);
    if let Some(f) = aim_frame.filter(|f| *f >= 60) {
        w.update_micro(&msg("micro", 2, f, &ours(Some(10)), "[]", ""));
    }
    w.update(&msg("state", 3, 90, &ours(None), "[]", ""), &[]);
    w
}

#[test]
fn a_building_our_fire_aimed_at_after_its_last_report_is_forgotten_when_it_drops_out() {
    // A building shelled as a radar blip and killed outside our sight: the bridge reports an enemy destroyed only in our
    // sight, and none of ours came within 250 of its place, so without the aimed kill the memory would keep it and the
    // model would believe it alive. The aimed kill forgets it.
    let w = solar_case(Some(63));
    assert!(
        remembered(&w).is_empty(),
        "aimed at after its last report, then gone from the report"
    );
    assert!(!w.identified.contains_key(&10));
    // Not aimed at: kept (it may only have left our radar).
    assert_eq!(remembered(&solar_case(None)), [10]);
    // Aimed at only before its last report (frame 45 < 60): kept; the aim does not date its death.
    assert_eq!(remembered(&solar_case(Some(45))), [10]);
}

#[test]
fn an_armed_building_aimed_at_stays_remembered_until_its_place_is_seen() {
    // A tower leaves the radar report also when our radar there goes, so it must not be forgotten as killed.
    let mut w = World::new(60, 60);
    w.until_seen_gone = true;
    w.unit_until_seen_gone = true;
    let ours = |aim: Option<i64>| vec![unit(5, "armart", 2000, 2900, aim)];
    let seen = r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000}]"#;
    let blip = r#"[{"id":10,"team":1,"x":2000,"z":2000}]"#;
    w.update(&msg("state", 1, 30, &ours(None), seen, ""), &[]);
    w.update(&msg("state", 2, 60, &ours(None), blip, ""), &[]);
    w.update_micro(&msg("micro", 2, 63, &ours(Some(10)), "[]", ""));
    w.update(&msg("state", 3, 90, &ours(None), "[]", ""), &[]);
    assert_eq!(remembered(&w), [10], "an armed building stays remembered");
}

#[test]
fn an_aimed_building_still_reported_stays_and_mobile_units_follow_their_own_memory() {
    let mut w = World::new(60, 60);
    w.until_seen_gone = true;
    w.unit_until_seen_gone = true;
    let ours = |aim: Option<i64>| vec![unit(5, "armart", 2000, 2900, aim)];
    let both = r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000},{"id":11,"def":"armfido","team":1,"x":2600,"z":2300}]"#;
    w.update(&msg("state", 1, 30, &ours(None), both, ""), &[]);
    w.update_micro(&msg("micro", 1, 33, &ours(Some(10)), "[]", ""));
    w.update_micro(&msg("micro", 2, 36, &ours(Some(11)), "[]", ""));
    // Still reported at frame 60: both stay.
    w.update(&msg("state", 2, 60, &ours(None), both, ""), &[]);
    assert_eq!(remembered(&w), [10, 11]);
    // The Hound, aimed at and then not reported, is a mobile unit: it stays at its last place until that place is seen
    // (it may have walked off); the aimed kill reads buildings only.
    w.update_micro(&msg("micro", 3, 63, &ours(Some(11)), "[]", ""));
    let tower = r#"[{"id":10,"team":1,"x":2000,"z":2000}]"#;
    w.update(&msg("state", 3, 90, &ours(None), tower, ""), &[]);
    assert_eq!(remembered(&w), [10, 11]);
}

#[test]
fn a_shot_seen_near_a_place_is_followed_back_along_its_velocity() {
    let mut w = World::new(60, 60);
    w.map = (6144, 4096);
    let ours = vec![unit(5, "armpw", 1000, 1100, None)];
    // A shell at (1000, 1000) flying south (vz 300), a beam beside it (no direction kept), a later shell far away.
    let p1 = r#","projectiles":[{"id":7,"x":1000,"z":1000,"vx":0,"vz":300,"speed":300,"tracks":false,"beam":false,"aoe":10},{"id":8,"x":1010,"z":1050,"vx":500,"vz":0,"speed":500,"tracks":false,"beam":true,"aoe":0}]"#;
    w.update_micro(&msg("micro", 1, 33, &ours, "[]", p1));
    assert_eq!(w.shot_from((1000, 1100), 250_000, 500.0), Some((1000, 500)));
    // Followed back past the map's edge: within the map.
    assert_eq!(w.shot_from((1000, 1100), 250_000, 5000.0), Some((1000, 0)));
    // Nothing within the distance: none.
    assert_eq!(w.shot_from((3000, 3000), 250_000, 500.0), None);
    // The latest sighting wins: a shell from the east at frame 36.
    let p2 = r#","projectiles":[{"id":9,"x":1100,"z":1100,"vx":-400,"vz":0,"speed":400,"tracks":false,"beam":false,"aoe":10}]"#;
    w.update_micro(&msg("micro", 2, 36, &ours, "[]", p2));
    assert_eq!(
        w.shot_from((1000, 1100), 250_000, 800.0),
        Some((1900, 1100))
    );
    // Kept bar.sf_keep_tenths (default 20: 60 frames), then gone.
    w.update_micro(&msg("micro", 3, 120, &ours, "[]", ""));
    assert_eq!(w.shot_from((1000, 1100), 250_000, 500.0), None);
}

#[test]
fn the_fire_our_units_cannot_answer_is_summed_near_a_place() {
    let mut w = World::new(60, 60);
    let ours = vec![
        unit(5, "armpw", 1000, 1000, None),
        unit(6, "armpw", 1200, 1000, None),
        unit(7, "armpw", 3000, 1000, None),
    ];
    let hound = r#"[{"id":11,"def":"armfido","team":1,"x":1000,"z":1500}]"#;
    // Pawn 5: hit by an unseen shooter (60); Pawn 6: by the Hound 500 away, beyond its reach of 180 (40); Pawn 7: by
    // the Hound standing 100 from it, within its reach (30: answerable, not counted).
    let hits = r#","hits":[{"unit":5,"damage":60,"frame":29},{"unit":6,"damage":40,"frame":29,"attacker":11,"attacker_def":"armfido","ax":1200,"az":1500},{"unit":7,"damage":30,"frame":29,"attacker":11,"attacker_def":"armfido","ax":3000,"az":1100}]"#;
    w.update(&msg("state", 1, 30, &ours, hound, hits), &[]);
    assert_eq!(w.blind_fire_near((1100, 1000), 300_000, 10.0), 100.0);
    assert_eq!(w.blind_fire_near((1000, 1000), 50_000, 10.0), 60.0);
    assert_eq!(w.blind_fire_near((3000, 1000), 300_000, 10.0), 0.0);
    // 20 s later: outside a 10-s window, inside a 30-s one; after bar.bf_keep_s (60) dropped.
    w.update(&msg("state", 2, 630, &ours, hound, ""), &[]);
    assert_eq!(w.blind_fire_near((1100, 1000), 300_000, 10.0), 0.0);
    assert_eq!(w.blind_fire_near((1100, 1000), 300_000, 30.0), 100.0);
    w.update(&msg("state", 3, 30 * 62, &ours, hound, ""), &[]);
    assert_eq!(w.blind_fire_near((1100, 1000), 300_000, 1000.0), 0.0);
    // bar.bf_margin_elmos: the attacker must stand that far beyond our unit's reach (the Hound 500 from a Pawn of
    // reach 180: beyond at 24 and at 300, not at 400); the unseen attacker counts whatever the margin.
    for (margin, want) in [(24.0, 100.0), (300.0, 100.0), (400.0, 60.0)] {
        let mut w = World::new(60, 60);
        w.type_params.insert("bar.bf_margin_elmos".into(), margin);
        w.update(&msg("state", 1, 30, &ours, hound, hits), &[]);
        assert_eq!(
            w.blind_fire_near((1100, 1000), 300_000, 10.0),
            want,
            "margin {margin}"
        );
    }
}

#[test]
fn texts_read_the_new_queries() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_sf(P: point): point = shot_from(P, bar.t_near_elmos, bar.t_back_elmos)\nquery t_bf(P: point): health = blind_fire_near(P, bar.t_near_elmos, bar.t_win_s)\n";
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
        "[bar]\nthink_s = 1\nt_win_s = 10\nt_near_elmos = 250\nt_back_elmos = 500\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.update(
        &msg(
            "state",
            1,
            30,
            &[unit(5, "armpw", 1000, 1000, None)],
            "[]",
            r#","hits":[{"unit":5,"damage":60,"frame":29}]"#,
        ),
        &[],
    );
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let p = binding::point((1000, 1000));
    assert_eq!(
        ctx.query(
            binding::Q_BLIND_FIRE_NEAR,
            &[p.clone(), Val::Num(300_000), Val::Num(10_000)]
        )
        .unwrap(),
        Val::Num(60_000)
    );
    assert_eq!(
        ctx.query(
            binding::Q_SHOT_FROM,
            &[p, Val::Num(250_000), Val::Num(500_000)]
        )
        .unwrap(),
        Val::None
    );
}

#[test]
fn a_pop_up_turret_shown_as_its_decoy_wall_is_read_as_the_turret() {
    // A Dragon's Claw (armclaw, range 430) is reported by the bridge as Dragon's Teeth (armdrag, a wall of range 0:
    // the game's `decoyfor`), in the enemy memory and as the attacker of its hits.
    let defs = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armdrag","max_hp":2800,"metal":8,"sight":1},
{"name":"armclaw","weapons":1,"ground_weapons":1,"range":430,"ground_range":430,"dps":158,"metal":340,"max_hp":1330,"sight":440}]"#
        .replace('\n', " ");
    let state = |enemies: &str, extra: &str| {
        let line = format!(
            r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{}],"enemies":{enemies},"defs":{defs}{extra}}}"#,
            unit(5, "armpw", 3616, 1400, None)
        );
        match protocol::parse(&line).expect("a message") {
            Msg::State(st) => *st,
            other => panic!("a state, not {other:?}"),
        }
    };
    let claw = r#"[{"id":29216,"def":"armdrag","team":1,"x":3616,"z":1008}]"#;
    let hits = r#","hits":[{"unit":5,"damage":40,"frame":29,"attacker":29216,"attacker_def":"armdrag","ax":3616,"az":1008}]"#;
    let name_of = |w: &World| {
        w.enemies
            .get(&29216)
            .and_then(|e| e.ty)
            .map(|t| w.types[t].def.name.clone())
    };
    // The Claw, with its range, in the memory and as the hit's attacker.
    let mut w = World::new(60, 60);
    w.update(&state(claw, hits), &[]);
    assert_eq!(name_of(&w).as_deref(), Some("armclaw"));
    let t = w.enemies.get(&29216).and_then(|e| e.ty).unwrap();
    assert_eq!(w.types[t].def.ground_range, 430.0);
    assert_eq!(w.hits.get(&5).and_then(|h| h.attacker_ty), Some(t));
    // A turret whose definition the bridge has not sent stays what it shows.
    let mut w = World::new(60, 60);
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"units":[],"enemies":[{"id":3,"def":"cordrag","team":1,"x":10,"z":10}],"defs":[{"name":"cordrag","max_hp":2800,"metal":8,"sight":1}]}"#;
    let Msg::State(st) = protocol::parse(line).expect("a message") else {
        panic!("a state")
    };
    w.update(&st, &[]);
    assert_eq!(
        w.enemies
            .get(&3)
            .and_then(|e| e.ty)
            .map(|t| w.types[t].def.name.clone())
            .as_deref(),
        Some("cordrag")
    );
}

#[test]
fn a_frame_seen_keeps_its_build_progress_and_our_losses_are_summed_near_a_place() {
    // A tower still being built can be listed and drawn as a finished tower of full range: the build progress tells
    // that it is being built.
    let mut w = World::new(60, 60);
    let ours = vec![
        unit(5, "armpw", 1000, 1000, None),
        unit(6, "armpw", 1200, 1000, None),
    ];
    let frame =
        r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000,"svx":0,"svz":0,"bp":0.28}]"#;
    w.update(&msg("state", 1, 30, &ours, frame, ""), &[]);
    assert_eq!(w.enemies[&10].bp, Some(0.28));
    // A radar blip of it (out of sight) keeps the progress last seen; a micro state too.
    let blip = r#"[{"id":10,"team":1,"x":2000,"z":2000}]"#;
    w.update(&msg("state", 2, 60, &ours, blip, ""), &[]);
    assert_eq!(w.enemies[&10].bp, Some(0.28));
    // The texts read it (enemy_built, at the remembered tier): 0.28; a finished one reads 1.
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let loaded = runtime::load_sources_021(
        vec![Source {
            path: "loops.tacl".into(),
            text: loops.into(),
            first_line: 1,
        }],
        "[bar]\nthink_s = 1\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let rt = Runtime::new(loaded).expect("a runtime");
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx_read = |w: &World| {
        let facts = binding::Facts::default();
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.query(
            binding::Q_ENEMY_BUILT,
            &[
                Val::Ent(binding::ENEMY, 10),
                Val::Ent(taclang::compile::TIER_KIND, 2),
            ],
        )
        .unwrap()
    };
    assert_eq!(ctx_read(&w), Val::Num(280));
    // Seen again in sight with no progress (its velocity read, no `bp`): finished.
    let done = r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000,"svx":0,"svz":0}]"#;
    w.update(&msg("state", 3, 90, &ours, done, ""), &[]);
    assert_eq!(w.enemies[&10].bp, None);
    assert_eq!(ctx_read(&w), Val::Num(1000));
    // Where a message carries no velocity and no progress, an enemy reads as finished.
    let mut old = World::new(60, 60);
    old.update(
        &msg(
            "state",
            1,
            30,
            &ours,
            r#"[{"id":10,"def":"armhlt","team":1,"x":2000,"z":2000}]"#,
            "",
        ),
        &[],
    );
    assert_eq!(old.enemies[&10].bp, None);
    // Our Pawn 6 destroyed at frame 120: its metal (54) near its place, not far from it; kept bar.lost_keep_s (600).
    let ev = r#","events":[{"type":"destroyed","unit":6,"def":"armpw","frame":119}]"#;
    w.update(&msg("state", 4, 120, &ours[..1], done, ev), &[]);
    assert_eq!(w.lost_near((1200, 1000), 300_000, 60.0), 54.0);
    assert_eq!(w.lost_near((3000, 1000), 300_000, 60.0), 0.0);
    w.update(&msg("state", 5, 120 + 30 * 90, &ours[..1], done, ""), &[]);
    assert_eq!(
        w.lost_near((1200, 1000), 300_000, 60.0),
        0.0,
        "outside a 60-s window"
    );
    assert_eq!(
        w.lost_near((1200, 1000), 300_000, 120.0),
        54.0,
        "inside a 120-s one"
    );
    w.update(&msg("state", 6, 120 + 30 * 601, &ours[..1], done, ""), &[]);
    assert_eq!(
        w.lost_near((1200, 1000), 300_000, 1000.0),
        0.0,
        "dropped after 600 s"
    );
}
