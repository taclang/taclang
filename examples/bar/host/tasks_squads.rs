// SPDX-License-Identifier: MIT OR Apache-2.0
//! Squads as tasks, a child module of runtime.rs (`impl Runtime`).
//!
//! A squad of a mission a squad tactic names (`tactic T(Q: squad) ... squad MISSION, ...`) is an instance of that
//! tactic keyed by the squad (`Ent(SQUAD, its number)`). Its members are the task's members (owner entries granted to
//! the instance, at the tactic's `priority`), and nothing else stores them; its record besides the units (mission,
//! times, lineage, attached units) is `Tasks::squads`. A squad of any other mission stays in the squad store
//! (squads.rs): one squad is in one place, and a text without a squad tactic has no task squad at all.
//!
//! The squad commands on a task squad, and every command that moves a squad or units between the two places (a mission
//! of the other place, a merge or a split across), are taken in here at the end of the think, in the arbiter's order
//! with the store's; their `squads` record lines keep the store's words (`form`, `join`, ... with `squad`, `mission`,
//! `units`, `form`) and name the task (`task`), and the tasks write their `start`, `join`, `leave` and `end` handoff
//! lines. A task squad with no member left ends (`end`, why `no unit left`), at the full think's start after the
//! members that died left and at the think's end, as a store squad does.

use super::RecordSpec;
use serde_json::{json, Value};
use taclang::compile::Val;

use super::{show, Runtime};
use crate::binding::SQUAD;
use crate::owners::Owner;
use crate::squads::{Change, Squad};
use crate::tasks::TaskSquad;

/// Who asked for a squad command: the form, its priority and the frame.
#[derive(Clone, Copy)]
struct SquadBy<'a> {
    form: &'a str,
    prio: u8,
    frame: i64,
}

/// Why a squad command did nothing: an earlier one of this think ended its squad.
fn squad_gone(q: i64) -> String {
    format!("squad {q} ended earlier in this think")
}

impl Runtime {
    /// The squad tactic's loop of a mission, if a squad tactic names it.
    fn squad_loop(&self, mission: &Val) -> Option<usize> {
        self.world.tasks.squad_loops.get(mission).copied()
    }

    fn is_task_squad(&self, q: i64) -> bool {
        self.world.tasks.squads.contains_key(&q)
    }

    /// Is a granted squad change taken in here (a task squad's, or one that moves a squad or units into the tasks)
    /// rather than by the squad store? Never without a squad tactic.
    pub(super) fn squad_change_in_tasks(&self, c: &Change) -> bool {
        if self.world.tasks.squad_loops.is_empty() && self.world.tasks.squads.is_empty() {
            return false;
        }
        match c {
            Change::Form { mission, .. } => self.squad_loop(mission).is_some(),
            Change::Split { squad, mission, .. } | Change::Mission { squad, mission } => {
                self.is_task_squad(*squad) || self.squad_loop(mission).is_some()
            }
            Change::Merge { from, into } => self.is_task_squad(*from) || self.is_task_squad(*into),
            Change::Join { squad, .. }
            | Change::Release { squad, .. }
            | Change::End { squad }
            | Change::Attach { squad, .. }
            | Change::Detach { squad, .. } => self.is_task_squad(*squad),
        }
    }

    /// The members of a task squad that are ours now (ascending).
    fn task_squad_members(&self, q: i64) -> Vec<i64> {
        let Some(s) = self.world.tasks.squads.get(&q) else {
            return Vec::new();
        };
        self.world
            .tasks
            .members_of(&self.world.owners, s.inst)
            .into_iter()
            .filter(|u| self.world.units.contains_key(u))
            .collect()
    }

    /// A `squads` record line of a task squad as it stands (its members now).
    fn task_squad_line(&self, cmd: &str, q: i64, form: &str) -> Value {
        let (mission, task) = self
            .world
            .tasks
            .squads
            .get(&q)
            .map_or((Val::None, Value::Null), |s| {
                (s.mission.clone(), json!(s.inst))
            });
        json!({"cmd": cmd, "squad": q, "mission": self.enum_name(&mission), "units": self.task_squad_members(q),
               "form": form, "task": task})
    }

    /// A new instance of the squad tactic `li` keyed by the squad `q` (a new number where `q` is none), with its
    /// record; its `start` line names the form. Refused where the tactic's parent loop does not run.
    fn task_squad_begin(
        &mut self,
        li: usize,
        q: Option<i64>,
        mission: Val,
        parent: Option<i64>,
        form: &str,
        frame: i64,
    ) -> Result<i64, String> {
        let Some(p) = self.loops[li].parent.filter(|&p| self.loops[p].running) else {
            return Err(format!(
                "the squad tactic {}'s parent loop does not run",
                self.loops[li].name
            ));
        };
        let q = q.unwrap_or_else(|| {
            self.world.squads.last += 1;
            self.world.squads.last
        });
        let key = Val::Ent(SQUAD, q);
        let now = self.world.now;
        let record = self.loops[li].record_spec.as_ref().map(RecordSpec::start);
        let id = self.insts.spawn(li, key.clone(), record);
        self.world.tasks.begin(id, li, key.clone(), now);
        self.world.tasks.squads.insert(
            q,
            TaskSquad {
                inst: id,
                li,
                mission,
                since: now,
                formed: now,
                parent,
                merged: Vec::new(),
                attached: Vec::new(),
            },
        );
        let (name, parent_loop) = (self.loops[li].name.clone(), self.loops[p].name.clone());
        self.insts.line(
            frame,
            now,
            "start",
            json!({"loop": name, "key": show(&key), "id": id, "parent": parent_loop, "by": form}),
        );
        Ok(q)
    }

    /// The owner that keeps the unit `u` out of a task squad (its instance `inst`, none for one not begun yet), as the
    /// trace names it; none: the squad may take it. A squad command does not move a unit another owner holds
    /// (owners.rs): a live claim, or a grant of another task or loop, keeps it. The squad's own are taken: a member of
    /// the task squad `from` (the squad a split or merge hands from), and a store squad's grant of its member (the
    /// store squad `from` that moves into the tasks, or the one the unit leaves). A unit no live entry holds (free, a
    /// lapsed claim, a soft member) is free to take.
    ///
    /// A unit a micro hold holds (`World::micro_holds`) is kept out too (`a micro hold`), as claims and the allocation
    /// keep it out: a member it holds leaves its task at the next think's start, so a squad that took it would lose it
    /// again every think.
    fn squad_take_held(&self, u: i64, inst: Option<u32>, from: Option<i64>) -> Option<String> {
        if self.world.micro_holds.contains_key(&u) {
            return Some("a micro hold".to_string());
        }
        let w = self.world.owners.claim_of(u, self.world.now, self.thinks)?;
        let j = self.task_of_owner(w);
        if j.is_some() && j == inst {
            return None;
        }
        let from_task = from.and_then(|f| self.world.tasks.squads.get(&f).map(|s| s.inst));
        if j.is_some() && j == from_task {
            return None;
        }
        let own_store = [from, self.world.squads.of_unit(u)]
            .into_iter()
            .flatten()
            .any(|s| w.granted_by == format!("squad {s}"));
        if own_store {
            return None;
        }
        Some(w.describe())
    }

    /// The units a new task squad would take (`squad_take_held` none), in their order.
    fn squad_takeable(&self, units: &[i64], from: Option<i64>) -> Vec<i64> {
        units
            .iter()
            .copied()
            .filter(|&u| self.squad_take_held(u, None, from).is_none())
            .collect()
    }

    /// The units become members of the task squad `q` (a grant held by its instance, the tactic's `as:` tag else
    /// `task_member`, the tactic's priority else the form's): each leaves its store squad or its task first (a
    /// `release` record line, a `leave` line), with its handover line and the squad task's `join` (`via` `handed` from
    /// another task, else `grant`). A member already stays.
    ///
    /// A unit another owner holds (`squad_take_held`: a claim, an answer's or a parent's grant, another task; not the
    /// squad `from`'s own) stays with its holder and joins nothing: it leaves its store squad (one place; a `release`
    /// line with `why` `held by OWNER`, also where `from` is a store squad that moved into the tasks with this command,
    /// `from_mission` its mission there) and counts as a squad move refused.
    #[allow(clippy::too_many_arguments)]
    fn task_squad_take(
        &mut self,
        q: i64,
        units: &[i64],
        from: Option<(i64, Val)>,
        form: &str,
        prio: u8,
        word: &str,
        frame: i64,
        rec: &mut Vec<Value>,
    ) {
        let Some((inst, li)) = self.world.tasks.squads.get(&q).map(|s| (s.inst, s.li)) else {
            return;
        };
        let Some(holder) = self.holder_of(inst) else {
            return;
        };
        let Ok(member) = self.task_member_tag() else {
            return;
        };
        let (tag, tag_name) = self.task_tag_of(li, &member);
        let now = self.world.now;
        let why = format!("squad_{word} by {form} (squad {q})");
        let from_q = from.as_ref().map(|(f, _)| *f);
        for &u in units {
            if !self.world.units.contains_key(&u) {
                continue;
            }
            let old = self.world.owners.of.get(&u).cloned();
            let from_task = old.as_ref().and_then(|o| self.task_of_owner(o));
            if from_task == Some(inst) {
                continue;
            }
            // a unit another owner holds stays with it, out of every squad (one place)
            if let Some(by) = self.squad_take_held(u, Some(inst), from_q) {
                let held = format!("held by {by}");
                if let Some(sq) = self.world.squads.of_unit(u) {
                    self.store_release(sq, u, &held, rec);
                } else if let Some((f, t)) = from
                    .as_ref()
                    .filter(|(f, _)| !self.is_task_squad(*f) || *f == q)
                {
                    rec.push(json!({"cmd": "release", "squad": f, "mission": self.enum_name(t), "units": [u],
                                    "form": "(squads as tasks)", "why": held}));
                }
                self.world.owners.stats.moves_refused += 1;
                continue;
            }
            // one place: a unit in a store squad leaves it
            if let Some(sq) = self.world.squads.of_unit(u) {
                self.store_release(sq, u, &format!("joined squad {q}"), rec);
            }
            let owner = Owner {
                // a soft squad tactic's members are soft
                soft: self.squad_tactic_soft(li),
                ..Owner::granted(
                    tag.clone(),
                    tag_name.clone(),
                    form.to_string(),
                    self.task_prio(li, prio),
                    holder.clone(),
                    form,
                    now,
                    self.thinks,
                )
            };
            self.world
                .owners
                .put(frame, now, u, owner, old.as_ref(), &why);
            if let Some(j) = from_task {
                self.task_member_line("leave", u, j, ("why", &format!("into squad {q}")), frame);
            }
            let via = if from_task.is_some() {
                "handed"
            } else {
                "grant"
            };
            self.task_member_line("join", u, inst, ("via", via), frame);
            if let Some(ji) = self.world.tasks.insts.get_mut(&inst) {
                ji.had_member = true;
            }
            self.world.tasks.version += 1;
        }
    }

    /// A soft member of the task `j` another owner took (`why`: `taken by FORM (soft)`): where `j` is a task squad, the
    /// unit left the squad with its owner entry, and the squad's `release` record line (`units` the unit, as the squad
    /// store's release by the owner table) waits in `Tasks::squad_lines` for the next sweep. Nothing where `j` is no
    /// squad.
    pub(super) fn task_squad_soft_taken(&mut self, u: i64, j: u32, why: &str) {
        let Some((q, mission)) = self
            .world
            .tasks
            .squads
            .iter()
            .find(|(_, s)| s.inst == j)
            .map(|(q, s)| (*q, s.mission.clone()))
        else {
            return;
        };
        let line = json!({"cmd": "release", "squad": q, "mission": self.enum_name(&mission), "units": [u],
                          "form": "(owner table)", "why": why});
        self.world.tasks.squad_lines.push(line);
    }

    /// Is the squad tactic `li` soft: its squads' members are soft entries?
    pub(super) fn squad_tactic_soft(&self, li: usize) -> bool {
        self.world.tasks.loops.get(&li).is_some_and(|l| l.soft)
            && self.world.tasks.squad_loops.values().any(|&l| l == li)
    }

    /// A unit leaves its store squad (a `release` record line with `why`, and the squad's `end` where it emptied).
    fn store_release(&mut self, sq: i64, u: i64, why: &str, rec: &mut Vec<Value>) {
        let mission = self.world.squads.get(sq).map(|s| s.mission.clone());
        let now = self.world.now;
        let units = &self.world.units;
        let change = Change::Release {
            squad: sq,
            units: vec![u],
        };
        if let Ok(a) = self
            .world
            .squads
            .apply(&change, now, |x| units.contains_key(&x))
        {
            rec.push(json!({"cmd": "release", "squad": sq,
                            "mission": self.enum_name(&mission.unwrap_or(Val::None)), "units": [u],
                            "form": "(squads as tasks)", "why": why}));
            for (id, t) in &a.emptied {
                rec.push(
                    json!({"cmd": "end", "squad": id, "mission": self.enum_name(t), "units": [],
                                "why": "no unit left", "form": "(squads as tasks)"}),
                );
            }
        }
    }

    /// A unit is attached to no squad any more, in either place.
    fn squad_detach_any(&mut self, u: i64) {
        if let Some(q) = self.world.squads.attached_of.get(&u).copied() {
            let units = &self.world.units;
            let now = self.world.now;
            let _ = self.world.squads.apply(
                &Change::Detach {
                    squad: q,
                    units: vec![u],
                },
                now,
                |x| units.contains_key(&x),
            );
        }
        if let Some(q) = self.world.tasks.squad_attached_of.remove(&u) {
            if let Some(s) = self.world.tasks.squads.get_mut(&q) {
                s.attached.retain(|&x| x != u);
            }
            self.world.tasks.version += 1;
        }
    }

    /// The task squad `q` ends (`end`, `why`): its instance ends, its members are free (owners.rs `end_holder`).
    fn task_squad_end(&mut self, q: i64, why: &str, frame: i64) {
        if let Some(inst) = self.world.tasks.squads.get(&q).map(|s| s.inst) {
            self.end_inst(inst, "end", why, &[], frame);
        }
    }

    /// The task squad `q` with no member left ends (its record lines: `end`, why `no unit left`).
    fn task_squad_end_if_empty(&mut self, q: i64, form: &str, frame: i64, rec: &mut Vec<Value>) {
        if !self.is_task_squad(q) || !self.task_squad_members(q).is_empty() {
            return;
        }
        let mission = self.world.tasks.squads[&q].mission.clone();
        self.task_squad_end(q, "no unit left", frame);
        rec.push(
            json!({"cmd": "end", "squad": q, "mission": self.enum_name(&mission), "units": [],
                        "why": "no unit left", "form": form}),
        );
    }

    /// Every task squad with no member left ends: at a full think's start (after its members that died left) and at its
    /// end (after the squad changes and the claims of the think). The soft members other owners took since the last
    /// sweep come first (their `release` lines, `task_squad_soft_taken`); the allocation (phase 2a) sweeps too.
    pub(super) fn task_squads_sweep(&mut self, form: &str, frame: i64, rec: &mut Vec<Value>) {
        rec.append(&mut self.world.tasks.squad_lines);
        let qs: Vec<i64> = self.world.tasks.squads.keys().copied().collect();
        for q in qs {
            self.task_squad_end_if_empty(q, form, frame, rec);
        }
    }

    /// A unit that a store squad change put into a store squad leaves the task squad it was a member of (one place):
    /// its owner entry goes (the store squad's grant comes at the think's end, as for every member).
    pub(super) fn task_squads_after_store(&mut self, c: &Change, frame: i64) {
        if self.world.tasks.squads.is_empty() {
            return;
        }
        for &u in c.entering() {
            let Some(q) = self.world.squads.of_unit(u) else {
                continue;
            };
            if let Some(j) = self.world.tasks.squad_of_member(&self.world.owners, u) {
                let inst = self.world.tasks.squads[&j].inst;
                self.task_free(u, inst, &format!("joined squad {q}"), frame);
                self.world.tasks.version += 1;
            }
        }
    }

    /// A granted squad change taken in through the tasks (`squad_change_in_tasks`), at the think's end: the `squads`
    /// record lines, or why nothing changed (a squad that ended earlier in this think, no unit of ours).
    pub(super) fn task_squad_apply(
        &mut self,
        form: &str,
        prio: u8,
        c: &Change,
        frame: i64,
    ) -> Result<Vec<Value>, String> {
        let mut rec: Vec<Value> = Vec::new();
        let by = SquadBy { form, prio, frame };
        match c {
            Change::Form { units, mission } => self.squad_cmd_form(units, mission, by, &mut rec)?,
            Change::Join { squad, units } => self.squad_cmd_join(units, *squad, by, &mut rec)?,
            Change::Release { squad, units } => {
                self.squad_cmd_release(units, *squad, by, &mut rec)?
            }
            Change::End { squad } => self.squad_cmd_end(*squad, by, &mut rec)?,
            Change::Mission { squad, mission } => {
                self.squad_cmd_mission(mission, *squad, by, &mut rec)?
            }
            Change::Merge { from, into } => self.squad_cmd_merge(*from, *into, by, &mut rec)?,
            Change::Split {
                squad,
                units,
                mission,
            } => self.squad_cmd_split(units, mission, *squad, by, &mut rec)?,
            Change::Attach { squad, units } => {
                self.squad_cmd_attach(units, *squad, by, &mut rec)?
            }
            Change::Detach { squad, units } => {
                self.squad_cmd_detach(units, *squad, by, &mut rec)?
            }
        }
        Ok(rec)
    }

    /// `squad_form`: a new squad task of the mission's tactic takes the units.
    fn squad_cmd_form(
        &mut self,
        units: &[i64],
        mission: &Val,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, prio, frame } = by;
        let li = self
            .squad_loop(mission)
            .ok_or("no squad tactic of the mission")?;
        let units = self.ours(units);
        if units.is_empty() {
            return Err("no unit of ours".into());
        }
        // no task squad begins that would take no unit: every one is held by another owner
        if self.squad_takeable(&units, None).is_empty() {
            return Err(format!(
                "every unit held by another owner (unit {})",
                units[0]
            ));
        }
        let q = self.task_squad_begin(li, None, mission.clone(), None, form, frame)?;
        self.task_squad_take(q, &units, None, form, prio, "form", frame, rec);
        rec.push(self.task_squad_line("form", q, form));
        Ok(())
    }

    /// `squad_join`: the units join a task squad.
    fn squad_cmd_join(
        &mut self,
        units: &[i64],
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, prio, frame } = by;
        if !self.is_task_squad(squad) {
            return Err(squad_gone(squad));
        }
        let units = self.ours(units);
        let before = self.task_squad_members(squad);
        self.task_squad_take(squad, &units, None, form, prio, "join", frame, rec);
        // (a join of members only changes nothing: no line, as the store)
        if self.task_squad_members(squad) != before {
            rec.push(self.task_squad_line("join", squad, form));
        }
        Ok(())
    }

    /// `squad_release`: the members named are free; an emptied squad ends.
    fn squad_cmd_release(
        &mut self,
        units: &[i64],
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, frame, .. } = by;
        let Some(inst) = self.world.tasks.squads.get(&squad).map(|s| s.inst) else {
            return Err(squad_gone(squad));
        };
        let members = self.task_squad_members(squad);
        let mut any = false;
        for u in units.iter().filter(|u| members.contains(u)) {
            self.task_free(*u, inst, &format!("squad_release by {form}"), frame);
            self.world.tasks.version += 1;
            any = true;
        }
        if any {
            rec.push(self.task_squad_line("release", squad, form));
        }
        self.task_squad_end_if_empty(squad, form, frame, rec);
        Ok(())
    }

    /// `squad_end`.
    fn squad_cmd_end(
        &mut self,
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, frame, .. } = by;
        if !self.is_task_squad(squad) {
            return Err(squad_gone(squad));
        }
        let line = self.task_squad_line("end", squad, form);
        self.task_squad_end(squad, &format!("squad_end by {form}"), frame);
        rec.push(line);
        Ok(())
    }

    /// `squad_mission`: the same tactic's record, another tactic's new instance, or a move between the squad store
    /// and the tasks.
    fn squad_cmd_mission(
        &mut self,
        mission: &Val,
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, prio, frame } = by;
        let now = self.world.now;
        let q = squad;
        if !self.squad_stands(q) {
            return Err(squad_gone(q));
        }
        let to = self.squad_loop(mission);
        match (self.world.tasks.squads.get(&q).cloned(), to) {
            // the same squad tactic: the mission is the squad's record, the task stays
            (Some(s), Some(li)) if s.li == li => {
                // (the mission it has already: nothing changes, no line, as the store)
                if s.mission == *mission {
                    return Ok(());
                }
                if let Some(r) = self.world.tasks.squads.get_mut(&q) {
                    r.mission = mission.clone();
                    r.since = now;
                }
                self.world.tasks.version += 1;
            }
            // another squad tactic: a new instance of it keyed by the squad takes every member (the
            // hand of a restart), the old one ends
            (Some(s), Some(li)) => {
                let old = s.inst;
                self.task_squad_begin(li, Some(q), mission.clone(), s.parent, form, frame)?;
                let new = self.world.tasks.squads[&q].inst;
                if let Some(r) = self.world.tasks.squads.get_mut(&q) {
                    r.formed = s.formed;
                    r.merged = s.merged.clone();
                    r.attached = s.attached.clone();
                }
                self.end_inst_to(
                    old,
                    "end",
                    &format!("squad_mission by {form}"),
                    &[],
                    Some(new),
                    frame,
                );
            }
            // a mission of the squad store: the squad goes there with its members
            (Some(s), None) => {
                let members = self.task_squad_members(q);
                let st = &mut self.world.squads;
                for &u in &members {
                    st.of.insert(u, q);
                }
                for &u in &s.attached {
                    st.attached_of.insert(u, q);
                }
                st.by_id.insert(
                    q,
                    Squad {
                        units: members,
                        mission: mission.clone(),
                        since: now,
                        formed: s.formed,
                        parent: s.parent,
                        merged: s.merged.clone(),
                        attached: s.attached.clone(),
                    },
                );
                st.version += 1;
                for u in &s.attached {
                    self.world.tasks.squad_attached_of.remove(u);
                }
                if let Some(r) = self.world.tasks.squads.get_mut(&q) {
                    r.attached.clear();
                }
                self.task_squad_end(
                    q,
                    &format!("squad_mission by {form} (to the squad store)"),
                    frame,
                );
                let units = self
                    .world
                    .squads
                    .get(q)
                    .map(|x| x.units.clone())
                    .unwrap_or_default();
                rec.push(
                    json!({"cmd": "mission", "squad": q, "mission": self.enum_name(mission),
                                "units": units, "form": form}),
                );
                return Ok(());
            }
            // a store squad whose new mission a squad tactic names: it becomes that tactic's task
            (None, Some(li)) => {
                let Some(s) = self.world.squads.take_out(q) else {
                    return Err(squad_gone(q));
                };
                self.task_squad_begin(li, Some(q), mission.clone(), s.parent, form, frame)?;
                if let Some(r) = self.world.tasks.squads.get_mut(&q) {
                    r.formed = s.formed;
                    r.merged = s.merged.clone();
                    r.attached = s.attached.clone();
                }
                for &u in &s.attached {
                    self.world.tasks.squad_attached_of.insert(u, q);
                }
                let units = self.ours(&s.units);
                // only the squad's own: a member another owner holds stays with it
                self.task_squad_take(
                    q,
                    &units,
                    Some((q, s.mission.clone())),
                    form,
                    prio,
                    "mission",
                    frame,
                    rec,
                );
            }
            (None, None) => return Err(squad_gone(q)),
        }
        rec.push(self.task_squad_line("mission", q, form));
        Ok(())
    }

    /// `squad_merge`, between task squads or with a store squad on one side.
    fn squad_cmd_merge(
        &mut self,
        from: i64,
        into: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, prio, frame } = by;
        let now = self.world.now;
        if !self.squad_stands(from) {
            return Err(squad_gone(from));
        }
        if !self.squad_stands(into) {
            return Err(squad_gone(into));
        }
        if from == into {
            return Ok(());
        }
        let (units, attached) = match self.world.squad_record(from) {
            Some(s) => (self.ours(&s.units), s.attached.clone()),
            None => return Err(squad_gone(from)),
        };
        if self.is_task_squad(into) {
            if let Some(s) = self.world.squads.take_out(from) {
                // a store squad into a task squad: it ends by the merge (not as emptied)
                // only the squad's own: a member another owner holds stays with it
                self.task_squad_take(
                    into,
                    &units,
                    Some((from, s.mission.clone())),
                    form,
                    prio,
                    "merge",
                    frame,
                    rec,
                );
            } else {
                // a task squad into a task squad: its members handed, its instance ends
                let old = self.world.tasks.squads[&from].inst;
                let new = self.world.tasks.squads[&into].inst;
                self.end_inst_to(
                    old,
                    "end",
                    &format!("squad_merge by {form} into squad {into}"),
                    &[],
                    Some(new),
                    frame,
                );
            }
            for u in attached {
                self.squad_detach_any(u);
                self.world.tasks.squad_attached_of.insert(u, into);
                if let Some(r) = self.world.tasks.squads.get_mut(&into) {
                    if let Err(i) = r.attached.binary_search(&u) {
                        r.attached.insert(i, u);
                    }
                }
            }
            if let Some(r) = self.world.tasks.squads.get_mut(&into) {
                r.merged.push(from);
            }
            self.world.tasks.version += 1;
            let mut line = self.task_squad_line("merge", into, form);
            line["from"] = json!(from);
            rec.push(line);
        } else {
            // a task squad into a store squad: its members join it, its instance ends (they are free of
            // it; the store squad's grant comes at the think's end)
            let st_units = &self.world.units;
            self.world
                .squads
                .apply(
                    &Change::Join {
                        squad: into,
                        units: units.clone(),
                    },
                    now,
                    |x| st_units.contains_key(&x),
                )
                .map_err(|e| e.to_string())?;
            for u in attached {
                self.squad_detach_any(u);
                let _ = self.world.squads.apply(
                    &Change::Attach {
                        squad: into,
                        units: vec![u],
                    },
                    now,
                    |_| true,
                );
            }
            if let Some(s) = self.world.squads.by_id.get_mut(&into) {
                s.merged.push(from);
            }
            self.task_squad_end(
                from,
                &format!("squad_merge by {form} into squad {into}"),
                frame,
            );
            let s = self.world.squads.get(into).cloned();
            rec.push(json!({"cmd": "merge", "squad": into,
                            "mission": self.enum_name(&s.as_ref().map_or(Val::None, |x| x.mission.clone())),
                            "units": s.map_or_else(Vec::new, |x| x.units), "form": form, "from": from}));
        }
        Ok(())
    }

    /// `squad_split`: some members become a new squad, a task squad where a tactic has the mission.
    fn squad_cmd_split(
        &mut self,
        units: &[i64],
        mission: &Val,
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, prio, frame } = by;
        let now = self.world.now;
        let q = squad;
        let Some(src) = self.world.squad_record(q).map(|s| s.units.clone()) else {
            return Err(squad_gone(q));
        };
        let units: Vec<i64> = self
            .ours(units)
            .into_iter()
            .filter(|u| src.contains(u))
            .collect();
        if units.is_empty() {
            return Err(format!("no member of squad {q}"));
        }
        match self.squad_loop(mission) {
            Some(li) => {
                // the members of squad `q` it hands; no task squad begins that would take none
                if self.squad_takeable(&units, Some(q)).is_empty() {
                    return Err(format!(
                        "every unit held by another owner (unit {})",
                        units[0]
                    ));
                }
                let from_mission = self
                    .world
                    .squad_record(q)
                    .map_or(Val::None, |s| s.mission.clone());
                let q2 = self.task_squad_begin(li, None, mission.clone(), Some(q), form, frame)?;
                self.task_squad_take(
                    q2,
                    &units,
                    Some((q, from_mission)),
                    form,
                    prio,
                    "split",
                    frame,
                    rec,
                );
                rec.push(self.task_squad_line("split", q2, form));
            }
            None => {
                // a task squad's members split into a new store squad
                let inst = self.world.tasks.squads[&q].inst;
                self.world.squads.last += 1;
                let q2 = self.world.squads.last;
                for &u in &units {
                    self.task_free(
                        u,
                        inst,
                        &format!("squad_split by {form} into squad {q2}"),
                        frame,
                    );
                }
                self.world.tasks.version += 1;
                let st = &mut self.world.squads;
                for &u in &units {
                    st.of.insert(u, q2);
                }
                st.by_id.insert(
                    q2,
                    Squad {
                        units: units.clone(),
                        mission: mission.clone(),
                        since: now,
                        formed: now,
                        parent: Some(q),
                        merged: Vec::new(),
                        attached: Vec::new(),
                    },
                );
                st.version += 1;
                rec.push(
                    json!({"cmd": "split", "squad": q2, "mission": self.enum_name(mission),
                                "units": units, "form": form}),
                );
            }
        }
        self.task_squad_end_if_empty(q, form, frame, rec);
        Ok(())
    }

    /// `squad_attach`.
    fn squad_cmd_attach(
        &mut self,
        units: &[i64],
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, .. } = by;
        let q = squad;
        if !self.is_task_squad(q) {
            return Err(squad_gone(q));
        }
        for u in self.ours(units) {
            if self.world.tasks.squad_attached_of.get(&u) == Some(&q) {
                continue;
            }
            self.squad_detach_any(u);
            self.world.tasks.squad_attached_of.insert(u, q);
            if let Some(r) = self.world.tasks.squads.get_mut(&q) {
                if let Err(i) = r.attached.binary_search(&u) {
                    r.attached.insert(i, u);
                }
            }
            self.world.tasks.version += 1;
        }
        rec.push(self.task_squad_line("attach", q, form));
        Ok(())
    }

    /// `squad_detach`.
    fn squad_cmd_detach(
        &mut self,
        units: &[i64],
        squad: i64,
        by: SquadBy,
        rec: &mut Vec<Value>,
    ) -> Result<(), String> {
        let SquadBy { form, .. } = by;
        let q = squad;
        if !self.is_task_squad(q) {
            return Err(squad_gone(q));
        }
        for &u in units {
            if self.world.tasks.squad_attached_of.get(&u) == Some(&q) {
                self.squad_detach_any(u);
            }
        }
        rec.push(self.task_squad_line("detach", q, form));
        Ok(())
    }

    /// A squad task, or a squad of the store.
    fn squad_stands(&self, q: i64) -> bool {
        self.is_task_squad(q) || self.world.squads.get(q).is_some()
    }

    /// Those of the units that are ours.
    fn ours(&self, units: &[i64]) -> Vec<i64> {
        units
            .iter()
            .copied()
            .filter(|u| self.world.units.contains_key(u))
            .collect()
    }
}
