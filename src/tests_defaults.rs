//! The clauses a text may leave out (`defaults.rs`): a text without them loads as the text that writes them. The
//! expectations are the written-out texts.

use super::tests_util::{numbered, print_of};
use crate::binding::Binding;
use crate::dump::forms_text;
use crate::{parse_all, Parsed};

const DEFAULTS: &str = "binding t {\n  default scope any;\n  default cycle t.think_s;\n  default wants none;\n  default orient {};\n  default decide {};\n  default act {};\n  default assess {};\n  default weights {};\n  default in heading;\n  param t.think_s;\n}\n";
const PLAIN: &str = "binding t {\n  param t.think_s;\n}\n";

fn load(files: &[&str]) -> Vec<Parsed> {
    parse_all(&numbered(files))
}

fn errors(files: &[&str]) -> Vec<String> {
    load(files)
        .into_iter()
        .filter_map(|p| p.form.err().map(|e| e.msg))
        .collect()
}

fn same(short: &[&str], long: &[&str]) {
    assert_eq!(print_of(short), print_of(long));
}

const SHORT: &str = "rule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P2\n\n\
goal g_a \"g\"\n  score    1\n  priority P1\n\n\
constraint c_a \"c\"\n  refuse   stop(unit: U)\n  priority P0\n\n\
tactic t_a \"t\"\n  runs     r_a\n\n\
campaign c_b \"c\"\n  cycle    t.think_s\n\n\
strategy s_a \"s\"\n  goals\n    g1: 1\n";
const LONG: &str = "rule r_a \"a\"\n  scope    any\n  do       stop(unit: U) for U in mine\n  priority P2\n\n\
goal g_a \"g\"\n  scope    any\n  score    1\n  wants    none\n  priority P1\n\n\
constraint c_a \"c\"\n  scope    any\n  refuse   stop(unit: U)\n  priority P0\n\n\
tactic t_a \"t\"\n  scope    any\n  cycle    t.think_s\n  orient {}\n  decide {}\n  act {}\n  assess {}\n  runs     r_a\n\n\
campaign c_b \"c\"\n  scope    any\n  cycle    t.think_s\n  orient {}\n  decide {}\n  act {}\n  assess {}\n\n\
strategy s_a \"s\"\n  scope    any\n  cycle    t.think_s\n  orient {}\n  decide {}\n  act {}\n  assess {}\n  goals\n    g1: 1\n  weights {}\n";

#[test]
fn a_form_without_its_clauses_loads_as_the_written_one() {
    // `r_a` is in `t_a`'s runs: it stands below no heading here (all loops stand after it)
    same(&[DEFAULTS, SHORT], &[DEFAULTS, LONG]);
}

#[test]
fn a_written_clause_stays() {
    let t = "tactic t_a \"t\"\n  cycle    t.micro_s\n";
    let p = print_of(&[DEFAULTS, t]);
    assert!(p.contains("t.micro_s"), "{p}");
    assert!(!p.contains("t.think_s\"]"), "{p}");
}

#[test]
fn without_the_default_lines_the_message_is_todays() {
    let e = errors(&[
        PLAIN,
        "rule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P2\n",
    ]);
    assert_eq!(e, ["a rule form needs `scope`"]);
}

#[test]
fn a_default_is_written_once_and_known() {
    let e = errors(&["binding t {\n  default scope any;\n  default scope any;\n}\n"]);
    assert_eq!(e, ["the default `scope` is declared twice"]);
    let e = errors(&["binding t {\n  default priority P1;\n}\n"]);
    assert_eq!(e, ["a default is `scope`, `cycle`, `wants`, `orient`, `decide`, `act`, `assess`, `weights`, `in heading` or `fact by mark`, found `priority`"]);
}

#[test]
fn continue_while_stands_for_the_assess_block() {
    let short = "tactic t_a \"t\"\n  continue while alive\n";
    let long = "tactic t_a \"t\"\n  assess\n    continue while alive\n";
    same(&[DEFAULTS, short], &[DEFAULTS, long]);
    let both = "tactic t_a \"t\"\n  assess\n    continue while alive\n  continue while dead\n";
    assert_eq!(
        errors(&[DEFAULTS, both]),
        ["a loop has either `assess` or `continue while` of its own"]
    );
}

#[test]
fn a_lone_declaration_is_the_bindings_own() {
    let lone =
        "enum side { left, right };\n\nfact seen_at(kind);\n\nparam t.far\n\nenum more { up };\n";
    let inside = "binding t {\n  enum side { left, right };\n  fact seen_at(kind);\n  param t.far;\n  enum more { up };\n}\n";
    let of = |files: &[&str]| {
        let p = load(files);
        let forms: Vec<_> = p.iter().map(|x| x.form.as_ref().expect("a form")).collect();
        let b = Binding::from_forms(forms.into_iter());
        (
            b.enum_order.clone(),
            b.enum_code("right"),
            b.enum_code("up"),
            b.facts.keys().cloned().collect::<Vec<_>>(),
            b.params.iter().map(|p| p.0.clone()).collect::<Vec<_>>(),
            b.names.len(),
        )
    };
    let a = of(&[PLAIN, lone]);
    let b = of(&[PLAIN, inside]);
    assert_eq!(a.0, b.0);
    assert_eq!((a.1, a.2, &a.3, &a.4), (b.1, b.2, &b.3, &b.4));
    assert_eq!(a.5, 1, "a lone declaration names no binding");
}

#[test]
fn a_rule_stands_in_the_nearer_loop_heading_above() {
    let short = "tactic one \"1\"\n\nrule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P2\n\ntactic two \"2\"\n\nrule r_b \"b\"\n  do       stop(unit: U) for U in mine\n  priority P2\n\ngoal g_b \"g\"\n  score    1\n  priority P1\n";
    let long = "tactic one \"1\"\n\nrule r_a \"a\"\n  in       one\n  do       stop(unit: U) for U in mine\n  priority P2\n\ntactic two \"2\"\n\nrule r_b \"b\"\n  in       two\n  do       stop(unit: U) for U in mine\n  priority P2\n\ngoal g_b \"g\"\n  in       two\n  score    1\n  priority P1\n";
    same(&[DEFAULTS, short], &[DEFAULTS, long]);
}

#[test]
fn a_form_that_a_runs_names_stays_where_runs_put_it() {
    let short = "tactic one \"1\"\n\ngoal g_a \"g\"\n  score    1\n  priority P1\n\ntactic two \"2\"\n  runs     g_a\n";
    let p = print_of(&[DEFAULTS, short]);
    assert!(!p.contains("In("), "{p}");
    let rest = "tactic one \"1\"\n\nrule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P2\n\ntactic two \"2\"\n  runs     rest\n";
    let p = print_of(&[DEFAULTS, rest]);
    assert!(!p.contains("In("), "{p}");
    let above = "tactic one \"1\"\n";
    let below = "rule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P2\n";
    let p = print_of(&[DEFAULTS, above, below]);
    assert!(!p.contains("In("), "a heading of another file: {p}");
}

#[test]
fn a_loops_rules_gives_the_priority_below_it() {
    let short = "tactic one \"1\"\n  rules    P3\n  runs     r_a\n\nrule r_a \"a\"\n  do       stop(unit: U) for U in mine\n\nrule r_b \"b\"\n  do       stop(unit: U) for U in mine\n  priority P1\n\ngoal g_c \"g\"\n  score    1\n";
    let long = "tactic one \"1\"\n  runs     r_a\n\nrule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  priority P3\n\nrule r_b \"b\"\n  in       one\n  do       stop(unit: U) for U in mine\n  priority P1\n\ngoal g_c \"g\"\n  in       one\n  score    1\n  priority P3\n";
    same(&[DEFAULTS, short], &[DEFAULTS, long]);
}

#[test]
fn rules_is_a_loops_and_written_once() {
    let e = errors(&[
        DEFAULTS,
        "rule r_a \"a\"\n  do       stop(unit: U) for U in mine\n  rules    P3\n  priority P2\n",
    ]);
    assert_eq!(e, ["the clause `rules` stands in a loop"]);
    let e = errors(&[DEFAULTS, "tactic one \"1\"\n  rules    P3\n  rules    P3\n"]);
    assert_eq!(
        e,
        ["`rules` written twice (each clause once unless repeatable)"]
    );
}

#[test]
fn a_twins_copy_stands_in_the_twins_loop() {
    let decl = "twin lead(Who)\n  split    is_leader\n  in       leader_loop\n  title    \"(lead) {title}\"\n\n";
    let job = "tactic one \"1\"\n\ngoal gather \"g\"\n  twin     lead\n  each     W in {RX in workers : not is_leader(RX)}\n  score    1\n  do       go(unit: W)\n  claims   command(W)\n  priority P1\n";
    let p = load(&[DEFAULTS, decl, job]);
    let text = forms_text(&p, &Default::default());
    let block = |name: &str| {
        let start = text.find(&format!("== goal {name}\n")).expect("the goal");
        let rest = &text[start + 3..];
        rest[..rest.find("\n== ").unwrap_or(rest.len())].to_string()
    };
    assert!(block("gather").contains("In(\"one\")"), "{text}");
    assert!(
        block("lead_gather").contains("In(\"leader_loop\")"),
        "{text}"
    );
}
