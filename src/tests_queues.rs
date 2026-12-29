//! Production queues in the parser, the checker and the compiler: the queue actions
//! `queue add K [n] at P [priority p]`, `queue remove`, `queue sort`, `queue clear`, the reads `queue_of`, `queued`,
//! the binding's `queue` declaration, checks 64-66, and the effects a rule's queue actions give. A toy binding with its
//! own parameters.

use std::collections::BTreeMap;

use super::ast::{Action, QueueOp};
use super::check::Sev;
use super::compile::{Effect, Host, HostTable, Val, MILLI};
use super::tests_util::{self, milli, not_asked, numbers, two};
use super::*;

const BINDING: &str = "binding toy {
  time        steps 50 ms;
  information hidden;
  unit        credits: value;
  claim       slot, line_list;
  kind        piece: asset;
  kind        rook: asset;
  query       yards(): set(structure), wanted(structure): kind, lanes(): set(region), queue_of(structure): set(kind),
              queued(kind, structure): 1;
  param       toy.*;
  param       toy.*_s: number s;
  queue       production of structure: kind len toy.queue_len feed 3 replaces line_list;
}
";

fn params() -> BTreeMap<String, f64> {
    numbers(&[
        ("toy.queue_len", 6.0),
        ("toy.two", 2.0),
        ("toy.wait_s", 4.0),
    ])
}

static TABLE: HostTable = HostTable {
    queries: &[
        ("yards", 0),
        ("wanted", 1),
        ("lanes", 2),
        ("queue_of", 3),
        ("queued", 4),
    ],
    fields: &[],
    facts: &[],
    actions: &[],
    kinds: &["region", "player", "structure", "kind"],
    events: &[],
    precision: milli,
    literal: milli,
};

/// Two yards (structures 7 and 8); each wants kind 3; yard 8's queue holds kind 3 twice.
struct Toy;

impl Host for Toy {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        Ok(match id {
            0 => Val::Set(std::sync::Arc::new(vec![Val::Ent(2, 7), Val::Ent(2, 8)])),
            1 => Val::Ent(3, 3),
            2 => Val::Set(std::sync::Arc::new(Vec::new())),
            3 => Val::Set(std::sync::Arc::new(vec![Val::Ent(3, 3), Val::Ent(3, 3)])),
            _ => Val::Num(if args.get(1) == Some(&Val::Ent(2, 8)) {
                2 * MILLI
            } else {
                0
            }),
        })
    }
    not_asked!(field, fact, now, instance);
}

fn src(binding: &str, text: &str) -> Vec<Source> {
    two(binding, text)
}

fn found(binding: &str, text: &str, sev: Sev) -> Vec<String> {
    tests_util::findings(&src(binding, text), params(), &TABLE, 1, sev)
}

#[track_caller]
fn has(binding: &str, text: &str, what: &str) {
    tests_util::has(&found(binding, text, Sev::Error), what);
}

#[track_caller]
fn clean(text: &str) {
    tests_util::clean(&found(BINDING, text, Sev::Error));
}

/// A rule at P2 with one action `act` over the yards.
fn rule(act: &str) -> String {
    format!("rule fill_yards\n  scope    any\n  priority P2\n  do       {act} for Y in yards()\n")
}

/// The four actions parse with their parts; the binding's declaration is read with its length, feed and claim.
#[test]
fn queue_actions_and_the_declaration_parse() {
    let text = "rule fill_yards\n  scope    any\n  priority P2\n  do       queue add wanted(Y) toy.two at Y priority P3 for Y in yards()\n           queue add rook at Y for Y in yards()\n           queue remove piece at Y for Y in yards()\n           queue sort at Y by {rook, piece} for Y in yards()\n           queue clear at Y for Y in yards()\n";
    let parsed = parse_all(&src(BINDING, text));
    let f = parsed[1].form.as_ref().expect("parses");
    let acts = check::all_actions(f);
    let ops: Vec<(QueueOp, bool, bool, Option<u8>)> = acts
        .iter()
        .filter_map(|a| match a {
            Action::Queue {
                op, item, n, prio, ..
            } => Some((*op, item.is_some(), n.is_some(), *prio)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            (QueueOp::Add, true, true, Some(3)),
            (QueueOp::Add, true, false, None),
            (QueueOp::Remove, true, false, None),
            (QueueOp::Sort, true, false, None),
            (QueueOp::Clear, false, false, None)
        ]
    );
    let b = binding::Binding::from_forms(
        parse_all(&src(BINDING, ""))
            .iter()
            .filter_map(|p| p.form.as_ref().ok()),
    );
    let (q, _) = &b.queues["production"];
    assert_eq!(
        (q.holder.as_str(), q.item.as_str(), q.replaces.as_deref()),
        ("structure", "kind", Some("line_list"))
    );
    // A priority outside P0-P4 is a syntax error.
    let bad = parse_all(&src(BINDING, &rule("queue add rook at Y priority P7")));
    assert!(bad[1].form.is_err(), "P7 is no priority");
}

/// The actions and reads check clean against a binding with a queue.
#[test]
fn queue_texts_check_clean() {
    clean(&rule("queue add wanted(Y) 1 at Y"));
    clean(&rule("queue add {rook, piece} toy.two at Y priority P4"));
    clean(&rule("queue remove piece at Y"));
    clean(&rule("queue sort at Y by rook"));
    clean(&rule("queue clear at Y"));
    clean("rule fill_yards\n  scope    any\n  priority P2\n  do       queue add rook 1 at Y for Y in yards() if queued(rook, Y) < toy.two\n");
}

/// Check 64: a queue action or read with no queue declared; an action at a place other than the queue's holder; a count that is
/// a time; a declaration whose replaced claim or reads are missing.
#[test]
fn check_64_finds_a_queue_the_binding_lacks() {
    let none = BINDING.replace("  queue       production of structure: kind len toy.queue_len feed 3 replaces line_list;\n", "");
    has(
        &none,
        &rule("queue add rook 1 at Y"),
        "check 64: `queue add` needs a production queue",
    );
    has(&none, "rule fill_yards\n  scope    any\n  priority P2\n  do       queue clear at Y for Y in yards() if queued(rook, Y) > 0\n", "check 64: `queued` reads a production queue");
    has(BINDING, "rule fill_yards\n  scope    any\n  priority P2\n  do       queue add rook 1 at R for R in lanes()\n", "check 64: `queue add` at a region");
    has(
        BINDING,
        &rule("queue add rook toy.wait_s at Y"),
        "check 64: `queue add`'s count is a number in time",
    );
    let bad = BINDING.replace("replaces line_list", "replaces lists");
    has(
        &bad,
        &rule("queue clear at Y"),
        "check 64: the queue `production` replaces `lists`, which is no claim",
    );
    let unread = BINDING.replace(
        ", queue_of(structure): set(kind),\n              queued(kind, structure): 1",
        "",
    );
    has(
        &unread,
        &rule("queue clear at Y"),
        "needs its read `queue_of` declared",
    );
}

/// Check 65: an entry more urgent than its form; as urgent or less is fine.
#[test]
fn check_65_an_entry_never_jumps_its_forms_priority() {
    has(
        BINDING,
        &rule("queue add rook 1 at Y priority P1"),
        "check 65: `queue add ... priority P1` is more urgent than its form's P2",
    );
    clean(&rule("queue add rook 1 at Y priority P2"));
    clean(&rule("queue add rook 1 at Y priority P4"));
}

/// Check 66: a form that adds entries and claims the claim the queue replaces.
#[test]
fn check_66_entries_need_no_claim() {
    has(BINDING, "rule fill_yards\n  scope    any\n  priority P2\n  do       queue add rook 1 at Y for Y in yards()\n  claims   line_list\n", "check 66: the form adds queue entries and claims `line_list`");
    clean("rule fill_yards\n  scope    any\n  priority P2\n  do       queue add rook 1 at Y for Y in yards()\n  claims   slot\n");
}

/// The compiler: a rule's queue actions give `Effect::Queue` with the producer, the item, the count in whole numbers and the
/// priority, in the order the actions and their sets give them.
#[test]
fn queue_actions_compile_to_effects() {
    let text = "rule fill_yards\n  scope    any\n  priority P2\n  do       queue add wanted(Y) toy.two at Y priority P3 for Y in yards()\n           queue clear at Y for Y in yards() if queued(wanted(Y), Y) > 1\n           queue add wanted(Y) at Y for Y in yards()\n";
    let p = Program::compile(&src(BINDING, text), &params(), &TABLE, 1)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let fx = p.rules["fill_yards"]
        .fire(&Toy)
        .expect("runs")
        .expect("fires");
    let q = |at: i64, op: QueueOp, n: Option<i64>, prio: Option<u8>, item: bool| Effect::Queue {
        op,
        at: Val::Ent(2, at),
        item: item.then_some(Val::Ent(3, 3)),
        n,
        prio,
    };
    assert_eq!(
        fx,
        vec![
            q(7, QueueOp::Add, Some(2), Some(3), true),
            q(8, QueueOp::Add, Some(2), Some(3), true),
            // Only yard 8 holds two entries of its wanted kind.
            q(8, QueueOp::Clear, None, None, false),
            q(7, QueueOp::Add, None, None, true),
            q(8, QueueOp::Add, None, None, true),
        ]
    );
}

/// The keyword table names the queue words in their own group.
#[test]
fn queue_words_are_keywords() {
    for w in ["queue", "remove", "sort", "len", "feed", "replaces"] {
        let k = keywords::KEYWORDS
            .iter()
            .find(|k| k.word == w)
            .unwrap_or_else(|| panic!("`{w}` has no row"));
        assert_eq!(k.group, keywords::Group::Queues, "`{w}`");
    }
}
