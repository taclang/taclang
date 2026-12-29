//! Tasks: their words, clauses and actions in the parser, the checker, the loop tree and the compiler. Toy texts with
//! their own parameters.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::ast::{Action, Expr, Form, LoopItem, Score, C};
use super::binding::Binding;
use super::check::{check_form, Ctx, Sev};
use super::compile::{Effect, Host, HostTable, Outcome, TaskRead, Val, MILLI};
use super::tasks::Placement;
use super::tests_util::{not_asked, numbers};
use super::tree::{self, SpawnFor};
use super::{check_sources, parse_all, CheckEnv, Program, Source};

fn forms(text: &str) -> Vec<Form> {
    parse_all(&[Source {
        path: "t.tacl".into(),
        text: text.into(),
        first_line: 1,
    }])
    .into_iter()
    .map(|p| {
        p.form.unwrap_or_else(|e| {
            panic!(
                "expected the text to parse, found line {}: {}",
                e.line, e.msg
            )
        })
    })
    .collect()
}

fn parse_error(text: &str) -> String {
    let v = parse_all(&[Source {
        path: "t.tacl".into(),
        text: text.into(),
        first_line: 1,
    }]);
    match &v[0].form {
        Err(e) => e.msg.clone(),
        Ok(f) => panic!("expected a parse error, but it parsed: {f:?}"),
    }
}

fn path_parts(e: &Expr) -> Vec<String> {
    match e {
        Expr::Path { parts, .. } => parts.clone(),
        other => panic!("expected a path, found {other:?}"),
    }
}

fn clause<'a>(f: &'a Form, what: &str) -> &'a C {
    f.clauses
        .iter()
        .find_map(|c| {
            let ok = matches!(
                (what, &c.c),
                ("grouped", C::Grouped)
                    | ("rescues", C::Rescues)
                    | ("yields", C::TaskYields { .. })
                    | ("lends", C::Lends(..))
                    | ("pace", C::Pace(_))
                    | ("leaves", C::Leaves(_))
                    | ("together", C::TogetherAt { .. })
                    | ("hands", C::Hands { .. })
                    | ("cooldown", C::Hold(super::ast::Hold::Cooldown(..)))
                    | ("wants", C::Wants(_))
                    | ("give", C::GiveBy(..))
                    | ("min", C::Min(_))
                    | ("score", C::Score(_))
                    | ("priority", C::Priority(_))
                    | ("spawn", C::Spawn { .. })
                    | ("do", C::Do(_))
                    | ("when", C::When(_))
            );
            ok.then_some(&c.c)
        })
        .unwrap_or_else(|| panic!("no `{what}` clause in {f:?}"))
}

/// `spawn tactic p for started` keeps `for_: Path ["started"]`, and a rule's `start p(X)` is `Action::Start`.
#[test]
fn parses_a_started_spawn_and_a_start() {
    let texts = "campaign c \"x\"\n  scope    any\n  cycle    bar.c\n  spawn    tactic p for started\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\nrule r \"x\"\n  scope    any\n  priority P2\n  do       start p(X)\n";
    let fs = forms(texts);
    assert_eq!(fs.len(), 2);
    match clause(&fs[0], "spawn") {
        C::Spawn {
            kind,
            name,
            for_: Some(for_),
            ..
        } => {
            assert_eq!((kind.as_str(), name.as_str()), ("tactic", "p"));
            assert_eq!(path_parts(for_), vec!["started".to_string()]);
        }
        other => panic!("expected the spawn clause, found {other:?}"),
    }
    match clause(&fs[1], "do") {
        C::Do(actions) => match &actions.items[0].action {
            Action::Start { tactic, key, .. } => {
                assert_eq!(tactic, "p");
                assert_eq!(path_parts(key), vec!["X".to_string()]);
            }
            other => panic!("expected `Action::Start`, found {other:?}"),
        },
        other => panic!("expected a `do` clause, found {other:?}"),
    }
}

/// Each of a tactic's task clauses parses to its `C` value.
#[test]
fn parses_the_task_clauses_on_a_tactic() {
    let text = "tactic p(K: point) \"x\"\n  scope    any\n  cycle    bar.c\n  priority P1\n  grouped\n  rescues\n  yields   only to a, b\n  lends    bar.n share\n  pace     bar.p\n  leaves   when hp_share(U) < bar.h\n  together bar.r at pos(K) share bar.s\n  wants    g: bar.n own_unit\n  give     by dist(pos(U), pos(K))\n  min      wants\n  score    bar.s\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let f = &forms(text)[0];
    assert!(matches!(clause(f, "priority"), C::Priority(1)));
    assert!(matches!(clause(f, "grouped"), C::Grouped));
    assert!(matches!(clause(f, "rescues"), C::Rescues));
    match clause(f, "yields") {
        C::TaskYields {
            only,
            never,
            to,
            when,
        } => {
            assert!(*only && !*never && when.is_none());
            assert_eq!(to, &vec!["a".to_string(), "b".to_string()]);
        }
        other => panic!("expected `TaskYields`, found {other:?}"),
    }
    match clause(f, "lends") {
        C::Lends(e, share) => {
            assert!(*share);
            assert_eq!(path_parts(e), vec!["bar".to_string(), "n".to_string()]);
        }
        other => panic!("expected `Lends`, found {other:?}"),
    }
    match clause(f, "pace") {
        C::Pace(e) => assert_eq!(path_parts(e), vec!["bar".to_string(), "p".to_string()]),
        other => panic!("expected `Pace`, found {other:?}"),
    }
    match clause(f, "leaves") {
        C::Leaves(e @ Expr::Bin { .. }) => {
            assert!(e.any(&|x| matches!(x, Expr::Call { name, .. } if name == "hp_share")));
        }
        other => panic!("expected `Leaves` of a comparison, found {other:?}"),
    }
    match clause(f, "together") {
        C::TogetherAt {
            r,
            at,
            share,
            until: None,
        } => {
            assert_eq!(path_parts(r), vec!["bar".to_string(), "r".to_string()]);
            match at {
                Some(Expr::Call { name, .. }) => assert_eq!(name, "pos"),
                other => panic!("expected `at` a `pos(...)` call, found {other:?}"),
            }
            match share {
                Some(s) => {
                    assert_eq!(path_parts(s), vec!["bar".to_string(), "s".to_string()]);
                }
                other => panic!("expected a `share` expression, found {other:?}"),
            }
        }
        other => panic!("expected `TogetherAt`, found {other:?}"),
    }
    match clause(f, "wants") {
        C::Wants(super::ast::Wants::Some { alts, .. }) => {
            assert_eq!(alts.len(), 1);
            assert_eq!(alts[0].role, "g");
            assert_eq!(alts[0].parts.len(), 1);
            assert_eq!(
                path_parts(&alts[0].parts[0].0),
                vec!["bar".to_string(), "n".to_string()]
            );
            assert_eq!(alts[0].parts[0].1, "own_unit");
        }
        other => panic!("expected `Wants`, found {other:?}"),
    }
    match clause(f, "give") {
        C::GiveBy(Expr::Call { name, .. }, None) => assert_eq!(name, "dist"),
        other => panic!("expected `GiveBy` of a `dist(...)` call, found {other:?}"),
    }
    assert!(matches!(clause(f, "min"), C::Min(None)));
    match clause(f, "score") {
        C::Score(Score::Plain(e)) => {
            assert_eq!(path_parts(e), vec!["bar".to_string(), "s".to_string()]);
        }
        other => panic!("expected a plain `Score`, found {other:?}"),
    }
}

/// A goal's `wants` quantity may be a parenthesised expression.
#[test]
fn a_wants_quantity_may_be_an_expression() {
    let text = "goal g \"x\"\n  scope    any\n  score    bar.s\n  wants    g: (count(own(combat))) own_unit\n  priority P1\n";
    let f = &forms(text)[0];
    match clause(f, "wants") {
        C::Wants(super::ast::Wants::Some { alts, .. }) => {
            assert_eq!(alts.len(), 1);
            match &alts[0].parts[0].0 {
                Expr::Call { name, .. } => assert_eq!(name, "count"),
                other => panic!("expected the quantity to be a `count(...)` call, found {other:?}"),
            }
            assert_eq!(alts[0].parts[0].1, "own_unit");
        }
        other => panic!("expected `Wants`, found {other:?}"),
    }
}

/// The `when` clause of a minimal rule whose condition is `e`.
fn when_of(e: &str) -> Expr {
    let text =
        format!("rule r \"x\"\n  scope    any\n  when     {e}\n  do       go()\n  priority P2\n");
    let f = &forms(&text)[0];
    match clause(f, "when") {
        C::When(e) => e.clone(),
        other => panic!("expected a `when` clause, found {other:?}"),
    }
}

/// The task reads are `Expr::Special` with the word and its arguments as parts.
#[test]
fn parses_the_task_reads() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("live(p, K)", "live", &["p", "K"]),
        ("live_keys(p)", "live_keys", &["p"]),
        ("ended_as(p, K, failed)", "ended_as", &["p", "K", "failed"]),
        ("ended_s(p, K)", "ended_s", &["p", "K"]),
        ("started_s()", "started_s", &[]),
        ("task_of(p)", "task_of", &["p"]),
        ("instance_of(J, p)", "instance_of", &["J", "p"]),
    ];
    for (text, kw, want) in cases {
        match when_of(text) {
            Expr::Special { kw: got, parts, .. } => {
                assert_eq!(&got, kw, "{text}");
                let got: Vec<Vec<String>> = parts.iter().map(path_parts).collect();
                let want: Vec<Vec<String>> = want.iter().map(|p| vec![p.to_string()]).collect();
                assert_eq!(got, want, "{text}");
            }
            other => panic!("expected a `Special` for `{text}`, found {other:?}"),
        }
    }
}

/// `start T(a, b)` is refused with its message.
#[test]
fn refuses_a_start_with_two_keys() {
    let text = "rule r \"x\"\n  scope    any\n  priority P2\n  do       start p(X, Y)\n";
    assert_eq!(
        parse_error(text),
        "`start T(K)`: a started tactic has one parameter, its key"
    );
}

/// `ended_as` with an unknown outcome word is refused with its message.
#[test]
fn refuses_an_unknown_outcome() {
    let text = "rule r \"x\"\n  scope    any\n  when     ended_as(p, K, lost)\n  do       go()\n  priority P2\n";
    assert_eq!(
        parse_error(text),
        "`ended_as` names an outcome: done, failed, timeout, parent or freed"
    );
}

/// A task clause on a rule is refused.
#[test]
fn refuses_the_task_clauses_on_a_rule() {
    let text = "rule r \"x\"\n  scope    any\n  pace     bar.p\n  do       go()\n  priority P2\n";
    assert_eq!(parse_error(text), "this clause is not one of a rule form");
}

/// A goal's `together a, b` is the names form, `C::Together`.
#[test]
fn a_goals_together_names_still_parse() {
    let text = "goal g \"x\"\n  scope    any\n  score    bar.s\n  wants    g: bar.n own_unit\n  priority P1\n  together a, b\n";
    let f = &forms(text)[0];
    let together = f
        .clauses
        .iter()
        .find_map(|c| match &c.c {
            C::Together(names) => Some(names.clone()),
            _ => None,
        })
        .expect("a goal's `together` clause");
    assert_eq!(together, vec!["a".to_string(), "b".to_string()]);
}

// --------------------------------------------------------------------------- The checker of the task clauses, `start`
// and the task reads. Per-form checks (`check_form`) over a toy binding of this test's own.

const TASK_BINDING: &str = "binding tasktoy {\n  time        steps 50 ms;\n  information hidden;\n  unit        elmos: distance;\n  kind        point: position;\n  kind        own_unit: asset;\n  kind task: asset;\n  enum        uc { combat, other };\n  query       own(uc): set(own_unit), pos(own_unit): point, hp_share(own_unit): 1;\n  event       sighting(own_unit, at: point);\n  command     go;\n  role        guard;\n  param       bar.*;\n  param       bar.*_s: number s;\n  param       bar.*_elmos: number elmos;\n}\n";

fn task_params() -> BTreeMap<String, f64> {
    numbers(&[
        ("bar.t_s", 1.0),
        ("bar.t", 1.0),
        ("bar.h", 0.1),
        ("bar.n", 2.0),
        ("bar.p", 1.0),
        ("bar.r_elmos", 300.0),
        ("bar.s", 0.5),
        ("bar.c_s", 1.0),
    ])
}

fn task_precision(d: &super::binding::Dim, v: f64) -> i64 {
    if *d == super::binding::Dim::of("time") {
        (v * 20.0).round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

static TASK_TABLE: HostTable = HostTable {
    queries: &[],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["point", "own_unit", "task"],
    events: &[],
    precision: task_precision,
    literal: task_precision,
};

/// The error messages `check_form` gives the named form of `binding` + `text`.
fn task_errors(binding: &str, text: &str, form: &str) -> Vec<String> {
    let all = format!("{binding}\n{text}");
    let parsed = parse_all(&[Source {
        path: "t.tacl".into(),
        text: all,
        first_line: 1,
    }]);
    let forms: Vec<Form> = parsed
        .into_iter()
        .map(|p| {
            p.form.unwrap_or_else(|e| {
                panic!(
                    "expected the text to parse, found line {}: {}",
                    e.line, e.msg
                )
            })
        })
        .collect();
    let refs: Vec<&Form> = forms.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let names: BTreeSet<String> = forms.iter().map(|f| f.name.clone()).collect();
    let tasks: BTreeSet<String> = forms
        .iter()
        .filter_map(|f| f.task.as_ref().map(|t| t.0.clone()))
        .collect();
    let loops: BTreeMap<String, Vec<(String, String)>> = forms
        .iter()
        .filter(|f| f.kind.is_loop())
        .map(|f| (f.name.clone(), f.typed.clone()))
        .collect();
    let events: BTreeMap<String, super::check::EventSig> = BTreeMap::new();
    let params = [("the toy data".to_string(), task_params())];
    let cx = Ctx {
        b: &b,
        forms: &names,
        tasks: &tasks,
        params: &params,
        events: &events,
        acting_max: 9,
        loops: &loops,
        all: &refs,
        host: &TASK_TABLE,
    };
    let f = forms
        .iter()
        .find(|f| f.name == form)
        .unwrap_or_else(|| panic!("no form `{form}` in {forms:?}"));
    check_form(f, &cx)
        .iter()
        .filter(|d| d.sev == Sev::Error)
        .map(|d| d.msg.clone())
        .collect()
}

fn tactic_p(clauses: &str) -> String {
    format!(
        "tactic p(P: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n  priority P1\n{clauses}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n"
    )
}

/// The types of the task reads: `live` is a truth value, `ended_s` a time.
#[test]
fn types_the_task_reads() {
    let text = format!(
        "{}\nquery q(K: point): bool = live(p, K) and ended_s(p, K) > bar.t_s\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "q");
    assert!(e.is_empty(), "expected a clean query, found {e:?}");
    // `ended_s` is a time, so against a distance it mismatches.
    let bad = format!(
        "{}\nquery q(K: point): bool = ended_s(p, K) > bar.r_elmos\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &bad, "q");
    assert!(
        e.iter().any(|m| m.contains("time against distance")),
        "expected `ended_s` to type as seconds, found {e:?}"
    );
}

/// A key of the wrong type is refused with the key message.
#[test]
fn refuses_a_key_of_the_wrong_type() {
    let text = format!(
        "{}\nquery q(U: own_unit): bool = live(p, U)\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "q");
    assert!(
        e.iter()
            .any(|m| m.contains("`live(p, K)`: p's key is a point, given a own_unit")),
        "expected C5's key message, found {e:?}"
    );
}

/// A read of no tactic is refused.
#[test]
fn refuses_a_read_of_no_tactic() {
    let text = format!(
        "{}\nquery q(K: point): bool = live(nothing_here, K)\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "q");
    assert!(
        e.iter()
            .any(|m| m.contains("`live(nothing_here, ...)`: `nothing_here` is no tactic")),
        "expected C5's no-tactic message, found {e:?}"
    );
}

/// `task_of` where the binding declares no kind `task` is refused.
#[test]
fn refuses_task_of_without_the_kind() {
    let binding = TASK_BINDING.replace("kind task: asset;\n", "");
    let text = format!(
        "{}\nquery q(K: point): bool = task_of(p, K) != none\n",
        tactic_p("")
    );
    let e = task_errors(&binding, &text, "q");
    assert!(
        e.iter().any(|m| m.contains(
            "`task_of` reads tasks: the binding declares no kind `task` (its host keeps no tasks)"
        )),
        "expected C5's missing-kind message, found {e:?}"
    );
}

/// `leaves when` is checked with `U: own_unit`; a non-truth value is refused.
#[test]
fn checks_leaves_when_with_u() {
    let clean = tactic_p("  leaves when hp_share(U) < bar.h\n");
    let e = task_errors(TASK_BINDING, &clean, "p");
    assert!(e.is_empty(), "expected a clean tactic, found {e:?}");
    let bad = tactic_p("  leaves when pos(U)\n");
    let e = task_errors(TASK_BINDING, &bad, "p");
    assert!(
        e.iter()
            .any(|m| m.contains("`leaves when` needs a truth value, given a point")),
        "expected C1's message, found {e:?}"
    );
}

/// A `lends` number that reads the world is refused.
#[test]
fn refuses_a_policy_number_that_reads_the_world() {
    let text = tactic_p("  lends count(own(combat))\n");
    let e = task_errors(TASK_BINDING, &text, "p");
    assert!(
        e.iter().any(|m| m.contains(
            "a policy's number is read once at load: `lends` reads parameters and literals only"
        )),
        "expected C6's message, found {e:?}"
    );
}

/// `start` in a reaction is refused.
#[test]
fn refuses_a_start_in_a_reaction() {
    let text = format!(
        "{}reaction r\n  on sighting(U) at R\n  do start p(R)\n  priority P2\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "r");
    assert!(
        e.iter()
            .any(|m| m.contains("`start` is an action of a rule or a goal")),
        "expected C7's reaction message, found {e:?}"
    );
}

/// `start` with a key of the wrong type is refused.
#[test]
fn refuses_a_start_key_of_the_wrong_type() {
    let text = format!(
        "{}rule r2 \"x\"\n  scope    any\n  each     U in own(combat)\n  do       start p(U)\n  priority P2\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "r2");
    assert!(
        e.iter()
            .any(|m| m.contains("`start p(K)`: p's key is a point, given a own_unit")),
        "expected C7's key message, found {e:?}"
    );
}

// --------------------------------------------------------------------------- The lowering of a started spawn and a
// tactic's hold lines, and the checks across forms (`tasks::check_set`). A root spawns `c` (it runs `r` and starts `p`)
// and `e` (it runs the rest and spawns `q` per spot).

fn tree_binding() -> String {
    TASK_BINDING.replace(
        "query       own(uc)",
        "query       spots(player): set(point), own(uc)",
    )
}

fn tree_params() -> BTreeMap<String, f64> {
    numbers(&[
        ("bar.c_s", 1.0),
        ("bar.t_s", 20.0),
        ("bar.a_s", 5.0),
        ("bar.r_s", 30.0),
        ("bar.n", 2.0),
        ("bar.p", 1.0),
    ])
}

/// The loop tree with `p`'s and `q`'s extra clauses and the decision forms `rules`.
fn tree_text(p: &str, q: &str, rules: &str) -> String {
    format!(
        "strategy top \"x\"\n  scope    any\n  cycle    bar.c_s\n  goals\n    win: any\n  weights  {{}}\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    campaign c for self\n  spawn    campaign e for self\n\n\
campaign c \"x\"\n  scope    any\n  cycle    bar.c_s\n  runs     r\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    tactic p for started\n\n\
campaign e \"x\"\n  scope    any\n  cycle    bar.c_s\n  runs     rest\n  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n  spawn    tactic q for spots(self)\n\n\
tactic p(P: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n{p}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n\
tactic q(S: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n{q}  orient   {{}}\n  decide   {{}}\n  act      {{}}\n  assess   {{}}\n\n{rules}"
    )
}

/// The rule `r` (in `c`) that starts `p` per own fighter.
const START_P: &str =
    "rule r \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  do       start p(pos(U))\n";

/// The messages of severity `sev` that checking the binding and `text` gives.
fn tree_found(text: &str, sev: Sev) -> Vec<String> {
    let sets = [("the toy data".to_string(), tree_params())];
    check_sources(
        &[
            Source {
                path: "b.tacl".into(),
                text: tree_binding(),
                first_line: 1,
            },
            Source {
                path: "t.tacl".into(),
                text: text.into(),
                first_line: 1,
            },
        ],
        &CheckEnv {
            params: &sets,
            host: &TASK_TABLE,
            acting_max: 9,
        },
    )
    .iter()
    .flat_map(|v| {
        v.diags
            .iter()
            .filter(|d| d.sev == sev)
            .map(|d| d.msg.clone())
    })
    .collect()
}

#[track_caller]
fn tree_has(text: &str, sev: Sev, what: &str) {
    let e = tree_found(text, sev);
    assert!(
        e.iter().any(|m| m.contains(what)),
        "expected a {sev:?} with `{what}` in {e:?}"
    );
}

/// `for started` lowers to `SpawnFor::Started`; a started tactic's `for`, `at least` and `cooldown` lower to `timeout`,
/// `at_least` and `rest`. The text checks clean.
#[test]
fn lowers_a_started_spawn() {
    let text = tree_text(
        "  for      bar.t_s\n  at least bar.a_s\n  cooldown bar.r_s\n",
        "",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let forms = forms(&all);
    let refs: Vec<&Form> = forms.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let c = t.get("c").expect("the campaign c");
    assert_eq!(c.spawns[0].how, SpawnFor::Started);
    assert!(c.spawns[0].set.is_none(), "a started spawn has no set");
    let p = t.get("p").expect("the tactic p");
    assert!(p.timeout.is_some(), "`for` lowers to `timeout`");
    assert!(p.at_least.is_some(), "`at least` lowers to `at_least`");
    assert!(p.rest.is_some(), "`cooldown` lowers to `rest`");
    let q = t.get("q").expect("the tactic q");
    assert!(q.timeout.is_none() && q.at_least.is_none() && q.rest.is_none());
}

/// A `start` in a form that runs in another loop than the spawning one is refused.
#[test]
fn refuses_a_start_outside_the_spawning_loop() {
    let rules = format!("{START_P}\nrule r2 \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  do       start p(pos(U))\n");
    let text = tree_text("  for      bar.t_s\n", "", &rules);
    tree_has(&text, Sev::Error, "`start p(...)` in r2: p is started by the loop c (its spawn line), and r2 does not run in it (name it in c's `runs`, or place it `in c`)");
    // `r` (named in c's `runs`) is not refused.
    assert!(
        !tree_found(&text, Sev::Error)
            .iter()
            .any(|m| m.contains("in r:")),
        "the rule c runs is refused"
    );
}

/// A `start` of a tactic spawned `for q(self)` is refused.
#[test]
fn refuses_a_start_of_a_set_spawned_tactic() {
    let rules = format!("{START_P}\nrule r3 \"x\"\n  scope    any\n  priority P2\n  in       c\n  each     U in own(combat)\n  do       start q(pos(U))\n");
    let text = tree_text("  for      bar.t_s\n", "", &rules);
    tree_has(&text, Sev::Error, "`start q(...)`: q is spawned `for ...`, not `for started` (only a started loop's instances are started)");
}

/// A started tactic no form starts gets a warning.
#[test]
fn warns_a_started_tactic_nobody_starts() {
    let text = tree_text("  for      bar.t_s\n", "", "");
    tree_has(
        &text,
        Sev::Warning,
        "the tactic p is spawned `for started`, and no form starts it",
    );
}

/// A started tactic with no `for`, `continue while` or `abort` gets a warning.
#[test]
fn warns_a_started_tactic_that_never_ends() {
    let text = tree_text("", "", START_P);
    tree_has(&text, Sev::Warning, "the tactic p is started and has no `for`, `continue while` or `abort`: an instance may live for the whole game");
}

/// A hold line on a tactic spawned `for q(self)` is refused.
#[test]
fn refuses_hold_lines_on_a_set_spawned_tactic() {
    let text = tree_text("  for      bar.t_s\n", "  for      bar.t_s\n", START_P);
    tree_has(
        &text,
        Sev::Error,
        "`for` on the tactic q: hold lines are read on a started tactic (`spawn ... for started`)",
    );
}

/// `while` is refused on any tactic.
#[test]
fn refuses_while_on_a_tactic() {
    let text = tree_text("  for      bar.t_s\n  while    bar.n > 1\n", "", START_P);
    tree_has(
        &text,
        Sev::Error,
        "`while` on a tactic: a tactic's life is `continue while` and `abort` in its assess",
    );
}

/// A task clause on a set-spawned tactic is refused without `grouped`, and accepted with it.
#[test]
fn refuses_task_clauses_without_a_group() {
    let text = tree_text("  for      bar.t_s\n", "  pace     bar.p\n", START_P);
    tree_has(
        &text,
        Sev::Error,
        "`pace` on the tactic q: it holds no group (spawn it `for started`, or write `grouped`)",
    );
    let grouped = tree_text(
        "  for      bar.t_s\n",
        "  grouped\n  pace     bar.p\n",
        START_P,
    );
    assert!(
        !tree_found(&grouped, Sev::Error)
            .iter()
            .any(|m| m.contains("it holds no group")),
        "a grouped tactic holds a group"
    );
}

/// `yields never` with `lends` is refused.
#[test]
fn refuses_yields_never_with_lends() {
    let text = tree_text(
        "  for      bar.t_s\n  yields   never\n  lends    1\n",
        "",
        START_P,
    );
    tree_has(
        &text,
        Sev::Error,
        "`yields never` and `lends` on p: a group that never yields lends nothing",
    );
}

/// `wants` on a tactic without `priority` is refused.
#[test]
fn refuses_wants_without_priority() {
    let text = tree_text(
        "  for      bar.t_s\n  wants    g: bar.n own_unit\n",
        "",
        START_P,
    );
    tree_has(
        &text,
        Sev::Error,
        "the tactic p hands out units (`wants`) and has no `priority`",
    );
}

/// `started_s()` is refused in a rule that runs in no loop per element (`e`, by `runs rest`), and accepted in a rule
/// placed `in p`.
#[test]
fn refuses_started_s_outside_an_instance() {
    let rules = format!("{START_P}\nrule r4 \"x\"\n  scope    any\n  priority P2\n  when     started_s() > bar.t_s\n  do       go()\n\nrule r5 \"x\"\n  scope    any\n  priority P2\n  in       p\n  when     started_s() > bar.t_s\n  do       go()\n");
    let text = tree_text("  for      bar.t_s\n", "", &rules);
    tree_has(
        &text,
        Sev::Error,
        "`started_s()` reads the evaluating instance's age: r4 runs in no loop per element",
    );
    assert!(
        !tree_found(&text, Sev::Error)
            .iter()
            .any(|m| m.contains("r5 runs in no loop")),
        "a rule in the instance is refused"
    );
}

/// `Placement::runs_in`: a form named in `runs` runs in the loops that name it, a form placed `in L` in that loop (in
/// none where L is outside the tree), every other form in the `runs rest` loops.
#[test]
fn placement_reads_runs_in_and_rest() {
    let c = vec!["a".to_string(), "b".to_string()];
    let e = vec!["rest".to_string()];
    let p: Vec<String> = Vec::new();
    let pl = Placement::new([
        ("c", c.as_slice()),
        ("e", e.as_slice()),
        ("p", p.as_slice()),
    ]);
    assert_eq!(pl.runs_in("a", None), vec!["c"]);
    assert_eq!(pl.runs_in("x", None), vec!["e"]);
    assert_eq!(pl.runs_in("x", Some("p")), vec!["p"]);
    assert_eq!(pl.runs_in("b", Some("p")), vec!["c", "p"]);
    assert!(pl.runs_in("x", Some("gone")).is_empty());
    let no_rest = Placement::new([("c", c.as_slice())]);
    assert!(no_rest.runs_in("x", None).is_empty());
}

/// `start` is a core action of a binding's subset, as `queue` is.
#[test]
fn start_is_a_core_action_of_the_subset() {
    let binding = TASK_BINDING.replace(
        "  role        guard;\n",
        "  role        guard;\n  subset      actions mark;\n",
    );
    let text = format!(
        "{}rule r2 \"x\"\n  scope    any\n  each     U in own(combat)\n  do       start p(pos(U))\n  priority P2\n",
        tactic_p("")
    );
    let e = task_errors(&binding, &text, "r2");
    assert!(
        e.iter()
            .any(|m| m.contains("`start` is a core action outside")),
        "expected check 51 for `start`, found {e:?}"
    );
}

// --------------------------------------------------------------------------- The compiler and the host hook
// (`Effect::Start`, `Host::task`, the specials lowered beside `since`), `outcome::evaluate_young`, and a task read
// on a loop that is no task is refused.

static HOOK_TABLE: HostTable = HostTable {
    queries: &[("own", 0), ("pos", 1), ("hp_share", 2)],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["point", "own_unit", "task"],
    events: &[("sighting", &["own_unit"], Some("point"))],
    precision: task_precision,
    literal: task_precision,
};

const HOOK_TEXT: &str = "campaign c \"x\"\n  scope    any\n  cycle    bar.c_s\n  runs     r\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n  spawn    tactic p for started\n\ntactic p(P: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n  priority P1\n  for      bar.t_s\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\nrule r \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  do       start p(pos(U))\n\nquery qlive(K: point): bool = live(p, K)\n\nquery qended(K: point): bool = ended_as(p, K, failed)\n";

fn hook_query(id: u16, args: &[Val]) -> Result<Val, String> {
    Ok(match id {
        0 => Val::Set(Arc::new(vec![Val::Ent(1, 7)])),
        1 => Val::Ent(0, args.first().and_then(Val::ent).unwrap_or(0) * 10),
        _ => Val::Num(0),
    })
}

/// A host that keeps tasks: it records every read and answers `live` for `p`
/// and `ended_as(..., failed)` true.
struct TaskToy {
    reads: RefCell<Vec<(TaskRead, String, Option<Val>)>>,
}

impl TaskToy {
    fn new() -> TaskToy {
        TaskToy {
            reads: RefCell::new(Vec::new()),
        }
    }
}

impl Host for TaskToy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        hook_query(id, args)
    }
    not_asked!(field, fact, now, instance);
    fn task(&self, read: TaskRead, loop_name: &str, key: Option<&Val>) -> Result<Val, String> {
        self.reads
            .borrow_mut()
            .push((read, loop_name.to_string(), key.cloned()));
        Ok(match read {
            TaskRead::Live => Val::Bool(loop_name == "p"),
            TaskRead::EndedAs(Outcome::Failed) => Val::Bool(true),
            TaskRead::EndedAs(_) => Val::Bool(false),
            _ => Val::None,
        })
    }
}

/// A host that keeps no tasks (the default `Host::task`).
struct PlainToy;

impl Host for PlainToy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        hook_query(id, args)
    }
    not_asked!(field, fact, now, instance);
}

fn hook_program() -> Program {
    let srcs = vec![
        Source {
            path: "b.tacl".into(),
            text: TASK_BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "t.tacl".into(),
            text: HOOK_TEXT.into(),
            first_line: 1,
        },
    ];
    Program::compile(&srcs, &task_params(), &HOOK_TABLE, 9).unwrap_or_else(|e| panic!("{e:?}"))
}

/// `start p(pos(U))` compiles to `Effect::Start` with the key's value.
#[test]
fn a_start_gives_its_effect() {
    let p = hook_program();
    let h = TaskToy::new();
    let fx = p.rules["r"]
        .fire(&h)
        .expect("the rule fires")
        .expect("the rule's effects");
    assert_eq!(
        fx,
        vec![Effect::Start {
            tactic: "p".to_string(),
            key: Val::Ent(0, 70),
            anew: false,
        }]
    );
}

/// `live(p, K)` asks the host hook; a host with no tasks faults.
#[test]
fn the_task_reads_ask_the_host() {
    let p = hook_program();
    let h = TaskToy::new();
    let v = p.defines["qlive"]
        .call(&h, &[Val::Ent(0, 42)])
        .expect("the read answers");
    assert_eq!(v, Val::Bool(true));
    assert_eq!(
        h.reads.borrow().as_slice(),
        [(TaskRead::Live, "p".to_string(), Some(Val::Ent(0, 42)))],
    );
    let e = p.defines["qlive"]
        .call(&PlainToy, &[Val::Ent(0, 42)])
        .expect_err("a host with no tasks faults");
    assert!(
        e.msg.contains("this host keeps no tasks"),
        "expected the default fault, found {e:?}"
    );
}

/// `ended_as(p, K, failed)` passes `TaskRead::EndedAs(Outcome::Failed)`.
#[test]
fn ended_as_passes_its_outcome() {
    let p = hook_program();
    let h = TaskToy::new();
    let v = p.defines["qended"]
        .call(&h, &[Val::Ent(0, 42)])
        .expect("the read answers");
    assert_eq!(v, Val::Bool(true));
    assert_eq!(
        h.reads.borrow().as_slice(),
        [(
            TaskRead::EndedAs(Outcome::Failed),
            "p".to_string(),
            Some(Val::Ent(0, 42)),
        )],
    );
}

/// A young instance reads only its `abort on` reasons: an `abort when` that holds (`bar.n > 1`, with `bar.n` 2) does
/// not end it, `abort on sighting` does.
#[test]
fn young_instances_read_only_their_abort_on() {
    let text = "tactic p(P: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    abort when bar.n > 1\n    abort  on sighting\n";
    let all = format!("{TASK_BINDING}\n{text}");
    let fs = forms(&all);
    let f = fs.iter().find(|f| f.name == "p").expect("the tactic p");
    let items = f
        .clauses
        .iter()
        .find_map(|c| match &c.c {
            C::Block(_, items) if items.iter().any(|i| matches!(i, LoopItem::Abort(..))) => {
                Some(items)
            }
            _ => None,
        })
        .expect("the assess block");
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let o = super::compile::outcomes("p", items, &f.typed, &b, &TASK_TABLE, &task_params())
        .expect("the outcomes lower");
    let h = PlainToy;
    let quiet = super::outcome::evaluate_young(&o, &h, &[], &[]);
    assert_eq!(
        quiet.kind,
        super::outcome::Kind::Continue,
        "a young instance ended on its `abort when`: {quiet:?}"
    );
    let sighted = super::outcome::evaluate_young(&o, &h, &[], &["sighting"]);
    assert_eq!(sighted.kind, super::outcome::Kind::Abort, "{sighted:?}");
    assert_eq!(sighted.reason, "on sighting");
}

/// A task read on a loop that is no task (not spawned `for started`, not `grouped`) is refused; on a started tactic, or
/// a `grouped` one, it is not.
#[test]
fn refuses_a_task_read_on_a_loop_that_is_no_task() {
    let rules = format!(
        "{START_P}\nrule r6 \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  when     live(q, pos(U))\n  do       go()\n\nrule r7 \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  when     live(p, pos(U))\n  do       go()\n"
    );
    let text = tree_text("  for      bar.t_s\n", "", &rules);
    tree_has(
        &text,
        Sev::Error,
        "`live(q, ...)`: q holds no group (spawn it `for started`, or write `grouped`)",
    );
    assert!(
        !tree_found(&text, Sev::Error)
            .iter()
            .any(|m| m.contains("p holds no group")),
        "a read of the started tactic is refused"
    );
    let grouped = tree_text("  for      bar.t_s\n", "  grouped\n", &rules);
    assert!(
        !tree_found(&grouped, Sev::Error)
            .iter()
            .any(|m| m.contains("holds no group")),
        "a read of a grouped tactic is refused"
    );
}

// --------------------------------------------------------------------------- The allocation goals
// (`Program::task_wants`: a tactic's `wants` checked and compiled as a goal `in` the tactic, on the tactic's lines) and
// the task data on `TreeLoop`. The tree has `dist` in the binding.

fn alloc_binding() -> String {
    tree_binding().replace(
        "query       spots(player)",
        "query       dist(point, point): elmos, spots(player)",
    )
}

fn alloc_params() -> BTreeMap<String, f64> {
    let mut p = tree_params();
    p.extend(
        [("bar.h", 0.1), ("bar.s", 0.5), ("bar.r_elmos", 300.0)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v)),
    );
    p
}

static ALLOC_TABLE: HostTable = HostTable {
    queries: &[
        ("own", 0),
        ("pos", 1),
        ("hp_share", 2),
        ("dist", 3),
        ("spots", 4),
    ],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["point", "own_unit", "task"],
    events: &[],
    precision: task_precision,
    literal: task_precision,
};

/// Units 7 and 8 stand at the points 70 and 80, unit 9 nowhere (`pos` none); a
/// unit's `hp_share` is 0, anything else's 1; `dist` is the points' difference.
struct AllocToy;

impl Host for AllocToy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let ent = |i: usize| args.get(i).and_then(Val::ent);
        Ok(match id {
            0 => Val::Set(Arc::new(vec![Val::Ent(1, 7), Val::Ent(1, 8)])),
            1 => match ent(0) {
                Some(9) | None => Val::None,
                Some(u) => Val::Ent(0, u * 10),
            },
            2 => Val::Num(if matches!(args.first(), Some(Val::Ent(1, _))) {
                0
            } else {
                MILLI
            }),
            3 => match (ent(0), ent(1)) {
                (Some(a), Some(b)) => Val::Num((a - b).abs() * MILLI),
                _ => Val::None,
            },
            _ => Val::Set(Arc::new(vec![Val::Ent(0, 100)])),
        })
    }
    not_asked!(field, fact, now, instance);
}

/// The started tactic `p` that wants two guards, nearest to its key first.
const WANTS_P: &str = "  priority P1\n  for      bar.t_s\n  wants    guard: bar.n own_unit\n  give by  dist(pos(U), P)\n  pick     bar.p\n";

fn alloc_sources(text: &str) -> Vec<Source> {
    vec![
        Source {
            path: "b.tacl".into(),
            text: alloc_binding(),
            first_line: 1,
        },
        Source {
            path: "t.tacl".into(),
            text: text.into(),
            first_line: 1,
        },
    ]
}

/// The verdict of the form `name` in `text`.
fn alloc_verdict(text: &str, name: &str) -> super::Verdict {
    let sets = [("the toy data".to_string(), alloc_params())];
    check_sources(
        &alloc_sources(text),
        &CheckEnv {
            params: &sets,
            host: &ALLOC_TABLE,
            acting_max: 9,
        },
    )
    .into_iter()
    .find(|v| v.name.as_deref() == Some(name))
    .unwrap_or_else(|| panic!("no verdict of `{name}`"))
}

fn alloc_program(text: &str) -> Program {
    Program::compile(&alloc_sources(text), &alloc_params(), &ALLOC_TABLE, 9)
        .unwrap_or_else(|e| panic!("{e:?}"))
}

/// The line of `text` (1 first) that starts with `head`.
fn line_of(text: &str, head: &str) -> u32 {
    text.lines()
        .position(|l| l.starts_with(head))
        .unwrap_or_else(|| panic!("no line `{head}`")) as u32
        + 1
}

/// `p`'s `wants` is the goal `task_wants["p"]`: for a key, one instance with the tactic's priority, score 0, its wants
/// and the key as `P`. Checked as a written goal `in p` is: the goal's own warning (check 2, `pick` without a margin)
/// is the tactic's, once, on its first line; a goal that does not compile leaves `p` out of `task_wants`, and says why
/// on the tactic's line.
#[test]
fn a_tactics_wants_compiles_to_a_goal() {
    let text = tree_text(WANTS_P, "", START_P);
    let v = alloc_verdict(&text, "p");
    let errors: Vec<&String> = v
        .diags
        .iter()
        .filter(|d| d.sev == Sev::Error)
        .map(|d| &d.msg)
        .collect();
    assert!(
        errors.is_empty(),
        "expected a clean tactic, found {errors:?}"
    );
    let pick: Vec<u32> = v
        .diags
        .iter()
        .filter(|d| d.msg.contains("`pick` without"))
        .map(|d| d.line)
        .collect();
    assert_eq!(pick, [line_of(&text, "tactic p(")], "{:?}", v.diags);
    assert_eq!(v.runs, Some(Ok(())));
    // What both the tactic's checks and the goal's say is said once.
    let unknown = tree_text(&WANTS_P.replace("guard:", "nobody:"), "", START_P);
    let said: Vec<u32> = alloc_verdict(&unknown, "p")
        .diags
        .iter()
        .filter(|d| d.msg.contains("the role `nobody` is not declared"))
        .map(|d| d.line)
        .collect();
    assert_eq!(said, [line_of(&unknown, "  wants")]);
    let prog = alloc_program(&text);
    let g = &prog.task_wants["p"];
    let insts = g
        .instances_in(&AllocToy, &[Val::Ent(0, 100)])
        .expect("the instances");
    assert_eq!(insts.len(), 1, "one instance per key");
    let i = &insts[0];
    assert_eq!((i.priority, i.score), (1, 0));
    assert_eq!(i.wants, [("guard".to_string(), "own_unit".to_string(), 2)]);
    assert!(
        i.binds.contains(&("P".to_string(), Val::Ent(0, 100))),
        "the key is the tactic's parameter: {:?}",
        i.binds
    );
    assert_eq!(g.pick(&AllocToy, i), Ok(Some(1)));
    // `else none` checks, but no goal compiles it: the tactic's `wants` line says why.
    let bad = tree_text(
        &WANTS_P.replace("bar.n own_unit\n", "bar.n own_unit else none\n"),
        "",
        START_P,
    );
    let wants = format!("line {}:", line_of(&bad, "  wants"));
    let v = alloc_verdict(&bad, "p");
    match &v.runs {
        Some(Err(e)) => assert!(e.contains(&wants), "expected `{wants}` in {e}"),
        other => panic!("expected the goal's refusal, found {other:?}"),
    }
    let prog = alloc_program(&bad);
    assert!(!prog.task_wants.contains_key("p"));
    assert!(
        prog.not_executable
            .iter()
            .any(|(f, why)| f == "p" && why.contains(&wants)),
        "{:?}",
        prog.not_executable
    );
}

/// The task goal's `give by` orders two units by `dist(pos(U), P)`; a fault in it names a line of the tactic.
#[test]
fn give_by_reads_the_key() {
    let text = tree_text(WANTS_P, "", START_P);
    let prog = alloc_program(&text);
    let g = &prog.task_wants["p"];
    let insts = g
        .instances_in(&AllocToy, &[Val::Ent(0, 100)])
        .expect("the instances");
    let i = &insts[0];
    let k7 = g.give_by(&AllocToy, i, &Val::Ent(1, 7));
    let k8 = g.give_by(&AllocToy, i, &Val::Ent(1, 8));
    assert_eq!((k7, k8), (Ok(Some(30 * MILLI)), Ok(Some(20 * MILLI))));
    let f = g
        .give_by(&AllocToy, i, &Val::Ent(1, 9))
        .expect_err("a unit with no place: no key");
    let lines = line_of(&text, "tactic p(")..line_of(&text, "tactic q(");
    assert!(
        lines.contains(&f.line),
        "the fault names line {}, not one of p's ({lines:?}): {}",
        f.line,
        f.msg
    );
}

/// The task goal runs in no loop and is no goal of the decide phase.
#[test]
fn the_task_goal_is_in_no_loop() {
    let text = tree_text(WANTS_P, "", START_P);
    let prog = alloc_program(&text);
    assert!(prog.task_wants.contains_key("p"));
    assert!(
        !prog.goals.contains_key("p") && !prog.rules.contains_key("p"),
        "the decide phase's forms hold the task goal: {prog:?}"
    );
    let tree = prog.tree.as_ref().expect("a root: a tree");
    assert!(
        tree.loops.iter().all(|l| !l.runs.iter().any(|r| r == "p")),
        "a loop runs the task goal"
    );
    assert!(prog.not_executable.is_empty(), "{:?}", prog.not_executable);
}

/// The task data on `TreeLoop`: `priority`, `yields`, `lends` (read at load, in thousandths), `pace`, `leaves` (the
/// key, then `U`), `together`; `grouped` on `q`, `rescues` on the campaign `c`.
#[test]
fn the_policy_data_is_lowered() {
    let p = format!(
        "{WANTS_P}  yields   only to q\n  lends    bar.p share\n  pace     bar.p\n  leaves   when hp_share(U) < bar.h\n  together bar.r_elmos at P share bar.s\n"
    );
    let text = tree_text(&p, "  grouped\n", START_P)
        .replace("  runs     r\n", "  runs     r\n  rescues\n");
    let prog = alloc_program(&text);
    let tree = prog.tree.as_ref().expect("a root: a tree");
    let (p, q, c) = (
        tree.get("p").expect("p"),
        tree.get("q").expect("q"),
        tree.get("c").expect("c"),
    );
    assert_eq!(p.priority, Some(1));
    assert_eq!(p.yields, tree::TaskYields::Only(vec!["q".to_string()]));
    assert_eq!(p.lends, Some((MILLI, true)));
    let key = Val::Ent(0, 100);
    let call = |f: &Option<Arc<super::compile::Func>>, args: &[Val]| {
        f.as_ref()
            .expect("lowered")
            .call(&AllocToy, args)
            .expect("its value")
    };
    assert_eq!(call(&p.pace, std::slice::from_ref(&key)), Val::Num(MILLI));
    // `leaves when hp_share(U) < bar.h`: true for the unit (0), false for the key (1).
    assert_eq!(
        call(&p.leaves, &[key.clone(), Val::Ent(1, 7)]),
        Val::Bool(true)
    );
    let t = p.together.as_ref().expect("together");
    assert_eq!(
        t.r.call(&AllocToy, std::slice::from_ref(&key)),
        Ok(Val::Num(300 * MILLI))
    );
    assert_eq!(call(&t.at, std::slice::from_ref(&key)), key);
    assert_eq!(
        call(&t.share, std::slice::from_ref(&key)),
        Val::Num(MILLI / 2)
    );
    assert!(!p.grouped && !p.rescues);
    assert!(q.grouped && q.yields == tree::TaskYields::Default && q.lends.is_none());
    assert!(c.rescues);
}

// --------------------------------------------------------------------------- The words, the parser, the AST and the
// lowering of `together ... until`, `cooldown ... from start`, `hands to` and `last_started_s`. Parse and lower (the
// tree and the host's table) only.

/// `together R at E share S until C` gives `C::TogetherAt` with `until`, and lowers to a `Together` whose `until` is a
/// function of the tactic's key.
#[test]
fn parses_together_until() {
    let text = "tactic p(K: point) \"x\"\n  scope    any\n  cycle    bar.c\n  together bar.r at pos(K) share bar.s until bar.go > 0\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let f = &forms(text)[0];
    match clause(f, "together") {
        C::TogetherAt {
            r,
            at: Some(_),
            share: Some(_),
            until: Some(u),
        } => {
            assert_eq!(path_parts(r), vec!["bar".to_string(), "r".to_string()]);
            assert!(matches!(u, Expr::Bin { .. }), "until is {u:?}");
        }
        other => panic!("expected `TogetherAt` with `until`, found {other:?}"),
    }
    let lowered = tree_text(
        "  for      bar.t_s\n  together bar.r_elmos at P share bar.s until bar.n > 1\n",
        "",
        START_P,
    );
    let all = format!("{}\n{lowered}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let mut params = tree_params();
    params.insert("bar.r_elmos".to_string(), 300.0);
    params.insert("bar.s".to_string(), 0.5);
    let t = tree::tree(&refs, &b, &TASK_TABLE, &params)
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let p = t.get("p").expect("the tactic p");
    let tg = p.together.as_ref().expect("together lowers");
    let until = tg.until.as_ref().expect("`until` lowers");
    assert_eq!(
        until.call(&AllocToy, &[Val::Ent(0, 100)]),
        Ok(Val::Bool(true)),
        "bar.n is 2 in the toy data"
    );
}

/// `cooldown D from start` (and `cooldown D per P from start`) parse to `Hold::Cooldown(_, _, true)` and lower to
/// `rest` with `rest_from_start`.
#[test]
fn parses_cooldown_from_start() {
    let plain = tactic_p("  cooldown bar.r_s from start\n");
    let f = &forms(&plain)[0];
    match clause(f, "cooldown") {
        C::Hold(super::ast::Hold::Cooldown(_, None, from_start)) => {
            assert!(*from_start);
        }
        other => panic!("expected `Cooldown(_, None, true)`, found {other:?}"),
    }
    let per = tactic_p("  cooldown bar.r_s per P from start\n");
    let f = &forms(&per)[0];
    match clause(f, "cooldown") {
        C::Hold(super::ast::Hold::Cooldown(_, Some(per), from_start)) => {
            assert_eq!(per, "P");
            assert!(*from_start);
        }
        other => panic!("expected `Cooldown(_, Some(\"P\"), true)`, found {other:?}"),
    }
    let lowered = tree_text("  cooldown bar.r_s from start\n", "", START_P);
    let all = format!("{}\n{lowered}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let p = t.get("p").expect("the tactic p");
    assert!(
        p.rest.is_some() && p.rest_from_start,
        "`cooldown ... from start` lowers"
    );
    let q = t.get("q").expect("the tactic q");
    assert!(q.rest.is_none() && !q.rest_from_start);
}

/// `hands to q(K) on done, timeout` parses to `C::Hands`; with no `on` it lowers with the three outcomes.
#[test]
fn parses_hands_to() {
    let text = tactic_p("  hands to q(pos(P)) on done, timeout\n");
    let f = &forms(&text)[0];
    match clause(f, "hands") {
        C::Hands { to, key, on } => {
            assert_eq!(to, "q");
            assert_eq!(on, &vec!["done".to_string(), "timeout".to_string()]);
            match key {
                Expr::Call { name, .. } => assert_eq!(name, "pos"),
                other => panic!("expected the key to be a `pos(...)` call, found {other:?}"),
            }
        }
        other => panic!("expected `Hands`, found {other:?}"),
    }
    let lowered = tree_text("  for      bar.t_s\n  hands to q(P)\n", "", START_P);
    let all = format!("{}\n{lowered}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let p = t.get("p").expect("the tactic p");
    let q = t.get("q").expect("the tactic q");
    assert!(q.hands.is_none());
    let hands = p.hands.as_ref().expect("`hands` lowers");
    assert_eq!(hands.to, "q");
    assert_eq!(
        hands.on,
        vec![
            "done".to_string(),
            "failed".to_string(),
            "timeout".to_string()
        ],
        "no `on` written: the three outcomes"
    );
    assert_eq!(
        hands.key.call(&AllocToy, &[Val::Ent(0, 100)]),
        Ok(Val::Ent(0, 100)),
        "the key is the tactic's own parameter"
    );
}

/// `last_started_s(p, K)` is an `Expr::Special` with those parts.
#[test]
fn parses_last_started_s() {
    match when_of("last_started_s(p, K)") {
        Expr::Special { kw, parts, line } => {
            assert_eq!(kw, "last_started_s");
            assert_eq!(
                parts.iter().map(path_parts).collect::<Vec<_>>(),
                vec![vec!["p".to_string()], vec!["K".to_string()]]
            );
            assert!(line > 0);
        }
        other => panic!("expected a `Special` for `last_started_s(p, K)`, found {other:?}"),
    }
}

/// `hands to q(K) on freed` is refused.
#[test]
fn refuses_hands_on_freed() {
    let text = tactic_p("  hands to q(P) on freed\n");
    assert_eq!(
        parse_error(&text),
        "`hands ... on` names an end: done, failed or timeout (an `abort ... frees` frees its members; a parent's end ends the tasks it started)"
    );
}

// --------------------------------------------------------------------------- The checks of `last_started_s`, of
// `together ... until`, of `cooldown ... from start` and of `hands to`, and its lowering beside `started_s` to
// `Host::task`.

/// `last_started_s(p, K)` types as seconds against `p`'s key; a key of the wrong type is refused with the key message.
#[test]
fn types_last_started_s() {
    let text = format!(
        "{}\nquery q(K: point): bool = last_started_s(p, K) < bar.t_s\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &text, "q");
    assert!(e.is_empty(), "expected a clean query, found {e:?}");
    let bad = format!(
        "{}\nquery q(U: own_unit): bool = last_started_s(p, U) < bar.t_s\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &bad, "q");
    assert!(
        e.iter()
            .any(|m| m.contains("`last_started_s(p, K)`: p's key is a point, given a own_unit")),
        "expected C5's key message, found {e:?}"
    );
}

/// `last_started_s` on a loop that is no task is refused.
#[test]
fn refuses_last_started_s_on_a_loop_that_is_no_task() {
    let rules = format!(
        "{START_P}\nrule r8 \"x\"\n  scope    any\n  priority P2\n  each     U in own(combat)\n  when     last_started_s(q, pos(U)) > bar.t_s\n  do       go()\n"
    );
    let text = tree_text("  for      bar.t_s\n", "", &rules);
    tree_has(
        &text,
        Sev::Error,
        "`last_started_s(q, ...)`: q holds no group (spawn it `for started`, or write `grouped`)",
    );
}

/// `together ... until C` needs a truth value (no `U`); a task read there checks clean.
#[test]
fn checks_together_until() {
    let bad = tactic_p("  together bar.r_elmos until pos(P)\n");
    let e = task_errors(TASK_BINDING, &bad, "p");
    assert!(
        e.iter()
            .any(|m| m.contains("`together ... until` needs a truth value, given a point")),
        "expected C4's `until` message, found {e:?}"
    );
    let clean = tactic_p("  together bar.r_elmos until live(p, P)\n");
    let e = task_errors(TASK_BINDING, &clean, "p");
    assert!(e.is_empty(), "expected a clean tactic, found {e:?}");
}

/// `cooldown ... from start` on a rule is refused.
#[test]
fn refuses_cooldown_from_start_on_a_rule() {
    let text = "rule r \"x\"\n  scope    any\n  priority P2\n  cooldown bar.t_s from start\n  do       go()\n";
    let e = task_errors(TASK_BINDING, text, "r");
    assert!(
        e.iter().any(|m| m.contains(
            "`cooldown ... from start` on r: only a started tactic's instances have a start (`spawn tactic ... for started`)"
        )),
        "expected C8's message, found {e:?}"
    );
}

/// `hands to` a tactic that is no tactic, or with a key of the wrong type, is refused per form; `hands to` a loop that
/// holds no group is refused across forms.
#[test]
fn checks_hands_to() {
    let no_tactic = tactic_p("  hands to nothing_here(P)\n");
    let e = task_errors(TASK_BINDING, &no_tactic, "p");
    assert!(
        e.iter()
            .any(|m| m.contains("`hands to nothing_here(...)`: `nothing_here` is no tactic")),
        "expected C9's no-tactic message, found {e:?}"
    );
    let wrong_key = "tactic p(U: own_unit) \"x\"\n  scope    any\n  cycle    bar.c_s\n  priority P1\n  hands to q(U)\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n\n\
tactic q(P: point) \"x\"\n  scope    any\n  cycle    bar.c_s\n  priority P1\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let e = task_errors(TASK_BINDING, wrong_key, "p");
    assert!(
        e.iter()
            .any(|m| m.contains("`hands to q(K)`: q's key is a point, given a own_unit")),
        "expected C9's key message, found {e:?}"
    );
    // `q` is spawned `for spots(self)` and not `grouped`.
    let text = tree_text("  for      bar.t_s\n  hands to q(P)\n", "", START_P);
    tree_has(
        &text,
        Sev::Error,
        "`hands to q(...)`: q holds no group (spawn it `for started`, or write `grouped`)",
    );
}

/// `hands` on a tactic that holds no group is refused.
#[test]
fn refuses_hands_without_a_group() {
    let text = tree_text("  for      bar.t_s\n", "  hands to p(S)\n", START_P);
    tree_has(
        &text,
        Sev::Error,
        "`hands` on the tactic q: it holds no group (spawn it `for started`, or write `grouped`)",
    );
}

/// `last_started_s(p, K)` asks the host hook with `TaskRead::LastStartedS`.
#[test]
fn last_started_s_asks_the_host() {
    let srcs = vec![
        Source {
            path: "b.tacl".into(),
            text: TASK_BINDING.into(),
            first_line: 1,
        },
        Source {
            path: "t.tacl".into(),
            text: format!("{HOOK_TEXT}\nquery qlast(K: point): s = last_started_s(p, K)\n"),
            first_line: 1,
        },
    ];
    let p =
        Program::compile(&srcs, &task_params(), &HOOK_TABLE, 9).unwrap_or_else(|e| panic!("{e:?}"));
    let h = TaskToy::new();
    let v = p.defines["qlast"]
        .call(&h, &[Val::Ent(0, 42)])
        .expect("the read answers");
    assert_eq!(v, Val::None, "the toy host answers none for this read");
    assert_eq!(
        h.reads.borrow().as_slice(),
        [(
            TaskRead::LastStartedS,
            "p".to_string(),
            Some(Val::Ent(0, 42))
        )],
    );
}

// ---------------------------------------------------------------------------
// `restart T(K)`, a tactic's `soft`, and `yields to` naming a rule or a goal.

/// `restart p(X)` is `Action::Start` with `anew`; `start p(X)` has none; `soft` is `C::Soft`.
#[test]
fn parses_restart_and_soft() {
    let texts = "rule r \"x\"\n  scope    any\n  priority P2\n  do       restart p(X); start p(Y)\n\ntactic p(K: point) \"x\"\n  scope    any\n  cycle    bar.c\n  priority P1\n  soft\n  wants    g: bar.n own_unit\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let fs = forms(texts);
    match clause(&fs[0], "do") {
        C::Do(actions) => {
            let anew: Vec<bool> = actions
                .items
                .iter()
                .map(|g| match &g.action {
                    Action::Start { anew, .. } => *anew,
                    other => panic!("expected `Action::Start`, found {other:?}"),
                })
                .collect();
            assert_eq!(anew, vec![true, false]);
        }
        other => panic!("expected a `do` clause, found {other:?}"),
    }
    assert!(fs[1].clauses.iter().any(|c| matches!(c.c, C::Soft)));
    assert_eq!(
        parse_error("rule r \"x\"\n  scope    any\n  do       restart p\n"),
        "`restart` takes a tactic and its key: `restart T(K)`"
    );
}

/// `yields only to r` (a rule) and `soft` with `wants` check clean and lower (`soft` true); `soft` without `wants` is
/// an error; so is a `yields` name that is no loop, rule or goal; `restart` checks as `start` does.
#[test]
fn checks_soft_yields_to_a_rule_and_restart() {
    let restart = START_P.replace("start p(", "restart p(");
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  soft\n  yields   only to r\n  wants    guard: bar.n own_unit\n",
        "",
        &restart,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let forms = forms(&all);
    let refs: Vec<&Form> = forms.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let p = t.get("p").expect("the tactic p");
    assert!(p.soft);
    assert_eq!(p.yields, tree::TaskYields::Only(vec!["r".to_string()]));
    assert!(!t.get("q").expect("the tactic q").soft);
    let no_wants = tree_text("  for      bar.t_s\n  soft\n", "", START_P);
    tree_has(
        &no_wants,
        Sev::Error,
        "`soft` on the tactic p: it hands out no units (no `wants`)",
    );
    let no_name = tree_text("  for      bar.t_s\n  yields   to zz\n", "", START_P);
    tree_has(
        &no_name,
        Sev::Error,
        "`yields ... zz` on p: `zz` is no loop, rule or goal",
    );
    let wrong_key = START_P.replace("start p(pos(U))", "restart p(U)");
    tree_has(
        &tree_text("  for      bar.t_s\n", "", &wrong_key),
        Sev::Error,
        "`restart p(K)`: p's key is a point, given a own_unit",
    );
}

/// `takes free` on a tactic is `C::TakesFree` (a goal's `takes T` stays the response table's), `trims` is `C::Trims`, a want's `as:
/// TAG` is its `tag`; the lowering carries all three.
#[test]
fn parses_takes_free_trims_and_a_want_tag() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  takes    free\n  trims\n  wants    guard: until bar.n > 1 of own_unit as: combat\n",
        "",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let p = fs.iter().find(|f| f.name == "p").expect("p");
    assert!(p.clauses.iter().any(|c| matches!(c.c, C::TakesFree)));
    assert!(p.clauses.iter().any(|c| matches!(c.c, C::Trims)));
    match clause(p, "wants") {
        C::Wants(super::ast::Wants::Some { alts, .. }) => {
            assert_eq!(alts[0].tag.as_deref(), Some("combat"));
        }
        other => panic!("expected `wants`, found {other:?}"),
    }
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let tp = t.get("p").expect("the tactic p");
    assert!(tp.takes_free && tp.trims);
    assert_eq!(tp.member_tag.as_deref(), Some("combat"));
}

/// `trims` without an `until` want, and a tag that is no enum value, are refused.
#[test]
fn refuses_trims_without_until_and_an_unknown_tag() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  trims\n  wants    guard: bar.n own_unit as: zz\n",
        "",
        START_P,
    );
    tree_has(
        &text,
        Sev::Error,
        "`trims` on the tactic p: its `wants` has no `until` (only a want until C shrinks to the need)",
    );
    tree_has(
        &text,
        Sev::Error,
        "`as: zz` in a want: `zz` is no enum value of the binding (a tag)",
    );
}

// --------------------------------------------------------------------------- `yields ... when C`,
// `min until C` and `key_of(J, T)`.

/// The first parse error of `text` after the tasks binding, if any.
fn tree_parse_error(text: &str) -> Option<String> {
    parse_all(&[Source {
        path: "t.tacl".into(),
        text: format!("{}\n{text}", tree_binding()),
        first_line: 1,
    }])
    .into_iter()
    .find_map(|p| p.form.err().map(|e| e.msg))
}

/// `yields only to p(K) when C` parses to `TaskYields { when: Some(..) }` with the keyed names and X, checks clean (C
/// reads the key `K` as p's point), and lowers to `TreeLoop.yield_when`; the policy's names stay `Only([p])`.
#[test]
fn parses_checks_and_lowers_a_conditional_yield() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n",
        // (the toy table executes no binding query: the condition reads the key and a parameter)
        "  priority P2\n  grouped\n  yields   only to p(K) when K != none and bar.n > 1\n",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let q = fs.iter().find(|f| f.name == "q").expect("q");
    match clause(q, "yields") {
        C::TaskYields {
            only,
            to,
            when: Some(w),
            ..
        } => {
            assert!(*only);
            assert_eq!(to, &vec!["p".to_string()]);
            assert_eq!(w.names, vec!["p".to_string()]);
            assert_eq!(w.var, "K");
        }
        other => panic!("expected a `TaskYields` with `when`, found {other:?}"),
    }
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    let tq = t.get("q").expect("the tactic q");
    assert_eq!(tq.yields, tree::TaskYields::Only(vec!["p".to_string()]));
    let w = tq.yield_when.as_ref().expect("q's yield condition");
    assert_eq!(w.names, vec!["p".to_string()]);
    assert!(t.get("p").expect("p").yield_when.is_none());
}

/// A key without `when`, `when` without a key, two key names, a rule named with a key and a condition that is no truth
/// value are refused.
#[test]
fn refuses_a_conditional_yield_without_its_parts() {
    let q = |y: &str| {
        tree_text(
            "  for      bar.t_s\n",
            &format!("  yields   {y}\n"),
            START_P,
        )
    };
    let no_when = tree_parse_error(&q("to p(K)")).expect("a parse error");
    assert!(
        no_when.contains("a name with a key takes a member only `when C`"),
        "{no_when}"
    );
    let no_key = tree_parse_error(&q("to p when pos(U) = pos(U)")).expect("a parse error");
    assert!(no_key.contains("C reads the taker's key"), "{no_key}");
    let two = tree_parse_error(&q("to p(K), q(L) when pos(U) = K")).expect("a parse error");
    assert!(two.contains("bind one name for it"), "{two}");
    tree_has(
        &q("to r(K) when pos(U) = K"),
        Sev::Error,
        "`yields ... r(K) when`: `r` is no loop with a key",
    );
    tree_has(
        &q("to p(K) when pos(U)"),
        Sev::Error,
        "`yields ... when` needs a truth value, given a point",
    );
}

/// `min until C` on a tactic parses to `C::MinUntil` and checks as a truth value; anything else is refused.
#[test]
fn parses_and_checks_min_until() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  wants    guard: bar.n own_unit\n  min      until bar.n > 1\n",
        "",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let p = fs.iter().find(|f| f.name == "p").expect("p");
    assert!(p.clauses.iter().any(|c| matches!(c.c, C::MinUntil(_))));
    let bad = tree_text(
        "  for      bar.t_s\n  priority P1\n  wants    guard: bar.n own_unit\n  min      until bar.n\n",
        "",
        START_P,
    );
    tree_has(&bad, Sev::Error, "`min until` must be a condition");
}

/// `key_of(J, T)` types as T's key (a point compares with a point; against seconds it mismatches); J must be a task, T
/// a tactic, two arguments.
#[test]
fn types_key_of() {
    let ok = format!(
        "{}\nquery q(J: task, K: point): bool = key_of(J, p) = K\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &ok, "q");
    assert!(e.is_empty(), "expected a clean query, found {e:?}");
    let as_time = format!(
        "{}\nquery q(J: task): bool = key_of(J, p) > bar.t_s\n",
        tactic_p("")
    );
    assert!(
        !task_errors(TASK_BINDING, &as_time, "q").is_empty(),
        "expected `key_of(J, p)` to type as a point"
    );
    let cases = [
        (
            "key_of(U, p) != none",
            "`key_of(J, T)`: J is a own_unit, not a task",
        ),
        (
            "key_of(J, zz) != none",
            "`key_of(..., zz)`: `zz` is no tactic",
        ),
        (
            "key_of(J) != none",
            "`key_of` takes 2 arguments: `key_of(J, T)`",
        ),
    ];
    for (body, msg) in cases {
        let text = format!(
            "{}\nquery q(J: task, U: own_unit): bool = {body}\n",
            tactic_p("")
        );
        let e = task_errors(TASK_BINDING, &text, "q");
        assert!(
            e.iter().any(|m| m.contains(msg)),
            "{body}: expected `{msg}` in {e:?}"
        );
    }
}

/// A started tactic's `squad MISSION, ...` parses to `C::Squad` with the names in order; it is a tactic's clause only
/// (a rule's is refused).
#[test]
fn parses_a_squad_clause_on_a_tactic_only() {
    let text = "tactic sq(Q: squad) \"x\"\n  scope    any\n  cycle    bar.c\n  squad    t_att, t_raid\n  priority P1\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n";
    let f = &forms(text)[0];
    let missions = f
        .clauses
        .iter()
        .find_map(|c| match &c.c {
            C::Squad(t) => Some(t.clone()),
            _ => None,
        })
        .expect("a squad clause");
    assert_eq!(missions, vec!["t_att".to_string(), "t_raid".to_string()]);
    let e = parse_error(
        "rule r \"x\"\n  scope    any\n  squad    t_att\n  priority P2\n  do       start p(X)\n",
    );
    assert!(!e.is_empty(), "a rule's `squad` is refused");
}

// --------------------------------------------------------------------------- `task_left_s(U, T)` and `soft` on a squad tactic.

/// `task_left_s(U, T)` types as seconds (against a point it mismatches); U must be a unit of ours, T a tactic, two
/// arguments.
#[test]
fn types_task_left_s() {
    let ok = format!(
        "{}\nquery q(U: own_unit): bool = task_left_s(U, p) > bar.t_s\n",
        tactic_p("")
    );
    let e = task_errors(TASK_BINDING, &ok, "q");
    assert!(e.is_empty(), "expected a clean query, found {e:?}");
    let as_point = format!(
        "{}\nquery q(U: own_unit, P: point): bool = task_left_s(U, p) = P\n",
        tactic_p("")
    );
    assert!(
        !task_errors(TASK_BINDING, &as_point, "q").is_empty(),
        "expected `task_left_s(U, p)` to type as seconds"
    );
    let cases = [
        (
            "task_left_s(P, p) > bar.t_s",
            "`task_left_s(U, T)`: U is a point, not a own_unit",
        ),
        (
            "task_left_s(U, zz) > bar.t_s",
            "`task_left_s(..., zz)`: `zz` is no tactic",
        ),
        (
            "task_left_s(U) > bar.t_s",
            "`task_left_s` takes 2 arguments: `task_left_s(U, T)`",
        ),
    ];
    for (body, msg) in cases {
        let text = format!(
            "{}\nquery q(U: own_unit, P: point): bool = {body}\n",
            tactic_p("")
        );
        let e = task_errors(TASK_BINDING, &text, "q");
        assert!(
            e.iter().any(|m| m.contains(msg)),
            "{body}: expected `{msg}` in {e:?}"
        );
    }
}

/// The tree marks the tactics some form's `task_left_s` names (`left_read`), and only those; the text checks clean.
#[test]
fn lowers_the_tactics_task_left_s_reads() {
    let rules = format!(
        "{START_P}\nrule s \"x\"\n  scope    any\n  in       c\n  priority P2\n  each     U in own(combat) : task_left_s(U, p) > bar.t_s\n  do       start p(pos(U))\n"
    );
    let text = tree_text("  for      bar.t_s\n  priority P1\n", "", &rules);
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    assert!(t.get("p").expect("p").left_read);
    assert!(!t.get("q").expect("q").left_read);
}

/// A `task_left_s` read only inside a define's body or a query's
/// marks its tactic too (`p` by the define, `q` by the query); the text checks clean. A scan that
/// saw no define or query body would leave the host without the leave time.
#[test]
fn marks_the_tactics_a_defines_or_querys_task_left_s_reads() {
    let rules = format!(
        "{START_P}\ndefine p_out(U: own_unit): bool = task_left_s(U, p) > bar.t_s\n\nquery q_out(U: own_unit): bool = task_left_s(U, q) > bar.t_s\n\nrule s \"x\"\n  scope    any\n  in       c\n  priority P2\n  each     U in own(combat) : p_out(U) and q_out(U)\n  do       start p(pos(U))\n"
    );
    let text = tree_text("  for      bar.t_s\n  priority P1\n", "", &rules);
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    let t = tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree");
    assert!(t.get("p").expect("p").left_read, "the define's read");
    assert!(t.get("q").expect("q").left_read, "the query's read");
}

/// `soft` on a squad tactic needs no `wants` (its squads' members are its soft members); on a started tactic without
/// `squad` it is an error.
#[test]
fn a_squad_tactics_soft_needs_no_wants() {
    let x11 = "`soft` on the tactic p: it hands out no units (no `wants`)";
    tree_has(
        &tree_text("  for      bar.t_s\n  priority P1\n  soft\n", "", START_P),
        Sev::Error,
        x11,
    );
    let squad = tree_found(
        &tree_text("  squad    t_att\n  soft\n  priority P1\n", "", START_P),
        Sev::Error,
    );
    assert!(!squad.iter().any(|m| m.contains(x11)), "{squad:?}");
}

// ---------------------------------------------------------------------------
// `soft except L until C`, a `when` per keyed name and
// `yields never to L`.

/// The tree of `text` (the tasks binding and parameters).
fn tree_tree(text: &str) -> tree::Tree {
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let refs: Vec<&Form> = fs.iter().collect();
    let b = Binding::from_forms(refs.iter().copied());
    tree::tree(&refs, &b, &TASK_TABLE, &tree_params())
        .unwrap_or_else(|e| panic!("{e:?}"))
        .expect("a root: a tree")
}

/// `soft except q, p until P != none` parses to `soft` and two clauses beside it, checks clean and lowers to
/// `soft_except` and `soft_until`; plain `soft` lowers neither.
#[test]
fn parses_checks_and_lowers_soft_except_until() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  soft     except q, p until P != none and bar.n > 1\n  wants    guard: bar.n own_unit\n",
        "",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let p = fs.iter().find(|f| f.name == "p").expect("p");
    assert!(p.clauses.iter().any(|c| matches!(c.c, C::Soft)));
    assert!(p
        .clauses
        .iter()
        .any(|c| matches!(&c.c, C::SoftExcept(l) if *l == vec!["q".to_string(), "p".to_string()])));
    assert!(p.clauses.iter().any(|c| matches!(c.c, C::SoftUntil(_))));
    let t = tree_tree(&text);
    let tp = t.get("p").expect("p");
    assert!(tp.soft && tp.soft_until.is_some());
    assert_eq!(tp.soft_except, vec!["q".to_string(), "p".to_string()]);
    let plain = tree_tree(&tree_text(
        "  for      bar.t_s\n  priority P1\n  soft\n  wants    guard: bar.n own_unit\n",
        "",
        START_P,
    ));
    let pp = plain.get("p").expect("p");
    assert!(pp.soft && pp.soft_until.is_none() && pp.soft_except.is_empty());
}

/// A name in `except` that is no loop, an `until` that is no truth value, and either on a squad tactic are refused.
#[test]
fn refuses_soft_except_until_without_their_parts() {
    let p = |soft: &str| {
        tree_text(
            &format!("  for      bar.t_s\n  priority P1\n  soft     {soft}\n  wants    guard: bar.n own_unit\n"),
            "",
            START_P,
        )
    };
    tree_has(
        &p("except zz"),
        Sev::Error,
        "`soft except zz`: `zz` is no loop",
    );
    tree_has(
        &p("until bar.n"),
        Sev::Error,
        "`soft ... until` needs a truth value",
    );
    tree_has(
        &tree_text(
            "  squad    t_att\n  soft     until bar.n > 1\n  priority P1\n",
            "",
            START_P,
        ),
        Sev::Error,
        "on the squad tactic p",
    );
}

/// `yields to p(K) when C1, r, q(Y) when C2`: two groups, each with its own key name, check clean and lower to one
/// condition per group (`YieldCond::of`); `yields never to c, r` lowers to `yields_never_to`.
#[test]
fn parses_checks_and_lowers_a_when_per_name_and_yields_never_to() {
    let text = tree_text(
        "  for      bar.t_s\n  priority P1\n  yields   never to c, r\n",
        "  priority P2\n  grouped\n  yields   to p(K) when K != none and bar.n > 1, r, q(Y) when Y = S\n",
        START_P,
    );
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let all = format!("{}\n{text}", tree_binding());
    let fs = forms(&all);
    let q = fs.iter().find(|f| f.name == "q").expect("q");
    match clause(q, "yields") {
        C::TaskYields {
            to, when: Some(w), ..
        } => {
            assert_eq!(to, &vec!["p".to_string(), "r".to_string(), "q".to_string()]);
            assert_eq!(
                (w.names.clone(), w.var.clone()),
                (vec!["p".to_string()], "K".to_string())
            );
            assert_eq!(w.more.len(), 1);
            assert_eq!(
                (w.more[0].names.clone(), w.more[0].var.clone()),
                (vec!["q".to_string()], "Y".to_string())
            );
        }
        other => panic!("expected a `TaskYields` with `when`, found {other:?}"),
    }
    let t = tree_tree(&text);
    let w = t
        .get("q")
        .expect("q")
        .yield_when
        .as_ref()
        .expect("q's conditions");
    assert_eq!(w.groups().count(), 2);
    assert_eq!(
        w.of("p").map(|g| g.names.clone()),
        Some(vec!["p".to_string()])
    );
    assert_eq!(
        w.of("q").map(|g| g.names.clone()),
        Some(vec!["q".to_string()])
    );
    assert!(w.of("r").is_none());
    assert_eq!(
        t.get("p").expect("p").yields_never_to,
        vec!["c".to_string(), "r".to_string()]
    );
}

/// A name with two `when`s, a `never to` name that is no loop, rule or goal, one the tactic also yields to, and `yields
/// never to` beside `yields never` are refused.
#[test]
fn refuses_a_when_per_name_and_yields_never_to_without_their_parts() {
    let q = |y: &str| {
        tree_text(
            "  for      bar.t_s\n",
            &format!("  grouped\n  priority P2\n{y}"),
            START_P,
        )
    };
    let twice = tree_parse_error(&q(
        "  yields   to p(K) when K != none, p(L) when L != none\n",
    ))
    .expect("a parse error");
    assert!(twice.contains("has a `when` already"), "{twice}");
    tree_has(
        &q("  yields   never to zz\n"),
        Sev::Error,
        "`yields never to zz` on q: `zz` is no loop, rule or goal",
    );
    tree_has(
        &q("  yields   to r\n  yields   never to r\n"),
        Sev::Error,
        "its `yields` names r too",
    );
    tree_has(
        &q("  yields   never\n  yields   never to r\n"),
        Sev::Error,
        "`yields never` refuses every taker already",
    );
}

// ---------------------------------------------------------------------------
// `ends stop [if C]`, the refusal of `before` and `after`, the arbiter's order by the loop tree, an enum value's code
// from its name.

/// `ends stop if C` parses, checks clean and lowers to `ends_stop` (with C a function of the tactic's parameter and
/// U); without C it lowers without one; a C that is no truth value, and the clause on a tactic that holds no group,
/// are refused.
#[test]
fn parses_checks_and_lowers_ends_stop() {
    let p = |ends: &str| {
        tree_text(
            &format!("  for      bar.t_s\n  priority P1\n  wants    guard: bar.n own_unit\n{ends}"),
            "",
            START_P,
        )
    };
    let text = p("  ends     stop if U != none and P != none and bar.n > 1\n");
    let e = tree_found(&text, Sev::Error);
    assert!(e.is_empty(), "expected a clean text, found {e:?}");
    let ends = |text: &str| tree_tree(text).get("p").expect("p").ends_stop.clone();
    assert!(matches!(ends(&text), Some(Some(_))));
    assert!(matches!(ends(&p("  ends     stop\n")), Some(None)));
    assert!(ends(&p("")).is_none());
    tree_has(
        &p("  ends     stop if bar.n\n"),
        Sev::Error,
        "`ends stop if` needs a truth value",
    );
    tree_has(
        &tree_text("  for      bar.t_s\n", "  ends     stop\n", START_P),
        Sev::Error,
        "`ends stop` on the tactic q: it holds no group",
    );
    let not_stop = tree_parse_error(&p("  ends     go\n")).expect("a parse error");
    assert!(
        not_stop.contains("a tactic's end action is `ends stop [if C]`"),
        "{not_stop}"
    );
}

/// `before` and `after` are no clauses: the parse error points to the loop's written order.
#[test]
fn refuses_before_and_after() {
    for word in ["before", "after"] {
        let text = format!(
            "rule r2 \"x\"\n  scope    any\n  priority P2\n  {word}   r\n  do       hold(self)\n"
        );
        let e = parse_error(&text);
        assert!(
            e.contains(&format!("`{word}` is no clause")) && e.contains("`runs` list"),
            "{e}"
        );
    }
}

/// The arbiter's order between equal priorities: the loops depth-first over the spawn lists as written, each loop's
/// forms as it writes them (`rest` at its place, then the forms placed `in` it). The tree's own order (the texts': c,
/// e, p, q) is not it.
#[test]
fn the_arbiters_order_follows_the_spawn_lists() {
    let text = tree_text("", "", START_P);
    let t = tree_tree(&text);
    let at = |n: &str| t.loops.iter().position(|l| l.name == n).expect("a loop");
    let names: Vec<&str> = tree::spawn_order(&t.loops)
        .iter()
        .map(|&i| t.loops[i].name.as_str())
        .collect();
    assert_eq!(names, ["top", "c", "p", "e", "q"]);
    assert!(
        at("e") < at("p"),
        "the tree keeps the texts' order: {:?}",
        t.loops.iter().map(|l| &l.name).collect::<Vec<_>>()
    );
    let decision: Vec<String> = ["z1", "r", "in_q", "z2"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let placed = |n: &str| (n == "in_q").then(|| "q".to_string());
    let order = tree::arbiter_order(&t, &decision, &placed);
    let forms: Vec<(&str, Vec<&str>)> = order
        .iter()
        .map(|(l, fs)| (l.as_str(), fs.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(
        forms,
        vec![
            ("top", vec![]),
            ("c", vec!["r"]),
            ("p", vec![]),
            ("e", vec!["z1", "z2"]),
            ("q", vec!["in_q"])
        ]
    );
}

/// Under `EnumCodes::Names` an enum value's code comes from its name, so a value declared before it does not change it;
/// by default the code is the value's place, which the added value moves.
#[test]
fn an_enum_code_by_name_does_not_move() {
    let code = |decl: &str| {
        let fs = forms(&TASK_BINDING.replace("enum        uc { combat, other };", decl));
        Binding::from_forms(fs.iter()).enum_code("combat")
    };
    let plain = "enum        uc { combat, other };";
    let more = "enum        uc { zz_unused, combat, other };";
    assert_eq!((code(plain), code(more)), (Some(0), Some(1)));
    let _names = super::compile::EnumCodes::Names.begin();
    assert_eq!(code(plain), code(more));
    assert_eq!(code(plain), Some(super::binding::enum_code("combat")));
}
