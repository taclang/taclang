// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bridge protocol (PROTOCOL.md, version 1): the messages the bridge sends, parsed from JSON lines, and the
//! messages the host answers with. Unknown fields are ignored; a field a message lacks takes its default.

use serde_json::{json, Map, Value};

pub const VERSION: i64 = 1;

/// A position in elmos (east, south).
pub type Xz = (f64, f64);

#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub bridge: String,
    pub engine: String,
    pub game: String,
    pub map: String,
    pub map_size: Xz,
    pub team: i64,
    pub ally_team: i64,
    pub frame: i64,
    pub frames_per_second: i64,
    pub state_every: i64,
    pub lockstep: bool,
    /// The map's start positions, in the map's order.
    pub start_positions: Vec<Xz>,
    /// Each start's team and ally team, in the order of `start_positions` (team `i` starts at the `i`-th); empty where
    /// not sent.
    pub start_teams: Vec<(i64, i64)>,
    /// This team's start position, where the bridge reports it.
    pub start: Option<Xz>,
    /// The map's wind range (min, max).
    pub wind: (f64, f64),
    /// The map's tidal strength (the energy per second of a tidal rating of 1).
    pub tidal: f64,
    /// The map's gravity (the game's `Game.gravity`, elmos a second squared); `None` where not sent: `arc_clear` then
    /// answers true and `arc_site` none.
    pub gravity: Option<f64>,
    /// The map's extractor radius (`Game.extractorRadius`, elmos): an extractor takes the metal of every square of 16
    /// elmos whose middle lies within it. `None` where not sent.
    pub extractor_radius: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Resource {
    pub current: f64,
    pub storage: f64,
    pub income: f64,
    pub expense: f64,
    /// What the team's consumers asked for per second, granted or refused (the engine's pull); `None` where not sent.
    pub pull: Option<f64>,
}

/// A unit's weapon state (the micro messages carry it): the seconds until the first weapon that hits ground targets is
/// loaded (0: loaded), the enemy unit that weapon aims at and whether a player (or the host's set-target) chose it, the
/// fire state (0 hold fire, 1 return fire, 2 fire at will), and whether a manual-fire weapon (the commander's D-gun) is
/// loaded. A `None` is not reported.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WeaponState {
    pub reload_s: Option<f64>,
    pub wtarget: Option<i64>,
    pub wtarget_set: Option<bool>,
    pub fire_state: Option<i64>,
    pub manual_ready: Option<bool>,
}

impl WeaponState {
    /// Does the message carry the unit's weapon state (a `wtarget` alone is none)?
    pub fn carried(&self) -> bool {
        self.reload_s.is_some()
            || self.wtarget_set.is_some()
            || self.fire_state.is_some()
            || self.manual_ready.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnitMsg {
    pub id: i64,
    pub def: String,
    pub x: f64,
    pub z: f64,
    pub hp: f64,
    pub max_hp: f64,
    pub build: f64,
    pub queue: i64,
    pub idle: bool,
    pub building: i64,
    /// The orders given to the unit that have not reached the simulation yet (counted in `queue`); `None` where not
    /// sent: `queue` and `idle` then miss them.
    pub pending: Option<i64>,
    /// (micro messages) Its velocity in elmos per second.
    pub vel: Option<Xz>,
    /// (micro messages) Its first weapon that hits ground targets is loaded.
    pub reloaded: Option<bool>,
    /// A builder's command queue as the engine holds it (the first 16; the first is the current command): `None` where
    /// the state does not carry it (a unit that is no builder, a factory, or an empty queue).
    pub jobs: Option<Vec<JobMsg>>,
    pub weapon: WeaponState,
    /// (full states) A factory's production queue as the engine holds it, in order, each run of one definition with its
    /// count; `None` where the state does not carry it (no factory, an empty queue).
    pub production: Option<Vec<(String, i64)>>,
    /// (full states) The unit's states where they changed since the bridge last sent them on this link (the first state
    /// that shows the unit sends them all): `None` where the state does not carry them.
    pub states: Option<UnitStates>,
    /// (full states) A launcher's missiles as the engine holds them: (ready, queued); `None` where the unit has no
    /// launcher.
    pub stock: Option<(i64, i64)>,
    /// (full states) The transport it is aboard; `None` where it is aboard none.
    pub carrier: Option<i64>,
    /// (full states) What befalls it now (stun, capture, self-destruct, shield).
    pub status: StatusMsg,
}

/// (full states) A unit's status, ours or an enemy's in sight; every field is left out by the bridge while it is
/// nothing, so a unit nothing befalls costs no byte.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatusMsg {
    /// Its paralysis damage as a share of its full health (`para`).
    pub para: f64,
    /// It is stunned (`stun`).
    pub stun: bool,
    /// How far an enemy has captured it, 0 to 1 (`capture`).
    pub capture: f64,
    /// The seconds left of its self-destruct countdown (`selfd`; 0: none runs).
    pub selfd: f64,
    /// Its shield's charge (`shield`; only for a unit with a shield).
    pub shield: f64,
}

/// A unit's states: its move state (0 hold position, 1 maneuver, 2 roam), on or off, repeat, and its builder priority
/// (0 low, 1 high; `None`: the unit has no such command). Each `None` where the bridge did not send it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct UnitStates {
    pub move_state: Option<i64>,
    pub on: Option<bool>,
    pub repeat: Option<bool>,
    pub priority: Option<i64>,
    /// The unit waits: the first command of its queue (a factory's: of its production) is the engine's WAIT.
    pub wait: Option<bool>,
    /// An aircraft's auto-repair level: 0 never, 1 below 30 % health, 2 below 50 %, 3 below 80 % (the engine's
    /// AUTOREPAIRLEVEL; only for a unit with that command).
    pub auto_repair: Option<i64>,
    /// What an aircraft does when it is idle: 0 flies, 1 lands (the engine's IDLEMODE; only for a unit with that
    /// command).
    pub idle_mode: Option<i64>,
    /// An artillery piece's trajectory: 0 low, 1 high, 2 its own choice (only for a unit with the game's trajectory
    /// command).
    pub trajectory: Option<i64>,
    /// It is told to cloak (the game's `wantcloak`), and it is cloaked; only for a unit with the game's cloak command.
    pub cloak: Option<bool>,
    pub cloaked: Option<bool>,
}

/// A feature (a wreck, a heap, a rock or a tree) the player can see, in a state that carries them: the engine's feature
/// id (not offset), its definition, its place, the metal and energy a reclaim of it gives, and the unit definition a
/// resurrection makes of it (`None`: it cannot be resurrected).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FeatureMsg {
    pub id: i64,
    pub def: String,
    pub x: f64,
    pub z: f64,
    pub metal: f64,
    pub energy: f64,
    pub rez: Option<String>,
}

/// One command of a unit's queue: its kind (`build`, `repair`, `guard`, `reclaim`, `move`, `fight`, `patrol`, `attack`,
/// `other`), a build's definition, a target unit's id (ours, an enemy's or a feature's), and its place where the bridge
/// knows one (a build's, a move's, a target unit's).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobMsg {
    pub cmd: String,
    pub def: Option<String>,
    pub target: Option<i64>,
    pub at: Option<Xz>,
    /// The feature a reclaim or a resurrection works on (the engine's feature id, not offset).
    pub feature: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DefMsg {
    pub name: String,
    pub human: String,
    pub metal: f64,
    pub energy: f64,
    pub build_time: f64,
    pub max_hp: f64,
    pub speed: f64,
    pub builder: bool,
    pub factory: bool,
    pub extractor: bool,
    pub commander: bool,
    pub build_options: Vec<String>,
    pub weapons: i64,
    pub ground_weapons: i64,
    /// The longest range of all its weapons (anti-air ones too).
    pub range: f64,
    /// The longest range of its weapons that hit ground targets, and of those that hit aircraft (0: none such). Where
    /// not sent both are `range`.
    pub ground_range: f64,
    pub air_range: f64,
    pub air: bool,
    pub water: bool,
    pub geo: bool,
    pub energy_make: f64,
    pub wind: f64,
    pub build_speed: f64,
    /// The damage per second of its weapons that hit ground targets, against the default armour. The weapons that hit
    /// only targets in the water (torpedoes, depth charges) stand in `water_dps`, not here.
    pub dps: f64,
    /// The longest range of its weapons that hit only targets in the water, and their damage per second against the
    /// default armour.
    pub water_range: f64,
    pub water_dps: f64,
    /// Its tidal generation rating: `energy_yield` adds this times the map's tidal strength.
    pub tidal: f64,
    /// The least and the most water depth it may stand in (the definition's `minWaterDepth` and `maxWaterDepth`;
    /// without a limit the engine gives -10,000,000 and 10,000,000). `None` where not sent: no limit.
    pub min_water_depth: Option<f64>,
    pub max_water_depth: Option<f64>,
    /// How far from a builder its builds, repairs and assists reach (the game's build distance, elmos; 0 for a unit
    /// that builds nothing).
    pub build_distance: f64,
    /// The reload time of its first weapon that hits ground targets, in seconds (0 for a type without such a weapon).
    pub reload_time: f64,
    /// How far it sees (the definition's sight distance, elmos).
    pub sight: f64,
    /// How far its sonar sees units under water (the definition's sonar distance, elmos; `None` where not sent).
    pub sonar: Option<f64>,
    /// The shot speed of its first weapon that hits ground targets, elmos a second (0: no ground weapon; 100,000 for a
    /// beam); `None` where not sent.
    pub shot_speed: Option<f64>,
    /// Its first weapon that hits ground targets is a cannon, whose shot flies an arc.
    pub ballistic: bool,
    /// That weapon's own gravity, elmos a second squared; 0: the map's counts.
    pub shot_gravity: f64,
    /// Its radius (elmos); 0 where not sent.
    pub radius: f64,
    /// Its movement class, the engine's move definition's name (empty: it flies or does not move), as the terrain
    /// message's `classes` describe it.
    pub move_class: String,
    /// The height of its model (elmos): where its weapons stand above the ground, for the line of fire.
    pub height: f64,
    /// The damage a second of its weapons that hit only aircraft, against the aircraft's armour (`vtol`), summed over
    /// them (0: none).
    pub air_dps: f64,
    /// Its radar's and its radar jammer's distance (elmos; 0: none).
    pub radar_range: f64,
    pub jammer_range: f64,
    /// It is stealthy: no radar shows it.
    pub stealth: bool,
    /// The energy one shot of its costliest weapon takes (0: none).
    pub energy_per_shot: f64,
    /// The energy a second a metal maker converts at most (the game's `energyconv_capacity`; 0: no converter).
    pub converter_capacity: f64,
    /// How far its anti-nuke weapon covers (the weapon's `coverageRange`; 0: none) and the radius of its nuclear
    /// missile (`damageAreaOfEffect`; 0: none); `None` where not sent (the built-in table `data/nukes.toml` then
    /// answers).
    pub intercept_range: Option<f64>,
    pub nuke_radius: Option<f64>,
    /// Its mass as the engine's transport test reads it (`None` where not sent), and its footprint (in squares of 16
    /// elmos: the engine's `xsize` halved, which the test compares).
    pub mass: Option<f64>,
    pub foot: i64,
    /// No transport may take it (the definition's `cantBeTransported`).
    pub no_transport: bool,
    /// What it can carry, where it is a transport.
    pub transport: Option<TransportDef>,
}

/// A transport's limits as the engine's definition holds them: its capacity (counted in the footprints of what is
/// aboard; 1 for every Armada air transport: one unit), the largest and smallest footprint and mass it takes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransportDef {
    pub capacity: f64,
    pub max_mass: f64,
    pub min_mass: f64,
    pub max_size: f64,
    pub min_size: f64,
}

/// The fire of one of our units since the bridge's last full state: how often its weapons fired (from each weapon's
/// reload clock: exact while it fires as fast as it reloads, else at most that), the frame of its last firing, and the
/// experience it gained, which the engine gives only for damage dealt to an enemy.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FireMsg {
    pub unit: i64,
    pub shots: i64,
    pub last: Option<i64>,
    pub xp: f64,
}

/// A movement class of the terrain message: its family (the engine's speed-mod class: 0 tracked or wheeled, 1 legged, 2
/// hovering, 3 floating), the steepest slope it climbs (the engine's slope measure, 1 - the ground normal's y), the
/// deepest water it wades (a floating class: the least depth it needs), and its footprint in heightmap squares of 8
/// elmos.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MoveClassMsg {
    pub family: i64,
    pub max_slope: f64,
    pub depth: f64,
    pub xsize: i64,
    pub zsize: i64,
    /// Whether the class moves under water (the engine's `isSubmarine`); `None` where not sent.
    pub submerged: Option<bool>,
}

/// The map's terrain, sent once where the host asked (`terrain_ask`): cells of `cell` elmos in rows (z outer), each
/// with its height at its centre (`h`), the lowest of its heightmap squares' highest corners (`lo`, floored), its
/// highest corner (`hi`, ceiled), its steepest slope in thousandths (`s`, ceiled), and, where the map has terrain types
/// that stop a family, the families stopped (`b`, bits 1, 2, 4, 8 by family); the map's water damage; every movement
/// class of the game by name; the bridge's milliseconds to make it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TerrainMsg {
    pub frame: i64,
    pub cell: i64,
    pub nx: usize,
    pub nz: usize,
    pub water_damage: f64,
    pub h: Vec<f32>,
    pub lo: Vec<f32>,
    pub hi: Vec<f32>,
    pub slope: Vec<f32>,
    pub block: Vec<u8>,
    pub classes: std::collections::BTreeMap<String, MoveClassMsg>,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnemyMsg {
    pub id: i64,
    /// `None`: a radar blip of unknown type.
    pub def: Option<String>,
    pub team: i64,
    pub x: f64,
    pub z: f64,
    /// (micro messages) Its velocity in elmos per second, and its health where the player can read it.
    pub vel: Option<Xz>,
    pub hp: Option<f64>,
    pub max_hp: Option<f64>,
    /// (full states) The velocity of an enemy in sight, elmos per second (the message's `svx`, `svz`; `vx`, `vz` are
    /// the micro states' velocities).
    pub svel: Option<Xz>,
    /// (full states) The build progress of an enemy in sight that is still being built (0 to 1; `bp`); none for a
    /// finished one or a radar blip.
    pub bp: Option<f64>,
    /// (full states) A contact our sonar covers (the bridge sends `son` 1: on radar or sonar where our sonar covers its
    /// place under water).
    pub son: bool,
    /// (full states) What befalls an enemy in sight.
    pub status: StatusMsg,
    /// The transport an enemy in sight hangs on; `None`: none.
    pub carrier: Option<i64>,
}

/// Health one of our units lost since the bridge's last message, summed, with the last attacker where the engine
/// reports one this player can see.
#[derive(Debug, Clone, PartialEq)]
pub struct HitMsg {
    pub unit: i64,
    pub damage: f64,
    pub frame: i64,
    pub attacker: Option<i64>,
    pub attacker_def: Option<String>,
    /// Where the attacker stood when it hit (where the player can see it).
    pub attacker_at: Option<Xz>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpotMsg {
    pub x: f64,
    pub z: f64,
    pub worth: f64,
    pub free: bool,
    /// How far from the middle an extractor may be ordered and still take the spot's metal: wherever the 16 grid puts an
    /// order up to this distance, it takes at least 99.9 % of it (elmos; 0: not sent, or not read).
    pub edge: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventMsg {
    /// `created`, `finished`, `destroyed`, `idle`, `order_rejected`, `loaded`, `unloaded`, `captured`.
    pub kind: String,
    pub unit: i64,
    pub def: String,
    pub frame: i64,
    /// For `order_rejected`: the 1-based index of the order in its message, its command and the reason.
    pub order: i64,
    pub cmd: String,
    pub reason: String,
    /// For `order_rejected`: the `seq` of the message whose orders it came in (`None`: not sent, the previous state's).
    pub ack: Option<i64>,
    /// For `loaded` and `unloaded`: the transport.
    pub carrier: Option<i64>,
}

/// The lags of the orders that reached the game's simulation since the bridge's last message: how many, the sum and the
/// largest of their lags (frames from giving an order to its command in the simulation), and how many arrived within 3
/// and within 30 frames.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lag {
    pub n: i64,
    pub sum: i64,
    pub max: i64,
    pub le3: i64,
    pub le30: i64,
}

impl Lag {
    pub fn add(&mut self, o: &Lag) {
        self.n += o.n;
        self.sum += o.sum;
        self.max = self.max.max(o.max);
        self.le3 += o.le3;
        self.le30 += o.le30;
    }

    pub fn to_json(self) -> Value {
        json!({"n": self.n, "sum": self.sum, "max": self.max, "le3": self.le3, "le30": self.le30,
               "mean": if self.n > 0 { (self.sum as f64 / self.n as f64 * 10.0).round() / 10.0 } else { 0.0 }})
    }
}

/// A `state`, or a `micro` state: the same fields, a micro state carrying only our fighters in or near combat, the
/// enemies near them, their hits and the enemies gone (no resources, spots or events).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub seq: i64,
    pub frame: i64,
    pub metal: Resource,
    pub energy: Resource,
    pub units: Vec<UnitMsg>,
    pub enemies: Vec<EnemyMsg>,
    pub defs: Vec<DefMsg>,
    pub spots: Vec<SpotMsg>,
    pub events: Vec<EventMsg>,
    /// Our units hit since the bridge's last message.
    pub hits: Vec<HitMsg>,
    /// Enemy units this player saw destroyed since the bridge's last message.
    pub gone: Vec<i64>,
    /// The lags of the orders that reached the simulation since the bridge's last message (`None`: none arrived).
    pub lag: Option<Lag>,
    /// The features the player sees, every `features_every` states where the host's `config` asked for them: the whole
    /// list (it replaces the last one). `None`: this state carries no list.
    pub features: Option<Vec<FeatureMsg>>,
    /// A micro state that carries every finished micro unit and repairer of ours, with the repairers' queues, and every
    /// enemy this player sees (the `config` asked for `micro_units`): `micro_units: true`.
    pub micro_all: bool,
    /// The enemy projectiles the player sees near our micro units (the `config` asked for `micro_projectiles`).
    pub projectiles: Vec<ProjMsg>,
    /// (full states) Our units that fired or dealt damage since the last full state.
    pub fire: Vec<FireMsg>,
    /// (full states) The frame of the newest time the game told us that an enemy launched a nuclear missile (`None`:
    /// never).
    pub nuke_launch: Option<i64>,
    /// (full states) The share of the energy store above which the metal makers work, as the team has it set (the
    /// game's `mmLevel`, 0 to 1); `None` where not sent.
    pub conversion: Option<f64>,
}

/// An enemy projectile: the engine's id, its place, its velocity (elmos per second), its weapon's projectile speed
/// (elmos per second), whether the weapon tracks its target or is a beam (a beam laser, lightning), and the radius
/// of its blast (elmos).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjMsg {
    pub id: i64,
    pub x: f64,
    pub z: f64,
    pub vx: f64,
    pub vz: f64,
    pub speed: f64,
    pub tracks: bool,
    pub beam: bool,
    pub aoe: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Hello(Hello),
    State(Box<State>),
    /// A micro state between two states, sent only while the host asked for micro ticks (`config`).
    Micro(Box<State>),
    /// The map's terrain, once, where the host asked (`terrain_ask`).
    Terrain(Box<TerrainMsg>),
    GameOver {
        frame: i64,
        winners: Vec<i64>,
        won: bool,
    },
    Bye {
        frame: i64,
        reason: String,
    },
    /// A message of another type, or of another protocol version: (type, version).
    Other(String, i64),
}

fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// A whole number, also when it comes as 3.0.
fn whole(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().map(|y| y.round() as i64))
}

fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(whole).unwrap_or(0)
}

/// Two numbers, by their keys or places, where both are given.
fn pair<I: serde_json::value::Index>(v: &Value, a: I, b: I) -> Option<Xz> {
    Some((v.get(a)?.as_f64()?, v.get(b)?.as_f64()?))
}

fn b(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A list field; anything that is no array counts as an empty list.
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    match v.get(k) {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn xz(v: &Value) -> Option<Xz> {
    match v {
        Value::Object(_) => Some((f(v, "x"), f(v, "z"))),
        Value::Array(_) => pair(v, 0, 1),
        _ => None,
    }
}

fn resource(v: Option<&Value>) -> Resource {
    match v {
        Some(r) => Resource {
            current: f(r, "current"),
            storage: f(r, "storage"),
            income: f(r, "income"),
            expense: f(r, "expense"),
            pull: r.get("pull").and_then(Value::as_f64),
        },
        None => Resource::default(),
    }
}

fn def_msg(d: &Value) -> DefMsg {
    DefMsg {
        name: s(d, "name"),
        human: s(d, "human"),
        metal: f(d, "metal"),
        energy: f(d, "energy"),
        build_time: f(d, "build_time"),
        max_hp: f(d, "max_hp"),
        speed: f(d, "speed"),
        builder: b(d, "builder"),
        factory: b(d, "factory"),
        extractor: b(d, "extractor"),
        commander: b(d, "commander"),
        build_options: list(d, "build_options")
            .iter()
            .filter_map(|o| o.as_str().map(String::from))
            .collect(),
        weapons: i(d, "weapons"),
        ground_weapons: i(d, "ground_weapons"),
        range: f(d, "range"),
        ground_range: d
            .get("ground_range")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| f(d, "range")),
        air_range: d
            .get("air_range")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| f(d, "range")),
        air: b(d, "air"),
        water: b(d, "water"),
        geo: b(d, "geo"),
        energy_make: f(d, "energy_make"),
        wind: f(d, "wind"),
        build_speed: f(d, "build_speed"),
        dps: f(d, "dps"),
        water_range: f(d, "water_range"),
        water_dps: f(d, "water_dps"),
        tidal: f(d, "tidal"),
        min_water_depth: d.get("min_water_depth").and_then(Value::as_f64),
        max_water_depth: d.get("max_water_depth").and_then(Value::as_f64),
        build_distance: f(d, "build_distance"),
        reload_time: f(d, "reload_time"),
        sight: f(d, "sight"),
        sonar: d.get("sonar").and_then(Value::as_f64),
        shot_speed: d.get("shot_speed").and_then(Value::as_f64),
        ballistic: b(d, "ballistic"),
        shot_gravity: f(d, "shot_gravity"),
        radius: f(d, "radius"),
        move_class: s(d, "move"),
        height: f(d, "height"),
        air_dps: f(d, "air_dps"),
        radar_range: f(d, "radar_range"),
        jammer_range: f(d, "jammer_range"),
        stealth: b(d, "stealth"),
        energy_per_shot: f(d, "energy_per_shot"),
        converter_capacity: f(d, "converter_capacity"),
        intercept_range: d.get("intercept_range").and_then(Value::as_f64),
        nuke_radius: d.get("nuke_radius").and_then(Value::as_f64),
        mass: d.get("mass").and_then(Value::as_f64),
        foot: d
            .get("foot")
            .and_then(Value::as_f64)
            .map_or(0, |v| v.round() as i64),
        no_transport: b(d, "no_transport"),
        transport: d.get("transport").and_then(Value::as_array).map(|a| {
            let n = |k: usize| a.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            TransportDef {
                capacity: n(0),
                max_mass: n(1),
                min_mass: n(2),
                max_size: n(3),
                min_size: n(4),
            }
        }),
    }
}

fn weapon(u: &Value) -> WeaponState {
    WeaponState {
        reload_s: u.get("reload_s").and_then(Value::as_f64),
        wtarget: u.get("wtarget").and_then(Value::as_i64),
        wtarget_set: u.get("wtarget_set").and_then(Value::as_bool),
        fire_state: u.get("fire_state").and_then(Value::as_i64),
        manual_ready: u.get("manual_ready").and_then(Value::as_bool),
    }
}

/// A unit's `stock`, `[ready, queued]`.
fn stock(u: &Value) -> Option<(i64, i64)> {
    let a = u.get("stock")?.as_array()?;
    Some((whole(a.first()?)?.max(0), whole(a.get(1)?)?.max(0)))
}

/// The terrain message's rows of one field, flattened (z outer); empty when a row is missing or of another length than
/// `nx`.
fn rows(v: &Value, k: &str, nx: usize, nz: usize) -> Vec<f32> {
    let rs = list(v, k);
    if rs.len() != nz {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(nx * nz);
    for r in rs {
        let Some(a) = r.as_array() else {
            return Vec::new();
        };
        if a.len() != nx {
            return Vec::new();
        }
        out.extend(a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32));
    }
    out
}

/// A `terrain` message.
fn terrain(v: &Value) -> TerrainMsg {
    let nx = i(v, "nx").max(0) as usize;
    let nz = i(v, "nz").max(0) as usize;
    let classes = list(v, "classes")
        .iter()
        .filter(|c| !s(c, "name").is_empty())
        .map(|c| {
            (
                s(c, "name"),
                MoveClassMsg {
                    family: i(c, "family"),
                    max_slope: f(c, "max_slope"),
                    depth: f(c, "depth"),
                    xsize: i(c, "xsize"),
                    zsize: i(c, "zsize"),
                    submerged: c.get("submerged").and_then(Value::as_bool),
                },
            )
        })
        .collect();
    TerrainMsg {
        frame: i(v, "frame"),
        cell: i(v, "cell"),
        nx,
        nz,
        water_damage: f(v, "water_damage"),
        h: rows(v, "h", nx, nz),
        lo: rows(v, "lo", nx, nz),
        hi: rows(v, "hi", nx, nz),
        slope: rows(v, "s", nx, nz)
            .into_iter()
            .map(|x| x / 1000.0)
            .collect(),
        block: rows(v, "b", nx, nz)
            .into_iter()
            .map(|x| x.max(0.0) as u8)
            .collect(),
        classes,
        ms: f(v, "ms"),
    }
}

/// A unit's `jobs`, where the state carries them.
fn jobs(u: &Value) -> Option<Vec<JobMsg>> {
    match u.get("jobs") {
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|j| JobMsg {
                    cmd: s(j, "cmd"),
                    def: j.get("def").and_then(Value::as_str).map(String::from),
                    target: j.get("target").and_then(Value::as_i64),
                    at: match (
                        j.get("x").and_then(Value::as_f64),
                        j.get("z").and_then(Value::as_f64),
                    ) {
                        (Some(x), Some(z)) => Some((x, z)),
                        _ => None,
                    },
                    feature: j.get("feature").and_then(Value::as_i64),
                })
                .collect(),
        ),
        // An empty object counts as an empty list.
        Some(Value::Object(o)) if o.is_empty() => Some(Vec::new()),
        _ => None,
    }
}

/// A factory's `production`, where the state carries it: `[{"def", "n"}, ...]`.
fn production(u: &Value) -> Option<Vec<(String, i64)>> {
    match u.get("production") {
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|p| (s(p, "def"), i(p, "n").max(0)))
                .filter(|(d, n)| !d.is_empty() && *n > 0)
                .collect(),
        ),
        Some(Value::Object(o)) if o.is_empty() => Some(Vec::new()),
        _ => None,
    }
}

/// A unit's `states` (PROTOCOL.md), each only where sent.
fn unit_states(u: &Value) -> Option<UnitStates> {
    let st = u.get("states").filter(|v| v.is_object())?;
    let flag = |k: &str| {
        st.get(k).and_then(|v| {
            v.as_bool()
                .or_else(|| v.as_i64().map(|n| n != 0))
                .or_else(|| v.as_f64().map(|n| n != 0.0))
        })
    };
    Some(UnitStates {
        move_state: st.get("move").and_then(Value::as_i64),
        on: flag("on"),
        repeat: flag("repeat"),
        priority: st.get("priority").and_then(Value::as_i64),
        wait: flag("wait"),
        auto_repair: st.get("autorepair").and_then(Value::as_i64),
        idle_mode: st.get("idlemode").and_then(Value::as_i64),
        trajectory: st.get("trajectory").and_then(Value::as_i64),
        cloak: flag("cloak"),
        cloaked: flag("cloaked"),
    })
}

/// The state's `features`, where it carries them.
fn features(v: &Value) -> Option<Vec<FeatureMsg>> {
    let list = match v.get("features") {
        Some(Value::Array(a)) => a.as_slice(),
        Some(Value::Object(o)) if o.is_empty() => &[],
        _ => return None,
    };
    Some(
        list.iter()
            .map(|g| FeatureMsg {
                id: i(g, "id"),
                def: s(g, "def"),
                x: f(g, "x"),
                z: f(g, "z"),
                metal: f(g, "metal"),
                energy: f(g, "energy"),
                rez: g
                    .get("rez")
                    .and_then(Value::as_str)
                    .filter(|r| !r.is_empty())
                    .map(String::from),
            })
            .collect(),
    )
}

/// A unit's status fields.
fn status(u: &Value) -> StatusMsg {
    StatusMsg {
        para: f(u, "para"),
        stun: f(u, "stun") != 0.0 || b(u, "stun"),
        capture: f(u, "capture"),
        selfd: f(u, "selfd"),
        shield: f(u, "shield"),
    }
}

fn state(v: &Value) -> State {
    let res = v.get("resources");
    State {
        seq: i(v, "seq"),
        frame: i(v, "frame"),
        metal: resource(res.and_then(|r| r.get("metal"))),
        energy: resource(res.and_then(|r| r.get("energy"))),
        units: list(v, "units")
            .iter()
            .map(|u| UnitMsg {
                id: i(u, "id"),
                def: s(u, "def"),
                x: f(u, "x"),
                z: f(u, "z"),
                hp: f(u, "hp"),
                max_hp: f(u, "max_hp"),
                build: u.get("build").and_then(Value::as_f64).unwrap_or(1.0),
                queue: i(u, "queue"),
                idle: b(u, "idle"),
                building: u.get("building").and_then(Value::as_i64).unwrap_or(-1),
                pending: u.get("pending").and_then(Value::as_i64),
                vel: pair(u, "vx", "vz"),
                reloaded: u.get("reloaded").and_then(Value::as_bool),
                jobs: jobs(u),
                weapon: weapon(u),
                production: production(u),
                states: unit_states(u),
                stock: stock(u),
                carrier: u.get("carrier").and_then(Value::as_i64),
                status: status(u),
            })
            .collect(),
        enemies: list(v, "enemies")
            .iter()
            .map(|e| EnemyMsg {
                id: i(e, "id"),
                def: e.get("def").and_then(Value::as_str).map(String::from),
                team: i(e, "team"),
                x: f(e, "x"),
                z: f(e, "z"),
                vel: pair(e, "vx", "vz"),
                hp: e.get("hp").and_then(Value::as_f64),
                max_hp: e.get("max_hp").and_then(Value::as_f64),
                svel: pair(e, "svx", "svz"),
                bp: e.get("bp").and_then(Value::as_f64),
                son: b(e, "son") || e.get("son").and_then(Value::as_i64).is_some_and(|v| v != 0),
                status: status(e),
                carrier: e.get("carrier").and_then(Value::as_i64),
            })
            .collect(),
        hits: list(v, "hits")
            .iter()
            .map(|h| HitMsg {
                unit: i(h, "unit"),
                damage: f(h, "damage"),
                frame: i(h, "frame"),
                attacker: h.get("attacker").and_then(Value::as_i64),
                attacker_def: h
                    .get("attacker_def")
                    .and_then(Value::as_str)
                    .map(String::from),
                attacker_at: pair(h, "ax", "az"),
            })
            .collect(),
        gone: list(v, "gone").iter().filter_map(Value::as_i64).collect(),
        defs: list(v, "defs").iter().map(def_msg).collect(),
        spots: list(v, "metal_spots")
            .iter()
            .map(|p| SpotMsg {
                x: f(p, "x"),
                z: f(p, "z"),
                worth: f(p, "worth"),
                free: b(p, "free"),
                edge: f(p, "edge"),
            })
            .collect(),
        events: list(v, "events")
            .iter()
            .map(|e| EventMsg {
                kind: s(e, "type"),
                unit: i(e, "unit"),
                def: s(e, "def"),
                frame: i(e, "frame"),
                order: i(e, "order"),
                cmd: s(e, "cmd"),
                reason: s(e, "reason"),
                ack: e.get("ack").and_then(Value::as_i64),
                carrier: e.get("carrier").and_then(Value::as_i64),
            })
            .collect(),
        lag: match v.get("lag") {
            Some(g @ Value::Object(_)) => Some(Lag {
                n: i(g, "n"),
                sum: i(g, "sum"),
                max: i(g, "max"),
                le3: i(g, "le3"),
                le30: i(g, "le30"),
            }),
            _ => None,
        },
        features: features(v),
        micro_all: b(v, "micro_units"),
        projectiles: list(v, "projectiles")
            .iter()
            .map(|p| ProjMsg {
                id: i(p, "id"),
                x: f(p, "x"),
                z: f(p, "z"),
                vx: f(p, "vx"),
                vz: f(p, "vz"),
                speed: f(p, "speed"),
                tracks: b(p, "tracks"),
                beam: b(p, "beam"),
                aoe: f(p, "aoe"),
            })
            .collect(),
        fire: list(v, "fire")
            .iter()
            .map(|x| FireMsg {
                unit: i(x, "unit"),
                shots: i(x, "shots").max(0),
                last: x.get("last").and_then(whole),
                xp: f(x, "xp").max(0.0),
            })
            .collect(),
        nuke_launch: v.get("nuke_launch").and_then(whole),
        conversion: v.get("conversion").and_then(Value::as_f64),
    }
}

fn hello(v: &Value) -> Hello {
    let size = v.get("map_size").and_then(xz).unwrap_or((0.0, 0.0));
    let wind = v.get("wind");
    Hello {
        bridge: s(v, "bridge"),
        engine: s(v, "engine"),
        game: s(v, "game"),
        map: s(v, "map"),
        map_size: size,
        team: i(v, "team"),
        ally_team: i(v, "ally_team"),
        frame: i(v, "frame"),
        frames_per_second: match i(v, "frames_per_second") {
            0 => 30,
            n => n,
        },
        state_every: match i(v, "state_every") {
            0 => 30,
            n => n,
        },
        lockstep: b(v, "lockstep"),
        start_positions: list(v, "start_positions").iter().filter_map(xz).collect(),
        start_teams: list(v, "start_teams")
            .iter()
            .filter_map(|t| Some((i(t, "team"), i(t, "ally_team"))))
            .collect(),
        start: v.get("start").and_then(xz),
        wind: wind.map_or((0.0, 0.0), |w| (f(w, "min"), f(w, "max"))),
        tidal: f(v, "tidal"),
        gravity: v.get("gravity").and_then(Value::as_f64),
        extractor_radius: v
            .get("extractor_radius")
            .and_then(Value::as_f64)
            .filter(|r| *r > 0.0),
    }
}

/// Parses one line from the bridge.
pub fn parse(line: &str) -> Result<Msg, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("unreadable message: {e}"))?;
    let ty = s(&v, "type");
    let ver = i(&v, "v");
    if ver != VERSION {
        return Ok(Msg::Other(ty, ver));
    }
    Ok(match ty.as_str() {
        "hello" => Msg::Hello(hello(&v)),
        "state" => Msg::State(Box::new(state(&v))),
        "micro" => Msg::Micro(Box::new(state(&v))),
        "terrain" => Msg::Terrain(Box::new(terrain(&v))),
        "game_over" => Msg::GameOver {
            frame: i(&v, "frame"),
            winners: list(&v, "winners")
                .iter()
                .filter_map(Value::as_i64)
                .collect(),
            won: b(&v, "won"),
        },
        "bye" => Msg::Bye {
            frame: i(&v, "frame"),
            reason: s(&v, "reason"),
        },
        _ => Msg::Other(ty, ver),
    })
}

/// One order for the bridge (PROTOCOL.md, "orders").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Order {
    pub unit: i64,
    /// The command, as PROTOCOL.md lists them.
    pub cmd: &'static str,
    pub def: Option<String>,
    pub at: Option<(i64, i64)>,
    pub facing: Option<i64>,
    pub target: Option<i64>,
    pub search: Option<i64>,
    pub spacing: Option<i64>,
    /// A move put at the front of the unit's queue: its earlier orders go on after it.
    pub front: bool,
    /// Appended to the unit's queue instead of replacing it (the protocol's `queue: true`, the engine's shift). Never
    /// set on a factory's production: the engine reads shift there as five units.
    pub queue: bool,
    /// The state an order sets: `fire_state` 0 hold fire, 1 return fire, 2 fire at will, 3 fire at all; `move_state` 0
    /// hold position, 1 maneuver, 2 roam; `on_off`, `repeat` and `cloak` 0 off, 1 on; `priority` 0 low, 1 high; `wait`
    /// 0 lifted, 1 waiting; `auto_repair` 0 to 3; `idle_mode` 0 fly, 1 land; `stockpile` the missiles the launcher is
    /// to hold, ready and queued together.
    pub state: Option<i64>,
    /// A factory's `build`: how many units (the bridge gives the engine's 100, 20, 5 and 1 steps); with `remove`, that
    /// many taken out of its queue (the engine's right button).
    pub count: Option<i64>,
    pub remove: bool,
    /// A `reclaim`'s or `resurrect`'s feature (the engine's id, not offset), and an area's radius (with `x`, `z`).
    pub feature: Option<i64>,
    pub radius: Option<i64>,
    /// A micro hold command's cause or why, as the record names it (`low`, `mend`, `found`, `healed`, `quiet`,
    /// `timeout`, `rep_unsafe`, `rep_lost`, ...).
    pub why: Option<String>,
    /// A `micro_hold`'s most patients a repairer may have (the host's check; not sent).
    pub per: Option<i64>,
}

impl Order {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("unit".into(), json!(self.unit));
        m.insert("cmd".into(), json!(self.cmd));
        if self.front {
            m.insert("front".into(), json!(true));
        }
        if self.queue {
            m.insert("queue".into(), json!(true));
        }
        if let Some(d) = &self.def {
            m.insert("def".into(), json!(d));
        }
        if let Some((x, z)) = self.at {
            m.insert("x".into(), json!(x));
            m.insert("z".into(), json!(z));
        }
        if let Some(fc) = self.facing {
            m.insert("facing".into(), json!(fc));
        }
        if let Some(t) = self.target {
            m.insert("target".into(), json!(t));
        }
        if let Some(r) = self.search {
            m.insert("search".into(), json!(r));
        }
        if let Some(r) = self.spacing {
            m.insert("spacing".into(), json!(r));
        }
        if let Some(s) = self.state {
            m.insert("state".into(), json!(s));
        }
        if let Some(n) = self.count {
            m.insert("count".into(), json!(n));
        }
        if self.remove {
            m.insert("remove".into(), json!(true));
        }
        if let Some(f) = self.feature {
            m.insert("feature".into(), json!(f));
        }
        if let Some(r) = self.radius {
            m.insert("radius".into(), json!(r));
        }
        if let Some(w) = &self.why {
            m.insert("why".into(), json!(w));
        }
        Value::Object(m)
    }
}

/// Whether the bridge gets the order: a unit's note and its trade posture are the host's own. The bridge numbers the
/// orders it refuses by the message, so what the host keeps of a message goes by this too.
pub fn is_sent(o: &Order) -> bool {
    o.cmd != "micro_note" && o.cmd != "micro_trade"
}

/// The `orders` message answering state `ack`.
pub fn orders_line(ack: i64, orders: &[Order]) -> String {
    let list: Vec<Value> = orders
        .iter()
        .filter(|o| is_sent(o))
        .map(Order::to_json)
        .collect();
    json!({"v": VERSION, "type": "orders", "ack": ack, "orders": list}).to_string()
}

/// The `config` message the host sends after the hello (PROTOCOL.md, "config"): `fields` (main.rs's `config_fields`)
/// under the protocol's version and type.
pub fn config_line(mut fields: serde_json::Map<String, serde_json::Value>) -> String {
    fields.insert("v".into(), json!(VERSION));
    fields.insert("type".into(), json!("config"));
    serde_json::Value::Object(fields).to_string()
}

/// The `terrain_ask` message: the bridge answers it once, right after a state, with the map's terrain in cells of about
/// `cell` elmos (a multiple of 16, the engine's slope map; at least 16).
pub fn terrain_ask_line(cell: i64) -> String {
    json!({"v": VERSION, "type": "terrain_ask", "cell": cell}).to_string()
}

/// A `log` message: the bridge writes it into the game's log.
pub fn log_line(text: &str) -> String {
    json!({"v": VERSION, "type": "log", "text": text}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_with_and_without_the_newer_fields() {
        let old = r#"{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.1.0","map":"M","map_size":[6144,4096],"team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true}"#;
        let Msg::Hello(h) = parse(old).unwrap() else {
            panic!("a hello")
        };
        assert_eq!(h.map_size, (6144.0, 4096.0));
        assert!(h.lockstep);
        assert!(h.start.is_none() && h.start_positions.is_empty() && h.start_teams.is_empty());
        let new = r#"{"v":1,"type":"hello","map_size":[100,200],"start_positions":[{"x":1,"z":2},{"x":3,"z":4}],"start":{"x":1,"z":2},"wind":{"min":5,"max":15},"start_teams":[{"team":0,"ally_team":0},{"team":1,"ally_team":2}]}"#;
        let Msg::Hello(h) = parse(new).unwrap() else {
            panic!("a hello")
        };
        assert_eq!(h.start_positions, vec![(1.0, 2.0), (3.0, 4.0)]);
        assert_eq!(h.start_teams, vec![(0, 0), (1, 2)]);
        assert_eq!(h.start, Some((1.0, 2.0)));
        assert_eq!(h.wind, (5.0, 15.0));
        assert_eq!(h.state_every, 30);
    }

    #[test]
    fn tidal_and_water_fields_are_parsed_and_optional() {
        // The hello's tidal strength and a definition's tidal rating and water weapon figures; 0 where not sent.
        let Msg::Hello(h) =
            parse(r#"{"v":1,"type":"hello","map_size":[100,200],"tidal":14}"#).unwrap()
        else {
            panic!("a hello")
        };
        assert_eq!(h.tidal, 14.0);
        let Msg::Hello(h) = parse(r#"{"v":1,"type":"hello","map_size":[100,200]}"#).unwrap() else {
            panic!("a hello")
        };
        assert_eq!(h.tidal, 0.0);
        let line = r#"{"v":1,"type":"state","seq":1,"frame":0,"units":[],"enemies":[],"defs":[{"name":"eel","range":500,"ground_range":0,"dps":0,"water_range":500,"water_dps":85.5},{"name":"tide","tidal":1}],"events":[]}"#;
        let Msg::State(st) = parse(line).unwrap() else {
            panic!("a state")
        };
        assert_eq!(st.defs[0].water_range, 500.0);
        assert_eq!(st.defs[0].water_dps, 85.5);
        assert_eq!(st.defs[0].tidal, 0.0);
        assert_eq!(st.defs[1].tidal, 1.0);
        assert_eq!(st.defs[1].water_range, 0.0);
        assert_eq!(st.defs[1].water_dps, 0.0);
        let old = r#"{"v":1,"type":"state","seq":1,"frame":0,"units":[],"enemies":[],"defs":[{"name":"eel","range":500,"ground_range":500,"dps":85.5}],"events":[]}"#;
        let Msg::State(st) = parse(old).unwrap() else {
            panic!("a state")
        };
        assert_eq!(st.defs[0].ground_range, 500.0);
        assert_eq!((st.defs[0].water_range, st.defs[0].water_dps), (0.0, 0.0));
        assert_eq!(st.defs[0].tidal, 0.0);
    }

    #[test]
    fn water_depth_fields_are_parsed_and_optional() {
        // A definition's water depths it may stand in (`min_water_depth`, `max_water_depth`); no limit where not sent.
        let line = r#"{"v":1,"type":"state","seq":1,"frame":0,"units":[],"enemies":[],"defs":[{"name":"sy","min_water_depth":30,"max_water_depth":10000000},{"name":"hp","min_water_depth":-10000000,"max_water_depth":0},{"name":"tide","min_water_depth":20}],"events":[]}"#;
        let Msg::State(st) = parse(line).unwrap() else {
            panic!("a state")
        };
        assert_eq!(st.defs[0].min_water_depth, Some(30.0));
        assert_eq!(st.defs[0].max_water_depth, Some(10000000.0));
        assert_eq!(st.defs[1].min_water_depth, Some(-10000000.0));
        assert_eq!(st.defs[1].max_water_depth, Some(0.0));
        assert_eq!(st.defs[2].min_water_depth, Some(20.0));
        assert_eq!(st.defs[2].max_water_depth, None);
    }

    #[test]
    fn terrain_reads_submerged() {
        // A terrain class's `submerged`: Some(true), Some(false), or, where absent, None.
        let line = r#"{"v":1,"type":"terrain","frame":30,"cell":16,"nx":1,"nz":1,"water_damage":0,"classes":[{"name":"a","family":3,"submerged":true},{"name":"b","family":3,"submerged":false},{"name":"c","family":3}],"h":[[5]],"lo":[[5]],"hi":[[5]],"s":[[0]],"ms":1}"#;
        let Msg::Terrain(t) = parse(line).unwrap() else {
            panic!("a terrain message")
        };
        assert_eq!(t.classes["a"].submerged, Some(true));
        assert_eq!(t.classes["b"].submerged, Some(false));
        assert_eq!(t.classes["c"].submerged, None);
    }

    #[test]
    fn empty_lists_may_come_as_empty_objects() {
        let line = r#"{"v":1,"type":"state","seq":2,"frame":30,"units":{},"enemies":{},"defs":{},"metal_spots":{},"events":{}}"#;
        let Msg::State(st) = parse(line).unwrap() else {
            panic!("a state")
        };
        assert_eq!((st.seq, st.frame), (2, 30));
        assert!(st.units.is_empty() && st.enemies.is_empty() && st.events.is_empty());
    }

    #[test]
    fn other_versions_and_types_are_reported_not_parsed() {
        assert_eq!(
            parse(r#"{"v":2,"type":"state"}"#).unwrap(),
            Msg::Other("state".into(), 2)
        );
        assert_eq!(
            parse(r#"{"v":1,"type":"news"}"#).unwrap(),
            Msg::Other("news".into(), 1)
        );
        assert!(parse("not json").is_err());
    }

    #[test]
    fn orders_carry_only_the_fields_set() {
        let o = Order {
            unit: 7,
            cmd: "build",
            def: Some("armmex".into()),
            at: Some((960, 3456)),
            ..Order::default()
        };
        let line = orders_line(3, &[o]);
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["ack"], 3);
        assert_eq!(v["orders"][0]["def"], "armmex");
        assert_eq!(v["orders"][0]["x"], 960);
        assert!(v["orders"][0].get("target").is_none());
        let g: Value = serde_json::from_str(&log_line("a \"quoted\"\nline")).unwrap();
        assert_eq!(g["type"], "log");
        assert_eq!(g["text"], "a \"quoted\"\nline");
        assert!(!log_line("a\nb").contains('\n'));
    }

    #[test]
    fn game_over_and_bye() {
        assert_eq!(
            parse(r#"{"v":1,"type":"game_over","frame":900,"winners":[1],"won":false}"#).unwrap(),
            Msg::GameOver {
                frame: 900,
                winners: vec![1],
                won: false
            }
        );
        assert_eq!(
            parse(r#"{"v":1,"type":"bye","frame":901,"reason":"shutdown"}"#).unwrap(),
            Msg::Bye {
                frame: 901,
                reason: "shutdown".into()
            }
        );
    }
}
