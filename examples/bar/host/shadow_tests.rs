// SPDX-License-Identifier: MIT OR Apache-2.0
//! `shadow_step` (shadow.rs) on made-up maps, as `walled` in terrain_tests.rs makes them (cells of 16 elmos, a closed
//! cell a slope of 0.9). A bot of speed 65 asks once a second and goes toward the answer at 65 a second while the
//! enemy's units move on. These have a radius of 19 (their floor 75 + 19 + 50 = 144), the tower one of 32 (157).

use taclang::compile::{Host, Val};
use taclang::Source;

use crate::binding::{self, Ctx, Enums};
use crate::protocol::{self, MoveClassMsg, Msg, TerrainMsg};
use crate::runtime::{self, Runtime};
use crate::shadow::{step, Ask};
use crate::world::{EnemyMem, World};

const DEFS: &str = r#"[{"name":"tghost","speed":65,"builder":true,"build_speed":50,"weapons":1,"radius":19,"metal":500,"max_hp":90,"move":"bot2"},{"name":"tshred","speed":110,"weapons":1,"radius":19,"metal":100,"max_hp":500,"move":"bot2"},{"name":"ttower","weapons":1,"radius":32,"metal":85,"max_hp":620},{"name":"tplane","speed":200,"air":true,"metal":100,"max_hp":200}]"#;

type P = (f64, f64);

fn dist(a: P, b: P) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn whole(p: P) -> (i64, i64) {
    (p.0.round() as i64, p.1.round() as i64)
}

fn state() -> protocol::State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[],"enemies":[],"defs":{DEFS},"events":[]}}"#
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn terrain(nx: usize, nz: usize, closed: &dyn Fn(usize, usize) -> bool) -> TerrainMsg {
    let n = nx * nz;
    let bot2 = MoveClassMsg {
        family: 1,
        max_slope: 0.4122,
        depth: 20.0,
        xsize: 3,
        zsize: 3,
        ..MoveClassMsg::default()
    };
    TerrainMsg {
        frame: 30,
        cell: 16,
        nx,
        nz,
        h: vec![10.0; n],
        lo: vec![10.0; n],
        hi: vec![10.0; n],
        slope: (0..n)
            .map(|i| if closed(i % nx, i / nx) { 0.9 } else { 0.05 })
            .collect(),
        classes: [("bot2".to_string(), bot2)].into_iter().collect(),
        ..TerrainMsg::default()
    }
}

/// A world of `nx` x `nz` terrain cells with the types above.
fn field(nx: usize, nz: usize, closed: &dyn Fn(usize, usize) -> bool) -> World {
    let mut w = World::new(60, 60);
    w.map = (nx as i64 * 16, nz as i64 * 16);
    w.update(&state(), &[]);
    w.terrain.set(terrain(nx, nz, closed)).expect("a terrain");
    w
}

fn open() -> World {
    field(256, 256, &|_, _| false)
}

#[derive(Clone, Copy)]
struct Foe {
    def: &'static str,
    p: P,
    v: P,
}

fn shred(p: P, v: P) -> Foe {
    Foe {
        def: "tshred",
        p,
        v,
    }
}

/// The foes known where they are now, in sight.
fn know(w: &mut World, foes: &[Foe]) {
    for (k, f) in foes.iter().enumerate() {
        let id = 1000 + k as i64;
        let (x, z) = whole(f.p);
        let m = EnemyMem {
            id,
            ty: w.type_of_name(f.def),
            x,
            z,
            seen: w.now,
            vel: (0.0, 0.0),
            moved: 0,
            hp: None,
            svel: f.v,
            smoved: w.frame,
            typed_frame: w.frame,
            bp: None,
            son_frame: 0,
        };
        w.enemies.insert(id, m);
    }
}

fn ask(w: &World, at: P, goal: P, keep: f64, near: f64) -> P {
    let ask = Ask {
        ty: w.type_of_name("tghost").expect("tghost"),
        at: whole(at),
        goal: whole(goal),
        keep,
        near,
        along: 160.0,
        seen_only: true,
    };
    let (x, z) = step(w, &ask);
    (x as f64, z as f64)
}

/// `seconds` of the game: each second the foes are known where they are and one question is asked (the goal from the
/// foes' places), then the unit goes toward the answer at 65 a second while the foes move on; `see` after every tenth
/// of a second.
#[allow(clippy::too_many_arguments)]
fn run(
    w: &mut World,
    ghost: &mut P,
    foes: &mut [Foe],
    seconds: usize,
    goal: &dyn Fn(&[Foe]) -> P,
    keep: f64,
    near: f64,
    see: &mut dyn FnMut(f64, P, &[Foe]),
) {
    for s in 0..seconds {
        know(w, foes);
        let to = ask(w, *ghost, goal(foes), keep, near);
        for k in 1..=10 {
            let left = dist(*ghost, to);
            let go = left.min(6.5);
            if left > 0.0 {
                ghost.0 += (to.0 - ghost.0) / left * go;
                ghost.1 += (to.1 - ghost.1) / left * go;
            }
            for f in foes.iter_mut() {
                f.p.0 += f.v.0 * 0.1;
                f.p.1 += f.v.1 * 0.1;
            }
            see(s as f64 + k as f64 * 0.1, *ghost, foes);
        }
    }
}

#[test]
fn it_stays_where_it_is_well() {
    let mut w = open();
    let a = (2040.0, 2040.0);
    let his = (2290.0, 2040.0);
    know(&mut w, &[shred(his, (0.0, 0.0))]);
    assert_eq!(ask(&w, a, his, 250.0, 250.0), a);
}

#[test]
fn it_follows() {
    let mut w = open();
    let mut g = (1008.0, 2016.0);
    let mut foes = [shred((1258.0, 2016.0), (60.0, 0.0))];
    // the goal the texts give: where the watched unit will be in 2 s
    let goal = |f: &[Foe]| (f[0].p.0 + 2.0 * f[0].v.0, f[0].p.1 + 2.0 * f[0].v.1);
    let mut seen: Vec<(u64, i64)> = Vec::new();
    run(
        &mut w,
        &mut g,
        &mut foes,
        20,
        &goal,
        250.0,
        250.0,
        &mut |t, g, f| {
            if (t - t.round()).abs() < 1e-6 {
                seen.push((t.round() as u64, dist(g, f[0].p).round() as i64));
            }
        },
    );
    assert!(
        seen.iter()
            .filter(|(t, _)| *t >= 5)
            .all(|(_, d)| (200..=400).contains(d)),
        "second, distance: {seen:?}"
    );
}

#[test]
fn a_runner_is_side_stepped() {
    let mut w = open();
    let start = (2016.0, 2016.0);
    let mut g = start;
    let mut foes = [shred((2516.0, 2016.0), (-110.0, 0.0))];
    let goal = |f: &[Foe]| f[0].p;
    let mut nearest = f64::MAX;
    let mut passed: Option<P> = None;
    run(
        &mut w,
        &mut g,
        &mut foes,
        8,
        &goal,
        250.0,
        250.0,
        &mut |_, g, f| {
            nearest = nearest.min(dist(g, f[0].p));
            if passed.is_none() && f[0].p.0 <= g.0 {
                passed = Some(g);
            }
        },
    );
    assert!(nearest >= 75.0 + 19.0, "{nearest}");
    let at = passed.expect("his unit passed it");
    assert!((at.1 - start.1).abs() > (at.0 - start.0).abs(), "{at:?}");
}

#[test]
fn no_pocket() {
    // two walls of 464 elmos from the corner at (2000, 2000), the unit 208 from each, the enemy's unit coming
    // diagonally
    let wall = |x: usize, z: usize| {
        ((123..=125).contains(&x) && (123..=153).contains(&z))
            || ((123..=125).contains(&z) && (123..=153).contains(&x))
    };
    let mut w = field(256, 256, &wall);
    let mut g = (2224.0, 2224.0);
    let v = -60.0 * std::f64::consts::FRAC_1_SQRT_2;
    let mut foes = [shred((2578.0, 2578.0), (v, v))];
    let goal = |f: &[Foe]| f[0].p;
    let mut nearest = f64::MAX;
    run(
        &mut w,
        &mut g,
        &mut foes,
        10,
        &goal,
        250.0,
        250.0,
        &mut |_, g, f| {
            nearest = nearest.min(dist(g, f[0].p));
        },
    );
    assert!(nearest >= 75.0 + 19.0, "{nearest}");
    let inside = g.0 > 2016.0 && g.0 < 2464.0 && g.1 > 2016.0 && g.1 < 2464.0;
    assert!(!inside, "still in the corner at {g:?}");
}

#[test]
fn the_widest_gap() {
    // eight units 40 degrees apart from 0 to 280: the gap from 280 to 360 is twice the others
    let mut w = open();
    let o = (2064.0, 2064.0);
    let mut foes: Vec<Foe> = (0..8)
        .map(|k| {
            let a = (40.0 * k as f64).to_radians();
            shred(
                (o.0 + 300.0 * a.cos(), o.1 + 300.0 * a.sin()),
                (-40.0 * a.cos(), -40.0 * a.sin()),
            )
        })
        .collect();
    let mut g = o;
    let goal = |_: &[Foe]| o;
    let mut left: Option<f64> = None;
    run(
        &mut w,
        &mut g,
        &mut foes,
        7,
        &goal,
        250.0,
        250.0,
        &mut |_, g, f| {
            if left.is_none() && dist(g, o) >= dist(f[0].p, o) {
                let a = (g.1 - o.1).atan2(g.0 - o.0).to_degrees();
                left = Some((a + 360.0) % 360.0);
            }
        },
    );
    let a = left.expect("it left the ring");
    assert!(a > 280.0 && a < 360.0, "left at {a} degrees");
}

#[test]
fn the_distance_is_read() {
    // from a cell's centre (48 i + 24) and from a cell's corner (48 i)
    for start in [(2040.0, 2040.0), (2016.0, 2016.0)] {
        for n in [150.0, 400.0] {
            let mut w = open();
            let mut g = start;
            let mut foes = [shred((start.0 + 250.0, start.1), (0.0, 0.0))];
            let goal = |f: &[Foe]| f[0].p;
            let mut seen: Vec<(u64, i64)> = Vec::new();
            run(
                &mut w,
                &mut g,
                &mut foes,
                15,
                &goal,
                n,
                n,
                &mut |t, g, f| {
                    if (t - t.round()).abs() < 1e-6 {
                        seen.push((t.round() as u64, dist(g, f[0].p).round() as i64));
                    }
                },
            );
            let d = dist(g, foes[0].p);
            assert!(
                d >= 0.8 * n && d <= 1.4 * n,
                "{d} for {n} from {start:?}; second, distance: {seen:?}"
            );
        }
    }
}

/// A wall across a map of 8192 x 2048 at x 3200 to 3248 with one opening at z 320 to 512.
fn long_wall(x: usize, z: usize) -> bool {
    (200..=202).contains(&x) && !(20..32).contains(&z)
}

/// The long wall one terrain cell thick, at a column no lattice centre of 48 lies on.
fn thin_wall(x: usize, z: usize) -> bool {
    x == 200 && !(20..32).contains(&z)
}

#[test]
fn a_long_way() {
    go_far(&long_wall);
}

#[test]
fn a_thin_wall() {
    go_far(&thin_wall);
}

/// From the start to a place 6,000 away behind the wall: there by the opening, the tower outside its floor, never on
/// the wall.
fn go_far(wall: &dyn Fn(usize, usize) -> bool) {
    let mut w = field(512, 128, wall);
    let mut g = (528.0, 1040.0);
    let goal_at = (6544.0, 1040.0);
    // the tower beside the straight way from the start to the opening
    let tower = (1808.0, 800.0);
    let mut foes = [Foe {
        def: "ttower",
        p: tower,
        v: (0.0, 0.0),
    }];
    let goal = |_: &[Foe]| goal_at;
    let mut nearest = f64::MAX;
    let mut walled_at: Option<P> = None;
    run(
        &mut w,
        &mut g,
        &mut foes,
        160,
        &goal,
        250.0,
        50.0,
        &mut |_, g, _| {
            nearest = nearest.min(dist(g, tower));
            if walled_at.is_none() && wall((g.0 / 16.0) as usize, (g.1 / 16.0) as usize) {
                walled_at = Some(g);
            }
        },
    );
    assert!(dist(g, goal_at) <= 200.0, "not there: {g:?}");
    assert!(nearest >= 75.0 + 32.0 + 50.0, "{nearest} from the tower");
    assert_eq!(walled_at, None, "through the wall");
}

#[test]
fn the_same_answer_alone_and_in_parallel() {
    let make = || {
        let mut w = field(512, 128, &long_wall);
        know(&mut w, &[shred((900.0, 900.0), (-60.0, 20.0))]);
        w
    };
    let (a, b) = ((528.0, 1040.0), (6544.0, 1040.0));
    let alone = ask(&make(), a, b, 250.0, 50.0);
    let w = make();
    let beside = crate::terrain::in_parallel(|| ask(&w, a, b, 250.0, 50.0));
    assert_eq!(alone, beside);
    assert_eq!(alone, ask(&w, a, b, 250.0, 50.0));
    assert_ne!(alone, a);
}

fn runtime() -> Runtime {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_ss(T: unit_type, A: point, W: point): point = shadow_step(T, A, W, bar.t_keep_elmos, bar.t_keep_elmos, bar.t_along_elmos, seen)\n";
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
        "[bar]\nthink_s = 1\nt_keep_elmos = 250\nt_along_elmos = 160\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    Runtime::new(loaded).expect("a runtime")
}

#[test]
fn shadow_step_reads_through_the_binding() {
    let mut rt = runtime();
    rt.world = open();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let ty = |n: &str| Val::Ent(binding::TYPE, rt.world.type_of_name(n).unwrap() as i64);
    let pt = |p: P| binding::point(whole(p));
    let t_ss = &rt.program.defines["t_ss"];
    let (a, b) = ((2016.0, 2016.0), (3016.0, 2016.0));
    // no enemy: toward the goal; a flying type: the point S along the straight line; a point that is none: none
    let to = t_ss.call(&ctx, &[ty("tghost"), pt(a), pt(b)]).unwrap();
    assert_eq!(to, pt(ask(&rt.world, a, b, 250.0, 250.0)));
    assert_ne!(to, pt(a));
    assert_eq!(
        t_ss.call(&ctx, &[ty("tplane"), pt(a), pt(b)]).unwrap(),
        pt((2176.0, 2016.0))
    );
    assert_eq!(
        ctx.query(
            binding::Q_SHADOW_STEP,
            &[
                ty("tghost"),
                pt(a),
                Val::None,
                Val::Num(250_000),
                Val::Num(250_000),
                Val::Num(160_000),
                Val::Ent(taclang::compile::TIER_KIND, 0),
            ],
        )
        .unwrap(),
        Val::None
    );
}

/// One measurement, not run by default: `shadow_step` among 200 enemies, its goal far behind a wall (run with
/// --release --ignored --nocapture).
#[test]
#[ignore = "a time measurement"]
fn shadow_step_time_among_200_enemies() {
    use std::time::Instant;
    let mut w = field(512, 512, &|x, z| (300..=302).contains(&x) && z < 400);
    let a = (3216.0, 3216.0);
    let mut seed = 12345u64;
    let mut next = |span: f64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) as f64 / (1u64 << 31) as f64) * span - span / 2.0
    };
    let foes: Vec<Foe> = (0..200)
        .map(|_| {
            let p = (a.0 + next(2600.0), a.1 + next(2600.0));
            shred(p, (next(120.0), next(120.0)))
        })
        .collect();
    know(&mut w, &foes);
    let goal = (7200.0, 3216.0);
    let t0 = Instant::now();
    let first = ask(&w, a, goal, 250.0, 250.0);
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t0 = Instant::now();
    for _ in 0..50 {
        ask(&w, a, goal, 250.0, 250.0);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / 50.0;
    println!("first call with its walk field {first_ms:.2} ms; a call after {ms:.2} ms; {first:?}");
}
