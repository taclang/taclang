// SPDX-License-Identifier: MIT OR Apache-2.0
//! The started tasks' store: the task loops (a tactic spawned `for started`, or with `grouped`), their running
//! instances, the last end per key (kept for the whole game), a lender's loans out, a factory's build-`to:` entries and
//! the rest of the state the task steps fill and read (starts, members, policies, the allocation,
//! `together`, build `to:`).
//!
//! A task is an instance of a loop per element; its members are the units whose owner entry is a grant held by
//! the instance (`owners::Owner` with `kind == Kind::Grant` and `holder.inst` the instance). Nothing else
//! stores membership. A task value in the texts is `Ent(TASK, instance id)` (`binding::TASK`).

use std::collections::BTreeMap;

use taclang::compile::{Outcome, Val};

use crate::owners::{Owner, Owners};

/// The tasks' state (in `World`, beside the owner table, so the binding reads it). The task steps (`tasks_alloc.rs`,
/// `tasks_squads.rs`), the runtime and the binding's task reads fill and read it.
#[derive(Debug, Default)]
pub struct Tasks {
    /// The version opted in (`host.tasks = 1`, with the handovers): nothing of this runs without it.
    pub on: bool,
    /// Raised whenever the store changes (starts, ends, members' loans, builds linked): a versioned think
    /// cache re-evaluates what read the tasks (`binding.rs` `cache_versions`).
    pub version: u64,
    /// The task loops by their index in the runtime's loops (the tree's order): started or grouped.
    pub loops: BTreeMap<usize, TaskLoop>,
    /// A task loop's name -> its index (the task reads name a loop: `live(p, K)`).
    pub by_name: BTreeMap<String, usize>,
    /// (`loop`, key) -> instance id, the task loops' running instances.
    pub live: BTreeMap<(usize, Val), u32>,
    /// The running task instances by id.
    pub insts: BTreeMap<u32, TaskInst>,
    /// The last end per (`loop`, key), for the whole game: what `ended_as` and `ended_s` read.
    pub ended: BTreeMap<(usize, Val), Ended>,
    /// Unit -> the task instance it was taken from under that task's `lends` (until it is free, dead, or back
    /// in the lender; a lent unit the borrower lets go stays free, nothing returns).
    pub lent: BTreeMap<i64, u32>,
    /// Factory -> its `to:` orders, first in first out (the arbiter's order).
    pub builds: BTreeMap<i64, Vec<BuildTo>>,
    /// Factory -> the unit it was building at the last state (a build `to:` links when it changes).
    pub seen_building: BTreeMap<i64, i64>,
    /// Unit -> the frame its current dodge began (the `together` wait; the wait is read in frames, as
    /// `host.micro_hold_s` is).
    pub dodge: BTreeMap<i64, i64>,
    /// This think's policy refusals: (form, holder label, why, unit); recorded on the think line.
    pub refused: Vec<(String, String, String, i64)>,
    /// A join's `via` word -> its `enum task_via` value (`joined_VIA`), found by name once at `Runtime::new` (as
    /// `task_member_tag` finds `task_member`); what `task_joined_by` answers.
    pub via_values: BTreeMap<&'static str, Val>,
    /// Unit -> this think's allocation take of it from no task (`free` or `lower`), from the allocation (phase 2a)
    /// until the act phase: what a form of a strictly higher priority than the task's does not see in its owner reads
    /// (`binding::read_claim`), and what its claim takes from the task whatever the task's policy (`claims first`).
    pub fresh: BTreeMap<i64, Fresh>,
    /// The largest member priority (number) among `fresh`: a reader of a smaller number reads another owner table than
    /// the rest (`reader_class`).
    pub fresh_max: u8,
    /// A squad tactic's missions: the mission's enum value -> the tactic's loop. A squad of such a mission is a task
    /// (`squads`), every other squad stays in the squad store.
    pub squad_loops: BTreeMap<Val, usize>,
    /// The squads the squad tactics hold, by squad number (`Squads::last` numbers both places): the task instance and
    /// the squad's own record. Its members are the task's (`members_of`); nothing else stores them.
    pub squads: BTreeMap<i64, TaskSquad>,
    /// Unit -> the task squad it is attached to (counted with it, owned elsewhere).
    pub squad_attached_of: BTreeMap<i64, i64>,
    /// (unit, task loop) -> the second the unit last stopped being a member of an instance of the loop, for the loops a
    /// text reads with `task_left_s` (`TaskLoop::left_read`); a unit no longer ours is dropped at the next think's
    /// start.
    pub left: BTreeMap<(i64, usize), i64>,
    /// The units a micro hold took out of their task that are still ours and in no task since: unit -> (the instance it
    /// left, the second and the frame it left, its metal cost in thousandths). An entry goes when the unit joins a
    /// task, is no longer ours, or its instance ends; its death moves it to the instance's `died_left` (what
    /// `task_lost_left` reads).
    pub hold_left: BTreeMap<i64, HoldLeft>,
    /// Per running instance, the units of `hold_left` that died: the seconds from the leave to the death and the metal
    /// cost in thousandths. Not part of the instance's `lost`; gone with the instance.
    pub died_left: BTreeMap<u32, Vec<(i64, i64)>>,
    /// The instances of a `soft ... until C` tactic whose C held at the last allocation (phase 2a): their members are
    /// held (firm owner entries), not soft.
    pub held: std::collections::BTreeSet<u32>,
    /// The `squads` record lines of soft squad members other owners took (a claim, an allocation, a store squad), until
    /// the next sweep of the task squads writes them (`task_squads_sweep`).
    pub squad_lines: Vec<serde_json::Value>,
}

/// A unit's leave through a micro hold (`Tasks::hold_left`).
#[derive(Debug, Clone, Copy)]
pub struct HoldLeft {
    pub inst: u32,
    pub at: i64,
    pub frame: i64,
    pub cost: i64,
}

/// A squad a squad tactic holds: its task instance (key `Ent(SQUAD, number)`) and what the squad store keeps for a
/// squad besides its units (squads.rs `Squad`): the mission, the second it was set and the second the squad formed, the
/// squad it split from, the squads merged into it, its attached units.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskSquad {
    pub inst: u32,
    pub li: usize,
    pub mission: Val,
    pub since: i64,
    pub formed: i64,
    pub parent: Option<i64>,
    pub merged: Vec<i64>,
    pub attached: Vec<i64>,
}

/// One take of this think's allocation, provisional for the higher priorities: the task, the member's owner priority
/// (the task's), the owner entry before the take (none: the unit was free), and whether the task had a member before
/// the allocation.
#[derive(Debug, Clone)]
pub struct Fresh {
    pub task: u32,
    pub prio: u8,
    pub prev: Option<Owner>,
    pub had: bool,
}

/// One task loop's policy data, copied at `Runtime::new` from its `TreeLoop`: the other task data (`pace`, `leaves`,
/// `together`) stays on the `TreeLoop` and is called per instance. The policy fields are read by the allocation and the
/// holder policies.
#[derive(Debug, Clone)]
pub struct TaskLoop {
    /// Spawned `for started` (its instances begin with `start`); else a grouped loop per element.
    pub started: bool,
    /// Its tactic's `priority` (none: none written; a member's owner priority).
    pub priority: Option<u8>,
    /// Which loops may take a member (loop indices into the runtime's loops).
    pub yields: Yields,
    /// `lends N [share]`: N in thousandths, read once at load, and whether it is a share of the value.
    pub lends: Option<(i64, bool)>,
    /// The rules and goals its `yields to` / `only to` names (form names, no loops).
    pub yield_forms: Vec<String>,
    /// Its tactic is `soft`.
    pub soft: bool,
    /// The loops its `yields ... T(X) ... when C` names with a key: each takes a member only while C holds for the
    /// member and the taker's key (C is the `TreeLoop`'s `yield_when`).
    pub cond_yields: Vec<usize>,
    /// A form reads `task_left_s(U, T)` with this loop as T: its leaves are kept in `Tasks::left`.
    pub left_read: bool,
    /// Its tactic writes `soft ... until C` (the `TreeLoop`'s `soft_until`).
    pub soft_until: bool,
    /// Its `yields never to L, ...`: the loops (indices) and the rules and goals (form names) that never take a member.
    pub never_to: Vec<usize>,
    pub never_forms: Vec<String>,
}

/// A task loop's `yields`, with loop indices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Yields {
    /// No `yields`: the priority rule (and `lends`) decide.
    #[default]
    Default,
    /// `yields never`: no other loop takes a member (the micro layer and `rescues` still do).
    Never,
    /// `yields to L, ...`: these loops take at any priority, the others by the priority rule.
    To(Vec<usize>),
    /// `yields only to L, ...`: only these loops take.
    Only(Vec<usize>),
}

/// One running instance of a task loop.
#[derive(Debug, Clone)]
pub struct TaskInst {
    /// Its loop's index.
    pub li: usize,
    /// Its key (its loop's one parameter).
    pub key: Val,
    /// The second it started.
    pub started: i64,
    /// The largest value (metal, thousandths, as a number value) its finished members had.
    pub peak: i64,
    /// The metal (thousandths) of the members that died while members.
    pub lost: i64,
    /// It held a member since it last raised `emptied` (which resets it).
    pub had_member: bool,
    /// Its members at the last think's end, each with its metal cost in thousandths (a member that died is
    /// gone from the state; its cost for `lost` is read here).
    pub members_last: BTreeMap<i64, i64>,
    /// Members taken in this think (the allocation's `pace`).
    pub new_this_think: i64,
    /// Its `together` gather point this think, with the clause's radius in thousandths of an elmo (none: gathered, or
    /// no `together`); the arbiter's rewrite reads both.
    pub gather: Option<((i64, i64), i64)>,
    /// The second its gathering phase ended (`through`; none: not yet).
    pub through: Option<i64>,
    /// Unit -> (the second it joined, how: `grant`, `claim`, `alloc`, `build` or `handed`), kept by `task_member_line`
    /// with every `join`/`leave` line; a renewal writes neither.
    pub joined: BTreeMap<i64, (i64, &'static str)>,
    /// Unit -> the place of the instance's key at its join (what `joined_at` reads: an enemy key's position in sight,
    /// an own unit key's position, a point key itself; none for a key of no place or an enemy out of sight), kept
    /// beside `joined` by `task_member_line`.
    pub joined_at: BTreeMap<i64, Val>,
}

/// The last end of an instance of a task loop.
#[derive(Debug, Clone)]
pub struct Ended {
    pub outcome: Outcome,
    /// The second it ended.
    pub at: i64,
    /// The second it started.
    pub started: i64,
}

/// One build order given `to:` a task, waiting for its factory's next unit of the type. `li`/`key` are kept on the
/// entry (`loop`/`key` on its `build_to_dropped` line, whose task is gone from the store when the line is written), and
/// `prio` is the ordering candidate's priority (the fallback where the tactic has no `priority`).
#[derive(Debug, Clone)]
pub struct BuildTo {
    /// The unit type index (`World::types`).
    pub ty: usize,
    /// The task instance the unit is built for.
    pub inst: u32,
    /// The task instance's loop index, and its key.
    pub li: usize,
    pub key: Val,
    /// The ordering candidate's priority.
    pub prio: u8,
}

/// The outcome of an instance's end as `ended_as` reads it, from `end_inst`'s outcome word: `end` and `left the set` ->
/// done, `abort` -> failed (with `frees`: freed), `timeout` -> timeout, `parent ended` -> parent.
pub fn outcome_of(kind: &str, frees: bool) -> Outcome {
    match kind {
        "abort" if frees => Outcome::Freed,
        "abort" => Outcome::Failed,
        "timeout" => Outcome::Timeout,
        "parent ended" => Outcome::Parent,
        _ => Outcome::Done,
    }
}

/// An outcome's word on the `end` handoff line (`ended`).
pub fn outcome_word(o: Outcome) -> &'static str {
    match o {
        Outcome::Done => "done",
        Outcome::Failed => "failed",
        Outcome::Freed => "freed",
        Outcome::Timeout => "timeout",
        Outcome::Parent => "parent",
    }
}

impl Tasks {
    /// This think's allocation take of `u` that a reader of priority `reader` does not see: one for a task of a
    /// strictly lower priority (a larger number). `None`: none, or no reader (outside the decide's forms).
    pub fn unseen(&self, u: i64, reader: Option<u8>) -> Option<&Fresh> {
        let r = reader?;
        self.fresh.get(&u).filter(|f| f.prio > r)
    }

    /// The think cache's class of a reader: 0 where it sees every take of this think's allocation (no reader, no take,
    /// or none of a lower priority than its own), else its priority plus 1, so a value that read the owner table is
    /// never served across readers that see two tables.
    pub fn reader_class(&self, reader: Option<u8>) -> u64 {
        match reader {
            Some(r) if !self.fresh.is_empty() && self.fresh_max > r => u64::from(r) + 1,
            _ => 0,
        }
    }

    /// A new running instance `id` of the task loop `li` keyed `key`, started at `now`: in `live` and `insts` (a
    /// started loop's by `start`, a grouped loop's when its set spawns it).
    pub fn begin(&mut self, id: u32, li: usize, key: Val, now: i64) {
        self.live.insert((li, key.clone()), id);
        self.insts.insert(
            id,
            TaskInst {
                li,
                key,
                started: now,
                peak: 0,
                lost: 0,
                had_member: false,
                members_last: BTreeMap::new(),
                new_this_think: 0,
                gather: None,
                through: None,
                joined: BTreeMap::new(),
                joined_at: BTreeMap::new(),
            },
        );
        self.version += 1;
    }

    /// The instance `id` ended at `now` with `outcome`: out of `live` and `insts`, its outcome kept as its (loop,
    /// key)'s last end for the whole game. `None`: no task instance of that id.
    pub fn finish(&mut self, id: u32, outcome: Outcome, now: i64) -> Option<TaskInst> {
        // a squad tactic's instance ends: its squad ends with it (its attached units too)
        if let Some(q) = self.squad_of_inst(id) {
            if let Some(s) = self.squads.remove(&q) {
                for u in &s.attached {
                    self.squad_attached_of.remove(u);
                }
            }
        }
        let ji = self.insts.remove(&id)?;
        // what left it through a micro hold is counted for it no more
        self.hold_left.retain(|_, h| h.inst != id);
        self.died_left.remove(&id);
        // a `restart`'s new instance of the key is live already
        let k = (ji.li, ji.key.clone());
        if self.live.get(&k) == Some(&id) {
            self.live.remove(&k);
        }
        self.ended.insert(
            (ji.li, ji.key.clone()),
            Ended {
                outcome,
                at: now,
                started: ji.started,
            },
        );
        self.version += 1;
        Some(ji)
    }

    /// The task squad whose instance is `id`, if any.
    pub fn squad_of_inst(&self, id: u32) -> Option<i64> {
        let ji = self.insts.get(&id)?;
        match &ji.key {
            Val::Ent(k, q) if *k == crate::binding::SQUAD => {
                self.squads.get(q).filter(|s| s.inst == id).map(|_| *q)
            }
            _ => None,
        }
    }

    /// The task squad the unit is a member of: its owner entry is a grant held by a squad tactic's instance.
    pub fn squad_of_member(&self, owners: &Owners, u: i64) -> Option<i64> {
        if self.squads.is_empty() {
            return None;
        }
        let o = owners.of.get(&u)?;
        if o.kind != crate::owners::Kind::Grant {
            return None;
        }
        self.squad_of_inst(o.holder.as_ref()?.inst?)
    }

    /// A task squad as the squad store's record (its units the task's members, ascending), for the squad reads.
    pub fn squad_view(&self, owners: &Owners, q: i64) -> Option<crate::squads::Squad> {
        let s = self.squads.get(&q)?;
        Some(crate::squads::Squad {
            units: self.members_of(owners, s.inst),
            mission: s.mission.clone(),
            since: s.since,
            formed: s.formed,
            parent: s.parent,
            merged: s.merged.clone(),
            attached: s.attached.clone(),
        })
    }

    /// The members of the task instance `id`: the units whose owner entry is a grant held by it (ascending;
    /// a member the world no longer holds is the caller's to leave out). An instance the store does not
    /// know (a grouped loop's, before the store registers it) matches by the holder's instance alone.
    pub fn members_of(&self, owners: &Owners, id: u32) -> Vec<i64> {
        owners
            .of
            .iter()
            .filter(|(_, o)| {
                o.kind == crate::owners::Kind::Grant
                    && o.holder.as_ref().is_some_and(|h| {
                        h.inst == Some(id) && self.insts.get(&id).is_none_or(|ji| ji.li == h.li)
                    })
            })
            .map(|(u, _)| *u)
            .collect()
    }
}
