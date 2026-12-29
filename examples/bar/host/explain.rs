// SPDX-License-Identifier: MIT OR Apache-2.0
//! `--explain FILE.json`: in a replay, which condition of a rule, a goal or a loop's expression failed for the asked
//! frames, and with which values ("why not?"). The texts are compiled a second time under `taclang::probe::Probing`;
//! that program is only read, the first one decides. Each answer is one line `{"t": "explain", ...}` among the think's
//! input lines.
//!
//! A child module of `runtime`, so it reaches the runtime's state.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use taclang::compile::DrawState;
use taclang::probe::{ProbeHost, Probing, Record as Answer};
use taclang::tree::TreeLoop;

use super::*;

/// One question of the file.
struct Question {
    frame: i64,
    /// A form's name, or `*` for every form.
    form: Option<String>,
    loop_name: Option<String>,
    /// The loop instance's key as `show` writes it (none: every instance).
    key: Option<Value>,
    units: Vec<i64>,
    places: Vec<(i64, i64)>,
}

impl Question {
    /// The values whose elements are kept whole.
    fn focus(&self) -> Vec<Val> {
        let units = self
            .units
            .iter()
            // (unit ids are the game's own: one is ours or the enemy's)
            .flat_map(|&u| [Val::Ent(OWN, u), Val::Ent(binding::ENEMY, u)]);
        units
            .chain(self.places.iter().map(|&p| binding::point(p)))
            .collect()
    }

    fn read(v: &Value) -> Result<Question, String> {
        let whole = |v: &Value| v.as_i64().or_else(|| v.as_f64().map(|x| x.round() as i64));
        let name = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let list = |k: &str| v.get(k).and_then(Value::as_array).into_iter().flatten();
        let q = Question {
            frame: v
                .get("frame")
                .and_then(whole)
                .ok_or(format!("a question without a frame: {v}"))?,
            form: name("form"),
            loop_name: name("loop"),
            key: v.get("key").filter(|k| !k.is_null()).cloned(),
            units: list("units")
                .map(|u| whole(u).ok_or(format!("`units` of a question are numbers: {v}")))
                .collect::<Result<_, _>>()?,
            places: list("places")
                .map(|p| {
                    let at = |i: usize| p.get(i).and_then(whole);
                    at(0)
                        .zip(at(1))
                        .ok_or(format!("`places` of a question are [x, z]: {v}"))
                })
                .collect::<Result<_, _>>()?,
        };
        if q.form.is_some() == q.loop_name.is_some() {
            return Err(format!("a question names a `form` or a `loop`: {v}"));
        }
        Ok(q)
    }
}

/// The host's state under `--explain`.
pub(super) struct Explain {
    /// The texts compiled under `Probing`.
    program: Program,
    questions: Vec<Question>,
    /// The frame of the think being evaluated.
    frame: AtomicI64,
    /// The think's answers.
    lines: Mutex<Vec<Value>>,
}

/// The questions of one loop instance's expression, and the draws as they stood before it was decided.
pub(super) struct Ask {
    questions: Vec<usize>,
    draws: DrawState,
}

/// A loop expression to run again, on the second program.
pub(super) struct Part<'a> {
    pub(super) name: &'static str,
    pub(super) li: usize,
    pub(super) id: Option<u32>,
    pub(super) key: Option<&'a Val>,
    /// The unit it is evaluated for, and whether only asked units are answered.
    pub(super) unit: Option<i64>,
    pub(super) asked_only: bool,
}

/// The loop `name` of the second program's tree.
pub(super) fn probed_loop<'p>(p: &'p Program, name: &str) -> Result<&'p TreeLoop, Fault> {
    p.tree.as_ref().and_then(|t| t.get(name)).ok_or(Fault {
        line: 0,
        msg: format!("no loop {name}"),
    })
}

/// A loop's function of the second program, run.
pub(super) fn probed_call(f: Option<&Arc<Func>>, h: &dyn Host, args: &[Val]) -> Result<Val, Fault> {
    match f {
        Some(f) => f.call(h, args),
        None => Err(Fault {
            line: 0,
            msg: "no such expression".into(),
        }),
    }
}

impl Runtime {
    /// `--explain`: the questions of `text` (the file), and `sources` (as loaded) compiled again under `Probing`.
    pub fn set_explain(&mut self, sources: &[Source], text: &str) -> Result<usize, String> {
        let file: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let questions = file
            .get("questions")
            .and_then(Value::as_array)
            .ok_or("no `questions` list")?
            .iter()
            .map(Question::read)
            .collect::<Result<Vec<_>, _>>()?;
        let program = {
            let _probing = Probing::begin(true);
            compile_with(sources, &self.program.params).map_err(|e| e.join("; "))?
        };
        for q in &questions {
            if let Some(f) = q.form.as_deref().filter(|f| *f != "*") {
                if !program.rules.contains_key(f) && !program.goals.contains_key(f) {
                    return Err(format!("no form `{f}`"));
                }
            }
            if let Some(l) = &q.loop_name {
                if !self.loops.iter().any(|x| x.name == *l) {
                    return Err(format!("no loop `{l}`"));
                }
            }
        }
        let n = questions.len();
        self.explain = Some(Box::new(Explain {
            program,
            questions,
            frame: AtomicI64::new(i64::MIN),
            lines: Mutex::new(Vec::new()),
        }));
        Ok(n)
    }

    /// The think at `frame` begins.
    pub(super) fn explain_begin(&self, frame: i64) {
        if let Some(x) = &self.explain {
            x.frame.store(frame, Ordering::Relaxed);
        }
    }

    /// The think's answers, after its input lines.
    pub(super) fn explain_lines(&self, into: &mut Vec<Value>) {
        if let Some(x) = &self.explain {
            into.append(&mut x.lines.lock().expect("explain"));
        }
    }

    /// Is a loop's expression asked about in this think? Its frames then run one after another.
    pub(super) fn explain_loops_now(&self) -> bool {
        self.explain.as_ref().is_some_and(|x| {
            let frame = x.frame.load(Ordering::Relaxed);
            x.questions
                .iter()
                .any(|q| q.frame == frame && q.loop_name.is_some())
        })
    }

    /// The draws before a form's evaluation, where the form is asked about in this think.
    pub(super) fn explain_form_asked(&self, fname: &str) -> Option<DrawState> {
        let x = self.explain.as_ref()?;
        let frame = x.frame.load(Ordering::Relaxed);
        x.questions
            .iter()
            .any(|q| q.frame == frame && q.form.as_deref().is_some_and(|f| f == "*" || f == fname))
            .then(|| self.world.draws.clone())
    }

    /// The asked forms of the decide phase evaluated again, recorded. `before`: the draws before each form, where
    /// it drew after others (none: the draws stand as they did).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn explain_forms(
        &self,
        eval: &[Eval],
        tasks: &[Task<'_>],
        outs: &[FormDone],
        before: &[Option<DrawState>],
        assessment: Option<&Assessment>,
        kept: &taclang::compile::ThinkCache,
    ) {
        let Some(x) = &self.explain else { return };
        let frame = x.frame.load(Ordering::Relaxed);
        for (qi, q) in x.questions.iter().enumerate() {
            let Some(asked) = q.form.as_deref().filter(|_| q.frame == frame) else {
                continue;
            };
            let every = asked == "*";
            for (i, ((task, records, args), (fname, lname, li, inst))) in
                tasks.iter().zip(eval).enumerate()
            {
                if !every && asked != fname {
                    continue;
                }
                let probed = match task {
                    FormTask::Goal(_) => x.program.goals.get(fname).map(FormTask::Goal),
                    FormTask::Each(_) => x.program.rules.get(fname).map(FormTask::Each),
                    FormTask::Fire(_) => x.program.rules.get(fname).map(FormTask::Fire),
                    FormTask::Nothing => None,
                };
                let Some(probed) = probed else { continue };
                self.reading(kept, assessment, records.clone(), |lh| {
                    let ph = ProbeHost::new(lh, q.focus());
                    let draws = before.get(i).and_then(Option::as_ref);
                    let (out, exact) = self.explain_run(draws, assessment, || {
                        binding::reading_as(self.form_prio(fname), || {
                            binding::eval_at((*li, *inst), || probed.run(&ph, args))
                        })
                    });
                    if every && !(ph.tree().focus_seen() || ph.tree().when_false()) {
                        return;
                    }
                    let same = outs.get(i).is_some_and(|d| d.0 == out);
                    let answer = ph
                        .tree()
                        .form_record(fname, &|v| show_input(v, &self.world, &self.enums));
                    let mut line =
                        self.explain_line(qi, frame, lname, *inst, "form", same, exact, answer);
                    line["form"] = json!(fname);
                    x.lines.lock().expect("explain").push(line);
                });
            }
        }
    }

    /// An evaluation beside the decision: the draws as `before` (and put back after), no metric computed, no way
    /// map made. The value and whether every reading it needed was there.
    fn explain_run<T>(
        &self,
        before: Option<&DrawState>,
        assessment: Option<&Assessment>,
        run: impl FnOnce() -> T,
    ) -> (T, bool) {
        let after = self.world.draws.clone();
        if let Some(b) = before {
            self.world.draws.restore(b);
        }
        if let Some(a) = assessment {
            a.freeze(true);
        }
        let out = crate::terrain::in_parallel(run);
        let exact = assessment.is_none_or(|a| {
            a.freeze(false);
            !a.missed()
        });
        self.world.draws.restore(&after);
        self.world.terrain.take_way_wanted();
        (out, exact)
    }

    #[allow(clippy::too_many_arguments)]
    fn explain_line(
        &self,
        q: usize,
        frame: i64,
        loop_name: &str,
        id: Option<u32>,
        part: &str,
        same: bool,
        exact: bool,
        answer: Answer,
    ) -> Value {
        json!({"t": "explain", "q": q, "frame": frame, "now": self.world.now,
               "loop": (loop_name != "(no loop)").then_some(loop_name), "id": id, "part": part,
               "same": same, "exact": exact, "cut": answer.cut, "first": answer.first,
               "tree": answer.tree})
    }

    /// Asked about loop `li` (its instance of `key`) in this think? Taken before the expression is decided.
    pub(super) fn explain_loop(&self, li: usize, key: Option<&Val>) -> Option<Ask> {
        let x = self.explain.as_ref()?;
        let frame = x.frame.load(Ordering::Relaxed);
        let name = &self.loops[li].name;
        let key = key.map(show);
        let questions: Vec<usize> = x
            .questions
            .iter()
            .enumerate()
            .filter(|(_, q)| {
                q.frame == frame
                    && q.loop_name.as_deref() == Some(name.as_str())
                    && (q.key.is_none() || q.key == key)
            })
            .map(|(i, _)| i)
            .collect();
        (!questions.is_empty()).then(|| Ask {
            questions,
            draws: self.world.draws.clone(),
        })
    }

    /// A loop's `continue while` recorded (`key`: its instance's, none for a loop for `self`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn explain_while(
        &self,
        ask: &Ask,
        li: usize,
        id: Option<u32>,
        key: Option<&Val>,
        h: &dyn Host,
        assessment: Option<&Assessment>,
        decided: &Result<Val, Fault>,
    ) {
        let args: Vec<Val> = key.cloned().into_iter().collect();
        let part = Part {
            name: "continue while",
            li,
            id,
            key,
            unit: None,
            asked_only: false,
        };
        self.explain_part(ask, part, h, assessment, decided, |p, h| {
            let l = probed_loop(p, &self.loops[li].name)?;
            probed_call(l.alive.as_ref(), h, &args)
        });
    }

    /// A loop's expression evaluated again, recorded: once for each question of `ask`. `decided`: what the
    /// decision read; `run`: the expression on the second program.
    pub(super) fn explain_part(
        &self,
        ask: &Ask,
        part: Part<'_>,
        h: &dyn Host,
        assessment: Option<&Assessment>,
        decided: &Result<Val, Fault>,
        run: impl Fn(&Program, &dyn Host) -> Result<Val, Fault>,
    ) {
        let Some(x) = &self.explain else { return };
        let frame = x.frame.load(Ordering::Relaxed);
        let failed = matches!(decided, Err(_) | Ok(Val::Bool(false) | Val::None));
        for &qi in &ask.questions {
            let q = &x.questions[qi];
            if let Some(u) = part.unit {
                if (part.asked_only || !q.units.is_empty()) && !q.units.contains(&u) {
                    continue;
                }
            }
            let ph = ProbeHost::new(h, q.focus());
            let (out, exact) =
                self.explain_run(Some(&ask.draws), assessment, || run(&x.program, &ph));
            let answer = ph.tree().part_record(part.name, failed, &|v| {
                show_input(v, &self.world, &self.enums)
            });
            let name = &self.loops[part.li].name;
            let same = out == *decided;
            let mut line =
                self.explain_line(qi, frame, name, part.id, part.name, same, exact, answer);
            if let Some(k) = part.key {
                line["key"] = show(k);
            }
            if let Some(u) = part.unit {
                line["unit"] = json!(u);
            }
            x.lines.lock().expect("explain").push(line);
        }
    }
}
