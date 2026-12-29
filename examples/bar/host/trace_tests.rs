// SPDX-License-Identifier: MIT OR Apache-2.0
//! The trace writer thread: a think's record group built and written off the host thread, in think order, flushed
//! before the host exits (`Trace` in main.rs).

use std::io::BufWriter;

use serde_json::{json, Value};

use crate::Trace;

/// One think's record parts, its only distinguishing field a decision carrying `seq`.
fn parts(seq: i64) -> Box<crate::runtime::ThinkRec> {
    Box::new(crate::runtime::ThinkRec {
        seq,
        frame: seq * 30,
        now: seq,
        full: true,
        res: json!({"metal": [0, 0, 0, 0], "energy": [0, 0, 0, 0]}),
        units: 0,
        classes: json!({}),
        enemies_seen: 0,
        enemies_remembered: 0,
        ordered: 0,
        loops: Vec::new(),
        events: Vec::new(),
        reactions: Vec::new(),
        decisions: vec![json!({"seq": seq})],
        orders: Vec::new(),
        rejected: Vec::new(),
        marks: Vec::new(),
        assess: Vec::new(),
        orient: Vec::new(),
        spend: Vec::new(),
        alloc: Vec::new(),
        production: Vec::new(),
        squads: Vec::new(),
        refused_by_policy: Vec::new(),
        tasks_alloc: Vec::new(),
        values: None,
    })
}

/// The lines of three thinks and the lines between them down one trace.
fn write_all(path: &std::path::Path) -> String {
    let file = std::fs::File::create(path).expect("a trace file");
    let mut t = Trace::from_writer(Some(BufWriter::new(file)));
    t.write(&json!({"t": "header"}));
    for seq in 1..=3 {
        t.write_think(
            parts(seq),
            vec![json!({"t": "inputs", "seq": seq})],
            1.5,
            None,
        );
        t.write(&json!({"t": "between", "seq": seq}));
    }
    t.flush();
    // Flushed before shutdown: the file already holds every line queued so far.
    let flushed = std::fs::read_to_string(path).expect("the trace read back");
    drop(t);
    let whole = std::fs::read_to_string(path).expect("the trace read back");
    assert_eq!(flushed, whole, "the flush left nothing for the shutdown");
    whole
}

/// The writer thread's records come out in think order (each think's line and its input lines together, the lines
/// between thinks in their places) and are all flushed at shutdown.
#[test]
fn writer_thread_records_are_in_think_order_and_flushed_at_shutdown() {
    let dir = std::env::temp_dir().join(format!("tacl_trace_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let path = dir.join("writer.jsonl");
    let written = write_all(&path);
    let lines: Vec<Value> = written
        .lines()
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect();
    let thinks: Vec<i64> = lines
        .iter()
        .filter(|v| v["t"] == "think")
        .map(|v| v["seq"].as_i64().expect("a seq"))
        .collect();
    assert_eq!(thinks, vec![1, 2, 3], "think order: {lines:?}");
    // Each think's group together: its inputs right after it.
    let tags: Vec<String> = lines
        .iter()
        .map(|v| {
            let t = v["t"].as_str().unwrap_or("?");
            let s = v["seq"].as_i64().unwrap_or(0);
            format!("{t}{s}")
        })
        .collect();
    assert_eq!(
        tags,
        vec![
            "header0", "think1", "inputs1", "between1", "think2", "inputs2", "between2", "think3",
            "inputs3", "between3"
        ]
    );
    assert_eq!(
        lines[1]["ms"],
        json!(1.5),
        "the timing field rides along: {:?}",
        lines[1]
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}
