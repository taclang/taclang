// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading the TOML tables (kinds, counters, water, nuclear missiles, arcs). `name` is what a refusal calls the table.

/// Parses a table.
pub fn parse(text: &str, name: &str) -> Result<toml::Table, String> {
    text.parse().map_err(|e| format!("{name}: {e}"))
}

/// The section `[k]` of a table: empty where absent, refused where it is no table.
pub fn section(t: &toml::Table, name: &str, k: &str) -> Result<toml::Table, String> {
    match t.get(k) {
        Some(toml::Value::Table(s)) => Ok(s.clone()),
        None => Ok(toml::Table::new()),
        Some(_) => Err(format!("{name}: [{k}] must be a table")),
    }
}

/// A number, written whole or with a point.
pub fn num_of(v: &toml::Value, what: &str) -> Result<f64, String> {
    match v {
        toml::Value::Integer(i) => Ok(*i as f64),
        toml::Value::Float(f) => Ok(*f),
        _ => Err(format!("{what}: a number was expected")),
    }
}
