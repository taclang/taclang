//! Unit and infrastructure classes (`taxonomy.rs`, checks 72, 73, 74): a binding's classification, the forms that own
//! each class, fallbacks, cross-class orders, roles filled by a class, and texts over a binding without a taxonomy or
//! without a root untouched. Toy texts with their own parameters.

use std::collections::BTreeMap;

use super::check::Sev;
use super::compile::HostTable;
use super::tests_util::{self, milli, numbers, source};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 1 s;
  information perfect;
  kind        soldier: asset;
  kind        gun: asset;
  kind        spotter: asset;
  kind        mine: asset;
  kind        tower: asset;
  command     hold(unit: unit_ref);
  query       units_of(kind): set(unit_ref);
  param       toy.*;
  param       toy.*_s: number s;
  taxonomy    domains ground, air;
  classify    soldier: unit ground line with tank;
  classify    gun: unit ground fire_support, line with committed, specialist(armoured);
  classify    spotter: unit air stealthy scout with fragile;
  classify    mine: infrastructure ground economy with resource_spot;
  classify    tower: infrastructure ground defence with long_reach;
}
";

const ROOT: &str = "strategy top \"the root\"
  scope    any
  cycle    toy.root_s
  goals
    grow: any
  weights  {}
  orient   {}
  decide   {}
  act      {}
  assess   {}
";

const LINE: &str = "rule line_holds \"the line holds\"
  scope    any
  each     U in units_of(soldier)
  do       hold(unit: U)
  owns     class line
  priority P2
";

const GUNS: &str = "rule guns_stay \"the guns stay at their range\"
  scope    any
  each     U in units_of(gun)
  do       hold(unit: U)
  owns     class fire_support
  priority P2
";

const EYES: &str = "rule eyes_look \"the spotters look\"
  scope    any
  each     U in units_of(spotter)
  do       hold(unit: U)
  owns     class scout
  priority P2
";

const BASE: &str = "rule base_runs \"the base\"
  scope    any
  do       hold(unit: none)
  owns     infra_class economy, defence
  priority P3
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[("toy.root_s", 1.0)])
}

static TABLE: HostTable = HostTable {
    queries: &[("units_of", 0)],
    fields: &[],
    facts: &[],
    actions: &[("hold", 0)],
    kinds: &["unit_ref"],
    events: &[],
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

/// The findings of checks 72-74 of one severity, as `check N: message`.
fn found(binding: &str, texts: &[&str], sev: Sev) -> Vec<String> {
    let sets = [("the toy data".to_string(), params())];
    check_sources(
        &sources(binding, texts),
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 2,
        },
    )
    .iter()
    .flat_map(|v| {
        v.diags
            .iter()
            .filter(|d| d.sev == sev && matches!(d.check, Some(72..=74)))
            .map(|d| format!("check {}: {}", d.check.unwrap_or(0), d.msg))
    })
    .collect()
}

#[track_caller]
fn has(binding: &str, texts: &[&str], sev: Sev, what: &str) {
    tests_util::has(&found(binding, texts, sev), what);
}

#[track_caller]
fn clean(binding: &str, texts: &[&str]) {
    let e = found(binding, texts, Sev::Error);
    assert!(e.is_empty(), "{e:?}");
    let w = found(binding, texts, Sev::Warning);
    assert!(w.is_empty(), "{w:?}");
}

fn with_lines(extra: &str) -> String {
    BINDING.replace("}\n", &format!("{extra}\n}}\n"))
}

#[test]
fn every_class_owned_checks_clean_and_the_whole_set_checks_without_errors() {
    clean(BINDING, &[ROOT, LINE, GUNS, EYES, BASE]);
    let sets = [("the toy data".to_string(), params())];
    let all = check_sources(
        &sources(BINDING, &[ROOT, LINE, GUNS, EYES, BASE]),
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 2,
        },
    );
    let errors: Vec<String> = all
        .iter()
        .map(|v| v.to_string())
        .filter(|s| s.contains("error"))
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    // The owners as the API gives them.
    let parsed = parse_all(&sources(BINDING, &[ROOT, LINE, GUNS, EYES, BASE]));
    let forms: Vec<&ast::Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = binding::Binding::from_forms(forms.iter().copied());
    let o = taxonomy::owning(&forms, &b);
    assert_eq!(o[&(false, "fire_support".to_string())], vec!["guns_stay"]);
    assert_eq!(o[&(false, "line".to_string())], vec!["line_holds"]);
    assert_eq!(o[&(true, "defence".to_string())], vec!["base_runs"]);
    assert_eq!(o.len(), 5, "{o:?}");
}

#[test]
fn a_class_with_no_owner_is_an_error_where_there_is_a_root() {
    has(
        BINDING,
        &[ROOT, LINE, GUNS, BASE],
        Sev::Error,
        "check 72: no form owns the class `scout` (spotter)",
    );
    has(
        BINDING,
        &[ROOT, LINE, GUNS, EYES],
        Sev::Error,
        "check 74: no form owns the infra_class `defence` (tower)",
    );
    has(
        BINDING,
        &[ROOT, LINE, GUNS, EYES],
        Sev::Error,
        "check 74: no form owns the infra_class `economy` (mine)",
    );
    // A multi-role kind's other class must be owned too: `gun` is also `line`.
    has(
        BINDING,
        &[ROOT, GUNS, EYES, BASE],
        Sev::Error,
        "the class `line` (gun, soldier)",
    );
    // No root: a library or a test's rule set runs no loop and is not asked.
    clean(BINDING, &[LINE]);
}

#[test]
fn a_declared_fallback_owns_a_class_by_another_ones_logic_or_by_none() {
    clean(
        &with_lines("  class scout follows line;"),
        &[ROOT, LINE, GUNS, BASE],
    );
    clean(
        &with_lines("  class scout follows none;"),
        &[ROOT, LINE, GUNS, BASE],
    );
    clean(&with_lines("  infra_class defence follows economy;"), &[ROOT, LINE, GUNS, EYES, "rule eco \"x\"\n  scope any\n  do hold(unit: none)\n  owns infra_class economy\n  priority P3\n"]);
    // A fallback to a class nobody owns owns nothing.
    has(
        &with_lines("  class scout follows strike;"),
        &[ROOT, LINE, GUNS, BASE],
        Sev::Error,
        "the class `scout`",
    );
    has(
        &with_lines("  class scout follows line;\n  class line follows scout;"),
        &[ROOT, GUNS, BASE],
        Sev::Error,
        "go round in a circle",
    );
    has(
        &with_lines("  class scout follows economy;"),
        &[ROOT, LINE, GUNS, BASE],
        Sev::Error,
        "`economy` is no class",
    );
}

#[test]
fn the_declarations_are_checked() {
    has(
        &with_lines("  classify soldier: unit ground line;"),
        &[],
        Sev::Error,
        "classified twice",
    );
    has(
        &with_lines("  classify ghost: unit ground line;"),
        &[],
        Sev::Error,
        "the kind `ghost` is not declared",
    );
    has(
        &BINDING.replace("soldier: unit ground line", "soldier: unit ground brawler"),
        &[],
        Sev::Error,
        "`brawler` is no unit class",
    );
    has(
        &BINDING.replace(
            "tower: infrastructure ground defence",
            "tower: infrastructure ground line",
        ),
        &[],
        Sev::Error,
        "`line` is no infrastructure class",
    );
    has(
        &BINDING.replace("with tank", "with sturdy"),
        &[],
        Sev::Error,
        "`sturdy` is no unit attribute",
    );
    has(
        &BINDING.replace("specialist(armoured)", "specialist"),
        &[],
        Sev::Error,
        "`specialist` takes its target",
    );
    has(
        &BINDING.replace("unit air stealthy", "unit subsurface"),
        &[],
        Sev::Error,
        "the domain `subsurface` is not one",
    );
    has(
        &BINDING.replace("domains ground, air", "domains ground, air, orbit"),
        &[],
        Sev::Error,
        "`orbit` is no domain",
    );
    has(
        &BINDING.replace("  taxonomy    domains ground, air;\n", ""),
        &[],
        Sev::Error,
        "`classify` needs the binding's `taxonomy",
    );
}

#[test]
fn owns_and_fill_name_classes_of_a_classifying_binding() {
    let plain = BINDING
        .lines()
        .filter(|l| !l.contains("taxonomy") && !l.contains("classify"))
        .collect::<Vec<_>>()
        .join("\n");
    has(
        &plain,
        &[LINE],
        Sev::Error,
        "check 72: `class line`: the binding classifies no types",
    );
    has(
        BINDING,
        &[&LINE.replace("class line", "class brawler")],
        Sev::Error,
        "`brawler` is no class",
    );
    has(
        BINDING,
        &[&BASE.replace("economy, defence", "economy, line")],
        Sev::Error,
        "check 74: `infra_class line`: `line` is no infra_class",
    );
    let role = "role battery \"the guns of a front\"\n  fill class fire_support with committed | soldier\n";
    let e = found(BINDING, &[role], Sev::Error);
    assert!(e.is_empty(), "{e:?}");
    has(
        BINDING,
        &["role battery \"x\"\n  fill class artillery\n"],
        Sev::Error,
        "`artillery` is no class",
    );
    // `owns` is a rule's, a goal's or a reaction's.
    let parsed = parse_all(&sources(BINDING, &["constraint c \"x\"\n  scope any\n  refuse hold(unit: _)\n  owns class line\n  priority P2\n"]));
    assert!(
        parsed[1]
            .form
            .as_ref()
            .is_err_and(|e| e.msg.contains("not one of a constraint")),
        "{:?}",
        parsed[1].form
    );
}

#[test]
fn a_form_that_binds_another_classes_units_without_wanting_them_is_warned() {
    let push = "rule push \"the line pushes, and takes the spotters along\"
  scope    any
  each     U in units_of(spotter)
  do       hold(unit: U)
  owns     class line
  priority P2
";
    has(
        BINDING,
        &[ROOT, LINE, GUNS, EYES, BASE, push],
        Sev::Warning,
        "check 73: `push` owns class line and binds units of class `scout` (spotter)",
    );
    // A multi-role kind of an owned class is no other class's: the guns are `line` too.
    let guns = push.replace("units_of(spotter)", "units_of(gun)");
    clean(BINDING, &[ROOT, LINE, GUNS, EYES, BASE, &guns]);
}

#[test]
fn the_classification_reads_per_kind() {
    let parsed = parse_all(&sources(BINDING, &[]));
    let forms: Vec<&ast::Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = binding::Binding::from_forms(forms.iter().copied());
    let t = b.taxonomy.as_ref().expect("a taxonomy");
    assert_eq!(t.domains, vec!["ground", "air"]);
    assert_eq!(t.classes_of("gun"), ["fire_support", "line"]);
    assert!(t.is_class("gun", "line") && !t.is_class("soldier", "fire_support"));
    assert!(t.has_attr("gun", "specialist") && t.has_attr("gun", "specialist(armoured)"));
    assert!(!t.has_attr("gun", "specialist(air)"));
    assert_eq!(t.entries["spotter"].visibility, "stealthy");
    assert_eq!(t.entries["soldier"].visibility, "visible");
    assert_eq!(t.kinds_of(false, "line", None), vec!["gun", "soldier"]);
    assert_eq!(t.kinds_of(false, "line", Some("tank")), vec!["soldier"]);
    assert_eq!(
        t.present(true),
        vec![
            ("economy".to_string(), vec!["mine".to_string()]),
            ("defence".to_string(), vec!["tower".to_string()])
        ]
    );
    assert!(t.entries["tower"].infra && !t.entries["gun"].infra);
}
