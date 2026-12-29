// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the grids over the map share (the front line, the dead zone, the seen places): square cells row by row, and a
//! straight way looked at step by step.

use crate::world::dist_milli;

/// A grid of square cells over the map, row by row, x fastest.
#[derive(Clone, Copy, Default, Debug)]
pub struct Grid {
    /// A cell's side in elmos; 0: no grid.
    pub cell: i64,
    pub nx: usize,
    pub nz: usize,
}

impl Grid {
    /// The grid of `cell` elmos that covers a map of this size.
    pub fn over(map: (i64, i64), cell: i64) -> Grid {
        Grid {
            cell,
            nx: ((map.0 + cell - 1) / cell).max(1) as usize,
            nz: ((map.1 + cell - 1) / cell).max(1) as usize,
        }
    }

    /// The number of cells.
    pub fn len(self) -> usize {
        self.nx * self.nz
    }

    /// The cell of a place; `None` off the grid, or without one.
    pub fn index(self, p: (i64, i64)) -> Option<usize> {
        if self.cell <= 0 || p.0 < 0 || p.1 < 0 {
            return None;
        }
        let (cx, cz) = ((p.0 / self.cell) as usize, (p.1 / self.cell) as usize);
        (cx < self.nx && cz < self.nz).then_some(cz * self.nx + cx)
    }

    /// A cell's centre.
    pub fn centre(self, i: usize) -> (i64, i64) {
        let (cx, cz) = ((i % self.nx) as i64, (i / self.nx) as i64);
        (
            cx * self.cell + self.cell / 2,
            cz * self.cell + self.cell / 2,
        )
    }

    /// The cells a circle of `r` elmos around `at` can touch (its square, on the grid); the caller tests the centre.
    pub fn around(self, at: (i64, i64), r: f64) -> impl Iterator<Item = usize> {
        let reach = (r / self.cell as f64).ceil() as i64 + 1;
        let (ux, uz) = (at.0 / self.cell, at.1 / self.cell);
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        ((uz - reach).max(0)..=(uz + reach).min(nz - 1)).flat_map(move |cz| {
            ((ux - reach).max(0)..=(ux + reach).min(nx - 1)).map(move |cx| (cz * nx + cx) as usize)
        })
    }
}

/// The samples of the straight way from `a` to `b` every `step` elmos, `a` left out, `b` included.
fn samples(a: (i64, i64), b: (i64, i64), step: f64) -> impl Iterator<Item = (i64, i64)> {
    let d = dist_milli(a, b) as f64 / 1000.0;
    // no way at all: the one sample is `b`
    let n = if d <= 0.0 {
        1
    } else {
        (d / step).ceil().max(1.0) as i64
    };
    (1..=n).map(move |i| {
        if d <= 0.0 {
            return b;
        }
        let t = ((i as f64 * step).min(d)) / d;
        (
            (a.0 as f64 + (b.0 - a.0) as f64 * t).round() as i64,
            (a.1 as f64 + (b.1 - a.1) as f64 * t).round() as i64,
        )
    })
}

/// Does the way from `a` to `b`, looked at every `step` elmos, stay on good ground once it has reached it (`b` good
/// too)? So a way out of bad ground into good ground holds: a builder standing where the ground turned bad may walk out
/// of it (refusing every way whose first sample is bad would leave it with no job at all).
pub fn way_holds(
    a: (i64, i64),
    b: (i64, i64),
    step: f64,
    good: impl Fn((i64, i64)) -> bool,
) -> bool {
    let mut entered = good(a);
    for p in samples(a, b, step) {
        if good(p) {
            entered = true;
        } else if entered {
            return false;
        }
    }
    entered && good(b)
}

/// The last good point of the way before it leaves good ground; `b` when it never does, `a` when it never reaches any.
pub fn last_good(
    a: (i64, i64),
    b: (i64, i64),
    step: f64,
    good: impl Fn((i64, i64)) -> bool,
) -> (i64, i64) {
    let mut entered = good(a);
    let mut prev = a;
    for p in samples(a, b, step) {
        if good(p) {
            entered = true;
            prev = p;
        } else if entered {
            return prev;
        }
    }
    if entered {
        b
    } else {
        a
    }
}
