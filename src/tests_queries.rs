//! The `query` form in the parser, the checker and the compiler: its arms one a line, the filter `{x in S : C}`,
//! filtered aggregates, `mean`, `first`, set `+` and `-`, the per-think cache of a query reading no live state and the
//! frame's of one that does, the deterministic fuel, checks 67 and 68. The toy binding, its texts and its numbers are
//! the tests' own (`tests/data/queries/lang.tacl`, `lang.toml`).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::check::Sev;
use super::compile::{
    Host, HostTable, QueryState, Val, DEP_ALL, DEP_FACTS, DEP_FORM, DEP_STATE, MILLI,
};
use super::tests_util::{self, files, milli, not_asked};
use super::*;

const TEXTS: &str = include_str!("../tests/data/queries/lang.tacl");
const NUMBERS: &str = include_str!("../tests/data/queries/lang.toml");

fn params() -> BTreeMap<String, f64> {
    let t: toml::Table = NUMBERS.parse().expect("lang.toml");
    let mut out = BTreeMap::new();
    for (sec, v) in t {
        for (k, x) in v.as_table().expect("a section") {
            out.insert(
                format!("{sec}.{k}"),
                x.as_float()
                    .or_else(|| x.as_integer().map(|i| i as f64))
                    .expect("a number"),
            );
        }
    }
    out
}

const PIECE: u16 = 0;

static TABLE: HostTable = HostTable {
    queries: &[("pieces", 0), ("others", 1), ("calls", 2), ("busy_now", 3)],
    fields: &[("piece", "worth", 0), ("piece", "busy", 1)],
    facts: &[],
    actions: &[],
    kinds: &["piece", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

fn set(ids: &[i64]) -> Val {
    Val::Set(Arc::new(ids.iter().map(|&i| Val::Ent(PIECE, i)).collect()))
}

/// Pieces 1-5 worth 10 credits each per id; others 4-6; pieces 2 and 3 busy. It counts its reads of `pieces` and `busy_now`.
#[derive(Default)]
struct Toy {
    q: Option<QueryState>,
    pieces: Cell<u32>,
    busy: Cell<u32>,
    /// The draws' seed (none: the toy draws nothing).
    seed: Option<u64>,
}

impl Host for Toy {
    fn query(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => {
                self.pieces.set(self.pieces.get() + 1);
                set(&[1, 2, 3, 4, 5])
            }
            1 => set(&[4, 5, 6]),
            3 => {
                self.busy.set(self.busy.get() + 1);
                set(&[2, 3])
            }
            _ => Val::Num(0),
        })
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        let Val::Ent(PIECE, i) = obj else {
            return Err(format!("no piece: {obj:?}"));
        };
        Ok(match id {
            0 => Val::Num(i * 10 * MILLI),
            _ => Val::Bool(i % 2 == 0),
        })
    }
    not_asked!(fact, instance);
    fn now(&self) -> i64 {
        7
    }
    fn queries(&self) -> Option<&QueryState> {
        self.q.as_ref()
    }
    fn seed(&self) -> Option<u64> {
        self.seed
    }
}

fn sources(extra: &str) -> Vec<Source> {
    files(&[("lang.tacl", TEXTS), ("extra.tacl", extra)])
}

fn program(extra: &str) -> Program {
    Program::compile(&sources(extra), &params(), &TABLE, 1).unwrap_or_else(|e| panic!("{e:?}"))
}

pub(crate) fn found(extra: &str, sev: Sev) -> Vec<String> {
    tests_util::findings(&sources(extra), params(), &TABLE, 1, sev)
}

fn ask(p: &Program, h: &Toy, name: &str) -> Val {
    p.defines
        .get(name)
        .unwrap_or_else(|| panic!("no query {name}"))
        .call(h, &[])
        .unwrap_or_else(|f| panic!("{name}: {f:?}"))
}

#[test]
fn vignette_query_filter_keeps_its_sources_order_and_the_aggregates_filter_too() {
    let p = program("");
    let h = Toy::default();
    // 30 credits the bar (lang.toml): pieces 3, 4, 5, in the source's order.
    assert_eq!(ask(&p, &h, "rich"), set(&[3, 4, 5]));
    assert_eq!(ask(&p, &h, "rich_worth"), Val::Num(120 * MILLI));
    assert_eq!(ask(&p, &h, "mean_worth"), Val::Num(30 * MILLI));
    assert_eq!(ask(&p, &h, "first_rich"), Val::Ent(PIECE, 3));
    assert_eq!(ask(&p, &h, "all_pieces"), set(&[1, 2, 3, 4, 5, 6]));
    assert_eq!(ask(&p, &h, "poor"), set(&[1, 2]));
    // (Arms one a line: the rich ones, as there are some.)
    assert_eq!(ask(&p, &h, "best"), set(&[3, 4, 5]));
    // An empty mean is no value, the first of an empty set none.
    let q = program("query none_mean: credits = mean over P in others() : P.worth > toy.bar_credits * toy.fuel of P.worth\nquery no_first: piece = first({P in others() : P.worth < 0})");
    assert_eq!(ask(&q, &h, "none_mean"), Val::None);
    assert_eq!(ask(&q, &h, "no_first"), Val::None);
}

#[test]
fn vignette_none_compares_with_eq_and_ne_outside_a_query_too_and_an_ordering_with_it_faults() {
    // A define is read in its caller's place (a rule's or a goal's own condition), not inside a query: `=` and `!=`
    // compare with no value there as they do inside a query.
    let p = program(
        "define none_found: bool = first({P in others() : P.worth < 0}) = none\n\
         define some_found: bool = first(others()) != none\n\
         define empty_argmin: bool = (argmin over P in others() : P.worth < 0 of P.worth) != none\n\
         define none_is_none: bool = none = none\n\
         define none_ordered: bool = (min over P in others() : P.worth < 0 of P.worth) < toy.bar_credits",
    );
    let h = Toy::default();
    assert_eq!(ask(&p, &h, "none_found"), Val::Bool(true));
    assert_eq!(ask(&p, &h, "some_found"), Val::Bool(true));
    assert_eq!(ask(&p, &h, "empty_argmin"), Val::Bool(false));
    assert_eq!(ask(&p, &h, "none_is_none"), Val::Bool(true));
    // An ordering has no answer for no value: it faults.
    let e = p.defines["none_ordered"].call(&h, &[]).unwrap_err();
    assert!(e.msg.contains("with no value"), "{e:?}");
}

#[test]
fn vignette_query_reading_no_live_state_is_cached_for_the_think_one_reading_it_for_its_frame() {
    let p = program("");
    let h = Toy {
        q: Some(QueryState::default()),
        ..Default::default()
    };
    h.q.as_ref().unwrap().begin(7);
    ask(&p, &h, "rich");
    ask(&p, &h, "rich");
    ask(&p, &h, "rich_worth");
    // `rich` once this think; `rich_worth` iterates `pieces()` itself once.
    assert_eq!(h.pieces.get(), 2);
    ask(&p, &h, "busy_worth");
    ask(&p, &h, "busy_worth");
    // (A live query: once per frame, each call its own frame here.)
    assert_eq!(h.busy.get(), 2);
    let f = p.defines.get("busy_worth").unwrap();
    let mut fr = f.frame();
    f.call_in(&mut fr, &h, &[]).unwrap();
    f.call_in(&mut fr, &h, &[]).unwrap();
    assert_eq!(h.busy.get(), 3);
    // The next think reads afresh.
    h.q.as_ref().unwrap().begin(8);
    ask(&p, &h, "rich");
    assert_eq!(h.pieces.get(), 3);
    let (steps, _, costs) = h.q.as_ref().unwrap().record();
    assert_eq!(steps, 6, "one call and five pieces filtered");
    assert_eq!(
        costs
            .iter()
            .find(|c| c.0 == "rich")
            .map(|c| (c.1.calls, c.1.evals, c.1.steps)),
        Some((1, 1, 5))
    );
}

#[test]
fn vignette_query_past_its_fuel_faults_and_the_next_think_runs_again() {
    let p = program("");
    let fuel = params()["toy.fuel"] as u64;
    let h = Toy {
        q: Some(QueryState::default()),
        ..Default::default()
    };
    let q = h.q.as_ref().unwrap();
    q.fuel.set(fuel);
    q.begin(1);
    // Each call of the live `busy_worth` in a frame of its own: one step for the call, two for its pieces.
    let ok = (0..20)
        .take_while(|_| p.defines["busy_worth"].call(&h, &[]).is_ok())
        .count();
    assert_eq!(ok as u64, fuel / 3);
    assert!(q.spent());
    let e = p.defines["busy_worth"].call(&h, &[]).unwrap_err();
    assert!(e.msg.contains("fuel is spent"), "{e:?}");
    assert_eq!(q.out_of_fuel.get(), 1);
    q.begin(2);
    assert!(p.defines["busy_worth"].call(&h, &[]).is_ok());
}

#[test]
fn vignette_query_checks_its_type_its_name_its_cycles_and_its_cost() {
    assert!(
        found("", Sev::Error).is_empty(),
        "{:?}",
        found("", Sev::Error)
    );
    let errors = found("query pieces: 1 = 0\nquery loop_a: 1 = loop_b + 0\nquery loop_b: 1 = loop_a + 0\nquery wrong: bool = count(pieces())", Sev::Error);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("check 67") && e.contains("clashes with the binding's query")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("check 67") && e.contains("cycle")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("check 67") && e.contains("the query is declared")),
        "{errors:?}"
    );
    // 68: three filtered counts over crowds above the budget (a warning); a crowd inside a crowd ten times over (an error).
    let warn = found("query heavy: 1 = (count over P in pieces() : P.worth > 0) + (count over P in others() : P.worth > 1) + (count over P in pieces() : P.busy)", Sev::Warning);
    assert!(
        warn.iter()
            .any(|w| w.starts_with("check 68") && w.contains("above the budget")),
        "{warn:?}"
    );
    let errors = found("query square: 1 = count over P in pieces() : (count over Q in others() : Q.worth = P.worth) > 0", Sev::Error);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("check 68") && e.contains("ten times")),
        "{errors:?}"
    );
    let warn = found("query square: 1 = count over P in pieces() : (count over Q in others() : Q.worth = P.worth) > 0", Sev::Warning);
    assert!(
        warn.iter()
            .any(|w| w.starts_with("check 68") && w.contains("inside another one")),
        "{warn:?}"
    );
}

/// Check 68's findings for one heavy query (three filtered counts over crowds), with the parameters' own query budget
/// where one is given.
fn budget_findings(budget: Option<f64>) -> Vec<(Sev, String)> {
    let heavy = "query heavy: 1 = (count over P in pieces() : P.worth > 0) + (count over P in others() : P.worth > 1) + (count over P in pieces() : P.busy)";
    let mut values = params();
    if let Some(v) = budget {
        values.insert(crate::check::queries::QUERY_BUDGET_PARAM.into(), v);
    }
    let sets = [("the toy data".to_string(), values)];
    check_sources(
        &sources(heavy),
        &CheckEnv {
            params: &sets,
            host: &TABLE,
            acting_max: 1,
        },
    )
    .iter()
    .flat_map(|v| v.diags.iter())
    // (The shared texts' own queries are read too: the findings of `heavy`, and the refusal of a budget.)
    .filter(|d| {
        d.check == Some(68) && (d.msg.contains("`heavy`") || d.msg.contains("query_budget"))
    })
    .map(|d| (d.sev, d.msg.clone()))
    .collect()
}

#[test]
fn check_68_warns_above_4000_steps_where_the_parameters_state_no_budget() {
    let f = budget_findings(None);
    assert!(
        matches!(&f[..], [(Sev::Warning, m)] if m.contains("`heavy`") && m.ends_with("above the budget (4000)")),
        "{f:?}"
    );
}

#[test]
fn check_68_takes_the_parameters_own_query_budget_and_refuses_one_that_is_not_positive() {
    let none = budget_findings(Some(100_000.0));
    assert!(none.is_empty(), "{none:?}");
    let f = budget_findings(Some(500.0));
    assert!(
        matches!(&f[..], [(Sev::Warning, m)] if m.ends_with("above the budget (500)")),
        "{f:?}"
    );
    for bad in [0.0, -1.0] {
        let f = budget_findings(Some(bad));
        let refusal = format!(
            "`taclang.query_budget` = {bad}: the query budget is a positive number of steps"
        );
        assert!(
            f.iter()
                .any(|(s, m)| *s == Sev::Error && m.ends_with(&refusal)),
            "{f:?}"
        );
    }
}

/// Check 68: a text query with parameters whose body iterates is cached per argument tuple, so its body costs once per
/// distinct tuple. `kin(P)` filters the crowd of others (about 1,000 steps): read five times with one argument it costs
/// one body, not five (no warning); with two arguments two; over an iteration's variable one body per element (above
/// ten times the budget). A query that iterates nothing is inline and charged at every call.
#[test]
fn check_68_charges_a_cached_query_once_per_argument_tuple() {
    let kin = "query kin(P: piece): set(piece) = {Q in others() : Q.worth = P.worth}\n";
    let warns = |text: &str| -> Vec<String> {
        found(&format!("{kin}{text}"), Sev::Warning)
            .into_iter()
            .chain(found(&format!("{kin}{text}"), Sev::Error))
            .filter(|w| w.starts_with("check 68") && w.contains("costs about"))
            .collect()
    };
    let five = "query kin_vote(P: piece): bool = count(kin(P)) > 0 and count(kin(P)) > 1 and not (count(kin(P)) = 1)\n    and count(kin(P)) >= 1 and count(kin(P)) != 0\n";
    assert!(warns(five).is_empty(), "{:?}", warns(five));
    // Without the cache the five reads would cost five bodies: above the budget.
    let both = "query kin_both(P: piece, R: piece): bool = count(kin(P)) > 0 and count(kin(R)) > 0 and count(kin(P)) > 1\n    and count(kin(R)) > 1\n";
    assert!(warns(both).is_empty(), "{:?}", warns(both));
    let three = "query kin_three(P: piece, R: piece, S: piece): bool = count(kin(P)) > 0 and count(kin(R)) > 0\n    and count(kin(S)) > 0 and count(kin(P)) > 1 and count(kin(R)) > 1 and count(kin(S)) > 1\n    and count(kin(first(others()))) > 0 and count(kin(first(pieces()))) > 0 and count(kin(P)) != 0\n";
    let w = warns(three);
    assert!(
        w.iter().any(|m| m.contains("above the budget")),
        "five distinct tuples cost five bodies: {w:?}"
    );
    // A tuple per element of an iteration: a thousand bodies.
    let over =
        "query any_kin: bool = some P in pieces() : count(kin(P)) > 0 and count(kin(P)) > 1\n";
    let e = found(&format!("{kin}{over}"), Sev::Error);
    assert!(
        e.iter()
            .any(|m| m.starts_with("check 68") && m.contains("ten times")),
        "{e:?}"
    );
    // A query iterating nothing is evaluated inline at each call: `kin_n` is charged at every read (each reads `kin(P)`
    // once more, one step), so five reads of it cost one body of kin and five calls.
    let inline = "query kin_n(P: piece): 1 = count(kin(P))\nquery kin_n5(P: piece): bool = kin_n(P) > 0 and kin_n(P) > 1 and kin_n(P) >= 1\n    and kin_n(P) != 0 and not (kin_n(P) = 1)\n";
    assert!(warns(inline).is_empty(), "{:?}", warns(inline));
}

#[test]
fn vignette_query_outside_a_bindings_subset_is_refused() {
    let binding = "binding toy {\n  time steps 50 ms;\n  query pieces(): set(structure);\n  subset clauses scope, priority, when;\n}\n";
    let src = vec![
        Source {
            path: "b.tacl".into(),
            text: binding.into(),
            first_line: 1,
        },
        Source {
            path: "q.tacl".into(),
            text: "query n: 1 = count(pieces())\n".into(),
            first_line: 1,
        },
    ];
    let sets = [("the toy data".to_string(), params())];
    let v = check_sources(
        &src,
        &CheckEnv {
            params: &sets,
            host: &HostTable::EMPTY,
            acting_max: 1,
        },
    );
    assert!(
        v.iter()
            .flat_map(|v| &v.diags)
            .any(|d| d.check == Some(51) && d.msg.contains("`query`")),
        "{:?}",
        v.iter().flat_map(|v| &v.diags).collect::<Vec<_>>()
    );
}

/// The shared bodies (`compile::Session`; without them every define and query is lowered again at each
/// call site, gigabytes of closures for a big set of texts): a body lowered once and read at every call site decides as one
/// lowered at each. Compiled without a session (inline) and with one, the same calls give the same values,
/// the host the same reads (a live query's frame cache, a define without parameters kept per call site and frame), the
/// fuel the same steps and every query the same calls and evaluations: a define read in its own argument, a query read
/// at three sites with a define without parameters inside, a cached query read twice, and a draw without `once` read at
/// two sites (its counter is its site's: such a body is lowered at each site).
#[test]
fn a_shared_body_decides_as_one_lowered_at_every_call_site() {
    let extra = "define add(A: credits, B: credits): credits = A + B\n\
                 define triple: credits = add(toy.bar_credits, add(toy.bar_credits, add(toy.bar_credits, toy.bar_credits)))\n\
                 define busy_sum: credits = sum over P in busy_now() of P.worth\n\
                 query plus_busy(P: piece): credits = P.worth + busy_sum + add(P.worth, busy_sum)\n\
                 query three_sites: credits = plus_busy(first(pieces())) + plus_busy(first(others())) + plus_busy(first(rich))\n\
                 query rich_twice: credits = rich_worth + add(rich_worth, mean_worth) + sum over P in rich : P.busy of P.worth\n\
                 query fresh: credits = draw uniform(0, 100000)\n\
                 query fresh_pair: credits = fresh + fresh + add(fresh, fresh)\n";
    let srcs = sources(extra);
    let parsed = parse_all(&srcs);
    let forms: Vec<&ast::Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = binding::Binding::from_forms(forms.iter().copied());
    let ps = params();
    let names = [
        "triple",
        "three_sites",
        "rich_twice",
        "fresh_pair",
        "plus_busy",
    ];
    type Seen = (
        Vec<(String, Val, Val, usize)>,
        u32,
        u32,
        u64,
        Vec<(String, compile::QueryCost)>,
    );
    let run = |shared: bool| -> Seen {
        let session = shared.then(compile::Session::begin);
        let funcs: Vec<compile::Func> = names
            .iter()
            .map(|n| {
                compile::define(n, &b.defines[*n], &b, &TABLE, &ps)
                    .unwrap_or_else(|e| panic!("{n}: {e}"))
            })
            .collect();
        drop(session);
        let h = Toy {
            q: Some(QueryState::default()),
            seed: Some(11),
            ..Default::default()
        };
        h.q.as_ref().unwrap().begin(7);
        let mut out = Vec::new();
        for (n, f) in names.iter().zip(&funcs) {
            let args = if *n == "plus_busy" {
                vec![Val::Ent(PIECE, 4)]
            } else {
                Vec::new()
            };
            let mut fr = f.frame();
            let a = f
                .call_in(&mut fr, &h, &args)
                .unwrap_or_else(|e| panic!("{n}: {e:?}"));
            let again = f
                .call_in(&mut fr, &h, &args)
                .unwrap_or_else(|e| panic!("{n}: {e:?}"));
            out.push((n.to_string(), a, again, fr.slots.len()));
        }
        let (steps, _nanos, costs) = h.q.as_ref().unwrap().record();
        (out, h.pieces.get(), h.busy.get(), steps, costs)
    };
    let inline = run(false);
    let shared = run(true);
    assert_eq!(shared, inline);
    // (The draws: one value at both sites, as each site counts its own draws at a time.)
    let pair = &inline.0[3];
    assert!(matches!(pair.1, Val::Num(n) if n > 0), "{pair:?}");
    // add(10, add(10, add(10, 10))) of the bar's credits
    assert_eq!(
        inline.0[0].1,
        Val::Num(4 * params()["toy.bar_credits"] as i64 * MILLI)
    );
    assert!(
        inline.2 > 0
            && inline
                .4
                .iter()
                .any(|c| c.0 == "rich_worth" && c.1.calls > c.1.evals)
    );
}

/// A host's think cache (`compile::KeepHost`): a text query read in two frames of one phase (here two calls, each its
/// own frame, as two forms of a think) is evaluated once and both read its value, a live one too (the host gives the
/// cache only for a phase in which nothing changes); without it each frame evaluates its own. The values are the same
/// either way.
#[test]
fn a_think_cache_keeps_a_query_across_the_frames_of_a_phase() {
    let p = program("query rich_n: 1 = count(rich)\nquery busy_n: credits = busy_worth");
    let h = Toy::default();
    let four = |hh: &dyn Host| -> Vec<Val> {
        ["rich_n", "rich_n", "busy_n", "busy_n"]
            .iter()
            .map(|n| {
                p.defines[*n]
                    .call(hh, &[])
                    .unwrap_or_else(|f| panic!("{n}: {f:?}"))
            })
            .collect()
    };
    let plain = four(&h);
    assert_eq!((h.pieces.get(), h.busy.get()), (2, 2), "each frame its own");
    let cache = compile::ThinkCache::default();
    let kept = four(&compile::KeepHost {
        inner: &h,
        cache: &cache,
    });
    assert_eq!(kept, plain);
    assert_eq!((h.pieces.get(), h.busy.get()), (3, 3), "once for the phase");
    assert_eq!(plain[0], Val::Num(3 * MILLI));
}

/// A host whose facts version and state version a versioned think cache is keyed by, and which notes the classes its
/// reads touch (the binding query `others` reads the state, `pieces` neither).
struct VToy {
    pieces: Cell<u32>,
    others: Cell<u32>,
    since: Cell<u32>,
    marked: Cell<bool>,
    versions: Cell<(u64, u64)>,
    deps: std::cell::RefCell<Vec<u8>>,
    /// The evaluating form: an instance's (`own`) and which (`who`, 0 for a loop's own form); the binding query `mine`
    /// (id 2) answers for it (`DEP_FORM`) and counts its reads.
    own: Cell<bool>,
    who: Cell<i64>,
    mine: Cell<u32>,
}

impl Default for VToy {
    fn default() -> VToy {
        VToy {
            pieces: Cell::new(0),
            others: Cell::new(0),
            since: Cell::new(0),
            marked: Cell::new(false),
            versions: Cell::new((0, 0)),
            deps: std::cell::RefCell::new(Vec::new()),
            own: Cell::new(false),
            who: Cell::new(0),
            mine: Cell::new(0),
        }
    }
}

impl VToy {
    fn note(&self, bit: u8) {
        for f in self.deps.borrow_mut().iter_mut() {
            *f |= bit;
        }
    }
}

impl Host for VToy {
    fn query(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => {
                self.pieces.set(self.pieces.get() + 1);
                set(&[1, 2, 3])
            }
            1 => {
                self.others.set(self.others.get() + 1);
                self.note(DEP_STATE);
                set(&[4, 5])
            }
            2 => {
                self.mine.set(self.mine.get() + 1);
                self.note(DEP_FORM);
                set(&(1..=self.who.get() + 1).collect::<Vec<i64>>())
            }
            _ => Val::Num(0),
        })
    }
    fn instance_frame(&self) -> bool {
        self.own.get()
    }
    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        let Val::Ent(PIECE, i) = obj else {
            return Err(format!("no piece: {obj:?}"));
        };
        Ok(match id {
            0 => Val::Num(i * 10 * MILLI),
            _ => Val::Bool(i % 2 == 0),
        })
    }
    fn fact(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        self.note(DEP_FACTS);
        Ok(Val::Bool(self.marked.get()))
    }
    fn fact_since(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        self.since.set(self.since.get() + 1);
        self.note(DEP_FACTS);
        Ok(Val::Num(if self.marked.get() { 5 * MILLI } else { 0 }))
    }
    fn now(&self) -> i64 {
        7
    }
    not_asked!(instance);
    fn cache_versions(&self) -> Option<(u64, u64)> {
        Some(self.versions.get())
    }
    fn dep_begin(&self) {
        self.deps.borrow_mut().push(0);
    }
    fn dep_end(&self) -> u8 {
        self.deps.borrow_mut().pop().unwrap_or(DEP_ALL)
    }
    fn dep_note(&self, mask: u8) {
        self.note(mask);
    }
}

static VTABLE: HostTable = HostTable {
    queries: &[("pieces", 0), ("others", 1), ("mine", 2)],
    fields: &[("piece", "worth", 0), ("piece", "busy", 1)],
    facts: &[("marked", 0)],
    actions: &[],
    kinds: &["piece", "player"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// A versioned think cache (`Host::cache_versions`): a zero-argument query is computed once for the think while the
/// classes it read stand still, a change of the marks (the facts version) re-evaluates only its readers, a change of
/// the state (the claims version) only its readers, and a query that read neither is kept across both. `$since` queries
/// are kept too; a drawing one never is.
#[test]
fn a_versioned_think_cache_re_evaluates_only_the_queries_that_read_the_change() {
    let vtext = "binding toy {\n  time steps 50 ms;\n  information hidden;\n  unit credits: value, cells: distance;\n  kind piece: asset { worth: credits; };\n  query pieces(): set(piece), others(): set(piece);\n  fact marked(piece);\n  param toy.*;\n  param toy.*_credits: number credits;\n  subset reads now, first, since;
  subset clauses query;\n}\n";
    let etext = "query marked_n: 1 = count({P in pieces() : marked(P)})\nquery other_n: 1 = count({P in others() : P.worth >= 0})\nquery rich_n: 1 = count({P in pieces() : P.worth >= 0})\nquery since_n: bool = count({P in pieces() : since(marked(P)) > 0}) > 0\nquery first_n: piece = first(pieces())";
    let vsrcs = vec![
        Source {
            path: "vtoy.tacl".into(),
            text: vtext.to_string(),
            first_line: 1,
        },
        Source {
            path: "extra.tacl".into(),
            text: etext.to_string(),
            first_line: 1,
        },
    ];
    let p = Program::compile(&vsrcs, &params(), &VTABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let h = VToy::default();
    let cache = compile::ThinkCache::default();
    let keep = compile::KeepHost {
        inner: &h,
        cache: &cache,
    };
    let call = |n: &str| {
        p.defines[n]
            .call(&keep, &[])
            .unwrap_or_else(|f| panic!("{n}: {f:?}"))
    };
    // No change: each query computed once.
    assert_eq!(call("marked_n"), Val::Num(0));
    assert_eq!(call("marked_n"), Val::Num(0));
    assert_eq!(h.pieces.get(), 1, "the marks reader computed once");
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    assert_eq!(h.others.get(), 1, "the state reader computed once");
    assert_eq!(call("since_n"), Val::Bool(false));
    assert_eq!(call("since_n"), Val::Bool(false));
    assert_eq!(
        h.since.get(),
        3,
        "the since reader computed once (one read a piece)"
    );
    assert_eq!(call("rich_n"), Val::Num(3 * MILLI));
    assert_eq!(h.pieces.get(), 3, "the reader of neither class computed");
    // A marks change: only its readers re-evaluate.
    h.marked.set(true);
    h.versions.set((1, 0));
    assert_eq!(call("marked_n"), Val::Num(3 * MILLI));
    assert_eq!(h.pieces.get(), 4, "the marks reader re-evaluated");
    assert_eq!(call("since_n"), Val::Bool(true));
    assert_eq!(h.since.get(), 6, "the since reader re-evaluated");
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    assert_eq!(
        h.others.get(),
        1,
        "the state reader kept across a marks change"
    );
    assert_eq!(call("rich_n"), Val::Num(3 * MILLI));
    assert_eq!(
        h.pieces.get(),
        5,
        "the reader of neither kept across a marks change"
    );
    // A claims (state) change: only its readers re-evaluate.
    h.versions.set((1, 1));
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    assert_eq!(h.others.get(), 2, "the state reader re-evaluated");
    assert_eq!(call("marked_n"), Val::Num(3 * MILLI));
    assert_eq!(
        h.pieces.get(),
        5,
        "the marks reader kept across a claims change"
    );
    assert_eq!(call("rich_n"), Val::Num(3 * MILLI));
    assert_eq!(
        h.pieces.get(),
        5,
        "the reader of neither kept across a claims change"
    );
}

/// The versioned toy's binding with `mine()`, the binding query that answers for the evaluating form.
const VTEXT_FORM: &str = "binding toy {\n  time steps 50 ms;\n  information hidden;\n  unit credits: value, cells: distance;\n  kind piece: asset { worth: credits; };\n  query pieces(): set(piece), others(): set(piece), mine(): set(piece);\n  fact marked(piece);\n  param toy.*;\n  param toy.*_credits: number credits;\n  subset reads now, first, since;\n  subset clauses query;\n}\n";

fn vprogram(etext: &str) -> (Program, binding::Binding) {
    let srcs = vec![
        Source {
            path: "vtoy.tacl".into(),
            text: VTEXT_FORM.to_string(),
            first_line: 1,
        },
        Source {
            path: "extra.tacl".into(),
            text: etext.to_string(),
            first_line: 1,
        },
    ];
    let p = Program::compile(&srcs, &params(), &VTABLE, 1).unwrap_or_else(|e| panic!("{e:?}"));
    let parsed = parse_all(&srcs);
    let forms: Vec<&ast::Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    (p, binding::Binding::from_forms(forms.iter().copied()))
}

/// A versioned think cache keeps a query whose only read of the form or moment is `since`, whatever its arguments: read
/// again with the same argument in another frame it is not computed again, with another argument it is, and a marks
/// change re-evaluates it.
#[test]
fn a_since_query_with_arguments_is_kept_by_the_versioned_think_cache() {
    let (p, b) = vprogram(
        "query since_of(P: piece): bool = count({Q in pieces() : Q = P and since(marked(Q)) > 0}) > 0",
    );
    assert!(b.reads_context("since_of"));
    assert_eq!(b.context_read_except("since_of", &|w| w == "since"), None);
    let h = VToy::default();
    let cache = compile::ThinkCache::default();
    let keep = compile::KeepHost {
        inner: &h,
        cache: &cache,
    };
    let call = |a: i64| {
        p.defines["since_of"]
            .call(&keep, &[Val::Ent(PIECE, a)])
            .unwrap_or_else(|f| panic!("{f:?}"))
    };
    assert_eq!(call(1), Val::Bool(false));
    assert_eq!(call(1), Val::Bool(false));
    assert_eq!(h.pieces.get(), 1, "computed once for the same argument");
    assert_eq!(call(2), Val::Bool(false));
    assert_eq!(h.pieces.get(), 2, "another argument: computed");
    // A mark set: the marks' counter moves, its readers re-evaluate.
    h.marked.set(true);
    h.versions.set((1, 0));
    assert_eq!(call(1), Val::Bool(true));
    assert_eq!(h.pieces.get(), 3, "re-evaluated after the marks changed");
    assert_eq!(call(1), Val::Bool(true));
    assert_eq!(h.pieces.get(), 3, "then kept again");
    // A claims change alone keeps it (it read the marks, not the state).
    h.versions.set((1, 1));
    assert_eq!(call(1), Val::Bool(true));
    assert_eq!(h.pieces.get(), 3, "kept across a claims change");
}

/// An instance's frame (`Host::instance_frame`) reads the versioned think cache: a value that read nothing of the form
/// is computed once for every frame, the instances' and the other forms'; a value that read the form (`DEP_FORM`, here
/// `mine()`) is never served to an instance from another frame nor kept from one, so each instance reads its own, and
/// the other forms keep theirs.
#[test]
fn an_instance_frame_shares_the_think_cache_except_the_values_that_read_its_form() {
    let (p, b) = vprogram(
        "query rich_n: 1 = count({P in pieces() : P.worth >= 0})\nquery other_n: 1 = count({P in others() : P.worth >= 0})\nquery mine_n: 1 = count({P in mine() : P.worth >= 0})",
    );
    // (`mine` is a binding query, no read of the form for the checker: the host notes it at run time)
    assert!(!b.reads_context("mine_n"));
    let h = VToy::default();
    let cache = compile::ThinkCache::default();
    let keep = compile::KeepHost {
        inner: &h,
        cache: &cache,
    };
    let call = |n: &str| {
        p.defines[n]
            .call(&keep, &[])
            .unwrap_or_else(|f| panic!("{n}: {f:?}"))
    };
    let at = |own: bool, who: i64| {
        h.own.set(own);
        h.who.set(who);
    };
    // A loop's own form computes both.
    at(false, 0);
    assert_eq!(call("rich_n"), Val::Num(3 * MILLI));
    assert_eq!(call("mine_n"), Val::Num(MILLI));
    assert_eq!((h.pieces.get(), h.mine.get()), (1, 1));
    // Instance 1: the world's value is served; the form's is its own.
    at(true, 1);
    assert_eq!(call("rich_n"), Val::Num(3 * MILLI));
    assert_eq!(
        h.pieces.get(),
        1,
        "the world's value served to the instance"
    );
    assert_eq!(call("mine_n"), Val::Num(2 * MILLI));
    assert_eq!(
        h.mine.get(),
        2,
        "the loop's value of its form not served to the instance"
    );
    assert_eq!(call("mine_n"), Val::Num(2 * MILLI));
    assert_eq!(h.mine.get(), 3, "nor kept from the instance");
    // Instance 2 reads its own.
    at(true, 2);
    assert_eq!(call("mine_n"), Val::Num(3 * MILLI));
    assert_eq!(h.mine.get(), 4);
    // An instance computes a world value first: the loop's form reads it.
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    at(false, 0);
    assert_eq!(call("other_n"), Val::Num(2 * MILLI));
    assert_eq!(
        h.others.get(),
        1,
        "kept from the instance for the other forms"
    );
    // The loop's own value of its form is still its own (the instances left it alone).
    assert_eq!(call("mine_n"), Val::Num(MILLI));
    assert_eq!(h.mine.get(), 4, "the loop's value kept as before");
}

/// What a think cache may keep: a query that reads nothing of the form or the moment evaluating it
/// (`Binding::reads_context`); one that draws does, and so does a query reading it.
#[test]
fn a_query_that_draws_reads_its_context_and_is_not_kept() {
    let srcs = sources(
        "query fresh: credits = draw uniform(0, 100000)\nquery fresh_n: credits = fresh\nquery rich_n: 1 = count(rich)",
    );
    let parsed = parse_all(&srcs);
    let forms: Vec<&ast::Form> = parsed.iter().filter_map(|p| p.form.as_ref().ok()).collect();
    let b = binding::Binding::from_forms(forms.iter().copied());
    assert!(b.reads_context("fresh"));
    assert!(b.reads_context("fresh_n"));
    assert!(!b.reads_context("rich_n"));
    assert!(!b.reads_context("busy_worth"));
}

// ---------------------------------------------------------------- `kept`

/// The toy binding's subset accepts `kept`.
const KEPT_SUBSET: &str = "binding toy {\n  subset clauses kept;\n}\n";

/// A query iterating nothing that calls three cached queries with its own parameter: about 50 steps a body.
fn kept_text(kept: bool) -> String {
    let k = if kept { " kept" } else { "" };
    format!(
        "{KEPT_SUBSET}query near(P: piece, K: piece): 1 = count({{Q in busy_now() : Q.worth = P.worth + K.worth}})\n\
         query near_all(P: piece): 1{k} = near(P, first(pieces())) + near(P, first(others())) + near(P, first(busy_now()))\n\
         query all_near: 1 = sum over P in pieces() of near_all(P)\n\
         query one_near: 1 = sum over P in pieces() of near_all(first(others()))\n"
    )
}

fn costs68(text: &str) -> Vec<String> {
    found(text, Sev::Warning)
        .into_iter()
        .chain(found(text, Sev::Error))
        .filter(|w| w.starts_with("check 68") && w.contains("costs about"))
        .collect()
}

/// Check 68 prices a `kept` query's body once per argument tuple its parameters' kinds allow (a piece: 16 at the design
/// load) and never above the inline price; inline, the same body is charged at every one of the reader's 1,000 visits
/// (ten times the budget, an error). Read with a fixed tuple inside an iteration, the body is charged once.
#[test]
fn check_68_prices_a_kept_query_once_per_tuple() {
    let inline = costs68(&kept_text(false));
    assert!(
        inline
            .iter()
            .any(|w| w.contains("`all_near`") && w.contains("ten times")),
        "{inline:?}"
    );
    // (a fixed tuple: its six cached reads once, the inline body's six calls at every visit)
    assert!(
        inline
            .iter()
            .any(|w| w.contains("`one_near`") && w.contains("above the budget")),
        "{inline:?}"
    );
    let kept = costs68(&kept_text(true));
    assert!(kept.is_empty(), "kept: {kept:?}");
    // No other finding: `kept` is in the subset, the program compiles.
    let errors = found(&kept_text(true), Sev::Error);
    assert!(errors.is_empty(), "{errors:?}");
    program(&kept_text(true));
}

/// `kept` with a draw is refused (one value per tuple where every call drew anew), on a query without parameters a
/// warning (kept for the think already), on a define a parse error (a define is inline by its meaning).
#[test]
fn kept_refuses_a_draw_and_says_nothing_without_parameters() {
    let e = found(
        &format!("{KEPT_SUBSET}query lucky(P: piece): bool kept = draw chance(0.5)\n"),
        Sev::Error,
    );
    assert!(
        e.iter()
            .any(|m| m.starts_with("check 68") && m.contains("draws")),
        "{e:?}"
    );
    let w = found(
        &format!("{KEPT_SUBSET}query n_pieces: 1 kept = count(pieces())\n"),
        Sev::Warning,
    );
    assert!(
        w.iter()
            .any(|m| m.starts_with("check 68") && m.contains("changes nothing")),
        "{w:?}"
    );
    let p = parse_all(&sources(&format!(
        "{KEPT_SUBSET}define twice(P: piece): credits kept = P.worth + P.worth\n"
    )));
    assert!(
        format!("{p:?}").contains("not one of a define form"),
        "a define is never kept"
    );
    // Outside a binding's subset `kept` is check 51's.
    let e = found(
        "query worth2(P: piece): credits kept = P.worth + P.worth\n",
        Sev::Error,
    );
    assert!(
        e.iter()
            .any(|m| m.starts_with("check 51") && m.contains("kept")),
        "{e:?}"
    );
}

/// At run time a `kept` query is evaluated once per argument tuple in a frame (its live read once per tuple), where
/// inline it runs at every call; the values are the same.
#[test]
fn vignette_kept_query_runs_once_per_tuple_and_gives_the_inline_value() {
    let text = |k: &str| {
        format!(
            "{KEPT_SUBSET}query busy_plus(P: piece): credits{k} = P.worth + P.worth * count(busy_now())\n\
             query three: credits = busy_plus(first(pieces())) + busy_plus(first(pieces())) + busy_plus(first(others()))\n"
        )
    };
    let run = |k: &str| {
        let p = program(&text(k));
        let h = Toy {
            q: Some(QueryState::default()),
            ..Default::default()
        };
        h.q.as_ref().unwrap().begin(1);
        let v = ask(&p, &h, "three");
        let evals =
            h.q.as_ref()
                .unwrap()
                .record()
                .2
                .iter()
                .find(|c| c.0 == "busy_plus")
                .map(|c| (c.1.calls, c.1.evals));
        (v, h.busy.get(), evals)
    };
    let (inline_v, inline_busy, _) = run("");
    let (kept_v, kept_busy, kept_evals) = run(" kept");
    assert_eq!(inline_v, kept_v);
    assert_eq!(inline_busy, 3, "inline: every call reads busy_now");
    assert_eq!(kept_busy, 2, "kept: one read per tuple (two pieces)");
    assert_eq!(kept_evals, Some((3, 2)));
}
