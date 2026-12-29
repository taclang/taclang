//! Which condition of a rule, goal or loop failed, and with which values.
//!
//! A program compiled under `Probing::begin(true)` wraps every lowered expression. Where the evaluating host gives a
//! `Probe` (`Host::probe`, `ProbeHost`), each evaluation of a wrapped expression is a node of a tree with its value;
//! the closure inside is the same one, so values and short-circuits are the same. Without the switch nothing is
//! wrapped. The tree is written as JSON (`Probe::form_record`, `Probe::part_record`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Map, Value};

use super::ast::{BinOp, Expr};
use super::compile::{Ex, Fault, Frame, Host, QueryState, ThinkCache, Val, QUERY_FUEL};

/// The most nodes a record keeps; the others are counted in `cut`.
pub const NODE_LIMIT: usize = 20_000;
/// The false elements of a set kept whether or not they are asked about.
const KEPT_FALSE: u32 = 3;

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
}

/// While held with `on`, this thread's compiles wrap their expressions for a `Probe`; dropping it restores what was
/// before. Off by default.
pub struct Probing(bool);

impl Probing {
    pub fn begin(on: bool) -> Probing {
        Probing(PROBING.with(|p| p.replace(on)))
    }

    pub(crate) fn on() -> bool {
        PROBING.with(Cell::get)
    }
}

impl Drop for Probing {
    fn drop(&mut self) {
        PROBING.with(|p| p.set(self.0))
    }
}

/// A node's fixed part, made at the lowering.
pub(crate) struct Meta {
    pub kind: &'static str,
    pub name: Option<Arc<str>>,
    pub line: u32,
    /// The expression as written; of a part its label.
    pub text: Arc<str>,
    /// A call of a define, a query or a local function, or the read of a parameterless define: the nodes after its
    /// arguments' are its body.
    pub body: bool,
    /// ... of a top-level define or query: a repeat with the same arguments and value is written once.
    pub shared: bool,
}

impl Meta {
    fn plain(kind: &'static str, line: u32, text: &str) -> Arc<Meta> {
        Arc::new(Meta {
            kind,
            name: None,
            line,
            text: text.into(),
            body: false,
            shared: false,
        })
    }

    /// A labelled part of a form.
    pub(crate) fn part(label: &str, line: u32) -> Arc<Meta> {
        Meta::plain("part", line, label)
    }

    /// The node of an expression; `None` where it has none of its own (a literal; a tier, whose inner has one).
    pub(crate) fn expr(e: &Expr, body: bool, shared: bool) -> Option<Arc<Meta>> {
        let mut name: Option<Arc<str>> = None;
        let kind = match e {
            Expr::Num { .. } | Expr::Tier { .. } => return None,
            Expr::Path { parts, .. } => {
                name = Some(parts.join(".").into());
                "path"
            }
            Expr::Call { name: n, .. } => {
                name = Some(n.as_str().into());
                "call"
            }
            Expr::Neg { .. } => "neg",
            Expr::Not { .. } => "not",
            Expr::Filter { .. } => "filter",
            Expr::Bin { op, .. } => match op {
                BinOp::And => "and",
                BinOp::Or => "or",
                BinOp::In => "in",
                BinOp::NotIn => "not in",
                op if op.compares() => "cmp",
                _ => "arith",
            },
            Expr::Quant { all: true, .. } => "every",
            Expr::Quant { all: false, .. } => "some",
            Expr::Agg { op, .. } => op.name(),
            Expr::Cond { .. } => "arms",
            Expr::Tuple { .. } => "tuple",
            Expr::Field { .. } => "field",
            Expr::Special { kw, .. } => {
                name = Some(kw.to_string().into());
                "special"
            }
            Expr::Set { .. } => "set",
            Expr::GroupOf { .. } => "group",
        };
        Some(Arc::new(Meta {
            kind,
            name,
            line: e.line(),
            text: super::dump::expr(e).into(),
            body,
            shared,
        }))
    }
}

/// What makes two nodes the same condition (the `fails` counts).
type Key = (&'static str, u32, Arc<str>);

fn key(m: &Meta) -> Key {
    (m.kind, m.line, m.text.clone())
}

/// A node's role under its parent (`as`), and of an argument its parameter's position (`p`).
type Mark = (&'static str, Option<u32>);

struct Node {
    meta: Arc<Meta>,
    val: Option<Result<Val, String>>,
    mark: Option<Mark>,
    /// The arm of an arms expression taken, from 1; 0: none.
    arm: u32,
    args: Vec<Val>,
    /// How many of `kids` are the arguments' nodes (a call with a body).
    nargs: usize,
    kids: Vec<Kid>,
    body: Option<Rc<Vec<Kid>>>,
    tally: Option<Box<Tally>>,
}

enum Kid {
    Node(Node),
    Elem(Elem),
}

struct Elem {
    of: Val,
    truth: Option<bool>,
    /// The element, or one inside it, is asked about.
    hit: bool,
    kids: Vec<Kid>,
}

/// A set's counts.
#[derive(Default)]
struct Tally {
    n: u64,
    yes: u64,
    no: u64,
    kept_false: u32,
    fails: Vec<(Key, u64)>,
    /// The failing conditions a kept element shows.
    shown: Vec<Key>,
}

impl Node {
    fn new(meta: Arc<Meta>, mark: Option<Mark>) -> Node {
        let set = matches!(meta.kind, "filter" | "some" | "every");
        Node {
            meta,
            val: None,
            mark,
            arm: 0,
            args: Vec::new(),
            nargs: 0,
            kids: Vec::new(),
            body: None,
            tally: set.then(Box::default),
        }
    }

    fn size(&self) -> u64 {
        fn of(kids: &[Kid]) -> u64 {
            kids.iter()
                .map(|k| match k {
                    Kid::Node(n) => n.size(),
                    Kid::Elem(e) => of(&e.kids),
                })
                .sum()
        }
        1 + of(&self.kids) + self.body.as_ref().map_or(0, |b| of(b))
    }
}

/// The nodes of a list of kids.
fn nodes(kids: &[Kid]) -> impl Iterator<Item = &Node> {
    kids.iter().filter_map(|k| match k {
        Kid::Node(n) => Some(n),
        Kid::Elem(_) => None,
    })
}

/// A tree `first_fail` walks: as built, or as written.
trait Tree: Sized {
    fn kind(&self) -> &'static str;
    fn mark(&self) -> &'static str;
    /// Its node children (no elements); a call's arguments, then its body.
    fn parts(&self) -> Vec<&Self>;
    /// The node itself as a failing condition.
    fn own(&self) -> Vec<(u32, Key)>;
}

/// The conditions that made a false node false: `and` its last child (the last read), `or` each child's, arms the value
/// of the arm taken, `not` its child, a call its body (never an argument), a part or a form its last; else the node.
fn first_fail<T: Tree>(n: &T, out: &mut Vec<(u32, Key)>) {
    let parts = n.parts();
    let into = match n.kind() {
        "and" | "part" | "form" => parts.last().copied(),
        "or" => {
            if parts.is_empty() {
                out.extend(n.own());
            }
            for c in parts {
                first_fail(c, out);
            }
            return;
        }
        "arms" => parts.iter().copied().find(|c| c.mark() == "then"),
        "not" => {
            out.extend(parts.first().map_or_else(|| n.own(), |c| c.own()));
            return;
        }
        "call" | "path" => parts.iter().rev().copied().find(|c| c.mark() == "body"),
        _ => None,
    };
    match into {
        Some(c) => first_fail(c, out),
        None => out.extend(n.own()),
    }
}

impl Tree for Node {
    fn kind(&self) -> &'static str {
        self.meta.kind
    }
    fn mark(&self) -> &'static str {
        self.mark.map_or("", |m| m.0)
    }
    fn parts(&self) -> Vec<&Node> {
        nodes(&self.kids)
            .chain(self.body.iter().flat_map(|b| nodes(b)))
            .collect()
    }
    fn own(&self) -> Vec<(u32, Key)> {
        vec![(0, key(&self.meta))]
    }
}

enum Open {
    /// A node being evaluated; a part taken back out of its parent knows its place there.
    Node(Node, Option<usize>),
    Elem(Elem),
}

/// A call's arguments and value.
type CallKey = (Arc<str>, Vec<Val>);

/// A define's or query's body as it ran, with its value.
type Body = (Rc<Vec<Kid>>, Result<Val, String>);

struct State {
    stack: Vec<Open>,
    mark: Option<Mark>,
    /// The bodies of the top-level defines and queries run so far (a later read may find its value cached).
    bodies: BTreeMap<CallKey, Body>,
    /// Some element was asked about.
    seen: bool,
}

/// One evaluation's tree, under construction.
pub struct Probe {
    focus: Vec<Val>,
    state: RefCell<State>,
}

/// What a record holds of a tree.
#[derive(Debug, Clone)]
pub struct Record {
    pub tree: Value,
    /// The nodes (`i`) that failed first.
    pub first: Vec<u32>,
    /// Nodes left out past `NODE_LIMIT`.
    pub cut: u64,
}

fn outcome(v: &Result<Val, Fault>) -> Result<Val, String> {
    match v {
        Ok(v) => Ok(v.clone()),
        Err(f) => Err(f.msg.clone()),
    }
}

impl Probe {
    /// `focus`: the values whose elements are kept whole.
    pub fn new(focus: Vec<Val>) -> Probe {
        let root = Node::new(Meta::plain("part", 0, ""), None);
        Probe {
            focus,
            state: RefCell::new(State {
                stack: vec![Open::Node(root, None)],
                mark: None,
                bodies: BTreeMap::new(),
                seen: false,
            }),
        }
    }

    fn asked(&self, v: &Val) -> bool {
        self.focus.contains(v) || matches!(v, Val::Tuple(xs) if xs.iter().any(|x| self.asked(x)))
    }

    fn open(&self, meta: Arc<Meta>) {
        let mut s = self.state.borrow_mut();
        let mark = s.mark.take();
        s.stack.push(Open::Node(Node::new(meta, mark), None));
    }

    fn close(&self, v: &Result<Val, Fault>) {
        let mut s = self.state.borrow_mut();
        let s = &mut *s;
        if s.stack.len() < 2 {
            return;
        }
        let Some(Open::Node(mut node, _)) = s.stack.pop() else {
            return;
        };
        let val = outcome(v);
        if node.meta.body {
            let at = node.nargs.min(node.kids.len());
            let mut body = node.kids.split_off(at);
            for k in &mut body {
                if let Kid::Node(n) = k {
                    n.mark = Some(("body", None));
                }
            }
            let call = node
                .meta
                .shared
                .then(|| node.meta.name.clone())
                .flatten()
                .map(|n| (n, node.args.clone()));
            if !body.is_empty() {
                let body = Rc::new(body);
                if let Some(call) = call {
                    s.bodies.insert(call, (body.clone(), val.clone()));
                }
                node.body = Some(body);
            } else if let Some((body, v)) = call.and_then(|c| s.bodies.get(&c)) {
                if *v == val {
                    node.body = Some(body.clone());
                }
            }
        }
        node.val = Some(val);
        push(&mut s.stack, Kid::Node(node));
    }

    fn set_mark(&self, mark: Option<Mark>) {
        self.state.borrow_mut().mark = mark;
    }

    /// An argument's value, noted at the call being evaluated.
    fn arg(&self, v: &Val) {
        if let Some(Open::Node(n, _)) = self.state.borrow_mut().stack.last_mut() {
            n.args.push(v.clone());
            n.nargs = n.kids.len();
        }
    }

    /// The arm taken, noted at the arms node being evaluated.
    fn arm(&self, n: u32) {
        if let Some(Open::Node(node, _)) = self.state.borrow_mut().stack.last_mut() {
            node.arm = n;
        }
    }

    /// Opens a labelled part: the one of this label and line already under the open node, else a new one (so the
    /// elements of an `each` gather in one).
    pub(crate) fn part_open(&self, meta: Arc<Meta>) {
        let mut s = self.state.borrow_mut();
        let found = match s.stack.last_mut() {
            Some(Open::Node(top, _)) => top
                .kids
                .iter()
                .position(|k| {
                    matches!(k, Kid::Node(n) if n.meta.kind == "part" && n.meta.line == meta.line
                        && n.meta.text == meta.text)
                })
                .map(|i| (top.kids.remove(i), i)),
            _ => None,
        };
        let open = match found {
            Some((Kid::Node(n), i)) => Open::Node(n, Some(i)),
            _ => Open::Node(Node::new(meta, None), None),
        };
        s.stack.push(open);
    }

    pub(crate) fn part_close(&self, v: &Result<Val, Fault>) {
        let mut s = self.state.borrow_mut();
        if s.stack.len() < 2 {
            return;
        }
        let Some(Open::Node(mut node, at)) = s.stack.pop() else {
            return;
        };
        node.val = Some(outcome(v));
        match (at, s.stack.last_mut()) {
            (Some(i), Some(Open::Node(top, _))) => {
                let i = i.min(top.kids.len());
                top.kids.insert(i, Kid::Node(node));
            }
            _ => push(&mut s.stack, Kid::Node(node)),
        }
    }

    /// Opens the element of value `of` of the set or part being evaluated.
    pub(crate) fn elem_open(&self, of: Val) {
        let hit = self.asked(&of);
        let mut s = self.state.borrow_mut();
        s.seen |= hit;
        s.stack.push(Open::Elem(Elem {
            of,
            truth: None,
            hit,
            kids: Vec::new(),
        }));
    }

    /// Closes the element: kept whole where it (or one inside) is asked about, or where it is among the first false
    /// ones or the first to show its failing condition; else counted only. `truth`: `None` for a value's element.
    pub(crate) fn elem_close(&self, truth: Option<bool>) {
        let mut s = self.state.borrow_mut();
        if s.stack.len() < 2 {
            return;
        }
        let Some(Open::Elem(mut e)) = s.stack.pop() else {
            return;
        };
        e.truth = truth;
        let hit = e.hit;
        let Some(Open::Node(parent, _)) = s.stack.last_mut() else {
            return;
        };
        let mut failed: Vec<Key> = Vec::new();
        if truth == Some(false) {
            let mut at = Vec::new();
            if let Some(last) = nodes(&e.kids).last() {
                first_fail(last, &mut at);
            }
            failed = at.into_iter().map(|a| a.1).collect();
            if failed.is_empty() {
                failed.push(key(&parent.meta));
            }
            failed.sort();
            failed.dedup();
        }
        let t = parent.tally.get_or_insert_with(Box::default);
        t.n += 1;
        match truth {
            Some(true) => t.yes += 1,
            Some(false) => t.no += 1,
            None => {}
        }
        for k in &failed {
            match t.fails.iter_mut().find(|f| f.0 == *k) {
                Some(f) => f.1 += 1,
                None => t.fails.push((k.clone(), 1)),
            }
        }
        let faulted = nodes(&e.kids).any(|n| matches!(n.val, Some(Err(_))));
        let unshown = failed.iter().any(|k| !t.shown.contains(k));
        if hit || faulted || (truth == Some(false) && (t.kept_false < KEPT_FALSE || unshown)) {
            if truth == Some(false) {
                t.kept_false += 1;
                for k in failed {
                    if !t.shown.contains(&k) {
                        t.shown.push(k);
                    }
                }
            }
            parent.kids.push(Kid::Elem(e));
        }
        if hit {
            if let Some(outer) = s.stack.iter_mut().rev().find_map(|o| match o {
                Open::Elem(e) => Some(e),
                Open::Node(..) => None,
            }) {
                outer.hit = true;
            }
        }
    }

    /// Where a form stops without an expression: a part `label` holding a node of the same kind; `of`: the instance's
    /// key where the form has an `each`.
    pub(crate) fn note(&self, label: &'static str, text: &str, line: u32, v: Val, of: Option<Val>) {
        self.part_open(Meta::part(label, line));
        let each = of.is_some();
        if let Some(of) = of {
            self.elem_open(of);
        }
        let mut node = Node::new(Meta::plain(label, line, text), None);
        node.val = Some(Ok(v));
        push(&mut self.state.borrow_mut().stack, Kid::Node(node));
        if each {
            self.elem_close(Some(false));
        }
        self.part_close(&Ok(Val::Bool(false)));
    }

    /// Was some element asked about?
    pub fn focus_seen(&self) -> bool {
        self.state.borrow().seen
    }

    /// Did the form's own `when` (not one per element of its `each`) not hold?
    pub fn when_false(&self) -> bool {
        let s = self.state.borrow();
        let Some(Open::Node(root, _)) = s.stack.first() else {
            return false;
        };
        let found = nodes(&root.kids).any(|n| {
            &*n.meta.text == "when"
                && n.meta.kind == "part"
                && n.tally.is_none()
                && matches!(n.val, Some(Ok(Val::Bool(false) | Val::None)))
        });
        found
    }

    /// The tree of a form's evaluation: `{"k": "form", "name": ..., "c": [its parts]}`. `show`: a value as JSON.
    pub fn form_record(&self, form: &str, show: &dyn Fn(&Val) -> Value) -> Record {
        let s = self.state.borrow();
        let mut e = Emit::new();
        let meta = Arc::new(Meta {
            kind: "form",
            name: Some(form.into()),
            line: 0,
            text: "".into(),
            body: false,
            shared: false,
        });
        let mut out = e.blank(meta);
        if let Some(Open::Node(root, _)) = s.stack.first() {
            // (What a goal computes beside its conditions, the score and the counts, is no part of it.)
            for n in
                nodes(&root.kids).filter(|n| n.meta.kind == "part" || matches!(n.val, Some(Err(_))))
            {
                if let Some(n) = e.node(n) {
                    out.kids.push(OutKid::Node(n));
                }
            }
        }
        let first = form_first(&out);
        Record {
            tree: json(&out, show),
            first,
            cut: e.cut,
        }
    }

    /// The tree of one loop expression's evaluation: its node, or a part `label` of several. `failed`: what it
    /// gave did not hold (false, no value, a fault), so `first` names why.
    pub fn part_record(&self, label: &str, failed: bool, show: &dyn Fn(&Val) -> Value) -> Record {
        let s = self.state.borrow();
        let mut e = Emit::new();
        let mut roots = Vec::new();
        if let Some(Open::Node(root, _)) = s.stack.first() {
            roots = nodes(&root.kids).collect();
        }
        let out = match roots.as_slice() {
            [one] => e.node(one).unwrap_or_else(|| e.blank(Meta::part(label, 0))),
            several => {
                let mut out = e.blank(Meta::part(label, 0));
                for n in several {
                    if let Some(n) = e.node(n) {
                        out.kids.push(OutKid::Node(n));
                    }
                }
                out
            }
        };
        let mut at = Vec::new();
        if failed && (out.val.is_some() || !out.kids.is_empty()) {
            first_fail(&out, &mut at);
        }
        Record {
            tree: json(&out, show),
            first: ids(at),
            cut: e.cut,
        }
    }
}

fn push(stack: &mut [Open], k: Kid) {
    match stack.last_mut() {
        Some(Open::Node(n, _)) => n.kids.push(k),
        Some(Open::Elem(e)) => e.kids.push(k),
        None => {}
    }
}

fn ids(at: Vec<(u32, Key)>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for (i, _) in at {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

/// The conditions that failed first in a call, each with its node's number.
type Failed = Vec<(u32, Key)>;

/// A tally's three counts and the keys it names with their counts.
type TallyOut = (u64, u64, u64, Vec<(Key, u64)>);

/// A node as written: numbered, within the limit, a repeated call without its body.
struct Out {
    id: u32,
    meta: Arc<Meta>,
    val: Option<Result<Val, String>>,
    mark: Option<Mark>,
    arm: u32,
    args: Vec<Val>,
    tally: Option<TallyOut>,
    /// The call written before, and the conditions that failed first in it.
    same: Option<(u32, Failed)>,
    kids: Vec<OutKid>,
}

enum OutKid {
    Node(Out),
    Elem {
        of: Val,
        truth: Option<bool>,
        hit: bool,
        kids: Vec<Out>,
    },
}

impl Tree for Out {
    fn kind(&self) -> &'static str {
        self.meta.kind
    }
    fn mark(&self) -> &'static str {
        self.mark.map_or("", |m| m.0)
    }
    fn parts(&self) -> Vec<&Out> {
        self.kids
            .iter()
            .filter_map(|k| match k {
                OutKid::Node(n) => Some(n),
                OutKid::Elem { .. } => None,
            })
            .collect()
    }
    fn own(&self) -> Vec<(u32, Key)> {
        match &self.same {
            Some((_, at)) => at.clone(),
            None => vec![(self.id, key(&self.meta))],
        }
    }
}

/// The false elements of a node: (asked about, its last node).
fn false_elems(n: &Out) -> impl Iterator<Item = (bool, Option<&Out>)> {
    n.kids.iter().filter_map(|k| match k {
        OutKid::Elem {
            truth: Some(false),
            hit,
            kids,
            ..
        } => Some((*hit, kids.last())),
        _ => None,
    })
}

/// A form's first failing nodes: of the elements asked about; else of the first part without elements that did not
/// hold; else of every false element kept.
fn form_first(form: &Out) -> Vec<u32> {
    let parts = form.parts();
    let mut at = Vec::new();
    for p in &parts {
        for (hit, last) in false_elems(p) {
            if let (true, Some(n)) = (hit, last) {
                first_fail(n, &mut at);
            }
        }
    }
    if at.is_empty() {
        let stopped = parts.iter().find(|p| {
            p.tally.is_none() && matches!(p.val, Some(Err(_) | Ok(Val::Bool(false) | Val::None)))
        });
        if let Some(p) = stopped {
            first_fail(*p, &mut at);
        }
    }
    if at.is_empty() {
        for p in &parts {
            for (_, last) in false_elems(p) {
                if let Some(n) = last {
                    first_fail(n, &mut at);
                }
            }
        }
    }
    ids(at)
}

/// A written call's name, arguments and value.
type WrittenKey = (Arc<str>, Vec<Val>, Result<Val, String>);

struct Emit {
    next: u32,
    cut: u64,
    /// Calls written: (name, arguments, value) -> (its `i`, what failed first in it).
    seen: BTreeMap<WrittenKey, (u32, Failed)>,
}

impl Emit {
    fn new() -> Emit {
        Emit {
            next: 0,
            cut: 0,
            seen: BTreeMap::new(),
        }
    }

    fn blank(&mut self, meta: Arc<Meta>) -> Out {
        self.next += 1;
        Out {
            id: self.next,
            meta,
            val: None,
            mark: None,
            arm: 0,
            args: Vec::new(),
            tally: None,
            same: None,
            kids: Vec::new(),
        }
    }

    fn node(&mut self, n: &Node) -> Option<Out> {
        if self.next as usize >= NODE_LIMIT {
            self.cut += n.size();
            return None;
        }
        let mut out = self.blank(n.meta.clone());
        // (A part with elements has no value of its own.)
        if n.meta.kind != "part" || n.tally.is_none() {
            out.val.clone_from(&n.val);
        }
        out.mark = n.mark;
        out.arm = n.arm;
        out.args.clone_from(&n.args);
        out.tally = n
            .tally
            .as_ref()
            .map(|t| (t.n, t.yes, t.no, t.fails.clone()));
        let call = match (&n.meta.name, &n.val) {
            (Some(name), Some(v)) if n.meta.shared && n.body.is_some() => {
                Some((name.clone(), n.args.clone(), v.clone()))
            }
            _ => None,
        };
        if let Some(first) = call.as_ref().and_then(|c| self.seen.get(c)) {
            out.same = Some(first.clone());
            return Some(out);
        }
        let body = n.body.as_ref().map_or(&[][..], |b| &b[..]);
        for k in n.kids.iter().chain(body) {
            match k {
                Kid::Node(c) => {
                    if let Some(c) = self.node(c) {
                        out.kids.push(OutKid::Node(c));
                    }
                }
                Kid::Elem(e) => {
                    let mut kids = Vec::new();
                    for c in nodes(&e.kids) {
                        kids.extend(self.node(c));
                    }
                    out.kids.push(OutKid::Elem {
                        of: e.of.clone(),
                        truth: e.truth,
                        hit: e.hit,
                        kids,
                    });
                }
            }
        }
        if let Some(call) = call {
            let mut at = Vec::new();
            first_fail(&out, &mut at);
            self.seen.insert(call, (out.id, at));
        }
        Some(out)
    }
}

fn json(n: &Out, show: &dyn Fn(&Val) -> Value) -> Value {
    let part = n.meta.kind == "part";
    let mut m = Map::new();
    m.insert("i".into(), n.id.into());
    m.insert("k".into(), n.meta.kind.into());
    if part {
        m.insert("label".into(), (*n.meta.text).into());
    }
    if let Some(name) = &n.meta.name {
        m.insert("name".into(), (**name).into());
    }
    if n.meta.line > 0 {
        m.insert("line".into(), n.meta.line.into());
    }
    if !part && !n.meta.text.is_empty() {
        m.insert("text".into(), (*n.meta.text).into());
    }
    if !n.args.is_empty() {
        m.insert("args".into(), n.args.iter().map(show).collect());
    }
    match &n.val {
        Some(Ok(v)) => {
            m.insert("v".into(), show(v));
        }
        Some(Err(e)) => {
            m.insert("fault".into(), e.as_str().into());
        }
        None => {}
    }
    if let Some((mark, p)) = n.mark {
        m.insert("as".into(), mark.into());
        if let Some(p) = p {
            m.insert("p".into(), p.into());
        }
    }
    if n.arm > 0 {
        m.insert("arm".into(), n.arm.into());
    }
    if let Some((count, yes, no, fails)) = &n.tally {
        m.insert("n".into(), (*count).into());
        m.insert("true".into(), (*yes).into());
        m.insert("false".into(), (*no).into());
        // The counts stand at the node of a kept element that shows the condition; else at the set's own.
        let mut at: BTreeMap<&Key, u32> = BTreeMap::new();
        let mut shown = Vec::new();
        for (_, last) in false_elems(n) {
            if let Some(last) = last {
                first_fail(last, &mut shown);
            }
        }
        for (i, k) in &shown {
            at.entry(k).or_insert(*i);
        }
        let mut counts: BTreeMap<u32, u64> = BTreeMap::new();
        for (k, c) in fails {
            *counts
                .entry(at.get(k).copied().unwrap_or(n.id))
                .or_insert(0) += c;
        }
        let counts: Map<String, Value> = counts
            .into_iter()
            .map(|(i, c)| (i.to_string(), c.into()))
            .collect();
        m.insert("fails".into(), Value::Object(counts));
    }
    if let Some((first, _)) = &n.same {
        m.insert("same_as".into(), (*first).into());
    }
    if !n.kids.is_empty() {
        let c: Vec<Value> = n
            .kids
            .iter()
            .map(|k| match k {
                OutKid::Node(n) => json(n, show),
                OutKid::Elem { of, kids, .. } => {
                    let mut e = Map::new();
                    e.insert("of".into(), show(of));
                    e.insert("c".into(), kids.iter().map(|n| json(n, show)).collect());
                    Value::Object(e)
                }
            })
            .collect();
        m.insert("c".into(), Value::Array(c));
    }
    Value::Object(m)
}

// ------------------------------------------------------------------ the wrappers of the lowered closures

/// The closure `x` as a node.
pub(crate) fn node(meta: Arc<Meta>, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            p.open(meta.clone());
            let r = x(fr, h);
            p.close(&r);
            r
        }
    })
}

/// The closure `x` with its node marked `mark`.
pub(crate) fn marked(mark: &'static str, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            p.set_mark(Some((mark, None)));
            let r = x(fr, h);
            p.set_mark(None);
            r
        }
    })
}

/// A call's argument at position `at`: its node marked, its value noted at the call.
pub(crate) fn argument(at: u32, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            p.set_mark(Some(("arg", Some(at))));
            let r = x(fr, h);
            p.set_mark(None);
            if let Ok(v) = &r {
                p.arg(v);
            }
            r
        }
    })
}

/// The condition of the arm `n` (from 1) of an arms expression.
pub(crate) fn arm_if(n: u32, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            p.set_mark(Some(("if", None)));
            let r = x(fr, h);
            p.set_mark(None);
            if matches!(r, Ok(Val::Bool(true))) {
                p.arm(n);
            }
            r
        }
    })
}

/// The value of the arm `n`; `otherwise`: it has no condition, so reading it takes it.
pub(crate) fn arm_then(n: u32, otherwise: bool, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            if otherwise {
                p.arm(n);
            }
            p.set_mark(Some(("then", None)));
            let r = x(fr, h);
            p.set_mark(None);
            r
        }
    })
}

/// What makes an element true.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Truth {
    /// The condition holds.
    Cond,
    /// The `where` definition gives a value.
    Def,
    /// Nothing: a value's element.
    Value,
}

/// A condition or value read once per element, the element's values in `slots`.
pub(crate) fn element(slots: Vec<usize>, truth: Truth, x: Ex) -> Ex {
    Box::new(move |fr: &mut Frame, h: &dyn Host| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            let of = match slots.as_slice() {
                [s] => fr.slots[fr.base + s].clone(),
                ss => Val::Tuple(ss.iter().map(|s| fr.slots[fr.base + s].clone()).collect()),
            };
            p.elem_open(of);
            let r = x(fr, h);
            p.elem_close(match (&r, truth) {
                (Ok(v), Truth::Cond) => Some(*v == Val::Bool(true)),
                (Ok(v), Truth::Def) => Some(*v != Val::None),
                _ => None,
            });
            r
        }
    })
}

/// A labelled part of a form.
pub(crate) fn part(meta: Arc<Meta>, x: Ex) -> Ex {
    Box::new(move |fr, h| match h.probe() {
        None => x(fr, h),
        Some(p) => {
            p.part_open(meta.clone());
            let r = x(fr, h);
            p.part_close(&r);
            r
        }
    })
}

// ------------------------------------------------------------------ the host

/// A host whose evaluations are recorded: every call the inner host's, but no think cache (every read is evaluated
/// here), a query state of its own (a question spends nothing of the think's fuel) and no decision-input log.
pub struct ProbeHost<'a> {
    pub inner: &'a dyn Host,
    probe: Probe,
    queries: QueryState,
}

impl<'a> ProbeHost<'a> {
    pub fn new(inner: &'a dyn Host, focus: Vec<Val>) -> ProbeHost<'a> {
        let queries = QueryState::default();
        queries.fuel.set(QUERY_FUEL * 100);
        queries.begin(inner.now());
        ProbeHost {
            inner,
            probe: Probe::new(focus),
            queries,
        }
    }

    /// What was recorded.
    pub fn tree(&self) -> &Probe {
        &self.probe
    }
}

impl Host for ProbeHost<'_> {
    fn inner(&self) -> Option<&dyn Host> {
        Some(self.inner)
    }
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.inner.query(id, args)
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        self.inner.field(obj, id)
    }
    fn fact(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.inner.fact(id, args)
    }
    fn now(&self) -> i64 {
        self.inner.now()
    }
    fn instance(&self, goal: &str, key: &Val) -> (bool, Option<i64>) {
        self.inner.instance(goal, key)
    }
    fn queries(&self) -> Option<&QueryState> {
        Some(&self.queries)
    }
    fn view_cache(&self) -> Option<&QueryState> {
        Some(&self.queries)
    }
    fn think_cache(&self) -> Option<&ThinkCache> {
        None
    }
    fn cache_versions(&self) -> Option<(u64, u64)> {
        None
    }
    fn probe(&self) -> Option<&Probe> {
        Some(&self.probe)
    }
    fn inputs(&self) -> Option<&super::inputs::InputLog> {
        None
    }
}
