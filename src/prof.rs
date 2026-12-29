//! A time profile by name (the `prof` feature only; never in a release build): a host or the compiled forms open a
//! `Scope` around a piece of work (a form, a text query's evaluation, a binding query, a phase of a think); each scope's
//! calls, inclusive and self nanoseconds (self: less the scopes opened inside it) are summed per category and name, on
//! the thread that ran them. `take` reads and clears the sums. Nothing here changes a value: it only reads the clock.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

/// The sums of one name: calls, inclusive nanoseconds, self nanoseconds.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sum {
    pub calls: u64,
    pub incl: u64,
    pub own: u64,
}

thread_local! {
    static SUMS: RefCell<HashMap<u8, HashMap<Box<str>, Sum>>> = RefCell::new(HashMap::new());
    /// The open scopes' children's inclusive nanoseconds (the innermost last).
    static STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// An open scope: its category (a letter: `q` a text query, `b` a binding query, `f` a form, `p` a phase), its name and
/// its start. Dropped, it adds its time.
pub struct Scope<'a> {
    cat: u8,
    name: &'a str,
    t0: Instant,
}

impl<'a> Scope<'a> {
    pub fn new(cat: u8, name: &'a str) -> Scope<'a> {
        STACK.with(|s| s.borrow_mut().push(0));
        Scope {
            cat,
            name,
            t0: Instant::now(),
        }
    }
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        let incl = self.t0.elapsed().as_nanos() as u64;
        let child = STACK.with(|s| {
            let mut s = s.borrow_mut();
            let c = s.pop().unwrap_or(0);
            if let Some(p) = s.last_mut() {
                *p += incl;
            }
            c
        });
        SUMS.with(|m| {
            let mut m = m.borrow_mut();
            let by = m.entry(self.cat).or_default();
            let e = match by.get_mut(self.name) {
                Some(e) => e,
                None => by.entry(self.name.into()).or_default(),
            };
            e.calls += 1;
            e.incl += incl;
            e.own += incl.saturating_sub(child);
        });
    }
}

thread_local! {
    /// The text queries' (id, arguments) evaluated since `think_start`, and how deep inside repeated ones the thread
    /// is.
    static SEEN: RefCell<(std::collections::BTreeSet<(u32, Vec<crate::compile::Val>)>, u32)> =
        RefCell::new((std::collections::BTreeSet::new(), 0));
}

thread_local! {
    /// The text queries a think cache does not keep, with why (lowered inline, or the context read's chain).
    static UNKEPT: RefCell<std::collections::BTreeMap<String, String>> = RefCell::new(Default::default());
}

/// A call site of a text query the think cache will not keep, and why.
pub fn note_unkept(name: &str, why: String) {
    UNKEPT.with(|u| {
        u.borrow_mut().insert(name.to_string(), why);
    });
}

/// The text queries not kept, by name.
pub fn unkept() -> Vec<(String, String)> {
    UNKEPT.with(|u| {
        u.borrow()
            .iter()
            .map(|(a, b)| (a.clone(), b.clone()))
            .collect()
    })
}

/// A new think: the queries seen are forgotten.
pub fn think_start() {
    SEEN.with(|s| s.borrow_mut().0.clear());
}

/// A text query's evaluation starts: was the same (id, arguments) evaluated before in this think (by another form's
/// frame)? The outermost repeated evaluation's time is summed under category `d` by `repeat_end`.
pub fn repeat_begin(id: u32, args: &[crate::compile::Val]) -> bool {
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        let rep = !s.0.insert((id, args.to_vec()));
        if rep {
            s.1 += 1;
        }
        rep
    })
}

/// The end of an evaluation `repeat_begin` called repeated: its nanoseconds under `d` NAME when it was the outermost.
pub fn repeat_end(name: &str, nanos: u64) {
    let outer = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        s.1 -= 1;
        s.1 == 0
    });
    if outer {
        SUMS.with(|m| {
            let mut m = m.borrow_mut();
            let by = m.entry(b'd').or_default();
            let e = match by.get_mut(name) {
                Some(e) => e,
                None => by.entry(name.into()).or_default(),
            };
            e.calls += 1;
            e.incl += nanos;
            e.own += nanos;
        });
    }
}

/// The sums so far (category, name, sum), cleared.
pub fn take() -> Vec<(char, String, Sum)> {
    SUMS.with(|m| {
        let mut out = Vec::new();
        for (c, by) in m.borrow_mut().drain() {
            for (n, s) in by {
                out.push((c as char, n.into_string(), s));
            }
        }
        out
    })
}
