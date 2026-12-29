// SPDX-License-Identifier: MIT OR Apache-2.0
//! Resources must be spent (taclang::spend): the binding's two resources, v0's thresholds and answers, the refusals of
//! texts without them, and the float raised, kept, answered and recorded. The tests' own texts (v0 and copies of it)
//! and parameters (testdata/params.toml: bar.float_s = 3).

use std::path::PathBuf;

use taclang::compile::Val;

use crate::protocol::{self, Msg, State};
use crate::runtime::{self, Runtime};

fn dir(rel: &str) -> PathBuf {
    // The host is its own package: its folder is the manifest's.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn first_state() -> State {
    let text = std::fs::read_to_string(dir("testdata").join("first_state_v010.jsonl"))
        .expect("a test file");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .find_map(|l| match protocol::parse(l).expect("a message") {
            Msg::State(s) => Some(*s),
            _ => None,
        })
        .expect("a state")
}

/// v0's texts, `edit` applied to the file `file` (or a new file of that name), loaded with the tests' parameters.
fn v0_edited(
    tag: &str,
    file: &str,
    edit: impl Fn(&str) -> String,
) -> Result<runtime::Loaded, Vec<String>> {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_spend_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            std::fs::copy(&p, texts.join(p.file_name().expect("a name"))).expect("a copy");
        }
    }
    let old = std::fs::read_to_string(texts.join(file)).unwrap_or_default();
    std::fs::write(texts.join(file), edit(&old)).expect("the edited text");
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"));
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    loaded
}

#[test]
fn v0_declares_both_thresholds_and_answers_both_floats() {
    let loaded = runtime::load(&dir("v0"), &dir("testdata/params.toml"))
        .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let p = &loaded.program;
    let names: Vec<&str> = p.spends().iter().map(|s| s.resource.as_str()).collect();
    assert_eq!(names, ["metal", "energy"]);
    assert!(p.spends().iter().all(|s| s.fact.is_some()));
    // The full bank answers metal (two goals read it), the factory's help answers energy.
    assert!(
        p.answers["metal"].contains(&"spend_bank_on_factories".to_string()),
        "{:?}",
        p.answers
    );
    assert!(
        p.answers["metal"].contains(&"factory_constructors".to_string()),
        "{:?}",
        p.answers
    );
    assert_eq!(p.answers["energy"], ["help_the_factory"]);
    let rt = Runtime::new(loaded).expect("a runtime");
    // The header's loop tree shows them on the root.
    let tree = rt.tree_json();
    assert_eq!(tree[0]["spend"][0]["resource"], "metal");
    assert_eq!(tree[0]["spend"][0]["kind"], "renewable");
    assert_eq!(tree[0]["spend"][0]["trigger"], "above");
    assert_eq!(tree[0]["spend"][1]["answered_by"][0], "help_the_factory");
}

#[test]
fn the_binding_gives_metal_and_energy_their_worth() {
    // A text reads the relative worth: 70 energy make 1 metal in a tech-1 converter.
    let loaded = v0_edited("worth", "zz_worth.tacl", |_| {
        "query energy_in_metal: 1 = resource_worth(energy) / resource_worth(metal)\n".to_string()
    })
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let rt = Runtime::new(loaded).expect("a runtime");
    let enums = crate::binding::Enums::new(&rt.program.enums).unwrap();
    let ctx = crate::binding::Ctx {
        w: &rt.world,
        facts: &rt.facts,
        enums: &enums,
    };
    assert_eq!(
        rt.program.defines["energy_in_metal"]
            .call(&ctx, &[])
            .unwrap(),
        Val::Num(14)
    );
}

#[test]
fn texts_without_a_threshold_or_an_answer_are_refused() {
    // Texts in the older form: no spend line (they keep running on their own host, which knows no resources).
    let e = v0_edited("no_spend", "loops.tacl", |t| {
        t.lines()
            .filter(|l| !l.trim_start().starts_with("spend "))
            .collect::<Vec<_>>()
            .join("\n")
    })
    .err()
    .expect("refused");
    assert!(
        e.iter()
            .any(|m| m.contains("the binding's renewable resource `metal` has no spend policy")),
        "{e:?}"
    );
    assert!(
        e.iter()
            .any(|m| m.contains("the binding's renewable resource `energy` has no spend policy")),
        "{e:?}"
    );
    // A policy nothing answers.
    let e = v0_edited("no_answer", "economy.tacl", |t| {
        t.replace(" or unspent(energy)", "")
    })
    .err()
    .expect("refused");
    assert!(
        e.iter()
            .any(|m| m.contains("no form answers `unspent(energy)`")),
        "{e:?}"
    );
    assert!(!e.iter().any(|m| m.contains("unspent(metal)")), "{e:?}");
}

/// The binding gives Armada's kinds their classes; texts in which no form owns a class or an infra class are refused.
#[test]
fn the_binding_classifies_armadas_kinds_and_v0_owns_or_hands_on_every_class() {
    // taxonomy.tacl: Armada's kinds with their classes.
    let parsed = taclang::parse_all(&[taclang::Source {
        path: "taxonomy.tacl".into(),
        text: runtime::TAXONOMY_BINDING.into(),
        first_line: 1,
    }]);
    let forms: Vec<_> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = taclang::binding::Binding::from_forms(forms.iter().copied());
    let t = b.taxonomy.as_ref().expect("the classes");
    assert!(t.entries.len() > 200, "{}", t.entries.len());
    assert_eq!(t.classes_of("armada_commander")[0], "key_piece");
    assert!(t.is_class("armada_commander", "worker") && t.is_class("armada_commander", "line"));
    assert!(t.entries["armada_metal_extractor"].infra);
    // v0 loads clean (the other tests); without one of its fallbacks the class has no owner.
    let e = v0_edited("classes", "classes.tacl", |t| {
        t.replace("class       support follows none;", "")
    })
    .err()
    .expect("refused");
    assert!(
        e.iter()
            .any(|m| m.contains("no form owns the class `support`")),
        "{e:?}"
    );
    let e = v0_edited("owners", "economy.tacl", |t| {
        t.replace("owns     infra_class economy", "")
    })
    .err()
    .expect("refused");
    assert!(
        e.iter()
            .any(|m| m.contains("no form owns the infra_class `economy`")),
        "{e:?}"
    );
}

/// v0 in the older form (no spend lines, no `unspent` read, no classes' owners), with `extra` as `zz_extra.tacl`,
/// loaded with or without `--compat 0.21` (on this thread).
fn v0_of_host_021(tag: &str, extra: &str, compat: bool) -> Result<runtime::Loaded, Vec<String>> {
    let texts =
        std::env::temp_dir().join(format!("taclang_bar_compat_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&texts).expect("a temp folder");
    for e in std::fs::read_dir(dir("v0")).expect("v0") {
        let p = e.expect("an entry").path();
        if p.extension().is_some_and(|x| x == "tacl") {
            let t = std::fs::read_to_string(&p).expect("a text");
            let t = t
                .lines()
                .filter(|l| {
                    // (the classes' owners too: the older form has no classes)
                    !l.trim_start().starts_with("spend ") && !l.trim_start().starts_with("owns ")
                })
                .collect::<Vec<_>>()
                .join("\n")
                .replace(" or unspent(energy)", "")
                .replace("\n                         or unspent(metal)", "");
            std::fs::write(texts.join(p.file_name().expect("a name")), t).expect("a copy");
        }
    }
    std::fs::write(texts.join("zz_extra.tacl"), extra).expect("the extra text");
    runtime::set_compat(if compat { "0.21" } else { "none" }).expect("a compat value");
    let loaded = runtime::load(&texts, &dir("testdata/params.toml"));
    runtime::set_compat("none").expect("a compat value");
    std::fs::remove_dir_all(&texts).expect("the temp folder removed");
    loaded
}

#[test]
fn texts_of_host_0_21_run_without_the_resources() {
    // Refused by default (check 70). With --compat 0.21 the binding has no resources (no spend policy, no resource
    // enum).
    let draw = "query d: elmos = draw uniform(0, bar.base_radius_elmos) once per match\n";
    let e = v0_of_host_021("refused", draw, false)
        .err()
        .expect("refused");
    assert!(e.iter().any(|m| m.contains("has no spend policy")), "{e:?}");
    let value = |extra: &str, compat: bool| {
        let loaded =
            v0_of_host_021("draw", extra, compat).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        if compat {
            assert!(loaded.program.spends().is_empty());
            assert!(!loaded
                .program
                .enums
                .iter()
                .any(|v| v == "metal" || v == "energy"));
        }
        let rt = Runtime::new(loaded).expect("a runtime");
        let enums = crate::binding::Enums::new(&rt.program.enums).unwrap();
        let ctx = crate::binding::Ctx {
            w: &rt.world,
            facts: &rt.facts,
            enums: &enums,
        };
        rt.program.defines["d"].call(&ctx, &[]).unwrap()
    };
    assert_eq!(
        value(draw, true),
        value(draw, true),
        "the same texts draw the same"
    );
}

/// The first recorded state at game second `t`, with the metal and energy stores as given.
fn state_at(base: &State, t: i64, metal: (f64, f64), energy: (f64, f64)) -> State {
    let mut st = base.clone();
    st.seq = t + 1;
    st.frame = base.frame + 30 * t;
    st.metal.current = metal.0;
    st.metal.storage = metal.1;
    st.energy.current = energy.0;
    st.energy.storage = energy.1;
    st
}

#[test]
fn a_full_store_is_unspent_after_its_duration_raised_kept_answered_and_recorded() {
    // v0 and a reaction that notes every unspent resource.
    let loaded = v0_edited("float", "zz_float.tacl", |_| {
        "binding bar {\n  fact float_noted(resource);\n}\n\n\
         reaction note_float\n  on       unspent(R)\n  do       mark float_noted(R) for bar.float_s\n  priority P2\n"
            .to_string()
    })
    .unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let mut rt = Runtime::new(loaded).expect("a runtime");
    assert!(rt.program.answers["energy"].contains(&"note_float".to_string()));
    let base = first_state();
    let metal = rt.program.spends()[0].value.clone();
    let mut seen = Vec::new();
    // Metal above the full bank (900 of 1000) from second 0 to 6, then spent; energy low throughout.
    for t in 0..9 {
        let m = if t <= 6 { 950.0 } else { 100.0 };
        let out = rt.think(&state_at(&base, t, (m, 1000.0), (100.0, 1000.0)));
        let spend = out.record["spend"].clone();
        let floating = spend[0]["unspent"] == true;
        let raised = spend[0]["raised"] == true;
        let event = out.record["events"].as_array().is_some_and(|v| {
            v.iter()
                .any(|e| e["event"] == "unspent" && e["resource"] == "metal")
        });
        assert_eq!(raised, event, "think {t}: {spend}");
        let fact = rt.program.spends()[0].fact.expect("the fact");
        let holds = rt
            .facts
            .holds(fact, std::slice::from_ref(&metal), rt.world.now);
        assert_eq!(holds, floating, "think {t}");
        if floating {
            assert!(spend[0]["answered_by"].is_array(), "{spend}");
        }
        // Energy below its threshold: not recorded.
        assert!(
            spend
                .as_array()
                .is_none_or(|v| v.iter().all(|r| r["resource"] == "metal")),
            "{spend}"
        );
        seen.push((t, spend[0]["trigger"] == true, floating, raised));
        if raised {
            assert!(
                out.record["reactions"].as_array().is_some_and(|v| v
                    .iter()
                    .any(|r| r["rule"] == "note_float" && r["resource"] == "metal")),
                "{}",
                out.record["reactions"]
            );
        }
    }
    assert_eq!(
        seen,
        vec![
            (0, true, false, false),
            (1, true, false, false),
            (2, true, false, false),
            (3, true, true, true),
            (4, true, true, false),
            (5, true, true, false),
            (6, true, true, true),
            (7, false, false, false),
            (8, false, false, false),
        ]
    );
    // The reaction's mark: the float was noted.
    assert!(rt
        .facts
        .marks
        .keys()
        .any(|(_, a)| a == &vec![metal.clone()]));
    // The game's evidence: unspent from second 3 to 7.
    let f = rt.floats_json().expect("floats");
    assert_eq!(f["metal"]["unspent_s"], 4);
    assert_eq!(f["metal"]["times"], 1);
    assert_eq!(f["energy"]["unspent_s"], 0);
    let _ = Val::None;
}
