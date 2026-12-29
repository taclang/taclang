//! The default information tier (REFERENCE.md "The model"): a read of the binding whose last parameter is a
//! `tier` may be written without it where a default is in force, and reads at that tier:
//!
//! - **a form's default**: `tier remembered` on a rule, a goal or a reaction covers every expression of the form;
//! - **the prefix**: `remembered X` covers the reads inside X (a query's or define's body, or a part of a form's
//!   expression with a tier other than the form's).
//!
//! The tier is filled in right after parsing (`parse_all`), so the checker, the compiler and every tool see the reads as
//! if written out: a text that writes its tiers decides exactly as the same text with the defaults. An explicit tier
//! always wins, and a read with all its arguments is left as written.

use std::collections::BTreeMap;

use super::ast::{Arg, Decl, Expr, FormKind, Tier, C};
use super::Parsed;

/// The binding's reads whose last parameter is a tier: name -> their arity.
fn tiered_reads(parsed: &[Parsed]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for p in parsed {
        let Ok(f) = &p.form else { continue };
        if f.kind != FormKind::Binding {
            continue;
        }
        for c in &f.clauses {
            if let C::Decl(Decl::Query(qs)) = &c.c {
                for q in qs {
                    if let Some(args) = &q.args {
                        if args.last().is_some_and(|a| a.kind == "tier") {
                            out.insert(q.name.clone(), args.len());
                        }
                    }
                }
            }
        }
    }
    out
}

fn fill(e: &mut Expr, tier: Option<Tier>, reads: &BTreeMap<String, usize>) {
    let tier = match e {
        Expr::Tier { tier, .. } => Some(*tier),
        _ => tier,
    };
    if let (Expr::Call { name, args, line }, Some(t)) = (&mut *e, tier) {
        if reads.get(name.as_str()) == Some(&(args.len() + 1))
            && args.iter().all(|a| a.label.is_none())
        {
            args.push(Arg {
                label: None,
                e: Expr::word(t.name(), *line),
            });
        }
    }
    for c in e.children_mut() {
        fill(c, tier, reads);
    }
}

/// Fills in the default tiers of every parsed form (`parse_all`).
pub fn fill_defaults(parsed: &mut [Parsed]) {
    let reads = tiered_reads(parsed);
    if reads.is_empty() {
        return;
    }
    for p in parsed.iter_mut() {
        let Ok(f) = &mut p.form else { continue };
        let tier = f.clauses.iter().find_map(|c| match c.c {
            C::TierDefault(t) => Some(t),
            _ => None,
        });
        super::locals::all_exprs_mut(f, &mut |e| fill(e, tier, &reads));
    }
}
