// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Taclang host for Beyond All Reason: it plays one team of a BAR game through the bridge (PROTOCOL.md).
//!
//! ```text
//! cargo run --release -- --port 7801 --texts v0 --params v0/params.toml [--trace trace.jsonl] [--lockstep] ...
//! cargo run --release -- --check --texts v0 --params v0/params.toml
//! ```
//!
//! `USAGE` and the host's README name every option.
//!
//! It listens on 127.0.0.1:PORT, takes one connection from the bridge, answers every `state` with an `orders` message
//! (in lockstep the game waits for it), writes one line per think into the decision trace, sends each think's decisions
//! to the game's log, and exits when the bridge closes the link. `--check` compiles the texts, prints the checker's
//! findings and exits.
//!
//! The binding is `bar.tacl` with `kinds.tacl` (built in); `protocol.rs` reads and writes the messages, `world.rs`
//! keeps the game's state, `binding.rs` answers the texts' queries, `runtime.rs` runs the loops, the arbiter and the
//! record, `counters.rs` reads the counter table (`data/counters.toml`, built in; `--counters` replaces it), `kinds.rs`
//! the kinds by name (`data/kinds.toml`, built in) and `water.rs` the water facts (`data/water.toml`, built in).

mod binding;
mod board;
mod counters;
mod deadzone;
mod edits;
mod factory;
mod focus;
mod front;
mod grid;
mod insts;
mod kinds;
mod model;
mod owners;
mod paths;
mod planes;
mod protocol;
mod runtime;
mod seen;
mod shadow;
mod squads;
mod tables;
mod tasks;
mod terrain;
mod water;
mod world;

#[cfg(test)]
mod arbiter_order_tests;
#[cfg(test)]
mod arc_tests;
#[cfg(test)]
mod deadzone_tests;
#[cfg(test)]
mod edits_tests;
#[cfg(test)]
mod fire_tests;
#[cfg(test)]
mod focus_tests;
#[cfg(test)]
mod front_tests;
#[cfg(test)]
mod handover_tests;
#[cfg(test)]
mod loops_tests;
#[cfg(test)]
mod micro_layer_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod path_tests;
#[cfg(test)]
mod perf_tests;
#[cfg(test)]
mod repair_tests;
#[cfg(test)]
mod seen_tests;
#[cfg(test)]
mod serve_tests;
#[cfg(test)]
mod shadow_tests;
#[cfg(test)]
mod spend_tests;
#[cfg(test)]
mod tasks_alloc_tests;
#[cfg(test)]
mod tasks_build_tests;
#[cfg(test)]
mod tasks_first_tests;
#[cfg(test)]
mod tasks_holder_clause_tests;
#[cfg(test)]
mod tasks_life_join_tests;
#[cfg(test)]
mod tasks_life_priority_tests;
#[cfg(test)]
mod tasks_members_tests;
#[cfg(test)]
mod tasks_policy_tests;
#[cfg(test)]
mod tasks_reads_tests;
#[cfg(test)]
mod tasks_rescue_tests;
#[cfg(test)]
mod tasks_squads_tests;
#[cfg(test)]
mod tasks_start_tests;
#[cfg(test)]
mod tasks_times_tests;
#[cfg(test)]
mod tasks_together_tests;
#[cfg(test)]
mod tasks_words_tests;
#[cfg(test)]
mod tasks_yield_when_tests;
#[cfg(test)]
mod terrain_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trace_tests;
#[cfg(test)]
mod trade_tests;

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{json, Value};

use protocol::Msg;
use runtime::Runtime;

pub const HOST: &str = concat!("taclang-bar-host/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Clone)]
struct Args {
    /// `--serve`: the persistent test host: the texts are loaded once, and every connection is one session (a decision
    /// case's or a vignette's run) that begins with a `session` line naming its own arguments; `--serve-idle S`: the
    /// host exits after S seconds without a session.
    serve: bool,
    serve_idle: u64,
    port: u16,
    texts: PathBuf,
    params: PathBuf,
    trace: Option<PathBuf>,
    record: Option<PathBuf>,
    lockstep: bool,
    level: Level,
    name: String,
    check: bool,
    counters: Option<PathBuf>,
    /// `--log-inputs SPEC` and `--log-inputs-max N`.
    log_inputs: Option<String>,
    log_inputs_max: usize,
    /// `--decide-threads N`: the threads a full think's decide phase evaluates its forms on (default
    /// `runtime::DECIDE_THREADS`; 1: one after another). The decisions are the same.
    decide_threads: Option<usize>,
    /// `--trace-values NAMES`: the parameterless defines and queries on every think's line; off by default.
    trace_values: Option<String>,
    log_inputs_depth: u32,
    /// `--building-memory until_seen_gone`: enemy buildings are remembered until their place is seen without them
    /// (default `timed`: forgotten `host.building_memory_s` after they were last seen).
    until_seen_gone: bool,
    /// `--quiet-thinks N`: the first N full thinks decide nothing (a decision case's memory states).
    quiet_thinks: u64,
    /// `--seed N`: the seed of the texts' draws (default: the parameter `host.seed`, else 0).
    seed: Option<u64>,
    /// `--unit-memory until_seen_gone`: enemy units are remembered until their last place is seen without them (default
    /// `timed`: forgotten `host.memory_s` after they were last seen).
    unit_until_seen_gone: bool,
    /// `--widgets-off all|NAME[,NAME...]`: game widgets the bridge turns off besides its own list (`all`: its extra
    /// list of the widgets that give our units orders); none by default.
    widgets_off: Vec<String>,
    /// `--model ADDR` (a runner on a loopback address), `--model-every S`, `--model-first S`, `--model-hold-ms MS`: the
    /// model link (model.rs); off by default.
    model: Option<String>,
    model_every: i64,
    model_first: Option<i64>,
    model_hold_ms: u64,
    /// `--model-live`: the live model link (no hold, turns on request, group orders, `obs`); `--model-safe-forms
    /// A,B*,...`: the forms that may still order a unit a group order holds.
    model_live: bool,
    model_safe_forms: Vec<String>,
    /// `--model-inlog FILE`: every runner line the link handles, with its place in the bridge stream (a resumable live
    /// game's record); `--model-replay FILE [--model-replay-to FRAME]`: a recorded game's runner lines fed at their
    /// places, up to the first state at FRAME or later (then the live runner leads; without FRAME to the end: the
    /// recorded game again).
    model_inlog: Option<PathBuf>,
    model_replay: Option<PathBuf>,
    model_replay_to: Option<i64>,
    /// `--edit-live`: the model link takes live edits of the texts (edits.rs); `--edit-log FILE`: every edit and undo,
    /// one JSON line each; `--edits FILE`: a recorded game's edits applied at their places (a replay; with or without
    /// the model link).
    edit_live: bool,
    edit_log: Option<PathBuf>,
    edits: Option<PathBuf>,
    /// `--explain FILE.json`: the questions a replay answers, the "why not?" of a decision (explain.rs); only with
    /// `--lockstep`.
    explain: Option<PathBuf>,
    /// `--forms OUT` (with `--check`): the written-out forms as text, for a comparison of two loads
    /// (`taclang::dump::forms_text`); `--forms-map MAP`: new names for forms and the order of their arguments
    /// (`read_forms_map`).
    forms: Option<PathBuf>,
    forms_map: Option<PathBuf>,
}

/// `--forms-map`: `{old name: {"new": NAME, "args": [old places]}}`.
fn read_forms_map(path: &std::path::Path) -> Result<taclang::dump::FormsMap, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let entries = v.as_object().ok_or("not a JSON object")?;
    entries
        .iter()
        .map(|(old, x)| {
            let new = x["new"].as_str().ok_or(format!("{old}: no `new`"))?;
            let args = x["args"]
                .as_array()
                .ok_or(format!("{old}: no `args`"))?
                .iter()
                .map(|i| i.as_u64().map(|i| i as usize))
                .collect::<Option<Vec<_>>>()
                .ok_or(format!("{old}: `args` are places"))?;
            Ok((old.clone(), (new.to_string(), args)))
        })
        .collect()
}

/// What the host asks of the bridge after the hello, as the fields of its `config` message (PROTOCOL.md, "config");
/// `None`: nothing. A micro state every `micro_every` frames (0: none) for our fighters with an enemy within their
/// weapon range plus `micro_reach` elmos; the features the player sees every `features_every` states
/// (`host.features_every`), those with at least `features_min_metal`; `widgets_off` (`--widgets-off`): game widgets the
/// bridge turns off besides its own list (`all`: every widget of its extra list of order-giving widgets).
fn config_fields(
    rt: &Runtime,
    widgets_off: &[String],
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let micro = rt.micro_config();
    if micro.is_none() && rt.features.is_none() && widgets_off.is_empty() && !rt.kills_gone {
        return None;
    }
    let mut c = serde_json::Map::new();
    let mut put = |key: &str, value: serde_json::Value| c.insert(key.into(), value);
    let (every, reach) = micro.unwrap_or((0, 200));
    put("micro_every", json!(every));
    put("micro_reach", json!(reach));
    if let Some((every, min_metal)) = rt.features {
        put("features_every", json!(every));
        put("features_min_metal", json!(min_metal));
    }
    if !widgets_off.is_empty() {
        put("widgets_off", json!(widgets_off));
    }
    // the units of the micro layer, only where host.micro_units names them
    if micro.is_some() && !rt.world.micro_defs.is_empty() {
        if rt.world.micro_projectiles > 0.0 {
            put("micro_projectiles", json!(rt.world.micro_projectiles));
        }
        put("micro_units", json!(rt.world.micro_defs));
    }
    // our kills out of sight as `gone` (`host.kills_gone`)
    if rt.kills_gone {
        put("kills_gone", json!(true));
    }
    Some(c)
}

const USAGE: &str = "usage: bar --port P --texts DIR --params FILE [--trace FILE.jsonl] [--lockstep] \
                     [--log-level error|warn|info|debug] [--name NAME] [--record FILE.jsonl] [--counters FILE.toml] \
                     [--log-inputs all|NAME[:fired][,NAME...]] [--log-inputs-max N] [--log-inputs-depth D] \
                      [--trace-values NAME[,NAME...]] [--decide-threads N] \
                     [--building-memory until_seen_gone|timed] [--quiet-thinks N] [--seed N] \
                     [--unit-memory until_seen_gone|timed] [--widgets-off all|NAME[,NAME...]] \
                     [--model 127.0.0.1:PORT [--model-every S] [--model-first S] [--model-hold-ms MS] \
                     [--model-live [--model-safe-forms A,B*,...]] [--model-inlog FILE] \
                     [--model-replay FILE [--model-replay-to FRAME]]] [--compat 0.21] \
                     [--edit-live] [--edit-log FILE.jsonl] [--edits FILE.jsonl] [--serve [--serve-idle S]] \
                     [--explain FILE.json (with --lockstep)] \
                     | --check --texts DIR --params FILE [--counters FILE.toml] [--log-inputs ...] [--compat 0.21] \
                     [--forms OUT [--forms-map MAP]]";

/// The arguments a `--serve` host takes per session (its `session` line): the trace, the case's memory states and seed,
/// the traced values and inputs, its parameters (a case's or a variant's own) and its name. Every other argument is the
/// host's own, given when it starts, the same for every session.
const SESSION_ARGS: &[&str] = &[
    "--trace",
    "--record",
    "--quiet-thinks",
    "--seed",
    "--trace-values",
    "--log-inputs",
    "--log-inputs-max",
    "--log-inputs-depth",
    "--params",
    "--name",
];

fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args().skip(1).collect(), None)
}

/// The value `v` of the argument `k` as a number.
fn read<T>(k: &str, v: &str) -> Result<T, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    v.parse().map_err(|e| format!("{k}: {e}"))
}

/// The names of a comma-separated list.
fn names(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The value of one of the two memory options: `true` for `until_seen_gone`, `false` for `timed`.
fn until_seen_gone(k: &str, v: &str) -> Result<bool, String> {
    match v {
        "until_seen_gone" => Ok(true),
        "timed" => Ok(false),
        other => Err(format!("{k}: {other}: until_seen_gone or timed")),
    }
}

/// `k`, one of `SESSION_ARGS`, set to `v` in `a`.
fn set_session_arg(a: &mut Args, k: &str, v: String) -> Result<(), String> {
    match k {
        "--trace" => a.trace = Some(PathBuf::from(v)),
        "--record" => a.record = Some(PathBuf::from(v)),
        "--quiet-thinks" => a.quiet_thinks = read(k, &v)?,
        "--seed" => a.seed = Some(read(k, &v)?),
        "--trace-values" => a.trace_values = Some(v),
        "--log-inputs" => a.log_inputs = Some(v),
        "--log-inputs-max" => a.log_inputs_max = read(k, &v)?,
        "--log-inputs-depth" => a.log_inputs_depth = read(k, &v)?,
        "--params" => a.params = PathBuf::from(v),
        _ => a.name = v,
    }
    Ok(())
}

/// The arguments `list`; with `base`, a session's arguments over the `--serve` host's own (only `SESSION_ARGS`; the
/// per-session ones start from their defaults).
fn parse_args_from(list: Vec<String>, base: Option<&Args>) -> Result<Args, String> {
    if let Some(b) = base {
        let mut a = b.clone();
        a.trace = None;
        a.record = None;
        a.quiet_thinks = 0;
        a.seed = None;
        a.trace_values = None;
        a.log_inputs = None;
        a.log_inputs_max = runtime::LogInputs::MAX;
        a.log_inputs_depth = runtime::LogInputs::DEPTH;
        let mut it = list.into_iter();
        while let Some(k) = it.next() {
            if !SESSION_ARGS.contains(&k.as_str()) {
                return Err(format!(
                    "session: {k} is the host's own argument, not a session's ({})",
                    SESSION_ARGS.join(", ")
                ));
            }
            let v = it.next().ok_or(format!("session: {k} needs a value"))?;
            set_session_arg(&mut a, &k, v)?;
        }
        return Ok(a);
    }
    let mut a = Args {
        serve: false,
        serve_idle: 600,
        port: 0,
        texts: PathBuf::new(),
        params: PathBuf::new(),
        trace: None,
        record: None,
        lockstep: false,
        level: Level::Info,
        name: String::new(),
        check: false,
        counters: None,
        log_inputs: None,
        log_inputs_max: runtime::LogInputs::MAX,
        log_inputs_depth: runtime::LogInputs::DEPTH,
        decide_threads: None,
        trace_values: None,
        until_seen_gone: false,
        quiet_thinks: 0,
        seed: None,
        unit_until_seen_gone: false,
        widgets_off: Vec::new(),
        model: None,
        model_every: 60,
        model_first: None,
        model_hold_ms: 30_000,
        model_live: false,
        model_safe_forms: Vec::new(),
        model_inlog: None,
        model_replay: None,
        model_replay_to: None,
        edit_live: false,
        edit_log: None,
        edits: None,
        explain: None,
        forms: None,
        forms_map: None,
    };
    let mut it = list.into_iter();
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or(format!("{k} needs a value\n{USAGE}"));
        match k.as_str() {
            k if SESSION_ARGS.contains(&k) => {
                let v = val()?;
                set_session_arg(&mut a, k, v)?
            }
            "--port" => a.port = read(&k, &val()?)?,
            "--texts" => a.texts = PathBuf::from(val()?),
            "--counters" => a.counters = Some(PathBuf::from(val()?)),
            "--decide-threads" => {
                let n: usize = read(&k, &val()?)?;
                if n == 0 {
                    return Err("--decide-threads: at least 1".into());
                }
                a.decide_threads = Some(n)
            }
            "--log-level" => {
                a.level = match val()?.as_str() {
                    "error" => Level::Error,
                    "warn" => Level::Warn,
                    "info" => Level::Info,
                    "debug" => Level::Debug,
                    other => return Err(format!("--log-level: unknown level {other}")),
                }
            }
            "--building-memory" => a.until_seen_gone = until_seen_gone(&k, &val()?)?,
            "--unit-memory" => a.unit_until_seen_gone = until_seen_gone(&k, &val()?)?,
            "--widgets-off" => {
                a.widgets_off = names(&val()?);
                if a.widgets_off.is_empty() {
                    return Err("--widgets-off: all or the widgets' names, comma-separated".into());
                }
            }
            "--model" => a.model = Some(val()?),
            "--model-every" => {
                a.model_every = read(&k, &val()?)?;
                if a.model_every < 1 {
                    return Err("--model-every: at least 1 game second".into());
                }
            }
            "--model-first" => a.model_first = Some(read(&k, &val()?)?),
            "--model-hold-ms" => a.model_hold_ms = read(&k, &val()?)?,
            "--model-live" => a.model_live = true,
            "--model-safe-forms" => a.model_safe_forms = names(&val()?),
            "--model-inlog" => a.model_inlog = Some(PathBuf::from(val()?)),
            "--model-replay" => a.model_replay = Some(PathBuf::from(val()?)),
            "--model-replay-to" => a.model_replay_to = Some(read(&k, &val()?)?),
            "--edit-live" => a.edit_live = true,
            "--edit-log" => a.edit_log = Some(PathBuf::from(val()?)),
            "--edits" => a.edits = Some(PathBuf::from(val()?)),
            "--explain" => a.explain = Some(PathBuf::from(val()?)),
            // Texts in the 0.21 form (`--compat 0.21`).
            "--compat" => runtime::set_compat(&val()?)?,
            "--lockstep" => a.lockstep = true,
            "--serve" => a.serve = true,
            "--serve-idle" => a.serve_idle = read(&k, &val()?)?,
            "--check" => a.check = true,
            "--forms" => a.forms = Some(PathBuf::from(val()?)),
            "--forms-map" => a.forms_map = Some(PathBuf::from(val()?)),
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if a.texts.as_os_str().is_empty() || a.params.as_os_str().is_empty() {
        return Err(format!("--texts and --params are required\n{USAGE}"));
    }
    if !a.check && a.port == 0 {
        return Err(format!("--port is required\n{USAGE}"));
    }
    if a.serve
        && (a.check
            || a.model.is_some()
            || a.edit_live
            || a.edits.is_some()
            || a.trace.is_some()
            || a.record.is_some()
            || a.explain.is_some())
    {
        return Err(format!(
            "--serve takes the trace and the record per session; it runs no --check, model link, edits or --explain\n{USAGE}"
        ));
    }
    if (a.forms.is_some() && !a.check) || (a.forms_map.is_some() && a.forms.is_none()) {
        return Err(format!(
            "--forms goes with --check, --forms-map with --forms\n{USAGE}"
        ));
    }
    if a.explain.is_some() && !a.lockstep {
        return Err(format!(
            "--explain answers in a replay: --lockstep is required\n{USAGE}"
        ));
    }
    if a.edit_live && a.model.is_none() {
        return Err(format!(
            "--edit-live takes the edits on the model link: --model is required\n{USAGE}"
        ));
    }
    if a.name.is_empty() {
        a.name = a
            .texts
            .file_name()
            .map_or("texts".into(), |n| n.to_string_lossy().into_owned());
    }
    Ok(a)
}

/// The host's own log (stdout).
struct Log {
    level: Level,
}

impl Log {
    fn at(&self, l: Level, text: &str) {
        if l <= self.level {
            let tag = match l {
                Level::Error => "error",
                Level::Warn => "warn",
                Level::Info => "info",
                Level::Debug => "debug",
            };
            println!("[{tag}] {text}");
        }
    }
}

/// One message to the trace writer thread: a line, a think's record with its input lines, or a flush barrier.
/// Everything the host traces goes through the one queue, so the lines keep their order however the threads run.
enum TraceMsg {
    Line(Value),
    Think {
        parts: Box<runtime::ThinkRec>,
        inputs: Vec<Value>,
        ms: f64,
        lag: Option<Value>,
    },
    Barrier(std::sync::mpsc::Sender<()>),
}

/// The trace file, written by a writer thread that builds each think's record from its parts and serializes it
/// there; the writer flushes after every line and before the host exits (its queue drained and joined on drop).
/// Without a file there is no thread and every call does nothing.
struct Trace {
    tx: Option<std::sync::mpsc::SyncSender<TraceMsg>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Trace {
    fn from_writer(w: Option<BufWriter<File>>) -> Trace {
        let Some(mut w) = w else {
            return Trace {
                tx: None,
                handle: None,
            };
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(64);
        let handle = std::thread::Builder::new()
            .name("trace-writer".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        TraceMsg::Line(v) => {
                            let _ = writeln!(w, "{v}");
                            let _ = w.flush();
                        }
                        TraceMsg::Think {
                            parts,
                            inputs,
                            ms,
                            lag,
                        } => {
                            let rec = runtime::assemble_think(*parts, Some(ms), lag);
                            let _ = writeln!(w, "{rec}");
                            for v in &inputs {
                                let _ = writeln!(w, "{v}");
                            }
                            let _ = w.flush();
                        }
                        TraceMsg::Barrier(ack) => {
                            let _ = w.flush();
                            let _ = ack.send(());
                        }
                    }
                }
                let _ = w.flush();
            })
            .expect("the trace writer thread");
        Trace {
            tx: Some(tx),
            handle: Some(handle),
        }
    }

    fn write(&mut self, v: &Value) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(TraceMsg::Line(v.clone()));
        }
    }

    /// One think's record group (its line and its input lines), in think order.
    fn write_think(
        &mut self,
        parts: Box<runtime::ThinkRec>,
        inputs: Vec<Value>,
        ms: f64,
        lag: Option<Value>,
    ) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(TraceMsg::Think {
                parts,
                inputs,
                ms,
                lag,
            });
        }
    }

    /// Every line queued so far written and flushed (the writer thread's barrier).
    fn flush(&mut self) {
        if let Some(tx) = &self.tx {
            let (ack_tx, ack_rx) = std::sync::mpsc::channel();
            if tx.send(TraceMsg::Barrier(ack_tx)).is_ok() {
                let _ = ack_rx.recv();
            }
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        // The queue drained and the file flushed before the host exits (game end, stop, error alike).
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The trace of `--trace` (without it, one that writes nothing).
fn open_trace(args: &Args) -> Result<Trace, String> {
    let file = match &args.trace {
        Some(p) => Some(BufWriter::new(
            File::create(p).map_err(|e| format!("{}: {e}", p.display()))?,
        )),
        None => None,
    };
    Ok(Trace::from_writer(file))
}

/// The record of `--record`: the bridge's lines; none where the file cannot be made.
fn open_record(args: &Args) -> Option<BufWriter<File>> {
    args.record
        .as_ref()
        .and_then(|p| File::create(p).ok().map(BufWriter::new))
}

/// What the host answers a state with: the think's `orders` line and the think. Once the bridge has said `game_over`
/// the host no longer thinks and answers with an empty order list (in lockstep the game still waits for the answer):
/// the game is decided, yet a test harness may let it run on for minutes, and in a won game the texts would keep
/// sending the fighters standing on the enemy's empty base there again, every think.
fn answer(
    rt: &mut Runtime,
    st: &protocol::State,
    over: bool,
) -> (String, Option<runtime::ThinkOut>) {
    if over {
        return (protocol::orders_line(st.seq, &[]), None);
    }
    let out = rt.think(st);
    (protocol::orders_line(st.seq, &out.orders), Some(out))
}

/// What the host answers a micro state with: the micro think's `orders` line, or after the game over an empty one.
fn answer_micro(rt: &mut Runtime, st: &protocol::State, over: bool) -> String {
    if over {
        return protocol::orders_line(st.seq, &[]);
    }
    let out = rt.micro_think(st);
    protocol::orders_line(st.seq, &out.orders)
}

/// Writes the micro ticks' sum since the last full think (a `micro` trace line) and its log line.
fn flush_micro(rt: &mut Runtime, trace: &mut Trace, out: &mut TcpStream, level: Level) {
    if let Some((v, line)) = rt.take_micro() {
        trace.write(&v);
        if level >= Level::Debug && v["orders"].as_array().is_some_and(|o| !o.is_empty()) {
            let _ = send(out, &protocol::log_line(&line));
        }
    }
}

/// The 95th percentile and the maximum of think times (ms, to the microsecond).
fn p95_max(ms: &[f64]) -> (f64, f64) {
    let mut sorted = ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p95 = sorted
        .get(sorted.len().saturating_sub(1) * 95 / 100)
        .copied()
        .unwrap_or(0.0);
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    (r(p95), r(sorted.last().copied().unwrap_or(0.0)))
}

/// (`--edits`) The recorded edits due at the place `(n, at)`: applied by the model link's editor where the link runs
/// (its values in force stay), else by the host's own; their trace lines written.
fn feed_edits(
    feed: &mut Option<edits::Feed>,
    editor: &mut Option<edits::Editor>,
    link: &mut Option<model::ModelLink>,
    rt: &mut Runtime,
    trace: &mut Trace,
    n: u64,
    at: &str,
) {
    let Some(f) = feed.as_mut() else { return };
    for e in f.due(n, at) {
        if let Some(l) = link.as_mut() {
            let v: Value = serde_json::from_str(&e.line).unwrap_or(Value::Null);
            let mut lines = Vec::new();
            l.apply_edit(rt, &v, &e.line, &e.at, &mut lines);
            for x in &lines {
                trace.write(x);
            }
        } else if let Some(ed) = editor.as_mut() {
            let place = edits::Place::of(rt, e.n, &e.at);
            let out = edits::apply_line(ed, rt, &e.line, &place, &Default::default());
            trace.write(&out.line);
        }
    }
}

fn send(stream: &mut TcpStream, line: &str) -> std::io::Result<()> {
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")
}

/// (the `prof` feature) The time profile since the last dump, one JSON line appended to the file the environment's
/// `TACL_BAR_PROF` names (none: nothing written): the frame, the thinks' and micro thinks' counts and milliseconds so
/// far, and each scope's calls, inclusive and self nanoseconds since the last dump (taclang::prof).
#[cfg(feature = "prof")]
fn prof_dump(rt: &Runtime, frame: i64, think_ms: &[f64], micro_ms: &[f64]) {
    let rows = taclang::prof::take();
    let Ok(path) = std::env::var("TACL_BAR_PROF") else {
        return;
    };
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|(c, n, s)| json!([c.to_string(), n, s.calls, s.incl, s.own]))
        .collect();
    let mut line = json!({"frame": frame, "thinks": think_ms.len(), "think_ms": think_ms.iter().sum::<f64>(),
                      "micro": micro_ms.len(), "micro_ms": micro_ms.iter().sum::<f64>(), "rows": rows});
    // the forms' frame sizes (slots), on every line (a reader takes the last)
    let mut slots = serde_json::Map::new();
    for (n, r) in &rt.program.rules {
        slots.insert(n.clone(), json!(r.slots()));
    }
    for (n, g) in &rt.program.goals {
        slots.insert(n.clone(), json!(g.slots()));
    }
    line["slots"] = Value::Object(slots);
    // the text queries the think cache does not keep, and why
    line["unkept"] = Value::Object(
        taclang::prof::unkept()
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect(),
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(feature = "memprof")]
#[global_allocator]
static PROF_ALLOC: taclang::memprof::Counting = taclang::memprof::Counting;

/// (the `memprof` feature) The live heap, its peak and the allocations to stderr; with `marks` the compile's marks too:
/// the phases' and the 40 largest forms' retained bytes (the live heap after a mark less the one before).
#[cfg(feature = "memprof")]
fn memprof_report(label: &str, marks: bool) {
    use taclang::memprof as mp;
    let mb = |n: usize| n as f64 / 1048576.0;
    eprintln!(
        "memprof {label}: live {:.1} MiB, peak {:.1} MiB, {} allocations",
        mb(mp::live()),
        mb(mp::peak()),
        mp::allocs()
    );
    if !marks {
        return;
    }
    let ms = mp::take_marks();
    let mut forms: Vec<(i64, String)> = Vec::new();
    let mut by_kind: std::collections::BTreeMap<String, (i64, usize)> = Default::default();
    let mut prev = 0usize;
    for (label, n) in &ms {
        let d = *n as i64 - prev as i64;
        if let Some(rest) = label.strip_prefix("form ") {
            let kind = rest.split(' ').next().unwrap_or("?").to_string();
            let e = by_kind.entry(kind).or_default();
            e.0 += d;
            e.1 += 1;
            forms.push((d, rest.to_string()));
        } else {
            eprintln!(
                "memprof   {label}: {:+.1} MiB (live {:.1} MiB)",
                d as f64 / 1048576.0,
                mb(*n)
            );
        }
        prev = *n;
    }
    for (k, (d, n)) in &by_kind {
        eprintln!(
            "memprof   the {n} {k} forms: {:.1} MiB",
            *d as f64 / 1048576.0
        );
    }
    forms.sort_by(|a, b| b.0.cmp(&a.0));
    for (d, name) in forms.iter().take(40) {
        eprintln!("memprof     {name}: {:.2} MiB", *d as f64 / 1048576.0);
    }
}

/// (`--counters`) The counter table that replaces the built-in one, read once; `None` without the argument.
fn read_counters(args: &Args) -> Result<Option<std::sync::Arc<counters::Counters>>, String> {
    let Some(p) = &args.counters else {
        return Ok(None);
    };
    std::fs::read_to_string(p)
        .map_err(|e| format!("{}: {e}", p.display()))
        .and_then(|t| counters::Counters::parse(&t, &p.display().to_string()))
        .map(|c| Some(std::sync::Arc::new(c)))
}

/// The runtime's settings from the arguments: the counter table, the decide threads, the decision-input log, the
/// traced values, the memories, the quiet thinks and the seed. `Err`: the message the host
/// stops with.
fn configure(
    rt: &mut Runtime,
    args: &Args,
    log: &Log,
    counters: Option<&std::sync::Arc<counters::Counters>>,
) -> Result<(), String> {
    if let Some(c) = counters {
        rt.world.counters = c.clone();
    }
    if let Some(n) = args.decide_threads {
        rt.decide_threads = n;
    }
    rt.record_parts = args.trace.is_some();
    // The decision-input log: the named goals and rules must exist (also under --check).
    if let Some(spec) = &args.log_inputs {
        runtime::LogInputs::parse(spec, args.log_inputs_max, args.log_inputs_depth)
            .and_then(|l| rt.set_log_inputs(l))?;
        log.at(
            Level::Info,
            &format!(
                "decision inputs logged for {spec} (at most {} reads a decision, {} levels deep)",
                args.log_inputs_max, args.log_inputs_depth
            ),
        );
    }
    // The traced values: an unknown or parameterized name warns at start, it does not refuse it.
    if let Some(spec) = &args.trace_values {
        let names = runtime::parse_trace_values(spec)?;
        let warnings = rt.set_trace_values(names);
        for w in &warnings {
            log.at(Level::Warn, w);
        }
        if warnings.is_empty() {
            log.at(
                Level::Info,
                &format!(
                    "values traced on every think's line for {}",
                    rt.trace_values
                        .as_ref()
                        .map_or("".to_string(), |n| n.join(", "))
                ),
            );
        }
    }
    rt.world.until_seen_gone = args.until_seen_gone;
    rt.world.unit_until_seen_gone = args.unit_until_seen_gone;
    rt.quiet = args.quiet_thinks;
    if let Some(s) = args.seed {
        rt.world.seed = s;
    }
    Ok(())
}

/// The log line of the texts loaded: the forms, loops, files, warnings, kinds and the counter table.
fn loaded_line(rt: &Runtime, hash: &str, files: usize, warnings: usize) -> String {
    let table = &rt.world.counters;
    let kinds = kinds::Kinds::builtin();
    format!(
        "{} forms in {} loops compiled from {} files (texts {hash}); {} warnings; {} kinds ({} units); counter table {} ({} roles, {} units, BAR {})",
        rt.form_names.len(),
        rt.loop_names.len(),
        files,
        warnings,
        kinds.names.len(),
        kinds.unit_kind.len(),
        table.source,
        table.roles.len(),
        table.units.len(),
        table.bar
    )
}

/// What the trace's header and the log say of the texts loaded.
struct About {
    hash: String,
    files: Vec<String>,
    warnings: Vec<String>,
    not_run: Vec<Value>,
}

impl About {
    fn of(l: &runtime::Loaded, params: &str) -> About {
        About {
            hash: edits::texts_hash(&l.sources, params),
            files: l.sources.iter().map(|s| s.path.clone()).collect(),
            warnings: l.warnings.clone(),
            not_run: l
                .program
                .not_executable
                .iter()
                .map(|(f, w)| json!([f, w]))
                .collect(),
        }
    }
}

/// The trace's header line as far as the arguments and the runtime make it (main adds the edits and the model link's
/// parts).
fn header_json(args: &Args, rt: &Runtime, about: &About) -> Value {
    let table = &rt.world.counters;
    let counters_rec = json!({"source": table.source, "bar": table.bar, "roles": table.roles.len(),
                              "units": table.units.len(), "cover": rt.world.counter_cover,
                              "towers": rt.world.counter_towers});
    let kinds = kinds::Kinds::builtin();
    let kinds_rec =
        json!({"bar": kinds.bar, "kinds": kinds.names.len(), "units": kinds.unit_kind.len()});
    let mut header = json!({
        "t": "header", "host": HOST, "player": args.name,
        "texts": args.texts.display().to_string(), "texts_hash": about.hash, "files": about.files,
        "params": args.params.display().to_string(), "lockstep": args.lockstep,
        "rules": rt.form_names, "loops": rt.tree_json(), "warnings": about.warnings, "not_run": about.not_run,
        "counters": counters_rec, "kinds": kinds_rec,
        "arbiter": "priority, then the loop tree's order (each loop's forms as written), then score; a unit one order a think, a place one build",
    });
    // The enum table: each value's name to its code (`taclang::binding::enum_code`), so that a number in the trace
    // (micro_note's state, an order's enum argument) can be read by its name.
    header["enums"] = Value::Object(
        rt.program
            .enums
            .iter()
            .filter_map(|n| rt.program.enum_code(n).map(|c| (n.clone(), json!(c))))
            .collect(),
    );
    if let Some(l) = &rt.log_inputs {
        header["log_inputs"] = l.to_json();
    }
    if let Some(n) = &rt.trace_values {
        header["trace_values"] = json!(n);
    }
    if args.until_seen_gone {
        header["building_memory"] = json!("until_seen_gone");
    }
    if args.unit_until_seen_gone {
        header["unit_memory"] = json!("until_seen_gone");
    }
    if !args.widgets_off.is_empty() {
        header["widgets_off"] = json!(args.widgets_off);
    }
    if args.quiet_thinks > 0 {
        header["quiet_thinks"] = json!(args.quiet_thinks);
    }
    // The draws' seed (a replay passes it again with `--seed`).
    header["seed"] = json!(rt.world.seed);
    header
}

/// An error the host cannot go on with: logged, and the program ends.
fn stop(log: &Log, why: &str) -> ! {
    log.at(Level::Error, why);
    std::process::exit(1)
}

/// What a `--serve` host keeps between its sessions: the texts as loaded (the binding first) and read (the version's
/// own), the parameters' text, the program compiled with them (lent to each session that plays them, and taken back
/// after it), the checker's warnings, the forms' order and the counter table.
struct Served {
    base: Args,
    sources: Vec<taclang::Source>,
    own_texts: Vec<taclang::Source>,
    params_text: String,
    owners: bool,
    program: Option<taclang::Program>,
    warnings: Vec<String>,
    order: Vec<String>,
    parsed: std::sync::Arc<Vec<taclang::Parsed>>,
    facts: Vec<String>,
    counters: Option<std::sync::Arc<counters::Counters>>,
}

impl Served {
    /// A `--serve` host's state from its arguments, its texts as loaded and its parameters' text.
    fn new(base: Args, loaded: runtime::Loaded, params_text: String) -> Result<Served, String> {
        let counters = read_counters(&base)?;
        let own_texts = runtime::read_texts(&base.texts)?;
        Ok(Served {
            owners: runtime::owners_on(&loaded.program.params),
            sources: loaded.sources,
            own_texts,
            params_text,
            program: Some(loaded.program),
            warnings: loaded.warnings,
            order: loaded.order,
            parsed: loaded.parsed,
            facts: loaded.facts,
            counters,
            base,
        })
    }
}

/// The persistent test host (`--serve`): the texts are loaded and compiled once; each connection is one session, as one
/// host process per case would be. Its first line is `{"t": "session", "args": [...]}`, the session's own arguments
/// (`SESSION_ARGS`: the trace, the quiet thinks, the seed, the traced values and inputs, its parameters file, its
/// name). Every session gets a fresh runtime (`Runtime::new` from the program), so nothing carries from one session to
/// the next: the world, the marks, the loops, the claims and the draws start as in a new process. A session whose
/// parameters differ from the host's compiles the same texts with them (`compile_with`; a different `host.owners` loads
/// them anew). The rest of the connection is the bridge's stream, answered as a game's (`play`); at its end the trace
/// is closed before the connection, so the trace is whole when the session's reader sees the end. `--serve-idle S`
/// (600; 0: never): the host exits after S seconds without a session, so no host outlives the tests that started it.
fn serve(base: Args, log: Log, loaded: runtime::Loaded, params_text: String) {
    let port = base.port;
    let idle_s = base.serve_idle;
    let forms = loaded.order.len();
    let mut s = Served::new(base, loaded, params_text).unwrap_or_else(|e| stop(&log, &e));
    let listener = TcpListener::bind(("127.0.0.1", port))
        .unwrap_or_else(|e| stop(&log, &format!("cannot listen on 127.0.0.1:{port}: {e}")));
    log.at(
        Level::Info,
        &format!(
            "serving sessions on 127.0.0.1:{port} ({forms} forms; exits after {idle_s} s without one)"
        ),
    );
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let last = std::sync::Arc::new(std::sync::Mutex::new(Instant::now()));
    if idle_s > 0 {
        let (b, l) = (busy.clone(), last.clone());
        let idle = std::time::Duration::from_secs(idle_s);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let quiet = l.lock().map(|t| t.elapsed() > idle).unwrap_or(false);
            if quiet && !b.load(std::sync::atomic::Ordering::SeqCst) {
                std::process::exit(0);
            }
        });
    }
    for conn in listener.incoming() {
        let stream = match conn {
            Ok(c) => c,
            Err(e) => {
                log.at(Level::Warn, &format!("accept: {e}"));
                continue;
            }
        };
        busy.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Err(e) = serve_session(&mut s, stream) {
            log.at(Level::Error, &format!("session refused: {e}"));
        }
        if let Ok(mut t) = last.lock() {
            *t = Instant::now();
        }
        busy.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A refused session: a log line naming why, the end of the host's side, and what the session still sends read and
/// dropped (at most 5 s without a line), so the line reaches it (a connection closed with unread input is reset).
/// Returns `why`.
fn refuse(out: &mut TcpStream, reader: &mut BufReader<TcpStream>, why: String) -> String {
    let _ = send(out, &protocol::log_line(&format!("session refused: {why}")));
    let _ = out.shutdown(std::net::Shutdown::Write);
    let _ = out.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut sink = String::new();
    while matches!(reader.read_line(&mut sink), Ok(n) if n > 0) {
        sink.clear();
    }
    why
}

/// A session made ready: its arguments, its runtime, its trace and its record.
struct Session {
    args: Args,
    log: Log,
    rt: Runtime,
    trace: Trace,
    record: Option<BufWriter<File>>,
    /// It plays the host's own program (lent to it, taken back after it).
    own: bool,
}

/// The session whose first line `reader` gives next, up to its trace's header line. `Err`: why it is refused.
fn open_session(s: &mut Served, reader: &mut BufReader<TcpStream>) -> Result<Session, String> {
    let mut first = String::new();
    reader
        .read_line(&mut first)
        .map_err(|e| format!("the session line: {e}"))?;
    let v: Value =
        serde_json::from_str(first.trim()).map_err(|e| format!("the session line: {e}"))?;
    if v["t"] != "session" {
        return Err("the first line must be {\"t\": \"session\", \"args\": [...]}".into());
    }
    let list: Vec<String> = v["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let args = parse_args_from(list, Some(&s.base))?;
    let log = Log { level: args.level };
    // The session's program: the host's own (its parameters), or the same texts with the session's parameters.
    let params_text = if args.params == s.base.params {
        s.params_text.clone()
    } else {
        std::fs::read_to_string(&args.params)
            .map_err(|e| format!("{}: {e}", args.params.display()))?
    };
    let own = params_text == s.params_text;
    if own && s.program.is_none() {
        // the host's program was not taken back (a session that failed after taking it): compiled again
        let again = runtime::load_sources(s.own_texts.clone(), &s.params_text);
        s.program = Some(again.map_err(|e| e.join("; "))?.program);
    }
    let loaded = if own {
        runtime::Loaded {
            sources: s.sources.clone(),
            program: s.program.take().expect("the host's program"),
            warnings: s.warnings.clone(),
            order: s.order.clone(),
            parsed: s.parsed.clone(),
            facts: s.facts.clone(),
        }
    } else {
        let compiled = runtime::read_params(&params_text)
            .map_err(|e| vec![e])
            .and_then(|p| {
                if runtime::owners_on(&p) == s.owners {
                    runtime::compile_with(&s.sources, &p).map(|program| runtime::Loaded {
                        sources: s.sources.clone(),
                        program,
                        warnings: s.warnings.clone(),
                        order: s.order.clone(),
                        parsed: s.parsed.clone(),
                        facts: s.facts.clone(),
                    })
                } else {
                    runtime::load_sources(s.own_texts.clone(), &params_text)
                }
            });
        compiled.map_err(|e| {
            for x in &e {
                log.at(Level::Error, x);
            }
            format!("{} errors: the texts are refused", e.len())
        })?
    };
    let about = About::of(&loaded, &params_text);
    let mut rt = Runtime::new(loaded)?;
    configure(&mut rt, &args, &log, s.counters.as_ref())?;
    let mut trace = open_trace(&args)?;
    let record = open_record(&args);
    trace.write(&header_json(&args, &rt, &about));
    Ok(Session {
        args,
        log,
        rt,
        trace,
        record,
        own,
    })
}

/// One session of a `--serve` host (`serve`). `Err`: refused before its stream was played (the connection is closed
/// with a log line naming why).
fn serve_session(s: &mut Served, stream: TcpStream) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let mut out = stream.try_clone().map_err(|e| format!("socket: {e}"))?;
    let mut reader = BufReader::new(stream);
    let ready = open_session(s, &mut reader).and_then(|session| {
        let play_out = out.try_clone().map_err(|e| format!("socket: {e}"))?;
        Ok((session, play_out))
    });
    let (mut session, play_out) = match ready {
        Ok(r) => r,
        Err(why) => return Err(refuse(&mut out, &mut reader, why)),
    };
    play(
        &session.args,
        &session.log,
        &mut session.rt,
        reader,
        play_out,
        &mut session.trace,
        &mut session.record,
        &mut None,
        &mut None,
        &mut None,
    );
    // the trace and the record whole before the session's reader sees the end
    drop(session.trace);
    drop(session.record);
    if session.own {
        s.program = Some(session.rt.into_program());
    }
    let _ = out.shutdown(std::net::Shutdown::Both);
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let log = Log { level: args.level };
    let params_text = std::fs::read_to_string(&args.params)
        .unwrap_or_else(|e| stop(&log, &format!("{}: {e}", args.params.display())));
    let loaded = runtime::load(&args.texts, &args.params).unwrap_or_else(|errors| {
        for e in &errors {
            log.at(Level::Error, e);
        }
        stop(
            &log,
            &format!("{} errors: the texts are refused", errors.len()),
        )
    });
    for w in &loaded.warnings {
        log.at(Level::Warn, w);
    }
    for (form, why) in &loaded.program.not_executable {
        log.at(Level::Warn, &format!("{form} does not run: {why}"));
    }
    // The persistent test host: the texts loaded once, one session per connection.
    if args.serve {
        serve(args, log, loaded, params_text);
        return;
    }
    // The model link recompiles these with its values (kept only where it is on).
    let model_sources = args.model.as_ref().map(|_| loaded.sources.clone());
    // `--explain` compiles these again, once the runtime is configured.
    let explain_sources = args.explain.as_ref().map(|_| loaded.sources.clone());
    if let Some(out) = &args.forms {
        let written = match &args.forms_map {
            Some(m) => read_forms_map(m).map_err(|e| format!("--forms-map {}: {e}", m.display())),
            None => Ok(Default::default()),
        }
        .and_then(|map| {
            let text = taclang::dump::forms_text(&taclang::parse_all(&loaded.sources), &map);
            std::fs::write(out, text).map_err(|e| format!("--forms {}: {e}", out.display()))
        });
        written.unwrap_or_else(|e| stop(&log, &e));
    }
    let about = About::of(&loaded, &params_text);
    // The editor of live edits: on the model link (`--edit-live`), or for a replay of a game's edits (`--edits`).
    let mut editor: Option<edits::Editor> = None;
    if args.edit_live || args.edits.is_some() {
        let own = runtime::read_texts(&args.texts)
            .unwrap_or_else(|e| stop(&log, &format!("--edit-live / --edits: {e}")));
        editor = Some(edits::Editor::new(
            own,
            params_text.clone(),
            loaded.sources.clone(),
            &loaded.warnings,
        ));
    }
    let feed: Option<edits::Feed> = args.edits.as_ref().map(|p| {
        std::fs::read_to_string(p)
            .map_err(|e| e.to_string())
            .and_then(|t| edits::Feed::read(&t))
            .unwrap_or_else(|e| stop(&log, &format!("--edits {}: {e}", p.display())))
    });
    let mut feed = feed;
    let mut rt = Runtime::new(loaded).unwrap_or_else(|e| stop(&log, &e));
    #[cfg(feature = "memprof")]
    memprof_report("loaded (texts compiled, the runtime made)", true);
    let counters_table = read_counters(&args).unwrap_or_else(|e| stop(&log, &e));
    configure(&mut rt, &args, &log, counters_table.as_ref()).unwrap_or_else(|e| stop(&log, &e));
    if let (Some(p), Some(sources)) = (&args.explain, &explain_sources) {
        let n = std::fs::read_to_string(p)
            .map_err(|e| e.to_string())
            .and_then(|t| rt.set_explain(sources, &t))
            .unwrap_or_else(|e| stop(&log, &format!("--explain {}: {e}", p.display())));
        log.at(Level::Info, &format!("--explain: {n} questions"));
    }
    log.at(
        Level::Info,
        &loaded_line(&rt, &about.hash, about.files.len(), about.warnings.len()),
    );
    if args.check {
        println!(
            "{}",
            serde_json::to_string_pretty(&rt.tree_json()).unwrap_or_default()
        );
        // the arbiter's order between equal priorities, a line per loop
        if !rt.order_listing.is_empty() {
            println!("[order] the arbiter's order between equal priorities: the loop tree depth-first over the spawn lists, each loop's forms as it writes them (`runs` as written, then `in`), reactions with the root or their `in` loop");
            for line in &rt.order_listing {
                println!("[order] {line}");
            }
        }
        return;
    }

    let mut trace = open_trace(&args).unwrap_or_else(|e| stop(&log, &e));
    let mut record = open_record(&args);
    let mut header = header_json(&args, &rt, &about);
    if let (Some(ed), Some(p)) = (editor.as_mut(), &args.edit_log) {
        let f = File::create(p)
            .unwrap_or_else(|e| stop(&log, &format!("--edit-log {}: {e}", p.display())));
        ed.set_log(Box::new(f));
    }
    if editor.is_some() {
        header["edit"] = json!({"live": args.edit_live,
                                "log": args.edit_log.as_ref().map(|p| p.display().to_string()),
                                "replay": args.edits.as_ref().map(|p| json!({"file": p.display().to_string(),
                                    "lines": feed.as_ref().map_or(0, |f| f.entries.len())}))});
    }
    // The model link: connected before the bridge's port is bound, so a runner that starts the host knows the link
    // stands before the game does.
    let mut link: Option<model::ModelLink> = None;
    if let (Some(addr), Some(sources)) = (&args.model, model_sources) {
        let cfg = model::Config {
            addr: addr.clone(),
            every_s: args.model_every,
            first_s: args.model_first.unwrap_or(args.model_every),
            hold_ms: args.model_hold_ms,
            token: std::env::var("TACLANG_MODEL_TOKEN").unwrap_or_default(),
            live: args.model_live,
            safe_forms: args.model_safe_forms.clone(),
        };
        if args.model_live {
            rt.model_safe = args.model_safe_forms.clone();
        }
        match model::ModelLink::connect(cfg, sources, &rt, &args.name, &about.hash, editor.take()) {
            Ok(l) => {
                log.at(
                    Level::Info,
                    &format!(
                        "model link to {addr}: a turn every {} game seconds from {}, held at most {} ms ({} parameters, {} fixed)",
                        l.cfg.every_s,
                        l.cfg.first_s,
                        l.cfg.hold_ms,
                        l.base.len(),
                        l.fixed.len()
                    ),
                );
                header["model"] = l.header();
                let mut l = l;
                // the runner lines' record and a recorded game's replay
                if let Some(p) = &args.model_inlog {
                    let f = File::create(p).unwrap_or_else(|e| {
                        stop(&log, &format!("--model-inlog {}: {e}", p.display()))
                    });
                    l.set_inlog(Box::new(f));
                    header["model"]["inlog"] = json!(p.display().to_string());
                }
                if let Some(p) = &args.model_replay {
                    let entries = std::fs::read_to_string(p)
                        .map_err(|e| e.to_string())
                        .and_then(|t| model::read_inlog(&t));
                    // a recorded game's edits come either with its runner lines or from --edits, never both (they would
                    // be applied twice)
                    let has_edits = |es: &Vec<model::InEntry>| {
                        es.iter().any(|e| {
                            serde_json::from_str::<Value>(&e.line)
                                .is_ok_and(|v| v["type"] == "edit" || v["type"] == "undo")
                        })
                    };
                    let entries = match entries {
                        Ok(es)
                            if feed.as_ref().is_some_and(|f| !f.entries.is_empty())
                                && has_edits(&es) =>
                        {
                            Err("the recorded runner lines hold edits and --edits gives them again: pass one of \
                                 the two"
                                .to_string())
                        }
                        other => other,
                    };
                    let entries = entries.unwrap_or_else(|e| {
                        stop(&log, &format!("--model-replay {}: {e}", p.display()))
                    });
                    log.at(
                        Level::Info,
                        &format!(
                            "model replay: {} recorded runner lines from {}, the live runner from frame {}",
                            entries.len(),
                            p.display(),
                            args.model_replay_to.map_or("(never: the recorded game again)".to_string(), |f| f.to_string())
                        ),
                    );
                    header["model"]["replay"] = json!({"file": p.display().to_string(), "lines": entries.len(),
                                                       "to_frame": args.model_replay_to});
                    l.start_replay(entries, args.model_replay_to);
                }
                link = Some(l);
            }
            Err(e) => stop(&log, &e),
        }
    }
    trace.write(&header);
    // With the model link the think's built line goes to the runner, so the runtime builds it here; the writer thread
    // still writes the trace (in order, flushed at the end).
    if link.is_some() {
        rt.record_parts = false;
    }

    let listener = TcpListener::bind(("127.0.0.1", args.port)).unwrap_or_else(|e| {
        trace.flush();
        stop(
            &log,
            &format!("cannot listen on 127.0.0.1:{}: {e}", args.port),
        )
    });
    log.at(
        Level::Info,
        &format!("listening on 127.0.0.1:{}", args.port),
    );
    let (stream, peer) = listener.accept().unwrap_or_else(|e| {
        trace.flush();
        stop(&log, &format!("accept: {e}"))
    });
    drop(listener);
    let _ = stream.set_nodelay(true);
    log.at(Level::Info, &format!("bridge connected from {peer}"));
    let out = stream.try_clone().unwrap_or_else(|e| {
        trace.flush();
        stop(&log, &format!("socket: {e}"))
    });
    let reader = BufReader::new(stream);
    play(
        &args,
        &log,
        &mut rt,
        reader,
        out,
        &mut trace,
        &mut record,
        &mut link,
        &mut editor,
        &mut feed,
    );
}

/// The bridge's lines: read on the game's thread, or by a thread of their own.
enum Lines {
    Here(std::io::Lines<BufReader<TcpStream>>),
    /// The live model link's, so that the runner's messages are answered while no state comes (the game stands still
    /// in the engine's pause while the model decides).
    Thread(std::sync::mpsc::Receiver<Option<std::io::Result<String>>>),
}

impl Lines {
    fn open(reader: BufReader<TcpStream>, live: bool) -> Lines {
        if !live {
            return Lines::Here(reader.lines());
        }
        let (tx, rx) = std::sync::mpsc::channel::<Option<std::io::Result<String>>>();
        std::thread::spawn(move || {
            for line in reader.lines() {
                let stop = line.is_err();
                if tx.send(Some(line)).is_err() || stop {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        Lines::Thread(rx)
    }
}

/// What one game's loop keeps. A method that answers `false` ends the loop.
struct Game<'a> {
    args: &'a Args,
    log: &'a Log,
    rt: &'a mut Runtime,
    out: TcpStream,
    trace: &'a mut Trace,
    record: &'a mut Option<BufWriter<File>>,
    link: &'a mut Option<model::ModelLink>,
    editor: &'a mut Option<edits::Editor>,
    feed: &'a mut Option<edits::Feed>,
    /// The bridge lines received (the model link counts them too, as its `bridge_n`): an edit's place.
    main_n: u64,
    /// The last think's state and game second.
    last_seq: i64,
    last_now: i64,
    ended: bool,
    over: bool,
    after_over: u64,
    last_frame: i64,
    think_ms: Vec<f64>,
    micro_ms: Vec<f64>,
    /// The order lags the bridge measured since the last think, and over the game.
    lag_since: protocol::Lag,
    lag_game: protocol::Lag,
}

impl Game<'_> {
    /// `line` to the bridge; `false`: the link no longer takes it.
    fn send(&mut self, line: &str) -> bool {
        let sent = send(&mut self.out, line);
        if let Err(e) = &sent {
            self.log.at(Level::Warn, &format!("send: {e}"));
        }
        sent.is_ok()
    }

    /// The bridge's next line with text; `None`: the loop ends.
    fn next_line(&mut self, lines: &mut Lines) -> Option<String> {
        loop {
            let next = match lines {
                Lines::Here(it) => it.next(),
                Lines::Thread(rx) => match rx.recv_timeout(std::time::Duration::from_millis(40)) {
                    Ok(Some(l)) => Some(l),
                    Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if !self.idle() {
                            return None;
                        }
                        continue;
                    }
                },
            };
            let line = match next? {
                Ok(l) => l,
                Err(e) => {
                    self.log.at(Level::Warn, &format!("link: {e}"));
                    return None;
                }
            };
            if !line.trim().is_empty() {
                return Some(line);
            }
        }
    }

    /// No state came: the runner's messages, and the model's orders sent at once (the bridge gives them as the game
    /// goes on).
    fn idle(&mut self) -> bool {
        let Some(l) = self.link.as_mut().filter(|_| !self.over) else {
            return true;
        };
        for v in l.poll(self.rt, self.last_now) {
            self.trace.write(&v);
        }
        // in lockstep the orders wait for the next state's answer: the frame they land at is then the game's, not the
        // wall clock's
        if l.lockstep {
            return true;
        }
        let extra = l.take_out_noted(self.rt);
        if extra.is_empty() {
            return true;
        }
        self.trace.write(
            &json!({"t": "model", "ev": "orders", "now": self.last_now, "at": "idle",
                                 "orders": extra.iter().map(|o| o.to_json()).collect::<Vec<_>>()}),
        );
        self.send(&protocol::orders_line(self.last_seq, &extra))
    }

    /// (`--edits`) A recorded game's edits due at the place `at` of the line `main_n`.
    fn edits_at(&mut self, at: &str) {
        if !self.over {
            feed_edits(
                self.feed,
                self.editor,
                self.link,
                self.rt,
                self.trace,
                self.main_n,
                at,
            );
        }
    }

    /// A line received: what a replay feeds before it, the line counted and recorded.
    fn received(&mut self, line: &str) {
        // --edits: a recorded game's edits of the wait before this bridge line
        self.edits_at("idle");
        self.main_n += 1;
        // a replay's runner lines of the wait before this bridge line, then the line counted
        if let Some(l) = self.link.as_mut() {
            if !self.over {
                for v in l.replay_idle(self.rt, self.last_now) {
                    self.trace.write(&v);
                }
            }
            l.bridge_n += 1;
        }
        if let Some(r) = self.record {
            let _ = writeln!(r, "{line}");
            // live: the runner's story reads the recording as it grows
            if self.link.as_ref().is_some_and(|l| l.cfg.live) {
                let _ = r.flush();
            }
        }
    }

    /// The `hello`: the world made, and what the host asks of the bridge.
    fn hello(&mut self, h: &protocol::Hello) {
        self.log.at(
            Level::Info,
            &format!(
                "hello: {} on {} ({} x {}), team {}, {} start positions, lockstep {}",
                h.bridge,
                h.map,
                h.map_size.0,
                h.map_size.1,
                h.team,
                h.start_positions.len(),
                h.lockstep
            ),
        );
        if h.lockstep != self.args.lockstep {
            self.log.at(
                Level::Warn,
                &format!(
                    "the bridge's lockstep is {}, the host was started with {}",
                    h.lockstep, self.args.lockstep
                ),
            );
        }
        self.rt.world.hello(h);
        if let Some(l) = self.link.as_mut() {
            l.lockstep = h.lockstep;
        }
        self.trace.write(&json!({"t": "hello", "frame": h.frame, "team": h.team, "map": h.map, "bridge": h.bridge,
                            "engine": h.engine, "game": h.game, "lockstep": h.lockstep,
                            "start_positions": h.start_positions.len(), "state_every": h.state_every}));
        let _ = send(
            &mut self.out,
            &protocol::log_line(&format!(
                "{HOST} ready: {} ({} forms)",
                self.args.name,
                self.rt.form_names.len()
            )),
        );
        // Micro loops, features, widgets off: what the host asks of the bridge.
        if let Some((every, reach)) = self.rt.micro_config() {
            self.log.at(
                Level::Info,
                &format!("micro loops: asking the bridge for a micro state every {every} frames (reach {reach} elmos)"),
            );
            if !self.rt.world.micro_defs.is_empty() {
                let defs: Vec<&str> = self
                    .rt
                    .world
                    .micro_defs
                    .iter()
                    .map(|s| s.as_str())
                    .collect();
                self.log.at(
                    Level::Info,
                    &format!(
                        "micro loops: every one of our {} and our repairers in the micro states",
                        defs.join(", ")
                    ),
                );
            }
        } else if let Some((every, min_metal)) = self.rt.features {
            self.log.at(
                Level::Info,
                &format!("asking the bridge for the features every {every} states (at least {min_metal} metal)"),
            );
        }
        if let Some(fields) = config_fields(self.rt, &self.args.widgets_off) {
            let mut line = fields.clone();
            line.insert("t".into(), json!("config"));
            self.trace.write(&serde_json::Value::Object(line));
            let _ = send(&mut self.out, &protocol::config_line(fields));
        }
        if self.rt.kills_gone {
            self.log.at(
                Level::Info,
                "asking the bridge for our kills out of sight as gone (host.kills_gone)",
            );
        }
        // The map's terrain, once: the bridge answers at the end of the frame.
        if self.rt.terrain_cell > 0 {
            self.log.at(
                Level::Info,
                &format!(
                    "asking the bridge for the terrain in cells of {} elmos",
                    self.rt.terrain_cell
                ),
            );
            self.trace
                .write(&json!({"t": "terrain_ask", "cell": self.rt.terrain_cell}));
            let _ = send(
                &mut self.out,
                &protocol::terrain_ask_line(self.rt.terrain_cell),
            );
        }
        if !self.args.widgets_off.is_empty() {
            self.log.at(
                Level::Info,
                &format!(
                    "asking the bridge to turn off these widgets too: {}",
                    self.args.widgets_off.join(", ")
                ),
            );
        }
    }

    /// A micro state answered.
    fn micro(&mut self, st: &protocol::State) -> bool {
        if let Some(g) = &st.lag {
            self.lag_since.add(g);
        }
        let t0 = Instant::now();
        let line = answer_micro(self.rt, st, self.over);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if !self.over {
            self.rt.micro_sum.ms.push(ms);
            self.micro_ms.push(ms);
        }
        self.send(&line)
    }

    /// The runner's messages since the last decision point and the edits, before the think on the state of `frame`.
    fn before_think(&mut self, frame: i64) {
        // The runner's messages since the last decision point, and the values whose time is up.
        if let Some(l) = self.link.as_mut().filter(|_| !self.over) {
            let now = frame / self.rt.world.fps.max(1);
            // the switch: from this state's think on the live runner leads
            if l.replay_due(frame) {
                let v = l.end_replay(frame, now);
                self.log.at(
                    Level::Info,
                    &format!(
                        "model replay: the switch at frame {} ({} recorded lines fed)",
                        frame, v["replayed"]
                    ),
                );
                self.trace.write(&v);
            }
            for v in l.before_think(self.rt, now) {
                self.trace.write(&v);
            }
        }
        // --edits: a recorded game's edits before this think
        self.edits_at("think");
    }

    /// A decision point: the turn goes to the runner and this think's orders wait for its `done` (in lockstep the game
    /// stands still meanwhile). Values it sets apply from the next think. The model's group orders join the think's
    /// answer `orders`.
    fn decision_point(
        &mut self,
        seq: i64,
        rec: &Value,
        res: &runtime::ThinkOut,
        orders: &mut String,
    ) {
        let Some(l) = self.link.as_mut() else { return };
        let now = self.rt.world.now;
        for v in l.after_think(self.rt, rec, now) {
            self.trace.write(&v);
        }
        let extra = l.take_out_noted(self.rt);
        if !extra.is_empty() {
            self.trace.write(&json!({"t": "model", "ev": "orders", "now": now, "at": "think",
                                     "orders": extra.iter().map(|o| o.to_json()).collect::<Vec<_>>()}));
            let mut all = res.orders.clone();
            all.extend(extra);
            *orders = protocol::orders_line(seq, &all);
        }
    }

    /// A `state`: the think, its lines and its orders.
    fn state(&mut self, st: &protocol::State) -> bool {
        flush_micro(self.rt, self.trace, &mut self.out, self.args.level);
        if let Some(g) = &st.lag {
            self.lag_since.add(g);
        }
        self.before_think(st.frame);
        // with the early send and the record's parts, the traced values are read after the orders went out (below):
        // the engine waits for the orders only
        self.rt.values_after_send = self.link.is_none() && self.rt.record_parts;
        let t0 = Instant::now();
        let (mut orders, res) = answer(self.rt, st, self.over);
        let Some(mut res) = res else {
            self.after_over += 1;
            return self.send(&orders);
        };
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.think_ms.push(ms);
        #[cfg(feature = "prof")]
        if st.frame / 1800 != self.last_frame / 1800 {
            prof_dump(self.rt, self.last_frame, &self.think_ms, &self.micro_ms);
        }
        #[cfg(feature = "memprof")]
        if st.frame / 1800 != self.last_frame / 1800 {
            memprof_report(&format!("game {} s", st.frame / 30), false);
        }
        self.last_frame = st.frame;
        let ms_r = (ms * 1000.0).round() / 1000.0;
        let mut lag = None;
        if self.lag_since.n > 0 {
            lag = Some(self.lag_since.to_json());
            self.lag_game.add(&self.lag_since);
            self.lag_since = protocol::Lag::default();
        }
        // The think's record: its parts to the writer thread where the runtime handed them over, else the built line
        // (`rec`, which the model link reads).
        let mut rec = std::mem::take(&mut res.record);
        if res.parts.is_none() {
            rec["ms"] = json!(ms_r);
            if let Some(l) = &lag {
                rec["lag"] = l.clone();
            }
        }
        // In lockstep the orders go out before this think's record is written: the engine waits for the orders, not
        // for the trace. With a model link the orders wait for its decision point.
        let early = self.link.is_none();
        if !early {
            write_think(self.trace, &mut res, &rec, ms_r, lag.take());
        }
        self.decision_point(st.seq, &rec, &res, &mut orders);
        self.last_seq = st.seq;
        self.last_now = self.rt.world.now;
        if self.args.level >= Level::Debug {
            for l in &res.logs {
                let _ = send(&mut self.out, &protocol::log_line(l));
                self.log.at(Level::Debug, l);
            }
        }
        if !self.send(&orders) {
            return false;
        }
        if early {
            if let Some(parts) = res.parts.as_mut() {
                // the traced values the think left for after the send
                if let Some(v) = self.rt.later_values() {
                    parts.values = Some(v);
                }
            }
            write_think(self.trace, &mut res, &rec, ms_r, lag);
        }
        if st.seq == 1 || st.seq % 300 == 0 {
            self.log.at(
            Level::Info,
            &format!(
                "frame {}: {} units, metal {:.0}/{:.0} +{:.1}, energy {:.0}/{:.0} +{:.1}, {} orders so far",
                st.frame,
                self.rt.world.units.len(),
                self.rt.world.metal.current,
                self.rt.world.metal.storage,
                self.rt.world.metal.income,
                self.rt.world.energy.current,
                self.rt.world.energy.storage,
                self.rt.world.energy.income,
                self.rt.orders_sent
            ),
        );
        }
        true
    }

    /// The map's terrain.
    fn terrain(&mut self, t: protocol::TerrainMsg) {
        let t0 = Instant::now();
        let (frame, cell, nx, nz, classes, bridge_ms) =
            (t.frame, t.cell, t.nx, t.nz, t.classes.len(), t.ms);
        let blocks = !t.block.is_empty();
        match self.rt.world.terrain.set(t) {
            Ok(()) => {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                self.log.at(
                    Level::Info,
                    &format!(
                        "terrain at frame {frame}: {nx} x {nz} cells of {cell} elmos, {classes} movement classes (the bridge {bridge_ms:.0} ms)"
                    ),
                );
                self.trace.write(&json!({"t": "terrain", "frame": frame, "cell": cell, "nx": nx, "nz": nz,
                                    "classes": classes, "blocking_types": blocks,
                                    "bridge_ms": bridge_ms, "host_ms": (ms * 1000.0).round() / 1000.0}));
            }
            Err(e) => {
                self.log.at(Level::Warn, &e);
                self.trace
                    .write(&json!({"t": "terrain", "frame": frame, "refused": e}));
            }
        }
    }

    /// The link closed: the trace's end and stats lines.
    fn finish(&mut self) {
        if let Some((v, _)) = self.rt.take_micro() {
            self.trace.write(&v);
        }
        #[cfg(feature = "prof")]
        prof_dump(self.rt, self.last_frame, &self.think_ms, &self.micro_ms);
        if !self.ended {
            self.trace.write(&json!({"t": "end", "frame": self.last_frame, "reason": "link_closed", "won": Value::Null, "winners": Value::Null}));
        }
        let (p95, max) = p95_max(&self.think_ms);
        let mut stats = json!({"t": "stats", "thinks": self.rt.thinks, "orders": self.rt.orders_sent, "faults": self.rt.faults,
                        "states_after_game_over": self.after_over,
                        "think_ms_p95": p95, "think_ms_max": max});
        if self.lag_game.n > 0 {
            stats["order_lag"] = self.lag_game.to_json();
        }
        // The seconds each resource was unspent over the game.
        if let Some(f) = self.rt.floats_json() {
            stats["unspent"] = f;
        }
        // The owner table's counts.
        if self.rt.world.owners.on {
            stats["owners"] = self.rt.world.owners.stats_json();
        }
        // The handoff lines of the game by kind.
        if self.rt.handover_on {
            stats["handoffs"] = self.rt.insts.stats_json();
        }
        if let Some(l) = self.link.as_mut() {
            if l.attached {
                l.bye(self.last_frame, "link_closed", Value::Null);
            }
            stats["model"] = l.stats();
            if l.cfg.live {
                stats["model"]["texts_orders_refused"] = json!(self.rt.model_refused);
            }
        }
        // the live edits' counts and the texts hash at the end
        if let Some(ed) = self
            .editor
            .as_ref()
            .or_else(|| self.link.as_ref().and_then(|l| l.editor.as_ref()))
        {
            stats["edits"] = ed.stats();
            if let Some(f) = &self.feed {
                stats["edits"]["replayed"] = json!(f.fed);
                stats["edits"]["replay_left"] = json!(f.entries.len());
            }
        }
        if self.rt.micro_frames.is_some() {
            let (mp95, mmax) = p95_max(&self.micro_ms);
            stats["micro_ticks"] = json!(self.rt.micro_ticks);
            stats["micro_orders"] = json!(self.rt.micro_orders);
            stats["micro_ms_p95"] = json!(mp95);
            stats["micro_ms_max"] = json!(mmax);
        }
        self.trace.write(&stats);
        self.log.at(
        Level::Info,
        &format!(
            "link closed: {} thinks, {} micro thinks, {} orders ({} micro), {} faults, {} states after the game over answered without a think",
            self.rt.thinks, self.rt.micro_ticks, self.rt.orders_sent, self.rt.micro_orders, self.rt.faults, self.after_over
        ),
    );
    }
}

/// A think's lines into the trace: its record (its parts to the writer's thread, which builds the line there, else the
/// built line `rec`) and the input lines after it.
fn write_think(
    trace: &mut Trace,
    res: &mut runtime::ThinkOut,
    rec: &Value,
    ms: f64,
    lag: Option<Value>,
) {
    match res.parts.take() {
        Some(parts) => trace.write_think(parts, std::mem::take(&mut res.inputs), ms, lag),
        None => {
            trace.write(rec);
            res.inputs.iter().for_each(|v| trace.write(v));
        }
    }
}

/// One game on the bridge's link, or one session of a `--serve` host: every bridge line answered until the link closes,
/// then the trace's end and stats lines.
#[allow(clippy::too_many_arguments)]
fn play(
    args: &Args,
    log: &Log,
    rt: &mut Runtime,
    reader: BufReader<TcpStream>,
    out: TcpStream,
    trace: &mut Trace,
    record: &mut Option<BufWriter<File>>,
    link: &mut Option<model::ModelLink>,
    editor: &mut Option<edits::Editor>,
    feed: &mut Option<edits::Feed>,
) {
    let mut lines = Lines::open(reader, link.as_ref().is_some_and(|l| l.cfg.live));
    let mut game = Game {
        args,
        log,
        rt,
        out,
        trace,
        record,
        link,
        editor,
        feed,
        main_n: 0,
        last_seq: 0,
        last_now: 0,
        ended: false,
        over: false,
        after_over: 0,
        last_frame: 0,
        think_ms: Vec::new(),
        micro_ms: Vec::new(),
        lag_since: protocol::Lag::default(),
        lag_game: protocol::Lag::default(),
    };
    while let Some(line) = game.next_line(&mut lines) {
        game.received(&line);
        let msg = match protocol::parse(&line) {
            Ok(m) => m,
            Err(e) => {
                log.at(Level::Warn, &e);
                continue;
            }
        };
        let go_on = match msg {
            Msg::Hello(h) => {
                game.hello(&h);
                true
            }
            Msg::Micro(st) => game.micro(&st),
            Msg::State(st) => game.state(&st),
            Msg::GameOver {
                frame,
                winners,
                won,
            } => {
                log.at(
                    Level::Info,
                    &format!("game over at frame {frame}: winners {winners:?}, won {won}"),
                );
                game.trace.write(&json!({"t": "end", "frame": frame, "reason": "game_over", "won": won, "winners": winners}));
                if let Some(l) = game.link.as_mut() {
                    l.bye(frame, "game_over", json!(won));
                }
                game.ended = true;
                game.over = true;
                true
            }
            Msg::Bye { frame, reason } => {
                log.at(Level::Info, &format!("bye at frame {frame}: {reason}"));
                if let Some(l) = game.link.as_mut().filter(|l| l.attached) {
                    l.bye(frame, &reason, Value::Null);
                }
                if !game.ended {
                    game.trace.write(&json!({"t": "end", "frame": frame, "reason": reason, "won": Value::Null, "winners": Value::Null}));
                    game.ended = true;
                }
                true
            }
            Msg::Terrain(t) => {
                game.terrain(*t);
                true
            }
            Msg::Other(t, v) => {
                log.at(Level::Warn, &format!("message {t} (version {v}) ignored"));
                true
            }
        };
        if !go_on {
            break;
        }
    }
    game.finish();
}
