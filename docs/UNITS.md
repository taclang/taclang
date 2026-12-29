# Unit classes: domain, class and attributes

This guide gives the unit analysis, the texts and the hosts one vocabulary for units, as the [OODAA loop](LOOP.md)
gives every program one shape of decision. It has been checked against the complete unit roster of a large real-time
strategy game.

Every unit in a strategy or tactics game is measured once, from its data and against the units it will face, and placed
in three layers: the **domain** it moves and fights in, the **class** whose logic owns it, and its **attributes**, which
adjust that logic. Where a unit changes during a game (a mode, a morph, an upgrade), it is placed once per state. The
language's rule is that **every class a game's units fall into has a logic of its own**: a unit is never left to logic
written for another kind of unit. This guide explains the idea, defines the layers and their tests, maps them onto
Taclang, lists the mistakes the checks catch, and says what a host must do and record.

**Units are what moves.** A thing that can move in its normal mode is a unit, even if one of its modes stands still (a
gun that deploys, a burrowed ambusher). A thing that stands still in its normal mode (production and resource sites,
storage, fixed defences, barriers, sensors, shields, strategic weapons, construction turrets) is **infrastructure**,
classified by its own classes in [INFRASTRUCTURE.md](INFRASTRUCTURE.md), even if it can be moved slowly or rarely.

## 1. The idea

Units differ less in their numbers than in **what logic they need**. A long-range unit moved around with the line
cannot fire; a scout that joins the army's fights is lost and its information with it; a repair unit that charges with
the line repairs nothing; a commander whose loss ends the game must not be spent as a fighter. Each of these mistakes
happens in real games when logic written for "the army" is applied to everything that can move and shoot.

So the improvement process classifies first:
- **Measure** every unit type on generic axes (section 2.1), in the game's own units: distance and seconds in a
  real-time game, tiles and turns in a turn-based one.
- **Classify** it relative to the units it faces (section 2.6), not by absolute numbers: "long range" means it
  outranges what can hit it in this game.
- **Give every class its own logic,** with its own switch and parameters, and let each unit's class decide which logic
  owns it.
- **Rank units only within a class.** A scout scores as versatile by any formula and nobody masses scouts: ranking
  across classes misleads. In one real-time game's unit analysis, including the scouts halved the agreement between the
  versatility ranking and what the best players mass.

The layers follow the way armed forces classify units:
- **Domain** is what the NATO symbology standard APP-6 and its United States counterpart MIL-STD-2525 call the battle
  dimension: air, land, sea surface, sea subsurface, space. It is the first thing every military symbol states, because
  it decides who can see and engage whom.
- **Class** follows the warfighting functions of doctrine (for example the US Army's ADP 3-0: command and control,
  movement and maneuver, intelligence, fires, sustainment, protection): what a unit is *for*.
- **Attributes** are the properties that change how a function is carried out: speed, armour, stealth, setup time.

A **class is not a role.** A role (REFERENCE section 5, `role ... fill ...`) is a job a form hands out for now: watch
post, main group, garrison. A class is what a unit *is* suited for, fixed by its data. Roles are filled by classes
(section 3.5).

## 2. The layers

### 2.1 The axes: what is measured per unit type

| Axis | Real-time reading | Turn-based reading |
| --- | --- | --- |
| reach | weapon range **per weapon and target domain**, with and without range upgrades; minimum range | attack range in tiles |
| mobility | speed, acceleration, turn rate; **teleport and blink** (with their reach) | move points per turn; teleports |
| durability | health and shields, **armour** (it cuts many small hits), **regeneration**, and who can heal or repair it; per cost and, where the game has a population cap, per unit of population | hit points, defence, healing |
| damage | damage per second per cost, **per target property** (the game's own unit attributes, such as light, armoured or large) with the bonuses; **damage per use** for burst and consumed units | damage per turn per cost |
| sight | sight radius; sensors (radar, sonar) and **detection** of stealthy units, with their reach | vision in tiles |
| area | splash radius and shape (circle, line, bounce) | area-of-effect tiles |
| tempo | reload, setup time, half-turn time, fire on the move; **mode switch time** | attacks per turn, setup turns, move-after-attack |
| abilities | **as data with their effects:** build, gather, repair, heal, buff, shield, detect, jam, carry, spawn, disable, root, pull, block terrain, take control, drain, cloak, provide capacity (population, power, territory) | the same |
| resources of its own | energy or charges that regenerate and are spent on abilities | the same |
| value at risk | cost share of the force, uniqueness, loss condition | the same |
| cost | **in every resource** (with the weights the binding declares, `resource_worth`), and population; for a morphed unit **including the unit it was made from** | the same |
| logistics | needs a base to rearm or refuel; consumed on use; timed life | supply range, rebasing |

The axes come from the game's unit data. The unit analysis reads **all** of them, not only the fighting numbers: a
unit's worth often lies in sight, speed or an ability. In the roster of the cross-checked game, about one unit type in
five had no sustained damage at all and could be classified by its abilities alone; the abilities axis must therefore
be data with each ability's effect, not a list of names.

### 2.2 Domain and visibility

| Domain | Meaning |
| --- | --- |
| `ground` | moves on land (including amphibious units while on land) |
| `surface` | moves on water |
| `subsurface` | moves under water |
| `low_air` | flies low: hovers, can be hit from the ground by most anti-air and some ground weapons (helicopters, gunships) |
| `high_air` | flies high: hit only by anti-air and other aircraft (planes) |
| `space` | orbit, where a game has it |

A game uses the domains it has; one with a single air layer merges `low_air` and `high_air` into `air`. A unit may move
in more than one domain (an amphibious unit, a diving submarine); its domain is the one it fights from in its current
mode (section 2.5), and the others are listed.

| Visibility | Meaning |
| --- | --- |
| `visible` | seen by ordinary sight |
| `stealthy` | seen only by a detector or special sensor (sonar), or at close range: cloak, burrow, radar stealth |
| `disguised` | seen, but as something else or as neutral (spies, shape-shifted scouts) |

From domain, visibility and the weapons the unit analysis computes **the engagement matrix**: for every pair of unit
types, whether the one can hit the other (with which weapon and at what reach) and whether it can see it (`sees(T, D,
V)`: a unit of domain D and visibility V). **The matrix is authoritative; the domain is a shorthand.** A tall ground
unit that anti-air weapons can hit is a real case; a per-domain read gets it wrong. Many attributes follow from the
matrix alone: a unit that can hit only air units is an anti-air specialist; a burrowed or cloaked unit is stealthy
against every unit without a detector.

### 2.3 Classes: what a unit is for, and the logic it demands

Every unit type has one **primary class** per state (section 2.5). A unit that qualifies for several is **multi-role**
(section 2.4): it has a set of classes, and the logic that owns it picks one per task.

| Class | Default test (relative, section 2.6) | The questions its logic must answer | Real-time examples | Turn-based examples |
| --- | --- | --- | --- | --- |
| `line` | armed and mobile, and no other class applies | where to stand between fights; when to engage (the force ratio); when to fall back (and where it regenerates or is repaired); the formation by range | main battle units, infantry, tanks | melee and infantry units, assault soldiers, a board game's pawns |
| `scout` | sight above its theatre's median and sight per cost in the top band, and unarmed or durability in the bottom band (speed alone is not scouting; sight per cost alone takes in cheap fighters) | where to look (the value of information); what to avoid; when to flee and give up a goal; which undefended targets to take | light scouts, observers, recon drones | scouts, recon units |
| `fire_support` | per weapon and target domain: outranges what can hit it (the 90th percentile of those ranges), and weak once reached; *indirect* if it needs a spotter (sight below reach), has a minimum range or fires in an arc | where to stand (at its maximum range); when to move (only from a closing threat or to a new target); who screens it; who spots for it | artillery, sieged tanks, long-range guns and aircraft | siege units, snipers, archers |
| `strike` | delivers its damage far from where it is based, in sorties it returns from or by being consumed | which target (its value); which route (around the defences); when (the window); the way back and the rearming | bombers, cruise missiles, missile submarines, a nuclear strike | bombers with a range from their base |
| `support` | an ability that improves our own units or provides capacity (repair, heal, buff, shield, sensor coverage, jamming, population, power, territory), little damage | whom to serve (which units it can heal); where to stand relative to the group it serves; when to withdraw | repair units, medics, mobile radar and jammers, mobile shields, mobile capacity providers | medics, healers, a commanding officer's unit with a command radius |
| `controller` | an ability that changes what the enemy can do (disable, root, slow, pull, blind, drain, block terrain, take control), little sustained damage | which ability on which target, and when; the energy budget; where to stand relative to the line; when to withdraw (casters are priority targets) | spellcasters, disablers, units that block terrain | units with status effects, psionic units |
| `worker` | gathers and/or builds, and moves (builders that stand still are infrastructure: `construction`) | what to build next and where; how many on each resource (saturation); transfers to a new base; working time against walking time; when to flee, when to rebuild; when to pull workers to fight (they are the emergency line) | constructors, harvesters | workers, settlers |
| `key_piece` | its loss ends the game, or costs out of proportion (a large cost share, unique) | its risk budget: how much threat it may face; when its unique power is worth the risk | commanders, heroes | a board game's king, a campaign's lord |
| `transport` | carries other units, or moves them (a recall) | what to carry; the route; when to load and unload | air transports, landing craft | ships carrying units, trucks |
| `covert` | acts through special actions (sabotage, theft of information, assassination) and is `disguised` or `stealthy`, not through combat | which target; its detection risk budget; the way in and out | spies, saboteurs, disguised scouts | spies, agents |

The questions are the **contract** of a class's logic: a text that owns a class answers each of them somewhere (a
rule, a goal, a parameter), or states that the game does not ask it. Three questions belong to every class whose units
need them:
- **when to switch mode, and what covers the switch** (modal units, section 2.5);
- **who detects for us** (any force facing stealthy units, as fire support asks who spots);
- **when and where to morph** (units that turn into another type; morphing under fire loses the unit).

### 2.4 Attributes: what changes how the class's logic works

Attributes are tags; a unit has any number of them.

| Attribute | Default test | What it changes in the owning logic |
| --- | --- | --- |
| `microable` | outranges its usual opponents and is at least as fast, or fires on the move; **confirmed by a duel with control on and off** (unit statistics rarely state fire on the move and acceleration) | kite, dodge, pull back (turn-based: attack and move on) |
| `raider` | faster than the opponent's line (speed in the top quarter of its theatre and tier), and strong against light units, workers or economy, or stealthy; no limit on durability (one drops the sturdier fast raiders) | takes targets of opportunity, avoids even fights |
| `tank` | durability (with armour and regeneration) in the top quarter of its theatre and tier, with durability per cost at least the median, and per unit of population where the game has a cap; **confirmed by duels** (durability per cost alone favours cheap units) | leads, draws fire, blocks |
| `splash` | area damage above a threshold | aims at clumps; our units spread against the opponent's splash |
| `specialist(X)` | can hit only X, or several times stronger against X than against anything else; X is a domain, a class, or **a target property of the game** (armoured, large, shielded) | assigned to X, kept out of general fights |
| `committed` | setup time, minimum range, or a slow turn, read against the whole theatre (within one tier it flags ordinary slow tanks); a slow body with a quick turret is not committed, so the turret's turn rate is measured | commits early, moves rarely, stays longer once in place |
| `fragile` | damage per cost in the top band and durability per cost in the bottom band | always screened |
| `elite` | few, dear (cost in the top band) or unique | a risk budget like the key piece's; used where its leverage is highest |
| `multi_role` | qualifies for two or more classes | the owner picks a class per task; the record says which |
| `modal` | has more than one mode (section 2.5) | the owner decides the mode; "when to switch" is in its contract |
| `detector` | reveals stealthy units within a reach | goes with the force that faces stealthy units; is a priority target for the opponent |
| `spawner` | its effect comes through units it creates | its spawned units are owned by its logic (section 2.5) |
| `spawned` | created by another unit, not bought | owned by its parent's logic; left out of the bands (section 2.6) |
| `temporary` | a timed life, or rebuilt by its parent | its loss is counted apart (section 6) |
| `consumed` | spent when it acts (it explodes, it becomes a building, it is fired) | used where one use is worth its cost |
| `energy` | spends a per-unit resource that regenerates | energy left full is wasted, as a full store is (LOOP.md section 6): the owner spends it |
| `area_denial` | denies an area rather than killing a target (mines, burrowed ambushers, zones, terrain blocks, persistent area damage) | placed where the enemy must pass; the enemy's logic paths around ours |
| `decoy` | looks real and is not (illusions, dummies) | used to draw fire or to scout; a seen enemy may be a decoy (the information tiers say how sure) |
| `teleport` | repositions far in an instant (blink, jump, recall) | threat estimates count where it can appear, not only where it is |
| `sortie` | must return to a base to rearm or refuel | plans the way back; the base counts as its support |
| `stealthy`, `disguised` | its visibility (section 2.2) | positions and routes that keep it unseen |
| `terrain_free` | flies, jumps cliffs or is amphibious | paths and positions others cannot use |

### 2.5 Changes during a game: modes, transitions and upgrades

A unit is not always the same unit:
- **Modes.** A type may have several modes (siege and mobile, air and ground, burrowed and unburrowed, cloaked and
  visible, transformed). **Each mode is classified on its own**: its domain, visibility, class and
  attributes. `class_of(U)` reads the current mode. The switch takes time, during which the unit is weak; that time is
  on the tempo axis.
- **Transitions.** A unit may turn into another type (a morph), several units into one (a merge), or a unit into a
  building. The time in between (an egg, a cocoon, a warp-in) is a state of its own: defenceless, immobile, timed. The
  owner table (section 3.4) handles a transition: the old owner lets go, the transition holds the unit, and the new
  type is offered to its class's owner.
- **Spawned units.** Units created by another unit (launched fighters, swarm units, summoned turrets, illusions,
  temporary workers from a calldown) are owned by their parent's logic, unless their class is declared to act alone (a
  disguised scout).
- **Upgrades.** A range or speed upgrade can move a unit into another class: in the cross-checked game two units reach
  the fire-support band only with their range upgrades. The classification is made **per upgrade state**, and the host
  re-reads a unit's class when an upgrade finishes.
- **Calldowns** (an ability that creates a temporary unit or effect somewhere: a sensor sweep, a strike, a temporary
  worker) are classified as temporary units where they create one, and are otherwise effects of their caster.

### 2.6 Relative tests and their parameters

- **Against the units it faces.** "Top band", "bottom band" and "outranges" are read against the opponent's roster: the
  units that can hit this unit's domain (per weapon and target domain), weighted by how often the opponent fields them
  (from games or the best players' replays) where that is known, by the whole roster otherwise. A threshold in absolute
  numbers would not carry from one game to another.
- **Per theatre and tier.** The bands are read within one **theatre** (land, with amphibious and hovering units; naval,
  surface and subsurface; air) and against the same or a lower **tier** of technology. One band over a whole roster
  fails: the ships' ranges put "long range" out of every land unit's reach, so land artillery came out as line units,
  and cheap units came out as scouts and tanks.
- **What goes into the bands.** Costed units only: spawned and temporary units are left out (one cheap spawned unit can
  move every percentile). A morphed unit's cost includes the unit it was made from.
- **Damage with the bonuses.** A specialist's worth is its damage against its favoured targets; base damage alone
  undervalues it. Damage is read per target property, and the tests use the best case unless they name a target.
- **Parameters.** Every band and threshold is a parameter of the classification (for example `class.top_band = 0.8`,
  a percentile), recorded with the result, so a search can vary them and a reader can see why a unit is where it is.
  **Comparisons are strict, with a stated tie rule**: many units share exact values (a few standard speeds are common).
- **The default class is `line`.** A unit that is armed and mobile and passes no other test is `line`. A unit with no
  sustained damage is classified by its abilities; one that passes no test is reported, never placed silently.
- **Overlaps.** A unit passing two class tests is `multi_role` with both classes; its primary class is the one its
  owners pick most often in the game's record (a commander that builds and fights: `worker`, `key_piece` and `line`).
- **A class may be empty.** A game of perfect information has no `scout`; a game where every attack moves into the
  target's square has no `fire_support`; a game that is not lost with any single unit has no `key_piece`. An empty
  class needs no logic.
- **Checked by measurement.** The tests are a first reading. The unit analysis confirms them with duels (a `microable`
  unit gains measurably from control; a `tank` outlasts its cost) and with what the best players do (do they keep the
  long-range unit back; do they mass it). Where the measurement disagrees, the measurement wins and the test is
  changed. What the cross-checks of two large real-time games found:
  - **settled by the statistics:** fire support (per weapon domain, with upgrades, per theatre and tier), scouts,
    fragile units, detectors;
  - **not settled by them alone:** units without sustained damage (classified by abilities); `tank` (durability per
    cost alone takes in cheap units, durability with low damage misses the real tanks: absolute durability within the
    theatre and tier, armour, per-population durability and the duel decide); `raider` (speed and fragility miss
    raiders that rely on bonus damage or stealth, and a durability limit drops the sturdier fast ones); `microable`
    (fire on the move is rarely in the statistics: the duel decides); `committed` (a turret's turn rate is rarely in
    the statistics);
  - **errors ruled out:** speed taken for scouting, sight per cost alone taken for scouting, base damage for
    specialists, a morph's own cost for its cost, spawned units in the bands, one range for all of a unit's weapons,
    one band over every theatre and tier, ties at a percentile;
  - **judged, not tested:** the units whose use the data cannot show (shields and interceptors, spies and decoys,
    carriers and their drones, mines and walls, builder flags that mislead) are classified by a stated judgement,
    recorded with the reason beside the tests' results.

## 3. How Taclang maps it

### 3.1 The binding opts in

A binding that classifies its units says so, names its domains, and carries the classification the unit analysis wrote,
one `classify` line per group of kinds (usually a generated binding file):

```tacl
binding rts {
  taxonomy    domains ground, surface, subsurface, low_air, high_air;
  classify    rifleman, grenadier: unit ground line;
  classify    long_gun: unit ground fire_support with committed, fragile;
  classify    hunter: unit ground line with raider, specialist(armoured);
  classify    drone: unit low_air stealthy scout;
  classify    hero: unit ground key_piece, worker, line with elite, multi_role;
  classify    mine_shaft: infrastructure ground economy with resource_spot;
  class       transport follows line;                  -- a class run by another's logic (section 3.4)
}
```

A `classify` line reads: the kinds, `unit` (it moves) or `infrastructure` (it stands still), the domain (one the
`taxonomy` line names), the visibility where it is not `visible`, the classes with the primary one first (more than one:
multi-role), and the attributes after `with` (`specialist` with its target). The checker refuses an unknown domain,
class, attribute or visibility, a kind the binding does not declare, and a kind classified twice. A binding without
`taxonomy` is untouched, and none of these words shadows its own names (the core vocabulary does not grow).

### 3.2 The reads

The language itself has no read of a class. A binding declares those its texts need as queries, with enums for the
classes, domains and attributes (`enum unit_class { line, scout, fire_support }; query class_of(unit): unit_class;`),
and its host answers them from the classification. The usual ones:

| Read | Answer |
| --- | --- |
| `domain_of(U)` | the domain a unit fights from in its current mode |
| `mode_of(U)` | its current mode (a value of the binding's modes) |
| `classes_of(T): set(unit_class)` | every class a type qualifies for (in its current mode and upgrade state) |
| `is_class(T, C): bool` | the type qualifies for class C |
| `has_attr(T, A): bool` | the type has attribute A (`specialist` with its target: `has_attr(T, specialist(large))`) |
| `hits(T, U2): bool`, `sees(T, D, V): bool` | the engagement matrix, per pair of types; per domain and visibility for sight |
| `class_of(U): unit_class` | the class our unit acts as now: the one its owner picked (section 3.4); its primary class when unowned |
| `parent_of(U)` | the unit that spawned it, or none |
| `enemy_is_class(E, C, tier)` | the same for an enemy unit, at an information tier |
| `own(C)` | every unit of ours of class C: `own(fire_support)` |

### 3.3 Energy is spent

A unit's energy is a per-unit renewable resource. The binding may declare it as LOOP.md section 6 declares resources,
and the root's spend policy then covers it: energy held full for longer than its policy allows is `unspent`, and some
form must answer it (check 71 applies per resource, so per energy kind).

### 3.4 Every class is owned

**The rule** (check 72): where the texts have a root strategy, for every class that at least one of our unit types
qualifies for, as its primary class or another, some form owns it:
- a rule, goal or reaction with the clause `owns class C, ...` (its actions are these classes' logic), or
- a declared fallback in a binding form: `class transport follows line` (the class is deliberately run by another's
  logic, and the record says so) or `class covert follows none` (the program fields no such units, on purpose). A
  version's texts may declare their own fallbacks in a `binding` block of theirs.

A class without any of these is an error: its units would be ordered by whatever logic happens to take them. A set of
texts without a root (a library, a test's rule set) runs no loop and is not asked.

**One owner per unit.** A unit is owned by one form instance at a time, through the claims the language already has
(REFERENCE section 1: priorities, then score; `inertia` and `switch margin`). A multi-role unit is offered to the
owners of each of its classes; the instance that takes it fixes `class_of(U)` until it lets go. A modal unit keeps its
owner across a mode switch its owner ordered; a transition (section 2.5) hands it on. A spawned unit is owned by its
parent's owner.

**Cross-class orders** (check 73, a warning): a form that owns class C and binds (its `each`) units of a kind none of
whose classes it owns, without wanting them (for example the line's push giving orders to the scouts near it), is
reported, with the classes it reached.

### 3.5 Roles are filled by classes

```tacl
role battery "the long-range guns of a front" fill class fire_support
role screen  "the units that keep threats off a battery" fill class line | class line with tank
role eyes    "the detectors that go with the army" fill class scout with detector
```

`fill class C` takes the kinds of class C; `with A` narrows it to an attribute.

### 3.6 Parameters per class, with fallback

A parameter may be indexed by unit type and fall back through the layers:

```toml
# params: how long a fire-support unit stays after its last target
[rts.stay_s]
default      = 10       # every class
fire_support = 30       # the class
committed    = 40       # an attribute, before the class
long_gun     = 45       # one unit type, before everything
```

A text reads it through a query of the binding, `stay_s(type_of(U))`; the host resolves type, then attribute, then class,
then default, and records which level gave each unit its value. This is where inheritance belongs in Taclang: in data,
one level per layer, never in code.

## 4. Two small examples

**A real-time game** (schematic): the fire support stays in range and leaves only from a closing threat.

```tacl
goal hold_battery "fire support stands at its maximum range from its target and stays there"
  scope    any
  each     T in targets_in_reach(fire_support)
  score    0
  wants    battery: rts.battery_n long_gun
  give by  dist(pos(U), enemy_pos(T, remembered))
  do       stand_off(unit: battery, from: enemy_pos(T, remembered), at: range_of(type_of(U)))
  inertia  rts.battery_inertia
  owns     class fire_support
  priority P2

rule battery_leaves "fire support moves only from a threat closing on it"
  scope    any
  each     U in own(fire_support) : closing_threat(U, fear(type_of(U)))
  do       move(unit: U, to: away_from(closing_threat_pos(U), range_of(type_of(U))))
  owns     class fire_support
  priority P1
```

**A turn-based game** (schematic): the healer serves the most valuable wounded unit it can reach this turn and stays
out of reach of the enemy.

```tacl
rule heal_most_valuable "a support unit heals the dearest wounded unit in its reach, from a tile no enemy reaches"
  scope    any
  each     H in own(support)
  where    W = argmax over V in wounded_in_reach(H) of value(V)
  do       heal(unit: H, target: W, from: safest_tile_near(W, H))
  owns     class support
  priority P2
```

## 5. Common mistakes

| Mistake | What goes wrong | What catches it |
| --- | --- | --- |
| A class with no logic of its own | its units are taken by logic written for others (the long-range unit moved with the line) | check 72 |
| One rule giving orders to every class near it | the push reaches the batteries and the scouts | check 73 (warning); the record's owner per order |
| Ranking units across classes | the "most versatile unit" is a scout nobody masses | the unit analysis ranks within class and domain |
| Absolute thresholds | the classes do not carry to another game, or to a balance change | relative tests (section 2.6) |
| A modal unit classified once | the sieged gun is moved with the line, the burrowed ambusher is sent to walk | classification per mode (section 2.5) |
| Speed taken for scouting | fast fighters become scouts | the scout test reads sight per cost (section 2.3) |
| Base damage for specialists | the anti-armour unit looks weak, the anti-light raider looks like a tank | damage per target property with the bonuses (section 2.6) |
| A morph's own cost taken for its cost | its durability and damage per cost come out up to twice as high | cost including the source (section 2.1) |
| Spawned units in the bands, or their losses counted as losses | one cheap spawned unit moves every percentile; free losses inflate the loss count | spawned units out of the bands; their losses counted apart (section 6) |
| The key piece used as a line unit | the game is lost to a risk nobody budgeted | its own logic, with a risk budget (`key_piece`'s contract) |
| A multi-role unit owned twice | two forms order it in turn (it walks back and forth) | one owner per unit (claims); the record of handovers |
| A role filled by any unit | a repair unit holds the line | `fill class ...` |
| No detector with the army | stealthy units cannot be fought | "who detects for us" in the contract (section 2.3) |

## 6. What a host must do

- **Load the classification** with the texts: the data file (per type, mode and upgrade state), its parameters and its
  version. It is read once; no think computes a class. A finished upgrade re-reads the class of the units it affects.
- **Keep the owner of every unit** (one table for goal instances, groups, a model's orders, holds such as a retreat,
  transitions and spawned units), with the class and mode it acts in.
- **Record**, per think: the owner and class behind every order, every handover (from whom, to whom, why), every mode
  switch and every transition. Per game: for each class, the share of its units' time spent under their own logic,
  under another's, and idle; and the losses per class, with spawned and temporary units counted apart. That share is
  the evidence an improvement step needs: a class whose units spend their time under another's logic has a missing or
  weak logic.
- **Print the resolved parameters** per unit type at the start of a game (section 3.6), so every value is traceable.
- **Know where each unit can go** where the game has terrain: per movement class (walking, wheeled, hovering,
  amphibious, floating; flying reaches every place) the connected areas of the map, so a text asks
  `reachable(type, from, to)` before it sends a unit to a place (INFRASTRUCTURE.md section 3.5). A unit sent where its
  class cannot reach stands at the edge, which no other record shows as clearly as its idle time there.

## 7. Where it sits in the improvement process

1. **The unit analysis** (the first step when a game is taken on): measure every axis, compute the engagement matrix,
   classify every type per mode and upgrade state, confirm by duels and the best players' replays, then score the
   versatility **within each class and domain**.
2. **The texts:** one logic per class that occurs, each with its contract's questions answered, its own switch and
   its parameters.
3. **The improvement loop:** a game's record shows per class how much of its units' time ran under their own logic.
   A loss traced to a unit under the wrong logic is fixed by that class's logic, not by an exception in another's.

## References

- NATO, *APP-6, NATO Joint Military Symbology*, and the US Department of Defense, *MIL-STD-2525, Joint Military
  Symbology*: every unit symbol states its battle dimension first (air, land, sea surface, sea subsurface, space), then
  its function.
- US Army, *ADP 3-0, Operations*: the warfighting functions (command and control, movement and maneuver, intelligence,
  fires, sustainment, protection).
- [INFRASTRUCTURE.md](INFRASTRUCTURE.md): the companion guide for what stands still.
- [LOOP.md](LOOP.md): the OODAA loop, the other support element of how Taclang is used; section 6 (resources must be
  spent) is the model for this guide's rule that every class is owned and that energy is spent.
