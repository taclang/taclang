//! What a value with no value (`none`) means where a text orders, counts or negates; how a query's labelled arguments
//! reach the host; the checker's names, kinds and time units; the loop set's checks; draws; the order of `where` and
//! `when`; an instance's key; a trend's step. Toy texts with their own numbers.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::compile::{DrawState, Effect, Host, HostTable, QueryState, Val, ENUM_KIND, MILLI};
use super::tests_util::{files, not_asked, numbers, steps_50};
use super::*;

const PIECE: u16 = 0;
const SPOT: u16 = 2;

const Q_PIECES: u16 = 0;
const Q_KIDS: u16 = 1;
const Q_VALUE: u16 = 2;
const Q_FLAG: u16 = 3;
const Q_COLOUR: u16 = 4;
const Q_SHAPE: u16 = 5;
const Q_NEAR: u16 = 6;
const Q_CHIEF: u16 = 7;
const Q_WHERE: u16 = 8;

/// Pieces with a value that may be unknown, two enums, a query with two labelled arguments, times in seconds, minutes
/// and thinks. One step is 50 ms.
const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information perfect;
  unit        cells: distance, credits: value;
  enum        colour { red, green };
  enum        shape { round, square };
  kind        piece: asset { worth: credits; };
  kind        spot: position;
  command     tag(unit: piece), tune(unit: piece, by: 1);
  event       ping(piece, at: spot);
  query       pieces(): set(piece) \"our pieces, in id order\",
              kids(piece): set(piece) \"a piece's children (none: not known)\",
              value_of(piece): credits \"a piece's value (none: not known)\",
              flag(piece): bool \"a piece's flag (none: not known)\",
              colour_of(piece): colour \"a piece's colour\",
              shape_of(piece): shape \"a piece's shape\",
              near(piece, lo: cells, hi: cells): bool \"another piece between lo and hi cells away\",
              chief(): piece \"our chief (none: we have none)\",
              where_is(piece): spot \"where a piece stands\";
  fact        seen_at(spot);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_min: number min;
  param       toy.*_thinks: number thinks;
  param       toy.*_cells: number cells;
  param       toy.*_credits: number credits;
}
";

static TABLE: HostTable = HostTable {
    queries: &[
        ("pieces", Q_PIECES),
        ("kids", Q_KIDS),
        ("value_of", Q_VALUE),
        ("flag", Q_FLAG),
        ("colour_of", Q_COLOUR),
        ("shape_of", Q_SHAPE),
        ("near", Q_NEAR),
        ("chief", Q_CHIEF),
        ("where_is", Q_WHERE),
    ],
    fields: &[],
    facts: &[("seen_at", 0)],
    actions: &[("tag", 0), ("tune", 1)],
    kinds: &["piece", "player", "spot"],
    events: &[("ping", &["piece"], Some("spot"))],
    precision: steps_50,
    literal: steps_50,
};

/// The toy host: pieces by id with their values (`None`: not known), an optional chief, the seed of its draws, a log
/// of every query call, and the query state where a test gives one.
#[derive(Default)]
struct Toy {
    now: i64,
    seed: Option<u64>,
    values: BTreeMap<i64, Option<i64>>,
    chief: Option<i64>,
    calls: RefCell<Vec<(u16, Vec<Val>)>>,
    qs: Option<QueryState>,
    draws: Option<DrawState>,
}

impl Toy {
    /// Pieces 1, 2, 3 worth 4, unknown and 11 credits.
    fn three() -> Toy {
        Toy {
            now: 5,
            values: [(1, Some(4 * MILLI)), (2, None), (3, Some(11 * MILLI))]
                .into_iter()
                .collect(),
            ..Default::default()
        }
    }

    /// The arguments of every call of query `id` so far.
    fn calls_of(&self, id: u16) -> Vec<Vec<Val>> {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.0 == id)
            .map(|c| c.1.clone())
            .collect()
    }
}

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        self.calls.borrow_mut().push((id, args.to_vec()));
        let piece = match args.first() {
            Some(Val::Ent(PIECE, i)) => Some(*i),
            _ => None,
        };
        Ok(match id {
            Q_PIECES => Val::Set(Arc::new(
                self.values.keys().map(|&i| Val::Ent(PIECE, i)).collect(),
            )),
            Q_KIDS | Q_FLAG => Val::None,
            Q_VALUE => match piece {
                Some(i) => self
                    .values
                    .get(&i)
                    .copied()
                    .flatten()
                    .map_or(Val::None, Val::Num),
                None => return Err(format!("value_of of {args:?}")),
            },
            // Enum values are numbered as declared: red 0, green 1, round 2, square 3.
            Q_COLOUR => Val::Ent(ENUM_KIND, 1),
            Q_SHAPE => Val::Ent(ENUM_KIND, 2),
            Q_NEAR => Val::Bool(true),
            Q_CHIEF => self.chief.map_or(Val::None, |i| Val::Ent(PIECE, i)),
            Q_WHERE => match piece {
                Some(i) => Val::Ent(SPOT, i),
                None => return Err(format!("where_is of {args:?}, no piece")),
            },
            _ => return Err(format!("no query {id}")),
        })
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        Err(format!("no field {id} of {obj:?}"))
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        self.now
    }
    fn seed(&self) -> Option<u64> {
        self.seed
    }
    fn queries(&self) -> Option<&QueryState> {
        self.qs.as_ref()
    }
    fn draws(&self) -> Option<&DrawState> {
        self.draws.as_ref()
    }
}

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.bar_credits", 7.0),
        ("toy.far_cells", 9.0),
        ("toy.near_cells", 2.0),
        ("toy.wait_thinks", 3.0),
        ("toy.wait_s", 3.0),
        ("toy.plan_min", 1.0),
        ("toy.think_s", 30.0),
        ("toy.many", 5.0),
        ("toy.span", 1_000_000.0),
    ])
}

fn sources(text: &str) -> Vec<Source> {
    files(&[("toy.tacl", BINDING), ("text.tacl", text)])
}

fn compile(text: &str) -> Program {
    Program::compile(&sources(text), &params(), &TABLE, 1)
        .unwrap_or_else(|e| panic!("the texts do not compile:\n{}", e.join("\n")))
}

/// The checker's findings, one line each.
fn findings(text: &str) -> Vec<String> {
    let sets = [("the data".to_string(), params())];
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

fn errors_in(msgs: &[String]) -> Vec<&String> {
    msgs.iter().filter(|m| m.contains(": error ")).collect()
}

fn piece(i: i64) -> Val {
    Val::Ent(PIECE, i)
}

/// The `unit` argument of every call among the effects.
fn units(effects: &[Effect]) -> Vec<Val> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Call { args, .. } => args
                .iter()
                .find(|a| a.0.as_deref() == Some("unit"))
                .map(|a| a.1.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------------ none where a text orders, counts or negates

const ORDERS: &str = "rule pick_best \"the most valuable piece is tagged\"
  scope    any
  do       tag(unit: argmax over P in pieces() of value_of(P))
  priority P2

rule pick_worst \"the least valuable piece is tagged\"
  scope    any
  do       tag(unit: argmin over P in pieces() of value_of(P))
  priority P2

define lo(P: piece): credits = min(value_of(P), toy.bar_credits)
define hi(P: piece): credits = max(value_of(P), toy.bar_credits)
define lo_none(P: piece): credits = min(value_of(P), value_of(P))
define top: credits = max over P in pieces() of value_of(P)
define bottom: credits = min over P in pieces() of value_of(P)
define best: piece = argmax over P in pieces() of value_of(P)
define worst: piece = argmin over P in pieces() of value_of(P)
";

#[test]
fn an_element_with_no_value_never_wins_a_maximum_or_a_minimum() {
    let p = compile(ORDERS);
    let h = Toy::three();
    let best = units(&p.rules["pick_best"].fire(&h).unwrap().unwrap());
    let worst = units(&p.rules["pick_worst"].fire(&h).unwrap().unwrap());
    assert_eq!(best, vec![piece(3)], "argmax over 4, none, 11");
    assert_eq!(worst, vec![piece(1)], "argmin over 4, none, 11");
    let call = |n: &str, args: &[Val]| p.defines[n].call(&h, args);
    assert_eq!(call("lo", &[piece(2)]), Ok(Val::Num(7 * MILLI)));
    assert_eq!(call("hi", &[piece(2)]), Ok(Val::Num(7 * MILLI)));
    assert_eq!(call("hi", &[piece(3)]), Ok(Val::Num(11 * MILLI)));
    assert_eq!(call("lo_none", &[piece(2)]), Ok(Val::None), "all none");
    assert_eq!(call("top", &[]), Ok(Val::Num(11 * MILLI)));
    assert_eq!(call("bottom", &[]), Ok(Val::Num(4 * MILLI)));
    assert_eq!(call("best", &[]), Ok(piece(3)));
    // Every key none: no element wins.
    let unknown = Toy {
        values: [(1, None), (2, None)].into_iter().collect(),
        ..Toy::three()
    };
    for n in ["top", "bottom", "best", "worst"] {
        assert_eq!(p.defines[n].call(&unknown, &[]), Ok(Val::None), "{n}");
    }
}

const NO_SET: &str =
    "define some_kid(P: piece): bool = some K in kids(P) : value_of(K) >= toy.bar_credits
define all_kids(P: piece): bool = all K in kids(P) : value_of(K) >= toy.bar_credits
define n_over(P: piece): 1 = count over K in kids(P)
define n_call(P: piece): 1 = count(kids(P))
define rich_kids(P: piece): set(piece) = {K in kids(P) : value_of(K) >= toy.bar_credits}
define is_kid(P: piece): bool = P in kids(P)
";

#[test]
fn a_set_with_no_value_is_the_empty_set_everywhere() {
    let p = compile(NO_SET);
    let h = Toy::three();
    let call = |n: &str| p.defines[n].call(&h, &[piece(1)]);
    assert_eq!(call("n_over"), Ok(Val::Num(0)));
    assert_eq!(call("rich_kids"), Ok(Val::Set(Arc::new(Vec::new()))));
    assert_eq!(call("is_kid"), Ok(Val::Bool(false)));
    assert_eq!(call("some_kid"), Ok(Val::Bool(false)));
    assert_eq!(call("all_kids"), Ok(Val::Bool(true)));
    assert_eq!(call("n_call"), Ok(Val::Num(0)));
}

const LOGIC: &str = "define neither(P: piece): bool = not flag(P)
define both(P: piece): bool = flag(P) and flag(P)
define either(P: piece): bool = flag(P) or flag(P)

rule tag_unflagged \"a piece whose flag is not known is not tagged by `not`\"
  scope    any
  when     not flag(chief())
  do       tag(unit: P) for P in pieces()
  priority P2
";

#[test]
fn a_condition_with_no_value_is_false_for_not_too() {
    let p = compile(LOGIC);
    let h = Toy::three();
    let call = |n: &str| p.defines[n].call(&h, &[piece(1)]);
    assert_eq!(
        call("neither"),
        Ok(Val::None),
        "not of none: none, no fault"
    );
    assert_eq!(call("both"), Ok(Val::Bool(false)));
    assert_eq!(call("either"), Ok(Val::Bool(false)));
    assert_eq!(
        p.rules["tag_unflagged"].fire(&h),
        Ok(None),
        "`when` reads none as false"
    );
}

// ------------------------------------------------------------------ a query's labelled arguments

const LABELS: &str = "define only_hi(P: piece): bool = near(P, hi: toy.far_cells)
define only_lo(P: piece): bool = near(P, lo: toy.far_cells)
define swapped(P: piece): bool = near(P, hi: toy.far_cells, lo: toy.near_cells)
define in_order(P: piece): bool = near(P, lo: toy.near_cells, hi: toy.far_cells)
define by_place(P: piece): bool = near(P, toy.near_cells, toy.far_cells)
define bare(P: piece): bool = near(P)
";

#[test]
fn a_querys_labelled_arguments_reach_the_host_in_the_signatures_places() {
    let p = compile(LABELS);
    let args = |name: &str| {
        let h = Toy::three();
        p.defines[name].call(&h, &[piece(1)]).unwrap();
        h.calls_of(Q_NEAR).remove(0)
    };
    let (two, nine) = (Val::Num(2 * MILLI), Val::Num(9 * MILLI));
    assert_eq!(args("only_hi"), vec![piece(1), Val::None, nine.clone()]);
    assert_eq!(
        args("only_lo"),
        vec![piece(1), nine.clone()],
        "nothing after the last given"
    );
    assert_eq!(args("swapped"), vec![piece(1), two.clone(), nine.clone()]);
    assert_eq!(args("in_order"), vec![piece(1), two.clone(), nine.clone()]);
    assert_eq!(args("by_place"), vec![piece(1), two, nine]);
    assert_eq!(args("bare"), vec![piece(1)]);
}

// ------------------------------------------------------------------ the checker: kinds compared, names looked up

#[test]
fn two_enums_or_two_unrelated_kinds_do_not_compare() {
    for text in [
        "define odd(P: piece): bool = colour_of(P) = square\n",
        "define odd(P: piece): bool = colour_of(P) != square\n",
        "define odd(P: piece): bool = P = where_is(P)\n",
        "define odd(P: piece): bool = colour_of(P) in {round, square}\n",
    ] {
        let msgs = findings(text);
        assert!(!errors_in(&msgs).is_empty(), "{text}: {msgs:?}");
    }
    // One fits the other, or a wildcard: no finding.
    for text in [
        "define same(P: piece): bool = colour_of(P) = red\n",
        "define same(P: piece): bool = colour_of(P) in {red, green}\n",
        "define same(P: piece): bool = P = chief()\n",
        "define same(P: piece): bool = P in pieces()\n",
        "define same(P: piece): bool = shape_of(P) != none\n",
    ] {
        let msgs = findings(text);
        assert!(msgs.is_empty(), "{text}: {msgs:?}");
    }
}

#[test]
fn a_bindings_own_name_goes_before_a_core_word() {
    // `round` is a core query word and a value of the binding's `enum shape`: the binding's value is meant.
    let msgs = findings("define is_round(P: piece): bool = shape_of(P) = round\n");
    assert!(msgs.is_empty(), "{msgs:?}");
    let p = compile("define is_round(P: piece): bool = shape_of(P) = round\n");
    assert_eq!(
        p.defines["is_round"].call(&Toy::three(), &[piece(1)]),
        Ok(Val::Bool(true)),
        "the shape query answers `round`"
    );
    // A core word the binding does not declare is the core's (unchecked).
    let msgs = findings("define v: credits = net\n");
    assert!(
        msgs.iter().any(|m| m.contains("`net` has no signature")),
        "{msgs:?}"
    );
}

// ------------------------------------------------------------------ thinks and turns

const THINKS: &str = "reaction note_thinks
  on       ping(P) at S
  do       mark seen_at(S) for toy.wait_s
  within   toy.wait_thinks
  priority P2

reaction note_soon
  on       ping(P) at S
  do       mark seen_at(S) for toy.wait_s
  within   1 thinks
  priority P2
";

#[test]
fn thinks_count_thinks_and_are_no_time() {
    // Where the language counts thinks (`within`), a count of thinks; a time there still checks.
    let msgs = findings(THINKS);
    assert!(msgs.is_empty(), "{msgs:?}");
    let msgs = findings(&THINKS.replace("within   1 thinks", "within   toy.wait_s"));
    assert!(msgs.is_empty(), "{msgs:?}");
    // Thinks are not seconds: not a mark's duration, not compared with a time.
    for text in [
        THINKS.replace(
            "for toy.wait_s\n  within   toy.wait_thinks",
            "for toy.wait_thinks\n  within   1 thinks",
        ),
        "define mixed: bool = toy.wait_thinks < toy.wait_s\n".to_string(),
    ] {
        let msgs = findings(&text);
        assert!(!errors_in(&msgs).is_empty(), "{text}: {msgs:?}");
    }
}

#[test]
fn turns_are_an_error_in_a_binding_with_steps() {
    let msgs = findings("define late: bool = toy.wait_s > 1 turns\n");
    assert!(
        msgs.iter()
            .any(|m| m.contains("`turns` is the step of a binding with `time turns`")),
        "{msgs:?}"
    );
}

// ------------------------------------------------------------------ the loop set: cycles in one unit, spawn cycles

fn loops(root_cycle: &str, child_cycle: &str, extra: &str) -> String {
    format!(
        "strategy root_loop \"the root\"
  scope    any
  cycle    {root_cycle}
  goals
    grow: any
  weights  {{}}
  orient   {{}}
  decide   {{}}
  act      {{}}
  assess   {{}}
  spawn    campaign child for self

campaign child \"the root's one campaign\"
  scope    any
  cycle    {child_cycle}
  serves   grow
  orient   {{}}
  decide   {{}}
  act      {{}}
  assess   {{}}
{extra}"
    )
}

#[test]
fn a_child_is_compared_with_its_caller_in_one_time_unit() {
    let faster = findings(&loops("toy.plan_min", "toy.think_s", ""));
    assert!(
        !faster.iter().any(|m| m.contains("check 15")),
        "30 s under 1 min: {faster:?}"
    );
    let slower = findings(&loops("toy.think_s", "toy.plan_min", ""));
    assert!(
        slower
            .iter()
            .any(|m| m.contains("check 15") && m.contains("cycle 60 s") && m.contains("(30 s)")),
        "1 min under 30 s: {slower:?}"
    );
}

#[test]
fn a_spawn_cycle_is_an_error() {
    let msgs = findings(&loops(
        "toy.think_s",
        "toy.think_s",
        "  spawn    tactic grandchild for self

tactic grandchild \"spawns its parent again\"
  scope    any
  cycle    toy.think_s
  serves   grow
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    campaign child for self
",
    ));
    let cycles: Vec<&String> = msgs
        .iter()
        .filter(|m| m.contains("a spawn cycle"))
        .collect();
    assert_eq!(cycles.len(), 2, "both spawns on the cycle: {msgs:?}");
    assert!(cycles.iter().all(|m| m.contains(": error ")), "{cycles:?}");
    assert!(
        msgs.iter()
            .any(|m| m.contains("child -> grandchild -> child")),
        "{msgs:?}"
    );
    // A loop that spawns itself (the check reads every spawn line).
    let msgs = findings(&loops(
        "toy.think_s",
        "toy.think_s",
        "  spawn    campaign child for self\n",
    ));
    assert!(
        msgs.iter().any(|m| m.contains("child -> child")),
        "{msgs:?}"
    );
}

// ------------------------------------------------------------------ draws: their state and their sites

const DRAW: &str = "rule roll \"each piece is tuned by a drawn amount\"
  scope    any
  do       tune(unit: P, by: draw uniform(0, toy.span)) for P in pieces()
  priority P2
";

/// The `by` argument of each `tune` call, in order.
fn tuned(effects: &[Effect]) -> Vec<Val> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Call { name, args, .. } if name == "tune" => args
                .iter()
                .find(|a| a.0.as_deref() == Some("by"))
                .map(|a| a.1.clone()),
            _ => None,
        })
        .collect()
}

fn seeded(seed: u64, draws: bool) -> Toy {
    Toy {
        now: 5,
        seed: Some(seed),
        values: [(1, Some(MILLI)), (2, Some(MILLI))].into_iter().collect(),
        draws: draws.then(DrawState::default),
        ..Default::default()
    }
}

fn roll(p: &Program, h: &Toy) -> Vec<Val> {
    tuned(&p.rules["roll"].fire(h).unwrap().unwrap())
}

#[test]
fn a_think_evaluated_again_draws_the_same() {
    // A host with no draw state: each evaluation counts on its own.
    let p = compile(DRAW);
    let h = seeded(7, false);
    let first = roll(&p, &h);
    assert_ne!(
        first[0], first[1],
        "two reads of one site in one evaluation"
    );
    assert_eq!(roll(&p, &h), first, "the same think again");
    assert_eq!(roll(&compile(DRAW), &h), first, "a fresh program");
    // A host with a draw state: one think's evaluations continue its counts; a reset or a new think starts again.
    let h = seeded(7, true);
    let d = h.draws.as_ref().unwrap();
    d.begin(5);
    assert_eq!(roll(&p, &h), first, "the think's first evaluation");
    let second = roll(&p, &h);
    assert_ne!(
        second, first,
        "a second evaluation in the same think draws anew"
    );
    d.begin(5);
    let third = roll(&p, &h);
    assert!(
        third != first && third != second,
        "the same tick keeps the counts"
    );
    d.reset();
    assert_eq!(
        roll(&p, &h),
        first,
        "reset: the think evaluated again draws the same"
    );
    let later = Toy {
        now: 6,
        ..seeded(7, true)
    };
    assert_ne!(roll(&p, &later), first, "another time draws anew");
}

#[test]
fn players_sharing_a_program_do_not_change_each_others_draws() {
    for draws in [false, true] {
        let alone = roll(&compile(DRAW), &seeded(7, draws));
        let shared = compile(DRAW);
        roll(&shared, &seeded(9, draws));
        assert_eq!(
            roll(&shared, &seeded(7, draws)),
            alone,
            "with a draw state: {draws}"
        );
        assert_ne!(
            roll(&shared, &seeded(9, draws)),
            alone,
            "another seed draws otherwise"
        );
    }
}

#[test]
fn a_draws_site_is_its_form_its_place_and_its_parts_not_its_line() {
    let h = seeded(7, false);
    let plain = roll(&compile(DRAW), &h);
    let moved = format!("-- a note on the rule below\n\n{DRAW}");
    assert_eq!(
        roll(&compile(&moved), &h),
        plain,
        "a comment and a blank line above"
    );
    // The same text in another form draws apart.
    let twin = format!("{DRAW}\n{}", DRAW.replace("rule roll", "rule roll_twin"));
    let p = compile(&twin);
    let a = roll(&p, &h);
    let b = tuned(&p.rules["roll_twin"].fire(&h).unwrap().unwrap());
    assert_eq!(a, plain);
    assert_ne!(a, b, "two forms, one text");
    // A draw in a define is one draw wherever the define is read (per piece: `once per P`).
    let def = "define share(P: piece): 1 = draw uniform(0, toy.span) once per P

rule roll \"tuned by the piece's share\"
  scope    any
  do       tune(unit: P, by: share(P)) for P in pieces()
  priority P2

rule roll_again \"tuned by the same share\"
  scope    any
  do       tune(unit: P, by: share(P)) for P in pieces()
  priority P2
";
    let p = compile(def);
    assert_eq!(
        roll(&p, &h),
        tuned(&p.rules["roll_again"].fire(&h).unwrap().unwrap())
    );
}

// ------------------------------------------------------------------ `where` and `when`

const WHERE: &str = "rule go_home \"with many pieces, the chief is tagged\"
  scope    any
  where    H = where_is(chief())
  when     count(pieces()) > toy.many
  do       tag(unit: chief())
  priority P2

rule chief_rich \"a chief worth more than the bar is tagged\"
  scope    any
  where    V = value_of(chief()); W = V
  when     W > toy.bar_credits
  do       tag(unit: chief())
  priority P2

rule chief_known \"a known chief's place is noted\"
  scope    any
  where    C = chief(); H = where_is(C)
  when     count(pieces()) > 0
  do       tag(unit: C)
  priority P2

goal visit \"with many pieces, each piece is tagged where the chief stands\"
  scope    any
  each     P in pieces()
  where    H = where_is(chief())
  when     count(pieces()) > toy.many
  score    0
  wants    none
  do       tag(unit: P)
  priority P2
";

#[test]
fn a_where_the_when_does_not_read_is_not_evaluated_where_the_when_fails() {
    let p = compile(WHERE);
    let h = Toy::three();
    // No chief, three pieces: the `when` fails, so `where_is(chief())` (a fault with no chief) is never asked.
    assert_eq!(p.rules["go_home"].fire(&h), Ok(None));
    assert_eq!(p.goals["visit"].instances(&h), Ok(Vec::new()));
    // A definition the `when` reads (here through another) is evaluated first, and its fault is the rule's.
    assert!(p.rules["chief_rich"].fire(&h).is_err());
    // The `when` holds: the other definitions are evaluated after it; one with no value drops the instance (no chief).
    assert_eq!(p.rules["chief_known"].fire(&h), Ok(None));
    let with_chief = Toy {
        chief: Some(3),
        ..Toy::three()
    };
    assert_eq!(
        units(&p.rules["chief_known"].fire(&with_chief).unwrap().unwrap()),
        vec![piece(3)]
    );
    assert_eq!(
        units(&p.rules["chief_rich"].fire(&with_chief).unwrap().unwrap()),
        vec![piece(3)],
        "worth 11, above 7"
    );
}

// ------------------------------------------------------------------ an instance's key

const KEYS: &str = "goal gated \"one instance per piece, behind a gate\"
  scope    any
  each     E in {self} : count(pieces()) > 0 for P in pieces()
  score    0
  wants    none
  do       tag(unit: P)
  priority P2

goal single \"one instance per piece\"
  scope    any
  each     P in pieces()
  score    0
  wants    none
  do       tag(unit: P)
  priority P2
";

#[test]
fn two_binders_give_every_instance_a_key_of_its_own() {
    let p = compile(KEYS);
    let h = Toy::three();
    let gated = p.goals["gated"].instances(&h).unwrap();
    let me = Val::Ent(1, -1);
    let keys: Vec<Val> = gated.iter().map(|i| i.key.clone()).collect();
    assert_eq!(
        keys,
        (1..=3)
            .map(|i| Val::Tuple(vec![me.clone(), piece(i)]))
            .collect::<Vec<_>>()
    );
    assert!(gated.iter().all(|i| *i.first_each() == me));
    // One binder: the key is its value.
    let single = p.goals["single"].instances(&h).unwrap();
    let keys: Vec<&Val> = single.iter().map(|i| &i.key).collect();
    assert_eq!(keys, vec![&piece(1), &piece(2), &piece(3)]);
    assert!(single.iter().all(|i| *i.first_each() == i.key));
}

// ------------------------------------------------------------------ a turn-based binding

const TURNS: &str = "binding turny {
  time        turns;
  information perfect;
  unit        credits: value;
  query       army(player): credits \"our army's value\";
  situation   whole { sides self, opponent; anchor player; }
  metric      force(whole, self) by native army;
  param       turny.*;
  param       turny.*_turns: number turns;
}

define late: bool = turny.wait_turns > 1 turns
";

static TURN_TABLE: HostTable = HostTable {
    queries: &[("army", 0)],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["player"],
    events: &[],
    precision: steps_50,
    literal: steps_50,
};

#[test]
fn a_turn_based_binding_has_a_trend_per_turn_and_its_turns() {
    let src = [Source {
        path: "turny.tacl".into(),
        text: TURNS.into(),
        first_line: 1,
    }];
    let params: BTreeMap<String, f64> = [("turny.wait_turns".to_string(), 3.0)].into();
    let p = Program::compile(&src, &params, &TURN_TABLE, 1)
        .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    assert_eq!(
        p.situations.as_ref().expect("the plan").step_ms,
        1000,
        "a step counts as one unit: a trend per turn"
    );
    // With steps of 50 ms the step is the binding's.
    assert_eq!(compile("").situations.map(|s| s.step_ms), None);
    let b = binding::Binding::from_forms(
        parse_all(&sources(""))
            .iter()
            .filter_map(|p| p.form.as_ref().ok()),
    );
    assert_eq!(b.trend_step_ms(), 50);
}

// ------------------------------------------------------------------ the legacy evaluation (`compile::LegacyEval`)

#[test]
fn the_legacy_evaluation_decides_as_before_the_five_fixes() {
    // With `taclang.legacy_eval = 1` none takes part in a maximum (it compares above every value), `not` of none and
    // `count` of no set fault, and labelled arguments reach the host as written.
    let mut ps = params();
    ps.insert(compile::LEGACY_EVAL_PARAM.into(), 1.0);
    let legacy = |text: &str| {
        Program::compile(&sources(text), &ps, &TABLE, 1)
            .unwrap_or_else(|e| panic!("the texts do not compile:\n{}", e.join("\n")))
    };
    let h = Toy::three();
    let p = legacy(ORDERS);
    assert_eq!(
        p.defines["best"].call(&h, &[]),
        Ok(piece(2)),
        "argmax picks the unknown"
    );
    assert_eq!(
        p.defines["top"].call(&h, &[]),
        Ok(Val::None),
        "max gives none"
    );
    assert_eq!(p.defines["worst"].call(&h, &[]), Ok(piece(1)));
    let p = legacy(LOGIC);
    assert!(
        p.defines["neither"].call(&h, &[piece(1)]).is_err(),
        "not of none faults"
    );
    let p = legacy(NO_SET);
    assert!(
        p.defines["n_call"].call(&h, &[piece(1)]).is_err(),
        "count of no set faults"
    );
    assert!(
        p.defines["some_kid"].call(&h, &[piece(1)]).is_err(),
        "a quantifier over no set faults"
    );
    let p = legacy(LABELS);
    let h = Toy::three();
    p.defines["only_hi"].call(&h, &[piece(1)]).unwrap();
    assert_eq!(
        h.calls_of(Q_NEAR).remove(0),
        vec![piece(1), Val::Num(9 * MILLI)],
        "as written"
    );
    // Without the parameter an element whose key is none is never chosen.
    assert_eq!(compile(ORDERS).defines["best"].call(&h, &[]), Ok(piece(3)));
}
