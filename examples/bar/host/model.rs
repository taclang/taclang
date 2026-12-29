// SPDX-License-Identifier: MIT OR Apache-2.0
//! The model link: a language model (or a scripted stand-in) steers the texts from above, the way a root strategy
//! would.
//!
//! The host connects to a **runner** at `--model ADDR` (loopback only) and sends it a `model_hello` (the parameters and
//! which of them may be set), then, at every **decision point** (every `--model-every` game seconds of full thinks,
//! from `--model-first`), a `turn` with a digest built from the host's own view (never more than the player sees). The
//! think of that state has already run; its orders are held back until the runner says `done` for the turn, or until
//! `--model-hold-ms` of wall time have passed. In lockstep the bridge waits for those orders (at most its own
//! `taclang_wait_ms`), so the game stands still while the model decides: a long hold needs a bridge wait limit above
//! it.
//!
//! While held, the runner may send `set` (parameter values with a time to live): the host recompiles the same texts
//! with the values over the parameter file's (`runtime::compile_with`), swaps the program (`Runtime::swap_program`; the
//! world, the loops, the holdings, the marks and the squads stay) and answers `ack` with what it applied and refused. A
//! value lapses at its end (game time): the texts read the file's value again from the next think on. `"auto"` hands a
//! value back at once. The host's own keys (`host.*`) and the loops' cycles are never set (they are read once, at the
//! start). Every message is a line of the decision trace (`t: model`), so a game's steering can be read back.
//!
//! Nothing here runs without `--model`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use taclang::Source;

use crate::edits::{clip, WHY_MAX};
use crate::protocol::Order;
use crate::runtime::{self, Runtime};
use crate::world::{Class, World};

/// A value's time to live when the runner names none, and its bounds (game seconds).
pub const TTL_DEFAULT_S: i64 = 300;
pub const TTL_MIN_S: i64 = 10;
pub const TTL_MAX_S: i64 = 1800;
/// The longest `why` kept in the trace.
/// How many entries each list of the digest keeps.
const LIST_MAX: usize = 16;
const FORMS_MAX: usize = 24;

/// The model link's settings (`--model`, `--model-every`, `--model-first`, `--model-hold-ms`; the token from the
/// environment's `TACLANG_MODEL_TOKEN`, never logged). `--model-live`: the live mode (no hold and no cadence; turns on
/// the runner's request, an `obs` after every full think, group orders); `--model-safe-forms`: the forms that may still
/// order a unit a group order holds.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub addr: String,
    pub every_s: i64,
    pub first_s: i64,
    pub hold_ms: u64,
    pub token: String,
    pub live: bool,
    pub safe_forms: Vec<String>,
}

/// One parameter value the model set: the value, its end (game seconds), when it was set, the runner's reason.
#[derive(Debug, Clone, PartialEq)]
pub struct Override {
    pub value: f64,
    pub shown: Value,
    pub until_s: i64,
    pub since_s: i64,
    pub why: String,
}

/// What happened since the last turn, from the think records: per form its outcomes and orders, the bridge's
/// refusals by form, our units lost and finished by type, the marks set.
#[derive(Debug, Default, Clone)]
pub struct Tally {
    pub from_s: i64,
    pub thinks: u64,
    /// form -> [fired, held, refused, fault, orders]
    pub forms: BTreeMap<String, [u64; 5]>,
    pub rejected: BTreeMap<String, u64>,
    pub lost: BTreeMap<String, u64>,
    pub finished: BTreeMap<String, u64>,
    pub marks: u64,
}

impl Tally {
    pub fn observe(&mut self, rec: &Value) {
        self.thinks += 1;
        for d in rec["decisions"].as_array().into_iter().flatten() {
            let Some(rule) = d["rule"].as_str() else {
                continue;
            };
            let e = self.forms.entry(rule.to_string()).or_default();
            match d["outcome"].as_str() {
                Some("fired") => e[0] += 1,
                Some("held") => e[1] += 1,
                Some("refused") => e[2] += 1,
                Some("fault") => e[3] += 1,
                _ => {}
            }
        }
        for o in rec["orders"].as_array().into_iter().flatten() {
            if let Some(rule) = o["rule"].as_str() {
                self.forms.entry(rule.to_string()).or_default()[4] += 1;
            }
        }
        for r in rec["rejected"].as_array().into_iter().flatten() {
            let rule = r["rule"].as_str().unwrap_or("?").to_string();
            *self.rejected.entry(rule).or_default() += 1;
        }
        for e in rec["events"].as_array().into_iter().flatten() {
            let note = e["note"].as_str().unwrap_or("?").to_string();
            match e["event"].as_str() {
                Some("lost") => *self.lost.entry(note).or_default() += 1,
                Some("finished") => *self.finished.entry(note).or_default() += 1,
                _ => {}
            }
        }
        self.marks += rec["marks"].as_array().map_or(0, |m| m.len() as u64);
    }

    /// The tally as the digest shows it: the busiest forms first (orders, then firings), a form that only held left out.
    pub fn to_json(&self, now: i64) -> Value {
        let mut forms: Vec<(&String, &[u64; 5])> = self
            .forms
            .iter()
            .filter(|(_, c)| c[0] + c[2] + c[3] + c[4] > 0)
            .collect();
        forms.sort_by(|a, b| (b.1[4], b.1[0]).cmp(&(a.1[4], a.1[0])).then(a.0.cmp(b.0)));
        let quiet = self.forms.len() - forms.len();
        let shown: Vec<Value> = forms
            .iter()
            .take(FORMS_MAX)
            .map(|(n, c)| {
                let mut v = json!({"form": n, "fired": c[0], "orders": c[4]});
                if c[2] > 0 {
                    v["refused"] = json!(c[2]);
                }
                if c[3] > 0 {
                    v["faults"] = json!(c[3]);
                }
                v
            })
            .collect();
        json!({"from_s": self.from_s, "to_s": now, "thinks": self.thinks, "forms": shown,
               "forms_more": forms.len().saturating_sub(FORMS_MAX), "forms_only_held": quiet,
               "rejected_by_form": top(&self.rejected), "lost": top(&self.lost),
               "finished": top(&self.finished), "marks_set": self.marks})
    }
}

/// The largest counts first, at most `LIST_MAX`.
fn top(m: &BTreeMap<String, u64>) -> Value {
    let mut v: Vec<(&String, &u64)> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    Value::Object(
        v.into_iter()
            .take(LIST_MAX)
            .map(|(k, n)| (k.clone(), json!(n)))
            .collect::<Map<_, _>>(),
    )
}

/// A game second as `m:ss`.
pub fn clock(s: i64) -> String {
    format!("{}:{:02}", s / 60, s.rem_euclid(60))
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// What one message from the runner asked for.
#[derive(Debug, PartialEq)]
enum Ask {
    Done(u64),
    Set(Value),
    Detach(String),
    /// (live) a turn now (its reason), a group order, the end of one.
    TurnRequest(String),
    Order(Value),
    Release(Value),
    /// a live edit of the texts or its undo (edits.rs), with the runner's line as it came
    Edit(Value, String),
    Other(String),
}

fn parse_ask(line: &str) -> Ask {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return Ask::Other("not JSON".into());
    };
    match v["type"].as_str() {
        Some("done") => Ask::Done(v["turn"].as_u64().unwrap_or(0)),
        Some("set") => Ask::Set(v),
        Some("detach") => Ask::Detach(v["reason"].as_str().unwrap_or("").to_string()),
        Some("turn_request") => Ask::TurnRequest(clip(v["reason"].as_str().unwrap_or(""), WHY_MAX)),
        Some("order") => Ask::Order(v),
        Some("release") => Ask::Release(v),
        Some("edit") | Some("undo") => Ask::Edit(v, line.to_string()),
        Some(t) => Ask::Other(t.to_string()),
        None => Ask::Other("no type".into()),
    }
}

/// The actions of a group order.
pub const ACTIONS: [&str; 6] = ["move", "fight", "attack", "retreat", "scout", "hold"];
/// A group order's posture as the texts read it (`model_posture`): survive, trade.
pub const POSTURE_SURVIVE: i64 = 1;
pub const POSTURE_TRADE: i64 = 2;
/// A group order's time to live (game seconds): default and bounds.
pub const ORDER_TTL_DEFAULT_S: i64 = 120;
pub const ORDER_TTL_MIN_S: i64 = 10;
pub const ORDER_TTL_MAX_S: i64 = 600;
/// A move, fight or scout order is done when this share of its units stands within ARRIVED_ELMOS of its (last) point.
pub const ARRIVED_ELMOS: i64 = 300;
pub const ARRIVED_SHARE: f64 = 0.6;
/// A unit of an order that stands idle short of its point gets the order again, at most this often (game seconds).
pub const RESEND_S: i64 = 5;
/// The most units and waypoints one order takes.
pub const ORDER_UNITS_MAX: usize = 120;
pub const ORDER_POINTS_MAX: usize = 8;

/// One group order of the model: its units (those still ours), what they do, until when; the game second each unit was
/// last given it, and the units the micro layer held when it should have been given (they get it once the layer lets
/// them go: its release gives back the queue the unit had before the hold).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupOrder {
    pub name: String,
    pub units: Vec<i64>,
    pub action: String,
    pub points: Vec<(i64, i64)>,
    pub target: Option<i64>,
    pub since_s: i64,
    pub until_s: i64,
    pub why: String,
    pub sent: BTreeMap<i64, i64>,
    pub waiting: std::collections::BTreeSet<i64>,
    /// A trade order's rally: its units gather there first and go in together once
    /// `bar.mo_gather_share` of them stand within `bar.mo_gather_elmos` of it, or at `rally_until_s`.
    pub rally: Option<(i64, i64)>,
    pub rally_until_s: i64,
    /// The order's posture (POSTURE_SURVIVE or POSTURE_TRADE) and the game second its order is read at (`update_orders`
    /// and `issue` set it).
    pub posture: i64,
    pub now_s: i64,
    /// Where the order's way starts (its units' median when it was given, the rally once they gathered there, the
    /// march's start): the leash's line runs from here to the goal.
    pub origin: Option<(i64, i64)>,
    /// The goal as last known (an attack's target that died: its last place).
    pub last_goal: Option<(i64, i64)>,
    /// When the trade order's units first stood at its goal, when its attack target was gone (the order
    /// holds on; the answer says it).
    pub reached_s: Option<i64>,
    pub target_gone_s: Option<i64>,
    /// The march from the rally (or the units' place) to the goal at the slowest unit's speed; each
    /// unit's place in the formation by range: its depth behind the front and its offset across the
    /// way; the last march point each unit was given.
    pub march: Option<March>,
    /// When the march ended (its front at the goal).
    pub marched_s: Option<i64>,
    pub slots: BTreeMap<i64, (f64, f64)>,
    pub slot_sent: BTreeMap<i64, (i64, i64)>,
    /// (`bar.mo_leash_elmos`) Units chasing too far off the order's way, with the point on the way they walk back to;
    /// (`bar.mo_join_elmos`) idle units of the order sent to a fight of ours near them, with its place.
    pub leashed: BTreeMap<i64, (i64, i64)>,
    pub joined: BTreeMap<i64, (i64, i64)>,
    /// The goal cut back to the edge of the known towers' reach that covers it, while the order
    /// does not outweigh those towers `bar.mo_reach_cut_beat` times; none: the goal as given.
    pub cut: Option<(i64, i64)>,
    /// The order's units that were destroyed (a scout order that lost one ends).
    pub lost_ids: std::collections::BTreeSet<i64>,
    /// The goal lies at a fortified place (known towers' reach or a nest), or the model
    /// marked the order an assault: only then the formation and the march.
    pub fortified: bool,
    pub assault: bool,
    /// (`bar.mo_held_release_s`) Since when each unit of a held order stood idle with no armed enemy seen near it.
    pub idle_since: BTreeMap<i64, i64>,
    /// The model's `take`: the order claimed the units the texts' holds keep (their marks named by
    /// `bar.mo_keep_mark_<fact>`, the hand-back lock), and the texts' forms named by `bar.mo_yield_form_<form>` do not
    /// take them back while it runs (`Runtime::model_take`); a micro step in progress is waited for, as a micro hold.
    pub take: bool,
}

/// A hold of the texts that keeps a unit from a model group order (`ModelLink::texts_hold`): `kind` "mark" (`by` the
/// mark's fact) or "handback" (it went back to the texts `ago_s` seconds ago; `by` what took it back), and the game
/// seconds it lasts.
#[derive(Debug, Clone, PartialEq)]
pub struct TextsHold {
    pub kind: &'static str,
    pub by: String,
    pub left_s: i64,
    pub ago_s: i64,
}

/// A trade order's march: the front walks from `from` toward the goal at `speed` (the slowest unit's,
/// times `bar.mo_march_speed_share`) from `since_s`; each unit is sent to its place `bar.mo_march_lead_elmos` ahead of
/// the front, so the fast ones wait for the slow. Without a march the units leave the rally at their own speeds and are
/// lost one by one.
#[derive(Debug, Clone, PartialEq)]
pub struct March {
    pub from: (i64, i64),
    pub since_s: i64,
    pub speed: f64,
}

/// A unit's ground range and speed by its type (none: 0).
fn unit_range(w: &crate::world::World, u: i64) -> f64 {
    w.units
        .get(&u)
        .and_then(|x| w.types.get(x.ty))
        .map_or(0.0, |t| t.def.ground_range)
}

fn unit_speed(w: &crate::world::World, u: i64) -> f64 {
    w.units
        .get(&u)
        .and_then(|x| w.types.get(x.ty))
        .map_or(0.0, |t| t.def.speed)
}

/// Each unit's place in a push of `bar.mo_form_min_units` or more: its depth behind the front by its
/// range. Brawlers stand in the front and long-range units in the rear: otherwise the long-range units die first and
/// block the short-range brawlers. A type's own `bar.mo_form_depth_<definition>` (for a short-ranged type that belongs
/// behind) decides first; else a brawler (ground range at most `bar.mo_form_brawler_range`: Pawns, Blitzes, Stouts,
/// Maces, Centurions) stands in the front, a durable one (health at least `bar.mo_form_lead_hp`)
/// `bar.mo_form_lead_elmos` ahead of it, and a long-ranged unit `bar.mo_form_back_min_elmos` + (range - the brawler
/// range) x `bar.mo_form_depth_share` behind, at most `bar.mo_form_depth_max_elmos`. Within a rank (depths within 100
/// of each other) the units stand side by side `bar.mo_form_gap_elmos` apart, the more durable nearer the middle. Small
/// groups get no formation (an empty map).
fn formation(w: &crate::world::World, units: &[i64]) -> BTreeMap<i64, (f64, f64)> {
    let mut out = BTreeMap::new();
    if (units.len() as f64) < w.bar_param("bar.mo_form_min_units", 4.0) {
        return out;
    }
    let brawler = w.bar_param("bar.mo_form_brawler_range", 400.0);
    let share = w.bar_param("bar.mo_form_depth_share", 0.8);
    let back_min = w.bar_param("bar.mo_form_back_min_elmos", 150.0);
    let max_d = w.bar_param("bar.mo_form_depth_max_elmos", 500.0);
    let gap = w.bar_param("bar.mo_form_gap_elmos", 50.0);
    let lead = w.bar_param("bar.mo_form_lead_elmos", 0.0);
    let lead_hp = w.bar_param("bar.mo_form_lead_hp", 1000.0);
    let armed: Vec<(i64, f64, f64)> = units
        .iter()
        .filter_map(|u| {
            let x = w.units.get(u)?;
            let t = w.types.get(x.ty)?;
            let r = t.def.ground_range;
            let d = match w
                .type_params
                .get(&format!("bar.mo_form_depth_{}", t.def.name))
            {
                Some(d) => *d,
                None if r <= brawler && t.def.max_hp >= lead_hp => -lead,
                None if r <= brawler => 0.0,
                None => (back_min + (r - brawler) * share).min(max_d),
            };
            Some((*u, d, t.def.max_hp))
        })
        .collect();
    // ranks: depths rounded to 100s
    let mut ranks: BTreeMap<i64, Vec<(i64, f64, f64)>> = BTreeMap::new();
    for (u, d, hp) in &armed {
        ranks
            .entry((d / 100.0).round() as i64)
            .or_default()
            .push((*u, *d, *hp));
    }
    // (one long rank stands very wide) a rank holds at most `bar.mo_form_row_units` side by side; the next ones stand
    // `bar.mo_form_row_elmos` behind them, row by row
    let row_n = (w.bar_param("bar.mo_form_row_units", 8.0).round() as usize).max(1);
    let row_d = w.bar_param("bar.mo_form_row_elmos", 60.0);
    for (_, mut rank) in ranks {
        // the most durable first, then by id; laid out from the middle outward: 0, +1, -1, +2, -2, ...
        rank.sort_by(|a, b| {
            b.2.partial_cmp(&a.2)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        for (n, (u, d, _)) in rank.iter().enumerate() {
            let (row, i) = (n / row_n, n % row_n);
            let k = i.div_ceil(2) as f64;
            let side = if i % 2 == 1 { 1.0 } else { -1.0 };
            out.insert(*u, (*d + row as f64 * row_d, side * k * gap));
        }
    }
    out
}

/// The point `along` elmos from `a` toward `b`, `across` elmos to the right of that line, within the map.
fn along_line(
    w: &crate::world::World,
    a: (i64, i64),
    b: (i64, i64),
    along: f64,
    across: f64,
) -> (i64, i64) {
    let (dx, dz) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let len = (dx * dx + dz * dz).sqrt();
    let (ux, uz) = if len > 0.0 {
        (dx / len, dz / len)
    } else {
        (0.0, 0.0)
    };
    // the right of the way as seen from a: (-uz, ux) in the map's x-z plane
    let x = a.0 as f64 + ux * along - uz * across;
    let z = a.1 as f64 + uz * along + ux * across;
    (
        x.round().clamp(0.0, w.map.0.max(1) as f64) as i64,
        z.round().clamp(0.0, w.map.1.max(1) as f64) as i64,
    )
}

/// The nearest point to `p` on the segment from `a` to `b`, and the distance to it.
fn on_segment(p: (i64, i64), a: (i64, i64), b: (i64, i64)) -> ((i64, i64), f64) {
    let (dx, dz) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) as f64 * dx + (p.1 - a.1) as f64 * dz) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = (
        (a.0 as f64 + dx * t).round() as i64,
        (a.1 as f64 + dz * t).round() as i64,
    );
    (q, (d2(p, q) as f64).sqrt())
}

/// Does unit `u` stand nearer the order's goal than its rally `r` (it skips the rally and counts as gathered)? Without
/// this, a rally that lies behind units already in the enemy's base pulls them back out. Without a goal: no.
fn past_rally(w: &crate::world::World, u: i64, r: (i64, i64), goal: Option<(i64, i64)>) -> bool {
    match (goal, w.units.get(&u)) {
        (Some(g), Some(x)) => d2((x.x, x.z), g) < d2(r, g),
        _ => false,
    }
}

/// How many of the units stand within `r` elmos of a point.
fn count_near(w: &crate::world::World, units: &[i64], p: (i64, i64), r: f64) -> usize {
    let r2 = (r * r).round() as i64;
    units
        .iter()
        .filter_map(|u| w.units.get(u))
        .filter(|x| d2((x.x, x.z), p) <= r2)
        .count()
}

/// The unit is no order's any more: the model's hold, posture and goal of it go.
fn free_from_model(rt: &mut Runtime, unit: i64) {
    rt.model_held.remove(&unit);
    rt.world.model_posture.remove(&unit);
    rt.world.model_goal.remove(&unit);
}

/// The armed enemy towers we know (memory) that are built to the share `built` or more, with their places.
fn known_towers(
    w: &crate::world::World,
    built: f64,
) -> impl Iterator<Item = ((i64, i64), &crate::world::UnitType)> {
    w.enemies.values().filter_map(move |m| {
        let t = w.types.get(m.ty?)?;
        let armed = t.class == Class::Defence && t.def.ground_range > 0.0 && t.def.dps > 0.0;
        (armed && !m.bp.is_some_and(|b| b < built)).then_some(((m.x, m.z), t))
    })
}

/// A trade order's goal inside the known towers' reach: the finished enemy towers (memory; a frame
/// built less than `bar.mo_reach_cut_built` does not shoot) whose ground range + `bar.mo_reach_cut_pad_elmos` covers
/// the goal. While the order's metal is under `bar.mo_reach_cut_beat` times theirs, the goal is cut back toward the
/// way's start (its origin, else its units' median) to the first point out of every known tower's reach +
/// `bar.mo_reach_cut_margin_elmos`. None: no cut. Without it, units press on into the reach of a tower after it was
/// seen and lose more than they gain.
fn reach_cut(w: &crate::world::World, o: &GroupOrder, given: (i64, i64)) -> Option<(i64, i64)> {
    let pad = w.bar_param("bar.mo_reach_cut_pad_elmos", 50.0);
    let margin = w.bar_param("bar.mo_reach_cut_margin_elmos", 150.0);
    let beat = w.bar_param("bar.mo_reach_cut_beat", 3.0);
    let built = w.bar_param("bar.mo_reach_cut_built", 0.9);
    let mut towers: Vec<((i64, i64), f64, f64)> = known_towers(w, built)
        .map(|(at, t)| (at, t.def.ground_range, t.def.metal))
        .collect();
    // and the known long-ranged mobiles (`bar.mo_reach_cut_mobile_range`)
    towers.extend(long_mobiles(w));
    let covered = |p: (i64, i64), extra: f64| -> f64 {
        towers
            .iter()
            .filter(|(q, r, _)| (d2(p, *q) as f64).sqrt() <= r + extra)
            .map(|x| x.2.max(1.0))
            .sum()
    };
    let theirs = covered(given, pad);
    if theirs <= 0.0 {
        return None;
    }
    let ours: f64 = o
        .units
        .iter()
        .filter_map(|u| w.units.get(u))
        .filter_map(|x| w.types.get(x.ty))
        .map(|t| t.def.metal)
        .sum();
    if ours >= beat * theirs {
        return None;
    }
    // a hold is cut back toward our start (its units may stand at it)
    let from = if o.action == "hold" {
        Some(w.start)
    } else {
        o.origin.or_else(|| w.median(&o.units))
    }?;
    let len = (d2(from, given) as f64).sqrt();
    let mut s = 0.0;
    while s <= len {
        let p = along_line(w, given, from, s, 0.0);
        if covered(p, margin) <= 0.0 {
            return Some(p);
        }
        s += 50.0;
    }
    Some(from)
}

/// The goal lies within a known finished tower's reach + `bar.mo_form_fort_pad_elmos`, or
/// `bar.mo_form_nest_n` known finished towers stand within `bar.mo_form_nest_elmos` of it (a frame built under
/// `bar.mo_reach_cut_built` does not count). A formation is needed only for a push into a fortified position; over open
/// ground lining the units up only costs time.
fn fortified_at(w: &crate::world::World, goal: Option<(i64, i64)>) -> bool {
    let Some(g) = goal else {
        return false;
    };
    let pad = w.bar_param("bar.mo_form_fort_pad_elmos", 300.0);
    let nest_r = w.bar_param("bar.mo_form_nest_elmos", 800.0);
    let nest_n = w.bar_param("bar.mo_form_nest_n", 2.0);
    let built = w.bar_param("bar.mo_reach_cut_built", 0.9);
    let mut near = 0.0;
    for (at, t) in known_towers(w, built) {
        let d = (d2(g, at) as f64).sqrt();
        if d <= t.def.ground_range + pad {
            return true;
        }
        if d <= nest_r {
            near += 1.0;
        }
    }
    near >= nest_n
}

/// (`bar.mo_reach_cut_mobile_range`) The known long-ranged enemy mobiles that a goal's cut reckons with like towers:
/// armed, ground range at least `bar.mo_reach_cut_mobile_range` (0: none), seen within `bar.mo_reach_cut_mobile_s`;
/// each with its place, range and metal.
fn long_mobiles(w: &crate::world::World) -> Vec<((i64, i64), f64, f64)> {
    let min_r = w.bar_param("bar.mo_reach_cut_mobile_range", 0.0);
    if min_r <= 0.0 {
        return Vec::new();
    }
    let keep = w.bar_param("bar.mo_reach_cut_mobile_s", 180.0).round() as i64;
    w.enemies
        .values()
        .filter_map(|m| {
            let t = w.types.get(m.ty?)?;
            if t.def.speed <= 0.0
                || t.def.ground_range < min_r
                || t.def.dps <= 0.0
                || w.now - m.seen > keep
            {
                return None;
            }
            Some(((m.x, m.z), t.def.ground_range, t.def.metal))
        })
        .collect()
}

/// The rally of a new trade order (fight or attack): where its units' median stands more than
/// `bar.mo_gather_min_elmos` from the goal and fewer than `bar.mo_gather_share` of them within `bar.mo_gather_elmos` of
/// it, the point `bar.mo_gather_back_elmos` from the goal toward the median (out of most reaches at the goal). None
/// otherwise. Without a rally each unit takes its own way and speed to the goal, and many are absent when the fight
/// starts.
fn rally_for(
    w: &crate::world::World,
    action: &str,
    posture: i64,
    units: &[i64],
    goal: Option<(i64, i64)>,
) -> Option<(i64, i64)> {
    if posture != POSTURE_TRADE || !matches!(action, "fight" | "attack") {
        return None;
    }
    let (g, m) = (goal?, w.median(units)?);
    let d = (d2(g, m) as f64).sqrt();
    if d <= w.bar_param("bar.mo_gather_min_elmos", 1400.0) {
        return None;
    }
    let near = count_near(w, units, m, w.bar_param("bar.mo_gather_elmos", 450.0));
    if near as f64 >= w.bar_param("bar.mo_gather_share", 0.8) * units.len() as f64 {
        return None;
    }
    let back = w.bar_param("bar.mo_gather_back_elmos", 1100.0).min(d);
    let k = back / d;
    Some((
        (g.0 as f64 + (m.0 - g.0) as f64 * k).round() as i64,
        (g.1 as f64 + (m.1 - g.1) as f64 * k).round() as i64,
    ))
}

/// A trade order's march from `from` (the rally the units gathered at, or their place) to the goal:
/// for `bar.mo_form_min_units` or more units whose way is longer than `bar.mo_march_min_elmos`, at the slowest unit's
/// speed times `bar.mo_march_speed_share`. None otherwise (a small group goes without).
fn march_for(
    w: &crate::world::World,
    units: &[i64],
    from: Option<(i64, i64)>,
    goal: Option<(i64, i64)>,
    now: i64,
) -> Option<March> {
    if (units.len() as f64) < w.bar_param("bar.mo_form_min_units", 4.0) {
        return None;
    }
    let (from, g) = (from?, goal?);
    if (d2(from, g) as f64).sqrt() <= w.bar_param("bar.mo_march_min_elmos", 600.0) {
        return None;
    }
    let slowest = units
        .iter()
        .map(|u| unit_speed(w, *u))
        .filter(|s| *s > 0.0)
        .fold(f64::INFINITY, f64::min);
    if !slowest.is_finite() {
        return None;
    }
    Some(March {
        from,
        since_s: now,
        speed: slowest * w.bar_param("bar.mo_march_speed_share", 0.9),
    })
}

/// A unit of ours chases: an armed enemy in sight stands within its ground range plus `engage`.
fn chasing(w: &crate::world::World, u: i64, engage: f64) -> bool {
    let Some(x) = w.units.get(&u) else {
        return false;
    };
    let reach = unit_range(w, u) + engage;
    let r2 = (reach * reach).round() as i64;
    w.enemies.values().any(|e| {
        e.seen == w.now
            && e.ty
                .and_then(|t| w.types.get(t))
                .is_some_and(|t| t.def.dps > 0.0 && t.def.ground_range > 0.0)
            && d2((e.x, e.z), (x.x, x.z)) <= r2
    })
}

/// The point a push's formation faces: the mean place of the nearest seen armed ground enemy within
/// `bar.mo_face_elmos` of the formation's anchor (the march's front point, or the goal after the march) and the seen
/// armed ground enemies within `bar.mo_face_group_elmos` of it. None: no such enemy (the formation faces the way to the
/// goal). Without it the brawlers stand toward the goal while the enemy comes from a flank.
fn facing(w: &crate::world::World, anchor: (i64, i64)) -> Option<(i64, i64)> {
    let armed = |e: &&crate::world::EnemyMem| {
        e.seen == w.now
            && e.ty
                .and_then(|t| w.types.get(t))
                .is_some_and(|t| t.def.dps > 0.0 && t.def.ground_range > 0.0 && !t.def.air)
    };
    let r = w.bar_param("bar.mo_face_elmos", 800.0);
    let r2 = (r * r).round() as i64;
    let first = w
        .enemies
        .values()
        .filter(armed)
        .map(|e| (d2((e.x, e.z), anchor), e.id, (e.x, e.z)))
        .filter(|(d, _, _)| *d <= r2)
        .min()?;
    let g = w.bar_param("bar.mo_face_group_elmos", 300.0);
    let g2 = (g * g).round() as i64;
    let group: Vec<(i64, i64)> = w
        .enemies
        .values()
        .filter(armed)
        .map(|e| (e.x, e.z))
        .filter(|p| d2(*p, first.2) <= g2)
        .collect();
    let n = group.len().max(1) as f64;
    let f = (
        (group.iter().map(|p| p.0 as f64).sum::<f64>() / n).round() as i64,
        (group.iter().map(|p| p.1 as f64).sum::<f64>() / n).round() as i64,
    );
    if (d2(f, anchor) as f64).sqrt() < w.bar_param("bar.mo_face_min_elmos", 100.0) {
        return None;
    }
    Some(f)
}

/// The leash and the join of a trade order, at a full think; the units whose order changed.
///
/// The leash (`bar.mo_leash_elmos`): a unit of the order that chases (an armed enemy in sight within its range plus
/// `bar.mo_leash_engage_elmos`) more than the leash off the order's way (the segment from its start to its goal, and
/// from the goal to the fight it joined) walks back to the nearest point of the way (a move), until it stands within
/// `bar.mo_leash_back_share` of the leash of it, or idle; then it gets the order again. Units that chase off the way
/// die one by one.
///
/// The join (`bar.mo_join_elmos`): an idle unit of the order, not marching, goes to the nearest fighter of ours within
/// the distance (farther than 150) that was hit in the last `bar.mo_join_hit_s` by an attacker in sight and within its
/// reach (a fight it can join, not blind fire); the join ends when it stands idle and no such fight is left within the
/// join distance of its place.
fn leash_and_join(
    w: &crate::world::World,
    o: &mut GroupOrder,
    goal: Option<(i64, i64)>,
    now: i64,
    lines: &mut Vec<Value>,
    name: &str,
) -> Vec<i64> {
    let mut changed = Vec::new();
    let Some(g) = goal else {
        return changed;
    };
    let from = o.march.as_ref().map(|m| m.from).or(o.origin).unwrap_or(g);
    let leash = w.bar_param("bar.mo_leash_elmos", 0.0);
    if leash > 0.0 {
        let back = leash * w.bar_param("bar.mo_leash_back_share", 0.5);
        let engage = w.bar_param("bar.mo_leash_engage_elmos", 300.0);
        let mut out = Vec::new();
        for u in o.units.clone() {
            let Some(x) = w.units.get(&u) else {
                continue;
            };
            let p = (x.x, x.z);
            let (mut q, mut d) = on_segment(p, from, g);
            if let Some(j) = o.joined.get(&u) {
                let (q2, dj) = on_segment(p, g, *j);
                if dj < d {
                    (q, d) = (q2, dj);
                }
            }
            if o.leashed.contains_key(&u) {
                if d <= back || x.idle {
                    o.leashed.remove(&u);
                    changed.push(u);
                }
            } else if d > leash && !x.idle && chasing(w, u, engage) {
                o.leashed.insert(u, q);
                changed.push(u);
                out.push(u);
            }
        }
        if !out.is_empty() {
            lines.push(
                json!({"t": "model", "ev": "order_leash", "name": name, "now": now, "units": out}),
            );
        }
    }
    let join = w.bar_param("bar.mo_join_elmos", 0.0);
    if join > 0.0 {
        let window = (w.bar_param("bar.mo_join_hit_s", 6.0) * 30.0).round() as i64;
        let fighting: Vec<(i64, i64)> = w
            .units
            .values()
            .filter(|y| y.done && w.types.get(y.ty).is_some_and(|t| t.class == Class::Combat))
            .filter(|y| {
                w.hits.get(&y.id).is_some_and(|h| {
                    h.frame >= w.frame - window
                        && h.attacker_at.is_some()
                        && h.outranged_frame.is_none_or(|f| f < w.frame - window)
                })
            })
            .map(|y| (y.x, y.z))
            .collect();
        let j2 = (join * join).round() as i64;
        let mut sent = Vec::new();
        for u in o.units.clone() {
            if o.leashed.contains_key(&u) {
                continue;
            }
            let Some(x) = w.units.get(&u) else {
                continue;
            };
            let p = (x.x, x.z);
            if let Some(j) = o.joined.get(&u).copied() {
                if x.idle && !fighting.iter().any(|f| d2(*f, j) <= j2) {
                    o.joined.remove(&u);
                    changed.push(u);
                }
                continue;
            }
            if !x.idle || o.march.is_some() {
                continue;
            }
            let best = fighting
                .iter()
                .map(|f| (d2(*f, p), *f))
                .filter(|(dd, _)| *dd <= j2 && *dd > 150 * 150)
                .min();
            if let Some((_, f)) = best {
                o.joined.insert(u, f);
                changed.push(u);
                sent.push(u);
            }
        }
        if !sent.is_empty() {
            lines.push(
                json!({"t": "model", "ev": "order_join", "name": name, "now": now, "units": sent}),
            );
        }
    }
    changed
}

impl GroupOrder {
    pub fn to_json(&self, now: i64) -> Value {
        let mut v = json!({"name": self.name, "action": self.action, "units": self.units, "points": self.points,
               "target": self.target, "since_s": self.since_s, "left_s": (self.until_s - now).max(0), "why": self.why});
        if let Some(r) = self.rally {
            v["rally"] = json!([r.0, r.1]);
        }
        // the order took the units the texts held
        if self.take {
            v["take"] = json!(true);
        }
        // the posture, so the runner's digest tells the held trade orders from the ones that end on arriving
        v["posture"] = json!(if self.posture == POSTURE_TRADE {
            "trade"
        } else {
            "survive"
        });
        // the order's progress as the runner reads it: when it stood at its goal, when its target was gone (the order
        // holds on until its time or a release), the march's front, the formation's ranks
        if let Some(s) = self.reached_s {
            v["reached_s"] = json!(s);
        }
        // the goal cut back to the known towers' reach
        if let Some(c) = self.cut {
            v["cut"] = json!([c.0, c.1]);
        }
        if let Some(s) = self.target_gone_s {
            v["target_gone_s"] = json!(s);
        }
        if let Some(m) = &self.march {
            v["march"] = json!({"from": [m.from.0, m.from.1], "since_s": m.since_s, "speed": round1(m.speed)});
        }
        if !self.slots.is_empty() {
            let deep = self.slots.values().filter(|s| s.0 > 0.0).count();
            v["formation"] = json!({"front": self.slots.len() - deep, "behind": deep});
        }
        if !self.joined.is_empty() {
            v["joined"] = json!(self.joined.keys().collect::<Vec<_>>());
        }
        // a trade order over open ground walks free: no formation, no march
        if self.trades() && !self.fortified {
            v["walks_free"] = json!(true);
        }
        v
    }

    /// Is it a trade order of the kind that marches, holds, leashes and joins (a fight or an attack)?
    fn trades(&self) -> bool {
        self.posture == POSTURE_TRADE && matches!(self.action.as_str(), "fight" | "attack")
    }

    /// Do its units' places move, so a unit is sent again when its place moved `bar.mo_march_resend_elmos`: on the
    /// march (the front walks), and a fight's formation at its goal (it turns to face an enemy group that comes near).
    fn slot_moves(&self) -> bool {
        self.march.is_some() || self.action == "fight" && !self.slots.is_empty()
    }

    /// The march's front: how far it has walked from its start toward the goal and the way's length (no march or no
    /// goal: none).
    fn front(&self, w: &crate::world::World) -> Option<((i64, i64), (i64, i64), f64, f64)> {
        let m = self.march.as_ref()?;
        let g = self.goal(w)?;
        let len = (d2(m.from, g) as f64).sqrt();
        let walked = (m.speed * (self.now_s - m.since_s).max(0) as f64).min(len);
        Some((m.from, g, walked, len))
    }

    /// The point unit `u` is sent to by the march or the formation: on the march its place `bar.mo_march_lead_elmos`
    /// ahead of the front (its depth behind, its offset across); after the march, in a fight, its place at the goal
    /// (its depth short of it toward the way's start, its offset across). None: the plain order.
    fn slot_point(&self, u: i64, w: &crate::world::World) -> Option<(i64, i64)> {
        let (depth, side) = self.slots.get(&u).copied().unwrap_or((0.0, 0.0));
        if let Some((from, g, walked, len)) = self.front(w) {
            let lead = w.bar_param("bar.mo_march_lead_elmos", 250.0);
            let at = (walked + lead).min(len);
            // a seen enemy group near the front: the formation faces it
            if self.slots.contains_key(&u) {
                let anchor = along_line(w, from, g, at.clamp(0.0, len), 0.0);
                if let Some(f) = facing(w, anchor) {
                    return Some(along_line(w, anchor, f, -depth, side));
                }
            }
            return Some(along_line(w, from, g, (at - depth).clamp(0.0, len), side));
        }
        if self.action == "fight" && self.slots.contains_key(&u) {
            let g = self.goal(w)?;
            if let Some(f) = facing(w, g) {
                return Some(along_line(w, g, f, -depth, side));
            }
            let from = self.origin?;
            let len = (d2(from, g) as f64).sqrt();
            if len <= 0.0 {
                return None;
            }
            return Some(along_line(w, from, g, (len - depth).clamp(0.0, len), side));
        }
        None
    }

    /// The bridge orders that give the order to unit `u` (a scout's waypoints after the first are queued).
    pub fn orders_for(&self, u: i64, w: &crate::world::World) -> Vec<Order> {
        let mk =
            |cmd: &'static str, at: Option<(i64, i64)>, target: Option<i64>, queue: bool| Order {
                unit: u,
                cmd,
                at,
                target,
                queue,
                ..Order::default()
            };
        // gathering at the rally first; not a unit that already stands nearer the goal than the rally (it takes the order
        // itself)
        if let Some(r) = self.rally {
            if !past_rally(w, u, r, self.goal(w)) {
                return vec![mk("move", Some(r), None, false)];
            }
        }
        // back onto the way (the leash), to a fight of ours near it (the join), its march or formation place
        if let Some(p) = self.leashed.get(&u) {
            return vec![mk("move", Some(*p), None, false)];
        }
        if let Some(p) = self.joined.get(&u) {
            return vec![mk("fight", Some(*p), None, false)];
        }
        if let Some(p) = self.slot_point(u, w) {
            return vec![mk("fight", Some(p), None, false)];
        }
        match self.action.as_str() {
            "move" | "retreat" => vec![mk("move", self.points.first().copied(), None, false)],
            // a fight's goal cut back to the towers' reach
            "fight" => vec![mk(
                "fight",
                self.cut.or(self.points.first().copied()),
                None,
                false,
            )],
            "scout" => self
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| mk("move", Some(*p), None, i > 0))
                .collect(),
            // an attack whose target stands in towers' reach it does not outweigh fights at the
            // reach's edge
            "attack" if self.cut.is_some() => vec![mk("fight", self.cut, None, false)],
            "attack" => {
                let t = self.target.and_then(|t| w.enemies.get(&t));
                match t {
                    Some(e) if e.seen == w.now => vec![mk("attack", None, Some(e.id), false)],
                    Some(e) => vec![mk("fight", Some((e.x, e.z)), None, false)],
                    // the target is gone: the order holds its last place
                    None => match self.last_goal {
                        Some(p) if self.target_gone_s.is_some() => {
                            vec![mk("fight", Some(p), None, false)]
                        }
                        _ => Vec::new(),
                    },
                }
            }
            // A hold keeps the group at its place (the units' median when it was ordered) and engages what comes into
            // reach (a fight to that place), as a player holds ground: a stop would leave its units idle while an enemy
            // destroys something beside them.
            _ => match self.points.first() {
                Some(p) => vec![mk("fight", Some(*p), None, false)],
                None => vec![mk("stop", None, None, false)],
            },
        }
    }

    /// The point a unit should stand near (a scout's last waypoint, an attack's target where it is known).
    fn goal(&self, w: &crate::world::World) -> Option<(i64, i64)> {
        // the goal cut back to the towers' reach
        if self.cut.is_some() {
            return self.cut;
        }
        self.given_goal(w)
    }

    /// The goal as the model gave it (an attack's target where it is known, else its last place once gone).
    fn given_goal(&self, w: &crate::world::World) -> Option<(i64, i64)> {
        match self.action.as_str() {
            "attack" => self
                .target
                .and_then(|t| w.enemies.get(&t))
                .map(|e| (e.x, e.z))
                .or(if self.target_gone_s.is_some() {
                    self.last_goal
                } else {
                    None
                }),
            _ => self.points.last().copied(),
        }
    }
}

/// The squared distance of two places.
fn d2(a: (i64, i64), b: (i64, i64)) -> i64 {
    (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)
}

pub struct ModelLink {
    out: Option<Box<dyn Write + Send>>,
    rx: Receiver<Option<String>>,
    pub cfg: Config,
    sources: Vec<Source>,
    pub base: BTreeMap<String, f64>,
    /// Keys never set, with the reason (the host's own, the loops' cycles).
    pub fixed: BTreeMap<String, String>,
    pub overrides: BTreeMap<String, Override>,
    pub next_at: i64,
    pub turn: u64,
    pub attached: bool,
    pub tally: Tally,
    /// The texts' marks in force, from the think records: fact -> (its arguments as shown -> until, in thinks).
    pub marks: BTreeMap<String, BTreeMap<String, i64>>,
    /// Counts for the trace's `stats` line.
    pub sets: u64,
    pub refused: u64,
    pub late: u64,
    pub held_ms: f64,
    /// (live) The group orders in force by name, the last order's number, the bridge orders to send next (at the next
    /// think, or at once while the game stands), the last full think's record (a requested turn's digest), the turn
    /// running (its number and wall start), the unit types the runner has been sent, counts.
    pub orders: BTreeMap<String, GroupOrder>,
    pub order_seq: u64,
    pub out_orders: Vec<Order>,
    pub last_rec: Value,
    pub open_turn: Option<(u64, Instant)>,
    types_sent: std::collections::BTreeSet<usize>,
    pub group_orders: u64,
    pub bridge_orders: u64,
    /// The bridge lines received so far (main.rs counts them): the place of each runner line in the bridge stream, for
    /// `--model-inlog` and `--model-replay`.
    pub bridge_n: u64,
    /// The bridge plays in lockstep (its hello): the model's orders then wait for the next state's answer instead of
    /// going out as an orders line of their own while no state comes, so every order lands at a frame the game alone
    /// decides, and a re-simulation gives it at the same frame.
    pub lockstep: bool,
    /// `--model-inlog`: every runner line the link handles, with its place (`InEntry`).
    inlog: Option<Box<dyn Write + Send>>,
    /// `--model-replay`: a recorded game's runner lines, fed at their places until the switch (`replay_to_frame`);
    /// meanwhile the live runner's own lines are dropped and only `obs` reaches it.
    replay: std::collections::VecDeque<InEntry>,
    pub replaying: bool,
    pub replay_to_frame: Option<i64>,
    pub replayed: u64,
    pub dropped_live: u64,
    /// When each unit went back from a model order to the texts' escort or strike: the model's
    /// orders skip it for `bar.mo_yield_keep_s`.
    pub yielded_at: BTreeMap<i64, i64>,
    /// What took each of those units back (the texts' form, or the step-outs), for the order's answer and the digest.
    pub yielded_why: BTreeMap<i64, String>,
    /// (`--edit-live`) The live edits' editor (edits.rs): without it an edit is refused.
    pub editor: Option<crate::edits::Editor>,
}

/// One runner line and its place in the bridge stream: `n` bridge lines had been received, and it was handled while no
/// line came (`idle`, before line n + 1) or before the full think of line n (`think`).
#[derive(Debug, Clone, PartialEq)]
pub struct InEntry {
    pub n: u64,
    pub at: String,
    pub line: String,
}

impl InEntry {
    /// The order of places: the think of line n, then the wait after it, then the think of line n + 1.
    pub fn key(n: u64, at: &str) -> u64 {
        2 * n + u64::from(at == "idle")
    }

    pub fn to_json(&self) -> Value {
        json!({"n": self.n, "at": self.at, "line": self.line})
    }
}

/// An inlog's entries (one JSON object a line: n, at, line), in order; lines that do not parse are reported.
pub fn read_inlog(text: &str) -> Result<Vec<InEntry>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        let v: Value =
            serde_json::from_str(raw).map_err(|e| format!("inlog line {}: {e}", i + 1))?;
        let (Some(n), Some(at), Some(line)) =
            (v["n"].as_u64(), v["at"].as_str(), v["line"].as_str())
        else {
            return Err(format!("inlog line {}: needs n, at and line", i + 1));
        };
        if at != "idle" && at != "think" {
            return Err(format!("inlog line {}: at must be idle or think", i + 1));
        }
        out.push(InEntry {
            n,
            at: at.to_string(),
            line: line.to_string(),
        });
    }
    Ok(out)
}

/// The keys the model may not set: the host's own (read once, at the start) and every loop's cycle.
pub fn fixed_keys(rt: &Runtime) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for k in rt.program.params.keys() {
        if k.starts_with("host.") {
            out.insert(
                k.clone(),
                "a host parameter, read once at the start".to_string(),
            );
        }
    }
    if let Some(tree) = &rt.program.tree {
        for l in &tree.loops {
            out.insert(
                l.cycle.clone(),
                format!("the cycle of loop {}, read once at the start", l.name),
            );
        }
    }
    out
}

/// What one order's think decided (`think_order`).
struct OrderThink {
    /// Why the order is over.
    end: Option<&'static str>,
    /// The units that get it again.
    again: Vec<i64>,
    goal: Option<(i64, i64)>,
    units: Vec<i64>,
    /// Where a scout order lost a unit.
    scout_lost: Option<(i64, i64)>,
    /// The idle units the texts get back.
    released: Vec<i64>,
    /// Its units stood under fire they could not answer.
    blind_back: bool,
    /// The rally ended: all go in.
    go_in: bool,
}

/// One order after a full think: its units still ours, its goal, its end and the units that get it again.
fn think_order(
    o: &mut GroupOrder,
    w: &World,
    name: &str,
    now: i64,
    lines: &mut Vec<Value>,
) -> OrderThink {
    let r2 = ARRIVED_ELMOS * ARRIVED_ELMOS;
    let gone: Vec<i64> = o
        .units
        .iter()
        .copied()
        .filter(|u| !w.units.contains_key(u))
        .collect();
    o.lost_ids.extend(gone);
    o.units.retain(|u| w.units.contains_key(u));
    o.now_s = now;
    let hold = o.trades();
    let go_in = rally_step(o, w, name, now, lines);
    // an attack whose target is gone holds its last place
    let target_alive = o.action != "attack" || o.target.is_some_and(|t| w.enemies.contains_key(&t));
    if hold && !target_alive && o.target_gone_s.is_none() {
        o.target_gone_s = Some(now);
        lines.push(
            json!({"t": "model", "ev": "order_target_gone", "name": name, "now": now,
                          "at": o.last_goal.map(|g| json!([g.0, g.1]))}),
        );
    }
    // the goal cut back to the known towers' reach it does not outweigh, decided again
    // every think (a tower seen on the way cuts it; one killed or outweighed frees it)
    let mut cut_changed = false;
    let cut_hold = o.action == "hold";
    if (o.trades() || cut_hold) && o.rally.is_none() {
        let new_cut = o.given_goal(w).and_then(|g| reach_cut(w, o, g));
        let step2 = w
            .bar_param("bar.mo_march_resend_elmos", 150.0)
            .powi(2)
            .round() as i64;
        let moved = match (o.cut, new_cut) {
            (None, None) => false,
            (Some(a), Some(b)) => d2(a, b) >= step2,
            _ => true,
        };
        if moved {
            o.cut = new_cut;
            cut_changed = true;
            lines.push(
                json!({"t": "model", "ev": "order_cut", "name": name, "now": now,
                              "at": new_cut.map(|g| json!([g.0, g.1]))}),
            );
        }
    }
    let given = o.given_goal(w);
    if given.is_some() {
        o.last_goal = given;
    }
    let goal = o.goal(w);
    // the march ends when its front reaches the goal: every unit to its place there
    let mut marched = false;
    if let Some((_, _, walked, len)) = o.front(w) {
        if walked >= len {
            o.march = None;
            o.marched_s = Some(now);
            marched = true;
            lines.push(json!({"t": "model", "ev": "order_marched", "name": name, "now": now}));
        }
    }
    let near = |u: &i64| {
        goal.zip(w.units.get(u))
            .is_some_and(|(g, x)| d2((x.x, x.z), g) <= r2)
    };
    // a held order's unit standing at its formation place counts as there (else
    // long-range units idling at their places behind the goal delay "reached" and no turn comes)
    let by_slot = hold && o.march.is_none();
    let there = |u: &i64| {
        near(u)
            || by_slot
                && o.slot_point(*u, w)
                    .zip(w.units.get(u))
                    .is_some_and(|(p, x)| d2((x.x, x.z), p) <= r2)
    };
    let arrived = !o.units.is_empty()
        && (o.units.iter().filter(|u| there(u)).count() as f64)
            >= ARRIVED_SHARE * o.units.len() as f64;
    if hold && arrived && o.reached_s.is_none() {
        o.reached_s = Some(now);
        lines.push(json!({"t": "model", "ev": "order_reached", "name": name, "now": now}));
    }
    let released = if hold {
        release_idle(o, w, name, now, lines)
    } else {
        Vec::new()
    };
    // (`bar.mo_hold_blind_health`) an order at its goal (a hold at once), or whose march ended, ends when its units
    // there lost that much health in the last `bar.mo_hold_blind_s` to fire they could not answer and none
    // of them has an armed enemy in view in its reach (measured at the goal and at the units' median): its
    // units go back to the texts, whose fire-we-cannot-answer rule decides, because standing at their
    // places under unseen fire they would only die there.
    let blind_min = w.bar_param("bar.mo_hold_blind_health", 0.0);
    let blind_s = w.bar_param("bar.mo_hold_blind_s", 6.0);
    let settled = o.reached_s.is_some()
        || o.marched_s.is_some() && o.march.is_none()
        || !hold && (o.action == "hold" || arrived);
    let here = w.median(&o.units);
    let nibbled = blind_min > 0.0
        && settled
        && [goal, here]
            .iter()
            .flatten()
            .any(|p| w.blind_fire_near(*p, 400_000, blind_s) >= blind_min)
        && !o.units.iter().any(|u| chasing(w, *u, 60.0));
    // (`bar.mo_gone_end_s`) an attack whose target was not seen (in sight or on radar) for that long ends:
    // without this it walks its units one by one to the target's last place
    let gone_end_s = w.bar_param("bar.mo_gone_end_s", 0.0);
    let left_sight = gone_end_s > 0.0
        && o.action == "attack"
        && o.target.is_some_and(|t| {
            // counted from the order's start too: the model may attack a target it remembers
            let seen = w
                .enemies
                .get(&t)
                .map_or(o.since_s, |e| e.seen.max(o.since_s));
            (now - seen) as f64 >= gone_end_s
        });
    // a scout order that lost a unit ends: the others step back from the place
    let scout_lost: Option<(i64, i64)> = if o.action == "scout" {
        w.losses
            .iter()
            .rev()
            .find(|(f, _, _, id)| *f >= o.since_s * w.fps.max(1) && o.lost_ids.contains(id))
            .map(|x| x.1)
    } else {
        None
    };
    let end = if o.units.is_empty() && !released.is_empty() {
        Some("its units stood idle with no enemy near: released to the texts")
    } else if o.units.is_empty() {
        Some("no unit of it left")
    } else if now >= o.until_s {
        Some("its time to live is over")
    } else if scout_lost.is_some() {
        Some("a unit of it was lost: the others step back from that place")
    } else if left_sight {
        Some("its target left sight")
    } else if nibbled {
        Some("its goal reached, under fire it cannot answer")
    } else if matches!(o.action.as_str(), "move" | "fight" | "scout") && arrived && !hold {
        Some("arrived")
    } else if !target_alive && !hold {
        Some("its target is gone")
    } else if !target_alive && goal.is_none() {
        Some("its target is gone, its place unknown")
    } else {
        None
    };
    // the leash and the join: who walks back onto the way, who goes to a fight near it
    let mut changed: Vec<i64> = Vec::new();
    if end.is_none() && o.trades() && o.rally.is_none() {
        changed = leash_and_join(w, o, goal, now, lines, name);
    }
    let again: Vec<i64> = o
        .units
        .iter()
        .copied()
        .filter(|u| {
            if w.micro_holds.contains_key(u) {
                return false;
            }
            go_in
                || marched
                || cut_changed
                || changed.contains(u)
                || needs_order(o, w, u, goal, now)
        })
        .collect();
    for u in o.units.clone() {
        if w.micro_holds.contains_key(&u) {
            o.waiting.insert(u);
        }
    }
    OrderThink {
        end,
        again,
        goal,
        units: o.units.clone(),
        scout_lost,
        released,
        blind_back: nibbled,
        go_in,
    }
}

/// the rally ends once the units stand together there, or at its time: all go in
fn rally_step(o: &mut GroupOrder, w: &World, name: &str, now: i64, lines: &mut Vec<Value>) -> bool {
    let mut go_in = false;
    if let Some(r) = o.rally {
        // a unit past the rally counts as gathered
        let g = o.goal(w);
        let ge = w.bar_param("bar.mo_gather_elmos", 450.0);
        let ge2 = (ge * ge).round() as i64;
        let there = o
            .units
            .iter()
            .filter(|u| {
                w.units.get(u).is_some_and(|x| d2((x.x, x.z), r) <= ge2) || past_rally(w, **u, r, g)
            })
            .count();
        if there as f64 >= w.bar_param("bar.mo_gather_share", 0.8) * o.units.len() as f64
            || now >= o.rally_until_s
        {
            o.rally = None;
            go_in = true;
            // from the rally the way starts there, and the march leaves it together
            o.origin = Some(r);
            // decided again at the go-in: the formation and the march only toward
            // a fortified place (or an assault)
            if !o.assault {
                o.fortified = fortified_at(w, o.goal(w));
                if o.fortified && o.slots.is_empty() {
                    o.slots = formation(w, &o.units);
                }
            }
            o.march = if o.fortified {
                march_for(w, &o.units, Some(r), o.goal(w), now)
            } else {
                None
            };
            if o.march.is_some() {
                lines.push(json!({"t": "model", "ev": "order_march", "name": name, "now": now,
                                  "from": [r.0, r.1], "speed": round1(o.march.as_ref().expect("set").speed)}));
            }
        }
    }
    go_in
}

/// (`bar.mo_held_release_s`) a held trade order's unit that stood idle that long with no armed enemy
/// seen within `bar.mo_release_enemy_elmos` in the last `bar.mo_release_seen_s` goes back to the texts
/// (their centre reserve): a large group must not stand idle for long
fn release_idle(
    o: &mut GroupOrder,
    w: &World,
    name: &str,
    now: i64,
    lines: &mut Vec<Value>,
) -> Vec<i64> {
    let release_s = w.bar_param("bar.mo_held_release_s", 0.0);
    let mut released: Vec<i64> = Vec::new();
    if release_s > 0.0 {
        let r_rel = w.bar_param("bar.mo_release_enemy_elmos", 1500.0);
        let r2_rel = (r_rel * r_rel).round() as i64;
        let seen_s = w.bar_param("bar.mo_release_seen_s", 10.0).round() as i64;
        for u in o.units.clone() {
            let Some(x) = w.units.get(&u) else {
                continue;
            };
            let quiet = x.idle
                && !w.enemies.values().any(|e| {
                    now - e.seen <= seen_s
                        && e.ty
                            .and_then(|t| w.types.get(t))
                            .is_some_and(|t| t.def.dps > 0.0)
                        && d2((e.x, e.z), (x.x, x.z)) <= r2_rel
                });
            if quiet {
                let since = *o.idle_since.entry(u).or_insert(now);
                if (now - since) as f64 >= release_s {
                    released.push(u);
                }
            } else {
                o.idle_since.remove(&u);
            }
        }
        if !released.is_empty() {
            o.units.retain(|u| !released.contains(u));
            for u in &released {
                o.idle_since.remove(u);
            }
            lines.push(
                json!({"t": "model", "ev": "order_release", "name": name, "now": now,
                              "units": released}),
            );
        }
    }
    released
}

/// Whether a unit of the order needs it sent again.
fn needs_order(o: &GroupOrder, w: &World, u: &i64, goal: Option<(i64, i64)>, now: i64) -> bool {
    let r2 = ARRIVED_ELMOS * ARRIVED_ELMOS;
    if o.waiting.contains(u) || !o.sent.contains_key(u) {
        return true;
    }
    let resend2 = w
        .bar_param("bar.mo_march_resend_elmos", 150.0)
        .powi(2)
        .round() as i64;
    let near = goal
        .zip(w.units.get(u))
        .is_some_and(|(g, x)| d2((x.x, x.z), g) <= r2);
    // on the march: again when its place moved on with the front
    if o.slot_moves() && !o.leashed.contains_key(u) && !o.joined.contains_key(u) {
        if let (Some(p), Some(s)) = (o.slot_point(*u, w), o.slot_sent.get(u)) {
            if d2(p, *s) >= resend2 {
                return true;
            }
        }
    }
    let idle = w.units.get(u).is_some_and(|x| x.idle);
    // a unit standing at its march or formation place is where it should be
    let at_slot = o
        .slot_point(*u, w)
        .zip(w.units.get(u))
        .is_some_and(|(p, x)| d2((x.x, x.z), p) <= r2);
    idle && now - o.sent.get(u).copied().unwrap_or(now) >= RESEND_S && !near && !at_slot
}

impl ModelLink {
    /// Connects to the runner and sends the hello. `sources` are the texts as loaded (the binding first), `rt` the
    /// runtime built from them.
    pub fn connect(
        cfg: Config,
        sources: Vec<Source>,
        rt: &Runtime,
        player: &str,
        texts_hash: &str,
        editor: Option<crate::edits::Editor>,
    ) -> Result<ModelLink, String> {
        let addr: SocketAddr = cfg
            .addr
            .parse()
            .map_err(|e| format!("--model {}: {e}", cfg.addr))?;
        if !addr.ip().is_loopback() {
            return Err(format!(
                "--model {}: the runner must listen on a loopback address",
                cfg.addr
            ));
        }
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
            .map_err(|e| format!("--model {}: {e}", cfg.addr))?;
        let _ = stream.set_nodelay(true);
        let read = stream.try_clone().map_err(|e| format!("model link: {e}"))?;
        let rx = spawn_reader(Box::new(read));
        let mut link = ModelLink::with(cfg, sources, rt, Box::new(stream), rx);
        link.editor = editor;
        let hello = link.hello(rt, player, texts_hash);
        link.send(&hello);
        Ok(link)
    }

    /// A link over any writer and a channel of the runner's lines (`None`: the link closed); the tests' way in.
    pub fn with(
        cfg: Config,
        sources: Vec<Source>,
        rt: &Runtime,
        out: Box<dyn Write + Send>,
        rx: Receiver<Option<String>>,
    ) -> ModelLink {
        let first = cfg.first_s.max(0);
        ModelLink {
            out: Some(out),
            rx,
            sources,
            base: rt.program.params.clone(),
            fixed: fixed_keys(rt),
            overrides: BTreeMap::new(),
            next_at: first,
            turn: 0,
            attached: true,
            tally: Tally::default(),
            marks: BTreeMap::new(),
            sets: 0,
            refused: 0,
            late: 0,
            held_ms: 0.0,
            orders: BTreeMap::new(),
            order_seq: 0,
            out_orders: Vec::new(),
            last_rec: Value::Null,
            open_turn: None,
            types_sent: Default::default(),
            group_orders: 0,
            bridge_orders: 0,
            bridge_n: 0,
            lockstep: false,
            inlog: None,
            replay: Default::default(),
            replaying: false,
            replay_to_frame: None,
            replayed: 0,
            dropped_live: 0,
            yielded_at: BTreeMap::new(),
            yielded_why: BTreeMap::new(),
            editor: None,
            cfg,
        }
    }

    /// One `edit` or `undo` of the runner (or of a replayed record) at place `(bridge_n, at)`: applied by the editor,
    /// the runner answered, the trace line pushed. An applied edit's texts and parameters become the link's own (its
    /// `set` values recompile them from now on); values whose keys the edit removed go.
    pub fn apply_edit(
        &mut self,
        rt: &mut Runtime,
        msg: &Value,
        raw: &str,
        at: &str,
        lines: &mut Vec<Value>,
    ) {
        let place = crate::edits::Place::of(rt, self.bridge_n, at);
        let Some(ed) = self.editor.as_mut() else {
            self.send(&json!({"v": 1, "type": "ack", "id": msg["id"], "edit_id": msg["edit_id"], "applied": false,
                               "reason": "this host takes no edits of the texts (it was started without --edit-live)"}));
            lines.push(json!({"t": "edit", "ev": "refused", "edit_id": msg["edit_id"], "n": place.n, "at": at,
                              "now": place.now, "think": place.think, "reason": "no --edit-live"}));
            return;
        };
        let over: BTreeMap<String, f64> = self
            .overrides
            .iter()
            .map(|(k, o)| (k.clone(), o.value))
            .collect();
        let out = crate::edits::apply_line(ed, rt, raw, &place, &over);
        if out.applied {
            self.sources = ed.sources.clone();
            self.base = runtime::read_params(&ed.params_text).unwrap_or_default();
            self.fixed = fixed_keys(rt);
            let base = &self.base;
            self.overrides.retain(|k, _| base.contains_key(k));
        }
        self.send(&out.ack);
        lines.push(out.line);
    }

    /// Why the texts keep unit `u` from a model group order at game second `now`, or None: a mark
    /// of the texts in force on it whose fact has `bar.mo_keep_mark_<fact>` above 0 (the escort `m_guarding`, a
    /// strike's `m_sfight`), or it went back to the texts within `bar.mo_yield_keep_s`. Without it the model's orders
    /// take the constructors' escorts and block the texts' strikes over and over.
    pub fn texts_keep(&self, w: &crate::world::World, u: i64, now: i64) -> Option<String> {
        self.texts_hold(w, u, now).map(|h| match h.kind {
            "handback" => format!(
                "it went back to the texts {}s ago (their escort or strike, or a tower's reach): it stays theirs",
                h.ago_s
            ),
            _ => format!("the texts keep it ({}: an escort or a strike)", h.by),
        })
    }

    /// What keeps unit `u` from a model group order at game second `now` (the hold `texts_keep` words): the hand-back
    /// lock (it went back to the texts within `bar.mo_yield_keep_s`; `by` says what took it back) or a mark of the
    /// texts whose fact has `bar.mo_keep_mark_<fact>` above 0 (`by` the fact), and how long it lasts (a mark the texts
    /// renew lasts longer).
    pub fn texts_hold(&self, w: &crate::world::World, u: i64, now: i64) -> Option<TextsHold> {
        if let Some(t) = self.yielded_at.get(&u) {
            let keep = w.bar_param("bar.mo_yield_keep_s", 60.0);
            if ((now - t) as f64) < keep {
                return Some(TextsHold {
                    kind: "handback",
                    by: self
                        .yielded_why
                        .get(&u)
                        .cloned()
                        .unwrap_or_else(|| "the texts".into()),
                    left_s: (keep.round() as i64 - (now - t)).max(0),
                    ago_s: now - t,
                });
            }
        }
        let key = json!([format!("unit {u}")]).to_string();
        self.marks
            .iter()
            .filter(|(fact, _)| w.bar_param(&format!("bar.mo_keep_mark_{fact}"), 0.0) > 0.0)
            .find_map(|(fact, m)| {
                m.get(&key)
                    .filter(|until| **until > now)
                    .map(|until| TextsHold {
                        kind: "mark",
                        by: fact.clone(),
                        left_s: until - now,
                        ago_s: 0,
                    })
            })
    }

    /// A constructor at work, which an order with `take` leaves at it: it builds (its `building`) or the front of its
    /// queue is a build or a repair. The job's word, or None.
    pub fn builder_at_work(w: &crate::world::World, u: i64) -> Option<&'static str> {
        let x = w.units.get(&u)?;
        if w.types.get(x.ty)?.class != Class::Constructor {
            return None;
        }
        let job = w.queues.get(&u).and_then(|q| q.first()).map(|j| j.cmd);
        if x.building > 0 || job == Some("build") {
            Some("build")
        } else if job == Some("repair") {
            Some("repair")
        } else {
            None
        }
    }

    /// The texts' holds on our units that a model order would skip, for the digest: per unit its holder (a mark's fact
    /// or the hand-back lock) and the seconds left, by unit id.
    pub fn held_by_texts(&self, w: &crate::world::World, now: i64) -> Value {
        let rows: Vec<Value> = w
            .units
            .values()
            .filter(|x| x.done)
            .filter(|x| {
                w.types
                    .get(x.ty)
                    .is_some_and(|t| matches!(t.class, Class::Combat | Class::Constructor))
            })
            .filter_map(|x| {
                self.texts_hold(w, x.id, now).map(|h| {
                    json!([
                        x.id,
                        if h.kind == "handback" {
                            "the hand-back lock".to_string()
                        } else {
                            h.by
                        },
                        h.left_s
                    ])
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// `--model-inlog`: from now on every runner line the link handles is written there with its place (one JSON object
    /// a line, flushed), so a re-simulation can feed it again (`start_replay`).
    pub fn set_inlog(&mut self, w: Box<dyn Write + Send>) {
        self.inlog = Some(w);
    }

    fn log_in(&mut self, at: &str, line: &str) {
        let n = self.bridge_n;
        let failed = match &mut self.inlog {
            Some(w) => {
                let e = InEntry {
                    n,
                    at: at.to_string(),
                    line: line.to_string(),
                };
                writeln!(w, "{}", e.to_json())
                    .and_then(|_| w.flush())
                    .is_err()
            }
            None => false,
        };
        if failed {
            self.inlog = None;
        }
    }

    /// `--model-replay`: a recorded game's runner lines are fed at their places (`replay_idle` when a bridge line
    /// arrives, `before_think`), until the first state at `to_frame` or later (`replay_due`, then `end_replay`);
    /// without `to_frame`, to the end. Meanwhile the live runner gets only the `obs` and its own lines are dropped, so
    /// the game up to the switch is the recorded one.
    pub fn start_replay(&mut self, entries: Vec<InEntry>, to_frame: Option<i64>) {
        self.replay = entries.into();
        self.replay_to_frame = to_frame;
        self.replaying = true;
    }

    /// The switch is due at this state's frame.
    pub fn replay_due(&self, frame: i64) -> bool {
        self.replaying && self.replay_to_frame.is_some_and(|f| frame >= f)
    }

    /// The runner lines recorded for the place `(bridge_n, at)` and before it, handled as the recorded game did. A
    /// recorded `detach` is not fed (it only stopped the obs; the live runner must keep them). The trace lines.
    fn feed(&mut self, rt: &mut Runtime, at: &str, now: i64, lines: &mut Vec<Value>) {
        let here = InEntry::key(self.bridge_n, at);
        while self
            .replay
            .front()
            .is_some_and(|e| InEntry::key(e.n, &e.at) <= here)
        {
            let e = self.replay.pop_front().expect("front");
            if InEntry::key(e.n, &e.at) < here {
                lines.push(
                    json!({"t": "model", "ev": "replay_late", "now": now, "entry": e.to_json(),
                                  "here": {"n": self.bridge_n, "at": at}}),
                );
            }
            self.replayed += 1;
            // the replayed game's own record holds them too (where they were handled), so it can be resumed in turn
            self.log_in(at, &e.line);
            let ask = parse_ask(&e.line);
            if matches!(ask, Ask::Detach(_)) {
                lines.push(
                    json!({"t": "model", "ev": "replay_skipped", "now": now, "line": e.line}),
                );
                continue;
            }
            if let Some(t) = self.handle(rt, ask, now, lines, at) {
                lines.push(json!({"t": "model", "ev": "done_late", "now": now, "turn": t}));
            }
        }
    }

    /// The live runner's lines while the replay runs: dropped (the recorded game's lines stand for them until the
    /// switch).
    fn drop_live(&mut self, now: i64, lines: &mut Vec<Value>) {
        while let Some(line) = self.next_line(now, lines) {
            self.dropped_live += 1;
            lines.push(
                json!({"t": "model", "ev": "dropped_before_switch", "now": now, "line": line}),
            );
        }
    }

    /// The runner's next line that has arrived; none left: `None`, a closed link noted.
    fn next_line(&mut self, now: i64, lines: &mut Vec<Value>) -> Option<String> {
        match self.rx.try_recv() {
            Ok(Some(line)) => Some(line),
            Ok(None) | Err(TryRecvError::Disconnected) => {
                if self.out.is_some() {
                    self.closed(now, lines);
                }
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    /// A bridge line has arrived (`bridge_n` lines before it): the recorded runner lines of the wait before it.
    pub fn replay_idle(&mut self, rt: &mut Runtime, now: i64) -> Vec<Value> {
        let mut lines = Vec::new();
        if self.replaying {
            self.feed(rt, "idle", now, &mut lines);
        }
        lines
    }

    /// The switch: the replay ends at the state of `frame` (before its think), the recorded lines still to come are
    /// dropped, a turn the recorded game had open is closed, and from here the live runner leads. The trace line.
    pub fn end_replay(&mut self, frame: i64, now: i64) -> Value {
        let left = self.replay.len();
        self.replay.clear();
        self.replaying = false;
        let open = self.open_turn.take().map(|(n, _)| n);
        if self.out.is_some() {
            self.attached = true;
        }
        json!({"t": "model", "ev": "replay_switch", "frame": frame, "now": now, "replayed": self.replayed,
               "dropped_recorded": left, "dropped_live": self.dropped_live, "closed_turn": open, "turn": self.turn,
               "overrides": self.overrides_json(now), "orders": self.orders_json(now)})
    }

    fn hello(&self, rt: &Runtime, player: &str, texts_hash: &str) -> Value {
        let mut h = json!({"v": 1, "type": "model_hello", "host": crate::HOST, "player": player, "texts_hash": texts_hash,
               "token": self.cfg.token, "every_s": self.cfg.every_s, "first_s": self.cfg.first_s,
               "hold_ms": self.cfg.hold_ms, "ttl_s": {"default": TTL_DEFAULT_S, "min": TTL_MIN_S, "max": TTL_MAX_S},
               "params": self.base, "fixed": self.fixed, "forms": rt.form_names, "loops": rt.tree_json()});
        if self.cfg.live {
            h["live"] = json!(true);
            h["safe_forms"] = json!(self.cfg.safe_forms);
            h["orders"] = json!({"actions": ACTIONS, "ttl_s": {"default": ORDER_TTL_DEFAULT_S, "min": ORDER_TTL_MIN_S,
                                 "max": ORDER_TTL_MAX_S}, "units_max": ORDER_UNITS_MAX, "points_max": ORDER_POINTS_MAX});
        }
        // the host takes live edits of its texts (`--edit-live`, edits.rs)
        if self.editor.is_some() {
            h["edit"] = json!(true);
        }
        h
    }

    /// The trace's header entry (the token left out).
    pub fn header(&self) -> Value {
        let mut h = json!({"addr": self.cfg.addr, "every_s": self.cfg.every_s, "first_s": self.cfg.first_s,
               "hold_ms": self.cfg.hold_ms, "fixed": self.fixed.len()});
        if self.cfg.live {
            h["live"] = json!(true);
            h["safe_forms"] = json!(self.cfg.safe_forms);
        }
        h
    }

    fn send(&mut self, v: &Value) {
        // while a recorded game's lines are replayed, the live runner gets only the obs (and the game's end): the
        // answers to the recorded lines (acks, turns, order ends) were the recorded runner's
        if self.replaying && v["type"] != "obs" && v["type"] != "bye" {
            return;
        }
        let failed = match &mut self.out {
            Some(w) => writeln!(w, "{v}").and_then(|_| w.flush()).is_err(),
            None => false,
        };
        if failed {
            self.out = None;
            self.attached = false;
        }
    }

    /// The parameters as the texts read them now: the file's, with the values in force over them.
    #[cfg(test)]
    pub fn params_now(&self) -> BTreeMap<String, f64> {
        let mut p = self.base.clone();
        for (k, o) in &self.overrides {
            p.insert(k.clone(), o.value);
        }
        p
    }

    /// Recompiles the texts with `next` in force and swaps the program; the time it took (ms).
    fn recompile(
        &self,
        rt: &mut Runtime,
        next: &BTreeMap<String, Override>,
    ) -> Result<f64, String> {
        let t0 = Instant::now();
        let mut p = self.base.clone();
        for (k, o) in next {
            p.insert(k.clone(), o.value);
        }
        let program = runtime::compile_with(&self.sources, &p).map_err(|e| e.join("; "))?;
        rt.swap_program(program)?;
        Ok(t0.elapsed().as_secs_f64() * 1000.0)
    }

    /// Applies one `set` at game second `now`: the ack for the runner and the trace line.
    pub fn apply_set(&mut self, rt: &mut Runtime, msg: &Value, now: i64) -> (Value, Value) {
        let id = msg["id"].clone();
        let ttl = msg["ttl_s"]
            .as_f64()
            .map_or(TTL_DEFAULT_S, |t| t.round() as i64)
            .clamp(TTL_MIN_S, TTL_MAX_S);
        let why = clip(msg["why"].as_str().unwrap_or(""), WHY_MAX);
        let mut next = self.overrides.clone();
        let mut applied: Vec<Value> = Vec::new();
        let mut refused: Vec<Value> = Vec::new();
        match msg["values"].as_object() {
            None => refused
                .push(json!({"key": null, "reason": "values must be an object of key: value"})),
            Some(values) if values.is_empty() => {
                refused.push(json!({"key": null, "reason": "no values"}))
            }
            Some(values) => {
                for (k, v) in values {
                    if let Some(why) = self.fixed.get(k) {
                        refused.push(json!({"key": k, "reason": why}));
                        continue;
                    }
                    if !self.base.contains_key(k) {
                        refused.push(json!({"key": k, "reason": "not a parameter of these texts"}));
                        continue;
                    }
                    let value = match v {
                        Value::String(s) if s == "auto" => {
                            next.remove(k);
                            applied.push(json!({"key": k, "value": "auto", "base": self.base[k]}));
                            continue;
                        }
                        Value::String(s) => match crate::kinds::Kinds::builtin().code(s) {
                            Some(c) => c as f64,
                            None => {
                                refused.push(json!({"key": k, "reason": format!("`{s}` names no kind of the binding")}));
                                continue;
                            }
                        },
                        Value::Number(n) => match n.as_f64().filter(|x| x.is_finite()) {
                            Some(x) => x,
                            None => {
                                refused.push(json!({"key": k, "reason": "not a finite number"}));
                                continue;
                            }
                        },
                        _ => {
                            refused.push(
                                json!({"key": k, "reason": "a number, a kind's name or \"auto\""}),
                            );
                            continue;
                        }
                    };
                    next.insert(
                        k.clone(),
                        Override {
                            value,
                            shown: v.clone(),
                            until_s: now + ttl,
                            since_s: now,
                            why: why.clone(),
                        },
                    );
                    applied.push(
                        json!({"key": k, "value": v, "base": self.base[k], "until_s": now + ttl}),
                    );
                }
            }
        }
        let mut compile_ms = Value::Null;
        if !applied.is_empty() {
            match self.recompile(rt, &next) {
                Ok(ms) => {
                    self.overrides = next;
                    compile_ms = json!(round1(ms));
                }
                Err(e) => {
                    let reason: String = format!("the texts refused the values: {e}")
                        .chars()
                        .take(600)
                        .collect();
                    for a in applied.drain(..) {
                        refused.push(json!({"key": a["key"], "reason": reason}));
                    }
                }
            }
        }
        self.sets += 1;
        self.refused += refused.len() as u64;
        let overrides = self.overrides_json(now);
        let ack = json!({"v": 1, "type": "ack", "id": id, "now": now, "applied": applied, "refused": refused,
                         "overrides": overrides, "compile_ms": compile_ms});
        let line = json!({"t": "model", "ev": "set", "turn": self.turn, "now": now, "id": msg["id"],
                          "ttl_s": ttl, "why": why, "applied": ack["applied"], "refused": ack["refused"],
                          "compile_ms": compile_ms});
        (ack, line)
    }

    pub fn overrides_json(&self, now: i64) -> Value {
        Value::Array(
            self.overrides
                .iter()
                .map(|(k, o)| {
                    json!({"key": k, "value": o.shown, "base": self.base.get(k), "left_s": (o.until_s - now).max(0),
                           "since_s": o.since_s, "why": o.why})
                })
                .collect(),
        )
    }

    fn handle(
        &mut self,
        rt: &mut Runtime,
        ask: Ask,
        now: i64,
        lines: &mut Vec<Value>,
        at: &str,
    ) -> Option<u64> {
        match ask {
            Ask::Edit(msg, raw) => self.apply_edit(rt, &msg, &raw, at, lines),
            // Live: a done ends the running turn; nothing waits for it.
            Ask::Done(t) if self.cfg.live => {
                let ms = match self.open_turn {
                    Some((n, t0)) if n == t => {
                        self.open_turn = None;
                        let ms = t0.elapsed().as_secs_f64() * 1000.0;
                        self.held_ms += ms;
                        Value::from(round1(ms))
                    }
                    _ => Value::Null,
                };
                lines.push(
                    json!({"t": "model", "ev": "turn_done", "turn": t, "now": now, "wall_ms": ms}),
                );
            }
            Ask::Done(t) => return Some(t),
            Ask::TurnRequest(reason) => self.request_turn(rt, &reason, now, lines),
            Ask::Order(msg) => {
                let (ack, line) = self.apply_order(rt, &msg, now);
                self.send(&ack);
                lines.push(line);
            }
            Ask::Release(msg) => {
                let name = msg["name"].as_str().unwrap_or("").to_string();
                let found = self.orders.contains_key(&name);
                if found {
                    self.end_order(rt, &name, "released by the model", now, lines);
                }
                self.send(
                    &json!({"v": 1, "type": "ack", "id": msg["id"], "released": found, "name": name,
                                  "orders": self.orders_json(now)}),
                );
            }
            Ask::Set(msg) => {
                let (ack, line) = self.apply_set(rt, &msg, now);
                self.send(&ack);
                lines.push(line);
            }
            Ask::Detach(reason) => {
                self.attached = false;
                lines.push(json!({"t": "model", "ev": "detach", "now": now, "reason": reason}));
            }
            Ask::Other(t) => {
                lines.push(json!({"t": "model", "ev": "ignored", "now": now, "message": t}))
            }
        }
        None
    }

    fn closed(&mut self, now: i64, lines: &mut Vec<Value>) {
        if self.attached || self.out.is_some() {
            lines.push(json!({"t": "model", "ev": "closed", "now": now}));
        }
        self.attached = false;
        self.out = None;
    }

    /// Before a full think at game second `now`: the runner's messages that came meanwhile (a `set` after its turn's
    /// hold), then the values whose time is up. The trace lines.
    pub fn before_think(&mut self, rt: &mut Runtime, now: i64) -> Vec<Value> {
        let mut lines = Vec::new();
        // a replay feeds the recorded game's lines of this place instead of the live runner's
        if self.replaying {
            self.drop_live(now, &mut lines);
            self.feed(rt, "think", now, &mut lines);
            if !self.cfg.live {
                self.lapse(rt, now, &mut lines);
            }
            return lines;
        }
        while let Some(line) = self.next_line(now, &mut lines) {
            self.log_in("think", &line);
            let ask = parse_ask(&line);
            if let Some(t) = self.handle(rt, ask, now, &mut lines, "think") {
                lines.push(json!({"t": "model", "ev": "done_late", "now": now, "turn": t}));
            }
        }
        // Live: a lapse recompiles the texts (seconds for large texts) and the game runs between turns, so values whose
        // time is up lapse at the next turn, while the game stands still.
        if !self.cfg.live {
            self.lapse(rt, now, &mut lines);
        }
        lines
    }

    /// The values whose time is up by `now` go: the texts recompiled without them.
    fn lapse(&mut self, rt: &mut Runtime, now: i64, lines: &mut Vec<Value>) {
        let lapsed: Vec<String> = self
            .overrides
            .iter()
            .filter(|(_, o)| o.until_s <= now)
            .map(|(k, _)| k.clone())
            .collect();
        if !lapsed.is_empty() {
            let mut next = self.overrides.clone();
            for k in &lapsed {
                next.remove(k);
            }
            match self.recompile(rt, &next) {
                Ok(ms) => {
                    self.overrides = next;
                    lines.push(json!({"t": "model", "ev": "lapsed", "now": now, "keys": lapsed, "compile_ms": round1(ms)}));
                }
                Err(e) => lines.push(json!({"t": "model", "ev": "lapse_failed", "now": now, "keys": lapsed, "error": e})),
            }
        }
    }

    /// After a full think at game second `now` (its record `rec`): counts it, and at a decision point sends the turn
    /// and holds until the runner's `done` (or the hold's end). The trace lines.
    pub fn after_think(&mut self, rt: &mut Runtime, rec: &Value, now: i64) -> Vec<Value> {
        self.tally.observe(rec);
        self.observe_marks(rec, rt.world.now);
        let mut lines = Vec::new();
        // Live: no hold and no cadence; the orders' upkeep and the obs for the runner.
        if self.cfg.live {
            self.last_rec = rec.clone();
            self.update_orders(rt, now, &mut lines);
            if self.attached {
                let obs = self.obs(rt, rec, now);
                self.send(&obs);
            }
            return lines;
        }
        if !self.attached || now < self.next_at {
            return lines;
        }
        self.turn += 1;
        let turn = self.turn;
        let digest = self.digest(rt, rec, now);
        let chars = digest.to_string().len();
        self.send(
            &json!({"v": 1, "type": "turn", "turn": turn, "seq": rec["seq"], "frame": rec["frame"],
                          "now": now, "digest": digest}),
        );
        self.tally = Tally {
            from_s: now,
            ..Tally::default()
        };
        self.next_at = now + self.cfg.every_s.max(1);
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_millis(self.cfg.hold_ms);
        let mut how = "done";
        while self.attached {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                how = "hold_limit";
                break;
            }
            match self.rx.recv_timeout(left) {
                Ok(Some(line)) => {
                    let ask = parse_ask(&line);
                    match self.handle(rt, ask, now, &mut lines, "think") {
                        Some(t) if t == turn => break,
                        Some(t) => lines
                            .push(json!({"t": "model", "ev": "done_stale", "now": now, "turn": t})),
                        None => {}
                    }
                }
                Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                    self.closed(now, &mut lines);
                    how = "closed";
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    how = "hold_limit";
                    break;
                }
            }
        }
        if !self.attached && how == "done" {
            how = "detached";
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.held_ms += ms;
        if how == "hold_limit" {
            self.late += 1;
        }
        lines.insert(
            0,
            json!({"t": "model", "ev": "turn", "turn": turn, "now": now, "frame": rec["frame"],
                   "digest_chars": chars, "overrides": self.overrides.len()}),
        );
        lines.push(json!({"t": "model", "ev": "held", "turn": turn, "now": now, "ms": round1(ms), "end": how}));
        lines
    }

    // --- the live mode -------------------------------------------------------------------------

    /// The group orders in force, for the runner and the digest.
    pub fn orders_json(&self, now: i64) -> Value {
        Value::Array(self.orders.values().map(|o| o.to_json(now)).collect())
    }

    /// The bridge orders waiting to be sent (at the next think's answer, or at once while the game stands still).
    pub fn take_out(&mut self) -> Vec<Order> {
        self.bridge_orders += self.out_orders.len() as u64;
        std::mem::take(&mut self.out_orders)
    }

    /// The orders to send, as `take_out`, each also noted in the queue the host keeps for its
    /// unit (`World::note_order`, read by `command_at`, `queue_end`, `current_command`), as the texts' own orders are.
    /// The bridge reports no fighter's queue, so without it a fighter's queue would stay the texts' last order while
    /// the model's order moves the unit, and the texts would act on a stale queue.
    pub fn take_out_noted(&mut self, rt: &mut Runtime) -> Vec<Order> {
        let out = self.take_out();
        for o in &out {
            rt.world.note_order(o);
        }
        out
    }

    /// While no state comes (the game stands still, or between two states): takes in the runner's messages as
    /// `before_think` does before a think. The trace lines.
    pub fn poll(&mut self, rt: &mut Runtime, now: i64) -> Vec<Value> {
        let mut lines = Vec::new();
        // a replay's lines come at their places (replay_idle), never at a wait's wall time
        if self.replaying {
            self.drop_live(now, &mut lines);
            return lines;
        }
        while let Some(line) = self.next_line(now, &mut lines) {
            self.log_in("idle", &line);
            let ask = parse_ask(&line);
            if let Some(t) = self.handle(rt, ask, now, &mut lines, "idle") {
                lines.push(json!({"t": "model", "ev": "done_late", "now": now, "turn": t}));
            }
        }
        lines
    }

    /// A turn the runner asked for (an event, or its cadence): the digest of the last full think, sent at once; refused
    /// while a turn runs or before the first think.
    fn request_turn(&mut self, rt: &mut Runtime, reason: &str, now: i64, lines: &mut Vec<Value>) {
        if !self.cfg.live || !self.attached {
            return;
        }
        if self.open_turn.is_some() || self.last_rec.is_null() {
            let why = if self.open_turn.is_some() {
                "a turn is running"
            } else {
                "no full think yet"
            };
            self.send(&json!({"v": 1, "type": "turn_refused", "reason": why, "now": now}));
            lines.push(json!({"t": "model", "ev": "turn_refused", "now": now, "reason": why}));
            return;
        }
        // The values whose time is up go now, while the game stands still (the digest shows what is in force).
        self.lapse(rt, now, lines);
        self.turn += 1;
        let turn = self.turn;
        let rec = self.last_rec.clone();
        let mut digest = self.digest(rt, &rec, now);
        digest["orders_in_force"] = self.orders_json(now);
        let chars = digest.to_string().len();
        self.send(
            &json!({"v": 1, "type": "turn", "turn": turn, "seq": rec["seq"], "frame": rec["frame"],
                          "now": now, "reason": reason, "digest": digest}),
        );
        self.tally = Tally {
            from_s: now,
            ..Tally::default()
        };
        self.open_turn = Some((turn, Instant::now()));
        lines.push(json!({"t": "model", "ev": "turn", "turn": turn, "now": now, "frame": rec["frame"], "reason": reason,
                          "digest_chars": chars, "overrides": self.overrides.len(), "orders": self.orders.len()}));
    }

    /// Gives order `name` to those of its units the micro layer does not hold now (the others wait for its release).
    fn issue(&mut self, rt: &Runtime, name: &str, now: i64, only: Option<&[i64]>) {
        let Some(o) = self.orders.get_mut(name) else {
            return;
        };
        let units: Vec<i64> = only.map_or_else(|| o.units.clone(), |u| u.to_vec());
        o.now_s = now;
        let frame = rt.world.frame;
        for u in units {
            // an order with `take` waits for a micro step in progress too (a dodge, a spread): it never cuts the micro
            // layer's retreat or dodge
            if rt.world.micro_holds.contains_key(&u)
                || o.take && rt.micro_hold.get(&u).is_some_and(|h| h.until > frame)
            {
                o.waiting.insert(u);
                continue;
            }
            o.waiting.remove(&u);
            o.sent.insert(u, now);
            let given = o.orders_for(u, &rt.world);
            // the march point given, so it is given again only when the front moved on
            match given.first() {
                Some(g) if g.cmd == "fight" && g.at.is_some() && o.slot_moves() => {
                    o.slot_sent.insert(u, g.at.expect("checked"));
                }
                _ => {
                    o.slot_sent.remove(&u);
                }
            }
            self.out_orders.extend(given);
        }
    }

    /// One `order` from the runner at game second `now`: checked, made, its units claimed, given at once where the micro
    /// does not hold them. The ack and the trace line.
    pub fn apply_order(&mut self, rt: &mut Runtime, msg: &Value, now: i64) -> (Value, Value) {
        let id = msg["id"].clone();
        let why = clip(msg["why"].as_str().unwrap_or(""), WHY_MAX);
        let action = msg["action"].as_str().unwrap_or("").to_string();
        let ttl = msg["ttl_s"]
            .as_f64()
            .map_or(ORDER_TTL_DEFAULT_S, |t| t.round() as i64)
            .clamp(ORDER_TTL_MIN_S, ORDER_TTL_MAX_S);
        let w = &rt.world;
        let (mx, mz) = (w.map.0.max(1), w.map.1.max(1));
        let points: Vec<(i64, i64)> = msg["points"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some((
                    p.get(0)?.as_f64()?.round() as i64,
                    p.get(1)?.as_f64()?.round() as i64,
                ))
            })
            .map(|(x, z)| (x.clamp(0, mx), z.clamp(0, mz)))
            .take(ORDER_POINTS_MAX)
            .collect();
        let target = msg["target"].as_i64();
        // The order's posture: "trade" (a destroy goal: shooting and the target before survival) or "survive" (survival
        // first); by default attack and fight trade, the others survive.
        let posture_in = msg["posture"].as_str().map(str::to_string);
        let posture: i64 = match posture_in.as_deref() {
            Some("trade") => POSTURE_TRADE,
            Some("survive") => POSTURE_SURVIVE,
            _ if matches!(action.as_str(), "attack" | "fight") => POSTURE_TRADE,
            _ => POSTURE_SURVIVE,
        };
        let mut problem: Option<String> = None;
        if posture_in
            .as_deref()
            .is_some_and(|p| p != "trade" && p != "survive")
        {
            problem = Some("posture: trade or survive".into());
        } else if !ACTIONS.contains(&action.as_str()) {
            problem = Some(format!("action: one of {}", ACTIONS.join(", ")));
        } else if why.trim().is_empty() {
            problem = Some("why is required".into());
        } else if matches!(action.as_str(), "move" | "fight" | "retreat" | "scout")
            && points.is_empty()
        {
            problem = Some(format!("{action} needs points: [[x, z], ...]"));
        } else if action == "attack" && !target.is_some_and(|t| w.enemies.contains_key(&t)) {
            problem = Some("attack needs target: the id of an enemy our player knows".into());
        }
        let mut units = Vec::new();
        let mut skipped = Vec::new();
        // a scout (a type with `bar.mo_scout_<definition>` above 0) takes no group order but a
        // scout order: it stays the texts'. Scouts have their own scouting logic and are never part of pushes or other
        // unit groups.
        let scouts_out = action != "scout";
        // `take`: the order claims the units the texts' holds keep; it never takes the commander (no group order does)
        // or a constructor at its build or repair job. Every held unit is named in the answer (`held`: by whom, for how
        // long, taken or not).
        let take = msg["take"].as_bool().unwrap_or(false);
        let mut held: Vec<Value> = Vec::new();
        let mut taken: Vec<i64> = Vec::new();
        for u in msg["units"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
        {
            // the texts' escorts and strikes stay theirs
            let kept = self.texts_keep(w, u, now);
            let hold = self.texts_hold(w, u, now);
            let at_work = if take {
                Self::builder_at_work(w, u)
            } else {
                None
            };
            let why_not: Option<String> = match w.units.get(&u) {
                None => Some("not a unit of ours".into()),
                Some(x) if !x.done => Some("not finished".into()),
                Some(x) => match w.types.get(x.ty) {
                    Some(t)
                        if scouts_out
                            && w.bar_param(&format!("bar.mo_scout_{}", t.def.name), 0.0) > 0.0 =>
                    {
                        Some("a scout keeps scouting: only a scout order takes it".into())
                    }
                    Some(t) if t.class == Class::Constructor && at_work.is_some() => Some(format!(
                        "a constructor at its {} job: take leaves it at its work",
                        at_work.unwrap_or("build")
                    )),
                    Some(t)
                        if matches!(t.class, Class::Combat | Class::Constructor)
                            && kept.is_some() =>
                    {
                        if take {
                            taken.push(u);
                            None
                        } else {
                            kept
                        }
                    }
                    Some(t) if matches!(t.class, Class::Combat | Class::Constructor) => None,
                    Some(t) if take && t.class == Class::Commander => Some(
                        "the commander takes no group order, not even with take (its own safety forms keep it)"
                            .into(),
                    ),
                    _ => Some("only fighters and constructors take group orders".into()),
                },
            };
            if let Some(h) = hold {
                let mut row = json!({"unit": u, "kind": h.kind, "by": h.by, "left_s": h.left_s,
                                     "taken": take && why_not.is_none()});
                if h.kind == "handback" {
                    row["ago_s"] = json!(h.ago_s);
                }
                // (the owner table) the texts' claim on it: its tag and form, and how long it runs
                if w.owners.on {
                    if let Some(o) = w.owners.claim_of(u, w.owners.now, w.owners.think) {
                        row["claim"] = json!(o.describe());
                        row["claim_left_s"] = json!((o.until - now).max(0));
                    }
                }
                if !take {
                    row["take"] = json!(match Self::builder_at_work(w, u) {
                        Some(_) => "would leave it at its work",
                        None => "would take it",
                    });
                } else if let Some(r) = &why_not {
                    row["not_taken"] = json!(r);
                }
                held.push(row);
            }
            match why_not {
                Some(r) => skipped.push(json!([u, r])),
                None if !units.contains(&u) && units.len() < ORDER_UNITS_MAX => units.push(u),
                None => {}
            }
        }
        taken.retain(|u| units.contains(u));
        if problem.is_none() && units.is_empty() {
            problem = Some("no unit of ours that takes a group order".into());
        }
        if let Some(p) = problem {
            let ack = json!({"v": 1, "type": "ack", "id": id, "refused": p, "skipped": skipped, "held": held,
                             "now": now});
            let line = json!({"t": "model", "ev": "order_refused", "now": now, "id": msg["id"], "reason": p,
                              "why": why, "held": held.len()});
            return (ack, line);
        }
        // A hold without a point holds at its units' median place.
        let mut points = points;
        if action == "hold" && points.is_empty() {
            let mut xs: Vec<i64> = units
                .iter()
                .filter_map(|u| w.units.get(u))
                .map(|x| x.x)
                .collect();
            let mut zs: Vec<i64> = units
                .iter()
                .filter_map(|u| w.units.get(u))
                .map(|x| x.z)
                .collect();
            xs.sort_unstable();
            zs.sort_unstable();
            if !xs.is_empty() {
                points.push((xs[(xs.len() - 1) / 2], zs[(zs.len() - 1) / 2]));
            }
        }
        // A unit in another order leaves it (the newer order wins); an order left without units ends.
        let mut lines = Vec::new();
        let others: Vec<String> = self.orders.keys().cloned().collect();
        for n in others {
            let empty = {
                let o = self.orders.get_mut(&n).expect("listed");
                o.units.retain(|u| !units.contains(u));
                o.units.is_empty()
            };
            if empty {
                self.end_order(rt, &n, "its units took a newer order", now, &mut lines);
            }
        }
        self.order_seq += 1;
        self.group_orders += 1;
        let name = format!("o{}", self.order_seq);
        let o = GroupOrder {
            name: name.clone(),
            units: units.clone(),
            action: action.clone(),
            points,
            target,
            since_s: now,
            until_s: now + ttl,
            why: why.clone(),
            sent: BTreeMap::new(),
            waiting: Default::default(),
            rally: None,
            rally_until_s: 0,
            posture,
            now_s: now,
            origin: None,
            last_goal: None,
            reached_s: None,
            target_gone_s: None,
            march: None,
            marched_s: None,
            slots: BTreeMap::new(),
            slot_sent: BTreeMap::new(),
            leashed: BTreeMap::new(),
            joined: BTreeMap::new(),
            cut: None,
            lost_ids: Default::default(),
            fortified: true,
            // the model's mark, or an attack on a building of theirs (an anticipated fortified place)
            assault: msg["assault"].as_bool().unwrap_or(false)
                || action == "attack"
                    && target
                        .and_then(|t| rt.world.enemies.get(&t))
                        .and_then(|m| m.ty)
                        .and_then(|t| rt.world.types.get(t))
                        .is_some_and(|t| t.def.speed <= 0.0),
            idle_since: BTreeMap::new(),
            take,
        };
        // the order's goal, as the texts read it (`model_goal`)
        let goal = o.goal(&rt.world);
        // a trade order whose units stand spread far from its goal gathers first
        let mut o = o;
        o.rally = rally_for(&rt.world, &o.action, posture, &o.units, goal);
        o.rally_until_s = now + rt.world.bar_param("bar.mo_gather_s", 30.0).round() as i64;
        // the model's own rally for a trade order: the host's rally can lie inside a tower's
        // reach
        if o.trades() {
            let (mx, mz) = (rt.world.map.0.max(1), rt.world.map.1.max(1));
            if let (Some(x), Some(z)) = (msg["rally"][0].as_f64(), msg["rally"][1].as_f64()) {
                o.rally = Some((
                    (x.round() as i64).clamp(0, mx),
                    (z.round() as i64).clamp(0, mz),
                ));
            }
        }
        // the way's start, the formation by range, and the march where no rally comes first
        o.origin = rt.world.median(&o.units);
        o.last_goal = goal;
        // the formation and the march only toward a fortified place
        o.fortified = o.assault || fortified_at(&rt.world, goal);
        if o.trades() && o.fortified {
            o.slots = formation(&rt.world, &o.units);
            if o.rally.is_none() {
                o.march = march_for(&rt.world, &o.units, o.origin, goal, now);
            }
        }
        if take {
            rt.model_take.insert(name.clone());
            // a unit it took off the hand-back lock is the order's now
            for u in &taken {
                self.yielded_at.remove(u);
                self.yielded_why.remove(u);
            }
        }
        for u in &units {
            rt.model_held.insert(*u, name.clone());
            rt.world.model_posture.insert(*u, posture);
            match goal {
                Some(g) => rt.world.model_goal.insert(*u, g),
                None => rt.world.model_goal.remove(u),
            };
        }
        self.orders.insert(name.clone(), o);
        self.issue(rt, &name, now, None);
        let mut shown = self.orders[&name].to_json(now);
        shown["posture"] = json!(if posture == POSTURE_TRADE {
            "trade"
        } else {
            "survive"
        });
        let waiting: Vec<i64> = self.orders[&name].waiting.iter().copied().collect();
        let ack = json!({"v": 1, "type": "ack", "id": id, "order": shown, "skipped": skipped, "waiting_micro": waiting,
                         "ended": lines.iter().map(|l| l["name"].clone()).collect::<Vec<_>>(), "now": now,
                         "held": held, "taken": taken});
        let line = json!({"t": "model", "ev": "order", "turn": self.turn, "now": now, "id": msg["id"], "order": shown,
                          "skipped": skipped, "waiting_micro": waiting, "ended_others": lines, "taken": taken});
        (ack, line)
    }

    /// At an order's blind-fire end its units step back out of the reach: along the line from
    /// where the last enemy shot seen near them came from (shot within `bar.mo_blind_zone_elmos`, followed back
    /// `bar.mo_blind_unseen_range_elmos`) through each unit, else toward our start, by the longest ground range of the
    /// armed enemies known within `bar.mo_blind_look_elmos` + `bar.mo_blind_step_pad_elmos`, at least
    /// `bar.mo_blind_step_min_elmos`. A group that holds or stands idle has no other way out of fire it cannot answer.
    fn blind_step(&mut self, rt: &Runtime, units: &[i64]) {
        let w = &rt.world;
        let Some(here) = w.median(units) else {
            return;
        };
        let look = w.bar_param("bar.mo_blind_look_elmos", 2500.0);
        let look2 = (look * look).round() as i64;
        let reach = w
            .enemies
            .values()
            .filter(|m| d2((m.x, m.z), here) <= look2)
            .filter_map(|m| m.ty.and_then(|t| w.types.get(t)))
            .filter(|t| t.def.dps > 0.0)
            .map(|t| t.def.ground_range)
            .fold(0.0, f64::max);
        let step = (reach + w.bar_param("bar.mo_blind_step_pad_elmos", 200.0))
            .max(w.bar_param("bar.mo_blind_step_min_elmos", 600.0));
        let zone = (w.bar_param("bar.mo_blind_zone_elmos", 600.0) * 1000.0).round() as i64;
        let src = w.shot_from(
            here,
            zone,
            w.bar_param("bar.mo_blind_unseen_range_elmos", 1400.0),
        );
        for u in units {
            let Some(x) = w.units.get(u) else {
                continue;
            };
            let p = (x.x, x.z);
            let to = match src {
                Some(s) if d2(s, p) > 0 => {
                    along_line(w, s, p, (d2(s, p) as f64).sqrt() + step, 0.0)
                }
                _ => along_line(w, p, w.start, step, 0.0),
            };
            self.out_orders.push(Order {
                unit: *u,
                cmd: "move",
                at: Some(to),
                ..Order::default()
            });
        }
    }

    /// Ends order `name`: its units go back to the texts from the next think (the runner is told).
    fn end_order(
        &mut self,
        rt: &mut Runtime,
        name: &str,
        reason: &str,
        now: i64,
        lines: &mut Vec<Value>,
    ) {
        let Some(o) = self.orders.remove(name) else {
            return;
        };
        rt.model_take.remove(name);
        for u in &o.units {
            if rt.model_held.get(u).is_some_and(|n| n == name) {
                free_from_model(rt, *u);
            }
        }
        let line = json!({"t": "model", "ev": "order_end", "name": name, "reason": reason, "now": now,
                          "units": o.units, "action": o.action});
        self.send(&json!({"v": 1, "type": "order_end", "name": name, "reason": reason, "now": now, "units": o.units}));
        lines.push(line);
    }

    /// The units that leave their model orders for the texts after a think, before the orders are read again: those a
    /// texts' escort or strike ordered in it (`Runtime::model_yielded`). Each leaves its order
    /// (`order_yield`); an order left without units ends.
    fn yield_to_texts(&mut self, rt: &mut Runtime, now: i64, lines: &mut Vec<Value>) {
        let yielded = std::mem::take(&mut rt.model_yielded);
        // (order name, unit, why), each unit once
        let mut leave: Vec<(String, i64, String)> = Vec::new();
        for (u, form) in yielded {
            if let Some(name) = rt.model_held.get(&u).cloned() {
                if !leave.iter().any(|l| l.1 == u) {
                    leave.push((name, u, format!("the texts' {form}")));
                    self.yielded_at.insert(u, now);
                    self.yielded_why.insert(u, format!("the texts' {form}"));
                }
            }
        }
        let keep_s = rt.world.bar_param("bar.mo_yield_keep_s", 60.0).round() as i64;
        self.yielded_at.retain(|_, t| now - *t < keep_s.max(1));
        let lock = &self.yielded_at;
        self.yielded_why.retain(|u, _| lock.contains_key(u));
        if leave.is_empty() {
            return;
        }
        let mut by_order: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
        for (name, u, why) in leave {
            by_order.entry(name).or_default().push((u, why));
        }
        for (name, units) in by_order {
            let ids: Vec<i64> = units.iter().map(|x| x.0).collect();
            let empty = match self.orders.get_mut(&name) {
                Some(o) => {
                    o.units.retain(|u| !ids.contains(u));
                    for u in &ids {
                        o.idle_since.remove(u);
                        o.waiting.remove(u);
                    }
                    o.units.is_empty()
                }
                None => false,
            };
            for u in &ids {
                if rt.model_held.get(u).is_some_and(|n| *n == name) {
                    free_from_model(rt, *u);
                }
            }
            lines.push(json!({"t": "model", "ev": "order_yield", "name": name, "now": now,
                              "units": units.iter().map(|x| json!([x.0, x.1])).collect::<Vec<_>>()}));
            if empty {
                self.end_order(
                    rt,
                    &name,
                    "its units went back to the texts (their escort or strike, or a tower's reach)",
                    now,
                    lines,
                );
            }
        }
    }

    /// After a full think: each order's units still ours, its end (no unit left, its time, arrived, its target gone),
    /// and the units that get it again (held by the micro meanwhile, or standing idle short of the point).
    pub fn update_orders(&mut self, rt: &mut Runtime, now: i64, lines: &mut Vec<Value>) {
        let ours: Vec<i64> = rt
            .model_held
            .keys()
            .copied()
            .filter(|u| !rt.world.units.contains_key(u))
            .collect();
        for u in ours {
            free_from_model(rt, u);
        }
        self.yield_to_texts(rt, now, lines);
        let names: Vec<String> = self.orders.keys().cloned().collect();
        let mut rallied_in: Vec<String> = Vec::new();
        for name in names {
            let o = self.orders.get_mut(&name).expect("listed");
            let t = think_order(o, &rt.world, &name, now, lines);
            if t.go_in {
                rallied_in.push(name.clone());
            }
            // (`bar.mo_held_release_s`) the released units are the texts' from the next think
            for u in &t.released {
                if rt.model_held.get(u).is_some_and(|n| *n == name) {
                    free_from_model(rt, *u);
                }
            }
            if let Some(why) = t.end {
                self.finish_order(rt, &name, why, &t, now, lines);
                continue;
            }
            // the goal as it stands now (an attack's target moves)
            for u in &t.units {
                if rt.model_held.get(u).is_some_and(|n| *n == name) {
                    match t.goal {
                        Some(g) => rt.world.model_goal.insert(*u, g),
                        None => rt.world.model_goal.remove(u),
                    };
                }
            }
            if !t.again.is_empty() {
                self.issue(rt, &name, now, Some(&t.again));
                lines.push(json!({"t": "model", "ev": "order_again", "name": name, "now": now, "units": t.again}));
            }
            if rallied_in.contains(&name) {
                lines.push(json!({"t": "model", "ev": "order_rallied", "name": name, "now": now}));
            }
        }
    }

    /// The order's end: its units under fire they cannot answer step back, a scout order's others step back from
    /// where one was lost, and the order goes.
    fn finish_order(
        &mut self,
        rt: &mut Runtime,
        name: &str,
        why: &str,
        t: &OrderThink,
        now: i64,
        lines: &mut Vec<Value>,
    ) {
        if t.blind_back {
            self.blind_step(rt, &t.units);
        }
        // the scouts left step back to `bar.mo_scout_back_elmos` from the place one of
        // them was lost, along the line from it through each (one farther already stops)
        if let Some(p) = t.scout_lost {
            let back = rt.world.bar_param("bar.mo_scout_back_elmos", 600.0);
            for u in &t.units {
                let Some(x) = rt.world.units.get(u) else {
                    continue;
                };
                let here = (x.x, x.z);
                let d = (d2(here, p) as f64).sqrt();
                let order = if d >= back || d <= 0.0 {
                    Order {
                        unit: *u,
                        cmd: "stop",
                        ..Order::default()
                    }
                } else {
                    Order {
                        unit: *u,
                        cmd: "move",
                        at: Some(along_line(&rt.world, p, here, back, 0.0)),
                        ..Order::default()
                    }
                };
                self.out_orders.push(order);
            }
        }
        self.end_order(rt, name, why, now, lines);
    }

    /// The `obs` after a full think (live): our units, the enemies known with their age, the new unit types, the
    /// squads, this think's losses and finished units, the orders in force; the runner's triggers and its digest read it.
    pub fn obs(&mut self, rt: &Runtime, rec: &Value, now: i64) -> Value {
        let w = &rt.world;
        let mut new_types: Vec<usize> = Vec::new();
        let mut name_of = |t: usize, sent: &mut std::collections::BTreeSet<usize>| -> Value {
            match w.types.get(t) {
                Some(x) => {
                    if sent.insert(t) {
                        new_types.push(t);
                    }
                    json!(x.def.name)
                }
                None => Value::Null,
            }
        };
        let mut sent = std::mem::take(&mut self.types_sent);
        let units: Vec<Value> = w
            .units
            .values()
            .map(|u| {
                json!([
                    u.id,
                    name_of(u.ty, &mut sent),
                    u.x,
                    u.z,
                    u.hp_pct.round(),
                    i64::from(u.idle),
                    w.squad_of_unit(u.id).unwrap_or(0),
                    i64::from(u.done)
                ])
            })
            .collect();
        let enemies: Vec<Value> = w
            .enemies
            .values()
            .map(|e| {
                let ty = e.ty.map_or(Value::Null, |t| name_of(t, &mut sent));
                // a frame last seen being built carries its progress in percent
                match e.bp {
                    Some(b) => json!([
                        e.id,
                        ty,
                        e.x,
                        e.z,
                        (now - e.seen).max(0),
                        (b * 100.0).round() as i64
                    ]),
                    None => json!([e.id, ty, e.x, e.z, (now - e.seen).max(0)]),
                }
            })
            .collect();
        self.types_sent = sent;
        let types: Map<String, Value> = new_types
            .iter()
            .filter_map(|t| w.types.get(*t))
            .map(|t| {
                (t.def.name.clone(), json!({"human": t.def.human, "class": t.class.name(), "metal": t.def.metal,
                                            "speed": t.def.speed, "range": t.def.ground_range, "dps": t.def.dps,
                                            "hp": t.def.max_hp}))
            })
            .collect();
        let squads: Vec<Value> = w
            .squads
            .by_id
            .iter()
            .map(|(id, s)| json!([id, rt.enum_text(&s.mission), s.units.len()]))
            .collect();
        // This think's losses and finished units, and the hits on our economy (extractors, energy makers,
        // constructors), one a unit: a raid shows before its first kill.
        let mut hurt_seen = std::collections::BTreeSet::new();
        let events: Vec<Value> = rec["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| match e["event"].as_str() {
                Some("lost" | "finished") => true,
                Some("hurt" | "damaged") => {
                    let id = e["unit"].as_i64().unwrap_or(0);
                    let eco = w
                        .units
                        .get(&id)
                        .and_then(|u| w.types.get(u.ty))
                        .is_some_and(|t| {
                            matches!(
                                t.class,
                                Class::Extractor | Class::EnergyMaker | Class::Constructor
                            )
                        });
                    eco && hurt_seen.insert(id)
                }
                _ => false,
            })
            .map(|e| {
                let mut e = e.clone();
                if e["event"] == "damaged" {
                    e["event"] = json!("hurt");
                }
                e
            })
            .collect();
        json!({"v": 1, "type": "obs", "now": now, "frame": rec["frame"], "seq": rec["seq"], "res": rec["res"],
               "map": [w.map.0, w.map.1], "start": [w.start.0, w.start.1],
               "starts": w.starts.iter().map(|s| json!([s.0, s.1])).collect::<Vec<_>>(),
               "units": units, "enemies": enemies, "types": types, "squads": squads, "events": events,
               "orders": self.orders_json(now)})
    }

    /// Takes in a think's marks (its forms' and its reactions') and drops those whose time ran out by the think `now`.
    pub fn observe_marks(&mut self, rec: &Value, now: i64) {
        let reaction_marks = rec["reactions"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| r["marks"].as_array().into_iter().flatten());
        for m in rec["marks"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(reaction_marks)
        {
            let (Some(fact), Some(until)) = (m["fact"].as_str(), m["until"].as_i64()) else {
                continue;
            };
            let e = self
                .marks
                .entry(fact.to_string())
                .or_default()
                .entry(m["args"].to_string())
                .or_insert(until);
            *e = (*e).max(until);
        }
        for v in self.marks.values_mut() {
            v.retain(|_, until| *until > now);
        }
        self.marks.retain(|_, v| !v.is_empty());
    }

    #[cfg(test)]
    pub fn marks_json_for_test(&self, now: i64) -> Value {
        self.marks_json(now)
    }

    /// The marks in force as the digest shows them: per fact how many, the latest end (game seconds left), the first
    /// arguments; the facts with the most marks first.
    fn marks_json(&self, now: i64) -> Value {
        let mut v: Vec<(&String, &BTreeMap<String, i64>)> = self.marks.iter().collect();
        v.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
        Value::Array(
            v.into_iter()
                .take(LIST_MAX)
                .map(|(fact, m)| {
                    let args: Vec<Value> = m
                        .keys()
                        .take(2)
                        .map(|a| {
                            if a.len() > 120 {
                                json!(format!("{}...", a.chars().take(100).collect::<String>()))
                            } else {
                                serde_json::from_str(a).unwrap_or(Value::Null)
                            }
                        })
                        .collect();
                    json!({"fact": fact, "n": m.len(), "left_s": (m.values().max().copied().unwrap_or(now) - now).max(0),
                           "args": args})
                })
                .collect(),
        )
    }

    /// Each of our factories (finished or not) and the commander, whatever the type list's cut keeps: a single plant is
    /// never among the most numerous types (without this the model would read it as gone).
    fn key_units(&self, rt: &Runtime) -> (Value, Value) {
        let w = &rt.world;
        let name = |t: usize| {
            w.types
                .get(t)
                .map_or("?".to_string(), |t| t.def.name.clone())
        };
        let mut factories = Vec::new();
        let mut commander = Vec::new();
        for u in w.units.values() {
            let Some(t) = w.types.get(u.ty) else {
                continue;
            };
            match t.class {
                Class::Factory => {
                    let production: Vec<Value> = u
                        .production
                        .as_ref()
                        .map(|p| p.iter().take(4).map(|(ty, n)| json!([name(*ty), n])).collect())
                        .unwrap_or_default();
                    factories.push(json!({"id": u.id, "type": t.def.name, "name": t.def.human, "done": u.done,
                                          "hp_pct": u.hp_pct.round(), "at": [u.x, u.z], "idle": u.done && u.idle,
                                          "queue": u.queue, "producing": u.done && u.building != 0,
                                          "production": production}));
                }
                Class::Commander => commander.push(json!({"id": u.id, "type": t.def.name, "hp_pct": u.hp_pct.round(),
                                                          "at": [u.x, u.z], "idle": u.idle, "queue": u.queue,
                                                          "building": u.building != 0})),
                _ => {}
            }
        }
        (Value::Array(factories), Value::Array(commander))
    }

    /// The turn's digest: the time, the resources, our units and the enemies as the player knows them, what the forms did
    /// since the last turn, the values in force.
    pub fn digest(&self, rt: &Runtime, rec: &Value, now: i64) -> Value {
        let w = &rt.world;
        let mean = |f: fn(&(f64, f64)) -> f64| {
            if w.income_samples.is_empty() {
                0.0
            } else {
                round1(w.income_samples.iter().map(f).sum::<f64>() / w.income_samples.len() as f64)
            }
        };
        // Our units by type: (count, unfinished, idle); the army's value (finished combat units).
        let mut own: BTreeMap<String, (u64, u64, u64, String)> = BTreeMap::new();
        let mut army_metal = 0.0;
        for u in w.units.values() {
            let Some(t) = w.types.get(u.ty) else {
                continue;
            };
            let e = own
                .entry(t.def.name.clone())
                .or_insert((0, 0, 0, t.def.human.clone()));
            e.0 += 1;
            if !u.done {
                e.1 += 1;
            }
            if u.done && u.idle {
                e.2 += 1;
            }
            if u.done && t.class == Class::Combat {
                army_metal += t.def.metal;
            }
        }
        let mut own_v: Vec<_> = own.into_iter().collect();
        own_v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(&b.0)));
        let own_types: Vec<Value> = own_v
            .iter()
            .take(LIST_MAX)
            .map(|(n, (c, unf, idle, human))| {
                json!({"type": n, "name": human, "n": c, "building": unf, "idle": idle})
            })
            .collect();
        // The enemies: by type (seen now, remembered), their value, their commanders.
        let mut enemy: BTreeMap<String, (u64, u64, String, String)> = BTreeMap::new();
        let mut enemy_metal = 0.0;
        let mut blips = 0u64;
        for e in w.enemies.values() {
            let Some(t) = e.ty.and_then(|t| w.types.get(t)) else {
                blips += 1;
                continue;
            };
            let x = enemy.entry(t.def.name.clone()).or_insert((
                0,
                0,
                t.def.human.clone(),
                t.class.name().to_string(),
            ));
            x.0 += 1;
            if e.seen == w.now {
                x.1 += 1;
            }
            enemy_metal += t.def.metal;
        }
        let mut enemy_v: Vec<_> = enemy.into_iter().collect();
        enemy_v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(&b.0)));
        let enemy_types: Vec<Value> = enemy_v
            .iter()
            .take(LIST_MAX)
            .map(|(n, (c, seen, human, class))| {
                json!({"type": n, "name": human, "class": class, "remembered": c, "in_sight": seen})
            })
            .collect();
        let (factories, commander) = self.key_units(rt);
        let mut d = json!({
            "time": clock(now), "now_s": now, "frame": rec["frame"], "turn": self.turn,
            "next_turn_s": now + self.cfg.every_s.max(1),
            "resources": {
                "metal": {"current": round1(w.metal.current), "storage": round1(w.metal.storage),
                          "income": round1(w.metal.income), "expense": round1(w.metal.expense),
                          "income_mean": mean(|s| s.0)},
                "energy": {"current": round1(w.energy.current), "storage": round1(w.energy.storage),
                           "income": round1(w.energy.income), "expense": round1(w.energy.expense),
                           "income_mean": mean(|s| s.1)},
                "income_mean_states": w.income_samples.len(),
            },
            "own": {"units": w.units.len(), "by_class": rec["classes"], "army_metal": army_metal.round(),
                    "by_type": own_types, "types_more": own_v.len().saturating_sub(LIST_MAX),
                    "build_orders_waiting": rec["ordered"], "factories": factories, "commander": commander},
            "marks_in_force": self.marks_json(w.now),
            "enemies": {"seen": rec["enemies"]["seen"], "remembered": rec["enemies"]["remembered"],
                        "remembered_metal": enemy_metal.round(), "radar_blips": blips,
                        "by_type": enemy_types, "types_more": enemy_v.len().saturating_sub(LIST_MAX)},
            "since_last_turn": self.tally.to_json(now),
            "overrides": self.overrides_json(now),
        });
        // the live runner tells each group's held units from these: [unit, holder, s left]
        if self.cfg.live {
            d["held_by_texts"] = self.held_by_texts(w, now);
        }
        d
    }

    /// The game is over or the bridge left: tell the runner (it runs its closing turn) and stop holding.
    pub fn bye(&mut self, frame: i64, reason: &str, won: Value) {
        let msg = json!({"v": 1, "type": "bye", "frame": frame, "reason": reason, "won": won});
        self.send(&msg);
        self.attached = false;
    }

    /// The trace's `stats` entry.
    pub fn stats(&self) -> Value {
        let mut s = json!({"turns": self.turn, "sets": self.sets, "refused": self.refused, "late": self.late,
               "held_ms": round1(self.held_ms)});
        if self.cfg.live {
            s["live"] = json!(true);
            s["group_orders"] = json!(self.group_orders);
            s["bridge_orders"] = json!(self.bridge_orders);
            s["lockstep"] = json!(self.lockstep);
            s["bridge_lines"] = json!(self.bridge_n);
        }
        if self.replayed > 0 || self.replay_to_frame.is_some() {
            s["replayed"] = json!(self.replayed);
            s["dropped_live"] = json!(self.dropped_live);
        }
        s
    }
}

/// Reads the runner's lines on a thread of its own into a channel (`None` once the link closes), so a decision point
/// can wait with a deadline and a full think can look without waiting.
pub fn spawn_reader(read: Box<dyn std::io::Read + Send>) -> Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = BufReader::new(read);
        for line in r.lines() {
            match line {
                Ok(l) if l.trim().is_empty() => continue,
                Ok(l) => {
                    if tx.send(Some(l)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });
    rx
}
