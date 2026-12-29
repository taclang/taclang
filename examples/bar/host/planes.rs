// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where only a plane brings a constructor (`needs_plane`, `plane_spots`): a place that none of our first-tier
//! constructors reaches by land or water from our start, and with no ground beside it to set a Construction Vehicle down
//! on. Made at the first read once the terrain, our start and our build tree are known, and kept until a new terrain.

use std::collections::{BTreeSet, HashMap};

use crate::protocol::TerrainMsg;
use crate::terrain::{for_cells_within, Snap, SHIP};
use crate::world::{Class, Mobility, World};

/// How near the place a constructor must come (elmos).
const REACH: f64 = 150.0;
/// The least connected water a floating constructor is taken to have a yard on (square elmos).
const SEA: f64 = 1.0e6;
/// The Construction Vehicle's movement class: the ground it may be set down on, by its slope and depth.
const GROUND: &str = "mtank3";
/// How near the place that ground must lie (elmos), and how many connected cells it must have at least.
const GROUND_REACH: f64 = 160.0;
const GROUND_CELLS: u32 = 60;
/// The most places whose answer is kept.
const KEPT: usize = 4096;

#[derive(Debug, Default)]
pub struct Planes {
    /// Our constructors' movement classes, each with whether it floats (empty: not known yet).
    classes: Vec<(String, bool)>,
    /// Per cell the size of its connected patch of set-down ground (0: none; empty: not made).
    ground: Vec<u32>,
    at: HashMap<(i64, i64), bool>,
    spots: Option<usize>,
}

/// The movement classes of our first-tier constructors: mobile builders, no commander, that a factory of our build tree
/// builds and that build an extractor our commander builds (a second-tier constructor builds the advanced one).
fn constructor_classes(w: &World) -> Vec<(String, bool)> {
    let extractors: BTreeSet<usize> = w
        .buildable_from
        .iter()
        .filter(|&&t| w.types[t].class == Class::Commander)
        .flat_map(|&t| w.types[t].options.iter().copied())
        .filter(|&o| w.types[o].def.extractor)
        .collect();
    let classes: BTreeSet<String> = w
        .buildable()
        .into_iter()
        .filter(|&f| w.types[f].class == Class::Factory)
        .flat_map(|f| w.types[f].options.iter().copied())
        .filter(|&o| {
            let t = &w.types[o];
            t.def.builder
                && t.class != Class::Commander
                && t.options.iter().any(|x| extractors.contains(x))
        })
        .filter_map(|o| match w.mobility(o) {
            Mobility::Class(name) => Some(name),
            _ => None,
        })
        .collect();
    classes
        .into_iter()
        .filter_map(|name| {
            let floats = w.terrain.class(&name)?.family == SHIP;
            Some((name, floats))
        })
        .collect()
}

/// Per cell the size of its patch (cells that share a side) of ground the class may stand on by slope and depth.
fn patches(g: &TerrainMsg, max_slope: f64, depth: f64) -> Vec<u32> {
    let (nx, n) = (g.nx, g.nx * g.nz);
    let open: Vec<bool> = (0..n)
        .map(|i| g.slope[i] as f64 <= max_slope && g.lo[i] as f64 >= -depth)
        .collect();
    let mut size = vec![0u32; n];
    let mut seen = vec![false; n];
    let mut patch = Vec::new();
    for start in 0..n {
        if !open[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        patch.clear();
        patch.push(start);
        let mut next = 0;
        while next < patch.len() {
            let i = patch[next];
            next += 1;
            let beside = [
                (i % nx > 0).then(|| i - 1),
                (i % nx + 1 < nx).then(|| i + 1),
                (i >= nx).then(|| i - nx),
                (i + nx < n).then(|| i + nx),
            ];
            for j in beside.into_iter().flatten() {
                if open[j] && !seen[j] {
                    seen[j] = true;
                    patch.push(j);
                }
            }
        }
        for &i in &patch {
            size[i] = patch.len() as u32;
        }
    }
    size
}

impl Planes {
    /// Is everything known that an answer stands on? Makes what is made once.
    fn ready(&mut self, w: &World, g: &TerrainMsg) -> bool {
        if w.start == (0, 0) {
            return false;
        }
        if self.classes.is_empty() {
            self.classes = constructor_classes(w);
        }
        if self.ground.is_empty() {
            if let Some(c) = g.classes.get(GROUND) {
                self.ground = patches(g, c.max_slope, c.depth);
            }
        }
        !self.classes.is_empty() && !self.ground.is_empty()
    }

    /// Does one of our constructors come within `REACH` of the place?
    fn reached(&self, w: &World, g: &TerrainMsg, p: (i64, i64)) -> bool {
        let at = (p.0 as f64, p.1 as f64);
        let start = (w.start.0 as f64, w.start.1 as f64);
        let snap = Snap::of(w);
        self.classes.iter().any(|(name, floats)| {
            if !floats {
                return w.terrain.reachable_near(name, start, at, REACH, snap) == Some(true);
            }
            let Some(areas) = w.terrain.areas(name) else {
                return false;
            };
            let cell = g.cell as f64;
            let mut found = false;
            for_cells_within(g, at.0, at.1, REACH, |i, _| {
                let l = areas.label[i] as usize;
                found |= l > 0 && areas.size[l] as f64 * cell * cell >= SEA;
            });
            found
        })
    }

    /// Is there ground within `GROUND_REACH` of the place to set a Construction Vehicle down on?
    fn set_down(&self, g: &TerrainMsg, p: (i64, i64)) -> bool {
        let mut found = false;
        for_cells_within(g, p.0 as f64, p.1 as f64, GROUND_REACH, |i, _| {
            found |= self.ground[i] >= GROUND_CELLS;
        });
        found
    }

    fn answer(&mut self, w: &World, g: &TerrainMsg, p: (i64, i64)) -> bool {
        if let Some(&v) = self.at.get(&p) {
            return v;
        }
        let v = !self.set_down(g, p) && !self.reached(w, g, p);
        if self.at.len() >= KEPT {
            self.at.clear();
        }
        self.at.insert(p, v);
        v
    }
}

/// Can no constructor be brought to the place but by plane? False before the terrain, our start and our constructors
/// are known.
pub fn needs_plane(w: &World, p: (i64, i64)) -> bool {
    let Some(g) = w.terrain.grid.clone() else {
        return false;
    };
    let mut kept = w.terrain.planes.lock().expect("planes");
    kept.ready(w, &g) && kept.answer(w, &g, p)
}

/// The number of the map's metal spots where `needs_plane` holds; 0 as there.
pub fn plane_spots(w: &World) -> usize {
    let Some(g) = w.terrain.grid.clone() else {
        return 0;
    };
    let mut kept = w.terrain.planes.lock().expect("planes");
    if let Some(n) = kept.spots {
        return n;
    }
    if w.spots.is_empty() || !kept.ready(w, &g) {
        return 0;
    }
    let n = w
        .spots
        .iter()
        .filter(|s| kept.answer(w, &g, (s.x, s.z)))
        .count();
    kept.spots = Some(n);
    n
}
