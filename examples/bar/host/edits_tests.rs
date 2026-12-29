// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the live edits (edits.rs, `Runtime::swap_texts`, the model link's `edit` and `undo`, `--edits`'s feed) with
//! the tests' own texts (v0), parameters (testdata/params.toml) and recorded bridge messages. An edit passes the
//! start's checks or is refused with the errors and the running program stays; it acts from the next think; the marks,
//! loops and holdings survive by name; undo restores the texts before the edit; a replay with the recorded edits at
//! their places decides as the live game did.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use taclang::compile::Val;

use crate::binding::{Ctx, Enums, Facts, OWN};
use crate::edits::{self, Editor, Feed, Place};
use crate::model::{self, Config, ModelLink};
use crate::protocol::{self, Msg};
use crate::runtime::{self, Runtime};

fn dir(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn params_text() -> String {
    std::fs::read_to_string(dir("testdata/params.toml")).unwrap()
}

fn loaded() -> runtime::Loaded {
    runtime::load(&dir("v0"), &dir("testdata/params.toml"))
        .unwrap_or_else(|e| panic!("{}", e.join("\n")))
}

fn editor_for(l: &runtime::Loaded) -> Editor {
    Editor::new(
        runtime::read_texts(&dir("v0")).unwrap(),
        params_text(),
        l.sources.clone(),
        &l.warnings,
    )
}

fn game() -> (protocol::Hello, Vec<protocol::State>) {
    let mut hello = None;
    let mut out = Vec::new();
    for l in std::fs::read_to_string(dir("testdata/game_bridge_030.jsonl"))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        match protocol::parse(l).unwrap() {
            Msg::Hello(h) => hello = Some(h),
            Msg::State(st) => out.push(*st),
            _ => {}
        }
    }
    (hello.expect("a hello"), out)
}

/// A runtime of v0 with the test game's hello taken in, and its editor.
fn setup() -> (Runtime, Editor, Vec<protocol::State>) {
    let l = loaded();
    let ed = editor_for(&l);
    let mut rt = Runtime::new(l).unwrap();
    let (h, st) = game();
    rt.world.hello(&h);
    (rt, ed, st)
}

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

fn v0(name: &str) -> String {
    std::fs::read_to_string(dir("v0").join(name)).unwrap()
}

/// A new file of the texts: a fact of its own (its name sorts first, so every older fact's id moves by one) and a rule
/// no loop names (the defence campaign runs it as `rest`).
const NEW_FILE: &str = "-- a live edit's test file\n\nbinding bar {\n  fact        a_edit_seen(own_unit);\n}\n\n\
rule d_gather_far \"a live edit's test rule: idle fighters go to the rally point and are seen\"\n  scope    any\n  \
do       move_to(unit: U, to: rally_point) for U in own(combat) if U.done and U.idle;\n           \
mark a_edit_seen(U) for bar.wave_s for U in own(combat) if U.done and U.idle\n  owns     class line\n  \
priority P2\n";

fn edit_msg(
    id: u64,
    edit_id: &str,
    files: Value,
    params: Option<String>,
    base: Option<&str>,
) -> String {
    let mut m = json!({"v": 1, "type": "edit", "id": id, "edit_id": edit_id, "why": "a test", "expect": "a test",
                       "diff": "--- a\n+++ b\n", "files": files});
    if let Some(p) = params {
        m["params"] = json!(p);
    }
    if let Some(b) = base {
        m["base_hash"] = json!(b);
    }
    m.to_string()
}

fn undo_msg(id: u64, edit_id: &str, undoes: &str) -> String {
    json!({"v": 1, "type": "undo", "id": id, "edit_id": edit_id, "undoes": undoes, "why": "a test"})
        .to_string()
}

fn apply(ed: &mut Editor, rt: &mut Runtime, raw: &str) -> edits::Outcome {
    let place = Place::of(rt, 0, "idle");
    edits::apply_line(ed, rt, raw, &place, &BTreeMap::new())
}

fn rally_params(v: i64) -> String {
    params_text().replace("rally_elmos = 800", &format!("rally_elmos = {v}"))
}

fn fact_id(sources: &[taclang::Source], name: &str) -> u16 {
    runtime::fact_names(sources)
        .iter()
        .position(|n| n == name)
        .unwrap_or_else(|| panic!("no fact {name}")) as u16
}

fn orders_of(rt: &mut Runtime, st: &protocol::State) -> Vec<String> {
    rt.think(st)
        .orders
        .iter()
        .map(|o| o.to_json().to_string())
        .collect()
}

#[test]
fn an_edit_acts_from_the_next_think_and_the_marks_and_loops_survive_by_name() {
    let (mut rt, mut ed, states) = setup();
    for st in &states[..2] {
        rt.think(st);
    }
    let before_rally = rally_point(&rt);
    let old_sources = ed.sources.clone();
    let unit = Val::Ent(OWN, 4242);
    let now = rt.thinks as i64;
    rt.facts.mark(
        fact_id(&old_sources, "in_wave"),
        vec![unit.clone()],
        now + 100,
        now,
    );
    let loops_before = rt.loop_names.clone();
    let hash0 = ed.hash.clone();
    let raw = edit_msg(
        1,
        "e1",
        json!({"d_edit.tacl": NEW_FILE}),
        Some(rally_params(2400)),
        Some(&hash0),
    );
    let out = apply(&mut ed, &mut rt, &raw);
    assert!(out.applied, "{}", out.line);
    assert_eq!(out.line["ev"], "applied");
    assert_eq!(out.line["swap"]["forms_added"], json!(["d_gather_far"]));
    assert_eq!(out.line["swap"]["forms_removed"], json!([]));
    assert_eq!(out.line["params_changed"], json!(["bar.rally_elmos"]));
    assert_eq!(out.line["files"], json!(["d_edit.tacl"]));
    assert_eq!(out.ack["type"], "ack");
    assert_eq!(out.ack["id"], 1);
    assert_ne!(ed.hash, hash0, "the texts hash follows the edit");
    assert_eq!(out.line["hash_after"], json!(ed.hash));
    // the new parameter value is in force from now on
    assert_ne!(rally_point(&rt), before_rally);
    assert_eq!(rt.world.type_params.get("bar.rally_elmos"), Some(&2400.0));
    // the mark keeps its fact by name although every older fact's id moved by one
    let new_id = fact_id(&ed.sources, "in_wave");
    assert_ne!(
        new_id,
        fact_id(&old_sources, "in_wave"),
        "the new fact sorts first"
    );
    assert!(
        rt.facts.holds(new_id, &[unit], now),
        "the mark survives the edit"
    );
    assert_eq!(out.line["swap"]["marks_dropped"], 0);
    // the loops are the same (the new rule runs in `rest`), and the game plays on
    assert_eq!(rt.loop_names, loops_before);
    assert!(rt.form_names.contains(&"d_gather_far".to_string()));
    for st in &states[2..] {
        rt.think(st);
    }
    assert_eq!(ed.changes.len(), 1);
    assert_eq!(ed.list()[0]["edit_id"], "e1");
}

#[test]
fn a_refused_edit_keeps_the_running_program_and_names_the_errors() {
    let (mut rt, mut ed, states) = setup();
    let (mut rt2, _ed2, _) = setup();
    for st in &states[..2] {
        rt.think(st);
        rt2.think(st);
    }
    let forms = rt.form_names.clone();
    let hash0 = ed.hash.clone();
    let broken = v0("army.tacl").replace("rule gather_army", "rule gather_army (");
    let out = apply(
        &mut ed,
        &mut rt,
        &edit_msg(1, "e1", json!({"army.tacl": broken}), None, None),
    );
    assert!(!out.applied);
    assert_eq!(out.line["ev"], "refused");
    assert!(
        out.line["checker"]["errors"]
            .as_array()
            .is_some_and(|e| !e.is_empty()),
        "the checker's errors are named: {}",
        out.line
    );
    assert_eq!(out.ack["applied"], false);
    assert_eq!(ed.hash, hash0);
    assert_eq!(rt.form_names, forms);
    assert!(ed.changes.is_empty());
    // the running program decides as one that never saw the edit
    for st in &states[2..] {
        assert_eq!(orders_of(&mut rt, st), orders_of(&mut rt2, st));
    }
}

#[test]
fn the_editor_refuses_what_the_start_would_not_take_with_a_reason() {
    let (mut rt, mut ed, _) = setup();
    let cases: Vec<(String, &str)> = vec![
        (
            edit_msg(1, "e1", json!({"bar.tacl": "x"}), None, None),
            "the binding's",
        ),
        (
            edit_msg(
                2,
                "e2",
                json!({"../army.tacl": v0("army.tacl")}),
                None,
                None,
            ),
            "plain NAME.tacl",
        ),
        (
            edit_msg(3, "e3", json!({"army.tacl": v0("army.tacl")}), None, None),
            "changes nothing",
        ),
        (
            edit_msg(
                4,
                "e4",
                json!({"d.tacl": NEW_FILE}),
                None,
                Some("0000000000000000"),
            ),
            "made against texts",
        ),
        (
            edit_msg(
                5,
                "e5",
                json!({}),
                Some(params_text().replace("memory_s = 30", "memory_s = 31")),
                None,
            ),
            "read once at the start",
        ),
        (
            edit_msg(
                6,
                "e6",
                json!({}),
                Some(params_text().replace("root_s = 1", "root_s = 3")),
                None,
            ),
            "read once at the start",
        ),
        (undo_msg(7, "u1", "e99"), "no applied edit"),
        (
            edit_msg(8, "", json!({"d.tacl": NEW_FILE}), None, None),
            "needs its edit_id",
        ),
    ];
    for (raw, why) in cases {
        let out = apply(&mut ed, &mut rt, &raw);
        assert!(!out.applied, "{raw}");
        let reason = out.line["reason"].as_str().unwrap_or("");
        assert!(reason.contains(why), "{why:?} not in {reason:?}");
    }
    assert_eq!(ed.refused, 8);
    assert!(ed.changes.is_empty());
}

#[test]
fn an_undo_restores_the_texts_before_its_edit_and_a_later_change_to_the_same_texts_blocks_it() {
    let (mut rt, mut ed, states) = setup();
    let (mut plain, _ped, _) = setup();
    for st in &states[..2] {
        rt.think(st);
        plain.think(st);
    }
    let hash0 = ed.hash.clone();
    let rally0 = rally_point(&rt);
    assert!(
        apply(
            &mut ed,
            &mut rt,
            &edit_msg(1, "e1", json!({}), Some(rally_params(2400)), None)
        )
        .applied
    );
    assert!(
        apply(
            &mut ed,
            &mut rt,
            &edit_msg(2, "e2", json!({"d_edit.tacl": NEW_FILE}), None, None)
        )
        .applied
    );
    // e3 changes the parameters again: e1 cannot be undone before e3
    assert!(
        apply(
            &mut ed,
            &mut rt,
            &edit_msg(3, "e3", json!({}), Some(rally_params(1600)), None)
        )
        .applied
    );
    let blocked = apply(&mut ed, &mut rt, &undo_msg(4, "u1", "e1"));
    assert!(!blocked.applied);
    assert!(
        blocked.line["reason"].as_str().unwrap().contains("e3"),
        "{}",
        blocked.line
    );
    // undo e3, then e1, then e2: the texts are the start's again
    let u3 = apply(&mut ed, &mut rt, &undo_msg(5, "u3", "e3"));
    assert!(u3.applied, "{}", u3.line);
    assert_eq!(u3.line["kind"], "undo");
    assert_eq!(u3.line["undoes"], "e3");
    assert_eq!(rt.world.type_params.get("bar.rally_elmos"), Some(&2400.0));
    assert!(apply(&mut ed, &mut rt, &undo_msg(6, "u1b", "e1")).applied);
    assert_eq!(rally_point(&rt), rally0);
    let again = apply(&mut ed, &mut rt, &undo_msg(7, "u1c", "e1"));
    assert!(
        !again.applied
            && again.line["reason"]
                .as_str()
                .unwrap()
                .contains("undone already")
    );
    let u2 = apply(&mut ed, &mut rt, &undo_msg(8, "u2", "e2"));
    assert!(u2.applied, "{}", u2.line);
    assert_eq!(u2.line["swap"]["forms_removed"], json!(["d_gather_far"]));
    assert_eq!(ed.hash, hash0, "every edit undone: the start's texts");
    assert!(!rt.form_names.contains(&"d_gather_far".to_string()));
    // an undo is a change of its own, and its edit is marked undone
    let list = ed.list();
    assert_eq!(list.as_array().unwrap().len(), 6);
    assert_eq!(list[0]["undone_by"], "u1b");
    // and the game decides as without any edit from here
    for st in &states[2..] {
        assert_eq!(orders_of(&mut rt, st), orders_of(&mut plain, st));
    }
}

/// What the host wrote to the runner.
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
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn live_cfg() -> Config {
    Config {
        addr: "127.0.0.1:1".into(),
        every_s: 60,
        first_s: 60,
        hold_ms: 50,
        token: "t".into(),
        live: true,
        safe_forms: vec!["no_such_form*".into()],
        ..Config::default()
    }
}

fn link_setup(
    edit: bool,
) -> (
    Runtime,
    ModelLink,
    Sender<Option<String>>,
    Sink,
    Vec<protocol::State>,
) {
    let l = loaded();
    let ed = editor_for(&l);
    let sources = l.sources.clone();
    let mut rt = Runtime::new(l).unwrap();
    let (h, states) = game();
    rt.world.hello(&h);
    let (tx, rx) = mpsc::channel();
    let sink = Sink::default();
    let mut link = ModelLink::with(live_cfg(), sources, &rt, Box::new(sink.clone()), rx);
    if edit {
        link.editor = Some(ed);
    }
    rt.model_safe = link.cfg.safe_forms.clone();
    (rt, link, tx, sink, states)
}

/// The game as main.rs plays it: the runner's lines of the wait before each state (sent before it), then the state's
/// think. The answers (frame: orders) and the trace lines.
fn drive(
    link: &mut ModelLink,
    rt: &mut Runtime,
    states: &[protocol::State],
    tx: &Sender<Option<String>>,
    script: &[(usize, String)],
) -> (Vec<String>, Vec<Value>) {
    let mut answers = Vec::new();
    let mut trace = Vec::new();
    for (i, st) in states.iter().enumerate() {
        for (j, line) in script {
            if *j == i {
                tx.send(Some(line.clone())).unwrap();
            }
        }
        let now = rt.world.now;
        trace.extend(link.poll(rt, now));
        trace.extend(link.replay_idle(rt, now));
        link.bridge_n += 1;
        let now = st.frame / rt.world.fps.max(1);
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

/// The same game with no model link: `--edits`'s feed applies the recorded edits at their places.
fn drive_fed(
    rt: &mut Runtime,
    ed: &mut Editor,
    feed: &mut Feed,
    states: &[protocol::State],
) -> Vec<String> {
    let mut answers = Vec::new();
    let mut n = 0u64;
    for st in states {
        for e in feed.due(n, "idle") {
            let place = Place::of(rt, e.n, &e.at);
            edits::apply_line(ed, rt, &e.line, &place, &BTreeMap::new());
        }
        n += 1;
        for e in feed.due(n, "think") {
            let place = Place::of(rt, e.n, &e.at);
            edits::apply_line(ed, rt, &e.line, &place, &BTreeMap::new());
        }
        let out = rt.think(st);
        let shown: Vec<String> = out.orders.iter().map(|o| o.to_json().to_string()).collect();
        answers.push(format!("{}: {}", st.frame, shown.join(",")));
    }
    answers
}

#[test]
fn the_link_takes_edits_records_them_and_a_replay_of_the_record_decides_as_the_live_game() {
    let (mut rt, mut link, tx, sink, states) = link_setup(true);
    let inlog = Sink::default();
    link.set_inlog(Box::new(inlog.clone()));
    let edlog = Sink::default();
    link.editor
        .as_mut()
        .unwrap()
        .set_log(Box::new(edlog.clone()));
    let n = states.len();
    assert!(n >= 5);
    let broken = v0("army.tacl").replace("rule gather_army", "rule gather_army (");
    let script = vec![
        (
            1,
            edit_msg(1, "e1", json!({}), Some(rally_params(2400)), None),
        ),
        (
            2,
            edit_msg(2, "e2", json!({"army.tacl": broken}), None, None),
        ),
        (
            2,
            edit_msg(3, "e3", json!({"d_edit.tacl": NEW_FILE}), None, None),
        ),
        (n - 2, undo_msg(4, "u1", "e1")),
    ];
    let (answers, trace) = drive(&mut link, &mut rt, &states, &tx, &script);
    let evs: Vec<(String, String)> = trace
        .iter()
        .filter(|l| l["t"] == "edit")
        .map(|l| {
            (
                l["edit_id"].as_str().unwrap().to_string(),
                l["ev"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        evs,
        vec![
            ("e1".into(), "applied".into()),
            ("e2".into(), "refused".into()),
            ("e3".into(), "applied".into()),
            ("u1".into(), "applied".into())
        ]
    );
    // the runner got an ack for each, by its request id
    let acks: Vec<Value> = sink
        .text()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["type"] == "ack")
        .collect();
    assert_eq!(
        acks.iter()
            .map(|a| a["id"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    assert_eq!(acks[1]["applied"], false);
    // the link plays the edited texts: its values recompile them
    assert!(link
        .editor
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .any(|s| s.path == "d_edit.tacl"));
    // the edit log: every change with its place and the runner's line
    let logged = model::read_inlog(&edlog.text()).expect("the edit log reads as an inlog");
    assert_eq!(logged.len(), 4);
    assert_eq!((logged[0].n, logged[0].at.as_str()), (1, "idle"));

    // the replay of the link's own record (the inlog): the same answers
    let (mut rt2, mut link2, tx2, _s2, _) = link_setup(true);
    let entries = model::read_inlog(&inlog.text()).unwrap();
    link2.start_replay(entries, None);
    let (answers2, trace2) = drive(&mut link2, &mut rt2, &states, &tx2, &[]);
    assert_eq!(
        answers2, answers,
        "the inlog's replay decides as the live game"
    );
    assert_eq!(trace2.iter().filter(|l| l["t"] == "edit").count(), 4);

    // and the edit log alone, fed without any model link (`--edits`): the same answers
    let l = loaded();
    let mut ed3 = editor_for(&l);
    let mut rt3 = Runtime::new(l).unwrap();
    rt3.world.hello(&game().0);
    let mut feed = Feed::read(&edlog.text()).unwrap();
    assert_eq!(feed.entries.len(), 4);
    let answers3 = drive_fed(&mut rt3, &mut ed3, &mut feed, &states);
    assert_eq!(
        answers3, answers,
        "the edit log's replay decides as the live game"
    );
    assert_eq!(ed3.hash, link.editor.as_ref().unwrap().hash);
}

#[test]
fn a_host_without_edit_live_refuses_an_edit_and_plays_on() {
    let (mut rt, mut link, tx, sink, states) = link_setup(false);
    let script = vec![(
        1,
        edit_msg(1, "e1", json!({"d_edit.tacl": NEW_FILE}), None, None),
    )];
    let (_answers, trace) = drive(&mut link, &mut rt, &states, &tx, &script);
    assert!(trace
        .iter()
        .any(|l| l["t"] == "edit" && l["ev"] == "refused"));
    assert!(sink.text().contains("--edit-live"));
    assert!(!rt.form_names.contains(&"d_gather_far".to_string()));
}
