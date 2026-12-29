// SPDX-License-Identifier: MIT OR Apache-2.0
//! The persistent test host (`--serve`): a session decides as a host started for it alone, and nothing carries from one
//! session to the next: an accept loop with a fresh `Runtime` per session from the loaded program, the trace path, seed
//! and quiet flag and the parameter overrides as a session message.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

use serde_json::Value;

use crate::{parse_args_from, runtime, serve_session, Served};

fn dir(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("taclang_bar_serve_{}_{name}", std::process::id()))
}

/// A `--serve` host's state on v0's texts with the parameters `params`.
fn served(params: &PathBuf) -> Served {
    let list: Vec<String> = [
        "--serve",
        "--port",
        "1",
        "--lockstep",
        "--log-level",
        "warn",
        "--texts",
        dir("v0").to_str().expect("a path"),
        "--params",
        params.to_str().expect("a path"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let base = parse_args_from(list, None).expect("the host's arguments");
    let loaded =
        runtime::load(&base.texts, &base.params).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    let text = std::fs::read_to_string(&base.params).expect("the parameters");
    Served::new(base, loaded, text).expect("a served host")
}

/// One session: the session line with `args`, then the recorded game's lines; the host's reply lines and the trace's
/// think lines (their measured `ms` left out).
fn session(
    s: &mut Served,
    args: &[&str],
    file: &str,
    trace: &PathBuf,
) -> (Vec<String>, Vec<Value>, Result<(), String>) {
    let (replies, lines, res) = session_lines(s, args, file, trace);
    let thinks = lines.into_iter().filter(|v| v["t"] == "think").collect();
    (replies, thinks, res)
}

/// `session`, with every line of the trace (the think lines' `ms` left out).
fn session_lines(
    s: &mut Served,
    args: &[&str],
    file: &str,
    trace: &PathBuf,
) -> (Vec<String>, Vec<Value>, Result<(), String>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let mut lines = vec![serde_json::json!({"t": "session", "args": args}).to_string()];
    let text = std::fs::read_to_string(dir("testdata").join(file)).expect("a test file");
    lines.extend(
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string),
    );
    let client = std::thread::spawn(move || {
        let mut c = TcpStream::connect(("127.0.0.1", port)).expect("the host");
        for l in &lines {
            c.write_all(l.as_bytes()).expect("a line sent");
            c.write_all(b"\n").expect("a line sent");
        }
        c.shutdown(std::net::Shutdown::Write).expect("the end sent");
        BufReader::new(c)
            .lines()
            .map_while(Result::ok)
            .collect::<Vec<String>>()
    });
    let (stream, _) = listener.accept().expect("the session");
    let res = serve_session(s, stream);
    let replies = client.join().expect("the client");
    let thinks = std::fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|mut v| {
            if v["t"] == "think" {
                if let Some(o) = v.as_object_mut() {
                    o.remove("ms");
                }
            }
            v
        })
        .collect();
    let _ = std::fs::remove_file(trace);
    (replies, thinks, res)
}

/// The trace's header names every enum value at its number, so a comparison reads numbers by their names. An object:
/// each value's name to its code, the code from the name (`enum_code`).
#[test]
fn the_traces_header_lists_the_enum_table() {
    let params = dir("testdata/params.toml");
    let trace = tmp("enums.jsonl");
    let t = trace.to_str().expect("a path");
    let mut host = served(&params);
    let program_enums = host.program.as_ref().expect("the program").enums.clone();
    let (_, lines, ok) = session_lines(&mut host, &["--trace", t], GAME, &trace);
    ok.expect("the session");
    let header = lines
        .iter()
        .find(|v| v["t"] == "header")
        .expect("a header line");
    let table: std::collections::BTreeMap<String, i64> =
        serde_json::from_value(header["enums"].clone()).expect("the enum table");
    assert!(!table.is_empty());
    assert_eq!(
        table.keys().collect::<std::collections::BTreeSet<_>>(),
        program_enums
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
    );
    for (name, code) in &table {
        assert_eq!(*code, taclang::binding::enum_code(name), "{name}");
    }
}

const GAME: &str = "game_bridge_030.jsonl";

#[test]
fn a_session_decides_as_a_fresh_host_and_the_next_session_starts_fresh() {
    let params = dir("testdata/params.toml");
    let trace = tmp("fresh.jsonl");
    let t = trace.to_str().expect("a path");
    let mut one = served(&params);
    let (r1, t1, ok1) = session(&mut one, &["--trace", t, "--seed", "7"], GAME, &trace);
    ok1.expect("the first session");
    let (r2, t2, ok2) = session(&mut one, &["--trace", t, "--seed", "7"], GAME, &trace);
    ok2.expect("the second session");
    let mut other = served(&params);
    let (r3, t3, ok3) = session(&mut other, &["--trace", t, "--seed", "7"], GAME, &trace);
    ok3.expect("a new host's session");
    assert!(
        r1.iter().any(|l| l.contains("\"orders\"")),
        "no orders answered: {r1:?}"
    );
    assert_eq!(t1.len(), 5, "one think line per state");
    assert_eq!(r1, r2, "the second session of a host answers as its first");
    assert_eq!(t1, t2, "the second session's thinks are the first's");
    assert_eq!(r1, r3, "a session answers as a new host's");
    assert_eq!(t1, t3);
}

#[test]
fn a_session_with_its_own_parameters_decides_as_a_host_started_with_them() {
    let base = dir("testdata/params.toml");
    let own = tmp("own_params.toml");
    let text = std::fs::read_to_string(&base).expect("the parameters");
    // the host's own keys (read by `Runtime::new`) and the texts' (compiled in) both come from the session's file
    std::fs::write(
        &own,
        text.replace("spacing_elmos = 16", "spacing_elmos = 24")
            .replace("opener_extractors = 2", "opener_extractors = 0"),
    )
    .expect("the session's parameters");
    let trace = tmp("own.jsonl");
    let t = trace.to_str().expect("a path");
    let p = own.to_str().expect("a path");
    let mut host = served(&base);
    let (base_r, _, ok0) = session(&mut host, &["--trace", t], GAME, &trace);
    ok0.expect("a session on the host's parameters");
    let (r1, t1, ok1) = session(&mut host, &["--trace", t, "--params", p], GAME, &trace);
    ok1.expect("a session with its own parameters");
    // the host's own program is back: the next session on its parameters answers as the first
    let (base_r2, _, ok2) = session(&mut host, &["--trace", t], GAME, &trace);
    ok2.expect("the host's parameters again");
    let mut started = served(&own);
    let (r2, t2, ok3) = session(&mut started, &["--trace", t], GAME, &trace);
    ok3.expect("a host started with them");
    let _ = std::fs::remove_file(&own);
    assert_ne!(
        base_r, r1,
        "the session's parameters change what v0 decides in this game"
    );
    assert_eq!(
        r1, r2,
        "a session with its own parameters answers as a host started with them"
    );
    assert_eq!(t1, t2);
    assert_eq!(base_r, base_r2);
}

/// The config line of a session's replies, if any.
fn config_of(replies: &[String]) -> Option<Value> {
    replies
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["type"] == "config")
}

#[test]
fn the_host_asks_the_bridge_for_our_kills_out_of_sight_only_with_host_kills_gone() {
    // The bridge passes the gadget's kill reports on only when the host's config says `kills_gone` (default off).
    let base = dir("testdata/params.toml");
    let own = tmp("kills_params.toml");
    let text = std::fs::read_to_string(&base).expect("the parameters");
    std::fs::write(&own, text.replace("[host]\n", "[host]\nkills_gone = 1\n"))
        .expect("the session's parameters");
    let trace = tmp("kills.jsonl");
    let t = trace.to_str().expect("a path");
    let mut host = served(&base);
    let (off, _, ok0) = session(&mut host, &["--trace", t], GAME, &trace);
    ok0.expect("a session without it");
    let (on, _, ok1) = session(
        &mut host,
        &["--trace", t, "--params", own.to_str().expect("a path")],
        GAME,
        &trace,
    );
    ok1.expect("a session with it");
    let _ = std::fs::remove_file(&own);
    assert!(
        config_of(&off).is_none_or(|c| c.get("kills_gone").is_none()),
        "no ask without the parameter: {off:?}"
    );
    let c = config_of(&on).expect("a config line asks for them");
    assert_eq!(c["kills_gone"], true);
    assert_eq!(
        c["micro_every"], 0,
        "v0 has no micro loops: a config without micro states"
    );
}

#[test]
fn a_session_names_only_its_own_arguments() {
    let params = dir("testdata/params.toml");
    let trace = tmp("refused.jsonl");
    let mut host = served(&params);
    let (r, t, res) = session(&mut host, &["--port", "5"], GAME, &trace);
    let why = res.expect_err("a host's own argument in a session is refused");
    assert!(why.contains("--port"), "{why}");
    assert!(t.is_empty());
    assert!(r.iter().any(|l| l.contains("session refused")), "{r:?}");
    // the host goes on to serve the next session
    let t2 = trace.to_str().expect("a path");
    let (r2, _, ok) = session(&mut host, &["--trace", t2], GAME, &trace);
    ok.expect("the next session");
    assert!(r2.iter().any(|l| l.contains("\"orders\"")));
}
