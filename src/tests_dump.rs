//! The program's dump (`dump.rs`): the export's shape on a toy program with its own parameters: the top-level fields,
//! the loop tree root first, a goal with its priority, claims, uses and loop, a record no loop names under `runs rest`,
//! a level key's values per level, a binding declaration with its line and users, and the same bytes twice.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::compile::HostTable;
use super::tests_util::{files, numbers, steps_50};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  level       low, high;
  unit        cells: distance, credits: value;
  mode        quiet;
  role        guard;
  claim       slot;
  command     station;
  kind        thing: asset { worth: credits; near: bool; };
  kind        piece: asset;
  query       things(): set(region),      -- the toy's regions
              worth_of(region): credits, threat(region, player, tier): credits;
  fact        exposed(region);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*.*_s: number s;
  param       toy.*_credits: number credits;
}
";

const TEXTS: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.level.slow_s
  goals
    win: any
  weights  {}
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    campaign guarding for self
  spawn    campaign others for self

campaign guarding \"the guards\"
  scope    any
  cycle    toy.level.fast_s
  serves   win
  runs     guard_worthiest
  orient   {}
  decide   {}
  act      {}
  assess   {}

campaign others \"the rest\"
  scope    any
  cycle    toy.level.fast_s
  serves   win
  runs     rest
  orient   {}
  decide   {}
  act      {}
  assess   {}

-- the goal's comment
goal guard_worthiest \"guard the worthiest\"
  scope    any
  each     R in things()
  where    B = argmin over X in things() of (threat(X, self, remembered), -worth_of(X))
  score    worth_of(R) * toy.ratio - threat(R, self, remembered)
  wants    guard: toy.units piece
  min      wants
  do       station(group, B)
  cooldown toy.again_s per R
  claims   units(guard)
  priority P2

reaction exposure
  on       sighting(T) at R
  when     T.near and T.worth >= toy.ratio * toy.guard_credits
  do       mark exposed(R) for toy.keep_s
  priority P2
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.ratio", 0.5),
        ("toy.keep_s", 12.0),
        ("toy.guard_credits", 7.0),
        ("toy.units", 2.0),
        ("toy.again_s", 3.0),
        ("toy.low.slow_s", 10.0),
        ("toy.high.slow_s", 4.0),
        ("toy.low.fast_s", 2.0),
        ("toy.high.fast_s", 1.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[("things", 0), ("worth_of", 1), ("threat", 2)],
    fields: &[("thing", "worth", 0), ("thing", "near", 1)],
    facts: &[("exposed", 0)],
    actions: &[("station", 0)],
    kinds: &["region", "player", "thing"],
    events: &[("sighting", &["thing"], Some("region"))],
    precision: steps_50,
    literal: steps_50,
};

fn sources() -> Vec<Source> {
    files(&[
        ("data/tacl/binding.tacl", BINDING),
        ("data/tacl/loops.tacl", TEXTS),
    ])
}

fn form<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["forms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no form {name}"))
}

#[test]
fn the_dump_has_a_stable_shape_with_the_tree_forms_binding_and_params() {
    let v = dump::dump(&sources(), &params(), &TABLE, 1);
    assert_eq!(v["errors"], json!([]), "the toy compiles");
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "binding",
            "errors",
            "evaluations",
            "files",
            "forms",
            "keywords",
            "levels",
            "metric_decls",
            "metrics",
            "params",
            "responses",
            "situations",
            "subset",
            "tree",
            "version"
        ]
    );
    assert_eq!(
        (
            v["version"].clone(),
            v["levels"].clone(),
            v["subset"].clone()
        ),
        (json!(dump::VERSION), json!(["low", "high"]), Value::Null)
    );

    // The keywords: sorted by word, each with its group, contextual flag and sentence.
    let kws = v["keywords"].as_array().unwrap();
    assert_eq!(kws.len(), super::keywords::KEYWORDS.len());
    let words: Vec<String> = kws
        .iter()
        .map(|k| k["word"].as_str().unwrap().to_ascii_lowercase())
        .collect();
    assert!(words.windows(2).all(|w| w[0] <= w[1]), "sorted by word");
    let by = kws.iter().find(|k| k["word"] == "while").unwrap();
    assert_eq!(
        (by["group"].clone(), by["contextual"].clone()),
        (json!("Holds and timing"), json!(false))
    );
    assert!(by["text"].as_str().unwrap().contains("as long as"));

    // The tree: the root first, then what its spawns reach, each with its cycle and spawns.
    let names: Vec<&str> = v["tree"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["top", "guarding", "others"]);
    let root = &v["tree"][0];
    assert_eq!(
        (
            root["kind"].clone(),
            root["cycle"].clone(),
            root["goals"].clone()
        ),
        (
            json!("strategy"),
            json!("toy.level.slow_s"),
            json!([["win", "any"]])
        )
    );
    assert_eq!(
        root["spawns"][0],
        json!({ "name": "guarding", "kind": "campaign", "for": "self", "set": null, "params": [], "line": 11 })
    );
    assert_eq!(
        (v["tree"][1]["runs"].clone(), v["tree"][2]["runs"].clone()),
        (json!(["guard_worthiest"]), json!(["rest"]))
    );

    // A goal: its text and comment, priority, scope, claims, the names it uses, the loop that runs it.
    let g = form(&v, "guard_worthiest");
    assert_eq!(
        (
            g["kind"].clone(),
            g["file"].clone(),
            g["priority"].clone(),
            g["scope"].clone(),
            g["claims"].clone()
        ),
        (
            json!("goal"),
            json!("data/tacl/loops.tacl"),
            json!("P2"),
            json!(["any"]),
            json!(["units(guard)"])
        )
    );
    let text = g["text"].as_str().unwrap();
    assert!(
        text.starts_with("goal guard_worthiest") && text.ends_with("priority P2"),
        "{text}"
    );
    assert_eq!(
        (
            g["comment"].clone(),
            g["end_line"].as_u64().unwrap() - g["line"].as_u64().unwrap()
        ),
        (json!("-- the goal's comment"), 10)
    );
    assert_eq!(
        g["uses"]["queries"],
        json!(["things", "threat", "worth_of"])
    );
    assert_eq!(g["uses"]["commands"], json!(["station"]));
    assert_eq!(
        g["uses"]["params"],
        json!(["toy.again_s", "toy.ratio", "toy.units"])
    );
    assert_eq!(
        (g["runs_in"].clone(), g["not_executable"].clone()),
        (json!({ "loop": "guarding", "by_rest": false }), Value::Null)
    );
    // A record no loop names runs under `runs rest`.
    let r = form(&v, "exposure");
    assert_eq!(
        (r["kind"].clone(), r["event"].clone(), r["runs_in"].clone()),
        (
            json!("reaction"),
            json!("sighting"),
            json!({ "loop": "others", "by_rest": true })
        )
    );
    assert_eq!(r["uses"]["facts"], json!(["exposed"]));
    assert_eq!(form(&v, "guarding")["cycle"], json!("toy.level.fast_s"));

    // The parameters the forms read: a level key per level, a plain key's value.
    assert_eq!(
        v["params"]["toy.level.slow_s"],
        json!({ "levels": { "low": 10.0, "high": 4.0 } })
    );
    assert_eq!(v["params"]["toy.ratio"], json!({ "value": 0.5 }));

    // The binding's declarations: the line naming one, its comment, its users.
    let decls = v["binding"]["declarations"].as_array().unwrap();
    let things = decls.iter().find(|d| d["name"] == "things").unwrap();
    assert_eq!(
        (
            things["kind"].clone(),
            things["sig"].clone(),
            things["implemented"].clone(),
            things["line"].clone()
        ),
        (
            json!("query"),
            json!("things(): set(region)"),
            json!(true),
            json!(12)
        )
    );
    assert!(things["text"]
        .as_str()
        .unwrap()
        .contains("-- the toy's regions"));
    assert_eq!(things["used_by"], json!(["guard_worthiest"]));
    let worth = decls.iter().find(|d| d["name"] == "worth_of").unwrap();
    assert_eq!(
        worth["line"],
        json!(13),
        "a declaration on the clause's next line"
    );
    assert_eq!(v["binding"]["lists"]["claim"], json!(["slot"]));

    // Stable: the same bytes twice.
    assert_eq!(
        serde_json::to_string(&v).unwrap(),
        serde_json::to_string(&dump::dump(&sources(), &params(), &TABLE, 1)).unwrap()
    );
}
