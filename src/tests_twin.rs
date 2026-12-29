//! Twins (`twin.rs`): a job with a `twin` clause parses exactly as the job with its copies written out by hand. The
//! expectations are the hand-written copies themselves (a job J, its copy for the subset placed in another loop right
//! after it, the split test flipped and the weighing added to its `when`, and the copy that declines and notes why);
//! every comparison is of the parsed forms, line numbers aside.

use super::tests_util::files;
use crate::ast::{Form, FormKind};
use crate::{parse_all, Parsed, Source};

fn src(text: &str) -> Vec<Source> {
    files(&[("t.tacl", text)])
}

/// The forms' debug text without its line numbers.
fn shape(f: &Form) -> String {
    crate::compile::without_lines(&format!("{f:?}"))
}

fn forms(p: &[Parsed]) -> Vec<&Form> {
    p.iter()
        .map(|x| {
            x.form
                .as_ref()
                .unwrap_or_else(|e| panic!("{}: {}", e.line, e.msg))
        })
        .collect()
}

fn names(p: &[Parsed]) -> Vec<String> {
    forms(p).iter().map(|f| f.name.clone()).collect()
}

fn same(generated: &str, by_hand: &str) {
    let a = parse_all(&src(generated));
    let b = parse_all(&src(by_hand));
    assert_eq!(names(&a), names(&b));
    for (x, y) in forms(&a).iter().zip(forms(&b).iter()) {
        assert_eq!(shape(x), shape(y), "{}", x.name);
    }
}

const DECL: &str = "twin lead(Who, Where, Work) \"the leader's share of a worker job\"\n  split    is_leader\n  in       leader_loop\n  title    \"(lead) {title}\"\n  when     lead_takes(Who, Where, Work)\n  later    \"(lead) the leader declines {job}\"\n  do       note(unit: Who, as: lead_why(Who, Where, Work), at: Where)\n\n";

/// A goal with a `when`: the copy's `when` is `(C) and take`, the declining copy's `(C) and not take`, its `do` the
/// declaration's with the job's arguments, no claims; both right after the job, before the next form.
#[test]
fn a_goal_with_a_when_expands_to_its_handwritten_copies() {
    let generated = format!(
        "{DECL}goal gather \"a worker gathers at a pile\"\n  scope    any\n  twin     lead(W, pos(X), 30 s)\n  each     W in {{RX in workers : not is_leader(RX)}} : ready(W)\n           for X in piles : near(W, X)\n  when     piles_open and not storm\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       gather(unit: W, target: X); mark busy(W) for 10 s\n  claims   command(W)\n  priority P1\n\nrule other \"the next form\"\n  scope    any\n  do       stop(unit: U) for U in workers\n  priority P2\n"
    );
    let by_hand = "goal gather \"a worker gathers at a pile\"\n  scope    any\n  each     W in {RX in workers : not is_leader(RX)} : ready(W)\n           for X in piles : near(W, X)\n  when     piles_open and not storm\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       gather(unit: W, target: X); mark busy(W) for 10 s\n  claims   command(W)\n  priority P1\n\n\
goal lead_gather \"(lead) a worker gathers at a pile\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)} : ready(W)\n           for X in piles : near(W, X)\n  when     (piles_open and not storm) and lead_takes(W, pos(X), 30 s)\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       gather(unit: W, target: X); mark busy(W) for 10 s\n  claims   command(W)\n  priority P1\n\n\
goal lead_gather_later \"(lead) the leader declines gather\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)} : ready(W)\n           for X in piles : near(W, X)\n  when     (piles_open and not storm) and not lead_takes(W, pos(X), 30 s)\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       note(unit: W, as: lead_why(W, pos(X), 30 s), at: pos(X))\n  priority P1\n\n\
rule other \"the next form\"\n  scope    any\n  do       stop(unit: U) for U in workers\n  priority P2\n";
    same(&generated, by_hand);
    let p = parse_all(&src(&generated));
    assert_eq!(
        names(&p),
        ["gather", "lead_gather", "lead_gather_later", "other"]
    );
    assert!(
        forms(&p).iter().all(|f| f.kind != FormKind::Twin),
        "the declaration is consumed"
    );
}

/// A job without a `when`: the copies get the weighing alone, before the first score (or wants, do, claims,
/// priority); a job's own `in` is replaced by the declaration's.
#[test]
fn a_job_without_a_when_gets_the_weighing_before_its_score() {
    let generated = format!(
        "{DECL}goal mend \"a worker mends a wall\"\n  scope    any\n  in       work_loop\n  twin     lead(W, pos(X), mend_s(W, X))\n  each     W in {{RX in workers : not is_leader(RX)}}\n           for X in walls : hurt(X)\n  where    T = kind_of(X)\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       mend(unit: W, target: X)\n  claims   command(W)\n  priority P1\n"
    );
    let by_hand = "goal mend \"a worker mends a wall\"\n  scope    any\n  in       work_loop\n  each     W in {RX in workers : not is_leader(RX)}\n           for X in walls : hurt(X)\n  where    T = kind_of(X)\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       mend(unit: W, target: X)\n  claims   command(W)\n  priority P1\n\n\
goal lead_mend \"(lead) a worker mends a wall\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)}\n           for X in walls : hurt(X)\n  where    T = kind_of(X)\n  when     lead_takes(W, pos(X), mend_s(W, X))\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       mend(unit: W, target: X)\n  claims   command(W)\n  priority P1\n\n\
goal lead_mend_later \"(lead) the leader declines mend\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)}\n           for X in walls : hurt(X)\n  where    T = kind_of(X)\n  when     not lead_takes(W, pos(X), mend_s(W, X))\n  score    -dist(pos(W), pos(X))\n  wants    none\n  do       note(unit: W, as: lead_why(W, pos(X), mend_s(W, X)), at: pos(X))\n  priority P1\n";
    same(&generated, by_hand);
}

/// `twin NAME` without arguments: the copy only (the split flipped wherever it stands, the placement, the title), no
/// weighing and no declining copy.
#[test]
fn a_twin_without_arguments_is_the_copy_alone() {
    let generated = format!(
        "{DECL}rule halt \"a worker walking into fire stops\"\n  scope    any\n  twin     lead\n  do       stop(unit: W) for W in {{RX in workers : not is_leader(RX)}} if hot(W);\n           mark halted(W) for 5 s for W in {{RX in workers : not is_leader(RX)}} if hot(W)\n  priority P2\n"
    );
    let by_hand = "rule halt \"a worker walking into fire stops\"\n  scope    any\n  do       stop(unit: W) for W in {RX in workers : not is_leader(RX)} if hot(W);\n           mark halted(W) for 5 s for W in {RX in workers : not is_leader(RX)} if hot(W)\n  priority P2\n\n\
rule lead_halt \"(lead) a worker walking into fire stops\"\n  scope    any\n  in       leader_loop\n  do       stop(unit: W) for W in {RX in workers : is_leader(RX)} if hot(W);\n           mark halted(W) for 5 s for W in {RX in workers : is_leader(RX)} if hot(W)\n  priority P2\n";
    same(&generated, by_hand);
}

/// `base_only(C)`: a conjunct of the job alone; `twin_only(C)`: one of the copies alone. A positive split test (here
/// in the job's own conjunct) is never flipped.
#[test]
fn base_only_and_twin_only_split_a_condition_between_the_job_and_its_copies() {
    let generated = format!(
        "{DECL}goal guard \"a worker guards a gate\"\n  scope    any\n  twin     lead(W, pos(G), 60 s)\n  each     W in {{RX in workers : not is_leader(RX)}}\n           for G in gates : open(G)\n                            and base_only(not (some C in {{RX in workers : is_leader(RX)}} : near(C, G)))\n                            and twin_only(not tired(W))\n                            and lit(G)\n  score    0\n  wants    none\n  do       guard(unit: W, target: G)\n  claims   command(W)\n  priority P2\n"
    );
    let by_hand = "goal guard \"a worker guards a gate\"\n  scope    any\n  each     W in {RX in workers : not is_leader(RX)}\n           for G in gates : open(G)\n                            and not (some C in {RX in workers : is_leader(RX)} : near(C, G))\n                            and lit(G)\n  score    0\n  wants    none\n  do       guard(unit: W, target: G)\n  claims   command(W)\n  priority P2\n\n\
goal lead_guard \"(lead) a worker guards a gate\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)}\n           for G in gates : open(G)\n                            and not tired(W)\n                            and lit(G)\n  when     lead_takes(W, pos(G), 60 s)\n  score    0\n  wants    none\n  do       guard(unit: W, target: G)\n  claims   command(W)\n  priority P2\n\n\
goal lead_guard_later \"(lead) the leader declines guard\"\n  scope    any\n  in       leader_loop\n  each     W in {RX in workers : is_leader(RX)}\n           for G in gates : open(G)\n                            and not tired(W)\n                            and lit(G)\n  when     not lead_takes(W, pos(G), 60 s)\n  score    0\n  wants    none\n  do       note(unit: W, as: lead_why(W, pos(G), 60 s), at: pos(G))\n  priority P2\n";
    same(&generated, by_hand);
}

fn error_of(text: &str) -> String {
    parse_all(&src(text))
        .into_iter()
        .find_map(|p| p.form.err().map(|e| e.msg))
        .unwrap_or_else(|| panic!("no error in:\n{text}"))
}

#[test]
fn a_faulty_twin_is_an_error_of_its_job() {
    let job = |clause: &str, cond: &str| {
        format!("goal g \"x\"\n  scope    any\n{clause}  each     W in workers : {cond}\n  score    0\n  wants    none\n  do       go(unit: W)\n  claims   command(W)\n  priority P1\n")
    };
    // no declaration of that name
    assert!(
        error_of(&job("  twin     nobody(W, pos(W), 1 s)\n", "ready(W)"))
            .contains("no twin declaration")
    );
    // two arguments where the declaration has three
    assert!(error_of(&format!(
        "{DECL}{}",
        job("  twin     lead(W, pos(W))\n", "ready(W)")
    ))
    .contains("takes 3 arguments"));
    // a wrapper in a form without a twin clause
    assert!(error_of(&job("", "ready(W) and base_only(fresh(W))"))
        .contains("stand only in a rule or goal"));
    // a wrapper that is no operand of an `and`
    assert!(error_of(&format!(
        "{DECL}{}",
        job("  twin     lead\n", "ready(W) or twin_only(fresh(W))")
    ))
    .contains("operand of an `and`"));
    // a twin clause on a reaction
    assert!(error_of("reaction r \"x\"\n  on       lost(U)\n  twin     lead\n  do       stop(unit: U)\n  priority P1\n").contains("not one of a reaction"));
    // a declaration without its split
    assert!(error_of("twin lead \"x\"\n  in       leader_loop\n").contains("needs `split`"));
    // a when without the declining copy's do
    assert!(
        error_of("twin lead(A) \"x\"\n  split    p\n  in       l\n  when     q(A)\n")
            .contains("together")
    );
}

/// A text without `twin` parses unchanged: no form is added or changed, and the word stays an ordinary name in
/// expressions.
#[test]
fn a_text_without_twins_is_unchanged() {
    let text = "query twin_count: 1 = count(workers)\n\nrule r \"x\"\n  scope    any\n  when     twin_count > 0\n  do       stop(unit: W) for W in {RX in workers : not is_leader(RX)}\n  priority P1\n";
    let p = parse_all(&src(text));
    assert_eq!(names(&p), ["twin_count", "r"]);
    assert!(
        shape(forms(&p)[1]).contains("Not"),
        "the split is not flipped without a twin"
    );
}
