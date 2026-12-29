//! Constructs that save a text its repetitions: `each` on a rule, `do first`, a parameter of an enum's type; and a
//! record rebuilt from its parts. Toy texts with their own numbers.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use super::compile::{Effect, Host, HostTable, Val, ENUM_KIND, MILLI};
use super::situ::{Entry, Reading, Record, VecEntry, Vector};
use super::tests_util::{files, milli, not_asked, numbers};
use super::*;

const PIECE: u16 = 0;

/// Pieces with a value and a shape, an enum of shapes, a command that tags and one that makes a shape.
const BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  unit        credits: value;
  enum        shape { star, round, square };
  enum        mood { calm, wild };
  kind        piece: asset;
  command     tag(unit: piece), make(at: piece, shape: shape), note(unit: piece, by: credits);
  event       ping(piece);
  query       pieces(): set(piece) \"our pieces, in id order\",
              value_of(piece): credits \"a piece's value\",
              shape_of(piece): shape \"a piece's shape\",
              mood_of(piece): mood \"a piece's mood\";
  fact        seen(piece);
  param       toy.*;
  param       toy.*_credits: number credits;
  param       toy.*_shape: enum shape;
  param       toy.*.*_shape: enum shape;
  level       low, high;
}
";

static TABLE: HostTable = HostTable {
    queries: &[
        ("pieces", 0),
        ("value_of", 1),
        ("shape_of", 2),
        ("mood_of", 3),
    ],
    fields: &[],
    facts: &[("seen", 0)],
    actions: &[("tag", 0), ("make", 1), ("note", 2)],
    kinds: &["piece", "player"],
    events: &[("ping", &["piece"], None)],
    precision: milli,
    literal: milli,
};

/// Pieces 1, 2, 3 worth 4, 8 and 12 credits; piece 1 is round, piece 2 square, piece 3 neither.
struct Toy;

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let p = args.first().and_then(Val::ent).unwrap_or(0);
        Ok(match id {
            0 => Val::Set(Arc::new((1..=3).map(|i| Val::Ent(PIECE, i)).collect())),
            1 => Val::Num(4 * p * MILLI),
            // Enum values are numbered as declared: star 0, round 1, square 2, calm 3, wild 4.
            _ => Val::Ent(ENUM_KIND, p),
        })
    }
    fn level(&self) -> Option<&'static str> {
        Some("high")
    }
    fn field(&self, _: &Val, id: u16) -> Result<Val, String> {
        Err(format!("no field {id}"))
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        1
    }
}

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.bar_credits", 6.0),
        ("toy.top_credits", 10.0),
        ("toy.huge_credits", 100.0),
    ])
}

fn sources(text: &str) -> Vec<Source> {
    files(&[("toy.tacl", BINDING), ("text.tacl", text)])
}

fn compile_with(text: &str, params: &BTreeMap<String, f64>) -> Program {
    Program::compile(&sources(text), params, &TABLE, 1)
        .unwrap_or_else(|e| panic!("the texts do not compile:\n{}", e.join("\n")))
}

fn compile(text: &str) -> Program {
    compile_with(text, &params())
}

/// The checker's findings, one line each.
fn findings_with(text: &str, params: &BTreeMap<String, f64>) -> Vec<String> {
    let sets = [("the data".to_string(), params.clone())];
    let env = CheckEnv {
        params: &sets,
        host: &TABLE,
        acting_max: 1,
    };
    check_sources(&sources(text), &env)
        .iter()
        .flat_map(|v| v.to_string().lines().map(String::from).collect::<Vec<_>>())
        .collect()
}

fn findings(text: &str) -> Vec<String> {
    findings_with(text, &params())
}

fn piece(i: i64) -> Val {
    Val::Ent(PIECE, i)
}

/// Each call as its name and its unlabelled-or-labelled argument values.
fn calls(effects: &[Effect]) -> Vec<(String, Vec<Val>)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Call { name, args, .. } => {
                Some((name.clone(), args.iter().map(|a| a.1.clone()).collect()))
            }
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------ `each` on a rule

const EACH: &str = "rule tag_rich \"every piece worth more than the bar is tagged\"
  scope    any
  each     P in pieces() : value_of(P) > toy.bar_credits
  where    V = value_of(P)
  when     V < toy.top_credits or P = P
  do       note(unit: P, by: V)
  priority P2

rule tag_pairs \"every pair of a rich piece and a cheaper one\"
  scope    any
  each     P in pieces() : value_of(P) > toy.bar_credits for Q in pieces() : value_of(Q) < value_of(P)
  when     value_of(P) < toy.top_credits
  do       tag(unit: Q)
  priority P2

rule tag_none \"no piece is worth that much\"
  scope    any
  each     P in pieces() : value_of(P) > toy.huge_credits
  do       tag(unit: P)
  priority P2
";

#[test]
fn a_rule_with_each_fires_once_per_tuple_in_the_sets_order() {
    assert!(findings(EACH).is_empty(), "{:?}", findings(EACH));
    let p = compile(EACH);
    let r = &p.rules["tag_rich"];
    assert!(r.has_each());
    let effects = r.fire(&Toy).unwrap().unwrap();
    assert_eq!(
        calls(&effects),
        vec![
            ("note".to_string(), vec![piece(2), Val::Num(8 * MILLI)]),
            ("note".to_string(), vec![piece(3), Val::Num(12 * MILLI)]),
        ]
    );
    let firings = r.firings(&Toy).unwrap();
    assert_eq!(firings.len(), 2);
    assert_eq!(firings[1].binds, vec![("P".to_string(), piece(3))]);
    // Two binders: the tuples in order; the `when` per tuple (piece 3 is worth 12, not below 10).
    let pairs = calls(&p.rules["tag_pairs"].fire(&Toy).unwrap().unwrap());
    assert_eq!(pairs, vec![("tag".to_string(), vec![piece(1)])]);
    // No tuple: what a failing `when` gives.
    assert_eq!(p.rules["tag_none"].fire(&Toy), Ok(None));
    assert!(!compile("rule plain \"no binder\"\n  scope    any\n  do       tag(unit: P) for P in pieces()\n  priority P2\n")
        .rules["plain"]
        .has_each());
}

// ------------------------------------------------------------------ a record rebuilt from its parts

fn vector(v: i64, breach: bool) -> Vector {
    Vector {
        kind: 0,
        anchor: Val::Ent(1, -1),
        items: vec![(
            VecEntry {
                metric: "force".into(),
                args: Vec::new(),
                label: "force".into(),
            },
            Reading::seen(v),
        )],
        breach,
    }
}

#[test]
fn a_record_rebuilt_from_its_parts_is_the_same_record() {
    let mut r = Record::new(vec![0, 2], 3, Some(40), 4);
    for t in 0..7 {
        if r.is_due() {
            r.push(t * 10, vec![vector(t * MILLI, t == 3)]);
        }
        r.advance();
    }
    let mut back = Record::from_parts(
        r.kinds.clone(),
        r.every,
        r.keep,
        r.max,
        r.entries.clone(),
        r.thinks(),
        r.breaches,
    );
    assert_eq!(back, r);
    assert_eq!((back.thinks(), back.breaches), (7, 1));
    // It goes on the same way.
    for t in 7..12 {
        assert_eq!(back.is_due(), r.is_due(), "think {t}");
        if r.is_due() {
            r.push(t * 10, vec![vector(t * MILLI, false)]);
            back.push(t * 10, vec![vector(t * MILLI, false)]);
        }
        r.advance();
        back.advance();
        assert_eq!(back, r);
    }
    let empty: VecDeque<Entry> = VecDeque::new();
    let fresh = Record::from_parts(vec![0], 1, None, 2, empty, 0, 0);
    assert_eq!(fresh, Record::new(vec![0], 1, None, 2));
}

// ------------------------------------------------------------------ `do first`

const FIRST: &str = "rule shape_by_value \"each piece gets the first shape its value calls for\"
  scope    any
  each     P in pieces()
  do       first { make(at: P, shape: star) if value_of(P) > toy.top_credits;
                   make(at: P, shape: square) if value_of(P) > toy.bar_credits;
                   make(at: P, shape: round) otherwise }
  priority P2

rule tag_first_rich \"the first item that gives an effect: a repeated one takes all of its elements\"
  scope    any
  do       first { tag(unit: P) for P in pieces() if value_of(P) > toy.huge_credits;
                   tag(unit: P) for P in pieces() if value_of(P) > toy.bar_credits;
                   note(unit: P, by: value_of(P)) for P in pieces() }
  priority P2

goal pick_shape \"each piece's instance makes the first shape that fits\"
  scope    any
  each     P in pieces()
  score    0
  wants    none
  do       first { make(at: P, shape: star) if value_of(P) > toy.top_credits;
                   make(at: P, shape: round) otherwise }
  priority P2

reaction on_ping \"a pinged piece gets one shape\"
  on       ping(P)
  do       first { make(at: P, shape: square) if value_of(P) > toy.bar_credits;
                   make(at: P, shape: round) otherwise }
  priority P1
";

fn shape(i: i64) -> Val {
    // round 0, square 1, star 2 here; the program numbers enum values as declared (star 0, round 1, square 2).
    Val::Ent(ENUM_KIND, [1, 2, 0][i as usize])
}

#[test]
fn do_first_runs_the_first_item_that_gives_an_effect() {
    assert!(findings(FIRST).is_empty(), "{:?}", findings(FIRST));
    let p = compile(FIRST);
    let made = calls(&p.rules["shape_by_value"].fire(&Toy).unwrap().unwrap());
    let make = |i: i64, s: i64| ("make".to_string(), vec![piece(i), shape(s)]);
    // Worth 4, 8, 12 against the bar 6 and the top 10.
    assert_eq!(made, vec![make(1, 0), make(2, 1), make(3, 2)]);
    // The first repeated item gives nothing (no piece above 100); the second all its elements, the third nothing.
    let tags = calls(&p.rules["tag_first_rich"].fire(&Toy).unwrap().unwrap());
    let tag = |i: i64| ("tag".to_string(), vec![piece(i)]);
    assert_eq!(tags, vec![tag(2), tag(3)]);
    // A goal: the same choice in `instances` and in `effects_with`.
    let g = &p.goals["pick_shape"];
    let insts = g.instances(&Toy).unwrap();
    for (inst, s) in insts.iter().zip([0, 0, 2]) {
        let i = inst.key.ent().unwrap();
        assert_eq!(calls(&inst.effects), vec![make(i, s)]);
        assert_eq!(
            calls(&g.effects_with(&Toy, inst, &[]).unwrap()),
            vec![make(i, s)]
        );
    }
    assert_eq!(insts[2].first, Some(0));
    assert_eq!(insts[0].first, Some(1));
    // A reaction.
    let fired = |i: i64| {
        calls(
            &p.reactions["on_ping"]
                .fire(&Toy, &[piece(i)], None)
                .unwrap()
                .unwrap(),
        )
    };
    assert_eq!(fired(1), vec![make(1, 0)]);
    assert_eq!(fired(3), vec![make(3, 1)]);
}

// ------------------------------------------------------------------ `first for x in S { ... }`

/// A plain item before the block; the block's lines per piece (worth 4, 8, 12 against the bar 6 and the top 10): the
/// first whose guard holds acts with all of its actions. The fourth line's guard divides by zero: no piece reaches it,
/// so it is never read. A second rule's `otherwise` line takes the pieces no earlier line took.
const EACH_FIRST: &str = "rule each_first_shape \"each piece the first line that holds; its later lines unread\"
  scope    any
  do       tag(unit: P) for P in pieces() if value_of(P) > toy.top_credits;
           first for P in pieces() {
             make(at: P, shape: star), note(unit: P, by: value_of(P)) if value_of(P) > toy.top_credits;
             make(at: P, shape: square) if value_of(P) > toy.bar_credits;
             make(at: P, shape: round) if value_of(P) > 0;
             tag(unit: P) if value_of(P) / (value_of(P) - value_of(P)) > 0;
             note(unit: P, by: toy.bar_credits) otherwise }
  priority P2

rule each_first_rest \"the top piece a star, every other piece a note\"
  scope    any
  do       first for P in pieces() {
             make(at: P, shape: star) if value_of(P) > toy.top_credits;
             note(unit: P, by: value_of(P)) otherwise }
  priority P2
";

#[test]
fn first_for_chooses_per_element_and_reads_no_later_line() {
    assert!(
        findings(EACH_FIRST).is_empty(),
        "{:?}",
        findings(EACH_FIRST)
    );
    let p = compile(EACH_FIRST);
    let made = calls(&p.rules["each_first_shape"].fire(&Toy).unwrap().unwrap());
    let make = |i: i64, s: i64| ("make".to_string(), vec![piece(i), shape(s)]);
    let note = |i: i64, by: i64| ("note".to_string(), vec![piece(i), Val::Num(by * MILLI)]);
    // The plain item (piece 3 tagged), then piece by piece: 1 round, 2 square, 3 star with its note. Read as plain
    // items, every line would act for every piece where its guard holds, and the fourth guard would fault.
    assert_eq!(
        made,
        vec![
            ("tag".to_string(), vec![piece(3)]),
            make(1, 0),
            make(2, 1),
            make(3, 2),
            note(3, 12),
        ]
    );
    let rest = calls(&p.rules["each_first_rest"].fire(&Toy).unwrap().unwrap());
    assert_eq!(rest, vec![note(1, 4), note(2, 8), make(3, 2)]);
}

#[test]
fn first_for_is_a_do_clauses_and_its_lines_have_no_for() {
    let own_for = "rule r \"x\"
  scope    any
  do       first for P in pieces() { tag(unit: Q) for Q in pieces() if value_of(Q) > 0 }
  priority P2
";
    let f = findings(own_for);
    assert!(
        f.iter().any(|m| m.contains("has no `for` of its own")),
        "{f:?}"
    );
    let in_choose = "rule r \"x\"
  scope    any
  do       choose how { a: first for P in pieces() { tag(unit: P) if value_of(P) > 0 }; b: tag(unit: P) for P in pieces() } default a
  priority P2
";
    let f = findings(in_choose);
    assert!(
        f.iter().any(|m| m.contains("is a `do` clause's form")),
        "{f:?}"
    );
}

#[test]
fn else_is_not_executable_and_says_why() {
    let text = "rule fall_back \"a tag, else a note\"
  scope    any
  do       tag(unit: P) for P in pieces() else note(unit: argmax over Q in pieces() of value_of(Q), by: toy.bar_credits)
  priority P2
";
    let p = Program::compile(&sources(text), &params(), &TABLE, 1);
    let not_run = match &p {
        Ok(p) => p.not_executable.clone(),
        Err(e) => panic!("{e:?}"),
    };
    assert!(
        not_run
            .iter()
            .any(|(f, why)| f == "fall_back" && why.contains("`else` is not executable")),
        "{not_run:?}"
    );
}

// ------------------------------------------------------------------ a fallback behind a `where` with no value (check 69)

/// R has no value here (no piece is worth more than the huge bar): the instance is left out before its `do`, so the
/// fallback, written for the case the first item does not cover, would never run there.
const DEAD_FALLBACK: &str = "rule shape_the_richest \"the richest of the very rich pieces becomes a star, else each piece round\"
  scope    any
  each     P in pieces()
  where    R = argmax over E in {E in pieces() : value_of(E) > toy.huge_credits} of value_of(E)
  do       first { make(at: R, shape: star) if value_of(P) > toy.bar_credits;
                   make(at: P, shape: round) otherwise }
  priority P2
";

#[test]
fn a_fallback_behind_a_where_with_no_value_is_refused() {
    let found = findings(DEAD_FALLBACK);
    assert!(
        found.iter().any(|f| f.contains("(check 69)")
            && f.contains("`make(...)` does not read `R`")
            && f.contains("`argmax over` a set")),
        "{found:?}"
    );
    assert!(Program::compile(&sources(DEAD_FALLBACK), &params(), &TABLE, 1).is_err());
    // The same with `otherwise` in a plain `do`, and in a goal; through another definition; through a define.
    let plain = DEAD_FALLBACK
        .replace("do       first {", "do       ")
        .replace("otherwise }", "otherwise");
    let goal = DEAD_FALLBACK
        .replace("rule shape_the_richest", "goal shape_the_richest")
        .replace("  do ", "  score    0\n  wants    none\n  do ");
    let through = DEAD_FALLBACK.replace(
        "  do       first { make(at: R,",
        "  where    S = R\n  do       first { make(at: S,",
    );
    let define = format!(
        "define richest: piece = argmax over E in {{E in pieces() : value_of(E) > toy.huge_credits}} of value_of(E)\n\n{}",
        DEAD_FALLBACK.replace("where    R = argmax over E in {E in pieces() : value_of(E) > toy.huge_credits} of value_of(E)", "where    R = richest")
    );
    for t in [&plain, &goal, &through, &define] {
        let found = findings(t);
        assert!(
            found.iter().any(|f| f.contains("(check 69)")),
            "{t}\n{found:?}"
        );
    }
    // Written as the check says (the value read in the action, the case in the guard): it runs, and the fallback with it.
    let fixed = "rule shape_the_richest \"the richest of the very rich pieces becomes a star, else each piece round\"
  scope    any
  each     P in pieces()
  do       first { make(at: argmax over E in {E in pieces() : value_of(E) > toy.huge_credits} of value_of(E), shape: star)
                     if count({E in pieces() : value_of(E) > toy.huge_credits}) > 0;
                   make(at: P, shape: round) otherwise }
  priority P2
";
    assert!(findings(fixed).is_empty(), "{:?}", findings(fixed));
    let made = calls(
        &compile(fixed).rules["shape_the_richest"]
            .fire(&Toy)
            .unwrap()
            .unwrap(),
    );
    let round = |i: i64| ("make".to_string(), vec![piece(i), shape(0)]);
    assert_eq!(made, vec![round(1), round(2), round(3)]);
    // Not refused: a fallback that reads the definition; a definition the `when` reads (the `when` decides there); one
    // with a value in every case; items with no fallback.
    let reads_it = DEAD_FALLBACK.replace(
        "make(at: P, shape: round) otherwise",
        "make(at: R, shape: round) otherwise",
    );
    let by_when = DEAD_FALLBACK.replace("  do ", "  when     value_of(R) > toy.bar_credits\n  do ");
    let every_case = DEAD_FALLBACK.replace(
        "R = argmax over E in {E in pieces() : value_of(E) > toy.huge_credits} of value_of(E)\n",
        "R = (argmax over E in {E in pieces() : value_of(E) > toy.huge_credits} of value_of(E))\n                     if value_of(P) > toy.huge_credits;\n                   P otherwise\n",
    );
    let no_fallback = DEAD_FALLBACK
        .replace("do       first {", "do       ")
        .replace(
            "make(at: P, shape: round) otherwise }",
            "make(at: P, shape: round) if value_of(P) > toy.top_credits",
        );
    for t in [&reads_it, &by_when, &every_case, &no_fallback] {
        let found = findings(t);
        assert!(
            !found.iter().any(|f| f.contains("(check 69)")),
            "{t}\n{found:?}"
        );
    }
}

// ------------------------------------------------------------------ a parameter of an enum's type

/// The tests' numbers with the enum parameters as `enum_params` gives them from their names.
fn enum_data(main: &str, low: &str, high: &str) -> BTreeMap<String, f64> {
    let written: BTreeMap<String, String> = [
        ("toy.main_shape", main),
        ("toy.low.lead_shape", low),
        ("toy.high.lead_shape", high),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let mut p = params();
    p.extend(enum_params(&sources(""), &written).unwrap_or_else(|e| panic!("{e:?}")));
    p
}

const ENUMS: &str = "define main: shape = toy.main_shape
define lead: shape = toy.level.lead_shape
define is_main(P: piece): bool = shape_of(P) = toy.main_shape

rule make_main \"each piece not of the main shape is made one\"
  scope    any
  each     P in pieces() : shape_of(P) != toy.main_shape
  do       make(at: P, shape: toy.main_shape)
  priority P2
";

#[test]
fn an_enum_parameter_is_a_value_of_its_enum() {
    // The names become their places in the enum's declaration order (star 0, round 1, square 2).
    let data = enum_data("square", "star", "round");
    assert_eq!(data["toy.main_shape"], 2.0);
    assert_eq!(data["toy.low.lead_shape"], 0.0);
    assert!(
        findings_with(ENUMS, &data).is_empty(),
        "{:?}",
        findings_with(ENUMS, &data)
    );
    let p = compile_with(ENUMS, &data);
    // Compiled, the value every read of `square` gives.
    assert_eq!(p.defines["main"].call(&Toy, &[]), Ok(shape(1)));
    assert_eq!(
        p.defines["lead"].call(&Toy, &[]),
        Ok(shape(0)),
        "the level `high`: round"
    );
    assert_eq!(
        p.defines["is_main"].call(&Toy, &[piece(2)]),
        Ok(Val::Bool(true))
    );
    let made = calls(&p.rules["make_main"].fire(&Toy).unwrap().unwrap());
    assert_eq!(
        made,
        vec![
            ("make".to_string(), vec![piece(1), shape(1)]),
            ("make".to_string(), vec![piece(3), shape(1)]),
        ]
    );
    // Another value is data, not a text edit.
    let p = compile_with(ENUMS, &enum_data("star", "star", "star"));
    assert_eq!(p.defines["main"].call(&Toy, &[]), Ok(shape(2)));
}

/// An enum value's number is its place in declaration order, so renaming a value (`zzzz_amber` to `amber`) keeps every
/// value's number.
#[test]
fn renaming_an_enum_value_keeps_every_values_number() {
    let text =
        |a: &str| format!("binding toy {{\n  enum        hue {{ {a}, blue, zz_cyan }};\n}}\n");
    let before = compile(&text("zzzz_amber"));
    let after = compile(&text("amber"));
    assert_eq!(before.enums.len(), after.enums.len());
    for (b, a) in before.enums.iter().zip(&after.enums) {
        assert_eq!(
            b.replace("zzzz_amber", "amber"),
            *a,
            "{:?} {:?}",
            before.enums,
            after.enums
        );
    }
    // the toy binding's enums first, as declared, then the text's
    assert_eq!(
        &after.enums[..5],
        &["star", "round", "square", "calm", "wild"]
    );
    assert_eq!(&after.enums[5..], &["amber", "blue", "zz_cyan"]);
}

#[test]
fn an_enum_parameter_is_checked_as_its_enum() {
    let data = enum_data("square", "star", "round");
    for text in [
        "define odd(P: piece): bool = mood_of(P) = toy.main_shape\n",
        "define odd: bool = toy.main_shape > toy.bar_credits\n",
        "define odd: credits = toy.main_shape + toy.bar_credits\n",
    ] {
        let msgs = findings_with(text, &data);
        assert!(
            msgs.iter().any(|m| m.contains(": error ")),
            "{text}: {msgs:?}"
        );
    }
    // A value that is no place in the enum, in any data set or level.
    for (k, v) in [
        ("toy.main_shape", 3.0),
        ("toy.main_shape", 1.5),
        ("toy.low.lead_shape", -1.0),
    ] {
        let mut bad = data.clone();
        bad.insert(k.to_string(), v);
        let msgs = findings_with(ENUMS, &bad);
        assert!(
            msgs.iter()
                .any(|m| m.contains("(check 12)") && m.contains(k)),
            "{k} = {v}: {msgs:?}"
        );
    }
    // The helper names the key, the name and the values.
    let written: BTreeMap<String, String> = [
        ("toy.main_shape".to_string(), "oval".to_string()),
        ("toy.bar_credits".to_string(), "square".to_string()),
    ]
    .into();
    let errors = enum_params(&sources(""), &written).unwrap_err();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("toy.main_shape")
        && e.contains("`oval`")
        && e.contains("star, round, square")));
    assert!(errors
        .iter()
        .any(|e| e.contains("toy.bar_credits") && e.contains("no enum's type")));
}
