//! Assessment in the compiler: the terms `situation(x)`, `root(s)`, `parent(s)`, `children(s [, k])`, `places(s)`,
//! `members(s, N [, T])`, metric reads `m(s, ...)` with their reading's parts (`confidence`, `age`, `tier`, `capped`),
//! the record's `was(m(...), ago: d)` and `trend(m(...), w)`, `score(e, s)`; the binding's metrics as the runtime reads
//! them (`metric_func`: one support line after the other, native, the reference formula with the `using` adapters, or
//! the roll-up); the plan Orient runs (`plan`: the kinds, their finders and places, each kind's vector); a loop's
//! assess outcomes (`outcomes`).

use std::collections::BTreeSet;

use super::*;
use crate::check::assess::assess_library;
use crate::outcome::{
    self, AbortDef, AskDef, ChangeDef, ContinueDef, EscalateDef, InformDef, MetricCall, OptionDef,
    Outcomes, ProposalDef,
};
use crate::situ::{
    self, Body, Imp, KindDef, LineImpl, Match, MetricFunc, Plan, Reading, Src, VecEntry,
};

/// A closure giving a reading.
type Rx = Box<dyn Fn(&mut Frame, &dyn Host) -> Res<Reading> + Send + Sync>;

/// The words a support line fixes an argument with.
const SIDES: [(&str, i64); 4] = [("self", -1), ("opponent", -2), ("ally", -3), ("any", -4)];
const TIERS: [(&str, u8); 3] = [
    ("seen", situ::SEEN),
    ("remembered", situ::REMEMBERED),
    ("believed", situ::BELIEVED),
];

/// The situation kinds the texts of a binding read, in name order (`situation_val`'s index): the binding's own, and
/// the library's where the binding declares no subset (the whole language).
pub fn kinds(b: &Binding) -> Vec<SituationDecl> {
    let mut m: BTreeMap<String, SituationDecl> = b
        .situations
        .iter()
        .map(|(k, v)| (k.clone(), v.0.clone()))
        .collect();
    if b.subset.is_none() {
        for (k, v) in &assess_library().situations {
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    m.into_values().collect()
}

/// A metric's declaration: the binding's own, else the library's catalogue.
fn metric_decl(b: &Binding, name: &str) -> Option<MetricDecl> {
    b.metrics
        .get(name)
        .map(|x| x.0.clone())
        .or_else(|| assess_library().metrics.get(name).cloned())
}

/// A host that answers nothing: a constant expression's evaluation (a parameter, a literal).
struct NoHost;

impl Host for NoHost {
    fn query(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Err("a constant reads no query".into())
    }
    fn field(&self, _: &Val, _: u16) -> Result<Val, String> {
        Err("a constant reads no field".into())
    }
    fn fact(&self, _: u16, _: &[Val]) -> Result<Val, String> {
        Err("a constant reads no fact".into())
    }
    fn now(&self) -> i64 {
        0
    }
    fn instance(&self, _: &str, _: &Val) -> (bool, Option<i64>) {
        (false, None)
    }
}

/// The value of a constant expression (a parameter, a literal; `None`: it is not one, or a parameter missing from the
/// data, as for the committed tree lowered without parameters).
pub fn constant(
    e: &Expr,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Option<i64> {
    let mut c = Comp::new(b, t, params);
    let x = c.expr(e).ok()?;
    let mut fr = Frame::new(c.slots);
    x(&mut fr, &NoHost).ok()?.num()
}

/// An expression as the record names it (`toy.fresh_s`, `opponent`, `situation(F)`).
pub fn expr_text(e: &Expr) -> String {
    match e {
        Expr::Num { text, unit, .. } => match unit {
            Some(u) => format!(
                "{text} {}",
                u.parts
                    .iter()
                    .map(|p| p.0.clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            None => text.clone(),
        },
        Expr::Path { parts, .. } => parts.join("."),
        Expr::Call { name, args, .. } => call_text_labelled(name, args),
        Expr::Tier { tier, e, .. } => format!("{tier:?} {}", expr_text(e)).to_lowercase(),
        Expr::Neg { e, .. } => format!("-{}", expr_text(e)),
        Expr::Not { e, .. } => format!("not {}", expr_text(e)),
        Expr::Bin { op, l, r, .. } => format!("{} {} {}", expr_text(l), op.text(), expr_text(r)),
        _ => "...".into(),
    }
}

/// A function of the loop's (or the kind's) typed parameters: an outcome's condition, a kind's `found by` or `places`.
pub fn func(
    name: &str,
    e: &Expr,
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Func, String> {
    let mut c = Comp::new(b, t, params).named(name);
    let ps: Vec<usize> = typed.iter().map(|p| c.slot(&p.0)).collect();
    for (s, p) in ps.iter().zip(typed) {
        c.kinds.insert(*s, p.1.clone());
    }
    let body = c.expr(e)?;
    Ok(Func {
        name: name.to_string(),
        line: e.line(),
        slots: c.slots,
        params: ps,
        body,
    })
}

impl Comp<'_> {
    /// The player `self` as a value; the sides by their words.
    fn side(&self, word: &str) -> Option<Val> {
        let k = self.t.kind("player")?;
        SIDES.iter().find(|s| s.0 == word).map(|s| Val::Ent(k, s.1))
    }

    /// Is `e` syntactically a situation: `situation(x)`, `parent(s)`, `root(s)`, or a name bound to one?
    pub(super) fn is_situation_expr(&self, e: &Expr) -> bool {
        match e {
            Expr::Call { name, args, .. } => {
                name == "situation"
                    || (matches!(name.as_str(), "parent" | "root")
                        && args.first().is_some_and(|a| self.is_situation_expr(&a.e)))
            }
            Expr::Path { parts, .. } if parts.len() == 1 => self
                .lookup(&parts[0])
                .is_some_and(|s| self.kinds.get(&s).is_some_and(|k| k == "situation")),
            _ => false,
        }
    }

    /// Is a call a metric read (as the checker reads one, `check::assess`): a metric the binding supports, with a
    /// situation first, or of a name no query or define of the binding has (a binding's query of a metric's name keeps
    /// its reads: `income()`, say).
    pub(super) fn is_metric_read(&self, name: &str, args: &[Arg]) -> bool {
        if !self.b.metric_support.iter().any(|(l, _)| l.name == name)
            || metric_decl(self.b, name).is_none()
        {
            return false;
        }
        if args.first().is_some_and(|a| self.is_situation_expr(&a.e)) {
            return true;
        }
        let situated = metric_decl(self.b, name)
            .is_some_and(|m| m.params.first().is_some_and(|p| p.1 == "situation"));
        let taken = self.b.queries.contains_key(name)
            || self.b.defines.contains_key(name)
            || crate::check::library().contains_key(name);
        !taken && !situated
    }

    /// Is `e` a metric read (a comparison with one compares false on `none`)?
    pub(super) fn is_metric_expr(&self, e: &Expr) -> bool {
        // A metric read, a record term over one (`was`, `trend`: no older reading is `none` too), or arithmetic with one
        // (a formula with a `none` input is `none`). Were only a direct read counted,
        // `was(m(...), ago: d) > 0` on a situation younger than d would fault instead of reading false.
        match e {
            Expr::Call { name, args, .. } => {
                self.is_metric_read(name, args)
                    || ((name == "was" || name == "trend")
                        && args.first().is_some_and(|a| self.is_metric_expr(&a.e)))
            }
            Expr::Bin {
                op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div,
                l,
                r,
                ..
            } => self.is_metric_expr(l) || self.is_metric_expr(r),
            _ => false,
        }
    }

    /// A metric read as a reading.
    fn metric_rx(&mut self, name: &str, args: &[Arg], line: u32) -> Result<Rx, String> {
        let mf = metric_func(self.b, self.t, self.params, name)
            .map_err(|e| format!("line {line}: {e}"))?;
        let xs = args
            .iter()
            .map(|a| self.expr(&a.e))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Box::new(move |fr, h| {
            let vals = xs.iter().map(|x| x(fr, h)).collect::<Res<Vec<_>>>()?;
            mf.read(h, &vals)
        }))
    }

    /// The assessment's terms and metric reads in a call (`None`: not one of them; see the module comment).
    pub(super) fn assess_call(
        &mut self,
        name: &str,
        args: &[Arg],
        line: u32,
    ) -> Option<Result<Ex, String>> {
        // The `using` adapters inside a reference formula: the binding's query standing in for a minimum reading.
        if let Some((_, q)) = self.using.iter().find(|u| u.0 == name).cloned() {
            return Some(self.adapter(name, &q, args, line));
        }
        let fault = move |msg: String| Fault { line, msg };
        match name {
            "situation" if args.len() == 1 && !self.b.queries.contains_key(name) => {
                return Some(self.situation_term(&args[0].e, line))
            }
            "root" | "parent" | "places" | "members"
                if (1..=3).contains(&args.len()) && self.is_situation_expr(&args[0].e) =>
            {
                return Some(self.situated_term(name, args, line))
            }
            "children" if (1..=2).contains(&args.len()) && self.is_situation_expr(&args[0].e) => {
                return Some(self.children_term(args, line))
            }
            "confidence" | "age" | "tier" | "capped"
                if args.len() == 1
                    && matches!(&args[0].e, Expr::Call { name: n, args: a, .. } if self.is_metric_read(n, a)) =>
            {
                let Expr::Call {
                    name: n,
                    args: a,
                    line: l,
                } = &args[0].e
                else {
                    unreachable!()
                };
                let rx = match self.metric_rx(n, a, *l) {
                    Ok(r) => r,
                    Err(e) => return Some(Err(e)),
                };
                let part = name.to_string();
                return Some(Ok(Box::new(move |fr, h| {
                    let r = rx(fr, h)?;
                    Ok(match part.as_str() {
                        "confidence" => Val::Num(r.conf),
                        "age" => Val::Num(r.age * MILLI),
                        "tier" => Val::Ent(TIER_KIND, r.tier as i64),
                        _ => Val::Bool(r.capped),
                    })
                })));
            }
            "was" | "trend"
                if !args.is_empty()
                    && matches!(&args[0].e, Expr::Call { name: n, args: a, .. } if self.is_metric_read(n, a)) =>
            {
                let Expr::Call {
                    name: n, args: a, ..
                } = &args[0].e
                else {
                    unreachable!()
                };
                let metric = n.clone();
                let xs = match a
                    .iter()
                    .map(|x| self.expr(&x.e))
                    .collect::<Result<Vec<_>, _>>()
                {
                    Ok(x) => x,
                    Err(e) => return Some(Err(e)),
                };
                let d = match args
                    .iter()
                    .skip(1)
                    .find(|x| name == "trend" || x.label.as_deref() == Some("ago"))
                {
                    Some(x) => match self.expr(&x.e) {
                        Ok(e) => e,
                        Err(e) => return Some(Err(e)),
                    },
                    None => {
                        return Some(super::fault(
                            line,
                            format!("`{name}(m(...), ...)` needs its time"),
                        ))
                    }
                };
                let step = self.b.trend_step_ms();
                let was = name == "was";
                return Some(Ok(Box::new(move |fr, h| {
                    let vals = xs.iter().map(|x| x(fr, h)).collect::<Res<Vec<_>>>()?;
                    let ticks = d(fr, h)?.num().unwrap_or(0) / MILLI;
                    let Some(pl) = h.assess_view() else {
                        return Ok(Val::None);
                    };
                    let Some(s) = vals.first() else {
                        return Err(fault("a metric read of no situation".into()));
                    };
                    Ok(if was {
                        situ::was(pl.records, s, &metric, &vals[1..], ticks, h.now())
                            .map_or(Val::None, |r| r.val())
                    } else {
                        situ::trend(pl.records, s, &metric, &vals[1..], ticks, h.now(), step)
                            .map_or(Val::None, Val::Num)
                    })
                })));
            }
            "score"
                if args.len() == 2
                    && matches!(&args[0].e, Expr::Path { parts, .. } if parts.len() == 1 && self.b.evaluations.contains_key(&parts[0])) =>
            {
                let Expr::Path { parts, .. } = &args[0].e else {
                    unreachable!()
                };
                return Some(self.score_term(&parts[0].clone(), &args[1].e, line));
            }
            _ => {}
        }
        if self.is_metric_read(name, args) {
            let rx = match self.metric_rx(name, args, line) {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            // Inside a reference formula a sub-read adds its reading to the formula's meta (and a `none` counts as 0 there:
            // the formula's reading is `none`); in a form it is its value, `none` no value.
            return Some(Ok(match self.meta_slot {
                Some(ms) => Box::new(move |fr, h| {
                    let r = rx(fr, h)?;
                    let mut m = situ::Meta::from_val(&fr.slots[fr.base + ms]);
                    m.add(&r);
                    fr.slots[fr.base + ms] = m.to_val();
                    Ok(Val::Num(r.v.unwrap_or(0)))
                }),
                None => Box::new(move |fr, h| Ok(rx(fr, h)?.val())),
            }));
        }
        None
    }

    /// A `using need: q` adapter: a set query read as membership (`controls(N, P)` from `regions(N)`: P in it, the set
    /// read once per evaluation and side), a time stamp as an age (`age(P)` from `seen_last(P)`: now less it), any
    /// other query as itself.
    fn adapter(&mut self, need: &str, q: &str, args: &[Arg], line: u32) -> Result<Ex, String> {
        let id = self
            .t
            .queries
            .iter()
            .find(|x| x.0 == q)
            .map(|x| x.1)
            .ok_or(format!(
                "line {line}: `using {need}: {q}`: `{q}` is not run by the binding's executor"
            ))?;
        let sig = self.b.queries.get(q).cloned();
        let arity = sig
            .as_ref()
            .and_then(|s| s.args.as_ref())
            .map_or(args.len(), |a| {
                a.iter().filter(|x| x.label.is_none()).count()
            });
        let set = matches!(
            sig.as_ref().and_then(|s| s.ty.as_ref()),
            Some(QType::Set(_))
        );
        let time = sig.as_ref().and_then(|s| s.ty.as_ref()).is_some_and(|ty| matches!(ty, QType::Unit(u) if u.parts.len() == 1 && time_unit_s(&u.parts[0].0, self.b.step_ms).is_some()));
        let xs = args
            .iter()
            .map(|a| self.expr(&a.e))
            .collect::<Result<Vec<_>, _>>()?;
        let fault = move |msg: String| Fault { line, msg };
        if set && xs.len() == arity + 1 {
            // (The set and its arguments in two slots: computed again only for other arguments.)
            let (key, memo) = (self.slots, self.slots + 1);
            self.slots += 2;
            return Ok(Box::new(move |fr, h| {
                let qa = xs[..arity]
                    .iter()
                    .map(|x| x(fr, h))
                    .collect::<Res<Vec<_>>>()?;
                let key_v = Val::Tuple(qa.clone());
                let (key, memo) = (fr.base + key, fr.base + memo);
                if fr.slots[key] != key_v {
                    fr.slots[memo] = h.query(id, &qa).map_err(fault)?;
                    fr.slots[key] = key_v;
                }
                let x = xs[arity](fr, h)?;
                Ok(Val::Bool(match &fr.slots[memo] {
                    Val::Set(s) => s.binary_search(&x).is_ok(),
                    _ => false,
                }))
            }));
        }
        if time && need == "age" {
            return Ok(Box::new(move |fr, h| {
                match with_args(&xs, fr, h, |a| h.query(id, a))?.map_err(fault)? {
                    Val::Num(t) => Ok(Val::Num(h.now() * MILLI - t)),
                    other => Ok(other),
                }
            }));
        }
        Ok(Box::new(move |fr, h| {
            with_args(&xs, fr, h, |a| h.query(id, a))?.map_err(fault)
        }))
    }

    /// `situation(x)`: the kind anchored on x's kind (the first by depth and name), with x its anchor; a situation as it is.
    fn situation_term(&mut self, x: &Expr, line: u32) -> Result<Ex, String> {
        let sit = super::tables::SitOf::new(self.b, self.t);
        let e = self.expr(x)?;
        Ok(Box::new(move |fr, h| {
            let v = e(fr, h)?;
            sit.of(&v).ok_or_else(|| Fault {
                line,
                msg: match &v {
                    Val::Ent(..) => {
                        format!("`situation(x)`: no situation kind is anchored on {v:?}")
                    }
                    _ => format!("`situation(x)` of {v:?}"),
                },
            })
        }))
    }

    /// `root(s)`, `parent(s)`, `places(s)`, `members(s, N [, T])`.
    fn situated_term(&mut self, name: &str, args: &[Arg], line: u32) -> Result<Ex, String> {
        let ks = kinds(self.b);
        let s = self.expr(&args[0].e)?;
        let me = self.side("self").ok_or(format!(
            "line {line}: the binding's executor has no player kind"
        ))?;
        let idx = |n: &str| ks.iter().position(|k| k.name == n);
        let parents: Vec<Option<usize>> = ks
            .iter()
            .map(|k| k.parent.as_deref().and_then(idx))
            .collect();
        let fault = move |msg: String| Fault { line, msg };
        match name {
            "root" => Ok(Box::new(move |fr, h| {
                let v = s(fr, h)?;
                let (mut k, _) = situ::situation_of(&v)
                    .ok_or_else(|| fault(format!("`root` of {v:?}, no situation")))?;
                let mut steps = 0;
                while let Some(p) = parents.get(k).copied().flatten() {
                    k = p;
                    steps += 1;
                    if steps > parents.len() {
                        break;
                    }
                }
                Ok(situ::situation_val(k, me.clone()))
            })),
            "parent" => Ok(Box::new(move |fr, h| {
                let v = s(fr, h)?;
                let (k, _) = situ::situation_of(&v)
                    .ok_or_else(|| fault(format!("`parent` of {v:?}, no situation")))?;
                let Some(p) = parents.get(k).copied().flatten() else {
                    return Ok(Val::None);
                };
                if parents.get(p).copied().flatten().is_none() {
                    return Ok(situ::situation_val(p, me.clone()));
                }
                h.assess_view().and_then(|x| x.assessment).and_then(|a| a.parent_of(&v)).ok_or_else(|| fault("`parent` of a nested situation reads Orient's situations, not in this hook".into()))
            })),
            _ => {
                // places, members: the kind's expression of its anchor.
                let mut fs: Vec<Option<Func>> = Vec::new();
                for k in &ks {
                    let e = if name == "places" {
                        k.places.as_ref()
                    } else {
                        k.members.as_ref()
                    };
                    fs.push(match e {
                        Some(e) => Some(func(
                            &format!("{} of {}", name, k.name),
                            e,
                            &[(
                                "anchor".into(),
                                k.anchor.clone().unwrap_or_else(|| "player".into()),
                            )],
                            self.b,
                            self.t,
                            self.params,
                        )?),
                        None => None,
                    });
                }
                let members = name == "members";
                Ok(Box::new(move |fr, h| {
                    let v = s(fr, h)?;
                    let (k, anchor) = situ::situation_of(&v)
                        .ok_or_else(|| fault(format!("of {v:?}, no situation")))?;
                    match fs.get(k).and_then(|f| f.as_ref()) {
                        Some(f) => f.call(h, std::slice::from_ref(anchor)),
                        None if members => Err(fault(
                            "the binding declares no `members` for this situation kind".into(),
                        )),
                        None => Ok(Val::Set(Arc::new(Vec::new()))),
                    }
                }))
            }
        }
    }

    /// `children(s [, k])`: the instances its child kinds (or kind k) are found as from s's anchor, in their order.
    fn children_term(&mut self, args: &[Arg], line: u32) -> Result<Ex, String> {
        let ks = kinds(self.b);
        let only = match args.get(1).map(|a| &a.e) {
            Some(Expr::Path { parts, .. }) if parts.len() == 1 => {
                Some(ks.iter().position(|k| k.name == parts[0]).ok_or(format!(
                    "line {line}: `children(s, {})`: no situation kind",
                    parts[0]
                ))?)
            }
            Some(_) => return fault(line, "`children(s, k)`: k names a situation kind"),
            None => None,
        };
        let s = self.expr(&args[0].e)?;
        // Per kind: its parent's index and its finder.
        let mut finders: Vec<(usize, usize, Func)> = Vec::new();
        for (i, k) in ks.iter().enumerate() {
            if only.is_some_and(|o| o != i) {
                continue;
            }
            let (Some(p), Some(fb)) = (
                k.parent
                    .as_deref()
                    .and_then(|n| ks.iter().position(|x| x.name == n)),
                k.found_by.as_ref(),
            ) else {
                continue;
            };
            let pa = ks[p].anchor.clone().unwrap_or_else(|| "player".into());
            finders.push((
                p,
                i,
                func(
                    &format!("found by of {}", k.name),
                    fb,
                    &[("anchor".into(), pa)],
                    self.b,
                    self.t,
                    self.params,
                )?,
            ));
        }
        Ok(Box::new(move |fr, h| {
            let v = s(fr, h)?;
            let (k, anchor) = situ::situation_of(&v).ok_or(Fault {
                line,
                msg: format!("`children` of {v:?}, no situation"),
            })?;
            let mut out = Vec::new();
            for (p, c, f) in &finders {
                if *p != k {
                    continue;
                }
                if let Val::Set(xs) = f.call(h, std::slice::from_ref(anchor))? {
                    out.extend(xs.iter().map(|a| situ::situation_val(*c, a.clone())));
                }
            }
            out.sort();
            out.dedup();
            Ok(Val::Set(Arc::new(out)))
        }))
    }

    /// `score(e, s)`: Σ weight × the normalised term, the weights the binding's or the strategy's parameters.
    fn score_term(&mut self, name: &str, s: &Expr, line: u32) -> Result<Ex, String> {
        let ev = self
            .b
            .evaluations
            .get(name)
            .map(|x| x.0.clone())
            .ok_or(format!("line {line}: no evaluation `{name}`"))?;
        if ev.taper.is_some() {
            return fault(line, format!("the evaluation `{name}`'s taper has no compiled form (a second weight set has no declaration)"));
        }
        let cap = cap_of(self.b);
        let sx = self.expr(s)?;
        // Per term: its read, its normalisation, its `against` read, its weight and its metric's type.
        type Term = (Func, String, Option<Func>, i64);
        let mut terms: Vec<Term> = Vec::new();
        let typed = [("s".to_string(), "situation".to_string())];
        for t in &ev.terms {
            if t.curve.is_some() {
                return fault(
                    t.line,
                    format!("the term `{}`'s curve has no compiled form", t.name),
                );
            }
            let f = func(&t.name, &t.e, &typed, self.b, self.t, self.params)?;
            let against = match &t.against {
                Some(a) => Some(func(&t.name, a, &typed, self.b, self.t, self.params)?),
                None => None,
            };
            let w = match &t.weight {
                Expr::Path { parts, .. } => self.param(parts, t.line)?,
                _ => return fault(t.line, "a weight is a parameter (check 58)"),
            };
            terms.push((f, t.norm.clone(), against, w));
        }
        let force = metric_func(self.b, self.t, self.params, "force").ok();
        let (me, them) = (self.side("self"), self.side("opponent"));
        Ok(Box::new(move |fr, h| {
            let sv = sx(fr, h)?;
            let mut total: i128 = 0;
            for (f, norm, against, w) in &terms {
                let Val::Num(v) = f.call(h, std::slice::from_ref(&sv))? else {
                    return Ok(Val::None);
                };
                let n = match norm.as_str() {
                    "log" => situ::log_norm(&Reading::seen(v), cap).unwrap_or(0),
                    "margin" => match against {
                        Some(a) => v - a.call(h, std::slice::from_ref(&sv))?.num().unwrap_or(0),
                        None => v,
                    },
                    "stakes" => {
                        let (Some(fm), Some(me), Some(them)) = (&force, &me, &them) else {
                            return Err(Fault {
                                line,
                                msg: "`norm stakes` needs the binding's force".into(),
                            });
                        };
                        let own = fm.read(h, &[sv.clone(), me.clone()])?.v.unwrap_or(0);
                        let foe = fm
                            .read(
                                h,
                                &[
                                    sv.clone(),
                                    them.clone(),
                                    Val::Ent(TIER_KIND, situ::REMEMBERED as i64),
                                ],
                            )?
                            .v
                            .unwrap_or(0);
                        situ::quotient(&StdType::Share, v, own + foe, cap)
                            .0
                            .unwrap_or(0)
                    }
                    _ => v,
                };
                total += n as i128 * *w as i128 / MILLI as i128;
            }
            Ok(Val::Num(total as i64))
        }))
    }
}

/// The depth of kind `i` in its `in` chain (a root 0).
pub(super) fn depth_of(ks: &[SituationDecl], i: usize) -> u32 {
    let mut d = 0;
    let mut cur = ks[i].parent.clone();
    while let Some(p) = cur {
        d += 1;
        if d > ks.len() as u32 {
            break;
        }
        cur = ks
            .iter()
            .find(|k| k.name == p)
            .and_then(|k| k.parent.clone());
    }
    d
}

/// The binding's ratio cap (`ratio cap n;`), thousandths.
pub(super) fn cap_of(b: &Binding) -> i64 {
    match b.numbers.get("ratio cap") {
        Some(Expr::Num { text, .. }) => {
            (text.parse::<f64>().unwrap_or(situ::RATIO_CAP as f64) * MILLI as f64).round() as i64
        }
        _ => situ::RATIO_CAP * MILLI,
    }
}

fn number_of(b: &Binding, what: &str) -> Option<i64> {
    match b.numbers.get(what) {
        Some(Expr::Num { text, .. }) => text.parse::<f64>().ok().map(|v| v as i64),
        _ => None,
    }
}

/// One metric of the binding as the runtime reads it: its support lines in the binding's order, each lowered (a line
/// the executor cannot run is left out, and a read it would have answered finds the next one, or `none`).
pub fn metric_func(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    name: &str,
) -> Result<Arc<MetricFunc>, String> {
    metric_func_with(b, t, params, name, &mut Vec::new())
}

fn metric_func_with(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    name: &str,
    refused: &mut Vec<(String, String)>,
) -> Result<Arc<MetricFunc>, String> {
    let m = metric_decl(b, name).ok_or(format!("no metric `{name}`"))?;
    let ks = kinds(b);
    let kind_idx = |n: &str| ks.iter().position(|k| k.name == n);
    let player = t.kind("player");
    let side =
        |w: &str| player.and_then(|k| SIDES.iter().find(|s| s.0 == w).map(|s| Val::Ent(k, s.1)));
    let tier = |w: &str| TIERS.iter().find(|x| x.0 == w).map(|x| x.1);
    let situated = m.params.first().is_some_and(|p| p.1 == "situation");
    let mut lines = Vec::new();
    for (l, line) in b.metric_support.iter().filter(|(l, _)| l.name == name) {
        let largs: Vec<Expr> = l.args.clone().unwrap_or_default();
        let word = |i: usize| match largs.get(i) {
            Some(Expr::Path { parts, .. }) if parts.len() == 1 => Some(parts[0].clone()),
            _ => None,
        };
        // The matcher: a kind, a fixed side or value, a fixed tier; the rest any.
        let mut matcher = Vec::new();
        for (i, (_, k)) in m.params.iter().enumerate() {
            matcher.push(match (k.as_str(), word(i)) {
                ("situation", Some(w)) => match kind_idx(&w) {
                    Some(x) => Match::Kind(x),
                    None => Match::Any,
                },
                (_, Some(w)) if tier(&w).is_some() => Match::Tier(tier(&w).unwrap_or(0)),
                (_, Some(w)) if side(&w).is_some() => Match::Is(side(&w).unwrap_or(Val::None)),
                _ => Match::Any,
            });
        }
        let own = m
            .params
            .iter()
            .position(|p| p.1 == "player")
            .and_then(word)
            .is_some_and(|w| w == "self");
        let lowered: Result<Imp, String> = match &l.by {
            Support::Native(q) => (|| {
                let id = t
                    .queries
                    .iter()
                    .find(|x| x.0 == q)
                    .map(|x| x.1)
                    .ok_or(format!("`{q}` is not run by the binding's executor"))?;
                let arity = b
                    .queries
                    .get(q)
                    .and_then(|s| s.args.as_ref())
                    .map(|a| a.iter().filter(|x| x.label.is_none()).count());
                let mut src = Vec::new();
                let mut root_anchor = false;
                let mut tier_arg = None;
                let mut fixed_tier = None;
                for (i, (_, k)) in m.params.iter().enumerate() {
                    match (k.as_str(), word(i)) {
                        (_, Some(w)) if tier(&w).is_some() => fixed_tier = tier(&w),
                        (_, Some(w)) if side(&w).is_some() => {}
                        ("situation", _) => {
                            root_anchor = word(i)
                                .and_then(|w| ks.iter().find(|x| x.name == w))
                                .is_some_and(|d| d.parent.is_none());
                            src.push(Src::Anchor);
                        }
                        ("tier", None) if own => {}
                        ("tier", _) => {
                            tier_arg = Some(i);
                            src.push(Src::Arg(i));
                        }
                        _ => src.push(Src::Arg(i)),
                    }
                }
                if root_anchor
                    && arity.is_some_and(|a| a + 1 == src.len())
                    && matches!(src.first(), Some(Src::Anchor))
                {
                    src.remove(0);
                }
                Ok(Imp::Native {
                    query: id,
                    args: src,
                    fixed_tier,
                    tier_arg,
                })
            })(),
            Support::Reference(using) => (|| {
                let formula = m
                    .formula
                    .clone()
                    .ok_or("the metric has no reference formula")?;
                let mut c = Comp::new(b, t, params).named(name);
                let ps: Vec<usize> = m.params.iter().map(|p| c.slot(&p.0)).collect();
                for (s, p) in ps.iter().zip(&m.params) {
                    c.kinds.insert(*s, p.1.clone());
                }
                let meta = c.slots;
                c.slots += 1;
                c.meta_slot = Some(meta);
                c.using = using.clone();
                let body = match &formula {
                    Expr::Bin {
                        op: BinOp::Div,
                        l,
                        r,
                        ..
                    } => Body::Quotient(c.expr(l)?, c.expr(r)?),
                    e => Body::Plain(c.expr(e)?),
                };
                Ok(Imp::Reference {
                    slots: c.slots,
                    params: ps,
                    meta,
                    body,
                })
            })(),
            Support::Roll(agg) => (|| {
                let stakes = match agg {
                    Aggregation::Weighted(_) => Some((
                        metric_func_with(b, t, params, "force", refused)?,
                        side("self").ok_or("no player kind")?,
                        side("opponent").ok_or("no player kind")?,
                    )),
                    _ => None,
                };
                Ok(Imp::Roll {
                    agg: agg.clone(),
                    stakes,
                })
            })(),
        };
        match lowered {
            Ok(imp) => lines.push(LineImpl {
                matcher,
                imp,
                weighted: l.confidence.as_deref() == Some("weighted"),
                line: *line,
            }),
            Err(e) => refused.push((format!("metric {name} (line {line})"), e)),
        }
    }
    Ok(Arc::new(MetricFunc {
        name: name.to_string(),
        ty: m.ty.clone(),
        lines,
        cap: cap_of(b),
        situated,
    }))
}

/// The plan Orient runs: the binding's situation kinds with their finders, places and members, every supported metric,
/// and each kind's vector: the support lines covering the kind in the binding's order, their open arguments filled (a
/// side: the own side and the opponent, a ratio only the opponent, the own side never with a tier; a tier:
/// `remembered`, the tier the binding's rules read; any other argument the line's value, else the entry is left out).
/// `None`: the binding declares no situation.
pub fn plan(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Option<Plan>, String> {
    let ks = kinds(b);
    if b.situations.is_empty() {
        return Ok(None);
    }
    let player = t
        .kind("player")
        .ok_or("the binding's executor has no player kind")?;
    let me = Val::Ent(player, -1);
    let idx = |n: &str| ks.iter().position(|k| k.name == n);
    let mut kinds_out = Vec::new();
    for (i, k) in ks.iter().enumerate() {
        let parent = k.parent.as_deref().and_then(idx);
        let anchor_of = |n: Option<usize>| {
            n.and_then(|p| ks[p].anchor.clone())
                .unwrap_or_else(|| "player".into())
        };
        let found_by = match (&k.found_by, parent) {
            (Some(e), Some(_)) => Some(Arc::new(func(
                &format!("found by of {}", k.name),
                e,
                &[("anchor".into(), anchor_of(parent))],
                b,
                t,
                params,
            )?)),
            _ => None,
        };
        let own = [(
            "anchor".to_string(),
            k.anchor.clone().unwrap_or_else(|| "player".into()),
        )];
        let places = match &k.places {
            Some(e) => Some(Arc::new(func(
                &format!("places of {}", k.name),
                e,
                &own,
                b,
                t,
                params,
            )?)),
            None => None,
        };
        let members = match &k.members {
            Some(e) => Some(Arc::new(func(
                &format!("members of {}", k.name),
                e,
                &own,
                b,
                t,
                params,
            )?)),
            None => None,
        };
        let anchor_host = k.anchor.as_deref().and_then(|a| t.kind(a));
        kinds_out.push(KindDef {
            name: k.name.clone(),
            parent,
            depth: depth_of(&ks, i),
            anchor: k.anchor.clone(),
            anchor_host,
            partition: k.partition(),
            found_by,
            places,
            members,
        });
    }
    let mut refused = Vec::new();
    let mut metrics = BTreeMap::new();
    let names: BTreeSet<String> = b
        .metric_support
        .iter()
        .map(|(l, _)| l.name.clone())
        .collect();
    for n in &names {
        if metric_decl(b, n).is_some() {
            metrics.insert(n.clone(), metric_func_with(b, t, params, n, &mut refused)?);
        }
    }
    // The vectors.
    let side_val = |w: &str| {
        SIDES
            .iter()
            .find(|s| s.0 == w)
            .map(|s| Val::Ent(player, s.1))
    };
    let tier_val = |t: u8| Val::Ent(TIER_KIND, t as i64);
    let mut vectors: Vec<Vec<VecEntry>> = vec![Vec::new(); ks.len()];
    for (l, _) in &b.metric_support {
        let Some(m) = metric_decl(b, &l.name) else {
            continue;
        };
        if !metrics.get(&l.name).is_some_and(|f| !f.lines.is_empty()) {
            continue;
        }
        let largs: Vec<Expr> = l.args.clone().unwrap_or_default();
        let situated = m.params.first().is_some_and(|p| p.1 == "situation");
        let covered: Vec<usize> = (0..ks.len())
            .filter(|&k| match (situated, largs.first()) {
                (true, Some(Expr::Path { parts, .. })) => {
                    parts.len() == 1 && parts[0] == ks[k].name
                }
                (true, None) => true,
                (true, Some(_)) => false,
                (false, _) => ks[k].parent.is_none(),
            })
            .collect();
        // The entries' arguments after the situation: each a list of (value, word), expanded.
        let mut rows: Vec<Vec<(Val, String)>> = vec![Vec::new()];
        let mut ok = true;
        let start = usize::from(situated);
        for (i, (_, k)) in m.params.iter().enumerate().skip(start) {
            let given = largs.get(i);
            let word = match given {
                Some(Expr::Path { parts, .. }) if parts.len() == 1 => Some(parts[0].clone()),
                _ => None,
            };
            let last = i + 1 == m.params.len();
            let mut next = Vec::new();
            for row in &rows {
                let own = row
                    .iter()
                    .any(|(v, _)| Some(v) == side_val("self").as_ref());
                let options: Vec<Option<(Val, String)>> = match (k.as_str(), word.as_deref()) {
                    ("player", Some(w)) if side_val(w).is_some() => {
                        vec![side_val(w).map(|v| (v, w.to_string()))]
                    }
                    ("player", _) if m.ty == StdType::Ratio => {
                        vec![side_val("opponent").map(|v| (v, "opponent".to_string()))]
                    }
                    ("player", _) => vec![
                        side_val("self").map(|v| (v, "self".to_string())),
                        side_val("opponent").map(|v| (v, "opponent".to_string())),
                    ],
                    ("tier", Some(w)) if TIERS.iter().any(|x| x.0 == w) => vec![TIERS
                        .iter()
                        .find(|x| x.0 == w)
                        .map(|x| (tier_val(x.1), w.to_string()))],
                    ("tier", _) if own && last => vec![None],
                    ("tier", _) if own => vec![Some((tier_val(situ::SEEN), "seen".into()))],
                    ("tier", _) => vec![Some((tier_val(situ::REMEMBERED), "remembered".into()))],
                    (_, Some(_)) | (_, None) => match given.and_then(|e| {
                        constant(e, b, t, params).map(|v| (Val::Num(v), expr_text(e)))
                    }) {
                        Some(x) => vec![Some(x)],
                        None => {
                            ok = false;
                            vec![]
                        }
                    },
                };
                for o in options {
                    let mut r = row.clone();
                    if let Some(x) = o {
                        r.push(x);
                    }
                    next.push(r);
                }
            }
            rows = next;
        }
        if !ok {
            continue;
        }
        for k in covered {
            for row in &rows {
                let args: Vec<Val> = row.iter().map(|x| x.0.clone()).collect();
                let label = format!(
                    "{}({})",
                    l.name,
                    row.iter()
                        .map(|x| x.1.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let e = VecEntry {
                    metric: l.name.clone(),
                    args,
                    label,
                };
                if !vectors[k]
                    .iter()
                    .any(|x| x.metric == e.metric && x.args == e.args)
                {
                    vectors[k].push(e);
                }
            }
        }
    }
    // (A record's `max` bounds it; else the language's default. The binding's `memory max` is its logs' and tallies'
    // budget per player, not a record's.)
    let record_max = situ::RECORD_MAX;
    Ok(Some(Plan {
        kinds: kinds_out,
        vectors,
        metrics,
        cap: cap_of(b),
        budget: number_of(b, "assess budget").map_or(situ::ASSESS_BUDGET, |n| n.max(1) as u32),
        record_max,
        step_ms: b.trend_step_ms(),
        me,
        refused,
    }))
}

/// A metric read as an outcome evaluates it (a margin's, a deficit's): its arguments as functions of the loop's.
fn metric_call(
    e: &Expr,
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<MetricCall, String> {
    let Expr::Call { name, args, line } = e else {
        return fault(
            e.line(),
            "a margin or a deficit reads a metric (`m(situation(x), ...)`)",
        );
    };
    if !b.metric_support.iter().any(|(l, _)| l.name == *name) {
        return fault(*line, format!("`{name}` is no metric the binding supports"));
    }
    let metric = metric_func(b, t, params, name).map_err(|e| format!("line {line}: {e}"))?;
    let args = args
        .iter()
        .map(|a| func(name, &a.e, typed, b, t, params))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MetricCall {
        label: expr_text(e),
        metric,
        args,
    })
}

fn reason(
    r: &Reason,
    name: &str,
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<outcome::Reason, String> {
    Ok(match r {
        Reason::When(e) => outcome::Reason::When(func(name, e, typed, b, t, params)?),
        Reason::On(names) => outcome::Reason::On(names.clone()),
    })
}

fn informs(
    x: &Extra,
    name: &str,
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Vec<InformDef>, String> {
    x.informs
        .iter()
        .map(|i| {
            Ok(InformDef {
                report: i.report.clone(),
                args: i
                    .args
                    .iter()
                    .map(|a| func(name, &a.e, typed, b, t, params))
                    .collect::<Result<Vec<_>, String>>()?,
                cond: match &i.cond {
                    Some(c) => Some(func(name, c, typed, b, t, params)?),
                    None => None,
                },
            })
        })
        .collect()
}

/// `name(arguments)` as the record writes it, without the arguments' labels.
fn call_text(name: &str, args: &[Arg]) -> String {
    let args: Vec<String> = args.iter().map(|a| expr_text(&a.e)).collect();
    format!("{name}({})", args.join(", "))
}

/// `name(arguments)` with their labels.
pub(super) fn call_text_labelled(name: &str, args: &[Arg]) -> String {
    let args: Vec<String> = args
        .iter()
        .map(|a| {
            let text = expr_text(&a.e);
            a.label
                .as_ref()
                .map_or(text.clone(), |l| format!("{l}: {text}"))
        })
        .collect();
    format!("{name}({})", args.join(", "))
}

/// An escalation's asks, an ask's assets a function of `typed`; `name` names that function.
pub(super) fn asks(
    name: &str,
    asks: &[Ask],
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Vec<AskDef>, String> {
    asks.iter()
        .map(|a| {
            Ok(match a {
                Ask::Assets(e, k) => AskDef::Assets(func(name, e, typed, b, t, params)?, k.clone()),
                Ask::Authority(c) => AskDef::Authority(call_text(&c.name, &c.args)),
                Ask::Decide(n) => AskDef::Decide(n.clone()),
            })
        })
        .collect()
}

/// A loop's assess items besides its plain `continue while`: the continue's margin, trend and reports, the aborts, the
/// changes with their plans or proposals. `typed`: the loop's parameters (each outcome is a function of them).
pub fn outcomes(
    name: &str,
    items: &[LoopItem],
    typed: &[(String, String)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<Outcomes, String> {
    let mut o = Outcomes::default();
    for it in items {
        match it {
            LoopItem::Continue(_, x) => {
                let margin = match &x.margin {
                    Some((m, against)) => Some((
                        metric_call(m, typed, b, t, params)?,
                        func(name, against, typed, b, t, params)?,
                    )),
                    None => None,
                };
                let trend = match &x.trend {
                    Some(e) => Some(
                        constant(e, b, t, params).ok_or(format!(
                            "line {}: a trend's window is a parameter or a time",
                            e.line()
                        ))? / MILLI,
                    ),
                    None => None,
                };
                if margin.is_some() || trend.is_some() || !x.informs.is_empty() {
                    o.cont = Some(ContinueDef {
                        margin,
                        trend,
                        informs: informs(x, name, typed, b, t, params)?,
                    });
                }
            }
            LoopItem::Abort(r, x) => {
                if let Reason::On(ns) = r {
                    if let Some(n) = ns.iter().find(|n| !b.events.contains_key(n.as_str())) {
                        return Err(format!("`abort on {n}`: the runtime reads `on` an event (an expectation's failure is no event)"));
                    }
                }
                o.aborts.push(AbortDef {
                    reason: reason(r, name, typed, b, t, params)?,
                    frees: x
                        .frees
                        .iter()
                        .map(|c| call_text(&c.name, &c.args))
                        .collect(),
                    informs: informs(x, name, typed, b, t, params)?,
                });
            }
            LoopItem::Change(r, plan, x) => {
                o.changes.push(ChangeDef {
                    reason: reason(r, name, typed, b, t, params)?,
                    to: Some(call_text(&plan.verb, &plan.args)),
                    proposal: None,
                    informs: informs(x, name, typed, b, t, params)?,
                });
            }
            LoopItem::Propose(r, p, x) => {
                let Some(Expr::Bin {
                    op, l, r: needed, ..
                }) = &p.deficit
                else {
                    return fault(
                        p.line,
                        "a proposal's deficit is `m(...) >= e` or `<= e` (check 59)",
                    );
                };
                let at_least = match op {
                    BinOp::Ge => true,
                    BinOp::Le => false,
                    _ => {
                        return fault(
                            p.line,
                            "a proposal's deficit is `m(...) >= e` or `<= e` (check 59)",
                        )
                    }
                };
                let mut options = Vec::new();
                for op in &p.options {
                    let (what, escalate) = match &op.body {
                        OptionBody::Action(a) => (
                            match a {
                                Action::Call { name, args, .. } => call_text(name, args),
                                _ => "an action".to_string(),
                            },
                            None,
                        ),
                        OptionBody::Plan(e) => {
                            (format!("plan {}", call_text(&e.verb, &e.args)), None)
                        }
                        OptionBody::Escalate(x) => (
                            format!("escalate to {}", x.to),
                            Some(EscalateDef {
                                to: x.to.clone(),
                                asks: asks(name, &x.asks, typed, b, t, params)?,
                            }),
                        ),
                    };
                    options.push(OptionDef {
                        name: op.name.clone(),
                        what,
                        escalate,
                        cost: match &op.cost {
                            Some(e) => Some(func(name, e, typed, b, t, params)?),
                            None => None,
                        },
                        effect: match &op.effect {
                            Some(e) => Some(func(name, e, typed, b, t, params)?),
                            None => None,
                        },
                        own: op.authority == "own",
                    });
                }
                // `propose from T [max k]`.
                let from = match &p.from {
                    Some((tn, max)) => Some(outcome::FromDef {
                        table: super::tables::table(b, t, params, tn)
                            .map_err(|e| format!("line {}: {e}", p.line))?,
                        max: match max {
                            Some(e) => Some(func(name, e, typed, b, t, params)?),
                            None => None,
                        },
                        limit: number_of(b, "proposal max").map_or(3, |n| n.max(0) as usize),
                    }),
                    None => None,
                };
                let proposal = ProposalDef {
                    deficit: metric_call(l, typed, b, t, params)?,
                    at_least,
                    needed: func(name, needed, typed, b, t, params)?,
                    options,
                    from,
                };
                o.changes.push(ChangeDef {
                    reason: reason(r, name, typed, b, t, params)?,
                    to: None,
                    proposal: Some(proposal),
                    informs: informs(x, name, typed, b, t, params)?,
                });
            }
            _ => {}
        }
    }
    Ok(o)
}
