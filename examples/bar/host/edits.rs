// SPDX-License-Identifier: MIT OR Apache-2.0
//! Live edits of the texts: a runner changes the texts themselves during a game.
//!
//! **What an edit is.** One message on the model link (`--model ADDR --edit-live`):
//!
//! ```text
//! {"type": "edit", "id": 7, "edit_id": "e1", "why": "...", "expect": "...", "diff": "<unified diff, for the record>",
//!  "files": {"island.tacl": "<the file's whole new text>", "old.tacl": null}, "params": "<the whole new params file>",
//!  "base_hash": "<the texts hash the edit was made against>"}
//! {"type": "undo", "id": 8, "edit_id": "u1", "undoes": "e1", "why": "...", "diff": "..."}
//! ```
//!
//! A file's text `null` removes the file; `params` may be left out (unchanged). The host never applies a diff itself:
//! the runner sends the whole texts of the files it changed, so a replay applies exactly the same bytes; the diff is
//! kept only for the record.
//!
//! **The checks** are those of the start: the new set is loaded by `runtime::load_sources` (the parser, the checker,
//! the compiler; any error refuses it), then swapped in by `Runtime::swap_texts` (other enum values refuse it).
//! Besides, the editor refuses an edit that names a binding file or a path, changes nothing, was made against other
//! texts (`base_hash`), or changes a value read once at the start (the host's `host.*` keys and the loops' cycles,
//! `model::fixed_keys`). A refused edit leaves the running program as it was; the answer names the errors.
//!
//! **When it acts.** At once, between two thinks: the next think decides with the new texts. Values the model set
//! (`set`) stay in force over the edited parameters while their keys still exist.
//!
//! **Undo** reverts one applied edit: the files and parameters it changed go back to their texts before it. It is
//! refused when a later change touched the same file or the parameters since (undo that one first), and is itself a
//! change (an id, a record), so it can be read and replayed as any edit.
//!
//! **The record.** Every edit and undo, applied or refused, is a trace line (`t: edit`) and a line of the edit log
//! (`--edit-log FILE`): its place in the bridge stream (`n`, `at`, as the model link's inlog), the think, why, expect,
//! the diff, the files and parameter keys changed, the texts hash before and after, the checker's errors and new
//! warnings, the swap's report, and the runner's line itself. `--edits FILE` reads such a log (or any inlog) and
//! applies its edit and undo lines at their places: a replay of a game with live edits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::time::Instant;

use serde_json::{json, Value};
use taclang::Source;

use crate::model::InEntry;
use crate::runtime::{self, Runtime};

/// The binding's own files: never edited (they are the host's).
pub const BINDING_FILES: [&str; 8] = [
    "bar.tacl",
    "kinds.tacl",
    "spend.tacl",
    "taxonomy.tacl",
    "owners.tacl",
    "handover.tacl",
    "tasks.tacl",
    "kinds_own.tacl",
];
/// The longest reason or expectation kept, in characters.
pub const WHY_MAX: usize = 300;
const DIFF_MAX: usize = 200_000;
const ERRORS_MAX: usize = 40;

/// A short hash of the texts and parameters (FNV-1a over the files' names and contents, in order): the version a record
/// was made with (the trace header's `texts_hash`).
pub fn texts_hash(sources: &[Source], params: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for x in b {
            h ^= *x as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for s in sources {
        eat(s.path.as_bytes());
        eat(&[0]);
        eat(s.text.as_bytes());
        eat(&[0]);
    }
    eat(params.as_bytes());
    format!("{h:016x}")
}

/// Where a change was handled: `n` bridge lines received, `at` idle or think (as the inlog's `InEntry`), the game second,
/// the full thinks so far, the last state's frame.
#[derive(Debug, Clone)]
pub struct Place {
    pub n: u64,
    pub at: String,
    pub now: i64,
    pub think: u64,
    pub frame: i64,
}

impl Place {
    pub fn of(rt: &Runtime, n: u64, at: &str) -> Place {
        Place {
            n,
            at: at.to_string(),
            now: rt.world.now,
            think: rt.thinks,
            frame: rt.world.frame,
        }
    }
}

/// One applied change (an edit or an undo): what it changed, from what to what.
#[derive(Debug, Clone)]
pub struct Change {
    pub id: String,
    pub kind: &'static str,
    pub undoes: Option<String>,
    /// file -> its text before (None: it did not exist) and after (None: removed)
    pub before: BTreeMap<String, Option<String>>,
    pub after: BTreeMap<String, Option<String>>,
    pub params_before: Option<String>,
    pub params_after: Option<String>,
    pub undone_by: Option<String>,
    pub why: String,
    pub now: i64,
    pub think: u64,
}

impl Change {
    fn summary(&self) -> Value {
        json!({"edit_id": self.id, "kind": self.kind, "undoes": self.undoes, "files": self.after.keys().collect::<Vec<_>>(),
               "params": self.params_after.is_some(), "undone_by": self.undone_by, "now": self.now,
               "think": self.think, "why": self.why})
    }
}

/// What one edit or undo came to: the runner's answer and the trace line (the edit log's line is the trace line with the
/// runner's own line added).
pub struct Outcome {
    pub ack: Value,
    pub line: Value,
    pub applied: bool,
}

/// The texts in force and the changes made to them in this game.
pub struct Editor {
    /// The texts' own files by name (the binding's are not here), and the parameter file's text, as in force now.
    pub files: BTreeMap<String, String>,
    pub params_text: String,
    /// The whole set as loaded now (the binding first): the model link recompiles these for its values.
    pub sources: Vec<Source>,
    pub hash: String,
    /// The checker's warnings of the texts in force.
    pub warnings: BTreeSet<String>,
    pub changes: Vec<Change>,
    pub applied: u64,
    pub refused: u64,
    pub undone: u64,
    log: Option<Box<dyn Write + Send>>,
}

pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// What an edit or an undo would swap in: the new files (None: removed), the new parameters (None: unchanged), and the
/// edit it undoes.
struct Plan {
    files: BTreeMap<String, Option<String>>,
    params: Option<String>,
    undoes: Option<String>,
}

/// Why an edit is refused, and the checker's errors.
type Refusal = (String, Vec<String>);

/// A file name the editor accepts: a plain `NAME.tacl` (no folder), not one of the binding's.
fn name_ok(name: &str) -> Result<(), String> {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        && !name.starts_with('.');
    if !plain || !name.ends_with(".tacl") {
        return Err(format!(
            "`{name}`: a file of the texts is a plain NAME.tacl (letters, digits, _ - .), no folder"
        ));
    }
    if BINDING_FILES.contains(&name) {
        return Err(format!(
            "`{name}` is the binding's (the host's own), never edited"
        ));
    }
    Ok(())
}

impl Editor {
    /// The editor over the texts as the host loaded them at the start: their files (`runtime::read_texts`), the
    /// parameter file's text, the whole set as loaded, its hash and warnings.
    pub fn new(
        files: Vec<Source>,
        params_text: String,
        sources: Vec<Source>,
        warnings: &[String],
    ) -> Editor {
        let hash = texts_hash(&sources, &params_text);
        Editor {
            files: files.into_iter().map(|s| (s.path, s.text)).collect(),
            params_text,
            sources,
            hash,
            warnings: warnings.iter().cloned().collect(),
            changes: Vec::new(),
            applied: 0,
            refused: 0,
            undone: 0,
            log: None,
        }
    }

    /// `--edit-log FILE`: every change from now on, one JSON line each (flushed).
    pub fn set_log(&mut self, w: Box<dyn Write + Send>) {
        self.log = Some(w);
    }

    fn write_log(&mut self, line: &Value, raw: &str) {
        let failed = match &mut self.log {
            Some(w) => {
                let mut v = line.clone();
                v["line"] = json!(raw);
                writeln!(w, "{v}").and_then(|_| w.flush()).is_err()
            }
            None => false,
        };
        if failed {
            self.log = None;
        }
    }

    /// The changes made so far (the runner's list).
    pub fn list(&self) -> Value {
        Value::Array(self.changes.iter().map(Change::summary).collect())
    }

    pub fn stats(&self) -> Value {
        json!({"applied": self.applied, "refused": self.refused, "undone": self.undone, "hash": self.hash})
    }

    /// One `edit` or `undo` line of the runner (or of a replayed record) at `place`. `overrides`: the model's values in
    /// force (they stay over the edited parameters while their keys exist). On success the runtime plays on with the new
    /// texts from its next think.
    pub fn handle(
        &mut self,
        rt: &mut Runtime,
        msg: &Value,
        raw: &str,
        place: &Place,
        overrides: &BTreeMap<String, f64>,
    ) -> Outcome {
        let t0 = Instant::now();
        let kind: &'static str = if msg["type"] == "undo" {
            "undo"
        } else {
            "edit"
        };
        let edit_id = msg["edit_id"].as_str().unwrap_or("").to_string();
        let why = clip(msg["why"].as_str().unwrap_or(""), WHY_MAX);
        let expect = clip(msg["expect"].as_str().unwrap_or(""), WHY_MAX);
        let diff = clip(msg["diff"].as_str().unwrap_or(""), DIFF_MAX);
        let hash_before = self.hash.clone();
        let mut line = json!({"t": "edit", "kind": kind, "edit_id": edit_id, "n": place.n, "at": place.at,
                              "now": place.now, "think": place.think, "frame": place.frame, "why": why,
                              "expect": expect, "diff": diff, "hash_before": hash_before});
        if let Some(s) = msg["switch"].as_str() {
            line["switch"] = json!(s);
        }
        if !msg["tests"].is_null() {
            line["tests"] = msg["tests"].clone();
        }
        let planned = if kind == "undo" {
            self.plan_undo(msg, &edit_id)
        } else {
            self.plan_edit(msg, &edit_id)
        };
        let result = planned.and_then(|p| {
            self.swap(rt, p.files, p.params, overrides)
                .map(|(rep, new_warn, gone)| (rep, new_warn, gone, p.undoes))
        });
        let ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        line["compile_ms"] = json!(ms);
        let applied = result.is_ok();
        match result {
            Ok((report, new_warn, gone, undoes)) => {
                self.name_last(&edit_id, kind, undoes.as_deref(), &why);
                line["ev"] = json!("applied");
                line["swap"] = report.clone();
                line["checker"] =
                    json!({"errors": [], "warnings_new": new_warn, "warnings_gone": gone});
                line["hash_after"] = json!(self.hash);
                let c = self.changes.last().expect("swap pushed the change");
                line["files"] = json!(c.after.keys().collect::<Vec<_>>());
                line["params_changed"] = json!(params_changed(
                    c.params_before.as_deref(),
                    c.params_after.as_deref()
                ));
                if let Some(u) = &undoes {
                    line["undoes"] = json!(u);
                }
                self.applied += 1;
                if kind == "undo" {
                    self.undone += 1;
                }
            }
            Err((reason, errors)) => {
                line["ev"] = json!("refused");
                line["reason"] = json!(reason);
                line["checker"] = json!({"errors": errors});
                line["hash_after"] = json!(self.hash);
                if kind == "undo" {
                    line["undoes"] = msg["undoes"].clone();
                }
                self.refused += 1;
            }
        }
        self.write_log(&line, raw);
        let mut ack = json!({"v": 1, "type": "ack", "id": msg["id"], "edit_id": edit_id, "kind": kind,
                             "applied": applied, "hash": self.hash, "now": place.now, "think": place.think,
                             "compile_ms": ms, "edits": self.list()});
        for k in [
            "reason",
            "checker",
            "swap",
            "files",
            "params_changed",
            "undoes",
        ] {
            if !line[k].is_null() {
                ack[k] = line[k].clone();
            }
        }
        // the trace keeps the diff, not the whole texts
        Outcome { ack, line, applied }
    }

    /// An edit or an undo needs an id of its own (`missing`: the refusal without one).
    fn new_id(&self, edit_id: &str, missing: &str) -> Result<(), Refusal> {
        if edit_id.is_empty() {
            return Err((missing.into(), vec![]));
        }
        if self.changes.iter().any(|c| c.id == edit_id) {
            return Err((format!("the edit id {edit_id} is taken"), vec![]));
        }
        Ok(())
    }

    /// An edit's new files and parameters (None: unchanged), or why it is refused.
    fn plan_edit(&self, msg: &Value, edit_id: &str) -> Result<Plan, Refusal> {
        self.new_id(edit_id, "an edit needs its edit_id")?;
        if let Some(b) = msg["base_hash"].as_str() {
            if b != self.hash {
                return Err((format!("the edit was made against texts {b}, the texts in force are {} (another change came first: make it again on the texts in force)", self.hash), vec![]));
            }
        }
        let mut files = BTreeMap::new();
        if let Some(fs) = msg["files"].as_object() {
            for (name, text) in fs {
                name_ok(name).map_err(|e| (e, vec![]))?;
                let new = match text {
                    Value::String(s) => Some(s.clone()),
                    Value::Null => None,
                    _ => {
                        return Err((
                            format!("`{name}`: a file's text is a string (or null: removed)"),
                            vec![],
                        ))
                    }
                };
                if new.as_ref() != self.files.get(name) {
                    files.insert(name.clone(), new);
                }
            }
        } else if !msg["files"].is_null() {
            return Err(("files must be an object of NAME.tacl: text".into(), vec![]));
        }
        let params = match &msg["params"] {
            Value::String(p) if *p != self.params_text => Some(p.clone()),
            Value::String(_) | Value::Null => None,
            _ => {
                return Err((
                    "params must be the whole parameter file's text".into(),
                    vec![],
                ))
            }
        };
        if files.is_empty() && params.is_none() {
            return Err((
                "the edit changes nothing in the texts in force".into(),
                vec![],
            ));
        }
        Ok(Plan {
            files,
            params,
            undoes: None,
        })
    }

    /// An undo's files and parameters: those of the edit it undoes as they were before it, or why it is refused.
    fn plan_undo(&self, msg: &Value, edit_id: &str) -> Result<Plan, Refusal> {
        self.new_id(edit_id, "an undo needs its own edit_id")?;
        let target = msg["undoes"].as_str().unwrap_or("");
        let Some(i) = self.changes.iter().position(|c| c.id == target) else {
            return Err((format!("no applied edit {target:?} to undo"), vec![]));
        };
        let c = &self.changes[i];
        if c.kind == "undo" {
            return Err((
                format!("{target} is an undo: make the edit again instead"),
                vec![],
            ));
        }
        if let Some(by) = &c.undone_by {
            return Err((format!("{target} was undone already by {by}"), vec![]));
        }
        let mut later = BTreeSet::new();
        for d in &self.changes[i + 1..] {
            if d.undone_by.is_some() && d.kind == "edit" {
                continue;
            }
            let files = d.after.keys().any(|f| c.after.contains_key(f));
            let params = d.params_after.is_some() && c.params_after.is_some();
            if files || params {
                later.insert(d.id.clone());
            }
        }
        // a later change that touched the same texts and is still in force blocks the undo (undo it first)
        let mut blocked = Vec::new();
        for (f, after) in &c.after {
            if self.files.get(f) != after.as_ref() {
                blocked.push(f.clone());
            }
        }
        if c.params_after.is_some() && c.params_after.as_deref() != Some(self.params_text.as_str())
        {
            blocked.push("the parameters".into());
        }
        if !blocked.is_empty() {
            return Err((
                format!(
                    "a later change touched {} since {target} (undo {} first)",
                    blocked.join(", "),
                    later.into_iter().collect::<Vec<_>>().join(", ")
                ),
                vec![],
            ));
        }
        Ok(Plan {
            files: c.before.clone(),
            params: c.params_before.clone(),
            undoes: Some(target.to_string()),
        })
    }

    /// Loads, checks and swaps in the texts with `files` (None: removed) and `params` (None: unchanged) over the texts in
    /// force; on success records the change. (the swap's report, the new warnings, how many warnings went), or (why,
    /// the checker's errors).
    #[allow(clippy::type_complexity)]
    fn swap(
        &mut self,
        rt: &mut Runtime,
        files: BTreeMap<String, Option<String>>,
        params: Option<String>,
        overrides: &BTreeMap<String, f64>,
    ) -> Result<(Value, Vec<String>, usize), Refusal> {
        let mut next = self.files.clone();
        for (f, t) in &files {
            match t {
                Some(t) => {
                    next.insert(f.clone(), t.clone());
                }
                None => {
                    next.remove(f);
                }
            }
        }
        let params_text = params.clone().unwrap_or_else(|| self.params_text.clone());
        // the values read once at the start: unchanged
        if params.is_some() {
            let old = runtime::read_params(&self.params_text).unwrap_or_default();
            let new = runtime::read_params(&params_text).map_err(|e| {
                (
                    "the parameter file does not read".to_string(),
                    vec![clip(&e, 600)],
                )
            })?;
            let fixed = crate::model::fixed_keys(rt);
            let moved: Vec<String> = fixed
                .keys()
                .filter(|k| old.get(*k) != new.get(*k))
                .cloned()
                .collect();
            let added_host: Vec<String> = new
                .keys()
                .filter(|k| k.starts_with("host.") && !old.contains_key(*k))
                .cloned()
                .collect();
            if !moved.is_empty() || !added_host.is_empty() {
                let all: Vec<String> = moved.into_iter().chain(added_host).collect();
                return Err((format!("{} read once at the start (the host's own keys and the loops' cycles): a new game takes them", all.join(", ")), vec![]));
            }
        }
        let texts: Vec<Source> = next
            .iter()
            .map(|(n, t)| Source {
                path: n.clone(),
                text: t.clone(),
                first_line: 1,
            })
            .collect();
        let mut loaded = runtime::load_sources(texts, &params_text).map_err(|errs| {
            let n = errs.len();
            let mut shown: Vec<String> = errs.into_iter().take(ERRORS_MAX).collect();
            if n > ERRORS_MAX {
                shown.push(format!("... and {} more", n - ERRORS_MAX));
            }
            (
                format!("the texts' checker refused the edit: {n} errors"),
                shown,
            )
        })?;
        let new_warn: Vec<String> = loaded
            .warnings
            .iter()
            .filter(|w| !self.warnings.contains(*w))
            .cloned()
            .collect();
        let warnings: BTreeSet<String> = loaded.warnings.iter().cloned().collect();
        let gone = self.warnings.difference(&warnings).count();
        // the model's values in force stay over the edited parameters (those whose keys still exist)
        let kept: BTreeMap<String, f64> = overrides
            .iter()
            .filter(|(k, _)| loaded.program.params.contains_key(*k))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        if !kept.is_empty() {
            let mut p = loaded.program.params.clone();
            p.extend(kept);
            loaded.program = runtime::compile_with(&loaded.sources, &p).map_err(|e| {
                (
                    "the edited texts refused the model's values in force".to_string(),
                    e,
                )
            })?;
        }
        let sources = loaded.sources.clone();
        let report = rt.swap_texts(loaded).map_err(|e| (e, vec![]))?;
        // recorded
        let before: BTreeMap<String, Option<String>> = files
            .keys()
            .map(|f| (f.clone(), self.files.get(f).cloned()))
            .collect();
        let params_before = params.as_ref().map(|_| self.params_text.clone());
        self.hash = texts_hash(&sources, &params_text);
        self.files = next;
        self.params_text = params_text;
        self.sources = sources;
        self.warnings = warnings;
        self.changes.push(Change {
            id: String::new(),
            kind: "edit",
            undoes: None,
            before,
            after: files,
            params_before,
            params_after: params,
            undone_by: None,
            why: String::new(),
            now: rt.world.now,
            think: rt.thinks,
        });
        Ok((report, new_warn, gone))
    }

    /// Names the change `swap` just recorded (handle's caller knows its id and kind); an undo marks its edit.
    pub fn name_last(&mut self, id: &str, kind: &'static str, undoes: Option<&str>, why: &str) {
        if let Some(c) = self.changes.last_mut() {
            c.id = id.to_string();
            c.kind = kind;
            c.undoes = undoes.map(str::to_string);
            c.why = why.to_string();
        }
        if let Some(u) = undoes {
            if let Some(t) = self.changes.iter_mut().find(|c| c.id == u) {
                t.undone_by = Some(id.to_string());
            }
        }
    }
}

/// The parameter keys whose value differs between two parameter files (added and removed keys too).
pub fn params_changed(before: Option<&str>, after: Option<&str>) -> Vec<String> {
    let (Some(b), Some(a)) = (before, after) else {
        return Vec::new();
    };
    let b = runtime::read_params(b).unwrap_or_default();
    let a = runtime::read_params(a).unwrap_or_default();
    let keys: BTreeSet<&String> = b.keys().chain(a.keys()).collect();
    keys.into_iter()
        .filter(|k| b.get(*k) != a.get(*k))
        .cloned()
        .collect()
}

/// `--edits FILE`: a recorded game's edit and undo lines (an edit log, or an inlog: its other lines are skipped), fed at
/// their places.
pub struct Feed {
    pub entries: VecDeque<InEntry>,
    pub fed: u64,
}

impl Feed {
    pub fn read(text: &str) -> Result<Feed, String> {
        let entries = crate::model::read_inlog(text)?
            .into_iter()
            .filter(|e| {
                serde_json::from_str::<Value>(&e.line)
                    .is_ok_and(|v| v["type"] == "edit" || v["type"] == "undo")
            })
            .collect();
        Ok(Feed { entries, fed: 0 })
    }

    /// The entries due at the place `(n, at)` (and any before it, which a replay should not have), in order.
    pub fn due(&mut self, n: u64, at: &str) -> Vec<InEntry> {
        let here = InEntry::key(n, at);
        let mut out = Vec::new();
        while self
            .entries
            .front()
            .is_some_and(|e| InEntry::key(e.n, &e.at) <= here)
        {
            out.push(self.entries.pop_front().expect("front"));
            self.fed += 1;
        }
        out
    }
}

/// Handles one edit or undo line with the editor: the outcome (the caller sends the ack and writes the trace line).
pub fn apply_line(
    ed: &mut Editor,
    rt: &mut Runtime,
    raw: &str,
    place: &Place,
    overrides: &BTreeMap<String, f64>,
) -> Outcome {
    let msg: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    ed.handle(rt, &msg, raw, place, overrides)
}
