# Taclang

Taclang (short for "tactics language") is a language similar to [LEAN](https://lean-lang.org/) with the aim to formally describe strategy and tactics of video games. A
text is a set of forms: rules (triggered behaviour), goals (what is worth doing, one instance per candidate, each with a
score and the units it wants), reactions (answers to events), constraints (refusals and fixes of other forms' actions)
and loops that run them in an observe, orient, decide, act, assess cycle. The language names no game: each game
supplies a **binding**, its vocabulary written in Taclang, and a **host**, the code that answers the binding's queries
and applies the actions the texts decide.

This crate is Taclang's parser, static checker and compiler. The checker resolves every name against the binding,
checks types and units of measure (seconds never compare with distances), and refuses literal numbers: every tunable
value is a parameter of the game's data. The compiler lowers each form once into Rust closures over fixed-point
integers, so a compiled program is deterministic by construction: no floats at run time, no clock, no hash-map order,
sets in the host's ascending order. What the program decides comes back as plain data (goal instances with their
scores, and effects such as marks and commands) for the host's own runtime to allocate and apply.

## Purpose

Taclang has two aims.

1. **A formal language for strategy and tactics.** Strategy and tactics are today written down in prose (guides,
   doctrine) or buried in game-specific AI code, each in its own style and structure. Taclang gives them a formal
   language: a checked grammar, typed names, units of measure and deterministic meaning, so that a plan can be stated
   precisely, checked before it runs, compared with another and improved step by step, whatever the game. The same
   kinds of rules, goals, reactions and loops serve every game; each game adds only its own vocabulary.
2. **Strategy and tactics that a language model can improve, step by step.** Language models can reason about a game's
   strategy, but playing it directly suits them poorly: each decision is slow and costly, their play drifts over a long
   game, and what they learn is gone when the game ends. Taclang turns their reasoning into texts that play fast and
   consistently and keep what was learned, and makes improving those texts a systematic process: version X of the AI's
   Taclang texts plays alone; a language model then analyses the games in detail and writes version X + 1.

   ```text
   T(X+1) = improve(model, T(X))      kept if  gain(T(X+1), T(X)) passes the gate
   ```

   `improve` happens between games; the model does not play. Its analysis follows a fixed list of criteria and asks the
   same of both sides: where each phase was won or lost, what caused each large loss and what lay behind that cause,
   which units and builders stood idle, what each side's strategy lives on and what could take it away, and what went
   well and can become a rule. It looks at the recorded situations themselves, not only at the numbers. A finding ends
   in a change to the texts and a test on the recorded moment that showed it.

   Which form of `improve` works best depends on how strong the texts already are. In the worked example, the real-time
   strategy game Beyond All Reason, the texts began as a conversion of BARb, the game's built-in AI, into Taclang. Live
   play came next: the model commanded through the texts during the game, and what it learned went into them after each
   game. That lifted texts that still lost to where they beat BARb at its "hard" level. From there on, the detailed
   analysis of games that the texts play alone has brought the most progress.

   A candidate for version X + 1 is kept when its measured advantage over
   version X, paired on fresh games, passes a gate fixed in advance; **the user decides**, or sets the rule that
   decides, when a candidate replaces the current AI. Wins are the final test, but a gate on win rates alone resolves
   only very large differences at any affordable number of games. So the gate reads a paired measure that can resolve
   the change's effect, and long games check that the measure turns into wins. The aim is automated improvement that
   reaches a higher skill level than AI written by hand. It does not try to match reinforcement learning,
   but it keeps one advantage over it: explainability. However large the texts grow, every decision traces back to a
   named rule, the facts it read and the threshold that tipped it; any decision can be replayed, stepped through and
   changed at a known place, as in any large software project. A neural network with billions of parameters may be
   deterministic too, but its decisions cannot be traced to rules, and it cannot be debugged or corrected at a known
   place like a program.

### The improvement process

What the process needs from a game: records of both sides over time, the ability to replay a recorded game from any
moment with one change (a fork), an outcome measure that splits into parts (resources gained and lost, or a position
evaluation), and a reference to learn from (the opponent itself, a copy of it, or recorded strong players).

**Measure before changing**
- **Where the game is lost.** Split the outcome's change over each phase into its parts, by asset class, from an
  even position. The largest part is where the work goes; tactics are not worth testing before this is known.
- **The noise of a comparison, by horizon.** The spread of a paired difference grows with the time since the two
  games parted, and its rate can change by phase. Measure it once, and plan every test by it: the effect a sample can
  resolve, and the sample an effect needs.
- **A value of the position at a phase boundary.** Fit what a position is worth later from the outcome measure at
  that moment plus the state it misses (unused resources, exposure, tech), and check it on held-out games. Errors
  compound: the target of an early change is a position that carries, not a number that looks good at the boundary.

**Learn from what beats you**
- For each cause of loss, first measure how the side that does it right handles the same situation, on the same
  measure: the opponent, strong players, or a copy of the opponent. Copy the mechanism with its preconditions, not a
  whole style.
- **Judge on the exchange.** For anything both sides contest, measure both sides, ours lost against theirs destroyed,
  never our side alone. A rule that saves our losses by giving up the opponent's passes every one-sided test.

**Predict and register before playing**
- Each change states its predicted effect, before it is built, as a product: situations a game in which it can act,
  times the share in which it acts as meant, times the gain where it acts, times how far that gain carries. It has a
  range.
- It also states its refutation tests (the conditions under which its mechanism failed), one primary measure and
  horizon, the sample, and the verdict rule.
- An engine-free replay of recorded games through the candidate counts how often it would act, before any game is
  spent.
- The predictions are scored against the results, so the model's calibration is known.

**Test paired, with the cheapest instrument that resolves the effect**
- Candidate and current version play the same fresh starts, forked at the moment the change begins to act.
- A small change is judged by its own local measure in the situations where it acts; full games are used only where
  the noise law says they can resolve the prediction.
- A simulator's or sandbox's effect sizes count only after its validity has been measured on the candidate's own
  rebuilt real situations.

**The gate**
- **The user decides, or sets the rule that decides.** The rule is fixed in advance. For example: keep the candidate
  if no refutation test fired and the posterior mean of its paired advantage, under a prior over the effects of past
  changes, is above zero.
- A first result that looks large is replicated on fresh starts before it is kept, because the largest of many results
  overstates its true size.
- **Held-out games.** Every test plays starts the model never saw. The gate should also play opponents, opponent
  builds, levels, maps or openings the model never trained against, so the texts cannot win by learning one opponent's
  quirks. The same direction in different environments counts as validation.
- **Wins are the final test.** Long games of the promoted version against the previous one check that the measured
  advantage turns into wins.

**Keep the evidence**
- **A reference as a sensor.** Keep a reference AI (a copy of the opponent, or an earlier version known to be good)
  and compare every new version with it, mechanism by mechanism. Where the new version is worse beyond noise, a past
  change likely broke something; the version history says which.
- **The model only improves; the AI plays alone.** The model works on the texts between games. A candidate is always
  judged by playing **without** the model, so a promotion shows that the Taclang texts are stronger, not the model.
- **Every change says why.** Each change records its reason, its prediction, and the games and measures that support
  it, kept with the version.
- **Every decision is traceable.** Each game's record shows which rule made each decision, readable afterwards.
  [docs/LOOP.md](docs/LOOP.md#the-decision-trace) describes what a host records in each think to make this so.

## A short example

A binding declares the names; the rules use them (an illustrative greenhouse):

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
```

The host compiles the texts once and calls the forms each think:

```rust
let program = Program::compile(&sources, &params, &TABLE, 1).map_err(|e| e.join("\n"))?;
let water = &program.goals["water_thirstiest"];
for instance in water.instances(&greenhouse).map_err(fault)? {
    println!("{:?} scores {} and wants {:?}", instance.key, instance.score, instance.wants);
}
```

## Build and test

With a stable Rust toolchain (the library needs Rust 1.82 or newer; the tests and examples 1.85):

```sh
cargo build
cargo test
```

## A complete example: Beyond All Reason

[examples/bar](examples/bar/README.md) lets Taclang texts play the real-time strategy game Beyond All Reason. One script
checks the texts, fetches the game and plays a match against BARb, the game's built-in AI. Checking the texts needs no
game. It holds two AIs and the host that runs them:

- **[The full AI](examples/bar/ai_barb/README.md)**: the complete, current version of our AI, the result of the
  improvement process above. It consistently beats BARb at its "hard" and "hard_aggressive" levels on two maps
  ([how strong it is](examples/bar/README.md#how-strong-it-is)), and you can
  [play against it yourself](examples/bar/README.md#play-against-it).
- **The starter AI**, about 450 lines: small enough to read in one go and to change as a first step
  ([docs/GETTING_STARTED.md](docs/GETTING_STARTED.md)).

## Documentation

- [docs/GETTING_STARTED.md](docs/GETTING_STARTED.md): read and change the starter AI, then write a binding and a host for
  a game of your own.
- [docs/LOOP.md](docs/LOOP.md): the OODAA loop: observe, orient, decide, act, assess; the loop levels, one think
  step by step, common mistakes, and what a host must run and record.
- [docs/TASKS.md](docs/TASKS.md): owners and tasks: groups of units that work on one thing, from start to end.
- [docs/UNITS.md](docs/UNITS.md): unit classes: every unit's domain, the class whose logic
  owns it and its attributes, per mode and upgrade state, measured relative to the units it faces; every class has a
  logic of its own.
- [docs/INFRASTRUCTURE.md](docs/INFRASTRUCTURE.md): infrastructure classes: what stands
  still (production, economy, capacity, defence, sensors, strategic weapons, ...), classified like units, each class
  owned by a logic of its own for its placement and operation.
- [docs/REFERENCE.md](docs/REFERENCE.md): the language: model, grammar, built-in vocabulary, every check.
- [docs/INTERPRETER.md](docs/INTERPRETER.md): how texts are parsed, checked, lowered and run; the host interface.

## Version

Version 0.1.0. Reactions, goals, rules (also with `each`), `do first` and `first for`, constraints, defines and text
queries (also `kept`), draws, the loop tree, the spend rule (a binding's resources must be spent: each root declares
when a resource counts as unspent and some form answers it), situation metrics with assess outcomes, response tables and
queue actions compile and run. So do the short forms (a binding's defaults, `with`, `rows`, `else` in a value) and
twins, which are written out before the checks. Tasks (tactics that hold a group of units, `start`) are checked and
compiled; keeping them is the host's part, and the Beyond All Reason host does it. Unit and infrastructure classes are
checked where a binding declares them. Ladders, movement patterns, sequences, switch holds and `else` between actions
are parsed and checked but do not run in this release; the checker says so for each form that uses them. The core
vocabulary includes some words of territorial strategy games (section 5 of the reference). The Rust API follows the
language and may change between minor versions before 1.0.

## Licence

The language (this crate and its documents) is licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Parts of the example in `examples/bar` are under the GNU General Public License: the bridge inside the game, the tables
made from the game's data, and the full AI, which derives from BARb. [Its README](examples/bar/README.md#what-lies-where)
lists them. The crate contains and needs none of them.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
