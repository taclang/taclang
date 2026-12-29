//! The decision-input log (docs/INTERPRETER.md, "The host"): what a decision read, with the values it saw.
//!
//! A host that wants to show why a form decided as it did hands the evaluation an `InputLog` (through `Host::inputs`,
//! most simply by wrapping its host in an `InputHost` for that one evaluation). While the log is there, the compiled
//! closures note each **named** read the evaluation made, with its arguments and the value it gave:
//!
//! - every text query (`query q(...)`), a cached answer included, and every define (`define d ...`: a parameterless one
//!   where it is computed, one with parameters per call), up to `depth` levels inside other text queries and defines;
//! - the facts (`blob_out(P)`) and the binding's queries (`own(combat)`, `dist(A, B)`) the form reads itself, not those
//!   inside a text query or a define (those are the query's own business, and there are many: a filter over the places
//!   of a map reads a fact per place).
//!
//! Each distinct read (kind, name, arguments) is kept once, at its first read, in the order the reads started (an outer
//! query before the queries it calls); its `depth` is how many text queries and defines it sits inside. At most `max`
//! are kept; further distinct reads are only counted (`InputLog::take`). The log changes no value and no evaluation
//! order: a short-circuited `and` reads nothing more than it does without a log, so a read that is not in the log did
//! not decide.
//!
//! Without a log (`Host::inputs` is `None`, the default) the closures only ask for it: one call per named read.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::sync::Arc;

use super::compile::{Host, Val};

/// What kind of read an input is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InputKind {
    /// A text query (`query`).
    Query,
    /// A define of the texts, the binding or the library.
    Define,
    /// A fact (a mark the host keeps).
    Fact,
    /// A query of the binding, read by the form itself (not inside a text query or a define).
    Binding,
}

impl InputKind {
    /// The word a trace names it by.
    pub fn word(&self) -> &'static str {
        match self {
            InputKind::Query => "query",
            InputKind::Define => "define",
            InputKind::Fact => "fact",
            InputKind::Binding => "binding",
        }
    }
}

/// One read of a decision: its kind, name and arguments, the value it gave (`None`: it faulted), and how many text
/// queries and defines it sat inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub kind: InputKind,
    pub name: Arc<str>,
    pub args: Vec<Val>,
    pub value: Option<Val>,
    pub depth: u32,
}

/// A read's identity: its kind, name and arguments.
type ReadKey = (InputKind, Arc<str>, Vec<Val>);

/// The reads of one evaluation (see the module's text). Interior mutability: the closures see the host by `&`.
#[derive(Debug)]
pub struct InputLog {
    max: usize,
    deepest: u32,
    kept: RefCell<Vec<Input>>,
    over: RefCell<BTreeSet<ReadKey>>,
    depth: Cell<u32>,
}

impl InputLog {
    /// A log that keeps at most `max` distinct reads, text queries and defines down to `depth` levels inside others (0:
    /// only those the form reads itself).
    pub fn new(max: usize, depth: u32) -> InputLog {
        InputLog {
            max,
            deepest: depth,
            kept: RefCell::new(Vec::new()),
            over: RefCell::new(BTreeSet::new()),
            depth: Cell::new(0),
        }
    }

    /// The reads kept, in the order they started, and how many further distinct reads were not kept. Empties the log.
    pub fn take(&self) -> (Vec<Input>, usize) {
        self.depth.set(0);
        let over = std::mem::take(&mut *self.over.borrow_mut()).len();
        (std::mem::take(&mut *self.kept.borrow_mut()), over)
    }

    /// Notes the start of a read; its place in the log where it is a new one kept (`close` gives it its value).
    pub(crate) fn open(&self, kind: InputKind, name: &Arc<str>, args: &[Val]) -> Option<usize> {
        let depth = self.depth.get();
        let deepest = match kind {
            InputKind::Query | InputKind::Define => self.deepest,
            InputKind::Fact | InputKind::Binding => 0,
        };
        if depth > deepest {
            return None;
        }
        let mut kept = self.kept.borrow_mut();
        if kept
            .iter()
            .any(|i| i.kind == kind && i.name == *name && i.args == args)
        {
            return None;
        }
        if kept.len() >= self.max {
            self.over
                .borrow_mut()
                .insert((kind, name.clone(), args.to_vec()));
            return None;
        }
        kept.push(Input {
            kind,
            name: name.clone(),
            args: args.to_vec(),
            value: None,
            depth,
        });
        Some(kept.len() - 1)
    }

    /// The value of a read `open` kept (`None`: it faulted).
    pub(crate) fn close(&self, at: Option<usize>, value: Option<&Val>) {
        if let Some(i) = at {
            if let Some(e) = self.kept.borrow_mut().get_mut(i) {
                e.value = value.cloned();
            }
        }
    }

    /// A read with nothing inside it (a fact, a binding's query): opened and closed at once.
    pub(crate) fn note(&self, kind: InputKind, name: &Arc<str>, args: &[Val], value: Option<&Val>) {
        let at = self.open(kind, name, args);
        self.close(at, value);
    }

    /// Runs `f` (a text query's or a define's body) one level deeper.
    pub(crate) fn inside<T>(&self, f: impl FnOnce() -> T) -> T {
        self.depth.set(self.depth.get() + 1);
        let v = f();
        self.depth.set(self.depth.get().saturating_sub(1));
        v
    }
}

/// A host with a decision-input log: every call the inner host's, and `inputs()` the log.
pub struct InputHost<'a> {
    pub inner: &'a dyn Host,
    pub log: &'a InputLog,
}

impl Host for InputHost<'_> {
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
    /// None: a logged form evaluates its queries itself, so the log names every read.
    fn think_cache(&self) -> Option<&super::compile::ThinkCache> {
        None
    }
    /// None, as `think_cache`: a logged form evaluates its queries itself.
    fn cache_versions(&self) -> Option<(u64, u64)> {
        None
    }
    fn inputs(&self) -> Option<&InputLog> {
        Some(self.log)
    }
}
