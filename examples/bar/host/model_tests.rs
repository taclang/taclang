// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the model link (model.rs) with the tests' own texts (v0), parameters (testdata/params.toml) and recorded
//! bridge messages; the runner is a channel and a buffer, no socket and no model.

use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use taclang::compile::Val;

use crate::binding::{Ctx, Enums, Facts};
use crate::model::{self, Config, ModelLink};
use crate::protocol::{self, Msg};
use crate::runtime::{self, Runtime};

fn dir(rel: &str) -> PathBuf {
    // The host is its own package: its folder is the manifest's.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn loaded() -> runtime::Loaded {
    runtime::load(&dir("v0"), &dir("testdata/params.toml"))
        .unwrap_or_else(|e| panic!("{}", e.join("\n")))
}

fn messages(file: &str) -> Vec<Msg> {
    std::fs::read_to_string(dir("testdata").join(file))
        .expect("a test file")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| protocol::parse(l).expect("a message"))
        .collect()
}

/// What the host wrote to the runner, one JSON value a line.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn sent(&self) -> Vec<Value> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

fn cfg(every_s: i64, first_s: i64, hold_ms: u64) -> Config {
    Config {
        addr: "127.0.0.1:1".into(),
        every_s,
        first_s,
        hold_ms,
        token: "t".into(),
        ..Config::default()
    }
}

/// A runtime with the test game's messages taken in, a link to a channel and a sink.
fn setup(
    c: Config,
) -> (
    Runtime,
    ModelLink,
    Sender<Option<String>>,
    Sink,
    Vec<protocol::State>,
) {
    let l = loaded();
    let sources = l.sources.clone();
    let mut rt = Runtime::new(l).expect("a runtime");
    let mut states = Vec::new();
    for m in messages("game_bridge_030.jsonl") {
        match m {
            Msg::Hello(h) => rt.world.hello(&h),
            Msg::State(st) => states.push(*st),
            _ => {}
        }
    }
    let (tx, rx) = mpsc::channel();
    let sink = Sink::default();
    let link = ModelLink::with(c, sources, &rt, Box::new(sink.clone()), rx);
    (rt, link, tx, sink, states)
}

/// The texts' `rally_point` as the program reads it now.
fn rally_point(rt: &Runtime) -> Val {
    let enums = Enums::new(&rt.program.enums).unwrap();
    let facts = Facts::default();
    let ctx = Ctx {
        w: &rt.world,
        facts: &facts,
        enums: &enums,
    };
    rt.program.defines["rally_point"].call(&ctx, &[]).unwrap()
}

fn set(id: u64, values: Value, ttl_s: i64) -> Option<String> {
    Some(
        json!({"v": 1, "type": "set", "id": id, "values": values, "ttl_s": ttl_s, "why": "a test"})
            .to_string(),
    )
}

fn done(turn: u64) -> Option<String> {
    Some(json!({"v": 1, "type": "done", "turn": turn}).to_string())
}

#[test]
fn a_recompile_with_other_values_changes_only_the_constants() {
    let l = loaded();
    let sources = l.sources.clone();
    let mut rt = Runtime::new(l).unwrap();
    for m in messages("game_bridge_030.jsonl") {
        match m {
            Msg::Hello(h) => rt.world.hello(&h),
            Msg::State(st) => {
                rt.think(&st);
            }
            _ => {}
        }
    }
    let before = rally_point(&rt);
    let mut p = rt.program.params.clone();
    p.insert("bar.rally_elmos".into(), 2400.0);
    let program = runtime::compile_with(&sources, &p).unwrap();
    rt.swap_program(program).unwrap();
    let after = rally_point(&rt);
    assert_ne!(before, after, "the rally point moves with rally_elmos");
    // the values reach type_param's table too (World::type_params, the bar.* keys)
    assert_eq!(rt.world.type_params.get("bar.rally_elmos"), Some(&2400.0));
    // The same texts with the file's values give the first point again.
    let base = runtime::compile_with(&sources, &loaded().program.params).unwrap();
    let file_value = loaded().program.params.get("bar.rally_elmos").copied();
    rt.swap_program(base).unwrap();
    assert_eq!(rally_point(&rt), before);
    assert_eq!(
        rt.world.type_params.get("bar.rally_elmos").copied(),
        file_value
    );
    // A program of other texts is refused: one file fewer.
    let fewer: Vec<_> = sources
        .iter()
        .filter(|s| s.path != "defence.tacl")
        .cloned()
        .collect();
    let other = runtime::compile_with(&fewer, &loaded().program.params);
    if let Ok(other) = other {
        assert!(rt.swap_program(other).is_err());
    }
}

#[test]
fn a_set_applies_what_may_be_set_and_refuses_the_rest_with_reasons() {
    let (mut rt, mut link, _tx, _sink, _) = setup(cfg(60, 60, 50));
    let msg: Value = serde_json::from_str(
        &set(
            7,
            json!({"bar.rally_elmos": 2000, "host.memory_s": 5, "bar.root_s": 9, "bar.nope": 1,
                   "bar.factory_queue": [1], "bar.wave_size": "no_such_kind"}),
            120,
        )
        .unwrap(),
    )
    .unwrap();
    let (ack, line) = link.apply_set(&mut rt, &msg, 100);
    assert_eq!(ack["type"], "ack");
    assert_eq!(ack["id"], 7);
    let applied: Vec<&str> = ack["applied"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect();
    assert_eq!(applied, ["bar.rally_elmos"]);
    assert_eq!(ack["applied"][0]["until_s"], 220);
    let reason = |k: &str| {
        ack["refused"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == k)
            .map(|r| r["reason"].as_str().unwrap().to_string())
            .unwrap_or_else(|| panic!("{k} not refused: {ack}"))
    };
    assert!(reason("host.memory_s").contains("host parameter"));
    assert!(reason("bar.root_s").contains("cycle of loop"));
    assert!(reason("bar.nope").contains("not a parameter"));
    assert!(reason("bar.factory_queue").contains("a number"));
    assert!(reason("bar.wave_size").contains("names no kind"));
    assert_eq!(link.overrides["bar.rally_elmos"].value, 2000.0);
    assert_eq!(line["t"], "model");
    assert_eq!(line["ev"], "set");
    assert_eq!(line["why"], "a test");
    // The time to live is bounded; "auto" hands the value back at once.
    let msg: Value =
        serde_json::from_str(&set(8, json!({"bar.wave_size": 5}), 999_999).unwrap()).unwrap();
    let (ack, _) = link.apply_set(&mut rt, &msg, 100);
    assert_eq!(ack["applied"][0]["until_s"], 100 + model::TTL_MAX_S);
    let msg: Value =
        serde_json::from_str(&set(9, json!({"bar.rally_elmos": "auto"}), 60).unwrap()).unwrap();
    let (ack, _) = link.apply_set(&mut rt, &msg, 101);
    assert_eq!(ack["applied"][0]["value"], "auto");
    assert!(!link.overrides.contains_key("bar.rally_elmos"));
    assert_eq!(link.params_now()["bar.rally_elmos"], 800.0);
    assert_eq!(link.params_now()["bar.wave_size"], 5.0);
}

#[test]
fn a_decision_point_holds_until_done_and_the_value_lapses_at_its_end() {
    let (mut rt, mut link, tx, sink, states) = setup(cfg(1, 0, 5_000));
    // The runner's answers to the first turn, waiting in the channel: one value for 10 game seconds, then done.
    tx.send(set(1, json!({"bar.rally_elmos": 2400}), 10))
        .unwrap();
    tx.send(done(1)).unwrap();
    let st = &states[0];
    let out = rt.think(st);
    let base_point = rally_point(&rt);
    let now = rt.world.now;
    let lines = link.after_think(&mut rt, &out.record, now);
    let evs: Vec<&str> = lines.iter().map(|l| l["ev"].as_str().unwrap()).collect();
    assert_eq!(evs, ["turn", "set", "held"], "{lines:?}");
    assert_eq!(lines[2]["end"], "done");
    assert_ne!(
        rally_point(&rt),
        base_point,
        "the value is in force after the turn"
    );
    let sent = sink.sent();
    assert_eq!(sent[0]["type"], "turn");
    assert_eq!(sent[0]["turn"], 1);
    let digest = &sent[0]["digest"];
    for part in [
        "time",
        "resources",
        "own",
        "enemies",
        "since_last_turn",
        "overrides",
    ] {
        assert!(
            digest.get(part).is_some(),
            "the digest has {part}: {digest}"
        );
    }
    assert!(
        digest.to_string().len() < 10_000,
        "the digest stays under 10,000 characters"
    );
    assert_eq!(sent[1]["type"], "ack");
    assert_eq!(sent[1]["applied"][0]["key"], "bar.rally_elmos");
    // Before a think past its end the value lapses and the file's value is read again.
    let lines = link.before_think(&mut rt, now + 10);
    assert_eq!(lines[0]["ev"], "lapsed", "{lines:?}");
    assert!(link.overrides.is_empty());
    assert_eq!(rally_point(&rt), base_point);
}

#[test]
fn a_silent_runner_holds_the_game_no_longer_than_the_hold_limit_and_a_closed_link_ends_the_turns() {
    let (mut rt, mut link, tx, _sink, states) = setup(cfg(1, 0, 40));
    let out = rt.think(&states[0]);
    let now = rt.world.now;
    let lines = link.after_think(&mut rt, &out.record, now);
    assert_eq!(lines.last().unwrap()["end"], "hold_limit");
    assert_eq!(link.late, 1);
    // A done for an older turn does not end the hold of the next.
    tx.send(done(1)).unwrap();
    tx.send(done(2)).unwrap();
    let out = rt.think(&states[1]);
    let lines = link.after_think(&mut rt, &out.record, now + 5);
    let evs: Vec<&str> = lines.iter().map(|l| l["ev"].as_str().unwrap()).collect();
    assert_eq!(evs, ["turn", "done_stale", "held"], "{lines:?}");
    assert_eq!(lines.last().unwrap()["end"], "done");
    // The runner goes: no more turns, nothing held.
    drop(tx);
    let out = rt.think(&states[2]);
    let lines = link.after_think(&mut rt, &out.record, now + 10);
    assert_eq!(lines.last().unwrap()["end"], "closed");
    assert!(!link.attached);
    let out = rt.think(&states[3]);
    assert!(link.after_think(&mut rt, &out.record, now + 20).is_empty());
}

#[test]
fn decision_points_come_every_so_many_game_seconds_from_the_first() {
    let (mut rt, mut link, tx, _sink, states) = setup(cfg(30, 20, 1_000));
    tx.send(done(1)).unwrap();
    let out = rt.think(&states[0]);
    assert!(
        link.after_think(&mut rt, &out.record, 19).is_empty(),
        "no turn before the first"
    );
    assert!(
        !link.after_think(&mut rt, &out.record, 20).is_empty(),
        "the first at 20"
    );
    assert!(
        link.after_think(&mut rt, &out.record, 49).is_empty(),
        "none before 50"
    );
    assert_eq!(link.next_at, 50);
    assert_eq!(link.tally.thinks, 1, "counted since the turn");
}

#[test]
fn the_tally_counts_outcomes_orders_refusals_and_losses() {
    let mut t = model::Tally::default();
    t.observe(&json!({
        "decisions": [{"rule": "a", "outcome": "fired"}, {"rule": "b", "outcome": "held"},
                      {"rule": "c", "outcome": "refused"}],
        "orders": [{"rule": "a"}, {"rule": "a"}],
        "rejected": [{"rule": "a"}],
        "events": [{"event": "lost", "note": "armpw"}, {"event": "finished", "note": "armmex"}],
        "marks": [{}, {}]
    }));
    let v = t.to_json(30);
    assert_eq!(v["forms"][0]["form"], "a");
    assert_eq!(v["forms"][0]["orders"], 2);
    assert_eq!(v["forms"][1]["form"], "c");
    assert_eq!(v["forms"][1]["refused"], 1);
    assert_eq!(v["forms_only_held"], 1);
    assert_eq!(v["rejected_by_form"]["a"], 1);
    assert_eq!(v["lost"]["armpw"], 1);
    assert_eq!(v["finished"]["armmex"], 1);
    assert_eq!(v["marks_set"], 2);
    assert_eq!(model::clock(125), "2:05");
}

#[test]
fn the_digest_always_lists_the_commander_and_each_factory() {
    let (mut rt, link, _tx, _sink, states) = setup(cfg(60, 60, 50));
    let mut last = None;
    for st in &states {
        last = Some(rt.think(st));
    }
    let rec = last.unwrap().record;
    let d = link.digest(&rt, &rec, rt.world.now);
    let com = d["own"]["commander"].as_array().unwrap();
    assert_eq!(com.len(), 1, "{d}");
    assert_eq!(com[0]["type"], "armcom");
    assert!(com[0]["hp_pct"].is_number() && com[0]["at"].is_array());
    let factories = d["own"]["factories"].as_array().unwrap();
    let in_world = rt
        .world
        .units
        .values()
        .filter(|u| rt.world.types[u.ty].class == crate::world::Class::Factory)
        .count();
    assert_eq!(factories.len(), in_world);
    for f in factories {
        for k in [
            "id",
            "type",
            "done",
            "idle",
            "queue",
            "producing",
            "production",
        ] {
            assert!(f.get(k).is_some(), "{k} in {f}");
        }
    }
    assert!(d["marks_in_force"].is_array());
}

#[test]
fn the_marks_in_force_come_from_the_records_and_run_out() {
    let (_rt, mut link, _tx, _sink, _) = setup(cfg(60, 60, 50));
    link.observe_marks(
        &json!({"marks": [{"fact": "in_wave", "args": ["unit 1"], "until": 20},
                          {"fact": "in_wave", "args": ["unit 2"], "until": 12},
                          {"fact": "factory_hold", "args": [], "until": 30}],
                "reactions": [{"marks": [{"fact": "raided", "args": [[10, 20]], "until": 15}]}]}),
        10,
    );
    assert_eq!(link.marks["in_wave"].len(), 2);
    assert_eq!(link.marks["raided"].len(), 1);
    let shown = link.marks_json_for_test(10);
    assert_eq!(shown[0]["fact"], "in_wave");
    assert_eq!(shown[0]["n"], 2);
    assert_eq!(shown[0]["left_s"], 10);
    // At 15 the raid mark and one wave mark have run out.
    link.observe_marks(&json!({}), 15);
    assert!(!link.marks.contains_key("raided"));
    assert_eq!(link.marks["in_wave"].len(), 1);
    link.observe_marks(&json!({}), 30);
    assert!(link.marks.is_empty());
}

#[test]
fn the_fixed_keys_are_the_host_keys_and_the_loop_cycles() {
    let rt = Runtime::new(loaded()).unwrap();
    let f = model::fixed_keys(&rt);
    assert!(f.contains_key("host.memory_s"));
    assert!(f.contains_key("bar.root_s"));
    assert!(f.contains_key("bar.think_s"));
    assert!(!f.contains_key("bar.rally_elmos"));
}

// --- the live mode ----------------------------------------------------------------------------

fn live_cfg() -> Config {
    Config {
        live: true,
        safe_forms: vec!["no_such_form*".into()],
        ..cfg(60, 60, 50)
    }
}

fn ask(v: Value) -> Option<String> {
    Some(v.to_string())
}

/// The units the think's orders change the queue of.
fn ordered(out: &runtime::ThinkOut, unit: i64) -> Vec<&'static str> {
    out.orders
        .iter()
        .filter(|o| {
            o.unit == unit
                && !matches!(
                    o.cmd,
                    "fire_state" | "set_target" | "move_state" | "on_off" | "repeat"
                )
        })
        .map(|o| o.cmd)
        .collect()
}

#[test]
fn a_live_group_order_claims_its_units_against_the_texts_and_hands_them_back_at_its_end() {
    let builder = 12902;
    // Without the model the texts give the idle constructor an order in the last state.
    let (mut free, _l, _t, _s, states) = setup(live_cfg());
    let n = states.len();
    for st in &states[..n - 1] {
        free.think(st);
    }
    let out = free.think(&states[n - 1]);
    assert!(
        !ordered(&out, builder).is_empty(),
        "the texts order the constructor: {:?}",
        out.orders
    );

    // The arbiter: the same think with the constructor held by a model order gives it nothing, and the record says why.
    let (mut held, _l, _t, _s, _) = setup(live_cfg());
    held.model_safe = vec!["no_such_form*".into()];
    for st in &states[..n - 1] {
        held.think(st);
    }
    held.model_held.insert(builder, "o1".into());
    let out = held.think(&states[n - 1]);
    assert!(ordered(&out, builder).is_empty(), "{:?}", out.orders);
    assert!(held.model_refused > 0);
    assert!(out.record.to_string().contains("claimed by the model (o1)"));
    // A form named safe still orders it.
    let (mut safe, _l, _t, _s, _) = setup(live_cfg());
    safe.model_safe = vec!["*".into()];
    for st in &states[..n - 1] {
        safe.think(st);
    }
    safe.model_held.insert(builder, "o1".into());
    let out = safe.think(&states[n - 1]);
    assert!(
        !ordered(&out, builder).is_empty(),
        "a safe form orders a held unit: {:?}",
        out.orders
    );

    // The order itself, once the constructor stands finished.
    let (mut rt, mut link, tx, sink, states) = setup(live_cfg());
    rt.model_safe = link.cfg.safe_forms.clone();
    for st in &states {
        let out = rt.think(st);
        let now = rt.world.now;
        link.after_think(&mut rt, &out.record, now);
    }
    let now = rt.world.now;
    let com = rt
        .world
        .units
        .values()
        .find(|u| rt.world.types[u.ty].class == crate::world::Class::Commander)
        .map(|u| u.id)
        .unwrap();
    tx.send(ask(
        json!({"v": 1, "type": "order", "id": 1, "units": [builder, com, 999_999], "action": "move",
                       "points": [[5000, 1000]], "ttl_s": 20, "why": "a test"}),
    ))
    .unwrap();
    let lines = link.poll(&mut rt, now);
    assert_eq!(lines[0]["ev"], "order", "{lines:?}");
    let ack = sink
        .sent()
        .into_iter()
        .find(|m| m["type"] == "ack")
        .unwrap();
    assert_eq!(ack["order"]["name"], "o1");
    assert_eq!(ack["order"]["units"], json!([builder]));
    assert_eq!(
        ack["skipped"].as_array().unwrap().len(),
        2,
        "the commander and an unknown unit: {ack}"
    );
    let out_now = link.take_out();
    assert_eq!(out_now.len(), 1);
    assert_eq!(
        (out_now[0].unit, out_now[0].cmd, out_now[0].at),
        (builder, "move", Some((5000, 1000)))
    );
    assert_eq!(rt.model_held.get(&builder).map(String::as_str), Some("o1"));
    // An idle unit short of its point gets the order again, at most every RESEND_S.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 1, &mut lines);
    assert!(link.take_out().is_empty(), "not again within RESEND_S");
    link.update_orders(&mut rt, now + model::RESEND_S, &mut lines);
    assert_eq!(lines.last().unwrap()["ev"], "order_again", "{lines:?}");
    assert_eq!(link.take_out().len(), 1);
    // A newer order takes the unit; the old one, left without units, ends.
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [builder], "action": "retreat", "points": [[1000, 3400]], "ttl_s": 20, "why": "b"}),
        now,
    );
    assert_eq!(ack["order"]["name"], "o2");
    assert_eq!(ack["ended"], json!(["o1"]));
    link.take_out();
    // At its end the unit goes back to the texts and the runner is told.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 20, &mut lines);
    assert_eq!(lines[0]["ev"], "order_end");
    assert_eq!(lines[0]["reason"], "its time to live is over");
    assert!(rt.model_held.is_empty() && link.orders.is_empty());
    assert!(sink
        .sent()
        .iter()
        .any(|m| m["type"] == "order_end" && m["name"] == "o2"));
}

#[test]
fn a_live_order_is_refused_with_a_reason_and_a_hold_is_a_stop_with_a_bounded_time() {
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let bad = [
        (
            json!({"units": [12902], "action": "dance", "points": [[1, 1]], "why": "x"}),
            "action",
        ),
        (
            json!({"units": [12902], "action": "move", "why": "x"}),
            "needs points",
        ),
        (
            json!({"units": [12902], "action": "attack", "target": 5, "why": "x"}),
            "target",
        ),
        (
            json!({"units": [12902], "action": "move", "points": [[1, 1]], "why": " "}),
            "why",
        ),
        (
            json!({"units": [1], "action": "move", "points": [[1, 1]], "why": "x"}),
            "no unit",
        ),
    ];
    for (i, (m, want)) in bad.iter().enumerate() {
        let mut m = m.clone();
        m["id"] = json!(i);
        let (ack, line) = link.apply_order(&mut rt, &m, 30);
        assert!(ack["refused"].as_str().unwrap().contains(want), "{ack}");
        assert_eq!(line["ev"], "order_refused");
    }
    assert!(link.orders.is_empty() && rt.model_held.is_empty());
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 9, "units": [12902], "action": "hold", "ttl_s": 5, "why": "x"}),
        30,
    );
    assert_eq!(
        ack["order"]["left_s"],
        model::ORDER_TTL_MIN_S,
        "the time to live is bounded"
    );
    // A hold fights to its units' place (it engages what comes into reach there).
    let held = link.take_out();
    let at = rt.world.units.get(&12902).map(|u| (u.x, u.z));
    assert_eq!((held[0].cmd, held[0].at), ("fight", at));
    // A hold is not given again while the unit stands idle at its place.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 30 + model::RESEND_S, &mut lines);
    assert!(link.take_out().is_empty() && lines.is_empty(), "{lines:?}");
}

#[test]
fn a_live_order_carries_its_posture_to_the_texts_and_loses_it_at_its_end() {
    // attack and fight trade by default, the others survive; the order may say either; the texts read it with
    // model_posture (0 without an order).
    use taclang::compile::Host;
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let posture = |rt: &Runtime| {
        let enums = Enums::new(&rt.program.enums).unwrap();
        let ctx = Ctx {
            w: &rt.world,
            facts: &rt.facts,
            enums: &enums,
        };
        ctx.query(
            crate::binding::Q_MODEL_POSTURE,
            &[Val::Ent(crate::binding::OWN, 12902)],
        )
        .unwrap()
    };
    assert_eq!(posture(&rt), Val::Num(0));
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": [12902], "action": "fight", "points": [[1000, 1000]], "ttl_s": 20, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "trade", "{ack}");
    assert_eq!(posture(&rt), Val::Num(2 * 1000));
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [12902], "action": "fight", "points": [[1000, 1000]], "posture": "survive",
                "ttl_s": 20, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "survive");
    assert_eq!(posture(&rt), Val::Num(1000));
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 3, "units": [12902], "action": "move", "points": [[1000, 1000]], "ttl_s": 20, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "survive");
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 4, "units": [12902], "action": "move", "points": [[1, 1]], "posture": "dance", "why": "x"}),
        30,
    );
    assert!(
        ack["refused"].as_str().unwrap().contains("posture"),
        "{ack}"
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 60, &mut lines);
    assert!(rt.model_held.is_empty(), "{lines:?}");
    assert_eq!(posture(&rt), Val::Num(0), "the posture ends with its order");
}

#[test]
fn a_trade_order_keeps_its_units_against_micro_steps_away_from_its_goal() {
    // A step that takes a trading unit more than bar.mo_away_elmos farther from its order's goal is
    // refused; a step toward or across it, a survive order's units and units without an order are not touched. Without
    // it a tower step-out can pull the ordered units back again and again so that none reaches its goal.
    use crate::protocol::Order;
    use taclang::compile::Host;
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let u = 12902;
    let at = rt.world.units.get(&u).map(|x| (x.x, x.z)).unwrap();
    let goal = (at.0 + 1000, at.1);
    let step = |to: (i64, i64)| Order {
        unit: u,
        cmd: "micro_step",
        at: Some(to),
        ..Order::default()
    };
    let away = step((at.0 - 120, at.1));
    let toward = step((at.0 + 120, at.1));
    let across = step((at.0, at.1 + 70));
    let goal_q = |rt: &Runtime| {
        let enums = Enums::new(&rt.program.enums).unwrap();
        let ctx = Ctx {
            w: &rt.world,
            facts: &rt.facts,
            enums: &enums,
        };
        ctx.query(
            crate::binding::Q_MODEL_GOAL,
            &[Val::Ent(crate::binding::OWN, u)],
        )
        .unwrap()
    };
    assert_eq!(goal_q(&rt), Val::None, "no order, no goal");
    assert!(
        rt.model_keeps(&away).is_none(),
        "no order: the micro decides"
    );
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": [u], "action": "fight", "points": [[goal.0, goal.1]], "ttl_s": 60, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "trade", "{ack}");
    assert_eq!(goal_q(&rt), crate::binding::point(goal));
    let why = rt
        .model_keeps(&away)
        .expect("a step away from the goal yields");
    assert!(
        why.contains("keeps the model's order (o1)") && why.contains("120 farther"),
        "{why}"
    );
    assert!(rt.model_keeps(&toward).is_none());
    assert!(
        rt.model_keeps(&across).is_none(),
        "a dodge's step across passes"
    );
    rt.world
        .type_params
        .insert("bar.mo_away_elmos".into(), 200.0);
    assert!(rt.model_keeps(&away).is_none(), "within the budget");
    rt.world
        .type_params
        .insert("bar.mo_away_elmos".into(), 80.0);
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [u], "action": "move", "points": [[goal.0, goal.1]], "ttl_s": 60, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "survive");
    assert!(
        rt.model_keeps(&away).is_none(),
        "a survive order's units may step away"
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 120, &mut lines);
    assert_eq!(goal_q(&rt), Val::None, "the goal ends with its order");
}

#[test]
fn a_spread_trade_order_gathers_at_a_rally_and_goes_in_together() {
    // A trade order (fight or attack) whose units stand spread far from the goal first moves them to a
    // rally bar.mo_gather_back_elmos short of the goal; once bar.mo_gather_share stand within bar.mo_gather_elmos of it
    // (or at bar.mo_gather_s) all get the order itself. A survive order never gathers. Without it many units are absent
    // when the fight starts.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let fighters: Vec<i64> = rt
        .world
        .units
        .values()
        .filter(|u| {
            u.done
                && matches!(
                    rt.world.types[u.ty].class,
                    crate::world::Class::Combat | crate::world::Class::Constructor
                )
        })
        .map(|u| u.id)
        .take(2)
        .collect();
    assert_eq!(
        fighters.len(),
        2,
        "two finished units that take group orders in the recorded states"
    );
    let (a, b) = (fighters[0], fighters[1]);
    let place = |rt: &mut Runtime, u: i64, p: (i64, i64)| {
        let x = rt.world.units.get_mut(&u).unwrap();
        (x.x, x.z) = p;
    };
    place(&mut rt, a, (1000, 1000));
    place(&mut rt, b, (2000, 1000));
    let (ack, _) = link.apply_order(&mut rt, &json!({"id": 2, "units": [a, b], "action": "fight", "points": [[5000, 1000]], "ttl_s": 120, "why": "x"}), 30);
    // The median (1000, 1000), 4,000 from the goal; one of two within 450 of it: the rally 1,100 short of the goal.
    assert_eq!(ack["order"]["rally"], json!([3900, 1000]), "{ack}");
    let out = link.take_out();
    assert_eq!(out.len(), 2);
    assert!(
        out.iter()
            .all(|o| o.cmd == "move" && o.at == Some((3900, 1000))),
        "{out:?}"
    );
    // One there: not yet.
    place(&mut rt, a, (3900, 1000));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 31, &mut lines);
    assert!(link.take_out().iter().all(|o| o.cmd == "move"));
    // Both there: the fight, for both.
    place(&mut rt, b, (3850, 1050));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 32, &mut lines);
    let out = link.take_out();
    assert_eq!(out.len(), 2, "{out:?}");
    assert!(
        out.iter()
            .all(|o| o.cmd == "fight" && o.at == Some((5000, 1000))),
        "{out:?}"
    );
    assert!(
        lines.iter().any(|l| l["ev"] == "order_rallied"),
        "{lines:?}"
    );
    // Together already, or near the goal, or a survive order: no rally.
    place(&mut rt, a, (2000, 1000));
    place(&mut rt, b, (2100, 1000));
    let (ack, _) = link.apply_order(&mut rt, &json!({"id": 3, "units": [a, b], "action": "fight", "points": [[5000, 1000]], "ttl_s": 120, "why": "x"}), 40);
    assert!(ack["order"].get("rally").is_none(), "together: {ack}");
    place(&mut rt, a, (1000, 1000));
    place(&mut rt, b, (2000, 1000));
    let (ack, _) = link.apply_order(&mut rt, &json!({"id": 4, "units": [a, b], "action": "fight", "points": [[2200, 1000]], "ttl_s": 120, "why": "x"}), 40);
    assert!(ack["order"].get("rally").is_none(), "near: {ack}");
    let (ack, _) = link.apply_order(&mut rt, &json!({"id": 5, "units": [a, b], "action": "move", "points": [[5000, 1000]], "ttl_s": 120, "why": "x"}), 40);
    assert!(ack["order"].get("rally").is_none(), "survive: {ack}");
    // At its time the rally ends whoever is there.
    let (ack, _) = link.apply_order(&mut rt, &json!({"id": 6, "units": [a, b], "action": "fight", "points": [[5000, 1000]], "ttl_s": 120, "why": "x"}), 50);
    assert!(ack["order"].get("rally").is_some());
    link.take_out();
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 80, &mut lines);
    assert!(link.take_out().iter().all(|o| o.cmd == "fight"));
}

/// Five units of ours that take group orders, retyped: two Pawns (range 180, 370 health), a Centurion (325, 1,590), a
/// Mace (380, 1,000) and a Rocketeer (475, 720), at the given places.
fn push_group(rt: &mut Runtime, at: [(i64, i64); 5]) -> Vec<i64> {
    // the recorded states have two such units: five copies of one, with ids of their own
    let template = rt
        .world
        .units
        .values()
        .find(|u| {
            u.done
                && matches!(
                    rt.world.types[u.ty].class,
                    crate::world::Class::Combat | crate::world::Class::Constructor
                )
        })
        .cloned()
        .expect("a finished unit that takes group orders in the recorded states");
    let mut ids = Vec::new();
    for (i, name) in ["armpw", "armpw", "armwar", "armham", "armrock"]
        .iter()
        .enumerate()
    {
        let t = rt
            .world
            .type_of_name(name)
            .expect("the type in the recorded definitions");
        let mut x = template.clone();
        x.id = 990_001 + i as i64;
        x.ty = t;
        (x.x, x.z) = at[i];
        x.idle = true;
        rt.world.units.insert(x.id, x);
        ids.push(990_001 + i as i64);
    }
    ids
}

fn place_at(rt: &mut Runtime, u: i64, p: (i64, i64)) {
    let x = rt.world.units.get_mut(&u).unwrap();
    (x.x, x.z) = p;
}

fn given(out: &[crate::protocol::Order], u: i64) -> Option<(&'static str, Option<(i64, i64)>)> {
    out.iter()
        .rev()
        .find(|o| o.unit == u)
        .map(|o| (o.cmd, o.at))
}

#[test]
fn a_push_marches_from_the_rally_at_the_slowest_speed_in_formation_by_range() {
    // The push formation by range: at the rally and 30 s later the
    // brawlers stand in front (the durable Centurion and Mace 60 ahead), the Rocketeer behind by its range, side by
    // side across the way; the front walks at the slowest unit's speed (the Centurion's 45 x 0.9). Without the march
    // the units leave the rally at their own speeds and the long-ranged ones walk in front.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (2000, 1000),
            (1900, 1000), // (none past the rally: each walks to it first)
        ],
    );
    let (pawn_a, pawn_b, centurion, mace, rocketeer) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    rt.world
        .type_params
        .insert("bar.mo_form_lead_elmos".into(), 60.0);
    // The model places its own rally (the host's rally can lie inside a tower's reach).
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[6000, 1000]], "rally": [2000, 1000], "ttl_s": 300, "assault": true,
                "why": "the push"}),
        30,
    );
    assert_eq!(ack["order"]["rally"], json!([2000, 1000]), "{ack}");
    assert_eq!(
        ack["order"]["formation"],
        json!({"front": 4, "behind": 1}),
        "{ack}"
    );
    assert!(link
        .take_out()
        .iter()
        .all(|o| o.cmd == "move" && o.at == Some((2000, 1000))));
    // At the rally: all there, the march begins; each to its place 250 ahead of the front (walked 0).
    for (u, p) in ids.iter().zip([
        (2000, 1000),
        (2020, 1000),
        (2000, 1040),
        (1980, 990),
        (2010, 960),
    ]) {
        place_at(&mut rt, *u, p);
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 31, &mut lines);
    assert!(
        lines
            .iter()
            .any(|l| l["ev"] == "order_march" && l["speed"] == json!(40.5)),
        "{lines:?}"
    );
    let out = link.take_out();
    assert_eq!(
        given(&out, centurion),
        Some(("fight", Some((2310, 1000)))),
        "the Centurion leads: {out:?}"
    );
    assert_eq!(
        given(&out, mace),
        Some(("fight", Some((2310, 1050)))),
        "the Mace beside it"
    );
    assert_eq!(
        given(&out, pawn_a),
        Some(("fight", Some((2250, 1000)))),
        "the Pawns the front"
    );
    assert_eq!(given(&out, pawn_b), Some(("fight", Some((2250, 1050)))));
    // the Rocketeer 150 + (475 - 400) x 0.8 = 210 behind the front
    assert_eq!(
        given(&out, rocketeer),
        Some(("fight", Some((2040, 1000)))),
        "the Rocketeer behind"
    );
    // 30 s later the front has walked 40.5 x 30 = 1,215: every place moved on with it, the order the same.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 61, &mut lines);
    let out = link.take_out();
    assert_eq!(
        given(&out, centurion),
        Some(("fight", Some((3525, 1000)))),
        "{out:?}"
    );
    assert_eq!(given(&out, pawn_a), Some(("fight", Some((3465, 1000)))));
    assert_eq!(given(&out, rocketeer), Some(("fight", Some((3255, 1000)))));
    // Not again while the front moved less than bar.mo_march_resend_elmos (150): 3 s is 122.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 64, &mut lines);
    assert!(link.take_out().is_empty());
    // The front reaches the goal at 31 + 4,000 / 40.5 = 130: the march ends, each to its place at the goal.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 131, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_marched"),
        "{lines:?}"
    );
    let out = link.take_out();
    assert_eq!(
        given(&out, pawn_a),
        Some(("fight", Some((6000, 1000)))),
        "{out:?}"
    );
    assert_eq!(given(&out, rocketeer), Some(("fight", Some((5790, 1000)))));
    // Small groups (fewer than bar.mo_form_min_units, 4) neither march nor form.
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [pawn_a, rocketeer], "action": "fight", "points": [[9000, 1000]], "ttl_s": 300, "why": "x"}),
        140,
    );
    assert!(
        ack["order"].get("formation").is_none() && ack["order"].get("march").is_none(),
        "{ack}"
    );
}

#[test]
fn a_push_formation_faces_an_enemy_group_that_comes_near_its_goal() {
    // A formation on the way to its goal faces the goal with its brawlers while the enemy can come from
    // the flank. The push of the test above at its goal; an enemy group 600 south of the goal: the long-ranged
    // Rocketeer stands 210 behind the goal away from it (not on the way's side), the durable Centurion 60 toward it.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (2000, 1000),
            (2100, 1000),
        ],
    );
    let (pawn_a, centurion, rocketeer) = (ids[0], ids[2], ids[4]);
    rt.world
        .type_params
        .insert("bar.mo_form_lead_elmos".into(), 60.0);
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[6000, 1000]], "rally": [2000, 1000], "ttl_s": 300, "assault": true,
                "why": "the push"}),
        30,
    );
    assert!(ack["order"].get("formation").is_some(), "{ack}");
    link.take_out();
    for (u, p) in ids.iter().zip([
        (2000, 1000),
        (2020, 1000),
        (2000, 1040),
        (1980, 990),
        (2010, 960),
    ]) {
        place_at(&mut rt, *u, p);
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 31, &mut lines);
    link.take_out();
    // No enemy near: at the goal the formation faces the way (the Rocketeer 210 short of the goal on the way).
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 131, &mut lines);
    let out = link.take_out();
    assert_eq!(
        given(&out, rocketeer),
        Some(("fight", Some((5790, 1000)))),
        "{out:?}"
    );
    // Two armed enemies seen now 600 and 650 south of the goal: the formation turns to face their mean place.
    let t = rt.world.type_of_name("armwar").unwrap();
    rt.world.types[t].def.dps = 60.0;
    let now = rt.world.now;
    for (id, z) in [(900_011, 1600), (900_012, 1650)] {
        rt.world.enemies.insert(
            id,
            crate::world::EnemyMem {
                id,
                ty: Some(t),
                x: 6000,
                z,
                seen: now,
                vel: (0.0, 0.0),
                moved: 0,
                hp: None,
                svel: (0.0, 0.0),
                smoved: 0,
                typed_frame: 0,
                bp: None,
                son_frame: 0,
            },
        );
    }
    for u in &ids {
        rt.world.units.get_mut(u).unwrap().idle = false;
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 135, &mut lines);
    let out = link.take_out();
    assert_eq!(
        given(&out, rocketeer),
        Some(("fight", Some((6000, 790)))),
        "faces the group: {out:?}"
    );
    // the Centurion's place moved 60 (under bar.mo_march_resend_elmos): not sent again
    assert!(
        given(&out, centurion).is_none() && given(&out, pawn_a).is_none(),
        "{out:?}"
    );
}

#[test]
fn a_trade_order_holds_at_its_goal_leashes_its_chasers_and_joins_a_fight_near_it() {
    // (bar.mo_leash_elmos, bar.mo_join_elmos) A held order, the leash of chasing units and the join of
    // idle units to a fight nearby: without them a push ends "arrived" and the texts take the units home, units chase
    // far past their goal, and others stand idle beside the fight.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (4000, 1000),
            (4050, 1000),
            (4000, 1050),
            (4050, 1050),
            (3980, 980),
        ],
    );
    rt.world.hits.clear();
    // (a group too small to form or march)
    rt.world
        .type_params
        .insert("bar.mo_form_min_units".into(), 10.0);
    for (k, v) in [("bar.mo_leash_elmos", 400.0), ("bar.mo_join_elmos", 1000.0)] {
        rt.world.type_params.insert(k.into(), v);
    }
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[5000, 1000]], "ttl_s": 300, "why": "x"}),
        30,
    );
    assert_eq!(ack["order"]["posture"], "trade");
    link.take_out();
    // All at the goal: no "arrived" end, the answer says when it was reached.
    for u in &ids {
        place_at(&mut rt, *u, (5000, 1000));
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 40, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_reached"),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| l["ev"] != "order_end"), "{lines:?}");
    assert_eq!(link.orders["o1"].to_json(40)["reached_s"], 40);
    // A Pawn chasing a Centurion of theirs 600 off the way (from (4000, 1000) to the goal) walks back onto it.
    let t = rt.world.type_of_name("armwar").unwrap();
    // (the recorded definitions carry no `dps`: the Centurion's damage a second is set here)
    rt.world.types[t].def.dps = 60.0;
    let now = rt.world.now;
    rt.world.enemies.insert(
        900_001,
        crate::world::EnemyMem {
            id: 900_001,
            ty: Some(t),
            x: 5000,
            z: 1800,
            seen: now,
            vel: (0.0, 0.0),
            moved: 0,
            hp: None,
            svel: (0.0, 0.0),
            smoved: 0,
            typed_frame: 0,
            bp: None,
            son_frame: 0,
        },
    );
    place_at(&mut rt, ids[0], (5000, 1600));
    rt.world.units.get_mut(&ids[0]).unwrap().idle = false;
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 41, &mut lines);
    assert!(
        lines
            .iter()
            .any(|l| l["ev"] == "order_leash" && l["units"] == json!([ids[0]])),
        "{lines:?}"
    );
    assert_eq!(
        given(&link.take_out(), ids[0]),
        Some(("move", Some((5000, 1000))))
    );
    // Back within 200 of the way: the order again.
    place_at(&mut rt, ids[0], (5000, 1150));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 42, &mut lines);
    assert_eq!(
        given(&link.take_out(), ids[0]),
        Some(("fight", Some((5000, 1000))))
    );
    rt.world.enemies.remove(&900_001);
    // An idle unit of the order goes to a fighter of ours 700 away (no unit of the order) that a seen attacker within
    // its reach hit just now.
    let mut other = rt.world.units.get(&ids[2]).cloned().unwrap();
    other.id = 990_100;
    (other.x, other.z) = (5000, 1700);
    rt.world.units.insert(other.id, other);
    let frame = rt.world.frame;
    rt.world.hits.insert(
        990_100,
        crate::world::HitMem {
            frame,
            attacker_at: Some((5100, 1800)),
            ..Default::default()
        },
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 43, &mut lines);
    assert!(lines.iter().any(|l| l["ev"] == "order_join"), "{lines:?}");
    let out = link.take_out();
    assert_eq!(
        given(&out, ids[1]),
        Some(("fight", Some((5000, 1700)))),
        "{out:?}"
    );
    assert_eq!(
        given(&out, ids[0]),
        None,
        "a unit that is not idle does not join"
    );
    // Fire it cannot answer near that fighter (the attacker beyond its reach: an outranged hit) is no fight to join.
    rt.world.hits.get_mut(&990_100).unwrap().outranged_frame = Some(frame);
    let (_ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 3, "units": [ids[3]], "action": "fight", "points": [[5000, 1000]], "ttl_s": 300, "why": "x"}),
        44,
    );
    link.take_out();
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 45, &mut lines);
    assert!(
        lines
            .iter()
            .all(|l| !(l["ev"] == "order_join" && l["name"] == "o3")),
        "{lines:?}"
    );
}

#[test]
fn the_model_orders_are_noted_in_the_host_queue_and_a_held_order_under_blind_fire_ends() {
    // (bar.mo_hold_blind_health) The bridge reports no fighter's queue: when the model takes units a
    // texts' retreat sent out of a tower's reach, the texts must read their queue as the model's order, or they wait
    // long before giving the retreat again.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (4000, 1000),
            (4050, 1000),
            (4000, 1050),
            (4050, 1050),
            (3980, 980),
        ],
    );
    rt.world.hits.clear();
    // (a group too small to form or march)
    rt.world
        .type_params
        .insert("bar.mo_form_min_units".into(), 10.0);
    // Noted as the texts' own orders are.
    link.apply_order(&mut rt, &json!({"id": 2, "units": ids, "action": "fight", "points": [[5000, 1000]], "ttl_s": 300, "why": "x"}), 31);
    link.take_out_noted(&mut rt);
    assert_eq!(
        rt.world
            .queues
            .get(&ids[0])
            .and_then(|q| q.first())
            .and_then(|j| j.at),
        Some((5000, 1000))
    );
    // At the goal, hit by an unseen shooter (240 health in the last 6 s), none of them with an enemy in view in reach.
    for u in &ids {
        place_at(&mut rt, *u, (5000, 1000));
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 40, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_reached"),
        "{lines:?}"
    );
    let frame = rt.world.frame;
    rt.world.blind_hits.push((frame, (5000, 1000), 240.0));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 41, &mut lines);
    assert!(
        lines.iter().all(|l| l["ev"] != "order_end"),
        "the switch off: held on: {lines:?}"
    );
    rt.world
        .type_params
        .insert("bar.mo_hold_blind_health".into(), 120.0);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 42, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_end"
            && l["reason"] == "its goal reached, under fire it cannot answer"),
        "{lines:?}"
    );
    // Not yet at the goal and not marched: a trade order walking in takes its losses (no end).
    link.apply_order(&mut rt, &json!({"id": 3, "units": ids, "action": "fight", "points": [[5000, 2000]], "ttl_s": 300, "why": "x"}), 43);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 44, &mut lines);
    assert!(
        lines.iter().all(|l| l["ev"] != "order_end"),
        "walking in: {lines:?}"
    );
}

#[test]
fn a_live_turn_comes_on_request_without_a_hold_and_an_obs_follows_every_think() {
    let (mut rt, mut link, tx, sink, states) = setup(live_cfg());
    // Before the first think a request is refused.
    tx.send(ask(json!({"type": "turn_request", "reason": "too early"})))
        .unwrap();
    link.poll(&mut rt, 0);
    assert_eq!(sink.sent()[0]["type"], "turn_refused");
    let out = rt.think(&states[0]);
    let now = rt.world.now;
    let t0 = std::time::Instant::now();
    let lines = link.after_think(&mut rt, &out.record, now);
    assert!(t0.elapsed().as_millis() < 40, "no hold in the live mode");
    assert!(
        lines.iter().all(|l| l["ev"] != "turn"),
        "no cadence turn: {lines:?}"
    );
    let obs = sink
        .sent()
        .into_iter()
        .find(|m| m["type"] == "obs")
        .expect("an obs");
    assert!(obs["units"].as_array().unwrap().len() >= 1 && obs["types"].is_object());
    assert_eq!(obs["units"][0].as_array().unwrap().len(), 8);
    tx.send(ask(
        json!({"type": "turn_request", "reason": "an enemy group in our half"}),
    ))
    .unwrap();
    tx.send(ask(
        json!({"type": "turn_request", "reason": "a second one"}),
    ))
    .unwrap();
    let lines = link.poll(&mut rt, now);
    let evs: Vec<&str> = lines.iter().map(|l| l["ev"].as_str().unwrap()).collect();
    assert_eq!(evs, ["turn", "turn_refused"], "{lines:?}");
    let turn = sink
        .sent()
        .into_iter()
        .find(|m| m["type"] == "turn")
        .unwrap();
    assert_eq!(turn["reason"], "an enemy group in our half");
    assert!(turn["digest"]["orders_in_force"].is_array() && turn["digest"]["own"].is_object());
    tx.send(done(1)).unwrap();
    let lines = link.poll(&mut rt, now);
    assert_eq!(lines[0]["ev"], "turn_done");
    assert!(link.open_turn.is_none());
    // A value whose time is up lapses only at the next turn, while the game stands still (a recompile takes seconds).
    let msg: Value =
        serde_json::from_str(&set(5, json!({"bar.rally_elmos": 2400}), 10).unwrap()).unwrap();
    link.apply_set(&mut rt, &msg, now);
    assert!(
        link.before_think(&mut rt, now + 20).is_empty(),
        "no lapse while the game runs"
    );
    assert!(link.overrides.contains_key("bar.rally_elmos"));
    tx.send(ask(json!({"type": "turn_request", "reason": "cadence"})))
        .unwrap();
    let lines = link.poll(&mut rt, now + 20);
    let evs: Vec<&str> = lines.iter().map(|l| l["ev"].as_str().unwrap()).collect();
    assert_eq!(evs, ["lapsed", "turn"], "{lines:?}");
    assert!(link.overrides.is_empty());
    tx.send(done(2)).unwrap();
    link.poll(&mut rt, now + 20);
    // The types go once: the next obs names only new ones.
    let out = rt.think(&states[1]);
    link.after_think(&mut rt, &out.record, now + 1);
    let last = sink
        .sent()
        .into_iter()
        .filter(|m| m["type"] == "obs")
        .last()
        .unwrap();
    let first_types = obs["types"].as_object().unwrap();
    assert!(last["types"]
        .as_object()
        .unwrap()
        .keys()
        .all(|k| !first_types.contains_key(k)));
}

// --- the runner lines' record and its replay -------------------------------------------------

/// Drives a live link over the test game the way main.rs does: each state is a bridge line; before it the wait (the
/// live runner's lines, which `script` sends there: state index -> lines; then a replay's lines of that wait), then its
/// count, the switch where due, the lines before its think, the think, the obs. Returns each state's answer (frame and
/// orders, the model's included) and the trace lines.
fn drive(
    link: &mut ModelLink,
    rt: &mut Runtime,
    states: &[protocol::State],
    tx: &Sender<Option<String>>,
    script: &[(usize, Value)],
) -> (Vec<String>, Vec<Value>) {
    let mut answers = Vec::new();
    let mut trace = Vec::new();
    for (i, st) in states.iter().enumerate() {
        for (j, v) in script {
            if *j == i {
                tx.send(ask(v.clone())).unwrap();
            }
        }
        let now = rt.world.now;
        trace.extend(link.poll(rt, now));
        trace.extend(link.replay_idle(rt, now));
        link.bridge_n += 1;
        let now = st.frame / rt.world.fps.max(1);
        if link.replay_due(st.frame) {
            trace.push(link.end_replay(st.frame, now));
        }
        trace.extend(link.before_think(rt, now));
        let out = rt.think(st);
        let now = rt.world.now;
        trace.extend(link.after_think(rt, &out.record, now));
        let mut all = out.orders.clone();
        all.extend(link.take_out());
        let shown: Vec<String> = all.iter().map(|o| o.to_json().to_string()).collect();
        answers.push(format!("{}: {}", st.frame, shown.join(",")));
    }
    (answers, trace)
}

/// The test game's runner lines (its 5 states): a turn, a write and the turn's end, a group order of the constructor
/// and a detach before the last state.
fn runner_script(n: usize) -> Vec<(usize, Value)> {
    vec![
        (
            1,
            json!({"v": 1, "type": "turn_request", "reason": "a test turn"}),
        ),
        (
            2,
            json!({"v": 1, "type": "set", "id": 1, "values": {"bar.rally_elmos": 2400}, "ttl_s": 600, "why": "a test"}),
        ),
        (2, json!({"v": 1, "type": "done", "turn": 1})),
        (
            n - 1,
            json!({"v": 1, "type": "order", "id": 2, "units": [12902], "action": "move", "points": [[5000, 1000]],
                      "ttl_s": 60, "why": "a test"}),
        ),
        (n - 1, json!({"v": 1, "type": "detach", "reason": "a test"})),
    ]
}

#[test]
fn the_inlog_records_every_runner_line_with_its_place_and_a_replay_gives_the_same_answers() {
    // The recorded game: the runner's lines, written to the inlog with their places.
    let (mut rt, mut link, tx, _sink, states) = setup(live_cfg());
    rt.model_safe = link.cfg.safe_forms.clone();
    let log = Sink::default();
    link.set_inlog(Box::new(log.clone()));
    let n = states.len();
    assert!(n >= 5, "the test game has {n} states");
    let (answers, trace) = drive(&mut link, &mut rt, &states, &tx, &runner_script(n));
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let entries = model::read_inlog(&text).expect("the inlog parses");
    assert_eq!(entries.len(), 5, "{text}");
    // each line at the wait before its state: that many bridge lines had come
    assert_eq!((entries[0].n, entries[0].at.as_str()), (1, "idle"));
    assert_eq!(
        (entries[3].n, entries[3].at.as_str()),
        ((n - 1) as u64, "idle")
    );
    assert!(link.overrides.contains_key("bar.rally_elmos"));
    assert!(
        trace.iter().any(|l| l["ev"] == "turn") && trace.iter().any(|l| l["ev"] == "set"),
        "{trace:?}"
    );
    assert!(
        trace
            .iter()
            .any(|l| l["ev"] == "order" || l["ev"] == "order_refused"),
        "{trace:?}"
    );
    assert!(model::read_inlog("{\"n\": 1}").is_err());

    // The replay: the same lines at the same places, nothing from the live runner, the same answers.
    let (mut rt2, mut link2, tx2, sink2, _) = setup(live_cfg());
    rt2.model_safe = link2.cfg.safe_forms.clone();
    let log2 = Sink::default();
    link2.set_inlog(Box::new(log2.clone()));
    link2.start_replay(entries.clone(), None);
    let (answers2, trace2) = drive(&mut link2, &mut rt2, &states, &tx2, &[]);
    assert_eq!(
        answers2, answers,
        "a replay answers every state as the recorded game did"
    );
    let again =
        model::read_inlog(&String::from_utf8(log2.0.lock().unwrap().clone()).unwrap()).unwrap();
    assert_eq!(
        again, entries,
        "the replayed game's own record is the recorded one (it can be resumed in turn)"
    );
    assert_eq!(
        link2.overrides.keys().collect::<Vec<_>>(),
        link.overrides.keys().collect::<Vec<_>>()
    );
    assert_eq!(link2.turn, link.turn);
    assert_eq!(link2.replayed, 5);
    assert!(
        trace2.iter().any(|l| l["ev"] == "replay_skipped"),
        "a recorded detach is not fed"
    );
    assert!(link2.attached, "the replay keeps the obs flowing");
    let kinds: Vec<String> = sink2
        .sent()
        .iter()
        .map(|m| m["type"].as_str().unwrap().to_string())
        .collect();
    assert!(
        kinds.iter().skip(1).all(|k| k == "obs"),
        "only the hello and the obs reach the live runner: {kinds:?}"
    );
}

#[test]
fn a_replay_switches_to_the_live_runner_at_its_frame_and_drops_its_lines_before() {
    let (mut rt, mut link, tx, _sink, states) = setup(live_cfg());
    rt.model_safe = link.cfg.safe_forms.clone();
    let log = Sink::default();
    link.set_inlog(Box::new(log.clone()));
    let n = states.len();
    let (answers, _) = drive(&mut link, &mut rt, &states, &tx, &runner_script(n));
    let entries =
        model::read_inlog(&String::from_utf8(log.0.lock().unwrap().clone()).unwrap()).unwrap();

    // The switch at state k (after the write, before the order): a live line before it is dropped, one after it acts.
    let k = 3;
    assert!(n == k + 2, "the test game's 5 states");
    let (mut rt2, mut link2, tx2, sink2, _) = setup(live_cfg());
    rt2.model_safe = link2.cfg.safe_forms.clone();
    link2.start_replay(entries, Some(states[k].frame));
    let live = vec![
        (
            2,
            json!({"v": 1, "type": "turn_request", "reason": "too early: the replay runs"}),
        ),
        (
            k + 1,
            json!({"v": 1, "type": "turn_request", "reason": "the first live turn"}),
        ),
    ];
    let (answers2, trace2) = drive(&mut link2, &mut rt2, &states, &tx2, &live);
    assert_eq!(
        answers2[..k],
        answers[..k],
        "the same answers before the switch"
    );
    let sw = trace2
        .iter()
        .find(|l| l["ev"] == "replay_switch")
        .expect("the switch");
    assert_eq!(sw["frame"], states[k].frame);
    assert_eq!(sw["dropped_live"], 1);
    assert_eq!(
        sw["dropped_recorded"], 2,
        "the order and the detach were the recorded game's future: {sw}"
    );
    assert!(
        sw["overrides"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["key"] == "bar.rally_elmos"),
        "the write in force carries over: {sw}"
    );
    assert!(!link2.replaying);
    assert!(
        answers2.iter().all(|a| !a.contains("5000")),
        "the recorded order after the switch is not given"
    );
    let turn = sink2
        .sent()
        .into_iter()
        .find(|m| m["type"] == "turn")
        .expect("the live turn reached the runner");
    assert_eq!(turn["turn"], 2, "the turns go on from the recorded game's");
    assert_eq!(turn["reason"], "the first live turn");
}

/// An enemy of a recorded type placed in the memory, seen now, armed with `dps` and `range`.
fn enemy_at(
    rt: &mut Runtime,
    id: i64,
    name: &str,
    at: (i64, i64),
    dps: f64,
    range: f64,
    bp: Option<f64>,
) {
    let t = rt
        .world
        .type_of_name(name)
        .expect("the type in the recorded definitions");
    rt.world.types[t].def.dps = dps;
    rt.world.types[t].def.ground_range = range;
    let now = rt.world.now;
    rt.world.enemies.insert(
        id,
        crate::world::EnemyMem {
            id,
            ty: Some(t),
            x: at.0,
            z: at.1,
            seen: now,
            vel: (0.0, 0.0),
            moved: 0,
            hp: None,
            svel: (0.0, 0.0),
            smoved: 0,
            typed_frame: 0,
            bp,
            son_frame: 0,
        },
    );
}

#[test]
fn the_obs_lists_a_frame_with_its_build_progress() {
    // the enemy's sixth field: its progress in percent while a frame
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    enemy_at(
        &mut rt,
        900_041,
        "armllt",
        (3000, 1000),
        60.0,
        430.0,
        Some(0.28),
    );
    enemy_at(&mut rt, 900_042, "armllt", (3100, 1000), 60.0, 430.0, None);
    let now = rt.world.now;
    let obs = link.obs(
        &rt,
        &json!({"frame": now * 30, "seq": 1, "res": {}, "events": []}),
        now,
    );
    let row = |id: i64| {
        obs["enemies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e[0] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        row(900_041).as_array().unwrap().len(),
        6,
        "{}",
        row(900_041)
    );
    assert_eq!(row(900_041)[5], 28);
    assert_eq!(row(900_042).as_array().unwrap().len(), 5);
}

#[test]
fn a_held_push_counts_its_units_at_their_formation_places_as_reached() {
    // Units idling at their formation places behind the goal count as there; else "reached" comes
    // late and no turn comes.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (2000, 1000),
            (2100, 1000),
        ],
    );
    rt.world.hits.clear();
    for (k, v) in [
        ("bar.mo_form_depth_armpw", 400.0),
        ("bar.mo_form_depth_armrock", 450.0),
    ] {
        rt.world.type_params.insert(k.into(), v);
    }
    link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[6000, 1000]], "rally": [2000, 1000], "ttl_s": 300, "assault": true,
                "why": "the push"}),
        30,
    );
    link.take_out();
    for u in &ids {
        place_at(&mut rt, *u, (2000, 1000));
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 31, &mut lines);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 131, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_marched"),
        "{lines:?}"
    );
    let out = link.take_out();
    // Every unit at its place at the goal: the Pawns and the Rocketeer 400-450 behind it.
    let mut far = 0;
    for u in &ids {
        let p = given(&out, *u).and_then(|g| g.1).expect("a place");
        place_at(&mut rt, *u, p);
        if (p.0 - 6000).pow(2) + (p.1 - 1000).pow(2) > 300 * 300 {
            far += 1;
        }
    }
    assert_eq!(far, 3, "{out:?}");
    // 2 of 5 stand within 300 of the goal; the units at their places count too.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 133, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_reached"),
        "{lines:?}"
    );
    assert_eq!(link.orders["o1"].to_json(133)["reached_s"], 133);
}

#[test]
fn an_attack_whose_target_left_sight_ends_and_a_scout_that_lost_a_unit_steps_back() {
    // (bar.mo_gone_end_s, bar.mo_scout_loss) An attack on a target that left sight ends, and a scout order that lost a
    // unit ends: without this the units walk one by one into the place where the first had died.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (4000, 1000),
            (4050, 1000),
            (4000, 1050),
            (4050, 1050),
            (3980, 980),
        ],
    );
    rt.world.hits.clear();
    let now = rt.world.now;
    enemy_at(&mut rt, 900_021, "armwar", (5000, 1000), 60.0, 330.0, None);
    link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": [ids[0], ids[1]], "action": "attack", "target": 900_021, "ttl_s": 300, "why": "x"}),
        now,
    );
    link.take_out();
    // Remembered, not seen for 12 s: off, the order holds on (its last place).
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 12, &mut lines);
    assert!(lines.iter().all(|l| l["ev"] != "order_end"), "{lines:?}");
    rt.world
        .type_params
        .insert("bar.mo_gone_end_s".into(), 10.0);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 13, &mut lines);
    let end = lines
        .iter()
        .find(|l| l["ev"] == "order_end")
        .expect("ended");
    assert_eq!(end["reason"], "its target left sight");
    // Seen within the last 10 s: no end.
    enemy_at(&mut rt, 900_022, "armwar", (5000, 1000), 60.0, 330.0, None);
    link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [ids[0], ids[1]], "action": "attack", "target": 900_022, "ttl_s": 300, "why": "x"}),
        now,
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 5, &mut lines);
    assert!(lines.iter().all(|l| l["ev"] != "order_end"), "{lines:?}");
    // A scout order of three: one lost at (4800, 1000).
    link.apply_order(
        &mut rt,
        &json!({"id": 3, "units": [ids[2], ids[3], ids[4]], "action": "scout", "points": [[5000, 1000], [6000, 1000]],
                "ttl_s": 120, "why": "x"}),
        now,
    );
    link.take_out();
    rt.world.units.remove(&ids[2]);
    let f = (now + 2) * rt.world.fps;
    rt.world.losses.push((f, (4800, 1000), 54.0, ids[2]));
    place_at(&mut rt, ids[3], (4500, 1000));
    place_at(&mut rt, ids[4], (3500, 1000));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 3, &mut lines);
    let end = lines
        .iter()
        .find(|l| l["ev"] == "order_end" && l["name"] == "o3")
        .expect("the scout ended");
    assert_eq!(
        end["reason"],
        "a unit of it was lost: the others step back from that place"
    );
    let out = link.take_out();
    assert_eq!(
        given(&out, ids[3]),
        Some(("move", Some((4200, 1000)))),
        "600 back from the loss: {out:?}"
    );
    assert_eq!(
        given(&out, ids[4]),
        Some(("stop", None)),
        "already farther: {out:?}"
    );
}

#[test]
fn a_push_goal_in_known_tower_reach_is_cut_to_its_edge_unless_the_push_outweighs_it() {
    // A goal inside a known tower's reach is cut back: units that press on after a tower was seen
    // lose more than they gain.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (2000, 1000),
            (2050, 1000),
            (2000, 1050),
            (2050, 1050),
            (1980, 980),
        ],
    );
    rt.world.hits.clear();
    // (a group too small to form or march)
    rt.world
        .type_params
        .insert("bar.mo_form_min_units".into(), 10.0);
    let ours: f64 = ids
        .iter()
        .map(|u| rt.world.types[rt.world.units[u].ty].def.metal)
        .sum();
    // A finished Sentry at the goal worth half our metal (we are under three times it).
    enemy_at(&mut rt, 900_031, "armllt", (5000, 1000), 60.0, 430.0, None);
    let t = rt.world.enemies[&900_031].ty.unwrap();
    rt.world.types[t].def.metal = ours / 2.0;
    assert_eq!(rt.world.types[t].class, crate::world::Class::Defence);
    link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[5000, 1000]], "ttl_s": 300, "why": "x"}),
        30,
    );
    link.take_out();
    // Cut to the first point 430 + 150 out of its reach (50-elmo steps): (4400, 1000); every unit sent there.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 32, &mut lines);
    let cut = lines.iter().find(|l| l["ev"] == "order_cut").expect("cut");
    assert_eq!(cut["at"], json!([4400, 1000]));
    assert_eq!(link.orders["o1"].to_json(32)["cut"], json!([4400, 1000]));
    let out = link.take_out();
    assert_eq!(
        given(&out, ids[0]),
        Some(("fight", Some((4400, 1000)))),
        "{out:?}"
    );
    // The tower is a frame (28 %): it does not shoot, the goal is free again.
    rt.world.enemies.get_mut(&900_031).unwrap().bp = Some(0.28);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 33, &mut lines);
    let cut = lines
        .iter()
        .find(|l| l["ev"] == "order_cut")
        .expect("freed");
    assert_eq!(cut["at"], Value::Null);
    assert_eq!(
        given(&link.take_out(), ids[0]),
        Some(("fight", Some((5000, 1000))))
    );
    // Finished again but outweighed three times over: no cut.
    rt.world.enemies.get_mut(&900_031).unwrap().bp = None;
    rt.world.types[t].def.metal = ours / 3.5;
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 34, &mut lines);
    assert!(lines.iter().all(|l| l["ev"] != "order_cut"), "{lines:?}");
}

#[test]
fn scouts_take_no_trade_order_and_the_formation_comes_only_toward_a_fortified_place() {
    // Scouts take no group order but a scout order, and a march over open
    // ground walks free: the texts' scouting is refused over and over by group orders that hold scouts, and lining
    // units up over open ground only costs time.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (1100, 1100),
            (1050, 1050),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    // The Pawns stand in for scouts.
    rt.world
        .type_params
        .insert("bar.mo_scout_armpw".into(), 1.0);
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[3000, 1000]], "ttl_s": 60, "why": "x"}),
        30,
    );
    assert_eq!(
        ack["order"]["units"],
        json!([ids[2], ids[3], ids[4]]),
        "{ack}"
    );
    assert_eq!(ack["skipped"].as_array().unwrap().len(), 2, "{ack}");
    let (ack, _) = link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": [ids[0], ids[1]], "action": "scout", "points": [[3000, 1000]], "ttl_s": 60, "why": "x"}),
        30,
    );
    assert_eq!(
        ack["order"]["units"],
        json!([ids[0], ids[1]]),
        "a scout order takes scouts: {ack}"
    );
    // (the Pawns are no scouts from here)
    rt.world
        .type_params
        .insert("bar.mo_scout_armpw".into(), 0.0);
    // The formation and the march: over open ground none; toward a Sentry's reach, or as an assault, both.
    let fight = |id: i64, assault: bool| {
        json!({"id": id, "units": ids, "action": "fight", "points": [[3000, 1000]], "ttl_s": 60, "why": "x",
               "assault": assault})
    };
    link.apply_order(&mut rt, &fight(3, false), 31);
    let o = &link.orders["o3"];
    assert!(
        !o.fortified && o.slots.is_empty() && o.march.is_none(),
        "open ground: {:?}",
        o.to_json(31)
    );
    link.apply_order(&mut rt, &fight(4, true), 32);
    let o = &link.orders["o4"];
    assert!(
        o.fortified && !o.slots.is_empty() && o.march.is_some(),
        "the model's assault"
    );
    enemy_at(&mut rt, 900_051, "armllt", (3300, 1000), 60.0, 430.0, None);
    link.apply_order(&mut rt, &fight(5, false), 33);
    let o = &link.orders["o5"];
    assert!(
        o.fortified && !o.slots.is_empty() && o.march.is_some(),
        "a Sentry 300 from the goal"
    );
}

#[test]
fn no_building_goes_into_a_factory_exit_lane_and_a_new_factory_takes_a_slot_of_its_own() {
    // A factory in front of another factory's exit can trap a constructor in that factory's yard for
    // good: the second factory is placed out of the keep-clear zone.
    let (mut rt, _link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    rt.world.map = (6144, 4096);
    let vp = rt.world.type_of_name("armvp").expect("armvp");
    // (the recorded definitions have no advanced plant: the bot lab stands in for the new factory)
    let avp = rt.world.type_of_name("armlab").expect("armlab");
    let solar = rt.world.type_of_name("armsolar").expect("armsolar");
    assert_eq!(rt.world.types[vp].class, crate::world::Class::Factory);
    rt.world
        .units
        .retain(|_, u| rt.world.types[u.ty].def.speed > 0.0);
    let template = rt.world.units.values().next().cloned().expect("a unit");
    let mut x = template.clone();
    (x.id, x.ty, x.x, x.z) = (990_101, vp, 1168, 3440);
    rt.world.units.insert(x.id, x);
    for (k, v) in [
        ("bar.fx_size_armvp", 96.0),
        ("bar.fx_size_armlab", 96.0),
        ("bar.fx_lane_elmos", 160.0),
        ("bar.fx_side_elmos", 48.0),
        ("bar.fx_slot_elmos", 220.0),
    ] {
        rt.world.type_params.insert(k.into(), v);
    }
    // The plant faces east (toward the map's centre by the longer axis): a solar asked 100 east of its exit leaves the
    // zone (its width 96 + 48 to each side, 160 deep).
    let p = crate::factory::fx_place(&rt.world, solar, (1300, 3440));
    let in_zone =
        |p: (i64, i64)| p.0 > 1168 - 48 && p.0 < 1168 + 48 + 160 && (p.1 - 3440).abs() < 48 + 48;
    assert!(!in_zone(p), "{p:?}");
    // A solar behind the plant stays where it was asked.
    assert_eq!(
        crate::factory::fx_place(&rt.world, solar, (1000, 3440)),
        (1000, 3440)
    );
    // The advanced plant asked in front of the exit takes a slot across the plant's facing, out of its zone.
    let q = crate::factory::fx_place(&rt.world, avp, (1304, 3448));
    assert_eq!(
        q.0, 1304,
        "the slot lies on the line across the facing: {q:?}"
    );
    assert!((q.1 - 3448).abs() >= 220 && !in_zone(q), "{q:?}");
}

#[test]
fn a_held_order_releases_its_units_idle_with_no_enemy_near() {
    // (bar.mo_held_release_s) A held order must not keep its units idle for long while the enemy raids elsewhere.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (1100, 1100),
            (1050, 1050),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    rt.world
        .type_params
        .insert("bar.mo_held_release_s".into(), 30.0);
    link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "fight", "points": [[1050, 1050]], "ttl_s": 300, "why": "x"}),
        100,
    );
    link.take_out();
    // An armed enemy seen 800 from them: no release while it was seen within 10 s.
    rt.world.now = 100;
    enemy_at(&mut rt, 900_061, "armwar", (1850, 1050), 60.0, 330.0, None);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 101, &mut lines);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 110, &mut lines);
    assert!(
        lines.iter().all(|l| l["ev"] != "order_release"),
        "{lines:?}"
    );
    // From 111 (seen 11 s ago) the units stand idle with no enemy near: 29 s later nothing, 30 s later all released.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 111, &mut lines);
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 140, &mut lines);
    assert!(
        lines.iter().all(|l| l["ev"] != "order_release"),
        "29 s: {lines:?}"
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 141, &mut lines);
    let rel = lines
        .iter()
        .find(|l| l["ev"] == "order_release")
        .expect("released");
    assert_eq!(rel["units"].as_array().unwrap().len(), 5, "{rel}");
    let end = lines
        .iter()
        .find(|l| l["ev"] == "order_end")
        .expect("ended");
    assert_eq!(
        end["reason"],
        "its units stood idle with no enemy near: released to the texts"
    );
    assert!(ids.iter().all(|u| !rt.model_held.contains_key(u)));
}

#[test]
fn a_hold_under_blind_fire_ends_and_steps_back_and_a_hold_in_a_long_ranged_mobile_reach_is_cut() {
    // (bar.mo_reach_cut_mobile_range) A hold placed by the
    // known towers' discs alone can stand in the reach of long-ranged mobile artillery our side never saw.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (3000, 1000),
            (3050, 1000),
            (3000, 1050),
            (3050, 1050),
            (2980, 980),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    rt.world
        .type_params
        .insert("bar.mo_hold_blind_health".into(), 120.0);
    let now = rt.world.now;
    link.apply_order(
        &mut rt,
        &json!({"id": 1, "units": ids, "action": "hold", "points": [[3020, 1020]], "ttl_s": 300, "why": "x"}),
        now,
    );
    link.take_out();
    let f = rt.world.frame;
    rt.world.blind_hits.push((f, (3020, 1020), 300.0));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 2, &mut lines);
    let end = lines
        .iter()
        .find(|l| l["ev"] == "order_end")
        .expect("ended");
    assert_eq!(
        end["reason"],
        "its goal reached, under fire it cannot answer"
    );
    let out = link.take_out();
    let start = rt.world.start;
    let d0 = |p: (i64, i64)| (((p.0 - start.0).pow(2) + (p.1 - start.1).pow(2)) as f64).sqrt();
    for u in &ids {
        let (cmd, at) = given(&out, *u).expect("a step");
        assert_eq!(cmd, "move");
        let here = (rt.world.units[u].x, rt.world.units[u].z);
        assert!(
            d0(at.unwrap()) < d0(here) - 500.0,
            "600 toward our start: {at:?} from {here:?}"
        );
    }
    // A long-ranged mobile (range 1,450, worth twice our group) 1,000 from a new hold: the hold is cut out of its
    // reach.
    rt.world.blind_hits.clear();
    rt.world
        .type_params
        .insert("bar.mo_reach_cut_mobile_range".into(), 800.0);
    let ours: f64 = ids
        .iter()
        .map(|u| rt.world.types[rt.world.units[u].ty].def.metal)
        .sum();
    enemy_at(&mut rt, 900_071, "armwar", (4000, 1000), 60.0, 1450.0, None);
    let t = rt.world.enemies[&900_071].ty.unwrap();
    rt.world.types[t].def.metal = ours * 2.0;
    link.apply_order(
        &mut rt,
        &json!({"id": 2, "units": ids, "action": "hold", "points": [[3000, 1000]], "ttl_s": 300, "why": "x"}),
        now + 3,
    );
    let mut lines = Vec::new();
    link.update_orders(&mut rt, now + 4, &mut lines);
    let cut = lines.iter().find(|l| l["ev"] == "order_cut").expect("cut");
    let at = (
        cut["at"][0].as_i64().unwrap(),
        cut["at"][1].as_i64().unwrap(),
    );
    let d = (((at.0 - 4000).pow(2) + (at.1 - 1000).pow(2)) as f64).sqrt();
    assert!(
        d >= 1450.0 + 150.0 - 1.0,
        "out of its reach + the margin: {at:?} at {d}"
    );
}

#[test]
fn the_texts_keep_their_escorts_and_strikes_from_the_models_orders() {
    // A unit the texts mark as an escort or a striker (mo_keep_mark_<fact>) takes no group order; a
    // texts' form named by mo_yield_form_<form> takes a held unit back (order_yield), and the model's orders skip it
    // for mo_yield_keep_s.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (1100, 1100),
            (1050, 1050),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    link.observe_marks(
        &json!({"marks": [{"fact": "m_guarding", "args": [format!("unit {}", ids[0])], "until": 200}]}),
        100,
    );
    let order = |id: i64, units: &[i64]| json!({"id": id, "units": units, "action": "fight", "points": [[3000, 1000]], "ttl_s": 120, "why": "x"});
    for (k, v) in [
        ("bar.mo_keep_mark_m_guarding", 1.0),
        ("bar.mo_yield_form_m_strike", 1.0),
        ("bar.mo_yield_keep_s", 60.0),
    ] {
        rt.world.type_params.insert(k.into(), v);
    }
    let (ack, _) = link.apply_order(&mut rt, &order(2, &ids), 101);
    assert_eq!(ack["order"]["units"], json!(ids[1..].to_vec()), "{ack}");
    let skipped = ack["skipped"].to_string();
    assert!(
        skipped.contains("m_guarding") && skipped.contains(&ids[0].to_string()),
        "{skipped}"
    );
    // A mark of a fact not named, or one run out, keeps nothing.
    assert!(link.texts_keep(&rt.world, ids[1], 101).is_none());
    assert!(
        link.texts_keep(&rt.world, ids[0], 200).is_none(),
        "the mark ran out"
    );
    // The texts' strike orders a held unit: the arbiter lets it pass for a named form only.
    assert!(rt.model_yields_to("m_strike") && !rt.model_yields_to("m_gather"));
    rt.model_yielded.push((ids[1], "m_strike".into()));
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 102, &mut lines);
    let y = lines
        .iter()
        .find(|l| l["ev"] == "order_yield")
        .expect("yielded");
    assert_eq!(y["units"], json!([[ids[1], "the texts' m_strike"]]), "{y}");
    assert!(!rt.model_held.contains_key(&ids[1]) && rt.model_held.contains_key(&ids[2]));
    assert!(rt.model_yielded.is_empty());
    // The model's next order skips it for 60 s, then may take it again.
    let (ack, _) = link.apply_order(&mut rt, &order(3, &[ids[1], ids[2]]), 150);
    assert_eq!(ack["order"]["units"], json!([ids[2]]), "{ack}");
    assert!(
        ack["skipped"]
            .to_string()
            .contains("went back to the texts"),
        "{ack}"
    );
    let (ack, _) = link.apply_order(&mut rt, &order(4, &[ids[1]]), 163);
    assert_eq!(ack["order"]["units"], json!([ids[1]]), "{ack}");
}

#[test]
fn a_unit_past_the_rally_takes_the_order_itself() {
    // A unit nearer the goal than the rally does not walk back to it: it takes the order itself and
    // counts as gathered.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1200, 1000),
            (2000, 1000),
            (4500, 1000),
        ],
    );
    rt.world.hits.clear();
    // (a group too small to form or march)
    rt.world
        .type_params
        .insert("bar.mo_form_min_units".into(), 10.0);
    rt.world.enemies.clear();
    let order = |id: i64| json!({"id": id, "units": ids, "action": "fight", "points": [[5000, 1000]], "ttl_s": 120, "why": "x"});
    // The unit past the rally fights on; the others gather.
    let (ack, _) = link.apply_order(&mut rt, &order(2), 31);
    assert_eq!(ack["order"]["rally"], json!([3900, 1000]), "{ack}");
    let out = link.take_out();
    assert!(
        out.iter()
            .any(|o| o.unit == ids[4] && o.cmd == "fight" && o.at == Some((5000, 1000))),
        "{out:?}"
    );
    assert!(
        out.iter()
            .filter(|o| o.unit != ids[4])
            .all(|o| o.cmd == "move" && o.at == Some((3900, 1000))),
        "{out:?}"
    );
    // The four at the rally and the one past it: gathered, all go in.
    for u in &ids[..4] {
        let x = rt.world.units.get_mut(u).unwrap();
        (x.x, x.z) = (3900, 1000);
    }
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 32, &mut lines);
    assert!(
        lines.iter().any(|l| l["ev"] == "order_rallied"),
        "{lines:?}"
    );
}

/// The texts' holds, as the parameters name them: the opening guard's hold mark and the hand-back lock after op_guard
/// took a unit back.
fn texts_hold_params(rt: &mut Runtime) {
    for (k, v) in [
        ("bar.mo_keep_mark_op_guard_hold", 1.0),
        ("bar.mo_keep_mark_g10_lr_held", 1.0),
        ("bar.mo_yield_form_op_guard", 1.0),
        ("bar.mo_yield_keep_s", 60.0),
    ] {
        rt.world.type_params.insert(k.into(), v);
    }
}

#[test]
fn a_held_unit_is_named_with_its_holder_and_take_claims_it_for_the_orders_time() {
    // Without take a held unit is skipped, and the answer names its holder and how long the hold lasts; with take the
    // order claims it, the texts' yield forms do not take it back while the order runs, and at the order's end the
    // units are the texts' again.
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (1100, 1100),
            (1050, 1050),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    texts_hold_params(&mut rt);
    link.observe_marks(
        &json!({"marks": [{"fact": "op_guard_hold", "args": [format!("unit {}", ids[0])], "until": 130},
                          {"fact": "g10_lr_held", "args": [format!("unit {}", ids[3])], "until": 110}]}),
        100,
    );
    // ids[1] went back to the texts' op_guard 5 s ago (the hand-back lock, 60 s)
    link.yielded_at.insert(ids[1], 95);
    link.yielded_why
        .insert(ids[1], "the texts' op_guard".into());
    let order = |id: i64, take: bool| {
        json!({"id": id, "units": ids, "action": "move", "points": [[3000, 1000]],
                                             "ttl_s": 20, "why": "x", "take": take})
    };
    // Without take: skipped, and each held unit named with its holder and seconds left.
    let (ack, _) = link.apply_order(&mut rt, &order(1, false), 100);
    assert_eq!(ack["order"]["units"], json!([ids[2], ids[4]]), "{ack}");
    let held = ack["held"].as_array().expect("the held units named");
    let row = |u: i64| {
        held.iter()
            .find(|r| r["unit"] == u)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(row(ids[0])["by"], "op_guard_hold", "{ack}");
    assert_eq!(row(ids[0])["kind"], "mark");
    assert_eq!(row(ids[0])["left_s"], 30);
    assert_eq!(row(ids[3])["by"], "g10_lr_held");
    assert_eq!(row(ids[3])["left_s"], 10);
    assert_eq!(row(ids[1])["kind"], "handback");
    assert_eq!(row(ids[1])["by"], "the texts' op_guard");
    assert_eq!(
        (row(ids[1])["ago_s"].clone(), row(ids[1])["left_s"].clone()),
        (json!(5), json!(55))
    );
    assert!(
        held.iter()
            .all(|r| r["taken"] == false && r["take"] == "would take it"),
        "{ack}"
    );
    assert_eq!(held.len(), 3, "the two free units are not held: {ack}");
    // The digest shows the holds too, for the runner's groups.
    let d = link.digest(&rt, &json!({}), 100);
    let hb = d["held_by_texts"].as_array().expect("the digest's holds");
    assert!(hb.contains(&json!([ids[0], "op_guard_hold", 30])), "{hb:?}");
    assert!(
        hb.contains(&json!([ids[1], "the hand-back lock", 55])),
        "{hb:?}"
    );
    // With take: the order claims all five, says which it took, and the hand-back lock of ids[1] is gone.
    let (ack, _) = link.apply_order(&mut rt, &order(2, true), 101);
    assert_eq!(ack["order"]["units"], json!(ids), "{ack}");
    assert_eq!(ack["order"]["take"], true);
    assert_eq!(ack["taken"], json!([ids[0], ids[1], ids[3]]), "{ack}");
    assert!(
        ack["held"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["taken"] == true),
        "{ack}"
    );
    let name = ack["order"]["name"].as_str().unwrap().to_string();
    assert!(rt.model_take.contains(&name));
    assert!(!link.yielded_at.contains_key(&ids[1]));
    // The texts' op_guard (a yield form) does not take them back from a take order; from a plain order it does.
    assert!(rt.model_yields_to("op_guard"));
    assert!(rt.model_take_keeps(&name));
    assert!(!rt.model_take_keeps("o1"), "o1 had no take");
    // The order's end: the units are the texts' again, no lock, no take left.
    let mut lines = Vec::new();
    link.update_orders(&mut rt, 125, &mut lines);
    assert!(
        lines
            .iter()
            .any(|l| l["ev"] == "order_end" && l["name"] == name.as_str()),
        "{lines:?}"
    );
    assert!(rt.model_take.is_empty() && ids.iter().all(|u| !rt.model_held.contains_key(u)));
    assert!(
        link.texts_hold(&rt.world, ids[1], 125).is_none(),
        "no new hand-back lock at the end"
    );
}

#[test]
fn take_never_takes_the_commander_or_a_builder_at_work_and_waits_for_the_micro() {
    // What stays protected from take: the commander (no group order takes it; its own safety forms keep it), a
    // constructor at its build or repair job (take is for the army; a plain order still takes a free builder), and a
    // unit in the micro layer's retreat (a micro hold) or a micro step in progress (a dodge): the order waits for the
    // micro to let it go, it never cuts it.
    let builder = 12902;
    let (mut rt, mut link, _tx, _sink, states) = setup(live_cfg());
    for st in &states {
        rt.think(st);
    }
    let ids = push_group(
        &mut rt,
        [
            (1000, 1000),
            (1100, 1000),
            (1000, 1100),
            (1100, 1100),
            (1050, 1050),
        ],
    );
    rt.world.hits.clear();
    rt.world.enemies.clear();
    texts_hold_params(&mut rt);
    let com = rt
        .world
        .units
        .values()
        .find(|u| rt.world.types[u.ty].class == crate::world::Class::Commander)
        .map(|u| u.id)
        .unwrap();
    // the builder held by the texts too, and at work: it builds
    link.observe_marks(
        &json!({"marks": [{"fact": "op_guard_hold", "args": [format!("unit {builder}")], "until": 200},
                          {"fact": "op_guard_hold", "args": [format!("unit {}", ids[0])], "until": 200}]}),
        100,
    );
    rt.world.units.get_mut(&builder).unwrap().building = 777;
    // ids[1] in the micro's retreat, ids[2] in a micro step (a dodge) until frame + 30
    rt.world.micro_holds.insert(
        ids[1],
        crate::world::MicroHold {
            since: rt.world.frame,
            at: (900, 900),
            repairer: None,
            ordered: false,
            cause: "low".into(),
            kind: "pull",
        },
    );
    let frame = rt.world.frame;
    rt.micro_hold.insert(
        ids[2],
        runtime::Hold {
            until: frame + 30,
            priority: 0,
            form: "mr_dodge".into(),
        },
    );
    let order = |id: i64, take: bool| {
        json!({"id": id, "units": [com, builder, ids[0], ids[1], ids[2], ids[3]],
                                             "action": "move", "points": [[3000, 1000]], "ttl_s": 60, "why": "x",
                                             "take": take})
    };
    let (ack, _) = link.apply_order(&mut rt, &order(1, true), 100);
    let skipped = ack["skipped"].to_string();
    assert!(
        skipped.contains(&com.to_string())
            && skipped.contains("the commander takes no group order"),
        "{ack}"
    );
    assert!(
        skipped.contains(&builder.to_string()) && skipped.contains("at its build job"),
        "{ack}"
    );
    let units = ack["order"]["units"].as_array().unwrap().clone();
    assert!(
        !units.contains(&json!(builder)) && !units.contains(&json!(com)),
        "{ack}"
    );
    assert_eq!(ack["taken"], json!([ids[0]]), "{ack}");
    let brow = ack["held"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["unit"] == builder)
        .cloned()
        .expect("the builder's hold named");
    assert_eq!(brow["taken"], false);
    assert!(
        brow["not_taken"].as_str().unwrap().contains("build job"),
        "{brow}"
    );
    // the micro's retreat and its step: in the order, but waiting
    let waiting = ack["waiting_micro"].as_array().unwrap();
    assert!(
        waiting.contains(&json!(ids[1])) && waiting.contains(&json!(ids[2])),
        "{ack}"
    );
    let out = link.take_out();
    assert!(
        out.iter().all(|o| o.unit != ids[1] && o.unit != ids[2]),
        "{out:?}"
    );
    assert!(
        out.iter().any(|o| o.unit == ids[0]) && out.iter().any(|o| o.unit == ids[3]),
        "{out:?}"
    );
    // A plain order (no take): the dodge is not waited for, the held unit is skipped; and with its job done the builder
    // is the take order's.
    let (ack, _) = link.apply_order(&mut rt, &order(2, false), 101);
    let waiting = ack["waiting_micro"].as_array().unwrap();
    assert!(
        !waiting.contains(&json!(ids[2])) && waiting.contains(&json!(ids[1])),
        "{ack}"
    );
    assert!(
        ack["skipped"].to_string().contains("op_guard_hold"),
        "{ack}"
    );
    let _ = link.take_out();
    rt.world.units.get_mut(&builder).unwrap().building = -1;
    rt.world.queues.remove(&builder);
    let (ack, _) = link.apply_order(&mut rt, &order(3, true), 102);
    assert!(
        ack["order"]["units"]
            .as_array()
            .unwrap()
            .contains(&json!(builder)),
        "{ack}"
    );
}
