// SPDX-License-Identifier: MIT OR Apache-2.0
//! The terrain: the map's cells as the bridge sent them once, where the host asked (`terrain_ask`), the connected areas
//! of each movement class (made at their first read and kept), the ground's height between the cells' centres, and the
//! line of fire over the ground.
//!
//! A cell passes for a movement class as the engine's own speed test passes its heightmap squares (`CMoveMath`'s
//! ground, hover and ship rules): a tracked, wheeled or legged class where no square is deeper under water than its
//! depth (none under water at all on a map whose water hurts ground units), the slope is no steeper than its maximum and
//! no terrain type stops its family; a hovering class where the slope is no steeper than its maximum or every square is
//! under water; a floating class where every square is at least its depth under water. Then the class's footprint: a
//! cell passes only where every cell within half its footprint does. Two cells are connected where they share a side.
//!
//! Until the terrain has come (the bridge sends it only to a host that asks for it) every read answers as on open
//! ground: every place reachable, every line of fire clear.

use std::cell::Cell;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::protocol::{DefMsg, MoveClassMsg, TerrainMsg};
use crate::world::World;

/// How a way's ends are taken onto a class's ground: within `elmos`; a source on stranded ground also within `unit`,
/// on an area of at least `share` of the class's largest.
#[derive(Clone, Copy)]
pub struct Snap {
    pub elmos: f64,
    pub unit: f64,
    pub share: f64,
}

impl Snap {
    /// `bar.reach_snap_elmos`, `bar.reach_snap_unit_elmos` and `bar.reach_snap_unit_share`.
    pub fn of(w: &World) -> Snap {
        Snap {
            elmos: w.bar_param("bar.reach_snap_elmos", 64.0).max(0.0),
            unit: w.bar_param("bar.reach_snap_unit_elmos", 160.0).max(0.0),
            share: w.bar_param("bar.reach_snap_unit_share", 0.01),
        }
    }

    /// No wider reach for the source.
    pub fn within(elmos: f64) -> Snap {
        Snap {
            elmos,
            unit: elmos,
            share: 0.01,
        }
    }
}

/// The movement families (the engine's speed-mod classes).
pub const TANK: i64 = 0;
pub const KBOT: i64 = 1;
pub const HOVER: i64 = 2;
pub const SHIP: i64 = 3;

/// The engine's water damage from which ground units keep out of water (`MAX_ALLOWED_WATER_DAMAGE_GMM`), and hovering
/// ones too (`..._HMM`).
const WATER_DAMAGE_GROUND: f64 = 1000.0;
const WATER_DAMAGE_HOVER: f64 = 10000.0;

/// cos and sin of 22.5 degrees, and of 45.
const C1: f64 = 0.923_879_532_511_286_7;
const S1: f64 = 0.382_683_432_365_089_8;
const R2: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The bearings of the line-of-fire sample: 16 directions, as constants so every platform draws the same points.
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

/// The movement domain of a class (`move_domain`, the binding's read): 1 moves over ground (a ground family whose depth
/// is at most `amph_depth`), 2 moves over the sea floor (a ground family deeper than that), 3 moves over land and water
/// (hovering), 4 floats (a floating class; `move_domain_of` reads 5 for one that moves under water). 0 (does not move)
/// and 6 (flies) come from the definition's flags, not from a class.
pub fn domain_of(c: &MoveClassMsg, amph_depth: f64) -> f64 {
    match c.family.clamp(TANK, SHIP) {
        HOVER => 3.0,
        SHIP => 4.0,
        _ => {
            if c.depth > amph_depth {
                2.0
            } else {
                1.0
            }
        }
    }
}

/// Whether a class moves under water: the bridge's `submerged` (the engine's `isSubmarine`) where it sent one, else the
/// built-in submarine classes (`data/water.toml`).
pub fn submerged_of(name: &str, c: &MoveClassMsg, table: &[String]) -> bool {
    c.submerged
        .unwrap_or_else(|| table.contains(&name.to_lowercase()))
}

/// The rings of the line-of-fire sample, as shares of the weapon's reach.
const RINGS: [f64; 4] = [0.25, 0.5, 0.75, 1.0];

/// The connected areas of one movement class: per cell its area (0: the class cannot stand there), and per area (by
/// its number) its rank by size, 1 the largest (equal sizes: the area of the earlier first cell first) and its
/// size in cells.
#[derive(Debug)]
pub struct Areas {
    pub label: Vec<u32>,
    pub rank: Vec<u32>,
    pub size: Vec<u32>,
}

/// A distance field over one movement class's cells, from one source cell: the shortest way's length in thousandths of
/// an elmo from the source cell's centre, and the predecessor cell toward the source (the source itself for the source;
/// -1 where no way reaches). Made by Dijkstra over the cells that pass for the class (the same passability the areas
/// use, the footprint included), 8-connected with a diagonal step of sqrt(2) cells and no corner cut where either side
/// cell is closed, so the way matches walking the ground rather than the 4-connected areas' leak-free partition (areas
/// stay 4-connected; walks may cut corners diagonally where the ground is open).
#[derive(Debug)]
pub struct WalkField {
    pub dist: Vec<i32>,
    pub prev: Vec<i32>,
}

/// How many of the walk reads' distance fields the host keeps: one per (class, source cell), made on demand, evicted
/// least recently read. A field is 8 bytes a cell (5.2 MB on a map of 655,000 cells) and takes some 40 ms there. A
/// think that asks from more sources than are kept, in the same order every time, makes all of them anew (each is
/// thrown out just before it is needed again), and late in a long game on a sea map about 35 places are asked from in
/// one think: 64 leaves room above that.
pub const WALK_CACHE: usize = 64;

/// How many of `walk_clear`'s maps the host keeps (its own store): one new map a think at most.
pub const WAY_CACHE: usize = 16;

/// The unreachable distance in thousandths of an elmo.
const WALK_INF: i32 = 1_000_000_000;

/// A field's key: its class, its source cell, and the clearance its steps were weighed by in thousandths of an elmo
/// (0: the plain shortest way).
type WalkKey = (String, usize, i64);

#[derive(Debug, Default)]
struct WalkCache {
    map: HashMap<WalkKey, Arc<WalkField>>,
    order: VecDeque<WalkKey>,
}

/// A field kept in `cache`, marked the newest used.
fn recall(cache: &Mutex<WalkCache>, key: &WalkKey) -> Option<Arc<WalkField>> {
    let mut cache = cache.lock().expect("walks");
    let f = cache.map.get(key).cloned()?;
    cache.order.retain(|k| k != key);
    cache.order.push_back(key.clone());
    Some(f)
}

/// Keeps a field just made in `cache`, an LRU of `room` fields (one another thread kept meanwhile stays).
fn retain_field(
    cache: &Mutex<WalkCache>,
    key: WalkKey,
    f: Arc<WalkField>,
    room: usize,
) -> Arc<WalkField> {
    if let Some(f) = recall(cache, &key) {
        return f;
    }
    let mut cache = cache.lock().expect("walks");
    cache.map.insert(key.clone(), f.clone());
    cache.order.push_back(key);
    while cache.order.len() > room {
        if let Some(old) = cache.order.pop_front() {
            cache.map.remove(&old);
        } else {
            break;
        }
    }
    f
}

thread_local! {
    /// Set while this thread evaluates frames beside other threads (`in_parallel`).
    static PARALLEL: Cell<bool> = const { Cell::new(false) };
    /// How often this thread wanted a map it may not make there, or read a value computed so (`note_want`).
    static WANTS: Cell<u64> = const { Cell::new(0) };
}

/// The reading on this thread stands on a way map that was wanted and not made.
pub fn note_want() {
    WANTS.with(|w| w.set(w.get().wrapping_add(1)));
}

/// This thread's count of `note_want`: a caller that reads it before and after an evaluation knows whether the
/// evaluation wanted a map.
pub fn wants() -> u64 {
    WANTS.with(Cell::get)
}

/// Runs `f` as one of several threads evaluating frames: `walk_clear` makes no map there (which of two threads would
/// get the think's one map would hang on their timing), it notes the want (`take_way_wanted`).
pub fn in_parallel<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            PARALLEL.with(|p| p.set(self.0));
        }
    }
    let _back = Back(PARALLEL.with(|p| p.replace(true)));
    f()
}

/// What `walk_clear` is asked besides its class and ends, the lengths in elmos: the clearance the way keeps from ground
/// the class cannot stand on, the lane (positive: right of travel), the half-width the lanes spread over, how far along
/// the way the place may lie, and the think asking (`World::gen`: one new map a think).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clear {
    pub clearance: f64,
    pub lane: f64,
    pub half: f64,
    pub ahead: f64,
    pub think: u64,
}

/// The weapon geometry of a line-of-fire read: the reach (elmos), the weapon's height above the ground where it stands,
/// and the height above the ground it aims at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
    pub range: f64,
    pub muzzle: f64,
    pub aim: f64,
}

/// A shell's flight in elmos and simulation frames (30 a second): its speed, the gravity on it, the muzzle's height
/// above the ground where the weapon stands, and how far under the arc the ground must stay (`bar.arc_margin_elmos`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub v: f64,
    pub g: f64,
    pub muzzle: f64,
    pub margin: f64,
}

/// `arc_site`'s rule: the lattice step, the steepest cell a place may be on, the weapon's reach, and the builder's
/// movement class and area (`None`: it flies, or has no class the terrain names, so any ground does).
#[derive(Debug, Clone, PartialEq)]
pub struct SiteRule {
    pub step: f64,
    pub max_slope: f64,
    pub range: f64,
    pub area: Option<(String, u32)>,
}

/// An `arc_clear` answer's key: the type, the two places in whole elmos.
type ArcKey = (usize, (i64, i64), (i64, i64));

/// An `arc_site` answer's key: the type, the builder's movement class and area (empty and 0: any ground), the wanted
/// place, the radius in thousandths of an elmo, the target.
type SiteKey = (usize, String, u32, (i64, i64), i64, (i64, i64));

/// `fire_place`'s choice: the lattice step, the steepest cell a place may be on, the share below the best a nearer
/// place may have, and whether the type stands in water (else on land).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaceRule {
    pub step: f64,
    pub max_slope: f64,
    pub tol: f64,
    pub water: bool,
}

/// `build_place`'s rule: the lattice step, the steepest cell a place may be on, the type's water depth limits (`None`:
/// no limit), and the radius its footprint is checked over (0: the candidate's cell alone).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuildRule {
    pub step: f64,
    pub max_slope: f64,
    pub min_depth: Option<f64>,
    pub max_depth: Option<f64>,
    pub radius: f64,
}

impl BuildRule {
    /// The rule of a unit type on the lattice `step`: its water depths and radius, and the slope
    /// `bar.fire_place_slope` (0.3).
    pub fn of(w: &World, def: &DefMsg, step: f64) -> BuildRule {
        BuildRule {
            step,
            max_slope: w.bar_param("bar.fire_place_slope", 0.3),
            min_depth: def.min_water_depth,
            max_depth: def.max_water_depth,
            radius: def.radius,
        }
    }
}

#[derive(Debug, Default)]
pub struct Terrain {
    /// The bridge's terrain (`None`: not come).
    pub grid: Option<Arc<TerrainMsg>>,
    /// The connected areas per movement class, made at the first read.
    areas: Mutex<BTreeMap<String, Arc<Areas>>>,
    /// The line-of-fire shares made: (cell, reach, muzzle and aim in tenths) -> share.
    fire: Mutex<HashMap<(usize, i64, i64, i64), f64>>,
    /// The `arc_clear` and `arc_site` answers made.
    arcs: Mutex<HashMap<ArcKey, bool>>,
    sites: Mutex<HashMap<SiteKey, Option<(i64, i64)>>>,
    /// The distance fields: (class, source cell) -> field, at most `WALK_CACHE` of them.
    walks: Mutex<WalkCache>,
    /// The fields of `walks` being made now: a second thread that wants one waits for the first (`walk_field`).
    making: Mutex<HashMap<WalkKey, Arc<OnceLock<Arc<WalkField>>>>>,
    /// (tests only) How many fields `walk_field` made.
    #[cfg(test)]
    pub(crate) walks_made: AtomicU64,
    /// The distance to the nearest dry cell per cell (thousandths of an elmo), made at the first read (`shore_dist`).
    shore: Mutex<Option<Arc<Vec<i32>>>>,
    /// The lattice sets made (`area_cells`): (class, area label, step) -> the places.
    lattices: Mutex<HashMap<(String, u32, i64), Arc<Vec<(f64, f64)>>>>,
    /// Per movement class, each cell's distance to the nearest cell the class cannot stand on or to the map's edge
    /// (thousandths of an elmo), made at the first read (`clearance`).
    clear: Mutex<BTreeMap<String, Arc<Vec<i32>>>>,
    /// `walk_clear`'s maps: (class, goal cell, clearance) -> field, their own `WAY_CACHE` of them.
    ways: Mutex<WalkCache>,
    /// The think (`World::gen`) in which `walk_clear` last made a map.
    way_made: Mutex<Option<u64>>,
    /// A frame beside others wanted a map the think could still make.
    way_wanted: AtomicBool,
    /// Raised when such a want is taken: the values read without the map are read again (`cache_versions`).
    way_epoch: AtomicU64,
    /// What `needs_plane` and `plane_spots` made and keep (`planes`).
    pub(crate) planes: Mutex<crate::planes::Planes>,
}

impl Terrain {
    /// Takes the bridge's terrain (a later one replaces it, and what was made of the earlier). A malformed one (a field
    /// whose rows are missing or of another length, no cells) is refused and the host stays as it was.
    pub fn set(&mut self, t: TerrainMsg) -> Result<(), String> {
        let n = t.nx * t.nz;
        if t.cell <= 0 || n == 0 {
            return Err(format!(
                "terrain refused: {} x {} cells of {} elmos",
                t.nx, t.nz, t.cell
            ));
        }
        for (name, len) in [
            ("h", t.h.len()),
            ("lo", t.lo.len()),
            ("hi", t.hi.len()),
            ("s", t.slope.len()),
        ] {
            if len != n {
                return Err(format!(
                    "terrain refused: {name} has {len} cells, not {n} ({} x {})",
                    t.nx, t.nz
                ));
            }
        }
        if !(t.block.is_empty() || t.block.len() == n) {
            return Err(format!(
                "terrain refused: b has {} cells, not {n}",
                t.block.len()
            ));
        }
        self.grid = Some(Arc::new(t));
        self.areas.lock().expect("areas").clear();
        self.fire.lock().expect("fire").clear();
        self.arcs.lock().expect("arcs").clear();
        self.sites.lock().expect("sites").clear();
        *self.walks.lock().expect("walks") = WalkCache::default();
        self.making.lock().expect("making").clear();
        *self.ways.lock().expect("ways") = WalkCache::default();
        *self.way_made.lock().expect("way_made") = None;
        *self.shore.lock().expect("shore") = None;
        self.lattices.lock().expect("lattices").clear();
        self.clear.lock().expect("clear").clear();
        *self.planes.lock().expect("planes") = Default::default();
        Ok(())
    }

    pub fn known(&self) -> bool {
        self.grid.is_some()
    }

    /// The class's description, where the terrain names it.
    pub fn class(&self, name: &str) -> Option<&MoveClassMsg> {
        self.grid.as_ref()?.classes.get(name)
    }

    /// The ground's height at a point (elmos; under 0: under water, whose surface is 0): between the four nearest cells'
    /// centres, linearly in each axis (at the map's edge the nearest centre's). Off the map, or no terrain: `None`.
    pub fn height(&self, x: f64, z: f64) -> Option<f64> {
        let g = self.grid.as_ref()?;
        let c = g.cell as f64;
        if x < 0.0 || z < 0.0 || x > g.nx as f64 * c || z > g.nz as f64 * c {
            return None;
        }
        Some(h_at(g, x, z))
    }

    /// The connected areas of a movement class (`None`: no terrain, or a class it does not name).
    pub fn areas(&self, name: &str) -> Option<Arc<Areas>> {
        let g = self.grid.as_ref()?;
        let c = g.classes.get(name)?;
        let mut m = self.areas.lock().expect("areas");
        if let Some(a) = m.get(name) {
            return Some(a.clone());
        }
        let a = Arc::new(make_areas(g, c));
        m.insert(name.to_string(), a.clone());
        Some(a)
    }

    /// The area of a class at a point: its cell's, else that of the nearest cell of an area within `snap` elmos of the
    /// point (by the cells' centres; equal distances: the earlier cell); 0: none. Off the map or no terrain: 0.
    pub fn area_at(&self, a: &Areas, x: f64, z: f64, snap: f64) -> u32 {
        let Some(g) = self.grid.as_ref() else {
            return 0;
        };
        snap_cell(a, g, x, z, snap).map_or(0, |i| a.label[i])
    }

    /// Can the class go from `a` to `b` (both in the same area, `a` taken within `snap.elmos` or, from a stranded place,
    /// within `snap.unit`, `b` taken within `snap.elmos`)? `None`: no terrain or no such class (answer as without terrain).
    pub fn reachable(&self, class: &str, a: (f64, f64), b: (f64, f64), snap: Snap) -> Option<bool> {
        let ar = self.areas(class)?;
        let g = self.grid.as_ref()?;
        let la = source_cell(&ar, g, a.0, a.1, snap).map_or(0, |i| ar.label[i]);
        let lb = self.area_at(&ar, b.0, b.1, snap.elmos);
        Some(la > 0 && la == lb)
    }

    /// Can the class go from `a` to some place within `r` of `b` (a cell of `a`'s area whose centre lies within `r` of
    /// `b`, or `b`'s own cell; `a` taken as `reachable` takes it)? `None` as `reachable`.
    pub fn reachable_near(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        r: f64,
        snap: Snap,
    ) -> Option<bool> {
        let ar = self.areas(class)?;
        let g = self.grid.as_ref()?;
        let la = source_cell(&ar, g, a.0, a.1, snap).map_or(0, |i| ar.label[i]);
        if la == 0 {
            return Some(false);
        }
        if cell_index(g, b.0, b.1).is_some_and(|i| ar.label[i] == la) {
            return Some(true);
        }
        let mut found = false;
        for_cells_within(g, b.0, b.1, r.max(0.0), |i, _| {
            found |= ar.label[i] == la;
        });
        Some(found)
    }

    /// The rank of the class's area at a point (1 the largest; 0: none within `snap`). `None` as `reachable`.
    pub fn area_rank(&self, class: &str, p: (f64, f64), snap: f64) -> Option<u32> {
        let ar = self.areas(class)?;
        let l = self.area_at(&ar, p.0, p.1, snap);
        Some(if l == 0 { 0 } else { ar.rank[l as usize] })
    }

    /// Is the axis-aligned rectangle (x0 to x1, z0 to z1, in elmos, the frame's sides in order) passable for a movement
    /// class: every cell whose centre lies in it passes for the class (its area label is above 0, the footprint
    /// included), and the rectangle lies on the map (a part off the map is not passable). `None`: no terrain or a class
    /// the terrain does not name.
    pub fn rect_clear(&self, class: &str, x0: f64, x1: f64, z0: f64, z1: f64) -> Option<bool> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let c = g.cell as f64;
        let (wx, wz) = (g.nx as f64 * c, g.nz as f64 * c);
        if x0 < 0.0 || z0 < 0.0 || x1 > wx || z1 > wz {
            return Some(false);
        }
        let ix0 = ((x0 / c).floor().max(0.0)) as usize;
        let ix1 = (((x1 / c).floor().max(0.0)) as usize).min(g.nx.saturating_sub(1));
        let iz0 = ((z0 / c).floor().max(0.0)) as usize;
        let iz1 = (((z1 / c).floor().max(0.0)) as usize).min(g.nz.saturating_sub(1));
        for iz in iz0..=iz1 {
            for ix in ix0..=ix1 {
                let (cx, cz) = ((ix as f64 + 0.5) * c, (iz as f64 + 0.5) * c);
                if cx < x0 || cx > x1 || cz < z0 || cz > z1 {
                    continue;
                }
                if ar.label[iz * g.nx + ix] == 0 {
                    return Some(false);
                }
            }
        }
        Some(true)
    }

    /// The distance field of a class from a source cell, made on demand by Dijkstra over the class's passable cells
    /// (footprint included), 8-connected with no corner cut, kept in an LRU of `WALK_CACHE` fields. `None`: no terrain
    /// or a class the terrain does not name.
    pub fn walk_field(&self, class: &str, src: usize) -> Option<Arc<WalkField>> {
        let key = (class.to_string(), src, 0);
        if let Some(f) = recall(&self.walks, &key) {
            return Some(f);
        }
        let g = self.grid.clone()?;
        let ar = self.areas(class)?;
        // one thread makes a field, any other that wants it meanwhile waits for that one
        let slot = self
            .making
            .lock()
            .expect("making")
            .entry(key.clone())
            .or_default()
            .clone();
        let f = slot
            .get_or_init(|| {
                // made and kept since the look above
                if let Some(f) = recall(&self.walks, &key) {
                    return f;
                }
                #[cfg(test)]
                self.walks_made.fetch_add(1, Ordering::Relaxed);
                let f = Arc::new(make_walk_field(&g, &ar, src));
                retain_field(&self.walks, key.clone(), f, WALK_CACHE)
            })
            .clone();
        self.making.lock().expect("making").remove(&key);
        Some(f)
    }

    /// `walk_clear`'s field to the goal cell `src`, its steps weighed by a clearance of `clear_milli` thousandths of
    /// an elmo: from its own cache, else made where the think `think` has made none yet. `None` besides: the think's
    /// one map is made, or this thread evaluates beside others (`in_parallel`).
    fn way_field(
        &self,
        class: &str,
        src: usize,
        clear_milli: i64,
        think: u64,
    ) -> Option<Arc<WalkField>> {
        let key = (class.to_string(), src, clear_milli);
        if let Some(f) = recall(&self.ways, &key) {
            return Some(f);
        }
        let g = self.grid.clone()?;
        let ar = self.areas(class)?;
        let room = self.clearance(class)?;
        {
            let mut made = self.way_made.lock().expect("way_made");
            if *made == Some(think) {
                return None;
            }
            if PARALLEL.with(Cell::get) {
                self.way_wanted.store(true, Ordering::Relaxed);
                note_want();
                return None;
            }
            *made = Some(think);
        }
        let f = Arc::new(make_field(&g, &ar, src, |i, j, len| {
            // a step costs its length, up to four times that at the wall and nothing extra from the clearance on
            let near = (room[i] as f64 + room[j] as f64) / 2.0 / clear_milli as f64;
            (len as f64 * (1.0 + 3.0 * (1.0 - near).max(0.0))).round() as i32
        }));
        Some(retain_field(&self.ways, key, f, WAY_CACHE))
    }

    /// Did a frame beside others want a map since the last take? The values read without it are then stale
    /// (`way_epoch`), and the caller evaluates in order.
    pub fn take_way_wanted(&self) -> bool {
        let wanted = self.way_wanted.swap(false, Ordering::Relaxed);
        if wanted {
            self.way_epoch.fetch_add(1, Ordering::Relaxed);
        }
        wanted
    }

    /// How often a want was taken (a part of the state's version).
    pub fn way_epoch(&self) -> u64 {
        self.way_epoch.load(Ordering::Relaxed)
    }

    /// (`wall_dist`) The clearance at a point's cell in thousandths of an elmo (`clearance`; 0 on a cell the class
    /// cannot stand on). `None`: no terrain, no such class, or a point off the map.
    pub fn wall_dist(&self, class: &str, p: (f64, f64)) -> Option<i32> {
        let i = cell_index(self.grid.as_ref()?, p.0, p.1)?;
        self.clearance(class).map(|room| room[i])
    }

    /// The shortest way's length in elmos for a class from `a` to `b`, each end taken at the nearest passable cell
    /// within `snap` (the source within `unit_snap`, as `reachable` takes it) plus the straight legs from the points to
    /// those cells' centres. `None`: no terrain or no such class (answer as without terrain), or no way (either end has
    /// no cell, or the destination is unreachable over the cells).
    pub fn walk_dist(&self, class: &str, a: (f64, f64), b: (f64, f64), snap: Snap) -> Option<f64> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let src = source_cell(&ar, g, a.0, a.1, snap)?;
        let dst = snap_cell(&ar, g, b.0, b.1, snap.elmos)?;
        let field = self.walk_field(class, src)?;
        let d = *field.dist.get(dst)?;
        if d >= WALK_INF {
            return None;
        }
        let cs = centre(g, src);
        let cd = centre(g, dst);
        Some(dist(a, cs) + d as f64 / 1000.0 + dist(cd, b))
    }

    /// The point `d` elmos along the shortest way from `a` to `b` for a class (the second point when the way is
    /// shorter, `a` when `d` is 0 or less); the source is taken within `unit_snap`. The way runs from `a` to the source
    /// cell's centre, along the traced cells' centres, and from the destination cell's centre to `b`. `None` as
    /// `walk_dist`.
    pub fn walk_toward(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        d: f64,
        snap: Snap,
    ) -> Option<(f64, f64)> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let src = source_cell(&ar, g, a.0, a.1, snap)?;
        let dst = snap_cell(&ar, g, b.0, b.1, snap.elmos)?;
        let field = self.walk_field(class, src)?;
        let path = walk_path(&field, src, dst)?;
        if d <= 0.0 {
            return Some(a);
        }
        let centre_dist = *field.dist.get(dst)? as f64 / 1000.0;
        let cs = centre(g, src);
        let cd = centre(g, dst);
        let total = dist(a, cs) + centre_dist + dist(cd, b);
        if d >= total {
            return Some(b);
        }
        // The polyline: a -> src centre -> ... -> dst centre -> b.
        let mut pts: Vec<(f64, f64)> = Vec::with_capacity(path.len() + 2);
        pts.push(a);
        pts.extend(path.iter().map(|&i| centre(g, i)));
        pts.push(b);
        let mut left = d;
        for w in pts.windows(2) {
            let seg = dist(w[0], w[1]);
            if left < seg {
                let t = if seg == 0.0 { 0.0 } else { left / seg };
                return Some((
                    w[0].0 + (w[1].0 - w[0].0) * t,
                    w[0].1 + (w[1].1 - w[0].1) * t,
                ));
            }
            left -= seg;
        }
        Some(b)
    }

    /// Where a unit of `class` coming from `a` toward `b` first reaches the ground `enter_class` stands on: the first
    /// cell of the class's shortest way that lies in the area of `enter_class` containing `b` (the shore it lands on,
    /// given as that cell's centre; `a` itself where it starts in that area); the source is taken within `unit_snap`.
    /// `None` as `walk_dist`, or where `b` has no area for `enter_class`.
    pub fn walk_enter(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        enter_class: &str,
        snap: Snap,
    ) -> Option<(f64, f64)> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let ear = self.areas(enter_class)?;
        let target = self.area_at(&ear, b.0, b.1, snap.elmos);
        if target == 0 {
            return None;
        }
        let src = source_cell(&ar, g, a.0, a.1, snap)?;
        let dst = snap_cell(&ar, g, b.0, b.1, snap.elmos)?;
        let field = self.walk_field(class, src)?;
        let path = walk_path(&field, src, dst)?;
        for &i in &path {
            if ear.label[i] == target {
                if i == src {
                    return Some(a);
                }
                return Some(centre(g, i));
            }
        }
        // The destination cell is in the area (its own snap found it), so the loop always finds one; keep None for
        // a path that cannot carry it (the destination snapped for `class` to a cell outside `ear`'s area cells).
        None
    }

    /// Each cell's distance to the nearest cell the class cannot stand on (footprint included, as the areas) or to the
    /// map's edge, in thousandths of an elmo: 0 on such a cell. Made once per class. `None`: no terrain or a class the
    /// terrain does not name.
    pub fn clearance(&self, class: &str) -> Option<Arc<Vec<i32>>> {
        if let Some(c) = self.clear.lock().expect("clear").get(class) {
            return Some(c.clone());
        }
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let c = Arc::new(make_clearance(g, &ar));
        self.clear
            .lock()
            .expect("clear")
            .insert(class.to_string(), c.clone());
        Some(c)
    }

    /// (`walk_clear`) The next place for a unit of `class` at `a` on its way to `b` that keeps clear of the walls. `b`
    /// itself where the straight line there is clear, and where there is no way, no terrain or no such class. Else the
    /// farthest place on the way, at most `ask.ahead` along it, whose straight line from `a` is clear (else the way's
    /// next place), moved `ask.lane` to the side. The ends are taken as `walk_toward` takes them.
    pub fn walk_clear(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        ask: Clear,
        snap: Snap,
    ) -> (f64, f64) {
        self.clear_place(class, a, b, ask, snap).unwrap_or(b)
    }

    fn clear_place(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        ask: Clear,
        snap: Snap,
    ) -> Option<(f64, f64)> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        if ask.clearance <= 0.0 {
            return None;
        }
        let src = source_cell(&ar, g, a.0, a.1, snap)?;
        let dst = snap_cell(&ar, g, b.0, b.1, snap.elmos)?;
        let room = self.clearance(class)?;
        let room_at =
            |p: (f64, f64)| cell_index(g, p.0, p.1).map_or(0.0, |i| room[i] as f64 / 1000.0);
        // A line is judged from the point itself, or from its cell's centre where the point is not on the ground its
        // end was taken on (a unit standing against a wall, a goal on closed ground).
        let on = |p: (f64, f64), cell: usize| match cell_index(g, p.0, p.1) {
            Some(i) if ar.label[i] == ar.label[cell] => p,
            _ => centre(g, cell),
        };
        let (from, to) = (on(a, src), on(b, dst));
        let lane_room = 2.0 * ask.clearance / 3.0;
        let step = g.cell as f64 / 4.0;
        // Clear: nowhere nearer to a wall than 2/3 of the clearance, or than the less room there is at either end.
        let clear = |p: (f64, f64)| {
            let need = lane_room.min(room_at(from)).min(room_at(p));
            let n = (dist(from, p) / step).ceil().max(1.0) as usize;
            need > 0.0
                && (0..=n).all(|k| {
                    let t = k as f64 / n as f64;
                    room_at((from.0 + (p.0 - from.0) * t, from.1 + (p.1 - from.1) * t)) >= need
                })
        };
        if clear(to) {
            return Some(b);
        }
        // the way: the field's source is the goal, so a whole group shares it
        let field = self.way_field(
            class,
            dst,
            (ask.clearance * 1000.0).round() as i64,
            ask.think,
        )?;
        let mut way = walk_path(&field, dst, src)?;
        way.reverse();
        // the places at most `ahead` along the way (always the first after the unit's own cell)
        let mut along = dist(from, centre(g, way[0]));
        let mut last = 0;
        for k in 1..way.len() {
            along += dist(centre(g, way[k - 1]), centre(g, way[k]));
            if along > ask.ahead && k > 1 {
                break;
            }
            last = k;
        }
        if last == 0 {
            return None;
        }
        let k = (1..=last)
            .rev()
            .find(|&k| clear(centre(g, way[k])))
            .unwrap_or(1);
        let place = centre(g, way[k]);
        let half = ask.half;
        let lane = ask.lane.clamp(-half.max(0.0), half.max(0.0));
        if lane == 0.0 {
            return Some(place);
        }
        // sideways to the way's direction at the place (taken over a few cells: a way of cells turns by 45 degrees)
        let back = centre(g, way[k.saturating_sub(4)]);
        let on_to = centre(g, way[(k + 4).min(way.len() - 1)]);
        let d = dist(back, on_to);
        if d <= 0.0 {
            return Some(place);
        }
        // to the right of travel for a positive lane (x east, z south: heading east, the right is south)
        let side = lane.signum();
        let n = (
            -(on_to.1 - back.1) / d * side,
            (on_to.0 - back.0) / d * side,
        );
        let beside = |t: f64| (place.0 + n.0 * t, place.1 + n.1 * t);
        // the free room on that side, up to the half-width; the lanes close up in proportion
        let floor = lane_room.min(room_at(place));
        let mut free = 0.0;
        while free < half {
            let t = (free + step).min(half);
            if room_at(beside(t)) < floor {
                break;
            }
            free = t;
        }
        let mut offset = lane.abs() * free / half;
        // shortened until the moved place keeps the floor and the straight line to it from `a` is clear too
        while offset > 0.0 {
            // the place is read in whole elmos: rounding must not carry it over onto closed ground
            let q = beside(offset);
            let q = (q.0.round(), q.1.round());
            if room_at(q) >= floor && clear(q) {
                return Some(q);
            }
            offset -= 1.0;
        }
        Some(place)
    }

    /// Is the straight line from `muzzle` elmos above the ground at `a` (above the water's surface where it is higher) to
    /// `aim` elmos above the ground at `b` clear of the ground? Sampled every half cell from half a cell after `a` to
    /// half a cell before `b`, the ground between the cells' centres. `None`: no terrain.
    pub fn line_clear(&self, a: (f64, f64), muzzle: f64, b: (f64, f64), aim: f64) -> Option<bool> {
        let g = self.grid.as_ref()?;
        Some(line_clear(g, a, muzzle, b, aim))
    }

    /// Whether a shell of type `unit` fired from `a` in the low arc passes over the ground to `b` (its range not
    /// counted). The answer is kept by (`unit`, `a`, `b`). `None`: no terrain.
    pub fn arc_clear(&self, unit: usize, a: (i64, i64), b: (i64, i64), shot: Shot) -> Option<bool> {
        let g = self.grid.as_ref()?;
        let key = (unit, a, b);
        if let Some(v) = self.arcs.lock().expect("arcs").get(&key) {
            return Some(*v);
        }
        let v = arc_free(g, (a.0 as f64, a.1 as f64), (b.0 as f64, b.1 as f64), shot);
        self.arcs.lock().expect("arcs").insert(key, v);
        Some(v)
    }

    /// The place nearest to `p` within `r` (on a lattice of `rule.step` around it, `p` itself first; equal distances:
    /// the earlier row, then the earlier column, as `fire_place`) from which a shell of type `unit` passes over the
    /// ground to `target`: on a dry cell of the builder's area no steeper than `rule.max_slope`, within `rule.range` of
    /// the target. The answer is kept. `None`: no terrain, or no such place.
    pub fn arc_site(
        &self,
        unit: usize,
        p: (i64, i64),
        r: f64,
        target: (i64, i64),
        shot: Shot,
        rule: &SiteRule,
    ) -> Option<(i64, i64)> {
        let g = self.grid.as_ref()?;
        let (class, label) = rule.area.clone().unwrap_or_default();
        let key = (unit, class, label, p, (r * 1000.0).round() as i64, target);
        if let Some(v) = self.sites.lock().expect("sites").get(&key) {
            return *v;
        }
        let areas = match &rule.area {
            Some((c, l)) => Some((self.areas(c)?, *l)),
            None => None,
        };
        let tf = (target.0 as f64, target.1 as f64);
        let v = lattice_within(r, rule.step.max(1.0))
            .into_iter()
            .map(|(dx, dz)| ((p.0 as f64 + dx).round(), (p.1 as f64 + dz).round()))
            .filter(|&q| {
                cell_index(g, q.0, q.1).is_some_and(|i| {
                    g.h[i] >= 0.0
                        && g.slope[i] as f64 <= rule.max_slope
                        && dist(q, tf) <= rule.range
                        && areas.as_ref().is_none_or(|(a, l)| a.label[i] == *l)
                })
            })
            .find(|&q| arc_free(g, q, tf, shot))
            .map(|q| (q.0 as i64, q.1 as i64));
        self.sites.lock().expect("sites").insert(key, v);
        v
    }

    /// The share of the ground points around the centre of `p`'s cell that a weapon standing there reaches with a clear
    /// line: 16 bearings on rings at a quarter, a half, three quarters and the whole of its reach, the points on the map
    /// counted. Made once per cell and geometry. `None`: no terrain, or `p` off the map.
    pub fn fire_share(&self, p: (f64, f64), w: Aim) -> Option<f64> {
        let g = self.grid.as_ref()?;
        let i = cell_index(g, p.0, p.1)?;
        let key = (
            i,
            w.range.round() as i64,
            (w.muzzle * 10.0).round() as i64,
            (w.aim * 10.0).round() as i64,
        );
        if let Some(s) = self.fire.lock().expect("fire").get(&key) {
            return Some(*s);
        }
        let s = fire_share(g, i, w);
        self.fire.lock().expect("fire").insert(key, s);
        Some(s)
    }

    /// The place within `r` of `p` (on a lattice of `rule.step` around it, `p` itself among them) whose `fire_share` is
    /// the highest: of the places within `rule.tol` of the best share, the nearest to `p` (then the earlier row, the
    /// earlier column). Places on cells steeper than `rule.max_slope`, or on water for a type that stands on land (on
    /// land for one that floats), are left out. `None`: no terrain, or no place left.
    pub fn fire_place(&self, p: (f64, f64), r: f64, w: Aim, rule: PlaceRule) -> Option<(i64, i64)> {
        let g = self.grid.clone()?;
        // the places that will do, nearest first, each with its share
        let mut cands: Vec<((i64, i64), f64)> = Vec::new();
        for (dx, dz) in lattice_within(r, rule.step.max(1.0)) {
            let q = (p.0 + dx, p.1 + dz);
            let Some(i) = cell_index(&g, q.0, q.1) else {
                continue;
            };
            if g.slope[i] as f64 > rule.max_slope || (g.h[i] < 0.0) != rule.water {
                continue;
            }
            let s = self.fire_share(q, w)?;
            cands.push(((q.0.round() as i64, q.1.round() as i64), s));
        }
        let best = cands.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        cands
            .into_iter()
            .find(|c| c.1 >= best - rule.tol)
            .map(|c| c.0)
    }

    /// The nearest lattice place of `rule.step` around `p` within `r` where a building may stand: its cell, and with
    /// `rule.radius` above 0 every cell within that radius too, is no steeper than `rule.max_slope` and lies within the
    /// rule's water depths (`stands_on`). Of equal distances the earlier row, the earlier column, as `fire_place`.
    /// `None`: no terrain, or no place left.
    pub fn build_place(&self, p: (f64, f64), r: f64, rule: BuildRule) -> Option<(i64, i64)> {
        let g = self.grid.clone()?;
        lattice_within(r, rule.step.max(1.0))
            .into_iter()
            .find_map(|(dx, dz)| {
                let q = (p.0 + dx, p.1 + dz);
                let i = cell_index(&g, q.0, q.1)?;
                if !stands_on(&g, i, &rule) {
                    return None;
                }
                if rule.radius > 0.0 {
                    let mut ok = true;
                    for_cells_within(&g, q.0, q.1, rule.radius, |m, _| {
                        ok &= stands_on(&g, m, &rule);
                    });
                    if !ok {
                        return None;
                    }
                }
                Some((q.0.round() as i64, q.1.round() as i64))
            })
    }

    /// Whether a building with a square footprint of half side `half` may stand at `p` by the engine's own building
    /// rule (CGameHelper::CheckTerrainConstraints for an immobile unit): every cell whose centre lies in the footprint
    /// has its lowest and highest corners within `tol` of the ground's height at `p` (the engine's maxHeightDif, 40 x
    /// tan(maxSlope) with the maxSlope the definition ends with, against the build height), and lies within `rule`'s
    /// water depths by its lowest and highest corners (as `build_place`'s cells). A floating building (`floats`) does
    /// not mind the height of a cell under water, as the engine's floaters do not mind the sea floor's slope. The
    /// footprint must lie on the map. `None`: no terrain. `build_place` tests single cells' slopes only, so the engine
    /// may still refuse a place it takes.
    pub fn footprint_flat(
        &self,
        p: (f64, f64),
        half: f64,
        tol: f64,
        rule: BuildRule,
        floats: bool,
    ) -> Option<bool> {
        let g = self.grid.clone()?;
        let c = g.cell as f64;
        if p.0 - half < 0.0
            || p.1 - half < 0.0
            || p.0 + half > g.nx as f64 * c
            || p.1 + half > g.nz as f64 * c
        {
            return Some(false);
        }
        let h0 = h_at(&g, p.0, p.1);
        let mut ok = true;
        for_cells_within(&g, p.0, p.1, half * std::f64::consts::SQRT_2, |i, _| {
            let (cx, cz) = centre(&g, i);
            if (cx - p.0).abs() >= half || (cz - p.1).abs() >= half {
                return;
            }
            let (lo, hi) = (g.lo[i] as f64, g.hi[i] as f64);
            let depth_ok =
                rule.max_depth.is_none_or(|m| -lo <= m) && rule.min_depth.is_none_or(|m| hi <= -m);
            // by the cell's lowest and highest corners: the engine tests each 8-elmo square of the cell
            let flat_ok = (lo - h0).abs() <= tol && (hi - h0).abs() <= tol || floats && hi < 0.0;
            ok &= depth_ok && flat_ok;
        });
        Some(ok)
    }

    /// The cell of `a`'s movement area for a class nearest `b`, its centre: where a unit of the class stands to reach
    /// `b` (where a ship stands to fire at `b` on the shore), as that cell's centre. `None`: no terrain, a class the
    /// terrain does not name, `a` has no area within `snap`, or no cell of its area lies within `r` of `b` (by the
    /// centres).
    pub fn area_point(
        &self,
        class: &str,
        a: (f64, f64),
        b: (f64, f64),
        r: f64,
        snap: f64,
    ) -> Option<(f64, f64)> {
        let g = self.grid.as_ref()?;
        let ar = self.areas(class)?;
        let la = self.area_at(&ar, a.0, a.1, snap);
        if la == 0 {
            return None;
        }
        nearest_cell(g, b.0, b.1, r.max(0.0), |i| ar.label[i] == la).map(|i| centre(g, i))
    }

    /// The length of the shortest way from a point's cell to the nearest dry cell (its centre at or above the water's
    /// surface, `h >= 0`), over the cells (8-connected, a side step a cell, a diagonal sqrt(2) cells; blocked cells do
    /// not exist here: it measures over water and land alike), in elmos: 0 on dry ground. Made once at the first read
    /// (a multi-source Dijkstra; `make_shore`). `None`: no terrain, off the map, or no dry cell on the map.
    pub fn shore_dist(&self, p: (f64, f64)) -> Option<f64> {
        let g = self.grid.as_ref()?;
        let i = cell_index(g, p.0, p.1)?;
        let field = {
            let mut m = self.shore.lock().expect("shore");
            if let Some(f) = m.clone() {
                f
            } else {
                let f = Arc::new(make_shore(g));
                *m = Some(f.clone());
                f
            }
        };
        let d = field[i];
        if d >= WALK_INF {
            None
        } else {
            Some(d as f64 / 1000.0)
        }
    }

    /// `area_cells`' lattice for a movement class from a point: the lattice points of `step` (at least 128 elmos;
    /// centres `((i + 0.5) * step, (k + 0.5) * step)`, z outer, x inner) for which the class's area containing `a`
    /// (within `snap`) has a cell within `step / 2`, each replaced by that area's cell centre nearest it, duplicates
    /// kept once. Cached by (class, area label, step). `None`: no terrain or a class it does not name (the caller
    /// answers every lattice point, as for a type that flies); an empty vec where `a` has no area for the class.
    pub fn area_cells(
        &self,
        class: &str,
        a: (f64, f64),
        step: f64,
        snap: f64,
    ) -> Option<Vec<(f64, f64)>> {
        let g = self.grid.as_ref()?;
        let step = step.max(128.0);
        let ar = self.areas(class)?;
        let la = self.area_at(&ar, a.0, a.1, snap);
        if la == 0 {
            return Some(Vec::new());
        }
        let key = (class.to_string(), la, step.round() as i64);
        if let Some(v) = self.lattices.lock().expect("lattices").get(&key) {
            return Some((**v).clone());
        }
        let half = step / 2.0;
        let mut out: Vec<(f64, f64)> = Vec::new();
        let mut seen: HashSet<(i64, i64)> = HashSet::new();
        for lp in lattice_points(
            g.nx as f64 * g.cell as f64,
            g.nz as f64 * g.cell as f64,
            step,
        ) {
            if let Some(i) = nearest_cell(g, lp.0, lp.1, half, |i| ar.label[i] == la) {
                let c = centre(g, i);
                if seen.insert((c.0.round() as i64, c.1.round() as i64)) {
                    out.push(c);
                }
            }
        }
        self.lattices
            .lock()
            .expect("lattices")
            .insert(key, Arc::new(out.clone()));
        Some(out)
    }
}

/// A cell's centre in elmos.
fn centre(g: &TerrainMsg, i: usize) -> (f64, f64) {
    let c = g.cell as f64;
    (((i % g.nx) as f64 + 0.5) * c, ((i / g.nx) as f64 + 0.5) * c)
}

/// The Euclidean distance in elmos between two places.
fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The nearest passable cell of an area set to a point (as `area_at` takes it: its own cell where it passes, else the
/// nearest by centre within `snap`, equal distances to the earlier cell).
fn snap_cell(a: &Areas, g: &TerrainMsg, x: f64, z: f64, snap: f64) -> Option<usize> {
    if let Some(i) = cell_index(g, x, z) {
        if a.label[i] > 0 {
            return Some(i);
        }
    }
    nearest_cell(g, x, z, snap, |i| a.label[i] > 0)
}

/// The nearest cell within `r` of a point (by the cells' centres) that passes; equal distances: the earlier cell.
fn nearest_cell(
    g: &TerrainMsg,
    x: f64,
    z: f64,
    r: f64,
    pass: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for_cells_within(g, x, z, r, |i, d2| {
        if pass(i) && best.is_none_or(|(bd, bi)| d2 < bd || (d2 == bd && i < bi)) {
            best = Some((d2, i));
        }
    });
    best.map(|(_, i)| i)
}

/// The source cell of a reach read from a point (the source side only; the destination keeps `snap_cell`): the nearest
/// passable cell within `snap.elmos` as `snap_cell`, or, when that is none or much smaller than the largest area
/// within `snap.unit`, the nearest cell of a large area within `snap.unit`. Large: an area of at least `snap.share`
/// (0 to 1) of the class's largest area; much smaller: less than an eighth of the largest area within `snap.unit`. With
/// `snap.unit` at or below `snap.elmos`, as `snap_cell`. Equal distances go to the earlier cell.
fn source_cell(ar: &Areas, g: &TerrainMsg, x: f64, z: f64, snap: Snap) -> Option<usize> {
    let base = snap_cell(ar, g, x, z, snap.elmos);
    if snap.unit <= snap.elmos {
        return base;
    }
    let share = snap.share.clamp(0.0, 1.0);
    let largest = ar.size.iter().copied().max().unwrap_or(0);
    if largest == 0 {
        return base;
    }
    let large_min = largest as f64 * share;
    let large = |i: usize| {
        let l = ar.label[i];
        l > 0 && (ar.size[l as usize] as f64) >= large_min
    };
    let Some(cand) = nearest_cell(g, x, z, snap.unit, large) else {
        return base;
    };
    if let Some(src) = base {
        let src_label = ar.label[src];
        if src_label > 0 {
            let mut wide = 0u32;
            for_cells_within(g, x, z, snap.unit, |i, _| {
                let l = ar.label[i];
                if l > 0 {
                    wide = wide.max(ar.size[l as usize]);
                }
            });
            if (ar.size[src_label as usize] as f64) * 8.0 >= wide as f64 {
                return base;
            }
        }
    }
    Some(cand)
}

/// The traced way from `src` to `dst` over `field` (`None`: no way reaches `dst`).
fn walk_path(field: &WalkField, src: usize, dst: usize) -> Option<Vec<usize>> {
    if field.dist.get(dst).copied().unwrap_or(WALK_INF) >= WALK_INF {
        return None;
    }
    let mut back = Vec::new();
    let mut cur = dst;
    loop {
        back.push(cur);
        if cur == src {
            break;
        }
        let p = *field.prev.get(cur)?;
        if p < 0 {
            return None;
        }
        cur = p as usize;
        if back.len() > field.dist.len() {
            return None;
        }
    }
    back.reverse();
    Some(back)
}

/// Dijkstra from `src` over the class's passable cells (label above 0), 8-connected, a diagonal step sqrt(2) cells, no
/// corner cut where either side cell is closed. Costs in thousandths of an elmo as integers, so equal ways break to the
/// earlier cell deterministically.
fn make_walk_field(g: &TerrainMsg, ar: &Areas, src: usize) -> WalkField {
    make_field(g, ar, src, |_, _, len| len)
}

/// The least cost of every cell from the starts (Dijkstra, 8 neighbours, in thousandths of an elmo), each with the cell
/// before it (a start: itself). `step(i, j, len, diagonal)`: what the step from `i` to `j` of `len` costs; `None`:
/// closed. Costs are integers, so equal ways break to the earlier cell.
fn spread(
    g: &TerrainMsg,
    starts: &[(i32, usize)],
    step: impl Fn(usize, usize, i32, bool) -> Option<i32>,
) -> WalkField {
    use std::cmp::Reverse;
    let (nx, nz) = (g.nx, g.nz);
    let side = g.cell as f64 * 1000.0;
    let cell_m = side.round() as i32;
    let diag_m = (side * std::f64::consts::SQRT_2).round() as i32;
    let mut dist = vec![WALK_INF; nx * nz];
    let mut prev = vec![-1i32; nx * nz];
    let mut heap = BinaryHeap::new();
    for &(d, i) in starts {
        dist[i] = d;
        prev[i] = i as i32;
        heap.push(Reverse((d, i)));
    }
    while let Some(Reverse((d, i))) = heap.pop() {
        if d != dist[i] {
            continue;
        }
        let (x, z) = (i % nx, i / nx);
        for dz in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let nx2 = x as i32 + dx;
                let nz2 = z as i32 + dz;
                if nx2 < 0 || nz2 < 0 || nx2 >= nx as i32 || nz2 >= nz as i32 {
                    continue;
                }
                let j = nz2 as usize * nx + nx2 as usize;
                let diagonal = dx != 0 && dz != 0;
                let len = if diagonal { diag_m } else { cell_m };
                let Some(cost) = step(i, j, len, diagonal) else {
                    continue;
                };
                let nd = d + cost;
                if nd < dist[j] {
                    dist[j] = nd;
                    prev[j] = i as i32;
                    heap.push(Reverse((nd, j)));
                }
            }
        }
    }
    WalkField { dist, prev }
}

/// Each cell's distance to the nearest cell of no area (spread from them at 0), the map counted as closed just outside
/// its edge, in thousandths of an elmo.
fn make_clearance(g: &TerrainMsg, ar: &Areas) -> Vec<i32> {
    let (nx, nz) = (g.nx, g.nz);
    let cell_m = (g.cell as f64 * 1000.0).round() as i32;
    let starts: Vec<(i32, usize)> = (0..nx * nz)
        .filter_map(|i| {
            let (x, z) = (i % nx, i / nx);
            if ar.label[i] == 0 {
                Some((0, i))
            } else {
                (x == 0 || z == 0 || x + 1 == nx || z + 1 == nz).then_some((cell_m, i))
            }
        })
        .collect();
    spread(g, &starts, |_, _, len, _| Some(len)).dist
}

/// The walk field of `make_walk_field`, a step from cell `i` to `j` of `len` costing `cost(i, j, len)`.
fn make_field(
    g: &TerrainMsg,
    ar: &Areas,
    src: usize,
    cost: impl Fn(usize, usize, i32) -> i32,
) -> WalkField {
    let nx = g.nx;
    let starts: Vec<(i32, usize)> = (src < nx * g.nz && ar.label[src] != 0)
        .then_some((0, src))
        .into_iter()
        .collect();
    spread(g, &starts, |i, j, len, diagonal| {
        // a diagonal step cuts no corner: the two cells that share it are open too
        let shut = ar.label[j] == 0
            || diagonal
                && (ar.label[i / nx * nx + j % nx] == 0 || ar.label[j / nx * nx + i % nx] == 0);
        (!shut).then(|| cost(i, j, len))
    })
}

/// The offsets of a lattice of `step` within `r`, the nearest first; of equal distances the earlier row, then the
/// earlier column.
pub fn lattice_within(r: f64, step: f64) -> Vec<(f64, f64)> {
    let n = (r.max(0.0) / step).floor() as i64;
    let mut out = Vec::new();
    for j in -n..=n {
        for k in -n..=n {
            let (dx, dz) = (k as f64 * step, j as f64 * step);
            if dx * dx + dz * dz > r * r + 1e-9 {
                continue;
            }
            out.push((dx, dz));
        }
    }
    // (a stable sort: equal distances stay in the rows' order)
    out.sort_by(|a, b| (a.0 * a.0 + a.1 * a.1).total_cmp(&(b.0 * b.0 + b.1 * b.1)));
    out
}

/// The lattice points of a `step` lattice over a map of `w` x `h` elmos: centres `((i + 0.5) * step, (k + 0.5) * step)`
/// on the map, z outer, x inner.
pub fn lattice_points(w: f64, h: f64, step: f64) -> Vec<(f64, f64)> {
    let step = step.max(128.0);
    let mut out = Vec::new();
    let mut k = 0usize;
    while (k as f64 + 0.5) * step < h {
        let mut i = 0usize;
        while (i as f64 + 0.5) * step < w {
            out.push(((i as f64 + 0.5) * step, (k as f64 + 0.5) * step));
            i += 1;
        }
        k += 1;
    }
    out
}

/// The distance to the nearest dry cell per cell, in thousandths of an elmo: spread from every dry cell (`h >= 0`, its
/// centre's height) at 0 over all cells; no dry cell: every value `WALK_INF`.
fn make_shore(g: &TerrainMsg) -> Vec<i32> {
    let starts: Vec<(i32, usize)> = (0..g.nx * g.nz)
        .filter(|i| g.h[*i] >= 0.0)
        .map(|i| (0, i))
        .collect();
    spread(g, &starts, |_, _, len, _| Some(len)).dist
}

/// The cell of a point (`None`: off the map).
fn cell_index(g: &TerrainMsg, x: f64, z: f64) -> Option<usize> {
    if x < 0.0 || z < 0.0 {
        return None;
    }
    let c = g.cell as f64;
    let (ix, iz) = ((x / c).floor() as usize, (z / c).floor() as usize);
    // the map's far edge belongs to its last cell
    let ix = if ix == g.nx && x <= g.nx as f64 * c {
        ix - 1
    } else {
        ix
    };
    let iz = if iz == g.nz && z <= g.nz as f64 * c {
        iz - 1
    } else {
        iz
    };
    (ix < g.nx && iz < g.nz).then_some(iz * g.nx + ix)
}

/// Every cell whose centre lies within `r` of the point, with its squared distance, in index order.
pub(crate) fn for_cells_within(
    g: &TerrainMsg,
    x: f64,
    z: f64,
    r: f64,
    mut f: impl FnMut(usize, f64),
) {
    let c = g.cell as f64;
    let x0 = (((x - r) / c - 0.5).floor().max(0.0)) as usize;
    let z0 = (((z - r) / c - 0.5).floor().max(0.0)) as usize;
    let x1 = (((x + r) / c - 0.5).ceil().max(0.0) as usize).min(g.nx.saturating_sub(1));
    let z1 = (((z + r) / c - 0.5).ceil().max(0.0) as usize).min(g.nz.saturating_sub(1));
    for iz in z0..=z1 {
        for ix in x0..=x1 {
            let (cx, cz) = ((ix as f64 + 0.5) * c, (iz as f64 + 0.5) * c);
            let d2 = (cx - x) * (cx - x) + (cz - z) * (cz - z);
            if d2 <= r * r {
                f(iz * g.nx + ix, d2);
            }
        }
    }
}

/// The ground's height at a point, between the cells' centres (clamped to the map).
fn h_at(g: &TerrainMsg, x: f64, z: f64) -> f64 {
    let c = g.cell as f64;
    let fx = (x / c - 0.5).clamp(0.0, (g.nx - 1) as f64);
    let fz = (z / c - 0.5).clamp(0.0, (g.nz - 1) as f64);
    let (ix, iz) = (fx.floor() as usize, fz.floor() as usize);
    let (ix1, iz1) = ((ix + 1).min(g.nx - 1), (iz + 1).min(g.nz - 1));
    let (tx, tz) = (fx - ix as f64, fz - iz as f64);
    let h = |i: usize, j: usize| g.h[j * g.nx + i] as f64;
    let a = h(ix, iz) * (1.0 - tx) + h(ix1, iz) * tx;
    let b = h(ix, iz1) * (1.0 - tx) + h(ix1, iz1) * tx;
    a * (1.0 - tz) + b * tz
}

/// The low arc from `a` to `b` against the ground (the engine's own line test for a cannon over the bridge's heights):
/// false where the shell does not carry so far or the ground reaches the arc, tested every 8 elmos up to 15/16 of the
/// way. Places less than 16 apart: true.
fn arc_free(g: &TerrainMsg, a: (f64, f64), b: (f64, f64), shot: Shot) -> bool {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let d = (dx * dx + dz * dz).sqrt();
    if d < 16.0 {
        return true;
    }
    let (v, gr) = (shot.v, shot.g);
    let y0 = h_at(g, a.0, a.1).max(0.0) + shot.muzzle;
    let dy = h_at(g, b.0, b.1) - y0;
    let under = v.powi(4) - 2.0 * v * v * gr * dy - gr * gr * d * d;
    if under < 0.0 {
        return false;
    }
    let l2 = d * d + dy * dy;
    let c = (2.0 * d * d * l2 * (v * v - gr * dy + under.sqrt())).sqrt() / (2.0 * l2);
    let u = c * dy / d + d * gr / (2.0 * c);
    let n = (c * c + u * u).sqrt();
    let (c, u) = (v * c / n, v * u / n);
    let mut s = 0.0;
    while s < 0.9375 * d {
        let y = y0 + s * (u - gr / 2.0) / c - s * s * gr / (2.0 * c * c);
        if h_at(g, a.0 + dx * s / d, a.1 + dz * s / d) > y - shot.margin {
            return false;
        }
        s += 8.0;
    }
    true
}

fn line_clear(g: &TerrainMsg, a: (f64, f64), muzzle: f64, b: (f64, f64), aim: f64) -> bool {
    let ya = h_at(g, a.0, a.1).max(0.0) + muzzle;
    let yb = h_at(g, b.0, b.1).max(0.0) + aim;
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let d = (dx * dx + dz * dz).sqrt();
    let step = g.cell as f64 / 2.0;
    if d <= 2.0 * step {
        return true;
    }
    let mut s = step;
    while s <= d - step {
        let t = s / d;
        let ground = h_at(g, a.0 + dx * t, a.1 + dz * t);
        if ground > ya + (yb - ya) * t {
            return false;
        }
        s += step;
    }
    true
}

fn fire_share(g: &TerrainMsg, i: usize, w: Aim) -> f64 {
    let c = g.cell as f64;
    let p = centre(g, i);
    let (wx, wz) = (g.nx as f64 * c, g.nz as f64 * c);
    let (mut n, mut clear) = (0u32, 0u32);
    for ring in RINGS {
        for (bx, bz) in BEARINGS {
            let q = (p.0 + bx * ring * w.range, p.1 + bz * ring * w.range);
            if q.0 < 0.0 || q.1 < 0.0 || q.0 > wx || q.1 > wz {
                continue;
            }
            n += 1;
            if line_clear(g, p, w.muzzle, q, w.aim) {
                clear += 1;
            }
        }
    }
    if n == 0 {
        1.0
    } else {
        clear as f64 / n as f64
    }
}

/// Does a cell pass for a building on its own: its slope no steeper than the rule's, and its squares' water depths
/// within the rule's limits. The depth of a cell stands between `-hi` (the shallowest: its highest corner) and `-lo`
/// (the deepest: as `cell_passes` takes it), so the building needs `-lo` at most the most it stands in and `hi` at most
/// the least it stands in.
fn stands_on(g: &TerrainMsg, i: usize, rule: &BuildRule) -> bool {
    if g.slope[i] as f64 > rule.max_slope {
        return false;
    }
    let (lo, hi) = (g.lo[i] as f64, g.hi[i] as f64);
    rule.max_depth.is_none_or(|m| -lo <= m) && rule.min_depth.is_none_or(|m| hi <= -m)
}

/// Does a cell pass for the class on its own (its squares, not yet its footprint)?
fn cell_passes(g: &TerrainMsg, c: &MoveClassMsg, i: usize) -> bool {
    let family = c.family.clamp(TANK, SHIP);
    if !g.block.is_empty() && g.block[i] & (1u8 << family) != 0 {
        return false;
    }
    let (lo, hi, s) = (g.lo[i] as f64, g.hi[i] as f64, g.slope[i] as f64);
    match family {
        TANK | KBOT => {
            s <= c.max_slope
                && -lo <= c.depth
                && (g.water_damage < WATER_DAMAGE_GROUND || lo >= 0.0)
        }
        HOVER => {
            if lo < 0.0 && g.water_damage >= WATER_DAMAGE_HOVER {
                false
            } else {
                s <= c.max_slope || hi < 0.0
            }
        }
        _ => hi <= -c.depth,
    }
}

/// The class's areas: the cells that pass, kept where every cell within half its footprint passes (a box filter, rows
/// then columns; beyond the map counts as not passing), labelled by side-sharing neighbours in index order.
fn make_areas(g: &TerrainMsg, c: &MoveClassMsg) -> Areas {
    let (nx, nz) = (g.nx, g.nz);
    let raw: Vec<bool> = (0..nx * nz).map(|i| cell_passes(g, c, i)).collect();
    let rx = ((c.xsize.max(1) / 2) * 8 / g.cell.max(1)) as usize;
    let rz = ((c.zsize.max(1) / 2) * 8 / g.cell.max(1)) as usize;
    let mut rows = raw.clone();
    if rx > 0 {
        for z in 0..nz {
            for x in 0..nx {
                let i = z * nx + x;
                rows[i] = x >= rx && x + rx < nx && (x - rx..=x + rx).all(|k| raw[z * nx + k]);
            }
        }
    }
    let mut pass = rows.clone();
    if rz > 0 {
        for z in 0..nz {
            for x in 0..nx {
                pass[z * nx + x] =
                    z >= rz && z + rz < nz && (z - rz..=z + rz).all(|k| rows[k * nx + x]);
            }
        }
    }
    let mut label = vec![0u32; nx * nz];
    let mut sizes: Vec<u32> = vec![0];
    let mut stack = Vec::new();
    for start in 0..nx * nz {
        if !pass[start] || label[start] != 0 {
            continue;
        }
        let l = sizes.len() as u32;
        sizes.push(0);
        label[start] = l;
        stack.push(start);
        while let Some(i) = stack.pop() {
            sizes[l as usize] += 1;
            let (x, z) = (i % nx, i / nx);
            let mut visit = |j: usize| {
                if pass[j] && label[j] == 0 {
                    label[j] = l;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < nx {
                visit(i + 1);
            }
            if z > 0 {
                visit(i - nx);
            }
            if z + 1 < nz {
                visit(i + nx);
            }
        }
    }
    let mut order: Vec<u32> = (1..sizes.len() as u32).collect();
    order.sort_by(|a, b| sizes[*b as usize].cmp(&sizes[*a as usize]).then(a.cmp(b)));
    let mut rank = vec![0u32; sizes.len()];
    for (r, l) in order.iter().enumerate() {
        rank[*l as usize] = r as u32 + 1;
    }
    Areas {
        label,
        rank,
        size: sizes,
    }
}
