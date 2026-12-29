//! Resources must be spent (`spend.rs`, checks 70 and 71): a binding's spendable resources with their kinds and worth,
//! the root's spend policies (a stock threshold, any trigger, the reserve), the mandatory answer to `unspent(R)`, the
//! runtime (raised after the duration, again each duration, the reserve), the finite case (missiles a flight group still
//! carries when it loses an aircraft), and programs over a binding without resources, or without a root, untouched. Toy
//! texts with their own parameters.

use std::cell::Cell;
use std::collections::BTreeMap;

use super::check::Sev;
use super::compile::{HostTable, Val, MILLI};
use super::spend::Floats;
use super::tests_util::{self, milli, not_asked, numbers, source};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  unit        gold: value, wood;
  resource    gold: renewable stock gold_stock worth 1 \"gold in store\",
              wood: depletable stock wood_stock worth 0.5;
  command     buy(amount: gold);
  query       gold_stock(player): gold \"gold in store\",
              wood_stock(player): wood \"wood in store\",
              saving(player): bool \"a large purchase is due\";
  fact        rich(player);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_gold: number gold;
  param       toy.*_wood: number wood;
}
";

/// The same binding without its resources.
const PLAIN: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  unit        gold: value, wood;
  command     buy(amount: gold);
  query       gold_stock(player): gold, wood_stock(player): wood, saving(player): bool;
  fact        rich(player);
  param       toy.*;
  param       toy.*_s: number s;
  param       toy.*_gold: number gold;
  param       toy.*_wood: number wood;
}
";

const ROOT: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.root_s
  goals
    grow: any
  weights  {}
  spend    gold above toy.float_gold for toy.float_s unless saving(self)
  spend    wood above toy.float_wood for toy.float_s
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    campaign eco for self

campaign eco \"the economy\"
  scope    any
  cycle    toy.root_s
  serves   grow
  runs     rest
  orient   {}
  decide   {}
  act      {}
  assess   {}
";

const RULE: &str = "rule spend_gold \"buy while the gold is unspent\"
  scope    any
  when     unspent(gold)
  do       buy(amount: toy.buy_gold)
  priority P2
";

const REACTION: &str = "reaction note_unspent
  on       unspent(R)
  do       mark rich(self) for toy.float_s
  priority P2
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.root_s", 1.0),
        ("toy.float_s", 3.0),
        ("toy.float_gold", 100.0),
        ("toy.float_wood", 50.0),
        ("toy.buy_gold", 10.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[("gold_stock", 0), ("wood_stock", 1), ("saving", 2)],
    fields: &[],
    facts: &[("unspent", 0), ("rich", 1)],
    actions: &[("buy", 0)],
    kinds: &["player"],
    events: &[("unspent", &["resource"], None)],
    precision: milli,
    literal: milli,
};

fn sources(binding: &str, texts: &[&str]) -> Vec<Source> {
    let mut v = vec![source("binding.tacl", binding)];
    v.extend(
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| source(format!("text{i}.tacl"), t)),
    );
    v
}

fn found_in(binding: &str, texts: &[&str], sev: Sev, table: &HostTable) -> Vec<String> {
    let sets = [("the toy data".to_string(), params())];
    check_sources(
        &sources(binding, texts),
        &CheckEnv {
            params: &sets,
            host: table,
            acting_max: 2,
        },
    )
    .iter()
    .flat_map(|v| {
        v.diags.iter().filter(|d| d.sev == sev).map(|d| {
            format!(
                "{}: {}",
                d.check.map_or(String::new(), |c| format!("check {c}")),
                d.msg
            )
        })
    })
    .collect()
}

fn found(binding: &str, texts: &[&str], sev: Sev) -> Vec<String> {
    found_in(binding, texts, sev, &TABLE)
}

#[track_caller]
fn has(binding: &str, texts: &[&str], what: &str) {
    tests_util::has(&found(binding, texts, Sev::Error), what);
}

#[track_caller]
fn clean(binding: &str, texts: &[&str]) {
    tests_util::clean(&found(binding, texts, Sev::Error));
}

#[test]
fn a_root_with_a_policy_and_an_answer_for_every_resource_compiles() {
    clean(BINDING, &[ROOT, RULE, REACTION]);
    let p = Program::compile(
        &sources(BINDING, &[ROOT, RULE, REACTION]),
        &params(),
        &TABLE,
        2,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let s = p.spends();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].resource, "gold");
    assert_eq!(s[1].kind, ast::ResourceKind::Depletable);
    assert!(s[0].unless.is_some() && s[1].unless.is_none());
    assert_eq!(s[0].fact, Some(0));
    // The resources are the values of the enum `resource`.
    let gold = p
        .enums
        .iter()
        .position(|e| e == "gold")
        .expect("gold is an enum value");
    assert_eq!(s[0].value, Val::Ent(compile::ENUM_KIND, gold as i64));
    assert_eq!(p.answers["gold"], vec!["spend_gold", "note_unspent"]);
    assert_eq!(p.answers["wood"], vec!["note_unspent"]);
}

#[test]
fn a_resource_without_a_spend_policy_is_refused() {
    let root = ROOT.replace("  spend    wood above toy.float_wood for toy.float_s\n", "");
    has(
        BINDING,
        &[&root, RULE, REACTION],
        "check 70: the binding's depletable resource `wood` has no spend policy: the root `top` declares `spend wood when",
    );
    // No spend line at all: both.
    let none = root.replace(
        "  spend    gold above toy.float_gold for toy.float_s unless saving(self)\n",
        "",
    );
    has(
        BINDING,
        &[&none, RULE, REACTION],
        "renewable resource `gold` has no spend policy: the root `top` declares `spend gold above",
    );
    has(
        BINDING,
        &[&none, RULE, REACTION],
        "resource `wood` has no spend policy",
    );
}

#[test]
fn an_unspent_resource_no_form_answers_is_refused() {
    // The rule answers gold only.
    has(
        BINDING,
        &[ROOT, RULE],
        "check 71: no form answers `unspent(wood)`",
    );
    let e = found(BINDING, &[ROOT, RULE], Sev::Error);
    assert!(!e.iter().any(|m| m.contains("unspent(gold)")), "{e:?}");
    // Nothing answers: both.
    has(BINDING, &[ROOT], "no form answers `unspent(gold)`");
    has(BINDING, &[ROOT], "no form answers `unspent(wood)`");
}

#[test]
fn an_answer_counts_through_a_define_a_variable_and_a_loops_assess() {
    // A define read by a rule answers the resource it names; a variable over the resources answers all.
    let via_define = "define gold_unspent: bool = unspent(gold)

rule spend_gold \"buy while the gold is unspent\"
  scope    any
  when     gold_unspent
  do       buy(amount: toy.buy_gold)
  priority P2

rule spend_any \"buy while anything is unspent, the dearest first\"
  scope    any
  each     R in values(resource)
  when     unspent(R) and resource_worth(R) >= 1
  do       buy(amount: toy.buy_gold)
  priority P2
";
    clean(BINDING, &[ROOT, via_define]);
    // A loop's assess reading it answers too (a change of plan is an answer).
    let assess = ROOT.replace(
        "  serves   grow\n  runs     rest\n  orient   {}\n  decide   {}\n  act      {}\n  assess   {}\n",
        "  serves   grow\n  runs     rest\n  orient   {}\n  decide   {}\n  act      {}\n  assess\n    continue while not unspent(wood)\n",
    );
    clean(BINDING, &[&assess, RULE]);
    // A constraint reading it answers nothing.
    let constraint = "constraint hold_back \"no buying while gold is unspent\"
  scope    any
  refuse   buy(amount: A) where unspent(gold)
  priority P2
";
    has(
        BINDING,
        &[ROOT, constraint],
        "no form answers `unspent(gold)`",
    );
}

#[test]
fn a_wrong_spend_line_or_resource_is_refused_with_why() {
    // An unknown resource.
    let silver = ROOT.replace("spend    wood", "spend    silver");
    has(
        BINDING,
        &[&silver, RULE, REACTION],
        "check 70: `spend silver`: the binding declares no resource `silver`",
    );
    // A threshold in the other resource's unit.
    let unit = ROOT.replace("gold above toy.float_gold", "gold above toy.float_wood");
    has(
        BINDING,
        &[&unit, RULE, REACTION],
        "the threshold is wood, the stock of `gold` (`gold_stock`) is gold",
    );
    // A resource twice.
    let twice = ROOT.replace(
        "  spend    wood above toy.float_wood for toy.float_s\n",
        "  spend    wood above toy.float_wood for toy.float_s\n  spend    wood above toy.float_wood for toy.float_s\n",
    );
    has(
        BINDING,
        &[&twice, RULE, REACTION],
        "`spend wood` written twice",
    );
    // A duration that is no time; a trigger that is no condition; no trigger.
    let dur = ROOT.replace(
        "wood above toy.float_wood for toy.float_s",
        "wood above toy.float_wood for toy.float_wood",
    );
    has(BINDING, &[&dur, RULE, REACTION], "a spend's duration");
    let when = ROOT.replace("wood above toy.float_wood", "wood when toy.float_wood");
    has(BINDING, &[&when, RULE, REACTION], "a spend policy's `when`");
    let bare = ROOT.replace("wood above toy.float_wood for toy.float_s", "wood");
    let e = found(BINDING, &[&bare, RULE, REACTION], Sev::Error);
    assert!(e.iter().any(|m| m.contains("takes its trigger")), "{e:?}");
    // Only the root has spend lines.
    let campaign = ROOT.replace(
        "  serves   grow\n",
        "  serves   grow\n  spend    gold above toy.float_gold for toy.float_s\n",
    );
    has(
        BINDING,
        &[&campaign, RULE, REACTION],
        "this clause is not one of a campaign form",
    );
    // The runtime keeps the fact: no form marks it.
    let marks = "rule fake \"pretends\"
  scope    any
  do       mark unspent(gold) for toy.float_s
  priority P2
";
    has(
        BINDING,
        &[ROOT, RULE, REACTION, marks],
        "check 70: `mark unspent(...)`: the runtime keeps `unspent`",
    );
    // A stock that is no query of a player; a worth that is no plain number; an unknown kind.
    let bad = BINDING.replace(
        "wood: depletable stock wood_stock",
        "wood: depletable stock saving",
    );
    has(
        &bad,
        &[ROOT, RULE, REACTION],
        "the resource `wood`: its stock `saving` must take one player and give a quantity",
    );
    let worth = BINDING.replace("worth 0.5", "worth toy.float_wood");
    has(
        &worth,
        &[ROOT, RULE, REACTION],
        "its worth is a plain number",
    );
    let kind = BINDING.replace("wood: depletable", "wood: endless");
    let e = found(&kind, &[ROOT, RULE, REACTION], Sev::Error);
    assert!(
        e.iter().any(|m| m.contains("a resource is renewable")),
        "{e:?}"
    );
}

#[test]
fn programs_over_a_binding_without_resources_or_without_a_root_are_untouched() {
    // A binding without resources: no spend line, no answer needed (the texts read no `unspent`).
    let root = ROOT
        .replace(
            "  spend    gold above toy.float_gold for toy.float_s unless saving(self)\n",
            "",
        )
        .replace("  spend    wood above toy.float_wood for toy.float_s\n", "");
    let rule = "rule buy_some \"buy\"
  scope    any
  when     gold_stock(self) > toy.float_gold
  do       buy(amount: toy.buy_gold)
  priority P2
";
    clean(PLAIN, &[&root, rule]);
    let p = Program::compile(&sources(PLAIN, &[&root, rule]), &params(), &TABLE, 2)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(p.spends().is_empty() && p.answers.is_empty());
    // No `unspent` and no enum `resource` without resources.
    assert!(!p.enums.iter().any(|e| e == "gold"));
    // A binding with resources and texts with no root strategy: no loop runs, nothing is asked.
    clean(BINDING, &[rule]);
}

/// The toy's host: the stocks, the reserve and the losses as set.
#[derive(Default)]
struct Store {
    now: Cell<i64>,
    gold: Cell<i64>,
    wood: Cell<i64>,
    saving: Cell<bool>,
    missiles: Cell<i64>,
    lost: Cell<bool>,
    threat: Cell<bool>,
}

impl compile::Host for Store {
    fn query(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => Val::Num(self.gold.get() * MILLI),
            1 => Val::Num(self.wood.get() * MILLI),
            2 => Val::Bool(self.saving.get()),
            3 => Val::Num(self.missiles.get() * MILLI),
            4 => Val::Bool(self.lost.get()),
            _ => Val::Bool(self.threat.get()),
        })
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("no".into())
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        self.now.get()
    }
}

fn program() -> Program {
    Program::compile(
        &sources(BINDING, &[ROOT, RULE, REACTION]),
        &params(),
        &TABLE,
        2,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn unspent_is_raised_after_the_duration_and_again_each_duration() {
    let p = program();
    let h = Store::default();
    let mut floats = Floats::default();
    let mut seen = Vec::new();
    // Gold above 100 from tick 0 to tick 7; wood never above 50.
    for t in 0..10 {
        h.now.set(t);
        h.gold.set(if t <= 7 { 150 } else { 20 });
        h.wood.set(10);
        let r = floats.update(p.spends(), &h, t);
        assert_eq!(r.len(), 2);
        assert!(r[0].fault.is_none(), "{:?}", r[0].fault);
        assert!(!r[1].unspent && !r[1].raised);
        seen.push((t, r[0].over, r[0].unspent, r[0].raised, r[0].for_ticks));
    }
    assert_eq!(
        seen,
        vec![
            (0, true, false, false, 0),
            (1, true, false, false, 0),
            (2, true, false, false, 0),
            // above for the duration (3 s): unspent, the event is raised
            (3, true, true, true, 0),
            (4, true, true, false, 1),
            (5, true, true, false, 2),
            // again a duration later while it lasts
            (6, true, true, true, 3),
            (7, true, true, false, 4),
            // spent: it ends
            (8, false, false, false, 0),
            (9, false, false, false, 0),
        ]
    );
    let g = &floats.by["gold"];
    assert_eq!((g.unspent, g.episodes, g.reserved), (5, 1, 0));
    assert!(!floats.unspent("gold"));
}

#[test]
fn the_reserve_holds_the_stock_and_restarts_the_duration() {
    let p = program();
    let h = Store::default();
    let mut floats = Floats::default();
    let mut seen = Vec::new();
    // Gold above its threshold throughout; the reserve (a large purchase due) from tick 0 to tick 4.
    for t in 0..10 {
        h.now.set(t);
        h.gold.set(500);
        h.wood.set(10);
        h.saving.set(t <= 4);
        let r = floats.update(p.spends(), &h, t);
        seen.push((t, r[0].reserve, r[0].unspent, r[0].raised));
    }
    assert_eq!(
        seen,
        vec![
            (0, true, false, false),
            (1, true, false, false),
            (2, true, false, false),
            (3, true, false, false),
            (4, true, false, false),
            // the reserve ended: the duration starts at tick 5
            (5, false, false, false),
            (6, false, false, false),
            (7, false, false, false),
            (8, false, true, true),
            (9, false, true, false),
        ]
    );
    let g = &floats.by["gold"];
    // Held in reserve for ticks 0-5 (counted to the state found at each update), unspent 8-9.
    assert_eq!((g.reserved, g.unspent, g.episodes), (5, 1, 1));
}

/// The finite case: a flight group's missiles and airframes. Nothing comes back, so a stock threshold says nothing;
/// what counts is a dearer asset lost while missiles were still carried, or a carrier under threat (its missiles die
/// with it), unless missiles are held for the expected later threat.
const AIR: &str = "binding air {
  time        steps 1 s;
  information perfect;
  unit        missiles, airframes;
  resource    missile: finite stock missiles_left worth 1 \"missiles the group still carries\",
              aircraft: finite stock airframes_left worth 40 \"the group's aircraft (manned)\";
  command     fire_salvo(size: missiles);
  query       missiles_left(player): missiles,
              airframes_left(player): airframes,
              aircraft_lost(player): bool \"an aircraft of the group was lost this think\",
              carrier_threatened(player): bool \"a carrier is under threat\",
              big_threat_expected(player): bool \"the briefing expects a larger threat later\";
  param       air.*;
  param       air.*_s: number s;
  param       air.*_missiles: number missiles;
  param       air.*_airframes: number airframes;
}
";

const AIR_TEXTS: &str = "strategy sortie \"the flight group's mission\"
  scope    any
  cycle    air.think_s
  goals
    survive: any
  weights  {}
  spend    missile when missiles_left(self) > air.keep_missiles
                        and (aircraft_lost(self) or carrier_threatened(self))
             unless big_threat_expected(self)
  spend    aircraft when aircraft_lost(self) and airframes_left(self) < air.min_airframes
  orient   {}
  decide   {}
  act      {}
  assess
    abort when unspent(aircraft)

rule fire_generously \"missiles are cheap beside an aircraft: fire larger salvoes while they go unspent\"
  scope    any
  when     unspent(missile) and resource_worth(aircraft) > resource_worth(missile)
  do       fire_salvo(size: air.salvo_missiles)
  priority P1
";

fn air_params() -> BTreeMap<String, f64> {
    numbers(&[
        ("air.think_s", 1.0),
        ("air.keep_missiles", 0.0),
        ("air.min_airframes", 3.0),
        ("air.salvo_missiles", 4.0),
    ])
}

static AIR_TABLE: HostTable = HostTable {
    queries: &[
        ("missiles_left", 3),
        ("aircraft_lost", 4),
        ("carrier_threatened", 5),
        ("big_threat_expected", 2),
        ("airframes_left", 1),
    ],
    fields: &[],
    facts: &[("unspent", 0)],
    actions: &[("fire_salvo", 0)],
    kinds: &["player"],
    events: &[("unspent", &["resource"], None)],
    precision: milli,
    literal: milli,
};

#[test]
fn a_finite_resource_is_unspent_when_a_dearer_asset_is_lost_while_it_is_carried() {
    let src = vec![
        Source {
            path: "air.tacl".into(),
            text: AIR.into(),
            first_line: 1,
        },
        Source {
            path: "sortie.tacl".into(),
            text: AIR_TEXTS.into(),
            first_line: 1,
        },
    ];
    let sets = [("the air data".to_string(), air_params())];
    let errors: Vec<String> = check_sources(
        &src,
        &CheckEnv {
            params: &sets,
            host: &AIR_TABLE,
            acting_max: 2,
        },
    )
    .iter()
    .flat_map(|v| {
        v.diags
            .iter()
            .filter(|d| d.sev == Sev::Error)
            .map(|d| d.msg.clone())
    })
    .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let p =
        Program::compile(&src, &air_params(), &AIR_TABLE, 2).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(p.answers["missile"], ["fire_generously"]);
    assert_eq!(p.answers["aircraft"], ["sortie"]);
    // The worth reads: an aircraft is worth 40 missiles.
    let h = Store::default();
    assert!(p.rules["fire_generously"].fire(&h).unwrap().is_none());
    let mut floats = Floats::default();
    let mut seen = Vec::new();
    // Tick 2: an aircraft is lost with 6 missiles carried (unspent, at once: no duration); tick 4: lost again, but the
    // briefing now expects a larger threat (the reserve); tick 6: lost with no missile left.
    for t in 0..8 {
        h.now.set(t);
        h.missiles.set(if t < 6 { 6 } else { 0 });
        h.wood.set(5);
        h.lost.set(matches!(t, 2 | 4 | 6));
        h.saving.set(t == 4);
        let r = floats.update(p.spends(), &h, t);
        seen.push((t, r[0].unspent, r[0].raised, r[0].reserve));
        if r[0].unspent {
            // The rule answers: a larger salvo, since an aircraft is dearer than a missile.
            let fx = p.rules["fire_generously"].fire(&UnspentHost(&h)).unwrap();
            assert!(fx.is_some_and(|e| !e.is_empty()), "think {t}");
        }
    }
    assert_eq!(
        seen,
        vec![
            (0, false, false, false),
            (1, false, false, false),
            (2, true, true, false),
            (3, false, false, false),
            (4, false, false, true),
            (5, false, false, false),
            (6, false, false, false),
            (7, false, false, false),
        ]
    );
    assert_eq!(floats.by["missile"].episodes, 1);
}

/// The toy's host with the fact `unspent` holding (as a host keeps it where `Floats` says so).
struct UnspentHost<'a>(&'a Store);

impl compile::Host for UnspentHost<'_> {
    fn query(&self, id: u16, a: &[Val]) -> Result<Val, String> {
        self.0.query(id, a)
    }
    fn field(&self, o: &Val, id: u16) -> Result<Val, String> {
        self.0.field(o, id)
    }
    fn fact(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(Val::Bool(id == 0))
    }
    fn now(&self) -> i64 {
        self.0.now()
    }
    fn instance(&self, g: &str, k: &Val) -> (bool, Option<i64>) {
        self.0.instance(g, k)
    }
}
