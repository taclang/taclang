// SPDX-License-Identifier: MIT OR Apache-2.0
//! The dead zone: a grid over the map that says, per cell, whether the ground lies under the opponent's long-range fire
//! as far as the player knows. The evidence is the fire our units took (the full states' hits whose attacker was not
//! seen, or was a long-range unit) and the opponent's long-range units and towers the memory holds, each with its
//! reach; every stamp fades over `bar.dz_mem_s`. The texts read it for their units' goals and ways (`dz_hot`,
//! `dz_way_clear`, `dz_last_clear`, `dz_edge`, `dz_detour`, `dz_why`), so that units do not wander into it and probe
//! only its edges to get around. Computed only while `bar.dz` is above 0.
//!
//! The parameters (all `bar.*`, read at every full state; defaults in brackets): `dz` (0: off), `dz_cell_elmos` (200),
//! `dz_every_s` (2: how often the cells are recomputed), `dz_mem_s` (90: a stamp's weight falls linearly to 0 over it),
//! `dz_lr_elmos` (1000: a type is long-range from this ground range on), `dz_pad_elmos` (100: added to a long-range
//! unit's ground range), `dz_hot` (0.3: a cell is hot from this heat on), `dz_hit_w` (0.12: one hit's stamp),
//! `dz_hit_elmos` (200: the cells within this of the hit unit take its stamp), `dz_way_step_elmos` (200: a way is
//! sampled at this step). A remembered
//! frame, its build progress under 1, stamps no reach.
//!
//! A cell's heat is the larger of its reach weight (a remembered long-range unit or tower whose ground range plus the
//! pad covers the cell's centre: a building 1 while remembered, a mobile 1 fading from its last sighting) and its fire
//! weight (a long-range attacker that hit one of ours, at the place it fired from, 1 fading from the hit), plus the sum
//! of the hit stamps on it (`dz_hit_w` fading from each hit).

use std::collections::BTreeMap;

use crate::grid::{last_good, way_holds, Grid};
use crate::protocol::State;
use crate::world::{dist_milli, el, within_milli, World};

/// Why a cell is hot: 0 it is not, 1 a known long-range unit's or tower's reach, 2 a long-range attacker's reach where
/// it fired at us, 3 hits whose attacker was not seen.
pub const CLEAR: u8 = 0;
pub const REACH: u8 = 1;
pub const FIRE: u8 = 2;
pub const BLIND: u8 = 3;

/// The dead zone's state (`World::deadzone`).
#[derive(Debug, Clone, Default)]
pub struct DeadZone {
    /// The cells; 0 of them: not set up.
    pub grid: Grid,
    /// The `now` of the last computation of the cells; `None`: never (every place counts as clear).
    pub at: Option<i64>,
    /// Per cell (row by row, x fastest): why it is hot.
    pub why: Vec<u8>,
    /// The hits stamped while the dead zone is on: the frame, our unit's place, the stamp's weight.
    pub stamps: Vec<(i64, (i64, i64), f64)>,
    /// The long-range attackers that hit one of ours: by id, the frame of the last hit, its place then, its type.
    pub attackers: BTreeMap<i64, (i64, (i64, i64), usize)>,
    /// The searches of the current computation (`edge`, `detour`): by (kind, from cell, to cell), the cell found
    /// (`usize::MAX`: the second point itself). Cleared at every computation.
    cache: SearchCache,
}

/// The searches' cache behind a lock: the decide phase's forms may read the dead zone from several threads at once
/// (`Runtime::decide_threads`); a search is pure, so two threads finding the same key store the same cell.
#[derive(Debug, Default)]
struct SearchCache(std::sync::Mutex<BTreeMap<(u8, usize, usize), Option<usize>>>);

impl Clone for SearchCache {
    fn clone(&self) -> Self {
        SearchCache(std::sync::Mutex::new(self.lock().clone()))
    }
}

impl SearchCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<(u8, usize, usize), Option<usize>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, key: &(u8, usize, usize)) -> Option<Option<usize>> {
        self.lock().get(key).copied()
    }

    fn insert(&self, key: (u8, usize, usize), r: Option<usize>) {
        self.lock().insert(key, r);
    }

    fn clear(&self) {
        self.lock().clear();
    }
}

/// The dead zone's parameters, read from the world's `bar.*` values.
#[derive(Debug, Clone, Copy)]
pub struct DzParams {
    pub on: bool,
    pub cell: i64,
    pub every_s: i64,
    pub mem_s: f64,
    pub lr: f64,
    pub pad: f64,
    pub hot: f64,
    pub hit_w: f64,
    pub hit_r: f64,
    pub step: f64,
}

impl DzParams {
    pub fn of(w: &World) -> DzParams {
        DzParams {
            on: w.bar_param("bar.dz", 0.0) > 0.0,
            cell: (w.bar_param("bar.dz_cell_elmos", 200.0).round() as i64).max(50),
            every_s: (w.bar_param("bar.dz_every_s", 2.0).round() as i64).max(1),
            mem_s: w.bar_param("bar.dz_mem_s", 90.0).max(1.0),
            lr: w.bar_param("bar.dz_lr_elmos", 1000.0),
            pad: w.bar_param("bar.dz_pad_elmos", 100.0),
            hot: w.bar_param("bar.dz_hot", 0.3),
            hit_w: w.bar_param("bar.dz_hit_w", 0.12),
            hit_r: w.bar_param("bar.dz_hit_elmos", 200.0).max(0.0),
            step: w.bar_param("bar.dz_way_step_elmos", 200.0).max(25.0),
        }
    }
}

/// A type the dead zone counts as long-range: armed against the ground, on the ground, its ground range at least
/// `lr`.
fn long_range(w: &World, ty: usize, lr: f64) -> bool {
    let d = &w.types[ty].def;
    d.weapons > 0 && d.ground_range >= lr && d.ground_range > 0.0 && d.dps > 0.0 && !d.air
}

const NONE_CELL: usize = usize::MAX;

impl DeadZone {
    /// The cell of a place, clamped into the grid (for the searches' ends).
    fn idx_clamped(&self, p: (i64, i64)) -> usize {
        let g = self.grid;
        let cx = (p.0.max(0) / g.cell).min(g.nx as i64 - 1) as usize;
        let cz = (p.1.max(0) / g.cell).min(g.nz as i64 - 1) as usize;
        cz * g.nx + cx
    }

    fn hot_i(&self, i: usize) -> bool {
        self.why[i] != CLEAR
    }

    /// Why the place's cell is hot (`CLEAR` before the first computation, or off the grid).
    pub fn why_at(&self, p: (i64, i64)) -> u8 {
        if self.at.is_none() {
            return CLEAR;
        }
        self.grid.index(p).map_or(CLEAR, |i| self.why[i])
    }

    pub fn hot(&self, p: (i64, i64)) -> bool {
        self.why_at(p) != CLEAR
    }

    /// The way from `a` to `b` enters no hot ground (`grid::way_holds`).
    pub fn way_clear(&self, a: (i64, i64), b: (i64, i64), step: f64) -> bool {
        way_holds(a, b, step, |p| !self.hot(p))
    }

    /// The last clear point of the way before it enters hot ground (`grid::last_good`).
    pub fn last_clear(&self, a: (i64, i64), b: (i64, i64), step: f64) -> (i64, i64) {
        last_good(a, b, step, |p| !self.hot(p))
    }

    /// The cells next to a cell (8-connected), on the grid.
    fn neighbours(&self, i: usize) -> impl Iterator<Item = (usize, i64)> + '_ {
        let (nx, nz) = (self.grid.nx as i64, self.grid.nz as i64);
        let (cx, cz) = ((i % self.grid.nx) as i64, (i / self.grid.nx) as i64);
        (-1i64..=1).flat_map(move |dz| {
            (-1i64..=1).filter_map(move |dx| {
                let (x, z) = (cx + dx, cz + dz);
                ((dx, dz) != (0, 0) && x >= 0 && z >= 0 && x < nx && z < nz).then(|| {
                    (
                        (z * nx + x) as usize,
                        if dx != 0 && dz != 0 { 14 } else { 10 },
                    )
                })
            })
        })
    }

    /// The clear cell nearest a place (its own when clear); ties: the lower index.
    fn nearest_clear(&self, p: (i64, i64)) -> Option<usize> {
        let own = self.idx_clamped(p);
        if !self.hot_i(own) {
            return Some(own);
        }
        (0..self.why.len())
            .filter(|i| !self.hot_i(*i))
            .min_by_key(|i| (dist_milli(p, self.grid.centre(*i)), *i))
    }

    /// A prober's place: of the clear cells it can reach from `p` without crossing hot ground (8-connected; from the
    /// clear cell nearest `p` where `p` is hot), those beside a hot cell, the one nearest `toward` (ties: the lower
    /// index), its centre. `None` before the first computation, without a hot cell beside that ground, or with no clear
    /// cell at all.
    pub fn edge(&self, p: (i64, i64), toward: (i64, i64)) -> Option<(i64, i64)> {
        self.at?;
        let start = self.nearest_clear(p)?;
        let goal = self.idx_clamped(toward);
        let key = (0u8, start, goal);
        if let Some(r) = self.cache.get(&key) {
            return r.map(|i| self.grid.centre(i));
        }
        let mut seen = vec![false; self.why.len()];
        let mut stack = vec![start];
        seen[start] = true;
        let mut best: Option<(i64, usize)> = None;
        while let Some(i) = stack.pop() {
            let mut beside = false;
            for (j, _) in self.neighbours(i) {
                if self.hot_i(j) {
                    beside = true;
                } else if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
            if beside {
                let d = dist_milli(self.grid.centre(i), toward);
                if best.is_none_or(|(e, k)| (d, i) < (e, k)) {
                    best = Some((d, i));
                }
            }
        }
        let r = best.map(|(_, i)| i);
        self.cache.insert(key, r);
        r.map(|i| self.grid.centre(i))
    }

    /// A way point around the hot ground: the shortest way from `a`'s cell to `b`'s over clear cells (8-connected, a
    /// diagonal step 1.4 cells; `a`'s own cell may be hot), and on it the farthest cell whose straight way from `a`'s
    /// cell's centre is clear; its centre, or `b` itself where that is `b`'s cell. `None` before the first computation,
    /// where `b` is hot, or where no such way exists.
    pub fn detour(&self, a: (i64, i64), b: (i64, i64), step: f64) -> Option<(i64, i64)> {
        self.at?;
        if self.hot(b) {
            return None;
        }
        let (sa, sb) = (self.idx_clamped(a), self.idx_clamped(b));
        let key = (1u8, sa, sb);
        let cached = self.cache.get(&key);
        let r = match cached {
            Some(r) => r,
            None => {
                let r = self.detour_cell(sa, sb, step);
                self.cache.insert(key, r);
                r
            }
        };
        r.map(|i| {
            if i == NONE_CELL {
                b
            } else {
                self.grid.centre(i)
            }
        })
    }

    fn detour_cell(&self, sa: usize, sb: usize, step: f64) -> Option<usize> {
        if sa == sb {
            return Some(NONE_CELL);
        }
        let n = self.why.len();
        let mut cost = vec![i64::MAX; n];
        let mut from = vec![NONE_CELL; n];
        let mut open = std::collections::BTreeSet::new();
        cost[sa] = 0;
        open.insert((0i64, sa));
        while let Some((c, i)) = open.pop_first() {
            if i == sb {
                break;
            }
            if c > cost[i] {
                continue;
            }
            for (j, w) in self.neighbours(i) {
                if self.hot_i(j) {
                    continue;
                }
                let cj = c + w;
                if cj < cost[j] {
                    cost[j] = cj;
                    from[j] = i;
                    open.insert((cj, j));
                }
            }
        }
        if cost[sb] == i64::MAX {
            return None;
        }
        let mut path = vec![sb];
        while let Some(&last) = path.last() {
            if last == sa {
                break;
            }
            path.push(from[last]);
        }
        path.reverse();
        let a = self.grid.centre(sa);
        // The farthest cell of the way seen clear from the start's centre (the way's second cell at least).
        let pick = path
            .iter()
            .skip(1)
            .rev()
            .find(|&&c| self.way_clear(a, self.grid.centre(c), step))
            .copied()
            .unwrap_or(path[1.min(path.len() - 1)]);
        Some(if pick == sb { NONE_CELL } else { pick })
    }
}

impl World {
    /// The full state's hits on our units, as the dead zone's evidence (nothing while `bar.dz` is 0): a hit whose
    /// attacker was not seen, or whose attacker's type is long-range, stamps our unit's place; a long-range attacker
    /// seen with its place is kept with that place.
    pub fn dz_take_hits(&mut self, st: &State) {
        let p = DzParams::of(self);
        if !p.on {
            return;
        }
        let keep = self.frames(p.mem_s);
        for h in &st.hits {
            if h.damage <= 0.0 {
                continue;
            }
            let Some(u) = self.units.get(&h.unit) else {
                continue;
            };
            let pos = (u.x, u.z);
            let at = h.attacker_at.map(|(x, z)| (el(x), el(z)));
            let aty = h
                .attacker_def
                .as_deref()
                .and_then(|n| self.enemy_type_of_name(n));
            let lr = aty.is_some_and(|t| long_range(self, t, p.lr));
            if let (true, Some(a), Some(t), Some(id)) = (lr, at, aty, h.attacker) {
                self.deadzone.attackers.insert(id, (h.frame, a, t));
            }
            if at.is_none() || lr {
                self.deadzone.stamps.push((h.frame, pos, p.hit_w));
            }
        }
        let since = st.frame - keep;
        self.deadzone.stamps.retain(|(f, _, _)| *f >= since);
        self.deadzone.attackers.retain(|_, (f, _, _)| *f >= since);
    }

    /// The dead zone at a full state (`World::update`'s last step): every `dz_every_s` the cells' heat and verdicts;
    /// nothing while `bar.dz` is 0.
    pub fn dz_update(&mut self) {
        let p = DzParams::of(self);
        if !p.on || self.map.0 <= 0 || self.map.1 <= 0 {
            return;
        }
        if self.deadzone.grid.cell != p.cell || self.deadzone.grid.nx == 0 {
            let grid = Grid::over(self.map, p.cell);
            let old = std::mem::take(&mut self.deadzone);
            self.deadzone = DeadZone {
                grid,
                why: vec![CLEAR; grid.len()],
                stamps: old.stamps,
                attackers: old.attackers,
                ..Default::default()
            };
        }
        let now = self.now;
        if self.deadzone.at.is_some_and(|a| now - a < p.every_s) {
            return;
        }
        self.dz_compute(&p);
    }

    /// The cells' heat and verdicts now.
    fn dz_compute(&mut self, p: &DzParams) {
        let (now, frame, fps) = (self.now, self.frame, self.fps.max(1));
        let dz = &self.deadzone;
        let grid = dz.grid;
        let n = dz.why.len();
        let mut reach = vec![0.0f64; n];
        let mut fire = vec![0.0f64; n];
        let mut blind = vec![0.0f64; n];
        let fade = |age_s: f64| (1.0 - age_s.max(0.0) / p.mem_s).max(0.0);
        // The cells whose centre lies within r of a place.
        let cells = move |at: (i64, i64), r: f64| {
            let rm = (r * 1000.0).round() as i64;
            grid.around(at, r)
                .filter(move |&i| within_milli(at, grid.centre(i), rm))
        };
        for m in self.enemies.values() {
            let Some(t) = m.ty else { continue };
            if !long_range(self, t, p.lr) {
                continue;
            }
            // a frame the memory knows to be unfinished has no gun yet
            if m.bp.is_some_and(|b| b < 1.0) {
                continue;
            }
            let d = &self.types[t].def;
            let w = if d.speed <= 0.0 {
                1.0
            } else {
                fade((now - m.seen) as f64)
            };
            if w > 0.0 {
                for i in cells((m.x, m.z), d.ground_range + p.pad) {
                    reach[i] = reach[i].max(w);
                }
            }
        }
        for (f, at, t) in dz.attackers.values() {
            let w = fade((frame - f) as f64 / fps as f64);
            if w > 0.0 {
                for i in cells(*at, self.types[*t].def.ground_range + p.pad) {
                    fire[i] = fire[i].max(w);
                }
            }
        }
        for (f, at, wt) in &dz.stamps {
            let w = wt * fade((frame - f) as f64 / fps as f64);
            if w > 0.0 {
                for i in cells(*at, p.hit_r) {
                    blind[i] += w;
                }
            }
        }
        let mut heat = vec![0.0f64; n];
        let mut why = vec![CLEAR; n];
        for i in 0..n {
            heat[i] = reach[i].max(fire[i]) + blind[i];
            why[i] = if heat[i] < p.hot {
                CLEAR
            } else if reach[i] >= fire[i] && reach[i] >= blind[i] {
                REACH
            } else if fire[i] >= blind[i] {
                FIRE
            } else {
                BLIND
            };
        }
        self.deadzone.why = why;
        self.deadzone.at = Some(now);
        self.deadzone.cache.clear();
    }
}
