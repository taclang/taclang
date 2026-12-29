//! The default information tier (`tiers.rs`): a form's `tier T` and the prefix `T X` fill in the tier of the binding's
//! reads written without it; an explicit tier wins; texts with the defaults equal the texts written out.

use super::ast::{Expr, Form, C};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 1 s;
  information hidden;
  unit        credits: value;
  command     station;
  query       things(): set(region), threat(region, player, tier): credits, worth_of(region): credits;
  param       toy.*;
  param       toy.*_credits: number credits;
}
";

fn forms(texts: &[&str]) -> Vec<Form> {
    let mut v = vec![Source {
        path: "binding.tacl".into(),
        text: BINDING.into(),
        first_line: 1,
    }];
    for (i, t) in texts.iter().enumerate() {
        v.push(Source {
            path: format!("t{i}.tacl"),
            text: (*t).into(),
            first_line: 1,
        });
    }
    parse_all(&v)
        .into_iter()
        .skip(1)
        .map(|p| p.form.unwrap_or_else(|e| panic!("{e:?}")))
        .collect()
}

fn when(f: &Form) -> Expr {
    f.clauses
        .iter()
        .find_map(|c| match &c.c {
            C::When(e) => Some(e.clone()),
            _ => None,
        })
        .expect("a when")
}

#[test]
fn a_forms_default_tier_fills_in_the_reads_written_without_it() {
    let written = "rule r \"x\"\n  scope    any\n  when     sum over R in things() of threat(R, self, remembered) > toy.max_credits\n  do       station()\n  priority P2\n";
    let default = "rule r \"x\"\n  scope    any\n  when     sum over R in things() of threat(R, self) > toy.max_credits\n  do       station()\n  tier     remembered\n  priority P2\n";
    let (a, b) = (forms(&[written]), forms(&[default]));
    assert_eq!(when(&a[0]), when(&b[0]));
    // An explicit tier wins over the default.
    let seen = default.replace("threat(R, self)", "threat(R, self, seen)");
    let s = forms(&[&seen]);
    assert_eq!(
        when(&s[0]),
        when(&forms(&[&written.replace("remembered", "seen")])[0])
    );
}

#[test]
fn the_prefix_fills_in_the_reads_inside_it_and_the_checker_reads_them_written_out() {
    let q = "query q(R: region): credits = seen threat(R, self) + worth_of(R)\n";
    let f = forms(&[q]);
    let C::Define { e, .. } = &f[0].clauses[0].c else {
        panic!("a body")
    };
    let text = format!("{e:?}");
    assert!(text.contains("\"seen\""), "{text}");
    // Checked clean (the read has its three arguments); without the prefix the read lacks its tier.
    let sets = [("p".to_string(), std::collections::BTreeMap::new())];
    let env_ok = |t: &str| {
        check_sources(
            &[
                Source {
                    path: "binding.tacl".into(),
                    text: BINDING.into(),
                    first_line: 1,
                },
                Source {
                    path: "q.tacl".into(),
                    text: t.into(),
                    first_line: 1,
                },
            ],
            &CheckEnv {
                params: &sets,
                host: &compile::HostTable::EMPTY,
                acting_max: 2,
            },
        )
        .iter()
        .map(|v| v.errors())
        .sum::<usize>()
    };
    assert_eq!(env_ok(q), 0);
    assert!(env_ok(&q.replace("seen threat", "threat")) > 0);
    // A query's or define's own default, written after its type.
    let own = "query q(R: region): credits tier seen = threat(R, self) + worth_of(R)\n";
    assert_eq!(env_ok(own), 0);
    let C::Define { e: e2, .. } = &forms(&[own])[0].clauses[0].c else {
        panic!("a body")
    };
    let C::Define { e: e3, .. } =
        &forms(&["query q(R: region): credits = threat(R, self, seen) + worth_of(R)\n"])[0].clauses
            [0]
        .c
    else {
        panic!("a body")
    };
    assert_eq!(e2, e3);
}

#[test]
fn the_clause_belongs_to_rules_goals_and_reactions() {
    let v = parse_all(&[Source {
        path: "c.tacl".into(),
        text: "constraint c \"x\"\n  scope any\n  refuse station()\n  tier seen\n  priority P2\n"
            .into(),
        first_line: 1,
    }]);
    assert!(
        v[0].form
            .as_ref()
            .is_err_and(|e| e.msg.contains("not one of a constraint")),
        "{:?}",
        v[0].form
    );
}
