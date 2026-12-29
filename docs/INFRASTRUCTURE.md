# Infrastructure classes: what stands still, and the logic it needs

This guide is the companion of [UNITS.md](UNITS.md): UNITS.md classifies what moves, this guide what stands still.

A strategy game's things fall into two kinds:
- **units** can move (in their normal mode): they are commanded where to go and what to do, and
  [UNITS.md](UNITS.md) gives them a domain, a class and attributes;
- **infrastructure** cannot move in its normal mode: production sites, resource sites, storage, fixed defences,
  barriers, sensors, shields, strategic weapons. It is decided *where* it stands and *how it runs*, not where it goes.

Every piece of infrastructure is measured once, from its data and against what it faces, and placed like a unit: its
**domain** (where it can be built), its **class** (the logic that owns it) and its **attributes**. The language's rule
is the same as for units: **every infrastructure class that a game has is owned by a logic of its own.** This guide
explains the idea, defines the classes and attributes, maps them onto Taclang, lists the mistakes the checks catch, and
says what a host must do and record.

## 1. The idea

Infrastructure is decided differently from units:
- **Placement is the main decision.** Where a production site stands decides how far its units walk; where a defence
  stands decides what it covers; where a sensor stands decides what is seen. Once built, it does not move to fix a bad
  choice.
- **Operation is the second.** A production site's queue, a converter switched on or off, a weapon's target, a jammer's
  state, a stockpile fired or kept.
- **Protection is the third.** Infrastructure cannot run; it is defended by units, by other infrastructure, or not at
  all. Its loss is often the largest loss in a game (a production site, a resource site, a strategic weapon).

Logic written for units does not fit any of this, and logic written for one kind of infrastructure does not fit
another: a defence is placed where the enemy comes, an economy site where the enemy does not; a sensor wants height and
reach, a production site wants a short way to the front. So infrastructure is classified, and each class gets its own
logic.

**Where the line between units and infrastructure runs.** By the normal mode:
- a thing that moves in its normal mode is a **unit**, even if one of its modes stands still (a gun that deploys, a
  burrowed ambusher): UNITS.md's modes cover it;
- a thing that stands still in its normal mode is **infrastructure**, even if it can be moved slowly or rarely (a
  building that lifts off, a defence that uproots): the attribute `relocatable` covers it (section 2.3).

## 2. The layers

### 2.1 The axes: what is measured per infrastructure type

| Axis | Reading |
| --- | --- |
| cost | in every resource (with the weights the binding declares) and build time; for an upgraded type, including what it was upgraded from |
| durability | health, armour, regeneration; how it can be repaired |
| footprint | the area it takes; whether it blocks paths |
| placement | where it can be built: on land, on water, under water, on a resource spot, inside a territory (power field, creep, borders), in range of something it needs |
| output | what it produces per second or per turn: units, resources, research, capacity |
| upkeep | what it consumes to run (power, energy, a resource per second or per turn) |
| coverage | its reach: weapon ranges (per target domain), sight, sensor and jamming ranges, a shield's radius, a build radius |
| tempo | reload, a stockpile's build time, activation and switch times |
| abilities | as data with their effects, as for units: build, repair, rearm, detect, jam, shield, intercept, teleport, research, provide capacity |
| value at risk | its cost share of all infrastructure, what is lost with it (the production it carried, the capacity it gave), a loss condition |

### 2.2 Domain and visibility

Infrastructure uses the domains of units (UNITS.md 2.2) for **where it stands**: `ground`, `surface` (on water),
`subsurface` (under water), and in some games `space`. The visibility values are the same (`visible`, `stealthy`,
`disguised`). The engagement matrix of UNITS.md includes infrastructure: which units and which infrastructure can hit
it, and which it can hit.

### 2.3 Classes: what it is for, and the logic it demands

Every infrastructure type has one primary class. A type that qualifies for several is multi-role (`multi_role`), and
its owner decides which role it serves.

| Class | Default test | The questions its logic must answer | Examples |
| --- | --- | --- | --- |
| `production` | produces units | where to place it (the way to where its units are needed); what to produce, in which order (the queue); when to build another; how to protect it | factories, barracks, shipyards, airfields that build |
| `economy` | gathers, extracts, generates or converts a resource | where (which resource spots, how far from danger); how many; when to convert or switch off; how to protect it | extractors, mines, farms, generators, converters |
| `capacity` | raises a cap or stores (population, storage, power) | how much capacity ahead of need; where (out of the way, not a single point of failure) | storage, supply buildings, houses, power relays |
| `construction` | builds or repairs from where it stands | where (its build radius over what it should build); what it assists | construction turrets, repair towers |
| `technology` | researches or unlocks (upgrades, new types) | what to research, in which order; when its cost pays | research labs, academies |
| `service` | serves units: repairs, rearms, refuels, heals, upgrades them | where (on the way back from the front); which units it serves first | repair pads, airfields, docks, hospitals |
| `defence` | armed: fights what comes into its reach | where (on the enemy's way, covering what matters, layered); which targets first; what covers its blind spots | towers, bunkers, fixed guns, anti-air sites, mines |
| `barrier` | blocks movement, unarmed | where (the paths to close or narrow); what it funnels the enemy into | walls, gates, obstacles |
| `sensor` | sees, detects or jams (counter-sensor) | where (reach and height, the approaches); what it reveals or hides | radar, sonar, cameras, detectors, jammers |
| `protection` | protects others: shields, intercepts missiles, cloaks an area | what stands under it; when it is spent (a stockpile, an energy budget) | shields, anti-missile sites, cloaking fields |
| `strategic` | strikes far beyond its own surroundings: armed with a reach several times the units' 90th percentile range in its theatre, or a missile that reaches anywhere (a defence that merely outranges its attackers is `defence` with `long_reach`) | which target (the value), when (the window, the stockpile), from where (out of the enemy's reach) | long-range cannons, missile silos |
| `transit` | moves units between places | which ends; when to use it; how to protect both ends | teleporters, tunnels, gates, harbours that ferry |
| `headquarters` | its loss ends the game, or costs out of proportion; often also production and economy | its risk budget; how much defence it needs; whether a second one is worth it | command centres, capitals, main bases |
| `decoy` | built to be mistaken for something else | what it imitates, where it draws the enemy's effort | dummy buildings |

The questions are each class's **contract**, as for units. Two questions belong to every class: **where to place it**
and **who protects it** (units of a class, other infrastructure, or nobody, by choice).

### 2.4 Attributes

| Attribute | Default test | What it changes in the owning logic |
| --- | --- | --- |
| `hardened` | durability per cost in the top band | placed where it takes fire first |
| `exposed` | durability per cost in the bottom band | placed behind others, or protected |
| `upkeep` | consumes a resource to run | switched off when the resource is short; its output weighed against its upkeep |
| `needs_territory` | can only be built (or only works) inside a territory: a power field, creep, borders, a grid | its territory's providers are protected with it |
| `resource_spot` | can only be built on a resource spot | the spots decide where it stands; spots are contested |
| `relocatable` | can be moved, slowly or rarely (lifts off, uproots, packs up) | moved when its place becomes worthless or untenable; while moving it is a weak unit |
| `modal` | has modes (pop-up and armoured, on and off, open and closed) | the owner decides the mode |
| `stealthy`, `disguised` | its visibility | placed where it is not found; revealed by detectors |
| `specialist(X)` | can hit only X (air, under water, ground) | covers against X only; needs other defences for the rest |
| `long_reach` | its weapon outranges the units that attack it | placed so that its reach covers the approaches; units screen it against what outranges it |
| `area_denial` | denies an area rather than killing a target | placed where the enemy must pass |
| `consumed` | spent when it acts (a mine, a missile) | used where one use is worth its cost; restocked |
| `stockpile` | builds up charges that it fires or spends | the stock is spent (LOOP.md section 6), not hoarded |
| `detector` | reveals stealthy units within a reach | covers the approaches stealthy units take |
| `jammer` | hides our things from the enemy's sensors | covers what must stay unseen |
| `elite` | dear (cost in the top band) or unique | its protection comes first |
| `key` | its loss changes the game (a loss condition, the last production site of a kind) | never left unprotected |
| `multi_role` | qualifies for two or more classes | the owner decides which role it serves |

### 2.5 Changes during a game

- **Upgrades.** A type may be upgraded into another (a stronger extractor, a fortified tower): the classification is
  per type and upgrade state, and the upgrade is a transition (its old owner lets go, its new class's owner takes it).
- **Capture.** In games where infrastructure can be captured, it changes side: it is offered to our class's owner when
  we take it, and counted lost when they do.
- **Relocation.** A `relocatable` type that moves is, while it moves, under a transition's hold (a weak unit with no
  class logic of its own); it returns to its class's owner where it stands again.
- **Under construction.** A building being built is a state of its own: it gives nothing yet and is often weaker.

### 2.6 Relative tests

As for units (UNITS.md 2.6): bands are read against what the type faces, **the same theatre** (land or water) and **the
same or a lower tier** (one band over every theatre fails as it does for units); spawned or temporary things are left
out of the bands; every band and threshold is a parameter, recorded with the result; comparisons are strict, with a
stated tie rule; a class may be empty; and the tests are a first reading that measurement corrects. For `defence` and
`long_reach`, "outranges" is read against the units that attack it, per weapon and target domain.

## 3. How Taclang maps it

### 3.1 The binding opts in

The `taxonomy` declaration of UNITS.md covers both kinds; its `classify` lines place every type as a unit or as
infrastructure:

```tacl
binding rts {
  taxonomy    domains ground, surface, subsurface, low_air, high_air;
  classify    barracks: infrastructure ground production;
  classify    mine_shaft: infrastructure ground economy with resource_spot;
  classify    watchtower: infrastructure ground defence, sensor with long_reach;
  infra_class decoy follows none;                -- this program builds no decoys, on purpose
}
```

The infrastructure classes and attributes are the values of sections 2.3 and 2.4; the checker refuses others.

### 3.2 The reads

As for units (UNITS.md 3.2), these are queries a binding declares where its texts need them, and its host answers:

| Read | Answer |
| --- | --- |
| `is_unit(T): bool`, `is_infrastructure(T): bool` | the kind of a type |
| `infra_class_of(S): infra_class` | the class a piece of our infrastructure serves now (its owner's choice for a multi-role one) |
| `infra_classes_of(T): set(infra_class)` | every class a type qualifies for |
| `has_infra_attr(T, A): bool` | the type has attribute A |
| `own_infra(C)` | every piece of our infrastructure of class C |
| `coverage(S)` | its reach: weapon, sight, sensor, jamming or shield radius, by what it covers |
| `enemy_is_infra_class(E, C, tier)` | the same for an enemy structure, at an information tier |

### 3.3 Every class is owned

**The rule** (check 74): where the texts have a root strategy, for every infrastructure class that at least one of our
types qualifies for, some form owns it: its **placement** (where to build the next one) and its **operation** (what it
does once built). The existing forms carry most of it:
- production's operation is the production queue (REFERENCE section 9);
- resources and stockpiles are spent by the spend policy (LOOP.md section 6);
- placement is a goal or rule with `owns infra_class C` whose actions are build orders;
- a deliberate fallback is declared in the binding: `infra_class decoy follows none` (this game does not use decoys,
  and the record says so).

A class without an owner is an error: its pieces would be built wherever a worker happens to stand, or not at all.

**Protection.** Each class's contract asks who protects it. A text that answers "units of class C" names the goal
that guards it; the host records, per game, how much of each class's value was lost unprotected.

### 3.4 Parameters per class, with fallback

As for units (UNITS.md 3.6): a parameter may be indexed by type and falls back from the type to its attributes, its
class and the default; a query of the binding reads it (`defence_spacing(type_of(S))`).

### 3.5 Terrain: reach and line of fire

Placement is decided on the ground, and two facts of the ground decide whether a place works at all:

- **Reach by movement class.** A worker sent to build at a place its movement class cannot reach (an island for a
  walker, a plateau above a cliff for a wheeled unit) stands at the edge and does nothing; every rule that sends a unit
  somewhere asks first. A host computes, once per map, the connected areas of every movement class from the terrain
  (slope, water depth, terrain types, the class's footprint, the same tests its game applies to a moving unit) and
  answers `reachable(type, from, to)` and `reachable_near(type, from, to, distance)` (a worker builds from a distance).
  A type that flies reaches every place; one that cannot move none.
- **Line of fire.** A direct-fire defence placed in a hollow fires at nothing beyond its rim; on the rim it covers the
  whole ground around it. A host that knows the terrain height answers `ground_height(place)`, whether a weapon of a
  type at one place has a straight line clear of the ground to another (`fire_clear(type, from, to)`), the share of the
  ground within the type's reach it has such a line to (`fire_share(type, place)`), and the place near a point where
  that share is highest (`fire_place(type, place, distance)`). An indirect-fire weapon (an arc) is less bound by it.

A host that does not know the terrain answers as before: every place reachable, every line clear. So a text written for
it runs on such a host unchanged, and the same text gains the tests where the host has them. The record keeps, per
armed piece of infrastructure, how often it fired and when it last damaged anything: a defence that never fires while
enemies pass within its reach is placed wrong.

## 4. An example (schematic)

```tacl
goal place_defence "a defence covers the approach to an exposed resource site, from where the enemy came last"
  scope    any
  each     X in own_infra(economy) : exposed_to_raids(X) and not covered(X, defence)
  score    value_at_risk(X)
  wants    none
  do       build(type: best_of(defence, against: raiders_seen_near(X)),
                 at: on_the_way(last_raid_path(X), X))
  owns     infra_class defence
  priority P2
```

## 5. Common mistakes

| Mistake | What goes wrong | What catches it |
| --- | --- | --- |
| Infrastructure classified with the units | a static defence is "a unit that cannot move"; unit logic sends it nowhere, nobody places it | the two kinds (section 1) |
| A class with no owner | its pieces are built wherever a worker stands | check 74 |
| Placement without protection | the dearest losses of a game are unguarded production and resource sites | "who protects it" in every contract; the record of losses unprotected |
| A long-reach defence treated like a short one | it is placed at the front, where attackers that outrange nothing still reach it | `long_reach`; placement covering the approaches |
| A stockpile hoarded | missiles, charges or a superweapon's shot never used | `stockpile` and the spend rule |
| Upkeep ignored | converters and consumers run while their resource is short | `upkeep`; the operation's on/off decision |
| A relocatable structure treated as a unit | it wanders with the army, out of its covering place | infrastructure with `relocatable` |
| A direct-fire defence placed in a hollow | its line of fire ends at the rim; enemies pass in its reach unharmed | `fire_share` at placement; the record of its fire (section 3.5) |
| A worker sent to a place its movement class cannot reach | it stands at the edge of the water or the cliff, idle | `reachable_near` before the order (section 3.5) |

## 6. What a host must do

- **Load the classification** with the units' (UNITS.md section 6): per type, unit or infrastructure, class,
  attributes, upgrade state.
- **Keep the owner** of every piece of infrastructure (its placement goal and its operating form).
- **Know the terrain** where the game has one: per movement class its connected areas, the ground's height and the line
  of fire over it (section 3.5), and per armed piece how often it fired and when it last damaged anything.
- **Record**, per game: what was built where and by which class's logic; each class's output and upkeep; the value lost
  per class, and how much of it was lost unprotected.

## 7. Where it sits in the improvement process

1. **The infrastructure analysis**, beside the unit analysis: measure every axis, classify every type, confirm by the
   best players' placements (where do they put defences, sensors, production).
2. **The texts:** one logic per class that occurs, each answering its contract, with its own switch and parameters.
3. **The improvement loop:** losses traced to badly placed or unprotected infrastructure are fixed in that class's
   placement or protection logic.

## References

- [UNITS.md](UNITS.md): the units' classes, domains, attributes and relative tests, which this guide follows.
- [LOOP.md](LOOP.md): section 6 (resources must be spent) covers stockpiles and upkeep; REFERENCE.md section 9 the
  production queues that run production infrastructure.
