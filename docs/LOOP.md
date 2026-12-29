# The OODAA loop

Every Taclang program runs as a set of loops, and each loop runs the same five phases: **observe, orient, decide, act,
assess**. This guide explains the idea, how the language maps each phase onto its forms, walks one think of a small
program step by step, lists the mistakes the checker catches, and says what a host has to do to run the loops and keep
the record that makes every decision traceable.

The grammar of loops is in [REFERENCE.md](REFERENCE.md) (sections 1, 4 and 7); how the crate lowers them is in
[INTERPRETER.md](INTERPRETER.md#executing).

## 1. The idea

OODA (observe, orient, decide, act) is a well-known model of decision cycles: an agent **observes** what is happening,
**orients** itself (puts the observations into a picture of the situation it can judge), **decides** what to do, and
**acts**; then it observes again. Whoever runs this cycle faster and more accurately than the opponent keeps the
initiative.

The model comes from John Boyd, a United States Air Force fighter pilot and military strategist. He developed it from
the study of air combat in the 1970s and 1980s and set it out in his briefings, above all *Patterns of Conflict*; his
last briefing, *The Essence of Winning and Losing* (1995), holds the best-known drawing of the loop. Boyd's own diagram
is richer than the four words suggest: orientation, shaped by experience, culture and new information, is at its
centre and steers the other phases directly. The model has since spread well beyond the military, to business, sports
and game AI. Sources are listed under [References](#references).

Taclang adds a fifth phase of its own, **assess** (hence OODAA): after acting, each loop judges the plan it is running
against criteria written in advance, and has three answers:

- **continue**: the plan still holds (optionally with a margin and a trend: how far it is from failing, and how fast it
  is getting there);
- **change**: the plan is no longer the right one; switch to another plan, or put a proposal of options before the next
  decide;
- **abort**: the plan has failed; end the loop and give back what it held.

The fifth step is what makes the loop **self-correcting**. In a plain OODA cycle a plan carries on until some new
observation happens to trigger a different decision; nothing asks whether the plan itself is still working. With
assess, every loop states when it is succeeding, when it must change and when it has failed, and checks that once per
cycle. A plan that stops working is ended by its own criteria rather than by luck, and the margin and trend give an
early warning before the criteria are reached.

It also corrects across versions. Each assess result is plain data (which loop, which criterion, what reading, what
outcome), so a game's record shows not only what was decided but which plans failed and why. That is the evidence an
improvement step needs to change the right rule.

## 2. How Taclang maps it

### Three levels of loops

A program has exactly one root loop per player, and the root spawns the others:

| Level | Form | What it frames |
| --- | --- | --- |
| Strategy | `strategy` | The root. It lives as long as its player, has no parameters and no `continue while`. It holds the player's **standard goals** (`goals { name: scope word }`): a goal is the root's while its scope word (a mode of the binding, or `any`) holds. It spawns the first level of campaigns. |
| Campaign | `campaign` | An operation in service of a root goal (`serves g, ...`: the first goal in the list that the root currently holds is its parent goal). Often one standing loop (`spawn campaign c for self`) or one per element of a set (`spawn campaign c for q(self)`, keyed by the element). |
| Tactic | `tactic` | The narrowest, fastest loop: one job inside a campaign, often with the campaign's parameter (`spawn tactic t(P)`). A tactic can also be started by a rule or a goal and hold a group of units until the job is done (`spawn tactic t for started`): a **task**, see [TASKS.md](TASKS.md). |

Each level frames the next: the root's goals say which aims are live, a campaign exists only while its parent lives and
works for the parent goal it serves, and a tactic works inside its campaign. Ending a loop ends its children. To the
runtime, `campaign` and `tactic` are the same kind of loop; the word documents the level, and the checker keeps each
child **no slower than its caller** (check 15).

### One cycle per think

A **think** is one decision step of the host: it calls the program, applies what comes back, and lets the game run on.
Each loop has a `cycle`, a parameter in the game's time units (`greenhouse.think_s`, or `section.level.key` for a
per-level value). A loop is **due** in a think when its cycle has passed since it last ran, or when it was **woken**:
`wakes on e, ...` names events that make it due at once instead of at its next cycle. A due loop runs its five phases
once in that think, always forward; a loop that is not due keeps its state and waits.

### Which form belongs to which phase

| Phase | What it does | Forms and clauses |
| --- | --- | --- |
| Observe | Take in what changed. | Events and the **reactions** that answer them (`reaction ... on e(...)`), usually by marking a fact (`mark f(x) for d`); `wakes on` to make a loop due; a loop's `observe { record ... }` that keeps its situations' readings over time; the root's **spend policies**, read first: a resource left unspent raises `unspent(R)` (section 6). |
| Orient | Build the picture, judge nothing yet. | **Situations and metrics** (the binding's `situation`, `metric`, `evaluation`; section 7 of the reference), computed once per think at the start of orient; band sets; **defines** and **queries** (shared, pure quantities); the facts the reactions marked; `orient { attend ... }`. |
| Decide | Choose what to do. | **Goals** (one instance per candidate, each with a score and the units it wants), **rules** (`when` ... `do`), **response tables** adopted with `takes`; the forms a loop `runs`. |
| Act | Turn decisions into orders. | The **actions** in each `do` (the binding's commands, marks, queue actions), the **claims** each form holds and the **priorities** (P0 to P4) that settle who wins a claim; **constraints** that refuse an action or fix one of its arguments before it goes out; `critical` orders. |
| Assess | Judge the plan. | The loop's `assess` block: `continue while C` (with `margin` and `trend`), `abort when C` or `abort on e` (with `frees`), `change when C to plan ...` or `change ... propose { ... }`, and `inform` to report up. |

A loop names the decision forms it runs with `runs f, ...`; one loop may take `runs rest`, every decision form that no
other loop names. A decision form belongs to one loop. `in L` places a form in loop L, where it may read L's parameters.

**What runs in this release.** The loop blocks' own items are parsed and checked, but the runtime does not execute
them: `orient { attend ... }`, `decide { plan ... }`, the actions of an `act { ... }` block, and `observe` readings
(`name = expr`). A loop the runtime runs keeps `orient`, `decide` and `act` empty (`{}`), its `observe` empty or holding
one `record`, and lets the forms it `runs` do the observing, deciding and acting. Its `assess` runs in full: at most one
`continue while`, any number of `abort` and `change`. `Program::compile` refuses a root's tree that holds anything else,
and says why (for example "a loop's `orient` items have no compiled form: the forms it `runs` decide").

## 3. A worked example

The greenhouse of [GETTING_STARTED.md](GETTING_STARTED.md#8-declare-the-binding) has a reaction, a goal and a rule but
no loops: its host calls each form every step. Here it is organised into loops. Its host would have to answer the new
queries, carry out the new command and raise the new event.

The binding gains a command, an event and two queries. Several `binding` forms of one name add up, so this can be a
file of its own:

```tacl
binding greenhouse {
  command     shut(bed: bed);
  event       frost(bed);
  query       tank_empty(player): bool "the rain tank is empty",
              frost_tonight(player): bool "the forecast warns of frost tonight";
}
```

A new rule closes the vents when frost is forecast:

```tacl
rule shut_on_frost "on a frost warning, close the vents over every bed"
  scope    any
  when     frost_tonight(self)
  do       shut(bed: B) for B in beds()
  priority P1
```

The loops: the root holds two goals, `grow` always and `protect` at night; a watering campaign runs the
reaction and the goal; a climate campaign runs the frost rule and spawns a tactic that airs the beds.

```tacl
strategy keep_greenhouse "the root: one per greenhouse"
  scope    any
  cycle    greenhouse.plan_s
  goals
    grow: any
    protect: night
  weights  {}
  wakes    on frost
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    campaign watering for self
  spawn    campaign climate for self

campaign watering "keep the beds watered while the rain tank holds water"
  scope    any
  cycle    greenhouse.think_s
  serves   grow
  runs     note_dry_bed, water_thirstiest
  orient   {}
  decide   {}
  act      {}
  assess
    continue while not tank_empty(self)
    abort    when frost_tonight(self) frees units(carrier), pump

campaign climate "keep the beds at the right temperature"
  scope    any
  cycle    greenhouse.think_s
  serves   protect, grow
  wakes    on frost
  runs     shut_on_frost
  orient   {}
  decide   {}
  act      {}
  assess   {}
  spawn    tactic airing for self

tactic airing "open the vents over warm beds until frost is forecast"
  scope    any
  cycle    greenhouse.air_s
  serves   grow
  runs     vent_when_warm
  orient   {}
  decide   {}
  act      {}
  assess
    continue while not frost_tonight(self)
```

With these numbers (the `greenhouse.*_s` keys have the unit `s` by the binding's `param` line):

```toml
[greenhouse]
plan_s = 10
think_s = 2
air_s = 1
```

The root thinks every 10 s, the campaigns every 2 s, the tactic every second: each child is no slower than its caller.
`climate`'s assess is empty, which is fine for a spawned loop: it ends with its parent. At night both root goals hold,
so `climate`'s parent goal is `protect` (the first in its `serves` list the root holds); by day it is `grow`.

### One think, step by step

It is night, step 40. The forecast has just turned to frost, so `frost_tonight(self)` is now true and the game raises
`frost(B)` for each bed. Bed 4's sensor reads dry.

1. **Observe.** The host gathers the step's events: the `frost` events and the sensors' `reading` events. The reaction
   `note_dry_bed`, run by `watering`, answers bed 4's dry reading and marks `parched(bed 4)` for
   `greenhouse.parched_s`.
2. **Which loops are due.** `watering` and `climate` think every 2 s, and 40 is a multiple of 2; `airing` thinks every
   step. The root last ran at step 32, so its cycle has not passed, but it `wakes on frost` and the event came: it is
   due too. (`climate` also wakes on frost; it would be due even between its cycles.)
3. **Orient.** This binding declares no situations, so there is no metric procedure to run; the forms read the host's
   state through its queries (`thirst`, `warm`, `frost_tonight`) and the marked facts. The root's goals are re-read from
   their scope words: night, so `grow` and `protect`.
4. **Decide.** Each due loop runs its forms. In `watering`, the goal `water_thirstiest` offers one instance, bed 4,
   scored by its thirst, wanting one watering can as `carrier`. In `climate`, `shut_on_frost`'s `when` holds and it
   gives one `shut` per bed. In `airing`, `vent_when_warm` is scoped `day` and gives nothing. The host allocates: the
   instance for bed 4 gets its can; its claims (`units(carrier)` and `pump`) are granted, since nothing else claims
   them.
5. **Act.** The host applies the effects in its own runtime: the mark, four `shut` commands and one `water` command.
   No constraint refuses any of them.
6. **Assess.** Each due loop judges its plan, in the order abort, change, continue:
   - `watering`: its `abort when frost_tonight(self)` holds. The loop ends and gives back `units(carrier)` and `pump`.
     (The `water` command already went out this think: assess judges the cycle that ran. To stop an action in the same
     think, its form's own `when` must say so.)
   - `airing`: its `continue while not frost_tonight(self)` fails. The loop ends.
   - `climate`: no criteria; it continues without its tactic, and keeps the vents shut.
   - The root: no criteria; it lives with its player.
7. **Record.** The host writes what each phase did into its decision record (section 5).

When the frost has passed, it is the host's runtime that spawns `watering` and `airing` again at their parents' next
cycles; how a host restarts an ended standing loop is its own policy, and it should be written down with the host.

## 4. Common mistakes

From the checker's errors and warnings, and the runtime's refusals:

- **Deciding in orient.** Orient builds the picture; it does not choose. A choice written in `orient` (an `attend` that
  stands for a decision) is checked but does not run ("a loop's `orient` items have no compiled form: the forms it
  `runs` decide"). Put the choice in a goal or rule the loop runs, and keep orient to situations, metrics, defines and
  queries.
- **Acting in a loop block.** Actions belong in a form's `do`, where claims and priorities settle who acts; the actions
  of an `act { ... }` block and the plans of a `decide { ... }` block are checked but do not run.
- **A loop with no cycle.** A loop needs its `cycle` ("a campaign form needs `cycle`"), and the runtime reads it as a
  parameter ("the runtime reads a loop's cycle as a parameter"); a literal is refused anyway (check 12).
- **A child slower than its caller.** A spawned loop's cycle may not be longer than its caller's, at any level of any
  parameter set (check 15, an error): a tactic that thinks less often than its campaign cannot keep up with it. The two
  cycles are compared in one unit (in seconds where their parameters' units convert: a child every 30 s under a caller
  every minute is fine).
- **A spawn cycle.** A loop that spawns itself or one of its ancestors would spawn without end (an error, on each spawn
  of the cycle).
- **An empty assess on a loop nothing spawns.** A loop no loop spawns, that is not the root, and whose assess has no
  criteria cannot be stopped (check 9, a warning). Being spawned by no loop of the root's tree, it also never runs
  (check 11, a warning). Spawn it from its parent, or give it criteria.
- **Two roots, or a root that ends.** A player has exactly one root strategy (check 10, an error), and the root lives as
  long as its player: it has no `continue while` and no parameters.
- **Two `continue while`s.** The runtime reads one `continue while C` per loop. Further reasons to stop are `abort`s;
  reasons to switch plans are `change`s.
- **Serving a goal the root does not have.** Every goal in `serves` must be one of the root's `goals` (check 11, an
  error).
- **A scoped loop.** The runtime reads a loop's `scope any` only: the mode a loop runs in follows from the goals it
  serves, so put the scope word on the root's goal (`protect: night`), not on the loop.
- **Waking on an event the binding does not declare** (`wakes on e`, an error), or `abort on e` with an `e` that is no
  event the binding declares.
- **A form run by two loops.** A decision form belongs to one loop, and only one loop takes `runs rest` ("a record
  belongs to one loop").
- **A spawn the runtime cannot make.** It spawns `for self` (one), `for q(self)` (one per element of the set, the
  child's one parameter typed by the set's kind), `for started` (a tactic, one per key that a form starts), or with the
  parent's own parameters (`spawn tactic t(P)`); a loop with parameters must be spawned with them.
- **A group of units kept by a rule.** A rule that picks "the four nearest fighters" picks others in the next think.
  Units that must stay together for a while belong to a task ([TASKS.md](TASKS.md)).
- **Expecting assess to undo this think.** Assess runs after act and judges the cycle that ran. A condition that must
  stop an action before it goes out belongs in that form's `when`, or in a constraint.
- **Reading the record.** A `trace` the binding declares is a line of the decision record; no form may read it (check
  47): the program must decide the same whether or not it is being recorded.
- **A resource with no spend policy, or one nothing answers.** Where the binding declares resources, the root says
  when each counts as unspent (`spend R above e` or `spend R when T`, check 70) and some form reads `unspent(R)` or
  answers the event (check 71); both are errors (section 6). Holding a resource is accepted only as a written reserve
  (`unless C`).

## 5. What a host must do

The crate compiles the texts and evaluates the forms and the assess outcomes; the loops' scheduling, allocation, claims
and the effects on the game are the host's runtime. Each think, a host:

1. **Observes.** Where the root has spend policies (`Program::spends`), it first updates the player's
   `spend::Floats`, keeps the fact `unspent(R)` for each resource that is unspent and adds an event `unspent(R)` for
   each reading that raised one (section 6). It collects the think's events and fires the reactions that answer them
   (`Reaction::fire`), within the time each reaction's `within` allows, applying their marks.
2. **Finds the due loops.** It walks `program.tree` (the root first, then every loop its spawns reach, in the texts'
   order), keeps each running loop's instance and key and its last run, and marks it due when its cycle has passed or
   an event in its `wakes` list came. It syncs the spawns: `SpawnFor::Once`, `SpawnFor::Each(q)` (one per element of
   the set `q` returns, added and removed as the set changes), `SpawnFor::Params`, and `SpawnFor::Started` (one per key
   started, for a host that keeps tasks).
3. **Orients.** Where the binding declares situations, it runs the situation procedure (`Program::situations`) at the
   start of orient for each due loop that keeps a `record`, and pushes the vectors into that loop's `situ::Record`.
4. **Decides.** For each due loop, it evaluates the forms the loop runs: `Goal::instances` and `Rule::fire`
   (`instances_in` and `fire_in` with the instance's key in a loop per element). It
   allocates units to goal instances by priority, then score, honouring `pick`, `inertia` and `switch margin`, and
   settles claims by priority, then score, then the order of the loop tree (`tree::arbiter_order`; REFERENCE.md,
   section 19). It asks the constraints (`Constraint::refuses`,
   `Constraint::fix`) about every action.
5. **Acts.** It applies the surviving effects (`Effect::Mark`, `Effect::Call`, `Effect::Queue`, `Effect::Start`) through
   its own command API.
6. **Assesses.** For each due loop it calls the `continue while` (`TreeLoop::alive`, with the loop's parameter values)
   and `outcome::evaluate` over its `TreeLoop::outcomes`, and applies the `AssessResult`: `Abort` and `End` end the loop
   and its children and release what `frees` names; `Change` switches to the plan, or keeps the proposal for the loop's
   next decide; an escalation wakes the named ancestor, whose decide answers, and the child hears
   `escalation_answered` at its next cycle.
7. **Records the think** (below).

A form that faults decides nothing that think (INTERPRETER.md, "Faults"); the host records the fault and carries on.

An outline of one think, using the crate's types (the host's own `Loops`, `Trace` and allocation are placeholders; this
is not compiled):

```rust
// The host's think: an outline, not a complete program.
let tree = program.tree.as_ref().expect("the texts have a root strategy");
let fired = loops.fire_reactions(&program, &host, &events)?;   // observe: the reactions that answer the events
trace.observe(&events, &fired);
let due = loops.due(tree, now, &events);                       // cycle passed, or woken by `wakes on`
for l in &due {
    trace.orient(l, loops.run_situations(&program, l, &host)); // only where the binding declares situations
    let decided = loops.decide(&program, l, &host)?;           // instances(), fire(), allocation, claims, constraints
    trace.decide(l, &decided);
    trace.act(l, host.apply(&decided.effects));
    let alive = l.form.alive.as_ref().map(|f| matches!(f.call(&host, &l.args), Ok(Val::Bool(true))));
    let result = match &l.form.outcomes {
        Some(o) => outcome::evaluate(o, alive, &host, &l.args, &event_names, now, step_ms),
        None => loops.plain(alive),                            // continue, or end when `continue while` failed
    };
    trace.assess(l, &result);
    loops.apply(l, result);                                    // end, free, change, escalate
}
```

### The decision trace

The README promises that every decision is traceable: each game's record shows which rule made each decision. That
record is the host's to keep. Recording must never change a decision: a host that records and one that does not must
play the same game, and a test should show it. A binding may declare its record's lines, each with the phase it belongs
to (`trace name(field: kind, ...) in decide;`); no form may read them (check 47).

Per think, a host should record:

- **The header**: the think's time (`Host::now`), the player, which version of the texts and which parameter set made
  the decisions (the improvement process compares versions, so every record names its own), and whether this was a full
  think or one that ran only some loops.
- **The loop tree**: each running loop's name, level, key (its parameter values), parent, parent goal, cycle, last run,
  and why it was due (its cycle, or the event that woke it); loops spawned this think.
- **Observe**: the events (name, arguments, place), the reactions that fired with their effects, and the loops each
  event woke; each resource whose spend trigger held (its reading, the reserve, unspent and for how long, the forms that
  answered), and per game the time each resource was unspent (section 6).
- **Orient**: the readings the decisions used: for each situation metric its value, tier, age, confidence and whether
  it was capped (`situ::Reading`), whether the assess budget was breached; the host's own key numbers where they help
  a reader.
- **Decide**: per due loop, each goal instance (goal, key, priority, score, wants, the units granted, or the claim and
  the form that held it when refused), each rule that fired, the response-table rows adopted, each constraint that
  refused or fixed an action and which, and each claim conflict with its winner and the reason (priority, score or
  the order of the loop tree).
- **Act**: every order sent, with the form that made it; orders the host cut (an order budget, say) or the game refused,
  and the game's answer to each.
- **Assess**: per due loop the `AssessResult`: the outcome (continue, change, abort, end), the reason as written, the
  margin, trend and time to crossing, what was freed, the plan changed to or the proposal's options in their order, the
  reports sent up, and any faults; the loops that ended.
- **Who does what**: each unit's role, loop and form, so any order can be traced back to the rule that gave it. A full
  table every so often and the changes in between keeps it small.

With this record, any decision in a game can be answered: which loop was due, what it saw, which rule decided, what
went out, and how the plan was judged. A reader that can step through it by time, by unit and by rule is what turns the
record into the evidence the improvement process needs. The crate ships no record type: each host defines its own
along these lines.

## 6. Resources must be spent

Every strategy or tactics game has resources that must be spent to win. A store left full while its income runs on is
tempo given away; a finite field mined too slowly is a lead given away; and where nothing comes back, a resource kept
unused while something dearer is lost was kept for nothing: a flight group that still carries its missiles when it loses
an aircraft should have fired them more generously, since many missiles are worth less than one (possibly manned)
aircraft. When a resource counts as unspent depends on the game and the situation; **that the program says when, and
answers it, is the language's rule**. It is part of every player's loop wherever the binding declares spendable
resources (REFERENCE.md sections 3 and 12, checks 70 and 71; `src/spend.rs`).

**The binding** declares each resource with its kind, the query of its stock and its worth relative to the others:

```tacl
binding colony {
  resource    ore: renewable stock ore_stock worth 1 "ore in store",
              power: renewable stock power_stock worth 0.02 "power in store";
}
```

A resource is `renewable` (it has an income: ore mined and power generated every second), `depletable` (a finite source
worked over time, plentiful until it runs out: a mined field) or `finite` (no income, spending cannot be undone:
munitions, fuel, airframes). The kind tells the reader, and the model improving the texts, which policies make sense;
the language does not restrict the trigger by it. `worth` (a plain number, 1 where none is given) is read with
`resource_worth(R)`, so a policy can weigh the cheap against the dear. With resources, the binding also has the enum
`resource` (their names), the fact `unspent(resource)` and the event `unspent(resource)`.

**The root strategy** declares one spend policy per resource (check 70):

```tacl
  spend    ore above min(colony.unspent_ore, ore_cap(self) * colony.unspent_ore_share) for colony.unspent_s
             unless ore_reserve
  spend    power above power_cap(self) * colony.power_full_share for colony.unspent_s
```

- `spend R above e`: R's stock (`q(self)`) above the threshold `e`, the renewable shape;
- `spend R when T`: any trigger, an expression over the situation and its events;
- `for d` (optional, a time): the trigger must hold this long first; without it, at once;
- `unless C` (optional): **the reserve**, the one accepted reason to hold: a factory or a technology saved for, the
  munitions kept for the threat still expected. It is written where it is meant, and the record shows how long it held.

**Some form answers it** (check 71): for every resource, a rule, goal or reaction reads `unspent(R)` (directly or
through a define or text query it reads), a reaction answers `on unspent(R)`, or a loop's assess reads it. A constraint
reading it answers nothing (holding back is no spending).

**The runtime** reads every policy at the start of each full think, in observe, before the reactions
(`spend::Floats::update`): a resource whose trigger has held for its duration while no reserve held is unspent. The
event `unspent(R)` is raised when it becomes so and again every further duration while it stays so (every think where
the duration is 0); the fact `unspent(R)` holds while it lasts; the reserve, or the trigger failing, ends it and starts
the duration again. A loop may `wake on unspent`.

**Assess's evidence.** The host records, per think, each resource whose trigger held: the trigger's reading (stock and
threshold of an `above`), whether the reserve held, whether it is unspent and for how long, whether the event was raised
and which of the answering forms acted on it. Per game it records the seconds each resource was unspent, the seconds
its reserve held it, and how often it became unspent.

**The finite case.** A flight group's missiles have no income; a stock threshold says nothing about them. What counts is
a dearer asset lost while missiles were still carried, or a carrier under threat (its missiles die with it), unless the
briefing expects a larger threat later:

```tacl
binding air {
  resource    missile: finite stock missiles_left worth 1,
              aircraft: finite stock airframes_left worth 40;
}

strategy sortie "the flight group's mission"
  ...
  spend    missile when missiles_left(self) > air.keep_missiles
                        and (aircraft_lost(self) or carrier_threatened(self))
             unless big_threat_expected(self)
  spend    aircraft when aircraft_lost(self) and airframes_left(self) < air.min_airframes
  assess
    abort when unspent(aircraft)

rule fire_generously "missiles are cheap beside an aircraft: fire larger salvoes while they go unspent"
  scope    any
  when     unspent(missile) and resource_worth(aircraft) > resource_worth(missile)
  do       fire_salvo(size: air.salvo_missiles)
  priority P1
```

(`src/tests_spend.rs` runs this case.) A binding without resources (a board game, the greenhouse) is not touched, and a
text set without a root strategy (a library, a test's rule set) runs no loop and needs no policy.

## References

- John R. Boyd, *A Discourse on Winning and Losing*, edited and compiled by Grant T. Hammond, Air University Press,
  Maxwell Air Force Base, 2018. Boyd's briefings in one volume, including *Patterns of Conflict*; free from the
  publisher: <https://www.airuniversity.af.edu/Portals/10/AUPress/Books/B_0151_Boyd_Discourse_Winning_Losing.pdf>
- John R. Boyd, *The Essence of Winning and Losing*, briefing slides, 28 June 1995 (the OODA loop diagram). Scanned in
  the John Boyd collection of the Marine Corps University archives:
  <https://www.usmcu.edu/Portals/218/HD/Digitized%20Collections/COLL_2062%20John%20Boyd/COLL%202062_John%20Boyd_Box%208/110129-The%20Essence%20of%20Winning%20and%20Losing%20Briefing.PDF>
- Frans P. B. Osinga, *Science, Strategy and War: The Strategic Theory of John Boyd*, Routledge, 2007. The standard
  study of Boyd's thinking; it shows how much more there is to it than the four-step loop.
- Robert Coram, *Boyd: The Fighter Pilot Who Changed the Art of War*, Little, Brown, 2002. A biography.
