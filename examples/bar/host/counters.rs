// SPDX-License-Identifier: MIT OR Apache-2.0
//! The counter table: which unit types answer which, and how strongly. The host loads it once (`data/counters.toml`
//! built in, or the file of `--counters`) and answers the binding's `counter`, `counter_value` and `counter_for` from
//! it.
//!
//! The table names **roles** (`raider`, `riot`, `artillery`, ...), gives each unit type it knows a role, and says in
//! `[vs.X]` how strongly X (one of our roles or unit types) answers each enemy role or unit type, from 0 (no answer) to
//! the table's `max` (a hard counter, cost for cost). The most specific entry wins: our unit against their unit, our
//! unit against their role, our role against their unit, our role against their role; none of them is 0. A type the
//! table does not name takes the fallback role of its definition (it flies; it is immobile and armed; it is mobile and
//! armed); an unarmed one has none.

use std::collections::BTreeMap;

use crate::tables;

use crate::protocol::DefMsg;

/// The table built into the host.
pub const BUILTIN: &str = include_str!("data/counters.toml");

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counters {
    /// Where the table came from (`built-in` or a file), and the versions its header names.
    pub source: String,
    pub bar: String,
    pub engine: String,
    /// The strongest strength (a hard counter).
    pub max: f64,
    /// Role -> what it is.
    pub roles: BTreeMap<String, String>,
    /// Unit type name -> role.
    pub units: BTreeMap<String, String>,
    /// Ours (a role or a unit type) -> theirs (a role or a unit type) -> strength.
    pub vs: BTreeMap<String, BTreeMap<String, f64>>,
    /// The roles of types the table does not name: flying, immobile armed, mobile armed.
    pub fallback_air: Option<String>,
    pub fallback_defence: Option<String>,
    pub fallback_combat: Option<String>,
}

fn str_of(v: &toml::Value, what: &str) -> Result<String, String> {
    v.as_str()
        .map(String::from)
        .ok_or(format!("{what}: a string was expected"))
}

impl Counters {
    /// Reads and checks a table: every unit's role and every fallback is a declared role, every `[vs]` key on either
    /// side is a declared role or a unit the table names, no role is named like a unit, and every strength lies
    /// within 0 and `max`.
    pub fn parse(text: &str, source: &str) -> Result<Counters, String> {
        let name = format!("the counter table {source}");
        let t = tables::parse(text, &name)?;
        let mut c = Counters {
            source: source.to_string(),
            max: 3.0,
            ..Counters::default()
        };
        let section = |k: &str| tables::section(&t, &name, k);
        let head = section("table")?;
        if let Some(v) = head.get("bar") {
            c.bar = str_of(v, "table.bar")?;
        }
        if let Some(v) = head.get("engine") {
            c.engine = str_of(v, "table.engine")?;
        }
        if let Some(v) = head.get("max") {
            c.max = tables::num_of(v, "table.max")?;
        }
        if c.max <= 0.0 {
            return Err(format!(
                "the counter table {source}: table.max must be above 0"
            ));
        }
        for (k, v) in &section("roles")? {
            c.roles.insert(k.clone(), str_of(v, &format!("roles.{k}"))?);
        }
        for (k, v) in &section("units")? {
            let role = str_of(v, &format!("units.{k}"))?;
            if !c.roles.contains_key(&role) {
                return Err(format!(
                    "the counter table {source}: unit {k} has the undeclared role {role}"
                ));
            }
            c.units.insert(k.clone(), role);
        }
        if let Some(r) = c.roles.keys().find(|r| c.units.contains_key(*r)) {
            return Err(format!(
                "the counter table {source}: the role {r} is named like a unit"
            ));
        }
        let fb = section("fallback")?;
        for (k, slot) in [
            ("air", &mut c.fallback_air),
            ("defence", &mut c.fallback_defence),
            ("combat", &mut c.fallback_combat),
        ] {
            if let Some(v) = fb.get(k) {
                let role = str_of(v, &format!("fallback.{k}"))?;
                if !c.roles.contains_key(&role) {
                    return Err(format!(
                        "the counter table {source}: fallback.{k} names the undeclared role {role}"
                    ));
                }
                *slot = Some(role);
            }
        }
        let known = |k: &str| c.roles.contains_key(k) || c.units.contains_key(k);
        let mut vs = BTreeMap::new();
        for (ours, row) in &section("vs")? {
            if !known(ours) {
                return Err(format!(
                    "the counter table {source}: [vs.{ours}] names neither a role nor a unit of the table"
                ));
            }
            let toml::Value::Table(row) = row else {
                return Err(format!(
                    "the counter table {source}: [vs.{ours}] must be a table"
                ));
            };
            let mut out = BTreeMap::new();
            for (theirs, v) in row {
                if !known(theirs) {
                    return Err(format!(
                        "the counter table {source}: vs.{ours}.{theirs} names neither a role nor a unit of the table"
                    ));
                }
                let s = tables::num_of(v, &format!("vs.{ours}.{theirs}"))?;
                if !(0.0..=c.max).contains(&s) {
                    return Err(format!(
                        "the counter table {source}: vs.{ours}.{theirs} = {s} lies outside 0 to {}",
                        c.max
                    ));
                }
                out.insert(theirs.clone(), s);
            }
            vs.insert(ours.clone(), out);
        }
        c.vs = vs;
        Ok(c)
    }

    /// The table built into the host.
    pub fn builtin() -> Result<Counters, String> {
        Counters::parse(BUILTIN, "built-in")
    }

    /// A type's role: the table's, else the fallback of its definition (none for an unarmed type).
    pub fn role_of<'a>(&'a self, d: &DefMsg) -> Option<&'a str> {
        if let Some(r) = self.units.get(&d.name) {
            return Some(r);
        }
        if d.weapons == 0 {
            return None;
        }
        let fb = if d.air {
            &self.fallback_air
        } else if d.speed > 0.0 {
            &self.fallback_combat
        } else {
            &self.fallback_defence
        };
        fb.as_deref()
    }

    /// How strongly a type of ours answers an enemy type, from 0 to `max`: the most specific entry of the table.
    pub fn strength(&self, ours: &DefMsg, theirs: &DefMsg) -> f64 {
        let our_role = self.role_of(ours);
        let their_role = self.role_of(theirs);
        for o in [Some(ours.name.as_str()), our_role].into_iter().flatten() {
            let Some(row) = self.vs.get(o) else { continue };
            for t in [Some(theirs.name.as_str()), their_role]
                .into_iter()
                .flatten()
            {
                if let Some(s) = row.get(t) {
                    return *s;
                }
            }
        }
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str, weapons: i64, speed: f64, air: bool) -> DefMsg {
        DefMsg {
            name: name.into(),
            weapons,
            speed,
            air,
            ..DefMsg::default()
        }
    }

    const SMALL: &str = r#"
[table]
bar = "test"
max = 3
[roles]
fast = "a raider"
slow = "artillery"
flyer = "air"
tower = "a tower"
[units]
dart = "fast"
lob = "slow"
[fallback]
air = "flyer"
defence = "tower"
[vs.fast]
slow = 3
fast = 1
[vs.dart]
lob = 2
[vs.slow]
tower = 3
"#;

    #[test]
    fn the_most_specific_entry_wins_and_the_rest_is_zero() {
        let c = Counters::parse(SMALL, "test").unwrap();
        let dart = def("dart", 1, 100.0, false);
        let lob = def("lob", 1, 40.0, false);
        let other_slow = def("mortar", 1, 40.0, false);
        // Unit against unit beats role against role.
        assert_eq!(c.strength(&dart, &lob), 2.0);
        // A mobile armed type the table does not name: no combat fallback in this table, so no role, so 0.
        assert_eq!(c.strength(&dart, &other_slow), 0.0);
        assert_eq!(c.strength(&dart, &dart), 1.0);
        // An immobile armed unnamed type falls back to `tower`; an unarmed one has no role.
        let wall = def("wall", 0, 0.0, false);
        let gun = def("gun", 1, 0.0, false);
        assert_eq!(c.role_of(&gun), Some("tower"));
        assert_eq!(c.role_of(&wall), None);
        assert_eq!(c.strength(&lob, &gun), 3.0);
        assert_eq!(c.strength(&lob, &wall), 0.0);
        assert_eq!(c.role_of(&def("bird", 1, 200.0, true)), Some("flyer"));
    }

    #[test]
    fn a_bad_table_is_refused_with_its_reason() {
        let bad =
            |from: &str, to: &str| Counters::parse(&SMALL.replace(from, to), "test").unwrap_err();
        assert!(bad("lob = \"slow\"", "lob = \"heavy\"").contains("undeclared role heavy"));
        assert!(bad("slow = 3\nfast = 1", "slow = 4\nfast = 1").contains("outside 0 to 3"));
        assert!(bad("[vs.dart]", "[vs.nobody]").contains("neither a role nor a unit"));
        assert!(bad("defence = \"tower\"", "defence = \"wall\"").contains("undeclared role wall"));
        assert!(bad("dart = \"fast\"", "dart = \"fast\"\nfast = \"slow\"")
            .contains("named like a unit"));
    }
}
