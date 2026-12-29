//! The binding inventory: every query, command, event and fact the binding declares, its signature, whether the
//! executor implements it (the host table), and the rule texts that use it (a form's reads through its defines and the
//! library's, transitively).

use std::collections::{BTreeMap, BTreeSet};

use super::ast::*;
use super::binding::{Binding, DefineDecl};
use super::compile::HostTable;
use super::{parse_all, Source};

/// One declared name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// `query`, `command`, `event` or `fact`.
    pub kind: &'static str,
    pub name: String,
    pub sig: String,
    pub implemented: bool,
    /// The forms (and defines, as `define x`) that read or call it.
    pub used_by: BTreeSet<String>,
}

fn unit_text(u: &UnitExpr) -> String {
    u.parts
        .iter()
        .map(|(n, p)| {
            if *p == 1 {
                n.clone()
            } else {
                format!("{n}^{p}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn qtype(t: &Option<QType>) -> String {
    match t {
        None => String::new(),
        Some(QType::Unit(u)) => format!(": {}", unit_text(u)),
        Some(QType::Bool) => ": bool".into(),
        Some(QType::Set(k)) => format!(": set({k})"),
        Some(QType::Kind(k)) => format!(": {k}"),
    }
}

fn args(a: &Option<Vec<SigArg>>) -> String {
    match a {
        None => String::new(),
        Some(v) => format!(
            "({})",
            v.iter()
                .map(|s| s
                    .label
                    .as_ref()
                    .map_or(s.kind.clone(), |l| format!("{l}: {}", s.kind)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn walk(e: &Expr, out: &mut BTreeSet<String>) {
    match e {
        Expr::Call { name, .. } => {
            out.insert(name.clone());
        }
        Expr::Path { parts, .. } if parts.len() == 1 => {
            out.insert(parts[0].clone());
        }
        _ => {}
    }
    for c in e.children() {
        walk(c, out);
    }
}

/// Every name a form reads or calls: its expressions', its actions' (calls, marks), its refusals' and fixes' actions,
/// its event.
pub fn references(f: &Form) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for e in super::check::all_exprs(f) {
        walk(e, &mut out);
    }
    for a in super::check::all_actions(f) {
        match a {
            Action::Call { name, args, .. } => {
                out.insert(name.clone());
                for x in args {
                    walk(&x.e, &mut out);
                }
            }
            Action::Mark { fact, .. } => {
                out.insert(fact.clone());
            }
            _ => {}
        }
    }
    for c in &f.clauses {
        match &c.c {
            C::Fix { action, .. } | C::Refuse { action, .. } => {
                out.insert(action.clone());
            }
            C::Define { e, .. } => walk(e, &mut out),
            _ => {}
        }
    }
    if let Some((ev, _, _)) = &f.event {
        out.insert(ev.clone());
    }
    out
}

/// The inventory of the binding in `sources` against `host` (see the module comment).
pub fn inventory(sources: &[Source], host: &HostTable) -> Vec<Row> {
    let parsed = parse_all(sources);
    let forms: Vec<&Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = Binding::from_forms(forms.iter().copied());
    let lib = super::check::library();
    let define = |n: &str| -> Option<&DefineDecl> { b.defines.get(n).or_else(|| lib.get(n)) };
    // Each user's names, its defines' bodies folded in (transitively).
    let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for f in forms.iter().filter(|f| f.kind != FormKind::Binding) {
        let user = if f.kind == FormKind::Define {
            format!("define {}", f.name)
        } else {
            f.name.clone()
        };
        let mut names = references(f);
        let mut todo: Vec<String> = names
            .iter()
            .filter(|n| define(n).is_some())
            .cloned()
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            let mut inner = BTreeSet::new();
            if let Some(dd) = define(&d) {
                walk(&dd.e, &mut inner);
            }
            for n in inner {
                if define(&n).is_some() {
                    todo.push(n.clone());
                }
                names.insert(n);
            }
        }
        users.entry(user).or_default().extend(names);
    }
    let used = |n: &str| -> BTreeSet<String> {
        users
            .iter()
            .filter(|(_, ns)| ns.contains(n))
            .map(|(u, _)| u.clone())
            .collect()
    };
    let has = |list: &[(&str, u16)], n: &str| list.iter().any(|x| x.0 == n);
    let mut rows = Vec::new();
    for (n, q) in &b.queries {
        rows.push(Row {
            kind: "query",
            name: n.clone(),
            sig: format!("{n}{}{}", args(&q.args), qtype(&q.ty)),
            implemented: has(host.queries, n),
            used_by: used(n),
        });
    }
    let commands: BTreeSet<&String> = b
        .commands
        .keys()
        .chain(b.lists.get("command").into_iter().flatten())
        .collect();
    for n in commands {
        rows.push(Row {
            kind: "command",
            name: n.clone(),
            sig: format!("{n}{}", args(b.commands.get(n).unwrap_or(&None))),
            implemented: has(host.actions, n),
            used_by: used(n),
        });
    }
    for (n, a) in &b.events {
        let sig = match a {
            None => n.clone(),
            Some(v) => format!("{n}{}", args(&Some(v.clone()))),
        };
        rows.push(Row {
            kind: "event",
            name: n.clone(),
            sig,
            implemented: host.events.iter().any(|e| e.0 == n),
            used_by: used(n),
        });
    }
    for (n, fd) in &b.facts {
        rows.push(Row {
            kind: "fact",
            name: n.clone(),
            sig: format!(
                "{n}({}){}",
                fd.args.join(", "),
                fd.ty.as_ref().map_or(String::new(), |t| format!(": {t}"))
            ),
            implemented: has(host.facts, n),
            used_by: used(n),
        });
    }
    rows
}
