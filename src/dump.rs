//! The compiled program as data (`dump`), for tools around the language: a front end that prints it, a browser of the
//! texts that shows it.
//!
//! One JSON object, in a stable order (the texts' order, maps by key), shape version `VERSION`:
//! - `files`, `errors` (the compile's; empty when the program compiles), `levels`;
//! - `tree`: the loop tree as the runtime reads it (`tree.rs`), the root first: each loop's cycle (its key and the values
//!   per level), serves, goals, spawns, wakes, runs and `continue while`;
//! - `forms`: every form with its text (`line..=end_line`) and the comment above it, its priority, scope, claims,
//!   `critical`, serves, wakes, cycle, runs, the binding names it uses (`uses`), the loop that runs it (`runs_in`) and
//!   why it does not run (`not_executable`);
//! - `binding`: the binding's declarations (the inventory: kind, signature, implemented, used by) with their lines and
//!   texts, and its name lists (modes, claims, levels, ...);
//! - `params`: every parameter a form reads, with its value (per level for `section.level.*`);
//! - `subset`: the binding's subset and every core feature the texts use;
//! - `situations`, `metrics` (the support lines), `metric_decls`, `evaluations` (assessment);
//! - `responses` (response tables): `bands`, `tables` (with their rows, a shared table's rows the binding drops),
//!   `policies`;
//! - `keywords`: the reserved words by word, each `{word, group, contextual, text}` (`keywords.rs`).
//!
//! Nothing here re-reads a text but for its lines: every fact is the parser's, the checker's or the compiler's.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::ast::*;
use super::binding::Binding;
use super::compile::{without_lines, HostTable};
use super::{parse_all, CheckEnv, Parsed, Program, Source};

/// The export's shape version (raised when a field changes meaning or goes; a new field keeps it).
pub const VERSION: u32 = 2;

/// The reserved words (`keywords.rs`), sorted by word: `{word, group, contextual, text}`.
fn keywords_json() -> Vec<Value> {
    let mut all: Vec<&super::keywords::Keyword> = super::keywords::KEYWORDS.iter().collect();
    all.sort_by_key(|k| k.word.to_ascii_lowercase());
    all.iter().map(|k| json!({ "word": k.word, "group": k.group.name(), "contextual": k.contextual, "text": k.text })).collect()
}

fn unit(u: &UnitExpr) -> String {
    u.parts
        .iter()
        .map(|(n, p)| {
            if *p == 1 {
                n.clone()
            } else if *p == -1 {
                format!("/ {n}")
            } else {
                format!("{n}^{p}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn args(a: &[Arg]) -> String {
    a.iter()
        .map(|x| {
            x.label
                .as_ref()
                .map_or(expr(&x.e), |l| format!("{l}: {}", expr(&x.e)))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn wrapped(e: &Expr) -> String {
    match e {
        Expr::Bin { .. } | Expr::Cond { .. } | Expr::Quant { .. } | Expr::Agg { .. } => {
            format!("({})", expr(e))
        }
        _ => expr(e),
    }
}

/// An expression as text (for a claim, a condition, a support line; close to the written form, not its bytes).
pub fn expr(e: &Expr) -> String {
    match e {
        Expr::Num { text, unit: u, .. } => u
            .as_ref()
            .map_or(text.clone(), |u| format!("{text} {}", unit(u))),
        Expr::Path { parts, unit: u, .. } => u.as_ref().map_or(parts.join("."), |u| {
            format!("{} {}", parts.join("."), unit(u))
        }),
        Expr::Call { name, args: a, .. } => format!("{name}({})", args(a)),
        Expr::Tier { tier, e, .. } => format!("{} {}", tier.name(), wrapped(e)),
        Expr::Neg { e, .. } => format!("-{}", wrapped(e)),
        Expr::Not { e, .. } => format!("not {}", wrapped(e)),
        Expr::Bin { op, l, r, .. } => format!("{} {} {}", wrapped(l), op.text(), wrapped(r)),
        Expr::Quant {
            all,
            var,
            set,
            cond,
            ..
        } => format!(
            "{} {var} in {}: {}",
            if *all { "all" } else { "some" },
            expr(set),
            expr(cond)
        ),
        Expr::Agg {
            op, var, set, of, ..
        } => format!(
            "{} over {var} in {}{}",
            op.name(),
            expr(set),
            of.as_ref()
                .map_or(String::new(), |o| format!(" of {}", wrapped(o)))
        ),
        Expr::Filter { var, set, cond, .. } => {
            format!("{{{var} in {} : {}}}", expr(set), expr(cond))
        }
        Expr::Cond { arms, .. } => arms
            .iter()
            .map(|(v, c)| {
                c.as_ref().map_or(format!("{} otherwise", expr(v)), |c| {
                    format!("{} if {}", expr(v), expr(c))
                })
            })
            .collect::<Vec<_>>()
            .join("; "),
        Expr::Tuple { items, .. } => format!(
            "({})",
            items.iter().map(expr).collect::<Vec<_>>().join(", ")
        ),
        Expr::Field { obj, field, .. } => format!("{}.{field}", wrapped(obj)),
        Expr::Special { kw, parts, .. } => format!(
            "{kw} {}",
            parts.iter().map(wrapped).collect::<Vec<_>>().join(" ")
        ),
        Expr::Set { items, .. } => format!(
            "{{{}}}",
            items.iter().map(expr).collect::<Vec<_>>().join(", ")
        ),
        Expr::GroupOf { parts, .. } => format!(
            "group of {}",
            parts
                .iter()
                .map(|(q, k)| format!("{} {k}", expr(q)))
                .collect::<Vec<_>>()
                .join(" + ")
        ),
    }
}

/// The names of an older side's forms that have a new one: old name to the new name and, for each argument of the new
/// form, its place among the old arguments.
pub type FormsMap = BTreeMap<String, (String, Vec<usize>)>;

/// `v` in the order `order` (unchanged where the number of arguments differs).
fn reorder<T: Clone>(v: &mut Vec<T>, order: &[usize]) {
    if v.len() == order.len() && order.iter().all(|&i| i < v.len()) {
        *v = order.iter().map(|&i| v[i].clone()).collect();
    }
}

fn rename(e: &mut Expr, map: &FormsMap) {
    for c in e.children_mut() {
        rename(c, map);
    }
    match e {
        Expr::Call { name, args, .. } => {
            if let Some((new, order)) = map.get(name.as_str()) {
                reorder(args, order);
                *name = new.clone();
            }
        }
        Expr::Path { parts, .. } if parts.len() == 1 => {
            if let Some((new, _)) = map.get(&parts[0]) {
                parts[0] = new.clone();
            }
        }
        _ => {}
    }
}

/// One form's block of the print.
fn form_block(f: &Form) -> String {
    let mut out = format!("== {} {}\n", f.kind.word(), f.name);
    if let Some(t) = &f.title {
        out += &format!("  title: {t:?}\n");
    }
    if !f.params.is_empty() {
        out += &format!("  params: {}\n", f.params.join(", "));
    }
    if !f.typed.is_empty() {
        let p: Vec<String> = f.typed.iter().map(|(n, k)| format!("{n}: {k}")).collect();
        out += &format!("  typed: {}\n", p.join(", "));
    }
    if let Some(e) = &f.event {
        out += &without_lines(&format!("  event: {e:?}\n"));
    }
    if let Some(t) = &f.task {
        out += &format!("  task: {t:?}\n");
    }
    // by the clause's word (a loop block's: its name), equal words in their order, refusals by their command
    let mut clauses: Vec<((String, String), String)> = f
        .clauses
        .iter()
        .filter(|c| !matches!(c.c, C::Serves(_) | C::Within(_)))
        .map(|c| {
            let debug = without_lines(&format!("{:?}", c.c));
            let word = match &c.c {
                C::Block(w, _) => w.clone(),
                _ => debug
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect(),
            };
            let command = match &c.c {
                C::Refuse { action, .. } => action.clone(),
                _ => String::new(),
            };
            ((word, command), debug)
        })
        .collect();
    clauses.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, c) in clauses {
        out += &format!("  {c}\n");
    }
    out
}

/// The written-out forms as text, for a comparison of two loads (`--check --forms`): one block a form, sorted by name,
/// then the facts with their number of arguments, the enums in their order and the parameters. Expressions print
/// through `expr`, the other clauses through their debug print without line numbers; the clauses are sorted by their
/// word, `serves` and `within` are left out (they decide nothing). `map` is applied to the forms of an older side, so
/// that a form that became a local name of another compares equal to it.
pub fn forms_text(parsed: &[Parsed], map: &FormsMap) -> String {
    let ok: Vec<&Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = Binding::from_forms(ok.iter().copied());
    let mut blocks: Vec<(String, String)> = Vec::new();
    for p in parsed {
        match &p.form {
            Ok(f) if f.kind == FormKind::Binding => {}
            Ok(f) => {
                let mut f = f.clone();
                if let Some((new, order)) = map.get(&f.name) {
                    reorder(&mut f.typed, order);
                    reorder(&mut f.params, order);
                    f.name = new.clone();
                }
                super::locals::all_exprs_mut(&mut f, &mut |e| {
                    rename(e, map);
                    *e = Expr::word(expr(e), 0);
                });
                blocks.push((f.name.clone(), form_block(&f)));
            }
            Err(e) => blocks.push((
                p.head.clone(),
                format!("== error {}\n  {}\n", p.head, e.msg),
            )),
        }
    }
    blocks.sort();
    let mut out: String = blocks.into_iter().map(|b| b.1).collect();
    for (name, f) in &b.facts {
        out += &format!("== fact {name}\n  arguments {}\n", f.args.len());
    }
    out += "== enums\n";
    for (name, values) in &b.enums {
        out += &format!("  {name}: {}\n", values.join(", "));
    }
    out += &format!("  order: {}\n", b.enum_order.join(", "));
    out += "== params\n";
    let mut params: Vec<String> = b
        .params
        .iter()
        .map(|(k, u)| match u {
            Some(u) => format!("  {k}: {}\n", unit(u)),
            None => format!("  {k}\n"),
        })
        .collect();
    params.sort();
    out + &params.concat()
}

fn claim(c: &Claim) -> String {
    let a = if c.args.is_empty() {
        String::new()
    } else {
        format!("({})", args(&c.args))
    };
    format!(
        "{}{a}{}",
        c.name,
        c.max
            .as_ref()
            .map_or(String::new(), |m| format!(" max {}", expr(m)))
    )
}

/// Every parameter key (`toy.x`, `toy.level.x`) an expression reads.
fn param_keys(e: &Expr, b: &Binding, out: &mut BTreeSet<String>) {
    if let Expr::Path { parts, .. } = e {
        if parts.len() >= 2 && b.param_section(&parts[0]) {
            out.insert(parts.join("."));
        }
    }
    for c in e.children() {
        param_keys(c, b, out);
    }
}

/// A parameter's value: `{"value": v}`, or `{"levels": {level: v}}` for `s.level.k`; `null` values where the data
/// lacks the key.
fn param_value(key: &str, params: &BTreeMap<String, f64>, levels: &[String]) -> Value {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.len() == 3 && parts[1] == "level" && !levels.is_empty() {
        let per: serde_json::Map<String, Value> = levels
            .iter()
            .map(|l| {
                (
                    l.clone(),
                    params
                        .get(&format!("{}.{l}.{}", parts[0], parts[2]))
                        .map_or(Value::Null, |v| json!(v)),
                )
            })
            .collect();
        return json!({ "levels": per });
    }
    json!({ "value": params.get(key).map_or(Value::Null, |v| json!(v)) })
}

/// A source's lines by their line numbers.
struct Lines<'a> {
    by_path: BTreeMap<&'a str, (u32, Vec<&'a str>)>,
}

impl<'a> Lines<'a> {
    fn new(sources: &'a [Source]) -> Lines<'a> {
        Lines {
            by_path: sources
                .iter()
                .map(|s| (s.path.as_str(), (s.first_line, s.text.lines().collect())))
                .collect(),
        }
    }

    fn line(&self, path: &str, n: u32) -> Option<&'a str> {
        let (first, lines) = self.by_path.get(path)?;
        n.checked_sub(*first)
            .and_then(|i| lines.get(i as usize).copied())
    }

    fn range(&self, path: &str, from: u32, to: u32) -> String {
        (from..=to)
            .filter_map(|n| self.line(path, n))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The comment lines right above line `n` (no blank line between), as written.
    fn comment_above(&self, path: &str, n: u32) -> String {
        let mut out = Vec::new();
        let mut k = n;
        while k > 1 {
            k -= 1;
            match self.line(path, k) {
                Some(l) if l.trim_start().starts_with("--") => out.push(l),
                _ => break,
            }
        }
        out.reverse();
        out.join("\n")
    }
}

/// The code part of a line (before a `--` comment; the texts have no `--` inside strings that matter here).
fn code(line: &str) -> &str {
    line.find("--").map_or(line, |i| &line[..i])
}

fn whole_word(hay: &str, w: &str) -> bool {
    let is = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    hay.match_indices(w).any(|(i, _)| {
        !hay[..i].chars().next_back().is_some_and(is)
            && !hay[i + w.len()..].chars().next().is_some_and(is)
    })
}

/// Where the binding form (`path`, `from..=to`) declares `name` of `kind` (a `query`, `command`, `event` or `fact`
/// line): the first line of a clause of that keyword naming it, else the first line naming it. With the line, its text
/// and the comment lines that continue its comment.
fn decl_at(
    lines: &Lines,
    path: &str,
    from: u32,
    to: u32,
    kind: &str,
    name: &str,
) -> Option<(u32, String)> {
    let mut kw = String::new();
    let mut first_any = None;
    let mut hit = None;
    for n in from..=to {
        let Some(l) = lines.line(path, n) else {
            continue;
        };
        let c = code(l);
        let indent = l.len() - l.trim_start().len();
        if !c.trim().is_empty() && indent <= 2 {
            kw = c.split_whitespace().next().unwrap_or("").to_string();
            if kw == "believed" {
                kw = c.split_whitespace().nth(1).unwrap_or("").to_string();
            }
        }
        if whole_word(c, name) {
            if kw == kind {
                hit = Some(n);
                break;
            }
            first_any.get_or_insert(n);
        }
    }
    let n = hit.or(first_any)?;
    let l = lines.line(path, n)?;
    let mut text = vec![l];
    if let Some(col) = l.find("--") {
        let mut k = n + 1;
        while k <= to {
            match lines.line(path, k) {
                Some(next) if next.find("--") == Some(col) && next[..col].trim().is_empty() => {
                    text.push(next)
                }
                _ => break,
            }
            k += 1;
        }
    }
    Some((n, text.join("\n")))
}

/// The binding names a form uses, by what they are.
fn uses(
    f: &Form,
    b: &Binding,
    form_names: &BTreeSet<&str>,
    params: &mut BTreeSet<String>,
) -> Value {
    let lib = super::check::library();
    let mut by: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for n in super::inventory::references(f) {
        let what = if b.queries.contains_key(&n) {
            "queries"
        } else if b.commands.contains_key(&n) || b.has("command", &n) {
            "commands"
        } else if b.events.contains_key(&n) {
            "events"
        } else if b.facts.contains_key(&n) {
            "facts"
        } else if b.defines.contains_key(&n) {
            "defines"
        } else if lib.contains_key(&n) {
            "library"
        } else if b.roles.contains_key(&n) {
            "roles"
        } else if form_names.contains(n.as_str()) && n != f.name {
            "forms"
        } else {
            continue;
        };
        by.entry(what).or_default().insert(n);
    }
    let mut own = BTreeSet::new();
    for e in super::check::all_exprs(f) {
        param_keys(e, b, &mut own);
    }
    for a in super::check::all_actions(f) {
        if let Action::Call { args, .. } = a {
            for x in args {
                param_keys(&x.e, b, &mut own);
            }
        }
    }
    params.extend(own.iter().cloned());
    let mut out = serde_json::Map::new();
    for k in [
        "queries", "commands", "events", "facts", "defines", "library", "roles", "forms",
    ] {
        out.insert(
            k.into(),
            json!(by
                .get(k)
                .map(|s| s.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()),
        );
    }
    out.insert("params".into(), json!(own.into_iter().collect::<Vec<_>>()));
    Value::Object(out)
}

/// The names of every clause `pick` reads, in the text's order.
/// A picker for `clause_list` and `Form::find`: the value of the clauses that match.
macro_rules! of {
    ($pattern:pat => $value:expr) => {
        |c: &C| match c {
            $pattern => Some($value),
            _ => None,
        }
    };
}

fn clause_list(f: &Form, pick: impl Fn(&C) -> Option<Vec<String>>) -> Vec<String> {
    f.clauses
        .iter()
        .filter_map(|c| pick(&c.c))
        .flatten()
        .collect()
}

fn support_text(m: &MetricSupport) -> String {
    match &m.by {
        Support::Native(q) => format!("native {q}"),
        Support::Reference(u) if u.is_empty() => "reference".into(),
        Support::Reference(u) => format!(
            "reference using {}",
            u.iter()
                .map(|(a, b)| format!("{a}: {b}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Support::Roll(a) => format!("roll {}", a.name()),
    }
}

/// The program of `sources` compiled against `params` and `host`, as the module comment lays it out.
pub fn dump(
    sources: &[Source],
    params: &BTreeMap<String, f64>,
    host: &HostTable,
    acting_max: u8,
) -> Value {
    let (program, errors) = match Program::compile(sources, params, host, acting_max) {
        Ok(p) => (Some(p), Vec::new()),
        Err(e) => (None, e),
    };
    let parsed = parse_all(sources);
    let forms: Vec<(&Parsed, &Form)> = parsed
        .iter()
        .filter_map(|p| p.form.as_ref().ok().map(|f| (p, f)))
        .collect();
    let b = Binding::from_forms(forms.iter().map(|x| x.1));
    let lines = Lines::new(sources);
    let form_names: BTreeSet<&str> = forms.iter().map(|x| x.1.name.as_str()).collect();
    let mut used_params: BTreeSet<String> = BTreeSet::new();

    // The tree: the compiled program's, else (a program with errors) the lowering on its own where it succeeds.
    let fallback;
    let tree = match program.as_ref().and_then(|p| p.tree.as_deref()) {
        Some(t) => Some(t),
        None => {
            fallback = super::tree::tree(
                &forms.iter().map(|x| x.1).collect::<Vec<_>>(),
                &b,
                host,
                params,
            )
            .ok()
            .flatten();
            fallback.as_ref()
        }
    };
    let (tree_json, placed) = tree_rows(tree, &forms, &mut used_params);

    let forms_json = form_rows(
        program.as_ref(),
        &forms,
        &b,
        &lines,
        &form_names,
        placed,
        &mut used_params,
    );

    // The binding: its form, its declarations (the inventory's rows) with their lines.
    let binding_form = forms
        .iter()
        .find(|x| x.1.kind == FormKind::Binding && !x.1.name.is_empty());
    let binding = binding_rows(sources, host, &b, &lines, binding_form);
    let bfile = binding_form.map(|x| x.0.path.clone()).unwrap_or_default();
    let line_text = |n: u32| lines.line(&bfile, n).map(|s| s.trim().to_string());

    // The subset and what the texts use of the core.
    let sets = [("the data".to_string(), params.clone())];
    let env = CheckEnv {
        params: &sets,
        host,
        acting_max,
    };
    let subset = subset_rows(sources, &env, &b, &line_text);
    let situations: Vec<Value> = b
        .situations
        .iter()
        .map(|(n, (d, line))| json!({ "name": n, "parent": d.parent, "sides": d.sides, "anchor": d.anchor, "siblings": d.siblings, "found_by": d.found_by.as_ref().map(expr), "line": line, "text": line_text(*line) }))
        .collect();
    let metrics: Vec<Value> = b
        .metric_support
        .iter()
        .map(|(m, line)| json!({ "name": m.name, "args": m.args.as_ref().map(|a| a.iter().map(expr).collect::<Vec<_>>()), "by": support_text(m), "confidence": m.confidence, "line": line, "text": line_text(*line) }))
        .collect();
    let metric_decls: Vec<Value> = b.metrics.iter().map(|(n, (m, line))| json!({ "name": n, "type": m.ty.name(), "roll": m.roll.name(), "line": line, "text": line_text(*line) })).collect();
    let evaluations: Vec<Value> = b.evaluations.iter().map(|(n, (e, line))| json!({ "name": n, "for": e.kind, "terms": e.terms.iter().map(|t| t.name.clone()).collect::<Vec<_>>(), "line": line, "text": line_text(*line) })).collect();
    // Band sets, response tables (with their rows and what this binding drops of a shared one), policies.
    let responses = response_rows(sources, &env, &b);

    let params_json: serde_json::Map<String, Value> = used_params
        .iter()
        .filter(|k| !k.is_empty())
        .map(|k| (k.clone(), param_value(k, params, &b.levels)))
        .collect();
    json!({
        "version": VERSION,
        "files": sources.iter().map(|s| s.path.clone()).collect::<Vec<_>>(),
        "errors": errors,
        "levels": b.levels,
        "tree": tree_json,
        "forms": forms_json,
        "binding": binding,
        "params": params_json,
        "subset": subset,
        "situations": situations,
        "metrics": metrics,
        "metric_decls": metric_decls,
        "evaluations": evaluations,
        "responses": responses,
        "keywords": keywords_json(),
    })
}

/// The tree's loops, and where its forms run: the loop each name of a `runs` list is in, the loop with `runs rest`.
#[allow(clippy::type_complexity)]
fn tree_rows<'a>(
    tree: Option<&'a super::tree::Tree>,
    forms: &[(&Parsed, &Form)],
    used_params: &mut BTreeSet<String>,
) -> (Vec<Value>, (BTreeMap<&'a str, &'a str>, Option<&'a str>)) {
    let mut record_loop: BTreeMap<&str, &str> = BTreeMap::new();
    let mut rest_loop = None;
    let mut tree_json = Vec::new();
    for l in tree.map(|t| t.loops.as_slice()).unwrap_or_default() {
        for r in &l.runs {
            if r == "rest" {
                rest_loop = Some(l.name.as_str());
            } else {
                record_loop.insert(r.as_str(), l.name.as_str());
            }
        }
        used_params.insert(l.cycle.clone());
        let form = forms
            .iter()
            .find(|x| x.1.name == l.name && x.1.kind.is_loop())
            .map(|x| x.1);
        let alive = form.and_then(|f| {
            f.clauses.iter().find_map(|c| match &c.c {
                C::Block(k, items) if k == "assess" => items.iter().find_map(|i| {
                    if let LoopItem::Continue(e, _) = i {
                        Some(expr(e))
                    } else {
                        None
                    }
                }),
                _ => None,
            })
        });
        let spawns: Vec<Value> = l
            .spawns
            .iter()
            .map(|s| {
                let kind = tree.and_then(|t| t.get(&s.name)).map_or("", |c| c.word.word());
                let (how, set, ps) = match &s.how {
                    super::tree::SpawnFor::Once => ("self", Value::Null, Vec::new()),
                    super::tree::SpawnFor::Each(q) => ("each", json!(q), Vec::new()),
                    super::tree::SpawnFor::Params(p) => ("params", Value::Null, p.clone()),
                    super::tree::SpawnFor::Started => ("started", Value::Null, Vec::new()),
                };
                json!({ "name": s.name, "kind": kind, "for": how, "set": set, "params": ps, "line": s.line })
            })
            .collect();
        tree_json.push(json!({
            "name": l.name,
            "kind": l.word.word(),
            "params": l.params.iter().map(|(n, k)| json!([n, k])).collect::<Vec<_>>(),
            "cycle": l.cycle,
            "serves": l.serves,
            "goals": l.goals.iter().map(|(g, s)| json!([g, s])).collect::<Vec<_>>(),
            "spawns": spawns,
            "wakes": l.wakes,
            "runs": l.runs,
            "continue_while": alive,
            "line": l.line,
        }));
    }
    (tree_json, (record_loop, rest_loop))
}

/// The forms: each with its text, its clauses of interest, what it uses and the loop it runs in.
fn form_rows(
    program: Option<&Program>,
    forms: &[(&Parsed, &Form)],
    b: &Binding,
    lines: &Lines,
    form_names: &BTreeSet<&str>,
    (record_loop, rest_loop): (BTreeMap<&str, &str>, Option<&str>),
    used_params: &mut BTreeSet<String>,
) -> Vec<Value> {
    let not_exec: BTreeMap<&str, &str> = program
        .as_ref()
        .map(|p| {
            p.not_executable
                .iter()
                .map(|(n, w)| (n.as_str(), w.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let mut forms_json = Vec::new();
    for (p, f) in forms {
        let scope = clause_list(f, of!(C::Scope(v) => v.clone()));
        let claims = clause_list(f, of!(C::Claims(v) => v.iter().map(claim).collect()));
        let serves = clause_list(f, of!(C::Serves(v) => v.clone()));
        let wakes = clause_list(f, of!(C::Wakes(v) => v.clone()));
        let runs = clause_list(f, of!(C::Runs(v) => v.clone()));
        let critical = f.find(of!(C::Critical(v, cond) => {
            json!({ "parts": v, "if": cond.as_ref().map(expr) })
        }));
        let cycle = f.find(of!(C::Cycle(e) => expr(e)));
        let priority_as = f.find(of!(C::PriorityAs(x) => x.clone()));
        let record = matches!(
            f.kind,
            FormKind::Rule | FormKind::Goal | FormKind::Reaction | FormKind::Constraint
        );
        // A record no loop names runs in the loop with `runs rest`.
        let runs_in = match (record_loop.get(f.name.as_str()), rest_loop) {
            (Some(l), _) => json!({ "loop": l, "by_rest": false }),
            (None, Some(l)) if record => json!({ "loop": l, "by_rest": true }),
            _ => Value::Null,
        };
        let u = uses(f, b, form_names, used_params);
        forms_json.push(json!({
            "kind": f.kind.word(),
            "name": f.name,
            "title": f.title,
            "params": if f.typed.is_empty() { f.params.iter().map(|n| json!([n, ""])).collect::<Vec<_>>() } else { f.typed.iter().map(|(n, k)| json!([n, k])).collect() },
            "event": f.event.as_ref().map(|e| e.0.clone()),
            "file": p.path,
            "line": p.line,
            "end_line": p.end_line,
            "text": lines.range(&p.path, p.line, p.end_line),
            "comment": lines.comment_above(&p.path, p.line),
            "priority": f.priority().map(|x| format!("P{x}")),
            "priority_as": priority_as,
            "scope": scope,
            "claims": claims,
            "critical": critical,
            "serves": serves,
            "wakes": wakes,
            "cycle": cycle,
            "runs": runs,
            "uses": u,
            "runs_in": runs_in,
            "not_executable": not_exec.get(f.name.as_str()).copied(),
        }));
    }
    forms_json
}

/// The binding's form and its declarations (the inventory's rows) with their lines.
fn binding_rows(
    sources: &[Source],
    host: &HostTable,
    b: &Binding,
    lines: &Lines,
    binding_form: Option<&(&Parsed, &Form)>,
) -> Option<Value> {
    let rows = super::inventory::inventory(sources, host);
    let decls: Vec<Value> = rows
        .iter()
        .map(|r| {
            let at = binding_form
                .and_then(|(p, _)| decl_at(lines, &p.path, p.line, p.end_line, r.kind, &r.name));
            json!({
                "kind": r.kind,
                "name": r.name,
                "sig": r.sig,
                "implemented": r.implemented,
                "used_by": r.used_by.iter().cloned().collect::<Vec<_>>(),
                "line": at.as_ref().map(|a| a.0),
                "text": at.map(|a| a.1),
            })
        })
        .collect();
    binding_form.map(|(p, f)| {
        json!({
            "name": f.name,
            "file": p.path,
            "line": p.line,
            "end_line": p.end_line,
            "declarations": decls,
            "lists": b.lists.iter().map(|(k, v)| (k.clone(), json!(v.iter().cloned().collect::<Vec<_>>()))).collect::<serde_json::Map<String, Value>>(),
        })
    })
}

/// The binding's subset and what the texts use of the core.
fn subset_rows(
    sources: &[Source],
    env: &CheckEnv,
    b: &Binding,
    line_text: &dyn Fn(u32) -> Option<String>,
) -> Option<Value> {
    let used = super::used_features(sources, env);
    b.subset.as_ref().map(|s| {
        let in_subset = |cat: &str, name: &str| match cat {
            "movement" => s.movement.contains_key(name),
            "actions" => s.actions.contains(name),
            "reads" => s.reads.contains(name),
            "metrics" => b.metric_support.iter().any(|(m, _)| m.name == name),
            _ => s.clauses.contains(name),
        };
        json!({
            "actions": s.actions.iter().cloned().collect::<Vec<_>>(),
            "reads": s.reads.iter().cloned().collect::<Vec<_>>(),
            "clauses": s.clauses.iter().cloned().collect::<Vec<_>>(),
            "movement": s.movement.iter().map(|(n, (by, line))| json!({ "name": n, "by": by, "line": line, "text": line_text(*line) })).collect::<Vec<_>>(),
            "used": used.iter().map(|((cat, name), fs)| json!({ "category": cat, "name": name, "forms": fs.iter().cloned().collect::<Vec<_>>(), "in_subset": in_subset(cat.as_str(), name.as_str()) })).collect::<Vec<_>>(),
        })
    })
}

/// The band sets, the response tables with their rows and what this binding drops of a shared one, the policies.
fn response_rows(sources: &[Source], env: &CheckEnv, b: &Binding) -> Value {
    let dropped = super::dropped_rows(sources, env);
    json!({
        "bands": b.bands.iter().map(|(n, (d, line, shared))| json!({ "name": n, "of": expr(&d.of), "type": d.ty.as_ref().map(|t| t.name()), "bands": d.names(), "shared": shared, "line": line })).collect::<Vec<_>>(),
        "tables": b.tables.iter().map(|(n, (t, line, shared))| json!({
            "name": n, "for": t.kind, "title": t.title, "keys": t.keys.iter().map(|k| format!("{}: {}", k.0, k.1)).collect::<Vec<_>>(),
            "rows": t.rows.iter().map(|r| json!({ "name": r.name, "title": r.title, "respond": super::check::tables::response_text(&r.respond), "authority": r.authority, "line": r.line, "dropped": dropped.iter().find(|d| d.0 == *n && d.1 == r.name).map(|d| d.4.clone()) })).collect::<Vec<_>>(),
            "otherwise": t.otherwise.as_ref().map(|o| super::check::tables::response_text(&o.0)), "complete": t.complete, "rank": t.rank.as_ref().map_or("default".to_string(), |p| p.join(".")), "shared": shared, "line": line,
        })).collect::<Vec<_>>(),
        "policies": b.policy_order.iter().filter_map(|n| b.policies.get(n).map(|(p, line, shared)| json!({ "name": n, "title": p.title, "considers": p.considers.iter().map(|c| format!("{}: {}", c.0, c.1)).collect::<Vec<_>>(), "throttle": p.at_most.is_some(), "shared": shared, "line": line }))).collect::<Vec<_>>(),
    })
}
