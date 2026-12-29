//! Response tables in the compiler: band sets (`band_func`), response tables with their rows (`table`; a shared table's
//! rows outside the binding's subset are dropped here, as the checker lists them), ranking policies with their curves,
//! the uses `takes T` (a goal's or a rule's adoption within the throttle) and `choose P from T`, and the reads
//! `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)` with bands and rows as values. The runtime is
//! `respond.rs`.

use super::*;
use crate::check::tables as check_o;
use crate::respond::{
    self, BandFunc, BandRead, Cand, CostKind, Curve, Cut, EffectFunc, Input, KeyM, Policy, Rank,
    RespFunc, RowFunc, Table,
};
use crate::situ;

const S: [(&str, &str); 1] = [("s", "situation")];

fn typed_s() -> Vec<(String, String)> {
    S.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// A constant expression's value (thousandths), or why not.
fn konst(
    e: &Expr,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    what: &str,
) -> Result<i64, String> {
    assess::constant(e, b, t, params).ok_or(format!(
        "line {}: {what} is no constant of the data",
        e.line()
    ))
}

/// The player `self` of the host's table.
fn me(t: &HostTable) -> Val {
    Val::Ent(t.kind("player").unwrap_or(0), -1)
}

/// `situation(x)` of a goal's key: the kind anchored on the key's kind (the first by depth and name), or the key itself.
pub(super) struct SitOf {
    by: Vec<(u16, usize)>,
}

impl SitOf {
    pub(super) fn new(b: &Binding, t: &HostTable) -> SitOf {
        let ks = assess::kinds(b);
        let mut order: Vec<usize> = (0..ks.len()).collect();
        order.sort_by_key(|&i| (assess::depth_of(&ks, i), ks[i].name.clone()));
        let mut by: Vec<(u16, usize)> = Vec::new();
        for i in order {
            if let Some(hk) = ks[i].anchor.as_deref().and_then(|a| t.kind(a)) {
                if !by.iter().any(|x| x.0 == hk) {
                    by.push((hk, i));
                }
            }
        }
        SitOf { by }
    }

    pub(super) fn of(&self, key: &Val) -> Option<Val> {
        if situ::situation_of(key).is_some() {
            return Some(key.clone());
        }
        match key {
            Val::Ent(k, _) => self
                .by
                .iter()
                .find(|x| x.0 == *k)
                .map(|x| situ::situation_val(x.1, key.clone())),
            _ => None,
        }
    }
}

/// A band set as the runtime reads it.
pub fn band_func(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    name: &str,
) -> Result<Arc<BandFunc>, String> {
    let (d, line, _) = b.bands.get(name).ok_or(format!("no band set `{name}`"))?;
    let typed = typed_s();
    let all = b.band_names();
    let gidx = |n: &str| all.iter().position(|x| x == n).map_or(-1, |i| i as i64);
    let (read, cut, names, values, ratio) = match &d.shape {
        BandShape::Exact => {
            let e = check_o::exact_enum(b, &d.of).ok_or(format!(
                "line {line}: the exact key `{name}` reads no enum of the binding"
            ))?;
            let names: Vec<String> = b.enums.get(&e).cloned().unwrap_or_default();
            let map: Vec<(Val, usize)> = names
                .iter()
                .enumerate()
                .filter_map(|(i, n)| b.enum_code(n).map(|j| (respond::enum_val(j), i)))
                .collect();
            let values = map.iter().map(|x| x.0.clone()).collect();
            (
                BandRead::Exact(assess::func(name, &d.of, &typed, b, t, params)?),
                Cut::Exact(map),
                names,
                values,
                false,
            )
        }
        shape => {
            let (m, w) = check_o::band_read(&d.of);
            let Some(Expr::Call {
                name: mname, args, ..
            }) = m
            else {
                return fault(*line, format!("the band set `{name}` reads no metric"));
            };
            let metric = assess::metric_func(b, t, params, mname)
                .map_err(|e| format!("line {line}: {e}"))?;
            let skip = usize::from(metric.situated);
            let fargs = args
                .iter()
                .skip(skip)
                .map(|a| assess::func(name, &a.e, &typed, b, t, params))
                .collect::<Result<Vec<_>, _>>()?;
            let trend = match w {
                Some(w) => Some(konst(w, b, t, params, "a trend's window")? / MILLI),
                None => None,
            };
            let ratio = trend.is_none() && metric.ty == StdType::Ratio;
            let cut = match shape {
                BandShape::Cuts { cuts, .. } => Cut::Cuts(
                    cuts.iter()
                        .map(|c| konst(c, b, t, params, "a cut"))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                BandShape::Ranges { ranges, overlap } => {
                    let mut v = Vec::new();
                    for r in ranges {
                        let lo = match &r.lo {
                            Some(e) => Some(konst(e, b, t, params, "a range's bound")?),
                            None => None,
                        };
                        let hi = match &r.hi {
                            Some(e) => Some(konst(e, b, t, params, "a range's bound")?),
                            None => None,
                        };
                        v.push((lo, hi));
                    }
                    Cut::Ranges {
                        ranges: v,
                        narrowest: overlap.as_deref() == Some("narrowest"),
                    }
                }
                BandShape::Exact => unreachable!(),
            };
            let names = d.names();
            let values = names
                .iter()
                .map(|n| Val::Ent(respond::BAND_KIND, gidx(n)))
                .collect();
            (
                BandRead::Metric {
                    metric,
                    args: fargs,
                    trend,
                },
                cut,
                names,
                values,
                ratio,
            )
        }
    };
    let hysteresis = match &d.hysteresis {
        Some(e) => Some(konst(e, b, t, params, "a hysteresis")?),
        None => None,
    };
    let hold = match &d.hold {
        Some(e) => Some(konst(e, b, t, params, "a hold")? / MILLI),
        None => None,
    };
    let need = match &d.need {
        Some((tier, c)) => Some((
            match tier {
                Tier::Seen => situ::SEEN,
                Tier::Remembered => situ::REMEMBERED,
                Tier::Believed => situ::BELIEVED,
            },
            match c {
                Some(e) => Some(konst(e, b, t, params, "a confidence")?),
                None => None,
            },
        )),
        None => None,
    };
    Ok(Arc::new(BandFunc {
        name: name.to_string(),
        names,
        values,
        unknown: Val::Ent(respond::BAND_KIND, gidx("unknown")),
        read,
        cut,
        ratio,
        hysteresis,
        hold,
        need,
        step_ms: b.trend_step_ms(),
    }))
}

/// A curve's points from the data (`key.x0`, `key.y0`, ...), thousandths.
fn curve(parts: &[String], params: &BTreeMap<String, f64>) -> Result<Curve, String> {
    let key = parts.join(".");
    let mut pts = Vec::new();
    for i in 0.. {
        let (Some(x), Some(y)) = (
            params.get(&format!("{key}.x{i}")),
            params.get(&format!("{key}.y{i}")),
        ) else {
            break;
        };
        pts.push((
            (x * MILLI as f64).round() as i64,
            (y * MILLI as f64).round() as i64,
        ));
    }
    if pts.is_empty() {
        return Err(format!(
            "the curve `{key}` has no points in the data (`{key}.x0`, `{key}.y0`, ...)"
        ));
    }
    Ok(Curve(pts))
}

/// A ranking policy.
fn policy(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    name: &str,
) -> Result<Arc<Policy>, String> {
    let (p, _, _) = b.policies.get(name).ok_or(format!("no policy `{name}`"))?;
    let mut considers = Vec::new();
    for (n, input, c, line) in &p.considers {
        let i = Input::of(input).ok_or(format!("line {line}: `{input}` is no policy input"))?;
        considers.push((
            n.clone(),
            i,
            curve(c, params).map_err(|e| format!("line {line}: {e}"))?,
        ));
    }
    let opt = |e: &Option<Expr>, what: &str| -> Result<Option<i64>, String> {
        match e {
            Some(e) => Ok(Some(konst(e, b, t, params, what)?)),
            None => Ok(None),
        }
    };
    Ok(Arc::new(Policy {
        name: name.to_string(),
        considers,
        weight: opt(&p.weight, "a weight")?,
        inertia: opt(&p.inertia, "an inertia")?,
        edge: opt(&p.edge, "an edge")?.unwrap_or(respond::EDGE),
        at_most: opt(&p.at_most, "a throttle")?.map(|k| (k / MILLI).max(0) as usize),
    }))
}

/// A row's response, lowered with `s` its parameter.
fn resp(
    r: &Response,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<(RespFunc, String), String> {
    let typed = typed_s();
    Ok(match r {
        Response::Action(a) => {
            let what = match a {
                Action::Call { name, args, .. } => assess::call_text_labelled(name, args),
                _ => "an action".into(),
            };
            let mut c = Comp::new(b, t, params).named(&what);
            let ps: Vec<usize> = typed.iter().map(|p| c.slot(&p.0)).collect();
            for (s, p) in ps.iter().zip(&typed) {
                c.kinds.insert(*s, p.1.clone());
            }
            let act = c.act_only(a)?;
            (
                RespFunc::Action(ActFunc {
                    slots: c.slots,
                    params: ps,
                    act,
                }),
                what,
            )
        }
        Response::Goal { name, args, .. } => {
            let fs = args
                .iter()
                .map(|a| assess::func(name, &a.e, &typed, b, t, params))
                .collect::<Result<Vec<_>, _>>()?;
            (
                RespFunc::Goal(name.clone(), fs),
                format!("goal {}", assess::call_text_labelled(name, args)),
            )
        }
        Response::Plan(p) => {
            let w = format!("plan {}", assess::call_text_labelled(&p.verb, &p.args));
            (RespFunc::Plan(w.clone()), w)
        }
        Response::Escalate(x) => (
            RespFunc::Escalate {
                to: x.to.clone(),
                asks: assess::asks("ask", &x.asks, &typed, b, t, params)?,
            },
            format!("escalate to {}", x.to),
        ),
    })
}

#[allow(clippy::too_many_arguments)]
fn row(
    name: &str,
    when: &[(String, KeyMatch)],
    r: &Response,
    cond: Option<&Expr>,
    cost: Option<&Expr>,
    effects: &[RowEffect],
    own: bool,
    order: usize,
    keys: &[(String, Arc<BandFunc>)],
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
) -> Result<RowFunc, String> {
    let typed = typed_s();
    let mut km = Vec::new();
    let mut specificity = 0;
    for (k, bf) in keys {
        let pos = |x: &String| {
            bf.names
                .iter()
                .position(|n| n == x)
                .ok_or(format!("the row `{name}`: `{k}` has no band `{x}`"))
        };
        km.push(match when.iter().find(|w| &w.0 == k).map(|w| &w.1) {
            None | Some(KeyMatch::Any) => KeyM::Any,
            Some(KeyMatch::Unknown) => {
                specificity += 1;
                KeyM::Unknown
            }
            Some(KeyMatch::Is(x)) => {
                specificity += 1;
                KeyM::In(vec![pos(x)?])
            }
            Some(KeyMatch::In(xs)) => {
                specificity += 1;
                KeyM::In(xs.iter().map(pos).collect::<Result<Vec<_>, _>>()?)
            }
        });
    }
    let cond = match cond {
        Some(e) => Some(assess::func(name, e, &typed, b, t, params)?),
        None => None,
    };
    let cost = match cost {
        Some(e) => {
            let kind = match check_o::cost_dim(b, e) {
                Some(d) if d == Dim::of("value") => CostKind::Value,
                Some(d) if d == Dim::of("time") => CostKind::Time,
                _ => CostKind::Other,
            };
            Some((assess::func(name, e, &typed, b, t, params)?, kind))
        }
        None => None,
    };
    let mut fx = Vec::new();
    for e in effects {
        let Expr::Call {
            name: m,
            args,
            line,
        } = &e.metric
        else {
            return fault(e.line, "an effect reads a metric");
        };
        let metric =
            assess::metric_func(b, t, params, m).map_err(|x| format!("line {line}: {x}"))?;
        let skip = usize::from(metric.situated);
        let fargs = args
            .iter()
            .skip(skip)
            .map(|a| assess::func(name, &a.e, &typed, b, t, params))
            .collect::<Result<Vec<_>, _>>()?;
        let within = match &e.within {
            Some(d) => Some(konst(d, b, t, params, "an effect's `within`")? / MILLI),
            None => None,
        };
        fx.push(EffectFunc {
            metric,
            args: fargs,
            becomes: assess::func(name, &e.becomes, &typed, b, t, params)?,
            within,
        });
    }
    let (resp, what) = resp(r, b, t, params)?;
    Ok(RowFunc {
        name: name.to_string(),
        order,
        keys: km,
        specificity,
        cond,
        cost,
        effects: fx,
        own,
        what,
        resp,
    })
}

/// A response table as the runtime reads it: its keys, its rows in declaration order (a shared table's rows outside the
/// binding's subset left out), its `otherwise`, its ranking, the normalisers of its costs.
pub fn table(
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    name: &str,
) -> Result<Arc<Table>, String> {
    let (d, line, shared) = b
        .tables
        .get(name)
        .ok_or(format!("no response table `{name}`"))?;
    let ks = assess::kinds(b);
    let kind = ks
        .iter()
        .position(|k| k.name == d.kind)
        .ok_or(format!("line {line}: no situation kind `{}`", d.kind))?;
    let mut keys = Vec::new();
    for (k, bs, _) in &d.keys {
        keys.push((k.clone(), band_func(b, t, params, bs)?));
    }
    let mut rows = Vec::new();
    for (order, r) in d.rows.iter().enumerate() {
        if *shared && !check_o::outside(b, &r.respond).is_empty() {
            continue;
        }
        rows.push(
            row(
                &r.name,
                &r.when,
                &r.respond,
                r.cond.as_ref(),
                r.cost.as_ref(),
                &r.effects,
                r.authority == "own",
                order,
                &keys,
                b,
                t,
                params,
            )
            .map_err(|e| format!("the row `{}` of `{name}`: {e}", r.name))?,
        );
    }
    let otherwise = match &d.otherwise {
        Some((o, _)) if !(*shared && !check_o::outside(b, o).is_empty()) => Some(row(
            "otherwise",
            &[],
            o,
            None,
            None,
            &[],
            !o.is_escalate(),
            d.rows.len(),
            &keys,
            b,
            t,
            params,
        )?),
        _ => None,
    };
    let rank = match &d.rank {
        None => Rank::Default,
        Some(p) if p.len() == 1 => Rank::Policy(policy(b, t, params, &p[0])?),
        Some(p) => Rank::Param(assess::func(
            "rank by",
            &Expr::Path {
                parts: p.clone(),
                unit: None,
                line: *line,
            },
            &[],
            b,
            t,
            params,
        )?),
    };
    let policies = b
        .policy_order
        .iter()
        .map(|n| policy(b, t, params, n))
        .collect::<Result<Vec<_>, _>>()?;
    let side = |w: i64| Val::Ent(t.kind("player").unwrap_or(0), w);
    let stakes = if b.metric_support.iter().any(|(l, _)| l.name == "force") {
        assess::metric_func(b, t, params, "force")
            .ok()
            .map(|f| (f, side(-1), side(-2)))
    } else {
        None
    };
    let ahead = match &ks[kind].window {
        Some((_, a)) => assess::constant(a, b, t, params).map(|v| v / MILLI),
        None => None,
    };
    let row_index = b
        .row_names()
        .into_iter()
        .enumerate()
        .filter_map(|(i, n)| {
            n.strip_prefix(&format!("{name}."))
                .map(|r| (r.to_string(), i as i64))
        })
        .collect();
    Ok(Arc::new(Table {
        name: name.to_string(),
        kind,
        root: ks[kind].parent.is_none(),
        keys,
        rows,
        otherwise,
        rank,
        policies,
        stakes,
        ahead,
        row_index,
        me: me(t),
        cap: assess::cap_of(b),
    }))
}

/// A form's `takes T [rows | except]`.
pub struct TakesDef {
    table: Arc<Table>,
    rows: Vec<String>,
    except: bool,
    sit: SitOf,
}

impl TakesDef {
    fn allows(&self, row: &str) -> bool {
        self.rows.is_empty() || (self.rows.iter().any(|r| r == row) != self.except)
    }

    /// The goal's instances adopt the table's candidates for their situations, within the throttle across them (one
    /// parent's instances in one think): an adopted action's effect joins the instance's effects, the row is recorded.
    pub(super) fn adopt_into(&self, h: &dyn Host, out: &mut [GoalInst]) -> Res<()> {
        let mut evals = Vec::new();
        let mut owner = Vec::new();
        for (i, inst) in out.iter().enumerate() {
            let Some(s) = self.sit.of(&inst.key) else {
                continue;
            };
            for x in self.table.instances_for(h, &s) {
                let mut e = self.table.evaluate(h, &x)?;
                e.cands.retain(|c| self.allows(&c.row));
                evals.push(e);
                owner.push(i);
            }
        }
        for (j, c) in self.table.adopt_indexed(h, &evals)? {
            self.table.adopted(h, &c);
            let inst = &mut out[owner[j]];
            inst.effects.extend(c.effect.clone());
            inst.adopted.push(c);
        }
        Ok(())
    }

    /// A rule's adoption: the root situation's candidates.
    pub(super) fn adopt_root(&self, h: &dyn Host) -> Res<Vec<Cand>> {
        let mut evals = Vec::new();
        for x in self.table.instances_for(h, &Val::None) {
            let mut e = self.table.evaluate(h, &x)?;
            e.cands.retain(|c| self.allows(&c.row));
            evals.push(e);
        }
        let out: Vec<Cand> = self
            .table
            .adopt_indexed(h, &evals)?
            .into_iter()
            .map(|x| x.1)
            .collect();
        for c in &out {
            self.table.adopted(h, c);
        }
        Ok(out)
    }
}

/// A form's `takes` clauses, lowered (a rule's only of a root kind's table: a rule has no instance).
pub(super) fn takes(
    f: &Form,
    b: &Binding,
    t: &HostTable,
    params: &BTreeMap<String, f64>,
    rule: bool,
) -> Result<Vec<TakesDef>, String> {
    let mut out = Vec::new();
    for cl in &f.clauses {
        let C::Takes {
            table: name,
            rows,
            except,
        } = &cl.c
        else {
            continue;
        };
        let tb = table(b, t, params, name).map_err(|e| format!("line {}: {e}", cl.line))?;
        if rule && !tb.root {
            return fault(cl.line, format!("a rule's `takes {name}` reads a root kind's table (a rule has no instance of `{name}`'s kind)"));
        }
        out.push(TakesDef {
            table: tb,
            rows: rows.clone(),
            except: *except,
            sit: SitOf::new(b, t),
        });
    }
    Ok(out)
}

impl Comp<'_> {
    /// `choose P from T default first | r`: the instance's situation (a goal's first `each` name; else the root).
    pub(super) fn choose_from(&mut self, name: &str, default: &str) -> Result<CAct, String> {
        let table = table(self.b, self.t, self.params, name)?;
        let slot = self.form_sit.clone().and_then(|v| self.lookup(&v));
        let sit: Ex = match slot {
            Some(slot) => {
                let of = SitOf::new(self.b, self.t);
                Box::new(move |fr, _| Ok(of.of(&fr.slots[fr.base + slot]).unwrap_or(Val::None)))
            }
            None => Box::new(|_, _| Ok(Val::None)),
        };
        Ok(CAct::Choose {
            table,
            sit,
            default: default.to_string(),
        })
    }

    /// A row (`T.r`) or a band named as a value.
    pub(super) fn tables_value(&self, parts: &[String]) -> Option<Val> {
        let b = self.b;
        if parts.len() == 2 && b.tables.contains_key(&parts[0]) {
            let n = parts.join(".");
            return b
                .row_names()
                .iter()
                .position(|x| *x == n)
                .map(|i| Val::Ent(respond::ROW_KIND, i as i64));
        }
        if parts.len() != 1
            || b.bands.is_empty()
            || b.defines.contains_key(&parts[0])
            || b.queries.contains_key(&parts[0])
            || b.list("enum").contains(&parts[0])
        {
            return None;
        }
        b.band_names()
            .iter()
            .position(|x| *x == parts[0])
            .map(|i| Val::Ent(respond::BAND_KIND, i as i64))
    }

    /// `band(B, s)`, `matched(T, s)`, `fit(T.r, s)`, `rank(T.r, s)` (`None`: not one of them).
    pub(super) fn tables_call(
        &mut self,
        name: &str,
        args: &[Arg],
        line: u32,
    ) -> Option<Result<Ex, String>> {
        let b = self.b;
        let first = match args.first().map(|a| &a.e) {
            Some(Expr::Path { parts, .. }) => parts.clone(),
            _ => return None,
        };
        if args.len() != 2 || self.lookup(&first[0]).is_some() {
            return None;
        }
        let fault = move |msg: String| Fault { line, msg };
        match name {
            "band" if first.len() == 1 && b.bands.contains_key(&first[0]) => Some((|| {
                let bf = band_func(b, self.t, self.params, &first[0])?;
                let s = self.expr(&args[1].e)?;
                Ok(Box::new(move |fr: &mut Frame, h: &dyn Host| {
                    let sv = s(fr, h)?;
                    let key = (bf.name.clone(), sv.clone());
                    let mut st = h
                        .table_states()
                        .and_then(|o| o.bands.borrow_mut().remove(&key))
                        .unwrap_or_default();
                    let e = bf.step(h, &sv, &mut st, h.now(), respond::EDGE);
                    if let Some(o) = h.table_states() {
                        o.bands.borrow_mut().insert(key, st);
                    }
                    Ok(bf.value_of(e?.band))
                }) as Ex)
            })()),
            "matched" if first.len() == 1 && b.tables.contains_key(&first[0]) => Some((|| {
                let tb = table(b, self.t, self.params, &first[0])?;
                let s = self.expr(&args[1].e)?;
                Ok(Box::new(move |fr: &mut Frame, h: &dyn Host| {
                    let sv = s(fr, h)?;
                    let mut v: Vec<Val> = Vec::new();
                    for i in tb.instances_for(h, &sv) {
                        v.extend(tb.evaluate(h, &i)?.cands.iter().map(|c| tb.row_val(&c.row)));
                    }
                    v.sort();
                    v.dedup();
                    Ok(Val::Set(Arc::new(v)))
                }) as Ex)
            })(
            )),
            "fit" | "rank" if first.len() == 2 && b.tables.contains_key(&first[0]) => {
                Some((|| {
                    let tb = table(b, self.t, self.params, &first[0])?;
                    let row = first[1].clone();
                    let s = self.expr(&args[1].e)?;
                    let fit = name == "fit";
                    Ok(Box::new(move |fr: &mut Frame, h: &dyn Host| {
                        let sv = s(fr, h)?;
                        let inst = tb.instances_for(h, &sv);
                        let Some(i) = inst.first() else {
                            return Ok(Val::Num(0));
                        };
                        let e = tb.evaluate(h, i).map_err(|x| fault(x.msg))?;
                        Ok(Val::Num(match e.cands.iter().position(|c| c.row == row) {
                            Some(p) if fit => e.cands[p].fit,
                            Some(p) => (p as i64 + 1) * MILLI,
                            None => 0,
                        }))
                    }) as Ex)
                })())
            }
            _ => None,
        }
    }
}
