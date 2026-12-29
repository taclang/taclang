//! Taclang's syntax tree (the grammar of docs/REFERENCE.md). Every node keeps the
//! source line it came from, for errors and for the run's debugging.

/// A unit of measure written after a quantity or in a declaration: base names with powers
/// (`credits / min` is `[("credits", 1), ("min", -1)]`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnitExpr {
    pub parts: Vec<(String, i8)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Seen,
    Remembered,
    Believed,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Seen => "seen",
            Tier::Remembered => "remembered",
            Tier::Believed => "believed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Or,
    And,
    Lt,
    Le,
    Eq,
    Ne,
    Ge,
    Gt,
    Add,
    Sub,
    Mul,
    Div,
    /// Membership `x in S`: a set, a list parameter, a log or an enum's values.
    In,
    /// `x not in S`.
    NotIn,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Or => "or",
            BinOp::And => "and",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Eq => "=",
            BinOp::Ne => "!=",
            BinOp::Ge => ">=",
            BinOp::Gt => ">",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::In => "in",
            BinOp::NotIn => "not in",
        }
    }

    pub fn compares(self) -> bool {
        matches!(
            self,
            BinOp::Lt | BinOp::Le | BinOp::Eq | BinOp::Ne | BinOp::Ge | BinOp::Gt
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggOp {
    Sum,
    Count,
    Max,
    Min,
    Argmax,
    Argmin,
    /// The mean of `of` over the set (`none` when empty).
    Mean,
}

impl AggOp {
    pub fn name(self) -> &'static str {
        match self {
            AggOp::Sum => "sum",
            AggOp::Count => "count",
            AggOp::Max => "max",
            AggOp::Min => "min",
            AggOp::Mean => "mean",
            AggOp::Argmax => "argmax",
            AggOp::Argmin => "argmin",
        }
    }
}

/// A call's argument, optionally labelled (`at: P`).
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub label: Option<String>,
    pub e: Expr,
}

/// An expression (conditions are expressions of type bool; the grammar splits them, the parser reads one
/// precedence ladder and the checker asks for bool where a condition stands).
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A number with an optional unit (`30 s`).
    Num {
        text: String,
        unit: Option<UnitExpr>,
        line: u32,
    },
    /// A name, a parameter (`toy.x`, with an optional unit assertion) or a field read (`P.lost`):
    /// which one is decided by name resolution.
    Path {
        parts: Vec<String>,
        unit: Option<UnitExpr>,
        line: u32,
    },
    /// A query or operation call.
    Call {
        name: String,
        args: Vec<Arg>,
        line: u32,
    },
    /// A read of hidden things with its certainty (`remembered X`).
    Tier {
        tier: Tier,
        e: Box<Expr>,
        line: u32,
    },
    Neg {
        e: Box<Expr>,
        line: u32,
    },
    Not {
        e: Box<Expr>,
        line: u32,
    },
    Bin {
        op: BinOp,
        l: Box<Expr>,
        r: Box<Expr>,
        line: u32,
    },
    /// `all` / `some` x in set : condition.
    Quant {
        all: bool,
        var: String,
        set: Box<Expr>,
        cond: Box<Expr>,
        line: u32,
    },
    /// sum / count / max / min / mean / argmax / argmin over x in set [of expression]. A filtered aggregate
    /// (`count over x in S : C`) reads as the aggregate over the filter `{x in S : C}`.
    Agg {
        op: AggOp,
        var: String,
        set: Box<Expr>,
        of: Option<Box<Expr>>,
        line: u32,
    },
    /// A filter `{x in S : C}`: the elements of S for which C holds, in S's order.
    Filter {
        var: String,
        set: Box<Expr>,
        cond: Box<Expr>,
        line: u32,
    },
    /// `e1 if c1; e2 if c2; e3 otherwise` (the last arm's condition `None`).
    Cond {
        arms: Vec<(Expr, Option<Expr>)>,
        line: u32,
    },
    Tuple {
        items: Vec<Expr>,
        line: u32,
    },
    /// A field of a computed thing (`f(x).y`).
    Field {
        obj: Box<Expr>,
        field: String,
        line: u32,
    },
    /// The special forms (draws, `since`, the task reads, routes, choices, memory reads): their keyword and their
    /// parts, all checked for names. `compile.rs` lowers those that run.
    Special {
        kw: String,
        parts: Vec<Expr>,
        line: u32,
    },
    /// A set literal `{a, b}`: one sort, read in ID order, a duplicate counts once.
    Set {
        items: Vec<Expr>,
        line: u32,
    },
    /// `group of q k { + q k }`: the q free units of kind k nearest the action's place.
    GroupOf {
        parts: Vec<(Expr, String)>,
        line: u32,
    },
}

impl Expr {
    /// The path of the one word `word`.
    pub(crate) fn word(word: impl Into<String>, line: u32) -> Expr {
        Expr::Path {
            parts: vec![word.into()],
            unit: None,
            line,
        }
    }

    /// The word of a path of one word.
    pub fn name(&self) -> Option<&str> {
        match self {
            Expr::Path { parts, .. } if parts.len() == 1 => Some(&parts[0]),
            _ => None,
        }
    }

    /// Is it the path of the one word `word` (`self`, `started`)?
    pub fn is_word(&self, word: &str) -> bool {
        self.name() == Some(word)
    }

    pub fn line(&self) -> u32 {
        match self {
            Expr::Num { line, .. }
            | Expr::Path { line, .. }
            | Expr::Call { line, .. }
            | Expr::Tier { line, .. }
            | Expr::Neg { line, .. }
            | Expr::Not { line, .. }
            | Expr::Bin { line, .. }
            | Expr::Quant { line, .. }
            | Expr::Agg { line, .. }
            | Expr::Filter { line, .. }
            | Expr::Cond { line, .. }
            | Expr::Tuple { line, .. }
            | Expr::Field { line, .. }
            | Expr::Special { line, .. }
            | Expr::Set { line, .. }
            | Expr::GroupOf { line, .. } => *line,
        }
    }

    /// Every direct sub-expression (for the walks that look for one kind of read).
    pub fn children(&self) -> Vec<&Expr> {
        match self {
            Expr::Num { .. } | Expr::Path { .. } => Vec::new(),
            Expr::Call { args, .. } => args.iter().map(|a| &a.e).collect(),
            Expr::Tier { e, .. } | Expr::Neg { e, .. } | Expr::Not { e, .. } => vec![e],
            Expr::Bin { l, r, .. } => vec![l, r],
            Expr::Quant { set, cond, .. } | Expr::Filter { set, cond, .. } => vec![set, cond],
            Expr::Agg { set, of, .. } => {
                let mut v: Vec<&Expr> = vec![set];
                if let Some(o) = of {
                    v.push(o);
                }
                v
            }
            Expr::Cond { arms, .. } => arms
                .iter()
                .flat_map(|(v, c)| std::iter::once(v).chain(c.iter()))
                .collect(),
            Expr::Tuple { items, .. }
            | Expr::Special { parts: items, .. }
            | Expr::Set { items, .. } => items.iter().collect(),
            Expr::Field { obj, .. } => vec![obj],
            Expr::GroupOf { parts, .. } => parts.iter().map(|p| &p.0).collect(),
        }
    }

    /// Does `f` hold for this expression or any inside it?
    pub fn any(&self, f: &dyn Fn(&Expr) -> bool) -> bool {
        f(self) || self.children().into_iter().any(|c| c.any(f))
    }

    /// Every direct sub-expression, to change (the order of `children`).
    pub fn children_mut(&mut self) -> Vec<&mut Expr> {
        match self {
            Expr::Num { .. } | Expr::Path { .. } => Vec::new(),
            Expr::Call { args, .. } => args.iter_mut().map(|a| &mut a.e).collect(),
            Expr::Tier { e, .. } | Expr::Neg { e, .. } | Expr::Not { e, .. } => vec![&mut **e],
            Expr::Bin { l, r, .. } => vec![&mut **l, &mut **r],
            Expr::Quant { set, cond, .. } | Expr::Filter { set, cond, .. } => {
                vec![&mut **set, &mut **cond]
            }
            Expr::Agg { set, of, .. } => {
                let mut v: Vec<&mut Expr> = vec![&mut **set];
                if let Some(o) = of {
                    v.push(&mut **o);
                }
                v
            }
            Expr::Cond { arms, .. } => arms
                .iter_mut()
                .flat_map(|(v, c)| std::iter::once(v).chain(c.iter_mut()))
                .collect(),
            Expr::Tuple { items, .. }
            | Expr::Special { parts: items, .. }
            | Expr::Set { items, .. } => items.iter_mut().collect(),
            Expr::Field { obj, .. } => vec![&mut **obj],
            Expr::GroupOf { parts, .. } => parts.iter_mut().map(|p| &mut p.0).collect(),
        }
    }

    /// Renames every call of `from` (a query or define call `from(args)`) to `to`; how many it renamed. (`override`:
    /// `super(...)` becomes the replaced form's call.)
    pub fn rename_calls(&mut self, from: &str, to: &str) -> usize {
        let mut n = 0;
        match self {
            Expr::Call { name, .. } if name == from => {
                *name = to.to_string();
                n += 1;
            }
            // a define without parameters is read by its name alone (`super`)
            Expr::Path { parts, .. } if parts.len() == 1 && parts[0] == from => {
                parts[0] = to.to_string();
                n += 1;
            }
            _ => {}
        }
        for c in self.children_mut() {
            n += c.rename_calls(from, to);
        }
        n
    }
}

/// How a mark ends.
#[derive(Debug, Clone, PartialEq)]
pub enum MarkEnd {
    For(Expr),
    Match,
    Until(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A transition, a built-in action, a declared command or a task call: `name(args)`.
    Call {
        name: String,
        args: Vec<Arg>,
        line: u32,
    },
    /// `mark [believed] fact(args) [= value] [confidence c] for d | for match | until C`.
    Mark {
        believed: bool,
        fact: String,
        args: Vec<Arg>,
        value: Option<Expr>,
        confidence: Option<Expr>,
        end: MarkEnd,
        line: u32,
    },
    /// `raise G [at X] by v`.
    Raise {
        goal: String,
        at: Option<Expr>,
        by: Expr,
        line: u32,
    },
    /// The group actions: form, become, merge, join, release, dissolve.
    Group {
        kind: String,
        args: Vec<Arg>,
        as_name: Option<String>,
        line: u32,
    },
    /// `choose name { option: actions; ... } default name [wait d]`; `choose name from T default first`
    /// (the options are T's matching rows, by row name; `from` holds T, the options stay empty).
    Choose {
        name: String,
        options: Vec<(String, Actions)>,
        default: String,
        wait: Option<Expr>,
        from: Option<String>,
        line: u32,
    },
    /// `queue add K [n] at P [priority p]`, `queue remove K at P`, `queue sort at P by K`, `queue clear at P`. `item`:
    /// K (add, remove, sort's key); `n`: add's count (`None`: as many as there are places).
    Queue {
        op: QueueOp,
        item: Option<Expr>,
        n: Option<Expr>,
        at: Expr,
        prio: Option<u8>,
        line: u32,
    },
    /// `start T(K)`: starts an instance of a started tactic for the key. `anew`: written `restart T(K)`: a running T(K)
    /// ends and hands its members to the new instance.
    Start {
        tactic: String,
        key: Expr,
        anew: bool,
        line: u32,
    },
}

/// The four queue operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QueueOp {
    Add,
    Remove,
    Sort,
    Clear,
}

impl QueueOp {
    pub fn word(self) -> &'static str {
        match self {
            QueueOp::Add => "add",
            QueueOp::Remove => "remove",
            QueueOp::Sort => "sort",
            QueueOp::Clear => "clear",
        }
    }
}

impl Action {
    pub fn line(&self) -> u32 {
        match self {
            Action::Call { line, .. }
            | Action::Mark { line, .. }
            | Action::Raise { line, .. }
            | Action::Group { line, .. }
            | Action::Choose { line, .. }
            | Action::Start { line, .. }
            | Action::Queue { line, .. } => *line,
        }
    }

    /// The re-scoring actions of a reaction: they never act on the game.
    pub fn rescores(&self) -> bool {
        matches!(self, Action::Mark { .. } | Action::Raise { .. })
    }
}

/// `action [for x in set] [if C | otherwise]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Guarded {
    pub action: Action,
    pub each: Option<(String, Expr)>,
    /// `Some(Some(C))`: `if C`; `Some(None)`: `otherwise`.
    pub guard: Option<Option<Expr>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Actions {
    pub items: Vec<Guarded>,
    pub otherwise: Option<Box<Action>>,
    /// `do first { ... }`.
    pub first: bool,
    /// The `first for x in S { ... }` blocks among the items, in order.
    pub each_first: Vec<EachFirst>,
}

/// A `do`'s ordered choice per element, `first for x in S { a1, a2 if C1; b if C2; c otherwise }`: for each element of
/// S, the lines are tried in order; the first whose guard holds gives all of its actions, and that element's later
/// lines are not read (nor their guards). Its actions stand in `Actions::items` from `start` on, each written as the
/// repeated item `a for x in S if C` (so every check reads them as such); `lines` counts each line's actions, which
/// share its guard.
#[derive(Debug, Clone, PartialEq)]
pub struct EachFirst {
    pub start: usize,
    pub lines: Vec<usize>,
    pub line: u32,
}

impl EachFirst {
    /// The number of items of the block.
    pub fn len(&self) -> usize {
        self.lines.iter().sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Does the block hold the item at `i`?
    pub fn holds(&self, i: usize) -> bool {
        i >= self.start && i < self.start + self.len()
    }

    /// The line (0: the first) of the block's item at `i` (none: not the block's).
    pub fn line_of(&self, i: usize) -> Option<usize> {
        let mut at = self.start;
        for (k, n) in self.lines.iter().enumerate() {
            if i >= at && i < at + n {
                return Some(k);
            }
            at += n;
        }
        None
    }
}

/// A duration clause (`duration_cl`).
#[derive(Debug, Clone, PartialEq)]
pub enum Hold {
    While(Expr),
    Until(Expr),
    UntilClear(Expr),
    For(Expr),
    AtLeast(Expr),
    /// `cooldown D [per X] [from start]`: true where the rest counts from the last start.
    Cooldown(Expr, Option<String>, bool),
    Switch {
        on: Expr,
        on_for: Option<Expr>,
        off: Expr,
    },
    HeldWhileRemembered,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub n: String,
    pub actions: Actions,
    pub holds: Vec<Hold>,
    pub line: u32,
}

/// A local definition `name [(params)] = expression` (`where`).
#[derive(Debug, Clone, PartialEq)]
pub struct Def {
    pub name: String,
    pub params: Vec<String>,
    pub e: Expr,
    pub line: u32,
}

/// One local name of a form's `with` clause, `NAME[(p: kind, ...)][: type] [tier X] [kept] = value`: a query or a
/// define only its form reads (`locals.rs` writes it out as the form `FORM.NAME`).
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub ty: String,
    pub tier: Option<Tier>,
    pub kept: bool,
    pub body: Expr,
    pub line: u32,
    pub end_line: u32,
}

/// `x in set [: C] { for y (in|=) e [: C] }` (`binder`).
#[derive(Debug, Clone, PartialEq)]
pub struct Binder {
    pub parts: Vec<BindPart>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BindPart {
    pub var: String,
    /// `in` (a set) or `=` (one value).
    pub eq: bool,
    pub set: Expr,
    pub filter: Option<Expr>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Score {
    Plain(Expr),
    /// `[weight w] consider [name:] x by curve ...`.
    Considered {
        weight: Option<Expr>,
        items: Vec<(Option<String>, Expr, Vec<String>)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub role: String,
    pub mobility: Option<String>,
    /// (quantity, kind) pairs; empty with `until`.
    pub parts: Vec<(Expr, String)>,
    /// `until C of (any | kinds)`.
    pub until: Option<(Expr, Vec<String>)>,
    /// `as: TAG`: a tactic's allocation tags its new members TAG (an enum value).
    pub tag: Option<String>,
    pub line: u32,
}

/// A tactic's `yields [only] to ..., T(X), ... when C`: the names written with a key (`T(X)`), the key's name X (one
/// for all of them), and C (read with the tactic's parameters, `U` the member and X). A `when` governs the names
/// written with a key since the clause's start or the `when` before it: `yields to A(X) when C1, b, B(Y) when C2` is
/// two groups (A with C1, B with C2); `more` holds the groups after the first (empty: one `when` for all).
#[derive(Debug, Clone, PartialEq)]
pub struct YieldWhen {
    pub names: Vec<String>,
    pub var: String,
    pub cond: Expr,
    pub line: u32,
    pub more: Vec<YieldWhen>,
}

impl YieldWhen {
    /// Every group of the clause, the first one first.
    pub fn groups(&self) -> impl Iterator<Item = &YieldWhen> {
        std::iter::once(self).chain(self.more.iter())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wants {
    None,
    Rest,
    Some { alts: Vec<Want>, else_none: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub name: String,
    pub args: Vec<Arg>,
    pub max: Option<Expr>,
    pub line: u32,
}

/// A plan entry of a loop's decide.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanEntry {
    pub verb: String,
    pub args: Vec<Arg>,
    pub using: Option<Expr>,
    pub target: Option<Expr>,
    pub gain: Expr,
    pub spread: Option<Expr>,
    pub expects: Vec<Expect>,
    pub claims: Vec<Claim>,
    pub when: Option<Expr>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expect {
    pub name: String,
    pub cond: Expr,
    /// `within d`; `None`: `throughout`.
    pub within: Option<Expr>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    When(Expr),
    On(Vec<String>),
}

/// What an assess outcome carries: continue's margin and trend, abort's freed claims, any outcome's reports up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extra {
    /// `margin m(...) against e`.
    pub margin: Option<(Expr, Expr)>,
    /// `trend d`.
    pub trend: Option<Expr>,
    /// `frees claim, ...`.
    pub frees: Vec<Claim>,
    pub informs: Vec<Inform>,
}

/// `inform report(args) [if C]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Inform {
    pub report: String,
    pub args: Vec<Arg>,
    pub cond: Option<Expr>,
    pub line: u32,
}

/// A change proposal's option body.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionBody {
    Action(Action),
    Plan(PlanEntry),
    Escalate(Escalate),
}

/// `option name: action | plan ... | escalate ... [cost e] [effect e] authority own|parent`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProposalOption {
    pub name: String,
    pub body: OptionBody,
    pub cost: Option<Expr>,
    pub effect: Option<Expr>,
    /// `own` or `parent`.
    pub authority: String,
    pub line: u32,
}

/// One ask of an escalation.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// `assets e of kind`.
    Assets(Expr, String),
    /// `authority claim`.
    Authority(Claim),
    /// `decide { a, b }`.
    Decide(Vec<String>),
}

/// `escalate [to parent | root | name] ask ask, ...`.
#[derive(Debug, Clone, PartialEq)]
pub struct Escalate {
    /// `parent` (the default), `root`, or a loop's name.
    pub to: String,
    pub asks: Vec<Ask>,
    pub line: u32,
}

/// `propose [from T [max k]] { deficit m(...) >= e; option ...; }` (`from T` adds a response table's
/// matching rows after the written options).
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub deficit: Option<Expr>,
    pub options: Vec<ProposalOption>,
    /// `from T [max k]`.
    pub from: Option<(String, Option<Expr>)>,
    pub line: u32,
}

/// One rung of a `ladder`: `action if C [claims c max k]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Rung {
    pub action: Action,
    pub cond: Expr,
    pub claim: Option<Claim>,
    pub line: u32,
}

/// One item of a loop block (observe, orient, decide, act, assess).
// Built once per compile, never in a hot path; boxing the large variants would change the public syntax tree's shape.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum LoopItem {
    Def(Def),
    /// `remember` / `tally` / `report`: the name, its fields' kinds, the expressions it reads.
    Memory {
        kw: String,
        name: String,
        exprs: Vec<Expr>,
        line: u32,
    },
    Attend {
        name: String,
        side: String,
        kind: String,
        at: Expr,
        value: Option<Expr>,
        urgency: Option<Expr>,
        when: Expr,
        line: u32,
    },
    Plan(PlanEntry),
    Expect(Expect),
    Transition(Action),
    /// `continue while C [margin m against e] [trend d] {inform}`.
    Continue(Expr, Extra),
    /// `abort (when C | on e) [frees claims] {inform}`.
    Abort(Reason, Extra),
    /// `change (when C | on e) to plan ... {inform}`.
    Change(Reason, PlanEntry, Extra),
    /// `change (when C | on e) propose { ... } {inform}`.
    Propose(Reason, Proposal, Extra),
    /// `record kind, ... every think | every n thinks keep d [max n]` (an `observe` item).
    Record {
        kinds: Vec<String>,
        every: Option<Expr>,
        keep: Expr,
        max: Option<Expr>,
        line: u32,
    },
}

/// `default WORD VALUE;` (a binding's): a clause the texts may leave out (`defaults.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum DefaultDecl {
    /// `default scope any;`
    Scope(Vec<String>),
    /// `default cycle e;` (a loop's).
    Cycle(Expr),
    /// `default wants none;` (a goal's).
    Wants,
    /// `default orient {};`, and so `decide`, `act`, `assess` (a loop's empty block).
    Block(String),
    /// `default weights {};` (a strategy's).
    Weights,
    /// `default in heading;`: a rule or goal below a loop's heading belongs to that loop.
    InHeading,
    /// `default fact by mark;`: the first `mark` of a fact declares it.
    FactByMark,
}

impl DefaultDecl {
    /// The default as its line names it.
    pub fn word(&self) -> String {
        match self {
            DefaultDecl::Scope(_) => "scope",
            DefaultDecl::Cycle(_) => "cycle",
            DefaultDecl::Wants => "wants",
            DefaultDecl::Block(k) => k,
            DefaultDecl::Weights => "weights",
            DefaultDecl::InHeading => "in heading",
            DefaultDecl::FactByMark => "fact by mark",
        }
        .to_string()
    }
}

/// A binding's declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    /// A clause the texts may leave out.
    Default(DefaultDecl),
    Kind {
        name: String,
        fundamental: String,
        attrs: Vec<(String, Expr)>,
    },
    Factor {
        name: String,
        params: Vec<String>,
        e: Expr,
    },
    Relation {
        name: String,
        params: Vec<String>,
    },
    Time {
        steps: Option<(String, String)>,
    },
    Information(String),
    Param {
        key: String,
        shape: Option<Shape>,
    },
    /// command, event, role, claim, mobility, mode, layer, enum, graph, identity: name lists.
    Names {
        what: String,
        names: Vec<String>,
    },
    Unit(Vec<UnitDecl>),
    Query(Vec<QSig>),
    Fact {
        believed: bool,
        name: String,
        args: Vec<(Option<String>, String)>,
        ty: Option<String>,
        fades: Option<Expr>,
    },
    Contest(String),
    /// memory max, report max, precision.
    Number {
        what: String,
        e: Expr,
    },
    /// `size CLASS n: q, ...;` (check 68): the size class of the sets the named queries and fields give, with its count
    /// at the design load.
    Size {
        class: String,
        n: u64,
        names: Vec<String>,
    },
    /// `event e(kinds), ...`: a signature per event; `None` = declared by name only.
    Events(Vec<(String, Option<Vec<SigArg>>)>),
    /// `command c(params), ...`: a signature per command, so a refusal or a `fix` binds the refused action's arguments;
    /// `None` = declared by name only.
    Commands(Vec<(String, Option<Vec<SigArg>>)>),
    /// `enum name { a, b };`; the name-only line `enum a, b;` stays `Names`.
    Enum {
        name: String,
        values: Vec<String>,
    },
    /// `mechanic X "..." reads keys affects names;`.
    Mechanic {
        name: String,
        title: Option<String>,
        reads: Vec<String>,
        affects: Vec<String>,
    },
    /// `resource name: kind stock q [worth e] ["meaning"], ...;`: a spendable resource, its kind, the binding query
    /// (`q(player)`, a quantity) that gives its stock and its relative worth. Every root strategy over the binding
    /// declares a spend policy for each (check 70) and answers its `unspent` (check 71); the resources are the values of
    /// the binding's enum `resource`, in this order.
    Resources(Vec<ResourceDecl>),
    /// `trace name(field: kind, ...) in step;`: a line of the OODAA record; no form reads it.
    Trace {
        name: String,
        fields: Vec<(String, String)>,
        step: String,
    },
    /// `attribute name [: unit], ...;`.
    Attribute(Vec<(String, Option<UnitExpr>)>),
    /// `removal a, b;`.
    Removal(Vec<String>),
    /// `effector name of kinds, ...;`.
    Effector(Vec<(String, Vec<Vec<String>>)>),
    Ability(Box<AbilityDecl>),
    State(Box<StateDecl>),
    Engagement(Box<EngagementDecl>),
    /// `subset actions|reads|clauses name, ...;`: the core features the binding accepts.
    Subset {
        what: String,
        names: Vec<String>,
    },
    /// `movement name by standing|command|text, ...;`: the movement patterns the binding supports, and how.
    Movement(Vec<(String, String)>),
    /// `queue name of holder: item len L feed F [replaces claim];`.
    Queue(QueueDecl),
    /// `situation name [in parent] { ... }`.
    Situation(Box<SituationDecl>),
    /// `metric name(params): type roll agg [needs ...] [= formula];`: a metric's declaration (the library's catalogue).
    Metric(Box<MetricDecl>),
    /// `metric name [(args)] by native q | by reference [using ...] | by roll agg [confidence min|weighted];`: the
    /// binding's support of a metric, part of its subset.
    MetricSupport(Box<MetricSupport>),
    /// `evaluation name for kind { term ...; taper ...; }`.
    Evaluation(Box<EvaluationDecl>),
    /// A band set, a response table, a ranking policy.
    Bands(Box<BandSetDecl>),
    Responses(Box<ResponsesDecl>),
    Policy(Box<PolicyDecl>),
    /// `taxonomy domains d, ...;` (`taxonomy.rs`, UNITS.md 3.1): the binding classifies its types; the domains it has.
    Taxonomy(Vec<String>),
    /// `classify k, ...: unit|infrastructure DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...];`: the classification of
    /// kinds (UNITS.md 2, INFRASTRUCTURE.md 2), as the unit analysis wrote it.
    Classify(Box<ClassifyDecl>),
    /// `class C follows D|none;` / `infra_class C follows D|none;`: a class deliberately run by another's logic, or by
    /// none (checks 72, 74).
    Follows {
        infra: bool,
        class: String,
        by: Option<String>,
    },
}

/// One `classify` line (`taxonomy.rs`): the kinds it classifies and their layers; the first class is the primary one.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassifyDecl {
    pub kinds: Vec<String>,
    pub infra: bool,
    pub domain: String,
    pub visibility: Option<String>,
    pub classes: Vec<String>,
    /// Attributes as written; one with a target as `specialist(air)`.
    pub attrs: Vec<String>,
}

/// A metric's standard type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdType {
    Value,
    Ratio,
    Share,
    Time,
    /// A rate in a unit per time (`rate(value / min)`).
    Rate(UnitExpr),
    Distance,
    Count,
    Score,
}

impl StdType {
    pub fn name(&self) -> &'static str {
        match self {
            StdType::Value => "value",
            StdType::Ratio => "ratio",
            StdType::Share => "share",
            StdType::Time => "time",
            StdType::Rate(_) => "rate",
            StdType::Distance => "distance",
            StdType::Count => "count",
            StdType::Score => "score",
        }
    }
}

/// A roll-up.
#[derive(Debug, Clone, PartialEq)]
pub enum Aggregation {
    Sum,
    Min,
    Max,
    RatioOfSums,
    Recompute,
    /// `weighted by e` (`stakes`: each child's share of the parent's stakes).
    Weighted(Expr),
    None,
}

impl Aggregation {
    pub fn name(&self) -> &'static str {
        match self {
            Aggregation::Sum => "sum",
            Aggregation::Min => "min",
            Aggregation::Max => "max",
            Aggregation::RatioOfSums => "ratio_of_sums",
            Aggregation::Recompute => "recompute",
            Aggregation::Weighted(_) => "weighted",
            Aggregation::None => "none",
        }
    }
}

/// A binding's queue: what holds one, what its entries are, its length and feed, the exclusive claim it replaces.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueDecl {
    pub name: String,
    pub holder: String,
    pub item: String,
    pub len: Expr,
    pub feed: Expr,
    pub replaces: Option<String>,
}

/// `situation name [in parent] { sides ...; anchor k; members e; places e; window back d ahead d; found by q(...);
/// siblings partition|overlap; depth max e; }`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SituationDecl {
    pub name: String,
    pub parent: Option<String>,
    pub sides: Vec<String>,
    pub anchor: Option<String>,
    pub members: Option<Expr>,
    pub places: Option<Expr>,
    pub window: Option<(Expr, Expr)>,
    pub found_by: Option<Expr>,
    /// `partition` or `overlap` (none written: `overlap`, the reading that allows no sums).
    pub siblings: Option<String>,
    pub depth_max: Option<Expr>,
    pub lines: Vec<(String, u32)>,
}

/// The line of a declaration's word, or `default` where the word is not written.
fn line_of(lines: &[(String, u32)], word: &str, default: u32) -> u32 {
    lines.iter().find(|l| l.0 == word).map_or(default, |l| l.1)
}

impl SituationDecl {
    pub fn line_of(&self, kw: &str, default: u32) -> u32 {
        line_of(&self.lines, kw, default)
    }

    pub fn partition(&self) -> bool {
        self.siblings.as_deref() == Some("partition")
    }
}

/// A metric's declaration: typed parameters, its standard type, its default roll-up, its minimum readings, its
/// reference formula (none: native only).
#[derive(Debug, Clone, PartialEq)]
pub struct MetricDecl {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub ty: StdType,
    pub roll: Aggregation,
    pub needs: Vec<String>,
    pub formula: Option<Expr>,
}

/// How a binding supports a metric.
#[derive(Debug, Clone, PartialEq)]
pub enum Support {
    /// `by native q`: the binding's query (or define) of the metric's type and signature.
    Native(String),
    /// `by reference [using need: name, ...]`: the library's formula over the binding's readings; a `using` pair names the
    /// binding's query that supplies one of the formula's minimum readings.
    Reference(Vec<(String, String)>),
    /// `by roll agg`: the kind's metric is the roll-up of its children's.
    Roll(Aggregation),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricSupport {
    pub name: String,
    /// The arguments it covers (a situation kind, fixed players or tiers, `tier` passed on); `None`: every use.
    pub args: Option<Vec<Expr>>,
    pub by: Support,
    /// `confidence min` (the default) or `confidence weighted`.
    pub confidence: Option<String>,
}

/// One term of an evaluation: name, expression, normalisation (`margin`'s reference), curve, weight.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalTerm {
    pub name: String,
    pub e: Expr,
    /// stakes, parent, log, margin, as_is.
    pub norm: String,
    pub against: Option<Expr>,
    pub curve: Option<String>,
    pub weight: Expr,
    pub line: u32,
}

/// `evaluation name for kind { term ...; [taper by e to name;] }`.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluationDecl {
    pub name: String,
    pub kind: String,
    pub terms: Vec<EvalTerm>,
    pub taper: Option<(Expr, String)>,
    pub line: u32,
}

/// One named range of a band set's range form: `band n: below x | at_least x | from x to y`.
#[derive(Debug, Clone, PartialEq)]
pub struct BandRange {
    pub name: String,
    /// The lower bound (inclusive; `None`: open below).
    pub lo: Option<Expr>,
    /// The upper bound (exclusive; `None`: open above).
    pub hi: Option<Expr>,
    pub line: u32,
}

/// How a band set cuts its reading.
#[derive(Debug, Clone, PartialEq)]
pub enum BandShape {
    /// `cuts b0 | c1 | b1 | ... | bn`: an ordered partition, `names.len() == cuts.len() + 1`.
    Cuts { names: Vec<String>, cuts: Vec<Expr> },
    /// `band n: ...;` lines that may overlap (with `overlap first | narrowest`) or leave gaps.
    Ranges {
        ranges: Vec<BandRange>,
        overlap: Option<String>,
    },
    /// `: exact`: an enum read, matched by value (the enum's values are the bands).
    Exact,
}

/// `bands B of m(s, ...) : type { cuts ...; hysteresis h; hold d; need at least T [confidence c]; }` or `bands B of
/// q(s, ...) : exact;`.
#[derive(Debug, Clone, PartialEq)]
pub struct BandSetDecl {
    pub name: String,
    /// The read over the table's situation `s`: a metric read `m(s, ...)`, `trend(m(s, ...), d)`, or (exact) an enum read.
    pub of: Expr,
    /// The standard type the cuts are written in (`None`: exact).
    pub ty: Option<StdType>,
    pub shape: BandShape,
    pub hysteresis: Option<Expr>,
    pub hold: Option<Expr>,
    /// `need at least T [confidence c]`.
    pub need: Option<(Tier, Option<Expr>)>,
    pub line: u32,
    pub lines: Vec<(String, u32)>,
}

impl BandSetDecl {
    /// The band names in their order (cuts: rising; ranges: as declared; exact: none, the enum's).
    pub fn names(&self) -> Vec<String> {
        match &self.shape {
            BandShape::Cuts { names, .. } => names.clone(),
            BandShape::Ranges { ranges, .. } => ranges.iter().map(|r| r.name.clone()).collect(),
            BandShape::Exact => Vec::new(),
        }
    }

    pub fn line_of(&self, kw: &str) -> u32 {
        line_of(&self.lines, kw, self.line)
    }
}

/// One key of a row: `k is b`, `k in {b1, b2}`, `k is any` (a don't-care), `k is unknown`.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyMatch {
    Is(String),
    In(Vec<String>),
    Any,
    Unknown,
}

/// A row's standard response: an action or movement pattern, a goal's instance, a plan entry, or `escalate`.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Action(Action),
    Goal {
        name: String,
        args: Vec<Arg>,
        line: u32,
    },
    Plan(PlanEntry),
    Escalate(Escalate),
}

impl Response {
    pub fn is_escalate(&self) -> bool {
        matches!(self, Response::Escalate(_))
    }
}

/// `effect m(s, ...) becomes E [within d]`.
#[derive(Debug, Clone, PartialEq)]
pub struct RowEffect {
    pub metric: Expr,
    pub becomes: Expr,
    pub within: Option<Expr>,
    pub line: u32,
}

/// `row name ["..."] when k is b, ... respond R [if C] [cost e] {effect ...} authority own|parent;`.
#[derive(Debug, Clone, PartialEq)]
pub struct RowDecl {
    pub name: String,
    pub title: Option<String>,
    pub when: Vec<(String, KeyMatch)>,
    pub respond: Response,
    pub cond: Option<Expr>,
    pub cost: Option<Expr>,
    pub effects: Vec<RowEffect>,
    /// `own` or `parent`.
    pub authority: String,
    pub line: u32,
}

/// `responses T for KIND ["..."] { key k: B; ...; row ...; otherwise R; complete; rank by default | P; }`: a
/// declarative index over the forms, never a decider.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponsesDecl {
    pub name: String,
    pub kind: String,
    pub title: Option<String>,
    /// (key, band set, line), in order: the table's columns.
    pub keys: Vec<(String, String, u32)>,
    pub rows: Vec<RowDecl>,
    /// `otherwise R` (a row with every key `any`): a candidate only where no row matches.
    pub otherwise: Option<(Response, u32)>,
    pub complete: bool,
    /// `rank by P` (`None`: `rank by default`): a policy, or a parameter naming one per level.
    pub rank: Option<Vec<String>>,
    pub line: u32,
}

/// `policy P ["..."] { consider n: input by curve; ...; [weight w;] [inertia k;] [edge e;] [at most k at once;] }`.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyDecl {
    pub name: String,
    pub title: Option<String>,
    /// (name, input, curve parameter, line).
    pub considers: Vec<(String, String, Vec<String>, u32)>,
    pub weight: Option<Expr>,
    pub inertia: Option<Expr>,
    pub edge: Option<Expr>,
    /// `at most k at once`: the throttle.
    pub at_most: Option<Expr>,
    pub line: u32,
}

/// One argument of a signature: `[label :] kind` (a kind word, or `set(k)`). An unlabelled one is
/// positional and required; a labelled one is given by its label or in its place, and may be left out.
#[derive(Debug, Clone, PartialEq)]
pub struct SigArg {
    pub label: Option<String>,
    pub kind: String,
}

/// A special ability's activation.
#[derive(Debug, Clone, PartialEq)]
pub enum Activation {
    Passive,
    Auto {
        when: Option<Expr>,
        switchable: bool,
    },
    Toggled,
    Activated,
}

/// What a special ability acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum AbTarget {
    Own,
    Unit(Option<String>),
    Location,
    Area {
        radius: Expr,
        side: Option<String>,
        around_self: bool,
    },
}

/// An effect primitive: each one a built-in transition.
#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    Change {
        attr: String,
        who: String,
        by: Expr,
        every: Option<Expr>,
    },
    Set {
        attr: String,
        who: String,
        to: Expr,
    },
    Impose {
        state: String,
        who: String,
        dur: Option<Expr>,
        stacks: Option<Expr>,
    },
    End {
        state: String,
        removal: bool,
        who: String,
    },
    Make {
        kind: String,
        at: Expr,
        to: Option<Expr>,
    },
    TakeControl {
        who: String,
    },
    AddCharge {
        ability: String,
        who: String,
    },
}

/// `ability name "..." { ... }`; `lines` holds each clause's line by its keyword.
#[derive(Debug, Clone, PartialEq)]
pub struct AbilityDecl {
    pub name: String,
    pub title: Option<String>,
    pub of: Vec<Vec<String>>,
    pub activation: Option<Activation>,
    pub by: Option<String>,
    pub target: Option<AbTarget>,
    pub reach: Option<(Option<Expr>, Expr)>,
    pub costs: Vec<(String, Expr)>,
    /// (count, recharge: a time or `by` an ability).
    pub charges: Option<(Expr, Option<Result<Expr, String>>)>,
    pub cooldown: Option<(Expr, Option<String>)>,
    pub setup: Option<Expr>,
    pub sustain: Option<Expr>,
    pub interrupt: Vec<String>,
    pub requires: Option<Expr>,
    pub effects: Vec<Prim>,
    pub breaks: Vec<String>,
    pub shows: Option<String>,
    pub lines: Vec<(String, u32)>,
}

/// How long a state lasts.
#[derive(Debug, Clone, PartialEq)]
pub enum Lasts {
    For(Expr),
    While(Expr),
    Aura,
    UntilEnded,
}

/// `state name "..." { ... }`.
#[derive(Debug, Clone, PartialEq)]
pub struct StateDecl {
    pub name: String,
    pub title: Option<String>,
    /// positive, negative, shown, hidden.
    pub flags: Vec<String>,
    pub lasts: Option<Lasts>,
    pub ends_on: Vec<String>,
    /// none, refresh, add, separate; with `max e`.
    pub stacking: Option<(String, Option<Expr>)>,
    pub removal: Option<String>,
    pub suppresses: Vec<String>,
    /// (attribute, `*` / `+` / `=`, amount, cap).
    pub modifies: Vec<(String, String, Expr, Option<Expr>)>,
    pub effect: Option<Prim>,
    pub lines: Vec<(String, u32)>,
}

/// `engagement name "..." { ... }`: the game's own target rule of an effector.
#[derive(Debug, Clone, PartialEq)]
pub struct EngagementDecl {
    pub name: String,
    pub title: Option<String>,
    pub of: Vec<Vec<String>>,
    pub first: Option<Expr>,
    pub prefer: Option<Expr>,
    /// none, until invalid, until first improves.
    pub keep: Option<String>,
    pub skip: Option<Expr>,
    pub lock: Option<Expr>,
    /// none, to reach.
    pub pursue: Option<String>,
    /// hold, open.
    pub between: Option<String>,
    pub lines: Vec<(String, u32)>,
}

impl AbilityDecl {
    pub fn line_of(&self, kw: &str, default: u32) -> u32 {
        line_of(&self.lines, kw, default)
    }
}

impl StateDecl {
    pub fn line_of(&self, kw: &str, default: u32) -> u32 {
        line_of(&self.lines, kw, default)
    }
}

impl EngagementDecl {
    pub fn line_of(&self, kw: &str, default: u32) -> u32 {
        line_of(&self.lines, kw, default)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnitDecl {
    pub name: String,
    pub dimension: Option<String>,
    pub factor: Option<(String, UnitExpr)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Number(Option<UnitExpr>),
    List(Option<UnitExpr>),
    Table(Vec<String>, Option<UnitExpr>),
    Curve(UnitExpr, Option<UnitExpr>),
    /// `enum E`: a value of the enum E (in the data: its place in E's declaration order, 0 first).
    Enum(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum QType {
    Unit(UnitExpr),
    Bool,
    Set(String),
    Kind(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct QSig {
    pub name: String,
    /// `None`: declared by name only (no signature: unchecked uses).
    pub args: Option<Vec<SigArg>>,
    pub ty: Option<QType>,
}

/// A spend policy's trigger (`spend.rs`): the stock above a threshold, or any condition.
#[derive(Debug, Clone, PartialEq)]
pub enum SpendTrigger {
    Above(Expr),
    When(Expr),
}

/// A spendable resource's kind (`resource R: kind ...`): one with an income (renewable, BAR's metal), a finite source
/// worked over time (depletable, a mined field), or a stock with no income whose spending cannot be undone (finite:
/// munitions, fuel, airframes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Renewable,
    Depletable,
    Finite,
}

impl ResourceKind {
    pub fn word(self) -> &'static str {
        match self {
            ResourceKind::Renewable => "renewable",
            ResourceKind::Depletable => "depletable",
            ResourceKind::Finite => "finite",
        }
    }
}

/// One `resource` line's resource: `name: kind stock q [worth e] ["meaning"]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceDecl {
    pub name: String,
    pub kind: ResourceKind,
    pub stock: String,
    /// Its value relative to the binding's other resources (none: 1).
    pub worth: Option<Expr>,
}

/// A clause of a form.
#[derive(Debug, Clone, PartialEq)]
pub enum C {
    Scope(Vec<String>),
    In(String),
    Priority(u8),
    /// A loop's `rules Pn`: the priority of the rules and goals below its heading that write none (`defaults.rs`
    /// writes it out and takes the clause away).
    Rules(u8),
    /// `priority as X`: the priority of the operation the instance checks.
    PriorityAs(String),
    /// `give by e [if C]`: an instance's wants handed out instance-first in the order of e.
    GiveBy(Expr, Option<Expr>),
    /// `fix action(args) [where C] to label: value`: a constraint sets one argument.
    Fix {
        action: String,
        args: Vec<(Option<String>, String)>,
        filter: Option<Expr>,
        label: String,
        value: Expr,
    },
    /// A `role` form's `fill` (alternatives of kind sets; `any`).
    Fill(Vec<Vec<String>>),
    /// A `role` form's `max e [per k]`.
    RoleMax(Expr, Option<String>),
    /// A `role` form's `yields never` (`None`) or `yields margin e`.
    Yields(Option<Expr>),
    /// A `define`'s body: its declared type and its expression.
    Define {
        ty: String,
        e: Expr,
    },
    When(Expr),
    Where(Vec<Def>),
    /// A form's local names (its last clause); `locals.rs` writes them out and takes the clause away.
    With(Vec<Local>),
    Do(Actions),
    /// `ladder A1 if C1; A2 if C2 [claims c max k]; ...`: rungs cheapest first, in place of `do`.
    Ladder(Vec<Rung>),
    /// `cap A if C` (repeatable): the deepest rung allowed while C.
    Cap(String, Expr),
    /// `relax after d`: stepping back one rung at a time, after d on the deeper rung.
    Relax(Expr),
    Sequence(Vec<Step>),
    Hold(Hold),
    Claims(Vec<Claim>),
    /// A tactic's end action `ends stop [if C]`: as an instance ends, each member it lets go (not handed on, not a loan
    /// going back) that still carries an order gets one `stop` (C: read in the ending instance's frame with `U` the
    /// member).
    EndsStop(Option<Expr>),
    Then(Actions),
    Covers(Vec<String>),
    /// `critical part, ... [if C]` (critical orders): which of the orders the form's decision gives are
    /// critical (the binding's `enum order_part`, for example `start` and `end`); `if C` (a goal's) makes
    /// its `start` critical only for an instance where C holds.
    Critical(Vec<String>, Option<Expr>),
    /// `takes T [rows r, ... | except r, ...]` (repeatable): the form may adopt a candidate of the response table T as
    /// one of its `do` options; `except`: the rows named are left out, else only they are taken (none: all).
    Takes {
        table: String,
        rows: Vec<String>,
        except: bool,
    },
    Each(Binder),
    /// `enabled by S` (a switch: the form is on where the parameter S is above 0, else it gives nothing and reads nothing).
    Enabled(Expr),
    /// The form was written `override query ...` / `override define ...`: it replaces the query or define of its name
    /// (`resolve_overrides`); the parser adds this clause last.
    Override,
    Score(Score),
    Wants(Wants),
    /// `min expression`; `None`: `min wants`.
    Min(Option<Expr>),
    /// `min until C`: a task with no member takes its first group only where C holds with the units it would take in
    /// the first want's role (all or none); a task that has members is not held by it.
    MinUntil(Expr),
    Max(Expr),
    Pick(Expr),
    SwitchMargin(Expr),
    Inertia(Expr),
    Together(Vec<String>),
    /// A tactic's `grouped`: a loop per element's instances hold their units as a group.
    Grouped,
    /// A loop's `rescues`: its forms (and those of the loops it spawns) pass every holder's policy.
    Rescues,
    /// A tactic's `soft`: its `wants` takes free units only and holds them softly (every form reads them as free, any
    /// claim takes them).
    Soft,
    /// A tactic's `soft except L, ...` (written after `soft`, beside its `C::Soft`): a claim, an order or an allocation
    /// of a loop named in L meets a soft member as a held member (the holder's policy and the priority rule apply).
    SoftExcept(Vec<String>),
    /// A tactic's `soft [except ...] until C` (beside its `C::Soft`): C is read in the task's frame with its key at
    /// every allocation; while it holds, the members are held (not soft) under the tactic's policy.
    SoftUntil(Expr),
    /// A tactic's `yields never to L, ...`: the loops, rules and goals named never take a member (a rescuing form and
    /// the micro layer still do); every other taker by the tactic's other policy.
    YieldsNeverTo(Vec<String>),
    /// A tactic's `takes free`: its `wants` takes free units, loans and policy yields, never a unit of a lower
    /// priority.
    TakesFree,
    /// A tactic's `trims`: a `wants ... until C` task gives back its members ranked last while C would still hold
    /// without them.
    Trims,
    /// A tactic's `yields never | to L, ... | only to L, ...`: which loops may take a member. `when`: the names written
    /// `T(X)` take a member only while C holds for the member `U` and X, the taker's key.
    TaskYields {
        only: bool,
        never: bool,
        to: Vec<String>,
        when: Option<YieldWhen>,
    },
    /// A tactic's `lends e [share]`: a higher priority may take this many members at once.
    Lends(Expr, bool),
    /// A tactic's `pace e`: at most this many new members a think.
    Pace(Expr),
    /// A tactic's `leaves when C`: a member for which C holds (with `U`) leaves the group.
    Leaves(Expr),
    /// A tactic's `together R [at E] [share S] [until C]`.
    TogetherAt {
        r: Expr,
        at: Option<Expr>,
        share: Option<Expr>,
        until: Option<Expr>,
    },
    /// A tactic's `hands to T(K) [on W, ...]`: at an end with an outcome in `on` (none written: `done`, `failed`,
    /// `timeout`), its members go to T's running instance with key `key`.
    Hands {
        to: String,
        key: Expr,
        on: Vec<String>,
    },
    /// `sub name [(args)], ...`: sub-loops, with arguments for a loop with parameters.
    Sub(Vec<(String, Vec<Arg>)>),
    AssignBy(Expr, Option<Expr>),
    Throttle(Expr, Vec<Expr>),
    Within(Expr),
    Refuse {
        action: String,
        args: Vec<(Option<String>, String)>,
        filter: Option<Expr>,
    },
    Cycle(Expr),
    /// `serves g, ...` (a loop's): the goals it serves, in order; its parent goal is the first one its mode has
    /// (the loop tree read from Taclang).
    Serves(Vec<String>),
    /// `runs name, ...` (a loop's): the rules and records whose proposals belong to the loop, the Taclang
    /// forms and the binding's Rust parts by their record names; `rest`: every record no other loop runs.
    Runs(Vec<String>),
    /// `wakes on e, ...` (a loop's): the events whose reaction wakes it for an early cycle, a P0-P1 reaction placed in
    /// the loop with nothing to do but wake it; an event no loop wakes on re-scores.
    Wakes(Vec<String>),
    Budget(Vec<(String, Expr)>),
    Goals(Vec<(String, Expr)>),
    Weights(Vec<(String, Expr)>),
    /// `spend R above e [for d] [unless C]` or `spend R when T [for d] [unless C]` (the root strategy's spend policy, one
    /// per spendable resource of the binding; check 70): R is unspent when its trigger (its stock above e, or the
    /// condition T) has held for d, except while the reserve C holds (a saving for a larger investment, munitions kept
    /// for a later threat). The runtime then raises `unspent(R)` and keeps the fact `unspent(R)` (`spend.rs`).
    Spend {
        resource: String,
        trigger: SpendTrigger,
        dur: Option<Expr>,
        unless: Option<Expr>,
    },
    /// observe, orient, decide, act, assess.
    Block(String, Vec<LoopItem>),
    /// `spawn K name [(args)] [for S] [budget {...}]` (a loop with parameters takes arguments).
    Spawn {
        kind: String,
        name: String,
        args: Vec<Arg>,
        for_: Option<Expr>,
        budget: Vec<(String, Expr)>,
    },
    Subtasks(Vec<(String, Expr)>),
    Ordering(Vec<(String, String)>),
    DepthMax(Expr),
    Temporal {
        kw: String,
        cond: Expr,
        within: Option<Expr>,
        then: Option<Expr>,
    },
    Checked(Vec<String>),
    /// allocate's clauses (pool, order, keep, take: an expression; give: open, its words; rest: a goal).
    Alloc(String, Option<Expr>),
    Gain(Expr),
    Threatens(Expr),
    /// `owns class C, ...` / `owns infra_class C, ...` (a rule's, a goal's or a reaction's; `taxonomy.rs`): the form's
    /// actions are these classes' logic (checks 72, 73, 74).
    Owns {
        infra: bool,
        classes: Vec<String>,
    },
    /// `tier T` (a rule's, a goal's or a reaction's; `tiers.rs`): the information tier a read of the binding that takes one
    /// and is written without it reads at; filled in at parsing, so the clause itself does nothing at run time.
    TierDefault(Tier),
    /// `query q(...): T kept = ...`: the runtime keeps the query's value per argument tuple (as an iterating query's)
    /// where it would evaluate it inline at every call, and check 68 charges its body once per distinct tuple (at most
    /// the tuples its parameters' kinds allow) rather than at every call.
    Kept,
    /// A started tactic's `squad MISSION, ...`: its instances are the squads of these missions (values of a text's
    /// enum); `squad_form` starts one, the squad commands and reads act on it.
    Squad(Vec<String>),
    Decl(Decl),
    /// A twin's clause (`twin.rs`): a rule's or a goal's `twin NAME [(args)]`, or a `twin` declaration's own clauses.
    /// The expansion right after parsing (`parse_all`) consumes them: no checker or compiler sees one.
    Twin(TwinClause),
}

/// The clauses of twins (`twin.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum TwinClause {
    /// On a rule or goal: `twin NAME [(args)]`, the declaration it follows and the job's arguments to it (none: the
    /// split copy only).
    Use { name: String, args: Vec<Expr> },
    /// A declaration's `split P`: the unit test whose negation `not P(x)` the copy reads as `P(x)`.
    Split(String),
    /// A declaration's `title "..."`: the copy's title (`{title}`: the job's, `{job}`: its name).
    Title(String),
    /// A declaration's `later "..."`: the declining copy's title (the same placeholders).
    Later(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    pub line: u32,
    pub c: C,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    Binding,
    Pattern,
    Rule,
    Goal,
    Reaction,
    Allocate,
    Strategy,
    Campaign,
    Tactic,
    Constraint,
    Method,
    Property,
    /// `define name [(params)]: type = expression;`: a shared pure definition.
    Define,
    /// `role name "..." { fill ...; max ...; yields ...; }`: a role and what may hold it.
    Role,
    /// `query name [(params)]: type = expression | arms`: a define cached per think and argument tuple and counted
    /// against the think's fuel.
    Query,
    /// `twin name(params) "..."` (`twin.rs`): a declaration from which a rule's or goal's `twin name(args)` clause
    /// generates its copies; consumed right after parsing (`parse_all`), so no later stage sees one.
    Twin,
}

impl FormKind {
    pub fn word(self) -> &'static str {
        match self {
            FormKind::Binding => "binding",
            FormKind::Pattern => "pattern",
            FormKind::Rule => "rule",
            FormKind::Goal => "goal",
            FormKind::Reaction => "reaction",
            FormKind::Allocate => "allocate",
            FormKind::Strategy => "strategy",
            FormKind::Campaign => "campaign",
            FormKind::Tactic => "tactic",
            FormKind::Constraint => "constraint",
            FormKind::Method => "method",
            FormKind::Property => "property",
            FormKind::Define => "define",
            FormKind::Role => "role",
            FormKind::Query => "query",
            FormKind::Twin => "twin",
        }
    }

    pub fn of(word: &str) -> Option<FormKind> {
        Some(match word {
            "binding" => FormKind::Binding,
            "pattern" => FormKind::Pattern,
            "rule" => FormKind::Rule,
            "goal" => FormKind::Goal,
            "reaction" => FormKind::Reaction,
            "allocate" => FormKind::Allocate,
            "strategy" => FormKind::Strategy,
            "campaign" => FormKind::Campaign,
            "tactic" => FormKind::Tactic,
            "constraint" => FormKind::Constraint,
            "method" => FormKind::Method,
            "property" => FormKind::Property,
            "define" => FormKind::Define,
            "role" => FormKind::Role,
            "query" => FormKind::Query,
            "twin" => FormKind::Twin,
            _ => return None,
        })
    }

    /// Forms that declare (a binding, a define, a role) rather than decide.
    pub fn declares(self) -> bool {
        matches!(
            self,
            FormKind::Binding
                | FormKind::Define
                | FormKind::Role
                | FormKind::Query
                | FormKind::Twin
        )
    }

    pub fn is_loop(self) -> bool {
        matches!(
            self,
            FormKind::Strategy | FormKind::Campaign | FormKind::Tactic
        )
    }
}

/// One form. A reaction's name is `on <event>`; its event's arguments and `at` are in `event`.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub kind: FormKind,
    pub name: String,
    pub title: Option<String>,
    pub params: Vec<String>,
    /// A loop's or a define's typed parameters (`tactic cover(F: boundary)`): (name, kind).
    pub typed: Vec<(String, String)>,
    pub event: Option<(String, Vec<Arg>, Option<Expr>)>,
    /// A method's task: `for task(params)`.
    pub task: Option<(String, Vec<String>)>,
    pub clauses: Vec<Clause>,
    pub line: u32,
}

impl Form {
    /// The first clause matching `f`.
    pub fn find<'a, T>(&'a self, f: impl Fn(&'a C) -> Option<T>) -> Option<T> {
        self.clauses.iter().find_map(|c| f(&c.c))
    }

    pub fn priority(&self) -> Option<u8> {
        self.find(|c| {
            if let C::Priority(p) = c {
                Some(*p)
            } else {
                None
            }
        })
    }

    pub fn holds(&self) -> Vec<&Hold> {
        self.clauses
            .iter()
            .filter_map(|c| if let C::Hold(h) = &c.c { Some(h) } else { None })
            .collect()
    }
}
