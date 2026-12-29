// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the host against recorded bridge messages (testdata/, trimmed to a few unit definitions) and the tests' own
//! parameters (testdata/params.toml).

use std::path::PathBuf;
use std::sync::Arc;

use taclang::compile::{Host, Val, ENUM_KIND, TIER_KIND};

use crate::binding::{self, Ctx, Enums, Facts, OWN, TYPE};
use crate::counters::Counters;
use crate::kinds::{self, Kind, Kinds};
use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};
use crate::world::{Class, World};

fn dir(rel: &str) -> PathBuf {
    // The host is its own package: its folder is the manifest's.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn messages(file: &str) -> Vec<Msg> {
    let text = std::fs::read_to_string(dir("testdata").join(file)).expect("a test file");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| protocol::parse(l).expect("a message"))
        .collect()
}

fn states(file: &str) -> Vec<State> {
    messages(file)
        .into_iter()
        .filter_map(|m| match m {
            Msg::State(s) => Some(*s),
            _ => None,
        })
        .collect()
}

fn runtime_with(params: &str) -> Runtime {
    let loaded =
        runtime::load(&dir("v0"), &dir(params)).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    Runtime::new(loaded).expect("a runtime")
}

fn test_runtime() -> Runtime {
    runtime_with("testdata/params.toml")
}

#[test]
fn v0_compiles_with_its_own_parameters_and_runs_every_form() {
    let rt = runtime_with("v0/params.toml");
    assert!(
        rt.program.not_executable.is_empty(),
        "{:?}",
        rt.program.not_executable
    );
    let forms = rt.form_names.len();
    assert!(
        (15..=25).contains(&forms),
        "{forms} forms: {:?}",
        rt.form_names
    );
    assert_eq!(
        rt.loop_names,
        ["bar_team", "opening", "economy", "army", "defence"]
    );
}

#[test]
fn an_older_bridge_state_is_understood() {
    let st = &states("first_state_v010.jsonl")[0];
    let mut w = World::new(30, 30);
    let ev = w.update(st, &[]);
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!((ev[0].name, ev[0].note.as_str()), ("finished", "armcom"));
    assert_eq!(w.units.len(), 1);
    let com = w.units.values().next().unwrap();
    assert_eq!(w.types[com.ty].class, Class::Commander);
    // The start position falls back to the commander's place.
    assert_eq!(w.start, (com.x, com.z));
    let class = |n: &str| w.types[w.type_of_name(n).unwrap()].class;
    assert_eq!(class("armmex"), Class::Extractor);
    assert_eq!(class("armlab"), Class::Factory);
    assert_eq!(class("armck"), Class::Constructor);
    assert_eq!(class("armnanotc"), Class::Other);
    assert!(w.spots.len() >= 10);
}

#[test]
fn queries_answer_from_the_recorded_state() {
    let st = &states("first_state_v010.jsonl")[0];
    let rt = test_runtime();
    let mut w = World::new(30, 30);
    w.update(st, &[]);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let commander = enums.by_class[&Class::Commander].clone();
    let Val::Set(coms) = ctx.query(binding::Q_OWN, &[commander]).unwrap() else {
        panic!("a set")
    };
    assert_eq!(coms.len(), 1);
    let com = coms[0].clone();
    let Val::Set(opts) = ctx.query(binding::Q_OPTIONS, &[com.clone()]).unwrap() else {
        panic!("a set")
    };
    assert!(
        opts.windows(2).all(|p| p[0] < p[1]),
        "options in ascending order"
    );
    // The texts' own queries over the binding: the cheapest land extractor and factory. This recorded state carries no
    // water flag, so the shipyard counts as a land factory here.
    let def = |q: &str, a: &[Val]| rt.program.defines[q].call(&ctx, a).unwrap();
    let name = |v: Val| match v {
        Val::Ent(TYPE, t) => w.types[t as usize].def.name.clone(),
        other => panic!("a type, not {other:?}"),
    };
    assert_eq!(name(def("extractor_for", &[com.clone()])), "armmex");
    assert_eq!(name(def("factory_for", &[com.clone()])), "armsy");
    // Nor does it say what a type makes of energy: no energy maker to choose.
    assert_eq!(def("energy_for", &[com.clone()]), Val::None);
    let Val::Num(d) = ctx
        .query(
            binding::Q_DIST,
            &[binding::point((0, 0)), binding::point((30, 40))],
        )
        .unwrap()
    else {
        panic!("a number")
    };
    assert_eq!(d, 50_000);
    assert!(
        matches!(ctx.query(binding::Q_ENEMIES, &[Val::Ent(TIER_KIND, 0)]), Ok(Val::Set(s)) if s.is_empty())
    );
    assert!(ctx
        .query(binding::Q_OWN, &[Val::Ent(ENUM_KIND, 99)])
        .is_err());
    assert!(ctx.field(&com, binding::F_IDLE).unwrap() == Val::Bool(true));
}

#[test]
fn type_options_and_enemy_class_and_cost_answer_from_a_recorded_game() {
    // what a type builds, and what an enemy is and costs (a radar blip: other, 0).
    let mut w = World::new(30, 30);
    for st in states("game_bridge_030.jsonl") {
        w.update(&st, &[]);
    }
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let ty = |n: &str| Val::Ent(TYPE, w.type_of_name(n).expect(n) as i64);
    let Val::Set(opts) = ctx.query(binding::Q_TYPE_OPTIONS, &[ty("armcom")]).unwrap() else {
        panic!("a set")
    };
    assert!(
        opts.contains(&ty("armmex")) && opts.contains(&ty("armvp")),
        "{opts:?}"
    );
    assert!(ctx
        .query(binding::Q_TYPE_OPTIONS, &[Val::Ent(OWN, 1)])
        .is_err());
    let seen = Val::Ent(TIER_KIND, 0);
    let rover = Val::Ent(binding::ENEMY, 26275);
    let blip = Val::Ent(binding::ENEMY, 24788);
    assert_eq!(
        ctx.query(binding::Q_ENEMY_CLASS, &[rover.clone(), seen.clone()])
            .unwrap(),
        enums.by_class[&Class::Combat]
    );
    let cost = w.types[w.type_of_name("armfav").unwrap()].def.metal;
    assert_eq!(
        ctx.query(binding::Q_ENEMY_COST, &[rover, seen.clone()])
            .unwrap(),
        Val::Num((cost * 1000.0).round() as i64)
    );
    assert_eq!(
        ctx.query(binding::Q_ENEMY_CLASS, &[blip.clone(), seen.clone()])
            .unwrap(),
        enums.by_class[&Class::Other]
    );
    assert_eq!(
        ctx.query(binding::Q_ENEMY_COST, &[blip, seen]).unwrap(),
        Val::Num(0)
    );
}

#[test]
fn the_first_think_sends_the_commander_to_the_nearest_spot() {
    let st = &states("first_state_v010.jsonl")[0];
    let mut rt = test_runtime();
    let out = rt.think(st);
    assert_eq!(out.orders.len(), 1, "{:?}", out.record["decisions"]);
    let o = &out.orders[0];
    assert_eq!((o.cmd, o.def.as_deref()), ("build", Some("armmex")));
    let com = rt.world.units.values().next().unwrap();
    let nearest = rt
        .world
        .spots
        .iter()
        .min_by_key(|s| crate::world::dist_milli((s.x, s.z), (com.x, com.z)))
        .unwrap();
    assert_eq!(o.at, Some((nearest.x, nearest.z)));
    assert_eq!(out.record["orders"][0]["rule"], "opener_extractors");
    assert_eq!(out.logs.len(), 1);
    // The spot is marked taken for the spot hold.
    assert_eq!(rt.facts.marks.len(), 1);
    let _ = OWN;
}

/// The recorded game: a hello and five states (Armada against BARb on Red Comet Remake 1.8; the states at frames 0,
/// 3180, 3450, 3540 and 4440), trimmed to a few unit definitions and without most of the optional fields.
const GAME: &str = "game_bridge_030.jsonl";

/// Plays the recorded messages through a runtime: the think results of every state, in order.
fn play(rt: &mut Runtime, file: &str) -> Vec<runtime::ThinkOut> {
    let mut out = Vec::new();
    for m in messages(file) {
        match m {
            Msg::Hello(h) => rt.world.hello(&h),
            Msg::State(st) => out.push(rt.think(&st)),
            _ => {}
        }
    }
    out
}

#[test]
fn a_rule_that_only_marks_is_granted_without_an_order() {
    // v0's texts plus a rule whose only effect is a mark: granted, it sends no order, and the think must not fail on
    // logging its (missing) first order.
    let texts = std::env::temp_dir().join(format!("taclang_bar_marks_only_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            std::fs::copy(&p, texts.join(p.file_name().expect("a name"))).expect("a copy");
        }
    }
    std::fs::write(
        texts.join("marks_only.tacl"),
        "rule mark_the_commander \"a mark and no call\"\n  scope    any\n  do       mark in_wave(U) for bar.wave_s for U in own(commander)\n  priority P2\n",
    )
    .expect("the extra rule");
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"))
        .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    let outs = play(&mut rt, GAME);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let fired = outs.iter().any(|o| {
        o.record["decisions"].as_array().is_some_and(|d| {
            d.iter()
                .any(|x| x["rule"] == "mark_the_commander" && x["outcome"] == "fired")
        })
    });
    assert!(fired, "the mark-only rule never fired");
}

#[test]
fn the_same_messages_give_the_same_orders_and_record() {
    let run = |file: &str| {
        let mut rt = test_runtime();
        play(&mut rt, file)
            .into_iter()
            .map(|r| (r.orders, r.record.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(run("first_state_v010.jsonl"), run("first_state_v010.jsonl"));
    assert_eq!(run(GAME), run(GAME));
}

/// A full think's decide phase on several threads gives the orders and the think line one thread gives, and it does run
/// on them (v0's texts read no draw without `once`): parallel evaluation must leave the decisions identical.
#[test]
fn the_decide_phase_on_threads_gives_the_orders_and_record_of_one_thread() {
    let run = |threads: usize| {
        let mut rt = test_runtime();
        rt.decide_threads = threads;
        let out: Vec<_> = play(&mut rt, GAME)
            .into_iter()
            .map(|r| (r.orders, r.record.to_string()))
            .collect();
        (out, rt.decide_parallel_phases, rt.decide_again_phases)
    };
    let (one, p1, a1) = run(1);
    let (four, p4, a4) = run(4);
    assert_eq!((p1, a1), (0, 0), "one thread: in order");
    assert!(
        p4 > 0 && a4 == 0,
        "four threads: the phases ran on them ({p4} parallel, {a4} again)"
    );
    assert_eq!(one.len(), four.len());
    for (i, (a, b)) in one.iter().zip(&four).enumerate() {
        assert_eq!(a, b, "think {i}");
    }
    assert!(
        one.iter().any(|(o, _)| !o.is_empty()),
        "the game gives orders"
    );
}

/// A draw without `once` counts its reads in the order of the evaluations, across forms where the draw stands in a
/// query two forms read: on threads that order is lost, so such a phase is evaluated again in order, and its orders are
/// those of one thread.
#[test]
fn a_draw_without_once_read_by_two_forms_decides_as_on_one_thread() {
    let text = "query far: elmos = draw uniform(bar.a_elmos, bar.b_elmos)\n\
                rule pawns_go \"the pawns step a drawn way home\"\n  scope    any\n  do       move_to(unit: U, to: toward(pos(U), my_start(self), far)) for U in own(combat)\n  priority P2\n\n\
                rule com_goes \"the commander steps a drawn way home\"\n  scope    any\n  do       move_to(unit: C, to: toward(pos(C), my_start(self), far)) for C in own(commander)\n  priority P2\n";
    let params = "[bar]\na_elmos = 50\nb_elmos = 900\n";
    let units = [
        own_build(9, "armcom", (1500, 1500), (0, 0), ""),
        own_build(21, "armpw", (2000, 1000), (0, 0), ""),
        own_build(22, "armpw", (2100, 1100), (0, 0), ""),
        own_build(23, "armpw", (2200, 1200), (0, 0), ""),
    ];
    let run = |threads: usize| {
        let mut rt = runtime_build(&format!("par_draw_{threads}"), text, params);
        rt.world.seed = 7;
        rt.decide_threads = threads;
        let orders: Vec<_> = (1..=4)
            .map(|s| rt.think(&state_draw(s * 7, &units, &[], "")).orders)
            .collect();
        (orders, rt.decide_parallel_phases, rt.decide_again_phases)
    };
    let (one, _, _) = run(1);
    let (four, p4, a4) = run(4);
    assert_eq!(one, four);
    assert!(
        one.iter().all(|o| o.len() == 4),
        "every unit moved every think: {one:?}"
    );
    assert_eq!(
        (p4, a4),
        (0, 4),
        "every phase drew: evaluated again in order"
    );
}

/// A runtime of one text, with `--explain`'s questions where given.
fn runtime_explain(text: &str, params: &str, questions: Option<&str>) -> Runtime {
    let text = vec![taclang::Source {
        path: "h48.tacl".into(),
        text: text.into(),
        first_line: 1,
    }];
    let loaded = runtime::load_sources(text, params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let sources = loaded.sources.clone();
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt.world.seed = 7;
    if let Some(q) = questions {
        rt.set_explain(&sources, q).expect("the questions");
    }
    rt
}

/// Plays `states` with and without the questions: every think's orders, record (marks among it) and draws are
/// equal; every answer's second evaluation gave what was decided. The answers, per think.
fn explained(
    text: &str,
    params: &str,
    questions: &str,
    states: &[State],
) -> Vec<Vec<serde_json::Value>> {
    let mut plain = runtime_explain(text, params, None);
    let mut asked = runtime_explain(text, params, Some(questions));
    states
        .iter()
        .map(|st| {
            let (a, b) = (plain.think(st), asked.think(st));
            assert_eq!(a.orders, b.orders, "frame {}", st.frame);
            assert_eq!(a.record, b.record, "frame {}", st.frame);
            assert!(plain.world.draws == asked.world.draws, "frame {}", st.frame);
            let (lines, others): (Vec<_>, Vec<_>) =
                b.inputs.into_iter().partition(|v| v["t"] == "explain");
            assert_eq!(a.inputs, others, "frame {}", st.frame);
            for l in &lines {
                assert_eq!(
                    (&l["same"], &l["exact"]),
                    (&true.into(), &true.into()),
                    "{l}"
                );
                assert_eq!(l["frame"], st.frame, "{l}");
            }
            lines
        })
        .collect()
}

#[test]
fn explain_answers_about_forms_with_draws_and_changes_nothing() {
    let text = "binding bar {\n  fact j_went(own_unit);\n}\n\n\
                query far: elmos = draw uniform(bar.a_elmos, bar.b_elmos)\n\n\
                rule pawns_go \"the pawns step a drawn way home\"\n  scope    any\n  when     count(own(combat)) > 0\n  do       move_to(unit: U, to: toward(pos(U), my_start(self), far)) for U in own(combat) if dist(pos(U), my_start(self)) > bar.a_elmos;\n           mark j_went(U) for bar.t_s for U in own(combat)\n  priority P2\n\n\
                rule com_goes \"the commander steps a drawn way home\"\n  scope    any\n  do       move_to(unit: C, to: toward(pos(C), my_start(self), far)) for C in own(commander)\n  priority P2\n\n\
                rule never \"too few pawns\"\n  scope    any\n  when     count(own(combat)) > bar.many\n  do       stop(unit: U) for U in own(combat)\n  priority P2\n";
    let params = "[bar]\na_elmos = 50\nb_elmos = 900\nt_s = 5\nmany = 100\n";
    let units = [
        own_build(9, "armcom", (1500, 1500), (0, 0), ""),
        own_build(21, "armpw", (2000, 1000), (0, 0), ""),
        own_build(22, "armpw", (2100, 1100), (0, 0), ""),
    ];
    let states: Vec<State> = (1..=3)
        .map(|s| state_draw(s * 7, &units, &[], ""))
        .collect();
    let questions = r#"{"questions": [
        {"frame": 210, "form": "pawns_go", "units": [22]},
        {"frame": 420, "form": "*", "units": [21]},
        {"frame": 630, "form": "com_goes", "units": [9]}]}"#;
    let lines = explained(text, params, questions, &states);
    let forms =
        |t: usize| -> Vec<&str> { lines[t].iter().filter_map(|l| l["form"].as_str()).collect() };
    assert_eq!(forms(0), ["pawns_go"]);
    // every form the unit is an element of, and the one whose `when` is false
    assert_eq!(forms(1), ["pawns_go", "never"]);
    assert_eq!(forms(2), ["com_goes"]);
    let first = &lines[0][0];
    assert_eq!(
        (
            &first["t"],
            &first["q"],
            &first["part"],
            &first["tree"]["k"]
        ),
        (&"explain".into(), &0.into(), &"form".into(), &"form".into()),
        "{first}"
    );
    assert!(first["tree"].to_string().contains("unit 22"), "{first}");
    let never = &lines[1][1];
    assert_eq!(never["first"].as_array().map(Vec::len), Some(1), "{never}");
    assert_eq!(never["tree"]["c"][0]["label"], "when", "{never}");
    assert_eq!(never["tree"]["c"][0]["c"][0]["k"], "cmp", "{never}");
    println!("{first}");
}

#[test]
fn explain_answers_about_a_tactic_s_loop_expressions_and_changes_nothing() {
    let text = "binding bar {\n  fact j_go(point);\n}\n\n\
strategy j_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign j_army for self\n\n\
campaign j_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic p for started\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic p(P: point) \"a started tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  priority P1\n  wants    main_group: until count(main_group) >= bar.n of own_unit\n  give by  dist(pos(U), P)\n  together bar.r_elmos at P until j_go(P)\n  leaves   when dist(pos(U), P) > bar.far_elmos\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while started_s() < bar.end_s\n\n\
rule j_start \"start p at our start once\"\n  scope    any\n  do       start p(my_start(self)) if ended_s(p, my_start(self)) = none\n  priority P2\n";
    let params = "[bar]\nroot_s = 1\nthink_s = 1\nr_elmos = 300\nfar_elmos = 4000\nend_s = 60\nn = 2\n\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";
    let units = [
        own_build(11, "armpw", (900, 500), (0, 0), ""),
        own_build(12, "armpw", (1000, 500), (0, 0), ""),
    ];
    let states: Vec<State> = (1..=4).map(|s| state_draw(s, &units, &[], "")).collect();
    // (a tree of the tests' own, without the spend policies and owned classes a version's texts declare; in force
    // on this test's thread for both compiles)
    runtime::set_compat("0.21").expect("a version");
    let questions = r#"{"questions": [
        {"frame": 60, "loop": "p", "key": [500, 500], "units": [11]},
        {"frame": 90, "loop": "p", "key": [500, 500], "units": [11]},
        {"frame": 120, "loop": "p", "key": [500, 500], "units": [11]},
        {"frame": 90, "loop": "p", "key": [1, 1]}]}"#;
    let lines = explained(text, params, questions, &states);
    let all: Vec<&serde_json::Value> = lines.iter().flatten().collect();
    for part in [
        "together r",
        "together at",
        "together until",
        "leaves when",
        "until",
        "give by",
        "continue while",
    ] {
        assert!(all.iter().any(|l| l["part"] == part), "no {part}: {all:?}");
    }
    assert!(
        all.iter().all(|l| l["loop"] == "p" && l["q"] != 3),
        "{all:?}"
    );
    let until = all
        .iter()
        .find(|l| l["part"] == "together until")
        .expect("together until");
    assert_eq!(until["tree"]["v"], false, "{until}");
    assert_eq!(until["first"].as_array().map(Vec::len), Some(1), "{until}");
    println!("{until}");
    runtime::set_compat("none").expect("a version");
}

/// The decision-input log changes no order and no think line; it adds one `inputs` line per logged decision with the
/// reads and their values.
#[test]
fn the_decision_input_log_records_the_reads_and_changes_nothing() {
    let run = |spec: Option<&str>| {
        let mut rt = test_runtime();
        if let Some(s) = spec {
            let l =
                runtime::LogInputs::parse(s, runtime::LogInputs::MAX, runtime::LogInputs::DEPTH)
                    .expect("a spec");
            rt.set_log_inputs(l).expect("known forms");
        }
        play(&mut rt, GAME)
    };
    let off = run(None);
    for spec in ["all", "opener_extractors,attack_wave:fired"] {
        let on = run(Some(spec));
        assert_eq!(off.len(), on.len());
        for (a, b) in off.iter().zip(&on) {
            assert_eq!(a.orders, b.orders, "{spec}");
            assert_eq!(a.record, b.record, "{spec}");
        }
    }
    assert!(off.iter().all(|o| o.inputs.is_empty()));
    // The first think: the commander's opener goal fired; its line names the reads with their values.
    let on = run(Some("opener_extractors,attack_wave:fired"));
    let first = &on[0].inputs;
    assert_eq!(first.len(), 1, "{first:?}");
    let line = &first[0];
    assert_eq!(
        (&line["t"], &line["rule"], &line["outcome"], &line["frame"]),
        (
            &"inputs".into(),
            &"opener_extractors".into(),
            &"fired".into(),
            &0.into()
        )
    );
    assert_eq!(line["chosen"].as_array().map(Vec::len), Some(1), "{line}");
    let read = |kind: &str, name: &str| {
        line["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["kind"] == kind && v["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {kind} {name} in {line}"))
    };
    // No extractor stands or is ordered at frame 0; the commander is the one idle builder.
    assert_eq!(read("define", "extractors")["value"], 0);
    assert_eq!(read("binding", "ordered")["value"], 0);
    // A class argument by its word.
    assert_eq!(
        read("binding", "ordered")["args"],
        serde_json::json!(["extractor"])
    );
    assert_eq!(
        read("query", "idle_builders")["value"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    // `attack_wave:fired`: a line only where it fired.
    assert!(on
        .iter()
        .flat_map(|o| &o.inputs)
        .all(|v| v["rule"] != "attack_wave" || v["outcome"] == "fired"));
    // An unknown form is refused.
    let mut rt = test_runtime();
    let l = runtime::LogInputs::parse("no_such_rule", 8, 1).expect("a spec");
    assert!(rt.set_log_inputs(l).unwrap_err().contains("no_such_rule"));
    assert!(runtime::LogInputs::parse("blob_go:later", 8, 1).is_err());
}

// The traced values: a small texts' parameterless defines and queries after a think, with the option off leaving the
// think's line without `values`.
fn values_runtime(text: &str) -> Runtime {
    let params = std::fs::read_to_string(dir("testdata/params.toml")).expect("the parameters");
    let loaded = runtime::load_sources(
        vec![taclang::Source {
            path: "vals.tacl".into(),
            text: text.into(),
            first_line: 1,
        }],
        &params,
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt
}

const VALUES_TEXT: &str = "define x: 1 = 1 + 1\ndefine truth: bool = 1 = 1\ndefine start: point = my_start(self)\nquery fighters: set(own_unit) = own(combat)\ndefine favourite: unit_type = kind_type(stout)\nquery ghost: unit_type = kind_type(bull)\nquery takes_one(T: unit_type): unit_type = T\n";

#[test]
fn trace_values_traces_the_named_forms_after_the_think_and_nothing_without() {
    // Off: the think's line has no `values` key.
    let mut off = values_runtime(VALUES_TEXT);
    let out_off = off.think(&kinds_state(1));
    assert!(out_off.record.get("values").is_none(), "{}", out_off.record);
    // On: each named form's value on the think's line; the unknown name and the parameterized one are null
    // (warned at set, not refused).
    let mut on = values_runtime(VALUES_TEXT);
    let names = runtime::parse_trace_values(
        "x, truth, start, fighters, favourite, ghost, no_such_form, takes_one",
    )
    .expect("a spec");
    assert_eq!(
        names,
        vec![
            "x",
            "truth",
            "start",
            "fighters",
            "favourite",
            "ghost",
            "no_such_form",
            "takes_one"
        ]
    );
    let warnings = on.set_trace_values(names);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(
        warnings.iter().any(|w| w.contains("no_such_form")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("takes_one")),
        "{warnings:?}"
    );
    let out = on.think(&kinds_state(1));
    assert_eq!(out.orders, out_off.orders);
    assert_eq!(
        out.record["values"],
        serde_json::json!({
            "x": 2,
            "truth": true,
            "start": [500, 500],
            "fighters": ["unit 2"],
            "favourite": "type armstump",
            "ghost": null,
            "no_such_form": null,
            "takes_one": null
        }),
        "{}",
        out.record
    );
    // Without `values` the two lines are the same.
    let mut stripped = out.record.clone();
    stripped.as_object_mut().unwrap().remove("values");
    assert_eq!(stripped, out_off.record);
    // The rule: duplicates dropped, a blank one refused like `--log-inputs`.
    assert_eq!(
        runtime::parse_trace_values("x, x,, y").expect("a spec"),
        vec!["x", "y"]
    );
    assert!(runtime::parse_trace_values(" ").is_err());
}

#[test]
fn trace_values_shows_a_big_set_by_its_size_and_a_fault_as_null() {
    // A set of more than eight members is its size; a form whose evaluation faults is null.
    let text = "query many: set(own_unit) = own(combat)\ndefine boom: 1 = 1 / (count(own(combat)) - count(own(combat)))\n";
    let mut rt = values_runtime(text);
    rt.set_trace_values(runtime::parse_trace_values("many, boom").expect("a spec"));
    let units: Vec<String> = (0..10)
        .map(|i| unit_json(101 + i, "armpw", 1000 + i, 500))
        .collect();
    let out = rt.think(&air_state(1, 30, &format!("[{}]", units.join(",")), "[]"));
    assert_eq!(
        out.record["values"],
        serde_json::json!({"many": {"n": 10}, "boom": null}),
        "{}",
        out.record
    );
}

#[test]
fn the_hello_gives_the_start_positions_and_the_wind() {
    let Msg::Hello(h) = &messages(GAME)[0] else {
        panic!("the first message is the hello")
    };
    assert_eq!(h.start_positions.len(), 10);
    assert_eq!(h.start, Some((1048.0, 3536.0)));
    assert!(h.wind.1 >= h.wind.0);
    let mut w = World::new(30, 30);
    w.hello(h);
    assert_eq!(w.start, (1048, 3536));
    assert_eq!(w.map, (6144, 4096));
}

#[test]
fn buildable_types_is_the_closure_of_the_first_states_build_options() {
    // buildable_types(): the types our side can come to build, the closure over the build options of the types our
    // units had in the first full state (here the commander, which builds a lab that builds a bot).
    let defs = r#"[{"name":"tcom","commander":true,"speed":50,"build_options":["tlab","tmex"],"metal":2700,"max_hp":3700},
{"name":"tlab","factory":true,"build_options":["tbot"],"metal":350,"max_hp":800},
{"name":"tbot","speed":80,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370},
{"name":"tmex","extractor":true,"build_options":[],"metal":50,"max_hp":300},
{"name":"tother","speed":80,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370}]"#;
    let line = format!(
        r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{{"id":1,"def":"tcom","x":400,"z":400,"hp":3700,"max_hp":3700,"build":1,"queue":0,"idle":true,"building":-1}}],"enemies":[],"defs":{},"metal_spots":[],"events":[]}}"#,
        defs.replace('\n', " ")
    );
    let st = match protocol::parse(&line).expect("a message") {
        Msg::State(s) => *s,
        other => panic!("a state, not {other:?}"),
    };
    let mut w = World::new(30, 30);
    w.update(&st, &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let Val::Set(all) = ctx.query(binding::Q_BUILDABLE_TYPES, &[]).unwrap() else {
        panic!("a set")
    };
    let named = |n: &str| Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64);
    for n in ["tcom", "tlab", "tbot", "tmex"] {
        assert!(all.contains(&named(n)), "{n} in {all:?}");
    }
    assert!(!all.contains(&named("tother")), "{all:?}");
}

#[test]
fn enemy_start_is_the_opposing_teams_start_not_the_farthest() {
    // enemy_start(): with the hello's `start_teams`, the start farthest from ours among the starts of teams on an
    // opposing ally team (not the farthest start of all, which is our ally's here); without them the farthest start;
    // before any hello, none.
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let hello = |start_teams: &str| {
        format!(
            r#"{{"v":1,"type":"hello","map_size":[4000,4000],"team":0,"ally_team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{{"x":400,"z":400}},{{"x":3900,"z":3900}},{{"x":3600,"z":400}},{{"x":3000,"z":500}}],"start":{{"x":400,"z":400}}{}}}"#,
            start_teams
        )
    };
    let with_teams = hello(
        r#","start_teams":[{"team":0,"ally_team":0},{"team":1,"ally_team":0},{"team":2,"ally_team":1},{"team":3,"ally_team":1}]"#,
    );
    let Msg::Hello(h) = protocol::parse(&with_teams).expect("a hello") else {
        panic!("a hello")
    };
    let mut w = World::new(30, 30);
    w.hello(&h);
    // The opponent's farthest start (3600, 400), not our ally's farthest (3900, 3900).
    assert_eq!(w.enemy_start(), Some((3600, 400)));
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    assert_eq!(
        ctx.query(binding::Q_ENEMY_START, &[]).unwrap(),
        binding::point((3600, 400))
    );
    // A hello without `start_teams`: the farthest start.
    let Msg::Hello(o) = protocol::parse(&hello("")).expect("a hello") else {
        panic!("a hello")
    };
    let mut w2 = World::new(30, 30);
    w2.hello(&o);
    assert_eq!(w2.enemy_start(), Some((3900, 3900)));
    // Before any hello: none.
    assert_eq!(World::new(30, 30).enemy_start(), None);
}

#[test]
fn enemies_are_seen_and_remembered_by_tier() {
    let msgs = messages(GAME);
    let mut w = World::new(30, 30);
    let mut seen_at = None;
    for m in &msgs {
        match m {
            Msg::Hello(h) => w.hello(h),
            Msg::State(st) => {
                w.update(st, &[]);
                if st.frame == 3180 {
                    seen_at = Some(w.enemies_at(true).count());
                }
            }
            _ => {}
        }
    }
    // At frame 3180 one enemy scout is in sight, its type known from the definitions the state carried.
    assert_eq!(seen_at, Some(1));
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let seen = Val::Ent(TIER_KIND, 0);
    let remembered = Val::Ent(TIER_KIND, 1);
    let Val::Set(all) = ctx
        .query(binding::Q_ENEMIES, &[remembered.clone()])
        .unwrap()
    else {
        panic!("a set")
    };
    let Val::Set(now) = ctx.query(binding::Q_ENEMIES, &[seen.clone()]).unwrap() else {
        panic!("a set")
    };
    assert!(all.len() >= now.len() && !all.is_empty());
    // An enemy remembered but out of sight is no enemy at the `seen` tier.
    if let Some(gone) = all.iter().find(|e| !now.contains(e)) {
        assert!(ctx
            .query(binding::Q_ENEMY_POS, &[gone.clone(), seen.clone()])
            .is_err());
        assert!(ctx
            .query(binding::Q_ENEMY_POS, &[gone.clone(), remembered.clone()])
            .is_ok());
    }
    // A scout has weapons; a radar blip of unknown type counts as armed.
    for e in all.iter() {
        assert_eq!(
            ctx.query(binding::Q_ENEMY_ARMED, &[e.clone(), remembered.clone()]),
            Ok(Val::Bool(true))
        );
    }
    let near = ctx
        .query(
            binding::Q_ENEMIES_NEAR,
            &[binding::point(w.start), Val::Num(1_000_000), remembered],
        )
        .unwrap();
    assert!(matches!(near, Val::Set(_)));
}

#[test]
fn the_enemy_base_and_the_rally_point_come_from_the_start_positions() {
    let mut rt = test_runtime();
    play(&mut rt, GAME);
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &Enums::new(&rt.program.enums).unwrap(),
    };
    let base = rt.program.defines["enemy_base"].call(&ctx, &[]).unwrap();
    // The start position farthest from ours (1048, 3536) on this map.
    assert_eq!(binding::xz(&base), Some((5064, 479)));
    let rally = rt.program.defines["rally_point"].call(&ctx, &[]).unwrap();
    let (x, z) = binding::xz(&rally).unwrap();
    // 800 elmos (the tests' rally distance) from the start toward the enemy's base.
    let d = crate::world::dist_milli((x, z), (1048, 3536));
    assert!((799_000..=801_000).contains(&d), "{d}");
}

#[test]
fn a_finished_factory_gets_its_rally_point_from_the_reaction() {
    let mut rt = test_runtime();
    let outs = play(&mut rt, GAME);
    // The state at frame 3450 reports the bot lab finished: the reaction gives the factory a move order (its
    // units' rally point), and the trace names the reaction.
    let rec = outs
        .iter()
        .map(|o| &o.record)
        .find(|r| r["frame"] == 3450)
        .expect("the state at frame 3450");
    let fired: Vec<&serde_json::Value> = rec["reactions"].as_array().unwrap().iter().collect();
    assert!(
        fired.iter().any(|r| r["rule"] == "factory_rally"),
        "{fired:?}"
    );
    let rally = rec["orders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["rule"] == "factory_rally")
        .expect("the rally order");
    assert_eq!(rally["cmd"], "move");
    let lab = rt
        .world
        .units
        .values()
        .find(|u| rt.world.types[u.ty].class == Class::Factory)
        .unwrap();
    assert_eq!(rally["unit"], lab.id);
}

#[test]
fn the_leash_refuses_a_commander_s_far_build_only() {
    let st = &states("first_state_v010.jsonl")[0];
    let rt = test_runtime();
    let mut w = World::new(30, 30);
    w.update(st, &[]);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let com = Val::Ent(OWN, *w.units.keys().next().unwrap());
    let leash = &rt.program.constraints["commander_leash"];
    let build = |at: (i64, i64)| {
        leash
            .refuses(
                &ctx,
                "build",
                &[("unit", com.clone()), ("at", binding::point(at))],
            )
            .unwrap()
    };
    // The tests' leash is 1500 elmos from the start (1048, 3536).
    assert!(build((5064, 479)));
    assert!(!build((1300, 3300)));
}

#[test]
fn a_refused_order_is_an_event_at_the_order_s_place() {
    let msgs = messages(GAME);
    let mut w = World::new(30, 30);
    let mut refused = Vec::new();
    for m in &msgs {
        match m {
            Msg::Hello(h) => w.hello(h),
            Msg::State(st) => {
                let rejected: Vec<i64> = st
                    .events
                    .iter()
                    .filter(|e| e.kind == "order_rejected")
                    .map(|e| e.unit)
                    .collect();
                // As if the previous think had sent one order for each refused unit, a build at (100, 200).
                let last: Vec<(i64, Option<(i64, i64)>)> =
                    rejected.iter().map(|&u| (u, Some((100, 200)))).collect();
                refused.extend(
                    w.update(st, &last)
                        .into_iter()
                        .filter(|e| e.name == "refused"),
                );
            }
            _ => {}
        }
    }
    assert!(!refused.is_empty());
    assert!(refused
        .iter()
        .all(|e| e.at == (100, 200) && !e.note.is_empty()));
}

/// A state of the tests' own: one finished fighter (id 7) with an empty queue, `extra` added to its fields and `events`
/// as the state's events.
fn fighter_state(seq: i64, extra: &str, events: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":[{{"id":7,"def":"fighter","x":100,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1{extra}}}],"defs":[{{"name":"fighter","speed":50,"weapons":1}}],"events":[{events}]}}"#,
        frame = seq * 30
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// The tests' own counter table (testdata/counters.toml).
fn test_counters() -> Arc<Counters> {
    let text = std::fs::read_to_string(dir("testdata").join("counters.toml")).expect("the table");
    Arc::new(Counters::parse(&text, "testdata/counters.toml").expect("a table"))
}

/// A state of the tests' own for the counter queries: our factory `plant` (id 1, it makes dart, lob, flak and the
/// water-bound boat) and one `lob` (id 2); the enemies `enemies` as (id, def or none).
fn counter_state(seq: i64, enemies: &[(i64, Option<&str>)]) -> State {
    let defs = r#"[
        {"name":"plant","factory":true,"builder":true,"metal":500,"build_options":["dart","lob","flak","boat"]},
        {"name":"dart","speed":100,"weapons":1,"ground_weapons":1,"metal":50},
        {"name":"lob","speed":40,"weapons":1,"ground_weapons":1,"metal":150},
        {"name":"flak","speed":50,"weapons":1,"metal":100},
        {"name":"boat","speed":60,"weapons":1,"ground_weapons":1,"water":true,"metal":100},
        {"name":"e_slow","speed":40,"weapons":1,"ground_weapons":1,"metal":200},
        {"name":"e_bird","speed":200,"weapons":1,"ground_weapons":1,"air":true,"metal":100},
        {"name":"e_tower","weapons":1,"ground_weapons":1,"metal":300},
        {"name":"e_boss","commander":true,"builder":true,"speed":30,"weapons":1,"ground_weapons":1,"metal":2000}]"#;
    let units = r#"[
        {"id":1,"def":"plant","x":100,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1},
        {"id":2,"def":"lob","x":120,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1}]"#;
    let enemies: Vec<String> = enemies
        .iter()
        .map(|(id, d)| match d {
            Some(d) => format!(r#"{{"id":{id},"def":"{d}","team":1,"x":900,"z":900}}"#),
            None => format!(r#"{{"id":{id},"team":1,"x":900,"z":900}}"#),
        })
        .collect();
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":{units},"defs":{defs},"enemies":[{e}],"events":[]}}"#,
        frame = seq * 30,
        e = enemies.join(",")
    );
    match protocol::parse(&line.replace('\n', " ")).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn the_counter_queries_answer_from_the_table_and_the_enemies_known() {
    let all = [
        (10, Some("e_slow")),
        (11, Some("e_bird")),
        (12, Some("e_tower")),
        (13, Some("e_boss")),
        (14, None),
    ];
    let mut w = World::new(30, 30);
    w.counters = test_counters();
    w.counter_cover = 1.0;
    w.update(&counter_state(1, &all), &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let seen = Val::Ent(TIER_KIND, 0);
    let remembered = Val::Ent(TIER_KIND, 1);
    let ty = |w: &World, n: &str| Val::Ent(TYPE, w.type_of_name(n).expect(n) as i64);
    {
        let ctx = Ctx {
            w: &w,
            facts: &facts,
            enums: &enums,
        };
        let q = |id: u16, a: &[Val]| ctx.query(id, a).unwrap();
        // counter: the table's strength, in thousandths; a radar blip is answered by nothing.
        let dart = ty(&w, "dart");
        let e = |id: i64| Val::Ent(binding::ENEMY, id);
        assert_eq!(
            q(binding::Q_COUNTER, &[dart.clone(), e(10), seen.clone()]),
            Val::Num(3000)
        );
        assert_eq!(
            q(binding::Q_COUNTER, &[dart.clone(), e(11), seen.clone()]),
            Val::Num(0)
        );
        assert_eq!(
            q(binding::Q_COUNTER, &[dart.clone(), e(14), seen.clone()]),
            Val::Num(0)
        );
        // counter_value: e_slow's 200 metal at 3 of 3 for a dart (the commander left out); 300 of towers for a lob;
        // 100 of aircraft for the flak.
        assert_eq!(
            q(binding::Q_COUNTER_VALUE, &[dart, seen.clone()]),
            Val::Num(200_000)
        );
        assert_eq!(
            q(binding::Q_COUNTER_VALUE, &[ty(&w, "lob"), seen.clone()]),
            Val::Num(300_000)
        );
        assert_eq!(
            q(binding::Q_COUNTER_VALUE, &[ty(&w, "flak"), seen.clone()]),
            Val::Num(100_000)
        );
        // counter_for: the lob answers most (300), but the lob we have (150) covers half of it: the dart (200). The
        // water-bound boat (also 200 by its own row) is never chosen.
        assert_eq!(
            q(binding::Q_COUNTER_FOR, &[Val::Ent(OWN, 1), seen.clone()]),
            ty(&w, "dart")
        );
        // Not one of our units: an error, not a guess.
        assert!(ctx
            .query(binding::Q_COUNTER_FOR, &[Val::Ent(OWN, 99), seen.clone()])
            .is_err());
    }
    // Without cover the lob answers most.
    w.counter_cover = 0.0;
    {
        let ctx = Ctx {
            w: &w,
            facts: &facts,
            enums: &enums,
        };
        assert_eq!(
            ctx.query(binding::Q_COUNTER_FOR, &[Val::Ent(OWN, 1), seen.clone()])
                .unwrap(),
            ty(&w, "lob")
        );
    }
    // A state later only the aircraft and the commander are in sight: the flak answers what is seen, the lob still
    // what is remembered.
    w.update(
        &counter_state(2, &[(11, Some("e_bird")), (13, Some("e_boss"))]),
        &[],
    );
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let q = |id: u16, a: &[Val]| ctx.query(id, a).unwrap();
    assert_eq!(
        q(binding::Q_COUNTER_FOR, &[Val::Ent(OWN, 1), seen.clone()]),
        ty(&w, "flak")
    );
    assert_eq!(
        q(
            binding::Q_COUNTER_FOR,
            &[Val::Ent(OWN, 1), remembered.clone()]
        ),
        ty(&w, "lob")
    );
    assert_eq!(
        q(binding::Q_COUNTER_VALUE, &[ty(&w, "lob"), seen.clone()]),
        Val::Num(0)
    );
    // An enemy out of sight is no enemy at the `seen` tier.
    assert!(ctx
        .query(
            binding::Q_COUNTER,
            &[ty(&w, "dart"), Val::Ent(binding::ENEMY, 10), seen.clone()]
        )
        .is_err());
    // Only a commander in sight: nothing to answer, none.
    let mut lone = World::new(30, 30);
    lone.counters = test_counters();
    lone.update(&counter_state(1, &[(13, Some("e_boss"))]), &[]);
    let ctx = Ctx {
        w: &lone,
        facts: &facts,
        enums: &enums,
    };
    assert_eq!(
        ctx.query(binding::Q_COUNTER_FOR, &[Val::Ent(OWN, 1), seen])
            .unwrap(),
        Val::None
    );
}

#[test]
fn a_text_builds_the_counter_in_one_line_and_falls_back_without_one() {
    // v0's texts plus one goal: a factory makes counter_for's type, else (none: nothing known to answer) the sturdiest
    // fighter. It must check, compile and run against the recorded game.
    let texts = std::env::temp_dir().join(format!("taclang_bar_counter_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            std::fs::copy(&p, texts.join(p.file_name().expect("a name"))).expect("a copy");
        }
    }
    std::fs::write(
        texts.join("zz_counters.tacl"),
        "query sturdy_for(F: own_unit): unit_type =\n    argmax over T in {T in options(F) : class_of(T) = combat and T.ground and not T.air and not T.water} of T.hp / T.cost\n\n\
         query pick_for(F: own_unit): unit_type =\n    counter_for(F, remembered) if counter_for(F, remembered) != none;\n    sturdy_for(F)              otherwise\n\n\
         goal factory_counters \"a factory makes the counter to the enemy army remembered, else the sturdiest fighter\"\n  scope    any\n  each     F in own(factory) : F.done and queue_length(F) < bar.factory_queue\n  where    T = pick_for(F)\n  score    0\n  wants    none\n  do       build(unit: F, type: T, at: pos(F))\n  claims   command(F)\n  priority P1\n",
    )
    .expect("the extra goal");
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"));
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    // The built-in table is for the same game version as the kinds table. The recorded game's enemy is a rover
    // scout, which the tests' table does not name.
    assert_eq!(rt.world.counters.bar, Kinds::builtin().bar);
    rt.world.counters = test_counters();
    let outs = play(&mut rt, GAME);
    let decided: Vec<&serde_json::Value> = outs
        .iter()
        .flat_map(|o| o.record["decisions"].as_array().into_iter().flatten())
        .filter(|d| d["rule"] == "factory_counters")
        .collect();
    assert!(!decided.is_empty(), "the goal was never evaluated");
    assert!(
        decided.iter().all(|d| d["outcome"] != "fault"),
        "{decided:?}"
    );
    // At the end of the recorded game: with the tests' table (the recorded types fall back to its `fast` role, the
    // enemy's rover too) the text's pick is counter_for's type; with an empty table nothing is answered, counter_for is
    // none and the pick falls back to the sturdiest fighter.
    let enums = Enums::new(&rt.program.enums).unwrap();
    let lab = rt
        .world
        .units
        .values()
        .find(|u| rt.world.types[u.ty].class == Class::Factory)
        .map(|u| Val::Ent(OWN, u.id))
        .expect("the bot lab");
    let remembered = Val::Ent(TIER_KIND, 1);
    let pick = |w: &World| {
        let ctx = Ctx {
            w,
            facts: &rt.facts,
            enums: &enums,
        };
        let counter = ctx
            .query(binding::Q_COUNTER_FOR, &[lab.clone(), remembered.clone()])
            .unwrap();
        let pick = rt.program.defines["pick_for"]
            .call(&ctx, &[lab.clone()])
            .unwrap();
        let sturdy = rt.program.defines["sturdy_for"]
            .call(&ctx, &[lab.clone()])
            .unwrap();
        (counter, pick, sturdy)
    };
    let (counter, picked, _) = pick(&rt.world);
    assert!(matches!(counter, Val::Ent(TYPE, _)), "{counter:?}");
    assert_eq!(picked, counter);
    let mut bare = World::new(30, 30);
    std::mem::swap(&mut bare, &mut rt.world);
    bare.counters = Arc::new(Counters::default());
    let (counter, picked, sturdy) = pick(&bare);
    assert_eq!(counter, Val::None);
    assert!(matches!(sturdy, Val::Ent(TYPE, _)), "{sturdy:?}");
    assert_eq!(picked, sturdy);
}

#[test]
fn the_built_in_counter_table_reads_and_covers_both_factions() {
    // Structural only: the table parses, names its BAR version and gives a role to the land units of both factions
    // that BAR's own AI builds in the first twenty minutes (and the basic aircraft); no strength is asserted.
    let c = Counters::builtin().expect("the built-in table");
    assert_eq!(c.bar, Kinds::builtin().bar);
    assert_eq!(c.max, 3.0);
    for u in [
        "armpw",
        "armflea",
        "armfav",
        "armflash",
        "armstump",
        "armjanus",
        "armart",
        "armbull",
        "armham",
        "armrock",
        "armmav",
        "armfido",
        "armlatnk",
        "armllt",
        "armbeamer",
        "armhlt",
        "armclaw",
        "armguard",
        "armpb",
        "armanni",
        "armamb",
        "armfig",
        "armthund",
        "armkam",
        "corak",
        "corgator",
        "corraid",
        "corlevlr",
        "corwolv",
        "corthud",
        "corstorm",
        "correap",
        "corllt",
        "corhlt",
        "corveng",
        "corshad",
    ] {
        assert!(c.units.contains_key(u), "{u} has no role");
    }
    assert!(
        c.fallback_air.is_some() && c.fallback_combat.is_some() && c.fallback_defence.is_some()
    );
}

#[test]
fn the_built_in_tables_name_legions_units_and_give_them_roles() {
    // Legion: a role where the game's own text of the unit says what it is (its tooltip in brackets), a unit kind for
    // each, and the names the factions share are one group.
    let c = Counters::builtin().unwrap();
    let k = Kinds::builtin();
    for (u, role) in [
        ("legscout", "scout"),               // Light Scout Vehicle
        ("legstr", "raider"),                // Fast Raider Bot
        ("legmrv", "raider"),                // Fast Burst-Fire Raiding Vehicle
        ("leglob", "assault"),               // Light Plasma Bot
        ("legshot", "riot"),                 // Shielded Riot Defence Bot
        ("legbal", "skirmisher"),            // Medium Rocket Bot
        ("legaskirmtank", "skirmisher"),     // Medium Burst-Fire Skirmisher Tank
        ("legbar", "artillery"),             // Napalm Artillery
        ("legamcluster", "artillery"),       // Mobile Cluster Artillery Vehicle
        ("legsrail", "anti_heavy"),          // All-Terrain Heavy Railgun
        ("legaheattank", "heavy_assault"),   // Heavy Assault Heatray Tank
        ("legaabot", "aa"),                  // Amphibious Anti-Air Bot
        ("legfig", "fighter"),               // Fighter / Scout Drone
        ("legmos", "gunship"),               // Light Gunship with Stockpiling Rockets
        ("leglht", "tower_light"),           // Light Heat Ray Tower
        ("legcluster", "tower_artillery"),   // Area Control Cluster Artillery
        ("legrl", "tower_aa"),               // Light Anti-Air Tower
        ("legtl", "tower_torpedo"),          // Offshore Torpedo Launcher
        ("legnavysub", "submarine"),         // Combat Submarine
        ("leganavybattlesub", "sub_hunter"), // Fast Assault Submarine
    ] {
        assert_eq!(c.units.get(u).map(String::as_str), Some(role), "{u}");
        assert!(k.caps[u].contains("legion"), "{u}");
    }
    assert!(!k.caps["armpw"].contains("legion") && !k.caps["corak"].contains("legion"));
    for (group, def) in [
        ("metal_extractor", "legmex"),
        ("bot_lab", "leglab"),
        ("radar_tower", "legrad"),
        ("advanced_vehicle_plant", "legavp"),
    ] {
        let Kind::Group(defs) = &k.kinds[k.get(group).unwrap()] else {
            panic!("{group} is no group")
        };
        assert!(defs.contains(def), "{def} is not in {group}");
    }
}

#[test]
fn the_built_in_counter_table_covers_the_navy_and_what_cannot_hit_what() {
    // The navy, hovercraft, amphibious units, naval towers and seaplanes. Only the facts the sources state are
    // asserted, not the judged strengths: the official guide "Basics on sea warfare" ("Hovercraft ... cannot be
    // targeted by torpedoes and depth charges"; submarines "can only be seen with sonar and targeted by torpedoes,
    // depth charges, or the Commander laser"), the unit pages (torpedo launchers: "It cannot attack land and air units,
    // including hovercraft"; Ellysaw: submarines, "against which they have no weapon"; Despot: "it cannot target the
    // underwater vessel"; Manta: "useless vs. subs"; Corsair: "a good counter against submarines"; Barracuda: "used to
    // hunt other submarines, especially T2 battle submarines"; Puffin: "take out those pesky submarines"), and the
    // game's weapon definitions (torpedoes only target NOTHOVER, bombs NOTSUB, anti-air VTOL).
    let c = Counters::builtin().expect("the built-in table");
    let role = |u: &str| c.units.get(u).map(String::as_str);
    for (u, r) in [
        ("armpt", "ship_patrol"),
        ("corpt", "ship_patrol"),
        ("armdecade", "ship_raider"),
        ("coresupp", "ship_raider"),
        ("armpship", "ship_frigate"),
        ("corpship", "ship_frigate"),
        ("armroy", "ship_destroyer"),
        ("corroy", "ship_destroyer"),
        ("armcrus", "ship_cruiser"),
        ("corcrus", "ship_cruiser"),
        ("armmship", "ship_artillery"),
        ("cormship", "ship_artillery"),
        ("armbats", "ship_heavy"),
        ("corbats", "ship_heavy"),
        ("armaas", "ship_aa"),
        ("corarch", "ship_aa"),
        ("armsub", "submarine"),
        ("corsub", "submarine"),
        ("armserp", "battle_sub"),
        ("corssub", "battle_sub"),
        ("armsubk", "sub_hunter"),
        ("corshark", "sub_hunter"),
        ("armtl", "tower_torpedo"),
        ("cortl", "tower_torpedo"),
        ("armdl", "tower_torpedo"),
        ("cordl", "tower_torpedo"),
        ("armatl", "tower_torpedo"),
        ("coratl", "tower_torpedo"),
        ("armfhlt", "tower_naval"),
        ("corfhlt", "tower_naval"),
        ("armfrt", "tower_naval_aa"),
        ("corfrt", "tower_naval_aa"),
        ("armseap", "air_torpedo"),
        ("corseap", "air_torpedo"),
        // The Seeker is the site's "Fast Attack Hovercraft", the Possum its "Hovercraft Rocket Launcher" ("Good for
        // taking out defensive structures"); both must have their own role, not the fallback, assault.
        ("armsh", "raider"),
        ("corsh", "raider"),
        ("armmh", "artillery"),
        ("cormh", "artillery"),
        ("armah", "aa"),
        ("corah", "aa"),
    ] {
        assert_eq!(role(u), Some(r), "{u}");
    }
    for u in [
        "armanac", "corsnap", "corhal", "armamph", "coramph", "armsfig", "armsb", "armsaber",
    ] {
        assert!(c.units.contains_key(u), "{u} has no role");
    }
    let s = |ours: &str, theirs: &str| {
        let d = |n: &str| protocol::DefMsg {
            name: n.into(),
            ..Default::default()
        };
        c.strength(&d(ours), &d(theirs))
    };
    // Torpedoes never hit a hovercraft, a land unit or an aircraft.
    for torpedo in [
        "armtl", "cortl", "armdl", "cordl", "armatl", "coratl", "armsub", "corssub", "armsubk",
        "armseap",
    ] {
        for target in [
            "armsh", "corsh", "armanac", "corsnap", "corhal", "armmh", "armah", "armpw", "corak",
            "armstump", "armthund", "armfig",
        ] {
            assert_eq!(s(torpedo, target), 0.0, "{torpedo} against {target}");
        }
    }
    // Nothing but torpedoes and depth charges hits a submarine: not land units and towers, hovercraft, ships without
    // them, floating towers or aircraft.
    let land = ["armpw", "corak", "armstump", "armllt", "corhlt"];
    let hover = ["armsh", "armanac", "corhal", "armmh", "armah"];
    let ships = [
        "armpt",
        "armdecade",
        "armpship",
        "corpship",
        "armmship",
        "armbats",
        "corbats",
        "armaas",
    ];
    let floating = ["armfhlt", "corfhlt", "armfrt"];
    let air = ["armthund", "armsb", "armkam", "armsaber", "armfig"];
    for surface in land
        .iter()
        .chain(&hover)
        .chain(&ships)
        .chain(&floating)
        .chain(&air)
    {
        for sub in [
            "armsub", "corsub", "armserp", "corssub", "armsubk", "corshark",
        ] {
            assert_eq!(s(surface, sub), 0.0, "{surface} against {sub}");
        }
    }
    // ... and they do: the destroyers' depth charges, the hunters against battle submarines, the torpedo seaplanes.
    assert!(s("armroy", "corsub") > 0.0 && s("corroy", "armsub") > 0.0);
    assert_eq!(s("armsubk", "corssub"), 3.0);
    assert_eq!(s("corshark", "armserp"), 3.0);
    assert!(s("armseap", "corsub") > 0.0 && s("corseap", "armserp") > 0.0);
    // Hovercraft clear torpedo launchers, which cannot answer them (the advanced-mechanics guide).
    assert!(s("armsh", "armtl") > 0.0 && s("armanac", "cortl") > 0.0);
}

#[test]
fn a_unit_ordered_for_the_previous_state_is_busy_while_the_order_travels() {
    // A state without `pending`: an order reaches the simulation up to about a state later, so the state right after it
    // may still show the unit's old, empty queue.
    let older = fighter_state(1, "", "");
    assert_eq!(older.units[0].pending, None);
    let mut w = World::new(30, 30);
    w.update(&older, &[]);
    assert!(w.units[&7].idle);
    let fight = [(7, Some((900, 900)))];
    w.update(&fighter_state(2, "", ""), &fight);
    assert!(!w.units[&7].idle, "ordered for the previous state");
    // A state later the order has arrived: an empty queue then means the unit is done.
    w.update(&fighter_state(3, "", ""), &[]);
    assert!(w.units[&7].idle);
    // An order the bridge refused never travels.
    let refused =
        r#"{"type":"order_rejected","order":2,"unit":7,"cmd":"fight","reason":"needs x and z"}"#;
    w.update(&fighter_state(4, "", refused), &[(8, None), (7, None)]);
    assert!(w.units[&7].idle, "its order was refused");
    w.update(&fighter_state(5, "", refused), &[(7, None), (7, None)]);
    assert!(!w.units[&7].idle, "one of its two orders was not refused");
    // With `pending` the bridge counts the orders on their way in `queue` already: its `idle` stands.
    let newer = fighter_state(6, r#","pending":0"#, "");
    assert_eq!(newer.units[0].pending, Some(0));
    w.update(&newer, &fight);
    assert!(w.units[&7].idle);
}

/// A replay's recorded refusal names the recorded message's index, which in the replay's own message may hold another
/// unit's order (a constructor's refusal could then be placed at a factory's build order). The refusal's place is its
/// own unit's order: the indexed one where its unit is the refused unit, else the unit's first order in the message,
/// else the unit's position.
#[test]
fn a_refusals_place_is_its_own_units_order_whatever_the_index_holds() {
    let refused =
        r#"{"type":"order_rejected","order":1,"unit":7,"cmd":"fight","reason":"needs x and z"}"#;
    let place = |orders: &[(i64, Option<(i64, i64)>)]| {
        let mut w = World::new(30, 30);
        w.update(&fighter_state(1, "", ""), &[]);
        let ev = w.update(&fighter_state(2, "", refused), orders);
        ev.iter()
            .find(|e| e.name == "refused")
            .map(|e| e.at)
            .expect("a refused event")
    };
    // the index holds the unit's own order (a live game): its place
    assert_eq!(
        place(&[(7, Some((900, 900))), (8, Some((100, 100)))]),
        (900, 900)
    );
    // the index holds another unit's order (a replay): the refused unit's own order
    assert_eq!(
        place(&[(8, Some((100, 100))), (7, Some((900, 900)))]),
        (900, 900)
    );
    // no order of the unit in the message: the unit's position
    let at = {
        let mut w = World::new(30, 30);
        w.update(&fighter_state(1, "", ""), &[]);
        (w.units[&7].x, w.units[&7].z)
    };
    assert_eq!(place(&[(8, Some((100, 100)))]), at);
}

#[test]
fn after_the_game_over_a_state_is_answered_without_a_think_or_an_order() {
    // the game is decided at the bridge's game_over; a harness may let it run on, and every state after it gets an
    // empty order list (lockstep waits for it) instead of a think.
    let st = &states("first_state_v010.jsonl")[0];
    let mut rt = test_runtime();
    let (line, out) = crate::answer(&mut rt, st, false);
    let out = out.expect("a think before the game over");
    assert_eq!(out.orders.len(), 1);
    let sent: serde_json::Value = serde_json::from_str(&line).expect("an orders line");
    assert_eq!(sent["orders"].as_array().map(Vec::len), Some(1));
    let (thinks, orders) = (rt.thinks, rt.orders_sent);
    let (line, out) = crate::answer(&mut rt, st, true);
    assert!(out.is_none(), "no think after the game over");
    assert_eq!((rt.thinks, rt.orders_sent), (thinks, orders));
    let sent: serde_json::Value = serde_json::from_str(&line).expect("an orders line");
    assert_eq!(sent["type"], "orders");
    assert_eq!(sent["ack"], st.seq);
    assert_eq!(sent["orders"], serde_json::json!([]));
}

// ---------------------------------------------------------------------------------------------------------------------
// Micro thinks: the micro rule set (micro/micro.tacl) on v0, with the tests' own parameters
// (testdata/params_micro.toml) and hand-made states.

/// The `config` message of a runtime with micro loops, with these features and widgets turned off.
fn config_of(tag: &str, features: Option<(i64, f64)>, widgets_off: &[String]) -> String {
    let mut rt = micro_runtime(tag);
    rt.features = features;
    protocol::config_line(crate::config_fields(&rt, widgets_off).expect("a config"))
}

/// v0's texts with the micro rule set: its tactic spawned by v0's army campaign (nothing else changes), in a temp
/// folder of the test's own.
fn micro_runtime(tag: &str) -> Runtime {
    micro_runtime_with(tag, "")
}

/// `micro_runtime` with lines added to the parameters' last table, `[host]`.
fn micro_runtime_with(tag: &str, host_extra: &str) -> Runtime {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_micro_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            let name = p.file_name().expect("a name").to_owned();
            let text = std::fs::read_to_string(&p)
                .expect("a text")
                .replace("\r\n", "\n");
            let text = match name.to_str() {
                Some("loops.tacl") => text.replace(
                    "  serves   fight\n",
                    "  serves   fight\n  spawn    tactic micro for self\n",
                ),
                _ => text,
            };
            std::fs::write(texts.join(name), text).expect("a copy");
        }
    }
    std::fs::copy(dir("micro").join("micro.tacl"), texts.join("micro.tacl")).expect("micro.tacl");
    let params = texts.join("params.toml");
    let text = std::fs::read_to_string(dir("testdata/params_micro.toml")).expect("the parameters");
    std::fs::write(&params, format!("{text}\n{host_extra}\n")).expect("the parameters copied");
    let loaded = runtime::load(&texts, &params);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    let hello = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.4.0","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{"x":500,"z":500},{"x":5500,"z":3500}],"start":{"x":500,"z":500}}"#;
    match protocol::parse(hello).expect("a hello") {
        Msg::Hello(h) => rt.world.hello(&h),
        other => panic!("a hello, not {other:?}"),
    }
    rt
}

/// The tests' unit types, with the tests' own numbers: our skirmisher (named `armmav`, the Gunslinger, so the kinds
/// table makes it micro-able; range 500, speed 60, 50 damage a second), the enemy's brute (range 200, speed 40) and
/// longshot (range 900, speed 80); a two-weapon type with the Whistler's ranges (`armsam`: an anti-air missile of 700,
/// a ground missile of 550, as the game's unit definitions give them; not micro-able), a commander (`armcom`), a flyer
/// (aircraft, ground range 300, no anti-air), a flak (anti-air only, 800) and a tower (range 300). The brute, longshot,
/// flyer, flak and tower come with all three ranges or with `range` alone (both ranges then read as `range`).
const MICRO_DEFS: &str = r#"[{"name":"armmav","speed":60,"weapons":1,"ground_weapons":1,"range":500,"ground_range":500,"air_range":0,"dps":50,"metal":100,"max_hp":500},
{"name":"brute","speed":40,"weapons":1,"ground_weapons":1,"range":200,"dps":80,"metal":200,"max_hp":1000},
{"name":"longshot","speed":80,"weapons":1,"ground_weapons":1,"range":900,"dps":30,"metal":300,"max_hp":400},
{"name":"armsam","speed":55,"weapons":2,"ground_weapons":1,"range":700,"ground_range":550,"air_range":700,"dps":26,"metal":150,"max_hp":820},
{"name":"armcom","speed":37.5,"builder":true,"commander":true,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":300,"dps":100,"metal":2700,"max_hp":3700},
{"name":"flyer","speed":200,"air":true,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"dps":40,"metal":100,"max_hp":300},
{"name":"flak","speed":50,"weapons":1,"ground_weapons":0,"range":800,"ground_range":0,"air_range":800,"dps":0,"metal":150,"max_hp":600},
{"name":"tower","speed":0,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"dps":60,"metal":150,"max_hp":1500}]"#;

fn skirm(id: i64, x: i64, z: i64, hp: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armmav","x":{x},"z":{z},"hp":{hp},"max_hp":500,"build":1,"queue":0,"pending":0,"idle":true,"building":-1,"vx":0,"vz":0,"reloaded":true}}"#
    )
}

/// One of our units of a type, at full health (1000 of 1000).
fn ours(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":1000,"max_hp":1000,"build":1,"queue":0,"pending":0,"idle":true,"building":-1,"vx":0,"vz":0}}"#
    )
}

/// The orders of a think's or a micro think's list for one command.
fn cmd_orders<'a>(orders: &'a [protocol::Order], cmd: &str) -> Vec<&'a protocol::Order> {
    orders.iter().filter(|o| o.cmd == cmd).collect()
}

fn foe(id: i64, def: &str, x: i64, z: i64, hp: i64) -> String {
    format!(r#"{{"id":{id},"def":"{def}","team":1,"x":{x},"z":{z},"vx":-10,"vz":0,"hp":{hp}}}"#)
}

/// A `state` or `micro` message of the tests' own (`extra`: more fields, starting with a comma).
fn micro_msg(
    kind: &str,
    seq: i64,
    frame: i64,
    units: &[String],
    enemies: &[String],
    extra: &str,
) -> State {
    let line = format!(
        r#"{{"v":1,"type":"{kind}","seq":{seq},"frame":{frame},"units":[{}],"enemies":[{}],"defs":{}{extra}}}"#,
        units.join(","),
        enemies.join(","),
        MICRO_DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) | Msg::Micro(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn rec_orders<'a>(rec: &'a serde_json::Value, rule: &str) -> Vec<&'a serde_json::Value> {
    rec["orders"]
        .as_array()
        .map(|a| a.iter().filter(|o| o["rule"] == rule).collect())
        .unwrap_or_default()
}

#[test]
fn micro_texts_ask_for_micro_states_and_old_texts_do_not() {
    let rt = micro_runtime("config");
    // The micro loop's cycle, 0.1 s, is 3 frames; the reach the tests' 200 elmos.
    assert_eq!(rt.micro_config(), Some((3, 200)));
    let tree = rt.tree_json();
    let micro = tree
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["loop"] == "micro")
        .expect("the micro loop");
    assert_eq!(micro["micro_frames"], 3);
    assert_eq!(micro["parent"], "army");
    // v0 alone has no micro loop: the bridge is not asked, and a micro state (which a bridge never sends it) gives
    // nothing and breaks nothing.
    let mut old = test_runtime();
    assert_eq!(old.micro_config(), None);
    let st = micro_msg(
        "micro",
        1,
        33,
        &[skirm(7, 2000, 2000, 500)],
        &[foe(50, "brute", 2300, 2000, 1000)],
        "",
    );
    let out = old.micro_think(&st);
    assert!(out.orders.is_empty());
    assert_eq!(old.faults, 0);
    // The micro tick rate is a parameter: host.micro_frames = 2 asks for 15 micro states a second.
    assert_eq!(
        micro_runtime_with("rate", "micro_frames = 2").micro_config(),
        Some((2, 200))
    );
}

#[test]
fn vignette_micro_a_skirmisher_kites_a_slower_brute_then_focuses_it() {
    let mut rt = micro_runtime("kite");
    let us = [skirm(7, 2000, 2000, 500)];
    let far = [foe(50, "brute", 2600, 2000, 1000)];
    let them = [foe(50, "brute", 2300, 2000, 1000)];
    // The brute 600 elmos away: engaged (within 500 + 200), nothing to kite or focus.
    let out = rt.think(&micro_msg("state", 1, 30, &us, &far, ""));
    assert!(rec_orders(&out.record, "kite").is_empty());
    // A micro tick 3 frames later the brute is 300 elmos away, inside the skirmisher's 500 less the 40 of margin, and
    // shorter-ranged: one step of 120 elmos straight away from it, at the queue's front; and the focus, the game's
    // set-target on it. A set-target claims only the unit's target, so both go out in the same tick.
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &us, &them, ""));
    assert_eq!(out.orders.len(), 2, "{:?}", rt.micro_sum.decisions);
    let step = cmd_orders(&out.orders, "move");
    assert_eq!(step.len(), 1);
    assert_eq!(
        (step[0].unit, step[0].front, step[0].at),
        (7, true, Some((1880, 2000)))
    );
    let focus = cmd_orders(&out.orders, "set_target");
    assert_eq!((focus[0].unit, focus[0].target), (7, Some(50)));
    // The next tick has nothing new to say: the step is a repeat, the set-target stands.
    let out = rt.micro_think(&micro_msg("micro", 3, 36, &us, &them, ""));
    assert!(out.orders.is_empty(), "{:?}", out.orders);
    let (line, log) = rt.take_micro().expect("two micro ticks");
    assert_eq!(line["t"], "micro");
    assert_eq!(line["ticks"], 2);
    assert_eq!(line["orders"].as_array().map(Vec::len), Some(2));
    assert!(line["repeats"].as_u64().unwrap() >= 2, "{line}");
    assert!(
        log.contains("micro: 2 orders in 2 ticks (focus_fire 1, kite 1)"),
        "{log}"
    );
    assert!(rt.take_micro().is_none(), "the sum starts afresh");
    // The full think at frame 60 runs the micro loop too: v0's gather_army (P3) wanted the same fighter; the kite step
    // of frame 33 still holds it (until frame 63).
    let out = rt.think(&micro_msg("state", 4, 60, &us, &them, ""));
    let gather = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "gather_army")
        .unwrap();
    assert_eq!(gather["outcome"], "refused", "{gather}");
}

#[test]
fn vignette_micro_holds_keep_the_one_second_forms_off_and_the_other_way_round() {
    let mut rt = micro_runtime("holds");
    let us = [skirm(7, 2000, 2000, 500)];
    let near = [foe(50, "brute", 2300, 2000, 1000)];
    // Out of the skirmisher's range (600), still within its reach (500 + 200): engaged, but nothing to kite or focus.
    let far = [foe(50, "brute", 2600, 2000, 1000)];
    rt.think(&micro_msg("state", 1, 30, &us, &far, ""));
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &us, &near, ""));
    assert_eq!(cmd_orders(&out.orders, "move").len(), 1, "{:?}", out.orders);
    // A full think at frame 60: the kite step of frame 33 holds the fighter until frame 63 against the 1-second forms
    // of its priority or lower: v0's gather_army (P3) is refused by the micro hold.
    let out = rt.think(&micro_msg("state", 3, 60, &us, &far, ""));
    let gather = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "gather_army")
        .unwrap()
        .clone();
    assert_eq!(gather["outcome"], "refused", "{gather}");
    assert!(
        gather["refusals"]
            .as_object()
            .unwrap()
            .keys()
            .any(|k| k == "claimed by kite (micro hold)"),
        "{gather}"
    );
    // A second later the hold has run out: gather_army takes the fighter.
    let out = rt.think(&micro_msg("state", 4, 90, &us, &far, ""));
    assert_eq!(
        rec_orders(&out.record, "gather_army").len(),
        1,
        "{}",
        out.record["decisions"]
    );
    // The other way round: an order of the full think holds its unit against micro forms of a lower priority until
    // the next full think (here as if a P0 form had ordered it).
    rt.full_hold.insert(
        7,
        runtime::Hold {
            until: 120,
            priority: 0,
            form: "emergency".into(),
        },
    );
    let out = rt.micro_think(&micro_msg("micro", 5, 93, &us, &near, ""));
    assert!(out.orders.is_empty(), "{:?}", out.orders);
    assert!(
        rt.micro_sum
            .refusals
            .contains_key("claimed by emergency (full think hold)"),
        "{:?}",
        rt.micro_sum.refusals
    );
}

#[test]
fn vignette_micro_a_set_target_holds_nothing_and_is_sent_once_while_its_target_stands() {
    let mut rt = micro_runtime("target");
    let us = [skirm(7, 2000, 2000, 500)];
    // The longshot outranges and outruns the skirmisher: nothing to kite; 400 elmos away it is in range: the focus.
    let near = [foe(60, "longshot", 2400, 2000, 400)];
    let far = [foe(60, "longshot", 2700, 2000, 400)];
    rt.think(&micro_msg("state", 1, 30, &us, &far, ""));
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &us, &near, ""));
    assert_eq!(out.orders.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (out.orders[0].cmd, out.orders[0].target),
        ("set_target", Some(60))
    );
    // The set-target holds nothing: at the full think of frame 60 gather_army (P3) takes the fighter.
    let out = rt.think(&micro_msg("state", 3, 60, &us, &near, ""));
    assert_eq!(
        rec_orders(&out.record, "gather_army").len(),
        1,
        "{}",
        out.record["decisions"]
    );
    assert!(rt.micro_hold.is_empty(), "{:?}", rt.micro_hold);
    // Never sent again while the target stands: not in the micro ticks, not after the repeat time, not after an order
    // of the 1-second think.
    for (seq, frame) in [(4, 63), (5, 66)] {
        let out = rt.micro_think(&micro_msg("micro", seq, frame, &us, &near, ""));
        assert!(cmd_orders(&out.orders, "set_target").is_empty(), "{frame}");
    }
    let out = rt.think(&micro_msg("state", 6, 120, &us, &near, ""));
    assert!(cmd_orders(&out.orders, "set_target").is_empty());
    // The target out of sight: forgotten; seen again: set again.
    let out = rt.think(&micro_msg("state", 7, 150, &us, &[], ""));
    assert!(cmd_orders(&out.orders, "set_target").is_empty());
    let out = rt.think(&micro_msg("state", 8, 180, &us, &near, ""));
    let set = cmd_orders(&out.orders, "set_target");
    assert_eq!(
        (set.len(), set[0].target),
        (1, Some(60)),
        "{:?}",
        out.orders
    );
}

#[test]
fn vignette_micro_leaves_the_units_that_are_not_micro_able_and_the_commander_alone() {
    let mut rt = micro_runtime("who");
    // Our Gunslinger (7, micro-able), a Whistler (8, not micro-able) and the commander (9), each with a brute 300
    // elmos away (inside their ground ranges less the margin, and slower: each would kite).
    let us = [
        skirm(7, 2000, 1000, 500),
        ours(8, "armsam", 2000, 2000),
        ours(9, "armcom", 2000, 3000),
    ];
    let them = [
        foe(50, "brute", 2300, 1000, 1000),
        foe(51, "brute", 2300, 2000, 1000),
        foe(52, "brute", 2200, 3000, 1000),
    ];
    let mut micro_units = std::collections::BTreeSet::new();
    let out = rt.think(&micro_msg("state", 1, 30, &us, &them, ""));
    for rule in ["kite", "focus_fire", "pull_back", "escape"] {
        for o in rec_orders(&out.record, rule) {
            micro_units.insert(o["unit"].as_i64().unwrap());
        }
    }
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &us, &them, ""));
    micro_units.extend(out.orders.iter().map(|o| o.unit));
    // All three are engaged; only the Gunslinger gets micro orders.
    assert_eq!(rt.world.engaged, vec![7, 8, 9]);
    assert_eq!(micro_units.into_iter().collect::<Vec<_>>(), vec![7]);
}

#[test]
fn the_ground_and_the_air_range_of_a_two_weapon_type_decide_reach_and_outranged() {
    let mut rt = micro_runtime("ranges");
    // Our Whistler (8) and Gunslinger (7); the enemies a brute 600 from the Whistler (beyond its ground missile's 550,
    // within its anti-air missile's 700), a flyer 650 from it, a flak 100 from the Gunslinger (anti-air only) and an
    // enemy Whistler 540 from the Gunslinger.
    let us = [skirm(7, 4000, 3000, 500), ours(8, "armsam", 2000, 2000)];
    let them = [
        foe(50, "brute", 2600, 2000, 1000),
        foe(51, "flyer", 2000, 2650, 300),
        foe(52, "flak", 4100, 3000, 600),
        foe(53, "armsam", 4540, 3000, 820),
    ];
    rt.think(&micro_msg("state", 1, 30, &us, &them, ""));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let seen = Val::Ent(TIER_KIND, 0);
    let q = |id: u16, a: &[Val]| ctx.query(id, a).unwrap();
    let own = |u: i64| Val::Ent(OWN, u);
    let e = |u: i64| Val::Ent(binding::ENEMY, u);
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    let field = |t: &str, f: u16| ctx.field(&ty(t), f).unwrap();
    // The fields: range is the longest (700), ground_range 550, air_range 700; a definition with `range` alone reads
    // both as its range.
    assert_eq!(field("armsam", binding::F_RANGE), Val::Num(700_000));
    assert_eq!(field("armsam", binding::F_GROUND_RANGE), Val::Num(550_000));
    assert_eq!(field("armsam", binding::F_AIR_RANGE), Val::Num(700_000));
    assert_eq!(field("brute", binding::F_GROUND_RANGE), Val::Num(200_000));
    assert_eq!(field("brute", binding::F_AIR_RANGE), Val::Num(200_000));
    // The Whistler reaches the flyer (air, 650 < 700), not the brute (ground, 600 > 550).
    assert_eq!(
        q(binding::Q_IN_RANGE, &[own(8), e(50), seen.clone()]),
        Val::Bool(false)
    );
    assert_eq!(
        q(binding::Q_IN_RANGE, &[own(8), e(51), seen.clone()]),
        Val::Bool(true)
    );
    // The enemy Whistler reaches the Gunslinger at 540 by its ground missile.
    assert_eq!(
        q(binding::Q_REACHES, &[e(53), own(7), seen.clone()]),
        Val::Bool(true)
    );
    // The flak cannot hit a ground unit: it is neither a threat to the Gunslinger nor reaches it.
    assert_eq!(
        q(binding::Q_REACHES, &[e(52), own(7), seen.clone()]),
        Val::Bool(false)
    );
    assert_eq!(
        q(
            binding::Q_NEAREST_ARMED,
            &[own(7), Val::Num(1_000_000), seen.clone()]
        ),
        e(53)
    );
    // Engaged by the brute (600 < 550 + 200), but no fire on it: its kill time is never.
    assert!(rt.world.engaged.contains(&8));
    assert_eq!(
        q(binding::Q_KILL_TIME, &[e(50), seen.clone()]),
        Val::Num(1_000_000_000)
    );
    drop(ctx);
    // The hits (the attacker named): the brute from 600 is beyond the Whistler's ground reach (outranged, and a
    // `damaged` event naming it); the flyer from 650 is within its air reach (not outranged).
    let hit = |a: i64, def: &str, ax: i64, az: i64| {
        format!(
            r#","hits":[{{"unit":8,"damage":40,"frame":32,"attacker":{a},"attacker_def":"{def}","ax":{ax},"az":{az}}}]"#
        )
    };
    rt.micro_think(&micro_msg(
        "micro",
        2,
        33,
        &us,
        &them,
        &hit(51, "flyer", 2000, 2650),
    ));
    assert_eq!(rt.micro_sum.events.get("damaged"), Some(&1));
    assert!(!rt.world.outranged(8));
    assert_eq!(rt.world.hits[&8].attacker, Some(51));
    rt.micro_think(&micro_msg(
        "micro",
        3,
        36,
        &us,
        &them,
        &hit(50, "brute", 2600, 2000),
    ));
    assert_eq!(rt.micro_sum.events.get("damaged"), Some(&2));
    assert!(rt.world.outranged(8));
    // An attacker named but out of sight (no place): no event; it counts as outranged.
    let unseen = r#","hits":[{"unit":7,"damage":10,"frame":38,"attacker":99}]"#;
    rt.micro_think(&micro_msg("micro", 4, 39, &us, &them, unseen));
    assert_eq!(rt.micro_sum.events.get("damaged"), Some(&2));
    assert!(rt.world.outranged(7));
}

#[test]
fn vignette_micro_a_hit_from_beyond_range_is_sensed_in_observe_and_read_in_orient() {
    let mut rt = micro_runtime("kited");
    let us = [skirm(7, 2000, 2000, 500)];
    let longshot = [foe(60, "longshot", 2800, 2000, 400)];
    rt.think(&micro_msg("state", 1, 30, &us, &longshot, ""));
    // The longshot (range 900) hits the skirmisher (range 500) from 800 elmos: a `damaged` event in the micro tick;
    // note_outranged marks the fighter outranged; the longshot is faster, so no charge: escape steps back toward home.
    let hit = r#","hits":[{"unit":7,"damage":40,"frame":32,"attacker":60,"attacker_def":"longshot","ax":2800,"az":2000}]"#;
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &us, &longshot, hit));
    assert_eq!(rt.micro_sum.events.get("damaged"), Some(&1));
    assert!(rt.world.outranged(7));
    let marked: Vec<String> = rt
        .facts
        .marks
        .keys()
        .map(|(f, a)| format!("{f} {a:?}"))
        .collect();
    assert!(!marked.is_empty());
    assert_eq!(out.orders.len(), 1, "{:?}", rt.micro_sum.decisions);
    let o = &out.orders[0];
    assert_eq!((o.cmd, o.front), ("move", true));
    let (x, z) = o.at.unwrap();
    assert!(x < 2000 && z < 2000, "toward home (500, 500): {x}, {z}");
    assert_eq!(rt.micro_sum.orders[0][4], "escape");
    // Orient at the next full think: the micro loop records the situations; the whole contest reads the skirmisher (in
    // combat: it was hit) as outranged, so kited_alarm marks our start position.
    let out = rt.think(&micro_msg("state", 3, 60, &us, &longshot, ""));
    let orient = out.record["orient"].as_array().expect("an orient record");
    let whole = orient
        .iter()
        .flat_map(|o| o["vectors"].as_array().into_iter().flatten())
        .find(|v| v["situation"] == "whole")
        .expect("the whole contest's vector");
    let share = whole["metrics"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.starts_with("outranged_share"))
        .map(|(_, v)| v.clone());
    assert_eq!(share, Some(serde_json::json!(1)), "{whole}");
    let alarm = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "kited_alarm")
        .unwrap()
        .clone();
    assert_eq!(alarm["outcome"], "fired", "{alarm}");
}

#[test]
fn vignette_micro_a_hurt_fighter_under_fire_steps_back() {
    let mut rt = micro_runtime("pull");
    // The brute 150 elmos away reaches the skirmisher (its range 200).
    let them = [foe(50, "brute", 2150, 2000, 1000)];
    rt.think(&micro_msg(
        "state",
        1,
        30,
        &[skirm(7, 2000, 2000, 500)],
        &[],
        "",
    ));
    // 100 of 500 hit points: below the tests' pull-back share (0.3), and under fire: one step of 150 elmos toward home
    // at the queue's front (it keeps firing, and its queue stays); the pull-back has the unit before kite. It does not
    // rest: no mark keeps it from the 1-second rules.
    let hurt = [skirm(7, 2000, 2000, 100)];
    let out = rt.micro_think(&micro_msg("micro", 2, 33, &hurt, &them, ""));
    let step = cmd_orders(&out.orders, "move");
    assert_eq!(step.len(), 1, "{:?}", out.orders);
    assert!(step[0].front);
    let (x, z) = step[0].at.unwrap();
    assert!(x < 2000 && z < 2000, "toward home (500, 500): {x}, {z}");
    assert!(rt.micro_sum.orders.iter().any(|o| o[4] == "pull_back"));
    assert!(!rt.micro_sum.orders.iter().any(|o| o[4] == "kite"));
    // A hurt fighter out of the brute's reach (300 elmos) does not pull back: it kites.
    let mut rt = micro_runtime("pull_out_of_reach");
    let them = [foe(50, "brute", 2300, 2000, 1000)];
    rt.think(&micro_msg("state", 1, 30, &hurt, &[], ""));
    rt.micro_think(&micro_msg("micro", 2, 33, &hurt, &them, ""));
    assert!(!rt.micro_sum.orders.iter().any(|o| o[4] == "pull_back"));
    assert!(rt.micro_sum.orders.iter().any(|o| o[4] == "kite"));
}

#[test]
fn vignette_micro_kites_from_a_tower_only_inside_its_reach() {
    let mut rt = micro_runtime("tower");
    rt.think(&micro_msg(
        "state",
        1,
        30,
        &[skirm(7, 2000, 2000, 500)],
        &[],
        "",
    ));
    // The kite steps of a micro tick with one enemy `d` elmos east of the skirmisher.
    let kite_at = |rt: &mut Runtime, seq: i64, frame: i64, def: &str, d: i64| {
        let foes = [foe(70, def, 2000 + d, 2000, 1000)];
        let out = rt.micro_think(&micro_msg(
            "micro",
            seq,
            frame,
            &[skirm(7, 2000, 2000, 500)],
            &foes,
            "",
        ));
        rt.take_micro();
        out.orders.iter().filter(|o| o.cmd == "move").count()
    };
    // A tower (range 300) 400 elmos away: inside the skirmisher's 500 less the margin of 40, but outside the tower's
    // reach plus the tests' tower margin (330): it stays and fires. 320 away: inside the tower's reach: a step away.
    assert_eq!(kite_at(&mut rt, 2, 33, "tower", 400), 0);
    assert_eq!(kite_at(&mut rt, 3, 36, "tower", 320), 1);
    // A mobile brute 400 away is kited.
    let mut rt = micro_runtime("tower_brute");
    rt.think(&micro_msg(
        "state",
        1,
        30,
        &[skirm(7, 2000, 2000, 500)],
        &[],
        "",
    ));
    assert_eq!(kite_at(&mut rt, 2, 33, "brute", 400), 1);
}

#[test]
fn micro_and_full_thinks_give_the_same_orders_and_records_twice() {
    let run = || {
        let mut rt = micro_runtime("same");
        let us = [skirm(7, 2000, 2000, 500), skirm(8, 2050, 2040, 500)];
        let them = [
            foe(50, "brute", 2300, 2000, 1000),
            foe(51, "brute", 2350, 2100, 300),
        ];
        let mut out = Vec::new();
        out.push(
            rt.think(&micro_msg("state", 1, 30, &us, &them, ""))
                .record
                .to_string(),
        );
        for (i, f) in [33, 36, 39].iter().enumerate() {
            let o = rt.micro_think(&micro_msg("micro", 2 + i as i64, *f, &us, &them, ""));
            out.push(format!("{:?}", o.orders));
        }
        out.push(rt.take_micro().map(|m| m.0.to_string()).unwrap_or_default());
        out
    };
    let a = run();
    assert_eq!(a, run());
    // Focus fire (in the full think, which runs the micro loop too): both skirmishers reach both brutes; the one with
    // 300 hit points dies soonest.
    assert!(a[0].contains(r#""target":51"#), "{a:?}");
}

// The order lags the bridge measures and what the widget's source must hold.

#[test]
fn the_bridge_widget_names_its_version_and_stays_under_luas_local_limit() {
    let lua = std::fs::read_to_string(dir("ingame/LuaUI/Widgets/taclang_bridge.lua"))
        .expect("the widget");
    assert!(lua
        .lines()
        .any(|l| l.starts_with("local BRIDGE = \"taclang-bar-bridge/")));
    // the main chunk stays below Lua 5.1's 200 local variables
    let locals = lua.lines().filter(|l| l.starts_with("local ")).count();
    assert!(locals < 200, "{locals} top-level locals");
}

#[test]
fn the_bridges_order_lags_are_read_and_summed() {
    // The bridge sends the lags of the orders that reached the simulation since its last message.
    let line = r#"{"v":1,"type":"state","seq":4,"frame":90,"units":[],"lag":{"n":3,"sum":7,"max":4,"le3":2,"le30":3}}"#;
    let Msg::State(st) = protocol::parse(line).unwrap() else {
        panic!("a state")
    };
    let g = st.lag.expect("the lags");
    assert_eq!((g.n, g.sum, g.max, g.le3, g.le30), (3, 7, 4, 2, 3));
    // A micro state carries them too; the host sums them up to its next think.
    let micro = r#"{"v":1,"type":"micro","seq":5,"frame":93,"units":[],"lag":{"n":2,"sum":40,"max":31,"le3":0,"le30":1}}"#;
    let Msg::Micro(m) = protocol::parse(micro).unwrap() else {
        panic!("a micro state")
    };
    let mut sum = protocol::Lag::default();
    sum.add(&g);
    sum.add(&m.lag.expect("the micro lags"));
    assert_eq!(
        (sum.n, sum.sum, sum.max, sum.le3, sum.le30),
        (5, 47, 31, 2, 4)
    );
    let j = sum.to_json();
    assert_eq!((j["n"].as_i64(), j["mean"].as_f64()), (Some(5), Some(9.4)));
    // Without the field there is none, and an empty Lua table is no lag either.
    let Msg::State(old) = protocol::parse(r#"{"v":1,"type":"state","seq":1,"frame":0}"#).unwrap()
    else {
        panic!("a state")
    };
    assert_eq!(old.lag, None);
    let Msg::State(empty) =
        protocol::parse(r#"{"v":1,"type":"state","seq":1,"frame":0,"lag":[]}"#).unwrap()
    else {
        panic!("a state")
    };
    assert_eq!(empty.lag, None);
}

/// A full state from json pieces, for the water reads' tests below.
fn navy_state(frame: i64, defs: &str, units: &str, enemies: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{units}],"enemies":[{enemies}],"defs":[{defs}],"metal_spots":[],"events":[]}}"#,
        frame / 30
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn a_gun_with_two_arcs_counts_one_in_dps() {
    // Both arcs sent (325) read as one (162.5); one arc sent (162.5) or less stays; a unit not in the table stays.
    let t = crate::water::Arcs::parse(crate::water::ARCS_BUILTIN, "built-in")
        .expect("the built-in arc table");
    assert_eq!(t.dps.len(), 5);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let dps = |name: &str, sent: f64| {
        let defs =
            format!(r#"{{"name":"{name}","weapons":1,"dps":{sent},"metal":1200,"max_hp":3000}}"#);
        let mut w = World::new(60, 60);
        w.update(&navy_state(30, &defs, "", ""), &[]);
        let ctx = Ctx {
            w: &w,
            facts: &facts,
            enums: &enums,
        };
        ctx.field(
            &Val::Ent(TYPE, w.type_of_name(name).unwrap() as i64),
            binding::F_DPS,
        )
        .unwrap()
    };
    assert_eq!(dps("armvang", 325.0), Val::Num(162_500));
    assert_eq!(dps("armvang", 162.5), Val::Num(162_500));
    assert_eq!(dps("armvang", 100.0), Val::Num(100_000));
    assert_eq!(dps("armpw", 325.0), Val::Num(325_000));
}

#[test]
fn water_table_parses() {
    // The built-in water table loads; its submarine classes and sonar ranges are the game files'.
    let w = crate::water::Water::parse(crate::water::BUILTIN, "built-in")
        .expect("the built-in water table");
    assert!(
        w.sub_classes.contains(&"uboat4".to_string()),
        "{:?}",
        w.sub_classes
    );
    assert!(w.sub_classes.contains(&"epicsubmarine".to_string()));
    assert_eq!(w.sonar.get("armsub"), Some(&400.0));
    assert_eq!(w.sonar.get("corsub"), Some(&400.0));
    assert_eq!(w.sonar.get("armsonar"), Some(&1200.0));
    assert_eq!(w.sonar.get("corsonar"), Some(&1200.0));
    assert_eq!(w.sonar.get("armtl"), Some(&400.0));
    assert_eq!(w.sonar.get("armcom"), Some(&450.0));
    assert!(crate::water::Water::builtin().sonar.len() > 100);
}

#[test]
fn sonar_range_field() {
    // sonar_range: the bridge's `sonar` where sent, else the built-in water table, else 0.
    let defs = r#"{"name":"eel","speed":50,"weapons":1,"ground_weapons":1,"range":500,"ground_range":0,"water_range":500,"sonar":400,"metal":200,"max_hp":800},
{"name":"pawn","speed":60,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370},
{"name":"armsub","speed":50,"weapons":1,"ground_weapons":1,"range":400,"ground_range":0,"water_range":400,"metal":300,"max_hp":900}"#;
    let st = navy_state(30, defs, "", "");
    let mut w = World::new(60, 60);
    w.update(&st, &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let field = |n: &str| {
        ctx.field(
            &Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64),
            binding::F_SONAR_RANGE,
        )
        .unwrap()
    };
    assert_eq!(field("eel"), Val::Num(400_000), "the bridge's sonar");
    assert_eq!(field("pawn"), Val::Num(0), "no sonar anywhere");
    assert_eq!(field("armsub"), Val::Num(400_000), "the built-in table's");
}

#[test]
fn in_sonar_reads_the_newest_state() {
    // in_sonar: listed with `son` in the newest full state; a later full state without it clears it; an unknown enemy
    // or none reads false.
    let defs = r#"{"name":"pawn","speed":60,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370}"#;
    let e7son = r#"{"id":7,"def":"pawn","team":1,"x":1000,"z":1000,"son":1}"#;
    let e7 = r#"{"id":7,"def":"pawn","team":1,"x":1000,"z":1000}"#;
    let e8 = r#"{"id":8,"def":"pawn","team":1,"x":2000,"z":2000}"#;
    let e8son = r#"{"id":8,"def":"pawn","team":1,"x":2000,"z":2000,"son":1}"#;
    let mut w = World::new(600, 600);
    w.update(&navy_state(30, defs, "", &format!("{e7son},{e8}")), &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ask = |w: &World, id: i64| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.query(binding::Q_IN_SONAR, &[Val::Ent(binding::ENEMY, id)])
            .unwrap()
    };
    assert_eq!(ask(&w, 7), Val::Bool(true), "son in the only full state");
    assert_eq!(ask(&w, 8), Val::Bool(false));
    assert_eq!(ask(&w, 99), Val::Bool(false), "an unknown enemy");
    {
        let ctx = Ctx {
            w: &w,
            facts: &facts,
            enums: &enums,
        };
        assert_eq!(
            ctx.query(binding::Q_IN_SONAR, &[Val::None]).unwrap(),
            Val::Bool(false),
            "none"
        );
    }
    w.update(&navy_state(60, defs, "", &format!("{e7},{e8son}")), &[]);
    assert_eq!(
        ask(&w, 7),
        Val::Bool(false),
        "not son in the newest full state"
    );
    assert_eq!(ask(&w, 8), Val::Bool(true), "son in the newest full state");
}

#[test]
fn reach_vs_by_layer() {
    // reach_vs(A, T) by T's layer: land -> ground range; floating -> the longer of ground and water; under water
    // (move_domain 5) -> water range; flying -> air range.
    let defs = r#"{"name":"eel","speed":50,"weapons":1,"ground_weapons":1,"range":500,"ground_range":0,"water_range":500,"metal":200,"max_hp":800,"water":true,"move":"uboat4"},
{"name":"corsair","speed":60,"weapons":1,"ground_weapons":1,"range":700,"ground_range":700,"air_range":600,"water_range":400,"metal":400,"max_hp":1200,"water":true,"move":"boat3"},
{"name":"pawn","speed":60,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370,"move":"bot2"},
{"name":"flyer","speed":200,"air":true,"weapons":1,"ground_weapons":1,"range":600,"ground_range":600,"air_range":600,"metal":100,"max_hp":300}"#;
    let mut w = World::new(60, 60);
    w.update(&navy_state(30, defs, "", ""), &[]);
    let terrain = r#"{"v":1,"type":"terrain","frame":30,"cell":16,"nx":3,"nz":1,"water_damage":0,"classes":[{"name":"bot2","family":1,"max_slope":0.4,"depth":20,"xsize":3,"zsize":3},{"name":"boat3","family":3,"max_slope":1,"depth":8,"xsize":5,"zsize":5},{"name":"uboat4","family":3,"max_slope":1,"depth":5,"xsize":3,"zsize":3}],"h":[[5,-10,-10]],"lo":[[5,-10,-10]],"hi":[[5,-10,-10]],"s":[[0,0,0]],"ms":1}"#;
    let Msg::Terrain(t) = protocol::parse(terrain).expect("a terrain message") else {
        panic!("a terrain message")
    };
    w.terrain.set(*t).expect("a terrain");
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let vs = |w: &World, a: &str, t: &str| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        let ty = |n: &str| Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64);
        ctx.query(binding::Q_REACH_VS, &[ty(a), ty(t)]).unwrap()
    };
    // bar.nu_sub_dom absent (0): the eel floats (domain 4).
    assert_eq!(
        vs(&w, "corsair", "pawn"),
        Val::Num(700_000),
        "on land: ground range"
    );
    assert_eq!(
        vs(&w, "corsair", "corsair"),
        Val::Num(700_000),
        "floating: the longer"
    );
    assert_eq!(
        vs(&w, "eel", "corsair"),
        Val::Num(500_000),
        "floating: the longer (water)"
    );
    assert_eq!(vs(&w, "pawn", "corsair"), Val::Num(180_000));
    assert_eq!(
        vs(&w, "corsair", "flyer"),
        Val::Num(600_000),
        "flying: air range"
    );
    assert_eq!(
        vs(&w, "corsair", "eel"),
        Val::Num(700_000),
        "the eel floats at 0"
    );
    assert_eq!(vs(&w, "pawn", "eel"), Val::Num(180_000));
    // With bar.nu_sub_dom = 1 the eel's class (a built-in submarine class) is under water (domain 5).
    w.type_params.insert("bar.nu_sub_dom".into(), 1.0);
    assert_eq!(
        vs(&w, "corsair", "eel"),
        Val::Num(400_000),
        "under water: water range"
    );
    assert_eq!(
        vs(&w, "pawn", "eel"),
        Val::Num(0),
        "under water: no water weapon"
    );
    // A or T none: none.
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let ty = |n: &str| Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64);
    assert_eq!(
        ctx.query(binding::Q_REACH_VS, &[ty("corsair"), Val::None])
            .unwrap(),
        Val::None
    );
    assert_eq!(
        ctx.query(binding::Q_REACH_VS, &[Val::None, ty("pawn")])
            .unwrap(),
        Val::None
    );
}

#[test]
fn shot_speed_field() {
    // shot_speed: the bridge's value where sent (450 -> 450_000); absent: none.
    let defs = r#"{"name":"eel","speed":50,"weapons":1,"ground_weapons":1,"range":500,"ground_range":500,"shot_speed":450,"metal":200,"max_hp":800},
{"name":"pawn","speed":60,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"metal":54,"max_hp":370}"#;
    let st = navy_state(30, defs, "", "");
    let mut w = World::new(60, 60);
    w.update(&st, &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let field = |n: &str| {
        ctx.field(
            &Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64),
            binding::F_SHOT_SPEED,
        )
        .unwrap()
    };
    assert_eq!(field("eel"), Val::Num(450_000));
    assert_eq!(field("pawn"), Val::None, "an older bridge sends none");
}

#[test]
fn sight_height_and_the_game_facts_are_fields() {
    // the definition's sight and height, and air dps, radar, jammer, stealth, the energy a shot and the converter
    // capacity; 0 or false where not sent.
    let defs = r#"{"name":"eel","speed":50,"weapons":1,"ground_weapons":1,"range":500,"metal":200,"max_hp":800,"sight":600,"height":30,"air_dps":120.5,"radar_range":2100,"jammer_range":500,"stealth":true,"energy_per_shot":500,"converter_capacity":70},
{"name":"pawn","speed":60,"weapons":1,"ground_weapons":1,"range":180,"metal":54,"max_hp":370}"#;
    let st = navy_state(30, defs, "", "");
    let mut w = World::new(60, 60);
    w.update(&st, &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let field = |n: &str, f: u16| {
        ctx.field(&Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64), f)
            .unwrap()
    };
    let want = [
        (binding::F_SIGHT, Val::Num(600_000)),
        (binding::F_HEIGHT, Val::Num(30_000)),
        (binding::F_AIR_DPS, Val::Num(120_500)),
        (binding::F_RADAR_RANGE, Val::Num(2_100_000)),
        (binding::F_JAMMER_RANGE, Val::Num(500_000)),
        (binding::F_STEALTH, Val::Bool(true)),
        (binding::F_ENERGY_PER_SHOT, Val::Num(500_000)),
        (binding::F_CONVERTER_CAPACITY, Val::Num(70_000)),
    ];
    for (f, v) in want {
        assert_eq!(field("eel", f), v, "field {f}");
        let older = if f == binding::F_STEALTH {
            Val::Bool(false)
        } else {
            Val::Num(0)
        };
        assert_eq!(field("pawn", f), older, "field {f}, an older bridge");
    }
}

#[test]
fn the_micro_messages_and_the_config_read_and_write() {
    let line = r#"{"v":1,"type":"micro","seq":9,"frame":33,"units":[{"id":7,"def":"skirm","x":1,"z":2,"hp":5,"max_hp":10,"vx":1.5,"vz":-2,"reloaded":false}],"enemies":[{"id":50,"def":"brute","team":1,"x":3,"z":4,"vx":0,"vz":1,"hp":7}],"hits":[{"unit":7,"damage":3,"frame":32}],"gone":[49]}"#;
    let Msg::Micro(st) = protocol::parse(line).unwrap() else {
        panic!("a micro state")
    };
    assert_eq!((st.seq, st.frame), (9, 33));
    assert_eq!(st.units[0].vel, Some((1.5, -2.0)));
    assert_eq!(st.units[0].reloaded, Some(false));
    assert_eq!(
        (st.enemies[0].vel, st.enemies[0].hp),
        (Some((0.0, 1.0)), Some(7.0))
    );
    assert_eq!((st.hits[0].unit, st.hits[0].attacker), (7, None));
    assert_eq!(st.gone, vec![49]);
    let c: serde_json::Value = serde_json::from_str(&config_of("gone", None, &[])).unwrap();
    assert_eq!(
        (c["type"].as_str(), c["micro_every"].as_i64()),
        (Some("config"), Some(3))
    );
    let step = protocol::Order {
        unit: 7,
        cmd: "move",
        at: Some((1, 2)),
        front: true,
        ..protocol::Order::default()
    };
    assert_eq!(step.to_json()["front"], true);
    // An order without `front` carries none.
    let plain = protocol::Order {
        front: false,
        ..step
    };
    assert!(plain.to_json().get("front").is_none());
}

#[test]
fn the_sensing_queries_answer_from_the_micro_state() {
    let mut rt = micro_runtime("sense");
    let us = [
        skirm(7, 2000, 2000, 500),
        skirm(8, 2100, 2000, 500),
        skirm(9, 4000, 3000, 500),
    ];
    let them = [
        foe(50, "brute", 2300, 2000, 1000),
        foe(60, "longshot", 2900, 2000, 400),
    ];
    rt.think(&micro_msg("state", 1, 30, &us, &them, ""));
    rt.micro_think(&micro_msg("micro", 2, 33, &us, &them, ""));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let seen = Val::Ent(TIER_KIND, 0);
    let q = |id: u16, a: &[Val]| ctx.query(id, a).unwrap();
    let own = |u: i64| Val::Ent(OWN, u);
    let e = |u: i64| Val::Ent(binding::ENEMY, u);
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    // An enemy's type gives its range and speed through the unit_type kind.
    assert_eq!(
        q(binding::Q_ENEMY_TYPE, &[e(60), seen.clone()]),
        ty("longshot")
    );
    assert_eq!(
        ctx.field(&ty("longshot"), binding::F_RANGE).unwrap(),
        Val::Num(900_000)
    );
    assert_eq!(
        ctx.field(&ty("armmav"), binding::F_DPS).unwrap(),
        Val::Num(50_000)
    );
    // Engaged: 7 and 8 (the brute is within 500 + 200), not 9; one fight of the two, keyed by 7.
    let Val::Set(engaged) = q(binding::Q_ENGAGED, &[]) else {
        panic!("a set")
    };
    assert_eq!(engaged.as_slice(), &[own(7), own(8)]);
    assert_eq!(q(binding::Q_FIGHT_OF, &[own(8)]), own(7));
    assert_eq!(q(binding::Q_FIGHT_OF, &[own(9)]), Val::None);
    let Val::Set(members) = q(binding::Q_FIGHT_MEMBERS, &[own(8)]) else {
        panic!("a set")
    };
    assert_eq!(members.len(), 2);
    // In range: the brute is 300 from 7 (range 500); the skirmisher is beyond the brute's 200, within the longshot's 900.
    assert_eq!(
        q(binding::Q_IN_RANGE, &[own(7), e(50), seen.clone()]),
        Val::Bool(true)
    );
    assert_eq!(
        q(binding::Q_REACHES, &[e(50), own(7), seen.clone()]),
        Val::Bool(false)
    );
    assert_eq!(
        q(binding::Q_REACHES, &[e(60), own(7), seen.clone()]),
        Val::Bool(true)
    );
    assert_eq!(
        q(
            binding::Q_NEAREST_ARMED,
            &[own(7), Val::Num(2_000_000), seen.clone()]
        ),
        e(50)
    );
    assert_eq!(
        q(
            binding::Q_NEAREST_ARMED,
            &[own(9), Val::Num(100_000), seen.clone()]
        ),
        Val::None
    );
    // The enemies move toward us at 10 elmos a second (vx -10, we stand): closing at 10.
    assert_eq!(
        q(binding::Q_CLOSING, &[own(7), e(50), seen.clone()]),
        Val::Num(10_000)
    );
    // Kill time: the brute's 1000 hit points under the fire of 7 and 8 (both within 500 of it): 1000 / 100 = 10 s.
    assert_eq!(
        q(binding::Q_KILL_TIME, &[e(50), seen.clone()]),
        Val::Num(10_000)
    );
    // The longshot is in nobody's range: never.
    assert_eq!(
        q(binding::Q_KILL_TIME, &[e(60), seen.clone()]),
        Val::Num(1_000_000_000)
    );
    assert_eq!(
        q(
            binding::Q_AWAY_FROM,
            &[
                binding::point((2000, 2000)),
                binding::point((2300, 2000)),
                Val::Num(100_000)
            ]
        ),
        binding::point((1900, 2000))
    );
    assert_eq!(q(binding::Q_RELOADED, &[own(7)]), Val::Bool(true));
    // A gone enemy is forgotten at once.
    drop(ctx);
    rt.micro_think(&micro_msg(
        "micro",
        3,
        36,
        &us,
        &them[..1],
        r#","gone":[60]"#,
    ));
    assert!(!rt.world.enemies.contains_key(&60));
}

// ---------------------------------------------------------------------------------------------------- kinds

#[test]
fn the_built_in_kinds_table_reads_and_matches_its_binding() {
    // Structural only: the table parses, kinds.tacl declares exactly its kinds, every role of the built-in counter table
    // is a role kind, and the names read as the game's (Stout is armstump, the factions' Vehicle Plant one group).
    let k = Kinds::builtin();
    let src = [taclang::Source {
        path: "kinds.tacl".into(),
        text: kinds::BINDING.into(),
        first_line: 1,
    }];
    let parsed = taclang::parse_all(&src);
    let forms: Vec<_> = parsed
        .iter()
        .map(|p| p.form.as_ref().expect("kinds.tacl parses"))
        .collect();
    let b = taclang::binding::Binding::from_forms(forms.iter().copied());
    let declared: Vec<&String> = b.kinds.keys().collect();
    // (the derived kinds come last in the table's order, so compare the names as a set)
    let mut table: Vec<&String> = k.names.iter().collect();
    table.sort();
    assert_eq!(declared, table, "kinds.tacl and data/kinds.toml disagree");
    let c = Counters::builtin().unwrap();
    for role in c.roles.keys() {
        assert!(
            k.kinds.iter().any(|x| *x == Kind::Role(role.clone())),
            "the role {role} is no kind"
        );
    }
    for (def, kind) in [
        ("armstump", "stout"),
        ("armpw", "pawn"),
        ("armsam", "whistler"),
        ("armflash", "blitz"),
        ("armrectr", "lazarus"),
        ("corak", "grunt"),
        ("armcom", "armada_commander"),
        ("armvp", "armada_vehicle_plant"),
        ("corvp", "cortex_vehicle_plant"),
        ("legvp", "legion_vehicle_plant"),
        ("leggob", "goblin"),
        ("legcom", "legion_commander"),
    ] {
        assert_eq!(k.names[k.unit_kind[def]], kind, "{def}");
    }
    let group = &k.kinds[k.get("vehicle_plant").expect("a group")];
    assert_eq!(
        *group,
        Kind::Group(
            [
                "armvp".to_string(),
                "corvp".to_string(),
                "legvp".to_string()
            ]
            .into()
        )
    );
    // Every unit of the counter table has a unit kind.
    for def in c.units.keys() {
        assert!(k.unit_kind.contains_key(def), "{def} has no unit kind");
    }
    // The capabilities the binding promises exist; the micro ranking's top unit is micro_able, the Whistler not.
    for cap in [
        "repair_unit",
        "radar_unit",
        "jammer_unit",
        "air_unit",
        "fighter_air",
        "bomber_air",
        "anti_air",
        "advanced_factory",
        "tier1",
        "tier2",
        "micro_able",
    ] {
        assert_eq!(k.kinds[k.get(cap).expect(cap)], Kind::Cap(cap.into()));
    }
    assert!(k.caps["armfast"].contains("micro_able"));
    assert!(!k.caps["armsam"].contains("micro_able"));
    assert!(k.caps["armrectr"].contains("repair_unit"));
    assert!(!k.caps["armvp"].contains("repair_unit"));
    // Codes count from 1, in name order.
    assert_eq!(k.code(&k.names[0]), Some(1));
    assert_eq!(k.code("no_such_kind"), None);
}

#[test]
fn the_derived_kinds_read_the_definition_and_the_half_turn_reads_the_table() {
    // armed_mobile and long_range from the definition the bridge sent (the numbers the texts read), quick_turning from
    // the table's half-turn time; the derived kinds come after every kind of the table, whose codes they do not move.
    let k = Kinds::builtin();
    let c = Counters::builtin().unwrap();
    let n = k.names.len();
    assert_eq!(
        &k.names[n - 3..],
        ["armed_mobile", "long_range", "quick_turning"]
    );
    assert_eq!(k.long_range_min, 940.0);
    assert_eq!(k.quick_turn_max_s, 5.0);
    let is = |name: &str, d: &protocol::DefMsg| k.has(k.get(name).expect(name), d, &c);
    let vanguard = protocol::DefMsg {
        name: "armvang".into(),
        speed: 0.9,
        dps: 120.0,
        ground_range: 1450.0,
        ..Default::default()
    };
    let starlight = protocol::DefMsg {
        name: "armmanni".into(),
        speed: 1.1,
        dps: 300.0,
        ground_range: 950.0,
        ..Default::default()
    };
    let sharpshooter = protocol::DefMsg {
        name: "armsnipe".into(),
        speed: 1.4,
        dps: 90.0,
        ground_range: 900.0,
        ..Default::default()
    };
    let tower = protocol::DefMsg {
        name: "armllt".into(),
        dps: 75.0,
        ground_range: 430.0,
        ..Default::default()
    };
    assert!(
        is("armed_mobile", &vanguard)
            && is("long_range", &vanguard)
            && is("quick_turning", &vanguard)
    );
    assert!(is("long_range", &starlight) && !is("quick_turning", &starlight));
    assert!(!is("long_range", &sharpshooter) && is("quick_turning", &sharpshooter));
    assert!(!is("armed_mobile", &tower) && !is("quick_turning", &tower));
    assert_eq!(k.half_turn.get("armllt"), None);
    // The game's turn rates, from its unit files (turnrate; 32768 / (turnrate x 30)): the Vanguard 265.65
    // -> 265, the Titan and Marauder 1214.4 -> 500 and 800, the Hound 1138.5 -> 900, the Shredder 618.2 -> 400, the
    // Fury 591.8 -> 400, the Juggernaut 437 -> 400, the Tremor 169.4 -> 169 (still not quick turning); the table says
    // which game it is from, the same as the counter table's.
    assert_eq!(k.bar, c.bar);
    for (unit, s) in [
        ("armvang", 4.122),
        ("armbanth", 2.185),
        ("armmar", 1.365),
        ("armfido", 1.214),
        ("armyork", 2.731),
        ("corsent", 2.731),
        ("corkorg", 2.731),
        ("cortrem", 6.463),
        ("corroach", 0.643),
        ("corcat", 2.081),
        ("corcrus", 4.122),
    ] {
        assert_eq!(k.half_turn.get(unit), Some(&s), "{unit}");
    }
    // type_param's fallback: the definition, its unit kind, then its other kinds, then the default.
    let chain = binding::type_param_chain("f", &vanguard, &c);
    assert_eq!(chain[0], "bar.f_vanguard");
    let at = |key: &str| chain.iter().position(|x| x == key);
    assert!(at("bar.f_armada").is_some() && at("bar.f_tier3").is_some());
    assert!(at("bar.f_armada") < at("bar.f_long_range"));
    assert!(chain
        .iter()
        .all(|x| x != "bar.f_default" && x != "bar.f_armvang"));
    let mut p = std::collections::BTreeMap::new();
    p.insert("bar.f_long_range".to_string(), 30.0);
    p.insert("bar.f_default".to_string(), 20.0);
    p.insert("bar.f_vanguard".to_string(), 45.0);
    assert_eq!(
        crate::world::kind_param_fields(&p)
            .into_iter()
            .collect::<Vec<_>>(),
        ["f".to_string()]
    );
}

#[test]
fn a_bad_kinds_table_is_refused_with_its_reason() {
    let good = "[capabilities]\nfast = \"x\"\n[roles]\nraider = \"raider\"\n[groups]\npair = [\"a\", \"b\"]\n\
                [units]\na = { kind = \"a_one\", name = \"A\", caps = [\"fast\"] }\nb = { kind = \"b_one\", name = \"B\" }\n";
    let k = Kinds::parse(good).expect("a table");
    assert_eq!(k.names, ["a_one", "b_one", "fast", "pair", "raider"]);
    let bad = |from: &str, to: &str| Kinds::parse(&good.replace(from, to)).unwrap_err();
    assert!(bad("caps = [\"fast\"]", "caps = [\"slow\"]").contains("undeclared capability slow"));
    assert!(bad("[\"a\", \"b\"]", "[\"a\", \"c\"]").contains("no unit of the table"));
    assert!(bad("kind = \"b_one\"", "kind = \"fast\"").contains("named twice"));
}

/// The tests' own counter table for the role kinds: two roles named like the binding's, our test units by BAR's
/// definition names.
fn kinds_counters() -> Arc<Counters> {
    Arc::new(
        Counters::parse(
            "[roles]\nraider = \"fast\"\nassault = \"front\"\n[units]\narmflash = \"raider\"\narmstump = \"assault\"\n\
             corak = \"raider\"\n",
            "kinds test",
        )
        .expect("a table"),
    )
}

/// A state of the tests' own for the kind queries, with BAR's definition names and the tests' own numbers: our
/// vehicle plant (id 1; it makes the Stout, the Blitz and the construction vehicle), a Stout (2), a Lazarus (3); the
/// enemies a Grunt (20), a Pawn (21) and a radar blip (22).
fn kinds_state(seq: i64) -> State {
    let defs = r#"[
        {"name":"armvp","factory":true,"builder":true,"metal":500,"build_options":["armstump","armflash","armcv"]},
        {"name":"armstump","speed":70,"weapons":1,"ground_weapons":1,"metal":200},
        {"name":"armflash","speed":100,"weapons":1,"ground_weapons":1,"metal":100},
        {"name":"armcv","speed":60,"builder":true,"metal":150},
        {"name":"armrectr","speed":50,"builder":true,"metal":120},
        {"name":"corak","speed":80,"weapons":1,"ground_weapons":1,"metal":40},
        {"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"metal":50}]"#;
    let units = r#"[
        {"id":1,"def":"armvp","x":100,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1},
        {"id":2,"def":"armstump","x":150,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1},
        {"id":3,"def":"armrectr","x":160,"z":100,"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1}]"#;
    let enemies = r#"[{"id":20,"def":"corak","team":1,"x":900,"z":900},{"id":21,"def":"armpw","team":1,"x":950,"z":900},
        {"id":22,"team":1,"x":990,"z":900}]"#;
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":{units},"defs":{defs},"enemies":{enemies},"events":[]}}"#,
        frame = seq * 30
    );
    match protocol::parse(&line.replace('\n', " ")).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn the_kind_queries_answer_units_groups_roles_and_capabilities() {
    let mut w = World::new(30, 30);
    w.counters = kinds_counters();
    w.update(&kinds_state(1), &[]);
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let seen = Val::Ent(TIER_KIND, 0);
    let q = |id: u16, a: &[Val]| ctx.query(id, a).unwrap();
    let kind = |n: &str| ctx.kind_value(n).unwrap();
    let ty = |n: &str| Val::Ent(TYPE, w.type_of_name(n).expect(n) as i64);
    let own = |u: i64| Val::Ent(OWN, u);
    let e = |u: i64| Val::Ent(binding::ENEMY, u);
    let set = |v: Vec<Val>| Val::Set(Arc::new(v));
    let yes = Val::Bool(true);
    let no = Val::Bool(false);
    // A unit kind whose definition came is its type; a role, a capability, a group, a unit not sent are kinds.
    assert_eq!(kind("stout"), ty("armstump"));
    let k = Kinds::builtin();
    assert_eq!(
        kind("raider"),
        Val::Ent(binding::KIND, k.get("raider").unwrap() as i64)
    );
    assert!(matches!(kind("bull"), Val::Ent(binding::KIND, _)));
    assert!(ctx.kind_value("no_such_kind").is_err());
    // type_is: the unit, the role (by the loaded table), the capability (by the kinds table), the group.
    let is = |t: &str, k: &str| q(binding::Q_TYPE_IS, &[ty(t), kind(k)]);
    assert_eq!(is("armstump", "stout"), yes);
    assert_eq!(is("armflash", "stout"), no);
    assert_eq!(is("armflash", "raider"), yes);
    assert_eq!(is("armstump", "raider"), no);
    assert_eq!(is("armstump", "assault"), yes);
    assert_eq!(is("armrectr", "repair_unit"), yes);
    assert_eq!(is("armcv", "repair_unit"), yes);
    assert_eq!(is("armstump", "repair_unit"), no);
    assert_eq!(is("armvp", "vehicle_plant"), yes);
    assert_eq!(is("armvp", "armada"), yes);
    assert_eq!(is("corak", "cortex"), yes);
    assert_eq!(is("armstump", "bull"), no);
    assert_eq!(q(binding::Q_TYPE_IS, &[Val::None, kind("repair_unit")]), no);
    // Our units and the enemies of a kind; a radar blip is of none.
    assert_eq!(q(binding::Q_OWN_KIND, &[kind("stout")]), set(vec![own(2)]));
    assert_eq!(
        q(binding::Q_OWN_KIND, &[kind("repair_unit")]),
        set(vec![own(3)])
    );
    assert_eq!(q(binding::Q_OWN_KIND, &[kind("bull")]), set(vec![]));
    assert_eq!(q(binding::Q_UNIT_IS, &[own(2), kind("assault")]), yes);
    assert_eq!(
        q(binding::Q_ENEMY_IS, &[e(21), kind("pawn"), seen.clone()]),
        yes
    );
    assert_eq!(
        q(binding::Q_ENEMY_IS, &[e(20), kind("raider"), seen.clone()]),
        yes
    );
    assert_eq!(
        q(binding::Q_ENEMY_IS, &[e(21), kind("raider"), seen.clone()]),
        no
    );
    assert_eq!(
        q(binding::Q_ENEMY_IS, &[e(22), kind("pawn"), seen.clone()]),
        no
    );
    assert_eq!(
        q(binding::Q_ENEMIES_OF, &[kind("cortex"), seen.clone()]),
        set(vec![e(20)])
    );
    // The types of a kind the host knows; the type of a unit kind; the cheapest option of a kind.
    assert_eq!(
        q(binding::Q_KIND_TYPES, &[kind("raider")]),
        set(vec![ty("armflash"), ty("corak")])
    );
    assert_eq!(q(binding::Q_KIND_TYPE, &[kind("stout")]), ty("armstump"));
    assert_eq!(q(binding::Q_KIND_TYPE, &[kind("raider")]), Val::None);
    assert_eq!(q(binding::Q_KIND_TYPE, &[kind("bull")]), Val::None);
    assert_eq!(
        q(binding::Q_OPTION_OF, &[own(1), kind("stout")]),
        ty("armstump")
    );
    assert_eq!(
        q(binding::Q_OPTION_OF, &[own(1), kind("armada")]),
        ty("armflash")
    );
    assert_eq!(
        q(binding::Q_OPTION_OF, &[own(1), kind("micro_able")]),
        Val::None
    );
    // A parameter's kind: its code (thousandths); 0 is none; a code of nothing is an error.
    let code = k.code("whistler").unwrap();
    assert_eq!(
        q(binding::Q_PARAM_KIND, &[Val::Num(code * 1000)]),
        kind("whistler")
    );
    let code = k.code("stout").unwrap();
    assert_eq!(
        q(binding::Q_PARAM_KIND, &[Val::Num(code * 1000)]),
        ty("armstump")
    );
    assert_eq!(q(binding::Q_PARAM_KIND, &[Val::Num(0)]), Val::None);
    assert!(ctx
        .query(binding::Q_PARAM_KIND, &[Val::Num(1_000_000_000)])
        .is_err());
    // Not a kind: an error, not a guess.
    assert!(ctx
        .query(binding::Q_TYPE_IS, &[ty("armstump"), Val::Num(1000)])
        .is_err());
    assert_eq!(
        runtime::show(&kind("raider")),
        serde_json::json!("kind raider")
    );
}

/// v0's texts with one more file of the test's, in a temp folder of its own (the caller removes it).
fn v0_with(tag: &str, file: &str, text: &str) -> PathBuf {
    let texts = std::env::temp_dir().join(format!("taclang_bar_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            std::fs::copy(&p, texts.join(p.file_name().expect("a name"))).expect("a copy");
        }
    }
    std::fs::write(texts.join(file), text).expect("the extra text");
    texts
}

#[test]
fn a_bare_unit_kind_is_built_as_its_type() {
    // A command's arguments are checked by label only, and a unit kind is its type once its definition came: a text may
    // say `build(unit: F, type: stout, ...)` where the factory makes Stouts.
    let texts = v0_with(
        "bare_kind",
        "zz_bare.tacl",
        "goal factory_stouts_bare \"a factory that makes Stouts makes one\"\n  scope    any\n  each     F in own(factory) : F.done and stout in options(F)\n  score    0\n  wants    none\n  do       build(unit: F, type: stout, at: pos(F))\n  claims   command(F)\n  priority P0\n",
    );
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"));
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.counters = kinds_counters();
    let out = rt.think(&kinds_state(1));
    let built: Vec<_> = out
        .orders
        .iter()
        .filter(|o| o.unit == 1 && o.cmd == "build")
        .collect();
    assert_eq!(built.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!(built[0].def.as_deref(), Some("armstump"));
}

#[test]
fn a_query_argument_of_a_declared_kind_refuses_a_kind() {
    // The language types a kind named as a value as `kind`: `class_of(unit_type)` refuses it, `kind_type` gives the type.
    let params = std::fs::read_to_string(dir("testdata/params.toml")).expect("the parameters");
    let src = |text: &str| {
        vec![taclang::Source {
            path: "q.tacl".into(),
            text: text.into(),
            first_line: 1,
        }]
    };
    let errors = match runtime::load_sources(
        src("query stout_class: unit_class = class_of(stout)\n"),
        &params,
    ) {
        Ok(_) => panic!("class_of(stout) was accepted"),
        Err(e) => e,
    };
    assert!(errors.iter().any(|e| e.contains("class_of")), "{errors:?}");
    assert!(runtime::load_sources(
        src("query stout_class: unit_class = class_of(kind_type(stout))\n"),
        &params
    )
    .is_ok());
}

#[test]
fn a_parameter_names_a_kind_by_its_name() {
    let p = runtime::read_params("[bar]\nunit = \"stout\"\nrole = \"raider\"\nn = 3\n").unwrap();
    let k = Kinds::builtin();
    assert_eq!(p["bar.unit"], k.code("stout").unwrap() as f64);
    assert_eq!(p["bar.role"], k.code("raider").unwrap() as f64);
    assert_eq!(p["bar.n"], 3.0);
    let e = runtime::read_params("[bar]\nunit = \"no_such_unit\"\n").unwrap_err();
    assert!(e.contains("names a kind"), "{e}");
}

#[test]
fn a_text_naming_stout_builds_a_stout_and_reads_kinds_by_name() {
    // v0's texts plus a text that names kinds: the factory makes the unit the parameters name (stout), texts compare
    // and test kinds by name. It must check, compile and run.
    let texts = v0_with(
        "kinds",
        "zz_kinds.tacl",
        "define named_unit: kind = param_kind(bar.named_unit)\n\n\
         query stouts: 1 = count(own_kind(stout))\n\
         query is_stout(T: unit_type): bool = T = stout\n\
         query makes_stout(F: own_unit): bool = stout in options(F)\n\
         query pawns_seen: 1 = count({E in enemies(seen) : enemy_is(E, pawn, seen)})\n\n\
         goal factory_named_unit \"a factory makes the unit the parameters name\"\n  scope    any\n  each     F in own(factory) : F.done\n  where    T = option_of(F, named_unit)\n  score    0\n  wants    none\n  do       build(unit: F, type: T, at: pos(F))\n  claims   command(F)\n  priority P0\n\n\
         goal factory_stouts \"a factory makes Stouts while we have fewer than the set count (README's example)\"\n  scope    any\n  each     F in own(factory) : F.done and count(own_kind(stout)) < bar.stouts_max\n  where    T = option_of(F, stout)\n  score    0\n  wants    none\n  do       build(unit: F, type: T, at: pos(F))\n  claims   command(F)\n  priority P2\n",
    );
    let params = std::fs::read_to_string(dir("testdata/params.toml"))
        .expect("the parameters")
        .replace("[bar]\n", "[bar]\nnamed_unit = \"stout\"\nstouts_max = 2\n");
    let params_file = texts.join("params.toml");
    std::fs::write(&params_file, params).expect("the parameters copy");
    let loaded = runtime::load(&texts, &params_file);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.counters = kinds_counters();
    let out = rt.think(&kinds_state(1));
    let built: Vec<_> = out
        .orders
        .iter()
        .filter(|o| o.unit == 1 && o.cmd == "build")
        .collect();
    assert_eq!(built.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!(
        built[0].def.as_deref(),
        Some("armstump"),
        "{:?}",
        out.record["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["rule"] == "factory_named_unit")
            .collect::<Vec<_>>()
    );
    assert!(out.record["orders"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["rule"] == "factory_named_unit"));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let call = |name: &str, args: &[Val]| rt.program.defines[name].call(&ctx, args).unwrap();
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).expect(n) as i64);
    assert_eq!(call("stouts", &[]), Val::Num(1000));
    assert_eq!(call("is_stout", &[ty("armstump")]), Val::Bool(true));
    assert_eq!(call("is_stout", &[ty("armflash")]), Val::Bool(false));
    assert_eq!(call("makes_stout", &[Val::Ent(OWN, 1)]), Val::Bool(true));
    assert_eq!(call("makes_stout", &[Val::Ent(OWN, 2)]), Val::Bool(false));
    assert_eq!(call("pawns_seen", &[]), Val::Num(1000));
}

// ---------------------------------------------------------------------------------------------------------------------
// Air: the enemy's anti-air, the ground attack and the patrol, buildings remembered longer, build work.

/// The tests' own definitions with BAR's names (so the kinds table knows them) and the tests' own numbers: a Nettle
/// tower (anti-air only), a Whistler (a ground and an anti-air weapon), a Pawn (one weapon that also hits aircraft: no
/// anti-air), a Falcon (a fighter: flies), a Stormbringer (a bomber), a construction bot (build power 80) and the
/// Advanced Bot Lab it builds (work 25,000).
const AIR_DEFS: &str = r#"[
    {"name":"armrl","speed":0,"weapons":1,"ground_weapons":0,"range":800,"ground_range":0,"air_range":800,"metal":80},
    {"name":"armsam","speed":55,"weapons":2,"ground_weapons":1,"range":700,"ground_range":550,"air_range":700,"metal":150},
    {"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":180,"metal":54},
    {"name":"armfig","speed":290,"air":true,"weapons":1,"ground_weapons":0,"range":600,"ground_range":0,"air_range":600,"metal":73},
    {"name":"armthund","speed":250,"air":true,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"metal":150},
    {"name":"armck","speed":36,"builder":true,"build_speed":80,"metal":110,"build_options":["armalab"]},
    {"name":"armalab","factory":true,"builder":true,"build_speed":150,"build_time":25000,"metal":2600}]"#;

fn air_state(seq: i64, frame: i64, units: &str, enemies: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":{units},"defs":{AIR_DEFS},"enemies":{enemies},"events":[]}}"#
    );
    match protocol::parse(&line.replace('\n', " ")).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn unit_json(id: i64, def: &str, x: i64, z: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":10,"max_hp":10,"build":1,"queue":0,"idle":true,"building":-1}}"#
    )
}

/// The enemies of the air tests: a Nettle (10) at (2000, 2000), a Whistler (11) at (4000, 2000), a Pawn (12) and a
/// Falcon (13) by the Nettle, and a radar blip (14) on it.
const AIR_ENEMIES: &str = r#"[{"id":10,"def":"armrl","team":1,"x":2000,"z":2000},
    {"id":11,"def":"armsam","team":1,"x":4000,"z":2000},{"id":12,"def":"armpw","team":1,"x":2000,"z":2100},
    {"id":13,"def":"armfig","team":1,"x":2000,"z":2050},{"id":14,"team":1,"x":2000,"z":2000}]"#;

#[test]
fn the_anti_air_cover_counts_the_ground_anti_air_over_a_point_and_a_line() {
    let mut w = World::new(60, 60);
    w.update(
        &air_state(
            1,
            30,
            &format!("[{}]", unit_json(5, "armthund", 100, 100)),
            AIR_ENEMIES,
        ),
        &[],
    );
    // Anti-air: the Nettle and the Whistler; not the Pawn (no weapon for aircraft only), the Falcon (it flies), the
    // blip (no type), our bomber.
    let ty = |n: &str| w.type_of_name(n).expect(n);
    assert!(w.is_anti_air(ty("armrl")) && w.is_anti_air(ty("armsam")));
    assert!(
        !w.is_anti_air(ty("armpw"))
            && !w.is_anti_air(ty("armfig"))
            && !w.is_anti_air(ty("armthund"))
    );
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let seen = Val::Ent(TIER_KIND, 0);
    let p = |x: i64, z: i64| binding::point((x, z));
    let el = |e: i64| Val::Num(e * 1000);
    let metal = |m: i64| Val::Num(m * 1000);
    let cover = |a: Val, margin: i64| {
        ctx.query(binding::Q_AA_COVER, &[a, el(margin), seen.clone()])
            .unwrap()
    };
    let line = |a: Val, b: Val, margin: i64| {
        ctx.query(binding::Q_AA_ON_LINE, &[a, b, el(margin), seen.clone()])
            .unwrap()
    };
    // A point: within the Nettle's 800 (700 away), beyond it (900), beyond it but within the margin; the Whistler's 700.
    assert_eq!(cover(p(2000, 2700), 0), metal(80));
    assert_eq!(cover(p(2000, 2900), 0), metal(0));
    assert_eq!(cover(p(2000, 2900), 150), metal(80));
    assert_eq!(cover(p(4000, 2650), 0), metal(150));
    assert_eq!(cover(p(3000, 2000), 0), metal(0));
    // A line passing 1000 from both: nothing; with a margin of 250 the Nettle (800 + 250) but not the Whistler (950).
    assert_eq!(line(p(1000, 3000), p(5000, 3000), 0), metal(0));
    assert_eq!(line(p(1000, 3000), p(5000, 3000), 250), metal(80));
    // Passing 600 from both: both, each once.
    assert_eq!(line(p(1000, 2600), p(5000, 2600), 0), metal(230));
    // The line ends short of the Nettle: its nearest point is the end (2000, 3500), 1500 away.
    assert_eq!(line(p(2000, 4000), p(2000, 3500), 0), metal(0));
    // A line of one point is that point.
    assert_eq!(line(p(2000, 2700), p(2000, 2700), 0), metal(80));
    // The same answers exactly, as a point's distance.
    for (a, b, q) in [
        ((0, 0), (100, 0), (50, 30)),
        ((0, 0), (100, 0), (150, 0)),
        ((10, 10), (10, 10), (13, 14)),
        ((0, 0), (300, 400), (300, 0)),
    ] {
        for r in [0, 5000, 29_999, 30_000, 50_000, 240_000, 240_001] {
            let ab = crate::world::dist_milli(a, b);
            let exact = if ab == 0 {
                crate::world::dist_milli(a, q) <= r
            } else {
                // the distance to the segment, by sampling densely and checking against the closed form below
                let (dx, dz) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
                let t = (((q.0 - a.0) as f64 * dx + (q.1 - a.1) as f64 * dz) / (dx * dx + dz * dz))
                    .clamp(0.0, 1.0);
                let (cx, cz) = (a.0 as f64 + t * dx, a.1 as f64 + t * dz);
                (((q.0 as f64 - cx).powi(2) + (q.1 as f64 - cz).powi(2)).sqrt() * 1000.0)
                    <= r as f64
            };
            assert_eq!(
                crate::world::within_line_milli(a, b, q, r),
                exact,
                "{a:?} {b:?} {q:?} {r}"
            );
        }
    }
}

#[test]
fn a_building_is_remembered_longer_and_forgotten_once_its_place_is_seen_empty() {
    let far = format!("[{}]", unit_json(5, "armthund", 100, 100));
    let near = format!("[{}]", unit_json(5, "armthund", 2100, 2000));
    let mut w = World::new(10, 10);
    w.building_memory = 100;
    w.building_check = 250_000;
    w.update(&air_state(1, 30, &far, AIR_ENEMIES), &[]);
    assert_eq!(w.enemies.len(), 5);
    // 19 s later, nothing in sight: the units and the blip are forgotten after 10 s, the Nettle (a building) is not.
    w.update(&air_state(2, 600, &far, "[]"), &[]);
    assert_eq!(w.enemies.keys().copied().collect::<Vec<_>>(), vec![10]);
    assert!(w.aa_cover((2000, 2700), (2000, 2700), 0, false) > 0.0);
    // Our unit stands by its place and the state does not show it: it was destroyed out of our sight.
    w.update(&air_state(3, 900, &near, "[]"), &[]);
    assert!(w.enemies.is_empty());
    // Within the plain memory nothing changes: a building not reported by our unit is kept.
    let mut w = World::new(10, 10);
    w.building_memory = 100;
    w.update(&air_state(1, 30, &far, AIR_ENEMIES), &[]);
    w.update(&air_state(2, 150, &near, "[]"), &[]);
    assert!(w.enemies.contains_key(&10) && w.enemies.contains_key(&11));
    // The default (building_memory = memory): every enemy is forgotten after the memory.
    let mut w = World::new(10, 10);
    w.update(&air_state(1, 30, &far, AIR_ENEMIES), &[]);
    w.update(&air_state(2, 600, &far, "[]"), &[]);
    assert!(w.enemies.is_empty());
    // The host's parameters set both; without them the default.
    let params = std::fs::read_to_string(dir("testdata/params.toml")).expect("the parameters");
    // (testdata/params.toml ends with its [host] table)
    let p = format!("{params}\nbuilding_memory_s = 240\nbuilding_check_elmos = 300\n");
    let rt = Runtime::new(runtime::load_sources(vec![], &p).unwrap_or_else(|e| panic!("{e:?}")))
        .expect("a runtime");
    assert_eq!(
        (rt.world.building_memory, rt.world.building_check),
        (240, 300_000)
    );
    let rt = Runtime::new(runtime::load_sources(vec![], &params).unwrap()).expect("a runtime");
    assert_eq!(rt.world.building_memory, rt.world.memory);
}

#[test]
fn a_bomber_attacks_the_ground_a_fighter_patrols_and_a_text_reads_build_work() {
    // v0's texts with the test's goals: the bomber bombs the ground short of the start (the tests' factory_elmos, 300,
    // from it), the fighter patrols to the start;
    // a query reads the seconds a builder alone needs for a type (work over work a second).
    let texts = v0_with(
        "air",
        "zz_air.tacl",
        "query alone_s(B: own_unit, T: unit_type): s = T.build_time / type_of(B).build_power\n\n\
         goal zz_bomb \"a bomber bombs the ground short of our start\"\n  scope    any\n  each     B in own(combat) : unit_is(B, bomber_air)\n  score    0\n  wants    none\n  do       attack_at(unit: B, at: toward(my_start(self), pos(B), bar.factory_elmos))\n  claims   command(B)\n  priority P0\n\n\
         goal zz_patrol \"a fighter patrols to our start\"\n  scope    any\n  each     F in own(combat) : unit_is(F, fighter_air)\n  score    0\n  wants    none\n  do       patrol_to(unit: F, to: my_start(self))\n  claims   command(F)\n  priority P0\n",
    );
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"));
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    let units = format!(
        "[{},{},{}]",
        unit_json(5, "armthund", 1500, 500),
        unit_json(6, "armfig", 1000, 1000),
        unit_json(7, "armck", 600, 600)
    );
    let out = rt.think(&air_state(1, 30, &units, "[]"));
    let bomb: Vec<_> = out.orders.iter().filter(|o| o.unit == 5).collect();
    assert_eq!(bomb.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!(
        (bomb[0].cmd, bomb[0].target, bomb[0].at),
        ("attack", None, Some((800, 500)))
    );
    let json = bomb[0].to_json();
    assert_eq!(
        (json["cmd"].as_str(), json["x"].as_i64(), json["z"].as_i64()),
        (Some("attack"), Some(800), Some(500))
    );
    assert!(json.get("target").is_none());
    let patrol: Vec<_> = out.orders.iter().filter(|o| o.unit == 6).collect();
    assert_eq!(patrol.len(), 1, "{:?}", out.record["decisions"]);
    assert_eq!((patrol[0].cmd, patrol[0].at), ("patrol", Some((500, 500))));
    // The fields: work and work a second; a construction bot alone needs 25,000 / 80 = 312.5 s for the lab.
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).expect(n) as i64);
    assert_eq!(
        ctx.field(&ty("armalab"), binding::F_BUILD_TIME),
        Ok(Val::Num(25_000_000))
    );
    assert_eq!(
        ctx.field(&ty("armck"), binding::F_BUILD_POWER),
        Ok(Val::Num(80_000))
    );
    assert_eq!(
        ctx.field(&ty("armfig"), binding::F_BUILD_POWER),
        Ok(Val::Num(0))
    );
    let call = |name: &str, args: &[Val]| rt.program.defines[name].call(&ctx, args).unwrap();
    assert_eq!(
        call("alone_s", &[Val::Ent(OWN, 7), ty("armalab")]),
        Val::Num(312_500)
    );
}

// ---------------------------------------------------------------- handing out units

/// The allocation tests' texts and numbers: only the test's forms (no loop: every form runs every think), the tests'
/// own parameters.
fn alloc_runtime(tag: &str, text: &str) -> Runtime {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_alloc_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    std::fs::write(texts.join("alloc.tacl"), text).expect("the text");
    let params = texts.join("params.txt");
    std::fs::write(
        &params,
        "[bar]\nratio = 2\nguard_elmos = 400\nn = 3\nmin_n = 3\n",
    )
    .expect("the parameters");
    let loaded = runtime::load(&texts, &params);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt
}

/// Ten Pawns (54 metal each, ids 101-110) at home, unit 101 nearest the tower at (3000, 500) and 110 farthest.
fn pawns_at_home() -> String {
    let units: Vec<String> = (0..10)
        .map(|i| unit_json(101 + i, "armpw", 1400 - 80 * i, 500))
        .collect();
    format!("[{}]", units.join(","))
}

/// An enemy tower (Nettle, 80 metal, id 10) at (3000, 500), with `pawns` enemy Pawns (54 each) by it.
fn tower_guarded(pawns: i64) -> String {
    let mut e = vec![r#"{"id":10,"def":"armrl","team":1,"x":3000,"z":500}"#.to_string()];
    for i in 0..pawns {
        e.push(format!(
            r#"{{"id":{},"def":"armpw","team":1,"x":{},"z":560}}"#,
            20 + i,
            3000 + 20 * i
        ));
    }
    format!("[{}]", e.join(","))
}

fn units_ordered(out: &runtime::ThinkOut, rule: &str) -> Vec<i64> {
    let mut u: Vec<i64> = out.record["orders"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["rule"] == rule)
        .map(|o| o["unit"].as_i64().unwrap())
        .collect();
    u.sort();
    u
}

const GO_NEAREST: &str = "goal go_nearest \"the set number of our units nearest an enemy tower attack-move to it\"\n  scope    any\n  each     E in enemies(seen) : enemy_class(E, seen) = defence\n  score    0\n  wants    main_group: bar.n own_unit\n  do       fight_to(unit: main_group, to: enemy_pos(E, seen))\n  priority P2\n";

#[test]
fn a_goal_wanting_three_of_ten_fighters_gets_the_three_nearest() {
    let mut rt = alloc_runtime("nearest", GO_NEAREST);
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(0)));
    // No `give by`: nearest the instance's place (the tower) first.
    assert_eq!(
        units_ordered(&out, "go_nearest"),
        [101, 102, 103],
        "{}",
        out.record
    );
    assert!(out
        .orders
        .iter()
        .all(|o| o.cmd == "fight" && o.at == Some((3000, 500))));
    assert_eq!(rt.holdings.len(), 1);
    assert_eq!(rt.holdings[0].units, [101, 102, 103]);
    assert_eq!(
        out.record["alloc"][0]["units"],
        serde_json::json!([101, 102, 103])
    );
    // The next think: the same three are kept and their orders, repeats, are not sent again.
    let out = rt.think(&air_state(2, 60, &pawns_at_home(), &tower_guarded(0)));
    assert!(out.orders.is_empty(), "{}", out.record["orders"]);
    assert_eq!(rt.holdings[0].units, [101, 102, 103]);
    assert_eq!(out.record["alloc"][0]["kept"], 3);
}

/// The conquer-like goal: Pawns (combat units of ours), farthest from the tower last, until the units' metal is at
/// least `bar.ratio` times the armed enemies' metal by the tower.
const CONQUER: &str = "define assigned_value(G: group): metal = sum over V in G of type_of(V).cost\n\n\
query guard(E: enemy): metal =\n    sum over X in {X in enemies_near(enemy_pos(E, seen), bar.guard_elmos, seen) : enemy_armed(X, seen)}\n      of enemy_cost(X, seen)\n\n\
goal conquer \"our fighters nearest an enemy tower attack-move to it until they are worth the set times its guard\"\n  scope    any\n  each     E in enemies(seen) : enemy_class(E, seen) = defence\n  score    0\n  wants    main_group: until assigned_value(main_group) >= guard(E) * bar.ratio of own_unit\n  give by  dist(pos(U), enemy_pos(E, seen)) if U.done and class_of(type_of(U)) = combat\n  do       fight_to(unit: V, to: enemy_pos(E, seen)) for V in main_group\n  claims   units(main_group)\n  priority P2\n";

/// Every fighter of ours not otherwise held walks home (a per-unit goal).
const HOME: &str = "goal stay_home \"every fighter of ours walks to our start\"\n  scope    any\n  each     U in own(combat) : U.done\n  score    0\n  wants    none\n  do       move_to(unit: U, to: my_start(self))\n  claims   command(U)\n  priority P3\n";

#[test]
fn an_until_value_goal_stops_at_the_value() {
    let mut rt = alloc_runtime("until", CONQUER);
    // The guard: the tower (80) and two Pawns (108) = 188 metal; twice that is 376: seven Pawns (378), not six (324).
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(
        units_ordered(&out, "conquer"),
        (101..=107).collect::<Vec<_>>(),
        "{}",
        out.record
    );
    // No guard to speak of beyond the tower (80, twice 160): three Pawns (162).
    let mut rt = alloc_runtime("until2", CONQUER);
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(units_ordered(&out, "conquer"), [101, 102, 103]);
    // A guard worth more than all ten (540 against 2 x (80 + 54 x 9) = 1132): every one goes (no `min wants`).
    let mut rt = alloc_runtime("until3", CONQUER);
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(9)));
    assert_eq!(units_ordered(&out, "conquer").len(), 10);
    // A `min` is a floor: three would be enough, four go.
    let mut rt = alloc_runtime(
        "until_floor",
        &CONQUER.replace(
            "  priority P2\n",
            "  min      bar.min_n + 1\n  priority P2\n",
        ),
    );
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(units_ordered(&out, "conquer"), [101, 102, 103, 104]);
    // With `min wants` it is all or nothing: the condition must hold.
    let mut rt = alloc_runtime(
        "until4",
        &CONQUER.replace("  priority P2\n", "  min      wants\n  priority P2\n"),
    );
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(9)));
    assert!(units_ordered(&out, "conquer").is_empty(), "{}", out.record);
    assert!(rt.holdings.is_empty());
}

#[test]
fn min_refuses_an_instance_too_small() {
    let text = GO_NEAREST.replace("  priority P2\n", "  min      bar.min_n\n  priority P2\n");
    let mut rt = alloc_runtime("min", &text);
    let two = format!(
        "[{},{}]",
        unit_json(101, "armpw", 1400, 500),
        unit_json(102, "armpw", 1300, 500)
    );
    let out = rt.think(&air_state(1, 30, &two, &tower_guarded(0)));
    assert!(out.orders.is_empty(), "{}", out.record["orders"]);
    assert!(rt.holdings.is_empty());
    let d = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "go_nearest")
        .unwrap()
        .clone();
    assert_eq!(d["outcome"], "refused", "{d}");
    assert!(
        d["reason"].as_str().unwrap().contains("below its min"),
        "{d}"
    );
    // With a third unit it goes.
    let three = format!(
        "[{},{},{}]",
        unit_json(101, "armpw", 1400, 500),
        unit_json(102, "armpw", 1300, 500),
        unit_json(103, "armpw", 1200, 500)
    );
    let out = rt.think(&air_state(2, 60, &three, &tower_guarded(0)));
    assert_eq!(units_ordered(&out, "go_nearest"), [101, 102, 103]);
}

#[test]
fn the_held_units_leave_the_other_goals_instances() {
    let mut rt = alloc_runtime("held", &format!("{CONQUER}\n{HOME}"));
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(
        units_ordered(&out, "conquer"),
        (101..=107).collect::<Vec<_>>()
    );
    // The three not held walk home; the seven held are in no instance of the lower goal.
    assert_eq!(units_ordered(&out, "stay_home"), [108, 109, 110]);
    let d = out.record["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "stay_home")
        .unwrap()
        .clone();
    assert_eq!(d["refusals"]["claimed by conquer (held)"], 7, "{d}");
    // A goal of a higher priority still sees them (and wins them in the arbiter).
    let high = HOME.replace("priority P3", "priority P1");
    let mut rt = alloc_runtime("held_high", &format!("{CONQUER}\n{high}"));
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(units_ordered(&out, "stay_home").len(), 10);
    assert!(units_ordered(&out, "conquer").is_empty());
    // ... and the holding lets them go.
    assert!(rt.holdings.is_empty(), "{:?}", rt.holdings);
}

#[test]
fn an_instance_ending_frees_its_units() {
    let mut rt = alloc_runtime("end", &format!("{CONQUER}\n{HOME}"));
    rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(rt.holdings.len(), 1);
    // The tower is gone from sight: the instance is no longer offered, its holding ends and every fighter walks home.
    let out = rt.think(&air_state(2, 60, &pawns_at_home(), "[]"));
    assert!(rt.holdings.is_empty());
    assert_eq!(
        out.record["alloc"][0]["ended"],
        "its instance is no longer offered"
    );
    assert_eq!(
        units_ordered(&out, "stay_home"),
        (101..=110).collect::<Vec<_>>()
    );
}

/// The vignette of a capped conquer: of ten fighters at home only as many go as the guard asks for (twice its metal),
/// the rest stay home; when the guard grows the group grows, keeping the units it has; once the target is gone they
/// come home.
#[test]
fn vignette_alloc_a_capped_conquer_sends_enough_and_the_rest_stay_home() {
    let mut rt = alloc_runtime("vignette", &format!("{CONQUER}\n{HOME}"));
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(
        units_ordered(&out, "conquer"),
        (101..=107).collect::<Vec<_>>()
    );
    assert_eq!(units_ordered(&out, "stay_home"), [108, 109, 110]);
    // A third Pawn by the tower: the guard is 242, twice 484: nine Pawns (486); the seven are kept, two join.
    let out = rt.think(&air_state(2, 60, &pawns_at_home(), &tower_guarded(3)));
    assert_eq!(units_ordered(&out, "conquer"), [108, 109], "{}", out.record);
    assert_eq!(out.record["alloc"][0]["kept"], 7);
    assert_eq!(units_ordered(&out, "stay_home"), [110]);
    // The guard shrinks back: the group keeps its nine (an `until` group does not shrink while it runs).
    let out = rt.think(&air_state(3, 90, &pawns_at_home(), &tower_guarded(2)));
    assert_eq!(rt.holdings[0].units.len(), 9);
    assert!(units_ordered(&out, "conquer").is_empty());
    // The tower gone: all ten home.
    let out = rt.think(&air_state(4, 120, &pawns_at_home(), "[]"));
    assert_eq!(units_ordered(&out, "stay_home").len(), 10);
}

/// A text without a goal that hands out units holds nothing and records no allocation.
#[test]
fn a_text_with_no_allocation_records_none() {
    let mut rt = test_runtime();
    for out in play(&mut rt, GAME) {
        assert!(out.record.get("alloc").is_none());
    }
    assert!(rt.holdings.is_empty());
}

// ---------------------------------------------------------------- remembering buildings until seen gone

/// An enemy tower (Nettle, id 10) at (3000, 500) and an enemy Pawn (12) at (2000, 2000).
const TOWER_AND_PAWN: &str = r#"[{"id":10,"def":"armrl","team":1,"x":3000,"z":500},
    {"id":12,"def":"armpw","team":1,"x":2000,"z":2000}]"#;

/// A world with the tests' 60-second memory, the building memory on or off, which saw the tower and the Pawn at 0:01
/// with our one Pawn far from both.
fn memory_world(until_seen_gone: bool) -> World {
    let mut w = World::new(60, 60);
    w.until_seen_gone = until_seen_gone;
    let ours = format!("[{}]", unit_json(5, "armpw", 100, 100));
    w.update(&air_state(1, 30, &ours, TOWER_AND_PAWN), &[]);
    w
}

fn remembered(w: &World) -> Vec<i64> {
    w.enemies_at(false).map(|m| m.id).collect()
}

#[test]
fn a_building_seen_once_stays_remembered_after_the_unit_memory_and_units_still_expire() {
    let ours = format!("[{}]", unit_json(5, "armpw", 100, 100));
    let mut w = memory_world(true);
    w.update(&air_state(2, 30 * 61, &ours, "[]"), &[]);
    assert_eq!(remembered(&w), [10, 12], "within the unit memory both");
    w.update(&air_state(3, 30 * 100, &ours, "[]"), &[]);
    // The tower, at its place and with its type; the Pawn is forgotten after 60 s.
    assert_eq!(remembered(&w), [10]);
    let m = &w.enemies[&10];
    assert_eq!((m.x, m.z, m.ty), (3000, 500, w.type_of_name("armrl")));
    // The remembered queries read it, and how long ago it was seen (99 s).
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let rem = Val::Ent(TIER_KIND, 1);
    let tower = Val::Ent(binding::ENEMY, 10);
    assert_eq!(
        ctx.query(binding::Q_ENEMIES, std::slice::from_ref(&rem)),
        Ok(Val::Set(Arc::new(vec![tower.clone()])))
    );
    assert_eq!(
        ctx.query(binding::Q_ENEMY_CLASS, &[tower.clone(), rem.clone()]),
        Ok(enums.by_class[&Class::Defence].clone())
    );
    assert_eq!(
        ctx.query(binding::Q_ENEMY_POS, &[tower.clone(), rem.clone()]),
        Ok(binding::point((3000, 500)))
    );
    assert_eq!(
        ctx.query(binding::Q_LAST_SEEN, std::slice::from_ref(&tower)),
        Ok(Val::Num(99_000))
    );
    assert!(matches!(
        ctx.query(binding::Q_ENEMIES_NEAR, &[binding::point((3000, 500)), Val::Num(100_000), rem]),
        Ok(Val::Set(s)) if s.len() == 1
    ));
    // Not in sight now.
    assert!(ctx
        .query(binding::Q_ENEMY_POS, &[tower, Val::Ent(TIER_KIND, 0)])
        .is_err());
}

#[test]
fn a_remembered_building_is_dropped_when_its_place_is_seen_without_it() {
    let mut w = memory_world(true);
    // Our Pawn by the place while the state still reports the tower: kept.
    let near = format!("[{}]", unit_json(5, "armpw", 3100, 500));
    w.update(&air_state(2, 30 * 90, &near, TOWER_AND_PAWN), &[]);
    assert!(w.enemies.contains_key(&10));
    // Far away again, minutes later: kept.
    let far = format!("[{}]", unit_json(5, "armpw", 100, 100));
    w.update(&air_state(3, 30 * 300, &far, "[]"), &[]);
    assert!(w.enemies.contains_key(&10));
    // By the place, and the state does not report it: gone.
    w.update(&air_state(4, 30 * 301, &near, "[]"), &[]);
    assert!(!w.enemies.contains_key(&10), "{:?}", remembered(&w));
}

#[test]
fn a_remembered_building_is_dropped_when_it_dies_in_sight() {
    let mut w = memory_world(true);
    let ours = format!("[{}]", unit_json(5, "armpw", 100, 100));
    let line = format!(
        r#"{{"v":1,"type":"state","seq":2,"frame":60,"units":{ours},"defs":{AIR_DEFS},"enemies":[],"gone":[10],"events":[]}}"#
    );
    let Msg::State(st) = protocol::parse(&line.replace('\n', " ")).expect("a message") else {
        panic!("a state")
    };
    w.update(&st, &[]);
    assert_eq!(remembered(&w), [12]);
}

#[test]
fn with_the_building_memory_off_every_enemy_is_forgotten_as_before() {
    let ours = format!("[{}]", unit_json(5, "armpw", 100, 100));
    let mut w = memory_world(false);
    w.update(&air_state(2, 30 * 61, &ours, "[]"), &[]);
    assert_eq!(remembered(&w), [10, 12]);
    w.update(&air_state(3, 30 * 62, &ours, "[]"), &[]);
    assert!(remembered(&w).is_empty(), "{:?}", remembered(&w));
    // the timed memory: a building is kept for host.building_memory_s
    let mut w = memory_world(false);
    w.building_memory = 200;
    w.update(&air_state(2, 30 * 150, &ours, "[]"), &[]);
    assert_eq!(remembered(&w), [10]);
    w.update(&air_state(3, 30 * 202, &ours, "[]"), &[]);
    assert!(remembered(&w).is_empty());
}

// ---------------------------------------------------------------- quiet thinks

#[test]
fn quiet_thinks_take_in_their_states_and_decide_nothing() {
    // The recorded game's first two states quiet: no order, no decision, the units and enemies taken in; the third
    // think decides as a first think does (every loop due).
    let mut rt = test_runtime();
    rt.quiet = 2;
    let outs = play(&mut rt, GAME);
    assert!(outs.len() >= 3);
    for o in &outs[..2] {
        assert!(o.orders.is_empty());
        assert_eq!(o.record["quiet"], true, "{}", o.record);
        assert!(o.record.get("decisions").is_none());
    }
    assert!(outs[0].record["units"].as_u64().unwrap() > 0);
    let third = &outs[2].record;
    assert!(third.get("quiet").is_none());
    // As a first think: the root due by its cycle, its campaigns spawned (those whose continue while holds).
    let loops = third["loops"].as_array().unwrap();
    assert_eq!(loops[0]["due"], "cycle", "{third}");
    assert!(
        loops.len() >= 2 && loops[1..].iter().all(|l| l["due"] == "spawned"),
        "{third}"
    );
    assert!(!third["decisions"].as_array().unwrap().is_empty());
}

// ---------------------------------------------------------------- units made

/// A state of the tests' own for the units made: kinds_state's definitions and the commander (armcom), our units and
/// the state's events as given.
fn made_state(seq: i64, units: &[(i64, &str, f64)], events: &[(&str, i64, &str)]) -> State {
    let defs = r#"[
        {"name":"armcom","commander":true,"builder":true,"speed":40,"weapons":1,"ground_weapons":1,"metal":1000,"build_options":["armvp"]},
        {"name":"armvp","factory":true,"builder":true,"metal":500,"build_options":["armstump","armflash","armcv"]},
        {"name":"armstump","speed":70,"weapons":1,"ground_weapons":1,"metal":200},
        {"name":"armflash","speed":100,"weapons":1,"ground_weapons":1,"metal":100},
        {"name":"armcv","speed":60,"builder":true,"metal":150}]"#;
    let units: Vec<String> = units
        .iter()
        .map(|(id, def, build)| {
            format!(
                r#"{{"id":{id},"def":"{def}","x":{x},"z":100,"hp":10,"max_hp":10,"build":{build},"queue":0,"idle":true,"building":-1}}"#,
                x = 100 + id * 10
            )
        })
        .collect();
    let events: Vec<String> = events
        .iter()
        .map(|(kind, id, def)| {
            format!(
                r#"{{"type":"{kind}","unit":{id},"def":"{def}","frame":{f}}}"#,
                f = seq * 30
            )
        })
        .collect();
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":[{units}],"defs":{defs},"enemies":[],"events":[{events}]}}"#,
        frame = seq * 30,
        units = units.join(","),
        events = events.join(",")
    );
    match protocol::parse(&line.replace('\n', " ")).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// `made(K)` and `made_done(K)` of a world, as counts.
fn made_counts(w: &World, kind: &str) -> (i64, i64) {
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w,
        facts: &facts,
        enums: &enums,
    };
    let k = ctx.kind_value(kind).unwrap();
    let n = |id| match ctx.query(id, std::slice::from_ref(&k)).unwrap() {
        Val::Num(n) => n / 1000,
        other => panic!("a number, not {other:?}"),
    };
    (n(binding::Q_MADE), n(binding::Q_MADE_DONE))
}

#[test]
fn made_counts_every_unit_started_finished_or_not_alive_or_dead() {
    let mut w = World::new(30, 30);
    w.counters = kinds_counters();
    let com = (9, "armcom", 1.0);
    let plant = (1, "armvp", 1.0);
    // The commander the game starts with is no build; the plant is.
    w.update(
        &made_state(
            1,
            &[com, plant],
            &[
                ("created", 9, "armcom"),
                ("finished", 9, "armcom"),
                ("created", 1, "armvp"),
                ("finished", 1, "armvp"),
            ],
        ),
        &[],
    );
    assert_eq!(made_counts(&w, "armada_commander"), (0, 0));
    assert_eq!(made_counts(&w, "vehicle_plant"), (1, 1));
    assert_eq!(made_counts(&w, "stout"), (0, 0));
    // A Stout started (unfinished); a Blitz started and destroyed before the next state: both made, neither finished.
    w.update(
        &made_state(
            2,
            &[com, plant, (2, "armstump", 0.4)],
            &[
                ("created", 2, "armstump"),
                ("created", 3, "armflash"),
                ("destroyed", 3, "armflash"),
            ],
        ),
        &[],
    );
    assert_eq!(made_counts(&w, "stout"), (1, 0));
    assert_eq!(made_counts(&w, "blitz"), (1, 0));
    // By role (the tests' counter table: the Blitz a raider, the Stout an assault) and by capability.
    assert_eq!(made_counts(&w, "raider"), (1, 0));
    assert_eq!(made_counts(&w, "assault"), (1, 0));
    assert_eq!(made_counts(&w, "armada"), (3, 1));
    // The Stout finished; the Blitz's id comes again for a second Stout: two made, one finished.
    w.update(
        &made_state(
            3,
            &[com, plant, (2, "armstump", 1.0), (3, "armstump", 0.1)],
            &[("finished", 2, "armstump"), ("created", 3, "armstump")],
        ),
        &[],
    );
    assert_eq!(made_counts(&w, "stout"), (2, 1));
    // The same events again count nothing twice.
    w.update(
        &made_state(
            4,
            &[com, plant, (2, "armstump", 1.0), (3, "armstump", 0.2)],
            &[("created", 3, "armstump"), ("finished", 2, "armstump")],
        ),
        &[],
    );
    assert_eq!(made_counts(&w, "stout"), (2, 1));
    // Dead units stay counted.
    w.update(
        &made_state(
            5,
            &[com, plant],
            &[("destroyed", 2, "armstump"), ("destroyed", 3, "armstump")],
        ),
        &[],
    );
    assert_eq!(made_counts(&w, "stout"), (2, 1));
    assert_eq!(made_counts(&w, "blitz"), (1, 0));
    assert_eq!(made_counts(&w, "construction_vehicle"), (0, 0));
}

#[test]
fn made_counts_units_a_state_shows_where_no_event_named_them() {
    // A decision case's states carry no events: the units a state first shows count as made (the commander not), as
    // finished where they are finished; a later state that shows one finished counts it finished.
    let mut w = World::new(30, 30);
    w.counters = kinds_counters();
    let units = [
        (9, "armcom", 1.0),
        (1, "armvp", 1.0),
        (2, "armstump", 1.0),
        (4, "armstump", 0.5),
    ];
    w.update(&made_state(1, &units, &[]), &[]);
    assert_eq!(made_counts(&w, "armada_commander"), (0, 0));
    assert_eq!(made_counts(&w, "stout"), (2, 1));
    assert_eq!(made_counts(&w, "vehicle_plant"), (1, 1));
    let units = [
        (9, "armcom", 1.0),
        (1, "armvp", 1.0),
        (2, "armstump", 1.0),
        (4, "armstump", 1.0),
    ];
    w.update(&made_state(2, &units, &[]), &[]);
    assert_eq!(made_counts(&w, "stout"), (2, 2));
}

#[test]
fn a_text_follows_a_schedule_by_the_units_made() {
    // A factory goal that makes Stouts until two were made: it builds while fewer were started, and stops at two
    // although one of them died (own_kind, the units standing, would build a third).
    let texts = v0_with(
        "made",
        "zz_made.tacl",
        "query stouts_made: 1 = made(stout)\n\
         query stouts_done: 1 = made_done(stout)\n\
         query opening_unit(F: own_unit): unit_type =\n    option_of(F, construction_vehicle) if made(construction_vehicle) < bar.first_cons;\n    option_of(F, raider)               otherwise\n\n\
         goal two_stouts \"a factory makes Stouts until two were made\"\n  scope    any\n  each     F in own(factory) : F.done and made(stout) < bar.stouts_max\n  where    T = option_of(F, stout)\n  score    0\n  wants    none\n  do       build(unit: F, type: T, at: pos(F))\n  claims   command(F)\n  priority P0\n",
    );
    let params = std::fs::read_to_string(dir("testdata/params.toml"))
        .expect("the parameters")
        .replace("[bar]\n", "[bar]\nstouts_max = 2\nfirst_cons = 1\n");
    let params_file = texts.join("params.toml");
    std::fs::write(&params_file, params).expect("the parameters copy");
    let loaded = runtime::load(&texts, &params_file);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.counters = kinds_counters();
    let com = (9, "armcom", 1.0);
    let plant = (1, "armvp", 1.0);
    let builds = |out: &runtime::ThinkOut| {
        out.record["orders"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["rule"] == "two_stouts")
            .count()
    };
    let out = rt.think(&made_state(1, &[com, plant], &[("created", 1, "armvp")]));
    assert_eq!(builds(&out), 1, "{:?}", out.record["decisions"]);
    let out = rt.think(&made_state(
        2,
        &[com, plant, (2, "armstump", 0.5)],
        &[("created", 2, "armstump")],
    ));
    assert_eq!(builds(&out), 1, "{:?}", out.record["decisions"]);
    let out = rt.think(&made_state(
        3,
        &[com, plant, (3, "armstump", 0.2)],
        &[("destroyed", 2, "armstump"), ("created", 3, "armstump")],
    ));
    assert_eq!(builds(&out), 0, "{:?}", out.record["decisions"]);
    fn call(rt: &Runtime, name: &str, args: &[Val]) -> Val {
        let enums = Enums::new(&rt.program.enums).unwrap();
        let ctx = Ctx {
            w: &rt.world,
            facts: &rt.facts,
            enums: &enums,
        };
        rt.program.defines[name].call(&ctx, args).unwrap()
    }
    let ty = |rt: &Runtime, n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).expect(n) as i64);
    assert_eq!(call(&rt, "stouts_made", &[]), Val::Num(2000));
    assert_eq!(call(&rt, "stouts_done", &[]), Val::Num(0));
    // The opening: constructors until the set number was made, then raiders.
    let factory = [Val::Ent(OWN, 1)];
    assert_eq!(call(&rt, "opening_unit", &factory), ty(&rt, "armcv"));
    rt.think(&made_state(
        4,
        &[com, plant, (4, "armcv", 0.3)],
        &[("created", 4, "armcv")],
    ));
    assert_eq!(call(&rt, "opening_unit", &factory), ty(&rt, "armflash"));
}

// ---------------------------------------------------------------- queues and current commands

/// The queue tests' definitions with BAR's names: the commander (build range 145), a construction bot (130), a
/// construction turret (400, immobile), a bot lab, a solar, an extractor and a Pawn.
const QUEUE_DEFS: &str = r#"[
    {"name":"armcom","commander":true,"builder":true,"speed":37,"weapons":1,"ground_weapons":1,"metal":2700,"build_speed":300,"build_distance":145,"build_options":["armsolar","armmex","armlab","armnanotc"]},
    {"name":"armck","builder":true,"speed":40,"metal":110,"build_speed":80,"build_distance":130,"build_options":["armsolar","armmex"]},
    {"name":"armnanotc","builder":true,"speed":0,"metal":230,"build_speed":200,"build_distance":400},
    {"name":"armlab","factory":true,"builder":true,"metal":500,"build_speed":150,"build_distance":0,"build_options":["armck","armpw"]},
    {"name":"armsolar","metal":150,"energy_make":20},
    {"name":"armmex","extractor":true,"metal":50},
    {"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"metal":54}]"#;

/// One of our units for the queue tests: its queue (pending included) and pending orders, what it builds, and its jobs
/// ("" for none).
fn queue_unit(
    id: i64,
    def: &str,
    at: (i64, i64),
    q: (i64, i64),
    building: i64,
    jobs: &str,
) -> String {
    let jobs = if jobs.is_empty() {
        String::new()
    } else {
        format!(r#","jobs":{jobs}"#)
    };
    format!(
        r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":10,"max_hp":10,"build":{b},"queue":{queue},"pending":{pending},"idle":{idle},"building":{building}{jobs}}}"#,
        x = at.0,
        z = at.1,
        b = if def == "armsolar" { 0.5 } else { 1.0 },
        queue = q.0,
        pending = q.1,
        idle = q.0 == 0
    )
}

fn queue_state(seq: i64, units: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":[{units}],"defs":{QUEUE_DEFS},"enemies":[],"events":[]}}"#,
        frame = seq * 30,
        units = units.join(",")
    );
    match protocol::parse(&line.replace('\n', " ")).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// Only the test's forms (no loop: every form runs every think), its parameters, our start at (500, 500).
fn queue_runtime(tag: &str, text: &str) -> Runtime {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_queue_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    std::fs::write(texts.join("queue.tacl"), text).expect("the text");
    let params = texts.join("params.txt");
    std::fs::write(
        &params,
        "[bar]\na_elmos = 100\nb_elmos = 200\nc_elmos = 300\nstep_elmos = 100\nlist_len = 3\n",
    )
    .expect("the parameters");
    let loaded = runtime::load(&texts, &params);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt
}

/// A query of the binding over a runtime's world.
fn ask(rt: &Runtime, id: u16, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    ctx.query(id, args).unwrap()
}

fn task(rt: &Runtime, name: &str) -> Val {
    Enums::new(&rt.program.enums).unwrap().tasks[name].clone()
}

fn pt(x: i64, z: i64) -> Val {
    binding::point((x, z))
}

const BUILD_LIST: &str = "goal build_list \"an idle commander builds a solar and appends two more\"\n  scope    any\n  each     C in own(commander) : C.idle\n  where    T = option_of(C, armada_solar_collector)\n  score    0\n  wants    none\n  do       build(unit: C, type: T, at: toward(pos(C), my_start(self), bar.a_elmos));\n           build(unit: C, type: T, at: toward(pos(C), my_start(self), bar.b_elmos), queue: 1);\n           build(unit: C, type: T, at: toward(pos(C), my_start(self), bar.c_elmos), queue: 1)\n  priority P1\n\ngoal lab_queue \"the lab appends a construction bot (queue is ignored for a factory)\"\n  scope    any\n  each     F in own(factory) : F.done and queue_length(F) = 0\n  where    T = option_of(F, armada_construction_bot)\n  score    0\n  wants    none\n  do       build(unit: F, type: T, at: pos(F), queue: 1)\n  priority P1\n";

#[test]
fn one_form_gives_a_build_and_appends_more_in_one_think() {
    let mut rt = queue_runtime("list", BUILD_LIST);
    let com = |q, jobs: &str| queue_unit(9, "armcom", (1500, 500), q, -1, jobs);
    let lab = queue_unit(1, "armlab", (3000, 500), (0, 0), -1, "");
    let out = rt.think(&queue_state(1, &[com((0, 0), ""), lab.clone()]));
    let orders = out.record["orders"].as_array().unwrap().clone();
    let list: Vec<&serde_json::Value> = orders
        .iter()
        .filter(|o| o["rule"] == "build_list")
        .collect();
    assert_eq!(list.len(), 3, "{}", out.record["decisions"]);
    // The first replaces the queue, the others are appended; in the order written.
    assert!(list[0].get("queue").is_none(), "{}", list[0]);
    assert_eq!(list[1]["queue"], true);
    assert_eq!(list[2]["queue"], true);
    let xs: Vec<i64> = list.iter().map(|o| o["x"].as_i64().unwrap()).collect();
    assert_eq!(xs, [1400, 1300, 1200]);
    // A factory's production always appends: no `queue` (the engine would make five).
    let lab_orders: Vec<&serde_json::Value> =
        orders.iter().filter(|o| o["rule"] == "lab_queue").collect();
    assert_eq!(lab_orders.len(), 1);
    assert!(lab_orders[0].get("queue").is_none(), "{}", lab_orders[0]);
    // The host's queue: three builds, the list ends at the last.
    let c = [Val::Ent(OWN, 9)];
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &c), Val::Num(3000));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &c), pt(1200, 500));
    assert_eq!(ask(&rt, binding::Q_CURRENT_COMMAND, &c), task(&rt, "build"));
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &c), pt(1400, 500));
    assert_eq!(
        ask(
            &rt,
            binding::Q_QUEUED_AT,
            &[pt(1250, 500), Val::Num(60_000)]
        ),
        Val::Num(2000)
    );
    // On their way (pending): the commander is busy and its queue the host's.
    let out = rt.think(&queue_state(
        2,
        &[
            com((3, 3), ""),
            queue_unit(1, "armlab", (3000, 500), (1, 0), -1, ""),
        ],
    ));
    assert!(
        units_ordered(&out, "build_list").is_empty(),
        "{}",
        out.record["orders"]
    );
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &c), Val::Num(3000));
    // Arrived: the engine's queue, the first build done and the second's place snapped.
    let jobs = r#"[{"cmd":"build","def":"armsolar","x":1304,"z":504},{"cmd":"build","def":"armsolar","x":1200,"z":500}]"#;
    rt.think(&queue_state(3, &[com((2, 0), jobs), lab.clone()]));
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &c), Val::Num(2000));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &c), pt(1200, 500));
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &c), pt(1304, 504));
    // The factory: its production queue.
    assert_eq!(
        ask(&rt, binding::Q_QUEUED_BUILDS, &[Val::Ent(OWN, 1)]),
        Val::Num(0)
    );
    // Idle again: the list starts afresh, its first order replacing.
    let out = rt.think(&queue_state(4, &[com((0, 0), ""), lab]));
    let list: Vec<serde_json::Value> = out.record["orders"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["rule"] == "build_list")
        .cloned()
        .collect();
    assert_eq!(list.len(), 3);
    assert!(list[0].get("queue").is_none());
}

#[test]
fn a_replacing_order_after_appended_ones_of_the_same_form_is_refused() {
    let text = "goal wrong_list \"appends, then replaces\"\n  scope    any\n  each     C in own(commander) : C.idle\n  where    T = option_of(C, armada_solar_collector)\n  score    0\n  wants    none\n  do       build(unit: C, type: T, at: toward(pos(C), my_start(self), bar.a_elmos), queue: 1); move_to(unit: C, to: my_start(self))\n  priority P1\n";
    let mut rt = queue_runtime("wrong", text);
    let out = rt.think(&queue_state(
        1,
        &[queue_unit(9, "armcom", (1500, 500), (0, 0), -1, "")],
    ));
    // The goal instance is refused whole (an order of it was refused).
    assert!(
        units_ordered(&out, "wrong_list").is_empty(),
        "{}",
        out.record["decisions"]
    );
    assert!(
        out.record["decisions"]
            .to_string()
            .contains("has an order of this form already"),
        "{}",
        out.record["decisions"]
    );
}

const EXTEND_LIST: &str = "goal extend_list \"a constructor's list grows by a build a think up to the set length, each next to the list's end\"\n  scope    any\n  each     B in own(constructor) : B.done and queued_builds(B) < bar.list_len\n  where    T = option_of(B, armada_solar_collector)\n  score    0\n  wants    none\n  do       build(unit: B, type: T, at: toward(queue_end(B), my_start(self), bar.step_elmos), queue: 1)\n  priority P1\n\ngoal idle_home \"an idle constructor walks home\"\n  scope    any\n  each     B in own(constructor) : B.idle\n  score    0\n  wants    none\n  do       move_to(unit: B, to: my_start(self))\n  priority P2\n";

#[test]
fn a_builder_with_queued_work_is_busy_and_its_list_grows_from_its_end() {
    let mut rt = queue_runtime("extend", EXTEND_LIST);
    let ck = |q, building| queue_unit(20, "armck", (2000, 500), q, building, "");
    let b = [Val::Ent(OWN, 20)];
    let placed = |out: &runtime::ThinkOut| -> Vec<(i64, bool)> {
        out.record["orders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["x"].as_i64().unwrap(), o["queue"] == true))
            .collect()
    };
    // Idle: the first build of the list (appended to an empty queue); the walk home is refused (claimed).
    let out = rt.think(&queue_state(1, &[ck((0, 0), -1)]));
    assert_eq!(placed(&out), [(1900, true)], "{}", out.record["decisions"]);
    // Busy while its orders travel and while its queue is not empty: no walk home; one more build a think, each
    // 100 elmos on from the list's end.
    let out = rt.think(&queue_state(2, &[ck((1, 1), -1)]));
    assert_eq!(placed(&out), [(1800, true)]);
    let out = rt.think(&queue_state(3, &[ck((2, 1), -1)]));
    assert_eq!(placed(&out), [(1700, true)]);
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &b), Val::Num(3000));
    let out = rt.think(&queue_state(4, &[ck((3, 0), -1)]));
    assert!(placed(&out).is_empty(), "{}", out.record["orders"]);
    // A state without jobs: the first build done (the engine's queue is two) and the second begun (a solar of ours at
    // its place): the list is the last two, and grows again from its end.
    let solar = queue_unit(50, "armsolar", (1800, 500), (0, 0), -1, "");
    let out = rt.think(&queue_state(5, &[ck((2, 0), 50), solar]));
    assert_eq!(placed(&out), [(1600, true)]);
    assert_eq!(ask(&rt, binding::Q_CURRENT_COMMAND, &b), task(&rt, "build"));
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &b), pt(1800, 500));
    assert_eq!(ask(&rt, binding::Q_COMMAND_UNIT, &b), Val::Ent(OWN, 50));
    // Its queue empty: no job, and the list starts again.
    let out = rt.think(&queue_state(6, &[ck((0, 0), -1)]));
    assert_eq!(placed(&out), [(1900, true)]);
    assert!(units_ordered(&out, "idle_home").is_empty());
}

#[test]
fn the_current_command_and_the_build_range_from_the_bridge_and_without_it() {
    let mut rt = queue_runtime("current", "-- no forms: the queries only\n");
    // A turret repairing a solar (from `jobs`); the commander building it with no jobs; an idle constructor; the lab
    // producing two; a constructor with a list (two builds and a move).
    let repair = r#"[{"cmd":"repair","target":31,"x":2100,"z":600}]"#;
    let list = r#"[{"cmd":"build","def":"armsolar","x":1200,"z":500},{"cmd":"build","def":"armmex","x":1300,"z":500},{"cmd":"move","x":1000,"z":500}]"#;
    let units = [
        queue_unit(30, "armnanotc", (2000, 500), (1, 0), 31, repair),
        queue_unit(31, "armsolar", (2100, 600), (0, 0), -1, ""),
        queue_unit(9, "armcom", (2200, 600), (1, 0), 31, ""),
        queue_unit(21, "armck", (900, 900), (0, 0), -1, ""),
        queue_unit(1, "armlab", (3000, 500), (2, 0), -1, ""),
        queue_unit(20, "armck", (1100, 500), (3, 0), -1, list),
    ];
    rt.think(&queue_state(1, &units));
    let u = |id| [Val::Ent(OWN, id)];
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &u(30)),
        task(&rt, "repair")
    );
    assert_eq!(ask(&rt, binding::Q_COMMAND_UNIT, &u(30)), Val::Ent(OWN, 31));
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &u(30)), pt(2100, 600));
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &u(9)),
        task(&rt, "build")
    );
    assert_eq!(ask(&rt, binding::Q_COMMAND_UNIT, &u(9)), Val::Ent(OWN, 31));
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &u(9)), pt(2100, 600));
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &u(21)),
        task(&rt, "none")
    );
    assert_eq!(ask(&rt, binding::Q_COMMAND_AT, &u(21)), Val::None);
    assert_eq!(ask(&rt, binding::Q_COMMAND_UNIT, &u(21)), Val::None);
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &u(21)), pt(900, 900));
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &u(21)), Val::Num(0));
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &u(1)),
        task(&rt, "build")
    );
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &u(1)), Val::Num(2000));
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &u(20)), Val::Num(2000));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &u(20)), pt(1000, 500));
    assert_eq!(
        ask(
            &rt,
            binding::Q_QUEUED_AT,
            &[pt(1250, 500), Val::Num(60_000)]
        ),
        Val::Num(2000)
    );
    // The build range: the turret's 400 elmos.
    let in_range = |id, p: Val| ask(&rt, binding::Q_IN_BUILD_RANGE, &[Val::Ent(OWN, id), p]);
    assert_eq!(in_range(30, pt(2100, 600)), Val::Bool(true));
    assert_eq!(in_range(30, pt(2500, 500)), Val::Bool(false));
    assert_eq!(in_range(1, pt(3000, 500)), Val::Bool(false));
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).expect(n) as i64);
    assert_eq!(
        ctx.field(&ty("armnanotc"), binding::F_BUILD_RANGE),
        Ok(Val::Num(400_000))
    );
    assert_eq!(
        ctx.field(&ty("armsolar"), binding::F_BUILD_RANGE),
        Ok(Val::Num(0))
    );
    // An order of ours on its way: the host's queue (the engine's plus the appended move) until it arrives.
    rt.world.note_order(&protocol::Order {
        unit: 20,
        cmd: "move",
        at: Some((800, 500)),
        queue: true,
        ..protocol::Order::default()
    });
    let mut units2 = units.to_vec();
    units2[5] = queue_unit(20, "armck", (1100, 500), (4, 1), -1, list);
    rt.think(&queue_state(2, &units2));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &u(20)), pt(800, 500));
    // Arrived: the engine's queue again.
    rt.think(&queue_state(3, &units));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &u(20)), pt(1000, 500));
    // A replacing order of ours: the queue is that order alone; a stop empties it.
    rt.world.note_order(&protocol::Order {
        unit: 20,
        cmd: "guard",
        target: Some(1),
        ..protocol::Order::default()
    });
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &u(20)),
        task(&rt, "guard")
    );
    assert_eq!(ask(&rt, binding::Q_COMMAND_UNIT, &u(20)), Val::Ent(OWN, 1));
    assert_eq!(ask(&rt, binding::Q_QUEUE_END, &u(20)), pt(3000, 500));
    rt.world.note_order(&protocol::Order {
        unit: 20,
        cmd: "stop",
        ..protocol::Order::default()
    });
    assert_eq!(ask(&rt, binding::Q_QUEUED_BUILDS, &u(20)), Val::Num(0));
}

#[test]
fn the_bridge_jobs_and_build_distance_are_read_and_queue_is_sent() {
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"units":[{"id":5,"def":"armck","x":1,"z":2,"queue":2,"jobs":[{"cmd":"build","def":"armmex","x":10.5,"z":20},{"cmd":"repair","target":7}]},{"id":6,"def":"armck","x":1,"z":2,"queue":0,"jobs":{}},{"id":8,"def":"armpw","x":1,"z":2,"queue":0}],"defs":[{"name":"armck","build_distance":130}]}"#;
    let Msg::State(st) = protocol::parse(line).unwrap() else {
        panic!("a state")
    };
    assert_eq!(st.defs[0].build_distance, 130.0);
    let jobs = st.units[0].jobs.as_ref().unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        (jobs[0].cmd.as_str(), jobs[0].def.as_deref(), jobs[0].at),
        ("build", Some("armmex"), Some((10.5, 20.0)))
    );
    assert_eq!(
        (jobs[1].cmd.as_str(), jobs[1].target, jobs[1].at),
        ("repair", Some(7), None)
    );
    assert_eq!(st.units[1].jobs, Some(Vec::new()));
    assert_eq!(st.units[2].jobs, None);
    let o = protocol::Order {
        unit: 5,
        cmd: "move",
        at: Some((1, 2)),
        queue: true,
        ..protocol::Order::default()
    };
    let v: serde_json::Value = serde_json::from_str(&protocol::orders_line(1, &[o])).unwrap();
    assert_eq!(v["orders"][0]["queue"], true);
    let plain = protocol::Order {
        unit: 5,
        cmd: "move",
        at: Some((1, 2)),
        ..protocol::Order::default()
    };
    let v: serde_json::Value = serde_json::from_str(&protocol::orders_line(1, &[plain])).unwrap();
    assert!(v["orders"][0].get("queue").is_none());
}

// ---------------------------------------------------------------- the micro features

/// The micro feature tests' definitions, the tests' own numbers: our Gunslinger (`armmav`, range 500), the commander
/// (range 300, a D-gun), a construction bot (`armck`, unarmed), a tower of ours; the enemy's brute (range 200, 80 dps,
/// 200 metal, 1000 health) and longshot (range 900).
const DEFS_MICRO: &str = r#"[{"name":"armmav","speed":60,"weapons":1,"ground_weapons":1,"range":500,"ground_range":500,"air_range":0,"dps":50,"metal":100,"max_hp":500,"reload_time":1.5},
{"name":"armcom","speed":37.5,"builder":true,"commander":true,"weapons":2,"ground_weapons":2,"range":300,"ground_range":300,"air_range":300,"dps":100,"metal":2700,"max_hp":3700,"build_distance":145},
{"name":"armck","speed":40,"builder":true,"metal":110,"max_hp":600,"build_distance":130},
{"name":"tower","speed":0,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300,"air_range":0,"dps":60,"metal":150,"max_hp":1500},
{"name":"brute","speed":40,"weapons":1,"ground_weapons":1,"range":200,"dps":80,"metal":200,"max_hp":1000},
{"name":"longshot","speed":80,"weapons":1,"ground_weapons":1,"range":900,"dps":30,"metal":300,"max_hp":400}]"#;

/// One of our units (finished, idle) with its health and further fields (`extra`, starting with a comma).
fn own_micro(id: i64, def: &str, at: (i64, i64), hp: (i64, i64), extra: &str) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{},"z":{},"hp":{},"max_hp":{},"build":1,"queue":0,"pending":0,"idle":true,"building":-1,"vx":0,"vz":0{extra}}}"#,
        at.0, at.1, hp.0, hp.1
    )
}

fn foe_micro(id: i64, def: &str, at: (i64, i64), hp: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","team":1,"x":{},"z":{},"vx":0,"vz":0,"hp":{hp}}}"#,
        at.0, at.1
    )
}

fn msg_micro(kind: &str, seq: i64, frame: i64, units: &[String], enemies: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"{kind}","seq":{seq},"frame":{frame},"units":[{}],"enemies":[{}],"defs":{}}}"#,
        units.join(","),
        enemies.join(","),
        DEFS_MICRO.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) | Msg::Micro(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A test's root whose forms are about something else: every class of the binding run by none, on purpose (checks 72,
/// 74; lines of a `binding bar` block).
pub const CLASSES_NONE: &str = "  class line follows none;\n  class scout follows none;\n  class fire_support follows none;\n  class strike follows none;\n  class support follows none;\n  class controller follows none;\n  class worker follows none;\n  class key_piece follows none;\n  class transport follows none;\n  class covert follows none;\n  infra_class production follows none;\n  infra_class economy follows none;\n  infra_class capacity follows none;\n  infra_class construction follows none;\n  infra_class technology follows none;\n  infra_class service follows none;\n  infra_class defence follows none;\n  infra_class barrier follows none;\n  infra_class sensor follows none;\n  infra_class protection follows none;\n  infra_class strategic follows none;\n  infra_class transit follows none;\n  infra_class headquarters follows none;\n  infra_class decoy follows none;\n";

/// A root, a campaign and a micro tactic (cycle 0.1 s) that runs the test's forms `runs`, with the test's text, its
/// parameters and `[host]` lines; our start at (500, 500) on a 6000 by 4000 map.
fn runtime_micro(tag: &str, runs: &str, text: &str, host: &str) -> Runtime {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_micro16_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    let loops = format!(
        "strategy bar_team \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  spend    metal above metal_cap(self) for bar.think_s\n  spend    energy above energy_cap(self) for bar.think_s\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign army for self\n\n\
         campaign army \"spawns the micro tactic\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  spawn    tactic micro for self\n  runs     nothing\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
         tactic micro \"the test's micro forms\"\n  scope    any\n  cycle    bar.micro_s\n  serves   fight\n  runs     {runs}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
         rule nothing \"orders nothing (and answers the unspent stores none of the tests reaches: above its cap)\"\n  scope    any\n  when     now() < 0 and unspent(metal) and unspent(energy)\n  do       mark idle_army(my_start(self)) for bar.think_s\n  priority P3\n\n\
         binding bar {{\n  fact idle_army(point);\n{CLASSES_NONE}}}\n"
    );
    std::fs::write(texts.join("loops.tacl"), loops).expect("the loops");
    std::fs::write(texts.join("micro16.tacl"), text).expect("the text");
    let params = texts.join("params.toml");
    // root_s = 1: at 2 the root (stagger phase 0) first runs at think 2 and spawns nothing at think 1
    std::fs::write(
        &params,
        format!("[bar]\nroot_s = 1\nthink_s = 1\nmicro_s = 0.1\nstep_elmos = 100\nnear_elmos = 300\ngap_elmos = 50\nforce_elmos = 700\nbehind_ratio = 0.8\n\n[host]\nmicro_reach_elmos = 200\nmicro_hold_s = 1\nmicro_repeat_s = 1\nmicro_same_elmos = 20\nfight_link_elmos = 400\n{host}\n"),
    )
    .expect("the parameters");
    let loaded = runtime::load(&texts, &params);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    assert!(
        loaded.warnings.iter().all(|w| !w.contains("micro16.tacl")),
        "{:?}",
        loaded.warnings
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt
}

/// A micro form that never acts, for the tests that only read the binding's queries.
const IDLE_MICRO: &str = "rule idle16 \"orders nothing\"\n  scope    any\n  when     now() < 0\n  do       mark idle_army(my_start(self)) for bar.think_s\n  priority P3\n";

fn decision<'a>(rt_rec: &'a serde_json::Value, rule: &str) -> &'a serde_json::Value {
    rt_rec["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == rule)
        .unwrap_or_else(|| panic!("no decision of {rule}: {rt_rec}"))
}

#[test]
fn a_rule_condition_compares_a_missing_value_with_none_without_a_fault() {
    // The `none` fault: `nearest_armed` with nothing near and `fight_of` of a unit in no fight give no value;
    // `!= none` in a rule's own condition must not fault (the form would decide nothing), inside a query it reads
    // false. Unit 7 has a brute 250 elmos away, unit 8 none within 300 (and no fight).
    let text = "rule flee \"an engaged unit with an armed enemy within the near distance steps home\"\n  scope    any\n  do       step_to(unit: U, to: toward(pos(U), my_start(self), bar.step_elmos)) for U in engaged() if nearest_armed(U, bar.near_elmos, seen) != none\n  priority P1\n\n\
                rule alone \"a unit of ours in no fight goes home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(combat) if fight_of(U) = none\n  priority P2\n";
    let mut rt = runtime_micro("none", "flee, alone", text, "");
    let us = [
        own_micro(7, "armmav", (2000, 2000), (500, 500), ""),
        own_micro(8, "armmav", (4000, 3000), (500, 500), ""),
        own_micro(9, "armmav", (100, 3900), (500, 500), ""),
    ];
    let them = [
        foe_micro(50, "brute", (2250, 2000), 1000),
        foe_micro(51, "longshot", (4600, 3000), 400),
    ];
    let out = rt.think(&msg_micro("state", 1, 30, &us, &them));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let flee = decision(&out.record, "flee");
    assert_eq!(flee["outcome"], "fired", "{flee}");
    let steps = rec_orders(&out.record, "flee");
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0]["unit"], 7);
    // Unit 9 is in no fight: fight_of(9) = none holds (7 and 8 are engaged, each in a fight).
    assert_eq!(decision(&out.record, "alone")["outcome"], "fired");
    let home: Vec<i64> = rec_orders(&out.record, "alone")
        .iter()
        .map(|o| o["unit"].as_i64().unwrap())
        .collect();
    assert_eq!(home, [9]);
}

#[test]
fn a_group_steps_as_one_body_keeping_its_shape_or_on_a_line() {
    // step_group gives every member a step by the vector from the group's centre to the point (one order per
    // unit, each a front move under the usual claims, holds and repeats). each runtime's texts hold the one rule its
    // loop runs: a form no loop runs is refused.
    let text = "rule fall_back \"the engaged units step home as one body\"\n  scope    any\n  when     count(engaged()) > 0\n  do       step_group(unit: engaged(), to: toward(centre(engaged()), my_start(self), bar.step_elmos))\n  priority P1\n";
    let line_text = "rule line_up \"the engaged units step home on a line across the step\"\n  scope    any\n  when     count(engaged()) > 0\n  do       step_group(unit: engaged(), to: toward(centre(engaged()), my_start(self), bar.step_elmos), spread: bar.gap_elmos)\n  priority P1\n";
    let us = [
        own_micro(7, "armmav", (2000, 2000), (500, 500), ""),
        own_micro(8, "armmav", (2000, 2120), (500, 500), ""),
        own_micro(9, "armmav", (2120, 2000), (500, 500), ""),
    ];
    let them = [foe_micro(50, "brute", (2500, 2000), 1000)];
    let mut rt = runtime_micro("group", "fall_back", text, "");
    rt.think(&msg_micro("state", 1, 30, &us, &[]));
    let out = rt.micro_think(&msg_micro("micro", 2, 33, &us, &them));
    let steps = cmd_orders(&out.orders, "move");
    assert_eq!(steps.len(), 3, "{:?}", rt.micro_sum.decisions);
    assert!(steps.iter().all(|s| s.front));
    // The centre (2040, 2040); 100 elmos toward (500, 500) is (1970, 1970) (`toward` cuts to whole elmos): every member
    // moves by (-70, -70).
    assert_eq!(
        ask(
            &rt,
            binding::Q_CENTRE,
            &[Val::Set(std::sync::Arc::new(vec![
                Val::Ent(OWN, 7),
                Val::Ent(OWN, 8),
                Val::Ent(OWN, 9)
            ]))]
        ),
        pt(2040, 2040)
    );
    let to: Vec<(i64, Option<(i64, i64)>)> = steps.iter().map(|s| (s.unit, s.at)).collect();
    assert_eq!(
        to,
        [
            (7, Some((1930, 1930))),
            (8, Some((1930, 2050))),
            (9, Some((2050, 1930)))
        ]
    );
    // The micro line counts each member's step; the next tick repeats nothing.
    let out = rt.micro_think(&msg_micro("micro", 3, 36, &us, &them));
    assert!(out.orders.is_empty(), "{:?}", out.orders);
    let (line, _) = rt.take_micro().unwrap();
    let kinds: Vec<&str> = line["orders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o[2].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["step", "step", "step"]);
    // The last steps: 0.1 s after the step of frame 33, at its point; a unit never stepped: none.
    rt.micro_think(&msg_micro("micro", 4, 36, &us, &them));
    assert_eq!(
        ask(&rt, binding::Q_LAST_STEP_S, &[Val::Ent(OWN, 7)]),
        Val::Num(100)
    );
    assert_eq!(
        ask(&rt, binding::Q_LAST_STEP, &[Val::Ent(OWN, 8)]),
        pt(1930, 2050)
    );
    // On a line: across the step (the direction (-1, -1)/sqrt 2: across it (0.71, -0.71)), 50 apart, in the order of the
    // members' places across it: 8 (most to the left), 7, 9.
    let mut rt = runtime_micro("line", "line_up", line_text, "");
    rt.think(&msg_micro("state", 1, 30, &us, &[]));
    let out = rt.micro_think(&msg_micro("micro", 2, 33, &us, &them));
    let mut to: Vec<(i64, (i64, i64))> = cmd_orders(&out.orders, "move")
        .iter()
        .map(|s| (s.unit, s.at.unwrap()))
        .collect();
    to.sort();
    assert_eq!(
        to,
        [(7, (1970, 1970)), (8, (1935, 2005)), (9, (2005, 1935))],
        "{to:?}"
    );
    // A group of no unit of ours is refused, not a fault.
    let w = &rt.world;
    assert!(w.group_steps(&[99], (1, 1), 0).is_empty());
}

#[test]
fn the_local_force_queries_weigh_by_health_and_by_fire() {
    // within 700 elmos of (2000, 2000): our Gunslinger at half health (100 metal, 50 dps), the commander whole
    // (2700, 100 dps), a construction bot (unarmed: not counted), a tower of ours (150, 60 dps); a unit of ours 900
    // away is out. Theirs: a brute at 600 of 1000 health (200 metal, 80 dps), a longshot whole (300, 30 dps). The
    // example rule: a fight that trails the enemy near it steps home as one body.
    let behind = "rule behind_back \"a fight that trails the enemy near it steps home as one body\"\n  scope    any\n  do       step_group(unit: fight_members(F), to: toward(centre(fight_members(F)), my_start(self), bar.step_elmos))\n             for F in fights(self)\n             if force_near(centre(fight_members(F)), bar.force_elmos)\n                < enemy_force_near(centre(fight_members(F)), bar.force_elmos, seen) * bar.behind_ratio\n  priority P1\n";
    let mut rt = runtime_micro("force", "behind_back", behind, "");
    let us = [
        own_micro(7, "armmav", (2000, 2000), (250, 500), ""),
        own_micro(9, "armcom", (2300, 2000), (3700, 3700), ""),
        own_micro(10, "armck", (2000, 2300), (600, 600), ""),
        own_micro(11, "tower", (1800, 2000), (1500, 1500), ""),
        own_micro(12, "armmav", (2900, 2000), (500, 500), ""),
    ];
    let them = [
        foe_micro(50, "brute", (2400, 2000), 600),
        foe_micro(51, "longshot", (2000, 1500), 400),
    ];
    let out = rt.think(&msg_micro("state", 1, 30, &us, &them));
    // Our side is far ahead (the commander): the rule holds, without a fault.
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(decision(&out.record, "behind_back")["outcome"], "held");
    // Without the commander and the tower, the fight of 7 trails (50 against 420 within 700): it steps home as one.
    let weak = [us[0].clone(), us[2].clone()];
    let out = rt.think(&msg_micro("state", 2, 60, &weak, &them));
    let steps = cmd_orders(&out.orders, "move");
    assert_eq!(
        steps.iter().map(|s| s.unit).collect::<Vec<_>>(),
        [7],
        "{}",
        out.record["decisions"]
    );
    assert!(steps[0].front);
    rt.think(&msg_micro("state", 3, 90, &us, &them));
    let p = pt(2000, 2000);
    let r = Val::Num(700_000);
    let seen = Val::Ent(taclang::compile::TIER_KIND, 0);
    assert_eq!(
        ask(&rt, binding::Q_FORCE_NEAR, &[p.clone(), r.clone()]),
        Val::Num(2_900_000)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_FORCE_NEAR,
            &[p.clone(), r.clone(), seen.clone()]
        ),
        Val::Num(420_000)
    );
    assert_eq!(
        ask(&rt, binding::Q_FIRE_NEAR, &[p.clone(), r.clone()]),
        Val::Num(185_000)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_FIRE_NEAR,
            &[p.clone(), r.clone(), seen.clone()]
        ),
        Val::Num(78_000)
    );
    // The fire that reaches the point: of ours the Gunslinger (500 of range, at the point), the tower (300, 200 away);
    // the commander is 300 away and reaches with its 300; the unit 900 away does not. Theirs within their range plus 0:
    // the brute (200, 400 away) does not, the longshot (900, 500 away) does.
    let zero = Val::Num(0);
    assert_eq!(
        ask(&rt, binding::Q_FIRE_ON, &[p.clone(), zero.clone()]),
        Val::Num(185_000)
    );
    assert_eq!(
        ask(&rt, binding::Q_ENEMY_FIRE_ON, &[p.clone(), zero, seen]),
        Val::Num(30_000)
    );
}

#[test]
fn the_weapon_state_reads_the_micro_state_and_falls_back_without_it() {
    // the bridge's reload_s, wtarget, wtarget_set, fire_state and manual_ready; without them reload_left_s is 0
    // when loaded and one frame while reloading, firing_at none, target_set false, the fire state at will, no D-gun.
    let mut rt = runtime_micro("weapon", "idle16", IDLE_MICRO, "");
    let us = [
        own_micro(
            7,
            "armmav",
            (2000, 2000),
            (500, 500),
            r#","reloaded":false,"reload_s":0.8,"wtarget":50,"wtarget_set":true,"fire_state":1"#,
        ),
        own_micro(
            8,
            "armmav",
            (2100, 2000),
            (500, 500),
            r#","reloaded":false"#,
        ),
        own_micro(
            9,
            "armcom",
            (2200, 2000),
            (3700, 3700),
            r#","reloaded":true,"reload_s":0,"wtarget_set":false,"fire_state":2,"manual_ready":true"#,
        ),
    ];
    let them = [foe_micro(50, "brute", (2300, 2000), 1000)];
    rt.think(&msg_micro("state", 1, 30, &us, &[]));
    rt.micro_think(&msg_micro("micro", 2, 33, &us, &them));
    // A unit never stepped: none, and a million seconds since.
    assert_eq!(
        ask(&rt, binding::Q_LAST_STEP, &[Val::Ent(OWN, 8)]),
        Val::None
    );
    assert_eq!(
        ask(&rt, binding::Q_LAST_STEP_S, &[Val::Ent(OWN, 8)]),
        Val::Num(1_000_000_000)
    );
    let u = |id| [Val::Ent(OWN, id)];
    assert_eq!(ask(&rt, binding::Q_RELOAD_LEFT, &u(7)), Val::Num(800));
    assert_eq!(ask(&rt, binding::Q_RELOAD_LEFT, &u(8)), Val::Num(33));
    assert_eq!(ask(&rt, binding::Q_RELOAD_LEFT, &u(9)), Val::Num(0));
    assert_eq!(
        ask(&rt, binding::Q_FIRING_AT, &u(7)),
        Val::Ent(binding::ENEMY, 50)
    );
    assert_eq!(ask(&rt, binding::Q_FIRING_AT, &u(8)), Val::None);
    assert_eq!(ask(&rt, binding::Q_TARGET_SET, &u(7)), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_TARGET_SET, &u(8)), Val::Bool(false));
    let e = Enums::new(&rt.program.enums).unwrap();
    assert_eq!(ask(&rt, binding::Q_FIRE_STATE_OF, &u(7)), e.fire[1]);
    assert_eq!(ask(&rt, binding::Q_FIRE_STATE_OF, &u(8)), e.fire[2]);
    assert_eq!(ask(&rt, binding::Q_DGUN_READY, &u(9)), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_DGUN_READY, &u(7)), Val::Bool(false));
    // A full state carries no weapon state: the last micro state's stands.
    rt.think(&msg_micro(
        "state",
        3,
        60,
        &us.iter()
            .map(|s| {
                s.replace(
                    r#","reload_s":0.8,"wtarget":50,"wtarget_set":true,"fire_state":1"#,
                    "",
                )
            })
            .collect::<Vec<_>>(),
        &them,
    ));
    assert_eq!(ask(&rt, binding::Q_RELOAD_LEFT, &u(7)), Val::Num(800));
    // The definition's reload time.
    let t = ask(&rt, binding::Q_TYPE_OF, &u(7));
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &e,
    };
    assert_eq!(
        ctx.field(&t, binding::F_RELOAD_TIME).unwrap(),
        Val::Num(1500)
    );
    // The host finds the binding's enum values by their names.
    assert_eq!(e.tasks["none"], task(&rt, "none"));
    assert!(
        e.fire
            .iter()
            .all(|f| matches!(f, Val::Ent(_, i) if *i >= 18)),
        "{:?}",
        e.fire
    );
}

#[test]
fn the_builders_an_armed_enemy_reaches_are_engaged_builders_and_their_micro_runs() {
    // a construction bot 350 elmos from a brute (range 200 + the reach 200) is engaged; one 500 away is not. A
    // micro rule flees with it at the micro tick.
    let text = "rule builder_flee \"a builder an armed enemy reaches steps home\"\n  scope    any\n  do       step_to(unit: B, to: toward(pos(B), my_start(self), bar.step_elmos)) for B in engaged_builders()\n  priority P1\n";
    let mut rt = runtime_micro("builders", "builder_flee", text, "");
    let us = [
        own_micro(10, "armck", (2000, 2000), (600, 600), ""),
        own_micro(11, "armck", (3000, 2000), (600, 600), ""),
    ];
    rt.think(&msg_micro("state", 1, 30, &us, &[]));
    let them = [
        foe_micro(50, "brute", (2350, 2000), 1000),
        foe_micro(51, "brute", (3500, 2000), 1000),
    ];
    let out = rt.micro_think(&msg_micro("micro", 2, 33, &us, &them));
    assert_eq!(
        ask(&rt, binding::Q_ENGAGED_BUILDERS, &[]),
        Val::Set(std::sync::Arc::new(vec![Val::Ent(OWN, 10)]))
    );
    let steps = cmd_orders(&out.orders, "move");
    assert_eq!(
        steps.iter().map(|s| s.unit).collect::<Vec<_>>(),
        [10],
        "{:?}",
        rt.micro_sum.decisions
    );
    // engaged() stays the fighters'.
    assert_eq!(
        ask(&rt, binding::Q_ENGAGED, &[]),
        Val::Set(std::sync::Arc::new(Vec::new()))
    );
}

#[test]
fn aside_steps_across_the_line_and_side_from_tells_the_side() {
    let rt = runtime_micro("aside", "idle16", IDLE_MICRO, "");
    // From a threat at (1000, 2000) through our unit at (2000, 2000), looking east: its right is south (+z).
    let (a, b) = (pt(2000, 2000), pt(1000, 2000));
    let d = Val::Num(100_000);
    assert_eq!(
        ask(
            &rt,
            binding::Q_ASIDE,
            &[a.clone(), b.clone(), d.clone(), Val::Num(1000)]
        ),
        pt(2000, 2100)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ASIDE,
            &[a.clone(), b.clone(), d, Val::Num(-1000)]
        ),
        pt(2000, 1900)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_SIDE_FROM,
            &[a.clone(), b.clone(), pt(2500, 2600)]
        ),
        Val::Num(1000)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_SIDE_FROM,
            &[a.clone(), b.clone(), pt(2500, 1400)]
        ),
        Val::Num(-1000)
    );
    assert_eq!(
        ask(&rt, binding::Q_SIDE_FROM, &[a, b, pt(3000, 2000)]),
        Val::Num(0)
    );
}

#[test]
fn the_dgun_and_the_fire_state_go_out_as_orders_of_their_own() {
    // The D-gun at the nearest armed enemy while it is loaded (at the queue's front: it claims and holds the commander
    // like a step); hold fire for the Gunslinger, which claims only its fire state (a step goes out in the same tick)
    // and is sent once while it stands.
    let text = "rule dgun \"the commander fires its D-gun at the nearest armed enemy while it is loaded\"\n  scope    any\n  do       manual_fire(unit: C, target: nearest_armed(C, bar.near_elmos, seen)) for C in own(commander) if dgun_ready(C) and nearest_armed(C, bar.near_elmos, seen) != none\n  priority P1\n\n\
                rule hold \"an engaged Gunslinger holds its fire\"\n  scope    any\n  do       fire_state(unit: U, mode: weapons_hold) for U in engaged() if unit_is(U, gunslinger) and fire_state_of(U) != weapons_hold\n  priority P1\n\n\
                rule back \"an engaged Gunslinger steps home\"\n  scope    any\n  do       step_to(unit: U, to: toward(pos(U), my_start(self), bar.step_elmos)) for U in engaged() if unit_is(U, gunslinger)\n  priority P1\n";
    let mut rt = runtime_micro("dgun", "dgun, hold, back", text, "");
    let us = [
        own_micro(7, "armmav", (2000, 2000), (500, 500), r#","fire_state":2"#),
        own_micro(
            9,
            "armcom",
            (3000, 2000),
            (3700, 3700),
            r#","manual_ready":true"#,
        ),
    ];
    let them = [
        foe_micro(50, "brute", (2300, 2000), 1000),
        foe_micro(51, "brute", (3200, 2000), 1000),
    ];
    rt.think(&msg_micro("state", 1, 30, &us, &[]));
    let out = rt.micro_think(&msg_micro("micro", 2, 33, &us, &them));
    assert_eq!(rt.faults, 0, "{:?}", rt.micro_sum.decisions);
    let dgun = cmd_orders(&out.orders, "manual_fire");
    assert_eq!((dgun.len(), dgun[0].unit, dgun[0].target), (1, 9, Some(51)));
    let hold = cmd_orders(&out.orders, "fire_state");
    assert_eq!((hold.len(), hold[0].unit, hold[0].state), (1, 7, Some(0)));
    assert_eq!(hold[0].to_json()["state"], 0);
    assert_eq!(cmd_orders(&out.orders, "move").len(), 1, "{:?}", out.orders);
    assert!(
        rt.micro_hold.contains_key(&9),
        "the D-gun holds the commander"
    );
    // The next tick: the fire state stands (sent once), the D-gun is not given again within the repeat time.
    let out = rt.micro_think(&msg_micro("micro", 3, 36, &us, &them));
    assert!(
        cmd_orders(&out.orders, "fire_state").is_empty(),
        "{:?}",
        out.orders
    );
    assert!(
        cmd_orders(&out.orders, "manual_fire").is_empty(),
        "{:?}",
        out.orders
    );
    // The trace's micro line names them by their commands, not as steps.
    let (line, _) = rt.take_micro().unwrap();
    let kinds: Vec<&str> = line["orders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o[2].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"manual_fire") && kinds.contains(&"fire_state") && kinds.contains(&"step"),
        "{kinds:?}"
    );
}

// ---------------------------------------------------------------- reclaim, production, unit states

/// The definitions of the factory and builder tests, the tests' own numbers: the commander, a construction bot, a
/// Lazarus (`armrectr`, a builder that resurrects), the bot lab (makes construction bots and Pawns), a Pawn, the
/// enemy's brute (200 metal, 1000 health) and longshot (300 metal, 400 health).
const DEFS_BUILD: &str = r#"[{"name":"armcom","commander":true,"builder":true,"speed":37,"weapons":1,"ground_weapons":1,"ground_range":300,"metal":2700,"max_hp":3700,"build_speed":300,"build_distance":145,"build_options":["armlab"]},
{"name":"armck","builder":true,"speed":40,"metal":110,"max_hp":600,"build_speed":80,"build_distance":130},
{"name":"armrectr","builder":true,"speed":50,"metal":130,"max_hp":300,"build_speed":100,"build_distance":120},
{"name":"armlab","factory":true,"builder":true,"metal":500,"max_hp":2000,"build_speed":150,"build_options":["armck","armpw"]},
{"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"ground_range":180,"metal":54,"max_hp":300},
{"name":"brute","speed":40,"weapons":1,"ground_weapons":1,"ground_range":200,"dps":80,"metal":200,"max_hp":1000},
{"name":"longshot","speed":80,"weapons":1,"ground_weapons":1,"ground_range":900,"dps":30,"metal":300,"max_hp":400}]"#;

/// One of our units: finished (`build` 1) or not, its queue and pending orders, the unit it builds, more fields (`extra`,
/// starting with a comma).
fn own_build(id: i64, def: &str, at: (i64, i64), q: (i64, i64), extra: &str) -> String {
    format!(
        r#"{{"id":{id},"def":"{def}","x":{},"z":{},"hp":100,"max_hp":200,"build":1,"queue":{},"pending":{},"idle":{},"building":-1{extra}}}"#,
        at.0,
        at.1,
        q.0,
        q.1,
        q.0 == 0
    )
}

/// A full state with our units, the enemies, more top-level fields (`extra`, starting with a comma).
fn state_build(seq: i64, units: &[String], enemies: &[String], extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[{}],"defs":{},"events":[]{extra}}}"#,
        seq * 30,
        units.join(","),
        enemies.join(","),
        DEFS_BUILD.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// The test's forms with no loop (every form every think), the parameters `params`; our start at (500, 500).
fn runtime_build(tag: &str, text: &str, params: &str) -> Runtime {
    let texts = std::env::temp_dir().join(format!("taclang_bar_h17_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    std::fs::write(texts.join("h17.tacl"), text).expect("the text");
    let p = texts.join("params.toml");
    std::fs::write(&p, params).expect("the parameters");
    let loaded = runtime::load(&texts, &p);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let loaded = loaded.unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert!(
        loaded.program.not_executable.is_empty(),
        "{:?}",
        loaded.program.not_executable
    );
    assert!(
        loaded.warnings.iter().all(|w| !w.contains("h17.tacl")),
        "{:?}",
        loaded.warnings
    );
    let mut rt = Runtime::new(loaded).expect("a runtime");
    rt.world.start = (500, 500);
    rt.world.map = (6000, 4000);
    rt
}

const FEATURES_BUILD: &str = r#","features":[{"id":5,"def":"armpw_dead","x":1000,"z":1000,"metal":30,"energy":0,"rez":"armpw"},{"id":6,"def":"rock","x":1100,"z":1000,"metal":12.5,"energy":0},{"id":7,"def":"armck_dead","x":3000,"z":3000,"metal":60,"energy":5,"rez":"armck"}]"#;

#[test]
fn features_are_read_and_reclaimed_or_resurrected_by_target_or_area() {
    // The features of the state's list; a reclaim of the richest one near, an area reclaim, a resurrection; reclaim of
    // an enemy unit and of one of ours; the jobs' feature places; a list replaces the last.
    let text = "rule eat \"a construction bot reclaims the richest feature near it\"\n  scope    any\n  do       reclaim(unit: B, target: argmax over G in features_near(pos(B), bar.near_elmos) of feature_metal(G))\n             for B in own_kind(armada_construction_bot) if B.idle and count(features_near(pos(B), bar.near_elmos)) > 0\n  priority P2\n\n\
                rule field \"the commander reclaims a field of wrecks worth the set metal\"\n  scope    any\n  do       reclaim(unit: C, at: pos(C), radius: bar.near_elmos)\n             for C in own(commander) if feature_metal_near(pos(C), bar.near_elmos) >= bar.field_metal\n  priority P2\n\n\
                query rez_near(L: own_unit): set(feature) = {G in features_near(pos(L), bar.near_elmos) : feature_type(G) != none}\n\n\
                rule raise \"the Lazarus resurrects a wreck that makes a unit\"\n  scope    any\n  do       resurrect(unit: L, target: first(rez_near(L))) for L in own_kind(lazarus) if count(rez_near(L)) > 0\n  priority P2\n";
    let params = "[bar]\nnear_elmos = 300\nfield_metal = 40\n\n[host]\nfeatures_every = 10\nfeatures_min_metal = 5\n";
    let mut rt = runtime_build("features", text, params);
    assert_eq!(rt.features, Some((10, 5.0)));
    let us = [
        own_build(9, "armcom", (1050, 1100), (0, 0), ""),
        own_build(10, "armck", (1100, 900), (0, 0), ""),
        own_build(11, "armrectr", (2900, 3000), (0, 0), ""),
    ];
    let out = rt.think(&state_build(1, &us, &[], FEATURES_BUILD));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let by = |rule: &str| rec_orders(&out.record, rule);
    let eat = by("eat");
    assert_eq!(eat.len(), 1, "{}", out.record["decisions"]);
    assert_eq!(
        (eat[0]["cmd"].as_str(), eat[0]["feature"].as_i64()),
        (Some("reclaim"), Some(5))
    );
    let field = by("field");
    assert_eq!(field.len(), 1, "{}", out.record["decisions"]);
    assert_eq!(
        (
            field[0]["x"].as_i64(),
            field[0]["z"].as_i64(),
            field[0]["radius"].as_i64()
        ),
        (Some(1050), Some(1100), Some(300))
    );
    let raise = by("raise");
    assert_eq!(raise.len(), 1);
    assert_eq!(
        (raise[0]["cmd"].as_str(), raise[0]["feature"].as_i64()),
        (Some("resurrect"), Some(7))
    );
    // The queries.
    let f = |id| Val::Ent(binding::FEATURE, id);
    assert_eq!(ask(&rt, binding::Q_FEATURE_POS, &[f(7)]), pt(3000, 3000));
    assert_eq!(
        ask(&rt, binding::Q_FEATURE_METAL, &[f(6)]),
        Val::Num(12_500)
    );
    assert_eq!(ask(&rt, binding::Q_FEATURE_ENERGY, &[f(7)]), Val::Num(5000));
    let armck = rt.world.type_of_name("armck").unwrap() as i64;
    assert_eq!(
        ask(&rt, binding::Q_FEATURE_TYPE, &[f(7)]),
        Val::Ent(TYPE, armck)
    );
    assert_eq!(ask(&rt, binding::Q_FEATURE_TYPE, &[f(6)]), Val::None);
    assert_eq!(
        ask(
            &rt,
            binding::Q_FEATURE_METAL_NEAR,
            &[pt(1050, 1000), Val::Num(100_000)]
        ),
        Val::Num(42_500)
    );
    // The host's queue: a reclaim of a feature lies at the feature.
    assert_eq!(
        ask(&rt, binding::Q_QUEUE_END, &[Val::Ent(OWN, 10)]),
        pt(1000, 1000)
    );
    // The bridge's jobs name a feature target by its own id: its place where the job has none.
    let job = r#","jobs":[{"cmd":"reclaim","target":32007,"feature":7}]"#;
    let busy = [own_build(10, "armck", (1100, 900), (1, 0), job)];
    rt.think(&state_build(2, &busy, &[], ""));
    assert_eq!(
        ask(&rt, binding::Q_QUEUE_END, &[Val::Ent(OWN, 10)]),
        pt(3000, 3000)
    );
    assert_eq!(
        ask(&rt, binding::Q_CURRENT_COMMAND, &[Val::Ent(OWN, 10)]),
        task(&rt, "reclaim")
    );
    // A state without a list keeps the last one; a list replaces it.
    assert_eq!(rt.world.features.len(), 3);
    rt.think(&state_build(3, &us, &[], r#","features":[]"#));
    assert!(rt.world.features.is_empty());
}

#[test]
fn a_reclaim_of_a_unit_and_a_repair_of_a_finished_one() {
    // `reclaim` an enemy or one of ours; `repair` sends a repair whatever the target's state, where `assist` guards a
    // finished unit.
    let text = "rule eat_raider \"a construction bot reclaims the nearest enemy\"\n  scope    any\n  do       reclaim(unit: B, enemy: nearest_armed(B, bar.near_elmos, seen)) for B in own_kind(armada_construction_bot)\n             if nearest_armed(B, bar.near_elmos, seen) != none\n  priority P2\n\n\
                rule fix \"the Lazarus repairs the hurt commander\"\n  scope    any\n  do       repair(unit: L, target: first(own(commander))) for L in own_kind(lazarus) if hp_share(first(own(commander))) < 1\n  priority P2\n\n\
                rule guard \"the commander guards the Lazarus\"\n  scope    any\n  do       assist(unit: C, target: first(own_kind(lazarus))) for C in own(commander)\n  priority P2\n\n\
                rule scrap \"the commander reclaims the construction bot\"\n  scope    any\n  do       reclaim(unit: C, ours: first(own_kind(armada_construction_bot)), queue: 1) for C in own(commander)\n  priority P3\n";
    let mut rt = runtime_build("repair", text, "[bar]\nnear_elmos = 300\n");
    let us = [
        own_build(9, "armcom", (1000, 1000), (0, 0), ""),
        own_build(10, "armck", (2000, 2000), (0, 0), ""),
        own_build(11, "armrectr", (1100, 1000), (0, 0), ""),
    ];
    let them = [foe_micro(50, "brute", (2100, 2000), 1000)];
    let out = rt.think(&state_build(1, &us, &them, ""));
    let one = |rule: &str| {
        let v = rec_orders(&out.record, rule);
        assert_eq!(v.len(), 1, "{rule}: {}", out.record["decisions"]);
        (
            v[0]["cmd"].as_str().unwrap().to_string(),
            v[0]["target"].as_i64(),
        )
    };
    assert_eq!(one("eat_raider"), ("reclaim".into(), Some(50)));
    assert_eq!(one("fix"), ("repair".into(), Some(9)));
    // The commander: `guard` came first (P2) and claims it; the P3 reclaim is refused for the claim.
    assert_eq!(one("guard"), ("guard".into(), Some(11)));
    assert_eq!(decision(&out.record, "scrap")["outcome"], "refused");
}

#[test]
fn the_enemy_centre_and_spread_weigh_by_metal_and_health() {
    // the brute (200 metal, at 600 of 1000 health: 120) at (2000, 2000), the longshot whole (300) at (2500, 2000):
    // the centre at 2000 + 500 * 300 / 420 = 2357; the spread sqrt((357^2 * 120 + 143^2 * 300) / 420) = 226.
    let mut rt = runtime_build("centre", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let them = [
        foe_micro(50, "brute", (2000, 2000), 600),
        foe_micro(51, "longshot", (2500, 2000), 400),
        foe_micro(52, "longshot", (5000, 2000), 400),
    ];
    let _ = rt.think(&state_build(
        1,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &them,
        "",
    ));
    let seen = Val::Ent(taclang::compile::TIER_KIND, 0);
    let a = [pt(2200, 2000), Val::Num(700_000), seen.clone()];
    assert_eq!(ask(&rt, binding::Q_ENEMY_CENTRE, &a), pt(2357, 2000));
    let s = ask(&rt, binding::Q_ENEMY_SPREAD, &a).num().unwrap();
    assert!((225_000..=227_000).contains(&s), "{s}");
    // None near: none and 0.
    let far = [pt(100, 3900), Val::Num(100_000), seen];
    assert_eq!(ask(&rt, binding::Q_ENEMY_CENTRE, &far), Val::None);
    assert_eq!(ask(&rt, binding::Q_ENEMY_SPREAD, &far), Val::Num(0));
}

#[test]
fn a_factory_makes_a_batch_in_one_order() {
    // `batch` on a factory's build is the protocol's `count`; 1 sends none; on a builder it means nothing.
    let text = "rule five \"the lab makes five Pawns\"\n  scope    any\n  do       build(unit: F, type: option_of(F, pawn), at: pos(F), batch: bar.five) for F in own(factory) if F.idle\n  priority P2\n";
    let mut rt = runtime_build("batch", text, "[bar]\nfive = 5\n");
    let out = rt.think(&state_build(
        1,
        &[own_build(1, "armlab", (3000, 500), (0, 0), "")],
        &[],
        "",
    ));
    let o = cmd_orders(&out.orders, "build");
    assert_eq!(o.len(), 1);
    assert_eq!(
        (o[0].count, o[0].remove, o[0].queue),
        (Some(5), false, false)
    );
    assert_eq!(o[0].to_json()["count"], 5);
}

/// The production queue tests' text: `main` keeps two Pawns queued at P2 (and a third with `bar.more`), `cons` one
/// construction bot at P3 while `bar.cons` is on, `stopper` (P1) clears the lab while `bar.halt` is on.
const PRODUCTION_BUILD: &str = "rule main \"the lab keeps two Pawns queued\"\n  scope    any\n  do       queue add pawn bar.two at F for F in own(factory)\n  priority P2\n\n\
                            rule cons \"the lab keeps a construction bot queued\"\n  scope    any\n  do       queue add construction_bot 1 at F for F in own(factory) if bar.cons > 0\n  priority P3\n\n\
                            rule stopper \"the lab stops making the others' units\"\n  scope    any\n  do       queue clear at F for F in own(factory) if bar.halt > 0\n  priority P1\n\n\
                            rule plain \"a plain production order to the lab\"\n  scope    any\n  do       build(unit: F, type: option_of(F, pawn), at: pos(F)) for F in own(factory) if bar.plain > 0\n  priority P4\n";

fn lab_build(q: (i64, i64), production: &str, building: i64) -> String {
    let p = if production.is_empty() {
        String::new()
    } else {
        format!(r#","production":{production}"#)
    };
    own_build(1, "armlab", (3000, 500), q, &p)
        .replace(r#""building":-1"#, &format!(r#""building":{building}"#))
}

#[test]
fn queue_entries_feed_a_factory_and_lapse() {
    // The entries merged by priority (main's Pawns at P2 before cons's construction bot at P3), fed (feed
    // 2: the two Pawns), told as the difference to the engine's production; a factory with orders on their way waits; the
    // engine's extra units are removed, never the one in production; a plain order to the lab is refused; a clear by a
    // higher form pauses the others; when no form asks any more, the lab is told to make nothing more and leaves.
    let params = "[bar]\ntwo = 2\ncons = 1\nhalt = 0\nplain = 1\n\n[host]\nproduction_feed = 2\n";
    let mut rt = runtime_build("prod", PRODUCTION_BUILD, params);
    let out = rt.think(&state_build(1, &[lab_build((0, 0), "", -1)], &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let builds = cmd_orders(&out.orders, "build");
    assert_eq!(builds.len(), 1, "{:?}", out.orders);
    assert_eq!(
        (builds[0].def.as_deref(), builds[0].count, builds[0].remove),
        (Some("armpw"), Some(2), false)
    );
    assert_eq!(decision(&out.record, "main")["outcome"], "fired");
    assert_eq!(decision(&out.record, "cons")["reason"], "queue entries");
    assert!(
        decision(&out.record, "plain")["outcome"] == "refused",
        "{}",
        out.record["decisions"]
    );
    let p = &out.record["production"][0];
    assert_eq!(p["fed"], serde_json::json!(["armpw", "armpw"]));
    assert_eq!(p["entries"].as_array().unwrap().len(), 2);
    // The order on its way: the lab waits.
    let out = rt.think(&state_build(2, &[lab_build((2, 2), "", -1)], &[], ""));
    assert!(cmd_orders(&out.orders, "build").is_empty());
    assert_eq!(out.record["production"][0]["waits"], "orders on their way");
    // The engine holds the two Pawns: nothing to tell.
    let out = rt.think(&state_build(
        3,
        &[lab_build((2, 0), r#"[{"def":"armpw","n":2}]"#, -1)],
        &[],
        "",
    ));
    assert!(out.orders.is_empty(), "{:?}", out.orders);
    assert_eq!(
        ask(
            &rt,
            binding::Q_QUEUED,
            &[
                Val::Ent(TYPE, rt.world.type_of_name("armpw").unwrap() as i64),
                Val::Ent(OWN, 1)
            ]
        ),
        Val::Num(2000)
    );
    // A construction bot the engine also holds (a player's, say) and a third Pawn: both taken out.
    let out = rt.think(&state_build(
        4,
        &[lab_build(
            (4, 0),
            r#"[{"def":"armpw","n":3},{"def":"armck","n":1}]"#,
            -1,
        )],
        &[],
        "",
    ));
    let mut rm: Vec<(Option<&str>, Option<i64>, bool)> = cmd_orders(&out.orders, "build")
        .iter()
        .map(|o| (o.def.as_deref(), o.count, o.remove))
        .collect();
    rm.sort();
    assert_eq!(
        rm,
        [(Some("armck"), None, true), (Some("armpw"), None, true)]
    );
    // The stopper clears: the P2 and P3 entries pause; the lab keeps only the Pawn it is making (unit 77).
    let mut rt2 = runtime_build(
        "prod2",
        PRODUCTION_BUILD,
        &params.replace("halt = 0", "halt = 1"),
    );
    let pawn = r#"{"id":77,"def":"armpw","x":3000,"z":520,"hp":10,"max_hp":300,"build":0.3,"queue":0,"pending":0,"idle":true,"building":-1}"#;
    let out = rt2.think(&state_build(
        1,
        &[
            lab_build((2, 0), r#"[{"def":"armpw","n":2}]"#, 77),
            pawn.to_string(),
        ],
        &[],
        "",
    ));
    let rm: Vec<(Option<&str>, Option<i64>, bool)> = cmd_orders(&out.orders, "build")
        .iter()
        .map(|o| (o.def.as_deref(), o.count, o.remove))
        .collect();
    assert_eq!(
        rm,
        [(Some("armpw"), None, true)],
        "{:?}",
        out.record["production"]
    );
    // A state without a production list: only the fed units beyond the queue are added.
    let mut rt3 = runtime_build(
        "prod3",
        PRODUCTION_BUILD,
        &params.replace("plain = 1", "plain = 0"),
    );
    let out = rt3.think(&state_build(
        1,
        &[own_build(1, "armlab", (3000, 500), (1, 0), "")],
        &[],
        "",
    ));
    let b = cmd_orders(&out.orders, "build");
    assert_eq!(b.len(), 1);
    assert_eq!((b[0].def.as_deref(), b[0].count), (Some("armpw"), None));
}

/// A form that orders nothing (no factory in the test's states).
const NOTHING_BUILD: &str = "rule nothing \"orders nothing\"\n  scope    any\n  do       stop(unit: F) for F in own(factory)\n  priority P4\n";

#[test]
fn entries_of_a_form_that_stops_asking_lapse() {
    // `cons` keeps a construction bot queued while the team has none: once one stands, its form (evaluated) no longer
    // asks, the entry lapses, the lab is told to make nothing more (the engine's construction bot taken out) and leaves
    // the queue; afterwards nothing runs for it.
    let text = "rule cons \"while the team has no construction bot, the lab keeps one queued\"\n  scope    any\n  do       queue add construction_bot 1 at F for F in own(factory) if count(own_kind(armada_construction_bot)) = 0\n  priority P3\n";
    let mut rt = runtime_build("lapse", text, "[bar]\nthink_s = 1\n");
    let out = rt.think(&state_build(1, &[lab_build((0, 0), "", -1)], &[], ""));
    let b = cmd_orders(&out.orders, "build");
    assert_eq!(
        (b.len(), b[0].def.as_deref(), b[0].remove),
        (1, Some("armck"), false)
    );
    let ck = own_build(10, "armck", (2000, 2000), (0, 0), "");
    let out = rt.think(&state_build(
        2,
        &[
            lab_build((1, 0), r#"[{"def":"armck","n":1}]"#, -1),
            ck.clone(),
        ],
        &[],
        "",
    ));
    let b = cmd_orders(&out.orders, "build");
    assert_eq!(
        (b.len(), b[0].def.as_deref(), b[0].remove),
        (1, Some("armck"), true)
    );
    assert_eq!(out.record["production"][0]["ends"], true);
    assert!(rt.production.is_empty());
    let out = rt.think(&state_build(3, &[lab_build((0, 0), "", -1), ck], &[], ""));
    assert!(out.orders.is_empty() && out.record.get("production").is_none());
}
#[test]
fn unit_states_are_set_read_and_not_set_again() {
    // Move state, on/off, repeat, builder priority: orders that change no queue, each claims only its state; a state
    // the bridge reports already is not set again; the reads.
    let text = "rule hold \"the construction bots hold position, low priority\"\n  scope    any\n  do       move_state(unit: B, hold_position: 1) for B in own_kind(armada_construction_bot);\n           build_priority(unit: B, high: 0) for B in own_kind(armada_construction_bot)\n  priority P2\n\n\
                rule lab \"the lab repeats and is switched off\"\n  scope    any\n  do       repeat(unit: F) for F in own(factory);\n           on_off(unit: F, active: 0) for F in own(factory)\n  priority P2\n\n\
                rule walk \"the construction bots walk home\"\n  scope    any\n  do       move_to(unit: B, to: my_start(self)) for B in own_kind(armada_construction_bot)\n  priority P3\n";
    let mut rt = runtime_build("states", text, "[bar]\nthink_s = 1\n");
    let us = [
        own_build(1, "armlab", (3000, 500), (0, 0), ""),
        own_build(10, "armck", (2000, 2000), (0, 0), ""),
    ];
    let out = rt.think(&state_build(1, &us, &[], ""));
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert!(st.contains(&(10, "move_state", Some(0))), "{st:?}");
    assert!(st.contains(&(10, "priority", Some(0))), "{st:?}");
    assert!(st.contains(&(1, "repeat", Some(1))), "{st:?}");
    assert!(st.contains(&(1, "on_off", Some(0))), "{st:?}");
    // The states claim no unit: the P3 move goes out too.
    assert!(st.contains(&(10, "move", None)), "{st:?}");
    // The bridge reports them: not set again; the reads.
    let rep = [
        own_build(
            1,
            "armlab",
            (3000, 500),
            (0, 0),
            r#","states":{"on":0,"repeat":1}"#,
        ),
        own_build(
            10,
            "armck",
            (2000, 2000),
            (1, 0),
            r#","states":{"move":0,"on":1,"repeat":0,"priority":0}"#,
        ),
    ];
    let out = rt.think(&state_build(2, &rep, &[], ""));
    let st: Vec<&str> = out.orders.iter().map(|o| o.cmd).collect();
    assert_eq!(st, ["move"], "{}", out.record["decisions"]);
    assert_eq!(decision(&out.record, "lab")["outcome"], "fired");
    let b = [Val::Ent(OWN, 10)];
    let f = [Val::Ent(OWN, 1)];
    assert_eq!(ask(&rt, binding::Q_HOLDS_POSITION, &b), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_ROAMS, &b), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_HIGH_PRIORITY, &b), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_IS_ON, &f), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_REPEATS, &f), Val::Bool(true));
    // A later state without `states` keeps them.
    rt.think(&state_build(3, &us, &[], ""));
    assert_eq!(ask(&rt, binding::Q_REPEATS, &f), Val::Bool(true));
    // The protocol: a state order carries `state`.
    let j = out.orders[0].to_json();
    assert!(j.get("state").is_none());
}

#[test]
fn a_text_declares_its_own_enum_for_class_codes() {
    // Only 0 and 1 are literals; a text names its classes with an enum of its own, declared in its own binding block,
    // and a query returns one.
    let text = "binding bar {\n  enum m3_class { m3_none, m3_back, m3_in };\n}\n\n\
                query m3_cls(U: own_unit): m3_class =\n    m3_back if hp_share(U) < bar.low;\n    m3_in   otherwise\n\n\
                rule back \"a hurt unit steps home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(constructor) if m3_cls(U) = m3_back\n  priority P2\n\n\
                rule forth \"a whole unit goes out\"\n  scope    any\n  do       move_to(unit: U, to: toward(pos(U), my_start(self), bar.out_elmos)) for U in own(constructor) if m3_cls(U) != m3_back and m3_cls(U) != m3_none\n  priority P2\n";
    let mut rt = runtime_build("enum", text, "[bar]\nlow = 0.6\nout_elmos = 100\n");
    let us = [
        own_build(10, "armck", (2000, 2000), (0, 0), ""),
        own_build(11, "armck", (3000, 2000), (0, 0), "").replace(r#""hp":100"#, r#""hp":190"#),
    ];
    let out = rt.think(&state_build(1, &us, &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let back: Vec<i64> = rec_orders(&out.record, "back")
        .iter()
        .map(|o| o["unit"].as_i64().unwrap())
        .collect();
    let forth: Vec<i64> = rec_orders(&out.record, "forth")
        .iter()
        .map(|o| o["unit"].as_i64().unwrap())
        .collect();
    assert_eq!((back, forth), (vec![10], vec![11]));
    // The binding's own enum values still answer: the host finds them by name.
    assert!(Enums::new(&rt.program.enums).is_ok());
}

#[test]
fn the_new_protocol_fields_are_read() {
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"units":[{"id":1,"def":"armlab","production":[{"def":"armpw","n":3},{"def":"armck","n":1}],"states":{"move":2,"on":true,"repeat":0},"jobs":[{"cmd":"reclaim","target":32005,"feature":5,"x":1,"z":2}]}],"features":[{"id":5,"def":"d","x":1,"z":2,"metal":3,"energy":4,"rez":""}]}"#;
    let Msg::State(st) = protocol::parse(line).unwrap() else {
        panic!("a state")
    };
    let u = &st.units[0];
    assert_eq!(
        u.production,
        Some(vec![("armpw".into(), 3), ("armck".into(), 1)])
    );
    let s = u.states.unwrap();
    assert_eq!(
        (s.move_state, s.on, s.repeat, s.priority),
        (Some(2), Some(true), Some(false), None)
    );
    assert_eq!(u.jobs.as_ref().unwrap()[0].feature, Some(5));
    let f = &st.features.as_ref().unwrap()[0];
    assert_eq!(
        (f.id, f.metal, f.energy, f.rez.as_deref()),
        (5, 3.0, 4.0, None)
    );
    // A state without a list carries none (not an empty one).
    let Msg::State(st) = protocol::parse(r#"{"v":1,"type":"state","seq":2,"frame":60}"#).unwrap()
    else {
        panic!("a state")
    };
    assert!(st.features.is_none());
    // The config asks for the features only where given.
    let c: serde_json::Value =
        serde_json::from_str(&config_of("features", Some((10, 5.0)), &[])).unwrap();
    assert_eq!(
        (
            c["features_every"].as_i64(),
            c["features_min_metal"].as_f64()
        ),
        (Some(10), Some(5.0))
    );
    let c: serde_json::Value = serde_json::from_str(&config_of("features", None, &[])).unwrap();
    assert!(c.get("features_every").is_none());
}

// ---------------------------------------------------------------- draws, clusters, threat

/// The definitions of the strength and threat tests, the tests' own numbers: the commander (dps 100, 3700 health:
/// strength 608.28), a Pawn (dps 20, 300 health: 77.46), the enemy's brute (dps 80, 1000 health, range 200: 282.84),
/// longshot (dps 30, 400 health, range 900: 109.54) and flak (a tower whose weapon hits aircraft only, air range 600:
/// 189.74).
const DEFS_DRAW: &str = r#"[{"name":"armcom","commander":true,"builder":true,"speed":37,"weapons":1,"ground_weapons":1,"ground_range":300,"dps":100,"metal":2700,"max_hp":3700,"build_speed":300,"build_distance":145},
{"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"ground_range":180,"dps":20,"metal":54,"max_hp":300},
{"name":"brute","speed":40,"weapons":1,"ground_weapons":1,"ground_range":200,"dps":80,"metal":200,"max_hp":1000},
{"name":"longshot","speed":80,"weapons":1,"ground_weapons":1,"ground_range":900,"dps":30,"metal":300,"max_hp":400},
{"name":"flak","speed":0,"weapons":1,"ground_weapons":0,"air_range":600,"dps":40,"metal":150,"max_hp":900}]"#;

fn state_draw(seq: i64, units: &[String], enemies: &[String], extra: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[{}],"defs":{},"events":[]{extra}}}"#,
        seq * 30,
        units.join(","),
        enemies.join(","),
        DEFS_DRAW.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// A text query's value over a runtime's world (`seed` and `team` as the world has them).
fn query_draw(rt: &Runtime, name: &str, args: &[Val]) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let ctx = Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    rt.program.defines[name]
        .call(&ctx, args)
        .unwrap_or_else(|f| panic!("{name}: {f:?}"))
}

const DRAWS: &str = "query once_match: 1 = draw uniform(bar.lo, bar.hi) once per match\n\
                       query once_unit(U: own_unit): 1 = draw uniform(bar.lo, bar.hi) once per U\n\
                       query fresh: 1 = draw uniform(bar.lo, bar.hi)\n\
                       query hit(P: point): bool = draw chance(bar.p) once per P\n\
                       query pick(K: point): point = draw S in metal_spots() by spot_worth(S) once per K\n\
                       query pick_free(K: point): point = draw S in metal_spots() : spot_free(S) once per K\n\
                       query pick_none(K: point): point = draw S in metal_spots() : spot_worth(S) > bar.hi once per K\n\
                       query roots: 1 = sqrt(bar.two)\n\
                       query side: elmos = sqrt(bar.a_elmos * bar.b_elmos)\n\
                       query powers: 1 = pow(bar.two, bar.ten)\n\
                       query half_power: 1 = pow(bar.two, bar.half)\n\
                       query inverse: 1 = pow(bar.two, -bar.two)\n\
                       query cube_root: 1 = pow(bar.eight, bar.third)\n\
                       query e: 1 = exp(1)\n\
                       query ln10: 1 = log(bar.ten)\n";

const DRAWS_PARAMS: &str = "[bar]\nlo = 0\nhi = 1000000\np = 0.25\ntwo = 2\nten = 10\nhalf = 0.5\neight = 8\nthird = 0.333\na_elmos = 9\nb_elmos = 16\n";

const SPOTS_DRAW: &str = r#","metal_spots":[{"x":100,"z":100,"worth":1,"free":true},{"x":900,"z":100,"worth":3,"free":false}]"#;

#[test]
fn draws_are_seeded_keyed_and_reproducible() {
    // a draw is a hash of the seed (and the team), the draw's site and its key: once per match one value a game; once
    // per K one per key; without `once` a new value at each read; chance near its share; a set by its weights and
    // filter. Another seed or team draws otherwise; the same seed draws the same in another runtime.
    let mk = |seed: u64, team: i64| {
        let mut rt = runtime_build("draws", DRAWS, DRAWS_PARAMS);
        rt.world.seed = seed;
        rt.world.team = team;
        rt.think(&state_draw(
            1,
            &[own_build(9, "armcom", (500, 500), (0, 0), "")],
            &[],
            SPOTS_DRAW,
        ));
        rt
    };
    let rt = mk(7, 0);
    assert_eq!(rt.faults, 0);
    let a = query_draw(&rt, "once_match", &[]);
    assert_eq!(query_draw(&rt, "once_match", &[]), a);
    let n = a.num().unwrap();
    assert!((0..=1_000_000_000).contains(&n), "{n}");
    assert_eq!(
        query_draw(&mk(7, 0), "once_match", &[]),
        a,
        "the same seed draws the same"
    );
    assert_ne!(query_draw(&mk(8, 0), "once_match", &[]), a, "another seed");
    assert_ne!(query_draw(&mk(7, 1), "once_match", &[]), a, "another team");
    let u = |i| [Val::Ent(OWN, i)];
    assert_eq!(
        query_draw(&rt, "once_unit", &u(1)),
        query_draw(&rt, "once_unit", &u(1))
    );
    assert_ne!(
        query_draw(&rt, "once_unit", &u(1)),
        query_draw(&rt, "once_unit", &u(2))
    );
    assert_ne!(query_draw(&rt, "fresh", &[]), query_draw(&rt, "fresh", &[]));
    // chance(0.25) over 2000 keys; the weighted pick (worth 1 and 3) over 2000 keys.
    let hits = (0..2000)
        .filter(|i| query_draw(&rt, "hit", &[pt(*i, 7)]) == Val::Bool(true))
        .count();
    assert!((400..=600).contains(&hits), "{hits}");
    let heavy = (0..2000)
        .filter(|i| query_draw(&rt, "pick", &[pt(*i, 7)]) == pt(900, 100))
        .count();
    assert!((1400..=1600).contains(&heavy), "{heavy}");
    assert!((0..50).all(|i| query_draw(&rt, "pick_free", &[pt(i, 7)]) == pt(100, 100)));
    assert_eq!(query_draw(&rt, "pick_none", &[pt(1, 7)]), Val::None);
}

#[test]
fn a_thinks_draws_are_counted_in_the_world_and_begin_with_each_think() {
    // The count of a draw without `once` is the world's: within a second every read draws anew, the same second
    // evaluated again from a fresh count draws the same, and a think at a new second starts the counts again.
    let mut rt = runtime_build("draws_think", DRAWS, DRAWS_PARAMS);
    rt.world.seed = 7;
    let armcom = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    rt.think(&state_draw(1, &armcom, &[], SPOTS_DRAW));
    let a = query_draw(&rt, "fresh", &[]);
    let b = query_draw(&rt, "fresh", &[]);
    assert_ne!(a, b, "two reads in one think");
    rt.world.draws.reset();
    assert_eq!(
        query_draw(&rt, "fresh", &[]),
        a,
        "the think evaluated again"
    );
    // A full think at a new second: its first read is its own first (not the previous second's third).
    rt.think(&state_draw(31, &armcom, &[], SPOTS_DRAW));
    let c = query_draw(&rt, "fresh", &[]);
    let mut other = runtime_build("draws_other", DRAWS, DRAWS_PARAMS);
    other.world.seed = 7;
    other.think(&state_draw(31, &armcom, &[], SPOTS_DRAW));
    assert_eq!(
        query_draw(&other, "fresh", &[]),
        c,
        "a think's first read, whatever came before"
    );
}

#[test]
fn draws_keyed_by_their_form_do_not_move_with_the_lines() {
    // A draw's site is its form's name, its ordinal among the form's draws and its parts as written, not its line:
    // lines added before it (a comment, a query of its own) leave every value as it was. Two equal draws of one form
    // draw apart.
    let head = "-- a comment\n-- another\nquery extra: 1 = 1\n\n";
    let mk = |texts: &str, params: &str| {
        let mut rt = runtime_build("draws_keyed", texts, params);
        rt.world.seed = 7;
        rt.think(&state_draw(
            1,
            &[own_build(9, "armcom", (500, 500), (0, 0), "")],
            &[],
            SPOTS_DRAW,
        ));
        assert_eq!(rt.faults, 0);
        rt
    };
    let vals = |rt: &Runtime| {
        vec![
            query_draw(rt, "once_match", &[]),
            query_draw(rt, "once_unit", &[Val::Ent(OWN, 3)]),
            query_draw(rt, "hit", &[pt(4, 7)]),
            query_draw(rt, "pick", &[pt(5, 7)]),
            query_draw(rt, "pick", &[pt(6, 7)]),
        ]
    };
    let d0 = vals(&mk(DRAWS, DRAWS_PARAMS));
    let d1 = vals(&mk(&format!("{head}{DRAWS}"), DRAWS_PARAMS));
    assert_eq!(
        d0, d1,
        "keyed by the form: lines added before the draws move nothing"
    );
    // two equal draws in one form, on one line: each its own ordinal, so two sites
    let twice = "query two: 1 = (draw uniform(bar.lo, bar.hi) once per match) - (draw uniform(bar.lo, bar.hi) once per match)\n";
    let rt = mk(&format!("{DRAWS}{twice}"), DRAWS_PARAMS);
    assert_ne!(
        query_draw(&rt, "two", &[]).num(),
        Some(0),
        "the second equal draw is a draw of its own"
    );
}

#[test]
fn a_versions_own_kinds_come_after_the_built_in_ones() {
    // [kinds] in a version's texts/kinds.toml: each a union of kinds of the table, appended in name order after every
    // built-in kind (no built-in code moves); a type is of it when it is of a member.
    use crate::kinds::{Kind, Kinds, BUILTIN};
    let base = Kinds::parse(BUILTIN).unwrap();
    let k = Kinds::parse(BUILTIN)
        .unwrap()
        .with_unions("[kinds]\nzz_fast = [\"rover\", \"blitz\", \"rover\"]\nzz_wide = [\"zz_fast\", \"air_unit\"]\n")
        .unwrap();
    assert_eq!(
        k.names[..base.names.len()],
        base.names[..],
        "the built-in kinds keep their codes"
    );
    assert_eq!(
        k.names[base.names.len()..],
        ["zz_fast".to_string(), "zz_wide".to_string()]
    );
    let fast = k.get("zz_fast").unwrap();
    assert_eq!(
        k.kinds[fast],
        Kind::Union(vec![k.get("rover").unwrap(), k.get("blitz").unwrap()])
    );
    let bad = |t: &str| Kinds::parse(BUILTIN).unwrap().with_unions(t).unwrap_err();
    assert!(bad("[kinds]\nx = [\"no_such_kind\"]\n").contains("no kind"));
    assert!(bad("[kinds]\nrover = [\"blitz\"]\n").contains("a kind already"));
    assert!(bad("x = 1\n").contains("[kinds]"));
}

#[test]
fn math_functions_round_to_thousandths() {
    // sqrt exact in integers; pow by whole exponents in the fixed point, fractional ones and exp/log by series; a
    // dimension with even exponents halves under sqrt (elmos * elmos -> elmos).
    let rt = runtime_build("math", DRAWS, DRAWS_PARAMS);
    let v = |n: &str| query_draw(&rt, n, &[]).num().unwrap();
    assert_eq!(v("roots"), 1414);
    assert_eq!(v("side"), 12_000);
    assert_eq!(v("powers"), 1_024_000);
    assert_eq!(v("half_power"), 1414);
    assert_eq!(v("inverse"), 250);
    assert_eq!(v("cube_root"), 1999);
    assert_eq!(v("e"), 2718);
    assert_eq!(v("ln10"), 2303);
    use taclang::compile::math;
    assert_eq!(math("sqrt", 0, 0), Ok(0));
    assert_eq!(math("sqrt", 2_000_000, 0), Ok(44_721));
    assert!(math("sqrt", -1, 0).is_err());
    assert!(math("log", 0, 0).is_err());
    assert_eq!(math("exp", -100_000, 0), Ok(0));
    assert!(math("exp", 40_000, 0).is_err());
    assert_eq!(math("pow", -2000, 3000), Ok(-8000));
    assert!(math("pow", -2000, 500).is_err());
    assert_eq!(math("pow", 0, 2500), Ok(0));
    // exp(log(x)) returns x within a thousandth.
    for x in [1, 999, 1000, 123_456, 9_999_999] {
        let l = math("log", x, 0).unwrap();
        let back = math("exp", l, 0).unwrap();
        assert!((back - x).abs() <= 1 + x / 500, "{x}: {back}");
    }
    // `exp` of a dimension is refused by the checker.
    let texts = std::env::temp_dir().join(format!("taclang_bar_h18_bad_{}", std::process::id()));
    std::fs::create_dir_all(&texts).unwrap();
    std::fs::write(texts.join("bad.tacl"), "query bad: 1 = exp(bar.a_elmos)\n").unwrap();
    let p = texts.join("params.toml");
    std::fs::write(&p, DRAWS_PARAMS).unwrap();
    let loaded = runtime::load(&texts, &p);
    std::fs::remove_dir_all(&texts).unwrap();
    let errs = loaded.err().expect("refused");
    assert!(errs.iter().any(|e| e.contains("plain number")), "{errs:?}");
}

#[test]
fn since_reads_how_long_a_mark_has_held() {
    // `since(F(args))` is the time since the newest mark started; marked again by the think it ran out at, it keeps its
    // start (a 1-second mark set every think is one mark); set later, it starts anew; after it ran out it still reads
    // (the fact no longer holds); never marked: none.
    let text = "binding bar {\n  fact alarm(point);\n}\n\n\
                rule watch \"marks the alarm while we have a fighter\"\n  scope    any\n  when     count(own(combat)) > 0\n  do       mark alarm(my_start(self)) for bar.mark_s\n  priority P2\n\n\
                query alarm_s: s = since(alarm(my_start(self)))\n\
                query held_long: bool = alarm(my_start(self)) and since(alarm(my_start(self))) >= bar.long_s\n";
    let mut rt = runtime_build("since", text, "[bar]\nmark_s = 1\nlong_s = 2\n");
    let alone = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    let with = [
        own_build(9, "armcom", (500, 500), (0, 0), ""),
        own_build(10, "armpw", (600, 500), (0, 0), ""),
    ];
    let at = |rt: &mut Runtime, seq: i64, seen: bool| {
        rt.think(&state_draw(
            seq,
            if seen { &with[..] } else { &alone[..] },
            &[],
            "",
        ));
        (
            query_draw(rt, "alarm_s", &[]),
            query_draw(rt, "held_long", &[]),
        )
    };
    assert_eq!(query_draw(&rt, "alarm_s", &[]), Val::None);
    assert_eq!(at(&mut rt, 1, true), (Val::Num(0), Val::Bool(false)));
    assert_eq!(at(&mut rt, 2, true), (Val::Num(1000), Val::Bool(false)));
    assert_eq!(at(&mut rt, 3, true), (Val::Num(2000), Val::Bool(true)));
    assert_eq!(at(&mut rt, 4, false), (Val::Num(3000), Val::Bool(false)));
    assert_eq!(at(&mut rt, 6, true), (Val::Num(0), Val::Bool(false)));
    assert_eq!(rt.faults, 0);
}

#[test]
fn enemies_count_per_kind_until_seen_destroyed() {
    // an enemy whose type was seen counts by kind until the bridge reports it destroyed, never by age (memory 1 s).
    let mut rt = runtime_build(
        "seen",
        NOTHING_BUILD,
        "[bar]\nthink_s = 1\n\n[host]\nmemory_s = 1\n",
    );
    let us = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    let them = [
        foe_micro(50, "brute", (2000, 2000), 1000),
        foe_micro(51, "brute", (2100, 2000), 1000),
        foe_micro(52, "longshot", (2500, 2000), 400),
    ];
    rt.think(&state_draw(1, &us, &them, ""));
    let ty = |rt: &Runtime, n: &str| [Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64)];
    let value = |rt: &Runtime, n: &str| ask(rt, binding::Q_ENEMY_VALUE_SEEN, &ty(rt, n));
    let count = |rt: &Runtime, n: &str| ask(rt, binding::Q_ENEMY_COUNT_SEEN, &ty(rt, n));
    assert_eq!(
        (value(&rt, "brute"), count(&rt, "brute")),
        (Val::Num(400_000), Val::Num(2000))
    );
    assert_eq!(value(&rt, "longshot"), Val::Num(300_000));
    rt.think(&state_draw(100, &us, &[], ""));
    assert!(rt.world.enemies.is_empty(), "forgotten by the memory");
    assert_eq!(value(&rt, "brute"), Val::Num(400_000));
    rt.think(&state_draw(101, &us, &[], r#","gone":[50]"#));
    assert_eq!(
        (value(&rt, "brute"), count(&rt, "brute")),
        (Val::Num(200_000), Val::Num(1000))
    );
    assert_eq!(value(&rt, "armpw"), Val::Num(0));
}

#[test]
fn metal_spots_form_clusters_with_delaunay_neighbours() {
    // spots within host.cluster_elmos (360) by chains are one cluster, in the order of their first spot; centres their
    // means; neighbours the Delaunay graph of the centres.
    let mut rt = runtime_build("clusters", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let spots = r#","metal_spots":[{"x":100,"z":100,"worth":1,"free":true},{"x":4000,"z":100,"worth":1,"free":true},{"x":300,"z":100,"worth":1,"free":true},{"x":2000,"z":2000,"worth":1,"free":true},{"x":2100,"z":2300,"worth":1,"free":true},{"x":600,"z":100,"worth":1,"free":true}]"#;
    rt.think(&state_draw(
        1,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &[],
        spots,
    ));
    let c = |i| Val::Ent(binding::CLUSTER, i);
    let set = |v: Vec<Val>| Val::Set(Arc::new(v));
    assert_eq!(
        ask(&rt, binding::Q_CLUSTERS, &[]),
        set(vec![c(0), c(1), c(2)])
    );
    // (100, 300, 600 chain: 200 and 300 apart), (4000), (2000/2000, 2100/2300: 316 apart)
    assert_eq!(
        ask(&rt, binding::Q_CLUSTER_SPOTS, &[c(0)]),
        set(vec![pt(100, 100), pt(300, 100), pt(600, 100)])
    );
    assert_eq!(ask(&rt, binding::Q_CLUSTER_CENTRE, &[c(0)]), pt(333, 100));
    assert_eq!(ask(&rt, binding::Q_CLUSTER_CENTRE, &[c(2)]), pt(2050, 2150));
    assert_eq!(ask(&rt, binding::Q_CLUSTER_OF, &[pt(3900, 400)]), c(1));
    assert_eq!(ask(&rt, binding::Q_CLUSTER_OF, &[pt(2000, 1900)]), c(2));
    assert_eq!(
        ask(&rt, binding::Q_CLUSTER_NEIGHBOURS, &[c(0)]),
        set(vec![c(1), c(2)])
    );
    // The Delaunay graph itself: of the square's two diagonals the one whose circle holds no other point; on a line, the
    // chain.
    use crate::world::delaunay_edges;
    let e: Vec<(usize, usize)> = delaunay_edges(&[(0, 0), (10, 0), (0, 10), (10, 11)])
        .into_iter()
        .collect();
    assert_eq!(e, [(0, 1), (0, 2), (1, 2), (1, 3), (2, 3)]);
    let e: Vec<(usize, usize)> = delaunay_edges(&[(10, 0), (0, 0), (5, 0)])
        .into_iter()
        .collect();
    assert_eq!(e, [(0, 2), (1, 2)]);
    // A range of 0: every spot its own cluster.
    let one = crate::world::clusters_of(&[(0, 0), (10, 0)], 0);
    assert_eq!(one.len(), 2);
}

#[test]
fn the_examples_of_draws_clusters_and_threat_check_and_run() {
    // The examples of draws, clusters and threat check clean and run.
    let text = "binding bar {\n  fact switched(point);\n}\n\n\
                query opener_limit: metal = draw uniform(bar.limit_lo_metal, bar.limit_hi_metal) once per match\n\
                query retreat_share(U: own_unit): 1 = draw uniform(bar.retreat_lo, bar.retreat_hi) once per U\n\
                query opener_kind(F: own_unit): unit_type = draw T in options(F) : type_is(T, raider) by T.cost once per F\n\n\
                rule note_switch \"marks the time since the first advanced factory stood\"\n  scope    any\n  when     count(own_kind(advanced_factory)) > 0\n  do       mark switched(my_start(self)) for bar.switch_mark_s\n  priority P3\n\n\
                query switch_due: bool =\n    switched(my_start(self))\n    and pow(since(switched(my_start(self))) / bar.one_s, bar.exponent) * metal_income(self) * bar.one_s > bar.limit_metal\n\n\
                query safe_task(P: point, B: own_unit): bool = threat_at(P, bar.slack_elmos, remembered) <= power(B)\n                                               or influence_at(P, bar.influence_elmos, remembered) >= 0\n";
    let params = "[bar]\nlimit_lo_metal = 8000\nlimit_hi_metal = 12000\nretreat_lo = 0.85\nretreat_hi = 1\nswitch_mark_s = 2\none_s = 1\nexponent = 0.9\nlimit_metal = 1000\nslack_elmos = 50\ninfluence_elmos = 500\n";
    let mut rt = runtime_build("readme18", text, params);
    rt.think(&state_draw(
        1,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &[],
        "",
    ));
    let lim = query_draw(&rt, "opener_limit", &[]).num().unwrap();
    assert!((8_000_000..=12_000_000).contains(&lim), "{lim}");
    assert_eq!(query_draw(&rt, "switch_due", &[]), Val::Bool(false));
    assert_eq!(
        query_draw(&rt, "safe_task", &[pt(2000, 2000), Val::Ent(OWN, 9)]),
        Val::Bool(true)
    );
    assert_eq!(rt.faults, 0);
}

#[test]
fn threat_and_influence_sum_strength_by_reach() {
    // strength sqrt(dps x hp) times health share; the ground threat of the enemies whose ground range plus the distance
    // reaches a point, the air threat by air range, along a line each once; our power near a point, theirs, the
    // difference.
    let mut rt = runtime_build("threat", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let us = [
        own_build(9, "armcom", (500, 500), (0, 0), ""),
        own_build(10, "armpw", (550, 500), (0, 0), ""),
    ];
    let them = [
        foe_micro(50, "brute", (2000, 2000), 500),
        foe_micro(51, "longshot", (2500, 2000), 400),
        foe_micro(52, "flak", (2000, 2600), 900),
    ];
    rt.think(&state_draw(1, &us, &them, ""));
    let seen = Val::Ent(TIER_KIND, 0);
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    assert_eq!(
        ask(&rt, binding::Q_POWER_OF, &[ty("brute")]),
        Val::Num(282_843)
    );
    assert_eq!(
        ask(&rt, binding::Q_POWER_OF, &[ty("armpw")]),
        Val::Num(77_460)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_POWER,
            &[Val::Ent(binding::ENEMY, 50), seen.clone()]
        ),
        Val::Num(141_421)
    );
    let both = Val::Set(Arc::new(vec![Val::Ent(OWN, 9), Val::Ent(OWN, 10)]));
    assert_eq!(ask(&rt, binding::Q_POWER, &[both]), Val::Num(342_868));
    let threat = |rt: &Runtime, p: Val, d: i64, t: &Val| {
        ask(rt, binding::Q_THREAT_AT, &[p, Val::Num(d), t.clone()])
    };
    assert_eq!(threat(&rt, pt(2100, 2000), 0, &seen), Val::Num(250_966));
    assert_eq!(threat(&rt, pt(1500, 2000), 0, &seen), Val::Num(0));
    assert_eq!(
        threat(&rt, pt(1500, 2000), 150_000, &seen),
        Val::Num(109_545)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_AIR_THREAT_AT,
            &[pt(2000, 2200), Val::Num(0), seen.clone()]
        ),
        Val::Num(189_737)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_THREAT_ON_LINE,
            &[pt(1000, 2000), pt(3000, 2000), Val::Num(0), seen.clone()]
        ),
        Val::Num(250_966)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_POWER_NEAR,
            &[pt(500, 500), Val::Num(100_000)]
        ),
        Val::Num(342_868)
    );
    let near = [pt(2000, 2000), Val::Num(550_000), seen.clone()];
    assert_eq!(
        ask(&rt, binding::Q_ENEMY_POWER_NEAR, &near),
        Val::Num(250_966)
    );
    assert_eq!(ask(&rt, binding::Q_INFLUENCE_AT, &near), Val::Num(-250_966));
    // Five seconds unseen: none seen.
    rt.think(&state_draw(6, &us, &[], ""));
    assert_eq!(threat(&rt, pt(2100, 2000), 0, &seen), Val::Num(0));
}

// ---------------------------------------------------------------- squads

/// A squad's entries in a think's record (`squads`), as (command, squad, mission, units, form).
fn squad_changes(rec: &serde_json::Value) -> Vec<(String, i64, String, Vec<i64>, String)> {
    rec["squads"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| {
                    (
                        c["cmd"].as_str().unwrap_or("").to_string(),
                        c["squad"].as_i64().unwrap_or(-1),
                        c["mission"].as_str().unwrap_or("").to_string(),
                        c["units"]
                            .as_array()
                            .map(|u| u.iter().filter_map(|x| x.as_i64()).collect())
                            .unwrap_or_default(),
                        c["form"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn ch(
    cmd: &str,
    squad: i64,
    mission: &str,
    units: &[i64],
    form: &str,
) -> (String, i64, String, Vec<i64>, String) {
    (
        cmd.into(),
        squad,
        mission.into(),
        units.to_vec(),
        form.into(),
    )
}

/// The squads' units by number.
fn squad_units(rt: &Runtime) -> Vec<(i64, Vec<i64>)> {
    rt.world
        .squads
        .by_id
        .iter()
        .map(|(&i, s)| (i, s.units.clone()))
        .collect()
}

fn pawn_squad(id: i64, x: i64) -> String {
    own_build(id, "armpw", (x, 1000), (0, 0), "")
}

const SQUADS: &str = "binding bar {\n  enum m_mission { m_gather, m_attack };\n}\n\n\
query free_fighters: set(own_unit) = {U in own(combat) : squad_of(U) = none}\n\n\
rule gather \"free fighters form a gathering squad where there is none\"\n  scope    any\n  when     count(squads_with(m_gather)) = 0 and count(free_fighters) > 0\n  do       squad_form(units: free_fighters, mission: m_gather)\n  priority P2\n\n\
rule join \"free fighters join the gathering squad\"\n  scope    any\n  do       squad_join(squad: Q, unit: free_fighters) for Q in squads_with(m_gather) if count(free_fighters) > 0\n  priority P3\n\n\
rule promote \"a gathering squad of the set size attacks\"\n  scope    any\n  do       squad_mission(squad: Q, mission: m_attack) for Q in squads_with(m_gather) if count(squad_units(Q)) >= bar.size\n  priority P2\n\n\
rule disband \"an attack squad below its quota ends\"\n  scope    any\n  do       squad_end(squad: Q) for Q in squads_with(m_attack) if count(squad_units(Q)) < bar.quota\n  priority P2\n\n\
goal charge \"an attack squad's units attack-move away from home\"\n  scope    any\n  each     Q in squads_with(m_attack)\n  score    0\n  wants    none\n  do       fight_to(unit: V, to: away_from(squad_centre(Q), my_start(self), bar.step_elmos)) for V in squad_units(Q)\n  priority P2\n";

const SQUADS_PARAMS: &str = "[bar]\nsize = 3\nquota = 2\nstep_elmos = 500\n";

#[test]
fn squads_form_join_promote_end_and_leave_when_their_units_die() {
    // a gathering squad forms, grows, is promoted to an attack and gives its units' orders; below its quota it ends, a
    // dead unit leaves its squad and a squad left with no unit ends. Every change is taken in at the end of the think.
    let mut rt = runtime_build("squads", SQUADS, SQUADS_PARAMS);
    let one = |q: i64| Val::Ent(binding::SQUAD, q);
    // 0:01: two Pawns form squad 1; the join in the same think saw no squad (the change comes at the end of the think).
    let out = rt.think(&state_draw(
        1,
        &[pawn_squad(101, 1000), pawn_squad(102, 1100)],
        &[],
        "",
    ));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(
        squad_changes(&out.record),
        [ch("form", 1, "m_gather", &[101, 102], "gather")]
    );
    assert_eq!(decision(&out.record, "gather")["reason"], "squad changes");
    assert_eq!(decision(&out.record, "join")["outcome"], "held");
    assert_eq!(squad_units(&rt), [(1, vec![101, 102])]);
    assert!(out.orders.is_empty());
    // 0:02: a third Pawn joins; the promotion read two units at the think's start.
    let three = [
        pawn_squad(101, 1000),
        pawn_squad(102, 1100),
        pawn_squad(103, 1200),
    ];
    let out = rt.think(&state_draw(2, &three, &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("join", 1, "m_gather", &[101, 102, 103], "join")]
    );
    assert_eq!(ask(&rt, binding::Q_SQUAD_OF, &[Val::Ent(OWN, 103)]), one(1));
    // 0:03: promoted; its mission time starts anew.
    let out = rt.think(&state_draw(3, &three, &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("mission", 1, "m_attack", &[101, 102, 103], "promote")]
    );
    // 0:04: the attack squad's units attack-move; the queries.
    let out = rt.think(&state_draw(4, &three, &[], ""));
    assert!(out.record.get("squads").is_none(), "{}", out.record);
    let fights: Vec<i64> = rec_orders(&out.record, "charge")
        .iter()
        .map(|o| o["unit"].as_i64().unwrap())
        .collect();
    assert_eq!(fights, [101, 102, 103]);
    let attack = query_enum(&rt, "m_attack");
    assert_eq!(ask(&rt, binding::Q_SQUAD_MISSION_OF, &[one(1)]), attack);
    assert_eq!(
        ask(&rt, binding::Q_SQUADS_WITH, &[attack.clone()]),
        Val::Set(Arc::new(vec![one(1)]))
    );
    assert_eq!(
        ask(&rt, binding::Q_SQUADS_WITH, &[query_enum(&rt, "m_gather")]),
        Val::Set(Arc::new(vec![]))
    );
    assert_eq!(
        ask(&rt, binding::Q_SQUAD_MISSION_S, &[one(1)]),
        Val::Num(1000)
    );
    let members = Val::Set(Arc::new(vec![
        Val::Ent(OWN, 101),
        Val::Ent(OWN, 102),
        Val::Ent(OWN, 103),
    ]));
    assert_eq!(ask(&rt, binding::Q_SQUAD_UNITS, &[one(1)]), members);
    assert_eq!(
        ask(&rt, binding::Q_SQUAD_POWER, &[one(1)]),
        ask(&rt, binding::Q_POWER, &[members])
    );
    assert_eq!(ask(&rt, binding::Q_SQUAD_CENTRE, &[one(1)]), pt(1100, 1000));
    // 0:05: two of the three die and a new Pawn comes: the dead leave squad 1, below its quota it ends; the new Pawn
    // forms squad 2 (103 was still in squad 1 when the forms decided). The changes in the arbiter's order (`gather` is
    // written before `disband`).
    let out = rt.think(&state_draw(
        5,
        &[pawn_squad(103, 1200), pawn_squad(104, 900)],
        &[],
        "",
    ));
    assert_eq!(
        squad_changes(&out.record),
        [
            ch("form", 2, "m_gather", &[104], "gather"),
            ch("end", 1, "m_attack", &[103], "disband")
        ]
    );
    assert_eq!(
        ask(&rt, binding::Q_SQUAD_OF, &[Val::Ent(OWN, 103)]),
        Val::None
    );
    // 0:06: 103, free now, joins squad 2.
    let out = rt.think(&state_draw(
        6,
        &[pawn_squad(103, 1200), pawn_squad(104, 900)],
        &[],
        "",
    ));
    assert_eq!(
        squad_changes(&out.record),
        [ch("join", 2, "m_gather", &[103, 104], "join")]
    );
    // 0:07: both die: squad 2 has no unit left and ends at the start of the think.
    let out = rt.think(&state_draw(
        7,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &[],
        "",
    ));
    assert_eq!(
        squad_changes(&out.record),
        [ch("end", 2, "m_gather", &[], "")]
    );
    assert_eq!(out.record["squads"][0]["why"], "no unit left");
    assert!(rt.world.squads.is_empty());
    assert_eq!(rt.faults, 0);
}

/// A value of the texts' enum by its name.
fn query_enum(rt: &Runtime, name: &str) -> Val {
    let i = rt
        .program
        .enum_code(name)
        .unwrap_or_else(|| panic!("no enum value {name}"));
    Val::Ent(ENUM_KIND, i)
}

const MERGE: &str = "binding bar {\n  enum m_mission { m_gather, m_attack };\n}\n\n\
rule each_own \"every free fighter forms a squad of its own\"\n  scope    any\n  do       squad_form(units: U, mission: m_gather) for U in own(combat) if squad_of(U) = none\n  priority P2\n\n\
goal merge_up \"a gathering squad merges into the first one\"\n  scope    any\n  each     Q in squads_with(m_gather) : Q != first(squads_with(m_gather))\n  score    0\n  wants    none\n  do       squad_merge(from: Q, into: first(squads_with(m_gather)))\n  priority P2\n\n\
goal let_go \"a squad lets its hurt units go\"\n  scope    any\n  each     Q in squads()\n  score    0\n  wants    none\n  do       squad_release(squad: Q, unit: V) for V in squad_units(Q) if hp_share(V) < bar.low\n  priority P3\n";

#[test]
fn squads_merge_release_and_two_forms_never_change_one_squad_in_a_think() {
    // one rule forms three squads (one a unit); two instances merge into the first: the first is granted, the second
    // refused (the squad is claimed), and merges a think later. A hurt unit is released; a squad's numbers are never
    // given again.
    let mut rt = runtime_build("merge", MERGE, "[bar]\nlow = 0.3\n");
    let ps = |hurt: bool| {
        let mut v = vec![
            pawn_squad(101, 1000),
            pawn_squad(102, 1100),
            pawn_squad(103, 1200),
        ];
        if hurt {
            v[2] = v[2].replace(r#""hp":100"#, r#""hp":20"#);
        }
        v
    };
    let out = rt.think(&state_draw(1, &ps(false), &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(
        squad_changes(&out.record),
        [
            ch("form", 1, "m_gather", &[101], "each_own"),
            ch("form", 2, "m_gather", &[102], "each_own"),
            ch("form", 3, "m_gather", &[103], "each_own")
        ]
    );
    let out = rt.think(&state_draw(2, &ps(false), &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("merge", 1, "m_gather", &[101, 102], "merge_up")]
    );
    assert_eq!(out.record["squads"][0]["from"], 2);
    let d = decision(&out.record, "merge_up");
    assert_eq!(d["refusals"]["claimed by merge_up"], 1, "{d}");
    assert_eq!(squad_units(&rt), [(1, vec![101, 102]), (3, vec![103])]);
    let out = rt.think(&state_draw(3, &ps(false), &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("merge", 1, "m_gather", &[101, 102, 103], "merge_up")]
    );
    // 103 is hurt: released; healthy again, it forms squad 4 (not 2 or 3) and merges into 1.
    let out = rt.think(&state_draw(4, &ps(true), &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("release", 1, "m_gather", &[101, 102], "let_go")]
    );
    let out = rt.think(&state_draw(5, &ps(false), &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("form", 4, "m_gather", &[103], "each_own")]
    );
    rt.think(&state_draw(6, &ps(false), &[], ""));
    assert_eq!(squad_units(&rt), [(1, vec![101, 102, 103])]);
    assert_eq!(rt.faults, 0);
}

const RAID: &str = "binding bar {\n  enum m_mission { m_raid };\n}\n\n\
query far_free: set(own_unit) = {U in own(combat) : squad_of(U) = none and dist(pos(U), my_start(self)) > bar.far_elmos}\n\n\
rule raid \"the free fighters far from home form a raid squad\"\n  scope    any\n  when     count(far_free) > 0\n  do       squad_form(units: far_free, mission: m_raid)\n  priority P3\n";

#[test]
fn a_goal_that_hands_out_units_leaves_squad_members_alone() {
    // one owner. The three Pawns nearest the tower go to the goal; two of them, far from home, form a raid squad at the
    // end of the think: the goal lets them go and takes the next two nearest, never a squad's.
    let text = format!("{GO_NEAREST}\n{RAID}");
    let mut rt = runtime_build("squad_alloc", &text, "[bar]\nn = 3\nfar_elmos = 800\n");
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(
        units_ordered(&out, "go_nearest"),
        [101, 102, 103],
        "{}",
        out.record
    );
    assert_eq!(
        squad_changes(&out.record),
        [ch("form", 1, "m_raid", &[101, 102], "raid")]
    );
    assert_eq!(rt.holdings[0].units, [103]);
    let out = rt.think(&air_state(2, 60, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(rt.holdings[0].units, [103, 104, 105], "{}", out.record);
    assert_eq!(units_ordered(&out, "go_nearest"), [104, 105]);
    // All three it held join the squad: the holding ends, and the goal takes three others.
    let mut rt = runtime_build("squad_alloc_all", &text, "[bar]\nn = 3\nfar_elmos = 700\n");
    let out = rt.think(&air_state(1, 30, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(
        out.record["alloc"][1]["ended"], "its units joined squads",
        "{}",
        out.record
    );
    assert!(rt.holdings.is_empty());
    rt.think(&air_state(2, 60, &pawns_at_home(), &tower_guarded(0)));
    assert_eq!(rt.holdings[0].units, [104, 105, 106]);
    assert_eq!(rt.faults, 0);
}

#[test]
fn squad_commands_are_checked_and_refused_with_their_reason() {
    // A squad command naming no squad, a merge into itself, a release of a unit not in the squad, a mission that is no enum
    // value: refused, nothing changes.
    let text = "binding bar {\n  enum m_mission { m_gather };\n}\n\n\
                rule start \"the first fighter forms a squad\"\n  scope    any\n  do       squad_form(units: U, mission: m_gather) for U in own(combat) if count(squads()) = 0 and squad_of(U) = none\n  priority P2\n\n\
                rule self_merge \"a squad merges into itself\"\n  scope    any\n  do       squad_merge(from: Q, into: Q) for Q in squads()\n  priority P3\n\n\
                goal stray \"the commander leaves a squad it is not in\"\n  scope    any\n  each     Q in squads()\n  score    0\n  wants    none\n  do       squad_release(squad: Q, unit: C) for C in own(commander)\n  priority P3\n";
    let mut rt = runtime_build("squad_refused", text, "[bar]\nx = 1\n");
    let us = [
        own_build(9, "armcom", (500, 500), (0, 0), ""),
        pawn_squad(101, 1000),
    ];
    rt.think(&state_draw(1, &us, &[], ""));
    assert_eq!(squad_units(&rt), [(1, vec![101])]);
    let out = rt.think(&state_draw(2, &us, &[], ""));
    assert!(out.record.get("squads").is_none(), "{}", out.record);
    let d = decision(&out.record, "self_merge");
    assert_eq!(d["outcome"], "refused", "{d}");
    assert!(
        d["reason"].as_str().unwrap().contains("merges into itself"),
        "{d}"
    );
    let d = decision(&out.record, "stray");
    assert!(
        d["reason"].as_str().unwrap().contains("is not in squad 1"),
        "{d}"
    );
    // Directly: no squad, a mission that is no enum value.
    let rt2 = &rt;
    let args = |l: &str, v: Val| vec![(Some(l.to_string()), v)];
    let mut a = args("squad", Val::Ent(binding::SQUAD, 7));
    a.extend(args("unit", Val::Ent(OWN, 101)));
    assert!(rt2
        .squad_change(binding::A_SQUAD_JOIN, &a)
        .unwrap_err()
        .contains("no squad (any more)"));
    let mut a = args("units", Val::Ent(OWN, 101));
    a.extend(args("mission", Val::Num(1000)));
    assert!(rt2
        .squad_change(binding::A_SQUAD_FORM, &a)
        .unwrap_err()
        .contains("no enum value"));
    assert_eq!(rt.faults, 0);
    // The checker: a mission argument takes a value of any enum (the signature type `enum`), not a point.
    let texts = std::env::temp_dir().join(format!("taclang_bar_h19_enum_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    std::fs::write(
        texts.join("h19.tacl"),
        "query n_at: 1 = count(squads_with(my_start(self)))\n",
    )
    .expect("the text");
    let p = texts.join("params.toml");
    std::fs::write(&p, "[bar]\nx = 1\n").expect("the parameters");
    let loaded = runtime::load(&texts, &p);
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    let errors = loaded.err().expect("a point is no mission");
    assert!(
        errors.iter().any(|e| e.contains("squads_with")),
        "{errors:?}"
    );
}

/// Squads: the example text.
const README_SQUADS: &str = "binding bar {\n  enum m_mission { m_gather, m_attack };\n}\n\n\
query free_fighters: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule gather \"free fighters form a gathering squad where there is none\"\n  scope    any\n  when     count(squads_with(m_gather)) = 0 and count(free_fighters) > 0\n  do       squad_form(units: free_fighters, mission: m_gather)\n  priority P2\n\n\
rule join \"free fighters join the gathering squad\"\n  scope    any\n  do       squad_join(squad: Q, unit: free_fighters) for Q in squads_with(m_gather) if count(free_fighters) > 0\n  priority P3\n\n\
rule promote \"a gathering squad as strong as the set power attacks\"\n  scope    any\n  do       squad_mission(squad: Q, mission: m_attack) for Q in squads_with(m_gather) if squad_power(Q) >= bar.attack_power\n  priority P2\n\n\
query stronger_near(Q: squad): set(squad) =\n    {S in squads_with(m_attack) : squad_power(S) > squad_power(Q)\n                                  and dist(squad_centre(S), squad_centre(Q)) < bar.merge_elmos}\n\n\
goal merge_up \"an attack squad near a stronger one merges into the strongest of them\"\n  scope    any\n  each     Q in squads_with(m_attack) : count(stronger_near(Q)) > 0\n  where    R = argmax over S in stronger_near(Q) of squad_power(S)\n  score    0\n  wants    none\n  do       squad_merge(from: Q, into: R)\n  priority P2\n\n\
rule abort \"an attack squad that lost most of its power ends, once it has attacked for the set time\"\n  scope    any\n  do       squad_end(squad: Q) for Q in squads_with(m_attack)\n             if squad_power(Q) < bar.abort_power and squad_mission_s(Q) > bar.attack_min_s\n  priority P2\n\n\
goal attack_move \"an attack squad attack-moves on the enemy nearest it\"\n  scope    any\n  each     Q in squads_with(m_attack) : count(enemies(remembered)) > 0\n  where    E = argmin over X in enemies(remembered) of dist(enemy_pos(X, remembered), squad_centre(Q))\n  score    0\n  wants    none\n  do       fight_to(unit: V, to: enemy_pos(E, remembered)) for V in squad_units(Q)\n  priority P2\n";

#[test]
fn the_squad_example_checks_and_runs() {
    // A Pawn at half health is 38.73 strong: two 77.46, three 116.19.
    let params =
        "[bar]\nattack_power = 70\nmerge_elmos = 600\nabort_power = 50\nattack_min_s = 1\n";
    let mut rt = runtime_build("readme19", README_SQUADS, params);
    let two = [pawn_squad(101, 1000), pawn_squad(102, 1100)];
    let five: Vec<String> = (0..5)
        .map(|i| pawn_squad(101 + i, 1000 + 100 * i))
        .collect();
    let brute = [foe_micro(50, "brute", (3000, 1000), 500)];
    rt.think(&state_draw(1, &two, &[], ""));
    let out = rt.think(&state_draw(2, &two, &[], ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("mission", 1, "m_attack", &[101, 102], "promote")]
    );
    // Three more Pawns gather in squad 2, which attacks a think later; squad 1 attack-moves on the brute.
    let out = rt.think(&state_draw(3, &five, &brute, ""));
    assert_eq!(units_ordered(&out, "attack_move"), [101, 102]);
    assert_eq!(
        squad_changes(&out.record),
        [ch("form", 2, "m_gather", &[103, 104, 105], "gather")]
    );
    rt.think(&state_draw(4, &five, &brute, ""));
    // The weaker attack squad, near the stronger, merges into it.
    let out = rt.think(&state_draw(5, &five, &brute, ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch(
            "merge",
            2,
            "m_attack",
            &[101, 102, 103, 104, 105],
            "merge_up"
        )]
    );
    assert_eq!(out.record["squads"][0]["from"], 1);
    // Four of the five die: 38.73 is below the abort power after more than a second of attack: the squad ends.
    let out = rt.think(&state_draw(6, &five[4..], &brute, ""));
    assert_eq!(
        squad_changes(&out.record),
        [ch("end", 2, "m_attack", &[105], "abort")]
    );
    assert_eq!(rt.faults, 0);
}

#[test]
fn a_text_without_squad_commands_keeps_no_squad() {
    let mut rt = test_runtime();
    for out in play(&mut rt, GAME) {
        assert!(out.record.get("squads").is_none());
    }
    assert!(rt.world.squads.is_empty());
}

#[test]
fn the_squads_apply_in_order_and_skip_a_squad_ended_earlier() {
    // squads.rs alone: a form takes a unit from another squad (which ends, empty); a change to a squad ended earlier in
    // the think does nothing; the same mission keeps its time; numbers are never given again.
    use crate::squads::{Change, Squads};
    let gather = Val::Ent(ENUM_KIND, 1);
    let attack = Val::Ent(ENUM_KIND, 0);
    let mut s = Squads::default();
    let all = |_: i64| true;
    let a = s
        .apply(
            &Change::Form {
                units: vec![1, 2],
                mission: gather.clone(),
            },
            10,
            all,
        )
        .unwrap();
    assert_eq!(a.squad, Some((1, gather.clone(), vec![1, 2])));
    s.apply(
        &Change::Form {
            units: vec![3],
            mission: gather.clone(),
        },
        10,
        all,
    )
    .unwrap();
    let a = s
        .apply(
            &Change::Form {
                units: vec![3, 4],
                mission: attack.clone(),
            },
            11,
            all,
        )
        .unwrap();
    assert_eq!(a.squad, Some((3, attack.clone(), vec![3, 4])));
    assert_eq!(a.emptied, [(2, gather.clone())]);
    assert!(s
        .apply(
            &Change::Mission {
                squad: 2,
                mission: attack.clone()
            },
            11,
            all
        )
        .unwrap_err()
        .contains("ended earlier"));
    let a = s
        .apply(
            &Change::Mission {
                squad: 1,
                mission: gather.clone(),
            },
            12,
            all,
        )
        .unwrap();
    assert_eq!(a.squad, None);
    assert_eq!(s.get(1).unwrap().since, 10);
    // Units not ours do not join; a dead unit leaves; the last one gone ends its squad.
    s.apply(
        &Change::Join {
            squad: 1,
            units: vec![5, 6],
        },
        12,
        |u| u != 6,
    )
    .unwrap();
    assert_eq!(s.get(1).unwrap().units, [1, 2, 5]);
    assert_eq!(s.prune(|u| u != 3 && u != 4), [(3, attack.clone())]);
    s.apply(&Change::End { squad: 1 }, 13, all).unwrap();
    assert!(s.is_empty() && s.of.is_empty());
    let a = s
        .apply(
            &Change::Form {
                units: vec![7],
                mission: gather,
            },
            14,
            all,
        )
        .unwrap();
    assert_eq!(a.squad.unwrap().0, 4);
}

// ---------------------------------------------------------------- unit states, velocities, hits, memory, income

#[test]
fn pause_and_auto_repair_are_state_orders_read_and_not_set_again() {
    // `pause` (the engine's WAIT, the protocol's `wait`) and `auto_repair` change no queue, claim only their state, are
    // not set again while the bridge reports them, and read back; a level that is none of 0-3 is refused.
    let text = "rule hold_lab \"the lab waits\"\n  scope    any\n  do       pause(unit: F) for F in own(factory)\n  priority P2\n\n\
                rule repair_level \"the construction bot's auto-repair level\"\n  scope    any\n  do       auto_repair(unit: B, level: bar.level) for B in own_kind(armada_construction_bot)\n  priority P2\n\n\
                rule walk \"the construction bots walk home\"\n  scope    any\n  do       move_to(unit: B, to: my_start(self)) for B in own_kind(armada_construction_bot)\n  priority P3\n";
    let mut rt = runtime_build("pause", text, "[bar]\nlevel = 2\n");
    let us = [
        own_build(1, "armlab", (3000, 500), (0, 0), ""),
        own_build(10, "armck", (2000, 2000), (0, 0), ""),
    ];
    let out = rt.think(&state_build(1, &us, &[], ""));
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert!(st.contains(&(1, "wait", Some(1))), "{st:?}");
    assert!(st.contains(&(10, "auto_repair", Some(2))), "{st:?}");
    assert!(st.contains(&(10, "move", None)), "{st:?}");
    let w = out.orders.iter().find(|o| o.cmd == "wait").unwrap();
    assert!(!w.queue && w.to_json()["state"] == 1);
    // The bridge reports them: not set again; the reads.
    let rep = [
        own_build(1, "armlab", (3000, 500), (1, 0), r#","states":{"wait":1}"#),
        own_build(
            10,
            "armck",
            (2000, 2000),
            (1, 0),
            r#","states":{"wait":0,"autorepair":2}"#,
        ),
    ];
    let out = rt.think(&state_build(2, &rep, &[], ""));
    let st: Vec<&str> = out.orders.iter().map(|o| o.cmd).collect();
    assert_eq!(st, ["move"], "{}", out.record["decisions"]);
    let (f, b) = ([Val::Ent(OWN, 1)], [Val::Ent(OWN, 10)]);
    assert_eq!(ask(&rt, binding::Q_PAUSED, &f), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_PAUSED, &b), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_AUTO_REPAIR_LEVEL, &b), Val::Num(2000));
    assert_eq!(ask(&rt, binding::Q_AUTO_REPAIR_LEVEL, &f), Val::Num(0));
    // Lifted: `on: 0` sends state 0 to a waiting unit.
    let lift = "rule go_lab \"the lab goes on\"\n  scope    any\n  do       pause(unit: F, on: 0) for F in own(factory)\n  priority P2\n";
    let mut rt = runtime_build("unpause", lift, "[bar]\nlevel = 2\n");
    let out = rt.think(&state_build(1, &rep, &[], ""));
    assert_eq!(
        out.orders
            .iter()
            .map(|o| (o.unit, o.cmd, o.state))
            .collect::<Vec<_>>(),
        [(1, "wait", Some(0))]
    );
    // A level of 5 is refused, with its reason.
    let mut rt = runtime_build("badlevel", text, "[bar]\nlevel = 5\n");
    let out = rt.think(&state_build(1, &us, &[], ""));
    assert!(!out.orders.iter().any(|o| o.cmd == "auto_repair"));
    assert!(
        out.record
            .to_string()
            .contains("level 5 is none of 0, 1, 2, 3"),
        "{}",
        out.record["decisions"]
    );
}

/// Our aircraft and a builder: the Banshee, the Falcon and a Construction Bot.
const IDLE_DEFS: &str = r#"{"name":"armkam","speed":184,"weapons":1,"ground_weapons":1,"ground_range":350,"metal":135,"max_hp":560},
{"name":"armfig","speed":289,"weapons":1,"air_range":680,"metal":73,"max_hp":167},
{"name":"armck","builder":true,"speed":40,"metal":110,"max_hp":600,"build_speed":80,"build_distance":130}"#;

#[test]
fn idle_mode_is_a_state_order_read_and_not_set_again() {
    // `idle_mode` changes no queue, claims only its state, is not sent again while the bridge reports it, and reads
    // back; not reported: 1 (it lands). A level that is neither 0 nor 1 is refused.
    let text = "rule stay_up \"the gunships stay in the air\"\n  scope    any\n  do       idle_mode(unit: U, level: bar.level) for U in own_kind(banshee)\n  priority P2\n\n\
                rule walk \"the gunships fly home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own_kind(banshee)\n  priority P3\n";
    let mut rt = runtime_build("idlemode", text, "[bar]\nlevel = 0\n");
    let us = |kam: &str, fig: &str| {
        format!(
            "{},{}",
            own_build(10, "armkam", (2000, 2000), (0, 0), kam),
            own_build(11, "armfig", (2100, 2000), (0, 0), fig)
        )
    };
    let out = rt.think(&navy_state(30, IDLE_DEFS, &us("", ""), ""));
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert!(st.contains(&(10, "idle_mode", Some(0))), "{st:?}");
    assert!(st.contains(&(10, "move", None)), "{st:?}");
    let o = out.orders.iter().find(|o| o.cmd == "idle_mode").unwrap();
    assert!(!o.queue && o.to_json()["state"] == 0);
    // The bridge reports it: not set again; the reads (a unit that reports nothing: 1).
    let (kam, fig) = ([Val::Ent(OWN, 10)], [Val::Ent(OWN, 11)]);
    let reported = us(r#","states":{"idlemode":0}"#, "");
    let out = rt.think(&navy_state(60, IDLE_DEFS, &reported, ""));
    assert!(
        !out.orders.iter().any(|o| o.cmd == "idle_mode"),
        "{}",
        out.record["decisions"]
    );
    assert_eq!(cmd_orders(&out.orders, "move").len(), 1, "{:?}", out.orders);
    assert_eq!(ask(&rt, binding::Q_IDLE_MODE_LEVEL, &kam), Val::Num(0));
    assert_eq!(ask(&rt, binding::Q_IDLE_MODE_LEVEL, &fig), Val::Num(1000));
    // A later state without `states` keeps it; a report of 1 reads 1 and the order is given again.
    rt.think(&navy_state(90, IDLE_DEFS, &us("", ""), ""));
    assert_eq!(ask(&rt, binding::Q_IDLE_MODE_LEVEL, &kam), Val::Num(0));
    let out = rt.think(&navy_state(
        120,
        IDLE_DEFS,
        &us(r#","states":{"idlemode":1}"#, ""),
        "",
    ));
    assert_eq!(ask(&rt, binding::Q_IDLE_MODE_LEVEL, &kam), Val::Num(1000));
    assert!(
        out.orders
            .iter()
            .any(|o| o.cmd == "idle_mode" && o.state == Some(0)),
        "{:?}",
        out.orders
    );
    // A level of 2 is refused, with its reason.
    let mut rt = runtime_build("badidlemode", text, "[bar]\nlevel = 2\n");
    let out = rt.think(&navy_state(30, IDLE_DEFS, &us("", ""), ""));
    assert!(!out.orders.iter().any(|o| o.cmd == "idle_mode"));
    assert!(
        out.record.to_string().contains("level 2 is none of 0, 1"),
        "{}",
        out.record["decisions"]
    );
}

#[test]
fn fire_state_3_is_weapons_unrestricted() {
    // Fire at all (the engine's 3) is `weapons_unrestricted`.
    let text = "rule all_out \"the Pawns fire at everything\"\n  scope    any\n  do       fire_state(unit: U, mode: weapons_unrestricted) for U in own_kind(pawn) if fire_state_of(U) != weapons_unrestricted\n  priority P2\n";
    let mut rt = runtime_build("fire3", text, "[bar]\nthink_s = 1\n");
    let us = [own_build(20, "armpw", (1000, 1000), (0, 0), "")];
    let out = rt.think(&state_build(1, &us, &[], ""));
    assert_eq!(
        out.orders
            .iter()
            .map(|o| (o.unit, o.cmd, o.state))
            .collect::<Vec<_>>(),
        [(20, "fire_state", Some(3))]
    );
    let us = [own_build(
        20,
        "armpw",
        (1000, 1000),
        (0, 0),
        r#","fire_state":3"#,
    )];
    rt.think(&state_build(2, &us, &[], ""));
    let enums = Enums::new(&rt.program.enums).unwrap();
    assert_eq!(
        ask(&rt, binding::Q_FIRE_STATE_OF, &[Val::Ent(OWN, 20)]),
        enums.fire[3]
    );
}

#[test]
fn enemy_velocities_of_full_states_answer_the_new_queries_and_leave_the_micro_ones() {
    // a full state's `svx`, `svz` give an enemy in sight its speed, its heading toward a point and where it will be;
    // `closing_speed` reads the micro states' velocities alone; a micro state's newer velocity is taken.
    let mut rt = runtime_build("vel", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let us = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    let rover =
        r#"{"id":50,"def":"brute","team":1,"x":2000,"z":500,"svx":-30,"svz":40}"#.to_string();
    rt.think(&state_build(1, &us, &[rover], ""));
    let e = Val::Ent(binding::ENEMY, 50);
    let seen = Val::Ent(TIER_KIND, 0);
    assert_eq!(
        ask(&rt, binding::Q_ENEMY_SPEED, &[e.clone(), seen.clone()]),
        Val::Num(50_000)
    );
    // Toward (500, 500): straight west; its velocity (-30, 40): cosine 0.6.
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_HEADING,
            &[e.clone(), pt(500, 500), seen.clone()]
        ),
        Val::Num(600)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_ENEMY_AHEAD,
            &[e.clone(), Val::Num(3000), seen.clone()]
        ),
        pt(1910, 620)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_CLOSING,
            &[Val::Ent(OWN, 9), e.clone(), seen.clone()]
        ),
        Val::Num(0)
    );
    assert_eq!(rt.world.enemies[&50].vel, (0.0, 0.0));
    // A micro state's velocity, later: the new queries take it.
    let mut w = World::new(60, 60);
    let defs = DEFS_BUILD.replace('\n', " ");
    let line = |kind: &str, frame: i64, enemy: &str| {
        let l = format!(
            r#"{{"v":1,"type":"{kind}","seq":1,"frame":{frame},"units":[],"enemies":[{enemy}],"defs":{defs}}}"#
        );
        match protocol::parse(&l).unwrap() {
            Msg::State(s) | Msg::Micro(s) => *s,
            other => panic!("{other:?}"),
        }
    };
    w.update(
        &line(
            "state",
            30,
            r#"{"id":50,"def":"brute","team":1,"x":2000,"z":500,"svx":10,"svz":0}"#,
        ),
        &[],
    );
    assert_eq!(w.enemies[&50].velocity(), Some((10.0, 0.0)));
    w.update_micro(&line(
        "micro",
        33,
        r#"{"id":50,"def":"brute","team":1,"x":2001,"z":500,"vx":0,"vz":20}"#,
    ));
    assert_eq!(w.enemies[&50].velocity(), Some((0.0, 20.0)));
    // A radar blip never read in sight: standing (speed 0).
    w.update(
        &line("state", 60, r#"{"id":51,"team":1,"x":100,"z":100}"#),
        &[],
    );
    assert_eq!(w.enemies[&51].velocity(), None);
}

#[test]
fn hurt_comes_in_full_thinks_with_the_damage_and_the_attacker_where_known() {
    // a full state's hits raise `hurt(U, D, E) at P` (the attacker none where not seen); `hit_s`, `hit_damage`; a text
    // that does not answer `hurt` gets none.
    let text = "binding bar {\n  fact hurt_by(own_unit);\n  fact hurt_blind(own_unit);\n  fact hurt_hard(own_unit);\n}\n\n\
                reaction note_hurt\n  on       hurt(U, D, E) at P\n  when     E != none\n  do       mark hurt_by(U) for bar.mark_s\n  within   1 thinks\n  priority P2\n\n\
                reaction note_blind\n  on       hurt(U, D, E) at P\n  when     E = none\n  do       mark hurt_blind(U) for bar.mark_s\n  within   1 thinks\n  priority P2\n\n\
                reaction note_hard\n  on       hurt(U, D, E) at P\n  when     D >= type_of(U).hp * bar.hard_share\n  do       mark hurt_hard(U) for bar.mark_s\n  within   1 thinks\n  priority P2\n";
    // A hard hit: at least 4 % of the type's health (the commander's 3,700: 148; the construction bot's 600: 24).
    let mut rt = runtime_build("hurt", text, "[bar]\nmark_s = 5\nhard_share = 0.04\n");
    assert!(rt.world.raise_hurt);
    let us = [
        own_build(9, "armcom", (500, 500), (0, 0), ""),
        own_build(10, "armck", (900, 500), (0, 0), ""),
    ];
    let hits = r#","hits":[{"unit":9,"damage":150,"frame":29,"attacker":50,"attacker_def":"brute","ax":700,"az":500},{"unit":10,"damage":20,"frame":28}]"#;
    let out = rt.think(&state_build(1, &us, &[], hits));
    let fired: Vec<(String, i64)> = out.record["reactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["rule"].as_str().unwrap().to_string(),
                r["unit"].as_i64().unwrap(),
            )
        })
        .collect();
    assert!(fired.contains(&("note_hurt".into(), 9)), "{fired:?}");
    assert!(fired.contains(&("note_hard".into(), 9)), "{fired:?}");
    assert!(fired.contains(&("note_blind".into(), 10)), "{fired:?}");
    assert_eq!(fired.len(), 3, "{fired:?}");
    let events: Vec<&str> = out.record["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["hurt", "damaged", "hurt"]);
    // The reads, a second later.
    rt.think(&state_build(2, &us, &[], ""));
    assert_eq!(
        ask(&rt, binding::Q_HIT_S, &[Val::Ent(OWN, 9)]),
        Val::Num(1033)
    );
    assert_eq!(
        ask(&rt, binding::Q_HIT_DAMAGE, &[Val::Ent(OWN, 9)]),
        Val::Num(150_000)
    );
    assert_eq!(
        ask(&rt, binding::Q_HIT_S, &[Val::Ent(OWN, 10)]),
        Val::Num(1067)
    );
    // Never hit: a million seconds, no damage.
    let rt2 = {
        let mut r = runtime_build("hurt_none", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
        r.think(&state_build(1, &us, &[], ""));
        r
    };
    assert_eq!(
        ask(&rt2, binding::Q_HIT_S, &[Val::Ent(OWN, 9)]),
        Val::Num(1_000_000_000)
    );
    // A text without a `hurt` reaction: no such event in the record.
    let mut rt = runtime_build("no_hurt", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    assert!(!rt.world.raise_hurt);
    let out = rt.think(&state_build(1, &us, &[], hits));
    let events: Vec<&str> = out.record["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["damaged"]);
}

/// A full state with our units and the enemies as JSON, the definitions with sight ranges (the tests' own numbers: our
/// Pawn sees 400, our construction bot has no sight sent).
fn sight_state(seq: i64, frame: i64, units: &[String], enemies: &str) -> State {
    let defs = r#"[{"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"ground_range":180,"metal":54,"max_hp":300,"sight":400},
        {"name":"armck","builder":true,"speed":40,"metal":110,"max_hp":600},
        {"name":"armrl","weapons":1,"air_range":600,"metal":100,"max_hp":500,"sight":300}]"#;
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{frame},"units":[{}],"enemies":{enemies},"defs":{}}}"#,
        units.join(","),
        defs.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn with_the_unit_memory_a_unit_stays_until_its_last_place_is_seen_without_it() {
    // `--unit-memory until_seen_gone` keeps an enemy unit at its last place past host.memory_s until one of our
    // finished units sees the place (its type's sight; none sent: host.building_check_elmos) in a state that does not
    // report it, or host.unit_memory_s passed; buildings follow the building memory.
    let pawn = r#"[{"id":12,"def":"armpw","team":1,"x":2000,"z":2000},{"id":10,"def":"armrl","team":1,"x":3000,"z":500}]"#;
    let far = vec![unit_json(5, "armpw", 100, 100)];
    let mk = |flag: bool| {
        let mut w = World::new(60, 60);
        w.unit_until_seen_gone = flag;
        w.update(&sight_state(1, 30, &far, pawn), &[]);
        w
    };
    let mut w = mk(true);
    w.update(&sight_state(2, 30 * 200, &far, "[]"), &[]);
    // The Pawn stays (minutes later, its place unseen); the tower follows the timed building memory (gone after 60 s).
    assert_eq!(remembered(&w), [12]);
    // Our Pawn 450 from the place (sight 400): kept; 350 from it: gone.
    let near = |d: i64| vec![unit_json(5, "armpw", 2000 - d, 2000)];
    w.update(&sight_state(3, 30 * 201, &near(450), "[]"), &[]);
    assert_eq!(remembered(&w), [12]);
    w.update(&sight_state(4, 30 * 202, &near(350), "[]"), &[]);
    assert!(remembered(&w).is_empty());
    // A unit without a sight sent sees host.building_check_elmos (250).
    let mut w = mk(true);
    let ck = |d: i64| vec![unit_json(6, "armck", 2000 - d, 2000)];
    w.update(&sight_state(2, 30 * 100, &ck(300), "[]"), &[]);
    assert_eq!(remembered(&w), [12]);
    w.update(&sight_state(3, 30 * 101, &ck(200), "[]"), &[]);
    assert!(remembered(&w).is_empty());
    // At most host.unit_memory_s.
    let mut w = mk(true);
    w.unit_memory = 100;
    w.update(&sight_state(2, 30 * 100, &far, "[]"), &[]);
    assert_eq!(remembered(&w), [12]);
    w.update(&sight_state(3, 30 * 102, &far, "[]"), &[]);
    assert!(remembered(&w).is_empty());
    // Off: forgotten after the 60-second memory.
    let mut w = mk(false);
    w.update(&sight_state(2, 30 * 61, &far, "[]"), &[]);
    assert_eq!(remembered(&w), [10, 12]);
    w.update(&sight_state(3, 30 * 62, &far, "[]"), &[]);
    assert!(remembered(&w).is_empty());
}

#[test]
fn the_second_cluster_set_groups_by_complete_linkage_and_reads_like_the_first() {
    // five spots 400 apart on a line; at 1,500 single linkage makes one cluster, complete linkage two ({0, 400} and
    // {800, 1200, 1600}: merging them would put 1,600 between two spots); the cluster queries read the second set's
    // clusters; cluster2_of; host.cluster2_elmos.
    let spots = r#","metal_spots":[{"x":100,"z":100,"worth":1,"free":true},{"x":500,"z":100,"worth":1,"free":true},{"x":900,"z":100,"worth":1,"free":true},{"x":1300,"z":100,"worth":1,"free":true},{"x":1700,"z":100,"worth":1,"free":true},{"x":5000,"z":3000,"worth":1,"free":true}]"#;
    let mut rt = runtime_build(
        "clusters2",
        NOTHING_BUILD,
        "[bar]\nthink_s = 1\n\n[host]\ncluster_elmos = 1500\n",
    );
    rt.think(&state_draw(
        1,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &[],
        spots,
    ));
    let set = |v: Vec<Val>| Val::Set(Arc::new(v));
    let c1 = |i| Val::Ent(binding::CLUSTER, i);
    let c2 = |i| Val::Ent(binding::CLUSTER, binding::CLUSTER2_BASE + i);
    assert_eq!(ask(&rt, binding::Q_CLUSTERS, &[]), set(vec![c1(0), c1(1)]));
    assert_eq!(
        ask(&rt, binding::Q_CLUSTERS2, &[]),
        set(vec![c2(0), c2(1), c2(2)])
    );
    assert_eq!(
        ask(&rt, binding::Q_CLUSTER_SPOTS, &[c2(0)]),
        set(vec![pt(100, 100), pt(500, 100)])
    );
    assert_eq!(
        ask(&rt, binding::Q_CLUSTER_SPOTS, &[c2(1)]),
        set(vec![pt(900, 100), pt(1300, 100), pt(1700, 100)])
    );
    assert_eq!(ask(&rt, binding::Q_CLUSTER_CENTRE, &[c2(1)]), pt(1300, 100));
    assert_eq!(ask(&rt, binding::Q_CLUSTER2_OF, &[pt(150, 900)]), c2(0));
    assert_eq!(ask(&rt, binding::Q_CLUSTER2_OF, &[pt(4000, 3000)]), c2(2));
    assert_eq!(
        ask(&rt, binding::Q_CLUSTER_NEIGHBOURS, &[c2(0)]),
        set(vec![c2(1), c2(2)])
    );
    // The first set's query answers with the first set's cluster.
    assert_eq!(ask(&rt, binding::Q_CLUSTER_OF, &[pt(1600, 100)]), c1(0));
    // The range is a parameter.
    let mut rt = runtime_build(
        "clusters2_range",
        NOTHING_BUILD,
        "[bar]\nthink_s = 1\n\n[host]\ncluster2_elmos = 1700\n",
    );
    rt.think(&state_draw(
        1,
        &[own_build(9, "armcom", (500, 500), (0, 0), "")],
        &[],
        spots,
    ));
    assert_eq!(rt.world.clusters2.len(), 2);
    // Ties merge the earlier pair: four spots 100 apart in a square of side 100, range 100: two clusters by rows.
    let sq = crate::world::clusters_complete(&[(0, 0), (100, 0), (0, 100), (100, 100)], 100_000);
    let groups: Vec<Vec<(i64, i64)>> = sq.iter().map(|c| c.spots.clone()).collect();
    assert_eq!(groups, [vec![(0, 0), (100, 0)], vec![(0, 100), (100, 100)]]);
}

#[test]
fn command_type_names_the_build_before_its_frame_exists() {
    // a constructor walking to its build (the bridge's jobs, no frame yet) builds that type; one building builds the
    // type of its frame; a factory makes its production's first unit; an idle unit nothing.
    let mut rt = runtime_build("ctype", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let walking = own_build(
        10,
        "armck",
        (1000, 1000),
        (1, 0),
        r#","jobs":[{"cmd":"build","def":"armlab","x":1500,"z":1500}]"#,
    );
    let lab = own_build(
        1,
        "armlab",
        (3000, 500),
        (2, 0),
        r#","production":[{"def":"armpw","n":1},{"def":"armck","n":1}]"#,
    );
    let idle = own_build(11, "armck", (2000, 2000), (0, 0), "");
    rt.think(&state_build(1, &[walking, lab, idle], &[], ""));
    let ty = |rt: &Runtime, n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    assert_eq!(
        ask(&rt, binding::Q_COMMAND_TYPE, &[Val::Ent(OWN, 10)]),
        ty(&rt, "armlab")
    );
    assert_eq!(
        ask(&rt, binding::Q_COMMAND_AT, &[Val::Ent(OWN, 10)]),
        pt(1500, 1500)
    );
    assert_eq!(
        ask(&rt, binding::Q_COMMAND_TYPE, &[Val::Ent(OWN, 1)]),
        ty(&rt, "armpw")
    );
    assert_eq!(
        ask(&rt, binding::Q_COMMAND_TYPE, &[Val::Ent(OWN, 11)]),
        Val::None
    );
}

#[test]
fn the_retreat_example_checks_and_runs() {
    // The retreat on `hurt` checks clean and marks a hurt constructor.
    let text = "binding bar {\n  fact retreating(own_unit);\n}\n\n\
                reaction start_retreat\n  on       hurt(U, D, E) at P\n  when     class_of(type_of(U)) = constructor and hp_share(U) < bar.retreat_share\n  do       mark retreating(U) for bar.retreat_s\n  within   1 thinks\n  priority P1\n";
    let mut rt = runtime_build(
        "readme20",
        text,
        "[bar]\nretreat_share = 0.8\nretreat_s = 5\n",
    );
    let us = [own_build(10, "armck", (900, 500), (0, 0), "")];
    let out = rt.think(&state_build(
        1,
        &us,
        &[],
        r#","hits":[{"unit":10,"damage":20,"frame":28}]"#,
    ));
    assert_eq!(out.record["reactions"][0]["rule"], "start_retreat");
    assert_eq!(rt.faults, 0);
}

#[test]
fn the_pull_is_read_and_falls_back_to_the_expense() {
    // The bridge's `pull` (granted or refused); where it is not sent, the expense.
    let mut rt = runtime_build("pull", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    let us = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    let res = r#","resources":{"metal":{"current":0,"storage":1000,"income":10,"expense":9.5,"pull":31.5},"energy":{"current":500,"storage":1000,"income":50,"expense":40}}"#;
    rt.think(&state_build(1, &us, &[], res));
    assert_eq!(ask(&rt, binding::Q_METAL_PULL, &[]), Val::Num(31_500));
    assert_eq!(ask(&rt, binding::Q_ENERGY_PULL, &[]), Val::Num(40_000));
}

/// A think whose full state has the given metal and energy income.
fn think_with_income(rt: &mut Runtime, seq: i64, metal: f64, energy: f64) {
    let us = [own_build(9, "armcom", (500, 500), (0, 0), "")];
    let res = format!(
        r#","resources":{{"metal":{{"current":0,"storage":1000,"income":{metal},"expense":1}},"energy":{{"current":500,"storage":1000,"income":{energy},"expense":1}}}}"#
    );
    rt.think(&state_build(seq, &us, &[], &res));
}

fn mean_of(rt: &Runtime, id: u16, n: i64) -> Val {
    ask(rt, id, &[Val::None, Val::Num(n)])
}

#[test]
fn the_mean_income_over_the_newest_samples() {
    let mut rt = runtime_build("mean21", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    // Incomes 1..=7 metal, 10..=70 energy: seven samples.
    for i in 1..=7 {
        think_with_income(&mut rt, i, i as f64, 10.0 * i as f64);
    }
    // The mean over 5 is of the newest five (3..=7): 5.
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 5_000),
        Val::Num(5_000)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_ENERGY_INCOME_MEAN, 5_000),
        Val::Num(50_000)
    );
    // N = 1 is the current income; N rounded: 2.4 -> 2 (6.5), 2.6 -> 3 (6).
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 1_000),
        Val::Num(7_000)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 2_400),
        Val::Num(6_500)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 2_600),
        Val::Num(6_000)
    );
    // Fewer samples than N: the mean of those (1..=7: 4); N = 0 reads as 1.
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 30_000),
        Val::Num(4_000)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 0),
        Val::Num(7_000)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_ENERGY_INCOME_MEAN, 100_000),
        Val::Num(40_000)
    );
}

#[test]
fn the_mean_income_keeps_sixty_samples_and_micro_states_add_none() {
    let mut rt = runtime_build("mean21b", NOTHING_BUILD, "[bar]\nthink_s = 1\n");
    // No sample yet: the current income (none: 0).
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 5_000),
        Val::Num(0)
    );
    for i in 1..=100 {
        think_with_income(&mut rt, i, i as f64, 2.0 * i as f64);
    }
    assert_eq!(rt.world.income_samples.len(), 60);
    // N = 100 clamps to 60: the newest 60 are 41..=100, mean 70.5.
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 100_000),
        Val::Num(70_500)
    );
    assert_eq!(
        mean_of(&rt, binding::Q_ENERGY_INCOME_MEAN, 100_000),
        Val::Num(141_000)
    );
    // A micro state carries no resources and adds no sample.
    let st = micro_msg("micro", 101, 3_003, &[], &[], "");
    rt.world.update_micro(&st);
    assert_eq!(rt.world.income_samples.len(), 60);
    assert_eq!(
        mean_of(&rt, binding::Q_METAL_INCOME_MEAN, 1_000),
        Val::Num(100_000)
    );
}

#[test]
fn a_states_later_fields_are_read_and_the_config_names_the_widgets() {
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"resources":{"metal":{"current":1,"storage":2,"income":3,"expense":4,"pull":5}},"units":[{"id":1,"def":"armlab","states":{"wait":1,"autorepair":3,"cloak":1,"cloaked":0}}],"enemies":[{"id":7,"def":"brute","team":1,"x":1,"z":2,"svx":3.5,"svz":-4}],"defs":[{"name":"armpw","sight":429}]}"#;
    let Msg::State(st) = protocol::parse(line).unwrap() else {
        panic!("a state")
    };
    assert_eq!(st.metal.pull, Some(5.0));
    assert_eq!(st.energy.pull, None);
    let s = st.units[0].states.unwrap();
    assert_eq!((s.wait, s.auto_repair), (Some(true), Some(3)));
    // the cloak wish and whether it is cloaked
    assert_eq!((s.cloak, s.cloaked), (Some(true), Some(false)));
    assert_eq!(
        (st.enemies[0].svel, st.enemies[0].vel),
        (Some((3.5, -4.0)), None)
    );
    assert_eq!(st.defs[0].sight, 429.0);
    let c: serde_json::Value =
        serde_json::from_str(&config_of("widgets", None, &["all".to_string()])).unwrap();
    assert_eq!(c["widgets_off"], serde_json::json!(["all"]));
    let c: serde_json::Value = serde_json::from_str(&config_of("widgets", None, &[])).unwrap();
    assert!(c.get("widgets_off").is_none());
}

// ---------------------------------------------------------------- the owner table

const OWNERS: &str = "binding bar {\n  enum z_owner { z_press, z_reserve };\n  enum m_mission { m_gather };\n}\n\n\
query loose: set(own_unit) = {U in own(combat) : squad_of(U) = none}\n\
rule gather \"loose fighters form the gathering squad or join it\"\n  scope    any\n  do       squad_form(units: loose, mission: m_gather) if count(squads()) = 0 and count(loose) > 0;\n           squad_join(squad: Q, unit: loose) for Q in squads() if count(loose) > 0\n  priority P2\n\n\
query far: set(own_unit) = {U in own(combat) : dist(pos(U), my_start(self)) > bar.far_elmos}\n\
rule press \"the far units are the press's\"\n  scope    any\n  when     count(far) > 0\n  claims   unit(far, as: z_press)\n  do       fight_to(unit: U, to: away_from(pos(U), my_start(self), bar.step_elmos)) for U in far\n  priority P0\n\n\
query reserve: set(own_unit) = {U in own(combat) : free_for(U, z_reserve)}\n\
rule hold \"the reserve holds the start\"\n  scope    any\n  each     U in reserve\n  claims   unit(U, as: z_reserve, hold: bar.keep_s)\n  do       move_to(unit: U, to: my_start(self))\n  priority P2\n\n\
rule wander \"every unit walks away from the start\"\n  scope    any\n  do       move_to(unit: U, to: away_from(pos(U), my_start(self), bar.step_elmos)) for U in own(combat)\n  priority P3\n";

const OWNERS_PARAMS: &str =
    "[bar]\nfar_elmos = 2000\nkeep_s = 1\nstep_elmos = 100\n[host]\nowners = 1\n";

/// The handover lines of a think, as (unit, from, to, why).
fn handovers(out: &crate::runtime::ThinkOut) -> Vec<(i64, String, String, String)> {
    out.inputs
        .iter()
        .filter(|v| v["t"] == "handover")
        .map(|v| {
            (
                v["unit"].as_i64().unwrap(),
                v["from"].as_str().unwrap().to_string(),
                v["to"].as_str().unwrap().to_string(),
                v["why"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn ho(unit: i64, from: &str, to: &str, why: &str) -> (i64, String, String, String) {
    (unit, from.into(), to.into(), why.into())
}

#[test]
fn the_owner_table_gives_each_unit_one_owner_a_higher_priority_takes_it_and_every_change_is_a_handover(
) {
    let mut rt = runtime_build("owners", OWNERS, OWNERS_PARAMS);
    assert!(rt.world.owners.on);
    let reserve = "claim z_reserve (hold P2)";
    let press = "claim z_press (press P0)";
    // 0:01: the reserve claims both Pawns; the squad the gathering rule formed earlier in the think lets them go at
    // the think's end; the lower rule's orders to them are refused.
    let near = [pawn_squad(101, 1000), pawn_squad(102, 1100)];
    let out = rt.think(&state_draw(1, &near, &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(
        handovers(&out),
        [
            ho(101, "free", reserve, "claimed"),
            ho(102, "free", reserve, "claimed"),
            ho(101, "group 1 (m_gather)", reserve, "claimed"),
            ho(102, "group 1 (m_gather)", reserve, "claimed"),
        ]
    );
    assert!(rt.world.squads.is_empty(), "{}", out.record["squads"]);
    assert_eq!(rec_orders(&out.record, "hold").len(), 2);
    assert!(rec_orders(&out.record, "wander").is_empty());
    assert_eq!(decision(&out.record, "wander")["outcome"], "refused");
    assert_eq!(
        ask(&rt, binding::Q_OWNER_OF, &[Val::Ent(OWN, 101)]),
        query_enum(&rt, "z_reserve")
    );
    // owned_by is never none (a text's filter and `not` read it)
    assert_eq!(
        ask(
            &rt,
            binding::Q_OWNED_BY,
            &[Val::Ent(OWN, 101), query_enum(&rt, "z_reserve")]
        ),
        Val::Bool(true)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_OWNED_BY,
            &[Val::Ent(OWN, 101), query_enum(&rt, "z_press")]
        ),
        Val::Bool(false)
    );
    // 0:02: 102 walked far: the press (P0) takes it from the reserve (P2); the reserve's firing for it is refused, the
    // squad command moves no claimed unit.
    let moved = [
        pawn_squad(101, 1000),
        own_build(102, "armpw", (3000, 1000), (0, 0), ""),
    ];
    let out = rt.think(&state_draw(2, &moved, &[], ""));
    assert_eq!(
        handovers(&out),
        [ho(102, reserve, press, "priority P0 over P2")]
    );
    assert_eq!(rec_orders(&out.record, "press").len(), 1);
    assert_eq!(rec_orders(&out.record, "hold").len(), 1);
    assert_eq!(decision(&out.record, "gather")["outcome"], "refused");
    assert!(rt.world.squads.is_empty());
    assert_eq!(
        ask(&rt, binding::Q_OWNER_PRIORITY, &[Val::Ent(OWN, 102)]),
        Val::Num(0)
    );
    // 0:03: back near the start, 102 is still the press's (its claim holds through this think): the reserve does not
    // take it (a lower priority) and the lower rule's order is refused.
    let out = rt.think(&state_draw(3, &near, &[], ""));
    assert!(handovers(&out).is_empty(), "{:?}", handovers(&out));
    assert_eq!(
        ask(&rt, binding::Q_OWNER_OF, &[Val::Ent(OWN, 102)]),
        query_enum(&rt, "z_press")
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_FREE_FOR,
            &[Val::Ent(OWN, 102), query_enum(&rt, "z_reserve")]
        ),
        Val::Bool(false)
    );
    // 0:04: the press's claim ran out: free, the gathering rule (written first) puts it into a new squad and the reserve
    // claims it again, so it leaves that squad at the think's end.
    let out = rt.think(&state_draw(4, &near, &[], ""));
    assert_eq!(
        handovers(&out),
        [
            ho(102, press, "free", "lapsed"),
            ho(102, "free", reserve, "claimed"),
            ho(102, "group 2 (m_gather)", reserve, "claimed")
        ]
    );
    assert_eq!(
        ask(&rt, binding::Q_FREE, &[Val::Ent(OWN, 102)]),
        Val::Bool(false)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_FREE_FOR,
            &[Val::Ent(OWN, 102), query_enum(&rt, "z_press")]
        ),
        Val::Bool(true)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_FREE_FOR,
            &[Val::Ent(OWN, 102), query_enum(&rt, "z_reserve")]
        ),
        Val::Bool(true)
    );
    assert_eq!(
        ask(&rt, binding::Q_OWNED_S, &[Val::Ent(OWN, 101)]),
        Val::Num(3000)
    );
    let s = rt.world.owners.stats_json();
    assert_eq!(
        (
            s["taken"].as_u64(),
            s["lapsed"].as_u64(),
            s["released"].as_u64()
        ),
        (Some(1), Some(1), Some(3))
    );
    assert!(s["orders_refused"].as_u64().unwrap() >= 6, "{s}");
    assert_eq!(rt.faults, 0);
}

// ---------------------------------------------------------------- a task's tag has its task's priority

/// The texts of `a_tasks_member_tag_has_the_tasks_priority_for_free_for`: a P0 tactic whose members carry `t_a`
/// (where `with_tag`), no rule claims `t_a`; 101 is held by a P2 rule, 102 by a P0 rule.
fn task_tag_text(with_tag: bool) -> String {
    let tag = if with_tag { " as: t_a" } else { "" };
    format!(
        "binding bar {{\n  enum z_owner {{ t_a, z_p0, z_p2 }};\n  fact idle_army(point);\n{CLASSES_NONE}}}\n\n\
query tt_near: set(own_unit) = {{U in own(combat) : dist(pos(U), my_start(self)) < bar.near_elmos}}\n\
query tt_far: set(own_unit) = {{U in own(combat) : dist(pos(U), my_start(self)) > bar.far_elmos}}\n\n\
rule tt_hold_lo \"the near unit is held at P2\"\n  scope    any\n  each     U in tt_near\n  claims   unit(U, as: z_p2, hold: bar.keep_s)\n  do       move_to(unit: U, to: my_start(self))\n  priority P2\n\n\
rule tt_hold_hi \"the far unit is held at P0\"\n  scope    any\n  each     U in tt_far\n  claims   unit(U, as: z_p0, hold: bar.keep_s)\n  do       move_to(unit: U, to: my_start(self))\n  priority P0\n\n\
rule tt_nothing \"orders nothing and answers the unspent stores\"\n  scope    any\n  when     now() < 0 and unspent(metal) and unspent(energy)\n  do       mark idle_army(my_start(self)) for bar.think_s\n  priority P3\n\n\
rule tt_start \"start the P0 tactic at our start\"\n  scope    any\n  do       start tt_p(my_start(self)) if ended_s(tt_p, my_start(self)) = none\n  priority P2\n\n\
strategy tt_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {{}}\n  spend    metal above metal_cap(self) for bar.think_s\n  spend    energy above energy_cap(self) for bar.think_s\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign tt_army for self\n\n\
campaign tt_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic tt_p for started\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic tt_p(P: point) \"a P0 tactic whose members carry t_a\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  priority P0\n  wants    main_group: 1 own_unit{tag}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess\n    continue while count(own(combat)) > 0\n"
    )
}

const TASK_TAG_PARAMS: &str =
    "[bar]\nroot_s = 1\nthink_s = 1\nnear_elmos = 1000\nfar_elmos = 2000\nkeep_s = 1\nstep_elmos = 100\n[host]\nowners = 1\nhandover = 1\ntasks = 1\n";

#[test]
fn a_tasks_member_tag_has_the_tasks_priority_for_free_for() {
    // `t_a` is claimed by no rule; the P0 tactic's `wants ... as: t_a` gives the tag P0, so a unit held at P2 reads
    // free for it and one held at P0 does not. Without the tactic's `as:` the tag has no priority (P4) and neither
    // reads free.
    let run = |tag: &str, with_tag: bool| {
        let mut rt = runtime_build(tag, &task_tag_text(with_tag), TASK_TAG_PARAMS);
        let units = [pawn_squad(101, 1000), pawn_squad(102, 3000)];
        let out = rt.think(&state_draw(1, &units, &[], ""));
        assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
        // the situation itself: 101 held by the P2 rule, 102 by the P0 rule
        assert_eq!(
            ask(&rt, binding::Q_OWNER_OF, &[Val::Ent(OWN, 101)]),
            query_enum(&rt, "z_p2")
        );
        assert_eq!(
            ask(&rt, binding::Q_OWNER_OF, &[Val::Ent(OWN, 102)]),
            query_enum(&rt, "z_p0")
        );
        assert_eq!(
            ask(&rt, binding::Q_OWNER_PRIORITY, &[Val::Ent(OWN, 101)]),
            Val::Num(2000)
        );
        assert_eq!(
            ask(&rt, binding::Q_OWNER_PRIORITY, &[Val::Ent(OWN, 102)]),
            Val::Num(0)
        );
        let t_a = query_enum(&rt, "t_a");
        let free_for = |u: i64| ask(&rt, binding::Q_FREE_FOR, &[Val::Ent(OWN, u), t_a.clone()]);
        (free_for(101), free_for(102))
    };
    assert_eq!(
        run("tasktag_with", true),
        (Val::Bool(true), Val::Bool(false))
    );
    assert_eq!(
        run("tasktag_without", false),
        (Val::Bool(false), Val::Bool(false))
    );
}

const GROUPS: &str = "binding bar {\n  enum m_mission { m_gather, m_guard };\n}\n\n\
rule start \"the Pawns near the start form a squad\"\n  scope    any\n  do       squad_form(units: {U in own(combat) : dist(pos(U), my_start(self)) < bar.near_elmos}, mission: m_gather) if count(squads()) = 0\n  priority P2\n\n\
rule split \"a gathering squad of two splits its first unit off as a guard\"\n  scope    any\n  do       squad_split(squad: Q, unit: first(squad_units(Q)), mission: m_guard) for Q in squads_with(m_gather) if count(squads_with(m_guard)) = 0 and count(squad_units(Q)) > 1\n  priority P2\n\n\
rule attach \"a unit in no group is attached to the gathering squad\"\n  scope    any\n  do       squad_attach(squad: Q, unit: {U in own(combat) : group_of(U) = none}) for Q in squads_with(m_gather) if count({U in own(combat) : group_of(U) = none}) > 0\n  priority P3\n";

#[test]
fn groups_split_with_their_lineage_attach_units_they_do_not_own_and_a_mission_priority_owns_the_members(
) {
    let mut rt = runtime_build(
        "groups",
        GROUPS,
        "[bar]\nnear_elmos = 800\n[host]\nowners = 1\ngroup_prio_m_guard = 1\n",
    );
    let three = [
        pawn_squad(101, 1000),
        pawn_squad(102, 1100),
        pawn_squad(103, 1200),
    ];
    rt.think(&state_draw(1, &three, &[], ""));
    let squads: Vec<(i64, Vec<i64>)> = squad_units(&rt);
    assert_eq!(squads.len(), 1, "{squads:?}");
    let first = squads[0].0;
    let out = rt.think(&state_draw(2, &three, &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let guard = rt
        .world
        .squads
        .by_id
        .iter()
        .find(|(_, s)| s.mission == query_enum(&rt, "m_guard"))
        .map(|(i, _)| *i);
    let guard = guard.expect("a guard squad split off");
    assert_eq!(rt.world.squads.get(guard).unwrap().parent, Some(first));
    let g = Val::Ent(binding::SQUAD, guard);
    assert_eq!(
        ask(&rt, binding::Q_GROUP_PARENT, &[g.clone()]),
        Val::Ent(binding::SQUAD, first)
    );
    assert_eq!(
        ask(&rt, binding::Q_GROUP_PRIORITY, &[g.clone()]),
        Val::Num(1000)
    );
    let member = rt.world.squads.get(guard).unwrap().units[0];
    // the guard's mission has a priority: it owns its member (owner_of reads its mission)
    assert_eq!(
        ask(&rt, binding::Q_OWNER_OF, &[Val::Ent(OWN, member)]),
        query_enum(&rt, "m_guard")
    );
    assert_eq!(
        ask(&rt, binding::Q_OWNER_PRIORITY, &[Val::Ent(OWN, member)]),
        Val::Num(1000)
    );
    // an attached unit counts with its group, owned by nobody (103 stood too far to join; attached at 0:03: the split
    // claimed squad 1 at 0:02)
    let out = rt.think(&state_draw(3, &three, &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(
        ask(&rt, binding::Q_GROUP_OF, &[Val::Ent(OWN, 103)]),
        Val::Ent(binding::SQUAD, first)
    );
    assert_eq!(
        ask(&rt, binding::Q_SQUAD_OF, &[Val::Ent(OWN, 103)]),
        Val::None
    );
    assert_eq!(
        ask(&rt, binding::Q_FREE, &[Val::Ent(OWN, 103)]),
        Val::Bool(true)
    );
    assert_eq!(
        ask(
            &rt,
            binding::Q_GROUP_ATTACHED,
            &[Val::Ent(binding::SQUAD, first)]
        ),
        Val::Set(Arc::new(vec![Val::Ent(OWN, 103)]))
    );
    assert_eq!(rt.faults, 0);
}

#[test]
fn a_claim_with_no_order_in_its_think_is_granted() {
    // A form that claims its units a think before it orders them (or never does) still owns them.
    let text = "binding bar {\n  enum z_owner { z_watch };\n}\n\n\
rule watch \"every unit is watched, ordered only when a switch is on\"\n  scope    any\n  claims   unit(own(combat), as: z_watch)\n  do       stop(unit: U) for U in own(combat) if bar.order_on > 0\n  priority P1\n";
    let mut rt = runtime_build(
        "claim_only",
        text,
        "[bar]\norder_on = 0\n[host]\nowners = 1\n",
    );
    let out = rt.think(&state_draw(1, &[pawn_squad(101, 1000)], &[], ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(decision(&out.record, "watch")["reason"], "claims");
    assert_eq!(
        ask(
            &rt,
            binding::Q_OWNED_BY,
            &[Val::Ent(OWN, 101), query_enum(&rt, "z_watch")]
        ),
        Val::Bool(true)
    );
}

fn hello_with(extra: &str) -> crate::protocol::Hello {
    let line = format!(
        r#"{{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.13.1","map_size":[6144,4096],"team":0,"ally_team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,"start_positions":[{{"x":100,"z":100}}],"start":{{"x":100,"z":100}},"wind":{{"min":3,"max":16}}{extra}}}"#
    );
    match protocol::parse(&line).expect("a hello") {
        Msg::Hello(h) => h,
        other => panic!("a hello, not {other:?}"),
    }
}

fn state_with(defs: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":1,"frame":0,"units":[],"enemies":[],"defs":{defs},"events":[]}}"#
    );
    match protocol::parse(&line).expect("a state") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn tidal_generator_yields_tidal_times_the_maps_strength_and_is_an_energy_maker() {
    // A tidal generator's yield is its rating times the map's tidal strength, added to its constant and wind
    // generation; with tidal generation alone it is an energy maker.
    let mut w = World::new(60, 60);
    w.hello(&hello_with(r#","tidal":14"#));
    let st = state_with(
        r#"[{"name":"twind","wind":25,"metal":40,"max_hp":300},{"name":"ttide","tidal":1,"metal":90,"max_hp":400},{"name":"ttide2","tidal":2,"energy_make":5,"wind":25,"metal":90,"max_hp":400},{"name":"tsolar","energy_make":20,"metal":40,"max_hp":300}]"#,
    );
    w.update(&st, &[]);
    let ty = |n: &str| w.type_of_name(n).unwrap();
    // Wind at the map mean (9.5), capped by the rating.
    assert_eq!(w.energy_yield(ty("twind")), 9.5);
    // Tidal alone: 1 x 14; with constant and wind: 5 + 9.5 + 2 x 14.
    assert_eq!(w.energy_yield(ty("ttide")), 14.0);
    assert_eq!(w.energy_yield(ty("ttide2")), 42.5);
    assert_eq!(w.energy_yield(ty("tsolar")), 20.0);
    assert_eq!(w.types[ty("ttide")].class, Class::EnergyMaker);
    assert_eq!(w.types[ty("ttide2")].class, Class::EnergyMaker);
    // Through the binding query too.
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let yield_of = |n: &str| {
        ctx.query(binding::Q_ENERGY_YIELD, &[Val::Ent(TYPE, ty(n) as i64)])
            .unwrap()
    };
    assert_eq!(yield_of("ttide"), Val::Num(14_000));
    assert_eq!(yield_of("ttide2"), Val::Num(42_500));
    assert_eq!(
        ctx.query(binding::Q_CLASS_OF, &[Val::Ent(TYPE, ty("ttide") as i64)])
            .unwrap(),
        enums.by_class[&Class::EnergyMaker].clone()
    );
    // A hello without a tidal strength and definitions without a tidal rating: the constant and the wind's part alone.
    let mut w2 = World::new(60, 60);
    w2.hello(&hello_with(""));
    let st2 = state_with(
        r#"[{"name":"twind","wind":25,"metal":40,"max_hp":300},{"name":"tsolar","energy_make":20,"metal":40,"max_hp":300}]"#,
    );
    w2.update(&st2, &[]);
    assert_eq!(w2.energy_yield(w2.type_of_name("twind").unwrap()), 9.5);
    assert_eq!(
        w2.types[w2.type_of_name("twind").unwrap()].class,
        Class::EnergyMaker
    );
    assert_eq!(w2.energy_yield(w2.type_of_name("tsolar").unwrap()), 20.0);
}

#[test]
fn water_only_weapons_are_split_from_ground_range_and_dps() {
    // Weapons that hit only targets in the water (torpedoes, depth charges) stand in water_range / water_dps, not in
    // ground_range / dps (or ground_weapons). A type with both kinds of weapon reads the ground figures from its ground
    // weapon and the water figures from its water weapon.
    let defs = r#"[
      {"name":"eel","speed":66,"weapons":1,"ground_weapons":0,"range":500,"ground_range":0,"air_range":0,"dps":0,"water_range":500,"water_dps":85.5,"metal":440,"max_hp":840},
      {"name":"harpoon","weapons":1,"ground_weapons":0,"range":500,"ground_range":0,"air_range":0,"dps":0,"water_range":500,"water_dps":186.7,"metal":170,"max_hp":1300},
      {"name":"corsair","speed":67,"weapons":2,"ground_weapons":1,"range":700,"ground_range":700,"air_range":0,"dps":146.9,"water_range":400,"water_dps":112.5,"metal":880,"max_hp":3700},
      {"name":"pawn","speed":80,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":180,"dps":90,"water_range":0,"water_dps":0,"metal":54,"max_hp":300}]"#;
    let mut w = World::new(60, 60);
    w.hello(&hello_with(""));
    w.update(&state_with(defs), &[]);
    let ty = |n: &str| w.type_of_name(n).unwrap();
    // Torpedo-only: no ground range or damage, full water range and damage.
    for n in ["eel", "harpoon"] {
        let d = &w.types[ty(n)].def;
        assert_eq!(d.ground_range, 0.0, "{n} ground_range");
        assert_eq!(d.dps, 0.0, "{n} dps");
        assert_eq!(d.ground_weapons, 0, "{n} ground_weapons");
        assert_eq!(d.water_range, 500.0, "{n} water_range");
        assert!(d.water_dps > 0.0, "{n} water_dps");
    }
    // Both kinds: ground from the gun, water from the charge.
    let d = &w.types[ty("corsair")].def;
    assert_eq!(d.ground_range, 700.0);
    assert_eq!(d.ground_weapons, 1);
    assert_eq!(d.water_range, 400.0);
    assert!(d.dps > 0.0 && d.water_dps > 0.0);
    assert!((d.dps + d.water_dps - 259.4).abs() < 1.0);
    assert_eq!(d.range, 700.0);
    // A ground type: no water figures.
    let d = &w.types[ty("pawn")].def;
    assert_eq!((d.ground_range, d.water_range), (180.0, 0.0));
    assert_eq!((d.dps, d.water_dps), (90.0, 0.0));
    // Through the binding fields too.
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let field = |n: &str, id: u16| ctx.field(&Val::Ent(TYPE, ty(n) as i64), id).unwrap();
    assert_eq!(field("eel", binding::F_GROUND_RANGE), Val::Num(0));
    assert_eq!(field("eel", binding::F_DPS), Val::Num(0));
    assert_eq!(field("eel", binding::F_WATER_RANGE), Val::Num(500_000));
    assert_eq!(field("eel", binding::F_WATER_DPS), Val::Num(85_500));
    assert_eq!(field("corsair", binding::F_GROUND_RANGE), Val::Num(700_000));
    assert_eq!(field("corsair", binding::F_WATER_RANGE), Val::Num(400_000));
    assert_eq!(field("pawn", binding::F_WATER_RANGE), Val::Num(0));
    assert_eq!(field("pawn", binding::F_WATER_DPS), Val::Num(0));
    // A definition without the water fields: its ground figures stand as sent (the host cannot tell a torpedo from a
    // ground weapon there).
    let st_old = state_with(
        r#"[{"name":"eelold","speed":66,"weapons":1,"ground_weapons":1,"range":500,"ground_range":500,"dps":85.5,"metal":440,"max_hp":840}]"#,
    );
    let mut w2 = World::new(60, 60);
    w2.hello(&hello_with(""));
    w2.update(&st_old, &[]);
    let d = &w2.types[w2.type_of_name("eelold").unwrap()].def;
    assert_eq!((d.ground_range, d.dps), (500.0, 85.5));
    assert_eq!((d.water_range, d.water_dps), (0.0, 0.0));
}

#[test]
fn water_depth_fields_read_through_the_binding_fields() {
    // A definition's water depths it may stand in (`min_water_depth`, `max_water_depth` in elmos; none where not sent).
    let defs = r#"[
      {"name":"sy","metal":450,"max_hp":2900,"min_water_depth":30,"max_water_depth":10000000},
      {"name":"hp","metal":670,"max_hp":2900,"min_water_depth":-10000000,"max_water_depth":0},
      {"name":"tide","metal":90,"max_hp":400,"min_water_depth":20},
      {"name":"pawn","metal":54,"max_hp":300,"speed":80,"weapons":1,"ground_weapons":1,"range":180}]"#;
    let mut w = World::new(60, 60);
    w.hello(&hello_with(""));
    w.update(&state_with(defs), &[]);
    let ty = |n: &str| w.type_of_name(n).unwrap();
    assert_eq!(w.types[ty("sy")].def.min_water_depth, Some(30.0));
    assert_eq!(w.types[ty("hp")].def.max_water_depth, Some(0.0));
    assert_eq!(w.types[ty("tide")].def.min_water_depth, Some(20.0));
    assert_eq!(w.types[ty("tide")].def.max_water_depth, None);
    assert_eq!(w.types[ty("pawn")].def.min_water_depth, None);
    // Through the binding fields too.
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let field = |n: &str, id: u16| ctx.field(&Val::Ent(TYPE, ty(n) as i64), id).unwrap();
    assert_eq!(field("sy", binding::F_MIN_WATER_DEPTH), Val::Num(30_000));
    assert_eq!(
        field("sy", binding::F_MAX_WATER_DEPTH),
        Val::Num(10_000_000_000)
    );
    assert_eq!(field("hp", binding::F_MAX_WATER_DEPTH), Val::Num(0));
    assert_eq!(
        field("hp", binding::F_MIN_WATER_DEPTH),
        Val::Num(-10_000_000_000)
    );
    assert_eq!(field("tide", binding::F_MIN_WATER_DEPTH), Val::Num(20_000));
    assert_eq!(field("tide", binding::F_MAX_WATER_DEPTH), Val::None);
    assert_eq!(field("pawn", binding::F_MIN_WATER_DEPTH), Val::None);
    assert_eq!(field("pawn", binding::F_MAX_WATER_DEPTH), Val::None);
}

// ---------------------------------------------------------------- the owners and the game's refusals

const GIVEBACK: &str = "binding bar {\n  enum z_owner { z_reserve };\n}\n\n\
query reserve: set(own_unit) = {U in own(combat) : free_for(U, z_reserve)}\n\
rule hold \"the reserve holds the start\"\n  scope    any\n  each     U in reserve\n  claims   unit(U, as: z_reserve, hold: bar.keep_s)\n  do       move_to(unit: U, to: my_start(self))\n  priority P2\n\n\
rule wander \"every unit walks away from the start\"\n  scope    any\n  do       move_to(unit: U, to: away_from(pos(U), my_start(self), bar.step_elmos)) for U in own(combat)\n  priority P3\n";

/// The bridge's refusal of the last think's first order (to unit 101), as the game sends it a state later.
const REFUSED_101: &str = r#","events":[{"type":"order_rejected","order":1,"unit":101,"cmd":"move","reason":"the game dropped the order"}]"#;

fn giveback_run(
    tag: &str,
    params: &str,
) -> Vec<(Vec<(i64, String, String, String)>, usize, usize)> {
    let mut rt = runtime_build(tag, GIVEBACK, params);
    let near = [pawn_squad(101, 1000)];
    (1..=4)
        .map(|s| {
            let out = rt.think(&state_draw(
                s,
                &near,
                &[],
                if s > 1 { REFUSED_101 } else { "" },
            ));
            assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
            (
                handovers(&out),
                rec_orders(&out.record, "hold").len(),
                rec_orders(&out.record, "wander").len(),
            )
        })
        .collect()
}

#[test]
fn without_the_give_back_the_owner_keeps_a_unit_whatever_the_game_refuses() {
    // the owner orders it every think
    let run = giveback_run(
        "giveback_off",
        "[bar]\nkeep_s = 1\nstep_elmos = 100\n[host]\nowners = 1\n",
    );
    assert_eq!(
        run[0].0,
        [ho(101, "free", "claim z_reserve (hold P2)", "claimed")]
    );
    for (i, (h, hold, wander)) in run.iter().enumerate().skip(1) {
        assert!(h.is_empty(), "think {}: {h:?}", i + 1);
        assert_eq!((*hold, *wander), (1, 0), "think {}", i + 1);
    }
}

// ---------------------------------------------------------------- cloaked units and nuclear missiles

/// The Sharpshooter (it can cloak) and the Pawn (it cannot).
const CLOAK_DEFS: &str = r#"{"name":"armsnipe","speed":42,"weapons":1,"ground_weapons":1,"ground_range":900,"metal":680,"max_hp":560},
{"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"ground_range":180,"metal":54,"max_hp":300}"#;

#[test]
fn cloak_is_a_state_order_and_not_set_again() {
    // `cloak` changes no queue and claims only the cloak, is refused for a type that cannot cloak, and is not sent
    // again while the bridge reports the wish.
    let on = "rule hide \"the fighters cloak\"\n  scope    any\n  do       cloak(unit: U, active: 1) for U in own(combat)\n  priority P2\n\n\
              rule walk \"the fighters walk home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(combat)\n  priority P3\n";
    let mut rt = runtime_build("cloak", on, "[bar]\n");
    let us = |states: &str| {
        format!(
            "{},{}",
            own_build(10, "armsnipe", (2000, 2000), (0, 0), states),
            own_build(11, "armpw", (2100, 2000), (0, 0), "")
        )
    };
    let out = rt.think(&navy_state(30, CLOAK_DEFS, &us(""), ""));
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert!(st.contains(&(10, "cloak", Some(1))), "{st:?}");
    assert!(st.contains(&(10, "move", None)), "{st:?}");
    assert!(st.contains(&(11, "move", None)), "{st:?}");
    assert!(!st.iter().any(|o| o.0 == 11 && o.1 == "cloak"), "{st:?}");
    assert!(
        out.record.to_string().contains("armpw cannot cloak"),
        "{}",
        out.record["decisions"]
    );
    let c = out.orders.iter().find(|o| o.cmd == "cloak").unwrap();
    assert!(!c.queue && c.to_json()["state"] == 1);
    let reported = us(r#","states":{"cloak":1,"cloaked":0}"#);
    let out = rt.think(&navy_state(60, CLOAK_DEFS, &reported, ""));
    assert!(
        !out.orders.iter().any(|o| o.cmd == "cloak"),
        "{:?}",
        out.orders
    );
    // `active: 0` on the same state uncloaks.
    let off = "rule show \"the fighters uncloak\"\n  scope    any\n  do       cloak(unit: U, active: 0) for U in own(combat)\n  priority P2\n";
    let mut rt = runtime_build("uncloak", off, "[bar]\n");
    let out = rt.think(&navy_state(30, CLOAK_DEFS, &reported, ""));
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert_eq!(st, [(10, "cloak", Some(0))], "{}", out.record["decisions"]);
}

#[test]
fn cloak_states_are_read_and_kept() {
    // `wants_cloak` and `cloaked` from the states, kept while a later state carries none; false for a unit without
    // them.
    let text = "rule see \"a cloaked fighter walks home\"\n  scope    any\n  do       move_to(unit: U, to: my_start(self)) for U in own(combat) if wants_cloak(U) and cloaked(U)\n  priority P2\n";
    let mut rt = runtime_build("cloakread", text, "[bar]\n");
    let us = |states: &str| {
        format!(
            "{},{}",
            own_build(10, "armsnipe", (2000, 2000), (0, 0), states),
            own_build(11, "armpw", (2100, 2000), (0, 0), "")
        )
    };
    let (a, b) = ([Val::Ent(OWN, 10)], [Val::Ent(OWN, 11)]);
    rt.think(&navy_state(
        30,
        CLOAK_DEFS,
        &us(r#","states":{"cloak":1,"cloaked":0}"#),
        "",
    ));
    assert_eq!(ask(&rt, binding::Q_WANTS_CLOAK, &a), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_CLOAKED, &a), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_WANTS_CLOAK, &b), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_CLOAKED, &b), Val::Bool(false));
    // A later state without `states` keeps both.
    rt.think(&navy_state(60, CLOAK_DEFS, &us(""), ""));
    assert_eq!(ask(&rt, binding::Q_WANTS_CLOAK, &a), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_CLOAKED, &a), Val::Bool(false));
    // `cloaked` turns true and leaves the wish.
    let out = rt.think(&navy_state(
        90,
        CLOAK_DEFS,
        &us(r#","states":{"cloaked":1}"#),
        "",
    ));
    assert_eq!(ask(&rt, binding::Q_CLOAKED, &a), Val::Bool(true));
    assert_eq!(ask(&rt, binding::Q_WANTS_CLOAK, &a), Val::Bool(true));
    assert_eq!(cmd_orders(&out.orders, "move").len(), 1, "{:?}", out.orders);
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
}

/// An anti-nuke (a launcher) and a nuclear silo, the silo with the reach the game reports.
const NUKE_DEFS: &str = r#"{"name":"armamd","weapons":1,"ground_weapons":1,"ground_range":72000,"range":72000,"metal":1200,"max_hp":3000},
{"name":"armsilo","weapons":1,"ground_weapons":1,"ground_range":72000,"range":72000,"metal":8100,"max_hp":5000}"#;

#[test]
fn stockpile_order() {
    // A state order with `state` N, not sent while the launcher holds N (ready and queued), has N ready with none
    // queued, or was asked the same N within 3 s; it enters no queue.
    let text = "rule keep \"the launchers keep three missiles\"\n  scope    any\n  do       stockpile(unit: S, count: bar.want) for S in own(defence)\n  priority P2\n";
    let amd = |stock: &str| {
        own_build(
            10,
            "armamd",
            (2000, 2000),
            (0, 0),
            &format!(r#","stock":{stock}"#),
        )
    };
    let run = |tag: &str, stock: &str| {
        let mut rt = runtime_build(tag, text, "[bar]\nwant = 3\n");
        let out = rt.think(&navy_state(30, NUKE_DEFS, &amd(stock), ""));
        assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
        (rt, out)
    };
    let (mut rt, out) = run("stock_low", "[0,20]");
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert_eq!(
        st,
        [(10, "stockpile", Some(3))],
        "{}",
        out.record["decisions"]
    );
    assert_eq!(out.orders[0].to_json()["state"], 3);
    assert!(!out.orders[0].queue);
    assert!(rt.world.pending.is_empty() && !rt.world.queues.contains_key(&10));
    // The same wish within 3 s is not sent again; later it is.
    for frame in [60, 90, 120] {
        let out = rt.think(&navy_state(frame, NUKE_DEFS, &amd("[0,20]"), ""));
        assert!(out.orders.is_empty(), "frame {frame}: {:?}", out.orders);
    }
    let out = rt.think(&navy_state(150, NUKE_DEFS, &amd("[0,20]"), ""));
    assert_eq!(
        cmd_orders(&out.orders, "stockpile").len(),
        1,
        "{}",
        out.record["decisions"]
    );
    for (tag, stock) in [("stock_sum", "[1,2]"), ("stock_ready", "[5,0]")] {
        let (rt, out) = run(tag, stock);
        assert!(out.orders.is_empty(), "{stock}: {:?}", out.orders);
        assert!(rt.world.pending.is_empty() && !rt.world.queues.contains_key(&10));
    }
}

#[test]
fn stock_fields() {
    // stock [2,1] reads 2 ready and 3 wanted; a unit without the field reads 0 and 0.
    let text = "rule full \"a launcher with missiles stops building them\"\n  scope    any\n  do       stockpile(unit: S, count: 0) for S in own(defence) if stock_ready(S) >= bar.ready and stock_wanted(S) >= bar.wanted and type_of(S).nuke_radius > 0 and type_of(S).intercept_range <= 0\n  priority P2\n";
    let mut rt = runtime_build("stockread", text, "[bar]\nready = 2\nwanted = 3\n");
    let us = format!(
        "{},{}",
        own_build(10, "armsilo", (2000, 2000), (0, 0), r#","stock":[2,1]"#),
        own_build(11, "armamd", (2100, 2000), (0, 0), "")
    );
    let out = rt.think(&navy_state(30, NUKE_DEFS, &us, ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    let (a, b) = ([Val::Ent(OWN, 10)], [Val::Ent(OWN, 11)]);
    assert_eq!(ask(&rt, binding::Q_STOCK_READY, &a), Val::Num(2000));
    assert_eq!(ask(&rt, binding::Q_STOCK_WANTED, &a), Val::Num(3000));
    assert_eq!(ask(&rt, binding::Q_STOCK_READY, &b), Val::Num(0));
    assert_eq!(ask(&rt, binding::Q_STOCK_WANTED, &b), Val::Num(0));
    // The text reads them: the silo only.
    let st: Vec<(i64, &str, Option<i64>)> = out
        .orders
        .iter()
        .map(|o| (o.unit, o.cmd, o.state))
        .collect();
    assert_eq!(
        st,
        [(10, "stockpile", Some(0))],
        "{}",
        out.record["decisions"]
    );
}

#[test]
fn nuke_type_fields() {
    // the definition's values where sent, else the built-in table data/nukes.toml; a type with a nuclear radius reads
    // ground and air range 0, its range stays.
    let t = crate::water::Nukes::parse(crate::water::NUKES_BUILTIN, "built-in")
        .expect("the built-in nuke table");
    assert_eq!((t.intercept.len(), t.radius.len()), (11, 5));
    let sent = r#"{"name":"armamd","weapons":1,"intercept_range":1234,"nuke_radius":0,"metal":1200,"max_hp":3000},
{"name":"armsilo","weapons":1,"intercept_range":0,"nuke_radius":700,"ground_range":72000,"range":72000,"metal":8100,"max_hp":5000}"#;
    let unsent = r#"{"name":"armamd","weapons":1,"metal":1200,"max_hp":3000},
{"name":"armsilo","weapons":1,"ground_weapons":1,"ground_range":72000,"air_range":72000,"range":72000,"metal":8100,"max_hp":5000},
{"name":"armpw","speed":80,"weapons":1,"ground_weapons":1,"ground_range":180,"range":180,"metal":54,"max_hp":300},
{"name":"armbrtha","weapons":1,"ground_weapons":1,"ground_range":4650,"range":4650,"metal":4000,"max_hp":4000}"#;
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let world = |defs: &str| {
        let mut w = World::new(60, 60);
        w.update(&navy_state(30, defs, "", ""), &[]);
        w
    };
    let field = |w: &World, n: &str, f: u16| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.field(&Val::Ent(TYPE, w.type_of_name(n).unwrap() as i64), f)
            .unwrap()
    };
    let w = world(sent);
    assert_eq!(
        field(&w, "armamd", binding::F_INTERCEPT_RANGE),
        Val::Num(1_234_000),
        "sent values win"
    );
    assert_eq!(field(&w, "armamd", binding::F_NUKE_RADIUS), Val::Num(0));
    assert_eq!(
        field(&w, "armsilo", binding::F_NUKE_RADIUS),
        Val::Num(700_000)
    );
    assert_eq!(field(&w, "armsilo", binding::F_GROUND_RANGE), Val::Num(0));
    let w = world(unsent);
    for (n, intercept, nuke) in [
        ("armamd", 2_000_000, 0),
        ("armsilo", 0, 640_000),
        ("armpw", 0, 0),
    ] {
        assert_eq!(
            field(&w, n, binding::F_INTERCEPT_RANGE),
            Val::Num(intercept),
            "{n}"
        );
        assert_eq!(field(&w, n, binding::F_NUKE_RADIUS), Val::Num(nuke), "{n}");
    }
    assert_eq!(field(&w, "armsilo", binding::F_GROUND_RANGE), Val::Num(0));
    assert_eq!(field(&w, "armsilo", binding::F_AIR_RANGE), Val::Num(0));
    assert_eq!(field(&w, "armsilo", binding::F_RANGE), Val::Num(72_000_000));
    assert_eq!(
        field(&w, "armbrtha", binding::F_GROUND_RANGE),
        Val::Num(4_650_000)
    );
}

#[test]
fn nuke_launch_read() {
    // field 600 at frame 900 reads 10 s; no field reads 1,000,000 s; another player too.
    let text = "rule run \"the construction bots leave when a launch is heard\"\n  scope    any\n  do       move_to(unit: B, to: my_start(self)) for B in own_kind(armada_construction_bot) if nuke_launch_s(self) <= bar.soon_s\n  priority P2\n";
    let us = [own_build(10, "armck", (2000, 2000), (0, 0), "")];
    let (me, them) = ([Val::Ent(4, -1)], [Val::Ent(4, -2)]);
    let mut rt = runtime_build("launch", text, "[bar]\nsoon_s = 20\n");
    let out = rt.think(&state_build(30, &us, &[], r#","nuke_launch":600"#));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    assert_eq!(ask(&rt, binding::Q_NUKE_LAUNCH_S, &me), Val::Num(10_000));
    assert_eq!(
        ask(&rt, binding::Q_NUKE_LAUNCH_S, &them),
        Val::Num(1_000_000_000)
    );
    assert_eq!(
        cmd_orders(&out.orders, "move").len(),
        1,
        "{}",
        out.record["decisions"]
    );
    let mut rt = runtime_build("nolaunch", text, "[bar]\nsoon_s = 20\n");
    let out = rt.think(&state_build(30, &us, &[], ""));
    assert_eq!(
        ask(&rt, binding::Q_NUKE_LAUNCH_S, &me),
        Val::Num(1_000_000_000)
    );
    assert!(out.orders.is_empty(), "{:?}", out.orders);
}

// Transports (PROTOCOL.md "Transports"). The definitions' numbers are the game's.

const LIFT_DEFS: &str = r#"{"name":"armatlas","speed":207,"metal":68,"max_hp":265,"mass":68,"foot":2,"transport":[1,750,0,3,0]},
{"name":"armhvytrans","speed":110,"metal":190,"max_hp":630,"mass":190,"foot":2,"transport":[1,100000,0,4,0]},
{"name":"armflash","speed":101,"weapons":1,"ground_weapons":1,"ground_range":180,"metal":110,"max_hp":680,"mass":122,"foot":2},
{"name":"armbull","speed":62,"weapons":1,"ground_weapons":1,"ground_range":460,"metal":950,"max_hp":5000,"mass":1000,"foot":4},
{"name":"armsolar","energy_make":20,"metal":155,"max_hp":300,"mass":155,"foot":5,"no_transport":true}"#;

fn lift_unit(id: i64, def: &str, at: (i64, i64), extra: &str) -> String {
    own_build(id, def, at, (0, 0), extra)
}

fn lift_run(tag: &str, rule: &str, units: &[String]) -> (Runtime, runtime::ThinkOut) {
    let text = format!(
        "rule lift \"transport orders\"\n  scope    any\n  do       {rule}\n  priority P2\n"
    );
    let mut rt = runtime_build(tag, &text, "[bar]\nr = 300\n");
    let out = rt.think(&navy_state(30, LIFT_DEFS, &units.join(","), ""));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    (rt, out)
}

fn lift_orders(o: &[protocol::Order]) -> Vec<(i64, &str, Option<i64>)> {
    o.iter().map(|o| (o.unit, o.cmd, o.target)).collect()
}

#[test]
fn transport_orders_reach_the_bridge() {
    let empty = [
        lift_unit(10, "armatlas", (2000, 2000), ""),
        lift_unit(11, "armflash", (2100, 2000), ""),
    ];
    let aboard = [
        lift_unit(10, "armatlas", (2000, 2000), ""),
        lift_unit(11, "armflash", (2000, 2000), r#","carrier":10"#),
    ];
    let (_, out) = lift_run(
        "load",
        "load(unit: T, target: first(own(combat))) for T in own(other)",
        &empty,
    );
    assert_eq!(
        lift_orders(&out.orders),
        [(10, "load", Some(11))],
        "{}",
        out.record["decisions"]
    );
    assert!(!out.orders[0].queue);
    assert_eq!(out.orders[0].to_json()["target"], 11);
    let (_, out) = lift_run(
        "board",
        "board(unit: U, onto: first(own(other))) for U in own(combat)",
        &empty,
    );
    assert_eq!(
        lift_orders(&out.orders),
        [(11, "board", Some(10))],
        "{}",
        out.record["decisions"]
    );
    // A queued area load behind the unload, with the transport full: given, to a point with its radius.
    let (_, out) = lift_run(
        "area",
        "load_area(unit: T, at: my_start(self), radius: bar.r, queue: 1) for T in own(other)",
        &aboard,
    );
    assert_eq!(
        lift_orders(&out.orders),
        [(10, "load", None)],
        "{}",
        out.record["decisions"]
    );
    assert!(out.orders[0].queue);
    assert_eq!(
        (out.orders[0].at, out.orders[0].radius),
        (Some((500, 500)), Some(300))
    );
    for (tag, radius) in [("unload", None), ("unload_r", Some(300))] {
        let rule = match radius {
            None => "unload(unit: T, at: my_start(self)) for T in own(other)",
            Some(_) => "unload(unit: T, at: my_start(self), radius: bar.r) for T in own(other)",
        };
        let (_, out) = lift_run(tag, rule, &aboard);
        assert_eq!(
            lift_orders(&out.orders),
            [(10, "unload", None)],
            "{}",
            out.record["decisions"]
        );
        assert_eq!(
            (out.orders[0].at, out.orders[0].radius),
            (Some((500, 500)), radius),
            "{tag}"
        );
        assert_eq!(out.orders[0].to_json()["x"], 500);
    }
}

#[test]
fn transport_orders_refused() {
    let refused = |tag: &str, rule: &str, units: &[String], why: &str| {
        let (_, out) = lift_run(tag, rule, units);
        assert!(out.orders.is_empty(), "{tag}: {:?}", out.orders);
        assert!(
            out.record.to_string().contains(why),
            "{tag}: {why}: {}",
            out.record
        );
    };
    let atlas = lift_unit(10, "armatlas", (2000, 2000), "");
    let flash = lift_unit(11, "armflash", (2100, 2000), "");
    let bull = lift_unit(12, "armbull", (2100, 2100), "");
    let solar = lift_unit(13, "armsolar", (2200, 2000), "");
    let load = "load(unit: first(own(other)), target: U) for U in own(combat)";
    refused(
        "heavy",
        load,
        &[atlas.clone(), bull.clone()],
        "armatlas cannot carry armbull",
    );
    refused(
        "banned",
        "load(unit: first(own(other)), target: U) for U in own(energy_maker)",
        &[atlas.clone(), solar],
        "armsolar cannot be transported",
    );
    refused(
        "notransport",
        "load(unit: first(own(combat)), target: U) for U in own(other)",
        &[atlas.clone(), flash.clone()],
        "armflash is no transport",
    );
    let full = [
        atlas.clone(),
        lift_unit(11, "armflash", (2000, 2000), r#","carrier":10"#),
        lift_unit(14, "armflash", (2100, 2200), ""),
    ];
    refused(
        "full",
        "load(unit: first(own(other)), target: U) for U in own(combat) if carrier(U) = none",
        &full,
        "transport 10 is full",
    );
    refused(
        "nothing",
        "unload(unit: T, at: my_start(self)) for T in own(other)",
        &[atlas.clone(), flash.clone()],
        "transport 10 carries nothing",
    );
    refused(
        "radius",
        "load_area(unit: T, at: my_start(self), radius: 0 - bar.r) for T in own(other)",
        &[atlas.clone()],
        "radius",
    );
    // A unit aboard takes no order, queued or not; a state it takes.
    let aboard = [
        atlas,
        lift_unit(11, "armflash", (2000, 2000), r#","carrier":10"#),
    ];
    refused(
        "aboard",
        "move_to(unit: U, to: my_start(self), queue: 1) for U in own(combat)",
        &aboard,
        "unit 11 is aboard transport 10",
    );
    let (_, out) = lift_run(
        "state",
        "fire_state(unit: U, mode: weapons_hold) for U in own(combat)",
        &aboard,
    );
    assert_eq!(
        cmd_orders(&out.orders, "fire_state").len(),
        1,
        "{}",
        out.record["decisions"]
    );
}

#[test]
fn transport_reads() {
    let units = [
        lift_unit(10, "armatlas", (2000, 2000), ""),
        lift_unit(11, "armflash", (2000, 2000), r#","carrier":10"#),
        lift_unit(12, "armhvytrans", (2500, 2000), ""),
    ];
    let (rt, _) = lift_run("reads", "stop(unit: U) for U in own(commander)", &units);
    let (atlas, flash, osprey) = (
        [Val::Ent(OWN, 10)],
        [Val::Ent(OWN, 11)],
        [Val::Ent(OWN, 12)],
    );
    assert_eq!(
        ask(&rt, binding::Q_CARGO, &atlas),
        Val::Set(Arc::new(vec![Val::Ent(OWN, 11)]))
    );
    assert_eq!(
        ask(&rt, binding::Q_CARGO, &osprey),
        Val::Set(Arc::new(vec![]))
    );
    assert_eq!(ask(&rt, binding::Q_CARRIER, &flash), Val::Ent(OWN, 10));
    assert_eq!(ask(&rt, binding::Q_CARRIER, &atlas), Val::None);
    assert_eq!(ask(&rt, binding::Q_CARGO_ROOM, &atlas), Val::Num(0));
    assert_eq!(ask(&rt, binding::Q_CARGO_ROOM, &osprey), Val::Num(1000));
    assert_eq!(ask(&rt, binding::Q_CARGO_ROOM, &flash), Val::Num(0));
    // A unit aboard is not idle, an empty queue or not.
    assert!(!rt.world.units[&11].idle && rt.world.units[&10].idle);
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    let can = |t: &str, u: &str| ask(&rt, binding::Q_CAN_CARRY, &[ty(t), ty(u)]);
    for (t, u, yes) in [
        ("armatlas", "armflash", true),
        ("armatlas", "armbull", false),
        ("armhvytrans", "armbull", true),
        ("armhvytrans", "armsolar", false),
        ("armflash", "armatlas", false),
    ] {
        assert_eq!(can(t, u), Val::Bool(yes), "{t} {u}");
    }
    // Definitions without the transport fields: nothing carries.
    let old =
        r#"{"name":"armatlas","speed":207,"metal":68},{"name":"armflash","speed":101,"metal":110}"#;
    let (rt, _) = {
        let text = "rule lift \"nothing\"\n  scope    any\n  do       stop(unit: U) for U in own(commander)\n  priority P2\n";
        let mut rt = runtime_build("oldbridge", text, "[bar]\nr = 300\n");
        let out = rt.think(&navy_state(
            30,
            old,
            &lift_unit(10, "armatlas", (0, 0), ""),
            "",
        ));
        (rt, out)
    };
    let ty = |n: &str| Val::Ent(TYPE, rt.world.type_of_name(n).unwrap() as i64);
    assert_eq!(
        ask(&rt, binding::Q_CAN_CARRY, &[ty("armatlas"), ty("armflash")]),
        Val::Bool(false)
    );
}

#[test]
fn transport_events() {
    // `loaded(U, T)` and `unloaded(U, T)`: the reactions get the unit and the transport.
    let text = "reaction carry_on\n  on       loaded(U, T) at P\n  when     T != none\n  do       unload(unit: T, at: my_start(self), queue: 1)\n  within   1 thinks\n  priority P1\n\n\
                reaction walk_on\n  on       unloaded(U, T) at P\n  when     T != none\n  do       move_to(unit: U, to: my_start(self))\n  within   1 thinks\n  priority P1\n";
    let mut rt = runtime_build("events", text, "[bar]\nr = 300\n");
    let mut state = |frame: i64, kind: &str, extra: &str| {
        let units = [
            lift_unit(10, "armatlas", (2000, 2000), ""),
            lift_unit(11, "armflash", (2000, 2000), extra),
        ];
        let line = format!(
            r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":[{}],"metal_spots":[],"events":[{{"type":"{kind}","unit":11,"def":"armflash","carrier":10,"frame":{frame}}}]}}"#,
            frame / 30,
            units.join(","),
            LIFT_DEFS.replace('\n', " ")
        );
        let st = match protocol::parse(&line).expect("a message") {
            Msg::State(st) => *st,
            other => panic!("a state, not {other:?}"),
        };
        rt.think(&st)
    };
    let out = state(30, "loaded", r#","carrier":10"#);
    assert_eq!(
        lift_orders(&out.orders),
        [(10, "unload", None)],
        "{}",
        out.record["decisions"]
    );
    assert!(out.orders[0].queue);
    let out = state(60, "unloaded", "");
    assert_eq!(
        lift_orders(&out.orders),
        [(11, "move", None)],
        "{}",
        out.record["decisions"]
    );
}

// The further orders, the unit status, the radar coverage and two settings.

const MORE_DEFS: &str = r#"{"name":"armflash","speed":101,"weapons":1,"ground_weapons":1,"ground_range":180,"metal":110,"max_hp":680},
{"name":"armart","speed":60,"weapons":1,"ground_weapons":1,"ground_range":700,"metal":130,"max_hp":500},
{"name":"armvp","factory":true,"builder":true,"metal":500,"build_options":["armflash"]},
{"name":"armrad","metal":60,"max_hp":100,"radar_range":1000},
{"name":"armjamt","metal":115,"max_hp":300,"jammer_range":500}"#;

fn more_run(
    tag: &str,
    rule: &str,
    units: &[String],
    enemies: &str,
) -> (Runtime, runtime::ThinkOut) {
    let text =
        format!("rule more \"further orders\"\n  scope    any\n  do       {rule}\n  priority P2\n");
    let mut rt = runtime_build(
        tag,
        &text,
        "[bar]\nr = 300\nneg = -1\nhalf = 0.6\ntwo = 2\nbig = 1.5\n",
    );
    let out = rt.think(&navy_state(30, MORE_DEFS, &units.join(","), enemies));
    assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
    (rt, out)
}

const FOE: &str = r#"{"id":90,"def":"armflash","team":1,"x":2400,"z":2000,"svx":0,"svz":0}"#;

#[test]
fn further_orders_reach_the_bridge() {
    let units = [
        lift_unit(11, "armflash", (2000, 2000), ""),
        lift_unit(20, "armvp", (2100, 2000), ""),
    ];
    let one = |tag: &str, rule: &str| {
        let (_, out) = more_run(tag, rule, &units, FOE);
        assert_eq!(out.orders.len(), 1, "{tag}: {}", out.record["decisions"]);
        out.orders[0].clone()
    };
    let u = "for U in own(combat)";
    let o = one("selfd", &format!("self_destruct(unit: U) {u}"));
    assert_eq!((o.cmd, o.state, o.queue), ("self_destruct", Some(1), false));
    let o = one(
        "capture_e",
        &format!("capture(unit: U, enemy: first(enemies(seen)), queue: 1) {u}"),
    );
    assert_eq!((o.cmd, o.target, o.queue), ("capture", Some(90), true));
    for (tag, rule, cmd) in [
        (
            "capture_a",
            "capture(unit: U, at: my_start(self), radius: bar.r)",
            "capture",
        ),
        (
            "repair_a",
            "repair(unit: U, at: my_start(self), radius: bar.r)",
            "repair",
        ),
        (
            "restore",
            "restore(unit: U, at: my_start(self), radius: bar.r)",
            "restore",
        ),
        (
            "attack_a",
            "attack_area(unit: U, at: my_start(self), radius: bar.r)",
            "attack_area",
        ),
        (
            "ground",
            "target(unit: U, at: my_start(self), radius: bar.r)",
            "set_target",
        ),
    ] {
        let o = one(tag, &format!("{rule} {u}"));
        assert_eq!(
            (o.cmd, o.at, o.radius, o.target),
            (cmd, Some((500, 500)), Some(300), None),
            "{tag}"
        );
    }
    let o = one("cancel", &format!("cancel_target(unit: U) {u}"));
    assert_eq!((o.cmd, o.queue), ("cancel_target", false));
    let o = one(
        "trajectory",
        &format!("trajectory(unit: U, level: bar.two) {u}"),
    );
    assert_eq!((o.cmd, o.state), ("trajectory", Some(2)));
    let o = one(
        "stop_prod",
        "stop_production(unit: F) for F in own(factory)",
    );
    assert_eq!((o.unit, o.cmd), (20, "stop_production"));
    let o = one(
        "conversion",
        &format!("set_conversion(unit: U, share: bar.half) {u}"),
    );
    assert_eq!((o.cmd, o.state), ("conversion", Some(60)));
}

#[test]
fn further_orders_refused() {
    let units = [lift_unit(11, "armflash", (2000, 2000), "")];
    for (tag, rule, why) in [
        (
            "capture0",
            "capture(unit: U, at: my_start(self), radius: bar.neg)",
            "capture: an area needs a `radius`",
        ),
        (
            "restore0",
            "restore(unit: U, at: my_start(self), radius: bar.neg)",
            "restore: an area needs a `radius`",
        ),
        ("repair0", "repair(unit: U)", "no unit of ours"),
        (
            "attack0",
            "attack_area(unit: U, at: my_start(self), radius: bar.neg)",
            "attack_area: an area needs",
        ),
        (
            "ground0",
            "target(unit: U, at: my_start(self), radius: bar.neg)",
            "target: a `radius` is above 0",
        ),
        (
            "arc",
            "trajectory(unit: U, level: bar.big)",
            "is none of 0, 1, 2",
        ),
        (
            "nofactory",
            "stop_production(unit: U)",
            "armflash is no factory",
        ),
        (
            "share",
            "set_conversion(unit: U, share: bar.big)",
            "is not between 0 and 1",
        ),
        ("nocount", "self_destruct(unit: U, on: 0)", ""),
    ] {
        let (_, out) = more_run(tag, &format!("{rule} for U in own(combat)"), &units, "");
        assert!(out.orders.is_empty(), "{tag}: {:?}", out.orders);
        assert!(
            out.record.to_string().contains(why),
            "{tag}: {why}: {}",
            out.record
        );
    }
}

#[test]
fn unit_status_and_settings() {
    let units = [
        lift_unit(
            11,
            "armflash",
            (2000, 2000),
            r#","para":0.5,"stun":1,"capture":0.25,"selfd":3,"shield":120"#,
        ),
        lift_unit(12, "armart", (2100, 2000), r#","states":{"trajectory":1}"#),
        lift_unit(13, "armrad", (3000, 3000), ""),
        lift_unit(14, "armjamt", (3000, 3000), r#","states":{"on":0}"#),
    ];
    let foes = r#"{"id":90,"def":"armflash","team":1,"x":2400,"z":2000,"svx":0,"svz":0,"para":2,"stun":1,"capture":0.5},
{"id":91,"def":"armjamt","team":1,"x":6000,"z":6000,"svx":0,"svz":0}"#;
    let (mut rt, _) = more_run(
        "status",
        "stop(unit: U) for U in own(commander)",
        &units,
        foes,
    );
    let (flash, art, foe) = (
        [Val::Ent(OWN, 11)],
        [Val::Ent(OWN, 12)],
        [Val::Ent(binding::ENEMY, 90)],
    );
    for (q, a, v) in [
        (binding::Q_STUN_SHARE, &flash, Val::Num(500)),
        (binding::Q_STUNNED, &flash, Val::Bool(true)),
        (binding::Q_STUNNED, &art, Val::Bool(false)),
        (binding::Q_CAPTURE_SHARE, &flash, Val::Num(250)),
        (binding::Q_SELFD_LEFT_S, &flash, Val::Num(3000)),
        (binding::Q_SHIELD_POWER, &flash, Val::Num(120000)),
        (binding::Q_SHIELD_POWER, &art, Val::Num(0)),
        (binding::Q_ENEMY_STUN_SHARE, &foe, Val::Num(2000)),
        (binding::Q_ENEMY_STUNNED, &foe, Val::Bool(true)),
        (binding::Q_ENEMY_CAPTURE_SHARE, &foe, Val::Num(500)),
        (binding::Q_ENEMY_SHIELD_POWER, &foe, Val::Num(0)),
        (binding::Q_TRAJECTORY_LEVEL, &art, Val::Num(1000)),
        (binding::Q_TRAJECTORY_LEVEL, &flash, Val::Num(0)),
    ] {
        assert_eq!(ask(&rt, q, a), v, "query {q} {a:?}");
    }
    let seen = Val::Ent(TIER_KIND, 0);
    let covered = |rt: &Runtime, x: i64, z: i64| {
        let p = binding::point((x, z));
        [
            ask(rt, binding::Q_RADAR_COVERED, &[p.clone()]),
            ask(rt, binding::Q_JAM_COVERED, &[p.clone()]),
            ask(
                rt,
                binding::Q_ENEMY_RADAR_COVERED,
                &[p.clone(), seen.clone()],
            ),
            ask(rt, binding::Q_ENEMY_JAM_COVERED, &[p, seen.clone()]),
        ]
    };
    let yes = |v: [bool; 4]| v.map(Val::Bool);
    // our radar reaches 1000; our jammer is switched off; the enemy's jammer reaches 500
    assert_eq!(covered(&rt, 3800, 3000), yes([true, false, false, false]));
    assert_eq!(covered(&rt, 4100, 3000), yes([false, false, false, false]));
    assert_eq!(covered(&rt, 6000, 5600), yes([false, false, false, true]));
    assert_eq!(
        ask(&rt, binding::Q_CONVERSION_LEVEL, &[Val::Ent(4, -1)]),
        Val::Num(0)
    );
    let line = format!(
        r#"{{"v":1,"type":"state","seq":2,"frame":60,"units":[{}],"enemies":[],"defs":[],"metal_spots":[],"events":[],"conversion":0.75}}"#,
        lift_unit(11, "armflash", (2000, 2000), "")
    );
    let st = match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    };
    rt.think(&st);
    assert_eq!(
        ask(&rt, binding::Q_CONVERSION_LEVEL, &[Val::Ent(4, -1)]),
        Val::Num(750)
    );
    // nothing befalls it any more
    assert_eq!(ask(&rt, binding::Q_STUNNED, &flash), Val::Bool(false));
    assert_eq!(ask(&rt, binding::Q_SELFD_LEFT_S, &flash), Val::Num(0));
}

#[test]
fn the_new_settings_are_not_asked_again() {
    let sent = |tag: &str, rule: &str, extra: &str, top: &str| {
        let text = format!(
            "rule more \"further orders\"\n  scope    any\n  do       {rule}\n  priority P2\n"
        );
        let mut rt = runtime_build(tag, &text, "[bar]\nhalf = 0.6\ntwo = 2\n");
        let line = format!(
            r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{}],"enemies":[],"defs":[{}],"metal_spots":[],"events":[]{top}}}"#,
            lift_unit(11, "armart", (2000, 2000), extra),
            MORE_DEFS.replace('\n', " ")
        );
        let st = match protocol::parse(&line).expect("a message") {
            Msg::State(st) => *st,
            other => panic!("a state, not {other:?}"),
        };
        rt.think(&st).orders.len()
    };
    let u = "for U in own(combat)";
    let selfd = format!("self_destruct(unit: U) {u}");
    assert_eq!(sent("s0", &selfd, "", ""), 1);
    assert_eq!(sent("s1", &selfd, r#","selfd":4"#, ""), 0);
    assert_eq!(
        sent(
            "s2",
            &format!("self_destruct(unit: U, on: 0) {u}"),
            r#","selfd":4"#,
            ""
        ),
        1
    );
    let arc = format!("trajectory(unit: U, level: bar.two) {u}");
    assert_eq!(sent("t0", &arc, r#","states":{"trajectory":0}"#, ""), 1);
    assert_eq!(sent("t1", &arc, r#","states":{"trajectory":2}"#, ""), 0);
    let conv = format!("set_conversion(unit: U, share: bar.half) {u}");
    assert_eq!(sent("c0", &conv, "", r#","conversion":0.75"#), 1);
    assert_eq!(sent("c1", &conv, "", r#","conversion":0.6"#), 0);
}

// `grab`: a transport of ours takes an enemy unit.

const GRAB_DEFS: &str = r#"{"name":"armatlas","speed":207,"metal":68,"max_hp":265,"mass":68,"foot":2,"transport":[1,750,0,3,0]},
{"name":"armcom","commander":true,"builder":true,"speed":37,"weapons":1,"metal":2700,"max_hp":3700,"mass":2700,"foot":3},
{"name":"armcv","builder":true,"speed":50,"metal":145,"max_hp":1200,"mass":200,"foot":3},
{"name":"armbull","speed":62,"weapons":1,"ground_weapons":1,"ground_range":460,"metal":950,"max_hp":5000,"mass":1000,"foot":4}"#;

fn grab_state(frame: i64, units: &[String], enemies: &str, events: &str) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[{enemies}],"defs":[{}],"metal_spots":[],"events":[{events}]}}"#,
        frame / 30,
        units.join(","),
        GRAB_DEFS.replace('\n', " ")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

fn grab_foe(id: i64, def: &str, extra: &str) -> String {
    format!(r#"{{"id":{id},"def":"{def}","team":1,"x":2400,"z":2000{extra}}}"#)
}

const SIGHT: &str = r#","svx":0,"svz":0"#;

fn grab_rt(tag: &str, rule: &str) -> Runtime {
    let text = format!("rule grabs \"a transport takes an enemy\"\n  scope    any\n  do       {rule}\n  priority P2\n");
    runtime_build(tag, &text, "[bar]\nr = 300\n")
}

const GRAB: &str = "grab(unit: T, target: first(enemies(remembered))) for T in own(other)";

#[test]
fn grab_reaches_the_bridge_and_is_refused_with_a_reason() {
    let atlas = lift_unit(10, "armatlas", (2000, 2000), "");
    let run = |tag: &str, rule: &str, units: &[String], enemies: &str| {
        let mut rt = grab_rt(tag, rule);
        let out = rt.think(&grab_state(30, units, enemies, ""));
        assert_eq!(rt.faults, 0, "{}", out.record["decisions"]);
        out
    };
    let out = run(
        "given",
        GRAB,
        std::slice::from_ref(&atlas),
        &grab_foe(90, "armcv", SIGHT),
    );
    assert_eq!(
        lift_orders(&out.orders),
        [(10, "grab", Some(90))],
        "{}",
        out.record["decisions"]
    );
    assert_eq!(out.orders[0].to_json()["target"], 90);
    let refused = |tag: &str, rule: &str, units: &[String], enemies: &str, why: &str| {
        let out = run(tag, rule, units, enemies);
        assert!(out.orders.is_empty(), "{tag}: {:?}", out.orders);
        assert!(
            out.record.to_string().contains(why),
            "{tag}: {why}: {}",
            out.record
        );
    };
    refused(
        "heavy",
        GRAB,
        std::slice::from_ref(&atlas),
        &grab_foe(90, "armbull", SIGHT),
        "armatlas cannot carry armbull",
    );
    refused(
        "com",
        GRAB,
        std::slice::from_ref(&atlas),
        &grab_foe(90, "armcom", SIGHT),
        "a commander is not carried",
    );
    // on radar with its type, but not in sight (no velocity read)
    refused(
        "unseen",
        GRAB,
        std::slice::from_ref(&atlas),
        &grab_foe(90, "armcv", ""),
        "enemy 90 is not in sight",
    );
    refused(
        "notransport",
        "grab(unit: C, target: first(enemies(remembered))) for C in own(constructor)",
        &[lift_unit(11, "armcv", (2000, 2000), "")],
        &grab_foe(90, "armcv", SIGHT),
        "armcv is no transport",
    );
    refused(
        "full",
        GRAB,
        std::slice::from_ref(&atlas),
        &format!(
            "{},{}",
            grab_foe(91, "armcv", SIGHT),
            grab_foe(92, "armcv", r#","svx":0,"svz":0,"carrier":10"#)
        ),
        "transport 10 is full",
    );
}

#[test]
fn a_prey_is_known_captured_and_set_down() {
    let atlas = lift_unit(10, "armatlas", (2000, 2000), "");
    let com = lift_unit(12, "armcom", (2100, 2000), "");
    let held = grab_foe(90, "armcv", r#","svx":0,"svz":0,"carrier":10"#);
    let mut rt = grab_rt("prey", "stop(unit: U) for U in own(energy_maker)");
    let (t, e) = ([Val::Ent(OWN, 10)], [Val::Ent(binding::ENEMY, 90)]);
    rt.think(&grab_state(
        30,
        &[atlas.clone(), com.clone()],
        &grab_foe(90, "armcv", SIGHT),
        "",
    ));
    assert_eq!(ask(&rt, binding::Q_PREY, &t), Val::None);
    assert_eq!(ask(&rt, binding::Q_GRABBED_S, &e), Val::Num(0));
    rt.think(&grab_state(60, &[atlas.clone(), com.clone()], &held, ""));
    rt.think(&grab_state(150, &[atlas.clone(), com.clone()], &held, ""));
    assert_eq!(ask(&rt, binding::Q_PREY, &t), e[0]);
    assert_eq!(ask(&rt, binding::Q_ENEMY_CARRIER, &e), t[0]);
    assert_eq!(ask(&rt, binding::Q_GRABBED_S, &e), Val::Num(3000));
    assert_eq!(ask(&rt, binding::Q_CARGO_ROOM, &t), Val::Num(0));
    assert_eq!(ask(&rt, binding::Q_CARGO, &t), Val::Set(Arc::new(vec![])));
    assert!(rt.world.enemies.contains_key(&90));
    // capture on the hook and a set down of the enemy itself are both orders
    let mut rt2 = grab_rt(
        "hook",
        "unload(unit: T, at: my_start(self)) for T in own(other)",
    );
    let out = rt2.think(&grab_state(30, &[atlas.clone()], &held, ""));
    assert_eq!(
        lift_orders(&out.orders),
        [(10, "unload", None)],
        "{}",
        out.record["decisions"]
    );
    // captured: ours, aboard, no enemy any more
    let ours = [
        atlas.clone(),
        com,
        lift_unit(90, "armcv", (2000, 2000), r#","carrier":10"#),
    ];
    rt.think(&grab_state(
        180,
        &ours,
        "",
        r#"{"type":"captured","unit":90,"def":"armcv","frame":180}"#,
    ));
    assert!(!rt.world.enemies.contains_key(&90) && !rt.world.prey.contains_key(&90));
    assert_eq!(ask(&rt, binding::Q_PREY, &t), Val::None);
    assert_eq!(
        ask(&rt, binding::Q_CARGO, &t),
        Val::Set(Arc::new(vec![Val::Ent(OWN, 90)]))
    );
}

#[test]
fn a_prey_on_the_hook_is_captured() {
    let atlas = lift_unit(10, "armatlas", (2000, 2000), "");
    let com = lift_unit(12, "armcom", (2100, 2000), "");
    let held = grab_foe(90, "armcv", r#","svx":0,"svz":0,"carrier":10"#);
    let mut rt = grab_rt(
        "take",
        "capture(unit: C, enemy: first(enemies(remembered))) for C in own(commander)",
    );
    let out = rt.think(&grab_state(30, &[atlas, com], &held, ""));
    assert_eq!(
        lift_orders(&out.orders),
        [(12, "capture", Some(90))],
        "{}",
        out.record["decisions"]
    );
}

/// A world of 6144 x 4096 with the types of a plant and its bot, a cliff over the cells x 68-76 and the rows z asked
/// (208-209: 100 north of (1168, 3440)), and one state of ours with the units (id, type, place).
fn plant_world(
    cliff: Option<std::ops::RangeInclusive<usize>>,
    units: &[(i64, &str, i64, i64)],
) -> World {
    let (nx, nz) = (384usize, 256usize);
    let closed = |i: usize| {
        cliff
            .as_ref()
            .is_some_and(|rows| (68..=76).contains(&(i % nx)) && rows.contains(&(i / nx)))
    };
    let bot2 = protocol::MoveClassMsg {
        family: 1,
        max_slope: 0.4122,
        depth: 20.0,
        xsize: 3,
        zsize: 3,
        ..Default::default()
    };
    let terrain = protocol::TerrainMsg {
        frame: 30,
        cell: 16,
        nx,
        nz,
        h: vec![10.0; nx * nz],
        lo: vec![10.0; nx * nz],
        hi: vec![10.0; nx * nz],
        slope: (0..nx * nz)
            .map(|i| if closed(i) { 0.9 } else { 0.05 })
            .collect(),
        classes: [("bot2".to_string(), bot2)].into_iter().collect(),
        ..Default::default()
    };
    let mut w = World::new(60, 60);
    w.map = (6144, 4096);
    w.terrain.set(terrain).expect("a terrain");
    w.update(&plant_state(30, units), &[]);
    w
}

fn plant_state(frame: i64, units: &[(i64, &str, i64, i64)]) -> State {
    let units: Vec<String> = units
        .iter()
        .map(|(id, def, x, z)| {
            format!(
                r#"{{"id":{id},"def":"{def}","x":{x},"z":{z},"hp":300,"max_hp":300,"build":1,"queue":0,"idle":true,"building":-1}}"#
            )
        })
        .collect();
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{},"frame":{frame},"units":[{}],"enemies":[],"defs":[{{"name":"tfac","speed":0,"builder":true,"factory":true,"build_options":["tbot"]}},{{"name":"tbot","speed":40,"builder":true,"move":"bot2"}},{{"name":"tmex","extractor":true}}],"events":[]}}"#,
        frame / 30,
        units.join(",")
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

#[test]
fn the_first_plant_takes_the_centres_nearer_side() {
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let exit = |w: &World, id: i64| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.query(
            binding::Q_EXIT_POINT,
            &[Val::Ent(OWN, id), Val::Num(160_000)],
        )
        .unwrap()
    };
    let face = |w: &World, at: (i64, i64)| {
        crate::factory::factory_facing(w, w.type_of_name("tfac").expect("tfac"), at)
    };
    let turned = |mut w: World| {
        w.type_params.insert("bar.fx_first_side".into(), 1.0);
        w
    };
    let (west, east) = ((1168, 3440), (4976, 656));
    let start = [(10, "tfac", west.0, west.1), (20, "tmex", 900, 3440)];
    let w = plant_world(None, &start);
    assert_eq!(w.first_factory_at, Some(west));
    assert_eq!(face(&w, west), 1, "off: east");
    assert_eq!(exit(&w, 10), binding::point((1328, 3440)));
    assert_eq!(exit(&w, 20), Val::None, "an extractor");
    let mut w = turned(w);
    assert_eq!(face(&w, west), 2, "on: north");
    assert_eq!(exit(&w, 10), binding::point((1168, 3280)));
    // a second plant while the first stands, then after it is lost: the first place is kept, the second plant is not
    // turned
    let second = (11, "tfac", 1600, 3440);
    w.update(&plant_state(60, &[start[0], start[1], second]), &[]);
    assert_eq!(face(&w, (1600, 3440)), 1);
    assert_eq!(face(&w, west), 2);
    w.update(&plant_state(90, &[second]), &[]);
    assert_eq!(w.first_factory_at, Some(west));
    assert_eq!(face(&w, (1600, 3440)), 1);
    // the mirrored start: west, and south with the switch
    let w = plant_world(None, &[(10, "tfac", east.0, east.1)]);
    assert_eq!(face(&w, east), 3);
    assert_eq!(exit(&w, 10), binding::point((4816, 656)));
    let w = turned(w);
    assert_eq!(face(&w, east), 0);
    assert_eq!(exit(&w, 10), binding::point((4976, 816)));
    // a cliff 100 north of the plant: east
    let w = turned(plant_world(Some(208..=209), &start));
    assert_eq!(face(&w, west), 1, "the north lane cliffed");
}

#[test]
fn the_search_tests_the_first_plants_side_over_its_own_lane() {
    // north of (1168, 3440) a cliff from 264 elmos on (rows 196-198): free over the first plant's lane (to 232), not
    // over bar.fx_lane_elmos (to 456)
    let mut w = plant_world(Some(196..=198), &[]);
    w.start = (1168, 3700);
    for (k, v) in [
        ("bar.fx_first_side", 1.0),
        ("bar.fx_first_lane_elmos", 160.0),
        ("bar.fx_lane_elmos", 384.0),
    ] {
        w.type_params.insert(k.into(), v);
    }
    let plant = w.type_of_name("tfac").expect("tfac");
    let at = (1168, 3440);
    assert_eq!(crate::factory::factory_facing(&w, plant, at), 2);
    assert_eq!(
        crate::factory::fx_search(&w, plant, at, 400.0, None),
        Some(at)
    );
}

/// A flat world of 6144 x 4096 with one metal spot at (2000, 2000) and a constructor (unit 5).
fn spot_world() -> World {
    let (nx, nz) = (384usize, 256usize);
    let terrain = protocol::TerrainMsg {
        frame: 30,
        cell: 16,
        nx,
        nz,
        h: vec![10.0; nx * nz],
        lo: vec![10.0; nx * nz],
        hi: vec![10.0; nx * nz],
        slope: vec![0.05; nx * nz],
        ..Default::default()
    };
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"units":[{"id":5,"def":"tcon","x":1700,"z":2000,"hp":300,"max_hp":300,"build":1.0,"queue":0,"idle":true,"building":-1}],"enemies":[],"metal_spots":[{"x":2000,"z":2000,"worth":2.0,"free":true}],"defs":[{"name":"tcon","speed":36,"builder":true},{"name":"tsolar","foot":5},{"name":"tfac","builder":true,"factory":true,"foot":8}],"events":[]}"#;
    let Msg::State(st) = protocol::parse(line).expect("a message") else {
        panic!("a state")
    };
    let mut w = World::new(60, 60);
    w.map = (6144, 4096);
    w.start = (600, 2000);
    w.terrain.set(terrain).expect("a terrain");
    w.update(&st, &[]);
    w
}

#[test]
fn a_building_may_stand_on_a_metal_spot() {
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let w = spot_world();
    let at = (2024, 2000);
    // a factory's search takes the place on the spot, and a solar's slot is the place asked
    let fac = w.type_of_name("tfac").expect("tfac");
    assert_eq!(
        crate::factory::fx_search(&w, fac, at, 400.0, None),
        Some(at)
    );
    let solar = w.type_of_name("tsolar").expect("tsolar") as i64;
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let args = [Val::Ent(TYPE, solar), binding::point(at)];
    assert_eq!(
        ctx.query(binding::Q_FACTORY_SLOT, &args).unwrap(),
        binding::point(at)
    );
}

#[test]
fn the_extractor_radius_and_a_spots_edge_are_read() {
    let mut rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let read = |w: &World, q: u16, args: &[Val]| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.query(q, args).unwrap()
    };
    let p = |x: i64, z: i64| binding::point((x, z));
    // spots with the bridge's number (87, Red Comet's; 39 and 57, a rich and a normal spot of Pinch Point) and
    // without one
    let line = r#"{"v":1,"type":"state","seq":1,"frame":30,"units":[],"enemies":[],"defs":[],"events":[],"metal_spots":[{"x":1000,"z":1000,"worth":2.0,"free":true,"edge":87},{"x":8776,"z":9792,"worth":5.2,"free":true,"edge":39},{"x":2744,"z":6472,"worth":2.0,"free":true,"edge":57},{"x":3000,"z":1000,"worth":2.0,"free":true,"edge":0},{"x":5000,"z":1000,"worth":2.0,"free":true}]}"#;
    let Msg::State(st) = protocol::parse(line).expect("a message") else {
        panic!("a state")
    };
    rt.world.update(&st, &[]);
    let w = &rt.world;
    // before a hello with the radius: the bridge's numbers only
    assert_eq!(read(w, binding::Q_EXTRACTOR_RADIUS, &[]), Val::None);
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(1000, 1000)]),
        Val::Num(87_000)
    );
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(8776, 9792)]),
        Val::Num(39_000)
    );
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(2744, 6472)]),
        Val::Num(57_000)
    );
    assert_eq!(read(w, binding::Q_SPOT_EDGE, &[p(3000, 1000)]), Val::None);
    let hello = |radius: &str| {
        let h = format!(r#"{{"v":1,"type":"hello","map_size":[6144,4096]{radius}}}"#);
        let Msg::Hello(h) = protocol::parse(&h).expect("a hello") else {
            panic!("a hello")
        };
        h
    };
    rt.world.hello(&hello(r#","extractor_radius":120"#));
    let w = &rt.world;
    assert_eq!(read(w, binding::Q_EXTRACTOR_RADIUS, &[]), Val::Num(120_000));
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(1004, 996)]),
        Val::Num(87_000)
    );
    // without the bridge's number: the radius less 32
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(3000, 1000)]),
        Val::Num(88_000)
    );
    assert_eq!(
        read(w, binding::Q_SPOT_EDGE, &[p(5000, 1000)]),
        Val::Num(88_000)
    );
    // no spot there, and a point that is none
    assert_eq!(read(w, binding::Q_SPOT_EDGE, &[p(1100, 1000)]), Val::None);
    assert_eq!(read(w, binding::Q_SPOT_EDGE, &[Val::None]), Val::None);
    // a radius under 32 gives 0
    rt.world.hello(&hello(r#","extractor_radius":20"#));
    let w = &rt.world;
    assert_eq!(read(w, binding::Q_SPOT_EDGE, &[p(3000, 1000)]), Val::Num(0));
}

#[test]
fn a_peak_without_flat_ground_needs_a_plane() {
    use crate::protocol::{MoveClassMsg, TerrainMsg};
    let rt = test_runtime();
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let read = |w: &World, q: u16, args: &[Val]| {
        let ctx = Ctx {
            w,
            facts: &facts,
            enums: &enums,
        };
        ctx.query(q, args).unwrap()
    };
    let p = |x: i64, z: i64| binding::point((x, z));
    // 128 x 128 cells of 16: steep rings round a peak, a plateau and a height only bots climb; water from x = 1280
    let (nx, n) = (128usize, 128usize * 128);
    let (mut lo, mut slope) = (vec![10.0f32; n], vec![0.05f32; n]);
    for i in 0..n {
        let (x, z) = ((i % nx) as f64 * 16.0 + 8.0, (i / nx) as f64 * 16.0 + 8.0);
        let far = |cx: f64, cz: f64| ((x - cx).powi(2) + (z - cz).powi(2)).sqrt();
        let peak = far(700.0, 700.0);
        let plateau = far(800.0, 200.0);
        let height = far(250.0, 820.0);
        if (peak > 30.0 && peak <= 200.0) || (plateau > 90.0 && plateau <= 180.0) {
            slope[i] = 0.9;
        } else if height > 30.0 && height <= 200.0 {
            slope[i] = 0.5;
        }
        if x >= 1280.0 {
            lo[i] = -30.0;
        }
    }
    let class = |family: i64, max_slope: f64, depth: f64| MoveClassMsg {
        family,
        max_slope,
        depth,
        xsize: 2,
        zsize: 2,
        ..MoveClassMsg::default()
    };
    let terrain = TerrainMsg {
        frame: 30,
        cell: 16,
        nx,
        nz: 128,
        h: lo.clone(),
        lo: lo.clone(),
        hi: lo,
        slope,
        classes: [
            ("mtank3".to_string(), class(0, 0.33, 15.0)),
            ("mbot3".to_string(), class(1, 0.6, 22.0)),
            ("boat3".to_string(), class(3, 1.0, 10.0)),
        ]
        .into_iter()
        .collect(),
        ..TerrainMsg::default()
    };
    // our commander builds the plants named; each plant one constructor; the air plant's flies
    let world = |plants: &str| {
        let line = format!(
            r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{{"id":1,"def":"armcom","x":100,"z":100,"hp":80,"max_hp":90,"build":1,"queue":0,"idle":true,"building":-1}}],"enemies":[],"events":[],"defs":[{{"name":"armcom","speed":36,"builder":true,"commander":true,"build_options":["armmex",{plants}]}},{{"name":"armmex","extractor":true}},{{"name":"armvp","factory":true,"build_options":["armcv"]}},{{"name":"armlab","factory":true,"build_options":["armck"]}},{{"name":"armsy","factory":true,"build_options":["armcs"]}},{{"name":"armap","factory":true,"build_options":["armca"]}},{{"name":"armcv","speed":50,"builder":true,"move":"mtank3","build_options":["armmex"]}},{{"name":"armck","speed":36,"builder":true,"move":"mbot3","build_options":["armmex"]}},{{"name":"armcs","speed":60,"builder":true,"move":"boat3","build_options":["armmex"]}},{{"name":"armca","speed":200,"builder":true,"air":true,"build_options":["armmex"]}}],"metal_spots":[{{"x":200,"z":500,"worth":2.0,"free":true}},{{"x":700,"z":700,"worth":2.0,"free":true}},{{"x":800,"z":200,"worth":2.0,"free":true}},{{"x":250,"z":820,"worth":2.0,"free":true}},{{"x":1800,"z":1000,"worth":2.0,"free":true}}]}}"#
        );
        let Msg::State(st) = protocol::parse(&line).expect("a message") else {
            panic!("a state")
        };
        let mut w = World::new(30, 30);
        w.update(&st, &[]);
        w
    };
    let mut w = world(r#""armvp","armlab","armsy","armap""#);
    // before the terrain: nowhere
    assert_eq!(
        read(&w, binding::Q_NEEDS_PLANE, &[p(700, 700)]),
        Val::Bool(false)
    );
    assert_eq!(read(&w, binding::Q_PLANE_SPOTS, &[]), Val::Num(0));
    w.terrain.set(terrain.clone()).expect("a terrain");
    let needs = |w: &World, x, z| read(w, binding::Q_NEEDS_PLANE, &[p(x, z)]) == Val::Bool(true);
    assert!(!needs(&w, 200, 500), "a vehicle drives there");
    assert!(needs(&w, 700, 700), "a peak without flat ground");
    assert!(!needs(&w, 800, 200), "ground to set a vehicle down on");
    assert!(!needs(&w, 250, 820), "a bot climbs there");
    assert!(!needs(&w, 1800, 1000), "a ship reaches it");
    assert_eq!(read(&w, binding::Q_PLANE_SPOTS, &[]), Val::Num(1_000));
    assert_eq!(
        read(&w, binding::Q_NEEDS_PLANE, &[Val::None]),
        Val::Bool(false)
    );
    // without the bot lab and the shipyard the height and the sea need a plane too
    let mut w = world(r#""armvp","armap""#);
    w.terrain.set(terrain).expect("a terrain");
    assert!(needs(&w, 250, 820));
    assert!(needs(&w, 1800, 1000));
    assert_eq!(read(&w, binding::Q_PLANE_SPOTS, &[]), Val::Num(3_000));
}

#[test]
fn a_spy_bot_is_no_constructor() {
    let loops = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.think_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let text = "query t_spy: set(own_unit) = own(spy)\nquery t_con: set(own_unit) = own(constructor)\nquery t_com: set(own_unit) = own(combat)\nquery t_oth: set(own_unit) = own(other)\nquery t_rep: set(own_unit) = repairers()\nquery t_eng: set(own_unit) = engaged_builders()\nquery t_gho: set(own_unit) = own_kind(ghost)\n";
    let source = |path: &str, text: &str| taclang::Source {
        path: path.into(),
        text: text.into(),
        first_line: 1,
    };
    let loaded = runtime::load_sources_021(
        vec![source("loops.tacl", loops), source("t.tacl", text)],
        "[bar]\nthink_s = 1\n",
    )
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let rt = Runtime::new(loaded).expect("a runtime");
    let unit = |id: i64, def: &str, x: i64| {
        format!(
            r#"{{"id":{id},"def":"{def}","x":{x},"z":500,"hp":80,"max_hp":90,"build":1,"queue":0,"idle":true,"building":-1}}"#
        )
    };
    // an armed enemy in sight whose range reaches both
    let line = format!(
        r#"{{"v":1,"type":"state","seq":1,"frame":30,"units":[{},{}],"enemies":[{{"id":9,"def":"foe","team":1,"x":600,"z":500}}],"defs":[{{"name":"armspy","speed":65,"builder":true,"build_speed":50,"weapons":1,"radius":19}},{{"name":"armck","speed":36,"builder":true,"build_speed":80}},{{"name":"foe","speed":50,"weapons":1,"ground_weapons":1,"range":300,"ground_range":300}}],"events":[]}}"#,
        unit(1, "armspy", 500),
        unit(2, "armck", 520)
    );
    let Msg::State(st) = protocol::parse(&line).expect("a message") else {
        panic!("a state")
    };
    let mut w = World::new(30, 30);
    w.update(&st, &[]);
    let class = |n: &str| w.types[w.type_of_name(n).unwrap()].class;
    assert_eq!(class("armspy"), Class::Spy);
    assert_eq!(class("armck"), Class::Constructor);
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &w,
        facts: &facts,
        enums: &enums,
    };
    let read = |q: &str| rt.program.defines[q].call(&ctx, &[]).unwrap();
    let only = |id: i64| Val::Set(Arc::new(vec![Val::Ent(OWN, id)]));
    let none = Val::Set(Arc::new(Vec::new()));
    assert_eq!(read("t_spy"), only(1));
    assert_eq!(read("t_gho"), only(1));
    assert_eq!(read("t_con"), only(2));
    assert_eq!(read("t_com"), none);
    assert_eq!(read("t_oth"), none);
    assert_eq!(read("t_rep"), only(2));
    assert_eq!(read("t_eng"), only(2));
}
