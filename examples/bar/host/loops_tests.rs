// SPDX-License-Identifier: MIT OR Apache-2.0
//! Loops per element: a tactic spawned `for q(self)` runs one instance per element of its set, its forms placed `in` it
//! once per instance with the key as the loop's parameter, each instance assessed and ended alone. The expectations
//! cover the instances and the trace lines.

use serde_json::Value;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

/// A root, an army `for self`, and a tactic per fighter of ours that is built (`k_keys`).
const LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\n\
campaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic k_unit for k_keys(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic k_unit(K: own_unit) \"one per fighter\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while K in k_keys(self)\n    abort    when dist(pos(K), my_start(self)) > bar.k_far_elmos\n";

/// The set, a rule placed in the tactic (it stops its own fighter) and a rule in `rest`.
const GLUE: &str = "query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
rule k_go \"each instance stops its fighter\"\n  scope    any\n  in       k_unit\n  do       stop(unit: K)\n  priority P2\n\n\
rule k_rest \"in rest: the factories stop\"\n  scope    any\n  do       stop(unit: F) for F in own(factory)\n  priority P4\n";

const PARAMS: &str = "[bar]\nroot_s = 1\nthink_s = 1\nk_max = 3\nk_never = 0\nk_far_elmos = 1500\n\n[host]\nowners = 1\nhandover = 1\n";

const DEFS: &str = r#"[{"name":"armpw","speed":87,"weapons":1,"ground_weapons":1,"range":180,"ground_range":180,"air_range":0,"dps":55,"metal":54,"max_hp":370}]"#;

fn sources(loops: &str, glue: &str) -> Vec<taclang::Source> {
    vec![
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
    ]
}

fn load(loops: &str, glue: &str, params: &str) -> Result<Runtime, String> {
    // (with `--compat 0.21`: a root without spend policies and class owners, as the other loop-tree tests)
    let loaded =
        runtime::load_sources_021(sources(loops, glue), params).map_err(|e| e.join("\n"))?;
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

fn runtime() -> Runtime {
    load(LOOPS, GLUE, PARAMS).unwrap_or_else(|e| panic!("{e}"))
}

fn pawn(id: i64, x: i64) -> String {
    format!(
        r#"{{"id":{id},"def":"armpw","x":{x},"z":2000,"hp":370,"max_hp":370,"build":1,"queue":1,"pending":0,"idle":false,"building":-1,"vx":0,"vz":0}}"#
    )
}

fn state(seq: i64, units: &[String]) -> State {
    let line = format!(
        r#"{{"v":1,"type":"state","seq":{seq},"frame":{},"units":[{}],"enemies":[],"defs":{},"events":[]}}"#,
        seq * 30,
        units.join(","),
        DEFS
    );
    match protocol::parse(&line).expect("a message") {
        Msg::State(st) => *st,
        other => panic!("a state, not {other:?}"),
    }
}

/// The handoff lines of a think, of one kind.
fn handoffs<'a>(inputs: &'a [Value], kind: &str) -> Vec<&'a Value> {
    inputs
        .iter()
        .filter(|v| v["t"] == "handoff" && v["kind"] == kind)
        .collect()
}

/// The decisions of a form in a think's record.
fn decisions<'a>(record: &'a Value, rule: &str) -> Vec<&'a Value> {
    record["decisions"]
        .as_array()
        .map(|ds| ds.iter().filter(|d| d["rule"] == rule).collect())
        .unwrap_or_default()
}

/// One instance per element, spawned in key order with a spawn line each; its form runs once per
/// instance with the key as `K` (each instance stops its own fighter), its decision carries the key and the id.
#[test]
fn a_loop_per_element_spawns_one_instance_per_element_and_runs_its_form_with_the_key() {
    let mut rt = runtime();
    let out = rt.think(&state(1, &[pawn(12, 600), pawn(11, 700)]));
    let spawns = handoffs(&out.inputs, "spawn");
    assert_eq!(spawns.len(), 2, "{:?}", out.inputs);
    assert_eq!(spawns[0]["loop"], "k_unit");
    assert_eq!(spawns[0]["parent"], "t_army");
    assert_eq!(spawns[0]["why"], "in the set");
    assert_eq!(spawns[0]["frame"], 30);
    // key ascending: the fighter 11 first
    let keys: Vec<String> = spawns.iter().map(|s| s["key"].to_string()).collect();
    assert!(keys[0].contains("11") && keys[1].contains("12"), "{keys:?}");
    assert_ne!(spawns[0]["id"], spawns[1]["id"]);
    // each instance stopped its own fighter, once
    let stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stopped, vec![11, 12], "{:?}", out.record["orders"]);
    let ds = decisions(&out.record, "k_go");
    assert_eq!(ds.len(), 2, "{:?}", out.record["decisions"]);
    assert!(ds.iter().all(|d| d["id"].is_u64() && !d["key"].is_null()));
    assert!(ds.iter().all(|d| d["outcome"] == "fired"), "{ds:?}");
    // the orders name the instance (handover on: and the form's priority)
    let ords = out.record["orders"].as_array().unwrap();
    assert!(
        ords.iter()
            .all(|o| o["rule"] != "k_go" || (o["id"].is_u64() && o["priority"] == 2)),
        "{ords:?}"
    );
    // the think line's due loops list each instance with its key and id
    let due: Vec<&Value> = out.record["loops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["loop"] == "k_unit")
        .collect();
    assert_eq!(due.len(), 2, "{:?}", out.record["loops"]);
    assert!(due
        .iter()
        .all(|l| l["due"] == "spawned" && l["id"].is_u64()));
    // the stats count the spawns
    assert_eq!(rt.insts.stats_json()["spawn"], 2);
    // the next think: no new spawn, both due by their cycle
    let out = rt.think(&state(2, &[pawn(12, 600), pawn(11, 700)]));
    assert!(handoffs(&out.inputs, "spawn").is_empty());
    assert_eq!(decisions(&out.record, "k_go").len(), 2);
}

/// An element that leaves the set ends its instance alone ("left the set"); a new element spawns one.
#[test]
fn an_element_that_leaves_the_set_ends_its_instance_alone() {
    let mut rt = runtime();
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let out = rt.think(&state(2, &[pawn(12, 700), pawn(13, 800)]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["outcome"], "left the set");
    assert!(ends[0]["key"].to_string().contains("11"), "{:?}", ends[0]);
    assert_eq!(ends[0]["units"], serde_json::json!([]));
    let spawns = handoffs(&out.inputs, "spawn");
    assert_eq!(spawns.len(), 1);
    assert!(spawns[0]["key"].to_string().contains("13"));
    let stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stopped, vec![12, 13]);
}

/// An instance's `abort when` reads its own key: the fighter far from the start aborts its instance, the
/// other goes on; the end line names the outcome, the reason and its line.
#[test]
fn an_abort_reads_the_instances_key_and_ends_that_instance_only() {
    let mut rt = runtime();
    let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 2500)]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["outcome"], "abort");
    assert!(ends[0]["key"].to_string().contains("12"));
    assert!(ends[0]["line"].is_u64(), "{:?}", ends[0]);
    let assess: Vec<&Value> = out.record["assess"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["loop"] == "k_unit" && a["outcome"] == "abort")
        .collect();
    assert_eq!(assess.len(), 1, "{:?}", out.record["assess"]);
    assert_eq!(rt.insts.by_id.len(), 1);
}

/// Without `host.handover` a loop per element is refused at load; the switch needs the owner table.
#[test]
fn a_loop_per_element_needs_the_handover_switch_and_the_owner_table() {
    let off = "[bar]\nroot_s = 1\nthink_s = 1\nk_max = 3\nk_never = 0\nk_far_elmos = 1500\n\n[host]\nowners = 1\n";
    let e = load(LOOPS, GLUE, off)
        .err()
        .expect("refused without host.handover");
    assert!(e.contains("host.handover"), "{e}");
    let no_owners = "[bar]\nroot_s = 1\nthink_s = 1\nk_max = 3\nk_never = 0\nk_far_elmos = 1500\n\n[host]\nhandover = 1\n";
    let e = load(LOOPS, GLUE, no_owners)
        .err()
        .expect("refused without the owner table");
    assert!(e.contains("host.owners"), "{e}");
}

/// A form placed `in` a loop per element never runs in `rest`, and the static loop's forms run once.
#[test]
fn a_form_placed_in_a_loop_per_element_does_not_run_in_rest() {
    let mut rt = runtime();
    let tree = rt.tree_json();
    let loops = tree.as_array().cloned().unwrap_or_default();
    let keyed: Vec<&Value> = loops.iter().filter(|l| l["loop"] == "k_unit").collect();
    assert_eq!(keyed.len(), 1, "{tree:?}");
    assert_eq!(keyed[0]["spawn"], "each k_keys");
    assert_eq!(keyed[0]["runs"], serde_json::json!(["k_go"]));
    let army: Vec<&Value> = loops.iter().filter(|l| l["loop"] == "t_army").collect();
    assert_eq!(army[0]["runs"], serde_json::json!(["k_rest"]));
    let out = rt.think(&state(1, &[pawn(11, 600)]));
    let ds = decisions(&out.record, "k_go");
    assert_eq!(ds.len(), 1, "{:?}", out.record["decisions"]);
    assert!(ds.iter().all(|d| d["loop"] == "k_unit"));
    assert_eq!(decisions(&out.record, "k_rest").len(), 1);
    assert_eq!(decisions(&out.record, "k_rest")[0]["loop"], "t_army");
}

/// An army that ends ends its instances ("parent ended").
#[test]
fn the_parents_end_ends_its_instances() {
    let loops = LOOPS.replace(
        "  runs     rest\n  spawn    tactic k_unit",
        "  runs     rest\n  assess\n    continue while count(own(combat)) < bar.k_max\n  spawn    tactic k_unit",
    );
    let loops = loops.replacen(
        "  spawn    tactic k_unit for k_keys(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n",
        "  spawn    tactic k_unit for k_keys(self)\n  orient   {}\n  decide   {}\n  act      {}\n",
        1,
    );
    let mut rt = load(&loops, GLUE, PARAMS).unwrap_or_else(|e| panic!("{e}"));
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700), pawn(13, 800)]));
    let ends = handoffs(&out.inputs, "end");
    assert!(
        ends.iter().all(|e| e["outcome"] == "parent ended") && ends.len() >= 2,
        "{:?}",
        out.inputs
    );
    assert!(rt.insts.by_id.is_empty());
}

// ---- grants ----

/// The army grants each built fighter to its own instance (`to: U`); a rest rule of a lower priority tries to stop
/// every fighter; the instance stops what it holds (`granted()`); with three fighters or more the army takes them back
/// under another tag at P4. The tactic aborts a fighter far from the start and frees what it holds.
const GLUE_GRANT: &str = "binding bar {\n  enum k_tag { z_k, z_back };\n}\n\n\
query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
rule k_grant \"the army gives each fighter to its instance\"\n  scope    any\n  each     U in k_keys(self)\n  claims   unit(U, as: z_k, to: U)\n  do       stop(unit: U) if bar.k_never > 0\n  priority P2\n\n\
rule k_poke \"beside the army: every fighter stops (a lower priority than the grant)\"\n  scope    any\n  in       t_eco\n  do       stop(unit: U) for U in own(combat)\n  priority P3\n\n\
rule k_mine \"each instance stops what it holds\"\n  scope    any\n  in       k_unit\n  do       stop(unit: U) for U in granted()\n  priority P3\n\n\
rule k_back \"with three fighters the army takes them back\"\n  scope    any\n  each     U in own(combat) : count(own(combat)) >= bar.k_max\n  claims   unit(U, as: z_back)\n  do       stop(unit: U) if bar.k_never > 0\n  priority P4\n";

/// The grant tests' tree: the army's tactic frees its units at its abort, and a second campaign beside the army (not
/// an ancestor of the tactic) runs `k_poke`.
fn grant_loops() -> String {
    LOOPS
        .replace(
            "> bar.k_far_elmos\n",
            "> bar.k_far_elmos frees units(K)\n",
        )
        .replace(
            "  spawn    campaign t_army for self\n",
            "  spawn    campaign t_army for self\n  spawn    campaign t_eco for self\n",
        )
        + "\ncampaign t_eco \"beside the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n"
}

fn grant_runtime() -> Runtime {
    load(&grant_loops(), GLUE_GRANT, PARAMS).unwrap_or_else(|e| panic!("{e}"))
}

fn pawn_built(id: i64, x: i64, build: f64) -> String {
    pawn(id, x).replace(r#""build":1"#, &format!(r#""build":{build}"#))
}

/// A grant names the child keyed K; the owner is held by the instance (`claim z_k (k_unit[...]
/// k_grant P2)`), the handover line names the holder (loop, key, id, granted), and a `grant` handoff line lists it.
#[test]
fn a_grant_gives_the_unit_to_the_child_keyed_by_it() {
    let mut rt = grant_runtime();
    let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let grants = handoffs(&out.inputs, "grant");
    assert_eq!(grants.len(), 2, "{:?}", out.inputs);
    assert_eq!(grants[0]["from"], "t_army");
    assert_eq!(grants[0]["form"], "k_grant");
    assert_eq!(grants[0]["tag"], "z_k");
    assert_eq!(grants[0]["priority"], 2);
    assert!(
        grants[0]["to"].as_str().unwrap().starts_with("k_unit["),
        "{:?}",
        grants[0]
    );
    let o = &rt.world.owners.of[&11];
    assert!(o.granted);
    assert_eq!(
        o.holder.as_ref().map(|h| h.loop_name.as_str()),
        Some("k_unit")
    );
    let text = o.describe();
    assert!(
        text.starts_with("claim z_k (k_unit[") && text.ends_with(" k_grant P2)"),
        "{text}"
    );
    let lines: Vec<&Value> = out
        .inputs
        .iter()
        .filter(|v| v["t"] == "handover" && v["unit"] == 11)
        .collect();
    assert_eq!(lines.len(), 1, "{:?}", out.inputs);
    assert_eq!(lines[0]["loop"], "k_unit");
    assert_eq!(lines[0]["granted"], true);
    assert!(lines[0]["id"].is_u64());
    // a second think renews it: no new grant line, no new handover line
    let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700)]));
    assert!(
        handoffs(&out.inputs, "grant").is_empty(),
        "{:?}",
        out.inputs
    );
    assert!(
        !out.inputs.iter().any(|v| v["t"] == "handover"),
        "{:?}",
        out.inputs
    );
}

/// A granted unit takes no order of another form of a lower or equal priority ("granted to"), and its
/// holder's forms order it (`granted()` reads the instance's units).
#[test]
fn a_granted_unit_takes_orders_only_from_its_holder_or_a_higher_priority() {
    let mut rt = grant_runtime();
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700)]));
    let poke = decisions(&out.record, "k_poke");
    assert_eq!(poke.len(), 1);
    assert_eq!(poke[0]["outcome"], "refused", "{poke:?}");
    assert!(
        poke[0]["reason"]
            .as_str()
            .unwrap()
            .contains("granted to k_unit["),
        "{poke:?}"
    );
    let mine: Vec<&Value> = decisions(&out.record, "k_mine");
    assert_eq!(mine.len(), 2, "{:?}", out.record["decisions"]);
    assert!(mine.iter().all(|d| d["outcome"] == "fired"), "{mine:?}");
    let mut stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    stopped.sort();
    assert_eq!(stopped, vec![11, 12]);
    let ords = out.record["orders"].as_array().unwrap();
    assert!(ords.iter().all(|o| o["rule"] == "k_mine"), "{ords:?}");
}

/// Only the form that granted a unit takes it back at any priority, not the parent loop at large (a lower-priority rule
/// of the parent would take back units the parent's own higher-priority answer had granted in the same think); another
/// form of the same parent loop needs the grant's priority. Here the grant is P1 (`k_grant`); `k_back` of the same army
/// at P2 is refused ("granted to"), at P0 it takes the unit by the priority rule ("priority P0 over P1", no `take_back`
/// line).
#[test]
fn another_form_of_the_parent_needs_the_grants_priority_to_take_it() {
    let glue = GLUE_GRANT.replace(
        "  do       stop(unit: U) if bar.k_never > 0\n  priority P2\n\nrule k_poke",
        "  do       stop(unit: U) if bar.k_never > 0\n  priority P1\n\nrule k_poke",
    );
    for prio in ["P2", "P0"] {
        let glue = glue.replace("  priority P4\n", &format!("  priority {prio}\n"));
        let mut rt = load(&grant_loops(), &glue, PARAMS).unwrap_or_else(|e| panic!("{e}"));
        rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
        assert_eq!(rt.world.owners.of[&11].priority, 1);
        let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700), pawn(13, 800)]));
        assert!(
            handoffs(&out.inputs, "take_back").is_empty(),
            "{prio}: {:?}",
            out.inputs
        );
        let line = out
            .inputs
            .iter()
            .find(|v| v["t"] == "handover" && v["unit"] == 11);
        if prio == "P2" {
            assert!(line.is_none(), "{line:?}");
            let o = &rt.world.owners.of[&11];
            assert!(o.granted && o.tag_name == "z_k", "{o:?}");
            let back = decisions(&out.record, "k_back");
            assert!(
                back.iter().any(|d| d["refusals"]
                    .as_object()
                    .is_some_and(|r| r.keys().any(|k| k.contains("granted to k_unit[")))),
                "{back:?}"
            );
        } else {
            let line = line.unwrap_or_else(|| panic!("{:?}", out.inputs));
            assert_eq!(line["why"], "priority P0 over P1", "{line:?}");
            assert_eq!(rt.world.owners.of[&11].tag_name, "z_back");
        }
    }
}

/// `abort ... frees` gives the instance's units back to its parent (the parent's pool, through the next full
/// think), with the end line's units and a "freed by" handover line.
#[test]
fn an_abort_that_frees_gives_the_units_back_to_the_parent() {
    let mut rt = grant_runtime();
    let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 2500)]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["outcome"], "abort");
    assert_eq!(ends[0]["frees"], serde_json::json!(["units(K)"]));
    assert_eq!(ends[0]["units"], serde_json::json!([[12, "parent"]]));
    let line = out
        .inputs
        .iter()
        .find(|v| {
            v["t"] == "handover"
                && v["unit"] == 12
                && v["why"]
                    .as_str()
                    .is_some_and(|w| w.starts_with("freed by k_unit["))
        })
        .unwrap_or_else(|| panic!("{:?}", out.inputs));
    assert_eq!(line["to"], "claim z_k (t_army k_grant P2)");
    assert!(
        line.get("granted").is_none() && line.get("loop").is_none(),
        "{line:?}"
    );
    assert!(line["from_id"].is_u64());
    let o = &rt.world.owners.of[&12];
    assert!(!o.granted);
    assert_eq!(o.holder.as_ref().map(|h| h.inst), Some(None));
    // handoffs come before the owner table's lines
    let first_handover = out
        .inputs
        .iter()
        .position(|v| v["t"] == "handover")
        .unwrap();
    let last_handoff = out
        .inputs
        .iter()
        .rposition(|v| v["t"] == "handoff")
        .unwrap();
    assert!(last_handoff < first_handover);
}

/// An instance that ends without `frees` (its key left the set) lets its grants lapse at once ("lapsed:
/// ... ended").
#[test]
fn an_end_without_frees_lets_the_grants_lapse() {
    let mut rt = grant_runtime();
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    // 12 is no longer built (out of k_keys): its instance ends, the grant lapses
    let out = rt.think(&state(2, &[pawn(11, 600), pawn_built(12, 700, 0.5)]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["outcome"], "left the set");
    assert_eq!(ends[0]["units"], serde_json::json!([[12, "free"]]));
    assert!(out.inputs.iter().any(|v| v["t"] == "handover"
        && v["unit"] == 12
        && v["to"] == "free"
        && v["why"]
            .as_str()
            .is_some_and(|w| w.starts_with("lapsed: k_unit["))));
    assert!(!rt.world.owners.of.contains_key(&12));
}

/// `to:` exists only with `host.handover` 1: a version with the owner table alone that names it is
/// refused at load (owners.tacl is unchanged by the switch).
#[test]
fn a_grant_needs_the_handover_switch() {
    let glue = GLUE_GRANT.replace(
        "rule k_mine \"each instance stops what it holds\"\n  scope    any\n  in       k_unit\n  do       stop(unit: U) for U in granted()\n  priority P3\n\n",
        "",
    );
    let loops = LOOPS.replace("  spawn    tactic k_unit for k_keys(self)\n", "");
    let loops = &loops[..loops.find("tactic k_unit").unwrap()];
    let params = "[bar]\nroot_s = 1\nthink_s = 1\nk_max = 3\nk_never = 0\nk_far_elmos = 1500\n\n[host]\nowners = 1\n";
    let e = load(loops, &glue, params)
        .err()
        .expect("refused without host.handover");
    assert!(e.contains("`to`"), "{e}");
}

// ---- the squads as grant holders ----

/// The army forms the free fighters into a squad of the mission `t_att` (group priority 1); a tactic per such squad;
/// `k_poke` beside the army orders every fighter at P0 and P3 (by a switch).
const SQUAD_LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n  spawn    campaign t_eco for self\n\n\
campaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic k_sq for k_squads(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
campaign t_eco \"beside the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic k_sq(Q: squad) \"one per attack squad\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while Q in k_squads(self)\n";

const SQUAD_GLUE: &str = "binding bar {\n  enum k_mission { t_att };\n}\n\n\
query k_squads(Pl: player): set(squad) = squads_with(t_att)\n\
query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters form an attack squad\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_att) if count(k_free) > 0\n  priority P2\n\n\
rule k_poke \"beside the army: every fighter stops\"\n  scope    any\n  in       t_eco\n  do       stop(unit: U) for U in own(combat)\n  priority P3\n";

const SQUAD_PARAMS: &str =
    "[bar]\nroot_s = 1\nthink_s = 1\n\n[host]\nowners = 1\nhandover = 1\ngroup_prio_t_att = 1\n";

/// A squad's members are its instance's grant at the mission's group priority; another form of a lower
/// priority is refused ("granted to"); a squad without an instance refuses no such order.
#[test]
fn a_squad_that_keys_an_instance_holds_its_members_as_its_grant() {
    let mut rt = load(SQUAD_LOOPS, SQUAD_GLUE, SQUAD_PARAMS).unwrap_or_else(|e| panic!("{e}"));
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700)]));
    assert_eq!(handoffs(&out.inputs, "spawn").len(), 1, "{:?}", out.inputs);
    let o = &rt.world.owners.of[&11];
    assert!(o.granted, "{o:?}");
    assert_eq!(o.priority, 1);
    let text = o.describe();
    assert!(
        text.starts_with("claim t_att (k_sq[") && text.ends_with(" P1)"),
        "{text}"
    );
    assert!(out.inputs.iter().any(|v| v["t"] == "handover"
        && v["unit"] == 11
        && v["why"] == "a member of the squad"
        && v["granted"] == true));
    let poke = decisions(&out.record, "k_poke");
    assert_eq!(poke[0]["outcome"], "refused", "{poke:?}");
    assert!(
        poke[0]["reason"]
            .as_str()
            .unwrap()
            .contains("granted to k_sq["),
        "{poke:?}"
    );
}

// ---- a squad's member is its squad's again ----

/// A tactic per squad, whatever its mission; the free fighters form a gathering squad (`t_def`, no group priority) when
/// there is none, and a gathering squad is promoted to an attack (`t_att`, group priority 1), a squad change taken in
/// at the think's end.
const PROMOTE_LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n\n\
campaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic k_sq for k_all(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic k_sq(Q: squad) \"one per squad\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while Q in k_all(self)\n";

const PROMOTE_GLUE: &str = "binding bar {\n  enum k_mission { t_att, t_def };\n}\n\n\
query k_all(Pl: player): set(squad) = squads()\n\
query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters gather\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_def) if count(k_free) > 0 and count(squads()) = 0\n  priority P2\n\n\
rule k_promote \"a gathering squad attacks\"\n  scope    any\n  do       squad_mission(squad: Q, mission: t_att) for Q in squads_with(t_def)\n  priority P2\n";

/// At the think's end every free member of a squad whose group holds by grant is re-granted to its squad's instance (as
/// at the join), so that a lower-priority claim cannot take members of attack and raid squads. The squad gets its held
/// mission at the end of think 2: its members are its instance's grant at once ("a member of the squad (the think's
/// end)"), and think 3 has nothing left to grant.
#[test]
fn a_squads_free_member_at_the_thinks_end_is_its_squads_then() {
    let mut rt = load(PROMOTE_LOOPS, PROMOTE_GLUE, SQUAD_PARAMS).unwrap_or_else(|e| panic!("{e}"));
    let units = [pawn(11, 600), pawn(12, 700)];
    rt.think(&state(1, &units));
    assert!(
        rt.world.owners.of.is_empty(),
        "a gathering squad holds nothing"
    );
    let out = rt.think(&state(2, &units));
    let squads = out.record["squads"].as_array().cloned().unwrap_or_default();
    assert!(
        squads
            .iter()
            .any(|s| s["cmd"] == "mission" && s["mission"] == "t_att"),
        "{squads:?}"
    );
    for u in [11, 12] {
        let o = rt
            .world
            .owners
            .of
            .get(&u)
            .unwrap_or_else(|| panic!("{u} free after think 2: {:?}", out.inputs));
        assert!(
            o.granted && o.describe().starts_with("claim t_att (k_sq["),
            "{o:?}"
        );
        assert!(
            out.inputs.iter().any(|v| v["t"] == "handover"
                && v["unit"] == u
                && v["why"] == "a member of the squad (the think's end)"
                && v["granted"] == true),
            "{:?}",
            out.inputs
        );
    }
    let out = rt.think(&state(3, &units));
    assert!(
        !out.inputs.iter().any(|v| v["t"] == "handover"),
        "{:?}",
        out.inputs
    );
}

/// An attack squad (group priority 1) per tactic `k_sq`, declared before `k_task`: one task per fighter near the start,
/// to which the army grants its fighter at P0 under the squad's own tag (so it stays in its squad); beside the army a
/// P1 claim on every fighter while no task runs.
const TASK_LOOPS: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_army for self\n  spawn    campaign t_eco for self\n\n\
campaign t_army \"the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  runs     rest\n  spawn    tactic k_sq for k_squads(self)\n  spawn    tactic k_task for k_tasks(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
campaign t_eco \"beside the army\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic k_sq(Q: squad) \"one per attack squad\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while Q in k_squads(self)\n\n\
tactic k_task(K: own_unit) \"one per fighter near the start\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while K in k_tasks(self)\n";

const TASK_GLUE: &str = "binding bar {\n  enum k_mission { t_att };\n  enum k_tag { z_other };\n}\n\n\
query k_squads(Pl: player): set(squad) = squads_with(t_att)\n\
query k_tasks(Pl: player): set(own_unit) = {U in own(combat) : U.done and dist(pos(U), my_start(self)) < bar.k_task_elmos}\n\
query k_free: set(own_unit) = {U in own(combat) : U.done and squad_of(U) = none}\n\n\
rule k_form \"the free fighters form an attack squad\"\n  scope    any\n  do       squad_form(units: k_free, mission: t_att) if count(k_free) > 0 and count(squads()) = 0\n  priority P2\n\n\
rule k_give \"the army gives a squad's fighter near the start to its task\"\n  scope    any\n  each     U in k_tasks(self) : count(squads()) > 0\n  claims   unit(U, as: t_att, to: U)\n  do       stop(unit: U) if bar.k_never > 0\n  priority P0\n\n\
rule k_take \"beside the army: every fighter, while no task runs\"\n  scope    any\n  in       t_eco\n  each     U in own(combat) : count(k_tasks(self)) = 0\n  claims   unit(U, as: z_other)\n  do       stop(unit: U) if bar.k_never > 0\n  priority P1\n";

/// The due phase: a member is free at the decide when an instance of a loop after its squad's loop ends in the due
/// phase and lets its grant lapse after the squad's grants were brought up to date. Fighter 11 is its squad's, then its
/// task's (think 2); at think 3 it leaves the start, its task ends in the due phase and the grant lapses. It is its
/// squad's again at the due phase's end ("a member of the squad (the due phase's end)"), and the claim of the squad's
/// own priority is refused for it as for fighter 12.
#[test]
fn a_member_an_instances_end_frees_in_the_due_phase_is_its_squads_before_the_decide() {
    let params = SQUAD_PARAMS.replace(
        "think_s = 1\n",
        "think_s = 1\nk_task_elmos = 300\nk_never = 0\n",
    );
    let mut rt = load(TASK_LOOPS, TASK_GLUE, &params).unwrap_or_else(|e| panic!("{e}"));
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 1500)]));
    rt.think(&state(2, &[pawn(11, 600), pawn(12, 1500)]));
    let o = &rt.world.owners.of[&11];
    assert!(
        o.granted && o.describe().starts_with("claim t_att (k_task["),
        "{o:?}"
    );
    let out = rt.think(&state(3, &[pawn(11, 1200), pawn(12, 1500)]));
    let ends = handoffs(&out.inputs, "end");
    assert_eq!(ends.len(), 1, "{:?}", out.inputs);
    assert_eq!(ends[0]["units"], serde_json::json!([[11, "free"]]));
    assert!(
        out.inputs.iter().any(|v| v["t"] == "handover"
            && v["unit"] == 11
            && v["why"] == "a member of the squad (the due phase's end)"),
        "{:?}",
        out.inputs
    );
    for u in [11, 12] {
        let o = &rt.world.owners.of[&u];
        assert!(
            o.granted && o.describe().starts_with("claim t_att (k_sq["),
            "{u}: {o:?}"
        );
        assert!(
            rt.world.squads.of_unit(u).is_some(),
            "{u} stays in its squad"
        );
    }
    let take = decisions(&out.record, "k_take");
    assert!(take.iter().all(|d| d["outcome"] == "refused"), "{take:?}");
}

// ---- a firing's marks ----

/// Each instance stops its fighter and notes it (a rule without `each`, placed in the tactic); a rule with `each` in the
/// army stops every fighter and notes it at P3; a constraint refuses every stop of a fighter farther than 300 elmos from
/// the start (fighter 12 at 500).
const GLUE_MARKS: &str = "binding bar {\n  fact k_seen(own_unit);\n  fact k_each(own_unit);\n}\n\n\
query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
constraint k_leash \"no fighter far from the start stops\"\n  scope    any\n  refuse   stop(unit: U) where dist(pos(U), my_start(self)) > bar.k_leash_elmos\n  priority P0\n\n\
rule k_go \"each instance stops its fighter and notes it\"\n  scope    any\n  in       k_unit\n  do       stop(unit: K); mark k_seen(K) for bar.think_s\n  priority P2\n\n\
rule k_all \"every fighter stops and is noted\"\n  scope    any\n  each     U in own(combat)\n  do       stop(unit: U); mark k_each(U) for bar.think_s\n  priority P3\n";

/// The units a think's record marks with `fact`, ascending.
fn marked(record: &Value, fact: &str) -> Vec<i64> {
    let mut out: Vec<i64> = record["marks"]
        .as_array()
        .map(|ms| {
            ms.iter()
                .filter(|m| m["fact"] == fact)
                .filter_map(|m| {
                    let a = m["args"][0].to_string();
                    a.chars()
                        .filter(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .ok()
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// A firing's marks go with its grant: fighter 12's instance, its stop refused by the constraint, notes nothing, and the
/// `each` rule's refused tuples (11: its unit took k_go's order this think, 12: the constraint) note nothing either.
#[test]
fn a_firings_marks_go_with_its_grant() {
    let params = PARAMS.replace("k_never = 0", "k_never = 0\nk_leash_elmos = 300");
    let mut rt = load(LOOPS, GLUE_MARKS, &params).unwrap_or_else(|e| panic!("{e}"));
    let out = rt.think(&state(1, &[pawn(11, 600), pawn(12, 1000)]));
    let stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    assert_eq!(stopped, vec![11]);
    assert_eq!(
        marked(&out.record, "k_seen"),
        vec![11],
        "{:?}",
        out.record["marks"]
    );
    assert_eq!(
        marked(&out.record, "k_each"),
        Vec::<i64>::new(),
        "{:?}",
        out.record["marks"]
    );
    // the refused instance stays refused, by the constraint; its record counts no marks
    let go: Vec<&Value> = decisions(&out.record, "k_go")
        .into_iter()
        .filter(|d| d["outcome"] == "refused")
        .collect();
    assert_eq!(go.len(), 1, "{:?}", out.record["decisions"]);
    assert!(
        go[0]["reason"].as_str().unwrap().contains("k_leash"),
        "{go:?}"
    );
    let counted = go[0]["best"]
        .as_array()
        .is_some_and(|b| b.iter().any(|x| x["marks"] == 1));
    assert!(!counted, "{go:?}");
    // and the fact does not hold for the next think's forms
    let id = rt.fact_ids["k_seen"];
    assert!(!rt.facts.holds(
        id,
        &[taclang::compile::Val::Ent(crate::binding::OWN, 12)],
        rt.world.now
    ));
}

/// Each instance claims its own fighter (its own claim, not a grant) at P1 for 5 s while fewer than three fighters
/// stand (so the claim stands in the owner table, not renewed in the think of the test); with three fighters a form of
/// the army (the instances' parent) claims every fighter at the priority PRIO.
const GLUE_OWN: &str = "binding bar {\n  enum k_tag { z_own, z_hi };\n}\n\n\
query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
rule k_own \"each instance claims its fighter\"\n  scope    any\n  in       k_unit\n  when     count(own(combat)) < bar.k_max\n  claims   unit(K, as: z_own, hold: bar.k_hold_s)\n  do       stop(unit: K)\n  priority P1\n\n\
rule k_hi \"with three fighters the army claims them all\"\n  scope    any\n  each     U in own(combat) : count(own(combat)) >= bar.k_max\n  claims   unit(U, as: z_hi)\n  do       stop(unit: U)\n  priority PRIO\n";

/// An instance's own claim is no grant, so a form of its parent takes it by the plain claim rule only, never "taken
/// back by". At P0 it takes the unit with that why ("priority P0 over P1"); at P2 it is refused, as any other form of a
/// lower priority.
#[test]
fn a_parent_takes_an_instances_own_claim_by_priority_only() {
    for prio in ["P0", "P2"] {
        let params = PARAMS.replace("k_never = 0", "k_never = 0\nk_hold_s = 5");
        let mut rt =
            load(LOOPS, &GLUE_OWN.replace("PRIO", prio), &params).unwrap_or_else(|e| panic!("{e}"));
        rt.think(&state(1, &[pawn(11, 600)]));
        let o = &rt.world.owners.of[&11];
        assert!(!o.granted && o.holder.is_some(), "{o:?}");
        assert_eq!(o.tag_name, "z_own");
        let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700), pawn(13, 800)]));
        assert!(
            handoffs(&out.inputs, "take_back").is_empty(),
            "{prio}: {:?}",
            out.inputs
        );
        let line = out
            .inputs
            .iter()
            .find(|v| v["t"] == "handover" && v["unit"] == 11);
        if prio == "P0" {
            let line = line.unwrap_or_else(|| panic!("{:?}", out.inputs));
            assert_eq!(line["why"], "priority P0 over P1", "{line:?}");
            assert_eq!(rt.world.owners.of[&11].tag_name, "z_hi");
        } else {
            assert!(line.is_none(), "{line:?}");
            let hi = decisions(&out.record, "k_hi");
            assert!(
                hi.iter().any(|d| d["outcome"] == "fired"),
                "the parent form takes the two unclaimed fighters: {hi:?}"
            );
            assert_eq!(rt.world.owners.of[&11].tag_name, "z_own");
            let stopped_by: Vec<&Value> = out.record["orders"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["unit"] == 11)
                .collect();
            assert!(
                stopped_by.iter().all(|o| o["rule"] == "k_own"),
                "{stopped_by:?}"
            );
        }
    }
}

// ---- the instances share the think's cache ----

/// Each instance's form reads the loop's set again (`K in k_keys(self)`), as its assess does (`continue while`).
const GLUE_SHARED: &str = "query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
rule k_go \"each instance stops its fighter while the set has it\"\n  scope    any\n  in       k_unit\n  do       stop(unit: K) if K in k_keys(self)\n  priority P2\n";

/// The instances' forms and assess read the loop's set through the think's versioned cache: in a think without spawns
/// `k_keys(self)` is computed once (its `own(combat)` read once), however many instances run.
#[test]
fn the_instances_read_the_loops_set_from_the_thinks_cache() {
    let run = |n: i64| -> (u64, usize) {
        let mut rt = load(LOOPS, GLUE_SHARED, PARAMS).unwrap_or_else(|e| panic!("{e}"));
        // (one thread: the reads are counted on this one)
        rt.decide_threads = 1;
        let units: Vec<String> = (0..n).map(|i| pawn(11 + i, 600 + 50 * i)).collect();
        rt.think(&state(1, &units));
        crate::binding::TEST_READS.with(|r| r.borrow_mut().clear());
        let out = rt.think(&state(2, &units));
        let own = crate::binding::TEST_READS
            .with(|r| r.borrow().get(&crate::binding::Q_OWN).copied().unwrap_or(0));
        let go = decisions(&out.record, "k_go");
        assert!(go.iter().all(|d| d["outcome"] != "fault"), "{go:?}");
        assert_eq!(rt.insts.by_id.len(), n as usize, "no instance ended");
        (own, go.len())
    };
    let (two, go2) = run(2);
    let (five, go5) = run(5);
    assert_eq!((go2, go5), (2, 5));
    assert_eq!(two, 1, "the set computed once in the think");
    assert_eq!(five, two, "whatever the number of instances");
}

/// A text query reading an instance's own units (`granted()`) is never another instance's value through the think's
/// cache (a value that read the form stays the frame's, `DEP_FORM`): each instance stops the fighter it holds, as
/// without the cache.
#[test]
fn an_instances_query_of_its_grants_stays_its_own_through_the_thinks_cache() {
    let glue = GLUE_GRANT.replace("for U in granted()", "for U in k_held(self)")
        + "\nquery k_held(Pl: player): set(own_unit) = {U in granted() : U.done}\n";
    let mut rt = load(&grant_loops(), &glue, PARAMS).unwrap_or_else(|e| panic!("{e}"));
    rt.decide_threads = 1;
    rt.think(&state(1, &[pawn(11, 600), pawn(12, 700)]));
    let out = rt.think(&state(2, &[pawn(11, 600), pawn(12, 700)]));
    let mine: Vec<&Value> = decisions(&out.record, "k_mine");
    assert_eq!(mine.len(), 2, "{:?}", out.record["decisions"]);
    assert!(mine.iter().all(|d| d["outcome"] == "fired"), "{mine:?}");
    let mut stopped: Vec<i64> = out
        .orders
        .iter()
        .filter(|o| o.cmd == "stop")
        .map(|o| o.unit)
        .collect();
    stopped.sort();
    assert_eq!(stopped, vec![11, 12]);
}

// ---- the assess on the decide threads ----

/// The instance ends (the `end` handoff lines) of a think.
fn ends<'a>(inputs: &'a [Value]) -> Vec<Value> {
    handoffs(inputs, "end").into_iter().cloned().collect()
}

/// The assess evaluated on the decide threads gives the sequential assess's instance ends and marks: three instances,
/// the far one's `abort` ending it at the first think's assess, the others continuing; the marks and orders of the same
/// think agree too, think for think.
#[test]
fn threaded_assess_gives_the_sequential_ends_and_marks() {
    let params = PARAMS.replace("k_never = 0", "k_never = 0\nk_leash_elmos = 300");
    let run = |seq: bool| {
        let mut rt = load(LOOPS, GLUE_MARKS, &params).unwrap_or_else(|e| panic!("{e}"));
        rt.decide_threads = if seq { 1 } else { 4 };
        let units = [pawn(11, 600), pawn(12, 1000), pawn(13, 2500)];
        let out1 = rt.think(&state(1, &units));
        let out2 = rt.think(&state(2, &units));
        let remaining: Vec<String> = {
            let mut v: Vec<String> = rt
                .insts
                .by_id
                .values()
                .map(|x| format!("{:?}", x.key))
                .collect();
            v.sort();
            v
        };
        (rt, out1, out2, remaining)
    };
    let (rt_par, par1, par2, left_par) = run(false);
    let (rt_seq, seq1, seq2, left_seq) = run(true);
    // The situation arose on both paths: the far fighter aborts its instance in think 1 alone.
    for (out, mark) in [(&par1, "par"), (&seq1, "seq")] {
        let e = ends(&out.inputs);
        assert_eq!(
            e.len(),
            1,
            "{mark}: {:?} {:?}",
            out.inputs,
            out.record["assess"]
        );
        assert_eq!(e[0]["outcome"], "abort", "{mark}: {e:?}");
        assert!(e[0]["key"].to_string().contains("13"), "{mark}: {e:?}");
    }
    // The parallel assess ran (not the sequential fallback) ...
    assert!(
        rt_par.assess_parallel >= 1,
        "the assess ran on the decide threads (parallel {}, fallback {})",
        rt_par.assess_parallel,
        rt_par.assess_fallback
    );
    assert_eq!(
        rt_seq.assess_parallel, 0,
        "one thread never threads the assess"
    );
    // ... and gave the sequential assess's ends, assess record and marks, think for think.
    assert_eq!(ends(&par1.inputs), ends(&seq1.inputs), "think 1 ends");
    assert_eq!(
        par1.record["assess"], seq1.record["assess"],
        "think 1 assess"
    );
    assert_eq!(par1.record["marks"], seq1.record["marks"], "think 1 marks");
    assert_eq!(
        par1.record["orders"], seq1.record["orders"],
        "think 1 orders"
    );
    assert_eq!(
        par2.record["assess"], seq2.record["assess"],
        "think 2 assess"
    );
    assert_eq!(ends(&par2.inputs), ends(&seq2.inputs), "think 2 ends");
    assert_eq!(left_par, left_seq, "the instances left standing");
    assert_eq!(left_par.len(), 2, "eleven and twelve stand: {left_par:?}");
    assert_eq!((rt_par.faults, rt_seq.faults), (0, 0));
    // The marks the situation poses: fighter 11's instance notes it; 12's stop is refused by the
    // leash constraint and 13's too (and 13 aborts): exactly one mark, on both paths.
    let m = marked(&par1.record, "k_seen");
    assert_eq!(m, vec![11], "marks: {:?}", par1.record["marks"]);
    assert_eq!(marked(&seq1.record, "k_seen"), m);
}

// ---- staggered cycles ----

/// A root and two campaigns on 2 s cycles (the `bar.stag_cyc_…` parameters), the first spawning one tactic per fighter
/// on a 1 s cycle. The campaigns' rules only mark; the tactic's stops its fighter.
const LOOPS_SLOW: &str = "strategy t_root \"the root\"\n  scope    any\n  cycle    bar.stag_cyc_root_s\n  goals\n    fight: any\n  weights  {}\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    campaign t_a for self\n  spawn    campaign t_b for self\n\n\
campaign t_a \"a\"\n  scope    any\n  cycle    bar.stag_cyc_ab_s\n  serves   fight\n  runs     rest\n  spawn    tactic k_unit for k_keys(self)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
campaign t_b \"b\"\n  scope    any\n  cycle    bar.stag_cyc_ab_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic k_unit(K: own_unit) \"one per fighter\"\n  scope    any\n  cycle    bar.think_s\n  serves   fight\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while K in k_keys(self)\n";

const GLUE_SLOW: &str = "binding bar {\n  fact a_seen(own_unit);\n  fact b_seen(own_unit);\n}\n\n\
query k_keys(Pl: player): set(own_unit) = {U in own(combat) : U.done}\n\n\
rule a_go \"a notes every fighter\"\n  scope    any\n  in       t_a\n  do       mark a_seen(U) for bar.think_s for U in own(combat)\n  priority P2\n\n\
rule b_go \"b notes every fighter\"\n  scope    any\n  in       t_b\n  do       mark b_seen(U) for bar.think_s for U in own(combat)\n  priority P2\n\n\
rule k_go \"each instance stops its fighter\"\n  scope    any\n  in       k_unit\n  do       stop(unit: K)\n  priority P3\n";

const SLOW_PARAMS: &str = "[bar]\nthink_s = 1\nstag_cyc_root_s = 2\nstag_cyc_ab_s = 2\n\n[host]\nowners = 1\nhandover = 1\n";

/// A slowed loop thinks in its stagger phase (its tree index modulo its cycle), not with its caller: over six thinks a
/// 2 s campaign fires only on its phase thinks, never two thinks running, and the 1 s tactic under a slowed campaign
/// still spawns and runs every think from its spawn (its set is evaluated while the parent runs).
#[test]
fn slowed_loops_stagger_by_index_and_a_slow_parent_still_spawns_at_once() {
    let units = [pawn(11, 600)];
    let mut rt = load(LOOPS_SLOW, GLUE_SLOW, SLOW_PARAMS).unwrap_or_else(|e| panic!("{e}"));
    let mut a_fires: Vec<i64> = Vec::new();
    let mut b_fires: Vec<i64> = Vec::new();
    let mut k_fires: Vec<i64> = Vec::new();
    for seq in 1..=6 {
        let out = rt.think(&state(seq, &units));
        if !marked(&out.record, "a_seen").is_empty() {
            a_fires.push(seq);
        }
        if !marked(&out.record, "b_seen").is_empty() {
            b_fires.push(seq);
        }
        if !decisions(&out.record, "k_go").is_empty() {
            k_fires.push(seq);
        }
    }
    // The root (index 0, phase 0) first runs at 2 and spawns both campaigns; t_a (index 1, phase 1)
    // waits for its phase at 3, then runs every second think.
    assert_eq!(a_fires, vec![3, 5], "a on its stagger phase: {a_fires:?}");
    assert!(
        !b_fires.contains(&1) && !b_fires.windows(2).any(|w| w[1] - w[0] < 2),
        "{b_fires:?}"
    );
    assert_eq!(
        k_fires,
        vec![2, 3, 4, 5, 6],
        "the 1 s tactic runs every think from its spawn: {k_fires:?}"
    );
}
