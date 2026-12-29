# Taclang language reference

This is Taclang as this crate's parser and checker read it. The parser (`src/parse.rs`, `src/lex.rs`) and the checker
(`src/check.rs` and `src/check/`) are the ground truth: where this file and the code differ, the code is right and this
file needs fixing. How the compiled forms run is [INTERPRETER.md](INTERPRETER.md); a first program is
[GETTING_STARTED.md](GETTING_STARTED.md).

Sections 1 to 14 are the core; sections 15 to 19 hold what makes texts shorter and what groups of units need.

## 1. The model

- **Loops.** One root loop per player (`strategy`) spawns sub-loops (`campaign`, `tactic`). Each loop runs observe →
  orient → decide → act → assess once per `cycle`, always forward, and an event can wake it early. A loop's cycle is a
  parameter, often one per level (`section.level.key`). What each phase is for, which forms belong to it, a worked
  think and what a host must run and record: [LOOP.md](LOOP.md).
- **Forms.** A `rule` is triggered behaviour. A `goal` hands out units: one instance per value of its `each` binder,
  each with a score and the units it wants. A `reaction` answers an event (`on e(...)`). A `constraint` refuses actions
  of other forms, or fixes one of their arguments. A `role` says which kinds may hold a role. A `define` is a shared,
  pure quantity; a `query` is a define that is cached and costed. `in L` places a form in loop L, where it sees L's
  parameters.
- **The allocation.** A goal has one instance per value of its `each` binder that passes `when`. Instances go by
  priority, then score. Each gets its `wants` from the free units (or in `give by` order), and nothing below its `min`.
  A running instance keeps its units while its holds allow; a better one takes them only above a switch margin
  (`inertia`, `switch margin`). The allocation is the host's: this crate computes the instances, their scores, wants and
  effects, and the host hands out the units.
- **Claims.** A claim is what a form holds while it runs: `units(role)`, `command(x)`, a claim kind the binding declares
  (`claim pump;`), or an ability's `charge(S, A)`. Two claims on one thing need a winner: by priority, then score, then
  the order of the loop tree (section 19). Granting claims is the host's (its arbiter).
- **Claims on single units.** `claims unit(E, as: T)` claims the units `E` names (one or a set; `E` reads the form's
  `each` names and `where` values) under the tag `T`, a value of an enum the texts declare: the forms that claim under
  one tag are one owner. The clause is the binding's command `claim_unit` called with the claim's arguments (the first,
  unlabelled, is `unit`) before the form's `do`, whenever the `do` runs; a binding without that command refuses the
  clause. The host keeps one owner per unit: a claim takes a unit from an owner of a lower priority, never from one of
  a higher priority, and from one of the same priority only above a switch margin after a hold (`inertia`); while the
  claim holds, no form of the same or a lower priority that does not claim under its tag orders the unit, and every
  change of owner is recorded. The binding declares how long a claim holds (until the next decision unless claimed
  again, a duration, the unit's life), the reads of the table (for example `owner_of(U)`, `free(U)`, `free_for(U, T)`)
  and what else may own a unit (a group whose task has a priority, an order from outside the texts, a hold of the fast
  loop).
- **Tasks.** A tactic can hold a group of units for as long as it runs, with clauses for who joins, who leaves and who
  may take a member. [TASKS.md](TASKS.md) explains owners and tasks; section 17 holds the grammar.
- **Priorities.** The language defines only the order P0 (highest) to P4 (lowest): the higher priority wins a claim.
  The usual meaning of each level is a convention, not a rule: P0 emergency, P1 reaction to the opponent, P2 the
  current plan, P3 standing economy, P4 background. A host may let only the higher priorities act in reactions: it
  gives the checker the highest priority at which a reaction may act (`acting_max`), and check 17 refuses a reaction
  below it whose `do` acts; such a reaction may still `mark` or `raise`.
- **Critical orders.** A form marks which of its orders are time-sensitive with `critical`, naming values of the
  binding's `enum order_part` (for example `start` and `end`); a goal's `critical start if C` marks the start only for
  the instances where C holds. What a critical order means for the order budget is the host's.
- **Roles.** A unit holds at most one role. The core declares a few roles (section 5); a binding declares its own.
- **Information tiers.** `seen` is in sight now. `remembered` was seen and is kept until seen gone. `believed` is the
  last picture of what cannot be seen. In a binding with `information hidden`, a query that reads hidden things takes a
  `tier` argument; own things are exact. **A default tier** saves writing it at every read: a rule, goal or reaction
  with the clause `tier remembered`, a query or define written `query q(E: unit_ref): credits tier remembered = ...`,
  and the prefix `remembered X` give every read of the binding inside them whose last parameter is a tier, written
  without it, that tier. The tier is filled in at parsing, so such a text decides exactly as the same text with its
  tiers written out; an explicit tier wins.
- **Holds.** A form with no duration clause is re-decided every think. A trigger reading `seen` needs a hold (check 2).
- **Numbers.** A text names parameters (`section.key`, `section.level.key` for the player's level, `section.key(i)` for
  a table) and the literals 0 and 1, nothing else. Units of measure are checked.
- **Determinism.** Arithmetic is fixed point (thousandths). Sets come from the host in ascending order and are iterated
  in it. `argmax` and `argmin` keep the first of equal keys; break ties with a tuple key `(a, -b)`.
- **No value** (`none`) is never 0 and never wins: in `min`, `max`, `min over`, `max over`, `argmin` and `argmax` an
  element whose key is `none` is passed over, and when every key is `none` (or the set is empty) the result is `none`. A
  set that is `none` is the empty set wherever a set is read: a filter, an aggregate, `count(S)`, `in`, `for`, `each`,
  `some` (false) and `all` (true). A condition with no value is false for `when`, `and` and `or`; `not` of it has no
  value either.

## 2. Texts, forms and layout

A text is a `.tacl` file, or a fenced block of a Markdown file whose info string is empty or `tacl` (`md_blocks`).
`--` starts a comment. A text holds forms; each form is written either with braces or in layout:

```tacl
reaction exposure { on sighting(T) at R; when T.near; do mark exposed(R) for toy.keep_s; within 1 thinks; priority P2; }

reaction exposure
  on       sighting(T) at R
  when     T.near
  do       mark exposed(R) for toy.keep_s
  within   1 thinks
  priority P2
```

Both read to the same tree. The layout's **offside rule**:

- a form starts at column 0 and runs to the next line at column 0;
- its clauses start at the body's indentation; a deeper line continues its clause;
- a clause word alone on its line whose next lines are deeper opens a block (`sequence`, `observe`, `orient`, `decide`,
  `act`, `assess`, `goals`, `weights`, `budget`, `do first`);
- a continuation line starting exactly at the clause's value column (the column of the first token after the clause
  word) is a new item, as if a `;` stood before it, unless it starts with a connector (`and`, `or`, `|`, `else`, `:`,
  `otherwise`, `of`, `over`, `by`, `then`, `consider`, `for`, `if`, an operator), which continues the item;
- only spaces indent: a tab is an error.

Other readings: clauses come in any order, each once, except the repeatable ones (`where`, the hold lines, `refuse`,
`fix`, `spawn`, `spend`, `owns`, `takes`); a missing required clause, a clause the form does not have, or one written
twice is an error. A form's name may be dotted (`patrol.relief`) and uses only letters, digits, `_` and `.`. A `;` after
a block's `}` is optional. A `with` clause is a form's last (section 15). A unit after a quantity is one unit name
(`toy.x_s s`); compound units appear in declarations only. Conditions and expressions share one precedence ladder: `or`
< `and` < `not` < comparison < `+ -` < `* /` < unary minus < `.field`; the checker asks for a condition (`bool`) where
one stands.

Every word the parser recognises by its spelling has a row with a one-sentence explanation in `src/keywords.rs`
(`KEYWORDS`): reserved words start a form, a clause, a declaration or a block item, or are operators written as words;
contextual words are reserved only after another keyword (`by` after `assign`). A test keeps the table equal to the
words the parser recognises.

## 3. Bindings

A **binding** is a game's vocabulary, written as a `binding` form. A text may name only what the binding declares, the
core vocabulary (section 5) and its own local names; anything else is an error. Several `binding` forms of one name add
up, so a large binding can be split over files.

| Line | Declares | Example |
| --- | --- | --- |
| `time` | the step: `time steps n unit;` or `time turns;` | `time steps 50 ms;` |
| `information` | `perfect`, or `hidden` (queries over hidden things take a tier) | `information hidden;` |
| `unit` | units of measure and their dimension | `unit credits: value, cells: distance;` |
| `level`, `mode`, `role`, `claim`, `enum` | names | `level low, high;`, `mode quiet, other;`, `enum bearing { north, south };` |
| `kind` | a kind of thing, its fundamental and fields | `kind piece: asset { worth: credits; near: bool; };` |
| `command` | the command API, with labelled arguments | `command station(group: group, at: region, lanes: 1);` |
| `event` | a typed event; a reaction binds by position, `at` by label | `event sighting(thing, at: region);` |
| `query` | a read: signature, result type, optional meaning | `query worth_of(region): credits "what a region is worth";` |
| `fact` | what forms `mark` and read; `fades half_life e` after it says that the fact fades from memory with that half-life (read and not used: a mark lasts as its `mark` says) | `fact exposed(region);` |
| `resource` | a spendable resource: its kind (`renewable`, `depletable`, `finite`), the query of its stock, its relative worth; the root must declare its spend policy (checks 70, 71; [LOOP.md](LOOP.md#6-resources-must-be-spent)) | `resource credits: renewable stock credit_stock worth 1;` |
| `param` | the shape of parameters by key pattern: `number u`, `enum E`, `table(i) of u`, `list of u` (a list of numbers) or `curve(x) of u` (a function of one unit `x`, interpolated) | `param toy.*_s: number s;`, `param toy.*_unit: enum utype;` |
| `factor`, `relation` | a named factor computed from parameters, a relation between kinds; both are accepted and not used, and no text can call them | `factor weight(p) = toy.w;`, `relation feeds(a, b);` |
| `layer`, `graph`, `identity` | names: layers of the world's map, graphs that routes run over, what identifies an owner or a thing; they are only stored, but a layer's or a graph's name may stand as a value of type `kind` | `layer terrain;` |
| `contest` | what memory is kept per (a contested area, in a persistent world's binding); accepted and not used | `contest theatre;` |
| `memory max`, `report max`, `precision` | the most memory the memory logs may use, the most reports, how many decimals numbers keep; accepted and not used: numbers are fixed point with three decimals | `precision 3;` |
| `mechanic`, `trace` | a mechanic of the host with the keys it reads; a line of the host's decision record | `mechanic M1 "..." reads toy.keep_s affects command;` |
| `ability`, `state`, `attribute`, `removal`, `effector`, `engagement` | abilities and states (section 11) | `ability blink { of piece; ... }` |
| `subset`, `movement` | the core features the game accepts (section 6) | `subset reads now;`, `movement standoff by standing;` |
| `situation`, `metric`, `evaluation` | situation kinds and the metrics the game supports (section 7) | `metric force(s) by native own_value;` |
| `bands`, `responses`, `policy` | band sets, response tables, ranking policies (section 8) | `responses answers for boundary { ... }` |
| `queue` | a producer's queue (section 9) | `queue production of structure: kind len toy.len feed 3;` |
| `basic`, `live`, `size` | what text queries may cache and how large sets are (section 10) | `size crowd 1000: pieces;` |
| `ratio cap`, `assess budget`, `proposal max` | limits of the metric runtime and of proposals | `ratio cap 16;` |
| `default` | what a clause says where a form leaves it out (section 15) | `default scope any;` |
| `taxonomy`, `classify`, `class ... follows` | unit and infrastructure classes (section 18) | `taxonomy domains ground, air;` |

A `fact`, an `enum` or a `param` may stand alone in a text, at column 0 like a form: `enum crew { crew_guard, crew_hunt
}`. It is a binding of that one declaration.

**Types**: the kinds (core and declared), `set(k)`, `bool`, `1` (a plain number), the units the binding declares and
the core's time units (`ms`, `s`, `min`, `steps`, `turns`) and `%`, the count `thinks`, and compounds such as `credits /
min`. `turns` is the step of a binding with `time turns` (and an error in a binding with `time steps`). `thinks`
counts a loop's thinks and converts to no time (a think's length is its loop's cycle): it is accepted where the
language counts thinks, `within` (`within 1 thinks`) and a record's `every n thinks`, and nowhere a time is asked for
(a mark's duration, a cycle, a comparison with seconds).
The standard dimensions are `time`, `distance`, `value` and `durability`; a binding's `unit` may name another (`unit
litres: volume;`).

**Any enum's value.** A signature's type `enum` takes a value of any enum, the binding's or one a text declares in its
own binding block, and a query of result type `enum` gives one: a host that keeps a text's own values reads them
without knowing the enum (a host that keeps each squad's mission, a value of the text's enum, answers a query such as
`squads_with(m_attack)`). `=` and `in` compare such a value with any enum's.

**A query's arguments.** In a signature (`query near(piece, lo: cells, hi: cells): bool;`) the unlabelled arguments
come first and are required; the labelled ones are optional. A call gives its unlabelled arguments by position and its
labelled ones by label, in any order (`near(P, hi: 9, lo: 2)` is `near(P, lo: 2, hi: 9)`); the host receives them in
the signature's places, a place left out before a given one as no value.

**A kind named as a value** (`own_count(piece)`, `filter: piece`) has the core type `kind`: it fits an argument of type
`kind`, `=` and `in` compare it with a value of any kind (`type_of(U) = piece` holds where the host's value for
`piece` is that unit type), and it does not fit a query's argument of a declared kind (a command's arguments are
checked by label only); the host's `kind_value(name)` gives its value at run time (a host with a table of its kinds
by name answers it from that table).

**Comparing kinds.** `=`, `!=` and `in` between two kinds need one to fit the other (equal; `place` and a place kind;
`unit` and a unit kind; `enum` and an enum's value) or one side to be a wildcard (`kind`, a kind named as a value; a
log's `entry`). Anything else could never hold and is an error: a value of one enum against another enum's
(`colour_of(P) = square`), a piece against a spot.

**Spendable resources.** `resource R: kind stock q [worth e] ["meaning"], ...;` declares the resources that must be
spent: `kind` is `renewable` (an income), `depletable` (a finite source worked over time) or `finite` (no income;
spending cannot be undone), `q` a binding query `q(player)` giving a quantity, `e` a plain number (literals allowed, as
in any binding; 1 where none is given). A binding with resources also has the enum `resource` (their names, in order:
`credits` is a value), the fact `unspent(resource)` and the event `unspent(resource)`, which the runtime keeps and
raises (no form marks the fact), and the define `resource_worth(R: resource): 1`. Every root strategy over it declares a
spend policy per resource (section 4, `spend`) and answers each (check 71). A binding without `resource` lines is
untouched.

**Parameter patterns.** `param toy.*;` admits every key under `toy.` as a plain number; `param toy.*_s: number s;` gives
the keys ending in `_s` the unit `s`. A key matched by no `param` line, or by two of different units, is an error.

**A parameter of an enum's type.** `param toy.*_unit: enum utype;` makes the keys ending in `_unit` values of the enum
`utype`: a read (`train(unit: K, type: toy.main_unit)`) has the enum's type, so it compares with that enum's values
only and fits an argument of that enum, and arithmetic and ordering on it are type errors. In the data (a map of
numbers, as every parameter) its value is the value's place in the enum's declaration order, 0 first; check 12 refuses
any other number, in every data set and level. A host whose data file writes the value's name (`main_unit = "light_t"`)
turns it into that number with `taclang::enum_params`. Which kind a form chooses is then data, which a search over
parameters can change.

**Lists, tables and curves.** A parameter's data is one number. For `list of u`, `table(i) of u` and `curve(x) of u`
only the unit `u` is used in this release, as for `number u`, and a form that reads a table (`section.key(i)`) or a
curve (with `interp`) does not run.

## 4. Grammar

`[ ]` optional, `{ }` repeated, `|` or, `"x"` a keyword.

```ebnf
form       = rule | goal | reaction | constraint | role | define | query | strategy | campaign | tactic | binding ;
             (* also twin (section 16) and the rarely used forms at the end of this section *)
heading    = formword name { "." name } [ "(" name ":" kind { "," ... } ")" ] [ string ] ;
             (* exactly this: no "(P1, ...)", "A, B" or "A / B"; parameters only on loops *)
body       = "{" clause { ";" clause } "}" | layout ;

rule       = "rule" heading ; needs scope, priority, do | sequence | ladder ;
             may have each, enabled by, when, where, holds, claims, owns, then, covers, throttle, critical, in, cap, relax,
             takes, tier, twin, with
             (* each: the rule fires once per binder tuple that passes its filters, its where and its when, in the sets'
                order, as a goal has one instance per tuple; `fire` gives all firings' effects in that order, `firings`
                each tuple's values and effects, for a host that arbitrates every tuple on its own *)
goal       = "goal" heading ; needs scope, score, wants, priority ;
             may have each, enabled by, when, where, min, max, pick, inertia, switch margin, give by, sub,
             do | sequence | ladder, holds, claims, owns, covers, critical, in, takes, tier, twin, with (rarely: together,
             assign by, then)
enabled    = "enabled" "by" param ;   (* the form's switch: on where the parameter is above 0; off, the form reads
                                          nothing and gives nothing (no binder, where or when is evaluated) *)
reaction   = "reaction" name "on" event "(" names ")" [ "at" name ] ; needs do, priority ;
             may have when, where, within, holds, claims, owns, in, tier, with
constraint = "constraint" heading ; needs scope, priority, refuse | fix ; may have when, where, with
role       = "role" name [ string ] "fill" fill { "|" fill } [ "max" expr [ "per" kind ] ]
             [ "yields" ( "never" | "margin" expr ) ] ;   (* fill: any | k1, k2 (both) *)
define     = "define" name [ "(" name ":" kind { "," ... } ")" ] ":" type "=" expr ;
override   = "override" ( define | query ) ;   (* section 10, "Overrides" *)
loop       = ( "strategy" | "campaign" | "tactic" ) heading ; needs scope, cycle, orient, decide, act, assess
             (a strategy also goals { name: cond }, weights { name: expr }) ;
             may have serves, priority, observe, spawn, runs, rules, wakes, budget, rescues, with; the root strategy spend
             (one per resource); a tactic the task clauses of section 17
             (* goals: a goal's cond may be a scope word: the goal is the root's where it holds;
                serves g { "," g }: in order, a root child's parent goal is the first its mode's root holds;
                runs name { "," name }: the records whose proposals belong to the loop, `rest` every other;
                wakes "on" event { "," event }: the events that wake the loop early *)

scope      = "scope" name { "," name } ;            (* any, or the binding's modes and levels *)
priority   = "priority" ( "P0" | "P1" | "P2" | "P3" | "P4" | "as" name ) ;   (* as O: goals; O an each name *)
each       = "each" name "in" expr [ ":" cond ] { "for" name ( "in" | "=" ) expr [ ":" cond ] } ;
where      = "where" name [ "(" names ")" ] "=" expr { ";" ... } ;   (* in order; a later one reads an earlier;
                                                        the ones `when` reads run before it, the rest after it *)
score      = "score" expr | "score" [ "weight" expr ] { "consider" [ name ":" ] expr "by" param } ;
wants      = "wants" ( "none" | "rest" | want { "|" want } [ "else" "none" ] ) ;
want       = role ":" [ mobility ] ( quantity kind { "+" quantity kind } | "until" cond "of" kind { "+" kind } ) ;
min        = "min" ( expr | "wants" ) ;              (* min wants: all or nothing *)
give       = "give" "by" expr [ "if" cond ] ;        (* U: the unit handed out; lowest first *)
sub        = "sub" name [ "(" args ")" ] { "," ... } ;
hold       = [ "holds" ] ( "while" cond | "until" cond | "for" dur | "at" "least" dur | "cooldown" dur [ "per" name ]
           | "switch" "on" cond [ "for" dur ] "off" cond | "held" "while" "remembered" ) ;
claims     = "claims" name [ "(" args ")" ] [ "max" param ] { "," ... } ;
owns       = "owns" ( "class" | "infra_class" ) name { "," name } ;   (* section 18 *)
within     = "within" dur ;                          (* 1 thinks *)
refuse     = "refuse" pattern { "," pattern } [ "where" cond ] ;
fix        = "fix" pattern [ "where" cond ] "to" label ":" expr ;
pattern    = command [ "(" [ [ label ":" ] ( name | "_" ) { "," ... } ] ")" ] ;   (* binds the action's arguments *)
critical   = "critical" name { "," name } [ "if" cond ] ;

do         = "do" ( actions | "first" "{" guarded { ";" guarded } "}" ) ;   (* first: the first whose guard holds;
             a repeated item counts where it gives an effect for at least one element, and then gives all of them *)
sequence   = "sequence" "{" number actions { hold } { ";" ... } "}" ;      (* a step waits on its until *)
actions    = guarded { ";" guarded } [ "else" action ] ;   (* else: where the host refuses; checked, not executed *)
guarded    = action [ "for" name "in" expr ] [ "if" cond | "otherwise" ]
           | "first" "for" name "in" expr "{" choice { ";" choice } "}" ;   (* "Choosing", below; in `do` only *)
choice     = action { "," action } [ "if" cond | "otherwise" ] ;
action     = name "(" args ")"                       (* a command of the binding or a core action *)
           | "mark" fact [ "(" args ")" ] ( "for" dur | "until" cond ) | "raise" goalname "by" expr
           | ( "start" | "restart" ) tactic "(" expr ")"                                      (* section 17 *)
           | "use" "(" expr "," ability [ "," ( "at" | "on" ) ":" expr ] ")"
           | ( "toggle" | "autocast" ) "(" expr "," ability "," ( "on" | "off" ) ")" ;

observe    = "observe" "{" { name "=" expr } "}" ;
orient     = "orient" "{" { "attend" name ":" ( "self" | "opponent" | "any" ) ( "weak" | "strong" ) "at" expr
                            [ "value" expr ] [ "urgency" expr ] "when" cond } "}" ;
decide     = "decide" "{" { "plan" act "(" args ")" [ "using" expr ] [ "target" expr ] "gain" expr [ "spread" expr ]
                            { expect } [ "claims" claim { "," claim } ] [ "when" cond ] | expect } "}" ;
expect     = "expect" name ":" cond ( "within" dur | "throughout" ) ;
act        = "engage" | "hold" | "withdraw" | "wait" | "move" | "watch" | "produce" | "expand" | "connect" | "exchange" ;
             (* the act block: "act" "{" { action } "}" *)
assess     = "assess" "{" [ "continue" "while" cond ] { "abort" "when" cond } { "change" "when" cond "to" plan } "}" ;
spawn      = "spawn" ( "campaign" | "tactic" | "strategy" ) name [ "(" args ")" ] [ "for" ( expr | "started" ) ] ;
             (* for self: one; for q(self): one per element; for started: one per `start` *)
spend      = "spend" resource ( "above" expr | "when" cond ) [ "for" dur ] [ "unless" cond ] ;
             (* the root's spend policy (checks 70, 71): the stock q(self) above expr, or the trigger cond, held for dur
                (none: at once), while the reserve does not hold; then unspent(resource) *)
resourcedecl = "resource" name ":" ( "renewable" | "depletable" | "finite" ) "stock" query [ "worth" expr ] [ string ]
             { "," ... } ;   (* a binding's *)

expr       = e1 { "or" e1 } ;  e1 = e2 { "and" e2 } ;  e2 = [ "not" ] e3 ;
e3         = sum [ ( "<" | "<=" | "=" | "!=" | ">=" | ">" ) sum | [ "not" ] "in" sum ] ;   (* membership *)
sum        = prod { ( "+" | "-" ) prod } ;  prod = unary { ( "*" | "/" ) unary } ;  unary = [ "-" ] primary { "." field } ;
primary    = number | param [ unit ] | name | name "(" args ")" | "(" expr { "," expr } ")"   (* a tuple *)
           | "{" [ expr { "," expr } ] "}"                                                    (* a set literal *)
           | ( "all" | "some" ) name "in" expr ":" cond
           | ( "sum" | "count" | "max" | "min" | "argmax" | "argmin" ) "over" name "in" expr [ "of" expr ]
           | "group" "of" quantity kind { "+" quantity kind }                                 (* needs units(...) *)
           | "values" "(" enum ")" | ( "seen" | "remembered" | "believed" ) primary
           | "route" "(" name "," name ")" "over" name "from" expr
             [ "to" expr ] [ "cost" expr ] [ "avoid" expr ] [ "end" expr ]
           | ( "interp" | "freshness" | "gap" | "keys" ) "(" args ")"
           | "typical_gap" "(" name "->" name "within" dur "min" expr [ "where" cond ] ")"
           | "unanswered" "(" name "->" name "within" dur [ "where" cond ] ")" ;
arms       = expr "if" cond { ";" expr "if" cond } [ ";" expr "otherwise" ]     (* in where, observe, arguments *)
           | expr "else" expr { "else" expr } ;             (* the first that has a value; section 15 *)
param      = section "." key | section "." "level" "." key | section "." key "(" args ")" ;   (* the last: a table *)
args       = [ [ label ":" ] expr { "," ... } ] ;   (* unlabelled by position, required; labelled ones optional *)
```

**Choosing.** `do first { ... }` takes one item for the whole form: the first whose guard holds. `first for X in S { ...
}` is an item of a `do` list and chooses for every element of `S` on its own; the first line whose guard holds gives all
its actions, separated by commas, and the lines after it are not read for that element:

```tacl
rule tend_beds "a dry bed is watered; another bed in full sun is aired"
  scope    any
  do       first for B in beds() {
             water(bed: B, amount: thirst(B)), mark parched(B) for greenhouse.parched_s
               if thirst(B) >= greenhouse.thirst_litres;
             vent(bed: B) if warm(B) }
  priority P3
```

A line of `first for` has no `for` of its own, and it cannot stand in `then`, in a `sequence` or in `choose`.

**Routes, curves and logs.** `route(a, b) over g from P to Q` is a planned path over the graph `g` between two places;
`cost` prices it and `avoid` names what it steers clear of. `interp(curve, x)` reads a curve piecewise linearly at `x`,
clamped beyond its ends. `freshness` is how fresh a remembered thing is, from 1 down to 0 as it ages; `gap` is the time
between the two events of a matched pair; `keys` gives the keys a memory table holds, in key order. Over two memory
logs, `typical_gap(a -> b within d min n)` is the lower median gap between their matched events (write the unit after a
parameter, `within toy.wait_s s min toy.pairs`, or `min` is read as minutes), and
`unanswered(a -> b within d)` is a condition: an entry of `a` has not been followed by one of `b` within `d`. These
reads are accepted by the checker, but a form that reads one does not run in this release.

A goal's granted units are `group`, or each wanted role's name (`watch(watcher, at: P)`); an `until C` reads the units
assigned so far in the role's name (`until group_value(main_group) >= need of fighter`). An event reads as a condition
(`until probe_result(group)`).

**Rarely used clauses and actions.** (`draw` is in section 5.)

- `choose P { a: actions  b: actions } default a [wait d]`, an action, offers named options and takes the default unless
  another is picked within `wait`. It is checked (check 29: the default is an option), and a form with it does not run.
  `choose P from T default first` (section 8) does run.
- `throttle every d [on change of e, ...]` limits how often a form acts: once in `d`, and with `on change of` only when
  one of those values has changed. It is checked, and a form with it does not run.
- `covers f, ...` names the forms whose duty this form covers. It is a note for readers: nothing checks the names or
  acts on them.
- `sub name [(args)], ...`, in a goal, names the sub-forms the goal is made of (a loop with parameters takes them all).
  A goal with it does not run. In a method's subtask, `sub name` is that step.
- `assign by e [if C]`, in a goal, chooses how actors are assigned to it. A goal with it does not run, and neither
  does one with `together a, b`; `give by` (section 11) is the order in which a host hands units out.
- `until clear(e)`, a hold, lasts until the named area `e` is clear. A rule with it runs, the hold being the host's; a
  goal or a reaction with it does not run. In `queue clear at P` (section 9), `clear` pauses the entries of the forms
  ranked after this one.

**Expectations.** In an `attend` line, `urgency e` says how quickly the attention needs an answer. `expect name: C within
d` states what should become true if a plan works, and `expect name: C throughout` what must hold the whole time; it
stands alone in `decide` or after a plan's `gain`. Both are checked and, like the other items of the loop blocks, do not
run: `Program::compile` refuses a loop of the root's tree that holds them
([LOOP.md](LOOP.md#2-how-taclang-maps-it)).

**Memory logs.** An `observe` block may declare logs of events:

```ebnf
memorylog  = ( "remember" | "tally" | "report" ) [ "believed" ] name "(" name ":" kind { "," ... } ")"
             "from" source { "," source } ( window | decay | "up" [ "to" name ] ) ;
source     = "on" ( "rise" "(" expr ")" "sampled" expr | [ "report" ] event "(" args ")" [ "where" cond ] )
             [ "add" expr "to" expr | "record" "(" args ")" ] ;   (* add: a tally's; record: remember's and report's *)
window     = "window" ( dur | "contest" ) "capacity" expr [ "per" name ] ;        (* a remember's *)
decay      = "half_life" dur [ "floor" expr ] "capacity" expr ;                   (* a tally's *)
```

`remember` is an event log with a window (`window contest`: no time limit) and a `capacity`, the number of entries it
holds. `tally` is a number that adds up events and fades with its `half_life`, down to its `floor`, over at most
`capacity` entries. `report` is a report that an ancestor loop receives (`up to` names the ancestor) and that `inform`
names (section 7). `rise(C) sampled d` counts a rise of `C` as an event, `C` being looked at every `d`. The logs are
checked and do not run (only `since(F(args))` of a fact does): `Program::compile` refuses a loop of the root's tree that
holds one, except a `report` beside a `record`, which serves as the declaration that `inform` names.

**Rarely used forms.** A form of these four kinds is read, and is not run in this release.

```ebnf
method      = "method" name [ string ] "for" name "(" names ")" body ;   (* needs scope, subtasks; may have when,
                                                                            ordering, depth max *)
subtasks    = "subtasks" subtask { ";" subtask } ;
subtask     = name ":" ( action | "sub" name
                       | "spawn" ( "campaign" | "tactic" | "strategy" ) name [ "for" expr ]
                         [ "budget" "{" { name ":" expr ";" } "}" ] ) { hold } ;
ordering    = "ordering" ( "ordered" | name "<" name { "," name "<" name } ) ;
property    = "property" name [ string ] body ;       (* needs scope and at least one of always, never, within; may
                                                         have checked in *)
temporal    = "always" cond [ "implies" "within" dur ":" cond ] | "never" cond | "within" dur ":" cond ;
checkedin   = "checked" "in" name { "," name } ;
allocate    = "allocate" body ;                       (* no name; needs pool, order, give, rest *)
allocclause = "pool" expr | "order" expr | "give" words | "rest" name | "keep" expr | "take" expr ;
                                                      (* the words after give are not read *)
patternform = "pattern" name "(" names ")" body ;     (* needs when, gain; may have threatens *)
patternclause = "when" cond | "gain" expr | "threatens" expr ;
```

A **method** breaks a task into named `subtasks`, and `ordering` states which must come before which (`ordering
ordered`: in the order written). A **property** states what must hold: `always C` at every moment, `never C`, and
`always C implies within d: D` or `within d: C` set a deadline for an answer. An **allocate** form names the set of actors
it hands out (`pool`), the order in which it serves its demands, how it gives them out and what gets the rest; `keep`
holds some back and `take` says how much to take from the pool. A **pattern** has a condition and what it gains, and
`threatens` says what it puts at risk. The names used in `subtasks`, `ordering` and the clauses of `allocate` are not
checked.

## 5. Built-in vocabulary

These names need no declaration (`src/check.rs`). A binding that declares a signature for a core read is checked against
its own signature instead.

- **Core actions** (`CORE_ACTIONS`): `watch`, `scout`, `probe`, `concentrate`, `flank`, `withdraw`, `garrison`,
  `recall`, `research`, `produce`, `consume`, `move`, `sense`, `effect`, `capture`, `connect`, `disconnect`,
  `exchange`, `decay`, `engage`, `hold`, `wait`, `expand`, the ability actions `use`, `toggle`, `autocast`, and the
  movement patterns of section 6. Besides them, the group actions `form`, `become`, `join`, `merge`, `release`,
  `dissolve`, the task actions `start` and `restart`, and `mark` and `raise`.
- **Core reads** (`CORE_READS`, each with its result type): `now`, `closing`, `act_left`, `can`, `ready`,
  `cooldown_left`, `charges`, `has`, `state_left`, `stacks`, `uses_within`, `arrival`, `output`, `rate`, `per_use`,
  `pending`, `left`, `engage_time`, `target`, `arriving_value`.
- **Math functions** (the operations' list `OPS`): `sqrt(x)` (a dimension whose exponents are all even is halved,
  `sqrt(a_cells * b_cells)` is in cells; any other dimension's root goes unchecked), `pow(x,
  y)` (y a plain number; plain where x is), `exp(x)` and `log(x)` (the natural logarithm; plain numbers only), rounded
  to the nearest thousandth (docs/INTERPRETER.md "Math functions"). A binding's own query of one of these names goes
  first.
- **Draws** (`draw uniform(a, b)`, `draw chance(p)`, `draw x in S [: C] [by w]`, each `[once per K | match | player]`)
  and **mark times** (`since(F(args))`) run where the host gives a seed and keeps mark times (docs/INTERPRETER.md); the
  binding's subset lists `draw` and `since` among its reads. A draw's site is the name of the form (define, text query,
  loop) it stands in, its ordinal among that form's draws and its parts as written, so lines added or removed around it
  leave its values as they were; a draw without `once` counts in the host's draw state of the think. (The parameter
  `taclang.legacy_eval` selects an older way of evaluating, for a host with recorded games of old texts; leave it out.)
- **Core queries** (`CORE_QUERIES`): the operations `min`, `max`, `abs`, `round`, `count`; value and information terms
  (`value`, `base`, `certainty`, `age`, `expected_gain`, `measured_gain`, `trend`, `relative_trend`, `momentum`,
  `expected`, `spread`, `discount`, `known`, `last_seen`, `seen_since`, `reaction_time`, `initiative`); and words of
  territorial strategy games (`distance`, `path_cost`, `reach`, `within`, `owner`, `controls`, `control_strength`,
  `assets`, `threat`, `counters`, `connected`, `watched`, `believed_strength`, `committed`, `visible_to`, `border`,
  `border_stretch`, `approach`, `corridor`, `across`, `weak_spot`, `rear`, `side`, `behind`, `own_reach`, `home`,
  `strength`, `home_need`, `surplus`, `income`, `upkeep`, `net`, `local_ratio`, `worth`, `worth_behind`, `hold_cost`,
  `weakness`, `gain`, `hops`, `groups`). A core query the binding does not declare is read unchecked (a warning); a
  name the binding declares itself (an enum value, a kind, a mode, a situation kind, a band) goes before a core query
  word of the same spelling (`enum shape { round, square }` makes `round` the shape).
- **Core events** (`CORE_EVENTS`): `goal_end`, `expectation_failed`, and `incursion`, `sighting`, `region_lost`,
  `holding_lost`, `seen_removed`, `probe_result`.
- **Core roles** (`CORE_ROLES`): `watch_post`, `scout`, `probe`, `main_group`, `reserve`, `harass_group`, `garrison`,
  `line`.
- **Core kinds**: `player`, `region`, `position`, `site`, `boundary`, `sector`, `unit`, `structure`, `group`, `kind`,
  `tier`, `place`; a `place` is any of `region`, `position`, `boundary`, `line`, `structure`, `site`, `sector`,
  `section`, `stretch`.
- **The library** (`LIBRARY`), defines visible to every text and checked against the binding where a text reads one:
  `focus_value`, `exposure`, `required_force`, `breaks`, `exposure_time`, `refuge`. They read binding queries such as
  `threat`, `assets`, `defender_multiplier`, `ratio_bar` and `fallback_points`, which a binding declares if its texts
  use the library.
- **The situation library** (`ASSESS_LIBRARY`): the situation kinds `whole`, `area`, `boundary`, `encounter`, `group`,
  `holding`, and a catalogue of metrics in three layers (physical, information and command, moral), each with its type,
  roll-up and the readings it needs; section 7.

The territory words among the core queries, events, roles and kinds are for games about territory. A game without it
simply does not use them.

## 6. Movement patterns, ladders and the subset

**Movement patterns** are core actions whose meaning is a reference text, each realised by the binding `by standing`
(the game's own unit behaviour), `by command` or `by text`: `offset(g, from: S)`, `withdraw(g, to: P)`,
`disengage(g, to: P)`, `spread(g, against: S [, apart: d])`, `fall_back(g [, from: S])`, `screen(g, for: h, from: S)`,
`standoff(g, x)`, `flank(g, x)`, `concave(g, facing: x [, at: P])`, `concentrate(g, at: P)`,
`pincer(g1, g2, x, window: w [, along: (r1, r2)])`, `hit_and_run(g, x, window: w, to: P)`, `bait(g, x, into: P)`,
`feint(g, at: P, spend: v)`, `chase(g, x, leash: d [, from: A])`. Their reads: `closing(x, y [, tier])` (distance per
second, negative while x opens distance), `act_left(u)`, `threat(..., by: area)`, `defender_multiplier(..., from: p)`;
the library's `exposure_time(U, N, tier)` and `refuge(g, N)`.

**The subset.** A binding declares which core features of the whole language its game accepts: `subset actions ...`,
`subset reads ...`, `subset clauses ...`, and the movement patterns with how each is realised (`movement standoff by
standing, fall_back by command;`). A core action, read, term or clause outside it is refused at compile time (check 51).
A binding with no `subset` or `movement` line accepts the whole language.

**Ladders.** In place of `do`, a rule or a goal may give a ladder of rungs, cheapest first, each with its condition
(an illustration over a binding with these names):

```tacl
goal evade "graded evasion: the deepest rung whose time and indications hold"
  scope    any
  each     U in units_of(skirmishers)
  where    t    = exposure_time(U, opponent, believed)
           near = some X in believed_effectors(opponent) : closing(X, U, believed) > 0
  score    0
  wants    none
  ladder   offset(U, from: opponent)                  if t <= toy.offset_s and near
           withdraw(U, to: refuge(group, opponent))   if t <= toy.open_s and near
                                                      claims evasion(group_of(U)) max toy.deep;
           disengage(U, to: refuge(group, opponent))  if t <= toy.break_s and near
  cap      offset if act_left(U) * toy.finish_margin < t
  relax    after toy.relax_s
  claims   command(U)
  priority P1
```

Each think the deepest rung whose condition holds is taken (none: keep); a `cap` that holds lowers it; a deeper rung
replaces the held one at once, a shallower one waits `relax after` on the held rung, then steps back one. A rung's claim
with a capacity (`max k`) is mutual support: an instance refused it falls to the next cheaper rung. Ladders and movement
patterns are checked (checks 51 to 53) but not executed by this release.

## 7. Situations and metrics

A **situation** is a delimited part of the contest (the whole, a boundary, an encounter, a group, ...), declared by the
binding as a kind nested `in` another. A **metric** is a standard number of a situation, read as a call whose first
argument is the situation: `force_ratio(situation(F), opponent, remembered)`. Its type is one of `value`, `ratio`,
`share`, `time`, `rate(unit)`, `distance`, `count`, `score`: a ratio is never added, a share never compared with a
ratio, and readings of ratios, shares or times are never summed with `sum over` (check 54). A metric over the opponent's
members takes a tier (check 55). A reading has parts: `confidence(m(...))`, `age(m(...))`, `tier(m(...))`,
`capped(m(...))`; a loop's record gives `was(m(...), ago: d)` and `trend(m(...), w)`.

```ebnf
situation  = "situation" name [ "in" name ] "{" { ( "sides" names | "anchor" kind | "members" expr | "places" expr
             | "window" "back" dur "ahead" dur | "found" "by" call | "siblings" ( "partition" | "overlap" )
             | "depth" "max" expr ) ";" } "}" ;
metricdecl = "metric" name "(" name ":" kind { "," ... } ")" ":" stdtype "roll" agg [ "needs" names ] [ "=" expr ] ;
stdtype    = "value" | "ratio" | "share" | "time" | "rate" "(" unit ")" | "distance" | "count" | "score" ;
agg        = "sum" | "min" | "max" | "ratio_of_sums" | "recompute" | "weighted" "by" expr | "none" ;
metricline = "metric" name [ "(" args ")" ] "by" ( "native" name | "reference" [ "using" name ":" name { "," ... } ]
             | "roll" agg ) [ "confidence" ( "min" | "weighted" ) ] ;
evaluation = "evaluation" name "for" kind "{" { "term" name ":" expr "norm" ( "stakes" | "parent" | "log"
             | "margin" "against" expr | "as_is" ) [ "by" param ] "weight" param ";" } [ "taper" "by" expr "to" name ";" ] "}" ;
record     = "record" kind { "," kind } "every" ( "think" | expr ) "keep" dur [ "max" expr ] ;   (* an observe item *)
outcome    = "continue" "while" cond [ "margin" metric "against" expr ] [ "trend" dur ] { inform }
           | "abort" ( "when" cond | "on" names ) [ "frees" claim { "," claim } ] { inform }
           | "change" ( "when" cond | "on" names ) ( "to" plan | proposal ) { inform } ;   (* an assess item *)
proposal   = "propose" "{" "deficit" metric ( ">=" | "<=" ) expr ";" { "option" name ":" ( action | plan | escalate )
             [ "cost" expr ] [ "effect" expr ] "authority" ( "own" | "parent" ) ";" } "}" ;
escalate   = "escalate" [ "to" ( "parent" | "root" | name ) ] "ask" ( "assets" expr "of" kind | "authority" claim
             | "decide" "{" names "}" ) { "," ... } ;
inform     = "inform" name "(" args ")" [ "if" cond ] ;
             (* terms: situation(x), parent(s), root(s), children(s [, kind]), members(s, N [, tier]), places(s),
                was(m(...), ago: d), score(e, s); a reading's confidence(m), age(m), tier(m), capped(m) *)
```

The binding's **support lines** say which metrics the game supports and how: `by native q` (a query of the metric's
type and signature), `by reference` (the library's formula over the binding's readings, `using need: query` naming the
query that supplies one), `by roll agg` (from the children's readings). A metric read with no support line is refused
(check 57).

How they run:

- A read takes the **first support line whose arguments match**: its kind, its fixed side, its fixed tier (a line
  fixing `seen` also serves a read at `remembered` or `believed`, and its reading says `seen`). No line matches: `none`.
- **`none`** (no data) is never 0: a formula with a `none` input is `none`, and a comparison with a metric's `none` is
  false, with no fault. A ratio over a zero denominator is `capped` at the binding's `ratio cap n;` (default 16) when
  the numerator is above 0, else `none`; beyond the cap it is capped too.
- A reading's **tier** is its weakest input's, its **age** the largest, its **confidence** the smallest (with
  `confidence weighted`: the value-weighted mean); a native query's reading has the tier it was read at, age 0,
  confidence 1.
- Each reading is computed **once per think** and shared; a loop's evaluations are bounded by the binding's `assess
  budget n;` (default 256): beyond it `none`, and the record marks the breach.
- An **evaluation** is read with `score(e, s)`: the sum of its terms, each normalised and times its weight. A term's
  curve (`by`) and the `taper` are checked and do not run in this release.
- A **record** keeps the vectors of the kinds it names within the loop's situation (each kind's vector is its support
  lines in order; a side left open: the own side and the opponent, a ratio the opponent only; a tier left open:
  `remembered`). `was(m(s), ago: d)` reads the newest entry at least d back, `trend(m(s), w)` the slope over w per
  second; a loop reads its own record, then its ancestors'.
- **Assess** takes the first `abort` whose reason holds, else the first `change`, else `continue` (its margin a ratio's
  log-ratio against the bar, its trend from the record). A proposal's options are listed own authority first, then by
  the expected effect, then by name, and the next decide chooses. An `escalate` wakes the ancestor at the next think,
  its decide answers, and the child hears `escalation_answered`.

```tacl
  observe
    record boundary every think keep toy.window_s max toy.record_n
  assess
    continue while held(H) margin force_ratio(situation(B), opponent, believed) against toy.hold_ratio
             trend toy.trend_s
    abort    on lost frees units(holders)
    change   when force_ratio(situation(B), opponent, believed) < toy.hold_ratio
             propose {
               deficit force_ratio(situation(B), opponent, believed) >= toy.hold_ratio;
               option back: fall_back(holders, from: opponent) cost worth(H) authority own;
               option ask: escalate to parent ask assets toy.hold_ratio * force(situation(B), opponent, believed) of piece
                 authority parent
             }
             inform coverage_low(B) if coverage(situation(B), toy.seen_s) < toy.coverage_min
```

## 8. Response tables

A **response table** is a declarative index from a situation kind's **bands** to **standard responses**, never a
decider: it never acts, never starts a form, never claims a unit. A form adopts a row only through `takes T`, with its
own conditions, claims and priority; Assess takes rows as a proposal's candidates (`propose from T`); a late decider
picks one (`choose P from T`). No row matching: the forms decide as without the table. The language ships no table:
rows are tactics, a binding's or a text's.

```ebnf
bands      = "bands" name "of" read ":" stdtype "{" ( "cuts" name { "|" param "|" name } ";"
                                                   | { "band" name ":" ( "below" param | "at_least" param
                                                     | "from" param "to" param ) ";" } [ "overlap" ( "first" | "narrowest" ) ";" ] )
             [ "hysteresis" param ";" ] [ "hold" param ";" ] [ "need" "at" "least" tier [ "confidence" param ] ";" ] "}"
           | "bands" name "of" read ":" "exact" ;          (* read: m(s, ...), trend(m(s, ...), d), or an enum read of s *)
responses  = "responses" name "for" kind [ string ] "{" { "key" name ":" bandset ";" } { row ";" }
             [ "otherwise" response ";" ] [ "complete" ";" ] [ "rank" "by" ( "default" | policy | param ) ";" ] "}" ;
row        = "row" name [ string ] "when" keymatch { "," keymatch } "respond" response [ "if" cond ] [ "cost" expr ]
             { "effect" m(s, ...) "becomes" expr [ "within" dur ] } "authority" ( "own" | "parent" ) ;
keymatch   = key ( "is" ( band | "any" | "unknown" ) | "in" "{" band { "," band } "}" ) ;   (* a key left out: any *)
response   = action | "goal" name "(" args ")" | plan | escalate ;
policy     = "policy" name [ string ] "{" { "consider" name ":" input "by" curveparam ";" } [ "weight" param ";" ]
             [ "inertia" param ";" ] [ "edge" param ";" ] [ "at" "most" param "at" "once" ";" ] "}" ;
input      = "fit" | "gain" | "cost" | "gain_per_cost" | "specificity" | "units" | "orders" | "authority" ;
takes      = "takes" table [ "rows" name { "," name } | "except" name { "," name } ] ;   (* a goal's or a rule's, repeatable *)
proposal  += "propose" "from" table [ "max" param ] "{" ... "}" ;
choose    += "choose" name "from" table "default" ( "first" | row ) [ "wait" dur ] ;
             (* reads: band(B, s), matched(T, s), fit(T.r, s), rank(T.r, s) (1-based, 0 when not a candidate) *)
```

Where they live: in a `binding` form they are the binding's own, and a row responding outside the subset is an error
(check 60); in a `pattern` form without parameters (a shared pattern) they are shared, and such a row is dropped for the
binding (`dropped_rows` lists them). How they run:

- **Bands.** The first reading takes its band by the plain cuts (a tie at a cut: the upper band; `capped`: the top
  band). A held band is left only past its cut by the hysteresis (a ratio's a factor: up at c × h, down below c / h; any
  other type's an amount: c + h, c - h), and a reading may jump several bands at once. `hold d` delays a change until
  the new band has held d. A reading below `need at least T [confidence c]`, or none, is `unknown` for the think; the
  held band stays underneath. Band state is per (band set, situation instance), kept by the host (`respond::States`,
  offered through `Host::table_states`).
- **Rows.** A row matches when every key it names is in a band it names and its `if` holds; the `otherwise` only where
  no row matches. Its **fit** is the least depth of its keys' readings in their bands times their least confidence; its
  **specificity** the keys it names; its **gain** the expected improvement of the deficit's metric (outside a proposal:
  its first effect's), at least 0; its **cost** a value as a share of the instance's stakes, a time as a share of the
  kind's window ahead, anything else as itself.
- **Ranking.** `rank by default`: fit in steps of 1/10, gain per cost, specificity, own authority first, declaration
  order, name. A **policy**: the product of its considerations, each its input through its curve clamped to [0, 1],
  times its weight; a zero vetoes; the row running for the instance times `inertia`. `rank by P` with P a parameter
  (per level `section.level.key`): its value counts the policies from 1 in declaration order, 0 the default.
- **Uses.** `takes T`: each instance of the form adopts its first candidate for its situation, across the form's
  instances at most the policy's `at most k at once`; an adopted action's effect joins the instance's effects
  (`GoalInst::adopted`). A rule takes only a root kind's table. `propose from T [max k]` adds T's matching rows with an
  effect on the deficit's metric (an `escalate` row always) after the written options. `choose P from T default first`:
  with no late decider attached, the first candidate by rank.
- **The row record** (analysis only): an adopted row's effect `within d` is measured d later; the forecast error goes
  into `respond::RowLog`. Nothing adjusts a row.

## 9. Production queues

A producer keeps a **queue** of entries (an item, the adding form's priority, the think it was added, its owner). Forms
**add** entries instead of claiming the producer's whole list; the merge orders them by priority, then oldest first; a
full queue drops its lowest, newest entry for a more urgent one; an entry its owner does not ask for again lapses; the
entry in production never lapses. The first `feed` entries are what the producer is told to make.

```ebnf
action  += "queue" "add" item [ count ] "at" producer [ "priority" prio ]   (* count: 0, 1 or a parameter; none: every free place *)
         | "queue" "remove" item "at" producer                           (* the entries of forms ranked after this one *)
         | "queue" "sort" "at" producer "by" item                         (* this form's own entries of item first *)
         | "queue" "clear" "at" producer ;                                (* a pause of every form ranked after this one *)
decl    += "queue" name "of" holder ":" itemtype "len" param "feed" n [ "replaces" claim ] ;
             (* reads: queue_of(P), queued(K, P) *)
```

The compiler turns each queue action into an `Effect::Queue`; keeping the queues, merging them and feeding the producers
is the host's. Checks 64 to 66 cover the declaration, the priorities and the claims.

## 10. Queries

A text defines a read from the binding's names with a `query` form:

```ebnf
query    = "query" name [ "(" name ":" kind { "," name ":" kind } ")" ] ":" type "=" ( expr | arms ) ;
primary += "{" name "in" expr ":" expr "}"                       (* a filter: S's elements for which C holds, in S's order *)
         | aggop "over" name "in" expr ":" expr [ "of" expr ]    (* a filtered aggregate *)
         | "mean" "over" name "in" expr "of" expr                (* none when empty *)
         | "first" "(" expr ")" | "now" "(" ")" ;                (* a set's first element, none when empty; the time now *)
sum     += expr ( "+" | "-" ) expr ;                             (* sets of one sort: the union in order, the difference *)
decl    += ( "basic" | "live" ) names | "size" name number ":" names ;   (* a binding's *)
```

```tacl
query rich: set(piece) = {P in pieces() : P.worth >= toy.bar_credits}

query best: set(piece) =
    rich       if count(rich) > 0
    pieces()   otherwise
```

- **A query versus a define**: a define is inlined at each read and never cached; a query is cached, counted, and may
  later be replaced by a host function of its name. A query whose body iterates no set is evaluated inline like a
  define.
- **The cache**: a query's value per think and argument tuple. One that reads only the binding's `basic` reads (and none
  of its `live` ones: state that changes within a think) is kept for the host's think (`Host::view_cache`); one that
  reads anything else only within one form's evaluation. Pure: the same value either way.
- **The fuel**: every element a filter, aggregate or quantifier inside a query visits and every query call costs one
  step, counted, never timed; past 10,000 steps a think (`QUERY_FUEL`, or `QueryState::fuel`) the query faults and the
  form that read it decides nothing that think. The forms' own aggregates spend no fuel. The fuel, the think's cache
  and the cost record need a host that keeps a `QueryState` for its think (`Host::queries`); a host that keeps none
  has neither fuel nor think cache (each evaluation still caches its own queries).
- **`kept`** (`query near_ore(S: spot): bool kept = ...`): the value is kept per argument tuple for the think, and the
  estimate of check 68 counts the body once per tuple instead of once per call. Write it on a query with parameters that
  many forms ask about the same few things. It is refused on a query that draws, does nothing on one without parameters
  (a warning), and stands on no define.
- **`none`** is a value that `=` and `!=` compare (`U.order = none`), inside a query and in a
  form's own condition too: `threat(U) != none` in a rule's `if` is true or false, never a fault (`none =
  none` holds; a missing value equals nothing else). An ordering (`<`, `<=`, `>`, `>=`) with no value still faults, and
  outside a query a metric's `none` still compares false (section 7).

**Overrides.** A later text changes a query or define of an earlier one without editing it:

```tacl
query ready(P: piece): bool = P.worth >= toy.bar_credits

-- a later text: the same test, and the piece is not exposed
override query ready(P: piece): bool = super(P) and not exposed(P)
```

- The replaced form (the base, the one written without `override`) keeps its body under the name `ready__super`, and
  `super(...)` in the override reads it (`super` alone for a define without parameters). Every other text that reads
  `ready` reads the override. The forms keep their places in the texts' order.
- Refused: an override with no base of its name, a base that is no query or define of the same kind, another parameter
  list or result type, two overrides of one name, a name `NAME__super` that is taken, and `super` in a form that
  overrides nothing.
- An override is read exactly as its body says: `super(P) and C` evaluates the base first and C only where the base
  holds, as the base's own condition extended by `and C` would. Overrides stacked over many versions are hard to follow;
  folding the texts every few versions (writing the bodies out again) is the remedy.

## 11. Abilities, states and engagements

- **Abilities and states.** A binding declares special abilities in neutral primitives: `ability name "..." {
  of kinds; activation ...; by command; target location | unit; reach max p; cooldown p; effect ...; }`, `state name {
  positive | negative; hidden | shown; lasts p | while C | until ended; suppresses classes; removal r; }`, `attribute`,
  `removal`. Texts use them with `use(S, A, at: T)` or `on: U`, `toggle`, `autocast`, the reads `can`, `ready`,
  `cooldown_left`, `charges`, `has`, `state_left`, `stacks`, `uses_within`, `arrival`, and the claims `charge(u, A)`,
  `switch(u, A)`. An ability named as a value is `Val::Ent(ABILITY_KIND, i)`. Checks 42 to 44.
- **Engagements**: `give by e [if C]` orders the units handed out (the unit is `U`: of the wanted kind where
  every want names the same kind of the binding, else a `unit`; C leaves a unit out); `standoff(g, x)`; the reads
  `output`, `rate`, `per_use`, `pending`, `left`, `engage_time`, `target`; `effector` and `engagement` declarations;
  the library's `focus_value` and `exposure`. Checks 48 and 49.
- **Concentration in time**: the core read `arriving_value`, the binding queries `frontage`, `engage_cap`,
  `funnel_rate`, `defender_multiplier`, `ratio_bar`, the library's `required_force` and `breaks`. Check 50.

The declarations are written in a binding, each line ending with `;`:

```ebnf
ability    = "ability" name [ string ] "{" { abline ";" } "}" ;
abline     = "of" fill { "|" fill }
           | "activation" ( "passive" | "toggled" | "activated" | "auto" [ "when" cond ] [ "switchable" ] )
           | "by" name
           | "target" ( "self" | "unit" [ "of" side ] | "location"
                      | "area" "(" expr ")" [ "of" side ] [ "around" "self" ] )
           | "reach" [ "min" expr ] "max" expr | "cost" name ":" expr
           | "charges" expr [ "recharge" ( expr | "by" name ) ]
           | "cooldown" expr [ "shared" ( "per" name | "with" name { "," name } ) ]
           | "setup" expr | "sustain" expr | "interrupt" "by" breaker { "," breaker } | "requires" cond
           | "effect" effect { ";" effect } | "breaks" name { "," name }
           | "shows" ( "always" | "in" "sight" | "never" ) ;
side       = "own" | "ally" | "opponent" | "any" ;
breaker    = name | "state" name ;

effect     = "change" name "(" who ")" "by" expr [ "every" expr ] | "set" name "(" who ")" "to" expr
           | "impose" name "on" who [ "for" dur ] [ "stacks" expr ] | "end" [ "removal" ] name "on" who
           | "make" kind "at" expr [ "to" expr ] | "take" "control" "of" who | "add" "charge" name "on" who ;
who        = "self" | "target" | "each" "in" "area" ;

state      = "state" name [ string ] "{" { stline ";" } "}" ;
stline     = "positive" | "negative" | "shown" | "hidden"
           | "lasts" ( dur | "while" cond | "aura" | "until" "ended" )
           | "ends" "on" name { "," name }
           | "stacking" ( "none" | "refresh" | "add" "max" expr | "separate" "max" expr )
           | "removal" name | "suppresses" name { "," name }
           | "modifies" name ( "*" | "+" | "=" ) sum [ "cap" expr ]
           | "effect" effect ;

engagement = "engagement" name [ string ] "{" { enline ";" } "}" ;   (* needs an effector of its name *)
enline     = "of" fill { "|" fill } | "first" expr | "prefer" expr
           | "keep" ( "none" | "until" "invalid" | "until" "first" "improves" )
           | "skip" cond | "lock" expr
           | "pursue" ( "none" | "to" "reach" ) | "between" ( "hold" | "open" ) ;
```

- **An ability** starts as its `activation` says: `passive` is always on, `toggled` is switched on and off, `activated` is
  used on command, `auto` fires itself when its condition holds (`switchable`: its owner may turn it off). Its `target`
  may be an area, centred on the actor with `around self`; a side is `own`, `ally` (an ally of the actor), `opponent` or
  `any`. `recharge` says how charges come back (after a time, or `by` another ability), `shared` shares the cooldown,
  `setup` is the preparation time before it takes effect, `sustain` how long it must be kept up, `interrupt by` what
  breaks it while it is going, `requires` the condition it needs before it can start, and `shows` who can see it
  (`in sight`: only those who can see the unit).
- **Effects.** `impose` puts a state on a unit, for a duration or with stacks; `make` creates a thing at a place;
  `take control of` changes who commands a unit.
- **A state** with `lasts aura` lasts as long as its source stays near. `stacking` says how repeated impositions combine:
  `none`, `refresh` (a new one restarts the timer), `add`, or `separate` (each runs on its own, up to `max`). `modifies`
  changes an attribute while the state lasts, with an optional `cap`.
- **An engagement** orders targets; `T` is the target in its expressions. `prefer` is the preference between targets (a
  tuple ending in `id(T)`), `skip` a condition that ignores one, `lock` a time parameter for which it keeps its target,
  `keep until invalid` keeps a target while it stays valid, `keep until first improves` until the first choice gets
  better. `pursue` says whether it chases its target (`to reach`) or not (`none`), `between` what it does between shots
  (`hold` or `open`).

Every word in this section is checked. The declarations themselves do nothing at run time in this crate: what an ability
or a state does is the game's, and `use`, `toggle`, `autocast` and the reads are the host's. What runs of the forms that
use them is in [INTERPRETER.md](INTERPRETER.md#executing).

## 12. The checks

Errors refuse the texts, warnings do not. A finding prints as `file:line: error [class] (check N): message`; the class
is `syntax`, `name`, `type` or `check`.

- **Syntax** (no number). A tab; a heading other than the one form; a clause written twice where it is not
   repeatable, a required clause missing, or a clause the form does not have (`within` outside a reaction, `score` on a
   rule); prose (`each N in known neighbours` gives "expected the end of the clause").
- **Names.** Every name is bound locally, declared by the binding, or core vocabulary.
- **Check 2, flip-flops** (warnings): a `when` reading `seen` in a form with no hold; a `pick` without `inertia` or
   `switch margin`.
- **Check 3, tiers.** An argument of kind `tier` is `seen`, `remembered` or `believed`; leaving it out where no default
   tier covers the read is an argument-count error.
- **Check 7, the command API.** `do` holds only commands, core actions, marks, raises and group actions. A query in
   `do`, or an action in a condition, is an error.
- **Checks 9, 10, 11, 15, the loop set.** One root strategy across the loaded texts (10, an error); a loop the root's
   tree never spawns (11, a warning) and a `serves` naming no goal of the root (an error); a spawned loop whose cycle is
   longer than its caller's at any level of any data set (15, an error); a loop no loop spawns, not the root, with an
   empty `assess` (9, a warning); a form in two loops' `runs`, or `rest` twice; `wakes on` an undeclared event.
- **Check 12, parameters, literals and units.** Every key exists in each parameter set the checker is given (a host may
   pass several, such as its data and its tests' own); a `section.level.key` exists for every declared level. No
   literal but 0 and 1 outside a binding. `+ - min max` and comparisons need one dimension; `* /` combine them. An
   `enabled by` names a parameter (`section.key`), never a condition or a literal.
- **Check 17, acting reactions.** A reaction whose `do` acts must be at the host's acting priority or above; below it
   may only `mark` or `raise`.
- **Checks 18, 21, 22, 24, 29, 30.** A draw read by a condition, score or hold without `once per`; a refusal of an
   undeclared action; a claim's `max` that is not a parameter; a mark or read of an undeclared fact, or with the wrong
   argument count; a `choose` whose default is none of its options or rows; a policy's curve that leaves 0 to 1.
- **Checks 42 to 44, abilities and states.** Holders, `by`, the reach, cooldown and charge parameters by dimension; a
    `use` of an undeclared ability or with the wrong target sort; a `use` with no `ready(...)` and no `else` (a
    warning); an undeclared state, or a hidden state read with a tier.
- **Check 47, declarations.** No form reads a trace, and a trace never takes a query's, fact's or define's name. A
    `fix` sets one labelled argument of a declared command with a value in its domain, never the actor or a place; a
    second `fix` of one argument is a warning. A want of a kind its role's `fill` excludes is dead (a warning). Cycles
    among defines are an error; a `where` shadowing a define is a warning. An event with no signature is a warning, and
    the host's event kinds must equal the binding's.
- **Checks 48 to 50.** An engagement's effector and holders, `prefer` ending with `id(T)`, `lock` a time parameter; a
    want bounded by `left(E)` with no end (a warning); an engagement of a place read through `defender_multiplier`,
    `required_force` or `ratio_bar` with no gate on `arriving_value` or `breaks` (50, a warning).
- **Check 51, the subset.** A core action, read, term or clause outside the binding's subset, or a movement pattern
    with no `movement` line, is an error; the message names what the binding supports.
- **Check 52, ladders** (warnings): a rung reading no time, a rung on a single indication, a dead rung, no `relax`, a
    form dwelling on `command(...)` at an equal or higher priority, a loop slower than the gap between two thresholds; a
    `cap` naming no rung is an error.
- **Check 53, pattern preconditions** (warnings): `chase` without `leash`, `pincer` without `window` or with one group
    for both arms, `hit_and_run` without `window`, `bait` into a place not read through own threat, `spread` in a
    binding with no area ability, `offset` or `standoff` by text in a loop slower than the shortest cooldown, `screen`
    of a group by itself.
- **Checks 54 to 59, situations and metrics.** 54: a ratio added, a share compared with a ratio, a `sum over` ratios,
    shares or times, an illegal roll-up. 55: a metric over the opponent's members without a tier. 56: nesting (cycles,
    depth, `found by`'s type, windows). 57: a metric read with no support line, a native query of another signature or
    type, a reference whose readings the subset lacks. 58: evaluations (literal weights, mixed ranges, the taper). 59:
    proposals (a deficit, at most `proposal max` options, `escalate` to an ancestor, declared reports).
- **Checks 60 to 63, response tables.** 60: a row of a binding's own table responding outside the subset. 61: band
    sets (cuts, hysteresis, types, rising order, ranges, `need`). 62: rows (bands, keys, effects, `escalate`, literals,
    redundant rows, a `complete` table's uncovered cells). 63: uses and policies (a table not of the form's situation
    kind, `takes T rows r` naming no row, a policy input outside the fixed set, literal curves and weights, a throttle).
- **Checks 64 to 66, queues.** A queue action or read without a `queue` declaration, a producer of the wrong type, an
    item that is no kind, a count that is no plain number (64); `priority p` more urgent than the form's (65); a form
    with queue actions that claims the claim the queue `replaces` (66).
- **Checks 67 and 68, queries.** 67 (an error): the body against its type, a cycle through queries and defines, a name
    a binding query, fact, define or form already has. 68: the estimated cost at the binding's set sizes above the
    think's budget (a warning; ten times the budget, an error), and a large iteration nested inside another (a warning).
    The estimate charges what the runtime computes: a query without parameters once; a query with parameters whose body
    iterates a set once per distinct argument tuple (as it is cached), its further calls a step each; a query that
    iterates nothing at every call (it runs inline). Tuples are told apart by the arguments as written, an iteration's
    variable standing for an element of its set and a called query's parameters for its arguments. The budget of the
    warning is 4,000 steps unless the parameters state the program's own (`[taclang] query_budget = 12000`, a positive
    number of steps). The error stays at 40,000 steps, and nothing changes at run time.
- **Check 69, a fallback behind a `where` with no value** (an error). An instance whose `where` has no value is left
    out before its `do` runs. So a `do` item written for the case an earlier item does not cover (an `otherwise`
    item, or in `do first` any item after one that reads the definition) never runs where the definition has no
    value, unless it reads the definition itself; a guard on the earlier item does not help. Refused for a rule's or
    a goal's definition that can have no value by its form: `argmin`, `argmax`, `min`, `max` or `mean` over a set,
    `first` of a set, `none`, arms without an `otherwise` arm (or whose `otherwise` arm is one of these), a define
    whose body is one of these. A definition the `when` reads is left out (the `when` decides the instance there). A
    binding's query that gives no value is not seen. The remedy: read the value where it is used (in the action or
    its guard), or give the definition a value in every case.

- **Check 70, a spend policy per resource** (errors). Where the binding declares resources and the texts have a root
    strategy, the root declares `spend R above e | when T [for d] [unless C]` for every resource ("the binding's
    renewable resource `credits` has no spend policy: the root `top` declares `spend credits above <threshold> for
    <duration> [unless <reserve>]` ..."). Also refused: a `spend` naming no resource of the binding, one written twice,
    a threshold in another unit than the resource's stock, a `when` or `unless` that is no condition, a duration that
    is no time, `spend` outside the root strategy (a syntax error), a form that marks `unspent`, a stock that is no
    query of one player giving a quantity, a worth that is no plain number, and a binding or text declaring `unspent`,
    the enum `resource` or `resource_worth` itself.
- **Check 71, the answer** (an error). For every resource with a policy, some rule, goal or reaction reads
    `unspent(R)` (directly or through a define or text query it reads; a read whose argument is not a resource named
    as a value answers every resource), a reaction answers `on unspent(R)`, or a loop's assess reads it (or aborts or
    changes `on unspent`). A constraint reading it answers nothing. `Program::answers` lists the forms per resource.

- **Checks 72 to 74, classes.** Only in a binding with `taxonomy` (section 18). 72 (an error): a unit class that occurs
    and that no form owns and no line lets follow another. 73 (a warning): a form that owns classes and binds units of
    another class without wanting them. 74 (an error): as 72, for infrastructure classes.
- **Tasks** (no number). `start` of a tactic that is not spawned `for started`, or in a form that does not run in the
    loop that spawns it; a task clause on a tactic that holds no group; `give by`, `min`, `max`, `pick` and the like
    without `wants`; `wants` without `priority`; clauses that contradict each other (`yields never` with `lends`, a name
    in both `yields to` and `yields never to`); a key of the wrong type; a task read that names no task; a number of
    `lends` that is no parameter. Warnings: a started tactic nobody starts, one that never ends, two that yield to each
    other.
- **Notes** (no number). In a binding with `default fact by mark` (section 15): a fact that is read and never marked, or
    marked with different numbers of arguments, is an error; one that is marked and never read, or that lasts no longer
    than the time between two reads, is a warning.

Checks 1, 4 to 6, 8, 13, 14, 16, 19, 20, 23, 25 to 28, 31 to 41, 45 and 46 are not checked by this crate: most need a
solver over overlapping conditions, the loop graph or memory declarations, and claims (checks 1 and 16) are the host's
to settle at run time. [INTERPRETER.md](INTERPRETER.md#checking) lists the coverage in full.

## 13. Examples

A small complete program, a binding with a reaction, a goal, a rule and its host, is the greenhouse of
[GETTING_STARTED.md](GETTING_STARTED.md#8-declare-the-binding); its loops are in [LOOP.md](LOOP.md#3-a-worked-example).
A real one is the starter AI in `examples/bar/host/v0`.

The following are illustrations over a binding you would declare; every name that is not a Taclang word is the
binding's.

**A constraint with `fix`.** It changes one argument and never adds, drops or retargets an action:

```tacl
constraint surface_lanes "surface paths start with the data's lanes"
  scope    any
  fix      path(filter: F, lanes: L) where surface(F) to lanes: toy.surface_lanes
  priority P0
```

**A refusal reading the action's arguments.** The pattern binds `K` and `X` by `build`'s signature:

```tacl
constraint away_from_danger "no producer where a remembered threat stands"
  scope    any
  refuse   build(kind: K, at: X) where K in {workshop, yard}
                                      and threat_at(X, remembered) >= toy.build_threat
  priority P1
```

**A role and its goal.** The role says who may hold it and how many; the goal's want must name a kind the role takes:

```tacl
role lookout "a fast unit watching a far approach"
  fill     scout_unit
  max      toy.lookouts_max
  yields   margin 0

goal lookouts
  scope    any
  each     P in lookout_places(self)
  score    place_rank(P)
  pick     toy.lookouts_max
  inertia  0
  wants    lookout: 1 scout_unit
  claims   units(lookout), command(P)
  priority P4
```

**A loop with a parameter**, one instance per boundary, spawned by `spawn tactic hold_or_leave for boundaries(self)`.
It shows every loop block; the blocks' own items (`observe` readings, `attend`, `plan`, the `act` actions) are checked
but do not run in this release ([LOOP.md](LOOP.md#2-how-taclang-maps-it)):

```tacl
tactic hold_or_leave(F: boundary) "hold a boundary while it can be held"
  scope    any
  cycle    toy.level.think_s
  observe
    ratio = toy.hold_ratio_strong if dug_in(F);
            toy.hold_ratio otherwise
  orient
    attend weak: self weak at F value own_value(F) when foe_value(F, remembered) > own_value(F) * ratio
  decide
    plan withdraw(line_of(F), to: fallback(F)) gain own_value(F) claims command(F)
  act
    withdraw(line_of(F), to: fallback(F))
  assess
    continue while foe_value(F, remembered) > own_value(F) * ratio
```

**A score built from defines.** A define is typed and pure, computed at most once per evaluation, and every text sees
it:

```tacl
define spot_size(W: region): 1 = 1 + quiet_neighbours(W)
define spot_commit(W: region): value = min(surplus(self), spot_size(W) * toy.size_value + worth_behind(W) * toy.depth_value)

goal commit_to_weak_spot "concentrate on a weak spot by its commitment"
  scope    any
  each     W in weak_spots(self)
  when     spot_commit(W) > 0
  score    spot_commit(W)
  pick     1
  inertia  toy.switch_margin
  wants    main_group: until group_value(main_group) >= spot_commit(W) of fighter
  do       engage(main_group, into: W)
  claims   units(main_group), command(W)
  priority P2
```

## 14. Common mistakes

- **A literal** (`3`, `0.5`, `30 s`) instead of a parameter. Only 0 and 1 are literals. Classes a rule tells apart
  (back, advance, sidestep) are no numbers: declare an enum in the text's own binding block (`binding toy { enum
  step_class { step_none, step_back, step_in }; }`) and let a query return its values.
- **`seen` where a threat should outlive the fog**: use `remembered`.
- **A low-priority reaction that acts** where the host lets only the higher priorities act: raise its priority, or let
  it `mark` a fact and have a goal act on it.
- **A want whose role excludes the kind**: the want is dead (check 47).
- **A guard around an empty `where`**: an `argmin` over an empty set already drops the instance, and with it every
  item of its `do`, a fallback (`otherwise`, a later item of `do first`) included: check 69 refuses such a fallback.
  Read the value in the action that needs it (`attack(unit: U, target: argmin over E in S of d(E)) if count(S) > 0;
  ... otherwise`).
- **A want's quantity read from a query** without parentheses: write `wants guard: (guards_needed(self)) piece`, or a
  condition, `until C of piece`.
- **Setting words in the language.** The language is neutral: opponent (not enemy), boundary (front), effector (armed
  unit), `withdraw`, `engage`, `hold`. A game's setting lives only in its binding's names. Build a special ability or
  state from neutral primitives (`set position(self) to target`, a state that `suppresses mobility`); words such as
  `teleport` or `heal` may name a binding's ability, never become keywords.

## 15. Short forms

These save writing and change nothing else: the parser writes the long form out before anything is checked, so the short
and the long text decide the same, and an error in one is an error in the other. The examples use the greenhouse of
[GETTING_STARTED.md](GETTING_STARTED.md#8-declare-the-binding).

**Defaults of a binding.** Most forms repeat the same clauses. A binding may say once what a clause is where a form
leaves it out:

```tacl
binding greenhouse {
  default scope any;
  default cycle greenhouse.think_s;
  default wants none;
  default orient {}; default decide {}; default act {}; default assess {};
  default weights {};
  default in heading;
  default fact by mark;
}
```

A clause the form writes itself always wins. Only these ten defaults exist, each at most once. Without them the form
must write the clause ("a rule form needs `scope`").

**A loop as a heading.** With `default in heading`, a rule or goal that stands below a loop in the same file belongs to
that loop, as if it said `in LOOP`. Exceptions: it has its own `in`, some loop's `runs` names it, or some loop runs
`rest`. In the loop, `rules P3` gives the rules and goals below it their priority where they write none, and `continue
while C` may stand alone for an `assess` block with that one line:

```tacl
tactic airing "open the vents over warm beds until frost is forecast"
  serves   grow
  rules    P3
  continue while not frost_tonight(self)

rule vent_when_warm "by day, open the vents over the beds in full sun"
  scope    day
  do       vent(bed: B) for B in beds() if warm(B)
```

**Local names: `with`.** The last clause of a form may define names for this form alone, with or without parameters:

```tacl
rule vent_the_driest "by day, open the vents over the beds in full sun that lack much water"
  scope    day
  do       vent(bed: B) for B in beds() if at_risk(B)
  priority P3
  with     at_risk(B: bed) = warm(B) and thirst(B) >= limit
           limit: litres = greenhouse.thirst_litres
```

- It is written `NAME[(p: kind, ...)][: type] [tier X] [kept] = value`; without a type the value is a condition
  (`bool`). One name may read another.
- A name sees the parameters of its form. Names bound by `each`, `for` or `where` are passed as arguments.
- It becomes the query `FORM.NAME`, under which messages and the trace show it.
- `with` stands on loops, rules, goals, constraints, reactions, defines and queries. An error is a name that is also a
  query or a parameter of the form, one that is never read, one read from another form (`vent_the_driest.limit`), and a
  `with` on a query or define that is overridden.

**Facts by their mark.** With `default fact by mark` a fact needs no declaration: the first `mark parched(B) for ...`
declares it with one argument. The checker then finds facts that are read and never marked, and notes nobody reads
(section 12).

**`else` in a value.** `A else B` is `A` where it has a value, else `B`. It chains, and saves the arms `A if A != none;
B otherwise`:

```tacl
query driest: bed = (argmax over B in beds() of thirst(B)) else first(beds())
```

A value uses either `else` or arms, never both. (`else` between the actions of a `do` is something else: what to do
where the host refuses. It is checked and does not run in this release.)

**Several refusals at once.** `refuse water, vent(bed: B) where ...` refuses each of these commands under the same
condition.

**Rows: one form per number.** `rows A .. B` before a form writes it once for every number from A to B, with the number
in place of `#`, in names and in parameters:

```tacl
rows 1 .. 3 query dry#(B: bed): bool = thirst(B) >= greenhouse.dry#_litres

query dryness(B: bed): 1 =
    rows 1 .. 3: greenhouse.dry#_level if dry#(B)
    0 otherwise
```

The first line makes the queries `dry1`, `dry2` and `dry3`; in `dryness` the same words write three arms. A and B are
whole numbers, the smaller first, at most 100 rows, and the text must contain a `#`.

## 16. Twins

A game often has one unit that does the same jobs as the others, but weighs them differently: a leader who also builds,
a last worker that must not die. Copying ten goals for it means changing each twice for ever. A **twin** declares once
how a copy is made, and a rule or goal asks for its copy with one clause:

```tacl
twin lead(Who, Where, Work) "the leader's share of a worker job"
  split    is_leader
  in       leader_loop
  title    "(lead) {title}"
  when     lead_takes(Who, Where, Work)
  later    "(lead) the leader declines {job}"
  do       note(unit: Who, as: lead_why(Who, Where, Work), at: Where)

goal gather "a worker gathers at a pile"
  scope    any
  twin     lead(W, pos(X), 30 s)
  each     W in {RX in workers : not is_leader(RX)} : ready(W)
           for X in piles : near(W, X)
  when     piles_open and not storm
  score    -dist(pos(W), pos(X))
  wants    none
  do       gather(unit: W, target: X); mark busy(W) for 10 s
  claims   command(W)
  priority P1
```

From this the parser writes three goals:

1. `gather` as it stands, for everyone who is not the leader.
2. `lead_gather`, the copy: `split` names the test that tells the two apart, and every `not is_leader(x)` in the goal
   reads `is_leader(x)` in the copy. It runs `in leader_loop`, has the title `(lead) a worker gathers at a pile`
   (`{title}` is the original's title), and its `when` gets the twin's condition added: `(piles_open and not storm) and
   lead_takes(W, pos(X), 30 s)`.
3. `lead_gather_later`, for the leader where that condition fails. It has the same candidates, no claims, and the `do`
   of the twin in place of its own, here a note why the leader did not take the job. `later` is its title, with `{job}`
   for the name of the goal.

The rules:

- `split` and `in` are required. `when` and `do` come together or not at all.
- `twin lead` without arguments writes only the copy (2), without the added condition.
- A form has at most one `twin` clause. The copies stand right behind it and are checked and recorded like written ones;
  their names are `TWIN_FORM` and `TWIN_FORM_later`.
- `base_only(C)` in a condition holds for the original alone, `twin_only(C)` for the copies alone. Each must be one of
  the parts of an `and`.

## 17. Tasks: grammar

What tasks are for, with examples and the meaning of each clause: [TASKS.md](TASKS.md).

```ebnf
spawn     += "spawn" "tactic" name "for" "started" ;          (* the tactic has one parameter, the key *)
action    += ( "start" | "restart" ) tactic "(" expr ")" ;    (* in a rule or goal that runs in the spawning loop *)

taskclause = "grouped"                                        (* a tactic spawned `for q(self)` holds units too *)
           | "priority" prio
           | "wants" want { "|" want }                        (* want: section 4, with [ "as" ":" tag ] at its end *)
           | "give" "by" expr [ "if" cond ] | "score" expr
           | "min" ( expr | "wants" | "until" cond ) | "max" expr | "pick" expr | "pace" expr
           | "inertia" expr | "switch" "margin" expr | "takes" "free" | "trims"
           | "leaves" "when" cond                             (* U: the member *)
           | "together" expr [ "at" expr ] [ "share" expr ] [ "until" cond ]
           | "yields" "never"
           | "yields" [ "only" ] "to" taker { "," taker } [ "when" cond ] { "," taker { "," taker } [ "when" cond ] }
           | "yields" "never" "to" name { "," name }
           | "lends" expr [ "share" ]                         (* parameters and literals only *)
           | "soft" [ "except" name { "," name } ] [ "until" cond ]
           | "hands" "to" tactic "(" expr ")" [ "on" outcome { "," outcome } ]
           | "ends" "stop" [ "if" cond ]
           | "for" dur | "at" "least" dur | "cooldown" dur [ "from" "start" ]
           | "squad" mission { "," mission } ;
taker      = name [ "(" name ")" ] ;                          (* a loop, rule or goal; T(X) binds the taker's key for `when` *)
outcome    = "done" | "failed" | "timeout" ;                  (* ended_as also reads "freed" and "parent" *)
loopclause = "rescues" ;                                      (* on any loop *)

primary   += "live" "(" T "," K ")" | "live_keys" "(" T ")" | "ended_as" "(" T "," K "," ( outcome | "freed" | "parent" ) ")"
           | "ended_s" "(" T "," K ")" | "started_s" "(" [ T "," K ] ")" | "last_started_s" "(" T "," K ")"
           | "task_of" "(" T [ "," K ] ")" | "instance_of" "(" J "," T ")" | "key_of" "(" J "," T ")"
           | "task_left_s" "(" U "," T ")" ;
```

A tactic holds a group where it is spawned `for started` or has `grouped`; on any other a task clause is an error. A
tactic may also write `scope`, `cycle`, `serves`, `runs`, `wakes` and its blocks like every loop, but no `while`,
`until` or `switch`: it lives by its `assess`. In a binding with `subset` lines, the words for the clauses are
`grouped`, `rescues`, `lends`, `pace`, `leaves`, `hands`, `soft`, `soft_except`, `soft_until`, `takes_free`, `trims`,
`min_until`, `yields_when`, `yields_never_to`, `squad` and `ends`, for the actions `start` and `restart`, and for the
reads their names.

## 18. Unit and infrastructure classes

A binding may sort its kinds into classes, and the checker then asks that every class is somebody's business. What the
classes mean and how a kind is sorted: [UNITS.md](UNITS.md) for what moves, [INFRASTRUCTURE.md](INFRASTRUCTURE.md) for
what stands still.

```ebnf
decl      += "taxonomy" "domains" name { "," name } ";"                     (* turns the classes on *)
           | "classify" kind { "," kind } ":" ( "unit" | "infrastructure" ) domain [ visibility ] class { "," class }
             [ "with" attribute { "," attribute } ] ";"                    (* the first class is the primary one *)
           | "class" class "follows" ( class | "none" ) ";"                (* its units are run by another's forms, or by none *)
           | "infra_class" class "follows" ( class | "none" ) ";" ;
owns       = "owns" ( "class" | "infra_class" ) class { "," class } ;       (* a rule's, goal's or reaction's; repeatable *)
fill      += ( "class" | "infra_class" ) class [ "with" attribute ] ;       (* in a `role` *)
visibility = "visible" | "stealthy" | "disguised" ;
```

- Unit classes: `line`, `scout`, `fire_support`, `strike`, `support`, `controller`, `worker`, `key_piece`, `transport`,
  `covert`.
- Infrastructure classes: `production`, `economy`, `capacity`, `construction`, `technology`, `service`, `defence`,
  `barrier`, `sensor`, `protection`, `strategic`, `transit`, `headquarters`, `decoy`.

`owns` says whose logic a form is. It orders nothing by itself. Checks 72 and 74 refuse texts with a root strategy in
which a class that occurs is neither owned nor follows another; check 73 warns where a form reaches past its classes. A
binding without `taxonomy` knows none of this.

## 19. Order at equal priority

Where two forms of the same priority (and score) want the same thing, the order of the **loop tree** decides, never the
name of a file or the order in which files are read:

1. loops from the root down, each loop's `spawn` lines in the order they are written, a child and all below it before
   the next child;
2. within a loop its forms as its `runs` line names them, `rest` at its place, then the forms placed `in` the loop, in
   the order of the text;
3. reactions stand with the loop they are placed `in`, else with the root.

So the way to put one form before another of the same priority is to name it first in `runs`. The crate gives a host
this order (`tree::arbiter_order`); the check of the example's host prints it.
