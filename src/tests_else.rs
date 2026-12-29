//! `A else B` in a value, and one `refuse` for several commands. The expectations are the same texts written out.

use super::tests_util::{self, numbered};
use crate::ast::{Action, C};
use crate::{parse_all, Parsed};

const BIND: &str = "binding t {\n  default scope any;\n  param t.think_s;\n}\n";

fn load(text: &str) -> Vec<Parsed> {
    parse_all(&numbered(&[BIND, text]))
}

fn print_of(text: &str) -> String {
    tests_util::print_of(&[BIND, text])
}

fn error(text: &str) -> String {
    load(text)
        .into_iter()
        .find_map(|p| p.form.err().map(|e| e.msg))
        .unwrap_or_else(|| panic!("no error in:\n{text}"))
}

#[test]
fn else_is_the_arms_written_out() {
    let short = "query two(P: point): point = a(P) else b(P)\n\n\
query three(P: point): point =\n  a(P)\n  else b(P)\n  else c(P)\n\n\
rule r_a \"a\"\n  where    L = a(x) else b(x)\n  do       go(unit: U, at: (L else home))\n  priority P2\n";
    let long = "query two(P: point): point = a(P) if a(P) != none; b(P) otherwise\n\n\
query three(P: point): point =\n  a(P) if a(P) != none;\n  b(P) if b(P) != none;\n  c(P) otherwise\n\n\
rule r_a \"a\"\n  where    L = a(x) if a(x) != none; b(x) otherwise\n  do       go(unit: U, at: (L if L != none; home otherwise))\n  priority P2\n";
    assert_eq!(print_of(short), print_of(long));
}

#[test]
fn a_local_value_takes_else() {
    let short = "rule r_a \"a\"\n  do       go(unit: U, at: p)\n  priority P2\n  with     p: point = a(x) else home\n";
    let long = "rule r_a \"a\"\n  do       go(unit: U, at: p)\n  priority P2\n  with     p: point = (a(x) if a(x) != none; home otherwise)\n";
    assert_eq!(print_of(short), print_of(long));
}

#[test]
fn the_actions_else_is_as_before() {
    let p =
        load("rule r_a \"a\"\n  do       go(unit: U) if k(U) else stop(unit: U)\n  priority P2\n");
    let f = p[1].form.as_ref().expect("a rule");
    let otherwise = f.clauses.iter().find_map(|c| match &c.c {
        C::Do(a) => a.otherwise.as_deref(),
        _ => None,
    });
    assert!(
        matches!(otherwise, Some(Action::Call { name, .. }) if name == "stop"),
        "{f:?}"
    );
}

#[test]
fn one_refuse_of_three_commands_is_three() {
    let short = "constraint mh_keep \"a held unit takes no order\"\n  refuse   move_to, fight_to, stop(unit: U) where held(U)\n  priority P0\n";
    let long = "constraint mh_keep \"a held unit takes no order\"\n  refuse   move_to(unit: U) where held(U)\n  refuse   fight_to(unit: U) where held(U)\n  refuse   stop(unit: U) where held(U)\n  priority P0\n";
    assert_eq!(print_of(short), print_of(long));
    let p = load(short);
    let refused: Vec<&str> = p[1]
        .form
        .as_ref()
        .expect("a constraint")
        .clauses
        .iter()
        .filter_map(|c| match &c.c {
            C::Refuse { action, .. } => Some(action.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(refused, ["move_to", "fight_to", "stop"]);
}

#[test]
fn each_fault_has_its_message() {
    let either = "write either `else` or arms with `if` and `otherwise`";
    for value in [
        "a else b if c; d otherwise",
        "a else b otherwise",
        "a if c else b",
        "a if c; b else d",
    ] {
        assert_eq!(
            error(&format!("query q: point = {value}\n")),
            either,
            "{value}"
        );
    }
    assert_eq!(
        error("constraint c \"c\"\n  refuse   stop, go, stop(unit: U)\n  priority P0\n"),
        "`refuse` names `stop` twice"
    );
}
