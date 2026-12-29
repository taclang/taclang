//! What the crate's tests share: the sources of a check, its findings as text, the two ways a host rounds, and the
//! methods of a host that answers nothing.

use std::collections::BTreeMap;

use super::binding::Dim;
use super::check::Sev;
use super::compile::{HostTable, MILLI};
use super::dump::forms_text;
use super::{check_sources, parse_all, CheckEnv, Source};

/// Parameters from their (key, value) pairs.
pub(crate) fn numbers(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// One file of a check's sources.
pub(crate) fn source(path: impl Into<String>, text: &str) -> Source {
    Source {
        path: path.into(),
        text: text.into(),
        first_line: 1,
    }
}

/// Sources from their (path, text) pairs.
pub(crate) fn files(files: &[(&str, &str)]) -> Vec<Source> {
    files.iter().map(|(p, t)| source(*p, t)).collect()
}

/// A binding and one text.
pub(crate) fn two(binding: &str, text: &str) -> Vec<Source> {
    files(&[("binding.tacl", binding), ("rules.tacl", text)])
}

/// Sources named by their place: `f0.tacl`, `f1.tacl`, ...
pub(crate) fn numbered(texts: &[&str]) -> Vec<Source> {
    texts
        .iter()
        .enumerate()
        .map(|(i, t)| source(format!("f{i}.tacl"), t))
        .collect()
}

/// A host that rounds every number to thousandths.
pub(crate) fn milli(_: &Dim, v: f64) -> i64 {
    (v * MILLI as f64).round() as i64
}

/// As `milli`, but with time in whole steps of 50 ms.
pub(crate) fn steps_50(d: &Dim, v: f64) -> i64 {
    if *d == Dim::of("time") {
        (v * 20.0).round() as i64 * MILLI
    } else {
        milli(d, v)
    }
}

/// The findings of one severity over the sources with the toy data, each as "check N: message".
pub(crate) fn findings(
    sources: &[Source],
    params: BTreeMap<String, f64>,
    host: &HostTable,
    acting_max: u8,
    sev: Sev,
) -> Vec<String> {
    let sets = [("the toy data".to_string(), params)];
    let env = CheckEnv {
        params: &sets,
        host,
        acting_max,
    };
    check_sources(sources, &env)
        .iter()
        .flat_map(|v| {
            v.diags.iter().filter(|d| d.sev == sev).map(|d| {
                format!(
                    "{}{}",
                    d.check.map_or(String::new(), |c| format!("check {c}: ")),
                    d.msg
                )
            })
        })
        .collect()
}

/// One of the findings holds `what`.
#[track_caller]
pub(crate) fn has(findings: &[String], what: &str) {
    assert!(
        findings.iter().any(|m| m.contains(what)),
        "expected a finding with `{what}` in {findings:?}"
    );
}

/// There is no finding.
#[track_caller]
pub(crate) fn clean(findings: &[String]) {
    assert!(
        findings.is_empty(),
        "expected no finding, found {findings:?}"
    );
}

/// The files' forms written out; a parse error stops the test.
pub(crate) fn print_of(texts: &[&str]) -> String {
    let p = parse_all(&numbered(texts));
    for x in &p {
        if let Err(e) = &x.form {
            panic!("{}: {}\n{}", e.line, e.msg, texts.join("\n"));
        }
    }
    forms_text(&p, &Default::default())
}

/// The methods of `Host` that a test host answers with nothing, by name: `not_asked!(field, fact, now, instance);`.
macro_rules! not_asked {
    ($($method:ident),+) => {
        $(not_asked!(@ $method);)+
    };
    (@ field) => {
        fn field(&self, _: &crate::compile::Val, _: u16) -> Result<crate::compile::Val, String> {
            Ok(crate::compile::Val::None)
        }
    };
    (@ fact) => {
        fn fact(&self, _: u16, _: &[crate::compile::Val]) -> Result<crate::compile::Val, String> {
            Ok(crate::compile::Val::Bool(false))
        }
    };
    (@ now) => {
        fn now(&self) -> i64 {
            0
        }
    };
    (@ instance) => {
        fn instance(&self, _: &str, _: &crate::compile::Val) -> (bool, Option<i64>) {
            (false, None)
        }
    };
}
pub(crate) use not_asked;
