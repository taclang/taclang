# The Taclang interpreter

How this crate reads, checks and runs Taclang texts. The language itself is [REFERENCE.md](REFERENCE.md); a first
program is [GETTING_STARTED.md](GETTING_STARTED.md).

## Architecture

```text
*.tacl texts ──parse──> syntax tree ──check──> diagnostics (file:line)
                              │
                              └──lower──> closures (Program) ──called by the host each think──> instances, effects
                                               │                                                   │
                                     the host's queries, fields,                    the host's runtime: allocation,
                                     facts, time (compile::Host)                    claims, holds, loops; it applies
                                                                                    the effects
```

- **Parse once** (`lex.rs`, `parse.rs`), when the host loads its texts, and again only when the development watch sees
  an edit (see "Hot reload"). The text is never read during a think.
- **Check** (`check.rs`, `check/`): names against the binding, types and units of measure, and the static checks
  (REFERENCE.md, "The checks"). `Program::compile` refuses the whole set on any error, as a host would refuse a bad
  data file.
- **Lower** (`compile.rs`, `compile/`): closure compilation. Every expression becomes a boxed Rust closure over a frame
  of local slots (`Ex = Box<dyn Fn(&mut Frame, &dyn Host) -> Result<Val, Fault>>`); every node keeps its source line
  for its faults. No bytecode, no script engine.
- **Run**: the host calls the compiled forms (a reaction's `fire`, a goal's `instances`, a rule's `fire`, a constraint's
  `refuses` and `fix`, a define's `call`) and gets back plain data: goal instances with their scores, wants and effects,
  and effects to apply. Claims, priorities, allocation, holds and the scheduling of loops are the host's runtime; the
  crate gives it the decisions and the structures it needs (the loop tree, the tasks' clauses, the situation plan, the
  response tables, the assess outcomes).

### Modules

| Module | What it holds |
| --- | --- |
| `lib.rs` | `Source`, `read_dir`, `md_blocks`, `parse_all`, `check_sources` with `CheckEnv` and `Verdict`, `Program`, `used_features`, `dropped_rows`, the development watch |
| `lex`, `parse`, `ast` | the lexer with its layout pass, the recursive-descent parser, the syntax tree |
| `defaults`, `rows`, `locals`, `twin`, `tiers` | the short forms, each written out before the checks: a binding's `default` lines, headings and notes by mark; `rows A .. B`; `with`; twins; default information tiers |
| `binding` | a binding's declarations as the checker and compiler read them (`Binding`, `Dim`) |
| `check` | the static checks; `check::ladders` (subset, movement patterns, ladders), `check::assess` (situations and metrics, the metric catalogue), `check::tables` (response tables), `check::queries` (text queries) |
| `compile` | the closure compiler: `Host`, `HostTable`, `Val`, `Effect`, `Reaction`, `Goal`, `Rule`, `Constraint`, `Func`, `QueryState`; `compile::assess` and `compile::tables` |
| `tree` | the loop tree as the texts declare it, and the loop set's checks |
| `tasks` | the checks of tasks across forms, and where a form runs (`Placement`: the one reading of `runs`, `in L` and `rest`) |
| `taxonomy` | unit and infrastructure classes, checks 72 to 74 |
| `spend` | resources must be spent: the root's spend policies as the runtime calls them (`Spend`), the per-player state (`Floats`, `Float`, `Reading`), the answering forms, checks 70 and 71 |
| `situ` | the situation procedure: instances, metric readings, vectors, the record |
| `outcome` | Assess's structured outcomes: continue with margin and trend, abort, change with proposals, escalations, reports |
| `respond` | band sets, response tables, ranking, the row record |
| `inputs`, `probe` | what a decision read (the decision-input log), and every expression of a form with its value |
| `dump` | the compiled program as JSON |
| `inventory` | every declared query, command, event and fact, whether the host implements it, and who uses it |
| `keywords` | the table of reserved and contextual words, each with a one-sentence explanation |
| `prof`, `memprof` | time and memory profiles, each behind a cargo feature of its name |

## Parsing

Both brace form and layout form are read and give one tree (the test `layout_and_braces_read_the_same`). The layout's
offside rule and the other readings where the grammar leaves a choice are in REFERENCE.md, section 2. The layout's
clause separator is a token of its own (`Tok::VSemi`): it always ends a clause, where a written `;` may also separate
actions.

`parse_all` reads the binding forms first, so a unit a binding declares is known as a unit word in every text, then
every chunk; each chunk keeps its file, first and last line and its first words (`Parsed`), so a report can name a form
that did not parse.

Then the short forms (REFERENCE.md, sections 15 and 16) are written out, in this order: `rows` already on the tokens,
before a chunk is parsed; the binding's defaults; the required and allowed clauses are checked; `with` names become
queries; twins become their copies; overrides replace their base; default tiers are filled in. Everything after this,
the checks and the compiler included, sees ordinary forms only. A tactic's `wants` is also written out as a goal
(`task_goal_form`) and checked as one.

Nothing evaluates these: the words of `allocate`'s `give` rule are skipped; a `remember`, `tally` or `report` keeps its
name and expressions; a subtask is read for its names.

## Checking

`check_sources(sources, env)` parses and checks every source and gives each chunk a `Verdict`: its file, line, name,
diagnostics (`Diag`: line, severity, class, check number, message) and, for a form that checked clean, whether the host
can run it (`runs`: `Ok`, or why not). A verdict prints as one line per finding:

```text
rules.tacl:4: error [check] (check 12): `toy.missing_credits` is not in the toy data
```

`CheckEnv` gives what checking needs besides the texts:

- `params`: one or more named parameter sets, each a map from key to value; every key a text reads must be in each set
  (check 12). A host may check against its game data and its tests' own numbers at once.
- `host`: the host table (below). `HostTable::EMPTY` checks a game that has no host yet: every form is checked against
  the binding's declarations and none is said to run.
- `acting_max`: the highest priority number at which a reaction may act (check 17).

Other entry points: `used_features` (every core feature the texts use, by category, with the forms that use it: what a
binding's subset must cover), `dropped_rows` (the shared response-table rows a binding drops), and
`inventory::inventory` (the binding's declared names, whether the host implements each, and its users).

Coverage of the numbered checks:

| Check | Covered |
| --- | --- |
| Names | yes: every name bound locally, declared by the binding, or core vocabulary |
| 2, flip-flops | partly: a rule's or goal's trigger reading `seen` with no hold or throttle; `pick` without `switch margin` or `inertia` (warnings) |
| 3, tiers | where the binding marks it: an argument of kind `tier` names `seen`, `remembered` or `believed` |
| 7, actions | yes: declared commands, core actions, group actions, marks, raises, `start` and `restart` |
| 9, 10, 11, 15, the loop set | yes, statically (`tree::check_set`; check 15 compares the cycles in one unit), and spawn cycles (an error) |
| 12, parameters, literals, units | yes: every key in each data set; literals 0 and 1 only outside a binding; units of measure on `+ - min max` and comparisons, `* /` combine, a written unit is an assertion; a parameter covered by no `param` line or by two of different units |
| 17, acting reactions | yes, against `acting_max` |
| 18, draws | partly: a draw in `when` or `score` without `once per`; a draw's types (`uniform`: its ends' dimension; `chance`: a condition; a set draw: its element, the filter a condition, the weight a number) |
| 21, constraints | partly: a refusal of an undeclared action |
| 22, capacities | partly: a claim's `max` must be a parameter |
| 24, facts | partly: marks and reads of undeclared facts, argument counts |
| 29, choice points | partly: the default must be an option |
| 30, curves | partly: a policy's curve must stay within 0 to 1 |
| 42 to 44, abilities and states | yes, the syntactic parts |
| 47, declarations | yes: role fills and dead wants, define cycles and shadowing, mechanics' keys, trace reads and names, `fix`, name-only events, the host's event kinds against the binding's |
| 48, 49, engagements | 48 yes; 49 the want bounded by `left(E)` |
| 50, concentration | yes, the defended-place part (a warning) |
| 51, the subset | yes: every core action, read, term, clause and loop-block item a form uses must be in the binding's subset; a movement pattern needs a `movement` line. A pattern `by command` the host maps no command for is not refused here; a form using it gets the compiler's note that the binding's executor does not implement it |
| 52, 53, ladders and patterns | yes (warnings, and a `cap` of no rung as an error); check 52's thresholds compare parameter values of the first data set |
| 54 to 59, situations and metrics | yes |
| 60 to 63, response tables | yes |
| 64 to 66, queues | yes |
| 67, 68, queries | yes |
| 69, a fallback behind a `where` with no value | yes, for definitions that can have no value by their form (`check::dead_fallbacks`); a binding's query that gives none is not seen |
| 70, 71, resources must be spent | yes (`spend::check_set`, and the clause's and the binding's lines in `check`): a spend policy per resource in the root, and a form that answers each; reads through defines and text queries are followed, an argument that is no resource named as a value counts for every resource |
| 72 to 74, classes | yes, where the binding has a `taxonomy` (`taxonomy::check_set`): every class that occurs is owned or follows another; a form reaching past its classes (a warning) |
| Tasks | yes (`tasks::check_set`): what a `start` may name and where, clauses without a group or without `wants`, contradicting clauses, keys, task reads |
| Notes | yes, with `default fact by mark` (`check::check_notes`): facts read and never marked, argument counts, notes nobody reads |
| 1, 16 | the host's, at run time |
| 4 to 6, 8, 13, 14, 19, 20, 23, 25 to 28, 31 to 41, 45, 46 | no: this crate does not check them; most need a solver over overlapping conditions, the loop graph or memory declarations |

A core read has a result type of its own and needs no signature; a binding that declares one is checked against its own
signature instead. The library's defines (`check::LIBRARY`) are a Taclang text parsed once, visible to every text,
checked against the binding where a text reads one, and lowered like a binding's define.

## The host

A host is a game's side of the binding: `compile::Host` (what a compiled form calls) and a `compile::HostTable` (the
names it implements, by index).

`HostTable`:

- `queries`, `facts`, `actions`: each binding name the host implements, with the id the host receives;
- `fields`: `(kind, field, id)`;
- `kinds`: the kinds of things in the order of `Val::Ent`'s first number;
- `events`: each event with its argument kinds and its `at` kind; they must equal the binding's (check 47);
- `precision` and `literal`: how a parameter value, and a number written with a unit, become fixed point for a
  dimension. A host picks its own precision: for example a time as its whole number of steps, a currency as whole
  units, everything else to the thousandth (a `Val::Num` always holds thousandths of the value it stands for).

`Host`:

- `query(id, args)`, `field(obj, id)`, `fact(id, args)`: the reads, by the table's ids. A query the binding declares
  with a signature gets one value per place of the signature, up to the last argument the call gives: `near(P, hi:
  9)` of `near(piece, lo: cells, hi: cells)` passes `[P, none, 9]`, `near(P, lo: 2)` passes `[P, 2]`, and the labels'
  order in the call does not matter. A query declared without a signature gets its arguments as written;
- `now()`: the current time in steps;
- `instance(goal, key)`: whether a goal's instance is running (held by its operation) and when it last ended, for
  `cooldown ... per`;
- `scope(name)`: whether a scope word (a mode, a level's switch) holds for the player now; `any` always does;
- `fits(mobility, kinds, key, roster)`: whether a `wants` alternative fits the instance; `level()`: the player's level,
  for `section.level.key`; `kind_value(name)`: a kind named as a value;
- `assess_view()`, `table_states()`, `queries()`, `view_cache()`: the state of the situation procedure, of the band sets, and of
  the text queries, where the host keeps it;
- `inputs()`: the decision-input log of this evaluation, where the host wants one (below);
- `seed()`, `draws()`: the seed of the player's draws and the think's draw state (`compile::DrawState`), where the
  texts draw; `fact_since(id, args)`: the time since a mark started, for `since`.

- `task(read, loop, key)`: the reads of tasks (`live`, `ended_as`, `task_of`, ...; [Tasks](#tasks) below), where the
  host keeps them; `instance_frame()`: whether the evaluating form belongs to one instance of a loop per element;
- `think_cache()`, `cache_versions()`, `dep_begin()`, `dep_end()`, `dep_note(mask)`: a cache of text queries across the
  forms of a phase in which nothing they read changes, and counters that say which kept values are still good. Leave
  them out until a profile asks for them;
- `probe()`: a recorder for every expression a form evaluates, in a program compiled under `probe::Probing`.

Only the first five are required; the rest have defaults (every scope holds, every alternative fits, no level, no
state, no log, no tasks, no cache).

**The decision-input log** (`inputs.rs`). To show what a decision saw, a host evaluates the form with an `InputLog`
(most simply through `InputHost { inner, log }`, which forwards every call and answers `inputs()`); afterwards
`log.take()` gives the reads and the number of further distinct reads not kept. A read (`Input`) is its kind (`Query`:
a text query; `Define`; `Fact`; `Binding`: a query of the binding), name, arguments, value (`None`: it faulted) and
depth (how many text queries and defines it sits inside). Text queries (a cached answer included) and defines are kept
down to the log's depth, facts and the binding's queries only at depth 0 (where the form reads them itself); each
distinct (kind, name, arguments) once, at its first read, in the order the reads started; at most the log's `max`. The
log reads nothing itself: values, evaluation order and short circuits stay as they are, so a read missing from the log
did not decide. Without a log the compiled closures only ask for it once per named read. A host can write the log into
its decision record (LOOP.md, "The decision trace").

**Values** (`Val`): a number in thousandths of its unit (`Num`), a `Bool`, a thing (`Ent(kind, id)`), a `Tuple`, a `Set`
(in ascending order, as the host gives it), or `None` (no value: an `argmin` over an empty set, an unmarked fact of a
non-bool type). `None` never wins a maximum or a minimum (`min`, `max`, their `over` forms, `argmin`, `argmax` pass over
an element whose key is `None`; all `None`: `None`), is the empty set where a set is read (a filter, an aggregate,
`count`, `in`, `for`, `each`, `some`, `all`), and is false as a condition (`not` of it is `None`). The players are
`Ent(player, -1)` for `self` and `Ent(player, -2)` for the opponents; tiers, enum values, abilities, situations, bands
and rows have reserved kinds (`TIER_KIND`, `ENUM_KIND`, `ABILITY_KIND`, `situ::SITUATION_KIND`, `respond::BAND_KIND`,
`respond::ROW_KIND`).

**Effects** (`Effect`): `Mark { fact, name, args, ticks }` (mark a fact for a number of steps), `Call { action, name,
args }` (a command with its labelled arguments), `Queue { op, at, item, n, prio }` (a queue action) and `Start { tactic,
key, anew }` (start an instance of a tactic; `anew`: a `restart`). The host applies them.

## Executing

`Program::compile(sources, params, host, acting_max)` checks and lowers every form it can and keeps them by name:

- **Reactions** (`Program::reactions`): `fire(host, args, at)` gives `None` when the `when` fails, else the effects of
  the `do`. `within`, `priority` and `claims` are read for the checks.
- **Goals** (`Program::goals`): `instances(host)` gives every instance of this think: the binders' values in their
  sets' order, `where` (an instance whose `where` gives no value is left out), `when`, the score in thousandths, the
  first `wants` alternative that fits (`Host::fits`) with its `min`, the effects of its `do`, its priority (with
  `priority as X`, the operation X's), and `critical start`. A running instance and a cooling one (`cooldown d per X`)
  are left out. `pick`, `inertia`, `switch margin`, `max` and `give by` are the allocation's: the compiler keeps them
  for the host. A `wants ... until C of K` asks for as many as the host counts for the instance
  (`compile::UNTIL_COUNT`). The instance's `effects` have every role none; the host's allocation asks the goal, per
  instance: `allocates()` (a `wants` other than `none`), `min_wants()`, `give_by(host, inst, unit)` (the key of `give by
  e` with `U` the unit, `None` where its `if` fails; without the clause 0), `until_holds(host, inst, role, assigned)`
  (C with the units assigned in the role's name and in `group`), `max_units`, `pick`, `switch_margin`, `inertia`, and
  `effects_with(host, inst, roles)` (the `do` with the units granted). Each of these clauses is lowered where it can be;
  one that does not lower faults only when the host asks for it. A gate the
  goal must pass before its candidates are computed is a first binder over `{self}`: `each E in {self} : gate for S in
  candidates(self)`. An instance's key (`GoalInst::key`, by which the host tells instances apart in
  `Host::instance` and its holdings) is its binder's value, or with several binders the tuple of all their values in
  order (the gate's instances `(self, S)` are one per `S`); `GoalInst::first_each()` gives the first binder's value.
  `cooldown d per X` asks the host about the value X names.
- **Rules** (`Program::rules`): `fire(host)` gives `None` when a scope word, a `where` (no value) or the `when` fails,
  else the actions' effects in the `do`'s order. Their holds and claims are the host's. A rule with
  `each` (the goal's binder clause: `each P in S : C for Q in T`) fires once per binder tuple, in the sets' order, that
  passes its filters, its `where` and its `when`; `fire` gives the effects of all of them in that order (`None` when
  none fires), and `firings(host)` gives each firing tuple's values with its effects, for a host's record.
- **Forms in a loop per element**: a form that reads the parameters of its loop is called once per instance with their
  values: `fire_in(host, args)`, `firings_in(host, args)`, `instances_in(host, args)`.
- **`where` and `when`** (rules and goals): first the `where` definitions the `when` reads (directly or through other
  definitions), then the `when`, then the other definitions, each in the order written. A definition the `when` does
  not read is not evaluated where the `when` fails (it neither costs nor faults there); a definition that gives no
  value drops the instance in either pass, every item of its `do` with it (check 69 refuses a fallback item that
  does not read such a definition).
- **Guarded and repeated actions** in every `do`: `action for x in S` (once per element, in the set's order), `if C`
  (per element), `otherwise` (only when no earlier action of the `do` gave an effect).
- **`do first { a if C; b if D; c otherwise }`** (rules, goals, reactions) gives only the first item, in the written
  order, that gives at least one effect, with all of that item's effects: a plain item where its guard holds, a repeated
  one (`a for x in S if C`) where its guard holds for at least one element (then for every such element); `otherwise`
  holds for the first item reached. `first for x in S { ... }` makes the same choice for each element of S, line by
  line. Whether the host then refuses the action is the host's: the choice is the compiled form's. In a goal the choice
  is made in `instances()` (with no units granted yet) and kept in `GoalInst::first`; `effects_with` runs that item with
  the granted units. `else` between actions (an alternative where the host refuses one) is not executable: the compiled
  form cannot see a refusal. `else` in a value is, as the arms it stands for.
- **Queue actions** compile to `Effect::Queue` (a count in whole numbers, `None` without one; the priority `None` for
  the form's). The reads `queue_of(P)` and `queued(K, P)` are the host's queries.
- **Enum values** are `Val::Ent(ENUM_KIND, i)`, the place among the binding's enum values in the order they are declared
  (`Program::enums`; `enum_code(name)` and `enum_name(code)` translate). So a value added in front moves the others. A
  host that keeps codes over time, in records say, compiles under `EnumCodes::Names`, where a code is made from the name
  alone. A parameter of an enum's type (`param toy.*_unit:
  enum utype;`) compiles to the constant value at its place in the enum's declaration order; a host loader turns names
  written in its data file into those places with `taclang::enum_params(sources, written)` (the entries to merge into
  the parameters, or every error).
- **Top-level defines** (`Program::defines`): `Func::call(host, args)`; `Func::call_in` reuses one frame across many
  calls within a think. A parameterless define is computed once per evaluation (one goal's instances, one firing, one
  host call and its reuses) and kept in the frame.
- **Constraints** (`Program::constraints`): `refuses(host, action, args)` (the pattern binds the action's arguments by
  their labels; an argument the action does not carry binds nothing, so the clause refuses nothing) and `fix(host,
  action, args)` (the first `fix` whose `where` holds: the label and its value). Their priority and claims are the
  host's.
- **Spend policies** (`Program::spends()`, the root's, `spend.rs`; LOOP.md section 6): each holds the resource, its
  kind, its value (`Val::Ent(ENUM_KIND, i)`), the trigger (`Trigger::Above { stock, above }`: `q(self)` and the
  threshold; `Trigger::When(c)`), the duration and the reserve as parameterless `Func`s, and the host's id of the fact
  `unspent`. The host keeps one `spend::Floats` per player and calls `update(spends, host, now)` at the start of each
  full think: each `Reading` says whether the trigger and the reserve held, whether the resource is unspent (the
  fact holds this think) and whether `unspent(R)` was raised (an event for the reactions and `wakes on`); a fault
  leaves the resource's state as it was. `Float` keeps, per game, the ticks unspent, the ticks held in reserve and the
  times it became unspent. `Program::answers` lists the forms that answer each resource. `resource_worth(R)` is a
  define the binding makes from its `worth`s, inlined where read.
- **The loop tree** (`Program::tree`, `tree.rs`): `tree::lower_loop` reads each loop form; `tree::tree` assembles the
  root and every loop its spawns reach. A loop the runtime runs has `scope any`, a parameter as its `cycle`, `serves`
  and (for the root) `goals` with scope words, `spawn ... for self`, `for q(self)`, `for started` or with the parent's
  parameters, `wakes on`, `runs`, empty `orient`, `decide` and `act` blocks (the forms it runs decide), at most one
  `record` in `observe`, and in `assess` at most one `continue while` with its margin, trend and reports, plus any
  `abort` and `change`. Anything else refuses the loop, with why. The host maps the loops' names onto its own loops and
  runs them.
  `tree::arbiter_order` gives the order of the forms at equal priority (REFERENCE.md, section 19).
- **Situations and metrics** (`Program::situations`, a `situ::Plan`): each situation kind's finder, places and members;
  each metric as its support lines in the binding's order (`by native q`, `by reference` with its `using` adapters,
  `by roll agg`). The host runs the procedure at the start of a loop's orient: it delimits this think's instances
  (the root kinds anchored on `self`, then each kind's `found by` per parent instance, ordered by depth, kind and
  anchor), computes each reading at most once per think within the binding's `assess budget`, and keeps each loop's
  vectors in a `situ::Record` (`record ... every n thinks keep d max m`; a host that writes a record out reads it back
  with `Record::from_parts`, its think count from `Record::thinks`). Readings carry their tier, age and confidence
  (`situ::Reading`); `log2` is a fixed table, never the platform's.
- **Assess's outcomes** (`outcome::Outcomes`, evaluated by `outcome::evaluate`): the first `abort` whose reason holds,
  else the first `change` (to a plan, or a proposal with its options in the fixed order: own authority first, then the
  expected effect, then the name), else the continue's margin and trend. A trend is per second of the binding's step, or
  per turn in a binding with `time turns` (`situ::Plan::step_ms`, `Binding::trend_step_ms`: 1000 there); a host passes
  the same step to `evaluate`, so a continue's trend and a form's `trend(m(s), w)` agree. The host applies the result:
  it ends an aborted loop, keeps a proposal for the loop's next decide, and raises an escalation to the named ancestor.
- **Response tables** (`Program::tables`, `respond::Table`): band sets with hysteresis and hold, row matching, ranking
  by the default tuple or a policy, the candidates that `takes`, `propose from` and `choose ... from` take, and the row
  record. The band states live in the host (`respond::States`, offered through `Host::table_states`; `respond::OHost` wraps
  any host with them).
- **Text queries**: a `query` form is lowered at each call site through its cache: the value by (query, arguments) from
  the host's view cache when the query reads only `basic` names, else from the frame's cache (one form's evaluation),
  else the body. The host keeps a `QueryState` for its think (`Host::queries`), starts it with `begin(tick)`, and reads
  each query's calls, evaluations and steps with `record()`. Every element a filter, aggregate or quantifier visits and
  every query call costs one step; past the fuel (`QUERY_FUEL`, 10,000 steps a think) the query faults. Without a
  `QueryState` (the default `queries()` is `None`) nothing is counted and nothing stops a query. The crate's wrappers
  (`situ::LHost`, `respond::OHost`, `inputs::InputHost`) pass every `Host` method of the inner host through except the
  one each adds; a test calls every method through each of them. A host that wraps another names it in `Host::inner`:
  every method it does not write itself is then the wrapped host's.
- **Draws** (`draw uniform(a, b)`, `draw chance(p)`, `draw x in S [: C] [by w]`, each `[once per K | match |
  player]`): a counter-based hash (`compile::draw_hash`: FNV-1a over the host's seed, the draw's site and its key,
  whitened by SplitMix64's finaliser), never a generator's state. The seed is the host's (`Host::seed`; a host without
  one faults every draw); the site the name of the form (or text query, define) the draw stands in, its ordinal among
  that form's draws, and its parts as written without their lines (a comment or a line above changes nothing; the same
  text in two forms draws apart; a draw in a query is one draw wherever the query is read); the key the value of `K`,
  nothing for `match` and `player`, and for a draw without `once` the time and how many times the site drew in this
  think. That count is no state of the compiled program: a host keeps it in a `compile::DrawState` for the think
  (`Host::draws`; `begin(tick)` starts a think, a new time starts the counts by itself, `reset()` makes a think
  evaluated again draw the same), and a host with none counts within each evaluation (its `Frame`). So the same think
  evaluated again from the same state draws the same, one think's evaluations (a goal's instances, then `give_by` and
  `effects_with`) draw anew at each read, and two players on one `Program` never touch each other's draws. `uniform`
  gives a number from a to b in the fixed point's steps, both
  included; `chance` true with the share p; a set draw an element where C holds, by the weights w (none: alike; a weight
  not above 0 leaves the element out; none left: no value).
- **Mark times**: `since(F(args))` asks the host (`Host::fact_since`) for the time since the newest mark of the fact
  started; a host that keeps none faults.
- **Math functions**: `sqrt`, `pow`, `exp`, `log` (natural) in the fixed point (`compile::math`), rounded to the nearest
  thousandth: `sqrt` exact in integers, `pow` by a whole exponent by fixed-point multiplication, the rest by series that
  use only IEEE basic operations (exactly rounded, so the same bits everywhere). A negative `sqrt`, a `log` of 0 or
  less, a fractional power of a negative number and a result beyond the numbers' range fault.

### Tasks

[TASKS.md](TASKS.md) says what a task is. The crate reads and checks the words; the host keeps the instances and their
members. What it works with:

- `SpawnFor::Started` on a `spawn` line, and `Effect::Start` from a `do`: the host makes the instance, unless the key
  runs or rests (`TreeLoop::rest`, the `cooldown`; `rest_from_start`).
- `TreeLoop` holds the tactic's clauses, most as a `Func` of the tactic's parameters: `timeout` (`for`), `at_least`,
  `priority`, `grouped`, `rescues`, `yields`, `yield_when`, `yields_never_to`, `lends`, `pace`, `leaves` (with the
  member as a further argument), `together`, `hands`, `ends_stop`, `soft`, `soft_except`, `soft_until`, `takes_free`,
  `trims`, `member_tag`, `squad_missions`.
- `Program::task_wants`: each tactic's `wants` as a goal, by the tactic's name. No loop runs it; the host asks it per
  running instance (`instances_in` with the key, then `give_by`, `until_holds`, `min_until_holds`, `max_units`, `pick`,
  `inertia`, `switch_margin`, `min_wants`) and gives out the units.
- `outcome::evaluate_young` instead of `outcome::evaluate` for an instance younger than its `at least`: only its `abort
  on` counts.
- `Host::task` answers the reads: a `TaskRead`, the tactic's name and the key. The default answers with the fault "this
  host keeps no tasks".

A few names are fixed in the crate: the kind `task` for the reads that give or take a task, the kind `own_unit` for a
member (`U`), the kind `squad` and the command `squad_form` for squad tactics, and the command `claim_unit` behind
`claims unit(...)`.

### What does not run

Everything else is checked but not compiled to run; the form is listed in `Program::not_executable` with why, and a
verdict's `runs` says the same. In this release that covers ladders, movement patterns, `sequence`, `switch` holds, the
reads of memory logs other than `since` of a fact, `else` between actions, `wants ... else none`, `throttle`,
`choose P { ... }` (`choose ... from` runs), `sub`, `assign by`, a goal's `together`, a goal or a reaction with
`until clear`, the reads of routes, curves and parameter tables (`section.key(i)`), an evaluation with a `taper` or
with a curve in a term, and the forms `method`, `property`, `allocate` and `pattern`.

A loop is stricter. Where a loop of the root's tree holds items of its own in `orient` (`attend`), `decide` (`plan`,
`expect`) or `act`, or readings or memory logs in `observe`, or where the strategy gives `weights`, `Program::compile`
refuses the whole program and says why ([LOOP.md](LOOP.md#2-how-taclang-maps-it)).

Some lines are read and checked for their form, but this release does not use their value: a binding's `factor`,
`relation`, `contest`, `fades`, `memory max`, `report max` and `precision`, and the names in a form's `covers`; of `list`
and `curve` only the unit counts.

## Determinism

The same texts, parameters and host answers give the same results on every run and platform:

- numbers are fixed point, thousandths in `i64`; `*` and `/` round toward zero in `i128`; no float is computed at run
  time (parameters are converted once, at compile time, by the host's precision) except inside `exp`, `log` and a
  fractional `pow`, whose series use only IEEE basic operations (exactly rounded on every platform) and round to
  thousandths;
- sets come from the host in ascending order (its contract) and are iterated in that order; `argmax` and `argmin` keep
  the first of equal keys;
- nothing reads a clock, a hash map's order or a random source: a draw is a hash of the host's seed, its site, its key
  and the count its host keeps for the think (no state lives in the compiled program); the query fuel counts steps,
  never time.

## Faults

A run-time fault (a division by zero, a missing value, a host refusal, the query fuel spent) is a `Fault` with its
source line and message. The form that faulted decides nothing that think; what the host does with the fault (log it,
count it) is the host's.

## Hot reload

`Watch` watches a folder of `.tacl` files for development. `poll()` recompiles when a file changed (by its time stamp
and size): a good edit becomes `current` and raises `generation`; a broken edit keeps the last good program and leaves
its errors in `errors`. A new parameter key still needs the host to reload its parameters.

## The dump and the keyword table

`dump::dump(sources, params, host, acting_max)` gives the compiled program as one JSON value in a stable order (shape
version `dump::VERSION`): the files and errors, the loop tree, every form with its text, priority, scope, claims, the
binding names it uses and the loop that runs it, the binding's declarations with their users, the parameters read
(per level), the subset, the situations and metrics, the response tables, and the keyword table. It is meant for tools
around the language, such as a static HTML browser of a program's texts.

`keywords::KEYWORDS` lists every word the parser recognises by its spelling, with its group, whether it is contextual,
and one sentence on what it is for. A test keeps the table equal to the words in `parse.rs` and `lex.rs`: a new keyword
needs its row.
