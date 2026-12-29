// SPDX-License-Identifier: MIT OR Apache-2.0
//! The dead zone (deadzone.rs): the area under seen enemy fire that units should not accidentally enter, probing only
//! its edges to get around it. The grid's verdicts (a long-range unit's or tower's reach, a long-range attacker's reach
//! where it fired, hits from the unseen), their fading, the ways, edges and detours the texts read, and the switch that
//! keeps it all off.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::deadzone::{BLIND, CLEAR, FIRE, REACH};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::World;

// Our Pawn; a short-range tower (range 620, not long-range); a long-range tower (range 1300); a long-range tower of
// range exactly 1000 (long-range from bar.dz_lr_elmos 1000 on); a long-range mobile (range 1200).
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armhlt","weapons":1,"ground_weapons":1,"range":620,"ground_range":620,"dps":150,"metal":480,"max_hp":2400,"sight":500},
{"name":"tlong","weapons":1,"ground_weapons":1,"range":1300,"ground_range":1300,"dps":80,"metal":1500,"max_hp":3000,"sight":500},
{"name":"tlong1k","weapons":1,"ground_weapons":1,"range":1000,"ground_range":1000,"dps":80,"metal":1200,"max_hp":3000,"sight":500},
{"name":"mlong","speed":40,"weapons":1,"ground_weapons":1,"range":1200,"ground_range":1200,"dps":60,"metal":400,"max_hp":900,"sight":400}]"#;

fn unit(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
    )
}

fn msg(frame: i64, units: &[String], enemies: &str, extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":{enemies},"defs":{}{extra}}}"#,
        frame / 30,
        units.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A 4,000 x 4,000 map, our start at (400, 400), the opponent's at (3600, 3600), the dead zone on (or not).
fn world(on: bool) -> World {
    let mut w = World::new(60, 60);
    w.map = (4000, 4000);
    w.start = (400, 400);
    w.starts = vec![(400, 400), (3600, 3600)];
    if on {
        w.type_params.insert("bar.dz".into(), 1.0);
    }
    w
}

const TOWER: &str = r#"[{"id":10,"def":"tlong","team":1,"x":2000,"z":2000}]"#;

#[test]
fn the_dead_zone_is_off_without_its_switch() {
    let mut w = world(false);
    let hits = r#","hits":[{"unit":5,"damage":60,"frame":29},{"unit":5,"damage":60,"frame":29},{"unit":5,"damage":60,"frame":29}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], TOWER, hits), &[]);
    let d = &w.deadzone;
    assert!(d.at.is_none() && d.why.is_empty());
    assert!(d.stamps.is_empty() && d.attackers.is_empty());
    assert!(!d.hot((2000, 2000)) && d.way_clear((300, 2100), (3700, 2100), 200.0));
    assert_eq!(d.edge((300, 2100), (2000, 2000)), None);
    assert_eq!(d.detour((300, 2100), (3700, 2100), 200.0), None);
}

#[test]
fn a_long_range_towers_reach_and_pad_are_hot_a_short_range_towers_are_not() {
    let mut w = world(true);
    let enemies = r#"[{"id":10,"def":"tlong","team":1,"x":2000,"z":2000},{"id":11,"def":"armhlt","team":1,"x":800,"z":3400}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], enemies, ""), &[]);
    let d = &w.deadzone;
    // Range 1300 + pad 100: the cell centred (3300, 2100) (1,304 away) is in it, (3500, 2100) (1,503 away) is not.
    assert_eq!(d.why_at((3300, 2000)), REACH);
    assert_eq!(d.why_at((3500, 2000)), CLEAR);
    assert_eq!(d.why_at((2000, 2000)), REACH);
    // The tower of range 620 is not long-range (bar.dz_lr_elmos 1000): its own place is clear.
    assert_eq!(d.why_at((800, 3400)), CLEAR);
    // A remembered building does not fade: with bar.dz_mem_s 30, 40 s later (no new sight of it; a mobile's weight would
    // be 0) its reach is still hot.
    w.type_params.insert("bar.dz_mem_s".into(), 30.0);
    w.update(&msg(30 * 41, &[unit(5, "armpw", 400, 400)], "[]", ""), &[]);
    assert_eq!(w.deadzone.why_at((3300, 2000)), REACH);
}

#[test]
fn a_long_range_mobiles_reach_fades_from_its_last_sighting() {
    let mut w = world(true);
    w.type_params.insert("bar.dz_mem_s".into(), 30.0);
    let m = r#"[{"id":20,"def":"mlong","team":1,"x":2600,"z":2600}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], m, ""), &[]);
    assert_eq!(w.deadzone.why_at((2600, 1500)), REACH);
    // Seen at second 1; at second 20 its weight is 1 - 19/30 = 0.37 (hot from 0.3), at second 26 0.17 (clear).
    w.update(&msg(30 * 20, &[unit(5, "armpw", 400, 400)], "[]", ""), &[]);
    assert_eq!(w.deadzone.why_at((2600, 1500)), REACH);
    w.update(&msg(30 * 26, &[unit(5, "armpw", 400, 400)], "[]", ""), &[]);
    assert_eq!(w.deadzone.why_at((2600, 1500)), CLEAR);
}

#[test]
fn hits_from_the_unseen_heat_the_hit_place_three_make_it_hot() {
    let mut w = world(true);
    let us = vec![unit(5, "armpw", 1500, 1500), unit(6, "armpw", 3100, 900)];
    // Two hits on #5 (0.12 each: 0.24): not hot yet.
    let two = r#","hits":[{"unit":5,"damage":60,"frame":29},{"unit":5,"damage":60,"frame":29}]"#;
    w.update(&msg(30, &us, "[]", two), &[]);
    assert_eq!(w.deadzone.why_at((1500, 1500)), CLEAR);
    // A third (0.36), 2 s later: hot, on its cell and the four cells whose centres are 200 away; not the diagonals.
    let one = r#","hits":[{"unit":5,"damage":60,"frame":89}]"#;
    w.update(&msg(90, &us, "[]", one), &[]);
    let d = &w.deadzone;
    assert_eq!(d.why_at((1500, 1500)), BLIND);
    assert_eq!(d.why_at((1300, 1500)), BLIND);
    assert_eq!(d.why_at((1500, 1700)), BLIND);
    assert_eq!(d.why_at((1700, 1700)), CLEAR);
    // A hit by a seen short-range attacker with its place is no evidence of a dead zone: #6 stays clear after three.
    let seen = r#","hits":[{"unit":6,"damage":40,"frame":149,"attacker":30,"attacker_def":"armpw","ax":3150,"az":900},{"unit":6,"damage":40,"frame":149,"attacker":30,"attacker_def":"armpw","ax":3150,"az":900},{"unit":6,"damage":40,"frame":149,"attacker":30,"attacker_def":"armpw","ax":3150,"az":900}]"#;
    w.update(&msg(150, &us, "[]", seen), &[]);
    assert_eq!(w.deadzone.why_at((3100, 900)), CLEAR);
    assert!(w.deadzone.attackers.is_empty());
}

#[test]
fn a_long_range_attacker_heats_its_reach_from_where_it_fired_and_fades() {
    let mut w = world(true);
    w.type_params.insert("bar.dz_mem_s".into(), 30.0);
    let us = vec![unit(5, "armpw", 1500, 1500)];
    // Hit once by a long-range mobile seen at (2600, 1500) (not in the enemies' list: the hit names it).
    let hit = r#","hits":[{"unit":5,"damage":80,"frame":29,"attacker":40,"attacker_def":"mlong","ax":2600,"az":1500}]"#;
    w.update(&msg(30, &us, "[]", hit), &[]);
    assert_eq!(w.deadzone.attackers.len(), 1);
    assert!(w.deadzone.hot((2600, 1500)));
    // The memory holds the attacker too (its reach from its last place); seen 2 s later far away in the north-east, its
    // reach moves with it, while the place it fired from stays hot by the fire: (1300, 1500)'s cell 1,300 from where
    // it fired; (1100, 1500) 1,500 is clear.
    let away = r#"[{"id":40,"def":"mlong","team":1,"x":3800,"z":200}]"#;
    w.update(&msg(90, &us, away, ""), &[]);
    let d = &w.deadzone;
    assert_eq!(d.why_at((2600, 1500)), FIRE);
    assert_eq!(d.why_at((1300, 1500)), FIRE);
    assert_eq!(d.why_at((1100, 1500)), CLEAR);
    assert_eq!(d.why_at((3800, 200)), REACH);
    // Faded at second 26 (weight 1 - 25/30); the hit's own stamp (0.12) faded too.
    w.update(&msg(30 * 26, &us, "[]", ""), &[]);
    assert_eq!(w.deadzone.why_at((1300, 1500)), CLEAR);
    // Kept no longer than bar.dz_mem_s: gone at second 32.
    w.update(&msg(30 * 32, &us, "[]", ""), &[]);
    assert!(w.deadzone.attackers.is_empty() && w.deadzone.stamps.is_empty());
}

#[test]
fn a_way_into_the_zone_is_not_clear_and_stops_at_its_last_clear_point() {
    let mut w = world(true);
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], TOWER, ""), &[]);
    let d = &w.deadzone;
    // The tower's reach (1,400) from (2000, 2000): (500, 2100)'s cell is 1,503 away (clear), (700, 2100)'s 1,304.
    assert!(!d.way_clear((200, 2000), (3800, 2000), 200.0));
    assert_eq!(d.last_clear((200, 2000), (3800, 2000), 200.0), (400, 2000));
    // Around it, far from it: clear.
    assert!(d.way_clear((200, 200), (3800, 200), 200.0));
    // A way out of the zone is clear; a way from inside to inside is not, and its last clear point is where it stands.
    assert!(d.way_clear((2000, 2000), (200, 2000), 200.0));
    assert!(!d.way_clear((2000, 2000), (2400, 2000), 200.0));
    assert_eq!(
        d.last_clear((2000, 2000), (2400, 2000), 200.0),
        (2000, 2000)
    );
}

#[test]
fn a_prober_finds_the_edge_cell_nearest_its_aim_without_crossing_the_zone() {
    let mut w = world(true);
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], TOWER, ""), &[]);
    let d = &w.deadzone;
    // From the west toward (200, 2150): the clear cell beside the reach nearest it is (500, 2100).
    assert_eq!(d.edge((200, 2000), (200, 2150)), Some((500, 2100)));
    // Toward the tower itself: an edge cell, clear, with a hot neighbour, at the reach's rim (1,400 to 1,700 away).
    let e = d.edge((200, 2000), (2000, 2000)).expect("an edge");
    assert!(!d.hot(e));
    assert!([
        (-200, 0),
        (200, 0),
        (0, -200),
        (0, 200),
        (200, 200),
        (-200, -200),
        (200, -200),
        (-200, 200)
    ]
    .iter()
    .any(|(dx, dz)| d.hot((e.0 + dx, e.1 + dz))));
    let r = crate::world::dist_milli(e, (2000, 2000)) / 1000;
    assert!((1400..=1700).contains(&r), "{e:?} {r}");
    // From inside the zone: the edge of the clear ground nearest it.
    let f = d.edge((2000, 2000), (2000, 2000)).expect("an edge");
    assert!(!d.hot(f));
    // No hot ground at all: no edge.
    let mut c = world(true);
    c.update(&msg(30, &[unit(5, "armpw", 400, 400)], "[]", ""), &[]);
    assert_eq!(c.deadzone.edge((200, 2000), (2000, 2000)), None);
}

#[test]
fn a_detour_leads_through_the_gap_between_two_long_range_lines() {
    let mut w = world(true);
    // Two towers of range 1000 (reach 1,100) at (800, 2000) and (3200, 2000): together they close the map from edge to
    // edge but for a gap of two cells at x 1800-2200.
    let two = r#"[{"id":10,"def":"tlong1k","team":1,"x":800,"z":2000},{"id":11,"def":"tlong1k","team":1,"x":3200,"z":2000}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], two, ""), &[]);
    let d = &w.deadzone;
    assert!(d.hot((800, 2000)) && d.hot((3200, 2000)) && d.hot((100, 2000)) && d.hot((3900, 2000)));
    assert!(!d.hot((1900, 2100)) && !d.hot((2100, 1900)));
    let (a, b) = ((900, 300), (900, 3700));
    assert!(!d.way_clear(a, b, 200.0));
    // Following the detour leg by leg: every leg is clear, and it gets there.
    let mut at = a;
    let mut legs = Vec::new();
    for _ in 0..12 {
        if at == b {
            break;
        }
        let next = d.detour(at, b, 200.0).expect("a detour");
        assert!(d.way_clear(at, next, 200.0), "{legs:?} {at:?} -> {next:?}");
        legs.push(next);
        at = next;
    }
    assert_eq!(at, b, "{legs:?}");
    // It crossed the line (z 2000) through the gap (x 1800-2200).
    let mut from = a;
    let crossed = legs.iter().any(|&to| {
        let c = (from.1 - 2000) * (to.1 - 2000) <= 0 && from.1 != to.1 && {
            let x = from.0 + (to.0 - from.0) * (2000 - from.1) / (to.1 - from.1);
            (1800..=2200).contains(&x)
        };
        from = to;
        c
    });
    assert!(crossed, "{legs:?}");
    // A goal in the zone: no detour.
    assert_eq!(d.detour(a, (800, 2000), 200.0), None);
}

#[test]
fn a_closed_line_has_no_detour() {
    let mut w = world(true);
    // Two towers of range 1300 (reach 1,400) at (1000, 2000) and (3000, 2000): no gap.
    let two = r#"[{"id":10,"def":"tlong","team":1,"x":1000,"z":2000},{"id":11,"def":"tlong","team":1,"x":3000,"z":2000}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], two, ""), &[]);
    assert_eq!(w.deadzone.detour((300, 300), (300, 3700), 200.0), None);
    // A goal on the same side: there.
    assert_eq!(
        w.deadzone.detour((300, 300), (3700, 300), 200.0),
        Some((3700, 300))
    );
}

#[test]
fn texts_read_the_dead_zone() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_hot(P: point): bool = dz_hot(P)\nquery t_way(A: point, B: point): bool = dz_way_clear(A, B)\nquery t_last(A: point, B: point): point = dz_last_clear(A, B)\nquery t_edge(A: point, B: point): point = dz_edge(A, B)\nquery t_det(A: point, B: point): point = dz_detour(A, B)\nquery t_why(P: point): 1 = dz_why(P)\n";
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
        "[bar]\nthink_s = 1\ndz = 1\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.map = (4000, 4000);
    rt.world.start = (400, 400);
    rt.world.starts = vec![(400, 400), (3600, 3600)];
    rt.think(&msg(30, &[unit(5, "armpw", 400, 400)], TOWER, ""));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let p = |x, z| binding::point((x, z));
    let q = |id, args: &[Val]| ctx.query(id, args).unwrap();
    assert_eq!(q(binding::Q_DZ_HOT, &[p(2000, 2000)]), Val::Bool(true));
    assert_eq!(q(binding::Q_DZ_HOT, &[p(400, 400)]), Val::Bool(false));
    assert_eq!(q(binding::Q_DZ_WHY, &[p(2000, 2000)]), Val::Num(1000));
    assert_eq!(
        q(binding::Q_DZ_WAY_CLEAR, &[p(200, 2000), p(3800, 2000)]),
        Val::Bool(false)
    );
    assert_eq!(
        q(binding::Q_DZ_LAST_CLEAR, &[p(200, 2000), p(3800, 2000)]),
        p(400, 2000)
    );
    assert_eq!(
        q(binding::Q_DZ_EDGE, &[p(200, 2000), p(200, 2150)]),
        p(500, 2100)
    );
    assert!(matches!(
        q(binding::Q_DZ_DETOUR, &[p(300, 2100), p(3700, 2100)]),
        Val::Ent(..)
    ));
    assert_eq!(
        q(binding::Q_DZ_DETOUR, &[p(300, 2100), p(2000, 2000)]),
        Val::None
    );
    // A point that is none gives none.
    assert_eq!(q(binding::Q_DZ_HOT, &[Val::None]), Val::None);
    assert_eq!(q(binding::Q_DZ_EDGE, &[p(400, 400), Val::None]), Val::None);
}

// A tower frame about 10 % built never fires, so it has no gun: a remembered frame stamps nothing; finished, its reach is
// hot.
#[test]
fn an_unfinished_frame_stamps_no_reach() {
    let frame = r#"[{"id":10,"def":"tlong","team":1,"x":2000,"z":2000,"bp":0.1}]"#;
    let done = r#"[{"id":10,"def":"tlong","team":1,"x":2000,"z":2000,"bp":1.0}]"#;
    let mut w = world(true);
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], frame, ""), &[]);
    assert_eq!(w.deadzone.why_at((2000, 2000)), CLEAR);
    assert_eq!(w.deadzone.why_at((3300, 2000)), CLEAR);
    // Finished 4 s later (the grid is recomputed every bar.dz_every_s 2): its reach and pad are hot.
    w.update(&msg(30 * 5, &[unit(5, "armpw", 400, 400)], done, ""), &[]);
    assert_eq!(w.deadzone.why_at((2000, 2000)), REACH);
    assert_eq!(w.deadzone.why_at((3300, 2000)), REACH);
}

// An enemy destroyed in our sight: the message that reports it gone can carry its own last hits on our unit, and the
// hits would put it back into the memory after the gone removed it. A building remembered until its place is seen
// (`--building-memory until_seen_gone`) would then stay to the game's end. A destroyed enemy's hits, in the same
// message or later, bring it back no more.
#[test]
fn a_destroyed_enemy_is_not_brought_back_by_its_own_last_hits() {
    let us = vec![unit(5, "armpw", 1500, 1500)];
    let seen = r#"[{"id":10,"def":"armhlt","team":1,"x":1900,"z":1500}]"#;
    let last = r#","gone":[10],"hits":[{"unit":5,"damage":40,"frame":58,"attacker":10,"attacker_def":"armhlt","ax":1900,"az":1500}]"#;
    let late = r#","hits":[{"unit":5,"damage":40,"frame":89,"attacker":10,"attacker_def":"armhlt","ax":1900,"az":1500}]"#;
    let mut w = World::new(60, 60);
    w.update(&msg(30, &us, seen, ""), &[]);
    assert!(w.enemies.contains_key(&10));
    let ev = w.update(&msg(60, &us, "[]", last), &[]);
    assert!(!w.enemies.contains_key(&10));
    assert!(!ev.iter().any(|e| e.name == "damaged" && e.by == Some(10)));
    // A shot of its still in flight lands a second later: still forgotten.
    w.update(&msg(90, &us, "[]", late), &[]);
    assert!(!w.enemies.contains_key(&10) && !w.identified.contains_key(&10));
    // Our unit's own hit memory keeps the hits (the damage was real).
    assert_eq!(w.hits.get(&5).map(|m| m.hits.len()), Some(2));
}

// The bridge sends the manual-fire weapon's load (`manual_ready`) only in the micro states; with the micro layer on
// every full think sees the world as the last full state left it. The load the micro states last sent is kept into the
// full think.
#[test]
fn the_dgun_load_of_the_micro_states_reaches_the_full_think() {
    let micro = |frame: i64| -> State {
        let line = format!(
            r#"{{"v":1,"type":"micro","seq":{},"frame":{frame},"units":[{{"id":5,"def":"armpw","x":400,"z":400,"hp":300,"max_hp":300,"reloaded":true,"reload_s":0,"fire_state":2,"manual_ready":true}}]}}"#,
            frame
        );
        match protocol::parse(&line).expect("a message") {
            Msg::Micro(st) => *st,
            other => panic!("a micro state, not {other:?}"),
        }
    };
    let us = vec![unit(5, "armpw", 400, 400)];
    let mut w = World::new(60, 60);
    w.micro_defs.insert("armpw".into());
    w.update(&msg(30, &us, "[]", ""), &[]);
    w.update_micro(&micro(33));
    w.update(&msg(60, &us, "[]", ""), &[]);
    assert_eq!(w.units[&5].weapon.manual_ready, Some(true));
}
