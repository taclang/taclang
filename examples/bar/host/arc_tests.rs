// SPDX-License-Identifier: MIT OR Apache-2.0
//! The arc: the squad tactic of squad/arc.tacl with squad/arc_params.toml on hand-made states, and the host's notes and
//! geometry it reads (`micro_note`, `noted`, `median_of`, `across`, `arc_point`, `enemy_mid`).

use taclang::compile::Val;
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, Msg, Order, State};
use crate::runtime::{self, Runtime};

const LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\ncampaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic squad_arc for self\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";

/// The text's hooks: one squad mission of its own, every free fighter in the one squad; an arc gives it back.
const GLUE: &str = "binding bar {\n  enum t_mission { t_army };\n}\n\n\
query t_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\
query arc_squads: set(squad) = squads_with(t_army)\n\
query arc_back(Q: squad): t_mission = t_army\n\
query t_arcs: 1 = count(squads_with(at_arc))\n\
query t_armies: 1 = count(squads_with(t_army))\n\
query t_one_arc: squad = argmin over Q in squads_with(at_arc) of 0\n\n\
rule t_form \"the free fighters form the army\"\n  scope    any\n  do       squad_form(units: t_free, mission: t_army) if count(t_free) > 0\n  priority P2\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370},
{"name":"armrock","speed":40,"weapons":1,"ground_weapons":1,"range":475,"ground_range":475,"air_range":0,"dps":30,"metal":120,"max_hp":700}]"#;

fn arc_runtime() -> Runtime {
    let texts = vec![
        Source {
            path: "loops.tacl".into(),
            text: LOOPS.into(),
            first_line: 1,
        },
        Source {
            path: "glue.tacl".into(),
            text: GLUE.into(),
            first_line: 1,
        },
        Source {
            path: "squad_arc.tacl".into(),
            text: include_str!("squad/arc.tacl").replace("\r\n", "\n"),
            first_line: 1,
        },
    ];
    // root_s = 1: at 2 the root (stagger phase 0) first runs at think 2 and spawns nothing at think 1
    let params = include_str!("squad/arc_params.toml")
        .replace("\r\n", "\n")
        .replace("[bar]\n", "[bar]\nroot_s = 1\nthink_s = 1\n");
    let loaded =
        runtime::load_sources_021(texts, &params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    // (check 68's static estimate counts every squad of the design load as an arc's; a game has a few squads, one
    // arcing at a time: its cost warnings are expected)
    assert!(
        loaded.warnings.iter().all(
            |w| !w.contains("squad_arc.tacl") || w.contains("steps a think at the design load")
        ),
        "{:?}",
        loaded.warnings
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.1","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":2000},{"x":5500,"z":2000}],"start":{"x":500,"z":2000}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    rt
}

fn pawn(id: i64, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":{z},"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn rocket(id: i64, x: i64, z: i64) -> String {
    format!(r#"{{"id":{id},"def":"armrock","team":1,"x":{x},"z":{z},"vx":0,"vz":0,"hp":700}}"#)
}

fn state(seq: i64, units: &[String], enemies: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[{}],"defs":{},"events":[]}}"#,
        seq * 30,
        units.join(","),
        enemies.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn query(rt: &Runtime, name: &str, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    rt.program.defines[name]
        .call(&ctx, args)
        .unwrap_or_else(|f| panic!("{name}: {f:?}"))
}

fn of<'a>(orders: &'a [Order], cmd: &str) -> Vec<&'a Order> {
    orders.iter().filter(|o| o.cmd == cmd).collect()
}

fn d(a: (i64, i64), b: (f64, f64)) -> f64 {
    ((a.0 as f64 - b.0).powi(2) + (a.1 as f64 - b.1).powi(2)).sqrt()
}

/// Six Pawns west of three Rocketeers (their range 475 outranges the Pawns' 180).
const PAWNS: [(i64, i64, i64); 6] = [
    (1, 1000, 1900),
    (2, 1020, 1940),
    (3, 1040, 1980),
    (4, 1060, 2020),
    (5, 1080, 2060),
    (6, 1100, 2100),
];
const ROCKETS: [(i64, i64, i64); 3] = [(901, 1500, 1950), (902, 1500, 2050), (903, 1550, 2000)];

fn rockets() -> Vec<String> {
    ROCKETS.iter().map(|&(i, x, z)| rocket(i, x, z)).collect()
}

#[test]
fn a_squad_that_meets_an_enemy_group_gathers_out_of_reach_spreads_on_an_arc_and_engages_together() {
    let mut rt = arc_runtime();
    let units: Vec<String> = PAWNS.iter().map(|&(i, x, z)| pawn(i, x, z)).collect();
    // 1: the free fighters form the army (the arc sees the squad from the next think)
    let out = rt.think(&state(1, &units, &rockets()));
    assert!(of(&out.orders, "move").is_empty(), "{:?}", out.orders);
    assert_eq!(query(&rt, "t_armies", &[]), Val::Num(1000));
    // 2: the start. The median (1040, 1980); the group's centre (1517, 2000), its reach 475; the nearest Rocketeer
    // (1500, 1950) 461 from the median, so the rally is 625 - 461 = 164 straight back from the group's centre.
    let out = rt.think(&state(2, &units, &rockets()));
    let moves = of(&out.orders, "move");
    let notes = of(&out.orders, "micro_note");
    assert_eq!((moves.len(), notes.len()), (6, 6), "{:?}", out.orders);
    let (mx, mz) = (1040.0, 1980.0);
    let (bx, bz) = (1516.67, 2000.0);
    let dn = ((1500.0 - mx) * (1500.0f64 - mx) + (1950.0 - mz) * (1950.0f64 - mz)).sqrt();
    let back = 625.0 - dn;
    let (ux, uz) = (
        (mx - bx) / ((mx - bx).hypot(mz - bz)),
        (mz - bz) / ((mx - bx).hypot(mz - bz)),
    );
    let rally = (mx + ux * back, mz + uz * back);
    for o in moves.iter().chain(notes.iter()) {
        assert!(d(o.at.unwrap(), rally) <= 2.0, "{o:?} vs {rally:?}");
    }
    // the notes are the host's own: not in the orders the bridge gets
    let line = protocol::orders_line(2, &out.orders);
    assert!(!line.contains("micro_note"), "{line}");
    assert!(line.contains("\"move\""), "{line}");
    assert_eq!(query(&rt, "t_arcs", &[]), Val::Num(1000));
    let r = rally;
    let noted =
        binding::xz(&query(&rt, "arc_rally", &[query(&rt, "t_one_arc", &[])])).expect("a rally");
    assert!(d(noted, r) <= 2.0, "{noted:?} vs {r:?}");
    // 3: still gathering, every Pawn on its move already: nothing new
    let out = rt.think(&state(3, &units, &rockets()));
    assert!(of(&out.orders, "move").is_empty(), "{:?}", out.orders);
    // 4: gathered (all within 140 + 14 sqrt(6) + 40 of the rally): each notes its slot and goes there; the slots lie on
    // the arc round the group's centre at the rally's distance, 55 degrees to either side, in the Pawns' order across
    let at_rally: Vec<(i64, i64, i64)> = PAWNS
        .iter()
        .map(|&(i, x, z)| {
            (
                i,
                r.0.round() as i64 + (x - 1050) / 2,
                r.1.round() as i64 + (z - 2000) / 2,
            )
        })
        .collect();
    let units: Vec<String> = at_rally.iter().map(|&(i, x, z)| pawn(i, x, z)).collect();
    let out = rt.think(&state(4, &units, &rockets()));
    let moves = of(&out.orders, "move");
    let slots = of(&out.orders, "micro_note");
    assert_eq!((moves.len(), slots.len()), (6, 6), "{:?}", out.orders);
    let radius = (r.0 - bx).hypot(r.1 - bz);
    let side = |p: (f64, f64)| {
        let (vx, vz) = (r.0 - bx, r.1 - bz);
        (-vz * (p.0 - bx) + vx * (p.1 - bz)) / vx.hypot(vz)
    };
    let mut by_side: Vec<(f64, f64)> = Vec::new();
    for o in &slots {
        let p = o.at.unwrap();
        assert!(
            ((p.0 as f64 - bx).hypot(p.1 as f64 - bz) - radius).abs() <= 3.0,
            "{o:?}"
        );
        let me = at_rally.iter().find(|u| u.0 == o.unit).unwrap();
        by_side.push((
            side((me.1 as f64, me.2 as f64)),
            side((p.0 as f64, p.1 as f64)),
        ));
    }
    by_side.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    assert!(by_side.windows(2).all(|w| w[0].1 < w[1].1), "{by_side:?}");
    // the outer slots 55 degrees off the rally's direction: radius x sin 55 to either side
    let half = radius * 55f64.to_radians().sin();
    assert!(
        (by_side[0].1 + half).abs() <= 3.0 && (by_side[5].1 - half).abs() <= 3.0,
        "{by_side:?} {half}"
    );
    // 5: every Pawn in its slot: all engage at once, each attack-moving at its nearest Rocketeer
    let in_slots: Vec<String> = slots
        .iter()
        .map(|o| pawn(o.unit, o.at.unwrap().0, o.at.unwrap().1))
        .collect();
    let out = rt.think(&state(5, &in_slots, &rockets()));
    let fights = of(&out.orders, "fight");
    assert_eq!(fights.len(), 6, "{:?}", out.orders);
    for o in &fights {
        let me = slots.iter().find(|s| s.unit == o.unit).unwrap().at.unwrap();
        let near = ROCKETS
            .iter()
            .min_by_key(|&&(_, x, z)| (x - me.0).pow(2) + (z - me.1).pow(2))
            .unwrap();
        assert_eq!(o.at, Some((near.1, near.2)), "{o:?}");
    }
    // 6-: the group gone from sight (counted while remembered within arc_memory_s): the arc keeps on for arc_quiet_s
    // after the last think it was near, then the squad takes back its mission
    let mut back = None;
    for seq in 6..=40 {
        rt.think(&state(seq, &in_slots, &[]));
        if query(&rt, "t_arcs", &[]) == Val::Num(0) {
            back = Some(seq);
            break;
        }
    }
    assert!(back.is_some(), "the arc never ended");
    assert_eq!(query(&rt, "t_armies", &[]), Val::Num(1000));
}

#[test]
fn a_member_stuck_on_its_move_gets_it_again_after_arc_resend_s() {
    // The Pawns never move (stuck): the start's moves at think 2, nothing at 3-5, the same moves again at 6 (4 s), then
    // at 8 the gathering's 8 s are over and the slots' moves follow.
    let mut rt = arc_runtime();
    let units: Vec<String> = PAWNS.iter().map(|&(i, x, z)| pawn(i, x, z)).collect();
    rt.think(&state(1, &units, &rockets()));
    let moves: Vec<usize> = (2..=6)
        .map(|seq| of(&rt.think(&state(seq, &units, &rockets())).orders, "move").len())
        .collect();
    assert_eq!(moves, vec![6, 0, 0, 0, 6]);
}

#[test]
fn a_squad_much_weaker_than_the_group_or_too_small_takes_no_arc() {
    let mut rt = arc_runtime();
    // two Pawns: below arc_min_units
    let units: Vec<String> = PAWNS[..2].iter().map(|&(i, x, z)| pawn(i, x, z)).collect();
    rt.think(&state(1, &units, &rockets()));
    let out = rt.think(&state(2, &units, &rockets()));
    assert!(of(&out.orders, "move").is_empty(), "{:?}", out.orders);
    assert_eq!(query(&rt, "t_arcs", &[]), Val::Num(0));
    // four Pawns (216 metal) against nine Rocketeers (1,080): below arc_min_ratio
    let mut rt = arc_runtime();
    let units: Vec<String> = PAWNS[..4].iter().map(|&(i, x, z)| pawn(i, x, z)).collect();
    let many: Vec<String> = (0..9)
        .map(|k| rocket(910 + k, 1500 + 20 * k, 2000))
        .collect();
    rt.think(&state(1, &units, &many));
    let out = rt.think(&state(2, &units, &many));
    assert!(of(&out.orders, "move").is_empty(), "{:?}", out.orders);
    assert_eq!(query(&rt, "t_arcs", &[]), Val::Num(0));
}
