//! Taclang's parser: recursive descent over the laid-out tokens (`lex.rs`) for the grammar (docs/REFERENCE.md,
//! "Grammar") with its `define`, `role`, `fix`, `priority as`, `give by`, loops with parameters, membership, set
//! literals, `group of`, the binding's signatures, levels, `mechanic`, `trace`, `ability`, `state`, `effector`,
//! `engagement`; the `ladder`, `cap` and `relax` clauses, the binding's `subset` and `movement`
//! lines; situations, metrics, evaluations, records and Assess's outcomes; band sets, response tables
//! and policies (in a binding, or in a `pattern` without parameters: a shared pattern), `takes`, `propose from`,
//! `choose ... from`. Readings where the grammar leaves a choice (docs/INTERPRETER.md "Parsing"):
//! - conditions and expressions share one precedence ladder (`or` < `and` < `not` < comparison <
//!   `+ -` < `* /` < unary minus < `.field`); the checker asks for bool where a condition stands;
//! - a form's clauses may come in any order (the EBNF lists one; the texts vary); a required clause
//!   missing, a clause the form does not have, or one written twice where the grammar allows one is
//!   an error;
//! - a form's name may be dotted (`patrol.relief`), as `qualname` (a form's sub-forms);
//! - a unit after a quantity is one unit name (`toy.x_s s`); a compound unit only in declarations.

use std::collections::BTreeSet;

use super::ast::*;
use super::lex::{Tok, Token};

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: u32,
    pub msg: String,
}

type R<T> = Result<T, ParseError>;
/// The error of a value written both ways.
const ELSE_OR_ARMS: &str = "write either `else` or arms with `if` and `otherwise`";
/// An action pattern: the action's name and its arguments (label, name or `_`).
type ActPattern = (String, Vec<(Option<String>, String)>);

/// The core's units of time and the percent (`unit`); a binding adds its own.
pub const CORE_UNITS: [&str; 7] = ["ms", "s", "min", "steps", "turns", "thinks", "%"];

/// A read of a tactic's instances: the numbers of arguments it may have, which of them is the tactic's name, and how it
/// is written.
pub struct TaskWord {
    pub word: &'static str,
    pub args: &'static [usize],
    pub tactic_at: usize,
    pub shape: &'static str,
}

impl TaskWord {
    pub fn of(word: &str) -> Option<&'static TaskWord> {
        TASK_WORDS.iter().find(|w| w.word == word)
    }

    /// The refusal of another number of arguments.
    pub fn arity(&self) -> String {
        let n: Vec<String> = self.args.iter().map(|n| n.to_string()).collect();
        format!(
            "`{}` takes {} arguments: {}",
            self.word,
            n.join(" or "),
            self.shape
        )
    }

    /// The read with its tactic's name, for a message.
    pub fn naming(&self, tactic: &str) -> String {
        match self.tactic_at {
            0 => format!("{}({tactic}, ...)", self.word),
            _ => format!("{}(..., {tactic})", self.word),
        }
    }
}

/// The task reads.
pub const TASK_WORDS: [TaskWord; 10] = [
    task_word("live", &[2], 0, "`live(T, K)`"),
    task_word("live_keys", &[1], 0, "`live_keys(T)`"),
    task_word("ended_as", &[3], 0, "`ended_as(T, K, W)`"),
    task_word("ended_s", &[2], 0, "`ended_s(T, K)`"),
    task_word(
        "started_s",
        &[0, 2],
        0,
        "`started_s()` or `started_s(T, K)`",
    ),
    task_word("last_started_s", &[2], 0, "`last_started_s(T, K)`"),
    task_word("task_of", &[1, 2], 0, "`task_of(T)` or `task_of(T, K)`"),
    task_word("instance_of", &[2], 1, "`instance_of(J, T)`"),
    task_word("key_of", &[2], 1, "`key_of(J, T)`"),
    task_word("task_left_s", &[2], 1, "`task_left_s(U, T)`"),
];

const fn task_word(
    word: &'static str,
    args: &'static [usize],
    tactic_at: usize,
    shape: &'static str,
) -> TaskWord {
    TaskWord {
        word,
        args,
        tactic_at,
        shape,
    }
}

/// Words that start a clause: after a written `;`, one of these (not followed by `(`) ends an
/// action list.
const CLAUSE_WORDS: [&str; 82] = [
    "enabled",
    "scope",
    "priority",
    "rules",
    "when",
    "where",
    "do",
    "sequence",
    "holds",
    "while",
    "until",
    "for",
    "at",
    "cooldown",
    "switch",
    "held",
    "claims",
    "ends",
    "then",
    "covers",
    "each",
    "score",
    "wants",
    "min",
    "max",
    "pick",
    "together",
    "sub",
    "in",
    "within",
    "assign",
    "throttle",
    "inertia",
    "refuse",
    "cycle",
    "serves",
    "budget",
    "goals",
    "weights",
    "observe",
    "orient",
    "decide",
    "act",
    "assess",
    "spawn",
    "subtasks",
    "ordering",
    "depth",
    "checked",
    "always",
    "never",
    "pool",
    "order",
    "give",
    "keep",
    "take",
    "rest",
    "gain",
    "threatens",
    "else",
    "otherwise",
    "if",
    "fix",
    "critical",
    "ladder",
    "cap",
    "relax",
    "runs",
    "wakes",
    "takes",
    "spend",
    "owns",
    "tier",
    "grouped",
    "rescues",
    "lends",
    "pace",
    "leaves",
    "yields",
    "hands",
    "soft",
    "trims",
];

const AGGS: [(&str, AggOp); 7] = [
    ("sum", AggOp::Sum),
    ("count", AggOp::Count),
    ("max", AggOp::Max),
    ("min", AggOp::Min),
    ("argmax", AggOp::Argmax),
    ("argmin", AggOp::Argmin),
    ("mean", AggOp::Mean),
];

pub struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    units: &'a BTreeSet<String>,
    eof: Token,
    /// Clauses one written clause gives besides its own (`soft except L until C`: `C::Soft`, then `C::SoftExcept` and
    /// `C::SoftUntil`), taken in after it.
    extra: Vec<Clause>,
}

impl<'a> Parser<'a> {
    pub fn new(toks: &'a [Token], units: &'a BTreeSet<String>) -> Parser<'a> {
        let last = toks.last().map_or(0, |t| t.line);
        Parser {
            extra: Vec::new(),
            toks,
            pos: 0,
            units,
            eof: Token {
                tok: Tok::Eof,
                line: last,
                col: 0,
            },
        }
    }

    // ------------------------------------------------------------------ tokens

    fn peek(&self) -> &Token {
        self.toks.get(self.pos).unwrap_or(&self.eof)
    }

    fn peek_at(&self, k: usize) -> &Tok {
        self.toks.get(self.pos + k).map_or(&Tok::Eof, |t| &t.tok)
    }

    fn line(&self) -> u32 {
        self.peek().line
    }

    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn err<T>(&self, msg: impl Into<String>) -> R<T> {
        let t = self.peek();
        let msg = msg.into();
        Err(ParseError {
            line: t.line,
            msg: if let Tok::Bad(c) = &t.tok {
                format!("{msg} (found `{c}`, no Taclang token)")
            } else {
                format!("{msg}, found {}", t.tok)
            },
        })
    }

    /// An error at the next token's line whose message is whole (no "found ...").
    fn fault<T>(&self, msg: impl Into<String>) -> R<T> {
        Err(ParseError {
            line: self.line(),
            msg: msg.into(),
        })
    }

    fn is(&self, s: &str) -> bool {
        matches!(&self.peek().tok, Tok::Ident(x) if x == s)
    }

    fn is_at(&self, k: usize, s: &str) -> bool {
        matches!(self.peek_at(k), Tok::Ident(x) if x == s)
    }

    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek().tok, Tok::Sym(x) if x == s)
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.is(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, s: &str) -> R<()> {
        if self.eat(s) {
            Ok(())
        } else {
            self.err(format!("expected `{s}`"))
        }
    }

    fn expect_sym(&mut self, s: &str) -> R<()> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            self.err(format!("expected `{s}`"))
        }
    }

    /// `word e`, where the word is written.
    fn opt(&mut self, word: &str) -> R<Option<Expr>> {
        Ok(if self.eat(word) {
            Some(self.expr()?)
        } else {
            None
        })
    }

    /// `(args)`, where a parenthesis opens.
    fn opt_args(&mut self) -> R<Vec<Arg>> {
        if self.eat_sym("(") {
            self.args(")")
        } else {
            Ok(Vec::new())
        }
    }

    /// `item {, item}`.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> R<T>) -> R<Vec<T>> {
        let mut v = vec![item(self)?];
        while self.eat_sym(",") {
            v.push(item(self)?);
        }
        Ok(v)
    }

    /// `[item {, item}] close` (already past the opening one).
    fn list_to<T>(&mut self, close: &str, mut item: impl FnMut(&mut Self) -> R<T>) -> R<Vec<T>> {
        let mut v = Vec::new();
        if self.eat_sym(close) {
            return Ok(v);
        }
        loop {
            v.push(item(self)?);
            if self.eat_sym(close) {
                return Ok(v);
            }
            self.expect_sym(",")?;
        }
    }

    fn ident(&mut self) -> R<String> {
        match &self.peek().tok {
            Tok::Ident(s) => {
                let s = s.clone();
                self.pos += 1;
                Ok(s)
            }
            _ => self.err("expected a name"),
        }
    }

    /// A name or a dotted name (`R3.gather`, `patrol.relief`).
    fn qualname(&mut self) -> R<String> {
        let mut s = self.ident()?;
        while self.is_sym(".") && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.pos += 1;
            s.push('.');
            s.push_str(&self.ident()?);
        }
        Ok(s)
    }

    fn clause_end(&self) -> bool {
        matches!(
            self.peek().tok,
            Tok::VSemi | Tok::Sym(";") | Tok::Sym("}") | Tok::Eof
        )
    }

    /// The end of a clause: a separator (written or laid out), or the form's `}`.
    fn end_clause(&mut self) -> R<()> {
        match self.peek().tok {
            Tok::VSemi | Tok::Sym(";") => {
                self.pos += 1;
                Ok(())
            }
            Tok::Sym("}") => Ok(()),
            _ => self.err("expected the end of the clause"),
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek().tok, Tok::VSemi | Tok::Sym(";")) {
            self.pos += 1;
        }
    }

    fn names(&mut self) -> R<Vec<String>> {
        self.list(Self::qualname)
    }

    /// A tactic's `yields [only] to` names, each `L` or `T(X)`, then `when C` where a name binds its key: the names,
    /// and the condition with the names it binds (one key name X for all of them). A `when` may follow any name: it
    /// governs the names written with a key since the clause's start or the `when` before it (`yields to A(X) when C1,
    /// b, B(Y) when C2`), each group with its own key name; one `when` at the end governs them all. A name has one
    /// `when`.
    fn yield_names(&mut self, line: u32) -> R<(Vec<String>, Option<YieldWhen>)> {
        let mut to: Vec<String> = Vec::new();
        let mut groups: Vec<YieldWhen> = Vec::new();
        let mut keyed = Vec::new();
        let mut var: Option<String> = None;
        loop {
            let n = self.qualname()?;
            if self.eat_sym("(") {
                let x = self.ident()?;
                self.expect_sym(")")?;
                if groups.iter().any(|g| g.names.contains(&n)) {
                    return Err(ParseError { line, msg: format!("`yields ... {n}({x}) when`: `{n}` has a `when` already (one condition per name)") });
                }
                if var.as_ref().is_some_and(|v| *v != x) {
                    return Err(ParseError { line, msg: format!("`yields ... to {n}({x})`: the names written with a key before one `when` bind one name for it (here `{}`)", var.unwrap_or_default()) });
                }
                var = Some(x);
                keyed.push(n.clone());
            }
            to.push(n);
            if self.eat("when") {
                let cond = self.expr()?;
                let Some(v) = var.take() else {
                    return Err(ParseError { line, msg: "`yields ... when C`: C reads the taker's key, which a name written `T(X)` binds (`yields only to hunt(E) when ...`)".into() });
                };
                groups.push(YieldWhen {
                    names: std::mem::take(&mut keyed),
                    var: v,
                    cond,
                    line,
                    more: Vec::new(),
                });
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        if let Some(x) = var {
            return Err(ParseError { line, msg: format!("`yields ... to T({x})`: a name with a key takes a member only `when C` (write the condition)") });
        }
        let when = if groups.is_empty() {
            None
        } else {
            let mut first = groups.remove(0);
            first.more = groups;
            Some(first)
        };
        Ok((to, when))
    }

    // ------------------------------------------------------------------ documents

    /// One chunk: one form.
    pub fn form(&mut self) -> R<Form> {
        self.extra.clear();
        let line = self.line();
        let word = match &self.peek().tok {
            Tok::Ident(w) => w.clone(),
            _ => return self.err("expected a form (rule, goal, on, tactic, ...)"),
        };
        if word == "on" {
            return self.err("a reaction is named: `reaction NAME`, its event an `on` clause (`on sighting(N, G) at P`)");
        }
        // `override query NAME ...` / `override define NAME ...`: a later text replaces a named query or define; its
        // body may call the replaced one as `super(...)` (`resolve_overrides`, after every source is parsed).
        if word == "override" {
            self.pos += 1;
            let mut f = self.form()?;
            if !matches!(f.kind, FormKind::Define | FormKind::Query) {
                return Err(ParseError {
                    line,
                    msg: format!(
                        "`override` replaces a query or a define, not a {}",
                        f.kind.word()
                    ),
                });
            }
            f.clauses.push(Clause {
                c: C::Override,
                line,
            });
            return Ok(f);
        }
        // A lone `fact`, `enum` or `param` at column 0: a binding form with that one declaration (and no name).
        if matches!(word.as_str(), "fact" | "enum" | "param") {
            let d = self.decl()?;
            self.title();
            self.skip_separators();
            if self.peek().tok != Tok::Eof {
                return self.err("expected the declaration's end (one declaration)");
            }
            return Ok(Form {
                kind: FormKind::Binding,
                name: String::new(),
                title: None,
                params: Vec::new(),
                typed: Vec::new(),
                event: None,
                task: None,
                clauses: vec![Clause {
                    line,
                    c: C::Decl(d),
                }],
                line,
            });
        }
        let Some(kind) = FormKind::of(&word) else {
            return self.err(format!("`{word}` is no form of Taclang (binding, pattern, rule, goal, reaction, allocate, strategy, campaign, tactic, constraint, method, property, define, role)"));
        };
        self.pos += 1;
        let mut f = Form {
            kind,
            name: String::new(),
            title: None,
            params: Vec::new(),
            typed: Vec::new(),
            event: None,
            task: None,
            clauses: Vec::new(),
            line,
        };
        if kind == FormKind::Define || kind == FormKind::Query {
            return self.define(f);
        }
        match kind {
            FormKind::Allocate => f.name = "allocate".into(),
            _ => {
                f.name = self.qualname()?;
                if kind == FormKind::Pattern {
                    // (a pattern without parameters is a shared pattern of declarations: band sets, response tables,
                    // policies.)
                    if self.eat_sym("(") {
                        f.params = self.params()?;
                    }
                } else if kind.is_loop() && self.eat_sym("(") {
                    // A loop with parameters, fixed for its life.
                    f.typed = self.typed_params()?;
                } else if kind == FormKind::Twin {
                    // `twin name(params)` (`twin.rs`): the names a job's arguments stand for in its `when` and `do`.
                    if self.eat_sym("(") {
                        f.params = self.params()?;
                    }
                } else if self.is_sym("(") || self.is_sym(",") || self.is_sym("/") {
                    return self.err(format!("one heading form: `{} {} \"title\"`, then the scope, priority and placement clauses", kind.word(), f.name));
                }
                if let Tok::Str(s) = &self.peek().tok {
                    f.title = Some(s.clone());
                    self.pos += 1;
                }
                if kind == FormKind::Method {
                    self.expect("for")?;
                    let task = self.ident()?;
                    self.expect_sym("(")?;
                    f.task = Some((task, self.params()?));
                }
            }
        }
        self.expect_sym("{")?;
        self.skip_separators();
        // A loop's `continue while` stands for its `assess`: the lines of the two clauses, for the refusal of both.
        let mut continued = None;
        let mut assessed = None;
        while !self.is_sym("}") {
            if self.peek().tok == Tok::Eof {
                return self.err("expected `}` (the form's end)");
            }
            if kind.is_loop() && self.is("continue") {
                continued = Some(self.line());
            } else if kind.is_loop() && self.is("assess") {
                assessed = Some(self.line());
            }
            // A reaction's event, `on event(args) [at X]`, a clause of its own (once).
            if kind == FormKind::Reaction && self.is("on") {
                if f.event.is_some() {
                    return self.err("a second `on` clause: a reaction answers one event");
                }
                self.pos += 1;
                let ev = self.ident()?;
                self.expect_sym("(")?;
                let args = self.args(")")?;
                let at = self.opt("at")?;
                f.event = Some((ev, args, at));
                self.end_clause()?;
                self.skip_separators();
                continue;
            }
            if f.clauses.last().is_some_and(|c| matches!(c.c, C::With(_))) {
                return self.err("`with` is a form's last clause");
            }
            let cl = match kind {
                FormKind::Binding => {
                    let line = self.line();
                    let d = self.decl()?;
                    self.title();
                    Clause {
                        line,
                        c: C::Decl(d),
                    }
                }
                FormKind::Role => self.role_clause()?,
                _ => self.clause(kind)?,
            };
            f.clauses.push(cl);
            f.clauses.append(&mut self.extra);
            // A clause that ends in a block's `}` (orient, decide, sequence, goals, ...) needs no `;`.
            if self.pos == 0 || self.toks[self.pos - 1].tok != Tok::Sym("}") {
                self.end_clause()?;
            }
            self.skip_separators();
        }
        self.pos += 1;
        self.skip_separators();
        if self.peek().tok != Tok::Eof {
            return self.err("expected nothing after the form's end");
        }
        if let (Some(a), Some(b)) = (continued, assessed) {
            return Err(ParseError {
                line: a.max(b),
                msg: "a loop has either `assess` or `continue while` of its own".into(),
            });
        }
        Ok(f)
    }

    /// `define name [(typed params)]: type = expression [;]`, or with arms (`e1 if C1; e2 otherwise`); a `query` has
    /// the same shape, and `kept` and `tier T` before its `=`.
    fn define(&mut self, mut f: Form) -> R<Form> {
        f.name = self.ident()?;
        if self.eat_sym("(") {
            f.typed = self.typed_params()?;
        }
        self.expect_sym(":")?;
        let ty = super::binding::qtype_word(&self.qtype()?);
        // `query q(...): T kept [tier ...] = ...`: kept per argument tuple (`C::Kept`).
        let kline = self.line();
        let mut kept = self.eat("kept");
        // `query q(...): T tier remembered = ...` (`tiers.rs`): the body's default information tier.
        let tier = if self.is("tier") && !matches!(self.peek_at(1), Tok::Sym("(")) {
            self.pos += 1;
            Some(self.tier_word()?)
        } else {
            None
        };
        if !kept && tier.is_some() {
            kept = self.eat("kept");
        }
        if kept && f.kind != FormKind::Query {
            return Err(ParseError {
                line: kline,
                msg: "`kept` is a query's (`query q(...): T kept = ...`): a define is read inline at every call, \
                      this clause is not one of a define form"
                    .into(),
            });
        }
        let line = self.line();
        self.expect_sym("=")?;
        let e = self.expr_top()?;
        f.clauses.push(Clause {
            line,
            c: C::Define { ty, e },
        });
        if let Some(t) = tier {
            f.clauses.push(Clause {
                line,
                c: C::TierDefault(t),
            });
        }
        if kept {
            f.clauses.push(Clause {
                line: kline,
                c: C::Kept,
            });
        }
        self.skip_separators();
        // The query's or define's local names (`locals.rs`), after its body.
        if self.is("with") {
            let line = self.line();
            self.pos += 1;
            let v = self.locals()?;
            f.clauses.push(Clause {
                line,
                c: C::With(v),
            });
            self.skip_separators();
        }
        if self.peek().tok != Tok::Eof {
            return self.err(format!(
                "expected the {}'s end (one expression)",
                f.kind.word()
            ));
        }
        Ok(f)
    }

    /// The local names after `with`: one, and more after a separator while the next words are a local's head.
    fn locals(&mut self) -> R<Vec<Local>> {
        let mut v = vec![self.local()?];
        loop {
            let mut k = 0;
            while matches!(self.peek_at(k), Tok::VSemi | Tok::Sym(";")) {
                k += 1;
            }
            let head = matches!(self.peek_at(k), Tok::Ident(_))
                && (matches!(self.peek_at(k + 1), Tok::Sym("=" | ":" | "("))
                    || self.is_at(k + 1, "tier")
                    || self.is_at(k + 1, "kept"));
            if k == 0 || !head {
                return Ok(v);
            }
            self.pos += k;
            v.push(self.local()?);
        }
    }

    /// `NAME[(p: kind, ...)][: type] [tier X] [kept] = value` (no `: type`: bool).
    fn local(&mut self) -> R<Local> {
        let line = self.line();
        let name = self.ident()?;
        let params = if self.eat_sym("(") {
            self.typed_params()?
        } else {
            Vec::new()
        };
        let ty = if self.eat_sym(":") {
            super::binding::qtype_word(&self.qtype()?)
        } else {
            "bool".into()
        };
        let mut kept = self.eat("kept");
        let tier = if self.eat("tier") {
            Some(self.tier_word()?)
        } else {
            None
        };
        kept = kept || self.eat("kept");
        self.expect_sym("=")?;
        let at = self.line();
        let mut body = self.expr()?;
        if self.is("else") {
            body = self.else_chain(body, at)?;
        }
        let end_line = self.toks[self.pos - 1].line;
        Ok(Local {
            name,
            params,
            ty,
            tier,
            kept,
            body,
            line,
            end_line,
        })
    }

    fn tier_word(&mut self) -> R<Tier> {
        let w = self.ident()?;
        match tier_of(&w) {
            Some(t) => Ok(t),
            None => self.err(format!(
                "`tier seen|remembered|believed`: the body's default information tier, found `{w}`"
            )),
        }
    }

    /// `(name: kind, ...)` up to the closing `)` (already past the opening one).
    fn typed_params(&mut self) -> R<Vec<(String, String)>> {
        self.list_to(")", |p| {
            let n = p.ident()?;
            p.expect_sym(":")?;
            Ok((n, p.kind_word()?))
        })
    }

    /// A kind word: a name, or `set(k)`.
    fn kind_word(&mut self) -> R<String> {
        if self.is("set") && self.peek_at(1) == &Tok::Sym("(") {
            self.pos += 2;
            let k = self.ident()?;
            self.expect_sym(")")?;
            return Ok(format!("set({k})"));
        }
        if self.peek().tok == Tok::Num("1".into()) {
            self.pos += 1;
            return Ok("1".into());
        }
        self.ident()
    }

    /// One argument of a signature: `[label :] kind`.
    fn sig_arg(&mut self) -> R<SigArg> {
        Ok(SigArg {
            label: self.label()?,
            kind: self.kind_word()?,
        })
    }

    /// `(sigargs)` (already past the opening `(`).
    fn sig_args(&mut self) -> R<Vec<SigArg>> {
        self.list_to(")", Self::sig_arg)
    }

    /// A `role` form's clause: `fill`, `max e [per k]`, `yields never | margin e`.
    fn role_clause(&mut self) -> R<Clause> {
        let line = self.line();
        let w = self.ident()?;
        let c = match w.as_str() {
            "fill" => C::Fill(self.fill()?),
            "max" => {
                let e = self.expr()?;
                C::RoleMax(
                    e,
                    if self.eat("per") {
                        Some(self.ident()?)
                    } else {
                        None
                    },
                )
            }
            "yields" => {
                if self.eat("never") {
                    C::Yields(None)
                } else {
                    self.expect("margin")?;
                    C::Yields(Some(self.expr()?))
                }
            }
            _ => {
                return Err(ParseError {
                    line,
                    msg: format!("`{w}` is no clause of a role form (fill, max, yields)"),
                })
            }
        };
        Ok(Clause { line, c })
    }

    /// `fill { "|" fill }`: alternatives, each `any` or kinds joined by `,` (a unit with all of them).
    fn fill(&mut self) -> R<Vec<Vec<String>>> {
        let mut alts = Vec::new();
        loop {
            // `class C [with A]` / `infra_class C [with A]` (`taxonomy.rs`): one entry, the class and its attribute.
            if (self.is("class") || self.is("infra_class"))
                && matches!(self.peek_at(1), Tok::Ident(_))
            {
                let w = self.ident()?;
                let mut e = format!("{w} {}", self.ident()?);
                if self.eat("with") {
                    e = format!("{e} with {}", self.ident()?);
                }
                alts.push(vec![e]);
                if !self.eat_sym("|") {
                    return Ok(alts);
                }
                continue;
            }
            let mut one = vec![self.ident()?];
            // (`, name :` and `, name of` start the next declaration of a list, not another kind.)
            while self.is_sym(",")
                && matches!(self.peek_at(1), Tok::Ident(_))
                && !matches!(self.peek_at(2), Tok::Sym(":"))
                && !self.is_at(2, "of")
            {
                self.pos += 1;
                one.push(self.ident()?);
            }
            alts.push(one);
            if !self.eat_sym("|") {
                return Ok(alts);
            }
        }
    }

    fn params(&mut self) -> R<Vec<String>> {
        self.list_to(")", Self::ident)
    }

    // ------------------------------------------------------------------ clauses

    fn clause(&mut self, kind: FormKind) -> R<Clause> {
        let line = self.line();
        let word = match &self.peek().tok {
            Tok::Ident(w) => w.clone(),
            _ => return self.err("expected a clause"),
        };
        let c = match word.as_str() {
            // A shared pattern's declarations (filtered per binding).
            "bands" | "responses" | "policy" if kind == FormKind::Pattern => C::Decl(self.decl()?),
            // a tactic's `takes free`: its `wants` takes no lower priority's unit.
            "takes"
                if kind == FormKind::Tactic
                    && matches!(self.peek_at(1), Tok::Ident(w) if w == "free") =>
            {
                self.pos += 2;
                C::TakesFree
            }
            "takes" => self.takes_clause()?,
            "scope" => {
                self.pos += 1;
                let mut v = vec![self.ident()?];
                while self.eat_sym(",") || self.eat("and") {
                    v.push(self.ident()?);
                }
                C::Scope(v)
            }
            "in" => {
                self.pos += 1;
                C::In(self.ident()?)
            }
            // `twin.rs`: a rule's or goal's `twin NAME [(args)]`; a declaration's `split P`, `title "..."`, `later "..."`.
            "twin" if kind != FormKind::Twin && kind != FormKind::Pattern => self.twin_clause(line)?,
            "split" if kind == FormKind::Twin => {
                self.pos += 1;
                C::Twin(TwinClause::Split(self.ident()?))
            }
            "title" | "later" if kind == FormKind::Twin => {
                self.pos += 1;
                let Some(s) = self.title() else {
                    return self.err(format!("`{word}` takes a title in quotes"));
                };
                if word == "title" {
                    C::Twin(TwinClause::Title(s))
                } else {
                    C::Twin(TwinClause::Later(s))
                }
            }
            "priority" if self.is_at(1, "as") => {
                self.pos += 2;
                C::PriorityAs(self.ident()?)
            }
            "priority" => {
                self.pos += 1;
                C::Priority(self.priority_word(line)?)
            }
            "rules" => {
                self.pos += 1;
                C::Rules(self.priority_word(line)?)
            }
            "continue" if kind.is_loop() => {
                self.pos += 1;
                let (c, x) = self.continue_while()?;
                C::Block("assess".into(), vec![LoopItem::Continue(c, x)])
            }
            "when" => {
                self.pos += 1;
                C::When(self.expr()?)
            }
            // Local names (`locals.rs`). Not in CLAUSE_WORDS: `with` is a clause only here.
            "with" if matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.pos += 1;
                C::With(self.locals()?)
            }
            "where" => {
                self.pos += 1;
                let mut defs = vec![self.def()?];
                while self.is_sym(";") && !self.next_starts_clause(1) {
                    self.pos += 1;
                    if self.clause_end() {
                        continue;
                    }
                    defs.push(self.def()?);
                }
                C::Where(defs)
            }
            "do" => {
                self.pos += 1;
                C::Do(self.actions_clause()?)
            }
            "ladder" => {
                // `ladder A1 if C1; A2 if C2 [claims c max k]; ...`, cheapest first.
                self.pos += 1;
                let mut rungs = vec![self.rung()?];
                while self.is_sym(";") && !self.next_starts_clause(1) {
                    self.pos += 1;
                    if self.clause_end() {
                        break;
                    }
                    rungs.push(self.rung()?);
                }
                C::Ladder(rungs)
            }
            "cap" => {
                // `cap A if C`, A a rung's action.
                self.pos += 1;
                let a = self.ident()?;
                self.expect("if")?;
                C::Cap(a, self.expr()?)
            }
            "relax" => {
                // `relax after d`.
                self.pos += 1;
                self.expect("after")?;
                C::Relax(self.expr()?)
            }
            "sequence" => self.sequence_clause()?,
            "holds" | "while" | "until" | "cooldown" | "held" => C::Hold(self.hold()?),
            "for" | "at" if kind != FormKind::Property => C::Hold(self.hold()?),
            "switch" if self.is_at(1, "margin") => {
                self.pos += 2;
                C::SwitchMargin(self.expr()?)
            }
            "switch" => C::Hold(self.hold()?),
            "claims" => {
                self.pos += 1;
                C::Claims(self.claims()?)
            }
            // no clauses: refused with where the order is written
            "before" | "after" => {
                return self.err(format!(
                    "`{word}` is no clause: the arbiter orders forms of equal priority by the loop tree, each loop's forms as it writes them (its `runs` list, then the forms placed `in` it): write the order there"
                ))
            }
            "then" => {
                self.pos += 1;
                C::Then(self.actions()?)
            }
            "covers" => {
                self.pos += 1;
                C::Covers(self.names()?)
            }
            "tier" if !matches!(self.peek_at(1), Tok::Sym("(")) => {
                // `tier seen|remembered|believed` (`tiers.rs`): the form's default information tier.
                self.pos += 1;
                let w = self.ident()?;
                match tier_of(&w) {
                    Some(t) => C::TierDefault(t),
                    None => return self.err(format!("`tier seen|remembered|believed`: a form's default information tier, found `{w}`")),
                }
            }
            "owns" => self.owns_clause()?,
            "critical" => {
                // `critical part, ... [if C]`.
                self.pos += 1;
                let parts = self.names()?;
                let cond = self.opt("if")?;
                C::Critical(parts, cond)
            }
            "each" => {
                self.pos += 1;
                C::Each(self.binder()?)
            }
            // `enabled by S`: the form's switch (a parameter; on above 0).
            "enabled" if self.is_at(1, "by") => {
                self.pos += 2;
                C::Enabled(self.expr()?)
            }
            "score" => {
                self.pos += 1;
                C::Score(self.score()?)
            }
            "wants" => {
                self.pos += 1;
                C::Wants(self.wants()?)
            }
            "min" => {
                self.pos += 1;
                if self.eat("wants") {
                    C::Min(None)
                } else if self.eat("until") {
                    // `min until C`: the value floor of a first group.
                    C::MinUntil(self.expr()?)
                } else {
                    C::Min(Some(self.expr()?))
                }
            }
            "max" => {
                self.pos += 1;
                C::Max(self.expr()?)
            }
            "pick" => {
                self.pos += 1;
                C::Pick(self.expr()?)
            }
            "inertia" => {
                self.pos += 1;
                C::Inertia(self.expr()?)
            }
            // A tactic's task clauses (`validate` refuses them elsewhere).
            "grouped" => {
                self.pos += 1;
                C::Grouped
            }
            "rescues" => {
                self.pos += 1;
                C::Rescues
            }
            // a tactic's `soft`: its `wants` holds the units it takes softly. `soft except L, ... [until C]`, `soft
            // until C`: two more clauses beside `soft`.
            "soft" => self.soft_clause(kind, line)?,
            // a tactic's `trims`: its `wants ... until C` shrinks to the need.
            "trims" => {
                self.pos += 1;
                C::Trims
            }
            "lends" => {
                self.pos += 1;
                let e = self.expr()?;
                let share = self.eat("share");
                C::Lends(e, share)
            }
            "pace" => {
                self.pos += 1;
                C::Pace(self.expr()?)
            }
            "leaves" => {
                self.pos += 1;
                self.expect("when")?;
                C::Leaves(self.expr()?)
            }
            // a tactic's end action: `ends stop [if C]`
            "ends" if kind == FormKind::Tactic => {
                self.pos += 1;
                if !self.eat("stop") {
                    return self.err("a tactic's end action is `ends stop [if C]`: each member the ending task lets go that still carries an order gets one stop");
                }
                C::EndsStop(self.opt("if")?)
            }
            "yields" if kind == FormKind::Tactic => self.yields_clause(line)?,
            // `squad MISSION, ...`: the started tactic whose instances are the squads of these missions (values of a
            // text's enum).
            "squad" if kind == FormKind::Tactic => {
                self.pos += 1;
                C::Squad(self.names()?)
            }
            "together" if kind == FormKind::Tactic => self.together_clause(line)?,
            "hands" if kind == FormKind::Tactic => self.hands_clause(line)?,
            "together" => {
                self.pos += 1;
                C::Together(self.names()?)
            }
            "sub" => {
                self.pos += 1;
                C::Sub(self.list(|p| Ok((p.ident()?, p.opt_args()?)))?)
            }
            "assign" => {
                self.pos += 1;
                self.expect("by")?;
                let e = self.expr()?;
                let c = self.opt("if")?;
                C::AssignBy(e, c)
            }
            "throttle" => {
                self.pos += 1;
                self.expect("every")?;
                let d = self.expr()?;
                let mut on = Vec::new();
                if self.eat("on") {
                    self.expect("change")?;
                    self.expect("of")?;
                    on = self.list(Self::expr)?;
                }
                C::Throttle(d, on)
            }
            "within" if kind == FormKind::Property => self.temporal()?,
            "within" => {
                self.pos += 1;
                C::Within(self.expr()?)
            }
            "always" | "never" => self.temporal()?,
            "refuse" => self.refuse_clause(line)?,
            "fix" => self.fix_clause()?,
            "give" if kind == FormKind::Goal || kind == FormKind::Tactic => {
                // `give by e [if C]`.
                self.pos += 1;
                self.expect("by")?;
                let e = self.expr()?;
                let c = self.opt("if")?;
                C::GiveBy(e, c)
            }
            "cycle" => {
                self.pos += 1;
                C::Cycle(self.expr()?)
            }
            "serves" => {
                // (A list, the parent goal first; or a single goal.)
                self.pos += 1;
                C::Serves(self.list(Self::ident)?)
            }
            "runs" => {
                self.pos += 1;
                C::Runs(self.names()?)
            }
            "wakes" => {
                self.pos += 1;
                self.expect("on")?;
                C::Wakes(self.names()?)
            }
            "budget" => {
                self.pos += 1;
                C::Budget(self.named_block()?)
            }
            "goals" => {
                self.pos += 1;
                C::Goals(self.named_block()?)
            }
            "weights" => {
                self.pos += 1;
                C::Weights(self.named_block()?)
            }
            "spend" => self.spend_clause()?,
            "observe" | "orient" | "decide" | "act" | "assess" => {
                self.pos += 1;
                C::Block(word.clone(), self.loop_block(&word)?)
            }
            "spawn" => self.spawn_clause(line)?,
            "subtasks" => {
                self.pos += 1;
                let mut v = vec![self.subtask()?];
                while self.is_sym(";") && !self.next_starts_clause(1) {
                    self.pos += 1;
                    v.push(self.subtask()?);
                }
                C::Subtasks(v)
            }
            "ordering" => {
                self.pos += 1;
                if self.eat("ordered") {
                    C::Ordering(Vec::new())
                } else {
                    C::Ordering(self.list(|p| {
                        let a = p.ident()?;
                        p.expect_sym("<")?;
                        Ok((a, p.ident()?))
                    })?)
                }
            }
            "depth" => {
                self.pos += 1;
                self.expect("max")?;
                C::DepthMax(self.expr()?)
            }
            "checked" => {
                self.pos += 1;
                self.expect("in")?;
                C::Checked(self.names()?)
            }
            "pool" | "order" | "keep" | "take" if kind == FormKind::Allocate => {
                self.pos += 1;
                C::Alloc(word.clone(), Some(self.expr()?))
            }
            "give" if kind == FormKind::Allocate => {
                // The hand-out rule has no grammar: its words are skipped.
                self.pos += 1;
                while !self.clause_end() {
                    self.pos += 1;
                }
                C::Alloc(word.clone(), None)
            }
            "rest" if kind == FormKind::Allocate => {
                self.pos += 1;
                C::Alloc(
                    word.clone(),
                    Some(Expr::word(self.ident()?, line)),
                )
            }
            "gain" => {
                self.pos += 1;
                C::Gain(self.expr()?)
            }
            "threatens" => {
                self.pos += 1;
                C::Threatens(self.expr()?)
            }
            _ => {
                return self.err(format!("`{word}` is no clause of {}", a_form(kind)))
            }
        };
        Ok(Clause { line, c })
    }

    /// `takes T [rows r, ... | except r, ...]`.
    fn takes_clause(&mut self) -> R<C> {
        self.pos += 1;
        let table = self.ident()?;
        let (rows, except) = if self.eat("rows") {
            (self.names()?, false)
        } else if self.eat("except") {
            (self.names()?, true)
        } else {
            (Vec::new(), false)
        };
        Ok(C::Takes {
            table,
            rows,
            except,
        })
    }

    /// A rule's or goal's `twin NAME [(args)]`.
    fn twin_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let name = self.ident()?;
        let mut args = Vec::new();
        if self.eat_sym("(") {
            for a in self.args(")")? {
                if a.label.is_some() {
                    return Err(ParseError {
                        line,
                        msg: "a twin's arguments are unlabelled, in the declaration's order".into(),
                    });
                }
                args.push(a.e);
            }
        }
        Ok(C::Twin(TwinClause::Use { name, args }))
    }

    /// `sequence { N actions holds; ... }`.
    fn sequence_clause(&mut self) -> R<C> {
        self.pos += 1;
        self.expect_sym("{")?;
        let mut steps = Vec::new();
        self.skip_separators();
        while !self.eat_sym("}") {
            let sl = self.line();
            let n = match &self.peek().tok {
                Tok::Num(n) => n.clone(),
                _ => return self.err("a step starts with its number"),
            };
            self.pos += 1;
            let actions = self.actions()?;
            let mut holds = Vec::new();
            while !self.clause_end() {
                holds.push(self.hold()?);
            }
            steps.push(Step {
                n,
                actions,
                holds,
                line: sl,
            });
            self.end_clause()?;
            self.skip_separators();
        }
        Ok(C::Sequence(steps))
    }

    /// `owns class C, ...` or `owns infra_class C, ...` (`taxonomy.rs`).
    fn owns_clause(&mut self) -> R<C> {
        self.pos += 1;
        let infra = match self.ident()?.as_str() {
            "class" => false,
            "infra_class" => true,
            w => {
                return self.err(format!(
                    "`owns class C, ...` or `owns infra_class C, ...`, found `{w}`"
                ))
            }
        };
        Ok(C::Owns {
            infra,
            classes: self.names()?,
        })
    }

    /// A tactic's `soft`; `except L, ...` and `until C` behind it are two more clauses.
    fn soft_clause(&mut self, kind: FormKind, line: u32) -> R<C> {
        self.pos += 1;
        if kind == FormKind::Tactic && self.eat("except") {
            let except = self.names()?;
            self.extra.push(Clause {
                line,
                c: C::SoftExcept(except),
            });
        }
        if kind == FormKind::Tactic && self.eat("until") {
            let e = self.expr()?;
            self.extra.push(Clause {
                line,
                c: C::SoftUntil(e),
            });
        }
        Ok(C::Soft)
    }

    /// A tactic's `yields`: `never`, `to L, ...` or `only to L, ...`; `yields never to L, ...` is a clause of its own.
    fn yields_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let refusal = || ParseError {
            line,
            msg: "a tactic's `yields` is `never`, `to L, ...` or `only to L, ...`".into(),
        };
        let c = if self.is("never") && self.is_at(1, "to") {
            self.pos += 2;
            C::YieldsNeverTo(self.names()?)
        } else if self.eat("never") {
            C::TaskYields {
                only: false,
                never: true,
                to: Vec::new(),
                when: None,
            }
        } else if self.eat("to") {
            let (to, when) = self.yield_names(line)?;
            C::TaskYields {
                only: false,
                never: false,
                to,
                when,
            }
        } else if self.eat("only") {
            if !self.eat("to") {
                return Err(refusal());
            }
            let (to, when) = self.yield_names(line)?;
            C::TaskYields {
                only: true,
                never: false,
                to,
                when,
            }
        } else {
            return Err(refusal());
        };
        Ok(c)
    }

    /// A tactic's `together R [at E] [share S] [until C]`.
    fn together_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let refusal = || ParseError {
            line,
            msg: "a tactic's `together` is `together R [at E] [share S] [until C]`".into(),
        };
        if self.clause_end() {
            return Err(refusal());
        }
        let r = self.expr().map_err(|_| refusal())?;
        // A name list (`together a, b`, the goal's form) continues with a comma.
        if self.is_sym(",") {
            return Err(refusal());
        }
        let at = self.opt("at")?;
        let share = self.opt("share")?;
        // `until C`: the gathering ends when C holds.
        let until = self.opt("until")?;
        Ok(C::TogetherAt {
            r,
            at,
            share,
            until,
        })
    }

    /// `hands to T(K) [on done, failed, timeout]`.
    fn hands_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let refusal = || ParseError {
            line,
            msg: "a tactic's `hands` is `hands to T(K) [on done, failed, timeout]`".into(),
        };
        if !self.eat("to") {
            return Err(refusal());
        }
        let to = self.ident().map_err(|_| refusal())?;
        if !self.eat_sym("(") {
            return Err(refusal());
        }
        let key = self.expr().map_err(|_| refusal())?;
        if !self.eat_sym(")") {
            return Err(refusal());
        }
        let on = if self.eat("on") {
            self.list(|p| {
                        let w = p.ident()?;
                        if !matches!(w.as_str(), "done" | "failed" | "timeout") {
                            return Err(ParseError {
                                line,
                                msg: "`hands ... on` names an end: done, failed or timeout (an `abort ... frees` frees its members; a parent's end ends the tasks it started)".into(),
                            });
                        }
                        Ok(w)
                    })?
        } else {
            Vec::new()
        };
        Ok(C::Hands { to, key, on })
    }

    /// `refuse a, b, c(x: T) where C`: one refusal per command, with the same arguments and condition.
    fn refuse_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let mut names: Vec<String> = Vec::new();
        while matches!(self.peek_at(1), Tok::Sym(",")) {
            names.push(self.ident()?);
            self.pos += 1;
        }
        let (action, args) = self.act_pattern()?;
        names.push(action);
        if let Some(twice) = names
            .iter()
            .enumerate()
            .find_map(|(i, n)| names[..i].contains(n).then_some(n))
        {
            return Err(ParseError {
                line,
                msg: format!("`refuse` names `{twice}` twice"),
            });
        }
        let filter = self.opt("where")?;
        let mut all = names.into_iter().map(|action| C::Refuse {
            action,
            args: args.clone(),
            filter: filter.clone(),
        });
        let first = all.next().expect("a command");
        self.extra.extend(all.map(|c| Clause { line, c }));
        Ok(first)
    }

    /// `fix action(args) [where C] to label: value`.
    fn fix_clause(&mut self) -> R<C> {
        self.pos += 1;
        let (action, args) = self.act_pattern()?;
        let filter = self.opt("where")?;
        self.expect("to")?;
        let label = self.ident()?;
        self.expect_sym(":")?;
        Ok(C::Fix {
            action,
            args,
            filter,
            label,
            value: self.expr()?,
        })
    }

    /// `spend R above e | when T [for d] [unless C]`: the root's spend policy (check 70).
    fn spend_clause(&mut self) -> R<C> {
        self.pos += 1;
        let resource = self.ident()?;
        let trigger = if self.eat("above") {
            SpendTrigger::Above(self.expr()?)
        } else if self.eat("when") {
            SpendTrigger::When(self.expr()?)
        } else {
            return self.err(format!("`spend {resource}` takes its trigger: `above` a stock threshold, or `when` a condition"));
        };
        let dur = self.opt("for")?;
        let unless = self.opt("unless")?;
        Ok(C::Spend {
            resource,
            trigger,
            dur,
            unless,
        })
    }

    /// `spawn strategy|campaign|tactic NAME [(args)] [for S] [budget {...}]`.
    fn spawn_clause(&mut self, line: u32) -> R<C> {
        self.pos += 1;
        let k = self.ident()?;
        if !matches!(k.as_str(), "strategy" | "campaign" | "tactic") {
            return Err(ParseError {
                line,
                msg: format!("spawn takes strategy, campaign or tactic, found `{k}`"),
            });
        }
        let name = self.ident()?;
        let args = self.opt_args()?;
        let for_ = if self.eat("for") {
            // `for started` is the path `started` (lowering reads it).
            if self.is("started")
                && *self.peek_at(1) != Tok::Sym("(")
                && *self.peek_at(1) != Tok::Sym(".")
            {
                self.pos += 1;
                Some(Expr::word("started", line))
            } else {
                Some(self.expr()?)
            }
        } else {
            None
        };
        if args.is_empty() && for_.is_none() {
            return Err(ParseError {
                line,
                msg: format!("spawn {k} {name} needs `for` or its arguments"),
            });
        }
        let budget = if self.eat("budget") {
            self.named_block()?
        } else {
            Vec::new()
        };
        Ok(C::Spawn {
            kind: k,
            name,
            args,
            for_,
            budget,
        })
    }

    /// A refusal's or a fix's action pattern: `name(arg, label: arg, ...)`, each arg a name or `_` (the
    /// names bind the refused action's arguments).
    fn act_pattern(&mut self) -> R<ActPattern> {
        let action = self.ident()?;
        self.expect_sym("(")?;
        let args = self.list_to(")", |p| {
            let label = if matches!(p.peek_at(1), Tok::Sym(":")) {
                let l = p.ident()?;
                p.pos += 1;
                Some(l)
            } else {
                None
            };
            Ok((label, p.ident()?))
        })?;
        Ok((action, args))
    }

    /// One rung of a ladder: `action if condition [claims claim]`.
    fn rung(&mut self) -> R<Rung> {
        let line = self.line();
        let action = self.action()?;
        if !self.eat("if") {
            return self.err("a ladder's rung is `action if condition`");
        }
        let cond = self.expr()?;
        let claim = if self.eat("claims") {
            let mut cs = self.claims()?;
            if cs.len() != 1 {
                return Err(ParseError {
                    line,
                    msg: "a rung claims one capacity (`claims k(G) max n`)".into(),
                });
            }
            cs.pop()
        } else {
            None
        };
        Ok(Rung {
            action,
            cond,
            claim,
            line,
        })
    }

    /// Does the token `k` ahead start a clause (a clause word not followed by `(`)?
    fn next_starts_clause(&self, k: usize) -> bool {
        match self.peek_at(k) {
            Tok::Ident(w) => {
                CLAUSE_WORDS.contains(&w.as_str()) && *self.peek_at(k + 1) != Tok::Sym("(")
            }
            Tok::VSemi | Tok::Sym("}") | Tok::Eof => true,
            _ => false,
        }
    }

    fn temporal(&mut self) -> R<C> {
        let kw = self.ident()?;
        match kw.as_str() {
            "always" => {
                let cond = self.expr()?;
                if self.eat("implies") {
                    self.expect("within")?;
                    let d = self.expr()?;
                    self.expect_sym(":")?;
                    let then = self.expr()?;
                    return Ok(C::Temporal {
                        kw,
                        cond,
                        within: Some(d),
                        then: Some(then),
                    });
                }
                Ok(C::Temporal {
                    kw,
                    cond,
                    within: None,
                    then: None,
                })
            }
            "never" => Ok(C::Temporal {
                kw,
                cond: self.expr()?,
                within: None,
                then: None,
            }),
            _ => {
                let d = self.expr()?;
                self.expect_sym(":")?;
                Ok(C::Temporal {
                    kw,
                    cond: self.expr()?,
                    within: Some(d),
                    then: None,
                })
            }
        }
    }

    fn named_block(&mut self) -> R<Vec<(String, Expr)>> {
        self.expect_sym("{")?;
        let mut v = Vec::new();
        self.skip_separators();
        while !self.eat_sym("}") {
            let n = self.ident()?;
            self.expect_sym(":")?;
            v.push((n, self.expr()?));
            self.end_clause()?;
            self.skip_separators();
        }
        Ok(v)
    }

    fn subtask(&mut self) -> R<(String, Expr)> {
        let line = self.line();
        let name = self.ident()?;
        self.expect_sym(":")?;
        // (Its action, spawn or sub and its holds are read as one expression, for the name check.)
        let mut parts = Vec::new();
        if self.eat("spawn") {
            let k = self.ident()?;
            let n = self.ident()?;
            parts.push(Expr::Path {
                parts: vec![k, n],
                unit: None,
                line,
            });
            if self.eat("for") {
                parts.push(self.expr()?);
            }
            if self.eat("budget") {
                parts.extend(self.named_block()?.into_iter().map(|x| x.1));
            }
        } else if self.eat("sub") {
            parts.push(Expr::word(self.ident()?, line));
        } else {
            let a = self.action()?;
            if let Action::Call { name, args, line } = a {
                parts.push(Expr::Call { name, args, line });
            }
        }
        while !self.clause_end() && !self.is_sym(";") {
            let h = self.hold()?;
            if let Hold::While(e) | Hold::Until(e) | Hold::For(e) = h {
                parts.push(e);
            }
        }
        Ok((
            name,
            Expr::Special {
                kw: "subtask".into(),
                parts,
                line,
            },
        ))
    }

    fn def(&mut self) -> R<Def> {
        let line = self.line();
        let name = self.ident()?;
        let params = if self.eat_sym("(") {
            self.params()?
        } else {
            Vec::new()
        };
        self.expect_sym("=")?;
        let e = self.expr_top()?;
        Ok(Def {
            name,
            params,
            e,
            line,
        })
    }

    fn binder(&mut self) -> R<Binder> {
        let mut parts = vec![self.bind_part(false)?];
        while self.is("for") {
            self.pos += 1;
            parts.push(self.bind_part(true)?);
        }
        Ok(Binder { parts })
    }

    /// `x in S [: C]`; after a `for` also `x = e [: C]`.
    fn bind_part(&mut self, or_eq: bool) -> R<BindPart> {
        let line = self.line();
        let var = self.ident()?;
        let eq = or_eq && self.eat_sym("=");
        if !eq {
            self.expect("in")?;
        }
        let set = self.expr()?;
        let filter = if self.eat_sym(":") {
            Some(self.expr()?)
        } else {
            None
        };
        Ok(BindPart {
            var,
            eq,
            set,
            filter,
            line,
        })
    }

    fn score(&mut self) -> R<Score> {
        if !self.is("weight") && !self.is("consider") {
            return Ok(Score::Plain(self.expr()?));
        }
        let weight = self.opt("weight")?;
        let mut items = Vec::new();
        while self.eat("consider") {
            let name = if matches!(self.peek_at(1), Tok::Sym(":")) {
                let n = self.ident()?;
                self.pos += 1;
                Some(n)
            } else {
                None
            };
            let e = self.expr()?;
            self.expect("by")?;
            let mut p = vec![self.ident()?];
            while self.eat_sym(".") {
                p.push(self.ident()?);
            }
            items.push((name, e, p));
        }
        if items.is_empty() {
            return self.err("a weighted score needs `consider`");
        }
        Ok(Score::Considered { weight, items })
    }

    fn wants(&mut self) -> R<Wants> {
        if self.eat("none") {
            return Ok(Wants::None);
        }
        if self.eat("rest") {
            return Ok(Wants::Rest);
        }
        let mut alts = vec![self.want()?];
        while self.eat_sym("|") {
            alts.push(self.want()?);
        }
        let else_none = if self.eat("else") {
            self.expect("none")?;
            true
        } else {
            false
        };
        Ok(Wants::Some { alts, else_none })
    }

    fn want(&mut self) -> R<Want> {
        let line = self.line();
        let role = self.ident()?;
        self.expect_sym(":")?;
        let mobility = if matches!(self.peek().tok, Tok::Ident(_))
            && !self.is("until")
            && self.peek_at(1) != &Tok::Sym(".")
        {
            Some(self.ident()?)
        } else {
            None
        };
        if self.eat("until") {
            let c = self.expr()?;
            self.expect("of")?;
            let kinds = if self.eat("any") {
                vec!["any".to_string()]
            } else {
                let mut v = vec![self.ident()?];
                while self.eat_sym("+") {
                    v.push(self.ident()?);
                }
                v
            };
            let tag = self.want_tag()?;
            return Ok(Want {
                role,
                mobility,
                parts: Vec::new(),
                until: Some((c, kinds)),
                tag,
                line,
            });
        }
        let mut parts = Vec::new();
        loop {
            let q = self.quantity()?;
            let k = self.ident()?;
            parts.push((q, k));
            if !self.eat_sym("+") {
                break;
            }
        }
        let tag = self.want_tag()?;
        Ok(Want {
            role,
            mobility,
            parts,
            until: None,
            tag,
            line,
        })
    }

    /// A want's `as: TAG`.
    fn want_tag(&mut self) -> R<Option<String>> {
        if self.is("as") && self.peek_at(1) == &Tok::Sym(":") {
            self.pos += 2;
            return Ok(Some(self.ident()?));
        }
        Ok(None)
    }

    /// `(number | param | "(" expr ")") [unit]` (the parenthesised form for goals and tactics).
    fn quantity(&mut self) -> R<Expr> {
        let line = self.line();
        match &self.peek().tok {
            Tok::Sym("(") => {
                self.pos += 1;
                let e = self.expr_top()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Num(n) => {
                let text = n.clone();
                self.pos += 1;
                Ok(Expr::Num {
                    text,
                    unit: self.unit_suffix(),
                    line,
                })
            }
            Tok::Ident(_) if self.peek_at(1) == &Tok::Sym(".") => {
                let parts = self.path_parts()?;
                Ok(Expr::Path {
                    parts,
                    unit: self.unit_suffix(),
                    line,
                })
            }
            _ => self.err("expected a quantity (a number or a parameter)"),
        }
    }

    fn claims(&mut self) -> R<Vec<Claim>> {
        self.list(Self::claims_one)
    }

    fn hold(&mut self) -> R<Hold> {
        self.eat("holds");
        let w = self.ident()?;
        Ok(match w.as_str() {
            "while" => Hold::While(self.expr()?),
            "until" => {
                if self.is("clear") && self.peek_at(1) == &Tok::Sym("(") {
                    self.pos += 2;
                    let e = self.expr()?;
                    self.expect_sym(")")?;
                    Hold::UntilClear(e)
                } else {
                    Hold::Until(self.expr()?)
                }
            }
            "for" => Hold::For(self.expr()?),
            "at" => {
                self.expect("least")?;
                Hold::AtLeast(self.expr()?)
            }
            "cooldown" => {
                let d = self.expr()?;
                let per = if self.eat("per") { Some(self.ident()?) } else { None };
                // `cooldown D [per X] from start`: the rest counts from the last start.
                let from_start = if self.eat("from") {
                    self.expect("start")?;
                    true
                } else {
                    false
                };
                Hold::Cooldown(d, per, from_start)
            }
            "switch" => {
                self.expect("on")?;
                let on = self.expr()?;
                let on_for = self.opt("for")?;
                self.expect("off")?;
                Hold::Switch { on, on_for, off: self.expr()? }
            }
            "held" => {
                self.expect("while")?;
                self.expect("remembered")?;
                Hold::HeldWhileRemembered
            }
            _ => return Err(ParseError { line: self.line(), msg: format!("`{w}` is no duration clause (while, until, for, at least, cooldown, switch on, held while remembered)") }),
        })
    }

    // ------------------------------------------------------------------ actions

    /// A `do` clause's body: `first { ... }` or actions.
    fn actions_clause(&mut self) -> R<Actions> {
        if self.is("first") && self.peek_at(1) == &Tok::Sym("{") {
            self.pos += 2;
            let mut a = Actions {
                first: true,
                ..Default::default()
            };
            self.skip_separators();
            while !self.eat_sym("}") {
                a.items.push(self.guarded()?);
                self.end_clause()?;
                self.skip_separators();
            }
            return Ok(a);
        }
        self.actions()
    }

    fn actions(&mut self) -> R<Actions> {
        let mut a = Actions::default();
        self.action_item(&mut a)?;
        loop {
            // (`; name:` is the next option of a `choose`, not an action.)
            if self.is_sym(";")
                && !self.next_starts_clause(1)
                && !(matches!(self.peek_at(1), Tok::Ident(_)) && *self.peek_at(2) == Tok::Sym(":"))
            {
                self.pos += 1;
                while self.is_sym(";") {
                    self.pos += 1;
                }
                if self.clause_end() {
                    break;
                }
                self.action_item(&mut a)?;
                continue;
            }
            break;
        }
        if self.eat("else") {
            a.otherwise = Some(Box::new(self.action()?));
        }
        Ok(a)
    }

    /// One item of a list of actions: a guarded action, or a block `first for x in S { a1, a2 if C1; b if C2; c
    /// otherwise }`, whose actions go into `a.items` as `a1 for x in S if C1`, ... (`EachFirst`).
    fn action_item(&mut self, a: &mut Actions) -> R<()> {
        if !(self.is("first") && self.is_at(1, "for")) {
            a.items.push(self.guarded()?);
            return Ok(());
        }
        let line = self.line();
        self.pos += 2;
        let var = self.ident()?;
        self.expect("in")?;
        let set = self.expr()?;
        self.expect_sym("{")?;
        let start = a.items.len();
        let mut lines = Vec::new();
        self.skip_separators();
        while !self.eat_sym("}") {
            let acts = self.list(Self::action)?;
            if self.is("for") && matches!(self.peek_at(1), Tok::Ident(_)) && self.is_at(2, "in") {
                return self.err(format!("a line of `first for {var} in ... {{ ... }}` is read for each element of the block's set: it has no `for` of its own"));
            }
            let guard = if self.eat("if") {
                Some(Some(self.expr()?))
            } else if self.eat("otherwise") {
                Some(None)
            } else {
                None
            };
            lines.push(acts.len());
            for action in acts {
                a.items.push(Guarded {
                    action,
                    each: Some((var.clone(), set.clone())),
                    guard: guard.clone(),
                });
            }
            self.end_clause()?;
            self.skip_separators();
        }
        if lines.is_empty() {
            return Err(ParseError {
                line,
                msg: format!("`first for {var} in ... {{ }}`: the block has no line"),
            });
        }
        a.each_first.push(EachFirst { start, lines, line });
        Ok(())
    }

    fn guarded(&mut self) -> R<Guarded> {
        let action = self.action()?;
        let each =
            if self.is("for") && matches!(self.peek_at(1), Tok::Ident(_)) && self.is_at(2, "in") {
                self.pos += 1;
                let v = self.ident()?;
                self.expect("in")?;
                Some((v, self.expr()?))
            } else {
                None
            };
        let guard = if self.eat("if") {
            Some(Some(self.expr()?))
        } else if self.eat("otherwise") {
            Some(None)
        } else {
            None
        };
        Ok(Guarded {
            action,
            each,
            guard,
        })
    }

    fn action(&mut self) -> R<Action> {
        let line = self.line();
        if self.is("mark") {
            self.pos += 1;
            let believed = self.eat("believed");
            let fact = self.ident()?;
            let args = self.opt_args()?;
            let value = if self.eat_sym("=") {
                Some(self.expr()?)
            } else {
                None
            };
            let confidence = self.opt("confidence")?;
            let end = if self.eat("for") {
                if self.eat("match") {
                    MarkEnd::Match
                } else {
                    MarkEnd::For(self.expr()?)
                }
            } else if self.eat("until") {
                MarkEnd::Until(self.expr()?)
            } else {
                return self.err("a mark ends `for d`, `for match` or `until C`");
            };
            return Ok(Action::Mark {
                believed,
                fact,
                args,
                value,
                confidence,
                end,
                line,
            });
        }
        if self.is("raise") {
            self.pos += 1;
            let goal = self.qualname()?;
            let at = self.opt("at")?;
            self.expect("by")?;
            return Ok(Action::Raise {
                goal,
                at,
                by: self.expr()?,
                line,
            });
        }
        if self.is("choose") && matches!(self.peek_at(1), Tok::Ident(_)) && self.is_at(2, "from") {
            // `choose P from T default first [wait d]`: the options are T's matching rows, named by row.
            self.pos += 1;
            let name = self.ident()?;
            self.pos += 1;
            let table = self.ident()?;
            self.expect("default")?;
            let default = self.ident()?;
            let wait = self.opt("wait")?;
            return Ok(Action::Choose {
                name,
                options: Vec::new(),
                default,
                wait,
                from: Some(table),
                line,
            });
        }
        if self.is("choose") && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.pos += 1;
            let name = self.ident()?;
            self.expect_sym("{")?;
            let mut options = Vec::new();
            self.skip_separators();
            while !self.eat_sym("}") {
                let o = self.ident()?;
                self.expect_sym(":")?;
                options.push((o, self.actions()?));
                self.skip_separators();
            }
            self.expect("default")?;
            let default = self.ident()?;
            let wait = self.opt("wait")?;
            return Ok(Action::Choose {
                name,
                options,
                default,
                wait,
                from: None,
                line,
            });
        }
        if self.is("queue")
            && matches!(self.peek_at(1), Tok::Ident(w) if matches!(w.as_str(), "add" | "remove" | "sort" | "clear"))
        {
            return self.queue_action();
        }
        // `start T(K)` starts an instance of a started tactic for the key. `restart T(K)`: the same, and a
        // running T(K) ends and hands its members on.
        if self.is("start") || self.is("restart") {
            let word = if self.is("restart") {
                "restart"
            } else {
                "start"
            };
            if !(matches!(self.peek_at(1), Tok::Ident(_)) && *self.peek_at(2) == Tok::Sym("(")) {
                return Err(ParseError {
                    line,
                    msg: format!("`{word}` takes a tactic and its key: `{word} T(K)`"),
                });
            }
            self.pos += 1;
            let tactic = self.ident()?;
            self.pos += 1;
            let args = self.args(")")?;
            if args.len() != 1 {
                return Err(ParseError {
                    line,
                    msg: format!("`{word} T(K)`: a started tactic has one parameter, its key"),
                });
            }
            let key = args.into_iter().next().unwrap().e;
            return Ok(Action::Start {
                tactic,
                key,
                anew: word == "restart",
                line,
            });
        }
        let name = match &self.peek().tok {
            Tok::Ident(n) => n.clone(),
            _ => return self.err("expected an action `name(args)`"),
        };
        if self.peek_at(1) != &Tok::Sym("(") {
            return self.err(format!(
                "expected an action `{name}(...)`: an action is a call"
            ));
        }
        self.pos += 2;
        let args = self.args(")")?;
        if matches!(
            name.as_str(),
            "form" | "become" | "merge" | "join" | "release" | "dissolve"
        ) {
            let as_name = if self.eat("as") {
                Some(self.ident()?)
            } else {
                None
            };
            return Ok(Action::Group {
                kind: name,
                args,
                as_name,
                line,
            });
        }
        Ok(Action::Call { name, args, line })
    }

    /// `queue add K [n] at P [priority p]`, `queue remove K at P`, `queue sort at P by K`, `queue clear at P` (at
    /// `queue`).
    fn queue_action(&mut self) -> R<Action> {
        let line = self.line();
        self.expect("queue")?;
        let w = self.ident()?;
        let (op, item, n) = match w.as_str() {
            "add" => {
                let k = self.expr()?;
                let n = if self.is("at") {
                    None
                } else {
                    Some(self.expr()?)
                };
                (QueueOp::Add, Some(k), n)
            }
            "remove" => (QueueOp::Remove, Some(self.expr()?), None),
            "sort" => (QueueOp::Sort, None, None),
            _ => (QueueOp::Clear, None, None),
        };
        self.expect("at")?;
        let at = self.expr()?;
        let mut item = item;
        if op == QueueOp::Sort {
            self.expect("by")?;
            item = Some(self.expr()?);
        }
        let prio = if op == QueueOp::Add && self.eat("priority") {
            let p = self.ident()?;
            match p.as_str() {
                "P0" | "P1" | "P2" | "P3" | "P4" => Some(p.as_bytes()[1] - b'0'),
                _ => {
                    return Err(ParseError {
                        line,
                        msg: format!("a queue entry's priority is P0-P4, found `{p}`"),
                    })
                }
            }
        } else {
            None
        };
        Ok(Action::Queue {
            op,
            item,
            n,
            at,
            prio,
            line,
        })
    }

    /// Arguments up to `close` (already past the opening one).
    fn args(&mut self, close: &str) -> R<Vec<Arg>> {
        self.list_to(close, |p| {
            Ok(Arg {
                label: p.label()?,
                e: p.expr_top()?,
            })
        })
    }

    /// `label :` before an argument, where one is written.
    fn label(&mut self) -> R<Option<String>> {
        if matches!(self.peek().tok, Tok::Ident(_)) && self.peek_at(1) == &Tok::Sym(":") {
            let l = self.ident()?;
            self.pos += 1;
            return Ok(Some(l));
        }
        Ok(None)
    }

    // ------------------------------------------------------------------ loop blocks

    /// What follows `continue`: `while C [margin m against e] [trend d] {inform}`.
    fn continue_while(&mut self) -> R<(Expr, Extra)> {
        self.expect("while")?;
        let c = self.expr()?;
        let mut x = Extra::default();
        if self.eat("margin") {
            let m = self.expr()?;
            self.expect("against")?;
            x.margin = Some((m, self.expr()?));
        }
        if self.eat("trend") {
            x.trend = Some(self.expr()?);
        }
        x.informs = self.informs()?;
        Ok((c, x))
    }

    fn priority_word(&mut self, line: u32) -> R<u8> {
        let p = self.ident()?;
        match p.as_str() {
            "P0" | "P1" | "P2" | "P3" | "P4" => Ok(p.as_bytes()[1] - b'0'),
            _ => Err(ParseError {
                line,
                msg: format!("a priority is P0-P4, found `{p}`"),
            }),
        }
    }

    /// What follows a binding's `default` (`defaults.rs`).
    fn default_decl(&mut self, line: u32) -> R<DefaultDecl> {
        let w = self.ident()?;
        Ok(match w.as_str() {
            "scope" => {
                let mut v = vec![self.ident()?];
                while self.eat_sym(",") || self.eat("and") {
                    v.push(self.ident()?);
                }
                DefaultDecl::Scope(v)
            }
            "cycle" => DefaultDecl::Cycle(self.expr()?),
            "wants" => {
                self.expect("none")?;
                DefaultDecl::Wants
            }
            "orient" | "decide" | "act" | "assess" | "weights" => {
                self.expect_sym("{")?;
                self.skip_separators();
                self.expect_sym("}")?;
                if w == "weights" {
                    DefaultDecl::Weights
                } else {
                    DefaultDecl::Block(w)
                }
            }
            "in" if self.eat("heading") => DefaultDecl::InHeading,
            "fact" if self.eat("by") => {
                self.expect("mark")?;
                DefaultDecl::FactByMark
            }
            _ => {
                return Err(ParseError {
                    line,
                    msg: format!("a default is `scope`, `cycle`, `wants`, `orient`, `decide`, `act`, `assess`, `weights`, `in heading` or `fact by mark`, found `{w}`"),
                })
            }
        })
    }

    fn loop_block(&mut self, kw: &str) -> R<Vec<LoopItem>> {
        self.expect_sym("{")?;
        let mut v = Vec::new();
        self.skip_separators();
        while !self.eat_sym("}") {
            let line = self.line();
            let item = match kw {
                "observe" => {
                    if self.is("remember") || self.is("tally") || self.is("report") {
                        self.memory_decl()?
                    } else if self.is("record") && matches!(self.peek_at(1), Tok::Ident(_)) {
                        // `record kind, ... every think | every n thinks keep d [max n]`.
                        self.pos += 1;
                        let kinds = self.names()?;
                        self.expect("every")?;
                        let every = if self.eat("think") {
                            None
                        } else {
                            Some(self.expr()?)
                        };
                        self.expect("keep")?;
                        let keep = self.expr()?;
                        let max = self.opt("max")?;
                        LoopItem::Record {
                            kinds,
                            every,
                            keep,
                            max,
                            line,
                        }
                    } else {
                        let name = self.ident()?;
                        self.expect_sym("=")?;
                        LoopItem::Def(Def {
                            name,
                            params: Vec::new(),
                            e: self.expr_top()?,
                            line,
                        })
                    }
                }
                "orient" => {
                    self.expect("attend")?;
                    let name = self.ident()?;
                    self.expect_sym(":")?;
                    let side = self.ident()?;
                    if !matches!(side.as_str(), "self" | "opponent" | "any") {
                        return Err(ParseError {
                            line,
                            msg: format!(
                                "an attention's side is self, opponent or any, found `{side}`"
                            ),
                        });
                    }
                    let kind = self.ident()?;
                    if !matches!(kind.as_str(), "weak" | "strong") {
                        return Err(ParseError {
                            line,
                            msg: format!("an attention's kind is weak or strong, found `{kind}`"),
                        });
                    }
                    self.expect("at")?;
                    let at = self.expr()?;
                    let value = self.opt("value")?;
                    let urgency = self.opt("urgency")?;
                    self.expect("when")?;
                    LoopItem::Attend {
                        name,
                        side,
                        kind,
                        at,
                        value,
                        urgency,
                        when: self.expr()?,
                        line,
                    }
                }
                "decide" => {
                    if self.is("expect") {
                        LoopItem::Expect(self.expectation()?)
                    } else {
                        LoopItem::Plan(self.plan_entry()?)
                    }
                }
                "act" => LoopItem::Transition(self.action()?),
                _ => {
                    // Continue with its margin and trend, abort with what it frees, change to a plan or with a
                    // proposal; any of them with reports up.
                    if self.eat("continue") {
                        let (c, x) = self.continue_while()?;
                        LoopItem::Continue(c, x)
                    } else if self.eat("abort") {
                        let r = self.reason()?;
                        let mut x = Extra::default();
                        if self.eat("frees") {
                            x.frees = self.claims()?;
                        }
                        x.informs = self.informs()?;
                        LoopItem::Abort(r, x)
                    } else if self.eat("change") {
                        let r = self.reason()?;
                        if self.is("propose") {
                            let p = self.proposal()?;
                            let x = Extra {
                                informs: self.informs()?,
                                ..Default::default()
                            };
                            LoopItem::Propose(r, p, x)
                        } else {
                            self.expect("to")?;
                            let p = self.plan_entry()?;
                            let x = Extra {
                                informs: self.informs()?,
                                ..Default::default()
                            };
                            LoopItem::Change(r, p, x)
                        }
                    } else {
                        return self.err("assess holds `continue while`, `abort` or `change`");
                    }
                }
            };
            v.push(item);
            self.end_clause()?;
            self.skip_separators();
        }
        Ok(v)
    }

    /// `{ inform report(args) [if C] }`.
    fn informs(&mut self) -> R<Vec<Inform>> {
        let mut v = Vec::new();
        while self.is("inform") {
            let line = self.line();
            self.pos += 1;
            let report = self.ident()?;
            self.expect_sym("(")?;
            let args = self.args(")")?;
            let cond = self.opt("if")?;
            v.push(Inform {
                report,
                args,
                cond,
                line,
            });
        }
        Ok(v)
    }

    /// `propose { deficit m(...) >= e; option name: action | plan ... | escalate ... [cost e] [effect e] authority
    /// own|parent; ... }`. The deficit is the checker's to require (check 59).
    fn proposal(&mut self) -> R<Proposal> {
        let line = self.line();
        self.expect("propose")?;
        // `propose from T [max k] { ... }`.
        let from = if self.eat("from") {
            let t = self.ident()?;
            let max = self.opt("max")?;
            Some((t, max))
        } else {
            None
        };
        self.expect_sym("{")?;
        let mut p = Proposal {
            deficit: None,
            options: Vec::new(),
            from,
            line,
        };
        loop {
            self.skip_separators();
            if self.eat_sym("}") {
                return Ok(p);
            }
            let l = self.line();
            if self.eat("deficit") {
                if p.deficit.is_some() {
                    return Err(ParseError {
                        line: l,
                        msg: "a proposal has one deficit".into(),
                    });
                }
                p.deficit = Some(self.expr()?);
            } else if self.eat("option") {
                let name = self.ident()?;
                self.expect_sym(":")?;
                let body = if self.is("plan") {
                    OptionBody::Plan(self.plan_entry()?)
                } else if self.is("escalate") {
                    OptionBody::Escalate(self.escalate()?)
                } else {
                    OptionBody::Action(self.action()?)
                };
                let cost = self.opt("cost")?;
                let effect = self.opt("effect")?;
                self.expect("authority")?;
                let authority = self.ident()?;
                if authority != "own" && authority != "parent" {
                    return Err(ParseError {
                        line: l,
                        msg: format!(
                            "an option's authority is `own` or `parent`, found `{authority}`"
                        ),
                    });
                }
                p.options.push(ProposalOption {
                    name,
                    body,
                    cost,
                    effect,
                    authority,
                    line: l,
                });
            } else {
                return self.err("a proposal holds `deficit` and `option`s");
            }
            if !self.is_sym("}") {
                self.end_clause()?;
            }
        }
    }

    /// `escalate [to parent | root | name] ask assets e of kind | authority claim | decide { a, b }, ...`.
    fn escalate(&mut self) -> R<Escalate> {
        let line = self.line();
        self.expect("escalate")?;
        let to = if self.eat("to") {
            self.ident()?
        } else {
            "parent".into()
        };
        self.expect("ask")?;
        let asks = self.list(|p| {
            let l = p.line();
            Ok(if p.eat("assets") {
                let e = p.expr()?;
                p.expect("of")?;
                Ask::Assets(e, p.ident()?)
            } else if p.eat("authority") {
                let mut c = p.claims_one()?;
                c.line = l;
                Ask::Authority(c)
            } else if p.eat("decide") {
                p.expect_sym("{")?;
                let names = p.names()?;
                p.expect_sym("}")?;
                Ask::Decide(names)
            } else {
                return p.err("an escalation asks for `assets e of kind`, `authority claim` or `decide { ... }`");
            })
        })?;
        Ok(Escalate { to, asks, line })
    }

    /// One claim `name [(args)] [max e]`.
    fn claims_one(&mut self) -> R<Claim> {
        let line = self.line();
        let name = self.ident()?;
        let args = self.opt_args()?;
        let max = self.opt("max")?;
        Ok(Claim {
            name,
            args,
            max,
            line,
        })
    }

    fn reason(&mut self) -> R<Reason> {
        if self.eat("when") {
            return Ok(Reason::When(self.expr()?));
        }
        self.expect("on")?;
        Ok(Reason::On(self.names()?))
    }

    fn expectation(&mut self) -> R<Expect> {
        let line = self.line();
        self.expect("expect")?;
        let name = self.ident()?;
        self.expect_sym(":")?;
        let cond = self.expr()?;
        let within = if self.eat("within") {
            Some(self.expr()?)
        } else {
            self.expect("throughout")?;
            None
        };
        Ok(Expect {
            name,
            cond,
            within,
            line,
        })
    }

    fn plan_entry(&mut self) -> R<PlanEntry> {
        let line = self.line();
        self.expect("plan")?;
        let verb = self.ident()?;
        if !matches!(
            verb.as_str(),
            "engage"
                | "hold"
                | "withdraw"
                | "wait"
                | "move"
                | "watch"
                | "produce"
                | "expand"
                | "connect"
                | "exchange"
        ) {
            return Err(ParseError { line, msg: format!("`{verb}` is no act (engage, hold, withdraw, wait, move, watch, produce, expand, connect, exchange)") });
        }
        self.expect_sym("(")?;
        let args = self.args(")")?;
        let using = self.opt("using")?;
        let target = self.opt("target")?;
        self.expect("gain")?;
        let gain = self.expr()?;
        let spread = self.opt("spread")?;
        let mut expects = Vec::new();
        while self.is("expect") {
            expects.push(self.expectation()?);
        }
        let claims = if self.eat("claims") {
            self.claims()?
        } else {
            Vec::new()
        };
        let when = self.opt("when")?;
        Ok(PlanEntry {
            verb,
            args,
            using,
            target,
            gain,
            spread,
            expects,
            claims,
            when,
            line,
        })
    }

    /// `remember` / `tally` / `report`, kept as their name and the expressions they read.
    fn memory_decl(&mut self) -> R<LoopItem> {
        let line = self.line();
        let kw = self.ident()?;
        self.eat("believed");
        let name = self.ident()?;
        self.expect_sym("(")?;
        loop {
            self.ident()?;
            self.expect_sym(":")?;
            self.ident()?;
            if self.eat_sym(")") {
                break;
            }
            self.expect_sym(",")?;
        }
        let mut exprs = Vec::new();
        self.expect("from")?;
        loop {
            self.expect("on")?;
            if self.eat("rise") {
                self.expect_sym("(")?;
                exprs.push(self.expr()?);
                self.expect_sym(")")?;
                self.expect("sampled")?;
                exprs.push(self.expr()?);
            } else {
                self.eat("report");
                let ev = self.ident()?;
                self.expect_sym("(")?;
                let args = self.args(")")?;
                exprs.push(Expr::Call {
                    name: ev,
                    args,
                    line,
                });
                if self.eat("where") {
                    exprs.push(self.expr()?);
                }
            }
            if kw == "tally" {
                self.expect("add")?;
                exprs.push(self.expr()?);
                self.expect("to")?;
                exprs.push(self.expr()?);
            } else if self.eat("record") {
                self.expect_sym("(")?;
                for a in self.args(")")? {
                    exprs.push(a.e);
                }
            }
            if !self.eat_sym(",") {
                break;
            }
        }
        match kw.as_str() {
            "remember" => {
                self.expect("window")?;
                if !self.eat("contest") {
                    exprs.push(self.expr()?);
                }
                self.expect("capacity")?;
                exprs.push(self.expr()?);
                if self.eat("per") {
                    self.ident()?;
                }
            }
            "tally" => {
                self.expect("half_life")?;
                exprs.push(self.expr()?);
                if self.eat("floor") {
                    exprs.push(self.expr()?);
                }
                self.expect("capacity")?;
                exprs.push(self.expr()?);
            }
            _ => {
                self.expect("up")?;
                if self.eat("to") {
                    self.ident()?;
                }
            }
        }
        Ok(LoopItem::Memory {
            kw,
            name,
            exprs,
            line,
        })
    }

    // ------------------------------------------------------------------ binding declarations

    fn decl(&mut self) -> R<Decl> {
        let line = self.line();
        let w = self.ident()?;
        Ok(match w.as_str() {
            "default" => Decl::Default(self.default_decl(line)?),
            "kind" => self.kind_decl()?,
            "factor" => {
                let name = self.ident()?;
                self.expect_sym("(")?;
                let params = self.params()?;
                self.expect_sym("=")?;
                Decl::Factor {
                    name,
                    params,
                    e: self.expr()?,
                }
            }
            "relation" => {
                let name = self.ident()?;
                self.expect_sym("(")?;
                Decl::Relation {
                    name,
                    params: self.params()?,
                }
            }
            "time" => {
                if self.eat("turns") {
                    Decl::Time { steps: None }
                } else {
                    self.expect("steps")?;
                    let n = match &self.peek().tok {
                        Tok::Num(n) => n.clone(),
                        _ => return self.err("expected the step's length"),
                    };
                    self.pos += 1;
                    Decl::Time {
                        steps: Some((n, self.ident()?)),
                    }
                }
            }
            "information" => {
                let i = self.ident()?;
                if i != "perfect" && i != "hidden" {
                    return Err(ParseError {
                        line,
                        msg: "information is perfect or hidden".into(),
                    });
                }
                Decl::Information(i)
            }
            "param" => {
                // A key with `*` patterns (`toy.*_s`): its tokens joined up to `:` or the end.
                let mut key = String::new();
                while !self.clause_end() && !self.is_sym(":") {
                    match self.bump().tok {
                        Tok::Ident(s) | Tok::Num(s) => key.push_str(&s),
                        Tok::Sym(s) => key.push_str(s),
                        t => {
                            return Err(ParseError {
                                line,
                                msg: format!("a parameter key, found {t}"),
                            })
                        }
                    }
                }
                let shape = if self.eat_sym(":") {
                    Some(self.shape()?)
                } else {
                    None
                };
                Decl::Param { key, shape }
            }
            "event" | "command" => {
                // Events and commands: each name with an optional signature.
                let v = self.list(|p| {
                    let n = p.ident()?;
                    let sig = if p.eat_sym("(") {
                        Some(p.sig_args()?)
                    } else {
                        None
                    };
                    Ok((n, sig))
                })?;
                if w == "event" {
                    Decl::Events(v)
                } else {
                    Decl::Commands(v)
                }
            }
            "enum" if matches!(self.peek_at(1), Tok::Sym("{")) => {
                let name = self.ident()?;
                self.expect_sym("{")?;
                let values = self.list(Self::ident)?;
                self.expect_sym("}")?;
                Decl::Enum { name, values }
            }
            // (`basic` names the binding's basic set of reads, `live` those of it that read state changing within a
            // think; a text query reading only basic reads that are not live is cached for the whole think.)
            "role" | "claim" | "mobility" | "mode" | "layer" | "enum" | "graph" | "identity"
            | "level" | "basic" | "live" => Decl::Names {
                what: w.clone(),
                names: self.names()?,
            },
            "size" => self.size_decl(line)?,
            "mechanic" => self.mechanic_decl()?,
            "resource" => self.resource_decl(line)?,
            "trace" => {
                let name = self.ident()?;
                self.expect_sym("(")?;
                let mut fields = Vec::new();
                loop {
                    let f = self.ident()?;
                    self.expect_sym(":")?;
                    fields.push((f, self.kind_word()?));
                    if self.eat_sym(")") {
                        break;
                    }
                    self.expect_sym(",")?;
                }
                self.expect("in")?;
                let step = self.ident()?;
                if !matches!(
                    step.as_str(),
                    "observe" | "orient" | "decide" | "act" | "assess"
                ) {
                    return Err(ParseError { line, msg: format!("a trace's step is observe, orient, decide, act or assess, found `{step}`") });
                }
                Decl::Trace { name, fields, step }
            }
            "attribute" => Decl::Attribute(self.list(|p| {
                let n = p.ident()?;
                let u = if p.eat_sym(":") {
                    Some(p.unit_expr()?)
                } else {
                    None
                };
                Ok((n, u))
            })?),
            "removal" => Decl::Removal(self.names()?),
            // The unit and infrastructure classes (`taxonomy.rs`).
            "taxonomy" => {
                self.expect("domains")?;
                Decl::Taxonomy(self.names()?)
            }
            "classify" => self.classify_decl(line)?,
            "class" | "infra_class" => {
                let class = self.ident()?;
                self.expect("follows")?;
                let by = self.ident()?;
                Decl::Follows {
                    infra: w == "infra_class",
                    class,
                    by: (by != "none").then_some(by),
                }
            }
            "subset" => {
                // The core features the binding accepts.
                let what = self.ident()?;
                if !matches!(what.as_str(), "actions" | "reads" | "clauses") {
                    return Err(ParseError {
                        line,
                        msg: format!(
                            "a subset line lists actions, reads or clauses, found `{what}`"
                        ),
                    });
                }
                Decl::Subset {
                    what,
                    names: self.names()?,
                }
            }
            "movement" => {
                // `movement name by standing|command|text, ...`.
                Decl::Movement(self.list(|p| {
                    let n = p.ident()?;
                    p.expect("by")?;
                    let how = p.ident()?;
                    if !matches!(how.as_str(), "standing" | "command" | "text") {
                        return Err(ParseError { line, msg: format!("a movement pattern is realised by standing, by command or by text, found `{how}`") });
                    }
                    Ok((n, how))
                })?)
            }
            "queue" => self.queue_decl()?,
            "effector" => Decl::Effector(self.list(|p| {
                let n = p.ident()?;
                p.expect("of")?;
                Ok((n, p.fill()?))
            })?),
            "ability" => Decl::Ability(Box::new(self.ability()?)),
            "state" => Decl::State(Box::new(self.state()?)),
            "engagement" => Decl::Engagement(Box::new(self.engagement()?)),
            "unit" => self.unit_decl()?,
            "query" => {
                Decl::Query(self.list(|p| {
                    let name = p.ident()?;
                    let (args, ty) = if p.eat_sym("(") {
                        let a = p.sig_args()?;
                        p.expect_sym(":")?;
                        (Some(a), Some(p.qtype()?))
                    } else {
                        (None, None)
                    };
                    // A description string may follow a declaration.
                    p.title();
                    Ok(QSig { name, args, ty })
                })?)
            }
            "fact" => self.fact_decl()?,
            "contest" => Decl::Contest(self.ident()?),
            // Situation kinds, metrics and their support, evaluations.
            "situation" => Decl::Situation(Box::new(self.situation()?)),
            "metric" => self.metric()?,
            "evaluation" => Decl::Evaluation(Box::new(self.evaluation(line)?)),
            // Band sets, response tables, ranking policies.
            "bands" => Decl::Bands(Box::new(self.bandset(line)?)),
            "responses" => Decl::Responses(Box::new(self.responses(line)?)),
            "policy" => Decl::Policy(Box::new(self.policy(line)?)),
            "memory" | "report" | "proposal" => {
                self.expect("max")?;
                Decl::Number {
                    what: format!("{w} max"),
                    e: self.expr()?,
                }
            }
            "precision" => Decl::Number {
                what: w.clone(),
                e: self.expr()?,
            },
            // The assessment's limits: the cap of ratios, and the assess budget per loop and think.
            "ratio" => {
                self.expect("cap")?;
                Decl::Number {
                    what: "ratio cap".into(),
                    e: self.expr()?,
                }
            }
            "assess" => {
                self.expect("budget")?;
                Decl::Number {
                    what: "assess budget".into(),
                    e: self.expr()?,
                }
            }
            _ => {
                return Err(ParseError {
                    line,
                    msg: format!("`{w}` is no declaration of a binding"),
                })
            }
        })
    }

    /// `kind NAME: FUNDAMENTAL [{attributes}]`.
    fn kind_decl(&mut self) -> R<Decl> {
        let name = self.ident()?;
        self.expect_sym(":")?;
        let fundamental = self.ident()?;
        let attrs = if self.is_sym("{") {
            self.named_block()?
        } else {
            Vec::new()
        };
        Ok(Decl::Kind {
            name,
            fundamental,
            attrs,
        })
    }

    /// `size CLASS n: names`.
    fn size_decl(&mut self, line: u32) -> R<Decl> {
        let class = self.ident()?;
        let n = match &self.peek().tok {
            Tok::Num(n) => n.parse::<u64>().map_err(|_| ParseError {
                line,
                msg: "`size CLASS n: names`: n a whole number".into(),
            })?,
            _ => return self.err("`size CLASS n: names`: n a whole number"),
        };
        self.pos += 1;
        self.expect_sym(":")?;
        Ok(Decl::Size {
            class,
            n,
            names: self.names()?,
        })
    }

    /// `mechanic NAME ["title"] [reads ...] [affects ...]`.
    fn mechanic_decl(&mut self) -> R<Decl> {
        let name = self.qualname()?;
        let title = self.title();
        let reads = if self.eat("reads") {
            self.list(|p| Ok(p.path_parts()?.join(".")))?
        } else {
            Vec::new()
        };
        let affects = if self.eat("affects") {
            self.names()?
        } else {
            Vec::new()
        };
        Ok(Decl::Mechanic {
            name,
            title,
            reads,
            affects,
        })
    }

    /// `resource name: kind stock q [worth e] ["meaning"], ...`: a spendable resource, its kind, the query of its
    /// stock, its relative worth.
    fn resource_decl(&mut self, line: u32) -> R<Decl> {
        Ok(Decl::Resources(self.list(|p| {
                    let name = p.ident()?;
                    p.expect_sym(":")?;
                    let kind = match p.ident()?.as_str() {
                        "renewable" => ResourceKind::Renewable,
                        "depletable" => ResourceKind::Depletable,
                        "finite" => ResourceKind::Finite,
                        k => return Err(ParseError { line, msg: format!("a resource is renewable (it has an income), depletable (a finite source worked over time) or finite (no income; spent for good), found `{k}`") }),
                    };
                    p.expect("stock")?;
                    let stock = p.ident()?;
                    let worth = p.opt("worth")?;
                    p.title();
                    Ok(ResourceDecl {
                        name,
                        kind,
                        stock,
                        worth,
                    })
                })?)
)
    }

    /// `classify kinds: unit|infrastructure DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...]`.
    fn classify_decl(&mut self, line: u32) -> R<Decl> {
        let kinds = self.list(Self::ident)?;
        self.expect_sym(":")?;
        let infra = match self.ident()?.as_str() {
                    "unit" => false,
                    "infrastructure" => true,
                    k => return Err(ParseError { line, msg: format!("`classify kinds: unit|infrastructure DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...]`: a type is a unit (it moves) or infrastructure (it stands still), found `{k}`") }),
                };
        let domain = self.ident()?;
        let mut classes = vec![self.ident()?];
        let visibility = if super::taxonomy::VISIBILITY.contains(&classes[0].as_str()) {
            let v = classes.pop();
            classes.push(self.ident()?);
            v
        } else {
            None
        };
        while self.eat_sym(",") {
            classes.push(self.ident()?);
        }
        let attrs = if self.eat("with") {
            self.list(|p| {
                let mut a = p.ident()?;
                if p.eat_sym("(") {
                    a = format!("{a}({})", p.ident()?);
                    p.expect_sym(")")?;
                }
                Ok(a)
            })?
        } else {
            Vec::new()
        };
        Ok(Decl::Classify(Box::new(ClassifyDecl {
            kinds,
            infra,
            domain,
            visibility,
            classes,
            attrs,
        })))
    }

    /// `queue name of holder: item len L feed F [replaces claim]`.
    fn queue_decl(&mut self) -> R<Decl> {
        let name = self.ident()?;
        self.expect("of")?;
        let holder = self.ident()?;
        self.expect_sym(":")?;
        let item = self.ident()?;
        self.expect("len")?;
        let len = self.expr()?;
        self.expect("feed")?;
        let feed = self.expr()?;
        let replaces = if self.eat("replaces") {
            Some(self.ident()?)
        } else {
            None
        };
        Ok(Decl::Queue(QueueDecl {
            name,
            holder,
            item,
            len,
            feed,
            replaces,
        }))
    }

    /// `unit NAME [: DIMENSION] [= n UNIT], ...`.
    fn unit_decl(&mut self) -> R<Decl> {
        Ok(Decl::Unit(self.list(|p| {
            let name = if p.eat_sym("%") {
                "%".to_string()
            } else {
                p.ident()?
            };
            let dimension = if p.eat_sym(":") {
                Some(p.ident()?)
            } else {
                None
            };
            let factor = if p.eat_sym("=") {
                let n = match &p.peek().tok {
                    Tok::Num(n) => n.clone(),
                    _ => return p.err("expected a factor"),
                };
                p.pos += 1;
                Some((n, p.unit_expr()?))
            } else {
                None
            };
            Ok(UnitDecl {
                name,
                dimension,
                factor,
            })
        })?))
    }

    /// `fact [believed] NAME [(args)] [: TYPE] [fades half_life H]`.
    fn fact_decl(&mut self) -> R<Decl> {
        let believed = self.eat("believed");
        let name = self.ident()?;
        let args = if self.eat_sym("(") {
            self.list_to(")", |p| {
                let a = p.ident()?;
                Ok(if p.eat_sym(":") {
                    (Some(a), p.ident()?)
                } else {
                    (None, a)
                })
            })?
        } else {
            Vec::new()
        };
        let ty = if self.eat_sym(":") {
            Some(self.ident()?)
        } else {
            None
        };
        let fades = if self.eat("fades") {
            self.expect("half_life")?;
            Some(self.expr()?)
        } else {
            None
        };
        Ok(Decl::Fact {
            believed,
            name,
            args,
            ty,
            fades,
        })
    }

    /// An optional description string.
    fn title(&mut self) -> Option<String> {
        if let Tok::Str(s) = &self.peek().tok {
            let s = s.clone();
            self.pos += 1;
            Some(s)
        } else {
            None
        }
    }

    /// A body's clauses `{ kw ...; ... }` (braces, or the layout's block): calls `one` per clause with its
    /// keyword and line.
    fn body(&mut self, what: &str, mut one: impl FnMut(&mut Self, &str, u32) -> R<()>) -> R<()> {
        self.expect_sym("{")?;
        self.skip_separators();
        while !self.eat_sym("}") {
            if self.peek().tok == Tok::Eof {
                return self.err(format!("expected `}}` (the {what}'s end)"));
            }
            let line = self.line();
            let kw = self.ident()?;
            one(self, &kw, line)?;
            self.end_clause()?;
            self.skip_separators();
        }
        Ok(())
    }

    /// `situation name [in parent] { sides n, ...; anchor k; members e; places e; window back d ahead d; found by
    /// q(...); siblings partition|overlap; depth max e; }`.
    fn situation(&mut self) -> R<SituationDecl> {
        let mut s = SituationDecl {
            name: self.ident()?,
            ..Default::default()
        };
        if self.eat("in") {
            s.parent = Some(self.ident()?);
        }
        self.title();
        self.body("situation", |p, kw, line| {
            s.lines.push((kw.to_string(), line));
            match kw {
                "sides" => s.sides = p.names()?,
                "anchor" => s.anchor = Some(p.ident()?),
                "members" => s.members = Some(p.expr()?),
                "places" => s.places = Some(p.expr()?),
                "window" => {
                    p.expect("back")?;
                    let back = p.expr()?;
                    p.expect("ahead")?;
                    s.window = Some((back, p.expr()?));
                }
                "found" => {
                    p.expect("by")?;
                    s.found_by = Some(p.expr()?);
                }
                "siblings" => {
                    let w = p.ident()?;
                    if w != "partition" && w != "overlap" {
                        return Err(ParseError { line, msg: format!("siblings are a partition or overlap, found `{w}`") });
                    }
                    s.siblings = Some(w);
                }
                "depth" => {
                    p.expect("max")?;
                    s.depth_max = Some(p.expr()?);
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of a situation (sides, anchor, members, places, window, found by, siblings, depth max)") }),
            }
            Ok(())
        })?;
        Ok(s)
    }

    /// A standard type: value, ratio, share, time, rate(unit), distance, count, score.
    fn std_type(&mut self) -> R<StdType> {
        let line = self.line();
        let w = self.ident()?;
        Ok(match w.as_str() {
            "value" => StdType::Value,
            "ratio" => StdType::Ratio,
            "share" => StdType::Share,
            "time" => StdType::Time,
            "rate" => {
                self.expect_sym("(")?;
                let u = self.unit_expr()?;
                self.expect_sym(")")?;
                StdType::Rate(u)
            }
            "distance" => StdType::Distance,
            "count" => StdType::Count,
            "score" => StdType::Score,
            _ => return Err(ParseError { line, msg: format!("`{w}` is no standard type (value, ratio, share, time, rate(unit), distance, count, score)") }),
        })
    }

    /// A roll-up: sum, min, max, ratio_of_sums, recompute, weighted by e, none.
    fn aggregation(&mut self) -> R<Aggregation> {
        let line = self.line();
        let w = self.ident()?;
        Ok(match w.as_str() {
            "sum" => Aggregation::Sum,
            "min" => Aggregation::Min,
            "max" => Aggregation::Max,
            "ratio_of_sums" => Aggregation::RatioOfSums,
            "recompute" => Aggregation::Recompute,
            "weighted" => {
                self.expect("by")?;
                Aggregation::Weighted(self.expr()?)
            }
            "none" => Aggregation::None,
            _ => return Err(ParseError { line, msg: format!("`{w}` is no roll-up (sum, min, max, ratio_of_sums, recompute, weighted by e, none)") }),
        })
    }

    /// `metric name(p: k, ...): type roll agg [needs n, ...] [= formula]` (a declaration) or
    /// `metric name [(args)] by native q | by reference [using need: q, ...] | by roll agg [confidence min|weighted]`
    /// (the binding's support). A declaration's parameters are typed (`name: kind`), a support line's are not.
    fn metric(&mut self) -> R<Decl> {
        let line = self.line();
        let name = self.ident()?;
        let typed = self.is_sym("(")
            && matches!(self.peek_at(1), Tok::Ident(_))
            && self.peek_at(2) == &Tok::Sym(":");
        if typed {
            self.pos += 1;
            let params = self.typed_params()?;
            self.expect_sym(":")?;
            let ty = self.std_type()?;
            self.expect("roll")?;
            let roll = self.aggregation()?;
            let needs = if self.eat("needs") {
                self.names()?
            } else {
                Vec::new()
            };
            let formula = if self.eat_sym("=") {
                Some(self.expr_top()?)
            } else {
                None
            };
            return Ok(Decl::Metric(Box::new(MetricDecl {
                name,
                params,
                ty,
                roll,
                needs,
                formula,
            })));
        }
        let args = if self.eat_sym("(") {
            Some(self.args(")")?.into_iter().map(|a| a.e).collect())
        } else {
            None
        };
        if !self.eat("by") {
            return Err(ParseError { line, msg: "a metric line is `metric m(p: kind, ...): type roll agg` (a declaration) or `metric m [(args)] by native q | by reference | by roll agg` (its support)".into() });
        }
        let by = if self.eat("native") {
            Support::Native(self.ident()?)
        } else if self.eat("reference") {
            let using = if self.eat("using") {
                self.list(|p| {
                    let need = p.ident()?;
                    p.expect_sym(":")?;
                    Ok((need, p.ident()?))
                })?
            } else {
                Vec::new()
            };
            Support::Reference(using)
        } else if self.eat("roll") {
            Support::Roll(self.aggregation()?)
        } else {
            return self
                .err("a metric is supported `by native q`, `by reference` or `by roll agg`");
        };
        let confidence = if self.eat("confidence") {
            let w = self.ident()?;
            if w != "min" && w != "weighted" {
                return Err(ParseError {
                    line,
                    msg: format!("a metric's confidence is `min` or `weighted`, found `{w}`"),
                });
            }
            Some(w)
        } else {
            None
        };
        Ok(Decl::MetricSupport(Box::new(MetricSupport {
            name,
            args,
            by,
            confidence,
        })))
    }

    /// `evaluation name for kind { term n: e norm stakes|parent|log|margin against e|as_is [by curve] weight w; ...;
    /// [taper by e to name;] }`.
    fn evaluation(&mut self, line: u32) -> R<EvaluationDecl> {
        let name = self.ident()?;
        self.expect("for")?;
        let kind = self.ident()?;
        let mut ev = EvaluationDecl {
            name,
            kind,
            terms: Vec::new(),
            taper: None,
            line,
        };
        self.body("evaluation", |p, kw, line| {
            match kw {
                "term" => {
                    let name = p.ident()?;
                    p.expect_sym(":")?;
                    let e = p.expr()?;
                    p.expect("norm")?;
                    let norm = p.ident()?;
                    if !matches!(norm.as_str(), "stakes" | "parent" | "log" | "margin" | "as_is") {
                        return Err(ParseError { line, msg: format!("a term's norm is stakes, parent, log, margin against e or as_is, found `{norm}`") });
                    }
                    let against = if norm == "margin" {
                        p.expect("against")?;
                        Some(p.expr()?)
                    } else {
                        None
                    };
                    let curve = if p.eat("by") { Some(p.path_parts()?.join(".")) } else { None };
                    p.expect("weight")?;
                    ev.terms.push(EvalTerm { name, e, norm, against, curve, weight: p.expr()?, line });
                }
                "taper" => {
                    p.expect("by")?;
                    let e = p.expr()?;
                    p.expect("to")?;
                    ev.taper = Some((e, p.path_parts()?.join(".")));
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of an evaluation (term, taper)") }),
            }
            Ok(())
        })?;
        Ok(ev)
    }

    /// `bands B of read : type { cuts b0 | c1 | b1 ...; | band n: below x | at_least x | from x to y; ... [overlap
    /// first | narrowest;] [hysteresis h;] [hold d;] [need at least T [confidence c];] }` or `bands B of read : exact`.
    fn bandset(&mut self, line: u32) -> R<BandSetDecl> {
        let name = self.ident()?;
        self.expect("of")?;
        let of = self.expr()?;
        self.expect_sym(":")?;
        let mut b = BandSetDecl {
            name,
            of,
            ty: None,
            shape: BandShape::Exact,
            hysteresis: None,
            hold: None,
            need: None,
            line,
            lines: Vec::new(),
        };
        if self.eat("exact") {
            return Ok(b);
        }
        b.ty = Some(self.std_type()?);
        let mut cuts: Option<(Vec<String>, Vec<Expr>)> = None;
        let mut ranges: Vec<BandRange> = Vec::new();
        let mut overlap: Option<String> = None;
        self.body("band set", |p, kw, line| {
            if b.lines.iter().any(|l| l.0 == kw) && kw != "band" {
                return Err(ParseError { line, msg: format!("`{kw}` written twice in a band set") });
            }
            b.lines.push((kw.to_string(), line));
            match kw {
                "cuts" => {
                    let mut names = vec![p.ident()?];
                    let mut cs = Vec::new();
                    while p.eat_sym("|") {
                        cs.push(p.expr()?);
                        p.expect_sym("|")?;
                        names.push(p.ident()?);
                    }
                    cuts = Some((names, cs));
                }
                "band" => {
                    let n = p.ident()?;
                    p.expect_sym(":")?;
                    let (lo, hi) = if p.eat("below") {
                        (None, Some(p.expr()?))
                    } else if p.eat("at_least") {
                        (Some(p.expr()?), None)
                    } else {
                        p.expect("from")?;
                        let lo = p.expr()?;
                        p.expect("to")?;
                        (Some(lo), Some(p.expr()?))
                    };
                    ranges.push(BandRange { name: n, lo, hi, line });
                }
                "overlap" => {
                    let w = p.ident()?;
                    if w != "first" && w != "narrowest" {
                        return Err(ParseError { line, msg: format!("overlapping bands are settled `overlap first` or `overlap narrowest`, found `{w}`") });
                    }
                    overlap = Some(w);
                }
                "hysteresis" => b.hysteresis = Some(p.expr()?),
                "hold" => b.hold = Some(p.expr()?),
                "need" => {
                    p.expect("at")?;
                    p.expect("least")?;
                    let w = p.ident()?;
                    let Some(t) = tier_of(&w) else {
                        return Err(ParseError { line, msg: format!("`need at least T`: T is seen, remembered or believed, found `{w}`") });
                    };
                    let c = if p.eat("confidence") { Some(p.expr()?) } else { None };
                    b.need = Some((t, c));
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of a band set (cuts, band, overlap, hysteresis, hold, need)") }),
            }
            Ok(())
        })?;
        b.shape = match (cuts, ranges.is_empty()) {
            (Some((names, cuts)), true) => {
                if overlap.is_some() {
                    return Err(ParseError {
                        line,
                        msg: "`overlap` settles overlapping ranges: cuts never overlap".into(),
                    });
                }
                BandShape::Cuts { names, cuts }
            }
            (None, false) => BandShape::Ranges { ranges, overlap },
            (Some(_), false) => {
                return Err(ParseError {
                    line,
                    msg: "a band set is written by `cuts` or by `band` ranges, not both".into(),
                })
            }
            (None, true) => {
                return Err(ParseError {
                    line,
                    msg: "a band set needs its `cuts` or its `band` ranges".into(),
                })
            }
        };
        Ok(b)
    }

    /// `responses T for KIND ["..."] { key k: B; ...; row ...; otherwise R; complete; rank by default | P; }`.
    fn responses(&mut self, line: u32) -> R<ResponsesDecl> {
        let name = self.ident()?;
        self.expect("for")?;
        let kind = self.ident()?;
        let title = self.title();
        let mut t = ResponsesDecl {
            name,
            kind,
            title,
            keys: Vec::new(),
            rows: Vec::new(),
            otherwise: None,
            complete: false,
            rank: None,
            line,
        };
        let mut ranked = false;
        self.body("response table", |p, kw, line| {
            match kw {
                "key" => {
                    let k = p.ident()?;
                    p.expect_sym(":")?;
                    t.keys.push((k, p.ident()?, line));
                }
                "row" => t.rows.push(p.row(line)?),
                "otherwise" => {
                    if t.otherwise.is_some() {
                        return Err(ParseError { line, msg: "a response table has one `otherwise`".into() });
                    }
                    t.otherwise = Some((p.response()?, line));
                }
                "complete" => t.complete = true,
                "rank" => {
                    if ranked {
                        return Err(ParseError { line, msg: "`rank by` written twice".into() });
                    }
                    ranked = true;
                    p.expect("by")?;
                    t.rank = if p.eat("default") { None } else { Some(p.path_parts()?) };
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of a response table (key, row, otherwise, complete, rank by)") }),
            }
            Ok(())
        })?;
        Ok(t)
    }

    /// `row name ["..."] when k is b, k in {a, b}, ... respond R [if C] [cost e] {effect m becomes E [within d]}
    /// authority own|parent`.
    fn row(&mut self, line: u32) -> R<RowDecl> {
        let name = self.ident()?;
        let title = self.title();
        self.expect("when")?;
        let when = self.list(Self::keymatch)?;
        self.expect("respond")?;
        let respond = self.response()?;
        let cond = self.opt("if")?;
        let cost = self.opt("cost")?;
        let mut effects = Vec::new();
        while self.is("effect") {
            let l = self.line();
            self.pos += 1;
            let metric = self.expr()?;
            self.expect("becomes")?;
            let becomes = self.expr()?;
            let within = self.opt("within")?;
            effects.push(RowEffect {
                metric,
                becomes,
                within,
                line: l,
            });
        }
        self.expect("authority")?;
        let authority = self.ident()?;
        if authority != "own" && authority != "parent" {
            return Err(ParseError {
                line,
                msg: format!("a row's authority is `own` or `parent`, found `{authority}`"),
            });
        }
        Ok(RowDecl {
            name,
            title,
            when,
            respond,
            cond,
            cost,
            effects,
            authority,
            line,
        })
    }

    /// One key of a row: `k is b`, `k is any`, `k is unknown`, `k in {a, b}`.
    fn keymatch(&mut self) -> R<(String, KeyMatch)> {
        let k = self.ident()?;
        if self.eat("in") {
            self.expect_sym("{")?;
            let names = self.names()?;
            self.expect_sym("}")?;
            return Ok((k, KeyMatch::In(names)));
        }
        if !self.eat("is") {
            return self.err(format!(
                "a row's key is `{k} is b`, `{k} is any`, `{k} is unknown` or `{k} in {{a, b}}`"
            ));
        }
        Ok((
            k,
            if self.eat("any") {
                KeyMatch::Any
            } else if self.eat("unknown") {
                KeyMatch::Unknown
            } else {
                KeyMatch::Is(self.ident()?)
            },
        ))
    }

    /// A row's response: an action, `goal G(args)`, `plan ...` or `escalate ...`.
    fn response(&mut self) -> R<Response> {
        let line = self.line();
        if self.is("goal")
            && matches!(self.peek_at(1), Tok::Ident(_))
            && *self.peek_at(2) == Tok::Sym("(")
        {
            self.pos += 1;
            let name = self.ident()?;
            self.pos += 1;
            return Ok(Response::Goal {
                name,
                args: self.args(")")?,
                line,
            });
        }
        if self.is("plan") {
            return Ok(Response::Plan(self.plan_entry()?));
        }
        if self.is("escalate") {
            return Ok(Response::Escalate(self.escalate()?));
        }
        Ok(Response::Action(self.action()?))
    }

    /// `policy P ["..."] { consider n: input by curve; ... [weight w;] [inertia k;] [edge e;] [at most k at once;] }`.
    fn policy(&mut self, line: u32) -> R<PolicyDecl> {
        let name = self.ident()?;
        let title = self.title();
        let mut p = PolicyDecl {
            name,
            title,
            considers: Vec::new(),
            weight: None,
            inertia: None,
            edge: None,
            at_most: None,
            line,
        };
        self.body("policy", |q, kw, line| {
            let twice = |set: bool| if set { Err(ParseError { line, msg: format!("`{kw}` written twice in a policy") }) } else { Ok(()) };
            match kw {
                "consider" => {
                    let n = q.ident()?;
                    q.expect_sym(":")?;
                    let input = q.ident()?;
                    q.expect("by")?;
                    p.considers.push((n, input, q.path_parts()?, line));
                }
                "weight" => {
                    twice(p.weight.is_some())?;
                    p.weight = Some(q.expr()?);
                }
                "inertia" => {
                    twice(p.inertia.is_some())?;
                    p.inertia = Some(q.expr()?);
                }
                "edge" => {
                    twice(p.edge.is_some())?;
                    p.edge = Some(q.expr()?);
                }
                "at" => {
                    twice(p.at_most.is_some())?;
                    q.expect("most")?;
                    p.at_most = Some(q.expr()?);
                    q.expect("at")?;
                    q.expect("once")?;
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of a policy (consider, weight, inertia, edge, at most ... at once)") }),
            }
            Ok(())
        })?;
        Ok(p)
    }

    fn side(&mut self) -> R<String> {
        let s = self.ident()?;
        if !matches!(s.as_str(), "own" | "ally" | "opponent" | "any") {
            return Err(ParseError {
                line: self.line(),
                msg: format!("a side is own, ally, opponent or any, found `{s}`"),
            });
        }
        Ok(s)
    }

    /// `self`, `target` or `each in area` (`who`).
    fn who(&mut self) -> R<String> {
        if self.eat("each") {
            self.expect("in")?;
            self.expect("area")?;
            return Ok("each in area".into());
        }
        let w = self.ident()?;
        if w != "self" && w != "target" {
            return Err(ParseError {
                line: self.line(),
                msg: format!("an effect acts on self, target or each in area, found `{w}`"),
            });
        }
        Ok(w)
    }

    /// An effect primitive.
    fn prim(&mut self) -> R<Prim> {
        let w = self.ident()?;
        Ok(match w.as_str() {
            "change" => {
                let attr = self.ident()?;
                self.expect_sym("(")?;
                let who = self.who()?;
                self.expect_sym(")")?;
                self.expect("by")?;
                let by = self.expr()?;
                let every = self.opt("every")?;
                Prim::Change { attr, who, by, every }
            }
            "set" => {
                let attr = self.ident()?;
                self.expect_sym("(")?;
                let who = self.who()?;
                self.expect_sym(")")?;
                self.expect("to")?;
                Prim::Set { attr, who, to: self.expr()? }
            }
            "impose" => {
                let state = self.ident()?;
                self.expect("on")?;
                let who = self.who()?;
                let dur = self.opt("for")?;
                let stacks = self.opt("stacks")?;
                Prim::Impose { state, who, dur, stacks }
            }
            "end" => {
                let removal = self.eat("removal");
                let state = self.ident()?;
                self.expect("on")?;
                Prim::End { state, removal, who: self.who()? }
            }
            "make" => {
                let kind = self.ident()?;
                self.expect("at")?;
                let at = self.expr()?;
                let to = self.opt("to")?;
                Prim::Make { kind, at, to }
            }
            "take" => {
                self.expect("control")?;
                self.expect("of")?;
                Prim::TakeControl { who: self.who()? }
            }
            "add" => {
                self.expect("charge")?;
                let ability = self.ident()?;
                self.expect("on")?;
                Prim::AddCharge { ability, who: self.who()? }
            }
            _ => return Err(ParseError { line: self.line(), msg: format!("`{w}` is no effect primitive (change, set, impose, end, make, take control of, add charge)") }),
        })
    }

    /// `ability name "..." { clauses }`.
    fn ability(&mut self) -> R<AbilityDecl> {
        let name = self.ident()?;
        let title = self.title();
        let mut a = AbilityDecl {
            name,
            title,
            of: Vec::new(),
            activation: None,
            by: None,
            target: None,
            reach: None,
            costs: Vec::new(),
            charges: None,
            cooldown: None,
            setup: None,
            sustain: None,
            interrupt: Vec::new(),
            requires: None,
            effects: Vec::new(),
            breaks: Vec::new(),
            shows: None,
            lines: Vec::new(),
        };
        self.body("ability", |p, kw, line| {
            a.lines.push((kw.to_string(), line));
            match kw {
                "of" => a.of = p.fill()?,
                "activation" => {
                    let w = p.ident()?;
                    a.activation = Some(match w.as_str() {
                        "passive" => Activation::Passive,
                        "toggled" => Activation::Toggled,
                        "activated" => Activation::Activated,
                        "auto" => {
                            let when = if p.eat("when") { Some(p.expr()?) } else { None };
                            Activation::Auto { when, switchable: p.eat("switchable") }
                        }
                        _ => return Err(ParseError { line, msg: format!("an activation is passive, auto, toggled or activated, found `{w}`") }),
                    });
                }
                "by" => a.by = Some(p.ident()?),
                "target" => {
                    let w = p.ident()?;
                    a.target = Some(match w.as_str() {
                        "self" => AbTarget::Own,
                        "location" => AbTarget::Location,
                        "unit" => AbTarget::Unit(if p.eat("of") { Some(p.side()?) } else { None }),
                        "area" => {
                            p.expect_sym("(")?;
                            let radius = p.expr()?;
                            p.expect_sym(")")?;
                            let side = if p.eat("of") { Some(p.side()?) } else { None };
                            let around_self = p.eat("around") && {
                                p.expect("self")?;
                                true
                            };
                            AbTarget::Area { radius, side, around_self }
                        }
                        _ => return Err(ParseError { line, msg: format!("a target is self, unit, location or area(r), found `{w}`") }),
                    });
                }
                "reach" => {
                    let min = if p.eat("min") { Some(p.expr()?) } else { None };
                    p.expect("max")?;
                    a.reach = Some((min, p.expr()?));
                }
                "cost" => {
                    let r = p.ident()?;
                    p.expect_sym(":")?;
                    a.costs.push((r, p.expr()?));
                }
                "charges" => {
                    let n = p.expr()?;
                    let re = if p.eat("recharge") { Some(if p.eat("by") { Err(p.ident()?) } else { Ok(p.expr()?) }) } else { None };
                    a.charges = Some((n, re));
                }
                "cooldown" => {
                    let d = p.expr()?;
                    let shared = if p.eat("shared") {
                        if p.eat("per") {
                            Some(p.ident()?)
                        } else {
                            p.expect("with")?;
                            Some(format!("with {}", p.names()?.join(", ")))
                        }
                    } else {
                        None
                    };
                    a.cooldown = Some((d, shared));
                }
                "setup" => a.setup = Some(p.expr()?),
                "sustain" => a.sustain = Some(p.expr()?),
                "interrupt" => {
                    p.expect("by")?;
                    loop {
                        let w = p.ident()?;
                        a.interrupt.push(if w == "state" { format!("state {}", p.ident()?) } else { w });
                        if !p.eat_sym(",") {
                            break;
                        }
                    }
                }
                "requires" => a.requires = Some(p.expr()?),
                "effect" => {
                    a.effects.push(p.prim()?);
                    while p.is_sym(";") && matches!(p.peek_at(1), Tok::Ident(w) if matches!(w.as_str(), "change" | "set" | "impose" | "end" | "make" | "take" | "add")) {
                        p.pos += 1;
                        a.effects.push(p.prim()?);
                    }
                }
                "breaks" => a.breaks = p.names()?,
                "shows" => {
                    a.shows = Some(if p.eat("in") {
                        p.expect("sight")?;
                        "in sight".into()
                    } else {
                        let w = p.ident()?;
                        if w != "always" && w != "never" {
                            return Err(ParseError { line, msg: format!("shows is always, in sight or never, found `{w}`") });
                        }
                        w
                    });
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of an ability (of, activation, by, target, reach, cost, charges, cooldown, setup, sustain, interrupt, requires, effect, breaks, shows)") }),
            }
            Ok(())
        })?;
        Ok(a)
    }

    /// `state name "..." { clauses }`.
    fn state(&mut self) -> R<StateDecl> {
        let name = self.ident()?;
        let title = self.title();
        let mut s = StateDecl {
            name,
            title,
            flags: Vec::new(),
            lasts: None,
            ends_on: Vec::new(),
            stacking: None,
            removal: None,
            suppresses: Vec::new(),
            modifies: Vec::new(),
            effect: None,
            lines: Vec::new(),
        };
        self.body("state", |p, kw, line| {
            s.lines.push((kw.to_string(), line));
            match kw {
                "positive" | "negative" | "shown" | "hidden" => s.flags.push(kw.to_string()),
                "lasts" => {
                    s.lasts = Some(if p.eat("while") {
                        Lasts::While(p.expr()?)
                    } else if p.eat("aura") {
                        Lasts::Aura
                    } else if p.eat("until") {
                        p.expect("ended")?;
                        Lasts::UntilEnded
                    } else {
                        Lasts::For(p.expr()?)
                    });
                }
                "ends" => {
                    p.expect("on")?;
                    s.ends_on = p.names()?;
                }
                "stacking" => {
                    let w = p.ident()?;
                    s.stacking = Some(match w.as_str() {
                        "none" | "refresh" => (w, None),
                        "add" | "separate" => {
                            if !p.eat("max") {
                                return Err(ParseError { line, msg: format!("check 44: `stacking {w}` needs `max e`") });
                            }
                            (w, Some(p.expr()?))
                        }
                        _ => return Err(ParseError { line, msg: format!("stacking is none, refresh, add max e or separate max e, found `{w}`") }),
                    });
                }
                "removal" => s.removal = Some(p.ident()?),
                "suppresses" => s.suppresses = p.names()?,
                "modifies" => {
                    let a = p.ident()?;
                    let op = match p.bump().tok {
                        Tok::Sym(o @ ("*" | "+" | "=")) => o.to_string(),
                        t => return Err(ParseError { line, msg: format!("`modifies {a}` takes `*`, `+` or `=`, found {t}") }),
                    };
                    let e = p.add_expr()?;
                    let cap = if p.eat("cap") { Some(p.expr()?) } else { None };
                    s.modifies.push((a, op, e, cap));
                }
                "effect" => s.effect = Some(p.prim()?),
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of a state (positive, negative, shown, hidden, lasts, ends on, stacking, removal, suppresses, modifies, effect)") }),
            }
            Ok(())
        })?;
        Ok(s)
    }

    /// `engagement name "..." { clauses }`.
    fn engagement(&mut self) -> R<EngagementDecl> {
        let name = self.ident()?;
        let title = self.title();
        let mut g = EngagementDecl {
            name,
            title,
            of: Vec::new(),
            first: None,
            prefer: None,
            keep: None,
            skip: None,
            lock: None,
            pursue: None,
            between: None,
            lines: Vec::new(),
        };
        self.body("engagement", |p, kw, line| {
            g.lines.push((kw.to_string(), line));
            match kw {
                "of" => g.of = p.fill()?,
                "first" => g.first = Some(p.expr()?),
                "prefer" => g.prefer = Some(p.expr()?),
                "keep" => {
                    g.keep = Some(if p.eat("none") {
                        "none".into()
                    } else {
                        p.expect("until")?;
                        if p.eat("invalid") {
                            "until invalid".into()
                        } else {
                            p.expect("first")?;
                            p.expect("improves")?;
                            "until first improves".into()
                        }
                    });
                }
                "skip" => g.skip = Some(p.expr()?),
                "lock" => g.lock = Some(p.expr()?),
                "pursue" => {
                    g.pursue = Some(if p.eat("none") {
                        "none".into()
                    } else {
                        p.expect("to")?;
                        p.expect("reach")?;
                        "to reach".into()
                    });
                }
                "between" => {
                    let w = p.ident()?;
                    if w != "hold" && w != "open" {
                        return Err(ParseError { line, msg: format!("between is hold or open, found `{w}`") });
                    }
                    g.between = Some(w);
                }
                _ => return Err(ParseError { line, msg: format!("`{kw}` is no clause of an engagement (of, first, prefer, keep, skip, lock, pursue, between)") }),
            }
            Ok(())
        })?;
        Ok(g)
    }

    fn shape(&mut self) -> R<Shape> {
        let w = self.ident()?;
        Ok(match w.as_str() {
            "enum" => Shape::Enum(self.ident()?),
            "number" => Shape::Number(if self.clause_end() {
                None
            } else {
                Some(self.unit_expr()?)
            }),
            "list" => Shape::List(if self.eat("of") {
                Some(self.unit_expr()?)
            } else {
                None
            }),
            "table" => {
                self.expect_sym("(")?;
                let idx = self.params()?;
                Shape::Table(
                    idx,
                    if self.eat("of") {
                        Some(self.unit_expr()?)
                    } else {
                        None
                    },
                )
            }
            "curve" => {
                self.expect_sym("(")?;
                let x = self.unit_expr()?;
                self.expect_sym(")")?;
                Shape::Curve(
                    x,
                    if self.eat("of") {
                        Some(self.unit_expr()?)
                    } else {
                        None
                    },
                )
            }
            _ => {
                return Err(ParseError {
                    line: self.line(),
                    msg: format!("`{w}` is no parameter shape (number, list, table, curve, enum)"),
                })
            }
        })
    }

    fn qtype(&mut self) -> R<QType> {
        if self.eat("bool") {
            return Ok(QType::Bool);
        }
        if self.is("set") && self.peek_at(1) == &Tok::Sym("(") {
            self.pos += 2;
            let k = self.ident()?;
            self.expect_sym(")")?;
            return Ok(QType::Set(k));
        }
        let compound = matches!(self.peek_at(1), Tok::Sym("/") | Tok::Sym("*"));
        match &self.peek().tok {
            Tok::Ident(n)
                if !compound
                    && !self.units.contains(n)
                    && !matches!(
                        n.as_str(),
                        "ms" | "s" | "min" | "steps" | "turns" | "thinks"
                    ) =>
            {
                let n = n.clone();
                self.pos += 1;
                Ok(QType::Kind(n))
            }
            _ => Ok(QType::Unit(self.unit_expr()?)),
        }
    }

    fn unit_name(&mut self) -> R<String> {
        if self.eat_sym("%") {
            return Ok("%".into());
        }
        if let Tok::Num(n) = &self.peek().tok {
            if n == "1" {
                self.pos += 1;
                return Ok("1".into());
            }
        }
        self.ident()
    }

    fn unit_expr(&mut self) -> R<UnitExpr> {
        let mut u = UnitExpr::default();
        u.parts.push((self.unit_name()?, 1));
        loop {
            if self.eat_sym("*") {
                u.parts.push((self.unit_name()?, 1));
            } else if self.eat_sym("/") {
                u.parts.push((self.unit_name()?, -1));
            } else {
                return Ok(u);
            }
        }
    }

    fn unit_suffix(&mut self) -> Option<UnitExpr> {
        match &self.peek().tok {
            Tok::Ident(n) if self.units.contains(n) || CORE_UNITS.contains(&n.as_str()) => {
                let n = n.clone();
                self.pos += 1;
                Some(UnitExpr {
                    parts: vec![(n, 1)],
                })
            }
            Tok::Sym("%") => {
                self.pos += 1;
                Some(UnitExpr {
                    parts: vec![("%".into(), 1)],
                })
            }
            _ => None,
        }
    }

    // ------------------------------------------------------------------ expressions

    /// An expression with the conditional arms of the grammar's `factor` (`e if C; e otherwise`).
    pub fn expr_top(&mut self) -> R<Expr> {
        let line = self.line();
        let first = self.expr()?;
        if self.is("else") {
            return self.else_chain(first, line);
        }
        if !self.is("if") {
            return Ok(first);
        }
        self.pos += 1;
        let mut arms = vec![(first, Some(self.expr()?))];
        loop {
            if !self.is_sym(";") {
                break;
            }
            // `; e if C` or `; e otherwise` continues the arms; anything else ends them.
            let save = self.pos;
            self.pos += 1;
            let Ok(e) = self.expr() else {
                self.pos = save;
                break;
            };
            if self.eat("if") {
                arms.push((e, Some(self.expr()?)));
            } else if self.eat("otherwise") {
                arms.push((e, None));
                break;
            } else if self.is("else") {
                return self.fault(ELSE_OR_ARMS);
            } else {
                self.pos = save;
                break;
            }
        }
        if self.is("else") {
            return self.fault(ELSE_OR_ARMS);
        }
        Ok(Expr::Cond { arms, line })
    }

    /// `A else B else C`: the arms `A if A != none; B if B != none; C otherwise`.
    fn else_chain(&mut self, first: Expr, line: u32) -> R<Expr> {
        let mut values = vec![(first, line)];
        while self.eat("else") {
            let line = self.line();
            values.push((self.expr()?, line));
        }
        if self.is("if") || self.is("otherwise") {
            return self.fault(ELSE_OR_ARMS);
        }
        let (last, _) = values.pop().expect("two values");
        let mut arms: Vec<(Expr, Option<Expr>)> = values
            .into_iter()
            .map(|(v, line)| {
                let none = Expr::word("none", line);
                let c = Expr::Bin {
                    op: BinOp::Ne,
                    l: Box::new(v.clone()),
                    r: Box::new(none),
                    line,
                };
                (v, Some(c))
            })
            .collect();
        arms.push((last, None));
        Ok(Expr::Cond { arms, line })
    }

    pub fn expr(&mut self) -> R<Expr> {
        let mut l = self.and_expr()?;
        while self.is("or") {
            let line = self.line();
            self.pos += 1;
            let r = self.and_expr()?;
            l = Expr::Bin {
                op: BinOp::Or,
                l: Box::new(l),
                r: Box::new(r),
                line,
            };
        }
        Ok(l)
    }

    fn and_expr(&mut self) -> R<Expr> {
        let mut l = self.not_expr()?;
        while self.is("and") {
            let line = self.line();
            self.pos += 1;
            let r = self.not_expr()?;
            l = Expr::Bin {
                op: BinOp::And,
                l: Box::new(l),
                r: Box::new(r),
                line,
            };
        }
        Ok(l)
    }

    fn not_expr(&mut self) -> R<Expr> {
        if self.is("not") {
            let line = self.line();
            self.pos += 1;
            return Ok(Expr::Not {
                e: Box::new(self.not_expr()?),
                line,
            });
        }
        self.cmp_expr()
    }

    fn cmp_expr(&mut self) -> R<Expr> {
        let l = self.add_expr()?;
        // Membership: `x in S`, `x not in S`, at the comparisons' level.
        if self.is("in") || (self.is("not") && self.is_at(1, "in")) {
            let line = self.line();
            let op = if self.eat("not") {
                BinOp::NotIn
            } else {
                BinOp::In
            };
            self.pos += 1;
            let r = self.add_expr()?;
            return Ok(Expr::Bin {
                op,
                l: Box::new(l),
                r: Box::new(r),
                line,
            });
        }
        let op = match self.peek().tok {
            Tok::Sym("<") => BinOp::Lt,
            Tok::Sym("<=") => BinOp::Le,
            Tok::Sym("=") => BinOp::Eq,
            Tok::Sym("!=") => BinOp::Ne,
            Tok::Sym(">=") => BinOp::Ge,
            Tok::Sym(">") => BinOp::Gt,
            _ => return Ok(l),
        };
        let line = self.line();
        self.pos += 1;
        let r = self.add_expr()?;
        Ok(Expr::Bin {
            op,
            l: Box::new(l),
            r: Box::new(r),
            line,
        })
    }

    fn add_expr(&mut self) -> R<Expr> {
        let mut l = self.mul_expr()?;
        loop {
            let op = match self.peek().tok {
                Tok::Sym("+") => BinOp::Add,
                Tok::Sym("-") => BinOp::Sub,
                _ => return Ok(l),
            };
            let line = self.line();
            self.pos += 1;
            let r = self.mul_expr()?;
            l = Expr::Bin {
                op,
                l: Box::new(l),
                r: Box::new(r),
                line,
            };
        }
    }

    fn mul_expr(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek().tok {
                Tok::Sym("*") => BinOp::Mul,
                Tok::Sym("/") => BinOp::Div,
                _ => return Ok(l),
            };
            let line = self.line();
            self.pos += 1;
            let r = self.unary()?;
            l = Expr::Bin {
                op,
                l: Box::new(l),
                r: Box::new(r),
                line,
            };
        }
    }

    fn unary(&mut self) -> R<Expr> {
        if self.is_sym("-") {
            let line = self.line();
            self.pos += 1;
            return Ok(Expr::Neg {
                e: Box::new(self.unary()?),
                line,
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        while self.is_sym(".")
            && matches!(self.peek_at(1), Tok::Ident(_))
            && !matches!(e, Expr::Path { .. })
        {
            let line = self.line();
            self.pos += 1;
            let field = self.ident()?;
            e = Expr::Field {
                obj: Box::new(e),
                field,
                line,
            };
        }
        Ok(e)
    }

    fn path_parts(&mut self) -> R<Vec<String>> {
        let mut parts = vec![self.ident()?];
        while self.is_sym(".") && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.pos += 1;
            parts.push(self.ident()?);
        }
        Ok(parts)
    }

    fn primary(&mut self) -> R<Expr> {
        let line = self.line();
        match self.peek().tok.clone() {
            Tok::Num(n) => {
                self.pos += 1;
                Ok(Expr::Num {
                    text: n,
                    unit: self.unit_suffix(),
                    line,
                })
            }
            Tok::Sym("(") => {
                self.pos += 1;
                let e = self.expr_top()?;
                if self.eat_sym(",") {
                    let mut items = vec![e];
                    loop {
                        items.push(self.expr_top()?);
                        if self.eat_sym(")") {
                            break;
                        }
                        self.expect_sym(",")?;
                    }
                    return Ok(Expr::Tuple { items, line });
                }
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym("{") if matches!(self.peek_at(1), Tok::Ident(_)) && self.is_at(2, "in") => {
                // A filter `{x in S : C}`.
                self.pos += 1;
                let var = self.ident()?;
                self.expect("in")?;
                let set = self.expr()?;
                self.expect_sym(":")?;
                let cond = self.expr()?;
                self.expect_sym("}")?;
                Ok(Expr::Filter {
                    var,
                    set: Box::new(set),
                    cond: Box::new(cond),
                    line,
                })
            }
            Tok::Sym("{") => {
                // A set literal.
                self.pos += 1;
                let items = self.list_to("}", Self::expr)?;
                Ok(Expr::Set { items, line })
            }
            Tok::Ident(w) => self.word(w, line),
            _ => self.err("expected an expression"),
        }
    }

    fn word(&mut self, w: String, line: u32) -> R<Expr> {
        let next = self.peek_at(1).clone();
        // An information tier before a read: `seen e`, `remembered e`, `believed e`.
        if let Some(tier) = tier_of(&w) {
            if matches!(next, Tok::Ident(_) | Tok::Sym("(")) {
                self.pos += 1;
                return Ok(Expr::Tier {
                    tier,
                    e: Box::new(self.postfix()?),
                    line,
                });
            }
        }
        if (w == "all" || w == "some") && matches!(next, Tok::Ident(_)) && self.is_at(2, "in") {
            self.pos += 1;
            let var = self.ident()?;
            self.expect("in")?;
            let set = self.expr()?;
            self.expect_sym(":")?;
            let cond = self.expr()?;
            return Ok(Expr::Quant {
                all: w == "all",
                var,
                set: Box::new(set),
                cond: Box::new(cond),
                line,
            });
        }
        if let Some(&(_, op)) = AGGS.iter().find(|(n, _)| *n == w) {
            if next == Tok::Ident("over".into()) {
                self.pos += 2;
                let var = self.ident()?;
                self.expect("in")?;
                let mut set = self.expr()?;
                // (A filtered aggregate: `count over x in S : C [of e]` is the aggregate over the filter
                // `{x in S : C}`.)
                if self.eat_sym(":") {
                    let cond = self.expr()?;
                    set = Expr::Filter {
                        var: var.clone(),
                        set: Box::new(set),
                        cond: Box::new(cond),
                        line,
                    };
                }
                let of = if self.eat("of") {
                    Some(Box::new(self.expr()?))
                } else {
                    None
                };
                return Ok(Expr::Agg {
                    op,
                    var,
                    set: Box::new(set),
                    of,
                    line,
                });
            }
        }
        match w.as_str() {
            "draw" => return self.draw_expr(line),
            "route" if next == Tok::Sym("(") => return self.route_expr(line),
            "since" | "interp" | "freshness" | "gap" | "keys" if next == Tok::Sym("(") => {
                self.pos += 2;
                let parts = self.args(")")?.into_iter().map(|a| a.e).collect();
                return Ok(Expr::Special {
                    kw: w.clone(),
                    parts,
                    line,
                });
            }
            // Reads of a started tactic's instances, by the tactic's name; `ended_as`'s outcome word is checked. A
            // tactic name or outcome word is a one-part path in the parts. `key_of(J, T)`: the key of J where J is a
            // task of T. `task_left_s(U, T)`: since U last left a task of T.
            "live" | "live_keys" | "ended_as" | "ended_s" | "started_s" | "last_started_s"
            | "task_of" | "instance_of" | "key_of" | "task_left_s"
                if next == Tok::Sym("(") =>
            {
                self.pos += 2;
                let parts: Vec<Expr> = self.args(")")?.into_iter().map(|a| a.e).collect();
                if w == "ended_as" && parts.len() >= 3 {
                    let ok = matches!(&parts[2], Expr::Path { parts: p, unit: None, .. } if p.len() == 1 && matches!(p[0].as_str(), "done" | "failed" | "timeout" | "parent" | "freed"));
                    if !ok {
                        return Err(ParseError {
                            line,
                            msg: "`ended_as` names an outcome: done, failed, timeout, parent or freed"
                                .into(),
                        });
                    }
                }
                return Ok(Expr::Special {
                    kw: w.clone(),
                    parts,
                    line,
                });
            }
            // (`rate(g, x)` with two arguments is a call; the memory read is `rate(log [within d] [where C])`.)
            "rate" if next == Tok::Sym("(") && matches!(self.peek_at(3), Tok::Sym(",")) => {}
            "group" if matches!(&next, Tok::Ident(x) if x == "of") => return self.group_of(line),
            // (`first(S)` of a set is a call; `first(log within d ...)` and `first(log where C)` are memory reads.)
            "first"
                if next == Tok::Sym("(")
                    && !(matches!(self.peek_at(2), Tok::Ident(_))
                        && (self.is_at(3, "within") || self.is_at(3, "where"))) => {}
            "first" | "any" | "rate" | "last" if next == Tok::Sym("(") => {
                self.pos += 2;
                let mut parts = vec![self.logset()?];
                if w == "last" && self.eat_sym(",") {
                    parts.push(self.expr()?);
                }
                self.expect_sym(")")?;
                return Ok(Expr::Special {
                    kw: w.clone(),
                    parts,
                    line,
                });
            }
            "after" | "typical_gap" | "unanswered" if next == Tok::Sym("(") => {
                self.pos += 2;
                let a = self.ident()?;
                let mut parts = vec![Expr::word(a, line)];
                if w == "after" {
                    self.expect_sym(",")?;
                } else {
                    self.expect_sym("->")?;
                }
                parts.push(Expr::word(self.ident()?, line));
                self.expect("within")?;
                parts.push(self.expr()?);
                if w == "typical_gap" {
                    self.expect("min")?;
                    parts.push(self.expr()?);
                }
                if self.eat("where") {
                    parts.push(self.expr()?);
                }
                self.expect_sym(")")?;
                return Ok(Expr::Special {
                    kw: w.clone(),
                    parts,
                    line,
                });
            }
            "choose" if matches!(next, Tok::Ident(_)) && self.peek_at(2) == &Tok::Sym("{") => {
                return self.choose_expr(line)
            }
            _ => {}
        }
        if next == Tok::Sym("(") {
            self.pos += 2;
            let args = self.args(")")?;
            return Ok(Expr::Call {
                name: w,
                args,
                line,
            });
        }
        // A log read as a set: `name within d [where C]` (`factor += logset`).
        if matches!(next, Tok::Ident(ref x) if x == "within") {
            return self.logset();
        }
        let parts = self.path_parts()?;
        // A table parameter read: `section.key(i, j)`.
        if parts.len() >= 2 && self.is_sym("(") {
            self.pos += 1;
            let args = self.args(")")?;
            return Ok(Expr::Call {
                name: parts.join("."),
                args,
                line,
            });
        }
        let unit = if parts.len() >= 2 {
            self.unit_suffix()
        } else {
            None
        };
        Ok(Expr::Path { parts, unit, line })
    }

    /// A seeded draw, `draw` read as the word it starts with.
    fn draw_expr(&mut self, line: u32) -> R<Expr> {
        // The draw's shape is its first part, a one-word path (`uniform`, `chance`, `in`), so every later
        // reader tells the forms apart: `draw uniform(a, b)` [uniform, a, b], `draw chance(p)` [chance, p],
        // `draw x in S [: C] [by w]` [in, x, S, C or (), w or ()]; then the key of `once per K`.
        self.pos += 1;
        let tag = |w: &str| Expr::word(w, line);
        let mut parts = Vec::new();
        if (self.is("uniform") || self.is("chance")) && self.peek_at(1) == &Tok::Sym("(") {
            let w = self.ident()?;
            parts.push(tag(&w));
            self.pos += 1;
            parts.extend(self.args(")")?.into_iter().map(|a| a.e));
        } else {
            parts.push(tag("in"));
            let v = self.ident()?;
            self.expect("in")?;
            parts.push(Expr::word(v, line));
            parts.push(self.expr()?);
            let absent = || Expr::Tuple {
                items: Vec::new(),
                line,
            };
            parts.push(if self.eat_sym(":") {
                self.expr()?
            } else {
                absent()
            });
            parts.push(if self.eat("by") {
                self.expr()?
            } else {
                absent()
            });
        }
        if self.eat("once") {
            self.expect("per")?;
            if !self.eat("match") && !self.eat("player") {
                parts.push(self.expr()?);
            }
            return Ok(Expr::Special {
                kw: "draw once".into(),
                parts,
                line,
            });
        }
        Ok(Expr::Special {
            kw: "draw".into(),
            parts,
            line,
        })
    }

    /// `route(a, b) over G from x [to y] [cost c] [avoid a] [end e]`.
    fn route_expr(&mut self, line: u32) -> R<Expr> {
        self.pos += 2;
        let mut parts = vec![Expr::word(self.ident()?, line)];
        self.expect_sym(",")?;
        parts.push(Expr::word(self.ident()?, line));
        self.expect_sym(")")?;
        self.expect("over")?;
        self.ident()?;
        self.expect("from")?;
        parts.push(self.expr()?);
        for kw in ["to", "cost", "avoid", "end"] {
            if self.eat(kw) {
                parts.push(self.expr()?);
            }
        }
        Ok(Expr::Special {
            kw: "route".into(),
            parts,
            line,
        })
    }

    /// `group of q k { + q k }`.
    fn group_of(&mut self, line: u32) -> R<Expr> {
        self.pos += 2;
        let mut parts = Vec::new();
        loop {
            let q = self.quantity()?;
            parts.push((q, self.ident()?));
            if !self.eat_sym("+") {
                break;
            }
        }
        Ok(Expr::GroupOf { parts, line })
    }

    /// `choose WORD { name: e ... } default name [wait t]`.
    fn choose_expr(&mut self, line: u32) -> R<Expr> {
        self.pos += 3;
        let mut parts = Vec::new();
        self.skip_separators();
        while !self.eat_sym("}") {
            self.ident()?;
            self.expect_sym(":")?;
            parts.push(self.expr()?);
            self.skip_separators();
        }
        self.expect("default")?;
        self.ident()?;
        if self.eat("wait") {
            parts.push(self.expr()?);
        }
        Ok(Expr::Special {
            kw: "choose".into(),
            parts,
            line,
        })
    }

    /// `name [within d] [where C]` (`logset`).
    fn logset(&mut self) -> R<Expr> {
        let line = self.line();
        let name = self.ident()?;
        let mut parts = vec![Expr::word(name, line)];
        if self.eat("within") {
            parts.push(self.expr()?);
        }
        if self.eat("where") {
            parts.push(self.expr()?);
        }
        Ok(Expr::Special {
            kw: "logset".into(),
            parts,
            line,
        })
    }
}

/// The information tier a word names.
fn tier_of(word: &str) -> Option<Tier> {
    match word {
        "seen" => Some(Tier::Seen),
        "remembered" => Some(Tier::Remembered),
        "believed" => Some(Tier::Believed),
        _ => None,
    }
}

/// A form's kind with its article: "a tactic form", "an allocate form".
fn a_form(kind: FormKind) -> String {
    let n = if kind.word().starts_with(['a', 'o']) {
        "n"
    } else {
        ""
    };
    format!("a{n} {} form", kind.word())
}

/// The grammar's required and single clauses per form. `parse_all` calls it once the clauses a text may leave out are
/// written out (`defaults.rs`).
pub(crate) fn validate(f: &Form) -> R<()> {
    once_only(f)?;
    needed_clauses(f)?;
    allowed_clauses(f)
}

/// The clause `scope`.
fn is_scope(c: &C) -> bool {
    matches!(c, C::Scope(_))
}

/// A form's priority: `priority` or `priority as`.
fn is_priority(c: &C) -> bool {
    matches!(c, C::Priority(_) | C::PriorityAs(_))
}

/// The clause of a form's actions (a `ladder` stands in place of `do`).
fn is_body(c: &C) -> bool {
    matches!(c, C::Do(_) | C::Sequence(_) | C::Ladder(_))
}

/// The clauses that stand once in a form.
fn once_only(f: &Form) -> R<()> {
    let has = |p: &dyn Fn(&C) -> bool| f.clauses.iter().any(|c| p(&c.c));
    let count = |p: &dyn Fn(&C) -> bool| f.clauses.iter().filter(|c| p(&c.c)).count();
    if has(&|c| matches!(c, C::Ladder(_))) && has(&|c| matches!(c, C::Do(_) | C::Sequence(_))) {
        return Err(ParseError {
            line: f.line,
            msg: "a `ladder` stands in place of `do`: a form has one of them".into(),
        });
    }
    for (name, p) in [
        ("scope", &is_scope as &dyn Fn(&C) -> bool),
        ("priority", &is_priority),
        ("do / sequence / ladder", &is_body),
        ("when", &|c: &C| matches!(c, C::When(_))),
        ("score", &|c: &C| matches!(c, C::Score(_))),
        ("wants", &|c: &C| matches!(c, C::Wants(_))),
        ("each", &|c: &C| matches!(c, C::Each(_))),
        ("cycle", &|c: &C| matches!(c, C::Cycle(_))),
    ] {
        if count(p) > 1 {
            return Err(ParseError {
                line: f.line,
                msg: format!("`{name}` written twice"),
            });
        }
    }
    // Each clause at most once, except the repeatable ones, the first of the match (`consider`, `expect`, `abort` and
    // `change` stand inside their clauses; a block written twice is refused below).
    let mut seen: Vec<&'static str> = Vec::new();
    for c in &f.clauses {
        let word = match &c.c {
            C::Where(_)
            | C::Hold(_)
            | C::Refuse { .. }
            | C::Fix { .. }
            | C::Spawn { .. }
            | C::Spend { .. }
            | C::Owns { .. }
            | C::Decl(_)
            | C::Block(..)
            | C::Temporal { .. } => continue,
            C::In(_) => "in",
            C::Enabled(_) => "enabled by",
            C::Claims(_) => "claims",
            C::Then(_) => "then",
            C::Covers(_) => "covers",
            C::Critical(..) => "critical",
            C::Min(_) | C::MinUntil(_) => "min",
            C::Max(_) => "max",
            C::Pick(_) => "pick",
            C::SwitchMargin(_) => "switch margin",
            C::Inertia(_) => "inertia",
            C::Together(_) => "together",
            C::Grouped => "grouped",
            C::Rescues => "rescues",
            C::Soft => "soft",
            C::SoftExcept(_) => "soft except",
            C::SoftUntil(_) => "soft until",
            C::YieldsNeverTo(_) => "yields never to",
            C::TakesFree => "takes free",
            C::Trims => "trims",
            C::TaskYields { .. } => "yields",
            C::Lends(..) => "lends",
            C::Pace(_) => "pace",
            C::Leaves(_) => "leaves",
            C::EndsStop(_) => "ends stop",
            C::TogetherAt { .. } => "together",
            C::Hands { .. } => "hands",
            C::Sub(_) => "sub",
            C::AssignBy(..) => "assign",
            C::GiveBy(..) => "give",
            C::Throttle(..) => "throttle",
            C::Within(_) => "within",
            C::Serves(_) => "serves",
            C::Runs(_) => "runs",
            C::Wakes(_) => "wakes",
            C::Budget(_) => "budget",
            C::Goals(_) => "goals",
            C::Weights(_) => "weights",
            C::Subtasks(_) => "subtasks",
            C::Ordering(_) => "ordering",
            C::DepthMax(_) => "depth max",
            C::Checked(_) => "checked in",
            C::Gain(_) => "gain",
            C::Threatens(_) => "threatens",
            C::Fill(_) => "fill",
            C::RoleMax(..) => "max",
            C::Yields(_) => "yields",
            C::Relax(_) => "relax",
            C::TierDefault(_) => "tier",
            C::Rules(_) => "rules",
            C::With(_) => "with",
            C::Kept => "kept",
            C::Squad(_) => "squad",
            _ => continue,
        };
        if seen.contains(&word) {
            return Err(ParseError {
                line: c.line,
                msg: format!("`{word}` written twice (each clause once unless repeatable)"),
            });
        }
        seen.push(word);
    }
    let blocks: Vec<&str> = f
        .clauses
        .iter()
        .filter_map(|c| {
            if let C::Block(k, _) = &c.c {
                Some(k.as_str())
            } else {
                None
            }
        })
        .collect();
    for (i, b) in blocks.iter().enumerate() {
        if blocks[..i].contains(b) {
            return Err(ParseError {
                line: f.line,
                msg: format!("`{b}` written twice"),
            });
        }
    }
    Ok(())
}

/// The clauses a form of its kind needs.
fn needed_clauses(f: &Form) -> R<()> {
    let has = |p: &dyn Fn(&C) -> bool| f.clauses.iter().any(|c| p(&c.c));
    let need = |what: &str, ok: bool| -> R<()> {
        if ok {
            Ok(())
        } else {
            Err(ParseError {
                line: f.line,
                msg: format!("{} needs `{what}`", a_form(f.kind)),
            })
        }
    };
    match f.kind {
        FormKind::Rule => {
            need("scope", has(&is_scope))?;
            need("priority", has(&is_priority))?;
            need("do / sequence / ladder", has(&is_body))?;
        }
        FormKind::Goal => {
            need("scope", has(&is_scope))?;
            need("score", has(&|c| matches!(c, C::Score(_))))?;
            need("wants", has(&|c| matches!(c, C::Wants(_))))?;
            need("priority", has(&is_priority))?;
        }
        FormKind::Reaction => {
            if f.event.is_none() {
                return Err(ParseError {
                    line: f.line,
                    msg: format!("reaction {} has no `on` clause (its event)", f.name),
                });
            }
            need("do", has(&|c| matches!(c, C::Do(_))))?;
            need("priority", has(&is_priority))?;
        }
        FormKind::Constraint => {
            need("scope", has(&is_scope))?;
            need(
                "refuse / fix",
                has(&|c| matches!(c, C::Refuse { .. } | C::Fix { .. })),
            )?;
            need("priority", has(&is_priority))?;
        }
        FormKind::Role => need("fill", has(&|c| matches!(c, C::Fill(_))))?,
        FormKind::Define | FormKind::Query => {}
        FormKind::Strategy | FormKind::Campaign | FormKind::Tactic => {
            need("scope", has(&is_scope))?;
            need("cycle", has(&|c| matches!(c, C::Cycle(_))))?;
            for b in ["orient", "decide", "act", "assess"] {
                need(b, has(&|c| matches!(c, C::Block(k, _) if k == b)))?;
            }
            if f.kind == FormKind::Strategy {
                need("goals", has(&|c| matches!(c, C::Goals(_))))?;
                need("weights", has(&|c| matches!(c, C::Weights(_))))?;
            }
        }
        FormKind::Method => {
            need("scope", has(&is_scope))?;
            need("subtasks", has(&|c| matches!(c, C::Subtasks(_))))?;
        }
        FormKind::Property => {
            need("scope", has(&is_scope))?;
            need(
                "always / never / within",
                has(&|c| matches!(c, C::Temporal { .. })),
            )?;
        }
        FormKind::Pattern => {
            // A pattern holds its `when` and `gain` (a tactical pattern, with parameters), or only shared declarations
            // (band sets, response tables, policies; no parameters).
            let decls = f
                .clauses
                .iter()
                .filter(|c| matches!(c.c, C::Decl(_)))
                .count();
            if decls > 0 {
                if decls != f.clauses.len() || !f.params.is_empty() {
                    return Err(ParseError { line: f.line, msg: "a pattern holds its `when` and `gain` (with parameters) or shared declarations (`bands`, `responses`, `policy`; no parameters), not both".into() });
                }
            } else {
                need("when", has(&|c| matches!(c, C::When(_))))?;
                need("gain", has(&|c| matches!(c, C::Gain(_))))?;
            }
        }
        FormKind::Allocate => {
            for w in ["pool", "order", "give", "rest"] {
                need(w, has(&|c| matches!(c, C::Alloc(k, _) if k == w)))?;
            }
        }
        FormKind::Binding => {}
        FormKind::Twin => {
            // `twin.rs`: a declaration holds its split and its placement, and a `when` and a `do` together (the declining
            // copy's), nothing else.
            need(
                "split",
                has(&|c| matches!(c, C::Twin(TwinClause::Split(_)))),
            )?;
            need("in", has(&|c| matches!(c, C::In(_))))?;
            let when = has(&|c| matches!(c, C::When(_)));
            let act = has(&|c| matches!(c, C::Do(_)));
            if when != act {
                return Err(ParseError {
                    line: f.line,
                    msg: "a twin declaration has a `when` (the copy's weighing) and a `do` (the declining copy's actions) together, or neither".into(),
                });
            }
            for c in &f.clauses {
                if !matches!(
                    c.c,
                    C::Twin(TwinClause::Split(_) | TwinClause::Title(_) | TwinClause::Later(_))
                        | C::In(_)
                        | C::When(_)
                        | C::Do(_)
                ) {
                    return Err(ParseError {
                        line: c.line,
                        msg:
                            "a twin declaration's clauses are split, in, title, when, later and do"
                                .into(),
                    });
                }
            }
        }
    }
    Ok(())
}

/// The clauses a form of its kind may have (the loops' blocks only in loops, `each`/`score`/`wants` only in
/// goals, ...).
fn allowed_clauses(f: &Form) -> R<()> {
    let has = |p: &dyn Fn(&C) -> bool| f.clauses.iter().any(|c| p(&c.c));
    for c in &f.clauses {
        let ok = match &c.c {
            // A rule fires once per binder tuple (`each` on a rule).
            C::Each(_) => matches!(f.kind, FormKind::Goal | FormKind::Rule),
            // A switch: rules and goals.
            C::Enabled(_) => matches!(f.kind, FormKind::Goal | FormKind::Rule),
            C::Score(_)
            | C::Wants(_)
            | C::Min(_)
            | C::Max(_)
            | C::Pick(_)
            | C::SwitchMargin(_)
            | C::Inertia(_)
            | C::GiveBy(..) => matches!(f.kind, FormKind::Goal | FormKind::Tactic),
            C::Together(_) | C::Sub(_) | C::AssignBy(..) => f.kind == FormKind::Goal,
            // The task clauses only on a tactic; `rescues` on any loop.
            C::Grouped
            | C::Soft
            | C::SoftExcept(_)
            | C::SoftUntil(_)
            | C::YieldsNeverTo(_)
            | C::TakesFree
            | C::Trims
            | C::MinUntil(_)
            | C::TaskYields { .. }
            | C::Lends(..)
            | C::Pace(_)
            | C::Leaves(_)
            | C::EndsStop(_)
            | C::Hands { .. }
            | C::Squad(_)
            | C::TogetherAt { .. } => f.kind == FormKind::Tactic,
            C::Rescues | C::Rules(_) => f.kind.is_loop(),
            C::With(_) => {
                f.kind.is_loop()
                    || matches!(
                        f.kind,
                        FormKind::Rule
                            | FormKind::Goal
                            | FormKind::Reaction
                            | FormKind::Constraint
                            | FormKind::Define
                            | FormKind::Query
                    )
            }
            // `priority as X` reads an instance's operation, so only a goal (one instance per X) has it.
            C::PriorityAs(_) => f.kind == FormKind::Goal,
            C::Block(..)
            | C::Cycle(_)
            | C::Serves(_)
            | C::Runs(_)
            | C::Wakes(_)
            | C::Budget(_)
            | C::Spawn { .. } => f.kind.is_loop(),
            C::Goals(_) | C::Weights(_) => f.kind == FormKind::Strategy,
            // The player's economy is the root's: one spend line per resource (check 70).
            C::Spend { .. } => f.kind == FormKind::Strategy,
            C::Within(_) => f.kind == FormKind::Reaction,
            C::Refuse { .. } | C::Fix { .. } => f.kind == FormKind::Constraint,
            C::Fill(_) | C::RoleMax(..) | C::Yields(_) => f.kind == FormKind::Role,
            C::Define { .. } => matches!(f.kind, FormKind::Define | FormKind::Query),
            C::Subtasks(_) | C::Ordering(_) | C::DepthMax(_) => f.kind == FormKind::Method,
            C::Temporal { .. } | C::Checked(_) => f.kind == FormKind::Property,
            C::Gain(_) | C::Threatens(_) => f.kind == FormKind::Pattern,
            C::Alloc(..) => f.kind == FormKind::Allocate,
            C::Sequence(_) => matches!(f.kind, FormKind::Rule | FormKind::Goal),
            // `critical`: the orders a form gives are marked where it decides them.
            C::Critical(..) => matches!(f.kind, FormKind::Rule | FormKind::Goal),
            // A goal or a rule adopts a table's candidates.
            C::Takes { .. } => matches!(f.kind, FormKind::Rule | FormKind::Goal),
            C::Do(_) => matches!(
                f.kind,
                FormKind::Rule | FormKind::Goal | FormKind::Reaction | FormKind::Twin
            ),
            C::Twin(TwinClause::Use { .. }) => matches!(f.kind, FormKind::Rule | FormKind::Goal),
            C::Twin(_) => f.kind == FormKind::Twin,
            // A ladder is a rule's or a goal's, in place of `do` (never beside it); `cap` and `relax` belong to it.
            C::Ladder(_) => matches!(f.kind, FormKind::Rule | FormKind::Goal),
            C::Cap(..) | C::Relax(_) => has(&|c| matches!(c, C::Ladder(_))),
            // A form's actions are a class's logic: a rule's, a goal's or a reaction's (`taxonomy.rs`).
            C::Owns { .. } => {
                matches!(f.kind, FormKind::Rule | FormKind::Goal | FormKind::Reaction)
            }
            C::TierDefault(_) => matches!(
                f.kind,
                FormKind::Rule
                    | FormKind::Goal
                    | FormKind::Reaction
                    | FormKind::Define
                    | FormKind::Query
            ),
            // a define is inline by its meaning: only a query is kept
            C::Kept => f.kind == FormKind::Query,
            C::Claims(_) | C::Covers(_) | C::Hold(_) => !matches!(
                f.kind,
                FormKind::Binding | FormKind::Pattern | FormKind::Allocate | FormKind::Property
            ),
            _ => true,
        };
        if !ok && matches!(c.c, C::Rules(_)) {
            return Err(ParseError {
                line: c.line,
                msg: "the clause `rules` stands in a loop".into(),
            });
        }
        if !ok {
            return Err(ParseError {
                line: c.line,
                msg: format!("this clause is not one of {}", a_form(f.kind)),
            });
        }
    }
    Ok(())
}
