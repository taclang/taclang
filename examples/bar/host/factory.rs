// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where a factory and the buildings round it stand: its facing by its free way out, its keep-clear zone, and the
//! host's search for a new one's place.

use crate::terrain::{lattice_within, BuildRule, Snap};
use crate::world::{Class, Mobility, World};

/// A factory's size (`bar.fx_size_<definition>`, else `bar.fx_size_default`): the side of its footprint in elmos.
/// Factories keep a clear zone (`fx_keep`) so that there is always space for their units to come out and move away;
/// a building placed in front of a factory's exit can trap a constructor in its yard for good.
fn fx_size(w: &World, ty: usize) -> f64 {
    let name = &w.types[ty].def.name;
    w.type_params
        .get(&format!("bar.fx_size_{name}"))
        .or_else(|| w.type_params.get("bar.fx_size_default"))
        .copied()
        .unwrap_or(144.0)
}

/// The factory search's footprint test: the half side of the type's square footprint
/// (`bar.fx_foot_NAME`, else `bar.fx_foot_default_elmos`, 48: a footprint of 6 x 6 squares) and the height a cell may
/// differ from the build height (`bar.fx_flat_elmos`, 16: the engine's maxHeightDif, 40 x tan(maxSlope), is 17.0 for a
/// building whose definition ends with a maxSlope of 23 degrees).
fn fx_flat(w: &World, ty: usize) -> (f64, f64) {
    let name = &w.types[ty].def.name;
    let half = w
        .type_params
        .get(&format!("bar.fx_foot_{name}"))
        .copied()
        .unwrap_or_else(|| w.bar_param("bar.fx_foot_default_elmos", 48.0));
    (
        half.max(8.0),
        w.bar_param("bar.fx_flat_elmos", 16.0).max(0.0),
    )
}

/// The unit vector of a facing (0 south: +z, 1 east: +x, 2 north: -z, 3 west: -x).
pub(crate) fn face_dir(face: i64) -> (f64, f64) {
    match face {
        0 => (0.0, 1.0),
        1 => (1.0, 0.0),
        2 => (0.0, -1.0),
        _ => (-1.0, 0.0),
    }
}

/// A factory's keep-clear zone in its own frame: along its facing from its back edge to `bar.fx_lane_elmos` beyond its
/// exit, across its width + `bar.fx_side_elmos` to each side (the lane in front, and the strips beside it by which
/// units leave round it). Whether a building of half size `r` centred at `p` reaches into it, and the nearest place
/// where it does not (out to a side, beyond the lane, or behind the factory).
fn fx_keep(
    w: &World,
    c: (i64, i64),
    size: f64,
    face: i64,
    p: (f64, f64),
    r: f64,
) -> Option<(f64, f64)> {
    let lane = w.bar_param("bar.fx_lane_elmos", 160.0);
    let side = w.bar_param("bar.fx_side_elmos", 48.0);
    let (dx, dz) = face_dir(face);
    let (ex, ez) = (-dz, dx);
    let (px, pz) = (p.0 - c.0 as f64, p.1 - c.1 as f64);
    let a = px * dx + pz * dz;
    let b = px * ex + pz * ez;
    let h = size / 2.0;
    let (a_lo, a_hi, b_hi) = (-h - r, h + lane + r, h + side + r);
    if a <= a_lo || a >= a_hi || b.abs() >= b_hi {
        return None;
    }
    // the nearest way out: to the side, beyond the lane, or behind the back edge
    let to_side = b_hi - b.abs();
    let beyond = a_hi - a;
    let behind = a - a_lo;
    let (na, nb) = if to_side <= beyond && to_side <= behind {
        (
            a,
            b.signum() * (b_hi + 1.0) + if b == 0.0 { b_hi + 1.0 } else { 0.0 },
        )
    } else if beyond <= behind {
        (a_hi + 1.0, b)
    } else {
        (a_lo - 1.0, b)
    };
    Some((
        c.0 as f64 + na * dx + nb * ex,
        c.1 as f64 + na * dz + nb * ez,
    ))
}

/// The half side of the square a building keeps free of a factory's zone.
fn building_half(w: &World, ty: usize) -> f64 {
    (w.types[ty].def.radius * 0.75).max(24.0)
}

/// What the place of a building of one type is chosen among: our factories with their zones, our buildings, and what
/// the type needs of its ground and of its own zone.
struct Site<'w> {
    w: &'w World,
    ty: usize,
    /// Each factory of ours: its place, size and facing.
    factories: Vec<((i64, i64), f64, i64)>,
    /// Each building of ours: its place and half size.
    buildings: Vec<((f64, f64), f64)>,
    rule: BuildRule,
    size: f64,
    lane: f64,
    side: f64,
    snap: f64,
    /// The movement class of what the type builds (`factory_move_class`).
    class: Option<String>,
}

impl<'w> Site<'w> {
    fn of(w: &'w World, ty: usize) -> Site<'w> {
        let factories = w
            .units
            .values()
            .filter(|u| w.types[u.ty].class == Class::Factory && w.types[u.ty].def.speed <= 0.0)
            .map(|u| {
                (
                    (u.x, u.z),
                    fx_size(w, u.ty),
                    factory_facing(w, u.ty, (u.x, u.z)),
                )
            })
            .collect();
        let buildings = w
            .units
            .values()
            .filter(|u| w.types[u.ty].def.speed <= 0.0)
            .map(|u| ((u.x as f64, u.z as f64), building_half(w, u.ty)))
            .collect();
        Site {
            w,
            ty,
            factories,
            buildings,
            rule: BuildRule::of(w, &w.types[ty].def, 1.0),
            size: fx_size(w, ty),
            lane: w.bar_param("bar.fx_lane_elmos", 160.0),
            side: w.bar_param("bar.fx_side_elmos", 48.0),
            snap: Snap::of(w).elmos,
            class: factory_move_class(w, ty),
        }
    }

    /// May the type stand at `p` by the terrain: its building rule there, and the engine's own over its square
    /// footprint (`fx_flat`)?
    fn stands(&self, p: (f64, f64)) -> bool {
        let terrain = &self.w.terrain;
        if terrain.build_place(p, 0.0, self.rule).is_none() {
            return false;
        }
        let (half, tol) = fx_flat(self.w, self.ty);
        let floats = self.rule.min_depth.is_some_and(|m| m > 0.0);
        terrain
            .footprint_flat(p, half, tol, self.rule, floats)
            .unwrap_or(true)
    }

    /// Does the zone of this factory at `q`, facing `face`, hold none of our buildings?
    fn own_zone_free(&self, q: (i64, i64), face: i64) -> bool {
        self.buildings
            .iter()
            .all(|(p, br)| fx_keep(self.w, q, self.size, face, *p, *br).is_none())
    }

    /// Is a building of half size `r` at `p` outside every keep-clear zone of our factories?
    fn outside_zones(&self, p: (f64, f64), r: f64) -> bool {
        self.factories
            .iter()
            .all(|(c, s, f)| fx_keep(self.w, *c, *s, *f, p, r).is_none())
    }

    /// The first of `cands` where the new factory may be set (`fx_search`'s tests); `own_zone_free`: its own zone must
    /// hold none of our buildings; `door` above 0: none within so many elmos before its door.
    fn search_pass(
        &self,
        cands: &[(f64, f64)],
        builder: Option<(&str, (f64, f64), f64)>,
        own_zone_free: bool,
        door: f64,
    ) -> Option<(i64, i64)> {
        let (w, snap) = (self.w, self.snap);
        let half = self.size / 2.0;
        let start = (w.start.0 as f64, w.start.1 as f64);
        for &qf in cands {
            if qf.0 < 0.0 || qf.1 < 0.0 || qf.0 > w.map.0 as f64 || qf.1 > w.map.1 as f64 {
                continue;
            }
            let q = (qf.0.round() as i64, qf.1.round() as i64);
            if !self.stands(qf) {
                continue;
            }
            let face = factory_facing(w, self.ty, q);
            // the first plant's side is tested over the lane it was chosen on
            let lane = if first_side(w, q) == Some(face) {
                w.bar_param("bar.fx_first_lane_elmos", 160.0)
            } else {
                self.lane
            };
            if let Some(c) = &self.class {
                if !factory_lane_open(w, c, q, half, lane, half + self.side, face, snap) {
                    continue;
                }
                let (fx, fz) = face_dir(face);
                let far = (qf.0 + fx * (half + lane), qf.1 + fz * (half + lane));
                if !w
                    .terrain
                    .reachable(c, far, start, Snap::within(snap))
                    .unwrap_or(true)
                {
                    continue;
                }
            }
            if own_zone_free && !self.own_zone_free(q, face) {
                continue;
            }
            // no building before the door: within `door` elmos of the front edge, across the factory's width
            if door > 0.0 {
                let (fx, fz) = face_dir(face);
                if self.buildings.iter().any(|(p, br)| {
                    let (px, pz) = (p.0 - qf.0, p.1 - qf.1);
                    let (a, b) = (px * fx + pz * fz, pz * fx - px * fz);
                    a + br > half && a - br < half + door && b.abs() < half + br
                }) {
                    continue;
                }
            }
            // never on a building's own ground
            if self
                .buildings
                .iter()
                .any(|(p, br)| ((qf.0 - p.0).powi(2) + (qf.1 - p.1).powi(2)).sqrt() < half + br)
            {
                continue;
            }
            if !self.outside_zones(qf, half) {
                continue;
            }
            // the builder reaches it (its own area within its build distance)
            if let Some((bc, bp, br)) = builder {
                if !w
                    .terrain
                    .reachable_near(bc, bp, qf, br, Snap::within(snap))
                    .unwrap_or(true)
                {
                    continue;
                }
            }
            return Some(q);
        }
        None
    }
}

/// A building's place moved out of every keep-clear zone of our factories (finished or not); a new
/// factory's place: the first slot along the line across its facing (every `bar.fx_slot_elmos`, up to four to each
/// side) whose own zone holds none of our buildings and that lies in no other factory's zone, else the place asked.
pub(crate) fn fx_place(w: &World, ty: usize, at: (i64, i64)) -> (i64, i64) {
    let clamp = |p: (f64, f64)| -> (i64, i64) {
        (
            (p.0.round() as i64).clamp(0, w.map.0.max(1)),
            (p.1.round() as i64).clamp(0, w.map.1.max(1)),
        )
    };
    let site = Site::of(w, ty);
    if w.types[ty].class == Class::Factory {
        let (dx, dz) = face_dir(factory_facing(w, ty, at));
        let (ex, ez) = (-dz, dx);
        let step = w.bar_param("bar.fx_slot_elmos", 220.0);
        for k in [0i64, 1, -1, 2, -2, 3, -3, 4, -4] {
            let p = clamp((
                at.0 as f64 + ex * step * k as f64,
                at.1 as f64 + ez * step * k as f64,
            ));
            let pf = (p.0 as f64, p.1 as f64);
            // A slot is kept only where the type may stand by the terrain (`Site::stands`), as `fx_search` tests it;
            // none: the place asked. Without this a slot can lie on a rock or in deep water. Without terrain: the
            // slots as they are.
            if site.own_zone_free(p, factory_facing(w, ty, p))
                && site.outside_zones(pf, site.size / 2.0)
                && (!w.terrain.known() || site.stands(pf))
            {
                return p;
            }
        }
        return at;
    }
    let r = building_half(w, ty);
    let mut p = (at.0 as f64, at.1 as f64);
    for _ in 0..4 {
        let mut moved = false;
        for (c, s, f) in &site.factories {
            if let Some(q) = fx_keep(w, *c, *s, *f, p, r) {
                p = q;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    clamp(p)
}

/// A new factory's place searched by the host, not by the bridge (which can set a second factory in
/// the first one's yard, or a platform facing a slope): the nearest lattice place (every `bar.fx_search_step_elmos`,
/// 32) within the order's search radius of the place asked, where the factory may stand by the terrain
/// (`Terrain::build_place`'s rule over its radius), its facing (`factory_facing`, at that place) has its exit lane open
/// for the class of what it builds and the lane's far end lies in our start's area for that class (no door into a
/// pocket), it lies in no other factory's keep-clear zone and its own zone holds none of our buildings (`fx_place`'s
/// tests); where no place keeps its own zone free (a crowded base), the nearest place with the other tests. The builder
/// (`builder`, our unit given the order), where its definition names a movement class the terrain knows, must reach the
/// place within its build distance and the factory's radius. `None` (then `fx_place` and the bridge's own search place
/// it): no terrain, not a factory, or no such place. A factory that builds no class the terrain names (an air factory)
/// is placed by the terrain and the zones alone.
pub(crate) fn fx_search(
    w: &World,
    ty: usize,
    at: (i64, i64),
    r: f64,
    builder: Option<(&str, (f64, f64), f64)>,
) -> Option<(i64, i64)> {
    if !w.terrain.known() || w.types[ty].class != Class::Factory || r <= 0.0 {
        return None;
    }
    let site = Site::of(w, ty);
    let step = w.bar_param("bar.fx_search_step_elmos", 32.0).max(8.0);
    // (`bar.fx_refused_s`) the places the bridge refused lately (World::refused_builds), each with the nudge the
    // bridge's search had round it: a candidate within that is left out
    let nudge = w.bar_param("bar.fx_search_nudge_elmos", 64.0).max(0.0);
    let refused: Vec<(f64, f64)> = if w.bar_param("bar.fx_refused_s", 0.0) > 0.0 {
        w.refused_builds
            .iter()
            .map(|(_, p)| (p.0 as f64, p.1 as f64))
            .collect()
    } else {
        Vec::new()
    };
    let cands: Vec<(f64, f64)> = lattice_within(r, step)
        .into_iter()
        .map(|(dx, dz)| (at.0 as f64 + dx, at.1 as f64 + dz))
        .filter(|q| {
            !refused
                .iter()
                .any(|p| ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt() <= nudge)
        })
        .collect();
    // Two passes: first a place whose own zone holds none of our buildings; else (a crowded base) the nearest place
    // whose lane is open by the terrain, the buildings in its zone left (its units walk round a building, not round a
    // cliff). Before that second one, a crowded base first asks for a place with no building of ours within
    // `bar.fx_door_elmos` (96; 0: not asked) before the door: a factory set just behind another one's back holds its
    // units for good. A factory without a class has no door.
    let door = if site.class.is_some() {
        w.bar_param("bar.fx_door_elmos", 96.0)
    } else {
        0.0
    };
    [(true, 0.0), (false, door), (false, 0.0)]
        .into_iter()
        .find_map(|(own_zone_free, door)| site.search_pass(&cands, builder, own_zone_free, door))
}

/// The facing (0 south, 1 east, 2 north, 3 west) from a place toward the map's centre, by the longer axis.
fn facing_to_centre(at: (i64, i64), map: (i64, i64)) -> i64 {
    let dx = map.0 / 2 - at.0;
    let dz = map.1 / 2 - at.1;
    if dx.abs() >= dz.abs() {
        if dx >= 0 {
            1
        } else {
            3
        }
    } else if dz >= 0 {
        0
    } else {
        2
    }
}

/// The movement class of what a factory builds, for its facing: the first build option whose movement class the terrain
/// names (a land factory's units' class). `None` where there is no such option (an air factory, a factory with no known
/// option, no terrain): the factory needs no lane or the lane cannot be tested, and it faces the centre.
fn factory_move_class(w: &World, ty: usize) -> Option<String> {
    for &opt in &w.types[ty].options {
        if let Mobility::Class(name) = w.mobility(opt) {
            return Some(name);
        }
    }
    None
}

/// Is a factory's exit lane in a facing open for its movement class: the lane (the factory's width plus
/// `bar.fx_side_elmos` to each side, `bar.fx_lane_elmos` deep from its front edge, as the keep-clear zone's lane) is
/// passable for the class (every cell whose centre lies in it passes, `Terrain::rect_clear`) and its far end is in the
/// factory's own movement area (the yard and the far end, each taken within `snap` as the reach reads take them, are
/// reachable for the class).
fn factory_lane_open(
    w: &World,
    class: &str,
    at: (i64, i64),
    half: f64,
    lane: f64,
    half_w: f64,
    face: i64,
    snap: f64,
) -> bool {
    let (dx, dz) = face_dir(face);
    let (x0, x1, z0, z1) = match face {
        1 => (
            at.0 as f64 + half,
            at.0 as f64 + half + lane,
            at.1 as f64 - half_w,
            at.1 as f64 + half_w,
        ),
        3 => (
            at.0 as f64 - half - lane,
            at.0 as f64 - half,
            at.1 as f64 - half_w,
            at.1 as f64 + half_w,
        ),
        0 => (
            at.0 as f64 - half_w,
            at.0 as f64 + half_w,
            at.1 as f64 + half,
            at.1 as f64 + half + lane,
        ),
        _ => (
            at.0 as f64 - half_w,
            at.0 as f64 + half_w,
            at.1 as f64 - half - lane,
            at.1 as f64 - half,
        ),
    };
    if !w.terrain.rect_clear(class, x0, x1, z0, z1).unwrap_or(false) {
        return false;
    }
    let far = (
        at.0 as f64 + dx * (half + lane),
        at.1 as f64 + dz * (half + lane),
    );
    // The yard is the factory's own place, not a unit's: the wider unit snap does not widen it (`unit_snap` at `snap`
    // disables it).
    w.terrain
        .reachable(class, (at.0 as f64, at.1 as f64), far, Snap::within(snap))
        .unwrap_or(true)
}

/// The two sides of the facing toward the map's centre, the one nearer the centre's direction first.
fn sides_to_centre(at: (i64, i64), map: (i64, i64)) -> (i64, i64) {
    let centre_face = facing_to_centre(at, map);
    let (cx, cz) = ((map.0 / 2 - at.0) as f64, (map.1 / 2 - at.1) as f64);
    let dot = |f: i64| {
        let (dx, dz) = face_dir(f);
        cx * dx + cz * dz
    };
    let a1 = (centre_face + 1) % 4;
    let a3 = (centre_face + 3) % 4;
    if dot(a1) >= dot(a3) {
        (a1, a3)
    } else {
        (a3, a1)
    }
}

/// The side the match's first factory takes at a place (`bar.fx_first_side`, see `factory_facing`), where the rule
/// holds there: the switch above 0, the place the first factory's (or none yet) and the centre's nearer side pointing
/// toward the centre at all. Its lane is `bar.fx_first_lane_elmos`.
fn first_side(w: &World, at: (i64, i64)) -> Option<i64> {
    let first = w.bar_param("bar.fx_first_side", 0.0) > 0.0
        && w.first_factory_at
            .is_none_or(|p| (p.0 - at.0).abs() <= 48 && (p.1 - at.1).abs() <= 48);
    let near = sides_to_centre(at, w.map).0;
    let (dx, dz) = face_dir(near);
    let toward = (w.map.0 / 2 - at.0) as f64 * dx + (w.map.1 / 2 - at.1) as f64 * dz > 0.0;
    (first && toward).then_some(near)
}

/// A factory's facing by its free way out: of the four facings, the one toward the map's centre when its exit lane is
/// open (`factory_lane_open`); else the open facing nearest the centre's direction (the nearer side, then the farther
/// side, then the opposite); none open: the centre's facing. Without terrain, or where the factory's movement class is
/// not known: the centre's facing. The keep-clear zone (`fx_place`) and a build order's facing (`Runtime::order_of`)
/// use this same facing.
///
/// With `bar.fx_first_side` above 0 the match's first factory (its place within 48 elmos of `World::first_factory_at`
/// in x and z, or none yet) takes the centre's nearer side instead, where that side points toward the centre at all and
/// its lane of `bar.fx_first_lane_elmos` (160) is open (without known terrain or class: where it points toward the
/// centre); else as above. The factory search (`Site::search_pass`) tests that side over the same lane.
pub(crate) fn factory_facing(w: &World, ty: usize, at: (i64, i64)) -> i64 {
    let centre_face = facing_to_centre(at, w.map);
    let (near, far) = sides_to_centre(at, w.map);
    let size = fx_size(w, ty);
    let half = size / 2.0;
    let side = w.bar_param("bar.fx_side_elmos", 48.0);
    let half_w = half + side;
    let snap = Snap::of(w).elmos;
    // the movement class whose lane can be tested: the terrain known and the class named
    let class = w
        .terrain
        .known()
        .then(|| factory_move_class(w, ty))
        .flatten()
        .filter(|c| w.terrain.areas(c).is_some());
    if let Some(face) = first_side(w, at) {
        let lane = w.bar_param("bar.fx_first_lane_elmos", 160.0);
        if class
            .as_ref()
            .is_none_or(|c| factory_lane_open(w, c, at, half, lane, half_w, face, snap))
        {
            return face;
        }
    }
    let Some(class) = class else {
        return centre_face;
    };
    let Some(ar) = w.terrain.areas(&class) else {
        return centre_face;
    };
    if w.terrain.area_at(&ar, at.0 as f64, at.1 as f64, snap) == 0 {
        return centre_face;
    }
    let lane = w.bar_param("bar.fx_lane_elmos", 160.0);
    let ordered = [centre_face, near, far, (centre_face + 2) % 4];
    for &face in &ordered {
        if factory_lane_open(w, &class, at, half, lane, half_w, face, snap) {
            return face;
        }
    }
    centre_face
}
