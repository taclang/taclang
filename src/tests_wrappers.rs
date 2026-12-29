//! The hosts the crate wraps around a host (`situ::LHost`, `respond::OHost`, `inputs::InputHost`, `compile::KeepHost`,
//! `probe::ProbeHost`) answer as the inner host does (`Host::inner`), except where each adds its own. Every method is
//! called through every wrapper and the inner host's answer must come back, so a method added to `Host` fails here
//! until its default asks the inner host.

use std::cell::Cell;
use std::collections::BTreeSet;

use super::compile::{DrawState, Host, KeepHost, QueryState, TaskRead, ThinkCache, Val};
use super::inputs::{InputHost, InputLog};
use super::probe::ProbeHost;
use super::respond::{OHost, States};
use super::situ::{AssessView, LHost};

/// A host whose every answer is its own: numbers from the ids, references to its own states.
struct Probe {
    states: States,
    qs: QueryState,
    view: QueryState,
    log: InputLog,
    draws: DrawState,
    kept: ThinkCache,
    recorder: super::probe::Probe,
    /// The calls of `dep_begin`, and the classes `dep_note` was given.
    begun: Cell<u32>,
    noted: Cell<u8>,
}

impl Probe {
    fn new() -> Probe {
        Probe {
            states: States::default(),
            qs: QueryState::default(),
            view: QueryState::default(),
            log: InputLog::new(4, 0),
            draws: DrawState::default(),
            kept: ThinkCache::default(),
            recorder: super::probe::Probe::new(Vec::new()),
            begun: Cell::new(0),
            noted: Cell::new(0),
        }
    }
}

impl Host for Probe {
    fn query(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(Val::Num(id as i64 + 100))
    }
    fn field(&self, _: &Val, id: u16) -> Result<Val, String> {
        Ok(Val::Num(id as i64 + 200))
    }
    fn fact(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(Val::Num(id as i64 + 300))
    }
    fn now(&self) -> i64 {
        77
    }
    fn instance(&self, goal: &str, _: &Val) -> (bool, Option<i64>) {
        (true, Some(goal.len() as i64))
    }
    fn scope(&self, name: &str) -> bool {
        name == "on"
    }
    fn fits(&self, mobility: Option<&str>, _: &[String], _: &Val, roster: bool) -> bool {
        mobility == Some("m") && roster
    }
    fn level(&self) -> Option<&'static str> {
        Some("high")
    }
    fn kind_value(&self, name: &str) -> Result<Val, String> {
        Ok(Val::Num(name.len() as i64 + 400))
    }
    fn assess_view(&self) -> Option<AssessView<'_>> {
        Some(AssessView {
            assessment: None,
            records: &[],
        })
    }
    fn table_states(&self) -> Option<&States> {
        Some(&self.states)
    }
    fn queries(&self) -> Option<&QueryState> {
        Some(&self.qs)
    }
    fn view_cache(&self) -> Option<&QueryState> {
        Some(&self.view)
    }
    fn think_cache(&self) -> Option<&ThinkCache> {
        Some(&self.kept)
    }
    fn inputs(&self) -> Option<&InputLog> {
        Some(&self.log)
    }
    fn probe(&self) -> Option<&super::probe::Probe> {
        Some(&self.recorder)
    }
    fn seed(&self) -> Option<u64> {
        Some(4242)
    }
    fn draws(&self) -> Option<&DrawState> {
        Some(&self.draws)
    }
    fn fact_since(&self, id: u16, _: &[Val]) -> Result<Val, String> {
        Ok(Val::Num(id as i64 + 500))
    }
    fn task(&self, _: TaskRead, loop_name: &str, _: Option<&Val>) -> Result<Val, String> {
        Ok(Val::Num(loop_name.len() as i64 + 600))
    }
    fn cache_versions(&self) -> Option<(u64, u64)> {
        Some((7, 9))
    }
    fn dep_begin(&self) {
        self.begun.set(self.begun.get() + 1);
    }
    fn dep_end(&self) -> u8 {
        3
    }
    fn dep_note(&self, mask: u8) {
        self.noted.set(self.noted.get() | mask);
    }
    fn instance_frame(&self) -> bool {
        true
    }
}

fn same<T>(a: Option<&T>, b: &T) -> bool {
    a.is_some_and(|a| std::ptr::eq(a, b))
}

/// Calls every method of `Host` on `w` and checks each against the probe `p`; `own` names the methods the wrapper
/// answers itself (not checked here). Returns the names of the methods called.
fn through(w: &dyn Host, p: &Probe, own: &[&str]) -> BTreeSet<&'static str> {
    let mut called = BTreeSet::new();
    let mut check = |name: &'static str, ok: bool| {
        called.insert(name);
        if !own.contains(&name) {
            assert!(ok, "`{name}` does not reach the inner host");
        }
    };
    check("inner", w.inner().is_some_and(|i| i.now() == 77));
    check("query", w.query(3, &[]) == Ok(Val::Num(103)));
    check("field", w.field(&Val::None, 3) == Ok(Val::Num(203)));
    check("fact", w.fact(3, &[]) == Ok(Val::Num(303)));
    check("now", w.now() == 77);
    check(
        "instance",
        w.instance("goal", &Val::None) == (true, Some(4)),
    );
    check("scope", w.scope("on") && !w.scope("off"));
    check(
        "fits",
        w.fits(Some("m"), &[], &Val::None, true) && !w.fits(None, &[], &Val::None, true),
    );
    check("level", w.level() == Some("high"));
    check("kind_value", w.kind_value("abc") == Ok(Val::Num(403)));
    check(
        "assess_view",
        w.assess_view()
            .is_some_and(|l| l.records.is_empty() && l.assessment.is_none()),
    );
    check("table_states", same(w.table_states(), &p.states));
    check("queries", same(w.queries(), &p.qs));
    check("view_cache", same(w.view_cache(), &p.view));
    check("think_cache", same(w.think_cache(), &p.kept));
    check("inputs", same(w.inputs(), &p.log));
    check("probe", same(w.probe(), &p.recorder));
    check("seed", w.seed() == Some(4242));
    check("draws", same(w.draws(), &p.draws));
    check("fact_since", w.fact_since(3, &[]) == Ok(Val::Num(503)));
    check(
        "task",
        w.task(TaskRead::Live, "abc", None) == Ok(Val::Num(603)),
    );
    check("cache_versions", w.cache_versions() == Some((7, 9)));
    let begun = p.begun.get();
    w.dep_begin();
    check("dep_begin", p.begun.get() == begun + 1);
    check("dep_end", w.dep_end() == 3);
    p.noted.set(0);
    w.dep_note(1);
    check("dep_note", p.noted.get() == 1);
    check("instance_frame", w.instance_frame());
    called
}

/// The names of the methods declared in the block of `src` that starts with `head` (up to its closing `}` at column 0).
fn methods(src: &str, head: &str) -> BTreeSet<String> {
    let start = src.find(head).unwrap_or_else(|| panic!("no `{head}`"));
    let body = &src[start..];
    let end = body.find("\n}\n").expect("the block's end");
    body[..end]
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("fn "))
        .map(|l| l.split(['(', '<']).next().unwrap_or("").to_string())
        .collect()
}

#[test]
fn every_wrapper_passes_every_host_method_through() {
    let p = Probe::new();
    let states = States::default();
    let log = InputLog::new(4, 0);
    let lh = LHost {
        inner: &p,
        assessment: None,
        records: Vec::new(),
    };
    let oh = OHost {
        inner: &p,
        states: &states,
    };
    let ih = InputHost {
        inner: &p,
        log: &log,
    };
    let kept = ThinkCache::default();
    let kh = KeepHost {
        inner: &p,
        cache: &kept,
    };
    let ph = ProbeHost::new(&p, Vec::new());
    let trait_methods = methods(include_str!("compile.rs"), "pub trait Host {");
    // A logged evaluation reads no think cache: it evaluates its queries itself, so its log names them. A recorded
    // one the same, with a query state of its own and its own recorder.
    for (w, own) in [
        (&lh as &dyn Host, &["assess_view"][..]),
        (&oh, &["table_states"][..]),
        (&ih, &["inputs", "think_cache", "cache_versions"][..]),
        (&kh, &["think_cache"][..]),
        (
            &ph,
            &[
                "queries",
                "view_cache",
                "think_cache",
                "cache_versions",
                "inputs",
                "probe",
            ][..],
        ),
    ] {
        let called: BTreeSet<String> = through(w, &p, own).into_iter().map(String::from).collect();
        assert_eq!(
            called, trait_methods,
            "this test calls every method of `Host`"
        );
    }
    // Each wrapper's own answer is its own.
    assert!(oh.table_states().is_some_and(|s| std::ptr::eq(s, &states)));
    assert!(ih.inputs().is_some_and(|l| std::ptr::eq(l, &log)));
    assert!(ih.think_cache().is_none());
    assert!(ih.cache_versions().is_none());
    assert!(kh.think_cache().is_some_and(|c| std::ptr::eq(c, &kept)));
    assert!(ph.probe().is_some_and(|r| std::ptr::eq(r, ph.tree())));
    assert!(ph.think_cache().is_none());
    assert!(ph.cache_versions().is_none());
    assert!(ph.inputs().is_none());
}
