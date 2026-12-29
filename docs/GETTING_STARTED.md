# Getting started

This guide has two parts. The first reads and changes a small AI that ships with the repository; it needs no game. The
second writes a binding and a host for a game of your own.

You need git, Rust 1.85 or newer with its linker ([details](../examples/bar/README.md#what-you-need)) and Python 3.11
or newer. On Windows write `py` where the commands say `python3`.

## Part 1: read and change the starter AI

### 1. Build the host and check the texts

```sh
git clone https://github.com/taclang/taclang
cd taclang
cargo build --release --manifest-path examples/bar/host/Cargo.toml
python3 examples/bar/play.py check --ai examples/bar/host/v0
```

The **host** is the program that connects Taclang to one game, here the real-time strategy game Beyond All Reason.
`examples/bar/host/v0/` holds the **texts** of a starter AI: eight `.tacl` files, together about 400 lines, and
`params.toml` with every number they use. `check` loads them as for a match: every name must exist, every type and unit
must fit, every loop must be reachable. It reports so many forms in so many loops, and 0 warnings.

### 2. Read a rule

Open `examples/bar/host/v0/army.tacl`:

```tacl
rule attack_wave "when the fighters gathered reach the wave size, all of them attack-move to the enemy's base"
  when     count(gathered) >= bar.wave_size
  do       fight_to(unit: U, to: enemy_base) for U in gathered;
           mark in_wave(U) for bar.wave_s for U in gathered
  owns     class line
  priority P2
```

A **rule** acts whenever its condition holds. Clause by clause:

- What a form leaves out has a default, written in the game's binding (`examples/bar/host/bar.tacl`, the list of all
  names a text may use). Here it is the `scope`: the rule applies in every mode of the game.
- `when`: the condition. `gathered` is a query, a named set defined in `queries.tacl`: our idle fighters at the rally
  point. `bar.wave_size` is a parameter, `wave_size` under `[bar]` in `params.toml`.
- `do`: the actions. `fight_to` is a command of the game, given to every unit `U` of the set. `mark in_wave(U) for
  bar.wave_s` notes a **fact** about each unit, which ends by itself after that time. Other rules read it:
  `gather_army`, above this rule in the file, leaves units in a wave alone.
- `owns class line`: this rule is responsible for the units of the class `line`, the main fighters. The checker uses it
  to find units nobody commands ([UNITS.md](UNITS.md)).
- `priority P2`: when two forms want the same unit, the higher priority wins. P0 is the highest, P4 the lowest.

A rule keeps no state of its own. The host asks it again at every **think**, once a second here.

### 3. Read a goal

In `economy.tacl`:

```tacl
goal expand_to_spots "an idle constructor builds an extractor on an open metal spot, the nearest first"
  each     B in idle_builders : class_of(type_of(B)) = constructor
           for S in open_spots
  where    T = extractor_for(B)
  score    -dist(pos(B), S)
  do       build(unit: B, type: T, at: S); mark spot_taken(S) for bar.spot_hold_s
  claims   command(B)
  owns     class worker
  owns     infra_class economy
  priority P3
```

A **goal** weighs candidates against each other. `each` makes one candidate per pair of an idle constructor `B` and an
open spot `S`; the text after the `:` is a filter. `score` says how good each candidate is, the highest first; with the
minus sign that is the nearest spot. `claims command(B)` says that a chosen candidate needs the right to command `B`,
and only one can have it: the first candidate takes the constructor, and the others with the same constructor go away
empty. `where` names a value for the clauses below it.

### 4. Read a reaction

In `defence.tacl`:

```tacl
reaction blocked_spot
  on       refused(U) at P
  do       mark spot_taken(P) for bar.blocked_s
  within   1 thinks
  priority P3
```

A **reaction** answers an event the moment it comes. Here the game refused an order of unit `U` at the place `P`; the
reaction marks the spot, and `expand_to_spots` leaves it alone until the mark ends, because `open_spots` skips every
spot with `spot_taken(S)`. This is the usual way for forms to work together: one marks a fact, another reads it.

The last file to look at is `loops.tacl`. It says which forms run together in a **loop**, how often, and how long each
loop lives. [LOOP.md](LOOP.md) explains it.

### 5. Break something

Taclang refuses a text it cannot be sure of. Make one of these changes in `attack_wave`, run `check` again and undo it:

| Write | The checker says |
| --- | --- |
| `count(gathered) >= 8` | ``army.tacl:38: the literal 8: every number in a rule is a data key, literals 0 and 1 only`` |
| `count(gathered) >= bar.wave_sise` | ``army.tacl:38: the parameter `bar.wave_sise` is not in the data`` |
| `count(gathered) >= bar.wave_s` | ``army.tacl:38: `>=`: a plain number against time`` |
| `count(gatherd) >= bar.wave_size` | ``army.tacl:38: unknown name `gatherd`: not bound here and not declared by the binding`` |

The first is a rule of the language: numbers live in the data, where they can be found, compared and tuned, never in the
middle of a rule. The third works because the binding says that parameters ending in `_s` are seconds. An error refuses
the whole set of texts: a match never starts with half of them. (The line numbers may differ in your copy.)

### 6. Change a number

In `params.toml`, under `[bar]`:

```toml
wave_size = 8
```

With 4, waves go earlier and smaller. Change it and run `check` again: it passes, for this is data and not a rule. What
it does to the play shows in a match; [examples/bar/README.md](../examples/bar/README.md) says how to fetch the game and
play one. After a match the trace names the rule behind every order.

Then change a rule. For example, let a wave also wait until enemies near the base are gone: `intruders` in
`queries.tacl` is that set, so the condition becomes

```tacl
  when     count(gathered) >= bar.wave_size and count(intruders) = 0
```

## Part 2: a binding and a host for your own game

Everything above that is not a Taclang word (`fight_to`, `own(combat)`, `metal`) comes from the **binding** of that
game. Another game gets another binding, and a host written in Rust. This part builds both for an invented greenhouse:
beds dry out, sensors report, and a watering can goes to the thirstiest bed.

### 7. Add the crate

```toml
[dependencies]
taclang = { git = "https://github.com/taclang/taclang" }
# or, from a local checkout:
# taclang = { path = "../taclang" }
```

### 8. Declare the binding

A binding lists every name a text may use, with its type. Put it into `texts/greenhouse.tacl`:

```tacl
binding greenhouse {
  time        steps 1 s;
  information perfect;
  unit        litres: volume;
  mode        day, night;
  role        carrier;
  claim       pump;
  kind        bed: position;
  kind        sensor: asset { dry: bool; };
  kind        watering_can: asset;
  command     water(bed: bed, amount: litres), vent(bed: bed);
  event       reading(sensor, at: bed);
  query       beds(): set(bed) "the beds, in id order",
              thirst(bed): litres "how much water a bed lacks",
              warm(bed): bool "the bed stands in full sun";
  fact        parched(bed);
  param       greenhouse.*;
  param       greenhouse.*_s: number s;
  param       greenhouse.*_litres: number litres;
}
```

- `time steps 1 s`: one step of the game is a second. `information perfect`: nothing is hidden. (In a game with hidden
  information, a query says whether it reads what is `seen` now or what is `remembered`.)
- `unit litres: volume` adds a unit of measure, and the `param` patterns give parameters their unit by the end of their
  name. The checker then refuses `thirst(B) >= greenhouse.parched_s`, litres against seconds.
- `kind`, `command`, `event`, `query` and `fact` are the things of the game and what can be done, answered, read and
  noted.

[REFERENCE.md](REFERENCE.md#3-bindings) lists every line a binding can have.

### 9. Write the rules

`texts/rules.tacl`:

```tacl
reaction note_dry_bed
  on       reading(S) at B
  when     S.dry
  do       mark parched(B) for greenhouse.parched_s
  within   1 thinks
  priority P2

goal water_thirstiest "send a watering can to a parched bed, the thirstiest first"
  scope    any
  each     B in beds()
  when     parched(B) and thirst(B) >= greenhouse.thirst_litres
  score    thirst(B)
  wants    carrier: greenhouse.cans watering_can
  min      wants
  do       water(bed: B, amount: thirst(B))
  claims   units(carrier), pump
  priority P2

rule vent_when_warm "by day, open the vents over the beds in full sun"
  scope    day
  do       vent(bed: B) for B in beds() if warm(B)
  priority P3
```

This binding gives no defaults, so each rule and goal writes its `scope`; `any` is every mode. New here is `wants`: a
goal may ask for units. Each candidate of `water_thirstiest` wants `greenhouse.cans` watering cans in the role
`carrier`, all of them or none (`min wants`).

### 10. Write the host

The crate parses, checks and evaluates. The game's side is yours: a table that names what you implement, and a type that
answers. This is a whole host for the greenhouse:

```rust
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use taclang::binding::Dim;
use taclang::compile::{Effect, Host, HostTable, Val, MILLI};
use taclang::{read_dir, Program};

// The ids are yours: the compiled forms call the host with them.
const Q_BEDS: u16 = 0;
const Q_THIRST: u16 = 1;
const Q_WARM: u16 = 2;
// A thing is `Val::Ent(kind, id)`; the kind is its place in `HostTable::kinds`.
const BED: u16 = 0;
const SENSOR: u16 = 2;

static TABLE: HostTable = HostTable {
    queries: &[("beds", Q_BEDS), ("thirst", Q_THIRST), ("warm", Q_WARM)],
    fields: &[("sensor", "dry", 0)],
    facts: &[("parched", 0)],
    actions: &[("water", 0), ("vent", 1)],
    kinds: &["bed", "player", "sensor"],
    events: &[("reading", &["sensor"], Some("bed"))],
    precision,
    literal: precision,
};

/// Numbers are whole thousandths at run time; a time is rounded to whole steps first.
fn precision(dim: &Dim, v: f64) -> i64 {
    if *dim == Dim::of("time") {
        v.round() as i64 * MILLI
    } else {
        (v * MILLI as f64).round() as i64
    }
}

struct Greenhouse {
    step: i64,
    thirst: BTreeMap<i64, i64>,  // bed -> litres it lacks, in thousandths
    parched: BTreeMap<i64, i64>, // bed -> the step at which its mark ends
}

fn bed_of(args: &[Val]) -> i64 {
    args.first().and_then(Val::ent).unwrap_or(0)
}

impl Host for Greenhouse {
    fn query(&self, id: u16, args: &[Val]) -> Result<Val, String> {
        Ok(match id {
            // A set must come in ascending order; a `BTreeMap` gives it so.
            Q_BEDS => Val::Set(Arc::new(self.thirst.keys().map(|b| Val::Ent(BED, *b)).collect())),
            Q_THIRST => Val::Num(self.thirst[&bed_of(args)]),
            Q_WARM => Val::Bool(bed_of(args) == 1),
            _ => return Err(format!("no query {id}")),
        })
    }
    /// `S.dry`; here sensor n stands in bed n.
    fn field(&self, obj: &Val, _id: u16) -> Result<Val, String> {
        Ok(Val::Bool(self.thirst[&obj.ent().unwrap_or(0)] >= 2 * MILLI))
    }
    fn fact(&self, _id: u16, args: &[Val]) -> Result<Val, String> {
        Ok(Val::Bool(self.parched.get(&bed_of(args)).is_some_and(|end| self.step < *end)))
    }
    fn now(&self) -> i64 {
        self.step
    }
    /// Is this candidate of a goal running already, and when did it last end? This host keeps none.
    fn instance(&self, _goal: &str, _key: &Val) -> (bool, Option<i64>) {
        (false, None)
    }
    fn scope(&self, name: &str) -> bool {
        name == "any" || (name == "day") == (self.step % 24 < 12)
    }
}

impl Greenhouse {
    fn apply(&mut self, effects: &[Effect]) {
        for e in effects {
            match e {
                Effect::Mark { args, ticks, .. } => {
                    self.parched.insert(bed_of(args), self.step + ticks);
                }
                Effect::Call { name, args, .. } => {
                    println!("step {}: {name} {args:?}", self.step);
                    if name == "water" {
                        self.thirst.insert(args[0].1.ent().unwrap_or(0), 0);
                    }
                }
                _ => {}
            }
        }
    }
}

fn main() -> Result<(), String> {
    let params: BTreeMap<String, f64> = [
        ("greenhouse.parched_s", 3.0),
        ("greenhouse.thirst_litres", 2.0),
        ("greenhouse.cans", 1.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let program = Program::compile(&read_dir(Path::new("texts"))?, &params, &TABLE, 1)
        .map_err(|e| e.join("\n"))?;

    let mut house = Greenhouse {
        step: 0,
        thirst: BTreeMap::from([(1, 0), (2, MILLI), (3, 2 * MILLI)]),
        parched: BTreeMap::new(),
    };
    for _ in 0..6 {
        // Observe: every sensor reports, the reaction marks the dry beds.
        for bed in 1..=3 {
            let event = [Val::Ent(SENSOR, bed)];
            let fired = program.reactions["note_dry_bed"].fire(&house, &event, Some(Val::Ent(BED, bed)));
            house.apply(&fired.map_err(|f| f.msg)?.unwrap_or_default());
        }
        // Decide and act: one can, so the best candidate gets it; then the rule.
        let candidates = program.goals["water_thirstiest"].instances(&house).map_err(|f| f.msg)?;
        if let Some(best) = candidates.iter().max_by_key(|c| c.score) {
            house.apply(&best.effects);
        }
        let vents = program.rules["vent_when_warm"].fire(&house).map_err(|f| f.msg)?;
        house.apply(&vents.unwrap_or_default());
        // The game goes on: every bed dries by a litre.
        house.thirst.values_mut().for_each(|t| *t += MILLI);
        house.step += 1;
    }
    Ok(())
}
```

What to notice:

- `Program::compile` reads the texts once. Any error refuses all of them, each as `file:line: message`. Its last
  argument is the highest priority number at which a reaction may act: with 1, a P2 reaction may only mark.
- What a form decides comes back as data. An `Effect` is a mark for so many steps, a command with its labelled
  arguments, a queue action or the start of a task. Applying it is the host's.
- A goal gives candidates with a score and what they want. **Handing out the units is the host's**, here one line.
- Nothing in the crate uses a clock, floating-point numbers or an unordered collection while it decides: the same state
  gives the same decision.

A real host has more to do: loops with their cycles, claims, constraints, a record of every decision.
[LOOP.md](LOOP.md#5-what-a-host-must-do) describes it, and `examples/bar/host/` does it.

### 11. Check without a host

A game's texts can be checked before its host exists, against an empty table:

```rust
use taclang::{check_sources, CheckEnv};

let sources = read_dir(std::path::Path::new("texts"))?;
let sets = [("params.toml".to_string(), params)];
let env = CheckEnv { params: &sets, host: &HostTable::EMPTY, acting_max: 1 };
for verdict in check_sources(&sources, &env) {
    print!("{verdict}");
}
```

Each finding prints as `file:line: error|warning [class] (check N): message`.

## Next

- [LOOP.md](LOOP.md): loops, one think step by step, and what a host must run and record.
- [TASKS.md](TASKS.md): groups of units that work on one thing, from start to end.
- [REFERENCE.md](REFERENCE.md): the whole language, with short forms that make texts shorter (section 15).
- [INTERPRETER.md](INTERPRETER.md): what runs and how, the host interface in full, determinism, reloading.
- The crate's tests (`src/tests*.rs`) run every feature on small invented bindings.
