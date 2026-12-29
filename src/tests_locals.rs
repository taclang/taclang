//! Local names (`locals.rs`): a form with a `with` clause loads as the same text written with queries of its own names.
//! The expectations are those texts, their names mapped as the text converter maps them (`dump::FormsMap`).

use super::tests_util::numbered;
use crate::dump::{forms_text, FormsMap};
use crate::{parse_all, Parsed};

const BIND: &str = "binding t {\n  default scope any;\n  default cycle t.think_s;\n  default orient {};\n  default decide {};\n  default act {};\n  default assess {};\n  default wants none;\n  param t.think_s;\n}\n";

fn load(files: &[&str]) -> Vec<Parsed> {
    parse_all(&numbered(files))
}

fn print_of(text: &str, map: &[(&str, &str, &[usize])]) -> String {
    let p = load(&[BIND, text]);
    for x in &p {
        if let Err(e) = &x.form {
            panic!("{}: {}\n{text}", e.line, e.msg);
        }
    }
    let map: FormsMap = map
        .iter()
        .map(|(old, new, order)| (old.to_string(), (new.to_string(), order.to_vec())))
        .collect();
    forms_text(&p, &map)
}

fn same(short: &str, long: &str, map: &[(&str, &str, &[usize])]) {
    assert_eq!(print_of(short, &[]), print_of(long, map));
}

fn error(text: &str) -> String {
    load(&[BIND, text])
        .into_iter()
        .find_map(|p| p.form.err().map(|e| e.msg))
        .unwrap_or_else(|| panic!("no error in:\n{text}"))
}

#[test]
fn a_query_with_two_nested_locals_is_its_helpers_written_out() {
    let short = "query q(S: point, R: elmos): bool =\n  home(S) and wet\n  with     home(P: point) = dist(P, my_start(self)) < R\n           wet tier seen kept = ground(S) < 0\n                                and home(S)\n";
    let long = "query q(S: point, R: elmos): bool =\n  q_home(S, R) and q_wet(S, R)\nquery q_home(P: point, R: elmos): bool =\n  dist(P, my_start(self)) < R\nquery q_wet(S: point, R: elmos): bool tier seen kept =\n  ground(S) < 0 and q_home(S, R)\n";
    // the hand-written helper takes (P, R); the local takes the form's R first
    same(
        short,
        long,
        &[("q_home", "q.home", &[1, 0]), ("q_wet", "q.wet", &[0, 1])],
    );
    let p = print_of(short, &[]);
    assert!(p.contains("== query q.home"), "{p}");
    assert!(p.contains("typed: R: elmos, P: point"), "{p}");
}

#[test]
fn a_loop_parameter_reaches_a_local_through_another() {
    let short = "tactic t_a(F: kind) \"t\"\n  continue while a\n  with     a = b\n           b = F != none\n";
    let long = "tactic t_a(F: kind) \"t\"\n  continue while t_first(F)\n\nquery t_first(F: kind): bool = t_second(F)\n\nquery t_second(F: kind): bool = F != none\n";
    same(
        short,
        long,
        &[("t_first", "t_a.a", &[0]), ("t_second", "t_a.b", &[0])],
    );
}

#[test]
fn a_local_is_read_in_every_kind_of_clause() {
    let short = "rule r_a \"a\"\n  each     U in mine : k(U)\n  where    L = lo\n  do       go(unit: U, at: lo) for W in mine if k(W)\n  priority P2\n  with     k(M: unit) = M != lo\n           lo: number = 1\n\n\
goal g_a \"g\"\n  each     W in mine\n  score    s(W)\n  give     by s(W) if yes\n  do       go(unit: W)\n  claims   command(W)\n  priority P1\n  with     s(M: unit): number = 1\n           yes = 2 > 1\n\n\
tactic t_a \"t\"\n  leaves   when gone(U)\n  yields   only to t_b(X) when gone(X)\n  spawn    tactic t_b(lo)\n  with     gone(M: unit) = M != none\n           lo: number = 1\n\n\
constraint c_a \"c\"\n  refuse   stop(unit: U) where bad(U)\n  priority P0\n  with     bad(M: unit) = M != none\n";
    let long = "rule r_a \"a\"\n  each     U in mine : r_k(U)\n  where    L = r_lo\n  do       go(unit: U, at: r_lo) for W in mine if r_k(W)\n  priority P2\n\nquery r_k(M: unit): bool = M != r_lo\nquery r_lo: number = 1\n\n\
goal g_a \"g\"\n  each     W in mine\n  score    g_s(W)\n  give     by g_s(W) if g_yes\n  do       go(unit: W)\n  claims   command(W)\n  priority P1\n\nquery g_s(M: unit): number = 1\nquery g_yes: bool = 2 > 1\n\n\
tactic t_a \"t\"\n  leaves   when t_gone(U)\n  yields   only to t_b(X) when t_gone(X)\n  spawn    tactic t_b(t_lo)\n\nquery t_gone(M: unit): bool = M != none\nquery t_lo: number = 1\n\n\
constraint c_a \"c\"\n  refuse   stop(unit: U) where c_bad(U)\n  priority P0\n\nquery c_bad(M: unit): bool = M != none\n";
    same(
        short,
        long,
        &[
            ("r_k", "r_a.k", &[0]),
            ("r_lo", "r_a.lo", &[]),
            ("g_s", "g_a.s", &[0]),
            ("g_yes", "g_a.yes", &[]),
            ("t_gone", "t_a.gone", &[0]),
            ("t_lo", "t_a.lo", &[]),
            ("c_bad", "c_a.bad", &[0]),
        ],
    );
}

#[test]
fn a_twins_copy_reads_the_jobs_local() {
    let text = "twin lead(Who)\n  split    is_leader\n  in       leader_loop\n  title    \"(lead) {title}\"\n  when     takes(Who)\n  do       note(unit: Who)\n\n\
goal gather \"g\"\n  twin     lead(lim)\n  each     W in {RX in workers : not is_leader(RX)}\n  score    1\n  do       go(unit: W)\n  claims   command(W)\n  priority P1\n  with     lim: number = 5\n";
    let p = print_of(text, &[]);
    let block = p
        .split("\n== ")
        .find(|b| b.starts_with("goal lead_gather\n"))
        .expect("the copy");
    assert!(block.contains("takes(gather.lim)"), "{block}");
}

#[test]
fn a_parameter_bound_again_around_a_read_is_refused() {
    let t = "tactic t_a(S: point) \"t\"\n";
    let rule = |act: &str| {
        format!("{t}\nrule r_a \"r\"\n  in       t_a\n  {act}\n  priority P2\n  with     here = S != none\n")
    };
    let want = "the local name `here` reads the parameter `S`, which is bound again here: pass it as an argument";
    assert_eq!(
        error(&rule("do       go(unit: U) for S in spots if here")),
        want
    );
    assert_eq!(
        error(&rule(
            "when     some S in spots : here\n  do       go(unit: U)"
        )),
        want
    );
}

#[test]
fn each_fault_has_its_message() {
    let rule = |locals: &str, body: &str| {
        format!("rule r_a \"a\"\n  do       go(unit: U) for U in mine if {body}\n  priority P2\n  with     {locals}\n")
    };
    assert_eq!(
        error(&rule("a = 1 > 0\n           a = 2 > 0", "a")),
        "rule r_a has two local names `a`"
    );
    assert_eq!(
        error(&format!(
            "query home: bool = 1 > 0\n{}",
            rule("home = 2 > 0", "home")
        )),
        "the local name `home` of rule r_a is also a query (f1.tacl:1): choose another"
    );
    assert_eq!(
        error("query x(S: point): bool = a\n  with     a = S != none\n           S = 1 > 0\n"),
        "the local name `S` is also a parameter of query x"
    );
    assert_eq!(
        error(&rule("U = 2 > 0", "U")),
        "the local name `U` is also a parameter of rule r_a"
    );
    assert_eq!(
        error(&format!(
            "{}rule r_b \"b\"\n  do       go(unit: U) for U in mine if r_a.a\n  priority P2\n",
            rule("a = 1 > 0", "a")
        )),
        "r_a.a is a local name of rule r_a: only that form reads it"
    );
    assert_eq!(
        error(&rule("a = 1 > 0\n           b = 2 > 0", "a")),
        "the local name `b` of rule r_a is never read"
    );
    assert_eq!(
        error("query q: bool = 1 > 0\noverride query q: bool = a\n  with     a = 2 > 0\n"),
        "a form with local names cannot be overridden: write its helpers as queries"
    );
    assert_eq!(
        error("rule r_a \"a\"\n  do       go(unit: U) for U in mine if go\n  priority P2\n  with     go = 1 > 0\n"),
        "the local name `go` stands in a clause that takes none (rule r_a)"
    );
    let late =
        error("rule r_a \"a\"\n  do       go(unit: U) if a\n  with     a = 1 > 0\n  priority P2\n");
    assert!(late.starts_with("`with` is a form's last clause"), "{late}");
}

#[test]
fn a_local_costs_what_its_global_twin_costs() {
    let body = "(count over P in pieces() : P.worth > 0) + (count over P in others() : P.worth > 1) + (count over P in pieces() : P.busy)";
    let budget = |extra: &str| -> Vec<String> {
        crate::tests_queries::found(extra, crate::check::Sev::Warning)
            .into_iter()
            .filter(|w| w.starts_with("check 68"))
            .collect()
    };
    let local = budget(&format!("query top: 1 = h\n  with     h: 1 = {body}\n"));
    let global = budget(&format!("query top_h: 1 = {body}\nquery top: 1 = top_h\n"));
    assert!(!global.is_empty());
    let mut local: Vec<String> = local.iter().map(|m| m.replace("top.h", "top_h")).collect();
    let mut global = global;
    local.sort();
    global.sort();
    assert_eq!(local, global);
}
