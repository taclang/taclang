//! Local names: `with NAME[(p: kind, ...)][: type] [tier X] [kept] = value` (and more lines of them), the last clause
//! of a rule, goal, constraint, reaction, loop, query or define. `expand` writes each out as the query `FORM.NAME` (a
//! define below a define) that only its form reads, so the checker, the compiler and the host see ordinary forms. A
//! local of a query, define or loop sees the form's parameters: the ones it reads (also through other locals) become
//! its first parameters and are passed at each read; so does a rule's in a loop with the loop's parameter. Names bound
//! by `each`, `for` or `where` are passed as written arguments. Also here: the walk over every expression of a form.

use std::collections::{BTreeMap, BTreeSet};

use super::ast::{
    Action, Actions, Arg, Ask, Claim, Clause, Decl, Escalate, Expr, Extra, Form, FormKind, Hold,
    Local, LoopItem, MarkEnd, OptionBody, PlanEntry, Reason, Score, SpendTrigger, TwinClause,
    Wants, YieldWhen, C,
};
use super::parse::{self, ParseError};
use super::Parsed;

/// The names a text declares anywhere (what a local name may not be): name -> (what it is, file, line).
fn global_names(parsed: &[Parsed]) -> BTreeMap<String, (&'static str, String, u32)> {
    let mut out = BTreeMap::new();
    for p in parsed {
        let Ok(f) = &p.form else { continue };
        let mut add = |name: &str, what: &'static str, line: u32| {
            out.entry(name.to_string())
                .or_insert_with(|| (what, p.path.clone(), line));
        };
        if f.kind != FormKind::Binding {
            add(&f.name, f.kind.word(), f.line);
            for a in super::check::mark_actions(f) {
                if let Action::Mark { fact, line, .. } = a {
                    add(fact, "fact", *line);
                }
            }
            continue;
        }
        for c in &f.clauses {
            let C::Decl(d) = &c.c else { continue };
            match d {
                Decl::Query(qs) => qs.iter().for_each(|q| add(&q.name, "query", c.line)),
                Decl::Fact { name, .. } => add(name, "fact", c.line),
                Decl::Enum { values, .. } => {
                    values.iter().for_each(|v| add(v, "enum value", c.line))
                }
                _ => {}
            }
        }
    }
    out
}

/// The locals of a form, by its `with` clause.
fn locals_of(f: &Form) -> Option<(u32, &[Local])> {
    f.clauses.iter().find_map(|c| match &c.c {
        C::With(v) => Some((c.line, v.as_slice())),
        _ => None,
    })
}

fn err<T>(line: u32, msg: String) -> Result<T, ParseError> {
    Err(ParseError { line, msg })
}

/// The names the expressions bind (`some`, `all`, aggregates, filters).
fn expr_bound(e: &mut Expr, out: &mut BTreeSet<String>) {
    match e {
        Expr::Quant { var, .. } | Expr::Agg { var, .. } | Expr::Filter { var, .. } => {
            out.insert(var.clone());
        }
        _ => {}
    }
    for c in e.children_mut() {
        expr_bound(c, out);
    }
}

/// The names a form's clauses bind for all their expressions (`each`'s variables, `where`'s definitions).
fn form_bound(f: &Form) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for c in &f.clauses {
        match &c.c {
            C::Each(b) => out.extend(b.parts.iter().map(|p| p.var.clone())),
            C::Where(ds) => out.extend(ds.iter().map(|d| d.name.clone())),
            C::Block(_, items) => out.extend(items.iter().filter_map(|i| match i {
                LoopItem::Def(d) => Some(d.name.clone()),
                _ => None,
            })),
            _ => {}
        }
    }
    out
}

/// The `do` blocks of a form (their actions may repeat `for x in S`).
fn action_blocks(f: &mut Form) -> Vec<&mut Actions> {
    let mut out: Vec<&mut Actions> = Vec::new();
    for c in &mut f.clauses {
        match &mut c.c {
            C::Do(a) | C::Then(a) => out.push(a),
            C::Sequence(ss) => out.extend(ss.iter_mut().map(|s| &mut s.actions)),
            _ => {}
        }
    }
    out
}

/// Every name an expression reads: a single-word path or a path's first word, and a call's name, outside the
/// names the expression itself binds.
fn reads(e: &mut Expr, bound: &mut Vec<String>, out: &mut BTreeSet<String>) {
    match e {
        Expr::Path { parts, .. } => {
            if !bound.contains(&parts[0]) {
                out.insert(parts[0].clone());
            }
        }
        Expr::Call { name, .. } if !bound.contains(name) => {
            out.insert(name.clone());
        }
        _ => {}
    }
    binding_children(e, bound, &mut |c, b| reads(c, b, out));
}

/// Calls `f` on each child of `e` with the names bound around it: a quantifier's, an aggregate's and a filter's
/// variable is bound in the condition and the value, not in the set.
fn binding_children(
    e: &mut Expr,
    bound: &mut Vec<String>,
    f: &mut dyn FnMut(&mut Expr, &mut Vec<String>),
) {
    match e {
        Expr::Quant { var, set, cond, .. } | Expr::Filter { var, set, cond, .. } => {
            f(set, bound);
            bound.push(var.clone());
            f(cond, bound);
            bound.pop();
        }
        Expr::Agg { var, set, of, .. } => {
            f(set, bound);
            bound.push(var.clone());
            if let Some(o) = of {
                f(o, bound);
            }
            bound.pop();
        }
        _ => {
            for c in e.children_mut() {
                f(c, bound);
            }
        }
    }
}

/// How one form's local names are read: the form, the parameters each local takes from it, and what was read.
struct Scope {
    form: String,
    args: BTreeMap<String, Vec<String>>,
    used: BTreeSet<String>,
    error: Option<ParseError>,
}

impl Scope {
    /// Renames the reads of local names in `e` to `FORM.NAME`, passing the form's parameters.
    fn rename(&mut self, e: &mut Expr, bound: &mut Vec<String>) {
        binding_children(e, bound, &mut |c, b| self.rename(c, b));
        let (name, line, bare) = match e {
            Expr::Path { parts, line, .. } if parts.len() == 1 => (parts[0].clone(), *line, true),
            Expr::Call { name, line, .. } => (name.clone(), *line, false),
            _ => return,
        };
        if bound.contains(&name) {
            return;
        }
        let Some(params) = self.args.get(&name).cloned() else {
            return;
        };
        self.used.insert(name.clone());
        if let Some(p) = params.iter().find(|p| bound.contains(p)) {
            self.error.get_or_insert(ParseError {
                line,
                msg: format!("the local name `{name}` reads the parameter `{p}`, which is bound again here: pass it as an argument"),
            });
        }
        let full = format!("{}.{name}", self.form);
        let extra: Vec<Arg> = params
            .into_iter()
            .map(|p| Arg {
                label: None,
                e: Expr::word(p, line),
            })
            .collect();
        match e {
            Expr::Path { parts, .. } if bare && extra.is_empty() => parts[0] = full,
            Expr::Path { .. } => {
                *e = Expr::Call {
                    name: full,
                    args: extra,
                    line,
                }
            }
            Expr::Call { name, args, .. } => {
                *name = full;
                args.splice(0..0, extra);
            }
            _ => {}
        }
    }
}

/// The parameters a form's local names see: a query's, define's or loop's own; a rule's or other form's placed in a loop,
/// that loop's.
fn form_params(f: &Form, loops: &BTreeMap<String, Vec<(String, String)>>) -> Vec<(String, String)> {
    if f.kind.is_loop() || matches!(f.kind, FormKind::Define | FormKind::Query) {
        return f.typed.clone();
    }
    f.find(|c| match c {
        C::In(l) => loops.get(l).cloned(),
        _ => None,
    })
    .unwrap_or_default()
}

/// Writes out one form's local names: the form with its reads renamed, and the locals' forms.
fn expand_form(
    mut f: Form,
    loops: &BTreeMap<String, Vec<(String, String)>>,
    globals: &BTreeMap<String, (&'static str, String, u32)>,
    overridden: &BTreeSet<String>,
) -> Result<(Form, Vec<(Form, u32)>), ParseError> {
    let (with_line, mut locals) = match locals_of(&f) {
        Some((line, v)) => (line, v.to_vec()),
        None => return Ok((f, Vec::new())),
    };
    f.clauses.retain(|c| !matches!(c.c, C::With(_)));
    let kind = f.kind.word();
    let form = f.name.clone();
    if overridden.contains(&form) || f.clauses.iter().any(|c| matches!(c.c, C::Override)) {
        return err(
            with_line,
            "a form with local names cannot be overridden: write its helpers as queries".into(),
        );
    }
    let params = form_params(&f, loops);
    // the names bound in the form: its parameters and every variable
    let mut bound = form_bound(&f);
    bound.extend(f.params.iter().cloned());
    bound.extend(params.iter().map(|p| p.0.clone()));
    for a in action_blocks(&mut f) {
        bound.extend(
            a.items
                .iter()
                .filter_map(|g| g.each.as_ref().map(|e| e.0.clone())),
        );
    }
    all_exprs_mut(&mut f, &mut |e| expr_bound(e, &mut bound));
    for x in &mut locals {
        expr_bound(&mut x.body, &mut bound);
    }
    let mut names = BTreeSet::new();
    for x in &locals {
        let name = &x.name;
        if !names.insert(name.clone()) {
            return err(
                x.line,
                format!("{kind} {form} has two local names `{name}`"),
            );
        }
        if let Some((what, path, line)) = globals.get(name) {
            return err(x.line, format!("the local name `{name}` of {kind} {form} is also a {what} ({path}:{line}): choose another"));
        }
        if bound.contains(name) {
            return err(
                x.line,
                format!("the local name `{name}` is also a parameter of {kind} {form}"),
            );
        }
        if let Some((p, _)) = x.params.iter().find(|p| params.iter().any(|q| q.0 == p.0)) {
            return err(
                x.line,
                format!("the local name `{p}` is also a parameter of {kind} {form}"),
            );
        }
    }
    // the form's parameters each local reads, and the locals it reads
    let mut needs: Vec<BTreeSet<String>> = Vec::new();
    let mut calls: Vec<BTreeSet<String>> = Vec::new();
    for x in &mut locals {
        let mut got = BTreeSet::new();
        let mut own: Vec<String> = x.params.iter().map(|p| p.0.clone()).collect();
        reads(&mut x.body, &mut own, &mut got);
        needs.push(
            params
                .iter()
                .filter(|p| got.contains(&p.0))
                .map(|p| p.0.clone())
                .collect(),
        );
        calls.push(got.into_iter().filter(|n| names.contains(n)).collect());
    }
    loop {
        let mut changed = false;
        for i in 0..locals.len() {
            for called in calls[i].clone() {
                let j = locals
                    .iter()
                    .position(|x| x.name == called)
                    .expect("a local");
                for p in needs[j].clone() {
                    changed |= needs[i].insert(p);
                }
            }
        }
        if !changed {
            break;
        }
    }
    let args: BTreeMap<String, Vec<String>> = locals
        .iter()
        .zip(&needs)
        .map(|(x, need)| {
            let in_order = params
                .iter()
                .filter(|p| need.contains(&p.0))
                .map(|p| p.0.clone())
                .collect();
            (x.name.clone(), in_order)
        })
        .collect();
    let mut scope = Scope {
        form: form.clone(),
        args,
        used: BTreeSet::new(),
        error: None,
    };
    // a `for x in S` around an action binds x again for that action's reads
    for a in action_blocks(&mut f) {
        for g in &mut a.items {
            let Some((var, _)) = g.each.clone() else {
                continue;
            };
            let mut got = BTreeSet::new();
            if let Action::Call { args, .. } | Action::Group { args, .. } = &mut g.action {
                for x in args {
                    reads(&mut x.e, &mut Vec::new(), &mut got);
                }
            }
            if let Action::Mark { args, .. } = &mut g.action {
                for x in args {
                    reads(&mut x.e, &mut Vec::new(), &mut got);
                }
            }
            if let Some(Some(c)) = &mut g.guard {
                reads(c, &mut Vec::new(), &mut got);
            }
            if let Some(n) = got
                .iter()
                .find(|n| scope.args.get(*n).is_some_and(|p| p.contains(&var)))
            {
                return err(g.action.line(), format!("the local name `{n}` reads the parameter `{var}`, which is bound again here: pass it as an argument"));
            }
        }
    }
    all_exprs_mut(&mut f, &mut |e| scope.rename(e, &mut Vec::new()));
    let used_by_form = std::mem::take(&mut scope.used);
    let mut forms = Vec::new();
    for x in &mut locals {
        scope.rename(&mut x.body, &mut Vec::new());
        scope.used.clear();
    }
    if let Some(e) = scope.error.take() {
        return Err(e);
    }
    // read: by the form, or by a local that is read
    let mut read = used_by_form;
    loop {
        let more: Vec<String> = locals
            .iter()
            .zip(&calls)
            .filter(|(x, _)| read.contains(&x.name))
            .flat_map(|(_, c)| c.iter().filter(|n| !read.contains(*n)).cloned())
            .collect();
        if more.is_empty() {
            break;
        }
        read.extend(more);
    }
    // a place that names a form's action or a fact is no expression: nothing was renamed there
    let written = format!("{:?}", f.clauses);
    for x in &locals {
        let name = &x.name;
        if ["Call { name: ", "fact: ", "action: "]
            .iter()
            .any(|at| written.contains(&format!("{at}\"{name}\",")))
        {
            return err(
                x.line,
                format!(
                    "the local name `{name}` stands in a clause that takes none ({kind} {form})"
                ),
            );
        }
    }
    if let Some(x) = locals.iter().find(|x| !read.contains(&x.name)) {
        return err(
            x.line,
            format!("the local name `{}` of {kind} {form} is never read", x.name),
        );
    }
    let local_kind = if f.kind == FormKind::Define {
        FormKind::Define
    } else {
        FormKind::Query
    };
    for (x, need) in locals.into_iter().zip(needs) {
        let mut typed: Vec<(String, String)> = params
            .iter()
            .filter(|p| need.contains(&p.0))
            .cloned()
            .collect();
        typed.extend(x.params);
        let mut clauses = vec![Clause {
            line: x.line,
            c: C::Define {
                ty: x.ty,
                e: x.body,
            },
        }];
        if let Some(t) = x.tier {
            clauses.push(Clause {
                line: x.line,
                c: C::TierDefault(t),
            });
        }
        if x.kept {
            clauses.push(Clause {
                line: x.line,
                c: C::Kept,
            });
        }
        forms.push((
            Form {
                kind: local_kind,
                name: format!("{form}.{}", x.name),
                title: None,
                params: Vec::new(),
                typed,
                event: None,
                task: None,
                clauses,
                line: x.line,
            },
            x.end_line,
        ));
    }
    Ok((f, forms))
}

/// A form that reads another form's local name is refused.
fn outside_reads(parsed: &mut [Parsed]) {
    let mut locals: BTreeMap<String, (&'static str, String)> = BTreeMap::new();
    for p in parsed.iter() {
        let Ok(f) = &p.form else { continue };
        if let Some((_, v)) = locals_of(f) {
            for x in v {
                locals.insert(
                    format!("{}.{}", f.name, x.name),
                    (f.kind.word(), f.name.clone()),
                );
            }
        }
    }
    if locals.is_empty() {
        return;
    }
    for p in parsed.iter_mut() {
        let Ok(f) = &p.form else { continue };
        if f.kind == FormKind::Binding {
            continue;
        }
        let mut copy = f.clone();
        let mut bad = None;
        all_exprs_mut(&mut copy, &mut |e| {
            find_outside(e, &f.name, &locals, &mut bad);
        });
        if let Some(e) = bad {
            p.form = Err(e);
        }
    }
}

fn find_outside(
    e: &mut Expr,
    form: &str,
    locals: &BTreeMap<String, (&'static str, String)>,
    bad: &mut Option<ParseError>,
) {
    let read = match e {
        Expr::Path { parts, line, .. } if parts.len() > 1 => Some((parts.join("."), *line)),
        Expr::Call { name, line, .. } => Some((name.clone(), *line)),
        _ => None,
    };
    if let Some((name, line)) = read {
        if let Some((kind, owner)) = locals.get(&name).filter(|x| x.1 != form) {
            bad.get_or_insert(ParseError {
                line,
                msg: format!("{name} is a local name of {kind} {owner}: only that form reads it"),
            });
        }
    }
    for c in e.children_mut() {
        find_outside(c, form, locals, bad);
    }
}

/// Writes every form's local names out as forms of their own, right after their form (`parse_all`).
pub fn expand(parsed: &mut Vec<Parsed>) {
    if !parsed
        .iter()
        .any(|p| p.form.as_ref().is_ok_and(|f| locals_of(f).is_some()))
    {
        return;
    }
    outside_reads(parsed);
    let globals = global_names(parsed);
    let mut loops = BTreeMap::new();
    let mut overridden = BTreeSet::new();
    for p in parsed.iter() {
        let Ok(f) = &p.form else { continue };
        if f.kind.is_loop() {
            loops.insert(f.name.clone(), f.typed.clone());
        }
        if f.clauses.iter().any(|c| matches!(c.c, C::Override)) {
            overridden.insert(f.name.clone());
        }
    }
    let old = std::mem::take(parsed);
    for mut p in old {
        let has = p.form.as_ref().is_ok_and(|f| locals_of(f).is_some());
        if !has {
            parsed.push(p);
            continue;
        }
        let Ok(f) = p.form else {
            unreachable!("a form with locals")
        };
        match expand_form(f, &loops, &globals, &overridden) {
            Ok((f, more)) => {
                p.form = Ok(f);
                let path = p.path.clone();
                parsed.push(p);
                for (f, end_line) in more {
                    let line = f.line;
                    let head = format!("{} {}", f.kind.word(), f.name);
                    let form = parse::validate(&f).map(|_| f);
                    parsed.push(Parsed {
                        path: path.clone(),
                        line,
                        end_line,
                        head,
                        form,
                    });
                }
            }
            Err(e) => {
                p.form = Err(e);
                parsed.push(p);
            }
        }
    }
}

/// Every top-level expression of every clause of a form (its event's too). Each clause is named below, with no `_`
/// branch: a new clause cannot be left out by accident. A `decl` stands in a binding or a pattern only, which have no
/// local names, so its expressions are not visited.
pub fn all_exprs_mut(f: &mut Form, v: &mut dyn FnMut(&mut Expr)) {
    if let Some((_, args, at)) = &mut f.event {
        args.iter_mut().for_each(|a| v(&mut a.e));
        opt(at, v);
    }
    for c in &mut f.clauses {
        clause(&mut c.c, v);
    }
}

fn opt(e: &mut Option<Expr>, v: &mut dyn FnMut(&mut Expr)) {
    if let Some(x) = e {
        v(x);
    }
}

/// Every expression of an action list, for `all_exprs_mut` and a list of actions on its own.
pub(crate) fn acts(a: &mut Actions, v: &mut dyn FnMut(&mut Expr)) {
    for g in &mut a.items {
        act(&mut g.action, v);
        if let Some((_, e)) = &mut g.each {
            v(e);
        }
        if let Some(Some(e)) = &mut g.guard {
            v(e);
        }
    }
    if let Some(o) = &mut a.otherwise {
        act(o, v);
    }
}

fn act(a: &mut Action, v: &mut dyn FnMut(&mut Expr)) {
    match a {
        Action::Call { args, .. } | Action::Group { args, .. } => {
            args.iter_mut().for_each(|x| v(&mut x.e))
        }
        Action::Mark {
            args,
            value,
            confidence,
            end,
            ..
        } => {
            args.iter_mut().for_each(|x| v(&mut x.e));
            opt(value, v);
            opt(confidence, v);
            match end {
                MarkEnd::For(x) | MarkEnd::Until(x) => v(x),
                MarkEnd::Match => {}
            }
        }
        Action::Raise { at, by, .. } => {
            opt(at, v);
            v(by);
        }
        Action::Choose { options, wait, .. } => {
            options.iter_mut().for_each(|o| acts(&mut o.1, v));
            opt(wait, v);
        }
        Action::Queue { item, n, at, .. } => {
            v(at);
            opt(item, v);
            opt(n, v);
        }
        Action::Start { key, .. } => v(key),
    }
}

fn hold(h: &mut Hold, v: &mut dyn FnMut(&mut Expr)) {
    match h {
        Hold::While(e)
        | Hold::Until(e)
        | Hold::UntilClear(e)
        | Hold::For(e)
        | Hold::AtLeast(e)
        | Hold::Cooldown(e, _, _) => v(e),
        Hold::Switch { on, on_for, off } => {
            v(on);
            opt(on_for, v);
            v(off);
        }
        Hold::HeldWhileRemembered => {}
    }
}

fn claim(c: &mut Claim, v: &mut dyn FnMut(&mut Expr)) {
    c.args.iter_mut().for_each(|a| v(&mut a.e));
    opt(&mut c.max, v);
}

fn plan(p: &mut PlanEntry, v: &mut dyn FnMut(&mut Expr)) {
    p.args.iter_mut().for_each(|a| v(&mut a.e));
    opt(&mut p.using, v);
    opt(&mut p.target, v);
    v(&mut p.gain);
    opt(&mut p.spread, v);
    for x in &mut p.expects {
        v(&mut x.cond);
        opt(&mut x.within, v);
    }
    p.claims.iter_mut().for_each(|c| claim(c, v));
    opt(&mut p.when, v);
}

fn reason(r: &mut Reason, v: &mut dyn FnMut(&mut Expr)) {
    match r {
        Reason::When(e) => v(e),
        Reason::On(_) => {}
    }
}

fn extra(x: &mut Extra, v: &mut dyn FnMut(&mut Expr)) {
    if let Some((a, b)) = &mut x.margin {
        v(a);
        v(b);
    }
    opt(&mut x.trend, v);
    x.frees.iter_mut().for_each(|c| claim(c, v));
    for i in &mut x.informs {
        i.args.iter_mut().for_each(|a| v(&mut a.e));
        opt(&mut i.cond, v);
    }
}

fn escalate(e: &mut Escalate, v: &mut dyn FnMut(&mut Expr)) {
    for a in &mut e.asks {
        match a {
            Ask::Assets(e, _) => v(e),
            Ask::Authority(c) => claim(c, v),
            Ask::Decide(_) => {}
        }
    }
}

fn item(i: &mut LoopItem, v: &mut dyn FnMut(&mut Expr)) {
    match i {
        LoopItem::Def(d) => v(&mut d.e),
        LoopItem::Memory { exprs, .. } => exprs.iter_mut().for_each(v),
        LoopItem::Attend {
            at,
            value,
            urgency,
            when,
            ..
        } => {
            v(at);
            opt(value, v);
            opt(urgency, v);
            v(when);
        }
        LoopItem::Plan(p) => plan(p, v),
        LoopItem::Expect(x) => {
            v(&mut x.cond);
            opt(&mut x.within, v);
        }
        LoopItem::Transition(a) => act(a, v),
        LoopItem::Continue(c, x) => {
            v(c);
            extra(x, v);
        }
        LoopItem::Abort(r, x) => {
            reason(r, v);
            extra(x, v);
        }
        LoopItem::Change(r, p, x) => {
            reason(r, v);
            plan(p, v);
            extra(x, v);
        }
        LoopItem::Propose(r, p, x) => {
            reason(r, v);
            opt(&mut p.deficit, v);
            for o in &mut p.options {
                match &mut o.body {
                    OptionBody::Action(a) => act(a, v),
                    OptionBody::Plan(p) => plan(p, v),
                    OptionBody::Escalate(e) => escalate(e, v),
                }
                opt(&mut o.cost, v);
                opt(&mut o.effect, v);
            }
            if let Some((_, max)) = &mut p.from {
                opt(max, v);
            }
            extra(x, v);
        }
        LoopItem::Record {
            every, keep, max, ..
        } => {
            opt(every, v);
            v(keep);
            opt(max, v);
        }
    }
}

fn yield_when(y: &mut YieldWhen, v: &mut dyn FnMut(&mut Expr)) {
    v(&mut y.cond);
    y.more.iter_mut().for_each(|m| yield_when(m, v));
}

fn pairs(p: &mut [(String, Expr)], v: &mut dyn FnMut(&mut Expr)) {
    p.iter_mut().for_each(|x| v(&mut x.1));
}

fn clause(c: &mut C, v: &mut dyn FnMut(&mut Expr)) {
    match c {
        C::GiveBy(e, c) | C::AssignBy(e, c) => {
            v(e);
            opt(c, v);
        }
        C::With(locals) => locals.iter_mut().for_each(|x| v(&mut x.body)),
        C::Fix { filter, value, .. } => {
            opt(filter, v);
            v(value);
        }
        C::RoleMax(e, _)
        | C::Define { e, .. }
        | C::When(e)
        | C::Cap(_, e)
        | C::Relax(e)
        | C::Enabled(e)
        | C::MinUntil(e)
        | C::Max(e)
        | C::Pick(e)
        | C::SwitchMargin(e)
        | C::Inertia(e)
        | C::SoftUntil(e)
        | C::Lends(e, _)
        | C::Pace(e)
        | C::Leaves(e)
        | C::Within(e)
        | C::Cycle(e)
        | C::DepthMax(e)
        | C::Gain(e)
        | C::Threatens(e) => v(e),
        C::Yields(e) | C::Min(e) | C::EndsStop(e) | C::Alloc(_, e) => opt(e, v),
        C::Where(ds) => ds.iter_mut().for_each(|d| v(&mut d.e)),
        C::Do(a) | C::Then(a) => acts(a, v),
        C::Ladder(rs) => {
            for r in rs {
                act(&mut r.action, v);
                v(&mut r.cond);
                if let Some(c) = &mut r.claim {
                    claim(c, v);
                }
            }
        }
        C::Sequence(ss) => {
            for s in ss {
                acts(&mut s.actions, v);
                s.holds.iter_mut().for_each(|h| hold(h, v));
            }
        }
        C::Hold(h) => hold(h, v),
        C::Claims(cs) => cs.iter_mut().for_each(|c| claim(c, v)),
        C::Critical(_, e) => opt(e, v),
        C::Each(b) => {
            for p in &mut b.parts {
                v(&mut p.set);
                opt(&mut p.filter, v);
            }
        }
        C::Score(Score::Plain(e)) => v(e),
        C::Score(Score::Considered { weight, items }) => {
            opt(weight, v);
            items.iter_mut().for_each(|i| v(&mut i.1));
        }
        C::Wants(Wants::Some { alts, .. }) => {
            for w in alts {
                w.parts.iter_mut().for_each(|p| v(&mut p.0));
                if let Some(u) = &mut w.until {
                    v(&mut u.0);
                }
            }
        }
        C::Wants(Wants::None | Wants::Rest) => {}
        C::TaskYields { when, .. } => {
            if let Some(y) = when {
                yield_when(y, v);
            }
        }
        C::TogetherAt {
            r,
            at,
            share,
            until,
        } => {
            v(r);
            opt(at, v);
            opt(share, v);
            opt(until, v);
        }
        C::Hands { key, .. } => v(key),
        C::Sub(subs) => subs
            .iter_mut()
            .for_each(|s| s.1.iter_mut().for_each(|a| v(&mut a.e))),
        C::Throttle(d, on) => {
            v(d);
            on.iter_mut().for_each(v);
        }
        C::Refuse { filter, .. } => opt(filter, v),
        C::Budget(p) | C::Goals(p) | C::Weights(p) | C::Subtasks(p) => pairs(p, v),
        C::Spend {
            trigger,
            dur,
            unless,
            ..
        } => {
            match trigger {
                SpendTrigger::Above(e) | SpendTrigger::When(e) => v(e),
            }
            opt(dur, v);
            opt(unless, v);
        }
        C::Block(_, items) => items.iter_mut().for_each(|i| item(i, v)),
        C::Spawn {
            args, for_, budget, ..
        } => {
            args.iter_mut().for_each(|a| v(&mut a.e));
            opt(for_, v);
            pairs(budget, v);
        }
        C::Temporal {
            cond, within, then, ..
        } => {
            v(cond);
            opt(within, v);
            opt(then, v);
        }
        C::Twin(TwinClause::Use { args, .. }) => args.iter_mut().for_each(v),
        C::Twin(TwinClause::Split(_) | TwinClause::Title(_) | TwinClause::Later(_)) => {}
        C::Scope(_)
        | C::In(_)
        | C::Priority(_)
        | C::Rules(_)
        | C::PriorityAs(_)
        | C::Fill(_)
        | C::Covers(_)
        | C::Takes { .. }
        | C::Override
        | C::Together(_)
        | C::Grouped
        | C::Rescues
        | C::Soft
        | C::SoftExcept(_)
        | C::YieldsNeverTo(_)
        | C::TakesFree
        | C::Trims
        | C::Serves(_)
        | C::Runs(_)
        | C::Wakes(_)
        | C::Ordering(_)
        | C::Checked(_)
        | C::Owns { .. }
        | C::TierDefault(_)
        | C::Kept
        | C::Squad(_)
        | C::Decl(_) => {}
    }
}
