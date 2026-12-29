//! `rows A .. B` (`rows.rs`). The expectations are the same texts written out.

use super::tests_util::{self, numbered};
use crate::{parse_all, Parsed};

const BIND: &str = "binding t {\n  param t.think_s;\n}\n";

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
fn a_form_of_rows_is_the_forms_written_out() {
    let short = "rows 9 .. 11 query cs#(B: own_unit): bool =\n  slot(B, param_kind(t.def_c#_kind), t.def_c#_aa)\n  and c#_on\n";
    let long = "query cs9(B: own_unit): bool =\n  slot(B, param_kind(t.def_c9_kind), t.def_c9_aa)\n  and c9_on\n\
query cs10(B: own_unit): bool =\n  slot(B, param_kind(t.def_c10_kind), t.def_c10_aa)\n  and c10_on\n\
query cs11(B: own_unit): bool =\n  slot(B, param_kind(t.def_c11_kind), t.def_c11_aa)\n  and c11_on\n";
    assert_eq!(print_of(short), print_of(long));
    let p = load(short);
    let lines: Vec<u32> = p[1..].iter().map(|x| x.line).collect();
    assert_eq!(lines, [1, 1, 1], "every copy keeps the line of its `rows`");
}

#[test]
fn an_arm_of_rows_is_the_arms_written_out() {
    let short = "query q(B: own_unit): kind =\n  rows 1 .. 3: param_kind(t.def_c#_kind) if cs#(B);\n  t.last otherwise\n\n\
query r(B: own_unit): number = sum_of((rows 1 .. 2: # if cs#(B); 0 otherwise), #s)\n";
    let long = "query q(B: own_unit): kind =\n  param_kind(t.def_c1_kind) if cs1(B);\n  param_kind(t.def_c2_kind) if cs2(B);\n  param_kind(t.def_c3_kind) if cs3(B);\n  t.last otherwise\n\n\
query r(B: own_unit): number = sum_of((1 if cs1(B); 2 if cs2(B); 0 otherwise), 3 s)\n";
    // (the second query's lone `#s` stands outside its arm)
    assert_eq!(error(short), "# stands only below `rows A .. B`");
    let short = short.replace("#s)", "3 s)");
    assert_eq!(print_of(&short), print_of(long));
}

#[test]
fn a_parameter_called_rows_is_as_before() {
    let p = load("query q(rows: number): number = rows + 1\n");
    assert!(p[1].form.is_ok(), "{:?}", p[1].form);
}

#[test]
fn each_fault_has_its_message() {
    let numbers = "rows wants two whole numbers, the smaller first, at most 100 rows";
    let same = "the rows are all the same: nothing in them has a #";
    assert_eq!(
        error("query q: number = a#\n"),
        "# stands only below `rows A .. B`"
    );
    for head in [
        "rows 3 .. 1",
        "rows 1 .. 101",
        "rows 1.5 .. 3",
        "rows 1 3",
        "rows",
    ] {
        assert_eq!(
            error(&format!("{head} query q#: number = #\n")),
            numbers,
            "{head}"
        );
    }
    assert_eq!(
        error("query q: number = rows 2 .. 1: a# if b; 0 otherwise\n"),
        numbers
    );
    assert_eq!(error("rows 1 .. 3 query q: number = 1\n"), same);
    assert_eq!(
        error("query q: number = rows 1 .. 3: a if b; 0 otherwise\n"),
        same
    );
}
