// SPDX-License-Identifier: MIT OR Apache-2.0
//! The seen age of a place: a grid of `host.seen_cell_elmos` cells over the map, each holding the last second one of
//! our finished units (a building too) had its centre within its sight. Computed at the full states while
//! `host.seen_cell_elmos` is above 0 (0, the default: nothing kept, `seen_age_s` gives none). Radar does not count;
//! sonar has its own age (`sonar_age_s`).

use crate::grid::Grid;
use crate::world::{within_milli, World};

/// The seen places.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The cells (a side of 0: off; 0 of them: not set up, the map's size not known yet).
    pub grid: Grid,
    /// Per cell, the last second it was seen.
    pub at: Vec<Option<i64>>,
    /// Per cell, the last second one of our finished units had it in its sonar range (under water cells only; without
    /// terrain every cell).
    pub sonar_at: Vec<Option<i64>>,
}

impl Seen {
    /// The seconds since the place's cell was last seen, at the second `now`; None when it never was, off the map or
    /// with the grid off.
    pub fn age_s(&self, p: (i64, i64), now: i64) -> Option<i64> {
        let i = self.grid.index(p)?;
        self.at[i].map(|t| (now - t).max(0))
    }

    /// The seconds since the place's cell was last in a finished unit's sonar range, at the second `now`; `None` when
    /// it never was, off the map or with the grid off.
    pub fn sonar_age_s(&self, p: (i64, i64), now: i64) -> Option<i64> {
        let i = self.grid.index(p)?;
        self.sonar_at[i].map(|t| (now - t).max(0))
    }
}

impl World {
    /// At a full state (`World::update`'s last steps): the cells our finished units see now. Nothing while
    /// `seen.cell` is 0 (set from `host.seen_cell_elmos` by the runtime).
    pub fn seen_update(&mut self) {
        let cell = self.seen.grid.cell;
        if cell <= 0 || self.map.0 <= 0 || self.map.1 <= 0 {
            return;
        }
        if self.seen.grid.nx == 0 {
            let grid = Grid::over(self.map, cell);
            self.seen = Seen {
                grid,
                at: vec![None; grid.len()],
                sonar_at: vec![None; grid.len()],
            };
        }
        let now = self.now;
        let grid = self.seen.grid;
        for u in self.units.values().filter(|u| u.done) {
            let sight = self.types[u.ty].def.sight;
            if sight <= 0.0 {
                continue;
            }
            let r = (sight * 1000.0).round() as i64;
            for i in grid.around((u.x, u.z), sight) {
                if within_milli((u.x, u.z), grid.centre(i), r) {
                    self.seen.at[i] = Some(now);
                }
            }
        }
        // the sonar age: our finished units with a sonar range (the bridge's `sonar`, else the built-in water table),
        // over the cells whose centre lies within it, wet ones only (without terrain every cell, as there is no ground
        // to name a wet one). Nothing while `seen.cell` is 0, as above.
        let water = crate::water::Water::builtin();
        for u in self.units.values().filter(|u| u.done) {
            let sonar = water.sonar_of(&self.types[u.ty].def);
            if sonar <= 0.0 {
                continue;
            }
            let r = (sonar * 1000.0).round() as i64;
            for i in grid.around((u.x, u.z), sonar) {
                let (ccx, ccz) = grid.centre(i);
                if !within_milli((u.x, u.z), (ccx, ccz), r) {
                    continue;
                }
                let wet = match self.terrain.height(ccx as f64, ccz as f64) {
                    Some(h) => h < 0.0,
                    None => !self.terrain.known(),
                };
                if wet {
                    self.seen.sonar_at[i] = Some(now);
                }
            }
        }
    }
}
