// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handovers between loops: a proposal's own options for the next decide, an escalation as a request that wakes the
//! parent, the parent's answer (units granted, later, no answer), `escalation_answered`, an inform as the parent's
//! fact, and a plan.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// The army runs every 5 s; a strike per enemy in sight runs every second. A strike whose granted units are fewer than
/// `bar.r1_need` changes with a proposal: wait (its own) or ask the army for metal (an escalation), and informs the
/// army that it is outgunned. The army answers each ask with every free fighter while `bar.r1_answer` is on. Under the
/// stagger the root (phase 0 of 5 s) runs at the seconds 0, 5, 10, ... and the army it spawns (phase 1) first runs a
/// second later: `warm` thinks once at second 5, and a test's think `seq` is at second 5 + seq (`state`), so the army
/// first runs at the test's first think and then every 5 s.
const LOOPS: &str = "strategy r1_root \"the root\"\n  scope    any\n  cycle    bar.slow_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign army for self\n\n\
campaign army \"the army\"\n  scope    any\n  cycle    bar.slow_s\n  serves   fight\n  WAKES  runs     rest\n  spawn    tactic strike for r1_threats(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic strike(T: enemy) \"one per enemy in sight\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  wakes    on escalation_answered\n  observe\n    record whole every think keep bar.keep_s\n    report r1_outgunned(target: enemy) from on rise(count(granted()) < bar.r1_need) sampled bar.think_s up\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while T in r1_threats(self)\n    change   when count(granted()) < bar.r1_need\n             propose {\n               deficit force_ratio(situation(self), opponent, seen) >= bar.r1_ratio;\n               option so_wait: move_to(unit: granted(), to: my_start(self)) authority own;\n               option so_ask: escalate to parent ask assets bar.r1_need_metal of own_unit authority parent;\n             }\n             inform r1_outgunned(T)\n";

const GLUE: &str = "binding bar {\n  enum r1_option { so_wait, so_ask };\n  enum r1_tag { r1_strike };\n  fact r1_outgunned(enemy);\n  fact r1_waiting(enemy);\n  fact r1_heard(enemy);\n}\n\n\
query r1_threats(P: player): set(enemy) = enemies(seen)\n\
query r1_free: set(own_unit) = {U in own(combat) : U.done and free(U)}\n\n\
rule army_answer \"an ask is answered with every free fighter\"\n  scope    any\n  each     R in requests()\n  do       answer_request(request: R, verdict: rq_granted, units: r1_free) if bar.r1_answer > 0;\n           answer_request(request: R, verdict: rq_later, for: bar.r1_later_s) if bar.r1_answer = 0 and bar.r1_later_s > 0\n  priority P1\n\n\
rule strike_wait \"while its proposal says wait, the strike notes it\"\n  scope    any\n  in       strike\n  do       mark r1_waiting(T) for bar.think_s if proposed(so_wait) and proposal_first(so_wait)\n  priority P3\n\n\
rule strike_heard \"the strike notes a granted ask\"\n  scope    any\n  in       strike\n  do       mark r1_heard(T) for bar.think_s if request_verdict(my_request(so_ask)) = rq_granted\n  priority P3\n\n\
rule strike_go \"the granted units fight at the threat\"\n  scope    any\n  in       strike\n  claims   unit(granted(), as: r1_strike)\n  do       fight_to(unit: U, to: enemy_pos(T, seen)) for U in granted()\n  priority P2\n";

const PARAMS: &str = "[bar]\nthink_s = 1\nslow_s = 5\nkeep_s = 10\nr1_need = 1\nr1_ratio = 1\nr1_need_metal = 600\nr1_answer = 1\nr1_later_s = 0\n\n[host]\nowners = 1\nhandover = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370},
{"name":"armrock","speed":40,"weapons":1,"ground_weapons":1,"range":475,"ground_range":475,"air_range":0,"dps":30,"metal":120,"max_hp":700}]"#;

fn load(loops: &str, glue: &str, params: &str) -> Result<Runtime, String> {
    let texts = vec![
        taclang::Source {
            path: "loops.tacl".into(),
            text: loops.into(),
            first_line: 1,
        },
        taclang::Source {
            path: "glue.tacl".into(),
            text: glue.into(),
            first_line: 1,
        },
    ];
    let loaded = runtime::load_sources_021(texts, params).map_err(|e| e.join("\n"))?;
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded)?;
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.12.1","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":2000},{"x":5500,"z":2000}],"start":{"x":500,"z":2000}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    Ok(rt)
}

fn runtime_with(loops: &str, params: &str) -> Runtime {
    warm(load(loops, GLUE, params).unwrap_or_else(|e| panic!("{e}")))
}

/// The think before a test's first (second 5, our units, no enemy): the root runs in its stagger phase and spawns the
/// army, which runs at the test's first think (`LOOPS`).
fn warm(mut rt: Runtime) -> Runtime {
    rt.think(&state(0, &units(), &[]));
    rt
}

fn plain(wakes_informed: bool) -> String {
    LOOPS.replace(
        "WAKES  ",
        if wakes_informed {
            "wakes    on informed\n  "
        } else {
            ""
        },
    )
}

fn runtime() -> Runtime {
    runtime_with(&plain(false), PARAMS)
}

fn pawn(id: i64, x: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":2000,"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn rocket(id: i64, x: i64) -> String {
    format!(r#"{{"id":{id},"def":"armrock","team":1,"x":{x},"z":2000,"vx":0,"vz":0,"hp":700}}"#)
}

/// A state at second 5 + `seq` (`LOOPS`: the stagger).
fn state(seq: i64, units: &[String], enemies: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[{}],"defs":{},"events":[]}}"#,
        (seq + 5) * 30,
        units.join(","),
        enemies.join(","),
        DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

fn due<'a>(record: &'a Value, lp: &str) -> Option<&'a Value> {
    record["loops"]
        .as_array()
        .and_then(|ls| ls.iter().find(|l| l["loop"] == lp))
}

fn decision<'a>(record: &'a Value, rule: &str) -> Option<&'a Value> {
    record["decisions"]
        .as_array()
        .and_then(|ds| ds.iter().find(|d| d["rule"] == rule))
}

fn units() -> Vec<String> {
    vec![pawn(11, 600), pawn(12, 700)]
}

/// The change fires with a proposal (`propose` line, own option first), its parent-authority option goes up as request
/// 1 (`escalate` line, addressed to the army); the army, not due by its 5 s cycle, is woken the next think ("woken by
/// escalation from strike[...]"); while the request is open no second one is sent.
#[test]
fn a_proposal_sends_its_parent_option_as_one_request_that_wakes_the_parent() {
    let mut rt = runtime_with(
        &plain(false),
        &PARAMS.replace("r1_answer = 1", "r1_answer = 0"),
    );
    let out = rt.think(&state(1, &units(), &[rocket(901, 3000)]));
    let props = handoffs(&out.inputs, "propose");
    assert_eq!(props.len(), 1, "{:?}", out.inputs);
    let names: Vec<(&str, bool)> = props[0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["name"].as_str().unwrap(), o["own"].as_bool().unwrap()))
        .collect();
    assert_eq!(names, vec![("so_wait", true), ("so_ask", false)]);
    assert!(props[0]["from"].as_str().unwrap().starts_with("strike["));
    assert_eq!(props[0]["deficit"]["at_least"], true);
    let esc = handoffs(&out.inputs, "escalate");
    assert_eq!(esc.len(), 1, "{:?}", out.inputs);
    assert_eq!(esc[0]["id"], 1);
    assert_eq!(esc[0]["to"], "army");
    assert_eq!(esc[0]["option"], "so_ask");
    assert_eq!(
        esc[0]["asks"],
        serde_json::json!(["assets 600 of own_unit"])
    );
    // the next think: the army woken by the escalation, its cycle not passed
    let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
    let army = due(&out.record, "army").unwrap_or_else(|| panic!("{:?}", out.record["loops"]));
    assert!(
        army["due"]
            .as_str()
            .unwrap()
            .starts_with("woken by escalation from strike["),
        "{army:?}"
    );
    // no answer form fired: the request closes as no answer at the end of the army's think
    let ans = handoffs(&out.inputs, "answer");
    assert_eq!(ans.len(), 1, "{:?}", out.inputs);
    assert_eq!(ans[0]["verdict"], "rq_none");
    assert_eq!(ans[0]["why"], "no answer");
    assert!(
        handoffs(&out.inputs, "escalate").is_empty(),
        "no second request while open"
    );
    // the strike's own option is read at its next decide
    let w = decision(&out.record, "strike_wait")
        .unwrap_or_else(|| panic!("{:?}", out.record["decisions"]));
    assert_eq!(w["outcome"], "fired", "{w:?}");
}

/// The army answers with the free fighters: an `answer` line `rq_granted` with the units, a `grant`
/// line to the asker; the asker hears `escalation_answered` (it reads `rq_granted`) and orders the granted units.
#[test]
fn the_parents_answer_grants_units_and_the_child_hears_it() {
    let mut rt = runtime();
    rt.think(&state(1, &units(), &[rocket(901, 3000)]));
    let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
    let ans = handoffs(&out.inputs, "answer");
    assert_eq!(ans.len(), 1, "{:?}", out.inputs);
    assert_eq!(ans[0]["verdict"], "rq_granted");
    assert_eq!(ans[0]["by"], "army");
    assert_eq!(ans[0]["form"], "army_answer");
    assert_eq!(ans[0]["units"], serde_json::json!([11, 12]));
    let g = handoffs(&out.inputs, "grant");
    assert_eq!(g.len(), 1, "{:?}", out.inputs);
    assert_eq!(g[0]["why"], "answer to request 1");
    assert!(rt.world.owners.of[&11].granted);
    // the think after: the asker's event and its reads; its form orders the granted units
    let out = rt.think(&state(3, &units(), &[rocket(901, 3000)]));
    let s = due(&out.record, "strike").unwrap();
    assert!(
        s["due"]
            .as_str()
            .unwrap()
            .starts_with("woken by escalation_answered"),
        "{s:?}"
    );
    let heard = decision(&out.record, "strike_heard").unwrap();
    assert_eq!(heard["outcome"], "fired", "{heard:?}");
    let mut fought: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "fight") // (fight_to's order on the wire)
        .map(|o| o.unit)
        .collect();
    fought.sort();
    assert_eq!(
        fought,
        vec![11, 12],
        "{:?} {:?}",
        decision(&out.record, "strike_go"),
        out.orders
    );
}

/// An inform marks the parent's fact (named like the report) at the next full think; the parent is woken
/// by it only where it `wakes on informed`.
#[test]
fn an_inform_marks_the_parents_fact_and_wakes_it_only_when_it_wakes_on_informed() {
    for wakes in [false, true] {
        // (no escalation option: only the inform can wake the army before its 5 s cycle)
        let loops = plain(wakes).replace(
            "               option so_ask: escalate to parent ask assets bar.r1_need_metal of own_unit authority parent;\n",
            "",
        );
        let mut rt = runtime_with(&loops, PARAMS);
        let out = rt.think(&state(1, &units(), &[rocket(901, 3000)]));
        let inf = handoffs(&out.inputs, "inform");
        assert_eq!(inf.len(), 1, "{:?}", out.inputs);
        assert_eq!(inf[0]["report"], "r1_outgunned");
        assert_eq!(inf[0]["fact"], "r1_outgunned");
        assert_eq!(inf[0]["to"], "army");
        assert!(inf[0]["from"].as_str().unwrap().starts_with("strike["));
        assert!(handoffs(&out.inputs, "escalate").is_empty());
        let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
        // the fact is marked with the inform's values at this think
        let marked = out.record["marks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["fact"] == "r1_outgunned");
        assert!(marked, "{:?}", out.record["marks"]);
        match due(&out.record, "army") {
            Some(a) => {
                assert!(wakes, "woken without `wakes on informed`: {a:?}");
                assert_eq!(a["due"], "woken by informed");
            }
            None => assert!(!wakes, "not woken with `wakes on informed`"),
        }
    }
}

/// An inform whose report has no fact of its name is refused at load.
#[test]
fn an_inform_whose_report_has_no_fact_is_refused_at_load() {
    let glue = GLUE.replace("  fact r1_outgunned(enemy);\n", "");
    let e = load(&plain(false), &glue, PARAMS).err().expect("refused");
    assert!(e.contains("r1_outgunned"), "{e}");
}

/// `rq_later, for: D` holds the option: the asker sends it again only when D seconds have passed (one
/// request per option while it is open or held).
#[test]
fn a_later_answer_holds_the_option_until_its_time_has_passed() {
    let params = PARAMS
        .replace("r1_answer = 1", "r1_answer = 0")
        .replace("r1_later_s = 0", "r1_later_s = 3");
    let mut rt = runtime_with(&plain(false), &params);
    let out = rt.think(&state(1, &units(), &[rocket(901, 3000)]));
    assert_eq!(handoffs(&out.inputs, "escalate").len(), 1);
    let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
    let ans = handoffs(&out.inputs, "answer");
    assert_eq!(ans.len(), 1, "{:?}", out.inputs);
    assert_eq!(ans[0]["verdict"], "rq_later");
    let (answered_at, until) = (
        ans[0]["now"].as_i64().unwrap(),
        ans[0]["until"].as_i64().unwrap(),
    );
    assert_eq!(until, answered_at + 3);
    let mut again = None;
    for seq in 3..=9 {
        let out = rt.think(&state(seq, &units(), &[rocket(901, 3000)]));
        let esc = handoffs(&out.inputs, "escalate");
        if let Some(e) = esc.first() {
            assert_eq!(e["id"], 2, "{e:?}");
            again = Some(e["now"].as_i64().unwrap());
            break;
        }
    }
    assert_eq!(
        again,
        Some(until),
        "the option is sent again once its time has passed"
    );
}

/// The addressee's reads of a request: its need (the assets asked), its asks, its option and the
/// asker's key (an enemy here); the asker's units (none granted yet).
#[test]
fn the_addressee_reads_the_requests_need_option_and_key() {
    let glue = format!(
        "{GLUE}\nrule army_reads \"the request's reads\"\n  scope    any\n  each     R in requests()\n  do       mark r1_heard(request_enemy(R)) for bar.think_s if request_need(R) = bar.r1_need_metal and request_asks(R, rq_assets) and not request_asks(R, rq_decide) and request_option(R, so_ask) and count(request_units(R)) = 0 and request_verdict(R) = rq_open\n  priority P2\n"
    );
    let params = PARAMS.replace("r1_answer = 1", "r1_answer = 0");
    let mut rt = warm(load(&plain(false), &glue, &params).unwrap_or_else(|e| panic!("{e}")));
    rt.think(&state(1, &units(), &[rocket(901, 3000)]));
    let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
    let r = decision(&out.record, "army_reads")
        .unwrap_or_else(|| panic!("{:?}", out.record["decisions"]));
    assert_eq!(r["outcome"], "fired", "{r:?}");
}

/// A value of the texts keeps its number, and so the state of its micro_note order, when a switch loads more of the
/// binding.
#[test]
fn the_handover_switch_moves_no_number_of_the_texts() {
    // The switch loads handover.tacl's eight values; a value of the texts keeps its number, and so the state of its
    // micro_note order.
    let text = "rule r1_noting \"every fighter is noted\"\n  scope    any\n  do       micro_note(unit: U, as: r1_here, at: pos(U)) for U in own(combat)\n  priority P2\n";
    let glue = "binding bar {\n  enum r1_note { r1_here, r1_there };\n}\n";
    let mut numbers = Vec::new();
    for params in ["[host]\nowners = 1\n", "[host]\nowners = 1\nhandover = 1\n"] {
        let mut rt = load(text, glue, params).unwrap_or_else(|e| panic!("{e}"));
        let n = rt.program.enum_code("r1_here").unwrap();
        let out = rt.think(&state(1, &units(), &[]));
        let states: Vec<String> = out
            .orders
            .iter()
            .filter(|o| o.cmd == "micro_note")
            .map(|o| format!("{:?}", o.state))
            .collect();
        assert_eq!(states.len(), 2, "{:?}", out.orders);
        numbers.push((n, states));
    }
    // a value's code is its name's (`enum_code`), whatever else is loaded
    assert_eq!(numbers[0].0, taclang::binding::enum_code("r1_here"));
    assert_eq!(
        numbers[0], numbers[1],
        "the switch moves no number of the texts"
    );
}

/// A refusal names its order by the place in the message, and a unit's notes are not in it: the refused order's own
/// place and rule are found although notes stand before it.
#[test]
fn a_refusal_finds_its_order_behind_the_units_notes() {
    let glue = "binding bar {\n  enum r1_note { r1_here };\n}\n";
    let text = "rule r1_noting \"every fighter is noted\"\n  scope    any\n  do       micro_note(unit: U, as: r1_here, at: pos(U)) for U in own(combat)\n  priority P0\n\n\
rule r1_going \"every fighter goes to our start\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(combat)\n  priority P2\n\n\
reaction r1_refused\n  on       refused(U) at P\n  do       micro_note(unit: U, as: r1_here, at: P)\n  priority P0\n";
    let mut rt = load(text, glue, "[host]\nowners = 1\n").unwrap_or_else(|e| panic!("{e}"));
    let out = rt.think(&state(1, &units(), &[]));
    let sent: Vec<_> = out.orders.iter().filter(|o| protocol::is_sent(o)).collect();
    assert!(
        out.orders[0].cmd == "micro_note" && sent.len() == 2,
        "{:?}",
        out.orders
    );
    let (last, goal) = (sent[1].unit, sent[1].at.expect("a goal"));
    let mut st = state(2, &units(), &[]);
    let refusal = format!(
        r#"{{"v":1,"type":"state","seq":2,"frame":60,"units":[],"enemies":[],"events":[{{"type":"order_rejected","order":2,"ack":1,"unit":{last},"cmd":"move","reason":"build position blocked"}}]}}"#
    );
    match protocol::parse(&refusal).expect("a state") {
        Msg::State(s) => st.events = s.events,
        other => panic!("a state, not {other:?}"),
    }
    let out = rt.think(&st);
    let told = &out.record["events"][0];
    assert_eq!(told["event"], "refused", "{:?}", out.record["events"]);
    assert_eq!(told["at"], serde_json::json!([goal.0, goal.1]), "{told}");
    assert_eq!(out.record["rejected"][0]["rule"], "r1_going");
}

/// An answer grants the units it may, as a claim clause does, lists the refused ones with their reasons (`refused`) and
/// counts as the answer (refusing the whole answer because one unit was taken in the same think would close the request
/// with no answer); with none of its units left it is a later ("units taken: ...") so the asker asks again.
#[test]
fn an_answer_grants_the_units_it_may_and_with_none_left_is_a_later() {
    let glue = GLUE.replace("enum r1_tag { r1_strike };", "enum r1_tag { r1_strike, r1_keep };")
        + "\nrule army_keep \"a P0 claim takes the far fighters while an ask is open\"\n  scope    any\n  each     U in own(combat) : count(requests()) > 0 and dist(pos(U), my_start(self)) > bar.r1_keep_elmos\n  claims   unit(U, as: r1_keep)\n  do       stop(unit: U) if bar.r1_never > 0\n  priority P0\n";
    for (keep, granted, taken) in [(150, vec![11], vec![12]), (0, vec![], vec![11, 12])] {
        let params = PARAMS.replace(
            "r1_later_s = 0",
            &format!("r1_later_s = 0\nr1_keep_elmos = {keep}\nr1_never = 0"),
        );
        let mut rt = warm(load(&plain(false), &glue, &params).unwrap_or_else(|e| panic!("{e}")));
        rt.think(&state(1, &units(), &[rocket(901, 3000)]));
        let out = rt.think(&state(2, &units(), &[rocket(901, 3000)]));
        let ans = handoffs(&out.inputs, "answer");
        assert_eq!(ans.len(), 1, "one answer, no rq_none: {:?}", out.inputs);
        assert_eq!(ans[0]["form"], "army_answer");
        assert_eq!(ans[0]["units"], serde_json::json!(granted));
        let refused: Vec<&str> = ans[0]["refused"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert_eq!(refused.len(), taken.len(), "{refused:?}");
        for (r, u) in refused.iter().zip(&taken) {
            assert!(r.starts_with(&format!("unit {u} ")), "{r}");
        }
        for u in &taken {
            assert_eq!(rt.world.owners.of[u].tag_name, "r1_keep");
        }
        if granted.is_empty() {
            assert_eq!(ans[0]["verdict"], "rq_later");
            assert!(
                ans[0]["why"]
                    .as_str()
                    .unwrap()
                    .starts_with("units taken: unit 11 "),
                "{:?}",
                ans[0]
            );
            assert!(
                handoffs(&out.inputs, "grant").is_empty(),
                "{:?}",
                out.inputs
            );
        } else {
            assert_eq!(ans[0]["verdict"], "rq_granted");
            assert!(rt.world.owners.of[&11].granted);
            assert_eq!(handoffs(&out.inputs, "grant").len(), 1, "{:?}", out.inputs);
        }
    }
}
