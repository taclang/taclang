// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tasks' steps of a full think, a child module of runtime.rs (`impl Runtime`): the pre-steps (the members that
//! died, that a micro hold took, that the owner table gave back), phase 2a (after the due phase, before the orient:
//! `leaves when`, `soft ... until`, `emptied`, the allocation of the tactics' `wants`, `together`), and the think end's
//! bookkeeping (the members, their cost, a task's peak value). Nothing here runs with `host.tasks` 0: the store has no
//! task loop and no instance, and the callers skip every step then.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{json, Value};
use taclang::compile::{Fault, Func, GoalInst, Host, Val, MILLI, UNTIL_COUNT};

use super::explain::{probed_call, probed_loop, Part};
use super::{fault_text, show, Cand, Runtime};
use crate::binding::{self, ENEMY, OWN};
use crate::owners::{Claimant, Holder, HolderPolicy, Kind, Owner, Policy, Rel};

/// The `wants` of the tactic `name` in the second program (`--explain`).
fn probed_wants<'p>(
    p: &'p taclang::Program,
    name: &str,
) -> Result<&'p taclang::compile::Goal, Fault> {
    p.task_wants.get(name).ok_or(Fault {
        line: 0,
        msg: format!("no wants of {name}"),
    })
}

/// Picks one of a `together`'s expressions.
type TogetherPick = fn(&taclang::tree::Together) -> Option<&Arc<Func>>;

/// A task the allocation serves this think: its goal instance, its standing (score, and the margin and inertia when it
/// has members), its members, its `pick`, `max` and `pace`, and its place (the first value of its instance with one).
pub(super) struct Want {
    id: u32,
    li: usize,
    key: Val,
    inst: GoalInst,
    stand: i64,
    members: Vec<i64>,
    pick: Option<i64>,
    max: Option<usize>,
    pace: Option<usize>,
    place: Option<(i64, i64)>,
    /// Its tactic is `soft`: it takes free units in no squad only and holds them softly.
    soft: bool,
    /// Its tactic's `takes free`: no lower priority's unit.
    takes_free: bool,
    /// Its tactic's `trims`.
    trims: bool,
}

/// One task's classes and `give by` keys by finished unit (`Runtime::give_keys`), read before any loan of the phase:
/// each unit's class for the task, and for a unit of a class that fits a part of its wants, the key (none: its `if`
/// fails) or the fault its choice meets at the unit.
#[derive(Default)]
pub(super) struct GiveKeys {
    class: BTreeMap<i64, Option<(&'static str, Option<u32>)>>,
    keys: BTreeMap<i64, Result<Option<i64>, Fault>>,
}

/// One candidate's policy decisions in the arbiter: the units its claims take under a policy (unit, the task it leaves,
/// the case: `rescues`, `yields to`, `lends`), and the units a policy refused it (unit, the holder's label, why). Empty
/// with the switch off.
#[derive(Default)]
pub(super) struct PolicyOut {
    pub takes: Vec<(i64, u32, &'static str)>,
    pub refused: Vec<(i64, String, String)>,
}

impl Runtime {
    /// Is the loop `li` rescuing: it, or an ancestor in the loop tree, has `rescues`?
    pub(super) fn rescuing(&self, li: usize) -> bool {
        let Some(tree) = self.program.tree.as_ref() else {
            return false;
        };
        self.chain(li)
            .into_iter()
            .any(|j| tree.loops.get(j).is_some_and(|t| t.rescues))
    }

    /// The loop the owner reads of the candidate's claims and orders are made for (`ViewAs`): its own where some task's
    /// `soft except` names a loop, else none.
    pub(super) fn view_li(&self, c: &Cand) -> Option<usize> {
        if self.world.owners.soft_except.is_empty() {
            return None;
        }
        self.loop_index(&c.looped)
    }

    /// Is the candidate's form rescuing: its loop or an ancestor has `rescues` (always false with `host.tasks` 0, as
    /// every task policy)?
    pub(super) fn cand_rescuing(&self, c: &Cand) -> bool {
        self.world.tasks.on && self.loop_index(&c.looped).is_some_and(|l| self.rescuing(l))
    }

    /// Why a claim or an order of the candidate `c` on `u` is refused by a rescue: the unit's live entry is a rescuing
    /// form's claim (`Owner::rescue`) and `c` is neither rescuing (`rescuing`) nor of the micro layer. The refusal is
    /// noted in `pol` (the think line's `refused_by_policy`). `None`: no rescue holds the unit, or `c` passes it
    /// (between rescues the priority rule decides).
    pub(super) fn rescue_refuses(
        &self,
        c: &Cand,
        u: i64,
        now: i64,
        rescuing: bool,
        pol: &mut PolicyOut,
    ) -> Option<String> {
        if rescuing || c.micro || !self.world.tasks.on {
            return None;
        }
        let o = self
            .world
            .owners
            .claim_of(u, now, self.thinks)
            .filter(|o| o.rescue)?;
        let why = format!("unit {u} rescued by {}", o.form);
        let label = o
            .holder
            .as_ref()
            .map_or_else(|| o.form.clone(), |h| h.label.clone());
        // (one entry per candidate and unit: its claim and its order on the unit are one refusal)
        if !pol.refused.iter().any(|r| r.0 == u && r.2 == why) {
            pol.refused.push((u, label, why.clone()));
        }
        Some(why)
    }

    /// The place of a task's key, as `joined_at` keeps it at a join: an enemy's position while in sight (none out of
    /// sight), an own unit's position, a point itself; none for any other key.
    pub(super) fn key_place(&self, key: &Val) -> Val {
        let w = &self.world;
        match key {
            Val::Ent(k, _) if *k == binding::POINT => key.clone(),
            Val::Ent(k, id) if *k == ENEMY => w
                .enemies
                .get(id)
                .filter(|m| m.seen == w.now)
                .map_or(Val::None, |m| binding::point((m.x, m.z))),
            Val::Ent(k, id) if *k == OWN => w
                .units
                .get(id)
                .map_or(Val::None, |m| binding::point((m.x, m.z))),
            _ => Val::None,
        }
    }

    /// The policy of the task that holds `u` on a claim (`order` false) or an order (`order` true) of the candidate
    /// `c`: `None` where no task holds it (the usual rule decides; always with the switch off); else the task and
    /// `Owners::policy`'s answer. A refusal is noted in `pol` (for the think's `refused_by_policy`). The loans out
    /// count the task's `Tasks::lent` and this candidate's loans before.
    pub(super) fn task_policy(
        &self,
        c: &Cand,
        u: i64,
        now: i64,
        rel: &dyn Fn(&Holder) -> Rel,
        order: bool,
        pol: &mut PolicyOut,
    ) -> Option<(u32, Policy)> {
        if !self.world.tasks.on {
            return None;
        }
        let o = self.world.owners.claim_of(u, now, self.thinks)?;
        let j = self.task_of_owner(o)?;
        // this think's allocation took the unit from no task for `j`: a claim or an order of a strictly higher priority
        // than the task's (not the task's own) takes it as if the take were not made, whatever the task's policy (it
        // protects members, not this think's takes)
        if self
            .world
            .tasks
            .fresh
            .get(&u)
            .is_some_and(|f| f.task == j && c.priority < f.prio)
            && o.holder.as_ref().is_some_and(|h| rel(h) != Rel::Same)
        {
            return Some((j, Policy::Take("claims first")));
        }
        let extra: Vec<i64> = pol
            .takes
            .iter()
            .filter(|t| t.1 == j && t.2 == "lends")
            .map(|t| t.0)
            .collect();
        let li = self.loop_index(&c.looped);
        let mut hp = self.task_holder_policy(j, &extra, u)?;
        // a conditional yield to the claimant's loop, read with its instance's key
        hp.denied = {
            let ctx = self.ctx();
            self.yield_denied(j, u, li, c.ikey.as_ref(), &ctx)
        };
        let cl = Claimant {
            form: &c.form,
            li,
            micro: c.micro,
            rescuing: li.is_some_and(|l| self.rescuing(l)),
        };
        let p = self
            .world
            .owners
            .policy(u, cl, c.priority, now, self.thinks, rel, Some(hp), order);
        if let Policy::Refuse(w) = &p {
            let label = o
                .holder
                .as_ref()
                .map_or_else(String::new, |h| h.label.clone());
            pol.refused.push((u, label, w.clone()));
        }
        Some((j, p))
    }

    /// The policy of the task `j` as the holder of the unit `u`: its `yields` and `lends`, its loans out (those in
    /// `Tasks::lent` and `extra`, the loans of this arbiter candidate or this allocation not yet stored) and its value
    /// (its finished members' cost).
    fn task_holder_policy(&self, j: u32, extra: &[i64], u: i64) -> Option<HolderPolicy<'_>> {
        let ji = self.world.tasks.insts.get(&j)?;
        let jl = self.world.tasks.loops.get(&ji.li)?;
        let lent: Vec<i64> = self
            .world
            .tasks
            .lent
            .iter()
            .filter(|(_, l)| **l == j)
            .map(|(x, _)| *x)
            .chain(extra.iter().copied())
            .collect();
        let value: i64 = self
            .world
            .tasks
            .members_of(&self.world.owners, j)
            .into_iter()
            .filter(|m| self.world.units.get(m).is_some_and(|x| x.done))
            .map(|m| self.unit_metal(m))
            .sum();
        Some(HolderPolicy {
            yields: &jl.yields,
            forms: &jl.yield_forms,
            lends: jl.lends,
            lent_n: lent.len() as i64,
            lent_cost: lent.iter().map(|&x| self.unit_metal(x)).sum(),
            value,
            unit_cost: self.unit_metal(u),
            denied: None,
            never: &jl.never_to,
            never_forms: &jl.never_forms,
        })
    }

    /// The holder task `j`'s `yields ... T(X) ... when C` on its member `u` for a claimant of the loop `cli` whose
    /// instance's key is `ckey`: `Some(cli)` where `cli` is a loop the clause names with a key and C (read in the
    /// holder's frame with its key, `U` = u and X = the claimant's key; none where the claimant has no key) does not
    /// hold, or faults (a fault takes nothing); `None` otherwise (the clause does not name the loop, or C holds).
    pub(super) fn yield_denied(
        &self,
        j: u32,
        u: i64,
        cli: Option<usize>,
        ckey: Option<&Val>,
        h: &dyn Host,
    ) -> Option<usize> {
        let cli = cli?;
        let ji = self.world.tasks.insts.get(&j)?;
        let jl = self.world.tasks.loops.get(&ji.li)?;
        if !jl.cond_yields.contains(&cli) {
            return None;
        }
        let tree = self.program.tree.as_ref()?;
        // the `when` that governs the claimant's loop
        let cname = &tree.loops.get(cli)?.name;
        let cond = tree
            .loops
            .get(ji.li)
            .and_then(|t| t.yield_when.as_ref())
            .and_then(|w| w.of(cname))?;
        let args = [
            ji.key.clone(),
            Val::Ent(OWN, u),
            ckey.cloned().unwrap_or(Val::None),
        ];
        // C reads the table as every form does, not as the claimant's loop
        let _view = crate::owners::ViewAs::new(None);
        let holds = binding::eval_at((ji.li, Some(j)), || cond.cond.call(h, &args));
        (!matches!(holds, Ok(Val::Bool(true)))).then_some(cli)
    }

    /// The think line's `refused_by_policy` from the think's policy refusals (`Tasks::refused`): one entry per form and
    /// holder, its first reason (without the unit), how many, and at most 8 units.
    pub(super) fn refused_by_policy(&mut self) -> Vec<Value> {
        let all = std::mem::take(&mut self.world.tasks.refused);
        let mut out: Vec<Value> = Vec::new();
        let mut at: std::collections::BTreeMap<(String, String), usize> = Default::default();
        for (form, holder, why, u) in all {
            let why = why
                .strip_prefix(&format!("unit {u} "))
                .map_or(why.clone(), str::to_string);
            let k = (form.clone(), holder.clone());
            match at.get(&k) {
                Some(&i) => {
                    let e = &mut out[i];
                    e["n"] = json!(e["n"].as_u64().unwrap_or(0) + 1);
                    if let Some(us) = e["units"].as_array_mut() {
                        if us.len() < 8 {
                            us.push(json!(u));
                        }
                    }
                }
                None => {
                    at.insert(k, out.len());
                    out.push(
                        json!({"form": form, "holder": holder, "why": why, "n": 1, "units": [u]}),
                    );
                }
            }
        }
        out
    }
    /// The task instance an owner entry makes its unit a member of: a grant (`Kind::Grant`) held by a running task
    /// instance. `None`: the unit is no task's member.
    pub(super) fn task_of_owner(&self, o: &Owner) -> Option<u32> {
        if o.kind != Kind::Grant {
            return None;
        }
        let id = o.holder.as_ref()?.inst?;
        self.world.tasks.insts.contains_key(&id).then_some(id)
    }

    /// The owner priority of a member of a task of loop `li`: its tactic's `priority`, else `dflt` (the claim's or the
    /// grant's). A loop that is no task: `dflt`.
    pub(super) fn task_prio(&self, li: usize, dflt: u8) -> u8 {
        self.world
            .tasks
            .loops
            .get(&li)
            .and_then(|j| j.priority)
            .unwrap_or(dflt)
    }

    /// The tag of a member whose claim named none: `task_member` (tasks.tacl's `enum task_tag`).
    pub(super) fn task_member_tag(&self) -> Result<Val, String> {
        self.program
            .enum_code("task_member")
            .map(|i| Val::Ent(taclang::compile::ENUM_KIND, i))
            .ok_or_else(|| {
                "a claim without a tag (as:) in a task needs tasks.tacl's task_member".to_string()
            })
    }

    /// The tag a task loop's new members get: its tactic's `wants ... as: TAG` (an enum value the checker found in the
    /// binding), else `task_member` (`default`, from `task_member_tag`).
    pub(super) fn task_tag_of(&self, li: usize, default: &Val) -> (Val, String) {
        let named = self
            .program
            .tree
            .as_ref()
            .and_then(|t| t.loops.get(li))
            .and_then(|t| t.member_tag.clone());
        if let Some(name) = named {
            if let Some(i) = self.program.enum_code(&name) {
                return (Val::Ent(taclang::compile::ENUM_KIND, i), name);
            }
        }
        (default.clone(), "task_member".into())
    }

    /// A unit's metal cost in thousandths (0: no unit of ours by that id).
    pub(super) fn unit_metal(&self, u: i64) -> i64 {
        self.world.units.get(&u).map_or(0, |x| {
            (self.world.types[x.ty].def.metal * MILLI as f64).round() as i64
        })
    }

    /// A `join` or `leave` handoff line of the unit `u` and the task `id` (its loop and key from the store). The same
    /// place keeps the task's `joined` entry (`task_joined_s`/`task_joined_by`): on a `join` the unit's second and
    /// `via`, on a `leave` the entry goes; a renewal writes no line and changes neither. One function writes the line
    /// and the entry, so they cannot drift.
    pub(super) fn task_member_line(
        &mut self,
        kind: &str,
        u: i64,
        id: u32,
        field: (&str, &str),
        frame: i64,
    ) {
        self.task_member_line_with(kind, u, id, &[field], frame);
    }

    /// `task_member_line` with more fields than one: the first is the line's `via` or `why` (as there), the others are
    /// written as they are (a re-tag's `retag`).
    pub(super) fn task_member_line_with(
        &mut self,
        kind: &str,
        u: i64,
        id: u32,
        fields: &[(&str, &str)],
        frame: i64,
    ) {
        let Some(&field) = fields.first() else {
            return;
        };
        let (name, key, li, place) = {
            let Some(ji) = self.world.tasks.insts.get(&id) else {
                return;
            };
            // the key's place at the join
            let place = if kind == "join" {
                self.key_place(&ji.key)
            } else {
                Val::None
            };
            (self.loops[ji.li].name.clone(), show(&ji.key), ji.li, place)
        };
        let now = self.world.now;
        if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
            match kind {
                "join" => {
                    let via = match field.1 {
                        "grant" => "grant",
                        "claim" => "claim",
                        "alloc" => "alloc",
                        "build" => "build",
                        "handed" => "handed",
                        _ => "",
                    };
                    if !via.is_empty() {
                        ji.joined.insert(u, (now, via));
                    }
                    ji.joined_at.insert(u, place);
                    // in a task again: its death would be that task's loss, not the one it left
                    self.world.tasks.hold_left.remove(&u);
                }
                "leave" => {
                    ji.joined.remove(&u);
                    ji.joined_at.remove(&u);
                }
                _ => {}
            }
        }
        // a leave of a loop a text reads with `task_left_s`: its second, per unit and loop
        let tasks = &mut self.world.tasks;
        if kind == "leave" && tasks.loops.get(&li).is_some_and(|l| l.left_read) {
            tasks.left.insert((u, li), now);
            tasks.version += 1;
        }
        let mut v = json!({"unit": u, "loop": name, "key": key, "id": id});
        for (k, x) in fields {
            v[*k] = json!(x);
        }
        self.insts.line(frame, now, kind, v);
    }

    /// A member leaves its task without another owner: its owner entry is removed, with a handover line (the task's
    /// claim -> free, `why`) and the task's `leave` line (`why`). The unit is free.
    pub(super) fn task_free(&mut self, u: i64, id: u32, why: &str, frame: i64) {
        let now = self.world.now;
        self.world.owners.take_off(frame, now, u, why);
        self.task_member_line("leave", u, id, ("why", why), frame);
    }

    /// A claim of a higher priority took `u`, which this think's allocation had taken for the task `j` (`taken by FORM
    /// (claims first)`): the take is undone, and a task that had no member before the allocation and has none now never
    /// had one (no `emptied` at its next phase 2a).
    pub(super) fn task_fresh_taken(&mut self, u: i64, j: u32) {
        let Some(f) = self.world.tasks.fresh.remove(&u) else {
            return;
        };
        if f.had
            || !self
                .world
                .tasks
                .members_of(&self.world.owners, j)
                .is_empty()
        {
            return;
        }
        if let Some(ji) = self.world.tasks.insts.get_mut(&j) {
            ji.had_member = false;
        }
    }

    /// The hand at a task's end: called by `end_inst` before the instance leaves `insts` and before
    /// `Owners::end_holder`, for any end. When the task's tactic has `hands to T(K) [on W, ...]` and the end's outcome
    /// (`tasks::outcome_of`) is one of the W, K is evaluated with the ending instance's key in its own frame, and each
    /// member (ascending) that is no loan taken from another task (`Tasks::lent`) becomes a member of T's running
    /// instance with key K: its owner entry is replaced by a grant held by the target (tag `task_member`, form `T
    /// (handed)`, T's priority; `granted_by` `handed`), with a `handover` line `handed by FROM`, the giver's `leave`
    /// `handed to TO` and the target's `join` `via: "handed"`, in that order. No running T(K), K naming the ending
    /// instance, or K faulting (a think fault): nothing is handed, `end_holder` frees every member. Returns the `end`
    /// line's `handed` (`{to, id, units}`, or `{to, fault}`); `None` (no field): no `hands`, or an outcome it does not
    /// name. The receiver's `wants`, `max`, `pace` and policy do not bound a hand.
    pub(super) fn task_hand(
        &mut self,
        id: u32,
        outcome: taclang::compile::Outcome,
        frame: i64,
    ) -> Option<Value> {
        let (li, key) = {
            let ji = self.world.tasks.insts.get(&id)?;
            (ji.li, ji.key.clone())
        };
        let tree = self.program.tree.clone()?;
        let hands = tree.loops.get(li)?.hands.as_ref()?;
        if !hands
            .on
            .iter()
            .any(|w| w == crate::tasks::outcome_word(outcome))
        {
            return None;
        }
        let k = binding::eval_at((li, Some(id)), || {
            hands.key.call(&self.ctx(), std::slice::from_ref(&key))
        });
        let k = match k {
            Ok(k) => k,
            Err(f) => {
                self.faults += 1;
                return Some(json!({"to": hands.to, "fault": fault_text(&f)}));
            }
        };
        let to_label = crate::insts::label(&hands.to, &k);
        let target = self
            .world
            .tasks
            .by_name
            .get(&hands.to)
            .and_then(|tli| self.world.tasks.live.get(&(*tli, k.clone())))
            .copied()
            .filter(|&t| t != id);
        let (Some(tid), Ok(tag)) = (target, self.task_member_tag()) else {
            return Some(json!({"to": to_label, "id": null, "units": []}));
        };
        if self.holder_of(tid).is_none() {
            return Some(json!({"to": to_label, "id": null, "units": []}));
        }
        let handed = self.task_hand_to(id, tid, tag, &to_label, frame);
        Some(json!({"to": to_label, "id": tid, "units": handed}))
    }

    /// The hand itself: each member of the task `id` that is no loan taken from another task becomes a member of the
    /// running task `tid` (see `task_hand`); a soft member stays soft (into a squad tactic: as soft as the tactic).
    /// Returns the units handed, ascending.
    pub(super) fn task_hand_to(
        &mut self,
        id: u32,
        tid: u32,
        tag: Val,
        to_label: &str,
        frame: i64,
    ) -> Vec<i64> {
        let Some((li, key)) = self
            .world
            .tasks
            .insts
            .get(&id)
            .map(|ji| (ji.li, ji.key.clone()))
        else {
            return Vec::new();
        };
        let Some(holder) = self.holder_of(tid) else {
            return Vec::new();
        };
        let tli = holder.li;
        // the receiver's `as:` tag, else `task_member`
        let (tag, tag_name) = self.task_tag_of(tli, &tag);
        let from_label = crate::insts::label(&self.loops[li].name, &key);
        let form = format!("{} (handed)", self.loops[tli].name);
        let now = self.world.now;
        let members: Vec<i64> = self
            .world
            .tasks
            .members_of(&self.world.owners, id)
            .into_iter()
            .filter(|u| {
                // a loan taken from another task is freed at its borrower's end, never handed
                !self.world.tasks.lent.get(u).is_some_and(|&l| l != id)
            })
            .collect();
        let mut handed: Vec<i64> = Vec::new();
        for u in members {
            let Some(old) = self.world.owners.of.remove(&u) else {
                continue;
            };
            let owner = Owner {
                // a soft member stays soft in its new task; a squad tactic's members are as soft as it is (a promotion
                // into a firm one makes them firm)
                soft: if self.world.tasks.squad_loops.values().any(|&l| l == tli) {
                    self.squad_tactic_soft(tli)
                } else if self
                    .world
                    .tasks
                    .loops
                    .get(&tli)
                    .is_some_and(|l| l.soft_until)
                {
                    // as the receiving task holds its members (its next phase 2a reads C)
                    !self.world.tasks.held.contains(&tid)
                } else {
                    old.soft
                },
                ..Owner::granted(
                    tag.clone(),
                    tag_name.clone(),
                    form.clone(),
                    self.task_prio(tli, old.priority),
                    holder.clone(),
                    "handed",
                    now,
                    self.thinks,
                )
            };
            let why = format!("handed by {from_label}");
            self.world
                .owners
                .put(frame, now, u, owner, Some(&old), &why);
            // a hand between two instances of one tactic (a restart, a merge of its squads) never stops the unit being
            // a member of one: its last leave time stays
            let left_before = self.world.tasks.left.get(&(u, li)).copied();
            self.task_member_line(
                "leave",
                u,
                id,
                ("why", &format!("handed to {to_label}")),
                frame,
            );
            if tli == li {
                match left_before {
                    Some(at) => self.world.tasks.left.insert((u, li), at),
                    None => self.world.tasks.left.remove(&(u, li)),
                };
            }
            self.task_member_line("join", u, tid, ("via", "handed"), frame);
            if let Some(tj) = self.world.tasks.insts.get_mut(&tid) {
                tj.had_member = true;
            }
            self.world.tasks.version += 1;
            handed.push(u);
        }
        handed
    }

    /// A member dodges while `Runtime::micro_hold` holds it or its last `micro_step` is within `host.micro_hold_s`.
    fn task_dodging(&self, u: i64, frame: i64) -> bool {
        self.micro_hold.get(&u).is_some_and(|h| h.until > frame)
            || self
                .last_micro
                .get(&(u, "micro_step"))
                .is_some_and(|(_, at)| *at <= frame && frame - *at < self.hold_frames)
    }

    /// After the owner table's pre steps: a member that died (its owner entry removed by `Owners::expire`, `dead`)
    /// leaves `died`, its cost adds to the task's `lost`, and `member_lost(U)` goes to the task's own events (its
    /// assess this think reads it); a member a micro
    /// hold holds (`World::micro_holds`) leaves `micro hold CAUSE`, its owner entry removed: it is free when the hold
    /// ends.
    pub(super) fn tasks_pre(&mut self, dead: Vec<(i64, Owner)>, frame: i64) {
        // the leave times of units no longer ours are dropped (a dead member's leave below writes its own, dropped at
        // the next think's start)
        if !self.world.tasks.left.is_empty() {
            let units = &self.world.units;
            self.world
                .tasks
                .left
                .retain(|(u, _), _| units.contains_key(u));
        }
        // a loan ends when the unit is free, dead, or back in its lender (or the lender ended): nothing returns
        let ended: Vec<i64> = self
            .world
            .tasks
            .lent
            .iter()
            .filter(|(u, l)| {
                !self.world.units.contains_key(u)
                    || !self.world.tasks.insts.contains_key(l)
                    || self
                        .world
                        .owners
                        .of
                        .get(u)
                        .is_none_or(|o| self.task_of_owner(o) == Some(**l))
            })
            .map(|(u, _)| *u)
            .collect();
        if !ended.is_empty() {
            for u in ended {
                self.world.tasks.lent.remove(&u);
            }
            self.world.tasks.version += 1;
        }
        // the dodges: a member that dodges keeps the frame its current dodge began in `Tasks::dodge`; a member that
        // stopped dodging (or is no member any more) loses the entry
        {
            let ids: Vec<u32> = self.world.tasks.insts.keys().copied().collect();
            let mut members: BTreeSet<i64> = BTreeSet::new();
            for id in ids {
                members.extend(self.world.tasks.members_of(&self.world.owners, id));
            }
            let mut changed = false;
            for &u in &members {
                if self.task_dodging(u, frame) {
                    if !self.world.tasks.dodge.contains_key(&u) {
                        self.world.tasks.dodge.insert(u, frame);
                        changed = true;
                    }
                } else if self.world.tasks.dodge.remove(&u).is_some() {
                    changed = true;
                }
            }
            let before = self.world.tasks.dodge.len();
            self.world.tasks.dodge.retain(|u, _| members.contains(u));
            if changed || self.world.tasks.dodge.len() != before {
                self.world.tasks.version += 1;
            }
        }
        for (u, o) in dead {
            let Some(id) = self.task_of_owner(&o) else {
                continue;
            };
            // the cost the think end noted (the unit is gone from the state), else its loss's
            let cost = self
                .world
                .tasks
                .insts
                .get(&id)
                .and_then(|ji| ji.members_last.get(&u).copied())
                .or_else(|| {
                    self.world
                        .losses
                        .iter()
                        .rev()
                        .find(|l| l.3 == u)
                        .map(|l| (l.2 * MILLI as f64).round() as i64)
                })
                .unwrap_or(0);
            if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                ji.lost += cost;
                ji.members_last.remove(&u);
            }
            self.world.tasks.version += 1;
            if let Some(x) = self.insts.by_id.get_mut(&id) {
                x.events.push(("member_lost".into(), u as u32));
            }
            self.task_member_line("leave", u, id, ("why", "died"), frame);
        }
        // the units a micro hold took out of a task: one destroyed since it left counts for that instance
        // (`died_left`); one that is no longer ours otherwise (given away) is forgotten
        let gone: Vec<(i64, bool)> = self
            .world
            .tasks
            .hold_left
            .iter()
            .filter_map(|(&u, h)| {
                let died = self.world.losses.iter().any(|l| l.3 == u && l.0 >= h.frame);
                (died || !self.world.units.contains_key(&u)).then_some((u, died))
            })
            .collect();
        for (u, died) in gone {
            let Some(h) = self.world.tasks.hold_left.remove(&u) else {
                continue;
            };
            if died {
                let after = (self.world.now - h.at).max(0);
                self.world
                    .tasks
                    .died_left
                    .entry(h.inst)
                    .or_default()
                    .push((after, h.cost));
                self.world.tasks.version += 1;
            }
        }
        let held: Vec<(i64, u32, String)> = self
            .world
            .owners
            .of
            .iter()
            .filter_map(|(u, o)| {
                let id = self.task_of_owner(o)?;
                let h = self.world.micro_holds.get(u)?;
                Some((*u, id, h.cause.clone()))
            })
            .collect();
        for (u, id, cause) in held {
            // noted for `task_lost_left`, before the unit is free
            let left = crate::tasks::HoldLeft {
                inst: id,
                at: self.world.now,
                frame,
                cost: self.unit_metal(u),
            };
            self.task_free(u, id, &format!("micro hold {cause}"), frame);
            self.world.tasks.hold_left.insert(u, left);
            self.world.tasks.version += 1;
        }
        // a soft member a squad took (squads read it as free): it leaves its task
        let squadded: Vec<(i64, u32, i64)> = self
            .world
            .owners
            .of
            .iter()
            .filter(|(_, o)| o.soft)
            .filter_map(|(u, o)| {
                let id = self.task_of_owner(o)?;
                let q = self.world.squads.of_unit(*u)?;
                Some((*u, id, q))
            })
            .collect();
        for (u, id, q) in squadded {
            let why = format!("taken by squad {q} (soft)");
            self.task_free(u, id, &why, frame);
            // a soft squad's member leaves the squad too
            self.task_squad_soft_taken(u, id, &why);
            self.world.tasks.version += 1;
        }
        // the builds `to:`: link a factory's new unit to its task, drop the entries whose task ended, whose factory is
        // lost, or left the queue unbuilt
        self.tasks_builds(frame);
    }

    /// Each factory with waiting `to:` entries, from this state: an entry whose task ended is dropped (`its task
    /// ended`); when the factory's `building` names a unit `X` it was not building at the last state and `X` is of an
    /// entry's type, the first such entry links `X` to its task (an owner grant held by the task, `born_to` and `join
    /// via: "build"`); an entry the factory, with nothing pending, neither builds nor queues any more is dropped (`left
    /// the queue unbuilt`); a factory no longer ours drops all its entries (`factory lost`). `Tasks::seen_building`
    /// keeps the factory's building unit from the last state, so a unit already building when an entry arrived is not
    /// linked to it.
    pub(super) fn tasks_builds(&mut self, frame: i64) {
        if self.world.tasks.builds.is_empty() {
            return;
        }
        let factories: Vec<i64> = self.world.tasks.builds.keys().copied().collect();
        for f in factories {
            let Some(mut entries) = self.world.tasks.builds.remove(&f) else {
                continue;
            };
            let Some(fu) = self.world.units.get(&f).cloned() else {
                for e in &entries {
                    self.build_drop_line(f, e, "factory lost", frame);
                }
                self.world.tasks.seen_building.remove(&f);
                self.world.tasks.version += 1;
                continue;
            };
            let mut kept: Vec<crate::tasks::BuildTo> = Vec::new();
            for e in entries.drain(..) {
                if self.world.tasks.insts.contains_key(&e.inst) {
                    kept.push(e);
                } else {
                    self.build_drop_line(f, &e, "its task ended", frame);
                    self.world.tasks.version += 1;
                }
            }
            entries = kept;
            let building = fu.building;
            let seen = self
                .world
                .tasks
                .seen_building
                .get(&f)
                .copied()
                .unwrap_or(-1);
            // the link: the first entry of the type of the unit the factory newly builds
            if building >= 0 && building != seen {
                let bty = self.world.units.get(&building).map(|x| x.ty);
                if let Some(pos) = bty.and_then(|t| entries.iter().position(|e| e.ty == t)) {
                    let e = entries.remove(pos);
                    self.task_born(f, building, &e, frame);
                }
            }
            // left the queue unbuilt: nothing pending, the factory builds no unit of the type, and its
            // production list (where reported) queues none; an unreported production list keeps the entry
            let bty = (building >= 0)
                .then(|| self.world.units.get(&building).map(|x| x.ty))
                .unwrap_or(None);
            let mut kept: Vec<crate::tasks::BuildTo> = Vec::new();
            for e in entries.drain(..) {
                let queued = match &fu.production {
                    Some(list) => list.iter().any(|(t, n)| *t == e.ty && *n > 0),
                    None => true,
                };
                if fu.pending == 0 && bty != Some(e.ty) && !queued {
                    self.build_drop_line(f, &e, "left the queue unbuilt", frame);
                    self.world.tasks.version += 1;
                } else {
                    kept.push(e);
                }
            }
            // a building unit this state does not carry yet keeps the old seen unit, so it can link when it appears
            let seen_now = if building >= 0 && !self.world.units.contains_key(&building) {
                seen
            } else {
                building
            };
            self.world.tasks.seen_building.insert(f, seen_now);
            if !kept.is_empty() {
                self.world.tasks.builds.insert(f, kept);
            }
        }
    }

    /// A `build_to_dropped` handoff line: the factory, the type, the task (loop, key, id kept on the entry), and why.
    fn build_drop_line(&mut self, f: i64, e: &crate::tasks::BuildTo, why: &str, frame: i64) {
        let now = self.world.now;
        let name = self.loops[e.li].name.clone();
        let ty = self.world.types[e.ty].def.name.clone();
        self.insts.line(
            frame,
            now,
            "build_to_dropped",
            json!({"factory": f, "type": ty, "loop": name, "key": show(&e.key), "id": e.inst,
                   "why": why}),
        );
    }

    /// The unit `x` a factory `f` newly builds is the task of the entry `e`'s: it becomes the task's member at once (a
    /// grant held by the instance, tag `task_member`, form `"{T} (build)"`, granted by `build`, the tactic's priority),
    /// with a `born_to` line, a handover line (`why: "build"`, from `free` or its previous owner), then `join via:
    /// "build"`.
    fn task_born(&mut self, f: i64, x: i64, e: &crate::tasks::BuildTo, frame: i64) {
        let now = self.world.now;
        let Some(holder) = self.holder_of(e.inst) else {
            return;
        };
        let Ok(tag) = self.task_member_tag() else {
            return;
        };
        let name = self.loops[e.li].name.clone();
        let ty = self.world.types[e.ty].def.name.clone();
        self.insts.line(
            frame,
            now,
            "born_to",
            json!({"unit": x, "factory": f, "type": ty, "loop": name, "key": show(&e.key),
                   "id": e.inst}),
        );
        let form = format!("{name} (build)");
        // the tactic's `as:` tag, else `task_member`
        let (tag, tag_name) = self.task_tag_of(e.li, &tag);
        let owner = Owner::granted(
            tag,
            tag_name,
            form.clone(),
            self.task_prio(e.li, e.prio),
            holder,
            "build",
            now,
            self.thinks,
        );
        let prev_task = self
            .world
            .owners
            .of
            .get(&x)
            .and_then(|p| self.task_of_owner(p));
        let prev = self.world.owners.of.remove(&x);
        self.world.owners.count_take(prev.is_some());
        self.world
            .owners
            .put(frame, now, x, owner, prev.as_ref(), "build");
        if let Some(j) = prev_task {
            if j != e.inst {
                self.task_member_line(
                    "leave",
                    x,
                    j,
                    ("why", &format!("taken by {form} (priority)")),
                    frame,
                );
            }
        }
        if let Some(ji) = self.world.tasks.insts.get_mut(&e.inst) {
            ji.had_member = true;
        }
        self.world.tasks.version += 1;
        self.task_member_line("join", x, e.inst, ("via", "build"), frame);
    }

    /// (phase 2a) After the due phase, before the orient: each task's `leaves when C` for each of its members (C with
    /// the task's key and `U`, in the task's frame): a member for which C holds leaves `leaves when` and is free; a
    /// fault is recorded (`{"loop", "key", "id", "fault"}`) and leaves the task's members as they are this think. Then
    /// a task whose members are gone and that had one raises `emptied` once (its own events, read by its assess this
    /// think; an `emptied` line). Answers the think line's `tasks_alloc` entries.
    pub(super) fn tasks_2a(
        &mut self,
        frame: i64,
        kept: &taclang::compile::ThinkCache,
        releases: &mut Vec<(i64, String, String)>,
    ) -> Vec<Value> {
        let mut rec: Vec<Value> = Vec::new();
        let Some(tree) = self.program.tree.clone() else {
            return rec;
        };
        let ids: Vec<u32> = self.world.tasks.insts.keys().copied().collect();
        let h_ = super::hscope("2a.leaves");
        // `leaves when`
        for &id in &ids {
            let Some(ji) = self.world.tasks.insts.get(&id) else {
                continue;
            };
            let (li, key) = (ji.li, ji.key.clone());
            let Some(f) = tree.loops.get(li).and_then(|t| t.leaves.clone()) else {
                continue;
            };
            let members = self.world.tasks.members_of(&self.world.owners, id);
            let mut out: Vec<i64> = Vec::new();
            let mut fault: Option<Fault> = None;
            let read = |h: &dyn Host| {
                for &u in &members {
                    if !self.world.units.contains_key(&u) {
                        continue;
                    }
                    let ask = self.explain_loop(li, Some(&key));
                    let leaves = f.call(h, &[key.clone(), Val::Ent(OWN, u)]);
                    if let Some(ask) = &ask {
                        let part = Part {
                            name: "leaves when",
                            li,
                            id: Some(id),
                            key: Some(&key),
                            unit: Some(u),
                            asked_only: false,
                        };
                        self.explain_part(ask, part, h, None, &leaves, |p, h| {
                            let l = probed_loop(p, &self.loops[li].name)?;
                            probed_call(l.leaves.as_ref(), h, &[key.clone(), Val::Ent(OWN, u)])
                        });
                    }
                    match leaves {
                        Ok(Val::Bool(true)) => out.push(u),
                        Ok(_) => {}
                        Err(e) => {
                            fault = Some(e);
                            break;
                        }
                    }
                }
            };
            binding::eval_at((li, Some(id)), || self.cached(kept, read));
            if let Some(f) = fault {
                rec.push(self.task_fault(li, &key, id, &f));
                continue;
            }
            for u in out {
                self.task_free(u, id, "leaves when", frame);
                self.world.tasks.version += 1;
            }
        }
        drop(h_);
        // `soft ... until C`
        if self.world.tasks.loops.values().any(|l| l.soft_until) {
            let h_ = super::hscope("2a.soft_until");
            self.tasks_soft_until(frame, kept, &tree, &ids, &mut rec);
            drop(h_);
        }
        let h_ = super::hscope("2a.emptied");
        // `emptied`
        let now = self.world.now;
        for &id in &ids {
            let empty = self
                .world
                .tasks
                .members_of(&self.world.owners, id)
                .is_empty();
            let Some(ji) = self.world.tasks.insts.get_mut(&id) else {
                continue;
            };
            if !empty {
                ji.had_member = true;
                continue;
            }
            if !ji.had_member {
                continue;
            }
            ji.had_member = false;
            let (li, key) = (ji.li, show(&ji.key));
            self.world.tasks.version += 1;
            if let Some(x) = self.insts.by_id.get_mut(&id) {
                x.events.push(("emptied".into(), 0));
            }
            let name = self.loops[li].name.clone();
            self.insts.line(
                frame,
                now,
                "emptied",
                json!({"loop": name, "key": key, "id": id}),
            );
        }
        drop(h_);
        // the allocation of the tactics' `wants`
        self.tasks_allocate(frame, kept, &tree, &mut rec, releases);
        // the `together` gather points, after the allocation
        let h_ = super::hscope("2a.together");
        self.tasks_together(frame, kept, &tree, &mut rec);
        drop(h_);
        rec
    }

    /// (phase 2a, after `leaves when`) Each instance of a `soft ... until C` tactic: C with its key, in its frame.
    /// Where C holds the task is held (`Tasks::held`) and its members' owner entries are firm (every read sees them
    /// held, its `priority` and `yields` decide who takes them); where C does not hold they are soft again. A change
    /// writes a `held` or `soft` line (`loop`, `key`, `id`); a fault is recorded as `leaves when`'s and keeps the state
    /// of the think before.
    fn tasks_soft_until(
        &mut self,
        frame: i64,
        kept: &taclang::compile::ThinkCache,
        tree: &taclang::tree::Tree,
        ids: &[u32],
        rec: &mut Vec<Value>,
    ) {
        let now = self.world.now;
        {
            let insts = &self.world.tasks.insts;
            self.world.tasks.held.retain(|id| insts.contains_key(id));
        }
        for &id in ids {
            let Some(ji) = self.world.tasks.insts.get(&id) else {
                continue;
            };
            let (li, key) = (ji.li, ji.key.clone());
            if !self
                .world
                .tasks
                .loops
                .get(&li)
                .is_some_and(|l| l.soft_until)
            {
                continue;
            }
            let Some(f) = tree.loops.get(li).and_then(|t| t.soft_until.clone()) else {
                continue;
            };
            let res = binding::eval_at((li, Some(id)), || {
                self.cached(kept, |h| f.call(h, std::slice::from_ref(&key)))
            });
            let was = self.world.tasks.held.contains(&id);
            let held = match res {
                Ok(v) => v == Val::Bool(true),
                Err(e) => {
                    rec.push(self.task_fault(li, &key, id, &e));
                    was
                }
            };
            if held != was {
                if held {
                    self.world.tasks.held.insert(id);
                } else {
                    self.world.tasks.held.remove(&id);
                }
                self.world.tasks.version += 1;
                let name = self.loops[li].name.clone();
                self.insts.line(
                    frame,
                    now,
                    if held { "held" } else { "soft" },
                    json!({"loop": name, "key": show(&key), "id": id}),
                );
            }
            // the members' entries as the task holds them (a member handed or taken in since reads so too)
            let members = self.world.tasks.members_of(&self.world.owners, id);
            let mut changed = false;
            for u in members {
                if let Some(o) = self.world.owners.of.get_mut(&u).filter(|o| o.soft == held) {
                    o.soft = !held;
                    changed = true;
                }
            }
            if changed {
                self.world.owners.version += 1;
                self.world.tasks.version += 1;
            }
        }
    }

    /// (phase 2a) Each task with `together R [at E] [share S]`: the counted members are its finished members, less
    /// those dodging longer than `host.tasks_dodge_wait_s`; the gather point is `E` with its key, else the counted
    /// members' median place (the host's per-axis lower median, as `task_centre` reads); gathered when the counted
    /// members within `R` of it hold at least the share (default 1) of the counted members' value. Not gathered keeps
    /// the point (and `R`, in thousandths) in `TaskInst::gather` for the arbiter's rewrite; a fault of any part records
    /// `{"loop", "key", "id", "fault"}` and leaves no gather point this think.
    ///
    /// A `together` that names `at E` or `until C` has a gathering phase: the task is *through* (`TaskInst::through`, a
    /// `gathered` handoff line) at the first think where C holds (with `until`) or the group is gathered with a counted
    /// member (without); from then on it gets no gather point, and its clause is not evaluated again. Before through,
    /// `at E until C` holds the group at E (the point every think while a counted member exists, gathered or not; E
    /// none: the median); the other forms regroup. A `together R [share S]` (neither) has no gathering phase.
    fn tasks_together(
        &mut self,
        frame: i64,
        kept: &taclang::compile::ThinkCache,
        tree: &taclang::tree::Tree,
        rec: &mut Vec<Value>,
    ) {
        let ids: Vec<u32> = self.world.tasks.insts.keys().copied().collect();
        for id in ids {
            let Some(ji) = self.world.tasks.insts.get(&id) else {
                continue;
            };
            let (li, key, started, through) = (ji.li, ji.key.clone(), ji.started, ji.through);
            let Some(tg) = tree.loops.get(li).and_then(|t| t.together.clone()) else {
                if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                    ji.gather = None;
                }
                continue;
            };
            // a gathering phase: `at` or `until` written; once through, nothing more for the task's life
            let phased = tg.at.is_some() || tg.until.is_some();
            if phased && through.is_some() {
                if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                    ji.gather = None;
                }
                continue;
            }
            let res: Result<(i64, Option<(i64, i64)>, i64, bool), Fault> =
                binding::eval_at((li, Some(id)), || {
                    self.cached(kept, |h| {
                        let wrong = |what: &str, v: &Val| Fault {
                            line: tg.line,
                            msg: format!("`together` {what} is {v:?}"),
                        };
                        // each expression as it is read (`--explain`)
                        let call = |name: &'static str, f: &Arc<Func>, pick: TogetherPick| {
                            let ask = self.explain_loop(li, Some(&key));
                            let v = f.call(h, std::slice::from_ref(&key));
                            if let Some(ask) = &ask {
                                let part = Part {
                                    name,
                                    li,
                                    id: Some(id),
                                    key: Some(&key),
                                    unit: None,
                                    asked_only: false,
                                };
                                self.explain_part(ask, part, h, None, &v, |p, h| {
                                    let l = probed_loop(p, &self.loops[li].name)?;
                                    let f = l.together.as_ref().and_then(pick);
                                    probed_call(f, h, std::slice::from_ref(&key))
                                });
                            }
                            v
                        };
                        let r = match call("together r", &tg.r, |t| Some(&t.r))? {
                            Val::Num(n) => n,
                            ref v => return Err(wrong("'s radius is no distance", v)),
                        };
                        let at = match &tg.at {
                            Some(f) => match call("together at", f, |t| t.at.as_ref())? {
                                Val::None => None,
                                ref v => match binding::xz(v) {
                                    Some(p) => Some(p),
                                    None => return Err(wrong("'s `at` is no point", v)),
                                },
                            },
                            None => None,
                        };
                        let share = match &tg.share {
                            Some(f) => match call("together share", f, |t| t.share.as_ref())? {
                                Val::Num(n) => n,
                                ref v => return Err(wrong("'s share is no number", v)),
                            },
                            None => MILLI,
                        };
                        // `until C`, while not through (here always): holds only when C is true
                        let until = match &tg.until {
                            Some(f) => matches!(
                                call("together until", f, |t| t.until.as_ref())?,
                                Val::Bool(true)
                            ),
                            None => false,
                        };
                        Ok((r, at, share, until))
                    })
                });
            let (r, at, share, until) = match res {
                Ok(x) => x,
                Err(f) => {
                    if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                        ji.gather = None;
                    }
                    rec.push(self.task_fault(li, &key, id, &f));
                    continue;
                }
            };
            let counted: Vec<i64> = self
                .world
                .tasks
                .members_of(&self.world.owners, id)
                .into_iter()
                .filter(|&u| {
                    // finished members only, and of those a dodging one is counted while its dodge is young;
                    // past the wait it is not counted
                    self.world.units.get(&u).is_some_and(|x| x.done)
                        && !(self.task_dodging(u, frame)
                            && self
                                .world
                                .tasks
                                .dodge
                                .get(&u)
                                .is_some_and(|&start| frame - start > self.dodge_frames))
                })
                .collect();
            let point = at.or_else(|| self.world.median(&counted));
            let gather = point.and_then(|p| {
                let total: i64 = counted.iter().map(|&u| self.unit_metal(u)).sum();
                let within: i64 = counted
                    .iter()
                    .filter(|&&u| {
                        self.world
                            .units
                            .get(&u)
                            .is_some_and(|x| crate::world::within_milli(p, (x.x, x.z), r))
                    })
                    .map(|&u| self.unit_metal(u))
                    .sum();
                let gathered =
                    (within as i128) * (MILLI as i128) >= (share as i128) * (total as i128);
                (!counted.is_empty() && !gathered).then_some((p, r))
            });
            // the gathering phase: through at C (with `until`) or at the first gathering with a counted member
            // (without); before it, `at E until C` is held at E. Neither written: none.
            let gather = if !phased {
                gather
            } else {
                let ends = if tg.until.is_some() {
                    until
                } else {
                    point.is_some() && !counted.is_empty() && gather.is_none()
                };
                if ends {
                    let now = self.world.now;
                    if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                        ji.through = Some(now);
                    }
                    self.world.tasks.version += 1;
                    let by = if tg.until.is_some() {
                        "until"
                    } else {
                        "gathered"
                    };
                    self.insts.line(
                        frame,
                        now,
                        "gathered",
                        json!({"loop": self.loops[li].name, "key": show(&key), "id": id, "by": by,
                               "age_s": now - started}),
                    );
                    None
                } else if let (Some(e), true) = (at, tg.until.is_some()) {
                    (!counted.is_empty()).then_some((e, r))
                } else {
                    gather
                }
            };
            // a radius of 0 or less keeps no gather point: no order is rewritten or dropped
            if let Some(ji) = self.world.tasks.insts.get_mut(&id) {
                ji.gather = gather.filter(|&(_, r)| r > 0);
            }
        }
    }

    /// (phase 2a) The allocation of the tasks' `wants`: each running task of a tactic with a `wants`
    /// (`Program::task_wants`) in the order (priority, its standing, with members first, id) takes the units it wants
    /// from its own members, the free units, those of a lower priority whose holder has no policy, the loans of lending
    /// tasks and the members of tasks that yield to it; at most `max`, at most `pace` new ones, a first group all of
    /// its `min` or none, at most `pick` tasks of a tactic given their first group. Running tasks never shrink here. A
    /// new member's old owner entry ends (a `handover` line `alloc (VIA)`), its new one is a grant held by the task
    /// (tag `task_member`, form `T (alloc)`, the tactic's priority); a squad's unit leaves its squad at the think's end
    /// (`releases`, as a claim's). The think line's `tasks_alloc` gets an entry per task that got units, was refused
    /// (`min`, `pick`) or faulted.
    fn tasks_allocate(
        &mut self,
        frame: i64,
        kept: &taclang::compile::ThinkCache,
        tree: &taclang::tree::Tree,
        rec: &mut Vec<Value>,
        releases: &mut Vec<(i64, String, String)>,
    ) {
        self.world.tasks.fresh.clear();
        if self.program.task_wants.is_empty() {
            return;
        }
        let now = self.world.now;
        let ids: Vec<u32> = self.world.tasks.insts.keys().copied().collect();
        let h_ = super::hscope("2a.wants");
        let mut wants: Vec<Want> = Vec::new();
        // each task's goal instance, its standing and its limits, evaluated first (on the decide threads where
        // `wants_par` may), then taken in the tasks' order
        let evals = match self.wants_par(&ids, tree, kept) {
            Some(e) => e,
            None => ids.iter().map(|&id| self.want_of(id, tree, kept)).collect(),
        };
        for (id, e) in ids.into_iter().zip(evals) {
            let Some((li, key, res)) = e else {
                continue;
            };
            match res {
                Ok(Some(w)) => wants.push(w),
                Ok(None) => {}
                Err(f) => rec.push(self.task_fault(li, &key, id, &f)),
            }
        }
        wants.sort_by_key(|w| {
            (
                w.inst.priority,
                std::cmp::Reverse(w.stand),
                w.members.is_empty(),
                w.id,
            )
        });
        drop(h_);
        let h_ = super::hscope("2a.choice");
        // every task's `give by` keys, evaluated first on the decide threads (none: in its choice)
        let h_keys = super::hscope("2a.keys");
        let pre = self.give_keys_par(&wants, tree, kept);
        drop(h_keys);
        if pre.is_some() {
            self.keys_parallel += 1;
        }
        // each task's choice, in that order
        let mut taken: BTreeSet<i64> = BTreeSet::new();
        let mut loans: Vec<(i64, u32)> = Vec::new();
        let mut firsts: BTreeMap<usize, i64> = BTreeMap::new();
        let mut grants: Vec<(usize, i64, &'static str, Option<u32>)> = Vec::new();
        let mut trims: Vec<(u32, i64)> = Vec::new();
        for (wi, w) in wants.iter().enumerate() {
            let name = &tree.loops[w.li].name;
            let first = w.members.is_empty();
            let line = |extra: Value| {
                let mut v = json!({"loop": name, "key": show(&w.key), "id": w.id});
                if let (Some(v), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                    v.extend(e.clone());
                }
                v
            };
            if first
                && w.pick
                    .is_some_and(|n| firsts.get(&w.li).copied().unwrap_or(0) >= n)
            {
                rec.push(line(json!({"refused": "pick"})));
                continue;
            }
            let goal = &self.program.task_wants[name];
            let res = binding::eval_at((w.li, Some(w.id)), || {
                self.task_choice(w, goal, kept, &taken, &loans, pre.as_ref().map(|p| &p[wi]))
            });
            let (chosen, local, short, trim) = match res {
                Ok(c) => c,
                Err(f) => {
                    self.faults += 1;
                    rec.push(line(json!({"fault": fault_text(&f)})));
                    continue;
                }
            };
            // the members a `trims` gives back: out of reach of the later tasks this think, freed before the grants
            if !trim.is_empty() {
                rec.push(line(json!({"trimmed": trim})));
                taken.extend(trim.iter().copied());
                trims.extend(trim.iter().map(|&u| (w.id, u)));
            }
            let new: Vec<(i64, &'static str, Option<u32>)> =
                chosen.into_iter().filter(|c| c.1 != "own").collect();
            if new.is_empty() {
                continue;
            }
            if first && short {
                rec.push(line(json!({"refused": "min"})));
                continue;
            }
            if first {
                *firsts.entry(w.li).or_insert(0) += 1;
            }
            loans.extend(local);
            let units: Vec<Value> = new.iter().map(|(u, via, _)| json!([u, via])).collect();
            rec.push(line(json!({"units": units})));
            for (u, via, from) in new {
                taken.insert(u);
                grants.push((wi, u, via, from));
            }
            for &u in &w.members {
                taken.insert(u);
            }
        }
        drop(h_);
        let _h = super::hscope("2a.grants");
        // the trims, then the grants
        for (id, u) in trims {
            self.task_free(u, id, "trimmed", frame);
            self.world.tasks.version += 1;
        }
        let Ok(default_tag) = self.task_member_tag() else {
            return;
        };
        for (wi, u, via, from) in grants {
            let w = &wants[wi];
            let Some(holder) = self.holder_of(w.id) else {
                continue;
            };
            // the tactic's `as:` tag, else `task_member`
            let (tag, tag_name) = self.task_tag_of(w.li, &default_tag);
            let form = format!("{} (alloc)", tree.loops[w.li].name);
            if let Some(j) = from {
                let case = match via {
                    "loan" => "lends",
                    "yields" => "yields to",
                    _ => "priority",
                };
                self.task_member_line(
                    "leave",
                    u,
                    j,
                    ("why", &format!("taken by {form} ({case})")),
                    frame,
                );
                if via == "loan" {
                    self.world.tasks.lent.insert(u, j);
                }
            }
            // a unit that was another task's soft member (read as free): it leaves that task `taken by T (alloc)
            // (soft)`
            let soft_from = self
                .world
                .owners
                .of
                .get(&u)
                .filter(|p| p.soft && from.is_none())
                .and_then(|p| self.task_of_owner(p))
                .filter(|&j| j != w.id);
            if let Some(j) = soft_from {
                let why = format!("taken by {form} (soft)");
                self.task_member_line("leave", u, j, ("why", &why), frame);
                // a soft squad's member leaves the squad too
                self.task_squad_soft_taken(u, j, &why);
            }
            // a `soft` task's take: a soft member; a held one while its `soft ... until C` holds
            let soft = via == "soft" && !self.world.tasks.held.contains(&w.id);
            let owner = Owner {
                soft,
                ..Owner::granted(
                    tag,
                    tag_name,
                    form,
                    w.inst.priority,
                    holder,
                    "alloc",
                    now,
                    self.thinks,
                )
            };
            let o = &mut self.world.owners;
            let prev = o.of.remove(&u);
            // a take from no task is provisional for the higher priorities until the act phase: they read the entry
            // before it, and their claims take the unit. A soft take is not: every form reads it as free already; a
            // soft entry before reads as free.
            if from.is_none() && !soft {
                let prev = prev.clone().filter(|p| !p.soft);
                let tasks = &mut self.world.tasks;
                tasks.fresh_max = if tasks.fresh.is_empty() {
                    w.inst.priority
                } else {
                    tasks.fresh_max.max(w.inst.priority)
                };
                tasks.fresh.insert(
                    u,
                    crate::tasks::Fresh {
                        task: w.id,
                        prio: w.inst.priority,
                        prev: prev.clone(),
                        had: !w.members.is_empty(),
                    },
                );
            }
            if self.world.squads.of_unit(u).is_some() {
                releases.push((u, owner.describe(), "claimed".into()));
            }
            let o = &mut self.world.owners;
            o.count_take(prev.is_some());
            o.put(
                frame,
                now,
                u,
                owner,
                prev.as_ref(),
                &format!("alloc ({via})"),
            );
            if let Some(ji) = self.world.tasks.insts.get_mut(&w.id) {
                ji.had_member = true;
                ji.new_this_think += 1;
            }
            self.world.tasks.version += 1;
            self.task_member_line("join", u, w.id, ("via", "alloc"), frame);
        }
    }

    /// A task's fault, counted; its line for the trace.
    fn task_fault(&mut self, li: usize, key: &Val, id: u32, f: &Fault) -> Value {
        self.faults += 1;
        json!({"loop": self.loops[li].name, "key": show(key), "id": id, "fault": fault_text(f)})
    }

    /// A task's goal instance, its standing (score, and the margin and inertia when it has members), its members,
    /// `pick`, `max`, `pace` and place, in its own frame: with its loop and key, or none for a task the allocation does
    /// not serve (no `wants`). It only reads.
    #[allow(clippy::type_complexity)]
    fn want_of(
        &self,
        id: u32,
        tree: &taclang::tree::Tree,
        kept: &taclang::compile::ThinkCache,
    ) -> Option<(usize, Val, Result<Option<Want>, Fault>)> {
        let ji = self.world.tasks.insts.get(&id)?;
        let (li, key) = (ji.li, ji.key.clone());
        let t = tree.loops.get(li)?;
        let goal = self
            .program
            .task_wants
            .get(&t.name)
            .filter(|g| g.allocates())?;
        let members: Vec<i64> = self
            .world
            .tasks
            .members_of(&self.world.owners, id)
            .into_iter()
            .filter(|u| self.world.units.contains_key(u))
            .collect();
        let read = |h: &dyn Host| {
            let Some(inst) = goal.instances_in(h, &[key.clone()])?.into_iter().next() else {
                return Ok(None);
            };
            let margin =
                goal.switch_margin(h, &inst)?.unwrap_or(0) + goal.inertia(h, &inst)?.unwrap_or(0);
            let pick = goal.pick(h, &inst)?;
            let max = goal.max_units(h, &inst)?.map(|m| m.max(0) as usize);
            let pace = match &t.pace {
                Some(f) => match f.call(h, &[key.clone()])? {
                    Val::Num(n) => Some((n / MILLI).max(0) as usize),
                    _ => None,
                },
                None => None,
            };
            let w = &self.world;
            let place = inst.binds.iter().find_map(|(_, v)| match v {
                Val::Ent(k, _) if *k == binding::POINT => binding::xz(v),
                Val::Ent(k, id) if *k == ENEMY => w.enemies.get(id).map(|m| (m.x, m.z)),
                Val::Ent(k, id) if *k == OWN => w.units.get(id).map(|u| (u.x, u.z)),
                _ => None,
            });
            let stand = inst.score + if members.is_empty() { 0 } else { margin };
            Ok(Some(Want {
                id,
                li,
                key: key.clone(),
                inst,
                stand,
                members: members.clone(),
                pick,
                max,
                pace,
                place,
                soft: t.soft,
                takes_free: t.takes_free,
                trims: t.trims,
            }))
        };
        let res: Result<Option<Want>, Fault> =
            binding::eval_at((li, Some(id)), || self.cached(kept, read));
        Some((li, key, res))
    }

    /// `want_of` of every task on the decide threads, in the tasks' order. `None` (each in order): the phases run in
    /// order (`par_frames`), or a frame drew without `once` (the draws are put back as they were).
    #[allow(clippy::type_complexity)]
    fn wants_par(
        &self,
        ids: &[u32],
        tree: &taclang::tree::Tree,
        kept: &taclang::compile::ThinkCache,
    ) -> Option<Vec<Option<(usize, Val, Result<Option<Want>, Fault>)>>> {
        if ids.len() < 2 || !self.par_frames(false) {
            return None;
        }
        self.attempt(None, || {
            super::run_parallel(ids.len(), self.decide_threads, |i| {
                self.want_of(ids[i], tree, kept)
            })
        })
    }

    /// One task's `give by` keys, in its own frame (`eval_at` its instance): for each finished unit of a class for the
    /// task before any loan of this phase (`unit_class`) that fits a part of its wants, the key or the fault its choice
    /// would meet there (a kind's fault before the key's). Evaluated against the phase's state, which the choices do
    /// not change, so each is the value the choice would compute for the unit; the choice reads those of the units it
    /// reaches and evaluates any other there (a unit a loan made a candidate, or one that fits no part).
    fn give_keys(
        &self,
        w: &Want,
        goal: &taclang::compile::Goal,
        kept: &taclang::compile::ThinkCache,
        units: &[i64],
    ) -> GiveKeys {
        let ctx = self.ctx();
        let keep = taclang::compile::KeepHost {
            inner: &ctx,
            cache: kept,
        };
        let h: &dyn Host = &keep;
        let form = format!("{} (alloc)", self.loops[w.li].name);
        let mut out = GiveKeys::default();
        for &u in units {
            let class = self.unit_class(w, &form, h, &[], u, &[]);
            out.class.insert(u, class);
            if class.is_none() {
                continue;
            }
            match fits(&ctx, &w.inst, u) {
                Ok(false) => {}
                Err(f) => {
                    out.keys.insert(u, Err(f));
                }
                Ok(true) => {
                    super::wall_count(&super::WALL_KEYS);
                    out.keys
                        .insert(u, goal.give_by(h, &w.inst, &Val::Ent(OWN, u)));
                }
            }
        }
        out
    }

    /// Every want's `give by` keys (`give_keys`) on the decide threads, in the wants' order. `None` (each choice
    /// evaluates its own): the phases run in order (`--seq-phases`, one decide thread, an input log, the profile), no
    /// want, or a key drew without `once` (its counts follow the order of the evaluations: the draws are put back as
    /// they were).
    fn give_keys_par(
        &self,
        wants: &[Want],
        tree: &taclang::tree::Tree,
        kept: &taclang::compile::ThinkCache,
    ) -> Option<Vec<GiveKeys>> {
        if wants.is_empty() || !self.par_frames(false) {
            return None;
        }
        // (one frame a want and block of finished units: a want whose keys are costly spreads over the threads)
        const BLOCK: usize = 32;
        let units: Vec<i64> = self
            .world
            .units
            .iter()
            .filter(|(_, x)| x.done)
            .map(|(u, _)| *u)
            .collect();
        let nb = units.len().div_ceil(BLOCK).max(1);
        let parts = self.attempt(None, || {
            super::run_parallel(wants.len() * nb, self.decide_threads, |j| {
                let (w, b) = (&wants[j / nb], j % nb);
                let us = &units[(b * BLOCK).min(units.len())..((b + 1) * BLOCK).min(units.len())];
                let goal = &self.program.task_wants[&tree.loops[w.li].name];
                binding::eval_at((w.li, Some(w.id)), || self.give_keys(w, goal, kept, us))
            })
        })?;
        let mut out: Vec<GiveKeys> = Vec::with_capacity(wants.len());
        for (j, p) in parts.into_iter().enumerate() {
            if j % nb == 0 {
                out.push(p);
            } else if let Some(o) = out.last_mut() {
                o.class.extend(p.class);
                o.keys.extend(p.keys);
            }
        }
        Some(out)
    }

    /// A unit's class for the task `w` (none: out), with the task it would leave: `loans` this phase's loans before,
    /// `local` the choice's own so far; `form` the task's allocation form, `h` its frame's host.
    fn unit_class(
        &self,
        w: &Want,
        form: &str,
        h: &dyn Host,
        loans: &[(i64, u32)],
        u: i64,
        local: &[(i64, u32)],
    ) -> Option<(&'static str, Option<u32>)> {
        let now = self.world.now;
        let prio = w.inst.priority;
        if w.members.contains(&u) {
            return Some(("own", None));
        }
        if self.model_held.contains_key(&u)
            || self.world.micro_holds.contains_key(&u)
            || self.micro_hold.contains_key(&u)
            || self.world.model_posture.get(&u).copied().unwrap_or(0) > 0
        {
            return None;
        }
        let o = &self.world.owners;
        // a soft member of a task whose `soft except` names this task's loop reads as held
        let _view = (!o.soft_except.is_empty()).then(|| crate::owners::ViewAs::new(Some(w.li)));
        // a rescue's unit is offered to no task
        if o.claim_of(u, now, self.thinks).is_some_and(|e| e.rescue) {
            return None;
        }
        let lower = binding::owner_priority(&self.world, u);
        // a `soft` task takes free units in no squad only (`via: "soft"`), and never another task's soft member (two
        // soft tasks would trade it back and forth); a firm task takes a soft member as a free unit. A soft squad's
        // member is a soft task's to take: the squad gathers, the task picks from it
        if w.soft {
            let soft_entry = o.of.get(&u).filter(|e| e.soft);
            let soft_squad = soft_entry
                .and_then(|e| self.task_of_owner(e))
                .is_some_and(|j| self.world.tasks.squad_of_inst(j).is_some());
            let free = o.claim_of(u, now, self.thinks).is_none() && lower.is_none();
            return (free
                && (soft_entry.is_none() || soft_squad)
                && self.world.squads.of_unit(u).is_none())
            .then_some(("soft", None));
        }
        // `takes free`: a lower priority's unit is out
        let lower_ok = !w.takes_free;
        let Some(c) = o.claim_of(u, now, self.thinks) else {
            return match lower {
                None => Some(("free", None)),
                Some(p) if p > prio && lower_ok => Some(("lower", None)),
                _ => None,
            };
        };
        let Some(j) = self.task_of_owner(c) else {
            return (lower_ok && lower.is_some_and(|p| p > prio)).then_some(("lower", None));
        };
        let extra: Vec<i64> = loans
            .iter()
            .chain(local.iter())
            .filter(|l| l.1 == j)
            .map(|l| l.0)
            .collect();
        let mut hp = self.task_holder_policy(j, &extra, u)?;
        // a conditional yield to this task's loop, read with this task's key
        hp.denied = self.yield_denied(j, u, Some(w.li), Some(&w.key), h);
        let cl = Claimant {
            form,
            li: Some(w.li),
            micro: false,
            rescuing: false,
        };
        match o.policy(
            u,
            cl,
            prio,
            now,
            self.thinks,
            &|_| Rel::Other,
            Some(hp),
            false,
        ) {
            Policy::Take(_) => Some(("yields", Some(j))),
            Policy::Loan => Some(("loan", Some(j))),
            Policy::Refuse(_) => None,
            Policy::Default => {
                (lower_ok && lower.is_some_and(|p| p > prio)).then_some(("lower", Some(j)))
            }
        }
    }

    /// One task's choice, in its own frame: the units it takes (with how: `own`, `free`, `lower`, `loan`, `yields`, and
    /// the task a unit leaves), the loans among them, and whether a first group falls short of its `min` (`min wants`:
    /// of all its counts, or of an `until` that does not hold). As `Runtime::allocate`'s choice: the fixed counts part
    /// by part, own members first, then by (give key, distance to the task's place, id); an `until` part its own
    /// members then more until it holds; `max` caps, `pace` caps the new ones. A unit `taken` by a task before is out;
    /// `loans` are this phase's loans before.
    #[allow(clippy::type_complexity)]
    fn task_choice(
        &self,
        w: &Want,
        goal: &taclang::compile::Goal,
        kept: &taclang::compile::ThinkCache,
        taken: &BTreeSet<i64>,
        loans: &[(i64, u32)],
        pre: Option<&GiveKeys>,
    ) -> Result<
        (
            Vec<(i64, &'static str, Option<u32>)>,
            Vec<(i64, u32)>,
            bool,
            Vec<i64>,
        ),
        Fault,
    > {
        let ctx = self.ctx();
        let keep = taclang::compile::KeepHost {
            inner: &ctx,
            cache: kept,
        };
        let h: &dyn Host = &keep;
        let inst = &w.inst;
        let form = format!("{} (alloc)", self.loops[w.li].name);
        // a unit's class for this task (none: out), with the task it would leave
        let class = |u: i64, local: &[(i64, u32)]| self.unit_class(w, &form, h, loans, u, local);
        // a candidate's rank: own members, then the others, ordered by the key alone; only with `takes free` the free
        // units before the loans and policy yields
        let rank = |via: &str| -> u8 {
            match via {
                "own" => 0,
                "loan" | "yields" if w.takes_free => 2,
                _ => 1,
            }
        };
        let none: [(i64, u32); 0] = [];
        let h_cands = super::hscope("2a.cands");
        let mut cand: Vec<(u8, i64, i64, i64)> = Vec::new();
        let mut how: BTreeMap<i64, (&'static str, Option<u32>)> = BTreeMap::new();
        for (&u, unit) in &self.world.units {
            if taken.contains(&u) || !unit.done {
                continue;
            }
            // the class read before on the decide threads, while this phase has lent no unit (the class reads the loans
            // only, and `none` is this choice's own)
            let c = match pre
                .filter(|_| loans.is_empty())
                .and_then(|p| p.class.get(&u))
            {
                Some(c) => *c,
                None => class(u, &none),
            };
            let Some(c) = c else {
                continue;
            };
            // the key evaluated before on the decide threads (`give_keys`: the same fault first); a unit it did not
            // reach is evaluated here
            let key = if let Some(r) = pre.and_then(|p| p.keys.get(&u)) {
                r.clone()?
            } else {
                if !fits(&ctx, inst, u)? {
                    continue;
                }
                let h_ = super::hscope("2a.give_by");
                super::wall_count(&super::WALL_KEYS_SEQ);
                let ask = self.explain_loop(w.li, Some(&w.key));
                let key = goal.give_by(h, inst, &Val::Ent(OWN, u));
                if let Some(ask) = &ask {
                    let part = Part {
                        name: "give by",
                        li: w.li,
                        id: Some(w.id),
                        key: Some(&w.key),
                        unit: Some(u),
                        asked_only: true,
                    };
                    let decided = key.clone().map(|k| k.map_or(Val::None, Val::Num));
                    self.explain_part(ask, part, h, None, &decided, |p, h| {
                        let g = probed_wants(p, &self.loops[w.li].name)?;
                        let k = g.give_by(h, inst, &Val::Ent(OWN, u))?;
                        Ok(k.map_or(Val::None, Val::Num))
                    });
                }
                let key = key?;
                drop(h_);
                key
            };
            let Some(key) = key else {
                continue;
            };
            let d = match (goal.has_give_by(), w.place) {
                (false, Some(at)) => crate::world::dist_milli(at, (unit.x, unit.z)),
                _ => 0,
            };
            how.insert(u, c);
            cand.push((rank(c.0), key, d, u));
        }
        cand.sort_unstable();
        drop(h_cands);
        // the choice: each unit admitted under `max`, `pace` and a loan's room
        let mut chosen: Vec<(i64, &'static str, Option<u32>)> = Vec::new();
        let mut local: Vec<(i64, u32)> = Vec::new();
        let full = |chosen: &Vec<(i64, &'static str, Option<u32>)>| {
            w.max.is_some_and(|m| chosen.len() >= m)
        };
        let has = |chosen: &Vec<(i64, &'static str, Option<u32>)>, u: i64| {
            chosen.iter().any(|c| c.0 == u)
        };
        let admit = |u: i64,
                     chosen: &mut Vec<(i64, &'static str, Option<u32>)>,
                     local: &mut Vec<(i64, u32)>|
         -> bool {
            if has(chosen, u) || full(chosen) {
                return false;
            }
            let (via, from) = how[&u];
            if via != "own" {
                let new_n = chosen.iter().filter(|c| c.1 != "own").count();
                if w.pace.is_some_and(|p| new_n >= p) {
                    return false;
                }
                if via == "loan" && class(u, local).map(|c| c.0) != Some("loan") {
                    return false;
                }
                if let ("loan", Some(j)) = (via, from) {
                    local.push((u, j));
                }
            }
            chosen.push((u, via, from));
            true
        };
        let fits = |u: i64, kind: &str| ctx.unit_of_kind(u, kind).unwrap_or(false);
        for (_, kind, n) in inst.wants.iter().filter(|x| x.2 != UNTIL_COUNT) {
            let mut got = 0;
            for &(_, _, _, u) in &cand {
                if got >= *n || full(&chosen) {
                    break;
                }
                if fits(u, kind) && admit(u, &mut chosen, &mut local) {
                    got += 1;
                }
            }
        }
        let until: Vec<&str> = inst
            .wants
            .iter()
            .filter(|x| x.2 == UNTIL_COUNT)
            .map(|x| x.1.as_str())
            .collect();
        let mut satisfied = true;
        let mut trimmed: Vec<i64> = Vec::new();
        let h_until = super::hscope("2a.until");
        if !until.is_empty() {
            let role = inst.wants.first().map(|x| x.0.clone()).unwrap_or_default();
            let of_until = |u: i64| until.iter().any(|k| fits(u, k));
            // the own members first (ascending: the trim gives back from the end)
            let fixed_n = chosen.len();
            for &(r, _, _, u) in &cand {
                if r == 0 && of_until(u) {
                    admit(u, &mut chosen, &mut local);
                }
            }
            let set = |c: &Vec<(i64, &'static str, Option<u32>)>| {
                let mut v: Vec<Val> = c.iter().map(|x| Val::Ent(OWN, x.0)).collect();
                v.sort();
                Val::Set(std::sync::Arc::new(v))
            };
            let floor = if goal.min_wants() {
                1
            } else {
                inst.min.max(1) as usize
            };
            let mut pool = cand
                .iter()
                .filter(|c| c.0 > 0 && of_until(c.3))
                .map(|c| c.3);
            // (`--explain`) the last reading of the loop only, or the one that faults
            let explain_until =
                |ask: &super::explain::Ask, units: &Val, decided: &Result<Val, Fault>| {
                    let part = Part {
                        name: "until",
                        li: w.li,
                        id: Some(w.id),
                        key: Some(&w.key),
                        unit: None,
                        asked_only: false,
                    };
                    self.explain_part(ask, part, h, None, decided, |p, h| {
                        let g = probed_wants(p, &self.loops[w.li].name)?;
                        let holds = g.until_holds(h, inst, &role, units)?;
                        Ok(holds.map_or(Val::None, Val::Bool))
                    });
                };
            let mut last = None;
            loop {
                let ask = self.explain_loop(w.li, Some(&w.key));
                let units = set(&chosen);
                let holds = match goal.until_holds(h, inst, &role, &units) {
                    Ok(holds) => holds == Some(true),
                    Err(e) => {
                        if let Some(ask) = &ask {
                            explain_until(ask, &units, &Err(e.clone()));
                        }
                        return Err(e);
                    }
                };
                if let Some(ask) = ask {
                    last = Some((ask, units, holds));
                }
                // an `until` that holds before a new member is taken takes nothing: taking units up to the floor (1, or
                // `min`) where the task counted fewer members would let a task whose `give by` admits none of its
                // members take one unit with its `until` true. A written `min N` (without `wants`) keeps its floor: the
                // first group needs N.
                let none_new = chosen.iter().all(|c| c.1 == "own");
                let written_min = !goal.min_wants() && inst.min > 0;
                if holds && (chosen.len() >= floor || (none_new && !written_min)) {
                    satisfied = true;
                    break;
                }
                satisfied = holds;
                if full(&chosen) {
                    break;
                }
                match pool.next() {
                    Some(u) => {
                        admit(u, &mut chosen, &mut local);
                    }
                    None => break,
                }
            }
            if let Some((ask, units, holds)) = &last {
                explain_until(ask, units, &Ok(Val::Bool(*holds)));
            }
            // `trims`: with the `until` holding and no new member, the own members of the `until` part ranked last go
            // while it would still hold without them (down to the floor)
            if w.trims && satisfied && chosen.iter().all(|c| c.1 == "own") {
                while chosen.len() > fixed_n.max(floor) {
                    let mut without = chosen.clone();
                    let last = without.pop().map(|c| c.0);
                    if goal.until_holds(h, inst, &role, &set(&without))? != Some(true) {
                        break;
                    }
                    trimmed.extend(last);
                    chosen = without;
                }
            }
        }
        drop(h_until);
        // a first group short of its `min`
        let need = if goal.min_wants() {
            inst.wants
                .iter()
                .filter(|x| x.2 != UNTIL_COUNT)
                .map(|x| x.2)
                .sum()
        } else {
            inst.min
        };
        let mut short = (chosen.len() as i64) < need || (goal.min_wants() && !satisfied);
        // `min until C`: a first group is taken only where C holds with the units it would take (in the first want's
        // role, and `group`); a task with members is not held to it
        if w.members.is_empty() && !short && !chosen.is_empty() {
            let role = inst.wants.first().map(|x| x.0.clone()).unwrap_or_default();
            let mut v: Vec<Val> = chosen.iter().map(|x| Val::Ent(OWN, x.0)).collect();
            v.sort();
            let all = Val::Set(std::sync::Arc::new(v));
            if goal.min_until_holds(h, inst, &role, &all)? == Some(false) {
                short = true;
            }
        }
        Ok((chosen, local, short, trimmed))
    }

    /// The think's end: each running task's members as they stand (with their cost, for a member that dies before the
    /// next think), whether it had one, and its peak value (the largest `task_value`: its finished members' metal,
    /// thousandths).
    pub(super) fn tasks_note(&mut self) {
        let ids: Vec<u32> = self.world.tasks.insts.keys().copied().collect();
        for id in ids {
            let members: Vec<i64> = self
                .world
                .tasks
                .members_of(&self.world.owners, id)
                .into_iter()
                .filter(|u| self.world.units.contains_key(u))
                .collect();
            let costs: Vec<(i64, i64)> = members.iter().map(|&u| (u, self.unit_metal(u))).collect();
            let value: i64 = members
                .iter()
                .filter(|u| self.world.units.get(u).is_some_and(|x| x.done))
                .map(|&u| self.unit_metal(u))
                .sum();
            let Some(ji) = self.world.tasks.insts.get_mut(&id) else {
                continue;
            };
            ji.members_last = costs.into_iter().collect();
            if !members.is_empty() {
                ji.had_member = true;
            }
            if value > ji.peak {
                ji.peak = value;
                self.world.tasks.version += 1;
            }
            ji.new_this_think = 0;
        }
    }
}

/// Is the unit of a kind of the task's wants?
fn fits(ctx: &binding::Ctx, inst: &GoalInst, unit: i64) -> Result<bool, Fault> {
    for (_, kind, _) in &inst.wants {
        if ctx
            .unit_of_kind(unit, kind)
            .map_err(|msg| Fault { line: 0, msg })?
        {
            return Ok(true);
        }
    }
    Ok(false)
}
