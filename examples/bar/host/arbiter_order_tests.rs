// SPDX-License-Identifier: MIT OR Apache-2.0
//! Further task features: the arbiter's order between equal priorities by the loop tree (no file name or order moves
//! it), an enum value's code from its name, a tactic's `ends stop [if C]`, and the refusal of a form no loop runs. Each
//! test fails without its feature (its comment says what it would see then).

use crate::protocol::{self, Msg, Order, State};
use crate::runtime::{self, Runtime};

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\none = 1\nearly_s = 1.5\nlate_s = 2.5\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370,"sight":429,"height":30,"stealth":false}]"#;

/// The root and a campaign `j_army` with `runs` and its spawn lines, then more loops.
fn loops(runs: &str, spawns: &str, more: &str) -> String {
    format!(
        "strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     {runs}\n{spawns}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n{more}"
    )
}

fn src(path: &str, text: String) -> taclang::Source {
    taclang::Source {
        path: path.into(),
        text,
        first_line: 1,
    }
}

fn try_load(sources: Vec<taclang::Source>) -> Result<Runtime, String> {
    let loaded = runtime::load_sources_021(sources, PARAMS).map_err(|e| e.join("\n"))?;
    let mut rt = Runtime::new(loaded)?;
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.16.0","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":2000},{"x":5500,"z":2000}],"start":{"x":500,"z":2000}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    Ok(rt)
}

/// One finished Pawn of ours, 11, with an order in its queue.
fn state(seq: i64) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{{"id":11,"def":"armpw","x":600,"z":2000,"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}],"enemies":[],"defs":{},"events":[]}}"#,
        seq * 30,
        DEFS
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn cmds(orders: &[Order]) -> Vec<&'static str> {
    orders
        .iter()
        .filter(|o| o.unit == 11)
        .map(|o| o.cmd)
        .collect()
}

const A_GO: &str = "rule a_go \"stops our fighters\"\n  scope    any\n  do       stop(unit: U) for U in own(combat)\n  priority P2\n\n";
const B_GO: &str = "rule b_go \"walks our fighters home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(combat)\n  priority P2\n\n";

/// Two rules of one priority order the same Pawn; `j_army` runs `b_go, a_go`. The texts split into files with the
/// rules' files swapped decide the same: `b_go` wins (its loop writes it first), a move. If the files' order decided,
/// `a_go`'s stop would win where its file sorts first.
#[test]
fn equal_priorities_follow_the_loop_tree_not_the_files() {
    let mut got = Vec::new();
    for (first, second) in [(A_GO, B_GO), (B_GO, A_GO)] {
        let mut rt = try_load(vec![
            src("a.tacl", first.into()),
            src("b.tacl", second.into()),
            src("loops.tacl", loops("b_go, a_go", "", "")),
        ])
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            rt.order_listing
                .iter()
                .any(|l| l.contains("j_army") && l.ends_with("b_go, a_go")),
            "{:?}",
            rt.order_listing
        );
        got.push(cmds(&rt.think(&state(1)).orders));
    }
    assert_eq!(got[0], ["move"], "b_go, the first `j_army` runs");
    assert_eq!(got[0], got[1], "the files moved nothing");
}

/// A form no loop runs is refused, by name: it would otherwise run every think in a loop of its own.
#[test]
fn a_form_no_loop_runs_is_refused_by_name() {
    let e = match try_load(vec![
        src("a.tacl", format!("{A_GO}{B_GO}")),
        src("loops.tacl", loops("a_go", "", "")),
    ]) {
        Ok(_) => panic!("a load"),
        Err(e) => e,
    };
    assert!(e.contains("placed in no loop: rule b_go"), "{e}");
    assert!(!e.contains("a_go ("), "{e}");
}

/// An enum value's code comes from its name: another value declared before it (or none) leaves it. If the code were the
/// value's place, the added value would move it.
#[test]
fn an_enum_values_code_is_its_names() {
    let codes: Vec<Option<i64>> = [
        "enum j_tag { own_r0, own_r2 };",
        "enum j_tag { aaa_unused, own_r0, own_r2 };",
    ]
    .iter()
    .map(|decl| {
        let rt = try_load(vec![
            src("a.tacl", format!("binding bar {{\n  {decl}\n}}\n\n{A_GO}")),
            src("loops.tacl", loops("a_go", "", "")),
        ])
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            rt.program
                .enum_name(rt.program.enum_code("own_r2").unwrap()),
            Some("own_r2")
        );
        rt.program.enum_code("own_r2")
    })
    .collect();
    assert_eq!(codes[0], codes[1]);
    assert_eq!(codes[0], Some(taclang::binding::enum_code("own_r2")));
}

const START: &str = "rule j_start \"start p once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n\n";

fn p_texts(ends: &str, rules: &str) -> Vec<taclang::Source> {
    let p = format!(
        "\ntactic p(P: point) \"holds one fighter for a while\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  priority P2\n  wants    main_group: bar.one own_unit\n  for      bar.late_s\n{ends}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    );
    vec![
        src("a.tacl", format!("{START}{rules}")),
        src(
            "loops.tacl",
            loops("rest", "  spawn    tactic p for started\n", &p),
        ),
    ]
}

/// The orders of Pawn 11 per think, 1 to 6 (p starts at 1 and holds it from 2, its `for` ends it at 4), and the
/// think p ended at.
fn run_p(ends: &str, rules: &str) -> (Vec<Vec<&'static str>>, Vec<i64>) {
    let mut rt = try_load(p_texts(ends, rules)).unwrap_or_else(|e| panic!("{e}"));
    let mut orders = Vec::new();
    let mut ended = Vec::new();
    for seq in 1..=6 {
        let out = rt.think(&state(seq));
        if out
            .inputs
            .iter()
            .any(|v| v["t"] == "handoff" && v["kind"] == "end" && v["loop"] == "p")
        {
            ended.push(seq);
        }
        orders.push(cmds(&out.orders));
    }
    (orders, ended)
}

/// `ends stop`: as p's `for` ends it (one end), Pawn 11, which it held and which still carries an order, gets one stop
/// at that think, and none after. Without the clause it goes on with the leftover order (no order at all here); with
/// a condition that does not hold too.
#[test]
fn ends_stop_stops_a_leftover_order_once() {
    let (with, ended) = run_p("  ends     stop\n", "");
    assert_eq!(ended, [4], "{with:?}");
    let stops: Vec<usize> = (0..6)
        .filter(|&i| with[i].contains(&"stop"))
        .map(|i| i + 1)
        .collect();
    assert_eq!(stops, [4], "{with:?}");
    for ends in ["", "  ends     stop if now() < 0\n"] {
        let (none, ended) = run_p(ends, "");
        assert_eq!(ended, [4]);
        assert!(
            none.iter().all(|o| !o.contains(&"stop")),
            "{ends:?}: {none:?}"
        );
    }
}

/// `ends stop` offers a stop to the arbiter: a higher priority's claim of the unit in that think takes it, and no stop
/// follows (the unit's own work has it again).
#[test]
fn ends_stop_gives_way_to_the_units_next_work() {
    let take = "binding bar {\n  enum j_tag { own_r2 };\n}\n\nrule j_take \"walks our fighters home once p has ended\"\n  scope    any\n  each     U in own(combat) : U.done and ended_s(p, my_start(self)) != none\n  claims   unit(U, as: own_r2)\n  do       move_to(unit: U, to: my_start(self))\n  priority P1\n\n";
    let (orders, ended) = run_p("  ends     stop\n", take);
    assert_eq!(ended, [4], "{orders:?}");
    assert!(orders.iter().all(|o| !o.contains(&"stop")), "{orders:?}");
    assert!(orders[3].contains(&"move"), "{orders:?}");
}
