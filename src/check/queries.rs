//! The checks of a text `query` form. **Check 67**: its body against its type, a cycle through queries and defines, a
//! name clash (a binding query, fact, define, another text query or a form of that name), the subset's `query` clause
//! (check 51). **Check 68**: the static cost estimate at the design load (the set sizes its body visits, by the
//! binding's `size` classes, multiplied through nesting; a cached query's body once per distinct argument tuple,
//! `estimate_in`): above the query budget a warning, above ten times `BUDGET_STEPS` an error; an iteration over a units-
//! or regions-sized set nested inside another one is a warning (the way out is an index: a query of the binding that
//! gives the wanted elements alone).

use std::collections::{BTreeMap, BTreeSet};

use super::{define_cycle, Ck, Diag};
use crate::ast::*;
use crate::binding::Binding;

/// The budget of a think's text queries in estimated steps at the design load (1 ms at about 250 ns a step).
pub const BUDGET_STEPS: u64 = 4_000;
/// The parameter with which a program states its own query budget (`[taclang] query_budget`): the steps above which
/// check 68 warns. The error at ten times `BUDGET_STEPS` stays where it is.
pub const QUERY_BUDGET_PARAM: &str = "taclang.query_budget";

/// The query budget of the first data set: its `QUERY_BUDGET_PARAM`, else `BUDGET_STEPS`; `Err`: the value given, which
/// is no positive number.
pub(crate) fn query_budget(params: &[(String, BTreeMap<String, f64>)]) -> Result<f64, f64> {
    match params.first().and_then(|p| p.1.get(QUERY_BUDGET_PARAM)) {
        None => Ok(BUDGET_STEPS as f64),
        Some(&v) if v > 0.0 => Ok(v),
        Some(&v) => Err(v),
    }
}
/// The size of a set no `size` line names (the runtime's small lists, the thing being decided).
pub const SMALL: u64 = 16;
/// A set at least this large (units, structures, regions at the design load) is "big": one nested in another wants an index.
pub const BIG: u64 = 1_000;

pub(super) fn check_query(f: &Form, k: &mut Ck) -> Vec<Diag> {
    k.subset_feature("clauses", "query", f.line);
    let b = k.cx.b;
    if let Some(d) = b.defines.get(&f.name).cloned() {
        k.in_binding = false;
        let before = k.out.len();
        k.define_body(&d);
        // (The body's type mismatch is check 67's for a query.)
        for x in k.out[before..].iter_mut() {
            if x.msg.starts_with("the define is declared") {
                x.check = Some(67);
                x.msg = x
                    .msg
                    .replacen("the define is declared", "the query is declared", 1);
            }
        }
        if !d.query || d.line != f.line {
            k.check_err(
                f.line,
                67,
                format!(
                    "the query `{}` clashes with a define or another query of that name",
                    f.name
                ),
            );
        }
        if let Some(cycle) = define_cycle(&f.name, b) {
            k.check_err(f.line, 67, format!("the queries and defines form a cycle: {} (recursion is a Rust primitive's, `component`, `crowds`)", cycle.join(" -> ")));
        }
    }
    if b.queries.contains_key(&f.name)
        || (b.superseded.contains(&f.name) && k.cx.host.queries.iter().any(|q| q.0 == f.name))
    {
        k.check_err(f.line, 67, format!("the query `{}` clashes with the binding's query of that name (one meaning per name)", f.name));
    }
    if b.facts.contains_key(&f.name) {
        k.check_err(
            f.line,
            67,
            format!(
                "the query `{}` clashes with the binding's fact of that name",
                f.name
            ),
        );
    }
    if k.cx.forms.contains(&f.name)
        && k.cx
            .all
            .iter()
            .any(|g| g.name == f.name && !matches!(g.kind, FormKind::Query | FormKind::Define))
    {
        k.check_err(
            f.line,
            67,
            format!("the query `{}` clashes with a form of that name", f.name),
        );
    }
    // `kept`: a draw would be drawn once per tuple where every call drew anew (refused); a query without parameters is
    // kept for the think already (a warning: the word changes nothing).
    if let (Some(d), Some(kl)) = (
        b.defines.get(&f.name),
        f.clauses
            .iter()
            .find(|c| matches!(c.c, C::Kept))
            .map(|c| c.line),
    ) {
        k.subset_feature("clauses", "kept", kl);
        if let Some(chain) = draws(&f.name, b) {
            k.check_err(kl, 68, format!("the query `{}` is `kept` but draws ({chain}): a kept query gives one value per argument tuple, a draw a new one at every call", f.name));
        }
        if d.params.is_empty() {
            k.check_warn(kl, 68, format!("the query `{}` has no parameters: it is kept for the think already, `kept` changes nothing", f.name));
        }
    }
    if let Some(d) = b.defines.get(&f.name) {
        let mut seen = BTreeSet::from([f.name.clone()]);
        let mut est = estimate_in(&d.e, b, 0, &mut seen, &[]);
        est.steps = est.steps.saturating_add(est.once);
        if est.steps > BUDGET_STEPS * 10 {
            k.check_err(f.line, 68, format!("the query `{}` costs about {} steps a think at the design load, above the limit of {} steps (ten times the default budget): read through an index (`units_of`, `units_within`, `distance_to`, `nearest`)", f.name, est.steps, BUDGET_STEPS * 10));
        } else {
            // (A budget that is no positive number is refused once, by `check_parsed`.)
            let budget = query_budget(k.cx.params).unwrap_or(BUDGET_STEPS as f64);
            if est.steps as f64 > budget {
                k.check_warn(f.line, 68, format!("the query `{}` costs about {} steps a think at the design load, above the budget ({budget})", f.name, est.steps));
            }
        }
        if let Some(line) = est.nested_big {
            k.check_warn(line, 68, format!("the query `{}` iterates a units- or regions-sized set inside another one without an index", f.name));
        }
    }
    k.out.sort_by_key(|d| (d.line, d.sev, d.class));
    std::mem::take(&mut k.out)
}

/// A static estimate (check 68): the steps a body costs at the design load, and where a big iteration nests in another.
#[derive(Debug, Default, Clone, Copy)]
pub struct Estimate {
    pub steps: u64,
    pub nested_big: Option<u32>,
    /// Steps spent once a think wherever the read stands (a parameterless query's body: cached for the think).
    pub once: u64,
}

/// The size of the set `e` gives at the design load (its query's or field's `size` class; `SMALL` where none is named).
pub fn set_size(e: &Expr, b: &Binding) -> u64 {
    let sized = |n: &str| b.sizes.get(n).map_or(SMALL, |s| s.1);
    match e {
        Expr::Call { name, .. } => sized(name),
        Expr::Path { parts, .. } if parts.len() >= 2 && !b.param_section(&parts[0]) => {
            sized(parts.last().map_or("", |s| s.as_str()))
        }
        Expr::Path { parts, .. } => b
            .defines
            .get(&parts[0])
            .map_or(sized(&parts[0]), |d| set_size(&d.e, b)),
        Expr::Field { field, .. } => sized(field),
        Expr::Filter { set, .. } => set_size(set, b),
        Expr::Bin {
            op: BinOp::Add,
            l,
            r,
            ..
        } => set_size(l, b).saturating_add(set_size(r, b)),
        Expr::Bin {
            op: BinOp::Sub, l, ..
        } => set_size(l, b),
        Expr::Set { items, .. } => items.len() as u64,
        Expr::Cond { arms, .. } => arms
            .iter()
            .map(|a| set_size(&a.0, b))
            .max()
            .unwrap_or(SMALL),
        _ => SMALL,
    }
}

/// The names bound where an expression stands, for `canon`: an iteration's variable as `<V in SET>`, a called query's or
/// define's parameter as the argument it was called with; innermost last.
type Env = [(String, String)];

/// An expression as a key of the argument tuples a cached query is called with (check 68): the text with the bound names
/// replaced by what they stand for (`Env`), no lines. Two calls with the same key give the same tuple within one evaluation.
/// The forms read but not run (`Special`, `GroupOf`) keep their line: they never share a key with another place.
pub fn canon(e: &Expr, env: &Env) -> String {
    let c = |x: &Expr| canon(x, env);
    let list = |xs: &[Expr]| xs.iter().map(c).collect::<Vec<_>>().join(", ");
    let iter = |var: &str, set: &Expr| {
        let mut inner = env.to_vec();
        inner.push((var.to_string(), format!("<{var} in {}>", c(set))));
        inner
    };
    match e {
        Expr::Num { text, .. } => text.clone(),
        Expr::Path { parts, .. } => match env
            .iter()
            .rev()
            .find(|(n, _)| parts.len() == 1 && *n == parts[0])
        {
            Some((_, v)) => v.clone(),
            None => parts.join("."),
        },
        Expr::Call { name, args, .. } => format!(
            "{name}({})",
            args.iter()
                .map(|a| match &a.label {
                    Some(l) => format!("{l}: {}", c(&a.e)),
                    None => c(&a.e),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Tier { tier, e, .. } => format!("{} {}", tier.name(), c(e)),
        Expr::Neg { e, .. } => format!("-({})", c(e)),
        Expr::Not { e, .. } => format!("not ({})", c(e)),
        Expr::Bin { op, l, r, .. } => format!("({} {} {})", c(l), op.text(), c(r)),
        Expr::Quant {
            all,
            var,
            set,
            cond,
            ..
        } => format!(
            "{} {var} in {} : {}",
            if *all { "all" } else { "some" },
            c(set),
            canon(cond, &iter(var, set))
        ),
        Expr::Agg {
            op, var, set, of, ..
        } => format!(
            "{} over {var} in {} of {}",
            op.name(),
            c(set),
            of.as_ref()
                .map_or(String::new(), |o| canon(o, &iter(var, set)))
        ),
        Expr::Filter { var, set, cond, .. } => {
            format!("{{{var} in {} : {}}}", c(set), canon(cond, &iter(var, set)))
        }
        Expr::Cond { arms, .. } => arms
            .iter()
            .map(|(v, w)| format!("{} if {}", c(v), w.as_ref().map_or("otherwise".into(), c)))
            .collect::<Vec<_>>()
            .join("; "),
        Expr::Tuple { items, .. } => format!("({})", list(items)),
        Expr::Set { items, .. } => format!("{{{}}}", list(items)),
        Expr::Field { obj, field, .. } => format!("({}).{field}", c(obj)),
        Expr::Special { .. } | Expr::GroupOf { .. } => format!("{e:?}"),
    }
}

/// Does the query or define `name` draw, in its body or a define or query it reads? The chain down to the draw (`a > b
/// > draw`).
fn draws(name: &str, b: &Binding) -> Option<String> {
    fn walk(e: &Expr, b: &Binding, seen: &mut BTreeSet<String>) -> Option<String> {
        let here = match e {
            Expr::Special { kw, .. } if kw == "draw" => Some("draw".to_string()),
            Expr::Call { name, .. } => into(name, b, seen),
            Expr::Path { parts, .. } if parts.len() == 1 => into(&parts[0], b, seen),
            _ => None,
        };
        here.or_else(|| e.children().into_iter().find_map(|c| walk(c, b, seen)))
    }
    fn into(n: &str, b: &Binding, seen: &mut BTreeSet<String>) -> Option<String> {
        if !seen.insert(n.to_string()) {
            return None;
        }
        let d = b.defines.get(n)?;
        walk(&d.e, b, seen).map(|r| format!("{n} > {r}"))
    }
    let mut seen = BTreeSet::new();
    into(name, b, &mut seen).map(|c| c.split_once(" > ").map_or(c.clone(), |x| x.1.to_string()))
}

thread_local! {
    /// The elements the estimate's enclosing iterations visit at the expression being priced (the product of their
    /// sizes; 1 outside any): what an inline body read there is charged times over.
    static VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// `f` estimated with `VISITS` at `v`, restored after.
fn at_visits<T>(v: u64, f: impl FnOnce() -> T) -> T {
    let before = VISITS.with(|c| c.replace(v));
    let out = f();
    VISITS.with(|c| c.set(before));
    out
}

/// The argument tuples a kept query can be read with at the design load: the product of its parameters' kinds' sizes (a
/// kind's `size` line, else `SMALL`).
fn tuples(d: &crate::binding::DefineDecl, b: &Binding) -> u64 {
    d.params.iter().fold(1u64, |n, (_, kind)| {
        n.saturating_mul(b.sizes.get(kind).map_or(SMALL, |s| s.1))
    })
}

/// Does a define's or query's own body iterate a set (a filter, an aggregate, a quantifier)? Then the runtime caches the
/// query per argument tuple; otherwise it evaluates it inline (`compile.rs` `query_call`).
fn iterates(d: &crate::binding::DefineDecl) -> bool {
    d.e.any(&|x| {
        matches!(
            x,
            Expr::Agg { .. } | Expr::Quant { .. } | Expr::Filter { .. }
        )
    })
}

/// The steps `e` costs (see `Estimate`): every element an iteration visits and every query call one step; a define's body
/// inline at each read; a text query's body once per estimate when it has no parameters (cached for the think). A text query
/// with parameters whose body iterates a set is cached by the runtime per argument tuple (within one form's evaluation, or
/// the think where it reads no live state; `compile.rs` `query_call`): its body is charged once per distinct argument tuple,
/// each further call one step (one step of the runtime). The tuples are told
/// apart statically by the arguments as written, with an iteration's variable standing for "an element of its set" and a
/// called query's or define's parameters for the arguments it was called with (`canon`): `count({V in G : cls(V) = 1})`
/// and `count({V in G : cls(V) = 2})` share `cls`'s tuples over G, a second read of `n(U)` in one body costs one step.
/// A tuple that reads no iteration variable is charged once wherever it stands (as a parameterless query); one that does,
/// with every element the iterations visit. A query iterating no set is evaluated inline at each call (the runtime does
/// not cache it), its body charged each time. `depth` counts the enclosing big iterations.
fn estimate_in(
    e: &Expr,
    b: &Binding,
    depth: u32,
    seen: &mut BTreeSet<String>,
    env: &Env,
) -> Estimate {
    let join = |a: Estimate, c: Estimate| Estimate {
        steps: a.steps.saturating_add(c.steps),
        nested_big: a.nested_big.or(c.nested_big),
        once: a.once.saturating_add(c.once),
    };
    let cached = |e: Estimate| Estimate {
        steps: 1,
        nested_big: e.nested_big,
        once: e.steps.saturating_add(e.once),
    };
    // A define's or query's body, entered once on the walk's stack (`@name`; a cycle is check 67's error), with its
    // parameters bound to the call's arguments (`callee`).
    fn body(
        name: &str,
        d: &crate::binding::DefineDecl,
        b: &Binding,
        depth: u32,
        seen: &mut BTreeSet<String>,
        callee: &Env,
    ) -> Estimate {
        let key = format!("@{name}");
        if !seen.insert(key.clone()) {
            return Estimate::default();
        }
        let est = estimate_in(&d.e, b, depth, seen, callee);
        seen.remove(&key);
        est
    }
    match e {
        Expr::Agg {
            set, of, line, var, ..
        } => iteration(var, set, of.as_deref(), *line, b, depth, seen, env),
        Expr::Quant {
            set,
            cond,
            line,
            var,
            ..
        }
        | Expr::Filter {
            set,
            cond,
            line,
            var,
            ..
        } => iteration(var, set, Some(cond), *line, b, depth, seen, env),
        Expr::Call { name, args, .. } => {
            let mut est = Estimate::default();
            for a in args {
                est = join(est, estimate_in(&a.e, b, depth, seen, env));
            }
            let callee = |d: &crate::binding::DefineDecl| -> Vec<(String, String)> {
                d.params
                    .iter()
                    .zip(args)
                    .map(|(p, a)| (p.0.clone(), canon(&a.e, env)))
                    .collect()
            };
            match b.defines.get(name) {
                Some(d) if d.query => {
                    if !d.params.is_empty() {
                        est.steps = est.steps.saturating_add(1);
                        let bound = callee(d);
                        if !iterates(d) && !d.kept {
                            // Inline at every call (not cached).
                            est = join(est, body(name, d, b, depth, seen, &bound));
                        } else {
                            // Cached per argument tuple: its body once per distinct tuple.
                            let tuple = bound.iter().map(|x| x.1.as_str()).collect::<Vec<_>>();
                            let key = format!("#{name}({})", tuple.join(", "));
                            if seen.insert(key.clone()) {
                                // a `kept` body is charged as a whole: its own iterations are not multiplied by the
                                // reader's
                                let inner = if d.kept {
                                    at_visits(1, || body(name, d, b, depth, seen, &bound))
                                } else {
                                    body(name, d, b, depth, seen, &bound)
                                };
                                if key.contains('<') && d.kept {
                                    // A kept query read with an iteration's variable: at most one body per tuple its
                                    // parameters' kinds allow at the design load (`tuples`), and never more than the
                                    // elements the reader visits here (what the inline body costs).
                                    let n = tuples(d, b).min(VISITS.with(|v| v.get()));
                                    est = join(
                                        est,
                                        Estimate {
                                            steps: 0,
                                            nested_big: inner.nested_big,
                                            once: n
                                                .saturating_mul(inner.steps)
                                                .saturating_add(inner.once),
                                        },
                                    );
                                } else if key.contains('<') {
                                    // It reads an iteration's variable: a tuple per element visited.
                                    est = join(est, inner);
                                } else {
                                    // One tuple wherever it stands: once.
                                    est = join(
                                        est,
                                        Estimate {
                                            steps: 0,
                                            nested_big: inner.nested_big,
                                            once: inner.steps.saturating_add(inner.once),
                                        },
                                    );
                                }
                            }
                        }
                    } else if seen.insert(name.clone()) {
                        est = join(est, cached(body(name, d, b, depth, seen, &[])));
                    } else {
                        est.steps = est.steps.saturating_add(1);
                    }
                    est
                }
                Some(d) => {
                    let bound = callee(d);
                    join(est, body(name, d, b, depth, seen, &bound))
                }
                // (A binding query's call spends no fuel: the steps are the text's.)
                None => est,
            }
        }
        Expr::Path { parts, .. } if parts.len() == 1 => match b.defines.get(&parts[0]) {
            Some(_) if env.iter().any(|(n, _)| *n == parts[0]) => Estimate::default(),
            Some(d) if d.query => {
                if seen.insert(parts[0].clone()) {
                    cached(body(&parts[0], d, b, depth, seen, &[]))
                } else {
                    Estimate {
                        steps: 1,
                        ..Default::default()
                    }
                }
            }
            Some(d) => body(&parts[0], d, b, depth, seen, &[]),
            _ => Estimate::default(),
        },
        _ => {
            let mut est = Estimate::default();
            for c in e.children() {
                est = join(est, estimate_in(c, b, depth, seen, env));
            }
            est
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn iteration(
    var: &str,
    set: &Expr,
    body: Option<&Expr>,
    line: u32,
    b: &Binding,
    depth: u32,
    seen: &mut BTreeSet<String>,
    env: &Env,
) -> Estimate {
    let n = set_size(set, b);
    let big = n >= BIG;
    let s = estimate_in(set, b, depth, seen, env);
    let mut inner_env = env.to_vec();
    inner_env.push((var.to_string(), format!("<{var} in {}>", canon(set, env))));
    let outer = VISITS.with(|v| v.get());
    let inner = body.map_or(Estimate::default(), |x| {
        at_visits(outer.saturating_mul(n.max(1)), || {
            estimate_in(x, b, depth + u32::from(big), seen, &inner_env)
        })
    });
    let nested = if big && depth > 0 { Some(line) } else { None };
    Estimate {
        steps: s.steps.saturating_add(n.saturating_mul(1 + inner.steps)),
        nested_big: nested.or(s.nested_big).or(inner.nested_big),
        once: s.once.saturating_add(inner.once),
    }
}
