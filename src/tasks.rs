//! Tasks: the checks across forms of the loops per element that hold their units as groups (a tactic spawned `for
//! started`, whose instances begin with `start T(K)`, or one spawned `for q(self)` with `grouped`), and where a
//! decision form runs (`Placement`): the one reading of `runs`, `in L` and `runs rest` that the checker and a runtime
//! share.
//!
//! The checks (`check_set`, each finding with the form it belongs to):
//! - a `start T(...)` in a form that runs in no loop whose spawn line starts T; a `start` of a tactic no loop
//!   spawns `for started`; (warning) a started tactic no form starts; (warning) a started tactic with no `for`,
//!   `continue while` or `abort`; `for started` spawning a loop that is no tactic;
//! - hold lines on a tactic: `for`, `at least`, `cooldown` only on a started one, `while`, `until`, `switch`,
//!   `held` on none; a started tactic's `cooldown ... per X` with X not its key;
//! - a task clause on a tactic that holds no group, `grouped` where there is no loop per element (a warning on a
//!   started tactic); `yields ... to L` naming no loop, rule or goal (a rule or a goal may be named; a
//!   warning where two tactics name each other); `yields never` with `lends`; `wants` without `priority`;
//!   an allocation clause (`soft` too) without `wants`;
//! - `started_s()` (the evaluating instance's age) in a form that runs in no loop per element;
//!   `hands to T(K)` where T holds no group;
//! - a task read naming a loop that holds no group (not spawned `for started`, not
//!   `grouped`).

use std::collections::{BTreeMap, BTreeSet};

use super::ast::{Action, Actions, Expr, Form, FormKind, Hold, LoopItem, Wants, C};
use super::check::{all_actions, all_exprs, Class, Diag, Sev};
use super::compile::in_loop;
use super::parse::TaskWord;
use super::tree::{reach, spawn_for, SpawnFor};

/// Where the decision forms (rules and goals) run: the loops of a tree, each with its `runs`, in the tree's order.
pub struct Placement<'a> {
    loops: Vec<(&'a str, &'a [String])>,
    named: BTreeSet<&'a str>,
}

impl<'a> Placement<'a> {
    /// The tree's loops (name, `runs`); a runtime passes its tree's loops, the checker the loops the root reaches.
    pub fn new(loops: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Self {
        let loops: Vec<(&'a str, &'a [String])> = loops.into_iter().collect();
        let named = loops
            .iter()
            .flat_map(|l| l.1.iter().map(String::as_str))
            .collect();
        Placement { loops, named }
    }

    /// The loops a decision form runs in, in the tree's order: those whose `runs` names it, the one it is placed `in`
    /// (`placed`, from `compile::in_loop`), and, if no `runs` names it and it is placed nowhere, those with `runs rest`.
    /// Empty: it runs in no loop of the tree (on its own where it is placed nowhere and no loop runs the rest; not at
    /// all where it is placed in a loop outside the tree).
    pub fn runs_in(&self, form: &str, placed: Option<&str>) -> Vec<&'a str> {
        let rest = placed.is_none() && !self.named.contains(form);
        self.loops
            .iter()
            .filter(|(name, runs)| {
                runs.iter().any(|r| r == form)
                    || placed == Some(*name)
                    || (rest && runs.iter().any(|r| r == "rest"))
            })
            .map(|l| l.0)
            .collect()
    }
}

/// A loop's `runs` as the tree lowers it (the last `runs` clause; none: empty).
fn runs_of(f: &Form) -> &[String] {
    f.clauses
        .iter()
        .rev()
        .find_map(|c| match &c.c {
            C::Runs(v) => Some(v.as_slice()),
            _ => None,
        })
        .unwrap_or(&[])
}

/// The loops the root's spawns reach, the root first, as `tree::tree` keeps them; with no root, every loop (a text set
/// checked without its root has no tree to place against).
fn tree_loops<'a>(loops: &[&'a Form]) -> Vec<&'a Form> {
    match loops.iter().find(|f| f.kind == FormKind::Strategy) {
        Some(root) => reach(root, loops),
        None => loops.to_vec(),
    }
}

/// One spawn line: its loop, the kind word it names, the child, how (`None`: a `for` no runtime reads), its line.
struct SpawnLine<'a> {
    parent: &'a str,
    kind: &'a str,
    child: &'a str,
    how: Option<SpawnFor>,
    line: u32,
}

/// Every `start` of a form, with the tactic it names and its line (in a `choose`'s options too).
fn starts(f: &Form) -> Vec<(&str, u32)> {
    fn walk<'a>(a: &'a Action, out: &mut Vec<(&'a str, u32)>) {
        match a {
            Action::Start { tactic, line, .. } => out.push((tactic.as_str(), *line)),
            Action::Choose { options, .. } => {
                for (_, acts) in options {
                    walk_all(acts, out);
                }
            }
            _ => {}
        }
    }
    fn walk_all<'a>(a: &'a Actions, out: &mut Vec<(&'a str, u32)>) {
        for g in &a.items {
            walk(&g.action, out);
        }
        if let Some(o) = &a.otherwise {
            walk(o, out);
        }
    }
    let mut out = Vec::new();
    for a in all_actions(f) {
        walk(a, &mut out);
    }
    out
}

/// The line of the first `started_s()` with no arguments in the form's expressions, its task clauses' too.
fn started_s_line(f: &Form) -> Option<u32> {
    fn find(e: &Expr) -> Option<u32> {
        match e {
            Expr::Special { kw, parts, line } if kw == "started_s" && parts.is_empty() => {
                Some(*line)
            }
            _ => e.children().into_iter().find_map(find),
        }
    }
    all_exprs(f).into_iter().find_map(find)
}

/// Every task read naming a loop in the form: its word, the loop it names and its line. `started_s()` with no arguments
/// names no loop (another check's business); a read whose tactic argument is no one-part path names none here either. The
/// tree reads it too: which tactics a `task_left_s` names (`TreeLoop::left_read`).
pub(crate) fn task_reads(f: &Form) -> Vec<(String, String, u32)> {
    let mut out = Vec::new();
    for e in all_exprs(f) {
        task_reads_in(e, &mut out);
    }
    out
}

/// The task reads naming a loop in one expression and its children (`task_reads`' walk).
fn task_reads_in(e: &Expr, out: &mut Vec<(String, String, u32)>) {
    if let Expr::Special { kw, parts, line } = e {
        if let Some(i) = TaskWord::of(kw).map(|w| w.tactic_at) {
            if let Some(w) = parts.get(i).and_then(Expr::name) {
                out.push((kw.clone(), w.to_string(), *line));
            }
        }
    }
    for c in e.children() {
        task_reads_in(c, out);
    }
}

/// The tactics a `task_left_s(U, T)` of the form names, a define's or a query's body included (`task_reads` walks the
/// clauses the task checks read, which hold no `C::Define`): a read through a define names its tactic too. Only the
/// tree's `left_read` reads it, so the checks do not see more than they need.
pub(crate) fn task_left_reads(f: &Form) -> Vec<String> {
    let mut out = task_reads(f);
    for c in &f.clauses {
        if let C::Define { e, .. } = &c.c {
            task_reads_in(e, &mut out);
        }
    }
    out.into_iter()
        .filter(|(kw, _, _)| kw == "task_left_s")
        .map(|(_, t, _)| t)
        .collect()
}

/// A task clause's word as the messages name it (`None`: no task clause).
fn task_word(c: &C) -> Option<&'static str> {
    Some(match c {
        C::Wants(_) => "wants",
        C::GiveBy(..) => "give by",
        C::Min(_) => "min",
        C::MinUntil(_) => "min until",
        C::Max(_) => "max",
        C::Pick(_) => "pick",
        C::Inertia(_) => "inertia",
        C::SwitchMargin(_) => "switch margin",
        C::Score(_) => "score",
        C::TogetherAt { .. } => "together",
        C::Leaves(_) => "leaves when",
        C::Lends(..) => "lends",
        C::TaskYields { .. } => "yields",
        C::Pace(_) => "pace",
        C::Hands { .. } => "hands",
        C::EndsStop(_) => "ends stop",
        C::Soft => "soft",
        C::SoftExcept(_) => "soft except",
        C::SoftUntil(_) => "soft until",
        C::YieldsNeverTo(_) => "yields never to",
        C::TakesFree => "takes free",
        C::Trims => "trims",
        _ => return None,
    })
}

/// The tasks' checks across forms (see the module comment): each finding with the form it belongs to (its name
/// and line).
pub fn check_set(forms: &[&Form], b: &crate::binding::Binding) -> Vec<(String, u32, Diag)> {
    let mut out = Vec::new();
    let mut put = |f: &Form, line: u32, sev: Sev, msg: String| {
        out.push((
            f.name.clone(),
            f.line,
            Diag {
                line,
                sev,
                class: Class::Check,
                check: None,
                msg,
            },
        ))
    };
    let loops: Vec<&Form> = forms.iter().copied().filter(|f| f.kind.is_loop()).collect();
    let by_name: BTreeMap<&str, &Form> = loops.iter().map(|f| (f.name.as_str(), *f)).collect();
    let spawns = spawn_lines(&loops);
    let started: BTreeSet<&str> = spawns
        .iter()
        .filter(|s| s.how == Some(SpawnFor::Started))
        .map(|s| s.child)
        .collect();
    let each: BTreeSet<&str> = spawns
        .iter()
        .filter(|s| matches!(s.how, Some(SpawnFor::Each(_))))
        .map(|s| s.child)
        .collect();
    let per_element = |n: &str| started.contains(n) || each.contains(n);
    let tree = tree_loops(&loops);
    let placement = Placement::new(tree.iter().map(|f| (f.name.as_str(), runs_of(f))));

    // `for started` names a tactic.
    for s in spawns.iter().filter(|s| s.how == Some(SpawnFor::Started)) {
        let kind = by_name.get(s.child).map_or(s.kind, |c| c.kind.word());
        if kind != "tactic" {
            put(by_name[s.parent], s.line, Sev::Error, format!("`spawn {kind} {} for started`: only a tactic is started (`spawn tactic {} for started`)", s.child, s.child));
        }
    }

    // The squad tactics (`squad MISSION, ...`) and each mission's tactic: a mission in two is refused.
    let squad_tactics: BTreeSet<&str> = loops
        .iter()
        .filter(|f| f.clauses.iter().any(|c| matches!(c.c, C::Squad(_))))
        .map(|f| f.name.as_str())
        .collect();
    squad_missions(&loops, b, &started, &mut put);

    // Every `start` against the spawn lines and the loops its form runs in.
    let started_by_some = check_starts(
        forms,
        &spawns,
        &squad_tactics,
        &by_name,
        &each,
        &placement,
        &mut put,
    );

    // The tactics' own clauses. The loops that hold a group, by name.
    let grouped_names: BTreeSet<&str> = loops
        .iter()
        .filter(|f| f.clauses.iter().any(|c| matches!(c.c, C::Grouped)))
        .map(|f| f.name.as_str())
        .collect();
    let mut yields_to: Vec<(&Form, BTreeSet<&str>)> = Vec::new();
    // The rules and goals by name: `yields to` may name one.
    let decision_names: BTreeSet<&str> = forms
        .iter()
        .filter(|f| decision(f))
        .map(|f| f.name.as_str())
        .collect();
    let sets = TaskSets {
        by_name: &by_name,
        started: &started,
        each: &each,
        squad_tactics: &squad_tactics,
        started_by_some: &started_by_some,
        grouped_names: &grouped_names,
        decision_names: &decision_names,
    };
    for f in loops.iter().copied().filter(|f| f.kind == FormKind::Tactic) {
        tactic_clauses(f, &sets, &mut yields_to, &mut put);
    }
    yields_both_ways(&yields_to, &mut put);

    check_started_s(forms, &placement, &per_element, &mut put);

    check_task_reads(forms, &by_name, &started, &grouped_names, &mut put);
    out
}

/// Where a part of the checks puts its findings: the form, the line, the severity and the message.
type Put<'p> = dyn FnMut(&Form, u32, Sev, String) + 'p;

/// The loops' `spawn` lines.
fn spawn_lines<'a>(loops: &[&'a Form]) -> Vec<SpawnLine<'a>> {
    let mut spawns: Vec<SpawnLine> = Vec::new();
    for f in loops {
        for c in &f.clauses {
            if let C::Spawn {
                kind,
                name,
                args,
                for_,
                ..
            } = &c.c
            {
                let how = if args.is_empty() {
                    spawn_for(for_.as_ref())
                } else {
                    Some(SpawnFor::Params(Vec::new()))
                };
                spawns.push(SpawnLine {
                    parent: f.name.as_str(),
                    kind: kind.as_str(),
                    child: name.as_str(),
                    how,
                    line: c.line,
                });
            }
        }
    }
    spawns
}

/// A rule or a goal.
fn decision(f: &Form) -> bool {
    matches!(f.kind, FormKind::Rule | FormKind::Goal)
}

/// The squad tactics' missions: a squad tactic is started, has one `squad` parameter and missions of its own.
fn squad_missions(
    loops: &[&Form],
    b: &crate::binding::Binding,
    started: &BTreeSet<&str>,
    put: &mut Put<'_>,
) {
    let mut mission_of: BTreeMap<&str, &str> = BTreeMap::new();
    for f in loops.iter().copied() {
        for c in &f.clauses {
            let C::Squad(missions) = &c.c else { continue };
            let name = f.name.as_str();
            if !started.contains(name) {
                put(f, c.line, Sev::Error, format!("`squad` on the tactic {name}: a squad tactic is spawned `for started` (`squad_form` starts its instances)"));
            }
            if f.typed.len() != 1 || f.typed[0].1 != "squad" {
                put(f, c.line, Sev::Error, format!("`squad` on the tactic {name}: a squad tactic has one parameter of the kind `squad` (`tactic {name}(Q: squad)`)"));
            }
            for t in missions {
                if !b.enums.values().any(|vs| vs.contains(t)) {
                    put(f, c.line, Sev::Error, format!("`squad {t}` on the tactic {name}: `{t}` is no value of an enum (a squad's mission)"));
                }
                if let Some(other) = mission_of.insert(t.as_str(), name) {
                    if other != name {
                        put(f, c.line, Sev::Error, format!("`squad {t}` on the tactics {other} and {name}: a mission is one tactic's (its squads are in one place)"));
                    }
                }
            }
        }
    }
}

/// Every `start` against the spawn lines and the loops its form runs in; returns the tactics some form starts.
fn check_starts<'a>(
    forms: &[&'a Form],
    spawns: &[SpawnLine],
    squad_tactics: &BTreeSet<&str>,
    by_name: &BTreeMap<&str, &Form>,
    each: &BTreeSet<&str>,
    placement: &Placement,
    put: &mut Put<'_>,
) -> BTreeSet<&'a str> {
    let mut started_by_some: BTreeSet<&str> = BTreeSet::new();
    for f in forms.iter().copied().filter(|f| decision(f)) {
        for (t, line) in starts(f) {
            started_by_some.insert(t);
            if squad_tactics.contains(t) {
                put(f, line, Sev::Error, format!("`start {t}(...)`: {t} is a squad tactic, `squad_form(units: ..., mission: ...)` starts its instances"));
                continue;
            }
            let spawners: Vec<&str> = spawns
                .iter()
                .filter(|s| s.child == t && s.how == Some(SpawnFor::Started))
                .map(|s| s.parent)
                .collect();
            if let Some(first) = spawners.first() {
                let at = placement.runs_in(&f.name, in_loop(f).as_deref());
                if !spawners.iter().any(|l| at.contains(l)) {
                    put(f, line, Sev::Error, format!("`start {t}(...)` in {}: {t} is started by the loop {first} (its spawn line), and {} does not run in it (name it in {first}'s `runs`, or place it `in {first}`)", f.name, f.name));
                }
            } else if by_name.contains_key(t) {
                let msg = if each.contains(t) {
                    format!("`start {t}(...)`: {t} is spawned `for ...`, not `for started` (only a started loop's instances are started)")
                } else {
                    format!("`start {t}(...)`: no loop spawns {t} `for started`")
                };
                put(f, line, Sev::Error, msg);
            }
        }
    }
    started_by_some
}

/// What the clauses of the tactics are checked against.
struct TaskSets<'s, 'a> {
    by_name: &'s BTreeMap<&'a str, &'a Form>,
    started: &'s BTreeSet<&'a str>,
    each: &'s BTreeSet<&'a str>,
    squad_tactics: &'s BTreeSet<&'a str>,
    started_by_some: &'s BTreeSet<&'a str>,
    grouped_names: &'s BTreeSet<&'a str>,
    decision_names: &'s BTreeSet<&'a str>,
}

/// One tactic's own clauses; what it yields to goes into `yields_to`.
fn tactic_clauses<'a>(
    f: &'a Form,
    sets: &TaskSets<'_, 'a>,
    yields_to: &mut Vec<(&'a Form, BTreeSet<&'a str>)>,
    put: &mut Put<'_>,
) {
    let TaskSets {
        by_name,
        started,
        each,
        squad_tactics,
        started_by_some,
        grouped_names,
        decision_names,
    } = sets;
    let name = f.name.as_str();
    let is_started = started.contains(name);
    let grouped = f.clauses.iter().find(|c| matches!(c.c, C::Grouped));
    let has = |p: &dyn Fn(&C) -> bool| f.clauses.iter().any(|c| p(&c.c));
    let wants = has(&|c| matches!(c, C::Wants(_)));
    // A started tactic is started by some form and ends. A squad tactic is started by `squad_form` and ends with
    // its squad (`squad_end`, a merge, its last member gone).
    if is_started && !squad_tactics.contains(name) {
        if !started_by_some.contains(name) {
            put(
                f,
                f.line,
                Sev::Warning,
                format!("the tactic {name} is spawned `for started`, and no form starts it"),
            );
        }
        let ends = has(&|c| match c {
            C::Hold(Hold::For(_)) => true,
            C::Block(_, items) => items
                .iter()
                .any(|i| matches!(i, LoopItem::Continue(..) | LoopItem::Abort(..))),
            _ => false,
        });
        if !ends {
            put(f, f.line, Sev::Warning, format!("the tactic {name} is started and has no `for`, `continue while` or `abort`: an instance may live for the whole game"));
        }
    }
    // `grouped` where there are instances to group.
    if let Some(g) = grouped {
        if is_started {
            put(f, g.line, Sev::Warning, format!("`grouped` on the started tactic {name}: a started tactic's instances are groups already"));
        } else if !each.contains(name) {
            put(f, g.line, Sev::Error, format!("`grouped` on the tactic {name}: only a loop per element has instances (spawn it `for q(self)` or `for started`)"));
        }
    }
    let holds_group = is_started || grouped.is_some();
    for c in &f.clauses {
        match &c.c {
            // The hold lines.
            C::Hold(h) => {
                let word = match h {
                    Hold::For(_) => Some("for"),
                    Hold::AtLeast(_) => Some("at least"),
                    Hold::Cooldown(..) => Some("cooldown"),
                    _ => None,
                };
                match word {
                        Some(w) if !is_started => put(f, c.line, Sev::Error, format!("`{w}` on the tactic {name}: hold lines are read on a started tactic (`spawn ... for started`)")),
                        Some(_) => {
                            if let (Hold::Cooldown(_, Some(x), _), Some((p, _))) =
                                (h, f.typed.first())
                            {
                                if x != p {
                                    put(f, c.line, Sev::Error, format!("`cooldown ... per {x}` on the tactic {name}: a started tactic rests per its key ({p}); leave `per` out or name {p}"));
                                }
                            }
                        }
                        None => {
                            let w = match h {
                                Hold::While(_) => "while",
                                Hold::Until(_) | Hold::UntilClear(_) => "until",
                                Hold::Switch { .. } => "switch",
                                _ => "held",
                            };
                            put(f, c.line, Sev::Error, format!("`{w}` on a tactic: a tactic's life is `continue while` and `abort` in its assess"));
                        }
                    }
            }
            // `yields`. A name may be a rule or a goal as well as a loop: that form's claims and orders take a
            // member at any priority.
            C::TaskYields { never, to, .. } => {
                for l in to {
                    if !by_name.contains_key(l.as_str()) && !decision_names.contains(l.as_str()) {
                        put(
                            f,
                            c.line,
                            Sev::Error,
                            format!("`yields ... {l}` on {name}: `{l}` is no loop, rule or goal"),
                        );
                    }
                }
                if !to.is_empty() {
                    yields_to.push((f, to.iter().map(String::as_str).collect()));
                }
                if *never && has(&|c| matches!(c, C::Lends(..))) {
                    put(f, c.line, Sev::Error, format!("`yields never` and `lends` on {name}: a group that never yields lends nothing"));
                }
            }
            // `yields never to L, ...`: loops, rules or goals (as above); none the tactic yields to, and not beside
            // `yields never` (which refuses every taker already).
            C::YieldsNeverTo(names) => {
                for l in names {
                    if !by_name.contains_key(l.as_str()) && !decision_names.contains(l.as_str()) {
                        put(
                            f,
                            c.line,
                            Sev::Error,
                            format!(
                                "`yields never to {l}` on {name}: `{l}` is no loop, rule or goal"
                            ),
                        );
                    }
                    if has(&|x| matches!(x, C::TaskYields { to, .. } if to.contains(l))) {
                        put(
                            f,
                            c.line,
                            Sev::Error,
                            format!("`yields never to {l}` on {name}: its `yields` names {l} too"),
                        );
                    }
                }
                if has(&|x| matches!(x, C::TaskYields { never: true, .. })) {
                    put(f, c.line, Sev::Error, format!("`yields never to` and `yields never` on {name}: `yields never` refuses every taker already"));
                }
            }
            // `soft except` and `soft until` hold a task's own members: not a squad tactic's
            C::SoftExcept(_) | C::SoftUntil(_) if squad_tactics.contains(name) => {
                put(f, c.line, Sev::Error, format!("`soft except` / `soft until` on the squad tactic {name}: its squads' members are soft as the tactic is (write plain `soft`)"));
            }
            // Who hands out units has a priority.
            C::Wants(_) if !has(&|c| matches!(c, C::Priority(_))) => {
                put(
                    f,
                    c.line,
                    Sev::Error,
                    format!("the tactic {name} hands out units (`wants`) and has no `priority`"),
                );
            }
            // `trims` shrinks an `until` want: none, nothing to trim.
            C::Trims
                if wants
                    && !has(
                        &|c| matches!(c, C::Wants(Wants::Some { alts, .. }) if alts.iter().any(|w| w.until.is_some())),
                    ) =>
            {
                put(f, c.line, Sev::Error, format!("`trims` on the tactic {name}: its `wants` has no `until` (only a want until C shrinks to the need)"));
            }
            // `hands to T(K)` where T holds no group. (A name no loop bears is the business of the "no tactic"
            // check.)
            C::Hands { to, .. }
                if by_name.contains_key(to.as_str())
                    && !started.contains(to.as_str())
                    && !grouped_names.contains(to.as_str()) =>
            {
                put(f, c.line, Sev::Error, format!("`hands to {to}(...)`: {to} holds no group (spawn it `for started`, or write `grouped`)"));
            }
            _ => {}
        }
        if let Some(w) = task_word(&c.c) {
            // A task clause on a tactic that holds no group.
            if !holds_group {
                put(f, c.line, Sev::Error, format!("`{w}` on the tactic {name}: it holds no group (spawn it `for started`, or write `grouped`)"));
            }
            // An allocation clause without `wants`.
            let allocation = matches!(
                &c.c,
                C::GiveBy(..)
                    | C::Min(_)
                    | C::MinUntil(_)
                    | C::Max(_)
                    | C::Pick(_)
                    | C::Pace(_)
                    | C::Inertia(_)
                    | C::SwitchMargin(_)
                    | C::Score(_)
                    | C::Soft
                    | C::TakesFree
                    | C::Trims
            );
            // `soft` on a squad tactic holds its squads' members softly: the squad commands hand them out, not a
            // `wants`.
            let squad_soft = matches!(&c.c, C::Soft) && squad_tactics.contains(name);
            if allocation && !wants && !squad_soft {
                put(
                    f,
                    c.line,
                    Sev::Error,
                    format!("`{w}` on the tactic {name}: it hands out no units (no `wants`)"),
                );
            }
        }
    }
}

/// Who yields to whom: two tactics that yield to each other are a warning.
fn yields_both_ways(yields_to: &[(&Form, BTreeSet<&str>)], put: &mut Put<'_>) {
    for (i, (a, to_a)) in yields_to.iter().enumerate() {
        for (b, to_b) in &yields_to[i + 1..] {
            if to_a.contains(b.name.as_str()) && to_b.contains(a.name.as_str()) {
                put(a, a.line, Sev::Warning, format!("`yields to` runs both ways between {} and {}: a member may be traded back and forth", a.name, b.name));
            }
        }
    }
}

/// `started_s()` where an instance evaluates it.
fn check_started_s(
    forms: &[&Form],
    placement: &Placement,
    per_element: &dyn Fn(&str) -> bool,
    put: &mut Put<'_>,
) {
    for f in forms.iter().copied() {
        let in_instance = match f.kind {
            FormKind::Rule | FormKind::Goal => placement
                .runs_in(&f.name, in_loop(f).as_deref())
                .into_iter()
                .any(per_element),
            FormKind::Reaction => false,
            k if k.is_loop() => per_element(&f.name),
            // (A query or a define is read in its caller's frame.)
            _ => continue,
        };
        if in_instance {
            continue;
        }
        if let Some(line) = started_s_line(f) {
            put(f, line, Sev::Error, format!("`started_s()` reads the evaluating instance's age: {} runs in no loop per element", f.name));
        }
    }
}

/// A task read on a loop that is no task (not spawned `for started`, not `grouped`).
fn check_task_reads(
    forms: &[&Form],
    by_name: &BTreeMap<&str, &Form>,
    started: &BTreeSet<&str>,
    grouped_names: &BTreeSet<&str>,
    put: &mut Put<'_>,
) {
    for f in forms.iter().copied() {
        let mut seen: BTreeSet<(String, String, u32)> = BTreeSet::new();
        for (kw, t, line) in task_reads(f) {
            if !seen.insert((kw.clone(), t.clone(), line)) {
                continue;
            }
            // A name no loop bears is the business of the "no tactic" check, not this one's.
            if !by_name.contains_key(t.as_str()) {
                continue;
            }
            if started.contains(t.as_str()) || grouped_names.contains(t.as_str()) {
                continue;
            }
            let prefix = format!("`{}`", TaskWord::of(&kw).expect("a task read").naming(&t));
            put(
                f,
                line,
                Sev::Error,
                format!(
                    "{prefix}: {t} holds no group (spawn it `for started`, or write `grouped`)"
                ),
            );
        }
    }
}
