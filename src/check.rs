//! Taclang's static checks over parsed forms (docs/REFERENCE.md, "The checks", lists them).
//!
//! What it decides:
//! - **names**: every name a form uses is bound locally, declared by the
//!   binding, or a word of the core vocabulary; a binding gap otherwise;
//! - **types and units** (check 12): conditions are bool; `+ - min max` and comparisons need
//!   equal dimensions, `* /` combine them, the literal 0 takes any; a parameter's unit comes from the
//!   binding's `param` patterns, a unit written after it is an assertion;
//! - **check 3** (tiers): an argument of kind `tier` names `seen`, `remembered` or `believed`;
//! - **check 7**: every action is a declared command, a built-in action or transition, an act,
//!   a group action, a mark, a raise or a task;
//! - **check 12**: every parameter exists in each data set given (the game's and the tests'); no
//!   literal other than 0 and 1 outside a binding;
//! - **check 2** (warning): a rule or goal whose trigger reads `seen` with no hold; a `pick` without
//!   a switch margin or inertia;
//! - **check 17**: a reaction that acts (not only re-scores) below the binding's acting priority;
//! - **check 18**: a draw read by a condition, score or hold without `once per`;
//! - **check 22**: a claim's `max` that is not a parameter;
//! - **check 24**: a mark or fact read of an undeclared fact, or with the wrong argument count;
//! - the loop set (`tree::check_set`): **check 9** (warning: a loop no other loop spawns,
//!   not the root, whose `assess` has no criteria), **10** (one root), **11** (a loop the root's tree never spawns, a
//!   warning; `serves` a goal the root has), **15** (a spawned loop slower than its caller, per level and data set),
//!   `runs` (a record in two loops, `rest` twice); per form a root goal's scope word and `wakes on`'s events;
//! - checks 42-44 (abilities, uses, states), 47 (roles, defines, mechanics,
//!   traces, `fix`, event signatures), 48-49 (engagements, focus), 50 (a defended place engaged without a
//!   gate, a warning); refusals bind the refused action's arguments by the command's
//!   signature; `section.level.key` for every level; loop parameters; `priority as O`;
//! - checks 51-53 (`ladders.rs`), 54-59 (`assess.rs`), 60-63 (`tables.rs`), 67-68 (`queries.rs`), 71 (`spend.rs`) and
//!   72-74 (`taxonomy.rs`);
//! - checks 64-66 (production queues) and 70 (resources and their spend policies);
//! - **check 69**: a `do` fallback that never runs because a `where` it does not read has no value (`dead_fallbacks`).

use std::collections::{BTreeMap, BTreeSet};

use super::ast::*;
use super::binding::{Binding, DefineDecl, Dim, ABILITY_CLASSES};
use super::parse::TaskWord;

pub mod assess;
pub mod ladders;
pub mod queries;
pub mod tables;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sev {
    Error,
    Warning,
}

/// What kind of finding (the check tool's classes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// The text does not follow the grammar (a gap of the grammar, prose, or a parser gap).
    Syntax,
    /// A name the binding does not declare (a binding gap).
    Name,
    /// Types, units, tiers.
    Type,
    /// One of the checker's numbered checks.
    Check,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Syntax => "syntax",
            Class::Name => "name",
            Class::Type => "type",
            Class::Check => "check",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diag {
    pub line: u32,
    pub sev: Sev,
    pub class: Class,
    pub check: Option<u8>,
    pub msg: String,
}

/// A type of the checker.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// A number of a dimension (`None`: any, the literal 0 or not known).
    Num(Option<Dim>),
    Bool,
    Kind(String),
    Set(Box<Ty>),
    Tuple(Vec<Ty>),
    Tier,
    Unknown,
}

impl Ty {
    pub fn text(&self) -> String {
        match self {
            Ty::Num(Some(d)) => format!("a number in {}", d.text()),
            Ty::Num(None) => "a number".into(),
            Ty::Bool => "a condition".into(),
            Ty::Kind(k) => format!("a {k}"),
            Ty::Set(t) => format!("a set of {}", t.text()),
            Ty::Tuple(_) => "a tuple".into(),
            Ty::Tier => "a certainty".into(),
            Ty::Unknown => "anything".into(),
        }
    }
}

/// An event's signature in the executor's table: its arguments' kinds and its `at` kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSig {
    pub args: Vec<String>,
    pub at: Option<String>,
}

impl EventSig {
    /// A binding's signature as the executor's shape: the unlabelled kinds, the `at:` kind.
    pub fn of(sig: &[SigArg]) -> EventSig {
        EventSig {
            args: sig
                .iter()
                .filter(|a| a.label.is_none())
                .map(|a| a.kind.clone())
                .collect(),
            at: sig
                .iter()
                .find(|a| a.label.as_deref() == Some("at"))
                .map(|a| a.kind.clone()),
        }
    }
}

/// The core's own actions, beside a binding's commands (a binding's `subset actions` and `movement` lines say which of
/// them it takes).
pub const CORE_ACTIONS: [&str; 43] = [
    "watch",
    "scout",
    "probe",
    "concentrate",
    "flank",
    "withdraw",
    "garrison",
    "recall",
    "research",
    "produce",
    "consume",
    "move",
    "sense",
    "effect",
    "capture",
    "connect",
    "disconnect",
    "exchange",
    "decay",
    "engage",
    "hold",
    "wait",
    "expand",
    "form",
    "become",
    "dissolve",
    "use",
    "toggle",
    "autocast",
    "standoff",
    "offset",
    "disengage",
    "spread",
    "fall_back",
    "screen",
    "concave",
    "pincer",
    "hit_and_run",
    "bait",
    "feint",
    "chase",
    // `start T(K)`: starts an instance of a started tactic.
    "start",
    // `restart T(K)`: a start that ends a running T(K) and hands it on.
    "restart",
];
/// The core reads with their result types: a binding implements them; one that declares a signature for one
/// is checked against it instead. (name, result type word: a dimension, `bool`, a kind.)
pub const CORE_READS: [(&str, &str); 20] = [
    // The current time (`now() - X.made` is an age).
    ("now", "time"),
    // The rate the distance from x to y shrinks (negative while x opens it); the time until an own unit's use lands.
    ("closing", "distance/time"),
    ("act_left", "time"),
    ("can", "bool"),
    ("ready", "bool"),
    ("cooldown_left", "time"),
    ("charges", "1"),
    ("has", "bool"),
    ("state_left", "time"),
    ("stacks", "1"),
    ("uses_within", "1"),
    ("arrival", "time"),
    ("output", "durability/time"),
    ("rate", "durability/time"),
    ("per_use", "durability"),
    ("pending", "durability"),
    ("left", "durability"),
    ("engage_time", "time"),
    ("target", "unit"),
    ("arriving_value", "value"),
];
/// The library's definitions, shipped with the language: visible to every text; checked against the binding where a
/// text reads one.
pub const LIBRARY: &str = "-- The library's definitions
define focus_value(E: unit): 1 / s = output(E, against: self, seen) / left(E, seen)
define exposure(U: unit): 1 / s = output(U, against: opponent) / left(U)
define required_force(P: place, N: player): value = threat(P, N, believed, within: 0) * defender_multiplier(P, N) * ratio_bar(P, N)
define breaks(G: group, P: place, N: player, W: time): bool = arriving_value(G, P, W) >= required_force(P, N)
define exposure_time(U: unit, N: player, T: tier): s = min over X in assets(N, effector_unit, T) of engage_time(X, U, T)
define refuge(G: group, N: player): position = argmax over P in fallback_points(G) of threat(P, self, seen) - threat(P, N, believed)
";

/// The library's defines, parsed once.
pub fn library() -> &'static BTreeMap<String, DefineDecl> {
    static LIB: std::sync::OnceLock<BTreeMap<String, DefineDecl>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        let src = [super::Source {
            path: "library".into(),
            text: LIBRARY.into(),
            first_line: 1,
        }];
        let forms: Vec<Form> = super::parse_all(&src)
            .into_iter()
            .filter_map(|p| p.form.ok())
            .collect();
        Binding::from_forms(forms.iter()).defines
    })
}
pub const CORE_EVENTS: [&str; 8] = [
    "incursion",
    "sighting",
    "region_lost",
    "holding_lost",
    "seen_removed",
    "probe_result",
    "goal_end",
    "expectation_failed",
];
pub const CORE_ROLES: [&str; 8] = [
    "watch_post",
    "scout",
    "probe",
    "main_group",
    "reserve",
    "harass_group",
    "garrison",
    "line",
];
pub const CORE_QUERIES: [&str; 62] = [
    "value",
    "base",
    "distance",
    "path_cost",
    "reach",
    "within",
    "owner",
    "controls",
    "control_strength",
    "count",
    "assets",
    "threat",
    "counters",
    "connected",
    "certainty",
    "age",
    "reaction_time",
    "initiative",
    "expected_gain",
    "measured_gain",
    "trend",
    "relative_trend",
    "momentum",
    "expected",
    "spread",
    "discount",
    "min",
    "max",
    "abs",
    "round",
    "last_seen",
    "seen_since",
    "known",
    "watched",
    "believed_strength",
    "committed",
    "visible_to",
    "border",
    "border_stretch",
    "approach",
    "corridor",
    "across",
    "weak_spot",
    "rear",
    "side",
    "behind",
    "own_reach",
    "home",
    "strength",
    "home_need",
    "surplus",
    "income",
    "upkeep",
    "net",
    "local_ratio",
    "worth",
    "worth_behind",
    "hold_cost",
    "weakness",
    "gain",
    "hops",
    "groups",
];
/// The operations whose types the checker knows. `sqrt`, `pow`, `exp` and `log` (the natural logarithm) are the math
/// functions.
const OPS: [&str; 8] = ["min", "max", "abs", "round", "sqrt", "pow", "exp", "log"];

pub struct Ctx<'a> {
    pub b: &'a Binding,
    /// The forms' names across every text (`raise` names a goal; a query must not share a form's name).
    pub forms: &'a BTreeSet<String>,
    /// Tasks (methods' `for`).
    pub tasks: &'a BTreeSet<String>,
    /// The data sets parameters must exist in: (label, key -> value).
    pub params: &'a [(String, BTreeMap<String, f64>)],
    pub events: &'a BTreeMap<String, EventSig>,
    /// The highest priority number a reaction may act at (for example 1: only P0-P1 reactions act).
    pub acting_max: u8,
    /// The loops of the loaded texts and their parameters: name -> (name, kind).
    pub loops: &'a BTreeMap<String, Vec<(String, String)>>,
    /// Every form of the loaded texts (check 52: forms that dwell on a claim; a loop's cycle).
    pub all: &'a [&'a Form],
    /// The executor's table (check 67: a text query never takes the name of a query the executor implements).
    pub host: &'a super::compile::HostTable,
}

struct Ck<'a> {
    cx: &'a Ctx<'a>,
    out: Vec<Diag>,
    /// Local names and their types, innermost last.
    vars: Vec<(String, Ty)>,
    /// Local functions (`where f(x) = ...`) and their result types.
    funcs: BTreeMap<String, Ty>,
    in_binding: bool,
    /// The form claims `units(...)` (`group of` needs one).
    units_claim: bool,
    /// The library defines checked so far in this form: name -> its first error, if any.
    lib_checked: BTreeMap<String, Option<String>>,
    /// The core features the form uses: (category, name), category `actions`, `reads`, `clauses`, `movement` or
    /// `metrics`.
    used: BTreeSet<(String, String)>,
    /// Readings a binding supplies under another name (a reference formula's `using need: query`): read as given.
    supplied: BTreeSet<String>,
    /// The rows of a shared table this binding drops (table, row, line, why).
    dropped: Vec<(String, String, u32, String)>,
    /// The form's own priority (check 65: a queue entry never more urgent than its form).
    form_prio: Option<u8>,
}

/// The words that name a standard dimension besides the binding's units' own.
const DIMENSIONS: [&str; 4] = ["time", "distance", "value", "durability"];

impl<'a> Ck<'a> {
    /// A checker that has read nothing yet, in a binding.
    fn new(cx: &'a Ctx<'a>) -> Ck<'a> {
        Ck {
            cx,
            out: Vec::new(),
            vars: Vec::new(),
            funcs: BTreeMap::new(),
            in_binding: true,
            units_claim: false,
            lib_checked: BTreeMap::new(),
            used: BTreeSet::new(),
            supplied: BTreeSet::new(),
            dropped: Vec::new(),
            form_prio: None,
        }
    }

    fn diag(
        &mut self,
        line: u32,
        sev: Sev,
        class: Class,
        check: Option<u8>,
        msg: impl Into<String>,
    ) {
        let d = Diag {
            line,
            sev,
            class,
            check,
            msg: msg.into(),
        };
        if !self.out.contains(&d) {
            self.out.push(d);
        }
    }

    fn err(&mut self, line: u32, class: Class, msg: impl Into<String>) {
        self.diag(line, Sev::Error, class, None, msg);
    }

    /// An error of check `n`.
    fn check_err(&mut self, line: u32, n: u8, msg: impl Into<String>) {
        self.diag(line, Sev::Error, Class::Check, Some(n), msg);
    }

    /// A warning of check `n`.
    fn check_warn(&mut self, line: u32, n: u8, msg: impl Into<String>) {
        self.diag(line, Sev::Warning, Class::Check, Some(n), msg);
    }

    /// `what` reads a condition: `t` is a truth value, or unknown.
    fn truth(&mut self, t: &Ty, line: u32, what: &str) {
        if !matches!(t, Ty::Bool | Ty::Unknown) {
            self.err(
                line,
                Class::Type,
                format!("`{what}` needs a truth value, given {}", t.text()),
            );
        }
    }

    fn var(&self, n: &str) -> Option<&Ty> {
        self.vars.iter().rev().find(|v| v.0 == n).map(|v| &v.1)
    }

    /// A type word of the binding (a unit expression, a dimension, a kind, `bool`, `set(k)`) as a type.
    fn word_ty(&self, w: &str) -> Ty {
        if w == "bool" || w == "truth" {
            return Ty::Bool;
        }
        if let Some(inner) = w.strip_prefix("set(").and_then(|s| s.strip_suffix(')')) {
            return Ty::Set(Box::new(self.word_ty(inner)));
        }
        if self.cx.b.kinds.contains_key(w)
            || matches!(
                w,
                "region"
                    | "player"
                    | "position"
                    | "site"
                    | "boundary"
                    | "sector"
                    | "unit"
                    | "structure"
                    | "group"
                    | "kind"
                    | "tier"
                    | "place"
            )
        {
            return Ty::Kind(w.into());
        }
        let mut d = Dim::none();
        for (i, part) in w.split('/').enumerate() {
            let sign = if i == 0 { 1 } else { -1 };
            let part = part.trim();
            let one = match self.cx.b.units.get(part) {
                Some(u) => u.clone(),
                None if DIMENSIONS.contains(&part)
                    || self.cx.b.units.values().any(|u| *u == Dim::of(part)) =>
                {
                    Dim::of(part)
                }
                None => return Ty::Kind(w.into()),
            };
            d = d.mul(&one, sign);
        }
        Ty::Num(Some(d))
    }

    /// Kinds that fit where `want` is asked: equal, or `place` (any place: a region, a position, a boundary, a
    /// line, a structure) and `unit` (any unit kind), and `enum` (a value of any enum the binding or a text declares).
    fn kind_fits(&self, want: &str, got: &str) -> bool {
        want == got
            || (want == "enum" && self.cx.b.enums.contains_key(got))
            || (want == "place"
                && matches!(
                    got,
                    "region"
                        | "position"
                        | "boundary"
                        | "line"
                        | "structure"
                        | "site"
                        | "sector"
                        | "section"
                        | "stretch"
                        | "place"
                ))
            || (want == "unit" && (self.cx.b.kinds.contains_key(got) || got == "unit"))
            || (got == "place"
                && matches!(
                    want,
                    "region" | "position" | "boundary" | "line" | "structure" | "site"
                ))
    }

    /// Can a value of kind `x` equal one of kind `y` (`=`, `!=`, `in`)? Where one fits the other (`kind_fits`: equal,
    /// `place`, `unit`, `enum`), or one side is a wildcard: `kind` (a kind named as a value) or a log's `entry`.
    fn kinds_meet(&self, x: &str, y: &str) -> bool {
        self.kind_fits(x, y)
            || self.kind_fits(y, x)
            || matches!(x, "kind" | "entry")
            || matches!(y, "kind" | "entry")
    }

    // ------------------------------------------------------------------ expressions

    fn num_lit(&mut self, text: &str, unit: &Option<UnitExpr>, line: u32) -> Ty {
        if !self.in_binding && text != "0" && text != "1" {
            self.check_err(line, 12, format!("the literal {text}: every number in a rule is a data key, literals 0 and 1 only"));
        }
        match unit {
            Some(u) => match self.cx.b.dim_of(u) {
                Ok(d) => Ty::Num(Some(d)),
                Err(e) => {
                    self.err(line, Class::Name, e);
                    Ty::Num(None)
                }
            },
            None if text == "0" => Ty::Num(None),
            None => Ty::Num(Some(Dim::none())),
        }
    }

    fn param(&mut self, parts: &[String], unit: &Option<UnitExpr>, line: u32) -> Ty {
        let mut key = parts.join(".");
        if parts.len() == 3 && parts[1] == "level" {
            // `section.level.key`: the key of the player's level, so it must exist for every level the binding
            // declares, in every data set.
            if self.cx.b.levels.is_empty() {
                self.check_err(line, 12, format!("`{key}`: `level` stands for the player's level, but the binding declares no levels (`level low, high;`)"));
                return Ty::Num(None);
            }
            for (lv, k) in self.cx.b.levels.iter().zip(self.cx.b.level_keys(parts)) {
                for (label, keys) in self.cx.params {
                    if !keys.contains_key(&k) {
                        self.check_err(
                            line,
                            12,
                            format!("`{key}`: the level `{lv}` has no `{k}` in {label}"),
                        );
                    }
                }
            }
            key = format!("{}.{}.{}", parts[0], self.cx.b.levels[0], parts[2]);
        } else {
            for (label, keys) in self.cx.params {
                if !keys.contains_key(&key) {
                    self.check_err(line, 12, format!("the parameter `{key}` is not in {label}"));
                }
            }
        }
        let declared = match self.cx.b.param_unit(&key) {
            Ok(u) => u,
            Err(e) => {
                self.check_err(line, 12, e);
                return Ty::Num(None);
            }
        };
        // A parameter of an enum's type: a value of the enum, its place in the enum's declaration order in the data.
        if let Some(e) = self.cx.b.param_enum(&key).map(String::from) {
            return self.enum_param(parts, &e, unit, line);
        }
        let dim = match declared.as_ref().map(|u| self.cx.b.dim_of(u)) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                self.err(line, Class::Name, e);
                return Ty::Num(None);
            }
            None => Dim::none(),
        };
        if let Some(u) = unit {
            match self.cx.b.dim_of(u) {
                Ok(d) if d != dim => self.diag(
                    line,
                    Sev::Error,
                    Class::Type,
                    Some(12),
                    format!(
                        "`{key}` is declared in {}, written with a unit in {}",
                        dim.text(),
                        d.text()
                    ),
                ),
                Ok(_) => {}
                Err(e) => self.err(line, Class::Name, e),
            }
        }
        Ty::Num(Some(dim))
    }

    /// A read of a parameter of the enum `e`'s type (check 12): in every data set (and for every level) its value is a
    /// whole number that is a place in the enum (0 for its first value); written with no unit; its type the enum's.
    fn enum_param(&mut self, parts: &[String], e: &str, unit: &Option<UnitExpr>, line: u32) -> Ty {
        let key = parts.join(".");
        let Some(values) = self.cx.b.enums.get(e).cloned() else {
            self.check_err(
                line,
                12,
                format!(
                    "`{key}` is a parameter of the enum `{e}`, which the binding does not declare"
                ),
            );
            return Ty::Unknown;
        };
        if unit.is_some() {
            self.diag(
                line,
                Sev::Error,
                Class::Type,
                Some(12),
                format!("`{key}` is a value of the enum `{e}`: it takes no unit"),
            );
        }
        let keys = self.cx.b.level_keys(parts);
        for (label, set) in self.cx.params {
            for k in &keys {
                let Some(&v) = set.get(k) else { continue };
                if v.fract() != 0.0 || v < 0.0 || v >= values.len() as f64 {
                    self.check_err(line, 12, format!(
                            "`{k}` in {label} is {v}: a value of the enum `{e}` is its place, a whole number from 0 to {} ({})",
                            values.len().saturating_sub(1),
                            values.iter().enumerate().map(|(i, x)| format!("{i} {x}")).collect::<Vec<_>>().join(", ")
                        ),
                    );
                }
            }
        }
        Ty::Kind(e.to_string())
    }

    fn same_dim(&mut self, a: &Ty, b: &Ty, line: u32, what: &str) -> Ty {
        match (a, b) {
            (Ty::Num(Some(x)), Ty::Num(Some(y))) if x != y => {
                self.diag(
                    line,
                    Sev::Error,
                    Class::Type,
                    Some(12),
                    format!("{what}: {} against {}", x.text(), y.text()),
                );
                Ty::Num(Some(x.clone()))
            }
            (Ty::Num(Some(x)), _) | (_, Ty::Num(Some(x))) => Ty::Num(Some(x.clone())),
            (Ty::Num(None), Ty::Num(None)) => Ty::Num(None),
            (Ty::Tuple(x), Ty::Tuple(y)) if x.len() == y.len() => {
                let items = x
                    .iter()
                    .zip(y)
                    .map(|(p, q)| self.same_dim(p, q, line, what))
                    .collect();
                Ty::Tuple(items)
            }
            (Ty::Unknown, t) | (t, Ty::Unknown) => t.clone(),
            (x, y) if x == y => x.clone(),
            // (A set of no known sort, the empty `{}`, fits a set of any.)
            (Ty::Set(x), Ty::Set(_)) if **x == Ty::Unknown => b.clone(),
            (Ty::Set(_), Ty::Set(y)) if **y == Ty::Unknown => a.clone(),
            (Ty::Kind(_), Ty::Kind(_)) => a.clone(),
            _ => {
                self.err(
                    line,
                    Class::Type,
                    format!("{what}: {} against {}", a.text(), b.text()),
                );
                Ty::Unknown
            }
        }
    }

    fn want_bool(&mut self, t: &Ty, line: u32, what: &str) {
        if !matches!(t, Ty::Bool | Ty::Unknown) {
            self.err(
                line,
                Class::Type,
                format!("{what} must be a condition, found {}", t.text()),
            );
        }
    }

    fn want_num(&mut self, t: &Ty, line: u32, what: &str) {
        if !matches!(t, Ty::Num(_) | Ty::Unknown | Ty::Tuple(_)) {
            self.err(
                line,
                Class::Type,
                format!("{what} must be a number, found {}", t.text()),
            );
        }
    }

    fn want_time(&mut self, e: &Expr, what: &str) {
        let t = self.expr(e);
        match &t {
            Ty::Num(Some(d)) if *d == Dim::of("thinks") => self.diag(
                e.line(),
                Sev::Error,
                Class::Type,
                Some(12),
                format!("{what} must be a time, found a count of thinks (a think's length is its loop's cycle: thinks convert to no time)"),
            ),
            Ty::Num(Some(d)) if *d != Dim::of("time") => self.diag(
                e.line(),
                Sev::Error,
                Class::Type,
                Some(12),
                format!("{what} must be a time, found {}", d.text()),
            ),
            Ty::Num(_) | Ty::Unknown => {}
            _ => self.err(e.line(), Class::Type, format!("{what} must be a time, found {}", t.text()),
            ),
        }
    }

    /// A time, or a count of the loop's thinks (the unit `thinks`, which converts to no time).
    fn want_time_or_thinks(&mut self, e: &Expr, what: &str) {
        let t = self.expr(e);
        if !matches!(&t, Ty::Num(Some(d)) if *d == Dim::of("thinks")) {
            self.want_time(e, what);
        }
    }

    fn elem(t: &Ty) -> Ty {
        match t {
            Ty::Set(e) => (**e).clone(),
            _ => Ty::Unknown,
        }
    }

    fn expr(&mut self, e: &Expr) -> Ty {
        match e {
            Expr::Num { text, unit, line } => self.num_lit(text, unit, *line),
            Expr::Path { parts, unit, line } => self.path(parts, unit, *line),
            Expr::Call { name, args, line } => {
                // Check 64: the queue reads need a queue the binding declares.
                if matches!(name.as_str(), "queue_of" | "queued")
                    && self.cx.b.queues.is_empty()
                    && !self.in_binding
                {
                    self.check_err(*line, 64, format!("`{name}` reads a production queue, and the binding declares no `queue`"));
                }
                self.call(name, args, *line)
            }
            Expr::Tier { e, .. } => self.expr(e),
            Expr::Neg { e, line } => {
                let t = self.expr(e);
                self.want_num(&t, *line, "`-`");
                t
            }
            Expr::Not { e, line } => {
                let t = self.expr(e);
                self.want_bool(&t, *line, "`not`'s operand");
                Ty::Bool
            }
            Expr::Bin {
                op: op @ (BinOp::In | BinOp::NotIn),
                l,
                r,
                line,
            } => {
                // Membership in a set, a log, a list parameter or an enum's values.
                let (a, b) = (self.expr(l), self.expr(r));
                match &b {
                    Ty::Set(el) => {
                        let ok = match (&**el, &a) {
                            (Ty::Unknown, _) | (_, Ty::Unknown) => true,
                            (Ty::Kind(x), Ty::Kind(y)) => self.kinds_meet(x, y),
                            (Ty::Num(_), Ty::Num(_)) => true,
                            (x, y) => x == y,
                        };
                        if !ok {
                            self.err(
                                *line,
                                Class::Type,
                                format!("`{}`: {} is never in {}", op.text(), a.text(), b.text()),
                            );
                        }
                    }
                    Ty::Unknown => {}
                    // A list parameter reads as a set of numbers.
                    Ty::Num(_) if matches!(&**r, Expr::Path { parts, .. } if parts.len() >= 2) => {}
                    _ => self.err(
                        *line,
                        Class::Type,
                        format!(
                            "`{}` needs a set, a log or a list on its right, found {}",
                            op.text(),
                            b.text()
                        ),
                    ),
                }
                Ty::Bool
            }
            Expr::Set { items, line } => {
                // One sort.
                let mut t = Ty::Unknown;
                for x in items {
                    let xt = self.expr(x);
                    t = match (&t, &xt) {
                        (Ty::Unknown, _) => xt,
                        (_, Ty::Unknown) => t,
                        (Ty::Kind(a), Ty::Kind(b)) if a == b => t,
                        (Ty::Num(_), Ty::Num(_)) => {
                            self.same_dim(&t, &xt, *line, "a set's elements")
                        }
                        _ => {
                            self.err(
                                *line,
                                Class::Type,
                                format!(
                                    "a set's elements are of one sort: {} and {}",
                                    t.text(),
                                    xt.text()
                                ),
                            );
                            t
                        }
                    };
                }
                Ty::Set(Box::new(t))
            }
            Expr::GroupOf { parts, line } => {
                // The q free units of kind k nearest the action's place, under the form's `units(...)` claim.
                for (q, k) in parts {
                    let t = self.expr(q);
                    self.want_num(&t, *line, "a `group of` count");
                    if !self.cx.b.kinds.contains_key(k) {
                        self.err(*line, Class::Name, format!("the unit kind `{k}` is not declared by the binding (`kind {k}: asset`)"));
                    }
                }
                if !self.units_claim {
                    self.err(*line, Class::Check, "`group of` in a form with no `units(...)` claim: its units need a role to hold them");
                }
                Ty::Kind("group".into())
            }
            Expr::Bin { op, l, r, line } => {
                let (a, b) = (self.expr(l), self.expr(r));
                // Check 54: the readings' arithmetic.
                self.std_arith(*op, l, r, *line);
                match op {
                    BinOp::And | BinOp::Or => {
                        self.want_bool(&a, *line, &format!("`{}`'s left side", op.text()));
                        self.want_bool(&b, *line, &format!("`{}`'s right side", op.text()));
                        Ty::Bool
                    }
                    // (A set's union and difference, of one sort.)
                    BinOp::Add | BinOp::Sub if matches!((&a, &b), (Ty::Set(_), Ty::Set(_))) => {
                        let (Ty::Set(x), Ty::Set(y)) = (&a, &b) else {
                            unreachable!()
                        };
                        match (&**x, &**y) {
                            (Ty::Unknown, _) => b.clone(),
                            (_, Ty::Unknown) => a.clone(),
                            (Ty::Kind(p), Ty::Kind(q))
                                if p == q || self.kind_fits(p, q) || self.kind_fits(q, p) =>
                            {
                                a.clone()
                            }
                            (p, q) if p == q => a.clone(),
                            _ => {
                                self.err(
                                    *line,
                                    Class::Type,
                                    format!(
                                        "`{}` of sets of two sorts: {} and {}",
                                        op.text(),
                                        a.text(),
                                        b.text()
                                    ),
                                );
                                a.clone()
                            }
                        }
                    }
                    BinOp::Add | BinOp::Sub => {
                        self.want_num(&a, *line, op.text());
                        self.want_num(&b, *line, op.text());
                        self.same_dim(&a, &b, *line, &format!("`{}`", op.text()))
                    }
                    BinOp::Mul | BinOp::Div => {
                        self.want_num(&a, *line, op.text());
                        self.want_num(&b, *line, op.text());
                        match (&a, &b) {
                            (Ty::Num(Some(x)), Ty::Num(Some(y))) => {
                                Ty::Num(Some(x.mul(y, if *op == BinOp::Mul { 1 } else { -1 })))
                            }
                            _ => Ty::Num(None),
                        }
                    }
                    _ => {
                        if matches!(op, BinOp::Eq | BinOp::Ne)
                            && !matches!((&a, &b), (Ty::Num(_), _) | (_, Ty::Num(_)))
                        {
                            match (&a, &b) {
                                // Two kinds compare where one fits the other or one is a wildcard; else the
                                // comparison could never hold (two enums, a piece against a spot).
                                (Ty::Kind(x), Ty::Kind(y)) if !self.kinds_meet(x, y) => {
                                    self.err(*line, Class::Type, format!(
                                            "`{}`: {} against {}: a value of one is never one of the other",
                                            op.text(),
                                            a.text(),
                                            b.text()
                                        ),
                                    );
                                }
                                _ => {
                                    self.same_dim(&a, &b, *line, &format!("`{}`", op.text()));
                                }
                            }
                        } else {
                            self.want_num(&a, *line, op.text());
                            self.want_num(&b, *line, op.text());
                            self.same_dim(&a, &b, *line, &format!("`{}`", op.text()));
                        }
                        Ty::Bool
                    }
                }
            }
            Expr::Quant {
                var,
                set,
                cond,
                line,
                ..
            } => {
                let s = self.expr(set);
                self.vars.push((var.clone(), Self::elem(&s)));
                let c = self.expr(cond);
                self.vars.pop();
                self.want_bool(&c, *line, "a quantifier's condition");
                Ty::Bool
            }
            // A filter: the set's own sort.
            Expr::Filter {
                var,
                set,
                cond,
                line,
            } => {
                let s = self.expr(set);
                if !matches!(s, Ty::Set(_) | Ty::Unknown) {
                    self.err(
                        *line,
                        Class::Type,
                        format!("a filter `{{{var} in S : C}}` over {}, no set", s.text()),
                    );
                }
                self.vars.push((var.clone(), Self::elem(&s)));
                let c = self.expr(cond);
                self.vars.pop();
                self.want_bool(&c, *line, "a filter's condition");
                match s {
                    Ty::Set(_) => s,
                    _ => Ty::Set(Box::new(Ty::Unknown)),
                }
            }
            Expr::Agg {
                op,
                var,
                set,
                of,
                line,
            } => {
                let s = self.expr(set);
                let el = Self::elem(&s);
                self.vars.push((var.clone(), el.clone()));
                let o = of.as_ref().map(|x| self.expr(x));
                if let (AggOp::Sum, Some(x)) = (op, of) {
                    self.std_sum(x, *line);
                }
                self.vars.pop();
                match op {
                    AggOp::Count => Ty::Num(Some(Dim::none())),
                    AggOp::Argmax | AggOp::Argmin => {
                        if o.is_none() {
                            self.err(
                                *line,
                                Class::Syntax,
                                format!("{} needs `of` (the key to order by)", op.name()),
                            );
                        }
                        el
                    }
                    _ => o.unwrap_or(el),
                }
            }
            Expr::Cond { arms, line } => {
                let mut t = Ty::Unknown;
                for (v, c) in arms {
                    let vt = self.expr(v);
                    t = self.same_dim(&t, &vt, *line, "the arms of `if`");
                    if let Some(c) = c {
                        let ct = self.expr(c);
                        self.want_bool(&ct, *line, "an arm's condition");
                    }
                }
                t
            }
            Expr::Tuple { items, .. } => Ty::Tuple(items.iter().map(|x| self.expr(x)).collect()),
            Expr::Field { obj, field, line } => {
                let t = self.expr(obj);
                self.field(&t, field, *line)
            }
            // A seeded draw (parse.rs: its shape first, then its parts, then the key of `once per K`): `uniform(a, b)` is a
            // number of a's and b's dimension, `chance(p)` a condition, `x in S [: C] [by w]` an element of S (C and w read
            // x; w a number).
            Expr::Special { kw, parts, line } if kw == "draw" || kw == "draw once" => {
                self.subset_feature("reads", "draw", *line);
                let shape = parts.first().and_then(Expr::name).unwrap_or("");
                let n = match shape {
                    "uniform" => 3,
                    "chance" => 2,
                    "in" => 5,
                    _ => 0,
                };
                if n == 0 || parts.len() < n {
                    self.err(*line, Class::Type, "a draw of no known shape");
                    return Ty::Unknown;
                }
                if let Some(k) = parts.get(n) {
                    self.expr(k);
                }
                match shape {
                    "uniform" => {
                        let a = self.expr(&parts[1]);
                        let b = self.expr(&parts[2]);
                        self.same_dim(&a, &b, *line, "`draw uniform`")
                    }
                    "chance" => {
                        self.expr(&parts[1]);
                        Ty::Bool
                    }
                    _ => {
                        let var = parts[1].name().unwrap_or_default().to_string();
                        let st = self.expr(&parts[2]);
                        let elem = match &st {
                            Ty::Set(e) => (**e).clone(),
                            Ty::Unknown => Ty::Unknown,
                            t => {
                                self.err(
                                    *line,
                                    Class::Type,
                                    format!("`draw {var} in ...` over {}, no set", t.text()),
                                );
                                Ty::Unknown
                            }
                        };
                        self.vars.push((var, elem.clone()));
                        if !matches!(&parts[3], Expr::Tuple { items, .. } if items.is_empty()) {
                            let c = self.expr(&parts[3]);
                            self.want_bool(&c, *line, "a draw's filter");
                        }
                        if !matches!(&parts[4], Expr::Tuple { items, .. } if items.is_empty()) {
                            let w = self.expr(&parts[4]);
                            if !matches!(w, Ty::Num(_) | Ty::Unknown) {
                                self.err(*line, Class::Type, "a draw's weight must be a number");
                            }
                        }
                        self.vars.pop();
                        elem
                    }
                }
            }
            // A read of a loop per element's instances, by the tactic's name.
            Expr::Special { kw, parts, line } if TaskWord::of(kw).is_some() => {
                self.task_read(kw, parts, *line)
            }
            Expr::Special { kw, parts, line } => {
                // A memory read, a route or a choice is a core term the binding's subset lists among its reads.
                if kw != "subtask" {
                    self.subset_feature("reads", kw, *line);
                }
                // A log read binds the log's name to its entries for its `where` (the entries' fields are not checked).
                let log = match (kw.as_str(), parts.first()) {
                    ("logset", Some(p)) => p.name().map(str::to_string),
                    _ => None,
                };
                if let Some(n) = &log {
                    self.vars.push((n.clone(), Ty::Kind("entry".into())));
                }
                for p in parts {
                    if p.name().is_none() {
                        self.expr(p);
                    }
                }
                if log.is_some() {
                    self.vars.pop();
                    return Ty::Set(Box::new(Ty::Kind("entry".into())));
                }
                match kw.as_str() {
                    "since" | "gap" => Ty::Num(Some(Dim::of("time"))),
                    "freshness" => Ty::Num(Some(Dim::none())),
                    "any" | "after" | "unanswered" => Ty::Bool,
                    _ => Ty::Unknown,
                }
            }
        }
    }

    /// Does a value of `got` fit where `want` is asked (a key against its loop's parameter)?
    fn ty_fits(&self, want: &Ty, got: &Ty) -> bool {
        match (want, got) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => true,
            (Ty::Kind(w), Ty::Kind(g)) => self.kind_fits(w, g),
            (Ty::Num(a), Ty::Num(b)) => match (a, b) {
                (Some(x), Some(y)) => x == y,
                _ => true,
            },
            (Ty::Set(w), Ty::Set(g)) => self.ty_fits(w, g),
            (Ty::Tuple(w), Ty::Tuple(g)) => {
                w.len() == g.len() && w.iter().zip(g).all(|(x, y)| self.ty_fits(x, y))
            }
            (Ty::Bool, Ty::Bool) | (Ty::Tier, Ty::Tier) => true,
            _ => want == got,
        }
    }

    /// Is `t` a plain number (no dimension; `Unknown` passes, as elsewhere)?
    fn plain_number(t: &Ty) -> bool {
        matches!(t, Ty::Num(None) | Ty::Unknown)
            || matches!(t, Ty::Num(Some(d)) if *d == Dim::none())
    }

    /// Check a task read and give its type. The tactic lookup is `cx.loops` (name -> its parameters); a tactic name or
    /// outcome word stands in its part as a one-part path and is not read as a variable.
    fn task_read(&mut self, kw: &str, parts: &[Expr], line: u32) -> Ty {
        self.subset_feature("reads", kw, line);
        let w = TaskWord::of(kw).expect("a task read");
        let default_ty = |key_ty: Option<Ty>| -> Ty {
            match kw {
                "ended_s" | "started_s" | "last_started_s" | "task_left_s" => {
                    Ty::Num(Some(Dim::of("time")))
                }
                "live_keys" => Ty::Set(Box::new(key_ty.unwrap_or(Ty::Unknown))),
                "task_of" => Ty::Kind("task".into()),
                // `key_of(J, T)`: of T's key type
                "key_of" => key_ty.unwrap_or(Ty::Unknown),
                _ => Ty::Bool,
            }
        };
        // `started_s()` reads the evaluating instance's age (in which forms: the checks across forms).
        if kw == "started_s" && parts.is_empty() {
            return default_ty(None);
        }
        let t_idx = w.tactic_at;
        if !w.args.contains(&parts.len()) {
            self.err(line, Class::Type, w.arity());
            for (i, p) in parts.iter().enumerate() {
                let name_only = p.name().is_some() && (i == t_idx || (kw == "ended_as" && i == 2));
                if !name_only {
                    self.expr(p);
                }
            }
            return default_ty(None);
        }
        if matches!(kw, "task_of" | "instance_of" | "key_of")
            && !self.cx.b.kinds.contains_key("task")
        {
            self.err(
                line,
                Class::Check,
                format!(
                    "`{kw}` reads tasks: the binding declares no kind `task` (its host keeps no tasks)"
                ),
            );
        }
        if matches!(kw, "instance_of" | "key_of") {
            let jt = self.expr(&parts[0]);
            if let Ty::Kind(g) = &jt {
                if g != "task" {
                    self.err(
                        line,
                        Class::Type,
                        format!("`{kw}(J, T)`: J is {}, not a task", jt.text()),
                    );
                }
            }
        }
        // `task_left_s(U, T)`: U is a unit of ours, the kind a task's members are
        if kw == "task_left_s" {
            let ut = self.expr(&parts[0]);
            if !self.ty_fits(&Ty::Kind("own_unit".into()), &ut) {
                self.err(
                    line,
                    Class::Type,
                    format!("`task_left_s(U, T)`: U is {}, not a own_unit", ut.text()),
                );
            }
        }
        let t_name = match &parts[t_idx] {
            Expr::Path { parts: p, .. } => Some(p.join(".")),
            Expr::Call { name, .. } => Some(name.clone()),
            Expr::Num { text, .. } => Some(text.clone()),
            _ => None,
        };
        let key_idx = (w.tactic_at == 0 && parts.len() >= 2).then_some(1);
        let got_ty = key_idx.map(|i| self.expr(&parts[i]));
        let Some(params) = t_name
            .as_deref()
            .and_then(|n| self.cx.loops.get(n).cloned())
        else {
            let display = t_name.unwrap_or_default();
            let prefix = w.naming(&display);
            self.err(
                line,
                Class::Name,
                format!("`{prefix}`: `{display}` is no tactic"),
            );
            return default_ty(None);
        };
        let t_name = t_name.unwrap_or_default();
        // Every task read names a loop per element, so its tactic carries a key.
        if params.is_empty() {
            let prefix = w.naming(&t_name);
            self.err(
                line,
                Class::Check,
                format!("`{prefix}`: {t_name} has no key (it is no loop per element)"),
            );
            return default_ty(None);
        }
        let key_ty = self.word_ty(&params[0].1);
        if let Some(got) = &got_ty {
            if !self.ty_fits(&key_ty, got) {
                self.err(
                    line,
                    Class::Type,
                    format!(
                        "`{kw}({t_name}, K)`: {t_name}'s key is {}, given {}",
                        key_ty.text(),
                        got.text()
                    ),
                );
            }
        }
        default_ty(Some(key_ty))
    }

    fn field(&mut self, t: &Ty, field: &str, line: u32) -> Ty {
        match t {
            Ty::Kind(k) if k == "entry" => Ty::Unknown,
            Ty::Kind(k) => match self
                .cx
                .b
                .kinds
                .get(k)
                .map(|kd| kd.fields.get(field).cloned())
            {
                Some(Some(w)) => self.word_ty(&w),
                Some(None) => {
                    self.err(
                        line,
                        Class::Name,
                        format!("the kind `{k}` has no field `{field}` in the binding"),
                    );
                    Ty::Unknown
                }
                None => {
                    self.err(
                        line,
                        Class::Name,
                        format!("`.{field}`: the kind `{k}` declares no fields in the binding"),
                    );
                    Ty::Unknown
                }
            },
            _ => Ty::Unknown,
        }
    }

    fn path(&mut self, parts: &[String], unit: &Option<UnitExpr>, line: u32) -> Ty {
        let first = &parts[0];
        if let Some(t) = self.var(first).cloned() {
            let mut t = t;
            for f in &parts[1..] {
                t = self.field(&t, f, line);
            }
            return t;
        }
        // A row of a response table named as a value (`fit(T.r, s)`).
        if let Some(t) = self.row_path(parts, line) {
            return t;
        }
        if parts.len() >= 2 {
            if self.cx.b.param_section(first) {
                return self.param(parts, unit, line);
            }
            self.err(line, Class::Name, format!("`{}`: `{first}` is neither a bound name nor a parameter section the binding declares", parts.join(".")));
            return Ty::Unknown;
        }
        match first.as_str() {
            "self" | "any" | "opponent" => return Ty::Kind("player".into()),
            "seen" | "remembered" | "believed" => return Ty::Tier,
            "none" => return Ty::Unknown,
            _ => {}
        }
        if let Some(t) = self.funcs.get(first).cloned() {
            return t;
        }
        if self.cx.b.traces.contains_key(first) && !self.cx.b.queries.contains_key(first) {
            self.trace_read(first, line);
            return Ty::Unknown;
        }
        if let Some(d) = self.cx.b.defines.get(first).cloned() {
            if !d.params.is_empty() {
                self.err(
                    line,
                    Class::Type,
                    format!("the define `{first}` takes arguments"),
                );
            }
            return self.word_ty(&d.ty);
        }
        if let Some(q) = self.cx.b.queries.get(first).cloned() {
            if q.args
                .as_ref()
                .is_some_and(|a| a.iter().any(|x| x.label.is_none()))
            {
                self.err(line, Class::Type, format!("`{first}` takes arguments"));
            }
            return q.ty.as_ref().map_or(Ty::Unknown, |t| {
                self.word_ty(&super::binding::qtype_word(t))
            });
        }
        // (The binding's own names go before the core's query words: an enum value, a kind, a mode spelled like a core
        // word is the binding's.)
        let b = self.cx.b;
        // Names of abilities and effectors: abilities and the standard classes, effectors, states.
        if b.abilities.contains_key(first)
            || b.effectors.contains_key(first)
            || ABILITY_CLASSES.contains(&first.as_str())
        {
            return Ty::Kind("ability".into());
        }
        if b.states.contains_key(first) {
            return Ty::Kind("state".into());
        }
        if let Some((e, _)) = b.enums.iter().find(|(_, vs)| vs.contains(first)) {
            return Ty::Kind(e.clone());
        }
        if b.enums.contains_key(first) {
            return Ty::Kind("enum".into());
        }
        if b.kinds.contains_key(first)
            || [
                "enum", "mobility", "mode", "layer", "role", "graph", "level",
            ]
            .iter()
            .any(|w| b.has(w, first))
            || CORE_ROLES.contains(&first.as_str())
        {
            return Ty::Kind("kind".into());
        }
        // A situation kind named as a value (`children(s, encounter)`), an evaluation (`score(e, s)`).
        if b.situations.contains_key(first) {
            return Ty::Kind("situation_kind".into());
        }
        if b.evaluations.contains_key(first) {
            return Ty::Kind("evaluation".into());
        }
        // A band set, a table, a band named as a value (`band(B, s) = low`).
        if let Some(t) = self.tables_name(first) {
            return t;
        }
        if CORE_QUERIES.contains(&first.as_str()) {
            self.subset_feature("reads", first, line);
            self.diag(
                line,
                Sev::Warning,
                Class::Name,
                Some(12),
                format!("`{first}` has no signature in the binding: unchecked"),
            );
            return Ty::Unknown;
        }
        // (The library's situation kinds, where the binding takes the whole language.)
        if self.kind_decl(first).is_some() {
            return Ty::Kind("situation_kind".into());
        }
        self.err(
            line,
            Class::Name,
            format!("unknown name `{first}`: not bound here and not declared by the binding"),
        );
        Ty::Unknown
    }

    fn call(&mut self, name: &str, args: &[Arg], line: u32) -> Ty {
        // `threat(..., by: area)` counts only effectors with an area effect; the label takes `area` only, and a
        // binding's `threat` declared with a signature must have it.
        if name == "threat" {
            if let Some(i) = args.iter().position(|a| a.label.as_deref() == Some("by")) {
                if !args[i].e.is_word("area") {
                    self.err(
                        line,
                        Class::Type,
                        "`threat(..., by: area)`: `by:` takes `area`",
                    );
                }
                if let Some(Some(sig)) = self.cx.b.queries.get("threat").map(|q| q.args.clone()) {
                    if !sig.iter().any(|s| s.label.as_deref() == Some("by")) {
                        self.err(line, Class::Type, format!("`threat` has no argument `by` (its signature: {}): the binding counts no area effectors apart", sig_text(&sig)));
                    }
                }
                let rest: Vec<Arg> = args
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, a)| a.clone())
                    .collect();
                return self.call(name, &rest, line);
            }
        }
        let tys: Vec<Ty> = args.iter().map(|a| self.expr(&a.e)).collect();
        if self.supplied.contains(name) {
            return Ty::Unknown;
        }
        // A table parameter read (`section.key(i, j)`): the key must exist; indices unchecked (check 24's part).
        // (A dotted define is a form's local name, `FORM.NAME` (`locals.rs`), read as any query.)
        if name.contains('.') && !self.cx.b.defines.contains_key(name) {
            let parts: Vec<String> = name.split('.').map(String::from).collect();
            if self.cx.b.param_section(&parts[0]) {
                return self.param(&parts, &None, line);
            }
            self.err(
                line,
                Class::Name,
                format!(
                    "`{name}`: `{}` is no parameter section the binding declares",
                    parts[0]
                ),
            );
            return Ty::Unknown;
        }
        if let Some(t) = self.funcs.get(name).cloned() {
            return t;
        }
        // Situations, their parts, the record's `was`, an evaluation's score, metric reads.
        if let Some(t) = self.assess_call(name, args, &tys, line) {
            return t;
        }
        // `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)`.
        if let Some(t) = self.tables_call(name, args, &tys, line) {
            return t;
        }
        if OPS.contains(&name) && !self.cx.b.queries.contains_key(name) {
            return match name {
                "min" | "max" => {
                    let mut t = tys.first().cloned().unwrap_or(Ty::Unknown);
                    for x in tys.iter().skip(1) {
                        t = self.same_dim(&t, x, line, &format!("`{name}`"));
                    }
                    t
                }
                // The math functions: `sqrt(x)` halves the exponents of x's dimension where all are even (a plain number's
                // root is a plain number), else its dimension is not checked; `pow(x, y)` takes a plain y and is plain
                // where x is (else unchecked); `exp` and `log` take and give plain numbers.
                "sqrt" | "pow" | "exp" | "log" => {
                    let want = if name == "pow" { 2 } else { 1 };
                    if tys.len() != want {
                        self.err(
                            line,
                            Class::Type,
                            format!("`{name}` takes {want} argument(s), given {}", tys.len()),
                        );
                        return Ty::Unknown;
                    }
                    let plain = |t: &Ty| matches!(t, Ty::Num(Some(d)) if d.0.is_empty());
                    for (i, t) in tys.iter().enumerate() {
                        let needs_plain =
                            matches!(name, "exp" | "log") || (name == "pow" && i == 1);
                        match t {
                            Ty::Num(_) | Ty::Unknown => {
                                if needs_plain && matches!(t, Ty::Num(Some(_))) && !plain(t) {
                                    self.err(
                                        line,
                                        Class::Type,
                                        format!(
                                            "`{name}` of {}: a plain number is needed",
                                            t.text()
                                        ),
                                    );
                                }
                            }
                            t => self.err(
                                line,
                                Class::Type,
                                format!("`{name}` of {}, no number", t.text()),
                            ),
                        }
                    }
                    match (name, &tys[0]) {
                        ("exp" | "log", _) => Ty::Num(Some(Dim::none())),
                        (_, t) if plain(t) => Ty::Num(Some(Dim::none())),
                        ("sqrt", Ty::Num(Some(d))) if d.0.values().all(|e| e % 2 == 0) => {
                            Ty::Num(Some(Dim(d
                                .0
                                .iter()
                                .map(|(k, e)| (k.clone(), e / 2))
                                .collect())))
                        }
                        _ => Ty::Num(None),
                    }
                }
                _ => tys.first().cloned().unwrap_or(Ty::Unknown),
            };
        }
        if name == "count" && !self.cx.b.queries.contains_key("count") {
            return Ty::Num(Some(Dim::none()));
        }
        if name == "first" && !self.cx.b.queries.contains_key("first") {
            // A set's first element (`none` when empty; a filter keeps its source's order).
            if args.len() != 1 {
                self.err(
                    line,
                    Class::Type,
                    format!("`first` takes 1 argument, given {}", args.len()),
                );
                return Ty::Unknown;
            }
            return match &tys[0] {
                Ty::Set(e) => (**e).clone(),
                Ty::Unknown => Ty::Unknown,
                t => {
                    self.err(
                        line,
                        Class::Type,
                        format!("`first` of {}, no set", t.text()),
                    );
                    Ty::Unknown
                }
            };
        }
        if name == "id" {
            // A thing's ID, the last key of an ordered tuple (ties must be total).
            self.subset_feature("reads", name, line);
            return Ty::Num(Some(Dim::none()));
        }
        if name == "rank_in" {
            // The 1-based position of the first entry of a list holding x.
            self.subset_feature("reads", name, line);
            if args.len() != 2 {
                self.err(
                    line,
                    Class::Type,
                    format!("`rank_in` takes 2 arguments, given {}", args.len()),
                );
            }
            return Ty::Num(Some(Dim::none()));
        }
        if name == "values" {
            // An enum's values, in declaration order.
            self.subset_feature("reads", name, line);
            return match args.first().map(|a| &a.e) {
                Some(Expr::Path { parts, .. })
                    if parts.len() == 1 && self.cx.b.enums.contains_key(&parts[0]) =>
                {
                    Ty::Set(Box::new(Ty::Kind(parts[0].clone())))
                }
                _ => {
                    self.err(
                        line,
                        Class::Name,
                        "`values(E)` names an enum the binding declares (`enum E { ... };`)",
                    );
                    Ty::Unknown
                }
            };
        }
        if self.cx.b.traces.contains_key(name) && !self.cx.b.queries.contains_key(name) {
            self.trace_read(name, line);
            return Ty::Unknown;
        }
        if let Some(d) = self.cx.b.defines.get(name).cloned() {
            self.define_args(name, &d, args, &tys, line);
            return self.word_ty(&d.ty);
        }
        if let Some(q) = self.cx.b.queries.get(name).cloned() {
            if let Some(sig) = &q.args {
                self.match_args(name, sig, args, &tys, line);
            }
            if CORE_READS.iter().any(|r| r.0 == name) {
                self.ability_args(name, args, line);
            }
            return q.ty.as_ref().map_or(Ty::Unknown, |t| {
                self.word_ty(&super::binding::qtype_word(t))
            });
        }
        if let Some(&(_, ty)) = CORE_READS.iter().find(|r| r.0 == name) {
            self.subset_feature("reads", name, line);
            self.ability_args(name, args, line);
            return self.word_ty(ty);
        }
        if !self.cx.b.defines.contains_key(name) && !self.cx.b.queries.contains_key(name) {
            if let Some(d) = library().get(name).cloned() {
                self.library_define(name, &d, line);
                self.define_args(name, &d, args, &tys, line);
                return self.word_ty(&d.ty);
            }
        }
        if let Some(f) = self.cx.b.facts.get(name).cloned() {
            if f.args.len() != args.len() {
                self.check_err(
                    line,
                    24,
                    format!(
                        "the fact `{name}` takes {} arguments, given {}",
                        f.args.len(),
                        args.len()
                    ),
                );
            }
            return f.ty.as_deref().map_or(Ty::Bool, |w| self.word_ty(w));
        }
        if self.cx.events.contains_key(name)
            || CORE_EVENTS.contains(&name)
            || self.cx.b.has("event", name)
        {
            // An event read as a condition (`until probe_result(group)`): it came, for these arguments.
            return Ty::Bool;
        }
        if CORE_QUERIES.contains(&name) {
            self.subset_feature("reads", name, line);
            self.diag(
                line,
                Sev::Warning,
                Class::Name,
                Some(12),
                format!("`{name}` has no signature in the binding: unchecked"),
            );
            return Ty::Unknown;
        }
        if self.is_action(name) {
            self.check_err(line, 7, format!("`{name}` is an action: only queries and operations may stand in a condition or a value"));
            return Ty::Unknown;
        }
        // (With `default fact by mark` it may be a fact whose mark is missing.)
        let unmarked = if self.cx.b.fact_by_mark {
            " and no form marks it"
        } else {
            ""
        };
        self.err(
            line,
            Class::Name,
            format!("unknown query `{name}`: not declared by the binding{unmarked}"),
        );
        Ty::Unknown
    }

    /// A call's arguments against a signature: unlabelled ones by position (required), labelled ones by their label or
    /// in their place after the unlabelled ones (optional).
    fn match_args(&mut self, name: &str, sig: &[SigArg], args: &[Arg], tys: &[Ty], line: u32) {
        let required = sig.iter().filter(|s| s.label.is_none()).count();
        let mut pos = 0;
        let mut given: Vec<usize> = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let slot = match &a.label {
                Some(l) => match sig
                    .iter()
                    .position(|s| s.label.as_deref() == Some(l.as_str()))
                {
                    Some(j) => j,
                    None => {
                        self.err(
                            line,
                            Class::Type,
                            format!(
                                "`{name}` has no argument `{l}` (its signature: {})",
                                sig_text(sig)
                            ),
                        );
                        continue;
                    }
                },
                None => {
                    if pos >= sig.len() {
                        self.err(
                            line,
                            Class::Type,
                            format!(
                                "`{name}` takes at most {} arguments, given {}",
                                sig.len(),
                                args.len()
                            ),
                        );
                        return;
                    }
                    pos += 1;
                    pos - 1
                }
            };
            if given.contains(&slot) {
                self.err(
                    line,
                    Class::Type,
                    format!("`{name}`'s argument {} given twice", slot + 1),
                );
            }
            given.push(slot);
            self.arg_kind(name, slot, &sig[slot].kind, &a.e, &tys[i]);
        }
        let missing = (0..required).filter(|j| !given.contains(j)).count();
        if missing > 0 {
            self.err(
                line,
                Class::Type,
                format!(
                    "`{name}` takes {required} arguments, given {}",
                    required - missing
                ),
            );
        }
    }

    /// A define's arguments: its typed parameters, by position.
    fn define_args(&mut self, name: &str, d: &DefineDecl, args: &[Arg], tys: &[Ty], line: u32) {
        if d.params.len() != args.len() {
            self.err(
                line,
                Class::Type,
                format!(
                    "the define `{name}` takes {} arguments, given {}",
                    d.params.len(),
                    args.len()
                ),
            );
            return;
        }
        for (i, (_, k)) in d.params.iter().enumerate() {
            self.arg_kind(name, i, k, &args[i].e, &tys[i]);
        }
    }

    /// A library define read by a text: its body checked against this binding once; what the binding lacks is reported
    /// at the read.
    fn library_define(&mut self, name: &str, d: &DefineDecl, line: u32) {
        if !self.lib_checked.contains_key(name) {
            let mut k = Ck::new(self.cx);
            k.lib_checked.insert(name.to_string(), None);
            k.define_body(d);
            let first = k
                .out
                .iter()
                .find(|x| x.sev == Sev::Error)
                .map(|x| x.msg.clone());
            self.lib_checked.insert(name.to_string(), first);
            self.used.extend(k.used);
        }
        if let Some(Some(why)) = self.lib_checked.get(name).cloned() {
            self.err(
                line,
                Class::Name,
                format!("the library's `{name}` needs what the binding does not declare: {why}"),
            );
        }
    }

    /// A define's body against its declared type: the parameters bound by their kinds.
    fn define_body(&mut self, d: &DefineDecl) {
        for (p, k) in &d.params {
            // (A parameter of kind `tier` is a certainty, as a query's tier argument: the library's `exposure_time`.)
            let t = if k == "tier" {
                Ty::Tier
            } else {
                self.word_ty(k)
            };
            self.vars.push((p.clone(), t));
        }
        let got = self.expr(&d.e);
        let want = self.word_ty(&d.ty);
        match (&want, &got) {
            (Ty::Num(_), Ty::Num(_)) => {
                self.same_dim(&want, &got, d.line, "the define's type");
            }
            (_, Ty::Unknown) | (Ty::Unknown, _) => {}
            (a, b) if a == b => {}
            (Ty::Kind(a), Ty::Kind(b)) if self.kind_fits(a, b) => {}
            _ => self.diag(
                d.line,
                Sev::Error,
                Class::Type,
                Some(12),
                format!(
                    "the define is declared {}, its expression is {}",
                    want.text(),
                    got.text()
                ),
            ),
        }
        for _ in &d.params {
            self.vars.pop();
        }
    }

    /// The ability reads: their ability, effector or state argument must be declared (checks 43, 44); a hidden state is
    /// never read with a tier (an opponent's, check 44).
    fn ability_args(&mut self, name: &str, args: &[Arg], line: u32) {
        let second = match args.get(1).and_then(|a| a.e.name()) {
            Some(w) => w.to_string(),
            None => return,
        };
        let tiered = args
            .iter()
            .skip(2)
            .any(|a| matches!(a.e.name(), Some("seen" | "remembered" | "believed")));
        let b = self.cx.b;
        match name {
            "can" | "ready" | "cooldown_left" | "charges" | "uses_within" => {
                if self.var(&second).is_none()
                    && !b.abilities.contains_key(&second)
                    && !b.effectors.contains_key(&second)
                    && !ABILITY_CLASSES.contains(&second.as_str())
                {
                    self.check_err(line, 43, format!("`{name}` of `{second}`: no ability, effector or standard class the binding declares"));
                }
            }
            "has" | "state_left" | "stacks" => match b.states.get(&second) {
                None if self.var(&second).is_none() => self.check_err(
                    line,
                    44,
                    format!("`{name}` of `{second}`: no state the binding declares"),
                ),
                Some((s, _)) if tiered && s.flags.iter().any(|f| f == "hidden") => self.check_err(
                    line,
                    44,
                    format!(
                        "`{second}` is a hidden state: an opponent's cannot be read (check 44)"
                    ),
                ),
                _ => {}
            },
            _ => {}
        }
    }

    /// No form reads a trace (check 47).
    fn trace_read(&mut self, name: &str, line: u32) {
        self.check_err(line, 47, format!("`{name}` is a trace of the OODAA record: no form may read it (the bot decides the same with or without its traces)"));
    }

    fn arg_kind(&mut self, q: &str, i: usize, k: &str, e: &Expr, t: &Ty) {
        if k == "tier" {
            if *t != Ty::Tier {
                self.diag(e.line(), Sev::Error, Class::Type, Some(3), format!("`{q}` reads hidden things: its argument {} names a certainty (seen, remembered, believed)", i + 1));
            }
            return;
        }
        let want = self.word_ty(k);
        match (&want, t) {
            (_, Ty::Unknown) => {}
            (Ty::Kind(a), Ty::Kind(b)) if a == b || self.kind_fits(a, b) => {}
            (Ty::Kind(_), Ty::Kind(_)) | (Ty::Kind(_), Ty::Num(_)) | (Ty::Kind(_), Ty::Bool) => {
                self.err(
                    e.line(),
                    Class::Type,
                    format!(
                        "`{q}`'s argument {} is {}, found {}",
                        i + 1,
                        want.text(),
                        t.text()
                    ),
                );
            }
            (Ty::Num(_), _) => {
                let w = want.clone();
                self.same_dim(&w, t, e.line(), &format!("`{q}`'s argument {}", i + 1));
            }
            _ => {}
        }
    }

    /// Checks 64 and 65: a queue action needs a declared queue, its producer of the queue's holder, its
    /// item of the queue's items (or a set of them), its count a plain number, and its entry's priority never more
    /// urgent than the form's.
    fn queue_action(
        &mut self,
        op: QueueOp,
        item: Option<&Expr>,
        n: Option<&Expr>,
        at: &Expr,
        prio: Option<u8>,
        line: u32,
    ) {
        self.subset_feature("actions", "queue", line);
        let decl = self.cx.b.queues.values().next().map(|(q, _)| q.clone());
        let at_ty = self.expr(at);
        let item_ty = item.map(|i| self.expr(i));
        let n_ty = n.map(|x| self.expr(x));
        let Some(q) = decl else {
            self.check_err(
                line,
                64,
                format!(
                    "`queue {}` needs a production queue, and the binding declares no `queue`",
                    op.word()
                ),
            );
            return;
        };
        if let Ty::Kind(k) = &at_ty {
            if !self.kind_fits(&q.holder, k) {
                self.check_err(
                    line,
                    64,
                    format!(
                        "`queue {}` at a {k}: the queue `{}` is held by a {}",
                        op.word(),
                        q.name,
                        q.holder
                    ),
                );
            }
        } else if !matches!(at_ty, Ty::Unknown) {
            self.check_err(
                line,
                64,
                format!(
                    "`queue {}` at {}: the queue `{}` is held by a {}",
                    op.word(),
                    at_ty.text(),
                    q.name,
                    q.holder
                ),
            );
        }
        if let Some(t) = &item_ty {
            let inner = match t {
                Ty::Set(x) => x.as_ref(),
                x => x,
            };
            if matches!(inner, Ty::Num(_) | Ty::Bool | Ty::Tuple(_) | Ty::Tier) {
                self.check_err(
                    line,
                    64,
                    format!(
                        "`queue {}`'s item is {}: the queue `{}` holds entries of {}",
                        op.word(),
                        t.text(),
                        q.name,
                        q.item
                    ),
                );
            }
        }
        if let Some(t) = &n_ty {
            if !matches!(t, Ty::Num(None))
                && !matches!(t, Ty::Num(Some(d)) if *d == Dim::none())
                && !matches!(t, Ty::Unknown)
            {
                self.check_err(
                    line,
                    64,
                    format!("`queue add`'s count is {}, not a plain number", t.text()),
                );
            }
        }
        if let (Some(p), Some(f)) = (prio, self.form_prio) {
            if p < f {
                self.check_err(line, 65, format!("`queue add ... priority P{p}` is more urgent than its form's P{f}: an entry never jumps past its form's priority"));
            }
        }
    }

    fn is_action(&self, name: &str) -> bool {
        CORE_ACTIONS.contains(&name)
            || self.cx.b.has("command", name)
            || self.cx.tasks.contains(name)
    }

    // ------------------------------------------------------------------ actions, holds

    /// `first for x in S { ... }` is a `do` clause's: refused in `what`.
    fn only_do_first_each(&mut self, a: &Actions, line: u32, what: &str) {
        if let Some(b) = a.each_first.first() {
            self.err(
                b.line.max(line),
                Class::Check,
                format!("`first for ... {{ ... }}` is a `do` clause's form, not one of {what}"),
            );
        }
    }

    fn actions(&mut self, a: &Actions) {
        // a line of a `first for` block shares its guard: read at its first action only
        let shared: BTreeSet<usize> = a
            .each_first
            .iter()
            .flat_map(|b| {
                let mut at = b.start;
                b.lines.iter().flat_map(move |&n| {
                    let r = at + 1..at + n;
                    at += n;
                    r
                })
            })
            .collect();
        for (i, g) in a.items.iter().enumerate() {
            if let Some((v, set)) = &g.each {
                let s = self.expr(set);
                self.vars.push((v.clone(), Self::elem(&s)));
            }
            if let Some(Some(c)) = g.guard.as_ref().filter(|_| !shared.contains(&i)) {
                let t = self.expr(c);
                self.want_bool(&t, c.line(), "an action's guard");
            }
            self.action(&g.action);
            if g.each.is_some() {
                self.vars.pop();
            }
        }
        if let Some(o) = &a.otherwise {
            self.action(o);
        }
    }

    fn action(&mut self, a: &Action) {
        match a {
            Action::Call { name, args, line }
                if matches!(name.as_str(), "use" | "toggle" | "autocast") =>
            {
                self.core_action(name, args, *line);
                self.use_action(name, args, *line)
            }
            Action::Call { name, args, line } => {
                for x in args {
                    self.expr(&x.e);
                }
                // A movement pattern's arguments; a core action outside the binding's subset.
                self.core_action(name, args, *line);
                // a command declared with its signature has its arguments' labels and count checked.
                if let Some(Some(sig)) = self.cx.b.commands.get(name).cloned() {
                    self.command_args(name, &sig, args, *line);
                }
                if !self.is_action(name) {
                    if self.cx.b.queries.contains_key(name) || CORE_QUERIES.contains(&name.as_str())
                    {
                        self.check_err(*line, 7, format!("`{name}` is a query, not an action"));
                    } else {
                        self.diag(*line, Sev::Error, Class::Name, Some(7), format!("`{name}` is not in the command API: no command the binding declares, no built-in action, transition, act or task"));
                    }
                }
            }
            Action::Mark {
                fact,
                args,
                value,
                confidence,
                end,
                line,
                ..
            } => {
                self.subset_feature("actions", "mark", *line);
                for x in args {
                    self.expr(&x.e);
                }
                if fact == super::binding::UNSPENT && !self.cx.b.resources.is_empty() {
                    self.check_err(*line, 70, "`mark unspent(...)`: the runtime keeps `unspent` (a resource whose spend policy's trigger held); a form reads it and answers, it never marks it");
                }
                match self.cx.b.facts.get(fact) {
                    None => self.check_err(
                        *line,
                        24,
                        format!(
                            "the fact `{fact}` is not declared by the binding (`fact {fact}(...)`)"
                        ),
                    ),
                    // (a mark's own fact: `check_notes` compares the marks)
                    Some(f) if f.args.len() != args.len() && !self.cx.b.by_mark.contains(fact) => {
                        self.check_err(
                            *line,
                            24,
                            format!(
                                "the fact `{fact}` takes {} arguments, marked with {}",
                                f.args.len(),
                                args.len()
                            ),
                        )
                    }
                    _ => {}
                }
                if let Some(v) = value {
                    self.expr(v);
                }
                if let Some(c) = confidence {
                    self.expr(c);
                }
                match end {
                    MarkEnd::For(d) => self.want_time(d, "a mark's duration"),
                    MarkEnd::Until(c) => {
                        let t = self.expr(c);
                        self.want_bool(&t, c.line(), "a mark's end");
                    }
                    MarkEnd::Match => {}
                }
            }
            Action::Raise { goal, at, by, line } => {
                self.subset_feature("actions", "raise", *line);
                if !self.cx.forms.contains(goal) {
                    self.diag(
                        *line,
                        Sev::Warning,
                        Class::Name,
                        None,
                        format!("`raise {goal}`: no goal of that name in the loaded texts"),
                    );
                }
                if let Some(x) = at {
                    self.expr(x);
                }
                let t = self.expr(by);
                self.want_num(&t, by.line(), "a raise's amount");
            }
            Action::Group {
                kind, args, line, ..
            } => {
                self.subset_feature("actions", kind, *line);
                for x in args {
                    self.expr(&x.e);
                }
            }
            Action::Queue {
                op,
                item,
                n,
                at,
                prio,
                line,
            } => self.queue_action(*op, item.as_ref(), n.as_ref(), at, *prio, *line),
            Action::Choose {
                from: Some(t),
                default,
                line,
                wait,
                ..
            } => {
                // The options are the table's matching rows; the default `first` (the first by rank) or a row.
                self.subset_feature("actions", "choose", *line);
                self.choose_from(t, default, *line);
                if let Some(w) = wait {
                    self.want_time(w, "a choice's `wait`");
                }
            }
            Action::Choose {
                options,
                default,
                line,
                ..
            } => {
                self.subset_feature("actions", "choose", *line);
                if !options.iter().any(|o| &o.0 == default) {
                    self.check_err(
                        *line,
                        29,
                        format!("the default `{default}` is not an option"),
                    );
                }
                for (_, a) in options {
                    self.only_do_first_each(a, *line, "a `choose` option");
                    self.actions(a);
                }
            }
            Action::Start {
                tactic,
                key,
                anew,
                line,
            } => {
                // The key against the tactic's parameter. (A core action of the binding's subset, as `queue` is;
                // `restart` is its own word there.)
                let w = if *anew { "restart" } else { "start" };
                self.subset_feature("actions", w, *line);
                let got = self.expr(key);
                let cx = self.cx;
                let params = cx.loops.get(tactic).map(Vec::as_slice);
                self.key_fits(w, tactic, params, &got, *line);
            }
        }
    }

    /// The key given to a started or handed-to tactic, against the key the tactic takes (`params` `None`: there is
    /// no such tactic).
    fn key_fits(
        &mut self,
        head: &str,
        tactic: &str,
        params: Option<&[(String, String)]>,
        got: &Ty,
        line: u32,
    ) {
        match params {
            None => self.err(
                line,
                Class::Name,
                format!("`{head} {tactic}(...)`: `{tactic}` is no tactic"),
            ),
            Some([]) => self.err(
                line,
                Class::Check,
                format!("`{head} {tactic}(...)`: {tactic} has no key (it is no loop per element)"),
            ),
            Some([first, ..]) => {
                let want = self.word_ty(&first.1);
                if !self.ty_fits(&want, got) {
                    self.err(
                        line,
                        Class::Type,
                        format!(
                            "`{head} {tactic}(K)`: {tactic}'s key is {}, given {}",
                            want.text(),
                            got.text()
                        ),
                    );
                }
            }
        }
    }

    /// A command call's arguments against its signature: labels and count; the kinds are the game's
    /// (a command's place may be a point, a line or a region), so only a refusal or a `fix` reads them.
    fn command_args(&mut self, name: &str, sig: &[SigArg], args: &[Arg], line: u32) {
        let mut pos = 0;
        for a in args {
            match &a.label {
                Some(l) if !sig.iter().any(|s| s.label.as_deref() == Some(l.as_str())) => {
                    self.err(
                        line,
                        Class::Type,
                        format!(
                            "the command `{name}` has no argument `{l}` (its signature: {})",
                            sig_text(sig)
                        ),
                    );
                }
                Some(_) => {}
                None => pos += 1,
            }
        }
        if pos > sig.len() {
            self.err(
                line,
                Class::Type,
                format!(
                    "the command `{name}` takes at most {} arguments, given {pos} in place",
                    sig.len()
                ),
            );
        }
    }

    /// `use(g, A [, on: w | at: p])`, `toggle(g, A, on | off)`, `autocast(g, A, on | off)` (check 43).
    fn use_action(&mut self, name: &str, args: &[Arg], line: u32) {
        if let Some(g) = args.first() {
            self.expr(&g.e);
        }
        let ability = match args.get(1).and_then(|a| a.e.name()) {
            Some(w) => w.to_string(),
            _ => {
                self.err(
                    line,
                    Class::Syntax,
                    format!("`{name}(g, A, ...)`: its second argument names an ability"),
                );
                return;
            }
        };
        let decl = self.cx.b.abilities.get(&ability).map(|a| a.0.clone());
        let Some(a) = decl else {
            self.check_err(
                line,
                43,
                format!("`{name}` of `{ability}`: no ability the binding declares"),
            );
            return;
        };
        match name {
            "use" => {
                if matches!(
                    a.activation,
                    Some(Activation::Passive) | Some(Activation::Toggled)
                ) {
                    self.check_err(
                        line,
                        43,
                        format!(
                            "`use` of `{ability}`, which is {}: it is not used by a command",
                            if matches!(a.activation, Some(Activation::Passive)) {
                                "passive"
                            } else {
                                "toggled (`toggle` it)"
                            }
                        ),
                    );
                }
                for x in args.iter().skip(2) {
                    self.expr(&x.e);
                    let sort_ok = match (x.label.as_deref(), &a.target) {
                        (Some("at"), Some(AbTarget::Location))
                        | (Some("at"), Some(AbTarget::Area { .. }))
                        | (Some("on"), Some(AbTarget::Unit(_))) => true,
                        (Some("at") | Some("on"), None) => true,
                        (Some("at") | Some("on"), Some(_)) => false,
                        _ => {
                            self.err(
                                line,
                                Class::Syntax,
                                "`use(g, A, on: w)` or `use(g, A, at: p)`".to_string(),
                            );
                            true
                        }
                    };
                    if !sort_ok {
                        self.check_err(line, 43, format!("`use` of `{ability}` with `{}:`: the ability's target is another sort", x.label.as_deref().unwrap_or("")));
                    }
                }
            }
            _ => {
                let switch = args.get(2).and_then(|x| {
                    if let Expr::Path { parts, .. } = &x.e {
                        parts.first().cloned()
                    } else {
                        None
                    }
                });
                if !matches!(switch.as_deref(), Some("on") | Some("off")) || args.len() != 3 {
                    self.err(
                        line,
                        Class::Syntax,
                        format!("`{name}(g, A, on)` or `{name}(g, A, off)`"),
                    );
                }
                let ok = match name {
                    "toggle" => matches!(a.activation, Some(Activation::Toggled)),
                    _ => matches!(
                        a.activation,
                        Some(Activation::Auto {
                            switchable: true,
                            ..
                        })
                    ),
                };
                if !ok {
                    self.check_err(
                        line,
                        43,
                        format!(
                            "`{name}` of `{ability}`: the ability is not {}",
                            if name == "toggle" {
                                "toggled"
                            } else {
                                "auto ... switchable"
                            }
                        ),
                    );
                }
            }
        }
    }

    fn hold(&mut self, h: &Hold) {
        match h {
            Hold::While(c) | Hold::Until(c) => {
                let t = self.expr(c);
                self.want_bool(&t, c.line(), "a duration clause's condition");
            }
            Hold::UntilClear(e) => {
                self.expr(e);
            }
            Hold::For(d) | Hold::AtLeast(d) | Hold::Cooldown(d, _, _) => {
                self.want_time(d, "a duration")
            }
            Hold::Switch { on, on_for, off } => {
                for c in [on, off] {
                    let t = self.expr(c);
                    self.want_bool(&t, c.line(), "a switch's condition");
                }
                if let Some(d) = on_for {
                    self.want_time(d, "a switch's delay");
                }
            }
            Hold::HeldWhileRemembered => {}
        }
    }

    fn claims(&mut self, cs: &[Claim]) {
        for c in cs {
            // The core claims `charge(u, A)` (a use's charge, capacity: its charges now) and `switch(u, A)`.
            if (c.name == "charge" || c.name == "switch") && !self.cx.b.has("claim", &c.name) {
                if let Some(a) = c.args.get(1) {
                    match &a.e {
                        Expr::Path { parts, .. }
                            if parts.len() == 1 && self.cx.b.abilities.contains_key(&parts[0]) => {}
                        _ => self.check_err(
                            c.line,
                            43,
                            format!(
                                "the claim `{}(u, A)` names an ability the binding declares",
                                c.name
                            ),
                        ),
                    }
                }
                if let Some(u) = c.args.first() {
                    self.expr(&u.e);
                }
                if c.args.len() != 2 {
                    self.err(
                        c.line,
                        Class::Type,
                        format!("the claim `{}` takes (u, A)", c.name),
                    );
                }
                continue;
            }
            // `claims unit(E, ...)` is the binding's command `claim_unit` called with the claim's arguments (the first,
            // unlabelled, is `unit`): checked as that call.
            if c.name == "unit" && !self.cx.b.has("claim", "unit") {
                if !self
                    .cx
                    .b
                    .commands
                    .contains_key(crate::compile::UNIT_CLAIM_COMMAND)
                {
                    self.err(c.line, Class::Name, format!(
                            "`claims unit(...)` needs the binding's command `{}`, which it does not declare",
                            crate::compile::UNIT_CLAIM_COMMAND
                        ),
                    );
                    continue;
                }
                let mut args = c.args.clone();
                if let Some(a) = args.first_mut().filter(|a| a.label.is_none()) {
                    a.label = Some("unit".into());
                }
                self.action(&Action::Call {
                    name: crate::compile::UNIT_CLAIM_COMMAND.into(),
                    args,
                    line: c.line,
                });
                continue;
            }
            let known = c.name == "units" || c.name == "command" || self.cx.b.has("claim", &c.name);
            if !known {
                self.err(
                    c.line,
                    Class::Name,
                    format!("`{}` is no claim kind the binding declares", c.name),
                );
            }
            for a in &c.args {
                if c.name == "units"
                    && a.e
                        .name()
                        .is_some_and(|w| CORE_ROLES.contains(&w) || self.cx.b.has("role", w))
                {
                    continue;
                }
                self.expr(&a.e);
            }
            if let Some(m) = &c.max {
                if !matches!(m, Expr::Path { parts, .. } if parts.len() >= 2) {
                    self.check_err(c.line, 22, "a claim's `max` must be a parameter");
                }
                self.expr(m);
            }
        }
    }

    /// A refusal's or a fix's pattern against the command's signature: each name (not `_`) bound with its
    /// argument's kind; returns how many were bound (the caller pops them).
    fn bind_pattern(
        &mut self,
        action: &str,
        sig: &[SigArg],
        args: &[(Option<String>, String)],
        line: u32,
    ) -> usize {
        let mut pos = 0;
        let mut n = 0;
        for (label, v) in args {
            let slot = match label {
                Some(l) => sig
                    .iter()
                    .position(|s| s.label.as_deref() == Some(l.as_str())),
                None => {
                    pos += 1;
                    (pos <= sig.len()).then(|| pos - 1)
                }
            };
            let Some(j) = slot else {
                let what = label
                    .as_ref()
                    .map_or(format!("argument {pos}"), |l| format!("argument `{l}`"));
                self.check_err(
                    line,
                    21,
                    format!(
                        "`{action}` has no {what} (its signature: {})",
                        sig_text(sig)
                    ),
                );
                continue;
            };
            if v != "_" {
                let t = self.word_ty(&sig[j].kind);
                self.vars.push((v.clone(), t));
                n += 1;
            }
        }
        n
    }

    fn binder(&mut self, b: &Binder) {
        for p in &b.parts {
            let s = self.expr(&p.set);
            let t = if p.eq { s } else { Self::elem(&s) };
            self.vars.push((p.var.clone(), t));
            if let Some(f) = &p.filter {
                let ft = self.expr(f);
                self.want_bool(&ft, f.line(), "an `each` filter");
            }
        }
    }

    fn defs(&mut self, defs: &[Def]) {
        for d in defs {
            if d.params.is_empty() {
                let t = self.expr(&d.e);
                self.vars.push((d.name.clone(), t));
            } else {
                for p in &d.params {
                    self.vars.push((p.clone(), Ty::Unknown));
                }
                let t = self.expr(&d.e);
                for _ in &d.params {
                    self.vars.pop();
                }
                self.funcs.insert(d.name.clone(), t);
            }
        }
    }
}

/// A signature as written (`(probe, at: region)`).
fn sig_text(sig: &[SigArg]) -> String {
    format!(
        "({})",
        sig.iter()
            .map(|s| match &s.label {
                Some(l) => format!("{l}: {}", s.kind),
                None => s.kind.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Does `e` read only parameters and literals (so it can be read once at load)? A parameter is a path in a section the
/// binding declares (`bar.n`); anything else -- a call, a variable, a field -- reads the world and is refused in a
/// policy number.
fn params_literals_only(e: &Expr, b: &Binding) -> bool {
    match e {
        Expr::Num { .. } => true,
        Expr::Path { parts, .. } => parts.len() >= 2 && b.param_section(&parts[0]),
        Expr::Neg { e, .. } | Expr::Not { e, .. } => params_literals_only(e, b),
        Expr::Bin { l, r, .. } => params_literals_only(l, b) && params_literals_only(r, b),
        Expr::Cond { arms, .. } => arms.iter().all(|(v, c)| {
            params_literals_only(v, b) && c.as_ref().is_none_or(|c| params_literals_only(c, b))
        }),
        _ => false,
    }
}

/// Does an expression read `seen` anywhere (check 2)?
fn reads_seen(e: &Expr) -> bool {
    e.any(&|x| match x {
        Expr::Tier { tier, .. } => *tier == Tier::Seen,
        Expr::Path { .. } => x.is_word("seen"),
        _ => false,
    })
}

/// Is a draw without `once per` read in this expression (check 18)?
fn bare_draw(e: &Expr) -> bool {
    e.any(&|x| matches!(x, Expr::Special { kw, .. } if kw == "draw"))
}

/// Does the expression call one of `names` (checks 43, 49, 50)?
fn calls(e: &Expr, names: &[&str]) -> bool {
    e.any(&|x| matches!(x, Expr::Call { name, .. } if names.contains(&name.as_str())))
}

/// The checks of one form (see the module comment).
pub fn check_form(f: &Form, cx: &Ctx) -> Vec<Diag> {
    check_form_used(f, cx).0
}

/// The checks of one form and the core features it uses (category, name).
pub fn check_form_used(f: &Form, cx: &Ctx) -> (Vec<Diag>, BTreeSet<(String, String)>) {
    let (d, used, _) = check_form_full(f, cx);
    (d, used)
}

/// The rows of a form's shared response tables that the binding drops (a shared pattern's rows outside the binding's
/// subset): (table, row, line, why).
pub fn check_form_dropped(f: &Form, cx: &Ctx) -> Vec<(String, String, u32, String)> {
    check_form_full(f, cx).2
}

#[allow(clippy::type_complexity)]
fn check_form_full(
    f: &Form,
    cx: &Ctx,
) -> (
    Vec<Diag>,
    BTreeSet<(String, String)>,
    Vec<(String, String, u32, String)>,
) {
    let units_claim = f
        .clauses
        .iter()
        .any(|c| matches!(&c.c, C::Claims(cs) if cs.iter().any(|x| x.name == "units")));
    let form_prio = f.clauses.iter().find_map(|c| {
        if let C::Priority(p) = &c.c {
            Some(*p)
        } else {
            None
        }
    });
    let mut k = Ck {
        in_binding: f.kind.declares(),
        units_claim,
        form_prio,
        ..Ck::new(cx)
    };
    // Check 66: a form that adds, removes, sorts or clears queue entries claims none of the claims a queue replaces.
    if all_actions(f)
        .iter()
        .any(|a| matches!(a, Action::Queue { .. }))
    {
        for c in &f.clauses {
            if let C::Claims(cs) = &c.c {
                for x in cs {
                    if let Some((q, _)) =
                        cx.b.queues
                            .values()
                            .find(|(q, _)| q.replaces.as_deref() == Some(x.name.as_str()))
                    {
                        k.check_err(c.line, 66, format!("the form adds queue entries and claims `{}`, the claim the queue `{}` replaces: its entries need no claim", x.name, q.name));
                    }
                }
            }
        }
    }
    if let Some(d) = k.declaring_form(f) {
        return (d, k.used, k.dropped);
    }
    // A loop's own parameters, and those of the loop a form is placed in (`in L`).
    for (p, kd) in &f.typed {
        let t = k.word_ty(kd);
        k.vars.push((p.clone(), t));
    }
    for c in &f.clauses {
        if let C::In(l) = &c.c {
            if let Some(ps) = cx.loops.get(l) {
                for (p, kd) in ps {
                    let t = k.word_ty(kd);
                    k.vars.push((p.clone(), t));
                }
            }
        }
    }
    k.form_name(f);
    k.event(f);
    k.bind_names(f);
    // Check 69: a `do` item written for the case an earlier item does not cover, behind a `where` that can have no value.
    if matches!(f.kind, FormKind::Rule | FormKind::Goal) {
        for (line, msg) in dead_fallbacks(f, cx.b) {
            k.check_err(line, 69, msg);
        }
    }
    let mut has_hold = false;
    for c in &f.clauses {
        match &c.c {
            // `enabled by S`: S is a parameter (the switch, on above 0), never a condition or a literal.
            C::Enabled(e) => {
                if !matches!(e, Expr::Path { parts, .. } if parts.len() >= 2) {
                    k.check_err(c.line, 12, "`enabled by` names a parameter (`section.key`): the form's switch, on above 0".to_string(),
                    );
                } else {
                    let _ = k.expr(e);
                }
            }
            C::When(e) => {
                let t = k.expr(e);
                k.want_bool(&t, c.line, "`when`");
                if bare_draw(e) {
                    k.check_err(c.line, 18, "a draw read by `when` without `once per`");
                }
            }
            C::Do(a) => k.actions(a),
            C::Then(a) => {
                k.only_do_first_each(a, c.line, "`then`");
                k.actions(a)
            }
            C::Sequence(steps) => {
                for s in steps {
                    k.only_do_first_each(&s.actions, s.line, "a `sequence` step");
                    k.actions(&s.actions);
                    for h in &s.holds {
                        k.hold(h);
                    }
                }
            }
            C::Hold(h) => {
                has_hold = true;
                k.hold_clause(f, h, c.line);
            }
            C::Throttle(d, on) => {
                has_hold = true;
                k.want_time(d, "a throttle's period");
                for e in on {
                    k.expr(e);
                }
            }
            C::Claims(cs) => k.claims(cs),
            // Check 63: the table, its kind against the form's situation, the rows named.
            C::Takes { table, rows, .. } => k.takes_clause(f, table, rows, c.line),
            // The parts are the binding's `enum order_part`; `if C` (a goal's, a condition) qualifies its `start`.
            C::Critical(parts, cond) => k.critical_clause(f, parts, cond, c.line),
            C::Score(s) => k.score_clause(s, c.line),
            C::Wants(Wants::Some { alts, .. }) => k.wants_clause(f, alts, c.line),
            C::PriorityAs(x) => {
                // the instance's operation carries a priority (a kind with a `priority` field).
                let bound = f
                    .clauses
                    .iter()
                    .any(|c| matches!(&c.c, C::Each(b) if b.parts.iter().any(|p| &p.var == x)));
                match k.var(x).cloned() {
                    Some(Ty::Kind(kd)) if bound && cx.b.kinds.get(&kd).is_some_and(|d| d.fields.contains_key("priority")) => {}
                    Some(Ty::Kind(kd)) if bound => k.err(c.line, Class::Check, format!("`priority as {x}`: the kind `{kd}` carries no priority (a `priority` field in the binding)")),
                    _ => k.err(c.line, Class::Check, format!("`priority as {x}`: `{x}` is not an instance's `each` name (`priority as` takes the priority of the operation the instance checks)")),
                }
            }
            C::GiveBy(e, cond) | C::AssignBy(e, cond) => k.hand_out_clause(f, e, cond, c.line),
            C::Spawn {
                name,
                args,
                for_,
                budget,
                ..
            } => k.spawn_clause(name, args, for_, budget, c.line),
            C::Sub(subs) => {
                for (n, args) in subs {
                    for a in args {
                        k.expr(&a.e);
                    }
                    if let Some(ps) = cx.loops.get(n) {
                        if ps.len() != args.len() {
                            k.err(c.line, Class::Type, format!("the loop `{n}` takes {} arguments, given {} (a loop with parameters is called with them)", ps.len(), args.len()));
                        }
                    }
                }
            }
            C::Fix {
                action,
                args,
                filter,
                label,
                value,
            } => k.fix_clause(action, args, filter, label, value, c.line),
            C::Min(Some(e))
            | C::Max(e)
            | C::Pick(e)
            | C::SwitchMargin(e)
            | C::Inertia(e)
            | C::DepthMax(e)
            | C::Gain(e)
            | C::Threatens(e) => {
                let t = k.expr(e);
                k.want_num(&t, c.line, "this clause's value");
                if matches!(c.c, C::SwitchMargin(_) | C::Inertia(_)) {
                    has_hold = true;
                }
            }
            // `within` counts thinks (`within 1 thinks`) or takes a time.
            C::Within(d) => k.want_time_or_thinks(d, "`within`"),
            C::Refuse {
                action,
                args,
                filter,
            } => k.refuse_clause(action, args, filter, c.line),
            C::Cycle(d) => k.want_time(d, "a cycle"),
            // Check 70: a spend policy names a resource of the binding, once; a threshold is a quantity of the resource's
            // stock, a `when` trigger a condition, its duration a time, its reserve a condition.
            C::Spend {
                resource,
                trigger,
                dur,
                unless,
            } => k.spend_clause(f, c, resource, trigger, dur, unless),
            C::Block(_, items) => k.block_clause(f, items),
            // A root goal's condition is a scope word (a mode of the binding, or `any`: the goal is the root's where
            // the word holds), or a condition.
            C::Goals(items) => {
                for (_, e) in items {
                    match e {
                        Expr::Path { parts, unit: None, .. } if parts.len() == 1 && (parts[0] == "any" || cx.b.has("mode", &parts[0])) => {}
                        Expr::Path { parts, unit: None, .. } if parts.len() == 1 && k.var(&parts[0]).is_none() => {
                            k.err(c.line, Class::Name, format!("the scope `{}` is not declared by the binding (`mode ...`): a root goal's condition is a scope word or a condition", parts[0]))
                        }
                        e => {
                            let t = k.expr(e);
                            k.want_bool(&t, c.line, "a root goal's condition");
                        }
                    }
                }
            }
            // `wakes on e, ...`: declared events (the binding's or the core's).
            C::Wakes(evs) => k.wakes_clause(evs, c.line),
            C::Temporal {
                cond, within, then, ..
            } => {
                k.expr(cond);
                if let Some(d) = within {
                    k.want_time(d, "a property's `within`");
                }
                if let Some(t) = then {
                    k.expr(t);
                }
            }
            // `leaves when C` is checked with the tactic's parameter (pushed above) and `U: own_unit`; C must be a
            // truth value.
            C::Leaves(e) => {
                k.vars.push(("U".into(), Ty::Kind("own_unit".into())));
                let t = k.expr(e);
                k.vars.pop();
                k.truth(&t, c.line, "leaves when");
            }
            // `ends stop if C`: as `leaves when` (the parameter and `U: own_unit`).
            C::EndsStop(Some(e)) => {
                k.vars.push(("U".into(), Ty::Kind("own_unit".into())));
                let t = k.expr(e);
                k.vars.pop();
                k.truth(&t, c.line, "ends stop if");
            }
            // `lends` is a plain number, read once at load: parameters and literals only.
            C::Lends(e, _) => k.lends_clause(e, c.line),
            // `pace` is a plain number.
            C::Pace(e) => {
                let t = k.expr(e);
                if !Ck::plain_number(&t) {
                    k.err(
                        c.line,
                        Class::Type,
                        "`pace` takes a plain number (new members a think)".to_string(),
                    );
                }
            }
            // `together R [at E] [share S]`: R a distance, E a point, S a plain number.
            C::TogetherAt {
                r,
                at,
                share,
                until,
            } => k.together_clause(r, at, share, until, c.line),
            // `hands to T(K)`: T a tactic, K of T's key type (the tactic's own parameter in scope, as `leaves when` is
            // checked).
            C::Hands { to, key, .. } => k.hands_clause(to, key, c.line),
            // `yields [only] to ..., T(X), ... when C`: each `T(X)` a tactic with a key, one key type for all of them;
            // C a truth value read with the tactic's parameters, `U: own_unit` (the member) and X (the taker's key).
            // Each group of names before a `when` is checked on its own, with its own key name and type.
            C::TaskYields { when: Some(w0), .. } => k.yields_clause(w0),
            // `soft except L, ...`: loops; `soft until C`: a truth value read with the tactic's parameters (no `U`), as
            // `together ... until`.
            C::SoftExcept(names) => {
                for n in names {
                    if !cx.loops.contains_key(n) {
                        k.err(
                            c.line,
                            Class::Name,
                            format!("`soft except {n}`: `{n}` is no loop"),
                        );
                    }
                }
            }
            C::SoftUntil(e) => {
                let t = k.expr(e);
                k.truth(&t, c.line, "soft ... until");
            }
            // `min until C`: a truth value (the roles' names in scope, as a want's `until`); only on a tactic's
            // allocation (its task goal carries the clause, unchecked again).
            C::MinUntil(e) if f.kind == FormKind::Tactic => {
                let t = k.expr(e);
                k.want_bool(&t, c.line, "`min until`");
            }
            _ => {}
        }
    }
    k.whole_form(f, has_hold);
    k.out.sort_by_key(|d| (d.line, d.sev, d.class));
    (k.out, k.used, k.dropped)
}

impl Ck<'_> {
    /// `critical`: parts of the binding's `enum order_part`; `if C` qualifies a goal's `start`.
    fn critical_clause(&mut self, f: &Form, parts: &[String], cond: &Option<Expr>, line: u32) {
        let cx = self.cx;
        let known = cx.b.enums.get("order_part");
        for p in parts {
            if !known.is_some_and(|v| v.contains(p)) {
                self.err(line, Class::Name, format!("`critical {p}`: the binding's `enum order_part` has no `{p}` (the parts of a form's orders it may mark critical)"));
            }
        }
        if let Some(x) = cond {
            let t = self.expr(x);
            self.want_bool(&t, line, "a `critical`'s `if`");
            if f.kind != FormKind::Goal {
                self.err(line, Class::Check, "`critical ... if C` needs a goal's instance (only a goal's `start` may be qualified)");
            } else if !parts.iter().any(|p| p == "start") {
                self.err(
                    line,
                    Class::Check,
                    "`critical ... if C` qualifies the `start`: name it",
                );
            }
        }
    }
}

impl Ck<'_> {
    /// A form that declares (binding, define, query, role, a shared pattern's band sets and tables) gets its own
    /// checks only; None for every other form.
    fn declaring_form(&mut self, f: &Form) -> Option<Vec<Diag>> {
        match f.kind {
            FormKind::Binding => Some(check_binding(f, self)),
            FormKind::Define => Some(check_define(f, self)),
            FormKind::Query => Some(queries::check_query(f, self)),
            FormKind::Role => Some(check_role(f, self)),
            // A shared pattern's band sets, tables and policies, filtered per binding.
            FormKind::Pattern if f.clauses.iter().any(|c| matches!(c.c, C::Decl(_))) => {
                self.in_binding = true;
                for c in &f.clauses {
                    if let C::Decl(d) = &c.c {
                        self.tables_decl(d, c.line, true);
                    }
                }
                self.out.sort_by_key(|d| (d.line, d.sev, d.class));
                Some(std::mem::take(&mut self.out))
            }
            _ => None,
        }
    }

    /// A decision form's name means one thing: not a query, fact, define or other name of the binding.
    fn form_name(&mut self, f: &Form) {
        let cx = self.cx;
        if matches!(
            f.kind,
            FormKind::Rule | FormKind::Goal | FormKind::Reaction | FormKind::Constraint
        ) {
            let head = f.name.split('.').next().unwrap_or(&f.name);
            let b = cx.b;
            let taken = |n: &str| -> Option<&'static str> {
                if b.queries.contains_key(n) {
                    Some("query")
                } else if b.facts.contains_key(n) {
                    Some("fact")
                } else if b.defines.contains_key(n) {
                    Some("define")
                } else if b.mechanics.contains_key(n) {
                    Some("mechanic")
                } else {
                    ["role", "claim", "command", "event"]
                        .into_iter()
                        .find(|w| b.has(w, n))
                }
            };
            for n in [head, f.name.as_str()] {
                if let Some(what) = taken(n) {
                    self.err(f.line, Class::Name, format!("the form's name `{n}` is a {what} of the binding too: one name means one thing"));
                    break;
                }
            }
            if f.kind == FormKind::Reaction
                && all_actions(f)
                    .iter()
                    .any(|a| matches!(a, Action::Mark { fact, .. } if *fact == f.name))
            {
                self.err(
                    f.line,
                    Class::Name,
                    format!("the reaction's name `{}` is the fact it marks", f.name),
                );
            }
        }
    }

    /// A reaction's event: declared, its arguments and its place bound by the signature.
    fn event(&mut self, f: &Form) {
        let cx = self.cx;
        if let Some((ev, args, at)) = &f.event {
            let sig = match cx.b.events.get(ev) {
                Some(Some(s)) => Some(EventSig::of(s)),
                _ => cx.events.get(ev).cloned(),
            };
            if sig.is_none() && !CORE_EVENTS.contains(&ev.as_str()) && !cx.b.has("event", ev) {
                self.err(
                    f.line,
                    Class::Name,
                    format!("the event `{ev}` is not declared by the binding"),
                );
            } else if sig.is_none() {
                self.check_warn(f.line, 47, format!("the event `{ev}` has no signature in the binding (`event {ev}(kinds);`): its arguments are unchecked"));
            }
            for (i, a) in args.iter().enumerate() {
                let t = sig
                    .as_ref()
                    .and_then(|s| s.args.get(i))
                    .map_or(Ty::Unknown, |w| self.word_ty(w));
                match &a.e {
                    Expr::Path { parts, .. } if parts.len() == 1 => {
                        self.vars.push((parts[0].clone(), t))
                    }
                    e => {
                        self.expr(e);
                    }
                }
            }
            if let Some(sig) = &sig {
                if sig.args.len() != args.len() {
                    self.err(
                        f.line,
                        Class::Type,
                        format!(
                            "the event `{ev}` has {} arguments, given {}",
                            sig.args.len(),
                            args.len()
                        ),
                    );
                }
            }
            if let Some(at) = at {
                let t = sig
                    .as_ref()
                    .and_then(|s| s.at.clone())
                    .map_or(Ty::Unknown, |w| self.word_ty(&w));
                match at {
                    Expr::Path { parts, .. }
                        if parts.len() == 1 && self.var(&parts[0]).is_none() =>
                    {
                        self.vars.push((parts[0].clone(), t))
                    }
                    e => {
                        self.expr(e);
                    }
                }
            }
        }
    }

    /// The clauses that come first: the scope words, a goal's granted units, the binders and the definitions (they
    /// bind names the other clauses read).
    fn bind_names(&mut self, f: &Form) {
        let cx = self.cx;
        for c in &f.clauses {
            if let C::Scope(names) = &c.c {
                for n in names {
                    if n != "any" && !cx.b.has("mode", n) {
                        self.err(
                            c.line,
                            Class::Name,
                            format!("the scope `{n}` is not declared by the binding (`mode ...`)"),
                        );
                    }
                }
            }
        }
        // A goal's granted units: `group`, and each wanted role's name (`do probe(group, R)`, `watch(post, ...)`). A
        // tactic's allocation reads them the same way.
        if matches!(f.kind, FormKind::Goal | FormKind::Tactic) {
            self.vars.push(("group".into(), Ty::Kind("group".into())));
            if let Some(C::Wants(Wants::Some { alts, .. })) = f
                .clauses
                .iter()
                .map(|c| &c.c)
                .find(|c| matches!(c, C::Wants(_)))
            {
                for w in alts {
                    self.vars.push((w.role.clone(), Ty::Kind("group".into())));
                }
            }
        }
        // Binders and definitions first (they bind names the other clauses read).
        for c in &f.clauses {
            if let C::Each(b) = &c.c {
                self.binder(b);
            }
        }
        for c in &f.clauses {
            if let C::Where(d) = &c.c {
                for x in d {
                    if cx.b.defines.contains_key(&x.name) {
                        self.check_warn(
                            x.line,
                            47,
                            format!("`{}` shadows the define of that name", x.name),
                        );
                    }
                }
                self.defs(d);
            }
        }
    }

    /// A hold clause (hysteresis, cooldown, an end).
    fn hold_clause(&mut self, f: &Form, h: &Hold, line: u32) {
        // `cooldown ... from start` on a rule or a goal: only a started tactic's instances have a start (on a
        // tactic not spawned `for started`, the checks across forms refuse the `cooldown` already).
        if matches!(f.kind, FormKind::Rule | FormKind::Goal)
            && matches!(h, Hold::Cooldown(_, _, true))
        {
            self.err(
                        line,
                        Class::Check,
                        format!(
                            "`cooldown ... from start` on {}: only a started tactic's instances have a start (`spawn tactic ... for started`)",
                            f.name
                        ),
                    );
        }
        self.hold(h);
    }

    /// A score: a number, or the considerations with their curves.
    fn score_clause(&mut self, s: &Score, line: u32) {
        match s {
            Score::Plain(e) => {
                let t = self.expr(e);
                self.want_num(&t, line, "a score");
                if bare_draw(e) {
                    self.check_err(line, 18, "a draw read by `score` without `once per`");
                }
            }
            Score::Considered { weight, items } => {
                if let Some(w) = weight {
                    self.expr(w);
                }
                for (_, e, p) in items {
                    self.expr(e);
                    self.param(p, &None, line);
                }
            }
        }
    }

    /// `wants`: the tags, roles, mobility classes, unit kinds and counts of its alternatives.
    fn wants_clause(&mut self, f: &Form, alts: &[Want], line: u32) {
        let cx = self.cx;
        // `as: TAG`: a tactic's, one tag, an enum value of the binding
        let tags: BTreeSet<&String> = alts.iter().filter_map(|w| w.tag.as_ref()).collect();
        for w in alts {
            let Some(t) = &w.tag else { continue };
            if f.kind != FormKind::Tactic {
                self.err(
                    w.line,
                    Class::Check,
                    format!("`as: {t}` in a want: only a tactic's allocation tags its members"),
                );
            } else if !cx.b.enums.values().any(|vs| vs.contains(t)) {
                self.err(
                    w.line,
                    Class::Name,
                    format!("`as: {t}` in a want: `{t}` is no enum value of the binding (a tag)"),
                );
            }
        }
        if tags.len() > 1 || (!tags.is_empty() && alts.iter().any(|w| w.tag.is_none())) {
            self.err(
                line,
                Class::Check,
                "a tactic's wants tag their members alike: one `as:` on every alternative, or none"
                    .to_string(),
            );
        }
        for w in alts {
            if !CORE_ROLES.contains(&w.role.as_str()) && !cx.b.has("role", &w.role) {
                self.err(
                    w.line,
                    Class::Name,
                    format!("the role `{}` is not declared by the binding", w.role),
                );
            }
            if let Some(m) = &w.mobility {
                if !cx.b.has("mobility", m) {
                    self.err(
                        w.line,
                        Class::Name,
                        format!("the mobility class `{m}` is not declared by the binding"),
                    );
                }
            }
            for (q, kind) in &w.parts {
                let t = self.expr(q);
                self.want_num(&t, w.line, "a want's count");
                if !cx.b.kinds.contains_key(kind) {
                    self.err(w.line, Class::Name, format!("the unit kind `{kind}` is not declared by the binding (`kind {kind}: asset`)"));
                }
            }
            if let Some((c2, _)) = &w.until {
                let t = self.expr(c2);
                self.want_bool(&t, w.line, "a want's `until`");
            }
            // Check 47: a want of a role whose `role` form lets none of the wanted kinds hold it (dead).
            if let Some(r) = cx.b.roles.get(&w.role) {
                let kinds: Vec<&String> = w
                    .parts
                    .iter()
                    .map(|p| &p.1)
                    .chain(w.until.iter().flat_map(|u| u.1.iter()))
                    .filter(|x| *x != "any")
                    .collect();
                let fills = |kd: &String| {
                    r.fill
                        .iter()
                        .any(|alt| alt.iter().any(|x| x == "any" || x == kd))
                };
                if !kinds.is_empty() && !kinds.iter().any(|kd| fills(kd)) {
                    self.check_warn(w.line, 47, format!("the role `{}` takes none of the wanted kinds (its fill: {}): the want is dead", w.role, r.fill.iter().map(|a| a.join(", ")).collect::<Vec<_>>().join(" | ")));
                }
            }
        }
    }

    /// `give by` and `assign by`: the hand-out's order over the unit `U`, and its condition.
    fn hand_out_clause(&mut self, f: &Form, e: &Expr, cond: &Option<Expr>, line: u32) {
        let cx = self.cx;
        // `U` is the unit being handed out: of the wanted kind where every want names the same
        // kind of the binding (`wants main_group: 3 own_unit`: `pos(U)` reads an `own_unit`), else a `unit`.
        let wanted: BTreeSet<&String> = f
            .clauses
            .iter()
            .filter_map(|c| match &c.c {
                C::Wants(Wants::Some { alts, .. }) => Some(alts),
                _ => None,
            })
            .flatten()
            .flat_map(|w| {
                w.parts
                    .iter()
                    .map(|p| &p.1)
                    .chain(w.until.iter().flat_map(|u| u.1.iter()))
            })
            .collect();
        let u = match wanted.iter().next() {
            Some(kd) if wanted.len() == 1 && cx.b.kinds.contains_key(*kd) => (*kd).clone(),
            _ => "unit".to_string(),
        };
        self.vars.push(("U".into(), Ty::Kind(u)));
        let t = self.expr(e);
        self.want_num(&t, line, "a hand-out order");
        if let Some(x) = cond {
            let ct = self.expr(x);
            self.want_bool(&ct, line, "a hand-out's `if`");
        }
        self.vars.pop();
    }

    /// `spawn`: the arguments, `for` and the budget; a loop takes as many arguments as it has parameters.
    fn spawn_clause(
        &mut self,
        name: &str,
        args: &[Arg],
        for_: &Option<Expr>,
        budget: &[(String, Expr)],
        line: u32,
    ) {
        let cx = self.cx;
        for a in args {
            self.expr(&a.e);
        }
        // (`for started` is a word of the spawn line, no expression.)
        let started = for_.as_ref().is_some_and(|e| e.is_word("started"));
        let ft = for_.as_ref().filter(|_| !started).map(|e| self.expr(e));
        for (_, e) in budget {
            self.expr(e);
        }
        if let Some(ps) = cx.loops.get(name) {
            if !args.is_empty() && args.len() != ps.len() {
                self.err(
                    line,
                    Class::Type,
                    format!(
                        "the loop `{name}` takes {} arguments, given {}",
                        ps.len(),
                        args.len()
                    ),
                );
            } else if args.is_empty() && ps.len() > 1 {
                self.err(line, Class::Type, format!("the loop `{name}` takes {} arguments: spawn it with them (a loop with parameters)", ps.len()));
            } else if args.is_empty() && ps.len() == 1 {
                // `spawn K L for S`: one instance per element of S, keyed by it.
                let want = self.word_ty(&ps[0].1);
                if let (Some(Ty::Set(el)), Ty::Kind(w)) = (&ft, &want) {
                    if let Ty::Kind(g) = &**el {
                        if !self.kind_fits(w, g) {
                            self.err(
                                line,
                                Class::Type,
                                format!(
                                    "`spawn ... {name} for` a set of {g}: its parameter is {}",
                                    want.text()
                                ),
                            );
                        }
                    }
                }
            }
        }
    }

    /// `fix`: one argument of a declared command takes a value of its domain; who acts and where stay.
    fn fix_clause(
        &mut self,
        action: &str,
        args: &[(Option<String>, String)],
        filter: &Option<Expr>,
        label: &str,
        value: &Expr,
        line: u32,
    ) {
        let cx = self.cx;
        // A constraint sets one argument of a declared command; it never adds, removes or retargets one.
        let sig = cx.b.commands.get(action).cloned().flatten();
        let Some(sig) = sig else {
            let why = if self.is_action(action) {
                "a command declared with its signature"
            } else {
                "a declared command: a fix never adds an action (check 7)"
            };
            self.check_err(
                line,
                47,
                format!("`fix {action}(...)`: a fix changes an argument of {why}"),
            );
            return;
        };
        let n = self.bind_pattern(action, &sig, args, line);
        if let Some(x) = filter {
            let t = self.expr(x);
            self.want_bool(&t, line, "a fix's `where`");
        }
        match sig.iter().position(|s| s.label.as_deref() == Some(label)) {
                    None => self.check_err(line, 47, format!("`fix ... to {label}:`: `{action}` has no argument `{label}` (its signature: {})", sig_text(&sig))),
                    Some(0) => self.check_err(line, 47, format!("`fix ... to {label}:` would retarget `{action}`: a fix never changes who acts (check 7)")),
                    Some(j) => {
                        let want = self.word_ty(&sig[j].kind);
                        if matches!(want, Ty::Kind(ref w) if matches!(w.as_str(), "position" | "region" | "route" | "structure" | "group" | "place")) {
                            self.check_err(line, 47, format!("`fix ... to {label}:` would retarget `{action}`: a fix never changes where it acts (check 7)"));
                        }
                        let got = self.expr(value);
                        match (&want, &got) {
                            (Ty::Num(_), Ty::Num(_)) => {
                                self.same_dim(&want, &got, line, &format!("the fixed `{label}`"));
                            }
                            (_, Ty::Unknown) | (Ty::Unknown, _) => {}
                            (Ty::Kind(a), Ty::Kind(b)) if a == b || self.kind_fits(a, b) || b == "kind" => {}
                            _ => self.check_err(line, 47, format!("`fix ... to {label}:` {}: outside the argument's domain ({})", got.text(), want.text())),
                        }
                    }
                }
        for _ in 0..n {
            self.vars.pop();
        }
    }

    /// `refuse`: a declared action, its arguments bound for the refusal's condition.
    fn refuse_clause(
        &mut self,
        action: &str,
        args: &[(Option<String>, String)],
        filter: &Option<Expr>,
        line: u32,
    ) {
        let cx = self.cx;
        if !self.is_action(action) {
            self.check_err(
                line,
                21,
                format!("a refusal of `{action}`, no action the binding declares"),
            );
        }
        // the refused action's arguments are bound, by the command's signature.
        let n = match cx.b.commands.get(action) {
            Some(Some(sig)) => {
                let sig = sig.clone();
                self.bind_pattern(action, &sig, args, line)
            }
            Some(None) if args.iter().any(|a| a.1 != "_") => {
                self.check_err(line, 21, format!("the refusal binds `{action}`'s arguments, but the binding declares `{action}` without its signature (declare it `command {action}(...)`)"));
                0
            }
            _ => {
                for (_, v) in args {
                    if v != "_" {
                        self.vars.push((v.clone(), Ty::Unknown));
                    }
                }
                args.iter().filter(|a| a.1 != "_").count()
            }
        };
        if let Some(x) = filter {
            let t = self.expr(x);
            self.want_bool(&t, line, "a refusal's `where`");
        }
        for _ in 0..n {
            self.vars.pop();
        }
    }

    /// `spend` (check 70): a resource of the binding, once; its threshold or trigger, duration and reserve.
    fn spend_clause(
        &mut self,
        f: &Form,
        c: &Clause,
        resource: &str,
        trigger: &SpendTrigger,
        dur: &Option<Expr>,
        unless: &Option<Expr>,
    ) {
        let cx = self.cx;
        let at = cx.b.resources.iter().find(|r| r.name == *resource);
        if at.is_none() {
            let known: Vec<&str> = cx.b.resources.iter().map(|r| r.name.as_str()).collect();
            self.check_err(c.line, 70, format!("`spend {resource}`: the binding declares no resource `{resource}` (its resources: {}; `resource {resource}: renewable stock q;`)", if known.is_empty() { "none".to_string() } else { known.join(", ") }));
        }
        let twice = f
            .clauses
            .iter()
            .take_while(|x| !std::ptr::eq(*x, c))
            .any(|x| matches!(&x.c, C::Spend { resource: r, .. } if r == resource));
        if twice {
            self.check_err(
                c.line,
                70,
                format!("`spend {resource}` written twice: a resource has one spend policy"),
            );
        }
        let t = match trigger {
            SpendTrigger::Above(e) => {
                let t = self.expr(e);
                self.want_num(&t, c.line, "a spend threshold");
                Some(t)
            }
            SpendTrigger::When(e) => {
                let t = self.expr(e);
                self.want_bool(&t, c.line, "a spend policy's `when` (its trigger)");
                None
            }
        };
        if let (Some(t), Some(super::binding::Resource { stock: q, .. })) = (t, at) {
            let word =
                cx.b.queries
                    .get(q)
                    .and_then(|s| s.ty.as_ref())
                    .map(super::binding::qtype_word);
            let stock = word.as_ref().map(|w| self.word_ty(w));
            if let (Some(Ty::Num(Some(want))), Ty::Num(Some(got))) = (&stock, &t) {
                if want != got {
                    self.check_err(c.line, 70, format!("`spend {resource} above ...`: the threshold is {}, the stock of `{resource}` (`{q}`) is {}", got.text(), word.as_deref().unwrap_or("?")));
                }
            }
        }
        if let Some(d) = dur {
            self.want_time(d, "a spend's duration");
        }
        if let Some(x) = unless {
            let t = self.expr(x);
            self.want_bool(&t, c.line, "a spend's `unless` (the reserve)");
        }
    }

    /// A loop block's items: their definitions, expressions, actions and claims.
    fn block_clause(&mut self, f: &Form, items: &[LoopItem]) {
        for it in items {
            match it {
                LoopItem::Def(d) => self.defs(std::slice::from_ref(d)),
                LoopItem::Memory { exprs, .. } => {
                    for e in exprs {
                        self.expr(e);
                    }
                }
                LoopItem::Attend {
                    at,
                    value,
                    urgency,
                    when,
                    ..
                } => {
                    self.expr(at);
                    for e in [value, urgency].into_iter().flatten() {
                        self.expr(e);
                    }
                    self.expr(when);
                }
                LoopItem::Plan(p) | LoopItem::Change(_, p, _) => {
                    for a in &p.args {
                        self.expr(&a.e);
                    }
                    self.expr(&p.gain);
                    if let Some(w) = &p.when {
                        self.expr(w);
                    }
                    self.claims(&p.claims);
                }
                LoopItem::Expect(x) => {
                    self.expr(&x.cond);
                }
                LoopItem::Transition(a) => self.action(a),
                LoopItem::Continue(e, _) => {
                    self.expr(e);
                }
                LoopItem::Abort(r, _) | LoopItem::Propose(r, _, _) => {
                    if let Reason::When(e) = r {
                        self.expr(e);
                    }
                }
                LoopItem::Record { .. } => {}
            }
            // The record, Assess's margins, proposals, escalations and reports.
            self.assess_item(f, it);
        }
        // (Check 9, an assess with no criteria, is the loop set's: a loop spawned by another ends with
        // it, the root with its player; `tree::check_set`.)
    }

    /// `wakes on`: events of the binding or the core.
    fn wakes_clause(&mut self, evs: &[String], line: u32) {
        let cx = self.cx;
        for ev in evs {
            if !CORE_EVENTS.contains(&ev.as_str())
                && !cx.b.has("event", ev)
                && !cx.b.events.contains_key(ev)
            {
                self.err(
                    line,
                    Class::Name,
                    format!("`wakes on {ev}`: the event `{ev}` is not declared by the binding"),
                );
            }
        }
    }

    /// `lends`: a plain number of parameters and literals.
    fn lends_clause(&mut self, e: &Expr, line: u32) {
        let cx = self.cx;
        let t = self.expr(e);
        if !Ck::plain_number(&t) {
            self.err(
                        line,
                        Class::Type,
                        "`lends` takes a plain number (a count, or with `share` a share of the group's value)"
                            .to_string(),
                    );
        } else if !params_literals_only(e, cx.b) {
            self.err(
                        line,
                        Class::Check,
                        "a policy's number is read once at load: `lends` reads parameters and literals only"
                            .to_string(),
                    );
        }
    }

    /// `together`: the radius a distance, the point, the share a number, the end.
    fn together_clause(
        &mut self,
        r: &Expr,
        at: &Option<Expr>,
        share: &Option<Expr>,
        until: &Option<Expr>,
        line: u32,
    ) {
        let rt = self.expr(r);
        let distance = matches!(&rt, Ty::Num(None) | Ty::Unknown)
            || matches!(&rt, Ty::Num(Some(d)) if *d == Dim::none() || *d == Dim::of("distance"));
        if !distance {
            self.err(
                line,
                Class::Type,
                format!("`together`'s radius is a distance, given {}", rt.text()),
            );
        }
        if let Some(e) = at {
            let t = self.expr(e);
            let point = matches!(&t, Ty::Unknown)
                || matches!(&t, Ty::Kind(g) if self.kind_fits("point", g));
            if !point {
                self.err(
                    line,
                    Class::Type,
                    format!("`together ... at` takes a point, given {}", t.text()),
                );
            }
        }
        if let Some(e) = share {
            let t = self.expr(e);
            if !Ck::plain_number(&t) {
                self.err(
                    line,
                    Class::Type,
                    "`together ... share` takes a plain number".to_string(),
                );
            }
        }
        // `until C`: a truth value (the tactic's parameter in scope, no `U`).
        if let Some(e) = until {
            let t = self.expr(e);
            self.truth(&t, line, "together ... until");
        }
    }

    /// `hands to T(K)`: T a tactic, K of its key type.
    fn hands_clause(&mut self, to: &str, key: &Expr, line: u32) {
        let cx = self.cx;
        let got = self.expr(key);
        let target = cx
            .all
            .iter()
            .find(|x| x.name == to && x.kind == FormKind::Tactic);
        let params = target.map(|t| t.typed.as_slice());
        self.key_fits("hands to", to, params, &got, line);
    }

    /// `yields ... when`: the named tactics have keys of one type; the condition reads the member and the taker.
    fn yields_clause(&mut self, w0: &YieldWhen) {
        let cx = self.cx;
        for w in w0.groups() {
            self.subset_feature("clauses", "yields_when", w.line);
            let mut key_ty: Option<Ty> = None;
            for n in &w.names {
                match cx.loops.get(n).cloned() {
                        Some(ps) if ps.len() == 1 => {
                            let t = self.word_ty(&ps[0].1);
                            match &key_ty {
                                Some(kt) if !self.ty_fits(kt, &t) || !self.ty_fits(&t, kt) => self.err(
                                    w.line,
                                    Class::Type,
                                    format!("`yields ... {n}({}) when`: the named tactics' keys differ ({} and {})", w.var, kt.text(), t.text()),
                                ),
                                Some(_) => {}
                                None => key_ty = Some(t),
                            }
                        }
                        Some(_) => self.err(w.line, Class::Check, format!("`yields ... {n}({}) when`: {n} has no key (it is no loop per element)", w.var)),
                        None => self.err(w.line, Class::Name, format!("`yields ... {n}({}) when`: `{n}` is no loop with a key (a rule or a goal is named without one)", w.var)),
                    }
            }
            self.vars.push(("U".into(), Ty::Kind("own_unit".into())));
            self.vars
                .push((w.var.clone(), key_ty.unwrap_or(Ty::Unknown)));
            let t = self.expr(&w.cond);
            self.vars.pop();
            self.vars.pop();
            self.truth(&t, w.line, "yields ... when");
        }
    }

    /// What is asked of the whole form, after its clauses: the ladder, the subset, the preconditions, the choice
    /// points and the warnings that need several clauses.
    fn whole_form(&mut self, f: &Form, has_hold: bool) {
        let cx = self.cx;
        // The ladder and its caps; the clauses, the loop blocks' items and plan verbs against the binding's subset; the
        // movement patterns' preconditions.
        if let Some(rs) = f.find(|c| if let C::Ladder(r) = c { Some(r) } else { None }) {
            self.ladder(f, rs);
        }
        self.clause_features(f);
        for c in &f.clauses {
            if let C::Block(_, items) = &c.c {
                for i in items {
                    if let LoopItem::Plan(p) | LoopItem::Change(_, p, _) = i {
                        self.core_action(&p.verb, &p.args, p.line);
                    }
                }
            }
        }
        self.pattern_preconditions(f);
        // Check 63: a choice point over a table, its kind against the form's situation.
        for a in all_actions(f) {
            if let Action::Choose {
                from: Some(t),
                line,
                ..
            } = a
            {
                if let Some((d, _, _)) = cx.b.tables.get(t) {
                    let kind = d.kind.clone();
                    self.use_kind(f, &kind, &format!("`choose ... from {t}`"), *line);
                }
            }
        }
        // Check 2: a trigger reading `seen` with no hold; a `pick` without a margin.
        if matches!(f.kind, FormKind::Rule | FormKind::Goal) {
            let seen = f
                .clauses
                .iter()
                .any(|c| matches!(&c.c, C::When(e) if reads_seen(e)));
            if seen && !has_hold {
                self.check_warn(f.line, 2, "the trigger reads `seen` and the form has no hold: its claim can switch every think");
            }
            let pick = f.clauses.iter().any(|c| matches!(c.c, C::Pick(_)));
            let margin = f
                .clauses
                .iter()
                .any(|c| matches!(c.c, C::SwitchMargin(_) | C::Inertia(_)));
            if pick && !margin {
                self.check_warn(f.line, 2, "`pick` without `switch margin` or `inertia`");
            }
        }
        // `start` is an action of a rule or a goal, never of a reaction (reactions run in observe, outside the loops).
        if f.kind == FormKind::Reaction {
            for a in all_actions(f) {
                if let Action::Start { line, .. } = a {
                    self.err(
                        *line,
                        Class::Check,
                        "`start` is an action of a rule or a goal".to_string(),
                    );
                }
            }
        }
        // Check 17: a reaction that acts below the binding's acting priority.
        if f.kind == FormKind::Reaction {
            let acts = f
                .clauses
                .iter()
                .any(|c| matches!(&c.c, C::Do(a) if a.items.iter().any(|g| !g.action.rescores())));
            if acts && f.priority().is_some_and(|p| p > cx.acting_max) {
                self.check_err(f.line, 17, format!("a reaction that acts at P{}: in this binding only P0-P{} reactions act, the others re-score (`mark`, `raise`)", f.priority().unwrap_or(0), cx.acting_max));
            }
        }
        // Check 47: two `fix` lines on one argument of one action.
        let fixes: Vec<(&String, &String, u32)> = f
            .clauses
            .iter()
            .filter_map(|c| {
                if let C::Fix { action, label, .. } = &c.c {
                    Some((action, label, c.line))
                } else {
                    None
                }
            })
            .collect();
        for (i, (a, l, line)) in fixes.iter().enumerate() {
            if fixes[..i].iter().any(|(b, m, _)| a == b && l == m) {
                self.check_warn(*line, 47, format!("a second `fix` of `{a}`'s `{l}`: the higher priority wins, then document order"));
            }
        }
        let exprs = all_exprs(f);
        let acts = all_actions(f);
        // Check 43: a `use` with no `ready` in its form's conditions and no `else` (the game refuses an unready use).
        let uses = acts
            .iter()
            .any(|a| matches!(a, Action::Call { name, .. } if name == "use"));
        let has_else = all_action_lists(f).iter().any(|a| a.otherwise.is_some());
        if uses && !has_else && !exprs.iter().any(|e| calls(e, &["ready"])) {
            self.check_warn(f.line, 43, "a `use` with no `ready` in the form's conditions and no `else`: the game refuses a use that is not ready");
        }
        // Check 49: a want bounded by `left(E)` in a goal with no end on E's removal.
        if f.kind == FormKind::Goal {
            let left_want = f.clauses.iter().any(|c| matches!(&c.c, C::Wants(Wants::Some { alts, .. }) if alts.iter().any(|w| w.until.as_ref().is_some_and(|u| calls(&u.0, &["left"])))));
            let ends = f.clauses.iter().any(|c| {
                matches!(
                    &c.c,
                    C::Hold(Hold::Until(_) | Hold::While(_) | Hold::UntilClear(_))
                )
            });
            if left_want && !ends {
                self.check_warn(f.line, 49, "a want bounded by `left(E)` in a goal with no end on E's removal: the instance outlives its target");
            }
        }
        // Check 50 (a warning): a form that engages a place where the defender's multiplier counts, with no
        // gate on `arriving_value` or `breaks` (a possible piecemeal feed).
        if matches!(f.kind, FormKind::Rule | FormKind::Goal) {
            let engages = acts.iter().any(|a| matches!(a, Action::Call { name, .. } if name == "engage")) || f.clauses.iter().any(|c| matches!(&c.c, C::Block(_, items) if items.iter().any(|i| matches!(i, LoopItem::Plan(p) if p.verb == "engage"))));
            let defended = exprs
                .iter()
                .any(|e| calls(e, &["defender_multiplier", "required_force", "ratio_bar"]));
            let gated = exprs
                .iter()
                .any(|e| calls(e, &["arriving_value", "breaks"]));
            if engages && defended && !gated {
                self.check_warn(f.line, 50, "it engages a defended place with no gate on `arriving_value` or `breaks`: a possible piecemeal feed");
            }
        }
    }
}

/// Every action list of a form (do, then, sequence steps, choices).
fn all_action_lists(f: &Form) -> Vec<&Actions> {
    let mut v = Vec::new();
    for c in &f.clauses {
        match &c.c {
            C::Do(a) | C::Then(a) => v.push(a),
            C::Sequence(ss) => v.extend(ss.iter().map(|s| &s.actions)),
            _ => {}
        }
    }
    v
}

/// Check 69. A rule's or goal's instance whose `where` definition has no value is left out before its `do` runs
/// (docs/INTERPRETER.md, "Executing"). So a `do` item meant for the case an earlier item does not cover (an
/// `otherwise` item, or in `do first` any item after one that reads the definition) never runs where the definition
/// has no value, if it does not read the definition itself: a fallback that is silently dead exactly where it was
/// written for (a guard of the earlier item does not help). Refused for every definition that can have no value by its
/// form ([`lacks_value`]); a definition the `when` reads is left out (the `when` decides the instance there).
/// (line, message) per dead item and definition.
fn dead_fallbacks(f: &Form, b: &Binding) -> Vec<(u32, String)> {
    let defs: Vec<&Def> = f
        .clauses
        .iter()
        .filter_map(|c| match &c.c {
            C::Where(ds) => Some(ds),
            _ => None,
        })
        .flatten()
        .filter(|d| d.params.is_empty())
        .collect();
    let mut out = Vec::new();
    if defs.is_empty() {
        return out;
    }
    let reads: BTreeMap<&str, BTreeSet<String>> = defs
        .iter()
        .map(|d| (d.name.as_str(), super::compile::names_read(&d.e)))
        .collect();
    // The names an item reads, directly or through the form's definitions.
    let through = |mut need: BTreeSet<String>| -> BTreeSet<String> {
        loop {
            let more: Vec<String> = need
                .iter()
                .filter_map(|n| reads.get(n.as_str()))
                .flatten()
                .filter(|n| !need.contains(*n))
                .cloned()
                .collect();
            if more.is_empty() {
                return need;
            }
            need.extend(more);
        }
    };
    let by_when = super::compile::read_by_when(f);
    for c in &f.clauses {
        let C::Do(a) = &c.c else { continue };
        let item_reads: Vec<BTreeSet<String>> = a
            .items
            .iter()
            .map(|g| {
                let mut n = BTreeSet::new();
                for e in guarded_exprs(g) {
                    n.extend(super::compile::names_read(e));
                }
                through(n)
            })
            .collect();
        for d in &defs {
            if by_when.contains(&d.name) {
                continue;
            }
            let Some(why) = lacks_value(&d.e, b, 0) else {
                continue;
            };
            let Some(i) = item_reads.iter().position(|r| r.contains(&d.name)) else {
                continue;
            };
            for (j, g) in a.items.iter().enumerate().skip(i + 1) {
                // a later line of the same `first for` block is a fallback too
                let fallback = a.first
                    || matches!(g.guard, Some(None))
                    || a.each_first.iter().any(
                        |b| matches!((b.line_of(i), b.line_of(j)), (Some(x), Some(y)) if y > x),
                    );
                if !fallback || item_reads[j].contains(&d.name) {
                    continue;
                }
                let item = match &g.action {
                    Action::Call { name, .. } => format!("`{name}(...)`"),
                    _ => format!("number {}", j + 1),
                };
                let kind = if a.first || a.each_first.iter().any(|b| b.holds(j)) {
                    "`do first`"
                } else {
                    "`do`"
                };
                out.push((g.action.line(), format!(
                    "the {kind} item {item} does not read `{x}`, but `{x}` (line {dl}) is {why}, and an instance whose `where` has no value is left out before its `do` runs: this item never runs where `{x}` has no value, the case it is written for. Read the value where it is used (in the action or its guard, not in `where`), or give the definition a value in every case (`... otherwise`) (check 69)",
                    x = d.name,
                    dl = d.line,
                )));
            }
        }
    }
    out
}

/// Why an expression can have no value by its form, if it can: an aggregate that has none over an empty set (`argmin`,
/// `argmax`, `min`, `max`, `mean` over a set), `first` of a set, `none`, arms with no `otherwise` arm or whose
/// `otherwise` arm can have none, a define whose body can. (A binding's query that gives none is not seen here.)
fn lacks_value(e: &Expr, b: &Binding, depth: u8) -> Option<String> {
    match e {
        Expr::Agg { op, .. }
            if matches!(
                op,
                AggOp::Argmin | AggOp::Argmax | AggOp::Min | AggOp::Max | AggOp::Mean
            ) =>
        {
            Some(format!(
                "`{} over` a set, which has no value where the set is empty",
                op.name()
            ))
        }
        Expr::Call { name, args, .. }
            if name == "first" && args.len() == 1 && !b.queries.contains_key("first") =>
        {
            Some("`first` of a set, which has no value where the set is empty".into())
        }
        Expr::Special { kw, .. } if kw == "first" => {
            Some("`first` of a set, which has no value where the set is empty".into())
        }
        Expr::Path { parts, .. } if parts.len() == 1 && parts[0] == "none" => Some("`none`".into()),
        Expr::Cond { arms, .. } => match arms.last() {
            Some((_, Some(_))) => {
                Some("arms with no `otherwise` arm, which have no value where no arm holds".into())
            }
            Some((v, None)) => {
                lacks_value(v, b, depth).map(|w| format!("arms whose `otherwise` arm is {w}"))
            }
            None => None,
        },
        Expr::Call { name, .. } if depth < 8 => b
            .defines
            .get(name)
            .and_then(|d| lacks_value(&d.e, b, depth + 1))
            .map(|w| format!("the define `{name}`, {w}")),
        Expr::Path { parts, .. } if parts.len() == 1 && depth < 8 => b
            .defines
            .get(&parts[0])
            .and_then(|d| lacks_value(&d.e, b, depth + 1))
            .map(|w| format!("the define `{}`, {w}", parts[0])),
        _ => None,
    }
}

/// The expressions of one `do` item: its action's arguments and values, its `for` set, its guard.
fn guarded_exprs(g: &Guarded) -> Vec<&Expr> {
    fn act<'a>(a: &'a Action, v: &mut Vec<&'a Expr>) {
        match a {
            Action::Call { args, .. } | Action::Group { args, .. } => {
                v.extend(args.iter().map(|x| &x.e))
            }
            Action::Mark {
                args,
                value,
                confidence,
                end,
                ..
            } => {
                v.extend(args.iter().map(|x| &x.e));
                v.extend(value.iter().chain(confidence.iter()));
                if let MarkEnd::For(x) | MarkEnd::Until(x) = end {
                    v.push(x);
                }
            }
            Action::Raise { at, by, .. } => {
                v.extend(at.iter());
                v.push(by);
            }
            Action::Choose { options, .. } => {
                for (_, o) in options {
                    for g in &o.items {
                        v.extend(guarded_exprs(g));
                    }
                    if let Some(x) = &o.otherwise {
                        act(x, v);
                    }
                }
            }
            Action::Queue { item, n, at, .. } => {
                v.push(at);
                v.extend(item.iter().chain(n.iter()));
            }
            Action::Start { key, .. } => v.push(key),
        }
    }
    let mut v = Vec::new();
    act(&g.action, &mut v);
    if let Some((_, e)) = &g.each {
        v.push(e);
    }
    if let Some(Some(e)) = &g.guard {
        v.push(e);
    }
    v
}

/// Every action of a form, its loop's `act` block's too.
pub fn all_actions(f: &Form) -> Vec<&Action> {
    let mut v: Vec<&Action> = all_action_lists(f)
        .into_iter()
        .flat_map(|a| {
            a.items
                .iter()
                .map(|g| &g.action)
                .chain(a.otherwise.iter().map(|o| &**o))
        })
        .collect();
    for c in &f.clauses {
        match &c.c {
            C::Block(_, items) => v.extend(items.iter().filter_map(|i| {
                if let LoopItem::Transition(a) = i {
                    Some(a)
                } else {
                    None
                }
            })),
            // A ladder's rungs.
            C::Ladder(rs) => v.extend(rs.iter().map(|r| &r.action)),
            _ => {}
        }
    }
    v
}

/// Every `mark` of a form, those of a `choose`'s options too.
pub fn mark_actions(f: &Form) -> Vec<&Action> {
    fn take<'a>(a: &'a Action, out: &mut Vec<&'a Action>) {
        match a {
            Action::Mark { .. } => out.push(a),
            Action::Choose { options, .. } => {
                for (_, o) in options {
                    for g in &o.items {
                        take(&g.action, out);
                    }
                    if let Some(x) = &o.otherwise {
                        take(x, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for a in all_actions(f) {
        take(a, &mut out);
    }
    out
}

/// The loops that may read a form's expressions: its own, or those of every form that calls it (`None`: unknown).
fn reader_loops(forms: &[&Form], calls: &[BTreeSet<String>]) -> Vec<Option<BTreeSet<String>>> {
    let loops: Vec<&&Form> = forms.iter().filter(|f| f.kind.is_loop()).collect();
    let runs = |name: &str| {
        loops
            .iter()
            .find(|l| {
                l.clauses
                    .iter()
                    .any(|c| matches!(&c.c, C::Runs(v) if v.iter().any(|r| r == name)))
            })
            .map(|l| l.name.clone())
    };
    let shared = |f: &Form| matches!(f.kind, FormKind::Query | FormKind::Define);
    let mut out: Vec<Option<BTreeSet<String>>> = forms
        .iter()
        .map(|f| {
            if shared(f) {
                return Some(BTreeSet::new());
            }
            let own = if f.kind.is_loop() {
                Some(f.name.clone())
            } else {
                super::compile::in_loop(f)
                    .or_else(|| runs(&f.name))
                    .or_else(|| runs("rest"))
            };
            own.map(|l| BTreeSet::from([l]))
        })
        .collect();
    let called: Vec<bool> = forms
        .iter()
        .map(|f| calls.iter().any(|c| c.contains(&f.name)))
        .collect();
    for (i, f) in forms.iter().enumerate() {
        // (a query nothing calls may be the host's: its readers are unknown)
        if shared(f) && !called[i] {
            out[i] = None;
        }
    }
    let by_name: BTreeMap<&str, usize> = forms
        .iter()
        .enumerate()
        .filter(|(_, f)| shared(f))
        .map(|(i, f)| (f.name.as_str(), i))
        .collect();
    loop {
        let mut changed = false;
        for (caller, names) in calls.iter().enumerate() {
            let from = out[caller].clone();
            for q in names.iter().filter_map(|n| by_name.get(n.as_str())) {
                let new = match (&out[*q], &from) {
                    (Some(a), Some(b)) => Some(a.union(b).cloned().collect()),
                    _ => None,
                };
                if new != out[*q] {
                    out[*q] = new;
                    changed = true;
                }
            }
        }
        if !changed {
            return out;
        }
    }
}

/// The calls of an expression, and its reads of the facts in `facts` with whether they stand in a `since`.
fn note_reads(
    e: &Expr,
    since: bool,
    facts: &BTreeSet<String>,
    calls: &mut BTreeSet<String>,
    reads: &mut Vec<(String, bool)>,
) {
    let mut since = since;
    match e {
        Expr::Call { name, .. } if facts.contains(name) => reads.push((name.clone(), since)),
        Expr::Call { name, .. } => {
            since |= name == "since";
            calls.insert(name.clone());
        }
        Expr::Path { parts, .. } if parts.len() == 1 => {
            calls.insert(parts[0].clone());
        }
        Expr::Special { kw, .. } => since |= kw == "since",
        _ => {}
    }
    for c in e.children() {
        note_reads(c, since, facts, calls, reads);
    }
}

/// A time in seconds where it is written as a number or is a parameter in seconds (`..._s`; of a level parameter the
/// least or the greatest of the levels).
fn seconds(
    e: &Expr,
    b: &Binding,
    params: &[(String, BTreeMap<String, f64>)],
    least: bool,
) -> Option<f64> {
    match e {
        Expr::Num { text, unit, .. } => {
            let n: f64 = text.parse().ok()?;
            let factor = match unit.as_ref().map(|u| u.parts.as_slice()) {
                None => 1.0,
                Some([(u, 1)]) if u == "s" => 1.0,
                Some([(u, 1)]) if u == "ms" => 0.001,
                Some([(u, 1)]) if u == "min" => 60.0,
                _ => return None,
            };
            Some(n * factor)
        }
        Expr::Path { parts, .. } if parts.len() >= 2 && b.param_section(&parts[0]) => {
            if !parts.last().is_some_and(|k| k.ends_with("_s")) {
                return None;
            }
            let keys = b.level_keys(parts);
            let mut got = Vec::new();
            for (_, set) in params {
                for k in &keys {
                    got.push(*set.get(k)?);
                }
            }
            got.into_iter()
                .reduce(|a, x| if least { a.min(x) } else { a.max(x) })
        }
        _ => None,
    }
}

/// `default fact by mark`, over all forms: two marks of one fact with another number of arguments (an error), a note set
/// and never read, and a note that is over before the loop that reads it runs again (warnings). `parsed`'s forms in the
/// texts' order; (form, the form's line, the finding).
pub fn check_notes(
    parsed: &[super::Parsed],
    b: &Binding,
    params: &[(String, BTreeMap<String, f64>)],
) -> Vec<(String, u32, Diag)> {
    if b.by_mark.is_empty() {
        return Vec::new();
    }
    let found = |line: u32, sev: Sev, msg: String| Diag {
        line,
        sev,
        class: Class::Check,
        check: Some(24),
        msg,
    };
    let forms: Vec<(&str, &Form)> = parsed
        .iter()
        .filter_map(|p| {
            let f = p.form.as_ref().ok()?;
            (f.kind != FormKind::Binding).then_some((p.path.as_str(), f))
        })
        .collect();
    let mut out = Vec::new();
    // the marks: the first of each fact (form, line, arguments), the longest time (`None`: not a time)
    struct Note<'a> {
        path: &'a str,
        form: &'a Form,
        line: u32,
        args: usize,
        lasts: Option<f64>,
    }
    let mut notes: BTreeMap<&str, Note> = BTreeMap::new();
    for (path, f) in &forms {
        for a in mark_actions(f) {
            let Action::Mark {
                fact,
                args,
                end,
                line,
                ..
            } = a
            else {
                continue;
            };
            if !b.by_mark.contains(fact) {
                continue;
            }
            let lasts = match end {
                MarkEnd::For(e) => seconds(e, b, params, false),
                _ => None,
            };
            match notes.get_mut(fact.as_str()) {
                None => {
                    notes.insert(
                        fact,
                        Note {
                            path,
                            form: f,
                            line: *line,
                            args: args.len(),
                            lasts,
                        },
                    );
                }
                Some(n) => {
                    if n.args != args.len() {
                        let s = if args.len() == 1 { "" } else { "s" };
                        let msg = format!(
                            "the fact `{fact}` is marked with {} argument{s} here and with {} at {}:{}",
                            args.len(),
                            n.args,
                            n.path,
                            n.line
                        );
                        out.push((f.name.clone(), f.line, found(*line, Sev::Error, msg)));
                    }
                    n.lasts = n.lasts.zip(lasts).map(|(a, b)| a.max(b));
                }
            }
        }
    }
    let facts: BTreeSet<String> = b.by_mark.clone();
    let mut calls = Vec::new();
    let mut reads = Vec::new();
    for (_, f) in &forms {
        let mut copy = (*f).clone();
        let (mut c, mut r) = (BTreeSet::new(), Vec::new());
        super::locals::all_exprs_mut(&mut copy, &mut |e| {
            note_reads(e, false, &facts, &mut c, &mut r)
        });
        calls.push(c);
        reads.push(r);
    }
    let only: Vec<&Form> = forms.iter().map(|x| x.1).collect();
    let loops = reader_loops(&only, &calls);
    let cycle = |name: &str| -> Option<f64> {
        let l = only.iter().find(|f| f.kind.is_loop() && f.name == name)?;
        let e = l.find(|c| match c {
            C::Cycle(e) => Some(e),
            _ => None,
        })?;
        seconds(e, b, params, true)
    };
    for (fact, n) in &notes {
        // (a parameter whose key ends in `_NAME`: the host reads the note NAME)
        let by_host = params
            .iter()
            .any(|(_, set)| set.keys().any(|k| k.ends_with(&format!("_{fact}"))));
        if by_host {
            continue;
        }
        let readers: Vec<(usize, bool)> = reads
            .iter()
            .enumerate()
            .flat_map(|(i, r)| r.iter().filter(|x| x.0 == *fact).map(move |x| (i, x.1)))
            .collect();
        if readers.is_empty() {
            let msg = format!("the note `{fact}` is set and never read");
            out.push((
                n.form.name.clone(),
                n.form.line,
                found(n.line, Sev::Warning, msg),
            ));
            continue;
        }
        let Some(lasts) = n.lasts else { continue };
        if readers.iter().all(|x| x.1) {
            continue;
        }
        // the shortest step of the loops that read it: unknown where one of them is
        let steps: Option<Vec<f64>> = readers
            .iter()
            .filter(|x| !x.1)
            .map(|x| {
                let l = loops[x.0].as_ref()?;
                l.iter().map(|l| cycle(l)).collect::<Option<Vec<f64>>>()
            })
            .collect::<Option<Vec<_>>>()
            .map(|v| v.concat());
        let Some(step) = steps.and_then(|s| s.into_iter().reduce(f64::min)) else {
            continue;
        };
        if lasts <= step {
            let msg = format!("the note `{fact}` lasts {lasts} s and is read every {step} s: it is over before anybody reads it");
            out.push((
                n.form.name.clone(),
                n.form.line,
                found(n.line, Sev::Warning, msg),
            ));
        }
    }
    out
}

/// Every top-level expression of a form, its loop blocks', fixes' and hand-outs' too.
pub fn all_exprs(f: &Form) -> Vec<&Expr> {
    fn walk<'a>(f: &'a Form, v: &mut dyn FnMut(&'a Expr)) {
        fn acts<'a>(a: &'a Actions, v: &mut dyn FnMut(&'a Expr)) {
            for g in &a.items {
                act(&g.action, v);
                if let Some((_, e)) = &g.each {
                    v(e);
                }
                if let Some(Some(e)) = &g.guard {
                    v(e);
                }
            }
            if let Some(o) = &a.otherwise {
                act(o, v);
            }
        }
        fn act<'a>(a: &'a Action, v: &mut dyn FnMut(&'a Expr)) {
            match a {
                Action::Call { args, .. } | Action::Group { args, .. } => {
                    args.iter().for_each(|x| v(&x.e))
                }
                Action::Mark {
                    args, value, end, ..
                } => {
                    args.iter().for_each(|x| v(&x.e));
                    if let Some(x) = value {
                        v(x);
                    }
                    if let MarkEnd::For(x) | MarkEnd::Until(x) = end {
                        v(x);
                    }
                }
                Action::Raise { at, by, .. } => {
                    if let Some(x) = at {
                        v(x);
                    }
                    v(by);
                }
                Action::Choose { options, .. } => options.iter().for_each(|o| acts(&o.1, v)),
                Action::Queue { item, n, at, .. } => {
                    v(at);
                    if let Some(x) = item {
                        v(x);
                    }
                    if let Some(x) = n {
                        v(x);
                    }
                }
                Action::Start { key, .. } => v(key),
            }
        }
        fn hold<'a>(h: &'a Hold, v: &mut dyn FnMut(&'a Expr)) {
            match h {
                Hold::While(e)
                | Hold::Until(e)
                | Hold::UntilClear(e)
                | Hold::For(e)
                | Hold::AtLeast(e)
                | Hold::Cooldown(e, _, _) => v(e),
                Hold::Switch { on, on_for, off } => {
                    v(on);
                    if let Some(x) = on_for {
                        v(x);
                    }
                    v(off);
                }
                Hold::HeldWhileRemembered => {}
            }
        }
        if let Some((_, args, at)) = &f.event {
            args.iter().for_each(|a| v(&a.e));
            if let Some(x) = at {
                v(x);
            }
        }
        for c in &f.clauses {
            match &c.c {
                C::When(e)
                | C::Max(e)
                | C::Pick(e)
                | C::SwitchMargin(e)
                | C::Inertia(e)
                | C::Within(e)
                | C::Cycle(e)
                | C::DepthMax(e)
                | C::Gain(e)
                | C::Threatens(e)
                | C::Min(Some(e)) => v(e),
                C::Where(ds) => ds.iter().for_each(|d| v(&d.e)),
                C::Do(a) | C::Then(a) => acts(a, v),
                C::Sequence(ss) => ss.iter().for_each(|s| {
                    acts(&s.actions, v);
                    s.holds.iter().for_each(|h| hold(h, v));
                }),
                C::Hold(h) => hold(h, v),
                C::Claims(cs) => cs.iter().for_each(|c| {
                    c.args.iter().for_each(|a| v(&a.e));
                    if let Some(m) = &c.max {
                        v(m);
                    }
                }),
                C::Each(b) => b.parts.iter().for_each(|p| {
                    v(&p.set);
                    if let Some(x) = &p.filter {
                        v(x);
                    }
                }),
                C::Score(Score::Plain(e)) => v(e),
                C::Score(Score::Considered { weight, items }) => {
                    if let Some(w) = weight {
                        v(w);
                    }
                    items.iter().for_each(|i| v(&i.1));
                }
                C::Wants(Wants::Some { alts, .. }) => alts.iter().for_each(|w| {
                    w.parts.iter().for_each(|p| v(&p.0));
                    if let Some(u) = &w.until {
                        v(&u.0);
                    }
                }),
                C::AssignBy(e, c) => {
                    v(e);
                    if let Some(x) = c {
                        v(x);
                    }
                }
                C::Throttle(d, on) => {
                    v(d);
                    for x in on {
                        v(x);
                    }
                }
                C::Critical(_, Some(e)) => v(e),
                // A ladder's rungs (their actions, conditions, claims), its caps and its relax.
                C::Ladder(rs) => rs.iter().for_each(|r| {
                    act(&r.action, v);
                    v(&r.cond);
                    if let Some(c) = &r.claim {
                        c.args.iter().for_each(|a| v(&a.e));
                        if let Some(m) = &c.max {
                            v(m);
                        }
                    }
                }),
                C::Leaves(e) | C::Lends(e, _) | C::Pace(e) | C::MinUntil(e) | C::SoftUntil(e) => {
                    v(e)
                }
                C::EndsStop(Some(e)) => v(e),
                C::TaskYields { when: Some(w), .. } => w.groups().for_each(|g| v(&g.cond)),
                C::TogetherAt {
                    r,
                    at,
                    share,
                    until,
                } => {
                    v(r);
                    if let Some(x) = at {
                        v(x);
                    }
                    if let Some(x) = share {
                        v(x);
                    }
                    if let Some(x) = until {
                        v(x);
                    }
                }
                C::Hands { key, .. } => v(key),
                C::Cap(_, e) | C::Relax(e) => v(e),
                // The root's spend thresholds (check 70).
                C::Spend {
                    trigger,
                    dur,
                    unless,
                    ..
                } => {
                    match trigger {
                        SpendTrigger::Above(e) | SpendTrigger::When(e) => v(e),
                    }
                    if let Some(x) = dur {
                        v(x);
                    }
                    if let Some(x) = unless {
                        v(x);
                    }
                }
                _ => {}
            }
        }
    }
    let mut v: Vec<&Expr> = Vec::new();
    walk(f, &mut |e| v.push(e));
    for c in &f.clauses {
        match &c.c {
            C::Block(_, items) => {
                for i in items {
                    match i {
                        LoopItem::Def(d) => v.push(&d.e),
                        LoopItem::Memory { exprs, .. } => v.extend(exprs.iter()),
                        LoopItem::Attend {
                            at,
                            value,
                            urgency,
                            when,
                            ..
                        } => {
                            v.push(at);
                            v.extend(value.iter().chain(urgency.iter()));
                            v.push(when);
                        }
                        LoopItem::Plan(p) | LoopItem::Change(_, p, _) => {
                            v.extend(p.args.iter().map(|a| &a.e));
                            v.push(&p.gain);
                            v.extend(p.when.iter());
                        }
                        LoopItem::Expect(x) => v.push(&x.cond),
                        LoopItem::Continue(e, _)
                        | LoopItem::Abort(Reason::When(e), _)
                        | LoopItem::Propose(Reason::When(e), _, _) => v.push(e),
                        _ => {}
                    }
                    // An outcome's margin, trend, reports, a proposal's deficit and options' figures.
                    if let LoopItem::Continue(_, x)
                    | LoopItem::Abort(_, x)
                    | LoopItem::Change(_, _, x)
                    | LoopItem::Propose(_, _, x) = i
                    {
                        if let Some((m, a)) = &x.margin {
                            v.push(m);
                            v.push(a);
                        }
                        v.extend(x.trend.iter());
                        for inf in &x.informs {
                            v.extend(inf.args.iter().map(|a| &a.e));
                            v.extend(inf.cond.iter());
                        }
                    }
                    if let LoopItem::Propose(_, p, _) = i {
                        v.extend(p.deficit.iter());
                        for o in &p.options {
                            v.extend(o.cost.iter().chain(o.effect.iter()));
                            if let OptionBody::Plan(e) = &o.body {
                                v.extend(e.args.iter().map(|a| &a.e));
                                v.push(&e.gain);
                            }
                        }
                    }
                }
            }
            C::Fix { filter, value, .. } => {
                v.extend(filter.iter());
                v.push(value);
            }
            C::Refuse {
                filter: Some(x), ..
            } => v.push(x),
            C::GiveBy(e, c2) => {
                v.push(e);
                v.extend(c2.iter());
            }
            _ => {}
        }
    }
    v
}

/// A binding's own checks: name-only events (47), mechanics' parameters (12), the special abilities (42), the states
/// (44), the effectors and engagement declarations (48), defines clashing with its queries.
fn check_binding(f: &Form, k: &mut Ck) -> Vec<Diag> {
    let b = k.cx.b;
    for c in &f.clauses {
        let C::Decl(d) = &c.c else { continue };
        let line = c.line;
        match d {
            Decl::Events(v) => {
                for (n, sig) in v {
                    if n == super::binding::UNSPENT && !b.resources.is_empty() {
                        k.check_err(line, 70, "the event `unspent` is the runtime's where the binding declares resources: a binding does not declare it");
                    }
                    if sig.is_none() {
                        k.check_warn(line, 47, format!("the event `{n}` is declared by name only: its arguments are unchecked (`event {n}(kinds)`)"));
                    }
                }
            }
            Decl::Trace { name, .. }
                if b.queries.contains_key(name)
                    || b.facts.contains_key(name)
                    || b.defines.contains_key(name) =>
            {
                k.check_err(line, 47, format!("the trace `{name}` has the name of a query, fact or define: a read of it would read the trace (check 47)"));
            }
            Decl::Mechanic { name, reads, .. } => {
                for key in reads {
                    for (label, keys) in k.cx.params {
                        if !keys.contains_key(key) {
                            k.check_err(
                                line,
                                12,
                                format!(
                                    "the mechanic {name} reads `{key}`, which is not in {label}"
                                ),
                            );
                        }
                    }
                }
            }
            Decl::Effector(v) => {
                for (n, of) in v {
                    k.holders(&format!("the effector `{n}`"), of, line, 48);
                }
            }
            // Check 70: a resource's stock is a query of the binding for a player giving a quantity.
            Decl::Resources(v) => {
                for r in v {
                    let (n, q) = (&r.name, &r.stock);
                    // Its worth: a plain number (a binding may write literals), relative to the other resources.
                    if let Some(w) = &r.worth {
                        let t = k.expr(w);
                        if !matches!(t, Ty::Num(None) | Ty::Unknown)
                            && !matches!(&t, Ty::Num(Some(d)) if d.0.is_empty())
                        {
                            k.check_err(line, 70, format!("the resource `{n}`: its worth is a plain number relative to the other resources, found {}", t.text()));
                        }
                    }
                    if std::ptr::eq(r, &v[0]) && k.cx.forms.contains(super::binding::RESOURCE_WORTH)
                    {
                        k.check_err(line, 70, "`resource_worth` is the binding's where it declares resources (each resource's `worth`): a text does not define it");
                    }
                    match b.queries.get(q) {
                        None => k.check_err(line, 70, format!("the resource `{n}`: its stock `{q}` is no query of the binding (`query {q}(player): unit;`)")),
                        Some(s) => {
                            let one_player = s.args.as_ref().is_some_and(|a| {
                                a.iter().filter(|x| x.label.is_none()).count() == 1
                                    && a.first().is_some_and(|x| x.kind == "player")
                            });
                            let numeric = s.ty.as_ref().is_some_and(|t| {
                                matches!(k.word_ty(&super::binding::qtype_word(t)), Ty::Num(_))
                            });
                            if !one_player || !numeric {
                                k.check_err(line, 70, format!("the resource `{n}`: its stock `{q}` must take one player and give a quantity (`query {q}(player): unit;`), the runtime reads `{q}(self)`"));
                            }
                        }
                    }
                }
            }
            Decl::Fact { name, .. }
                if name == super::binding::UNSPENT && !b.resources.is_empty() =>
            {
                k.check_err(line, 70, "the fact `unspent` is the runtime's where the binding declares resources: a binding does not declare it");
            }
            Decl::Enum { name, .. }
                if name == super::binding::RESOURCE_ENUM && !b.resources.is_empty() =>
            {
                k.check_err(line, 70, "the enum `resource` holds the binding's resources (`resource R stock q;`): a binding does not declare it");
            }
            Decl::Ability(a) => check_ability(a, line, k),
            Decl::State(s) => check_state(s, line, k),
            Decl::Engagement(g) => check_engagement(g, line, k),
            Decl::Subset { .. } | Decl::Movement(_) => k.subset_decl(d, line),
            Decl::Situation(_) | Decl::Metric(_) | Decl::MetricSupport(_) | Decl::Evaluation(_) => {
                k.assess_decl(d, line)
            }
            // The binding's own band sets, tables (check 60: a response outside the subset is an error) and policies.
            Decl::Bands(_) | Decl::Responses(_) | Decl::Policy(_) => k.tables_decl(d, line, false),
            // Check 64: a queue's replaced claim is one the binding declares; its reads are declared as queries.
            Decl::Queue(q) => {
                if let Some(c) = &q.replaces {
                    if !b.has("claim", c) {
                        k.check_err(
                            line,
                            64,
                            format!(
                                "the queue `{}` replaces `{c}`, which is no claim of the binding",
                                q.name
                            ),
                        );
                    }
                }
                for read in ["queue_of", "queued"] {
                    if !b.queries.contains_key(read)
                        && !b.defines.get(read).is_some_and(|d| d.query)
                    {
                        k.check_err(line, 64, format!("the queue `{}` needs its read `{read}` declared as a query of the binding or a text query", q.name));
                    }
                }
                let lt = k.expr(&q.len);
                k.want_num(&lt, line, "a queue's length");
                let ft = k.expr(&q.feed);
                k.want_num(&ft, line, "a queue's feed");
            }
            Decl::Query(qs) => {
                for q in qs {
                    // (A text query takes the place of a declaration the executor does not implement,
                    // `Binding::superseded`.)
                    if b.defines.contains_key(&q.name)
                        && !(b.superseded.contains(&q.name)
                            && !k.cx.host.queries.iter().any(|x| x.0 == q.name))
                    {
                        k.check_err(
                            line,
                            47,
                            format!("`{}` is both a query of the binding and a define", q.name),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    k.out.sort_by_key(|d| (d.line, d.sev, d.class));
    std::mem::take(&mut k.out)
}

impl Ck<'_> {
    /// Holder kinds (`of`, `fill`): each declared, or `any`.
    fn holders(&mut self, what: &str, of: &[Vec<String>], line: u32, check: u8) {
        for alt in of {
            for kd in alt {
                // (`class C [with A]`: a class's kinds, checked with the classes, `taxonomy.rs`.)
                if kd != "any"
                    && super::taxonomy::fill_class(kd).is_none()
                    && !self.cx.b.kinds.contains_key(kd)
                {
                    self.check_err(
                        line,
                        check,
                        format!("{what}: the kind `{kd}` is not declared by the binding"),
                    );
                }
            }
        }
    }

    /// A parameter of a dimension (checks 42, 48): a `reach`, `cooldown`, `setup`, `lock` is a data key, never a literal.
    fn param_of_dim(&mut self, e: &Expr, dim: &str, what: &str, line: u32, check: u8) {
        if !matches!(e, Expr::Path { parts, .. } if parts.len() >= 2) {
            self.check_err(line, check, format!("{what} must be a parameter in {dim}"));
            return;
        }
        let t = self.expr(e);
        if let Ty::Num(Some(d)) = &t {
            let want = Dim::of(dim);
            if *d != want {
                self.check_err(
                    line,
                    check,
                    format!("{what} must be in {dim}, found {}", d.text()),
                );
            }
        }
    }

    /// An effect primitive's names (check 42).
    fn prim(&mut self, p: &Prim, line: u32) {
        let b = self.cx.b;
        let attr_ok =
            |a: &str| a == "position" || a == "durability" || b.attributes.contains_key(a);
        match p {
            Prim::Change {
                attr, by, every, ..
            } => {
                if !attr_ok(attr) {
                    self.check_err(
                        line,
                        42,
                        format!("`change {attr}(...)`: no attribute the binding declares"),
                    );
                }
                self.expr(by);
                if let Some(d) = every {
                    self.want_time(d, "a pulse");
                }
            }
            Prim::Set { attr, to, .. } => {
                if !attr_ok(attr) {
                    self.check_err(
                        line,
                        42,
                        format!("`set {attr}(...)`: no attribute the binding declares"),
                    );
                }
                self.expr(to);
            }
            Prim::Impose {
                state, dur, stacks, ..
            } => {
                if !b.states.contains_key(state) {
                    self.check_err(
                        line,
                        42,
                        format!("`impose {state}`: no state the binding declares"),
                    );
                }
                if let Some(d) = dur {
                    self.want_time(d, "an imposed state's duration");
                }
                if let Some(s) = stacks {
                    self.expr(s);
                }
            }
            Prim::End { state, removal, .. } => {
                let ok = if *removal {
                    b.removals.contains(state)
                } else {
                    b.states.contains_key(state)
                };
                if !ok {
                    self.check_err(
                        line,
                        42,
                        format!(
                            "`end {}{state}`: not declared by the binding",
                            if *removal { "removal " } else { "" }
                        ),
                    );
                }
            }
            Prim::Make { kind, at, to } => {
                if !b.kinds.contains_key(kind) {
                    self.check_err(
                        line,
                        42,
                        format!("`make {kind}`: no kind the binding declares"),
                    );
                }
                self.expr(at);
                if let Some(t) = to {
                    self.expr(t);
                }
            }
            Prim::TakeControl { .. } => {}
            Prim::AddCharge { ability, .. } => {
                if !b.abilities.contains_key(ability) {
                    self.check_err(
                        line,
                        42,
                        format!("`add charge {ability}`: no ability the binding declares"),
                    );
                }
            }
        }
    }
}

/// Check 42: a special ability's declaration.
fn check_ability(a: &AbilityDecl, line: u32, k: &mut Ck) {
    let b = k.cx.b;
    let at = |kw: &str| a.line_of(kw, line);
    k.holders(&format!("the ability `{}`", a.name), &a.of, at("of"), 42);
    if a.of.is_empty() {
        k.check_err(
            line,
            42,
            format!("the ability `{}` names no holder (`of`)", a.name),
        );
    }
    let needs_by = matches!(
        a.activation,
        Some(Activation::Toggled)
            | Some(Activation::Activated)
            | Some(Activation::Auto {
                switchable: true,
                ..
            })
    );
    match &a.by {
        Some(c) if !b.has("command", c) => k.check_err(
            at("by"),
            42,
            format!(
                "the ability `{}` is used by `{c}`, no command the binding declares",
                a.name
            ),
        ),
        None if needs_by => k.check_err(
            line,
            42,
            format!(
                "the ability `{}` is toggled, activated or switchable: it needs `by` a command",
                a.name
            ),
        ),
        _ => {}
    }
    if matches!(a.activation, Some(Activation::Passive)) {
        // A passive ability's cost can only be an upkeep (per time).
        let per_use = a.costs.iter().any(|(_, e)| !matches!(k.expr(e), Ty::Num(Some(d)) if d.0.get("time").is_some_and(|p| *p < 0)));
        if per_use || matches!(a.target, Some(AbTarget::Unit(_))) {
            k.check_err(
                line,
                42,
                format!(
                    "the passive ability `{}` has a per-use cost or a unit target",
                    a.name
                ),
            );
        }
    }
    if let Some((min, max)) = &a.reach {
        if let Some(m) = min {
            k.param_of_dim(m, "distance", "a reach", at("reach"), 42);
        }
        k.param_of_dim(max, "distance", "a reach", at("reach"), 42);
    }
    for (kw, e) in [
        ("cooldown", a.cooldown.as_ref().map(|c| &c.0)),
        ("setup", a.setup.as_ref()),
        ("sustain", a.sustain.as_ref()),
    ] {
        if let Some(e) = e {
            k.param_of_dim(e, "time", &format!("a {kw}"), at(kw), 42);
        }
    }
    if let Some((n, re)) = &a.charges {
        if !matches!(n, Expr::Path { parts, .. } if parts.len() >= 2) {
            k.check_err(
                at("charges"),
                42,
                "`charges` must be a parameter of at least 1",
            );
        } else if let Expr::Path { parts, .. } = n {
            k.expr(n);
            let key = parts.join(".");
            for (label, keys) in k.cx.params {
                if keys.get(&key).is_some_and(|v| *v < 1.0) {
                    k.check_err(
                        at("charges"),
                        42,
                        format!("`charges` `{key}` is below 1 in {label}"),
                    );
                }
            }
        }
        match re {
            Some(Ok(d)) => k.param_of_dim(d, "time", "a recharge", at("charges"), 42),
            Some(Err(by)) if !b.abilities.contains_key(by) => k.check_err(
                at("charges"),
                42,
                format!("`recharge by {by}`: no ability the binding declares"),
            ),
            _ => {}
        }
    }
    for (r, e) in &a.costs {
        if r != "durability" && !b.units.contains_key(r) {
            k.check_err(
                at("cost"),
                42,
                format!("the cost `{r}`: no resource (unit) the binding declares"),
            );
        }
        k.expr(e);
    }
    for i in &a.interrupt {
        if let Some(s) = i.strip_prefix("state ") {
            if !b.states.contains_key(s) {
                k.check_err(
                    at("interrupt"),
                    42,
                    format!("`interrupt by state {s}`: no state the binding declares"),
                );
            }
        }
    }
    for s in &a.breaks {
        if !b.states.contains_key(s) {
            k.check_err(
                at("breaks"),
                42,
                format!("`breaks {s}`: no state the binding declares"),
            );
        }
    }
    if let Some(r) = &a.requires {
        let t = k.expr(r);
        k.want_bool(&t, at("requires"), "`requires`");
    }
    k.vars.push(("target".into(), Ty::Kind("place".into())));
    for p in &a.effects {
        k.prim(p, at("effect"));
    }
    k.vars.pop();
}

/// Check 44: a state's declaration.
fn check_state(s: &StateDecl, line: u32, k: &mut Ck) {
    let b = k.cx.b;
    let at = |kw: &str| s.line_of(kw, line);
    for x in &s.suppresses {
        if !ABILITY_CLASSES.contains(&x.as_str()) && !b.abilities.contains_key(x) {
            k.check_err(at("suppresses"), 44, format!("the state `{}` suppresses `{x}`: no ability class or ability the binding declares", s.name));
        }
    }
    for (a, _, e, cap) in &s.modifies {
        if !b.attributes.contains_key(a) && a != "durability" {
            k.check_err(
                at("modifies"),
                44,
                format!(
                    "the state `{}` modifies `{a}`: no attribute the binding declares",
                    s.name
                ),
            );
        }
        k.expr(e);
        if let Some(c) = cap {
            k.expr(c);
        }
    }
    if let Some(r) = &s.removal {
        if !b.removals.contains(r) {
            k.check_err(
                at("removal"),
                44,
                format!(
                    "the state `{}`'s removal class `{r}` is not declared (`removal {r};`)",
                    s.name
                ),
            );
        }
    }
    match &s.lasts {
        Some(Lasts::For(d)) => k.want_time(d, "a state's duration"),
        Some(Lasts::While(c)) => {
            let t = k.expr(c);
            k.want_bool(&t, at("lasts"), "`lasts while`");
        }
        _ => {}
    }
    if let Some(p) = &s.effect {
        k.prim(p, at("effect"));
    }
}

/// Check 48: an engagement declaration.
fn check_engagement(g: &EngagementDecl, line: u32, k: &mut Ck) {
    let b = k.cx.b;
    let at = |kw: &str| g.line_of(kw, line);
    if !b.effectors.contains_key(&g.name) {
        k.check_err(
            line,
            48,
            format!(
                "the engagement `{}`: no effector of that name (`effector {} of ...;`)",
                g.name, g.name
            ),
        );
    }
    k.holders(&format!("the engagement `{}`", g.name), &g.of, at("of"), 48);
    k.vars.push(("T".into(), Ty::Kind("unit".into())));
    if let Some(p) = &g.prefer {
        k.expr(p);
        let last_is_id = match p {
            Expr::Tuple { items, .. } => {
                matches!(items.last(), Some(Expr::Call { name, args, .. }) if name == "id" && args.first().is_some_and(|a| a.e.is_word("T")))
            }
            _ => false,
        };
        if !last_is_id {
            k.check_err(
                at("prefer"),
                48,
                "`prefer`'s tuple must end with `id(T)`: ties must be total",
            );
        }
    }
    for e in [&g.first, &g.skip].into_iter().flatten() {
        k.expr(e);
    }
    if let Some(l) = &g.lock {
        k.param_of_dim(l, "time", "a `lock`", at("lock"), 48);
    }
    k.vars.pop();
}

/// Check 47 and the types: a `define`'s body against its declared type.
fn check_define(f: &Form, k: &mut Ck) -> Vec<Diag> {
    if let Some(d) = k.cx.b.defines.get(&f.name).cloned() {
        k.in_binding = false;
        k.define_body(&d);
        if k.cx.b.queries.contains_key(&f.name) {
            k.check_err(
                f.line,
                47,
                format!(
                    "the define `{}` clashes with the binding's query of that name",
                    f.name
                ),
            );
        }
        if let Some(cycle) = define_cycle(&f.name, k.cx.b) {
            k.check_err(
                f.line,
                47,
                format!("the defines form a cycle: {}", cycle.join(" -> ")),
            );
        }
    }
    k.out.sort_by_key(|d| (d.line, d.sev, d.class));
    std::mem::take(&mut k.out)
}

/// A cycle among the defines through `start`, if any (defines are acyclic).
pub(crate) fn define_cycle(start: &str, b: &Binding) -> Option<Vec<String>> {
    fn refs(e: &Expr, b: &Binding, out: &mut BTreeSet<String>) {
        if let Some(w) = e.name().filter(|w| b.defines.contains_key(*w)) {
            out.insert(w.to_string());
        }
        if let Expr::Call { name, .. } = e {
            if b.defines.contains_key(name) {
                out.insert(name.clone());
            }
        }
        for c in e.children() {
            refs(c, b, out);
        }
    }
    fn walk(
        n: &str,
        start: &str,
        b: &Binding,
        path: &mut Vec<String>,
        seen: &mut BTreeSet<String>,
    ) -> bool {
        let Some(d) = b.defines.get(n) else {
            return false;
        };
        let mut next = BTreeSet::new();
        refs(&d.e, b, &mut next);
        for m in next {
            if m == start {
                path.push(m);
                return true;
            }
            if seen.insert(m.clone()) {
                path.push(m.clone());
                if walk(&m, start, b, path, seen) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut path = vec![start.to_string()];
    walk(start, start, b, &mut path, &mut BTreeSet::new()).then_some(path)
}

/// Check 47: a `role` form: its fill's kinds declared, its `max` a parameter.
fn check_role(f: &Form, k: &mut Ck) -> Vec<Diag> {
    k.in_binding = false;
    k.clause_features(f);
    for c in &f.clauses {
        match &c.c {
            C::Fill(of) => k.holders(&format!("the role `{}`", f.name), of, c.line, 47),
            C::RoleMax(e, per) => {
                let t = k.expr(e);
                k.want_num(&t, c.line, "a role's `max`");
                if let Some(p) = per {
                    if !k.cx.b.kinds.contains_key(p)
                        && !["region", "player", "boundary", "structure"].contains(&p.as_str())
                    {
                        k.err(
                            c.line,
                            Class::Name,
                            format!("`max ... per {p}`: no kind the binding declares"),
                        );
                    }
                }
            }
            C::Yields(Some(e)) => {
                let t = k.expr(e);
                k.want_num(&t, c.line, "a role's yield margin");
            }
            _ => {}
        }
    }
    k.out.sort_by_key(|d| (d.line, d.sev, d.class));
    std::mem::take(&mut k.out)
}
