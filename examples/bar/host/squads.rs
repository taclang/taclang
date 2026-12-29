// SPDX-License-Identifier: MIT OR Apache-2.0
//! Squads: groups of our units the texts keep themselves. A squad is a set of our units with a mission, a value of an
//! enum the text declares; a unit is in at most one squad. The texts change squads with the binding's squad commands;
//! the changes are taken in at the end of the think, in the arbiter's order, and are seen from the next think on. A
//! unit that dies or is given away leaves its squad, and a squad left with no unit ends.
//!
//! Nothing here runs for texts without squad commands: they keep no squad.

use std::collections::BTreeMap;

use taclang::compile::Val;

/// One squad: its units (ascending ids), its mission, the think its mission was set (formed or changed) and the think
/// it was formed. Its lineage: the squad it split from and the squads merged into it; the units attached to it (counted
/// with it, owned elsewhere).
#[derive(Debug, Clone, PartialEq)]
pub struct Squad {
    pub units: Vec<i64>,
    pub mission: Val,
    pub since: i64,
    pub formed: i64,
    pub parent: Option<i64>,
    pub merged: Vec<i64>,
    pub attached: Vec<i64>,
}

impl Squad {
    fn new(mission: Val, now: i64, parent: Option<i64>) -> Squad {
        Squad {
            units: Vec::new(),
            mission,
            since: now,
            formed: now,
            parent,
            merged: Vec::new(),
            attached: Vec::new(),
        }
    }
}

/// The squads of the texts: by number (from 1, in the order they were formed), each unit's squad, the last number
/// given, and each attached unit's squad.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Squads {
    pub by_id: BTreeMap<i64, Squad>,
    pub of: BTreeMap<i64, i64>,
    pub last: i64,
    pub attached_of: BTreeMap<i64, i64>,
    /// The groups' version: raised whenever a change is taken in or units leave, so a versioned think cache
    /// re-evaluates only what read the groups.
    pub version: u64,
}

/// A squad command as the arbiter granted it (the units of ours, the squads as they stood at the start of the think).
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Form {
        units: Vec<i64>,
        mission: Val,
    },
    Join {
        squad: i64,
        units: Vec<i64>,
    },
    Release {
        squad: i64,
        units: Vec<i64>,
    },
    Merge {
        from: i64,
        into: i64,
    },
    Mission {
        squad: i64,
        mission: Val,
    },
    End {
        squad: i64,
    },
    /// A new squad of some of a squad's members, with its own mission; the squad it split from is its parent.
    Split {
        squad: i64,
        units: Vec<i64>,
        mission: Val,
    },
    /// Units attached to a squad (counted with it, owned elsewhere), and detached.
    Attach {
        squad: i64,
        units: Vec<i64>,
    },
    Detach {
        squad: i64,
        units: Vec<i64>,
    },
}

impl Change {
    /// The command's word in the trace.
    pub fn word(&self) -> &'static str {
        match self {
            Change::Form { .. } => "form",
            Change::Join { .. } => "join",
            Change::Release { .. } => "release",
            Change::Merge { .. } => "merge",
            Change::Mission { .. } => "mission",
            Change::End { .. } => "end",
            Change::Split { .. } => "split",
            Change::Attach { .. } => "attach",
            Change::Detach { .. } => "detach",
        }
    }

    /// The units the change puts into a squad as members (the owner table's arbiter reads them).
    pub fn entering(&self) -> &[i64] {
        match self {
            Change::Form { units, .. } | Change::Join { units, .. } => units,
            _ => &[],
        }
    }

    /// The change without the units `keep` refuses among those it puts into a squad.
    pub fn without(&self, keep: impl Fn(i64) -> bool) -> Change {
        match self {
            Change::Form { units, mission } => Change::Form {
                units: units.iter().copied().filter(|&u| keep(u)).collect(),
                mission: mission.clone(),
            },
            Change::Join { squad, units } => Change::Join {
                squad: *squad,
                units: units.iter().copied().filter(|&u| keep(u)).collect(),
            },
            other => other.clone(),
        }
    }
}

fn gone(id: i64) -> String {
    format!("squad {id} ended earlier in this think")
}

/// What one change did: the squad it made or changed with its mission and units after it (an ended squad: the units it
/// freed), or `None` where it changed nothing; and the squads it left with no unit, which ended (number, mission).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    pub squad: Option<(i64, Val, Vec<i64>)>,
    pub emptied: Vec<(i64, Val)>,
}

impl Squads {
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn get(&self, id: i64) -> Option<&Squad> {
        self.by_id.get(&id)
    }

    /// The squad of a unit, if any.
    pub fn of_unit(&self, unit: i64) -> Option<i64> {
        self.of.get(&unit).copied()
    }

    /// A unit leaves its squad (if in one); the squad ends when it was its last unit (returned with its mission).
    fn leave(&mut self, unit: i64) -> Option<(i64, Val)> {
        let id = self.of.remove(&unit)?;
        let s = self.by_id.get_mut(&id)?;
        s.units.retain(|&u| u != unit);
        if s.units.is_empty() {
            let s = self.by_id.remove(&id)?;
            for u in &s.attached {
                self.attached_of.remove(u);
            }
            return Some((id, s.mission));
        }
        None
    }

    /// A unit attached to a squad is attached no longer.
    fn detach(&mut self, unit: i64) {
        if let Some(id) = self.attached_of.remove(&unit) {
            if let Some(s) = self.by_id.get_mut(&id) {
                s.attached.retain(|&u| u != unit);
            }
        }
    }

    /// A unit is attached to a squad, and to no other.
    fn attach(&mut self, unit: i64, squad: i64) {
        self.detach(unit);
        self.attached_of.insert(unit, squad);
        if let Some(s) = self.by_id.get_mut(&squad) {
            if let Err(i) = s.attached.binary_search(&unit) {
                s.attached.insert(i, unit);
            }
        }
    }

    /// Takes a squad out of the store with all its units.
    pub fn take_out(&mut self, id: i64) -> Option<Squad> {
        let s = self.by_id.remove(&id)?;
        for u in &s.units {
            self.of.remove(u);
        }
        for u in &s.attached {
            self.attached_of.remove(u);
        }
        self.version += 1;
        Some(s)
    }

    fn stands(&self, id: i64) -> Result<(), String> {
        if self.by_id.contains_key(&id) {
            Ok(())
        } else {
            Err(gone(id))
        }
    }

    /// The group of a unit: the squad it is a member of, else the one it is attached to.
    pub fn group_of(&self, unit: i64) -> Option<i64> {
        self.of_unit(unit)
            .or_else(|| self.attached_of.get(&unit).copied())
    }

    /// A unit joins a squad (leaving its old one; the old one's end where it emptied); whether it changed squad.
    fn enter(&mut self, unit: i64, id: i64, emptied: &mut Vec<(i64, Val)>) -> bool {
        if self.of.get(&unit) == Some(&id) || !self.by_id.contains_key(&id) {
            return false;
        }
        emptied.extend(self.leave(unit));
        if let Some(s) = self.by_id.get_mut(&id) {
            if let Err(i) = s.units.binary_search(&unit) {
                s.units.insert(i, unit);
            }
            self.of.insert(unit, id);
        }
        true
    }

    /// Takes in one granted change at the think `now`; `ours` says whether a unit is ours. A change that names a squad
    /// that ended earlier in this think's changes does nothing (`Err` with the reason). Setting the mission a squad has
    /// already keeps its time; a join of a member and a release of a non-member change nothing.
    pub fn apply(
        &mut self,
        c: &Change,
        now: i64,
        ours: impl Fn(i64) -> bool,
    ) -> Result<Applied, String> {
        let mut a = Applied::default();
        let mut changed: Option<i64> = None;
        match c {
            Change::Form { units, mission } => {
                let units: Vec<i64> = units.iter().copied().filter(|&u| ours(u)).collect();
                if units.is_empty() {
                    return Err("no unit of ours".into());
                }
                self.last += 1;
                let id = self.last;
                self.by_id
                    .insert(id, Squad::new(mission.clone(), now, None));
                for u in units {
                    self.enter(u, id, &mut a.emptied);
                }
                changed = Some(id);
            }
            Change::Split {
                squad,
                units,
                mission,
            } => {
                self.stands(*squad)?;
                let units: Vec<i64> = units
                    .iter()
                    .copied()
                    .filter(|&u| self.of_unit(u) == Some(*squad))
                    .collect();
                if units.is_empty() {
                    return Err(format!("no member of squad {squad}"));
                }
                self.last += 1;
                let id = self.last;
                self.by_id
                    .insert(id, Squad::new(mission.clone(), now, Some(*squad)));
                for u in units {
                    self.enter(u, id, &mut a.emptied);
                }
                changed = Some(id);
            }
            Change::Attach { squad, units } => {
                self.stands(*squad)?;
                for &u in units.iter().filter(|&&u| ours(u)) {
                    if self.attached_of.get(&u) == Some(squad) {
                        continue;
                    }
                    self.attach(u, *squad);
                    changed = Some(*squad);
                }
            }
            Change::Detach { squad, units } => {
                self.stands(*squad)?;
                for &u in units {
                    if self.attached_of.get(&u) == Some(squad) {
                        self.detach(u);
                        changed = Some(*squad);
                    }
                }
            }
            Change::Join { squad, units } => {
                self.stands(*squad)?;
                for &u in units.iter().filter(|&&u| ours(u)) {
                    if self.enter(u, *squad, &mut a.emptied) {
                        changed = Some(*squad);
                    }
                }
            }
            Change::Release { squad, units } => {
                self.stands(*squad)?;
                for &u in units {
                    if self.of_unit(u) == Some(*squad) {
                        changed = Some(*squad);
                        a.emptied.extend(self.leave(u));
                    }
                }
            }
            Change::Merge { from, into } => {
                self.stands(*from)?;
                self.stands(*into)?;
                if from != into {
                    let units = self.by_id[from].units.clone();
                    let attached = self.by_id[from].attached.clone();
                    for u in units {
                        self.enter(u, *into, &mut a.emptied);
                    }
                    // Its attached units go with it; the lineage keeps its number.
                    for u in attached {
                        self.attach(u, *into);
                    }
                    if let Some(s) = self.by_id.get_mut(into) {
                        s.merged.push(*from);
                    }
                    // Its last unit gone, `from` has ended: by the merge, not as a squad left empty.
                    self.by_id.remove(from);
                    a.emptied.retain(|e| e.0 != *from);
                    changed = Some(*into);
                }
            }
            Change::Mission { squad, mission } => {
                let s = self.by_id.get_mut(squad).ok_or_else(|| gone(*squad))?;
                if s.mission != *mission {
                    s.mission = mission.clone();
                    s.since = now;
                    changed = Some(*squad);
                }
            }
            Change::End { squad } => {
                let s = self.take_out(*squad).ok_or_else(|| gone(*squad))?;
                a.squad = Some((*squad, s.mission, s.units));
                return Ok(a);
            }
        }
        if changed.is_some() || !a.emptied.is_empty() {
            self.version += 1;
        }
        // A release that emptied the squad: it ended (reported among `emptied`).
        a.squad = changed.map(|id| match self.by_id.get(&id) {
            Some(s) => (id, s.mission.clone(), s.units.clone()),
            None => {
                let mission = a.emptied.iter().find(|e| e.0 == id).map(|e| e.1.clone());
                (id, mission.unwrap_or(Val::None), Vec::new())
            }
        });
        Ok(a)
    }

    /// The units that are no longer ours leave their squads; the squads left with no unit end: their numbers and missions.
    pub fn prune(&mut self, ours: impl Fn(i64) -> bool) -> Vec<(i64, Val)> {
        let lost: Vec<i64> = self
            .attached_of
            .keys()
            .copied()
            .filter(|&u| !ours(u))
            .collect();
        let n_lost = lost.len();
        for u in lost {
            self.detach(u);
        }
        let gone: Vec<i64> = self.of.keys().copied().filter(|&u| !ours(u)).collect();
        let n_gone = gone.len();
        let ended: Vec<(i64, Val)> = gone.into_iter().filter_map(|u| self.leave(u)).collect();
        if n_lost > 0 || n_gone > 0 {
            self.version += 1;
        }
        ended
    }
}
