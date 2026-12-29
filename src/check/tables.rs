//! Response tables in the checker: band sets (check 61), response tables and their rows (checks 60 and 62),
//! ranking policies (check 63), the subset's filter (a binding's own table checked, a shared one filtered), the
//! uses `takes T`, `propose from T`, `choose P from T` (check 63) and the reads `band`, `matched`, `fit`, `rank`.
//!
//! Where a table lives (docs/REFERENCE.md, "Response tables"): a band set, a table or a policy is a declaration.
//! In a `binding` form (a game's binding, or a strategy's text adding a `binding` fragment of its own) it is the binding's
//! own: a row outside the subset is an error (check 60). In a `pattern` form without parameters (a shared pattern) it
//! is shared: its rows outside the subset are dropped for this binding and listed by `dropped_rows`.

use super::*;

/// The fixed inputs of a policy's considerations: a policy ranks, it does not read the world.
pub const RANK_INPUTS: [&str; 8] = [
    "fit",
    "gain",
    "cost",
    "gain_per_cost",
    "specificity",
    "units",
    "orders",
    "authority",
];
/// The core terms of response tables: a subset lists the ones it accepts among its reads.
pub const TERMS: [&str; 4] = ["band", "matched", "fit", "rank"];
/// The most cells a `complete` table's check enumerates; above it the table's completeness is not checked.
pub const CHECK_CELLS: usize = 4096;

/// The first literal number other than 0 and 1 in `e` (every number in a row is a parameter).
fn first_literal(e: &Expr) -> Option<String> {
    if let Expr::Num { text, .. } = e {
        if text != "0" && text != "1" {
            return Some(text.clone());
        }
    }
    e.children().into_iter().find_map(first_literal)
}

/// Is `e` a parameter (`section.key`, with an optional unit)?
fn is_param(e: &Expr) -> bool {
    matches!(e, Expr::Path { parts, .. } if parts.len() >= 2)
}

/// What a band set reads: the metric read and, for a trend, its window.
pub fn band_read(of: &Expr) -> (Option<&Expr>, Option<&Expr>) {
    match of {
        Expr::Call { name, args, .. } if name == "trend" && args.len() == 2 => {
            (Some(&args[0].e), Some(&args[1].e))
        }
        Expr::Call { .. } => (Some(of), None),
        _ => (None, None),
    }
}

/// A key's band names as a row may name them (cuts and ranges: the declared bands; exact: the enum's values).
fn band_names(b: &Binding, bs: &BandSetDecl, enum_of: Option<&String>) -> Vec<String> {
    match &bs.shape {
        BandShape::Exact => enum_of
            .and_then(|e| b.enums.get(e))
            .cloned()
            .unwrap_or_default(),
        _ => bs.names(),
    }
}

/// A row's keys as a cell pattern: per key of the table, its match (`Any` where the row leaves the key out).
fn row_pattern(t: &ResponsesDecl, r: &RowDecl) -> Vec<KeyMatch> {
    t.keys
        .iter()
        .map(|(k, _, _)| {
            r.when
                .iter()
                .find(|w| &w.0 == k)
                .map_or(KeyMatch::Any, |w| w.1.clone())
        })
        .collect()
}

fn covers(m: &KeyMatch, band: &str) -> bool {
    match m {
        KeyMatch::Any => true,
        KeyMatch::Is(b) => b == band,
        KeyMatch::In(bs) => bs.iter().any(|b| b == band),
        KeyMatch::Unknown => false,
    }
}

/// A response as the messages and the record name it (`fall_back(...)`, `goal G(...)`, `plan hold(...)`, `escalate`).
pub fn response_text(r: &Response) -> String {
    match r {
        Response::Action(Action::Call { name, .. }) => format!("{name}(...)"),
        Response::Action(a) => format!("{a:?}")
            .split_whitespace()
            .next()
            .unwrap_or("an action")
            .to_lowercase(),
        Response::Goal { name, .. } => format!("goal {name}(...)"),
        Response::Plan(p) => format!("plan {}(...)", p.verb),
        Response::Escalate(x) => format!("escalate to {}", x.to),
    }
}

/// Runs `f` on a checker that has nothing of a context but the binding, with `s` a situation.
fn over_s<T>(b: &Binding, f: impl FnOnce(&mut Ck) -> T) -> T {
    let none = BTreeSet::new();
    let events = BTreeMap::new();
    let loops = BTreeMap::new();
    let cx = Ctx {
        b,
        forms: &none,
        tasks: &none,
        params: &[],
        events: &events,
        acting_max: 1,
        loops: &loops,
        all: &[],
        host: &super::super::compile::HostTable::EMPTY,
    };
    let mut k = Ck {
        vars: vec![("s".into(), Ty::Kind("situation".into()))],
        units_claim: true,
        ..Ck::new(&cx)
    };
    f(&mut k)
}

/// The parts of a response that lie outside a binding's subset (check 51's messages, each one finding), with `s` a
/// situation: empty when the binding supports the whole response. Only check 51's findings are kept, so a name the
/// checker would refuse for another reason does not drop a row.
pub fn outside(b: &Binding, r: &Response) -> Vec<String> {
    over_s(b, |k| k.response(r, false, "", ""))
}

/// The type of `e` over a situation `s`.
fn type_over_s(b: &Binding, e: &Expr) -> Ty {
    over_s(b, |k| k.expr(e))
}

/// The enum an exact key reads (`None`: the read is of no enum of the binding).
pub fn exact_enum(b: &Binding, of: &Expr) -> Option<String> {
    match type_over_s(b, of) {
        Ty::Kind(k) if b.enums.contains_key(&k) => Some(k),
        _ => None,
    }
}

/// A row's cost's dimension (the runtime normalises a value by the stakes, a time by the window ahead).
pub fn cost_dim(b: &Binding, e: &Expr) -> Option<Dim> {
    match type_over_s(b, e) {
        Ty::Num(d) => d,
        _ => None,
    }
}

impl Ck<'_> {
    /// A response-table declaration of a binding (`shared`: of a shared pattern).
    pub(super) fn tables_decl(&mut self, d: &Decl, line: u32, shared: bool) {
        match d {
            Decl::Bands(b) => {
                self.subset_feature("clauses", "bands", line);
                self.bandset_decl(b, line);
            }
            Decl::Responses(t) => {
                self.subset_feature("clauses", "responses", line);
                self.table_decl(t, line, shared);
            }
            Decl::Policy(p) => {
                self.subset_feature("clauses", "policy", line);
                self.policy_decl(p, line);
            }
            _ => {}
        }
    }

    /// Every situation kind the texts may name: the binding's, and the library's where it has no subset.
    fn all_kinds(&self) -> Vec<SituationDecl> {
        let b = self.cx.b;
        let mut m: BTreeMap<String, SituationDecl> = b
            .situations
            .iter()
            .map(|(k, v)| (k.clone(), v.0.clone()))
            .collect();
        if b.subset.is_none() {
            for (k, v) in &assess::assess_library().situations {
                m.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        m.into_values().collect()
    }

    /// Is kind `k` the kind `of` or nested in it?
    fn within_kind(&self, k: &str, of: &str) -> bool {
        let mut cur = Some(k.to_string());
        let mut n = 0;
        while let Some(c) = cur {
            if c == of {
                return true;
            }
            cur = self.kind_decl(&c).and_then(|d| d.parent);
            n += 1;
            if n > 16 {
                break;
            }
        }
        false
    }

    /// Does the binding support metric `m` on kind `k` (a support line with no arguments, or one naming `k`; any line for
    /// a metric with no situation; no subset: the whole language)?
    fn supports_on(&self, m: &str, k: &str) -> bool {
        let b = self.cx.b;
        if b.subset.is_none() {
            return true;
        }
        let situated = self
            .metric_decl(m)
            .is_some_and(|d| d.params.first().is_some_and(|p| p.1 == "situation"));
        b.metric_support.iter().any(|(l, _)| {
            l.name == m
                && (!situated
                    || match l.args.as_ref().and_then(|a| a.first()) {
                        None => true,
                        Some(Expr::Path { parts, .. }) => {
                            parts.len() == 1
                                && (parts[0] == k || self.kind_decl(&parts[0]).is_none())
                        }
                        Some(_) => true,
                    })
        })
    }

    /// Does a loop record kind `k`?
    fn recorded(&self, k: &str) -> bool {
        self.cx.all.iter().any(|f| f.clauses.iter().any(|c| matches!(&c.c, C::Block(_, items) if items.iter().any(|i| matches!(i, LoopItem::Record { kinds, .. } if kinds.iter().any(|x| x == k))))))
    }

    /// A band set's metric read, and the read's enum for an exact key (`s` bound).
    fn band_meta(&mut self, bs: &BandSetDecl) -> (Option<MetricDecl>, Option<String>) {
        self.vars.push(("s".into(), Ty::Kind("situation".into())));
        let r = match &bs.shape {
            BandShape::Exact => {
                let mut quiet = Ck {
                    vars: self.vars.clone(),
                    ..Ck::new(self.cx)
                };
                let t = quiet.expr(&bs.of);
                (
                    None,
                    match t {
                        Ty::Kind(k) if self.cx.b.enums.contains_key(&k) => Some(k),
                        _ => None,
                    },
                )
            }
            _ => {
                let (m, _) = band_read(&bs.of);
                (
                    m.and_then(|m| {
                        if let Expr::Call { name, args, .. } = m {
                            if self.std_of(m).is_some() || args.is_empty() {
                                self.metric_decl(name)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }),
                    None,
                )
            }
        };
        self.vars.pop();
        r
    }

    // ------------------------------------------------------------------ check 61: band sets

    fn bandset_decl(&mut self, bs: &BandSetDecl, line: u32) {
        self.vars.push(("s".into(), Ty::Kind("situation".into())));
        let Some((mty, mname, margs, trend)) = self.band_reading(bs, line) else {
            self.vars.pop();
            return;
        };
        let ratio = !trend && mty == StdType::Ratio;
        let (unit, widths) = self.band_shape(bs, line, &mty, mname, trend);
        self.band_hysteresis(bs, ratio, &unit, &widths);
        self.band_hold(bs);
        self.band_need(bs, line, mname, margs);
        if reads_seen(&bs.of) && bs.hysteresis.is_none() && bs.hold.is_none() {
            self.check_warn(line, 61, format!("the band set `{}` reads `seen` with neither hysteresis nor hold: its band can flap with every sighting (check 2)", bs.name));
        }
        self.vars.pop();
    }

    /// What a band set reads: the metric's type, name and arguments, and whether it bands a trend. None where there
    /// is nothing more to check: an exact key, or no declared metric.
    fn band_reading<'d>(
        &mut self,
        bs: &'d BandSetDecl,
        line: u32,
    ) -> Option<(StdType, &'d str, &'d [Arg], bool)> {
        let b = self.cx.b;
        if let BandShape::Exact = &bs.shape {
            let t = self.expr(&bs.of);
            if !matches!(&t, Ty::Kind(k) if b.enums.contains_key(k)) && t != Ty::Unknown {
                self.check_err(line, 61, format!("the exact key `{}` reads {}: an exact key reads an enum of the binding (`enum E {{ ... }}`), matched by its values", bs.name, t.text()));
            }
            return None;
        }
        let (m, window) = band_read(&bs.of);
        match (m, window) {
            (Some(m), Some(w)) => {
                self.expr(m);
                self.want_time(w, "a trend band's window");
                self.subset_feature("reads", "trend", line);
            }
            (Some(m), None) => {
                self.expr(m);
            }
            _ => {
                self.expr(&bs.of);
            }
        }
        let Some(mty) = m.and_then(|m| self.std_of(m)) else {
            self.check_err(line, 61, format!("a key over an undeclared metric: the band set `{}` reads no metric (`m(s, ...)` of a `metric` declaration, or `trend(m(s, ...), d)`)", bs.name));
            return None;
        };
        let Some(Expr::Call {
            name: mname,
            args: margs,
            ..
        }) = m
        else {
            unreachable!("a metric read is a call")
        };
        if !margs.first().is_some_and(|a| a.e.is_word("s")) {
            self.check_err(line, 61, format!("the band set `{}` reads `{mname}` of `s`, the table's situation (`{mname}(s, ...)`)", bs.name));
        }
        Some((mty, mname, margs, window.is_some()))
    }

    /// The value a cut reads where it is a parameter.
    fn cut_value(&self, e: &Expr) -> Option<f64> {
        if let Expr::Path { parts, .. } = e {
            self.param_value(parts)
        } else {
            None
        }
    }

    /// A band set's shape: the type it is written in and its cuts or ranges, in order. The unit of its reading and
    /// the bands of known width.
    fn band_shape(
        &mut self,
        bs: &BandSetDecl,
        line: u32,
        mty: &StdType,
        mname: &str,
        trend: bool,
    ) -> (Ty, Vec<(String, f64, f64)>) {
        // The type the cuts are written in: the metric's, or for a trend the metric's per second.
        let unit = match (trend, self.std_ty(mty)) {
            (true, Ty::Num(Some(d))) => Ty::Num(Some(d.mul(&Dim::of("time"), -1))),
            (_, t) => t,
        };
        let declared = bs.ty.as_ref().map(|t| self.std_ty(t));
        let type_ok = match (&bs.ty, trend) {
            (Some(StdType::Rate(_)), true) => declared.as_ref() == Some(&unit),
            (Some(_), true) => false,
            (Some(t), false) => t.name() == mty.name() && declared.as_ref() == Some(&unit),
            (None, _) => true,
        };
        if !type_ok {
            let want = if trend {
                format!("rate (a {} per time)", mty.name())
            } else {
                mty.name().to_string()
            };
            self.check_err(line, 61, format!("a band in the wrong type: the band set `{}` is written in {}, its read `{mname}` is a {want}", bs.name, bs.ty.as_ref().map_or("no type", |t| t.name())));
        }
        let share = !trend && *mty == StdType::Share;
        // One bound (a cut, a range's end): a parameter of the type, a share within 0 to 1.
        let bound = |k: &mut Self, e: &Expr, what: &str| {
            if !is_param(e) {
                k.check_err(e.line(), 61, format!("a band in the wrong type: the band set `{}`'s {what} is a literal; a cut is a parameter", bs.name));
            }
            let t = k.expr(e);
            if let (Ty::Num(Some(a)), Ty::Num(Some(g))) = (&unit, &t) {
                if a != g {
                    k.check_err(e.line(), 61, format!("a band in the wrong type: the band set `{}`'s {what} is in {}, its reading in {}", bs.name, g.text(), a.text()));
                }
            }
            if share {
                if let Some(v) = k.cut_value(e) {
                    if !(0.0..=1.0).contains(&v) {
                        k.check_err(e.line(), 61, format!("a band in the wrong type: the band set `{}`'s {what} is {v}, a share lies within 0 to 1", bs.name));
                    }
                }
            }
        };
        let mut widths: Vec<(String, f64, f64)> = Vec::new();
        match &bs.shape {
            BandShape::Cuts { names, cuts } => {
                let mut seen = BTreeSet::new();
                for n in names {
                    if !seen.insert(n) || n == "unknown" {
                        self.check_err(line, 61, format!("the band set `{}` names the band `{n}` twice, or names the reserved band `unknown`", bs.name));
                    }
                }
                for c in cuts {
                    bound(self, c, "cut");
                }
                let vs: Vec<Option<f64>> = cuts.iter().map(|c| self.cut_value(c)).collect();
                for i in 1..vs.len() {
                    if let (Some(a), Some(z)) = (vs[i - 1], vs[i]) {
                        if a > z {
                            self.check_err(line, 61, format!("the band set `{}`'s cuts are out of rising order ({a} before {z})", bs.name));
                        } else if a == z {
                            self.check_warn(
                                line,
                                61,
                                format!(
                                    "the band `{}` of `{}` is empty: its cuts are equal ({a})",
                                    names[i], bs.name
                                ),
                            );
                        } else {
                            widths.push((names[i].clone(), a, z));
                        }
                    }
                }
            }
            BandShape::Ranges { ranges, overlap } => {
                for r in ranges {
                    for e in r.lo.iter().chain(r.hi.iter()) {
                        bound(self, e, &format!("range `{}`'s bound", r.name));
                    }
                }
                let mut known: Vec<(String, f64, f64)> = Vec::new();
                for r in ranges {
                    let lo = match &r.lo {
                        Some(e) => self.cut_value(e),
                        None => Some(f64::NEG_INFINITY),
                    };
                    let hi = match &r.hi {
                        Some(e) => self.cut_value(e),
                        None => Some(f64::INFINITY),
                    };
                    if let (Some(lo), Some(hi)) = (lo, hi) {
                        known.push((r.name.clone(), lo, hi));
                        if lo.is_finite() && hi.is_finite() {
                            widths.push((r.name.clone(), lo, hi));
                        }
                    }
                }
                let mut overlaps = None;
                for i in 0..known.len() {
                    for j in i + 1..known.len() {
                        if known[i].1 < known[j].2 && known[j].1 < known[i].2 {
                            overlaps.get_or_insert((known[i].0.clone(), known[j].0.clone()));
                        }
                    }
                }
                if let (Some((a, z)), None) = (&overlaps, overlap) {
                    self.check_err(line, 61, format!("the band set `{}`'s ranges `{a}` and `{z}` overlap without a tie rule (`overlap first` or `overlap narrowest`)", bs.name));
                }
                known.sort_by(|a, z| a.1.total_cmp(&z.1));
                let mut reach = known.first().map_or(f64::NEG_INFINITY, |k| k.2);
                for k in known.iter().skip(1) {
                    if k.1 > reach {
                        self.check_warn(line, 61, format!("the band set `{}` leaves a gap below `{}` ({reach} to {}): a reading in it is `unknown`", bs.name, k.0, k.1));
                    }
                    reach = reach.max(k.2);
                }
            }
            BandShape::Exact => {}
        }
        (unit, widths)
    }

    /// Hysteresis: in the type (a ratio's a factor of at least 1); wider than a band, a warning.
    fn band_hysteresis(
        &mut self,
        bs: &BandSetDecl,
        ratio: bool,
        unit: &Ty,
        widths: &[(String, f64, f64)],
    ) {
        if let Some(h) = &bs.hysteresis {
            if !is_param(h) {
                self.check_err(
                    h.line(),
                    61,
                    format!(
                        "the band set `{}`'s hysteresis is a literal: it is a parameter",
                        bs.name
                    ),
                );
            }
            let t = self.expr(h);
            let want = if ratio {
                Ty::Num(Some(Dim::none()))
            } else {
                unit.clone()
            };
            if let (Ty::Num(Some(a)), Ty::Num(Some(g))) = (&want, &t) {
                if a != g {
                    self.check_err(h.line(), 61, format!("a band in the wrong type: the band set `{}`'s hysteresis is in {}, it is in {}{}", bs.name, g.text(), a.text(), if ratio { " (a ratio's hysteresis is a factor)" } else { "" }));
                }
            }
            if let Some(hv) = self.cut_value(h) {
                if ratio && hv < 1.0 {
                    self.check_err(h.line(), 61, format!("a band in the wrong type: the band set `{}`'s hysteresis is {hv}, a ratio's hysteresis is a factor of at least 1", bs.name));
                }
                for (n, lo, hi) in widths {
                    let wider = if ratio {
                        *lo > 0.0 && lo * hv >= *hi
                    } else {
                        hv >= hi - lo
                    };
                    if wider {
                        self.check_warn(h.line(), 61, format!("the band set `{}`'s hysteresis is wider than the band `{n}`: it can be held, but never entered from its far side", bs.name));
                    }
                }
            }
        }
    }

    /// A band set's hold: a time, a parameter.
    fn band_hold(&mut self, bs: &BandSetDecl) {
        if let Some(d) = &bs.hold {
            if !is_param(d) {
                self.check_err(
                    d.line(),
                    61,
                    format!(
                        "the band set `{}`'s hold is a literal: it is a parameter",
                        bs.name
                    ),
                );
            }
            self.want_time(d, "a band set's hold");
        }
    }

    /// A band set's `need`: its confidence a parameter; one over the opponent's members names it.
    fn band_need(&mut self, bs: &BandSetDecl, line: u32, mname: &str, margs: &[Arg]) {
        if let Some((_, Some(c))) = &bs.need {
            if !is_param(c) {
                self.check_err(
                    c.line(),
                    61,
                    format!(
                        "the band set `{}`'s confidence is a literal: it is a parameter",
                        bs.name
                    ),
                );
            }
            let t = self.expr(c);
            self.want_num(&t, c.line(), "a band set's confidence");
        }
        // A band set over the opponent's members names its reading requirement (as check 55 asks a metric read for its
        // tier).
        if let Some(md) = self.metric_decl(mname) {
            let pi = md.params.iter().position(|p| p.1 == "player");
            let tiered = md.params.iter().any(|p| p.1 == "tier");
            let own = pi
                .and_then(|i| margs.get(i))
                .is_some_and(|a| a.e.is_word("self"));
            if tiered && pi.is_some() && !own && bs.need.is_none() {
                self.check_err(line, 61, format!("the band set `{}` reads the opponent's members: name its reading requirement (`need at least T [confidence c]`)", bs.name));
            }
        }
    }

    // ------------------------------------------------------------------ checks 60, 62: tables and rows

    fn table_decl(&mut self, t: &ResponsesDecl, line: u32, shared: bool) {
        let b = self.cx.b;
        let Some(kd) = self.kind_decl(&t.kind) else {
            self.check_err(
                line,
                62,
                format!(
                    "`responses {} for {}`: no situation kind `{}`",
                    t.name, t.kind, t.kind
                ),
            );
            return;
        };
        let root = kd.parent.is_none();
        let cols = self.table_columns(t);
        self.vars.push(("s".into(), Ty::Kind("situation".into())));
        let takers: Vec<&Form> = self
            .cx
            .all
            .iter()
            .copied()
            .filter(|f| {
                f.clauses
                    .iter()
                    .any(|c| matches!(&c.c, C::Takes { table, .. } if *table == t.name))
            })
            .collect();
        let mut kept = 0;
        for r in &t.rows {
            kept += usize::from(self.table_row(t, r, &cols, &takers, root, shared));
        }
        self.table_otherwise(t, root, shared);
        if shared && !t.rows.is_empty() && kept == 0 {
            self.check_warn(line, 60, format!("the shared table `{}` is left with no row for {}: every row responds outside its subset", t.name, b.label()));
        }
        self.table_coverage(t, &cols, line);
        self.table_policy(t, &takers, line);
        self.vars.pop();
    }

    /// The keys (the columns): each a band set, its metric supported on the table's kind (check 61).
    fn table_columns(&mut self, t: &ResponsesDecl) -> Vec<(String, Option<Vec<String>>)> {
        let b = self.cx.b;
        let mut cols: Vec<(String, Option<Vec<String>>)> = Vec::new();
        for (k, bs, kl) in &t.keys {
            if cols.iter().any(|c| &c.0 == k) {
                self.check_err(
                    *kl,
                    62,
                    format!("the table `{}` declares the key `{k}` twice", t.name),
                );
            }
            let Some((bd, _, _)) = b.bands.get(bs) else {
                self.check_err(
                    *kl,
                    62,
                    format!(
                        "the key `{k}` of `{}` names no band set `{bs}` (`bands {bs} of ...`)",
                        t.name
                    ),
                );
                cols.push((k.clone(), None));
                continue;
            };
            let (md, en) = self.band_meta(bd);
            if let Some(md) = &md {
                if !self.supports_on(&md.name, &t.kind) {
                    self.check_err(*kl, 61, format!("a key over an undeclared metric: the band set `{bs}` reads `{}`, which {} does not support on `{}` (no `metric {}` line covering it)", md.name, b.label(), t.kind, md.name));
                }
                if band_read(&bd.of).1.is_some() && !self.recorded(&t.kind) {
                    self.check_err(*kl, 61, format!("the band set `{bs}` bands a trend, but no loop records `{}` (`record {} every ...`)", t.kind, t.kind));
                }
            }
            cols.push((k.clone(), Some(band_names(b, bd, en.as_ref()))));
        }
        cols
    }

    /// One row: its keys and bands, its response, its conditions, numbers and claims. True where the binding's subset
    /// holds its response.
    fn table_row(
        &mut self,
        t: &ResponsesDecl,
        r: &RowDecl,
        cols: &[(String, Option<Vec<String>>)],
        takers: &[&Form],
        root: bool,
        shared: bool,
    ) -> bool {
        let b = self.cx.b;
        let mut kept = false;
        let mut named = BTreeSet::new();
        for (k, m) in &r.when {
            if !named.insert(k.clone()) {
                self.check_err(
                    r.line,
                    62,
                    format!("the row `{}` names the key `{k}` twice", r.name),
                );
            }
            let Some((_, names)) = cols.iter().find(|c| &c.0 == k) else {
                self.check_err(
                    r.line,
                    62,
                    format!(
                        "the row `{}`: `{k}` is no key of `{}` (its keys: {})",
                        r.name,
                        t.name,
                        list(t.keys.iter().map(|x| x.0.clone()))
                    ),
                );
                continue;
            };
            let Some(names) = names else { continue };
            let bs = t
                .keys
                .iter()
                .find(|x| &x.0 == k)
                .map(|x| x.1.clone())
                .unwrap_or_default();
            let asked: Vec<&String> = match m {
                KeyMatch::Is(x) => vec![x],
                KeyMatch::In(xs) => xs.iter().collect(),
                _ => Vec::new(),
            };
            for x in asked {
                if !names.contains(x) {
                    self.check_err(r.line, 62, format!("the row `{}`: `{k} is {x}`: the band set `{bs}` has no band `{x}` (its bands: {})", r.name, list(names.iter().cloned())));
                }
            }
        }
        // The response: outside the subset an error of a binding's own table (check 60), a dropped row of a shared one.
        let out = self.response(&r.respond, root, &t.name, &r.name);
        if out.is_empty() {
            kept = true;
        } else if shared {
            self.dropped
                .push((t.name.clone(), r.name.clone(), r.line, out.join("; ")));
        } else {
            for m in out {
                self.check_err(r.line, 60, format!("the row `{}` of the response table `{}` responds with {}, which {} does not support: {m}; drop the row, or extend the binding's subset where its mechanics allow it", r.name, t.name, response_text(&r.respond), b.label()));
            }
        }
        if r.respond.is_escalate() && r.authority == "own" {
            self.check_err(
                r.line,
                62,
                format!(
                    "the row `{}` escalates: an `escalate` row is of `authority parent`",
                    r.name
                ),
            );
        }
        if let Some(c) = &r.cond {
            let ct = self.expr(c);
            self.want_bool(&ct, c.line(), "a row's `if`");
        }
        if let Some(c) = &r.cost {
            let ct = self.expr(c);
            self.want_num(&ct, c.line(), "a row's cost");
        }
        for e in &r.effects {
            self.row_effect(t, r, e);
        }
        // Every number in a row is a parameter.
        let mut exprs: Vec<&Expr> = r.cond.iter().chain(r.cost.iter()).collect();
        for e in &r.effects {
            exprs.extend([&e.metric, &e.becomes].into_iter().chain(e.within.iter()));
        }
        if let Response::Action(Action::Call { args, .. }) | Response::Goal { args, .. } =
            &r.respond
        {
            exprs.extend(args.iter().map(|a| &a.e));
        }
        if let Some(n) = exprs.iter().find_map(|e| first_literal(e)) {
            self.check_err(
                r.line,
                62,
                format!(
                    "the row `{}` holds the literal {n}: every number in a row is a parameter",
                    r.name
                ),
            );
        }
        // An own row's claims beyond what the forms taking the table claim.
        if r.authority == "own" && !takers.is_empty() {
            if let Response::Plan(p) = &r.respond {
                for c in &p.claims {
                    let held = takers.iter().any(|f| f.clauses.iter().any(|x| matches!(&x.c, C::Claims(cs) if cs.iter().any(|y| y.name == c.name))));
                    if !held {
                        self.check_warn(r.line, 62, format!("the row `{}` is of `authority own` but claims `{}`, which no form taking `{}` claims: it needs the parent", r.name, c.name, t.name));
                    }
                }
            }
        }
        kept
    }

    /// `otherwise`: its response, held or dropped as a row's.
    fn table_otherwise(&mut self, t: &ResponsesDecl, root: bool, shared: bool) {
        let b = self.cx.b;
        if let Some((o, ol)) = &t.otherwise {
            let out = self.response(o, root, &t.name, "otherwise");
            if !out.is_empty() {
                if shared {
                    self.dropped
                        .push((t.name.clone(), "otherwise".into(), *ol, out.join("; ")));
                } else {
                    for m in out {
                        self.check_err(*ol, 60, format!("the `otherwise` of the response table `{}` responds with {}, which {} does not support: {m}", t.name, response_text(o), b.label()));
                    }
                }
            }
        }
    }

    /// Redundant rows, and the cells a table marked `complete` leaves without a row.
    fn table_coverage(
        &mut self,
        t: &ResponsesDecl,
        cols: &[(String, Option<Vec<String>>)],
        line: u32,
    ) {
        // Redundant rows: the same keys and the same response.
        for i in 0..t.rows.len() {
            for j in 0..i {
                let (a, z) = (&t.rows[j], &t.rows[i]);
                if format!("{:?}", row_pattern(t, a)) == format!("{:?}", row_pattern(t, z))
                    && response_shape(&a.respond) == response_shape(&z.respond)
                {
                    self.check_warn(z.line, 62, format!("the row `{}` repeats `{}`: the same keys and the same response (redundant)", z.name, a.name));
                }
            }
        }
        // Completeness: a table marked `complete` with a cell no row covers and no `otherwise`.
        if t.complete && t.otherwise.is_none() && cols.iter().all(|c| c.1.is_some()) {
            let bands: Vec<Vec<String>> = cols
                .iter()
                .map(|c| c.1.clone().unwrap_or_default())
                .collect();
            let cells = bands
                .iter()
                .fold(1usize, |n, b| n.saturating_mul(b.len().max(1)));
            if cells > CHECK_CELLS {
                self.check_warn(line, 62, format!("the table `{}` has {cells} cells, more than the checker enumerates ({CHECK_CELLS}): its completeness is not checked", t.name));
            } else if bands.iter().all(|b| !b.is_empty()) {
                let pats: Vec<Vec<KeyMatch>> = t.rows.iter().map(|r| row_pattern(t, r)).collect();
                let mut idx = vec![0usize; bands.len()];
                let mut missing: Vec<String> = Vec::new();
                let mut n_missing = 0;
                'cells: loop {
                    let covered = pats.iter().any(|p| {
                        p.iter()
                            .zip(&idx)
                            .enumerate()
                            .all(|(c, (m, &i))| covers(m, &bands[c][i]))
                    });
                    if !covered {
                        n_missing += 1;
                        if missing.len() < 3 {
                            missing.push(format!(
                                "({})",
                                cols.iter()
                                    .zip(&idx)
                                    .enumerate()
                                    .map(|(c, (col, &i))| format!("{} {}", col.0, bands[c][i]))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        }
                    }
                    let mut c = bands.len();
                    loop {
                        if c == 0 {
                            break 'cells;
                        }
                        c -= 1;
                        idx[c] += 1;
                        if idx[c] < bands[c].len() {
                            break;
                        }
                        idx[c] = 0;
                    }
                }
                if n_missing > 0 {
                    let more = if n_missing > missing.len() {
                        format!(" and {} more", n_missing - missing.len())
                    } else {
                        String::new()
                    };
                    self.check_warn(line, 62, format!("the table `{}` is marked `complete`, but no row covers the cells {}{more}: add a row or an `otherwise`", t.name, missing.join(", ")));
                }
            }
        }
    }

    /// `rank by` (check 63), and that some form uses the table.
    fn table_policy(&mut self, t: &ResponsesDecl, takers: &[&Form], line: u32) {
        let b = self.cx.b;
        // `rank by` (check 63): a policy, or a parameter naming one (per level).
        let policy = match &t.rank {
            None => None,
            Some(p) if p.len() == 1 => match b.policies.get(&p[0]) {
                Some(x) => Some(&x.0),
                None => {
                    self.check_err(
                        line,
                        63,
                        format!(
                            "`rank by {}` names no policy (the binding's policies: {})",
                            p[0],
                            list(b.policy_order.iter().cloned())
                        ),
                    );
                    None
                }
            },
            Some(p) => {
                self.rank_param(p, line);
                None
            }
        };
        if !self.table_used(&t.name) {
            self.check_warn(line, 63, format!("the response table `{}` is used by no form (`takes`, `propose from`, `choose ... from`, or a read): it is dead", t.name));
        }
        if let Some(p) = policy {
            if p.at_most.is_none() && !takers.is_empty() {
                self.check_warn(line, 63, format!("`{}` ranks by `{}`, a policy without a throttle (`at most k at once`), and a form adopts its candidates per instance: the orders it may give in one think are unbounded (check 13)", t.name, p.name));
            }
        }
    }

    /// A row's response: checked; returns check 51's findings (the parts outside the binding's subset), which the caller
    /// reports (check 60) or drops the row for (a shared table).
    pub(super) fn response(
        &mut self,
        r: &Response,
        root: bool,
        table: &str,
        row: &str,
    ) -> Vec<String> {
        let mut k = Ck {
            vars: self.vars.clone(),
            funcs: self.funcs.clone(),
            units_claim: true,
            ..Ck::new(self.cx)
        };
        match r {
            Response::Action(a) => k.action(a),
            Response::Goal { name, args, line } => {
                for a in args {
                    k.expr(&a.e);
                }
                if !self.cx.all.is_empty()
                    && !self
                        .cx
                        .all
                        .iter()
                        .any(|f| f.kind == FormKind::Goal && f.name == *name)
                {
                    k.check_err(*line, 62, format!("the row `{row}` responds with `goal {name}(...)`: no goal of that name in the loaded texts"));
                }
            }
            Response::Plan(p) => {
                for a in &p.args {
                    k.expr(&a.e);
                }
                k.expr(&p.gain);
                k.claims(&p.claims);
                k.core_action(&p.verb, &p.args, p.line);
            }
            Response::Escalate(x) => {
                k.subset_feature("clauses", "escalate", x.line);
                if root && !table.is_empty() {
                    k.check_err(x.line, 62, format!("the row `{row}` of `{table}` escalates, but its kind has no ancestor (check 59)"));
                }
                k.asks(&x.asks, x.line);
            }
        }
        self.used.extend(k.used);
        let mut outside = Vec::new();
        for d in k.out {
            if d.check == Some(51) {
                outside.push(d.msg);
            } else if !self.out.contains(&d) {
                self.out.push(d);
            }
        }
        outside
    }

    /// `effect m(s, ...) becomes E [within d]` (check 62).
    fn row_effect(&mut self, t: &ResponsesDecl, r: &RowDecl, e: &RowEffect) {
        let mt = self.expr(&e.metric);
        match (&e.metric, self.std_of(&e.metric)) {
            (Expr::Call { name, args, .. }, Some(_)) => {
                if !self.supports_on(name, &t.kind) {
                    self.check_err(e.line, 62, format!("the row `{}` expects an effect on `{name}`, a metric `{}` lacks in {}'s subset", r.name, t.kind, self.cx.b.label()));
                }
                if !args.first().is_some_and(|a| a.e.is_word("s")) {
                    self.check_err(e.line, 62, format!("the row `{}`'s effect reads `{name}` of `s`, the table's situation", r.name));
                }
            }
            _ => self.check_err(e.line, 62, format!("the row `{}`'s effect names a metric of the situation (`effect m(s, ...) becomes E`)", r.name)),
        }
        let et = self.expr(&e.becomes);
        if let (Ty::Num(Some(a)), Ty::Num(Some(g))) = (&mt, &et) {
            if a != g {
                self.check_err(
                    e.line,
                    62,
                    format!(
                        "the row `{}`'s effect becomes {}, the metric is in {}",
                        r.name,
                        g.text(),
                        a.text()
                    ),
                );
            }
        }
        if let Some(d) = &e.within {
            self.want_time(d, "an effect's `within`");
            if !self.recorded(&t.kind) {
                self.check_warn(e.line, 62, format!("the row `{}` expects its effect `within` a time on `{}`, a kind no loop records: its forecast error cannot be measured", r.name, t.kind));
            }
        }
    }

    /// `rank by P` with P a parameter: its value in every data set and level counts a policy (1-n in declaration order) or
    /// the default tuple (0).
    fn rank_param(&mut self, p: &[String], line: u32) {
        self.param(p, &None, line);
        let b = self.cx.b;
        let n = b.policy_order.len();
        let keys = b.level_keys(p);
        for (label, set) in self.cx.params {
            for k in &keys {
                if let Some(v) = set.get(k) {
                    if v.fract() != 0.0 || *v < 0.0 || *v > n as f64 {
                        self.check_err(line, 63, format!("`rank by {}`: `{k}` is {v} in {label}, which names no policy (0: the default tuple; 1-{n}: the policies in declaration order, {})", p.join("."), list(b.policy_order.iter().cloned())));
                    }
                }
            }
        }
    }

    /// Does a form use table `name` (`takes`, `propose from`, `choose ... from`, a read)?
    fn table_used(&self, name: &str) -> bool {
        self.cx.all.iter().any(|f| {
            f.clauses.iter().any(|c| match &c.c {
                C::Takes { table, .. } => table == name,
                C::Block(_, items) => items.iter().any(|i| matches!(i, LoopItem::Propose(_, p, _) if p.from.as_ref().is_some_and(|x| x.0 == name))),
                _ => false,
            }) || all_actions(f).iter().any(|a| matches!(a, Action::Choose { from: Some(t), .. } if t == name))
                || all_exprs(f).iter().any(|e| e.any(&|x| matches!(x, Expr::Call { name: n, args, .. } if matches!(n.as_str(), "matched" | "fit" | "rank") && args.first().is_some_and(|a| matches!(&a.e, Expr::Path { parts, .. } if parts[0] == name)))))
        })
    }

    // ------------------------------------------------------------------ check 63: policies and uses

    fn policy_decl(&mut self, p: &PolicyDecl, line: u32) {
        if p.considers.is_empty() {
            self.check_err(
                line,
                63,
                format!("the policy `{}` ranks by no `consider`", p.name),
            );
        }
        let mut names = BTreeSet::new();
        for (n, input, curve, l) in &p.considers {
            if !names.insert(n.clone()) {
                self.check_err(
                    *l,
                    63,
                    format!("the policy `{}` considers `{n}` twice", p.name),
                );
            }
            if !RANK_INPUTS.contains(&input.as_str()) {
                self.check_err(*l, 63, format!("`consider {n}: {input}`: a policy input is one of {} (a policy ranks; it does not read the world, the rows did)", RANK_INPUTS.join(", ")));
            }
            if curve.len() < 2 {
                self.check_err(
                    *l,
                    63,
                    format!(
                        "the curve of `{n}` is a literal: a curve is a parameter (`section.key`)"
                    ),
                );
            } else {
                self.curve_points(curve, *l);
            }
        }
        for (what, e) in [
            ("weight", &p.weight),
            ("inertia", &p.inertia),
            ("edge", &p.edge),
            ("throttle", &p.at_most),
        ] {
            let Some(e) = e else { continue };
            if !is_param(e) {
                self.check_err(
                    e.line(),
                    63,
                    format!(
                        "the policy `{}`'s {what} is a literal: it is a parameter (as check 58)",
                        p.name
                    ),
                );
                continue;
            }
            let t = self.expr(e);
            self.want_num(&t, e.line(), &format!("a policy's {what}"));
            let v = if let Expr::Path { parts, .. } = e {
                self.param_value(parts)
            } else {
                None
            };
            if let Some(v) = v {
                let bad = match what {
                    "inertia" => v < 1.0,
                    "edge" => !(0.0..=1.0).contains(&v),
                    "throttle" => v < 1.0 || v.fract() != 0.0,
                    _ => v < 0.0,
                };
                if bad {
                    self.check_err(
                        e.line(),
                        63,
                        format!(
                            "the policy `{}`'s {what} is {v}: {}",
                            p.name,
                            match what {
                                "inertia" => "an inertia is a factor of at least 1",
                                "edge" => "an edge is a share within 0 to 1",
                                "throttle" => "a throttle is a whole number of at least 1",
                                _ => "a weight is not below 0",
                            }
                        ),
                    );
                }
            }
        }
    }

    /// A policy's curve: its points in the data as `key.x0`, `key.y0`, `key.x1`, ...
    fn curve_points(&mut self, parts: &[String], line: u32) {
        let key = parts.join(".");
        if let Err(e) = self.cx.b.param_unit(&format!("{key}.x0")) {
            self.check_err(line, 12, e);
            return;
        }
        for (label, keys) in self.cx.params {
            if !keys.contains_key(&format!("{key}.x0")) || !keys.contains_key(&format!("{key}.y0"))
            {
                self.check_err(line, 12, format!("the curve `{key}` has no points in {label} (`{key}.x0`, `{key}.y0`, `{key}.x1`, ...)"));
                continue;
            }
            let mut last: Option<f64> = None;
            for i in 0.. {
                let (Some(x), Some(y)) = (
                    keys.get(&format!("{key}.x{i}")),
                    keys.get(&format!("{key}.y{i}")),
                ) else {
                    break;
                };
                if last.is_some_and(|l| *x <= l) {
                    self.check_err(
                        line,
                        24,
                        format!("the curve `{key}`'s points are not ordered by x in {label}"),
                    );
                }
                if !(0.0..=1.0).contains(y) {
                    self.check_err(
                        line,
                        30,
                        format!("the curve `{key}` leaves [0, 1] in {label} (point {i}: {y})"),
                    );
                }
                last = Some(*x);
            }
        }
    }

    /// The situation kinds a form decides for: the kinds anchored on its loop parameters' or its `each` names' kinds; none
    /// of them: the root kinds.
    fn form_kinds(&self, f: &Form) -> Vec<String> {
        let mut anchors: Vec<String> = f.typed.iter().map(|p| p.1.clone()).collect();
        if let Some(C::Each(bd)) = f
            .clauses
            .iter()
            .map(|c| &c.c)
            .find(|c| matches!(c, C::Each(_)))
        {
            for p in &bd.parts {
                if let Some(Ty::Kind(k)) = self.var(&p.var) {
                    anchors.push(k.clone());
                }
            }
        }
        let all = self.all_kinds();
        let mut out: Vec<String> = all
            .iter()
            .filter(|k| {
                k.anchor
                    .as_ref()
                    .is_some_and(|a| anchors.iter().any(|x| x == a || self.kind_fits(a, x)))
            })
            .map(|k| k.name.clone())
            .collect();
        if out.is_empty() {
            out = all
                .iter()
                .filter(|k| k.parent.is_none())
                .map(|k| k.name.clone())
                .collect();
        }
        out
    }

    /// Check 63: a use of a table of `kind` in form `f`: the form's situation kind or a kind within it.
    pub(super) fn use_kind(&mut self, f: &Form, kind: &str, what: &str, line: u32) {
        let own = self.form_kinds(f);
        if !own.iter().any(|k| self.within_kind(kind, k)) {
            self.check_err(line, 63, format!("{what}: the table is for `{kind}`, neither the form's situation kind ({}) nor a kind within it", list(own.into_iter())));
        }
    }

    /// `takes T [rows ... | except ...]` (check 63).
    pub(super) fn takes_clause(&mut self, f: &Form, table: &str, rows: &[String], line: u32) {
        let Some((t, _, _)) = self.cx.b.tables.get(table) else {
            self.check_err(
                line,
                63,
                format!("`takes {table}`: no response table `{table}`"),
            );
            return;
        };
        self.use_kind(f, &t.kind, &format!("`takes {table}`"), line);
        for r in rows {
            if !t.rows.iter().any(|x| x.name == *r) && !(r == "otherwise" && t.otherwise.is_some())
            {
                self.check_err(
                    line,
                    63,
                    format!(
                        "`takes {table} rows {r}`: `{table}` has no row `{r}` (its rows: {})",
                        list(t.rows.iter().map(|x| x.name.clone()))
                    ),
                );
            }
        }
    }

    /// `propose from T [max k]` (check 63): the table of the loop's situation or a kind within it; its rows' effects on
    /// the deficit's metric.
    pub(super) fn propose_from(
        &mut self,
        f: &Form,
        table: &str,
        max: Option<&Expr>,
        deficit: Option<&Expr>,
        line: u32,
    ) {
        let Some((t, _, _)) = self.cx.b.tables.get(table) else {
            self.check_err(
                line,
                63,
                format!("`propose from {table}`: no response table `{table}`"),
            );
            return;
        };
        self.use_kind(f, &t.kind, &format!("`propose from {table}`"), line);
        if let Some(m) = max {
            if !is_param(m) && !matches!(m, Expr::Num { text, .. } if text == "1") {
                self.check_err(
                    line,
                    63,
                    format!("`propose from {table} max k`: k is a parameter"),
                );
            }
            let ty = self.expr(m);
            self.want_num(&ty, line, "a proposal's `max`");
        }
        let metric = match deficit {
            Some(Expr::Bin { l, .. }) => match &**l {
                Expr::Call { name, .. } => Some(name.clone()),
                _ => None,
            },
            _ => None,
        };
        if let Some(m) = metric {
            let any = t.rows.iter().any(|r| {
                r.respond.is_escalate()
                    || r.effects
                        .iter()
                        .any(|e| matches!(&e.metric, Expr::Call { name, .. } if *name == m))
            });
            if !any {
                self.check_warn(line, 63, format!("`propose from {table}`: no row of `{table}` expects an effect on `{m}`, the deficit's metric, so none enters the proposal"));
            }
        }
    }

    /// `choose P from T default first | r` (check 63).
    pub(super) fn choose_from(&mut self, table: &str, default: &str, line: u32) {
        let Some((t, _, _)) = self.cx.b.tables.get(table) else {
            self.check_err(
                line,
                63,
                format!("`choose ... from {table}`: no response table `{table}`"),
            );
            return;
        };
        if default != "first" && !t.rows.iter().any(|r| r.name == default) {
            self.check_err(line, 29, format!("`choose ... from {table} default {default}`: the default is `first` (the first by rank) or a row of `{table}`"));
        }
    }

    /// A row named as a value (`T.r`).
    pub(super) fn row_path(&mut self, parts: &[String], line: u32) -> Option<Ty> {
        let b = self.cx.b;
        if parts.len() != 2 || self.var(&parts[0]).is_some() {
            return None;
        }
        let (t, _, _) = b.tables.get(&parts[0])?;
        if !t.rows.iter().any(|r| r.name == parts[1])
            && !(parts[1] == "otherwise" && t.otherwise.is_some())
        {
            self.check_err(
                line,
                63,
                format!(
                    "`{}.{}`: `{}` has no row `{}` (its rows: {})",
                    parts[0],
                    parts[1],
                    parts[0],
                    parts[1],
                    list(t.rows.iter().map(|r| r.name.clone()))
                ),
            );
        }
        Some(Ty::Kind("row".into()))
    }

    /// A band set, a table or a band named as a value.
    pub(super) fn tables_name(&self, first: &str) -> Option<Ty> {
        let b = self.cx.b;
        if b.bands.contains_key(first) {
            return Some(Ty::Kind("bandset".into()));
        }
        if b.tables.contains_key(first) {
            return Some(Ty::Kind("table".into()));
        }
        if !b.bands.is_empty()
            && (first == "unknown"
                || b.bands
                    .values()
                    .any(|x| x.0.names().iter().any(|n| n == first)))
        {
            return Some(Ty::Kind("band".into()));
        }
        None
    }

    /// `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)`.
    pub(super) fn tables_call(
        &mut self,
        name: &str,
        args: &[Arg],
        tys: &[Ty],
        line: u32,
    ) -> Option<Ty> {
        let first = |k: &str| matches!(tys.first(), Some(Ty::Kind(x)) if x == k);
        let r = match name {
            "band" if args.len() == 2 && first("bandset") => Ty::Kind("band".into()),
            "matched" if args.len() == 2 && first("table") => {
                Ty::Set(Box::new(Ty::Kind("row".into())))
            }
            "fit" | "rank" if args.len() == 2 && first("row") => Ty::Num(Some(Dim::none())),
            _ => return None,
        };
        self.subset_feature("reads", name, line);
        if !matches!(tys.get(1), Some(Ty::Kind(k)) if k == "situation")
            && tys.get(1) != Some(&Ty::Unknown)
        {
            self.err(
                line,
                Class::Type,
                format!("`{name}(..., s)`: s is a situation (`situation(x)`)"),
            );
        }
        Some(r)
    }
}

/// A response's shape without its lines (two rows' responses compared).
fn response_shape(r: &Response) -> String {
    crate::compile::without_lines(&format!("{r:?}"))
}

fn list(it: impl Iterator<Item = String>) -> String {
    let v: Vec<String> = it.collect();
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}
