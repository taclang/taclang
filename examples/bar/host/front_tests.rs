// SPDX-License-Identifier: MIT OR Apache-2.0
//! The front line (front.rs): the grid's verdicts (a tower's reach, the opponent's known strength against ours, unknown
//! ground), the ways and havens the texts read, a lost builder's job, and the switch that keeps it all off.

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::front::{OUTWEIGHED, SECURE, TOWER, UNKNOWN};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::{Job, World};

// Our Pawn (sight 400) and Shellshocker, a constructor, an armed unit that sees nothing; the enemy's Overwatch (a tower
// of range 620) and Pawns.
const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"dps":55,"metal":54,"max_hp":370,"sight":400},
{"name":"armart","speed":45,"weapons":1,"ground_weapons":1,"range":710,"ground_range":710,"dps":60,"metal":135,"max_hp":600,"sight":400},
{"name":"armck","speed":40,"builder":true,"build_options":["armpw"],"metal":110,"max_hp":600,"sight":300},
{"name":"tblind","speed":40,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"dps":50,"metal":700,"max_hp":2000,"sight":0},
{"name":"armhlt","weapons":1,"ground_weapons":1,"range":620,"ground_range":620,"dps":150,"metal":480,"max_hp":2400,"sight":500}]"#;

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

/// A 4,000 x 4,000 map, our start at (400, 400), the opponent's at (3600, 3600), the front line on (or not).
fn world(on: bool) -> World {
    let mut w = World::new(60, 60);
    w.map = (4000, 4000);
    w.start = (400, 400);
    w.starts = vec![(400, 400), (3600, 3600)];
    if on {
        w.type_params.insert("bar.fl".into(), 1.0);
    }
    w
}

#[test]
fn the_front_axis_points_at_the_opposing_start_not_the_farthest() {
    // The axis toward `enemy_start` (an opposing team's start), not the farthest start when that is our ally's: (400,
    // 400) ours, (3900, 3900) our ally's (the farthest), (3600, 400) the opponent's, to the east.
    let mut w = World::new(60, 60);
    w.map = (4000, 4000);
    w.start = (400, 400);
    w.starts = vec![(400, 400), (3900, 3900), (3600, 400)];
    w.enemy_start = Some((3600, 400));
    w.enemy_start_known = true;
    w.type_params.insert("bar.fl".into(), 1.0);
    let home = vec![unit(5, "armpw", 400, 400)];
    w.update(&msg(30, &home, "[]", ""), &[]);
    // Beyond the half eastward (toward the opponent's start), unseen: unknown.
    assert_eq!(w.front.why_at((3000, 400)), UNKNOWN);
    // Toward our ally's far start, not beyond the half toward the opponent's: secure.
    assert_eq!(w.front.why_at((1000, 3200)), SECURE);
}

#[test]
fn the_front_line_is_off_without_its_switch() {
    let mut w = world(false);
    let tower = r#"[{"id":10,"def":"armhlt","team":1,"x":3000,"z":1000}]"#;
    w.update(&msg(30, &[unit(5, "armpw", 400, 400)], tower, ""), &[]);
    assert!(w.front.at.is_none() && w.front.why.is_empty() && w.front.line.is_none());
    assert!(w.front.secure((3000, 1000)) && w.front.secure_way((400, 400), (3600, 3600), 300.0));
    assert_eq!(w.front.haven((3000, 1000)), None);
}

#[test]
fn a_known_towers_reach_and_its_pad_are_not_secure() {
    let mut w = world(true);
    let tower = r#"[{"id":10,"def":"armhlt","team":1,"x":3000,"z":1000}]"#;
    w.update(&msg(30, &[unit(5, "armart", 400, 400)], tower, ""), &[]);
    // Range 620 + pad 200: the cell centred (2300, 1100) (707 away) is in it, (1900, 1100) (1,104 away) is not.
    assert_eq!(w.front.why_at((2200, 1000)), TOWER);
    assert_eq!(w.front.why_at((1900, 1000)), SECURE);
    assert!(w.front_tower((2300, 1000)) && !w.front_tower((2100, 1000)));
    // The way toward it: sampled every 300 from (1000, 1000); the last secure sample is (1900, 1000).
    assert!(!w.front.secure_way((1000, 1000), (3000, 1000), 300.0));
    assert!(w.front.secure_way((1000, 1000), (1900, 1000), 300.0));
    assert_eq!(
        w.front.last_secure((1000, 1000), (3000, 1000), 300.0),
        (1900, 1000)
    );
    // The first sample already insecure: the start; none insecure: the end.
    assert_eq!(
        w.front.last_secure((2600, 1000), (3000, 1000), 300.0),
        (2600, 1000)
    );
    assert_eq!(
        w.front.last_secure((400, 1000), (1000, 1000), 300.0),
        (1000, 1000)
    );
    // A way out of the reach is secure: a builder standing inside it may walk out to a secure job; a way from inside to
    // inside is not (and never reaches secure ground: its last secure point is where it stands); a way from secure
    // ground into the reach is not.
    assert!(w.front.secure_way((2900, 1000), (1000, 1000), 300.0));
    assert_eq!(
        w.front.last_secure((2900, 1000), (1000, 1000), 300.0),
        (1000, 1000)
    );
    assert!(!w.front.secure_way((2900, 1000), (3000, 1200), 300.0));
    assert_eq!(
        w.front.last_secure((2900, 1000), (3000, 1200), 300.0),
        (2900, 1000)
    );
    assert!(!w.front.secure_way((1900, 1000), (2300, 1000), 300.0));
    // A haven from inside the reach: a secure cell none of whose neighbours is in the reach.
    let h = w.front.haven((2900, 1000)).expect("a haven");
    assert!(w.front.secure(h));
    for (dx, dz) in [
        (-200, 0),
        (200, 0),
        (0, -200),
        (0, 200),
        (200, 200),
        (-200, -200),
    ] {
        assert!(w.front.secure((h.0 + dx, h.1 + dz)), "{h:?} + ({dx}, {dz})");
    }
}

#[test]
fn a_far_gun_counts_for_nothing_only_with_fl_far_elmos() {
    // A tower of range 620: with fl_far_elmos 600 it is a far gun; with 0, or above its range, the grid and fl_tower
    // are as without the parameter.
    let tower = r#"[{"id":10,"def":"armhlt","team":1,"x":3000,"z":1000}]"#;
    let run = |far: Option<f64>| {
        let mut w = world(true);
        if let Some(f) = far {
            w.type_params.insert("bar.fl_far_elmos".into(), f);
        }
        w.update(&msg(30, &[unit(5, "armart", 400, 400)], tower, ""), &[]);
        (w.front.why.clone(), w.front_tower((2300, 1000)))
    };
    let today = run(None);
    assert!(today.1 && today.0.contains(&TOWER));
    assert_eq!(run(Some(0.0)), today);
    assert_eq!(run(Some(621.0)), today);
    let far = run(Some(600.0));
    assert!(!far.1 && !far.0.contains(&TOWER));
}

#[test]
fn the_opponents_known_mobiles_outweigh_ours_until_we_bring_more_or_they_are_old() {
    let mut w = world(true);
    w.type_params.insert("bar.fl_mem_s".into(), 30.0);
    let pawns = r#"[{"id":20,"def":"armpw","team":1,"x":1500,"z":1500},{"id":21,"def":"armpw","team":1,"x":1500,"z":1500},{"id":22,"def":"armpw","team":1,"x":1500,"z":1500}]"#;
    // Three Pawns (162 metal) against one Shellshocker (135) on the cell: outweighed.
    let one = vec![unit(5, "armart", 1500, 1500)];
    w.update(&msg(30, &one, pawns, ""), &[]);
    assert_eq!(w.front.why_at((1500, 1500)), OUTWEIGHED);
    // Far from them (beyond fl_radius_elmos 900): secure.
    assert_eq!(w.front.why_at((400, 2800)), SECURE);
    // Two Shellshockers (270): secure. (A new computation every fl_every_s: 2 s later.)
    let two = vec![unit(5, "armart", 1500, 1500), unit(6, "armart", 1500, 1500)];
    w.update(&msg(90, &two, pawns, ""), &[]);
    assert_eq!(w.front.why_at((1500, 1500)), SECURE);
    // fl_k 2: ours must be twice theirs.
    w.type_params.insert("bar.fl_k".into(), 2.0);
    w.update(&msg(150, &two, pawns, ""), &[]);
    assert_eq!(w.front.why_at((1500, 1500)), OUTWEIGHED);
    // The Pawns last seen more than fl_mem_s ago (still remembered: the memory is 60 s) no longer count.
    w.update(&msg(30 * 40, &two, "[]", ""), &[]);
    assert!(w.enemies.contains_key(&20));
    assert_eq!(w.front.why_at((1500, 1500)), SECURE);
}

#[test]
fn ground_in_the_opponents_half_unseen_lately_is_unknown() {
    let mut w = world(true);
    let home = vec![unit(5, "armpw", 400, 400)];
    w.update(&msg(30, &home, "[]", ""), &[]);
    // Beyond the half (axis 0.81 at (3000, 3000)), never seen: unknown; our own half is not.
    assert_eq!(w.front.why_at((3000, 3000)), UNKNOWN);
    assert_eq!(w.front.why_at((1000, 1000)), SECURE);
    assert_eq!(
        w.front.why_at((2900, 900)),
        SECURE,
        "axis 0.5 exactly is not beyond it"
    );
    // A Pawn of ours sees it (sight 400): secure, and it stays so for fl_unknown_s (120 s) after the Pawn left.
    let out = vec![unit(5, "armpw", 400, 400), unit(6, "armpw", 3000, 3000)];
    w.update(&msg(90, &out, "[]", ""), &[]);
    assert_eq!(w.front.why_at((3000, 3000)), SECURE);
    w.update(&msg(30 * 100, &home, "[]", ""), &[]);
    assert_eq!(w.front.why_at((3000, 3000)), SECURE);
    w.update(&msg(30 * 125, &home, "[]", ""), &[]);
    assert_eq!(w.front.why_at((3000, 3000)), UNKNOWN);
    // An armed unit of ours that sees nothing, with fl_own_min (600) of metal there: not unknown.
    let blind = vec![unit(5, "armpw", 400, 400), unit(7, "tblind", 3100, 3100)];
    w.update(&msg(30 * 128, &blind, "[]", ""), &[]);
    assert_eq!(w.front.why_at((3000, 3000)), SECURE);
}

#[test]
fn a_lost_builder_counts_against_its_jobs_place_and_its_way() {
    let mut w = world(true);
    let ours = vec![unit(5, "armpw", 400, 400), unit(8, "armck", 2000, 2000)];
    w.update(&msg(30, &ours, "[]", ""), &[]);
    w.queues.insert(
        8,
        vec![Job {
            cmd: "build",
            ty: None,
            at: Some((3000, 1200)),
            target: None,
            feature: None,
        }],
    );
    let ev = r#","events":[{"type":"destroyed","unit":8,"def":"armck","frame":59}]"#;
    w.update(&msg(60, &[unit(5, "armpw", 400, 400)], "[]", ev), &[]);
    assert_eq!(w.front.lost, vec![(60, (2000, 2000), Some((3000, 1200)))]);
    // Its job's place within fl_lost_place_elmos (500): counted from anywhere.
    assert!(w.front_lost_job((400, 400), (3300, 1300)));
    // A way that passes within fl_lost_way_elmos (300) of where it died.
    assert!(w.front_lost_job((1000, 1000), (2600, 2600)));
    // Neither: not counted.
    assert!(!w.front_lost_job((400, 400), (400, 3000)));
    // After fl_lost_s (300 s): forgotten.
    w.update(
        &msg(
            30 * 303,
            &[unit(5, "armpw", 400, 400), unit(9, "armck", 900, 900)],
            "[]",
            "",
        ),
        &[],
    );
    assert!(!w.front_lost_job((400, 400), (3300, 1300)));
    // A builder lost on a job in our own half (axis 0.25, not beyond fl_lost_axis 0.5) counts nothing.
    w.queues.insert(
        9,
        vec![Job {
            cmd: "build",
            ty: None,
            at: Some((1200, 1200)),
            target: None,
            feature: None,
        }],
    );
    let ev = r#","events":[{"type":"destroyed","unit":9,"def":"armck","frame":9119}]"#;
    w.update(&msg(30 * 304, &[unit(5, "armpw", 400, 400)], "[]", ev), &[]);
    assert!(w.front.lost.is_empty());
}

#[test]
fn texts_read_the_front_line_and_the_trace_gets_its_grid() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_ok(P: point): bool = fl_secure(P)\nquery t_way(A: point, B: point): bool = fl_secure_way(A, B)\nquery t_last(A: point, B: point): point = fl_last_secure(A, B)\nquery t_haven(P: point): point = fl_haven(P)\nquery t_tower(P: point): bool = fl_tower(P)\nquery t_why(P: point): 1 = fl_why(P)\nquery t_lost(A: point, B: point): bool = fl_lost_job(A, B)\n";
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
        "[bar]\nthink_s = 1\nfl = 1\nfl_trace_s = 10\nfl_trace_values = 1\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.map = (4000, 4000);
    rt.world.start = (400, 400);
    rt.world.starts = vec![(400, 400), (3600, 3600)];
    let tower = r#"[{"id":10,"def":"armhlt","team":1,"x":3000,"z":1000}]"#;
    let out = rt.think(&msg(30, &[unit(5, "armart", 400, 400)], tower, ""));
    // The grid's line after the think's.
    let line = out
        .inputs
        .iter()
        .find(|v| v["t"] == "front")
        .expect("a front line");
    assert_eq!(line["nx"], 20);
    assert_eq!(line["rows"].as_array().map(Vec::len), Some(20));
    assert_eq!(&line["rows"][5].as_str().unwrap()[11..12], "T");
    // (bar.fl_trace_values) every cell's metal: our Shellshocker (135) at (400, 400) on the cell (2, 2), whose centre
    // (500, 500) is 141 away: 135 x (1 - 141 / 900), whole
    assert_eq!(line["ours"].as_array().map(Vec::len), Some(400));
    assert_eq!(line["ours"][2 * 20 + 2], 114);
    assert_eq!(line["theirs"][2 * 20 + 2], 0);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let p = |x, z| binding::point((x, z));
    let q = |id, args: &[Val]| ctx.query(id, args).unwrap();
    assert_eq!(q(binding::Q_FL_SECURE, &[p(2200, 1000)]), Val::Bool(false));
    assert_eq!(q(binding::Q_FL_SECURE, &[p(1900, 1000)]), Val::Bool(true));
    assert_eq!(
        q(binding::Q_FL_SECURE_WAY, &[p(1000, 1000), p(3000, 1000)]),
        Val::Bool(false)
    );
    assert_eq!(
        q(binding::Q_FL_LAST_SECURE, &[p(1000, 1000), p(3000, 1000)]),
        p(1900, 1000)
    );
    assert_eq!(q(binding::Q_FL_TOWER, &[p(2300, 1000)]), Val::Bool(true));
    assert_eq!(q(binding::Q_FL_WHY, &[p(2200, 1000)]), Val::Num(1000));
    assert_eq!(q(binding::Q_FL_WHY, &[p(3000, 3000)]), Val::Num(3000));
    assert!(matches!(
        q(binding::Q_FL_HAVEN, &[p(2900, 1000)]),
        Val::Ent(..)
    ));
    assert_eq!(
        q(binding::Q_FL_LOST_JOB, &[p(400, 400), p(3000, 3000)]),
        Val::Bool(false)
    );
    // A point that is none gives none.
    assert_eq!(q(binding::Q_FL_SECURE, &[Val::None]), Val::None);
    assert_eq!(
        q(binding::Q_FL_SECURE_WAY, &[p(400, 400), Val::None]),
        Val::None
    );
}
