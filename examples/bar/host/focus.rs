// SPDX-License-Identifier: MIT OR Apache-2.0
//! Focus fire: the weapon-target assignment of our micro units.
//!
//! At every state and micro state (`World::refresh_combat`), when the texts' parameters set `bar.ff_cover` above 0, the
//! host assigns each of our micro units that is not held a target among the enemies in view within its weapon's reach
//! (its ground range plus the target's radius plus `bar.ff_slack_elmos`: no unit is sent anywhere, the target is only
//! the one it fires at first), so that
//!
//! - the damage on its way to an enemy (each assigned shooter's damage a second times its hit share against that type,
//!   `bar.ff_hit_<shooter>_<target>`, else `bar.ff_hit_<shooter>`, else `bar.ff_hit_default`, else 1, times its
//!   horizon: the longer of its reload and `bar.ff_horizon_tenths` tenths of a second) reaches about the enemy's health
//!   (`bar.ff_cover` times it) and no more: no overkill;
//! - the enemies go in the order of Smith's rule, the weight removed per second of fire: (its damage a second against
//!   ground + `bar.ff_value_dps` x its metal) x the expected fire of ours that reaches it / its health;
//! - an assignment holds (the unit's last pick, else the target its weapon aims at now) while its target is in view, in
//!   reach and still needs the fire (the damage on its way, the nearer holders first, under its need; times
//!   `bar.ff_stick` for a unit in the trade posture: a model group order's posture trade, `World::model_posture` 2; 1
//!   for every other unit) and no target in its reach comes first by more than `bar.ff_switch` (1.25) times its
//!   target's score; the others are handed out by that order, each enemy taking first the free units with the fewest
//!   choices, then the nearest; a unit with every target in its reach covered takes the least covered one.
//!
//! The texts read it with `focus_pick(U)` (the enemy, none: none), `focus_options(U)` (the enemies in its reach),
//! `focus_mates(U)` (the most other units of ours reaching one of them) and `focus_damage(E)` (the damage on its way).
//! A text that sets no `bar.ff_cover` computes nothing.
//!
//! The trade posture through a group and the long-range units' targets (not all units go for the same opponent at once,
//! which would be overkill, but the fire is still focused):
//! - a text puts a unit in the trade posture with `micro_trade(unit)` (an overlay, never sent): for `bar.ff_trade_s`
//!   seconds after it the unit counts as a model order's trade posture does (`ff_stick` applies to it);
//! - in the trade posture a shooter whose ground range is at least `bar.ff_lr_range` takes only the enemies the front
//!   cannot answer when one is in its reach: an armed enemy whose ground range is longer than the longest of our
//!   direct-fire units in the trade posture, or an armed building whose reach holds one of them and that none of our
//!   direct-fire shooters reaches; `focus_options` and `focus_mates` still count the whole fight;
//! - no shooter without a water weapon takes a building whose top lies under the water (its ground deeper than its
//!   height): it could not damage it.
//!
//! `bar.ff_trade_s` and `bar.ff_lr_range` are 0 (off) by default.
//!
//! A shooter with an enemy in its reach that can shoot at the ground (ground range and damage a second above 0) takes
//! only such enemies, also one already covered; with none in its reach nothing changes. `focus_options` and
//! `focus_mates` still count the whole fight.

use std::collections::BTreeMap;

use crate::world::{dist_milli, World};

/// The damage on its way covers the need (a thousandth of a health point short counts: 100 x 1.1 is 110.00000000000001).
fn covered(budget: f64, need: f64) -> bool {
    budget + 1e-3 >= need
}

/// The assignment's numbers, from the texts' bar.* parameters (`World::type_params`).
struct FocusParams {
    cover: f64,
    horizon_s: f64,
    value_dps: f64,
    slack: f64,
    /// (the trade posture) holders keep their target while the damage on its way is under this times its need; only
    /// holders whose model order's posture is trade (`World::model_posture` 2), every other holder at 1 (the survive
    /// posture: no more fire on a target than it needs)
    stick: f64,
    /// a holder leaves its target for one in its reach whose order score is above this times its target's
    switch: f64,
    /// a unit stamped with `micro_trade` within this many frames is in the trade posture (0: never)
    trade_frames: i64,
    /// a shooter whose ground range is at least this is a long-range one (0: none is)
    lr_range: f64,
}

/// An enemy in view as the assignment sees it.
struct Foe {
    id: i64,
    ty: usize,
    at: (i64, i64),
    hp: f64,
    weight: f64,
    /// a building whose top lies under the water's surface (its ground deeper than its height)
    sunk: bool,
}
/// One of our micro units that may be handed a target.
struct Shooter {
    id: i64,
    sticky: Option<i64>,
    /// (foe index, distance in thousandths, expected damage a second, damage on its way)
    opts: Vec<(usize, i64, f64, f64)>,
    /// the number of enemies in its reach before the long-range choice narrows `opts`
    all: usize,
    /// a long-range shooter in the trade posture
    lr: bool,
}
impl Shooter {
    /// Keeps only the options that pass, if any passes, and forgets a held target that went with them.
    fn keep_only(&mut self, pass: &[bool], foes: &[Foe]) {
        if self.opts.iter().any(|o| pass[o.0]) {
            self.opts.retain(|o| pass[o.0]);
            if self
                .sticky
                .is_some_and(|t| !self.opts.iter().any(|o| foes[o.0].id == t))
            {
                self.sticky = None;
            }
        }
    }
}

impl World {
    /// The share of a shooter type's damage that lands on a target type (the most specific `bar.ff_hit_` parameter; 1
    /// without one).
    fn ff_hit(&self, shooter: usize, target: usize) -> f64 {
        let s = &self.types[shooter].def.name;
        let t = &self.types[target].def.name;
        let p = &self.type_params;
        p.get(&format!("bar.ff_hit_{s}_{t}"))
            .or_else(|| p.get(&format!("bar.ff_hit_{s}")))
            .or_else(|| p.get("bar.ff_hit_default"))
            .copied()
            .unwrap_or(1.0)
            .clamp(0.0, 1.0)
    }

    /// Is the unit in the trade posture: its model order's posture is trade (`World::model_posture` 2), or a text
    /// stamped it with `micro_trade` within `bar.ff_trade_s` seconds?
    fn in_trade(&self, id: i64, fp: &FocusParams) -> bool {
        self.model_posture.get(&id).copied() == Some(2)
            || fp.trade_frames > 0
                && self
                    .trade_posture
                    .get(&id)
                    .is_some_and(|&f| self.frame - f <= fp.trade_frames)
    }

    /// Recomputes `focus`, `focus_damage`, `focus_options` and `focus_mates` (nothing without `bar.ff_cover`).
    pub fn refresh_focus(&mut self) {
        let cover = self.bar_param("bar.ff_cover", 0.0);
        if cover <= 0.0 {
            if !self.focus.is_empty() || !self.focus_damage.is_empty() {
                self.focus.clear();
                self.focus_damage.clear();
                self.focus_options.clear();
                self.focus_mates.clear();
            }
            return;
        }
        let fp = FocusParams {
            cover,
            horizon_s: self.bar_param("bar.ff_horizon_tenths", 10.0) / 10.0,
            value_dps: self.bar_param("bar.ff_value_dps", 0.0),
            slack: self.bar_param("bar.ff_slack_elmos", 0.0),
            stick: self.bar_param("bar.ff_stick", 1.0).max(1.0),
            switch: self.bar_param("bar.ff_switch", 1.25).max(1.0),
            trade_frames: self.frames(self.bar_param("bar.ff_trade_s", 0.0).max(0.0)),
            lr_range: self.bar_param("bar.ff_lr_range", 0.0).max(0.0),
        };
        let foes = self.focus_foes(&fp);
        let mut shooters = self.focus_shooters(&fp, &foes);
        let n = foes.len();
        // `focus_mates` counts the other units of ours reaching an enemy before the long-range choice: the text's "a
        // fight of several against several" is the whole fight's.
        let mut reach_all = vec![0i64; n];
        for s in &shooters {
            for o in &s.opts {
                reach_all[o.0] += 1;
            }
        }
        let mates: Vec<(i64, i64)> = shooters
            .iter()
            .map(|s| {
                let m = s.opts.iter().map(|o| reach_all[o.0] - 1).max().unwrap_or(0);
                (s.id, m.max(0))
            })
            .collect();
        self.narrow_targets(&fp, &foes, &mut shooters);
        let (pick, budget) = self.pick_targets(&fp, &foes, &shooters);
        self.focus = pick
            .iter()
            .map(|(&si, &fi)| (shooters[si].id, foes[fi].id))
            .collect();
        self.focus_damage = (0..n)
            .filter(|&i| budget[i] > 0.0)
            .map(|i| (foes[i].id, budget[i]))
            .collect();
        self.focus_options = shooters.iter().map(|s| (s.id, s.all as i64)).collect();
        self.focus_mates = mates.into_iter().collect();
    }

    /// The enemies in view (listed with their type by this message), on the ground, with their health.
    fn focus_foes(&self, fp: &FocusParams) -> Vec<Foe> {
        let terrain = &self.terrain;
        let frame = self.frame;
        self.enemies
            .values()
            .filter(|m| m.typed_frame == frame && m.typed_frame > 0)
            .filter_map(|m| {
                let t = m.ty?;
                let d = &self.types[t].def;
                if d.air {
                    return None;
                }
                let hp = m.hp.unwrap_or(d.max_hp).max(1.0);
                let threat = if d.ground_range > 0.0 {
                    d.dps.max(0.0)
                } else {
                    0.0
                };
                // a building of a land type (it does not float) under the surface: only a water weapon damages it (the
                // engine lets a ground shot burst on the surface)
                let sunk = d.speed <= 0.0
                    && !d.water
                    && terrain
                        .height(m.x as f64, m.z as f64)
                        .is_some_and(|h| h < -d.height.max(0.0));
                Some(Foe {
                    id: m.id,
                    ty: t,
                    at: (m.x, m.z),
                    hp,
                    weight: threat + fp.value_dps * d.metal.max(0.0),
                    sunk,
                })
            })
            .collect()
    }

    /// Our finished micro units not held, armed against the ground, each with the enemies in its reach.
    fn focus_shooters(&self, fp: &FocusParams, foes: &[Foe]) -> Vec<Shooter> {
        let mut hits: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        let mut shooters: Vec<Shooter> = Vec::new();
        for u in self.units.values() {
            if !u.done || !self.is_micro_unit(u) || self.micro_holds.contains_key(&u.id) {
                continue;
            }
            let d = &self.types[u.ty].def;
            if d.ground_range <= 0.0 || d.dps <= 0.0 {
                continue;
            }
            let horizon = d.reload_time.max(fp.horizon_s);
            let mut opts = Vec::new();
            for (i, f) in foes.iter().enumerate() {
                // never a target its weapons cannot damage
                if f.sunk && d.water_dps <= 0.0 {
                    continue;
                }
                let reach = d.ground_range + self.types[f.ty].def.radius.max(0.0) + fp.slack;
                let dm = dist_milli((u.x, u.z), f.at);
                if dm as f64 > reach * 1000.0 {
                    continue;
                }
                let hit = *hits
                    .entry((u.ty, f.ty))
                    .or_insert_with(|| self.ff_hit(u.ty, f.ty));
                let rate = d.dps * hit;
                opts.push((i, dm, rate, rate * horizon));
            }
            if opts.is_empty() {
                continue;
            }
            let prev = self.focus.get(&u.id).copied();
            let sticky = [prev, u.weapon.wtarget]
                .into_iter()
                .flatten()
                .find(|t| opts.iter().any(|o| foes[o.0].id == *t));
            let all = opts.len();
            let lr = fp.lr_range > 0.0 && d.ground_range >= fp.lr_range && self.in_trade(u.id, fp);
            shooters.push(Shooter {
                id: u.id,
                sticky,
                opts,
                all,
                lr,
            });
        }
        shooters
    }

    /// What each shooter may take of the enemies in its reach.
    fn narrow_targets(&self, fp: &FocusParams, foes: &[Foe], shooters: &mut [Shooter]) {
        let n = foes.len();
        // What can shoot comes first: a shooter with an armed enemy in its reach takes only those.
        let armed: Vec<bool> = foes
            .iter()
            .map(|f| {
                let d = &self.types[f.ty].def;
                d.ground_range > 0.0 && d.dps > 0.0
            })
            .collect();
        for s in shooters.iter_mut() {
            s.keep_only(&armed, foes);
        }
        // In the trade posture a long-range shooter takes only the enemies the front cannot answer, when it has one in
        // its reach: an armed enemy whose ground range is longer than the longest of our direct-fire units in the trade
        // posture, or an armed building whose reach holds one of those units of ours and that none of our direct-fire
        // shooters reaches. The direct-fire units keep the rest (the enemies go to the free units with the fewest
        // choices first), so what reaches the front is theirs; the need and its cover are unchanged: no overkill.
        if shooters.iter().any(|s| s.lr) {
            let lr_ids: Vec<i64> = shooters.iter().filter(|s| s.lr).map(|s| s.id).collect();
            let mut front = 0.0f64;
            let mut front_at: Vec<(i64, i64)> = Vec::new();
            for u in self.units.values() {
                if !u.done
                    || !self.is_micro_unit(u)
                    || lr_ids.contains(&u.id)
                    || !self.in_trade(u.id, fp)
                {
                    continue;
                }
                let d = &self.types[u.ty].def;
                if d.ground_range <= 0.0 || d.dps <= 0.0 || d.ground_range >= fp.lr_range {
                    continue;
                }
                front = front.max(d.ground_range);
                front_at.push((u.x, u.z));
            }
            let mut direct = vec![false; n];
            for s in shooters.iter().filter(|s| !s.lr) {
                for o in &s.opts {
                    direct[o.0] = true;
                }
            }
            let long: Vec<bool> = foes
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let d = &self.types[f.ty].def;
                    if d.ground_range <= 0.0 || d.dps <= 0.0 {
                        return false;
                    }
                    // longer than the front's longest: an enemy of the front's own range is the front's to answer
                    let outranges = !front_at.is_empty() && d.ground_range > front;
                    let shells = d.speed <= 0.0
                        && !direct[i]
                        && front_at
                            .iter()
                            .any(|&p| dist_milli(p, f.at) as f64 <= d.ground_range * 1000.0);
                    outranges || shells
                })
                .collect();
            for s in shooters.iter_mut().filter(|s| s.lr) {
                s.keep_only(&long, foes);
            }
        }
    }

    /// The picks (shooter index to foe index) and the damage on its way to each foe.
    fn pick_targets(
        &self,
        fp: &FocusParams,
        foes: &[Foe],
        shooters: &[Shooter],
    ) -> (BTreeMap<usize, usize>, Vec<f64>) {
        let n = foes.len();
        let need: Vec<f64> = foes.iter().map(|f| f.hp * fp.cover).collect();
        let mut fire = vec![0.0; n];
        for s in shooters {
            for o in &s.opts {
                fire[o.0] += o.2;
            }
        }
        let score: Vec<f64> = (0..n)
            .map(|i| foes[i].weight * fire[i] / foes[i].hp)
            .collect();
        let mut budget = vec![0.0; n];
        // The picks: shooter index -> foe index.
        let mut pick: BTreeMap<usize, usize> = BTreeMap::new();
        // 1. The holders: the nearer first, each while its target still needs the fire, and only while no target in its
        //    reach comes before it by more than `ff_switch` (a unit spread over several durable targets by the engine's
        //    first picks would otherwise stay spread).
        let mut hold: Vec<(i64, i64, usize, usize)> = Vec::new(); // (distance, id, shooter, opt)
        for (si, s) in shooters.iter().enumerate() {
            if let Some(t) = s.sticky {
                if let Some(oi) = s.opts.iter().position(|o| foes[o.0].id == t) {
                    let best = s.opts.iter().map(|o| score[o.0]).fold(0.0, f64::max);
                    if score[s.opts[oi].0] * fp.switch >= best {
                        hold.push((s.opts[oi].1, s.id, si, oi));
                    }
                }
            }
        }
        hold.sort_unstable();
        for &(_, _, si, oi) in &hold {
            let (fi, _, _, on_way) = shooters[si].opts[oi];
            // `ff_stick` counts only in the trade posture.
            let stick = if self.in_trade(shooters[si].id, fp) {
                fp.stick
            } else {
                1.0
            };
            if !covered(budget[fi], need[fi] * stick) {
                budget[fi] += on_way;
                pick.insert(si, fi);
            }
        }
        // 2. The enemies by Smith's rule, each taking free units with the fewest choices, then the nearest.
        let mut order: Vec<usize> = (0..n).filter(|&i| fire[i] > 0.0).collect();
        order.sort_by(|&a, &b| {
            score[b]
                .partial_cmp(&score[a])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(foes[a].id.cmp(&foes[b].id))
        });
        for &fi in &order {
            if covered(budget[fi], need[fi]) {
                continue;
            }
            // (choices, distance, id, shooter, damage on its way)
            let mut free: Vec<(usize, i64, i64, usize, f64)> = shooters
                .iter()
                .enumerate()
                .filter(|(si, _)| !pick.contains_key(si))
                .filter_map(|(si, s)| {
                    s.opts
                        .iter()
                        .find(|o| o.0 == fi)
                        .map(|o| (s.opts.len(), o.1, s.id, si, o.3))
                })
                .collect();
            free.sort_by_key(|x| (x.0, x.1, x.2));
            for (_, _, _, si, on_way) in free {
                if covered(budget[fi], need[fi]) {
                    break;
                }
                budget[fi] += on_way;
                pick.insert(si, fi);
            }
        }
        // 3. Every target in reach covered: the least covered one (ties: the higher order, then the lower id).
        for (si, s) in shooters.iter().enumerate() {
            if pick.contains_key(&si) {
                continue;
            }
            let best = s.opts.iter().min_by(|a, b| {
                let ra = budget[a.0] / need[a.0];
                let rb = budget[b.0] / need[b.0];
                ra.partial_cmp(&rb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(
                        score[b.0]
                            .partial_cmp(&score[a.0])
                            .unwrap_or(std::cmp::Ordering::Equal),
                    )
                    .then(foes[a.0].id.cmp(&foes[b.0].id))
            });
            if let Some(o) = best {
                budget[o.0] += o.3;
                pick.insert(si, o.0);
            }
        }
        (pick, budget)
    }
}
