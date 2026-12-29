//! The clauses a text may leave out, written out after parsing and before the forms are checked (`parse_all`):
//!
//! - a loop's `rules Pn` gives the rules and goals below that loop's heading their `priority`;
//! - `default in heading` puts a rule or goal below a loop's heading into that loop;
//! - `default scope|cycle|wants|orient|decide|act|assess|weights` fills the clause a form's kind requires.
//!
//! A written clause always wins. The `default` lines are the binding's: without them a text is refused.

use std::collections::BTreeSet;

use super::ast::{Clause, Decl, DefaultDecl, Expr, Form, FormKind, Wants, C};
use super::parse::ParseError;
use super::Parsed;

#[derive(Default)]
struct Defaults {
    scope: Option<Vec<String>>,
    cycle: Option<Expr>,
    wants: bool,
    /// Of `orient`, `decide`, `act` and `assess`: the empty blocks to fill in.
    blocks: BTreeSet<String>,
    weights: bool,
    heading: bool,
}

/// Writes the headings' placement and priorities and then the defaults into every parsed form.
pub fn apply(parsed: &mut [Parsed]) {
    let d = collect(parsed);
    place(parsed, &d);
    for p in parsed.iter_mut() {
        if let Ok(f) = &mut p.form {
            fill(f, &d);
        }
    }
}

/// The binding's `default` lines; one declared twice refuses the second binding form.
fn collect(parsed: &mut [Parsed]) -> Defaults {
    let mut d = Defaults::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for p in parsed.iter_mut() {
        let Ok(f) = &p.form else { continue };
        if f.kind != FormKind::Binding {
            continue;
        }
        let mut twice = None;
        for c in &f.clauses {
            let C::Decl(Decl::Default(x)) = &c.c else {
                continue;
            };
            let word = x.word();
            if !seen.insert(word.clone()) {
                twice = Some(ParseError {
                    line: c.line,
                    msg: format!("the default `{word}` is declared twice"),
                });
                continue;
            }
            match x {
                DefaultDecl::Scope(v) => d.scope = Some(v.clone()),
                DefaultDecl::Cycle(e) => d.cycle = Some(e.clone()),
                DefaultDecl::Wants => d.wants = true,
                DefaultDecl::Block(k) => {
                    d.blocks.insert(k.clone());
                }
                DefaultDecl::Weights => d.weights = true,
                DefaultDecl::InHeading => d.heading = true,
                // (`Binding::from_forms` reads it: the facts are its tables)
                DefaultDecl::FactByMark => {}
            }
        }
        if let Some(e) = twice {
            p.form = Err(e);
        }
    }
    d
}

/// The rules and goals below a loop's heading in the same file: `in` that loop, unless some loop's `runs` names the
/// form or a loop runs `rest`; and the loop's `rules Pn` where the form has no priority of its own.
fn place(parsed: &mut [Parsed], d: &Defaults) {
    let mut named: BTreeSet<String> = BTreeSet::new();
    for p in parsed.iter() {
        let Ok(f) = &p.form else { continue };
        if f.kind.is_loop() {
            for c in &f.clauses {
                if let C::Runs(v) = &c.c {
                    named.extend(v.iter().cloned());
                }
            }
        }
    }
    let rest = named.contains("rest");
    // the loop whose heading stands above: its file, name and `rules`
    let mut above: Option<(String, String, Option<u8>)> = None;
    for p in parsed.iter_mut() {
        let Ok(f) = &mut p.form else { continue };
        if above.as_ref().is_some_and(|a| a.0 != p.path) {
            above = None;
        }
        if f.kind.is_loop() {
            let rules: Vec<u8> = f
                .clauses
                .iter()
                .filter_map(|c| match c.c {
                    C::Rules(n) => Some(n),
                    _ => None,
                })
                .collect();
            // one `rules` is used up here; two stay for the check that refuses them
            if rules.len() == 1 {
                f.clauses.retain(|c| !matches!(c.c, C::Rules(_)));
            }
            above = Some((p.path.clone(), f.name.clone(), rules.first().copied()));
            continue;
        }
        let Some((_, name, rules)) = &above else {
            continue;
        };
        if !matches!(f.kind, FormKind::Rule | FormKind::Goal) {
            continue;
        }
        let line = f.line;
        if d.heading && !rest && !named.contains(&f.name) && !has(f, |c| matches!(c, C::In(_))) {
            f.clauses.push(Clause {
                line,
                c: C::In(name.clone()),
            });
        }
        if let Some(n) = rules {
            if !has(f, |c| matches!(c, C::Priority(_) | C::PriorityAs(_))) {
                f.clauses.push(Clause {
                    line,
                    c: C::Priority(*n),
                });
            }
        }
    }
}

fn has(f: &Form, p: impl Fn(&C) -> bool) -> bool {
    f.clauses.iter().any(|c| p(&c.c))
}

/// The clauses the form's kind requires and the binding gives a default for.
fn fill(f: &mut Form, d: &Defaults) {
    let kind = f.kind;
    let line = f.line;
    let add = |f: &mut Form, c: C| f.clauses.push(Clause { line, c });
    let scoped =
        matches!(kind, FormKind::Rule | FormKind::Goal | FormKind::Constraint) || kind.is_loop();
    if scoped && !has(f, |c| matches!(c, C::Scope(_))) {
        if let Some(s) = &d.scope {
            f.clauses.insert(
                0,
                Clause {
                    line,
                    c: C::Scope(s.clone()),
                },
            );
        }
    }
    if kind == FormKind::Goal && d.wants && !has(f, |c| matches!(c, C::Wants(_))) {
        add(f, C::Wants(Wants::None));
    }
    if !kind.is_loop() {
        return;
    }
    if let Some(e) = &d.cycle {
        if !has(f, |c| matches!(c, C::Cycle(_))) {
            add(f, C::Cycle(e.clone()));
        }
    }
    for b in ["orient", "decide", "act", "assess"] {
        if d.blocks.contains(b) && !has(f, |c| matches!(c, C::Block(k, _) if k == b)) {
            add(f, C::Block(b.to_string(), Vec::new()));
        }
    }
    if kind == FormKind::Strategy && d.weights && !has(f, |c| matches!(c, C::Weights(_))) {
        add(f, C::Weights(Vec::new()));
    }
}
