//! Twins: a rule or goal copied for a subset of its units into another loop, written once.
//!
//! A **declaration** names how the copies are made:
//!
//! ```text
//! twin lead(Who, Where, Work) "the leader's share of a worker job"
//!   split    is_leader
//!   in       leader_loop
//!   title    "(the leader's share) {title}"
//!   when     lead_takes(Who, Where, Work)
//!   later    "the leader declines {job}"
//!   do       note(unit: Who, as: lead_why(Who, Where, Work), at: Where)
//! ```
//!
//! and a **job** (a rule or a goal) names the declaration with its own arguments: `twin lead(W, pos(X), 30 s)`, or
//! `twin lead` alone for the copy without the weighing. Right after parsing (`parse_all`, before every other stage) the
//! job is replaced by three forms, in this order and at the job's place in the texts:
//!
//! 1. **the job** without its `twin` clause;
//! 2. **the copy** `NAME_JOB` (`lead_gather`): the job with every `not P(x)` of the split test P read as `P(x)` (the job
//!    keeps the units P refuses, the copy takes those P accepts), placed `in` the declaration's loop (in place of the
//!    job's own `in`, else right after its `scope`), titled by `title`, and, with arguments, its `when` joined with the
//!    declaration's (`(C) and lead_takes(...)`; a job without a `when` gets the declaration's alone, before its first
//!    `score`, `wants`, `do`, `claims` or `priority`);
//! 3. with arguments and a declaration `when`, **the declining copy** `NAME_JOB_later`: the copy whose `when` reads
//!    `not` the declaration's, whose `do` is the declaration's, without claims, titled by `later`.
//!
//! The declaration's parameters stand for the job's arguments (each read of `Who` is the job's first argument, as
//! written). In a job, `base_only(C)` is a conjunct of the job alone and `twin_only(C)` one of its copies alone (each
//! stands as an operand of an `and`; the other side drops it with its `and`). The declarations themselves are consumed:
//! no checker, compiler or host sees one.

use std::collections::BTreeMap;

use super::ast::{BinOp, Clause, Expr, Form, FormKind, TwinClause, C};
use super::parse::ParseError;
use super::Parsed;

/// A conjunct of the job alone.
pub const BASE_ONLY: &str = "base_only";
/// A conjunct of the job's copies alone.
pub const TWIN_ONLY: &str = "twin_only";

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Base,
    Twin,
}

/// Expands every job's `twin` clause (see the module comment) and removes the declarations. A fault (an unknown
/// declaration, a wrong number of arguments, a misplaced `base_only`/`twin_only`) makes the job's chunk an error.
pub fn expand(parsed: &mut Vec<Parsed>) {
    if !parsed
        .iter()
        .any(|p| matches!(&p.form, Ok(f) if f.kind == FormKind::Twin || uses(f).is_some() || has_wrapper(f)))
    {
        return;
    }
    let mut decls: BTreeMap<String, Form> = BTreeMap::new();
    let mut rest = Vec::with_capacity(parsed.len());
    for mut p in parsed.drain(..) {
        if let Ok(f) = &p.form {
            if f.kind == FormKind::Twin {
                if decls.contains_key(&f.name) {
                    let line = p.line;
                    p.form = Err(ParseError {
                        line,
                        msg: format!("a second twin declaration `{}`", f.name),
                    });
                    rest.push(p);
                } else {
                    decls.insert(f.name.clone(), f.clone());
                }
                continue;
            }
        }
        rest.push(p);
    }
    for mut p in rest {
        let made = match &p.form {
            Ok(f) => one(f, &decls),
            Err(_) => Ok(None),
        };
        match made {
            Ok(None) => parsed.push(p),
            Ok(Some((base, copies))) => {
                let (path, line, end_line) = (p.path.clone(), p.line, p.end_line);
                p.form = Ok(base);
                parsed.push(p);
                for f in copies {
                    parsed.push(Parsed {
                        path: path.clone(),
                        line,
                        end_line,
                        head: format!("{} {}", f.kind.word(), f.name),
                        form: Ok(f),
                    });
                }
            }
            Err(msg) => {
                let line = p.line;
                p.form = Err(ParseError { line, msg });
                parsed.push(p);
            }
        }
    }
}

/// The form's `twin` clauses' declarations and arguments.
fn uses(f: &Form) -> Option<Vec<(&String, &Vec<Expr>)>> {
    let v: Vec<_> = f
        .clauses
        .iter()
        .filter_map(|c| match &c.c {
            C::Twin(TwinClause::Use { name, args }) => Some((name, args)),
            _ => None,
        })
        .collect();
    (!v.is_empty()).then_some(v)
}

fn is_call(e: &Expr, n: &str) -> bool {
    matches!(e, Expr::Call { name, .. } if name == n)
}

fn has_wrapper(f: &Form) -> bool {
    super::check::all_exprs(f)
        .iter()
        .any(|e| e.any(&|x| is_call(x, BASE_ONLY) || is_call(x, TWIN_ONLY)))
}

/// The job (without its clause) and its copies, or None for a form without a `twin` clause.
fn one(f: &Form, decls: &BTreeMap<String, Form>) -> Result<Option<(Form, Vec<Form>)>, String> {
    let Some(us) = uses(f) else {
        if has_wrapper(f) {
            return Err(format!(
                "`{BASE_ONLY}(...)` and `{TWIN_ONLY}(...)` stand only in a rule or goal with a `twin` clause"
            ));
        }
        return Ok(None);
    };
    if us.len() > 1 {
        return Err("one `twin` clause a form".into());
    }
    let (dname, args) = us[0];
    let Some(d) = decls.get(dname) else {
        return Err(format!("`twin {dname}`: no twin declaration of that name"));
    };
    if !args.is_empty() && args.len() != d.params.len() {
        return Err(format!(
            "`twin {dname}` takes {} arguments ({}), or none for the copy without the weighing",
            d.params.len(),
            d.params.join(", ")
        ));
    }
    let split = d
        .find(|c| match c {
            C::Twin(TwinClause::Split(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let tactic = d
        .find(|c| match c {
            C::In(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let title_of = |t: Option<String>| -> Option<String> {
        let own = f.title.clone().unwrap_or_default();
        match t {
            Some(t) => Some(t.replace("{title}", &own).replace("{job}", &f.name)),
            None => f.title.clone(),
        }
    };
    let mut job = f.clone();
    job.clauses.retain(|c| !matches!(c.c, C::Twin(_)));
    let mut base = job.clone();
    wrappers(&mut base, Side::Base)?;
    let mut twin = job;
    wrappers(&mut twin, Side::Twin)?;
    super::locals::all_exprs_mut(&mut twin, &mut |e| flip(e, &split));
    twin.name = format!("{dname}_{}", f.name);
    twin.title = title_of(d.find(|c| match c {
        C::Twin(TwinClause::Title(s)) => Some(s.clone()),
        _ => None,
    }));
    let line = f.line;
    if let Some(c) = twin.clauses.iter_mut().find(|c| matches!(c.c, C::In(_))) {
        c.c = C::In(tactic.clone());
    } else {
        let at = twin
            .clauses
            .iter()
            .position(|c| matches!(c.c, C::Scope(_)))
            .map_or(0, |i| i + 1);
        twin.clauses.insert(
            at,
            Clause {
                line,
                c: C::In(tactic.clone()),
            },
        );
    }
    let take = d.find(|c| match c {
        C::When(e) => Some(e.clone()),
        _ => None,
    });
    let (Some(take), false) = (take, args.is_empty()) else {
        return Ok(Some((base, vec![twin])));
    };
    let mut take = take;
    subst(&mut take, &d.params, args);
    let mut later = twin.clone();
    join_when(&mut twin, take.clone());
    join_when(
        &mut later,
        Expr::Not {
            e: Box::new(take),
            line,
        },
    );
    let mut act = d
        .find(|c| match c {
            C::Do(a) => Some(a.clone()),
            _ => None,
        })
        .unwrap_or_default();
    super::locals::acts(&mut act, &mut |e| subst(e, &d.params, args));
    let Some(c) = later.clauses.iter_mut().find(|c| matches!(c.c, C::Do(_))) else {
        return Err(format!(
            "`twin {dname}` with arguments: the twinned form has no `do` for its declining copy to replace"
        ));
    };
    c.c = C::Do(act);
    later.clauses.retain(|c| !matches!(c.c, C::Claims(_)));
    later.name = format!("{}_later", twin.name);
    later.title = title_of(d.find(|c| match c {
        C::Twin(TwinClause::Later(s)) => Some(s.clone()),
        _ => None,
    }));
    Ok(Some((base, vec![twin, later])))
}

/// `when C` becomes `when (C) and X`; without a `when`, `when X` before the first score, wants, do, claims or priority.
fn join_when(f: &mut Form, x: Expr) {
    let line = f.line;
    if let Some(c) = f.clauses.iter_mut().find(|c| matches!(c.c, C::When(_))) {
        if let C::When(e) = &mut c.c {
            let l = std::mem::replace(
                e,
                Expr::Num {
                    text: String::new(),
                    unit: None,
                    line,
                },
            );
            *e = Expr::Bin {
                op: BinOp::And,
                l: Box::new(l),
                r: Box::new(x),
                line,
            };
        }
        return;
    }
    let at = f
        .clauses
        .iter()
        .position(|c| {
            matches!(
                c.c,
                C::Score(_)
                    | C::Wants(_)
                    | C::Do(_)
                    | C::Claims(_)
                    | C::Priority(_)
                    | C::PriorityAs(_)
                    | C::Ladder(_)
                    | C::Sequence(_)
                    | C::Then(_)
            )
        })
        .unwrap_or(f.clauses.len());
    f.clauses.insert(
        at,
        Clause {
            line,
            c: C::When(x),
        },
    );
}

/// `not P(x)` read as `P(x)`, everywhere in an expression.
fn flip(e: &mut Expr, split: &str) {
    if let Expr::Not { e: inner, .. } = e {
        if matches!(&**inner, Expr::Call { name, args, .. } if name == split && args.len() == 1) {
            let i = std::mem::replace(
                &mut **inner,
                Expr::Num {
                    text: String::new(),
                    unit: None,
                    line: 0,
                },
            );
            *e = i;
        }
    }
    for c in e.children_mut() {
        flip(c, split);
    }
}

/// `base_only(C)` and `twin_only(C)` resolved for one side: its own wrapper unwrapped, the other's conjunct dropped.
fn wrappers(f: &mut Form, side: Side) -> Result<(), String> {
    let (keep, drop) = match side {
        Side::Base => (BASE_ONLY, TWIN_ONLY),
        Side::Twin => (TWIN_ONLY, BASE_ONLY),
    };
    let mut err = None;
    super::locals::all_exprs_mut(f, &mut |e| {
        if err.is_none() {
            if let Err(m) = resolve(e, keep, drop) {
                err = Some(m);
            }
        }
    });
    err.map_or(Ok(()), Err)
}

fn resolve(e: &mut Expr, keep: &str, drop: &str) -> Result<(), String> {
    let hole = || Expr::Num {
        text: String::new(),
        unit: None,
        line: 0,
    };
    if let Expr::Bin {
        op: BinOp::And,
        l,
        r,
        ..
    } = e
    {
        if is_call(l, drop) {
            let r = std::mem::replace(&mut **r, hole());
            *e = r;
            return resolve(e, keep, drop);
        }
        if is_call(r, drop) {
            let l = std::mem::replace(&mut **l, hole());
            *e = l;
            return resolve(e, keep, drop);
        }
    }
    if let Expr::Call { name, args, .. } = e {
        if name == keep {
            if args.len() != 1 || args[0].label.is_some() {
                return Err(format!("`{keep}(C)` takes one condition"));
            }
            let x = args.remove(0).e;
            *e = x;
            return resolve(e, keep, drop);
        }
        if name == drop {
            return Err(format!(
                "`{drop}(...)` stands as an operand of an `and` (the other side drops it with its `and`)"
            ));
        }
    }
    for c in e.children_mut() {
        resolve(c, keep, drop)?;
    }
    Ok(())
}

/// Each read of a declaration's parameter replaced by the job's argument.
fn subst(e: &mut Expr, params: &[String], args: &[Expr]) {
    if let Expr::Path {
        parts, unit: None, ..
    } = e
    {
        if let [p] = &parts[..] {
            if let Some(i) = params.iter().position(|x| x == p) {
                *e = args[i].clone();
                return;
            }
        }
    }
    for c in e.children_mut() {
        subst(c, params, args);
    }
}
