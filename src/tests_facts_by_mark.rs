//! `default fact by mark`: the first `mark` of a fact declares it, and the checks a declaration gave come from the marks.
//! The expectations are the same texts with the facts declared.

use std::collections::BTreeMap;

use super::tests_util::{milli, numbered};
use crate::binding::Binding;
use crate::check::Sev;
use crate::compile::HostTable;
use crate::dump::forms_text;
use crate::{check_sources, parse_all, CheckEnv, Program, Source};

const HEAD: &str = "  time steps 1 s;\n  default scope any;\n  default cycle t.think_s;\n  default orient {};\n  default decide {};\n  default act {};\n  default assess {};\n  default in heading;\n  param t.think_s;\n";

fn by_mark() -> String {
    format!("binding t {{\n{HEAD}  default fact by mark;\n}}\n")
}

fn declared(facts: &str) -> String {
    format!("binding t {{\n{HEAD}{facts}}}\n")
}

static TABLE: HostTable = HostTable {
    queries: &[],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["player"],
    events: &[],
    precision: milli,
    literal: milli,
};

fn sources(binding: &str, text: &str) -> Vec<Source> {
    numbered(&[binding, text])
}

fn findings(binding: &str, text: &str, extra: &[&str]) -> Vec<(Sev, String)> {
    let mut params = BTreeMap::from([("t.think_s".to_string(), 1.0)]);
    params.extend(extra.iter().map(|k| (k.to_string(), 1.0)));
    let sets = [("the data".to_string(), params)];
    let env = CheckEnv {
        params: &sets,
        host: &TABLE,
        acting_max: 1,
    };
    check_sources(&sources(binding, text), &env)
        .into_iter()
        .flat_map(|v| v.diags.into_iter().map(|d| (d.sev, d.msg)))
        .collect()
}

fn notes(text: &str, extra: &[&str]) -> Vec<(Sev, String)> {
    findings(&by_mark(), text, extra)
        .into_iter()
        .filter(|(_, m)| m.contains("the note") || m.contains("the fact"))
        .collect()
}

fn facts_of(binding: &str, text: &str) -> (Vec<(String, usize)>, String) {
    let p = parse_all(&sources(binding, text));
    let forms: Vec<_> = p.iter().map(|x| x.form.as_ref().expect("a form")).collect();
    let b = Binding::from_forms(forms.into_iter());
    (
        b.facts
            .iter()
            .map(|(n, d)| (n.clone(), d.args.len()))
            .collect(),
        forms_text(&p, &Default::default()),
    )
}

const LOOP: &str = "tactic one \"1\"\n\n";

fn rule(name: &str, body: &str) -> String {
    format!("rule {name} \"r\"\n  {body}\n  priority P2\n\n")
}

#[test]
fn a_marked_fact_loads_as_the_declared_one() {
    let text = format!(
        "{LOOP}{}{}",
        rule(
            "r_a",
            "do       mark zed(2, 3) for 10 s; mark alone() for match"
        ),
        rule(
            "r_b",
            "when     zed(2, 3) and alone()\n  do       mark believed_b(1) for 10 s"
        )
    );
    let a = facts_of(&by_mark(), &text);
    let b = facts_of(
        &declared("  fact zed(any, any);\n  fact alone();\n  fact believed_b(any);\n"),
        &text,
    );
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    assert_eq!(
        a.0,
        [
            ("alone".to_string(), 0),
            ("believed_b".to_string(), 1),
            ("zed".to_string(), 2)
        ]
    );
    assert!(
        facts_of(&declared(""), &text).0.is_empty(),
        "no default, no fact by mark"
    );
}

#[test]
fn a_fact_no_form_marks_is_refused_where_it_is_read() {
    let text = format!(
        "{LOOP}{}",
        rule("r_a", "when     gone()\n  do       mark there() for match")
    );
    let got = findings(&by_mark(), &text, &[]);
    assert!(
        got.iter().any(|(s, m)| *s == Sev::Error
            && m == "unknown query `gone`: not declared by the binding and no form marks it"),
        "{got:?}"
    );
}

#[test]
fn two_marks_with_another_number_of_arguments_are_refused() {
    let text = format!(
        "{LOOP}{}{}{}",
        rule("r_a", "do       mark x(1) for 10 s"),
        rule("r_b", "do       mark x(1, 2) for 10 s"),
        rule("r_c", "when     x(1)\n  do       mark x(1) for 10 s")
    );
    let got = notes(&text, &[]);
    assert_eq!(
        got,
        [(
            Sev::Error,
            "the fact `x` is marked with 2 arguments here and with 1 at f1.tacl:4".to_string()
        )]
    );
}

#[test]
fn a_note_nobody_reads_is_warned_of_unless_a_parameter_names_it() {
    let text = format!(
        "{LOOP}{}",
        rule("r_a", "do       mark idle_note() for 10 s")
    );
    assert_eq!(
        notes(&text, &[]),
        [(
            Sev::Warning,
            "the note `idle_note` is set and never read".to_string()
        )]
    );
    assert!(notes(&text, &["t.keep_mark_idle_note"]).is_empty());
}

#[test]
fn one_check_and_one_lowering_say_what_check_sources_says() {
    let params = BTreeMap::from([("t.think_s".to_string(), 1.0)]);
    let idle = format!(
        "{LOOP}{}",
        rule("r_a", "do       mark idle_note() for match")
    );
    let wrong = format!(
        "{LOOP}{}{}",
        rule("r_a", "do       mark x(1) for match"),
        rule("r_b", "do       mark x(1, 1) for match")
    );
    for (text, refused) in [(&idle, false), (&wrong, true)] {
        let sets = [("the data".to_string(), params.clone())];
        let env = CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        };
        // the cycle's parameter typed as a time, so that the clean text compiles (the neighbouring tests read only the
        // findings about notes and facts)
        let timed = by_mark().replace("param t.think_s;", "param t.think_s: number s;");
        let texts = sources(&timed, text);
        let verdicts = check_sources(&texts, &env);
        let said = |sev: Sev| -> Vec<String> {
            verdicts
                .iter()
                .flat_map(|v| {
                    v.diags
                        .iter()
                        .filter(move |d| d.sev == sev)
                        .map(move |d| format!("{}:{}: {}", v.path, d.line, d.msg))
                })
                .collect()
        };
        match Program::compile_warned(&texts, &params, &TABLE, 1) {
            Ok((_, warnings)) => {
                assert!(!refused && said(Sev::Error).is_empty());
                assert!(!warnings.is_empty());
                assert_eq!(warnings, said(Sev::Warning));
                // `check_sources` still says of each form that checks clean whether it runs
                assert!(verdicts
                    .iter()
                    .any(|v| v.name.as_deref() == Some("r_a") && v.runs.is_some()));
            }
            Err(errors) => {
                assert!(refused, "{errors:?}");
                assert_eq!(errors, said(Sev::Error));
            }
        }
    }
}

#[test]
fn a_note_over_before_it_is_read_is_warned_of() {
    let text = |lasts: &str, cond: &str| {
        format!(
            "{LOOP}{}{}",
            rule("r_a", &format!("do       mark p() for {lasts}")),
            rule(
                "r_b",
                &format!("when     {cond}\n  do       mark q() for match")
            )
        )
    };
    let over = |v: Vec<(Sev, String)>| {
        v.into_iter()
            .filter(|(_, m)| m.contains("`p`"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        over(notes(&text("1 s", "p()"), &[])),
        [(
            Sev::Warning,
            "the note `p` lasts 1 s and is read every 1 s: it is over before anybody reads it"
                .to_string()
        )]
    );
    assert!(over(notes(&text("10 s", "p()"), &[])).is_empty());
    assert!(over(notes(&text("match", "p()"), &[])).is_empty());
    assert!(over(notes(&text("1 s", "since(p()) < 5 s"), &[])).is_empty());
}
