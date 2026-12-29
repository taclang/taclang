// SPDX-License-Identifier: MIT OR Apache-2.0
//! Loops per element: a loop spawned `for q(self)` runs one instance per element of its parent's set, keyed by the
//! element. This file keeps the instances and the trace's `handoff` lines; runtime.rs spawns, runs and ends them.
//!
//! - An instance is (loop, key, parent): an id from 1 in creation order, never reused in a game. A key that leaves the
//!   set ends its instance; one that comes back is a new instance with a new id and no memory.
//! - Its state: when it last ran, the think it was born, its own `record` of situations.
//! - Nothing here runs unless the version opts in (`host.handover` 1): texts without a loop per element keep none, and
//!   their trace has no `handoff` line.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use taclang::compile::Val;
use taclang::situ::Record;

/// One instance of a loop per element.
pub struct Inst {
    /// Its loop (an index into the runtime's loops).
    pub li: usize,
    pub key: Val,
    pub last_run: Option<i64>,
    /// Its own events waiting for its next due think (`escalation_answered` with the request's number): its assess sees
    /// them, and they wake it where its loop `wakes on` them.
    pub events: Vec<(String, u32)>,
    /// The events of this think (an answer in its arbiter, a no answer after its assess): its events from the next
    /// full think on.
    pub inbox: Vec<(String, u32)>,
    /// Its own record of situations (its loop's `record`, kept per instance).
    pub record: Option<Record>,
}

/// The instances of a game, and this think's `handoff` lines.
#[derive(Default)]
pub struct Insts {
    pub by_id: BTreeMap<u32, Inst>,
    /// (loop, key) -> id: the keys order as values order, the order the host gives sets in.
    pub index: BTreeMap<(usize, Val), u32>,
    /// The last id given.
    pub last_id: u32,
    /// This think's `handoff` lines (after the think's line in the trace).
    pub lines: Vec<Value>,
    /// The handoff lines of the game, by kind (the trace's stats).
    pub counts: BTreeMap<String, u64>,
}

impl Insts {
    /// A new instance of loop `li` keyed by `key`.
    pub fn spawn(&mut self, li: usize, key: Val, record: Option<Record>) -> u32 {
        self.last_id += 1;
        let id = self.last_id;
        self.index.insert((li, key.clone()), id);
        self.by_id.insert(
            id,
            Inst {
                li,
                key,
                last_run: None,
                record,
                events: Vec::new(),
                inbox: Vec::new(),
            },
        );
        id
    }

    /// The instance ends: out of the table and the index.
    pub fn remove(&mut self, id: u32) -> Option<Inst> {
        let i = self.by_id.remove(&id)?;
        // a `restart` spawns the key's new instance before the old one goes
        let k = (i.li, i.key.clone());
        if self.index.get(&k) == Some(&id) {
            self.index.remove(&k);
        }
        Some(i)
    }

    /// The running instances of loop `li`, by key ascending.
    pub fn of_loop(&self, li: usize) -> Vec<u32> {
        self.index
            .iter()
            .filter(|((l, _), _)| *l == li)
            .map(|(_, id)| *id)
            .collect()
    }

    /// A `handoff` line of this think: `{"t": "handoff", "frame", "now", "kind", ...fields}`.
    pub fn line(&mut self, frame: i64, now: i64, kind: &str, fields: Value) {
        let mut v = json!({"t": "handoff", "frame": frame, "now": now, "kind": kind});
        if let (Some(m), Value::Object(f)) = (v.as_object_mut(), fields) {
            m.extend(f);
        }
        *self.counts.entry(kind.to_string()).or_insert(0) += 1;
        self.lines.push(v);
    }

    /// The trace's stats: the handoff lines of the game by kind.
    pub fn stats_json(&self) -> Value {
        json!(self.counts)
    }
}

/// An instance as the trace names it: `strike[enemy 901]` (its loop and its key as the trace shows the key).
pub fn label(loop_name: &str, key: &Val) -> String {
    format!("{loop_name}[{}]", key_text(key))
}

/// A key as plain text (`enemy 901`, `1234,567`).
pub fn key_text(key: &Val) -> String {
    match crate::runtime::show(key) {
        Value::String(s) => s,
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}
