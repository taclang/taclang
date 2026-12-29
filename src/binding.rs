//! A binding's declarations as the checker and the compiler read them, collected from the `binding` forms of the loaded
//! texts.

use std::collections::{BTreeMap, BTreeSet};

use super::ast::{
    AbilityDecl, BandSetDecl, BinOp, Decl, EngagementDecl, EvaluationDecl, Expr, Form, FormKind,
    MetricDecl, MetricSupport, PolicyDecl, QSig, QType, QueueDecl, ResourceKind, ResponsesDecl,
    Shape, SigArg, SituationDecl, StateDecl, UnitExpr, C,
};

/// A dimension: base dimensions with powers (`time`, `distance`, `value`, or a unit of its own such
/// as `credits`); empty = a plain number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Dim(pub BTreeMap<String, i8>);

impl Dim {
    pub fn none() -> Dim {
        Dim::default()
    }

    pub fn of(base: &str) -> Dim {
        Dim([(base.to_string(), 1)].into_iter().collect())
    }

    pub fn mul(&self, o: &Dim, sign: i8) -> Dim {
        let mut m = self.0.clone();
        for (k, v) in &o.0 {
            let e = m.entry(k.clone()).or_insert(0);
            *e += v * sign;
            if *e == 0 {
                m.remove(k);
            }
        }
        Dim(m)
    }

    pub fn text(&self) -> String {
        if self.0.is_empty() {
            return "a plain number".into();
        }
        self.0
            .iter()
            .map(|(k, v)| {
                if *v == 1 {
                    k.clone()
                } else {
                    format!("{k}^{v}")
                }
            })
            .collect::<Vec<_>>()
            .join("·")
    }
}

/// A kind the binding declares (`kind piece: asset { lost: credits; ... }`): its fundamental and its
/// fields' types (written as a unit, a kind, `bool`, or `set(kind)`).
#[derive(Debug, Clone, Default)]
pub struct KindDecl {
    pub fundamental: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct FactDecl {
    pub args: Vec<String>,
    pub ty: Option<String>,
}

/// A `define`: its typed parameters, its declared type word, its body, its line. A text `query` is one too, with
/// `query` set: cached per think and argument tuple, counted against the fuel.
#[derive(Debug, Clone)]
pub struct DefineDecl {
    pub params: Vec<(String, String)>,
    pub ty: String,
    pub e: Expr,
    pub line: u32,
    pub query: bool,
    /// A text query written `kept`: cached per argument tuple though its body iterates nothing.
    pub kept: bool,
}

/// A `role` form: what may hold it (alternatives; `any`), its line.
#[derive(Debug, Clone)]
pub struct RoleDecl {
    pub fill: Vec<Vec<String>>,
    pub line: u32,
}

/// Everything the binding forms declare, merged.
#[derive(Debug, Clone, Default)]
pub struct Binding {
    pub names: BTreeSet<String>,
    /// unit name -> its dimension.
    pub units: BTreeMap<String, Dim>,
    /// Parameter key patterns (`toy.*_s`) and their units (`None`: a plain number, or an enum's value).
    pub params: Vec<(String, Option<UnitExpr>)>,
    /// The patterns whose keys are a value of an enum (`param toy.*_shape: enum shape;`): pattern -> the enum.
    pub param_enums: BTreeMap<String, String>,
    pub queries: BTreeMap<String, QSig>,
    /// command, event, role, claim, mobility, mode, layer, enum, graph, identity, level -> names.
    pub lists: BTreeMap<String, BTreeSet<String>>,
    pub kinds: BTreeMap<String, KindDecl>,
    pub facts: BTreeMap<String, FactDecl>,
    /// The step length in milliseconds (`time steps 50 ms`).
    pub step_ms: Option<u32>,
    pub hidden: bool,
    /// Events with their signatures; `None`: declared by name only.
    pub events: BTreeMap<String, Option<Vec<SigArg>>>,
    /// Commands with their signatures; `None`: declared by name only.
    pub commands: BTreeMap<String, Option<Vec<SigArg>>>,
    /// Named enums and their values in declaration order.
    pub enums: BTreeMap<String, Vec<String>>,
    /// Every enum value once, in declaration order (the enums in the binding's order, each enum's values as written; a
    /// value declared twice keeps its first place). `Binding::enum_code` gives a value's code.
    pub enum_order: Vec<String>,
    /// The levels in declaration order (`level low, high;`: `section.level.key`).
    pub levels: Vec<String>,
    /// `trace` lines: name -> fields.
    pub traces: BTreeMap<String, Vec<(String, String)>>,
    /// `mechanic` lines: name -> (the parameters it reads, its line).
    pub mechanics: BTreeMap<String, (Vec<String>, u32)>,
    /// Attributes (with their units), removal classes, effectors (name -> holder alternatives), abilities, states,
    /// engagements.
    pub attributes: BTreeMap<String, Option<UnitExpr>>,
    pub removals: BTreeSet<String>,
    pub effectors: BTreeMap<String, Vec<Vec<String>>>,
    pub abilities: BTreeMap<String, (AbilityDecl, u32)>,
    pub states: BTreeMap<String, (StateDecl, u32)>,
    pub engagements: BTreeMap<String, (EngagementDecl, u32)>,
    /// Document-level forms: `define`s and `role` forms of every text checked together.
    pub defines: BTreeMap<String, DefineDecl>,
    pub roles: BTreeMap<String, RoleDecl>,
    /// The binding's subset of the whole language; `None` when the binding declares no `subset`, `movement` or metric
    /// support line, so it accepts the whole language (toy bindings).
    pub subset: Option<Subset>,
    /// The situation kinds the binding declares (name -> declaration, line).
    pub situations: BTreeMap<String, (SituationDecl, u32)>,
    /// Metrics the binding declares itself (a game's own criterion; the catalogue is the library's).
    pub metrics: BTreeMap<String, (MetricDecl, u32)>,
    /// The metric support lines, in order.
    pub metric_support: Vec<(MetricSupport, u32)>,
    pub evaluations: BTreeMap<String, (EvaluationDecl, u32)>,
    /// `memory max`, `report max`, `proposal max` (a proposal's options, 3 when none), `precision`.
    pub numbers: BTreeMap<String, Expr>,
    /// Band sets, response tables and policies, each with its line and whether it is shared (declared in a `pattern`:
    /// filtered per binding) or the binding's own (declared in a `binding` form: checked, check 60).
    pub bands: BTreeMap<String, (BandSetDecl, u32, bool)>,
    pub tables: BTreeMap<String, (ResponsesDecl, u32, bool)>,
    pub policies: BTreeMap<String, (PolicyDecl, u32, bool)>,
    /// The policies in declaration order (a `rank by` parameter's value counts them from 1; 0 is the default tuple).
    pub policy_order: Vec<String>,
    /// The queues the binding declares (name -> declaration, line).
    pub queues: BTreeMap<String, (QueueDecl, u32)>,
    /// The size class of a query's or field's set (name -> (class, its count at the design load)), from the binding's
    /// `size CLASS n: names;` lines (check 68).
    pub sizes: BTreeMap<String, (String, u64)>,
    /// Binding queries that a text query of the same name takes the place of (`supersede`): declared by the binding,
    /// not run by the executor (check 67 refuses one the executor runs).
    pub superseded: BTreeSet<String>,
    /// `default fact by mark`: the first `mark` of an undeclared fact declares it (arguments of kind `any`).
    pub fact_by_mark: bool,
    /// The facts declared that way.
    pub by_mark: BTreeSet<String>,
    /// The spendable resources (`resource R: kind stock q [worth e];`), in declaration order. Where there are any, the
    /// binding also has the enum `resource` (their names), the fact `unspent(resource)`, the event `unspent(resource)`
    /// (the runtime keeps and raises both, `spend.rs`) and the define `resource_worth(R: resource): 1`; checks 70, 71.
    pub resources: Vec<Resource>,
    /// The unit and infrastructure classes (`taxonomy ...;`, `classify ...;`, `class C follows D;`; `taxonomy.rs`): `None`
    /// where the binding classifies nothing (checks 72-74 then ask nothing).
    pub taxonomy: Option<super::taxonomy::Taxonomy>,
}

/// A spendable resource of the binding (`spend.rs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    pub name: String,
    pub kind: ResourceKind,
    /// The query of its stock (`q(player)`).
    pub stock: String,
    /// Its worth relative to the other resources (none: 1).
    pub worth: Option<Expr>,
    pub line: u32,
}

/// The names a binding with resources has besides them (`spend.rs`): the enum, the fact and event, the worth's define.
pub const RESOURCE_ENUM: &str = "resource";
pub const UNSPENT: &str = "unspent";
pub const RESOURCE_WORTH: &str = "resource_worth";

impl Binding {
    /// Every band name of every band set, sorted, `unknown` among them (a band as a value: its index).
    pub fn band_names(&self) -> Vec<String> {
        let mut v: BTreeSet<String> = self.bands.values().flat_map(|b| b.0.names()).collect();
        v.insert("unknown".into());
        v.into_iter().collect()
    }

    /// Every row of every table as `T.r`, sorted (a row as a value: its index).
    pub fn row_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .tables
            .iter()
            .flat_map(|(t, d)| {
                d.0.rows
                    .iter()
                    .map(move |r| format!("{t}.{}", r.name))
                    .chain(d.0.otherwise.iter().map(move |_| format!("{t}.otherwise")))
            })
            .collect();
        v.sort();
        v
    }

    fn add_tables(&mut self, d: &Decl, line: u32, shared: bool) {
        match d {
            Decl::Bands(x) => {
                self.bands
                    .insert(x.name.clone(), ((**x).clone(), line, shared));
            }
            Decl::Responses(x) => {
                self.tables
                    .insert(x.name.clone(), ((**x).clone(), line, shared));
            }
            Decl::Policy(x) => {
                if !self.policy_order.contains(&x.name) {
                    self.policy_order.push(x.name.clone());
                }
                self.policies
                    .insert(x.name.clone(), ((**x).clone(), line, shared));
            }
            _ => {}
        }
    }
}

/// The core features a binding accepts: every core action, read and clause a text for this game may use, and the
/// movement patterns with how each is realised. Anything outside it is refused at compile time (check 51). The
/// binding's own declarations (its commands, queries, facts, defines) are always in.
#[derive(Debug, Clone, Default)]
pub struct Subset {
    pub actions: BTreeSet<String>,
    pub reads: BTreeSet<String>,
    pub clauses: BTreeSet<String>,
    /// pattern -> (`standing`, `command` or `text`; the line).
    pub movement: BTreeMap<String, (String, u32)>,
}

impl Subset {
    /// Every feature of one category, as the message lists it.
    pub fn listed(&self, what: &str) -> String {
        let v: Vec<String> = match what {
            "actions" => self.actions.iter().cloned().collect(),
            "reads" => self.reads.iter().cloned().collect(),
            "clauses" => self.clauses.iter().cloned().collect(),
            _ => self.movement.keys().cloned().collect(),
        };
        if v.is_empty() {
            "none".into()
        } else {
            v.join(", ")
        }
    }
}

/// The standard ability classes: `can(u, mobility)`, a state's `suppresses`, `ready(u, effector)`.
pub const ABILITY_CLASSES: [&str; 9] = [
    "mobility", "sensor", "effector", "capture", "carry", "produce", "connect", "store", "special",
];

/// The core's units of time in seconds (`steps` from the binding).
pub fn time_unit_s(u: &str, step_ms: Option<u32>) -> Option<f64> {
    Some(match u {
        "ms" => 0.001,
        "s" => 1.0,
        "min" => 60.0,
        "steps" => step_ms? as f64 / 1000.0,
        _ => return None,
    })
}

impl Binding {
    /// A step's length for a trend's rate, in milliseconds: the binding's step (`time steps n unit`), so a trend is per
    /// second; with `time turns` (or no step) 1000, so a trend is per turn (a step counts as one unit of time).
    pub fn trend_step_ms(&self) -> i64 {
        self.step_ms.map_or(1000, i64::from)
    }

    pub fn from_forms<'a>(forms: impl Iterator<Item = &'a Form>) -> Binding {
        let mut b = Binding::default();
        for u in ["ms", "s", "min", "steps", "turns"] {
            b.units.insert(u.into(), Dim::of("time"));
        }
        // A count of a loop's thinks is no time: a think's length is its loop's cycle.
        b.units.insert("thinks".into(), Dim::of("thinks"));
        b.units.insert("%".into(), Dim::none());
        b.units.insert("1".into(), Dim::none());
        let forms: Vec<&Form> = forms.collect();
        for f in &forms {
            match f.kind {
                FormKind::Define | FormKind::Query => {
                    if let Some(C::Define { ty, e }) = f.clauses.first().map(|c| &c.c) {
                        // (A define and a text query of one name: the first stays, check 67 refuses the second.)
                        if !b.defines.contains_key(&f.name) {
                            b.defines.insert(
                                f.name.clone(),
                                DefineDecl {
                                    params: f.typed.clone(),
                                    ty: ty.clone(),
                                    e: e.clone(),
                                    line: f.line,
                                    query: f.kind == FormKind::Query,
                                    kept: f.clauses.iter().any(|c| matches!(c.c, C::Kept)),
                                },
                            );
                        }
                    }
                }
                FormKind::Role => {
                    let fill = f
                        .find(|c| {
                            if let C::Fill(v) = c {
                                Some(v.clone())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_default();
                    b.roles
                        .insert(f.name.clone(), RoleDecl { fill, line: f.line });
                    b.lists
                        .entry("role".into())
                        .or_default()
                        .insert(f.name.clone());
                }
                // A shared pattern's band sets, tables and policies.
                FormKind::Pattern => {
                    for c in &f.clauses {
                        if let C::Decl(d) = &c.c {
                            b.add_tables(d, c.line, true);
                        }
                    }
                }
                _ => {}
            }
        }
        for f in forms.iter().filter(|f| f.kind == FormKind::Binding) {
            // (a lone `fact`, `enum` or `param` stands in a binding form without a name)
            if !f.name.is_empty() {
                b.names.insert(f.name.clone());
            }
            for c in &f.clauses {
                let C::Decl(d) = &c.c else { continue };
                match d {
                    Decl::Events(v) => {
                        for (n, sig) in v {
                            b.events.insert(n.clone(), sig.clone());
                            b.lists.entry("event".into()).or_default().insert(n.clone());
                        }
                    }
                    Decl::Commands(v) => {
                        for (n, sig) in v {
                            b.commands.insert(n.clone(), sig.clone());
                            b.lists
                                .entry("command".into())
                                .or_default()
                                .insert(n.clone());
                        }
                    }
                    Decl::Enum { name, values } => {
                        b.enums.insert(name.clone(), values.clone());
                        for v in values {
                            if !b.enum_order.contains(v) {
                                b.enum_order.push(v.clone());
                            }
                        }
                        b.lists
                            .entry("enum".into())
                            .or_default()
                            .extend(values.iter().cloned());
                    }
                    Decl::Names { what, names } if what == "level" => {
                        b.levels.extend(names.iter().cloned());
                        b.lists
                            .entry(what.clone())
                            .or_default()
                            .extend(names.iter().cloned());
                    }
                    Decl::Trace { name, fields, .. } => {
                        b.traces.insert(name.clone(), fields.clone());
                    }
                    Decl::Resources(v) => {
                        for r in v {
                            if !b.resources.iter().any(|x| x.name == r.name) {
                                b.resources.push(Resource {
                                    name: r.name.clone(),
                                    kind: r.kind,
                                    stock: r.stock.clone(),
                                    worth: r.worth.clone(),
                                    line: c.line,
                                });
                            }
                        }
                    }
                    Decl::Taxonomy(_) | Decl::Classify(_) | Decl::Follows { .. } => b
                        .taxonomy
                        .get_or_insert_with(Default::default)
                        .add(d, c.line),
                    Decl::Mechanic { name, reads, .. } => {
                        b.mechanics.insert(name.clone(), (reads.clone(), c.line));
                    }
                    Decl::Attribute(v) => {
                        for (n, u) in v {
                            b.attributes.insert(n.clone(), u.clone());
                        }
                    }
                    Decl::Removal(v) => b.removals.extend(v.iter().cloned()),
                    Decl::Subset { what, names } => {
                        let s = b.subset.get_or_insert_with(Subset::default);
                        let set = match what.as_str() {
                            "actions" => &mut s.actions,
                            "reads" => &mut s.reads,
                            _ => &mut s.clauses,
                        };
                        set.extend(names.iter().cloned());
                    }
                    Decl::Movement(v) => {
                        let s = b.subset.get_or_insert_with(Subset::default);
                        for (n, how) in v {
                            s.movement.insert(n.clone(), (how.clone(), c.line));
                        }
                    }
                    Decl::Situation(s) => {
                        b.situations.insert(s.name.clone(), ((**s).clone(), c.line));
                    }
                    Decl::Metric(m) => {
                        b.metrics.insert(m.name.clone(), ((**m).clone(), c.line));
                    }
                    Decl::MetricSupport(m) => {
                        b.subset.get_or_insert_with(Subset::default);
                        b.metric_support.push(((**m).clone(), c.line));
                    }
                    Decl::Evaluation(e) => {
                        b.evaluations
                            .insert(e.name.clone(), ((**e).clone(), c.line));
                    }
                    Decl::Bands(_) | Decl::Responses(_) | Decl::Policy(_) => {
                        b.add_tables(d, c.line, false)
                    }
                    Decl::Queue(q) => {
                        b.queues.insert(q.name.clone(), (q.clone(), c.line));
                    }
                    Decl::Effector(v) => {
                        for (n, of) in v {
                            b.effectors.insert(n.clone(), of.clone());
                        }
                    }
                    Decl::Ability(a) => {
                        b.abilities.insert(a.name.clone(), ((**a).clone(), c.line));
                    }
                    Decl::State(s) => {
                        b.states.insert(s.name.clone(), ((**s).clone(), c.line));
                    }
                    Decl::Engagement(g) => {
                        b.engagements
                            .insert(g.name.clone(), ((**g).clone(), c.line));
                    }
                    Decl::Unit(us) => {
                        for u in us {
                            let dim = match u.dimension.as_deref() {
                                Some(d) => Dim::of(d),
                                None => Dim::of(&u.name),
                            };
                            b.units.insert(u.name.clone(), dim);
                        }
                    }
                    Decl::Param { key, shape } => {
                        let unit = match shape {
                            Some(Shape::Number(u))
                            | Some(Shape::List(u))
                            | Some(Shape::Table(_, u))
                            | Some(Shape::Curve(_, u)) => u.clone(),
                            Some(Shape::Enum(e)) => {
                                b.param_enums.insert(key.clone(), e.clone());
                                None
                            }
                            None => None,
                        };
                        b.params.push((key.clone(), unit));
                    }
                    Decl::Query(qs) => {
                        for q in qs {
                            b.queries.insert(q.name.clone(), q.clone());
                        }
                    }
                    Decl::Names { what, names } => b
                        .lists
                        .entry(what.clone())
                        .or_default()
                        .extend(names.iter().cloned()),
                    Decl::Kind {
                        name,
                        fundamental,
                        attrs,
                    } => {
                        let fields: BTreeMap<String, String> = attrs
                            .iter()
                            .map(|(a, e)| (a.clone(), type_word(e)))
                            .collect();
                        // (Two binding forms that declare one kind add up its fields.)
                        let k = b.kinds.entry(name.clone()).or_insert_with(|| KindDecl {
                            fundamental: fundamental.clone(),
                            fields: BTreeMap::new(),
                        });
                        k.fields.extend(fields);
                    }
                    Decl::Fact { name, args, ty, .. } => {
                        b.facts.insert(
                            name.clone(),
                            FactDecl {
                                args: args.iter().map(|a| a.1.clone()).collect(),
                                ty: ty.clone(),
                            },
                        );
                    }
                    Decl::Default(super::ast::DefaultDecl::FactByMark) => b.fact_by_mark = true,
                    Decl::Time {
                        steps: Some((n, u)),
                    } => {
                        let ms = n
                            .parse::<f64>()
                            .ok()
                            .and_then(|n| time_unit_s(u, None).map(|s| n * s * 1000.0));
                        b.step_ms = ms.map(|m| m.round() as u32);
                    }
                    Decl::Information(i) => b.hidden = i == "hidden",
                    Decl::Number { what, e } => {
                        b.numbers.insert(what.clone(), e.clone());
                    }
                    Decl::Size { class, n, names } => {
                        for x in names {
                            b.sizes.insert(x.clone(), (class.clone(), *n));
                        }
                    }
                    _ => {}
                }
            }
        }
        b.supersede();
        b.resource_names();
        if b.fact_by_mark {
            b.declare_marked(&forms);
        }
        b
    }

    /// `default fact by mark`: each marked fact nothing declares, with the arguments of its first mark in the texts'
    /// order (a later mark with another number is refused, `check::check_notes`).
    fn declare_marked(&mut self, forms: &[&Form]) {
        for f in forms.iter().filter(|f| f.kind != FormKind::Binding) {
            for a in super::check::mark_actions(f) {
                let super::ast::Action::Mark { fact, args, .. } = a else {
                    continue;
                };
                if !self.facts.contains_key(fact) {
                    self.facts.insert(
                        fact.clone(),
                        FactDecl {
                            args: vec!["any".into(); args.len()],
                            ty: None,
                        },
                    );
                    self.by_mark.insert(fact.clone());
                }
            }
        }
    }

    /// The names a binding with resources has besides them: the enum `resource`, the fact and the event `unspent`, the
    /// define `resource_worth(R: resource): 1` (each resource's `worth`, 1 where it gives none). One the binding or a
    /// text declares itself stays, and check 70 refuses it.
    fn resource_names(&mut self) {
        if self.resources.is_empty() {
            return;
        }
        let names: Vec<String> = self.resources.iter().map(|r| r.name.clone()).collect();
        if !self.enums.contains_key(RESOURCE_ENUM) {
            self.enums.insert(RESOURCE_ENUM.into(), names.clone());
            for v in &names {
                if !self.enum_order.contains(v) {
                    self.enum_order.push(v.clone());
                }
            }
            self.lists.entry("enum".into()).or_default().extend(names);
        }
        if !self.facts.contains_key(UNSPENT) {
            self.facts.insert(
                UNSPENT.into(),
                FactDecl {
                    args: vec![RESOURCE_ENUM.into()],
                    ty: None,
                },
            );
        }
        if !self.events.contains_key(UNSPENT) {
            self.events.insert(
                UNSPENT.into(),
                Some(vec![SigArg {
                    label: None,
                    kind: RESOURCE_ENUM.into(),
                }]),
            );
            self.lists
                .entry("event".into())
                .or_default()
                .insert(UNSPENT.into());
        }
        if !self.defines.contains_key(RESOURCE_WORTH) {
            // `resource_worth(R: resource): 1 = w1 if R = r1; w2 if R = r2; ...; 1 otherwise`.
            let line = self.resources[0].line;
            let path = |n: &str| Expr::word(n, line);
            let mut arms: Vec<(Expr, Option<Expr>)> = self
                .resources
                .iter()
                .map(|r| {
                    let w = r.worth.clone().unwrap_or(Expr::Num {
                        text: "1".into(),
                        unit: None,
                        line,
                    });
                    let is = Expr::Bin {
                        op: BinOp::Eq,
                        l: Box::new(path("R")),
                        r: Box::new(path(&r.name)),
                        line,
                    };
                    (w, Some(is))
                })
                .collect();
            arms.push((
                Expr::Num {
                    text: "1".into(),
                    unit: None,
                    line,
                },
                None,
            ));
            self.defines.insert(
                RESOURCE_WORTH.into(),
                DefineDecl {
                    params: vec![("R".into(), RESOURCE_ENUM.into())],
                    ty: "1".into(),
                    e: Expr::Cond { arms, line },
                    line,
                    query: false,
                    kept: false,
                },
            );
        }
    }

    /// Does the text query or define `name` read state that changes within a think? It does when it reads (through its
    /// defines and queries) a fact, a binding query or field outside the binding's `basic` reads or one of its `live`
    /// ones, or a form the executor reads as state (a metric, a memory read).
    pub fn reads_live(&self, name: &str) -> bool {
        fn walk(b: &Binding, e: &Expr, seen: &mut BTreeSet<String>) -> bool {
            let basic = |n: &str| b.has("basic", n) && !b.has("live", n);
            let live = match e {
                Expr::Path { parts, .. } => {
                    let first = &parts[0];
                    let fields_live = parts[1..].iter().any(|f| !basic(f));
                    let first_live = if b.defines.contains_key(first.as_str()) {
                        seen.insert(first.clone())
                            && b.defines
                                .get(first.as_str())
                                .is_some_and(|d| walk(b, &d.e, seen))
                    } else {
                        (b.queries.contains_key(first.as_str()) && !basic(first))
                            || b.facts.contains_key(first.as_str())
                    };
                    (parts.len() >= 2 && !b.param_section(first) && fields_live) || first_live
                }
                Expr::Field { field, .. } => !basic(field),
                Expr::Call { name, .. } => {
                    if let Some(d) = b.defines.get(name.as_str()) {
                        seen.insert(name.clone()) && walk(b, &d.e, seen)
                    } else {
                        b.facts.contains_key(name.as_str())
                            || (b.queries.contains_key(name.as_str()) && !basic(name))
                            || b.metrics.contains_key(name.as_str())
                    }
                }
                Expr::Special { .. } => true,
                _ => false,
            };
            live || e.children().into_iter().any(|c| walk(b, c, seen))
        }
        let mut seen = BTreeSet::from([name.to_string()]);
        self.defines
            .get(name)
            .is_some_and(|d| walk(self, &d.e, &mut seen))
    }

    /// Does the text query or define `name` read (through its defines and queries) anything that depends on the form or
    /// the moment that evaluates it rather than on the world: a draw or another special form (`since`, a memory read, a
    /// route, a choice), the reads of situations and response tables (a metric, a situation and its places, members,
    /// root or parent, `was`, `trend`, an evaluation, a band, whose state a read steps, a table, a policy)? A query
    /// that reads none of them has one value for its arguments while the world, the facts and the host's state stand
    /// still, so a host may keep it for a whole phase across forms (`Host::think_cache`). Conservative: an unknown
    /// special counts as such a read.
    pub fn reads_context(&self, name: &str) -> bool {
        self.context_read(name).is_some()
    }

    /// `reads_context`'s answer with its reason: the chain of defines down to the first read of the form or moment
    /// (`a > b > draw`); `None`: it reads none.
    pub fn context_read(&self, name: &str) -> Option<String> {
        self.context_read_except(name, &|_| false)
    }

    /// `context_read` with the special forms `except` names (`since`, and the task reads: `compile::versioned_read`) not
    /// counted as reads of the form or moment (their parts still are looked into): `None` where every other read is of
    /// the world alone.
    pub fn context_read_except(&self, name: &str, except: &dyn Fn(&str) -> bool) -> Option<String> {
        const CONTEXT_CALLS: &[&str] = &[
            "was", "trend", "parent", "root", "places", "members", "band", "matched",
        ];
        fn named(b: &Binding, n: &str) -> bool {
            b.metrics.contains_key(n)
                || b.situations.contains_key(n)
                || b.evaluations.contains_key(n)
                || b.bands.contains_key(n)
                || b.tables.contains_key(n)
                || b.policies.contains_key(n)
        }
        fn into(
            b: &Binding,
            n: &str,
            seen: &mut BTreeSet<String>,
            except: &dyn Fn(&str) -> bool,
        ) -> Option<String> {
            if !seen.insert(n.to_string()) {
                return None;
            }
            let d = b.defines.get(n)?;
            walk(b, &d.e, seen, except).map(|r| format!("{n} > {r}"))
        }
        fn walk(
            b: &Binding,
            e: &Expr,
            seen: &mut BTreeSet<String>,
            except: &dyn Fn(&str) -> bool,
        ) -> Option<String> {
            let ctx = match e {
                Expr::Path { parts, .. } => {
                    let first = &parts[0];
                    if b.defines.contains_key(first.as_str()) {
                        into(b, first, seen, except)
                    } else {
                        named(b, first).then(|| first.clone())
                    }
                }
                Expr::Call { name, .. } => {
                    if b.defines.contains_key(name.as_str()) {
                        into(b, name, seen, except)
                    } else {
                        (CONTEXT_CALLS.contains(&name.as_str()) || named(b, name))
                            .then(|| name.clone())
                    }
                }
                // (`started_s()` without arguments answers for the evaluating instance: never excepted)
                Expr::Special { kw, parts, .. } => {
                    (!except(kw) || kw == "started_s" && parts.is_empty()).then(|| kw.clone())
                }
                _ => None,
            };
            ctx.or_else(|| {
                e.children()
                    .into_iter()
                    .find_map(|c| walk(b, c, seen, except))
            })
        }
        let mut seen = BTreeSet::from([name.to_string()]);
        let d = self.defines.get(name)?;
        walk(self, &d.e, &mut seen, except)
    }

    /// A text query takes the place of a binding query of its name (`superseded`); called once the forms are read.
    fn supersede(&mut self) {
        let texts: Vec<String> = self
            .defines
            .iter()
            .filter(|(n, d)| d.query && self.queries.contains_key(n.as_str()))
            .map(|(n, _)| n.clone())
            .collect();
        for n in texts {
            self.queries.remove(&n);
            self.superseded.insert(n);
        }
    }

    /// A declared enum value's code (`Val::Ent(ENUM_KIND, code)`): its place in `enum_order`, or with
    /// `EnumCodes::Names` in force `enum_code` of its name; none for a name that is no value of the binding.
    pub fn enum_code(&self, name: &str) -> Option<i64> {
        let i = self.enum_order.iter().position(|x| x == name)?;
        Some(match crate::compile::EnumCodes::current() {
            crate::compile::EnumCodes::Places => i as i64,
            crate::compile::EnumCodes::Names => enum_code(name),
        })
    }

    /// With `EnumCodes::Names` in force: two values whose codes are equal (`enum_code`), as an error naming both; none
    /// in practice (31 bits: about one chance in four thousand for a thousand values). Renaming one of them resolves
    /// it.
    pub fn enum_code_clash(&self) -> Option<String> {
        if crate::compile::EnumCodes::current() != crate::compile::EnumCodes::Names {
            return None;
        }
        let mut seen: BTreeMap<i64, &str> = BTreeMap::new();
        for v in &self.enum_order {
            if let Some(other) = seen.insert(enum_code(v), v) {
                return Some(format!(
                    "the enum values `{other}` and `{v}` have the same code ({}): rename one of them",
                    enum_code(v)
                ));
            }
        }
        None
    }
}

/// An enum value's code: FNV-1a (64 bits) over its name's bytes, folded to 31 bits (a positive number that a JSON
/// reader and a double keep exactly). It depends on the name alone: adding, removing or moving any other value, in any
/// file, keeps it; renaming the value changes it.
pub fn enum_code(name: &str) -> i64 {
    let h = super::compile::fnv(0xcbf2_9ce4_8422_2325, name.as_bytes());
    ((h ^ (h >> 31) ^ (h >> 62)) & 0x7fff_ffff) as i64
}

impl Binding {
    pub fn list(&self, what: &str) -> &BTreeSet<String> {
        static EMPTY: BTreeSet<String> = BTreeSet::new();
        self.lists.get(what).unwrap_or(&EMPTY)
    }

    pub fn has(&self, what: &str, name: &str) -> bool {
        self.list(what).contains(name)
    }

    /// The dimension of a unit expression (`None`: a unit not declared).
    pub fn dim_of(&self, u: &UnitExpr) -> Result<Dim, String> {
        let mut d = Dim::none();
        for (n, p) in &u.parts {
            if n == "turns" {
                if let Some(ms) = self.step_ms {
                    return Err(format!("the unit `turns` is the step of a binding with `time turns`; this binding's time is in steps of {ms} ms (write `steps`, `ms`, `s` or `min`)"));
                }
            }
            let base = self
                .units
                .get(n)
                .ok_or_else(|| format!("the unit `{n}` is not declared by the binding"))?;
            d = d.mul(base, *p);
        }
        Ok(d)
    }

    /// Is `key` a parameter section's key (the first part matches a declared pattern's section)?
    /// The keys a parameter stands for: for `section.level.key` one of each level the binding declares.
    pub(crate) fn level_keys(&self, parts: &[String]) -> Vec<String> {
        if parts.len() == 3 && parts[1] == "level" {
            self.levels
                .iter()
                .map(|l| format!("{}.{l}.{}", parts[0], parts[2]))
                .collect()
        } else {
            vec![parts.join(".")]
        }
    }

    /// The binding as a message names it.
    pub(crate) fn label(&self) -> String {
        if self.names.is_empty() {
            "the binding".into()
        } else {
            format!(
                "the binding `{}`",
                self.names.iter().cloned().collect::<Vec<_>>().join("`, `")
            )
        }
    }

    pub fn param_section(&self, first: &str) -> bool {
        self.params
            .iter()
            .any(|(p, _)| p.split('.').next() == Some(first))
    }

    /// The unit of parameter `key`: the most specific matching pattern's (the count of its literal
    /// characters); `Err` when none matches or two equally specific ones differ (check 12).
    pub fn param_unit(&self, key: &str) -> Result<Option<UnitExpr>, String> {
        self.param_pattern(key).map(|(_, u)| u.clone())
    }

    /// The enum whose value parameter `key` is (`param toy.*_shape: enum shape;`), if its most specific pattern gives
    /// it one; `None`: a number (or no pattern covers it).
    pub fn param_enum(&self, key: &str) -> Option<&str> {
        let (p, _) = self.param_pattern(key).ok()?;
        self.param_enums.get(p).map(String::as_str)
    }

    /// The most specific pattern matching `key` and its unit; `Err` when none matches or two equally specific ones
    /// differ in their unit or in their enum.
    fn param_pattern(&self, key: &str) -> Result<(&str, &Option<UnitExpr>), String> {
        let mut best: Option<(usize, &Option<UnitExpr>, &str)> = None;
        let mut clash = None;
        for (p, u) in &self.params {
            if !glob(p, key) {
                continue;
            }
            let spec = p.chars().filter(|&c| c != '*').count();
            match best {
                Some((s, bu, bp))
                    if s == spec
                        && (bu != u || self.param_enums.get(bp) != self.param_enums.get(p)) =>
                {
                    clash = Some(format!(
                        "`{key}` is matched by `{bp}` and `{p}` with different units"
                    ))
                }
                Some((s, _, _)) if s >= spec => {}
                _ => {
                    best = Some((spec, u, p));
                    clash = None;
                }
            }
        }
        if let Some(c) = clash {
            return Err(c);
        }
        best.map(|b| (b.2, b.1))
            .ok_or_else(|| format!("no `param` line of the binding covers `{key}`"))
    }
}

/// `*` in a parameter pattern stands for any letters within one key part (`keypart`).
pub fn glob(pat: &str, key: &str) -> bool {
    let (pp, kp): (Vec<&str>, Vec<&str>) = (pat.split('.').collect(), key.split('.').collect());
    if pp.len() != kp.len() {
        return false;
    }
    pp.iter().zip(&kp).all(|(p, k)| part_glob(p, k))
}

fn part_glob(p: &str, k: &str) -> bool {
    match p.split_once('*') {
        None => p == k,
        Some((a, b)) => {
            k.len() >= a.len() + b.len() && k.starts_with(a) && k.ends_with(b) && !b.contains('*')
        }
    }
}

/// A kind attribute's written type (`lost: credits` -> "credits").
fn type_word(e: &Expr) -> String {
    match e {
        Expr::Path { parts, .. } => parts.join("."),
        Expr::Call { name, args, .. } if name == "set" => format!(
            "set({})",
            args.first().map(|a| type_word(&a.e)).unwrap_or_default()
        ),
        // (A compound unit: `tiles / s`.)
        Expr::Bin {
            op: super::ast::BinOp::Div,
            l,
            r,
            ..
        } => format!("{}/{}", type_word(l), type_word(r)),
        _ => "?".into(),
    }
}

/// A query signature's return type as the checker's type word.
pub fn qtype_word(q: &QType) -> String {
    match q {
        QType::Bool => "bool".into(),
        QType::Set(k) => format!("set({k})"),
        QType::Kind(k) => k.clone(),
        QType::Unit(u) => u
            .parts
            .iter()
            .map(|(n, p)| if *p == 1 { n.clone() } else { format!("/{n}") })
            .collect::<Vec<_>>()
            .join(""),
    }
}
