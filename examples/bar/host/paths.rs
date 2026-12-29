// SPDX-License-Identifier: MIT OR Apache-2.0
//! Threat-costed paths: the cheapest way between two points over a coarse grid of the map whose cells cost more the
//! more of the known enemy's ground threat reaches them, with the cells above a threat closed. The grid knows no
//! terrain: it is open everywhere, and the engine's own path finder takes a unit from one point of the way to the next.
//! Read only by `threat_path_step`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::world::{within_milli, Class, World};

/// The cost of one straight step through a cell of no threat, in thousandths; a diagonal step costs `DIAG` of them.
const STRAIGHT: u64 = 1000;
const DIAG: u64 = 1414;

/// What `World::threat_path` is asked for (distances in thousandths of an elmo, the ban and the weight plain numbers).
pub struct PathAsk {
    pub from: (i64, i64),
    pub to: (i64, i64),
    /// A cell whose threat is above it is closed (the start's and the goal's never); below 0 none is.
    pub ban: f64,
    /// A cell's cost per step is (1 + weight x its threat) times the step's length in cells.
    pub weight: f64,
    /// The distance the enemies' ground ranges reach farther, as `threat_at`'s.
    pub slack_milli: i64,
    pub seen_only: bool,
}

impl World {
    /// The grid's size in cells, its cell in elmos (`host.path_cell_elmos`, default 64): none without a map.
    fn path_grid(&self) -> Option<(i64, i64, i64)> {
        let c = if self.path_cell > 0 {
            self.path_cell
        } else {
            64
        };
        if self.map.0 <= 0 || self.map.1 <= 0 {
            return None;
        }
        Some(((self.map.0 + c - 1) / c, (self.map.1 + c - 1) / c, c))
    }

    /// A cell's centre (within the map).
    fn cell_centre(&self, i: i64, j: i64, c: i64) -> (i64, i64) {
        (
            (i * c + c / 2).clamp(0, self.map.0.max(1) - 1),
            (j * c + c / 2).clamp(0, self.map.1.max(1) - 1),
        )
    }

    /// The ground threat at every cell's centre, row by row: as `threat_at(centre, slack, tier)` sums it (each armed
    /// enemy of known type whose ground range plus the slack reaches the centre, its strength times its health share,
    /// in id order), an enemy commander times `host.path_comm_share` (default 1).
    pub fn path_threat(
        &self,
        slack_milli: i64,
        seen_only: bool,
    ) -> Option<(i64, i64, i64, Vec<f64>)> {
        let (nx, nz, c) = self.path_grid()?;
        let mut cells = vec![0.0f64; (nx * nz) as usize];
        for m in self.enemies_at(seen_only) {
            let Some(t) = m.ty else { continue };
            let d = &self.types[t].def;
            if d.weapons == 0 || d.ground_range <= 0.0 {
                continue;
            }
            let share = if self.types[t].class == Class::Commander {
                self.path_comm_share
            } else {
                1.0
            };
            let v = self.strength(t) * self.enemy_share(m, t) * share;
            let r = (d.ground_range * 1000.0).round() as i64 + slack_milli;
            if r < 0 {
                continue;
            }
            let re = r / 1000 + 1;
            let (i0, i1) = (((m.x - re) / c).max(0), ((m.x + re) / c).min(nx - 1));
            let (j0, j1) = (((m.z - re) / c).max(0), ((m.z + re) / c).min(nz - 1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if within_milli(self.cell_centre(i, j, c), (m.x, m.z), r) {
                        cells[(j * nx + i) as usize] += v;
                    }
                }
            }
        }
        Some((nx, nz, c, cells))
    }

    /// The cheapest way from `from` to `to` over the grid (A*, eight neighbours): its points, `from`, the centres of
    /// the cells between, `to`. A step into a cell costs (1 + weight x the cell's threat) times its length in cells (a
    /// diagonal 1.414); a cell above the ban is closed except the start's and the goal's. Ties go to the lower cell
    /// index. None: no map, or every way closed.
    pub fn threat_path(&self, ask: &PathAsk) -> Option<Vec<(i64, i64)>> {
        let (nx, nz, c, threat) = self.path_threat(ask.slack_milli, ask.seen_only)?;
        let clamp = |p: (i64, i64)| (p.0.clamp(0, self.map.0 - 1), p.1.clamp(0, self.map.1 - 1));
        let (a, b) = (clamp(ask.from), clamp(ask.to));
        let cell = |p: (i64, i64)| ((p.0 / c).min(nx - 1), (p.1 / c).min(nz - 1));
        let (sa, sb) = (cell(a), cell(b));
        let idx = |i: i64, j: i64| (j * nx + i) as usize;
        let (start, goal) = (idx(sa.0, sa.1), idx(sb.0, sb.1));
        let cost: Vec<u64> = threat
            .iter()
            .map(|&t| STRAIGHT + (ask.weight.max(0.0) * t * STRAIGHT as f64).round() as u64)
            .collect();
        let closed = |k: usize| ask.ban >= 0.0 && threat[k] > ask.ban && k != start && k != goal;
        let h = |k: usize| {
            let (i, j) = ((k as i64) % nx, (k as i64) / nx);
            let (dx, dz) = ((i - sb.0).unsigned_abs(), (j - sb.1).unsigned_abs());
            STRAIGHT * dx.max(dz) + (DIAG - STRAIGHT) * dx.min(dz)
        };
        let n = (nx * nz) as usize;
        let mut g = vec![u64::MAX; n];
        let mut parent = vec![usize::MAX; n];
        let mut done = vec![false; n];
        let mut open = BinaryHeap::new();
        g[start] = 0;
        open.push(Reverse((h(start), start)));
        const STEPS: [(i64, i64, u64); 8] = [
            (1, 0, STRAIGHT),
            (-1, 0, STRAIGHT),
            (0, 1, STRAIGHT),
            (0, -1, STRAIGHT),
            (1, 1, DIAG),
            (-1, 1, DIAG),
            (1, -1, DIAG),
            (-1, -1, DIAG),
        ];
        let mut found = false;
        while let Some(Reverse((_, k))) = open.pop() {
            if done[k] {
                continue;
            }
            done[k] = true;
            if k == goal {
                found = true;
                break;
            }
            let (i, j) = ((k as i64) % nx, (k as i64) / nx);
            for &(di, dj, len) in &STEPS {
                let (ni, nj) = (i + di, j + dj);
                if ni < 0 || nj < 0 || ni >= nx || nj >= nz {
                    continue;
                }
                let q = idx(ni, nj);
                if done[q] || closed(q) {
                    continue;
                }
                let ng = g[k] + cost[q] * len / STRAIGHT;
                if ng < g[q] {
                    g[q] = ng;
                    parent[q] = k;
                    open.push(Reverse((ng + h(q), q)));
                }
            }
        }
        if !found {
            return None;
        }
        let mut cells = vec![goal];
        while let Some(&k) = cells.last() {
            if k == start {
                break;
            }
            cells.push(parent[k]);
        }
        cells.reverse();
        let mut pts = vec![a];
        for &k in cells.iter().skip(1).take(cells.len().saturating_sub(2)) {
            pts.push(self.cell_centre((k as i64) % nx, (k as i64) / nx, c));
        }
        pts.push(b);
        pts.dedup();
        Some(pts)
    }
}

/// The point `ahead_milli` along a way of points (its end where the way is shorter; its second point where
/// `ahead_milli` is 0 or less), within the map's integer places.
pub fn point_along(pts: &[(i64, i64)], ahead_milli: i64) -> (i64, i64) {
    if pts.len() < 2 {
        return pts.first().copied().unwrap_or((0, 0));
    }
    if ahead_milli <= 0 {
        return pts[1];
    }
    let mut left = ahead_milli as f64 / 1000.0;
    for w in pts.windows(2) {
        let (p, q) = (w[0], w[1]);
        let len = (((q.0 - p.0) as f64).powi(2) + ((q.1 - p.1) as f64).powi(2)).sqrt();
        if len >= left && len > 0.0 {
            let f = left / len;
            return (
                (p.0 as f64 + (q.0 - p.0) as f64 * f).round() as i64,
                (p.1 as f64 + (q.1 - p.1) as f64 * f).round() as i64,
            );
        }
        left -= len;
    }
    *pts.last().unwrap()
}
