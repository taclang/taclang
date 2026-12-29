//! Assessment in the checker: situation kinds and their nesting (check 56), the standard types and their arithmetic
//! (check 54), metric declarations and the binding's support of them (checks 55 and 57), evaluations (check 58), the
//! record, Assess's structured outcomes with proposals, escalation and reports (check 59). No metric is computed here
//! (the runtime is `situ.rs`).

use super::*;

/// The library's situation kinds and metric catalogue. A reference formula is written where it is a sum or quotient
/// over the core reads; the other metrics have a type, a roll-up and minimum readings only, and a binding supports them
/// by a query of its own (`by native`).
pub const ASSESS_LIBRARY: &str = "binding library {
  situation whole { sides self, opponent; anchor player; depth max 5; }
  situation area in whole { sides self, opponent; anchor region; siblings overlap; }
  situation boundary in whole { sides self, opponent; anchor boundary; siblings overlap; }
  situation encounter in boundary { sides self, opponent; anchor group; siblings partition; }
  situation group in encounter { sides self, opponent; anchor group; siblings partition; }
  situation holding in whole { sides self, opponent; anchor structure; siblings overlap; }
  -- The physical layer (with logistics).
  metric force(s: situation, N: player, T: tier): value roll sum needs value = sum over U in members(s, N, T) of value(U);
  metric force_ratio(s: situation, N: player, T: tier): ratio roll ratio_of_sums needs force = force(s, self) / force(s, N, T);
  metric commitment_share(s: situation, N: player, T: tier): share roll sum needs force = force(s, N, T) / force(root(s), N, T);
  metric exchange_rate(s: situation, N: player, T: tier): ratio roll ratio_of_sums needs rate, durability, value, reach;
  metric time_to_defeat(s: situation, N: player, T: tier): time roll min needs rate, durability, engage_cap;
  metric counter_share(s: situation, N: player, T: tier): share roll recompute needs counters, value, reach;
  metric composition(s: situation, N: player, T: tier, C: kind): share roll recompute needs force;
  metric control_share(s: situation, N: player): share roll recompute needs controls, worth
    = (sum over P in places(s) of (worth(P) if controls(N, P); 0 otherwise)) / (sum over P in places(s) of worth(P));
  metric frontage_ratio(s: situation, N: player, T: tier): ratio roll min needs frontage, engage_cap, reach;
  metric terrain_edge(s: situation, N: player, T: tier): ratio roll ratio_of_sums needs defender_multiplier;
  metric depth(s: situation, N: player, T: tier): time roll min needs arrival;
  metric reach_coverage(s: situation): share roll recompute needs reach, worth;
  metric arrival_gap(s: situation, N: player, T: tier): time roll min needs arrival;
  metric reaction_margin(s: situation, N: player, T: tier): time roll min needs reaction_time, arrival;
  metric closing_rate(s: situation, N: player, T: tier): rate(distance / s) roll max needs closing;
  metric initiative(s: situation, N: player, T: tier): share roll recompute needs reaction_time;
  metric income(s: situation, N: player): rate(value / min) roll sum needs income, upkeep;
  metric bank(N: player): value roll sum needs value;
  metric growth_room(s: situation, N: player): share roll recompute needs controls, worth;
  metric upkeep_load(N: player): ratio roll ratio_of_sums needs upkeep, income;
  metric payback_time(x: place): time roll max needs value, worth;
  metric economy_ratio(N: player, T: tier): ratio roll none needs income;
  metric reinforcement_rate(s: situation, N: player, T: tier): rate(value / s) roll sum needs arrival, output;
  metric supply_time(s: situation, N: player): time roll max needs arrival;
  metric sustain_time(s: situation): time roll min needs charges, ready, cooldown_left;
  metric resupply_coverage(s: situation, W: s): share roll recompute needs supply_time;
  metric readiness(s: situation, N: player, T: tier): share roll weighted by stakes needs ready;
  metric open_ways(s: situation, G: group): count roll min needs threat;
  metric blockage(s: situation, G: group): share roll max needs threat;
  metric exposure(s: situation, N: player, T: tier): time roll min needs engage_time;
  metric value_concentration(s: situation, N: player, T: tier): share roll max needs value;
  metric vital_threat(s: situation, N: player, T: tier): ratio roll max needs threat;
  -- The information and command layer (with communication and organisation).
  metric coverage(s: situation, W: s): share roll recompute needs age, worth
    = (sum over P in places(s) of (worth(P) if age(P) <= W; 0 otherwise)) / (sum over P in places(s) of worth(P));
  metric picture_age(s: situation, N: player, T: tier): time roll max needs age;
  metric confidence(s: situation, N: player): share roll weighted by stakes needs certainty;
  metric sharing(s: situation): share roll min;
  metric sharing_delay(s: situation): time roll max;
  metric intent_sharing(s: situation): share roll min;
  metric concealment(s: situation, N: player): share roll recompute needs visible_to;
  metric command_latency(s: situation): time roll max;
  metric control_load(N: player): ratio roll none;
  metric arrival_spread(s: situation, G: group, W: s): share roll min needs arriving_value;
  metric cohesion(G: group): share roll min;
  -- The moral layer (with posture); morale is a game's stat, so native only.
  metric morale(s: situation, N: player, T: tier): share roll min;
  metric break_margin(s: situation, N: player, T: tier): time roll min;
  metric suppression(s: situation, N: player, T: tier): share roll recompute;
  metric aggression(s: situation, N: player, T: tier): share roll recompute needs closing;
  metric opponent_commitment(s: situation, N: player, T: tier): share roll sum needs commitment_share = commitment_share(s, N, T);
}
";

/// The library's situation kinds and metrics, parsed once.
pub struct AssessLibrary {
    pub situations: BTreeMap<String, SituationDecl>,
    pub metrics: BTreeMap<String, MetricDecl>,
}

pub fn assess_library() -> &'static AssessLibrary {
    static LIB: std::sync::OnceLock<AssessLibrary> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        let src = [crate::Source {
            path: "library".into(),
            text: ASSESS_LIBRARY.into(),
            first_line: 1,
        }];
        let forms: Vec<Form> = crate::parse_all(&src)
            .into_iter()
            .filter_map(|p| p.form.ok())
            .collect();
        let b = Binding::from_forms(forms.iter());
        AssessLibrary {
            situations: b.situations.into_iter().map(|(k, v)| (k, v.0)).collect(),
            metrics: b.metrics.into_iter().map(|(k, v)| (k, v.0)).collect(),
        }
    })
}

/// The assessment's core terms and the parts of a reading (`tier`, `capped`, `confidence`): a subset lists the ones it
/// accepts among its reads.
pub const TERMS: [&str; 11] = [
    "situation",
    "parent",
    "root",
    "children",
    "members",
    "places",
    "was",
    "score",
    "tier",
    "capped",
    "confidence",
];

/// Is `agg` a legal roll-up of a metric of type `ty` over siblings that partition their parent (`partition`) or
/// overlap?
pub fn legal_roll(ty: &StdType, agg: &Aggregation, partition: bool) -> bool {
    use Aggregation as A;
    match ty {
        _ if matches!(agg, A::None) => true,
        StdType::Value | StdType::Count | StdType::Rate(_) => {
            matches!(agg, A::Min | A::Max) || (partition && matches!(agg, A::Sum))
        }
        StdType::Ratio => {
            matches!(agg, A::Min | A::Max) || (partition && matches!(agg, A::RatioOfSums))
        }
        StdType::Share => {
            matches!(agg, A::Min | A::Max | A::Weighted(_))
                || (partition && matches!(agg, A::Sum | A::Recompute))
        }
        StdType::Time | StdType::Distance => matches!(agg, A::Min | A::Max),
        StdType::Score => matches!(agg, A::Min | A::Weighted(_)),
    }
}

/// The legal roll-ups of a type, as a message lists them.
fn legal_list(ty: &StdType) -> &'static str {
    match ty {
        StdType::Value | StdType::Count | StdType::Rate(_) => "sum, min, max over a partition; min, max over overlap",
        StdType::Ratio => "ratio_of_sums, min, max over a partition; min, max over overlap",
        StdType::Share => "sum (disjoint parts), recompute, min, max, weighted over a partition; min, max, weighted over overlap",
        StdType::Time => "min, max (a sum only over children ordered `then`)",
        StdType::Distance => "min, max",
        StdType::Score => "weighted by stakes, min",
    }
}

const FIXED: [&str; 7] = [
    "self",
    "opponent",
    "any",
    "ally",
    "seen",
    "remembered",
    "believed",
];

impl Ck<'_> {
    /// A situation kind of the binding; the library's too when the binding has no subset (the whole language).
    pub(super) fn kind_decl(&self, n: &str) -> Option<SituationDecl> {
        let b = self.cx.b;
        b.situations.get(n).map(|x| x.0.clone()).or_else(|| {
            if b.subset.is_none() {
                assess_library().situations.get(n).cloned()
            } else {
                None
            }
        })
    }

    /// The kinds nested in `n` (`in n`).
    fn child_kinds(&self, n: &str) -> Vec<SituationDecl> {
        let b = self.cx.b;
        let mut v: Vec<SituationDecl> = b
            .situations
            .values()
            .map(|x| x.0.clone())
            .filter(|s| s.parent.as_deref() == Some(n))
            .collect();
        if b.subset.is_none() {
            v.extend(
                assess_library()
                    .situations
                    .values()
                    .filter(|s| {
                        s.parent.as_deref() == Some(n) && !b.situations.contains_key(&s.name)
                    })
                    .cloned(),
            );
        }
        v
    }

    /// A metric's declaration: the binding's own, else the library's catalogue.
    pub(super) fn metric_decl(&self, n: &str) -> Option<MetricDecl> {
        self.cx
            .b
            .metrics
            .get(n)
            .map(|x| x.0.clone())
            .or_else(|| assess_library().metrics.get(n).cloned())
    }

    /// The standard type as the checker's number type.
    pub(super) fn std_ty(&self, t: &StdType) -> Ty {
        match t {
            StdType::Value => Ty::Num(Some(Dim::of("value"))),
            StdType::Time => Ty::Num(Some(Dim::of("time"))),
            StdType::Distance => Ty::Num(Some(Dim::of("distance"))),
            StdType::Rate(u) => {
                let mut d = Dim::none();
                for (n, p) in &u.parts {
                    let one = self
                        .cx
                        .b
                        .units
                        .get(n)
                        .cloned()
                        .unwrap_or_else(|| Dim::of(n));
                    d = d.mul(&one, *p);
                }
                Ty::Num(Some(d))
            }
            _ => Ty::Num(Some(Dim::none())),
        }
    }

    /// Is `e` (syntactically) a situation: `situation(x)`, `parent(s)`, `root(s)`, or a name bound to one?
    fn is_situation(&self, e: &Expr) -> bool {
        match e {
            Expr::Call { name, args, .. } => {
                name == "situation"
                    || (matches!(name.as_str(), "parent" | "root")
                        && args.first().is_some_and(|a| self.is_situation(&a.e)))
            }
            Expr::Path { parts, .. } if parts.len() == 1 => {
                matches!(self.var(&parts[0]), Some(Ty::Kind(k)) if k == "situation")
            }
            _ => false,
        }
    }

    /// Is a call a metric read? Its name is a metric's, and its first argument a situation, or no query, define or core
    /// read of the binding has that name (a binding's query of a metric's name keeps its reads: `income()`, say).
    fn metric_read_of(&self, name: &str, args: &[Arg]) -> Option<MetricDecl> {
        let m = self.metric_decl(name)?;
        if args.first().is_some_and(|a| self.is_situation(&a.e)) {
            return Some(m);
        }
        let b = self.cx.b;
        let taken = b.queries.contains_key(name)
            || b.defines.contains_key(name)
            || library().contains_key(name)
            || ladders::core_read(name);
        let situated = m.params.first().is_some_and(|p| p.1 == "situation");
        (!taken && !situated).then_some(m)
    }

    /// A metric read's standard type, if `e` is one (`m(...)`, a tier read of one, `was(m(...), ...)`).
    pub(super) fn std_of(&self, e: &Expr) -> Option<StdType> {
        match e {
            Expr::Call { name, args, .. } if name == "was" => {
                args.first().and_then(|a| self.std_of(&a.e))
            }
            Expr::Call { name, args, .. } => self.metric_read_of(name, args).map(|m| m.ty),
            Expr::Tier { e, .. } => self.std_of(e),
            _ => None,
        }
    }

    /// Check 54: the arithmetic of readings: no sum of ratios, no share compared with a ratio.
    pub(super) fn std_arith(&mut self, op: BinOp, l: &Expr, r: &Expr, line: u32) {
        let (a, b) = (self.std_of(l), self.std_of(r));
        match op {
            BinOp::Add | BinOp::Sub
                if matches!(a, Some(StdType::Ratio)) || matches!(b, Some(StdType::Ratio)) =>
            {
                self.check_err(line, 54, format!("`{}` of a ratio: a ratio is multiplied, divided, compared or taken `log2`, never added", op.text()));
            }
            op if op.compares()
                && matches!(
                    (&a, &b),
                    (Some(StdType::Ratio), Some(StdType::Share))
                        | (Some(StdType::Share), Some(StdType::Ratio))
                ) =>
            {
                self.check_err(line, 54, "a share compared with a ratio: a share is a part of a whole (0 to 1), a ratio a quotient of two quantities");
            }
            _ => {}
        }
    }

    /// Check 54: no `sum over` readings of a ratio, a share or a time.
    pub(super) fn std_sum(&mut self, of: &Expr, line: u32) {
        let msg = match self.std_of(of) {
            Some(StdType::Ratio) => "a sum of ratios: roll ratios up by the ratio of the summed parts or the weakest link (min)",
            Some(StdType::Share) => "a sum of shares: recompute a share from the summed parts and wholes, or take min or max",
            Some(StdType::Time) => "a sum of times without `then`: take the first (min) or the last (max)",
            _ => return,
        };
        self.check_err(line, 54, msg);
    }

    /// The assessment's terms and metric reads in a call (`None`: not one of them).
    pub(super) fn assess_call(
        &mut self,
        name: &str,
        args: &[Arg],
        tys: &[Ty],
        line: u32,
    ) -> Option<Ty> {
        let situ = |t: Option<&Ty>| matches!(t, Some(Ty::Kind(k)) if k == "situation");
        let b = self.cx.b;
        // A reading's parts: confidence, age, tier, capped of a metric read.
        if matches!(name, "confidence" | "age" | "tier" | "capped")
            && args.len() == 1
            && matches!(&args[0].e, Expr::Call { name: n, args: a, .. } if self.metric_read_of(n, a).is_some())
        {
            self.subset_feature("reads", name, line);
            return Some(match name {
                "confidence" => Ty::Num(Some(Dim::none())),
                "age" => Ty::Num(Some(Dim::of("time"))),
                "tier" => Ty::Tier,
                _ => Ty::Bool,
            });
        }
        match name {
            "situation" if args.len() == 1 && !b.queries.contains_key(name) => {
                self.subset_feature("reads", name, line);
                return Some(Ty::Kind("situation".into()));
            }
            "parent" | "root" | "places" if args.len() == 1 && situ(tys.first()) => {
                self.subset_feature("reads", name, line);
                return Some(if name == "places" {
                    Ty::Set(Box::new(Ty::Kind("place".into())))
                } else {
                    Ty::Kind("situation".into())
                });
            }
            "children" if (1..=2).contains(&args.len()) && situ(tys.first()) => {
                self.subset_feature("reads", name, line);
                if let Some(k) = tys.get(1) {
                    if *k != Ty::Kind("situation_kind".into()) {
                        self.err(
                            line,
                            Class::Type,
                            "`children(s, k)`: k names a situation kind",
                        );
                    }
                }
                return Some(Ty::Set(Box::new(Ty::Kind("situation".into()))));
            }
            "members" if (2..=3).contains(&args.len()) && situ(tys.first()) => {
                self.subset_feature("reads", name, line);
                if let Some(t) = tys.get(2) {
                    if *t != Ty::Tier {
                        self.diag(line, Sev::Error, Class::Type, Some(3), "`members(s, N, tier)`: its argument 3 names a certainty (seen, remembered, believed)");
                    }
                }
                return Some(Ty::Set(Box::new(Ty::Kind("unit".into()))));
            }
            "was" if !b.queries.contains_key(name) => {
                self.subset_feature("reads", name, line);
                let m = args.first().and_then(|a| self.std_of(&a.e));
                if m.is_none() {
                    self.check_err(
                        line,
                        54,
                        "`was(m(...), ago: d)` reads a metric (the record keeps metrics' readings)",
                    );
                }
                match args.iter().find(|a| a.label.as_deref() == Some("ago")) {
                    Some(a) => self.want_time(&a.e, "`was`'s `ago`"),
                    None => self.err(line, Class::Syntax, "`was(m(...), ago: d)`"),
                }
                return Some(tys.first().cloned().unwrap_or(Ty::Unknown));
            }
            "score"
                if args.len() == 2
                    && matches!(tys.first(), Some(Ty::Kind(k)) if k == "evaluation") =>
            {
                self.subset_feature("reads", name, line);
                if !situ(tys.get(1)) {
                    self.err(line, Class::Type, "`score(e, s)`: s is a situation");
                }
                return Some(Ty::Num(Some(Dim::none())));
            }
            _ => {}
        }
        let m = self.metric_read_of(name, args)?;
        Some(self.metric_read(&m, args, tys, line))
    }

    /// A metric read: its arguments, its tier (check 55), its support (check 57), its type.
    fn metric_read(&mut self, m: &MetricDecl, args: &[Arg], tys: &[Ty], line: u32) -> Ty {
        self.used.insert(("metrics".into(), m.name.clone()));
        let n = m.params.len();
        let tier_last = m.params.last().is_some_and(|p| p.1 == "tier");
        if args.len() != n && !(tier_last && args.len() + 1 == n) {
            self.err(
                line,
                Class::Type,
                format!(
                    "the metric `{}` takes {n} arguments ({}), given {}",
                    m.name,
                    m.params
                        .iter()
                        .map(|p| format!("{}: {}", p.0, p.1))
                        .collect::<Vec<_>>()
                        .join(", "),
                    args.len()
                ),
            );
        }
        for (i, (a, t)) in args.iter().zip(tys).enumerate() {
            let Some((_, k)) = m.params.get(i) else { break };
            match k.as_str() {
                "situation"
                    if !matches!(t, Ty::Kind(x) if x == "situation") && *t != Ty::Unknown =>
                {
                    self.err(line, Class::Type, format!("the metric `{}`'s argument {} is a situation (`situation(x)`), found {}", m.name, i + 1, t.text()));
                }
                "situation" => {}
                k => self.arg_kind(&m.name, i, k, &a.e, t),
            }
        }
        // Check 55: a metric over the opponent's members reads them through a tier; own members never.
        if let (true, Some(pi)) = (
            m.params.iter().any(|p| p.1 == "tier"),
            m.params.iter().position(|p| p.1 == "player"),
        ) {
            let own = args.get(pi).is_some_and(|a| a.e.is_word("self"));
            let ti = m.params.iter().position(|p| p.1 == "tier").unwrap_or(n);
            let tiered = args.len() > ti;
            if !own && !tiered {
                self.check_err(line, 55, format!("`{}` reads the opponent's members: give its tier (seen, remembered, believed; check 3)", m.name));
            }
            if own && tiered {
                self.check_warn(
                    line,
                    55,
                    format!(
                        "a tier given to `{}` over own members (own members are always seen)",
                        m.name
                    ),
                );
            }
        }
        // Check 57: a metric the binding's subset has no line for.
        if self.cx.b.subset.is_some()
            && !self
                .cx
                .b
                .metric_support
                .iter()
                .any(|(l, _)| l.name == m.name)
        {
            let have: BTreeSet<String> = self
                .cx
                .b
                .metric_support
                .iter()
                .map(|(l, _)| l.name.clone())
                .collect();
            let list = if have.is_empty() {
                "none".to_string()
            } else {
                have.into_iter().collect::<Vec<_>>().join(", ")
            };
            self.check_err(line, 57, format!("`{}` is a metric {} does not support (it supports: {list}); read the binding's queries, or declare `metric {} by native q` or `by reference` where the game provides its readings", m.name, self.cx.b.label(), m.name));
        }
        self.std_ty(&m.ty)
    }

    /// The binding's assessment declarations: situation kinds (check 56), metrics (54, 57), support lines (54, 55, 57),
    /// evaluations (54, 58).
    pub(super) fn assess_decl(&mut self, d: &Decl, line: u32) {
        match d {
            Decl::Situation(s) => self.situation_decl(s, line),
            Decl::Metric(m) => {
                if m.formula.is_some() {
                    self.check_err(line, 57, format!("`metric {}`: a reference formula is the library's; a binding supports its own metric `by native`", m.name));
                }
                if !legal_roll(&m.ty, &m.roll, true) {
                    self.check_err(
                        line,
                        54,
                        format!(
                            "`metric {}`: `roll {}` is no roll-up of a {} ({})",
                            m.name,
                            m.roll.name(),
                            m.ty.name(),
                            legal_list(&m.ty)
                        ),
                    );
                }
            }
            Decl::MetricSupport(s) => self.support_decl(s, line),
            Decl::Evaluation(e) => self.evaluation_decl(e, line),
            _ => {}
        }
    }

    fn situation_decl(&mut self, s: &SituationDecl, line: u32) {
        let at = |kw: &str| s.line_of(kw, line);
        // Nesting: the parent declared, no cycle, the depth within `depth max` (default 5).
        if let Some(p) = &s.parent {
            if self.kind_decl(p).is_none() {
                self.check_err(
                    line,
                    56,
                    format!("`situation {} in {p}`: no situation kind `{p}`", s.name),
                );
            }
        }
        let mut chain = vec![s.name.clone()];
        let mut cur = s.clone();
        let mut max_depth: Option<f64> = None;
        loop {
            if let Some(Expr::Num { text, .. }) = &cur.depth_max {
                let v: f64 = text.parse().unwrap_or(5.0);
                max_depth = Some(max_depth.map_or(v, |m: f64| m.min(v)));
            }
            let Some(p) = cur.parent.clone() else { break };
            if chain.contains(&p) {
                chain.push(p);
                self.check_err(
                    line,
                    56,
                    format!("the situation kinds form a cycle: {}", chain.join(" in ")),
                );
                return;
            }
            chain.push(p.clone());
            match self.kind_decl(&p) {
                Some(d) => cur = d,
                None => break,
            }
        }
        let limit = max_depth.unwrap_or(5.0);
        if chain.len() as f64 > limit {
            self.check_err(
                line,
                56,
                format!(
                    "`situation {}` lies {} kinds deep, beyond `depth max` {limit}",
                    s.name,
                    chain.len()
                ),
            );
        }
        for side in &s.sides {
            if !matches!(side.as_str(), "self" | "opponent" | "ally" | "any") {
                self.err(
                    at("sides"),
                    Class::Name,
                    format!("a situation's side is self, opponent, ally or any, found `{side}`"),
                );
            }
        }
        if let Some(a) = &s.anchor {
            if self.word_ty(a) == Ty::Kind(a.clone())
                && !self.cx.b.kinds.contains_key(a)
                && !matches!(
                    a.as_str(),
                    "region"
                        | "player"
                        | "position"
                        | "site"
                        | "boundary"
                        | "sector"
                        | "unit"
                        | "structure"
                        | "group"
                        | "place"
                )
            {
                self.err(
                    at("anchor"),
                    Class::Name,
                    format!("the anchor `{a}` is no kind of the binding"),
                );
            }
        }
        // `found by`: a set of the anchor's kind.
        if let Some(f) = &s.found_by {
            let t = self.expr(f);
            match (&s.anchor, &t) {
                (None, _) => self.check_err(
                    at("found"),
                    56,
                    format!(
                        "`situation {}` is found by a query but names no anchor",
                        s.name
                    ),
                ),
                (Some(a), Ty::Set(el)) if matches!(&**el, Ty::Kind(k) if k == a || self.kind_fits(a, k)) =>
                    {}
                (_, Ty::Unknown) => {}
                (Some(a), t) => self.check_err(
                    at("found"),
                    56,
                    format!(
                        "`found by` gives {}, not a set of the anchor's kind `{a}`",
                        t.text()
                    ),
                ),
            }
        }
        if let Some(a) = &s.anchor {
            self.vars.push(("anchor".into(), self.word_ty(a)));
        }
        for e in s.members.iter().chain(s.places.iter()) {
            self.expr(e);
        }
        if s.anchor.is_some() {
            self.vars.pop();
        }
        // The window: times; a child's no wider than its parent's (a warning).
        if let Some((back, ahead)) = &s.window {
            self.want_time(back, "a window's `back`");
            self.want_time(ahead, "a window's `ahead`");
            if let Some(Some((pb, pa))) = s
                .parent
                .as_ref()
                .and_then(|p| self.kind_decl(p))
                .map(|p| p.window)
            {
                let v = |e: &Expr| {
                    if let Expr::Path { parts, .. } = e {
                        self.param_value(parts)
                    } else {
                        None
                    }
                };
                let wider =
                    |c: Option<f64>, p: Option<f64>| matches!((c, p), (Some(c), Some(p)) if c > p);
                if wider(v(back), v(&pb)) || wider(v(ahead), v(&pa)) {
                    self.check_warn(
                        at("window"),
                        56,
                        format!("`situation {}`'s window exceeds its parent's", s.name),
                    );
                }
            }
        }
    }

    /// A metric support line.
    fn support_decl(&mut self, s: &MetricSupport, line: u32) {
        let Some(m) = self.metric_decl(&s.name) else {
            self.check_err(line, 57, format!("`metric {}`: no metric of that name (the library's catalogue or the binding's own)", s.name));
            return;
        };
        let b = self.cx.b;
        if let Some(args) = &s.args {
            if args.len() > m.params.len() {
                self.check_err(
                    line,
                    57,
                    format!(
                        "`metric {}` covers at most {} arguments, given {}",
                        s.name,
                        m.params.len(),
                        args.len()
                    ),
                );
                return;
            }
            if let Some(Expr::Path { parts, .. }) = args.first() {
                if m.params.first().is_some_and(|p| p.1 == "situation")
                    && self.kind_decl(&parts[0]).is_none()
                {
                    self.check_err(
                        line,
                        56,
                        format!(
                            "`metric {}({}...)`: no situation kind `{}`",
                            s.name, parts[0], parts[0]
                        ),
                    );
                }
            }
        }
        match &s.by {
            Support::Native(q) => self.native_support(&m, s, q, line),
            Support::Reference(using) => {
                let Some(formula) = &m.formula else {
                    self.check_err(line, 57, format!("`metric {} by reference`: the metric has no reference formula yet (native only): support it `by native q`", s.name));
                    return;
                };
                let supported = |n: &str| -> bool {
                    b.metric_support.iter().any(|(l, _)| l.name == n)
                        || b.queries.contains_key(n)
                        || b.defines.contains_key(n)
                        || b.subset.as_ref().is_some_and(|x| x.reads.contains(n))
                        || using.iter().any(|u| u.0 == n)
                };
                for (need, q) in using {
                    if !m.needs.contains(need) {
                        self.check_err(line, 57, format!("`using {need}: {q}`: `{need}` is no minimum reading of `{}` (its needs: {})", s.name, m.needs.join(", ")));
                    }
                    if !b.queries.contains_key(q) && !b.defines.contains_key(q) {
                        self.check_err(
                            line,
                            57,
                            format!(
                                "`using {need}: {q}`: `{q}` is no query or define of the binding"
                            ),
                        );
                    }
                }
                let missing: Vec<&String> = m.needs.iter().filter(|n| !supported(n)).collect();
                if !missing.is_empty() {
                    self.check_err(line, 57, format!("`metric {} by reference` needs {}, which the binding's subset does not provide: support each, or name the query that supplies it (`using need: query`)", s.name, missing.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")));
                    return;
                }
                // The formula against this binding, the mapped readings taken as supplied.
                let supplied: BTreeSet<String> = using.iter().map(|u| u.0.clone()).collect();
                if let Some(why) = self.formula_errors(&m, formula, supplied) {
                    self.check_err(line, 57, format!("the reference formula of `{}` needs what the binding does not declare: {why}", s.name));
                }
            }
            Support::Roll(agg) => {
                let kind = match s.args.as_ref().and_then(|a| a.first()) {
                    Some(Expr::Path { parts, .. })
                        if parts.len() == 1 && self.kind_decl(&parts[0]).is_some() =>
                    {
                        parts[0].clone()
                    }
                    _ => {
                        self.check_err(line, 54, format!("`metric {} by roll`: name the situation kind rolled up (`metric {}(kind, ...) by roll {}`)", s.name, s.name, agg.name()));
                        return;
                    }
                };
                let children = self.child_kinds(&kind);
                if children.is_empty() {
                    self.check_err(
                        line,
                        54,
                        format!("a roll-up on `{kind}`, a kind with no child kind"),
                    );
                    return;
                }
                let partition = children.iter().all(|c| c.partition());
                if !legal_roll(&m.ty, agg, partition) {
                    let over = if partition { "partition" } else { "overlap" };
                    self.check_err(line, 54, format!("`roll {}` of a {} over the {over} siblings of `{kind}` ({}) is no legal roll-up ({})", agg.name(), m.ty.name(), children.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", "), legal_list(&m.ty)));
                }
                for c in &children {
                    let covered = b.metric_support.iter().any(|(l, _)| l.name == s.name && (l.args.is_none() || matches!(l.args.as_ref().and_then(|a| a.first()), Some(Expr::Path { parts, .. }) if parts[0] == c.name)));
                    if !covered {
                        self.check_err(line, 57, format!("`metric {}` rolls up `{}`'s children, but the binding does not support it on `{}`", s.name, kind, c.name));
                    }
                }
            }
        }
    }

    /// `by native q`: the query's (or define's) signature and type against the metric's, with the line's fixed
    /// arguments dropped and a situation kind standing for its anchor (a root kind's anchor may be left out); check 55: a
    /// metric over the opponent's members needs its tier fixed or passed.
    fn native_support(&mut self, m: &MetricDecl, s: &MetricSupport, q: &str, line: u32) {
        let b = self.cx.b;
        let (sig, ty): (Vec<String>, Option<String>) = match (b.queries.get(q), b.defines.get(q)) {
            (Some(qs), _) => (
                qs.args
                    .as_ref()
                    .map(|a| {
                        a.iter()
                            .filter(|x| x.label.is_none())
                            .map(|x| x.kind.clone())
                            .collect()
                    })
                    .unwrap_or_default(),
                qs.ty.as_ref().map(crate::binding::qtype_word),
            ),
            (None, Some(d)) => (
                d.params.iter().map(|p| p.1.clone()).collect(),
                Some(d.ty.clone()),
            ),
            (None, None) => {
                self.check_err(
                    line,
                    57,
                    format!(
                        "`metric {} by native {q}`: `{q}` is no query or define of the binding",
                        s.name
                    ),
                );
                return;
            }
        };
        let args: Vec<Expr> = s.args.clone().unwrap_or_default();
        let pi = m.params.iter().position(|p| p.1 == "player");
        let own = pi
            .and_then(|i| args.get(i))
            .is_some_and(|a| matches!(a, Expr::Path { parts, .. } if parts[0] == "self"));
        let mut want: Vec<String> = Vec::new();
        let mut optional_anchor = false;
        let mut tier_open = false;
        for (i, (_, k)) in m.params.iter().enumerate() {
            match args.get(i) {
                Some(Expr::Path { parts, .. })
                    if parts.len() == 1 && FIXED.contains(&parts[0].as_str()) => {}
                Some(Expr::Path { parts, .. }) if parts.len() == 1 && k == "situation" => {
                    match self.kind_decl(&parts[0]) {
                        Some(d) => {
                            optional_anchor = d.parent.is_none();
                            want.push(d.anchor.clone().unwrap_or_else(|| "?".into()));
                        }
                        None => return,
                    }
                }
                Some(_) => want.push(k.clone()),
                None if k == "tier" && own => {}
                None if k == "tier" => {
                    tier_open = true;
                    want.push(k.clone());
                }
                None => want.push(k.clone()),
            }
        }
        let fits = |w: &[String]| {
            w.len() == sig.len()
                && w.iter()
                    .zip(&sig)
                    .all(|(a, g)| a == g || self.kind_fits(a, g) || self.kind_fits(g, a))
        };
        let ok = fits(&want) || (optional_anchor && fits(&want[1..]));
        if !ok {
            if tier_open && !sig.iter().any(|k| k == "tier") {
                self.check_err(line, 55, format!("`metric {} by native {q}`: the metric reads the opponent's members, but `{q}` takes no tier: fix the tier in the line (`metric {}(..., seen)`) or name a query that takes one", s.name, s.name));
            } else {
                self.check_err(
                    line,
                    57,
                    format!(
                        "`metric {} by native {q}`: `{q}` takes ({}), the metric's line wants ({})",
                        s.name,
                        sig.join(", "),
                        want.join(", ")
                    ),
                );
            }
            return;
        }
        let got = ty.map(|w| self.word_ty(&w)).unwrap_or(Ty::Unknown);
        let need = self.std_ty(&m.ty);
        if let (Ty::Num(Some(a)), Ty::Num(Some(g))) = (&need, &got) {
            if a != g {
                self.check_err(
                    line,
                    57,
                    format!(
                        "`metric {} by native {q}`: `{q}` gives {}, the metric is a {} ({})",
                        s.name,
                        g.text(),
                        m.ty.name(),
                        a.text()
                    ),
                );
            }
        } else if !matches!(got, Ty::Unknown | Ty::Num(None)) {
            self.check_err(
                line,
                57,
                format!(
                    "`metric {} by native {q}`: `{q}` gives {}, the metric is a {}",
                    s.name,
                    got.text(),
                    m.ty.name()
                ),
            );
        }
    }

    /// A reference formula checked against this binding (as a library define): its first error, if any.
    fn formula_errors(
        &mut self,
        m: &MetricDecl,
        formula: &Expr,
        supplied: BTreeSet<String>,
    ) -> Option<String> {
        let mut k = Ck {
            supplied,
            ..Ck::new(self.cx)
        };
        for (p, kd) in &m.params {
            let t = if kd == "tier" {
                Ty::Tier
            } else {
                k.word_ty(kd)
            };
            k.vars.push((p.clone(), t));
        }
        let got = k.expr(formula);
        let want = self.std_ty(&m.ty);
        k.same_dim(&want, &got, formula.line(), "the formula's type");
        self.used.extend(k.used);
        k.out
            .into_iter()
            .find(|d| d.sev == Sev::Error)
            .map(|d| d.msg)
    }

    /// An evaluation: check 58 (weights parameters, ranges, the taper a share) and check 54 (a raw value).
    fn evaluation_decl(&mut self, e: &EvaluationDecl, line: u32) {
        if self.kind_decl(&e.kind).is_none() {
            self.check_err(
                line,
                56,
                format!(
                    "`evaluation {} for {}`: no situation kind `{}`",
                    e.name, e.kind, e.kind
                ),
            );
        }
        self.vars.push(("s".into(), Ty::Kind("situation".into())));
        let mut ranges: BTreeSet<&'static str> = BTreeSet::new();
        for t in &e.terms {
            let ty = self.expr(&t.e);
            let std = self.std_of(&t.e);
            if !matches!(&t.weight, Expr::Path { parts, .. } if parts.len() >= 2)
                && !matches!(&t.weight, Expr::Call { name, .. } if name.contains('.'))
            {
                self.check_err(t.line, 58, format!("the term `{}`'s weight is a literal: a weight is a parameter of the binding or the strategy", t.name));
            }
            self.expr(&t.weight);
            if let Some(a) = &t.against {
                let at = self.expr(a);
                self.same_dim(&ty, &at, t.line, &format!("the term `{}`'s margin", t.name));
            }
            if let Some(c) = &t.curve {
                let parts: Vec<String> = c.split('.').map(String::from).collect();
                self.param(&parts, &None, t.line);
            }
            let raw_value = matches!(std, Some(StdType::Value))
                || matches!(&ty, Ty::Num(Some(d)) if *d == Dim::of("value"));
            if raw_value && t.norm == "as_is" {
                self.check_err(t.line, 54, format!("the term `{}` is a raw value with no norm: normalise it by `stakes` or `parent`", t.name));
            }
            let range = if t.curve.is_some() {
                "a score"
            } else {
                match t.norm.as_str() {
                    "log" => "a log-ratio",
                    "margin" => "a margin",
                    "stakes" | "parent" => "a share",
                    _ => match std {
                        Some(StdType::Share | StdType::Score) => "a share",
                        Some(StdType::Ratio) => "a ratio",
                        _ => "a number",
                    },
                }
            };
            if t.curve.is_none() {
                ranges.insert(range);
            }
        }
        if ranges.len() > 1 {
            self.check_warn(
                line,
                58,
                format!(
                    "the evaluation `{}` sums terms of different ranges ({}) without a curve",
                    e.name,
                    ranges.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }
        if let Some((t, _)) = &e.taper {
            let ty = self.expr(t);
            let share = match self.std_of(t) {
                Some(s) => matches!(s, StdType::Share | StdType::Score),
                None => {
                    matches!(ty, Ty::Num(Some(ref d)) if *d == Dim::none())
                        || matches!(ty, Ty::Unknown | Ty::Num(None))
                }
            };
            if !share {
                self.check_err(
                    line,
                    58,
                    format!(
                        "the evaluation `{}`'s taper is no share (a phase of the contest, 0 to 1)",
                        e.name
                    ),
                );
            }
        }
        self.vars.pop();
    }

    /// The assessment's loop items in a form: the record, Assess's outcomes (check 59), reports up.
    pub(super) fn assess_item(&mut self, f: &Form, item: &LoopItem) {
        match item {
            LoopItem::Record {
                kinds,
                every,
                keep,
                max,
                line,
            } => {
                for k in kinds {
                    if self.kind_decl(k).is_none() {
                        self.check_err(*line, 56, format!("`record {k}`: no situation kind `{k}`"));
                    }
                }
                if let Some(e) = every {
                    let t = self.expr(e);
                    if !matches!(e, Expr::Num { unit: Some(u), .. } | Expr::Path { unit: Some(u), .. } if u.parts.iter().any(|p| p.0 == "thinks"))
                    {
                        self.want_num(&t, *line, "`every n thinks`");
                    }
                }
                self.want_time(keep, "a record's `keep`");
                if let Some(m) = max {
                    let t = self.expr(m);
                    self.want_num(&t, *line, "a record's `max`");
                }
            }
            LoopItem::Continue(_, x)
            | LoopItem::Abort(_, x)
            | LoopItem::Change(_, _, x)
            | LoopItem::Propose(_, _, x) => {
                if let Some((m, against)) = &x.margin {
                    let mt = self.expr(m);
                    if self.std_of(m).is_none() {
                        self.check_err(
                            m.line(),
                            59,
                            "a margin reads a metric (`margin m(...) against e`)",
                        );
                    }
                    let at = self.expr(against);
                    self.same_dim(&mt, &at, m.line(), "a margin and its bar");
                }
                if let Some(t) = &x.trend {
                    self.want_time(t, "a margin's `trend`");
                }
                self.claims(&x.frees);
                for i in &x.informs {
                    self.inform(i);
                }
                if let LoopItem::Propose(_, p, _) = item {
                    self.proposal(f, p);
                }
            }
            _ => {}
        }
    }

    /// `inform report(args) [if C]`: a report declared by a loop's `observe` (`report name(...)`; check 59).
    fn inform(&mut self, i: &Inform) {
        let declared = self.cx.all.iter().any(|g| g.clauses.iter().any(|c| matches!(&c.c, C::Block(_, items) if items.iter().any(|it| matches!(it, LoopItem::Memory { kw, name, .. } if kw == "report" && *name == i.report)))));
        if !declared {
            self.check_err(i.line, 59, format!("`inform {}`: no report of that name (a loop's `observe` declares `report {}(...)`; check 41)", i.report, i.report));
        }
        for a in &i.args {
            self.expr(&a.e);
        }
        if let Some(c) = &i.cond {
            let t = self.expr(c);
            self.want_bool(&t, i.line, "an inform's `if`");
        }
    }

    /// A change proposal (check 59).
    fn proposal(&mut self, f: &Form, p: &Proposal) {
        let deficit = match &p.deficit {
            None => {
                self.check_err(
                    p.line,
                    59,
                    "a `propose` with no `deficit` (the metric, measured against needed)",
                );
                None
            }
            Some(d) => {
                let t = self.expr(d);
                self.want_bool(&t, d.line(), "a deficit");
                match d {
                    Expr::Bin {
                        op: BinOp::Ge | BinOp::Le,
                        l,
                        ..
                    } if self.std_of(l).is_some() => Some(self.expr(l)),
                    _ => {
                        self.check_err(d.line(), 59, "a deficit is a metric's reading against the needed one: `deficit m(...) >= e` or `<= e`");
                        None
                    }
                }
            }
        };
        // Check 63: `propose from T [max k]`.
        if let Some((t, k)) = &p.from {
            self.propose_from(f, t, k.as_ref(), p.deficit.as_ref(), p.line);
        }
        let max = match self.cx.b.numbers.get("proposal max") {
            Some(Expr::Num { text, .. }) => text.parse().unwrap_or(3),
            _ => 3,
        };
        if p.options.len() > max {
            self.check_warn(
                p.line,
                59,
                format!(
                    "a proposal with {} options, more than `proposal max` ({max})",
                    p.options.len()
                ),
            );
        }
        let own_claims: BTreeSet<String> = f
            .clauses
            .iter()
            .flat_map(|c| match &c.c {
                C::Claims(cs) => cs.iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
                C::Block(_, items) => items
                    .iter()
                    .flat_map(|i| {
                        if let LoopItem::Plan(e) = i {
                            e.claims.iter().map(|x| x.name.clone()).collect()
                        } else {
                            Vec::new()
                        }
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        for o in &p.options {
            match &o.body {
                OptionBody::Action(a) => self.action(a),
                OptionBody::Plan(e) => {
                    for a in &e.args {
                        self.expr(&a.e);
                    }
                    self.expr(&e.gain);
                    self.claims(&e.claims);
                    self.core_action(&e.verb, &e.args, e.line);
                    if o.authority == "own"
                        && e.claims.iter().any(|c| !own_claims.contains(&c.name))
                    {
                        self.check_warn(o.line, 59, format!("the option `{}` is of `authority own` but claims beyond the form's own claims: it needs the parent", o.name));
                    }
                }
                OptionBody::Escalate(x) => self.escalate(f, x),
            }
            if let Some(c) = &o.cost {
                self.expr(c);
            }
            if let Some(e) = &o.effect {
                let t = self.expr(e);
                if let Some(d) = &deficit {
                    self.same_dim(
                        d,
                        &t,
                        o.line,
                        &format!("the option `{}`'s effect on the deficit", o.name),
                    );
                }
            }
        }
    }

    /// `escalate [to parent | root | L] ask ...` (check 59): an ancestor of the loop; assets of a kind the binding has.
    fn escalate(&mut self, f: &Form, x: &Escalate) {
        self.subset_feature("clauses", "escalate", x.line);
        let ancestors = self.ancestors(&f.name);
        match x.to.as_str() {
            "parent" | "root" if ancestors.is_empty() => self.check_err(x.line, 59, format!("`escalate to {}`: `{}` has no ancestor (no loop spawns it or holds it as a `sub`)", x.to, f.name)),
            "parent" | "root" => {}
            l if !ancestors.contains(l) => self.check_err(x.line, 59, format!("`escalate to {l}`: `{l}` is no ancestor of `{}` (its ancestors: {})", f.name, if ancestors.is_empty() { "none".into() } else { ancestors.iter().cloned().collect::<Vec<_>>().join(", ") })),
            _ => {}
        }
        self.asks(&x.asks, x.line);
    }

    /// What an escalation asks for (check 59).
    pub(super) fn asks(&mut self, asks: &[Ask], line: u32) {
        for a in asks {
            match a {
                Ask::Assets(e, k) => {
                    let t = self.expr(e);
                    self.want_num(&t, line, "an ask's assets");
                    if k != "any" && !self.cx.b.kinds.contains_key(k) {
                        self.check_err(
                            line,
                            59,
                            format!("`ask assets ... of {k}`: no kind the binding declares"),
                        );
                    }
                }
                Ask::Authority(c) => self.claims(std::slice::from_ref(c)),
                Ask::Decide(_) => {}
            }
        }
    }

    /// The loops that spawn a loop or hold it as a `sub`, transitively.
    fn ancestors(&self, name: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut todo = vec![name.to_string()];
        while let Some(n) = todo.pop() {
            for g in self.cx.all.iter().filter(|g| g.kind.is_loop()) {
                let holds = g.clauses.iter().any(|c| match &c.c {
                    C::Spawn { name, .. } => *name == n,
                    C::Sub(v) => v.iter().any(|s| s.0 == n),
                    _ => false,
                });
                if holds && out.insert(g.name.clone()) {
                    todo.push(g.name.clone());
                }
            }
        }
        out
    }
}
