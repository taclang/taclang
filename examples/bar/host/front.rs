// SPDX-License-Identifier: MIT OR Apache-2.0
//! The front line: a grid over the map that says, per cell, whether the ground is ours as far as the player knows: our
//! armed strength there against the opponent's as known, a known tower's reach, and ground of the opponent's half no
//! unit of ours has seen lately. The texts read it for their builders' jobs and ways (`fl_secure`, `fl_secure_way`,
//! `fl_last_secure`, `fl_haven`, `fl_tower`, `fl_why`, `fl_lost_job`). Computed only while `bar.fl` is above 0.
//!
//! The parameters (all `bar.*`, read at every update; defaults in brackets): `fl` (0: off), `fl_cell_elmos` (200),
//! `fl_every_s` (2: how often the cells are recomputed), `fl_radius_elmos` (900: an armed unit's metal counts on the
//! cells within it, falling off linearly to 0 there), `fl_mem_s` (60: an opponent's mobile counts where it was last
//! seen for this long), `fl_pad_elmos` (200: added to a known tower's ground range), `fl_k` (1: ours must reach this
//! times theirs), `fl_unknown_s` (120) and `fl_own_min` (600: a cell beyond `fl_unknown_axis` (0.5) of the way from our
//! start to the opponent's that no unit of ours has seen for `fl_unknown_s`, with less than `fl_own_min` of ours on it,
//! is unknown), `fl_way_step_elmos` (300: a way is sampled at this step), `fl_trace_s` (0: no trace line; else the grid
//! every that many seconds), `fl_lost_s` (300), `fl_lost_place_elmos` (500), `fl_lost_way_elmos` (300) and
//! `fl_lost_axis` (`fl_unknown_axis`: a mobile builder of ours lost within `fl_lost_s` on a job whose place lay beyond
//! `fl_lost_axis` counts against a job whose place lies within `fl_lost_place_elmos` of that place, or whose straight
//! way passes within `fl_lost_way_elmos` of where it was lost). `fl_far_elmos` (0: off): a building whose ground range
//! is at least this (a far gun) counts neither in the grid nor in `fl_tower`.

use serde_json::{json, Value};

use crate::grid::{last_good, way_holds, Grid};
use crate::world::{dist_milli, within_line_milli, within_milli, Class, World};

/// Why a cell is not secure: 0 it is, 1 a known tower reaches it, 2 the opponent's known strength outweighs ours there,
/// 3 unknown ground.
pub const SECURE: u8 = 0;
pub const TOWER: u8 = 1;
pub const OUTWEIGHED: u8 = 2;
pub const UNKNOWN: u8 = 3;

/// The front line's state (`World::front`).
#[derive(Debug, Clone, Default)]
pub struct Front {
    /// The cells; 0 of them: not set up (the map's size is not known yet).
    pub grid: Grid,
    /// The `now` of the last computation of the cells; `None`: never (every place counts as secure).
    pub at: Option<i64>,
    /// Per cell (row by row, x fastest): the `now` its centre was last within the sight of a finished unit of ours
    /// (`None`: never), our armed metal and the opponent's known armed metal there (fallen off), why it is not secure.
    pub seen: Vec<Option<i64>>,
    pub ours: Vec<f64>,
    pub theirs: Vec<f64>,
    pub why: Vec<u8>,
    /// The `now` of the last trace line, and the line waiting to be written after the think's.
    pub traced: Option<i64>,
    pub line: Option<Value>,
    /// Our mobile builders lost lately (while the front line is on): the frame, where it was last seen, its job's place.
    pub lost: Vec<(i64, (i64, i64), Option<(i64, i64)>)>,
}

/// The front line's parameters, read from the world's `bar.*` values.
#[derive(Debug, Clone, Copy)]
pub struct FrontParams {
    pub on: bool,
    pub cell: i64,
    pub every_s: i64,
    pub radius: f64,
    pub mem_s: i64,
    pub pad: f64,
    pub k: f64,
    pub unknown_s: i64,
    pub unknown_axis: f64,
    pub own_min: f64,
    pub step: f64,
    pub trace_s: i64,
    pub lost_s: f64,
    pub lost_place: f64,
    pub lost_way: f64,
    /// Ground range from which a building is a far gun and counts for nothing here; 0: off.
    pub far: f64,
}

impl FrontParams {
    pub fn of(w: &World) -> FrontParams {
        FrontParams {
            on: w.bar_param("bar.fl", 0.0) > 0.0,
            cell: (w.bar_param("bar.fl_cell_elmos", 200.0).round() as i64).max(50),
            every_s: (w.bar_param("bar.fl_every_s", 2.0).round() as i64).max(1),
            radius: w.bar_param("bar.fl_radius_elmos", 900.0).max(1.0),
            mem_s: w.bar_param("bar.fl_mem_s", 60.0).round() as i64,
            pad: w.bar_param("bar.fl_pad_elmos", 200.0),
            k: w.bar_param("bar.fl_k", 1.0),
            unknown_s: w.bar_param("bar.fl_unknown_s", 120.0).round() as i64,
            unknown_axis: w.bar_param("bar.fl_unknown_axis", 0.5),
            own_min: w.bar_param("bar.fl_own_min", 600.0),
            step: w.bar_param("bar.fl_way_step_elmos", 300.0).max(25.0),
            trace_s: w.bar_param("bar.fl_trace_s", 0.0).round() as i64,
            lost_s: w.bar_param("bar.fl_lost_s", 300.0),
            lost_place: w.bar_param("bar.fl_lost_place_elmos", 500.0),
            lost_way: w.bar_param("bar.fl_lost_way_elmos", 300.0),
            far: w.bar_param("bar.fl_far_elmos", 0.0),
        }
    }

    /// Is a building of this ground range a far gun (`fl_far_elmos`)?
    fn far_gun(&self, ground_range: f64) -> bool {
        self.far > 0.0 && ground_range >= self.far
    }
}

/// Is a unit type armed against the ground and on the ground (the front line counts these, on both sides)?
fn ground_armed(w: &World, ty: usize) -> bool {
    let d = &w.types[ty].def;
    d.weapons > 0 && d.ground_range > 0.0 && d.dps > 0.0 && !d.air
}

impl Front {
    /// Why the place's cell is not secure (`SECURE` before the first computation, or off the grid).
    pub fn why_at(&self, p: (i64, i64)) -> u8 {
        if self.at.is_none() {
            return SECURE;
        }
        self.grid.index(p).map_or(SECURE, |i| self.why[i])
    }

    pub fn secure(&self, p: (i64, i64)) -> bool {
        self.why_at(p) == SECURE
    }

    /// The way from `a` to `b` enters no insecure ground (`grid::way_holds`).
    pub fn secure_way(&self, a: (i64, i64), b: (i64, i64), step: f64) -> bool {
        way_holds(a, b, step, |p| self.secure(p))
    }

    /// The last secure point of the way before it enters insecure ground (`grid::last_good`).
    pub fn last_secure(&self, a: (i64, i64), b: (i64, i64), step: f64) -> (i64, i64) {
        last_good(a, b, step, |p| self.secure(p))
    }

    /// The centre of the secure cell nearest the place whose neighbours on the grid are secure too (a cell inside the
    /// secure ground, not on its edge); none such: the nearest secure cell; none at all (or before the first
    /// computation): `None`.
    pub fn haven(&self, p: (i64, i64)) -> Option<(i64, i64)> {
        self.at?;
        let mut inner: Option<(i64, usize)> = None;
        let mut any: Option<(i64, usize)> = None;
        for i in 0..self.why.len() {
            if self.why[i] != SECURE {
                continue;
            }
            let d = dist_milli(p, self.grid.centre(i));
            if any.is_none_or(|(e, _)| d < e) {
                any = Some((d, i));
            }
            let (nx, nz) = (self.grid.nx, self.grid.nz);
            let (cx, cz) = ((i % nx) as i64, (i / nx) as i64);
            let edge = (-1..=1).any(|dz| {
                (-1..=1).any(|dx| {
                    let (x, z) = (cx + dx, cz + dz);
                    x >= 0
                        && z >= 0
                        && (x as usize) < nx
                        && (z as usize) < nz
                        && self.why[z as usize * nx + x as usize] != SECURE
                })
            });
            if !edge && inner.is_none_or(|(e, _)| d < e) {
                inner = Some((d, i));
            }
        }
        inner.or(any).map(|(_, i)| self.grid.centre(i))
    }

    /// The grid as rows of characters: `.` secure, `T` a tower's reach, `X` outweighed, `?` unknown.
    pub fn rows(&self) -> Vec<String> {
        (0..self.grid.nz)
            .map(|z| {
                (0..self.grid.nx)
                    .map(|x| match self.why[z * self.grid.nx + x] {
                        TOWER => 'T',
                        OUTWEIGHED => 'X',
                        UNKNOWN => '?',
                        _ => '.',
                    })
                    .collect()
            })
            .collect()
    }
}

impl World {
    /// The front line at a full state (`World::update`'s last step): the cells our units see now, and every
    /// `fl_every_s` the cells' strengths and verdicts; nothing while `bar.fl` is 0.
    pub fn front_update(&mut self) {
        let fp = FrontParams::of(self);
        if !fp.on || self.map.0 <= 0 || self.map.1 <= 0 {
            return;
        }
        let now = self.now;
        if self.front.grid.cell != fp.cell || self.front.grid.nx == 0 {
            let grid = Grid::over(self.map, fp.cell);
            self.front = Front {
                grid,
                seen: vec![None; grid.len()],
                ours: vec![0.0; grid.len()],
                theirs: vec![0.0; grid.len()],
                why: vec![SECURE; grid.len()],
                lost: std::mem::take(&mut self.front.lost),
                ..Default::default()
            };
        }
        // The cells our finished units see now (their centres within the unit's sight).
        let grid = self.front.grid;
        for u in self.units.values().filter(|u| u.done) {
            let sight = self.types[u.ty].def.sight;
            if sight <= 0.0 {
                continue;
            }
            let r = (sight * 1000.0).round() as i64;
            for i in grid.around((u.x, u.z), sight) {
                if within_milli((u.x, u.z), grid.centre(i), r) {
                    self.front.seen[i] = Some(now);
                }
            }
        }
        let frame = self.frame;
        let keep = self.frames(fp.lost_s);
        self.front.lost.retain(|(f, _, _)| *f >= frame - keep);
        if self.front.at.is_some_and(|a| now - a < fp.every_s) {
            return;
        }
        self.front_compute(&fp);
        if fp.trace_s > 0 && self.front.traced.is_none_or(|t| now - t >= fp.trace_s) {
            self.front.traced = Some(now);
            let f = &self.front;
            let (o, t) = (f.ours.iter().sum::<f64>(), f.theirs.iter().sum::<f64>());
            let mut line = json!({
                "t": "front", "frame": self.frame, "now": now, "cell": f.grid.cell, "nx": f.grid.nx, "nz": f.grid.nz,
                "secure": f.why.iter().filter(|w| **w == SECURE).count(),
                "ours_sum": o.round(), "theirs_sum": t.round(), "rows": f.rows()
            });
            // (`bar.fl_trace_values` above 0) every cell's metal of ours and of theirs, whole, row by row
            if self
                .type_params
                .get("bar.fl_trace_values")
                .is_some_and(|v| *v > 0.0)
            {
                let whole = |v: &Vec<f64>| v.iter().map(|x| x.round() as i64).collect::<Vec<_>>();
                line["ours"] = json!(whole(&f.ours));
                line["theirs"] = json!(whole(&f.theirs));
            }
            self.front.line = Some(line);
        }
    }

    /// The cells' strengths and verdicts now.
    fn front_compute(&mut self, fp: &FrontParams) {
        let now = self.now;
        let grid = self.front.grid;
        let n = self.front.why.len();
        let mut ours = vec![0.0f64; n];
        let mut theirs = vec![0.0f64; n];
        let mut tower = vec![false; n];
        let front = &self.front;
        // Spread a metal over the cells within the radius, falling off linearly to 0 at it.
        let spread = |acc: &mut Vec<f64>, at: (i64, i64), metal: f64| {
            for i in grid.around(at, fp.radius) {
                let d = dist_milli(at, grid.centre(i)) as f64 / 1000.0;
                if d < fp.radius {
                    acc[i] += metal * (1.0 - d / fp.radius);
                }
            }
        };
        for u in self
            .units
            .values()
            .filter(|u| u.done && ground_armed(self, u.ty))
        {
            spread(&mut ours, (u.x, u.z), self.types[u.ty].def.metal);
        }
        for m in self.enemies.values() {
            let Some(t) = m.ty else { continue };
            if !ground_armed(self, t) {
                continue;
            }
            let d = &self.types[t].def;
            if d.speed <= 0.0 {
                if fp.far_gun(d.ground_range) {
                    continue;
                }
                // A tower as remembered: its ground range plus the pad.
                let r = d.ground_range + fp.pad;
                let rm = (r * 1000.0).round() as i64;
                for i in grid.around((m.x, m.z), r) {
                    if within_milli((m.x, m.z), grid.centre(i), rm) {
                        tower[i] = true;
                    }
                }
            } else if now - m.seen <= fp.mem_s {
                spread(&mut theirs, (m.x, m.z), d.metal);
            }
        }
        // The axis from our start toward the opponent's start: unknown ground lies beyond it.
        let mut why = vec![SECURE; n];
        for i in 0..n {
            why[i] = if tower[i] {
                TOWER
            } else if ours[i] < fp.k * theirs[i] {
                OUTWEIGHED
            } else if self
                .front_axis(grid.centre(i))
                .is_some_and(|a| a > fp.unknown_axis)
                && front.seen[i].is_none_or(|s| now - s > fp.unknown_s)
                && ours[i] < fp.own_min
            {
                UNKNOWN
            } else {
                SECURE
            };
        }
        self.front.ours = ours;
        self.front.theirs = theirs;
        self.front.why = why;
        self.front.at = Some(now);
    }

    /// Where a place lies on the way from our start to the opponent's start: 0 at ours, 1 at theirs; `None` without an
    /// opponent's start. The opponent's start is `enemy_start()` (the farthest start where the hello carried no
    /// `start_teams`); on a two-start map the two agree.
    pub fn front_axis(&self, p: (i64, i64)) -> Option<f64> {
        let mine = self.start;
        let o = self.enemy_start()?;
        let (ax, az) = ((o.0 - mine.0) as f64, (o.1 - mine.1) as f64);
        let len2 = ax * ax + az * az;
        (len2 > 0.0).then(|| ((p.0 - mine.0) as f64 * ax + (p.1 - mine.1) as f64 * az) / len2)
    }

    /// A mobile builder of ours lost while the front line is on, whose job's place lay beyond `fl_lost_axis` (default
    /// `fl_unknown_axis`) of the way to the opponent's start: kept with that place for `fl_lost_job`. (A builder lost
    /// to a raid at home on a job at home counts nothing here.)
    pub fn front_note_loss(&mut self, frame: i64, unit: &crate::world::OwnUnit, at: (i64, i64)) {
        let fp = FrontParams::of(self);
        if !fp.on || self.types[unit.ty].class != Class::Constructor || !unit.done {
            return;
        }
        let job = self
            .queues
            .get(&unit.id)
            .and_then(|q| q.iter().find_map(|j| j.at));
        let beyond = self.bar_param("bar.fl_lost_axis", fp.unknown_axis);
        if job
            .and_then(|j| self.front_axis(j))
            .is_some_and(|a| a > beyond)
        {
            self.front.lost.push((frame, at, job));
        }
    }

    /// Is a place within a known tower's ground range plus `fl_pad_elmos` (the towers remembered now, not the grid's
    /// last computation)?
    pub fn front_tower(&self, p: (i64, i64)) -> bool {
        let fp = FrontParams::of(self);
        self.enemies.values().any(|m| {
            m.ty.is_some_and(|t| {
                let d = &self.types[t].def;
                d.speed <= 0.0
                    && ground_armed(self, t)
                    && !fp.far_gun(d.ground_range)
                    && within_milli(
                        p,
                        (m.x, m.z),
                        ((d.ground_range + fp.pad) * 1000.0).round() as i64,
                    )
            })
        })
    }

    /// Does a mobile builder of ours lost within `fl_lost_s` count against a job at `b` reached from `a`: its own job's
    /// place within `fl_lost_place_elmos` of `b`, or the place it was lost within `fl_lost_way_elmos` of the straight
    /// way?
    pub fn front_lost_job(&self, a: (i64, i64), b: (i64, i64)) -> bool {
        let fp = FrontParams::of(self);
        let since = self.frame - self.frames(fp.lost_s);
        let (place, way) = (
            (fp.lost_place * 1000.0).round() as i64,
            (fp.lost_way * 1000.0).round() as i64,
        );
        self.front.lost.iter().any(|(f, at, job)| {
            *f >= since
                && (job.is_some_and(|j| within_milli(j, b, place))
                    || within_line_milli(a, b, *at, way))
        })
    }
}
