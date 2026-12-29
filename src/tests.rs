//! The Taclang parser, checker and compiler on their own (docs/INTERPRETER.md): toy texts with
//! their own parameters.

use std::collections::BTreeMap;

use super::check::{Class, Sev};
use super::compile::{Effect, Host, HostTable, Val, MILLI};
use super::tests_util::{self, not_asked, numbers, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        cells: distance, credits: value;
  mode        quiet;
  role        guard;
  claim       slot;
  command     station;
  kind        thing: asset { worth: credits; near: bool; };
  kind        piece: asset;
  query       things(): set(region), worth_of(region): credits, threat(region, player, tier): credits, far(region): cells;
  fact        exposed(region);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_credits: number credits;
  param       toy.*_cells: number cells;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.ratio", 0.5),
        ("toy.keep_s", 12.0),
        ("toy.guard_credits", 7.0),
        ("toy.near_cells", 3.0),
        ("toy.units", 2.0),
        ("toy.again_s", 3.0),
    ])
}

fn precision(d: &binding::Dim, v: f64) -> i64 {
    if *d == binding::Dim::of("time") {
        (v * 20.0).round() as i64 * MILLI
    } else if *d == binding::Dim::of("value") {
        v.round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

static TABLE: HostTable = HostTable {
    queries: &[("things", 0), ("worth_of", 1), ("threat", 2), ("far", 3)],
    fields: &[("thing", "worth", 0), ("thing", "near", 1)],
    facts: &[("exposed", 0)],
    actions: &[("station", 0)],
    kinds: &["region", "player", "thing"],
    events: &[("sighting", &["thing"], Some("region"))],
    precision,
    literal: precision,
};

/// A toy host: regions 3, 5, 9 with worth 10, 30, 20 and threat 4, 4, 0.
struct Toy {
    now: i64,
    ended: Option<i64>,
}

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let r = args.first().and_then(Val::ent).unwrap_or(0);
        Ok(match id {
            0 => Val::Set(std::sync::Arc::new(
                [3, 5, 9].iter().map(|&r| Val::Ent(0, r)).collect(),
            )),
            1 => Val::Num(
                match r {
                    3 => 10,
                    5 => 30,
                    _ => 20,
                } * MILLI,
            ),
            2 => Val::Num(if r == 9 { 0 } else { 4 * MILLI }),
            _ => Val::Num(r * MILLI),
        })
    }
    fn field(&self, _: &Val, id: u16) -> Result<Val, String> {
        Ok(if id == 0 {
            Val::Num(9 * MILLI)
        } else {
            Val::Bool(true)
        })
    }
    not_asked!(fact);
    fn now(&self) -> i64 {
        self.now
    }
    fn instance(&self, _: &str, key: &Val) -> (bool, Option<i64>) {
        (
            false,
            if *key == Val::Ent(0, 5) {
                self.ended
            } else {
                None
            },
        )
    }
}

fn src(text: &str) -> Vec<Source> {
    two(BINDING, text)
}

fn verdicts(text: &str) -> Vec<Verdict> {
    let sets = [("the toy data".to_string(), params())];
    check_sources(
        &src(text),
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        },
    )
}

fn errors(text: &str) -> Vec<String> {
    tests_util::findings(&src(text), params(), &TABLE, 1, Sev::Error)
}

/// The layout form and the braces form of one rule parse to the same tree.
#[test]
fn layout_and_braces_read_the_same() {
    let layout = "reaction exposure\n  on sighting(T) at R\n  when     T.near and T.worth >= toy.guard_credits\n  do       mark exposed(R) for toy.keep_s\n  within   1 thinks\n  priority P2\n";
    let braces = "reaction exposure { on sighting(T) at R; when T.near and T.worth >= toy.guard_credits; do mark exposed(R) for toy.keep_s; within 1 thinks; priority P2; }\n";
    let a = parse_all(&src(layout));
    let b = parse_all(&src(braces));
    // (Lines differ: one line against five.)
    let strip = |p: &Parsed| {
        let f = p.form.clone().expect("parses");
        let s = format!("{:?}", f.clauses.iter().map(|c| &c.c).collect::<Vec<_>>());
        crate::compile::without_lines(&s)
    };
    assert_eq!(strip(&a[1]), strip(&b[1]));
}

/// Check 12: literals other than 0 and 1, missing parameters, mixed units; check 3: a tier missing;
/// check 7: an action outside the command API; check 17: a P2 reaction that acts; check 24: an
/// undeclared fact; names the binding does not declare.
#[test]
fn the_checks_find_what_they_cover() {
    let has = |text: &str, what: &str| {
        let e = errors(text);
        assert!(
            e.iter().any(|m| m.contains(what)),
            "expected `{what}` in {e:?}"
        );
    };
    has("reaction exposure\n  on sighting(T) at R\n  when T.worth > 5\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "the literal 5");
    has("reaction exposure\n  on sighting(T) at R\n  when T.worth > toy.missing_credits\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "`toy.missing_credits` is not in the toy data");
    has("reaction exposure\n  on sighting(T) at R\n  when T.worth > toy.near_cells\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "value against distance");
    has("reaction exposure\n  on sighting(T) at R\n  when threat(R, self, self) > 0\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "names a certainty");
    has(
        "reaction exposure\n  on sighting(T) at R\n  do fly(R)\n  priority P1\n",
        "not in the command API",
    );
    has(
        "reaction exposure\n  on sighting(T) at R\n  do station(R)\n  priority P2\n",
        "acts at P2",
    );
    has("reaction exposure\n  on sighting(T) at R\n  do mark hidden(R) for toy.keep_s\n  priority P2\n", "the fact `hidden` is not declared");
    has("reaction exposure\n  on sighting(T) at R\n  when unknown_thing(R)\n  do mark exposed(R) for toy.keep_s\n  priority P2\n", "unknown query `unknown_thing`");
    has("reaction exposure\n  on sighting(T) at R\n  do mark exposed(R) for toy.guard_credits\n  priority P2\n", "must be a time");
    // A clean one has no error and runs.
    let v = verdicts("reaction exposure\n  on sighting(T) at R\n  when T.near and T.worth >= toy.guard_credits\n  do mark exposed(R) for toy.keep_s\n  within 1 thinks\n  priority P2\n");
    assert_eq!(v[1].errors(), 0, "{}", v[1]);
    assert_eq!(v[1].runs, Some(Ok(())));
    // A syntax error is reported with its line.
    let v = verdicts("rule R1 \"x\"\n  scope any\n  priority P2\n  do station(\n");
    assert!(
        v[1].diags.iter().any(|d| d.class == Class::Syntax),
        "{}",
        v[1]
    );
}

/// A reaction runs: its `when` with fields and fixed-point arithmetic, its mark's duration in ticks.
#[test]
fn a_reaction_fires_and_marks() {
    let p = Program::compile(&src("reaction exposure\n  on sighting(T) at R\n  when T.near and T.worth >= toy.ratio * toy.guard_credits\n  do mark exposed(R) for toy.keep_s\n  priority P2\n"), &params(), &TABLE, 1).expect("compiles");
    let r = &p.reactions["exposure"];
    let fx = r
        .fire(
            &Toy {
                now: 0,
                ended: None,
            },
            &[Val::Ent(2, 1)],
            Some(Val::Ent(0, 5)),
        )
        .unwrap()
        .expect("fires");
    assert_eq!(
        fx,
        vec![Effect::Mark {
            fact: 0,
            name: "exposed".into(),
            args: vec![Val::Ent(0, 5)],
            ticks: 12 * 20
        }]
    );
}

/// A goal's instances: `each` in the set's order, `where` with an `argmin` over a tuple key (the
/// first of equal keys), the score in fixed point, the wants, and a cooling key left out.
#[test]
fn a_goal_offers_its_instances_in_order() {
    let text = "goal G1 \"guard the worthiest\"\n  scope    any\n  each     R in things()\n  where    B = argmin over X in things() of (threat(X, self, remembered), -worth_of(X))\n  score    worth_of(R) * toy.ratio - threat(R, self, remembered)\n  wants    guard: toy.units piece\n  min      wants\n  do       station(group, B)\n  cooldown toy.again_s per R\n  claims   units(guard)\n  priority P2\n";
    let p = Program::compile(&src(text), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let g = &p.goals["G1"];
    let all = g
        .instances(&Toy {
            now: 100,
            ended: None,
        })
        .unwrap();
    assert_eq!(
        all.iter().map(|i| i.key.clone()).collect::<Vec<_>>(),
        vec![Val::Ent(0, 3), Val::Ent(0, 5), Val::Ent(0, 9)]
    );
    // Region 9 (no threat) is the argmin; worth 10 x 0.5 - 4 = 1 for region 3.
    assert!(all.iter().all(|i| i.get("B") == Some(&Val::Ent(0, 9))));
    assert_eq!(all[0].score, MILLI);
    assert_eq!(
        (all[0].wants.clone(), all[0].min),
        (vec![("guard".to_string(), "piece".to_string(), 2)], 2)
    );
    // Region 5 ended 3 ticks ago: its cooldown (3 s = 60 ticks) leaves it out.
    let cooled = g
        .instances(&Toy {
            now: 100,
            ended: Some(97),
        })
        .unwrap();
    assert_eq!(cooled.len(), 2);
    let back = g
        .instances(&Toy {
            now: 160,
            ended: Some(97),
        })
        .unwrap();
    assert_eq!(back.len(), 3);
}

/// The Markdown reader takes the plain and `tacl` blocks, not the others.
#[test]
fn markdown_blocks_are_read_with_their_lines() {
    let md = "# t\n\n```ebnf\nrule = x ;\n```\n\ntext\n\n```\nreaction c_note\n  on a(B)\n  do mark c(B) for d.e_s\n  priority P2\n```\n";
    let b = md_blocks("x.md", md);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].first_line, 10);
    assert!(b[0].text.starts_with("reaction c_note"));
}

/// Hot reload: an edit is recompiled and raises the generation; a broken edit keeps the last good program and names its
/// errors; a fix runs again.
#[test]
fn a_watched_folder_reloads_good_edits_and_keeps_the_last_good_program() {
    let dir = std::env::temp_dir().join(format!("tacl-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("binding.tacl"), BINDING).unwrap();
    let rule = |guard: &str| {
        format!("reaction exposure\n  on sighting(T) at R\n  when T.worth >= {guard}\n  do mark exposed(R) for toy.keep_s\n  priority P2\n")
    };
    std::fs::write(dir.join("rules.tacl"), rule("toy.guard_credits")).unwrap();
    let compile = |s: &[Source]| Program::compile(s, &params(), &TABLE, 1);
    let first = compile(&read_dir(&dir).unwrap()).expect("compiles");
    let mut w = Watch::new(&dir, Box::new(compile), Some(std::sync::Arc::new(first)));
    assert!(!w.poll(), "nothing changed");
    // A good edit (another parameter: a different text): a new program.
    std::fs::write(
        dir.join("rules.tacl"),
        rule("toy.ratio * toy.guard_credits"),
    )
    .unwrap();
    assert!(w.poll());
    assert_eq!(w.generation, 2);
    let fires = |w: &Watch| {
        w.current.as_ref().unwrap().reactions["exposure"]
            .fire(
                &Toy {
                    now: 0,
                    ended: None,
                },
                &[Val::Ent(2, 0)],
                Some(Val::Ent(0, 3)),
            )
            .unwrap()
            .is_some()
    };
    assert!(
        fires(&w),
        "the toy thing (worth 9) is worth at least 0.5 x 7"
    );
    // A broken edit: the errors, the last good program stays.
    std::fs::write(dir.join("rules.tacl"), rule("toy.no_such_key + 1 + 2")).unwrap();
    assert!(!w.poll());
    assert_eq!(w.generation, 2);
    assert!(
        w.errors.iter().any(|e| e.contains("toy.no_such_key")),
        "{:?}",
        w.errors
    );
    // Fixed again.
    std::fs::write(dir.join("rules.tacl"), rule("toy.guard_credits")).unwrap();
    assert!(w.poll());
    assert_eq!((w.generation, w.errors.len()), (3, 0));
    let _ = std::fs::remove_dir_all(&dir);
}
