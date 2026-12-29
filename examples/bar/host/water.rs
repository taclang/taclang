// SPDX-License-Identifier: MIT OR Apache-2.0
//! The water facts for messages that lack them (`data/water.toml`, built in): which movement classes move under water
//! (`[sub_classes]`, from the game files' `subMarine = true`), where the terrain message has no `submerged`, and each
//! unit definition's sonar range (`[sonar]`, from the game files' `sonardistance`), where its definition has no
//! `sonar`.
//!
//! The same for the nuclear missiles' facts (`data/nukes.toml`, `Nukes`): a type's `intercept_range` and `nuke_radius`
//! where its definition has neither.
//!
//! And for the guns with two arcs (`data/arcs.toml`, `Arcs`): a type's `dps` counts one arc, not both.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::protocol::DefMsg;
use crate::tables;

/// The table built into the host.
pub const BUILTIN: &str = include_str!("data/water.toml");

static TABLE: OnceLock<Water> = OnceLock::new();

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Water {
    /// The movement classes that move under water, lower case (compared lower-cased).
    pub sub_classes: Vec<String>,
    /// Unit definition name -> sonar range in elmos (only those with one above 0).
    pub sonar: BTreeMap<String, f64>,
}

impl Water {
    /// Reads and checks the table: `[sub_classes] names` a list of strings, `[sonar]` names to ranges at or
    /// above 0.
    pub fn parse(text: &str, source: &str) -> Result<Water, String> {
        let name = format!("the water table {source}");
        let t = tables::parse(text, &name)?;
        let mut sub_classes = Vec::new();
        if let Some(v) = tables::section(&t, &name, "sub_classes")?.get("names") {
            let a = v.as_array().ok_or(format!(
                "the water table {source}: sub_classes.names: a list was expected"
            ))?;
            for x in a {
                let s = x.as_str().ok_or(format!(
                    "the water table {source}: sub_classes.names: a string was expected"
                ))?;
                sub_classes.push(s.to_lowercase());
            }
        }
        let mut sonar = BTreeMap::new();
        for (k, v) in &tables::section(&t, &name, "sonar")? {
            let r = tables::num_of(v, &format!("sonar.{k}"))?;
            if !(r >= 0.0) {
                return Err(format!(
                    "the water table {source}: sonar.{k} = {r} is below 0"
                ));
            }
            sonar.insert(k.clone(), r);
        }
        Ok(Water { sub_classes, sonar })
    }

    /// The table built into the host (parsed once; a test keeps it readable).
    pub fn builtin() -> &'static Water {
        TABLE.get_or_init(|| Water::parse(BUILTIN, "built-in").expect("the built-in water table"))
    }

    /// A type's sonar range: the bridge's `sonar` where it sent one, else this table, else 0.
    pub fn sonar_of(&self, d: &DefMsg) -> f64 {
        d.sonar
            .unwrap_or_else(|| self.sonar.get(&d.name).copied().unwrap_or(0.0))
    }
}

/// The nuclear missiles' table built into the host.
pub const NUKES_BUILTIN: &str = include_str!("data/nukes.toml");

static NUKES: OnceLock<Nukes> = OnceLock::new();

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nukes {
    /// Unit definition name -> how far its anti-nuke weapon covers, elmos (only those above 0).
    pub intercept: BTreeMap<String, f64>,
    /// Unit definition name -> the radius of its nuclear missile, elmos (only those above 0).
    pub radius: BTreeMap<String, f64>,
}

impl Nukes {
    /// Reads and checks the table: `[intercept_range]` and `[nuke_radius]`, names to elmos at or above 0.
    pub fn parse(text: &str, source: &str) -> Result<Nukes, String> {
        let name = format!("the nuke table {source}");
        let t = tables::parse(text, &name)?;
        let section = |k: &str| -> Result<BTreeMap<String, f64>, String> {
            let mut out = BTreeMap::new();
            for (def, v) in &tables::section(&t, &name, k)? {
                let r = tables::num_of(v, &format!("{k}.{def}"))?;
                if !(r >= 0.0) {
                    return Err(format!("{name}: {k}.{def} = {r} is below 0"));
                }
                out.insert(def.clone(), r);
            }
            Ok(out)
        };
        Ok(Nukes {
            intercept: section("intercept_range")?,
            radius: section("nuke_radius")?,
        })
    }

    /// The table built into the host (parsed once; a test keeps it readable).
    pub fn builtin() -> &'static Nukes {
        NUKES.get_or_init(|| {
            Nukes::parse(NUKES_BUILTIN, "built-in").expect("the built-in nuke table")
        })
    }

    /// A type's anti-nuke coverage: the bridge's `intercept_range` where it sent one, else this table, else 0.
    pub fn intercept_range_of(&self, d: &DefMsg) -> f64 {
        d.intercept_range
            .unwrap_or_else(|| self.intercept.get(&d.name).copied().unwrap_or(0.0))
    }

    /// A type's nuclear missile radius: the bridge's `nuke_radius` where it sent one, else this table, else 0.
    pub fn nuke_radius_of(&self, d: &DefMsg) -> f64 {
        d.nuke_radius
            .unwrap_or_else(|| self.radius.get(&d.name).copied().unwrap_or(0.0))
    }
}

/// The table of the guns with two arcs built into the host.
pub const ARCS_BUILTIN: &str = include_str!("data/arcs.toml");

static ARCS: OnceLock<Arcs> = OnceLock::new();

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arcs {
    /// Unit definition name -> the damage a second of one arc of its gun.
    pub dps: BTreeMap<String, f64>,
}

impl Arcs {
    /// Reads and checks the table: `[dps]`, names to damage a second at or above 0.
    pub fn parse(text: &str, source: &str) -> Result<Arcs, String> {
        let name = format!("the arc table {source}");
        let t = tables::parse(text, &name)?;
        let mut dps = BTreeMap::new();
        for (def, v) in &tables::section(&t, &name, "dps")? {
            let r = tables::num_of(v, &format!("dps.{def}"))?;
            if !(r >= 0.0) {
                return Err(format!("{name}: dps.{def} = {r} is below 0"));
            }
            dps.insert(def.clone(), r);
        }
        Ok(Arcs { dps })
    }

    /// The table built into the host (parsed once; a test keeps it readable).
    pub fn builtin() -> &'static Arcs {
        ARCS.get_or_init(|| Arcs::parse(ARCS_BUILTIN, "built-in").expect("the built-in arc table"))
    }

    /// A type's damage a second: the bridge's `dps`, and where its gun has two arcs no more than one arc's (the smaller
    /// of the two, so that a `dps` that counts one arc stands as sent).
    pub fn dps_of(&self, d: &DefMsg) -> f64 {
        self.dps.get(&d.name).map_or(d.dps, |&one| d.dps.min(one))
    }
}
