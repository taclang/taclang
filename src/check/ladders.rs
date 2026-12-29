//! Ladders and movement in the checker: the binding's subset of the whole language and check 51, the movement patterns'
//! arguments, the `ladder` clause and check 52, the patterns' preconditions, check 53.

use super::*;
use crate::compile::without_lines;

/// The movement patterns: name, positional arguments, labels, the signature as the message shows it. A labelled
/// argument may also be given in its place after the positional ones.
pub const MOVEMENT: [(&str, usize, &[&str], &str); 15] = [
    ("standoff", 2, &[], "standoff(g, x)"),
    ("flank", 2, &[], "flank(g, x)"),
    ("withdraw", 1, &["to"], "withdraw(g, to: P)"),
    ("concentrate", 1, &["at"], "concentrate(g, at: P)"),
    ("offset", 1, &["from"], "offset(g, from: S)"),
    ("disengage", 1, &["to"], "disengage(g, to: P)"),
    (
        "spread",
        1,
        &["against", "apart"],
        "spread(g, against: S [, apart: d])",
    ),
    ("fall_back", 1, &["from"], "fall_back(g [, from: S])"),
    ("screen", 1, &["for", "from"], "screen(g, for: h, from: S)"),
    (
        "concave",
        1,
        &["facing", "at"],
        "concave(g, facing: x [, at: P])",
    ),
    (
        "pincer",
        3,
        &["window", "along"],
        "pincer(g1, g2, x, window: w [, along: (r1, r2)])",
    ),
    (
        "hit_and_run",
        2,
        &["window", "to"],
        "hit_and_run(g, x, window: w, to: P)",
    ),
    ("bait", 2, &["into"], "bait(g, x, into: P)"),
    ("feint", 1, &["at", "spend"], "feint(g, at: P, spend: v)"),
    (
        "chase",
        2,
        &["leash", "from"],
        "chase(g, x, leash: d [, from: A])",
    ),
];

/// What each pattern's reference text reads: a pattern realised `by text` needs each of them
/// from the binding (check 51).
pub const PATTERN_READS: [(&str, &[&str]); 15] = [
    ("standoff", &["engage_time", "cooldown_left", "threat"]),
    ("flank", &["defender_multiplier", "threat"]),
    ("withdraw", &["reach", "threat"]),
    ("concentrate", &["arrival"]),
    ("offset", &["engage_time", "reach"]),
    ("disengage", &["threat"]),
    ("spread", &["threat"]),
    ("fall_back", &["fallback_points", "threat"]),
    ("screen", &["arrival"]),
    ("concave", &["engage_cap", "frontage", "threat"]),
    ("pincer", &["arriving_value", "arrival", "threat"]),
    ("hit_and_run", &["engage_time", "threat"]),
    ("bait", &["threat"]),
    ("feint", &["threat"]),
    ("chase", &["closing", "threat"]),
];

/// The clauses a subset may list: the words that start them, a duration clause by its kind, a loop block's items by
/// their keyword. Multi-word clauses are written with `_` (`priority_as`, `switch_margin`, `at_least`, `depth_max`).
pub const CLAUSE_NAMES: [&str; 102] = [
    "enabled",
    "scope",
    "in",
    "priority",
    "priority_as",
    "give",
    "fix",
    "fill",
    "max",
    "yields",
    "when",
    "where",
    "do",
    "ladder",
    "cap",
    "relax",
    "sequence",
    "while",
    "until",
    "for",
    "at_least",
    "cooldown",
    "switch",
    "held",
    "claims",
    "then",
    "covers",
    "critical",
    "each",
    "score",
    "wants",
    "min",
    "pick",
    "switch_margin",
    "inertia",
    "together",
    "sub",
    "assign",
    "throttle",
    "within",
    "refuse",
    "cycle",
    "serves",
    "runs",
    "wakes",
    "budget",
    "goals",
    "weights",
    "observe",
    "orient",
    "decide",
    "act",
    "assess",
    "spawn",
    "subtasks",
    "ordering",
    "depth_max",
    "always",
    "never",
    "checked",
    "pool",
    "order",
    "keep",
    "take",
    "rest",
    "gain",
    "threatens",
    "attend",
    "plan",
    "expect",
    "remember",
    "tally",
    "report",
    "continue",
    "abort",
    "change",
    "record",
    "propose",
    "escalate",
    "inform",
    // The declarations a binding's runtime must run, and a form's `takes`.
    "bands",
    "responses",
    "policy",
    "takes",
    // The `query` form.
    "query",
    // A tactic's task clauses.
    "grouped",
    "rescues",
    "lends",
    "pace",
    "leaves",
    "hands",
    // a task's soft `wants`, its `takes free` and its `trims`.
    "soft",
    "takes_free",
    "trims",
    // a first group's value floor and a conditional yield.
    "min_until",
    "yields_when",
    // a query kept per argument tuple and a squad tactic's missions.
    "kept",
    "squad",
    // a soft task's held members and takers and a refused taker.
    "soft_except",
    "soft_until",
    "yields_never_to",
    // a tactic's end action.
    "ends",
];

/// The core terms that read the game besides the core reads and queries: memory reads, draws, routes, choices, and the
/// operations `id` and `rank_in` (`core_read` adds `values`). A subset lists the ones it accepts among its reads.
pub const CORE_TERMS: [&str; 18] = [
    "draw",
    "route",
    "since",
    "interp",
    "freshness",
    "gap",
    "keys",
    "first",
    "any",
    "rate",
    "last",
    "after",
    "typical_gap",
    "unanswered",
    "choose",
    "logset",
    "id",
    "rank_in",
];

pub fn movement(
    name: &str,
) -> Option<&'static (&'static str, usize, &'static [&'static str], &'static str)> {
    MOVEMENT.iter().find(|m| m.0 == name)
}

/// Is `name` a read of the core (a core read, query, memory term or operation; not a math function or `count`)?
pub fn core_read(name: &str) -> bool {
    // The task reads (`Ck::task_read` types them).
    TaskWord::of(name).is_some()
        || CORE_READS.iter().any(|r| r.0 == name)
        || (CORE_QUERIES.contains(&name) && !OPS.contains(&name) && name != "count")
        || CORE_TERMS.contains(&name)
        || name == "values"
        || super::assess::TERMS.contains(&name)
        || super::tables::TERMS.contains(&name)
}

/// A duration clause's name in a subset.
pub fn hold_word(h: &Hold) -> &'static str {
    match h {
        Hold::While(_) => "while",
        Hold::Until(_) | Hold::UntilClear(_) => "until",
        Hold::For(_) => "for",
        Hold::AtLeast(_) => "at_least",
        Hold::Cooldown(..) => "cooldown",
        Hold::Switch { .. } => "switch",
        Hold::HeldWhileRemembered => "held",
    }
}

/// A clause's name in a subset (`None`: a declaration, a define's body).
pub fn clause_word(c: &C) -> Option<&str> {
    Some(match c {
        C::Scope(_) => "scope",
        C::In(_) => "in",
        C::Priority(_) => "priority",
        C::Rules(_) => "rules",
        C::With(_) => "with",
        C::PriorityAs(_) => "priority_as",
        C::GiveBy(..) => "give",
        C::Fix { .. } => "fix",
        C::Fill(_) => "fill",
        C::RoleMax(..) | C::Max(_) => "max",
        C::Yields(_) => "yields",
        C::When(_) => "when",
        C::Where(_) => "where",
        C::Do(_) => "do",
        C::Ladder(_) => "ladder",
        C::Cap(..) => "cap",
        C::Relax(_) => "relax",
        C::Sequence(_) => "sequence",
        C::Hold(h) => hold_word(h),
        C::Claims(_) => "claims",
        C::EndsStop(_) => "ends",
        C::Then(_) => "then",
        C::Covers(_) => "covers",
        C::Critical(..) => "critical",
        C::Takes { .. } => "takes",
        C::Each(_) => "each",
        C::Enabled(_) => "enabled",
        C::Override | C::Twin(_) => return None,
        C::Score(_) => "score",
        C::Wants(_) => "wants",
        C::Min(_) => "min",
        C::MinUntil(_) => "min_until",
        C::Pick(_) => "pick",
        C::SwitchMargin(_) => "switch_margin",
        C::Inertia(_) => "inertia",
        C::Together(_) => "together",
        C::Grouped => "grouped",
        C::Rescues => "rescues",
        C::Soft => "soft",
        C::SoftExcept(_) => "soft_except",
        C::SoftUntil(_) => "soft_until",
        C::YieldsNeverTo(_) => "yields_never_to",
        C::TakesFree => "takes_free",
        C::Trims => "trims",
        C::TaskYields { .. } => "yields",
        C::Lends(..) => "lends",
        C::Pace(_) => "pace",
        C::Leaves(_) => "leaves",
        C::TogetherAt { .. } => "together",
        C::Hands { .. } => "hands",
        C::Sub(_) => "sub",
        C::AssignBy(..) => "assign",
        C::Throttle(..) => "throttle",
        C::Within(_) => "within",
        C::Refuse { .. } => "refuse",
        C::Cycle(_) => "cycle",
        C::Serves(_) => "serves",
        C::Runs(_) => "runs",
        C::Wakes(_) => "wakes",
        C::Budget(_) => "budget",
        C::Goals(_) => "goals",
        C::Weights(_) => "weights",
        C::Block(kw, _) => kw,
        C::Spawn { .. } => "spawn",
        C::Subtasks(_) => "subtasks",
        C::Ordering(_) => "ordering",
        C::DepthMax(_) => "depth_max",
        C::Temporal { kw, .. } => kw,
        C::Checked(_) => "checked",
        C::Alloc(w, _) => w,
        C::Gain(_) => "gain",
        C::Threatens(_) => "threatens",
        C::Kept => "kept",
        C::Squad(_) => "squad",
        // (A spend line exists only where the binding declares resources: always in its subset.)
        C::Define { .. } | C::Decl(_) | C::Spend { .. } | C::Owns { .. } | C::TierDefault(_) => {
            return None
        }
    })
}

/// A loop block item's name in a subset (`None`: an `observe` definition or an `act` block's action, read as itself).
pub fn item_word(i: &LoopItem) -> Option<&str> {
    Some(match i {
        LoopItem::Def(_) | LoopItem::Transition(_) => return None,
        LoopItem::Memory { kw, .. } => kw,
        LoopItem::Attend { .. } => "attend",
        LoopItem::Plan(_) => "plan",
        LoopItem::Expect(_) => "expect",
        LoopItem::Continue(..) => "continue",
        LoopItem::Abort(..) => "abort",
        LoopItem::Change(..) | LoopItem::Propose(..) => "change",
        LoopItem::Record { .. } => "record",
    })
}

/// An expression's shape without its lines (to compare two expressions written apart).
pub fn shape(e: &Expr) -> String {
    without_lines(&format!("{e:?}"))
}

/// The top-level conjuncts of a condition.
fn conjuncts(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::Bin {
            op: BinOp::And,
            l,
            r,
            ..
        } => {
            let mut v = conjuncts(l);
            v.extend(conjuncts(r));
            v
        }
        _ => vec![e],
    }
}

impl Ck<'_> {
    /// Check 51: a core feature outside the binding's subset is an error. `what`: `actions`, `reads` or `clauses`.
    pub(super) fn subset_feature(&mut self, what: &str, name: &str, line: u32) {
        self.used.insert((what.to_string(), name.to_string()));
        let Some(s) = &self.cx.b.subset else { return };
        let (has, kind, hint) = match what {
            "actions" => (s.actions.contains(name), "a core action", "use the binding's commands, or add it to `subset actions` where the binding's executor implements it".to_string()),
            "reads" => (s.reads.contains(name), "a core read", "read the binding's queries, or add it to `subset reads` where the game provides it".to_string()),
            _ => (s.clauses.contains(name), "a clause", "write the form without it, or add it to `subset clauses` where the binding's runtime supports it".to_string()),
        };
        if !has {
            let msg = format!(
                "`{name}` is {kind} outside {}'s subset (its {what}: {}); {hint}",
                self.cx.b.label(),
                s.listed(what)
            );
            self.check_err(line, 51, msg);
        }
    }

    /// An action call: a movement pattern's arguments against its signature, and the subset: a movement pattern needs a
    /// `movement` line, any other core action the subset's actions; the binding's commands and tasks are its own.
    pub(super) fn core_action(&mut self, name: &str, args: &[Arg], line: u32) {
        if self.cx.b.has("command", name) || self.cx.tasks.contains(name) {
            return;
        }
        if let Some(&(_, pos, labels, sig)) = movement(name) {
            let mut n = 0;
            for a in args {
                match &a.label {
                    Some(l) if !labels.contains(&l.as_str()) => self.err(
                        line,
                        Class::Type,
                        format!("`{name}` has no argument `{l}` (`{sig}`)"),
                    ),
                    Some(_) => {}
                    None => n += 1,
                }
            }
            if n > pos + labels.len() {
                self.err(
                    line,
                    Class::Type,
                    format!(
                        "`{name}` takes at most {} arguments in place, given {n} (`{sig}`)",
                        pos + labels.len()
                    ),
                );
            }
            self.used.insert(("movement".into(), name.to_string()));
            let Some(s) = &self.cx.b.subset else { return };
            // (A pattern `by command` the executor maps no command for is not refused here: a form using it gets the
            // compiler's note "the action ... is not implemented by the binding's executor", as any unmapped action.)
            if !s.movement.contains_key(name) {
                let msg = format!(
                    "`{name}` is a movement pattern {} does not support (it supports: {}); write the movement with the binding's commands, or declare `movement {name} by ...` in the binding where its mechanics allow it",
                    self.cx.b.label(),
                    s.listed("movement")
                );
                self.check_err(line, 51, msg);
            }
            return;
        }
        if CORE_ACTIONS.contains(&name) {
            self.subset_feature("actions", name, line);
        }
    }

    /// Check 51 over a form's clauses and its loop blocks' items.
    pub(super) fn clause_features(&mut self, f: &Form) {
        for c in &f.clauses {
            if let Some(w) = clause_word(&c.c) {
                self.subset_feature("clauses", w, c.line);
            }
            if let C::Block(_, items) = &c.c {
                for i in items {
                    let line = match i {
                        LoopItem::Def(d) => d.line,
                        LoopItem::Memory { line, .. }
                        | LoopItem::Attend { line, .. }
                        | LoopItem::Record { line, .. } => *line,
                        LoopItem::Plan(p) | LoopItem::Change(_, p, _) => p.line,
                        LoopItem::Propose(_, p, _) => p.line,
                        LoopItem::Expect(x) => x.line,
                        _ => c.line,
                    };
                    if let Some(w) = item_word(i) {
                        self.subset_feature("clauses", w, line);
                    }
                    // A proposal and reports up are clauses of their own in a subset.
                    if let LoopItem::Propose(..) = i {
                        self.subset_feature("clauses", "propose", line);
                    }
                    if let LoopItem::Continue(_, x)
                    | LoopItem::Abort(_, x)
                    | LoopItem::Change(_, _, x)
                    | LoopItem::Propose(_, _, x) = i
                    {
                        for inf in &x.informs {
                            self.subset_feature("clauses", "inform", inf.line);
                        }
                    }
                }
            }
        }
    }

    /// A `ladder` with its `cap`s and `relax` and check 52.
    pub(super) fn ladder(&mut self, f: &Form, rungs: &[Rung]) {
        for r in rungs {
            self.action(&r.action);
            let t = self.expr(&r.cond);
            self.want_bool(&t, r.line, "a rung's condition");
            if let Some(c) = &r.claim {
                self.claims(std::slice::from_ref(c));
            }
        }
        let names: Vec<String> = rungs.iter().map(|r| rung_name(&r.action)).collect();
        let mut relax = false;
        for c in &f.clauses {
            match &c.c {
                C::Cap(a, cond) => {
                    let t = self.expr(cond);
                    self.want_bool(&t, c.line, "a cap's condition");
                    if !names.contains(a) {
                        self.check_err(
                            c.line,
                            52,
                            format!(
                                "`cap {a}` names no rung of the ladder (its rungs: {})",
                                names.join(", ")
                            ),
                        );
                    }
                }
                C::Relax(d) => {
                    relax = true;
                    self.want_time(d, "`relax after`");
                }
                _ => {}
            }
        }
        let line = f
            .clauses
            .iter()
            .find(|c| matches!(c.c, C::Ladder(_)))
            .map_or(f.line, |c| c.line);
        if !relax {
            self.check_warn(line, 52, "a ladder with no `relax after`: it steps back as soon as a rung's condition fails, and can flip every think (check 2)");
        }
        let defs = where_defs(f);
        for r in rungs {
            if !reads_time(&r.cond, &defs, self.cx.b, 0) {
                self.check_warn(r.line, 52, format!("the rung `{}` is keyed to a sighting: its condition reads no time (`exposure_time`, `engage_time`, `arrival`, `threat ... within`)", rung_name(&r.action)));
            }
            if conjuncts(&r.cond).len() < 2 {
                self.check_warn(r.line, 52, format!("the rung `{}` enters on a single indication: its condition is no conjunction of two reads", rung_name(&r.action)));
            }
        }
        // A dead rung: a deeper rung whose threshold on the same time read is not below a shallower one's.
        let th: Vec<Vec<(String, String, f64)>> =
            rungs.iter().map(|r| self.thresholds(&r.cond)).collect();
        for i in 1..rungs.len() {
            for j in 0..i {
                for (l1, rest1, v1) in &th[i] {
                    for (l2, rest2, v2) in &th[j] {
                        if l1 == l2 && rest1 == rest2 && v1 >= v2 {
                            self.check_warn(rungs[i].line, 52, format!("the rung `{}` is dead: its threshold is not below the shallower rung `{}`'s on the same time (check 8)", names[i], names[j]));
                        }
                    }
                }
            }
        }
        // A rung skipped by the cycle: the form's loop thinks less often than the smallest gap between two thresholds.
        if let Some(cycle) = self.loop_cycle(f) {
            let mut gap: Option<f64> = None;
            for i in 0..rungs.len() {
                for j in 0..i {
                    for (l1, rest1, v1) in &th[i] {
                        for (l2, rest2, v2) in &th[j] {
                            if l1 == l2 && rest1 == rest2 && rest1.is_empty() {
                                let g = (v1 - v2).abs();
                                gap = Some(gap.map_or(g, |x: f64| x.min(g)));
                            }
                        }
                    }
                }
            }
            if let Some(g) = gap.filter(|g| cycle > *g) {
                self.check_warn(line, 52, format!("the ladder's loop thinks every {cycle} s, longer than the smallest gap between two rungs' thresholds ({g} s): a rung can be skipped"));
            }
        }
        // Blocked escalation: a form claiming `command(...)` at an equal or higher priority with a dwell.
        let claims_command = f
            .clauses
            .iter()
            .any(|c| matches!(&c.c, C::Claims(cs) if cs.iter().any(|x| x.name == "command")));
        if let (true, Some(p)) = (claims_command, f.priority()) {
            for g in self.cx.all.iter().filter(|g| g.name != f.name) {
                let gc = g.clauses.iter().any(
                    |c| matches!(&c.c, C::Claims(cs) if cs.iter().any(|x| x.name == "command")),
                );
                let dwell = g.holds().iter().any(|h| {
                    matches!(
                        h,
                        Hold::AtLeast(_)
                            | Hold::For(_)
                            | Hold::Switch {
                                on_for: Some(_),
                                ..
                            }
                    )
                });
                if gc && dwell && g.priority().is_some_and(|q| q <= p) {
                    self.check_warn(line, 52, format!("`{}` claims `command(...)` at P{} with a dwell: the ladder's escalation waits for it (give the ladder the higher priority)", g.name, g.priority().unwrap_or(0)));
                }
            }
        }
    }

    /// A rung condition's thresholds on a time: (the compared read's shape, the threshold's non-constant factors' shapes,
    /// the constant product of its parameters in the first data set). Only `x <= t`, `x < t`, `t >= x`, `t > x`.
    fn thresholds(&self, cond: &Expr) -> Vec<(String, String, f64)> {
        let mut out = Vec::new();
        for c in conjuncts(cond) {
            let (x, t) = match c {
                Expr::Bin {
                    op: BinOp::Le | BinOp::Lt,
                    l,
                    r,
                    ..
                } => (l, r),
                Expr::Bin {
                    op: BinOp::Ge | BinOp::Gt,
                    l,
                    r,
                    ..
                } => (r, l),
                _ => continue,
            };
            let mut rest = Vec::new();
            let mut k = 1.0;
            let mut ok = false;
            self.factors(t, &mut rest, &mut k, &mut ok);
            if ok {
                rest.sort();
                out.push((shape(x), rest.join("*"), k));
            }
        }
        out
    }

    fn factors(&self, e: &Expr, rest: &mut Vec<String>, k: &mut f64, ok: &mut bool) {
        match e {
            Expr::Bin {
                op: BinOp::Mul,
                l,
                r,
                ..
            } => {
                self.factors(l, rest, k, ok);
                self.factors(r, rest, k, ok);
            }
            Expr::Path { parts, .. } if parts.len() >= 2 && self.var(&parts[0]).is_none() => {
                match self.param_value(parts) {
                    Some(v) => {
                        *k *= v;
                        *ok = true;
                    }
                    None => rest.push(shape(e)),
                }
            }
            _ => rest.push(shape(e)),
        }
    }

    /// A parameter's value in the first data set (`section.level.key`: the first level's).
    pub(super) fn param_value(&self, parts: &[String]) -> Option<f64> {
        let key = if parts.len() == 3 && parts[1] == "level" {
            format!("{}.{}.{}", parts[0], self.cx.b.levels.first()?, parts[2])
        } else {
            parts.join(".")
        };
        self.cx.params.first()?.1.get(&key).copied()
    }

    /// The cycle in seconds of the loop a form is placed in (`in L`), where it is a parameter.
    fn loop_cycle(&self, f: &Form) -> Option<f64> {
        let l = f.find(|c| {
            if let C::In(l) = c {
                Some(l.clone())
            } else {
                None
            }
        })?;
        let lf = self
            .cx
            .all
            .iter()
            .find(|g| g.name == l && g.kind.is_loop())?;
        match lf.find(|c| {
            if let C::Cycle(e) = c {
                Some(e.clone())
            } else {
                None
            }
        })? {
            Expr::Path { parts, .. } if parts.len() >= 2 => self.param_value(&parts),
            _ => None,
        }
    }

    /// Check 53 (warnings): the movement patterns' preconditions, over every action of the form.
    pub(super) fn pattern_preconditions(&mut self, f: &Form) {
        let defs = where_defs(f);
        let mut calls: Vec<(&String, &Vec<Arg>, u32)> = Vec::new();
        for a in all_actions(f) {
            if let Action::Call { name, args, line } = a {
                calls.push((name, args, *line));
            }
        }
        fn label<'a>(args: &'a [Arg], l: &str) -> Option<&'a Expr> {
            args.iter()
                .find(|a| a.label.as_deref() == Some(l))
                .map(|a| &a.e)
        }
        for (name, args, line) in calls {
            if self.cx.b.has("command", name) {
                continue;
            }
            match name.as_str() {
                "chase" if label(args, "leash").is_none() => self.check_warn(line, 53, "a `chase` with no `leash`: it follows into the opponent's reach (a bait's opening)"),
                "hit_and_run" if label(args, "window").is_none() => self.check_warn(line, 53, "a `hit_and_run` with no `window`: it stays until the answer arrives"),
                "pincer" => {
                    if label(args, "window").is_none() {
                        self.check_warn(line, 53, "a `pincer` with no `window`: its arms are not timed to arrive together");
                    }
                    if let (Some(a), Some(b)) = (args.first(), args.get(1)) {
                        if a.label.is_none() && b.label.is_none() && shape(&a.e) == shape(&b.e) {
                            self.check_warn(line, 53, "a `pincer` whose two arms can hold the same units");
                        }
                    }
                }
                "screen" => {
                    if let (Some(g), Some(h)) = (args.first().filter(|a| a.label.is_none()), label(args, "for")) {
                        if shape(&g.e) == shape(h) {
                            self.check_warn(line, 53, "a `screen` whose screen and protected group can hold the same units");
                        }
                    }
                }
                "bait" => {
                    let own = |e: &Expr| e.any(&|x| matches!(x, Expr::Call { name, args, .. } if name == "own_reach" || name == "refuge" || (name == "threat" && args.get(1).is_some_and(|a| a.e.is_word("self")))));
                    let ok = label(args, "into").is_some_and(|p| own(p) || p.any(&|x| x.name().is_some_and(|w| defs.get(w).is_some_and(own))));
                    if !ok {
                        self.check_warn(line, 53, "a `bait` whose `into:` is not read through own threat or `own_reach`: the pursuit may not meet own effect");
                    }
                }
                "spread" if !self.cx.b.abilities.values().any(|(a, _)| matches!(a.target, Some(AbTarget::Area { .. }))) => {
                    self.check_warn(line, 53, "a `spread` in a binding that declares no area effect (no ability with `target area`): it is dead");
                }
                "offset" | "standoff" => {
                    let by_text = self.cx.b.subset.as_ref().is_some_and(|s| s.movement.get(name.as_str()).is_some_and(|m| m.0 == "text"));
                    let cooldown = self.cx.b.abilities.values().filter_map(|(a, _)| a.cooldown.as_ref()).filter_map(|(e, _)| if let Expr::Path { parts, .. } = e { self.param_value(parts) } else { None }).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.min(v))));
                    if let (true, Some(c), Some(cd)) = (by_text, self.loop_cycle(f), cooldown) {
                        if c > cd {
                            self.check_warn(line, 53, format!("`{name}` runs by text in a loop thinking every {c} s, longer than the shortest cooldown ({cd} s): it misses the steps between uses"));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The binding's subset lines (check 51): each name a word of its category; a pattern `by text` whose reference
    /// text reads what the binding does not provide.
    pub(super) fn subset_decl(&mut self, d: &Decl, line: u32) {
        match d {
            Decl::Subset { what, names } => {
                for n in names {
                    let ok = match what.as_str() {
                        "actions" => {
                            CORE_ACTIONS.contains(&n.as_str())
                                || matches!(
                                    n.as_str(),
                                    "mark"
                                        | "raise"
                                        | "choose"
                                        | "merge"
                                        | "join"
                                        | "release"
                                        | "queue"
                                )
                        }
                        "reads" => core_read(n),
                        _ => CLAUSE_NAMES.contains(&n.as_str()),
                    };
                    if movement(n).is_some() && what == "actions" {
                        self.check_err(line, 51, format!("`{n}` is a movement pattern: declare it `movement {n} by standing|command|text`"));
                    } else if !ok {
                        self.check_err(
                            line,
                            51,
                            format!(
                                "`subset {what}`: `{n}` is no core {} of Taclang",
                                &what[..what.len() - 1]
                            ),
                        );
                    }
                }
            }
            Decl::Movement(v) => {
                for (n, how) in v {
                    if movement(n).is_none() {
                        self.check_err(
                            line,
                            51,
                            format!(
                                "`movement {n}`: no movement pattern of Taclang ({})",
                                MOVEMENT.iter().map(|m| m.0).collect::<Vec<_>>().join(", ")
                            ),
                        );
                        continue;
                    }
                    if how == "text" {
                        let reads = PATTERN_READS
                            .iter()
                            .find(|p| p.0 == n)
                            .map_or(&[][..], |p| p.1);
                        let b = self.cx.b;
                        for r in reads {
                            let has = b.queries.contains_key(*r)
                                || b.defines.contains_key(*r)
                                || b.subset.as_ref().is_some_and(|s| s.reads.contains(*r));
                            if !has {
                                self.check_err(line, 51, format!("`movement {n} by text`: its reference text reads `{r}`, which the binding does not provide"));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// A rung's name: its action's.
fn rung_name(a: &Action) -> String {
    match a {
        Action::Call { name, .. } | Action::Group { kind: name, .. } => name.clone(),
        Action::Mark { fact, .. } => fact.clone(),
        Action::Raise { goal, .. } => goal.clone(),
        Action::Choose { name, .. } => name.clone(),
        Action::Queue { op, .. } => format!("queue {}", op.word()),
        Action::Start { tactic, .. } => format!("start {tactic}"),
    }
}

/// A form's `where` definitions without parameters, by name.
fn where_defs(f: &Form) -> BTreeMap<String, Expr> {
    let mut m = BTreeMap::new();
    for c in &f.clauses {
        if let C::Where(ds) = &c.c {
            for d in ds.iter().filter(|d| d.params.is_empty()) {
                m.insert(d.name.clone(), d.e.clone());
            }
        }
    }
    m
}

/// Does a condition read a time of arrival: `exposure_time`, `engage_time`, `arrival`, `threat(..., within: d)`,
/// through the form's definitions and the defines?
fn reads_time(e: &Expr, defs: &BTreeMap<String, Expr>, b: &Binding, depth: u8) -> bool {
    if depth > 8 {
        return false;
    }
    let lib = library();
    e.any(&|x| match x {
        Expr::Call { name, args, .. } => {
            matches!(name.as_str(), "exposure_time" | "engage_time" | "arrival")
                || (name == "threat" && args.iter().any(|a| a.label.as_deref() == Some("within")))
                || b.defines
                    .get(name)
                    .or_else(|| lib.get(name))
                    .is_some_and(|d| reads_time(&d.e, defs, b, depth + 1))
        }
        Expr::Path { parts, .. } if parts.len() == 1 => defs
            .get(&parts[0])
            .is_some_and(|d| reads_time(d, defs, b, depth + 1)),
        _ => false,
    })
}
