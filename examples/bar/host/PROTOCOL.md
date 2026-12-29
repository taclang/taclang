# The BAR bridge protocol, version 1

The bridge widget (`ingame/LuaUI/Widgets/taclang_bridge.lua`, running inside Beyond All Reason) and the Taclang host (a
separate process) exchange JSON messages over one local TCP connection. This file is the whole contract between them;
either side can be rewritten against it alone.

## Transport

- **TCP on 127.0.0.1.** The **host listens**, the **bridge connects**. If no host is listening, the bridge logs it once
  and retries every 150 game frames, each attempt waiting at most a quarter of a second, and gives up after
  `taclang_retries` attempts. After a lost connection it tries again in the same way.
- **JSON lines.** Each message is one JSON object in UTF-8 followed by `\n`; no message contains a raw newline. Every
  object has `"v"` (the protocol version, an integer, `1` here) and `"type"`.
- **Versioning.** A receiver ignores (and logs) a message whose `v` it does not speak. Adding a field does not change
  the version: a receiver ignores the fields it does not know. Removing a field the other side needs, or changing the
  meaning of one, raises `v`.
- **Numbers.** The engine's Lua uses single-precision floats, so a value rounded to one decimal in the bridge can arrive
  as `1046.80005`. Unit ids, frames and sequence numbers are integers.
- **Missing fields.** Many fields are sent only when there is something to say. The tables say so with "only".

The bridge reads its options from the start script's `[MODOPTIONS]`:

| Option | Default | Meaning |
| --- | --- | --- |
| `taclang_mode` | `link` | `off`: the bridge does nothing |
| `taclang_host`, `taclang_port` | `127.0.0.1`, `7801` | where the host listens |
| `taclang_retries` | `10` | attempts to connect before the bridge gives up |
| `taclang_every` | `30` | frames between two states |
| `taclang_lockstep` | `0` | `1`: the game waits for the answer to each state (see "Pace") |
| `taclang_wait_ms` | `2000` | how long it waits at most, in milliseconds of real time |
| `taclang_lag_max` | `0` | in lockstep, how many frames the game may go on before it waits (see "Pace") |
| `taclang_quit_frame` | `0` | the frame in which the bridge ends the game (`0`: never) |
| `taclang_keep_widgets` | `0` | `1`: leave on the game's own widgets that give a player's units orders by themselves |

## Game time and coordinates

- The game runs at **30 frames per game second** (`hello.frames_per_second`); `frame` counts from 0 at the game start.
- Positions and distances are in **elmos**, the engine's map units: `x` east, `z` south, `y` height; the map is
  `hello.map_size = [size_x, size_z]` elmos (Red Comet Remake 1.8: 6144 × 4096).

## Pace: free-running or lockstep

The bridge sends a `state` every `taclang_every` frames (by default one game second).

- **Free-running** (default): the game does not wait. The host answers when it can; the bridge gives whatever orders
  have arrived each frame. Fast, but results depend on how quickly the host thinks compared with the game speed.
- **Lockstep** (`taclang_lockstep=1`): after each `state`, the bridge waits (at most `taclang_wait_ms`) for an `orders`
  message whose `ack` equals that state's `seq`, and gives its orders in the same frame. The host must answer every
  state, with an empty order list if it has nothing to do. Use it for reproducible test games.
- **Lockstep with a bounded lag** (also `taclang_lag_max=N` above 0; for watched games): from frame 900 on the game goes
  on after a `state`. The bridge gives the orders when they have come, and waits for them (as in lockstep) only `N`
  frames after the state; `N` is at most `taclang_every` - 5. No `micro` state is sent while an answer is owed, since
  the host would answer it only after the state. Orders then land later than in lockstep, and the run is not
  reproducible. Every game minute the bridge logs the age of the orders that answer states (frames from the state to the
  order's arrival: mean, p95, max) and its milliseconds spent on states, on micro states and on waiting.

Orders always reach the game the way a player's do (`Spring.GiveOrderToUnit`), through the engine's network. So the
game's replay (`.sdfz`) contains them and replays the game without the host.

### Micro states

Where the host's `config` asks for them, the bridge also sends a `micro` state every `micro_every` frames between its
states (never at a state's frame), and in lockstep waits for the host's `orders` for it as for a state. States and micro
states share one `seq` counter. A micro state is sent only when there is something in it (see `micro`).

## Bridge to host

### `hello` (once, right after connecting)

```json
{"v":1,"type":"hello","bridge":"taclang-bar-bridge/0.28.2","engine":"2026.09.03 (Headless)",
 "game":"Taclang BAR Bridge 0.3.0","map":"Red Comet Remake 1.8","map_size":[6144,4096],
 "team":0,"ally_team":0,"frame":0,"frames_per_second":30,"state_every":30,"lockstep":true,
 "start":{"x":1048,"z":3536},"start_positions":[{"x":1048,"z":3536},{"x":5064,"z":479},"..."],
 "extractor_radius":120,"wind":{"min":1,"max":4},"tidal":0,"gravity":100}
```

(`"..."` stands for further entries, here and in the example of a state.)

| Field | Meaning |
| --- | --- |
| `bridge`, `engine` | the bridge's name and version, the engine's version |
| `game` | the game archive's name and version: the bridge's own archive, which names the BAR version it depends on (`ingame/modinfo.lua`) |
| `map`, `map_size` | the map's name, and its size `[size_x, size_z]` in elmos |
| `team`, `ally_team` | this player's team and ally team |
| `frame` | the frame the connection was made in |
| `frames_per_second`, `state_every`, `lockstep` | the game's frames per second, the frames between two states, whether the game waits for each answer |
| `start_positions` | the map's start positions in the map's order, `[{"x", "z"}, ...]`; with fixed start positions team `i` starts at the `i`-th |
| `start_teams` | each start's team and ally team in the order of `start_positions`, `[{"team", "ally_team"}, ...]`; only where the engine names them |
| `start` | this team's start position `{"x", "z"}` |
| `extractor_radius` | the map's extractor radius: an extractor takes the metal squares (16 elmos) whose middle lies within it |
| `wind` | the range of the map's wind, `{"min", "max"}`: a wind generator makes this much energy a second, at most its own rating |
| `tidal` | the map's tidal strength: a tidal generator makes its rating times this in energy a second |
| `gravity` | the map's gravity, elmos a second squared |

### `state` (every `taclang_every` frames)

| Field | Meaning |
| --- | --- |
| `seq` | the message's number: 1, 2, 3, ..., states and micro states counted together; `orders.ack` refers to it |
| `frame` | the game frame the state was taken in |
| `resources` | `{"metal": R, "energy": R}`, each `R = {"current", "storage", "income", "expense", "pull"}`: what is stored, the store's size, and per second what comes in, what is used, and what the consumers asked for, granted or refused |
| `units` | this team's units, see "A unit" |
| `enemies` | the enemy units this player sees, in sight or on radar, see "An enemy" |
| `defs` | the unit definitions not sent before on this connection, see "A definition": each the first time a unit of it appears, ours or an enemy's, together with everything it can build, recursively. The first state of a game carries the commander's whole build tree |
| `metal_spots` | every metal spot of the map, see "A metal spot" |
| `events` | what happened to this team's units since the last state, in order, see "Events" |
| `hits` | our units that lost health since the last message (state or micro), by unit id, see "A hit" |
| `gone` | the ids of the enemy units that are no more, since the last message: those this player saw destroyed; with `kills_gone` in the `config` also those its units destroyed out of sight; and, in a state, the enemy buildings it has listed with their type before and does not list in two states running although their place is in its sight |
| `lag` | only when orders reached the simulation since the last message: `{"n", "sum", "max", "le3", "le30"}`, their number, the sum and the largest of their lags (frames from giving the order to its command in the simulation), and how many arrived within 3 and within 30 frames |
| `fire` | only when units of ours fired or dealt damage since the last state, see "Fire" |
| `nuke_launch` | only after the first: the frame in which the game last told this player that an enemy launched a nuclear missile |
| `conversion` | the share of the energy store above which the metal makers work, 0 to 1 (the game's team rules parameter `mmLevel`) |
| `features` | only where the `config` asks, every `features_every` states: the features (wrecks, heaps, rocks, trees) this player sees with at least `features_min_metal` metal, the whole list; see "A feature" |
| `projectiles` | only where the `config` asks (`micro_projectiles`), see "A projectile" |

With `micro_units` in the `config`, a state's `hits` and `gone` cover the time since the last state, whatever micro
states came between.

#### A unit

| Field | Meaning |
| --- | --- |
| `id` | the engine's unit id, the same as long as the unit lives |
| `def` | the unit definition's name, e.g. `armcom`, `armmex` |
| `x`, `y`, `z` | its position |
| `hp`, `max_hp` | its health |
| `build` | build progress, 0 to 1; 1 means finished |
| `queue` | the number of commands in its queue (a factory's: units in its production queue), `pending` included |
| `pending` | the orders given to it that have not reached the simulation yet, see "Orders on their way" |
| `idle` | `queue` is 0 |
| `building` | the id of the unit it is building right now, or -1 |
| `jobs` | only for a builder that is no factory and has a queue: its commands as the engine holds them, the first 16, the current one first, see below |
| `production` | only for a factory with a queue: its production queue in order, as runs `[{"def", "n"}, ...]`, the unit in production first |
| `states` | only in the first state that shows the unit and whenever one of them changed, see "A unit's `states`" |
| `carrier` | only while it is aboard a transport: the transport's id |
| `para` | only while above 0: its paralysis damage as a share of its full health; may exceed 1 |
| `stun` | only while paralysis stuns it: 1 |
| `capture` | only while above 0: how far an enemy has captured it, 0 to 1 |
| `selfd` | only while its self-destruct countdown runs: the seconds left |
| `shield` | only for a unit with a shield: its charge |
| `stock` | only for a unit that stockpiles missiles: `[ready, queued]` |

A job is `{"cmd", "def", "target", "feature", "x", "z"}`: `cmd` one of `build`, `repair` (also helping with an
unfinished unit), `guard`, `reclaim`, `move`, `fight`, `patrol`, `attack`, `other`; `def` a build's definition; `target`
the id of the unit it works on, of any team; for a feature, `feature` is its id (and `target` that id plus the engine's
`Game.maxUnits`); `x`, `z` the place, where it is known.

`jobs` and `production` do not hold the orders still on their way.

#### A unit's `states`

Each only for a unit that has the command. When one changes, all of them are sent.

| Field | Meaning |
| --- | --- |
| `move` | 0 hold position, 1 maneuver, 2 roam |
| `on` | 0 off, 1 on |
| `repeat` | 0 off, 1 on |
| `priority` | BAR's builder priority: 0 low, 1 high |
| `wait` | 1 while the first command of its queue (a factory's: of its production queue) is the engine's WAIT, else 0; every unit has it |
| `autorepair` | the health at which an aircraft flies to repair: 0 never, 1 below 30 %, 2 below 50 %, 3 below 80 % |
| `idlemode` | what an aircraft does when it is idle: 0 stay in the air, 1 land |
| `cloak` | 1 while it is told to cloak, else 0 |
| `cloaked` | 1 while it is cloaked now, else 0; told to cloak it still shows near an enemy, after its shots and without energy |
| `trajectory` | an artillery piece's arc: 0 low, 1 high, 2 its own choice |

#### An enemy

| Field | Meaning |
| --- | --- |
| `id`, `team` | the engine's unit id, its team |
| `def` | its definition's name; missing for a radar contact of unknown type |
| `x`, `z` | its position, on radar only as exact as the radar shows it |
| `svx`, `svz` | only in sight: its velocity, elmos per second |
| `bp` | only in sight and while it is being built: its build progress, 0 to 1 |
| `son` | only on radar or sonar where our sonar covers its place under water: 1 |
| `carrier` | only while it hangs on a transport: the transport's id |
| `para`, `stun`, `capture`, `shield` | only in sight: as for a unit of ours |

#### A definition

| Field | Meaning |
| --- | --- |
| `name`, `human` | its name and its display name |
| `metal`, `energy`, `build_time` | its cost; `build_time` is the build work: a builder with `build_speed` B takes `build_time` / B seconds |
| `max_hp`, `mass` | its full health; its mass, as the engine's transport test reads it |
| `speed` | its speed, elmos per second |
| `move` | only for a type that moves on the ground or on water: its movement class, one of the `terrain` message's `classes` |
| `foot`, `height` | its footprint in squares of 16 elmos; its model's height, elmos |
| `radius` | its radius, elmos |
| `builder`, `factory`, `extractor`, `commander` | it can build; it is a factory; it extracts metal; it is a commander |
| `air`, `water`, `geo` | it flies; it needs water; it must stand on a geothermal vent |
| `build_options` | the names of what it can build |
| `build_speed` | its build work per second |
| `build_distance` | how far from it its builds, repairs and assists reach, elmos; 0 for a type that is no builder or is a factory |
| `min_water_depth`, `max_water_depth` | the water depth it may stand in, elmos; -10,000,000 and 10,000,000 mean no limit |
| `energy_make` | the energy it makes per second, not counting wind and tide |
| `wind` | the most energy per second it takes from the wind; 0: no wind generator |
| `tidal` | its tidal rating: it makes this times the map's tidal strength in energy per second |
| `converter_capacity` | the energy per second it converts into metal at most; 0: no converter |
| `weapons`, `ground_weapons` | the number of its weapons, and of those that can hit ground targets |
| `range` | the longest range of all its weapons |
| `ground_range`, `air_range`, `water_range` | the longest range of its weapons that hit ground targets, of those that hit aircraft, and of those that hit only targets in the water (torpedoes, depth charges); 0: none. Interceptors and shields count only in `range` |
| `dps` | the damage per second of its weapons that hit ground targets, against the default armour |
| `air_dps` | the damage per second of its weapons that hit only aircraft, against the aircraft's armour |
| `water_dps` | the damage per second of its weapons that hit only targets in the water, against the default armour |
| `reload_time` | the reload time of its first weapon that hits ground targets, seconds; 0: no such weapon |
| `shot_speed` | that weapon's shot speed, elmos per second; 100000 for a beam or lightning (instant), 0: no such weapon |
| `ballistic`, `shot_gravity` | whether that weapon is a cannon, whose shot flies an arc; the shot's own gravity, elmos a second squared (0: the map's counts) |
| `energy_per_shot` | the energy one shot of its costliest weapon takes |
| `intercept_range` | how far its anti-nuke covers; 0: none |
| `nuke_radius` | the radius of its nuclear missile's blast; 0: none |
| `sight`, `sonar`, `radar_range`, `jammer_range` | how far it sees, how far its sonar finds units under water, how far its radar and its radar jammer reach, elmos; 0: none |
| `stealth` | no radar shows it |
| `no_transport` | only where no transport may take it: true |
| `transport` | only for a transport: `[capacity, max mass, min mass, max size, min size]`, see "Transports" |

A weapon's damage per second is a salvo's damage over its reload time. A manual-fire weapon such as the commander's
D-gun counts for none. Of a gun with a low and a high arc `dps` holds both; the host counts one (`data/arcs.toml`).

#### A metal spot

`{"x", "z", "worth", "free", "edge"}`:

| Field | Meaning |
| --- | --- |
| `x`, `z` | its middle |
| `worth` | its metal value as the game's spot finder reports it (a relative measure: larger is richer) |
| `free` | whether an extractor could be placed there now, as far as this team can see: none takes the spot, ours or an enemy's in sight, and the engine's build test passes at the middle or, with the middle blocked, at another place that takes it |
| `edge` | how far from the middle an extractor may be ordered and still get at least 99.9 % of the spot's metal wherever the build grid puts it, whole elmos; 0 where the metal map cannot be read |

An extractor **takes** a spot when it stands near its middle: within 0.85 of the map's extractor radius, but at least
within 64 elmos (within the whole extractor radius, where that is under 64). A place beside a blocked middle counts only
if it is clear of the builds given to our builders and of our plants' exits (see "Where a building goes"); this part of
`free` is up to 150 frames old.

#### Events

| `type` | Further fields | Meaning |
| --- | --- | --- |
| `created`, `finished`, `destroyed` | `unit`, `def`, `frame` | the building of a unit of this team began, it is finished, it is gone |
| `idle` | `unit`, `def`, `frame` | its queue ran empty |
| `captured` | `unit`, `def`, `frame` | a unit of an opposing team became this team's |
| `loaded`, `unloaded` | `unit`, `def`, `carrier`, `frame` | a unit of this team was taken aboard the transport `carrier`, or set down |
| `order_rejected` | `order`, `unit`, `cmd`, `reason`, `ack` | an order was refused by the bridge or dropped by the game: its place in the `orders` list it came in (from 1), its unit and command, why, and the `ack` of that message |

#### A hit

`{"unit", "damage", "frame", "attacker", "attacker_def", "ax", "az"}`: the unit of ours, the health it lost (summed),
the frame of the last hit, and the last attacker the engine named, with its definition and the place where it stood. The
attacker's fields are there only when this player had it in sight or on radar, `attacker_def` only when its type is
known.

#### Fire

A list of `{"unit", "shots", "last", "xp"}`, for the time since the last state: how often the unit's weapons fired, the
frame of the last firing (only when one fired), and the experience it gained (only when it gained some). `shots` comes
from the weapons' reload clocks: right while a weapon fires as often as it can, too high where it paused. The engine
tells a player nothing of the damage done to an enemy's units, but gives experience only for damage dealt to an enemy,
so `xp` is the record of it.

#### A feature

`{"id", "def", "x", "z", "metal", "energy", "rez"}`: the engine's feature id, the feature definition's name, its place,
the metal and energy a reclaim gives now, and the unit definition a resurrection makes of it (only where there is one).

#### A projectile

`{"id", "x", "z", "vx", "vz", "speed", "tracks", "beam", "aoe"}`: an enemy projectile this player sees, its place and
velocity (elmos per second), its weapon's projectile speed, whether the weapon tracks its target, whether it is a beam
or lightning, and the radius of its blast.

#### Orders on their way

An order the bridge gives travels through the engine's network and reaches the unit some frames later, the more the
faster the game runs, and often after the next state was taken. Until then it counts in the unit's `pending` and
`queue`, so a unit just ordered is not reported idle. It ends when the engine reports that command for the unit. Orders
that do not enter the queue are never `pending`: those that set a state, `set_target`, `cancel_target` and
`stop_production`.

After each `orders` message that gave an order, the bridge sends a marker through the same network path (a LuaUI message
to itself). When the marker comes back, an order of that message still on its way was dropped by the game; if the unit
does not have the command, the bridge reports it as `order_rejected` with the reason "the game dropped the order". In a
game that passes no markers, an order stops counting after 900 frames.

#### An example

The first state of a game (Armada on Red Comet Remake 1.8; the definition is abridged). The game stuns the commander for
the first moments.

```json
{"v":1,"type":"state","seq":1,"frame":0,
 "resources":{"metal":{"current":1000,"storage":1000,"income":0,"expense":0,"pull":0},
              "energy":{"current":1000,"storage":1000,"income":0,"expense":0,"pull":0}},
 "units":[{"id":26611,"def":"armcom","x":1048,"y":241.5,"z":3536,"hp":3700,"max_hp":3700,
           "build":1,"queue":0,"pending":0,"idle":true,"building":-1,"para":1.075,"stun":1,
           "states":{"move":0,"repeat":0,"priority":1,"wait":0,"cloak":0,"cloaked":0}}],
 "enemies":[],
 "defs":[{"name":"armcom","human":"Armada Commander","metal":2700,"energy":26000,"build_time":75000,
          "max_hp":3700,"speed":37.5,"builder":true,"factory":false,"extractor":false,"commander":true,
          "build_options":["armsolar","armwin","armmstor","armestor","armmex","..."]}, "..."],
 "metal_spots":[{"x":1824,"z":144,"worth":2295,"free":true,"edge":87}, "..."],
 "events":[{"type":"created","unit":26611,"def":"armcom","frame":0},
           {"type":"finished","unit":26611,"def":"armcom","frame":0}],
 "hits":[],"gone":[],"conversion":0.75}
```

### `micro` (every `micro_every` frames, where the `config` asks)

A state's fields `seq`, `frame`, `units`, `enemies`, `defs`, `hits`, `gone`, `lag` and `projectiles`, cut down to the
fighting. It has no resources, metal spots or events; a unit missing from it is not gone.

- `units`: our fighters (mobile, armed, no factory; the commander counts) with an enemy within reach, that is their
  longest range against ground or air plus `micro_reach`, and those hit within the last 90 frames.
- `enemies`: the enemy units within that reach of one of them, in sight or on radar.

It is sent only when there is a fighter to report or a hit.

A unit has the fields `id` to `building` of a state's unit, and:

| Field | Meaning |
| --- | --- |
| `vx`, `vz` | its velocity, elmos per second |
| `reloaded`, `reload_s` | whether its first weapon that hits ground targets is loaded, and the seconds until it is |
| `wtarget`, `wtarget_set` | the enemy unit that weapon aims at (only where it aims at one), and whether an order chose the target |
| `fire_state` | 0 hold fire, 1 return fire, 2 fire at will, 3 fire at all |
| `manual_ready` | only with a manual-fire weapon: whether that weapon (the commander's D-gun) is loaded |

An enemy has `id`, `def`, `team`, `x`, `z`, `vx`, `vz` (0 out of sight) and, where this player can read them, `hp` and
`max_hp`.

With `micro_units` in the `config` a micro state also has `"micro_units": true` and holds

- every finished unit of ours of those definitions (one that is missing is gone) and every finished repairer of ours (a
  builder that is no factory; with its `jobs`), each with `vx`, `vz`;
- every enemy unit this player sees, in sight or on radar.

It is then also sent while one of those units is hurt or held (see "Hold orders") and while a projectile is listed.

### `terrain` (once, where the host asked with `terrain_ask`)

The map's terrain in cells of `cell` elmos (a multiple of 16, the engine's slope map): `{"v": 1, "type": "terrain",
"frame", "cell", "nx", "nz", "water_damage", "classes", "h", "lo", "hi", "s", "b", "ms"}`. There are `nx` cells from
west to east and `nz` from north to south. `h`, `lo`, `hi`, `s` and `b` are lists of `nz` rows, each a list of `nx`
whole numbers.

| Field | Meaning |
| --- | --- |
| `h` | the ground's height at the cell's centre, elmos; under 0: under water, whose surface is 0 |
| `lo` | the lowest of the highest corners of the cell's heightmap squares (rounded down): the depth a unit wading the cell meets |
| `hi` | the cell's highest corner (rounded up): a floating unit needs every square deep enough |
| `s` | the cell's steepest slope in the engine's measure (1 minus the ground normal's y), in thousandths, rounded up |
| `b` | only where the map has terrain types that stop a family of movement classes: per cell the families stopped, bits 1 tracked or wheeled, 2 legged, 4 hovering, 8 floating |
| `water_damage` | the map's water damage (from 1,000 ground units keep out of the water, from 10,000 hovercraft too) |
| `classes` | every movement class of the game, see below |
| `ms` | the bridge's milliseconds to make the message |

A class is `{"name", "family", "max_slope", "depth", "xsize", "zsize", "submerged"}`: its name, as the definitions'
`move` gives it; its family (0 tracked or wheeled, 1 legged, 2 hovering, 3 floating); the steepest slope it climbs; the
deepest water it wades (a floating class: the least depth it needs); its footprint in heightmap squares of 8 elmos;
whether it moves under water.

The engine's own move test (`TestMoveOrder`) answers a player only where it sees, so the host computes from these
numbers where a unit can go, as the engine's speed test does. The message is one line, of a few megabytes on a large
map. The bridge sends it right after a state, never inside a lockstep wait.

### `game_over`

`{"v":1,"type":"game_over","frame":F,"winners":[ally teams],"won":true|false}` when the game decides a winner. `won`
is true when this team's ally team (as it was at the start: a defeated player spectates) is among the winners; a draw
names every ally team still in the game as a winner.

### `bye`

`{"v":1,"type":"bye","frame":F,"reason":"quit_frame"|"shutdown"}` just before the bridge closes the connection.

## Host to bridge

### `orders`

```json
{"v":1,"type":"orders","ack":1,"orders":[
  {"unit":29176,"cmd":"build","def":"armmex","x":960,"z":3456,"facing":0},
  {"unit":29176,"cmd":"move","x":1200,"z":3300,"queue":true}]}
```

`ack` is the `seq` of the state or micro state the orders answer (needed in lockstep; informative otherwise). Each order
has `unit` (the id of a unit of this team) and `cmd`.

`queue: true` appends the order to the unit's queue instead of replacing it (the engine's shift). Orders that set a
state leave the queue alone, with or without it. A factory's production always appends; for a factory `queue: true` is
the engine's shift there, five units.

The bridge **refuses** an order it cannot give: the unit is not this team's, the command is unknown or not one the unit
has ("cloak is not available to this unit"), an argument is missing or out of range ("needs x and z", "needs state 0 to
2"), the target is gone, a place is blocked. It reports each as `order_rejected` in the next state and writes a line
into the game's log. The rest is checked by the engine as for a player's order.

#### Moving and fighting

| `cmd` | Arguments | What the unit does |
| --- | --- | --- |
| `move` | `x`, `z` | move there |
| `move` with `front: true` | `x`, `z` | move there first, then go on with its queue. The last such move is taken out while it is still the first order, so kite steps do not pile up. Nothing is given when its first order already is a move to within 16 elmos of the point |
| `fight` | `x`, `z` | move there and engage enemies on the way |
| `patrol` | `x`, `z` | go to and fro between where it stands and the point, engaging what comes in reach |
| `stop` | | clear its queue |
| `wait` | `state`: 1 wait, 0 go on | stop working on its queue: a waiting factory stops its production, a waiting builder its build. The engine's WAIT toggles, so it is given only where the unit's waiting, with the WAITs still on their way, differs from `state` |
| `guard` | `target` (a unit of this team) | guard it; a builder helps the builder or factory it guards |
| `attack` | `target` (a unit), or `x`, `z` | attack the unit, or fire at the ground there (a bomber bombs it) |
| `attack_area` | `x`, `z`, `radius` | fire over the circle: the game's area attack for ground artillery, the engine's for aircraft |
| `manual_fire` | `target` (a unit), or `x`, `z` | fire its manual-fire weapon (the commander's D-gun) at the unit or the ground first, then go on with its queue |
| `set_target` | `target` (an enemy unit); or `x`, `z`; or `x`, `z`, `radius` | BAR's set-target: fire at that enemy, at the ground there or at the enemies in the circle first, also while it moves; its queue stays. The game keeps a unit target until it dies or stays unseen |
| `cancel_target` | | end that |

#### Building

| `cmd` | Arguments | What the unit does |
| --- | --- | --- |
| `build` to a builder | `def`, `x`, `z`, optional `facing` (0 south, 1 east, 2 north, 3 west), `search`, `spacing` | build `def` there, see "Where a building goes" |
| `build` to a factory | `def`, optional `count`, `remove` | produce one `def`, or `count` of them (given in the engine's steps of 100, 20, 5 and 1); with `remove: true` that many are taken out of its queue |
| `stop_production` | | a factory: empty its production queue |
| `repair` | `target` (a unit of this team), or `x`, `z`, `radius` | repair it, or help build it while it is unfinished; or repair every damaged unit of ours in the circle |
| `reclaim` | `feature` (its own id), or `target` (a unit), or `x`, `z`, `radius` | reclaim the feature, the unit, or every feature in the circle |
| `resurrect` | `feature`, or `x`, `z`, `radius` | resurrect the wreck, or every wreck in the circle |
| `capture` | `target` (a unit), or `x`, `z`, `radius` | capture the unit, or the enemies in the circle |
| `restore` | `x`, `z`, `radius` | level the ground back to its first height |

#### Where a building goes

The place is snapped to the build grid. Without `search`, a blocked place is refused ("build position blocked"). With
`search` (elmos), when the place is blocked, belongs to another builder's build, or `spacing` is asked, the bridge takes
the nearest free one within that radius (the engine's `ClosestBuildPos`), or refuses ("no free build position within the
search radius"). `spacing` is the room to keep free around the building, elmos. A search passes over

- the places of builds given to our other mobile builders and not finished, which the engine's search does not see (the
  same building at the same place is no conflict: the builders build it together);
- the exits of our land plants: the strip in front of a plant that is no water plant and makes no aircraft, 192 elmos
  long and as wide as the plant. The place asked for itself may lie there.

An extractor whose place is blocked and lies on a metal spot (near enough to take it, or within its `edge`) goes, where
no extractor takes the spot yet, to the free place nearest to the spot's middle that takes the spot and is clear of
both, with or without `search`.

A queued build that the unit's queue holds already (the same building at the same place) is not given, since the engine
takes the second one as "cancel"; it is no refusal, only a line in the game's log.

#### Setting a unit's state

These do not enter the queue and are never `pending`. Values are as in "A unit's `states`" where nothing else is said.

| `cmd` | `state` | What it sets |
| --- | --- | --- |
| `fire_state` | 0 to 3 | 0 hold fire, 1 return fire, 2 fire at will, 3 fire at all (the engine's FIRESTATE_FIREATNEUTRAL) |
| `move_state` | 0 to 2 | the move state |
| `on_off` | 0, 1 | on or off |
| `repeat` | 0, 1 | whether it repeats its queue |
| `priority` | 0, 1 | BAR's builder priority |
| `auto_repair` | 0 to 3 | the health at which an aircraft flies to repair |
| `idle_mode` | 0, 1 | what an aircraft does when it is idle. A hovering gunship told to stay in the air takes off at once; a plane already on the ground stays there until its next move |
| `cloak` | 0, 1 | cloaking |
| `trajectory` | 0 to 2 | an artillery piece's arc |
| `stockpile` | N, from 0 | the missiles a launcher is to hold, ready and queued together; at most 100, and no more than the game allows |
| `self_destruct` | 1 start, 0 cancel | the self-destruct countdown. The engine's command toggles, so it is given only where the countdown differs from `state` |
| `conversion` | 0 to 100 | the team's conversion level in percent (see a state's `conversion`); `unit` is any unit of the team |

#### Transports

| `cmd` | Arguments | What the unit does |
| --- | --- | --- |
| `load` | `target` (a unit of this team), or `x`, `z`, `radius` | the transport takes the unit, or the units in the circle, aboard |
| `grab` | `target` (an enemy unit) | the transport takes the enemy aboard. Refused for an enemy not in sight and for a commander |
| `board` | `target` (a transport of this team) | the unit goes to the transport and is taken up; the transport needs no order |
| `unload` | `x`, `z`, optional `radius` | the transport sets down the one unit at the point, or all of them in the circle |

`load`, `grab` and `unload` are refused for a unit that is no transport; `load`, `grab` and `board` for a unit under
water; `unload` without `radius` at a point so deep that the cargo would stand under water.

A definition's `transport` holds what it can carry: the capacity counts the footprints (`foot`) of the units aboard, and
a unit fits when its `mass` and its `foot` lie between the least and the most. Every Armada air transport has the
capacity 1 and takes one unit.

What the engine does with cargo: a unit's queue is dropped when it is set down, whatever was queued before or while
aboard. The cargo of a transport that is shot down or destroys itself dies with it.

#### Hold orders

They take a unit out of its own business for a while, to retreat or to be repaired, and give it back its queue
afterwards. The widget `ingame/LuaUI/Widgets/taclang_micro_hold.lua` carries them out while the `config` names
`micro_units`; otherwise they are refused. They are never `pending`.

| `cmd` | Arguments | What the hold widget does |
| --- | --- | --- |
| `micro_hold` | `x`, `z`, optional `target` (the repairer) | saves the unit's queue and moves it to the point; the move is given again whenever another order replaces it, and that order is saved instead. For a unit held already: its new point and repairer |
| `micro_release` | | takes the repairer's repair of the unit out of its queue and gives the unit its saved queue back |
| `micro_repair` | `target` (the unit held); `unit` is the repairer | the repairer repairs it first, behind the repairs it has |
| `micro_drop` | `why` | the hold goes on without its repairer; with `why` `rep_unsafe` the repair is taken out of the repairer's queue |
| `micro_step` | `x`, `z` | a step aside: a move put in front of the unit's queue; the unit need not be held |
| `micro_stamp` | | nothing; it is accepted |

### `config`

`{"v":1,"type":"config","micro_every":3,"micro_reach":200}`, right after the hello, only when the host wants something
of it. Each `config` replaces the one before; what it leaves out is off.

| Field | Meaning |
| --- | --- |
| `micro_every` | a `micro` state every so many frames (3: ten a game second; 0: none) |
| `micro_reach` | elmos beyond a fighter's weapon range at which an enemy counts for it (200 until a `config` says otherwise) |
| `features_every` | the state's `features` every so many states (0: never) |
| `features_min_metal` | the least metal of a feature that is sent (default 1) |
| `kills_gone` | `true`: the enemy units our units destroyed out of our sight are also in `gone` (told by the gadget `ingame/LuaRules/Gadgets/taclang_kills.lua`) |
| `widgets_off` | names of the game's widgets to turn off for the rest of the game, besides those the bridge turns off itself; `"all"` stands for a list of widgets that give a player's units orders or states by themselves (`EXTRA_AUTOMATION` in the bridge). The bridge logs which it turned off, which the game does not know, and a frame later which are still on |
| `micro_units` | names of unit definitions: every micro state holds all our finished units of them, our repairers and every enemy seen (see `micro`), the definitions carry `radius`, and the hold orders work |
| `micro_projectiles` | with `micro_units`: states and micro states carry the enemy projectiles seen in the box around those units widened by so many elmos (0: none) |

### `terrain_ask`

`{"v":1,"type":"terrain_ask","cell":16}`, right after the hello: the bridge answers once with a `terrain` message in
cells of about `cell` elmos (rounded to a multiple of 16, at least 16).

### `log`

`{"v":1,"type":"log","text":"..."}`: the bridge writes the text into the game's log (`infolog.txt`) as
`[Taclang] host: ...`, so a host's lines stand beside the game's own.

### `quit`

`{"v":1,"type":"quit"}`: the bridge ends the game (the engine's `quitforce`); the replay is written as usual.
