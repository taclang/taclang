// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's model of the game, kept across messages: the unit types (from the definitions the bridge sends once), our
//! units, the enemy units seen and remembered, the metal spots, the start positions, the resources, and the build
//! orders given but not started yet. Positions are whole elmos; every set the binding reads is in ascending id order.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::counters::Counters;
use crate::protocol::{DefMsg, Hello, HitMsg, ProjMsg, Resource, State, WeaponState};

/// A unit type's class (the binding's `unit_class`), derived from its definition in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Commander,
    Constructor,
    Factory,
    Combat,
    Extractor,
    EnergyMaker,
    Defence,
    Other,
    Spy,
}

impl Class {
    pub const ALL: [Class; 9] = [
        Class::Commander,
        Class::Constructor,
        Class::Factory,
        Class::Combat,
        Class::Extractor,
        Class::EnergyMaker,
        Class::Defence,
        Class::Other,
        Class::Spy,
    ];

    /// The class's name in the binding's `enum unit_class`.
    pub fn name(self) -> &'static str {
        match self {
            Class::Commander => "commander",
            Class::Constructor => "constructor",
            Class::Factory => "factory",
            Class::Combat => "combat",
            Class::Extractor => "extractor",
            Class::EnergyMaker => "energy_maker",
            Class::Defence => "defence",
            Class::Other => "other",
            Class::Spy => "spy",
        }
    }

    /// The class of a definition: a commander; a factory; an extractor; a spy bot (`SPIES`); a mobile builder; a mobile
    /// armed unit that builds nothing; an immobile armed unit; a type that makes energy (constant, wind at the map's
    /// mean, or tidal at the map's tidal strength); anything else.
    pub fn of(d: &DefMsg) -> Class {
        let mobile = d.speed > 0.0;
        if d.commander {
            Class::Commander
        } else if d.factory {
            Class::Factory
        } else if d.extractor {
            Class::Extractor
        } else if SPIES.contains(&d.name.as_str()) {
            Class::Spy
        } else if d.builder && mobile {
            Class::Constructor
        } else if mobile && d.weapons > 0 && !d.builder {
            Class::Combat
        } else if !mobile && d.weapons > 0 {
            Class::Defence
        } else if d.energy_make > 0.0 || d.wind > 0.0 || d.tidal > 0.0 {
            Class::EnergyMaker
        } else {
            Class::Other
        }
    }
}

/// The armed definitions the game shows to the enemy as another (BAR's `decoyfor`): (the definition
/// shown, the real one). The pop-up turrets of the three factions; the decoy commanders and the decoy fusion are the
/// other way round (an unarmed unit shown as a real one) and are left as shown.
pub const DECOYS: [(&str, &str); 3] = [
    ("armdrag", "armclaw"),
    ("cordrag", "cormaw"),
    ("legdrag", "legdtr"),
];

/// Spy bots: the game calls them builders, but they build, repair and guard nothing.
pub const SPIES: [&str; 3] = ["armspy", "corspy", "legaspy"];

/// A unit type: its definition, its class and its build options as type ids.
#[derive(Debug, Clone)]
pub struct UnitType {
    pub def: DefMsg,
    pub class: Class,
    pub options: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnUnit {
    pub id: i64,
    pub ty: usize,
    pub x: i64,
    pub z: i64,
    /// Health in percent of the maximum.
    pub hp_pct: f64,
    /// Its health (the unit's own maximum may exceed its type's: experience).
    pub hp: f64,
    pub done: bool,
    pub idle: bool,
    pub queue: i64,
    pub building: i64,
    /// (micro states) Its velocity in elmos per second, as of `moved` (the frame it was read; 0: never).
    pub vel: (f64, f64),
    pub moved: i64,
    /// (micro states) Its first weapon is loaded; `None`: not reported.
    pub reloaded: Option<bool>,
    /// The weapon state the last message with one carried.
    pub weapon: WeaponState,
    /// A factory's production queue as the engine holds it, in order: runs of one type with their counts. `Some(empty)`
    /// for a factory whose queue is empty; `None` where it is not known (no factory, or a queue the bridge sent without
    /// its production).
    pub production: Option<Vec<(usize, i64)>>,
    /// The orders on their way to it (`pending`).
    pub pending: i64,
}

/// A feature the player sees (a wreck, a heap, a rock, a tree): its definition's name, its place, the metal and energy
/// a reclaim gives now, and the unit type a resurrection makes of it (`None`: none, or a definition the bridge has not
/// sent).
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub id: i64,
    pub def: String,
    pub x: i64,
    pub z: i64,
    pub metal: f64,
    pub energy: f64,
    pub rez: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnemyMem {
    pub id: i64,
    /// `None`: seen only as a radar blip.
    pub ty: Option<usize>,
    pub x: i64,
    pub z: i64,
    /// The think it was last seen in.
    pub seen: i64,
    /// (micro states) Its velocity in elmos per second as of `moved` (the frame it was read; 0: never), its health
    /// where the player could read it.
    pub vel: (f64, f64),
    pub moved: i64,
    pub hp: Option<f64>,
    /// Its velocity as a full state last read it in sight (elmos per second) and that state's frame (0: never). Read
    /// only by `enemy_speed`, `enemy_heading` and `enemy_ahead`, which take the newer of this and the micro states'
    /// `vel`.
    pub svel: (f64, f64),
    pub smoved: i64,
    /// The frame of the last message that listed it with its type (in sight, or a radar contact whose type the engine
    /// shows); 0: never. Read only by `in_view`.
    pub typed_frame: i64,
    /// Its build progress (0 to 1) when a full state last showed it in sight still being built; none: finished when
    /// last seen in sight, or never read (a radar blip). Read by `enemy_built` and the model's obs.
    pub bp: Option<f64>,
    /// The frame of the newest full state that listed it as a contact our sonar covers (`son`); 0: never. The micro
    /// states do not touch it. Read only by `in_sonar`, against `World::last_full_frame`.
    pub son_frame: i64,
}

impl EnemyMem {
    /// Its velocity as last read in sight, from a full state or a micro state, whichever came later; never read: none.
    pub fn velocity(&self) -> Option<(f64, f64)> {
        match (self.moved, self.smoved) {
            (0, 0) => None,
            (m, s) if m >= s => Some(self.vel),
            _ => Some(self.svel),
        }
    }
}

/// What hit one of our units lately: the last hit's frame, the health lost within the host's hit memory, and the last
/// attacker the engine named (with its place when it hit).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HitMem {
    pub frame: i64,
    /// (frame, damage) of the hits within the memory, oldest first.
    pub hits: Vec<(i64, f64)>,
    pub attacker: Option<i64>,
    pub attacker_ty: Option<usize>,
    pub attacker_at: Option<(i64, i64)>,
    /// The attacker stood beyond the unit's weapon range when it hit (its range against the attacker), or was not seen
    /// (a sign of being kited); the frame of the last such hit.
    pub outranged_frame: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub x: i64,
    pub z: i64,
    pub worth: i64,
    pub free: bool,
    /// The bridge's `edge` (`SpotMsg`), elmos; 0: none.
    pub edge: i64,
}

/// A build order given and not started yet (`ordered(class)`).
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub builder: i64,
    pub ty: usize,
    pub class: Class,
    pub since: i64,
}

/// One job in a unit's command queue as the host keeps it: its kind (`build`, `repair`, `guard`, `reclaim`, `move`,
/// `fight`, `patrol`, `attack`, `other`), a build's type, its place where known, and a target unit (ours, an enemy's or
/// a feature's id, as the engine names it).
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub cmd: &'static str,
    pub ty: Option<usize>,
    pub at: Option<(i64, i64)>,
    pub target: Option<i64>,
    /// The feature a reclaim or a resurrection works on (the bridge's `feature`, or the host's own order).
    pub feature: Option<i64>,
}

/// The kind names a job may have.
pub const JOB_KINDS: [&str; 9] = [
    "build", "repair", "guard", "reclaim", "move", "fight", "patrol", "attack", "other",
];

/// A build job counts as the one a builder is on when the unit it builds is of the job's type and stands within this
/// many elmos of the job's place (the engine snaps a place to its build grid, and a search moves it).
pub const JOB_STARTED_ELMOS: i64 = 150;

/// An event of this think, as the binding's events see it.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// `finished`, `lost`, `refused`, `damaged` or `hurt`.
    pub name: &'static str,
    pub unit: i64,
    pub at: (i64, i64),
    /// What the bridge said (a refusal's reason, the unit's type; for `damaged` the attacker).
    pub note: String,
    /// `damaged`: the attacker (an enemy), the event's second argument; `hurt`: the attacker where the engine named one
    /// the player sees (its third argument, else none).
    pub by: Option<i64>,
    /// `hurt`: the health lost (its second argument).
    pub damage: Option<f64>,
}

impl Event {
    /// An event with no attacker and no damage.
    fn new(name: &'static str, unit: i64, at: (i64, i64), note: String) -> Self {
        Event {
            name,
            unit,
            at,
            note,
            by: None,
            damage: None,
        }
    }
}

/// How many full states' incomes `World::income_samples` keeps.
pub const INCOME_SAMPLES_MAX: usize = 60;

#[derive(Debug, Default)]
pub struct World {
    pub types: Vec<UnitType>,
    pub type_ids: BTreeMap<String, usize>,
    pub units: BTreeMap<i64, OwnUnit>,
    pub enemies: BTreeMap<i64, EnemyMem>,
    pub spots: Vec<Spot>,
    pub starts: Vec<(i64, i64)>,
    pub start: (i64, i64),
    /// The start of an opposing team, from the hello's `start_teams` (the start farthest from ours among the starts of
    /// teams on an ally team other than ours; none when no start opposes us), and whether the hello carried
    /// `start_teams` (without them `enemy_start()` takes the farthest start).
    pub enemy_start: Option<(i64, i64)>,
    pub enemy_start_known: bool,
    /// The types our units had in the first full state (the seed of `buildable_types()`), and whether they were taken;
    /// kept for the game.
    pub buildable_from: Vec<usize>,
    pub buildable_seeded: bool,
    pub map: (i64, i64),
    pub wind: (f64, f64),
    /// The map's tidal strength (the hello's `tidal`): `energy_yield` adds a type's tidal rating times it.
    pub tidal: f64,
    /// The map's gravity, elmos a second squared (the hello's `gravity`; `None` where not sent): `arc_clear` and
    /// `arc_site` test nothing without it.
    pub gravity: Option<f64>,
    /// The map's extractor radius, elmos (the hello's `extractor_radius`; `None` where not sent).
    pub extractor_radius: Option<i64>,
    pub metal: Resource,
    pub energy: Resource,
    /// The metal and energy income of the last full states (oldest first, at most `INCOME_SAMPLES_MAX`; one a game
    /// second at the bridge's default): `metal_income_mean`, `energy_income_mean`. Micro states carry no resources and
    /// add none.
    pub income_samples: std::collections::VecDeque<(f64, f64)>,
    pub pending: Vec<Pending>,
    /// The current think: the state's frame in game seconds.
    pub now: i64,
    pub frame: i64,
    /// The frame of the newest full state taken in (0: none); read by `in_sonar`.
    pub last_full_frame: i64,
    pub fps: i64,
    /// How long an enemy stays remembered after it was last seen, and an order counts as ordered (thinks).
    pub memory: i64,
    pub ordered_for: i64,
    /// How long an enemy that does not move (a known type of speed 0: a tower, an extractor, a factory) stays
    /// remembered (thinks; `host.building_memory_s`, default `memory`), and how near one of our finished units must
    /// stand to its place, beyond `memory`, for a building not reported there to count as gone (elmos, thousandths;
    /// `host.building_check_elmos`, default 250).
    pub building_memory: i64,
    pub building_check: i64,
    /// (`--building-memory until_seen_gone`) An enemy building is remembered, at its place and with its type, until one
    /// of our finished units stands within `building_check` of its place in a state that does not report it (its place
    /// is seen without it), or the bridge reports it destroyed; never by its age. Off: only the age counts.
    pub until_seen_gone: bool,
    /// (`--unit-memory until_seen_gone`) An enemy that is no building (a mobile unit, a radar blip) is remembered at
    /// its last place until a state does not report it while one of our finished units sees that place (stands within
    /// its type's sight; without a sight `building_check`), or it is reported destroyed, or `unit_memory` thinks passed
    /// since it was last seen (`host.unit_memory_s`, default 1,200). Off (the default): a unit is forgotten `memory`
    /// thinks after it was last seen, wherever that was.
    pub unit_until_seen_gone: bool,
    pub unit_memory: i64,
    /// Raise the `hurt` event (one per hit of ours, the damage and the attacker where known) only for texts that answer
    /// it (a reaction on it, or a loop woken by it).
    pub raise_hurt: bool,
    /// The counter table (empty: every strength is 0) and the share of our own units' value of a type that counts as
    /// already answering what that type answers (`host.counter_cover`, default 1).
    pub counters: Arc<Counters>,
    pub counter_cover: f64,
    /// The weight of enemy towers (class defence) in `counter_value` against mobile enemies (`host.counter_towers`,
    /// default 1; 0 answers the enemy's mobile army only).
    pub counter_towers: f64,
    /// The hits on our units, by unit; how long a hit is remembered (frames); how near a fighter's weapon range an
    /// enemy counts for `engaged` (elmos); how near each other engaged fighters form one fight (elmos).
    pub hits: BTreeMap<i64, HitMem>,
    pub hit_memory: i64,
    pub reach: f64,
    pub fight_link: f64,
    /// Derived once per update: our engaged fighters (ascending), the fights (each a list of its members, ascending,
    /// keyed by its first member), and per enemy the damage per second our engaged fighters within range of it can
    /// bring on it.
    pub engaged: Vec<i64>,
    pub fights: BTreeMap<i64, Vec<i64>>,
    pub fire_on: BTreeMap<i64, f64>,
    /// The orders the host sent for each recent message (by its `seq`): (unit, place), to place a refusal, which names
    /// its message (`ack`).
    pub sent: BTreeMap<i64, Vec<SentOrder>>,
    /// The units made since the game began, per type: (made, of them finished). A unit counts as made once, at the
    /// bridge's `created` event, or (a stream whose states carry no events: a decision case) the first state that shows
    /// it; finished at its `finished` event or the first state that shows it finished. The commander is no build: it
    /// never counts. Read only by `made` and `made_done`.
    pub made: BTreeMap<usize, (i64, i64)>,
    /// Our units counted in `made`, while they live: their type and whether they counted as finished.
    pub made_units: BTreeMap<i64, (usize, bool)>,
    /// The command queue of each unit of ours that is no factory, as the host knows it: where the state carries the
    /// engine's queue (`jobs`) and no order of the host is on its way to the unit, that queue; else the host's own
    /// orders (an order that replaces the queue starts it again, one with `queue` appends), cut to the engine's length
    /// from the front (the engine finishes its first job first) and to the build a builder is on. Read only by the
    /// queue queries (`queued_builds`, `queue_end`, `queued_at`, `current_command`, `command_at`, `command_unit`).
    pub queues: BTreeMap<i64, Vec<Job>>,
    /// Our mobile builders (class constructor, finished) that an armed enemy in sight reaches: within its weapon range
    /// against the builder plus `reach`. Derived with `engaged`; read only by `engaged_builders`.
    pub engaged_builders: Vec<i64>,
    /// Each unit's last step the host sent (a move at the front of its queue, from either layer): the frame and the
    /// point. Read only by `last_step_s` and `last_step`.
    pub steps: BTreeMap<i64, (i64, (i64, i64))>,
    /// The features the player sees, by id: the last list a state carried (the host's `config` asks for one every
    /// `host.features_every` states). Read only by the feature queries.
    pub features: BTreeMap<i64, Feature>,
    /// Our units' states as the bridge reported them (it sends a unit's states where they changed): move state, on or
    /// off, repeat, builder priority. Read only by the state queries and the state orders' repeat test.
    pub unit_states: BTreeMap<i64, crate::protocol::UnitStates>,
    /// Our launchers' missiles as the newest full state reports them: (ready, queued).
    pub stock: BTreeMap<i64, (i64, i64)>,
    /// The missiles last asked of each launcher (`note_order`): (count, frame).
    pub stock_sent: BTreeMap<i64, (i64, i64)>,
    /// The frame of the newest enemy nuclear launch the game told us of (`None`: never).
    pub nuke_launch: Option<i64>,
    /// Our units aboard a transport: unit -> transport, as the newest full state reports them.
    pub carried: BTreeMap<i64, i64>,
    /// Enemy units aboard our transports: enemy -> (transport, the frame the first full state showed it there), as the
    /// newest full state reports them.
    pub prey: BTreeMap<i64, (i64, i64)>,
    /// What befalls units, ours and enemies in sight, as the newest full state reports them; only those something
    /// befalls are kept.
    pub status: BTreeMap<i64, crate::protocol::StatusMsg>,
    /// The team's conversion level (0 to 1; `None`: not reported).
    pub conversion: Option<f64>,
    /// Our team (the hello's), and the seed of the draws (`--seed`, default 0): the texts' draws read `draw_seed`, a
    /// hash of both, so the two players of one game draw apart. Read only by draws.
    pub team: i64,
    pub seed: u64,
    /// The draws' state of the think (`compile::DrawState`): how often each draw without `once` drew. Begun at every
    /// think, full or micro, at its time: the micro thinks of one game second continue the full think's counts, a new
    /// second starts them at zero. Read only by draws.
    pub draws: taclang::compile::DrawState,
    /// Every enemy unit whose type was ever known, by id, until the bridge reports it destroyed (`gone`): never
    /// forgotten by age or out of sight. Read only by `enemy_value_seen` and `enemy_count_seen`.
    pub identified: BTreeMap<i64, usize>,
    /// The metal clusters: the spots grouped by `cluster_range` (thousandths of an elmo; spots within it of each other,
    /// by chains, are one cluster), in the order of their first spot, with their neighbours (the Delaunay graph of
    /// their centres). Computed when the spots' places change; read only by the cluster queries.
    pub cluster_range: i64,
    pub clusters: Vec<Cluster>,
    cluster_spots_at: Vec<(i64, i64)>,
    /// The second cluster set: the spots grouped by complete linkage (every two spots of a cluster within
    /// `cluster2_range` of each other; `host.cluster2_elmos`, default 1,500), in the order of their first spot, with
    /// their neighbours as for `clusters`. Computed with them; read only by `clusters2`, `cluster2_of` and the cluster
    /// queries given one of them (`Ent(CLUSTER, CLUSTER2_BASE + its index)`).
    pub cluster2_range: i64,
    pub clusters2: Vec<Cluster>,
    /// The texts' squads (squads.rs): changed only by the squad commands, at the end of a full think; a unit no longer
    /// ours leaves its squad at the next full think. Read only by the squad queries and the allocation.
    pub squads: crate::squads::Squads,
    /// The owner table (owners.rs): the texts' claims, changed by the arbiter; read by the owner queries.
    pub owners: crate::owners::Owners,
    /// The handovers between loops (board.rs): the requests and answers, the instances' proposals and plans; changed by
    /// the runtime, read by the handovers' queries.
    pub board: crate::board::Board,
    /// The started tasks (tasks.rs): the task loops, their running instances, the outcomes kept for the whole game, the
    /// loans out and the builds ordered `to:` a task; changed by the runtime, read by the task reads and the task
    /// queries.
    pub tasks: crate::tasks::Tasks,
    /// The micro layer's holds, by held unit: changed only by the hold commands, in the think that gives them; a held
    /// unit no longer ours ends its hold, a repairer no longer ours leaves it.
    pub micro_holds: BTreeMap<i64, MicroHold>,
    /// The units' own clocks: (unit, the enum value's index) -> the frame of its last `micro_stamp`.
    pub stamps: BTreeMap<(i64, i64), i64>,
    /// The units' own notes: (unit, the enum value's index) -> the point of its last `micro_note` and the frame it was
    /// noted (a squad tactic's rally and slot).
    pub notes: BTreeMap<(i64, i64), ((i64, i64), i64)>,
    /// The units' trade posture for focus fire: unit -> the frame of its last `micro_trade` (focus.rs `in_trade`:
    /// within `bar.ff_trade_s` of it).
    pub trade_posture: BTreeMap<i64, i64>,
    /// (`host.micro_units`) The definitions of the micro units: with any, the micro states carry every one of ours
    /// (finished) and every repairer of ours, so one missing from a micro state is gone.
    pub micro_defs: BTreeSet<String>,
    /// (with micro_projectiles) The enemy projectiles the player sees near our micro units, as the last message carried
    /// them (each message replaces them).
    pub projectiles: BTreeMap<i64, ProjMsg>,
    /// (`host.micro_projectiles_elmos`) How far around our micro units the bridge reports enemy projectiles (0: none).
    pub micro_projectiles: f64,
    /// (with `host.micro_units`) What the last full state left of the parts of the world a micro state changes, kept at
    /// the first micro state after it and put back before the next full state is taken in (the bridge carries in a full
    /// state every hit and every enemy gone since the last full state, micro states between or not): the full thinks
    /// see what they would see without the micro states, so the micro layer changes nothing but its own orders.
    pub full_view: Option<Box<FullView>>,
    /// (with `host.micro_units`) The hits on our units at the micro states' grain, for `hit_damage_in`: each micro
    /// state's hits, and of a full state's (a sum since the last full state) only what the micro states since it did
    /// not carry, at its last frame; `micro_since_full` sums the micro states' damage per unit since the last full
    /// state. (The full thinks read `hits`, the full states' sums, as without micro states.)
    pub micro_hits: BTreeMap<i64, Vec<(i64, f64)>>,
    pub micro_since_full: BTreeMap<i64, f64>,
    /// The threat-costed paths' grid cell in elmos (`host.path_cell_elmos`, default 64) and the share of an enemy
    /// commander's threat they count (`host.path_comm_share`, default 1). Read only by `threat_path_step`.
    pub path_cell: i64,
    pub path_comm_share: f64,
    /// The frame each enemy last hit one of our units (any message's hits that name the attacker, seen or not), for
    /// `enemy_hit_s`: a slow-reloading weapon's last volley. Read only by `enemy_hit_s`.
    pub enemy_hit_frames: BTreeMap<i64, i64>,
    /// The parameters' bar.* keys, for `type_param` (bar.<name>_<definition name>, else bar.<name>_default).
    pub type_params: BTreeMap<String, f64>,
    /// The `type_param` fields with a key named by a kind other than a unit's definition (`bar.<field>_<kind>`): only
    /// they look along the type's kinds (binding.rs `type_param_chain`).
    pub kind_param_fields: BTreeSet<String>,
    /// (focus fire; focus.rs) The weapon-target assignment of our micro units at the last state: each unit's enemy,
    /// each enemy's damage on its way (health), each unit's enemies in reach and the most other units of ours reaching
    /// one of them. Empty without `bar.ff_cover`.
    pub focus: BTreeMap<i64, i64>,
    pub focus_damage: BTreeMap<i64, f64>,
    pub focus_options: BTreeMap<i64, i64>,
    pub focus_mates: BTreeMap<i64, i64>,
    /// The posture of the model's group order holding a unit: 1 survive, 2 trade (no entry: no order). Set by
    /// `ModelLink::apply_order`, cleared with the order.
    pub model_posture: BTreeMap<i64, i64>,
    /// The goal of the model's group order holding a unit: a move, fight, scout, retreat or hold's last point, an
    /// attack's target where our side last knew it (no entry: no order, or an attack whose target is gone). Set when
    /// the order is made and after every full think (`ModelLink::update_orders`), cleared with the order.
    pub model_goal: BTreeMap<i64, (i64, i64)>,
    /// The frame each enemy was last the weapon target of one of our units (the units' `wtarget` in
    /// any message), for the aimed-kill memory (`forget_enemies`): kept apart from the full view, so the micro states'
    /// aims count in the full thinks. Entries older than a minute are dropped.
    pub aim_frames: BTreeMap<i64, i64>,
    /// The place of the match's first factory of ours (finished or not; the lowest id where several came in one state),
    /// kept for the whole match. Read by `factory_facing` (`bar.fx_first_side`).
    pub first_factory_at: Option<(i64, i64)>,
    /// The enemy shots seen near our micro units over the last `bar.sf_keep_tenths` tenths of a second (default 20),
    /// from every message's projectiles (beams left out, they carry no direction): kept apart from the full view. Read
    /// by `shot_from`.
    pub shots: Vec<Shot>,
    /// The hits on our units from fire they cannot answer, from the full states: the attacker not seen, or standing
    /// beyond the unit's own reach (the hit's `outranged` test): the hit's frame, our unit's place, the health lost.
    /// Kept `bar.bf_keep_s` seconds (default 60). Read by `blind_fire_near`.
    pub blind_hits: Vec<(i64, (i64, i64), f64)>,
    /// Our finished units destroyed lately: the frame, the place it was last seen, its metal. Kept `bar.lost_keep_s`
    /// seconds (default 600), and the unit's id. Read by `lost_near` and the model's scout orders.
    pub losses: Vec<(i64, (i64, i64), f64, i64)>,
    /// Our finished units destroyed, by the unit's own domain (`type_domain`): the frame, the domain (1 land, 2 water,
    /// 3 air), its metal. Kept as `losses` is. Read by `lost_in`.
    pub lost_dom: Vec<(i64, u8, f64)>,
    /// The enemies seen destroyed (`gl_gone`, so only while `bar.gl` is above 0), each death once, by their domain: the
    /// frame, the domain, the type's metal times the build share. Kept `bar.lost_keep_s` seconds. Read by `killed_in`.
    pub killed_dom: Vec<(i64, u8, f64)>,
    /// The front line (front.rs): computed at the full states while `bar.fl` is above 0; read by the `fl_*` queries.
    pub front: crate::front::Front,
    /// The dead zone (deadzone.rs): its evidence taken and its cells computed at the full states while `bar.dz` is
    /// above 0; read by the `dz_*` queries.
    pub deadzone: crate::deadzone::DeadZone,
    /// The seen age's grid (seen.rs): kept at the full states while `host.seen_cell_elmos` is above 0; read by
    /// `seen_age_s`.
    pub seen: crate::seen::Seen,
    /// The map's terrain (terrain.rs), once the bridge sent it; read by the terrain queries.
    pub terrain: crate::terrain::Terrain,
    /// Our units' fire as the full states report it, by unit while it is ours; read by `shots`, `fired_s` and
    /// `dealt_s`.
    pub fire_log: BTreeMap<i64, FireMem>,
    /// The build orders the bridge refused lately: the frame of the refusal and the order's place. Kept
    /// `bar.fx_refused_s` seconds (0, the default: none kept). Read by the host's factory search (`fx_search`), which
    /// leaves such a place out instead of asking it again every think.
    pub refused_builds: Vec<(i64, (i64, i64))>,
    /// The goal of the move or fight the host last sent each unit of ours (`note_order`; any other order, a stop, an
    /// idle or the unit's loss forgets it): an idle far from it is `unreached` (`update`).
    pub move_goals: BTreeMap<i64, (i64, i64)>,
    /// The enemies the bridge reported destroyed (`gone`), by id: a hit that names one of
    /// them (its last shots, reported in the same message as its death or after it) does not bring it back into the
    /// memory. Without this a destroyed attacker comes back from its own last hits, stays remembered as a building
    /// until its place is seen, and siege fire keeps being aimed at its empty place.
    pub destroyed: std::collections::BTreeSet<i64>,
    /// (`bar.gl` above 0) The value trade's ledger, kept apart from the full view: each enemy's health share our side
    /// last read (a message that carries its health: the micro states).
    pub gl_hp: BTreeMap<i64, f64>,
    /// The damage our side dealt: the frame, the enemy's place, the metal (its cost times its build share times the
    /// health share it lost; an enemy seen destroyed the share it had left, the whole when none was read). Kept
    /// `bar.gl_keep_s` seconds (default 120). Read by `dealt_near`.
    pub gl_dealt: Vec<(i64, (i64, i64), f64)>,
    /// The enemies credited as destroyed, with the frame (a death reported twice, in a micro state and a full state,
    /// counts once).
    pub gl_gone: BTreeMap<i64, i64>,
    /// Every hit on our units from the full states: the hit's frame, our unit's place, the health lost. Kept
    /// `bar.gl_keep_s` seconds. Read by `taken_near`.
    pub gl_hits: Vec<(i64, (i64, i64), f64)>,
    /// The version of the state the binding queries read besides the world as taken in and the marks and claims: the
    /// units' queues, last steps, pending builds and micro holds, raised where the orders of a think are noted
    /// (`note_order`, `apply_micro`, `note_step`, `note_pending`).
    pub state_version: u64,
    /// The state generation: raised at every state taken in (`update`, `update_micro`), which is the only place units
    /// and enemies change.
    pub gen: u64,
    grid: std::sync::RwLock<GridState>,
}

/// One unit's fire since it was made: its weapons' firings (the bridge's count from their reload clocks), the frame of
/// its last firing and of the last full state in which it dealt damage to an enemy (0: never), and the experience it
/// gained (the engine gives it only for damage dealt to an enemy).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireMem {
    pub shots: i64,
    pub last_shot: i64,
    pub xp: f64,
    pub last_dealt: i64,
}

/// How a unit type moves, for the reach queries.
#[derive(Debug, Clone, PartialEq)]
pub enum Mobility {
    /// It flies: every place is reachable.
    Air,
    /// The terrain's movement class of this name.
    Class(String),
    /// It does not move.
    Fixed,
    /// A class the terrain does not name, or no terrain: as without terrain, every place is reachable.
    Unknown,
}

/// An enemy shot as one message saw it: the frame, its place and velocity (elmos, elmos a second).
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub frame: i64,
    pub id: i64,
    pub x: f64,
    pub z: f64,
    pub vx: f64,
    pub vz: f64,
}

/// The parts of the world a micro state changes, as the last full state left them (`World::full_view`).
#[derive(Debug, Clone)]
pub struct FullView {
    frame: i64,
    now: i64,
    units: BTreeMap<i64, OwnUnit>,
    enemies: BTreeMap<i64, EnemyMem>,
    hits: BTreeMap<i64, HitMem>,
    queues: BTreeMap<i64, Vec<Job>>,
    identified: BTreeMap<i64, usize>,
    engaged: Vec<i64>,
    fights: BTreeMap<i64, Vec<i64>>,
    fire_on: BTreeMap<i64, f64>,
    engaged_builders: Vec<i64>,
}

/// One hold of the micro layer: the frame it began, its point, its repairer (none: none), whether the repairer was told
/// to repair the unit, its cause as the record names it, and its kind as the record names it (`repair` once it had a
/// repairer, else `pull`).
#[derive(Debug, Clone, PartialEq)]
pub struct MicroHold {
    pub since: i64,
    pub at: (i64, i64),
    pub repairer: Option<i64>,
    pub ordered: bool,
    pub cause: String,
    pub kind: &'static str,
}

/// A metal cluster: its spots (in the bridge's order), their mean place, and the clusters next to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    pub spots: Vec<(i64, i64)>,
    pub centre: (i64, i64),
    pub neighbours: Vec<usize>,
}

/// The metal clusters of spots (`World::clusters`): spots within `range_milli` of each other (by chains) are one
/// cluster (single linkage); clusters in the order of their first spot; each one's centre the mean of its spots (whole
/// elmos, rounded), its neighbours the clusters it shares an edge with in the Delaunay triangulation of the centres
/// (exact in integers; with cocircular centres every edge of the tie; all on one line: the chain along it).
pub fn clusters_of(spots: &[(i64, i64)], range_milli: i64) -> Vec<Cluster> {
    let near = |i: usize, j: usize| within_milli(spots[i], spots[j], range_milli);
    clusters_from(spots, chains(spots.len(), near))
}

/// The groups of `n` places that are linked by chains of `near` pairs; the groups in the order of their first member.
fn chains(n: usize, near: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // Each group's root is its first member.
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in i + 1..n {
            if near(i, j) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    groups.into_values().collect()
}

/// The metal clusters of spots by complete linkage (`World::clusters2`): starting from every spot alone, the two
/// clusters whose farthest two spots are nearest are merged, while that distance is at most `range_milli` (ties: the
/// pair of the earlier clusters, by their first spot), so every two spots of a cluster lie within the range of each
/// other; then as `clusters_of` (the order of their first spot, the centres, the Delaunay neighbours). O(n³), computed
/// when the spots' places change.
pub fn clusters_complete(spots: &[(i64, i64)], range_milli: i64) -> Vec<Cluster> {
    let n = spots.len();
    let mut groups: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut alive = vec![true; n];
    // The largest spot distance between two clusters (by their first spot's index while alive).
    let mut far: Vec<Vec<i64>> = (0..n)
        .map(|i| (0..n).map(|j| dist_milli(spots[i], spots[j])).collect())
        .collect();
    loop {
        let mut best: Option<(i64, usize, usize)> = None;
        for i in (0..n).filter(|&i| alive[i]) {
            for j in (i + 1..n).filter(|&j| alive[j]) {
                let d = far[i][j];
                if d <= range_milli && best.is_none_or(|b| d < b.0) {
                    best = Some((d, i, j));
                }
            }
        }
        let Some((_, i, j)) = best else {
            break;
        };
        let moved = std::mem::take(&mut groups[j]);
        groups[i].extend(moved);
        groups[i].sort_unstable();
        alive[j] = false;
        for k in (0..n).filter(|&k| alive[k] && k != i) {
            let d = far[i][k].max(far[j][k]);
            far[i][k] = d;
            far[k][i] = d;
        }
    }
    let groups: Vec<Vec<usize>> = (0..n)
        .filter(|&i| alive[i])
        .map(|i| std::mem::take(&mut groups[i]))
        .collect();
    clusters_from(spots, groups)
}

/// The clusters of groups of spot indexes (each ascending, the groups in the order of their first spot): their spots,
/// centres (the mean, whole elmos, rounded) and neighbours (the Delaunay graph of the centres).
fn clusters_from(spots: &[(i64, i64)], groups: Vec<Vec<usize>>) -> Vec<Cluster> {
    let mut out: Vec<Cluster> = groups
        .into_iter()
        .map(|g| Cluster {
            spots: g.into_iter().map(|i| spots[i]).collect(),
            centre: (0, 0),
            neighbours: Vec::new(),
        })
        .collect();
    for c in &mut out {
        let m = c.spots.len() as f64;
        let sx: i64 = c.spots.iter().map(|s| s.0).sum();
        let sz: i64 = c.spots.iter().map(|s| s.1).sum();
        c.centre = (
            (sx as f64 / m).round() as i64,
            (sz as f64 / m).round() as i64,
        );
    }
    let centres: Vec<(i64, i64)> = out.iter().map(|c| c.centre).collect();
    for (a, b) in delaunay_edges(&centres) {
        out[a].neighbours.push(b);
        out[b].neighbours.push(a);
    }
    for c in &mut out {
        c.neighbours.sort_unstable();
        c.neighbours.dedup();
    }
    out
}

/// The edges of the Delaunay triangulation of points (by every triangle whose circumcircle holds no other point
/// strictly inside: exact in i128; O(n^4), computed once per map). Fewer than three points, or all on one line: the
/// chain in (x, z) order.
pub fn delaunay_edges(p: &[(i64, i64)]) -> BTreeSet<(usize, usize)> {
    let n = p.len();
    let mut edges = BTreeSet::new();
    let orient = |a: usize, b: usize, c: usize| -> i128 {
        let (ax, az) = (p[a].0 as i128, p[a].1 as i128);
        (p[b].0 as i128 - ax) * (p[c].1 as i128 - az)
            - (p[b].1 as i128 - az) * (p[c].0 as i128 - ax)
    };
    // Is d strictly inside the circle through a, b, c (counter-clockwise in the determinant's sense)?
    let inside = |a: usize, b: usize, c: usize, d: usize| -> bool {
        let row = |i: usize| {
            let (x, z) = (
                p[i].0 as i128 - p[d].0 as i128,
                p[i].1 as i128 - p[d].1 as i128,
            );
            (x, z, x * x + z * z)
        };
        let (a, b, c) = (row(a), row(b), row(c));
        let det = a.0 * (b.1 * c.2 - b.2 * c.1) - a.1 * (b.0 * c.2 - b.2 * c.0)
            + a.2 * (b.0 * c.1 - b.1 * c.0);
        det > 0
    };
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let o = orient(i, j, k);
                if o == 0 {
                    continue;
                }
                let (a, b, c) = if o > 0 { (i, j, k) } else { (i, k, j) };
                if (0..n).any(|d| d != i && d != j && d != k && inside(a, b, c, d)) {
                    continue;
                }
                edges.insert((i, j));
                edges.insert((j, k));
                edges.insert((i, k));
            }
        }
    }
    if edges.is_empty() && n >= 2 {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| (p[i], i));
        for w in order.windows(2) {
            edges.insert((w[0].min(w[1]), w[0].max(w[1])));
        }
    }
    edges
}

/// How a local force query weighs a unit: its metal, its damage a second, or its damage a second where its weapon range
/// (against ground) plus the margin reaches the point; each times its health share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Weigh {
    Metal,
    Fire,
    FireOn,
}

/// Counts a unit of ours as made (once while it lives; the commander never) and, where it is, finished.
fn count_made(
    types: &[UnitType],
    made_units: &mut BTreeMap<i64, (usize, bool)>,
    made: &mut BTreeMap<usize, (i64, i64)>,
    unit: i64,
    ty: usize,
    done: bool,
) {
    if types[ty].class == Class::Commander {
        return;
    }
    match made_units.get_mut(&unit) {
        None => {
            made_units.insert(unit, (ty, done));
            let c = made.entry(ty).or_default();
            c.0 += 1;
            c.1 += done as i64;
        }
        Some((t, was_done)) if done && !*was_done => {
            *was_done = true;
            made.entry(*t).or_default().1 += 1;
        }
        Some(_) => {}
    }
}

/// An order as the host remembers it for a refusal: its unit and, for a build, its place.
pub type SentOrder = (i64, Option<(i64, i64)>);

/// A fighter for the micro layer: a mobile armed unit of ours that is no factory (the commander counts).
pub fn is_fighter(t: &UnitType) -> bool {
    t.def.speed > 0.0 && t.def.weapons > 0 && t.class != Class::Factory
}

/// Whole elmos of a coordinate.
pub fn el(v: f64) -> i64 {
    v.round() as i64
}

/// The cell size of the per-state spatial grid of our and enemy units (elmos).
const GRID_CELL: i64 = 512;
/// A query whose disc covers more cells than this scans instead (the grid would gather nearly every unit anyway, then
/// sort them).
const GRID_MAX_CELLS: i64 = 4096;

/// The spatial grid: our and enemy unit ids by cell, the state generation and counts it was built from, and the longest
/// weapon range (for the `fire_on` queries, whose radius grows by each unit's range). Behind a lock, so the decide
/// phase's threads may build and read it together.
#[derive(Debug, Default)]
struct GridState {
    gen: u64,
    own_n: usize,
    foe_n: usize,
    own: BTreeMap<(i64, i64), Vec<i64>>,
    foe: BTreeMap<(i64, i64), Vec<i64>>,
    max_range_milli: i64,
}

impl World {
    /// The squad a unit of ours is a member of, in the squad store or as a squad tactic's member.
    pub fn squad_of_unit(&self, u: i64) -> Option<i64> {
        self.squads
            .of_unit(u)
            .or_else(|| self.tasks.squad_of_member(&self.owners, u))
    }

    /// The group of a unit: the squad it is a member of, else the one it is attached to (either place).
    pub fn group_of_unit(&self, u: i64) -> Option<i64> {
        self.squads
            .group_of(u)
            .or_else(|| self.tasks.squad_of_member(&self.owners, u))
            .or_else(|| self.tasks.squad_attached_of.get(&u).copied())
    }

    /// A squad that stands, wherever it is: the store's record, or a task squad's as a record (its units the task's
    /// members).
    pub fn squad_record(&self, q: i64) -> Option<std::borrow::Cow<'_, crate::squads::Squad>> {
        match self.squads.get(q) {
            Some(s) => Some(std::borrow::Cow::Borrowed(s)),
            None => self
                .tasks
                .squad_view(&self.owners, q)
                .map(std::borrow::Cow::Owned),
        }
    }

    /// Every squad's number and mission, both places, ascending by number.
    pub fn squad_missions(&self) -> Vec<(i64, taclang::compile::Val)> {
        let mut v: Vec<(i64, taclang::compile::Val)> = self
            .squads
            .by_id
            .iter()
            .map(|(&i, s)| (i, s.mission.clone()))
            .chain(
                self.tasks
                    .squads
                    .iter()
                    .map(|(&i, s)| (i, s.mission.clone())),
            )
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn grid_build(&self, g: &mut GridState) {
        g.own.clear();
        g.foe.clear();
        for u in self.units.values() {
            g.own
                .entry((u.x.div_euclid(GRID_CELL), u.z.div_euclid(GRID_CELL)))
                .or_default()
                .push(u.id);
        }
        for m in self.enemies.values() {
            g.foe
                .entry((m.x.div_euclid(GRID_CELL), m.z.div_euclid(GRID_CELL)))
                .or_default()
                .push(m.id);
        }
        g.gen = self.gen;
        g.own_n = self.units.len();
        g.foe_n = self.enemies.len();
        g.max_range_milli = self
            .types
            .iter()
            .map(|t| (t.def.ground_range * 1000.0) as i64)
            .max()
            .unwrap_or(0);
    }

    /// The ids, ascending, of our (`ours`) or enemy units in the cells a disc of `r_milli` (plus `extra_milli`;
    /// `i64::MAX` for the longest weapon range) around `p` overlaps: every unit the caller's exact test could pass, in
    /// the order of all of them (all of them where the disc covers too many cells). The grid is built lazily from the
    /// last state taken in, and rebuilt when it changes.
    fn grid_ids(&self, ours: bool, p: (i64, i64), r_milli: i64, extra_milli: i64) -> Vec<i64> {
        // The common case under a read lock: the decide phase's threads share the built grid instead of serialising on
        // its write lock for every near query.
        {
            let g = self.grid.read().unwrap_or_else(|e| e.into_inner());
            if g.gen == self.gen && g.own_n == self.units.len() && g.foe_n == self.enemies.len() {
                return self.grid_collect(&g, ours, p, r_milli, extra_milli);
            }
        }
        let mut g = self.grid.write().unwrap_or_else(|e| e.into_inner());
        if g.gen != self.gen || g.own_n != self.units.len() || g.foe_n != self.enemies.len() {
            self.grid_build(&mut g);
        }
        self.grid_collect(&g, ours, p, r_milli, extra_milli)
    }

    fn grid_collect(
        &self,
        g: &GridState,
        ours: bool,
        p: (i64, i64),
        r_milli: i64,
        extra_milli: i64,
    ) -> Vec<i64> {
        let rad = (r_milli.max(0)
            + if extra_milli == i64::MAX {
                g.max_range_milli
            } else {
                extra_milli.max(0)
            }
            + 999)
            / 1000;
        let (cx0, cx1) = (
            (p.0 - rad).div_euclid(GRID_CELL),
            (p.0 + rad).div_euclid(GRID_CELL),
        );
        let (cz0, cz1) = (
            (p.1 - rad).div_euclid(GRID_CELL),
            (p.1 + rad).div_euclid(GRID_CELL),
        );
        if (cx1 - cx0 + 1) * (cz1 - cz0 + 1) > GRID_MAX_CELLS {
            return if ours {
                self.units.keys().copied().collect()
            } else {
                self.enemies.keys().copied().collect()
            };
        }
        let map = if ours { &g.own } else { &g.foe };
        let mut ids = Vec::new();
        for cx in cx0..=cx1 {
            for cz in cz0..=cz1 {
                if let Some(v) = map.get(&(cx, cz)) {
                    ids.extend(v.iter().copied());
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The enemies at a tier within `r_milli` of a point, ascending by id.
    pub fn enemies_near_ids(&self, p: (i64, i64), r_milli: i64, seen_only: bool) -> Vec<i64> {
        let near = |m: &EnemyMem| {
            (!seen_only || m.seen == self.now) && within_milli(p, (m.x, m.z), r_milli)
        };
        self.grid_ids(false, p, r_milli, 0)
            .into_iter()
            .filter(|id| self.enemies.get(id).is_some_and(near))
            .collect()
    }

    /// Our units of a class within `r_milli` of a point, ascending by id (the order of `own`).
    pub fn own_within_ids(&self, class: Class, p: (i64, i64), r_milli: i64) -> Vec<i64> {
        let near =
            |u: &OwnUnit| self.types[u.ty].class == class && within_milli(p, (u.x, u.z), r_milli);
        self.grid_ids(true, p, r_milli, 0)
            .into_iter()
            .filter(|id| self.units.get(id).is_some_and(near))
            .collect()
    }

    /// A step of ours noted (`last_step`): the state version rises with it.
    pub fn note_step(&mut self, unit: i64, frame: i64, p: (i64, i64)) {
        self.state_version += 1;
        self.steps.insert(unit, (frame, p));
    }

    /// A pending build noted: the state version rises with it.
    pub fn note_pending(&mut self, p: Pending) {
        self.state_version += 1;
        self.pending.push(p);
    }

    pub fn new(memory: i64, ordered_for: i64) -> World {
        World {
            fps: 30,
            memory,
            ordered_for,
            building_memory: memory,
            building_check: 250_000,
            counter_cover: 1.0,
            counter_towers: 1.0,
            hit_memory: 150,
            reach: 200.0,
            fight_link: 400.0,
            cluster_range: 360_000,
            cluster2_range: 1_500_000,
            unit_memory: 1200,
            path_cell: 64,
            path_comm_share: 1.0,
            ..World::default()
        }
    }

    /// The enemy army a type of ours answers at a tier (`counter_value`): over the armed enemies known there whose type
    /// is known, commanders left out, each one's metal cost times the table's strength of the type against it, divided
    /// by the table's strongest strength; a tower's times `counter_towers`. In metal; enemies in id order.
    pub fn counter_value(&self, ty: usize, seen_only: bool) -> f64 {
        let c = &self.counters;
        if c.max <= 0.0 {
            return 0.0;
        }
        let ours = &self.types[ty].def;
        self.enemies_at(seen_only)
            .filter_map(|m| m.ty)
            .map(|t| &self.types[t])
            .filter(|t| t.def.weapons > 0 && t.class != Class::Commander)
            .map(|t| {
                let weight = if t.class == Class::Defence {
                    self.counter_towers
                } else {
                    1.0
                };
                t.def.metal * weight * c.strength(ours, &t.def) / c.max
            })
            .sum()
    }

    /// Whether a transport of type `t` can take a unit of type `u`: the engine's test on the two definitions (the
    /// transport's limits on footprint and mass, the unit's own ban; a unit of the engine's default mass, 100,000,
    /// cannot be moved). Where it stands (no unit under water) is not a matter of the types. False where a definition
    /// lacks these fields.
    pub fn can_carry(&self, t: usize, u: usize) -> bool {
        let (Some(t), Some(u)) = (self.types.get(t), self.types.get(u)) else {
            return false;
        };
        let (Some(tr), Some(mass)) = (t.def.transport, u.def.mass) else {
            return false;
        };
        let foot = u.def.foot as f64;
        !u.def.no_transport
            && foot <= tr.max_size
            && foot >= tr.min_size
            && mass <= tr.max_mass
            && mass >= tr.min_mass
            && mass < 100_000.0
    }

    /// The units aboard a transport of ours, in id order.
    pub fn cargo_of(&self, transport: i64) -> Vec<i64> {
        self.carried
            .iter()
            .filter(|(_, t)| **t == transport)
            .map(|(u, _)| *u)
            // an enemy it holds counts too: it can be set down, and it takes the room
            .chain(
                self.prey
                    .iter()
                    .filter(|(_, (t, _))| *t == transport)
                    .map(|(e, _)| *e),
            )
            .collect()
    }

    /// A finished radar (or jammer) of ours, not switched off, reaches the point.
    pub fn radar_covers(&self, p: (i64, i64), jam: bool) -> bool {
        self.units.values().any(|u| {
            let on = self
                .unit_states
                .get(&u.id)
                .and_then(|s| s.on)
                .unwrap_or(true);
            u.done && on && self.covers(u.ty, (u.x, u.z), p, jam)
        })
    }

    /// As `radar_covers`, over the enemies' finished radars and jammers of known type (at the tier seen only those in
    /// sight now). Their on or off is not known: taken as on.
    pub fn enemy_radar_covers(&self, p: (i64, i64), jam: bool, seen_only: bool) -> bool {
        self.enemies.values().any(|m| {
            (!seen_only || m.seen == self.now)
                && m.bp.unwrap_or(1.0) >= 1.0
                && m.ty.is_some_and(|t| self.covers(t, (m.x, m.z), p, jam))
        })
    }

    /// The type's radar (or jammer) distance, standing at `from`, reaches `p`: a circle, the terrain not counted.
    fn covers(&self, ty: usize, from: (i64, i64), p: (i64, i64), jam: bool) -> bool {
        let Some(t) = self.types.get(ty) else {
            return false;
        };
        let r = if jam {
            t.def.jammer_range
        } else {
            t.def.radar_range
        };
        r > 0.0 && within_milli(p, from, (r * 1000.0) as i64)
    }

    /// What still fits into a unit: a transport's capacity less the footprints aboard (the engine counts capacity so),
    /// never below 0; 0 for a unit that is no transport.
    pub fn cargo_room(&self, unit: i64) -> f64 {
        let Some(tr) = self
            .units
            .get(&unit)
            .and_then(|o| self.types.get(o.ty))
            .and_then(|t| t.def.transport)
        else {
            return 0.0;
        };
        let used: i64 = self
            .cargo_of(unit)
            .iter()
            .filter_map(|c| {
                let own = self.units.get(c).map(|o| o.ty);
                own.or_else(|| self.enemies.get(c).and_then(|m| m.ty))
            })
            .map(|ty| self.types[ty].def.foot)
            .sum();
        (tr.capacity - used as f64).max(0.0)
    }

    /// The metal value of our units of a type, finished or not.
    pub fn own_value(&self, ty: usize) -> f64 {
        self.units.values().filter(|u| u.ty == ty).count() as f64 * self.types[ty].def.metal
    }

    /// The combat type a factory of ours makes that best answers the enemy army known at a tier (`counter_for`): among
    /// its options of class combat that do not need water, the highest `counter_value` less the cover share of our own
    /// units' value of that type, ties to the higher `counter_value`, then the cheaper, then the earlier type. `None`
    /// when no option answers anything.
    pub fn counter_for(&self, factory: usize, seen_only: bool) -> Option<usize> {
        let mut best: Option<(f64, f64, f64, usize)> = None;
        for &t in &self.types[factory].options {
            let ty = &self.types[t];
            if ty.class != Class::Combat || ty.def.water {
                continue;
            }
            let value = self.counter_value(t, seen_only);
            if value <= 0.0 {
                continue;
            }
            let score = value - self.counter_cover * self.own_value(t);
            let better = match best {
                None => true,
                Some((s, v, cost, id)) => {
                    score > s
                        || (score == s && value > v)
                        || (score == s && value == v && ty.def.metal < cost)
                        || (score == s && value == v && ty.def.metal == cost && t < id)
                }
            };
            if better {
                best = Some((score, value, ty.def.metal, t));
            }
        }
        best.map(|b| b.3)
    }

    pub fn hello(&mut self, h: &Hello) {
        self.fps = h.frames_per_second.max(1);
        self.team = h.team;
        self.map = (el(h.map_size.0), el(h.map_size.1));
        self.wind = h.wind;
        self.tidal = h.tidal;
        self.gravity = h.gravity;
        self.extractor_radius = h.extractor_radius.map(el);
        self.starts = h
            .start_positions
            .iter()
            .map(|p| (el(p.0), el(p.1)))
            .collect();
        if let Some(s) = h.start {
            self.start = (el(s.0), el(s.1));
        }
        // Team `i` starts at the `i`-th start position. Without `start_teams` the farthest start stands in
        // (`enemy_start`).
        if !h.start_teams.is_empty() && h.start_teams.len() == self.starts.len() {
            let ally: BTreeMap<i64, i64> = h.start_teams.iter().copied().collect();
            self.enemy_start = self
                .starts
                .iter()
                .enumerate()
                .filter(|(i, _)| ally.get(&(*i as i64)).is_some_and(|a| *a != h.ally_team))
                .map(|(_, &p)| p)
                .max_by_key(|p| dist_milli(*p, self.start));
            self.enemy_start_known = true;
        }
    }

    /// The start of an opposing team: from the hello's `start_teams` where it carried them, else the start farthest
    /// from ours; none before the hello, or where no start is not ours.
    pub fn enemy_start(&self) -> Option<(i64, i64)> {
        if self.enemy_start_known {
            return self.enemy_start;
        }
        self.starts
            .iter()
            .copied()
            .filter(|s| *s != self.start)
            .max_by_key(|s| dist_milli(*s, self.start))
    }

    /// The types our side can come to build: the closure over the build options of the types our units had in the first
    /// full state (`buildable_from`), from the definitions known now, in type id order.
    pub fn buildable(&self) -> Vec<usize> {
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut todo: Vec<usize> = self.buildable_from.clone();
        while let Some(t) = todo.pop() {
            if t < self.types.len() && seen.insert(t) {
                todo.extend(self.types[t].options.iter().copied());
            }
        }
        seen.into_iter().collect()
    }

    pub fn type_of_name(&self, name: &str) -> Option<usize> {
        self.type_ids.get(name).copied()
    }

    /// How a type moves: it flies; its movement class where the terrain names it; it does not move (no speed and no
    /// class); else unknown (no terrain yet, or a class it does not name).
    /// `mobility`; `Unknown` before the terrain.
    pub fn mobility_known(&self, ty: usize) -> Mobility {
        if self.terrain.known() {
            self.mobility(ty)
        } else {
            Mobility::Unknown
        }
    }

    /// The seconds since a frame (at most `NEVER_S`).
    pub fn since_s(&self, frame: i64) -> f64 {
        ((self.frame - frame).max(0) as f64 / self.fps.max(1) as f64).min(crate::binding::NEVER_S)
    }

    /// The frames of so many seconds.
    pub fn frames(&self, s: f64) -> i64 {
        (s * self.fps.max(1) as f64).round() as i64
    }

    /// A unit's strength times its health share.
    pub fn unit_power(&self, u: &OwnUnit) -> f64 {
        self.strength(u.ty) * (u.hp_pct / 100.0).clamp(0.0, 1.0)
    }

    pub fn states_of(&self, u: &OwnUnit) -> crate::protocol::UnitStates {
        self.unit_states.get(&u.id).copied().unwrap_or_default()
    }

    pub fn mobility(&self, ty: usize) -> Mobility {
        let d = &self.types[ty].def;
        if d.air {
            Mobility::Air
        } else if !d.move_class.is_empty() && self.terrain.class(&d.move_class).is_some() {
            Mobility::Class(d.move_class.clone())
        } else if d.speed <= 0.0 && d.move_class.is_empty() {
            Mobility::Fixed
        } else {
            Mobility::Unknown
        }
    }

    /// A parameter of the texts' `bar.*` keys, else its default.
    pub fn bar_param(&self, key: &str, default: f64) -> f64 {
        self.type_params.get(key).copied().unwrap_or(default)
    }

    /// The type of an enemy the bridge names `name`. A pop-up turret is shown to the enemy as the definition it is a
    /// decoy for (the game's `decoyfor`: the Dragon's Claw, armclaw, range 430, shows as Dragon's Teeth, armdrag, a
    /// wall of range 0), so an enemy named as such a wall is read as the turret (the worst case) where the turret's
    /// definition is known.
    pub fn enemy_type_of_name(&self, name: &str) -> Option<usize> {
        DECOYS
            .iter()
            .find(|(shown, _)| *shown == name)
            .and_then(|(_, real)| self.type_of_name(real))
            .or_else(|| self.type_of_name(name))
    }

    fn add_defs(&mut self, defs: &[DefMsg]) {
        for d in defs {
            if self.type_ids.contains_key(&d.name) {
                continue;
            }
            let id = self.types.len();
            self.type_ids.insert(d.name.clone(), id);
            let mut def = d.clone();
            // A gun with a low and a high arc counts once in `dps` (data/arcs.toml).
            def.dps = crate::water::Arcs::builtin().dps_of(d);
            // A nuclear silo's weapon reaches the whole map (the game reports 72,000 elmos), which the texts read as a
            // tower that reaches everywhere: its ground and air range read 0 (`range` stays).
            if crate::water::Nukes::builtin().nuke_radius_of(d) > 0.0 {
                def.ground_range = 0.0;
                def.air_range = 0.0;
            }
            self.types.push(UnitType {
                class: Class::of(d),
                def,
                options: Vec::new(),
            });
        }
        // Options may name definitions of the same message: resolve them once all are known.
        for t in 0..self.types.len() {
            let opts: Vec<usize> = self.types[t]
                .def
                .build_options
                .iter()
                .filter_map(|n| self.type_ids.get(n).copied())
                .collect();
            self.types[t].options = opts;
        }
    }

    /// Takes in one state: returns the think's events (finished, lost, refused) in the bridge's order. `last_orders`
    /// are the orders sent for the previous state: a refusal names its order by the 1-based index, and where the state
    /// counts no order on its way (`pending`) the units they went to count as busy for this state.
    pub fn update(&mut self, st: &State, last_orders: &[(i64, Option<(i64, i64)>)]) -> Vec<Event> {
        self.gen += 1;
        self.restore_full_view();
        self.frame = st.frame;
        self.last_full_frame = st.frame;
        self.now = st.frame / self.fps;
        self.metal = st.metal;
        self.energy = st.energy;
        self.income_samples
            .push_back((st.metal.income, st.energy.income));
        while self.income_samples.len() > INCOME_SAMPLES_MAX {
            self.income_samples.pop_front();
        }
        self.add_defs(&st.defs);
        // our losses kept for `lost_near`
        let lost_keep = self.bar_param("bar.lost_keep_s", 600.0);
        let lost_from = st.frame - self.frames(lost_keep);
        self.losses.retain(|(f, _, _, _)| *f >= lost_from);
        // and by domain, with the enemies seen destroyed, for `lost_in` and `killed_in`
        self.lost_dom.retain(|(f, _, _)| *f >= lost_from);
        self.killed_dom.retain(|(f, _, _)| *f >= lost_from);
        // (`bar.fx_refused_s`) refused builds kept that long (0: none kept)
        let refused_keep = self.frames(self.bar_param("bar.fx_refused_s", 0.0).max(0.0));
        self.refused_builds
            .retain(|(f, _)| refused_keep > 0 && *f >= st.frame - refused_keep);
        // (`bar.rch_miss_far_elmos`) an idle unit this far from its move's goal is `unreached` (0, the default: never)
        let miss_far = self
            .bar_param("bar.rch_miss_far_elmos", 0.0)
            .max(0.0)
            .round() as i64;
        let before = self.take_units(st, last_orders);
        self.take_unit_facts(st);
        if self.start == (0, 0) {
            // Without a start position in the hello, the commander's place at the first state stands in for it.
            if let Some(c) = self
                .units
                .values()
                .find(|u| self.types[u.ty].class == Class::Commander)
            {
                self.start = (c.x, c.z);
            }
        }
        if self.first_factory_at.is_none() {
            self.first_factory_at = self
                .units
                .values()
                .find(|u| self.types[u.ty].class == Class::Factory)
                .map(|u| (u.x, u.z));
        }
        // (bar.gl) the value trade's ledger, before the enemies seen destroyed are forgotten
        self.take_trade(st, true);
        self.take_enemies(st, true);
        self.forget_enemies();
        self.take_spots(st);
        let mut events = self.take_events(st, last_orders, &before, refused_keep, miss_far);
        // The types our units had in the first full state: the seed of `buildable_types()`, kept for the game.
        if !self.buildable_seeded {
            self.buildable_seeded = true;
            self.buildable_from = self
                .units
                .values()
                .map(|u| u.ty)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        }
        self.refresh_queues(st);
        // An order counts as ordered while its builder lives and is busy, at most `ordered_for` thinks.
        let now = self.now;
        let units = &self.units;
        let limit = self.ordered_for;
        self.pending.retain(|p| {
            let alive = units.get(&p.builder);
            let gave_up = alive.is_none_or(|u| u.idle && now > p.since + 1);
            !gave_up && now - p.since <= limit
        });
        let units = &self.units;
        self.hits.retain(|u, _| units.contains_key(u));
        self.steps.retain(|u, _| units.contains_key(u));
        self.unit_states.retain(|u, _| units.contains_key(u));
        self.prune_micro();
        self.take_projectiles(st);
        // the fire our units could not answer (`blind_fire_near`), from the full states' hits (every hit since the last
        // full state, micro states between or not): unseen, or beyond the unit's reach
        self.take_blind_hits(st);
        // the dead zone's evidence, while bar.dz is above 0 (deadzone.rs)
        self.dz_take_hits(st);
        self.take_aims(st);
        events.extend(self.take_hits(st));
        self.take_micro_hits(st);
        self.refresh_combat();
        // the front line, while bar.fl is above 0 (front.rs)
        self.front_update();
        // the dead zone, while bar.dz is above 0 (deadzone.rs)
        self.dz_update();
        // the seen age, while host.seen_cell_elmos is above 0 (seen.rs)
        self.seen_update();
        events
    }

    /// The world as the last full state left it, where micro states came between.
    fn restore_full_view(&mut self) {
        let Some(v) = self.full_view.take() else {
            return;
        };
        // Only the micro states carry the manual-fire weapon's load: the load they last sent is kept into the full
        // think (else `dgun_ready` would be false in every full think while the micro layer runs).
        let ready: Vec<(i64, bool)> = self
            .units
            .iter()
            .filter_map(|(id, o)| o.weapon.manual_ready.map(|r| (*id, r)))
            .collect();
        let v = *v;
        self.frame = v.frame;
        self.now = v.now;
        self.units = v.units;
        self.enemies = v.enemies;
        self.hits = v.hits;
        self.queues = v.queues;
        self.identified = v.identified;
        self.engaged = v.engaged;
        self.fights = v.fights;
        self.fire_on = v.fire_on;
        self.engaged_builders = v.engaged_builders;
        for (id, r) in ready {
            if let Some(o) = self.units.get_mut(&id) {
                o.weapon.manual_ready = Some(r);
            }
        }
    }

    /// Our units as the state shows them. Answers the units as they were before it.
    fn take_units(
        &mut self,
        st: &State,
        last_orders: &[(i64, Option<(i64, i64)>)],
    ) -> BTreeMap<i64, OwnUnit> {
        let before = std::mem::take(&mut self.units);
        // An order reaches the game's simulation through the network some frames after the bridge gives it (in a
        // headless BAR game at speed 22 to 36 frames, a state every 30), so this state may still show the unit's old,
        // empty queue. The bridge counts such orders in `queue` and reports them as `pending`; where it does not, a
        // unit given an order for the previous state that the bridge did not refuse counts as busy here.
        let refused: BTreeSet<i64> = st
            .events
            .iter()
            .filter(|e| e.kind == "order_rejected")
            .map(|e| e.order)
            .collect();
        let ordered_last: BTreeSet<i64> = last_orders
            .iter()
            .enumerate()
            .filter(|(i, _)| !refused.contains(&(*i as i64 + 1)))
            .map(|(_, o)| o.0)
            .collect();
        for u in &st.units {
            let Some(ty) = self.type_of_name(&u.def) else {
                continue;
            };
            let held = u.pending.is_none() && ordered_last.contains(&u.id);
            let old = before.get(&u.id);
            let (vel, moved) = match u.vel {
                Some(v) => (v, st.frame),
                None => old.map_or(((0.0, 0.0), 0), |o| (o.vel, o.moved)),
            };
            let reloaded = u.reloaded.or(old.and_then(|o| o.reloaded));
            // The weapon state comes with the micro states: a state without it keeps the last one.
            let weapon = if u.weapon.carried() {
                u.weapon
            } else {
                old.map(|o| o.weapon).unwrap_or_default()
            };
            // a factory's production: as sent; an empty queue is an empty production
            let production = if self.types[ty].class != Class::Factory {
                None
            } else if let Some(p) = &u.production {
                Some(
                    p.iter()
                        .filter_map(|(d, n)| self.type_of_name(d).map(|t| (t, *n)))
                        .collect(),
                )
            } else if u.queue <= 0 {
                Some(Vec::new())
            } else {
                None
            };
            // the unit's states, where the state carries them: what changed
            if let Some(s) = u.states {
                let e = self.unit_states.entry(u.id).or_default();
                e.move_state = s.move_state.or(e.move_state);
                e.on = s.on.or(e.on);
                e.repeat = s.repeat.or(e.repeat);
                e.priority = s.priority.or(e.priority);
                e.wait = s.wait.or(e.wait);
                e.auto_repair = s.auto_repair.or(e.auto_repair);
                e.idle_mode = s.idle_mode.or(e.idle_mode);
                e.trajectory = s.trajectory.or(e.trajectory);
                e.cloak = s.cloak.or(e.cloak);
                e.cloaked = s.cloaked.or(e.cloaked);
            }
            self.units.insert(
                u.id,
                OwnUnit {
                    id: u.id,
                    ty,
                    x: el(u.x),
                    z: el(u.z),
                    hp_pct: if u.max_hp > 0.0 {
                        u.hp * 100.0 / u.max_hp
                    } else {
                        0.0
                    },
                    hp: u.hp,
                    done: u.build >= 1.0,
                    // a unit aboard a transport has no queue of its own to fill: not idle
                    idle: u.idle && !held && u.carrier.is_none(),
                    queue: u.queue,
                    building: u.building,
                    vel,
                    moved,
                    reloaded,
                    weapon,
                    production,
                    pending: u.pending.unwrap_or(0),
                },
            );
        }
        before
    }

    /// What the state carries beside the units: the features, our units' fire, the launchers' stock, who is aboard
    /// what, the status effects, the transports' prey, the conversion level and the newest launch.
    fn take_unit_facts(&mut self, st: &State) {
        // the features, where this state carries the list
        if let Some(fs) = &st.features {
            self.features = fs
                .iter()
                .map(|g| {
                    (
                        g.id,
                        Feature {
                            id: g.id,
                            def: g.def.clone(),
                            x: el(g.x),
                            z: el(g.z),
                            metal: g.metal,
                            energy: g.energy,
                            rez: g.rez.as_deref().and_then(|r| self.type_of_name(r)),
                        },
                    )
                })
                .collect();
        }
        // our units' fire since the last full state; a unit no longer ours is forgotten
        for f in &st.fire {
            let m = self.fire_log.entry(f.unit).or_default();
            m.shots += f.shots;
            if f.shots > 0 {
                m.last_shot = m.last_shot.max(f.last.unwrap_or(st.frame));
            }
            if f.xp > 0.0 {
                m.xp += f.xp;
                m.last_dealt = st.frame;
            }
        }
        let units = &self.units;
        self.fire_log.retain(|id, _| units.contains_key(id));
        // a launcher's stock comes with every full state; the newest launch notice stands
        self.stock = st
            .units
            .iter()
            .filter_map(|u| u.stock.map(|s| (u.id, s)))
            .collect();
        self.stock_sent.retain(|id, _| units.contains_key(id));
        // who is aboard what
        self.carried = st
            .units
            .iter()
            .filter_map(|u| u.carrier.map(|c| (u.id, c)))
            .collect();
        // stun, capture, self-destruct and shields, ours and the enemies' in sight
        let nothing = crate::protocol::StatusMsg::default();
        self.status = st
            .units
            .iter()
            .map(|u| (u.id, u.status))
            .chain(st.enemies.iter().map(|e| (e.id, e.status)))
            .filter(|(_, s)| *s != nothing)
            .collect();
        // the enemies our transports hold, and since when
        let prey: BTreeMap<i64, (i64, i64)> = st
            .enemies
            .iter()
            .filter_map(|e| {
                let t = e.carrier.filter(|t| self.units.contains_key(t))?;
                let since = match self.prey.get(&e.id) {
                    Some(&(was, f)) if was == t => f,
                    _ => st.frame,
                };
                Some((e.id, (t, since)))
            })
            .collect();
        self.prey = prey;
        if st.conversion.is_some() {
            self.conversion = st.conversion;
        }
        if st.nuke_launch.is_some() {
            self.nuke_launch = st.nuke_launch;
        }
    }

    /// The metal spots, and their clusters where the spots' places changed.
    fn take_spots(&mut self, st: &State) {
        if !st.spots.is_empty() {
            self.spots = st
                .spots
                .iter()
                .map(|p| Spot {
                    x: el(p.x),
                    z: el(p.z),
                    worth: el(p.worth),
                    free: p.free,
                    edge: el(p.edge),
                })
                .collect();
            // the clusters, where the spots' places changed
            let at: Vec<(i64, i64)> = self.spots.iter().map(|s| (s.x, s.z)).collect();
            if at != self.cluster_spots_at {
                self.clusters = clusters_of(&at, self.cluster_range);
                // the second set, by complete linkage
                self.clusters2 = clusters_complete(&at, self.cluster2_range);
                self.cluster_spots_at = at;
            }
        }
    }

    /// The state's events: the world's counts and memories follow them, and the runtime's events come out.
    fn take_events(
        &mut self,
        st: &State,
        last_orders: &[(i64, Option<(i64, i64)>)],
        before: &BTreeMap<i64, OwnUnit>,
        refused_keep: i64,
        miss_far: i64,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        for e in &st.events {
            match e.kind.as_str() {
                "created" => {
                    let ty = self.type_of_name(&e.def);
                    let class = ty.map(|t| self.types[t].class);
                    if let Some(p) = self.pending.iter().position(|p| Some(p.class) == class) {
                        self.pending.remove(p);
                    }
                    if let Some(t) = ty {
                        count_made(
                            &self.types,
                            &mut self.made_units,
                            &mut self.made,
                            e.unit,
                            t,
                            false,
                        );
                    }
                }
                "finished" => {
                    if let Some(u) = self.units.get(&e.unit) {
                        events.push(Event::new("finished", e.unit, (u.x, u.z), e.def.clone()));
                    }
                    if let Some(&(t, _)) = self.made_units.get(&e.unit) {
                        count_made(
                            &self.types,
                            &mut self.made_units,
                            &mut self.made,
                            e.unit,
                            t,
                            true,
                        );
                    }
                }
                // an enemy's unit became ours: it is no enemy any more
                "captured" => {
                    self.enemies.remove(&e.unit);
                    self.identified.remove(&e.unit);
                    self.prey.remove(&e.unit);
                }
                // one of ours taken aboard or set down; `by`: the transport
                "loaded" | "unloaded" => {
                    let name = if e.kind == "loaded" {
                        // its own move, if any, ends aboard: no `unreached` for it
                        self.move_goals.remove(&e.unit);
                        "loaded"
                    } else {
                        "unloaded"
                    };
                    if let Some(u) = self.units.get(&e.unit) {
                        events.push(Event {
                            by: e.carrier,
                            ..Event::new(name, e.unit, (u.x, u.z), e.def.clone())
                        });
                    }
                }
                "destroyed" => {
                    // It stays counted as made; its id may come again for another unit.
                    self.made_units.remove(&e.unit);
                    self.move_goals.remove(&e.unit);
                    let at = before.get(&e.unit).map_or(self.start, |u| (u.x, u.z));
                    // a finished unit's loss is kept for `lost_near`
                    if let Some(u) = before.get(&e.unit).filter(|u| u.done) {
                        let m = self.types.get(u.ty).map_or(0.0, |t| t.def.metal);
                        self.losses.push((st.frame, at, m, e.unit));
                        // and by the unit's own domain, for `lost_in`
                        if u.ty < self.types.len() {
                            let domain = self.type_domain(u.ty, at);
                            self.lost_dom.push((st.frame, domain, m));
                        }
                        // a mobile builder's loss with its job's place, for `fl_lost_job`
                        self.front_note_loss(st.frame, u, at);
                    }
                    events.push(Event::new("lost", e.unit, at, e.def.clone()));
                }
                "order_rejected" => {
                    let idx = (e.order - 1).max(0) as usize;
                    // A refusal names the message the order came in (a micro think's, say).
                    let list = e
                        .ack
                        .and_then(|a| self.sent.get(&a))
                        .map_or(last_orders, Vec::as_slice);
                    // the refused unit's own order: the indexed one where it is the unit's (a live game), else the
                    // unit's first in the message (a replay: the recorded index is the recorded message's)
                    let place = list
                        .get(idx)
                        .filter(|o| o.0 == e.unit)
                        .or_else(|| list.iter().find(|o| o.0 == e.unit))
                        .and_then(|o| o.1);
                    let at = place
                        .or_else(|| self.units.get(&e.unit).map(|u| (u.x, u.z)))
                        .unwrap_or(self.start);
                    // (`bar.fx_refused_s`) a refused build's place, for the factory search
                    if e.cmd == "build" && refused_keep > 0 {
                        if let Some(p) = place {
                            self.refused_builds.push((st.frame, p));
                        }
                    }
                    self.pending.retain(|p| p.builder != e.unit);
                    events.push(Event::new("refused", e.unit, at, e.reason.clone()));
                }
                // `unreached`: one of our finished ground units went idle farther than `bar.rch_miss_far_elmos` from
                // the goal of the move or fight the host last sent it (`move_goals`); the event's place is that goal.
                // The engine ends a move whose path stops short of its goal and the bridge's `idle` follows; its
                // `UnitMoveFailed` call-in does not reach a widget. Any idle forgets the goal.
                "idle" => {
                    let goal = self.move_goals.remove(&e.unit);
                    if let (Some(goal), true) = (goal, miss_far > 0) {
                        if let Some(u) = self.units.get(&e.unit) {
                            if u.done
                                && !matches!(self.mobility(u.ty), Mobility::Air | Mobility::Fixed)
                                && !within_milli(goal, (u.x, u.z), miss_far * 1000)
                            {
                                events.push(Event::new("unreached", e.unit, goal, e.def.clone()));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // A unit of ours no event named counts as made where a state first shows it (a decision case's states carry no
        // events), and as finished where one first shows it finished.
        for u in self.units.values() {
            count_made(
                &self.types,
                &mut self.made_units,
                &mut self.made,
                u.id,
                u.ty,
                u.done,
            );
        }
        events
    }

    /// The micro's hits at their grain: what the micro states since the last full state did not carry.
    fn take_micro_hits(&mut self, st: &State) {
        if !self.micro_defs.is_empty() {
            for h in &st.hits {
                let rest = h.damage - self.micro_since_full.get(&h.unit).copied().unwrap_or(0.0);
                if rest > 0.05 {
                    self.micro_hits
                        .entry(h.unit)
                        .or_default()
                        .push((h.frame, rest));
                }
            }
            self.micro_since_full.clear();
            let (units, horizon) = (&self.units, st.frame - self.hit_memory);
            self.micro_hits.retain(|u, v| {
                v.retain(|(f, _)| *f > horizon);
                units.contains_key(u) && !v.is_empty()
            });
        }
    }

    /// The message's enemy projectiles replace the last ones.
    fn take_projectiles(&mut self, st: &State) {
        // the shots' recent sightings, for `shot_from`
        if !st.projectiles.is_empty() || !self.shots.is_empty() {
            let keep = self.bar_param("bar.sf_keep_tenths", 20.0);
            let horizon = st.frame - (keep * self.fps.max(1) as f64 / 10.0).round() as i64;
            self.shots
                .retain(|s| s.frame >= horizon && s.frame <= st.frame);
            for p in st
                .projectiles
                .iter()
                .filter(|p| !p.beam && (p.vx != 0.0 || p.vz != 0.0))
            {
                self.shots.push(Shot {
                    frame: st.frame,
                    id: p.id,
                    x: p.x,
                    z: p.z,
                    vx: p.vx,
                    vz: p.vz,
                });
            }
        }
        if self.projectiles.is_empty() && st.projectiles.is_empty() {
            return;
        }
        self.projectiles = st.projectiles.iter().map(|p| (p.id, p.clone())).collect();
    }

    /// The holds of units no longer ours end; a repairer no longer ours leaves its hold; the clocks of units gone are
    /// dropped.
    fn prune_micro(&mut self) {
        if self.micro_holds.is_empty()
            && self.stamps.is_empty()
            && self.notes.is_empty()
            && self.trade_posture.is_empty()
        {
            return;
        }
        let units = &self.units;
        self.micro_holds.retain(|u, _| units.contains_key(u));
        for h in self.micro_holds.values_mut() {
            if h.repairer.is_some_and(|r| !units.contains_key(&r)) {
                h.repairer = None;
                h.ordered = false;
            }
        }
        self.stamps.retain(|(u, _), _| units.contains_key(u));
        self.notes.retain(|(u, _), _| units.contains_key(u));
        self.trade_posture.retain(|u, _| units.contains_key(u));
    }

    /// Is the unit one of the micro units (its definition among `micro_defs`)?
    pub fn is_micro_unit(&self, u: &OwnUnit) -> bool {
        !self.micro_defs.is_empty() && self.micro_defs.contains(&self.types[u.ty].def.name)
    }

    /// Can the unit repair for the micro layer: a builder that is no factory and no spy bot, with build power, and no
    /// micro unit.
    pub fn is_repairer(&self, u: &OwnUnit) -> bool {
        let d = &self.types[u.ty].def;
        d.builder
            && !d.factory
            && d.build_speed > 0.0
            && self.types[u.ty].class != Class::Spy
            && !self.is_micro_unit(u)
    }

    /// The holds whose repairer is the unit.
    pub fn patients(&self, r: i64) -> i64 {
        self.micro_holds
            .values()
            .filter(|h| h.repairer == Some(r))
            .count() as i64
    }

    /// Takes in a hold command the host sends; the runtime checked it.
    pub fn apply_micro(&mut self, o: &crate::protocol::Order) {
        self.state_version += 1;
        let frame = self.frame;
        match o.cmd {
            "micro_hold" => {
                let at = o.at.unwrap_or((0, 0));
                let kind = if o.target.is_some() { "repair" } else { "pull" };
                match self.micro_holds.get_mut(&o.unit) {
                    Some(h) => {
                        if h.repairer != o.target {
                            h.ordered = false;
                        }
                        h.at = at;
                        h.repairer = o.target;
                        if o.target.is_some() {
                            h.kind = "repair";
                        }
                    }
                    None => {
                        self.micro_holds.insert(
                            o.unit,
                            MicroHold {
                                since: frame,
                                at,
                                repairer: o.target,
                                ordered: false,
                                cause: o.why.clone().unwrap_or_default(),
                                kind,
                            },
                        );
                    }
                }
            }
            "micro_release" => {
                self.micro_holds.remove(&o.unit);
            }
            "micro_repair" => {
                if let Some(h) = o.target.and_then(|t| self.micro_holds.get_mut(&t)) {
                    h.ordered = true;
                }
            }
            "micro_drop" => {
                if let Some(h) = self.micro_holds.get_mut(&o.unit) {
                    h.repairer = None;
                    h.ordered = false;
                }
            }
            "micro_stamp" => {
                if let Some(s) = o.state {
                    self.stamps.insert((o.unit, s), frame);
                }
            }
            // a unit's note: a point kept for it under an enum value
            "micro_note" => {
                if let (Some(s), Some(at)) = (o.state, o.at) {
                    self.notes.insert((o.unit, s), (at, frame));
                }
            }
            // the unit's trade posture for focus fire, from this frame (focus.rs `in_trade`)
            "micro_trade" => {
                self.trade_posture.insert(o.unit, frame);
            }
            _ => {}
        }
    }

    /// The queues after a full state (`queues`). A unit gone loses its queue; a factory has none (its production queue
    /// is `queue_length`).
    fn refresh_queues(&mut self, st: &State) {
        let units = &self.units;
        self.queues.retain(|id, _| units.contains_key(id));
        self.refresh_queues_of(st);
    }

    /// The queues of the units a state carries; also a micro state's with host.micro_units, which carries the
    /// repairers' queues.
    fn refresh_queues_of(&mut self, st: &State) {
        for u in &st.units {
            let Some(me) = self.units.get(&u.id) else {
                continue;
            };
            if self.types[me.ty].class == Class::Factory {
                self.queues.remove(&u.id);
                continue;
            }
            let on_way = u.pending.unwrap_or(0) > 0;
            // The engine's queue, where the state carries it and no order of ours is on its way.
            if let (Some(jobs), false) = (&u.jobs, on_way) {
                let list: Vec<Job> = jobs.iter().map(|j| self.job_of(j)).collect();
                if list.is_empty() {
                    self.queues.remove(&u.id);
                } else {
                    self.queues.insert(u.id, list);
                }
                continue;
            }
            let Some(list) = self.queues.get_mut(&u.id) else {
                continue;
            };
            match u.pending {
                // Every order has reached the engine: its queue is no longer than the engine's, which finishes its
                // first job first (a move at the front, the bridge's, makes the engine's longer for a while).
                Some(0) => {
                    let n = u.queue.max(0) as usize;
                    if list.len() > n {
                        list.drain(..list.len() - n);
                    }
                }
                Some(_) => {}
                // Without `pending` no order on its way is counted: only an idle unit's queue is known (empty).
                None => {
                    if me.idle {
                        list.clear();
                    }
                }
            }
            // The build the unit is on: the jobs before it are done.
            if let Some(b) = self.units.get(&u.building) {
                if let Some(i) = list.iter().position(|j| {
                    j.cmd == "build"
                        && j.ty == Some(b.ty)
                        && j.at
                            .is_some_and(|p| within_milli(p, (b.x, b.z), JOB_STARTED_ELMOS * 1000))
                }) {
                    list.drain(..i);
                }
            }
            if list.is_empty() {
                self.queues.remove(&u.id);
            }
        }
    }

    /// A job of the state's queue as the host keeps it.
    fn job_of(&self, j: &crate::protocol::JobMsg) -> Job {
        Job {
            cmd: JOB_KINDS
                .iter()
                .find(|k| **k == j.cmd)
                .copied()
                .unwrap_or("other"),
            ty: j.def.as_deref().and_then(|d| self.type_of_name(d)),
            at: j.at.map(|(x, z)| (el(x), el(z))),
            // a feature target comes as its own id; then `target` (offset past the units) is no unit
            target: if j.feature.is_some() { None } else { j.target },
            feature: j.feature,
        }
    }

    /// Is a `stockpile` order asking for `want` missiles not sent: the launcher holds that many, ready and queued
    /// together, or has that many ready and nothing queued, or was asked for the same count within the last 3 s.
    pub fn stock_held(&self, unit: i64, want: Option<i64>) -> bool {
        let Some(n) = want else {
            return false;
        };
        if let Some(&(ready, queued)) = self.stock.get(&unit) {
            if ready + queued == n || (ready >= n && queued == 0) {
                return true;
            }
        }
        self.stock_sent
            .get(&unit)
            .is_some_and(|&(m, f)| m == n && self.frame - f <= 3 * self.fps.max(1))
    }

    /// An order the host sent, in the queue it keeps for the unit: a stop empties it, an order that replaces the queue
    /// starts it again, a queued one appends; a move at the front (a micro step), a set-target and a factory's
    /// production leave it alone.
    pub fn note_order(&mut self, o: &crate::protocol::Order) {
        self.state_version += 1;
        // Orders that leave the queue as it is: the states (a stockpile's wish is remembered, so that it is not sent
        // again at once), and what goes to the queue's front (a step, a D-gun shot, the engine's WAIT, which is lifted
        // from there): the host keeps the jobs behind it.
        if let (true, Some(n)) = (o.cmd == "stockpile", o.state) {
            self.stock_sent.insert(o.unit, (n, self.frame));
        }
        if o.front
            || matches!(
                o.cmd,
                "set_target"
                    | "fire_state"
                    | "manual_fire"
                    | "move_state"
                    | "on_off"
                    | "repeat"
                    | "priority"
                    | "wait"
                    | "auto_repair"
                    | "idle_mode"
                    | "cloak"
                    | "stockpile"
                    | "cancel_target"
                    | "self_destruct"
                    | "trajectory"
                    | "conversion"
            )
            || self.class_of_unit(o.unit) == Some(Class::Factory)
        {
            return;
        }
        if o.cmd == "stop" {
            self.queues.remove(&o.unit);
            self.move_goals.remove(&o.unit);
            return;
        }
        let cmd = match o.cmd {
            "build" => "build",
            "repair" => "repair",
            "guard" => "guard",
            "move" => "move",
            "fight" => "fight",
            "patrol" => "patrol",
            "attack" => "attack",
            // a resurrection is `task_other`, as the bridge's jobs name it
            "reclaim" => "reclaim",
            _ => "other",
        };
        let job = Job {
            cmd,
            ty: o.def.as_deref().and_then(|d| self.type_of_name(d)),
            at: o.at,
            target: o.target,
            feature: o.feature,
        };
        let list = self.queues.entry(o.unit).or_default();
        if !o.queue {
            list.clear();
        }
        list.push(job);
        // the goal an idle is measured against (`unreached`): the last move or fight sent
        match (cmd, o.at) {
            ("move" | "fight", Some(p)) => {
                self.move_goals.insert(o.unit, p);
            }
            _ => {
                self.move_goals.remove(&o.unit);
            }
        }
    }

    /// A job's place: its own, or its target's where the target is one of our units or a known enemy.
    pub fn job_place(&self, j: &Job) -> Option<(i64, i64)> {
        j.at.or_else(|| {
            // a feature's place
            if let Some(g) = j.feature.and_then(|f| self.features.get(&f)) {
                return Some((g.x, g.z));
            }
            let t = j.target?;
            self.units
                .get(&t)
                .map(|u| (u.x, u.z))
                .or_else(|| self.enemies.get(&t).map(|m| (m.x, m.z)))
        })
    }

    /// The armed enemies of known type at the tier within `r_milli` of a point, weighed as `enemy_force_near` weighs
    /// them (metal times health share): their weighted mean place (rounded to whole elmos) and their weighted spread
    /// (the root of the weighted mean squared distance from it, elmos). `None` when there is none (or their weight is
    /// 0).
    pub fn enemy_cluster(
        &self,
        p: (i64, i64),
        r_milli: i64,
        seen_only: bool,
    ) -> Option<((i64, i64), f64)> {
        let items: Vec<((f64, f64), f64)> = self
            .enemies_near_ids(p, r_milli, seen_only)
            .into_iter()
            .filter_map(|id| self.enemies.get(&id))
            .filter_map(|m| m.ty.map(|t| (m, t)))
            .filter(|(m, t)| {
                let d = &self.types[*t].def;
                d.weapons > 0
                    && d.ground_range.max(d.air_range) > 0.0
                    && within_milli(p, (m.x, m.z), r_milli)
            })
            .map(|(m, t)| {
                (
                    (m.x as f64, m.z as f64),
                    self.enemy_share(m, t) * self.types[t].def.metal,
                )
            })
            .collect();
        let total: f64 = items.iter().map(|i| i.1).sum();
        if items.is_empty() || total <= 0.0 {
            return None;
        }
        let cx = items.iter().map(|i| i.0 .0 * i.1).sum::<f64>() / total;
        let cz = items.iter().map(|i| i.0 .1 * i.1).sum::<f64>() / total;
        let var = items
            .iter()
            .map(|i| ((i.0 .0 - cx).powi(2) + (i.0 .1 - cz).powi(2)) * i.1)
            .sum::<f64>()
            / total;
        Some(((cx.round() as i64, cz.round() as i64), var.sqrt()))
    }

    /// A type's strength (`power_of`): the root of its damage a second times its full health, sqrt(dps x hp)
    /// (Lanchester's square law: a force's fighting strength grows with the square of its numbers, each unit weighing
    /// damage rate times durability); 0 for a type without weapons.
    pub fn strength(&self, ty: usize) -> f64 {
        let d = &self.types[ty].def;
        if d.weapons == 0 {
            return 0.0;
        }
        (d.dps.max(0.0) * d.max_hp.max(0.0)).sqrt()
    }

    /// An enemy's health share as last read (unread: whole), 0 to 1.
    pub fn enemy_share(&self, m: &EnemyMem, ty: usize) -> f64 {
        let full = self.types[ty].def.max_hp;
        match m.hp {
            Some(h) if full > 0.0 => (h / full).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }

    /// The threat the armed enemies of known type at a tier pose where `reach` holds for (their place, their ground
    /// range, or with `air` their air range, in thousandths): each its strength times its health share;
    /// enemies whose weapons do not hit that layer count nothing.
    pub fn threat(
        &self,
        seen_only: bool,
        air: bool,
        reach: impl Fn(((i64, i64), i64)) -> bool,
    ) -> f64 {
        self.enemies_at(seen_only)
            .filter_map(|m| m.ty.map(|t| (m, t)))
            .filter(|(_, t)| self.types[*t].def.weapons > 0)
            .filter_map(|(m, t)| {
                let d = &self.types[t].def;
                let range = if air { d.air_range } else { d.ground_range };
                (range > 0.0 && reach(((m.x, m.z), (range * 1000.0).round() as i64)))
                    .then(|| self.strength(t) * self.enemy_share(m, t))
            })
            .sum()
    }

    /// Our finished armed units within `r_milli` of a point (the commander and towers too): each its strength times its
    /// health share.
    pub fn power_near(&self, p: (i64, i64), r_milli: i64) -> f64 {
        self.grid_ids(true, p, r_milli, 0)
            .iter()
            .filter_map(|id| self.units.get(id))
            .filter(|u| u.done && within_milli(p, (u.x, u.z), r_milli))
            .map(|u| self.unit_power(u))
            .sum()
    }

    /// The armed enemies of known type at a tier within `r_milli` of a point: each its strength times its health share.
    pub fn enemy_power_near(&self, p: (i64, i64), r_milli: i64, seen_only: bool) -> f64 {
        self.enemies_near_ids(p, r_milli, seen_only)
            .into_iter()
            .filter_map(|id| self.enemies.get(&id))
            .filter_map(|m| m.ty.map(|t| (m, t)))
            .map(|(m, t)| self.strength(t) * self.enemy_share(m, t))
            .sum()
    }

    /// The enemies of a state or micro state: their places, types, and (micro) velocities and health; the enemies the
    /// bridge saw destroyed are forgotten.
    fn take_enemies(&mut self, st: &State, full: bool) {
        for e in &st.enemies {
            let ty = e.def.as_deref().and_then(|n| self.enemy_type_of_name(n));
            let old = self.enemies.get(&e.id);
            let known = old.and_then(|m| m.ty);
            let (vel, moved) = match e.vel {
                Some(v) => (v, st.frame),
                None => old.map_or(((0.0, 0.0), 0), |o| (o.vel, o.moved)),
            };
            let hp = e.hp.or(old.and_then(|o| o.hp));
            // a full state's velocity of an enemy in sight, kept apart from the micro states'
            let (svel, smoved) = match e.svel {
                Some(v) => (v, st.frame),
                None => old.map_or(((0.0, 0.0), 0), |o| (o.svel, o.smoved)),
            };
            // the build progress of a frame in sight; an enemy in sight without it (a full state's velocity is read
            // only in sight) is finished; otherwise (radar, a micro state) as known
            let bp = match e.bp {
                Some(b) if b < 1.0 => Some(b.max(0.0)),
                Some(_) => None,
                None if e.svel.is_some() => None,
                None => old.and_then(|o| o.bp),
            };
            // a sonar contact of a full state; the micro states leave it as it was
            let son_frame = if full && e.son {
                st.frame
            } else {
                old.map_or(0, |o| o.son_frame)
            };
            // identified until seen destroyed
            if let Some(t) = ty.or(known) {
                self.identified.insert(e.id, t);
            }
            self.enemies.insert(
                e.id,
                EnemyMem {
                    id: e.id,
                    ty: ty.or(known),
                    x: el(e.x),
                    z: el(e.z),
                    seen: self.now,
                    vel,
                    moved,
                    hp,
                    svel,
                    smoved,
                    typed_frame: if ty.is_some() {
                        st.frame
                    } else {
                        old.map_or(0, |o| o.typed_frame)
                    },
                    bp,
                    son_frame,
                },
            );
        }
        for g in &st.gone {
            self.enemies.remove(g);
            self.identified.remove(g);
            self.destroyed.insert(*g);
        }
    }

    /// Forgets the enemies not seen for too long: a unit after `memory` thinks; a building (a known type that does not
    /// move) after `building_memory`, and beyond `memory` at once when one of our finished units stands within
    /// `building_check` of its place and the state did not report it there (it was destroyed out of our sight). With
    /// the defaults (`building_memory` = `memory`) every enemy is forgotten after `memory`.
    fn forget_enemies(&mut self) {
        let (memory, keep, check, now) = (
            self.memory,
            self.building_memory,
            self.building_check,
            self.now,
        );
        let types = &self.types;
        let units = &self.units;
        let until_gone = self.until_seen_gone;
        let (units_gone, unit_keep) = (self.unit_until_seen_gone, self.unit_memory);
        // The aimed kill: a building without weapons that one of our units aimed its weapon at after the last state that
        // reported it, and that this state does not report, was killed by our fire. The bridge reports an enemy
        // destroyed only in our sight (`gone`); one we killed while it was a radar blip (shelled from long range) stays
        // remembered until one of ours comes within host.building_check_elmos of its place. A building on radar leaves
        // the report only when it dies or the radar goes; our weapons do not aim at what is not there. An armed building
        // stays remembered until its place is seen without it, so that the aimed kill never forgets a tower that stands.
        let (aims, fps) = (&self.aim_frames, self.fps.max(1));
        let mut forgotten: Vec<i64> = Vec::new();
        self.enemies.retain(|id, m| {
            let age = now - m.seen;
            let building = m.ty.is_some_and(|t| types[t].def.speed <= 0.0);
            let armed = m.ty.is_some_and(|t| types[t].def.dps > 0.0);
            if building && !armed && age > 0 && aims.get(id).is_some_and(|f| *f >= m.seen * fps) {
                forgotten.push(*id);
                return false;
            }
            // A unit (or a radar blip) until its last place is seen without it: at the first state that does not report
            // it while one of our finished units sees that place (its type's sight; none sent: the building check's
            // distance); at most `unit_memory` thinks.
            if units_gone && !building {
                if age <= 0 {
                    return true;
                }
                if age > unit_keep {
                    return false;
                }
                return !units.values().any(|u| {
                    let sight = types[u.ty].def.sight;
                    let r = if sight > 0.0 {
                        (sight * 1000.0).round() as i64
                    } else {
                        check
                    };
                    u.done && r > 0 && within_milli((u.x, u.z), (m.x, m.z), r)
                });
            }
            // Until its place is seen without it: at the first state that does not report it while one of our finished
            // units stands near its place.
            if until_gone && building {
                return age <= 0
                    || !(check > 0
                        && units
                            .values()
                            .any(|u| u.done && within_milli((u.x, u.z), (m.x, m.z), check)));
            }
            if age <= memory {
                return true;
            }
            if !building || age > keep {
                return false;
            }
            !(check > 0
                && units
                    .values()
                    .any(|u| u.done && within_milli((u.x, u.z), (m.x, m.z), check)))
        });
        for id in forgotten {
            self.identified.remove(&id);
        }
    }

    /// Is a known type anti-air for `aa_cover`: it does not fly and has a weapon that hits aircraft only (the bridge
    /// counts in `ground_weapons` every weapon that is not for aircraft only), with an air range?
    pub fn is_anti_air(&self, ty: usize) -> bool {
        let d = &self.types[ty].def;
        !d.air && d.weapons > d.ground_weapons && d.air_range > 0.0
    }

    /// The metal of the known anti-air at a tier (`is_anti_air`) whose air range plus `margin_milli` (thousandths of an
    /// elmo) reaches the straight line from `a` to `b` (a point when they coincide); each enemy once.
    pub fn aa_cover(
        &self,
        a: (i64, i64),
        b: (i64, i64),
        margin_milli: i64,
        seen_only: bool,
    ) -> f64 {
        self.enemies_at(seen_only)
            .filter_map(|m| m.ty.map(|t| (m, t)))
            .filter(|(_, t)| self.is_anti_air(*t))
            .filter(|(m, t)| {
                let r = (self.types[*t].def.air_range * 1000.0).round() as i64 + margin_milli;
                within_line_milli(a, b, (m.x, m.z), r)
            })
            .map(|(_, t)| self.types[t].def.metal)
            .sum()
    }

    /// The weapon targets of our units in a message (`aim_frames`): each aimed enemy's frame.
    fn take_aims(&mut self, st: &State) {
        for u in &st.units {
            if let Some(t) = u.weapon.wtarget {
                let f = self.aim_frames.entry(t).or_insert(st.frame);
                *f = (*f).max(st.frame);
            }
        }
        let horizon = st.frame - 60 * self.fps.max(1);
        if self.aim_frames.len() > 512 || st.frame % (30 * self.fps.max(1)) == 0 {
            self.aim_frames.retain(|_, f| *f >= horizon);
        }
    }

    /// A hit's attacker: where it stood, its type, and our unit's reach against it (the air range against an aircraft,
    /// else the ground range).
    fn attacker_of(&self, h: &HitMsg, u: &OwnUnit) -> (Option<(i64, i64)>, Option<usize>, f64) {
        let at = h.attacker_at.map(|(x, z)| (el(x), el(z)));
        let ty = h
            .attacker_def
            .as_deref()
            .and_then(|n| self.enemy_type_of_name(n));
        (at, ty, self.range_against(u.ty, ty))
    }

    /// The full state's hits on our units from fire they cannot answer (`blind_hits`): the attacker not seen, or
    /// standing beyond our unit's reach against it (its ground range, or air range against an aircraft, plus 24 for its
    /// own size: the `outranged` test of `take_hits`). Our unit's place as this state gives it.
    fn take_blind_hits(&mut self, st: &State) {
        let keep = self.bar_param("bar.bf_keep_s", 60.0);
        // (bar.bf_margin_elmos, default 24: the `outranged` test's slack) how far beyond our unit's reach the attacker
        // must stand: without a margin, units leave a fight because enemies hit them from just beyond their reach;
        // long-range nibbling from far away is the target
        let margin = self.bar_param("bar.bf_margin_elmos", 24.0);
        let horizon = st.frame - self.frames(keep);
        self.blind_hits.retain(|(f, _, _)| *f >= horizon);
        for h in &st.hits {
            let Some(u) = self.units.get(&h.unit) else {
                continue;
            };
            let pos = (u.x, u.z);
            let (at, _, range) = self.attacker_of(h, u);
            let beyond = at.is_none_or(|a| dist_milli(a, pos) as f64 > (range + margin) * 1000.0);
            if beyond && h.damage > 0.0 {
                self.blind_hits.push((h.frame, pos, h.damage));
            }
        }
    }

    /// (`bar.gl` above 0) Takes in a message's part of the value trade, before its enemies are taken (an enemy seen
    /// destroyed is still in the memory, at its last place and with its type):
    /// - every enemy whose health the message carries: the share it lost since our side last read it, as metal (its
    ///   type's cost times its build share), at its place;
    /// - every enemy seen destroyed (`gone`) of a known type, once: the share it had left (the whole when none was
    ///   read);
    /// - (`full`) every hit on our units, at the unit's place.
    ///
    /// The enemies' damage is read where our side sees their health (the bridge's micro states: near our micro units),
    /// so fire on what our side does not see is counted only when it dies in sight. Off (the default): nothing is kept.
    fn take_trade(&mut self, st: &State, full: bool) {
        if self.bar_param("bar.gl", 0.0) <= 0.0 {
            return;
        }
        let keep = self.bar_param("bar.gl_keep_s", 120.0).max(1.0);
        let horizon = st.frame - self.frames(keep);
        self.gl_dealt.retain(|(f, _, _)| *f >= horizon);
        self.gl_hits.retain(|(f, _, _)| *f >= horizon);
        self.gl_gone.retain(|_, f| *f >= horizon);
        for e in &st.enemies {
            let (Some(hp), Some(mx)) = (e.hp, e.max_hp) else {
                continue;
            };
            if mx <= 0.0 {
                continue;
            }
            let share = (hp / mx).clamp(0.0, 1.0);
            let old = self.enemies.get(&e.id);
            let ty = e
                .def
                .as_deref()
                .and_then(|n| self.enemy_type_of_name(n))
                .or(old.and_then(|m| m.ty));
            let built =
                e.bp.or(old.and_then(|m| m.bp))
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
            if let Some(prev) = self.gl_hp.insert(e.id, share) {
                if let (Some(t), true) = (ty, prev > share) {
                    let m = (prev - share) * self.types[t].def.metal * built;
                    self.gl_dealt.push((st.frame, (el(e.x), el(e.z)), m));
                }
            }
        }
        for g in &st.gone {
            let left = self.gl_hp.remove(g).unwrap_or(1.0);
            if self.gl_gone.contains_key(g) {
                continue;
            }
            let Some(m) = self.enemies.get(g) else {
                continue;
            };
            let Some(t) = m.ty else {
                continue;
            };
            let built = m.bp.unwrap_or(1.0).clamp(0.0, 1.0);
            let at = (m.x, m.z);
            let whole = self.types[t].def.metal * built;
            self.gl_dealt
                .push((st.frame, at, left * self.types[t].def.metal * built));
            self.gl_gone.insert(*g, st.frame);
            // the whole of it, not the damage, by the enemy's own domain, for `killed_in`
            let domain = self.type_domain(t, at);
            self.killed_dom.push((st.frame, domain, whole));
        }
        if full {
            for h in &st.hits {
                if let (Some(u), true) = (self.units.get(&h.unit), h.damage > 0.0) {
                    self.gl_hits.push((h.frame, (u.x, u.z), h.damage));
                }
            }
            // an enemy no longer known: its last health is forgotten with it
            let known = &self.enemies;
            self.gl_hp.retain(|id, _| known.contains_key(id));
        }
    }

    /// The metal of the damage our side dealt to enemies within `r_milli` (thousandths of an elmo) of a point in the
    /// last `s` seconds (`gl_dealt`).
    pub fn dealt_near(&self, p: (i64, i64), r_milli: i64, s: f64) -> f64 {
        let since = self.frame - self.frames(s);
        self.gl_dealt
            .iter()
            .filter(|(f, q, _)| *f >= since && within_milli(p, *q, r_milli))
            .map(|(_, _, m)| *m)
            .sum()
    }

    /// The health our units within `r_milli` of a point lost in the last `s` seconds to every hit the full states
    /// reported (`gl_hits`): answerable or not (`blind_fire_near` is the part they could not answer).
    pub fn taken_near(&self, p: (i64, i64), r_milli: i64, s: f64) -> f64 {
        let since = self.frame - self.frames(s);
        self.gl_hits
            .iter()
            .filter(|(f, q, _)| *f >= since && within_milli(p, *q, r_milli))
            .map(|(_, _, d)| *d)
            .sum()
    }

    /// The metal of our finished units destroyed within `r_milli` (thousandths of an elmo) of a point in the last `s`
    /// seconds (`losses`).
    pub fn lost_near(&self, p: (i64, i64), r_milli: i64, s: f64) -> f64 {
        let since = self.frame - self.frames(s);
        self.losses
            .iter()
            .filter(|(f, q, _, _)| *f >= since && within_milli(p, *q, r_milli))
            .map(|(_, _, m, _)| *m)
            .sum()
    }

    /// The domain a type at a place (elmos) counts in for `lost_in` and `killed_in`: 1 land, 2 water, 3 air. A unit
    /// that moves by `move_domain`: flying: air; floating or moving under water: water; every other (hovering and
    /// amphibious ones too): land. One that does not move, a building, by the ground it stands on (under the water
    /// level: water), and without the terrain by its definition's water flag.
    pub fn type_domain(&self, ty: usize, at: (i64, i64)) -> u8 {
        match crate::binding::move_domain_of(self, ty) as i64 {
            6 => 3,
            4 | 5 => 2,
            0 => {
                let in_water = self
                    .terrain
                    .height(at.0 as f64, at.1 as f64)
                    .map_or(self.types[ty].def.water, |h| h < 0.0);
                if in_water {
                    2
                } else {
                    1
                }
            }
            _ => 1,
        }
    }

    /// The metal of our finished units of a domain destroyed in the last `s` seconds (`lost_dom`); an unknown domain or
    /// `s` not above 0: 0.
    pub fn lost_in(&self, domain: i64, s: f64) -> f64 {
        self.domain_metal(&self.lost_dom, domain, s)
    }

    /// The metal of the enemies of a domain seen destroyed in the last `s` seconds (`killed_dom`); an unknown domain or
    /// `s` not above 0: 0.
    pub fn killed_in(&self, domain: i64, s: f64) -> f64 {
        self.domain_metal(&self.killed_dom, domain, s)
    }

    fn domain_metal(&self, list: &[(i64, u8, f64)], domain: i64, s: f64) -> f64 {
        if s <= 0.0 {
            return 0.0;
        }
        let since = self.frame - self.frames(s);
        list.iter()
            .filter(|(f, d, _)| *f >= since && i64::from(*d) == domain)
            .map(|(_, _, m)| *m)
            .sum()
    }

    /// The health our units lost within `r_milli` (thousandths of an elmo) of a point in the last `s` seconds to fire
    /// they could not answer (`blind_hits`).
    pub fn blind_fire_near(&self, p: (i64, i64), r_milli: i64, s: f64) -> f64 {
        let since = self.frame - self.frames(s);
        self.blind_hits
            .iter()
            .filter(|(f, q, _)| *f >= since && within_milli(p, *q, r_milli))
            .map(|(_, _, d)| *d)
            .sum()
    }

    /// Where an enemy shot near a point came from: the latest shot sighting within `near_milli` (thousandths of an
    /// elmo) of the point, over the kept window (`shots`), followed back along its velocity `back` elmos from its
    /// place, within the map (none seen: none). Ties: the lower projectile id.
    pub fn shot_from(&self, p: (i64, i64), near_milli: i64, back: f64) -> Option<(i64, i64)> {
        let s = self
            .shots
            .iter()
            .filter(|s| within_milli(p, (s.x.round() as i64, s.z.round() as i64), near_milli))
            .max_by(|a, b| a.frame.cmp(&b.frame).then(b.id.cmp(&a.id)))?;
        let v = (s.vx * s.vx + s.vz * s.vz).sqrt();
        if v <= 0.0 {
            return None;
        }
        let clamp = |x: f64, hi: i64| (x.round() as i64).clamp(0, (hi - 1).max(0));
        let (mx, mz) = if self.map.0 > 0 && self.map.1 > 0 {
            self.map
        } else {
            (i64::MAX, i64::MAX)
        };
        Some((
            clamp(s.x - s.vx / v * back, mx),
            clamp(s.z - s.vz / v * back, mz),
        ))
    }

    /// Takes in the hits of a message: each hit unit's memory, and a `damaged` event for each hit whose attacker the
    /// engine named and the player saw (at the attacker's place).
    fn take_hits(&mut self, st: &State) -> Vec<Event> {
        let mut events = Vec::new();
        let horizon = st.frame - self.hit_memory;
        for h in &st.hits {
            // the attacker's last hit on any unit of ours (`enemy_hit_s`), also when the hit killed it
            if let Some(a) = h.attacker {
                let f = self.enemy_hit_frames.entry(a).or_insert(h.frame);
                *f = (*f).max(h.frame);
            }
            let Some(u) = self.units.get(&h.unit) else {
                continue;
            };
            let pos = (u.x, u.z);
            let (at, aty, range) = self.attacker_of(h, u);
            let m = self.hits.entry(h.unit).or_default();
            m.frame = m.frame.max(h.frame);
            m.hits.push((h.frame, h.damage));
            m.hits.retain(|(f, _)| *f > horizon);
            m.attacker = h.attacker;
            m.attacker_ty = aty.or(m.attacker_ty.filter(|_| h.attacker.is_some()));
            m.attacker_at = at;
            // Beyond our weapon range (a little slack for the unit's own size), or not seen at all: being outranged.
            let beyond = at.is_none_or(|a| dist_milli(a, pos) as f64 > (range + 24.0) * 1000.0);
            if beyond {
                m.outranged_frame = Some(h.frame);
            }
            // `hurt`: every hit, its damage and the attacker where the player sees it, at our unit's place; only for
            // texts that answer it.
            if self.raise_hurt {
                let by = h.attacker.filter(|_| at.is_some());
                let note = by.map_or("attacker not seen".into(), |a| format!("enemy {a}"));
                events.push(Event {
                    by,
                    damage: Some(h.damage),
                    ..Event::new("hurt", h.unit, pos, note)
                });
            }
            // an attacker reported destroyed is not brought back by its own last hits: no
            // `damaged` event and no memory of it (`World::destroyed`)
            if h.attacker.is_some_and(|a| self.destroyed.contains(&a)) {
                continue;
            }
            if let (Some(a), Some(p)) = (h.attacker, at) {
                events.push(Event {
                    by: Some(a),
                    ..Event::new("damaged", h.unit, p, format!("enemy {a}"))
                });
                // The attacker is an enemy we see: keep it (a hit names it even outside the micro state's enemies), and
                // count it as seen where it stood, unless this message already placed it.
                let now = self.now;
                let m = self.enemies.entry(a).or_insert(EnemyMem {
                    id: a,
                    ty: aty,
                    x: p.0,
                    z: p.1,
                    seen: now,
                    vel: (0.0, 0.0),
                    moved: 0,
                    hp: None,
                    svel: (0.0, 0.0),
                    smoved: 0,
                    typed_frame: 0,
                    bp: None,
                    son_frame: 0,
                });
                if m.seen != now {
                    (m.x, m.z, m.seen) = (p.0, p.1, now);
                }
                if m.ty.is_none() {
                    m.ty = aty;
                }
                if let Some(t) = m.ty {
                    self.identified.insert(a, t);
                }
            }
        }
        events
    }

    /// Takes in a micro state: our fighters' places, health, velocities and reload state, the enemies near them, the
    /// hits and the enemies gone; nothing else changes (resources, spots, the build orders, our other units). Returns
    /// the `damaged` events.
    pub fn update_micro(&mut self, st: &State) -> Vec<Event> {
        self.gen += 1;
        // with units of the micro layer: what the last full state left, for the next full think
        if !self.micro_defs.is_empty() && self.full_view.is_none() {
            self.full_view = Some(Box::new(FullView {
                frame: self.frame,
                now: self.now,
                units: self.units.clone(),
                enemies: self.enemies.clone(),
                hits: self.hits.clone(),
                queues: self.queues.clone(),
                identified: self.identified.clone(),
                engaged: self.engaged.clone(),
                fights: self.fights.clone(),
                fire_on: self.fire_on.clone(),
                engaged_builders: self.engaged_builders.clone(),
            }));
        }
        self.frame = st.frame;
        self.now = st.frame / self.fps;
        self.add_defs(&st.defs);
        for u in &st.units {
            if let Some(o) = self.units.get_mut(&u.id) {
                o.x = el(u.x);
                o.z = el(u.z);
                if u.max_hp > 0.0 {
                    o.hp_pct = u.hp * 100.0 / u.max_hp;
                    o.hp = u.hp;
                }
                if let Some(v) = u.vel {
                    o.vel = v;
                    o.moved = st.frame;
                }
                if u.reloaded.is_some() {
                    o.reloaded = u.reloaded;
                }
                // the weapon state, where the micro state carries it
                if u.weapon.carried() {
                    o.weapon = u.weapon;
                }
                if let Some(p) = u.pending {
                    o.queue = u.queue;
                    o.idle = u.idle;
                    o.pending = p;
                }
                // finished since the last state
                if !o.done && u.build >= 1.0 && !self.micro_defs.is_empty() {
                    o.done = true;
                }
            }
        }
        // (host.micro_units) The micro state carries every finished micro unit and repairer of ours (the bridge says
        // so): one of them it does not carry is gone, and the repairers' queues come with it.
        if !self.micro_defs.is_empty() && st.micro_all {
            let listed: BTreeSet<i64> = st.units.iter().map(|u| u.id).collect();
            let gone: Vec<i64> = self
                .units
                .values()
                .filter(|u| {
                    u.done
                        && !listed.contains(&u.id)
                        && (self.is_micro_unit(u) || self.is_repairer(u))
                })
                .map(|u| u.id)
                .collect();
            for id in gone {
                self.units.remove(&id);
            }
            self.refresh_queues_of(st);
            self.prune_micro();
        }
        self.take_projectiles(st);
        // our units' weapon targets, for the aimed-kill memory
        self.take_aims(st);
        // (bar.gl) the enemies' health drops the micro state shows
        self.take_trade(st, false);
        self.take_enemies(st, false);
        let events = self.take_hits(st);
        // the micro's hits at their grain
        if !self.micro_defs.is_empty() {
            for h in &st.hits {
                self.micro_hits
                    .entry(h.unit)
                    .or_default()
                    .push((h.frame, h.damage));
                *self.micro_since_full.entry(h.unit).or_insert(0.0) += h.damage;
            }
        }
        self.refresh_combat();
        events
    }

    /// The enemies in sight within `r` (elmos) of a point.
    fn seen_within(&self, p: (i64, i64), r: f64) -> impl Iterator<Item = &EnemyMem> {
        let now = self.now;
        let r = (r * 1000.0) as i64;
        self.enemies
            .values()
            .filter(move |m| m.seen == now && within_milli(p, (m.x, m.z), r))
    }

    /// How far a type's weapons reach a target of a type: its air range against an aircraft, else its ground range (a
    /// radar blip of unknown type counts as on the ground).
    pub fn range_against(&self, ty: usize, target: Option<usize>) -> f64 {
        let d = &self.types[ty].def;
        if target.is_some_and(|t| self.types[t].def.air) {
            d.air_range
        } else {
            d.ground_range
        }
    }

    /// Derives `engaged`, `fights` and `fire_on`: a fighter is engaged when an enemy in sight is within its weapon
    /// range against that enemy plus `reach` (the ground or air range, and only an enemy it can hit at all); engaged
    /// fighters within `fight_link` of each other (by chains) are one fight; an enemy's incoming fire is the damage per
    /// second of the engaged fighters whose range against it reaches it.
    pub fn refresh_combat(&mut self) {
        let mut engaged = Vec::new();
        let mut fire_on: BTreeMap<i64, f64> = BTreeMap::new();
        for u in self.units.values() {
            let t = &self.types[u.ty];
            if !u.done || !is_fighter(t) {
                continue;
            }
            let p = (u.x, u.z);
            let longest = t.def.ground_range.max(t.def.air_range);
            let mut any = false;
            for m in self.seen_within(p, longest + self.reach) {
                let range = self.range_against(u.ty, m.ty);
                if range <= 0.0
                    || !within_milli(p, (m.x, m.z), ((range + self.reach) * 1000.0) as i64)
                {
                    continue;
                }
                any = true;
                if within_milli(p, (m.x, m.z), (range * 1000.0) as i64) {
                    *fire_on.entry(m.id).or_insert(0.0) += t.def.dps;
                }
            }
            if any {
                engaged.push(u.id);
            }
        }
        // The fights: chains of engaged fighters within the link distance, each keyed by its first member.
        let link = (self.fight_link * 1000.0) as i64;
        let pos: Vec<(i64, (i64, i64))> = engaged
            .iter()
            .map(|id| (*id, (self.units[id].x, self.units[id].z)))
            .collect();
        let near = |i: usize, j: usize| within_milli(pos[i].1, pos[j].1, link);
        let fights: BTreeMap<i64, Vec<i64>> = chains(pos.len(), near)
            .iter()
            .map(|g| (pos[g[0]].0, g.iter().map(|&i| pos[i].0).collect()))
            .collect();
        self.engaged = engaged;
        self.fights = fights;
        self.fire_on = fire_on;
        // Our mobile builders an armed enemy in sight reaches (its range against them plus the reach).
        let reach = (self.reach * 1000.0) as i64;
        let now = self.now;
        let builders: Vec<i64> = self
            .units
            .values()
            .filter(|u| u.done && self.types[u.ty].class == Class::Constructor)
            .filter(|u| {
                self.enemies.values().any(|m| {
                    m.seen == now
                        && m.ty.is_some_and(|t| {
                            let r = self.range_against(t, Some(u.ty));
                            self.types[t].def.weapons > 0
                                && r > 0.0
                                && within_milli((u.x, u.z), (m.x, m.z), (r * 1000.0) as i64 + reach)
                        })
                })
            })
            .map(|u| u.id)
            .collect();
        self.engaged_builders = builders;
        // focus fire's assignment (focus.rs; nothing without bar.ff_cover)
        self.refresh_focus();
    }

    /// The local force within `r_milli` (thousandths of an elmo) of a point: our finished armed units (`ours`; the
    /// commander and towers too) or the armed enemies of known type at the tier, each weighed by `by` (its metal or its
    /// damage a second; `FireOn`: its damage a second where its range against ground targets plus `r_milli` reaches the
    /// point, the distance not limited otherwise) times its health share (an enemy's as last read, unread: whole).
    pub fn force_near(
        &self,
        p: (i64, i64),
        r_milli: i64,
        ours: bool,
        seen_only: bool,
        by: Weigh,
    ) -> f64 {
        let near = |t: usize, at: (i64, i64)| match by {
            Weigh::FireOn => within_milli(
                p,
                at,
                (self.types[t].def.ground_range * 1000.0) as i64 + r_milli,
            ),
            _ => within_milli(p, at, r_milli),
        };
        let weight = |t: usize, share: f64| {
            let d = &self.types[t].def;
            share.clamp(0.0, 1.0)
                * match by {
                    Weigh::Metal => d.metal,
                    _ => d.dps,
                }
        };
        let armed = |t: usize| {
            let d = &self.types[t].def;
            d.weapons > 0 && d.ground_range.max(d.air_range) > 0.0
        };
        let extra = if matches!(by, Weigh::FireOn) {
            i64::MAX
        } else {
            0
        };
        let ids = self.grid_ids(ours, p, r_milli, extra);
        if ours {
            ids.iter()
                .filter_map(|id| self.units.get(id))
                .filter(|u| u.done && armed(u.ty) && near(u.ty, (u.x, u.z)))
                .map(|u| weight(u.ty, u.hp_pct / 100.0))
                .sum()
        } else {
            ids.iter()
                .filter_map(|id| self.enemies.get(id))
                .filter(|m| !seen_only || m.seen == self.now)
                .filter_map(|m| m.ty.map(|t| (m, t)))
                .filter(|(m, t)| armed(*t) && near(*t, (m.x, m.z)))
                .map(|(m, t)| weight(t, self.enemy_share(m, t)))
                .sum()
        }
    }

    /// The mean place of our units among `ids` (those gone left out), rounded to whole elmos; `None` when none is ours.
    pub fn centre(&self, ids: &[i64]) -> Option<(i64, i64)> {
        let ps: Vec<(i64, i64)> = ids
            .iter()
            .filter_map(|id| self.units.get(id).map(|u| (u.x, u.z)))
            .collect();
        if ps.is_empty() {
            return None;
        }
        let n = ps.len() as f64;
        let (sx, sz) = ps.iter().fold((0i64, 0i64), |a, p| (a.0 + p.0, a.1 + p.1));
        Some((
            (sx as f64 / n).round() as i64,
            (sz as f64 / n).round() as i64,
        ))
    }

    /// The per-axis median place of our units among `ids` (those gone left out): the lower middle of the sorted x and
    /// of the sorted z (index floor((n + 1) / 2) counted from 1); `None` when none is ours.
    pub fn median(&self, ids: &[i64]) -> Option<(i64, i64)> {
        let mut xs: Vec<i64> = Vec::new();
        let mut zs: Vec<i64> = Vec::new();
        for id in ids {
            if let Some(u) = self.units.get(id) {
                xs.push(u.x);
                zs.push(u.z);
            }
        }
        if xs.is_empty() {
            return None;
        }
        xs.sort_unstable();
        zs.sort_unstable();
        let m = (xs.len() + 1) / 2 - 1;
        Some((xs[m], zs[m]))
    }

    /// The steps of a group (`step_group`): each member's own place moved by the vector from the group's centre to `to`
    /// (the group keeps its shape), or, with `spread` (thousandths of an elmo) above 0, the members on a line through
    /// `to` across the direction of the step, `spread` apart, in the order of their place across it (ties by id), so no
    /// paths cross. Within the map; the members that are ours, in id order. Empty when none is ours.
    pub fn group_steps(&self, ids: &[i64], to: (i64, i64), spread: i64) -> Vec<(i64, (i64, i64))> {
        let mut members: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| self.units.contains_key(id))
            .collect();
        members.sort();
        members.dedup();
        let Some(c) = self.centre(&members) else {
            return Vec::new();
        };
        let clamp = |v: f64, hi: i64| (v.round() as i64).clamp(0, (hi.max(1) - 1).max(0));
        let (dx, dz) = ((to.0 - c.0) as f64, (to.1 - c.1) as f64);
        let len = (dx * dx + dz * dz).sqrt();
        if spread > 0 && len > 0.0 && members.len() > 1 {
            // Across the step: to its right as seen from the centre.
            let (nx, nz) = (-dz / len, dx / len);
            let mut by_side: Vec<(f64, i64)> = members
                .iter()
                .map(|id| {
                    let u = &self.units[id];
                    (((u.x - c.0) as f64) * nx + ((u.z - c.1) as f64) * nz, *id)
                })
                .collect();
            by_side.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let gap = spread as f64 / 1000.0;
            let mid = (by_side.len() as f64 - 1.0) / 2.0;
            let mut out: Vec<(i64, (i64, i64))> = by_side
                .iter()
                .enumerate()
                .map(|(k, (_, id))| {
                    let off = (k as f64 - mid) * gap;
                    (
                        *id,
                        (
                            clamp(to.0 as f64 + nx * off, self.map.0),
                            clamp(to.1 as f64 + nz * off, self.map.1),
                        ),
                    )
                })
                .collect();
            out.sort();
            return out;
        }
        members
            .iter()
            .map(|id| {
                let u = &self.units[id];
                (
                    *id,
                    (
                        clamp((u.x as f64) + dx, self.map.0),
                        clamp((u.z as f64) + dz, self.map.1),
                    ),
                )
            })
            .collect()
    }

    /// The fight a unit of ours is in (its key), if it is engaged.
    pub fn fight_of(&self, unit: i64) -> Option<i64> {
        self.fights
            .iter()
            .find(|(_, m)| m.binary_search(&unit).is_ok())
            .map(|(k, _)| *k)
    }

    /// Is a unit of ours outranged now: hit within the hit memory by an attacker beyond its weapon range or not seen?
    pub fn outranged(&self, unit: i64) -> bool {
        self.hits
            .get(&unit)
            .and_then(|h| h.outranged_frame)
            .is_some_and(|f| self.frame - f <= self.hit_memory)
    }

    /// Our fighters in combat: the engaged ones and the ones hit within the hit memory, ascending.
    pub fn in_combat(&self) -> Vec<i64> {
        let mut out: BTreeSet<i64> = self.engaged.iter().copied().collect();
        for (u, h) in &self.hits {
            if self.frame - h.frame <= self.hit_memory
                && self
                    .units
                    .get(u)
                    .is_some_and(|x| is_fighter(&self.types[x.ty]))
            {
                out.insert(*u);
            }
        }
        out.into_iter().collect()
    }

    /// The share of `members` that is outranged (0 for none).
    pub fn outranged_share(&self, members: &[i64]) -> f64 {
        if members.is_empty() {
            return 0.0;
        }
        members.iter().filter(|u| self.outranged(**u)).count() as f64 / members.len() as f64
    }

    /// The metal value of our finished fighters among `members`, and of the enemies in sight within their reach.
    pub fn fight_value(&self, members: &[i64]) -> (f64, f64) {
        let mut own = 0.0;
        let mut seen: BTreeSet<i64> = BTreeSet::new();
        for id in members {
            let Some(u) = self.units.get(id) else {
                continue;
            };
            let t = &self.types[u.ty];
            own += t.def.metal;
            for m in self.seen_within((u.x, u.z), t.def.range + self.reach) {
                seen.insert(m.id);
            }
        }
        let foe = seen
            .iter()
            .filter_map(|id| self.enemies[id].ty)
            .map(|t| &self.types[t])
            .filter(|t| t.def.weapons > 0)
            .map(|t| t.def.metal)
            .sum();
        (own, foe)
    }

    /// The remembered enemies at a tier: `seen` now (`seen == now`), else every one remembered.
    pub fn enemies_at(&self, seen_only: bool) -> impl Iterator<Item = &EnemyMem> {
        let now = self.now;
        self.enemies
            .values()
            .filter(move |m| !seen_only || m.seen == now)
    }

    pub fn ordered(&self, class: Class) -> usize {
        self.pending.iter().filter(|p| p.class == class).count()
    }

    pub fn class_of_unit(&self, id: i64) -> Option<Class> {
        self.units.get(&id).map(|u| self.types[u.ty].class)
    }

    /// The energy a type makes per second: its constant production plus its wind generation at the map's mean wind (at
    /// most its own rating) plus its tidal generation at the map's tidal strength.
    pub fn energy_yield(&self, ty: usize) -> f64 {
        let d = &self.types[ty].def;
        let wind = if d.wind > 0.0 {
            d.wind.min((self.wind.0 + self.wind.1) / 2.0)
        } else {
            0.0
        };
        d.energy_make + wind + d.tidal * self.tidal
    }

    /// Counts by class of our units (finished and not), for the trace's summary.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut out = BTreeMap::new();
        for u in self.units.values() {
            *out.entry(self.types[u.ty].class.name()).or_insert(0) += 1;
        }
        out
    }
}

/// Integer square root.
pub fn isqrt(v: u128) -> u128 {
    if v < 2 {
        return v;
    }
    let mut x = (v as f64).sqrt() as u128;
    while x * x > v {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= v {
        x += 1;
    }
    x
}

/// The fields of `bar.<field>_<kind>` keys whose suffix is a kind's name (kinds.tacl): the `type_param` fields that
/// fall back along a type's kinds. A key named by a definition (`_armpw`) or `_default` is not one (definitions are no
/// kinds' names).
pub fn kind_param_fields(params: &BTreeMap<String, f64>) -> BTreeSet<String> {
    let k = crate::kinds::Kinds::builtin();
    let mut out = BTreeSet::new();
    for key in params.keys() {
        let Some(rest) = key.strip_prefix("bar.") else {
            continue;
        };
        for name in &k.names {
            if let Some(field) = rest
                .strip_suffix(name.as_str())
                .and_then(|f| f.strip_suffix('_'))
            {
                if !field.is_empty() {
                    out.insert(field.to_string());
                }
            }
        }
    }
    out
}

/// The distance between two points in thousandths of an elmo (exact to the thousandth, no floats).
pub fn dist_milli(a: (i64, i64), b: (i64, i64)) -> i64 {
    let dx = (a.0 - b.0) as i128;
    let dz = (a.1 - b.1) as i128;
    isqrt(((dx * dx + dz * dz) as u128) * 1_000_000) as i64
}

/// `dist_milli(a, b) <= r_milli`, without the square root (the same answer: isqrt(v) <= r exactly when v < (r + 1)²).
pub fn within_milli(a: (i64, i64), b: (i64, i64), r_milli: i64) -> bool {
    if r_milli < 0 {
        return false;
    }
    let dx = (a.0 - b.0) as i128;
    let dz = (a.1 - b.1) as i128;
    let v = ((dx * dx + dz * dz) as u128) * 1_000_000;
    let r = r_milli as u128 + 1;
    v < r * r
}

/// Is the point `p` within `r_milli` (thousandths of an elmo) of the straight line from `a` to `b` (of `a` when they
/// coincide)? Exact in integers, like `within_milli`.
pub fn within_line_milli(a: (i64, i64), b: (i64, i64), p: (i64, i64), r_milli: i64) -> bool {
    if r_milli < 0 {
        return false;
    }
    let (dx, dz) = ((b.0 - a.0) as i128, (b.1 - a.1) as i128);
    let (wx, wz) = ((p.0 - a.0) as i128, (p.1 - a.1) as i128);
    let len2 = dx * dx + dz * dz;
    let t = wx * dx + wz * dz;
    if len2 == 0 || t <= 0 {
        return within_milli(a, p, r_milli);
    }
    if t >= len2 {
        return within_milli(b, p, r_milli);
    }
    // The distance to the line squared is |w|² - t² / len2: compare (|w|² len2 - t²) * 10⁶ with r² len2 (in milli).
    let r = r_milli as i128;
    ((wx * wx + wz * wz) * len2 - t * t) * 1_000_000 <= r * r * len2
}

/// The point `d_milli` thousandths of an elmo from `a` toward `b` (`a` itself when they coincide), within the map.
pub fn toward(a: (i64, i64), b: (i64, i64), d_milli: i64, map: (i64, i64)) -> (i64, i64) {
    let len = dist_milli(a, b);
    if len == 0 {
        return a;
    }
    let dx = (b.0 - a.0) as i128 * d_milli as i128 / len as i128;
    let dz = (b.1 - a.1) as i128 * d_milli as i128 / len as i128;
    let clamp = |v: i128, hi: i64| v.clamp(0, (hi.max(1) - 1) as i128) as i64;
    (
        clamp(a.0 as i128 + dx, map.0),
        clamp(a.1 as i128 + dz, map.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str) -> DefMsg {
        DefMsg {
            name: name.into(),
            ..DefMsg::default()
        }
    }

    #[test]
    fn classes_follow_the_definition_in_order() {
        let mut d = def("com");
        d.commander = true;
        d.builder = true;
        d.speed = 30.0;
        d.weapons = 2;
        assert_eq!(Class::of(&d), Class::Commander);
        let mut f = def("lab");
        f.factory = true;
        f.builder = true;
        assert_eq!(Class::of(&f), Class::Factory);
        let mut c = def("ck");
        c.builder = true;
        c.speed = 36.0;
        assert_eq!(Class::of(&c), Class::Constructor);
        let mut a = def("bot");
        a.speed = 50.0;
        a.weapons = 1;
        assert_eq!(Class::of(&a), Class::Combat);
        let mut t = def("tower");
        t.weapons = 1;
        assert_eq!(Class::of(&t), Class::Defence);
        let mut s = def("solar");
        s.energy_make = 20.0;
        assert_eq!(Class::of(&s), Class::EnergyMaker);
        let mut w = def("wind");
        w.wind = 25.0;
        assert_eq!(Class::of(&w), Class::EnergyMaker);
        let mut x = def("mex");
        x.extractor = true;
        x.energy_make = 1.0;
        assert_eq!(Class::of(&x), Class::Extractor);
        assert_eq!(Class::of(&def("wall")), Class::Other);
    }

    #[test]
    fn distances_and_points_toward_are_integer_exact() {
        assert_eq!(dist_milli((0, 0), (3, 4)), 5000);
        assert_eq!(dist_milli((10, 10), (10, 10)), 0);
        assert_eq!(dist_milli((0, 0), (1, 1)), 1414);
        assert_eq!(
            toward((0, 0), (300, 400), 250_000, (1000, 1000)),
            (150, 200)
        );
        assert_eq!(toward((5, 5), (5, 5), 9_000, (100, 100)), (5, 5));
        // Clamped into the map.
        assert_eq!(toward((90, 90), (100, 100), 100_000, (100, 100)), (99, 99));
        assert_eq!(isqrt(15), 3);
        assert_eq!(isqrt(16), 4);
        // within_milli answers as dist_milli does, without the square root.
        for (a, b) in [
            ((0, 0), (3, 4)),
            ((0, 0), (1, 1)),
            ((10, 7), (13, 2)),
            ((5, 5), (5, 5)),
            ((0, 0), (300, 401)),
        ] {
            let d = dist_milli(a, b);
            for r in [d - 1, d, d + 1, d - 1000, d + 1000, 0] {
                assert_eq!(within_milli(a, b, r), d <= r, "{a:?} {b:?} {r}");
            }
        }
    }

    #[test]
    fn wind_yield_is_capped_by_the_map_mean() {
        let mut w = World::new(60, 60);
        w.wind = (0.0, 10.0);
        let mut d = def("wind");
        d.wind = 25.0;
        let mut s = def("solar");
        s.energy_make = 20.0;
        w.add_defs(&[d, s]);
        assert_eq!(w.energy_yield(0), 5.0);
        assert_eq!(w.energy_yield(1), 20.0);
    }
}
