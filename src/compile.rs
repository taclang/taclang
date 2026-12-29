//! Taclang's executable form: **closure compilation** (docs/INTERPRETER.md "Executing"). A
//! checked form is lowered once into nested Rust closures over a frame of local slots; a think only
//! calls them. Every node keeps its source line for its faults.
//!
//! Determinism by construction:
//! - numbers are fixed point, thousandths (`MILLI`), in `i64`; `*` and `/` round toward zero in
//!   `i128`; no float is computed at run time (parameters are converted once, at compile time, by
//!   the binding's precision rule, `HostTable::precision`);
//! - sets come from the host in ascending order (its contract) and are iterated in that order;
//!   `argmax`/`argmin` keep the first of equal keys;
//! - nothing reads a clock, a hash map's order or a random source: a draw is a counter-based hash of the host's seed,
//!   the draw's site and its key (`draw_hash`); the math functions (`sqrt`, `pow`, `exp`, `log`) use only IEEE basic
//!   operations, which round exactly, and round to thousandths.
//!
//! What runs: reactions (`on event(...)`: `when` and `do` with marks and actions), goals (`each`, `when`, `where`,
//! `score`, `wants` (also `none`), `min`, `cooldown ... per`, `do`, `priority as X`, the allocation's clauses), rules
//! and constraints (`scope`, `each`, `when`, `where`, `do`, `refuse`, `fix`; their holds and claims are the runtime's),
//! the loops' clauses (`tree.rs`, `assess.rs`), response tables (`tables.rs`), and the top-level defines and text
//! queries a host calls. In their expressions: defines, text queries, membership, set literals, enum values and
//! `section.level.key`; in `do`: guarded (`if C`, `otherwise`) and repeated (`for x in S`) actions. A form with
//! anything else is checked, but reported "not executable" with why.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;
use std::time::Instant;

use super::ast::*;
use super::binding::{time_unit_s, Binding, DefineDecl, Dim};
use super::check::EventSig;
use super::inputs::InputKind;
use super::parse::TaskWord;
use super::probe;

mod assess;
mod tables;
pub use assess::{
    constant, expr_text, func as loop_func, kinds as situation_kinds, metric_func, outcomes, plan,
};
pub use tables::{band_func, table};

/// Fixed point: a number is held as thousandths.
pub const MILLI: i64 = 1000;

/// The `Val::Ent` kind of an information tier (`seen` 0, `remembered` 1, `believed` 2).
pub const TIER_KIND: u16 = u16::MAX;
/// The `Val::Ent` kind of a binding's enum value (`nothing`, `conquer`): its code (`Binding::enum_code`).
pub const ENUM_KIND: u16 = u16::MAX - 1;
/// The `Val::Ent` kind of a binding's special ability named as a value (`ready(S, blast)`, `use(S, blast, at:
/// T)`): its index among the binding's abilities in name order.
pub const ABILITY_KIND: u16 = u16::MAX - 2;

/// A value at run time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Val {
    /// A number in thousandths of its canonical unit (the binding's precision: a host may hold time in
    /// ticks, a currency in whole units).
    Num(i64),
    Bool(bool),
    /// A thing of the binding: (its kind's index in the host table, its id).
    Ent(u16, i64),
    Tuple(Vec<Val>),
    Set(Arc<Vec<Val>>),
    /// No value (an `argmin` over an empty set, an unmarked fact of a non-bool type).
    None,
}

impl Val {
    pub fn num(&self) -> Option<i64> {
        if let Val::Num(n) = self {
            Some(*n)
        } else {
            None
        }
    }

    pub fn ent(&self) -> Option<i64> {
        if let Val::Ent(_, n) = self {
            Some(*n)
        } else {
            None
        }
    }
}

/// A run-time fault: the source line and what went wrong (a division by zero, a missing value, a
/// host refusal). The caller handles it (typically the form decides nothing that think).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub line: u32,
    pub msg: String,
}

type Res<T> = Result<T, Fault>;

/// A read of a loop per element's instances by the loop's name (`live`, `live_keys`, `ended_as`, `ended_s`,
/// `started_s`, `last_started_s`, `task_of`, `instance_of`): which read it is (`Age`: `started_s()` with no arguments,
/// the evaluating instance's age).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRead {
    Live,
    LiveKeys,
    EndedAs(Outcome),
    EndedS,
    StartedS,
    LastStartedS,
    Age,
    TaskOf,
    InstanceOf,
    /// `key_of(J, T)`: J's key where J is an instance of T (the key value is the read's argument, the task).
    KeyOf,
    /// `task_left_s(U, T)`: the seconds since the unit U last stopped being a member of an instance of T (the key value
    /// is the read's argument, the unit).
    LeftS,
}

/// An outcome `ended_as` reads: `done` (its `continue while` failed), `failed` (an `abort` without `frees`), `freed`
/// (an `abort ... frees`), `timeout` (its `for` ran out), `parent` (its parent ended).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
    Freed,
    Timeout,
    Parent,
}

/// What a host (a binding's executor) offers: its queries, fields, facts and actions, called by the
/// indices of its table. A host that wraps another writes `inner`, the methods without a default and those it answers
/// itself; every other method is the wrapped host's.
pub trait Host {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String>;
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String>;
    fn fact(&self, id: u16, args: &[Val]) -> Result<Val, String>;
    /// The current time in ticks.
    fn now(&self) -> i64;
    /// A goal's instance `key`: is it running (held by its operation), and when did it last end
    /// (the tick; for `cooldown ... per`).
    fn instance(&self, goal: &str, key: &Val) -> (bool, Option<i64>);
    /// The host this one wraps: every method below that it does not write itself is then that host's. `None` (the
    /// default): it answers for itself.
    fn inner(&self) -> Option<&dyn Host> {
        None
    }
    /// Whether a scope word (a mode, a level's switch) holds for this player now.
    fn scope(&self, name: &str) -> bool {
        self.inner().is_none_or(|h| h.scope(name))
    }
    /// Does a `wants` alternative fit the instance `key` (`|` gives alternatives by terrain and by roster): its
    /// mobility class (if any) holds at the instance's place, and with `roster` (the goal has several alternatives) the
    /// player can make or holds every kind of it.
    fn fits(&self, mobility: Option<&str>, kinds: &[String], key: &Val, roster: bool) -> bool {
        self.inner()
            .is_none_or(|h| h.fits(mobility, kinds, key, roster))
    }
    /// The player's level, one of the binding's `level` names (`section.level.key`); `None`: unknown.
    fn level(&self) -> Option<&'static str> {
        self.inner().and_then(|h| h.level())
    }
    /// A kind of the binding named as a value (`list(A, items: piece)`, `can_make(piece)`): the host's
    /// value for it (for example the game's unit type); `Err`: the host has none.
    fn kind_value(&self, name: &str) -> Result<Val, String> {
        match self.inner() {
            Some(h) => h.kind_value(name),
            None => Err(format!(
                "the kind `{name}` has no value in this binding's executor"
            )),
        }
    }
    /// The assessment state where the caller has it (`situ::LHost`): this think's situations and readings, the evaluating
    /// loop's records. `None`: a metric read is computed on its own, `was` and `trend` read nothing.
    fn assess_view(&self) -> Option<super::situ::AssessView<'_>> {
        self.inner().and_then(|h| h.assess_view())
    }
    /// The response-table state where the caller keeps it (`respond::OHost`): band states, the running rows, the row record. `None`:
    /// a band is read afresh each time (no hysteresis memory), nothing is recorded.
    fn table_states(&self) -> Option<&super::respond::States> {
        self.inner().and_then(|h| h.table_states())
    }
    /// The think's query state (the cache of the text queries that read no live state, the fuel, the cost record).
    /// `None`: no think cache and no fuel (a frame still caches the queries it evaluates).
    fn queries(&self) -> Option<&QueryState> {
        self.inner().and_then(|h| h.queries())
    }
    /// Where the values of the queries reading no live state are kept (its `QueryState`'s cache): by default the
    /// think's state; a host may keep them for its own life instead (for example one evaluation of a hook).
    fn view_cache(&self) -> Option<&QueryState> {
        match self.inner() {
            Some(h) => h.view_cache(),
            None => self.queries(),
        }
    }
    /// A cache of text queries across the forms of one phase: the values of the queries that read nothing of the form
    /// or moment evaluating them (`Binding::reads_context`: no draw, no assessment or response-table read), by query
    /// and arguments. A host gives one only for a phase in which nothing its binding reads changes (no mark set, no
    /// unit moved, no claim taken between the forms), and empties it when the phase ends; then every form reads the
    /// value it would have computed itself. `None` (the default): each frame keeps its own.
    fn think_cache(&self) -> Option<&ThinkCache> {
        self.inner().and_then(|h| h.think_cache())
    }
    /// The host's version counters a think cache is keyed by: the marks' version and that of the rest of the state its
    /// binding queries read (its claims, groups, queues and the like), each counted by the host and raised whenever
    /// that state changes. `None` (the default): no versioned cache, and a query is kept across a phase only as
    /// `think_cache` describes. Where a host gives it (and a `think_cache`), every value the cache keeps also carries
    /// the counters at its computing and the classes it read (`dep_begin`/`dep_end`), and is served only while the
    /// classes it read stand still.
    fn cache_versions(&self) -> Option<(u64, u64)> {
        self.inner().and_then(|h| h.cache_versions())
    }
    /// Opens a recording of the dependency classes the evaluation about to run reads (`DEP_FACTS` for the marks,
    /// `DEP_STATE` for the rest): the host notes them where its facts and state-reading queries are answered. The
    /// default records nothing (its `dep_end` answers `DEP_ALL`).
    fn dep_begin(&self) {
        if let Some(h) = self.inner() {
            h.dep_begin()
        }
    }
    /// Closes the innermost recording `dep_begin` opened and answers the classes read inside it.
    fn dep_end(&self) -> u8 {
        self.inner().map_or(DEP_ALL, |h| h.dep_end())
    }
    /// Notes that a value served from a cache read the classes `mask` (a hit inside a recording unions them in, so the
    /// reader is kept honest about what it read).
    fn dep_note(&self, mask: u8) {
        if let Some(h) = self.inner() {
            h.dep_note(mask)
        }
    }
    /// Is the evaluating form one instance's of a loop per element (a form placed `in` it, or its `continue while` and
    /// outcomes)? Such a frame reads the host's think cache too, but only values that read nothing of the evaluating
    /// form (no `DEP_FORM` read: in the BAR host the grants, requests, proposals and plans, which answer for the
    /// evaluating loop or instance), and keeps there only such values of its own; a value that read the form stays the
    /// frame's. `false` (the default): every frame reads the cache.
    fn instance_frame(&self) -> bool {
        self.inner().is_some_and(|h| h.instance_frame())
    }
    /// The decision-input log of this evaluation (`inputs.rs`): where there is one, every named read (text queries,
    /// defines, facts, the binding's queries the form reads itself) is noted with its value. `None`: nothing is noted.
    fn inputs(&self) -> Option<&super::inputs::InputLog> {
        self.inner().and_then(|h| h.inputs())
    }
    /// The recorder of this evaluation (`probe.rs`): where there is one, a program compiled under `probe::Probing`
    /// notes every expression it evaluates with its value. `None`: nothing is recorded.
    fn probe(&self) -> Option<&crate::probe::Probe> {
        self.inner().and_then(|h| h.probe())
    }
    /// The seed of this player's draws (`draw`): a host that draws gives one number per player and game (its record
    /// names it, so a replay draws the same). `None` (the default): every draw faults.
    fn seed(&self) -> Option<u64> {
        self.inner().and_then(|h| h.seed())
    }
    /// The think's draw state (`DrawState`): how often each draw without `once` has drawn this think, across every
    /// evaluation of the think (a goal's instances, then its `give_by` and `effects_with`). `None` (the default): a draw
    /// counts within its own evaluation (its `Frame`), so each evaluation draws as the first of its think would.
    fn draws(&self) -> Option<&DrawState> {
        self.inner().and_then(|h| h.draws())
    }
    /// `since(F(args))`: the time since the newest mark of the fact for these arguments started (a mark set again while
    /// it holds keeps its start; one set after it ran out starts anew), in the binding's time precision; `Val::None`: never
    /// marked. `Err`: this host keeps no mark times.
    fn fact_since(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        match self.inner() {
            Some(h) => h.fact_since(id, args),
            None => Err("this host keeps no mark times (`since`)".into()),
        }
    }
    /// A read of a loop per element's instances by the loop's name (`live`, `live_keys`, `ended_as`, `ended_s`,
    /// `started_s`, `last_started_s`, `task_of`, `instance_of`). `key`: the key where the read names one (`instance_of`
    /// passes its task there); `None` where it names none. `Err`: the host keeps no tasks.
    fn task(&self, read: TaskRead, loop_name: &str, key: Option<&Val>) -> Result<Val, String> {
        match self.inner() {
            Some(h) => h.task(read, loop_name, key),
            None => Err("this host keeps no tasks".into()),
        }
    }
}

/// The dependency classes a versioned think-cache entry records: the marks (`Host::fact`, `Host::fact_since`), and the
/// rest of the host's state (its claims, groups, queues and the like).
pub const DEP_FACTS: u8 = 1;
pub const DEP_STATE: u8 = 2;
/// A third class: the reads that answer for the evaluating form (its loop or instance) or that the handovers change
/// between instances (in the BAR host the grants, requests, proposals and plans). A versioned entry that read it is
/// never served to an instance's frame (`Host::instance_frame`), nor kept from one; the other frames read it
/// (no counter keys it).
pub const DEP_FORM: u8 = 4;
pub const DEP_ALL: u8 = DEP_FACTS | DEP_STATE | DEP_FORM;

/// The special forms whose value a versioned think cache may keep: `since` reads the marks (`Host::fact_since` notes
/// `DEP_FACTS`), the task reads the host's task store (`Host::task` notes `DEP_STATE`). `started_s()` without arguments
/// is not among them: it answers for the evaluating instance (`Binding::context_read_except`).
pub fn versioned_read(kw: &str) -> bool {
    kw == "since" || TaskWord::of(kw).is_some()
}

/// The cache in shards, each behind its own lock, a key always in the same shard (`ThinkCache::shard`): the threads of
/// a phase that read and keep values at once wait on one another only within a shard.
const CACHE_SHARDS: usize = 32;

type CacheShard = std::sync::RwLock<BTreeMap<(u32, Vec<Val>), (Val, u64, u64, u8)>>;

/// The cache a host keeps across the forms of a phase (`Host::think_cache`): (query, arguments) -> value. Shared by
/// threads: a host may evaluate the forms of such a phase on several threads at once (every form reads the same values,
/// so which thread computed one first changes nothing); two threads that miss the same key both compute it, and the
/// values are equal.
#[derive(Debug, Default)]
pub struct ThinkCache([CacheShard; CACHE_SHARDS]);

impl ThinkCache {
    /// The shard of a key: its query and the first argument's number or thing, mixed (a set or tuple counts by its kind
    /// only, so no large value is walked).
    fn shard(&self, key: &(u32, Vec<Val>)) -> &CacheShard {
        let a: u64 = match key.1.first() {
            Some(Val::Num(n)) => *n as u64,
            Some(Val::Ent(k, i)) => (u64::from(*k) << 48) ^ (*i as u64),
            Some(Val::Bool(b)) => u64::from(*b) + 1,
            Some(Val::Tuple(t)) => t.len() as u64 + 3,
            Some(Val::Set(s)) => s.len() as u64 + 5,
            Some(Val::None) => 7,
            None => 11,
        };
        let mut h = (u64::from(key.0) ^ a.wrapping_mul(0xff51_afd7_ed55_8ccd))
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 31;
        &self.0[(h % CACHE_SHARDS as u64) as usize]
    }

    /// The value kept for the query and arguments.
    pub fn get(&self, key: &(u32, Vec<Val>)) -> Option<Val> {
        self.shard(key)
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .map(|e| e.0.clone())
    }

    /// Keeps a value (an equal value computed by another thread meanwhile is replaced by its equal).
    pub fn insert(&self, key: (u32, Vec<Val>), v: Val) {
        self.shard(&key)
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (v, 0, 0, DEP_ALL));
    }

    /// The kept value for the query and arguments, with the classes it read, while those classes stand still at
    /// (`marks`, `state`): a class that changed since its computing re-evaluates it, a class it never read does not.
    pub fn get_v(&self, key: &(u32, Vec<Val>), marks: u64, state: u64) -> Option<(Val, u8)> {
        let guard = self.shard(key).read().unwrap_or_else(|e| e.into_inner());
        let e = guard.get(key)?;
        if (e.3 & DEP_FACTS != 0 && e.1 != marks) || (e.3 & DEP_STATE != 0 && e.2 != state) {
            return None;
        }
        Some((e.0.clone(), e.3))
    }

    /// Keeps a value with the counters at its computing and the classes it read.
    pub fn insert_v(&self, key: (u32, Vec<Val>), v: Val, marks: u64, state: u64, deps: u8) {
        self.shard(&key)
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (v, marks, state, deps));
    }

    /// How many values are kept.
    pub fn len(&self) -> usize {
        self.0
            .iter()
            .map(|s| s.read().unwrap_or_else(|e| e.into_inner()).len())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A host with a think cache (`Host::think_cache`), every other call the inner host's: its owner wraps the forms of a
/// phase in which nothing the binding reads changes, and empties the cache when the phase ends.
pub struct KeepHost<'a> {
    pub inner: &'a dyn Host,
    pub cache: &'a ThinkCache,
}

impl Host for KeepHost<'_> {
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
    fn think_cache(&self) -> Option<&ThinkCache> {
        Some(self.cache)
    }
}

/// The think's fuel for text queries: every element a filter, aggregate or quantifier inside a query visits and every
/// query call cost one step; past this the query faults.
pub const QUERY_FUEL: u64 = 10_000;

/// One text query's cost this think (the OODAA record's `decide.queries`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct QueryCost {
    /// Its calls (a cached answer included), its evaluations, the steps spent inside it (not inside the queries it calls).
    pub calls: u32,
    pub evals: u32,
    pub steps: u64,
}

/// A think's state of the text queries, kept by the host's owner for one think. The cache holds the values of the
/// queries that read no live state (`Binding::reads_live`), by (query, arguments). The steps are counted, never timed,
/// so the fuel is deterministic; the wall time is only recorded.
#[derive(Debug, Default)]
pub struct QueryState {
    think: Cell<i64>,
    cache: RefCell<BTreeMap<(u32, Vec<Val>), Val>>,
    steps: Cell<u64>,
    spent: Cell<bool>,
    /// The fuel (`QUERY_FUEL` where 0).
    pub fuel: Cell<u64>,
    stack: RefCell<Vec<Arc<str>>>,
    costs: RefCell<BTreeMap<Arc<str>, QueryCost>>,
    nanos: Cell<u64>,
    /// Faults for the fuel spent (over its life).
    pub out_of_fuel: Cell<u32>,
}

impl QueryState {
    /// Starts the think at `tick` (a new tick clears the cache, the steps and the record; the same tick keeps them).
    pub fn begin(&self, tick: i64) {
        if self.think.get() == tick && tick != 0 {
            return;
        }
        self.think.set(tick);
        self.cache.borrow_mut().clear();
        self.steps.set(0);
        self.spent.set(false);
        self.costs.borrow_mut().clear();
        self.nanos.set(0);
    }

    fn fuel_of(&self) -> u64 {
        match self.fuel.get() {
            0 => QUERY_FUEL,
            n => n,
        }
    }

    /// Spends `n` steps; past the fuel a fault.
    fn spend(&self, n: u64, line: u32) -> Res<()> {
        let s = self.steps.get().saturating_add(n);
        self.steps.set(s);
        if let Some(top) = self.stack.borrow().last() {
            if let Some(c) = self.costs.borrow_mut().get_mut(top) {
                c.steps = c.steps.saturating_add(n);
            }
        }
        if s > self.fuel_of() {
            if !self.spent.replace(true) {
                self.out_of_fuel.set(self.out_of_fuel.get() + 1);
            }
            return Err(Fault {
                line,
                msg: format!(
                    "the text queries' fuel is spent ({} steps this think)",
                    self.fuel_of()
                ),
            });
        }
        Ok(())
    }

    /// This think's steps, the wall time of its outermost query evaluations (ns), and each query's cost by name.
    pub fn record(&self) -> (u64, u64, Vec<(String, QueryCost)>) {
        (
            self.steps.get(),
            self.nanos.get(),
            self.costs
                .borrow()
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect(),
        )
    }

    /// Whether the fuel ran out this think.
    pub fn spent(&self) -> bool {
        self.spent.get()
    }

    /// Ends the think the state holds: the next `begin` starts afresh even at the same tick (a think's owner calls it
    /// as the think starts: a second think in one tick reads its own state).
    pub fn reset(&self) {
        self.think.set(i64::MIN);
    }

    /// The think the state holds (the value `begin` was given; 0 before any).
    pub fn tick(&self) -> i64 {
        self.think.get()
    }
}

/// A think's draw state, kept by the host (`Host::draws`): per draw site, how many times a draw without `once` drew in
/// this think. A draw's bits are a hash of the seed, the site, its key and (time, count), so the same think evaluated
/// again from a fresh state draws the same, successive reads of one site within the think draw anew, and two players
/// sharing one compiled program never touch each other's draws. A new time starts the counts at zero by itself;
/// `begin(tick)` starts a think (a new tick clears the counts, the same tick keeps them, as `QueryState::begin`),
/// `reset()` makes the next think start afresh even at the same tick (a think evaluated again).
///
/// Behind a lock, so that a host may share it between threads (`Sync`); the counts are the same. A host that evaluates
/// the forms of a phase on several threads compares the state before and after (`PartialEq`): a draw without `once`
/// counts in the order of the evaluations, so where one drew, the host evaluates the phase again in order from the
/// state before (`restore`).
#[derive(Debug, Default)]
pub struct DrawState(std::sync::Mutex<DrawCounts>);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct DrawCounts {
    think: Option<i64>,
    counts: BTreeMap<u64, u64>,
}

impl Clone for DrawState {
    fn clone(&self) -> Self {
        DrawState(std::sync::Mutex::new(self.lock().clone()))
    }
}

impl PartialEq for DrawState {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || *self.lock() == *other.lock()
    }
}

impl Eq for DrawState {}

impl DrawState {
    fn lock(&self) -> std::sync::MutexGuard<'_, DrawCounts> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the think at `tick` (a new tick clears the counts; the same tick keeps them).
    pub fn begin(&self, tick: i64) {
        let mut d = self.lock();
        if d.think != Some(tick) {
            d.think = Some(tick);
            d.counts.clear();
        }
    }

    /// Forgets the think: the next draw or `begin` starts the counts at zero.
    pub fn reset(&self) {
        let mut d = self.lock();
        d.think = None;
        d.counts.clear();
    }

    /// Takes the counts of `other` (a copy made before a phase evaluated on several threads).
    pub fn restore(&self, other: &DrawState) {
        let o = other.lock().clone();
        *self.lock() = o;
    }

    /// The site's next count at time `now` (1 for its first draw of the think).
    fn next(&self, now: i64, site: u64) -> u64 {
        let mut d = self.lock();
        if d.think != Some(now) {
            d.think = Some(now);
            d.counts.clear();
        }
        let c = d.counts.entry(site).or_insert(0);
        *c += 1;
        *c
    }
}

/// Spends `n` steps of the host's fuel (a query body's iterations; no state: free).
fn spend(h: &dyn Host, n: u64, line: u32) -> Res<()> {
    match h.queries() {
        Some(q) => q.spend(n, line),
        None => Ok(()),
    }
}

/// The host's names: what a compiled form may call (docs/INTERPRETER.md, "The host").
pub struct HostTable {
    pub queries: &'static [(&'static str, u16)],
    /// (kind, field, id).
    pub fields: &'static [(&'static str, &'static str, u16)],
    pub facts: &'static [(&'static str, u16)],
    pub actions: &'static [(&'static str, u16)],
    /// The kinds of things, in the order of `Val::Ent`'s index.
    pub kinds: &'static [&'static str],
    pub events: &'static [(&'static str, &'static [&'static str], Option<&'static str>)],
    /// A parameter's value (as loaded) in its canonical fixed point, by its dimension.
    pub precision: fn(&Dim, f64) -> i64,
    /// A number written with a unit (`30 s`): its canonical fixed point.
    pub literal: fn(&Dim, f64) -> i64,
}

/// Thousandths of a value as given: the precision of a binding with no executor of its own (`HostTable::EMPTY`).
fn thousandths(_: &Dim, v: f64) -> i64 {
    (v * MILLI as f64).round() as i64
}

impl HostTable {
    /// The table of a binding with no executor (the check tool's `--binding`): every form is checked against the
    /// binding's declarations, and none is lowered to run.
    pub const EMPTY: HostTable = HostTable {
        queries: &[],
        fields: &[],
        facts: &[],
        actions: &[],
        kinds: &[],
        events: &[],
        precision: thousandths,
        literal: thousandths,
    };

    pub fn event_sigs(&self) -> BTreeMap<String, EventSig> {
        self.events
            .iter()
            .map(|(n, a, at)| {
                (
                    n.to_string(),
                    EventSig {
                        args: a.iter().map(|s| s.to_string()).collect(),
                        at: at.map(String::from),
                    },
                )
            })
            .collect()
    }

    pub fn kind(&self, k: &str) -> Option<u16> {
        self.kinds.iter().position(|x| *x == k).map(|i| i as u16)
    }
}

/// The frame of one evaluation: its local slots, the values of the text queries it evaluated that read live state (by
/// query and arguments: within one form's evaluation they hold), and, for a host with no draw state, how many times
/// each draw site drew in this evaluation.
#[derive(Debug, Default)]
pub struct Frame {
    pub slots: Slots,
    pub cache: BTreeMap<(u32, Vec<Val>), Val>,
    pub draws: BTreeMap<u64, u64>,
    /// Where the running expression's own slots begin: 0 in a form's own expressions; inside a define's or a query's
    /// body shared by its call sites (`Session`), the region its call site gave it. A lowered expression reads and
    /// writes its slot `s` at `base + s`.
    pub base: usize,
}

impl Frame {
    /// A frame of `slots` slots, nothing evaluated yet.
    pub(crate) fn new(slots: usize) -> Frame {
        Frame {
            slots: Slots::new(slots),
            ..Default::default()
        }
    }
}

/// A frame's slots, read and written by index as a `Vec<Val>` of `len` slots all `Val::None` at the start, but kept in
/// pages of `SLOT_PAGE` slots made at their first write (a slot never written reads `Val::None`). A form's frame holds
/// a region for every call site of every shared body below it (`Session`), so its slot count grows with the call tree,
/// not with what one evaluation touches: a large rule of a big set of texts can have many millions of slots. With the
/// pages a frame costs what its evaluation touches.
///
/// The list of pages has a cost too: a Vec that reaches the farthest page written grows with that page's number, not
/// with the pages written. So only the first `NEAR_PAGES` page numbers are kept in a Vec, and a page further out is
/// kept in a map by its number.
#[derive(Debug, Default)]
pub struct Slots {
    len: usize,
    /// The pages below `NEAR_PAGES`, by their number; as long as the farthest of them written.
    pages: Vec<Option<Box<SlotPage>>>,
    /// The pages at or beyond `NEAR_PAGES`, by their number; made at the first write of one.
    far: Option<FarPages>,
}

/// The slots of one page of a frame.
pub const SLOT_PAGE: usize = 64;

/// The page numbers kept in the list (262,144 slots); a page beyond them is kept in the map.
pub const NEAR_PAGES: usize = 4096;

type SlotPage = [Val; SLOT_PAGE];

type FarPages = HashMap<usize, Box<SlotPage>, BuildHasherDefault<PageHasher>>;

/// The hasher of a frame's far pages: a page number times 2^64 over the golden ratio, the high half folded into the low
/// one (the map picks its bucket by the low bits, and page numbers a power of two apart differ only higher up).
#[derive(Default)]
struct PageHasher(u64);

impl PageHasher {
    const MUL: u64 = 0x9E37_79B9_7F4A_7C15;
}

impl Hasher for PageHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(Self::MUL);
        }
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        let x = (n as u64).wrapping_mul(Self::MUL);
        self.0 = x ^ (x >> 32);
    }
}

fn new_page() -> Box<SlotPage> {
    Box::new(std::array::from_fn(|_| Val::None))
}

static NO_VAL: Val = Val::None;

impl Slots {
    /// `n` slots, every one `Val::None`.
    pub fn new(n: usize) -> Slots {
        Slots {
            len: n,
            pages: Vec::new(),
            far: None,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The pages made so far (a profile reads them).
    pub fn pages(&self) -> usize {
        self.pages.iter().filter(|p| p.is_some()).count() + self.far.as_ref().map_or(0, |f| f.len())
    }

    /// The length of the page list (at most `NEAR_PAGES`, however far a page lies).
    #[cfg(test)]
    pub(crate) fn near_len(&self) -> usize {
        self.pages.len()
    }
}

impl std::ops::Index<usize> for Slots {
    type Output = Val;
    #[inline]
    fn index(&self, i: usize) -> &Val {
        assert!(i < self.len, "slot {i} of {}", self.len);
        let at = i / SLOT_PAGE;
        let page = if at < NEAR_PAGES {
            self.pages.get(at).and_then(|p| p.as_deref())
        } else {
            self.far.as_ref().and_then(|f| f.get(&at)).map(|p| &**p)
        };
        match page {
            Some(p) => &p[i % SLOT_PAGE],
            None => &NO_VAL,
        }
    }
}

impl std::ops::IndexMut<usize> for Slots {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut Val {
        assert!(i < self.len, "slot {i} of {}", self.len);
        let at = i / SLOT_PAGE;
        let p = if at < NEAR_PAGES {
            if at >= self.pages.len() {
                self.pages.resize_with(at + 1, || None);
            }
            self.pages[at].get_or_insert_with(new_page)
        } else {
            self.far
                .get_or_insert_with(Default::default)
                .entry(at)
                .or_insert_with(new_page)
        };
        &mut p[i % SLOT_PAGE]
    }
}

pub type Ex = Box<dyn Fn(&mut Frame, &dyn Host) -> Res<Val> + Send + Sync>;

/// A define's or a text query's body lowered once and read by every call site of a compile (`Session`): its parameters'
/// slots and its slot count, relative to the region of the reading form's frame a call site gives it, and how deep the
/// defines it reads nest (for the nesting limit of the call sites).
///
/// Lowered at every call site instead, a query read by queries read by queries would be copied once per path, which
/// grows out of bounds in a big set of texts. Every call site has its own region of the frame (the slots a define
/// without parameters keeps its value in), and the body's closures read the frame at the region's base.
struct SharedBody {
    params: Vec<usize>,
    slots: usize,
    body: Ex,
    depth: u32,
}

/// A define's or query's body at a call site: shared (with the call site's region of the frame, relative to the reading
/// expression's base) or lowered inline (its parameters' slots and body, at the reading expression's base).
enum Body {
    Shared(Arc<SharedBody>, usize),
    Inline(Vec<usize>, Ex),
}

impl Body {
    fn params(&self) -> &[usize] {
        match self {
            Body::Shared(sb, _) => &sb.params,
            Body::Inline(p, _) => p,
        }
    }

    /// Where the body's slot 0 lies in the frame now (its parameters' slots are counted from it).
    #[inline]
    fn enter(&self, fr: &Frame) -> usize {
        match self {
            Body::Shared(_, region) => fr.base + region,
            Body::Inline(..) => fr.base,
        }
    }

    /// The body's value, its expressions' base at its slot 0 while it runs.
    #[inline]
    fn run(&self, fr: &mut Frame, h: &dyn Host) -> Res<Val> {
        match self {
            Body::Shared(sb, region) => {
                let saved = fr.base;
                fr.base = saved + region;
                let v = (sb.body)(fr, h);
                fr.base = saved;
                v
            }
            Body::Inline(_, body) => body(fr, h),
        }
    }
}

/// The key of a shared body: the define's name, whether it lowers inside a text query (its iterations spend the fuel),
/// the goal's situation name (`choose ... from T`) and the binding, host table and parameters it is lowered against.
type BodyKey = (String, bool, Option<String>, usize, usize, usize);

thread_local! {
    /// The shared bodies of the compile running on this thread (`None`: no session; every body inline).
    static SHARED: RefCell<Option<BTreeMap<BodyKey, Arc<SharedBody>>>> = const { RefCell::new(None) };
}

/// A compile whose defines' and queries' bodies are lowered once and shared by their call sites (`SharedBody`), from
/// `begin` until the session is dropped. A session begun inside another has bodies of its own; the outer one's come
/// back when it ends.
pub struct Session(Option<BTreeMap<BodyKey, Arc<SharedBody>>>);

impl Session {
    pub fn begin() -> Session {
        Session(SHARED.with(|s| s.borrow_mut().replace(BTreeMap::new())))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let outer = self.0.take();
        SHARED.with(|s| *s.borrow_mut() = outer);
    }
}

/// One action's effect, for the host to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Mark fact `fact` (host id) with `args` for `ticks`.
    Mark {
        fact: u16,
        name: String,
        args: Vec<Val>,
        ticks: i64,
    },
    /// Call action `action` (host id) with its arguments (label, value).
    Call {
        action: u16,
        name: String,
        args: Vec<(Option<String>, Val)>,
    },
    /// A queue action at producer `at`: its item (a kind or a set of kinds; `None` for `clear`), its count (`None`: as
    /// many as there are places; whole numbers) and its priority (`None`: the form's).
    Queue {
        op: super::ast::QueueOp,
        at: Val,
        item: Option<Val>,
        n: Option<i64>,
        prio: Option<u8>,
    },
    /// `start T(K)`: start an instance of the started tactic `tactic` for the key. `anew`: `restart T(K)`, a running
    /// instance of the key ends and hands its members to the new one.
    Start {
        tactic: String,
        key: Val,
        anew: bool,
    },
}

enum CAct {
    Mark {
        fact: u16,
        name: String,
        args: Vec<Ex>,
        dur: Ex,
    },
    Call {
        action: u16,
        name: String,
        args: Vec<(Option<String>, Ex)>,
    },
    /// A queue action (`Effect::Queue`).
    Queue {
        op: super::ast::QueueOp,
        at: Ex,
        item: Option<Ex>,
        n: Option<Ex>,
        prio: Option<u8>,
    },
    /// `start T(K)` (`Effect::Start`); `restart T(K)` with `anew`.
    Start { tactic: String, key: Ex, anew: bool },
    /// `choose P from T default first | r` with no late decider attached: the default, T's first candidate by rank over
    /// the instances the form's situation covers (or the named row where it is a candidate); no candidate: no effect.
    Choose {
        table: Arc<super::respond::Table>,
        sit: Ex,
        default: String,
    },
}

/// A row's action lowered on its own (a response table's `respond`), a function of its parameters (the situation `s`).
pub struct ActFunc {
    slots: usize,
    params: Vec<usize>,
    act: CAct,
}

impl ActFunc {
    /// Its effect for `args` (`None`: a choice with no candidate).
    pub fn run(&self, h: &dyn Host, args: &[Val]) -> Res<Option<Effect>> {
        let mut fr = Frame::new(self.slots);
        for (s, a) in self.params.iter().zip(args) {
            fr.slots[*s] = a.clone();
        }
        self.act.run(&mut fr, h)
    }
}

/// One action of a `do` with its repetition and guard: `act [for x in S] [if C | otherwise]`.
struct GAct {
    act: CAct,
    /// `for x in S`: x's slot and S.
    each: Option<(usize, Ex)>,
    /// `Some(Some(C))`: `if C`; `Some(None)`: `otherwise` (when no earlier action of the `do` gave an effect).
    guard: Option<Option<Ex>>,
    line: u32,
    /// Compiled under `probe::Probing`: the action's labelled part (`do line N`).
    probe: Option<Arc<probe::Meta>>,
}

/// Runs a `do`'s actions in order: each repeated over its set (in the set's order), each kept where its guard holds;
/// `otherwise` gives its effect only when no earlier action of the `do` gave one.
fn run_acts(acts: &[GAct], fr: &mut Frame, h: &dyn Host) -> Res<Vec<Effect>> {
    let mut out = Vec::new();
    for a in acts {
        let earlier = !out.is_empty();
        run_item(a, fr, h, earlier, &mut out)?;
    }
    Ok(out)
}

/// One action of a `do` into `out` (repeated over its set, where its guard holds); `earlier`: an earlier action of the
/// `do` gave an effect (`otherwise` then holds nowhere).
fn run_item(
    a: &GAct,
    fr: &mut Frame,
    h: &dyn Host,
    earlier: bool,
    out: &mut Vec<Effect>,
) -> Res<()> {
    if let Some(m) = &a.probe {
        if let Some(p) = h.probe() {
            return run_item_probed(a, m, p, fr, h, earlier, out);
        }
    }
    let holds = |fr: &mut Frame| -> Res<bool> {
        Ok(match &a.guard {
            None => true,
            Some(None) => !earlier,
            Some(Some(c)) => c(fr, h)? == Val::Bool(true),
        })
    };
    match &a.each {
        None => {
            if holds(fr)? {
                out.extend(a.act.run(fr, h)?);
            }
        }
        Some((slot, set)) => {
            let items = match set(fr, h)? {
                Val::Set(s) => s,
                Val::None => Arc::new(Vec::new()),
                other => {
                    return Err(Fault {
                        line: a.line,
                        msg: format!("`for` over {other:?}, no set"),
                    })
                }
            };
            for x in items.iter() {
                fr.slots[*slot] = x.clone();
                if holds(fr)? {
                    out.extend(a.act.run(fr, h)?);
                }
            }
        }
    }
    Ok(())
}

/// `run_item` under a probe: the action's part, holding each element of a `for` with its guard.
fn run_item_probed(
    a: &GAct,
    meta: &Arc<probe::Meta>,
    p: &probe::Probe,
    fr: &mut Frame,
    h: &dyn Host,
    earlier: bool,
    out: &mut Vec<Effect>,
) -> Res<()> {
    let one = |fr: &mut Frame, out: &mut Vec<Effect>| -> Res<bool> {
        let holds = match &a.guard {
            None => true,
            Some(None) => !earlier,
            Some(Some(c)) => c(fr, h)? == Val::Bool(true),
        };
        if holds {
            out.extend(a.act.run(fr, h)?);
        }
        Ok(holds)
    };
    let before = out.len();
    p.part_open(meta.clone());
    let all = |fr: &mut Frame, out: &mut Vec<Effect>| -> Res<()> {
        let Some((slot, set)) = &a.each else {
            one(fr, out)?;
            return Ok(());
        };
        let items = match set(fr, h)? {
            Val::Set(s) => s,
            Val::None => Arc::new(Vec::new()),
            other => {
                return Err(Fault {
                    line: a.line,
                    msg: format!("`for` over {other:?}, no set"),
                })
            }
        };
        for x in items.iter() {
            fr.slots[*slot] = x.clone();
            p.elem_open(x.clone());
            let r = one(fr, out);
            p.elem_close(r.as_ref().ok().copied());
            r?;
        }
        Ok(())
    };
    let r = all(fr, out);
    p.part_close(&match &r {
        Ok(()) => Ok(Val::Bool(out.len() > before)),
        Err(f) => Err(f.clone()),
    });
    r
}

/// A `do`: its actions, and whether it is `do first`; and the form's claims on single units (`claims unit(...)`), the
/// binding's claim command, which run before the actions whenever the `do` runs.
struct Do {
    acts: Vec<GAct>,
    first: bool,
    claims: Vec<GAct>,
    /// The `first for x in S { ... }` blocks among `acts` (`ast::EachFirst`).
    each_first: Vec<EachFirst>,
}

/// A `do`'s actions in order, its `first for` blocks each as one ordered choice per element (`run_each_first`); without
/// a block exactly `run_acts`.
fn run_do_acts(
    acts: &[GAct],
    blocks: &[EachFirst],
    fr: &mut Frame,
    h: &dyn Host,
) -> Res<Vec<Effect>> {
    if blocks.is_empty() {
        return run_acts(acts, fr, h);
    }
    let mut out = Vec::new();
    let (mut i, mut bi) = (0, 0);
    while i < acts.len() {
        if let Some(b) = blocks.get(bi).filter(|b| b.start == i) {
            let n = b.len();
            run_each_first(&acts[i..i + n], &b.lines, fr, h, &mut out)?;
            i += n;
            bi += 1;
            continue;
        }
        let earlier = !out.is_empty();
        run_item(&acts[i], fr, h, earlier, &mut out)?;
        i += 1;
    }
    Ok(out)
}

/// One `first for x in S { ... }` block into `out`: S once (its first action's set), then for each element in S's order
/// the lines in order; the first line whose guard holds (no guard and `otherwise` always hold) gives every action of
/// the line for the element, and the element's later lines are not read, their guards neither.
fn run_each_first(
    acts: &[GAct],
    lines: &[usize],
    fr: &mut Frame,
    h: &dyn Host,
    out: &mut Vec<Effect>,
) -> Res<()> {
    let Some((_, set)) = acts.first().and_then(|a| a.each.as_ref()) else {
        return Ok(());
    };
    let items = match set(fr, h)? {
        Val::Set(s) => s,
        Val::None => return Ok(()),
        other => {
            return Err(Fault {
                line: acts[0].line,
                msg: format!("`for` over {other:?}, no set"),
            })
        }
    };
    for x in items.iter() {
        let mut at = 0;
        for &n in lines {
            let line = &acts[at..at + n];
            at += n;
            for a in line {
                if let Some((slot, _)) = &a.each {
                    fr.slots[*slot] = x.clone();
                }
            }
            let probe = line[0].probe.as_ref().and_then(|m| Some((m, h.probe()?)));
            if let Some((m, p)) = probe {
                p.part_open(m.clone());
                p.elem_open(x.clone());
            }
            let holds = match &line[0].guard {
                None | Some(None) => Ok(true),
                Some(Some(c)) => c(fr, h).map(|v| v == Val::Bool(true)),
            };
            if let Some((_, p)) = probe {
                p.elem_close(holds.as_ref().ok().copied());
                p.part_close(&holds.clone().map(Val::Bool));
            }
            if holds? {
                for a in line {
                    out.extend(a.act.run(fr, h)?);
                }
                break;
            }
        }
    }
    Ok(())
}

/// The binding's command a `claims unit(...)` clause calls.
pub const UNIT_CLAIM_COMMAND: &str = "claim_unit";

impl Do {
    /// Its effects: every action in order, or with `first` only the first item (in the written order) that gives at
    /// least one effect, with all of that item's effects (a repeated item: every element where its guard holds); the
    /// item's place too (`None`: none gave an effect, or no `first`). The unit claims' effects come first.
    fn run(&self, fr: &mut Frame, h: &dyn Host) -> Res<(Option<usize>, Vec<Effect>)> {
        let mut out = run_acts(&self.claims, fr, h)?;
        if !self.first {
            out.extend(run_do_acts(&self.acts, &self.each_first, fr, h)?);
            return Ok((None, out));
        }
        for (i, a) in self.acts.iter().enumerate() {
            let mut item = Vec::new();
            run_item(a, fr, h, false, &mut item)?;
            if !item.is_empty() {
                out.extend(item);
                return Ok((Some(i), out));
            }
        }
        Ok((None, out))
    }

    /// The effects of the `do` as an earlier run chose it (`first` and the item's place; a `do` without `first`: all).
    fn run_as(&self, chosen: Option<usize>, fr: &mut Frame, h: &dyn Host) -> Res<Vec<Effect>> {
        let mut out = run_acts(&self.claims, fr, h)?;
        if !self.first {
            out.extend(run_do_acts(&self.acts, &self.each_first, fr, h)?);
            return Ok(out);
        }
        if let Some(a) = chosen.and_then(|i| self.acts.get(i)) {
            run_item(a, fr, h, false, &mut out)?;
        }
        Ok(out)
    }

    /// A form with no `do`.
    fn none() -> Do {
        Do {
            acts: Vec::new(),
            first: false,
            claims: Vec::new(),
            each_first: Vec::new(),
        }
    }

    /// The form's `claims unit(E, ...)` clauses as calls of the binding's command `claim_unit` with the claim's
    /// arguments (the first, unlabelled, is `unit`). Lowered after the `do`, so the draws of the `do` keep their
    /// ordinals.
    fn lower_unit_claims(&mut self, c: &mut Comp, f: &Form) -> Result<(), String> {
        for cl in &f.clauses {
            let C::Claims(cs) = &cl.c else { continue };
            for x in cs.iter().filter(|x| x.name == "unit") {
                let mut args = x.args.clone();
                if let Some(a) = args.first_mut().filter(|a| a.label.is_none()) {
                    a.label = Some("unit".into());
                }
                let g = Guarded {
                    action: Action::Call {
                        name: UNIT_CLAIM_COMMAND.into(),
                        args,
                        line: x.line,
                    },
                    each: None,
                    guard: None,
                };
                let mut claim = c.act(&g)?;
                if claim.probe.is_some() {
                    claim.probe = Some(probe::Meta::part(
                        &format!("claims line {}", x.line),
                        x.line,
                    ));
                }
                self.claims.push(claim);
            }
        }
        Ok(())
    }

    /// The actions of a form's `do` lowered (`else`, which runs where the host refuses an action, is refused here).
    fn lower(c: &mut Comp, a: &Actions, line: u32) -> Result<Do, String> {
        if a.otherwise.is_some() {
            return fault(line, "`else` is not executable: it runs where the host refuses an action, which the compiled form cannot see (write `otherwise`, or `do first`)");
        }
        let mut acts = Vec::new();
        for g in &a.items {
            acts.push(c.act(g)?);
        }
        Ok(Do {
            acts,
            first: a.first,
            claims: Vec::new(),
            each_first: a.each_first.clone(),
        })
    }
}

impl CAct {
    fn run(&self, fr: &mut Frame, h: &dyn Host) -> Res<Option<Effect>> {
        Ok(Some(match self {
            CAct::Mark {
                fact,
                name,
                args,
                dur,
            } => {
                let args = args.iter().map(|a| a(fr, h)).collect::<Res<Vec<_>>>()?;
                let t = dur(fr, h)?.num().unwrap_or(0);
                Effect::Mark {
                    fact: *fact,
                    name: name.clone(),
                    args,
                    ticks: t / MILLI,
                }
            }
            CAct::Call { action, name, args } => {
                let args = args
                    .iter()
                    .map(|(l, a)| Ok((l.clone(), a(fr, h)?)))
                    .collect::<Res<Vec<_>>>()?;
                Effect::Call {
                    action: *action,
                    name: name.clone(),
                    args,
                }
            }
            CAct::Queue {
                op,
                at,
                item,
                n,
                prio,
            } => {
                let at = at(fr, h)?;
                let item = match item {
                    Some(i) => Some(i(fr, h)?),
                    None => None,
                };
                let n = match n {
                    Some(n) => Some(n(fr, h)?.num().unwrap_or(0).max(0) / MILLI),
                    None => None,
                };
                Effect::Queue {
                    op: *op,
                    at,
                    item,
                    n,
                    prio: *prio,
                }
            }
            CAct::Start { tactic, key, anew } => Effect::Start {
                tactic: tactic.clone(),
                key: key(fr, h)?,
                anew: *anew,
            },
            CAct::Choose {
                table,
                sit,
                default,
            } => {
                let s = sit(fr, h)?;
                let mut evals = Vec::new();
                for i in table.instances_for(h, &s) {
                    evals.push(table.evaluate(h, &i)?);
                }
                let named = evals
                    .iter()
                    .flat_map(|e| e.cands.iter())
                    .find(|c| c.row == *default)
                    .cloned();
                let pick = match named {
                    Some(c) => Some(c),
                    None => table.adopt(h, &evals)?.into_iter().next(),
                };
                let Some(c) = pick else { return Ok(None) };
                table.adopted(h, &c);
                return Ok(c.effect);
            }
        }))
    }
}

/// A compiled reaction.
pub struct Reaction {
    pub event: String,
    pub priority: u8,
    pub line: u32,
    slots: usize,
    arg_slots: Vec<usize>,
    at_slot: Option<usize>,
    when: Option<Ex>,
    acts: Do,
}

impl Reaction {
    /// Fires the reaction for one event: `None` when its `when` does not hold, else its effects.
    pub fn fire(&self, h: &dyn Host, args: &[Val], at: Option<Val>) -> Res<Option<Vec<Effect>>> {
        let mut fr = Frame::new(self.slots);
        for (i, &s) in self.arg_slots.iter().enumerate() {
            fr.slots[s] = args.get(i).cloned().unwrap_or(Val::None);
        }
        if let (Some(s), Some(v)) = (self.at_slot, at) {
            fr.slots[s] = v;
        }
        if let Some(w) = &self.when {
            if w(&mut fr, h)? != Val::Bool(true) {
                return Ok(None);
            }
        }
        Ok(Some(self.acts.run(&mut fr, h)?.1))
    }
}

/// A compiled rule: triggered behaviour. Its holds and claims are the runtime's; the text decides whether it fires this
/// think and what its actions are.
pub struct Rule {
    pub name: String,
    pub priority: u8,
    pub line: u32,
    /// Its scope words (all must hold; `any` always does).
    pub scope: Vec<String>,
    slots: usize,
    /// `each` on a rule: its binders (none: the rule fires once), with their names.
    binds: Vec<CBind>,
    names: Vec<(String, usize)>,
    /// Its `where` definitions in order: slot, value, and whether its `when` reads it (evaluated before the `when`).
    defs: Vec<(usize, Ex, bool)>,
    when: Option<Ex>,
    acts: Do,
    /// The parts of its orders its `critical` clause marks (the binding's `order_part`s; empty: none).
    pub critical: Vec<String>,
    /// `takes T` of a root kind's table (a rule has no instance: the player's whole situation).
    takes: Vec<tables::TakesDef>,
    /// `enabled by S`: the switch whose value 0 turns the form off (read before anything else).
    enabled: Option<Ex>,
    /// `in L`: the loop it is placed in (`None`: in no loop by its own words; a loop's `runs` may name it).
    pub in_loop: Option<String>,
    /// The slots of the `in L` loop's parameters, in their order (`fire_in` presets them).
    loop_slots: Vec<usize>,
}

/// One binder tuple of a rule with `each` that fired: its `each` names with their values (in the binders' order), its
/// key (the first binder's value) and the effects of its `do`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firing {
    pub binds: Vec<(String, Val)>,
    pub key: Val,
    pub effects: Vec<Effect>,
}

/// The parts a form's `critical` clause names (empty: none).
pub fn critical_parts(f: &Form) -> Vec<String> {
    f.find(|c| {
        if let C::Critical(p, _) = c {
            Some(p.clone())
        } else {
            None
        }
    })
    .unwrap_or_default()
}

impl Rule {
    /// Fires the rule this think: `None` when a scope word, a `where` (no value) or its `when` does not hold, else its
    /// actions' effects (in the `do`'s order, repeated and guarded). The `where` definitions the `when` reads are
    /// evaluated first, then the `when`, then the others: a definition the `when` does not read is never evaluated where
    /// the `when` fails.
    ///
    /// With `each` the rule fires once per binder tuple (in the sets' order) that passes its filters, its `where` and its
    /// `when`, and gives the effects of all of them in that order; `None` when no tuple fires. A host that arbitrates
    /// each tuple on its own reads `firings` instead.
    pub fn fire(&self, h: &dyn Host) -> Res<Option<Vec<Effect>>> {
        self.fire_in(h, &[])
    }

    /// `fire` for one instance of the loop the rule is placed in (`in L`): `args` are the instance's values of L's
    /// parameters, in their order (fewer: the rest none). A rule in no loop reads none of them.
    pub fn fire_in(&self, h: &dyn Host, args: &[Val]) -> Res<Option<Vec<Effect>>> {
        if !self.on(h)? {
            return Ok(None);
        }
        let mut effects: Vec<Effect> = if self.binds.is_empty() {
            let mut fr = self.frame_in(args);
            match self.one(&mut fr, h)? {
                Some(e) => e,
                None => return Ok(None),
            }
        } else {
            let firings = self.firings_in(h, args)?;
            if firings.is_empty() {
                return Ok(None);
            }
            firings.into_iter().flat_map(|f| f.effects).collect()
        };
        for t in &self.takes {
            for c in t.adopt_root(h)? {
                effects.extend(c.effect);
            }
        }
        Ok(Some(effects))
    }

    /// Has the rule an `each`?
    pub fn has_each(&self) -> bool {
        !self.binds.is_empty()
    }

    /// Its frame's slots (a profile reads them).
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// Is the form on: its scope words hold and its `enabled by` switch (if any) is above 0.
    fn on(&self, h: &dyn Host) -> Res<bool> {
        if !self.scope.iter().all(|s| h.scope(s)) {
            note_scope(&self.scope, self.line, h);
            return Ok(false);
        }
        enabled_on(&self.enabled, self.slots, h)
    }

    /// The binder tuples of a rule with `each` that fire this think, each with its values, its key and its effects
    /// (in the sets' order; a host's record names them); a rule without `each`: its one firing, with no values.
    /// `takes` is not in them (`fire` adds it once).
    pub fn firings(&self, h: &dyn Host) -> Res<Vec<Firing>> {
        self.firings_in(h, &[])
    }

    /// `firings` for one instance of the loop the rule is placed in (see `fire_in`).
    pub fn firings_in(&self, h: &dyn Host, args: &[Val]) -> Res<Vec<Firing>> {
        let mut out = Vec::new();
        if !self.on(h)? {
            return Ok(out);
        }
        let mut fr = self.frame_in(args);
        self.bind(0, &mut fr, h, &mut out)?;
        Ok(out)
    }

    /// The frame with the `in L` loop's parameters preset from `args` (by position).
    fn frame_in(&self, args: &[Val]) -> Frame {
        #[cfg(feature = "prof")]
        let _prof = crate::prof::Scope::new(b'a', "rule frame");
        let mut fr = Frame::new(self.slots);
        for (s, v) in self.loop_slots.iter().zip(args) {
            fr.slots[*s] = v.clone();
        }
        fr
    }

    fn bind(&self, i: usize, fr: &mut Frame, h: &dyn Host, out: &mut Vec<Firing>) -> Res<()> {
        if i == self.binds.len() {
            if let Some(effects) = self.one(fr, h)? {
                let binds = self
                    .names
                    .iter()
                    .map(|(n, s)| (n.clone(), fr.slots[*s].clone()))
                    .collect();
                let key = self
                    .binds
                    .first()
                    .map_or(Val::None, |b| fr.slots[b.slot].clone());
                out.push(Firing {
                    binds,
                    key,
                    effects,
                });
            }
            return Ok(());
        }
        let b = &self.binds[i];
        for x in b.items(fr, h, self.line)? {
            fr.slots[b.slot] = x;
            if let Some(f) = &b.filter {
                if f(fr, h)? != Val::Bool(true) {
                    continue;
                }
            }
            self.bind(i + 1, fr, h, out)?;
        }
        Ok(())
    }

    /// One firing in the frame as it stands (the binders' values set): the `where` definitions the `when` reads, the
    /// `when`, the others, the `do`.
    fn one(&self, fr: &mut Frame, h: &dyn Host) -> Res<Option<Vec<Effect>>> {
        if !run_defs(&self.defs, true, fr, h)? {
            return Ok(None);
        }
        if let Some(w) = &self.when {
            if w(fr, h)? != Val::Bool(true) {
                return Ok(None);
            }
        }
        if !run_defs(&self.defs, false, fr, h)? {
            return Ok(None);
        }
        Ok(Some(self.acts.run(fr, h)?.1))
    }
}

/// Under a probe: the first scope word of a form that does not hold.
fn note_scope(scope: &[String], line: u32, h: &dyn Host) {
    let Some(p) = h.probe() else { return };
    if let Some(word) = scope.iter().find(|s| !h.scope(s)) {
        p.note("scope", word, line, Val::Bool(false), None);
    }
}

/// `enabled by S` (a form's switch): on where the switch's value is above 0; no clause: on.
fn enabled_on(e: &Option<Ex>, slots: usize, h: &dyn Host) -> Res<bool> {
    let Some(e) = e else { return Ok(true) };
    #[cfg(feature = "prof")]
    let _prof = crate::prof::Scope::new(b'a', "enabled frame");
    let mut fr = Frame::new(slots);
    Ok(e(&mut fr, h)? == Val::Bool(true))
}

/// A top-level define compiled on its own, for the host to call (a per-region mask `open(R)`, say).
pub struct Func {
    pub name: String,
    pub line: u32,
    slots: usize,
    params: Vec<usize>,
    body: Ex,
}

/// A function prints as its line.
impl std::fmt::Debug for Func {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.line, f)
    }
}

impl Func {
    /// Its value for `args` (by position, as its parameters).
    pub fn call(&self, h: &dyn Host, args: &[Val]) -> Res<Val> {
        let mut fr = self.frame();
        self.call_in(&mut fr, h, args)
    }

    /// A frame for `call_in`.
    pub fn frame(&self) -> Frame {
        Frame::new(self.slots)
    }

    /// Its value for `args` in a frame of `frame()` used again within one think (a mask may call it for every region:
    /// every slot is written before it is read, so a frame needs no clearing between calls; the parameterless defines it
    /// reads keep their values for the frame's life, which is why a frame lives one think).
    pub fn call_in(&self, fr: &mut Frame, h: &dyn Host, args: &[Val]) -> Res<Val> {
        for (s, a) in self.params.iter().zip(args) {
            fr.slots[*s] = a.clone();
        }
        (self.body)(fr, h)
    }

    pub fn arity(&self) -> usize {
        self.params.len()
    }
}

/// One `refuse` or `fix` clause of a compiled constraint: its action, the pattern's names bound to the action's
/// arguments (by the argument's label in the command's signature, the slot), its `where`, and for a `fix` the label it
/// sets with its value.
struct CPattern {
    action: String,
    binds: Vec<(String, usize)>,
    filter: Option<Ex>,
    fix: Option<(String, Ex)>,
    line: u32,
}

/// A compiled constraint: the runtime asks it about one action at a time, where the host checks it (a
/// placement's spot, a path's lanes). `refuses` is its verdict over a `refuse` clause, `fix` the value a `fix` clause
/// sets. Its priority and claims are the runtime's.
pub struct Constraint {
    pub name: String,
    pub priority: u8,
    pub line: u32,
    pub scope: Vec<String>,
    slots: usize,
    pats: Vec<CPattern>,
}

impl Constraint {
    /// Binds the action's arguments (`args`: label and value; an argument left out stays no value) into a frame.
    fn frame(&self, p: &CPattern, args: &[(&str, Val)]) -> Option<Frame> {
        let mut fr = Frame::new(self.slots);
        for (label, slot) in &p.binds {
            fr.slots[*slot] = args.iter().find(|a| a.0 == label).map(|a| a.1.clone())?;
        }
        Some(fr)
    }

    /// Does a `refuse` clause of the constraint refuse `action` with `args` (by its labels)? A scope word that does not
    /// hold, or an argument the pattern binds that the action does not carry, refuses nothing.
    pub fn refuses(&self, h: &dyn Host, action: &str, args: &[(&str, Val)]) -> Res<bool> {
        if !self.scope.iter().all(|s| h.scope(s)) {
            return Ok(false);
        }
        for p in self
            .pats
            .iter()
            .filter(|p| p.fix.is_none() && p.action == action)
        {
            let Some(mut fr) = self.frame(p, args) else {
                continue;
            };
            match &p.filter {
                None => return Ok(true),
                Some(f) => {
                    if f(&mut fr, h)? == Val::Bool(true) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// The first `fix` clause's setting for `action` with `args` whose `where` holds: (the label, its value); `None`: none
    /// applies.
    pub fn fix(
        &self,
        h: &dyn Host,
        action: &str,
        args: &[(&str, Val)],
    ) -> Res<Option<(String, Val)>> {
        if !self.scope.iter().all(|s| h.scope(s)) {
            return Ok(None);
        }
        for p in self.pats.iter().filter(|p| p.action == action) {
            let Some((label, value)) = &p.fix else {
                continue;
            };
            let Some(mut fr) = self.frame(p, args) else {
                continue;
            };
            if let Some(f) = &p.filter {
                if f(&mut fr, h)? != Val::Bool(true) {
                    continue;
                }
            }
            return Ok(Some((label.clone(), value(&mut fr, h)?)));
        }
        Ok(None)
    }

    /// The source line of its first clause on `action` (faults).
    pub fn line_of(&self, action: &str) -> u32 {
        self.pats
            .iter()
            .find(|p| p.action == action)
            .map_or(self.line, |p| p.line)
    }
}

/// Lowers a checked constraint (its `refuse` and `fix` clauses); `Err`: why it is not executable.
pub fn constraint(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Constraint, String> {
    let mut c = Comp::new(b, t, params).named(&f.name);
    let mut pats = Vec::new();
    for cl in &f.clauses {
        let (action, args, filter, fix) = match &cl.c {
            C::Refuse {
                action,
                args,
                filter,
            } => (action, args, filter, None),
            C::Fix {
                action,
                args,
                filter,
                label,
                value,
            } => (action, args, filter, Some((label, value))),
            C::Scope(_)
            | C::Priority(_)
            | C::Claims(_)
            | C::Covers(_)
            | C::In(_) => continue,
            _ => return fault(cl.line, "this clause of a constraint has no compiled form (the compiler runs `refuse` and `fix`)"),
        };
        let sig = b.commands.get(action).cloned().flatten().ok_or(format!(
            "line {}: `{action}` has no signature to bind",
            cl.line
        ))?;
        let depth = c.scope.len();
        let mut binds = Vec::new();
        let mut pos = 0;
        for (label, v) in args {
            let j = match label {
                Some(l) => sig
                    .iter()
                    .position(|s| s.label.as_deref() == Some(l.as_str())),
                None => {
                    pos += 1;
                    (pos <= sig.len()).then(|| pos - 1)
                }
            }
            .ok_or(format!("line {}: `{action}` has no such argument", cl.line))?;
            if v == "_" {
                continue;
            }
            let s = c.slot(v);
            c.kinds.insert(s, sig[j].kind.clone());
            let l = sig[j].label.clone().unwrap_or_else(|| format!("#{j}"));
            binds.push((l, s));
        }
        let filter = match filter {
            Some(x) => Some(c.expr(x)?),
            None => None,
        };
        let fix = match fix {
            Some((label, value)) => Some((label.clone(), c.expr(value)?)),
            None => None,
        };
        c.scope.truncate(depth);
        pats.push(CPattern {
            action: action.clone(),
            binds,
            filter,
            fix,
            line: cl.line,
        });
    }
    let scope = f
        .find(|c| {
            if let C::Scope(s) = c {
                Some(s.clone())
            } else {
                None
            }
        })
        .unwrap_or_default();
    Ok(Constraint {
        name: f.name.clone(),
        priority: f.priority().unwrap_or(0),
        line: f.line,
        scope,
        slots: c.slots,
        pats,
    })
}

/// The count of an `until C of K` want in `GoalInst::wants`: as many as the runtime counts for the instance (the
/// allocation's).
pub const UNTIL_COUNT: i64 = -1;

/// One instance a compiled goal offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalInst {
    /// Its `each` and `where` names with their values, in order.
    pub binds: Vec<(String, Val)>,
    /// The instance's key: its `each` name's value, or with several binders the tuple of all their values (in the
    /// binders' order). The host tells instances apart by it (`Host::instance`, its holdings).
    pub key: Val,
    /// Its score in thousandths of the score's unit.
    pub score: i64,
    /// What it wants: (role, kind, count) per part of the first alternative that fits (`Host::fits`; `UNTIL_COUNT` for an
    /// `until` want); its `min`.
    pub wants: Vec<(String, String, i64)>,
    pub min: i64,
    pub effects: Vec<Effect>,
    /// Its priority: the goal's, or with `priority as X` the operation X's.
    pub priority: u8,
    /// The goal's `critical start` holds for this instance (no `if`, or its `if` holds).
    pub critical_start: bool,
    /// The response-table candidates this instance adopts by its `takes` (within the policy's throttle); an adopted
    /// action's effect is in `effects` too.
    pub adopted: Vec<super::respond::Cand>,
    /// `do first`: the place of the item the instance's `do` chose (the first that gave an effect; `None`: none did, or
    /// the goal has no `do first`). `Goal::effects_with` runs that item.
    pub first: Option<usize>,
}

impl GoalInst {
    pub fn get(&self, name: &str) -> Option<&Val> {
        self.binds.iter().find(|b| b.0 == name).map(|b| &b.1)
    }

    /// The first binder's value (the key of a goal with one binder; none for a goal with no `each`): for a host that
    /// keys something by the first `each` value alone.
    pub fn first_each(&self) -> &Val {
        match (&self.key, self.binds.first()) {
            (Val::None, _) | (_, None) => &self.key,
            (_, Some(b)) => &b.1,
        }
    }
}

struct CBind {
    slot: usize,
    eq: bool,
    set: Ex,
    filter: Option<Ex>,
}

impl CBind {
    /// The values the binder takes in this frame: `x = e` one, `x in S` S's elements in order (a set with no value: none).
    fn items(&self, fr: &mut Frame, h: &dyn Host, line: u32) -> Res<Vec<Val>> {
        let v = (self.set)(fr, h)?;
        if self.eq {
            return Ok(vec![v]);
        }
        match v {
            Val::Set(s) => Ok(s.to_vec()),
            Val::None => Ok(Vec::new()),
            _ => Err(Fault {
                line,
                msg: "`each` over something that is not a set".into(),
            }),
        }
    }
}

/// A form's binders and their names with their slots.
type Binders = (Vec<CBind>, Vec<(String, usize)>);

/// The binders of a form's `each` (a goal's or a rule's), lowered: (binders, their names). The first binder's name is
/// the form's situation, which a response table reads (`Comp::form_sit`).
fn lower_each(c: &mut Comp, f: &Form) -> Result<Binders, String> {
    let mut binds = Vec::new();
    let mut names = Vec::new();
    if let Some(C::Each(bd)) = f
        .clauses
        .iter()
        .map(|c| &c.c)
        .find(|c| matches!(c, C::Each(_)))
    {
        for p in &bd.parts {
            let set = c.expr(&p.set)?;
            let slot = c.slot(&p.var);
            let filter = match &p.filter {
                Some(x) => {
                    let f = c.expr(x)?;
                    let mut slots: Vec<usize> = binds.iter().map(|b: &CBind| b.slot).collect();
                    slots.push(slot);
                    Some(c.each_part("filter", x.line(), slots, probe::Truth::Cond, f))
                }
                None => None,
            };
            names.push((p.var.clone(), slot));
            binds.push(CBind {
                slot,
                eq: p.eq,
                set,
                filter,
            });
        }
        // (a `choose ... from T` in the form's `do` reads the instance's situation.)
        c.form_sit = bd.parts.first().map(|p| p.var.clone());
    }
    Ok((binds, names))
}

/// `enabled by S` lowered: a condition that holds where the switch is above 0.
fn lower_enabled(c: &mut Comp, f: &Form) -> Result<Option<Ex>, String> {
    let Some(e) = f.find(|x| {
        if let C::Enabled(e) = x {
            Some(e.clone())
        } else {
            None
        }
    }) else {
        return Ok(None);
    };
    let v = c.expr(&e)?;
    let on: Ex = Box::new(move |fr: &mut Frame, h: &dyn Host| {
        let x = v(fr, h)?;
        Ok(Val::Bool(x.num().is_some_and(|n| n > 0)))
    });
    Ok(Some(c.form_part("enabled by", e.line(), on)))
}

/// One `wants` alternative of a goal: its mobility class and its parts (role, kind, count).
type WantsAlt = (Option<String>, Vec<(String, String, Ex)>);

/// A compiled goal.
pub struct Goal {
    pub name: String,
    pub priority: u8,
    pub line: u32,
    /// Its scope words (all must hold; `any` always does).
    pub scope: Vec<String>,
    slots: usize,
    binds: Vec<CBind>,
    names: Vec<(String, usize)>,
    when: Option<Ex>,
    /// Its `where` definitions in order: slot, value, and whether its `when` reads it (evaluated before the `when`).
    defs: Vec<(usize, Ex, bool)>,
    score: Ex,
    /// The `wants` alternatives: (mobility class, its parts (role, kind, count)).
    wants: Vec<WantsAlt>,
    min_all: bool,
    min: Option<Ex>,
    cooldown: Option<(Ex, usize)>,
    /// The binding's step (a probe gives a cooldown's rest in seconds).
    step_ms: Option<u32>,
    acts: Do,
    /// `priority as X`: X's slot and the host's `priority` field of its kind.
    priority_as: Option<(usize, u16)>,
    /// The parts of its orders its `critical` clause marks (empty: none), and its `if` (the `start` only where it
    /// holds).
    pub critical: Vec<String>,
    critical_if: Option<Ex>,
    /// `takes T [rows | except]`.
    takes: Vec<tables::TakesDef>,
    /// The allocation's clauses (the host's allocation reads them through `give_by`, `until_holds`, `effects_with` and
    /// the numbers below): the granted units' slots (`group` and each wanted role), `give by e [if C]` with the slot of
    /// `U`, each `until C` by its role, and `max`, `pick`, `switch margin`, `inertia`. A clause that does not lower is
    /// kept as its error and faults only where the host asks for it, so the goal itself still runs.
    role_slots: Vec<(String, usize)>,
    give: Option<Lowered<(usize, Ex, Option<Ex>)>>,
    until: Vec<(String, Lowered<Ex>)>,
    /// A tactic's `min until C`: the first group's value floor.
    min_until: Option<Lowered<Ex>>,
    max: Option<Lowered<Ex>>,
    pick: Option<Lowered<Ex>>,
    switch_margin: Option<Lowered<Ex>>,
    inertia: Option<Lowered<Ex>>,
    /// `enabled by S`: the switch whose value 0 turns the goal off.
    enabled: Option<Ex>,
    /// Compiled under `LegacyEval`: an instance's key is its first binder's value alone.
    legacy: bool,
    /// `in L`: the loop it is placed in (see `Rule::in_loop`).
    pub in_loop: Option<String>,
    /// The slots of the `in L` loop's parameters, in their order (`instances_in` presets them; they are the last of an
    /// instance's `binds`, so the instance's later calls read them too).
    loop_slots: Vec<usize>,
}

/// A clause lowered for the allocation, or why it is not (with its line).
type Lowered<T> = Result<T, (u32, String)>;

fn lowered<T>(l: &Lowered<T>) -> Res<&T> {
    l.as_ref().map_err(|(line, msg)| Fault {
        line: *line,
        msg: msg.clone(),
    })
}

impl Goal {
    /// The frame of an instance this goal gave: its `each` and `where` values in their slots, every other slot none.
    fn frame_of(&self, inst: &GoalInst) -> Frame {
        let mut fr = Frame::new(self.slots);
        for ((_, s), (_, v)) in self.names.iter().zip(&inst.binds) {
            fr.slots[*s] = v.clone();
        }
        fr
    }

    /// The granted units into the frame: each role's set in its slot, and `group` all of them (in ascending order).
    fn bind_roles(&self, fr: &mut Frame, roles: &[(String, Val)]) {
        let mut all: Vec<Val> = Vec::new();
        for (role, v) in roles {
            if let Some((_, s)) = self.role_slots.iter().rev().find(|(n, _)| n == role) {
                fr.slots[*s] = v.clone();
            }
            if let Val::Set(xs) = v {
                all.extend(xs.iter().cloned());
            }
        }
        all.sort();
        all.dedup();
        if let Some((_, s)) = self.role_slots.iter().find(|(n, _)| n == "group") {
            fr.slots[*s] = Val::Set(Arc::new(all));
        }
    }

    /// Does the goal hand out units (a `wants` other than `none`)? The allocation is the host's.
    pub fn allocates(&self) -> bool {
        !self.wants.is_empty()
    }

    /// `min wants`: all or nothing (`GoalInst::min` is then the sum of the counts; an `until` want counts as
    /// `UNTIL_COUNT`).
    pub fn min_wants(&self) -> bool {
        self.min_all
    }

    /// Has the goal a `give by` clause?
    pub fn has_give_by(&self) -> bool {
        self.give.is_some()
    }

    /// `give by e [if C]` for one unit of an instance (`U` is the unit): its key in thousandths (lowest first), `None`
    /// where its `if` fails (the unit is not handed out to this instance). Without the clause every unit's key is 0.
    pub fn give_by(&self, h: &dyn Host, inst: &GoalInst, unit: &Val) -> Res<Option<i64>> {
        let Some(g) = &self.give else {
            return Ok(Some(0));
        };
        let (slot, key, cond) = lowered(g)?;
        let mut fr = self.frame_of(inst);
        fr.slots[*slot] = unit.clone();
        if let Some(c) = cond {
            if c(&mut fr, h)? != Val::Bool(true) {
                return Ok(None);
            }
        }
        let k = key(&mut fr, h)?;
        k.num().map(Some).ok_or(Fault {
            line: self.line,
            msg: format!("`give by` gave {k:?}, no number"),
        })
    }

    /// `wants role: until C of K` for an instance with `assigned` (a set of units) in the role (and `group`): whether
    /// C holds. `None`: the role has no `until`.
    pub fn until_holds(
        &self,
        h: &dyn Host,
        inst: &GoalInst,
        role: &str,
        assigned: &Val,
    ) -> Res<Option<bool>> {
        let Some((_, c)) = self.until.iter().find(|(r, _)| r == role) else {
            return Ok(None);
        };
        let c = lowered(c)?;
        let mut fr = self.frame_of(inst);
        self.bind_roles(&mut fr, &[(role.to_string(), assigned.clone())]);
        Ok(Some(c(&mut fr, h)? == Val::Bool(true)))
    }

    /// `min until C` for an instance with `assigned` (the units its first group would take) in `role` (and `group`):
    /// whether C holds. `None`: the tactic has no `min until`.
    pub fn min_until_holds(
        &self,
        h: &dyn Host,
        inst: &GoalInst,
        role: &str,
        assigned: &Val,
    ) -> Res<Option<bool>> {
        let Some(c) = &self.min_until else {
            return Ok(None);
        };
        let c = lowered(c)?;
        let mut fr = self.frame_of(inst);
        self.bind_roles(&mut fr, &[(role.to_string(), assigned.clone())]);
        Ok(Some(c(&mut fr, h)? == Val::Bool(true)))
    }

    fn number(&self, e: &Option<Lowered<Ex>>, h: &dyn Host, inst: &GoalInst) -> Res<Option<i64>> {
        let Some(e) = e else { return Ok(None) };
        let e = lowered(e)?;
        let mut fr = self.frame_of(inst);
        let v = e(&mut fr, h)?;
        v.num().map(Some).ok_or(Fault {
            line: self.line,
            msg: format!("an allocation clause gave {v:?}, no number"),
        })
    }

    /// `max e`: the most units an instance takes (a whole number), if the goal says.
    pub fn max_units(&self, h: &dyn Host, inst: &GoalInst) -> Res<Option<i64>> {
        Ok(self.number(&self.max, h, inst)?.map(|n| n / MILLI))
    }

    /// `pick e`: how many of the goal's instances the allocation grants a think (a whole number), if the goal says.
    pub fn pick(&self, h: &dyn Host, inst: &GoalInst) -> Res<Option<i64>> {
        Ok(self.number(&self.pick, h, inst)?.map(|n| n / MILLI))
    }

    /// `switch margin e`: in thousandths of the score's unit, if the goal says.
    pub fn switch_margin(&self, h: &dyn Host, inst: &GoalInst) -> Res<Option<i64>> {
        self.number(&self.switch_margin, h, inst)
    }

    /// `inertia e`: in thousandths of the score's unit, if the goal says.
    pub fn inertia(&self, h: &dyn Host, inst: &GoalInst) -> Res<Option<i64>> {
        self.number(&self.inertia, h, inst)
    }

    /// The effects of an instance's `do` with the units the allocation granted it: each role's set in its name, all
    /// of them in `group` (`GoalInst::effects` has them with every role none). A `do first` runs the item
    /// `instances` chose for the instance (`GoalInst::first`), so both give the same choice.
    pub fn effects_with(
        &self,
        h: &dyn Host,
        inst: &GoalInst,
        roles: &[(String, Val)],
    ) -> Res<Vec<Effect>> {
        let mut fr = self.frame_of(inst);
        self.bind_roles(&mut fr, roles);
        self.acts.run_as(inst.first, &mut fr, h)
    }

    /// Its frame's slots (a profile reads them).
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// Every instance of this think (its binders' values in their sets' order), with the running and
    /// cooling ones left out (the running one keeps its units through its operation; a cooling one
    /// waits its `cooldown`).
    pub fn instances(&self, h: &dyn Host) -> Res<Vec<GoalInst>> {
        self.instances_in(h, &[])
    }

    /// `instances` for one instance of the loop the goal is placed in (`in L`): `args` are its values of L's parameters
    /// (see `Rule::fire_in`).
    pub fn instances_in(&self, h: &dyn Host, args: &[Val]) -> Res<Vec<GoalInst>> {
        let mut out = Vec::new();
        if !self.scope.iter().all(|s| h.scope(s)) {
            note_scope(&self.scope, self.line, h);
            return Ok(out);
        }
        if !enabled_on(&self.enabled, self.slots, h)? {
            return Ok(out);
        }
        let mut fr = Frame::new(self.slots);
        for (s, v) in self.loop_slots.iter().zip(args) {
            fr.slots[*s] = v.clone();
        }
        self.bind(0, &mut fr, h, &mut out)?;
        for t in &self.takes {
            t.adopt_into(h, &mut out)?;
        }
        Ok(out)
    }

    fn bind(&self, i: usize, fr: &mut Frame, h: &dyn Host, out: &mut Vec<GoalInst>) -> Res<()> {
        if i == self.binds.len() {
            return self.one(fr, h, out);
        }
        let b = &self.binds[i];
        for x in b.items(fr, h, self.line)? {
            fr.slots[b.slot] = x;
            if let Some(f) = &b.filter {
                if f(fr, h)? != Val::Bool(true) {
                    continue;
                }
            }
            self.bind(i + 1, fr, h, out)?;
        }
        Ok(())
    }

    fn one(&self, fr: &mut Frame, h: &dyn Host, out: &mut Vec<GoalInst>) -> Res<()> {
        // The key: the one binder's value, or the tuple of every binder's value (instances of two binders that share
        // their first value are two instances).
        // (`LegacyEval`: the first binder's value alone.)
        let key = match self.binds.as_slice() {
            [] => Val::None,
            [b, ..] if self.legacy => fr.slots[b.slot].clone(),
            [b] => fr.slots[b.slot].clone(),
            bs => Val::Tuple(bs.iter().map(|b| fr.slots[b.slot].clone()).collect()),
        };
        let (running, ended) = h.instance(&self.name, &key);
        // (Under a probe: the instance's key where the goal has an `each`.)
        let of = || (key != Val::None).then(|| key.clone());
        if running {
            if let Some(p) = h.probe() {
                p.note(
                    "running",
                    "already running",
                    self.line,
                    Val::Bool(false),
                    of(),
                );
            }
            return Ok(());
        }
        if let Some((d, slot)) = &self.cooldown {
            let per = fr.slots[*slot].clone();
            let (_, ended) = if per == key {
                (false, ended)
            } else {
                h.instance(&self.name, &per)
            };
            if let Some(t) = ended {
                let until = t + d(fr, h)?.num().unwrap_or(0) / MILLI;
                if h.now() < until {
                    if let Some(p) = h.probe() {
                        // (The seconds left, where the binding's step is known; else the ticks.)
                        let step = self.step_ms.map_or(MILLI, i64::from);
                        let left = Val::Num((until - h.now()) * step);
                        p.note("cooldown", "cooldown left", self.line, left, of());
                    }
                    return Ok(());
                }
            }
        }
        // The `where` definitions the `when` reads, the `when`, the other definitions (see `Rule::fire`).
        if !run_defs(&self.defs, true, fr, h)? {
            return Ok(());
        }
        if let Some(w) = &self.when {
            if w(fr, h)? != Val::Bool(true) {
                return Ok(());
            }
        }
        if !run_defs(&self.defs, false, fr, h)? {
            return Ok(());
        }
        // The first alternative that fits (by terrain, and with several by roster); none: no instance.
        let several = self.wants.len() > 1;
        let alt = self.wants.iter().find(|(m, parts)| {
            h.fits(
                m.as_deref(),
                &parts.iter().map(|p| p.1.clone()).collect::<Vec<_>>(),
                &key,
                several,
            )
        });
        if alt.is_none() && !self.wants.is_empty() {
            if let Some(p) = h.probe() {
                let text = "no wants alternative fits";
                p.note("wants", text, self.line, Val::Bool(false), of());
            }
            return Ok(());
        }
        let score = (self.score)(fr, h)?.num().ok_or(Fault {
            line: self.line,
            msg: "the score is no number".into(),
        })?;
        let mut wants = Vec::new();
        for (role, kind, n) in alt.map_or(&[][..], |a| &a.1[..]) {
            wants.push((
                role.clone(),
                kind.clone(),
                n(fr, h)?.num().unwrap_or(0) / MILLI,
            ));
        }
        let all: i64 = wants.iter().map(|w| w.2).sum();
        let min = if self.min_all {
            all
        } else if let Some(m) = &self.min {
            m(fr, h)?.num().unwrap_or(0) / MILLI
        } else {
            0
        };
        let (first, effects) = self.acts.run(fr, h)?;
        let binds = self
            .names
            .iter()
            .map(|(n, s)| (n.clone(), fr.slots[*s].clone()))
            .collect();
        let priority = match self.priority_as {
            None => self.priority,
            Some((slot, field)) => match h.field(&fr.slots[slot], field).map_err(|msg| Fault {
                line: self.line,
                msg,
            })? {
                Val::Num(p) if (0..=4 * MILLI).contains(&p) => (p / MILLI) as u8,
                other => {
                    return Err(Fault {
                        line: self.line,
                        msg: format!("`priority as`: a priority is P0-P4, found {other:?}"),
                    })
                }
            },
        };
        let critical_start = self.critical.iter().any(|p| p == "start")
            && match &self.critical_if {
                None => true,
                Some(c) => c(fr, h)? == Val::Bool(true),
            };
        out.push(GoalInst {
            binds,
            key,
            score,
            wants,
            min,
            effects,
            priority,
            critical_start,
            adopted: Vec::new(),
            first,
        });
        Ok(())
    }
}

// ------------------------------------------------------------------ the compiler

struct Comp<'a> {
    b: &'a Binding,
    t: &'a HostTable,
    params: &'a BTreeMap<String, f64>,
    scope: Vec<(String, usize)>,
    /// Local functions: name -> (param slots, body).
    funcs: BTreeMap<String, (Vec<usize>, Arc<Ex>)>,
    slots: usize,
    /// Names whose type is a kind (for fields): slot -> kind.
    kinds: BTreeMap<usize, String>,
    /// How deep defines are being lowered inside each other.
    depth: u32,
    /// Inside a metric's reference formula: the slot its sub-reads add their tiers, ages and confidences to.
    meta_slot: Option<usize>,
    /// Inside a reference formula: the binding's `using need: query` adapters.
    using: Vec<(String, String)>,
    /// The name whose situation a `choose ... from T` reads (a goal's first `each` name; none: the root).
    form_sit: Option<String>,
    /// Inside a text query's body (its iterations spend the fuel).
    in_query: u32,
    /// The deepest `depth` a define's lowering began at (a shared body's nesting, `SharedBody::depth`).
    max_depth: u32,
    /// The compile runs under `probe::Probing`: its closures are wrapped for a `Probe`.
    probing: bool,
    /// Under a probe: the argument expressions of the call being lowered.
    arg_of: Vec<*const Expr>,
    /// The name of the form (or define, text query, loop) being lowered and how many draws it holds so far: a draw's
    /// site.
    site: (String, u32),
    /// The compile runs under `LegacyEval`.
    legacy: bool,
}

impl<'a> Comp<'a> {
    fn new(b: &'a Binding, t: &'a HostTable, params: &'a BTreeMap<String, f64>) -> Comp<'a> {
        Comp {
            b,
            t,
            params,
            scope: Vec::new(),
            funcs: BTreeMap::new(),
            slots: 0,
            kinds: BTreeMap::new(),
            depth: 0,
            meta_slot: None,
            using: Vec::new(),
            form_sit: None,
            in_query: 0,
            max_depth: 0,
            site: (String::new(), 0),
            legacy: LEGACY_EVAL.with(Cell::get),
            probing: probe::Probing::on(),
            arg_of: Vec::new(),
        }
    }

    /// A labelled part of a form; without a probe `x` itself.
    fn form_part(&self, label: &str, line: u32, x: Ex) -> Ex {
        if !self.probing {
            return x;
        }
        probe::part(probe::Meta::part(label, line), x)
    }

    /// A part whose condition is read once per element of the form's `each` (the element's values in `slots`);
    /// no slots (no `each`): a part alone.
    fn each_part(
        &self,
        label: &str,
        line: u32,
        slots: Vec<usize>,
        truth: probe::Truth,
        x: Ex,
    ) -> Ex {
        if !self.probing {
            return x;
        }
        let x = if slots.is_empty() {
            x
        } else {
            probe::element(slots, truth, x)
        };
        self.form_part(label, line, x)
    }

    /// The condition or value read once per element of a set (the element in `slot`).
    fn element(&self, slot: usize, truth: probe::Truth, x: Ex) -> Ex {
        if !self.probing {
            return x;
        }
        probe::element(vec![slot], truth, x)
    }

    /// Under a probe: has a call or a read a body of its own (a define's, a query's, a local function's), and is it a
    /// top-level one's?
    fn body_of(&self, e: &Expr) -> (bool, bool) {
        match e {
            Expr::Call { name, .. } => {
                if self.funcs.contains_key(name) {
                    (true, false)
                } else {
                    let shared = self.lookup(name).is_none() && self.define(name).is_some();
                    (shared, shared)
                }
            }
            Expr::Path { parts, .. } if parts.len() == 1 && self.lookup(&parts[0]).is_none() => {
                let define = self.define(&parts[0]).is_some_and(|d| d.params.is_empty());
                (define, define)
            }
            _ => (false, false),
        }
    }

    /// `expr` under a probe: the closure as a node, a call's arguments marked.
    fn expr_probed(&mut self, e: &Expr) -> Result<Ex, String> {
        let at = self.arg_of.iter().position(|&a| std::ptr::eq(a, e));
        let (body, shared) = self.body_of(e);
        let outer = std::mem::take(&mut self.arg_of);
        if let Expr::Call { args, .. } = e {
            self.arg_of = args.iter().map(|a| &a.e as *const Expr).collect();
        }
        let x = self.expr_plain(e);
        self.arg_of = outer;
        let mut x = x?;
        if let Some(meta) = probe::Meta::expr(e, body, shared) {
            x = probe::node(meta, x);
        }
        if let Some(at) = at {
            x = probe::argument(at as u32, x);
        }
        Ok(x)
    }

    /// The lowering of the form (define, text query, loop) `name` starts: its draws are numbered from 0.
    fn named(mut self, name: &str) -> Self {
        self.site = (name.to_string(), 0);
        self
    }

    /// The shared body of the define or query `name` for this place of the compile (`SharedBody`), lowered at its first
    /// call site of the session; `None` where it is lowered inline: no session, or inside a reference formula (its
    /// sub-reads add to the formula's meta slot, its `using` adapters).
    fn shared_body(
        &mut self,
        name: &str,
        d: &DefineDecl,
        line: u32,
    ) -> Result<Option<Arc<SharedBody>>, String> {
        if self.meta_slot.is_some() || !self.using.is_empty() {
            return Ok(None);
        }
        let in_query = self.in_query > 0 || d.query;
        let key: BodyKey = (
            name.to_string(),
            in_query,
            self.form_sit.clone(),
            self.b as *const Binding as usize,
            self.t as *const HostTable as usize,
            self.params as *const BTreeMap<String, f64> as usize,
        );
        // (None: no session; Some(None): not lowered yet.)
        let known = SHARED.with(|s| s.borrow().as_ref().map(|m| m.get(&key).cloned()));
        let sb = match known {
            None => return Ok(None),
            Some(Some(found)) => found,
            Some(None) => {
                let mut c = Comp::new(self.b, self.t, self.params);
                c.in_query = in_query as u32;
                c.form_sit = self.form_sit.clone();
                let (params, body) = c.define_body(name, d, line)?;
                let found = Arc::new(SharedBody {
                    params,
                    slots: c.slots,
                    body,
                    depth: c.max_depth,
                });
                SHARED.with(|s| {
                    if let Some(m) = s.borrow_mut().as_mut() {
                        m.insert(key, found.clone());
                    }
                });
                found
            }
        };
        // (The nesting limit as at an inline lowering: this site's depth plus the body's own.)
        if self.depth + sb.depth > 32 {
            return fault(line, format!("the define `{name}` nests too deep"));
        }
        self.max_depth = self.max_depth.max(self.depth + sb.depth);
        Ok(Some(sb))
    }

    /// A define's or query's body at this call site: shared with its other sites (`shared_body`), with its region of
    /// the frame from the reading expression's base, else lowered in place (a query's counts its steps: `in_query`).
    fn placed_body(&mut self, name: &str, d: &DefineDecl, line: u32) -> Result<Body, String> {
        if let Some(sb) = self.shared_body(name, d, line)? {
            let region = self.slots;
            self.slots += sb.slots;
            return Ok(Body::Shared(sb, region));
        }
        self.in_query += u32::from(d.query);
        let lowered = self.define_body(name, d, line);
        self.in_query -= u32::from(d.query);
        let (slots, body) = lowered?;
        Ok(Body::Inline(slots, body))
    }

    /// A text query's number (its place among the binding's defines and queries, by name): its cache key.
    fn query_id(&self, name: &str) -> u32 {
        self.b
            .defines
            .keys()
            .position(|k| k == name)
            .unwrap_or(usize::MAX) as u32
    }

    /// A call of the text query `name`: its arguments, then its value from the think's cache (a query reading no live
    /// state), the frame's (one reading live state) or its body; a query iterating no set is evaluated inline as a
    /// define. Every call spends a step.
    fn query_call(
        &mut self,
        name: &str,
        d: &DefineDecl,
        xs: Vec<Ex>,
        line: u32,
    ) -> Result<Ex, String> {
        let qid = self.query_id(name);
        // a `kept` query takes the cached path of an iterating one: its value per argument tuple, in the frame's cache
        // or the think's as the body's reads allow (a body that reads its form keeps its value in the frame alone, as
        // an iterating one does)
        let iterates = d.kept
            || d.e.any(&|x| {
                matches!(
                    x,
                    Expr::Agg { .. } | Expr::Quant { .. } | Expr::Filter { .. }
                )
            });
        let live = self.b.reads_live(name);
        let body = self.placed_body(name, d, line)?;
        // One value for its arguments wherever a phase's forms read it, so a host's think cache may keep it: a shared
        // body (lowered alone, with its parameters only; an inline one may read a metric's `using`) that reads nothing
        // of the form or moment evaluating it (`Binding::reads_context`).
        let shared = matches!(body, Body::Shared(..));
        let keep = shared && !self.b.reads_context(name);
        // A versioned think cache also keeps one that reads marks (`since`) or tasks: the host counts their changes
        // (`Host::fact_since` notes `DEP_FACTS`, `Host::task` notes `DEP_STATE`), so a change between two reads
        // evaluates it again.
        let keep_versioned = shared && self.b.context_read_except(name, &versioned_read).is_none();
        #[cfg(feature = "prof")]
        if !keep_versioned {
            crate::prof::note_unkept(
                name,
                self.b
                    .context_read(name)
                    .unwrap_or_else(|| "lowered inline".into()),
            );
        }
        if body.params().len() != xs.len() {
            return fault(
                line,
                format!("the query `{name}` takes {} arguments", body.params().len()),
            );
        }
        let pname: Arc<str> = name.into();
        let eval = move |fr: &mut Frame, h: &dyn Host, args: Vec<Val>| -> Res<Val> {
            let qs = h.queries();
            if let Some(q) = qs {
                q.costs.borrow_mut().entry(pname.clone()).or_default().calls += 1;
                q.spend(1, line)?;
            }
            if !iterates {
                let at = body.enter(fr);
                for (s, a) in body.params().iter().zip(args) {
                    fr.slots[at + *s] = a;
                }
                return body.run(fr, h);
            }
            let key = (qid, args);
            // The host's versioned think cache: kept across the whole think, served while the classes the value read
            // stand still (its counters unchanged), and noting those classes in any recording the reader sits inside.
            let versions = h.cache_versions();
            let versioned = versions.is_some() && h.think_cache().is_some() && keep_versioned;
            // An instance's frame shares the cache only in values that read nothing of the form.
            let own = versioned && h.instance_frame();
            if versioned {
                let (mv, sv) = versions.unwrap();
                if let Some((v, deps)) = h.think_cache().unwrap().get_v(&key, mv, sv) {
                    if !(own && deps & DEP_FORM != 0) {
                        h.dep_note(deps);
                        return Ok(v);
                    }
                }
                if let Some(v) = fr.cache.get(&key).cloned() {
                    h.dep_note(DEP_ALL);
                    return Ok(v);
                }
            }
            let hit = match (live, qs) {
                (false, Some(_)) => h
                    .view_cache()
                    .and_then(|c| c.cache.borrow().get(&key).cloned()),
                _ => fr.cache.get(&key).cloned(),
            };
            if let Some(v) = hit {
                return Ok(v);
            }
            // the host's cache across the forms of a phase (`Host::think_cache`)
            let kept = if keep && !versioned {
                h.think_cache()
            } else {
                None
            };
            if let Some(v) = kept.and_then(|c| c.get(&key)) {
                return Ok(v);
            }
            let at = body.enter(fr);
            for (s, a) in body.params().iter().zip(&key.1) {
                fr.slots[at + *s] = a.clone();
            }
            #[cfg(feature = "prof")]
            let _prof = crate::prof::Scope::new(b'q', &pname);
            #[cfg(feature = "prof")]
            let rep = crate::prof::repeat_begin(qid, &key.1).then(std::time::Instant::now);
            if versioned {
                h.dep_begin();
            }
            let v = match qs {
                Some(q) => {
                    q.costs.borrow_mut().entry(pname.clone()).or_default().evals += 1;
                    let outer = q.stack.borrow().is_empty();
                    q.stack.borrow_mut().push(pname.clone());
                    let t0 = outer.then(Instant::now);
                    let v = body.run(fr, h);
                    if let Some(t0) = t0 {
                        q.nanos.set(q.nanos.get() + t0.elapsed().as_nanos() as u64);
                    }
                    q.stack.borrow_mut().pop();
                    v
                }
                None => body.run(fr, h),
            };
            #[cfg(feature = "prof")]
            if let Some(t) = rep {
                crate::prof::repeat_end(&pname, t.elapsed().as_nanos() as u64);
            }
            let deps = if versioned { h.dep_end() } else { 0 };
            let v = v?;
            if own && deps & DEP_FORM != 0 {
                // an instance's value that read its form: this frame's alone
                fr.cache.insert(key, v.clone());
                return Ok(v);
            }
            if versioned {
                // Kept for the think while the classes it read stand still; a counter moved during the evaluation
                // itself (none should) leaves it to this frame only.
                if h.cache_versions() == versions {
                    let (mv, sv) = versions.unwrap();
                    h.think_cache()
                        .unwrap()
                        .insert_v(key, v.clone(), mv, sv, deps);
                    return Ok(v);
                }
            }
            if let Some(c) = kept {
                // (the frame reads it there too: the frame's cache is looked at first and misses)
                c.insert(key, v.clone());
                return Ok(v);
            }
            match (live, qs) {
                (false, Some(_)) => {
                    if let Some(c) = h.view_cache() {
                        c.cache.borrow_mut().insert(key, v.clone());
                    }
                }
                _ => {
                    fr.cache.insert(key, v.clone());
                }
            }
            Ok(v)
        };
        let lname: Arc<str> = name.into();
        Ok(Box::new(move |fr, h| {
            let mut args = Vec::with_capacity(xs.len());
            for x in &xs {
                args.push(x(fr, h)?);
            }
            // The decision-input log (inputs.rs): the query, its arguments and its value, its body one level deeper.
            match h.inputs() {
                None => eval(fr, h, args),
                Some(l) => {
                    let at = l.open(InputKind::Query, &lname, &args);
                    let v = l.inside(|| eval(fr, h, args));
                    l.close(at, v.as_ref().ok());
                    v
                }
            }
        }))
    }

    /// A seeded draw (parse.rs puts its shape first): `draw uniform(a, b)` a number from a to b (both included, in the
    /// fixed point's steps), `draw chance(p)` true with the share p, `draw x in S [: C] [by w]` an element of S where C
    /// holds, by the weights w (none: alike; a weight not above 0 leaves the element out; nothing left: none). Its bits
    /// are `draw_hash` of the host's seed, the draw's site (below) and its key: `once per K` the value of K,
    /// `once per match` and `once per player` nothing (one value a game); a draw without `once` the time and how many
    /// times the site drew at that time (a new value at each read).
    fn draw(&mut self, once: bool, parts: &[Expr], line: u32) -> Result<Ex, String> {
        let shape = parts
            .first()
            .and_then(Expr::name)
            .unwrap_or_default()
            .to_string();
        let n = match shape.as_str() {
            "uniform" => 3,
            "chance" => 2,
            "in" => 5,
            _ => return fault(line, "a draw of no known shape"),
        };
        if parts.len() < n {
            return fault(line, "a draw lacks its parts");
        }
        // The site: the name of the form (define, text query) the draw stands in, its ordinal among that form's draws,
        // and its parts as written without their lines (a comment or a line above changes nothing; the same text in
        // two forms draws apart, and a draw in a define is one draw wherever the define is read).
        let ordinal = self.site.1;
        self.site.1 += 1;
        let site = fnv(
            0xcbf2_9ce4_8422_2325,
            format!(
                "{}#{ordinal}:{}",
                self.site.0,
                without_lines(&format!("{:?}", &parts[..n]))
            )
            .as_bytes(),
        );
        let absent = |e: &Expr| matches!(e, Expr::Tuple { items, .. } if items.is_empty());
        // The shape's own parts (`in`: the set, then the filter and the weight inside the element's scope).
        let mut xs: Vec<Option<Ex>> = Vec::new();
        let mut slot = None;
        match shape.as_str() {
            "in" => {
                let var = match parts[1].name() {
                    Some(w) => w.to_string(),
                    _ => return fault(line, "a draw from a set names its element"),
                };
                xs.push(Some(self.expr(&parts[2])?));
                slot = Some(self.slot(&var));
                for p in &parts[3..5] {
                    xs.push(if absent(p) { None } else { Some(self.expr(p)?) });
                }
                self.scope.pop();
            }
            _ => {
                for p in &parts[1..n] {
                    xs.push(Some(self.expr(p)?));
                }
            }
        }
        let key: Option<Ex> = match parts.get(n) {
            Some(k) if once => Some(self.expr(k)?),
            _ => None,
        };
        let counted = self.in_query > 0;
        let num = move |v: Val, what: &str| -> Res<i64> {
            v.num().ok_or(Fault {
                line,
                msg: format!("a draw's {what} is no number"),
            })
        };
        Ok(Box::new(move |fr, h| {
            let seed = h.seed().ok_or(Fault {
                line,
                msg: "this host draws nothing (no seed)".into(),
            })?;
            let keyv: Vec<Val> = match &key {
                Some(k) => vec![k(fr, h)?],
                None => Vec::new(),
            };
            // A draw without `once`: the time and how many times its site drew in this think (the host's draw state),
            // or in this evaluation (a host with none).
            let count = if once {
                (0, 0)
            } else {
                let now = h.now();
                let n = match h.draws() {
                    Some(d) => d.next(now, site),
                    None => {
                        let c = fr.draws.entry(site).or_insert(0);
                        *c += 1;
                        *c
                    }
                };
                (now, n)
            };
            let bits = draw_hash(seed, site, &keyv, count);
            let ex = |i: usize| xs[i].as_ref().expect("a draw's part");
            match shape.as_str() {
                "uniform" => {
                    let a = num(ex(0)(fr, h)?, "low end")?;
                    let b = num(ex(1)(fr, h)?, "high end")?;
                    if b < a {
                        return Err(Fault {
                            line,
                            msg: "`draw uniform(a, b)` with b below a".into(),
                        });
                    }
                    Ok(Val::Num(a + below(bits, (b - a) as u128 + 1) as i64))
                }
                "chance" => {
                    let p = num(ex(0)(fr, h)?, "share")?.clamp(0, MILLI);
                    Ok(Val::Bool((below(bits, 1_000_000) as i64) < p * MILLI))
                }
                _ => {
                    let items = match ex(0)(fr, h)? {
                        Val::Set(s) => s,
                        Val::None => Arc::new(Vec::new()),
                        _ => {
                            return Err(Fault {
                                line,
                                msg: "a draw from no set".into(),
                            })
                        }
                    };
                    let slot = slot.expect("the element's slot");
                    let mut weighed: Vec<(i128, Val)> = Vec::new();
                    for x in items.iter() {
                        if counted {
                            spend(h, 1, line)?;
                        }
                        fr.slots[fr.base + slot] = x.clone();
                        if let Some(c) = &xs[1] {
                            if c(fr, h)? != Val::Bool(true) {
                                continue;
                            }
                        }
                        let w = match &xs[2] {
                            Some(w) => num(w(fr, h)?, "weight")? as i128,
                            None => MILLI as i128,
                        };
                        if w > 0 {
                            weighed.push((w, x.clone()));
                        }
                    }
                    let total: i128 = weighed.iter().map(|w| w.0).sum();
                    if total <= 0 {
                        return Ok(Val::None);
                    }
                    let mut at = below(bits, total as u128) as i128;
                    for (w, x) in weighed {
                        if at < w {
                            return Ok(x);
                        }
                        at -= w;
                    }
                    Ok(Val::None)
                }
            }
        }))
    }
}

/// Evaluates a call's arguments (up to 3 into a buffer on the stack, since a heap buffer can cost more than the call)
/// and hands them to `f`.
fn with_args<T>(xs: &[Ex], fr: &mut Frame, h: &dyn Host, f: impl FnOnce(&[Val]) -> T) -> Res<T> {
    Ok(match xs.len() {
        0 => f(&[]),
        1 => f(&[xs[0](fr, h)?]),
        2 => {
            let a = xs[0](fr, h)?;
            f(&[a, xs[1](fr, h)?])
        }
        3 => {
            let a = xs[0](fr, h)?;
            let b = xs[1](fr, h)?;
            f(&[a, b, xs[2](fr, h)?])
        }
        _ => f(&xs.iter().map(|x| x(fr, h)).collect::<Res<Vec<_>>>()?),
    })
}

pub(crate) fn fault<T>(line: u32, msg: impl Into<String>) -> Result<T, String> {
    Err(format!("line {line}: {}", msg.into()))
}

/// A call's lowered arguments in the places of the query's signature, as the checker matches them: an unlabelled one
/// in the next place by position, a labelled one in its label's place. A place left out before one that was given
/// holds no value; places left out at the end are not passed (a host sees exactly the arguments up to the last given).
fn by_signature(sig: &[SigArg], args: &[Arg], xs: Vec<Ex>) -> Vec<Ex> {
    let mut places: Vec<Option<Ex>> = Vec::new();
    let mut pos = 0;
    for (a, x) in args.iter().zip(xs) {
        let label = a.label.as_ref().and_then(|l| {
            sig.iter()
                .position(|s| s.label.as_deref() == Some(l.as_str()))
        });
        let j = match label {
            Some(j) => j,
            None => {
                pos += 1;
                pos - 1
            }
        };
        if places.len() <= j {
            places.resize_with(j + 1, || None);
        }
        places[j] = Some(x);
    }
    places
        .into_iter()
        .map(|p| p.unwrap_or_else(|| Box::new(|_, _| Ok(Val::None))))
        .collect()
}

/// A set's first element (`none` when empty or no value).
fn first_of(v: &Val, line: u32) -> Res<Val> {
    match v {
        Val::Set(s) => Ok(s.first().cloned().unwrap_or(Val::None)),
        Val::None => Ok(Val::None),
        other => Err(Fault {
            line,
            msg: format!("`first` of {other:?}, no set"),
        }),
    }
}

// ------------------------------------------------------------------ math functions and draws

const LN2: f64 = std::f64::consts::LN_2;

/// e^z by range reduction (z = k ln 2 + r, |r| <= ln 2 / 2) and a Taylor series: IEEE basic operations only, which round
/// exactly, so every platform computes the same bits. The caller keeps z within about +-50.
fn exp_f(z: f64) -> f64 {
    let k = (z / LN2).round();
    let r = z - k * LN2;
    let (mut term, mut sum) = (1.0f64, 1.0f64);
    for i in 1..28 {
        term = term * r / i as f64;
        sum += term;
    }
    let mut k = k as i64;
    while k > 0 {
        sum *= 2.0;
        k -= 1;
    }
    while k < 0 {
        sum /= 2.0;
        k += 1;
    }
    sum
}

/// ln x for x > 0: x = m 2^k with m in [1, 2), ln m = 2 atanh((m - 1) / (m + 1)) by its series (basic operations only).
fn ln_f(x: f64) -> f64 {
    let (mut m, mut k) = (x, 0i64);
    while m >= 2.0 {
        m /= 2.0;
        k += 1;
    }
    while m < 1.0 {
        m *= 2.0;
        k -= 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let (mut term, mut sum) = (s, 0.0f64);
    for i in 0..40 {
        sum += term / (2 * i + 1) as f64;
        term *= s2;
    }
    2.0 * sum + k as f64 * LN2
}

/// The integer square root (floor).
fn isqrt128(v: u128) -> u128 {
    if v < 2 {
        return v;
    }
    let mut x = 1u128 << (64 - v.leading_zeros() / 2).min(127);
    loop {
        let y = (x + v / x) / 2;
        if y >= x {
            break;
        }
        x = y;
    }
    while x * x > v {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= v {
        x += 1;
    }
    x
}

/// A thousandths value of a float result, or why there is none.
fn milli_of(v: f64, op: &str) -> Result<i64, String> {
    let m = (v * MILLI as f64).round();
    if !m.is_finite() || m.abs() > 9.0e18 {
        return Err(format!("`{op}`: the result is too large"));
    }
    Ok(m as i64)
}

/// `sqrt`, `pow`, `exp`, `log` on numbers in thousandths (`b`: pow's exponent), rounded to the nearest thousandth. `sqrt`
/// is exact in integers; `pow` with a whole exponent multiplies in the fixed point (each step toward zero, as `*`);
/// the rest go through `exp_f` and `ln_f`.
pub fn math(op: &str, a: i64, b: i64) -> Result<i64, String> {
    match op {
        "sqrt" => {
            if a < 0 {
                return Err("`sqrt` of a negative number".into());
            }
            // round(sqrt(a / 1000) * 1000) = round(sqrt(a * 1000)) = ceil(isqrt(4 a 1000) / 2)
            let r = isqrt128(4 * a as u128 * MILLI as u128);
            Ok(r.div_ceil(2) as i64)
        }
        "exp" => {
            let z = a as f64 / MILLI as f64;
            if z > 36.0 {
                return Err("`exp`: the result is too large".into());
            }
            if z < -60.0 {
                return Ok(0);
            }
            milli_of(exp_f(z), op)
        }
        "log" => {
            if a <= 0 {
                return Err("`log` of a number not above 0".into());
            }
            milli_of(ln_f(a as f64 / MILLI as f64), op)
        }
        _ => {
            if b % MILLI == 0 {
                let mut e = (b / MILLI).unsigned_abs();
                let (mut base, mut res) = (a as i128, MILLI as i128);
                let big = || "`pow`: the result is too large".to_string();
                while e > 0 {
                    if e & 1 == 1 {
                        res = res.checked_mul(base).ok_or_else(big)? / MILLI as i128;
                    }
                    e >>= 1;
                    if e > 0 {
                        base = base.checked_mul(base).ok_or_else(big)? / MILLI as i128;
                    }
                    if res.abs() > i64::MAX as i128 {
                        return Err(big());
                    }
                }
                if b < 0 {
                    if res == 0 {
                        return Err("`pow`: 0 to a negative power".into());
                    }
                    res = MILLI as i128 * MILLI as i128 / res;
                }
                return i64::try_from(res).map_err(|_| big());
            }
            if a < 0 {
                return Err("`pow` of a negative number to a fractional power".into());
            }
            if a == 0 {
                return if b > 0 {
                    Ok(0)
                } else {
                    Err("`pow`: 0 to a negative power".into())
                };
            }
            let z = b as f64 / MILLI as f64 * ln_f(a as f64 / MILLI as f64);
            if z > 36.0 {
                return Err("`pow`: the result is too large".into());
            }
            if z < -60.0 {
                return Ok(0);
            }
            milli_of(exp_f(z), op)
        }
    }
}

/// A debug text with every `line: N` as `line: _`, to compare two parts written apart, and for a draw's site: the parts
/// of a draw as written, wherever they stand.
pub(crate) fn without_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("line: ") {
        out.push_str(&rest[..i + 6]);
        rest = &rest[i + 6..];
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            out.push('_');
            rest = &rest[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// FNV-1a over bytes, continuing from `h`.
pub(crate) fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for x in bytes {
        h ^= *x as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A value's bytes for a draw's key (stable: by its variant and contents, never by an address or a hash map).
fn key_bytes(v: &Val, out: &mut Vec<u8>) {
    match v {
        Val::Num(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Val::Bool(b) => out.extend_from_slice(&[2, *b as u8]),
        Val::Ent(k, id) => {
            out.push(3);
            out.extend_from_slice(&k.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
        }
        Val::Tuple(items) => {
            out.push(4);
            out.extend_from_slice(&(items.len() as u64).to_le_bytes());
            items.iter().for_each(|x| key_bytes(x, out));
        }
        Val::Set(items) => {
            out.push(5);
            out.extend_from_slice(&(items.len() as u64).to_le_bytes());
            items.iter().for_each(|x| key_bytes(x, out));
        }
        Val::None => out.push(6),
    }
}

/// A draw's 64 random bits: a counter-based generator (no state between draws): FNV-1a over the seed, the draw's site,
/// its key and its count, whitened by SplitMix64's finaliser. The same inputs give the same bits on every platform.
pub fn draw_hash(seed: u64, site: u64, key: &[Val], count: (i64, u64)) -> u64 {
    let mut b = Vec::with_capacity(48);
    b.extend_from_slice(&seed.to_le_bytes());
    b.extend_from_slice(&site.to_le_bytes());
    key.iter().for_each(|k| key_bytes(k, &mut b));
    b.extend_from_slice(&count.0.to_le_bytes());
    b.extend_from_slice(&count.1.to_le_bytes());
    let mut z = fnv(0xcbf2_9ce4_8422_2325, &b);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The parameter that compiles texts with `LegacyEval` (1 or more).
pub const LEGACY_EVAL_PARAM: &str = "taclang.legacy_eval";

thread_local! {
    /// The compile running on this thread uses `LegacyEval`.
    static LEGACY_EVAL: Cell<bool> = const { Cell::new(false) };
}

/// An evaluation that differs from the default in these points, for texts whose recorded decisions must replay
/// unchanged:
/// - `min`, `max`, `argmin`, `argmax` and their `over` forms let an element or argument with no value take part (it
///   compares above every value), `not` of no value, `count` of no set and a quantifier over no set fault;
/// - a binding query's labelled arguments reach the host in the order written, not in the signature's places;
/// - a rule's and a goal's `where` definitions are all evaluated, in order, before the `when`;
/// - a goal instance's key is its first binder's value alone.
///
/// Off by default; on from `begin(true)` until the guard is dropped, or by the parameter `LEGACY_EVAL_PARAM`.
pub struct LegacyEval(bool);

impl LegacyEval {
    /// The compiles on this thread use this evaluation (`on`) until the guard is dropped.
    pub fn begin(on: bool) -> LegacyEval {
        LegacyEval(LEGACY_EVAL.with(|k| k.replace(on)))
    }

    /// Is it in force on this thread?
    pub fn current() -> bool {
        LEGACY_EVAL.with(Cell::get)
    }
}

impl Drop for LegacyEval {
    fn drop(&mut self) {
        let outer = self.0;
        LEGACY_EVAL.with(|k| k.set(outer));
    }
}

/// How a compile numbers the enum values (`Val::Ent(ENUM_KIND, code)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnumCodes {
    /// A value's code is its place in the binding's declaration order (`Binding::enum_order`): removing or adding a
    /// value moves the codes of every value after it. The default.
    #[default]
    Places,
    /// A value's code is `binding::enum_code` of its own name: no other value's declaration, removal or file moves
    /// it. A host that chooses it reads codes with `Program::enum_code` and `Program::enum_name` (or `enum_code`).
    Names,
}

thread_local! {
    /// The enum codes of the compile running on this thread (`EnumCodes::begin`).
    static ENUM_CODES: Cell<EnumCodes> = const { Cell::new(EnumCodes::Places) };
}

impl EnumCodes {
    /// The setting in force on this thread.
    pub fn current() -> EnumCodes {
        ENUM_CODES.with(Cell::get)
    }

    /// The compiles on this thread use `self` until the guard is dropped (the outer setting comes back then).
    pub fn begin(self) -> EnumCodesGuard {
        EnumCodesGuard(ENUM_CODES.with(|k| k.replace(self)))
    }
}

/// `EnumCodes::begin`'s guard: the outer setting it puts back when dropped.
pub struct EnumCodesGuard(EnumCodes);

impl Drop for EnumCodesGuard {
    fn drop(&mut self) {
        let outer = self.0;
        ENUM_CODES.with(|k| k.set(outer));
    }
}

/// `bits` scaled to [0, n): the high part of bits x n.
fn below(bits: u64, n: u128) -> u128 {
    (bits as u128 * n) >> 64
}

fn arith(op: BinOp, a: i64, b: i64, line: u32) -> Res<i64> {
    let r = match op {
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => i64::try_from(a as i128 * b as i128 / MILLI as i128).ok(),
        BinOp::Div => {
            if b == 0 {
                return Err(Fault {
                    line,
                    msg: "a division by zero".into(),
                });
            }
            i64::try_from(a as i128 * MILLI as i128 / b as i128).ok()
        }
        _ => None,
    };
    r.ok_or(Fault {
        line,
        msg: "a number out of range".into(),
    })
}

impl<'a> Comp<'a> {
    fn slot(&mut self, name: &str) -> usize {
        let s = self.slots;
        self.slots += 1;
        self.scope.push((name.to_string(), s));
        s
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        self.scope.iter().rev().find(|v| v.0 == name).map(|v| v.1)
    }

    /// A parameter's value as a read gives it: a number, or for a parameter of an enum's type the enum's value at that
    /// place (`Val::Ent(ENUM_KIND, code)`, as every other read of that value gives it).
    fn param_val(&self, parts: &[String], line: u32) -> Result<Val, String> {
        let key = parts.join(".");
        let Some(e) = self.b.param_enum(&key) else {
            return Ok(Val::Num(self.param(parts, line)?));
        };
        let v = *self.params.get(&key).ok_or(format!(
            "line {line}: the parameter `{key}` is not in the data"
        ))?;
        let name = self
            .b
            .enums
            .get(e)
            .and_then(|vs| {
                (v.fract() == 0.0 && v >= 0.0)
                    .then(|| vs.get(v as usize))
                    .flatten()
            })
            .ok_or(format!(
                "line {line}: `{key}` = {v} is no value of the enum `{e}`"
            ))?;
        let i = self
            .b
            .enum_code(name)
            .ok_or(format!("line {line}: no enum value `{name}`"))?;
        Ok(Val::Ent(ENUM_KIND, i))
    }

    /// A parameter's read: a constant, or for `section.level.key` the player's level's constant.
    fn param_ex(&self, parts: &[String], line: u32) -> Result<Ex, String> {
        if parts.len() == 3 && parts[1] == "level" {
            let mut by_level: Vec<(String, Val)> = Vec::new();
            for lv in &self.b.levels {
                let k = [parts[0].clone(), lv.clone(), parts[2].clone()];
                by_level.push((lv.clone(), self.param_val(&k, line)?));
            }
            let key = parts.join(".");
            return Ok(Box::new(move |_, h| {
                let lv = h.level().ok_or_else(|| Fault {
                    line,
                    msg: format!("`{key}`: the player's level is not known"),
                })?;
                by_level
                    .iter()
                    .find(|x| x.0 == lv)
                    .map(|x| x.1.clone())
                    .ok_or_else(|| Fault {
                        line,
                        msg: format!("`{key}`: no value for the level `{lv}`"),
                    })
            }));
        }
        let v = self.param_val(parts, line)?;
        Ok(Box::new(move |_, _| Ok(v.clone())))
    }

    /// A parameter's constant (the binding's unit, the host's precision).
    fn param(&self, parts: &[String], line: u32) -> Result<i64, String> {
        let key = parts.join(".");
        let v = *self.params.get(&key).ok_or(format!(
            "line {line}: the parameter `{key}` is not in the data"
        ))?;
        let unit = self
            .b
            .param_unit(&key)
            .map_err(|e| format!("line {line}: {e}"))?;
        let dim = match &unit {
            Some(u) => self.b.dim_of(u).map_err(|e| format!("line {line}: {e}"))?,
            None => Dim::none(),
        };
        // A time parameter in another unit than seconds: to seconds first.
        let v = match unit.as_ref().and_then(|u| {
            if u.parts.len() == 1 {
                time_unit_s(&u.parts[0].0, self.b.step_ms)
            } else {
                None
            }
        }) {
            Some(s) => v * s,
            None => v,
        };
        Ok((self.t.precision)(&dim, v))
    }

    fn expr(&mut self, e: &Expr) -> Result<Ex, String> {
        if self.probing {
            return self.expr_probed(e);
        }
        self.expr_plain(e)
    }

    fn expr_plain(&mut self, e: &Expr) -> Result<Ex, String> {
        Ok(match e {
            Expr::Num { text, unit, line } => {
                let v: f64 = text.parse().map_err(|_| format!("line {line}: a number"))?;
                let n = match unit {
                    Some(u) => {
                        let d = self.b.dim_of(u).map_err(|e| format!("line {line}: {e}"))?;
                        let s = if u.parts.len() == 1 {
                            time_unit_s(&u.parts[0].0, self.b.step_ms)
                        } else {
                            None
                        };
                        (self.t.literal)(&d, v * s.unwrap_or(1.0))
                    }
                    None => (v * MILLI as f64).round() as i64,
                };
                Box::new(move |_, _| Ok(Val::Num(n)))
            }
            Expr::Path { parts, line, .. } => self.path(parts, *line)?,
            Expr::Call { name, args, line } => self.call(name, args, *line)?,
            Expr::Tier { e, .. } => self.expr(e)?,
            Expr::Neg { e, line } => {
                let x = self.expr(e)?;
                let line = *line;
                Box::new(move |fr, h| match x(fr, h)? {
                    Val::Num(n) => Ok(Val::Num(-n)),
                    _ => Err(Fault {
                        line,
                        msg: "`-` of no number".into(),
                    }),
                })
            }
            Expr::Not { e, line } => {
                let x = self.expr(e)?;
                let line = *line;
                let legacy = self.legacy;
                Box::new(move |fr, h| match x(fr, h)? {
                    Val::Bool(b) => Ok(Val::Bool(!b)),
                    // A condition with no value has none negated too (which `when`, `and` and `or` read as false).
                    Val::None if !legacy => Ok(Val::None),
                    _ => Err(Fault {
                        line,
                        msg: "`not` of no condition".into(),
                    }),
                })
            }
            // A filter: the elements of S for which C holds, in S's order; inside a query each element a step.
            Expr::Filter {
                var,
                set,
                cond,
                line,
            } => {
                let s = self.expr(set)?;
                let slot = self.slot(var);
                let c = self.expr(cond)?;
                let c = self.element(slot, probe::Truth::Cond, c);
                self.scope.pop();
                let (line, counted) = (*line, self.in_query > 0);
                Box::new(move |fr, h| {
                    let items = match s(fr, h)? {
                        Val::Set(items) => items,
                        Val::None => return Ok(Val::Set(Arc::new(Vec::new()))),
                        other => {
                            return Err(Fault {
                                line,
                                msg: format!("a filter over {other:?}, no set"),
                            })
                        }
                    };
                    if counted {
                        spend(h, items.len() as u64, line)?;
                    }
                    let mut out = Vec::new();
                    for x in items.iter() {
                        fr.slots[fr.base + slot] = x.clone();
                        if c(fr, h)? == Val::Bool(true) {
                            out.push(x.clone());
                        }
                    }
                    Ok(Val::Set(Arc::new(out)))
                })
            }
            Expr::Bin {
                op: op @ (BinOp::In | BinOp::NotIn),
                l,
                r,
                line,
            } => {
                // Membership in a set from the host (in ID order) or a set literal.
                let (a, b, neg, line) = (self.expr(l)?, self.expr(r)?, *op == BinOp::NotIn, *line);
                Box::new(move |fr, h| {
                    let x = a(fr, h)?;
                    let found = match b(fr, h)? {
                        Val::Set(s) => s.contains(&x),
                        Val::None => false,
                        other => {
                            return Err(Fault {
                                line,
                                msg: format!("`in` over {other:?}, no set"),
                            })
                        }
                    };
                    Ok(Val::Bool(found != neg))
                })
            }
            Expr::Set { items, .. } => {
                // Read in ID order, a duplicate counts once.
                let xs = items
                    .iter()
                    .map(|x| self.expr(x))
                    .collect::<Result<Vec<_>, _>>()?;
                Box::new(move |fr, h| {
                    let mut v = xs.iter().map(|x| x(fr, h)).collect::<Res<Vec<_>>>()?;
                    v.sort();
                    v.dedup();
                    Ok(Val::Set(Arc::new(v)))
                })
            }
            Expr::GroupOf { line, .. } => {
                return fault(
                    *line,
                    "`group of` belongs to a goal's allocation: it has no compiled form in an expression",
                )
            }
            Expr::Bin { op, l, r, line } => self.binary(*op, l, r, *line)?,
            Expr::Quant {
                all,
                var,
                set,
                cond,
                line,
            } => self.quantifier(*all, var, set, cond, *line)?,
            Expr::Agg {
                op,
                var,
                set,
                of,
                line,
            } => self.aggregate(*op, var, set, of.as_deref(), *line)?,
            Expr::Cond { arms, .. } => self.conditional(arms)?,
            Expr::Tuple { items, .. } => {
                let xs = items
                    .iter()
                    .map(|x| self.expr(x))
                    .collect::<Result<Vec<_>, _>>()?;
                Box::new(move |fr, h| {
                    Ok(Val::Tuple(
                        xs.iter().map(|x| x(fr, h)).collect::<Res<Vec<_>>>()?,
                    ))
                })
            }
            Expr::Field { obj, field, line } => {
                let kind = self.kind_of(obj);
                let o = self.expr(obj)?;
                let id = self.field_id(kind.as_deref(), field, *line)?;
                let line = *line;
                Box::new(move |fr, h| {
                    let v = o(fr, h)?;
                    h.field(&v, id).map_err(|msg| Fault { line, msg })
                })
            }
            // (`first(S within ..)` and `first(S where ..)`: a memory read of a log, which has no compiled form.)
            Expr::Special { kw, line, .. } if kw == "first" => {
                return fault(*line, "`first` reads a memory log the form declares (a name in scope)");
            }
            Expr::Special { kw, parts, line } if kw == "draw" || kw == "draw once" => {
                self.draw(kw == "draw once", parts, *line)?
            }
            // `since(F(args))`: the time since the newest mark of a fact started (Host::fact_since).
            Expr::Special { kw, parts, line } if kw == "since" && parts.len() == 1 => {
                self.since(parts, *line)?
            }
            // The task reads: a read of a loop per element's instances by the loop's name (`Host::task`); a tactic name
            // or an outcome word is a one-part path in its part.
            Expr::Special { kw, parts, line } if TaskWord::of(kw).is_some() => {
                self.task_read(kw, parts, *line)?
            }
            Expr::Special { kw, line, .. } => {
                return fault(*line, format!("`{kw}` has no compiled form in this place"))
            }
        })
    }

    /// A two-sided operator: and, or, arithmetic and set union and difference, the comparisons.
    fn binary(&mut self, op: BinOp, l: &Expr, r: &Expr, line: u32) -> Result<Ex, String> {
        // (With a metric on one side `none` compares false.)
        let none_false = self.is_metric_expr(l) || self.is_metric_expr(r);
        // `=` and `!=` compare a missing value (`argmin` over an empty set, a binding query that answers none)
        // as a value; with a metric on one side they do so only inside a text query. An ordering (`<`, `<=`,
        // `>`, `>=`) with a missing value and no metric side faults.
        let none_eq = matches!(op, BinOp::Eq | BinOp::Ne);
        let in_query = self.in_query > 0;
        let (mut a, mut b) = (self.expr(l)?, self.expr(r)?);
        // (Under a probe: which side a node of a comparison or a sum is, a literal side having none.)
        if self.probing && !matches!(op, BinOp::And | BinOp::Or) {
            a = probe::marked("l", a);
            b = probe::marked("r", b);
        }
        Ok(match op {
            BinOp::And => Box::new(move |fr, h| {
                Ok(Val::Bool(
                    a(fr, h)? == Val::Bool(true) && b(fr, h)? == Val::Bool(true),
                ))
            }),
            BinOp::Or => Box::new(move |fr, h| {
                Ok(Val::Bool(
                    a(fr, h)? == Val::Bool(true) || b(fr, h)? == Val::Bool(true),
                ))
            }),
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                Box::new(move |fr, h| match (a(fr, h)?, b(fr, h)?) {
                    (Val::Num(x), Val::Num(y)) => Ok(Val::Num(arith(op, x, y, line)?)),
                    // (a set's union, in ID order, each once, and its difference, in the left set's order.)
                    (Val::Set(x), Val::Set(y)) if op == BinOp::Add => {
                        let mut v: Vec<Val> = x.iter().chain(y.iter()).cloned().collect();
                        v.sort();
                        v.dedup();
                        Ok(Val::Set(Arc::new(v)))
                    }
                    (Val::Set(x), Val::Set(y)) if op == BinOp::Sub => Ok(Val::Set(Arc::new(
                        x.iter().filter(|e| !y.contains(e)).cloned().collect(),
                    ))),
                    (Val::Set(x), Val::None) if matches!(op, BinOp::Add | BinOp::Sub) => {
                        Ok(Val::Set(x))
                    }
                    (Val::None, Val::Set(y)) if op == BinOp::Add => Ok(Val::Set(y)),
                    // A formula with a metric's `none` input is `none`.
                    (Val::None, _) | (_, Val::None) if none_false => Ok(Val::None),
                    (x, y) => Err(Fault {
                        line,
                        msg: format!("`{}` of {x:?} and {y:?}", op.text()),
                    }),
                })
            }
            _ => Box::new(move |fr, h| {
                let (x, y) = (a(fr, h)?, b(fr, h)?);
                if matches!(x, Val::None) || matches!(y, Val::None) {
                    if none_eq && (in_query || !none_false) {
                        return Ok(Val::Bool((x == y) == (op == BinOp::Eq)));
                    }
                    if none_false {
                        return Ok(Val::Bool(false));
                    }
                    return Err(Fault {
                        line,
                        msg: format!("`{}` with no value", op.text()),
                    });
                }
                let o = x.cmp(&y);
                Ok(Val::Bool(match op {
                    BinOp::Lt => o.is_lt(),
                    BinOp::Le => o.is_le(),
                    BinOp::Eq => o.is_eq(),
                    BinOp::Ne => o.is_ne(),
                    BinOp::Ge => o.is_ge(),
                    _ => o.is_gt(),
                }))
            }),
        })
    }

    /// `all` and `some` over a set.
    fn quantifier(
        &mut self,
        all: bool,
        var: &str,
        set: &Expr,
        cond: &Expr,
        line: u32,
    ) -> Result<Ex, String> {
        let s = self.expr(set)?;
        let slot = self.slot(var);
        let c = self.expr(cond)?;
        let c = self.element(slot, probe::Truth::Cond, c);
        self.scope.pop();
        let counted = self.in_query > 0;
        let legacy = self.legacy;
        Ok(Box::new(move |fr, h| {
            // (A set with no value is the empty set: `some` is false, `all` true.)
            let items = match s(fr, h)? {
                Val::Set(items) => items,
                Val::None if !legacy => return Ok(Val::Bool(all)),
                _ => {
                    return Err(Fault {
                        line,
                        msg: "a quantifier over no set".into(),
                    })
                }
            };
            for x in items.iter() {
                if counted {
                    spend(h, 1, line)?;
                }
                fr.slots[fr.base + slot] = x.clone();
                let ok = c(fr, h)? == Val::Bool(true);
                if ok != all {
                    return Ok(Val::Bool(!all));
                }
            }
            Ok(Val::Bool(all))
        }))
    }

    /// Sums, counts, means and the choices (max, min, argmax, argmin) over a set.
    fn aggregate(
        &mut self,
        op: AggOp,
        var: &str,
        set: &Expr,
        of: Option<&Expr>,
        line: u32,
    ) -> Result<Ex, String> {
        let s = self.expr(set)?;
        let slot = self.slot(var);
        let o = match of {
            Some(x) => {
                let o = self.expr(x)?;
                Some(self.element(slot, probe::Truth::Value, o))
            }
            None => None,
        };
        self.scope.pop();
        let counted = self.in_query > 0;
        let legacy = self.legacy;
        Ok(Box::new(move |fr, h| {
            let items = match s(fr, h)? {
                Val::Set(items) => items,
                Val::None => Arc::new(Vec::new()),
                _ => {
                    return Err(Fault {
                        line,
                        msg: "an aggregate over no set".into(),
                    })
                }
            };
            let mut best: Option<(Val, Val)> = None;
            let mut sum = 0i64;
            // (A count needs no element's value: its steps are the set's size at once.)
            if counted && (op == AggOp::Count && o.is_none()) {
                spend(h, items.len() as u64, line)?;
            }
            for x in items.iter() {
                if op == AggOp::Count && o.is_none() {
                    break;
                }
                if counted {
                    spend(h, 1, line)?;
                }
                fr.slots[fr.base + slot] = x.clone();
                let k = match &o {
                    Some(o) => o(fr, h)?,
                    None => x.clone(),
                };
                // (An element whose key has no value never wins a maximum or a minimum.)
                if k == Val::None
                    && !legacy
                    && matches!(op, AggOp::Max | AggOp::Argmax | AggOp::Min | AggOp::Argmin)
                {
                    continue;
                }
                match op {
                    AggOp::Sum | AggOp::Mean => {
                        sum = arith(
                            BinOp::Add,
                            sum,
                            k.num().ok_or(Fault {
                                line,
                                msg: format!("a {} of no number", op.name()),
                            })?,
                            line,
                        )?
                    }
                    AggOp::Count => {}
                    AggOp::Max | AggOp::Argmax => {
                        if best.as_ref().is_none_or(|b| k > b.0) {
                            best = Some((k, x.clone()));
                        }
                    }
                    AggOp::Min | AggOp::Argmin => {
                        if best.as_ref().is_none_or(|b| k < b.0) {
                            best = Some((k, x.clone()));
                        }
                    }
                }
            }
            Ok(match op {
                AggOp::Sum => Val::Num(sum),
                // (The mean in the values' own fixed point, toward zero; `none` over an empty set.)
                AggOp::Mean if items.is_empty() => Val::None,
                AggOp::Mean => Val::Num(sum / items.len() as i64),
                AggOp::Count => Val::Num(items.len() as i64 * MILLI),
                AggOp::Max | AggOp::Min => best.map_or(Val::None, |b| b.0),
                AggOp::Argmax | AggOp::Argmin => best.map_or(Val::None, |b| b.1),
            })
        }))
    }

    /// `if`: the first arm whose condition holds.
    fn conditional(&mut self, arms: &[(Expr, Option<Expr>)]) -> Result<Ex, String> {
        let mut cs: Vec<(Ex, Option<Ex>)> = Vec::new();
        for (n, (v, c)) in arms.iter().enumerate() {
            let mut v = self.expr(v)?;
            let mut c = match c {
                Some(c) => Some(self.expr(c)?),
                None => None,
            };
            if self.probing {
                let n = n as u32 + 1;
                v = probe::arm_then(n, c.is_none(), v);
                c = c.map(|c| probe::arm_if(n, c));
            }
            cs.push((v, c));
        }
        Ok(Box::new(move |fr, h| {
            for (v, c) in &cs {
                match c {
                    None => return v(fr, h),
                    Some(c) if c(fr, h)? == Val::Bool(true) => return v(fr, h),
                    _ => {}
                }
            }
            Ok(Val::None)
        }))
    }

    /// `since(F(args))`: the time since the newest mark of a fact started.
    fn since(&mut self, parts: &[Expr], line: u32) -> Result<Ex, String> {
        let (name, args): (&str, &[Arg]) = match &parts[0] {
            Expr::Call { name, args, .. } => (name.as_str(), args.as_slice()),
            Expr::Path { parts: p, .. } if p.len() == 1 => (p[0].as_str(), &[]),
            _ => return fault(line, "`since` reads a fact: since(F(args))"),
        };
        let Some(&(_, id)) = self.t.facts.iter().find(|f| f.0 == name) else {
            return fault(
                line,
                format!("`since({name}...)`: `{name}` is no fact of the binding's executor"),
            );
        };
        let xs = args
            .iter()
            .map(|a| self.expr(&a.e))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Box::new(move |fr, h| {
            with_args(&xs, fr, h, |a| h.fact_since(id, a))?.map_err(|msg| Fault { line, msg })
        }))
    }

    /// The task reads: a loop per element's instances, read by the loop's name (`Host::task`).
    fn task_read(&mut self, kw: &str, parts: &[Expr], line: u32) -> Result<Ex, String> {
        fn path1(e: &Expr, kw: &str, line: u32) -> Result<String, String> {
            match e.name() {
                Some(w) => Ok(w.to_string()),
                None => fault(line, format!("`{kw}` names a tactic by its name")),
            }
        }
        let w = TaskWord::of(kw).expect("a task read");
        let (read, loop_name, key): (TaskRead, String, Option<Ex>) =
            if kw == "started_s" && parts.is_empty() {
                (TaskRead::Age, String::new(), None)
            } else {
                if !w.args.contains(&parts.len()) {
                    return fault(line, w.arity());
                }
                let read = match kw {
                    "live" => TaskRead::Live,
                    "live_keys" => TaskRead::LiveKeys,
                    "ended_as" => {
                        let outcome = match &parts[2] {
                            Expr::Path { parts: p, .. } if p.len() == 1 => match p[0].as_str() {
                                "done" => Some(Outcome::Done),
                                "failed" => Some(Outcome::Failed),
                                "timeout" => Some(Outcome::Timeout),
                                "parent" => Some(Outcome::Parent),
                                "freed" => Some(Outcome::Freed),
                                _ => None,
                            },
                            _ => None,
                        };
                        let Some(outcome) = outcome else {
                            return fault(
                            line,
                            "`ended_as` names an outcome: done, failed, timeout, parent or freed",
                        );
                        };
                        TaskRead::EndedAs(outcome)
                    }
                    "ended_s" => TaskRead::EndedS,
                    "started_s" => TaskRead::StartedS,
                    "last_started_s" => TaskRead::LastStartedS,
                    "task_of" => TaskRead::TaskOf,
                    // `key_of(J, T)`: as `instance_of`, the task its argument
                    "key_of" => TaskRead::KeyOf,
                    // `task_left_s(U, T)`: as `key_of`, the unit its argument
                    "task_left_s" => TaskRead::LeftS,
                    _ => TaskRead::InstanceOf,
                };
                let name = path1(&parts[w.tactic_at], kw, line)?;
                let key = parts.get(1 - w.tactic_at).map(|e| self.expr(e));
                (read, name, key.transpose()?)
            };
        Ok(Box::new(move |fr, h| {
            let kv = match &key {
                Some(e) => Some(e(fr, h)?),
                None => None,
            };
            h.task(read, &loop_name, kv.as_ref())
                .map_err(|msg| Fault { line, msg })
        }))
    }

    fn kind_of(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Path { parts, .. } if parts.len() == 1 => self
                .lookup(&parts[0])
                .and_then(|s| self.kinds.get(&s).cloned()),
            _ => None,
        }
    }

    fn field_id(&self, kind: Option<&str>, field: &str, line: u32) -> Result<u16, String> {
        self.t
            .fields
            .iter()
            .find(|(k, f, _)| *f == field && kind.is_none_or(|kk| kk == *k))
            .map(|x| x.2)
            .ok_or(format!(
                "line {line}: the field `{field}` is not implemented by the binding's executor"
            ))
    }

    fn path(&mut self, parts: &[String], line: u32) -> Result<Ex, String> {
        let first = &parts[0];
        if let Some(slot) = self.lookup(first) {
            let mut kind = self.kinds.get(&slot).cloned();
            let mut ex: Ex = Box::new(move |fr, _| Ok(fr.slots[fr.base + slot].clone()));
            for f in &parts[1..] {
                let id = self.field_id(kind.as_deref(), f, line)?;
                let inner = ex;
                ex = Box::new(move |fr, h| {
                    let v = inner(fr, h)?;
                    h.field(&v, id).map_err(|msg| Fault { line, msg })
                });
                kind = self
                    .b
                    .kinds
                    .get(kind.as_deref().unwrap_or(""))
                    .and_then(|k| k.fields.get(f))
                    .cloned();
            }
            return Ok(ex);
        }
        // A row (`T.r`) or a band named as a value.
        if let Some(v) = self.tables_value(parts) {
            return Ok(Box::new(move |_, _| Ok(v.clone())));
        }
        if parts.len() >= 2 {
            return self.param_ex(parts, line);
        }
        if let Some(d) = self.define(first) {
            // (a parameterless text query, cached for the think or the frame.)
            if d.params.is_empty() && d.query && self.lookup(first).is_none() {
                return self.query_call(first, &d, Vec::new(), line);
            }
            if d.params.is_empty() {
                // A define without parameters is pure and reads nothing local: its value is computed once per evaluation
                // (a frame: one goal's instances, one reaction or rule firing, one host call of a define and its reuses
                // within a think, a mask over every region) and kept in two slots of the frame.
                let body = self.placed_body(first, &d, line)?;
                // (The two slots are this call site's in the reading frame: a shared body's region is not.)
                let (done, value) = (self.slots, self.slots + 1);
                self.slots += 2;
                let dname: Arc<str> = first.as_str().into();
                return Ok(Box::new(move |fr, h| {
                    let (done, value) = (fr.base + done, fr.base + value);
                    if fr.slots[done] == Val::Bool(true) {
                        return Ok(fr.slots[value].clone());
                    }
                    // The decision-input log (inputs.rs): the define where it is computed.
                    let v = match h.inputs() {
                        None => body.run(fr, h)?,
                        Some(l) => {
                            let at = l.open(InputKind::Define, &dname, &[]);
                            let v = l.inside(|| body.run(fr, h));
                            l.close(at, v.as_ref().ok());
                            v?
                        }
                    };
                    fr.slots[value] = v.clone();
                    fr.slots[done] = Val::Bool(true);
                    Ok(v)
                }));
            }
        }
        let tier = |t: i64| -> Ex { Box::new(move |_, _| Ok(Val::Ent(TIER_KIND, t))) };
        match first.as_str() {
            // (no value, as a text query compares with it.)
            "none" if !self.t.queries.iter().any(|q| q.0 == "none") => {
                return Ok(Box::new(|_, _| Ok(Val::None)))
            }
            "seen" => return Ok(tier(0)),
            "remembered" => return Ok(tier(1)),
            "believed" => return Ok(tier(2)),
            _ => {}
        }
        if let Some(&(qname, id)) = self.t.queries.iter().find(|q| q.0 == first) {
            let qname: Arc<str> = qname.into();
            return Ok(Box::new(move |_, h| {
                let v = h.query(id, &[]);
                if let Some(l) = h.inputs() {
                    l.note(InputKind::Binding, &qname, &[], v.as_ref().ok());
                }
                v.map_err(|msg| Fault { line, msg })
            }));
        }
        if let Some(k) = self.t.kind("player") {
            if first == "self" {
                return Ok(Box::new(move |_, _| Ok(Val::Ent(k, -1))));
            }
            // The opponents as one side of a metric (`force(s, opponent, remembered)`).
            if first == "opponent" {
                return Ok(Box::new(move |_, _| Ok(Val::Ent(k, -2))));
            }
        }
        // An enum value of the binding (`list(P, items: nothing)`): its code (see `enum_code`).
        if let Some(i) = self.b.enum_code(first) {
            let v = Val::Ent(ENUM_KIND, i);
            return Ok(Box::new(move |_, _| Ok(v.clone())));
        }
        // A special ability of the binding named as a value (`ready(S, blast)`, `charges(S,
        // blast)`, `use(S, blast, at: T)`): its index among the abilities in name order.
        if let Some(i) = self.b.abilities.keys().position(|a| a == first) {
            let v = Val::Ent(ABILITY_KIND, i as i64);
            return Ok(Box::new(move |_, _| Ok(v.clone())));
        }
        // A kind of the binding named as a value (a unit or structure type): the host's value for it.
        if self.b.kinds.contains_key(first.as_str()) {
            let name = first.clone();
            return Ok(Box::new(move |_, h| {
                h.kind_value(&name).map_err(|msg| Fault { line, msg })
            }));
        }
        fault(
            line,
            format!(
                "`{first}` is not executable (not bound, and no query of the binding's executor)"
            ),
        )
    }

    /// A define the text may read: the binding's, else the library's.
    fn define(&self, name: &str) -> Option<DefineDecl> {
        self.b
            .defines
            .get(name)
            .or_else(|| {
                if self.b.queries.contains_key(name) {
                    None
                } else {
                    super::check::library().get(name)
                }
            })
            .cloned()
    }

    /// A define's body, lowered inline (a define is pure, so evaluating it at each read decides the same as a per-think
    /// cache would; the checker refuses cycles). It sees only its own parameters (fresh slots of the frame), never
    /// the reading form's local names. Returns the parameter slots and the body.
    fn define_body(
        &mut self,
        name: &str,
        d: &DefineDecl,
        line: u32,
    ) -> Result<(Vec<usize>, Ex), String> {
        if self.depth > 32 {
            return fault(line, format!("the define `{name}` nests too deep"));
        }
        self.max_depth = self.max_depth.max(self.depth);
        let scope = std::mem::take(&mut self.scope);
        let funcs = std::mem::take(&mut self.funcs);
        // (Its draws are the define's own sites, whichever form reads it.)
        let site = std::mem::replace(&mut self.site, (name.to_string(), 0));
        let slots: Vec<usize> = d.params.iter().map(|p| self.slot(&p.0)).collect();
        for (s, p) in slots.iter().zip(&d.params) {
            self.kinds.insert(*s, p.1.clone());
        }
        self.depth += 1;
        let body = self.expr(&d.e);
        self.depth -= 1;
        self.scope = scope;
        self.funcs = funcs;
        self.site = site;
        Ok((slots, body?))
    }

    fn call(&mut self, name: &str, args: &[Arg], line: u32) -> Result<Ex, String> {
        // Situations, metric reads and their parts, the record's reads (`assess.rs`).
        if let Some(x) = self.assess_call(name, args, line) {
            return x;
        }
        // `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)` (`tables.rs`).
        if let Some(x) = self.tables_call(name, args, line) {
            return x;
        }
        let xs = args
            .iter()
            .map(|a| self.expr(&a.e))
            .collect::<Result<Vec<_>, _>>()?;
        if !self.funcs.contains_key(name) && self.lookup(name).is_none() {
            if let Some(d) = self.define(name) {
                if d.query {
                    return self.query_call(name, &d, xs, line);
                }
                // The arguments go into the define's parameter slots, then its body runs.
                let body = self.placed_body(name, &d, line)?;
                if body.params().len() != xs.len() {
                    return fault(
                        line,
                        format!(
                            "the define `{name}` takes {} arguments",
                            body.params().len()
                        ),
                    );
                }
                let dname: Arc<str> = name.into();
                // (Each call site's body has slots of its own (inline: its own lowering's; shared: its region), which no
                // argument reads: an argument goes into its slot as soon as it is computed.)
                return Ok(Box::new(move |fr, h| {
                    for (s, x) in body.params().iter().zip(&xs) {
                        let v = x(fr, h)?;
                        let at = body.enter(fr);
                        fr.slots[at + *s] = v;
                    }
                    // The decision-input log (inputs.rs): the define with its arguments, its body one level deeper.
                    match h.inputs() {
                        None => body.run(fr, h),
                        Some(l) => {
                            let at = body.enter(fr);
                            let args: Vec<Val> = body
                                .params()
                                .iter()
                                .map(|s| fr.slots[at + *s].clone())
                                .collect();
                            let at = l.open(InputKind::Define, &dname, &args);
                            let v = l.inside(|| body.run(fr, h));
                            l.close(at, v.as_ref().ok());
                            v
                        }
                    }
                }));
            }
        }
        if let Some((slots, body)) = self.funcs.get(name).cloned() {
            if slots.len() != xs.len() {
                return fault(line, format!("`{name}` takes {} arguments", slots.len()));
            }
            return Ok(Box::new(move |fr, h| {
                for (s, x) in slots.iter().zip(&xs) {
                    let v = x(fr, h)?;
                    fr.slots[fr.base + *s] = v;
                }
                body(fr, h)
            }));
        }
        match name {
            "min" | "max" if !xs.is_empty() => {
                let max = name == "max";
                let legacy = self.legacy;
                return Ok(Box::new(move |fr, h| {
                    // (An argument with no value never wins; all of them none: none.)
                    let mut best: Option<Val> = None;
                    for x in &xs {
                        let v = x(fr, h)?;
                        if v == Val::None && !legacy {
                            continue;
                        }
                        if best
                            .as_ref()
                            .is_none_or(|b| if max { v > *b } else { v < *b })
                        {
                            best = Some(v);
                        }
                    }
                    Ok(best.unwrap_or(Val::None))
                }));
            }
            // The math functions: `sqrt(x)`, `pow(x, y)`, `exp(x)`, `log(x)` (natural), in the numbers' fixed point,
            // rounded to the nearest thousandth; a binding's own query of the name goes first.
            "sqrt" | "pow" | "exp" | "log"
                if xs.len() == if name == "pow" { 2 } else { 1 }
                    && !self.t.queries.iter().any(|q| q.0 == name) =>
            {
                let op: &'static str = match name {
                    "sqrt" => "sqrt",
                    "pow" => "pow",
                    "exp" => "exp",
                    _ => "log",
                };
                return Ok(Box::new(move |fr, h| {
                    let mut ns = [0i64; 2];
                    for (i, x) in xs.iter().enumerate() {
                        ns[i] = x(fr, h)?.num().ok_or(Fault {
                            line,
                            msg: format!("`{op}` of no number"),
                        })?;
                    }
                    math(op, ns[0], ns[1])
                        .map(Val::Num)
                        .map_err(|msg| Fault { line, msg })
                }));
            }
            "abs" if xs.len() == 1 => {
                return Ok(Box::new(move |fr, h| match xs[0](fr, h)? {
                    Val::Num(n) => Ok(Val::Num(n.abs())),
                    _ => Err(Fault {
                        line,
                        msg: "`abs` of no number".into(),
                    }),
                }))
            }
            // A set's first element (`none` when empty), the time now.
            "first" if xs.len() == 1 && !self.t.queries.iter().any(|q| q.0 == "first") => {
                return Ok(Box::new(move |fr, h| {
                    let v = xs[0](fr, h)?;
                    first_of(&v, line)
                }))
            }
            "now" if xs.is_empty() && !self.t.queries.iter().any(|q| q.0 == "now") => {
                return Ok(Box::new(|_, h| Ok(Val::Num(h.now() * MILLI))))
            }
            "count" if xs.len() == 1 && !self.t.queries.iter().any(|q| q.0 == "count") => {
                let legacy = self.legacy;
                return Ok(Box::new(move |fr, h| match xs[0](fr, h)? {
                    Val::Set(s) => Ok(Val::Num(s.len() as i64 * MILLI)),
                    // (A set with no value is the empty set.)
                    Val::None if !legacy => Ok(Val::Num(0)),
                    _ => Err(Fault {
                        line,
                        msg: "`count` of no set".into(),
                    }),
                }));
            }
            _ => {}
        }
        // The decision-input log (inputs.rs): a binding's query (the form's own reads only) and a fact, with their
        // arguments and values.
        if let Some(&(qname, id)) = self.t.queries.iter().find(|q| q.0 == name) {
            // A query with a signature gets its arguments in the signature's order (the checker's slots).
            let xs = match self.b.queries.get(name).and_then(|q| q.args.as_ref()) {
                Some(sig) if !self.legacy => by_signature(sig, args, xs),
                _ => xs,
            };
            let qname: Arc<str> = qname.into();
            return Ok(Box::new(move |fr, h| {
                with_args(&xs, fr, h, |a| {
                    let v = h.query(id, a);
                    if let Some(l) = h.inputs() {
                        l.note(InputKind::Binding, &qname, a, v.as_ref().ok());
                    }
                    v
                })?
                .map_err(|msg| Fault { line, msg })
            }));
        }
        if let Some(&(fname, id)) = self.t.facts.iter().find(|q| q.0 == name) {
            let fname: Arc<str> = fname.into();
            return Ok(Box::new(move |fr, h| {
                with_args(&xs, fr, h, |a| {
                    let v = h.fact(id, a);
                    if let Some(l) = h.inputs() {
                        l.note(InputKind::Fact, &fname, a, v.as_ref().ok());
                    }
                    v
                })?
                .map_err(|msg| Fault { line, msg })
            }));
        }
        fault(
            line,
            format!("`{name}` is not executable (no query or fact of the binding's executor)"),
        )
    }

    /// A `do`'s action with its repetition and guard: the `for` name is a slot the action and its guard see.
    fn act(&mut self, a: &Guarded) -> Result<GAct, String> {
        let line = a.action.line();
        let each = match &a.each {
            Some((var, set)) => {
                let s = self.expr(set)?;
                Some((self.slot(var), s))
            }
            None => None,
        };
        let guard = match &a.guard {
            None => None,
            Some(None) => Some(None),
            Some(Some(c)) => Some(Some(self.expr(c)?)),
        };
        let act = self.act_only(&a.action);
        if each.is_some() {
            self.scope.pop();
        }
        // (Under a probe: the set and the guard are parts of the action's part.)
        let (mut each, mut guard, mut probe) = (each, guard, None);
        if self.probing {
            each = each.map(|(slot, s)| (slot, self.form_part("set", line, s)));
            guard = guard.map(|g| g.map(|c| self.form_part("if", line, c)));
            probe = Some(probe::Meta::part(&format!("do line {line}"), line));
        }
        Ok(GAct {
            act: act?,
            each,
            guard,
            line,
            probe,
        })
    }

    fn act_only(&mut self, a: &Action) -> Result<CAct, String> {
        match a {
            Action::Mark {
                fact,
                args,
                end: MarkEnd::For(d),
                value: None,
                believed: false,
                confidence: None,
                line,
            } => {
                let id = self
                    .t
                    .facts
                    .iter()
                    .find(|f| f.0 == fact)
                    .map(|f| f.1)
                    .ok_or(format!(
                    "line {line}: the fact `{fact}` is not implemented by the binding's executor"
                ))?;
                let args = args
                    .iter()
                    .map(|x| self.expr(&x.e))
                    .collect::<Result<Vec<_>, _>>()?;
                let dur = self.expr(d)?;
                Ok(CAct::Mark {
                    fact: id,
                    name: fact.clone(),
                    args,
                    dur,
                })
            }
            Action::Call { name, args, line } => {
                let id = self
                    .t
                    .actions
                    .iter()
                    .find(|f| f.0 == name)
                    .map(|f| f.1)
                    .ok_or(format!(
                    "line {line}: the action `{name}` is not implemented by the binding's executor"
                ))?;
                let args = args
                    .iter()
                    .map(|x| Ok((x.label.clone(), self.expr(&x.e)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(CAct::Call {
                    action: id,
                    name: name.clone(),
                    args,
                })
            }
            Action::Choose {
                from: Some(t),
                default,
                ..
            } => self.choose_from(t, default),
            Action::Queue {
                op,
                item,
                n,
                at,
                prio,
                ..
            } => {
                let at = self.expr(at)?;
                let item = match item {
                    Some(i) => Some(self.expr(i)?),
                    None => None,
                };
                let n = match n {
                    Some(n) => Some(self.expr(n)?),
                    None => None,
                };
                Ok(CAct::Queue {
                    op: *op,
                    at,
                    item,
                    n,
                    prio: *prio,
                })
            }
            Action::Start {
                tactic, key, anew, ..
            } => {
                let key = self.expr(key)?;
                Ok(CAct::Start {
                    tactic: tactic.clone(),
                    key,
                    anew: *anew,
                })
            }
            other => fault(other.line(), "this action has no compiled form"),
        }
    }

    fn defs(&mut self, defs: &[Def]) -> Result<Vec<(usize, Ex)>, String> {
        let mut out = Vec::new();
        for d in defs {
            if d.params.is_empty() {
                let e = self.expr(&d.e)?;
                let situation = self.is_situation_expr(&d.e);
                let s = self.slot(&d.name);
                // (A name bound to a situation reads metrics of it.)
                if situation {
                    self.kinds.insert(s, "situation".into());
                }
                out.push((s, e));
            } else {
                let mark = self.scope.len();
                let slots: Vec<usize> = d.params.iter().map(|p| self.slot(p)).collect();
                let body = self.expr(&d.e)?;
                self.scope.truncate(mark);
                self.funcs.insert(d.name.clone(), (slots, Arc::new(body)));
            }
        }
        Ok(out)
    }
}

/// Lowers a checked reaction (see the module comment); `Err`: why it is not executable.
pub fn reaction(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Reaction, String> {
    let (ev, args, at) = f.event.as_ref().ok_or("no event")?;
    let sig = t.events.iter().find(|e| e.0 == ev).ok_or(format!(
        "line {}: the event `{ev}` is not implemented by the binding's executor",
        f.line
    ))?;
    let mut c = Comp::new(b, t, params).named(&f.name);
    let mut arg_slots = Vec::new();
    for (i, a) in args.iter().enumerate() {
        let Expr::Path { parts, .. } = &a.e else {
            return fault(f.line, "an event's argument must be a name");
        };
        let s = c.slot(&parts[0]);
        if let Some(k) = sig.1.get(i) {
            c.kinds.insert(s, k.to_string());
        }
        arg_slots.push(s);
    }
    let at_slot = match at {
        Some(Expr::Path { parts, .. }) if parts.len() == 1 => {
            let s = c.slot(&parts[0]);
            if let Some(k) = sig.2 {
                c.kinds.insert(s, k.to_string());
            }
            Some(s)
        }
        Some(_) => return fault(f.line, "a reaction's `at` must name its place"),
        None => None,
    };
    let mut when = None;
    let mut acts = Do::none();
    for cl in &f.clauses {
        match &cl.c {
            C::When(e) => when = Some(c.expr(e)?),
            C::Do(a) => acts = Do::lower(&mut c, a, cl.line)?,
            C::Priority(_)
            | C::Within(_)
            | C::Claims(_)
            | C::Covers(_)
            | C::Owns { .. }
            | C::TierDefault(_)
            | C::Scope(_) => {}
            _ => return fault(cl.line, "this clause of a reaction has no compiled form"),
        }
    }
    acts.lower_unit_claims(&mut c, f)?;
    Ok(Reaction {
        event: ev.clone(),
        priority: f.priority().unwrap_or(4),
        line: f.line,
        slots: c.slots,
        arg_slots,
        at_slot,
        when,
        acts,
    })
}

/// Lowers a checked rule (see the module comment); `Err`: why it is not executable. Its holds, claims and order clauses
/// are the runtime's.
pub fn rule(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Rule, String> {
    rule_in(f, b, t, params, &[])
}

/// The loop a form places itself in (`in L`), if it says.
pub fn in_loop(f: &Form) -> Option<String> {
    f.find(|c| {
        if let C::In(l) = c {
            Some(l.clone())
        } else {
            None
        }
    })
}

/// The slots of the `in L` loop's parameters, reserved first in the form's frame, with their kinds (as
/// `assess::func` reserves a loop's own).
fn reserve_loop_params(c: &mut Comp, loop_params: &[(String, String)]) -> Vec<usize> {
    let ps: Vec<usize> = loop_params.iter().map(|p| c.slot(&p.0)).collect();
    for (s, p) in ps.iter().zip(loop_params) {
        c.kinds.insert(*s, p.1.clone());
    }
    ps
}

/// A rule's or a goal's `where`: each definition's slot, its value and whether it is computed before `when` (which
/// reads it), and the definitions' names with their slots.
#[allow(clippy::type_complexity)]
fn lower_where(
    c: &mut Comp,
    f: &Form,
    each: &[usize],
) -> Result<(Vec<(usize, Ex, bool)>, Vec<(String, usize)>), String> {
    let mut defs = Vec::new();
    let mut names = Vec::new();
    let needed = read_by_when(f);
    for cl in &f.clauses {
        if let C::Where(d) = &cl.c {
            let ds = c.defs(d)?;
            for (slot, _) in &ds {
                let n = c
                    .scope
                    .iter()
                    .find(|v| v.1 == *slot)
                    .map(|v| v.0.clone())
                    .unwrap_or_default();
                names.push((n, *slot));
            }
            for ((s, e), n) in ds.into_iter().zip(plain_defs(d)) {
                let label = format!("where {n}");
                let e = c.each_part(&label, cl.line, each.to_vec(), probe::Truth::Def, e);
                defs.push((s, e, needed.contains(n) || c.legacy));
            }
        }
    }
    Ok((defs, names))
}

/// `rule` for a form placed `in L`: `loop_params` are L's typed parameters (name, kind), which the form's clauses
/// read by name (the host passes their values to `Rule::fire_in`).
pub fn rule_in(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    loop_params: &[(String, String)],
) -> Result<Rule, String> {
    let mut c = Comp::new(b, t, params).named(&f.name);
    let loop_slots = reserve_loop_params(&mut c, loop_params);
    let enabled = lower_enabled(&mut c, f)?;
    // `each` on a rule: its binders first (the `where`, `when` and `do` read their names).
    let (binds, names) = lower_each(&mut c, f)?;
    let each: Vec<usize> = binds.iter().map(|b| b.slot).collect();
    let (defs, _) = lower_where(&mut c, f, &each)?;
    let mut when = None;
    let mut acts = Do::none();
    let mut has_do = false;
    for cl in &f.clauses {
        match &cl.c {
            C::When(e) => {
                let w = c.expr(e)?;
                when = Some(c.each_part("when", cl.line, each.clone(), probe::Truth::Cond, w));
            }
            C::Do(a) => {
                acts = Do::lower(&mut c, a, cl.line)?;
                has_do = true;
            }
            C::Where(_)
            | C::Each(_)
            | C::Enabled(_)
            | C::Scope(_)
            | C::Priority(_)
            | C::Claims(_)
            | C::Covers(_)
            | C::Owns { .. }
            | C::TierDefault(_)
            | C::Hold(_)
            | C::In(_) => {}
            // (The runtime reads the parts: `critical_parts`.)
            C::Critical(_, None) => {}
            C::Takes { .. } => {}
            _ => return fault(cl.line, "this clause of a rule has no compiled form"),
        }
    }
    if !has_do {
        return fault(
            f.line,
            "a rule runs only with a `do` (a `sequence` has no compiled form)",
        );
    }
    acts.lower_unit_claims(&mut c, f)?;
    let takes = tables::takes(f, b, t, params, true)?;
    let scope = f
        .find(|c| {
            if let C::Scope(s) = c {
                Some(s.clone())
            } else {
                None
            }
        })
        .unwrap_or_default();
    let critical = critical_parts(f);
    Ok(Rule {
        name: f.name.clone(),
        priority: f.priority().unwrap_or(4),
        line: f.line,
        scope,
        slots: c.slots,
        binds,
        names,
        defs,
        when,
        acts,
        critical,
        takes,
        enabled,
        in_loop: in_loop(f),
        loop_slots,
    })
}

/// The names an expression reads (bare names and calls), as written.
pub(crate) fn names_read(e: &Expr) -> std::collections::BTreeSet<String> {
    let out = RefCell::new(std::collections::BTreeSet::new());
    e.any(&|x| {
        match x {
            Expr::Path { parts, .. } => {
                out.borrow_mut().insert(parts[0].clone());
            }
            Expr::Call { name, .. } => {
                out.borrow_mut().insert(name.clone());
            }
            _ => {}
        }
        false
    });
    out.into_inner()
}

/// The `where` definitions of a form its `when` reads, directly or through other `where` definitions (a name read by
/// the `when` that is no definition is in the set too, and harmless). Empty without a `when`.
pub(crate) fn read_by_when(f: &Form) -> std::collections::BTreeSet<String> {
    let Some(when) = f.clauses.iter().find_map(|c| match &c.c {
        C::When(e) => Some(e),
        _ => None,
    }) else {
        return Default::default();
    };
    let mut reads: BTreeMap<&str, std::collections::BTreeSet<String>> = BTreeMap::new();
    for c in &f.clauses {
        if let C::Where(ds) = &c.c {
            for d in ds {
                reads.insert(d.name.as_str(), names_read(&d.e));
            }
        }
    }
    let mut need = names_read(when);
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
}

/// The names of a `where` clause's definitions without parameters, in order (those `Comp::defs` gives slots).
fn plain_defs(ds: &[Def]) -> impl Iterator<Item = &str> {
    ds.iter()
        .filter(|d| d.params.is_empty())
        .map(|d| d.name.as_str())
}

/// Evaluates a form's `where` definitions of one pass (those its `when` reads: `early`; the others after the `when`)
/// into their slots: `false` where one gives no value (the instance is dropped).
fn run_defs(defs: &[(usize, Ex, bool)], early: bool, fr: &mut Frame, h: &dyn Host) -> Res<bool> {
    for (slot, e, _) in defs.iter().filter(|d| d.2 == early) {
        let v = e(fr, h)?;
        if v == Val::None {
            return Ok(false);
        }
        fr.slots[*slot] = v;
    }
    Ok(true)
}

/// Lowers a checked top-level define for the host to call; `Err`: why it is not executable.
pub fn define(
    name: &str,
    d: &DefineDecl,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Func, String> {
    let mut c = Comp::new(b, t, params).named(name);
    // (A text query the host calls: through its cache and the fuel, as a text's call.)
    if d.query {
        let ps: Vec<usize> = d.params.iter().map(|p| c.slot(&p.0)).collect();
        let xs: Vec<Ex> = ps
            .iter()
            .map(|&s| {
                Box::new(move |fr: &mut Frame, _: &dyn Host| Ok(fr.slots[fr.base + s].clone()))
                    as Ex
            })
            .collect();
        let body = c.query_call(name, d, xs, d.line)?;
        return Ok(Func {
            name: name.to_string(),
            line: d.line,
            slots: c.slots,
            params: ps,
            body,
        });
    }
    let (ps, body) = c.define_body(name, d, d.line)?;
    Ok(Func {
        name: name.to_string(),
        line: d.line,
        slots: c.slots,
        params: ps,
        body,
    })
}

/// Lowers a condition that stands on its own, with no name of a form in scope but the player (`self`): a loop's
/// `continue while C` (`tree.rs`). A parameterless `Func`; its value is `Val::Bool`.
pub fn condition(
    name: &str,
    e: &Expr,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Func, String> {
    let mut c = Comp::new(b, t, params).named(name);
    let body = c.expr(e)?;
    Ok(Func {
        name: name.to_string(),
        line: e.line(),
        slots: c.slots,
        params: Vec::new(),
        body,
    })
}

/// Lowers a checked goal (see the module comment); `Err`: why it is not executable.
pub fn goal(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Goal, String> {
    goal_in(f, b, t, params, &[])
}

/// `goal` for a form placed `in L` (see `rule_in`; the host passes the values to `Goal::instances_in`).
pub fn goal_in(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    loop_params: &[(String, String)],
) -> Result<Goal, String> {
    let mut c = Comp::new(b, t, params).named(&f.name);
    let loop_slots = reserve_loop_params(&mut c, loop_params);
    let enabled = lower_enabled(&mut c, f)?;
    let (binds, mut names) = lower_each(&mut c, f)?;
    // The granted group (`do probe(group, R)`): its units are the host's; a placeholder here.
    let roles: Vec<String> = match f.find(|c| {
        if let C::Wants(Wants::Some { alts, .. }) = c {
            Some(alts.clone())
        } else {
            None
        }
    }) {
        Some(alts) => alts.iter().map(|w| w.role.clone()).collect(),
        None => Vec::new(),
    };
    let mut role_slots = Vec::new();
    for g in ["group"]
        .iter()
        .map(|s| s.to_string())
        .chain(roles.iter().cloned())
    {
        let s = c.slot(&g);
        role_slots.push((g, s));
    }
    let mut give = None;
    let mut until = Vec::new();
    let mut min_until = None;
    let mut max = None;
    let mut pick = None;
    let mut switch_margin = None;
    let mut inertia = None;
    let mut when = None;
    let mut score = None;
    let mut wants = Vec::new();
    let mut min_all = false;
    let mut min = None;
    let mut cooldown = None;
    let mut acts = Do::none();
    let mut priority_as = None;
    let mut critical_if = None;
    let each: Vec<usize> = binds.iter().map(|b| b.slot).collect();
    let (defs, where_names) = lower_where(&mut c, f, &each)?;
    names.extend(where_names);
    for cl in &f.clauses {
        match &cl.c {
            C::When(e) => {
                let w = c.expr(e)?;
                when = Some(c.each_part("when", cl.line, each.clone(), probe::Truth::Cond, w));
            }
            C::Score(Score::Plain(e)) => score = Some(c.expr(e)?),
            C::Wants(Wants::Some {
                alts,
                else_none: false,
            }) => {
                for w in alts {
                    let mut parts = Vec::new();
                    for (q, kind) in &w.parts {
                        parts.push((w.role.clone(), kind.clone(), c.expr(q)?));
                    }
                    // (`until C of K` wants as many as the runtime counts for the
                    // instance, `UNTIL_COUNT` per kind; C is the allocation's, not evaluated here: the host asks
                    // `Goal::until_holds` with the units it assigned in the role.)
                    if let Some((cond, kinds)) = &w.until {
                        if !until
                            .iter()
                            .any(|(r, _): &(String, Lowered<Ex>)| r == &w.role)
                        {
                            until.push((w.role.clone(), lazy_expr(&mut c, cond, w.line)));
                        }
                        for kind in kinds {
                            parts.push((
                                w.role.clone(),
                                kind.clone(),
                                Box::new(|_: &mut Frame, _: &dyn Host| {
                                    Ok(Val::Num(UNTIL_COUNT * MILLI))
                                }) as Ex,
                            ));
                        }
                    }
                    wants.push((w.mobility.clone(), parts));
                }
            }
            // A goal with no units of its own.
            C::Wants(Wants::None) => {}
            C::Min(None) => min_all = true,
            C::Min(Some(e)) => min = Some(c.expr(e)?),
            C::MinUntil(e) => min_until = Some(lazy_expr(&mut c, e, cl.line)),
            C::Hold(Hold::Cooldown(d, Some(per), _)) => {
                let slot = c.lookup(per).ok_or(format!(
                    "line {}: `per {per}` names no `each` value",
                    cl.line
                ))?;
                cooldown = Some((c.expr(d)?, slot));
            }
            C::Do(a) => acts = Do::lower(&mut c, a, cl.line)?,
            C::PriorityAs(x) => {
                let slot = c.lookup(x).ok_or(format!(
                    "line {}: `priority as {x}` names no `each` value",
                    cl.line
                ))?;
                let field = c.field_id(None, "priority", cl.line)?;
                priority_as = Some((slot, field));
            }
            // The parts are the runtime's to read (`critical`); the `if` runs per instance.
            C::Critical(_, cond) => {
                if let Some(x) = cond {
                    critical_if = Some(c.expr(x)?);
                }
            }
            // (`pick`, `inertia`, `switch margin`, `max` and `give by` are the allocation's: the host's allocation
            // reads them per instance; a clause that does not lower faults only there.)
            C::Pick(e) => pick = Some(lazy_expr(&mut c, e, cl.line)),
            C::Inertia(e) => inertia = Some(lazy_expr(&mut c, e, cl.line)),
            C::SwitchMargin(e) => switch_margin = Some(lazy_expr(&mut c, e, cl.line)),
            C::Max(e) => max = Some(lazy_expr(&mut c, e, cl.line)),
            C::GiveBy(e, cond) => {
                // `U` is the unit handed out (it shadows an `each` name of that spelling here only).
                let depth = c.scope.len();
                let u = c.slot("U");
                let key = lazy_expr(&mut c, e, cl.line);
                let cond = cond.as_ref().map(|x| lazy_expr(&mut c, x, cl.line));
                c.scope.truncate(depth);
                give = Some(match (key, cond) {
                    (Ok(k), None) => Ok((u, k, None)),
                    (Ok(k), Some(Ok(x))) => Ok((u, k, Some(x))),
                    (Err(e), _) | (_, Some(Err(e))) => Err(e),
                });
            }
            C::Each(_)
            | C::Where(_)
            | C::Scope(_)
            | C::Priority(_)
            | C::Claims(_)
            | C::Covers(_)
            | C::Owns { .. }
            | C::TierDefault(_)
            | C::Enabled(_)
            | C::Hold(Hold::Until(_))
            | C::Hold(Hold::While(_))
            | C::In(_) => {}
            C::Takes { .. } => {}
            _ => return fault(cl.line, "this clause of a goal has no compiled form"),
        }
    }
    let score = score.ok_or(format!(
        "line {}: a goal's score must be a plain expression to run",
        f.line
    ))?;
    acts.lower_unit_claims(&mut c, f)?;
    let takes = tables::takes(f, b, t, params, false)?;
    let scope = f
        .find(|c| {
            if let C::Scope(s) = c {
                Some(s.clone())
            } else {
                None
            }
        })
        .unwrap_or_default();
    let critical = critical_parts(f);
    // (The `in L` loop's parameters are the last of an instance's values, so its frame is rebuilt with them.)
    for ((n, _), s) in loop_params.iter().zip(&loop_slots) {
        names.push((n.clone(), *s));
    }
    Ok(Goal {
        name: f.name.clone(),
        priority: f.priority().unwrap_or(4),
        line: f.line,
        scope,
        slots: c.slots,
        binds,
        names,
        when,
        defs,
        score,
        wants,
        min_all,
        min,
        cooldown,
        step_ms: b.step_ms,
        acts,
        priority_as,
        critical,
        critical_if,
        takes,
        role_slots,
        give,
        until,
        min_until,
        max,
        pick,
        switch_margin,
        inertia,
        enabled,
        legacy: c.legacy,
        in_loop: in_loop(f),
        loop_slots,
    })
}

/// An allocation clause's expression, lowered where it can be (else its error, with the clause's line); the names it
/// bound on the way are dropped either way.
fn lazy_expr(c: &mut Comp, e: &Expr, line: u32) -> Lowered<Ex> {
    let depth = c.scope.len();
    let r = c.expr(e).map_err(|m| (line, m));
    c.scope.truncate(depth);
    r
}
