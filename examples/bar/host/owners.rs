// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner table: one owner per unit of ours, one arbiter for every kind of owner, and a handover line in the trace
//! for every change.
//!
//! The owners:
//! - **a claim** of a form (`claims unit(U, as: T)`, the binding's command `claim_unit`): the claim's tag `T` (a value
//!   of an enum the texts declare; forms that claim under one tag are one owner), the form's priority, held
//!   until the next full think unless claimed again (or `hold` seconds); `life: 1` holds it for the unit's life;
//! - **a group** (a squad, squads.rs) whose mission has a priority (`host.group_prio_<mission>`): it owns its members at
//!   that priority; a squad whose mission has none keeps its members without owning them (any claim takes them);
//! - **a model order** (the live model link's group orders, `World::model_posture`): above every form but the model's
//!   safe forms (runtime.rs keeps that arbitration);
//! - **a micro hold** (the micro layer's hold of a unit, `World::micro_holds`): above every form.
//!
//! The arbiter (runtime.rs): a claim takes a unit from an owner of a lower priority, never from one of an equal
//! priority under another tag; an order of a form that is not the owner (no form that claimed under the owner's tag)
//! and not of a higher priority is refused; a squad command does not move a unit a claim owns. A unit can be attached
//! to a group (counted with it, owned elsewhere): squads.rs keeps that relation.
//!
//! Nothing here runs unless the version opts in (`host.owners` 1 in its parameters).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};
use taclang::compile::Val;

/// How long a claim holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Until the next full think (or its `hold`), renewed by every claim.
    Claim,
    /// For the unit's life (a class's own logic).
    Life,
    /// A grant of a parent to a child instance (`claims unit(U, as: T, to: K)`, an answer's units): held while its
    /// holder runs, no renewal needed (the runtime ends it with the holder).
    Grant,
}

/// The loop instance that holds a unit: a loop per element's instance (`inst`), or a loop `for self` (a unit freed back
/// to it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// The loop's index in the runtime's loops.
    pub li: usize,
    /// The instance of a loop per element; none: the loop `for self`.
    pub inst: Option<u32>,
    /// Its name in the trace (`strike[enemy 901]`, `army`).
    pub label: String,
    /// Its loop's name, and its key as the trace shows it (null for a loop `for self`).
    pub loop_name: String,
    pub key: Value,
}

impl Holder {
    /// The holder's fields on a handover line: `loop`, `key` and `id` of an instance of a loop per element; a loop `for
    /// self` adds none (its name is in the owner's text).
    fn mark(&self, v: &mut Value) {
        if let Some(id) = self.inst {
            v["loop"] = json!(self.loop_name);
            v["key"] = self.key.clone();
            v["id"] = json!(id);
        }
    }
}

/// How a claiming or ordering form stands to a unit's holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rel {
    /// A form of the holder itself.
    Same,
    /// A form of one of the holder's ancestors (the parent's pool: it takes back at any priority).
    Ancestor,
    /// Any other form.
    Other,
}

/// A claiming or ordering form as the holder policies see it: its name, its loop's index (none: a reaction, a loose
/// form), whether it is of the micro layer, whether its loop or an ancestor has `rescues`.
#[derive(Debug, Clone, Copy)]
pub struct Claimant<'a> {
    pub form: &'a str,
    pub li: Option<usize>,
    pub micro: bool,
    pub rescuing: bool,
}

/// A task's policy as its member's holder (from `Tasks`): its `yields` (loop indices), its `lends N [share]` (N in
/// thousandths), and its loans out this far (units, their cost in thousandths) with its own value (its finished
/// members' cost, thousandths).
#[derive(Debug, Clone, Copy)]
pub struct HolderPolicy<'a> {
    pub yields: &'a crate::tasks::Yields,
    /// The rules and goals its `yields to` / `only to` names (by form name).
    pub forms: &'a [String],
    pub lends: Option<(i64, bool)>,
    pub lent_n: i64,
    pub lent_cost: i64,
    pub value: i64,
    /// The unit's own cost (a share's loan adds it).
    pub unit_cost: i64,
    /// A loop its `yields ... T(X) ... when C` names whose condition does not hold for this unit and claimant: not
    /// named this time (none: no such loop, or C holds).
    pub denied: Option<usize>,
    /// Its `yields never to`: the loops (indices) and the rules and goals (names) refused.
    pub never: &'a [usize],
    pub never_forms: &'a [String],
}

/// What a holder's policy says to a claim or an order on its member (the cases: `Owners::policy`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    /// No policy decides (cases 1 to 3 and 8): the usual rule (`may_claim_by`, `refuses_by`).
    Default,
    /// It takes the unit at any priority: `rescues` (case 4) or `yields to` (case 5).
    Take(&'static str),
    /// A loan under the holder's `lends` (case 7): a take.
    Loan,
    /// Refused (cases 6 and 7), with why.
    Refuse(String),
}

/// A claim's owner of one unit.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub kind: Kind,
    /// The claim's tag (an enum value of the texts), or `Val::None`: the claiming form is its own tag.
    pub tag: Val,
    /// The tag's name (or the form's).
    pub tag_name: String,
    /// The form that claimed it last.
    pub form: String,
    pub priority: u8,
    /// The second the owner took the unit.
    pub since: i64,
    /// The second the claim runs out (a later claim renews it).
    pub until: i64,
    /// The full think of the last claim.
    pub think: u64,
    /// The instance that holds the unit (none: every owner of a version without `host.handover`, and the claims of
    /// loops `for self`), and whether a parent gave it (a grant) or the instance claimed it.
    pub holder: Option<Holder>,
    pub granted: bool,
    /// A grant's granting form (the `to:` claim's or the answer's form; empty for any other owner): the only form that
    /// takes the grant back at any priority (a lower-priority rule of the parent loop must not take back units a
    /// higher-priority answer granted in the same think).
    pub granted_by: String,
    /// A soft member of a task (a `soft` tactic's allocation): the entry makes the unit the task's member, and nothing
    /// else sees it: `claim_of` skips it, so every owner read reads the unit as free, any claim takes it and any order
    /// passes. False for every other entry.
    pub soft: bool,
    /// A rescuing form's claim (its loop or an ancestor has `rescues`): while the entry lives, a claim or an order of a
    /// form that is not rescuing (nor of the micro layer) is refused at any priority, and no task's allocation is
    /// offered the unit; between rescues the priority rule decides.
    pub rescue: bool,
}

impl Owner {
    /// An owner the host makes itself: a firm grant to `holder` from the second `now` of the full think `think`, `by`
    /// whom it is granted.
    #[allow(clippy::too_many_arguments)]
    pub fn granted(
        tag: Val,
        tag_name: String,
        form: String,
        priority: u8,
        holder: Holder,
        by: impl Into<String>,
        now: i64,
        think: u64,
    ) -> Owner {
        Owner {
            kind: Kind::Grant,
            tag,
            tag_name,
            form,
            priority,
            since: now,
            until: now,
            think,
            holder: Some(holder),
            granted: true,
            granted_by: by.into(),
            soft: false,
            rescue: false,
        }
    }

    /// The owner as the trace names it: `claim TAG (FORM P2)`; with a holder `claim TAG (HOLDER FORM P2)` (a grant
    /// reads `claim` too: its tag is a claim's).
    pub fn describe(&self) -> String {
        let k = match self.kind {
            Kind::Claim | Kind::Grant => "claim",
            Kind::Life => "life",
        };
        match &self.holder {
            None => format!("{k} {} ({} P{})", self.tag_name, self.form, self.priority),
            Some(h) => format!(
                "{k} {} ({} {} P{})",
                self.tag_name, h.label, self.form, self.priority
            ),
        }
    }

    /// Is the claim still held at the second `now` and the full think `think`? A claim holds through the next full
    /// think, whatever its second, so that its form can renew it there. A grant holds while it is in the table: the
    /// runtime ends it with its holder.
    pub fn live(&self, now: i64, think: u64) -> bool {
        matches!(self.kind, Kind::Life | Kind::Grant)
            || now <= self.until
            || think <= self.think + 1
    }
}

/// The counts of a game (the trace's stats).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    /// Claims made on units no claim held (new owners), and renewals.
    pub claimed: u64,
    pub renewed: u64,
    /// Claims that took a unit from another owner.
    pub taken: u64,
    /// Claims refused (the unit held by an owner of the same or a higher priority).
    pub refused: u64,
    /// Orders and squad moves refused because another owner held the unit.
    pub orders_refused: u64,
    pub moves_refused: u64,
    /// Claims that ran out, and units freed from a group by a claim.
    pub lapsed: u64,
    pub released: u64,
    pub lines: u64,
}

/// The table.
#[derive(Debug, Default, Clone)]
pub struct Owners {
    /// The version opted in (`host.owners`).
    pub on: bool,
    /// The second and the full think the table was last brought up to date at (the queries read the claims as live
    /// then).
    pub now: i64,
    pub think: u64,
    /// The claims, by unit.
    pub of: BTreeMap<i64, Owner>,
    /// Per tag name, the forms that claimed under it (an order of such a form to a unit of that tag is the owner's).
    pub tag_forms: BTreeMap<String, BTreeSet<String>>,
    /// Per tag name, the highest priority among the forms whose `claims unit(..., as: TAG)` names it or the task
    /// whose members carry it (read from the texts at load; `free_for` compares with it).
    pub tag_prio: BTreeMap<String, u8>,
    /// A group mission's priority, by the mission's enum code (`host.group_prio_<mission>`).
    pub group_prio: BTreeMap<i64, u8>,
    /// The model orders and micro holds the last full think saw (their changes are handover lines).
    pub seen_model: BTreeSet<i64>,
    pub seen_micro: BTreeSet<i64>,
    /// This think's handover lines.
    pub lines: Vec<Value>,
    pub stats: Stats,
    /// The claims' version: raised whenever a claim is granted, lapses or the model and micro-hold sets change, so a
    /// versioned think cache re-evaluates only what read the claims.
    pub version: u64,
    /// The units a form of a holder's ancestor takes back in this think (the next `grant` of the unit writes "taken
    /// back by" the ancestor's name).
    pub take_back: BTreeMap<i64, String>,
    /// Per tag name, the forms whose `claims unit(..., as: TAG)` names it, in the texts' order (read at load beside
    /// `tag_prio`): a grant's child loop, an answer's tag.
    pub tag_claimers: BTreeMap<String, Vec<String>>,
    /// Each loop's parent (by index), for `held_by_child`.
    pub loop_parents: Vec<Option<usize>>,
    /// A soft task loop's `soft except L, ...`: its loop -> the loops in L (indices), for which `claim_of` reads its
    /// soft members as held while one of them decides (`ViewAs`). Empty: no text writes it.
    pub soft_except: BTreeMap<usize, Vec<usize>>,
}

thread_local! {
    /// The loop whose claim, order or allocation this thread decides (none elsewhere): a soft member of a task whose
    /// `soft except` names it reads as held (`Owners::claim_of`).
    static VIEWER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// While it lives, the owner reads of this thread are those of a claim, order or allocation of the loop it names
/// (`Owners::claim_of`); the thread's viewer before is back when it drops.
pub struct ViewAs(Option<usize>);

impl ViewAs {
    pub fn new(li: Option<usize>) -> ViewAs {
        ViewAs(VIEWER.with(|c| c.replace(li)))
    }
}

impl Drop for ViewAs {
    fn drop(&mut self) {
        VIEWER.with(|c| c.set(self.0));
    }
}

impl Owners {
    /// The live claim on a unit. A soft member's entry is none: the unit reads as free. But for a viewer (`ViewAs`) its
    /// task's `soft except` names: there the entry is the claim.
    pub fn claim_of(&self, unit: i64, now: i64, think: u64) -> Option<&Owner> {
        self.of
            .get(&unit)
            .filter(|o| (!o.soft || self.held_for_viewer(o)) && o.live(now, think))
    }

    /// Is the soft entry `o` held for this thread's viewer (its holder's `soft except` names it)?
    fn held_for_viewer(&self, o: &Owner) -> bool {
        if self.soft_except.is_empty() {
            return false;
        }
        let Some(v) = VIEWER.with(std::cell::Cell::get) else {
            return false;
        };
        o.holder
            .as_ref()
            .and_then(|h| self.soft_except.get(&h.li))
            .is_some_and(|l| l.contains(&v))
    }

    /// Is the form the claim's owner: it made the claim, or it claimed under the claim's tag before?
    pub fn owns(&self, o: &Owner, form: &str) -> bool {
        o.form == form
            || self
                .tag_forms
                .get(&o.tag_name)
                .is_some_and(|f| f.contains(form))
    }

    /// Why an order of `form` (priority `prio`) to `unit` is refused: another owner holds it at the same or a higher
    /// priority. `None`: it may order the unit. `rel` is the form's standing to the unit's holder: a granted unit takes
    /// orders only from forms of its holder, of the holder's ancestors, or of a strictly higher priority; every other
    /// owner (no holder, or the instance's own claim) by the plain claim rule.
    pub fn refuses_by(
        &self,
        unit: i64,
        form: &str,
        prio: u8,
        now: i64,
        think: u64,
        rel: &dyn Fn(&Holder) -> Rel,
    ) -> Option<String> {
        let o = self.claim_of(unit, now, think)?;
        if let Some(h) = o.holder.as_ref().filter(|_| o.granted) {
            // of an ancestor's forms only the granting one orders it at any priority; every other form needs a strictly
            // higher priority
            return match rel(h) {
                Rel::Same => None,
                Rel::Ancestor if o.granted_by == form => None,
                Rel::Other | Rel::Ancestor if prio < o.priority => None,
                Rel::Other | Rel::Ancestor => {
                    Some(format!("unit {unit} granted to {} (owner)", h.label))
                }
            };
        }
        if self.owns(o, form) || prio < o.priority {
            return None;
        }
        Some(format!("unit {unit} claimed by {} (owner)", o.describe()))
    }

    /// May a claim of `form` (priority `prio`) under `tag_name` take `unit`? `Ok(None)`: no claim held it, or the
    /// tag's own; `Ok(Some(o))`: it takes it from `o`; `Err`: refused. `rel` is the claiming form's standing to the
    /// unit's holder:
    /// - a form of the holder renews (its own tag) or retags it;
    /// - the form that granted it (`granted_by`) takes it back at any priority;
    /// - any other form, an ancestor's included, on a granted unit: the priority rule as for claims (the tag is no
    ///   shortcut);
    /// - any other form, on the instance's own claim: the plain claim rule.
    #[allow(clippy::too_many_arguments)]
    pub fn may_claim_by(
        &self,
        unit: i64,
        tag_name: &str,
        form: &str,
        prio: u8,
        now: i64,
        think: u64,
        rel: &dyn Fn(&Holder) -> Rel,
    ) -> Result<Option<Owner>, String> {
        let Some(o) = self.claim_of(unit, now, think) else {
            return Ok(None);
        };
        if let Some(h) = &o.holder {
            match rel(h) {
                Rel::Same if o.tag_name == tag_name => return Ok(None),
                Rel::Same => return Ok(Some(o.clone())),
                // (an instance's own claim, granted = false, keeps the plain claim rule against its ancestors too: the
                // take-back applies to grants, not to own claims) only the granting form takes a grant back at any
                // priority; every other form of an ancestor needs the grant's priority, as any other form
                Rel::Ancestor if o.granted && o.granted_by == form => return Ok(Some(o.clone())),
                Rel::Other | Rel::Ancestor if o.granted => {
                    if prio < o.priority {
                        return Ok(Some(o.clone()));
                    }
                    return Err(format!("unit {unit} granted to {} (owner)", h.label));
                }
                Rel::Other | Rel::Ancestor => {}
            }
        }
        if o.tag_name == tag_name || (o.tag_name == o.form && o.form == form) {
            return Ok(None);
        }
        if prio < o.priority {
            return Ok(Some(o.clone()));
        }
        Err(format!("unit {unit} claimed by {} (owner)", o.describe()))
    }

    /// A task's policy on a claim (`order` false) or an order (`order` true) of the claimant `c` (priority `prio`)
    /// reaching `unit`, before the usual rule. `pol`: the policy of the unit's holder where that holder is a task
    /// (none: no policy, case 8). The cases in order, the first that applies:
    /// 2. a form of the holder itself, 3. the ancestor's form that granted it: the usual rule (`Default`);
    /// 4. a form of the micro layer or of a rescuing loop: `Take("rescues")`;
    /// 5. `yields to` / `only to` naming the claimant's loop: `Take("yields to")`;
    /// 6. `yields never`, or `only to` not naming it: refused (`protected by`);
    /// 7. `lends N [share]`: a claim of a strictly higher priority is a `Loan` while the loans stay within N (or the
    ///    share of the task's value), else refused (`lent out`); an order without the claim is refused;
    /// 8. else the usual rule (`Default`). (Case 1, a model order or a micro hold, the runtime keeps before.)
    #[allow(clippy::too_many_arguments)]
    pub fn policy(
        &self,
        unit: i64,
        c: Claimant,
        prio: u8,
        now: i64,
        think: u64,
        rel: &dyn Fn(&Holder) -> Rel,
        pol: Option<HolderPolicy>,
        order: bool,
    ) -> Policy {
        use crate::tasks::Yields;
        let Some(pol) = pol else {
            return Policy::Default;
        };
        let Some(o) = self.claim_of(unit, now, think) else {
            return Policy::Default;
        };
        let Some(h) = o.holder.as_ref() else {
            return Policy::Default;
        };
        match rel(h) {
            Rel::Same => return Policy::Default,
            Rel::Ancestor if o.granted && o.granted_by == c.form => return Policy::Default,
            _ => {}
        }
        if c.micro || c.rescuing {
            return Policy::Take("rescues");
        }
        // `yields never to` naming the claimant's loop, or its rule or goal: refused at any priority (before `yields
        // to`, which the checker refuses to name it too)
        if c.li.is_some_and(|l| pol.never.contains(&l))
            || pol.never_forms.iter().any(|f| f == c.form)
        {
            return Policy::Refuse(format!(
                "unit {unit} protected by {} (yields never to)",
                h.label
            ));
        }
        // `yields to` / `only to` names loops, or rules and goals by name
        match pol.yields {
            Yields::To(ls) | Yields::Only(ls)
                if c.li
                    .is_some_and(|l| ls.contains(&l) && pol.denied != Some(l))
                    || pol.forms.iter().any(|f| f == c.form) =>
            {
                return Policy::Take("yields to")
            }
            Yields::Never => {
                return Policy::Refuse(format!(
                    "unit {unit} protected by {} (yields never)",
                    h.label
                ))
            }
            Yields::Only(_) => {
                return Policy::Refuse(format!(
                    "unit {unit} protected by {} (yields only to)",
                    h.label
                ))
            }
            _ => {}
        }
        if let Some((n, share)) = pol.lends {
            if order {
                return Policy::Refuse(format!(
                    "unit {unit} protected by {} (lends to a claim only)",
                    h.label
                ));
            }
            if prio < o.priority {
                let room = if share {
                    (pol.lent_cost + pol.unit_cost) * 1000 <= n * (pol.value + pol.lent_cost)
                } else {
                    (pol.lent_n + 1) * 1000 <= n
                };
                if room {
                    return Policy::Loan;
                }
                let (had, of) = if share {
                    (
                        taclang::outcome::milli_text(pol.lent_cost),
                        format!("{} share", taclang::outcome::milli_text(n)),
                    )
                } else {
                    (pol.lent_n.to_string(), taclang::outcome::milli_text(n))
                };
                return Policy::Refuse(format!(
                    "unit {unit} of {} lent out ({had} of {of})",
                    h.label
                ));
            }
        }
        Policy::Default
    }

    /// Records a claim granted (a new owner, a renewal, or a unit taken from `prev`), with its handover line.
    pub fn grant(&mut self, unit: i64, mut owner: Owner, prev: Option<Owner>, frame: i64) {
        self.version += 1;
        self.tag_forms
            .entry(owner.tag_name.clone())
            .or_default()
            .insert(owner.form.clone());
        // a soft member's entry is held only for its own task (whose claim makes it firm)
        let held = self
            .of
            .get(&unit)
            .filter(|o| o.tag_name == owner.tag_name && o.live(owner.since, owner.think))
            .filter(|o| !o.soft || o.holder == owner.holder)
            .cloned();
        if let Some(h) = held {
            // A renewal: the owner keeps its start; the claim runs to the later end.
            owner.since = h.since;
            owner.until = owner.until.max(h.until);
            if h.kind == Kind::Life {
                owner.kind = Kind::Life;
            }
            // a grant its holder claims again stays a grant
            if h.kind == Kind::Grant && h.holder == owner.holder {
                owner.kind = Kind::Grant;
                owner.granted = true;
                owner.priority = owner.priority.min(h.priority);
                owner.granted_by = h.granted_by.clone();
            }
            self.stats.renewed += 1;
            self.of.insert(unit, owner);
            return;
        }
        let back = self.take_back.remove(&unit);
        // a soft member's entry (`claim_of` reads it as free, so no `prev`) is the line's `from`
        let soft = prev
            .is_none()
            .then(|| self.of.get(&unit).filter(|o| o.soft).cloned())
            .flatten();
        let (from, why) = match &prev {
            Some(p) if back.is_some() => {
                self.stats.taken += 1;
                (
                    p.describe(),
                    format!("taken back by {}", back.unwrap_or_default()),
                )
            }
            // a rescue takes a unit from any owner but a rescue: no priority decided it
            Some(p) if owner.rescue && !p.rescue => {
                self.stats.taken += 1;
                (p.describe(), format!("taken by {} (rescues)", owner.form))
            }
            Some(p) => {
                self.stats.taken += 1;
                (
                    p.describe(),
                    format!("priority P{} over P{}", owner.priority, p.priority),
                )
            }
            None => match &soft {
                // (as the allocation's take of a soft member, tasks_alloc.rs: a take)
                Some(s) => {
                    self.stats.taken += 1;
                    (s.describe(), format!("taken by {} (soft)", owner.form))
                }
                None => {
                    self.stats.claimed += 1;
                    ("free".to_string(), "claimed".to_string())
                }
            },
        };
        self.line(frame, owner.since, unit, &from, &owner.describe(), &why);
        self.mark_last(Some(&owner), prev.as_ref().or(soft.as_ref()));
        self.of.insert(unit, owner);
    }

    /// The last handover line's holder fields: the new owner's holder (`loop`, `key`, `id`), `granted` for a grant, and
    /// `from_id` where an instance held the unit before. Owners without holders add nothing.
    pub fn mark_last(&mut self, new: Option<&Owner>, old: Option<&Owner>) {
        let Some(v) = self.lines.last_mut() else {
            return;
        };
        if let Some(o) = new {
            if let Some(h) = &o.holder {
                h.mark(v);
                if o.granted && h.inst.is_some() {
                    v["granted"] = json!(true);
                }
            }
        }
        if let Some(id) = old.and_then(|o| o.holder.as_ref()).and_then(|h| h.inst) {
            v["from_id"] = json!(id);
        }
    }

    /// The end of a holder: each unit it holds (`holder` is the instance) goes back to `parent` (an `abort ... frees`),
    /// lapses (a grant, else), or keeps its claim (an own claim, else). Returns the units with where each went
    /// (`parent`, `free`, `kept`). `who`: the instance's name, `why`: the line's reason.
    #[allow(clippy::too_many_arguments)]
    pub fn end_holder(
        &mut self,
        inst: u32,
        parent: Option<Holder>,
        frees: bool,
        who: &str,
        why: &str,
        now: i64,
        think: u64,
        frame: i64,
    ) -> Vec<(i64, &'static str)> {
        let held: Vec<i64> = self
            .of
            .iter()
            .filter(|(_, o)| o.holder.as_ref().is_some_and(|h| h.inst == Some(inst)))
            .map(|(u, _)| *u)
            .collect();
        let mut out = Vec::new();
        for u in held {
            let o = self.of[&u].clone();
            match (&parent, frees) {
                (Some(p), true) => {
                    let mut back = o.clone();
                    back.holder = Some(p.clone());
                    // the parent's own pool, no longer a grant
                    back.granted = false;
                    back.granted_by = String::new();
                    // the parent's pool is no rescue's claim
                    back.rescue = false;
                    back.kind = Kind::Claim;
                    back.until = now;
                    back.think = think;
                    let why = format!("freed by {who}: {why}");
                    self.put(frame, now, u, back, Some(&o), &why);
                    out.push((u, "parent"));
                }
                _ if o.granted => {
                    self.stats.lapsed += 1;
                    self.take_off(frame, now, u, &format!("lapsed: {who} ended"));
                    out.push((u, "free"));
                }
                _ => {
                    self.version += 1;
                    out.push((u, "kept"));
                }
            }
        }
        out
    }

    /// Counts a unit taken from an owner, else one claimed from free.
    pub fn count_take(&mut self, taken: bool) {
        if taken {
            self.stats.taken += 1;
        } else {
            self.stats.claimed += 1;
        }
    }

    /// A unit gets a new owner (`old`: the one it had): the handover line, the entry, the version.
    pub fn put(
        &mut self,
        frame: i64,
        now: i64,
        unit: i64,
        owner: Owner,
        old: Option<&Owner>,
        why: &str,
    ) {
        let from = old.map_or_else(|| "free".to_string(), Owner::describe);
        self.line(frame, now, unit, &from, &owner.describe(), why);
        self.mark_last(Some(&owner), old);
        self.of.insert(unit, owner);
        self.version += 1;
    }

    /// A unit leaves the table and is free: the handover line, the version. Returns the owner it had.
    pub fn take_off(&mut self, frame: i64, now: i64, unit: i64, why: &str) -> Option<Owner> {
        let old = self.of.remove(&unit)?;
        self.version += 1;
        self.line(frame, now, unit, &old.describe(), "free", why);
        self.mark_last(None, Some(&old));
        Some(old)
    }

    /// A handover line.
    pub fn line(&mut self, frame: i64, now: i64, unit: i64, from: &str, to: &str, why: &str) {
        self.stats.lines += 1;
        self.lines.push(
            json!({"t": "handover", "frame": frame, "now": now, "unit": unit,
                               "from": from, "to": to, "why": why}),
        );
    }

    /// At a full think's start: the claims that ran out and those of units no longer ours end. Returns the units no
    /// longer ours it removed, with their owners (a task's member that died: the task's `leave ... died` comes from
    /// this one place; the table writes no line for them).
    pub fn expire(
        &mut self,
        now: i64,
        think: u64,
        frame: i64,
        ours: impl Fn(i64) -> bool,
    ) -> Vec<(i64, Owner)> {
        let ended: Vec<(i64, Owner)> = self
            .of
            .iter()
            .filter(|(u, o)| !ours(**u) || !o.live(now, think))
            .map(|(u, o)| (*u, o.clone()))
            .collect();
        if !ended.is_empty() {
            self.version += 1;
        }
        let mut gone = Vec::new();
        for (u, o) in ended {
            self.of.remove(&u);
            if ours(u) {
                self.stats.lapsed += 1;
                self.line(frame, now, u, &o.describe(), "free", "lapsed");
                self.mark_last(None, Some(&o));
            } else {
                gone.push((u, o));
            }
        }
        gone
    }

    /// At a full think's start, before `expire`: a rescue's live claim (`Owner::rescue`, a `Kind::Claim`) on a unit a
    /// micro hold holds (`held`) is held through this think as if its form had claimed it again (its `think` becomes
    /// this one; `since`, `until` stay): the rescuing form cannot renew it while the micro holds the unit (a claim on a
    /// micro-held unit is refused), and the micro passes it. After the hold's end the entry lives through the next full
    /// think, one renewal window, in which the rescue's claim renews it; unclaimed there, it lapses at the think after.
    /// No other entry changes: a task's member leaves at the hold (`tasks_pre`), a plain claim lapses as usual, a life
    /// claim and a grant never lapse. Returns how many entries it kept (no read changes: each was live and stays live,
    /// so the claims' version stays).
    pub fn keep_rescues(&mut self, held: &BTreeSet<i64>, now: i64, think: u64) -> usize {
        let mut n = 0;
        for (u, o) in self.of.iter_mut() {
            if o.rescue
                && o.kind == Kind::Claim
                && o.think < think
                && held.contains(u)
                && o.live(now, think)
            {
                o.think = think;
                n += 1;
            }
        }
        n
    }

    /// At a full think's start: the model's orders and the micro holds that began or ended since the last full think.
    pub fn sync_others(
        &mut self,
        model: BTreeSet<i64>,
        micro: BTreeSet<i64>,
        frame: i64,
        now: i64,
    ) {
        let (old_model, old_micro) = (
            std::mem::take(&mut self.seen_model),
            std::mem::take(&mut self.seen_micro),
        );
        if old_model != model || old_micro != micro {
            self.version += 1;
        }
        for (old, new, who) in [
            (&old_model, &model, "model order"),
            (&old_micro, &micro, "micro hold"),
        ] {
            for &u in new.difference(old) {
                let from = self.of.get(&u).map_or("free".to_string(), Owner::describe);
                self.line(frame, now, u, &from, who, "above every form");
            }
            for &u in old.difference(new) {
                let to = self.of.get(&u).map_or("free".to_string(), Owner::describe);
                self.line(frame, now, u, who, &to, "ended");
            }
        }
        self.seen_model = model;
        self.seen_micro = micro;
    }

    /// The trace's stats.
    pub fn stats_json(&self) -> Value {
        let s = &self.stats;
        json!({"claimed": s.claimed, "renewed": s.renewed, "taken": s.taken, "refused": s.refused,
               "orders_refused": s.orders_refused, "moves_refused": s.moves_refused, "lapsed": s.lapsed,
               "released": s.released, "lines": s.lines, "held": self.of.len()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `refuses_by` and `may_claim_by` of a form of no holder's loop or ancestor
    fn refuses(
        o: &Owners,
        unit: i64,
        form: &str,
        prio: u8,
        now: i64,
        think: u64,
    ) -> Option<String> {
        o.refuses_by(unit, form, prio, now, think, &|_| Rel::Other)
    }

    fn may_claim(
        o: &Owners,
        unit: i64,
        tag_name: &str,
        form: &str,
        prio: u8,
        now: i64,
        think: u64,
    ) -> Result<Option<Owner>, String> {
        o.may_claim_by(unit, tag_name, form, prio, now, think, &|_| Rel::Other)
    }

    fn claim(tag: &str, form: &str, prio: u8, now: i64, think: u64) -> Owner {
        Owner {
            kind: Kind::Claim,
            tag: Val::None,
            tag_name: tag.into(),
            form: form.into(),
            priority: prio,
            since: now,
            until: now + 1,
            think,
            holder: None,
            granted: false,
            granted_by: String::new(),
            soft: false,
            rescue: false,
        }
    }

    #[test]
    fn a_higher_priority_takes_a_unit_an_equal_one_does_not_and_the_owner_orders_it() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        o.grant(7, claim("reserve", "hold", 2, 10, 10), None, 300);
        assert_eq!(may_claim(&o, 7, "reserve", "hold", 2, 11, 11), Ok(None));
        assert!(may_claim(&o, 7, "push", "go", 2, 11, 11).is_err());
        let prev = may_claim(&o, 7, "press", "pr", 0, 11, 11).unwrap();
        assert_eq!(prev.as_ref().map(|p| p.tag_name.as_str()), Some("reserve"));
        // the owner's forms order it; an equal or lower form does not; a higher one does
        assert_eq!(refuses(&o, 7, "hold", 2, 11, 11), None);
        assert!(refuses(&o, 7, "gather", 2, 11, 11).is_some());
        assert_eq!(refuses(&o, 7, "press", 0, 11, 11), None);
        o.grant(7, claim("press", "pr", 0, 11, 11), prev, 330);
        assert_eq!(o.of[&7].tag_name, "press");
        assert_eq!(o.stats.taken, 1);
        assert_eq!(o.lines.len(), 2);
        assert_eq!(o.lines[1]["from"], "claim reserve (hold P2)");
        // not renewed: it runs out after the next full think
        o.expire(12, 12, 360, |_| true);
        assert!(o.of.contains_key(&7));
        o.expire(14, 13, 420, |_| true);
        assert!(!o.of.contains_key(&7));
        assert_eq!(o.lines.last().unwrap()["why"], "lapsed");
    }

    // A rescue's claim on a micro-held unit is held through the hold and one full think after it, then lapses unless
    // renewed; a plain claim under the same hold lapses as usual, and a rescue's claim that had run out before the
    // hold's think is not brought back. (Without `keep_rescues` the rescue's claim would lapse with the plain one;
    // `tasks_rescue_tests::a_rescues_claim_outlives_a_micro_hold` shows it in a run.)
    #[test]
    fn a_rescues_claim_outlives_a_micro_hold_and_one_think_after_it() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        let rescue = |c: Owner| Owner { rescue: true, ..c };
        o.grant(1, rescue(claim("safe", "s_go", 1, 10, 10)), None, 300);
        o.grant(2, claim("hold", "h_go", 1, 10, 10), None, 300);
        o.grant(4, rescue(claim("safe", "s_go", 1, 5, 5)), None, 150);
        let held: BTreeSet<i64> = [1, 2, 4].into_iter().collect();
        // think 11: the rescue's live claim is kept; the one that ran out (think 5) is not brought back
        assert_eq!(o.keep_rescues(&held, 11, 11), 1);
        o.expire(11, 11, 330, |_| true);
        assert!(o.of.contains_key(&1) && o.of.contains_key(&2) && !o.of.contains_key(&4));
        // think 12: the plain claim lapses, the rescue's stays
        assert_eq!(o.keep_rescues(&held, 12, 12), 1);
        o.expire(12, 12, 360, |_| true);
        assert!(o.of.contains_key(&1) && !o.of.contains_key(&2));
        assert_eq!(
            (o.of[&1].since, o.of[&1].until),
            (10, 11),
            "since and until stay"
        );
        // the hold ended: the entry lives through think 13 (its renewal window), then lapses unclaimed
        let none = BTreeSet::new();
        assert_eq!(o.keep_rescues(&none, 13, 13), 0);
        o.expire(13, 13, 390, |_| true);
        assert!(o.of.contains_key(&1));
        o.expire(14, 14, 420, |_| true);
        assert!(!o.of.contains_key(&1));
        assert_eq!(o.lines.last().unwrap()["why"], "lapsed");
    }

    // The arbiter with holders.
    fn held(inst: u32, granted: bool, prio: u8) -> Owner {
        let mut o = claim("z_strike", "army_grant", prio, 10, 10);
        o.holder = Some(Holder {
            li: 2,
            inst: Some(inst),
            label: format!("strike[{inst}]"),
            loop_name: "strike".into(),
            key: json!(inst),
        });
        o.granted = granted;
        if granted {
            o.kind = Kind::Grant;
            o.granted_by = "army_grant".into();
        }
        o
    }

    #[test]
    fn a_granted_unit_is_its_holders_its_granting_forms_and_a_higher_prioritys() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        o.grant(7, held(3, true, 2), None, 300);
        let (same, anc, other) = (
            |_: &Holder| Rel::Same,
            |_: &Holder| Rel::Ancestor,
            |_: &Holder| Rel::Other,
        );
        // claims: the holder renews; the granting form (`army_grant`) takes it back at any priority; any other form, an
        // ancestor's too, only by the priority rule
        assert_eq!(
            o.may_claim_by(7, "z_strike", "go", 3, 11, 11, &same),
            Ok(None)
        );
        assert!(o
            .may_claim_by(7, "z_back", "army_grant", 4, 11, 11, &anc)
            .unwrap()
            .is_some());
        let e = o
            .may_claim_by(7, "z_back", "back", 4, 11, 11, &anc)
            .unwrap_err();
        assert_eq!(e, "unit 7 granted to strike[3] (owner)");
        assert!(o
            .may_claim_by(7, "z_back", "back", 1, 11, 11, &anc)
            .unwrap()
            .is_some());
        let e = o
            .may_claim_by(7, "z_strike", "x", 2, 11, 11, &other)
            .unwrap_err();
        assert_eq!(e, "unit 7 granted to strike[3] (owner)");
        assert!(o
            .may_claim_by(7, "z_p", "p", 1, 11, 11, &other)
            .unwrap()
            .is_some());
        // orders likewise
        assert_eq!(o.refuses_by(7, "go", 4, 11, 11, &same), None);
        assert_eq!(o.refuses_by(7, "army_grant", 4, 11, 11, &anc), None);
        assert!(o.refuses_by(7, "back", 4, 11, 11, &anc).is_some());
        assert_eq!(o.refuses_by(7, "back", 1, 11, 11, &anc), None);
        assert!(o.refuses_by(7, "army_grant", 2, 11, 11, &other).is_some());
        assert_eq!(o.refuses_by(7, "p", 1, 11, 11, &other), None);
        // a grant runs out with its holder only, never by time
        o.expire(500, 500, 15000, |_| true);
        assert!(o.of.contains_key(&7));
        // the line names the holder
        assert_eq!(o.lines[0]["to"], "claim z_strike (strike[3] army_grant P2)");
        assert_eq!(o.lines[0]["granted"], true);
        assert_eq!(o.lines[0]["id"], 3);
    }

    #[test]
    fn an_instances_own_claim_moves_with_its_tag() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        o.grant(7, held(3, false, 1), None, 300);
        // another instance's form under the same tag: a renewal (the holder moves)
        assert_eq!(
            o.may_claim_by(7, "z_strike", "x", 1, 11, 11, &|_| Rel::Other),
            Ok(None)
        );
        // another tag at the same priority: refused
        assert!(o
            .may_claim_by(7, "z_other", "y", 1, 11, 11, &|_| Rel::Other)
            .is_err());
        // orders: the forms that claimed under the tag
        assert_eq!(
            o.refuses_by(7, "army_grant", 3, 11, 11, &|_| Rel::Other),
            None
        );
        assert!(o
            .refuses_by(7, "other", 3, 11, 11, &|_| Rel::Other)
            .is_some());
    }

    #[test]
    fn an_end_frees_to_the_parent_lapses_grants_and_keeps_own_claims() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        o.grant(7, held(3, true, 2), None, 300);
        o.grant(8, held(3, false, 1), None, 300);
        let parent = Holder {
            li: 1,
            inst: None,
            label: "army".into(),
            loop_name: "army".into(),
            key: Value::Null,
        };
        let out = o.end_holder(
            3,
            Some(parent.clone()),
            false,
            "strike[3]",
            "end",
            20,
            20,
            600,
        );
        assert_eq!(out, vec![(7, "free"), (8, "kept")]);
        assert!(!o.of.contains_key(&7));
        assert_eq!(o.lines.last().unwrap()["why"], "lapsed: strike[3] ended");
        assert_eq!(o.lines.last().unwrap()["from_id"], 3);
        let out = o.end_holder(
            3,
            Some(parent),
            true,
            "strike[3]",
            "abort (line 9)",
            21,
            21,
            630,
        );
        assert_eq!(out, vec![(8, "parent")]);
        assert_eq!(o.of[&8].describe(), "claim z_strike (army army_grant P1)");
        assert_eq!(
            o.lines.last().unwrap()["why"],
            "freed by strike[3]: abort (line 9)"
        );
        // the parent's pool through the next full think, then it lapses
        o.expire(22, 22, 660, |_| true);
        assert!(o.of.contains_key(&8));
        o.expire(23, 23, 690, |_| true);
        assert!(!o.of.contains_key(&8));
    }

    #[test]
    fn a_life_claim_never_runs_out_and_a_renewal_keeps_its_start() {
        let mut o = Owners::default();
        let mut l = claim("fire_support", "fs", 1, 5, 5);
        l.kind = Kind::Life;
        o.grant(3, l, None, 150);
        o.grant(3, claim("fire_support", "fs", 1, 9, 9), None, 270);
        assert_eq!(o.of[&3].since, 5);
        assert_eq!(o.of[&3].kind, Kind::Life);
        o.expire(500, 500, 15000, |_| true);
        assert!(o.of.contains_key(&3));
        o.expire(501, 501, 15030, |u| u != 3);
        assert!(o.of.is_empty());
    }

    // A task's policy: the member 7 of the task instance 3 (loop 2), held at `prio`, against a claimant of loop 9.
    fn task_member(prio: u8) -> Owners {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        let mut m = held(3, true, prio);
        m.tag_name = "task_member".into();
        o.grant(7, m, None, 300);
        o
    }

    fn claimant(form: &str) -> Claimant<'_> {
        Claimant {
            form,
            li: Some(9),
            micro: false,
            rescuing: false,
        }
    }

    fn holder_policy(
        yields: &crate::tasks::Yields,
        lends: Option<(i64, bool)>,
        lent_n: i64,
    ) -> HolderPolicy<'_> {
        HolderPolicy {
            yields,
            forms: &[],
            lends,
            lent_n,
            lent_cost: lent_n * 54_000,
            value: 108_000,
            unit_cost: 54_000,
            denied: None,
            never: &[],
            never_forms: &[],
        }
    }

    /// The policy on a claim of `c` at `prio` on the member 7 (the claimant the holder itself where `same`).
    fn ask(o: &Owners, c: Claimant, prio: u8, same: bool, hp: Option<HolderPolicy>) -> Policy {
        let rel = move |_: &Holder| if same { Rel::Same } else { Rel::Other };
        o.policy(7, c, prio, 11, 11, &rel, hp, false)
    }

    #[test]
    fn yields_never_refuses_a_p0_claim() {
        use crate::tasks::Yields;
        let o = task_member(2);
        let never = || Some(holder_policy(&Yields::Never, None, 0));
        match ask(&o, claimant("strong"), 0, false, never()) {
            Policy::Refuse(w) => assert!(w.contains("protected by strike[3]"), "{w}"),
            other => panic!("refused, not {other:?}"),
        }
        // the holder's own forms and no policy at all: the usual rule
        assert_eq!(ask(&o, claimant("own"), 0, true, never()), Policy::Default);
        assert_eq!(ask(&o, claimant("strong"), 0, false, None), Policy::Default);
    }

    #[test]
    fn yields_to_takes_at_any_priority() {
        use crate::tasks::Yields;
        let o = task_member(1);
        let to = Yields::To(vec![9]);
        let hp = || Some(holder_policy(&to, None, 0));
        let p = ask(&o, claimant("weak"), 3, false, hp());
        assert_eq!(p, Policy::Take("yields to"));
        // a loop it does not name: the priority rule (P3 does not take a P1 member)
        let mut other = claimant("weak");
        other.li = Some(8);
        let p = ask(&o, other, 3, false, hp());
        assert_eq!(p, Policy::Default);
        assert!(o
            .may_claim_by(7, "weak", "weak", 3, 11, 11, &|_| Rel::Other)
            .is_err());
    }

    #[test]
    fn lends_counts_its_loans() {
        use crate::tasks::Yields;
        let o = task_member(2);
        let lends = Some((1000, false));
        let lent = |n: i64| Some(holder_policy(&Yields::Default, lends, n));
        assert_eq!(ask(&o, claimant("borrow"), 1, false, lent(0)), Policy::Loan);
        match ask(&o, claimant("borrow"), 1, false, lent(1)) {
            Policy::Refuse(w) => assert!(w.contains("lent out (1 of 1)"), "{w}"),
            other => panic!("refused, not {other:?}"),
        }
        // an equal priority borrows nothing: the usual rule
        let equal = ask(&o, claimant("borrow"), 2, false, lent(0));
        assert_eq!(equal, Policy::Default);
    }

    // A claim that takes a soft task member (which `claim_of` reads as free, so the runtime passes no `prev`) logs the
    // member as the line's `from`: each handover's `from` is the previous line's `to`, as on the allocation path's line
    // for the same take (`tasks_alloc.rs`: the soft entry is `from`, counted as taken).
    #[test]
    fn a_claim_that_takes_a_soft_member_logs_the_member_as_its_from() {
        let mut o = Owners {
            on: true,
            ..Default::default()
        };
        let mut m = held(5, true, 4);
        m.tag_name = "task_member".into();
        m.form = "m_squad_new".into();
        m.soft = true;
        if let Some(h) = m.holder.as_mut() {
            h.label = "gather_squad[squad 5]".into();
        }
        o.grant(7, m, None, 300);
        let member = "claim task_member (gather_squad[squad 5] m_squad_new P4)";
        assert_eq!(o.lines[0]["to"], member);
        assert!(
            o.claim_of(7, 11, 11).is_none(),
            "a soft member reads as free"
        );
        o.grant(7, claim("own_spl", "spl_go", 0, 11, 11), None, 330);
        let line = o.lines.last().unwrap();
        assert_eq!(line["from"], member);
        assert_eq!(line["to"], "claim own_spl (spl_go P0)");
        assert_eq!(line["why"], "taken by spl_go (soft)");
        assert_eq!(line["from_id"], 5);
        assert_eq!((o.stats.claimed, o.stats.taken), (1, 1));
        assert_eq!(o.of[&7].tag_name, "own_spl");
        assert!(!o.of[&7].soft);
        // a claim on a free unit: from `free`
        o.grant(8, claim("own_spl", "spl_go", 0, 11, 11), None, 330);
        let line = o.lines.last().unwrap();
        assert_eq!(
            (&line["from"], &line["why"]),
            (&json!("free"), &json!("claimed"))
        );
    }
}
