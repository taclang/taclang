// SPDX-License-Identifier: MIT OR Apache-2.0
//! The kinds by name: the host's table of the binding's unit, group, role and capability kinds (`data/kinds.toml`,
//! generated together with `kinds.tacl` from the game's unit files).
//!
//! - A **unit kind** is one unit definition (`stout` is `armstump`). Named in a text, it is that unit's type once the
//!   bridge has sent the definition (`Val::Ent(TYPE, id)`), so `type_of(U) = stout` and `stout in options(F)` hold
//!   as they read; before that it is the kind itself (`Val::Ent(KIND, index)`).
//! - A **group kind** is a name several definitions share (`vehicle_plant`: Armada's and Cortex's).
//! - A **role kind** is a role of the counter table (`raider`): a type is of it when the counter table the host loaded
//!   gives it that role, its fallbacks included (`Counters::role_of`).
//! - A **capability kind** is a property of the definitions (`repair_unit`, `micro_able`, `tier2`, ...), listed per
//!   definition in the table.
//!
//! A kind's code is its place in the table's names in order, from 1 (a parameter written as a kind's name holds its
//! code; `param_kind` reads it back).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use crate::tables;

use crate::counters::Counters;
use crate::protocol::DefMsg;

/// The table built into the host, and its kinds as binding declarations (a source of the built-in binding).
pub const BUILTIN: &str = include_str!("data/kinds.toml");
pub const BINDING: &str = include_str!("kinds.tacl");

/// What a kind stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// One unit definition.
    Unit(String),
    /// The definitions that share a name.
    Group(BTreeSet<String>),
    /// A role of the counter table.
    Role(String),
    /// A capability of the definitions.
    Cap(String),
    /// A kind derived from the definition the bridge sends (`armed_mobile`, `long_range`) or from the unit's half-turn
    /// time (`quick_turning`), with the table's thresholds.
    Derived(String),
    /// A version's own kind (its texts folder's `kinds.toml`): a type is of it when it is of one of the member kinds
    /// (their indexes).
    Union(Vec<usize>),
}

/// A version's own kinds, read from its texts folder's `kinds.toml` before the table is first used (`set_extra`):
/// `[kinds]` with `name = ["member", ...]`, each member a kind of the built-in table.
static EXTRA: OnceLock<String> = OnceLock::new();
static TABLE: OnceLock<Kinds> = OnceLock::new();

/// Sets the version's own kinds (the text of its `kinds.toml`) before the table is first used. The same text again is
/// no change; another text, or any text once the table is in use, is refused.
pub fn set_extra(text: &str) -> Result<(), String> {
    if let Some(old) = EXTRA.get() {
        return if old == text {
            Ok(())
        } else {
            Err(
                "the kinds table: a version's own kinds are set already (one version a host)"
                    .into(),
            )
        };
    }
    if TABLE.get().is_some() {
        return Err("the kinds table is in use: a version's own kinds come before it".into());
    }
    Kinds::parse(BUILTIN)?.with_unions(text)?;
    let _ = EXTRA.set(text.to_string());
    Ok(())
}

/// The binding source of the version's own kinds (none without them): a declaration per kind, after the built-in ones.
pub fn extra_binding() -> Option<String> {
    let text = EXTRA.get()?;
    let k = Kinds::builtin();
    let mut out = String::from(
        "-- The texts' own kinds (their kinds.toml), after the built-in ones.\n\nbinding bar {\n",
    );
    let t: toml::Table = text.parse().ok()?;
    for name in t.get("kinds").and_then(|v| v.as_table())?.keys() {
        let i = k.get(name)?;
        if let Some(Kind::Union(m)) = k.kinds.get(i) {
            out.push_str(&format!(
                "  kind        {name}: asset;  -- {} member kinds\n",
                m.len()
            ));
        }
    }
    out.push_str("}\n");
    Some(out)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kinds {
    /// The BAR version the table was made for.
    pub bar: String,
    /// The kinds' names in order (a kind's index; its code is the index plus 1), and what each stands for.
    pub names: Vec<String>,
    pub kinds: Vec<Kind>,
    index: BTreeMap<String, usize>,
    /// Per unit definition: its unit kind's index and its capabilities.
    pub unit_kind: BTreeMap<String, usize>,
    pub caps: BTreeMap<String, BTreeSet<String>>,
    /// Per unit definition: the seconds it needs to turn half round (the unit files' turnRate); the derived kinds'
    /// thresholds ([table] long_range_min, quick_turn_max_s).
    pub half_turn: BTreeMap<String, f64>,
    pub long_range_min: f64,
    pub quick_turn_max_s: f64,
}

/// A number as the texts read it (thousandths, rounded): a derived kind compares what `type_of(U).dps` reads.
fn milli(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

fn strings(v: &toml::Value, what: &str) -> Result<Vec<String>, String> {
    v.as_array()
        .ok_or(format!("{what}: a list was expected"))?
        .iter()
        .map(|x| {
            x.as_str()
                .map(String::from)
                .ok_or(format!("{what}: a list of strings was expected"))
        })
        .collect()
}

impl Kinds {
    /// Reads and checks a table: every name is one kind, every capability a unit lists is declared, every group
    /// names units of the table.
    pub fn parse(text: &str) -> Result<Kinds, String> {
        let t = tables::parse(text, "the kinds table")?;
        let section = |k: &str| tables::section(&t, "the kinds table", k);
        let mut all: BTreeMap<String, Kind> = BTreeMap::new();
        let mut add = |name: &str, k: Kind| -> Result<(), String> {
            if all.insert(name.to_string(), k).is_some() {
                return Err(format!("the kinds table: the kind {name} is named twice"));
            }
            Ok(())
        };
        let caps_decl = section("capabilities")?;
        for c in caps_decl.keys() {
            add(c, Kind::Cap(c.clone()))?;
        }
        // The derived kinds come after every other kind (below), so the other kinds' codes and their order as values do
        // not depend on them (a draw may be keyed by a kind).
        let derived: Vec<String> = section("derived")?.keys().cloned().collect();
        for c in &derived {
            if !matches!(c.as_str(), "armed_mobile" | "long_range" | "quick_turning") {
                return Err(format!(
                    "the kinds table: [derived] {c} is no kind this host derives"
                ));
            }
        }
        let mut half_turn = BTreeMap::new();
        for (k, v) in &section("roles")? {
            let role = v
                .as_str()
                .ok_or(format!("the kinds table: roles.{k}: a string was expected"))?;
            add(k, Kind::Role(role.to_string()))?;
        }
        let units = section("units")?;
        let mut caps = BTreeMap::new();
        let mut unit_names = BTreeMap::new();
        for (def, v) in &units {
            let toml::Value::Table(u) = v else {
                return Err(format!("the kinds table: units.{def} must be a table"));
            };
            let kind = u
                .get("kind")
                .and_then(|k| k.as_str())
                .ok_or(format!("the kinds table: units.{def} has no kind"))?;
            add(kind, Kind::Unit(def.clone()))?;
            let list = match u.get("caps") {
                Some(c) => strings(c, &format!("units.{def}.caps"))?,
                None => Vec::new(),
            };
            for c in &list {
                if !caps_decl.contains_key(c) {
                    return Err(format!(
                        "the kinds table: units.{def} has the undeclared capability {c}"
                    ));
                }
            }
            caps.insert(def.clone(), list.into_iter().collect::<BTreeSet<_>>());
            unit_names.insert(def.clone(), kind.to_string());
            if let Some(t) = u.get("half_turn_s") {
                let t = t
                    .as_float()
                    .or_else(|| t.as_integer().map(|i| i as f64))
                    .ok_or(format!(
                        "the kinds table: units.{def}.half_turn_s must be a number"
                    ))?;
                half_turn.insert(def.clone(), t);
            }
        }
        for (g, v) in &section("groups")? {
            let defs = strings(v, &format!("groups.{g}"))?;
            if let Some(d) = defs.iter().find(|d| !units.contains_key(*d)) {
                return Err(format!(
                    "the kinds table: groups.{g} names {d}, which is no unit of the table"
                ));
            }
            add(g, Kind::Group(defs.into_iter().collect()))?;
        }
        for c in &derived {
            if all.contains_key(c) {
                return Err(format!("the kinds table: the kind {c} is named twice"));
            }
        }
        let mut names: Vec<String> = all.keys().cloned().collect();
        let mut kinds: Vec<Kind> = all.into_values().collect();
        for c in &derived {
            names.push(c.clone());
            kinds.push(Kind::Derived(c.clone()));
        }
        let index: BTreeMap<String, usize> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let unit_kind = unit_names
            .into_iter()
            .map(|(def, k)| (def, index[&k]))
            .collect();
        let table = match t.get("table") {
            Some(toml::Value::Table(h)) => h.clone(),
            _ => toml::Table::new(),
        };
        let bar = table
            .get("bar")
            .and_then(|b| b.as_str())
            .unwrap_or_default()
            .to_string();
        let number = |k: &str| -> f64 {
            table
                .get(k)
                .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                .unwrap_or(f64::INFINITY)
        };
        Ok(Kinds {
            bar,
            kinds,
            names,
            index,
            unit_kind,
            caps,
            half_turn,
            long_range_min: number("long_range_min"),
            quick_turn_max_s: number("quick_turn_max_s"),
        })
    }

    /// The table built into the host (parsed once; a test keeps it readable), with the version's own kinds after every
    /// other kind (`set_extra`), so no built-in kind's code moves.
    pub fn builtin() -> &'static Kinds {
        TABLE.get_or_init(|| {
            let k = Kinds::parse(BUILTIN).expect("the built-in kinds table");
            match EXTRA.get() {
                Some(x) => k
                    .with_unions(x)
                    .expect("the version's own kinds (checked by set_extra)"),
                None => k,
            }
        })
    }

    /// The table with a version's own kinds appended in name order (`[kinds]`: a name and its member kinds, each a kind
    /// of the table before them): a type is of such a kind when it is of one of its members.
    pub fn with_unions(mut self, text: &str) -> Result<Kinds, String> {
        let t = tables::parse(text, "the version's kinds")?;
        let Some(toml::Value::Table(ks)) = t.get("kinds") else {
            return Err("the version's kinds: [kinds] must be a table".into());
        };
        for (name, v) in ks {
            if self.index.contains_key(name) {
                return Err(format!("the version's kinds: {name} is a kind already"));
            }
            let mut members = Vec::new();
            for m in strings(v, &format!("kinds.{name}"))? {
                let i = self.get(&m).ok_or(format!(
                    "the version's kinds: {name} names {m}, which is no kind"
                ))?;
                if !members.contains(&i) {
                    members.push(i);
                }
            }
            self.index.insert(name.clone(), self.names.len());
            self.names.push(name.clone());
            self.kinds.push(Kind::Union(members));
        }
        Ok(self)
    }

    /// A kind's index by its name.
    pub fn get(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// A kind's code (its index plus 1; 0 is no kind) by its name.
    pub fn code(&self, name: &str) -> Option<i64> {
        self.get(name).map(|i| i as i64 + 1)
    }

    /// The unit definition of a unit kind.
    pub fn unit_def(&self, i: usize) -> Option<&str> {
        match self.kinds.get(i) {
            Some(Kind::Unit(d)) => Some(d),
            _ => None,
        }
    }

    /// Is a definition of the kind (a role by the loaded counter table)?
    pub fn has(&self, i: usize, d: &DefMsg, counters: &Counters) -> bool {
        match self.kinds.get(i) {
            Some(Kind::Unit(def)) => *def == d.name,
            Some(Kind::Group(defs)) => defs.contains(&d.name),
            Some(Kind::Role(r)) => counters.role_of(d) == Some(r.as_str()),
            Some(Kind::Cap(c)) => self.caps.get(&d.name).is_some_and(|cs| cs.contains(c)),
            Some(Kind::Derived(k)) => match k.as_str() {
                "armed_mobile" => milli(d.dps) > 0 && milli(d.speed) > 0,
                "long_range" => milli(d.ground_range) >= milli(self.long_range_min),
                "quick_turning" => self
                    .half_turn
                    .get(&d.name)
                    .is_some_and(|t| milli(*t) <= milli(self.quick_turn_max_s)),
                _ => false,
            },
            Some(Kind::Union(members)) => members.iter().any(|&m| self.has(m, d, counters)),
            None => false,
        }
    }
}
