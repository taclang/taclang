//! The loop tree as the texts declare it: the root `strategy` with its standard goals by mode, the `campaign`s and
//! `tactic`s it spawns, their cycles, the goals they serve, the events that wake them, the records they run and the
//! `continue while` that ends them. The binding's runtime maps these names onto its own loops and runs them; nothing
//! here knows a game.
//!
//! What the runtime reads of a loop form (`lower_loop`; anything else refuses the loop, with why, so a running text
//! never holds a line that does not run):
//! - `scope any`; `cycle` a parameter (`toy.level.think_s`, the level's cadence; the key is kept as written);
//! - `serves g, ...` (the parent goal is the first one the player's mode has); a strategy's `goals { g: w; ... }` with a
//!   scope word `w` (a mode, or `any`) and empty `weights`;
//! - `spawn K L for self` (one, a standing loop), `spawn K L for q(self)` (one per element of the set `q` names, keyed by
//!   it), `spawn K L(P, ...)` (one with the parent's parameters, keyed by the parent's key), `spawn K L for started`
//!   (one per key a form `start`s);
//! - on a tactic: `for`, `at least` and `cooldown` (its hold lines), `priority`, the task clauses
//!   (`grouped`, `yields`, `lends`, `pace`, `leaves when`, `together`) and the allocation clauses (`wants`, `give by`,
//!   `min`, `max`, `pick`, `inertia`, `switch margin`, `score`: the task's goal, `Program::task_wants`); on any loop
//!   `rescues`;
//! - `wakes on e, ...`, `runs r, ...` (`rest`: every record no other loop runs);
//! - empty `orient`, `decide` and `act` blocks (the forms the loop runs decide); an `observe` block with at most one
//!   `record` (the kinds whose vectors the loop keeps, every n thinks, within its window and maximum);
//! - in `assess` at most one `continue while C` (C a condition on the player; the root has none: it lives with its
//!   player, check 10), with its margin, trend and reports, and any `abort`, `change ... to plan` and `change ...
//!   propose { ... }` with their reports (`outcome::Outcomes`, a function of the loop's parameters).
//!
//! **The assessment**: the runtime runs Orient's metric procedure for a loop with a `record` at the start of its
//! cycle's orient (`situ::Plan`) and evaluates its outcomes where it evaluates `alive` (`outcome::evaluate`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use super::ast::*;
use super::binding::{time_unit_s, Binding, UNSPENT};
use super::check::{Class, Diag, Sev};
use super::compile::{self, fault, Func, HostTable, MILLI};
use super::outcome::Outcomes;
use super::spend::{Spend, Trigger};

/// How a spawn makes its children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnFor {
    /// `for self`: one, for the player (a standing loop, spawned with its parent).
    Once,
    /// `for q(self)`: one per element of the set `q` names, keyed by it (for example `fronts(self)`, a front each); the
    /// runtime syncs the set's elements.
    Each(String),
    /// `name(P, ...)`: one with the parent's parameters, keyed by the parent's key (a front's air cover).
    Params(Vec<String>),
    /// `for started`: one per key a form `start`s (`start T(K)`), keyed by it; no set.
    Started,
}

/// How a spawn line without arguments makes its children, from its `for` (`None`: no `for` the runtime reads). The
/// lowering and the tasks' checks (`tasks.rs`) read a spawn line through this one function.
pub fn spawn_for(for_: Option<&Expr>) -> Option<SpawnFor> {
    match for_ {
        Some(e) if e.is_word("self") => Some(SpawnFor::Once),
        Some(e) if e.is_word("started") => Some(SpawnFor::Started),
        Some(Expr::Call { name, args, .. }) if args.len() == 1 && args[0].e.is_word("self") => {
            Some(SpawnFor::Each(name.clone()))
        }
        _ => None,
    }
}

/// The names of the loops the root's spawns reach, the root's first (of two loops of one name, the first one's spawns).
fn reached_names<'a>(root: &'a Form, loops: &[&'a Form]) -> Vec<&'a str> {
    let mut reached: Vec<&str> = vec![root.name.as_str()];
    let mut i = 0;
    while i < reached.len() {
        if let Some(f) = loops.iter().find(|f| f.name == reached[i]) {
            for c in &f.clauses {
                if let C::Spawn { name, .. } = &c.c {
                    if !reached.contains(&name.as_str()) {
                        reached.push(name.as_str());
                    }
                }
            }
        }
        i += 1;
    }
    reached
}

/// The loops the root's spawns reach, in the order `tree` needs them: the root first, then the others as the texts have
/// them.
pub(crate) fn reach<'a>(root: &'a Form, loops: &[&'a Form]) -> Vec<&'a Form> {
    let reached = reached_names(root, loops);
    let others = loops
        .iter()
        .copied()
        .filter(|f| f.kind != FormKind::Strategy && reached.contains(&f.name.as_str()));
    std::iter::once(root).chain(others).collect()
}

/// One `spawn` line of a loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawn {
    pub name: String,
    pub how: SpawnFor,
    pub line: u32,
    /// `for q(self)`: the set lowered, a function the runtime calls (no arguments: `self` is the player) for the
    /// elements to key the children by. `None` for the other spawns, or where it does not lower (`set_error` says why).
    pub set: Option<SpawnSet>,
    pub set_error: Option<String>,
}

/// A keyed spawn's set, lowered (`Spawn::set`); two are equal where they come from the same line of the same loop.
#[derive(Clone)]
pub struct SpawnSet(pub Arc<Func>);

impl SpawnSet {
    /// The set's value this think (`Val::Set` where the text is right; the runtime refuses anything else).
    pub fn call(&self, h: &dyn compile::Host) -> Result<compile::Val, compile::Fault> {
        self.0.call(h, &[])
    }
}

impl fmt::Debug for SpawnSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpawnSet({} line {})", self.0.name, self.0.line)
    }
}

impl PartialEq for SpawnSet {
    fn eq(&self, o: &SpawnSet) -> bool {
        self.0.name == o.0.name && self.0.line == o.0.line
    }
}

impl Eq for SpawnSet {}

/// One loop form as the runtime reads it (see the module comment).
#[derive(Debug)]
pub struct TreeLoop {
    pub name: String,
    pub word: FormKind,
    /// Its typed parameters: (name, kind).
    pub params: Vec<(String, String)>,
    /// Its cycle's parameter key as written (`toy.level.think_s`).
    pub cycle: String,
    pub serves: Vec<String>,
    /// A strategy's standard goals in order: (goal, the scope word it holds in).
    pub goals: Vec<(String, String)>,
    /// Its children, in the text's order.
    pub spawns: Vec<Spawn>,
    /// The events whose reaction wakes it.
    pub wakes: Vec<String>,
    /// The records it runs (`rest`: the others).
    pub runs: Vec<String>,
    /// `continue while C`: it lives while C holds (`None`: while its parent does).
    pub alive: Option<Arc<Func>>,
    /// `record k, ... every n thinks keep d [max n]`.
    pub record: Option<RecordSpec>,
    /// Assess's structured outcomes besides the plain `continue while` (`None`: none).
    pub outcomes: Option<Arc<Outcomes>>,
    /// The root's spend thresholds, one per resource of the binding (`spend.rs`, check 70; empty for any other loop).
    pub spend: Vec<Spend>,
    /// A tactic's hold lines, functions of its parameters as `alive` is: `for D` (an instance ends `timeout` at D old),
    /// `at least D` (its `continue while` is not read before D old), `cooldown D` (a key whose instance ended rests D
    /// before a `start` of it begins one again). Read only on a started tactic.
    pub timeout: Option<Arc<Func>>,
    pub at_least: Option<Arc<Func>>,
    pub rest: Option<Arc<Func>>,
    /// Its `cooldown ... from start`: the rest counts from its last instance's start.
    pub rest_from_start: bool,
    /// A tactic's `priority` (`None`: none written; a member's owner priority).
    pub priority: Option<u8>,
    /// A tactic's `grouped`: a loop per element's instances hold their units as a group.
    pub grouped: bool,
    /// `rescues` (any loop): its forms, and those of the loops it spawns, pass every policy.
    pub rescues: bool,
    /// A tactic's `yields` (`Default`: none written).
    pub yields: TaskYields,
    /// A tactic's `lends N [share]`: N in thousandths, read once at load (parameters and literals only), and
    /// whether it is a share of the group's value.
    pub lends: Option<(i64, bool)>,
    /// A tactic's `pace N`, a function of its parameters (new members a think).
    pub pace: Option<Arc<Func>>,
    /// A tactic's `leaves when C`, a function of its parameters and then `U` (the member).
    pub leaves: Option<Arc<Func>>,
    /// A tactic's `together R [at E] [share S]`.
    pub together: Option<Together>,
    /// A tactic's `hands to T(K) [on W, ...]`.
    pub hands: Option<Hands>,
    /// A tactic's end action `ends stop [if C]`: `Some(None)` without a condition, `Some(Some(C))` with one (a function
    /// of the tactic's parameters and then `U`, the member).
    pub ends_stop: Option<Option<Arc<Func>>>,
    /// A tactic's `soft`: its `wants` takes free units only and holds them softly.
    pub soft: bool,
    /// A tactic's `takes free`: its `wants` takes no lower priority's unit.
    pub takes_free: bool,
    /// A tactic's `trims`: its `wants ... until C` shrinks to the need.
    pub trims: bool,
    /// A started tactic's `squad MISSION, ...`: the mission values' names (empty: no squad tactic).
    pub squad_missions: Vec<String>,
    /// A tactic's `wants ... as: TAG`: the tag of the members its allocation takes.
    pub member_tag: Option<String>,
    /// A tactic's `yields ... T(X) ... when C`: the names written with a key and C, a function of the tactic's
    /// parameters, then `U` (the member) and X (the taker's key).
    pub yield_when: Option<YieldCond>,
    /// A soft tactic's `soft except L, ...`: the loops whose claims, orders and allocation meet a soft member as a held
    /// member (empty: none written).
    pub soft_except: Vec<String>,
    /// A soft tactic's `soft ... until C`, a function of its parameters: while it holds (read at every allocation), the
    /// members are held under the tactic's policy.
    pub soft_until: Option<Arc<Func>>,
    /// A tactic's `yields never to L, ...`: the loops, rules and goals that never take a member.
    pub yields_never_to: Vec<String>,
    /// A form of the texts reads `task_left_s(U, T)` with this tactic as T: the host keeps, per unit, when it last left
    /// one of its instances (no reader: it keeps nothing).
    pub left_read: bool,
    pub line: u32,
}

/// A conditional yield: the loops it names with a key, and its condition. One per `when` of the clause: the first, and
/// the later ones in `more`.
#[derive(Debug, Clone)]
pub struct YieldCond {
    pub names: Vec<String>,
    pub cond: Arc<Func>,
    pub line: u32,
    pub more: Vec<YieldCond>,
}

impl YieldCond {
    /// Every group of the clause, the first one first.
    pub fn groups(&self) -> impl Iterator<Item = &YieldCond> {
        std::iter::once(self).chain(self.more.iter())
    }

    /// The group that names the loop `name` (none: no `when` governs it).
    pub fn of(&self, name: &str) -> Option<&YieldCond> {
        self.groups().find(|g| g.names.iter().any(|n| n == name))
    }
}

/// A tactic's `yields`: which loops may take a member.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TaskYields {
    /// No `yields`: the priority rule (and `lends`) decide.
    #[default]
    Default,
    /// `yields never`: no other loop takes a member (the micro layer and `rescues` still do).
    Never,
    /// `yields to L, ...`: these loops take at any priority, the others by the priority rule.
    To(Vec<String>),
    /// `yields only to L, ...`: only these loops take.
    Only(Vec<String>),
}

/// A tactic's `together R [at E] [share S] [until C]`, each a function of the tactic's parameters: the radius (a
/// distance), the gather point (none: the members' median place), the share of the members' value that must stand
/// within R of it (none: 1), and the condition that ends the gathering.
#[derive(Debug, Clone)]
pub struct Together {
    pub r: Arc<Func>,
    pub at: Option<Arc<Func>>,
    pub share: Option<Arc<Func>>,
    pub until: Option<Arc<Func>>,
    pub line: u32,
}

/// A tactic's `hands to T(K) [on W, ...]`: `key` a function of the tactic's parameters, `on` the outcomes it hands on
/// (the three words when none is written).
#[derive(Debug, Clone)]
pub struct Hands {
    pub to: String,
    pub key: Arc<Func>,
    pub on: Vec<String>,
    pub line: u32,
}

/// A loop's `record` as the runtime keeps it: the situation kinds by name, every how many of the loop's thinks, the
/// window in ticks (`None`: a parameter the lowering's data lacks, so by the maximum only), the maximum entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSpec {
    pub kinds: Vec<String>,
    pub every: u32,
    pub keep: Option<i64>,
    pub max: Option<usize>,
    pub line: u32,
}

/// The loop tree of a program: the root first, then every loop its spawns reach, in the texts' order.
#[derive(Debug)]
pub struct Tree {
    pub loops: Vec<TreeLoop>,
}

impl Tree {
    pub fn root(&self) -> &TreeLoop {
        &self.loops[0]
    }

    pub fn get(&self, name: &str) -> Option<&TreeLoop> {
        self.loops.iter().find(|l| l.name == name)
    }
}

/// One loop form as the runtime reads it; `Err`: why it does not run (see the module comment).
pub fn lower_loop(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<TreeLoop, String> {
    if !f.kind.is_loop() {
        return fault(f.line, format!("a {} form is no loop", f.kind.word()));
    }
    let mut l = TreeLoop::new(f);
    // A function of the tactic's parameters and then `extra` (`leaves when`'s `U`), lowered as `alive` is.
    let task_fn = |e: &Expr, extra: &[(&str, &str)]| tactic_func(f, b, t, params, e, extra);
    for cl in &f.clauses {
        match &cl.c {
            C::Scope(w) if w.iter().all(|x| x == "any") => {}
            C::Scope(_) => return fault(cl.line, "the runtime reads a loop's scope `any` only (the mode a loop runs in follows from the goals it serves)"),
            C::Cycle(Expr::Path { parts, .. }) => l.cycle = parts.join("."),
            C::Cycle(e) => return fault(e.line(), "the runtime reads a loop's cycle as a parameter (`section.level.key`, such as `toy.level.think_s`)"),
            C::Serves(v) => l.serves = v.clone(),
            C::Runs(v) => l.runs = v.clone(),
            C::Wakes(v) => l.wakes = v.clone(),
            C::Goals(items) => {
                for (g, e) in items {
                    match e {
                        Expr::Path { parts, unit: None, .. } if parts.len() == 1 => l.goals.push((g.clone(), parts[0].clone())),
                        e => return fault(e.line(), format!("the runtime reads the root goal `{g}`'s condition as a scope word (a mode, or `any`) only")),
                    }
                }
            }
            C::Weights(w) if w.is_empty() => {}
            C::Weights(_) => return fault(cl.line, "a strategy's value weights have no compiled form (the strategy layer reads them)"),
            C::Block(kw, items) if kw == "assess" => {
                lower_assess(f, b, t, params, items, cl.line, &mut l)?
            }
            // (A `report` is a declaration: what an `inform` carries up.)
            C::Block(kw, items) if kw == "observe" && items.iter().any(|i| matches!(i, LoopItem::Record { .. })) && items.iter().all(|i| matches!(i, LoopItem::Record { .. }) || matches!(i, LoopItem::Memory { kw, .. } if kw == "report")) => {
                l.record = Some(record_spec(b, t, params, items, cl.line)?);
            }
            C::Block(_, items) if items.is_empty() => {}
            C::Block(kw, _) => return fault(cl.line, format!("a loop's `{kw}` items have no compiled form: the forms it `runs` decide")),
            C::Spawn { .. } => l.spawns.push(lower_spawn(f, b, t, params, cl)?),
            // The root's spend thresholds (`spend.rs`): the stock `q(self)`, the threshold, the duration and the saving,
            // each a function the runtime calls at every full think.
            C::Spend { .. } => l.spend.push(lower_spend(f, b, t, params, cl)?),
            // A tactic's `for`, `at least` and `cooldown`, lowered as `alive` is (its parameters in scope); `cooldown
            // ... per X` rests per the key.
            C::Hold(h @ (Hold::For(e) | Hold::AtLeast(e) | Hold::Cooldown(e, _, _))) if f.kind == FormKind::Tactic => {
                let func = task_fn(e, &[]);
                let slot = match h {
                    Hold::For(_) => &mut l.timeout,
                    Hold::AtLeast(_) => &mut l.at_least,
                    _ => &mut l.rest,
                };
                if slot.is_some() {
                    return fault(cl.line, "a tactic has one `for`, one `at least` and one `cooldown`");
                }
                *slot = Some(func?);
                if let Hold::Cooldown(_, _, from_start) = h {
                    l.rest_from_start = *from_start;
                }
            }
            // A tactic's priority and its task clauses, and any loop's `rescues`: the tasks' data (who may take its
            // members, how it fills and holds them), not the loop's schedule.
            C::Priority(p) if f.kind == FormKind::Tactic => l.priority = Some(*p),
            C::Grouped if f.kind == FormKind::Tactic => l.grouped = true,
            C::Soft if f.kind == FormKind::Tactic => l.soft = true,
            C::SoftExcept(names) if f.kind == FormKind::Tactic => l.soft_except = names.clone(),
            C::SoftUntil(e) if f.kind == FormKind::Tactic => l.soft_until = Some(task_fn(e, &[])?),
            C::YieldsNeverTo(names) if f.kind == FormKind::Tactic => {
                l.yields_never_to = names.clone()
            }
            C::TakesFree if f.kind == FormKind::Tactic => l.takes_free = true,
            C::Trims if f.kind == FormKind::Tactic => l.trims = true,
            // a squad tactic's missions (enum value names; the host finds their values)
            C::Squad(missions) if f.kind == FormKind::Tactic => l.squad_missions = missions.clone(),
            C::Wants(crate::ast::Wants::Some { alts, .. }) if f.kind == FormKind::Tactic => {
                l.member_tag = alts.iter().find_map(|w| w.tag.clone());
            }
            C::Rescues => l.rescues = true,
            // a `when` is lowered by `tree`, which knows the named tactics' keys
            C::TaskYields {
                only, never, to, ..
            } if f.kind == FormKind::Tactic => {
                l.yields = if *never {
                    TaskYields::Never
                } else if *only {
                    TaskYields::Only(to.clone())
                } else {
                    TaskYields::To(to.clone())
                };
            }
            // `lends` is read once, here (parameters and literals only, so it is a constant of the data).
            C::Lends(e, share) if f.kind == FormKind::Tactic => match compile::constant(e, b, t, params) {
                Some(n) => l.lends = Some((n, *share)),
                None => return fault(cl.line, "`lends`: its number does not evaluate at load (it reads parameters and literals only)"),
            },
            C::Pace(e) if f.kind == FormKind::Tactic => l.pace = Some(task_fn(e, &[])?),
            C::Leaves(e) if f.kind == FormKind::Tactic => l.leaves = Some(task_fn(e, &[("U", "own_unit")])?),
            // `ends stop [if C]`: C lowered as `leaves when`'s
            C::EndsStop(cond) if f.kind == FormKind::Tactic => {
                let cond = cond.as_ref().map(|e| task_fn(e, &[("U", "own_unit")]));
                l.ends_stop = Some(cond.transpose()?);
            }
            C::TogetherAt {
                r,
                at,
                share,
                until,
            } if f.kind == FormKind::Tactic => {
                // An optional part: `None` where it is not written.
                let part = |e: &Option<Expr>| e.as_ref().map(|e| task_fn(e, &[])).transpose();
                l.together = Some(Together {
                    r: task_fn(r, &[])?,
                    at: part(at)?,
                    share: part(share)?,
                    until: part(until)?,
                    line: cl.line,
                });
            }
            // `hands to T(K) [on W, ...]`: the key lowered as `alive` is; `on` filled with the three outcomes when none
            // is written. A second `hands` is refused already (a clause written twice).
            C::Hands { to, key, on } if f.kind == FormKind::Tactic => {
                let key = task_fn(key, &[])?;
                let on = if on.is_empty() {
                    vec![
                        "done".to_string(),
                        "failed".to_string(),
                        "timeout".to_string(),
                    ]
                } else {
                    on.clone()
                };
                l.hands = Some(Hands {
                    to: to.clone(),
                    key,
                    on,
                    line: cl.line,
                });
            }
            // The allocation clauses are the task's goal (`Program::task_wants`, lib.rs), compiled as a goal `in` the
            // tactic would be.
            C::Wants(_)
            | C::GiveBy(..)
            | C::Min(_)
            | C::MinUntil(_)
            | C::Max(_)
            | C::Pick(_)
            | C::Inertia(_)
            | C::SwitchMargin(_)
            | C::Score(_)
                if f.kind == FormKind::Tactic => {}
            _ => return fault(cl.line, "this clause of a loop is not read by the runtime yet"),
        }
    }
    if l.cycle.is_empty() {
        return fault(f.line, "a loop needs its `cycle`");
    }
    if l.word == FormKind::Strategy && l.alive.is_some() {
        return fault(
            f.line,
            "the root lives as long as its player (check 10): it has no `continue while`",
        );
    }
    if l.word == FormKind::Strategy && !l.params.is_empty() {
        return fault(f.line, "the root has no parameters");
    }
    Ok(l)
}

impl TreeLoop {
    /// The loop form `f` with nothing read yet.
    fn new(f: &Form) -> TreeLoop {
        TreeLoop {
            name: f.name.clone(),
            word: f.kind,
            params: f.typed.clone(),
            cycle: String::new(),
            serves: Vec::new(),
            goals: Vec::new(),
            spawns: Vec::new(),
            wakes: Vec::new(),
            runs: Vec::new(),
            alive: None,
            record: None,
            outcomes: None,
            spend: Vec::new(),
            timeout: None,
            at_least: None,
            rest: None,
            rest_from_start: false,
            priority: None,
            grouped: false,
            rescues: false,
            yields: TaskYields::Default,
            lends: None,
            pace: None,
            leaves: None,
            together: None,
            hands: None,
            ends_stop: None,
            soft: false,
            takes_free: false,
            trims: false,
            squad_missions: Vec::new(),
            member_tag: None,
            yield_when: None,
            soft_except: Vec::new(),
            soft_until: None,
            yields_never_to: Vec::new(),
            left_read: false,
            line: f.line,
        }
    }
}

/// A function of the tactic's parameters and then `extra` (`leaves when`'s `U`), lowered as `alive` is.
fn tactic_func(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    e: &Expr,
    extra: &[(&str, &str)],
) -> Result<Arc<Func>, String> {
    let mut typed = f.typed.clone();
    typed.extend(extra.iter().map(|(n, k)| (n.to_string(), k.to_string())));
    let func = if typed.is_empty() {
        compile::condition(&f.name, e, b, t, params)
    } else {
        compile::loop_func(&f.name, e, &typed, b, t, params)
    };
    func.map(Arc::new)
}

/// A loop's assessment: its `continue while` and the outcomes (margin, trend, reports, aborts, changes).
fn lower_assess(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    items: &[LoopItem],
    line: u32,
    l: &mut TreeLoop,
) -> Result<(), String> {
    for it in items {
        if let LoopItem::Continue(e, _) = it {
            if l.alive.is_some() {
                return fault(line, "the runtime reads one `continue while C` per loop");
            }
            // (A loop with parameters reads them: `campaign front(F)`'s `continue while F in fronts(self)`;
            // the runtime passes each loop's values.)
            l.alive = Some(tactic_func(f, b, t, params, e, &[])?);
        }
    }
    // Assessment: the continue's margin, trend and reports, the aborts and the changes.
    match compile::outcomes(&f.name, items, &f.typed, b, t, params) {
        Ok(o) if !o.is_empty() => l.outcomes = Some(Arc::new(o)),
        Ok(_) => {}
        Err(e) => return Err(format!("line {}: {e}", line)),
    }
    Ok(())
}

/// A loop's `record`: what it keeps, how often and how long.
fn record_spec(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    items: &[LoopItem],
    line: u32,
) -> Result<RecordSpec, String> {
    let records: Vec<&LoopItem> = items
        .iter()
        .filter(|i| matches!(i, LoopItem::Record { .. }))
        .collect();
    if records.len() > 1 {
        return fault(line, "the runtime reads one `record` per loop");
    }
    let LoopItem::Record {
        kinds,
        every,
        keep,
        max,
        line,
    } = records[0]
    else {
        unreachable!()
    };
    // `every think` is 1; `every n thinks` n (a number or a parameter); `keep` a time; `max` a number.
    let every = match every {
        None => 1,
        Some(Expr::Num { text, .. }) => text
            .parse::<f64>()
            .map_err(|_| format!("line {line}: `every n thinks`: a number"))?
            .max(1.0) as u32,
        Some(e) => (compile::constant(e, b, t, params).unwrap_or(MILLI) / MILLI).max(1) as u32,
    };
    let keep = compile::constant(keep, b, t, params).map(|k| k / MILLI);
    let max = max
        .as_ref()
        .and_then(|m| compile::constant(m, b, t, params))
        .map(|m| (m / MILLI).max(1) as usize);
    Ok(RecordSpec {
        kinds: kinds.clone(),
        every,
        keep,
        max,
        line: *line,
    })
}

/// A loop's `spawn` line: whom it spawns, for what, and the set of a keyed spawn.
fn lower_spawn(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    cl: &Clause,
) -> Result<Spawn, String> {
    let C::Spawn {
        name,
        args,
        for_,
        budget,
        ..
    } = &cl.c
    else {
        unreachable!()
    };
    let typed: BTreeSet<&str> = f.typed.iter().map(|p| p.0.as_str()).collect();
    if !budget.is_empty() {
        return fault(cl.line, "a spawn's budget has no compiled form");
    }
    let how = if !args.is_empty() {
        let mut ps = Vec::new();
        for a in args {
            match &a.e {
                            Expr::Path { parts, .. } if parts.len() == 1 && a.label.is_none() && typed.contains(parts[0].as_str()) => ps.push(parts[0].clone()),
                            _ => return fault(cl.line, format!("`spawn ... {name}(...)`: the runtime passes the parent's own parameters only")),
                        }
        }
        SpawnFor::Params(ps)
    } else {
        match spawn_for(for_.as_ref()) {
                        Some(how) => how,
                        None => return fault(cl.line, format!("`spawn ... {name} for ...`: the runtime spawns `for self` (one), `for q(self)` (one per element of the set) or `for started` (one per key a form starts)")),
                    }
    };
    // A keyed spawn's set, lowered as a condition is (its `self` the player).
    let (set, set_error) = match (&how, for_) {
        (SpawnFor::Each(_), Some(e)) => {
            match compile::condition(&format!("{} spawn {name}", f.name), e, b, t, params) {
                Ok(func) => (Some(SpawnSet(Arc::new(func))), None),
                Err(e) => (None, Some(e)),
            }
        }
        _ => (None, None),
    };
    Ok(Spawn {
        name: name.clone(),
        how,
        line: cl.line,
        set,
        set_error,
    })
}

/// The root's `spend` line: the resource's stock, the threshold or trigger, the duration and the saving.
fn lower_spend(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    cl: &Clause,
) -> Result<Spend, String> {
    let C::Spend {
        resource,
        trigger,
        dur,
        unless,
    } = &cl.c
    else {
        unreachable!()
    };
    let Some(res) = b.resources.iter().find(|r| r.name == *resource) else {
        return fault(
            cl.line,
            format!("`spend {resource}`: the binding declares no resource `{resource}`"),
        );
    };
    let lower = |e: &Expr| compile::condition(&f.name, e, b, t, params).map(Arc::new);
    let parts = (|| {
        let trig = match trigger {
            SpendTrigger::Above(above) => {
                let me = Expr::word("self", cl.line);
                let stock_e = Expr::Call {
                    name: res.stock.clone(),
                    args: vec![Arg { label: None, e: me }],
                    line: cl.line,
                };
                Trigger::Above {
                    stock: lower(&stock_e)?,
                    above: lower(above)?,
                }
            }
            SpendTrigger::When(c) => Trigger::When(lower(c)?),
        };
        Ok::<_, String>((
            trig,
            dur.as_ref().map(lower).transpose()?,
            unless.as_ref().map(lower).transpose()?,
        ))
    })();
    match parts {
        Ok((trigger, dur, unless)) => {
            let i = b.enum_code(resource).unwrap_or(0);
            Ok(Spend {
                resource: resource.clone(),
                kind: res.kind,
                value: compile::Val::Ent(compile::ENUM_KIND, i),
                trigger,
                dur,
                unless,
                fact: t.facts.iter().find(|x| x.0 == UNSPENT).map(|x| x.1),
                line: cl.line,
            })
        }
        Err(e) => Err(e),
    }
}

/// The loop tree of `forms`: the one root strategy and every loop its spawns reach, lowered (`None`: the texts have no
/// root, so no tree runs; `Err`: why the tree cannot run). Loops no spawn reaches are left out (check 11 warns).
pub fn tree(
    forms: &[&Form],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Option<Tree>, Vec<String>> {
    let roots: Vec<&&Form> = forms
        .iter()
        .filter(|f| f.kind == FormKind::Strategy)
        .collect();
    let Some(root) = roots.first() else {
        return Ok(None);
    };
    if roots.len() > 1 {
        return Err(vec![format!(
            "check 10: {} root strategies ({}): a player has exactly one root loop",
            roots.len(),
            roots
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )]);
    }
    let loops: Vec<&Form> = forms.iter().copied().filter(|f| f.kind.is_loop()).collect();
    let mut errs = Vec::new();
    let mut out: Vec<TreeLoop> = Vec::new();
    for f in reach(root, &loops) {
        if out.iter().any(|l| l.name == f.name) {
            errs.push(format!("line {}: a second loop named `{}`", f.line, f.name));
            continue;
        }
        match lower_loop(f, b, t, params) {
            Ok(l) => out.push(l),
            Err(e) => errs.push(format!("{}: {e}", f.name)),
        }
    }
    for l in &out {
        for s in &l.spawns {
            let Some(c) = out.iter().find(|x| x.name == s.name) else {
                errs.push(format!(
                    "line {}: `spawn ... {}`: no loop of that name",
                    s.line, s.name
                ));
                continue;
            };
            let ok = match &s.how {
                SpawnFor::Once => c.params.is_empty(),
                SpawnFor::Each(_) | SpawnFor::Started => c.params.len() == 1,
                SpawnFor::Params(ps) => ps.len() == c.params.len(),
            };
            if !ok {
                errs.push(format!(
                    "line {}: `spawn ... {}`: its parameters ({}) do not fit the spawn",
                    s.line,
                    s.name,
                    c.params.len()
                ));
            }
            if c.word == FormKind::Strategy {
                errs.push(format!(
                    "line {}: `spawn ... {}`: the root is spawned by no loop",
                    s.line, s.name
                ));
            }
        }
    }
    // A tactic's `yields ... T(X) ... when C`: C lowered with the tactic's parameters, `U: own_unit` and X of the named
    // tactics' key kind (the first named loop of the tree with a key; the checker refuses keys that differ). A name no
    // loop of the tree bears leaves the kind open (`unit`).
    let kinds: BTreeMap<String, String> = out
        .iter()
        .filter(|l| l.params.len() == 1)
        .map(|l| (l.name.clone(), l.params[0].1.clone()))
        .collect();
    for l in out.iter_mut() {
        let Some(f) = loops.iter().find(|f| f.name == l.name) else {
            continue;
        };
        let Some(w0) = f.clauses.iter().find_map(|c| match &c.c {
            C::TaskYields { when: Some(w), .. } if f.kind == FormKind::Tactic => Some(w),
            _ => None,
        }) else {
            continue;
        };
        // each `when` group with its own key name and kind
        let mut conds: Vec<YieldCond> = Vec::new();
        let mut failed = false;
        for w in w0.groups() {
            let kind = w
                .names
                .iter()
                .find_map(|n| kinds.get(n).cloned())
                .unwrap_or_else(|| "unit".to_string());
            let mut typed = f.typed.clone();
            typed.push(("U".to_string(), "own_unit".to_string()));
            typed.push((w.var.clone(), kind));
            match compile::loop_func(&f.name, &w.cond, &typed, b, t, params) {
                Ok(func) => conds.push(YieldCond {
                    names: w.names.clone(),
                    cond: Arc::new(func),
                    line: w.line,
                    more: Vec::new(),
                }),
                Err(e) => {
                    failed = true;
                    errs.push(format!("{}: {e}", f.name))
                }
            }
        }
        if !failed && !conds.is_empty() {
            let mut first = conds.remove(0);
            first.more = conds;
            l.yield_when = Some(first);
        }
    }
    // The tactics some form's `task_left_s(U, T)` names, over all forms, a define's and a query's body too (a scan of
    // the decision forms alone would miss them, and the read would answer "never left" after a leave).
    let left_read: BTreeSet<String> = forms
        .iter()
        .flat_map(|f| crate::tasks::task_left_reads(f))
        .collect();
    for l in out.iter_mut() {
        l.left_read = left_read.contains(&l.name);
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    Ok(Some(Tree { loops: out }))
}

/// The loops' indices depth-first from the first (the root) over each loop's spawn list as written; a loop spawned
/// twice stands at its first spawn. (The tree's own order, the root and then the loops in the texts' order, stays the
/// loops' indices: their stagger phases and the order they are evaluated in.)
pub fn spawn_order(loops: &[TreeLoop]) -> Vec<usize> {
    fn visit(i: usize, loops: &[TreeLoop], out: &mut Vec<usize>) {
        if out.contains(&i) {
            return;
        }
        out.push(i);
        for s in &loops[i].spawns {
            if let Some(j) = loops.iter().position(|l| l.name == s.name) {
                visit(j, loops, out);
            }
        }
    }
    let mut out = Vec::new();
    if !loops.is_empty() {
        visit(0, loops, &mut out);
    }
    // a loop no spawn list reaches (none in a tree, which holds the reached loops only) after them, in the tree's order
    for i in 0..loops.len() {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

/// The arbiter's order between equal priorities: per loop, depth-first over the spawn lists as written (`spawn_order`),
/// the forms it runs in its written order: its `runs` list as written (`rest` at its place: every decision form that no
/// loop names and none places, in `decision`'s order), then the forms placed `in` it in `decision`'s order. `decision`:
/// the decision forms (goals and rules) in the texts' order; `placed`: a form's `in` loop. A form that two loops run
/// stands at its first. The result: (loop, its forms) in that order.
pub fn arbiter_order(
    tree: &Tree,
    decision: &[String],
    placed: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, Vec<String>)> {
    let named: BTreeSet<&str> = tree
        .loops
        .iter()
        .flat_map(|t| t.runs.iter().map(String::as_str))
        .collect();
    let is_decision = |n: &str| decision.iter().any(|d| d == n);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for t in spawn_order(&tree.loops).into_iter().map(|i| &tree.loops[i]) {
        let mut forms: Vec<String> = Vec::new();
        for r in &t.runs {
            if r == "rest" {
                forms.extend(
                    decision
                        .iter()
                        .filter(|n| !named.contains(n.as_str()) && placed(n).is_none())
                        .cloned(),
                );
            } else if is_decision(r) {
                forms.push(r.clone());
            }
        }
        for n in decision {
            if placed(n).as_deref() == Some(t.name.as_str()) && !forms.contains(n) {
                forms.push(n.clone());
            }
        }
        forms.retain(|n| seen.insert(n.clone()));
        out.push((t.name.clone(), forms));
    }
    out
}

/// A parameter's key and value in one data set for one level (`toy.level.k` reads `toy.<level>.k`).
fn param_at(e: &Expr, set: &BTreeMap<String, f64>, level: Option<&str>) -> Option<(String, f64)> {
    let Expr::Path { parts, .. } = e else {
        return None;
    };
    let key = match (parts.as_slice(), level) {
        ([s, l, k], Some(lv)) if l == "level" => format!("{s}.{lv}.{k}"),
        _ => parts.join("."),
    };
    set.get(&key).map(|v| (key, *v))
}

/// A loop's cycle in one data set for one level: in seconds where its parameter's unit converts (`ms`, `s`, `min`, the
/// binding's `steps`), else as given with its unit's name (`turns`, the steps of a binding with no step length).
fn cycle_at(
    e: &Expr,
    set: &BTreeMap<String, f64>,
    level: Option<&str>,
    b: &Binding,
) -> Option<(f64, String)> {
    let (key, v) = param_at(e, set, level)?;
    let unit = b.param_unit(&key).ok().flatten();
    let word = unit
        .as_ref()
        .filter(|u| u.parts.len() == 1)
        .map(|u| u.parts[0].0.clone());
    match word.as_deref().map(|w| (w, time_unit_s(w, b.step_ms))) {
        Some((_, Some(s))) => Some((v * s, "s".into())),
        Some((w, None)) => Some((v, w.to_string())),
        None => Some((v, String::new())),
    }
}

/// A number as a message prints it (no needless decimals).
fn num_text(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// The spawn path from `from` to `to` along the edges (parent, child, line), both ends included; `None`: `to` is not
/// reached. Breadth first, the edges in the texts' order.
fn spawn_path(edges: &[(&Form, &str, u32)], from: &str, to: &str) -> Option<Vec<String>> {
    let mut prev: BTreeMap<String, String> = BTreeMap::new();
    let mut queue: Vec<String> = vec![from.to_string()];
    let mut seen: BTreeSet<String> = BTreeSet::from([from.to_string()]);
    let mut i = 0;
    while i < queue.len() {
        let at = queue[i].clone();
        i += 1;
        if at == to {
            let mut path = vec![at.clone()];
            let mut cur = at;
            while let Some(p) = prev.get(&cur) {
                path.push(p.clone());
                cur = p.clone();
            }
            path.reverse();
            return Some(path);
        }
        for (p, c, _) in edges {
            if p.name == at && seen.insert(c.to_string()) {
                prev.insert(c.to_string(), at.clone());
                queue.push(c.to_string());
            }
        }
    }
    None
}

/// The checks over the loop set (see `check.rs`'s module comment): each finding with the form it belongs to (its name
/// and line).
pub fn check_set(
    forms: &[&Form],
    b: &Binding,
    params: &[(String, BTreeMap<String, f64>)],
) -> Vec<(String, u32, Diag)> {
    let mut out = Vec::new();
    let d = |line: u32, sev: Sev, check: Option<u8>, msg: String| Diag {
        line,
        sev,
        class: Class::Check,
        check,
        msg,
    };
    let loops: Vec<&Form> = forms.iter().copied().filter(|f| f.kind.is_loop()).collect();
    let roots: Vec<&Form> = loops
        .iter()
        .copied()
        .filter(|f| f.kind == FormKind::Strategy)
        .collect();
    if roots.len() > 1 {
        for r in &roots {
            out.push((r.name.clone(), r.line, d(r.line, Sev::Error, Some(10), format!("{} root strategies in the loaded texts ({}): a player has exactly one root loop", roots.len(), roots.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")))));
        }
    }
    let root = roots.first();
    let cycle = |f: &Form| {
        f.find(|c| {
            if let C::Cycle(e) = c {
                Some(e.clone())
            } else {
                None
            }
        })
    };
    // Spawn edges by name: (parent, child, line).
    let mut edges: Vec<(&Form, &str, u32)> = Vec::new();
    for f in &loops {
        for c in &f.clauses {
            if let C::Spawn { name, .. } = &c.c {
                edges.push((f, name.as_str(), c.line));
            }
        }
    }
    // Check 11: a loop the root's tree never spawns does not run (a warning: a description, a draft).
    if let Some(r) = root {
        let reached = reached_names(r, &loops);
        let goals: Vec<&str> = r
            .find(|c| {
                if let C::Goals(g) = c {
                    Some(g.iter().map(|x| x.0.as_str()).collect::<Vec<_>>())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        for f in &loops {
            if !reached.contains(&f.name.as_str()) {
                out.push((
                    f.name.clone(),
                    f.line,
                    d(
                        f.line,
                        Sev::Warning,
                        Some(11),
                        format!(
                            "`{}` is spawned by no loop of the root `{}`'s tree: it does not run",
                            f.name, r.name
                        ),
                    ),
                ));
            }
            for c in &f.clauses {
                if let C::Serves(v) = &c.c {
                    for g in v.iter().filter(|g| *g != "value") {
                        if !goals.contains(&g.as_str()) {
                            out.push((
                                f.name.clone(),
                                f.line,
                                d(
                                    c.line,
                                    Sev::Error,
                                    Some(11),
                                    format!(
                                        "`serves {g}`: no goal of the root `{}` (its goals: {})",
                                        r.name,
                                        goals.join(", ")
                                    ),
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    // Check 9: a loop nothing ends: no other loop spawns it (a spawned loop ends with its parent), it is not the
    // root (which lives with its player), and its assess has no criteria.
    for f in &loops {
        let spawned = edges.iter().any(|e| e.1 == f.name);
        let empty = f
            .clauses
            .iter()
            .any(|c| matches!(&c.c, C::Block(k, items) if k == "assess" && items.is_empty()));
        if !spawned && f.kind != FormKind::Strategy && empty {
            out.push((f.name.clone(), f.line, d(f.line, Sev::Warning, Some(9), "an executable loop whose assess has no criteria and that no loop spawns (it cannot be stopped)".into())));
        }
    }
    // A spawn cycle: a loop that spawns itself or one of its ancestors would spawn without end.
    for (p, c, line) in &edges {
        if let Some(path) = spawn_path(&edges, c, &p.name) {
            out.push((
                p.name.clone(),
                p.line,
                d(
                    *line,
                    Sev::Error,
                    None,
                    format!(
                        "`spawn ... {c}`: a spawn cycle ({} -> {c}): a loop spawns itself or one of its ancestors",
                        path.join(" -> ")
                    ),
                ),
            ));
        }
    }
    // Check 15: a spawned loop slower than its caller, at every level of every data set; both cycles in one unit (in
    // seconds where their units convert).
    let levels: Vec<Option<&str>> = if b.levels.is_empty() {
        vec![None]
    } else {
        b.levels.iter().map(|l| Some(l.as_str())).collect()
    };
    for (p, c, line) in &edges {
        for child in loops.iter().filter(|f| f.name == *c) {
            let (Some(pc), Some(cc)) = (cycle(p), cycle(child)) else {
                continue;
            };
            for (label, set) in params {
                for lv in &levels {
                    if let (Some((a, au)), Some((z, zu))) =
                        (cycle_at(&pc, set, *lv, b), cycle_at(&cc, set, *lv, b))
                    {
                        if z > a {
                            let at = lv.map_or(String::new(), |l| format!(" at {l}"));
                            let (z, a) = (num_text(z), num_text(a));
                            let u = |w: &str| {
                                if w.is_empty() {
                                    String::new()
                                } else {
                                    format!(" {w}")
                                }
                            };
                            out.push((p.name.clone(), p.line, d(*line, Sev::Error, Some(15), format!("`{c}` (cycle {z}{}{at}, {label}) is slower than its caller `{}` ({a}{})", u(&zu), p.name, u(&au)))));
                        }
                    }
                }
            }
        }
    }
    // `runs`: a record belongs to one loop; `rest` to one.
    let mut runs: BTreeMap<&str, &str> = BTreeMap::new();
    for f in &loops {
        for c in &f.clauses {
            if let C::Runs(v) = &c.c {
                for r in v {
                    if let Some(other) = runs.insert(r.as_str(), f.name.as_str()) {
                        if other != f.name {
                            let what = if r == "rest" {
                                "the rest of the records".to_string()
                            } else {
                                format!("`{r}`")
                            };
                            out.push((f.name.clone(), f.line, d(c.line, Sev::Error, None, format!("{what} runs in `{other}` and in `{}`: a record belongs to one loop", f.name))));
                        }
                    }
                }
            }
        }
    }
    // A form placed `in L` runs in L; another loop's `runs` naming it would run it twice (one form, one loop).
    for f in forms.iter().filter(|f| !f.kind.is_loop()) {
        for c in &f.clauses {
            if let C::In(l) = &c.c {
                if let Some(other) = runs.get(f.name.as_str()).filter(|o| **o != l.as_str()) {
                    out.push((f.name.clone(), f.line, d(c.line, Sev::Error, None, format!("`{}` is placed `in {l}` and runs in `{other}`: a form belongs to one loop", f.name))));
                }
            }
        }
    }
    out
}
