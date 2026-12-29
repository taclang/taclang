// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host side of the binding `bar.tacl`: the host table (which ids the compiled texts call each query, field,
//! command and fact by) and `Ctx`, the `taclang::compile::Host` that answers them from the `World`.
//!
//! Values: our units are `Ent(OWN, unit id)`, unit types `Ent(TYPE, type id)` (the order the definitions came in),
//! enemy units `Ent(ENEMY, unit id)`, points `Ent(POINT, x * 65536 + z)` in whole elmos (a metal spot and a start
//! position are points too), a class `Ent(ENUM_KIND, i)` (its index among the binding's enum values), a tier
//! `Ent(TIER_KIND, 0 | 1 | 2)`, a kind named in a text its unit type where it is a unit whose definition came, else
//! `Ent(KIND, its index in the kinds table)`. A number is in thousandths of its unit (elmos, metal, energy, per second,
//! percent); a time is in thousandths of a step (one step is one game second).

use std::collections::BTreeMap;
use std::sync::Arc;

use taclang::binding::enum_code;
use taclang::binding::Dim;
use taclang::compile::{Host, HostTable, TaskRead, Val, ENUM_KIND, MILLI, TIER_KIND};

use crate::kinds::Kinds;
use crate::terrain::{
    domain_of, lattice_points, submerged_of, Aim, BuildRule, PlaceRule, Shot, SiteRule, Snap, SHIP,
};
use crate::world::{
    dist_milli, toward, within_milli, Class, Cluster, Mobility, World, INCOME_SAMPLES_MAX,
};

pub const OWN: u16 = 0;
pub const TYPE: u16 = 1;
pub const ENEMY: u16 = 2;
pub const POINT: u16 = 3;
/// A kind named in a text that is no unit type the host knows: `Ent(KIND, its index in the kinds table)` (kinds.rs).
pub const KIND: u16 = 5;
/// A feature the player sees (a wreck, a heap): `Ent(FEATURE, the engine's feature id)`.
pub const FEATURE: u16 = 6;
/// A metal cluster: `Ent(CLUSTER, its index in World::clusters)`.
pub const CLUSTER: u16 = 7;
/// A squad of the texts: `Ent(SQUAD, its number)` (squads.rs).
pub const SQUAD: u16 = 8;

/// The kinds in the order of `Val::Ent`'s first number (the players are `Ent(4, -1)` for us and `Ent(4, -2)` for the
/// opponents; the host reads no player argument: every query is about our team).
pub const KINDS: &[&str] = &[
    "own_unit",
    "unit_type",
    "enemy",
    "point",
    "player",
    "kind",
    "feature",
    "cluster",
    "squad",
    "projectile",
    "request",
    "task",
];

/// The kind of a player value (`Ent(4, -1)` is us, `Ent(4, -2)` the opponents).
const PLAYER: u16 = 4;

/// An instance's request to an ancestor loop (board.rs): `Ent(REQUEST, its number)`.
pub const REQUEST: u16 = 10;

/// A task: an instance of a task loop (tasks.rs): `Ent(TASK, its instance id)`.
pub const TASK: u16 = 11;

/// An enemy projectile the player sees, in the last message's list: `Ent(PROJECTILE, the engine's id)`.
pub const PROJECTILE: u16 = 9;

/// The vocabulary's numbers and names: a constant for each entry, and the table the language looks names up in.
macro_rules! ids {
    ($table:ident; $($(#[$doc:meta])* $id:ident = $n:literal $name:literal;)*) => {
        $($(#[$doc])* pub const $id: u16 = $n;)*
        const $table: &[(&str, u16)] = &[$(($name, $id)),*];
    };
}

/// As `ids!`, for the fields: each names the kind it belongs to.
macro_rules! field_ids {
    ($table:ident; $($(#[$doc:meta])* $id:ident = $n:literal $kind:literal $name:literal;)*) => {
        $($(#[$doc])* pub const $id: u16 = $n;)*
        const $table: &[(&str, &str, u16)] = &[$(($kind, $name, $id)),*];
    };
}

ids! { QUERIES;
    // Queries.
    Q_OWN = 0 "own";
    Q_TYPE_OF = 1 "type_of";
    Q_CLASS_OF = 2 "class_of";
    Q_OPTIONS = 3 "options";
    Q_ORDERED = 4 "ordered";
    Q_ENERGY_YIELD = 5 "energy_yield";
    Q_POS = 6 "pos";
    Q_DIST = 7 "dist";
    Q_TOWARD = 8 "toward";
    Q_MY_START = 9 "my_start";
    Q_START_POINTS = 10 "start_points";
    Q_METAL_SPOTS = 11 "metal_spots";
    Q_SPOT_FREE = 12 "spot_free";
    Q_SPOT_WORTH = 13 "spot_worth";
    Q_METAL_STOCK = 14 "metal_stock";
    Q_METAL_CAP = 15 "metal_cap";
    Q_METAL_INCOME = 16 "metal_income";
    Q_METAL_SPEND = 17 "metal_spend";
    Q_ENERGY_STOCK = 18 "energy_stock";
    Q_ENERGY_CAP = 19 "energy_cap";
    Q_ENERGY_INCOME = 20 "energy_income";
    Q_ENERGY_SPEND = 21 "energy_spend";
    Q_ENEMIES = 22 "enemies";
    Q_ENEMIES_NEAR = 23 "enemies_near";
    Q_ENEMY_POS = 24 "enemy_pos";
    Q_ENEMY_ARMED = 25 "enemy_armed";
    Q_QUEUE_LENGTH = 26 "queue_length";
    Q_HP_SHARE = 27 "hp_share";
    Q_TYPE_OPTIONS = 28 "type_options";
    Q_ENEMY_CLASS = 29 "enemy_class";
    Q_ENEMY_COST = 30 "enemy_cost";
    Q_COUNTER = 31 "counter";
    Q_COUNTER_VALUE = 32 "counter_value";
    Q_COUNTER_FOR = 33 "counter_for";
    // the micro layer's sensing and the situations' natives.
    Q_ENEMY_TYPE = 34 "enemy_type";
    Q_ENEMY_HP = 35 "enemy_hp";
    Q_ENGAGED = 36 "engaged";
    Q_FIGHTS = 37 "fights";
    Q_FIGHT_MEMBERS = 38 "fight_members";
    Q_KILL_TIME = 39 "kill_time";
    Q_CLOSING = 40 "closing_speed";
    Q_IN_RANGE = 41 "in_range";
    Q_REACHES = 42 "reaches";
    Q_AWAY_FROM = 43 "away_from";
    Q_RELOADED = 44 "reloaded";
    Q_ARMY_VALUE = 45 "fighters_value";
    Q_ENEMY_ARMY_VALUE = 46 "enemy_fighters_value";
    Q_FIGHT_VALUE = 47 "fight_value";
    Q_FIGHT_ENEMY_VALUE = 48 "fight_enemy_value";
    Q_OUTRANGED_SHARE = 49 "outranged_share";
    Q_FIGHT_OUTRANGED = 50 "fight_outranged_share";
    Q_NEAREST_ARMED = 51 "nearest_armed";
    Q_FIGHT_OF = 52 "fight_of";
    // the kinds by name.
    Q_TYPE_IS = 53 "type_is";
    Q_UNIT_IS = 54 "unit_is";
    Q_ENEMY_IS = 55 "enemy_is";
    Q_OWN_KIND = 56 "own_kind";
    Q_ENEMIES_OF = 57 "enemies_of";
    Q_KIND_TYPES = 58 "kind_types";
    Q_KIND_TYPE = 59 "kind_type";
    Q_OPTION_OF = 60 "option_of";
    Q_PARAM_KIND = 61 "param_kind";
    // the enemy's anti-air.
    Q_AA_COVER = 62 "aa_cover";
    Q_AA_ON_LINE = 63 "aa_on_line";
    // how long ago an enemy was last seen.
    Q_LAST_SEEN = 64 "last_seen_s";
    // the units made since the game began.
    Q_MADE = 65 "made";
    Q_MADE_DONE = 66 "made_done";
    // queues and current commands.
    Q_QUEUED_BUILDS = 67 "queued_builds";
    Q_QUEUE_END = 68 "queue_end";
    Q_QUEUED_AT = 69 "queued_at";
    Q_CURRENT_COMMAND = 70 "current_command";
    Q_COMMAND_AT = 71 "command_at";
    Q_COMMAND_UNIT = 72 "command_unit";
    Q_IN_BUILD_RANGE = 73 "in_build_range";
    // the micro features.
    Q_CENTRE = 74 "centre";
    Q_FORCE_NEAR = 75 "force_near";
    Q_ENEMY_FORCE_NEAR = 76 "enemy_force_near";
    Q_FIRE_NEAR = 77 "fire_near";
    Q_ENEMY_FIRE_NEAR = 78 "enemy_fire_near";
    Q_FIRE_ON = 79 "fire_on";
    Q_ENEMY_FIRE_ON = 80 "enemy_fire_on";
    Q_RELOAD_LEFT = 81 "reload_left_s";
    Q_FIRING_AT = 82 "firing_at";
    Q_TARGET_SET = 83 "target_set";
    Q_ENGAGED_BUILDERS = 84 "engaged_builders";
    Q_ASIDE = 85 "aside";
    Q_SIDE_FROM = 86 "side_from";
    Q_LAST_STEP_S = 87 "last_step_s";
    Q_LAST_STEP = 88 "last_step";
    Q_DGUN_READY = 89 "dgun_ready";
    Q_FIRE_STATE_OF = 90 "fire_state_of";
    // features, the enemy's centre, a factory's production, the unit states.
    Q_FEATURES_NEAR = 91 "features_near";
    Q_FEATURE_POS = 92 "feature_pos";
    Q_FEATURE_METAL = 93 "feature_metal";
    Q_FEATURE_ENERGY = 94 "feature_energy";
    Q_FEATURE_TYPE = 95 "feature_type";
    Q_FEATURE_METAL_NEAR = 96 "feature_metal_near";
    Q_ENEMY_CENTRE = 97 "enemy_centre";
    Q_ENEMY_SPREAD = 98 "enemy_spread";
    Q_QUEUE_OF = 99 "queue_of";
    Q_QUEUED = 100 "queued";
    Q_HOLDS_POSITION = 101 "holds_position";
    Q_ROAMS = 102 "roams";
    Q_IS_ON = 103 "is_on";
    Q_REPEATS = 104 "repeats";
    Q_HIGH_PRIORITY = 105 "high_priority";
    // the enemy identified per kind until seen destroyed, the metal clusters, strength, threat and influence.
    Q_ENEMY_VALUE_SEEN = 106 "enemy_value_seen";
    Q_ENEMY_COUNT_SEEN = 107 "enemy_count_seen";
    Q_CLUSTERS = 108 "clusters";
    Q_CLUSTER_OF = 109 "cluster_of";
    Q_CLUSTER_SPOTS = 110 "cluster_spots";
    Q_CLUSTER_CENTRE = 111 "cluster_centre";
    Q_CLUSTER_NEIGHBOURS = 112 "cluster_neighbours";
    Q_POWER_OF = 113 "power_of";
    Q_POWER = 114 "power";
    Q_ENEMY_POWER = 115 "enemy_power";
    Q_THREAT_AT = 116 "threat_at";
    Q_AIR_THREAT_AT = 117 "air_threat_at";
    Q_THREAT_ON_LINE = 118 "threat_on_line";
    Q_POWER_NEAR = 119 "power_near";
    Q_ENEMY_POWER_NEAR = 120 "enemy_power_near";
    Q_INFLUENCE_AT = 121 "influence_at";
    // squads.
    Q_SQUADS = 122 "squads";
    Q_SQUADS_WITH = 123 "squads_with";
    Q_SQUAD_UNITS = 124 "squad_units";
    Q_SQUAD_OF = 125 "squad_of";
    Q_SQUAD_MISSION_OF = 126 "squad_mission_of";
    Q_SQUAD_MISSION_S = 127 "squad_mission_s";
    Q_SQUAD_POWER = 128 "squad_power";
    Q_SQUAD_CENTRE = 129 "squad_centre";
    // an enemy's speed and heading, the hits on ours, the second cluster set, a command's type, the pull, the pause, auto
    // repair.
    Q_ENEMY_SPEED = 130 "enemy_speed";
    Q_ENEMY_HEADING = 131 "enemy_heading";
    Q_ENEMY_AHEAD = 132 "enemy_ahead";
    Q_HIT_S = 133 "hit_s";
    Q_HIT_DAMAGE = 134 "hit_damage";
    Q_CLUSTERS2 = 135 "clusters2";
    Q_CLUSTER2_OF = 136 "cluster2_of";
    Q_COMMAND_TYPE = 137 "command_type";
    Q_METAL_PULL = 138 "metal_pull";
    Q_ENERGY_PULL = 139 "energy_pull";
    Q_PAUSED = 140 "paused";
    Q_AUTO_REPAIR_LEVEL = 141 "auto_repair_level";
    // the mean income over the last N full states.
    Q_METAL_INCOME_MEAN = 142 "metal_income_mean";
    Q_ENERGY_INCOME_MEAN = 143 "energy_income_mean";
    // the micro layer's holds.
    Q_MICRO_HELD = 144 "micro_held";
    Q_MICRO_POINT = 145 "micro_point";
    Q_MICRO_HELD_S = 146 "micro_held_s";
    Q_MICRO_REPAIRER = 147 "micro_repairer";
    Q_MICRO_REPAIR_ORDERED = 148 "micro_repair_ordered";
    Q_MICRO_PATIENTS = 149 "micro_patients";
    Q_REPAIRS_UNIT = 150 "repairs_unit";
    Q_MICRO_STAMP_S = 151 "micro_stamp_s";
    Q_HIT_DAMAGE_IN = 152 "hit_damage_in";
    Q_ENEMY_MEAN = 153 "enemy_mean";
    Q_MICRO_UNITS = 154 "micro_units";
    Q_REPAIRERS = 155 "repairers";
    // the enemy projectiles in sight, for the dodge.
    Q_PROJECTILES_NEAR = 156 "projectiles_near";
    Q_PROJECTILE_SPEED = 157 "projectile_speed";
    Q_PROJECTILE_TRACKS = 158 "projectile_tracks";
    Q_PROJECTILE_BEAM = 159 "projectile_beam";
    Q_PROJECTILE_AOE = 160 "projectile_aoe";
    Q_PASS_S = 161 "pass_s";
    Q_PASS_MISS = 162 "pass_miss";
    Q_DODGE_TO = 163 "dodge_to";
    Q_PASSES_WITHIN = 164 "passes_within";
    Q_IN_VIEW = 165 "in_view";
    Q_HEALTH_OF = 166 "health_of";
    Q_MAX_HEALTH_OF = 167 "max_health_of";
    // the units' notes and the arc's geometry.
    Q_NOTED = 168 "noted";
    Q_NOTED_S = 169 "noted_s";
    Q_MEDIAN_OF = 170 "median_of";
    Q_ACROSS = 171 "across";
    Q_ARC_POINT = 172 "arc_point";
    Q_ENEMY_MID = 173 "enemy_mid";
    // a threat-costed path's point.
    Q_THREAT_PATH_STEP = 174 "threat_path_step";
    // An enemy's last hit on one of ours (the micro layer's bait and dive).
    Q_ENEMY_HIT_S = 175 "enemy_hit_s";
    Q_TYPE_PARAM = 176 "type_param";
    // Focus fire's assignment (focus.rs).
    Q_FOCUS_PICK = 185 "focus_pick";
    Q_FOCUS_OPTIONS = 186 "focus_options";
    Q_FOCUS_MATES = 187 "focus_mates";
    Q_FOCUS_DAMAGE = 188 "focus_damage";
    // the posture of the model's group order holding a unit.
    Q_MODEL_POSTURE = 189 "model_posture";
    // the goal of the model's group order holding a unit.
    Q_MODEL_GOAL = 190 "model_goal";
    // Where an enemy shot came from, and the fire our units could not answer near a place.
    Q_SHOT_FROM = 191 "shot_from";
    Q_BLIND_FIRE_NEAR = 192 "blind_fire_near";
    Q_ENEMY_BUILT = 193 "enemy_built";
    Q_LOST_NEAR = 194 "lost_near";
    // The owner table and groups (owners.rs, squads.rs; owners.tacl).
    Q_OWNER_OF = 195 "owner_of";
    Q_OWNER_PRIORITY = 196 "owner_priority";
    Q_FREE = 197 "free";
    Q_FREE_FOR = 198 "free_for";
    Q_OWNED_S = 199 "owned_s";
    Q_GROUP_OF = 200 "group_of";
    Q_GROUP_ATTACHED = 201 "group_attached";
    Q_GROUP_PARENT = 202 "group_parent";
    Q_GROUP_PRIORITY = 203 "group_priority";
    Q_OWNED_BY = 204 "owned_by";
    // The front line (front.rs).
    Q_FL_SECURE = 205 "fl_secure";
    Q_FL_SECURE_WAY = 206 "fl_secure_way";
    Q_FL_LAST_SECURE = 207 "fl_last_secure";
    Q_FL_HAVEN = 208 "fl_haven";
    Q_FL_TOWER = 209 "fl_tower";
    Q_FL_WHY = 210 "fl_why";
    Q_FL_LOST_JOB = 211 "fl_lost_job";
    // The terrain (terrain.rs) and our units' fire.
    Q_GROUND_HEIGHT = 212 "ground_height";
    Q_REACHABLE = 213 "reachable";
    Q_REACHABLE_NEAR = 214 "reachable_near";
    Q_MOVE_AREA = 215 "move_area";
    Q_FIRE_SHARE = 216 "fire_share";
    Q_FIRE_CLEAR = 217 "fire_clear";
    Q_FIRE_PLACE = 218 "fire_place";
    Q_SHOTS = 219 "shots";
    Q_FIRED_S = 220 "fired_s";
    Q_DEALT_S = 221 "dealt_s";
    // the map's size.
    Q_MAP_SIZE = 222 "map_size";
    // the map's width and height as numbers.
    Q_MAP_WIDTH = 223 "map_width";
    Q_MAP_HEIGHT = 224 "map_height";
    // a type's movement domain.
    Q_MOVE_DOMAIN = 225 "move_domain";
    // the walk reads (terrain.rs).
    Q_WALK_DIST = 226 "walk_dist";
    Q_WALK_TOWARD = 227 "walk_toward";
    Q_WALK_ENTER = 228 "walk_enter";
    // The types our side can come to build, and the opposing team's start.
    Q_BUILDABLE_TYPES = 229 "buildable_types";
    Q_ENEMY_START = 230 "enemy_start";
    // the nearest lattice place where a building may stand by its water depths and the slope, and the cell of a place's
    // movement area nearest another place.
    Q_BUILD_PLACE = 231 "build_place";
    Q_AREA_POINT = 232 "area_point";
    // the dead zone (deadzone.rs).
    Q_DZ_HOT = 233 "dz_hot";
    Q_DZ_WAY_CLEAR = 234 "dz_way_clear";
    Q_DZ_LAST_CLEAR = 235 "dz_last_clear";
    Q_DZ_EDGE = 236 "dz_edge";
    Q_DZ_DETOUR = 237 "dz_detour";
    Q_DZ_WHY = 238 "dz_why";
    // The value trade (World::take_trade).
    Q_DEALT_NEAR = 239 "dealt_near";
    Q_TAKEN_NEAR = 240 "taken_near";
    // the host's building place and the seen age (seen.rs).
    Q_FACTORY_SLOT = 241 "factory_slot";
    Q_SEEN_AGE_S = 242 "seen_age_s";
    // The reads of the grants (handover.tacl).
    Q_HELD_BY_CHILD = 243 "held_by_child";
    Q_GRANTED = 244 "granted";
    Q_HELD_HERE = 245 "held_here";
    // the handovers' reads (handover.tacl): the requests, the proposals, the plans, the place situation.
    Q_REQUESTS = 246 "requests";
    Q_REQUEST_NEED = 247 "request_need";
    Q_REQUEST_PLACE = 248 "request_place";
    Q_REQUEST_FITS = 249 "request_fits";
    Q_REQUEST_OPTION = 250 "request_option";
    Q_REQUEST_ASKS = 251 "request_asks";
    Q_REQUEST_AGE_S = 252 "request_age_s";
    Q_REQUEST_UNITS = 253 "request_units";
    Q_REQUEST_ENEMY = 254 "request_enemy";
    Q_REQUEST_POINT = 255 "request_point";
    Q_REQUEST_SQUAD = 256 "request_squad";
    Q_MY_REQUEST = 257 "my_request";
    Q_REQUEST_VERDICT = 258 "request_verdict";
    Q_REQUEST_CHOICE = 259 "request_choice";
    Q_PROPOSED = 260 "proposed";
    Q_PROPOSAL_FIRST = 261 "proposal_first";
    Q_PLAN_IS = 262 "plan_is";
    Q_PLACE_OWN_VALUE = 263 "place_own_value";
    Q_PLACE_ENEMY_VALUE = 264 "place_enemy_value";
    // An enemy listed in the newest full state as a contact our sonar covers.
    Q_IN_SONAR = 265 "in_sonar";
    // a type's weapon reach against a type, by the target's layer.
    Q_REACH_VS = 269 "reach_vs";
    // the distance to the nearest dry cell, and a type's area lattice.
    Q_SHORE_DIST = 266 "shore_dist";
    Q_AREA_CELLS = 267 "area_cells";
    // the sonar age of a place (seen.rs).
    Q_SONAR_AGE_S = 268 "sonar_age_s";
    // a unit's summed experience from the bridge's fire records (World::fire_log).
    Q_XP_OF = 270 "xp_of";
    // the task queries (tasks.tacl; tasks.rs).
    Q_MY_TASK = 271 "my_task";
    Q_TASK_OF_UNIT = 272 "task_of_unit";
    Q_TASK_UNITS = 273 "task_units";
    Q_TASK_VALUE = 274 "task_value";
    Q_TASK_POWER = 275 "task_power";
    Q_TASK_CENTRE = 276 "task_centre";
    Q_TASK_GATHERED = 277 "task_gathered";
    Q_TASK_SPREAD = 278 "task_spread";
    Q_TASK_LOST = 279 "task_lost";
    Q_TASK_PEAK = 280 "task_peak";
    Q_TASK_AGE_S = 281 "task_age_s";
    Q_TASK_LENT = 282 "task_lent";
    Q_ORDERED_TO = 283 "ordered_to";
    // the seconds since a task's gathering ended, and when and how a unit joined its task.
    Q_TASK_GATHERED_S = 284 "task_gathered_s";
    Q_TASK_JOINED_S = 285 "task_joined_s";
    Q_TASK_JOINED_BY = 286 "task_joined_by";
    // a rescue's unit, and the place of a member's task key at its join.
    Q_RESCUED = 287 "rescued";
    Q_JOINED_AT = 288 "joined_at";
    // A unit's cloak wish and state, a launcher's missiles, the game's notice of an enemy nuclear launch (the player
    // argument of `nuke_launch_s`: we are `Ent(4, -1)`).
    Q_WANTS_CLOAK = 289 "wants_cloak";
    Q_CLOAKED = 290 "cloaked";
    Q_STOCK_READY = 291 "stock_ready";
    Q_STOCK_WANTED = 292 "stock_wanted";
    Q_NUKE_LAUNCH_S = 293 "nuke_launch_s";
    // metal destroyed by the unit's own domain (1 land, 2 water, 3 air), ours and seen enemies'.
    Q_LOST_IN = 294 "lost_in";
    Q_KILLED_IN = 295 "killed_in";
    // the units a micro hold took out of a task that died soon after.
    Q_TASK_LOST_LEFT = 296 "task_lost_left";
    // the next place on a way clear of the walls.
    Q_WALK_CLEAR = 297 "walk_clear";
    // a type's distance from a point to the nearest ground it cannot stand on.
    Q_WALL_DIST = 298 "wall_dist";
    // whether a cannon's shell passes over the ground, and the place to stand from where it does.
    Q_ARC_CLEAR = 299 "arc_clear";
    Q_ARC_SITE = 300 "arc_site";
    // what an aircraft does when idle.
    Q_IDLE_MODE_LEVEL = 301 "idle_mode_level";
    // Transports (PROTOCOL.md, "Transports").
    Q_CARGO = 302 "cargo";
    Q_CARRIER = 303 "carrier";
    Q_CARGO_ROOM = 304 "cargo_room";
    Q_CAN_CARRY = 305 "can_carry";
    // what befalls a unit, radar and jammer coverage, two settings.
    Q_STUN_SHARE = 306 "stun_share";
    Q_STUNNED = 307 "stunned";
    Q_CAPTURE_SHARE = 308 "capture_share";
    Q_SELFD_LEFT_S = 309 "selfd_left_s";
    Q_SHIELD_POWER = 310 "shield_power";
    Q_ENEMY_STUN_SHARE = 311 "enemy_stun_share";
    Q_ENEMY_STUNNED = 312 "enemy_stunned";
    Q_ENEMY_CAPTURE_SHARE = 313 "enemy_capture_share";
    Q_ENEMY_SHIELD_POWER = 314 "enemy_shield_power";
    Q_RADAR_COVERED = 315 "radar_covered";
    Q_JAM_COVERED = 316 "jam_covered";
    Q_ENEMY_RADAR_COVERED = 317 "enemy_radar_covered";
    Q_ENEMY_JAM_COVERED = 318 "enemy_jam_covered";
    Q_TRAJECTORY_LEVEL = 319 "trajectory_level";
    Q_CONVERSION_LEVEL = 320 "conversion_level";
    // an enemy aboard a transport of ours.
    Q_PREY = 321 "prey";
    Q_ENEMY_CARRIER = 322 "enemy_carrier";
    Q_GRABBED_S = 323 "grabbed_s";
    /// Our units of a class near a point, from the grid.
    Q_OWN_WITHIN = 324 "own_within";
    /// The next place of a shadowing unit (shadow.rs).
    Q_SHADOW_STEP = 325 "shadow_step";
    /// The point in front of a factory of ours, along its facing.
    Q_EXIT_POINT = 326 "exit_point";
    /// The map's extractor radius, and how far beside a spot's middle an extractor still takes its metal.
    Q_EXTRACTOR_RADIUS = 327 "extractor_radius";
    Q_SPOT_EDGE = 328 "spot_edge";
    /// Where only a plane brings a constructor, and the number of the metal spots where that holds (`planes`).
    Q_NEEDS_PLANE = 329 "needs_plane";
    Q_PLANE_SPOTS = 330 "plane_spots";
}

/// The host's own dependency bit beside the language's (`DEP_ALL`): the value stands on a way map that `walk_clear`
/// wanted and did not make on a thread beside others. Kept with a cached value and noted again at every hit, so that
/// each form that reads it is seen to have wanted the map (`terrain::wants`).
const DEP_WAY: u8 = 8;

thread_local! {
    /// The loop (its index) and the instance of a loop per element whose form this thread evaluates (none outside the
    /// decide phase): the reads of the grants answer for it.
    pub static EVAL_AT: std::cell::Cell<Option<(usize, Option<u32>)>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with the form's loop and instance set for the grants' reads.
pub fn eval_at<R>(at: (usize, Option<u32>), f: impl FnOnce() -> R) -> R {
    let outer = EVAL_AT.with(|c| c.replace(Some(at)));
    let r = f();
    EVAL_AT.with(|c| c.set(outer));
    r
}

thread_local! {
    /// The priority of the decide phase's form this thread evaluates (none elsewhere): its owner reads do not see this
    /// think's allocation takes for tasks of a strictly lower priority (`Tasks::unseen`).
    static READER: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` as a decide form of priority `prio` (none: no reader) for the owner reads.
pub fn reading_as<R>(prio: Option<u8>, f: impl FnOnce() -> R) -> R {
    let outer = READER.with(|c| c.replace(prio));
    let r = f();
    READER.with(|c| c.set(outer));
    r
}

fn reader() -> Option<u8> {
    READER.with(std::cell::Cell::get)
}

/// The live owner entry the owner reads (`owner_of`, `owner_priority`, `free`, `free_for`, `owned_by`, `owned_s`)
/// answer with: the table's; for a unit this think's allocation took for a task of a strictly lower priority than the
/// reading form's, the entry before the take (none: it was free).
fn read_claim(w: &World, unit: i64) -> Option<&crate::owners::Owner> {
    let o = &w.owners;
    match w.tasks.unseen(unit, reader()) {
        Some(f) => f.prev.as_ref().filter(|p| p.live(o.now, o.think)),
        None => o.claim_of(unit, o.now, o.think),
    }
}

/// `owner_priority` as the reading form sees the claim (`read_claim`).
fn read_owner_priority(w: &World, unit: i64) -> Option<u8> {
    owner_priority_from(w, unit, read_claim(w, unit).map(|c| c.priority))
}

/// The owner table's file of the binding (owners.tacl), loaded with `host.owners` 1.
pub const OWNERS_BINDING: &str = include_str!("owners.tacl");

/// The loops per element's and handovers' file of the binding (handover.tacl), loaded with `host.handover` 1.
pub const HANDOVER_BINDING: &str = include_str!("handover.tacl");

/// The tasks' file of the binding (tasks.tacl), loaded after handover.tacl with `host.tasks` 1.
pub const TASKS_BINDING: &str = include_str!("tasks.tacl");

/// The priority of the group a unit is a member of: its squad's mission's (`host.group_prio_<mission>`).
pub fn group_priority(w: &World, squad: i64) -> Option<u8> {
    // a task squad's: its squad tactic's `priority` (its members' owner priority)
    let Some(s) = w.squads.get(squad) else {
        let js = w.tasks.squads.get(&squad)?;
        return w.tasks.loops.get(&js.li).and_then(|l| l.priority);
    };
    match s.mission {
        Val::Ent(ENUM_KIND, i) => w.owners.group_prio.get(&i).copied(),
        _ => None,
    }
}

/// The highest priority (lowest number) among a unit's owners: its claim, its squad's mission, a model order or a micro
/// hold (0); `None`: free.
pub fn owner_priority(w: &World, unit: i64) -> Option<u8> {
    let o = &w.owners;
    owner_priority_from(
        w,
        unit,
        o.claim_of(unit, o.now, o.think).map(|c| c.priority),
    )
}

/// `owner_priority` with the claim's priority given (the table's, or as a reading form sees it).
fn owner_priority_from(w: &World, unit: i64, claim: Option<u8>) -> Option<u8> {
    let mut p: Option<u8> = claim;
    let mut take = |q: Option<u8>| {
        if let Some(q) = q {
            p = Some(p.map_or(q, |x| x.min(q)));
        }
    };
    take(w.squads.of_unit(unit).and_then(|s| group_priority(w, s)));
    if w.model_posture.get(&unit).copied().unwrap_or(0) > 0 || w.micro_holds.contains_key(&unit) {
        take(Some(0));
    }
    p
}

/// The second cluster set's clusters are `Ent(CLUSTER, CLUSTER2_BASE + its index in World::clusters2)`, so the cluster
/// queries read both sets.
pub const CLUSTER2_BASE: i64 = 10_000;

field_ids! { FIELDS;
    // Fields.
    F_IDLE = 0 "own_unit" "idle";
    F_DONE = 1 "own_unit" "done";
    F_COST = 4 "unit_type" "cost";
    F_ENERGY_COST = 5 "unit_type" "energy_cost";
    F_TYPE_HP = 6 "unit_type" "hp";
    F_SPEED = 7 "unit_type" "speed";
    F_RANGE = 8 "unit_type" "range";
    F_GROUND = 9 "unit_type" "ground";
    F_AIR = 10 "unit_type" "air";
    F_WATER = 11 "unit_type" "water";
    F_GEO = 12 "unit_type" "geo";
    F_DPS = 13 "unit_type" "dps";
    F_GROUND_RANGE = 14 "unit_type" "ground_range";
    F_AIR_RANGE = 15 "unit_type" "air_range";
    F_BUILD_TIME = 16 "unit_type" "build_time";
    F_BUILD_POWER = 17 "unit_type" "build_power";
    F_BUILD_RANGE = 18 "unit_type" "build_range";
    F_RELOAD_TIME = 19 "unit_type" "reload_time";
    F_RADIUS = 20 "unit_type" "radius";
    /// The half-turn time from the kinds table (kinds.rs `half_turn`).
    F_HALF_TURN = 21 "unit_type" "half_turn";
    // the range and damage of the weapons that hit only targets in the water.
    F_WATER_RANGE = 22 "unit_type" "water_range";
    F_WATER_DPS = 23 "unit_type" "water_dps";
    // the water depths a type may stand in (none where the bridge sent no limit).
    F_MIN_WATER_DEPTH = 24 "unit_type" "min_water_depth";
    F_MAX_WATER_DEPTH = 25 "unit_type" "max_water_depth";
    // a type's sonar range (its definition's sonar distance, else the built-in water table).
    F_SONAR_RANGE = 26 "unit_type" "sonar_range";
    // the shot speed of a type's first ground weapon (none where not sent).
    F_SHOT_SPEED = 27 "unit_type" "shot_speed";
    // How far a type sees and its model's height.
    F_SIGHT = 28 "unit_type" "sight";
    F_HEIGHT = 29 "unit_type" "height";
    // Facts of a type from the game's files (0 or false where not sent).
    F_AIR_DPS = 30 "unit_type" "air_dps";
    F_RADAR_RANGE = 31 "unit_type" "radar_range";
    F_JAMMER_RANGE = 32 "unit_type" "jammer_range";
    F_STEALTH = 33 "unit_type" "stealth";
    F_ENERGY_PER_SHOT = 34 "unit_type" "energy_per_shot";
    F_CONVERTER_CAPACITY = 35 "unit_type" "converter_capacity";
    // a type's anti-nuke coverage and its nuclear missile's radius (its definition's, else the built-in table
    // data/nukes.toml; 0: none).
    F_INTERCEPT_RANGE = 36 "unit_type" "intercept_range";
    F_NUKE_RADIUS = 37 "unit_type" "nuke_radius";
}

ids! { ACTIONS;
    // Commands.
    A_BUILD = 0 "build";
    A_MOVE_TO = 1 "move_to";
    A_FIGHT_TO = 2 "fight_to";
    A_ATTACK = 3 "attack";
    A_ASSIST = 4 "assist";
    A_STOP = 5 "stop";
    A_STEP_TO = 6 "step_to";
    A_TARGET = 7 "target";
    A_ATTACK_AT = 8 "attack_at";
    A_PATROL_TO = 9 "patrol_to";
    A_STEP_GROUP = 10 "step_group";
    A_MANUAL_FIRE = 11 "manual_fire";
    A_FIRE_STATE = 12 "fire_state";
    A_RECLAIM = 13 "reclaim";
    A_RESURRECT = 14 "resurrect";
    A_REPAIR = 15 "repair";
    A_MOVE_STATE = 16 "move_state";
    A_ON_OFF = 17 "on_off";
    A_REPEAT = 18 "repeat";
    A_BUILD_PRIORITY = 19 "build_priority";
    // the squad commands (squads.rs), taken in at the end of the think.
    A_SQUAD_FORM = 20 "squad_form";
    A_SQUAD_JOIN = 21 "squad_join";
    A_SQUAD_RELEASE = 22 "squad_release";
    A_SQUAD_MERGE = 23 "squad_merge";
    A_SQUAD_MISSION = 24 "squad_mission";
    A_SQUAD_END = 25 "squad_end";
    // the engine's WAIT (the protocol's `wait`; `wait` is a word of the language's plan acts, so the binding names the
    // command `pause`) and an aircraft's auto-repair level.
    A_PAUSE = 26 "pause";
    A_AUTO_REPAIR = 27 "auto_repair";
    // the micro layer's holds and a unit's own clocks: overlays kept by the host.
    A_MICRO_HOLD = 28 "micro_hold";
    A_MICRO_RELEASE = 29 "micro_release";
    A_MICRO_REPAIR = 30 "micro_repair";
    A_MICRO_DROP = 31 "micro_drop";
    A_MICRO_STAMP = 32 "micro_stamp";
    A_MICRO_STEP = 33 "micro_step";
    // a unit's note (a point under an enum value), an overlay kept by the host and never sent to the bridge.
    A_MICRO_NOTE = 34 "micro_note";
    // a claim on single units (the owner table, owners.rs) and the groups' commands (squads.rs).
    A_CLAIM_UNIT = 35 "claim_unit";
    A_SQUAD_SPLIT = 36 "squad_split";
    A_SQUAD_ATTACH = 37 "squad_attach";
    A_SQUAD_DETACH = 38 "squad_detach";
    // a unit's trade posture for focus fire (focus.rs), an overlay kept by the host and never sent to the bridge.
    A_MICRO_TRADE = 39 "micro_trade";
    /// A loop's answer to a request addressed to it (handover.tacl): no order to the bridge.
    A_ANSWER_REQUEST = 40 "answer_request";
    /// The evaluating task lets a member go (tasks.tacl): no order to the bridge.
    A_TASK_RELEASE = 41 "task_release";
    /// The game's cloak wish (`WANT_CLOAK`), and the missiles a launcher is to hold.
    A_CLOAK = 42 "cloak";
    A_STOCKPILE = 43 "stockpile";
    /// What an aircraft does when idle: 0 flies, 1 lands (`IDLEMODE`).
    A_IDLE_MODE = 44 "idle_mode";
    /// Transports: a transport picks up one unit, or those in a circle; a unit goes to its transport; a transport sets its
    /// cargo down.
    A_LOAD = 45 "load";
    A_LOAD_AREA = 46 "load_area";
    A_BOARD = 47 "board";
    A_UNLOAD = 48 "unload";
    A_SELF_DESTRUCT = 49 "self_destruct";
    A_CAPTURE = 50 "capture";
    A_RESTORE = 51 "restore";
    A_CANCEL_TARGET = 52 "cancel_target";
    A_ATTACK_AREA = 53 "attack_area";
    A_TRAJECTORY = 54 "trajectory";
    A_STOP_PRODUCTION = 55 "stop_production";
    A_SET_CONVERSION = 56 "set_conversion";
    A_GRAB = 57 "grab";
}

/// Is the command a squad command (no order to the bridge)? Split, attach and detach too.
pub fn is_squad_action(a: u16) -> bool {
    (A_SQUAD_FORM..=A_SQUAD_END).contains(&a) || (A_SQUAD_SPLIT..=A_SQUAD_DETACH).contains(&a)
}

const EVENTS: &[(&str, &[&str], Option<&str>)] = &[
    ("finished", &["own_unit"], Some("point")),
    ("lost", &["own_unit"], Some("point")),
    ("refused", &["own_unit"], Some("point")),
    // an idle unit of ours far from its last move's goal (world.rs, bar.rch_miss_far_elmos).
    ("unreached", &["own_unit"], Some("point")),
    ("damaged", &["own_unit", "enemy"], Some("point")),
    // every hit on one of ours, in the full thinks too: the health lost, the attacker (none: not seen).
    ("hurt", &["own_unit", "health", "enemy"], Some("point")),
    // one of ours taken aboard a transport of ours, or set down (the unit, the transport).
    ("loaded", &["own_unit", "own_unit"], Some("point")),
    ("unloaded", &["own_unit", "own_unit"], Some("point")),
    // a resource's spend policy's trigger held for its duration (taclang::spend).
    ("unspent", &["resource"], None),
    // the instance events of the handovers (handover.tacl): delivered to one instance or loop only.
    ("escalated", &["request"], None),
    ("informed", &[], None),
    ("escalation_answered", &["request"], None),
    // a task's own events (tasks.tacl), delivered to the task instance alone.
    ("emptied", &[], None),
    ("member_lost", &["own_unit"], None),
];

/// A time of the binding's queries (seconds) as a value: thousandths of a step, at most 1,000,000 s (`never`).
pub const NEVER_S: f64 = 1_000_000.0;

/// The binding's precision: a time in whole steps (one step is one game second), anything else in thousandths.
pub fn precision(dim: &Dim, v: f64) -> i64 {
    if *dim == Dim::of("time") {
        v.round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

/// The host table for texts that declare `facts` (the facts are the texts' own: the host keeps any of them as marks).
/// Built once per process; its lists live as long as the process.
pub fn table(facts: &[String]) -> &'static HostTable {
    let facts: Vec<(&'static str, u16)> = facts
        .iter()
        .enumerate()
        .map(|(i, f)| (&*Box::leak(f.clone().into_boxed_str()), i as u16))
        .collect();
    Box::leak(Box::new(HostTable {
        queries: QUERIES,
        fields: FIELDS,
        facts: Box::leak(facts.into_boxed_slice()),
        actions: ACTIONS,
        kinds: KINDS,
        events: EVENTS,
        precision,
        literal: precision,
    }))
}

/// The seed of a player's draws: the run's seed and the team, mixed (SplitMix64).
pub fn draw_seed(seed: u64, team: i64) -> u64 {
    let mut z = seed ^ (team as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A point as a value, and back.
pub fn point(p: (i64, i64)) -> Val {
    Val::Ent(POINT, p.0.clamp(0, 65535) * 65536 + p.1.clamp(0, 65535))
}

pub fn xz(v: &Val) -> Option<(i64, i64)> {
    match v {
        Val::Ent(POINT, id) => Some((id / 65536, id % 65536)),
        _ => None,
    }
}

/// The marks of the texts' facts: (fact id, arguments) -> the think the mark runs out at.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    pub marks: BTreeMap<(u16, Vec<Val>), i64>,
    /// When the newest mark of each (fact, arguments) started and the think it runs (or ran) out at: a mark set again
    /// no later than the think its last one ran out at keeps its start (a mark `for 1 s` set every think is one mark),
    /// one set later starts anew; kept after the mark runs out. Read only by `since`.
    pub started: BTreeMap<(u16, Vec<Val>), (i64, i64)>,
    /// The marks' version: raised whenever a mark starts, is extended or runs out, so a versioned think cache
    /// re-evaluates only what read the marks (`Host::cache_versions`).
    pub version: u64,
}

impl Facts {
    /// Marks the fact for the arguments until the think `until`, at the think `now`.
    pub fn mark(&mut self, fact: u16, args: Vec<Val>, until: i64, now: i64) {
        let key = (fact, args);
        let s = match self.started.get(&key) {
            Some(&(start, end)) if end >= now => (start, end.max(until)),
            _ => (now, until),
        };
        let changed =
            self.started.get(&key) != Some(&s) || self.marks.get(&key).is_none_or(|&e| until > e);
        self.started.insert(key.clone(), s);
        let e = self.marks.entry(key).or_insert(until);
        *e = (*e).max(until);
        if changed {
            self.version += 1;
        }
    }

    /// The thinks since the newest mark of the fact for the arguments started; `None`: never marked.
    pub fn since(&self, fact: u16, args: &[Val], now: i64) -> Option<i64> {
        self.started
            .get(&(fact, args.to_vec()))
            .map(|s| (now - s.0).max(0))
    }

    pub fn holds(&self, fact: u16, args: &[Val], now: i64) -> bool {
        self.marks
            .get(&(fact, args.to_vec()))
            .is_some_and(|&until| until > now)
    }

    pub fn expire(&mut self, now: i64) {
        let n = self.marks.len();
        self.marks.retain(|_, until| *until > now);
        if self.marks.len() != n {
            self.version += 1;
        }
    }
}

/// The class values: each class's `Val`, by the binding's enum order.
#[derive(Debug, Clone)]
pub struct Enums {
    pub by_class: BTreeMap<Class, Val>,
    pub by_code: BTreeMap<i64, Class>,
    /// The `unit_task` values by job kind (`build` is `task_build`, ...; `none` is `task_none`).
    pub tasks: BTreeMap<&'static str, Val>,
    /// The `fire_mode` values by the engine's fire state: hold fire (0), return fire (1), fire at will (2); fire at all
    /// (3).
    pub fire: [Val; 4],
    /// Every enum value's name, by its code (`type_param` reads a parameter by it). A code is
    /// `taclang::binding::enum_code` of the name.
    pub names: BTreeMap<i64, String>,
}

/// The `fire_mode` values, by the engine's fire state (0, 1, 2; 3 is the engine's FIRESTATE_FIREATNEUTRAL, BAR's "fire
/// at all").
pub const FIRE_MODES: [&str; 4] = [
    "weapons_hold",
    "weapons_return",
    "weapons_free",
    "weapons_unrestricted",
];

/// The job kinds `unit_task` names, and `none`.
pub const TASKS: [&str; 10] = [
    "build", "repair", "guard", "reclaim", "move", "fight", "patrol", "attack", "other", "none",
];

impl Enums {
    pub fn new(enums: &[String]) -> Result<Enums, String> {
        // a value's code: from its name (`enum_code`), where the binding declares it
        let code = |name: &str| enums.iter().any(|e| e == name).then(|| enum_code(name));
        let mut by_class = BTreeMap::new();
        let mut by_code = BTreeMap::new();
        for c in Class::ALL {
            let i = code(c.name())
                .ok_or(format!("the binding declares no unit class `{}`", c.name()))?;
            by_class.insert(c, Val::Ent(ENUM_KIND, i));
            by_code.insert(i, c);
        }
        let mut tasks = BTreeMap::new();
        for t in TASKS {
            let name = format!("task_{t}");
            let i = code(&name).ok_or(format!("the binding declares no unit task `{name}`"))?;
            tasks.insert(t, Val::Ent(ENUM_KIND, i));
        }
        let mut fire = [Val::None, Val::None, Val::None, Val::None];
        for (k, name) in FIRE_MODES.iter().enumerate() {
            let i = code(name).ok_or(format!("the binding declares no fire mode `{name}`"))?;
            fire[k] = Val::Ent(ENUM_KIND, i);
        }
        Ok(Enums {
            by_class,
            by_code,
            tasks,
            fire,
            names: enums.iter().map(|e| (enum_code(e), e.clone())).collect(),
        })
    }

    /// A declared value's code (none: the binding declares no value of that name).
    pub fn code(&self, name: &str) -> Option<i64> {
        let c = enum_code(name);
        self.names.get(&c).is_some_and(|n| n == name).then_some(c)
    }

    /// The engine's fire state of a `fire_mode` value.
    pub fn fire_state(&self, v: &Val) -> Option<i64> {
        self.fire.iter().position(|f| f == v).map(|i| i as i64)
    }

    pub fn class(&self, v: &Val) -> Option<Class> {
        match v {
            Val::Ent(ENUM_KIND, i) => self.by_code.get(i).copied(),
            _ => None,
        }
    }
}

/// The host as the compiled texts see it for one think.
pub struct Ctx<'a> {
    pub w: &'a World,
    pub facts: &'a Facts,
    pub enums: &'a Enums,
}

fn num(v: f64) -> Val {
    Val::Num((v * MILLI as f64).round() as i64)
}

/// A type's shell for `arc_clear` and `arc_site`: none where nothing is tested (the hello brought no gravity, the
/// type's first ground weapon is no cannon, or its shot speed is unknown).
fn arc_shot(w: &World, t: usize) -> Option<Shot> {
    let map = w.gravity.filter(|g| *g > 0.0)?;
    let d = &w.types[t].def;
    let speed = d.shot_speed.filter(|v| *v > 0.0)?;
    if !d.ballistic {
        return None;
    }
    let gravity = if d.shot_gravity > 0.0 {
        d.shot_gravity
    } else {
        map
    };
    Some(Shot {
        v: speed / 30.0,
        g: gravity / 900.0,
        muzzle: d.height * w.bar_param("bar.arc_muzzle_share", 0.88),
        margin: w.bar_param("bar.arc_margin_elmos", 0.0),
    })
}

/// The keys `type_param(T, field)` tries after `bar.<field>_<definition>` and before `bar.<field>_default`:
/// `bar.<field>_<unit kind>` (`z_half_turn_s_vanguard`), then `bar.<field>_<kind>` for every other kind the type is of,
/// groups first, then roles, capabilities and derived kinds, each in name order (a parameter indexed by kind falls back
/// from a unit to its group, role or capability).
pub fn type_param_chain(
    field: &str,
    d: &crate::protocol::DefMsg,
    counters: &crate::counters::Counters,
) -> Vec<String> {
    use crate::kinds::Kind;
    let k = Kinds::builtin();
    let mut out = Vec::new();
    if let Some(&i) = k.unit_kind.get(&d.name) {
        out.push(format!("bar.{field}_{}", k.names[i]));
    }
    for sort in 0..4 {
        for (i, kind) in k.kinds.iter().enumerate() {
            let this = match kind {
                Kind::Group(_) => 0,
                Kind::Role(_) => 1,
                Kind::Cap(_) => 2,
                Kind::Derived(_) => 3,
                // a version's own kinds name no parameters
                Kind::Unit(_) | Kind::Union(_) => continue,
            };
            if this == sort && k.has(i, d, counters) {
                out.push(format!("bar.{field}_{}", k.names[i]));
            }
        }
    }
    out
}

fn set(mut items: Vec<Val>) -> Val {
    items.sort();
    items.dedup();
    Val::Set(Arc::new(items))
}

/// Our unit ids in a value: one unit of ours, or a set of them (anything else in the set left out).
pub fn own_ids(v: Option<&Val>) -> Vec<i64> {
    match v {
        Some(Val::Ent(OWN, id)) => vec![*id],
        Some(Val::Set(s)) => s
            .iter()
            .filter_map(|x| match x {
                Val::Ent(OWN, id) => Some(*id),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `seen` (0) reads what is in sight now; `remembered` (1) and `believed` (2) every enemy remembered.
/// The number at place `i`, in thousandths; else "`what` was expected".
fn milli_arg(args: &[Val], i: usize, what: &str) -> Result<i64, String> {
    args.get(i)
        .and_then(Val::num)
        .ok_or_else(|| format!("{what} was expected"))
}

/// The distance at place `i`, in elmos.
fn elmos_arg(args: &[Val], i: usize) -> Result<f64, String> {
    Ok(milli_arg(args, i, "a distance")? as f64 / MILLI as f64)
}

fn enum_arg(v: Option<&Val>) -> Result<i64, String> {
    match v {
        Some(Val::Ent(ENUM_KIND, i)) => Ok(*i),
        other => Err(format!("an enum value was expected, not {other:?}")),
    }
}

fn enemy_id(v: Option<&Val>) -> Result<i64, String> {
    match v {
        Some(Val::Ent(ENEMY, i)) => Ok(*i),
        other => Err(format!("an enemy unit was expected, not {other:?}")),
    }
}

/// Is one of the `n` arguments from place `from` none?
fn any_none(args: &[Val], from: usize, n: usize) -> bool {
    args.iter()
        .skip(from)
        .take(n)
        .any(|v| matches!(v, Val::None))
}

/// The set of one kind's entities.
fn ent_set(kind: u16, items: impl IntoIterator<Item = i64>) -> Val {
    set(items.into_iter().map(|i| Val::Ent(kind, i)).collect())
}

/// The point of a place in elmos, rounded.
fn place((x, z): (f64, f64)) -> Val {
    point((x.round() as i64, z.round() as i64))
}

/// The mean of the places; none without one.
fn mean_place(places: impl Iterator<Item = (i64, i64)>) -> Val {
    let (mut x, mut z, mut n) = (0.0, 0.0, 0.0);
    for p in places {
        x += p.0 as f64;
        z += p.1 as f64;
        n += 1.0;
    }
    if n > 0.0 {
        place((x / n, z / n))
    } else {
        Val::None
    }
}

/// The cluster with the spot nearest a point; the first of equals.
fn nearest_cluster(list: &[Cluster], p: (i64, i64)) -> Option<usize> {
    let spots = list
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.spots.iter().map(move |&s| (dist_milli(p, s), i)));
    spots.min_by_key(|x| x.0).map(|x| x.1)
}

fn seen_only(v: Option<&Val>) -> Result<bool, String> {
    match v {
        Some(Val::Ent(TIER_KIND, 0)) => Ok(true),
        Some(Val::Ent(TIER_KIND, _)) => Ok(false),
        other => Err(format!("a tier was expected, not {other:?}")),
    }
}

/// A type's movement domain (`move_domain`, and `reach_vs` by its layer): 6 flies, 0 does not move; else from its
/// movement class where the terrain names it, else from the definition's flags (a water type floats, all else lands).
/// With `bar.nu_sub_dom` above 0 a floating class that moves under water (`submerged_of`: the bridge's `submerged`,
/// else the built-in submarine classes where it sent none) reads 5, and without terrain (or a class the terrain does
/// not name) a type whose movement class is a built-in submarine class reads 5 too; at 0 or absent, no class reads 5.
pub fn move_domain_of(w: &World, ty: usize) -> f64 {
    let d = &w.types[ty].def;
    if d.air {
        return 6.0;
    }
    if d.speed <= 0.0 && d.move_class.is_empty() {
        return 0.0;
    }
    let sub_dom = w.bar_param("bar.nu_sub_dom", 0.0) > 0.0;
    let water = crate::water::Water::builtin();
    let in_table = water.sub_classes.contains(&d.move_class.to_lowercase());
    if w.terrain.known() {
        match w.terrain.class(&d.move_class) {
            Some(c) => {
                if sub_dom
                    && c.family.clamp(crate::terrain::TANK, SHIP) == SHIP
                    && submerged_of(&d.move_class, c, &water.sub_classes)
                {
                    5.0
                } else {
                    domain_of(c, w.bar_param("bar.amph_depth_elmos", 200.0))
                }
            }
            None => {
                if sub_dom && in_table {
                    5.0
                } else if d.water {
                    4.0
                } else {
                    1.0
                }
            }
        }
    } else if sub_dom && in_table {
        5.0
    } else if d.water {
        4.0
    } else {
        1.0
    }
}

impl Ctx<'_> {
    /// The enum value of a name (none: the texts declare no such value).
    fn enum_val(&self, name: &str) -> Val {
        self.enums
            .code(name)
            .map_or(Val::None, |i| Val::Ent(ENUM_KIND, i))
    }

    fn own(&self, v: Option<&Val>) -> Result<&crate::world::OwnUnit, String> {
        match v {
            Some(Val::Ent(OWN, id)) => self
                .w
                .units
                .get(id)
                .ok_or(format!("unit {id} is not ours (any more)")),
            other => Err(format!("one of our units was expected, not {other:?}")),
        }
    }

    /// A feature the player sees.
    fn feature(&self, v: Option<&Val>) -> Result<&crate::world::Feature, String> {
        match v {
            Some(Val::Ent(FEATURE, id)) => self
                .w
                .features
                .get(id)
                .ok_or(format!("feature {id} is not seen (any more)")),
            other => Err(format!("a feature was expected, not {other:?}")),
        }
    }

    /// An enemy projectile of the last message.
    fn projectile(&self, v: Option<&Val>) -> Result<&crate::protocol::ProjMsg, String> {
        match v {
            Some(Val::Ent(PROJECTILE, id)) => self
                .w
                .projectiles
                .get(id)
                .ok_or(format!("projectile {id} is not seen (any more)")),
            other => Err(format!("a projectile was expected, not {other:?}")),
        }
    }

    /// A squad of the texts that stands. In the squad store or a squad tactic's.
    fn squad(&self, v: Option<&Val>) -> Result<std::borrow::Cow<'_, crate::squads::Squad>, String> {
        match v {
            Some(Val::Ent(SQUAD, id)) => self
                .w
                .squad_record(*id)
                .ok_or(format!("squad {id} is no squad (any more)")),
            other => Err(format!("a squad was expected, not {other:?}")),
        }
    }

    /// A task value's instance id (`none` for a text's none).
    fn task_id(&self, v: Option<&Val>) -> Result<Option<u32>, String> {
        match v {
            Some(Val::Ent(TASK, id)) => Ok(Some(*id as u32)),
            Some(Val::None) | None => Ok(None),
            other => Err(format!("a task was expected, not {other:?}")),
        }
    }

    /// A task's members that are ours (with `finished`, only the finished ones), ascending.
    fn task_members(&self, id: u32, finished: bool) -> Vec<i64> {
        self.w
            .tasks
            .members_of(&self.w.owners, id)
            .into_iter()
            .filter(|u| self.w.units.get(u).is_some_and(|x| !finished || x.done))
            .collect()
    }

    /// The metal cost of some of our units.
    fn task_metal(&self, ids: &[i64]) -> f64 {
        ids.iter()
            .filter_map(|i| self.w.units.get(i))
            .map(|u| self.w.types[u.ty].def.metal)
            .sum()
    }

    fn class_arg(&self, v: Option<&Val>) -> Result<Class, String> {
        v.and_then(|v| self.enums.class(v))
            .ok_or(format!("a unit class was expected, not {v:?}"))
    }

    /// The instance that holds a unit as a task's grant.
    fn task_of(&self, unit: i64) -> Option<u32> {
        let w = self.w;
        w.owners
            .of
            .get(&unit)
            .filter(|c| c.kind == crate::owners::Kind::Grant)
            .and_then(|c| c.holder.as_ref())
            .filter(|h| w.tasks.loops.contains_key(&h.li))
            .and_then(|h| h.inst)
    }

    fn ty(&self, v: Option<&Val>) -> Result<usize, String> {
        match v {
            Some(Val::Ent(TYPE, id)) if (*id as usize) < self.w.types.len() => Ok(*id as usize),
            other => Err(format!("a unit type was expected, not {other:?}")),
        }
    }

    fn pt(&self, v: Option<&Val>) -> Result<(i64, i64), String> {
        v.and_then(xz)
            .ok_or(format!("a point was expected, not {v:?}"))
    }

    fn enemy(
        &self,
        v: Option<&Val>,
        tier: Option<&Val>,
    ) -> Result<&crate::world::EnemyMem, String> {
        let only = seen_only(tier)?;
        match v {
            Some(Val::Ent(ENEMY, id)) => self
                .w
                .enemies
                .get(id)
                .filter(|m| !only || m.seen == self.w.now)
                .ok_or(format!("enemy {id} is not known at that tier")),
            other => Err(format!("an enemy unit was expected, not {other:?}")),
        }
    }

    /// A kind as a value: a unit kind whose definition the bridge has sent is that type, any other kind is itself.
    pub fn kind_val(&self, i: usize) -> Val {
        if let Some(t) = Kinds::builtin()
            .unit_def(i)
            .and_then(|d| self.w.type_of_name(d))
        {
            return Val::Ent(TYPE, t as i64);
        }
        Val::Ent(KIND, i as i64)
    }

    /// A kind argument: a unit kind as its type, any other kind, or none (no kind: nothing is of it).
    fn kind_arg(&self, v: Option<&Val>) -> Result<KindArg, String> {
        match v {
            Some(Val::Ent(TYPE, t)) if (*t as usize) < self.w.types.len() => {
                Ok(KindArg::Type(*t as usize))
            }
            Some(Val::Ent(KIND, i)) if (*i as usize) < Kinds::builtin().kinds.len() => {
                Ok(KindArg::Kind(*i as usize))
            }
            Some(Val::None) => Ok(KindArg::Nothing),
            other => Err(format!("a kind was expected, not {other:?}")),
        }
    }

    /// Is one of our units of a want's kind (`wants main_group: 3 raider`)? `own_unit` (and the core's `unit` and
    /// `any`) is every unit of ours; any other name is a kind of the kinds table, as `unit_is` reads it.
    pub fn unit_of_kind(&self, unit: i64, kind: &str) -> Result<bool, String> {
        if matches!(kind, "own_unit" | "unit" | "any") {
            return Ok(self.w.units.contains_key(&unit));
        }
        let t = self.own(Some(&Val::Ent(OWN, unit)))?.ty;
        let k = self.kind_arg(Some(&self.kind_value(kind)?))?;
        Ok(self.of_kind(t, &k))
    }

    /// What a queue entry of `item` at the factory `unit` makes: a unit type it produces, or the cheapest of its
    /// options of a kind (as `option_of`); `None`: it makes none.
    pub fn option_for(&self, unit: i64, item: &Val) -> Option<usize> {
        let u = self.w.units.get(&unit)?;
        let k = self.kind_arg(Some(item)).ok()?;
        let opts = &self.w.types[u.ty].options;
        if let KindArg::Type(t) = k {
            return opts.contains(&t).then_some(t);
        }
        self.cheapest(opts, &k)
    }

    /// The cheapest of the types that is of the kind; ties to the earlier type.
    fn cheapest(&self, options: &[usize], kind: &KindArg) -> Option<usize> {
        let metal = |t: usize| self.w.types[t].def.metal;
        options
            .iter()
            .copied()
            .filter(|&t| self.of_kind(t, kind))
            .min_by(|&a, &b| metal(a).total_cmp(&metal(b)).then(a.cmp(&b)))
    }

    /// Is a type of ours or theirs of the kind?
    fn of_kind(&self, t: usize, k: &KindArg) -> bool {
        match k {
            KindArg::Type(x) => *x == t,
            KindArg::Kind(i) => Kinds::builtin().has(*i, &self.w.types[t].def, &self.w.counters),
            KindArg::Nothing => false,
        }
    }
}

/// A kind as a query reads it.
enum KindArg {
    Type(usize),
    Kind(usize),
    Nothing,
}

impl Ctx<'_> {
    /// The binding's queries (`Host::query`; apart, so the `prof` feature can time each).
    fn query_body(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        Ok(match id {
            Q_OWN => {
                let c = self.class_arg(a0)?;
                ent_set(
                    OWN,
                    w.units
                        .values()
                        .filter(|u| w.types[u.ty].class == c)
                        .map(|u| u.id),
                )
            }
            Q_OWN_WITHIN => {
                let c = self.class_arg(a0)?;
                let p = self.pt(args.get(1))?;
                let r = milli_arg(args, 2, "a distance")?;
                ent_set(OWN, w.own_within_ids(c, p, r))
            }
            Q_TYPE_OF => Val::Ent(TYPE, self.own(a0)?.ty as i64),
            Q_QUEUE_LENGTH => Val::Num(self.own(a0)?.queue * MILLI),
            Q_HP_SHARE => num(self.own(a0)?.hp_pct / 100.0),
            Q_CLASS_OF => self.enums.by_class[&w.types[self.ty(a0)?].class].clone(),
            Q_OPTIONS => {
                let u = self.own(a0)?;
                ent_set(TYPE, w.types[u.ty].options.iter().map(|&t| t as i64))
            }
            Q_TYPE_OPTIONS => ent_set(
                TYPE,
                w.types[self.ty(a0)?].options.iter().map(|&t| t as i64),
            ),
            Q_ORDERED => {
                let c = self.class_arg(a0)?;
                Val::Num(w.ordered(c) as i64 * MILLI)
            }
            Q_ENERGY_YIELD => num(w.energy_yield(self.ty(a0)?)),
            Q_POS => {
                let u = self.own(a0)?;
                point((u.x, u.z))
            }
            Q_DIST => Val::Num(dist_milli(self.pt(a0)?, self.pt(args.get(1))?)),
            Q_TOWARD => {
                let d = milli_arg(args, 2, "a distance")?;
                point(toward(self.pt(a0)?, self.pt(args.get(1))?, d, w.map))
            }
            Q_MY_START => point(w.start),
            // the hello's map size (x = width, z = height); before a hello (0, 0): none.
            Q_MAP_SIZE => {
                if w.map.0 > 0 && w.map.1 > 0 {
                    point(w.map)
                } else {
                    Val::None
                }
            }
            // the same size as numbers in elmos; before a hello (0, 0): none.
            Q_MAP_WIDTH | Q_MAP_HEIGHT => {
                if w.map.0 > 0 && w.map.1 > 0 {
                    num(if id == Q_MAP_WIDTH { w.map.0 } else { w.map.1 } as f64)
                } else {
                    Val::None
                }
            }
            Q_MOVE_DOMAIN => num(move_domain_of(w, self.ty(a0)?)),
            Q_WALK_DIST | Q_WALK_TOWARD | Q_WALK_ENTER | Q_WALK_CLEAR => self.q_walk(id, args)?,
            // shadow_step(T, A, W, N, K, S, tier) (shadow.rs). A point or a distance that is none gives none.
            Q_SHADOW_STEP => {
                let t = self.ty(a0)?;
                if any_none(args, 1, 5) {
                    return Ok(Val::None);
                }
                let ask = crate::shadow::Ask {
                    ty: t,
                    at: self.pt(args.get(1))?,
                    goal: self.pt(args.get(2))?,
                    keep: elmos_arg(args, 3)?,
                    near: elmos_arg(args, 4)?,
                    along: elmos_arg(args, 5)?,
                    seen_only: seen_only(args.get(6))?,
                };
                point(crate::shadow::step(w, &ask))
            }
            Q_BUILDABLE_TYPES => ent_set(TYPE, w.buildable().iter().map(|&t| t as i64)),
            Q_ENEMY_START => w.enemy_start().map_or(Val::None, point),
            Q_BUILD_PLACE | Q_AREA_POINT => self.q_place(id, args)?,
            Q_START_POINTS => set(w.starts.iter().map(|&p| point(p)).collect()),
            Q_METAL_SPOTS => set(w.spots.iter().map(|s| point((s.x, s.z))).collect()),
            Q_SPOT_FREE | Q_SPOT_WORTH => {
                let p = self.pt(a0)?;
                let s = w.spots.iter().find(|s| (s.x, s.z) == p);
                if id == Q_SPOT_FREE {
                    Val::Bool(s.is_some_and(|s| s.free))
                } else {
                    Val::Num(s.map_or(0, |s| s.worth) * MILLI)
                }
            }
            Q_METAL_STOCK => num(w.metal.current),
            Q_METAL_CAP => num(w.metal.storage),
            Q_METAL_INCOME => num(w.metal.income),
            Q_METAL_SPEND => num(w.metal.expense),
            Q_ENERGY_STOCK => num(w.energy.current),
            Q_ENERGY_CAP => num(w.energy.storage),
            Q_ENERGY_INCOME => num(w.energy.income),
            Q_ENERGY_SPEND => num(w.energy.expense),
            Q_ENEMIES => {
                let only = seen_only(a0)?;
                ent_set(ENEMY, w.enemies_at(only).map(|m| m.id))
            }
            Q_ENEMIES_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let only = seen_only(args.get(2))?;
                ent_set(ENEMY, w.enemies_near_ids(p, r, only))
            }
            Q_ENEMY_POS => {
                let m = self.enemy(a0, args.get(1))?;
                point((m.x, m.z))
            }
            Q_ENEMY_ARMED => {
                let m = self.enemy(a0, args.get(1))?;
                Val::Bool(m.ty.is_none_or(|t| w.types[t].def.weapons > 0))
            }
            Q_ENEMY_CLASS => {
                // A radar blip of unknown type is `other`.
                let m = self.enemy(a0, args.get(1))?;
                let c = m.ty.map_or(Class::Other, |t| w.types[t].class);
                self.enums.by_class[&c].clone()
            }
            Q_ENEMY_COST => {
                // A radar blip of unknown type costs 0: its worth is not known.
                let m = self.enemy(a0, args.get(1))?;
                num(m.ty.map_or(0.0, |t| w.types[t].def.metal))
            }
            Q_COUNTER => {
                // A radar blip of unknown type is answered by nothing: 0.
                let ours = &w.types[self.ty(a0)?].def;
                let m = self.enemy(args.get(1), args.get(2))?;
                num(m
                    .ty
                    .map_or(0.0, |t| w.counters.strength(ours, &w.types[t].def)))
            }
            // the seconds since it was last seen (a time: thousandths of a step, one step a second).
            Q_LAST_SEEN => {
                let m = self.enemy(a0, Some(&Val::Ent(TIER_KIND, 1)))?;
                Val::Num((w.now - m.seen).max(0) * MILLI)
            }
            Q_ENEMY_TYPE => match self.enemy(a0, args.get(1))?.ty {
                Some(t) => Val::Ent(TYPE, t as i64),
                None => Val::None,
            },
            Q_ENEMY_HP => {
                // As last read; a type known but its health never read: its full health; a radar blip: 0.
                let m = self.enemy(a0, args.get(1))?;
                num(m
                    .hp
                    .unwrap_or_else(|| m.ty.map_or(0.0, |t| w.types[t].def.max_hp)))
            }
            Q_ENGAGED => ent_set(OWN, w.engaged.iter().copied()),
            Q_FIGHTS => ent_set(OWN, w.fights.keys().copied()),
            Q_FIGHT_MEMBERS => {
                let u = self.own(a0)?;
                set(w
                    .fight_of(u.id)
                    .map(|k| w.fights[&k].iter().map(|&m| Val::Ent(OWN, m)).collect())
                    .unwrap_or_default())
            }
            Q_FIGHT_OF => match w.fight_of(self.own(a0)?.id) {
                Some(k) => Val::Ent(OWN, k),
                None => Val::None,
            },
            Q_KILL_TIME => {
                // The enemy's health over the fire of our engaged fighters that reach it; none reaches it: never.
                let m = self.enemy(a0, args.get(1))?;
                let hp =
                    m.hp.unwrap_or_else(|| m.ty.map_or(0.0, |t| w.types[t].def.max_hp));
                let fire = w.fire_on.get(&m.id).copied().unwrap_or(0.0);
                num(if fire > 0.0 {
                    (hp / fire).min(NEVER_S)
                } else {
                    NEVER_S
                })
            }
            Q_CLOSING => {
                // How fast the distance between our unit and the enemy shrinks (elmos a second; negative: it grows),
                // from their last velocities.
                let u = self.own(a0)?;
                let m = self.enemy(args.get(1), args.get(2))?;
                let (dx, dz) = ((m.x - u.x) as f64, (m.z - u.z) as f64);
                let d = (dx * dx + dz * dz).sqrt();
                if d <= 0.0 {
                    Val::Num(0)
                } else {
                    let (rvx, rvz) = (m.vel.0 - u.vel.0, m.vel.1 - u.vel.1);
                    num(-(rvx * dx + rvz * dz) / d)
                }
            }
            Q_IN_RANGE | Q_REACHES => {
                let (u, m) = if id == Q_IN_RANGE {
                    (self.own(a0)?, self.enemy(args.get(1), args.get(2))?)
                } else {
                    (self.own(args.get(1))?, self.enemy(a0, args.get(2))?)
                };
                // The range against the other's layer: air against an aircraft, else ground; a radar blip reaches
                // nothing.
                let range = if id == Q_IN_RANGE {
                    w.range_against(u.ty, m.ty)
                } else {
                    m.ty.map_or(0.0, |t| w.range_against(t, Some(u.ty)))
                };
                Val::Bool(within_milli(
                    (u.x, u.z),
                    (m.x, m.z),
                    (range * 1000.0) as i64,
                ))
            }
            Q_AWAY_FROM => {
                let d = milli_arg(args, 2, "a distance")?;
                point(toward(self.pt(a0)?, self.pt(args.get(1))?, -d, w.map))
            }
            Q_RELOADED => Val::Bool(self.own(a0)?.reloaded.unwrap_or(true)),
            Q_NEAREST_ARMED => {
                // The armed enemy known at the tier nearest to our unit within the distance (a radar blip counts as
                // armed, as in enemy_armed; a known type only with a weapon that can hit our unit, by its ground or air
                // range); ties to the lower id; none: none there.
                let u = self.own(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let only = seen_only(args.get(2))?;
                let p = (u.x, u.z);
                w.enemies_at(only)
                    .filter(|m| {
                        m.ty.is_none_or(|t| {
                            w.types[t].def.weapons > 0 && w.range_against(t, Some(u.ty)) > 0.0
                        })
                    })
                    .filter(|m| within_milli(p, (m.x, m.z), r))
                    .min_by_key(|m| (dist_milli(p, (m.x, m.z)), m.id))
                    .map_or(Val::None, |m| Val::Ent(ENEMY, m.id))
            }
            Q_ARMY_VALUE => num(w
                .units
                .values()
                .filter(|u| u.done && crate::world::is_fighter(&w.types[u.ty]))
                .filter(|u| w.types[u.ty].class != Class::Commander)
                .map(|u| w.types[u.ty].def.metal)
                .sum()),
            Q_ENEMY_ARMY_VALUE => num(w
                .enemies_at(true)
                .filter_map(|m| m.ty)
                .map(|t| &w.types[t])
                .filter(|t| t.def.weapons > 0 && t.def.speed > 0.0 && t.class != Class::Commander)
                .map(|t| t.def.metal)
                .sum()),
            Q_FIGHT_VALUE | Q_FIGHT_ENEMY_VALUE | Q_FIGHT_OUTRANGED => {
                let u = self.own(a0)?;
                let members = w
                    .fight_of(u.id)
                    .map_or(vec![u.id], |k| w.fights[&k].clone());
                match id {
                    Q_FIGHT_VALUE => num(w.fight_value(&members).0),
                    Q_FIGHT_ENEMY_VALUE => {
                        seen_only(args.get(1))?;
                        num(w.fight_value(&members).1)
                    }
                    _ => num(w.outranged_share(&members)),
                }
            }
            Q_OUTRANGED_SHARE => num(w.outranged_share(&w.in_combat())),
            Q_COUNTER_VALUE => num(w.counter_value(self.ty(a0)?, seen_only(args.get(1))?)),
            Q_COUNTER_FOR => {
                let f = self.own(a0)?;
                match w.counter_for(f.ty, seen_only(args.get(1))?) {
                    Some(t) => Val::Ent(TYPE, t as i64),
                    None => Val::None,
                }
            }
            // the kinds by name.
            Q_TYPE_IS => {
                // No type (`kind_type` of a role, `enemy_type` of a radar blip) is of no kind.
                let k = self.kind_arg(args.get(1))?;
                match a0 {
                    Some(Val::None) => Val::Bool(false),
                    _ => Val::Bool(self.of_kind(self.ty(a0)?, &k)),
                }
            }
            Q_UNIT_IS => {
                let t = self.own(a0)?.ty;
                Val::Bool(self.of_kind(t, &self.kind_arg(args.get(1))?))
            }
            Q_ENEMY_IS => {
                // A radar blip of unknown type is of no kind.
                let m = self.enemy(a0, args.get(2))?;
                let k = self.kind_arg(args.get(1))?;
                Val::Bool(m.ty.is_some_and(|t| self.of_kind(t, &k)))
            }
            Q_OWN_KIND => {
                let k = self.kind_arg(a0)?;
                ent_set(
                    OWN,
                    w.units
                        .values()
                        .filter(|u| self.of_kind(u.ty, &k))
                        .map(|u| u.id),
                )
            }
            // our units of the kind made since the game began (World::made), and of them finished.
            Q_MADE | Q_MADE_DONE => {
                let k = self.kind_arg(a0)?;
                let n: i64 = w
                    .made
                    .iter()
                    .filter(|(&t, _)| self.of_kind(t, &k))
                    .map(|(_, c)| if id == Q_MADE { c.0 } else { c.1 })
                    .sum();
                Val::Num(n * MILLI)
            }
            Q_ENEMIES_OF => {
                let k = self.kind_arg(a0)?;
                let only = seen_only(args.get(1))?;
                ent_set(
                    ENEMY,
                    w.enemies_at(only)
                        .filter(|m| m.ty.is_some_and(|t| self.of_kind(t, &k)))
                        .map(|m| m.id),
                )
            }
            Q_KIND_TYPES => {
                let k = self.kind_arg(a0)?;
                ent_set(
                    TYPE,
                    (0..w.types.len())
                        .filter(|&t| self.of_kind(t, &k))
                        .map(|t| t as i64),
                )
            }
            Q_KIND_TYPE => match self.kind_arg(a0)? {
                KindArg::Type(t) => Val::Ent(TYPE, t as i64),
                KindArg::Kind(i) => Kinds::builtin()
                    .unit_def(i)
                    .and_then(|d| w.type_of_name(d))
                    .map_or(Val::None, |t| Val::Ent(TYPE, t as i64)),
                KindArg::Nothing => Val::None,
            },
            Q_OPTION_OF => {
                // The cheapest of the unit's options of the kind; ties to the earlier type.
                let u = self.own(a0)?;
                let k = self.kind_arg(args.get(1))?;
                self.cheapest(&w.types[u.ty].options, &k)
                    .map_or(Val::None, |t| Val::Ent(TYPE, t as i64))
            }
            Q_PARAM_KIND => {
                // A parameter written as a kind's name holds the kind's code (runtime::read_params); 0 is none.
                let n = milli_arg(args, 0, "a number")?;
                let count = Kinds::builtin().kinds.len() as i64;
                if n == 0 {
                    Val::None
                } else if n % MILLI != 0 || n / MILLI < 1 || n / MILLI > count {
                    return Err(format!(
                        "{} is no kind's code (a parameter names a kind by its name)",
                        n as f64 / MILLI as f64
                    ));
                } else {
                    self.kind_val((n / MILLI - 1) as usize)
                }
            }
            // the enemy's anti-air over a point, or over a line (each unit counted once).
            Q_AA_COVER | Q_AA_ON_LINE => {
                let a = self.pt(a0)?;
                let (b, rest) = if id == Q_AA_ON_LINE {
                    (self.pt(args.get(1))?, 2)
                } else {
                    (a, 1)
                };
                let margin = milli_arg(args, rest, "a distance")?;
                let only = seen_only(args.get(rest + 1))?;
                num(w.aa_cover(a, b, margin, only))
            }
            // queues and current commands (World::queues).
            Q_QUEUED_BUILDS => {
                let u = self.own(a0)?;
                let n = if w.types[u.ty].class == Class::Factory {
                    u.queue.max(0)
                } else {
                    w.queues
                        .get(&u.id)
                        .map_or(0, |q| q.iter().filter(|j| j.cmd == "build").count() as i64)
                };
                Val::Num(n * MILLI)
            }
            Q_QUEUE_END => {
                let u = self.own(a0)?;
                let end = w
                    .queues
                    .get(&u.id)
                    .and_then(|q| q.iter().rev().find_map(|j| w.job_place(j)));
                point(end.unwrap_or((u.x, u.z)))
            }
            Q_QUEUED_AT => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let n = w
                    .queues
                    .values()
                    .flatten()
                    .filter(|j| j.cmd == "build" && j.at.is_some_and(|q| within_milli(p, q, r)))
                    .count() as i64;
                Val::Num(n * MILLI)
            }
            Q_CURRENT_COMMAND => {
                let u = self.own(a0)?;
                let first = w.queues.get(&u.id).and_then(|q| q.first());
                let task = match first {
                    Some(j) => j.cmd,
                    None if u.building >= 0 => "build",
                    None if w.types[u.ty].class == Class::Factory && u.queue > 0 => "build",
                    None if u.queue > 0 => "other",
                    None => "none",
                };
                self.enums
                    .tasks
                    .get(task)
                    .cloned()
                    .ok_or(format!("no unit task for {task}"))?
            }
            Q_COMMAND_AT | Q_COMMAND_UNIT => {
                let u = self.own(a0)?;
                let first = w.queues.get(&u.id).and_then(|q| q.first());
                // The unit it builds now; else its first job's target, where that is one of ours.
                let on = w.units.get(&u.building).map(|b| b.id).or_else(|| {
                    first
                        .and_then(|j| j.target)
                        .filter(|t| w.units.contains_key(t))
                });
                if id == Q_COMMAND_UNIT {
                    on.map_or(Val::None, |t| Val::Ent(OWN, t))
                } else {
                    first
                        .and_then(|j| w.job_place(j))
                        .or_else(|| on.map(|t| (w.units[&t].x, w.units[&t].z)))
                        .map_or(Val::None, point)
                }
            }
            Q_IN_BUILD_RANGE => {
                let u = self.own(a0)?;
                let p = self.pt(args.get(1))?;
                let r = (w.types[u.ty].def.build_distance * 1000.0).round() as i64;
                Val::Bool(r > 0 && within_milli((u.x, u.z), p, r))
            }
            // the micro features.
            Q_CENTRE => match w.centre(&own_ids(a0)) {
                Some(p) => point(p),
                None => Val::None,
            },
            Q_FORCE_NEAR | Q_ENEMY_FORCE_NEAR | Q_FIRE_NEAR | Q_ENEMY_FIRE_NEAR | Q_FIRE_ON
            | Q_ENEMY_FIRE_ON => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let ours = matches!(id, Q_FORCE_NEAR | Q_FIRE_NEAR | Q_FIRE_ON);
                let only = if ours { true } else { seen_only(args.get(2))? };
                let by = match id {
                    Q_FORCE_NEAR | Q_ENEMY_FORCE_NEAR => crate::world::Weigh::Metal,
                    Q_FIRE_NEAR | Q_ENEMY_FIRE_NEAR => crate::world::Weigh::Fire,
                    _ => crate::world::Weigh::FireOn,
                };
                num(w.force_near(p, r, ours, only, by))
            }
            Q_RELOAD_LEFT => {
                // The seconds left where sent; else 0 when loaded (or not reported), one frame when it reloads.
                let u = self.own(a0)?;
                num(match (u.weapon.reload_s, u.reloaded) {
                    (Some(s), _) => s.max(0.0),
                    (None, Some(false)) => 1.0 / w.fps.max(1) as f64,
                    (None, _) => 0.0,
                })
            }
            Q_FIRING_AT => match self.own(a0)?.weapon.wtarget {
                Some(t) => Val::Ent(ENEMY, t),
                None => Val::None,
            },
            Q_TARGET_SET => Val::Bool(self.own(a0)?.weapon.wtarget_set.unwrap_or(false)),
            Q_ENGAGED_BUILDERS => ent_set(OWN, w.engaged_builders.iter().copied()),
            Q_ASIDE => {
                // The point d from A across the line from B through A: side >= 0 to its right as seen from B (the
                // map's x east, z south), side < 0 to its left; A itself where A and B coincide.
                let a = self.pt(a0)?;
                let b = self.pt(args.get(1))?;
                let d = milli_arg(args, 2, "a distance")?;
                let side = milli_arg(args, 3, "a side")?;
                let (vx, vz) = (a.0 - b.0, a.1 - b.1);
                let perp = if side >= 0 { (-vz, vx) } else { (vz, -vx) };
                point(toward(a, (a.0 + perp.0, a.1 + perp.1), d, w.map))
            }
            Q_SIDE_FROM => {
                // The side of the line from B through A that C lies on: 1 right, -1 left, 0 on it (as `aside`).
                let a = self.pt(a0)?;
                let b = self.pt(args.get(1))?;
                let c = self.pt(args.get(2))?;
                let (vx, vz) = ((a.0 - b.0) as i128, (a.1 - b.1) as i128);
                let (cx, cz) = ((c.0 - b.0) as i128, (c.1 - b.1) as i128);
                let s = -vz * cx + vx * cz;
                Val::Num(s.signum() as i64 * MILLI)
            }
            Q_LAST_STEP_S | Q_LAST_STEP => {
                let u = self.own(a0)?;
                match (w.steps.get(&u.id), id) {
                    (Some((f, _)), Q_LAST_STEP_S) => num(w.since_s(*f)),
                    (Some((_, p)), _) => point(*p),
                    (None, Q_LAST_STEP_S) => num(NEVER_S),
                    (None, _) => Val::None,
                }
            }
            Q_DGUN_READY => Val::Bool(self.own(a0)?.weapon.manual_ready.unwrap_or(false)),
            Q_FIRE_STATE_OF => {
                // Not reported: fire at will, the game's default. 3: fire at all.
                let s = self.own(a0)?.weapon.fire_state.unwrap_or(2).clamp(0, 3);
                self.enums.fire[s as usize].clone()
            }
            // The features (where the host asked the bridge for them).
            Q_FEATURES_NEAR | Q_FEATURE_METAL_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let near = w
                    .features
                    .values()
                    .filter(move |g| within_milli(p, (g.x, g.z), r));
                if id == Q_FEATURES_NEAR {
                    ent_set(FEATURE, near.map(|g| g.id))
                } else {
                    num(near.map(|g| g.metal).sum())
                }
            }
            Q_FEATURE_POS | Q_FEATURE_METAL | Q_FEATURE_ENERGY | Q_FEATURE_TYPE => {
                let g = self.feature(a0)?;
                match id {
                    Q_FEATURE_POS => point((g.x, g.z)),
                    Q_FEATURE_METAL => num(g.metal),
                    Q_FEATURE_ENERGY => num(g.energy),
                    _ => g.rez.map_or(Val::None, |t| Val::Ent(TYPE, t as i64)),
                }
            }
            // The armed enemies of known type near a point, weighed as enemy_force_near: their centre, their spread.
            Q_ENEMY_CENTRE | Q_ENEMY_SPREAD => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let only = seen_only(args.get(2))?;
                match (w.enemy_cluster(p, r, only), id) {
                    (Some((c, _)), Q_ENEMY_CENTRE) => point(c),
                    (Some((_, s)), _) => num(s),
                    (None, Q_ENEMY_CENTRE) => Val::None,
                    (None, _) => Val::Num(0),
                }
            }
            // A factory's production as the engine holds it; not known: empty.
            Q_QUEUE_OF => {
                let u = self.own(a0)?;
                set(u
                    .production
                    .iter()
                    .flatten()
                    .map(|(t, _)| Val::Ent(TYPE, *t as i64))
                    .collect())
            }
            Q_QUEUED => {
                let k = self.kind_arg(a0)?;
                let u = self.own(args.get(1))?;
                let n: i64 = u
                    .production
                    .iter()
                    .flatten()
                    .filter(|(t, _)| self.of_kind(*t, &k))
                    .map(|(_, n)| *n)
                    .sum();
                Val::Num(n * MILLI)
            }
            // The unit states; not reported: the game's usual defaults (maneuver, on, no repeat, high).
            Q_HOLDS_POSITION | Q_ROAMS | Q_IS_ON | Q_REPEATS | Q_HIGH_PRIORITY => {
                let u = self.own(a0)?;
                let s = w.states_of(u);
                Val::Bool(match id {
                    Q_HOLDS_POSITION => s.move_state == Some(0),
                    Q_ROAMS => s.move_state == Some(2),
                    Q_IS_ON => s.on.unwrap_or(true),
                    Q_REPEATS => s.repeat.unwrap_or(false),
                    _ => s.priority.unwrap_or(1) != 0,
                })
            }
            // the cloak wish and whether it is cloaked now (not reported: false), and the missiles a launcher holds
            // (ready, and ready and queued together; none reported: 0).
            Q_WANTS_CLOAK | Q_CLOAKED => {
                let u = self.own(a0)?;
                let s = w.states_of(u);
                Val::Bool(if id == Q_WANTS_CLOAK {
                    s.cloak.unwrap_or(false)
                } else {
                    s.cloaked.unwrap_or(false)
                })
            }
            Q_STOCK_READY | Q_STOCK_WANTED => {
                let u = self.own(a0)?;
                let (ready, queued) = w.stock.get(&u.id).copied().unwrap_or((0, 0));
                let n = if id == Q_STOCK_READY {
                    ready
                } else {
                    ready + queued
                };
                Val::Num(n * MILLI)
            }
            // every enemy unit whose type was known, until seen destroyed.
            Q_ENEMY_VALUE_SEEN | Q_ENEMY_COUNT_SEEN => {
                let k = self.kind_arg(a0)?;
                let of: Vec<usize> = w
                    .identified
                    .values()
                    .copied()
                    .filter(|&t| self.of_kind(t, &k))
                    .collect();
                if id == Q_ENEMY_COUNT_SEEN {
                    Val::Num(of.len() as i64 * MILLI)
                } else {
                    num(of.iter().map(|&t| w.types[t].def.metal).sum())
                }
            }
            // the metal clusters.
            Q_CLUSTERS => ent_set(CLUSTER, (0..w.clusters.len()).map(|i| i as i64)),
            Q_CLUSTER_OF => nearest_cluster(&w.clusters, self.pt(a0)?)
                .map_or(Val::None, |i| Val::Ent(CLUSTER, i as i64)),
            Q_CLUSTER_SPOTS | Q_CLUSTER_CENTRE | Q_CLUSTER_NEIGHBOURS => {
                // a cluster of either set; its neighbours are of its own set
                let (c, base) = match a0 {
                    Some(Val::Ent(CLUSTER, i)) if *i >= CLUSTER2_BASE => (
                        w.clusters2
                            .get((*i - CLUSTER2_BASE) as usize)
                            .ok_or(format!("no cluster {i}"))?,
                        CLUSTER2_BASE,
                    ),
                    Some(Val::Ent(CLUSTER, i)) => (
                        w.clusters
                            .get(*i as usize)
                            .ok_or(format!("no cluster {i}"))?,
                        0,
                    ),
                    other => return Err(format!("a cluster was expected, not {other:?}")),
                };
                match id {
                    Q_CLUSTER_SPOTS => set(c.spots.iter().map(|&s| point(s)).collect()),
                    Q_CLUSTER_CENTRE => point(c.centre),
                    _ => ent_set(CLUSTER, c.neighbours.iter().map(|&i| base + i as i64)),
                }
            }
            // the second cluster set (complete linkage at host.cluster2_elmos).
            Q_CLUSTERS2 => ent_set(
                CLUSTER,
                (0..w.clusters2.len()).map(|i| CLUSTER2_BASE + i as i64),
            ),
            Q_CLUSTER2_OF => nearest_cluster(&w.clusters2, self.pt(a0)?)
                .map_or(Val::None, |i| Val::Ent(CLUSTER, CLUSTER2_BASE + i as i64)),
            // An enemy's velocity as last read in sight (from the full states or the micro states).
            Q_ENEMY_SPEED | Q_ENEMY_HEADING | Q_ENEMY_AHEAD => {
                let m = self.enemy(a0, args.get(if id == Q_ENEMY_SPEED { 1 } else { 2 }))?;
                // Never read in sight: standing.
                let v = m.velocity().unwrap_or((0.0, 0.0));
                let speed = (v.0 * v.0 + v.1 * v.1).sqrt();
                match id {
                    Q_ENEMY_SPEED => num(speed),
                    Q_ENEMY_HEADING => {
                        // The cosine of the angle between its velocity and the direction from it to the point: 1
                        // straight at it, -1 straight away; standing (or at the point): 0.
                        let p = self.pt(args.get(1))?;
                        let (dx, dz) = ((p.0 - m.x) as f64, (p.1 - m.z) as f64);
                        let d = (dx * dx + dz * dz).sqrt();
                        if speed <= 0.0 || d <= 0.0 {
                            Val::Num(0)
                        } else {
                            num(((v.0 * dx + v.1 * dz) / (speed * d)).clamp(-1.0, 1.0))
                        }
                    }
                    _ => {
                        // Where it is in t seconds at that velocity, from its last known place, within the map.
                        let t = milli_arg(args, 1, "a time")? as f64 / MILLI as f64;
                        let clamp =
                            |x: f64, hi: i64| (x.round() as i64).clamp(0, (hi.max(1) - 1).max(0));
                        point((
                            clamp(m.x as f64 + v.0 * t, w.map.0),
                            clamp(m.z as f64 + v.1 * t, w.map.1),
                        ))
                    }
                }
            }
            // the hits on one of ours (World::hits, any attacker, seen or not).
            Q_HIT_S => {
                let u = self.own(a0)?;
                num(w.hits.get(&u.id).map_or(NEVER_S, |h| w.since_s(h.frame)))
            }
            Q_HIT_DAMAGE => {
                let u = self.own(a0)?;
                let since = w.frame - w.hit_memory;
                num(w.hits.get(&u.id).map_or(0.0, |h| {
                    h.hits
                        .iter()
                        .filter(|(f, _)| *f > since)
                        .map(|(_, d)| *d)
                        .sum()
                }))
            }
            // the type its current job builds, before its frame exists: its first job's build, else the unit it builds;
            // a factory: the unit in production (its production's first run).
            Q_COMMAND_TYPE => {
                let u = self.own(a0)?;
                let job = w
                    .queues
                    .get(&u.id)
                    .and_then(|q| q.first())
                    .filter(|j| j.cmd == "build")
                    .and_then(|j| j.ty);
                let ty = job
                    .or_else(|| w.units.get(&u.building).map(|b| b.ty))
                    .or_else(|| {
                        u.production
                            .as_ref()
                            .and_then(|p| p.first())
                            .map(|(t, _)| *t)
                    });
                ty.map_or(Val::None, |t| Val::Ent(TYPE, t as i64))
            }
            // the pull (requested, refused included); the expense where it is not sent.
            Q_METAL_PULL => num(w.metal.pull.unwrap_or(w.metal.expense)),
            Q_ENERGY_PULL => num(w.energy.pull.unwrap_or(w.energy.expense)),
            // the mean over the newest N samples (N rounded, 1 to 60); none yet: the current income.
            Q_METAL_INCOME_MEAN | Q_ENERGY_INCOME_MEAN => {
                let n = milli_arg(args, 1, "a number of samples")?;
                let n = (((n as f64) / MILLI as f64).round() as i64)
                    .clamp(1, INCOME_SAMPLES_MAX as i64) as usize;
                let metal = id == Q_METAL_INCOME_MEAN;
                let take = n.min(w.income_samples.len());
                if take == 0 {
                    num(if metal {
                        w.metal.income
                    } else {
                        w.energy.income
                    })
                } else {
                    let sum: f64 = w
                        .income_samples
                        .iter()
                        .rev()
                        .take(take)
                        .map(|s| if metal { s.0 } else { s.1 })
                        .sum();
                    num(sum / take as f64)
                }
            }
            Q_PAUSED | Q_AUTO_REPAIR_LEVEL | Q_IDLE_MODE_LEVEL => {
                let u = self.own(a0)?;
                let s = w.states_of(u);
                if id == Q_PAUSED {
                    Val::Bool(s.wait.unwrap_or(false))
                } else if id == Q_IDLE_MODE_LEVEL {
                    // not reported, or a value that is neither: 1 (it lands, the engine's and the game's default)
                    Val::Num(if s.idle_mode == Some(0) { 0 } else { MILLI })
                } else {
                    Val::Num(s.auto_repair.unwrap_or(0).clamp(0, 3) * MILLI)
                }
            }
            // transports.
            Q_CARGO => {
                let u = self.own(a0)?;
                ent_set(
                    OWN,
                    w.cargo_of(u.id)
                        .into_iter()
                        .filter(|c| w.units.contains_key(c)),
                )
            }
            Q_CARRIER => {
                let u = self.own(a0)?;
                w.carried
                    .get(&u.id)
                    .filter(|t| w.units.contains_key(t))
                    .map_or(Val::None, |t| Val::Ent(OWN, *t))
            }
            Q_CARGO_ROOM => {
                let u = self.own(a0)?;
                num(w.cargo_room(u.id))
            }
            Q_CAN_CARRY => {
                let t = self.ty(a0)?;
                let u = self.ty(args.get(1))?;
                Val::Bool(w.can_carry(t, u))
            }
            // what befalls a unit (ours, or an enemy's as the newest full state showed it in sight), radar and jammer
            // coverage, the trajectory and the conversion level.
            Q_STUN_SHARE
            | Q_STUNNED
            | Q_CAPTURE_SHARE
            | Q_SELFD_LEFT_S
            | Q_SHIELD_POWER
            | Q_ENEMY_STUN_SHARE
            | Q_ENEMY_STUNNED
            | Q_ENEMY_CAPTURE_SHARE
            | Q_ENEMY_SHIELD_POWER => {
                let unit = if matches!(
                    id,
                    Q_STUN_SHARE | Q_STUNNED | Q_CAPTURE_SHARE | Q_SELFD_LEFT_S | Q_SHIELD_POWER
                ) {
                    self.own(a0)?.id
                } else {
                    enemy_id(a0)?
                };
                let s = w.status.get(&unit).copied().unwrap_or_default();
                match id {
                    Q_STUN_SHARE | Q_ENEMY_STUN_SHARE => num(s.para),
                    Q_STUNNED | Q_ENEMY_STUNNED => Val::Bool(s.stun),
                    Q_CAPTURE_SHARE | Q_ENEMY_CAPTURE_SHARE => num(s.capture),
                    Q_SELFD_LEFT_S => num(s.selfd),
                    _ => num(s.shield),
                }
            }
            Q_RADAR_COVERED | Q_JAM_COVERED => {
                Val::Bool(w.radar_covers(self.pt(a0)?, id == Q_JAM_COVERED))
            }
            Q_ENEMY_RADAR_COVERED | Q_ENEMY_JAM_COVERED => Val::Bool(w.enemy_radar_covers(
                self.pt(a0)?,
                id == Q_ENEMY_JAM_COVERED,
                seen_only(args.get(1))?,
            )),
            Q_TRAJECTORY_LEVEL => {
                let u = self.own(a0)?;
                let s = w.states_of(u);
                Val::Num(s.trajectory.unwrap_or(0) * MILLI)
            }
            Q_CONVERSION_LEVEL => num(w.conversion.unwrap_or(0.0)),
            // the enemy a transport of ours holds.
            Q_PREY => {
                let u = self.own(a0)?;
                w.prey
                    .iter()
                    .find(|(_, (t, _))| *t == u.id)
                    .map_or(Val::None, |(e, _)| Val::Ent(ENEMY, *e))
            }
            Q_ENEMY_CARRIER | Q_GRABBED_S => {
                let enemy = enemy_id(a0)?;
                let held = w.prey.get(&enemy);
                if id == Q_ENEMY_CARRIER {
                    held.filter(|(t, _)| w.units.contains_key(t))
                        .map_or(Val::None, |(t, _)| Val::Ent(OWN, *t))
                } else {
                    num(held.map_or(0.0, |(_, since)| w.since_s(*since)))
                }
            }
            // strength, threat and influence.
            Q_POWER_OF => num(w.strength(self.ty(a0)?)),
            Q_POWER => num(own_ids(a0)
                .iter()
                .filter_map(|i| w.units.get(i))
                .map(|u| w.unit_power(u))
                .sum()),
            Q_ENEMY_POWER => {
                let m = self.enemy(a0, args.get(1))?;
                num(m.ty.map_or(0.0, |t| w.strength(t) * w.enemy_share(m, t)))
            }
            Q_THREAT_AT | Q_AIR_THREAT_AT => {
                let p = self.pt(a0)?;
                let d = milli_arg(args, 1, "a distance")?;
                let only = seen_only(args.get(2))?;
                num(w.threat(only, id == Q_AIR_THREAT_AT, |r| {
                    within_milli(p, r.0, r.1 + d)
                }))
            }
            Q_THREAT_ON_LINE => {
                let a = self.pt(a0)?;
                let b = self.pt(args.get(1))?;
                let d = milli_arg(args, 2, "a distance")?;
                let only = seen_only(args.get(3))?;
                num(w.threat(only, false, |r| {
                    crate::world::within_line_milli(a, b, r.0, r.1 + d)
                }))
            }
            Q_POWER_NEAR | Q_ENEMY_POWER_NEAR | Q_INFLUENCE_AT => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let ours = || w.power_near(p, r);
                let theirs = || -> Result<f64, String> {
                    Ok(w.enemy_power_near(p, r, seen_only(args.get(2))?))
                };
                num(match id {
                    Q_POWER_NEAR => ours(),
                    Q_ENEMY_POWER_NEAR => theirs()?,
                    _ => ours() - theirs()?,
                })
            }
            // the squads as they stood at the start of the think (squads.rs).
            Q_SQUADS | Q_SQUADS_WITH => {
                let mission = if id == Q_SQUADS_WITH {
                    Some(a0.ok_or("a mission was expected")?)
                } else {
                    None
                };
                // both places: the squad store's and the squad tactics' squads
                set(w
                    .squad_missions()
                    .into_iter()
                    .filter(|(_, t)| mission.is_none_or(|x| t == x))
                    .map(|(i, _)| Val::Ent(SQUAD, i))
                    .collect())
            }
            Q_SQUAD_UNITS | Q_SQUAD_POWER | Q_SQUAD_CENTRE => {
                // Its units that are ours now (one that died since the think began is left out).
                let ids: Vec<i64> = self
                    .squad(a0)?
                    .units
                    .iter()
                    .copied()
                    .filter(|u| w.units.contains_key(u))
                    .collect();
                match id {
                    Q_SQUAD_UNITS => ent_set(OWN, ids),
                    Q_SQUAD_POWER => num(ids
                        .iter()
                        .filter_map(|i| w.units.get(i))
                        .map(|u| w.unit_power(u))
                        .sum()),
                    _ => w.centre(&ids).map_or(Val::None, point),
                }
            }
            Q_SQUAD_OF => match w.squad_of_unit(self.own(a0)?.id) {
                Some(s) => Val::Ent(SQUAD, s),
                None => Val::None,
            },
            Q_SQUAD_MISSION_OF => self.squad(a0)?.mission.clone(),
            // the owner table (owners.rs) and groups (squads.rs). The owner reads answer as the reading form sees the
            // claim (`read_claim`).
            Q_OWNER_OF => {
                let u = self.own(a0)?.id;
                match read_claim(w, u) {
                    Some(c) => c.tag.clone(),
                    None => match w.squads.of_unit(u) {
                        Some(s) if group_priority(w, s).is_some() => {
                            self.squad(Some(&Val::Ent(SQUAD, s)))?.mission.clone()
                        }
                        _ => Val::None,
                    },
                }
            }
            Q_OWNER_PRIORITY => match read_owner_priority(w, self.own(a0)?.id) {
                Some(p) => num(f64::from(p)),
                None => Val::None,
            },
            Q_FREE => Val::Bool(read_owner_priority(w, self.own(a0)?.id).is_none()),
            Q_FREE_FOR => {
                let u = self.own(a0)?.id;
                let tag = match args.get(1) {
                    Some(Val::Ent(k, i)) if *k == ENUM_KIND => {
                        self.enums.names.get(i).cloned().unwrap_or_default()
                    }
                    other => {
                        return Err(format!(
                            "free_for: a tag (an enum value) was expected, not {other:?}"
                        ))
                    }
                };
                let o = &w.owners;
                let own = read_claim(w, u).is_some_and(|c| c.tag_name == tag);
                // the tag's priority: its forms' (owners.rs `tag_prio`, read from the texts' claims)
                let p = o.tag_prio.get(&tag).copied().unwrap_or(4);
                Val::Bool(own || read_owner_priority(w, u).is_none_or(|q| q > p))
            }
            // (never none: a text's test of its own units reads it in a filter or under `not`)
            Q_OWNED_BY => {
                let u = self.own(a0)?.id;
                Val::Bool(match args.get(1) {
                    Some(t @ Val::Ent(k, _)) if *k == ENUM_KIND => {
                        read_claim(w, u).is_some_and(|c| c.tag == *t)
                    }
                    other => {
                        return Err(format!(
                            "owned_by: a tag (an enum value) was expected, not {other:?}"
                        ))
                    }
                })
            }
            Q_OWNED_S => {
                let u = self.own(a0)?.id;
                match read_claim(w, u) {
                    Some(c) => Val::Num((w.now - c.since).max(0) * MILLI),
                    None => Val::None,
                }
            }
            Q_GROUP_OF => match w.group_of_unit(self.own(a0)?.id) {
                Some(s) => Val::Ent(SQUAD, s),
                None => Val::None,
            },
            Q_GROUP_ATTACHED => ent_set(
                OWN,
                self.squad(a0)?
                    .attached
                    .iter()
                    .filter(|u| w.units.contains_key(u))
                    .copied(),
            ),
            Q_GROUP_PARENT => match self.squad(a0)?.parent {
                Some(p) if w.squad_record(p).is_some() => Val::Ent(SQUAD, p),
                _ => Val::None,
            },
            Q_GROUP_PRIORITY => {
                let s = match a0 {
                    Some(Val::Ent(SQUAD, s)) => *s,
                    _ => return Err("a squad was expected".into()),
                };
                self.squad(a0)?;
                match group_priority(w, s) {
                    Some(p) => num(f64::from(p)),
                    None => Val::None,
                }
            }
            Q_SQUAD_MISSION_S => Val::Num((w.now - self.squad(a0)?.since).max(0) * MILLI),
            // the micro layer's holds, at frame precision.
            Q_MICRO_HELD
            | Q_MICRO_POINT
            | Q_MICRO_HELD_S
            | Q_MICRO_REPAIRER
            | Q_MICRO_REPAIR_ORDERED => {
                let u = self.own(a0)?;
                let h = w.micro_holds.get(&u.id);
                match id {
                    Q_MICRO_HELD => Val::Bool(h.is_some()),
                    Q_MICRO_POINT => h.map_or(Val::None, |h| point(h.at)),
                    Q_MICRO_HELD_S => num(h.map_or(0.0, |h| w.since_s(h.since))),
                    Q_MICRO_REPAIRER => h
                        .and_then(|h| h.repairer)
                        .filter(|r| w.units.contains_key(r))
                        .map_or(Val::None, |r| Val::Ent(OWN, r)),
                    _ => Val::Bool(h.is_some_and(|h| h.ordered)),
                }
            }
            Q_MICRO_PATIENTS => Val::Num(w.patients(self.own(a0)?.id) * MILLI),
            Q_REPAIRS_UNIT => {
                let r = self.own(a0)?.id;
                let p = self.own(args.get(1))?.id;
                Val::Bool(w.queues.get(&r).is_some_and(|q| {
                    q.iter()
                        .take(4)
                        .any(|j| j.cmd == "repair" && j.target == Some(p))
                }))
            }
            Q_MICRO_STAMP_S => {
                let u = self.own(a0)?.id;
                let k = enum_arg(args.get(1))?;
                num(w.stamps.get(&(u, k)).map_or(NEVER_S, |f| w.since_s(*f)))
            }
            Q_HIT_DAMAGE_IN => {
                let u = self.own(a0)?;
                let s = milli_arg(args, 1, "a number of seconds")?;
                let since =
                    w.frame - (s as f64 * w.fps.max(1) as f64 / MILLI as f64).round() as i64;
                // with the micro layer's units: the hits at the micro states' grain (World::micro_hits)
                let list = if w.micro_defs.is_empty() {
                    w.hits.get(&u.id).map(|h| &h.hits)
                } else {
                    w.micro_hits.get(&u.id)
                };
                num(list.map_or(0.0, |v| {
                    v.iter().filter(|(f, _)| *f >= since).map(|(_, d)| *d).sum()
                }))
            }
            Q_ENEMY_MEAN => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let only = seen_only(args.get(2))?;
                // (in view at the tier seen: listed with its type by the last message, as in_view)
                let seen = w
                    .enemies_at(only)
                    .filter(|m| !only || m.typed_frame == w.frame)
                    .filter(|m| {
                        m.ty.is_some_and(|t| {
                            let d = &w.types[t].def;
                            d.ground_range > 0.0 && d.dps > 0.0 && within_milli(p, (m.x, m.z), r)
                        })
                    });
                mean_place(seen.map(|m| (m.x, m.z)))
            }
            // a unit's health as the last message gave it.
            Q_HEALTH_OF => num(self.own(a0)?.hp),
            // a unit's own maximum health as the last message gave it (its health over its share; at no health its
            // type's), so a text compares its health with a share of it at the health's precision (hp_share is kept in
            // thousandths: 192.6 of 385.4, 0.49974, reads 0.500).
            Q_MAX_HEALTH_OF => {
                let u = self.own(a0)?;
                num(if u.hp_pct > 0.0 {
                    u.hp * 100.0 / u.hp_pct
                } else {
                    w.types[u.ty].def.max_hp
                })
            }
            // a unit's note (micro_note) and its age.
            Q_NOTED | Q_NOTED_S => {
                let u = self.own(a0)?.id;
                let k = enum_arg(args.get(1))?;
                match (w.notes.get(&(u, k)), id) {
                    (Some((p, _)), Q_NOTED) => point(*p),
                    (None, Q_NOTED) => Val::None,
                    (Some((_, f)), _) => num(w.since_s(*f)),
                    (None, _) => num(NEVER_S),
                }
            }
            // the per-axis median of a set of our units' places (World::median).
            Q_MEDIAN_OF => match w.median(&own_ids(a0)) {
                Some(p) => point(p),
                None => Val::None,
            },
            Q_ACROSS => {
                // across(P, A, B): P's signed distance from the line from A through B, positive on the side `aside`
                // calls its right as seen from A (x east, z south: the direction (-vz, vx) of the line's (vx, vz)); 0
                // where A and B coincide. Thousandths of an elmo.
                let p = self.pt(a0)?;
                let a = self.pt(args.get(1))?;
                let b = self.pt(args.get(2))?;
                let (vx, vz) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
                let len = (vx * vx + vz * vz).sqrt();
                if len <= 0.0 {
                    Val::Num(0)
                } else {
                    let (px, pz) = ((p.0 - a.0) as f64, (p.1 - a.1) as f64);
                    num((-vz * px + vx * pz) / len)
                }
            }
            Q_ARC_POINT => {
                // arc_point(C, F, r, deg): the point r from C at deg degrees (a plain number) from the direction C -> F,
                // turned toward the side `across` counts positive; within the map. C itself where C and F coincide.
                let c = self.pt(a0)?;
                let f = self.pt(args.get(1))?;
                let r = elmos_arg(args, 2)?;
                let deg = milli_arg(args, 3, "an angle")? as f64 / MILLI as f64;
                let (vx, vz) = ((f.0 - c.0) as f64, (f.1 - c.1) as f64);
                let len = (vx * vx + vz * vz).sqrt();
                if len <= 0.0 {
                    point(c)
                } else {
                    let (ux, uz) = (vx / len, vz / len);
                    let (px, pz) = (-uz, ux);
                    let a = deg.to_radians();
                    let (dx, dz) = (
                        r * (a.cos() * ux + a.sin() * px),
                        r * (a.cos() * uz + a.sin() * pz),
                    );
                    let clamp = |v: f64, hi: i64| (v.round() as i64).clamp(0, hi.max(1) - 1);
                    point((
                        clamp(c.0 as f64 + dx, w.map.0),
                        clamp(c.1 as f64 + dz, w.map.1),
                    ))
                }
            }
            Q_ENEMY_MID => {
                // the plain mean place of an enemy unit or a set of them as known at the tier (none known: none)
                let only = seen_only(args.get(1))?;
                let ids: Vec<i64> = match a0 {
                    Some(Val::Ent(ENEMY, e)) => vec![*e],
                    Some(Val::Set(s)) => s
                        .iter()
                        .filter_map(|x| match x {
                            Val::Ent(ENEMY, e) => Some(*e),
                            _ => None,
                        })
                        .collect(),
                    Some(Val::None) | None => Vec::new(),
                    other => {
                        return Err(format!(
                            "an enemy or a set of them was expected, not {other:?}"
                        ))
                    }
                };
                let known = ids
                    .iter()
                    .filter_map(|e| w.enemies.get(e))
                    .filter(|m| !only || m.seen == w.now);
                mean_place(known.map(|m| (m.x, m.z)))
            }
            // the point a distance along the cheapest threat-costed way between two points (paths.rs).
            Q_THREAT_PATH_STEP => {
                let from = self.pt(a0)?;
                let to = self.pt(args.get(1))?;
                let ahead = milli_arg(args, 2, "a distance")?;
                let ban = milli_arg(args, 3, "a ban")? as f64 / MILLI as f64;
                let weight = milli_arg(args, 4, "a weight")? as f64 / MILLI as f64;
                let slack = milli_arg(args, 5, "a distance")?;
                let ask = crate::paths::PathAsk {
                    from,
                    to,
                    ban,
                    weight,
                    slack_milli: slack,
                    seen_only: seen_only(args.get(6))?,
                };
                match w.threat_path(&ask) {
                    Some(pts) => point(crate::paths::point_along(&pts, ahead)),
                    None => Val::None,
                }
            }
            // the seconds since the enemy last hit one of ours (World::enemy_hit_frames; never: NEVER_S).
            Q_ENEMY_HIT_S => match a0 {
                Some(Val::Ent(ENEMY, id)) => num(w
                    .enemy_hit_frames
                    .get(id)
                    .map_or(NEVER_S, |f| w.since_s(*f))),
                other => return Err(format!("an enemy was expected, not {other:?}")),
            },
            // the seconds since the game last told us of an enemy nuclear launch, for ourselves only (another player,
            // or never: NEVER_S).
            Q_NUKE_LAUNCH_S => match a0 {
                Some(Val::Ent(PLAYER, -1)) => num(w.nuke_launch.map_or(NEVER_S, |f| w.since_s(f))),
                Some(Val::Ent(PLAYER, _)) => num(NEVER_S),
                other => return Err(format!("a player was expected, not {other:?}")),
            },
            // a per-type parameter, bar.<the enum value's name>_<the type's definition name>, else bar.<name>_default,
            // else 0 (World::type_params: the parameters' bar.* keys).
            Q_TYPE_PARAM => {
                let t = self.ty(a0)?;
                let k = enum_arg(args.get(1))?;
                let name = self
                    .enums
                    .names
                    .get(&k)
                    .ok_or("an enum value the program does not declare")?;
                let p = &w.type_params;
                let d = &w.types[t].def;
                // the fallback through the type's kinds: its definition, its unit kind, then each kind it is of in the
                // kinds' order (groups, roles, capabilities, derived kinds: kinds.rs), then the default
                // (`type_param_chain` names the keys in that order).
                let v = p
                    .get(&format!("bar.{name}_{}", d.name))
                    .or_else(|| {
                        if !w.kind_param_fields.contains(name.as_str()) {
                            return None;
                        }
                        type_param_chain(name, d, &w.counters)
                            .iter()
                            .find_map(|k| p.get(k))
                    })
                    .or_else(|| p.get(&format!("bar.{name}_default")))
                    .copied()
                    .unwrap_or(0.0);
                num(v)
            }
            // focus fire's assignment at the last state (World::refresh_focus, focus.rs).
            Q_FOCUS_PICK => match w.focus.get(&self.own(a0)?.id) {
                Some(&e) => Val::Ent(ENEMY, e),
                None => Val::None,
            },
            Q_FOCUS_OPTIONS => {
                num(w.focus_options.get(&self.own(a0)?.id).copied().unwrap_or(0) as f64)
            }
            Q_FOCUS_MATES => num(w.focus_mates.get(&self.own(a0)?.id).copied().unwrap_or(0) as f64),
            // 0 no model order holds the unit, 1 survive, 2 trade (World::model_posture).
            Q_MODEL_POSTURE => {
                num(w.model_posture.get(&self.own(a0)?.id).copied().unwrap_or(0) as f64)
            }
            // extractor_radius(), the map's; spot_edge(P), for the metal spot with its middle at P (within 8 elmos) the
            // bridge's `edge`, else the radius less 32 (never below 0). None without them, or where P is no spot.
            Q_EXTRACTOR_RADIUS => w.extractor_radius.map_or(Val::None, |r| num(r as f64)),
            Q_SPOT_EDGE => {
                if any_none(args, 0, 1) {
                    return Ok(Val::None);
                }
                let p = self.pt(a0)?;
                w.spots
                    .iter()
                    .find(|s| (s.x - p.0).abs() <= 8 && (s.z - p.1).abs() <= 8)
                    .and_then(|s| {
                        (s.edge > 0)
                            .then_some(s.edge)
                            .or_else(|| w.extractor_radius.map(|r| (r - 32).max(0)))
                    })
                    .map_or(Val::None, |e| num(e as f64))
            }
            // needs_plane(P): no constructor reaches P and no ground beside it takes one (planes); plane_spots(): the
            // metal spots where that holds. False and 0 before the terrain, and for a point that is none.
            Q_NEEDS_PLANE => {
                if any_none(args, 0, 1) {
                    return Ok(Val::Bool(false));
                }
                Val::Bool(crate::planes::needs_plane(w, self.pt(a0)?))
            }
            Q_PLANE_SPOTS => num(crate::planes::plane_spots(w) as f64),
            // exit_point(U, D): D from a factory's middle along its facing (factory::factory_facing); else none.
            Q_EXIT_POINT => {
                let u = self.own(a0)?;
                match args.get(1).and_then(Val::num) {
                    Some(d) if w.types[u.ty].class == Class::Factory => {
                        let at = (u.x, u.z);
                        let (dx, dz) =
                            crate::factory::face_dir(crate::factory::factory_facing(w, u.ty, at));
                        let ahead = (at.0 + dx as i64 * 1_000_000, at.1 + dz as i64 * 1_000_000);
                        point(toward(at, ahead, d, w.map))
                    }
                    _ => Val::None,
                }
            }
            // the goal of the model's order holding the unit, none without (World::model_goal).
            Q_MODEL_GOAL => match w.model_goal.get(&self.own(a0)?.id) {
                Some(&p) => point(p),
                None => Val::None,
            },
            // shot_from(P, near, back): the latest enemy shot seen within `near` of P over the last bar.sf_keep_tenths,
            // followed back along its velocity `back` elmos (none seen: none; World::shot_from).
            Q_SHOT_FROM => {
                let p = self.pt(a0)?;
                let near = milli_arg(args, 1, "a distance")?;
                let back = elmos_arg(args, 2)?;
                match w.shot_from(p, near, back) {
                    Some(q) => point(q),
                    None => Val::None,
                }
            }
            // blind_fire_near(P, r, s): the health our units within r of P lost in the last s seconds to fire they
            // could not answer (World::blind_hits).
            Q_BLIND_FIRE_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let s = milli_arg(args, 2, "a number of seconds")? as f64 / MILLI as f64;
                num(w.blind_fire_near(p, r, s))
            }
            // enemy_built(E, tier): its build progress when last seen in sight being built (0 to 1), else 1 (finished,
            // a radar blip, not sent; EnemyMem::bp).
            Q_ENEMY_BUILT => num(self.enemy(a0, args.get(1))?.bp.unwrap_or(1.0)),
            // lost_near(P, r, s): the metal of our finished units destroyed within r of P in the last s seconds
            // (World::losses).
            Q_LOST_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let s = milli_arg(args, 2, "a number of seconds")? as f64 / MILLI as f64;
                num(w.lost_near(p, r, s))
            }
            // lost_in(D, s) and killed_in(D, s): the metal of our finished units destroyed, and of enemies seen
            // destroyed, in the last s seconds, by their domain (World::lost_dom, killed_dom; a D that is no domain or
            // s not above 0: 0).
            Q_LOST_IN | Q_KILLED_IN => {
                let d = milli_arg(args, 0, "a domain number")?;
                let s = milli_arg(args, 1, "a number of seconds")? as f64 / MILLI as f64;
                let domain = if d % MILLI == 0 { d / MILLI } else { 0 };
                num(if id == Q_LOST_IN {
                    w.lost_in(domain, s)
                } else {
                    w.killed_in(domain, s)
                })
            }
            // dealt_near(P, r, s), the metal of the damage our side dealt to enemies within r of P in the last s
            // seconds; taken_near(P, r, s), the health our units within r of P lost to every hit (World::take_trade;
            // kept only while bar.gl is above 0).
            Q_DEALT_NEAR | Q_TAKEN_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                let s = milli_arg(args, 2, "a number of seconds")? as f64 / MILLI as f64;
                num(if id == Q_DEALT_NEAR {
                    w.dealt_near(p, r, s)
                } else {
                    w.taken_near(p, r, s)
                })
            }
            // factory_slot(T, P), the place a build order of T at P gets from the host (runtime.rs order_of's A_BUILD
            // without a search: fx_place for a building that is no extractor, else P). A point
            // that is none gives none.
            Q_FACTORY_SLOT => {
                if any_none(args, 1, 1) {
                    return Ok(Val::None);
                }
                let ty = self.ty(a0)?;
                let p = self.pt(args.get(1))?;
                let t = &w.types[ty];
                if t.def.speed <= 0.0 && t.class != crate::world::Class::Extractor {
                    point(crate::factory::fx_place(w, ty, p))
                } else {
                    point(p)
                }
            }
            // in_sonar(E), listed in the newest full state as a contact our sonar covers; an unknown enemy or none:
            // false.
            Q_IN_SONAR => Val::Bool(match a0 {
                Some(Val::Ent(ENEMY, id)) => w
                    .enemies
                    .get(id)
                    .is_some_and(|m| m.son_frame > 0 && m.son_frame == w.last_full_frame),
                _ => false,
            }),
            // wall_dist(T, P): P's distance to the nearest ground T cannot stand on (the map's edge counted), from
            // `walk_clear`'s clearance; none without terrain, off the map, or for a type that flies or does not move.
            Q_WALL_DIST => {
                if any_none(args, 0, 2) {
                    return Ok(Val::None);
                }
                let t = self.ty(a0)?;
                let p = self.pt(args.get(1))?;
                match w.terrain.known().then(|| w.mobility(t)) {
                    Some(Mobility::Class(c)) => w
                        .terrain
                        .wall_dist(&c, (p.0 as f64, p.1 as f64))
                        .map_or(Val::None, |v| Val::Num(v as i64)),
                    _ => Val::None,
                }
            }
            // shore_dist(P), the length of the shortest way from P's cell to the nearest dry cell (terrain.rs); a point
            // that is none gives none.
            Q_SHORE_DIST => {
                if any_none(args, 0, 1) {
                    return Ok(Val::None);
                }
                let p = self.pt(a0)?;
                w.terrain
                    .shore_dist((p.0 as f64, p.1 as f64))
                    .map_or(Val::None, num)
            }
            // area_cells(T, P, step), the lattice places of that step (at least 128) the type can reach from P
            // (terrain.rs); a point that is none gives none. A type that flies, or no terrain: every lattice point on
            // the map; one that does not move, or no area at P: none of them.
            Q_AREA_CELLS => {
                if any_none(args, 1, 2) {
                    return Ok(Val::None);
                }
                let t = self.ty(a0)?;
                let p = self.pt(args.get(1))?;
                let step_milli = milli_arg(args, 2, "a lattice step")?;
                let step = ((step_milli as f64 / MILLI as f64).max(128.0)).round();
                let mob = w.mobility_known(t);
                match mob {
                    Mobility::Fixed => set(Vec::new()),
                    Mobility::Air | Mobility::Unknown => {
                        let (mw, mz) = match w.terrain.grid.as_ref() {
                            Some(g) => (g.nx as f64 * g.cell as f64, g.nz as f64 * g.cell as f64),
                            None => (w.map.0 as f64, w.map.1 as f64),
                        };
                        set(lattice_points(mw, mz, step)
                            .into_iter()
                            .map(place)
                            .collect())
                    }
                    Mobility::Class(c) => {
                        let snap = Snap::of(w).elmos;
                        w.terrain
                            .area_cells(&c, (p.0 as f64, p.1 as f64), step, snap)
                            .map_or(Val::None, |pts| {
                                set(pts.iter().map(|&p| place(p)).collect())
                            })
                    }
                }
            }
            // reach_vs(A, T), A's weapon reach against a unit of type T by T's layer: T flies, A's air range; T under
            // water (move_domain 5), its water range; T floating, on the sea floor, or a building standing in water,
            // the longer of A's ground and water ranges; else its ground range. A or T none: none.
            Q_REACH_VS => {
                if any_none(args, 0, 2) {
                    return Ok(Val::None);
                }
                let a = &w.types[self.ty(a0)?].def;
                let t = self.ty(args.get(1))?;
                let dt = &w.types[t].def;
                if dt.air {
                    num(a.air_range)
                } else {
                    let domain = move_domain_of(w, t);
                    if domain == 5.0 {
                        num(a.water_range)
                    } else if domain == 4.0 || domain == 2.0 || (dt.speed <= 0.0 && dt.water) {
                        num(a.ground_range.max(a.water_range))
                    } else {
                        num(a.ground_range)
                    }
                }
            }
            // seen_age_s(P), the seconds since our units last saw P's cell (seen.rs); none for a place never seen, off
            // the map, a point that is none, or with host.seen_cell_elmos at 0.
            Q_SEEN_AGE_S => {
                if any_none(args, 0, 1) {
                    return Ok(Val::None);
                }
                let p = self.pt(a0)?;
                w.seen.age_s(p, w.now).map_or(Val::None, |s| num(s as f64))
            }
            // sonar_age_s(P), like seen_age_s from `sonar_at` (seen.rs): the seconds since one of our finished units
            // last had P's cell in its sonar range, for a cell under water; none for a place never so covered, a dry or
            // off place, a point that is none, or with the grid off.
            Q_SONAR_AGE_S => {
                if any_none(args, 0, 1) {
                    return Ok(Val::None);
                }
                let p = self.pt(a0)?;
                w.seen
                    .sonar_age_s(p, w.now)
                    .map_or(Val::None, |s| num(s as f64))
            }
            // The grants' reads, for the form's loop and instance (EVAL_AT).
            Q_HELD_BY_CHILD => {
                let u = self.own(a0)?.id;
                let o = &w.owners;
                let at = EVAL_AT.with(|c| c.get());
                Val::Bool(match (at, o.claim_of(u, o.now, o.think)) {
                    (Some((li, None)), Some(c)) => c.holder.as_ref().is_some_and(|h| {
                        h.inst.is_some() && o.loop_parents.get(h.li).copied().flatten() == Some(li)
                    }),
                    _ => false,
                })
            }
            Q_GRANTED => {
                let o = &w.owners;
                let at = EVAL_AT.with(|c| c.get());
                let here = |h: &crate::owners::Holder| at == Some((h.li, h.inst));
                set(o
                    .of
                    .iter()
                    .filter(|(u, c)| {
                        w.units.contains_key(u)
                            && c.live(o.now, o.think)
                            && c.holder.as_ref().is_some_and(here)
                    })
                    .map(|(u, _)| Val::Ent(OWN, *u))
                    .collect())
            }
            Q_HELD_HERE => {
                let u = self.own(a0)?.id;
                let o = &w.owners;
                let at = EVAL_AT.with(|c| c.get());
                Val::Bool(
                    o.claim_of(u, o.now, o.think)
                        .and_then(|c| c.holder.as_ref())
                        .is_some_and(|h| at == Some((h.li, h.inst))),
                )
            }
            // The handovers' reads (board.rs).
            Q_REQUESTS => {
                let at = EVAL_AT.with(|c| c.get());
                match at {
                    Some((li, None)) => {
                        ent_set(REQUEST, w.board.open_to(li).into_iter().map(|r| r as i64))
                    }
                    _ => set(Vec::new()),
                }
            }
            Q_REQUEST_NEED | Q_REQUEST_PLACE | Q_REQUEST_FITS | Q_REQUEST_OPTION
            | Q_REQUEST_ASKS | Q_REQUEST_AGE_S | Q_REQUEST_UNITS | Q_REQUEST_ENEMY
            | Q_REQUEST_POINT | Q_REQUEST_SQUAD | Q_REQUEST_VERDICT | Q_REQUEST_CHOICE => {
                self.q_request(id, args)?
            }
            Q_MY_REQUEST | Q_PROPOSED | Q_PROPOSAL_FIRST | Q_PLAN_IS => {
                self.q_proposal(id, args)?
            }
            Q_PLACE_OWN_VALUE | Q_PLACE_ENEMY_VALUE => {
                let p = self.pt(a0)?;
                let reach = w.board.place_reach_milli;
                match id {
                    Q_PLACE_OWN_VALUE => num(w
                        .units
                        .values()
                        .filter(|u| u.done && crate::world::is_fighter(&w.types[u.ty]))
                        .filter(|u| within_milli(p, (u.x, u.z), reach))
                        .map(|u| w.types[u.ty].def.metal * (u.hp_pct / 100.0).clamp(0.0, 1.0))
                        .sum()),
                    _ => {
                        let seen = match args.get(1) {
                            Some(t) => seen_only(Some(t)).unwrap_or(false),
                            None => true,
                        };
                        num(w
                            .enemies_at(seen)
                            .filter(|m| within_milli(p, (m.x, m.z), reach))
                            .filter_map(|m| m.ty)
                            .map(|t| &w.types[t])
                            .filter(|t| t.def.weapons > 0)
                            .map(|t| t.def.metal)
                            .sum())
                    }
                }
            }
            // the front line (front.rs). A point that is none gives none.
            Q_FL_SECURE | Q_FL_SECURE_WAY | Q_FL_LAST_SECURE | Q_FL_HAVEN | Q_FL_TOWER
            | Q_FL_WHY | Q_FL_LOST_JOB => {
                if matches!(a0, Some(Val::None))
                    || (matches!(id, Q_FL_SECURE_WAY | Q_FL_LAST_SECURE | Q_FL_LOST_JOB)
                        && matches!(args.get(1), Some(Val::None)))
                {
                    return Ok(Val::None);
                }
                let a = self.pt(a0)?;
                let f = &w.front;
                let step = crate::front::FrontParams::of(w).step;
                match id {
                    Q_FL_SECURE => Val::Bool(f.secure(a)),
                    Q_FL_SECURE_WAY => Val::Bool(f.secure_way(a, self.pt(args.get(1))?, step)),
                    Q_FL_LAST_SECURE => point(f.last_secure(a, self.pt(args.get(1))?, step)),
                    Q_FL_HAVEN => f.haven(a).map_or(Val::None, point),
                    Q_FL_TOWER => Val::Bool(w.front_tower(a)),
                    Q_FL_WHY => num(f.why_at(a) as f64),
                    _ => Val::Bool(w.front_lost_job(a, self.pt(args.get(1))?)),
                }
            }
            // the dead zone (deadzone.rs). A point that is none gives none; before its first computation, off the map
            // and with bar.dz at 0 every place is clear, no edge and no detour.
            Q_DZ_HOT | Q_DZ_WAY_CLEAR | Q_DZ_LAST_CLEAR | Q_DZ_EDGE | Q_DZ_DETOUR | Q_DZ_WHY => {
                let two = matches!(
                    id,
                    Q_DZ_WAY_CLEAR | Q_DZ_LAST_CLEAR | Q_DZ_EDGE | Q_DZ_DETOUR
                );
                if matches!(a0, Some(Val::None)) || (two && matches!(args.get(1), Some(Val::None)))
                {
                    return Ok(Val::None);
                }
                let a = self.pt(a0)?;
                let d = &w.deadzone;
                let step = crate::deadzone::DzParams::of(w).step;
                match id {
                    Q_DZ_HOT => Val::Bool(d.hot(a)),
                    Q_DZ_WHY => num(d.why_at(a) as f64),
                    Q_DZ_WAY_CLEAR => Val::Bool(d.way_clear(a, self.pt(args.get(1))?, step)),
                    Q_DZ_LAST_CLEAR => point(d.last_clear(a, self.pt(args.get(1))?, step)),
                    Q_DZ_EDGE => d.edge(a, self.pt(args.get(1))?).map_or(Val::None, point),
                    _ => d
                        .detour(a, self.pt(args.get(1))?, step)
                        .map_or(Val::None, point),
                }
            }
            // the terrain (terrain.rs, World::terrain). A point that is none gives none; before the terrain came every
            // place is reachable and every line of fire clear.
            Q_GROUND_HEIGHT => {
                if any_none(args, 0, 1) {
                    return Ok(Val::None);
                }
                let p = self.pt(a0)?;
                w.terrain
                    .height(p.0 as f64, p.1 as f64)
                    .map_or(Val::None, num)
            }
            Q_REACHABLE | Q_REACHABLE_NEAR | Q_MOVE_AREA => self.q_reach(id, args)?,
            Q_FIRE_SHARE | Q_FIRE_CLEAR | Q_FIRE_PLACE => self.q_fire(id, args)?,
            // the low arc over the ground.
            Q_ARC_CLEAR => {
                if any_none(args, 1, 2) {
                    return Ok(Val::None);
                }
                let t = self.ty(a0)?;
                let a = self.pt(args.get(1))?;
                let b = self.pt(args.get(2))?;
                Val::Bool(
                    arc_shot(w, t)
                        .and_then(|s| w.terrain.arc_clear(t, a, b, s))
                        .unwrap_or(true),
                )
            }
            Q_ARC_SITE => self.q_arc_site(args)?,
            // Our units' fire (World::fire_log). Never: 1,000,000 s. xp_of(U) is the summed xp of its fire records, in
            // the thousandths (num, like shots' count).
            Q_SHOTS | Q_FIRED_S | Q_DEALT_S | Q_XP_OF => {
                let u = self.own(a0)?;
                let m = w.fire_log.get(&u.id);
                if id == Q_SHOTS {
                    Val::Num(m.map_or(0, |m| m.shots) * MILLI)
                } else if id == Q_XP_OF {
                    num(m.map_or(0.0, |m| m.xp))
                } else {
                    let f = m.map_or(0, |m| {
                        if id == Q_FIRED_S {
                            m.last_shot
                        } else {
                            m.last_dealt
                        }
                    });
                    num(if f <= 0 { NEVER_S } else { w.since_s(f) })
                }
            }
            Q_FOCUS_DAMAGE => match a0 {
                Some(Val::Ent(ENEMY, id)) => num(w.focus_damage.get(id).copied().unwrap_or(0.0)),
                Some(Val::None) => num(0.0),
                other => return Err(format!("an enemy was expected, not {other:?}")),
            },
            // in_view(E): the newest message lists the enemy with its type.
            Q_IN_VIEW => match a0 {
                Some(Val::Ent(ENEMY, id)) => Val::Bool(
                    w.enemies
                        .get(id)
                        .is_some_and(|m| m.typed_frame == w.frame && m.typed_frame > 0),
                ),
                other => return Err(format!("an enemy was expected, not {other:?}")),
            },
            // The enemy projectiles of the last message (with micro_projectiles).
            Q_PROJECTILES_NEAR => {
                let p = self.pt(a0)?;
                let r = milli_arg(args, 1, "a distance")?;
                ent_set(
                    PROJECTILE,
                    w.projectiles
                        .values()
                        .filter(|q| within_milli(p, (q.x.round() as i64, q.z.round() as i64), r))
                        .map(|q| q.id),
                )
            }
            Q_PROJECTILE_SPEED | Q_PROJECTILE_TRACKS | Q_PROJECTILE_BEAM | Q_PROJECTILE_AOE => {
                let q = self.projectile(a0)?;
                match id {
                    Q_PROJECTILE_SPEED => num(q.speed),
                    Q_PROJECTILE_TRACKS => Val::Bool(q.tracks),
                    Q_PROJECTILE_BEAM => Val::Bool(q.beam),
                    _ => num(q.aoe),
                }
            }
            Q_PASS_S | Q_PASS_MISS | Q_DODGE_TO | Q_PASSES_WITHIN => self.q_pass(id, args)?,
            Q_MICRO_UNITS | Q_REPAIRERS => ent_set(
                OWN,
                w.units
                    .values()
                    .filter(|u| {
                        // (a unit dying is listed a while with its health at or under 0)
                        u.done
                            && u.hp > 0.0
                            && if id == Q_MICRO_UNITS {
                                w.is_micro_unit(u)
                            } else {
                                w.is_repairer(u)
                            }
                    })
                    .map(|u| u.id),
            ),
            Q_MY_TASK | Q_TASK_OF_UNIT | Q_TASK_UNITS | Q_TASK_VALUE | Q_TASK_POWER
            | Q_TASK_CENTRE | Q_TASK_GATHERED | Q_TASK_SPREAD | Q_TASK_LOST | Q_TASK_PEAK
            | Q_TASK_AGE_S | Q_TASK_LENT | Q_ORDERED_TO | Q_TASK_GATHERED_S | Q_TASK_JOINED_S
            | Q_TASK_JOINED_BY | Q_RESCUED | Q_JOINED_AT | Q_TASK_LOST_LEFT => {
                self.q_task(id, args)?
            }
            _ => return Err(format!("no query {id}")),
        })
    }

    /// The walk reads (`walk_dist`, `walk_toward`, `walk_enter`, `walk_clear`; terrain.rs). A point that is none gives none. A flying type walks straight (`dist`,
    /// `toward`, the second point); one of a class the terrain does not name, or without terrain, likewise; one
    /// that does not move, none. Otherwise the class's distance field decides. The source side is taken within
    /// `bar.reach_snap_unit_elmos` (160), at `bar.reach_snap_unit_share` (0.01) of the class's largest area.
    fn q_walk(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let t = self.ty(a0)?;
        let last = matches!(id, Q_WALK_ENTER | Q_WALK_TOWARD);
        if any_none(args, 1, 2) || (last && any_none(args, 3, 1)) {
            return Ok(Val::None);
        }
        let a = self.pt(args.get(1))?;
        let b = self.pt(args.get(2))?;
        let af = (a.0 as f64, a.1 as f64);
        let bf = (b.0 as f64, b.1 as f64);
        let snap = Snap::of(w);
        let mob = w.mobility_known(t);
        Ok(match id {
            Q_WALK_DIST => match mob {
                Mobility::Air | Mobility::Unknown => Val::Num(dist_milli(a, b)),
                Mobility::Fixed => Val::None,
                Mobility::Class(c) => w.terrain.walk_dist(&c, af, bf, snap).map_or(Val::None, num),
            },
            Q_WALK_TOWARD => {
                let d_milli = milli_arg(args, 3, "a distance")?;
                match mob {
                    Mobility::Air | Mobility::Unknown => point(toward(a, b, d_milli, w.map)),
                    Mobility::Fixed => Val::None,
                    Mobility::Class(c) => {
                        let d = d_milli as f64 / MILLI as f64;
                        w.terrain
                            .walk_toward(&c, af, bf, d, snap)
                            .map_or(Val::None, place)
                    }
                }
            }
            Q_WALK_CLEAR => {
                // walk_clear(T, A, B, C, L, H): the clearance, the lane and its half-width.
                if any_none(args, 3, 3) {
                    return Ok(Val::None);
                }
                let ask = crate::terrain::Clear {
                    clearance: elmos_arg(args, 3)?,
                    lane: elmos_arg(args, 4)?,
                    half: elmos_arg(args, 5)?,
                    ahead: w.bar_param("bar.wl_ahead_elmos", 600.0),
                    think: w.gen,
                };
                match mob {
                    Mobility::Air | Mobility::Unknown => point(b),
                    Mobility::Fixed => Val::None,
                    Mobility::Class(c) => {
                        let before = crate::terrain::wants();
                        let (x, z) = w.terrain.walk_clear(&c, af, bf, ask, snap);
                        if crate::terrain::wants() != before {
                            dep_mark(DEP_WAY);
                        }
                        place((x, z))
                    }
                }
            }
            _ => {
                // walk_enter(T, A, B, L): T's shore on L's ground containing B.
                let t2 = self.ty(args.get(3))?;
                let mob2 = w.mobility_known(t2);
                match (mob, mob2) {
                    (Mobility::Fixed, _) | (_, Mobility::Fixed) => Val::None,
                    (Mobility::Air | Mobility::Unknown, _) => point(b),
                    (Mobility::Class(c), Mobility::Air | Mobility::Unknown) => {
                        // Every place is in the second type's area: the way's first place is A, where T can
                        // reach B at all.
                        if w.terrain.walk_dist(&c, af, bf, snap).is_some() {
                            point(a)
                        } else {
                            Val::None
                        }
                    }
                    (Mobility::Class(c1), Mobility::Class(c2)) => w
                        .terrain
                        .walk_enter(&c1, af, bf, &c2, snap)
                        .map_or(Val::None, place),
                }
            }
        })
    }

    /// `build_place` and `area_point`: the nearest lattice place where a building may stand by its water depths and the slope (terrain.rs), and
    /// the cell of a place's movement area nearest another place. A point that is none gives none. Without
    /// terrain build_place answers its point and area_point the second point; one that does not move has no area
    /// point; a type that flies, whose area is everywhere, names the second point.
    fn q_place(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let t = self.ty(a0)?;
        let r_index = if id == Q_BUILD_PLACE { 2 } else { 3 };
        if any_none(args, 1, 2) || any_none(args, r_index, 1) {
            return Ok(Val::None);
        }
        let a = self.pt(args.get(1))?;
        let af = (a.0 as f64, a.1 as f64);
        let r_milli = milli_arg(args, r_index, "a distance")?;
        let r = r_milli as f64 / MILLI as f64;
        Ok(match id {
            Q_BUILD_PLACE => {
                if !w.terrain.known() {
                    point(a)
                } else {
                    let step = w.bar_param("bar.fire_place_step_elmos", 32.0);
                    let rule = BuildRule::of(w, &w.types[t].def, step);
                    w.terrain.build_place(af, r, rule).map_or(Val::None, point)
                }
            }
            _ => {
                let b = self.pt(args.get(2))?;
                let bf = (b.0 as f64, b.1 as f64);
                let mob = w.mobility_known(t);
                match mob {
                    Mobility::Air | Mobility::Unknown => point(b),
                    Mobility::Fixed => Val::None,
                    Mobility::Class(c) => {
                        let snap = Snap::of(w).elmos;
                        w.terrain
                            .area_point(&c, af, bf, r, snap)
                            .map_or(Val::None, place)
                    }
                }
            }
        })
    }

    /// What a request on the board says.
    fn q_request(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let r = match a0 {
            Some(Val::Ent(REQUEST, i)) => match w.board.requests.get(&(*i as u32)) {
                Some(r) => r,
                None => return Ok(Val::None),
            },
            Some(Val::None) | None => return Ok(Val::None),
            other => return Err(format!("a request was expected, not {other:?}")),
        };
        let name_of = |v: Option<&Val>| -> Option<&str> {
            match v {
                Some(Val::Ent(ENUM_KIND, i)) => self.enums.names.get(i).map(String::as_str),
                _ => None,
            }
        };
        Ok(match id {
            Q_REQUEST_NEED => Val::Num(r.assets.iter().map(|(v, _)| *v).sum()),
            Q_REQUEST_PLACE => match &r.key {
                Val::Ent(POINT, _) => r.key.clone(),
                Val::Ent(ENEMY, e) => w.enemies.get(e).map_or(Val::None, |m| point((m.x, m.z))),
                Val::Ent(SQUAD, s) => w
                    .squad_record(*s)
                    .and_then(|q| {
                        let ids: Vec<i64> = q
                            .units
                            .iter()
                            .copied()
                            .filter(|u| w.units.contains_key(u))
                            .collect();
                        w.centre(&ids)
                    })
                    .map_or(Val::None, point),
                Val::Ent(OWN, u) => w.units.get(u).map_or(Val::None, |x| point((x.x, x.z))),
                _ => Val::None,
            },
            Q_REQUEST_FITS => {
                let u = self.own(args.get(1))?;
                let class = w.types[u.ty].class.name();
                Val::Bool(
                    r.assets.is_empty()
                        || r.assets.iter().any(|(_, k)| k == "own_unit" || k == class),
                )
            }
            Q_REQUEST_OPTION => Val::Bool(name_of(args.get(1)) == Some(r.option.as_str())),
            Q_REQUEST_ASKS => {
                let a = name_of(args.get(1)).unwrap_or_default();
                Val::Bool(
                    r.ask_kinds
                        .iter()
                        .any(|k| a.strip_prefix("rq_") == Some(*k)),
                )
            }
            Q_REQUEST_AGE_S => num((w.now - r.made).max(0) as f64),
            Q_REQUEST_UNITS => {
                let o = &w.owners;
                set(o
                    .of
                    .iter()
                    .filter(|(u, c)| {
                        w.units.contains_key(u)
                            && c.live(o.now, o.think)
                            && c.holder.as_ref().is_some_and(|h| h.inst == Some(r.from))
                    })
                    .map(|(u, _)| Val::Ent(OWN, *u))
                    .collect())
            }
            Q_REQUEST_ENEMY | Q_REQUEST_POINT | Q_REQUEST_SQUAD => {
                let kind = match id {
                    Q_REQUEST_ENEMY => ENEMY,
                    Q_REQUEST_POINT => POINT,
                    _ => SQUAD,
                };
                match &r.key {
                    k @ Val::Ent(x, _) if *x == kind => k.clone(),
                    _ => Val::None,
                }
            }
            Q_REQUEST_VERDICT => self.enum_val(r.verdict.name()),
            _ => Val::Bool(r.choice.is_some() && name_of(args.get(1)) == r.choice.as_deref()),
        })
    }

    /// The evaluating instance's own requests, proposals and plan.
    fn q_proposal(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let Some((_, Some(inst))) = EVAL_AT.with(|c| c.get()) else {
            return Ok(match id {
                Q_MY_REQUEST => Val::None,
                _ => Val::Bool(false),
            });
        };
        let name = match a0 {
            Some(Val::Ent(ENUM_KIND, i)) => self.enums.names.get(i).cloned(),
            _ => None,
        }
        .unwrap_or_default();
        Ok(match id {
            Q_MY_REQUEST => w
                .board
                .latest(inst, &name)
                .map_or(Val::None, |r| Val::Ent(REQUEST, r as i64)),
            Q_PROPOSED => Val::Bool(
                w.board
                    .proposals
                    .get(&inst)
                    .is_some_and(|p| p.options.iter().any(|(n, own)| *own && *n == name)),
            ),
            Q_PROPOSAL_FIRST => Val::Bool(
                w.board
                    .proposals
                    .get(&inst)
                    .and_then(|p| p.options.iter().find(|(_, own)| *own))
                    .is_some_and(|(n, _)| *n == name),
            ),
            _ => Val::Bool(
                w.board
                    .plans
                    .get(&inst)
                    .is_some_and(|p| p.split('(').next().unwrap_or_default().trim() == name),
            ),
        })
    }

    /// `reachable`, `reachable_near` and `move_area`.
    fn q_reach(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let t = self.ty(a0)?;
        let points = if id == Q_MOVE_AREA { 1 } else { 2 };
        if any_none(args, 1, points) {
            return Ok(Val::None);
        }
        let a = self.pt(args.get(1))?;
        let af = (a.0 as f64, a.1 as f64);
        // `reachable` and `reachable_near` take their source side within the wider `bar.reach_snap_unit_elmos`
        // (160), at `bar.reach_snap_unit_share` (0.01) of the class's largest area; `move_area` names the place
        // as it is, with `snap.elmos` alone (it is the destination's read, not a unit's own place).
        let snap = Snap::of(w);
        let mob = w.mobility_known(t);
        Ok(if id == Q_MOVE_AREA {
            num(match mob {
                Mobility::Air | Mobility::Unknown => 1.0,
                Mobility::Fixed => 0.0,
                Mobility::Class(c) => w.terrain.area_rank(&c, af, snap.elmos).unwrap_or(1) as f64,
            })
        } else {
            let b = self.pt(args.get(2))?;
            let bf = (b.0 as f64, b.1 as f64);
            let r = if id == Q_REACHABLE_NEAR {
                elmos_arg(args, 3)?
            } else {
                0.0
            };
            Val::Bool(match mob {
                Mobility::Air | Mobility::Unknown => true,
                Mobility::Fixed => false,
                Mobility::Class(c) if id == Q_REACHABLE => {
                    w.terrain.reachable(&c, af, bf, snap).unwrap_or(true)
                }
                Mobility::Class(c) => w
                    .terrain
                    .reachable_near(&c, af, bf, r, snap)
                    .unwrap_or(true),
            })
        })
    }

    /// `fire_share`, `fire_clear` and `fire_place`.
    fn q_fire(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        let t = self.ty(a0)?;
        let points = if id == Q_FIRE_CLEAR { 2 } else { 1 };
        if any_none(args, 1, points) {
            return Ok(Val::None);
        }
        let d = &w.types[t].def;
        let aim = Aim {
            range: d.ground_range,
            muzzle: d.height * w.bar_param("bar.fire_muzzle_share", 0.8),
            aim: w.bar_param("bar.fire_aim_elmos", 16.0),
        };
        let a = self.pt(args.get(1))?;
        let af = (a.0 as f64, a.1 as f64);
        Ok(match id {
            Q_FIRE_SHARE => num(if d.ground_range <= 0.0 {
                0.0
            } else {
                w.terrain.fire_share(af, aim).unwrap_or(1.0)
            }),
            Q_FIRE_CLEAR => {
                let b = self.pt(args.get(2))?;
                Val::Bool(
                    w.terrain
                        .line_clear(af, aim.muzzle, (b.0 as f64, b.1 as f64), aim.aim)
                        .unwrap_or(true),
                )
            }
            _ => {
                let r = elmos_arg(args, 2)?;
                let rule = PlaceRule {
                    step: w.bar_param("bar.fire_place_step_elmos", 32.0),
                    max_slope: w.bar_param("bar.fire_place_slope", 0.3),
                    tol: w.bar_param("bar.fire_place_tol", 0.05),
                    water: d.water,
                };
                if d.ground_range <= 0.0 {
                    point(a)
                } else {
                    point(w.terrain.fire_place(af, r, aim, rule).unwrap_or(a))
                }
            }
        })
    }

    /// `arc_site`.
    fn q_arc_site(&self, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        if any_none(args, 2, 4) {
            return Ok(Val::None);
        }
        let t = self.ty(a0)?;
        let builder = self.ty(args.get(1))?;
        let from = self.pt(args.get(2))?;
        let p = self.pt(args.get(3))?;
        let r = elmos_arg(args, 4)?;
        let target = self.pt(args.get(5))?;
        let Some(shot) = arc_shot(w, t) else {
            return Ok(Val::None);
        };
        let area = match w.mobility(builder) {
            Mobility::Fixed => return Ok(Val::None),
            Mobility::Air | Mobility::Unknown => None,
            Mobility::Class(c) => {
                let Some(areas) = w.terrain.areas(&c) else {
                    return Ok(Val::None);
                };
                let snap = Snap::of(w).elmos;
                let label = w
                    .terrain
                    .area_at(&areas, from.0 as f64, from.1 as f64, snap);
                if label == 0 {
                    return Ok(Val::None);
                }
                Some((c, label))
            }
        };
        let rule = SiteRule {
            step: w.bar_param("bar.arc_site_step_elmos", 64.0),
            max_slope: w.bar_param("bar.arc_site_slope", 0.1),
            range: w.types[t].def.ground_range,
            area,
        };
        Ok(w.terrain
            .arc_site(t, p, r, target, shot, &rule)
            .map_or(Val::None, point))
    }

    /// How an enemy's projectile passes one of our units, and the step out of its way.
    fn q_pass(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        // dodge_to(unit, projectile, d); the others (projectile, unit, ...)
        let (pa, ua) = if id == Q_DODGE_TO { (1, 0) } else { (0, 1) };
        let q = self.projectile(args.get(pa))?;
        let u = self.own(args.get(ua))?;
        let (ux, uz) = (u.x as f64, u.z as f64);
        let vv = q.vx * q.vx + q.vz * q.vz;
        if vv <= 0.0 {
            return Ok(if id == Q_PASSES_WITHIN {
                Val::Bool(false)
            } else {
                Val::None
            });
        }
        let t = ((ux - q.x) * q.vx + (uz - q.z) * q.vz) / vv;
        let (cx, cz) = (q.x + q.vx * t, q.z + q.vz * t);
        Ok(match id {
            Q_PASS_S => num(t),
            Q_PASSES_WITHIN => {
                let n = milli_arg(args, 2, "a number of seconds")? as f64 / MILLI as f64;
                Val::Bool(t > 0.0 && t <= n)
            }
            Q_PASS_MISS => num(((cx - ux).powi(2) + (cz - uz).powi(2)).sqrt()),
            _ => {
                let d = elmos_arg(args, 2)?;
                let l = vv.sqrt();
                let (mut nx, mut nz) = (-q.vz / l, q.vx / l);
                if (ux - cx) * nx + (uz - cz) * nz < 0.0 {
                    (nx, nz) = (-nx, -nz);
                }
                let (mx, mz) = (w.map.0 as f64, w.map.1 as f64);
                let x = (ux + nx * d).clamp(32.0, (mx - 32.0).max(32.0));
                let z = (uz + nz * d).clamp(32.0, (mz - 32.0).max(32.0));
                place((x, z))
            }
        })
    }

    /// The task queries (tasks.tacl; tasks.rs): a task that is none answers the empty ones (none, an empty set, 0, false).
    fn q_task(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        let w = self.w;
        let a0 = args.first();
        // `rescued(U)`: a rescuing form's claim holds U (its live entry is a rescue, owners.rs `Owner::rescue`)
        if id == Q_RESCUED {
            let u = self.own(a0)?.id;
            let o = &w.owners;
            return Ok(Val::Bool(
                o.claim_of(u, o.now, o.think).is_some_and(|c| c.rescue),
            ));
        }
        if id == Q_MY_TASK {
            let at = EVAL_AT.with(|c| c.get());
            return Ok(match at {
                Some((li, Some(inst))) if w.tasks.loops.contains_key(&li) => {
                    Val::Ent(TASK, inst as i64)
                }
                _ => Val::None,
            });
        }
        if id == Q_TASK_OF_UNIT {
            let task = self.task_of(self.own(a0)?.id);
            return Ok(task.map_or(Val::None, |i| Val::Ent(TASK, i as i64)));
        }
        // `task_joined_s`/`task_joined_by`: the unit's task by `task_of_unit`'s rule, then its entry in that
        // task's `joined` (kept with its `join` line). `joined_at(U)`: the place kept with U's `join` in its
        // task (none: in no task)
        if id == Q_TASK_JOINED_S || id == Q_TASK_JOINED_BY || id == Q_JOINED_AT {
            let u = self.own(a0)?.id;
            let jid = self.task_of(u);
            if id == Q_JOINED_AT {
                return Ok(jid
                    .and_then(|j| w.tasks.insts.get(&j))
                    .and_then(|ji| ji.joined_at.get(&u))
                    .cloned()
                    .unwrap_or(Val::None));
            }
            let entry = jid
                .and_then(|j| w.tasks.insts.get(&j))
                .and_then(|ji| ji.joined.get(&u));
            return Ok(match (id, entry) {
                (Q_TASK_JOINED_S, Some((since, _))) => num((w.now - *since).max(0) as f64),
                (Q_TASK_JOINED_BY, Some((_, via))) => {
                    w.tasks.via_values.get(via).cloned().unwrap_or(Val::None)
                }
                _ => Val::None,
            });
        }
        let Some(jid) = self.task_id(a0)? else {
            return Ok(match id {
                Q_TASK_UNITS => set(Vec::new()),
                Q_TASK_CENTRE | Q_TASK_AGE_S | Q_TASK_GATHERED_S => Val::None,
                Q_TASK_GATHERED => Val::Bool(false),
                _ => Val::Num(0),
            });
        };
        let finished = || self.task_members(jid, true);
        Ok(match id {
            Q_TASK_UNITS => ent_set(OWN, self.task_members(jid, false)),
            Q_TASK_VALUE => num(self.task_metal(&finished())),
            Q_TASK_POWER => num(finished()
                .iter()
                .filter_map(|i| w.units.get(i))
                .map(|u| w.unit_power(u))
                .sum()),
            Q_TASK_CENTRE => w.median(&finished()).map_or(Val::None, point),
            Q_TASK_GATHERED => {
                let ids = finished();
                let total = self.task_metal(&ids);
                let r = milli_arg(args, 1, "a distance")?;
                let share = args.get(2).and_then(Val::num).unwrap_or(MILLI) as f64 / MILLI as f64;
                let gathered = match w.median(&ids) {
                    Some(c) if total > 0.0 => {
                        ids.iter()
                            .filter(|&&i| {
                                w.units
                                    .get(&i)
                                    .is_some_and(|u| within_milli(c, (u.x, u.z), r))
                            })
                            .map(|i| self.task_metal(&[*i]))
                            .sum::<f64>()
                            >= share * total - 1e-9
                    }
                    _ => false,
                };
                Val::Bool(gathered)
            }
            Q_TASK_SPREAD => {
                let ids = finished();
                let spread = w.median(&ids).map_or(0, |c| {
                    ids.iter()
                        .filter_map(|i| w.units.get(i))
                        .map(|u| dist_milli(c, (u.x, u.z)))
                        .max()
                        .unwrap_or(0)
                });
                Val::Num(spread)
            }
            Q_TASK_LOST => Val::Num(w.tasks.insts.get(&jid).map_or(0, |ji| ji.lost)),
            // those that died within W seconds of a micro hold taking them out
            Q_TASK_LOST_LEFT => {
                let within = milli_arg(args, 1, "a number of seconds")?;
                Val::Num(w.tasks.died_left.get(&jid).map_or(0, |v| {
                    v.iter()
                        .filter(|(after, _)| after * MILLI <= within)
                        .map(|(_, cost)| *cost)
                        .sum()
                }))
            }
            Q_TASK_PEAK => Val::Num(w.tasks.insts.get(&jid).map_or(0, |ji| ji.peak)),
            Q_TASK_AGE_S => w
                .tasks
                .insts
                .get(&jid)
                .map_or(Val::None, |ji| num((w.now - ji.started).max(0) as f64)),
            // `task_gathered_s`: seconds since through (none: not yet, or a `together` with no gathering phase,
            // whose `through` stays none).
            Q_TASK_GATHERED_S => w
                .tasks
                .insts
                .get(&jid)
                .and_then(|ji| ji.through)
                .map_or(Val::None, |at| num((w.now - at).max(0) as f64)),
            Q_TASK_LENT => num(w.tasks.lent.values().filter(|&&j| j == jid).count() as f64),
            _ => {
                // Q_ORDERED_TO: the builds `to:` the task not yet linked.
                let ty = match args.get(1) {
                    Some(Val::Ent(TYPE, t)) => Some(*t as usize),
                    Some(Val::None) | None => None,
                    other => return Err(format!("a unit type was expected, not {other:?}")),
                };
                num(w
                    .tasks
                    .builds
                    .values()
                    .flat_map(|v| v.iter())
                    .filter(|b| b.inst == jid && ty.is_none_or(|t| b.ty == t))
                    .count() as f64)
            }
        })
    }
}

/// (the `prof` feature) A binding query's name by its id, for the time profile.
#[cfg(feature = "prof")]
pub fn query_name(id: u16) -> &'static str {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let n = QUERIES
            .iter()
            .map(|(_, i)| *i as usize + 1)
            .max()
            .unwrap_or(0);
        let mut v = vec!["?"; n];
        for (name, i) in QUERIES {
            v[*i as usize] = name;
        }
        v
    });
    names.get(id as usize).copied().unwrap_or("?")
}

/// The binding queries whose answers read state that changes within a think besides the world as taken in and the
/// marks: the owner table's claims, the groups, the units' queues and last steps, the pending builds and the micro
/// holds. A recording (`dep_begin`) notes them as the state class.
const STATE_READS: &[u16] = &[
    // its answer hangs on the maps made (one a think, none beside other frames)
    Q_WALK_CLEAR,
    Q_ORDERED,
    Q_OWNER_OF,
    Q_OWNER_PRIORITY,
    Q_FREE,
    Q_FREE_FOR,
    Q_OWNED_BY,
    Q_OWNED_S,
    Q_GROUP_OF,
    Q_GROUP_ATTACHED,
    Q_GROUP_PARENT,
    Q_GROUP_PRIORITY,
    Q_SQUADS,
    Q_SQUADS_WITH,
    Q_SQUAD_UNITS,
    Q_SQUAD_OF,
    Q_SQUAD_MISSION_OF,
    Q_SQUAD_MISSION_S,
    Q_SQUAD_POWER,
    Q_SQUAD_CENTRE,
    Q_QUEUED_BUILDS,
    Q_QUEUE_END,
    Q_QUEUED_AT,
    Q_CURRENT_COMMAND,
    Q_COMMAND_AT,
    Q_COMMAND_UNIT,
    Q_COMMAND_TYPE,
    Q_QUEUE_OF,
    Q_QUEUED,
    Q_LAST_STEP_S,
    Q_LAST_STEP,
    Q_NOTED,
    Q_NOTED_S,
    Q_MODEL_POSTURE,
    Q_MODEL_GOAL,
    Q_HELD_BY_CHILD,
    Q_GRANTED,
    Q_HELD_HERE,
    Q_REQUESTS,
    Q_REQUEST_NEED,
    Q_REQUEST_PLACE,
    Q_REQUEST_FITS,
    Q_REQUEST_OPTION,
    Q_REQUEST_ASKS,
    Q_REQUEST_AGE_S,
    Q_REQUEST_UNITS,
    Q_REQUEST_ENEMY,
    Q_REQUEST_POINT,
    Q_REQUEST_SQUAD,
    Q_MY_REQUEST,
    Q_REQUEST_VERDICT,
    Q_REQUEST_CHOICE,
    Q_PROPOSED,
    Q_PROPOSAL_FIRST,
    Q_PLAN_IS,
    // The task queries (tasks.tacl): the store and the grants they read.
    Q_MY_TASK,
    Q_TASK_OF_UNIT,
    Q_TASK_UNITS,
    Q_TASK_VALUE,
    Q_TASK_POWER,
    Q_TASK_CENTRE,
    Q_TASK_GATHERED,
    Q_TASK_SPREAD,
    Q_TASK_LOST,
    Q_TASK_LOST_LEFT,
    Q_TASK_PEAK,
    Q_TASK_AGE_S,
    Q_TASK_LENT,
    Q_ORDERED_TO,
    Q_TASK_GATHERED_S,
    Q_TASK_JOINED_S,
    Q_TASK_JOINED_BY,
    // the rescue's entry, and the join place kept with a member
    Q_RESCUED,
    Q_JOINED_AT,
];

/// The binding queries that answer for the evaluating form (EVAL_AT: the grants', the requests' addressee, the
/// instance's own request, proposal and plan) or read the handovers' board, which the assess changes between one
/// instance and the next without a counter: a recording notes them as the form class (`DEP_FORM`), so an instance's
/// frame neither reads another frame's value of a query reading one nor keeps its own.
const FORM_READS: &[u16] = &[
    Q_HELD_BY_CHILD,
    Q_GRANTED,
    Q_HELD_HERE,
    Q_REQUESTS,
    Q_REQUEST_NEED,
    Q_REQUEST_PLACE,
    Q_REQUEST_FITS,
    Q_REQUEST_OPTION,
    Q_REQUEST_ASKS,
    Q_REQUEST_AGE_S,
    Q_REQUEST_UNITS,
    Q_REQUEST_ENEMY,
    Q_REQUEST_POINT,
    Q_REQUEST_SQUAD,
    Q_MY_REQUEST,
    Q_REQUEST_VERDICT,
    Q_REQUEST_CHOICE,
    Q_PROPOSED,
    Q_PROPOSAL_FIRST,
    Q_PLAN_IS,
    // `my_task` answers for the evaluating form's task (EVAL_AT).
    Q_MY_TASK,
];

/// The dependency classes a binding query reads (`STATE_READS` and `FORM_READS` above): the assess and due phases'
/// parallel frames note them (runtime's `TrackHost`) to tell a frame that read the state the phase's own writes change
/// between frames, which must then run in order.
pub fn read_class(id: u16) -> u8 {
    let mut m = 0u8;
    if STATE_READS.contains(&id) {
        m |= taclang::compile::DEP_STATE;
    }
    if FORM_READS.contains(&id) {
        m |= taclang::compile::DEP_FORM;
    }
    m
}

/// Is this thread evaluating an instance's form, `continue while` or outcomes (`eval_at` with an instance)?
pub fn in_instance() -> bool {
    matches!(EVAL_AT.with(|c| c.get()), Some((_, Some(_))))
}

// The dependency recordings open on this thread: one mask per text-query evaluation a versioned think cache is
// computing, noting every class its reads touch (a read inside a nested query is noted in every open recording, so no
// union on close is needed).
thread_local! {
    static DEP_STACK: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    /// How many recordings are open on this thread: with none open (most reads) `dep_mark` is a counter's look, not a
    /// lock's.
    static DEP_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// (tests only) The binding queries this thread read, by id: the tests count a query's evaluations through them
    /// (`perf_tests.rs`).
    pub static TEST_READS: std::cell::RefCell<BTreeMap<u16, u64>> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn dep_mark(bit: u8) {
    if DEP_DEPTH.with(|d| d.get()) == 0 {
        return;
    }
    DEP_STACK.with(|s| {
        for f in s.borrow_mut().iter_mut() {
            *f |= bit;
        }
    });
}

fn dep_begin() {
    DEP_DEPTH.with(|d| d.set(d.get() + 1));
    DEP_STACK.with(|s| s.borrow_mut().push(0));
}

fn dep_end() -> u8 {
    DEP_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    DEP_STACK.with(|s| s.borrow_mut().pop().unwrap_or(taclang::compile::DEP_ALL))
}

impl Host for Ctx<'_> {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        // (the binding queries are timed only with TACL_BAR_PROF_BINDING set: there are 50,000-90,000 a think)
        #[cfg(feature = "prof")]
        let _prof = {
            static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            ON.get_or_init(|| std::env::var_os("TACL_BAR_PROF_BINDING").is_some())
                .then(|| taclang::prof::Scope::new(b'b', query_name(id)))
        };
        // (the lists looked at only while a recording is open, as `dep_mark` marks only then)
        if DEP_DEPTH.with(|d| d.get()) > 0 {
            if STATE_READS.contains(&id) {
                dep_mark(taclang::compile::DEP_STATE);
            }
            if FORM_READS.contains(&id) {
                dep_mark(taclang::compile::DEP_FORM);
            }
        }
        #[cfg(test)]
        TEST_READS.with(|r| *r.borrow_mut().entry(id).or_insert(0) += 1);
        self.query_body(id, args)
    }

    /// An instance's frame (`binding::in_instance`): it shares the think cache only in the values that read none of
    /// `FORM_READS`.
    fn instance_frame(&self) -> bool {
        in_instance()
    }

    /// The draws' seed: the run's seed and our team, hashed (so the two players of a game draw apart).
    fn seed(&self) -> Option<u64> {
        Some(draw_seed(self.w.seed, self.w.team))
    }

    /// The think's draw state (the world's, begun at every think).
    fn draws(&self) -> Option<&taclang::compile::DrawState> {
        Some(&self.w.draws)
    }

    /// `since(F(args))`: the time since the newest mark of the fact started (thousandths of a step); never marked:
    /// none.
    fn fact_since(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        dep_mark(taclang::compile::DEP_FACTS);
        Ok(self
            .facts
            .since(id, args, self.w.now)
            .map_or(Val::None, |t| Val::Num(t * MILLI)))
    }

    fn field(&self, obj: &Val, id: u16) -> Result<Val, String> {
        let w = self.w;
        Ok(match id {
            F_IDLE | F_DONE => {
                let u = self.own(Some(obj))?;
                Val::Bool(if id == F_IDLE { u.idle } else { u.done })
            }
            _ => {
                let d = &w.types[self.ty(Some(obj))?].def;
                match id {
                    F_COST => num(d.metal),
                    F_ENERGY_COST => num(d.energy),
                    F_TYPE_HP => num(d.max_hp),
                    F_SPEED => num(d.speed),
                    F_RANGE => num(d.range),
                    F_GROUND => Val::Bool(d.ground_weapons > 0),
                    F_AIR => Val::Bool(d.air),
                    F_WATER => Val::Bool(d.water),
                    F_GEO => Val::Bool(d.geo),
                    F_DPS => num(d.dps),
                    F_GROUND_RANGE => num(d.ground_range),
                    F_AIR_RANGE => num(d.air_range),
                    F_WATER_RANGE => num(d.water_range),
                    F_WATER_DPS => num(d.water_dps),
                    F_BUILD_TIME => num(d.build_time),
                    F_BUILD_POWER => num(d.build_speed),
                    F_BUILD_RANGE => num(d.build_distance),
                    F_RELOAD_TIME => num(d.reload_time),
                    F_RADIUS => num(d.radius),
                    F_HALF_TURN => Kinds::builtin()
                        .half_turn
                        .get(&d.name)
                        .map_or(Val::None, |t| num(*t)),
                    // the water depths it may stand in (none where the bridge sent no limit).
                    F_MIN_WATER_DEPTH => d.min_water_depth.map_or(Val::None, num),
                    F_MAX_WATER_DEPTH => d.max_water_depth.map_or(Val::None, num),
                    // the bridge's sonar where it sent one, else the built-in table, else 0.
                    F_SONAR_RANGE => num(crate::water::Water::builtin().sonar_of(d)),
                    F_SHOT_SPEED => d.shot_speed.map_or(Val::None, num),
                    F_SIGHT => num(d.sight),
                    F_HEIGHT => num(d.height),
                    F_AIR_DPS => num(d.air_dps),
                    F_RADAR_RANGE => num(d.radar_range),
                    F_JAMMER_RANGE => num(d.jammer_range),
                    F_STEALTH => Val::Bool(d.stealth),
                    F_ENERGY_PER_SHOT => num(d.energy_per_shot),
                    F_CONVERTER_CAPACITY => num(d.converter_capacity),
                    // the bridge's value where it sent one, else the built-in table, else 0.
                    F_INTERCEPT_RANGE => num(crate::water::Nukes::builtin().intercept_range_of(d)),
                    F_NUKE_RADIUS => num(crate::water::Nukes::builtin().nuke_radius_of(d)),
                    _ => return Err(format!("no field {id}")),
                }
            }
        })
    }

    fn fact(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        dep_mark(taclang::compile::DEP_FACTS);
        Ok(Val::Bool(self.facts.holds(id, args, self.w.now)))
    }

    /// The marks' version and the state's: the owner table's, the groups' and the world's (queues, steps, pending
    /// builds, micro holds), each raised where that state changes.
    fn cache_versions(&self) -> Option<(u64, u64)> {
        // a decide form that does not see this think's allocation takes of a lower priority reads another owner table:
        // its class, far above any count, keeps their values apart
        Some((
            self.facts.version,
            self.w.owners.version
                + self.w.squads.version
                + self.w.state_version
                + self.w.tasks.version
                + self.w.terrain.way_epoch()
                + (self.w.tasks.reader_class(reader()) << 56),
        ))
    }

    fn dep_begin(&self) {
        dep_begin();
    }

    fn dep_end(&self) -> u8 {
        dep_end()
    }

    fn dep_note(&self, mask: u8) {
        if mask & DEP_WAY != 0 {
            crate::terrain::note_want();
        }
        dep_mark(mask);
    }

    fn now(&self) -> i64 {
        self.w.now
    }

    /// A kind named in a text (`stout`, `raider`, `repair_unit`): a unit kind is its type once the bridge sent its
    /// definition, every other kind itself (kinds.rs).
    fn kind_value(&self, name: &str) -> Result<Val, String> {
        Kinds::builtin()
            .get(name)
            .map(|i| self.kind_val(i))
            .ok_or(format!(
                "the kind `{name}` is not in the host's kinds table"
            ))
    }

    fn instance(&self, _goal: &str, _key: &Val) -> (bool, Option<i64>) {
        // This host keeps no running operations and no cooldowns: every instance is decided afresh each think.
        (false, None)
    }

    /// The task reads (`live`, `live_keys`, `ended_as`, `ended_s`, `started_s`, `last_started_s`, `task_of`,
    /// `instance_of`) from the store (`World::tasks`): a loop no task loop names answers the empty ones (a read of a
    /// loop that is no task is refused at load, so this is the host's own caution). Each read notes the state class
    /// (`DEP_STATE`).
    fn task(&self, read: TaskRead, loop_name: &str, key: Option<&Val>) -> Result<Val, String> {
        dep_mark(taclang::compile::DEP_STATE);
        let w = self.w;
        let tasks = &w.tasks;
        if read == TaskRead::Age {
            let at = EVAL_AT.with(|c| c.get());
            return Ok(match at {
                Some((_, Some(id))) => tasks
                    .insts
                    .get(&id)
                    .map_or(Val::None, |ji| num((w.now - ji.started).max(0) as f64)),
                _ => Val::None,
            });
        }
        if read == TaskRead::InstanceOf {
            return Ok(Val::Bool(match (key, tasks.by_name.get(loop_name)) {
                (Some(Val::Ent(TASK, id)), Some(li)) => tasks
                    .insts
                    .get(&(*id as u32))
                    .is_some_and(|ji| ji.li == *li),
                _ => false,
            }));
        }
        // `key_of(J, T)`: J's key where J is a running instance of T, else none
        if read == TaskRead::KeyOf {
            return Ok(match (key, tasks.by_name.get(loop_name)) {
                (Some(Val::Ent(TASK, id)), Some(li)) => tasks
                    .insts
                    .get(&(*id as u32))
                    .filter(|ji| ji.li == *li)
                    .map_or(Val::None, |ji| ji.key.clone()),
                _ => Val::None,
            });
        }
        let Some(li) = tasks.by_name.get(loop_name).copied() else {
            return Ok(match read {
                TaskRead::Live | TaskRead::EndedAs(_) => Val::Bool(false),
                TaskRead::LiveKeys => set(Vec::new()),
                _ => Val::None,
            });
        };
        let at_key = |k: &Val| (li, k.clone());
        Ok(match read {
            TaskRead::Live => Val::Bool(key.is_some_and(|k| tasks.live.contains_key(&at_key(k)))),
            TaskRead::LiveKeys => set(tasks
                .live
                .keys()
                .filter(|(l, _)| *l == li)
                .map(|(_, k)| k.clone())
                .collect()),
            TaskRead::TaskOf => {
                let id = match key {
                    Some(k) => tasks.live.get(&at_key(k)).copied(),
                    None => {
                        let mut ids = tasks
                            .live
                            .iter()
                            .filter(|((l, _), _)| *l == li)
                            .map(|(_, id)| *id);
                        match (ids.next(), ids.next()) {
                            (Some(one), None) => Some(one),
                            _ => None,
                        }
                    }
                };
                id.map_or(Val::None, |id| Val::Ent(TASK, id as i64))
            }
            TaskRead::EndedAs(outcome) => Val::Bool(
                key.is_some_and(|k| !tasks.live.contains_key(&at_key(k)))
                    && key.is_some_and(|k| {
                        tasks
                            .ended
                            .get(&at_key(k))
                            .is_some_and(|e| e.outcome == outcome)
                    }),
            ),
            TaskRead::EndedS => match key {
                Some(k) if !tasks.live.contains_key(&at_key(k)) => tasks
                    .ended
                    .get(&at_key(k))
                    .map_or(Val::None, |e| num((w.now - e.at).max(0) as f64)),
                _ => Val::None,
            },
            TaskRead::StartedS => match key {
                Some(k) => tasks
                    .live
                    .get(&at_key(k))
                    .and_then(|id| tasks.insts.get(id))
                    .map_or(Val::None, |ji| num((w.now - ji.started).max(0) as f64)),
                None => Val::None,
            },
            // `last_started_s(T, K)`: the running instance's start, else the last ended one's (`tasks.ended[(li,
            // K)].started`); none when none ever started.
            TaskRead::LastStartedS => match key {
                Some(k) => match tasks
                    .live
                    .get(&at_key(k))
                    .and_then(|id| tasks.insts.get(id))
                {
                    Some(ji) => num((w.now - ji.started).max(0) as f64),
                    None => tasks
                        .ended
                        .get(&at_key(k))
                        .map_or(Val::None, |e| num((w.now - e.started).max(0) as f64)),
                },
                None => Val::None,
            },
            // `task_left_s(U, T)`: the seconds since U last stopped being a member of an instance of T (`Tasks::left`,
            // kept for the tactics a text reads so); never: `NEVER_S`
            TaskRead::LeftS => match key {
                Some(Val::Ent(OWN, u)) => tasks
                    .left
                    .get(&(*u, li))
                    .map_or(num(NEVER_S), |at| num((w.now - at).max(0) as f64)),
                _ => Val::None,
            },
            TaskRead::Age | TaskRead::InstanceOf | TaskRead::KeyOf => Val::None,
        })
    }
}
