// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's runtime: it loads and compiles the texts, keeps the loops, and runs one think per state message.
//!
//! One think:
//!
//! 1. **Observe.** The state updates the world; its events (`finished`, `lost`, `refused`) fire the reactions that
//!    answer them. A reaction's marks apply at once; its orders join the arbiter.
//! 2. **Due loops.** The root and the campaigns it spawns `for self`: a loop is due when its cycle has passed or an
//!    event it `wakes on` came. A loop ended by its `continue while` is spawned again at a think of its parent where the
//!    condition holds again.
//! 3. **Decide.** Each due loop evaluates the goals and rules it `runs` (`rest`: every form no other loop names): a
//!    goal's instances, a rule's firing.
//! 4. **Arbiter.** Every candidate (a goal instance, a rule's firing, a reaction's orders) in the order: priority (P0
//!    first), then the loop tree's order (the loops depth-first over the spawn lists, each loop's forms as it writes
//!    them: `runs`, then `in`; texts without a tree: files by name, forms as written), then score (highest first). Each
//!    order claims its unit and, for a build, its place, for this think: a unit takes one order a think, a place one
//!    build. The constraints are asked about every order; a refused order or a claim already held refuses a goal
//!    instance as a whole, and one order of a rule. A candidate's marks apply when any of its orders went out (or it
//!    gives none).
//! 5. **Act.** The granted orders go to the bridge, each with the form that made it; builds count as `ordered` until
//!    they start.
//! 6. **Assess.** Each due loop's `continue while` (and outcomes, where a loop has them) is evaluated; a loop that
//!    fails it ends with its children.
//! 7. **Record.** One JSON line per think in the decision trace (`trace.rs` lists the fields).
//!
//! Orient: where a due loop keeps a `record` (`observe { record whole every think keep ... }`), the binding's
//! situations are delimited at the start of the think and the loop's record takes their vectors; the forms and the
//! assess read metrics through `situ::LHost` (the assessment, the loop's record and its ancestors').
//!
//! **Micro thinks**. A loop whose cycle is shorter than the step (one second) is a micro loop. Besides running in every
//! full think, the micro loops run at every micro state the bridge sends between two states (`micro_think`): observe
//! (the `damaged` events and their reactions), decide (the micro loops' forms), the arbiter, act, assess (their
//! `continue while`). Between the two layers a unit goes to the strictly higher priority; at equal priority micro wins:
//! a micro order holds its unit for `host.micro_hold_s` against the full think's forms, and a full think's order holds
//! its unit until the next full think only against micro forms of a lower priority. A micro order that repeats the
//! unit's last one of its kind (the same target, a point within `host.micro_same_elmos`) within `host.micro_repeat_s`
//! is not sent again. The micro ticks are summed up in one trace line a second (`t: micro`).
//!
//! A set-target changes no queue, so it neither holds its unit nor claims it (only its target): only a step holds. A
//! set-target is never sent again while it stands; it is forgotten when its target is gone or out of sight (or the unit
//! is stopped), and may then be set again.
//!
//! The runtime holds no clock and no randomness: the same texts, parameters and messages give the same orders.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use taclang::ast::FormKind;
use taclang::binding::Binding;
use taclang::compile::{
    Effect, Fault, Func, GoalInst, Host, Val, ENUM_KIND, MILLI, TIER_KIND, UNTIL_COUNT,
};
use taclang::inputs::{InputHost, InputLog};
use taclang::outcome;
use taclang::situ::{Assessment, LHost, Record, Vector};
use taclang::spend::Floats;
use taclang::tree::{SpawnFor, TaskYields, Tree, TreeLoop};
use taclang::{parse_all, Parsed, Program, Source};

use crate::binding::{
    self, Ctx, Enums, Facts, A_ASSIST, A_ATTACK, A_ATTACK_AREA, A_ATTACK_AT, A_AUTO_REPAIR,
    A_BOARD, A_BUILD, A_BUILD_PRIORITY, A_CANCEL_TARGET, A_CAPTURE, A_CLAIM_UNIT, A_CLOAK,
    A_FIGHT_TO, A_FIRE_STATE, A_GRAB, A_IDLE_MODE, A_LOAD, A_LOAD_AREA, A_MANUAL_FIRE,
    A_MICRO_DROP, A_MICRO_HOLD, A_MICRO_NOTE, A_MICRO_RELEASE, A_MICRO_REPAIR, A_MICRO_STAMP,
    A_MICRO_STEP, A_MICRO_TRADE, A_MOVE_STATE, A_MOVE_TO, A_ON_OFF, A_PATROL_TO, A_PAUSE,
    A_RECLAIM, A_REPAIR, A_REPEAT, A_RESTORE, A_RESURRECT, A_SELF_DESTRUCT, A_SET_CONVERSION,
    A_SQUAD_ATTACH, A_SQUAD_DETACH, A_SQUAD_END, A_SQUAD_FORM, A_SQUAD_JOIN, A_SQUAD_MERGE,
    A_SQUAD_MISSION, A_SQUAD_RELEASE, A_SQUAD_SPLIT, A_STEP_GROUP, A_STEP_TO, A_STOCKPILE, A_STOP,
    A_STOP_PRODUCTION, A_TARGET, A_TRAJECTORY, A_UNLOAD, ENEMY, OWN, SQUAD, TASK, TYPE,
};
use crate::counters::Counters;
use crate::factory::{factory_facing, fx_place, fx_search};
use crate::protocol::{Order, State};
use crate::squads::Change;
use crate::world::{Class, Event, OwnUnit, World};

// The tasks' steps of a full think (the pre-steps, phase 2a, the think end): `impl Runtime` in a file of its own, a child
// module so it reaches the runtime's state.
#[path = "tasks_alloc.rs"]
mod tasks_alloc;
use tasks_alloc::PolicyOut;
// Squads as tasks: the squad commands on a squad tactic's squads, a child module as tasks_alloc.
#[path = "tasks_squads.rs"]
mod tasks_squads;
// `--explain`: a child module as tasks_alloc.
#[path = "explain.rs"]
mod explain;

/// The highest priority at which a reaction may give orders (P0 and P1 act; lower ones may only mark).
pub const ACTING_MAX: u8 = 1;

/// The binding, part of the host.
pub const BINDING: &str = include_str!("bar.tacl");

/// The binding's spendable resources, a file of their own.
pub const SPEND_BINDING: &str = include_str!("spend.tacl");

/// The binding's unit and infrastructure classes (generated).
pub const TAXONOMY_BINDING: &str = include_str!("taxonomy.tacl");

thread_local! {
    /// `--compat 0.21` is in force: the texts keep the older form of the language (`set_compat`). Per thread: the host
    /// loads and recompiles its texts on its main thread (and a test sets it for its own).
    static COMPAT_021: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sets `--compat`: `0.21` loads the binding without its resources and classes (spend.tacl, taxonomy.tacl) and compiles
/// with the older evaluation (`compat_eval`); `none` is the default.
pub fn set_compat(v: &str) -> Result<(), String> {
    let on = match v {
        "0.21" => true,
        "none" => false,
        other => return Err(format!("--compat: {other}: 0.21 or none")),
    };
    COMPAT_021.with(|c| c.set(on));
    Ok(())
}

/// Is `--compat 0.21` in force (on this thread)?
pub fn compat_021() -> bool {
    COMPAT_021.with(std::cell::Cell::get)
}

/// `load_sources` with `--compat 0.21` in force for this load only.
#[cfg(test)]
pub fn load_sources_021(texts: Vec<Source>, params_text: &str) -> Result<Loaded, Vec<String>> {
    let outer = compat_021();
    COMPAT_021.with(|c| c.set(true));
    let loaded = load_sources(texts, params_text);
    COMPAT_021.with(|c| c.set(outer));
    loaded
}

/// The crate's setting in force while texts compile: under `--compat 0.21` the legacy evaluation
/// (`compile::LegacyEval`; the parameters may choose otherwise, `taclang.legacy_eval`).
fn compat_eval() -> Option<taclang::compile::LegacyEval> {
    compat_021().then(|| taclang::compile::LegacyEval::begin(true))
}

/// The texts and parameters a host plays.
pub struct Loaded {
    pub sources: Vec<Source>,
    pub program: Program,
    /// Warnings of the checker, as `file:line: message`.
    pub warnings: Vec<String>,
    /// Every form's name in the texts' order (the binding first, then the files by name).
    pub order: Vec<String>,
    /// `parse_all` of the sources.
    pub parsed: Arc<Vec<Parsed>>,
    /// The texts' facts in the order of their ids: a mark's fact id is its index here (`binding::table`).
    pub facts: Vec<String>,
}

/// The parameters as the texts read them: `[bar] wave_size` is `bar.wave_size`. A text value names a kind (`mono_unit =
/// "whistler"`) and is its code (kinds.rs; the binding's `param_kind` reads it back); a text that names no kind is an
/// error in `errors`.
pub fn flatten(
    table: &toml::Table,
    prefix: &str,
    out: &mut BTreeMap<String, f64>,
    errors: &mut Vec<String>,
) {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            toml::Value::Table(sub) => flatten(sub, &key, out, errors),
            toml::Value::Integer(i) => {
                out.insert(key, *i as f64);
            }
            toml::Value::Float(f) => {
                out.insert(key, *f);
            }
            toml::Value::String(s) => match crate::kinds::Kinds::builtin().code(s) {
                Some(c) => {
                    out.insert(key, c as f64);
                }
                None => errors.push(format!(
                    "the parameters: {key} = \"{s}\": a text value names a kind of the binding (kinds.tacl), and `{s}` is none"
                )),
            },
            _ => {}
        }
    }
}

/// Does the version opt into the owner table (`host.owners` above 0)?
pub fn owners_on(params: &BTreeMap<String, f64>) -> bool {
    params.get("host.owners").is_some_and(|v| *v > 0.0)
}

/// The handover lines' reasons of a squad member's grant: at its loop's due phase (the join), and at the due phase's
/// end and the full think's end (a member left free after its loop's due phase, or that joined at the think's end).
pub const SQUAD_GRANT_DUE: &str = "a member of the squad";
pub const SQUAD_GRANT_DUE_END: &str = "a member of the squad (the due phase's end)";
pub const SQUAD_GRANT_THINK_END: &str = "a member of the squad (the think's end)";

/// Does the version opt into loops per element and the handovers between loops (`host.handover` above 0; it needs the
/// owner table, `host.owners` 1)?
pub fn handover_on(params: &BTreeMap<String, f64>) -> bool {
    params.get("host.handover").is_some_and(|v| *v > 0.0)
}

/// Does the version opt into started tasks (`host.tasks` above 0; it needs the handovers, `host.handover = 1`, which
/// needs the owner table)?
pub fn tasks_on(params: &BTreeMap<String, f64>) -> bool {
    params.get("host.tasks").is_some_and(|v| *v > 0.0)
}

pub fn read_params(text: &str) -> Result<BTreeMap<String, f64>, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("the parameters: {e}"))?;
    let mut out = BTreeMap::new();
    let mut errors = Vec::new();
    flatten(&table, "", &mut out, &mut errors);
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(out)
}

/// Loads the binding and the texts of `texts` (its `*.tacl` files) with the parameters `params_text`, checks and
/// compiles them. Any error refuses the whole set.
pub fn load_sources(mut texts: Vec<Source>, params_text: &str) -> Result<Loaded, Vec<String>> {
    let params = read_params(params_text).map_err(|e| vec![e])?;
    // With the tasks on, `build` in bar.tacl gains `to:` (a task a built unit is linked to): a `replace` on the loaded
    // text, as `claim_unit` gains `to:` below.
    let bar_text = if tasks_on(&params) {
        BINDING.replace(
            "build(unit: own_unit, type: unit_type, at: point, search: elmos, queue: 1, batch: 1)",
            "build(unit: own_unit, type: unit_type, at: point, search: elmos, queue: 1, batch: 1, to: task)",
        )
    } else {
        BINDING.to_string()
    };
    let mut sources = vec![
        Source {
            path: "bar.tacl".into(),
            text: bar_text,
            first_line: 1,
        },
        // the kinds by name, generated with data/kinds.toml (kinds.rs).
        Source {
            path: "kinds.tacl".into(),
            text: crate::kinds::BINDING.into(),
            first_line: 1,
        },
    ];
    // The spendable resources; not under `--compat 0.21`.
    if !compat_021() {
        sources.push(Source {
            path: "spend.tacl".into(),
            text: SPEND_BINDING.into(),
            first_line: 1,
        });
        // The classes: every class present needs an owner (checks 72, 74).
        sources.push(Source {
            path: "taxonomy.tacl".into(),
            text: TAXONOMY_BINDING.into(),
            first_line: 1,
        });
    }
    // The version's own kinds' declarations (kinds::set_extra), after the built-in ones.
    if let Some(text) = crate::kinds::extra_binding() {
        sources.push(Source {
            path: "kinds_own.tacl".into(),
            text,
            first_line: 1,
        });
    }
    // The owner table and groups, for a version that opts in (`host.owners` 1).
    if owners_on(&params) {
        // With the handovers on, a claim may name the child it grants to (`to:`); with the tasks on, also the running
        // task it grants to (`task:`). The labels are added to the loaded text only then.
        let text = if handover_on(&params) && tasks_on(&params) {
            binding::OWNERS_BINDING.replace(
                "claim_unit(unit: own_unit, as: enum, hold: s, life: 1),",
                "claim_unit(unit: own_unit, as: enum, hold: s, life: 1, to: point, task: task),",
            )
        } else if handover_on(&params) {
            binding::OWNERS_BINDING.replace(
                "claim_unit(unit: own_unit, as: enum, hold: s, life: 1),",
                "claim_unit(unit: own_unit, as: enum, hold: s, life: 1, to: point),",
            )
        } else {
            binding::OWNERS_BINDING.to_string()
        };
        sources.push(Source {
            path: "owners.tacl".into(),
            text,
            first_line: 1,
        });
    }
    // Loops per element and the handovers between loops, for a version that opts in (`host.handover` 1, with the owner
    // table).
    if handover_on(&params) {
        if !owners_on(&params) {
            return Err(vec![
                "the parameters: host.handover = 1 needs the owner table (host.owners = 1)".into(),
            ]);
        }
        sources.push(Source {
            path: "handover.tacl".into(),
            text: binding::HANDOVER_BINDING.into(),
            first_line: 1,
        });
    }
    // Started tasks, for a version that opts in (`host.tasks` 1, with the handovers): its file loads after
    // handover.tacl and before the texts.
    if tasks_on(&params) {
        if !handover_on(&params) {
            return Err(vec![
                "the parameters: host.tasks = 1 needs the handovers (host.handover = 1)".into(),
            ]);
        }
        sources.push(Source {
            path: "tasks.tacl".into(),
            text: binding::TASKS_BINDING.into(),
            first_line: 1,
        });
    }
    sources.append(&mut texts);
    let (parsed, facts) = parsed_facts(&sources);
    let order: Vec<String> = parsed
        .iter()
        .filter_map(|p| p.form.as_ref().ok())
        .filter(|f| f.kind != FormKind::Binding)
        .map(|f| f.name.clone())
        .collect();
    let table = binding::table(&facts);
    let _eval = compat_eval();
    // an enum value's code from its name
    let _codes = taclang::compile::EnumCodes::Names.begin();
    // one check and one lowering give the program and the checker's warnings
    let (program, warnings) =
        Program::compile_parsed(&sources, &parsed, &params, table, ACTING_MAX)?;
    Ok(Loaded {
        sources,
        program,
        warnings,
        order,
        parsed: Arc::new(parsed),
        facts,
    })
}

/// Compiles `sources` (the binding first, as `Loaded::sources` holds them) again with other parameter values: the model
/// link's values over the file's (model.rs). The same texts give the same forms, loops and order; only the constants
/// differ. Any error refuses the values.
pub fn compile_with(
    sources: &[Source],
    params: &BTreeMap<String, f64>,
) -> Result<Program, Vec<String>> {
    let (parsed, facts) = parsed_facts(sources);
    let table = binding::table(&facts);
    let _eval = compat_eval();
    let _codes = taclang::compile::EnumCodes::Names.begin();
    Program::compile_parsed(sources, &parsed, params, table, ACTING_MAX).map(|x| x.0)
}

/// The sources parsed (the binding first), and their facts in the order of their ids.
fn parsed_facts(sources: &[Source]) -> (Vec<Parsed>, Vec<String>) {
    let parsed = parse_all(sources);
    let forms = parsed.iter().filter_map(|p| p.form.as_ref().ok());
    let facts = Binding::from_forms(forms).facts.keys().cloned().collect();
    (parsed, facts)
}

/// The facts of `sources` in the order of their ids.
#[cfg(test)]
pub fn fact_names(sources: &[Source]) -> Vec<String> {
    parsed_facts(sources).1
}

/// The texts of a folder as `load` reads them: its `*.tacl` files by name, each path its file name.
pub fn read_texts(texts: &Path) -> Result<Vec<Source>, String> {
    let mut sources = taclang::read_dir(texts)?;
    for s in &mut sources {
        if let Some(name) = Path::new(&s.path).file_name() {
            s.path = name.to_string_lossy().into_owned();
        }
    }
    Ok(sources)
}

pub fn load(texts: &Path, params: &Path) -> Result<Loaded, Vec<String>> {
    let sources = read_texts(texts).map_err(|e| vec![e])?;
    let text =
        std::fs::read_to_string(params).map_err(|e| vec![format!("{}: {e}", params.display())])?;
    // The version's own kinds (its texts folder's kinds.toml), before the kinds table is used.
    let own = texts.join("kinds.toml");
    if own.is_file() {
        let k =
            std::fs::read_to_string(&own).map_err(|e| vec![format!("{}: {e}", own.display())])?;
        crate::kinds::set_extra(&k).map_err(|e| vec![format!("{}: {e}", own.display())])?;
    }
    load_sources(sources, &text)
}

/// A loop of the tree as the runtime keeps it.
struct LoopState {
    name: String,
    level: &'static str,
    cycle: i64,
    /// The loop's stagger phase in seconds (its index in the loop tree modulo its cycle; 0 where the cycle is 1 s): a
    /// loop whose cycle is longer than the think is due at the seconds `now % cycle == stagger`, so slowed loops spread
    /// over the seconds instead of thinking together. Deterministic: the same texts and parameters give the same
    /// phases.
    stagger: i64,
    parent: Option<usize>,
    running: bool,
    last_run: Option<i64>,
    alive: Option<Arc<Func>>,
    outcomes: Option<Arc<outcome::Outcomes>>,
    wakes: Vec<String>,
    forms: Vec<String>,
    /// Its cycle is shorter than the step: it also runs at every micro tick, every `cycle_frames` frames unless
    /// `host.micro_frames` says otherwise.
    micro: bool,
    cycle_frames: i64,
    /// Its `record` of situations (kept at the full thinks).
    record: Option<Record>,
    /// A loop per element (`spawn ... for q(self)`): its parent's set, lowered; its instances are the runtime's `insts`
    /// (the loop's own `running`, `last_run` and `record` stay unused). `None`: a loop `for self`. A started loop
    /// (`spawn ... for started`) is a loop per element with no set (`Some((None, "started"))`): its instances begin
    /// with `start T(K)` in the arbiter.
    keyed: Option<(Option<taclang::tree::SpawnSet>, String)>,
    /// Its `record`'s settings, for each instance's own record: kinds, every, keep, max.
    record_spec: Option<RecordSpec>,
}

/// A loop's `records` line: the situation kinds it keeps, how often, for how long and how many.
struct RecordSpec {
    kinds: Vec<usize>,
    every: u32,
    keep: Option<i64>,
    max: usize,
}

impl RecordSpec {
    /// An empty record with these settings.
    fn start(&self) -> Record {
        Record::new(self.kinds.clone(), self.every, self.keep, self.max)
    }
}

/// A member an ending task's `ends stop` lets go, waiting for the next full think's arbiter: the unit, the tactic's
/// loop, the stop's priority.
#[derive(Debug, Clone)]
struct EndStop {
    unit: i64,
    li: usize,
    priority: u8,
}

/// Where a situation record is kept: a loop's, or one instance's of a loop per element.
#[derive(Clone, Copy)]
enum Rec {
    Loop(usize),
    Inst(u32),
}

/// The due loops, then the due instances.
fn due_recs(due: &[bool], due_insts: &[u32]) -> Vec<Rec> {
    let loops = (0..due.len()).filter(|&i| due[i]).map(Rec::Loop);
    let insts = due_insts.iter().copied().map(Rec::Inst);
    loops.chain(insts).collect()
}

/// A record's vectors as the trace shows them.
fn shown_vectors(plan: &taclang::situ::Plan, vs: &[Vector]) -> Vec<Value> {
    vs.iter()
        .map(|v| {
            let mut m = serde_json::Map::new();
            for (e, r) in &v.items {
                m.insert(e.label.clone(), show_reading(r.v));
            }
            json!({"situation": plan.kinds[v.kind].name, "anchor": show(&v.anchor), "metrics": m})
        })
        .collect()
}

/// Why a micro tick refuses the effect: what only the full thinks take in.
fn full_only(ef: &Effect) -> Option<&'static str> {
    Some(match ef {
        Effect::Call { action, .. } if *action == A_CLAIM_UNIT => {
            "host: claims run in the full thinks only"
        }
        Effect::Call { action, .. } if *action == binding::A_ANSWER_REQUEST => {
            "host: answers run in the full thinks only"
        }
        Effect::Call { action, .. } if binding::is_squad_action(*action) => {
            "host: squad commands run in the full thinks only"
        }
        Effect::Call { action, .. } if *action == binding::A_TASK_RELEASE => {
            "host: task_release runs in the full thinks only"
        }
        Effect::Queue { .. } => "host: queue actions run in the full thinks only",
        Effect::Start { .. } => "host: starts run in the full thinks only",
        _ => return None,
    })
}

/// A unit a claim or an answer grants with its candidate: the new owner, and the one it takes the unit from.
struct Taken {
    unit: i64,
    owner: crate::owners::Owner,
    from: Option<crate::owners::Owner>,
}

/// One candidate for the arbiter.
#[derive(Default)]
struct Cand {
    form: String,
    looped: String,
    priority: u8,
    order: usize,
    score: i64,
    seq: usize,
    /// The instance of a loop per element whose form gave it, and that instance's key (the arbiter's order after the
    /// form's text order and before the score; `None` for every other candidate).
    inst: Option<u32>,
    ikey: Option<Val>,
    key: Option<Val>,
    effects: Vec<Effect>,
    /// A goal instance is granted whole or not at all; a rule's or a reaction's orders one by one.
    whole: bool,
    /// A micro form's (a micro loop's, or anything of a micro tick).
    micro: bool,
    /// A goal instance the allocation granted units: its holding's goal and key.
    alloc: Option<(String, Val)>,
}

/// A running goal instance and the units it holds: from the think the allocation granted them until its instance is no
/// longer offered, is refused (below its `min`), or its loop ends.
#[derive(Debug, Clone)]
pub struct Holding {
    pub goal: String,
    pub key: Val,
    /// Its loop (an index into the runtime's loops).
    pub looped: usize,
    pub role: String,
    /// Its units, in the order they were handed out (`give by`, else nearest first).
    pub units: Vec<i64>,
    pub priority: u8,
    /// The think it was first granted units.
    pub since: i64,
    /// The last order the instance sent each unit: a repeat is not sent again (the unit is still on it).
    pub last: BTreeMap<i64, Order>,
}

/// What one form of the decide phase gave: a goal's instances, a rule's firing tuples (`each`), a rule's effects;
/// nothing for a name that is neither.
#[derive(PartialEq)]
enum FormOut {
    Goal(Result<Vec<GoalInst>, Fault>),
    Each(Result<Vec<taclang::compile::Firing>, Fault>),
    Fire(Result<Option<Vec<Effect>>, Fault>),
    Nothing,
}

/// A form of the decide phase evaluated: what it gave, its decision-input log, its wall time (ns).
type FormDone = (FormOut, Option<(Vec<taclang::inputs::Input>, usize)>, u64);

/// A form of the decide phase to evaluate: its compiled goal or rule.
enum FormTask<'a> {
    Goal(&'a taclang::compile::Goal),
    Each(&'a taclang::compile::Rule),
    Fire(&'a taclang::compile::Rule),
    Nothing,
}

impl FormTask<'_> {
    /// `args`: the values of the loop's parameters for a form of a loop per element (its instance's key), none for
    /// every other form.
    fn run(&self, h: &dyn Host, args: &[Val]) -> FormOut {
        match self {
            FormTask::Goal(g) => FormOut::Goal(g.instances_in(h, args)),
            FormTask::Each(r) => FormOut::Each(r.firings_in(h, args)),
            FormTask::Fire(r) => FormOut::Fire(r.fire_in(h, args)),
            FormTask::Nothing => FormOut::Nothing,
        }
    }
}

/// A form of the decide phase: its name, its loop's name, the loop's index, and for a loop per element its instance.
type Eval = (String, String, usize, Option<u32>);

/// A decide task: the form, the records it reads and the loop's parameters' values.
type Task<'a> = (FormTask<'a>, Vec<&'a Record>, Vec<Val>);

/// An answer a candidate gives (`answer_request`), applied when the candidate is granted.
struct Answer {
    rid: u32,
    verdict: crate::board::Verdict,
    until: Option<i64>,
    choice: Option<String>,
    why: Option<String>,
    /// The units of a granted answer the owner table refused, each with its reason (the answer line's `refused`): the
    /// answer grants the others and still counts.
    refused: Vec<String>,
}

/// The key the think's tables of a decision keep it by: the form's name, and for an instance of a loop per element the
/// form's name and the instance's id (`strike_go#3`).
fn stat_key(form: &str, inst: Option<u32>) -> String {
    match inst {
        None => form.to_string(),
        Some(id) => format!("{form}#{id}"),
    }
}

/// The threads a full think's decide phase evaluates its forms on by default (`--decide-threads`). Late in a long match
/// most of a think's time is spent there.
pub const DECIDE_THREADS: usize = 5;

/// One instance of a goal that hands out units, as Decide offered it.
struct Offer {
    form: String,
    looped: String,
    li: usize,
    order: usize,
    micro: bool,
    inst: GoalInst,
}

/// What the allocation gives the arbiter and the record.
#[derive(Default)]
struct Allocated {
    cands: Vec<Cand>,
    rec: Vec<Value>,
    /// (form, reason) of each instance refused.
    refused: Vec<(String, String)>,
    /// (form, fault) of each instance whose allocation clause or `do` faulted.
    faults: Vec<(String, String)>,
}

/// A call whose `unit` is a set (`fight_to(unit: main_group, ...)`): one call per unit, in the set's order.
fn per_unit(effects: Vec<Effect>) -> Vec<Effect> {
    let mut out = Vec::new();
    for e in effects {
        match &e {
            Effect::Call { action, name, args } => {
                if let Some(Val::Set(units)) = arg(args, "unit") {
                    for u in units.iter() {
                        let args = args
                            .iter()
                            .map(|(l, v)| {
                                if l.as_deref() == Some("unit") {
                                    (l.clone(), u.clone())
                                } else {
                                    (l.clone(), v.clone())
                                }
                            })
                            .collect();
                        out.push(Effect::Call {
                            action: *action,
                            name: name.clone(),
                            args,
                        });
                    }
                    continue;
                }
                out.push(e);
            }
            _ => out.push(e),
        }
    }
    out
}

/// A unit's hold between the two layers: until which frame, at which priority, by which form.
#[derive(Debug, Clone, PartialEq)]
pub struct Hold {
    pub until: i64,
    pub priority: u8,
    pub form: String,
}

/// The micro ticks since the last full think, for the trace's `micro` line and the game's log.
#[derive(Debug, Default)]
pub struct MicroSum {
    pub from: i64,
    pub to: i64,
    pub ticks: u64,
    pub ms: Vec<f64>,
    pub engaged_max: usize,
    /// Per form: outcome -> count.
    pub decisions: BTreeMap<String, BTreeMap<String, u64>>,
    /// Every micro order sent: [frame, unit, cmd, target or [x, z], form].
    pub orders: Vec<Value>,
    pub suppressed: u64,
    pub events: BTreeMap<String, u64>,
    pub refusals: BTreeMap<String, u64>,
    pub faults: u64,
}

/// What the host does with the result of a think.
pub struct ThinkOut {
    pub orders: Vec<Order>,
    /// Lines for the bridge's log (the decisions of this think).
    pub logs: Vec<String>,
    /// The think's line of the decision trace.
    pub record: Value,
    /// The think's record as its parts, for the trace writer thread: set instead of `record` (which is then null) while
    /// `Runtime::record_parts` is on.
    pub parts: Option<Box<ThinkRec>>,
    /// The decision-input lines of this think (`t: inputs`, one per logged decision; `--log-inputs`).
    pub inputs: Vec<Value>,
}

/// One full think's trace record as the parts the record phase gathered (the lines of `assemble_think`, in the order it
/// builds them): the caller hands them to a writer thread, which builds and serializes the line there. An empty part is
/// absent from the line.
pub struct ThinkRec {
    pub seq: i64,
    pub frame: i64,
    pub now: i64,
    pub full: bool,
    /// `{"metal": [...], "energy": [...]}`, the line's `res`.
    pub res: Value,
    pub units: usize,
    /// The line's `classes` table.
    pub classes: Value,
    pub enemies_seen: usize,
    pub enemies_remembered: usize,
    pub ordered: usize,
    pub loops: Vec<Value>,
    pub events: Vec<Value>,
    pub reactions: Vec<Value>,
    pub decisions: Vec<Value>,
    pub orders: Vec<Value>,
    pub rejected: Vec<Value>,
    pub marks: Vec<Value>,
    pub assess: Vec<Value>,
    pub orient: Vec<Value>,
    pub spend: Vec<Value>,
    pub alloc: Vec<Value>,
    pub production: Vec<Value>,
    pub squads: Vec<Value>,
    /// The policy refusals of this think (one entry per form and holder) and the tasks' phase 2a entries (allocations,
    /// refusals, faults): on the line only where not empty.
    pub refused_by_policy: Vec<Value>,
    pub tasks_alloc: Vec<Value>,
    /// The traced values (`--trace-values`), evaluated by the caller of the think.
    pub values: Option<Value>,
}

/// A think record's line from its parts, the fields in a fixed order (`ms` and `lag` last).
pub fn assemble_think(p: ThinkRec, ms: Option<f64>, lag: Option<Value>) -> Value {
    let mut record = json!({
        "t": "think", "seq": p.seq, "frame": p.frame, "now": p.now, "full": p.full,
        "res": p.res,
        "units": p.units, "classes": p.classes,
        "enemies": {"seen": p.enemies_seen, "remembered": p.enemies_remembered},
        "ordered": p.ordered,
        "loops": p.loops, "events": p.events, "reactions": p.reactions,
        "decisions": p.decisions, "orders": p.orders, "rejected": p.rejected,
        "marks": p.marks, "assess": p.assess,
    });
    if !p.orient.is_empty() {
        record["orient"] = json!(p.orient);
    }
    if !p.spend.is_empty() {
        record["spend"] = json!(p.spend);
    }
    if !p.alloc.is_empty() {
        record["alloc"] = json!(p.alloc);
    }
    if !p.production.is_empty() {
        record["production"] = json!(p.production);
    }
    if !p.squads.is_empty() {
        record["squads"] = json!(p.squads);
    }
    if !p.refused_by_policy.is_empty() {
        record["refused_by_policy"] = json!(p.refused_by_policy);
    }
    if !p.tasks_alloc.is_empty() {
        record["tasks_alloc"] = json!(p.tasks_alloc);
    }
    if let Some(v) = p.values {
        record["values"] = v;
    }
    if let Some(ms) = ms {
        record["ms"] = json!(ms);
    }
    if let Some(lag) = lag {
        record["lag"] = lag;
    }
    record
}

/// Which decisions log their inputs (`--log-inputs`): every goal and rule (`all`) or the named ones, each either at
/// every evaluation or only when it fired (`NAME:fired`), at most `max` distinct reads a decision, text queries and
/// defines down to `depth` levels inside others.
#[derive(Debug, Clone, PartialEq)]
pub struct LogInputs {
    pub all: Option<bool>,
    /// Form -> fired only.
    pub forms: BTreeMap<String, bool>,
    pub max: usize,
    pub depth: u32,
}

impl LogInputs {
    /// The default cap of reads kept per decision.
    pub const MAX: usize = 64;
    /// The default depth.
    pub const DEPTH: u32 = 3;

    /// Reads `all`, `all:fired` or `NAME[,NAME...]` (each `NAME` or `NAME:fired`).
    pub fn parse(spec: &str, max: usize, depth: u32) -> Result<LogInputs, String> {
        let mut l = LogInputs {
            all: None,
            forms: BTreeMap::new(),
            max,
            depth,
        };
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (name, fired) = match part.split_once(':') {
                Some((n, "fired")) => (n, true),
                Some((n, w)) => {
                    return Err(format!(
                        "--log-inputs: `{n}:{w}`: only `:fired` may follow a name"
                    ))
                }
                None => (part, false),
            };
            if name == "all" {
                l.all = Some(fired);
            } else {
                l.forms.insert(name.to_string(), fired);
            }
        }
        if l.all.is_none() && l.forms.is_empty() {
            return Err("--log-inputs: no form named (all, or NAME[,NAME...])".into());
        }
        Ok(l)
    }

    /// Whether the form logs its inputs, and whether only when it fired.
    pub fn of(&self, form: &str) -> Option<bool> {
        self.forms.get(form).copied().or(self.all)
    }

    pub fn to_json(&self) -> Value {
        json!({"all": self.all.map(|f| if f { "fired" } else { "every" }),
               "forms": self.forms.iter().map(|(n, f)| (n.clone(), json!(if *f { "fired" } else { "every" }))).collect::<serde_json::Map<_, _>>(),
               "max": self.max, "depth": self.depth})
    }
}

/// A decision input's value as the input line shows it: as `show`, but a unit type by its definition's name (`type
/// armsam`), a class (`combat`), a tier (`remembered`) and a player (`self`, `opponent`) by their words, and a set of
/// more than eight elements as `{"n": its size}`.
fn show_input(v: &Val, w: &World, e: &Enums) -> Value {
    match v {
        Val::Set(s) if s.len() > 8 => json!({"n": s.len()}),
        Val::Set(s) => Value::Array(s.iter().map(|x| show_input(x, w, e)).collect()),
        Val::Tuple(t) => Value::Array(t.iter().map(|x| show_input(x, w, e)).collect()),
        Val::Ent(k, id) if *k == TYPE => match w.types.get(*id as usize) {
            Some(t) => json!(format!("type {}", t.def.name)),
            None => show(v),
        },
        Val::Ent(k, id) if *k == ENUM_KIND => match e.by_code.get(id) {
            Some(c) => json!(c.name()),
            None => show(v),
        },
        Val::Ent(k, id) if *k == TIER_KIND => {
            json!(["seen", "remembered", "believed"]
                .get(*id as usize)
                .copied()
                .unwrap_or("?"))
        }
        Val::Ent(PLAYER, -1) => json!("self"),
        Val::Ent(PLAYER, -2) => json!("opponent"),
        _ => show(v),
    }
}

/// The kind of a player value (binding.rs: `Ent(4, -1)` is us, `Ent(4, -2)` the opponents).
const PLAYER: u16 = 4;

/// One logged read for the input line.
fn input_json(i: &taclang::inputs::Input, w: &World, e: &Enums) -> Value {
    let mut v = json!({"kind": i.kind.word(), "name": &*i.name,
                       "value": i.value.as_ref().map_or(Value::Null, |x| show_input(x, w, e))});
    if !i.args.is_empty() {
        v["args"] = Value::Array(i.args.iter().map(|x| show_input(x, w, e)).collect());
    }
    if i.depth > 0 {
        v["depth"] = json!(i.depth);
    }
    if i.value.is_none() {
        v["fault"] = json!(true);
    }
    v
}

/// Reads `--trace-values NAMES`: `NAME[,NAME...]`, each a parameterless define or query of the texts; duplicates are
/// dropped, an empty one is refused like `--log-inputs` (an unknown name is not: `set_trace_values` warns, it does not
/// refuse).
pub fn parse_trace_values(spec: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if !out.iter().any(|n| n == part) {
            out.push(part.to_string());
        }
    }
    if out.is_empty() {
        return Err("--trace-values: no form named (NAME[,NAME...])".into());
    }
    Ok(out)
}

pub struct Runtime {
    pub program: Program,
    pub world: World,
    pub facts: Facts,
    /// The resources' spending (taclang::spend): updated at each full think before the reactions.
    pub floats: Floats,
    enums: Enums,
    /// Each form's place in the arbiter's order between equal priorities: the loop tree's (each loop in the tree's
    /// order, its forms in its written order); the texts' order where the texts have no tree.
    order: BTreeMap<String, usize>,
    /// That order as `--check` lists it: a line per loop (empty without a loop tree).
    pub order_listing: Vec<String>,
    /// The stops the ended tasks' `ends stop` left for the next full think's arbiter.
    end_stops: Vec<EndStop>,
    loops: Vec<LoopState>,
    /// The orders of the previous think: (unit, place) and the form that gave each, to name a refusal's form.
    last_orders: Vec<(i64, Option<(i64, i64)>)>,
    last_rules: Vec<String>,
    spacing: i64,
    pub thinks: u64,
    pub orders_sent: u64,
    pub faults: u64,
    /// The forms in the order they are named for the trace's header.
    pub form_names: Vec<String>,
    pub loop_names: Vec<String>,
    /// The micro layer: frames per micro tick (`None`: no micro loop, the bridge is not asked for micro states), the
    /// holds, each unit's last micro order by kind (for the repeats), the rules of the orders sent per message `seq`,
    /// the micro ticks' sum since the last full think, and the counts.
    pub micro_frames: Option<i64>,
    micro_reach: f64,
    hold_frames: i64,
    /// How long a task waits for a dodging member, in frames (`host.tasks_dodge_wait_s`, default 6 s, read as
    /// `host.micro_hold_s` is).
    dodge_frames: i64,
    repeat_frames: i64,
    same_milli: i64,
    pub micro_hold: BTreeMap<i64, Hold>,
    pub full_hold: BTreeMap<i64, Hold>,
    last_micro: BTreeMap<(i64, &'static str), (Order, i64)>,
    sent_rules: BTreeMap<i64, Vec<String>>,
    pub micro_sum: MicroSum,
    pub micro_ticks: u64,
    pub micro_orders: u64,
    /// Which decisions log their inputs (`None`: none, the default).
    pub log_inputs: Option<LogInputs>,
    /// The second program and its questions (`--explain`; `None`: none, the default).
    explain: Option<Box<explain::Explain>>,
    /// The threads a full think's decide phase evaluates its forms on (`--decide-threads N`; `DECIDE_THREADS` by
    /// default; 1: one after another). The decisions are the same: every form reads the world as the phase found it,
    /// and the results are taken in the forms' order (`decide_forms`).
    pub decide_threads: usize,
    /// The full thinks whose phase 2a read its `give by` keys and classes from the decide threads (`give_keys_par`),
    /// and those whose traced values were evaluated there (`trace_values_par`).
    pub keys_parallel: u64,
    pub values_parallel: u64,
    /// The caller sends a full think's orders before it writes the think's record (main's early send) and reads the
    /// traced values then (`later_values`): a full think keeps its cache and assessment for them instead of evaluating
    /// them itself, so the engine does not wait for values only the trace reads. Off (the default, and with a model
    /// link or `--no-early-send`): the think evaluates them.
    pub values_after_send: bool,
    later: Option<(taclang::compile::ThinkCache, Option<Assessment>)>,
    /// A full think's record is handed to the seed's writer thread as its parts (`ThinkOut::parts`) instead of being
    /// built here as one `Value` and serialized by the caller. Off (the sync path, `--sync-record`): `ThinkOut::record`
    /// holds the built line. The trace's bytes are the same.
    pub record_parts: bool,
    /// The assess batches and due levels evaluated on several threads, and those evaluated again in order after a
    /// parallel attempt (a draw, a missed metric, or a state read across a write).
    pub assess_parallel: u64,
    pub assess_fallback: u64,
    pub due_parallel: u64,
    pub due_fallback: u64,
    /// The decide phases whose forms ran on several threads, and those evaluated again in order after a draw without
    /// `once` or a metric not yet read (`decide_forms`).
    pub decide_parallel_phases: u64,
    pub decide_again_phases: u64,
    /// The forms evaluated a second time, by themselves, after wanting a way map of `walk_clear` on a thread beside
    /// the others (`decide_forms`).
    pub decide_way_forms: u64,
    /// Each form's wall time in the last full think's decide phase (ns): the threads take the costliest first. It
    /// orders the work only, never the results.
    form_ns: BTreeMap<String, u64>,
    /// The names of the parameterless defines and queries `--trace-values` traces on every think's line (`None`: off,
    /// the default).
    pub trace_values: Option<Vec<String>>,
    /// The running goal instances that hold units.
    pub holdings: Vec<Holding>,
    /// The loops per element's instances and this think's handoff lines (`host.handover`); off by default.
    pub handover_on: bool,
    pub insts: crate::insts::Insts,
    /// The handovers waiting for the next full think: the informs to mark as facts (the fact's id, its values) for
    /// `host.inform_s` (seconds), and the loops `for self` woken (a request addressed to them, an inform they wake on)
    /// with their due reason. The texts' fact ids by name.
    pub pending_informs: Vec<(u16, Vec<Val>)>,
    pub pending_wakes: BTreeMap<usize, String>,
    pub inform_s: i64,
    pub fact_ids: BTreeMap<String, u16>,
    /// The first N full thinks only take in their state (the world's memory; `--quiet-thinks N`): no reaction, no form,
    /// no order. A decision case's earlier states.
    pub quiet: u64,
    /// Ask the bridge for our kills out of sight as `gone` (`config`'s `kills_gone`; `host.kills_gone`); off by
    /// default.
    pub kills_gone: bool,
    /// Ask the bridge for the features it sees every so many states, those with at least that much metal
    /// (`host.features_every`, `host.features_min_metal`); `None` (the default): never.
    pub features: Option<(i64, f64)>,
    /// Ask the bridge for the map's terrain once, in cells of about this many elmos (a multiple of 16;
    /// `host.terrain_cell`); 0: never.
    pub terrain_cell: i64,
    /// The factories whose production runs by their queue: their entries and what they were last fed; the queue's
    /// length and feed (units).
    pub production: BTreeMap<i64, Production>,
    production_len: i64,
    production_feed: i64,
    /// The units a model's group order holds, with the order's name (the live model link): the arbiter refuses every
    /// order that would change such a unit's queue unless its form is one of `model_safe` (the texts' retreat and
    /// repair). Empty without the model: nothing changes.
    pub model_held: BTreeMap<i64, String>,
    pub model_safe: Vec<String>,
    /// How many texts' orders the model's holds refused (the trace's stats).
    pub model_refused: u64,
    /// The units a texts' form named by `bar.mo_yield_form_<form>` ordered in this think although a model order held
    /// them, with the form:
    /// `ModelLink::update_orders` hands them to the texts.
    pub model_yielded: Vec<(i64, String)>,
    /// The model's orders given with `take`: the texts' forms named by `bar.mo_yield_form_<form>` do not take their
    /// units back while they run (`model_take_keeps`).
    pub model_take: std::collections::BTreeSet<String>,
}

/// One entry of a factory's production queue: a unit type and how many (`None`: every free place up to the queue's
/// length), the entry's priority, the think it was first added, the form that owns it and that form's rank (priority,
/// order in the texts), and whether its form sorted it first.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub ty: usize,
    pub n: Option<i64>,
    pub prio: u8,
    pub since: i64,
    pub owner: String,
    pub rank: (u8, usize),
    pub first: bool,
}

/// A factory's production queue as the host keeps it: its entries, and the units it was last told to make (the first
/// `feed` units of the merge).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Production {
    pub entries: Vec<Entry>,
    pub fed: Vec<usize>,
}

/// One queue action a granted candidate gave this think, with its form's name and rank.
struct QueueFx {
    form: String,
    rank: (u8, usize),
    prio: u8,
    op: taclang::ast::QueueOp,
    at: Val,
    item: Option<Val>,
    n: Option<i64>,
}

/// One squad command a granted candidate gave this think, with its form's name: taken in at the end of the think, in
/// the arbiter's order.
struct SquadFx {
    form: String,
    change: Change,
    /// The granted candidate's priority: a task squad's members' owner priority where its squad tactic has no
    /// `priority`.
    priority: u8,
}

/// The orders that set a unit's state, besides the fire state: among them the engine's WAIT (`pause`), an aircraft's
/// auto-repair level, the cloak wish, a launcher's stockpile, and whether an idle aircraft flies or lands.
fn sets_state(o: &Order) -> bool {
    matches!(
        o.cmd,
        "move_state"
            | "on_off"
            | "repeat"
            | "priority"
            | "wait"
            | "auto_repair"
            | "cloak"
            | "stockpile"
            | "idle_mode"
            | "self_destruct"
            | "trajectory"
            | "conversion"
    )
}

/// An order that changes no queue (the game's set-target, a fire state and the other states): it claims only its own
/// kind of the unit, holds nothing, and leaves the unit's micro steps.
fn keeps_queue(o: &Order) -> bool {
    matches!(o.cmd, "set_target" | "cancel_target" | "fire_state") || sets_state(o) || overlay(o)
}

/// An overlay: a hold command of the micro layer or a unit's clock. It claims only its own kind of the unit, holds
/// nothing, is refused by no hold of either layer, is never a repeat, and may join any other order to the unit in the
/// same think.
pub fn overlay(o: &Order) -> bool {
    o.cmd.starts_with("micro_")
}

/// The point `at` and the radius above 0 of an area order.
fn area_of(args: &[(Option<String>, Val)], cmd: &str) -> Result<((i64, i64), i64), String> {
    let at = arg(args, "at")
        .and_then(binding::xz)
        .ok_or(format!("{cmd}: no point `at`"))?;
    let r = arg(args, "radius").and_then(Val::num).unwrap_or(0) / MILLI;
    if r <= 0 {
        return Err(format!("{cmd}: an area needs a `radius` above 0"));
    }
    Ok((at, r))
}

/// The point an argument names.
fn point_arg(args: &[(Option<String>, Val)], label: &str) -> Result<(i64, i64), String> {
    arg(args, label)
        .and_then(binding::xz)
        .ok_or(format!("no point `{label}`"))
}

/// The unit of ours an argument names.
fn own_arg(args: &[(Option<String>, Val)], label: &str) -> Result<i64, String> {
    match arg(args, label) {
        Some(Val::Ent(k, id)) if *k == OWN => Ok(*id),
        other => Err(format!("no unit of ours in {other:?}")),
    }
}

/// The enemy unit an argument names.
fn enemy_arg(args: &[(Option<String>, Val)], label: &str) -> Result<i64, String> {
    match arg(args, label) {
        Some(Val::Ent(k, id)) if *k == ENEMY => Ok(*id),
        other => Err(format!("no enemy unit in {other:?}")),
    }
}

/// An order's `radius` where one is given: above 0.
fn radius_arg(args: &[(Option<String>, Val)], cmd: &str) -> Result<Option<i64>, String> {
    let Some(v) = arg(args, "radius") else {
        return Ok(None);
    };
    let r = v.num().ok_or(format!("{cmd}: `radius` is no number"))? / MILLI;
    if r <= 0 {
        return Err(format!("{cmd}: a `radius` is above 0"));
    }
    Ok(Some(r))
}

/// A flag argument (`active: 1`, `high: 0`): any number but 0, or a condition that holds, is on; missing: `default`.
fn flag(args: &[(Option<String>, Val)], label: &str, default: bool) -> bool {
    match arg(args, label) {
        None => default,
        Some(Val::Bool(b)) => *b,
        Some(Val::Num(n)) => *n != 0,
        Some(_) => default,
    }
}

/// The kind of an order for the micro layer's repeats: a move (also a step), a target (also an attack), or its command.
fn repeat_kind(o: &Order) -> &'static str {
    match o.cmd {
        "move" => "move",
        "set_target" | "attack" => "target",
        c => c,
    }
}

/// Does a micro order repeat an earlier one: the same command and target, and a point within `same_milli`?
fn same_order(a: &Order, b: &Order, same_milli: i64) -> bool {
    a.cmd == b.cmd
        && a.front == b.front
        && a.queue == b.queue
        && a.target == b.target
        && a.state == b.state
        && a.count == b.count
        && a.remove == b.remove
        && a.feature == b.feature
        && a.radius == b.radius
        && match (a.at, b.at) {
            (Some(p), Some(q)) => crate::world::dist_milli(p, q) <= same_milli,
            (None, None) => true,
            _ => false,
        }
}

/// The definitions of the kind `host.micro_units` names (its code): a unit's, a group's, or those with a capability; a
/// role or no kind is refused.
pub fn micro_defs_of(code: i64) -> Result<BTreeSet<String>, String> {
    let k = crate::kinds::Kinds::builtin();
    let i = (code - 1).max(0) as usize;
    match (code > 0).then(|| k.kinds.get(i)).flatten() {
        Some(crate::kinds::Kind::Unit(d)) => Ok([d.clone()].into_iter().collect()),
        Some(crate::kinds::Kind::Group(ds)) => Ok(ds.clone()),
        Some(crate::kinds::Kind::Cap(c)) => Ok(k
            .caps
            .iter()
            .filter(|(_, cs)| cs.contains(c))
            .map(|(d, _)| d.clone())
            .collect()),
        _ => Err("host.micro_units: the name of a unit, group or capability kind (kinds.tacl) was expected".into()),
    }
}

/// A reading's value as the trace prints it.
fn show_reading(v: Option<i64>) -> Value {
    v.map_or(Value::Null, |n| show(&Val::Num(n)))
}

/// The terrain's cell when the texts' parameters do not name `host.terrain_cell` (elmos; 0: never asked).
pub const TERRAIN_CELL_DEFAULT: f64 = 16.0;

/// A `host.*` value of the parameters, else its default.
fn param(params: &BTreeMap<String, f64>, key: &str, default: f64) -> f64 {
    params.get(key).copied().unwrap_or(default)
}

/// `param`, in thousandths, never below 0.
fn param_milli(params: &BTreeMap<String, f64>, key: &str, default: f64) -> i64 {
    (param(params, key, default) * 1000.0).round().max(0.0) as i64
}

fn param_steps(p: &BTreeMap<String, f64>, key: &str, default: i64) -> i64 {
    p.get(key).map_or(default, |v| v.round() as i64)
}

/// A loop's cycle in seconds (1 where the parameter is not named).
fn cycle_s_of(p: &BTreeMap<String, f64>, key: &str) -> f64 {
    p.get(key).copied().unwrap_or(1.0)
}

/// Is a loop of `cycle` seconds with phase `off` in its phase at `now`? Always where the cycle is one second.
fn phase_ok(cycle: i64, off: i64, now: i64) -> bool {
    cycle <= 1 || now.rem_euclid(cycle) == off.rem_euclid(cycle)
}

/// A keyed instance's stagger offset: its loop's phase plus a deterministic hash of its key, modulo the cycle, so
/// instances spawned in one think spread over the loop's cycle.
fn inst_offset(l: &LoopState, key: &Val) -> i64 {
    if l.cycle <= 1 {
        return 0;
    }
    let s = show(key).to_string();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (l.stagger + (h % l.cycle as u64) as i64) % l.cycle
}

/// A think's phase in the time profile (the `prof` feature; nothing without it).
#[cfg(feature = "prof")]
type Ph = taclang::prof::Scope<'static>;
#[cfg(not(feature = "prof"))]
type Ph = ();

/// The wall-time log of the full thinks' phases (`TACL_BAR_WALL=FILE`, any build; none without it): one line a full
/// think, `{"frame", "ph": [[phase, µs], ...]}`, the phases in their order and the pieces `hscope` names (`h:NAME`)
/// after them. It only reads the clock and writes that file.
fn wall_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static F: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> =
        std::sync::OnceLock::new();
    F.get_or_init(|| {
        let p = std::env::var_os("TACL_BAR_WALL")?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .ok()
            .map(std::sync::Mutex::new)
    })
    .as_ref()
}

#[derive(Default)]
struct WallLog {
    cur: Option<(&'static str, std::time::Instant)>,
    sums: Vec<(String, u64)>,
}

thread_local! {
    static WALL: std::cell::RefCell<WallLog> = std::cell::RefCell::new(WallLog::default());
}

/// The wall log's phase change (a full think's; `update` starts a think's line afresh).
fn wall_phase(micro: bool, name: &'static str) {
    if micro || wall_file().is_none() {
        return;
    }
    let now = std::time::Instant::now();
    WALL.with(|w| {
        let mut w = w.borrow_mut();
        if name == "update" {
            *w = WallLog::default();
        } else if let Some((n, t0)) = w.cur.take() {
            let us = now.duration_since(t0).as_micros() as u64;
            w.sums.push((n.to_string(), us));
        }
        w.cur = Some((name, now));
    });
}

/// Counts for the wall log (any thread): the `give by` keys phase 2a evaluated on the threads (`n:keys`) and in its
/// choices (`n:keys_seq`). Counted only while the log is on.
pub(crate) static WALL_KEYS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static WALL_KEYS_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Counts one of the wall log's counts where the log is on.
pub(crate) fn wall_count(c: &std::sync::atomic::AtomicU64) {
    if wall_file().is_some() {
        c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The wall log's line of a full think, written at its end.
fn wall_flush(micro: bool, frame: i64) {
    let Some(f) = wall_file().filter(|_| !micro) else {
        return;
    };
    let now = std::time::Instant::now();
    let mut sums = WALL.with(|w| {
        let mut w = w.borrow_mut();
        if let Some((n, t0)) = w.cur.take() {
            let us = now.duration_since(t0).as_micros() as u64;
            w.sums.push((n.to_string(), us));
        }
        std::mem::take(&mut w.sums)
    });
    for (n, c) in [("n:keys", &WALL_KEYS), ("n:keys_seq", &WALL_KEYS_SEQ)] {
        sums.push((
            n.to_string(),
            c.swap(0, std::sync::atomic::Ordering::Relaxed),
        ));
    }
    // (a piece timed many times a think is summed, at its first place)
    let mut merged: Vec<(String, u64)> = Vec::new();
    for (n, us) in sums {
        match merged.iter_mut().find(|m| m.0 == n) {
            Some(m) => m.1 += us,
            None => merged.push((n, us)),
        }
    }
    let line = json!({"frame": frame, "ph": merged});
    if let Ok(mut f) = f.lock() {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

/// A piece the wall log times inside its phase (`hscope` in a build without the profile).
#[cfg(not(feature = "prof"))]
pub(crate) struct NoScope(&'static str, std::time::Instant);

#[cfg(not(feature = "prof"))]
impl Drop for NoScope {
    fn drop(&mut self) {
        let us = self.1.elapsed().as_micros() as u64;
        WALL.with(|w| w.borrow_mut().sums.push((format!("h:{}", self.0), us)));
    }
}

/// Ends the open phase and starts the next (`p` a full think's, `n` a micro think's).
#[inline]
fn next_phase(p: &mut Option<Ph>, _micro: bool, _name: &'static str) {
    *p = None;
    wall_phase(_micro, _name);
    #[cfg(feature = "prof")]
    {
        *p = Some(taclang::prof::Scope::new(
            if _micro { b'n' } else { b'p' },
            _name,
        ));
    }
}

/// A piece of a phase in the time profile (category `h`, inside its phase's scope; the `prof` feature only, nothing
/// without it): the due phase's and the arbiter's sequential parts by name.
#[cfg(feature = "prof")]
#[inline]
pub(crate) fn hscope(name: &'static str) -> Option<taclang::prof::Scope<'static>> {
    Some(taclang::prof::Scope::new(b'h', name))
}
/// (A build without the profile: the piece in the wall log where it is on, else nothing.)
#[cfg(not(feature = "prof"))]
#[inline]
pub(crate) fn hscope(name: &'static str) -> Option<NoScope> {
    wall_file().map(|_| NoScope(name, std::time::Instant::now()))
}

fn fault_text(f: &Fault) -> String {
    format!("line {}: {}", f.line, f.msg)
}

/// A value as the trace prints it.
pub fn show(v: &Val) -> Value {
    match v {
        Val::Num(n) => {
            if n % MILLI == 0 {
                json!(n / MILLI)
            } else {
                json!(*n as f64 / MILLI as f64)
            }
        }
        Val::Bool(b) => json!(b),
        Val::Ent(k, _) if *k == binding::POINT => {
            let (x, z) = binding::xz(v).unwrap_or((0, 0));
            json!([x, z])
        }
        Val::Ent(k, id) if *k == OWN => json!(format!("unit {id}")),
        Val::Ent(k, id) if *k == ENEMY => json!(format!("enemy {id}")),
        Val::Ent(k, id) if *k == SQUAD => json!(format!("squad {id}")),
        Val::Ent(k, id) if *k == binding::KIND => json!(format!(
            "kind {}",
            crate::kinds::Kinds::builtin()
                .names
                .get(*id as usize)
                .map_or("?", String::as_str)
        )),
        Val::Ent(k, id) => json!(format!("{k}:{id}")),
        Val::Tuple(t) => Value::Array(t.iter().map(show).collect()),
        Val::Set(s) => Value::Array(s.iter().map(show).collect()),
        Val::None => Value::Null,
    }
}

fn arg<'a>(args: &'a [(Option<String>, Val)], label: &str) -> Option<&'a Val> {
    args.iter()
        .find(|(l, _)| l.as_deref() == Some(label))
        .map(|(_, v)| v)
}

/// A form's count of instances, its first decisions and its fault, for the trace's decisions.
type FormStat = (usize, Vec<Value>, Option<String>);
/// The reads the decision-input log kept of a form, and how many more there were.
type FormInputs = (Vec<taclang::inputs::Input>, usize);
/// The units granted to a child, by holder: the claim's tag and the units.
type Grants = BTreeMap<String, (Value, Vec<i64>)>;
/// A unit that leaves a task or joins one with a candidate's claims: the unit, the task it leaves, the task it joins,
/// the case a member was taken under (a policy's `rescues`, `yields to` or `lends`, the granting ancestor's `taken
/// back`, else the priority rule's `priority`), and the tag a member of the claiming task held before a life claim
/// re-tagged it; none with the tasks off.
type TaskMove = (i64, Option<u32>, Option<u32>, &'static str, Option<String>);

/// What the phases of one think pass on: the state's place and time, the events, the think's cache, the candidates and
/// the parts of the trace's record.
#[derive(Default)]
struct Think {
    micro: bool,
    now: i64,
    frame: i64,
    /// The think's versioned cache, shared by its phases: a zero-argument query computed in an early phase is read
    /// again in a later one while the marks and claims it read stand still, and re-evaluated where they changed.
    kept_all: taclang::compile::ThinkCache,
    events: Vec<Event>,
    rejected: Vec<Value>,
    /// The loops `for self` woken by a request or an inform.
    wakes_now: BTreeMap<usize, String>,
    /// The resources that became unspent: each with its value.
    floating: Vec<(String, Val)>,
    /// The units that leave their squads at the think's end: the unit, to whom, and why.
    host_releases: Vec<(i64, String, String)>,
    cands: Vec<Cand>,
    due: Vec<bool>,
    due_insts: Vec<u32>,
    assessment: Option<Assessment>,
    eval: Vec<Eval>,
    form_stats: BTreeMap<String, FormStat>,
    /// The decision-input log: the reads of the forms `--log-inputs` names.
    form_inputs: BTreeMap<String, FormInputs>,
    /// The instances of goals that hand out units, and those goals.
    offers: Vec<Offer>,
    evaluated: BTreeSet<String>,
    alloc_refused: Vec<(String, String)>,
    inform_marks: Vec<Value>,
    squads_rec: Vec<Value>,
    spend_rec: Vec<Value>,
    reaction_rec: Vec<Value>,
    decisions: Vec<Value>,
    events_rec: Vec<Value>,
    loops_rec: Vec<Value>,
    orient_rec: Vec<Value>,
    alloc_rec: Vec<Value>,
    tasks_rec: Vec<Value>,
}

/// What the arbiter keeps over the candidates of one think.
#[derive(Default)]
struct Arbiter {
    /// What is claimed, and by which form.
    claimed: BTreeMap<String, String>,
    orders: Vec<Order>,
    order_rec: Vec<Value>,
    /// The patients each repairer got from the holds granted in this think, and those that left it.
    tick_patients: BTreeMap<i64, i64>,
    tick_freed: BTreeMap<i64, i64>,
    granted_by: BTreeMap<String, Vec<usize>>,
    refusals: BTreeMap<String, BTreeMap<String, usize>>,
    pending_marks: Vec<Effect>,
    chosen: BTreeMap<String, Vec<Value>>,
    suppressed_total: u64,
    /// The queue actions of the granted candidates, and their forms.
    queue_fx: Vec<QueueFx>,
    queued_forms: BTreeSet<String>,
    /// The squad commands of the granted candidates, and their forms.
    squad_fx: Vec<SquadFx>,
    squad_forms: BTreeSet<String>,
    /// The forms granted claims on single units.
    claim_forms: BTreeSet<String>,
    /// The starts of the granted candidates (tactic, key, anew, form), in the arbiter's order: applied after its last
    /// candidate (`apply_starts`).
    starts: Vec<(String, Val, bool, String)>,
    /// The candidates whose orders the `together` rewrite sent to their task's gather point: the form's stat key ->
    /// how many orders (the decision's `together: "regroup (N far)"`).
    together_far: BTreeMap<String, usize>,
    /// The units held, for the other goals: unit -> (holder, its priority).
    held_by: BTreeMap<i64, (String, u8)>,
    /// The holdings' units another form took, and the orders sent for a holding.
    released: Vec<((String, Val), i64)>,
    alloc_sent: Vec<((String, Val), Order)>,
    /// The requests answered in this think (one answer per request and think).
    answered: BTreeSet<u32>,
}

/// What one candidate asks for, gathered effect by effect before it is granted.
#[derive(Default)]
struct Granting<'a> {
    cand_starts: Vec<(String, Val, bool)>,
    /// The members its task's `task_release` lets go.
    cand_releases: Vec<i64>,
    /// Its builds given `to:` a task: factory, type, the task, priority.
    cand_builds: Vec<(i64, usize, u32, u8)>,
    /// Its claims' and orders' policy decisions on tasks' members.
    cand_pol: PolicyOut,
    /// Its orders the `together` rewrite sent to its task's gather point.
    cand_together_far: usize,
    plan: Vec<(Order, u16)>,
    refused: Vec<String>,
    marks: Vec<&'a Effect>,
    suppressed: u64,
    cand_queue: Vec<QueueFx>,
    cand_squad: Vec<(Change, Vec<String>)>,
    /// Its claims on single units the owner table grants with it: unit, owner, the owner it takes the unit from.
    cand_claims: Vec<Taken>,
    /// The units of those a claim `life: 1` granted (a re-tag of a member is a new join).
    cand_life: BTreeSet<i64>,
    cand_answers: Vec<Answer>,
    /// Orders that repeat what the unit does already: not sent, the unit still claimed.
    repeats: Vec<Order>,
}

/// A granted candidate and the think's place in time.
#[derive(Clone, Copy)]
struct Grantee<'c> {
    c: &'c Cand,
    now: i64,
    frame: i64,
}

/// What the end of a think hands to its record.
struct ThinkEnd {
    refusal_kinds: BTreeMap<String, u64>,
    input_lines: Vec<Value>,
    production_rec: Vec<Value>,
    marks_rec: Vec<Value>,
    assess_rec: Vec<Value>,
}

/// A loop per element's set (`None`: its instances are started) and element name; `None`: a loop `for self`.
type Keyed = Option<(Option<taclang::tree::SpawnSet>, String)>;

/// The world a runtime starts with: the settings the parameters give it.
fn world_of(program: &Program, params: &BTreeMap<String, f64>) -> Result<World, String> {
    let mut world = World::new(
        param_steps(params, "host.memory_s", 60),
        param_steps(params, "host.ordered_s", 60),
    );
    world.counters = Arc::new(Counters::builtin()?);
    world.counter_cover = param(params, "host.counter_cover", 1.0);
    world.counter_towers = param(params, "host.counter_towers", 1.0);
    // buildings remembered longer (default: as long as any enemy), and when they count as gone.
    world.building_memory =
        param_steps(params, "host.building_memory_s", world.memory).max(world.memory);
    world.building_check =
        (param(params, "host.building_check_elmos", 250.0) * 1000.0).round() as i64;
    // the metal clusters' range, the draws' seed (`--seed` overrides it).
    world.cluster_range = param_milli(params, "host.cluster_elmos", 360.0);
    // the second cluster set's range; how long `--unit-memory until_seen_gone` keeps a unit at most; the `hurt`
    // event only for texts that answer it.
    world.cluster2_range = param_milli(params, "host.cluster2_elmos", 1500.0);
    world.unit_memory = param_steps(params, "host.unit_memory_s", 1200).max(1);
    // the threat-costed paths' grid cell and the share of an enemy commander's threat they count.
    world.path_cell = param(params, "host.path_cell_elmos", 64.0).round().max(8.0) as i64;
    world.path_comm_share = param(params, "host.path_comm_share", 1.0).max(0.0);
    world.raise_hurt = program.reactions.values().any(|r| r.event == "hurt")
        || program
            .tree
            .as_ref()
            .is_some_and(|t| t.loops.iter().any(|l| l.wakes.iter().any(|w| w == "hurt")));
    world.seed = params
        .get("host.seed")
        .map_or(0, |v| v.round() as i64 as u64);
    // the micro units, a kind's name (a unit, a group or a capability of the kinds table).
    if let Some(code) = params.get("host.micro_units") {
        world.micro_defs = micro_defs_of(code.round() as i64)?;
    }
    // the bar.* parameters for `type_param` (a per-type parameter read by an enum value's name).
    world.type_params = params
        .iter()
        .filter(|(k, _)| k.starts_with("bar."))
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    // the seen age's cell: off at 0
    world.seen.grid.cell = param_steps(params, "host.seen_cell_elmos", 0).max(0);
    world.kind_param_fields = crate::world::kind_param_fields(&world.type_params);
    // and every host.micro_units_* parameter's kind too (the micro units are their union).
    for (key, code) in params.range("host.micro_units_".to_string()..) {
        if !key.starts_with("host.micro_units_") {
            break;
        }
        world.micro_defs.extend(micro_defs_of(code.round() as i64)?);
    }
    // ... and the enemy projectiles within this many elmos of them (the dodge)
    world.micro_projectiles = param(params, "host.micro_projectiles_elmos", 0.0).max(0.0);
    Ok(world)
}

/// The loop a decision form places itself in (`in L`): it runs there, never in `rest`.
fn placed_in(program: &Program, name: &str) -> Option<String> {
    program
        .rules
        .get(name)
        .and_then(|r| r.in_loop.clone())
        .or_else(|| program.goals.get(name).and_then(|g| g.in_loop.clone()))
}

/// What a loop spawns, and how: a loop per element needs `host.handover`, a task `host.tasks`.
fn check_spawns(t: &TreeLoop, handover: bool, tasks: bool) -> Result<(), String> {
    for s in &t.spawns {
        match &s.how {
            SpawnFor::Once => {}
            SpawnFor::Each(_) if handover => {}
            SpawnFor::Each(_) => {
                return Err(format!(
                    "loop {}: a loop per element (`spawn ... {} for q(self)`, line {}) needs `host.handover = 1`",
                    t.name, s.name, s.line
                ))
            }
            // A started loop needs `host.tasks`; with it on, the loop is a task loop (its instances are
            // started in the arbiter, not here).
            SpawnFor::Started if tasks => {}
            SpawnFor::Started => {
                return Err(format!(
                    "the tactic {} is a task (`for started`), which needs host.tasks = 1 (this host)",
                    s.name
                ))
            }
            SpawnFor::Params(_) => {
                return Err(format!(
                    "loop {}: this host spawns `for self` and `for q(self)` only (line {})",
                    t.name, s.line
                ))
            }
        }
    }
    Ok(())
}

/// The first task clause a tactic has, by its word (`program.task_wants`: a `wants` compiled as a goal).
fn task_clause(program: &Program, t: &TreeLoop) -> Option<&'static str> {
    if t.grouped {
        Some("grouped")
    } else if t.rescues {
        Some("rescues")
    } else if t.yields != TaskYields::Default || !t.yields_never_to.is_empty() {
        Some("yields")
    } else if t.lends.is_some() {
        Some("lends")
    } else if t.pace.is_some() {
        Some("pace")
    } else if t.leaves.is_some() {
        Some("leaves")
    } else if t.together.is_some() {
        Some("together")
    } else if t.hands.is_some() {
        Some("hands")
    } else if t.ends_stop.is_some() {
        Some("ends stop")
    } else if t.soft {
        Some("soft")
    } else if t.takes_free {
        Some("takes free")
    } else if t.trims {
        Some("trims")
    } else if program.task_wants.contains_key(&t.name) {
        Some("wants")
    } else {
        None
    }
}

/// A loop per element's set and element name (a task loop has no set: its instances are started); `None`: the loop
/// is one `for self`.
fn keyed_of(tree: &Tree, parent: Option<usize>, t: &TreeLoop) -> Result<Keyed, String> {
    let spawned_by = parent.and_then(|p| {
        tree.loops[p]
            .spawns
            .iter()
            .find(|s| s.name == t.name)
            .map(|s| (p, s))
    });
    Ok(match spawned_by {
        Some((p, s)) if matches!(s.how, SpawnFor::Each(_) | SpawnFor::Started) => {
            // A started loop has no set: its instances are started
            let started = s.how == SpawnFor::Started;
            let set = if started { None } else { s.set.clone() };
            if set.is_none() && !started {
                return Err(format!(
                    "loop {}: the set of `spawn ... {} for ...` (line {}) does not lower: {}",
                    tree.loops[p].name,
                    t.name,
                    s.line,
                    s.set_error.clone().unwrap_or_default()
                ));
            }
            // (A loop per element runs under a loop `for self`, and spawns nothing itself.)
            let parent_keyed = tree.loops[p].name != tree.loops[0].name
                && tree.loops.iter().any(|g| {
                    g.spawns.iter().any(|x| {
                        x.name == tree.loops[p].name
                            && matches!(x.how, SpawnFor::Each(_) | SpawnFor::Started)
                    })
                });
            if parent_keyed || !t.spawns.is_empty() {
                return Err(format!(
                    "loop {}: a loop per element is spawned by a loop `for self` and spawns no loop itself (this host; line {})",
                    t.name, s.line
                ));
            }
            let q = match &s.how {
                SpawnFor::Each(q) => q.clone(),
                SpawnFor::Started => "started".to_string(),
                _ => String::new(),
            };
            Some((set, q))
        }
        _ => None,
    })
}

/// The forms a loop runs, in the order they are evaluated in: the texts' (a draw's counts follow it). The arbiter's
/// order between equal priorities is the loop tree's (`arbiter_order`), not this one.
fn loop_forms(
    program: &Program,
    t: &TreeLoop,
    decision: &[&String],
    named: &BTreeSet<&str>,
    order: &BTreeMap<String, usize>,
) -> Vec<String> {
    let mut forms = Vec::new();
    for r in &t.runs {
        if r == "rest" {
            forms.extend(
                decision
                    .iter()
                    .filter(|n| !named.contains(n.as_str()) && placed_in(program, n).is_none())
                    .map(|n| (*n).clone()),
            );
        } else if program.goals.contains_key(r) || program.rules.contains_key(r) {
            forms.push(r.clone());
        }
    }
    // the forms placed `in` it
    for n in decision {
        if placed_in(program, n).as_deref() == Some(t.name.as_str()) && !forms.contains(*n) {
            forms.push((*n).clone());
        }
    }
    forms.sort_by_key(|n| order.get(n).copied().unwrap_or(usize::MAX));
    forms
}

/// The state one loop of the tree starts in (`index`: how many stand before it).
fn loop_state(
    program: &Program,
    params: &BTreeMap<String, f64>,
    t: &TreeLoop,
    index: usize,
    parent: Option<usize>,
    keyed: Keyed,
    forms: Vec<String>,
) -> Result<LoopState, String> {
    // A cycle shorter than the step (one second): a micro loop. In a full think it is due every think.
    let cycle_s = cycle_s_of(params, &t.cycle);
    let micro = cycle_s > 0.0 && cycle_s < 1.0;
    if keyed.is_some() {
        if micro {
            return Err(format!(
                "loop {}: a loop per element runs at the full thinks only (its cycle {cycle_s} s is shorter than the step)",
                t.name
            ));
        }
        // (A goal that hands out units holds them per goal instance; per loop instance is not built.)
        if let Some(g) = forms
            .iter()
            .find(|n| program.goals.get(*n).is_some_and(|g| g.allocates()))
        {
            return Err(format!(
                "loop {}: the goal {g} hands out units (`wants`): not in a loop per element (this host)",
                t.name
            ));
        }
    }
    let record_spec = match (&t.record, &program.situations) {
        (Some(spec), Some(plan)) => Some(RecordSpec {
            kinds: spec
                .kinds
                .iter()
                .filter_map(|k| plan.kind_index(k))
                .collect(),
            every: spec.every,
            keep: spec.keep,
            max: spec.max.unwrap_or(plan.record_max),
        }),
        _ => None,
    };
    let record = record_spec.as_ref().map(RecordSpec::start);
    let cycle_steps = (cycle_s.round() as i64).max(1);
    Ok(LoopState {
        keyed,
        record_spec,
        name: t.name.clone(),
        level: t.word.word(),
        cycle: cycle_steps,
        stagger: if cycle_steps > 1 {
            (index as i64) % cycle_steps
        } else {
            0
        },
        parent,
        running: parent.is_none(),
        last_run: None,
        alive: t.alive.clone(),
        outcomes: t.outcomes.clone(),
        wakes: t.wakes.clone(),
        forms,
        micro,
        cycle_frames: ((cycle_s * 30.0).round() as i64).max(1),
        record,
    })
}

/// The task loops in the store: a loop spawned `for started` or written `grouped`, its policy data copied
/// from its `TreeLoop` (`priority`, `rescues`, `lends` as read at load; `yields` names to loop indices, a
/// name no loop of the tree has left out: the checker refuses a name that is no loop, and a loop the root
/// does not reach never claims).
fn task_loops(program: &Program, tree: &Tree, world: &mut World) {
    for (li, t) in tree.loops.iter().enumerate() {
        let started = tree.loops.iter().any(|p| {
            p.spawns
                .iter()
                .any(|s| s.name == t.name && matches!(s.how, SpawnFor::Started))
        });
        if !started && !t.grouped {
            continue;
        }
        let at = |names: &[String]| -> Vec<usize> {
            names
                .iter()
                .filter_map(|n| tree.loops.iter().position(|x| &x.name == n))
                .collect()
        };
        let yields = match &t.yields {
            TaskYields::Default => crate::tasks::Yields::Default,
            TaskYields::Never => crate::tasks::Yields::Never,
            TaskYields::To(names) => crate::tasks::Yields::To(at(names)),
            TaskYields::Only(names) => crate::tasks::Yields::Only(at(names)),
        };
        // the names that are no loop: rules and goals (the checker refuses others)
        let yield_forms: Vec<String> = match &t.yields {
            TaskYields::To(names) | TaskYields::Only(names) => names
                .iter()
                .filter(|n| !tree.loops.iter().any(|x| &x.name == *n))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        // the loops its `yields ... when` names with a key; every `when`'s
        let cond_yields = t.yield_when.as_ref().map_or_else(Vec::new, |w| {
            w.groups().flat_map(|g| at(&g.names)).collect()
        });
        // `soft except`, `soft until`, `yields never to`
        let soft_except = at(&t.soft_except);
        if t.soft && !soft_except.is_empty() {
            world.owners.soft_except.insert(li, soft_except);
        }
        let never_to = at(&t.yields_never_to);
        let never_forms: Vec<String> = t
            .yields_never_to
            .iter()
            .filter(|n| !tree.loops.iter().any(|x| &x.name == *n))
            .cloned()
            .collect();
        world.tasks.loops.insert(
            li,
            crate::tasks::TaskLoop {
                started,
                priority: t.priority,
                yields,
                lends: t.lends,
                yield_forms,
                soft: t.soft,
                cond_yields,
                left_read: t.left_read,
                soft_until: t.soft && t.soft_until.is_some(),
                never_to,
                never_forms,
            },
        );
        world.tasks.by_name.insert(t.name.clone(), li);
        // a squad tactic: its missions' values -> this loop (the checker refuses a mission of two tactics,
        // a name that is no enum value, a tactic not started)
        if started {
            for mission in &t.squad_missions {
                if let Some(i) = program.enum_code(mission) {
                    world.tasks.squad_loops.insert(Val::Ent(ENUM_KIND, i), li);
                }
            }
        }
    }
    // The `task_via` values by their `via` word, found by name once here (as `task_member_tag` finds
    // `task_member` per claim): `joined_grant`, and so on.
    for (via, name) in [
        ("grant", "joined_grant"),
        ("claim", "joined_claim"),
        ("alloc", "joined_alloc"),
        ("build", "joined_build"),
        ("handed", "joined_handed"),
    ] {
        if let Some(i) = program.enum_code(name) {
            world.tasks.via_values.insert(via, Val::Ent(ENUM_KIND, i));
        }
    }
}

/// Every decision form runs in some loop, and no reaction is placed in a loop per element.
fn check_forms_run(
    program: &Program,
    parsed: &[Parsed],
    decision: &[&String],
    loops: &[LoopState],
    handover: bool,
) -> Result<(), String> {
    // Which decision forms a loop runs; one no loop runs is refused below.
    let ran: BTreeSet<String> = loops.iter().flat_map(|l| l.forms.iter().cloned()).collect();
    // A form placed `in` a loop the tree does not reach does not run.
    let loose: Vec<String> = decision
        .iter()
        .filter(|n| !ran.contains(n.as_str()) && placed_in(program, n).is_none())
        .map(|n| (*n).clone())
        .collect();
    // Reactions answer for the player: none is placed in a loop per element.
    if handover {
        for p in parsed {
            let Ok(f) = &p.form else { continue };
            if f.kind != FormKind::Reaction {
                continue;
            }
            if let Some(at) = taclang::compile::in_loop(f) {
                if loops.iter().any(|x| x.name == at && x.keyed.is_some()) {
                    return Err(format!(
                        "reaction {}: placed `in {at}`, a loop per element: a reaction answers for the player, never per element",
                        f.name
                    ));
                }
            }
        }
    }
    // A decision form no loop runs is refused: it would never run, without a word.
    if !loose.is_empty() {
        let what = |n: &str| {
            if program.goals.contains_key(n) {
                "goal"
            } else {
                "rule"
            }
        };
        return Err(format!(
            "placed in no loop: {} (no loop's `runs` names it, it has no `in` and it stands below no loop's heading, and no loop runs `rest`): name it in a loop's `runs` or place it `in` a loop",
            loose
                .iter()
                .map(|n| format!("{} {n}", what(n)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// The arbiter's order between equal priorities: the loop tree's (`arb`: each loop in the tree's order, its forms in
/// its written order); a reaction stands with the loop it is placed `in` (after that loop's forms), else with the
/// root; every other form after them, in the texts' order (none of them gives a candidate). Answers each form's
/// place, and `--check`'s listing of it, a line per loop.
fn arbiter_places(
    tree: &Tree,
    arb: &[(String, Vec<String>)],
    parsed: &[Parsed],
    texts_order: &[String],
) -> (BTreeMap<String, usize>, Vec<String>) {
    let mut order_listing: Vec<String> = Vec::new();
    let mut file_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut reaction_in: BTreeMap<String, Option<String>> = BTreeMap::new();
    for p in parsed {
        let Ok(f) = &p.form else { continue };
        file_of.entry(f.name.as_str()).or_insert(p.path.as_str());
        if f.kind == FormKind::Reaction {
            reaction_in.insert(f.name.clone(), taclang::compile::in_loop(f));
        }
    }
    let mut seq: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (i, (lname, fs)) in arb.iter().enumerate() {
        let mut group: Vec<String> = Vec::new();
        for f in fs {
            if seen.insert(f.clone()) {
                seq.push(f.clone());
                group.push(f.clone());
            }
        }
        let mut reactions: Vec<String> = Vec::new();
        for n in texts_order {
            let here = match reaction_in.get(n) {
                Some(Some(at)) => at == lname,
                Some(None) => i == 0,
                None => false,
            };
            if here && seen.insert(n.clone()) {
                seq.push(n.clone());
                reactions.push(n.clone());
            }
        }
        // the forms it runs that its `runs` list does not name (`rest`, `in`) and their files: their order
        // among them is the texts' (files by name), so the listing names more than one file
        let Some(t) = tree.loops.iter().find(|t| t.name == *lname) else {
            continue;
        };
        let mut files: Vec<&str> = group
            .iter()
            .chain(&reactions)
            .filter(|f| !t.runs.contains(f))
            .filter_map(|f| file_of.get(f.as_str()).copied())
            .collect();
        files.sort();
        files.dedup();
        let note = if files.len() > 1 {
            format!(
                " [placed by `rest` or `in` from {} files: {}]",
                files.len(),
                files.join(", ")
            )
        } else {
            String::new()
        };
        let mut line = format!(
            "{} {} ({}): {}",
            i + 1,
            lname,
            t.word.word(),
            group.join(", ")
        );
        if !reactions.is_empty() {
            line.push_str(&format!("; reactions: {}", reactions.join(", ")));
        }
        line.push_str(&note);
        order_listing.push(line);
    }
    for n in texts_order {
        if seen.insert(n.clone()) {
            seq.push(n.clone());
        }
    }
    let places = seq.into_iter().enumerate().map(|(i, n)| (n, i)).collect();
    (places, order_listing)
}

/// The owner table's settings, for a version that opts in: a group mission's priority
/// (`host.group_prio_<mission>`, by the mission's enum code), each tag's priority and the loops' parents.
fn set_owners(
    world: &mut World,
    params: &BTreeMap<String, f64>,
    enums: &Enums,
    parsed: &[Parsed],
    loops: &[LoopState],
) {
    world.owners.on = true;
    for (i, name) in &enums.names {
        if let Some(p) = params.get(&format!("host.group_prio_{name}")) {
            world
                .owners
                .group_prio
                .insert(*i, p.round().clamp(0.0, 4.0) as u8);
        }
    }
    // each tag's priority: the highest among the forms whose `claims unit(..., as: TAG)` names it, and among
    // the tactics whose members carry it (`wants ... as: TAG`)
    for p in parsed {
        let Ok(f) = &p.form else { continue };
        let prio = f.priority().unwrap_or(4);
        for cl in &f.clauses {
            let taclang::ast::C::Claims(cs) = &cl.c else {
                continue;
            };
            for x in cs.iter().filter(|x| x.name == "unit") {
                for a in x.args.iter().filter(|a| a.label.as_deref() == Some("as")) {
                    if let taclang::ast::Expr::Path { parts, .. } = &a.e {
                        if let [tag] = &parts[..] {
                            let e = world.owners.tag_prio.entry(tag.clone()).or_insert(prio);
                            *e = (*e).min(prio);
                            let cs = world.owners.tag_claimers.entry(tag.clone()).or_default();
                            if !cs.contains(&f.name) {
                                cs.push(f.name.clone());
                            }
                        }
                    }
                }
            }
        }
        // a tactic's member tag takes the tactic's priority (`prio`, as its allocation counts it: the compiled
        // goal's, P4 where none is written); `tag_claimers` is not touched
        if f.kind == FormKind::Tactic {
            for cl in &f.clauses {
                let taclang::ast::C::Wants(taclang::ast::Wants::Some { alts, .. }) = &cl.c else {
                    continue;
                };
                for w in alts {
                    if let Some(tag) = &w.tag {
                        let e = world.owners.tag_prio.entry(tag.clone()).or_insert(prio);
                        *e = (*e).min(prio);
                    }
                }
            }
        }
    }
    // the loops' parents, for the grants' reads (held_by_child)
    world.owners.loop_parents = loops.iter().map(|l| l.parent).collect();
}

/// A report a loop informs with no fact of its name is refused: the texts are wrong, not the game.
fn check_informs(loops: &[LoopState], fact_ids: &BTreeMap<String, u16>) -> Result<(), String> {
    for lp in loops {
        let Some(o) = &lp.outcomes else { continue };
        let informs = o
            .cont
            .iter()
            .flat_map(|c| c.informs.iter())
            .chain(o.aborts.iter().flat_map(|a| a.informs.iter()))
            .chain(o.changes.iter().flat_map(|c| c.informs.iter()));
        for i in informs {
            if !fact_ids.contains_key(&i.report) {
                return Err(format!(
                    "loop {}: `inform {}(...)` needs a fact named {} (the parent's fact the inform marks)",
                    lp.name, i.report, i.report
                ));
            }
        }
    }
    Ok(())
}

/// The loops of the texts' tree, as they start.
fn loops_of_tree(
    program: &Program,
    params: &BTreeMap<String, f64>,
    tree: &Tree,
    decision: &[&String],
    order: &BTreeMap<String, usize>,
) -> Result<Vec<LoopState>, String> {
    let named: BTreeSet<&str> = tree
        .loops
        .iter()
        .flat_map(|t| t.runs.iter().map(String::as_str))
        .collect();
    let (handover, tasks) = (handover_on(params), tasks_on(params));
    let mut loops = Vec::new();
    for t in &tree.loops {
        let parent = tree
            .loops
            .iter()
            .position(|p| p.spawns.iter().any(|s| s.name == t.name));
        check_spawns(t, handover, tasks)?;
        // A tactic with any task clause (its `TreeLoop` fields, and its `wants` compiled as a goal) is refused here
        // with `host.tasks` off; the clauses the binding's subset does not list are refused by check 51 at load
        // first, this reaches what it lists.
        if !tasks && t.word == FormKind::Tactic {
            if let Some(word) = task_clause(program, t) {
                return Err(format!(
                    "the tactic {} is a task (`{word}`), which needs host.tasks = 1 (this host)",
                    t.name
                ));
            }
        }
        let keyed = keyed_of(tree, parent, t)?;
        let forms = loop_forms(program, t, decision, &named, order);
        let state = loop_state(program, params, t, loops.len(), parent, keyed, forms)?;
        loops.push(state);
    }
    Ok(loops)
}

/// The one loop of texts without a loop tree: every decision form, every think.
fn no_loop(program: &Program, texts_order: &[String]) -> LoopState {
    let all: Vec<String> = texts_order
        .iter()
        .filter(|n| program.goals.contains_key(*n) || program.rules.contains_key(*n))
        .cloned()
        .collect();
    LoopState {
        name: "(no loop)".into(),
        level: "none",
        cycle: 1,
        stagger: 0,
        parent: None,
        running: true,
        last_run: None,
        alive: None,
        outcomes: None,
        wakes: Vec::new(),
        forms: all,
        micro: false,
        cycle_frames: 30,
        record: None,
        keyed: None,
        record_spec: None,
    }
}

/// An offer as the allocation orders it: its goal, its running holding, the margin that holding adds to its score
/// and its place.
struct Pre<'g> {
    goal: &'g taclang::compile::Goal,
    running: Option<usize>,
    margin: i64,
    place: Option<(i64, i64)>,
}

/// What the choice of one offer's units reads: the world, the host, the holdings as they stood, who holds each unit
/// and where each holding's offer stands in the order.
struct Pool<'a> {
    w: &'a World,
    ctx: &'a Ctx<'a>,
    host: &'a dyn taclang::compile::Host,
    old: &'a [Holding],
    held: BTreeMap<i64, usize>,
    rank_of_holding: BTreeMap<usize, usize>,
}

impl Pool<'_> {
    /// The units one offer takes: `None` beyond its `pick`, none below its `min`.
    fn choose(
        &self,
        o: &Offer,
        p: &Pre,
        rank: usize,
        taken: &BTreeMap<i64, usize>,
        granted: i64,
    ) -> Result<Option<Vec<i64>>, Fault> {
        let (g, inst, host) = (p.goal, &o.inst, self.host);
        let pick = g.pick(host, inst)?;
        if pick.is_some_and(|n| granted >= n) {
            return Ok(None);
        }
        let max = g.max_units(host, inst)?.map(|m| m.max(0) as usize);
        let cand = self.candidates(o, p, rank, taken)?;
        self.hand_out(g, inst, max, &cand).map(Some)
    }

    /// The units this offer may take, with their keys: (its own, give key, distance, id), sorted.
    fn candidates(
        &self,
        o: &Offer,
        p: &Pre,
        rank: usize,
        taken: &BTreeMap<i64, usize>,
    ) -> Result<Vec<(bool, i64, i64, i64)>, Fault> {
        let (g, inst) = (p.goal, &o.inst);
        let mut cand: Vec<(bool, i64, i64, i64)> = Vec::new();
        for (&u, unit) in &self.w.units {
            // A squad's unit is the squad's (a squad tactic's member too): never handed out.
            if taken.contains_key(&u) || !unit.done || self.w.squad_of_unit(u).is_some() {
                continue;
            }
            let own = p.running.is_some_and(|h| self.held.get(&u) == Some(&h));
            if !own {
                if let Some(&h) = self.held.get(&u) {
                    let later = self.rank_of_holding.get(&h).is_some_and(|&r| r > rank);
                    let offered = self.rank_of_holding.contains_key(&h);
                    if !(later || (!offered && inst.priority < self.old[h].priority)) {
                        continue;
                    }
                }
            }
            let mut fits = false;
            for (_, kind, _) in &inst.wants {
                if self
                    .ctx
                    .unit_of_kind(u, kind)
                    .map_err(|msg| Fault { line: 0, msg })?
                {
                    fits = true;
                    break;
                }
            }
            if !fits {
                continue;
            }
            let Some(key) = g.give_by(self.host, inst, &Val::Ent(OWN, u))? else {
                continue;
            };
            let d = match (g.has_give_by(), p.place) {
                (false, Some(at)) => crate::world::dist_milli(at, (unit.x, unit.z)),
                _ => 0,
            };
            cand.push((!own, key, d, u));
        }
        cand.sort_unstable();
        Ok(cand)
    }

    /// The units of the candidates the offer takes, part by part of its `wants`; none where that is below its `min`.
    fn hand_out(
        &self,
        g: &taclang::compile::Goal,
        inst: &GoalInst,
        max: Option<usize>,
        cand: &[(bool, i64, i64, i64)],
    ) -> Result<Vec<i64>, Fault> {
        let role = inst.wants.first().map(|w| w.0.clone()).unwrap_or_default();
        let mut chosen: Vec<i64> = Vec::new();
        let full = |chosen: &Vec<i64>| max.is_some_and(|m| chosen.len() >= m);
        let fits = |u: i64, kind: &str| self.ctx.unit_of_kind(u, kind).unwrap_or(false);
        // Fixed counts, each part in turn: its own units first, then the others, in the order above.
        for (_, kind, n) in inst.wants.iter().filter(|w| w.2 != UNTIL_COUNT) {
            let mut got = 0;
            for &(_, _, _, u) in cand {
                if got >= *n || full(&chosen) {
                    break;
                }
                if !chosen.contains(&u) && fits(u, kind) {
                    chosen.push(u);
                    got += 1;
                }
            }
        }
        // `until`: the units it holds of those kinds, then more until the condition holds.
        let until: Vec<&str> = inst
            .wants
            .iter()
            .filter(|w| w.2 == UNTIL_COUNT)
            .map(|w| w.1.as_str())
            .collect();
        let mut satisfied = true;
        if !until.is_empty() {
            let of_until = |u: i64| until.iter().any(|k| fits(u, k));
            for &(other, _, _, u) in cand {
                if !other && !full(&chosen) && !chosen.contains(&u) && of_until(u) {
                    chosen.push(u);
                }
            }
            let set = |c: &Vec<i64>| {
                let mut v: Vec<Val> = c.iter().map(|&u| Val::Ent(OWN, u)).collect();
                v.sort();
                Val::Set(Arc::new(v))
            };
            let pool: Vec<i64> = cand
                .iter()
                .filter(|c| c.0 && !chosen.contains(&c.3) && of_until(c.3))
                .map(|c| c.3)
                .collect();
            let mut pool = pool.into_iter();
            // (Its `min` is a floor, at least one unit: a condition that holds with fewer still gets that
            // many.)
            let floor = if g.min_wants() {
                1
            } else {
                inst.min.max(1) as usize
            };
            loop {
                let holds = g.until_holds(self.host, inst, &role, &set(&chosen))? == Some(true);
                if holds && chosen.len() >= floor {
                    satisfied = true;
                    break;
                }
                satisfied = holds;
                if full(&chosen) {
                    break;
                }
                match pool.next() {
                    Some(u) => chosen.push(u),
                    None => break,
                }
            }
        }
        let need = if g.min_wants() {
            inst.wants
                .iter()
                .filter(|w| w.2 != UNTIL_COUNT)
                .map(|w| w.2)
                .sum()
        } else {
            inst.min
        };
        if chosen.is_empty() || (chosen.len() as i64) < need || (g.min_wants() && !satisfied) {
            return Ok(Vec::new());
        }
        Ok(chosen)
    }
}

/// The holdings not offered this think keep their units, less those taken from them.
fn kept_holdings(old: &[Holding], pre: &[Option<Pre>], preempted: &BTreeSet<i64>) -> Vec<Holding> {
    let offered: BTreeSet<usize> = pre.iter().flatten().filter_map(|p| p.running).collect();
    old.iter()
        .enumerate()
        .filter(|(h, _)| !offered.contains(h))
        .map(|(_, x)| {
            let mut x = x.clone();
            x.units.retain(|u| !preempted.contains(u));
            x
        })
        .filter(|x| !x.units.is_empty())
        .collect()
}

/// A host that notes the dependency classes one parallel frame reads: every call the inner host's, and the classes a
/// binding query, a fact or a cache hit (`dep_note`, `dep_end`) read gathered in `mask`. The assess and due phases
/// evaluate their frames against the state the phase found, then apply the results in the loops' order; a frame that read
/// `DEP_STATE` or `DEP_FORM` after an earlier frame's result writes that state (an instance's end, a handover) would
/// have read the written state in order, so the phase is evaluated again in order instead. One frame at a time
/// on its thread, so the mask is a `Cell`.
struct TrackHost<'a> {
    inner: &'a dyn Host,
    mask: std::cell::Cell<u8>,
}

impl TrackHost<'_> {
    fn note(&self, m: u8) {
        self.mask.set(self.mask.get() | m);
    }
}

impl Host for TrackHost<'_> {
    fn inner(&self) -> Option<&dyn Host> {
        Some(self.inner)
    }
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.note(binding::read_class(id));
        self.inner.query(id, args)
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        self.inner.field(obj, id)
    }
    fn fact(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.note(taclang::compile::DEP_FACTS);
        self.inner.fact(id, args)
    }
    fn now(&self) -> i64 {
        self.inner.now()
    }
    fn instance(&self, goal: &str, key: &Val) -> (bool, Option<i64>) {
        self.inner.instance(goal, key)
    }
    fn dep_end(&self) -> u8 {
        let m = self.inner.dep_end();
        self.note(m);
        m
    }
    fn dep_note(&self, mask: u8) {
        self.note(mask);
        self.inner.dep_note(mask)
    }
    fn fact_since(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.note(taclang::compile::DEP_FACTS);
        self.inner.fact_since(id, args)
    }
    /// The task reads (`started_s()`, `live`, ...): the inner host's, noting the state class as the binding's own reads
    /// do (an earlier frame's end writes the store).
    fn task(
        &self,
        read: taclang::compile::TaskRead,
        loop_name: &str,
        key: Option<&Val>,
    ) -> Result<Val, String> {
        self.note(taclang::compile::DEP_STATE);
        self.inner.task(read, loop_name, key)
    }
}

/// A constraint's host in the arbiter: every call the inner host's (the think's cache where it is on), but a frame of
/// its own for the values that read the evaluating form (`instance_frame`: a cached value that read `DEP_FORM` is
/// neither served to it nor kept from it). A constraint has no evaluating loop, so a form's grants, requests or task
/// read for another loop must not answer it, nor its read answer a form. Every other value is shared both ways, served
/// while the classes it read stand still (the claims the arbiter takes move the state's counter, the marks wait for the
/// act phase).
struct ApartHost<'a> {
    inner: &'a dyn Host,
}

impl Host for ApartHost<'_> {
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
    fn instance_frame(&self) -> bool {
        true
    }
}

/// `n` frames on `threads` threads (this one among them), each taking the next index of a queue: `f(i)` at its own
/// place, taken in index order by the caller, as `decide_parallel` does for forms.
fn run_parallel<R: Send, F: Fn(usize) -> R + Sync>(n: usize, threads: usize, f: F) -> Vec<R> {
    let threads = threads.min(n).max(1);
    if threads == 1 || n == 0 {
        return (0..n).map(&f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let idx: Vec<usize> = (0..n).collect();
    let work = || {
        let mut done: Vec<(usize, R)> = Vec::new();
        while let Some(&i) = idx.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            done.push((i, crate::terrain::in_parallel(|| f(i))));
        }
        done
    };
    let mut slots: Vec<Option<R>> = (0..n).map(|_| None).collect();
    std::thread::scope(|s| {
        let others: Vec<_> = (1..threads).map(|_| s.spawn(&work)).collect();
        let mut put = |done: Vec<(usize, R)>| {
            for (i, r) in done {
                slots[i] = Some(r);
            }
        };
        put(work());
        for t in others {
            put(t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
    });
    slots
        .into_iter()
        .map(|s| s.expect("every frame evaluated"))
        .collect()
}

/// Did a frame that read the state (`DEP_STATE`/`DEP_FORM`) run after a frame whose result writes it, in application
/// order? Then the batch was read against a state that order would have changed already, and it is evaluated again in
/// order.
/// A loop's `continue while` as read and as a truth (an error: true, another value: false); `None`: it has none.
type Alive = Option<(Result<Val, Fault>, Option<bool>)>;
/// A loop's outcome: its kind and its reason; `None`: the loop has no outcomes.
type LoopResult = Option<(String, String)>;
/// An instance's `continue while`, its outcome (kind, reason, what it frees) and the whole of it for the handovers.
type InstResult = (
    Alive,
    Option<(String, String, Vec<String>)>,
    Option<outcome::AssessResult>,
);

/// A due instance, as its assess reads it.
struct DueInst {
    id: u32,
    li: usize,
    key: Val,
    own_events: Vec<String>,
}

fn read_alive(alive: Option<Result<Val, Fault>>) -> Alive {
    alive.map(|a| {
        let truth = match &a {
            Ok(Val::Bool(b)) => *b,
            Ok(_) => false,
            Err(_) => true,
        };
        (a, Some(truth))
    })
}

fn read_after_write(reads: &[u8], writes: &[bool]) -> bool {
    let mut wrote = false;
    for (m, w) in reads.iter().zip(writes) {
        if wrote && m & (taclang::compile::DEP_STATE | taclang::compile::DEP_FORM) != 0 {
            return true;
        }
        wrote |= *w;
    }
    false
}

impl Runtime {
    pub fn new(l: Loaded) -> Result<Runtime, String> {
        let program = l.program;
        let enums = Enums::new(&program.enums)?;
        let params = program.params.clone();
        let mut world = world_of(&program, &params)?;
        // The forms' order: the texts' (files by name, forms as written) where the texts have no loop tree; the loop
        // tree's where they have one (below)
        let mut order: BTreeMap<String, usize> = BTreeMap::new();
        for (i, n) in l.order.iter().enumerate() {
            order.insert(n.clone(), i);
        }
        // `--check`'s listing of the arbiter's order, a line per loop
        let mut order_listing: Vec<String> = Vec::new();
        let loops = if let Some(tree) = &program.tree {
            let decision: Vec<&String> = l
                .order
                .iter()
                .filter(|n| program.goals.contains_key(*n) || program.rules.contains_key(*n))
                .collect();
            // each loop's forms in the arbiter's order: the loops depth-first over the spawn lists, each loop's forms
            // in its written order
            let decision_names: Vec<String> = decision.iter().map(|n| (*n).clone()).collect();
            let placed = |n: &str| placed_in(&program, n);
            let arb = taclang::tree::arbiter_order(tree, &decision_names, &placed);
            let loops = loops_of_tree(&program, &params, tree, &decision, &order)?;
            if tasks_on(&params) {
                task_loops(&program, tree, &mut world);
            }
            check_forms_run(&program, &l.parsed, &decision, &loops, handover_on(&params))?;
            (order, order_listing) = arbiter_places(tree, &arb, &l.parsed, &l.order);
            loops
        } else {
            vec![no_loop(&program, &l.order)]
        };
        let mut form_names: Vec<String> = l
            .order
            .iter()
            .filter(|n| {
                program.goals.contains_key(*n)
                    || program.rules.contains_key(*n)
                    || program.reactions.contains_key(*n)
                    || program.constraints.contains_key(*n)
            })
            .cloned()
            .collect();
        form_names.dedup();
        let loop_names = loops.iter().map(|l| l.name.clone()).collect();
        // The micro layer: on only where a micro loop runs forms.
        let fastest = loops
            .iter()
            .filter(|l| l.micro && !l.forms.is_empty())
            .map(|l| l.cycle_frames)
            .min();
        let micro_frames = fastest.map(|f| {
            params
                .get("host.micro_frames")
                .map_or(f, |v| v.round() as i64)
                .max(1)
        });
        let frames = |key: &str, default: f64| {
            ((params.get(key).copied().unwrap_or(default) * 30.0).round() as i64).max(1)
        };
        let micro_reach = param(&params, "host.micro_reach_elmos", 200.0);
        world.reach = micro_reach;
        world.fight_link = param(&params, "host.fight_link_elmos", 400.0);
        world.hit_memory = frames("host.hit_memory_s", 5.0);
        if owners_on(&params) {
            set_owners(&mut world, &params, &enums, &l.parsed, &loops);
        }
        // The store is on with `host.tasks` (its loops were filled above, with the tree).
        world.tasks.on = tasks_on(&params);
        // The texts' facts by name (an inform marks the fact named like its report); a report a loop informs with no
        // such fact is refused (the texts are wrong, not the game).
        let fact_ids: BTreeMap<String, u16> = l
            .facts
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i as u16))
            .collect();
        if handover_on(&params) {
            world.board.on = true;
            world.board.place_reach_milli =
                (param(&params, "host.place_reach_elmos", 600.0) * 1000.0).round() as i64;
            check_informs(&loops, &fact_ids)?;
        }
        Ok(Runtime {
            micro_frames,
            micro_reach,
            hold_frames: frames("host.micro_hold_s", 1.0),
            dodge_frames: frames("host.tasks_dodge_wait_s", 6.0),
            repeat_frames: frames("host.micro_repeat_s", 1.0),
            same_milli: (param(&params, "host.micro_same_elmos", 48.0) * 1000.0) as i64,
            micro_hold: BTreeMap::new(),
            full_hold: BTreeMap::new(),
            last_micro: BTreeMap::new(),
            sent_rules: BTreeMap::new(),
            micro_sum: MicroSum::default(),
            micro_ticks: 0,
            micro_orders: 0,
            log_inputs: None,
            explain: None,
            decide_threads: DECIDE_THREADS,
            keys_parallel: 0,
            values_parallel: 0,
            values_after_send: false,
            later: None,
            record_parts: false,
            assess_parallel: 0,
            assess_fallback: 0,
            due_parallel: 0,
            due_fallback: 0,
            decide_parallel_phases: 0,
            decide_again_phases: 0,
            decide_way_forms: 0,
            form_ns: BTreeMap::new(),
            trace_values: None,
            holdings: Vec::new(),
            handover_on: handover_on(&params),
            insts: Default::default(),
            pending_informs: Vec::new(),
            pending_wakes: BTreeMap::new(),
            inform_s: param_steps(&params, "host.inform_s", 2).max(1),
            fact_ids,
            quiet: 0,
            kills_gone: params.get("host.kills_gone").is_some_and(|v| *v > 0.0),
            features: params
                .get("host.features_every")
                .filter(|v| **v > 0.0)
                .map(|v| {
                    (
                        v.round().max(1.0) as i64,
                        param(&params, "host.features_min_metal", 1.0),
                    )
                }),
            terrain_cell: param(&params, "host.terrain_cell", TERRAIN_CELL_DEFAULT)
                .round()
                .max(0.0) as i64,
            production: BTreeMap::new(),
            production_len: param_steps(&params, "host.production_len", 100).max(1),
            production_feed: param_steps(&params, "host.production_feed", 5).max(1),
            spacing: param_steps(&params, "host.spacing_elmos", 0),
            program,
            world,
            facts: Facts::default(),
            floats: Floats::default(),
            enums,
            order,
            order_listing,
            end_stops: Vec::new(),
            loops,
            last_orders: Vec::new(),
            last_rules: Vec::new(),
            thinks: 0,
            orders_sent: 0,
            faults: 0,
            form_names,
            loop_names,
            model_held: BTreeMap::new(),
            model_safe: Vec::new(),
            model_refused: 0,
            model_yielded: Vec::new(),
            model_take: Default::default(),
        })
    }

    /// Why a micro step must yield to the model's order holding its unit, or None: a unit
    /// whose model order's posture is trade (`World::model_posture` 2) and that has a goal (`World::model_goal`) is not
    /// stepped more than `bar.mo_away_elmos` (default 80: a dodge's 70-elmo step always passes) farther from that goal
    /// than it stands. Steps toward or across the goal pass, so do every unit's steps without such an order.
    pub fn model_keeps(&self, o: &Order) -> Option<String> {
        let w = &self.world;
        if w.model_posture.get(&o.unit).copied() != Some(2) {
            return None;
        }
        let (Some(goal), Some(to), Some(u)) =
            (w.model_goal.get(&o.unit), o.at, w.units.get(&o.unit))
        else {
            return None;
        };
        let away_max = w.bar_param("bar.mo_away_elmos", 80.0);
        let d = |a: (i64, i64), b: (i64, i64)| {
            (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
        };
        let away = d(to, *goal) - d((u.x, u.z), *goal);
        if away <= away_max {
            return None;
        }
        let by = self.model_held.get(&o.unit).cloned().unwrap_or_default();
        Some(format!(
            "unit {} keeps the model's order ({by}): the step goes {away:.0} farther from its goal",
            o.unit
        ))
    }

    /// May the texts' form take a unit back from the model's order holding it (`bar.mo_yield_form_<form>` above 0)?
    pub fn model_yields_to(&self, form: &str) -> bool {
        let key = format!("bar.mo_yield_form_{form}");
        self.world.type_params.get(&key).is_some_and(|v| *v > 0.0)
    }

    /// Does the model's order `by`, given with `take`, keep its unit against a texts' form named by
    /// `bar.mo_yield_form_<form>`? Without it the order loses its units to the texts' forms within seconds. The safe
    /// forms (the retreat and repair of hurt units, `model_safe`) pass before this is asked, and the commander's own
    /// safety forms order only the commander, which no group order takes.
    pub fn model_take_keeps(&self, by: &str) -> bool {
        self.model_take.contains(by)
    }

    /// Whether a form may still order a unit the model holds: the safe forms' names, each a name or a prefix ending in
    /// `*` (the runner names the texts' retreat and repair forms).
    pub fn model_safe_form(&self, form: &str) -> bool {
        self.model_safe.iter().any(|p| match p.strip_suffix('*') {
            Some(pre) => form.starts_with(pre),
            None => form == p,
        })
    }

    /// The name of an enum value (a squad's mission) as text.
    pub fn enum_text(&self, v: &Val) -> String {
        match self.enum_name(v) {
            Value::String(s) => s,
            other => other.to_string(),
        }
    }

    /// The program back from a runtime whose session ended (`--serve`): the next session makes a fresh runtime from it.
    /// The program holds nothing a think changes (the per-think and per-player states live in the world and the
    /// runtime), so a runtime made from it decides as one made from a new compile.
    pub fn into_program(self) -> Program {
        self.program
    }

    /// Plays on with `p`, the same texts compiled with other parameter values (`compile_with`): the world, the loops,
    /// the holdings, the marks, the squads and the production queues stay. Refused when `p` has other forms or enum
    /// values (it was not compiled from the same texts). What `Runtime::new` read from the parameters (the host's own
    /// keys, the loops' cycles) stays as it was read.
    pub fn swap_program(&mut self, p: Program) -> Result<(), String> {
        let same = p.goals.keys().eq(self.program.goals.keys())
            && p.rules.keys().eq(self.program.rules.keys())
            && p.reactions.keys().eq(self.program.reactions.keys())
            && p.constraints.keys().eq(self.program.constraints.keys())
            && p.enums == self.program.enums;
        if !same {
            return Err("the recompiled texts have other forms or enum values".into());
        }
        // `type_param` reads the bar.* values from the world: a recompile with other values hands them on, so a model's
        // write of a per-type parameter reaches the micro table's lookups too.
        self.world.type_params = p
            .params
            .iter()
            .filter(|(k, _)| k.starts_with("bar."))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        self.world.kind_param_fields = crate::world::kind_param_fields(&self.world.type_params);
        self.program = p;
        Ok(())
    }

    /// Live edits: plays on with edited texts `l` (checked and compiled by `load_sources`, the same checks as at the
    /// start), from the next think. Unlike `swap_program` the forms may differ: forms may be added, removed or changed,
    /// and parameters added or changed. What survives the swap, and what is reset:
    ///
    /// - **kept as it is:** the world (units, enemies, memory and its tiers, the squads, the owner table's claims, the
    ///   production queues' factories, the terrain), the micro layer's holds, the counts, the model's holds;
    /// - **kept by name:** the marks and their starts (a fact the edit removed loses its marks: nothing reads it any
    ///   more); the loops' running state, last run and record (a loop the edit removed is gone, a new one starts as at
    ///   the start: running when it is a root); the goal instances' holdings (moved to their loop's new index; a
    ///   holding whose goal or loop the edit removed ends, its units free at the next think); the production queues'
    ///   entries (a removed form's entries go, the others' ranks follow the forms' new order);
    /// - **taken from the new texts:** the program, the forms' order, the loops (their forms and cycles), the
    ///   parameters the world reads per type (`type_params`), whether the `hurt` event is raised, the owner tags'
    ///   priorities;
    /// - **read once at the start, never changed here:** the host's own settings (`host.*`, which the editor refuses to
    ///   change), the micro cadence the bridge was asked for (a new micro loop runs at the full thinks only), the
    ///   features, the terrain cell.
    ///
    /// Refused (the running program stays): other enum values (the world's squad missions, unit classes and owner tags
    /// are enum values: a changed list would read them as other values). The report: forms added, removed and kept, the
    /// holdings and marks dropped.
    pub fn swap_texts(&mut self, l: Loaded) -> Result<Value, String> {
        if l.program.enums != self.program.enums {
            let old: BTreeSet<&String> = self.program.enums.iter().collect();
            let new: BTreeSet<&String> = l.program.enums.iter().collect();
            let added: Vec<&&String> = new.difference(&old).collect();
            let removed: Vec<&&String> = old.difference(&new).collect();
            return Err(format!(
                "the edited texts have other enum values (added {added:?}, removed {removed:?}, or reordered): the \
                 world's squad missions, classes and owner tags are enum values, so a changed list needs a new game"
            ));
        }
        // (the ids are in name order, as the facts are)
        let old_facts: Vec<String> = self.fact_ids.keys().cloned().collect();
        let new_facts = l.facts.clone();
        let fresh = Runtime::new(l)?;
        let old_forms: BTreeSet<String> = self.form_names.iter().cloned().collect();
        let new_forms: BTreeSet<String> = fresh.form_names.iter().cloned().collect();
        // the loops: each new loop takes the old one's state by name
        let mut old_loops = std::mem::take(&mut self.loops);
        let old_loop_names: Vec<String> = old_loops.iter().map(|l| l.name.clone()).collect();
        let mut loops = fresh.loops;
        for lp in &mut loops {
            if let Some(o) = old_loops.iter_mut().find(|o| o.name == lp.name) {
                lp.running = o.running;
                lp.last_run = o.last_run;
                let same_record = match (&lp.record, &o.record) {
                    (Some(a), Some(b)) => {
                        a.kinds == b.kinds
                            && a.every == b.every
                            && a.keep == b.keep
                            && a.max == b.max
                    }
                    _ => false,
                };
                if same_record {
                    lp.record = o.record.take();
                }
            }
        }
        let loops_gone: Vec<&String> = old_loop_names
            .iter()
            .filter(|n| !loops.iter().any(|l| &l.name == *n))
            .collect();
        // the holdings: by their loop's name; a removed goal or loop ends its holding
        let mut holdings_dropped = Vec::new();
        let holdings = std::mem::take(&mut self.holdings);
        for mut h in holdings {
            let lname = old_loop_names.get(h.looped).cloned().unwrap_or_default();
            let at = loops.iter().position(|l| l.name == lname);
            match at {
                Some(i) if fresh.program.goals.contains_key(&h.goal) => {
                    h.looped = i;
                    self.holdings.push(h);
                }
                _ => holdings_dropped.push(json!({"goal": h.goal, "key": show(&h.key), "units": h.units,
                                                   "why": "its goal or loop was removed by the edit"})),
            }
        }
        // the marks: by the fact's name
        let new_id: BTreeMap<&str, u16> = new_facts
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i as u16))
            .collect();
        let remap = |id: u16| -> Option<u16> {
            old_facts
                .get(id as usize)
                .and_then(|n| new_id.get(n.as_str()).copied())
        };
        let mut marks_dropped = 0usize;
        let marks = std::mem::take(&mut self.facts.marks);
        for ((id, args), until) in marks {
            match remap(id) {
                Some(n) => {
                    self.facts.marks.insert((n, args), until);
                }
                None => marks_dropped += 1,
            }
        }
        let started = std::mem::take(&mut self.facts.started);
        for ((id, args), s) in started {
            if let Some(n) = remap(id) {
                self.facts.started.insert((n, args), s);
            }
        }
        // the production queues: a removed form's entries go, the others' ranks follow the new order
        let mut entries_dropped = 0usize;
        for p in self.production.values_mut() {
            let before = p.entries.len();
            p.entries.retain(|e| new_forms.contains(&e.owner));
            entries_dropped += before - p.entries.len();
            for e in &mut p.entries {
                if let Some(i) = fresh.order.get(&e.owner) {
                    e.rank.1 = *i;
                }
            }
        }
        // the world: what it reads from the program
        self.world.type_params = fresh.world.type_params;
        self.world.kind_param_fields = fresh.world.kind_param_fields;
        self.world.raise_hurt = fresh.world.raise_hurt;
        if self.world.owners.on {
            self.world.owners.tag_prio = fresh.world.owners.tag_prio;
            self.world.owners.tag_claimers = fresh.world.owners.tag_claimers;
            self.world.owners.loop_parents = fresh.world.owners.loop_parents;
            self.world.owners.soft_except = fresh.world.owners.soft_except;
        }
        let added: Vec<&String> = new_forms.difference(&old_forms).collect();
        let removed: Vec<&String> = old_forms.difference(&new_forms).collect();
        let report = json!({"forms": fresh.form_names.len(), "forms_added": added, "forms_removed": removed,
                            "loops": loops.len(), "loops_removed": loops_gone,
                            "holdings_dropped": holdings_dropped, "marks_dropped": marks_dropped,
                            "facts_removed": old_facts.iter().filter(|f| !new_id.contains_key(f.as_str())).collect::<Vec<_>>(),
                            "production_entries_dropped": entries_dropped});
        self.program = fresh.program;
        self.order = fresh.order;
        self.order_listing = fresh.order_listing;
        // the stops waiting for the arbiter name loops by their old index
        self.end_stops.clear();
        // The loops per element's instances end with an edit (their loops' indices may have moved): the next think
        // spawns them again from their sets.
        let ids: Vec<u32> = self.insts.by_id.keys().copied().collect();
        for id in ids {
            self.insts.remove(id);
            self.world.board.end_inst(id);
        }
        self.fact_ids = fresh.fact_ids;
        self.pending_informs.clear();
        self.pending_wakes.clear();
        self.loops = loops;
        self.form_names = fresh.form_names;
        self.loop_names = fresh.loop_names;
        Ok(report)
    }

    /// What the host asks the bridge for in its `config` message: frames per micro tick and the reach (elmos beyond a
    /// fighter's weapon range); `None` when the texts have no micro loop.
    pub fn micro_config(&self) -> Option<(i64, i64)> {
        self.micro_frames
            .map(|f| (f, self.micro_reach.round() as i64))
    }

    /// Turns the decision-input log on for the named goals and rules (`--log-inputs`); a name that is no goal or rule
    /// of the texts refuses it.
    pub fn set_log_inputs(&mut self, l: LogInputs) -> Result<(), String> {
        let unknown: Vec<&String> = l
            .forms
            .keys()
            .filter(|n| {
                !self.program.goals.contains_key(*n) && !self.program.rules.contains_key(*n)
            })
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "--log-inputs: no goal or rule named {}",
                unknown
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        self.log_inputs = Some(l);
        Ok(())
    }

    /// Turns the traced values on for the named parameterless defines and queries (`--trace-values`); a name that is no
    /// such form does not refuse it: each such name is returned as a warning and its value is `null`.
    pub fn set_trace_values(&mut self, names: Vec<String>) -> Vec<String> {
        let warnings: Vec<String> = names
            .iter()
            .filter_map(|n| match self.program.defines.get(n) {
                None => Some(format!(
                    "--trace-values: no define or query named `{n}` in the texts: its value is null"
                )),
                Some(f) if f.arity() > 0 => Some(format!(
                    "--trace-values: `{n}` takes {} argument(s): only parameterless forms are traced, its value is null",
                    f.arity()
                )),
                Some(_) => None,
            })
            .collect();
        self.trace_values = Some(names);
        warnings
    }

    /// The traced values at the end of a think for the trace's `values`, or `None` where they are off (the think's line
    /// then has no `values` key at all). Each named form is called on `h`, the think's host at its end; a value of
    /// `none`, an unknown or parameterized name, and a fault all show as `null`, with a unit type as `type <name>` and
    /// a set of more than eight members as its size, as the decision-input log shows them.
    fn trace_values_json(&self, h: &dyn Host) -> Option<Value> {
        let names = self.trace_values.as_ref()?;
        let mut m = serde_json::Map::new();
        for n in names {
            m.insert(n.clone(), self.trace_value(h, n));
        }
        Some(Value::Object(m))
    }

    /// One traced value (`trace_values_json`'s): a parameterless define's value as the trace shows it, null for
    /// a fault or another name.
    fn trace_value(&self, h: &dyn Host, n: &str) -> Value {
        match self.program.defines.get(n) {
            Some(f) if f.arity() == 0 => f
                .call(h, &[])
                .map(|v| show_input(&v, &self.world, &self.enums))
                .unwrap_or(Value::Null),
            _ => Value::Null,
        }
    }

    /// (`values_after_send`) The last full think's traced values, read after its orders went out and before anything
    /// else reaches the runtime: the world, the marks, the think's cache and assessment stand as the think left them,
    /// so they are the values the think would have recorded. `None`: the think kept none (it evaluated them itself, it
    /// was a quiet or micro think, or no value is traced).
    pub fn later_values(&mut self) -> Option<Value> {
        let (kept, assessment) = self.later.take()?;
        let par = if self.par_frames(false) {
            self.trace_values_par(&kept, assessment.as_ref())
        } else {
            None
        };
        if par.is_some() {
            self.values_parallel += 1;
            return par;
        }
        self.reading(&kept, assessment.as_ref(), Vec::new(), |h| {
            self.trace_values_json(h)
        })
    }

    /// The traced values after the think on the decide threads, each in its own frame against the think's cache
    /// (`kept`) and its assessment, put in their names' order: the values `trace_values_json` gives one after another,
    /// since they only read (none writes what another reads). `None` (the caller evaluates them in order): a value drew
    /// without `once` (the draws are put back) or missed a frozen metric.
    fn trace_values_par(
        &self,
        kept: &taclang::compile::ThinkCache,
        assessment: Option<&Assessment>,
    ) -> Option<Value> {
        let names = self.trace_values.as_ref()?;
        let vals = self.attempt(assessment, || {
            run_parallel(names.len(), self.decide_threads, |i| {
                self.reading(kept, assessment, Vec::new(), |h| {
                    self.trace_value(h, &names[i])
                })
            })
        })?;
        Some(Value::Object(names.iter().cloned().zip(vals).collect()))
    }

    /// The loop tree for the trace's header.
    pub fn tree_json(&self) -> Value {
        Value::Array(
            self.loops
                .iter()
                .map(|l| {
                    let mut v = json!({"loop": l.name, "level": l.level, "cycle_s": l.cycle,
                           "parent": l.parent.map(|p| self.loops[p].name.clone()),
                           "wakes": l.wakes, "runs": l.forms, "continue_while": l.alive.is_some()});
                    if l.micro {
                        v["micro_frames"] = json!(l.cycle_frames);
                    }
                    if l.cycle > 1 {
                        v["stagger"] = json!(l.stagger);
                    }
                    if l.record.is_some() {
                        v["record"] = json!(true);
                    }
                    // a loop per element: the set it is keyed by
                    if let Some((set, q)) = &l.keyed {
                        // a started loop: `started`
                        v["spawn"] = if set.is_some() {
                            json!(format!("each {q}"))
                        } else {
                            json!(q)
                        };
                    }
                    // The root's spend thresholds and the forms that answer each float.
                    if l.parent.is_none() && !self.program.spends().is_empty() {
                        v["spend"] = self.spend_json();
                    }
                    v
                })
                .collect(),
        )
    }

    /// The root's spend policies: each resource, its kind, its trigger (`above` or `when`), its line, whether it has a
    /// reserve, and the forms that answer `unspent(R)` (check 71).
    pub fn spend_json(&self) -> Value {
        Value::Array(
            self.program
                .spends()
                .iter()
                .map(|s| {
                    let trigger = match s.trigger {
                        taclang::spend::Trigger::Above { .. } => "above",
                        taclang::spend::Trigger::When(_) => "when",
                    };
                    json!({"resource": s.resource, "kind": s.kind.word(), "trigger": trigger, "line": s.line,
                           "reserve": s.unless.is_some(),
                           "answered_by": self.program.answers.get(&s.resource).cloned().unwrap_or_default()})
                })
                .collect(),
        )
    }

    /// The game's spending for the trace's `stats` line (assess's evidence): per resource the seconds it was unspent,
    /// the seconds its trigger held while the reserve held, and the times it began; `None` without spend policies.
    pub fn floats_json(&self) -> Option<Value> {
        if self.program.spends().is_empty() {
            return None;
        }
        let mut m = serde_json::Map::new();
        for s in self.program.spends() {
            let f = self.floats.by.get(&s.resource).cloned().unwrap_or_default();
            m.insert(
                s.resource.clone(),
                json!({"unspent_s": f.unspent, "reserve_s": f.reserved, "times": f.episodes,
                       "unspent_now": f.since.is_some()}),
            );
        }
        Some(Value::Object(m))
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            w: &self.world,
            facts: &self.facts,
            enums: &self.enums,
        }
    }

    fn apply_mark(&mut self, e: &Effect) -> Option<Value> {
        if let Effect::Mark {
            fact,
            name,
            args,
            ticks,
        } = e
        {
            let until = self.world.now + (*ticks).max(1);
            self.facts.mark(*fact, args.clone(), until, self.world.now);
            Some(
                json!({"fact": name, "args": args.iter().map(show).collect::<Vec<_>>(), "until": until}),
            )
        } else {
            None
        }
    }

    /// An order of the bridge for a call, or why there is none.
    fn order_of(&self, action: u16, args: &[(Option<String>, Val)]) -> Result<Order, String> {
        let w = &self.world;
        let unit = own_arg(args, "unit")?;
        let me = w
            .units
            .get(&unit)
            .ok_or(format!("unit {unit} is not ours any more"))?;
        let mut o = Order {
            unit,
            ..Order::default()
        };
        match action {
            A_BUILD => self.order_build(&mut o, me, args)?,
            A_RECLAIM | A_RESURRECT | A_REPAIR => self.order_area(&mut o, action, args)?,
            A_MOVE_STATE | A_ON_OFF | A_REPEAT | A_CLOAK | A_STOCKPILE | A_BUILD_PRIORITY
            | A_PAUSE | A_AUTO_REPAIR | A_IDLE_MODE => {
                self.order_state(&mut o, action, me, args)?
            }
            A_MOVE_TO | A_FIGHT_TO | A_STEP_TO => {
                o.cmd = if action == A_FIGHT_TO {
                    "fight"
                } else {
                    "move"
                };
                o.at = Some(point_arg(args, "to")?);
                o.front = action == A_STEP_TO;
            }
            // an attack on the ground at a place (the protocol's `attack` by `x`, `z`), and a patrol.
            A_ATTACK_AT => {
                o.cmd = "attack";
                o.at = Some(point_arg(args, "at")?);
            }
            A_PATROL_TO => {
                o.cmd = "patrol";
                o.at = Some(point_arg(args, "to")?);
            }
            // a set target on the ground, or with `radius` on every enemy in the circle
            A_TARGET
                if arg(args, "at").is_some()
                    && !matches!(arg(args, "target"), Some(Val::Ent(k, _)) if *k == ENEMY) =>
            {
                o.cmd = "set_target";
                o.at = Some(point_arg(args, "at")?);
                o.radius = radius_arg(args, "target")?;
            }
            A_ATTACK | A_TARGET => {
                o.cmd = if action == A_ATTACK {
                    "attack"
                } else {
                    "set_target"
                };
                o.target = Some(enemy_arg(args, "target")?);
            }
            A_ASSIST => {
                let target = own_arg(args, "target")?;
                let t = w
                    .units
                    .get(&target)
                    .ok_or(format!("unit {target} is not ours any more"))?;
                o.cmd = if t.done { "guard" } else { "repair" };
                o.target = Some(target);
            }
            A_LOAD | A_GRAB | A_BOARD | A_LOAD_AREA | A_UNLOAD => {
                self.order_transport(&mut o, action, unit, args)?
            }
            A_STOP => o.cmd = "stop",
            A_SELF_DESTRUCT => {
                o.cmd = "self_destruct";
                o.state = Some(i64::from(flag(args, "on", true)));
            }
            A_CAPTURE => {
                o.cmd = "capture";
                match arg(args, "enemy") {
                    Some(Val::Ent(k, id)) if *k == ENEMY => o.target = Some(*id),
                    _ => {
                        let (at, r) = area_of(args, "capture")?;
                        o.at = Some(at);
                        o.radius = Some(r);
                    }
                }
            }
            A_RESTORE | A_ATTACK_AREA => {
                o.cmd = if action == A_RESTORE {
                    "restore"
                } else {
                    "attack_area"
                };
                let (at, r) = area_of(args, o.cmd)?;
                o.at = Some(at);
                o.radius = Some(r);
            }
            A_CANCEL_TARGET => o.cmd = "cancel_target",
            A_TRAJECTORY => {
                o.cmd = "trajectory";
                let n = arg(args, "level")
                    .and_then(Val::num)
                    .ok_or("trajectory: no `level`")?;
                if n % MILLI != 0 || !(0..=2).contains(&(n / MILLI)) {
                    return Err(format!(
                        "trajectory: level {} is none of 0, 1, 2",
                        n as f64 / MILLI as f64
                    ));
                }
                o.state = Some(n / MILLI);
            }
            A_STOP_PRODUCTION => {
                if w.types[me.ty].class != Class::Factory {
                    return Err(format!(
                        "stop_production: {} is no factory",
                        w.types[me.ty].def.name
                    ));
                }
                o.cmd = "stop_production";
            }
            A_SET_CONVERSION => {
                o.cmd = "conversion";
                let n = arg(args, "share")
                    .and_then(Val::num)
                    .ok_or("set_conversion: no `share`")?;
                if !(0..=MILLI).contains(&n) {
                    return Err(format!(
                        "set_conversion: share {} is not between 0 and 1",
                        n as f64 / MILLI as f64
                    ));
                }
                o.state = Some((n * 100 + MILLI / 2) / MILLI);
            }
            // a group's steps are expanded per member before (`group_calls`); a group with no unit of ours left comes
            // here.
            A_STEP_GROUP => return Err("step_group: no unit of ours in the group".into()),
            // The manual-fire weapon (the D-gun) at an enemy or at the ground, at the front of the queue.
            A_MANUAL_FIRE => {
                o.cmd = "manual_fire";
                match arg(args, "target") {
                    Some(Val::Ent(k, id)) if *k == ENEMY => o.target = Some(*id),
                    _ => {
                        o.at = Some(
                            arg(args, "at")
                                .and_then(binding::xz)
                                .ok_or("manual_fire: no enemy `target` and no point `at`")?,
                        )
                    }
                }
            }
            A_FIRE_STATE => {
                o.cmd = "fire_state";
                o.state = Some(
                    arg(args, "mode")
                        .and_then(|m| self.enums.fire_state(m))
                        .ok_or(format!(
                            "fire_state: no fire mode in {:?}",
                            arg(args, "mode")
                        ))?,
                );
            }
            A_MICRO_HOLD | A_MICRO_RELEASE | A_MICRO_DROP | A_MICRO_REPAIR | A_MICRO_STEP
            | A_MICRO_STAMP | A_MICRO_NOTE | A_MICRO_TRADE => {
                self.order_micro(&mut o, action, unit, args)?
            }
            _ => return Err(format!("no command {action}")),
        }
        // `queue: 1` (a number but 0, or a condition that holds) appends the order to the unit's queue. A factory's
        // production always appends (and the engine reads a shifted production order as five units), a step is put at
        // the front, a set-target and a stop change no queue: for them it is ignored.
        o.queue = matches!(
            arg(args, "queue"),
            Some(Val::Bool(true)) | Some(Val::Num(1..)) | Some(Val::Num(..=-1))
        ) && !o.front
            && !matches!(
                o.cmd,
                "stop"
                    | "set_target"
                    | "cancel_target"
                    | "stop_production"
                    | "manual_fire"
                    | "fire_state"
            )
            && !sets_state(&o)
            && !overlay(&o)
            && w.types[me.ty].class != Class::Factory;
        // a unit aboard a transport takes no order but a state: the game drops its queue (queued orders too) when it is
        // set down, so an order given now would be lost
        if !keeps_queue(&o) {
            if let Some(t) = w.carried.get(&unit) {
                return Err(format!("unit {unit} is aboard transport {t}"));
            }
        }
        Ok(o)
    }

    /// `build`: the type, the place (a factory makes it where it stands), the search, the facing and the batch.
    fn order_build(
        &self,
        o: &mut Order,
        me: &OwnUnit,
        args: &[(Option<String>, Val)],
    ) -> Result<(), String> {
        let w = &self.world;
        let ty = match arg(args, "type") {
            Some(Val::Ent(k, t)) if *k == TYPE && (*t as usize) < w.types.len() => *t as usize,
            other => return Err(format!("no unit type in {other:?}")),
        };
        let t = &w.types[ty];
        o.cmd = "build";
        o.def = Some(t.def.name.clone());
        let mut searched: Option<(i64, i64)> = None;
        let at = if w.types[me.ty].class == Class::Factory {
            (me.x, me.z)
        } else if t.def.speed <= 0.0 && t.class != Class::Extractor {
            // no building in a factory's exit lane or beside it, a new factory in a slot of its
            // own (an extractor's spot is where it is); a factory with a search: the host's
            // own search first
            let asked = point_arg(args, "at")?;
            searched = match arg(args, "search") {
                Some(Val::Num(r)) if t.class == Class::Factory => {
                    let bd = &w.types[me.ty].def;
                    let reach = (!bd.move_class.is_empty()).then_some((
                        bd.move_class.as_str(),
                        (me.x as f64, me.z as f64),
                        bd.build_distance + t.def.radius,
                    ));
                    fx_search(w, ty, asked, *r as f64 / MILLI as f64, reach)
                }
                _ => None,
            };
            searched.unwrap_or_else(|| fx_place(w, ty, asked))
        } else {
            point_arg(args, "at")?
        };
        o.at = Some(at);
        if let Some(Val::Num(r)) = arg(args, "search") {
            // a place the host searched keeps only a nudge of the bridge's search (a feature or a unit standing
            // there), so the engine's search does not carry it back into a yard
            o.search = Some(if searched.is_some() {
                (r / MILLI).min(w.bar_param("bar.fx_search_nudge_elmos", 64.0).max(0.0) as i64)
            } else {
                r / MILLI
            });
            if self.spacing > 0 {
                o.spacing = Some(self.spacing);
            }
        }
        if t.class == Class::Factory {
            o.facing = Some(factory_facing(w, ty, at));
        }
        // `batch`: a factory makes that many in one order.
        if let (Some(v), true) = (arg(args, "batch"), w.types[me.ty].class == Class::Factory) {
            let n = v.num().ok_or("build: `batch` is no number")? / MILLI;
            if n < 1 {
                return Err(format!("build: a batch of {n}"));
            }
            if n > 1 {
                o.count = Some(n);
            }
        }
        Ok(())
    }

    /// `reclaim` and `resurrect` (a feature, an enemy, one of ours, else an area), and `repair`.
    fn order_area(
        &self,
        o: &mut Order,
        action: u16,
        args: &[(Option<String>, Val)],
    ) -> Result<(), String> {
        let w = &self.world;
        if action == A_REPAIR {
            o.cmd = "repair";
            match arg(args, "target") {
                Some(Val::Ent(k, id)) if *k == OWN => {
                    if !w.units.contains_key(id) {
                        return Err(format!("unit {id} is not ours any more"));
                    }
                    o.target = Some(*id);
                }
                // no target and a point: every damaged unit of ours in the circle
                _ if arg(args, "at").is_some() => {
                    let (at, r) = area_of(args, "repair")?;
                    o.at = Some(at);
                    o.radius = Some(r);
                }
                other => return Err(format!("no unit of ours in {other:?}")),
            }
            return Ok(());
        }
        o.cmd = if action == A_RECLAIM {
            "reclaim"
        } else {
            "resurrect"
        };
        let area = |o: &mut Order| -> Result<(), String> {
            arg(args, "at").and_then(binding::xz).ok_or(format!(
                "{}: no `target`{} and no point `at`",
                o.cmd,
                if action == A_RECLAIM {
                    ", `enemy`, `ours`"
                } else {
                    ""
                }
            ))?;
            let (at, r) = area_of(args, o.cmd)?;
            o.at = Some(at);
            o.radius = Some(r);
            Ok(())
        };
        match (arg(args, "target"), arg(args, "enemy"), arg(args, "ours")) {
            (Some(Val::Ent(k, id)), _, _) if *k == binding::FEATURE => {
                if !w.features.contains_key(id) {
                    return Err(format!("feature {id} is not seen (any more)"));
                }
                o.feature = Some(*id);
            }
            (_, Some(Val::Ent(k, id)), _) if *k == ENEMY && action == A_RECLAIM => {
                o.target = Some(*id)
            }
            (_, _, Some(Val::Ent(k, id))) if *k == OWN && action == A_RECLAIM => {
                if !w.units.contains_key(id) {
                    return Err(format!("unit {id} is not ours any more"));
                }
                o.target = Some(*id)
            }
            _ => area(o)?,
        }
        Ok(())
    }

    /// The unit states: orders that change no queue.
    fn order_state(
        &self,
        o: &mut Order,
        action: u16,
        me: &OwnUnit,
        args: &[(Option<String>, Val)],
    ) -> Result<(), String> {
        let w = &self.world;
        match action {
            A_MOVE_STATE => {
                o.cmd = "move_state";
                o.state = Some(if flag(args, "hold_position", false) {
                    0
                } else if flag(args, "roam", false) {
                    2
                } else {
                    1
                });
            }
            A_ON_OFF | A_REPEAT => {
                o.cmd = if action == A_ON_OFF {
                    "on_off"
                } else {
                    "repeat"
                };
                o.state = Some(i64::from(flag(args, "active", true)));
            }
            // the game's cloak wish, on (`active: 1` or none) or off (`active: 0`), for a type with the capability
            // `cloak_unit`.
            A_CLOAK => {
                let def = &w.types[me.ty].def.name;
                if !crate::kinds::Kinds::builtin()
                    .caps
                    .get(def)
                    .is_some_and(|c| c.contains("cloak_unit"))
                {
                    return Err(format!("{def} cannot cloak"));
                }
                o.cmd = "cloak";
                o.state = Some(i64::from(flag(args, "active", true)));
            }
            // the missiles a launcher is to hold, ready and queued together.
            A_STOCKPILE => {
                o.cmd = "stockpile";
                let n = arg(args, "count")
                    .and_then(Val::num)
                    .ok_or("stockpile: no `count`")?;
                if n < 0 || n % MILLI != 0 {
                    return Err(format!(
                        "stockpile: count {} is no whole number from 0",
                        n as f64 / MILLI as f64
                    ));
                }
                o.state = Some(n / MILLI);
            }
            A_BUILD_PRIORITY => {
                o.cmd = "priority";
                o.state = Some(i64::from(flag(args, "high", true)));
            }
            // the engine's WAIT, on (`on: 1` or none) or lifted (`on: 0`): the bridge gives CMD.WAIT only where the
            // unit's waiting differs (the engine's WAIT toggles); an aircraft's auto-repair level 0-3.
            A_PAUSE => {
                o.cmd = "wait";
                o.state = Some(i64::from(flag(args, "on", true)));
            }
            A_AUTO_REPAIR => {
                o.cmd = "auto_repair";
                let n = arg(args, "level")
                    .and_then(Val::num)
                    .ok_or("auto_repair: no `level`")?;
                if n % MILLI != 0 || !(0..=3).contains(&(n / MILLI)) {
                    return Err(format!(
                        "auto_repair: level {} is none of 0, 1, 2, 3",
                        n as f64 / MILLI as f64
                    ));
                }
                o.state = Some(n / MILLI);
            }
            // what an aircraft does when idle, 0 fly or 1 land.
            // A_IDLE_MODE
            _ => {
                o.cmd = "idle_mode";
                let n = arg(args, "level")
                    .and_then(Val::num)
                    .ok_or("idle_mode: no `level`")?;
                if n % MILLI != 0 || !(0..=1).contains(&(n / MILLI)) {
                    return Err(format!(
                        "idle_mode: level {} is none of 0, 1",
                        n as f64 / MILLI as f64
                    ));
                }
                o.state = Some(n / MILLI);
            }
        }
        Ok(())
    }

    /// The transports' commands: `unit` is the transport for load, load_area and unload and the passenger for
    /// board; the engine's commands LOAD_UNITS, LOAD_ONTO and UNLOAD_UNIT(S).
    fn order_transport(
        &self,
        o: &mut Order,
        action: u16,
        unit: i64,
        args: &[(Option<String>, Val)],
    ) -> Result<(), String> {
        match action {
            A_LOAD => {
                let target = own_arg(args, "target")?;
                self.can_board(target, unit, flag(args, "queue", false))?;
                o.cmd = "load";
                o.target = Some(target);
            }
            // a transport takes an enemy. The bridge refuses one under water or out of sight by the engine's own word.
            A_GRAB => {
                let target = enemy_arg(args, "target")?;
                self.can_grab(unit, target, flag(args, "queue", false))?;
                o.cmd = "grab";
                o.target = Some(target);
            }
            A_BOARD => {
                let onto = own_arg(args, "onto")?;
                self.can_board(unit, onto, flag(args, "queue", false))?;
                o.cmd = "board";
                o.target = Some(onto);
            }
            A_LOAD_AREA => {
                self.is_transport(unit)?;
                if !flag(args, "queue", false)
                    && self.world.cargo_room(unit) <= 0.0
                    && self.transport_known(unit)
                {
                    return Err(format!("load_area: transport {unit} is full"));
                }
                let r = arg(args, "radius").and_then(Val::num).unwrap_or(0) / MILLI;
                if r <= 0 {
                    return Err("load_area: an area needs a `radius` above 0".into());
                }
                o.cmd = "load";
                o.at = Some(point_arg(args, "at")?);
                o.radius = Some(r);
            }
            // A_UNLOAD
            _ => {
                self.is_transport(unit)?;
                if !flag(args, "queue", false) && self.world.cargo_of(unit).is_empty() {
                    return Err(format!("unload: transport {unit} carries nothing"));
                }
                o.cmd = "unload";
                o.at = Some(point_arg(args, "at")?);
                o.radius = radius_arg(args, "unload")?;
            }
        }
        Ok(())
    }

    /// The micro layer's commands: its holds and a unit's clocks, checked against the holds as they stand.
    fn order_micro(
        &self,
        o: &mut Order,
        action: u16,
        unit: i64,
        args: &[(Option<String>, Val)],
    ) -> Result<(), String> {
        let w = &self.world;
        match action {
            A_MICRO_HOLD => {
                o.cmd = "micro_hold";
                o.at = Some(point_arg(args, "to")?);
                o.target = match arg(args, "repairer") {
                    Some(Val::Ent(k, id)) if *k == OWN => {
                        if !w.units.contains_key(id) {
                            return Err(format!("micro_hold: repairer {id} is not ours any more"));
                        }
                        if *id == unit {
                            return Err("micro_hold: a unit is not its own repairer".into());
                        }
                        Some(*id)
                    }
                    None | Some(Val::None) => None,
                    other => {
                        return Err(format!(
                            "micro_hold: no unit of ours as the repairer in {other:?}"
                        ))
                    }
                };
                o.why = Some(self.micro_word(arg(args, "cause")));
                o.per = arg(args, "per").and_then(Val::num).map(|n| n / MILLI);
            }
            A_MICRO_RELEASE | A_MICRO_DROP => {
                let h = w
                    .micro_holds
                    .get(&unit)
                    .ok_or(format!("unit {unit} is not held"))?;
                if action == A_MICRO_DROP {
                    o.cmd = "micro_drop";
                    o.target = Some(
                        h.repairer
                            .ok_or(format!("unit {unit}'s hold has no repairer"))?,
                    );
                } else {
                    o.cmd = "micro_release";
                    o.target = h.repairer;
                }
                o.why = Some(self.micro_word(arg(args, "why")));
            }
            A_MICRO_REPAIR => {
                let target = own_arg(args, "target")?;
                match w.micro_holds.get(&target) {
                    Some(h) if h.repairer == Some(unit) && !h.ordered => {}
                    Some(h) if h.repairer == Some(unit) => {
                        return Err(format!("unit {unit} was told to repair {target} already"))
                    }
                    _ => {
                        return Err(format!(
                            "unit {unit} is not the repairer of a hold of {target}"
                        ))
                    }
                }
                o.cmd = "micro_repair";
                o.target = Some(target);
            }
            // the dodge's step: a move in front of the unit's queue, as an overlay (it holds nothing)
            A_MICRO_STEP => {
                o.cmd = "micro_step";
                o.at = Some(point_arg(args, "to")?);
            }
            A_MICRO_STAMP => {
                o.cmd = "micro_stamp";
                o.state = match arg(args, "as") {
                    Some(Val::Ent(k, i)) if *k == ENUM_KIND => Some(*i),
                    other => return Err(format!("micro_stamp: no enum value in {other:?}")),
                };
            }
            // a unit's note: a point kept by the host under an enum value (never sent to the bridge)
            A_MICRO_NOTE => {
                o.cmd = "micro_note";
                o.at = Some(point_arg(args, "at")?);
                o.state = match arg(args, "as") {
                    Some(Val::Ent(k, i)) if *k == ENUM_KIND => Some(*i),
                    other => return Err(format!("micro_note: no enum value in {other:?}")),
                };
            }
            // the unit's trade posture for focus fire (focus.rs): the host keeps the frame, never sent
            // A_MICRO_TRADE
            _ => {
                o.cmd = "micro_trade";
            }
        }
        Ok(())
    }

    /// Whether the unit is a transport, as far as the bridge says (where it sent no mass of the type: yes, and the
    /// bridge refuses).
    fn is_transport(&self, unit: i64) -> Result<(), String> {
        let w = &self.world;
        let u = w
            .units
            .get(&unit)
            .ok_or(format!("unit {unit} is not ours any more"))?;
        let d = &w.types[u.ty].def;
        if d.mass.is_some() && d.transport.is_none() {
            return Err(format!("{} is no transport", d.name));
        }
        Ok(())
    }

    /// The bridge told the unit's transport limits.
    fn transport_known(&self, unit: i64) -> bool {
        let w = &self.world;
        w.units
            .get(&unit)
            .is_some_and(|u| w.types[u.ty].def.transport.is_some())
    }

    /// Why `unit` cannot go aboard `transport`: not ours, no transport, not finished, aboard already, the transport
    /// full (not for a queued order, which may follow an unload), or too big, too heavy or not to be transported at
    /// all.
    fn can_board(&self, unit: i64, transport: i64, queued: bool) -> Result<(), String> {
        let w = &self.world;
        let u = w
            .units
            .get(&unit)
            .ok_or(format!("unit {unit} is not ours any more"))?;
        let t = w
            .units
            .get(&transport)
            .ok_or(format!("unit {transport} is not ours any more"))?;
        if unit == transport {
            return Err("a unit does not carry itself".into());
        }
        self.is_transport(transport)?;
        if !u.done {
            return Err(format!("unit {unit} is not finished"));
        }
        if let Some(c) = w.carried.get(&unit) {
            if !(queued && *c == transport) {
                return Err(format!("unit {unit} is aboard transport {c} already"));
            }
        }
        self.carry_fits(t.ty, u.ty)?;
        if w.types[t.ty].def.transport.is_some() && !queued && w.cargo_room(transport) <= 0.0 {
            return Err(format!("transport {transport} is full"));
        }
        Ok(())
    }

    /// Whether a transport of the first type takes a unit of the second, with the reason where not; where the
    /// transport's limits or the unit's mass were not sent: yes, and the bridge or the game refuses.
    fn carry_fits(&self, transport: usize, unit: usize) -> Result<(), String> {
        let (td, ud) = (
            &self.world.types[transport].def,
            &self.world.types[unit].def,
        );
        let (Some(limits), Some(mass)) = (td.transport, ud.mass) else {
            return Ok(());
        };
        if ud.no_transport || mass >= 100_000.0 {
            return Err(format!("{} cannot be transported", ud.name));
        }
        let foot = ud.foot as f64;
        if foot > limits.max_size || foot < limits.min_size {
            return Err(format!(
                "{} cannot carry {}: it takes footprints of {} to {}, not {}",
                td.name, ud.name, limits.min_size, limits.max_size, ud.foot
            ));
        }
        if mass > limits.max_mass || mass < limits.min_mass {
            return Err(format!(
                "{} cannot carry {}: it takes a mass of {} to {}, not {}",
                td.name, ud.name, limits.min_mass, limits.max_mass, mass
            ));
        }
        Ok(())
    }

    /// Whether our unit may take the enemy: a transport with room (not asked of a queued order), the enemy seen with
    /// its type in the newest full state, no commander, carried by no one of ours, of a size it takes.
    fn can_grab(&self, unit: i64, enemy: i64, queued: bool) -> Result<(), String> {
        let w = &self.world;
        self.is_transport(unit)?;
        let m = w
            .enemies
            .get(&enemy)
            .ok_or(format!("grab: enemy {enemy} is not known any more"))?;
        let seen = m.smoved > 0 && m.smoved == w.last_full_frame;
        let Some(ty) = m.ty.filter(|_| seen) else {
            return Err(format!("grab: enemy {enemy} is not in sight"));
        };
        if w.types[ty].class == Class::Commander {
            return Err("grab: a commander is not carried".into());
        }
        if let Some((t, _)) = w.prey.get(&enemy) {
            return Err(format!(
                "grab: enemy {enemy} hangs on transport {t} already"
            ));
        }
        let me = w
            .units
            .get(&unit)
            .ok_or(format!("unit {unit} is not ours any more"))?;
        self.carry_fits(me.ty, ty)?;
        if !queued && self.transport_known(unit) && w.cargo_room(unit) <= 0.0 {
            return Err(format!("grab: transport {unit} is full"));
        }
        Ok(())
    }

    /// A squad command as a change, with its claims (the squads it names, `squad N`, and the units it moves,
    /// `squad_unit N`), or why it is refused: checked against the squads as they stand at the start of the think.
    pub(crate) fn squad_change(
        &self,
        action: u16,
        args: &[(Option<String>, Val)],
    ) -> Result<(Change, Vec<String>), String> {
        let w = &self.world;
        let squad = |label: &str| -> Result<i64, String> {
            match arg(args, label) {
                Some(Val::Ent(k, id)) if *k == SQUAD => {
                    // in the squad store or a squad tactic's
                    if w.squads.get(*id).is_some() || w.tasks.squads.contains_key(id) {
                        Ok(*id)
                    } else {
                        Err(format!("squad {id} is no squad (any more)"))
                    }
                }
                other => Err(format!("no squad `{label}` in {other:?}")),
            }
        };
        let units = |label: &str| -> Result<Vec<i64>, String> {
            let ids: Vec<i64> = binding::own_ids(arg(args, label))
                .into_iter()
                .filter(|u| w.units.contains_key(u))
                .collect();
            if ids.is_empty() {
                return Err(format!(
                    "no unit of ours `{label}` in {:?}",
                    arg(args, label)
                ));
            }
            Ok(ids)
        };
        let mission = || -> Result<Val, String> {
            match arg(args, "mission") {
                Some(v @ Val::Ent(k, _)) if *k == ENUM_KIND => Ok(v.clone()),
                other => Err(format!("the mission is no enum value: {other:?}")),
            }
        };
        fn claim_units(ids: &[i64]) -> Vec<String> {
            ids.iter().map(|u| format!("squad_unit {u}")).collect()
        }
        // the claims of a command that moves units of squad `q`: the squad and the units
        let claims_on = |q: i64, ids: &[i64]| -> Vec<String> {
            let mut claims = vec![format!("squad {q}")];
            claims.extend(claim_units(ids));
            claims
        };
        let all_in = |q: i64, ids: &[i64]| -> Result<(), String> {
            match ids.iter().find(|&&u| w.squad_of_unit(u) != Some(q)) {
                Some(u) => Err(format!("unit {u} is not in squad {q}")),
                None => Ok(()),
            }
        };
        Ok(match action {
            A_SQUAD_FORM => {
                let ids = units("units")?;
                let claims = claim_units(&ids);
                (
                    Change::Form {
                        units: ids,
                        mission: mission()?,
                    },
                    claims,
                )
            }
            A_SQUAD_JOIN | A_SQUAD_RELEASE => {
                let q = squad("squad")?;
                let ids = units("unit")?;
                if action == A_SQUAD_RELEASE {
                    all_in(q, &ids)?;
                }
                let claims = claims_on(q, &ids);
                let c = if action == A_SQUAD_JOIN {
                    Change::Join {
                        squad: q,
                        units: ids,
                    }
                } else {
                    Change::Release {
                        squad: q,
                        units: ids,
                    }
                };
                (c, claims)
            }
            A_SQUAD_MERGE => {
                let (from, into) = (squad("from")?, squad("into")?);
                if from == into {
                    return Err(format!("squad {from} merges into itself"));
                }
                (
                    Change::Merge { from, into },
                    vec![format!("squad {from}"), format!("squad {into}")],
                )
            }
            A_SQUAD_MISSION => {
                let q = squad("squad")?;
                (
                    Change::Mission {
                        squad: q,
                        mission: mission()?,
                    },
                    vec![format!("squad {q}")],
                )
            }
            A_SQUAD_END => {
                let q = squad("squad")?;
                (Change::End { squad: q }, vec![format!("squad {q}")])
            }
            // groups: a split, an attached unit.
            A_SQUAD_SPLIT => {
                let q = squad("squad")?;
                let ids = units("unit")?;
                all_in(q, &ids)?;
                let claims = claims_on(q, &ids);
                (
                    Change::Split {
                        squad: q,
                        units: ids,
                        mission: mission()?,
                    },
                    claims,
                )
            }
            A_SQUAD_ATTACH | A_SQUAD_DETACH => {
                let q = squad("squad")?;
                let ids = units("unit")?;
                let claims = claims_on(q, &ids);
                let c = if action == A_SQUAD_ATTACH {
                    Change::Attach {
                        squad: q,
                        units: ids,
                    }
                } else {
                    Change::Detach {
                        squad: q,
                        units: ids,
                    }
                };
                (c, claims)
            }
            _ => return Err(format!("no squad command {action}")),
        })
    }

    /// A claim on single units (`claim_unit`, a form's `claims unit(...)`): the units the owner table grants the
    /// candidate (each with the owner it takes the unit from) and why it refuses the others. A model order, a micro
    /// hold, the micro layer's hold of the same or a higher priority and a group whose mission has the same or a higher
    /// priority keep their units; the table decides between claims (owners.rs `may_claim_by`).
    ///
    /// `target`: the grant's holder where it is given (an answer's units go to the asker) instead of read from the
    /// claim's `to:`.
    fn unit_claims(
        &self,
        c: &Cand,
        args: &[(Option<String>, Val)],
        now: i64,
        pending: &[Taken],
        target: Option<crate::owners::Holder>,
        pol: &mut PolicyOut,
    ) -> Result<(Vec<Taken>, Vec<String>), String> {
        use crate::owners::{Kind, Owner};
        let o = &self.world.owners;
        if !o.on {
            return Err("a claim needs the owner table (host.owners 1)".into());
        }
        // A form evaluated in a task instance: a claim without `as:` is under `task_member` (tasks.tacl), and `life: 1`
        // (or a claim on one of its members) makes the unit the task's member (a grant held by the instance, at the
        // member's priority).
        let task = c.inst.filter(|id| self.world.tasks.insts.contains_key(id));
        let tag = match arg(args, "as") {
            Some(v @ Val::Ent(k, _)) if *k == ENUM_KIND => v.clone(),
            // the task's `as:` tag where its tactic's `wants` names one
            None | Some(Val::None) if task.is_some() => {
                let d = self.task_member_tag()?;
                match task.and_then(|id| self.world.tasks.insts.get(&id)) {
                    Some(ji) => self.task_tag_of(ji.li, &d).0,
                    None => d,
                }
            }
            other => {
                return Err(format!(
                    "a claim's tag (as:) is an enum value, not {other:?}"
                ))
            }
        };
        let tag_name = self
            .enum_name(&tag)
            .as_str()
            .map_or_else(|| "?".to_string(), str::to_string);
        let hold = match arg(args, "hold") {
            Some(Val::Num(n)) => (*n / MILLI).max(0),
            _ => 0,
        };
        let life = matches!(arg(args, "life"), Some(Val::Num(n)) if *n > 0);
        // A claim of an instance's form is held by the instance; `to: K` grants the units to the claiming loop's child
        // instance keyed K. `task: J` grants them to the running task J, a child instance of the claiming loop (where
        // two tasks at one key make `to: K` ambiguous); none (`task_of` of no running instance) grants nothing, as a
        // `to: K` of no running child does not
        let to = match (arg(args, "task"), arg(args, "to")) {
            _ if target.is_some() => target,
            (Some(Val::Ent(k, id)), None | Some(Val::None)) if *k == TASK => {
                Some(self.grant_task(c, *id as u32)?)
            }
            (Some(Val::None), None | Some(Val::None)) => {
                return Err("a grant (task:) to no running task".into())
            }
            (Some(v), None | Some(Val::None)) => {
                return Err(format!("a grant's task (task:) is a task, not {v:?}"))
            }
            (Some(_), Some(_)) => return Err("a grant names `to:` or `task:`, not both".into()),
            (None, None | Some(Val::None)) => None,
            (None, Some(k)) if self.handover_on => Some(self.grant_target(c, k, &tag_name)?),
            (None, Some(_)) => return Err("a grant (to:) needs host.handover = 1".into()),
        };
        let holder = match &to {
            Some(h) => Some(h.clone()),
            None => c.inst.and_then(|id| self.holder_of(id)),
        };
        let rel = |h: &crate::owners::Holder| -> crate::owners::Rel {
            match &to {
                Some(t) if t == h => crate::owners::Rel::Same,
                _ => self.rel_to(c, h),
            }
        };
        let mut granted: Vec<Taken> = Vec::new();
        let mut why = Vec::new();
        // a claim of a rescuing form: a rescue's
        let rescuing = self.cand_rescuing(c);
        // a soft member of a task whose `soft except` names this form's loop reads as held here
        let _view = crate::owners::ViewAs::new(self.view_li(c));
        for u in binding::own_ids(arg(args, "unit")) {
            if !self.world.units.contains_key(&u)
                || pending.iter().any(|p| p.unit == u)
                || granted.iter().any(|g| g.unit == u)
            {
                continue;
            }
            if let Some(by) = self.model_held.get(&u) {
                why.push(format!("unit {u} claimed by the model ({by})"));
                continue;
            }
            if self.world.micro_holds.contains_key(&u) {
                why.push(format!("unit {u} claimed by a micro hold (owner)"));
                continue;
            }
            if let Some(h) = self.micro_hold.get(&u).filter(|h| c.priority >= h.priority) {
                why.push(format!("unit {u} claimed by {} (micro hold)", h.form));
                continue;
            }
            // a rescue's unit: only a rescuing form (or the micro layer) claims it
            if let Some(w) = self.rescue_refuses(c, u, now, rescuing, pol) {
                why.push(w);
                continue;
            }
            let rescued = o.claim_of(u, now, self.thinks).is_some_and(|w| w.rescue);
            // a member an instance holds as its grant: the table decides (its ancestors take it back)
            let instance_held = o
                .claim_of(u, now, self.thinks)
                .is_some_and(|w| w.granted && w.holder.is_some());
            // a rescue takes a squad's member whatever its group's priority
            if let Some(q) = self
                .world
                .squads
                .of_unit(u)
                .filter(|_| !instance_held && !rescuing)
            {
                if let Some(p) =
                    binding::group_priority(&self.world, q).filter(|p| c.priority >= *p)
                {
                    why.push(format!("unit {u} claimed by group {q} P{p} (owner)"));
                    continue;
                }
            }
            // the task's own claim `life: 1`, or a claim on one of its members: a member
            let member = to.is_none()
                && task.is_some_and(|id| {
                    life || o
                        .of
                        .get(&u)
                        .is_some_and(|w| self.task_of_owner(w) == Some(id))
                });
            // a task member's holder policy comes before the priority rule; no task holder: the priority rule alone
            let by_priority =
                || o.may_claim_by(u, &tag_name, &c.form, c.priority, now, self.thinks, &rel);
            // between rescues the priority rule decides, no task policy
            let decided = if rescued {
                by_priority()
            } else {
                match self.task_policy(c, u, now, &rel, false, pol) {
                    Some((j, crate::owners::Policy::Take(case))) => {
                        pol.takes.push((u, j, case));
                        Ok(o.claim_of(u, now, self.thinks).cloned())
                    }
                    Some((j, crate::owners::Policy::Loan)) => {
                        pol.takes.push((u, j, "lends"));
                        Ok(o.claim_of(u, now, self.thinks).cloned())
                    }
                    Some((_, crate::owners::Policy::Refuse(w))) => Err(w),
                    _ => by_priority(),
                }
            };
            // a rescue takes the unit from every form's hold (a claim of any priority, a group, a task of any policy)
            // but a rescue's
            let decided = match decided {
                Err(_) if rescuing && !rescued => Ok(o.claim_of(u, now, self.thinks).cloned()),
                d => d,
            };
            match decided {
                Ok(prev) => granted.push(Taken {
                    unit: u,
                    owner: Owner {
                        kind: if to.is_some() || member {
                            Kind::Grant
                        } else if life {
                            Kind::Life
                        } else {
                            Kind::Claim
                        },
                        tag: tag.clone(),
                        tag_name: tag_name.clone(),
                        form: c.form.clone(),
                        // A member's priority is its tactic's `priority`, else the claim's or grant's; the task's own
                        // life claim holds at the claiming form's priority (a renewal under the same tag keeps the
                        // higher of the two, `Owners::grant`).
                        priority: match &holder {
                            Some(_) if member && life => c.priority,
                            Some(h) if member || (to.is_some() && h.inst.is_some()) => {
                                self.task_prio(h.li, c.priority)
                            }
                            _ => c.priority,
                        },
                        since: now,
                        until: now + hold.max(1),
                        think: self.thinks,
                        holder: holder.clone(),
                        granted: to.is_some() || member,
                        granted_by: if to.is_some() || member {
                            c.form.clone()
                        } else {
                            String::new()
                        },
                        soft: false,
                        rescue: rescuing,
                    },
                    from: prev,
                }),
                Err(e) => why.push(e),
            }
        }
        Ok((granted, why))
    }

    /// An answer to a request (`answer_request(request: R, verdict: V [, units: S] [, for: D] [, choice: O] [, why:
    /// W])`): from a form of the loop the request is addressed to, once per request and think (`answered`). A granted
    /// answer's units are a grant to the asker (as `claims unit(S, as: T, to: K)`, the tag its loop's forms claim
    /// under), through the owner table like any claim of the answering form.
    #[allow(clippy::type_complexity)]
    fn answer_effect(
        &self,
        c: &Cand,
        args: &[(Option<String>, Val)],
        now: i64,
        pending: &[Taken],
        answered: &BTreeSet<u32>,
        pol: &mut PolicyOut,
    ) -> Result<(Answer, Vec<Taken>, Vec<String>), String> {
        use crate::board::Verdict;
        let rid = match arg(args, "request") {
            Some(Val::Ent(k, i)) if *k == binding::REQUEST => *i as u32,
            other => return Err(format!("an answer names a request, not {other:?}")),
        };
        let r = self
            .world
            .board
            .requests
            .get(&rid)
            .ok_or(format!("request {rid} is no request (any more)"))?;
        if r.verdict != Verdict::Open || answered.contains(&rid) {
            return Err(format!("request {rid} is answered already"));
        }
        if c.inst.is_some() || self.loop_index(&c.looped) != Some(r.to_li) {
            return Err(format!("request {rid} is addressed to {}", r.to_label));
        }
        let name = |label: &str| -> Option<String> {
            arg(args, label).and_then(|v| self.enum_name(v).as_str().map(str::to_string))
        };
        let verdict = match name("verdict").as_deref().and_then(Verdict::by_name) {
            Some(v @ (Verdict::Granted | Verdict::Later | Verdict::Refused)) => v,
            other => {
                return Err(format!(
                    "an answer's verdict is rq_granted, rq_later or rq_refused, not {other:?}"
                ))
            }
        };
        let until = match (verdict, arg(args, "for")) {
            (Verdict::Later, Some(Val::Num(n))) => Some(now + (*n / MILLI).max(1)),
            (Verdict::Later, _) => Some(now + 1),
            _ => None,
        };
        let mut granted = Vec::new();
        let mut why = Vec::new();
        if verdict == Verdict::Granted {
            if let Some(units) =
                arg(args, "units").filter(|u| !binding::own_ids(Some(u)).is_empty())
            {
                let tag = self.answer_tag(r.from_li, r.to_li).ok_or(format!(
                    "neither {} nor {} claims under a tag: an answer grants no units",
                    self.loops[r.from_li].name, r.to_label
                ))?;
                let holder = self
                    .holder_of(r.from)
                    .ok_or(format!("request {rid}: its asker ended"))?;
                let cargs = vec![
                    (Some("unit".to_string()), units.clone()),
                    (Some("as".to_string()), tag),
                ];
                let (g, w) = self.unit_claims(c, &cargs, now, pending, Some(holder), pol)?;
                granted = g;
                why = w;
            }
        }
        Ok((
            Answer {
                rid,
                verdict,
                until,
                choice: name("choice"),
                why: name("why"),
                refused: Vec::new(),
            },
            granted,
            why,
        ))
    }

    /// The tag an answer grants a loop's instance its units under: the first tag (in the texts' order of the loop's
    /// forms) its forms claim under; where they claim under none, the first its addressee's forms claim under (the tag
    /// the parent grants its children with, as `claims unit(..., as: T, to: K)`).
    fn answer_tag(&self, li: usize, to_li: usize) -> Option<Val> {
        let claimers = &self.world.owners.tag_claimers;
        let first = |l: usize| {
            self.loops[l].forms.iter().find_map(|f| {
                claimers
                    .iter()
                    .find(|(_, fs)| fs.contains(f))
                    .map(|(t, _)| t)
            })
        };
        let tag = first(li).or_else(|| first(to_li))?;
        self.program.enum_code(tag).map(|i| Val::Ent(ENUM_KIND, i))
    }

    /// An enum value by its name (a squad's mission in the trace).
    fn enum_name(&self, v: &Val) -> Value {
        match v {
            Val::Ent(k, i) if *k == ENUM_KIND => self
                .program
                .enum_name(*i)
                .map_or_else(|| show(v), |n| json!(n)),
            _ => show(v),
        }
    }

    /// A micro hold's cause or why as the record names it: the enum value's name without its prefix up to the first
    /// underscore (`mc_low` is `low`, `mc_rep_lost` is `rep_lost`); no value: empty.
    fn micro_word(&self, v: Option<&Val>) -> String {
        match v {
            Some(Val::Ent(k, i)) if *k == ENUM_KIND => {
                let name = self
                    .program
                    .enum_name(*i)
                    .map(str::to_string)
                    .unwrap_or_default();
                match name.split_once('_') {
                    Some((_, rest)) if !rest.is_empty() => rest.to_string(),
                    _ => name,
                }
            }
            _ => String::new(),
        }
    }

    /// A candidate's calls with each `step_group` expanded into one step (`step_to`) per member of the group that is
    /// ours (World::group_steps), named `step_group` for the constraints; `None` when it has none.
    fn group_calls(&self, effects: &[Effect]) -> Option<Vec<Effect>> {
        if !effects
            .iter()
            .any(|e| matches!(e, Effect::Call { action, .. } if *action == A_STEP_GROUP))
        {
            return None;
        }
        let mut out = Vec::new();
        for e in effects {
            match e {
                Effect::Call { action, name, args } if *action == A_STEP_GROUP => {
                    let ids = binding::own_ids(arg(args, "unit"));
                    let to = arg(args, "to").and_then(binding::xz);
                    let spread = match arg(args, "spread") {
                        Some(Val::Num(n)) => *n,
                        _ => 0,
                    };
                    let steps =
                        to.map_or_else(Vec::new, |p| self.world.group_steps(&ids, p, spread));
                    if steps.is_empty() {
                        out.push(e.clone());
                    }
                    for (u, p) in steps {
                        out.push(Effect::Call {
                            action: A_STEP_TO,
                            name: name.clone(),
                            args: vec![
                                (Some("unit".into()), Val::Ent(OWN, u)),
                                (Some("to".into()), binding::point(p)),
                            ],
                        });
                    }
                }
                _ => out.push(e.clone()),
            }
        }
        Some(out)
    }

    /// The claims of an order: its unit, and for a build its place (a factory's production has no place). A set-target
    /// changes no queue: it claims the unit's target only, so the unit may take a step or an order of the 1-second
    /// think in the same think.
    fn claims_of(o: &Order, w: &World) -> Vec<String> {
        if o.cmd == "set_target" || o.cmd == "cancel_target" {
            return vec![format!("target {}", o.unit)];
        }
        // An overlay claims its own kind of the unit: its hold (a hold or a release: one a think), a drop of its
        // repairer, its repair of a patient, its step, a clock (per value).
        if overlay(o) {
            return vec![match o.cmd {
                "micro_stamp" => format!("micro_stamp {} {}", o.unit, o.state.unwrap_or(0)),
                // a note, per value
                "micro_note" => format!("micro_note {} {}", o.unit, o.state.unwrap_or(0)),
                // the trade posture
                "micro_trade" => format!("micro_trade {}", o.unit),
                "micro_repair" => format!("micro_repair {}", o.unit),
                "micro_step" => format!("micro_step {}", o.unit),
                // a drop may come with a new repairer (a hold) in the same think
                "micro_drop" => format!("micro_drop {}", o.unit),
                _ => format!("micro_hold {}", o.unit),
            }];
        }
        // the conversion level is the team's: one think sets it once, whichever unit says it
        if o.cmd == "conversion" {
            return vec!["conversion".into()];
        }
        // A fire state changes no queue: it claims the unit's fire state only. So do the other states, each its own.
        if o.cmd == "fire_state" || sets_state(o) {
            return vec![format!("{} {}", o.cmd, o.unit)];
        }
        let mut c = vec![format!("unit {}", o.unit)];
        let factory = w.class_of_unit(o.unit) == Some(Class::Factory);
        if o.cmd == "build" && !factory {
            if let Some((x, z)) = o.at {
                c.push(format!("place ({x}, {z})"));
            }
        }
        c
    }

    /// The first constraint that refuses a call, by name. The constraints read the think's cache (`kept`) through
    /// `ApartHost`: computing every query of every constraint afresh for every order costs far more time
    /// late in a long match, though a value served from the cache is the one it would compute (the classes it read
    /// stand still, and what reads the evaluating form stays its own).
    fn refused_by(
        &self,
        name: &str,
        args: &[(Option<String>, Val)],
        kept: &taclang::compile::ThinkCache,
    ) -> Result<Option<String>, String> {
        let labelled: Vec<(&str, Val)> = args
            .iter()
            .filter_map(|(l, v)| l.as_deref().map(|l| (l, v.clone())))
            .collect();
        let _h = hscope("constraints");
        self.cached(kept, |h| {
            let apart = ApartHost { inner: h };
            let h: &dyn Host = &apart;
            for (cname, c) in &self.program.constraints {
                #[cfg(feature = "prof")]
                let _c = taclang::prof::Scope::new(b'c', cname);
                match c.refuses(h, name, &labelled) {
                    Ok(true) => return Ok(Some(cname.clone())),
                    Ok(false) => {}
                    Err(f) => {
                        return Err(format!("constraint {cname} faulted: {}", fault_text(&f)))
                    }
                }
            }
            Ok(None)
        })
    }

    /// Runs one full think for a state; `ms` is measured by the caller.
    pub fn think(&mut self, st: &State) -> ThinkOut {
        self.tick(st, false)
    }

    /// Runs one micro think for a micro state: only the micro loops, on the fighters in or near combat. Its orders go
    /// out; its decisions are summed up in `micro_sum` (the trace's next `micro` line, `take_micro`); its record is
    /// null.
    pub fn micro_think(&mut self, st: &State) -> ThinkOut {
        self.tick(st, true)
    }

    /// Forgets the micro orders of units that are gone, and the set-targets whose target is gone or out of sight now
    /// (the game drops those; one seen again may be set again).
    fn forget_targets(&mut self) {
        let w = &self.world;
        let now = w.now;
        self.last_micro.retain(|(u, k), (o, _)| {
            w.units.contains_key(u)
                && (*k != "target"
                    || (o.target.is_none() && o.at.is_some())
                    || o.target
                        .is_some_and(|t| w.enemies.get(&t).is_some_and(|m| m.seen == now)))
        });
    }

    /// The loop and its ancestors, the loop first.
    fn chain(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        let mut cur = self.loops[i].parent;
        while let Some(p) = cur {
            if out.contains(&p) {
                break;
            }
            out.push(p);
            cur = self.loops[p].parent;
        }
        out
    }

    /// The records a loop reads: its own, then its ancestors'.
    fn records_of(&self, i: usize) -> Vec<&Record> {
        self.chain(i)
            .into_iter()
            .filter_map(|j| self.loops[j].record.as_ref())
            .collect()
    }

    /// The records an instance of a loop per element reads: its own, then its loop's ancestors'.
    fn records_of_inst(&self, id: u32) -> Vec<&Record> {
        let Some(x) = self.insts.by_id.get(&id) else {
            return Vec::new();
        };
        x.record
            .iter()
            .chain(
                self.chain(x.li)
                    .into_iter()
                    .skip(1)
                    .filter_map(|j| self.loops[j].record.as_ref()),
            )
            .collect()
    }

    /// An instance of a loop per element as a unit's holder.
    fn holder_of(&self, id: u32) -> Option<crate::owners::Holder> {
        let x = self.insts.by_id.get(&id)?;
        Some(crate::owners::Holder {
            li: x.li,
            inst: Some(id),
            label: crate::insts::label(&self.loops[x.li].name, &x.key),
            loop_name: self.loops[x.li].name.clone(),
            key: show(&x.key),
        })
    }

    /// A loop `for self` as a unit's holder (a unit freed back to it).
    fn holder_of_loop(&self, li: usize) -> crate::owners::Holder {
        crate::owners::Holder {
            li,
            inst: None,
            label: self.loops[li].name.clone(),
            loop_name: self.loops[li].name.clone(),
            key: Value::Null,
        }
    }

    /// A loop's index by its name.
    fn loop_index(&self, name: &str) -> Option<usize> {
        self.loops.iter().position(|l| l.name == name)
    }

    /// How a candidate's form stands to a unit's holder: a form of the holder, of one of its ancestors, or any other.
    fn rel_to(&self, c: &Cand, h: &crate::owners::Holder) -> crate::owners::Rel {
        use crate::owners::Rel;
        let li = self.loop_index(&c.looped);
        match (c.inst, h.inst) {
            (Some(a), Some(b)) if a == b => Rel::Same,
            (None, None) if li == Some(h.li) => Rel::Same,
            (None, _)
                if li.is_some_and(|i| self.chain(h.li).into_iter().skip(1).any(|j| j == i)) =>
            {
                Rel::Ancestor
            }
            _ => Rel::Other,
        }
    }

    /// The child instance a grant (`claims unit(U, as: T, to: K)`) names: the claiming loop's child instance keyed K;
    /// where several child loops have one, the one whose forms claim under T.
    fn grant_target(
        &self,
        c: &Cand,
        k: &Val,
        tag_name: &str,
    ) -> Result<crate::owners::Holder, String> {
        let none = || {
            format!(
                "no running child keyed {} for tag {tag_name}",
                crate::insts::key_text(k)
            )
        };
        let li = self.loop_index(&c.looped).ok_or_else(none)?;
        if c.inst.is_some() {
            return Err(format!(
                "a grant (to:) comes from a loop `for self`, not from {}",
                c.inst.map(|i| self.inst_label(i)).unwrap_or_default()
            ));
        }
        let mut found: Vec<u32> = (0..self.loops.len())
            .filter(|&j| self.loops[j].parent == Some(li) && self.loops[j].keyed.is_some())
            .filter_map(|j| self.insts.index.get(&(j, k.clone())).copied())
            .collect();
        if found.len() > 1 {
            let claimers = self.world.owners.tag_claimers.get(tag_name);
            found.retain(|id| {
                let j = self.insts.by_id[id].li;
                claimers.is_some_and(|cs| self.loops[j].forms.iter().any(|f| cs.contains(f)))
            });
        }
        match found[..] {
            [id] => self.holder_of(id).ok_or_else(none),
            _ => Err(none()),
        }
    }

    /// The task a grant `task: J` names: a running task instance whose loop is a child of the claiming loop (`for
    /// self`, as `to:`'s).
    fn grant_task(&self, c: &Cand, id: u32) -> Result<crate::owners::Holder, String> {
        if c.inst.is_some() {
            return Err(format!(
                "a grant (task:) comes from a loop `for self`, not from {}",
                c.inst.map(|i| self.inst_label(i)).unwrap_or_default()
            ));
        }
        let li = self.loop_index(&c.looped);
        let child = self
            .insts
            .by_id
            .get(&id)
            .is_some_and(|x| li.is_some() && self.loops[x.li].parent == li);
        if !child || !self.world.tasks.insts.contains_key(&id) {
            return Err(format!(
                "no running task #{id} among the children of {}",
                c.looped
            ));
        }
        self.holder_of(id)
            .ok_or_else(|| format!("no running task #{id}"))
    }

    /// An instance's name in the trace (`strike[enemy 901]`); a loop `for self` by its name.
    fn record_of(&self, r: Rec) -> Option<&Record> {
        match r {
            Rec::Loop(i) => self.loops[i].record.as_ref(),
            Rec::Inst(id) => self.insts.by_id.get(&id).and_then(|x| x.record.as_ref()),
        }
    }

    fn record_mut(&mut self, r: Rec) -> Option<&mut Record> {
        match r {
            Rec::Loop(i) => self.loops[i].record.as_mut(),
            Rec::Inst(id) => self
                .insts
                .by_id
                .get_mut(&id)
                .and_then(|x| x.record.as_mut()),
        }
    }

    fn inst_label(&self, id: u32) -> String {
        match self.insts.by_id.get(&id) {
            Some(x) => crate::insts::label(&self.loops[x.li].name, &x.key),
            None => format!("#{id}"),
        }
    }

    /// Runs `f` with the host that reads the world through the think's cache.
    fn cached<R>(&self, kept: &taclang::compile::ThinkCache, f: impl FnOnce(&dyn Host) -> R) -> R {
        let ctx = self.ctx();
        f(&taclang::compile::KeepHost {
            inner: &ctx,
            cache: kept,
        })
    }

    /// Runs `f` with a form's host: the world through the think's cache, the assessment, and the records of its loop.
    fn reading<R>(
        &self,
        kept: &taclang::compile::ThinkCache,
        assessment: Option<&Assessment>,
        records: Vec<&Record>,
        f: impl FnOnce(&dyn Host) -> R,
    ) -> R {
        self.cached(kept, |h| {
            f(&LHost {
                inner: h,
                assessment,
                records,
            })
        })
    }

    /// Runs `f`, which evaluates frames on several threads against the phase's state. `None` where its result cannot
    /// stand: a draw without `once` drew (the draws are put back) or a frozen metric was missed.
    pub(super) fn attempt<R>(
        &self,
        assessment: Option<&Assessment>,
        f: impl FnOnce() -> R,
    ) -> Option<R> {
        let before = self.world.draws.clone();
        if let Some(a) = assessment {
            a.freeze(true);
        }
        let r = f();
        let missed = assessment.is_some_and(|a| {
            a.freeze(false);
            a.missed()
        });
        if self.world.draws != before || missed {
            self.world.draws.restore(&before);
            return None;
        }
        Some(r)
    }

    /// Runs `f` with the host the due phase reads, wrapped in a `TrackHost` where `tracked` (a parallel frame: the
    /// classes it reads are noted, for the read-after-write check). Answers `f`'s value and the classes read (0
    /// untracked).
    fn due_eval<R>(
        &self,
        kept_all: &taclang::compile::ThinkCache,
        tracked: bool,
        f: impl FnOnce(&dyn Host) -> R,
    ) -> (R, u8) {
        self.cached(kept_all, |h| {
            if tracked {
                let t = TrackHost {
                    inner: h,
                    mask: std::cell::Cell::new(0),
                };
                let r = f(&t);
                (r, t.mask.get())
            } else {
                (f(h), 0)
            }
        })
    }

    /// The set of a loop per element (`for q(self)`), and the elements with no instance yet (against `existing`, the
    /// instances' keys), as `due_keyed` reads them. The `continue while` for the new elements is `due_alive_eval`'s.
    fn due_set_eval(
        &self,
        i: usize,
        h: &dyn Host,
        existing: &BTreeSet<Val>,
    ) -> Result<(BTreeSet<Val>, Vec<Val>), String> {
        let set = self.loops[i]
            .keyed
            .as_ref()
            .and_then(|(s, _)| s.as_ref())
            .map(|s| s.call(h))
            .unwrap_or(Ok(Val::None));
        match set {
            Ok(Val::Set(xs)) => {
                let new: Vec<Val> = xs
                    .iter()
                    .filter(|x| !existing.contains(*x))
                    .cloned()
                    .collect();
                Ok((xs.iter().cloned().collect(), new))
            }
            Ok(Val::None) => Ok((BTreeSet::new(), Vec::new())),
            Ok(other) => Err(format!(
                "the set of the loop per element {} gave {other:?}, no set",
                self.loops[i].name
            )),
            Err(f) => Err(fault_text(&f)),
        }
    }

    /// A loop per element's `continue while` for one new element (`due_keyed`'s spawn test).
    fn due_alive_eval(&self, i: usize, h: &dyn Host, x: &Val) -> bool {
        match &self.loops[i].alive {
            Some(a) => matches!(a.call(h, std::slice::from_ref(x)), Ok(Val::Bool(true))),
            None => true,
        }
    }

    /// A loop `for self`'s `continue while` (its spawn test at the due phase).
    fn due_spawn_eval(&self, i: usize, h: &dyn Host) -> bool {
        match &self.loops[i].alive {
            Some(a) => matches!(a.call(h, &[]), Ok(Val::Bool(true))),
            None => true,
        }
    }

    /// Does the loop per element `i` have a set (`for q(self)`)? A started loop has none: the due phase evaluates no
    /// set for it, and its instances never leave a set.
    fn has_set(&self, i: usize) -> bool {
        self.loops[i]
            .keyed
            .as_ref()
            .is_some_and(|(s, _)| s.is_some())
    }

    /// Is the loop `i` a started loop (`spawn ... for started`)?
    fn is_started(&self, i: usize) -> bool {
        self.loops[i]
            .keyed
            .as_ref()
            .is_some_and(|(s, _)| s.is_none())
    }

    /// The keys of a loop per element's instances now.
    fn inst_keys(&self, i: usize) -> BTreeSet<Val> {
        self.insts
            .of_loop(i)
            .into_iter()
            .map(|id| self.insts.by_id[&id].key.clone())
            .collect()
    }

    /// The due determination of a loop `for self` `i` (the spawn, cycle and wake test), against the due and running
    /// flags (`due`, `running`) as far as they are decided and the spawn test's outcome `spawn_ok` (true where no test
    /// ran): sets `due[i]` and answers whether the loop spawns and its due reason. The flags' writes are
    /// `due_loop_apply`'s.
    #[allow(clippy::too_many_arguments)]
    fn due_loop_skeleton(
        &self,
        i: usize,
        now: i64,
        due: &mut [bool],
        running: &[bool],
        spawn_ok: bool,
        woke: &BTreeSet<&str>,
        wakes_now: &BTreeMap<usize, String>,
    ) -> (bool, Option<String>) {
        let parent_due = self.loops[i].parent.is_none_or(|p| due[p] && running[p]);
        let mut spawn_now = false;
        let mut why = None;
        if !running[i] && parent_due && spawn_ok {
            spawn_now = true;
            why = Some("spawned".to_string());
        }
        // A loop spawned outside its stagger phase waits for its phase (its cycle test below then finds no last run and
        // the phase not met), instead of running at once and thinking on its caller's cadence from then on.
        if spawn_now && !phase_ok(self.loops[i].cycle, self.loops[i].stagger, now) {
            why = None;
        }
        if (running[i] || spawn_now) && self.loops[i].parent.is_none_or(|p| running[p]) {
            if why.is_none() {
                let l = &self.loops[i];
                let cycle_due = match l.last_run {
                    Some(t) => now - t >= l.cycle,
                    None => phase_ok(l.cycle, l.stagger, now),
                };
                if cycle_due {
                    why = Some("cycle".into());
                } else if let Some(w) = l.wakes.iter().find(|w| woke.contains(w.as_str())) {
                    why = Some(format!("woken by {w}"));
                } else if let Some(w) = wakes_now.get(&i) {
                    why = Some(w.clone());
                }
            }
            if why.is_some() {
                due[i] = true;
            }
        }
        (spawn_now, why)
    }

    /// The spawn a `due_loop_skeleton` decided, with its record line.
    fn due_loop_apply(
        &mut self,
        i: usize,
        spawn_now: bool,
        why: &Option<String>,
        loops_rec: &mut Vec<Value>,
    ) {
        if spawn_now {
            self.loops[i].running = true;
            self.loops[i].last_run = None;
        }
        if let Some(w) = why {
            loops_rec
                .push(json!({"loop": self.loops[i].name, "level": self.loops[i].level, "due": w}));
        }
    }

    /// The apply half of a loop per element's due phase (`due_keyed` after its evaluations: the set's fault or its ends
    /// and spawns, the squad grants, and each instance's due reason). `res` is its set evaluation where its parent is
    /// due (`None` there), `new_ok` the `continue while`'s answers for the set's new elements, in their order.
    #[allow(clippy::too_many_arguments)]
    fn due_keyed_apply(
        &mut self,
        i: usize,
        res: Option<Result<(BTreeSet<Val>, Vec<Val>), String>>,
        new_ok: &[bool],
        woke: &BTreeSet<&str>,
        frame: i64,
        due_insts: &mut Vec<u32>,
        loops_rec: &mut Vec<Value>,
    ) {
        let now = self.world.now;
        let Some(p) = self.loops[i].parent else {
            return;
        };
        if !self.loops[p].running {
            for id in self.insts.of_loop(i) {
                self.end_inst(id, "parent ended", "", &[], frame);
            }
            return;
        }
        let mut spawned: BTreeSet<u32> = BTreeSet::new();
        if let Some(res) = res {
            match res {
                Err(e) => {
                    self.faults += 1;
                    loops_rec.push(json!({"loop": self.loops[i].name, "level": self.loops[i].level, "fault": e}));
                }
                Ok((set, cands)) => {
                    for id in self.insts.of_loop(i) {
                        let gone = self
                            .insts
                            .by_id
                            .get(&id)
                            .is_some_and(|x| !set.contains(&x.key));
                        if gone {
                            self.end_inst(id, "left the set", "", &[], frame);
                        }
                    }
                    for (k, ok) in cands.into_iter().zip(new_ok.iter()) {
                        if !ok {
                            continue;
                        }
                        let record = self.loops[i].record_spec.as_ref().map(RecordSpec::start);
                        let id = self.insts.spawn(i, k.clone(), record);
                        spawned.insert(id);
                        // a grouped loop's instance is a task (the store is empty with the tasks off)
                        if self.world.tasks.loops.contains_key(&i) {
                            self.world.tasks.begin(id, i, k.clone(), now);
                        }
                        let (name, parent) =
                            (self.loops[i].name.clone(), self.loops[p].name.clone());
                        self.insts.line(
                            frame,
                            now,
                            "spawn",
                            json!({"loop": name, "key": show(&k), "id": id, "parent": parent, "why": "in the set"}),
                        );
                    }
                }
            }
        }
        self.sync_squad_grants(i, frame, SQUAD_GRANT_DUE);
        let started_loop = self.is_started(i);
        let l = &self.loops[i];
        for id in self.insts.of_loop(i) {
            let x = &self.insts.by_id[&id];
            // its own event (an answer to its request), where its loop wakes on it
            let own_event = x
                .events
                .iter()
                .find(|(e, _)| l.wakes.iter().any(|w| w == e))
                .map(|(e, r)| format!("woken by {e} (request {r})"));
            // A slowed loop's instance first runs in its stagger phase (its key's offset), and from then every cycle;
            // an answer to its own request still wakes it at once.
            let phase_ok = phase_ok(l.cycle, inst_offset(l, &x.key), now);
            let cycle_due = match x.last_run {
                Some(t) => now - t >= l.cycle,
                None => phase_ok,
            };
            let why = if spawned.contains(&id) && phase_ok {
                Some("spawned".to_string())
            } else if started_loop && x.last_run.is_none() {
                // a started instance runs from the full think after its start
                Some("started".to_string())
            } else if own_event.is_some() {
                own_event
            } else if cycle_due {
                Some("cycle".to_string())
            } else {
                l.wakes
                    .iter()
                    .find(|w| woke.contains(w.as_str()))
                    .map(|w| format!("woken by {w}"))
            };
            if let Some(w) = why {
                due_insts.push(id);
                loops_rec.push(json!({"loop": l.name, "level": l.level, "due": w, "key": show(&x.key), "id": id}));
            }
        }
    }

    /// The due phase in the loops' order, loop by loop (`order`: parents before their children): each loop's
    /// evaluations run just before its apply.
    #[allow(clippy::too_many_arguments)]
    fn due_sequential(
        &mut self,
        order: &[usize],
        now: i64,
        woke: &BTreeSet<&str>,
        wakes_now: &BTreeMap<usize, String>,
        kept_all: &taclang::compile::ThinkCache,
        frame: i64,
        due: &mut [bool],
        due_insts: &mut Vec<u32>,
        loops_rec: &mut Vec<Value>,
    ) {
        let mut running: Vec<bool> = self.loops.iter().map(|l| l.running).collect();
        for &i in order {
            if self.loops[i].keyed.is_some() {
                // The set is evaluated while the parent runs, not only while it is due: a slowed parent (cycle over a
                // second) still spawns and ends its instances within a think; the instances' own cycles gate their
                // forms. At a parent cycle of 1 s this is the parent's due. A started loop has no set to evaluate.
                let (res, new_ok) = match self.loops[i].parent {
                    Some(p) if self.loops[p].running && self.has_set(i) => {
                        let existing = self.inst_keys(i);
                        let (res, _) =
                            self.due_eval(kept_all, false, |h| self.due_set_eval(i, h, &existing));
                        let new_ok = match &res {
                            Ok((_, cands)) => cands
                                .iter()
                                .map(|x| {
                                    self.due_eval(kept_all, false, |h| self.due_alive_eval(i, h, x))
                                        .0
                                })
                                .collect(),
                            Err(_) => Vec::new(),
                        };
                        (Some(res), new_ok)
                    }
                    _ => (None, Vec::new()),
                };
                self.due_keyed_apply(i, res, &new_ok, woke, frame, due_insts, loops_rec);
                continue;
            }
            let parent_due = self.loops[i].parent.is_none_or(|p| due[p] && running[p]);
            let spawn_ok = if !running[i] && parent_due && self.loops[i].alive.is_some() {
                self.due_eval(kept_all, false, |h| self.due_spawn_eval(i, h))
                    .0
            } else {
                true
            };
            let (spawn_now, why) =
                self.due_loop_skeleton(i, now, due, &running, spawn_ok, woke, wakes_now);
            self.due_loop_apply(i, spawn_now, &why, loops_rec);
            running[i] = self.loops[i].running;
        }
    }

    /// Does a loop per element's apply write what a later frame reads (its instances ended or spawned, or its squad
    /// grants brought up to date)? `running` is the skeleton's flags.
    fn due_may_write(
        &self,
        i: usize,
        running: &[bool],
        res: Option<&Result<(BTreeSet<Val>, Vec<Val>), String>>,
        existing: &BTreeSet<Val>,
    ) -> bool {
        if self.loops[i].keyed.is_none() {
            return false;
        }
        let Some(p) = self.loops[i].parent else {
            return false;
        };
        if !running[p] {
            return true;
        }
        let squad = |k: &Val| matches!(k, Val::Ent(k2, _) if *k2 == SQUAD);
        let sync = self.world.owners.on
            && (existing.iter().any(squad)
                || res.is_some_and(|r| match r {
                    Ok((_, cands)) => cands.iter().any(squad),
                    Err(_) => false,
                }));
        match res {
            None | Some(Err(_)) => sync,
            Some(Ok((set, cands))) => {
                sync || !cands.is_empty() || existing.iter().any(|k| !set.contains(k))
            }
        }
    }

    /// The due phase. At a full think its evaluations run level by level on the decide threads (a loop's spawn test and
    /// a keyed loop's set and spawn tests, each in its own frame, gated by the skeleton flags its ancestors decided),
    /// the applies then run in the loops' order. A draw without `once`, or a frame that read the state an earlier apply
    /// writes, evaluates the phase again in order (`due_sequential`). Answers the due flags, the due instances and the
    /// loops' record lines.
    #[allow(clippy::too_many_arguments)]
    fn due_phase(
        &mut self,
        micro: bool,
        now: i64,
        frame: i64,
        woke: &BTreeSet<&str>,
        wakes_now: &BTreeMap<usize, String>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> (Vec<bool>, Vec<u32>, Vec<Value>) {
        let mut due = vec![false; self.loops.len()];
        let mut loops_rec = Vec::new();
        let mut due_insts: Vec<u32> = Vec::new();
        // Parents before their children: every loop in the texts' order, its ancestors before it even where their text
        // stands later (a tactic in a file that sorts before the campaign's), so its parent's due flag is decided when
        // it is looked at.
        let mut order = Vec::with_capacity(self.loops.len());
        let mut placed = vec![false; self.loops.len()];
        for i in 0..self.loops.len() {
            let mut line = self.chain(i);
            line.reverse();
            for j in line {
                if !placed[j] {
                    placed[j] = true;
                    order.push(j);
                }
            }
        }
        if micro {
            for &i in &order {
                let l = &self.loops[i];
                due[i] = l.micro && l.running && l.parent.is_none_or(|p| self.loops[p].running);
            }
            return (due, due_insts, loops_rec);
        }
        if !self.par_frames(false) {
            self.due_sequential(
                &order,
                now,
                woke,
                wakes_now,
                kept_all,
                frame,
                &mut due,
                &mut due_insts,
                &mut loops_rec,
            );
            return (due, due_insts, loops_rec);
        }
        // The parallel attempt: evaluations level by level (depth in the loop tree), applies deferred.
        let before = self.world.draws.clone();
        let mut running: Vec<bool> = self.loops.iter().map(|l| l.running).collect();
        let existing_map: BTreeMap<usize, BTreeSet<Val>> = self
            .loops
            .iter()
            .enumerate()
            .filter(|(_, l)| l.keyed.is_some())
            .map(|(i, _)| (i, self.inst_keys(i)))
            .collect();
        let mut spawn_oks: BTreeMap<usize, bool> = BTreeMap::new();
        let mut set_res: BTreeMap<usize, Result<(BTreeSet<Val>, Vec<Val>), String>> =
            BTreeMap::new();
        let mut alive_oks: BTreeMap<usize, Vec<bool>> = BTreeMap::new();
        let mut masks: BTreeMap<usize, u8> = BTreeMap::new();
        let mut decided: BTreeMap<usize, (bool, Option<String>)> = BTreeMap::new();
        let threads = self.decide_threads;
        let mut levels: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &i in &order {
            levels.entry(self.chain(i).len() - 1).or_default().push(i);
        }
        for (_, level) in &levels {
            // Batch 1: the spawn tests of the loops `for self` that spawn, the sets of the loops per element whose
            // parent is due (their ancestors' skeleton flags are decided).
            struct J1 {
                i: usize,
                keyed: bool,
            }
            let mut tasks: Vec<J1> = Vec::new();
            for &i in level {
                if self.loops[i].keyed.is_some() {
                    if let Some(p) = self.loops[i].parent {
                        // as in `due_sequential`: the set while the parent runs. A started loop has none.
                        if running[p] && self.has_set(i) {
                            tasks.push(J1 { i, keyed: true });
                        }
                    }
                } else if !running[i]
                    && self.loops[i].parent.is_none_or(|p| due[p] && running[p])
                    && self.loops[i].alive.is_some()
                {
                    tasks.push(J1 { i, keyed: false });
                }
            }
            enum R1 {
                Spawn(bool),
                Set(Result<(BTreeSet<Val>, Vec<Val>), String>),
            }
            let results1 = run_parallel(tasks.len(), threads, |j| {
                let (r, m) = if tasks[j].keyed {
                    let i = tasks[j].i;
                    let (r, m) = self.due_eval(kept_all, true, |h| {
                        self.due_set_eval(i, h, &existing_map[&i])
                    });
                    (R1::Set(r), m)
                } else {
                    let i = tasks[j].i;
                    let (r, m) = self.due_eval(kept_all, true, |h| self.due_spawn_eval(i, h));
                    (R1::Spawn(r), m)
                };
                (r, m)
            });
            for (task, (r, m)) in tasks.iter().zip(results1) {
                *masks.entry(task.i).or_insert(0) |= m;
                match r {
                    R1::Spawn(ok) => {
                        spawn_oks.insert(task.i, ok);
                    }
                    R1::Set(res) => {
                        set_res.insert(task.i, res);
                    }
                }
            }
            // Batch 2: the spawn tests of the sets' new elements.
            struct J2 {
                i: usize,
                x: Val,
            }
            let mut tasks2: Vec<J2> = Vec::new();
            for &i in level {
                if let Some(Ok((_, cands))) = set_res.get(&i) {
                    for x in cands {
                        tasks2.push(J2 { i, x: x.clone() });
                    }
                }
            }
            let results2 = run_parallel(tasks2.len(), threads, |j| {
                let (r, m) = self.due_eval(kept_all, true, |h| {
                    self.due_alive_eval(tasks2[j].i, h, &tasks2[j].x)
                });
                (r, m)
            });
            for (task, (ok, m)) in tasks2.iter().zip(results2) {
                *masks.entry(task.i).or_insert(0) |= m;
                alive_oks.entry(task.i).or_default().push(ok);
            }
            // The level's skeleton (the flags its children are gated on).
            for &i in level {
                if self.loops[i].keyed.is_none() {
                    let ok = spawn_oks.get(&i).copied().unwrap_or(true);
                    let (spawn_now, why) =
                        self.due_loop_skeleton(i, now, &mut due, &running, ok, woke, wakes_now);
                    running[i] = running[i] || spawn_now;
                    decided.insert(i, (spawn_now, why));
                }
            }
        }
        let reads: Vec<u8> = order
            .iter()
            .map(|&i| masks.get(&i).copied().unwrap_or(0))
            .collect();
        let empty = BTreeSet::new();
        let writes: Vec<bool> = order
            .iter()
            .map(|&i| {
                self.due_may_write(
                    i,
                    &running,
                    set_res.get(&i),
                    existing_map.get(&i).unwrap_or(&empty),
                )
            })
            .collect();
        if self.world.draws != before || read_after_write(&reads, &writes) {
            self.world.draws.restore(&before);
            self.due_fallback += 1;
            let _h = hscope("due.again");
            let mut due = vec![false; self.loops.len()];
            self.due_sequential(
                &order,
                now,
                woke,
                wakes_now,
                kept_all,
                frame,
                &mut due,
                &mut due_insts,
                &mut loops_rec,
            );
            return (due, due_insts, loops_rec);
        }
        self.due_parallel += 1;
        for &i in &order {
            if self.loops[i].keyed.is_some() {
                let res = set_res.remove(&i);
                let oks = alive_oks.remove(&i).unwrap_or_default();
                self.due_keyed_apply(i, res, &oks, woke, frame, &mut due_insts, &mut loops_rec);
            } else {
                let (spawn_now, why) = decided.remove(&i).unwrap_or((false, None));
                self.due_loop_apply(i, spawn_now, &why, &mut loops_rec);
            }
        }
        (due, due_insts, loops_rec)
    }

    // ---- the assess phase ----

    /// One due loop's assess apply (the fault counted and recorded, its outcome recorded, an end or abort ending the
    /// loop), from its evaluations' results.
    fn assess_loop_apply(
        &mut self,
        micro: bool,
        i: usize,
        now: i64,
        frame: i64,
        alive: &Option<(Result<Val, Fault>, Option<bool>)>,
        result: &Option<(String, String)>,
        assess_rec: &mut Vec<Value>,
    ) {
        if !micro {
            self.loops[i].last_run = Some(now);
        }
        let alive_b = alive.as_ref().and_then(|a| a.1);
        if let Some((Err(f), _)) = alive {
            self.faults += 1;
            assess_rec.push(
                json!({"loop": self.loops[i].name, "outcome": "fault", "reason": fault_text(f)}),
            );
        }
        let (kind, reason) = match result {
            Some(r) => r.clone(),
            None => match alive_b {
                Some(false) => ("end".to_string(), "its continue while failed".to_string()),
                Some(true) => (
                    "continue".to_string(),
                    "its continue while holds".to_string(),
                ),
                None => ("continue".to_string(), String::new()),
            },
        };
        if kind == "end" || kind == "abort" {
            self.end_loop(i, frame);
        }
        if alive_b.is_some() || kind != "continue" {
            assess_rec.push(json!({"loop": self.loops[i].name, "outcome": kind, "reason": reason}));
        }
    }

    /// The assess of the loops due this think, one after another.
    #[allow(clippy::too_many_arguments)]
    fn assess_loops_seq(
        &mut self,
        micro: bool,
        now: i64,
        frame: i64,
        due: &[bool],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Vec<Value> {
        let mut assess_rec = Vec::new();
        for i in (0..self.loops.len()).filter(|&i| due[i]) {
            let records = self.records_of(i);
            let (alive, result) = self.reading(kept_all, assessment, records, |h| {
                let ask = self.explain_loop(i, None);
                let (alive, result) = self.read_loop(i, h, event_names, now);
                if let (Some(ask), Some((v, _))) = (&ask, &alive) {
                    self.explain_while(ask, i, None, None, h, assessment, v);
                }
                (alive, result)
            });
            self.assess_loop_apply(micro, i, now, frame, &alive, &result, &mut assess_rec);
        }
        assess_rec
    }

    /// The assess of the loops due this think on the decide threads: every frame evaluated against the
    /// phase's state, the results applied in order. `None` (the caller evaluates in order): a draw
    /// without `once` drew, a frozen metric was missed, or a frame read the state an earlier outcome
    /// writes (an end).
    #[allow(clippy::too_many_arguments)]
    fn assess_loops_par(
        &mut self,
        micro: bool,
        now: i64,
        frame: i64,
        due: &[bool],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Option<Vec<Value>> {
        let tasks: Vec<usize> = (0..self.loops.len()).filter(|&i| due[i]).collect();
        if tasks.len() < 2 {
            return None;
        }
        let records: Vec<Vec<&Record>> = tasks.iter().map(|&i| self.records_of(i)).collect();
        let tried = self.attempt(assessment, || {
            run_parallel(tasks.len(), self.decide_threads, |j| {
                self.reading(kept_all, assessment, records[j].clone(), |h| {
                    let t = TrackHost {
                        inner: h,
                        mask: std::cell::Cell::new(0),
                    };
                    let read = self.read_loop(tasks[j], &t, event_names, now);
                    (read, t.mask.get())
                })
            })
        });
        // no frame may have read the state an earlier outcome writes
        let stands = tried.filter(|results| {
            let writes: Vec<bool> = results
                .iter()
                .map(|((alive, res), _)| {
                    // An end writes (its loop ends) however it was decided: an outcome's, or the
                    // `continue while` failing where the loop has no outcomes.
                    let kind = match res {
                        Some(r) => r.0.as_str(),
                        None => match alive.as_ref().and_then(|a| a.1) {
                            Some(false) => "end",
                            _ => "continue",
                        },
                    };
                    matches!(kind, "end" | "abort")
                })
                .collect();
            let reads: Vec<u8> = results.iter().map(|(_, m)| *m).collect();
            !read_after_write(&reads, &writes)
        });
        let Some(results) = stands else {
            self.assess_fallback += 1;
            return None;
        };
        self.assess_parallel += 1;
        let mut assess_rec = Vec::new();
        for (j, ((alive, result), _)) in results.into_iter().enumerate() {
            self.assess_loop_apply(
                micro,
                tasks[j],
                now,
                frame,
                &alive,
                &result,
                &mut assess_rec,
            );
        }
        Some(assess_rec)
    }

    /// The assess of the due loops: on the decide threads where `par_frames` allows (a full think), in
    /// order otherwise or after a parallel attempt that could not stand.
    #[allow(clippy::too_many_arguments)]
    fn assess_loops(
        &mut self,
        micro: bool,
        now: i64,
        frame: i64,
        due: &[bool],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Vec<Value> {
        if self.par_frames(micro) {
            if let Some(r) =
                self.assess_loops_par(micro, now, frame, due, event_names, assessment, kept_all)
            {
                return r;
            }
        }
        self.assess_loops_seq(micro, now, frame, due, event_names, assessment, kept_all)
    }

    /// One due instance's assess apply (its handovers, its fault, its outcome, its end), from its evaluations' results.
    #[allow(clippy::too_many_arguments)]
    fn assess_inst_apply(
        &mut self,
        id: u32,
        li: usize,
        key: &Val,
        alive: &Option<(Result<Val, Fault>, Option<bool>)>,
        result: &Option<(String, String, Vec<String>)>,
        handover: Option<outcome::AssessResult>,
        now: i64,
        frame: i64,
        assess_rec: &mut Vec<Value>,
    ) {
        if let Some(x) = self.insts.by_id.get_mut(&id) {
            x.last_run = Some(now);
            x.events.clear();
        }
        if let Some(r) = handover {
            if self.world.board.on {
                self.handovers_of(id, li, key, r, frame);
            }
        }
        let alive_b = alive.as_ref().and_then(|a| a.1);
        let lname = self.loops[li].name.clone();
        let shown = show(key);
        if let Some((Err(f), _)) = alive {
            self.faults += 1;
            assess_rec.push(
                json!({"loop": lname, "key": shown, "id": id, "outcome": "fault",
                                   "reason": fault_text(f)}),
            );
        }
        let (kind, reason, frees) = match result {
            Some(r) => r.clone(),
            None => match alive_b {
                Some(false) => (
                    "end".to_string(),
                    "its continue while failed".to_string(),
                    Vec::new(),
                ),
                Some(true) => (
                    "continue".to_string(),
                    "its continue while holds".to_string(),
                    Vec::new(),
                ),
                None => ("continue".to_string(), String::new(), Vec::new()),
            },
        };
        if alive_b.is_some() || kind != "continue" {
            assess_rec.push(
                json!({"loop": lname, "key": shown, "id": id, "outcome": kind,
                                   "reason": reason}),
            );
        }
        if kind == "end" || kind == "abort" {
            self.end_inst(id, &kind, &reason, &frees, frame);
        }
    }

    /// Is the task instance `id` of loop `li` younger than its tactic's `at least D`? Then its assess reads only its
    /// `abort on` reasons (`outcome::evaluate_young`), not its `continue while`. D is read in the instance's frame with
    /// its key; a D that faults or is no number holds nothing back. Never with the tasks off (no task instance).
    fn young(&self, li: usize, id: u32, h: &dyn Host, key: &Val, now: i64) -> bool {
        let Some(ji) = self.world.tasks.insts.get(&id) else {
            return false;
        };
        let Some(f) = self
            .program
            .tree
            .as_ref()
            .and_then(|t| t.loops.get(li))
            .and_then(|t| t.at_least.as_ref())
        else {
            return false;
        };
        match f.call(h, std::slice::from_ref(key)) {
            Ok(Val::Num(d)) => (now - ji.started) * MILLI < d,
            _ => false,
        }
    }

    /// A loop for `self` assessed, read from `h`: its `continue while`, then its outcomes.
    fn read_loop(&self, i: usize, h: &dyn Host, events: &[&str], now: i64) -> (Alive, LoopResult) {
        let alive = read_alive(self.loops[i].alive.as_ref().map(|a| a.call(h, &[])));
        let alive_b = alive.as_ref().and_then(|a| a.1);
        let result = self.loops[i].outcomes.as_ref().map(|o| {
            let r = outcome::evaluate(o, alive_b, h, &[], events, now, 1000);
            (r.kind.name().to_string(), r.reason)
        });
        (alive, result)
    }

    /// The instance `id` as its assess reads it; `None`: it is gone.
    fn due_inst(&self, id: u32) -> Option<DueInst> {
        self.insts.by_id.get(&id).map(|x| DueInst {
            id,
            li: x.li,
            key: x.key.clone(),
            own_events: x.events.iter().map(|(e, _)| e.clone()).collect(),
        })
    }

    /// A due instance assessed, read from `h`: its `continue while`, then its outcomes on the think's events and its
    /// own. `young` (`Runtime::young`): its `abort on` reasons only.
    fn read_inst(
        &self,
        task: &DueInst,
        h: &dyn Host,
        young: bool,
        event_names: &[&str],
        now: i64,
    ) -> InstResult {
        let mut ev: Vec<&str> = event_names.to_vec();
        ev.extend(task.own_events.iter().map(String::as_str));
        let args = std::slice::from_ref(&task.key);
        let l = &self.loops[task.li];
        let alive = if young {
            None
        } else {
            read_alive(l.alive.as_ref().map(|a| a.call(h, args)))
        };
        let alive_b = alive.as_ref().and_then(|a| a.1);
        let mut handover: Option<outcome::AssessResult> = None;
        let result = l.outcomes.as_ref().map(|o| {
            let r = if young {
                outcome::evaluate_young(o, h, args, &ev)
            } else {
                outcome::evaluate(o, alive_b, h, args, &ev, now, 1000)
            };
            let out = (r.kind.name().to_string(), r.reason.clone(), r.frees.clone());
            handover = Some(r);
            out
        });
        (alive, result, handover)
    }

    /// The assess of the due instances, one after another.
    #[allow(clippy::too_many_arguments)]
    fn assess_insts_seq(
        &mut self,
        now: i64,
        frame: i64,
        due_insts: &[u32],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Vec<Value> {
        let mut assess_rec = Vec::new();
        for &id in due_insts {
            let Some(task) = self.due_inst(id) else {
                continue;
            };
            let (alive, result, handover) = binding::eval_at((task.li, Some(id)), || {
                // the think's versioned cache, in the values that read nothing of the instance
                // (`Host::instance_frame`): `continue while K in keys(self)` is computed once a think
                let records = self.records_of_inst(id);
                self.reading(kept_all, assessment, records, |h| {
                    // a task younger than its `at least`: its `abort on` reasons only
                    let young = self.young(task.li, id, h, &task.key, now);
                    let ask = (!young)
                        .then(|| self.explain_loop(task.li, Some(&task.key)))
                        .flatten();
                    let read = self.read_inst(&task, h, young, event_names, now);
                    if let (Some(ask), Some((v, _))) = (&ask, &read.0) {
                        let key = Some(&task.key);
                        self.explain_while(ask, task.li, Some(id), key, h, assessment, v);
                    }
                    read
                })
            });
            self.assess_inst_apply(
                id,
                task.li,
                &task.key,
                &alive,
                &result,
                handover,
                now,
                frame,
                &mut assess_rec,
            );
        }
        assess_rec
    }

    /// The assess of the due instances on the decide threads: every frame evaluated against the phase's
    /// state (its loop's records and its own events handed to it), the results applied in order.
    /// `None` (the caller evaluates in order): a draw without `once` drew, a frozen metric was missed,
    /// or a frame read the state an earlier instance's handover or end writes.
    #[allow(clippy::too_many_arguments)]
    fn assess_insts_par(
        &mut self,
        now: i64,
        frame: i64,
        due_insts: &[u32],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Option<Vec<Value>> {
        let tasks: Vec<DueInst> = due_insts
            .iter()
            .filter_map(|&id| self.due_inst(id))
            .collect();
        if tasks.len() < 2 {
            return None;
        }
        let records: Vec<Vec<&Record>> = tasks.iter().map(|j| self.records_of_inst(j.id)).collect();
        let tried = self.attempt(assessment, || {
            run_parallel(tasks.len(), self.decide_threads, |j| {
                let task = &tasks[j];
                binding::eval_at((task.li, Some(task.id)), || {
                    self.reading(kept_all, assessment, records[j].clone(), |h| {
                        let t = TrackHost {
                            inner: h,
                            mask: std::cell::Cell::new(0),
                        };
                        // a task younger than its `at least`: its `abort on` reasons only
                        let young = self.young(task.li, task.id, &t, &task.key, now);
                        let read = self.read_inst(task, &t, young, event_names, now);
                        (read, t.mask.get())
                    })
                })
            })
        });
        let board_on = self.world.board.on;
        // no frame may have read the state an earlier instance's handover or end writes
        let stands = tried.filter(|results| {
            let writes: Vec<bool> = results
                .iter()
                .map(|((alive, result, handover), _)| {
                    // A handover writes the board (where it runs), an end writes it and the owner table,
                    // however the end was decided (an outcome's, or the `continue while` failing).
                    let kind = match result {
                        Some(r) => r.0.as_str(),
                        None => match alive.as_ref().and_then(|a| a.1) {
                            Some(false) => "end",
                            _ => "continue",
                        },
                    };
                    (board_on && handover.is_some()) || matches!(kind, "end" | "abort")
                })
                .collect();
            let reads: Vec<u8> = results.iter().map(|(_, m)| *m).collect();
            !read_after_write(&reads, &writes)
        });
        let Some(results) = stands else {
            self.assess_fallback += 1;
            return None;
        };
        self.assess_parallel += 1;
        let mut assess_rec = Vec::new();
        for (task, ((alive, result, handover), _)) in tasks.iter().zip(results) {
            self.assess_inst_apply(
                task.id,
                task.li,
                &task.key,
                &alive,
                &result,
                handover,
                now,
                frame,
                &mut assess_rec,
            );
        }
        Some(assess_rec)
    }

    /// A request its addressee did not answer in a think it was due (made before this think) closes as no answer; the
    /// asker hears it. Runs after the instances' assess, in order.
    fn assess_unanswered(&mut self, frame: i64, now: i64, due: &[bool]) {
        if self.world.board.on {
            let think = self.thinks;
            let unanswered: Vec<u32> = self
                .world
                .board
                .requests
                .values()
                .filter(|r| {
                    r.verdict == crate::board::Verdict::Open
                        && r.think < think
                        && due.get(r.to_li).copied().unwrap_or(false)
                })
                .map(|r| r.id)
                .collect();
            for rid in unanswered {
                let Some(r) = self.world.board.requests.get_mut(&rid) else {
                    continue;
                };
                r.verdict = crate::board::Verdict::NoAnswer;
                let (asker, by) = (r.from, r.to_label.clone());
                if let Some(x) = self.insts.by_id.get_mut(&asker) {
                    x.inbox.push(("escalation_answered".into(), rid));
                }
                self.insts.line(
                    frame,
                    now,
                    "answer",
                    json!({"id": rid, "by": by, "form": null, "verdict": "rq_none", "units": [],
                           "until": null, "choice": null, "why": "no answer"}),
                );
            }
        }
    }

    /// The assess of the due instances: on the decide threads where `par_frames` allows (a full think),
    /// in order otherwise or after a parallel attempt that could not stand; then the unanswered requests.
    #[allow(clippy::too_many_arguments)]
    fn assess_insts(
        &mut self,
        now: i64,
        frame: i64,
        due_insts: &[u32],
        due: &[bool],
        event_names: &[&str],
        assessment: Option<&Assessment>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Vec<Value> {
        let rec = if self.par_frames(false) {
            match self.assess_insts_par(now, frame, due_insts, event_names, assessment, kept_all) {
                Some(r) => r,
                None => {
                    self.assess_insts_seq(now, frame, due_insts, event_names, assessment, kept_all)
                }
            }
        } else {
            self.assess_insts_seq(now, frame, due_insts, event_names, assessment, kept_all)
        };
        self.assess_unanswered(frame, now, due);
        rec
    }

    /// The squads of a loop per element. The members of a squad that keys an instance are the instance's grant at its
    /// mission's group priority (`host.group_prio_<mission>`): a member that joined is granted, one that left is no
    /// longer. A mission without a group priority grants nothing (any claim takes its members, as for every squad). A
    /// member another owner holds is left to it (it leaves the squad at the think's end).
    ///
    /// It runs again for every such loop at the end of the due phase and at the full think's end
    /// (`sync_all_squad_grants`): a member left free by an owner that lapsed, ended or freed it after its loop's due
    /// phase (an instance of a later loop that ended, an assess's end) or that joined (or whose squad got a held
    /// mission) at the think's end is its squad's again before the next decide and the micro thinks between. `why`
    /// names the pass on the handover line.
    fn sync_squad_grants(&mut self, i: usize, frame: i64, why: &str) {
        use crate::owners::Owner;
        if !self.world.owners.on {
            return;
        }
        let (now, think) = (self.world.now, self.thinks);
        for id in self.insts.of_loop(i) {
            let Val::Ent(k, sid) = self.insts.by_id[&id].key.clone() else {
                continue;
            };
            if k != binding::SQUAD {
                continue;
            }
            // a squad a squad tactic holds: its members are that task's, no loop is granted them
            if self.world.tasks.squads.contains_key(&sid) {
                continue;
            }
            let Some(holder) = self.holder_of(id) else {
                continue;
            };
            let squad = self.world.squads.get(sid).cloned();
            let prio = squad
                .as_ref()
                .and_then(|_| binding::group_priority(&self.world, sid));
            let members: BTreeSet<i64> = match (&squad, prio) {
                (Some(s), Some(_)) => s
                    .units
                    .iter()
                    .copied()
                    .filter(|u| self.world.units.contains_key(u))
                    .collect(),
                _ => BTreeSet::new(),
            };
            let o = &mut self.world.owners;
            let gone: Vec<i64> =
                o.of.iter()
                    .filter(|(u, w)| {
                        w.granted && w.holder.as_ref() == Some(&holder) && !members.contains(u)
                    })
                    .map(|(u, _)| *u)
                    .collect();
            for u in gone {
                o.take_off(frame, now, u, "left the squad");
            }
            let (Some(s), Some(p)) = (squad, prio) else {
                continue;
            };
            let tag_name = self
                .enum_name(&s.mission)
                .as_str()
                .map_or_else(|| "?".to_string(), str::to_string);
            let o = &mut self.world.owners;
            for u in members {
                if o.claim_of(u, now, think).is_some() {
                    continue; // held already: by this instance, or by another owner it leaves the squad to
                }
                // (no form granted it: the squad's members keep the group's priority against every form)
                let w = Owner::granted(
                    s.mission.clone(),
                    tag_name.clone(),
                    format!("squad {sid}"),
                    p,
                    holder.clone(),
                    format!("squad {sid}"),
                    now,
                    think,
                );
                o.count_take(false);
                o.put(frame, now, u, w, None, why);
            }
        }
    }

    /// A reaction fires: its marks apply, its line goes to the trace (`of`: the event's own field) and its orders
    /// become a candidate keyed by `key`.
    #[allow(clippy::too_many_arguments)]
    fn react(
        &mut self,
        rname: &str,
        args: &[Val],
        at: Option<Val>,
        key: Val,
        of: (&str, Value),
        kept: &taclang::compile::ThinkCache,
        micro: bool,
        cands: &mut Vec<Cand>,
        recs: &mut Vec<Value>,
        decisions: &mut Vec<Value>,
    ) {
        let r = &self.program.reactions[rname];
        let (priority, event) = (r.priority, r.event.clone());
        let fired = self.cached(kept, |h| r.fire(h, args, at));
        match fired {
            Ok(None) => {}
            Ok(Some(effects)) => {
                let mut marks = Vec::new();
                let mut calls = Vec::new();
                for ef in effects {
                    match ef {
                        Effect::Mark { .. } => marks.extend(self.apply_mark(&ef)),
                        Effect::Call { .. } => calls.push(ef),
                        Effect::Queue { .. } | Effect::Start { .. } => {}
                    }
                }
                let mut line = json!({"rule": rname, "event": event});
                line[of.0] = of.1;
                line["marks"] = json!(marks);
                line["orders"] = json!(calls.len());
                recs.push(line);
                if !calls.is_empty() {
                    cands.push(Cand {
                        form: rname.to_string(),
                        looped: "(observe)".into(),
                        priority,
                        order: self.order.get(rname).copied().unwrap_or(usize::MAX),
                        seq: cands.len(),
                        key: Some(key),
                        effects: calls,
                        micro,
                        ..Default::default()
                    });
                }
            }
            Err(f) => {
                self.faults += 1;
                decisions.push(json!({"rule": rname, "loop": "(observe)", "outcome": "fault", "reason": fault_text(&f)}));
            }
        }
    }

    /// The squads' grants brought up to date for every loop per element (a loop keyed by anything but squads, or a
    /// squad mission without a group priority, grants nothing).
    fn sync_all_squad_grants(&mut self, frame: i64, why: &str) {
        if !self.world.owners.on {
            return;
        }
        for i in 0..self.loops.len() {
            if self.loops[i].keyed.is_some() {
                self.sync_squad_grants(i, frame, why);
            }
        }
    }

    /// An instance's assess result's handovers: a change's plan (`to P`) and proposal (its own options kept for the
    /// next decide, an option of an ancestor's authority sent up as a request that wakes the addressee for the next
    /// full think, one open request per option), a continue's end of the pending proposal, and the informs (the
    /// parent's fact marked at the next full think; the parent woken where it `wakes on informed`).
    fn handovers_of(
        &mut self,
        id: u32,
        li: usize,
        key: &Val,
        r: outcome::AssessResult,
        frame: i64,
    ) {
        use crate::board::{Pending, Request, Verdict};
        let now = self.world.now;
        let label = self.inst_label(id);
        let parent = self.loops[li].parent;
        match r.kind {
            outcome::Kind::Continue => {
                self.world.board.proposals.remove(&id);
            }
            outcome::Kind::Change => {
                if let Some(plan) = &r.to {
                    self.world.board.plans.insert(id, plan.clone());
                    self.insts
                        .line(frame, now, "plan", json!({"from": label, "plan": plan}));
                }
                if let Some(p) = &r.proposal {
                    let milli = |v: i64| v as f64 / MILLI as f64;
                    let deficit = json!({"metric": p.metric, "reading": p.reading.v.map(milli),
                                         "needed": milli(p.needed), "at_least": p.at_least});
                    let options: Vec<Value> = p
                        .candidates
                        .iter()
                        .map(|c| {
                            json!({"name": c.name, "own": c.own, "cost": c.cost.map(milli),
                                   "effect": c.effect.map(milli),
                                   "escalate": c.escalate.as_ref().map(|e| json!({"to": e.to, "asks": e.asks}))})
                        })
                        .collect();
                    self.insts.line(
                        frame,
                        now,
                        "propose",
                        json!({"from": label, "loop": self.loops[li].name, "key": show(key), "id": id,
                               "deficit": deficit, "options": options}),
                    );
                    self.world.board.proposals.insert(
                        id,
                        Pending {
                            options: p
                                .candidates
                                .iter()
                                .map(|c| (c.name.clone(), c.own))
                                .collect(),
                        },
                    );
                    for c in p.candidates.iter().filter(|c| !c.own) {
                        if self.world.board.pending_for(id, &c.name, now) {
                            continue;
                        }
                        // the addressee: the parent, or an ancestor named; an option without an escalation asks the
                        // parent to decide it
                        let (to, asks, assets) = match &c.escalate {
                            Some(e) => (e.to.clone(), e.asks.clone(), e.assets.clone()),
                            None => (
                                "parent".to_string(),
                                vec![format!("decide {{{}}}", c.name)],
                                Vec::new(),
                            ),
                        };
                        let to_li = match to.as_str() {
                            "parent" => parent,
                            name => self
                                .loop_index(name)
                                .filter(|&a| self.chain(li).contains(&a) && a != li),
                        };
                        let Some(to_li) = to_li else {
                            self.faults += 1;
                            self.insts.line(
                                frame,
                                now,
                                "escalate",
                                json!({"from": label, "loop": self.loops[li].name, "key": show(key), "id": null,
                                       "to": to, "option": c.name, "asks": asks,
                                       "fault": "no ancestor loop of that name"}),
                            );
                            continue;
                        };
                        let ask_kinds: Vec<&'static str> = asks
                            .iter()
                            .filter_map(|a| {
                                ["assets", "authority", "decide"]
                                    .into_iter()
                                    .find(|k| a.starts_with(k))
                            })
                            .collect();
                        let b = &mut self.world.board;
                        b.last += 1;
                        let rid = b.last;
                        let to_label = self.loops[to_li].name.clone();
                        b.requests.insert(
                            rid,
                            Request {
                                id: rid,
                                from: id,
                                from_li: li,
                                key: key.clone(),
                                to_li,
                                to_label: to_label.clone(),
                                option: c.name.clone(),
                                ask_kinds,
                                assets,
                                made: now,
                                think: self.thinks,
                                verdict: Verdict::Open,
                                until: None,
                                choice: None,
                                units: Vec::new(),
                            },
                        );
                        self.insts.line(
                            frame,
                            now,
                            "escalate",
                            json!({"id": rid, "from": label, "loop": self.loops[li].name, "key": show(key),
                                   "to": to_label, "option": c.name, "asks": asks, "deficit": deficit}),
                        );
                        self.pending_wakes
                            .entry(to_li)
                            .or_insert_with(|| format!("woken by escalation from {label}"));
                    }
                }
            }
            _ => {}
        }
        // the informs: to the parent loop (an instance's parent is a loop `for self`)
        let Some(p) = parent else { return };
        for rep in r.informs {
            let Some(&f) = self.fact_ids.get(&rep.name) else {
                continue;
            };
            let values: Vec<Value> = rep.args.iter().map(show).collect();
            self.insts.line(
                frame,
                now,
                "inform",
                json!({"from": label, "to": self.loops[p].name, "report": rep.name, "values": values,
                       "fact": rep.name}),
            );
            self.pending_informs.push((f, rep.args));
            if self.loops[p].wakes.iter().any(|w| w == "informed") {
                self.pending_wakes
                    .entry(p)
                    .or_insert_with(|| "woken by informed".to_string());
            }
        }
    }

    /// At a full think, before the due set is made: a task instance whose tactic has `for D` and that is D old or older
    /// ends with `timeout` (reason `for`); its members are freed as any end frees them. D is read in the instance's
    /// frame with its key; a fault is counted and recorded on the think's `loops` (`{"loop", "key", "id", "fault"}`)
    /// and ends nothing. Nothing runs with the tasks off (no task instance).
    fn tasks_timeout(&mut self, now: i64, frame: i64) -> Vec<Value> {
        let mut rec = Vec::new();
        let Some(tree) = self.program.tree.clone() else {
            return rec;
        };
        let mut ends: Vec<u32> = Vec::new();
        for (id, ji) in &self.world.tasks.insts {
            let Some(f) = tree.loops.get(ji.li).and_then(|t| t.timeout.as_ref()) else {
                continue;
            };
            let r = binding::eval_at((ji.li, Some(*id)), || {
                f.call(&self.ctx(), std::slice::from_ref(&ji.key))
            });
            match r {
                Ok(Val::Num(d)) => {
                    if (now - ji.started) * MILLI >= d {
                        ends.push(*id);
                    }
                }
                Ok(other) => rec.push(json!({"loop": self.loops[ji.li].name, "key": show(&ji.key), "id": id,
                                             "fault": format!("its `for` gave {other:?}, no time")})),
                Err(f) => rec.push(json!({"loop": self.loops[ji.li].name, "key": show(&ji.key), "id": id,
                                          "fault": fault_text(&f)})),
            }
        }
        self.faults += rec.len() as u64;
        for id in ends {
            self.end_inst(id, "timeout", "for", &[], frame);
        }
        rec
    }

    /// The starts the arbiter granted this think, in its order, after its last candidate: a live key starts nothing (no
    /// line); a key resting after its last end (its tactic's `cooldown`) or a spawning loop that does not run is
    /// refused (`start_refused`); else a new instance (`start`), its id given in this order. It runs from the next full
    /// think (its due reason `started`).
    ///
    /// A `restart` (`anew`) of a live key begins the new instance first, without the rest check, then ends the old one
    /// (`end` outcome `restarted`, `ended: "done"`), its members handed to the new one; the `start` line names the old
    /// id (`restarts`). A `restart` of a key that is not live is a `start`.
    fn apply_starts(&mut self, starts: Vec<(String, Val, bool, String)>, now: i64, frame: i64) {
        let tree = self.program.tree.clone();
        let mut begun: BTreeSet<u32> = BTreeSet::new();
        for (tactic, key, anew, form) in starts {
            let refuse = |rt: &mut Runtime, why: String| {
                rt.insts.line(
                    frame,
                    now,
                    "start_refused",
                    json!({"loop": tactic, "key": show(&key), "by": form, "why": why}),
                );
            };
            let li = match self.world.tasks.by_name.get(&tactic) {
                Some(&li) if self.world.tasks.loops.get(&li).is_some_and(|j| j.started) => li,
                _ => {
                    refuse(self, format!("{tactic} is no started tactic of this tree"));
                    continue;
                }
            };
            // a squad tactic's instances begin with `squad_form` (the checker refuses the start)
            if self.world.tasks.squad_loops.values().any(|&l| l == li) {
                refuse(
                    self,
                    format!("{tactic} is a squad tactic: squad_form starts its squads"),
                );
                continue;
            }
            let old = self.world.tasks.live.get(&(li, key.clone())).copied();
            // (a second start or restart of a key this think's starts began: nothing)
            if old.is_some_and(|o| !anew || begun.contains(&o)) {
                continue;
            }
            if old.is_some() {
                // a restart of a live key: no rest check
            } else if let Some(e) = self.world.tasks.ended.get(&(li, key.clone())) {
                // `cooldown ... from start` rests from the last instance's start, else from its end.
                let from_start = tree
                    .as_ref()
                    .and_then(|t| t.loops.get(li))
                    .is_some_and(|t| t.rest_from_start);
                let at = if from_start { e.started } else { e.at };
                let rest = tree
                    .as_ref()
                    .and_then(|t| t.loops.get(li))
                    .and_then(|t| t.rest.as_ref());
                if let Some(f) = rest {
                    let r = binding::eval_at((li, None), || {
                        f.call(&self.ctx(), std::slice::from_ref(&key))
                    });
                    match r {
                        Ok(Val::Num(d)) => {
                            let until = at * MILLI + d;
                            if until > now * MILLI {
                                refuse(
                                    self,
                                    format!("resting until {}", outcome::milli_text(until)),
                                );
                                continue;
                            }
                        }
                        Ok(other) => {
                            self.faults += 1;
                            refuse(self, format!("its cooldown gave {other:?}, no time"));
                            continue;
                        }
                        Err(f) => {
                            self.faults += 1;
                            refuse(self, format!("its cooldown: {}", fault_text(&f)));
                            continue;
                        }
                    }
                }
            }
            let Some(p) = self.loops[li].parent.filter(|&p| self.loops[p].running) else {
                refuse(self, "its parent loop does not run".into());
                continue;
            };
            let record = self.loops[li].record_spec.as_ref().map(RecordSpec::start);
            let id = self.insts.spawn(li, key.clone(), record);
            self.world.tasks.begin(id, li, key.clone(), now);
            begun.insert(id);
            let (name, parent) = (self.loops[li].name.clone(), self.loops[p].name.clone());
            let mut line =
                json!({"loop": name, "key": show(&key), "id": id, "parent": parent, "by": form});
            if let Some(o) = old {
                line["restarts"] = json!(o);
            }
            self.insts.line(frame, now, "start", line);
            if let Some(o) = old {
                self.end_inst_to(
                    o,
                    "restarted",
                    &format!("restart by {form}"),
                    &[],
                    Some(id),
                    frame,
                );
            }
        }
    }

    /// Ends an instance of a loop per element: out of the table, with its `end` handoff line. `outcome`: abort, end,
    /// left the set, parent ended, timeout, restarted; `reason` and `frees` as written.
    fn end_inst(&mut self, id: u32, outcome: &str, reason: &str, frees: &[String], frame: i64) {
        self.end_inst_to(id, outcome, reason, frees, None, frame);
    }

    /// `end_inst`, and with `restart`: the task's new instance of the same key a `restart` began, which takes every
    /// member (its `hands` is not read; the `end` line's `handed` names it).
    fn end_inst_to(
        &mut self,
        id: u32,
        outcome: &str,
        reason: &str,
        frees: &[String],
        restart: Option<u32>,
        frame: i64,
    ) {
        if !self.insts.by_id.contains_key(&id) {
            return;
        }
        // a task's `hands to T(K)`: its members go to T(K) before the instance goes (K in its frame) and before
        // `end_holder` frees what is left; nothing without `hands`
        let handed = if let Some(tid) = restart {
            let to = self.insts.by_id.get(&tid).map_or_else(String::new, |x| {
                crate::insts::label(&self.loops[x.li].name, &x.key)
            });
            match self.task_member_tag() {
                Ok(tag) => {
                    let units = self.task_hand_to(id, tid, tag, &to, frame);
                    Some(json!({"to": to, "id": tid, "units": units}))
                }
                Err(_) => Some(json!({"to": to, "id": null, "units": []})),
            }
        } else if self.world.tasks.insts.contains_key(&id) {
            self.task_hand(
                id,
                crate::tasks::outcome_of(outcome, !frees.is_empty()),
                frame,
            )
        } else {
            None
        };
        // its `ends stop [if C]`: after its `hands`, before `end_holder` frees the rest
        if restart.is_none() {
            self.ends_stop_of(id);
        }
        let Some(x) = self.insts.remove(id) else {
            return;
        };
        self.world.board.end_inst(id);
        let line = reason
            .rsplit_once("(line ")
            .and_then(|(_, r)| r.trim_end_matches(')').parse::<u32>().ok());
        let now = self.world.now;
        // the units it held: back to the parent (`abort ... frees`), lapsed (grants), kept (own claims)
        let who = crate::insts::label(&self.loops[x.li].name, &x.key);
        let parent = self.loops[x.li].parent.map(|p| self.holder_of_loop(p));
        let why = match line {
            Some(n) => format!("{outcome} (line {n})"),
            None => outcome.to_string(),
        };
        let units = if self.world.owners.on {
            self.world.owners.end_holder(
                id,
                parent,
                outcome == "abort" && !frees.is_empty(),
                &who,
                &why,
                now,
                self.thinks,
                frame,
            )
        } else {
            Vec::new()
        };
        // a task's members leave it as it ends (`leave ... ended`), before its `end` line
        if self.world.tasks.insts.contains_key(&id) {
            for (u, w) in &units {
                if *w != "kept" {
                    self.task_member_line("leave", *u, id, ("why", "ended"), frame);
                }
            }
        }
        let mut end = json!({"loop": self.loops[x.li].name, "key": show(&x.key), "id": id, "outcome": outcome,
                   "reason": reason, "line": line, "frees": frees,
                   "units": units.iter().map(|(u, w)| json!([u, w])).collect::<Vec<_>>()});
        // a task's end: its outcome kept for the reads (`ended_as`, `ended_s`), and on its line (`ended`, `age_s`; task
        // loops only)
        let ended = crate::tasks::outcome_of(outcome, !frees.is_empty());
        if let Some(ji) = self.world.tasks.finish(id, ended, now) {
            end["ended"] = json!(crate::tasks::outcome_word(ended));
            end["age_s"] = json!(now - ji.started);
        }
        if let Some(h) = handed {
            end["handed"] = h;
        }
        self.insts.line(frame, now, "end", end);
    }

    /// A task's `ends stop [if C]` as its instance `id` ends (called before the instance goes, after its `hands`): each
    /// member it still has that is no loan of another task's, and for which C holds (read in the instance's frame with
    /// its key and `U` the member; a fault counts and stops none), is kept in `end_stops`. The next full think's
    /// arbiter offers each one `stop` at the tactic's priority (none written: the member's owner priority), after every
    /// form of that priority (`end_stop_due` says which still carry an order then).
    fn ends_stop_of(&mut self, id: u32) {
        let Some(ji) = self.world.tasks.insts.get(&id) else {
            return;
        };
        let (li, key) = (ji.li, ji.key.clone());
        let Some(cond) = self
            .program
            .tree
            .as_ref()
            .and_then(|t| t.loops.get(li))
            .and_then(|t| t.ends_stop.clone())
        else {
            return;
        };
        let members: Vec<i64> = self
            .world
            .tasks
            .members_of(&self.world.owners, id)
            .into_iter()
            .filter(|u| !self.world.tasks.lent.get(u).is_some_and(|&l| l != id))
            .filter(|u| self.world.units.contains_key(u))
            .collect();
        let mut stops: Vec<i64> = Vec::new();
        match &cond {
            None => stops = members,
            Some(f) => {
                let mut fault = false;
                binding::eval_at((li, Some(id)), || {
                    let ctx = self.ctx();
                    for &u in &members {
                        match f.call(&ctx, &[key.clone(), Val::Ent(OWN, u)]) {
                            Ok(Val::Bool(true)) => stops.push(u),
                            Ok(_) => {}
                            Err(_) => {
                                fault = true;
                                break;
                            }
                        }
                    }
                });
                if fault {
                    self.faults += 1;
                    return;
                }
            }
        }
        for u in stops {
            let held = self.world.owners.of.get(&u).map_or(9, |o| o.priority);
            let priority = self.task_prio(li, held);
            self.end_stops.push(EndStop {
                unit: u,
                li,
                priority,
            });
        }
    }

    /// An `ends stop`'s unit is stopped at the arbiter only while it is ours, no holder has it (a claim or a task took
    /// it again: its own work), and it still carries an order (`current_command` is not `none`).
    fn end_stop_due(&self, u: i64) -> bool {
        let Some(unit) = self.world.units.get(&u) else {
            return false;
        };
        if self.world.owners.of.contains_key(&u) {
            return false;
        }
        self.world.queues.get(&u).is_some_and(|q| !q.is_empty())
            || unit.building >= 0
            || unit.queue > 0
    }

    /// The decide phase's forms evaluated, in `eval`'s order: what each gave, its decision-input log (`--log-inputs`)
    /// and its wall time (ns). Every form reads the world, the facts and the enums as the phase found them (`&self`:
    /// nothing changes until the act phase), the phase's think cache (`kept`), and its loop's records; none reads what
    /// another gave. So a full think evaluates them on `decide_threads` threads at once and keeps each result at its
    /// form's place, and the arbiter sees what one thread would have given it. One after another: a micro think (a few
    /// small forms), `--log-inputs`, the profile build, one thread; and a phase in which a draw without `once` drew
    /// (its counts follow the order of the evaluations), evaluated again from the counts before. A form that wanted a
    /// way map of `walk_clear` beside the others is evaluated again by itself, after them.
    ///
    /// With the results: `Some(true)` the forms ran on the threads, `Some(false)` the phase was evaluated again in
    /// order, `None` it ran in order only; and how many forms were evaluated again for a way map.
    fn decide_forms(
        &self,
        eval: &[Eval],
        micro: bool,
        assessment: Option<&Assessment>,
        kept: &taclang::compile::ThinkCache,
    ) -> (Vec<FormDone>, Option<bool>, u64) {
        let tasks: Vec<Task<'_>> = eval
            .iter()
            .map(|(fname, _, li, inst)| {
                let task = if let Some(g) = self.program.goals.get(fname) {
                    FormTask::Goal(g)
                } else if let Some(r) = self.program.rules.get(fname) {
                    if r.has_each() {
                        FormTask::Each(r)
                    } else {
                        FormTask::Fire(r)
                    }
                } else {
                    FormTask::Nothing
                };
                match inst {
                    // an instance's form: its key as the loop's parameter, its own record first
                    Some(id) => (
                        task,
                        self.records_of_inst(*id),
                        self.insts
                            .by_id
                            .get(id)
                            .map(|x| vec![x.key.clone()])
                            .unwrap_or_default(),
                    ),
                    None => (task, self.records_of(*li), Vec::new()),
                }
            })
            .collect();
        let threads = self.decide_threads.min(tasks.len());
        let mut tried = None;
        // a way map an earlier parallel phase wanted: the values kept without it are read again
        self.world.terrain.take_way_wanted();
        // the form at `i` evaluated in its turn, on this thread
        let in_turn = |i: usize| -> FormDone {
            let (task, records, args) = &tasks[i];
            let (fname, _, li, inst) = &eval[i];
            #[cfg(feature = "prof")]
            let _prof = taclang::prof::Scope::new(if micro { b'g' } else { b'f' }, fname);
            let t0 = std::time::Instant::now();
            // an instance's forms read the instance: they share with the others only the values that read nothing of
            // the instance (`Host::instance_frame`, `DEP_FORM`)
            self.reading(kept, assessment, records.clone(), |lh| {
                // in a micro tick too: a replay reads them (the trace's `micro` lines carry none)
                let log = match &self.log_inputs {
                    Some(l) if l.of(fname).is_some() => Some(InputLog::new(l.max, l.depth)),
                    _ => None,
                };
                let logged;
                let h: &dyn Host = match &log {
                    Some(log) => {
                        logged = InputHost { inner: lh, log };
                        &logged
                    }
                    None => lh,
                };
                // its owner reads as a form of its priority sees them
                let out = binding::reading_as(self.form_prio(fname), || {
                    binding::eval_at((*li, *inst), || task.run(h, args))
                });
                let inputs = log.as_ref().map(|l| l.take());
                (out, inputs, t0.elapsed().as_nanos() as u64)
            })
        };
        if threads > 1 && !micro && self.log_inputs.is_none() && !cfg!(feature = "prof") {
            let tried_on = self.attempt(assessment, || {
                self.decide_parallel(&tasks, eval, assessment, kept, threads)
            });
            // a want raises `way_epoch`: what was kept of `walk_clear` without the map is read again
            self.world.terrain.take_way_wanted();
            if let Some((mut outs, wanters)) = tried_on {
                let mut asked: Vec<Option<taclang::compile::DrawState>> = Vec::new();
                if !wanters.is_empty() {
                    // `walk_clear` wanted the think's one way map, which is made in order, so that the same form gets
                    // it in every run: the forms that wanted it think again, in their order. The others read no map
                    // that was not there, so what they gave stands.
                    let _h = hscope("dec.again");
                    asked = eval
                        .iter()
                        .map(|(fname, _, _, _)| self.explain_form_asked(fname))
                        .collect();
                    for &i in &wanters {
                        asked[i] = self.explain_form_asked(&eval[i].0);
                        outs[i] = in_turn(i);
                    }
                }
                self.explain_forms(eval, &tasks, &outs, &asked, assessment, kept);
                return (outs, Some(true), wanters.len() as u64);
            }
            // a draw without `once` drew, or a metric's reading was not yet computed (both follow the order of the
            // evaluations): the phase again in order, from the draws' counts before (the kept values read neither;
            // those that read `walk_clear` are stale by `way_epoch`)
            tried = Some(false);
        }
        let _h = hscope(if tried.is_some() {
            "dec.again"
        } else {
            "dec.seq"
        });
        // the draws before each asked form, for its second evaluation (`--explain`)
        let mut asked: Vec<Option<taclang::compile::DrawState>> = Vec::new();
        let outs: Vec<FormDone> = (0..tasks.len())
            .map(|i| {
                asked.push(self.explain_form_asked(&eval[i].0));
                in_turn(i)
            })
            .collect();
        self.explain_forms(eval, &tasks, &outs, &asked, assessment, kept);
        (outs, tried, 0)
    }

    /// A decide form's priority as its owner reads see the table: its `priority` clause (a goal's `priority as X` its
    /// written one). `None`: no form.
    fn form_prio(&self, fname: &str) -> Option<u8> {
        if let Some(g) = self.program.goals.get(fname) {
            return Some(g.priority);
        }
        self.program.rules.get(fname).map(|r| r.priority)
    }

    /// `decide_forms` on `threads` threads (this one among them): each takes the next form of a queue ordered by the
    /// last full think's times, the costliest first (new forms first of all), and its result goes to the form's own
    /// place. With the results, in the forms' order, the forms that wanted a way map no thread beside others makes.
    fn decide_parallel(
        &self,
        tasks: &[Task<'_>],
        eval: &[Eval],
        assessment: Option<&Assessment>,
        kept: &taclang::compile::ThinkCache,
        threads: usize,
    ) -> (Vec<FormDone>, Vec<usize>) {
        let mut queue: Vec<usize> = (0..tasks.len()).collect();
        queue.sort_by_key(|&i| {
            std::cmp::Reverse(self.form_ns.get(&eval[i].0).copied().unwrap_or(u64::MAX))
        });
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            let mut done: Vec<(usize, FormOut, u64, bool)> = Vec::new();
            while let Some(&i) = queue.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            {
                let (task, records, args) = &tasks[i];
                let t0 = std::time::Instant::now();
                let wants = crate::terrain::wants();
                let out = self.reading(kept, assessment, records.clone(), |h| {
                    crate::terrain::in_parallel(|| {
                        binding::reading_as(self.form_prio(&eval[i].0), || {
                            binding::eval_at((eval[i].2, eval[i].3), || task.run(h, args))
                        })
                    })
                });
                let wanted = crate::terrain::wants() != wants;
                done.push((i, out, t0.elapsed().as_nanos() as u64, wanted));
            }
            done
        };
        let mut slots: Vec<Option<(FormOut, u64)>> = (0..tasks.len()).map(|_| None).collect();
        let mut wanters: Vec<usize> = Vec::new();
        std::thread::scope(|s| {
            let others: Vec<_> = (1..threads).map(|_| s.spawn(&work)).collect();
            let mut put = |done: Vec<(usize, FormOut, u64, bool)>| {
                for (i, out, ns, wanted) in done {
                    slots[i] = Some((out, ns));
                    if wanted {
                        wanters.push(i);
                    }
                }
            };
            put(work());
            for t in others {
                put(t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
            }
        });
        wanters.sort_unstable();
        let outs = slots
            .into_iter()
            .map(|s| {
                let (out, ns) = s.expect("every form of the phase evaluated");
                (out, None, ns)
            })
            .collect();
        (outs, wanters)
    }

    /// May this think's assess and due frames run on several threads (the decide phase's conditions): a full think
    /// (`micro` runs its frames in order), several threads, no decision-input log and no time profile (a profile build
    /// runs one thread, so its ms are CPU work).
    fn par_frames(&self, micro: bool) -> bool {
        !micro
            && self.decide_threads > 1
            && self.log_inputs.is_none()
            && !cfg!(feature = "prof")
            // a loop's expression asked about is evaluated again beside its decision
            && !self.explain_loops_now()
    }

    /// One think: a full one for a state, a micro one (`micro`) for a micro state.
    fn tick(&mut self, st: &State, micro: bool) -> ThinkOut {
        let mut phase: Option<Ph> = None;
        next_phase(&mut phase, micro, "update");
        self.explain_begin(st.frame);
        // values kept for a caller that did not read them read nothing now: the state moves on
        self.later = None;
        #[cfg(feature = "prof")]
        taclang::prof::think_start();
        let (events, rejected) = self.think_update(st, micro);
        let now = self.world.now;
        // The think's draws: a full or micro think at the same second continues the counts, a new second starts them.
        self.world.draws.begin(now);
        if !micro && self.thinks <= self.quiet {
            return self.quiet_think(st, now);
        }
        let mut t = Think {
            micro,
            now,
            frame: st.frame,
            events,
            rejected,
            ..Default::default()
        };
        next_phase(&mut phase, micro, "pre");
        self.think_pre(&mut t);
        next_phase(&mut phase, micro, "observe");
        self.think_observe(&mut t);
        // A micro tick runs the running micro loops only. The due phase (`due_phase`): its frames on the decide
        // threads, its applies in the loops' order (in order after a parallel attempt that could not stand).
        next_phase(&mut phase, micro, "due");
        self.think_due(&mut t);
        next_phase(&mut phase, micro, "orient");
        self.think_orient(&mut t);
        next_phase(&mut phase, micro, "decide");
        self.think_decide(&mut t);
        next_phase(&mut phase, micro, "alloc");
        let mut a = Arbiter {
            held_by: self.think_alloc(&mut t),
            ..Default::default()
        };
        // At equal priority the micro layer's candidates come first.
        next_phase(&mut phase, micro, "arbiter");
        let mut cands = std::mem::take(&mut t.cands);
        self.sort_candidates(&mut cands);
        let h_ = hscope("arb.cands");
        for c in &cands {
            // A group's steps, one per member (no copy where the candidate has none).
            let grouped = self.group_calls(&c.effects);
            let effects: &[Effect] = grouped.as_deref().unwrap_or(&c.effects);
            self.arbitrate_candidate(c, effects, &mut t, &mut a);
        }
        drop(h_);
        let production_rec = self.arbiter_end(&mut t, &mut a);
        let mut marks_rec = std::mem::take(&mut t.inform_marks);
        for m in &a.pending_marks {
            marks_rec.extend(self.apply_mark(m));
        }
        self.think_squads(&mut t, &a.squad_fx);
        let (refusal_kinds, input_lines) = self.think_decisions(st, &mut t, &mut a);
        next_phase(&mut phase, micro, "act");
        self.think_act(st, &t, &a.orders, &a.order_rec);
        // The assess phase (`assess_loops`/`assess_insts`): its frames on the decide threads, its applies in the
        // loops' order (in order after a parallel attempt that could not stand).
        next_phase(&mut phase, micro, "assess");
        let assess_rec = self.think_assess(&t);
        next_phase(&mut phase, micro, "record");
        let end = ThinkEnd {
            refusal_kinds,
            input_lines,
            production_rec,
            marks_rec,
            assess_rec,
        };
        self.think_record(st, t, a, end)
    }

    /// The state taken in: the events it tells, and the bridge's refusals of earlier orders.
    fn think_update(&mut self, st: &State, micro: bool) -> (Vec<Event>, Vec<Value>) {
        if micro {
            self.micro_ticks += 1;
            (self.world.update_micro(st), Vec::new())
        } else {
            self.thinks += 1;
            let last = std::mem::take(&mut self.last_orders);
            let last_rules = std::mem::take(&mut self.last_rules);
            // Bridge refusals of earlier orders, with the form that gave each (`ack` names the order's message; without
            // it, the last full think's).
            let rejected: Vec<Value> = st
                .events
                .iter()
                .filter(|e| e.kind == "order_rejected")
                .map(|e| {
                    let idx = (e.order - 1).max(0) as usize;
                    let rules = e
                        .ack
                        .and_then(|a| self.sent_rules.get(&a))
                        .unwrap_or(&last_rules);
                    let rule = rules.get(idx).cloned().unwrap_or_else(|| "?".into());
                    json!({"order": e.order, "unit": e.unit, "cmd": e.cmd, "reason": e.reason, "rule": rule})
                })
                .collect();
            (self.world.update(st, &last), rejected)
        }
    }

    /// A quiet think: the state is taken in, nothing is decided. The floats are part of what is taken in: a decision
    /// case's first think sees a float that began in its earlier states.
    fn quiet_think(&mut self, st: &State, now: i64) -> ThinkOut {
        if !self.program.spends().is_empty() {
            let mut floats = std::mem::take(&mut self.floats);
            floats.update(self.program.spends(), &self.ctx(), now);
            self.floats = floats;
        }
        let mut record = json!({"t": "think", "seq": st.seq, "frame": st.frame, "now": now, "quiet": true,
                           "units": self.world.units.len(),
                           "enemies": {"seen": self.world.enemies_at(true).count(),
                                       "remembered": self.world.enemies.len()}});
        // The traced values, evaluated after the state is taken in.
        if self.trace_values.is_some() {
            let ctx = self.ctx();
            let lh = LHost {
                inner: &ctx,
                assessment: None,
                records: Vec::new(),
            };
            if let Some(v) = self.trace_values_json(&lh) {
                record["values"] = v;
            }
        }
        ThinkOut {
            orders: Vec::new(),
            logs: Vec::new(),
            record,
            parts: None,
            inputs: Vec::new(),
        }
    }

    /// Before the reactions: what lapsed or left since the last think, the informs, the owner table, the tasks' dead
    /// and the floats.
    fn think_pre(&mut self, t: &mut Think) {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        let Think {
            inform_marks,
            wakes_now,
            squads_rec,
            spend_rec,
            floating,
            ..
        } = t;
        self.facts.expire(now);
        // The handovers waiting for this full think: the informs marked as the parent's facts, and the loops `for self`
        // woken by a request or an inform.
        if !micro {
            *wakes_now = std::mem::take(&mut self.pending_wakes);
        }
        if !micro {
            for x in self.insts.by_id.values_mut() {
                let mut inbox = std::mem::take(&mut x.inbox);
                x.events.append(&mut inbox);
            }
            for (f, args) in std::mem::take(&mut self.pending_informs) {
                let until = now + self.inform_s;
                let name = self
                    .fact_ids
                    .iter()
                    .find(|(_, i)| **i == f)
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default();
                inform_marks.push(
                    json!({"fact": name, "args": args.iter().map(show).collect::<Vec<_>>(),
                                         "until": until, "by": "inform"}),
                );
                self.facts.mark(f, args, until, now);
            }
        }
        self.micro_hold.retain(|_, h| h.until > frame);
        self.full_hold.retain(|_, h| h.until > frame);
        self.forget_targets();
        // The units no longer ours leave their squads, at the full thinks (texts without squad commands keep none, and
        // nothing runs here for them).
        if !micro && !self.world.squads.is_empty() {
            let units = &self.world.units;
            let ended = self.world.squads.prune(|u| units.contains_key(&u));
            for (id, mission) in ended {
                squads_rec.push(
                    json!({"cmd": "end", "squad": id, "mission": self.enum_name(&mission),
                                       "units": [], "why": "no unit left"}),
                );
            }
        }
        // The owner table at a full think: claims that ran out end, and the model's orders and the micro holds that
        // began or ended are noted.
        let mut tasks_dead: Vec<(i64, crate::owners::Owner)> = Vec::new();
        if !micro && self.world.owners.on {
            let think = self.thinks;
            let units = &self.world.units;
            let ours = |u: i64| units.contains_key(&u);
            let model: BTreeSet<i64> = self
                .world
                .model_posture
                .iter()
                .filter(|(u, p)| **p > 0 && ours(**u))
                .map(|(u, _)| *u)
                .collect();
            let micro_held: BTreeSet<i64> = self
                .world
                .micro_holds
                .keys()
                .copied()
                .filter(|&u| ours(u))
                .collect();
            let o = &mut self.world.owners;
            o.now = now;
            o.think = think;
            // a rescue's claim outlives a micro hold (the rescue cannot renew it meanwhile)
            o.keep_rescues(&micro_held, now, think);
            // the units no longer ours it removed: a task's dead members
            tasks_dead = o.expire(now, think, frame, ours);
            o.sync_others(model, micro_held, frame, now);
        }
        // the tasks' members that died or that a micro hold took leave their tasks
        // (nothing with the tasks off, or with no running task and no waiting build `to:` entry (an ended task's entry
        // is dropped here))
        if !micro
            && self.world.tasks.on
            && (!self.world.tasks.insts.is_empty() || !self.world.tasks.builds.is_empty())
        {
            self.tasks_pre(tasks_dead, frame);
        }
        // a task squad whose last members died ends, as a store squad (the prune above)
        if !micro
            && (!self.world.tasks.squads.is_empty() || !self.world.tasks.squad_lines.is_empty())
        {
            self.task_squads_sweep("(think start)", frame, squads_rec);
        }

        // 0. Resources must be spent (taclang::spend), at a full think before the reactions: each
        // resource's spend policy is read; one that is unspent keeps the fact `unspent(R)` this think, and one that
        // became so (or stayed so another duration) raises the event `unspent(R)` for the reactions and the loops it
        // wakes. The record keeps each resource whose trigger held (unspent or held in reserve) or that faulted, with
        // the trigger's reading (the stock and the threshold of an `above` trigger).
        if !micro && !self.program.spends().is_empty() {
            let fact = self.program.spends().first().and_then(|s| s.fact);
            let mut floats = std::mem::take(&mut self.floats);
            let readings = floats.update(self.program.spends(), &self.ctx(), now);
            self.floats = floats;
            for r in readings {
                if r.unspent {
                    if let Some(id) = fact {
                        self.facts.mark(id, vec![r.value.clone()], now + 1, now);
                    }
                }
                if r.raised {
                    floating.push((r.resource.clone(), r.value.clone()));
                }
                if r.over || r.unspent || r.fault.is_some() {
                    let mut v = json!({"resource": r.resource, "stock": show_reading(r.stock),
                                       "above": show_reading(r.above), "trigger": r.over, "reserve": r.reserve,
                                       "unspent": r.unspent, "for_s": r.for_ticks, "raised": r.raised});
                    if let Some(f) = &r.fault {
                        self.faults += 1;
                        v["fault"] = json!(fault_text(f));
                    }
                    spend_rec.push(v);
                }
            }
        }
    }

    /// Observe: the reactions to the state's events and to the floats.
    fn think_observe(&mut self, t: &mut Think) {
        let micro = t.micro;
        let Think {
            kept_all,
            events,
            floating,
            cands,
            reaction_rec,
            decisions,
            events_rec,
            ..
        } = t;
        *events_rec = events
            .iter()
            .map(|e| json!({"event": e.name, "unit": e.unit, "at": [e.at.0, e.at.1], "note": e.note}))
            .collect();
        events_rec.extend(
            floating
                .iter()
                .map(|(res, _)| json!({"event": "unspent", "resource": res})),
        );
        let names: Vec<String> = self.program.reactions.keys().cloned().collect();
        for e in events.iter() {
            for rname in &names {
                if self.program.reactions[rname].event != e.name {
                    continue;
                }
                let mut args = vec![Val::Ent(OWN, e.unit)];
                if e.name == "hurt" {
                    // the health lost, and the attacker (none: not seen)
                    args.push(Val::Num(
                        (e.damage.unwrap_or(0.0) * MILLI as f64).round() as i64
                    ));
                    args.push(e.by.map_or(Val::None, |b| Val::Ent(ENEMY, b)));
                } else if let Some(by) = e.by {
                    // `loaded` and `unloaded` name our transport, `damaged` the enemy
                    let kind = if matches!(e.name, "loaded" | "unloaded") {
                        OWN
                    } else {
                        ENEMY
                    };
                    args.push(Val::Ent(kind, by));
                }
                self.react(
                    rname,
                    &args,
                    Some(binding::point(e.at)),
                    Val::Ent(OWN, e.unit),
                    ("unit", json!(e.unit)),
                    kept_all,
                    micro,
                    cands,
                    reaction_rec,
                    decisions,
                );
            }
        }

        // The reactions on `unspent(R)`: the resource is their one argument; an order's candidate is keyed by it.
        for (res, v) in floating.iter() {
            for rname in &names {
                if self.program.reactions[rname].event != "unspent" {
                    continue;
                }
                self.react(
                    rname,
                    std::slice::from_ref(v),
                    None,
                    v.clone(),
                    ("resource", json!(res)),
                    kept_all,
                    micro,
                    cands,
                    reaction_rec,
                    decisions,
                );
            }
        }
    }

    /// The due loops and instances, the tasks' timeouts and allocation.
    fn think_due(&mut self, t: &mut Think) {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        let Think {
            kept_all,
            events,
            floating,
            wakes_now,
            due,
            due_insts,
            loops_rec,
            tasks_rec,
            squads_rec,
            host_releases,
            ..
        } = t;
        let mut woke: BTreeSet<&str> = events.iter().map(|e| e.name).collect();
        if !floating.is_empty() {
            woke.insert("unspent");
        }
        // the tasks past their `for` end before the due set is made
        let h_ = hscope("due.timeout");
        let timeout_rec = if !micro && !self.world.tasks.insts.is_empty() {
            self.tasks_timeout(now, frame)
        } else {
            Vec::new()
        };
        drop(h_);
        let h_ = hscope("due.loops");
        let (due_now, insts_now, loops_now) =
            self.due_phase(micro, now, frame, &woke, wakes_now, kept_all);
        drop(h_);
        (*due, *due_insts, *loops_rec) = (due_now, insts_now, loops_now);
        if !timeout_rec.is_empty() {
            loops_rec.splice(0..0, timeout_rec);
        }
        // the squads' members an instance's end in this due phase left free after their loop's due phase (a later
        // loop's instance) are their squads' again before the decide
        let h_ = hscope("due.sync");
        if !micro {
            self.sync_all_squad_grants(frame, SQUAD_GRANT_DUE_END);
        }
        drop(h_);
        // `leaves when`, `emptied`, the allocation of the tasks' `wants`, before the orient (nothing with the tasks
        // off, or with no running task)
        *tasks_rec = if !micro && self.world.tasks.on && !self.world.tasks.insts.is_empty() {
            self.tasks_2a(frame, kept_all, host_releases)
        } else {
            Vec::new()
        };
        let h_ = hscope("due.sweep");
        // a squad task the allocation left with no member ends there, before the orient: no form of it runs in this
        // think
        if !micro
            && (!self.world.tasks.squads.is_empty() || !self.world.tasks.squad_lines.is_empty())
        {
            self.task_squads_sweep("(phase 2a)", frame, squads_rec);
            due_insts.retain(|id| self.insts.by_id.contains_key(id));
        }
        drop(h_);
    }

    /// Orient (full thinks): the situations, where a due loop keeps a record that is due.
    fn think_orient(&mut self, t: &mut Think) {
        let (micro, now) = (t.micro, t.now);
        let Think {
            kept_all,
            due,
            due_insts,
            orient_rec,
            assessment,
            ..
        } = t;
        if !micro {
            if let Some(plan) = self.program.situations.clone() {
                let recording: Vec<Rec> = due_recs(due, due_insts)
                    .into_iter()
                    .filter(|&r| self.record_of(r).is_some_and(Record::is_due))
                    .collect();
                if !recording.is_empty() {
                    let all: Vec<String> = plan.kinds.iter().map(|k| k.name.clone()).collect();
                    let mut pushes: Vec<(Rec, Vec<Vector>)> = Vec::new();
                    let mut orient_faults = 0u64;
                    let a = self.cached(kept_all, |host| {
                        let (inst, faults) = plan.delimit(host, &plan.with_ancestors(&all));
                        for f in &faults {
                            orient_rec.push(json!({"fault": fault_text(f)}));
                        }
                        orient_faults += faults.len() as u64;
                        let a = Assessment::new(inst);
                        for &r in &recording {
                            let lh = LHost {
                                inner: host,
                                assessment: Some(&a),
                                records: Vec::new(),
                            };
                            let kinds = self
                                .record_of(r)
                                .map(|x| x.kinds.clone())
                                .unwrap_or_default();
                            let (vs, faults) = plan.vectors(&lh, &a, None, &kinds);
                            for f in &faults {
                                let label = match r {
                                    Rec::Loop(i) => self.loops[i].name.clone(),
                                    Rec::Inst(id) => self.inst_label(id),
                                };
                                orient_rec.push(json!({"loop": label, "fault": fault_text(f)}));
                            }
                            orient_faults += faults.len() as u64;
                            pushes.push((r, vs));
                        }
                        a
                    });
                    self.faults += orient_faults;
                    for (r, vs) in pushes {
                        let mut line = match r {
                            Rec::Loop(i) => json!({"loop": self.loops[i].name}),
                            Rec::Inst(id) => {
                                let x = &self.insts.by_id[&id];
                                json!({"loop": self.loops[x.li].name, "key": show(&x.key), "id": id})
                            }
                        };
                        line["vectors"] = json!(shown_vectors(&plan, &vs));
                        orient_rec.push(line);
                        if let Some(x) = self.record_mut(r) {
                            x.push(now, vs);
                        }
                    }
                    *assessment = Some(a);
                }
            }
            for r in due_recs(due, due_insts) {
                if let Some(x) = self.record_mut(r) {
                    x.advance();
                }
            }
        }
    }

    /// Decide: the forms of the due loops; a loop per element's forms once per due instance, by key, with the key
    /// as the loop's parameter. Their rules' candidates and their goals' offers.
    fn think_decide(&mut self, t: &mut Think) {
        let micro = t.micro;
        let Think {
            kept_all,
            due,
            due_insts,
            assessment,
            eval,
            form_stats,
            form_inputs,
            offers,
            evaluated,
            cands,
            ..
        } = t;
        for (i, l) in self.loops.iter().enumerate() {
            if due[i] {
                for f in &l.forms {
                    eval.push((f.clone(), l.name.clone(), i, None));
                }
            }
            if l.keyed.is_some() {
                for id in due_insts.iter().filter(|id| self.insts.by_id[id].li == i) {
                    for f in &l.forms {
                        eval.push((f.clone(), l.name.clone(), i, Some(*id)));
                    }
                }
            }
        }
        // The text queries' values across the forms of this phase: the forms read the world, the facts and the enums
        // only (`&self`), and nothing of them changes until the act phase, so a query that reads nothing of its form
        // (`Host::think_cache`) has one value for its arguments in every form. This is the think's cache: the values are
        // kept across the think's phases and re-evaluated where the marks or claims changed.
        let kept: &taclang::compile::ThinkCache = kept_all;
        // The forms are evaluated first (on several threads where `decide_threads` allows), then taken in their order:
        // the candidates, offers and stats come out as one thread would give them.
        let (outs, parallel, way_forms) = self.decide_forms(eval, micro, assessment.as_ref(), kept);
        self.decide_way_forms += way_forms;
        match parallel {
            Some(true) => self.decide_parallel_phases += 1,
            Some(false) => self.decide_again_phases += 1,
            None => {}
        }
        let mut times: Vec<(String, u64)> = Vec::new();
        for ((fname, lname, li, inst), (out, logged, ns)) in eval.iter().zip(outs) {
            if !micro {
                times.push((fname.clone(), ns));
            }
            // an instance's decision is its own (`strike_go#3`), its candidates carry its key
            let skey = stat_key(fname, *inst);
            let c_inst = *inst;
            let c_ikey: Option<Val> =
                inst.and_then(|id| self.insts.by_id.get(&id).map(|x| x.key.clone()));
            let order = self.order.get(fname).copied().unwrap_or(usize::MAX);
            let is_micro = micro || self.loops[*li].micro;
            if let FormOut::Goal(res) = out {
                let g = &self.program.goals[fname];
                match res {
                    Ok(insts) if g.allocates() => {
                        // A goal that hands out units: its instances go to the allocation first.
                        form_stats.insert(skey.clone(), (insts.len(), Vec::new(), None));
                        evaluated.insert(fname.clone());
                        for inst in insts {
                            offers.push(Offer {
                                form: fname.clone(),
                                looped: lname.clone(),
                                li: *li,
                                order,
                                micro: is_micro,
                                inst,
                            });
                        }
                    }
                    Ok(insts) => {
                        form_stats.insert(skey.clone(), (insts.len(), Vec::new(), None));
                        for inst in insts {
                            cands.push(Cand {
                                form: fname.clone(),
                                looped: lname.clone(),
                                priority: inst.priority,
                                order,
                                score: inst.score,
                                seq: cands.len(),
                                // The first binder's value: a held unit's exclusion (below) and the record read it.
                                key: Some(inst.first_each().clone()),
                                effects: inst.effects,
                                whole: true,
                                micro: is_micro,
                                alloc: None,
                                inst: c_inst,
                                ikey: c_ikey.clone(),
                            });
                        }
                    }
                    Err(f) => {
                        form_stats.insert(skey.clone(), (0, Vec::new(), Some(fault_text(&f))));
                    }
                }
            } else if let FormOut::Each(res) = out {
                // A rule with `each`: each firing tuple is a candidate of its own, refused whole as a goal's instance
                // is (one order refused refuses the tuple's others and its marks), in the tuples' order; so a goal that
                // wanted no units and scored 0 decides the same written as a rule.
                let r = &self.program.rules[fname];
                match res {
                    Ok(firings) => {
                        form_stats.insert(skey.clone(), (firings.len(), Vec::new(), None));
                        for fi in firings {
                            cands.push(Cand {
                                form: fname.clone(),
                                looped: lname.clone(),
                                priority: r.priority,
                                order,
                                seq: cands.len(),
                                key: Some(fi.key),
                                effects: fi.effects,
                                whole: true,
                                micro: is_micro,
                                inst: c_inst,
                                ikey: c_ikey.clone(),
                                ..Default::default()
                            });
                        }
                    }
                    Err(f) => {
                        form_stats.insert(skey.clone(), (0, Vec::new(), Some(fault_text(&f))));
                    }
                }
            } else if let FormOut::Fire(res) = out {
                let r = &self.program.rules[fname];
                match res {
                    Ok(None) => {
                        form_stats.insert(skey.clone(), (0, Vec::new(), None));
                    }
                    Ok(Some(effects)) => {
                        let n = usize::from(!effects.is_empty());
                        form_stats.insert(skey.clone(), (n, Vec::new(), None));
                        if !effects.is_empty() {
                            cands.push(Cand {
                                form: fname.clone(),
                                looped: lname.clone(),
                                priority: r.priority,
                                order,
                                seq: cands.len(),
                                effects,
                                micro: is_micro,
                                inst: c_inst,
                                ikey: c_ikey.clone(),
                                ..Default::default()
                            });
                        }
                    }
                    Err(f) => {
                        form_stats.insert(skey.clone(), (0, Vec::new(), Some(fault_text(&f))));
                    }
                }
            }
            if let Some(l) = logged {
                form_inputs.insert(fname.clone(), l);
            }
        }
        if !micro {
            self.form_ns = times.into_iter().collect();
        }
    }

    /// The allocation: the instances of goals that hand out units take them, and their `do` runs with the units
    /// granted. Then the stops of the tasks' `ends stop`. Answers the units held, and the orders the
    /// holdings let go and sent (filled by the arbiter).
    fn think_alloc(&mut self, t: &mut Think) -> BTreeMap<i64, (String, u8)> {
        let micro = t.micro;
        let Think {
            kept_all,
            offers,
            evaluated,
            cands,
            alloc_rec,
            alloc_refused,
            form_stats,
            ..
        } = t;
        if !offers.is_empty() || !self.holdings.is_empty() {
            let offers = std::mem::take(offers);
            let a = self.allocate(offers, evaluated, cands.len(), kept_all);
            cands.extend(a.cands);
            *alloc_rec = a.rec;
            *alloc_refused = a.refused;
            for (form, f) in a.faults {
                // (Counted with the decision's fault below.)
                if let Some(e) = form_stats.get_mut(&form) {
                    e.2 = Some(f);
                }
            }
        }
        // The units held, for the other goals: unit -> (holder, its priority).
        let held_by: BTreeMap<i64, (String, u8)> = self
            .holdings
            .iter()
            .flat_map(|h| h.units.iter().map(|&u| (u, (h.goal.clone(), h.priority))))
            .collect();
        // the stops of the tasks' `ends stop` that ended since the last full think's arbiter
        if !micro && !self.end_stops.is_empty() {
            let pending = std::mem::take(&mut self.end_stops);
            for s in pending {
                if !self.end_stop_due(s.unit) {
                    continue;
                }
                cands.push(Cand {
                    form: format!("{} (ends stop)", self.loops[s.li].name),
                    looped: self.loops[s.li].name.clone(),
                    priority: s.priority,
                    order: usize::MAX,
                    seq: cands.len(),
                    key: Some(Val::Ent(OWN, s.unit)),
                    effects: vec![Effect::Call {
                        action: A_STOP,
                        name: "stop".into(),
                        args: vec![(Some("unit".into()), Val::Ent(OWN, s.unit))],
                    }],
                    ..Default::default()
                });
            }
        }
        held_by
    }

    /// The candidates in the arbiter's order.
    fn sort_candidates(&self, cands: &mut [Cand]) {
        // The instances of one form of a loop per element by their keys, after the form's text order and before the
        // score (every other candidate has none). The rescuing forms' candidates first, among them in that order: a
        // form above every holder takes its units before any other form orders them in this think (one order of a tuple
        // refused refuses the tuple, so a P0 rule ordering the unit every think would keep it from the rescue). No
        // rescuing loop: the plain order.
        let rescuing_loops: BTreeSet<String> = if self.world.tasks.on {
            (0..self.loops.len())
                .filter(|&i| self.rescuing(i))
                .map(|i| self.loops[i].name.clone())
                .collect()
        } else {
            BTreeSet::new()
        };
        cands.sort_by(|a, b| {
            (
                !rescuing_loops.contains(&a.looped),
                a.priority,
                !a.micro,
                a.order,
                &a.ikey,
                std::cmp::Reverse(a.score),
                a.seq,
            )
                .cmp(&(
                    !rescuing_loops.contains(&b.looped),
                    b.priority,
                    !b.micro,
                    b.order,
                    &b.ikey,
                    std::cmp::Reverse(b.score),
                    b.seq,
                ))
        });
    }

    /// One candidate: its effects gathered, then granted whole or in part, and its refusals noted.
    fn arbitrate_candidate<'a>(
        &mut self,
        c: &'a Cand,
        effects: &'a [Effect],
        t: &mut Think,
        a: &mut Arbiter,
    ) {
        let mut g = Granting::default();
        // A unit held by a goal that hands out units is in no other goal's instances of its priority or a lower one
        // (not the micro layer's).
        let excluded = match (&c.key, &c.alloc) {
            (Some(Val::Ent(k, u)), None)
                if *k == OWN && !c.micro && self.program.goals.contains_key(&c.form) =>
            {
                a.held_by
                    .get(u)
                    .filter(|(_, p)| c.priority >= *p)
                    .map(|(g, _)| format!("unit {u} claimed by {g} (held)"))
            }
            _ => None,
        };
        match excluded {
            Some(why) => g.refused.push(why),
            None => {
                for ef in effects {
                    self.arb_effect(c, ef, t, a, &mut g);
                }
            }
        }
        self.conclude_candidate(c, effects, t, a, g);
    }

    /// One effect of a candidate: what it asks for is gathered in `g`, or why it is refused.
    fn arb_effect<'a>(
        &mut self,
        c: &Cand,
        ef: &'a Effect,
        t: &Think,
        a: &mut Arbiter,
        g: &mut Granting<'a>,
    ) {
        let micro = t.micro;
        if let Some(why) = full_only(ef).filter(|_| micro) {
            g.refused.push(why.into());
            return;
        }
        match ef {
            // A claim on single units (`claims unit(...)`): the owner table grants it with the candidate, unit by
            // unit (owners.rs).
            Effect::Call { action, args, .. } if *action == A_CLAIM_UNIT => {
                self.arb_claim(c, args, t.now, g)
            }
            // An answer to a request: no order; its units a grant to the asker.
            Effect::Call { action, args, .. } if *action == binding::A_ANSWER_REQUEST => {
                self.arb_answer(c, args, t.now, a, g)
            }
            // A squad command: no order, a change taken in at the end of the think. It claims the squads it names
            // and the units it moves.
            Effect::Call { action, name, args } if binding::is_squad_action(*action) => {
                self.arb_squad(c, (*action, name, args), t, a, g)
            }
            // `task_release(unit: U)`: the evaluating task lets its member go (free); from any other form it is
            // refused. No order to the bridge.
            Effect::Call { action, args, .. } if *action == binding::A_TASK_RELEASE => {
                self.arb_release(c, args, g)
            }
            Effect::Call { action, name, args } => {
                self.arb_order(c, (*action, name, args), t, a, g)
            }
            Effect::Mark { .. } => g.marks.push(ef),
            // A factory's production queue: taken in after the arbiter, at full thinks.
            Effect::Queue {
                op,
                at,
                item,
                n,
                prio,
            } => g.cand_queue.push(QueueFx {
                form: c.form.clone(),
                rank: (c.priority, c.order),
                prio: prio.unwrap_or(c.priority),
                op: *op,
                at: at.clone(),
                item: item.clone(),
                n: *n,
            }),
            // A start: taken as a mark is (no claim, refused by no owner), applied after the arbiter's last
            // candidate when the candidate is granted.
            Effect::Start { tactic, key, anew } => {
                g.cand_starts.push((tactic.clone(), key.clone(), *anew))
            }
        }
    }

    /// A claim on single units.
    fn arb_claim(&mut self, c: &Cand, args: &[(Option<String>, Val)], now: i64, g: &mut Granting) {
        let Granting {
            refused,
            cand_claims,
            cand_life,
            cand_pol,
            ..
        } = g;
        match self.unit_claims(c, args, now, cand_claims, None, cand_pol) {
            Ok((granted, why)) => {
                if matches!(arg(args, "life"), Some(Val::Num(n)) if *n > 0) {
                    cand_life.extend(granted.iter().map(|g| g.unit));
                }
                cand_claims.extend(granted);
                self.world.owners.stats.refused += why.len() as u64;
                refused.extend(why);
            }
            Err(e) => refused.push(format!("host: {e}")),
        }
    }

    /// An answer to a request.
    fn arb_answer(
        &mut self,
        c: &Cand,
        args: &[(Option<String>, Val)],
        now: i64,
        a: &mut Arbiter,
        g: &mut Granting,
    ) {
        let answered = &mut a.answered;
        let Granting {
            refused,
            cand_claims,
            cand_answers,
            cand_pol,
            ..
        } = g;
        match self.answer_effect(c, args, now, cand_claims, answered, cand_pol) {
            Ok((mut ans, granted, why)) => {
                // an answer grants the units it may, as a claim clause does, and still counts: the
                // refused ones go into its line, not the decision's refusals (which would refuse a
                // whole candidate); with none granted it is a later
                self.world.owners.stats.refused += why.len() as u64;
                if ans.verdict == crate::board::Verdict::Granted
                    && granted.is_empty()
                    && !why.is_empty()
                {
                    ans.verdict = crate::board::Verdict::Later;
                    ans.until = Some(now + 1);
                    ans.why = Some(format!("units taken: {}", why.join("; ")));
                }
                ans.refused = why;
                answered.insert(ans.rid);
                cand_answers.push(ans);
                cand_claims.extend(granted);
            }
            Err(e) => refused.push(format!("host: {e}")),
        }
    }

    /// A squad command.
    fn arb_squad(
        &mut self,
        c: &Cand,
        (action, name, args): (u16, &str, &[(Option<String>, Val)]),
        t: &Think,
        a: &mut Arbiter,
        g: &mut Granting,
    ) {
        let now = t.now;
        let (kept_all, claimed) = (&t.kept_all, &a.claimed);
        let Granting {
            refused,
            cand_squad,
            ..
        } = g;
        let (change, claims) = match self.squad_change(action, args) {
            Ok(x) => x,
            Err(e) => {
                refused.push(format!("host: {e}"));
                return;
            }
        };
        // A squad command moves no unit a claim of another owner holds at the same or a higher priority
        // into a squad.
        let change = if self.world.owners.on && !change.entering().is_empty() {
            // the owner reads of this form's loop (`soft except`)
            let _view = crate::owners::ViewAs::new(self.view_li(c));
            let o = &self.world.owners;
            let held: Vec<i64> = change
                .entering()
                .iter()
                .copied()
                .filter(|&u| {
                    o.refuses_by(u, &c.form, c.priority, now, self.thinks, &|h| {
                        self.rel_to(c, h)
                    })
                    .is_some()
                })
                .collect();
            if held.is_empty() {
                change
            } else {
                self.world.owners.stats.moves_refused += held.len() as u64;
                let left = change.without(|u| !held.contains(&u));
                if left.entering().is_empty() {
                    refused.push(format!(
                        "unit {} claimed by {} (owner)",
                        held[0],
                        self.world.owners.of[&held[0]].describe()
                    ));
                    return;
                }
                left
            }
        } else {
            change
        };
        match self.refused_by(name, args, kept_all) {
            Ok(Some(by)) => {
                refused.push(format!("refused by constraint {by}"));
                return;
            }
            Ok(None) => {}
            Err(e) => {
                self.faults += 1;
                refused.push(e);
                return;
            }
        }
        if let Some(t) = claims
            .iter()
            .find_map(|cl| claimed.get(cl).map(|by| format!("{cl} claimed by {by}")))
        {
            refused.push(t);
            return;
        }
        cand_squad.push((change, claims));
    }

    /// `task_release(unit: U)`.
    fn arb_release(&mut self, c: &Cand, args: &[(Option<String>, Val)], g: &mut Granting) {
        let Granting {
            refused,
            cand_releases,
            ..
        } = g;
        for u in binding::own_ids(arg(args, "unit")) {
            let held = self
                .world
                .owners
                .of
                .get(&u)
                .and_then(|w| self.task_of_owner(w));
            match (held, c.inst) {
                (Some(j), Some(i)) if j == i => cand_releases.push(u),
                _ => refused.push(format!("unit {u}: not its task")),
            }
        }
    }

    /// A build given `to:` a task: its type and the task. `Err`: why the order is refused.
    fn arb_build_to(
        &self,
        action: u16,
        args: &[(Option<String>, Val)],
        o: &Order,
        micro: bool,
    ) -> Result<Option<(usize, u32)>, String> {
        // a build given `to:` a task waits as an entry on its factory, taken in with the granted
        // candidate (below): a `to:` that is no running task, or in a micro tick, refuses the order.
        // Nothing with the tasks off (no task then, and `build` has no `to:` label).
        Ok(if action == A_BUILD && self.world.tasks.on {
            match arg(args, "to") {
                None | Some(Val::None) => None,
                Some(Val::Ent(k, id)) if *k == TASK => {
                    let inst = *id as u32;
                    if micro {
                        return Err("host: build to: runs in the full thinks only".into());
                    }
                    if !self.world.tasks.insts.contains_key(&inst) {
                        return Err(format!("host: build to: {inst} is no task"));
                    }
                    if self.world.class_of_unit(o.unit) != Some(Class::Factory) {
                        return Err(format!("host: build to: unit {} is no factory", o.unit));
                    }
                    match arg(args, "type") {
                        Some(Val::Ent(k, t)) if *k == TYPE => Some((*t as usize, inst)),
                        _ => None,
                    }
                }
                Some(other) => {
                    return Err(format!("host: build to: {other:?} is no task"));
                }
            }
        } else {
            None
        })
    }

    /// `together`: the order of a task's own form to a member while the task is not gathered. `None`: the order is
    /// dropped; `Some(Some(p))`: it was turned into a move to the gathering point `p`.
    fn arb_gather(
        &self,
        c: &Cand,
        action: u16,
        o: &mut Order,
        micro: bool,
    ) -> Option<Option<(i64, i64)>> {
        // an order of the task's own forms to a member, a move or a fight, while the task is not
        // gathered: a member standing within the radius of the gather point gets no move (the order is
        // dropped, it keeps its last one); a target beyond the radius becomes a move to the gather
        // point. Nothing with the tasks off (no task then holds a gather point), and nothing in a micro
        // tick.
        // `together_to`: the gathering point the order was turned into a move to, for the constraints
        // below
        let mut together_to: Option<(i64, i64)> = None;
        if !micro && matches!(action, A_MOVE_TO | A_FIGHT_TO) {
            if let Some(id) = c.inst {
                let gather = self.world.tasks.insts.get(&id).and_then(|ji| ji.gather);
                let member = self
                    .world
                    .owners
                    .of
                    .get(&o.unit)
                    .and_then(|w| self.task_of_owner(w))
                    == Some(id);
                if member {
                    if let (Some((p, r)), Some(tp), Some(here)) = (
                        gather,
                        o.at,
                        self.world.units.get(&o.unit).map(|x| (x.x, x.z)),
                    ) {
                        if crate::world::within_milli(p, here, r) {
                            return None;
                        }
                        if !crate::world::within_milli(p, tp, r) {
                            o.cmd = "move";
                            o.at = Some(p);
                            o.front = false;
                            together_to = Some(p);
                        }
                    }
                }
            }
        }
        Some(together_to)
    }

    /// The constraints on an order (on the move `together` made of it). `Err`: why it is refused.
    fn arb_constraints(
        &mut self,
        name: &str,
        args: &[(Option<String>, Val)],
        together_to: Option<(i64, i64)>,
        kept_all: &taclang::compile::ThinkCache,
    ) -> Result<(), String> {
        // an order `together` turned into a move to the gathering point meets the constraints as that
        // move, `move_to(unit: U, to: G)`, not the text's own target: else a fight to a reachable spot
        // could become a move to a gathering point on an island the unit's class cannot reach. A
        // refused member gets no order this think.
        let together_args: Vec<(Option<String>, Val)>;
        let (check_name, check_args): (&str, &[(Option<String>, Val)]) = match together_to {
            Some(p) => {
                together_args = args
                    .iter()
                    .filter(|(k, _)| k.as_deref() == Some("unit"))
                    .cloned()
                    .chain(std::iter::once((Some("to".to_string()), binding::point(p))))
                    .collect();
                ("move_to", &together_args[..])
            }
            None => (name, args),
        };
        match self.refused_by(check_name, check_args, kept_all) {
            Ok(Some(by)) => Err(if together_to.is_some() {
                format!("refused by constraint {by} (together: the gathering point)")
            } else {
                format!("refused by constraint {by}")
            }),
            Ok(None) => Ok(()),
            Err(e) => {
                self.faults += 1;
                Err(e)
            }
        }
    }

    /// The holds between the two layers; an overlay passes them.
    fn arb_holds(&self, c: &Cand, o: &Order, micro: bool) -> Result<(), String> {
        // The holds between the two layers; an overlay passes them.
        if overlay(o) {
        } else if !c.micro {
            if let Some(h) = self.micro_hold.get(&o.unit) {
                if c.priority >= h.priority {
                    return Err(format!(
                        "unit {} claimed by {} (micro hold)",
                        o.unit, h.form
                    ));
                }
            }
        } else if micro {
            if let Some(h) = self.full_hold.get(&o.unit) {
                if h.priority < c.priority {
                    return Err(format!(
                        "unit {} claimed by {} (full think hold)",
                        o.unit, h.form
                    ));
                }
            }
        }
        Ok(())
    }

    /// A unit a model's order holds. `Ok(true)`: the form takes it back from that order.
    fn arb_model(&mut self, c: &Cand, o: &Order) -> Result<bool, String> {
        // A unit a model's group order holds: only the safe forms (retreat and repair) may change its
        // queue; a state, a fire state, a set-target and an overlay pass. The model's order is a
        // decision: a micro step of a unit whose model order trades may not take it
        // farther from the order's goal than bar.mo_away_elmos (without this, a tower step-out can pull
        // ordered units back again and again so that none reaches its goal).
        if o.cmd == "micro_step" {
            if let Some(why) = self.model_keeps(o) {
                return Err(why);
            }
        }
        // a form the texts keep (an escort's, a strike's) takes the unit back
        // from the model's order instead (`model_yielded`, at the order's send)
        let mut yields = false;
        if !self.model_held.is_empty()
            && !overlay(o)
            && !sets_state(o)
            && !matches!(o.cmd, "set_target" | "fire_state")
        {
            if let Some(by) = self.model_held.get(&o.unit).cloned() {
                if !self.model_safe_form(&c.form) {
                    // against an order given with `take` the texts' order is refused
                    if self.model_yields_to(&c.form) && !self.model_take_keeps(&by) {
                        yields = true;
                    } else {
                        self.model_refused += 1;
                        return Err(format!("unit {} claimed by the model ({by})", o.unit));
                    }
                }
            }
        }
        Ok(yields)
    }

    /// The owner table: a unit a claim of another owner holds at the same or a higher priority takes no order of
    /// this form that changes its queue.
    fn arb_owner(
        &mut self,
        c: &Cand,
        o: &Order,
        now: i64,
        cand_claims: &[Taken],
        cand_pol: &mut PolicyOut,
    ) -> Result<(), String> {
        // The owner table: a unit a claim of another owner holds at the same or a higher priority takes
        // no order of this form that changes its queue (the micro layer and the model's order keep
        // their own arbitration above).
        if self.world.owners.on
            && !c.micro
            && !overlay(o)
            && !sets_state(o)
            && !matches!(o.cmd, "set_target" | "fire_state")
            && !cand_claims.iter().any(|t| t.unit == o.unit)
        {
            // a rescue's unit takes orders of rescuing forms only (between rescues by the usual rule);
            // a rescuing order passes every other owner
            let rescuing = self.cand_rescuing(c);
            // the owner reads of this form's loop (`soft except`)
            let _view = crate::owners::ViewAs::new(self.view_li(c));
            if let Some(why) = self.rescue_refuses(c, o.unit, now, rescuing, cand_pol) {
                self.world.owners.stats.orders_refused += 1;
                return Err(why);
            }
            let rescued = self
                .world
                .owners
                .claim_of(o.unit, now, self.thinks)
                .is_some_and(|w| w.rescue);
            // a task member's holder policy first: refused under `yields never`/`only to`/`lends` even
            // at a higher priority, given under `rescues` or `yields to`; no task holder: the usual
            // rule below
            let policy = if rescuing && !rescued {
                Some((0, crate::owners::Policy::Take("rescues")))
            } else if rescued {
                None
            } else {
                self.task_policy(c, o.unit, now, &|h| self.rel_to(c, h), true, cand_pol)
            };
            match policy {
                Some((_, crate::owners::Policy::Refuse(why))) => {
                    self.world.owners.stats.orders_refused += 1;
                    return Err(why);
                }
                Some((_, crate::owners::Policy::Take(_))) => {}
                // a granted unit: its holder's, its ancestors' and higher forms only
                _ => {
                    if let Some(why) = self.world.owners.refuses_by(
                        o.unit,
                        &c.form,
                        c.priority,
                        now,
                        self.thinks,
                        &|h| self.rel_to(c, h),
                    ) {
                        self.world.owners.stats.orders_refused += 1;
                        return Err(why);
                    }
                }
            }
        }
        Ok(())
    }

    /// Would the order repeat what its unit does already: the holding's last order to it, a state or a countdown it
    /// is in, a stock it has?
    fn arb_repeats(&self, c: &Cand, o: &Order) -> bool {
        let holding = c
            .alloc
            .as_ref()
            .and_then(|k| self.holdings.iter().find(|h| h.goal == k.0 && h.key == k.1));
        if holding
            .and_then(|h| h.last.get(&o.unit))
            .is_some_and(|p| same_order(p, o, self.same_milli))
        {
            return true;
        }
        // A state the bridge reports the unit in already is not set again.
        if sets_state(o)
            && self.world.unit_states.get(&o.unit).is_some_and(|s| {
                let now = match o.cmd {
                    "move_state" => s.move_state,
                    "on_off" => s.on.map(i64::from),
                    "repeat" => s.repeat.map(i64::from),
                    "wait" => s.wait.map(i64::from),
                    "auto_repair" => s.auto_repair,
                    "idle_mode" => s.idle_mode,
                    // the cloak wish
                    "cloak" => s.cloak.map(i64::from),
                    "trajectory" => s.trajectory,
                    // its stock is no state of the unit: the next test
                    "stockpile" | "self_destruct" | "conversion" => None,
                    _ => s.priority,
                };
                now.is_some() && now == o.state
            })
        {
            return true;
        }
        // A countdown already running (or none to cancel), and a conversion level the team has already,
        // are not asked again.
        let held = match o.cmd {
            "self_destruct" => {
                let counting = self
                    .world
                    .status
                    .get(&o.unit)
                    .is_some_and(|s| s.selfd > 0.0);
                counting == (o.state == Some(1))
            }
            "conversion" => self
                .world
                .conversion
                .is_some_and(|c| Some((c * 100.0).round() as i64) == o.state),
            _ => false,
        };
        if held {
            return true;
        }
        // A wish for missiles the launcher holds already, or was asked lately, is not sent again.
        if o.cmd == "stockpile" && self.world.stock_held(o.unit, o.state) {
            return true;
        }
        false
    }

    /// An order of a candidate: the tests it must pass in turn, then it joins the candidate's plan.
    fn arb_order(
        &mut self,
        c: &Cand,
        (action, name, args): (u16, &str, &[(Option<String>, Val)]),
        t: &Think,
        a: &mut Arbiter,
        g: &mut Granting,
    ) {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        let Granting {
            refused,
            plan,
            suppressed,
            repeats,
            cand_claims,
            cand_builds,
            cand_pol,
            cand_together_far,
            ..
        } = g;
        let mut o = match self.order_of(action, args) {
            Ok(o) => o,
            Err(e) => {
                refused.push(format!("host: {e}"));
                return;
            }
        };
        // a build given `to:` a task waits as an entry on its factory, taken in with the granted candidate
        // (below): a `to:` that is no running task, or in a micro tick, refuses the order. Nothing with the tasks off
        // (no task then, and `build` has no `to:` label).
        let built_to = match self.arb_build_to(action, args, &o, micro) {
            Ok(b) => b,
            Err(why) => return refused.push(why),
        };
        // `together_to`: the gathering point the order was turned into a move to, for the constraints below
        let Some(together_to) = self.arb_gather(c, action, &mut o, micro) else {
            return;
        };
        if together_to.is_some() {
            *cand_together_far += 1;
        }
        // A factory whose production runs by its queue takes no other production order.
        if o.cmd == "build"
            && self.world.class_of_unit(o.unit) == Some(Class::Factory)
            && (self.production.contains_key(&o.unit)
                || a.queue_fx.iter().any(|q| q.at == Val::Ent(OWN, o.unit)))
        {
            refused.push(format!(
                "host: factory {} makes its production queue's entries (queue add)",
                o.unit
            ));
            return;
        }
        if let Err(why) = self.arb_constraints(name, args, together_to, &t.kept_all) {
            return refused.push(why);
        }
        if let Err(why) = self.arb_holds(c, &o, micro) {
            return refused.push(why);
        }
        let yields = match self.arb_model(c, &o) {
            Ok(y) => y,
            Err(why) => return refused.push(why),
        };
        if let Err(why) = self.arb_owner(c, &o, now, cand_claims, cand_pol) {
            return refused.push(why);
        }
        let taken = Self::claims_of(&o, &self.world)
            .into_iter()
            .find_map(|cl| a.claimed.get(&cl).map(|by| format!("{cl} claimed by {by}")));
        if let Some(t) = taken {
            // A held unit another form took: the holding lets it go.
            if let Some(k) = &c.alloc {
                a.released.push((k.clone(), o.unit));
            }
            refused.push(t);
            return;
        }
        // One form may give a unit an order and append more to it in one think (a build list): only an
        // order that would replace the queue comes too late. A state order replaces nothing: it may
        // join the form's other orders to the unit.
        if !o.queue
            && !sets_state(&o)
            && !overlay(&o)
            && plan
                .iter()
                .any(|(p, _)| p.unit == o.unit && !sets_state(p) && !overlay(p))
        {
            refused.push(format!("unit {} has an order of this form already", o.unit));
            return;
        }
        if self.arb_repeats(c, &o) {
            *suppressed += 1;
            repeats.push(o);
            return;
        }
        // A micro order the unit had already, lately: not sent again, and it claims nothing. A
        // set-target is not sent again at all while it stands: the game keeps it until the target dies
        // or stays unseen, and the host forgets it then (`forget_targets`). A hold's patients: a
        // repairer with `per` patients (the holds granted earlier in this think counted) takes no
        // further one.
        if o.cmd == "micro_hold" {
            if let (Some(r), Some(per)) = (o.target, o.per) {
                let already = self
                    .world
                    .micro_holds
                    .get(&o.unit)
                    .is_some_and(|h| h.repairer == Some(r));
                let n = self.world.patients(r) - i64::from(already)
                    + a.tick_patients.get(&r).copied().unwrap_or(0);
                // (the holds that left the repairer earlier in this think: drops, releases)
                let n = n - a.tick_freed.get(&r).copied().unwrap_or(0);
                if n >= per {
                    refused.push(format!("host: repairer {r} has {n} patients (per {per})"));
                    return;
                }
                *a.tick_patients.entry(r).or_insert(0) += 1;
            }
        }
        if matches!(o.cmd, "micro_drop" | "micro_release") {
            if let Some(r) = o.target {
                *a.tick_freed.entry(r).or_insert(0) += 1;
            }
        }
        if c.micro && !overlay(&o) {
            if let Some((prev, at)) = self.last_micro.get(&(o.unit, repeat_kind(&o))) {
                // A fire state stands as a set-target does.
                let standing = keeps_queue(&o) && prev.cmd == o.cmd;
                if (standing || frame - at < self.repeat_frames)
                    && same_order(prev, &o, self.same_milli)
                {
                    *suppressed += 1;
                    return;
                }
            }
        }
        // what the model link reads after the think: a unit the texts took back
        if yields {
            self.model_yielded.push((o.unit, c.form.clone()));
        }
        if let Some((ty, inst)) = built_to {
            cand_builds.push((o.unit, ty, inst, c.priority));
        }
        plan.push((o, action));
    }

    /// What the candidate gathered, granted or refused; its refusals counted.
    fn conclude_candidate(
        &mut self,
        c: &Cand,
        effects: &[Effect],
        t: &mut Think,
        a: &mut Arbiter,
        mut g: Granting,
    ) {
        let Think { form_stats, .. } = t;
        a.suppressed_total += g.suppressed;
        let calls = effects
            .iter()
            .filter(|e| matches!(e, Effect::Call { .. }))
            .count();
        let grant = if c.whole {
            g.refused.is_empty()
        } else {
            // a claim granted is the candidate's work too (its orders may come a think later)
            !g.plan.is_empty()
                || !g.cand_squad.is_empty()
                || !g.cand_claims.is_empty()
                || !g.cand_answers.is_empty()
                || !g.cand_releases.is_empty()
                || g.suppressed > 0
                || calls == 0
        };
        // the decision's own key (an instance's form: `strike_go#3`)
        let skey = stat_key(&c.form, c.inst);
        let entry = form_stats
            .entry(skey.clone())
            .or_insert((0, Vec::new(), None));
        if grant {
            let releases = &mut t.host_releases;
            self.grant(
                Grantee {
                    c,
                    now: t.now,
                    frame: t.frame,
                },
                entry,
                &t.form_inputs,
                releases,
                a,
                &mut g,
            );
        } else if entry.1.len() < 3 {
            entry.1.push(
                json!({"key": c.key.as_ref().map(show), "score": show(&Val::Num(c.score)),
                          "granted": 0, "refused": g.refused}),
            );
        }
        for r in &g.refused {
            // The reason without the unit's number, so refusals of one kind add up.
            let kind = r
                .split(" claimed by ")
                .nth(1)
                .map(|by| format!("claimed by {by}"))
                .unwrap_or_else(|| r.clone());
            *a.refusals
                .entry(skey.clone())
                .or_default()
                .entry(kind)
                .or_insert(0) += 1;
        }
        // the policies' refusals for the think line (none with the tasks off)
        for (u, holder, why) in g.cand_pol.refused.drain(..) {
            self.world
                .tasks
                .refused
                .push((c.form.clone(), holder, why, u));
        }
    }

    /// A candidate granted: its claims, answers, task moves, builds, queue and squad entries and orders taken in.
    fn grant(
        &mut self,
        to_grant: Grantee,
        entry: &mut FormStat,
        form_inputs: &BTreeMap<String, FormInputs>,
        host_releases: &mut Vec<(i64, String, String)>,
        a: &mut Arbiter,
        g: &mut Granting,
    ) {
        let Grantee { c, now, frame } = to_grant;
        let skey = stat_key(&c.form, c.inst);
        // The claims granted: the owner table takes them in at once (later candidates of this think see them);
        // a unit a squad held leaves it at the end of the think.
        if !g.cand_claims.is_empty() {
            a.claim_forms.insert(skey.clone());
        }
        // the grants to a child (by holder), and the units taken back from one
        let mut grants: Grants = BTreeMap::new();
        let mut backs: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let task_moves = self.grant_claims(to_grant, g, &mut grants, &mut backs, host_releases);
        let grant_why = self.grant_answers(c, now, frame, &mut g.cand_answers, &grants);
        self.grant_lines(to_grant, grants, grant_why, backs, task_moves);
        self.grant_releases(c, now, frame, g);
        self.grant_orders(to_grant, &skey, a, g, entry, form_inputs);
        a.pending_marks.extend(g.marks.drain(..).cloned());
        a.starts.extend(
            g.cand_starts
                .drain(..)
                .map(|(t, k, anew)| (t, k, anew, c.form.clone())),
        );
    }

    /// The claims granted: the owner table takes them in at once (later candidates of this think see them); a unit a
    /// squad held leaves it at the end of the think. Answers the units that leave a task or join one.
    fn grant_claims(
        &mut self,
        to_grant: Grantee,
        g: &mut Granting,
        grants: &mut Grants,
        backs: &mut BTreeMap<String, Vec<i64>>,
        host_releases: &mut Vec<(i64, String, String)>,
    ) -> Vec<TaskMove> {
        let Grantee { c, now, frame } = to_grant;
        let Granting {
            cand_claims,
            cand_pol,
            cand_life,
            ..
        } = g;
        // the units that leave a task or join one with this candidate's claims: the unit, the task it leaves,
        // the task it joins, the case a member was taken under (a policy's `rescues`, `yields to` or `lends`,
        // the granting ancestor's `taken back`, else the priority rule's `priority`), and the tag a member of
        // the claiming task held before a life claim re-tagged it; none with the tasks off
        let mut task_moves: Vec<TaskMove> = Vec::new();
        for Taken {
            unit: u,
            owner,
            from: prev,
        } in cand_claims.drain(..)
        {
            if self.world.tasks.on {
                let before = self
                    .world
                    .owners
                    .of
                    .get(&u)
                    .and_then(|w| self.task_of_owner(w));
                let after = self.task_of_owner(&owner);
                // a soft member any claim takes: `soft`
                let was_soft = self.world.owners.of.get(&u).is_some_and(|w| w.soft);
                if before != after {
                    let case = match cand_pol.takes.iter().find(|t| t.0 == u) {
                        Some(t) => t.2,
                        // a soft member a `soft except` loop took as a held one (its entry was the claim's
                        // `prev`): the priority rule's take
                        None if was_soft && prev.is_none() => "soft",
                        None if prev
                            .as_ref()
                            .is_some_and(|p| p.granted && p.granted_by == c.form) =>
                        {
                            "taken back"
                        }
                        None => "priority",
                    };
                    if let (Some(j), "lends") = (before, case) {
                        self.world.tasks.lent.insert(u, j);
                    }
                    task_moves.push((u, before, after, case, None));
                } else if let Some(j) =
                    after.filter(|j| c.inst == Some(*j) && cand_life.contains(&u))
                {
                    // the task's own life claim on its member under another tag: a new join (its time, how and
                    // place restart), no leave; under the same tag a renewal
                    let t1 = self
                        .world
                        .owners
                        .of
                        .get(&u)
                        .map(|w| w.tag_name.clone())
                        .filter(|t| *t != owner.tag_name);
                    if t1.is_some() {
                        task_moves.push((u, None, Some(j), "retag", t1));
                    }
                }
            }
            let to = owner.describe();
            let new = self
                .world
                .owners
                .of
                .get(&u)
                .is_none_or(|h| h.tag_name != owner.tag_name || !h.live(now, self.thinks));
            // (only a grant is taken back: an instance's own claim is taken by the plain claim rule and why)
            // (and only by the form that granted it: any other form takes it by the priority rule)
            if let Some(h) = prev
                .as_ref()
                .filter(|p| p.granted && p.granted_by == c.form)
                .and_then(|p| p.holder.as_ref())
            {
                if self.rel_to(c, h) == crate::owners::Rel::Ancestor
                    && owner.holder.as_ref() != Some(h)
                {
                    self.world.owners.take_back.insert(u, c.looped.clone());
                    backs.entry(h.label.clone()).or_default().push(u);
                }
            }
            if owner.granted {
                if let Some(h) = &owner.holder {
                    let held_before =
                        self.world.owners.of.get(&u).is_some_and(|o| {
                            o.holder.as_ref() == Some(h) && o.live(now, self.thinks)
                        });
                    if !held_before {
                        grants
                            .entry(h.label.clone())
                            .or_insert_with(|| (json!(owner.tag_name), Vec::new()))
                            .1
                            .push(u);
                    }
                }
            }
            self.world.owners.grant(u, owner, prev, frame);
            // (in a squad at the think's end, after the squad changes of this think: it leaves it)
            if new {
                host_releases.push((u, to, "claimed".into()));
            }
        }
        task_moves
    }

    /// The answers: the request's verdict; the asker hears it at its next due think. Answers the grant lines' why.
    fn grant_answers(
        &mut self,
        c: &Cand,
        now: i64,
        frame: i64,
        cand_answers: &mut Vec<Answer>,
        grants: &Grants,
    ) -> Option<String> {
        // the answers: the request's verdict, the asker hears it at its next due think
        let mut grant_why: Option<String> = None;
        for a in cand_answers.drain(..) {
            let units: Vec<i64> = grants
                .values()
                .flat_map(|(_, us)| us.iter().copied())
                .collect();
            let Some(r) = self.world.board.requests.get_mut(&a.rid) else {
                continue;
            };
            r.verdict = a.verdict;
            r.until = a.until;
            r.choice = a.choice.clone();
            r.units = units.clone();
            let asker = r.from;
            grant_why = Some(format!("answer to request {}", a.rid));
            if let Some(x) = self.insts.by_id.get_mut(&asker) {
                x.inbox.push(("escalation_answered".into(), a.rid));
            }
            let mut line = json!({"id": a.rid, "by": c.looped, "form": c.form,
                                  "verdict": a.verdict.name(), "units": units, "until": a.until,
                                  "choice": a.choice, "why": a.why});
            // (the units the owner table refused the answer, each reason naming its unit; only where any)
            if !a.refused.is_empty() {
                line["refused"] = json!(a.refused);
            }
            self.insts.line(frame, now, "answer", line);
        }
        grant_why
    }

    /// The `grant` and `take_back` lines, then the tasks' `leave` and `join` lines of these claims.
    fn grant_lines(
        &mut self,
        to_grant: Grantee,
        grants: Grants,
        grant_why: Option<String>,
        backs: BTreeMap<String, Vec<i64>>,
        task_moves: Vec<TaskMove>,
    ) {
        let Grantee { c, now, frame } = to_grant;
        for (to, (tag, units)) in grants {
            let why = grant_why
                .clone()
                .unwrap_or_else(|| format!("claim to: {to}"));
            self.insts.line(
                frame,
                now,
                "grant",
                json!({"from": c.looped, "form": c.form, "to": to, "units": units, "tag": tag,
                       "priority": c.priority, "why": why}),
            );
        }
        for (from, units) in backs {
            self.insts.line(
                frame,
                now,
                "take_back",
                json!({"from": from, "to": c.looped, "form": c.form, "units": units,
                       "why": format!("taken back by {}", c.looped)}),
            );
        }
        // the tasks' `leave` and `join` lines of these claims, after its grant lines
        for (u, before, after, case, retag) in task_moves {
            // a re-tag: one `join` line `via: "claim"` with the tag before
            if let (Some(j), Some(t1)) = (after, retag.as_deref()) {
                self.world.tasks.version += 1;
                self.task_member_line_with("join", u, j, &[("via", "claim"), ("retag", t1)], frame);
                continue;
            }
            if let Some(j) = before {
                let why = format!("taken by {} ({case})", c.form);
                self.task_member_line("leave", u, j, ("why", &why), frame);
                // a soft squad's member leaves the squad too
                if case == "soft" {
                    self.task_squad_soft_taken(u, j, &why);
                }
                // a take of this think's allocation undone
                if case == "claims first" {
                    self.task_fresh_taken(u, j);
                }
            }
            if let Some(j) = after {
                let via = if c.inst == Some(j) { "claim" } else { "grant" };
                if let Some(ji) = self.world.tasks.insts.get_mut(&j) {
                    ji.had_member = true;
                }
                self.world.tasks.version += 1;
                self.task_member_line("join", u, j, ("via", via), frame);
            }
        }
    }

    /// The members its task let go (`task_release`), and the granted builds given `to:` a task.
    fn grant_releases(&mut self, c: &Cand, now: i64, frame: i64, g: &mut Granting) {
        let Granting {
            cand_releases,
            cand_builds,
            ..
        } = g;
        // the members its task let go (`task_release`)
        for u in cand_releases.drain(..) {
            let held = self
                .world
                .owners
                .of
                .get(&u)
                .and_then(|w| self.task_of_owner(w));
            if let Some(j) = held {
                self.task_free(u, j, "released", frame);
                self.world.tasks.version += 1;
            }
        }
        // the granted builds given `to:` a task wait on their factories (`build_to`), in arbiter order; the
        // factory's building unit at this state is what they link from, so a unit already building is not
        // theirs
        for (f, ty, inst, prio) in cand_builds.drain(..) {
            let Some(ji) = self.world.tasks.insts.get(&inst) else {
                continue;
            };
            let (li, key) = (ji.li, ji.key.clone());
            self.world
                .tasks
                .builds
                .entry(f)
                .or_default()
                .push(crate::tasks::BuildTo {
                    ty,
                    inst,
                    li,
                    key: key.clone(),
                    prio,
                });
            let building = self.world.units.get(&f).map_or(-1, |x| x.building);
            self.world.tasks.seen_building.insert(f, building);
            self.world.tasks.version += 1;
            let name = self.loops[li].name.clone();
            let tyname = self.world.types[ty].def.name.clone();
            self.insts.line(
                frame,
                now,
                "build_to",
                json!({"factory": f, "type": tyname, "loop": name, "key": show(&key),
                       "id": inst, "by": c.form}),
            );
        }
    }

    /// The queue entries, squad commands and orders of a granted candidate, and what they claim and hold.
    fn grant_orders(
        &mut self,
        to_grant: Grantee,
        skey: &str,
        a: &mut Arbiter,
        g: &mut Granting,
        entry: &mut FormStat,
        form_inputs: &BTreeMap<String, FormInputs>,
    ) {
        let Grantee { c, frame, .. } = to_grant;
        let Arbiter {
            claimed,
            queue_fx,
            queued_forms,
            squad_fx,
            squad_forms,
            alloc_sent,
            orders,
            order_rec,
            chosen,
            granted_by,
            together_far,
            ..
        } = a;
        let Granting {
            refused,
            plan,
            suppressed,
            repeats,
            cand_queue,
            cand_squad,
            cand_together_far,
            ..
        } = g;
        if !cand_queue.is_empty() {
            queued_forms.insert(skey.to_string());
            queue_fx.append(cand_queue);
        }
        // The squad commands: their claims, and the changes for the end of the think.
        if !cand_squad.is_empty() {
            squad_forms.insert(skey.to_string());
            for (change, claims) in cand_squad.drain(..) {
                for cl in claims {
                    claimed.insert(cl, c.form.clone());
                }
                squad_fx.push(SquadFx {
                    form: c.form.clone(),
                    change,
                    priority: c.priority,
                });
            }
        }
        // A held unit on its repeated order is claimed as if it had been sent; the orders sent become the
        // holding's last ones.
        for o in repeats.iter() {
            for cl in Self::claims_of(o, &self.world) {
                claimed.insert(cl, c.form.clone());
            }
        }
        if let Some(k) = &c.alloc {
            for (o, _) in plan.iter() {
                alloc_sent.push((k.clone(), o.clone()));
            }
        }
        for (o, _) in plan.iter() {
            for cl in Self::claims_of(o, &self.world) {
                claimed.insert(cl, c.form.clone());
            }
            let hold = Hold {
                until: 0,
                priority: c.priority,
                form: c.form.clone(),
            };
            if c.micro && overlay(o) {
                // An overlay holds nothing and is no repeat.
            } else if c.micro {
                // Only a step holds the unit: a set-target changes no queue, so the 1-second forms may still
                // order the unit.
                if !keeps_queue(o) {
                    self.micro_hold.insert(
                        o.unit,
                        Hold {
                            until: frame + self.hold_frames,
                            ..hold
                        },
                    );
                }
                if o.cmd == "cancel_target" {
                    self.last_micro.remove(&(o.unit, "target"));
                }
                self.last_micro
                    .insert((o.unit, repeat_kind(o)), (o.clone(), frame));
            } else {
                if o.cmd == "cancel_target" {
                    self.last_micro.remove(&(o.unit, "target"));
                }
                if !keeps_queue(o) {
                    self.full_hold.insert(
                        o.unit,
                        Hold {
                            until: frame + self.world.fps.max(1),
                            ..hold
                        },
                    );
                    self.micro_hold.remove(&o.unit);
                }
                // A new order of the 1-second think replaces the unit's queue, so its last micro steps are
                // past; its set-target stands unless the order is a stop. An order appended to the queue
                // replaces nothing.
                let (u, stop) = (o.unit, o.cmd == "stop");
                // A fire state and a D-gun shot at the queue's front replace nothing either.
                if !o.queue
                    && !matches!(o.cmd, "fire_state" | "manual_fire")
                    && !sets_state(o)
                    && !overlay(o)
                {
                    self.last_micro
                        .retain(|(x, k), _| *x != u || (*k == "target" && !stop));
                }
            }
        }
        let first = orders.len();
        for (o, _) in plan.drain(..) {
            // The protocol's order as sent, with the form that made it.
            let mut r = o.to_json();
            r["rule"] = json!(c.form);
            r["loop"] = json!(c.looped);
            r["score"] = show(&Val::Num(c.score));
            // with the handovers on: the form's priority, and an instance's key and id
            if self.handover_on {
                r["priority"] = json!(c.priority);
                if let (Some(id), Some(k)) = (c.inst, &c.ikey) {
                    r["key"] = show(k);
                    r["id"] = json!(id);
                }
            }
            order_rec.push(r);
            orders.push(o);
        }
        let idx: Vec<usize> = (first..orders.len()).collect();
        if entry.1.len() < 3 {
            let mut b = json!({"key": c.key.as_ref().map(show), "score": show(&Val::Num(c.score)),
                               "granted": idx.len(), "refused": refused});
            if *suppressed > 0 {
                b["repeats"] = json!(suppressed);
            }
            entry.1.push(b);
        }
        // The option a logged goal chose: the keys of its instances granted.
        if c.whole && form_inputs.contains_key(&c.form) {
            if let Some(k) = &c.key {
                let shown = show_input(k, &self.world, &self.enums);
                chosen.entry(c.form.clone()).or_default().push(shown);
            }
        }
        granted_by.entry(skey.to_string()).or_default().extend(idx);
        if *cand_together_far > 0 {
            *together_far.entry(skey.to_string()).or_insert(0) += *cand_together_far;
        }
    }

    /// After the last candidate: the starts, the holdings, the allocation's refusals and the factories' production
    /// queues. Answers the production's trace lines.
    fn arbiter_end(&mut self, t: &mut Think, a: &mut Arbiter) -> Vec<Value> {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        let Think {
            eval,
            alloc_refused,
            ..
        } = t;
        let Arbiter {
            starts,
            released,
            alloc_sent,
            orders,
            refusals,
            queue_fx,
            claimed,
            order_rec,
            granted_by,
            ..
        } = a;
        // The starts, after the arbiter's last candidate: their handoff lines follow the arbiter's grant lines, in the
        // arbiter's order (none without a start).
        if !starts.is_empty() {
            self.apply_starts(std::mem::take(starts), now, frame);
        }
        // The holdings after the arbiter: a unit another form took is let go; a unit another form gave an order is no
        // longer on its holding's last order; the orders sent are.
        if !self.holdings.is_empty() {
            let from_holding: BTreeSet<i64> = alloc_sent.iter().map(|(_, o)| o.unit).collect();
            for h in &mut self.holdings {
                h.units.retain(|u| {
                    !released
                        .iter()
                        .any(|((g, k), x)| *g == h.goal && *k == h.key && x == u)
                });
                for o in orders.iter() {
                    if !from_holding.contains(&o.unit) {
                        h.last.remove(&o.unit);
                    }
                }
                for ((g, k), o) in alloc_sent.iter() {
                    if *g == h.goal && *k == h.key {
                        h.last.insert(o.unit, o.clone());
                    }
                }
                let units = h.units.clone();
                h.last.retain(|u, _| units.contains(u));
            }
            self.holdings.retain(|h| !h.units.is_empty());
        }
        for (form, why) in std::mem::take(alloc_refused) {
            *refusals.entry(form).or_default().entry(why).or_insert(0) += 1;
        }
        // The factories' production queues: this think's entries merged, each factory told what to make. Texts without
        // queue actions keep no queue, and nothing here runs for them.
        let mut production_rec: Vec<Value> = Vec::new();
        if !micro && (!queue_fx.is_empty() || !self.production.is_empty()) {
            let evaluated: BTreeSet<String> = eval.iter().map(|e| e.0.clone()).collect();
            let (prod, rec, refused) =
                self.run_production(std::mem::take(queue_fx), &evaluated, claimed);
            for (o, rule) in prod {
                for cl in Self::claims_of(&o, &self.world) {
                    claimed.insert(cl, rule.clone());
                }
                let mut r = o.to_json();
                r["rule"] = json!(rule);
                r["loop"] = json!("(production)");
                r["score"] = json!(0);
                order_rec.push(r);
                granted_by.entry(rule).or_default().push(orders.len());
                orders.push(o);
            }
            for (form, why) in refused {
                *refusals.entry(form).or_default().entry(why).or_insert(0) += 1;
            }
            production_rec = rec;
        }
        production_rec
    }

    /// The squad commands, taken in at the end of the think in the arbiter's order; a unit that joined a squad leaves
    /// the goal instance that held it (one owner). Then the units a claim took from a squad leave theirs.
    fn think_squads(&mut self, t: &mut Think, squad_fx: &[SquadFx]) {
        let (now, frame) = (t.now, t.frame);
        let Think {
            squads_rec,
            alloc_rec,
            host_releases,
            ..
        } = t;
        // The squad commands, taken in at the end of the think in the arbiter's order; a unit that joined a squad
        // leaves the goal instance that held it (one owner).
        if !squad_fx.is_empty() {
            for fx in squad_fx {
                // a squad tactic's squad, or a move between the store and the tasks
                if self.squad_change_in_tasks(&fx.change) {
                    match self.task_squad_apply(&fx.form, fx.priority, &fx.change, frame) {
                        Ok(lines) => squads_rec.extend(lines),
                        Err(why) => squads_rec.push(
                            json!({"cmd": fx.change.word(), "form": fx.form, "skipped": why}),
                        ),
                    }
                    continue;
                }
                let units = &self.world.units;
                let res = self
                    .world
                    .squads
                    .apply(&fx.change, now, |u| units.contains_key(&u));
                match res {
                    Ok(a) => {
                        if let Some((id, mission, units)) = &a.squad {
                            let mut r = json!({"cmd": fx.change.word(), "squad": id,
                                               "mission": self.enum_name(mission), "units": units, "form": fx.form});
                            if let Change::Merge { from, .. } = &fx.change {
                                r["from"] = json!(from);
                            }
                            squads_rec.push(r);
                        }
                        for (id, mission) in &a.emptied {
                            squads_rec.push(json!({"cmd": "end", "squad": id, "mission": self.enum_name(mission),
                                                   "units": [], "why": "no unit left", "form": fx.form}));
                        }
                    }
                    Err(why) => squads_rec
                        .push(json!({"cmd": fx.change.word(), "form": fx.form, "skipped": why})),
                }
                // a unit the change put into a store squad leaves its task squad (one place)
                self.task_squads_after_store(&fx.change, frame);
            }
            if !self.holdings.is_empty() {
                let w = &self.world;
                for h in &mut self.holdings {
                    let joined: Vec<i64> = h
                        .units
                        .iter()
                        .copied()
                        .filter(|&u| w.squad_of_unit(u).is_some())
                        .collect();
                    if joined.is_empty() {
                        continue;
                    }
                    h.units.retain(|u| !joined.contains(u));
                    h.last.retain(|u, _| !joined.contains(u));
                    if h.units.is_empty() {
                        alloc_rec.push(json!({"goal": h.goal, "key": show(&h.key),
                                              "ended": "its units joined squads", "units": joined}));
                    }
                }
                self.holdings.retain(|h| !h.units.is_empty());
            }
        }
        // The units a claim took from a squad, and the members the leave rule frees, leave their squads after the
        // texts' squad changes (each with its handover line).
        for (u, to, why) in std::mem::take(host_releases) {
            let Some(q) = self.world.squads.of_unit(u) else {
                continue;
            };
            let mission = self
                .world
                .squads
                .get(q)
                .map(|s| s.mission.clone())
                .unwrap_or(Val::None);
            let units = &self.world.units;
            let change = Change::Release {
                squad: q,
                units: vec![u],
            };
            if let Ok(a) = self
                .world
                .squads
                .apply(&change, now, |x| units.contains_key(&x))
            {
                squads_rec.push(
                    json!({"cmd": "release", "squad": q, "mission": self.enum_name(&mission),
                                       "units": [u], "form": "(owner table)", "why": why}),
                );
                for (id, t) in &a.emptied {
                    squads_rec.push(json!({"cmd": "end", "squad": id, "mission": self.enum_name(t),
                                           "units": [], "why": "no unit left", "form": "(owner table)"}));
                }
                let from = format!(
                    "group {q} ({})",
                    self.enum_name(&mission).as_str().unwrap_or("?")
                );
                self.world.owners.stats.released += 1;
                self.world.owners.line(frame, now, u, &from, &to, &why);
            }
        }
        // a task squad the think's changes and claims left with no member ends
        if !self.world.tasks.squads.is_empty() || !self.world.tasks.squad_lines.is_empty() {
            self.task_squads_sweep("(think end)", frame, squads_rec);
        }
    }

    /// The decisions as the trace lists them: every form evaluated this think, then the reactions' orders. Answers
    /// the refusals by kind and the decisions' input lines.
    fn think_decisions(
        &mut self,
        st: &State,
        t: &mut Think,
        a: &mut Arbiter,
    ) -> (BTreeMap<String, u64>, Vec<Value>) {
        let now = t.now;
        let Think {
            eval,
            form_stats,
            form_inputs,
            decisions,
            ..
        } = t;
        let Arbiter {
            granted_by,
            refusals,
            queued_forms,
            squad_forms,
            claim_forms,
            chosen,
            together_far,
            ..
        } = a;
        // The decisions as the trace lists them: every form evaluated this think.
        let mut refusal_kinds: BTreeMap<String, u64> = BTreeMap::new();
        let mut input_lines: Vec<Value> = Vec::new();
        for (fname, lname, _, inst) in eval.iter() {
            // an instance's decision under its own key
            let skey = stat_key(fname, *inst);
            let (n, best, fault) = form_stats.remove(&skey).unwrap_or((0, Vec::new(), None));
            let granted = granted_by.get(&skey).cloned().unwrap_or_default();
            let refused = refusals.remove(&skey).unwrap_or_default();
            for (k, v) in &refused {
                *refusal_kinds.entry(k.clone()).or_insert(0) += *v as u64;
            }
            let (outcome, reason) = if let Some(f) = fault {
                self.faults += 1;
                ("fault", f)
            } else if !granted.is_empty() {
                ("fired", format!("{} orders", granted.len()))
            } else if queued_forms.contains(&skey) {
                // Granted with queue entries (and no order of its own this think).
                ("fired", "queue entries".to_string())
            } else if squad_forms.contains(&skey) {
                // Granted with squad commands (and no order of its own this think).
                ("fired", "squad changes".to_string())
            } else if claim_forms.contains(&skey) {
                // Granted with claims on single units (and no order of its own this think).
                ("fired", "claims".to_string())
            } else if granted_by.contains_key(&skey) {
                // Granted with marks only (no calls), or with repeats only: it fired without an order.
                ("fired", "marks only".to_string())
            } else if n == 0 {
                (
                    "held",
                    "no instance (its when or each gave none)".to_string(),
                )
            } else if !refused.is_empty() {
                let (why, _) = refused
                    .iter()
                    .max_by_key(|(_, n)| **n)
                    .map(|(k, v)| (k.clone(), *v))
                    .unwrap();
                ("refused", why)
            } else {
                ("held", "no order".to_string())
            };
            // The decision's input line: what it read, with the values, and what it chose.
            if let Some((kept, more)) = form_inputs.remove(fname) {
                let fired_only = self
                    .log_inputs
                    .as_ref()
                    .and_then(|l| l.of(fname))
                    .unwrap_or(false);
                if !fired_only || outcome == "fired" {
                    let mut v = json!({"t": "inputs", "seq": st.seq, "frame": st.frame, "now": now,
                                       "rule": fname, "loop": lname, "outcome": outcome, "reason": reason,
                                       "orders": granted.len(),
                                       "values": kept.iter().map(|i| input_json(i, &self.world, &self.enums)).collect::<Vec<_>>()});
                    if self.program.goals.contains_key(fname) {
                        v["chosen"] = json!(chosen.remove(fname).unwrap_or_default());
                    }
                    if more > 0 {
                        v["more"] = json!(more);
                    }
                    input_lines.push(v);
                }
            }
            let mut d = json!({"rule": fname, "loop": lname, "outcome": outcome, "reason": reason});
            if let Some(id) = inst {
                if let Some(x) = self.insts.by_id.get(id) {
                    d["key"] = show(&x.key);
                }
                d["id"] = json!(id);
            }
            if n > 0 {
                d["instances"] = json!(n);
                d["orders"] = json!(granted);
                d["best"] = Value::Array(best);
                if !refused.is_empty() {
                    d["refusals"] = json!(refused);
                }
            }
            // a decision whose orders `together` rewrote to the gather point
            if let Some(&far) = together_far.get(&skey) {
                if far > 0 {
                    d["together"] = json!(format!("regroup ({far} far)"));
                }
            }
            decisions.push(d);
        }
        // Reactions' orders (outside the loops' forms).
        for (rname, idx) in granted_by.iter() {
            if self.program.reactions.contains_key(rname) {
                decisions.push(
                    json!({"rule": rname, "loop": "(observe)", "outcome": "fired",
                                      "reason": format!("{} orders", idx.len()), "orders": idx}),
                );
            }
        }
        (refusal_kinds, input_lines)
    }

    /// Act: what the orders change in the host's model.
    fn think_act(&mut self, st: &State, t: &Think, orders: &[Order], order_rec: &[Value]) {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        // this think's allocation takes are the tasks' for every reader from here on
        self.world.tasks.fresh.clear();
        for o in orders {
            // A hold command or a clock: the holds as the host keeps them; it changes no queue.
            if overlay(o) {
                self.world.apply_micro(o);
                continue;
            }
            // The unit's queue as the host keeps it (read only by the queue queries).
            self.world.note_order(o);
            // Its last step (read only by last_step_s and last_step).
            if let (true, "move", Some(p)) = (o.front, o.cmd, o.at) {
                self.world.note_step(o.unit, frame, p);
            }
            if o.cmd == "build" && !o.remove {
                if let Some(ty) = o.def.as_deref().and_then(|d| self.world.type_of_name(d)) {
                    let class = self.world.types[ty].class;
                    self.world.note_pending(crate::world::Pending {
                        builder: o.unit,
                        ty,
                        class,
                        since: now,
                    });
                }
            }
        }
        self.orders_sent += orders.len() as u64;
        // As the message holds them: a refusal names its order by the place in it.
        let (sent, rules): (Vec<(i64, Option<(i64, i64)>)>, Vec<String>) = orders
            .iter()
            .zip(order_rec)
            .filter(|(o, _)| crate::protocol::is_sent(o))
            .map(|(o, r)| {
                let rule = r["rule"].as_str().unwrap_or("?");
                ((o.unit, o.at), rule.to_string())
            })
            .unzip();
        // The orders by message, for a refusal that names its message by `ack` (the last 64 messages).
        if !sent.is_empty() {
            self.world.sent.insert(st.seq, sent.clone());
            self.sent_rules.insert(st.seq, rules.clone());
            while self.world.sent.len() > 64 {
                self.world.sent.pop_first();
            }
            while self.sent_rules.len() > 64 {
                self.sent_rules.pop_first();
            }
        }
        if !micro {
            self.last_orders = sent;
            self.last_rules = rules;
        }
    }

    /// Assess: the due loops' and instances' `continue while` and outcomes; then the squads' grants and the tasks'
    /// members as the think leaves them.
    fn think_assess(&mut self, t: &Think) -> Vec<Value> {
        let (micro, now, frame) = (t.micro, t.now, t.frame);
        let Think {
            kept_all,
            events,
            due,
            due_insts,
            assessment,
            ..
        } = t;
        let event_names: Vec<&str> = events.iter().map(|e| e.name).collect();
        let h_ = hscope("as.loops");
        let mut assess_rec = self.assess_loops(
            micro,
            now,
            frame,
            due,
            &event_names,
            assessment.as_ref(),
            kept_all,
        );
        drop(h_);
        let h_ = hscope("as.insts");
        if !micro {
            assess_rec.extend(self.assess_insts(
                now,
                frame,
                due_insts,
                due,
                &event_names,
                assessment.as_ref(),
                kept_all,
            ));
        }
        drop(h_);

        // the think's end: the members the assess's ends left free (an instance's grants lapsed) and those that joined
        // a squad holding by grant, or whose squad got a held mission, at the think's end are granted to their squads'
        // instances now (as at the join), so no claim of the next decide or a micro think finds them free
        if !micro {
            self.sync_all_squad_grants(frame, SQUAD_GRANT_THINK_END);
        }
        // the tasks' members as the think leaves them (their cost, a task's peak)
        if !micro && self.world.tasks.on && !self.world.tasks.insts.is_empty() {
            self.tasks_note();
        }
        assess_rec
    }

    /// The record and the bridge's log lines; a micro tick adds to the micro sum instead.
    fn think_record(&mut self, st: &State, t: Think, a: Arbiter, end: ThinkEnd) -> ThinkOut {
        let Think {
            micro,
            now,
            kept_all,
            events,
            rejected,
            due,
            due_insts,
            assessment,
            mut spend_rec,
            reaction_rec,
            decisions,
            events_rec,
            loops_rec,
            orient_rec,
            alloc_rec,
            tasks_rec,
            squads_rec,
            ..
        } = t;
        let Arbiter {
            orders,
            order_rec,
            granted_by,
            suppressed_total,
            ..
        } = a;
        let ThinkEnd {
            refusal_kinds,
            mut input_lines,
            production_rec,
            marks_rec,
            assess_rec,
        } = end;
        let frame = st.frame;
        let mut logs = Vec::new();
        if micro {
            let s = &mut self.micro_sum;
            if s.ticks == 0 {
                s.from = frame;
            }
            s.to = frame;
            s.ticks += 1;
            s.engaged_max = s.engaged_max.max(self.world.engaged.len());
            s.suppressed += suppressed_total;
            for d in &decisions {
                let rule = d["rule"].as_str().unwrap_or("?").to_string();
                let outcome = d["outcome"].as_str().unwrap_or("?").to_string();
                if outcome == "fault" {
                    s.faults += 1;
                }
                *s.decisions
                    .entry(rule)
                    .or_default()
                    .entry(outcome)
                    .or_insert(0) += 1;
            }
            for (r, o) in order_rec.iter().zip(&orders) {
                let arg = match (o.target, o.at) {
                    (Some(t), _) => json!(t),
                    (None, Some((x, z))) => json!([x, z]),
                    _ => Value::Null,
                };
                let mut line = json!([
                    frame,
                    o.unit,
                    if o.front && o.cmd == "move" {
                        "step"
                    } else {
                        o.cmd
                    },
                    arg,
                    r["rule"]
                ]);
                // a hold command with the whole order (its point, repairer, cause or why)
                if overlay(o) && o.cmd != "micro_stamp" {
                    if let Some(a) = line.as_array_mut() {
                        a.push(o.to_json());
                    }
                }
                s.orders.push(line);
            }
            for e in &events {
                *s.events.entry(e.name.to_string()).or_insert(0) += 1;
            }
            for (k, v) in refusal_kinds {
                *s.refusals.entry(k).or_insert(0) += v;
            }
            self.micro_orders += orders.len() as u64;
            // the decision inputs, where they are logged (a replay's; the micro lines carry none)
            self.explain_lines(&mut input_lines);
            return ThinkOut {
                orders,
                logs,
                record: Value::Null,
                parts: None,
                inputs: input_lines,
            };
        }
        self.micro_sum.suppressed += suppressed_total;
        for (rule, idx) in &granted_by {
            // A form granted with marks only (no calls) sent no order: nothing to log.
            let Some(&i0) = idx.first() else { continue };
            let first = &orders[i0];
            let what = describe(first, &self.world);
            let more = if idx.len() > 1 {
                format!(" (+{} more)", idx.len() - 1)
            } else {
                String::new()
            };
            logs.push(format!("f{} {rule}: {what}{more}", st.frame));
        }
        // Who answered each float this think: the forms that answer it (check 71) and fired.
        if !spend_rec.is_empty() {
            let fired: BTreeSet<&str> = decisions
                .iter()
                .filter(|d| d["outcome"] == "fired")
                .filter_map(|d| d["rule"].as_str())
                .chain(reaction_rec.iter().filter_map(|r| r["rule"].as_str()))
                .collect();
            for v in &mut spend_rec {
                if v["unspent"] == true {
                    let res = v["resource"].as_str().unwrap_or_default().to_string();
                    let by: Vec<&String> = self
                        .program
                        .answers
                        .get(&res)
                        .map(|a| a.iter().filter(|f| fired.contains(f.as_str())).collect())
                        .unwrap_or_default();
                    v["answered_by"] = json!(by);
                }
            }
        }
        // A full think: every loop that runs (or ended in this think's assess) was due. A loop per element: when each
        // of its instances was due.
        let full = self.loops.iter().zip(&due).enumerate().all(|(i, (l, d))| {
            if l.keyed.is_some() {
                self.insts
                    .of_loop(i)
                    .iter()
                    .all(|id| due_insts.contains(id))
            } else {
                *d || !l.running
            }
        });
        let (units_n, classes, res, enemies_seen, enemies_remembered, ordered) = {
            let w = &self.world;
            (
                w.units.len(),
                json!(w.counts()),
                json!({"metal": [w.metal.current, w.metal.storage, w.metal.income, w.metal.expense],
                       "energy": [w.energy.current, w.energy.storage, w.energy.income, w.energy.expense]}),
                w.enemies_at(true).count(),
                w.enemies.len(),
                w.pending.len(),
            )
        };
        // The traced values, evaluated after the think.
        let mut values = None;
        // with the caller's early send the traced values wait for it (`later_values`)
        let later = self.trace_values.is_some() && self.values_after_send && !micro;
        if self.trace_values.is_some() && !later {
            // The think's cache: the traced values read one world after the act phase, so a value whose marks or claims
            // changed since the decide phase is evaluated again here.
            let cache = &kept_all;
            // on the decide threads where `par_frames` allows, in order otherwise or after a parallel attempt that
            // could not stand
            let h_ = hscope("rec.values");
            let par = if self.par_frames(micro) {
                self.trace_values_par(cache, assessment.as_ref())
            } else {
                None
            };
            drop(h_);
            if par.is_some() {
                self.values_parallel += 1;
            }
            values = match par {
                Some(v) => Some(v),
                None => {
                    let _h = hscope("rec.values_seq");
                    self.reading(cache, assessment.as_ref(), Vec::new(), |h| {
                        self.trace_values_json(h)
                    })
                }
            };
        }
        // The think's answers, after its input lines (`--explain`).
        self.explain_lines(&mut input_lines);
        // The loops per element's handoff lines of this think (spawn, end, ...), after its line.
        input_lines.append(&mut self.insts.lines);
        // The owner table's handover lines of this think, after its line.
        if self.world.owners.on {
            input_lines.append(&mut self.world.owners.lines);
        }
        // The front line's grid, every bar.fl_trace_s seconds while it is on (front.rs).
        if let Some(v) = self.world.front.line.take() {
            input_lines.push(v);
        }
        // The record as its parts: built into its line here (`record_parts` off), or handed to the caller's writer
        // thread there (`assemble_think`, the same bytes).
        let parts = ThinkRec {
            seq: st.seq,
            frame: st.frame,
            now,
            full,
            res,
            units: units_n,
            classes,
            enemies_seen,
            enemies_remembered,
            ordered,
            loops: loops_rec,
            events: events_rec,
            reactions: reaction_rec,
            decisions,
            orders: order_rec,
            rejected,
            marks: marks_rec,
            assess: assess_rec,
            orient: orient_rec,
            spend: spend_rec,
            alloc: alloc_rec,
            production: production_rec,
            squads: squads_rec,
            refused_by_policy: if self.world.tasks.refused.is_empty() {
                Vec::new()
            } else {
                self.refused_by_policy()
            },
            tasks_alloc: tasks_rec,
            values,
        };
        if later {
            self.later = Some((kept_all, assessment));
        }
        wall_flush(micro, st.frame);
        if self.record_parts {
            ThinkOut {
                orders,
                logs,
                record: Value::Null,
                parts: Some(Box::new(parts)),
                inputs: input_lines,
            }
        } else {
            ThinkOut {
                orders,
                logs,
                record: assemble_think(parts, None, None),
                parts: None,
                inputs: input_lines,
            }
        }
    }

    /// The micro ticks since the last full think as one trace line (`t: micro`) and a line for the game's log, and a
    /// fresh sum; `None` when no micro tick ran. `ms` are the ticks' think times the caller measured.
    pub fn take_micro(&mut self) -> Option<(Value, String)> {
        if self.micro_sum.ticks == 0 {
            self.micro_sum.suppressed = 0;
            return None;
        }
        let s = std::mem::take(&mut self.micro_sum);
        let mut ms = s.ms.clone();
        ms.sort_by(|a, b| a.total_cmp(b));
        let total: f64 = ms.iter().sum();
        let max = ms.last().copied().unwrap_or(0.0);
        let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
        let mut by_rule: BTreeMap<String, u64> = BTreeMap::new();
        for o in &s.orders {
            *by_rule
                .entry(o[4].as_str().unwrap_or("?").to_string())
                .or_insert(0) += 1;
        }
        let line = format!(
            "f{}-f{} micro: {} orders in {} ticks{}",
            s.from,
            s.to,
            s.orders.len(),
            s.ticks,
            if by_rule.is_empty() {
                String::new()
            } else {
                format!(
                    " ({})",
                    by_rule
                        .iter()
                        .map(|(r, n)| format!("{r} {n}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
        let v = json!({"t": "micro", "from": s.from, "to": s.to, "ticks": s.ticks,
                       "ms_total": r3(total), "ms_max": r3(max), "engaged_max": s.engaged_max,
                       "decisions": s.decisions, "orders": s.orders, "repeats": s.suppressed,
                       "events": s.events, "refusals": s.refusals, "faults": s.faults});
        Some((v, line))
    }

    /// A factory's production queue: takes in this think's queue actions (`fx`, in the arbiter's order) and tells each
    /// factory whose production runs by its queue what to make. Per factory: an `add` renews its form's entry of that
    /// type (its age kept) or starts one; an entry whose form was evaluated this think (`evaluated`) and did not add it
    /// again lapses; `remove K` leaves out, this think, the entries of K of the forms ranked after the remover
    /// (priority, then the order in the texts), `clear` every entry of those forms; `sort by K` puts the form's own
    /// entries of K before its others. The merge: by priority, then oldest first, then rank; at most `production_len`
    /// units (an entry without a count fills what is left); the first `production_feed` units are fed. The factory is
    /// then told the difference by type between that and its production as the engine holds it: builds with a batch for
    /// the missing, removals for the extra (never the unit it makes now). Where the bridge sends no production, the
    /// host only adds: the fed units beyond the factory's queue length. A factory with orders on their way waits a
    /// think; one claimed by another form this think waits too. A factory whose entries are all gone is told to make
    /// nothing more and leaves the queue. Returns the orders with the form each is for, the trace's entries, and the
    /// refusals by form.
    #[allow(clippy::type_complexity)]
    fn run_production(
        &mut self,
        fx: Vec<QueueFx>,
        evaluated: &BTreeSet<String>,
        claimed: &BTreeMap<String, String>,
    ) -> (Vec<(Order, String)>, Vec<Value>, Vec<(String, String)>) {
        use taclang::ast::QueueOp;
        let now = self.world.now;
        let mut refused: Vec<(String, String)> = Vec::new();
        // This think's actions by factory: new entries, removes, clears, sorts.
        let mut asked: BTreeMap<i64, Vec<Entry>> = BTreeMap::new();
        let mut removes: BTreeMap<i64, Vec<(usize, (u8, usize))>> = BTreeMap::new();
        let mut clears: BTreeMap<i64, Vec<(u8, usize)>> = BTreeMap::new();
        let mut sorts: BTreeMap<i64, Vec<(String, usize)>> = BTreeMap::new();
        {
            let ctx = self.ctx();
            for q in &fx {
                let f = match &q.at {
                    Val::Ent(k, id)
                        if *k == OWN && self.world.class_of_unit(*id) == Some(Class::Factory) =>
                    {
                        *id
                    }
                    other => {
                        refused.push((
                            q.form.clone(),
                            format!(
                                "host: queue {} at {} (no factory of ours)",
                                q.op.word(),
                                show(other)
                            ),
                        ));
                        continue;
                    }
                };
                let items: Vec<Val> = match &q.item {
                    Some(Val::Set(s)) => s.iter().cloned().collect(),
                    Some(v) => vec![v.clone()],
                    None => Vec::new(),
                };
                let mut types = Vec::new();
                for it in &items {
                    match ctx.option_for(f, it) {
                        Some(t) => types.push(t),
                        None => refused.push((
                            q.form.clone(),
                            format!("host: factory {f} makes no {}", show(it)),
                        )),
                    }
                }
                match q.op {
                    QueueOp::Add => {
                        for t in types {
                            let list = asked.entry(f).or_default();
                            match list.iter_mut().find(|e| e.owner == q.form && e.ty == t) {
                                // Two adds of one form and type in one think: their counts add up.
                                Some(e) => {
                                    e.n = match (e.n, q.n) {
                                        (Some(a), Some(b)) => Some(a + b),
                                        _ => None,
                                    };
                                    e.prio = e.prio.min(q.prio);
                                }
                                None => list.push(Entry {
                                    ty: t,
                                    n: q.n,
                                    prio: q.prio,
                                    since: now,
                                    owner: q.form.clone(),
                                    rank: q.rank,
                                    first: false,
                                }),
                            }
                        }
                    }
                    QueueOp::Remove => {
                        removes
                            .entry(f)
                            .or_default()
                            .extend(types.into_iter().map(|t| (t, q.rank)));
                    }
                    QueueOp::Clear => clears.entry(f).or_default().push(q.rank),
                    QueueOp::Sort => {
                        sorts
                            .entry(f)
                            .or_default()
                            .extend(types.into_iter().map(|t| (q.form.clone(), t)));
                    }
                }
            }
        }
        let factories: BTreeSet<i64> = asked
            .keys()
            .chain(self.production.keys())
            .copied()
            .collect();
        let mut orders: Vec<(Order, String)> = Vec::new();
        let mut rec: Vec<Value> = Vec::new();
        for f in factories {
            let Some(u) = self.world.units.get(&f).cloned() else {
                self.production.remove(&f);
                continue;
            };
            let old = self.production.remove(&f).unwrap_or_default();
            // The entries of forms not evaluated this think stand; the others are what their forms asked for now.
            let mut entries: Vec<Entry> = old
                .entries
                .iter()
                .filter(|e| !evaluated.contains(&e.owner))
                .cloned()
                .collect();
            for mut e in asked.remove(&f).unwrap_or_default() {
                if let Some(o) = old
                    .entries
                    .iter()
                    .find(|o| o.owner == e.owner && o.ty == e.ty)
                {
                    e.since = o.since;
                }
                entries.retain(|x| !(x.owner == e.owner && x.ty == e.ty));
                entries.push(e);
            }
            let sorted = sorts.remove(&f).unwrap_or_default();
            for e in &mut entries {
                e.first = sorted.iter().any(|(o, t)| *o == e.owner && *t == e.ty);
            }
            let rm = removes.remove(&f).unwrap_or_default();
            let cl = clears.remove(&f).unwrap_or_default();
            let mut active: Vec<&Entry> = entries
                .iter()
                .filter(|e| !rm.iter().any(|(t, r)| *t == e.ty && e.rank > *r))
                .filter(|e| !cl.iter().any(|r| e.rank > *r))
                .collect();
            active.sort_by_key(|e| (e.prio, e.since, e.rank, !e.first));
            let len = self.production_len.max(1) as usize;
            let mut units: Vec<(usize, &str)> = Vec::new();
            for e in &active {
                let n = match e.n {
                    Some(n) => n.max(0) as usize,
                    None => len.saturating_sub(units.len()),
                };
                for _ in 0..n {
                    if units.len() < len {
                        units.push((e.ty, e.owner.as_str()));
                    }
                }
            }
            let fed: Vec<(usize, String)> = units
                .iter()
                .take(self.production_feed.max(1) as usize)
                .map(|(t, o)| (*t, o.to_string()))
                .collect();
            let name = |t: usize| self.world.types[t].def.name.clone();
            let mut entry_rec = json!({"unit": f,
                "entries": entries.iter().map(|e| json!([name(e.ty), e.n, format!("P{}", e.prio), e.owner, e.since])).collect::<Vec<_>>(),
                "fed": fed.iter().map(|(t, _)| name(*t)).collect::<Vec<_>>()});
            // Reconcile with the engine's production.
            let wait = if u.pending > 0 {
                Some("orders on their way")
            } else if claimed.contains_key(&format!("unit {f}")) {
                Some("claimed by another form")
            } else {
                None
            };
            let mut told = Vec::new();
            if let Some(w) = wait {
                entry_rec["waits"] = json!(w);
            } else {
                let building = self.world.units.get(&u.building).map(|b| b.ty);
                let mut want: BTreeMap<usize, i64> = BTreeMap::new();
                for (t, _) in &fed {
                    *want.entry(*t).or_default() += 1;
                }
                let owner_of = |t: usize| {
                    fed.iter()
                        .find(|(x, _)| *x == t)
                        .map_or("(production)".to_string(), |x| x.1.clone())
                };
                let order = |t: usize, n: i64, remove: bool| Order {
                    unit: f,
                    cmd: "build",
                    def: Some(self.world.types[t].def.name.clone()),
                    at: Some((u.x, u.z)),
                    count: (n > 1).then_some(n),
                    remove,
                    ..Order::default()
                };
                match &u.production {
                    Some(list) => {
                        let mut have: BTreeMap<usize, i64> = BTreeMap::new();
                        for (t, n) in list {
                            *have.entry(*t).or_default() += n;
                        }
                        // The unit in production stays.
                        if let Some(b) = building {
                            if have.get(&b).copied().unwrap_or(0) > 0 {
                                let w = want.entry(b).or_default();
                                *w = (*w).max(1);
                            }
                        }
                        let mut seen_t: Vec<usize> = Vec::new();
                        for (t, _) in &fed {
                            if seen_t.contains(t) {
                                continue;
                            }
                            seen_t.push(*t);
                            let d = want[t] - have.get(t).copied().unwrap_or(0);
                            if d > 0 {
                                told.push((order(*t, d, false), owner_of(*t)));
                            }
                        }
                        for (t, h) in &have {
                            let d = h - want.get(t).copied().unwrap_or(0);
                            if d > 0 {
                                told.push((order(*t, d, true), "(production)".to_string()));
                            }
                        }
                    }
                    None => {
                        // The production is not sent: only add what lies beyond the factory's queue.
                        let beyond: Vec<usize> = fed
                            .iter()
                            .skip(u.queue.max(0) as usize)
                            .map(|(t, _)| *t)
                            .collect();
                        let mut i = 0;
                        while i < beyond.len() {
                            let t = beyond[i];
                            let mut n = 0;
                            while i < beyond.len() && beyond[i] == t {
                                n += 1;
                                i += 1;
                            }
                            told.push((order(t, n, false), owner_of(t)));
                        }
                    }
                }
            }
            let done = wait.is_none();
            orders.extend(told);
            if !(entries.is_empty() && done) {
                self.production.insert(
                    f,
                    Production {
                        entries,
                        fed: fed.iter().map(|(t, _)| *t).collect(),
                    },
                );
            } else {
                entry_rec["ends"] = json!(true);
            }
            rec.push(entry_rec);
        }
        (orders, rec, refused)
    }

    /// The allocation of one think. Holdings end whose loop ended or whose goal, evaluated this think, no longer offers
    /// their instance. The offers go by priority, then score (a running instance's score plus its switch margin and
    /// inertia; at equal standing the running one first), then the forms' order. Each takes, per part of its `wants`,
    /// its own units first and then free ones, in `give by` order (lowest first; without it nearest its place first,
    /// then by id): `N kind` takes N, `until C of kind` adds units until C holds over the units assigned (a running
    /// instance keeps the units it has), `max` caps the count. A unit is free when no earlier offer took it this think
    /// and it is unheld, held by an offer that comes later, or held by an instance not offered this think of a lower
    /// priority. A finished unit only; `give by ... if C` leaves out the units where C fails. An offer below its `min`
    /// (none: at least one unit; `min wants`: every count and every `until`) or beyond the goal's `pick` gets nothing,
    /// and its holding ends. A granted instance's `do` runs with its units in the role's name; a call whose `unit` is
    /// the set is one call per unit.
    fn allocate(
        &mut self,
        offers: Vec<Offer>,
        evaluated: &BTreeSet<String>,
        seq0: usize,
        kept: &taclang::compile::ThinkCache,
    ) -> Allocated {
        let mut out = Allocated::default();
        let now = self.world.now;
        let running_loops: Vec<bool> = self.loops.iter().map(|l| l.running).collect();
        let mut old = std::mem::take(&mut self.holdings);
        {
            let w = &self.world;
            old.retain_mut(|h| {
                h.units.retain(|u| w.units.contains_key(u));
                let offered = offers
                    .iter()
                    .any(|o| o.form == h.goal && o.inst.key == h.key);
                let why = if !running_loops.get(h.looped).copied().unwrap_or(false) {
                    Some("its loop ended")
                } else if evaluated.contains(&h.goal) && !offered {
                    Some("its instance is no longer offered")
                } else if h.units.is_empty() {
                    Some("its units are gone")
                } else {
                    None
                };
                if let Some(why) = why {
                    out.rec
                        .push(json!({"goal": h.goal, "key": show(&h.key), "ended": why,
                                        "units": h.units}));
                }
                why.is_none()
            });
        }
        let ctx = self.ctx();
        let keep = taclang::compile::KeepHost {
            inner: &ctx,
            cache: kept,
        };
        let host: &dyn taclang::compile::Host = &keep;
        let (pre, order) = self.offers_standing(&offers, &old, host, &mut out);
        let rank_of_holding: BTreeMap<usize, usize> = order
            .iter()
            .enumerate()
            .filter_map(|(r, &i)| pre[i].as_ref().and_then(|p| p.running).map(|h| (h, r)))
            .collect();
        let held: BTreeMap<i64, usize> = old
            .iter()
            .enumerate()
            .flat_map(|(h, x)| x.units.iter().map(move |&u| (u, h)))
            .collect();
        let pool = Pool {
            w: &self.world,
            ctx: &ctx,
            host,
            old: &old,
            held,
            rank_of_holding,
        };
        let mut taken: BTreeMap<i64, usize> = BTreeMap::new();
        let mut granted_of: BTreeMap<&str, i64> = BTreeMap::new();
        let mut new: Vec<(usize, Holding)> = Vec::new();
        let mut preempted: BTreeSet<i64> = BTreeSet::new();
        for (rank, &i) in order.iter().enumerate() {
            let o = &offers[i];
            let p = pre[i].as_ref().expect("an offer that runs");
            let inst = &o.inst;
            let role = inst.wants.first().map(|w| w.0.clone()).unwrap_or_default();
            let refuse = |out: &mut Allocated, why: String| {
                out.refused.push((o.form.clone(), why.clone()));
                out.rec
                    .push(json!({"goal": o.form, "key": show(&inst.key), "refused": why}));
            };
            let granted = granted_of.get(o.form.as_str()).copied().unwrap_or(0);
            let res = pool.choose(o, p, rank, &taken, granted);
            let ended = |out: &mut Allocated| {
                if let Some(h) = p.running {
                    out.rec.push(
                        json!({"goal": o.form, "key": show(&inst.key), "ended": "refused",
                                        "units": old[h].units}),
                    );
                }
            };
            match res {
                Err(f) => {
                    out.faults.push((o.form.clone(), fault_text(&f)));
                    ended(&mut out);
                }
                Ok(None) => {
                    refuse(&mut out, "beyond its pick".into());
                    ended(&mut out);
                }
                Ok(Some(units)) if units.is_empty() => {
                    refuse(
                        &mut out,
                        format!("below its min ({} wanted)", inst.min.max(1)),
                    );
                    ended(&mut out);
                }
                Ok(Some(units)) => {
                    *granted_of.entry(o.form.as_str()).or_insert(0) += 1;
                    let mut kept = 0;
                    for &u in &units {
                        taken.insert(u, i);
                        match pool.held.get(&u) {
                            Some(&h) if Some(h) == p.running => kept += 1,
                            Some(_) => {
                                preempted.insert(u);
                            }
                            None => {}
                        }
                    }
                    let prev = p.running.map(|h| &old[h]);
                    out.rec
                        .push(json!({"goal": o.form, "key": show(&inst.key), "role": role,
                                        "score": show(&Val::Num(inst.score)), "units": units,
                                        "kept": kept, "since": prev.map_or(now, |h| h.since)}));
                    new.push((
                        i,
                        Holding {
                            goal: o.form.clone(),
                            key: inst.key.clone(),
                            looped: o.li,
                            role: role.clone(),
                            units,
                            priority: inst.priority,
                            since: prev.map_or(now, |h| h.since),
                            last: prev.map(|h| h.last.clone()).unwrap_or_default(),
                        },
                    ));
                }
            }
        }
        let mut holdings = kept_holdings(&old, &pre, &preempted);
        self.granted_cands(&offers, &new, host, seq0, &mut out);
        holdings.extend(new.into_iter().map(|(_, h)| h));
        self.holdings = holdings;
        out
    }

    /// Each offer's standing (none where its margin faults) and the offers' order: priority, then score (a running
    /// instance's with its margin; at equal standing the running one first), then the forms' order.
    fn offers_standing(
        &self,
        offers: &[Offer],
        old: &[Holding],
        host: &dyn taclang::compile::Host,
        out: &mut Allocated,
    ) -> (Vec<Option<Pre<'_>>>, Vec<usize>) {
        let w = &self.world;
        let mut pre: Vec<Option<Pre>> = Vec::new();
        for o in offers {
            let goal = &self.program.goals[&o.form];
            let running = old
                .iter()
                .position(|h| h.goal == o.form && h.key == o.inst.key);
            let margin = goal
                .switch_margin(host, &o.inst)
                .and_then(|m| Ok(m.unwrap_or(0) + goal.inertia(host, &o.inst)?.unwrap_or(0)));
            let margin = match margin {
                Ok(m) => m,
                Err(f) => {
                    out.faults.push((o.form.clone(), fault_text(&f)));
                    pre.push(None);
                    continue;
                }
            };
            // The instance's place: its first value that has one (a point, an enemy as remembered, a unit of ours).
            let place = o.inst.binds.iter().find_map(|(_, v)| match v {
                Val::Ent(k, _) if *k == binding::POINT => binding::xz(v),
                Val::Ent(k, id) if *k == ENEMY => w.enemies.get(id).map(|m| (m.x, m.z)),
                Val::Ent(k, id) if *k == OWN => w.units.get(id).map(|u| (u.x, u.z)),
                _ => None,
            });
            pre.push(Some(Pre {
                goal,
                running,
                margin,
                place,
            }));
        }
        let mut order: Vec<usize> = (0..offers.len()).filter(|&i| pre[i].is_some()).collect();
        let standing = |i: usize| {
            let p = pre[i].as_ref().expect("an offer that runs");
            offers[i].inst.score + if p.running.is_some() { p.margin } else { 0 }
        };
        order.sort_by_key(|&i| {
            (
                offers[i].inst.priority,
                std::cmp::Reverse(standing(i)),
                pre[i].as_ref().is_some_and(|p| p.running.is_none()),
                offers[i].order,
                i,
            )
        });
        (pre, order)
    }

    /// The granted instances' orders: the `do` with the units in the role.
    fn granted_cands(
        &self,
        offers: &[Offer],
        new: &[(usize, Holding)],
        host: &dyn taclang::compile::Host,
        seq0: usize,
        out: &mut Allocated,
    ) {
        for (i, h) in new {
            let o = &offers[*i];
            let g = &self.program.goals[&o.form];
            let mut units: Vec<Val> = h.units.iter().map(|&u| Val::Ent(OWN, u)).collect();
            units.sort();
            let set = Val::Set(Arc::new(units));
            match g.effects_with(host, &o.inst, &[(h.role.clone(), set)]) {
                Ok(effects) => out.cands.push(Cand {
                    form: o.form.clone(),
                    looped: o.looped.clone(),
                    priority: o.inst.priority,
                    order: o.order,
                    score: o.inst.score,
                    seq: seq0 + out.cands.len(),
                    key: Some(o.inst.key.clone()),
                    effects: per_unit(effects),
                    micro: o.micro,
                    alloc: Some((h.goal.clone(), h.key.clone())),
                    ..Default::default()
                }),
                Err(f) => out.faults.push((o.form.clone(), fault_text(&f))),
            }
        }
    }

    fn end_loop(&mut self, i: usize, frame: i64) {
        self.loops[i].running = false;
        for j in 0..self.loops.len() {
            if self.loops[j].parent == Some(i) && self.loops[j].running {
                self.end_loop(j, frame);
            }
            // a loop per element's instances end with their parent
            if self.loops[j].parent == Some(i) && self.loops[j].keyed.is_some() {
                for id in self.insts.of_loop(j) {
                    self.end_inst(id, "parent ended", "", &[], frame);
                }
            }
        }
    }
}

/// One order in words, for the bridge's log.
pub fn describe(o: &Order, w: &World) -> String {
    let at =
        o.at.map(|(x, z)| format!(" ({x}, {z})"))
            .unwrap_or_default();
    let ty = |id: i64| {
        w.units
            .get(&id)
            .map(|u| w.types[u.ty].def.name.clone())
            .unwrap_or_else(|| "?".into())
    };
    match o.cmd {
        "build" => format!(
            "{} {} builds {}{at}",
            ty(o.unit),
            o.unit,
            o.def.as_deref().unwrap_or("?")
        ),
        "guard" | "repair" => format!(
            "{} {} {}s {}",
            ty(o.unit),
            o.unit,
            o.cmd,
            o.target
                .map_or("?".to_string(), |t| format!("{} {t}", ty(t)))
        ),
        "attack" if o.target.is_none() => {
            format!("{} {} attacks the ground at{at}", ty(o.unit), o.unit)
        }
        "attack" => format!(
            "{} {} attacks enemy {}",
            ty(o.unit),
            o.unit,
            o.target.unwrap_or(-1)
        ),
        "set_target" if o.target.is_none() => {
            format!("{} {} targets the ground at{at}", ty(o.unit), o.unit)
        }
        "set_target" => format!(
            "{} {} targets enemy {}",
            ty(o.unit),
            o.unit,
            o.target.unwrap_or(-1)
        ),
        "move" if o.front => format!("{} {} steps to{at}", ty(o.unit), o.unit),
        c => format!("{} {} {c}{at}", ty(o.unit), o.unit),
    }
}
