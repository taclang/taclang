//! Unit and infrastructure classes: every class a game's types fall into is owned by a logic of its own (docs/UNITS.md,
//! docs/INFRASTRUCTURE.md; checks 72, 73, 74).
//!
//! A binding that classifies its types says so and carries the classification the unit analysis wrote:
//!
//! - `taxonomy domains ground, surface, ...;` opts in and names the domains the game has;
//! - `classify k, ...: unit DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...];` places kinds that move (units), and
//!   `classify k, ...: infrastructure DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...];` kinds that stand still; the
//!   first class is the primary one, the others make the kind multi-role; an attribute with a target is written
//!   `specialist(air)`;
//! - `class C follows D;` (or `follows none`) and `infra_class C follows D;` declare a class deliberately run by
//!   another's logic, or by none.
//!
//! A form says which classes its actions are the logic of: `owns class C, ...` or `owns infra_class C, ...` (a rule, a
//! goal or a reaction). A role may be filled by a class: `fill class C [with A]`. The checks:
//!
//! - **72** (error): where the texts have a root strategy, every unit class some classified kind qualifies for (primary
//!   or other) is owned by a form, or follows an owned class (`follows none`: by nobody, deliberately);
//! - **73** (warning): a form that owns unit classes and binds (its `each`) units of a kind none of whose classes it
//!   owns, and that its wants do not name: it orders another class's units;
//! - **74** (error): as 72, for the infrastructure classes.
//!
//! The declarations themselves are checked here too (check 72 for units, 74 for infrastructure): known domains, classes,
//! attributes and visibilities, declared kinds, each kind classified once, fallbacks without cycles. A binding without
//! `taxonomy` is untouched: none of its words is reserved and none of its names is shadowed.

use std::collections::{BTreeMap, BTreeSet};

use super::ast::{ClassifyDecl, Decl, Form, FormKind, Wants, C};
use super::binding::Binding;
use super::check::{Class, Diag, Sev};

/// The domains a binding may name (UNITS.md 2.2; a game with one air layer names `air`).
pub const DOMAINS: [&str; 7] = [
    "ground",
    "surface",
    "subsurface",
    "low_air",
    "high_air",
    "air",
    "space",
];

/// The visibilities (UNITS.md 2.2).
pub const VISIBILITY: [&str; 3] = ["visible", "stealthy", "disguised"];

/// The unit classes (UNITS.md 2.3).
pub const UNIT_CLASSES: [&str; 10] = [
    "line",
    "scout",
    "fire_support",
    "strike",
    "support",
    "controller",
    "worker",
    "key_piece",
    "transport",
    "covert",
];

/// The unit attributes (UNITS.md 2.4); `specialist` takes its target.
pub const UNIT_ATTRS: [&str; 23] = [
    "microable",
    "raider",
    "tank",
    "splash",
    "specialist",
    "committed",
    "fragile",
    "elite",
    "multi_role",
    "modal",
    "detector",
    "spawner",
    "spawned",
    "temporary",
    "consumed",
    "energy",
    "area_denial",
    "decoy",
    "teleport",
    "sortie",
    "stealthy",
    "disguised",
    "terrain_free",
];

/// The infrastructure classes (INFRASTRUCTURE.md 2.3).
pub const INFRA_CLASSES: [&str; 14] = [
    "production",
    "economy",
    "capacity",
    "construction",
    "technology",
    "service",
    "defence",
    "barrier",
    "sensor",
    "protection",
    "strategic",
    "transit",
    "headquarters",
    "decoy",
];

/// The infrastructure attributes (INFRASTRUCTURE.md 2.4); `specialist` takes its target.
pub const INFRA_ATTRS: [&str; 19] = [
    "hardened",
    "exposed",
    "upkeep",
    "needs_territory",
    "resource_spot",
    "relocatable",
    "modal",
    "stealthy",
    "disguised",
    "specialist",
    "long_reach",
    "area_denial",
    "consumed",
    "stockpile",
    "detector",
    "jammer",
    "elite",
    "key",
    "multi_role",
];

/// One classified kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub infra: bool,
    pub domain: String,
    pub visibility: String,
    /// The primary class first.
    pub classes: Vec<String>,
    pub attrs: Vec<String>,
    pub line: u32,
}

/// The binding's classification (`Binding::taxonomy`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Taxonomy {
    /// The domains `taxonomy` names, and its line (none: `classify` without `taxonomy`).
    pub domains: Vec<String>,
    pub line: Option<u32>,
    /// kind -> its entry (the first `classify` of a kind; a second is refused).
    pub entries: BTreeMap<String, Entry>,
    /// (infrastructure, class) -> (the class it follows, none: nobody; its line).
    pub follows: BTreeMap<(bool, String), (Option<String>, u32)>,
    /// Every `classify` line with its line, for the declarations' check.
    pub decls: Vec<(ClassifyDecl, u32)>,
}

fn vocab(infra: bool) -> (&'static [&'static str], &'static [&'static str]) {
    if infra {
        (&INFRA_CLASSES, &INFRA_ATTRS)
    } else {
        (&UNIT_CLASSES, &UNIT_ATTRS)
    }
}

fn word(infra: bool) -> &'static str {
    if infra {
        "infra_class"
    } else {
        "class"
    }
}

fn check_no(infra: bool) -> u8 {
    if infra {
        74
    } else {
        72
    }
}

impl Taxonomy {
    /// Adds a declaration (`Binding::from_forms`).
    pub fn add(&mut self, d: &Decl, line: u32) {
        match d {
            Decl::Taxonomy(ds) => {
                if self.line.is_none() {
                    self.line = Some(line);
                }
                for x in ds {
                    if !self.domains.contains(x) {
                        self.domains.push(x.clone());
                    }
                }
            }
            Decl::Classify(c) => {
                self.decls.push(((**c).clone(), line));
                for k in &c.kinds {
                    self.entries.entry(k.clone()).or_insert_with(|| Entry {
                        infra: c.infra,
                        domain: c.domain.clone(),
                        visibility: c.visibility.clone().unwrap_or_else(|| "visible".into()),
                        classes: c.classes.clone(),
                        attrs: c.attrs.clone(),
                        line,
                    });
                }
            }
            Decl::Follows { infra, class, by } => {
                self.follows
                    .entry((*infra, class.clone()))
                    .or_insert((by.clone(), line));
            }
            _ => {}
        }
    }

    /// Every class a kind qualifies for, the primary first (none: not classified).
    pub fn classes_of(&self, kind: &str) -> &[String] {
        self.entries.get(kind).map_or(&[], |e| e.classes.as_slice())
    }

    /// Does the kind qualify for the class?
    pub fn is_class(&self, kind: &str, class: &str) -> bool {
        self.classes_of(kind).iter().any(|c| c == class)
    }

    /// Has the kind the attribute (`specialist(air)` as written, or `specialist` for any target)?
    pub fn has_attr(&self, kind: &str, attr: &str) -> bool {
        self.entries.get(kind).is_some_and(|e| {
            e.attrs
                .iter()
                .any(|a| a == attr || a.split('(').next() == Some(attr))
        })
    }

    /// The classes of one side (units or infrastructure) that at least one classified kind qualifies for, each with the
    /// kinds that do, in the vocabulary's order.
    pub fn present(&self, infra: bool) -> Vec<(String, Vec<String>)> {
        let (classes, _) = vocab(infra);
        classes
            .iter()
            .filter_map(|c| {
                let kinds: Vec<String> = self
                    .entries
                    .iter()
                    .filter(|(_, e)| e.infra == infra && e.classes.iter().any(|x| x == c))
                    .map(|(k, _)| k.clone())
                    .collect();
                (!kinds.is_empty()).then(|| (c.to_string(), kinds))
            })
            .collect()
    }

    /// The kinds of a class (with an attribute: those that have it too), for a role's `fill class C [with A]`.
    pub fn kinds_of(&self, infra: bool, class: &str, attr: Option<&str>) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(k, e)| {
                e.infra == infra
                    && e.classes.iter().any(|c| c == class)
                    && attr.is_none_or(|a| self.has_attr(k, a))
            })
            .map(|(k, _)| k.clone())
            .collect()
    }
}

/// The classes a form's `owns` clauses name: (infrastructure, class).
pub fn owns(f: &Form) -> BTreeSet<(bool, String)> {
    f.clauses
        .iter()
        .filter_map(|c| match &c.c {
            C::Owns { infra, classes } => Some(classes.iter().map(move |x| (*infra, x.clone()))),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Each class of the binding's classification with the forms that own it, in the texts' order: (infrastructure, class)
/// -> form names. A class that follows another is owned by that one's owners (`follows none`: by nobody, and listed with
/// no form).
pub fn owning(forms: &[&Form], b: &Binding) -> BTreeMap<(bool, String), Vec<String>> {
    let mut out = BTreeMap::new();
    let Some(t) = &b.taxonomy else { return out };
    let mut direct: BTreeMap<(bool, String), Vec<String>> = BTreeMap::new();
    for f in forms {
        for k in owns(f) {
            let v = direct.entry(k).or_default();
            if !v.contains(&f.name) {
                v.push(f.name.clone());
            }
        }
    }
    for infra in [false, true] {
        for (c, _) in t.present(infra) {
            // Follow the fallbacks (at most as many steps as there are fallbacks: a cycle owns nothing).
            let mut at = c.clone();
            let mut owners = direct
                .get(&(infra, at.clone()))
                .cloned()
                .unwrap_or_default();
            for _ in 0..=t.follows.len() {
                if !owners.is_empty() {
                    break;
                }
                match t.follows.get(&(infra, at.clone())) {
                    Some((Some(next), _)) => {
                        at = next.clone();
                        owners = direct
                            .get(&(infra, at.clone()))
                            .cloned()
                            .unwrap_or_default();
                    }
                    _ => break,
                }
            }
            out.insert((infra, c), owners);
        }
    }
    out
}

/// Is a class deliberately owned by nobody (it, or a class it follows, `follows none`)?
fn follows_none(t: &Taxonomy, infra: bool, class: &str) -> bool {
    let mut at = class.to_string();
    for _ in 0..=t.follows.len() {
        match t.follows.get(&(infra, at.clone())) {
            Some((None, _)) => return true,
            Some((Some(next), _)) => at = next.clone(),
            None => return false,
        }
    }
    false
}

fn diag(line: u32, sev: Sev, check: u8, msg: String) -> Diag {
    Diag {
        line,
        sev,
        class: Class::Check,
        check: Some(check),
        msg,
    }
}

/// The binding's taxonomy declarations, checked: (line, finding).
fn check_decls(b: &Binding, t: &Taxonomy) -> Vec<(u32, Diag)> {
    let mut out = Vec::new();
    let mut push = |line: u32, infra: bool, msg: String| {
        out.push((line, diag(line, Sev::Error, check_no(infra), msg)));
    };
    if let Some(line) = t.line {
        for d in &t.domains {
            if !DOMAINS.contains(&d.as_str()) {
                push(
                    line,
                    false,
                    format!(
                        "`taxonomy domains`: `{d}` is no domain (the domains: {})",
                        DOMAINS.join(", ")
                    ),
                );
            }
        }
    }
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for (c, line) in &t.decls {
        let (line, infra) = (*line, c.infra);
        let (classes, attrs) = vocab(infra);
        let what = if infra { "infrastructure" } else { "unit" };
        if t.line.is_none() {
            push(line, infra, "`classify` needs the binding's `taxonomy domains ...;` (the binding opts in and names its domains)".into());
        } else if !t.domains.contains(&c.domain) {
            push(
                line,
                infra,
                format!(
                    "`classify`: the domain `{}` is not one the binding's `taxonomy` names ({})",
                    c.domain,
                    t.domains.join(", ")
                ),
            );
        }
        if let Some(v) = &c.visibility {
            if !VISIBILITY.contains(&v.as_str()) {
                push(
                    line,
                    infra,
                    format!(
                        "`classify`: `{v}` is no visibility ({})",
                        VISIBILITY.join(", ")
                    ),
                );
            }
        }
        for x in &c.classes {
            if !classes.contains(&x.as_str()) {
                push(
                    line,
                    infra,
                    format!(
                        "`classify`: `{x}` is no {what} class (the {what} classes: {})",
                        classes.join(", ")
                    ),
                );
            }
        }
        for (i, x) in c.classes.iter().enumerate() {
            if c.classes[..i].contains(x) {
                push(
                    line,
                    infra,
                    format!("`classify`: the class `{x}` written twice"),
                );
            }
        }
        for a in &c.attrs {
            let base = a.split('(').next().unwrap_or(a);
            if !attrs.contains(&base) {
                push(
                    line,
                    infra,
                    format!(
                        "`classify`: `{a}` is no {what} attribute (the {what} attributes: {})",
                        attrs.join(", ")
                    ),
                );
            } else if (base == "specialist") != a.contains('(') {
                push(line, infra, format!("`classify`: `specialist` takes its target (`specialist(air)`), no other attribute does: `{a}`"));
            }
        }
        for k in &c.kinds {
            if !b.kinds.contains_key(k) {
                push(
                    line,
                    infra,
                    format!("`classify`: the kind `{k}` is not declared by the binding"),
                );
            }
            match seen.get(k.as_str()) {
                Some(first) => push(line, infra, format!("`classify`: the kind `{k}` is classified twice (first at line {first}): a kind has one entry per binding")),
                None => {
                    seen.insert(k, line);
                }
            }
        }
    }
    for ((infra, class), (by, line)) in &t.follows {
        let (classes, _) = vocab(*infra);
        let w = word(*infra);
        if !classes.contains(&class.as_str()) {
            push(
                *line,
                *infra,
                format!(
                    "`{w} {class} follows`: `{class}` is no {w} ({})",
                    classes.join(", ")
                ),
            );
        }
        if let Some(by) = by {
            if !classes.contains(&by.as_str()) {
                push(
                    *line,
                    *infra,
                    format!(
                        "`{w} {class} follows {by}`: `{by}` is no {w} ({}), or `none`",
                        classes.join(", ")
                    ),
                );
            }
            // A cycle: following on comes back to the class.
            let mut at = by.clone();
            for _ in 0..=t.follows.len() {
                if at == *class {
                    push(
                        *line,
                        *infra,
                        format!("`{w} {class} follows {by}`: the fallbacks go round in a circle"),
                    );
                    break;
                }
                match t.follows.get(&(*infra, at.clone())) {
                    Some((Some(next), _)) => at = next.clone(),
                    _ => break,
                }
            }
        }
    }
    out
}

/// A role's fill entry `class C [with A]` / `infra_class C [with A]` (as the parser keeps it): (infrastructure, C).
pub fn fill_class(entry: &str) -> Option<(bool, String)> {
    let mut w = entry.split(' ');
    let infra = match w.next()? {
        "class" => false,
        "infra_class" => true,
        _ => return None,
    };
    Some((infra, w.next()?.to_string()))
}

/// Kinds named in an expression (paths of one part and call arguments), for check 73.
fn kinds_named(e: &super::ast::Expr, t: &Taxonomy, out: &mut BTreeSet<String>) {
    if let Some(w) = e.name().filter(|w| t.entries.contains_key(*w)) {
        out.insert(w.to_string());
    }
    for c in e.children() {
        kinds_named(c, t, out);
    }
}

/// Checks 72, 73 and 74 over the loaded texts, each finding with the form it belongs to (its name and line).
pub fn check_set(forms: &[&Form], b: &Binding) -> Vec<(String, u32, Diag)> {
    let mut out = Vec::new();
    // `owns` and `fill class` without a classification, or naming no class.
    for f in forms {
        for c in &f.clauses {
            let named: Vec<(bool, String)> = match &c.c {
                C::Owns { infra, classes } => classes.iter().map(|x| (*infra, x.clone())).collect(),
                C::Fill(alts) => alts
                    .iter()
                    .flatten()
                    .filter_map(|e| fill_class(e))
                    .collect(),
                _ => continue,
            };
            for (infra, x) in named {
                let (classes, _) = vocab(infra);
                let w = word(infra);
                let msg = if b.taxonomy.as_ref().is_none_or(|t| t.line.is_none()) {
                    format!("`{w} {x}`: the binding classifies no types (`taxonomy domains ...;` and its `classify` lines)")
                } else if !classes.contains(&x.as_str()) {
                    format!("`{w} {x}`: `{x}` is no {w} ({})", classes.join(", "))
                } else {
                    continue;
                };
                out.push((
                    f.name.clone(),
                    f.line,
                    diag(c.line, Sev::Error, check_no(infra), msg),
                ));
            }
        }
    }
    let Some(t) = &b.taxonomy else { return out };
    for bf in forms.iter().filter(|f| f.kind == FormKind::Binding) {
        let lines: BTreeSet<u32> = bf.clauses.iter().map(|c| c.line).collect();
        for (line, d) in check_decls(b, t) {
            if lines.contains(&line) {
                out.push((bf.name.clone(), bf.line, d));
            }
        }
    }
    // Check 73: a form owning unit classes that binds units of a kind of none of them.
    for f in forms {
        let owned: BTreeSet<String> = owns(f)
            .into_iter()
            .filter(|(i, _)| !*i)
            .map(|(_, c)| c)
            .collect();
        if owned.is_empty() {
            continue;
        }
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        for c in &f.clauses {
            if let C::Wants(Wants::Some { alts, .. }) = &c.c {
                for w in alts {
                    wanted.extend(w.parts.iter().map(|p| p.1.clone()));
                    if let Some((_, ks)) = &w.until {
                        wanted.extend(ks.iter().cloned());
                    }
                }
            }
        }
        for c in &f.clauses {
            let C::Each(binder) = &c.c else { continue };
            let mut named = BTreeSet::new();
            for p in &binder.parts {
                kinds_named(&p.set, t, &mut named);
            }
            let mut reached: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for k in named {
                let e = &t.entries[&k];
                if e.infra || wanted.contains(&k) || e.classes.iter().any(|x| owned.contains(x)) {
                    continue;
                }
                reached.entry(e.classes[0].clone()).or_default().push(k);
            }
            for (class, kinds) in reached {
                out.push((
                    f.name.clone(),
                    f.line,
                    diag(c.line, Sev::Warning, 73, format!(
                        "`{}` owns class {} and binds units of class `{class}` ({}) without wanting them: it orders another class's units (give them to that class's logic, or own the class)",
                        f.name,
                        owned.iter().cloned().collect::<Vec<_>>().join(", "),
                        kinds.join(", ")
                    )),
                ));
            }
        }
    }
    // Checks 72 and 74: where there is a root strategy, every class present is owned.
    let Some(root) = forms.iter().find(|f| f.kind == FormKind::Strategy) else {
        return out;
    };
    let owners = owning(forms, b);
    for ((infra, class), v) in &owners {
        if !v.is_empty() || follows_none(t, *infra, class) {
            continue;
        }
        let kinds = t
            .present(*infra)
            .into_iter()
            .find(|(c, _)| c == class)
            .map(|(_, k)| k)
            .unwrap_or_default();
        let shown: Vec<&str> = kinds.iter().take(5).map(String::as_str).collect();
        let more = if kinds.len() > 5 {
            format!(" and {} more", kinds.len() - 5)
        } else {
            String::new()
        };
        let w = word(*infra);
        out.push((
            root.name.clone(),
            root.line,
            diag(root.line, Sev::Error, check_no(*infra), format!(
                "no form owns the {w} `{class}` ({}{more}): a rule, goal or reaction declares `owns {w} {class}`, or the binding declares `{w} {class} follows D` (or `follows none`): every class a game's types fall into has a logic of its own",
                shown.join(", ")
            )),
        ));
    }
    out
}
