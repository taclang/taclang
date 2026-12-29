// SPDX-License-Identifier: MIT OR Apache-2.0
//! `shadow_step(T, A, W, N, K, S, tier)`: the next place for a unit of type T that stands at A, wants to be near W and
//! must not be met (the way finding of a spy such as the Ghost: shadowing, a long way there, the way home). N is the
//! distance it keeps from every enemy unit, K the nearness to W beyond which nearer is no better, S how far along its
//! way the place lies; A itself where staying is as good.
//!
//! Over a lattice of `CELL` elmos around A: per moment of the next `bar.gho_ahead_s` seconds how far each cell lies
//! inside an enemy's floor (its radius, `bar.gho_floor_elmos` and `bar.gho_margin_elmos`) and inside N, the enemies
//! moved by their velocities; a Dijkstra from A whose steps cost their time, more inside those rings; and each reached
//! cell's worth as the place to stand (the way there, the distance left to W, the rings it would stand in, and whether
//! it is a pocket with few ways out). Nothing is closed by an enemy: a surrounded unit leaves through the widest gap.
//! Staying is judged at A itself, not at its cell's centre. A cell passes by the terrain cell at its centre, an edge
//! between two cells and the straight line to the answer by every terrain cell under them (A's own terrain cell left
//! out), so a thin wall still stops a way.
//!
//! A pure function of the world as taken in. Every tie goes to the lower cell index (z outer, x inner).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use crate::protocol::TerrainMsg;
use crate::terrain::{Areas, Snap};
use crate::world::{toward, Mobility, World};

/// The side of a cell in elmos (a smaller one makes a call among many enemies slow).
const CELL: f64 = 48.0;
/// The step of a pocket test's look along a bearing, elmos.
const LOOK: f64 = 32.0;
/// The seconds between two moments of the clearance.
const MOMENT_S: f64 = 0.5;
/// An unreached cell of a walk field (terrain.rs), in thousandths of an elmo.
const WALK_UNREACHED: i32 = 1_000_000_000;

/// cos and sin of 22.5 degrees, and of 45.
const C1: f64 = 0.923_879_532_511_286_7;
const S1: f64 = 0.382_683_432_365_089_8;
const R2: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The 16 bearings of the pocket test, as constants so every platform looks along the same lines.
const BEARINGS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (C1, S1),
    (R2, R2),
    (S1, C1),
    (0.0, 1.0),
    (-S1, C1),
    (-R2, R2),
    (-C1, S1),
    (-1.0, 0.0),
    (-C1, -S1),
    (-R2, -R2),
    (-S1, -C1),
    (0.0, -1.0),
    (S1, -C1),
    (R2, -R2),
    (C1, -S1),
];

/// What `shadow_step` is asked: the type, where it stands, the place it wants to be near, the distances N, K and S in
/// elmos, and whether only the enemies in sight count.
pub struct Ask {
    pub ty: usize,
    pub at: (i64, i64),
    pub goal: (i64, i64),
    pub keep: f64,
    pub near: f64,
    pub along: f64,
    pub seen_only: bool,
}

/// An enemy unit that counts: its place and velocity, the floor around it and the distance kept from it.
struct Foe {
    x: f64,
    z: f64,
    vx: f64,
    vz: f64,
    floor: f64,
    near: f64,
}

/// The parameters (`bar.gho_*`).
struct Params {
    floor: f64,
    margin: f64,
    ahead: f64,
    fresh: f64,
    window: f64,
    in_w: f64,
    short_w: f64,
    goal_w: f64,
    open: f64,
    open_n: f64,
    pocket_s: f64,
    home_s: f64,
    gain_s: f64,
}

impl Params {
    fn of(w: &World) -> Params {
        Params {
            floor: w.bar_param("bar.gho_floor_elmos", 75.0),
            margin: w.bar_param("bar.gho_margin_elmos", 50.0),
            ahead: w.bar_param("bar.gho_ahead_s", 4.0).max(0.0),
            fresh: w.bar_param("bar.gho_fresh_s", 20.0),
            window: w.bar_param("bar.gho_window_elmos", 1200.0).max(CELL),
            in_w: w.bar_param("bar.gho_in_w", 20.0),
            short_w: w.bar_param("bar.gho_short_w", 4.0),
            goal_w: w.bar_param("bar.gho_goal_w", 1.5),
            open: w.bar_param("bar.gho_open_elmos", 400.0).max(0.0),
            open_n: w.bar_param("bar.gho_open_n", 6.0),
            pocket_s: w.bar_param("bar.gho_pocket_s", 6.0),
            home_s: w.bar_param("bar.gho_home_s", 2.0),
            gain_s: w.bar_param("bar.gho_gain_s", 0.3),
        }
    }
}

/// The ground the type stands on: its movement class, the class's areas and the area of A.
struct Ground {
    class: String,
    areas: Arc<Areas>,
    area: u32,
}

/// A rectangle of the lattice's cells: the first column and row (in the map's cells), its width and height.
#[derive(Clone, Copy)]
struct Rect {
    x0: i64,
    z0: i64,
    nx: usize,
    nz: usize,
}

impl Rect {
    fn len(&self) -> usize {
        self.nx * self.nz
    }

    /// The index of the map's cell (ix, iz); none outside the rectangle.
    fn index(&self, ix: i64, iz: i64) -> Option<usize> {
        let (x, z) = (ix - self.x0, iz - self.z0);
        (x >= 0 && z >= 0 && (x as usize) < self.nx && (z as usize) < self.nz)
            .then(|| z as usize * self.nx + x as usize)
    }

    /// The map's cell of an index.
    fn cell(&self, i: usize) -> (i64, i64) {
        (
            self.x0 + (i % self.nx) as i64,
            self.z0 + (i / self.nx) as i64,
        )
    }
}

/// The cell of a coordinate, and a cell's centre.
fn cell_of(v: f64) -> i64 {
    (v / CELL).floor() as i64
}

fn centre(i: i64) -> f64 {
    (i as f64 + 0.5) * CELL
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The enemy units that count for a unit at `a`: those known at the tier that do not fly, within the window plus 600; a
/// unit that can move (a radar blip too) only while its sighting is fresh, a building always.
fn foes(w: &World, p: &Params, a: (f64, f64), keep: f64, seen_only: bool) -> Vec<Foe> {
    let mut out = Vec::new();
    for m in w.enemies_at(seen_only) {
        let def = m.ty.and_then(|t| w.types.get(t)).map(|t| &t.def);
        if def.is_some_and(|d| d.air) {
            continue;
        }
        let age = w.now - m.seen;
        let moves = def.is_none_or(|d| d.speed > 0.0);
        if moves && age as f64 > p.fresh {
            continue;
        }
        let (x, z) = (m.x as f64, m.z as f64);
        if dist(a, (x, z)) > p.window + 600.0 {
            continue;
        }
        let radius = def.map(|d| d.radius).filter(|r| *r > 0.0).unwrap_or(32.0);
        let floor = p.floor + radius + p.margin;
        let (vx, vz) = if age <= 2 {
            m.velocity().unwrap_or((0.0, 0.0))
        } else {
            (0.0, 0.0)
        };
        out.push(Foe {
            x,
            z,
            vx,
            vz,
            floor,
            near: keep.max(floor),
        });
    }
    out
}

/// The next place (see the module's text).
pub fn step(w: &World, ask: &Ask) -> (i64, i64) {
    let def = &w.types[ask.ty].def;
    if def.air {
        return toward(ask.at, ask.goal, (ask.along * 1000.0).round() as i64, w.map);
    }
    if def.speed <= 0.0 {
        return ask.at;
    }
    let speed = def.speed;
    let p = Params::of(w);
    let a = (ask.at.0 as f64, ask.at.1 as f64);
    let goal = (ask.goal.0 as f64, ask.goal.1 as f64);
    let grid = w.terrain.grid.clone();
    let terrain_size = grid.as_ref().map_or((0.0, 0.0), |g| {
        ((g.nx as i64 * g.cell) as f64, (g.nz as i64 * g.cell) as f64)
    });
    let map = if w.map.0 > 0 && w.map.1 > 0 {
        (w.map.0 as f64, w.map.1 as f64)
    } else {
        terrain_size
    };
    if map.0 <= 0.0 || map.1 <= 0.0 {
        return ask.at;
    }

    // the ground: the area of A in the type's movement class (no terrain or an unknown class: every cell passes)
    let Some((ground, goal)) = ground_of(w, ask.ty, a, goal) else {
        return ask.at;
    };
    let land = Land {
        own_ground: cell_under(grid.as_deref(), ask.at.0 as f64, ask.at.1 as f64),
        grid: grid.as_deref(),
        ground: ground.as_ref(),
    };
    let look = Look::new(&p, a, goal, map, &land, speed);
    let clear = clearance(w, &p, ask, &look);
    let way = cheapest(&p, ask, &look, &land, &clear);
    let Some(best) = best_cell(w, &p, ask, &look, &land, &clear, &way) else {
        return ask.at;
    };
    point_on_way(ask, &look, &land, &clear, &way, best)
}

/// The ground of A in the type's movement class, and the goal put on it where it lies off it; no ground without
/// terrain or a known class. `None`: A stands on none, or the goal's way to it is not found, and the unit stays.
fn ground_of(
    w: &World,
    ty: usize,
    a: (f64, f64),
    mut goal: (f64, f64),
) -> Option<(Option<Ground>, (f64, f64))> {
    let snap = Snap::of(w);
    let class = match w.mobility(ty) {
        Mobility::Class(c) if w.terrain.known() => Some(c),
        _ => None,
    };
    let Some((class, areas)) = class.and_then(|c| w.terrain.areas(&c).map(|ar| (c, ar))) else {
        return Some((None, goal));
    };
    let area = w.terrain.area_at(&areas, a.0, a.1, snap.unit);
    if area == 0 {
        return None;
    }
    if w.terrain.area_at(&areas, goal.0, goal.1, snap.elmos) != area {
        goal = w.terrain.area_point(&class, a, goal, 2000.0, snap.unit)?;
    }
    Some((Some(Ground { class, areas, area }), goal))
}

/// The terrain's cell of a place.
fn cell_under(grid: Option<&TerrainMsg>, x: f64, z: f64) -> Option<usize> {
    let g = grid?;
    if x < 0.0 || z < 0.0 {
        return None;
    }
    let (ix, iz) = ((x / g.cell as f64) as usize, (z / g.cell as f64) as usize);
    (ix < g.nx && iz < g.nz).then(|| iz * g.nx + ix)
}

/// The terrain as a way reads it: the grid, the type's ground on it and the terrain cell of A.
struct Land<'a> {
    grid: Option<&'a TerrainMsg>,
    ground: Option<&'a Ground>,
    own_ground: Option<usize>,
}

impl Land<'_> {
    fn cell(&self, x: f64, z: f64) -> Option<usize> {
        cell_under(self.grid, x, z)
    }

    /// A place under a straight line: on A's own terrain cell, or on one of A's area.
    fn under(&self, x: f64, z: f64) -> bool {
        match self.ground {
            None => true,
            Some(g) => self
                .cell(x, z)
                .is_some_and(|k| Some(k) == self.own_ground || g.areas.label[k] == g.area),
        }
    }

    /// The straight line between two places, looked at every 8 elmos.
    fn line(&self, from: (f64, f64), to: (f64, f64)) -> bool {
        let n = (dist(from, to) / 8.0).ceil().max(1.0) as usize;
        (0..=n).all(|k| {
            let t = k as f64 / n as f64;
            self.under(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
        })
    }
}

/// The lattice around A: the window's cells (the way and the places), the padded ones the pocket test looks into,
/// which of them pass, and the moments of the look ahead.
struct Look {
    a: (f64, f64),
    /// Where it wants to be near (put onto its ground).
    goal: (f64, f64),
    /// A's cell, in the map's cells and as the window's index.
    own: (i64, i64),
    src: usize,
    win: Rect,
    all: Rect,
    /// Per padded cell: does it pass?
    passes: Vec<bool>,
    /// Per window cell: its index among the padded ones.
    padded: Vec<usize>,
    speed: f64,
    ahead: f64,
    moments: usize,
}

impl Look {
    fn new(
        p: &Params,
        a: (f64, f64),
        goal: (f64, f64),
        map: (f64, f64),
        land: &Land,
        speed: f64,
    ) -> Look {
        let (cols, rows) = ((map.0 / CELL).ceil() as i64, (map.1 / CELL).ceil() as i64);
        let own = (
            cell_of(a.0).clamp(0, cols - 1),
            cell_of(a.1).clamp(0, rows - 1),
        );
        let (x0, x1) = (
            cell_of(a.0 - p.window).max(0).min(own.0),
            cell_of(a.0 + p.window).min(cols - 1).max(own.0),
        );
        let (z0, z1) = (
            cell_of(a.1 - p.window).max(0).min(own.1),
            cell_of(a.1 + p.window).min(rows - 1).max(own.1),
        );
        let win = Rect {
            x0,
            z0,
            nx: (x1 - x0 + 1) as usize,
            nz: (z1 - z0 + 1) as usize,
        };
        let pad = (p.open / CELL).ceil() as i64 + 1;
        let all = Rect {
            x0: x0 - pad,
            z0: z0 - pad,
            nx: win.nx + 2 * pad as usize,
            nz: win.nz + 2 * pad as usize,
        };
        let passes: Vec<bool> = (0..all.len())
            .map(|i| {
                let (ix, iz) = all.cell(i);
                let (cx, cz) = (centre(ix), centre(iz));
                if ix < 0 || iz < 0 || cx >= map.0 || cz >= map.1 {
                    return false;
                }
                match land.ground {
                    None => true,
                    Some(g) => land
                        .cell(cx, cz)
                        .is_some_and(|k| g.areas.label[k] == g.area),
                }
            })
            .collect();
        // each window cell's index among the padded ones
        let padded: Vec<usize> = (0..win.len())
            .map(|i| {
                let (ix, iz) = win.cell(i);
                (iz - all.z0) as usize * all.nx + (ix - all.x0) as usize
            })
            .collect();
        Look {
            a,
            goal,
            own,
            src: win.index(own.0, own.1).expect("A's cell in the window"),
            win,
            all,
            passes,
            padded,
            speed,
            ahead: p.ahead,
            moments: (p.ahead / MOMENT_S).ceil() as usize + 1,
        }
    }

    /// The moment nearest to t seconds ahead.
    fn moment_of(&self, t: f64) -> usize {
        ((t.min(self.ahead) / MOMENT_S).round() as usize).min(self.moments - 1)
    }

    fn open_cell(&self, ix: i64, iz: i64) -> bool {
        (ix, iz) == self.own || self.all.index(ix, iz).is_some_and(|c| self.passes[c])
    }
}

/// How far inside an enemy's floor and inside the distance kept each moment's cells lie, and A itself over all
/// moments.
struct Clearance {
    inside: Vec<f64>,
    short: Vec<f64>,
    /// What staying costs: the largest over all moments.
    here_short: f64,
    here_in: f64,
}

fn clearance(w: &World, p: &Params, ask: &Ask, look: &Look) -> Clearance {
    let (a, all, moments) = (look.a, look.all, look.moments);
    let mut inside = vec![0.0f64; moments * all.len()];
    let mut short = vec![0.0f64; moments * all.len()];
    let (mut here_short, mut here_in) = (0.0f64, 0.0f64);
    for f in foes(w, p, a, ask.keep, ask.seen_only) {
        for k in 0..moments {
            let t = (k as f64 * MOMENT_S).min(p.ahead);
            let (px, pz) = (f.x + f.vx * t, f.z + f.vz * t);
            let d = dist(a, (px, pz));
            here_short = here_short.max(f.near - d);
            here_in = here_in.max(f.floor - d);
            let ix0 = cell_of(px - f.near).max(all.x0);
            let ix1 = cell_of(px + f.near).min(all.x0 + all.nx as i64 - 1);
            let iz0 = cell_of(pz - f.near).max(all.z0);
            let iz1 = cell_of(pz + f.near).min(all.z0 + all.nz as i64 - 1);
            for iz in iz0..=iz1 {
                for ix in ix0..=ix1 {
                    let d = dist((centre(ix), centre(iz)), (px, pz));
                    if d >= f.near {
                        continue;
                    }
                    let Some(c) = all.index(ix, iz) else { continue };
                    let at = k * all.len() + c;
                    short[at] = short[at].max(f.near - d);
                    inside[at] = inside[at].max(f.floor - d);
                }
            }
        }
    }
    Clearance {
        inside,
        short,
        here_short,
        here_in,
    }
}

/// The cheapest ways from A's cell: per window cell its cost in seconds, the seconds and elmos to it, and the cell
/// before it.
struct Way {
    cost: Vec<f64>,
    secs: Vec<f64>,
    length: Vec<f64>,
    prev: Vec<usize>,
}

/// Dijkstra from A's cell, 8 neighbours, no corner cut; the steps from A's cell are as long as from A.
fn cheapest(p: &Params, ask: &Ask, look: &Look, land: &Land, clear: &Clearance) -> Way {
    let (a, src, win, all, speed) = (look.a, look.src, look.win, look.all, look.speed);
    let floor = (p.floor + p.margin).max(1.0);
    let keep = ask.keep.max(1.0);
    let mut cost = vec![f64::INFINITY; win.len()];
    let mut secs = vec![0.0f64; win.len()];
    let mut length = vec![0.0f64; win.len()];
    let mut prev = vec![usize::MAX; win.len()];
    let mut heap = BinaryHeap::new();
    cost[src] = 0.0;
    heap.push(Reverse((0u64, src)));
    while let Some(Reverse((bits, i))) = heap.pop() {
        if bits != cost[i].to_bits() {
            continue;
        }
        let (ix, iz) = win.cell(i);
        for dz in -1i64..=1 {
            for dx in -1i64..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let Some(j) = win.index(ix + dx, iz + dz) else {
                    continue;
                };
                if !look.open_cell(ix + dx, iz + dz) {
                    continue;
                }
                let diagonal = dx != 0 && dz != 0;
                if diagonal && !(look.open_cell(ix + dx, iz) && look.open_cell(ix, iz + dz)) {
                    continue;
                }
                let to = (centre(ix + dx), centre(iz + dz));
                let len = if i == src {
                    dist(a, to)
                } else if diagonal {
                    CELL * std::f64::consts::SQRT_2
                } else {
                    CELL
                };
                let s = len / speed;
                let t = secs[i] + s;
                let at = look.moment_of(t) * all.len() + look.padded[j];
                let next = cost[i]
                    + s * (1.0 + p.in_w * clear.inside[at] / floor + clear.short[at] / keep);
                if next < cost[j] && land.line((centre(ix), centre(iz)), to) {
                    cost[j] = next;
                    secs[j] = t;
                    length[j] = length[i] + len;
                    prev[j] = i;
                    heap.push(Reverse((next.to_bits(), j)));
                }
            }
        }
    }
    Way {
        cost,
        secs,
        length,
        prev,
    }
}

/// The cell that is the best place to stand, by its worth in seconds (the smallest wins); `None` where staying is as
/// good.
fn best_cell(
    w: &World,
    p: &Params,
    ask: &Ask,
    look: &Look,
    land: &Land,
    clear: &Clearance,
    way: &Way,
) -> Option<usize> {
    let (a, src, win, all, speed, moments) = (
        look.a,
        look.src,
        look.win,
        look.all,
        look.speed,
        look.moments,
    );
    let goal = look.goal;
    // the distance left to the goal: straight where the goal is in the window, else along the ground, from the goal put
    // on a lattice of 512 (a field is made anew only every 512 elmos)
    let walk = match land.ground {
        Some(g) if dist(a, goal) > p.window - 200.0 => {
            let lattice = |v: f64| ((v / 512.0).floor() + 0.5) * 512.0;
            w.terrain
                .area_point(
                    &g.class,
                    a,
                    (lattice(goal.0), lattice(goal.1)),
                    2000.0,
                    Snap::of(w).unit,
                )
                .and_then(|q| land.cell(q.0, q.1))
                .and_then(|s| w.terrain.walk_field(&g.class, s))
        }
        _ => None,
    };
    let left = |c: (f64, f64)| -> f64 {
        walk.as_ref()
            .zip(land.cell(c.0, c.1))
            .and_then(|(f, k)| f.dist.get(k).copied())
            .filter(|&d| d < WALK_UNREACHED)
            .map_or_else(|| dist(c, goal), |d| d as f64 / 1000.0)
    };

    // the worth of a cell as the place to stand
    let looks = (p.open / LOOK).floor() as usize;
    let last = (moments - 1) * all.len();
    let start = (w.start.0 as f64, w.start.1 as f64);
    let worth = |i: usize| -> f64 {
        let (ix, iz) = win.cell(i);
        let c = (centre(ix), centre(iz));
        // A's own cell is judged at A itself; the pocket test is the cell's
        let stands = if i == src { a } else { c };
        let mut v = way.cost[i] + p.goal_w * (left(stands) - ask.near).max(0.0) / speed;
        let (mut worst_short, mut worst_in) = (0.0f64, 0.0f64);
        if i == src {
            (worst_short, worst_in) = (clear.here_short, clear.here_in);
        } else {
            for k in look.moment_of(way.secs[i])..moments {
                let at = k * all.len() + look.padded[i];
                worst_short = worst_short.max(clear.short[at]);
                worst_in = worst_in.max(clear.inside[at]);
            }
        }
        v += p.short_w * worst_short / speed + p.in_w * worst_in / speed;
        let mut open = [false; 16];
        for (b, bearing) in BEARINGS.iter().enumerate() {
            open[b] = (1..=looks).all(|n| {
                let d = n as f64 * LOOK;
                all.index(cell_of(c.0 + bearing.0 * d), cell_of(c.1 + bearing.1 * d))
                    .is_some_and(|q| look.passes[q] && clear.inside[last + q] <= 0.0)
            });
        }
        let ways = open.iter().filter(|o| **o).count() as f64;
        if p.open_n > 0.0 {
            v += p.pocket_s * (p.open_n - ways).max(0.0) / p.open_n;
        }
        let home = (start.0 - c.0, start.1 - c.1);
        if home != (0.0, 0.0) {
            let mut best = (0, f64::NEG_INFINITY);
            for (b, bearing) in BEARINGS.iter().enumerate() {
                let dot = bearing.0 * home.0 + bearing.1 * home.1;
                if dot > best.1 {
                    best = (b, dot);
                }
            }
            if !(0..5).any(|k| open[(best.0 + 14 + k) % 16]) {
                v += p.home_s;
            }
        }
        v
    };
    let here = worth(src);
    let mut best = (src, here);
    for i in 0..win.len() {
        if way.cost[i].is_finite() && i != src {
            let v = worth(i);
            if v < best.1 || (v == best.1 && i < best.0) {
                best = (i, v);
            }
        }
    }
    (best.0 != src && here - best.1 >= p.gain_s).then_some(best.0)
}

/// Back along the way: the farthest cell at most S along it whose straight line from A stays on A's ground and enters
/// no floor that A is not in, at the moments the unit is there (d / speed to 1 s later).
fn point_on_way(
    ask: &Ask,
    look: &Look,
    land: &Land,
    clear: &Clearance,
    way: &Way,
    best: usize,
) -> (i64, i64) {
    let (a, src, win, all, own, speed) =
        (look.a, look.src, look.win, look.all, look.own, look.speed);
    let mut cells = vec![best];
    let mut cur = best;
    while cur != src {
        cur = way.prev[cur];
        cells.push(cur);
    }
    cells.reverse();
    let stands_clear = |to: (f64, f64)| -> bool {
        let far = dist(a, to);
        let n = (far / 8.0).ceil().max(1.0) as usize;
        (0..=n).all(|k| {
            let t = k as f64 / n as f64;
            let (x, z) = (a.0 + (to.0 - a.0) * t, a.1 + (to.1 - a.1) * t);
            let (ix, iz) = (cell_of(x), cell_of(z));
            if (ix, iz) == own {
                return true;
            }
            let arrives = far * t / speed;
            land.under(x, z)
                && all.index(ix, iz).is_some_and(|c| {
                    (look.moment_of(arrives)..=look.moment_of(arrives + 1.0)).all(|m| {
                        clear.inside[m * all.len() + c] <= 0.0
                            || clear.inside[m * all.len() + look.padded[src]] > 0.0
                    })
                })
        })
    };
    let place = |i: usize| {
        let (ix, iz) = win.cell(i);
        (centre(ix), centre(iz))
    };
    let chosen = cells
        .iter()
        .skip(1)
        .rev()
        .copied()
        .find(|&i| way.length[i] <= ask.along && stands_clear(place(i)))
        .unwrap_or(cells[1]);
    let q = place(chosen);
    (q.0.round() as i64, q.1.round() as i64)
}
