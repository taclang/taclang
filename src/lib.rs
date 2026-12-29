//! Taclang, a language for strategy and tactics: its parser, checker and compiler (docs/INTERPRETER.md).
//! The language names no game. A game supplies a binding (its vocabulary, written as a Taclang `binding`
//! form) and a host (the queries, fields, facts and actions behind those names, `compile::Host`).
//!
//! The chain: **parse** once (`lex`, `parse`: braces or the texts' layout), **check**
//! (`check`: names against the binding, types and units, the static checks),
//! **lower** to closures (`compile`). Only the lowered form runs per think; the text is never read
//! again (except by the development watch, which recompiles a changed file once).
//!
//! No general script engine: the runtime of claims, priorities, allocation, holds and goal
//! instances is the host's; this crate turns rule bodies (conditions, scores, actions) into
//! functions that runtime calls, and their results into effects it applies.

pub mod ast;
pub mod binding;
pub mod check;
pub mod compile;
pub mod defaults;
pub mod dump;
pub mod inputs;
pub mod inventory;
pub mod keywords;
pub mod lex;
pub mod locals;
#[cfg(feature = "memprof")]
pub mod memprof;
pub mod outcome;
pub mod parse;
pub mod probe;
#[cfg(feature = "prof")]
pub mod prof;
pub mod respond;
pub mod rows;
pub mod situ;
pub mod spend;
pub mod tasks;
pub mod taxonomy;
pub mod tiers;
pub mod tree;
pub mod twin;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_abilities;
#[cfg(test)]
mod tests_alloc;
#[cfg(test)]
mod tests_assess;
#[cfg(test)]
mod tests_assess_run;
#[cfg(test)]
mod tests_compact;
#[cfg(test)]
mod tests_constructs;
#[cfg(test)]
mod tests_defaults;
#[cfg(test)]
mod tests_dump;
#[cfg(test)]
mod tests_else;
#[cfg(test)]
mod tests_facts_by_mark;
#[cfg(test)]
mod tests_inputs;
#[cfg(test)]
mod tests_ladders;
#[cfg(test)]
mod tests_locals;
#[cfg(test)]
mod tests_probe;
#[cfg(test)]
mod tests_queries;
#[cfg(test)]
mod tests_queues;
#[cfg(test)]
mod tests_rows;
#[cfg(test)]
mod tests_semantics;
#[cfg(test)]
mod tests_slots;
#[cfg(test)]
mod tests_spend;
#[cfg(test)]
mod tests_tables;
#[cfg(test)]
mod tests_tables_run;
#[cfg(test)]
mod tests_tasks;
#[cfg(test)]
mod tests_taxonomy;
#[cfg(test)]
mod tests_tiers;
#[cfg(test)]
mod tests_tree;
#[cfg(test)]
mod tests_twin;
#[cfg(test)]
mod tests_util;
#[cfg(test)]
mod tests_wrappers;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use ast::{Form, FormKind};
use binding::Binding;
use check::{Class, Diag, Sev};
use compile::HostTable;

/// A memory profile's mark (the `memprof` feature; nothing without it).
#[inline]
fn prof_mark(_label: impl FnOnce() -> String) {
    #[cfg(feature = "memprof")]
    memprof::mark(_label());
}

/// A text to read: a `.tacl` file, or one fenced block of a Markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    pub text: String,
    /// The line number of the text's first line in its file.
    pub first_line: u32,
}

/// One chunk (a form, or what stands where one should) and its parse.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub path: String,
    pub line: u32,
    /// The line of the chunk's last token (the form's text is `line..=end_line`).
    pub end_line: u32,
    /// The chunk's first words (the report names it by them).
    pub head: String,
    pub form: Result<Form, parse::ParseError>,
}

/// The `*.tacl` files of `dir`, by name.
pub fn read_dir(dir: &Path) -> Result<Vec<Source>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "tacl"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            std::fs::read_to_string(&p)
                .map(|text| Source {
                    path: p.display().to_string(),
                    text,
                    first_line: 1,
                })
                .map_err(|e| format!("{}: {e}", p.display()))
        })
        .collect()
}

/// The fenced blocks of a Markdown text with no language or `tacl` (a document's rule texts).
pub fn md_blocks(path: &str, text: &str) -> Vec<Source> {
    enum In {
        Text,
        Tacl(u32, String),
        Other,
    }
    let mut out = Vec::new();
    let mut st = In::Text;
    for (n, line) in text.lines().enumerate() {
        if let Some(info) = line.trim_start().strip_prefix("```") {
            st = match std::mem::replace(&mut st, In::Text) {
                In::Tacl(first, body) => {
                    out.push(Source {
                        path: path.into(),
                        text: body,
                        first_line: first,
                    });
                    In::Text
                }
                In::Other => In::Text,
                In::Text if info.trim().is_empty() || info.trim() == "tacl" => {
                    In::Tacl(n as u32 + 2, String::new())
                }
                In::Text => In::Other,
            };
            continue;
        }
        if let In::Tacl(_, body) = &mut st {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// Parses every source: the binding forms first (their units extend the quantities' unit words),
/// then everything.
pub fn parse_all(sources: &[Source]) -> Vec<Parsed> {
    let lexed: Vec<(&Source, Vec<lex::Chunk>)> = sources
        .iter()
        .map(|s| (s, lex::chunks(&lex::lex(&s.text, s.first_line))))
        .collect();
    let mut units: BTreeSet<String> = parse::CORE_UNITS.iter().map(|s| s.to_string()).collect();
    let none = BTreeSet::new();
    for (_, chunks) in &lexed {
        for c in chunks {
            if matches!(c.toks.first().map(|t| &t.tok), Some(lex::Tok::Ident(w)) if w == "binding")
            {
                if let Ok(f) = parse::Parser::new(&c.toks, &none).form() {
                    let b = Binding::from_forms(std::iter::once(&f));
                    units.extend(b.units.keys().cloned());
                }
            }
        }
    }
    let mut out = Vec::new();
    for (s, chunks) in &lexed {
        for c in chunks {
            let head: Vec<String> = c
                .toks
                .iter()
                .take(3)
                .map(|t| match &t.tok {
                    lex::Tok::Ident(w) | lex::Tok::Num(w) => w.clone(),
                    lex::Tok::Str(w) => format!("\"{w}\""),
                    t => format!("{t}"),
                })
                .collect();
            let form = match &c.fault {
                Some((line, msg)) => Err(parse::ParseError {
                    line: *line,
                    msg: msg.clone(),
                }),
                None => parse::Parser::new(&c.toks, &units).form(),
            };
            let end_line = c
                .toks
                .iter()
                .rev()
                .find(|t| !matches!(t.tok, lex::Tok::VSemi | lex::Tok::Eof))
                .map_or(c.line, |t| t.line);
            out.push(Parsed {
                path: s.path.clone(),
                line: c.line,
                end_line,
                head: head.join(" "),
                form,
            });
        }
    }
    // The clauses the texts leave out, written out (`defaults.rs`); then what each form's kind requires.
    defaults::apply(&mut out);
    for p in &mut out {
        if let Some(Err(e)) = p.form.as_ref().ok().map(parse::validate) {
            p.form = Err(e);
        }
    }
    // The local names, written out as forms of their own (`locals.rs`).
    locals::expand(&mut out);
    // The twins' copies, generated at their jobs' places (`twin.rs`; a text without `twin` is unchanged).
    twin::expand(&mut out);
    resolve_overrides(&mut out);
    // The default information tiers, written out (`tiers.rs`).
    tiers::fill_defaults(&mut out);
    out
}

/// The name a replaced query or define takes (`override`): `NAME__super`.
pub fn super_name(name: &str) -> String {
    format!("{name}__super")
}

/// `override query N ...` / `override define N ...` across all sources: the form of that name without `override` (the
/// base) is renamed `N__super`, and the override's `super(...)` calls read it; the override is then the form of the
/// name. Refused (the override becomes an error): no base of that name, a base that is no query or define of the same
/// kind, another parameter list or result type, two overrides of one name, a name `N__super` already taken, and a
/// `super(...)` in a form that overrides nothing. The forms keep their places (the order of the texts is unchanged).
pub fn resolve_overrides(parsed: &mut [Parsed]) {
    use crate::ast::{Expr, C};
    use crate::parse::ParseError;
    use std::collections::BTreeMap;
    let is_over = |f: &Form| f.clauses.iter().any(|c| matches!(c.c, C::Override));
    let mut overs: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut bases: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (i, p) in parsed.iter().enumerate() {
        if let Ok(f) = &p.form {
            names.insert(f.name.clone());
            if is_over(f) {
                overs.entry(f.name.clone()).or_default().push(i);
            } else if matches!(f.kind, FormKind::Define | FormKind::Query) {
                bases.entry(f.name.clone()).or_default().push(i);
            }
        }
    }
    let body = |f: &Form| match f.clauses.first().map(|c| &c.c) {
        Some(C::Define { ty, .. }) => Some(ty.clone()),
        _ => None,
    };
    for (name, idx) in overs {
        let fail = |parsed: &mut [Parsed], i: usize, msg: String| {
            let line = parsed[i].line;
            parsed[i].form = Err(ParseError { line, msg });
        };
        if idx.len() > 1 {
            for &i in &idx[1..] {
                fail(
                    parsed,
                    i,
                    format!("`{name}` is overridden twice: one override of a name in the texts"),
                );
            }
        }
        let o = idx[0];
        let Some(&b) = bases.get(&name).and_then(|v| v.first()) else {
            fail(
                parsed,
                o,
                format!("`override` of `{name}`: no query or define of that name to replace"),
            );
            continue;
        };
        let sname = super_name(&name);
        if names.contains(&sname) {
            fail(
                parsed,
                o,
                format!("`override` of `{name}`: the name `{sname}` is taken"),
            );
            continue;
        }
        let (bf, of) = match (&parsed[b].form, &parsed[o].form) {
            (Ok(x), Ok(y)) => (x.clone(), y.clone()),
            _ => continue,
        };
        if bf.kind != of.kind {
            fail(
                parsed,
                o,
                format!(
                    "`override` of `{name}`: a {} replaces a {}",
                    of.kind.word(),
                    bf.kind.word()
                ),
            );
            continue;
        }
        let sig = |f: &Form| f.typed.iter().map(|t| t.1.clone()).collect::<Vec<_>>();
        if sig(&bf) != sig(&of) || body(&bf) != body(&of) {
            fail(parsed, o, format!("`override` of `{name}`: another parameter list or result type than the replaced one's"));
            continue;
        }
        if let Ok(f) = &mut parsed[b].form {
            f.name = sname.clone();
        }
        if let Ok(f) = &mut parsed[o].form {
            for c in &mut f.clauses {
                if let C::Define { e, .. } = &mut c.c {
                    e.rename_calls("super", &sname);
                }
            }
        }
    }
    // A `super(...)` left in a define or query that overrides nothing.
    for p in parsed.iter_mut() {
        let bad = match &p.form {
            Ok(f) if matches!(f.kind, FormKind::Define | FormKind::Query) && !is_over(f) => f.clauses.iter().any(
                |c| matches!(&c.c, C::Define { e, .. } if e.any(&|x| matches!(x, Expr::Call { name, .. } if name == "super")
                    || x.is_word("super"))),
            ),
            _ => false,
        };
        if bad {
            let line = p.line;
            p.form = Err(ParseError {
                line,
                msg:
                    "`super(...)` reads the form an `override` replaces: this one overrides nothing"
                        .into(),
            });
        }
    }
}

/// One chunk's verdict for the check tool.
#[derive(Debug, Clone)]
pub struct Verdict {
    pub path: String,
    pub line: u32,
    pub head: String,
    /// The form's name when it parsed.
    pub name: Option<String>,
    pub diags: Vec<Diag>,
    /// For a form that checked clean: `Ok` when the executor can run it, else why not.
    pub runs: Option<Result<(), String>>,
}

impl Verdict {
    pub fn errors(&self) -> usize {
        self.diags.iter().filter(|d| d.sev == Sev::Error).count()
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for d in &self.diags {
            let sev = if d.sev == Sev::Error {
                "error"
            } else {
                "warning"
            };
            let check = d.check.map_or(String::new(), |c| format!(" (check {c})"));
            writeln!(
                f,
                "{}:{}: {sev} [{}]{check}: {}",
                self.path,
                d.line,
                d.class.name(),
                d.msg
            )?;
        }
        Ok(())
    }
}

/// What checking needs besides the texts: the parameter sets, the host's table, the acting priority.
pub struct CheckEnv<'a> {
    pub params: &'a [(String, BTreeMap<String, f64>)],
    pub host: &'a HostTable,
    pub acting_max: u8,
}

/// Parses and checks every source; every chunk gets a verdict.
pub fn check_sources(sources: &[Source], env: &CheckEnv) -> Vec<Verdict> {
    // (The defines' and queries' bodies lowered once for every form's `runs`: `compile::Session`.)
    let _session = compile::Session::begin();
    let parsed = parse_all(sources);
    check_parsed(&parsed, &Texts::new(&parsed, env.host), env, true)
}

/// What the checks read beside a form, made once from the parsed texts.
struct Texts<'a> {
    forms: Vec<&'a Form>,
    b: Binding,
    names: BTreeSet<String>,
    tasks: BTreeSet<String>,
    events: BTreeMap<String, check::EventSig>,
    loops: BTreeMap<String, Vec<(String, String)>>,
}

impl<'a> Texts<'a> {
    fn new(parsed: &'a [Parsed], host: &HostTable) -> Texts<'a> {
        let forms: Vec<&Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
        Texts {
            b: Binding::from_forms(forms.iter().copied()),
            names: forms.iter().map(|f| f.name.clone()).collect(),
            tasks: forms
                .iter()
                .filter_map(|f| f.task.as_ref().map(|t| t.0.clone()))
                .collect(),
            events: host.event_sigs(),
            loops: forms
                .iter()
                .filter(|f| f.kind.is_loop())
                .map(|f| (f.name.clone(), f.typed.clone()))
                .collect(),
            forms,
        }
    }

    /// The checks' context over these texts, with `env`'s parameter sets, table and acting priority.
    fn cx<'b>(&'b self, env: &'b CheckEnv) -> check::Ctx<'b> {
        check::Ctx {
            b: &self.b,
            forms: &self.names,
            tasks: &self.tasks,
            params: env.params,
            events: &self.events,
            acting_max: env.acting_max,
            loops: &self.loops,
            all: &self.forms,
            host: env.host,
        }
    }
}

/// The checks over sources parsed already; every chunk gets a verdict. `lower`: each form that checks clean is lowered
/// too, to fill its `Verdict::runs`; else every `runs` is `None` (`Program::compile_parsed` lowers the forms itself).
fn check_parsed(parsed: &[Parsed], texts: &Texts, env: &CheckEnv, lower: bool) -> Vec<Verdict> {
    let (forms, b) = (texts.forms.as_slice(), &texts.b);
    let cx = texts.cx(env);
    let main_params = env.params.first().map(|p| p.1.clone()).unwrap_or_default();
    // The loop set's checks (9, 10, 11, 15, `runs`) and the spend rule's (70, 71), each with its form.
    let mut set = tree::check_set(forms, b, env.params);
    // The tasks' checks across forms: starts, started and grouped tactics, their clauses.
    set.extend(tasks::check_set(forms, b));
    set.extend(spend::check_set(forms, b));
    // The notes declared by their marks (`default fact by mark`).
    set.extend(check::check_notes(parsed, b, env.params));
    // The classes' owners (72, 73, 74).
    set.extend(taxonomy::check_set(forms, b));
    // A query budget that is no positive number (68), said once: at the first binding form.
    if let Err(v) = check::queries::query_budget(env.params) {
        let at = forms.iter().find(|f| f.kind == FormKind::Binding);
        if let Some(f) = at.or(forms.first()) {
            let msg = format!(
                "the parameter `{}` = {v}: the query budget is a positive number of steps",
                check::queries::QUERY_BUDGET_PARAM
            );
            let d = Diag {
                line: f.line,
                sev: Sev::Error,
                class: Class::Check,
                check: Some(68),
                msg,
            };
            set.push((f.name.clone(), f.line, d));
        }
    }
    // The executor's event kinds must be the binding's where the binding types the event.
    let mismatched: Vec<String> = texts
        .events
        .iter()
        .filter_map(|(n, sig)| match b.events.get(n) {
            Some(Some(s)) if check::EventSig::of(s) != *sig => Some(format!(
                "the executor's `{n}` takes ({}{}), the binding declares ({})",
                sig.args.join(", "),
                sig.at
                    .as_ref()
                    .map_or(String::new(), |a| format!(", at: {a}")),
                s.iter()
                    .map(|a| a
                        .label
                        .as_ref()
                        .map_or(a.kind.clone(), |l| format!("{l}: {}", a.kind)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            _ => None,
        })
        .collect();
    parsed
        .iter()
        .map(|p| match &p.form {
            Err(e) => Verdict {
                path: p.path.clone(),
                line: p.line,
                head: p.head.clone(),
                name: None,
                diags: vec![Diag {
                    line: e.line,
                    sev: Sev::Error,
                    class: Class::Syntax,
                    check: None,
                    msg: e.msg.clone(),
                }],
                runs: None,
            },
            Ok(f) => {
                let mut diags = check::check_form(f, &cx);
                // A tactic's allocation is checked as the goal a text would write `in` the tactic (`task_goal_form`),
                // on the tactic's own lines; what the tactic's checks said already is not said twice.
                let task_goal = task_goal_form(f);
                if let Some(g) = &task_goal {
                    for d in check::check_form(g, &cx) {
                        if !diags.iter().any(|x| x.line == d.line && x.msg == d.msg) {
                            diags.push(d);
                        }
                    }
                }
                if f.kind == FormKind::Binding && !f.name.is_empty() {
                    diags.extend(mismatched.iter().map(|m| Diag {
                        line: f.line,
                        sev: Sev::Error,
                        class: Class::Check,
                        check: Some(47),
                        msg: m.clone(),
                    }));
                }
                diags.extend(
                    set.iter()
                        .filter(|(n, l, _)| *n == f.name && *l == f.line)
                        .map(|x| x.2.clone()),
                );
                let clean = !diags.iter().any(|d| d.sev == Sev::Error);
                // (A binding and a role declare: nothing of theirs runs on its own; a define runs where it is read, and
                // on its own when the host calls it.) (a shared pattern declares too: its tables run where a form uses
                // them.)
                let runs = (lower
                    && clean
                    && (!f.kind.declares()
                        || matches!(f.kind, FormKind::Define | FormKind::Query))
                    && !shared_pattern(f))
                .then(|| match f.kind {
                    FormKind::Reaction => {
                        compile::reaction(f, b, env.host, &main_params).map(|_| ())
                    }
                    FormKind::Goal => {
                        compile::goal_in(f, b, env.host, &main_params, in_params(f, &texts.loops))
                            .map(|_| ())
                    }
                    FormKind::Rule => {
                        compile::rule_in(f, b, env.host, &main_params, in_params(f, &texts.loops))
                            .map(|_| ())
                    }
                    FormKind::Constraint => {
                        compile::constraint(f, b, env.host, &main_params).map(|_| ())
                    }
                    // (A loop runs as part of the root's tree, `tree::tree`; this says whether the runtime reads it, and
                    // for a tactic with `wants` whether its task's goal compiles.)
                    FormKind::Strategy | FormKind::Campaign | FormKind::Tactic => {
                        tree::lower_loop(f, b, env.host, &main_params).and_then(|_| {
                            task_goal.as_ref().map_or(Ok(()), |g| {
                                compile::goal_in(
                                    g,
                                    b,
                                    env.host,
                                    &main_params,
                                    in_params(g, &texts.loops),
                                )
                                .map(|_| ())
                                .map_err(task_goal_error)
                            })
                        })
                    }
                    FormKind::Define | FormKind::Query => match b.defines.get(&f.name) {
                        Some(d) => {
                            compile::define(&f.name, d, b, env.host, &main_params).map(|_| ())
                        }
                        None => Err("no body".into()),
                    },
                    k => Err(format!(
                        "{} form is checked but does not run in this release",
                        a_word(k.word())
                    )),
                });
                Verdict {
                    path: p.path.clone(),
                    line: p.line,
                    head: p.head.clone(),
                    name: Some(f.name.clone()),
                    diags,
                    runs,
                }
            }
        })
        .collect()
}

/// The core features the texts use, each with the forms using it: (category, name) -> form names. The category is
/// `actions`, `reads`, `clauses` or `movement`. Read with the binding's subset set aside, so a feature outside it is
/// listed too: what a binding's subset must cover.
pub fn used_features(
    sources: &[Source],
    env: &CheckEnv,
) -> BTreeMap<(String, String), BTreeSet<String>> {
    let parsed = parse_all(sources);
    let mut texts = Texts::new(&parsed, env.host);
    texts.b.subset = None;
    let cx = texts.cx(env);
    let mut out: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for f in &texts.forms {
        for k in check::check_form_used(f, &cx).1 {
            out.entry(k).or_default().insert(f.name.clone());
        }
    }
    out
}

/// The parameters of an enum's type that a data file writes as a value's name (`main_unit = "light_t"` for a key the
/// binding declares `param toy.*_unit: enum utype;`): from the sources' binding and a map of key to the name written,
/// the numeric entries to merge into the parameters (each value's place in its enum's declaration order, 0 first), or
/// every error, naming the key, the name and the enum's values. A key no `param` line types as an enum is an error too.
pub fn enum_params(
    sources: &[Source],
    written: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, f64>, Vec<String>> {
    let parsed = parse_all(sources);
    let b = Binding::from_forms(parsed.iter().filter_map(|p| p.form.as_ref().ok()));
    let mut out = BTreeMap::new();
    let mut errors = Vec::new();
    for (key, name) in written {
        let Some(e) = b.param_enum(key) else {
            errors.push(format!(
                "the parameter `{key}` = \"{name}\": a name is a value of an enum, and the binding gives `{key}` no enum's type (`param ...: enum E;`)"
            ));
            continue;
        };
        let values = b.enums.get(e).cloned().unwrap_or_default();
        match values.iter().position(|v| v == name) {
            Some(i) => {
                out.insert(key.clone(), i as f64);
            }
            None => errors.push(format!(
                "the parameter `{key}` = \"{name}\": `{name}` is no value of the enum `{e}` (its values: {})",
                values.join(", ")
            )),
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The typed parameters of the loop a decision form is placed in (`in L`; none: in no loop, or L is no loop).
fn in_params<'a>(
    f: &Form,
    loops: &'a BTreeMap<String, Vec<(String, String)>>,
) -> &'a [(String, String)] {
    compile::in_loop(f)
        .and_then(|l| loops.get(&l))
        .map_or(&[], |v| v.as_slice())
}

/// A tactic's allocation as the goal form a text would write `in` the tactic: kind `goal`, the tactic's name, its
/// `scope`, `priority`, `score` (none written: `score 0`), `wants`, `give by`, `min`, `max`, `pick`, `inertia` and
/// `switch margin`, and `in <tactic>` (the tactic's parameters are its names; the host passes an instance's key to
/// `Goal::instances_in`). Each clause keeps the line the tactic has it on, and the added `score 0` and `in` stand on
/// the tactic's first line, so a check or a fault of the goal names the tactic's lines. `None`: the form is no tactic,
/// or it has no `wants`. The goal is never in the forms list: no loop runs it and the decide phase does not see it
/// (`Program::task_wants`).
pub fn task_goal_form(f: &Form) -> Option<Form> {
    use ast::{Clause, Expr, Score, C};
    if f.kind != FormKind::Tactic || !f.clauses.iter().any(|c| matches!(c.c, C::Wants(_))) {
        return None;
    }
    let mut clauses: Vec<Clause> = f
        .clauses
        .iter()
        .filter(|c| {
            matches!(
                c.c,
                C::Scope(_)
                    | C::Priority(_)
                    | C::Score(_)
                    | C::Wants(_)
                    | C::GiveBy(..)
                    | C::Min(_)
                    | C::MinUntil(_)
                    | C::Max(_)
                    | C::Pick(_)
                    | C::Inertia(_)
                    | C::SwitchMargin(_)
            )
        })
        .cloned()
        .collect();
    // the members' tag (`as:`) is the tactic's (`TreeLoop::member_tag`), not the goal's
    for c in &mut clauses {
        if let C::Wants(ast::Wants::Some { alts, .. }) = &mut c.c {
            alts.iter_mut().for_each(|w| w.tag = None);
        }
    }
    if !clauses.iter().any(|c| matches!(c.c, C::Score(_))) {
        let zero = Expr::Num {
            text: "0".into(),
            unit: None,
            line: f.line,
        };
        clauses.push(Clause {
            line: f.line,
            c: C::Score(Score::Plain(zero)),
        });
    }
    clauses.push(Clause {
        line: f.line,
        c: C::In(f.name.clone()),
    });
    Some(Form {
        kind: FormKind::Goal,
        name: f.name.clone(),
        title: f.title.clone(),
        params: Vec::new(),
        typed: Vec::new(),
        event: None,
        task: None,
        clauses,
        line: f.line,
    })
}

/// A form's word in backticks with its article: "an `allocate`", "a `method`".
fn a_word(word: &str) -> String {
    let article = if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{article} `{word}`")
}

/// Why a tactic's task goal does not compile (`task_goal_form`): the goal's own message, with the tactic's line.
fn task_goal_error(e: String) -> String {
    format!("its `wants` (the task's goal, compiled as a goal `in` the tactic): {e}")
}

/// Is `f` a shared pattern of declarations (band sets, response tables, policies)?
fn shared_pattern(f: &Form) -> bool {
    f.kind == FormKind::Pattern && f.clauses.iter().any(|c| matches!(c.c, ast::C::Decl(_)))
}

/// The rows of the shared response tables (a `pattern`'s tables) that the binding drops, because their response lies
/// outside its subset: (table, row, file, line, why).
pub fn dropped_rows(
    sources: &[Source],
    env: &CheckEnv,
) -> Vec<(String, String, String, u32, String)> {
    let parsed = parse_all(sources);
    let texts = Texts::new(&parsed, env.host);
    let cx = texts.cx(env);
    let mut out = Vec::new();
    for p in &parsed {
        let Ok(f) = &p.form else { continue };
        if f.kind == FormKind::Pattern {
            out.extend(
                check::check_form_dropped(f, &cx)
                    .into_iter()
                    .map(|(t, r, l, why)| (t, r, p.path.clone(), l, why)),
            );
        }
    }
    out
}

/// The compiled texts a host runs (see the module comment).
pub struct Program {
    pub reactions: BTreeMap<String, compile::Reaction>,
    pub goals: BTreeMap<String, compile::Goal>,
    /// The allocation of each tactic of the tree with `wants`, by the tactic's name: its goal (`task_goal_form`),
    /// compiled as a goal `in` the tactic. No loop runs it and the decide phase does not see it; the host's task
    /// allocation calls its evaluators per running instance (`instances_in` with the instance's key, `give_by`,
    /// `until_holds`, `max_units`, `pick`, `inertia`, `switch_margin`, `min_wants`). A tactic whose goal does not
    /// compile is not here (`not_executable` names it and says why).
    pub task_wants: BTreeMap<String, compile::Goal>,
    /// Rules (triggered behaviour).
    pub rules: BTreeMap<String, compile::Rule>,
    /// Top-level defines the host calls; every define also runs inline where a form reads it.
    pub defines: BTreeMap<String, compile::Func>,
    /// Constraints (refusals of an action, such as a placement, and fixes of one argument, such as a path's lanes), asked
    /// by the runtime about one action at a time.
    pub constraints: BTreeMap<String, compile::Constraint>,
    /// The loop tree (the root, its sub-loops, cycles, goals, wakes, records; `tree.rs`), when
    /// the texts have a root strategy; the binding's runtime runs it.
    pub tree: Option<Arc<tree::Tree>>,
    /// The binding's situation kinds, metrics and vectors as Orient's procedure runs them (`situ::Plan`), when the
    /// binding declares a situation.
    pub situations: Option<Arc<situ::Plan>>,
    /// The response tables as the runtime reads them (`respond::Table`); a binding's runtime evaluates them for its
    /// forms' `takes`, `propose from`, `choose ... from` and reads.
    pub tables: BTreeMap<String, Arc<respond::Table>>,
    /// Forms that checked clean but cannot run, and why.
    pub not_executable: Vec<(String, String)>,
    /// The files it was compiled from.
    pub files: Vec<String>,
    /// The parameters it was compiled with (as loaded; a test recompiles with its own numbers over them).
    pub params: BTreeMap<String, f64>,
    /// The binding's enum values in declaration order (`Binding::enum_order`): a value's code (`Val::Ent(ENUM_KIND,
    /// code)`) is its place here, or where it was compiled with `EnumCodes::Names` `binding::enum_code` of its name.
    /// `enum_code` and `enum_name` translate either way.
    pub enums: Vec<String>,
    /// How its enum values are numbered (the setting in force at its compile).
    pub enum_codes: compile::EnumCodes,
    /// The resources must be spent (`spend.rs`): each resource of the binding with the forms that answer its float
    /// (check 71), in the texts' order; empty where the binding declares none.
    pub answers: BTreeMap<String, Vec<String>>,
}

impl Program {
    /// The code of a declared enum value (none: no value of that name).
    pub fn enum_code(&self, name: &str) -> Option<i64> {
        let i = self.enums.iter().position(|e| e == name)?;
        Some(match self.enum_codes {
            compile::EnumCodes::Places => i as i64,
            compile::EnumCodes::Names => binding::enum_code(name),
        })
    }

    /// The declared enum value of a code (none: no value has it).
    pub fn enum_name(&self, code: i64) -> Option<&str> {
        match self.enum_codes {
            compile::EnumCodes::Places => {
                usize::try_from(code).ok().and_then(|i| self.enums.get(i))
            }
            compile::EnumCodes::Names => self.enums.iter().find(|e| binding::enum_code(e) == code),
        }
        .map(String::as_str)
    }

    /// The root's spend thresholds (`spend.rs`), in the root's order; none without a root or resources.
    pub fn spends(&self) -> &[spend::Spend] {
        self.tree
            .as_ref()
            .map_or(&[], |t| t.root().spend.as_slice())
    }
}

impl fmt::Debug for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Program {{ reactions: {:?}, goals: {:?}, task_wants: {:?}, rules: {:?}, defines: {:?}, constraints: {:?}, files: {:?} }}", self.reactions.keys().collect::<Vec<_>>(), self.goals.keys().collect::<Vec<_>>(), self.task_wants.keys().collect::<Vec<_>>(), self.rules.keys().collect::<Vec<_>>(), self.defines.keys().collect::<Vec<_>>(), self.constraints.keys().collect::<Vec<_>>(), self.files)
    }
}

impl Program {
    /// Parses, checks and lowers `sources` against `params`; any error refuses the whole set (like a
    /// bad data file), with every error as `file:line: message`.
    pub fn compile(
        sources: &[Source],
        params: &BTreeMap<String, f64>,
        host: &HostTable,
        acting_max: u8,
    ) -> Result<Program, Vec<String>> {
        Self::compile_warned(sources, params, host, acting_max).map(|x| x.0)
    }

    /// `compile`, with the checker's warnings as `file:line: message` in the order `check_sources` gives them: one check
    /// and one lowering give the program and the warnings.
    pub fn compile_warned(
        sources: &[Source],
        params: &BTreeMap<String, f64>,
        host: &HostTable,
        acting_max: u8,
    ) -> Result<(Program, Vec<String>), Vec<String>> {
        prof_mark(|| "compile: start".into());
        let parsed = parse_all(sources);
        prof_mark(|| "compile: parsed".into());
        Self::compile_parsed(sources, &parsed, params, host, acting_max)
    }

    /// `compile_warned` over texts that are parsed already (`parsed`: `parse_all` of `sources`): a host that reads the
    /// forms itself parses them once. `sources` names the program's files, one without a form among them.
    pub fn compile_parsed(
        sources: &[Source],
        parsed: &[Parsed],
        params: &BTreeMap<String, f64>,
        host: &HostTable,
        acting_max: u8,
    ) -> Result<(Program, Vec<String>), Vec<String>> {
        let sets = [("the data".to_string(), params.clone())];
        let env = CheckEnv {
            params: &sets,
            host,
            acting_max,
        };
        // (Checked without lowering: the forms are lowered once, below.)
        let texts = Texts::new(parsed, host);
        let verdicts = check_parsed(parsed, &texts, &env, false);
        prof_mark(|| "compile: checked (the verdicts)".into());
        let said = |error: bool| -> Vec<String> {
            verdicts
                .iter()
                .flat_map(|v| {
                    v.diags
                        .iter()
                        .filter(move |d| (d.sev == Sev::Error) == error)
                        .map(move |d| format!("{}:{}: {}", v.path, d.line, d.msg))
                })
                .collect()
        };
        let errors = said(true);
        if !errors.is_empty() {
            return Err(errors);
        }
        let warnings = said(false);
        // (The program is built from what the checks read: the same forms, binding and loops.)
        let Texts {
            forms, b, loops, ..
        } = texts;
        // two values with one code refuse the texts
        if let Some(e) = b.enum_code_clash() {
            return Err(vec![e]);
        }
        // (Every define's and query's body lowered once and shared by its call sites in every form: `compile::Session`.
        // It ends before `b` is dropped, as its keys name the binding.)
        let _session = compile::Session::begin();
        // (The legacy evaluation where the parameters ask for it, `compile::LEGACY_EVAL_PARAM`; else the setting in force.)
        let _legacy = params
            .get(compile::LEGACY_EVAL_PARAM)
            .map(|v| compile::LegacyEval::begin(*v >= 1.0));
        let tree = tree::tree(&forms, &b, host, params)?;
        prof_mark(|| "compile: the loop tree".into());
        let situations = compile::plan(&b, host, params)
            .map_err(|e| vec![format!("the binding's situations: {e}")])?;
        let mut p = Program {
            reactions: BTreeMap::new(),
            goals: BTreeMap::new(),
            task_wants: BTreeMap::new(),
            rules: BTreeMap::new(),
            defines: BTreeMap::new(),
            constraints: BTreeMap::new(),
            tree: None,
            situations: None,
            tables: BTreeMap::new(),
            not_executable: Vec::new(),
            files: sources.iter().map(|s| s.path.clone()).collect(),
            params: params.clone(),
            enums: b.enum_order.clone(),
            enum_codes: compile::EnumCodes::current(),
            answers: spend::answering(&forms, &b),
        };
        if let Some(s) = situations {
            p.not_executable.extend(s.refused.iter().cloned());
            p.situations = Some(Arc::new(s));
        }
        for name in b.tables.keys() {
            match compile::table(&b, host, params, name) {
                Ok(t) => {
                    p.tables.insert(name.clone(), t);
                }
                Err(e) => p.not_executable.push((format!("responses {name}"), e)),
            }
        }
        prof_mark(|| "compile: the situations and tables".into());
        for f in forms {
            match f.kind {
                FormKind::Reaction => match compile::reaction(f, &b, host, params) {
                    Ok(r) => {
                        p.reactions.insert(f.name.clone(), r);
                    }
                    Err(e) => p.not_executable.push((f.name.clone(), e)),
                },
                FormKind::Goal => match compile::goal_in(f, &b, host, params, in_params(f, &loops))
                {
                    Ok(g) => {
                        p.goals.insert(f.name.clone(), g);
                    }
                    Err(e) => p.not_executable.push((f.name.clone(), e)),
                },
                FormKind::Rule => match compile::rule_in(f, &b, host, params, in_params(f, &loops))
                {
                    Ok(r) => {
                        p.rules.insert(f.name.clone(), r);
                    }
                    Err(e) => p.not_executable.push((f.name.clone(), e)),
                },
                // A define runs where a form reads it (lowered inline), and on its own where the host calls it; a role
                // is the allocation's.
                FormKind::Define | FormKind::Query => {
                    if let Some(d) = b.defines.get(&f.name) {
                        match compile::define(&f.name, d, &b, host, params) {
                            Ok(x) => {
                                p.defines.insert(f.name.clone(), x);
                            }
                            Err(e) => p.not_executable.push((f.name.clone(), e)),
                        }
                    }
                }
                FormKind::Constraint => match compile::constraint(f, &b, host, params) {
                    Ok(c) => {
                        p.constraints.insert(f.name.clone(), c);
                    }
                    Err(e) => p.not_executable.push((f.name.clone(), e)),
                },
                FormKind::Binding | FormKind::Role => {}
                // A shared pattern's tables are `p.tables`.
                FormKind::Pattern if shared_pattern(f) => {}
                // A loop of the root's tree runs in it; one the tree does not reach does not run. A tactic's `wants` is
                // its task's goal, compiled as a goal `in` the tactic (`task_goal_form`).
                FormKind::Strategy | FormKind::Campaign | FormKind::Tactic
                    if tree.as_ref().is_some_and(|t| t.get(&f.name).is_some()) =>
                {
                    if let Some(g) = task_goal_form(f) {
                        match compile::goal_in(&g, &b, host, params, in_params(&g, &loops)) {
                            Ok(goal) => {
                                p.task_wants.insert(f.name.clone(), goal);
                            }
                            Err(e) => p.not_executable.push((f.name.clone(), task_goal_error(e))),
                        }
                    }
                }
                k => p.not_executable.push((
                    f.name.clone(),
                    format!("{} form does not run in this release", a_word(k.word())),
                )),
            }
            prof_mark(|| format!("form {} {}", f.kind.word(), f.name));
        }
        p.tree = tree.map(Arc::new);
        Ok((p, warnings))
    }
}

// ------------------------------------------------------------------ the development watch (hot reload)

pub type Compiler = Box<dyn Fn(&[Source]) -> Result<Program, Vec<String>> + Send>;

/// A folder of `.tacl` files watched for edits (docs/INTERPRETER.md "Hot reload"): a changed file
/// is recompiled; a broken edit keeps the last good program and prints its errors.
pub struct Watch {
    dir: PathBuf,
    stamp: Vec<(PathBuf, Option<SystemTime>, u64)>,
    compile: Compiler,
    pub current: Option<Arc<Program>>,
    /// Raised by every good recompile.
    pub generation: u64,
    /// The last broken edit's errors (cleared by a good one).
    pub errors: Vec<String>,
}

impl Watch {
    pub fn new(dir: &Path, compile: Compiler, current: Option<Arc<Program>>) -> Watch {
        Watch {
            dir: dir.to_path_buf(),
            stamp: stamp_of(dir),
            compile,
            current,
            generation: 1,
            errors: Vec::new(),
        }
    }

    /// Looks at the files now; recompiles when one changed. True when a new program was compiled.
    pub fn poll(&mut self) -> bool {
        let now = stamp_of(&self.dir);
        if now == self.stamp {
            return false;
        }
        self.stamp = now;
        match read_dir(&self.dir)
            .map_err(|e| vec![e])
            .and_then(|s| (self.compile)(&s))
        {
            Ok(p) => {
                self.current = Some(Arc::new(p));
                self.generation += 1;
                self.errors.clear();
                true
            }
            Err(errs) => {
                self.errors = errs;
                false
            }
        }
    }
}

fn stamp_of(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let mut v: Vec<(PathBuf, Option<SystemTime>, u64)> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "tacl"))
                .map(|p| {
                    let m = std::fs::metadata(&p).ok();
                    let t = m.as_ref().and_then(|m| m.modified().ok());
                    let n = m.map_or(0, |m| m.len());
                    (p, t, n)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}
