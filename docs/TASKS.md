# Owners and tasks

A rule or goal decides afresh at every think. That is right for "an idle builder builds the nearest extractor", and
wrong for "these four units clear that place": the same four units must stay together, nobody else may send them away
half way, and somebody has to say when the job is over. Two things of Taclang answer this:

- an **owner**: a unit belongs to whoever claimed it, and only a more important form may take it;
- a **task**: a group of units that works on one thing, with a start, members, rules for joining and leaving, and an
  end.

This document explains both. The examples are written for the Beyond All Reason host in `examples/bar/host/` and fit
beside its starter AI (`host/v0`), whose names they use: `own(combat)` are our fighters, `rally_point` is a place,
`bar.raid_n` and the like are parameters you add to `params.toml`.

**What the language does and what the host does.** The language reads the words, checks them and computes their values:
which key a `start` names, whether a member meets `leaves when`, which units a task wants. The crate stores no unit, no
owner and no task. **Keeping them is the host's**: who owns which unit, who joins, who leaves, what a refusal means. The
host of the example does all that is described here. A host of your own decides how much of it to offer, and says so in
its binding ([section 8](#8-what-a-host-provides)). Each section below marks the host's part.

## 1. Owners

Two rules may want the same unit in the same think. `claims command(U)` settles that for one think: the higher priority
wins. It does not help over time; ten seconds later another rule may take the unit away. For that a form claims the unit
itself:

```tacl
enum army_crew { crew_guard, crew_hunt }

rule guard_the_base "fighters go to the intruder nearest to our start"
  where    E = argmin over X in intruders of dist(enemy_pos(X, remembered), my_start(self))
  when     count(intruders) > 0
  do       fight_to(unit: U, to: enemy_pos(E, remembered)) for U in own(combat) if owned_by(U, crew_guard)
  claims   unit({U in own(combat) : free_for(U, crew_guard)}, as: crew_guard)
  priority P1
```

`claims unit(UNITS, as: TAG)` claims one unit or a set. The tag is a value of an enum the texts declare; all forms that
claim under one tag are one owner, so a second rule with `as: crew_guard` commands the same units.

In the language, this clause is nothing but a call of the binding's command `claim_unit` before the form's `do`,
whenever the `do` runs. A binding without that command refuses the clause.

*The host's part (the example's owner table).* Every unit has at most one owner:

- a claim takes a unit from an owner of a **lower** priority, never from a higher one, and from one of the same priority
  only where the host's switch margin allows it;
- while the claim holds, no form of the same or a lower priority gives the unit an order, unless it claims under the
  same tag;
- a claim lasts until the next think unless it is made again. `hold: D` keeps it for the time `D` after it was last
  made, `life: 1` for the unit's life;
- every change of owner is written into the trace, with the reason.

Reads: `owner_of(U)` (the tag, none: free), `free(U)`, `free_for(U, TAG)` (a claim under the tag could take it now),
`owned_by(U, TAG)`, `owned_s(U)` (for how long).

## 2. A first task

A task is an instance of a **tactic** with one parameter, its **key**: the thing it works on. A raid on a spot the enemy
holds:

```tacl
query raid_spots: set(point) =
    {S in metal_spots() : count(enemies_near(S, bar.raid_elmos, remembered)) > 0 and not live(raid, S)}

tactic raid(S: point) "a few fighters clear one spot the enemy holds"
  priority P2
  wants    main_group: bar.raid_n own_unit
  give by  dist(pos(U), S) if U in own(combat) and U.done
  min      wants
  leaves   when hp_share(U) < bar.raid_hp_share
  together bar.raid_near_elmos at rally_point
  for      bar.raid_s
  cooldown bar.raid_rest_s
  assess
    continue while count(enemies_near(S, bar.raid_elmos, remembered)) > 0
    abort    on emptied

rule raid_start "the nearest spot the enemy holds starts a raid, a few at a time"
  in       army
  where    S = argmin over X in raid_spots of dist(X, my_start(self))
  when     count(live_keys(raid)) < bar.raids_max
  do       start raid(S)
  priority P3

rule raid_go "the raiders attack-move to their spot"
  in       raid
  do       fight_to(unit: U, to: S) for U in task_units(my_task())
  priority P2
```

One line is missing: the loop `army` says that it spawns this tactic when something starts it.

```tacl
  spawn    tactic raid for started
```

Read it as a sentence each:

- `raid_start` runs in `army`. While fewer than `bar.raids_max` raids run, it **starts** one on the nearest such spot.
- The new raid **wants** `bar.raid_n` fighters, all or none (`min wants`), the ones nearest to the spot first (`give
  by`).
- They gather at the rally point (`together ... at`) and are then sent to the spot by `raid_go`, a rule that runs `in
  raid`, once for every running raid, with that raid's `S`.
- A badly hurt fighter **leaves** and is free again.
- The raid **ends** when no enemy is left there, when its last member is gone, or after `bar.raid_s`. Its members are
  then free, and the same spot is left alone for `bar.raid_rest_s`.

(The starter AI's binding fills in what the tactic does not write: `scope`, `cycle` and the empty loop blocks. See
[REFERENCE.md](REFERENCE.md#15-short-forms), section 15.)

## 3. Start and end

**Which loops are tasks.** Two spawn lines make them:

| Written in the parent loop | An instance begins | It ends by itself when |
| --- | --- | --- |
| `spawn tactic T for started` | when a form does `start T(K)` | its `for` runs out |
| `spawn tactic T for q(self)`, and `T` has the clause `grouped` | when `K` enters the set `q(self)` | `K` leaves the set |

Both also end by their own `assess` and with their parent loop. Without `grouped`, a loop per element of a set is an
ordinary loop: it runs its forms per element and holds no units.

**`start T(K)`** is an action of a rule or a goal, never of a reaction. The form must run in the loop whose spawn line
names the tactic; `check` says so otherwise. Starting a key that runs already does nothing. So a **standing task** is
easily written, with a key that stays the same:

```tacl
rule reserve_stands "the reserve stands at the rally point for the whole match"
  in       army
  do       start reserve(rally_point)
  priority P3
```

`restart T(K)` ends the running instance and gives its members to the new one.

**The hold lines** of a started tactic:

- `for D`: it ends with the outcome `timeout` when it is `D` old.
- `at least D`: before that age its `continue while` is not read; an `abort on` still is.
- `cooldown D`: after an instance ended, a `start` with the same key is refused for `D`. `cooldown D from start` counts
  from the start of the last instance.

**The outcomes.** Every end has one, and other forms can read it (section 7):

| Outcome | The end |
| --- | --- |
| `done` | its `continue while` failed, or its key left the set |
| `failed` | an `abort` |
| `freed` | an `abort ... frees ...` |
| `timeout` | its `for` ran out |
| `parent` | its parent loop ended |

A tactic nobody starts, and a started one with no `for`, `continue while` or `abort`, get a warning.

**`ends stop [if C]`**: the members a task lets go at its end get one stop order (those for which `C` holds; `U` is the
member), so that they do not march on to a place nobody wants any more.

## 4. Members

**Joining.** The usual way is `wants`, worked out anew each think in this order:

- `wants ROLE: N KIND` asks for `N` units. `N` is a number, a parameter or an expression in parentheses. `wants ROLE:
  until C of KIND` takes units until the condition holds; `C` reads the units taken so far under the role's name: `until
  power(main_group) >= bar.need of own_unit`. `as: TAG` behind the kind gives the members a tag.
- `give by E [if C]`: the order, the lowest `E` first. `U` is the candidate; where `C` fails, it is no candidate.
- `min N` or `min wants`: a task with no member yet gets at least so many or none at all. `min until C`: it gets its
  first units only if `C` holds with them.
- `max N`: never more. `pace N`: at most `N` new members a think. `pick N`: at most `N` tasks of this tactic get their
  first members in one think.
- `takes free`: only units nobody owns. Without it a task also takes units from owners of a lower priority.
- `trims`: a task with an `until` want lets members go that it no longer needs. Without it a running task never shrinks
  by itself.
- `score E`, `inertia D`, `switch margin M`: which of two tasks of the same priority is served first, as with goals.

A tactic with `wants` needs a `priority`. It is the priority at which its members are held.

*The host's part.* The example knows four more ways in: the parent loop **grants** a unit (`claims unit(U, as: TAG, to:
K)`), a form of the task claims it for life (`claims unit(U, life: 1)`), a factory **builds** it for the task
(`build(..., to: J)`), or an ending task **hands** it over (section 6).

**Leaving.** A member leaves

- by `leaves when C`, where `U` is the member and the tactic's parameter is its key;
- when a form of the task lets it go (the example's command `task_release(unit: U)`);
- when it dies, or when somebody else takes it, which the next section controls;
- when the task ends.

With the last member gone the example raises the event `emptied` in the task, and with each death `member_lost(U)`;
`abort on emptied` is the usual end.

**Orders.** A task moves nothing by itself. Forms placed `in` the tactic do, over the example's `task_units(my_task())`.
Forms of the same or a lower priority outside the task cannot order its members.

**Gathering: `together R [at E] [share S] [until C]`.** An order to move or fight, given by the task's own forms while
the group is scattered, is turned into a move to the gathering point. "Gathered" means that the share `S` of the group
(all of it, if not written) stands within `R`.

| Written | The group gathers | Until |
| --- | --- | --- |
| `together R` | in its own middle, whenever it is scattered | the end of the task |
| `together R until C` | in its own middle, whenever it is scattered | `C` holds |
| `together R at E` | at the place `E` | it was gathered there once |
| `together R at E until C` | and waits at the place `E` | `C` holds |

## 5. Who may take a member

Without any clause the priority decides: a higher one takes a member, an equal or lower one does not. A tactic can
change that:

| Clause | Meaning |
| --- | --- |
| `yields never` | nobody takes a member |
| `yields to L, ...` | the loops, rules or goals named take members at any priority; for all others the priority decides |
| `yields only to L, ...` | only those named take members |
| `yields to T(X) when C` | the tactic `T` with key `X` takes the member `U` only where `C` holds. Each `when` belongs to the names with a key written before it |
| `yields never to L, ...` | those named take none, whatever their priority |
| `lends N` | a higher priority may have at most `N` members at a time; `lends S share`: at most this share of the group's value |
| `soft` | its members count as free for everybody: they work here until someone wants them |
| `soft except L, ...` | as `soft`, but the forms of the loops named meet them as held |
| `soft until C` | as `soft`, but while `C` holds the members are held |

`rescues` stands on the other side, on any loop: its forms, and those of the loops it spawns, take a unit past every one
of these clauses. It is meant for safety, such as saving a commander. Use it sparingly.

A group that marches out should not lose units to every passing need, and a reserve exists to give them away:

```tacl
tactic reserve(P: point) "the fighters between two jobs wait here"
  priority P3
  yields   to raid
  leaves   when hp_share(U) < bar.raid_hp_share
  assess
    continue while count(own(factory)) > 0
```

*The host's part.* The example lets one thing pass all clauses: its fast layer, which pulls single units out of danger
many times a second. A lent unit is not brought back; the host only counts it as lent until it is free, dead or back.

## 6. Handing over

`hands to T(K) [on done, failed, timeout]`: at the end with one of these outcomes (all three if none is written) the
members do not become free but join the running task `T` with the key `K`. If none runs, they are free after all. With

```tacl
  hands    to reserve(rally_point) on done, timeout
```

in `raid`, the survivors of a raid go to the reserve, and the next raid finds them there, because the reserve `yields to
raid`. `wants`, `max` and `pace` of the receiver do not limit a hand-over; its `leaves when` applies from the next
think.

A loop can also ask its parent for something: more units, a permission, a decision. That is `change when C propose { ...
escalate to parent ask ... }` in its `assess` ([REFERENCE.md](REFERENCE.md#7-situations-and-metrics), section 7). *The
host's part:* the example keeps the request, wakes the parent, whose forms read `requests()` and answer with the command
`answer_request`.

## 7. Reading tasks

These words belong to the language. `T` is a tactic, `K` a key, `J` a task, `U` a unit.

| Read | Value |
| --- | --- |
| `live(T, K)` | an instance with this key runs |
| `live_keys(T)` | the keys of the running instances, as a set |
| `started_s(T, K)` | seconds since the running instance started; none: none runs |
| `started_s()` | the age of the instance that asks, in a form that runs `in` a loop per element |
| `last_started_s(T, K)` | seconds since the last instance started, running or not |
| `ended_as(T, K, W)` | the last instance ended with the outcome `W` |
| `ended_s(T, K)` | seconds since it ended; none: it runs, or never ran |
| `task_of(T, K)` | the running instance as a value of the kind `task`; `task_of(T)`: the only one |
| `instance_of(J, T)` | the task is one of this tactic |
| `key_of(J, T)` | its key |
| `task_left_s(U, T)` | seconds since the unit last left a task of this tactic; a very large number: never |

Reading a tactic that holds no group is an error.

*The host's part.* What a group is worth, where it stands and what it lost are queries of the binding. The example has,
among others, `my_task()`, `task_units(J)`, `task_of_unit(U)`, `task_value(J)`, `task_power(J)`, `task_centre(J)`,
`task_spread(J)`, `task_lost(J)`, `task_age_s(J)`, `task_joined_s(U)`. They stand with their meanings in the host's
`tasks.tacl`.

## 8. What a host provides

A host that keeps tasks has to

1. declare the kind `task` in its binding, and in its `subset` lines the clauses, actions and reads it runs. A binding
   with no `subset` line accepts all words, so a host that leaves some out should have them; the checker then refuses
   the others by name;
2. apply `Effect::Start { tactic, key, anew }` (`anew`: a `restart`), and keep the instances with their keys, ages,
   outcomes and members;
3. answer `Host::task`, one call for each read of section 7;
4. give out units each think: `Program::task_wants` holds each tactic's `wants` as a goal, with `instances_in`,
   `give_by`, `until_holds`, `min_until_holds`, `max_units` and `pick`;
5. read the clauses of each `TreeLoop` (`leaves`, `yields`, `lends`, `together`, `hands` and so on) and carry them out.

Units and claims need the command `claim_unit(unit:, as:)`, a member the kind `own_unit`.
[INTERPRETER.md](INTERPRETER.md#tasks) names the parts of the crate.

In the example these are switches in the parameters: `owners`, `handover` and `tasks` under `[host]`, each needing the
one before. The starter AI has none of them on. To try the examples of this document, copy `host/v0`, add a file with
the raid, the spawn line in `loops.tacl`, the parameters it reads, and

```toml
[host]
owners = 1
handover = 1
tasks = 1
```

## 9. Squads

Some hosts have their own notion of a group, made by a command and carrying a **mission**. The clause `squad MISSION,
...` makes a started tactic with one parameter of the kind `squad` the home of the squads with these missions: each such
squad is an instance of the tactic, and its units are the members.

```tacl
tactic strike(Q: squad) "one attack group from its forming to its end"
  squad    m_attack
  priority P2
  leaves   when hp_share(U) < bar.raid_hp_share
```

Such a tactic is started by the host's command `squad_form(units: ..., mission: m_attack)`, never by `start`. All
clauses on leaving and yielding apply; `soft` needs no `wants` here. A mission belongs to one tactic only.

## 10. Task or not?

| You want | Write |
| --- | --- |
| one order when something holds | a rule |
| the best of many candidates, decided afresh each think | a goal |
| the same unit kept for a while by one or a few forms | `claims unit(U, as: TAG)` |
| a group that works on one thing until it is done | a started tactic |
| one group for each element of a set, as long as the element is there | a tactic `for q(self)` with `grouped` |
| units that wait and may be taken | a standing task with `soft` or `yields to` |

The usual mistakes: a task with no end but success (add `for`); a `start` without a limit on `count(live_keys(T))`; a
want that takes the last defenders because its priority is too high; several tasks with almost the same key, such as two
places side by side.
