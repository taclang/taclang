//! Taclang's reserved words: the one table of every word the parser recognises by its spelling, each with a one-sentence
//! explanation, like a language's list of reserved words with what each is for.
//!
//! Taclang has no reserved-word list in the lexer: every word is an identifier, and `parse.rs` (and the layout in `lex.rs`)
//! give it a meaning by where it stands. So the table keeps two kinds of word apart:
//! - **reserved** (`contextual: false`): the word starts a form, a clause, a declaration, an item of a block or an
//!   expression, or is an operator written as a word (`and`, `or`, `not`);
//! - **contextual** (`contextual: true`): reserved only in a clause position, after another keyword (`by` after `assign`,
//!   `least` after `at`). Elsewhere it is an ordinary name.
//!
//! Drift is a test failure: every word that appears as a plain string literal in `parse.rs` or `lex.rs` must be in this
//! table (or in `NOT_KEYWORDS`), and every word in the table must appear there. A new keyword in the parser therefore
//! needs its row, and its sentence, here. `dump` exports the table (`keywords`, `dump.rs`) for a browser
//! of the texts to render.

/// The family a word belongs to (the browser's grouping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Form,
    Clause,
    Hold,
    Action,
    Expr,
    Loop,
    Side,
    Memory,
    Effect,
    Ability,
    Decl,
    Types,
    Ladders,
    Assessment,
    Tables,
    Queues,
}

impl Group {
    pub const ALL: [Group; 16] = [
        Group::Form,
        Group::Clause,
        Group::Hold,
        Group::Action,
        Group::Expr,
        Group::Loop,
        Group::Side,
        Group::Memory,
        Group::Effect,
        Group::Ability,
        Group::Decl,
        Group::Types,
        Group::Ladders,
        Group::Assessment,
        Group::Tables,
        Group::Queues,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Group::Form => "Form kinds",
            Group::Clause => "Clauses",
            Group::Hold => "Holds and timing",
            Group::Action => "Actions",
            Group::Expr => "Conditions and expressions",
            Group::Loop => "Loops and OODAA",
            Group::Side => "Sides and targets",
            Group::Memory => "Memory and records",
            Group::Effect => "Effects",
            Group::Ability => "Abilities, states and engagements",
            Group::Decl => "Declarations and binding",
            Group::Types => "Types, units and shapes",
            Group::Ladders => "Ladders and movement",
            Group::Assessment => "Assessment",
            Group::Tables => "Response tables",
            Group::Queues => "Production queues",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Keyword {
    pub word: &'static str,
    pub group: Group,
    /// Reserved only in a clause position (after another keyword); elsewhere an ordinary name.
    pub contextual: bool,
    /// What the word is for, in one sentence.
    pub text: &'static str,
}

const fn k(word: &'static str, group: Group, text: &'static str) -> Keyword {
    Keyword {
        word,
        group,
        contextual: false,
        text,
    }
}

const fn c(word: &'static str, group: Group, text: &'static str) -> Keyword {
    Keyword {
        word,
        group,
        contextual: true,
        text,
    }
}

/// String literals of `parse.rs` and `lex.rs` that are no keyword: the parser's own labels, the error messages' words, and
/// a clause refused (`before`).
pub const NOT_KEYWORDS: [&str; 4] = ["n", "logset", "subtask", "before"];

use Group::*;

/// Every reserved word, by group (the export sorts them by word).
pub const KEYWORDS: &[Keyword] = &[
    // ---------------------------------------------------------------- form kinds
    k("binding", Form, "Declares everything a game offers to the texts: its queries, commands, events, facts, kinds and units."),
    k("pattern", Form, "Names a recognisable situation: a condition (`when`) and the gain it is worth."),
    k("rule", Form, "A condition-action record: when its condition holds it does its actions, at a stated priority."),
    k("goal", Form, "A scored objective that wants a share of the actors and is instanced for each candidate it applies to."),
    k("reaction", Form, "A record that answers one named event (its `on` clause) with actions at a stated priority."),
    k("allocate", Form, "States how a shared pool of actors is ordered, handed out and left over among competing goals."),
    k("strategy", Form, "The top kind of loop: it pursues goals under weights and spawns campaigns."),
    k("campaign", Form, "A middle loop that serves a goal of its parent and spawns tactics."),
    k("tactic", Form, "The smallest loop: one bounded piece of play, run through observe, orient, decide, act and assess."),
    k("constraint", Form, "A form that refuses actions, or rewrites their arguments, when they would break a limit."),
    k("method", Form, "Breaks a named task down into subtasks."),
    k("property", Form, "States something that must always hold, never hold, or hold within a time, so it can be checked."),
    k("define", Form, "Gives a reusable, typed expression a name."),
    k("override", Form, "Before `query` or `define`: a later text replaces the query or define of that name; its body may read the replaced one as `super`."),
    k("role", Form, "Names what a unit is held for, and which kinds may fill it."),
    k("query", Form, "In a binding, declares a question the game answers with its signature; as a form, a read built from the basic reads, cached per think and counted against the fuel."),
    k("twin", Form, "Declares how a rule or goal is copied for a subset of its units into another loop; as a rule's or goal's clause, names that declaration and the twinned form's arguments to it."),
    c("split", Clause, "In a twin declaration: the unit test whose negation in the twinned form reads as the test itself in the copy."),
    c("title", Clause, "In a twin declaration: the copy's title, `{title}` standing for the twinned form's title and `{job}` for its name."),
    c("later", Clause, "In a twin declaration: the title of the copy that declines where the declaration's `when` fails."),
    // ---------------------------------------------------------------- clauses
    k("scope", Clause, "Lists where or for whom a form applies."),
    k("in", Clause, "Places a form in a named parent; elsewhere it tests membership of a set and binds a variable to a set."),
    k("priority", Clause, "Gives a form its urgency, from P0 (emergency) to P4 (background), or takes it `as` a named instance's."),
    k("when", Clause, "Gives the condition under which the form applies."),
    k("where", Clause, "Introduces local names that the form's conditions and actions may use, or filters a pattern."),
    k("do", Clause, "Lists the actions the form takes; `do first` takes only the first guarded action that applies; `first for x in S { ... }` tries its lines in order for each element of S and takes the first whose guard holds."),
    k("sequence", Clause, "Lists numbered steps that run in order, each held until its own condition ends."),
    k("claims", Clause, "Names the capacities the form reserves for itself while it acts."),
    k("after", Expr, "The delay in `relax after d`, and the sequence test `after(a, b)`."),
    k("then", Clause, "Gives the actions that follow once the main actions are done."),
    k("covers", Clause, "Names the forms whose duty this form covers."),
    k("critical", Clause, "Marks the orders the form gives as critical, optionally only while a condition holds."),
    k("each", Clause, "Makes one instance of a goal, or one firing of a rule, for every candidate of a set; in an effect, `each in area`."),
    k("enabled", Clause, "Gives a rule or a goal its switch: `enabled by S`, a parameter; the form is on where S is above 0, else it gives nothing and reads nothing."),
    k("score", Clause, "Gives a goal its value, as one expression or as weighted considerations; also a standard type."),
    k("wants", Clause, "States what a goal wants: quantities of kinds per role, `none`, or `rest`."),
    k("min", Clause, "Sets a lower bound on what a goal takes; also the smallest value of an aggregate, a minimum reach, and the unit of minutes."),
    k("max", Clause, "Sets an upper bound on what a goal or a claim takes; also the largest value of an aggregate, a maximum reach, and a limit on counts."),
    k("pick", Clause, "Chooses which candidate a goal takes, by an expression."),
    k("inertia", Clause, "Adds a bias toward keeping the current choice."),
    k("together", Clause, "Names goals whose actors are kept together."),
    k("sub", Clause, "Names the sub-forms a goal is made of; in a method's subtask, runs a sub-form."),
    k("assign", Clause, "Chooses how actors are assigned to a goal (`assign by` an expression)."),
    k("throttle", Clause, "Limits how often a form acts: `throttle every d`, optionally only on a change of some values."),
    k("within", Clause, "Bounds a time: a reaction's window, a property's deadline, an expectation, a recent-history read, an expression's limit."),
    k("refuse", Clause, "Forbids an action that matches a pattern, optionally filtered by a condition; `refuse a, b(x: T)` forbids each of several commands."),
    k("fix", Clause, "Rewrites one argument of an action that matches a pattern to a given value."),
    k("give", Clause, "In a goal, `give by` ranks how actors are handed out; in an allocation, states the hand-out rule."),
    k("cycle", Clause, "Names how often a loop thinks."),
    k("serves", Clause, "Names the parent goals a loop works for."),
    k("runs", Clause, "Names the records a loop runs on each think (`runs rest` takes every record no loop names)."),
    k("wakes", Clause, "Names events that wake a loop before its next cycle (`wakes on`)."),
    k("budget", Clause, "Gives a loop, or a spawn, its budget as named amounts; in a binding, `assess budget` limits a loop's assess evaluations per think."),
    k("goals", Clause, "Lists the goals a strategy pursues."),
    k("weights", Clause, "Gives the weights a strategy puts on its goals."),
    k("spend", Clause, "In the root strategy, a resource's spend policy: `spend R above e | when T [for d] [unless C]`; when its trigger has held for d, the resource is unspent and a form must answer."),
    c("above", Clause, "In `spend R above e`, the stock above which the resource counts as unspent."),
    c("unless", Clause, "In `spend ... unless C`, the reserve (a saving for a larger investment, munitions kept for a later threat): while C holds, the resource is not unspent."),
    c("tier", Clause, "A form's default information tier, `tier seen|remembered|believed`: a read of the binding whose last parameter is a tier, written without it, reads at that tier; also the binding's tier type."),
    k("owns", Clause, "Names the unit or infrastructure classes whose logic a rule, goal or reaction is: `owns class C, ...` or `owns infra_class C, ...`; every class the binding's types fall into has an owner."),
    c("class", Clause, "A unit class: in `owns class C`, `fill class C [with A]`, and in a binding `class C follows D` (a class run by another's logic)."),
    c("infra_class", Clause, "An infrastructure class: in `owns infra_class C`, `fill infra_class C`, and in a binding `infra_class C follows D`."),
    c("taxonomy", Decl, "Opts a binding into unit and infrastructure classes: `taxonomy domains d, ...` names the domains the game has."),
    c("domains", Decl, "In `taxonomy domains d, ...`, the domains (where a type moves and fights, or stands) the game has."),
    c("classify", Decl, "Classifies kinds: `classify k, ...: unit|infrastructure DOMAIN [VISIBILITY] CLASS, ... [with ATTR, ...]`, the primary class first."),
    c("infrastructure", Decl, "In a `classify` line, a type that stands still in its normal mode (a unit moves)."),
    c("follows", Decl, "In `class C follows D` (or `follows none`), the class whose logic runs class C, or none by choice."),
    k("spawn", Clause, "Starts a strategy, campaign or tactic, for itself or for each member of a set."),
    k("subtasks", Clause, "Lists a method's named subtasks."),
    k("ordering", Clause, "States which of a method's subtasks must come before which, or that they are `ordered`."),
    k("depth", Clause, "Limits how deep something may nest (`depth max`)."),
    k("checked", Clause, "Names the contexts a property is checked in (`checked in`)."),
    k("pool", Clause, "Names the set of actors an allocation hands out."),
    k("order", Clause, "States the order in which an allocation serves its demands."),
    k("keep", Clause, "In an allocation, what to hold back; in an engagement, how long to keep a target; in a `record`, how long to keep entries."),
    c("kept", Clause, "Marks a query whose value is kept per argument tuple and whose body is priced once per tuple (`query q(X: k): T kept = ...`)."),
    k("take", Clause, "In an allocation, how much to take from the pool; also the effect `take control of`."),
    k("rest", Clause, "Says what happens to the actors left over, or that a goal takes whatever remains."),
    k("gain", Clause, "Gives the value a pattern or a plan is worth."),
    k("threatens", Clause, "Gives what a pattern puts at risk."),
    k("always", Clause, "In a property, a condition that must hold at every moment."),
    k("never", Clause, "In a property, a condition that must not hold; also `yields never`, a tactic's `yields never to L, ...` and `shows never`."),
    k("fill", Clause, "Lists the kinds that may fill a role, as alternatives separated by `|`."),
    k("yields", Clause, "States what filling a role returns: `yields never` or `yields margin e`; a tactic's `yields [only] to A(X) when C1, B, D(Y) when C2` and `yields never to L, ...`."),
    k("on", Clause, "Names the event a reaction answers; also joins other words: `wakes on`, `throttle ... on change of`, `switch on`, `end ... on`, `hands ... on`."),
    k("P0", Clause, "Priority level 0, the highest: wins every claim; by convention emergencies and hard limits."),
    k("P1", Clause, "Priority level 1, second only to P0; by convention reactions to the opponent (a binding may let only P0-P1 reactions act directly), but any form may use it."),
    k("P2", Clause, "Priority level 2, the middle; by convention the current phase's plan."),
    k("P3", Clause, "Priority level 3, below the plan; by convention the standing economy."),
    k("P4", Clause, "Priority level 4, the lowest; by convention background work such as sensors and scouting."),
    c("as", Clause, "Renames or reclassifies: `priority as` takes an instance's priority, a group action `as` names the group."),
    c("by", Clause, "Introduces the means or measure of the clause before it, as in `assign by`, `give by`, `consider ... by`, `found by`, `metric ... by`."),
    c("every", Clause, "Gives a period: `throttle every`, an effect's `every`, `record ... every`."),
    c("to", Clause, "Introduces a target or result: `fix ... to`, `set ... to`, `change ... to`, `taper by ... to`."),
    c("of", Clause, "Ties a kind or quantity to what it belongs to: `until ... of`, `effector x of`, an ability's `of`, `assets e of kind`."),
    c("per", Clause, "Limits something to one per item: `cooldown per`, `max per`, `once per`."),
    c("ordered", Clause, "In `ordering ordered`, the subtasks run in their written order."),
    c("weight", Clause, "Gives the weight of a weighted score or of an evaluation term."),
    c("consider", Clause, "Adds one weighted factor to a score or a ranking policy: `consider e by curve`."),
    c("none", Clause, "Means nothing at all: no wants, no stacking, no keeping."),
    c("implies", Clause, "In a property, `always C implies within d: D` states a deadline for an answer."),
    c("with", Clause, "As a form's last clause, names local queries only that form reads; in `shared with`, shares an ability's cooldown with the named abilities."),
    // ---------------------------------------------------------------- holds and timing
    k("holds", Hold, "Opens a hold: how long the form keeps acting once it is chosen."),
    k("while", Hold, "Holds as long as a condition is true; also a loop's `continue while` and a state's `lasts while`."),
    k("until", Hold, "Holds until a condition becomes true; also in `wants ... until`, `mark ... until`, `lasts until ended`, a tactic's `together ... until` and `soft ... until C` (held while C holds)."),
    k("for", Hold, "Holds for a duration; also `spawn ... for`, `mark ... for`, `evaluation ... for`, `method ... for`, and the repeated binder `for x in`."),
    k("at", Hold, "Starts `at least` for a minimum duration; also says where something happens (an event, a raise, an attention, a make)."),
    c("least", Hold, "In `at least d`, the minimum time a hold lasts."),
    k("cooldown", Hold, "Forbids acting again for a duration, optionally per item; for an ability, its recharge time."),
    k("switch", Hold, "Switches behaviour with hysteresis (`switch on C for d off C`); `switch margin` sets the margin."),
    k("held", Hold, "In `held while remembered`, keeps a hold while a remembered fact still stands."),
    c("off", Hold, "Ends a `switch on ... off` pair: the condition that switches back."),
    c("clear", Hold, "In `until clear(e)`, holds until the named area is clear; in `queue clear at P`, a pause of the entries ranked after the form."),
    // ---------------------------------------------------------------- actions
    k("mark", Action, "Writes a fact into the world model, for a duration, until a condition, or for the match."),
    k("raise", Action, "Raises the urgency of a named goal, optionally at a place, by an amount."),
    k("choose", Action, "Offers named options and takes the default unless another is picked in time."),
    k("form", Action, "Group action: forms a group of units, optionally `as` a name."),
    k("become", Action, "Group action: changes a group's role (a promotion); its units stay together."),
    k("merge", Action, "Group action: joins one group's units to another group, which ends the first."),
    k("join", Action, "Group action: adds a unit to a group."),
    k("release", Action, "Group action: returns a unit from a group to the pool."),
    k("dissolve", Action, "Group action: returns every unit of a group to the pool and ends the group."),
    c("default", Action, "Names the option a `choose` takes when nothing else answers; in `rank by default`, the default ranking tuple; in a binding, a clause the texts may leave out."),
    c("confidence", Action, "States how sure a marked fact is, or how a metric rolls up confidence (`min` or `weighted`)."),
    c("match", Action, "Ends a mark, or limits a draw, to the length of the match."),
    k("start", Action, "Starts an instance of a started tactic for the key (a live key: nothing)."),
    k("restart", Action, "Starts an instance of a started tactic for the key; a running one ends and hands its members to it."),
    // ---------------------------------------------------------------- conditions and expressions
    k("and", Expr, "Both conditions must hold."),
    k("or", Expr, "At least one of the conditions must hold."),
    k("not", Expr, "Negates a condition; `x not in S` negates membership."),
    k("if", Expr, "Guards an action or an expression arm with a condition."),
    k("otherwise", Expr, "The arm or action taken when no earlier `if` held; in a response table, the response where no row matches."),
    k("else", Expr, "The action taken, or `none` the goal wants, when the main one does not apply; in a value, `A else B` is A where it is not `none`, else B."),
    k("all", Expr, "Quantifier: the condition holds for every member of a set (`all x in S: C`)."),
    k("some", Expr, "Quantifier: the condition holds for at least one member of a set (`some x in S: C`)."),
    k("sum", Expr, "Aggregate: the total of an expression over a set (`sum over x in S of e`)."),
    k("mean", Expr, "Aggregate: the mean of an expression over a set, none when it is empty (`mean over x in S of e`)."),
    k("count", Expr, "Aggregate: how many members a set has; also a standard type."),
    k("argmax", Expr, "Aggregate: the member of a set with the largest value."),
    k("argmin", Expr, "Aggregate: the member of a set with the smallest value."),
    c("over", Expr, "Introduces the variable and set of an aggregate, or the graph of a route."),
    k("seen", Expr, "Certainty tier: a value observed right now."),
    k("remembered", Expr, "Certainty tier: a value from memory, not seen now."),
    k("believed", Expr, "Certainty tier: a value inferred with a confidence; also a believed fact."),
    k("draw", Expr, "A seeded random draw, from a range, a set or a chance, optionally once per match or player."),
    c("uniform", Expr, "A draw spread evenly over a range."),
    c("chance", Expr, "A draw that succeeds with a given probability."),
    c("once", Expr, "Fixes a draw for the whole match or player: `draw ... once per`."),
    c("player", Expr, "Fixes a draw for one player: `once per player`."),
    k("route", Expr, "A planned path between two places over a graph, with optional cost and avoid terms."),
    c("from", Expr, "Gives the start of a route, or the source events of a memory declaration; also `cooldown ... from start`."),
    c("avoid", Expr, "Names what a route steers clear of."),
    k("since", Expr, "The time elapsed since an event happened (`since(event)`)."),
    k("interp", Expr, "Reads a curve piecewise linearly at a point, clamped beyond its ends (`interp(curve, x)`)."),
    k("freshness", Expr, "How fresh a remembered thing is, from 1 down to 0 as it ages."),
    k("gap", Expr, "The time between the two events of a matched pair."),
    k("keys", Expr, "The keys a memory table holds, in key order."),
    k("first", Expr, "The earliest entry of a log; also `do first`, a `do` list's `first for X in S { ... }` (per element, the first line that holds), an engagement's `first` target, `overlap first` and `choose ... default first`."),
    k("any", Expr, "Whether a log has any entry; also the side or kind that means all of them."),
    k("last", Expr, "The most recent entry of a log."),
    k("rate", Expr, "How often events occur in a log; also a standard type, rate(unit)."),
    k("typical_gap", Expr, "The lower median gap between matched events of two logs (`typical_gap(a -> b within d min n)`)."),
    k("unanswered", Expr, "The entries of one log not yet followed by an entry of another log within a time."),
    k("group", Expr, "In `group of`, a literal group built from quantities of kinds."),
    k("live_keys", Expr, "The keys of a tactic's running instances, in ascending order."),
    k("ended_as", Expr, "Whether a tactic's last instance with a key ended with the named outcome."),
    k("ended_s", Expr, "The seconds since a tactic's last instance with a key ended."),
    k("started_s", Expr, "The seconds since a tactic's running instance with a key started, or the evaluating instance's age."),
    k("last_started_s", Expr, "The seconds since a tactic's last instance with a key started, running or ended."),
    k("task_of", Expr, "A tactic's running instance with a key, or its only running instance."),
    k("instance_of", Expr, "Whether a task is an instance of a tactic."),
    k("key_of", Expr, "The key of a task that is an instance of the named tactic (none: no task, or another tactic's)."),
    k("task_left_s", Expr, "The seconds since a unit last stopped being a member of an instance of the named tactic (`task_left_s(U, T)`; a large value: never)."),
    c("done", Expr, "An outcome `ended_as` reads."),
    c("failed", Expr, "An outcome `ended_as` reads."),
    c("timeout", Expr, "An outcome `ended_as` reads."),
    c("freed", Expr, "An outcome `ended_as` reads."),
    // ---------------------------------------------------------------- loops and OODAA
    k("observe", Loop, "The loop's first step: what it looks at, remembers and defines before thinking."),
    k("orient", Loop, "The loop's second step: where its attention goes (`attend`)."),
    k("decide", Loop, "The loop's third step: the expectations and plans it chooses among."),
    k("act", Loop, "The loop's fourth step: the actions and transitions it performs."),
    k("assess", Loop, "The loop's fifth step: whether to continue, abort or change."),
    c("attend", Loop, "In `orient`, names something the loop pays attention to, with its side, strength, place and urgency."),
    c("value", Loop, "How much an attention is worth; also a standard type."),
    c("urgency", Loop, "How quickly an attention needs an answer."),
    c("weak", Loop, "An attention of the weak kind."),
    c("strong", Loop, "An attention of the strong kind."),
    k("expect", Loop, "States what should become true (`within`) or stay true (`throughout`) if a plan works."),
    c("throughout", Loop, "An expectation that must hold the whole time."),
    k("plan", Loop, "A planned act with arguments, a gain and its expectations."),
    c("engage", Loop, "Plan act: attack."),
    c("hold", Loop, "Plan act: keep a position; in an engagement, stay put between shots; in a band set, how long a new band must hold first."),
    c("withdraw", Loop, "Plan act: pull back."),
    c("wait", Loop, "Plan act: do nothing for now; in a `choose`, the time to wait for an answer."),
    c("move", Loop, "Plan act: go somewhere."),
    c("watch", Loop, "Plan act: observe a place."),
    c("produce", Loop, "Plan act: make more of something."),
    c("expand", Loop, "Plan act: take more ground."),
    c("connect", Loop, "Plan act: join places or assets."),
    c("exchange", Loop, "Plan act: trade."),
    c("using", Loop, "Names what a plan or metric uses."),
    c("spread", Loop, "States the uncertainty of a plan's gain, how widely it may vary."),
    k("continue", Loop, "In `assess`, or as a loop's clause, `continue while C` keeps the current plan as long as the condition holds."),
    c("rules", Loop, "In a loop, `rules Pn` gives the rules and goals below its heading the priority they do not write."),
    c("heading", Decl, "In a binding's `default in heading`, a rule or goal below a loop's heading belongs to that loop."),
    c("margin", Loop, "A required difference: an assess outcome's margin, a term's `margin` norm, a role's `yields margin`."),
    c("trend", Loop, "Attaches a rate of change to a `continue`."),
    k("abort", Loop, "In `assess`, ends the current plan for a stated reason."),
    c("frees", Loop, "Names the capacities that an abort gives back."),
    k("change", Loop, "In `assess`, replaces the plan; also the effect `change`, and `throttle ... on change of`."),
    k("inform", Loop, "Reports an event up to an ancestor loop, optionally on a condition."),
    k("propose", Loop, "In `assess`, offers options (`deficit`, `option`) for a parent to decide."),
    c("deficit", Loop, "In a proposal, the shortfall that caused it."),
    c("option", Loop, "In a proposal, one alternative with its cost, effect and authority."),
    c("cost", Loop, "What an option, a row or an ability costs."),
    c("effect", Loop, "What an option, a row, an ability or a state does to the world."),
    c("authority", Loop, "Who may decide an option or a row: `own` or `parent`; also asks for a claim in an escalation."),
    k("escalate", Loop, "Hands a decision up the loop tree, naming what it asks for."),
    c("ask", Loop, "In an escalation, lists what is asked for."),
    c("assets", Loop, "In an escalation, asks for a quantity of a kind."),
    c("started", Loop, "A spawn line's set: the loop's instances are started by `start`, one per key."),
    k("grouped", Loop, "A loop per element's instances hold their units as a group (a task)."),
    k("rescues", Loop, "The loop's forms, and those of the loops it spawns, take any unit from every form's hold (not the model's or the micro layer's), and no other form takes a unit they hold."),
    k("soft", Loop, "A task's `wants` takes free units and soft members (a squad tactic: its squads' members) and holds them softly: every form reads them as free and any claim takes them, but for the loops `soft except L, ...` names (they take a member only as a held one) and while `soft until C` holds (the members are held)."),
    c("free", Loop,"After `takes` on a task's tactic: its `wants` takes free units, loans and policy yields (free ones first), never a lower priority's unit."),
    c("squad", Loop, "Names the missions whose squads a started tactic holds as its instances (`squad MISSION, ...`); `squad_form` starts one."),
    k("trims", Loop,"A task's `wants ... until C` gives back its members ranked last while C would still hold without them."),
    k("lends", Loop, "A higher priority may take up to this many members (or this share of the value) at once."),
    k("pace", Loop, "At most this many new members a think (read every think with the task's key; none: no cap that think)."),
    k("leaves", Loop, "A member for which the condition holds leaves the group."),
    k("hands", Loop, "A task's members go to another task's running instance when it ends: `hands to T(K) [on done, failed, timeout]`."),
    c("only", Loop, "Only these loops (or rules and goals) take a member."),
    // ---------------------------------------------------------------- sides and targets
    k("self", Side, "The acting loop or unit itself; also a side and an effect's target."),
    c("own", Side, "A side: what belongs to the actor; also an option's authority."),
    c("ally", Side, "A side: an ally of the actor."),
    c("opponent", Side, "A side: an opponent of the actor."),
    c("parent", Side, "The loop above; also the kind of norm that scales to the parent's stakes."),
    k("target", Side, "What an ability or plan acts on."),
    c("location", Side, "A target that is a place."),
    k("unit", Side, "A target that is a unit; also declares a unit of measure in a binding."),
    c("area", Side, "A target that is an area of a stated radius."),
    c("around", Side, "In an ability's `area(r) around self`, centres the area on the actor."),
    // ---------------------------------------------------------------- memory and records
    k("remember", Memory, "Declares an event log with a window and a capacity."),
    k("tally", Memory, "Declares a number that adds up events and fades with a half-life."),
    k("report", Memory, "Declares a report an ancestor loop receives, or the maximum number of reports."),
    k("record", Memory, "Keeps a log of the loop's own thinks, says what to record from an event, or keeps a situation kind's metrics for Assess."),
    c("window", Memory, "How far back a log keeps entries; also a situation's span, `window back d ahead d`."),
    c("capacity", Memory, "How many entries a log or tally holds."),
    c("half_life", Memory, "How fast a tally or a fact fades."),
    c("floor", Memory, "The lowest value a tally fades to."),
    c("rise", Memory, "Counts a rise of a sampled value as an event."),
    c("sampled", Memory, "The value that `rise` samples."),
    c("add", Memory, "Adds an amount to a tally; also the effect `add charge` and the queue action `queue add`."),
    k("contest", Memory, "Keeps memory per contested area (declared by a persistent world's binding)."),
    c("up", Memory, "In a `report`, `up to` an ancestor."),
    c("fades", Memory, "Declares that a fact fades from memory, with a half-life."),
    c("think", Memory, "One run of a loop: `record ... every think`; the unit `thinks` counts them."),
    // ---------------------------------------------------------------- effects
    k("impose", Effect, "Effect primitive: puts a state on a unit, for a duration or with stacks."),
    k("end", Effect, "Effect primitive: ends a state; also the end of a route."),
    k("make", Effect, "Effect primitive: creates a thing at a place."),
    k("set", Effect, "Effect primitive: sets an attribute to a value; also the type of a set."),
    c("control", Effect, "In `take control of`, an effect that changes who commands a unit."),
    c("charge", Effect, "In `add charge`, gives an ability one more charge."),
    c("stacks", Effect, "How many stacks of a state to impose."),
    // ---------------------------------------------------------------- abilities, states, engagements
    k("ability", Ability, "Declares an ability: how it activates, aims, costs, recharges and what it does."),
    k("state", Ability, "Declares a state a unit can be in: how long it lasts, stacks, modifies and ends."),
    k("engagement", Ability, "Declares how targets are chosen, kept and abandoned in a fight."),
    c("activation", Ability, "How an ability starts: passive, auto, toggled or activated."),
    c("passive", Ability, "An ability that is always on."),
    c("auto", Ability, "An ability that fires itself when its condition holds."),
    c("switchable", Ability, "An auto ability that its owner may turn off."),
    c("toggled", Ability, "An ability that is switched on and off."),
    c("activated", Ability, "An ability used on command."),
    c("reach", Ability, "How near and far an ability or engagement works."),
    c("charges", Ability, "How many uses an ability holds."),
    c("recharge", Ability, "How an ability's charges come back."),
    c("shared", Ability, "Shares an ability's cooldown with others."),
    c("setup", Ability, "The preparation time before an ability takes effect."),
    c("sustain", Ability, "How long an ability must be kept up."),
    c("interrupt", Ability, "What breaks an ability while it is going."),
    c("requires", Ability, "The condition an ability needs before it can start."),
    c("breaks", Ability, "Names the states an ability ends."),
    c("shows", Ability, "Who can see an ability: always, in sight or never."),
    c("sight", Ability, "In `shows in sight`, visible only to those who can see the unit."),
    c("positive", Ability, "A state flag: the state helps its holder."),
    c("negative", Ability, "A state flag: the state harms its holder."),
    c("shown", Ability, "A state flag: the state is visible."),
    c("hidden", Ability, "A state flag: the state is not visible; also information the player cannot see."),
    c("lasts", Ability, "How long a state lasts: for a time, while a condition holds, as an aura, or until ended."),
    c("aura", Ability, "A state that lasts as long as its source stays near."),
    c("ended", Ability, "In `lasts until ended`, the state stays until something ends it."),
    c("ends", Ability, "Names the events that end a state (`ends on`); a tactic's end action (`ends stop [if C]`)."),
    c("stop", Loop, "A tactic's `ends stop [if C]`: as an instance ends, each member it lets go that still carries an order gets one stop (when C holds for it)."),
    c("stacking", Ability, "How repeated impositions of a state combine: none, refresh, add or separate."),
    c("refresh", Ability, "A stacking mode: a new imposition restarts the timer."),
    c("separate", Ability, "A stacking mode: each imposition runs on its own, up to a maximum."),
    c("suppresses", Ability, "Names the states that this state switches off."),
    c("modifies", Ability, "Changes an attribute while a state lasts, by `*`, `+` or `=`, with an optional `cap`."),
    c("prefer", Ability, "An engagement's preference between targets."),
    c("skip", Ability, "A condition that makes an engagement ignore a target."),
    c("lock", Ability, "A condition that makes an engagement keep its target."),
    c("pursue", Ability, "Whether an engagement chases its target: `none` or `to reach`."),
    c("between", Ability, "What an engagement does between shots: hold or open."),
    c("open", Ability, "An engagement's between-shots mode: move off."),
    c("invalid", Ability, "In `keep until invalid`, keeps a target until it is no longer valid."),
    c("improves", Ability, "In `keep until first improves`, keeps a target until the first choice gets better."),
    // ---------------------------------------------------------------- declarations and binding
    k("kind", Decl, "Declares a kind of thing, with a fundamental kind and attributes."),
    k("factor", Decl, "Declares a named factor computed from parameters."),
    k("relation", Decl, "Declares a relation between kinds."),
    k("time", Decl, "Declares whether the game runs in steps or turns; also a standard type."),
    k("information", Decl, "Declares whether the game's information is perfect or hidden."),
    k("param", Decl, "Declares a parameter key the texts may read, with its shape."),
    k("event", Decl, "Declares events and their signatures."),
    k("command", Decl, "Declares the actions the game accepts; also a movement realised by command."),
    k("enum", Decl, "Declares a set of named values."),
    k("claim", Decl, "Declares the names of claimable capacities."),
    k("mobility", Decl, "Declares the names of mobility classes."),
    k("mode", Decl, "Declares the names of modes a scope may use."),
    k("layer", Decl, "Declares a layer of the world's map."),
    k("graph", Decl, "Declares a graph that routes run over."),
    k("identity", Decl, "Declares the names that identify an owner or a thing."),
    k("level", Decl, "Declares the levels a game's parameters differ by."),
    k("basic", Decl, "Names the binding's basic reads, the ones text queries are built from."),
    k("live", Decl, "Names the basic reads whose values change within a think (a query reading one is cached only per form)."),
    k("size", Decl, "Declares the size class of the sets some reads give, for the queries' cost estimate."),
    k("mechanic", Decl, "Declares a mechanic the game provides, with what it reads and affects."),
    c("reads", Decl, "Names what a mechanic reads."),
    c("affects", Decl, "Names what a mechanic changes."),
    k("trace", Decl, "Declares a trace record for one step of the loop."),
    k("attribute", Decl, "Declares attributes a kind carries, with units."),
    k("removal", Decl, "Declares the ways a state can be removed; in `end removal s on x`, removes it that way."),
    k("effector", Decl, "Declares which kinds of unit act as effectors."),
    k("fact", Decl, "Declares a fact the texts may mark or read."),
    k("resource", Decl, "Declares a spendable resource, its kind, the query of its stock and its worth: every root strategy must declare its spend policy and answer `unspent(R)`."),
    c("stock", Decl, "In `resource R: kind stock q`, the query that gives the resource's stock for a player."),
    c("worth", Decl, "In a `resource` line, the resource's value relative to the binding's other resources (`resource_worth(R)` reads it); elsewhere a core query."),
    c("renewable", Decl, "A resource kind: one with an income, whose unspent stock is lost tempo."),
    c("depletable", Decl, "A resource kind: a finite source worked over time (a mined field), plentiful until it runs out."),
    c("finite", Decl, "A resource kind: a stock with no income whose spending cannot be undone (munitions, fuel, airframes)."),
    k("memory", Decl, "In `memory max n`, sets the largest amount of memory the loop may use."),
    k("proposal", Decl, "In `proposal max n`, sets the largest number of proposals a loop may make."),
    k("precision", Decl, "Declares how many decimals numbers keep."),
    c("perfect", Decl, "Information the player sees completely."),
    // ---------------------------------------------------------------- types, units, shapes
    k("number", Types, "A parameter shape: one number, optionally with a unit."),
    k("list", Types, "A parameter shape: a list of numbers."),
    k("table", Types, "A parameter shape: a table indexed by named kinds."),
    k("curve", Types, "A parameter shape: a function of one unit, interpolated."),
    k("bool", Types, "The type of a condition: true or false."),
    k("ms", Types, "Core unit: milliseconds."),
    k("s", Types, "Core unit: seconds."),
    k("steps", Types, "Core unit: the game's discrete steps; also `time steps`."),
    k("turns", Types, "Core unit: the game's turns; also `time turns`."),
    k("thinks", Types, "Core unit: counts of a loop's thinks."),
    // ---------------------------------------------------------------- ladders and movement
    k("ladder", Ladders, "Lists actions cheapest first, each with the condition for taking it, in place of `do`."),
    k("cap", Ladders, "Limits a ladder's action to a condition; also the upper limit of a state's `modifies`, and of ratios in a binding's `ratio cap`."),
    k("relax", Ladders, "Lets a ladder fall back a rung after a delay (`relax after d`)."),
    k("subset", Ladders, "Lists the core features a game accepts (`actions`, `reads`, `clauses`)."),
    k("movement", Ladders, "Declares how the game realises each movement pattern."),
    c("actions", Ladders, "In `subset actions`, the core actions the game accepts."),
    c("clauses", Ladders, "In `subset clauses`, the core clauses the game accepts."),
    c("standing", Ladders, "A movement realised by a standing order."),
    c("text", Ladders, "A movement realised by a Taclang text."),
    // ---------------------------------------------------------------- assessment
    k("situation", Assessment, "Declares a kind of situation: its sides, anchor, members, places and window."),
    k("metric", Assessment, "Declares a metric with a type and roll-up, or says how the game supports it."),
    k("evaluation", Assessment, "Declares how a kind of situation is scored from weighted terms."),
    c("sides", Assessment, "Names the sides a situation has."),
    c("anchor", Assessment, "Names the kind a situation is anchored on."),
    c("members", Assessment, "Gives the members of a situation."),
    c("places", Assessment, "Gives the places of a situation."),
    c("back", Assessment, "In `window back d ahead d`, how far into the past a situation looks."),
    c("ahead", Assessment, "In `window back d ahead d`, how far into the future a situation looks."),
    c("found", Assessment, "In `found by q`, the query that finds a situation."),
    c("siblings", Assessment, "States whether sibling situations partition or overlap."),
    c("partition", Assessment, "Sibling situations that divide the world without overlap."),
    c("overlap", Assessment, "Sibling situations that may share members; in a band set, the tie rule for overlapping ranges."),
    c("native", Assessment, "A metric the game computes itself."),
    c("reference", Assessment, "A metric computed from other metrics."),
    c("roll", Assessment, "How a metric combines its parts: sum, min, max, ratio_of_sums, recompute, weighted or none."),
    c("recompute", Assessment, "A roll-up that evaluates the metric afresh over the whole."),
    c("ratio_of_sums", Assessment, "A roll-up that divides two sums."),
    c("weighted", Assessment, "A roll-up weighted by an expression; also the weighted kind of confidence."),
    c("needs", Assessment, "Names the metrics another metric needs."),
    c("ratio", Assessment, "Standard metric type: a ratio; in a binding, `ratio cap` sets the largest ratio a reading shows."),
    c("share", Assessment, "Standard metric type: a share of a whole."),
    c("distance", Assessment, "Standard metric type: a distance."),
    c("term", Assessment, "One scored term of an evaluation."),
    c("norm", Assessment, "How an evaluation term is normalised: stakes, parent, log, margin or as_is."),
    c("stakes", Assessment, "A norm that scales a term by what is at stake."),
    c("log", Assessment, "A norm that takes the logarithm of a term."),
    c("as_is", Assessment, "A norm that leaves a term unchanged."),
    c("against", Assessment, "The reference value a margin is measured against."),
    c("taper", Assessment, "Blends one evaluation into another along an expression."),
    // ---------------------------------------------------------------- response tables
    k("bands", Tables, "Declares a band set: one metric reading of a situation cut into named intervals that do not flap."),
    k("responses", Tables, "Declares a response table: a declarative index from a situation kind's bands to standard responses, never a decider."),
    k("policy", Tables, "Declares a ranking policy: considerations over a fixed set of inputs, with inertia and a throttle."),
    k("takes", Tables, "Lets a goal or a rule adopt a response table's candidate as one of its options (`takes T [rows ... | except ...]`); on a task's tactic, `takes free`: its `wants` takes no lower priority's unit."),
    c("cuts", Tables, "In a band set, the band names and their cut points in rising order, alternately (`cuts low | c1 | high`)."),
    c("band", Tables, "In a band set, one named range (`band n: below x`, `at_least x`, `from x to y`)."),
    c("below", Tables, "A band range open below: the readings under its bound."),
    c("at_least", Tables, "A band range open above: the readings at or over its bound."),
    c("narrowest", Tables, "In `overlap narrowest`, overlapping bands are settled by the narrower range."),
    c("exact", Tables, "In `bands B of q(s) : exact`, a key over an enum read, matched by its values with no cuts."),
    c("hysteresis", Tables, "How far past a cut a reading must go before a held band is left (a factor for a ratio)."),
    c("need", Tables, "In `need at least T [confidence c]`, the reading a band set needs; below it the key is `unknown`."),
    c("unknown", Tables, "The reserved band of a reading below its band set's requirement; the held band is kept underneath."),
    c("key", Tables, "In a response table, one column: a key name and the band set it reads."),
    c("row", Tables, "In a response table, one standard response with its key matches, precondition, cost, effects and authority."),
    c("respond", Tables, "In a row, the response: an action or movement pattern, `goal G(...)`, `plan ...` or `escalate ...`."),
    c("is", Tables, "In a row's key match, the band (`k is b`), a don't-care (`k is any`) or `k is unknown`."),
    c("becomes", Tables, "In a row's `effect m becomes E within d`, the reading of the metric expected after the response."),
    c("complete", Tables, "Marks a response table whose every cell of its keys' bands must be covered (a warning otherwise)."),
    c("rank", Tables, "In `rank by default | P`, how a table orders its candidates: the default tuple or a policy."),
    c("edge", Tables, "In a policy, the fit of a reading at its band's cut (default one half)."),
    c("most", Tables, "In a policy's `at most k at once`, the throttle: candidates adopted per think."),
    c("rows", Tables, "In `takes T rows r, ...`, the only rows of the table the form takes; `rows A..B` before a form, or `rows A..B:` before an arm, writes it once for each of the numbers A to B, with `#` as the number."),
    c("except", Tables, "In `takes T except r, ...`, the rows of the table the form leaves out; in a tactic's `soft except L, ...`, the loops that take a soft member only as a held one."),
    // ---------------------------------------------------------------- production queues
    k("queue", Queues, "Starts a queue action (`queue add`, `remove`, `sort`, `clear` at a producer), or a binding's queue declaration."),
    c("remove", Queues, "In `queue remove K at P`, takes the entries of K that forms ranked after this one hold out of P's queue."),
    c("sort", Queues, "In `queue sort at P by K`, puts this form's own entries of K first among its entries at P."),
    c("len", Queues, "In a binding's queue declaration, how many entries a queue holds."),
    c("feed", Queues, "In a binding's queue declaration, how many of a queue's first entries the producer is told to make."),
    c("replaces", Queues, "In a binding's queue declaration, the exclusive claim that forms adding entries no longer take."),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::FormKind;
    use std::collections::BTreeSet;

    /// The plain words (letters, digits, `_`) that stand alone as string literals in `text`, outside comments.
    fn literals(text: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for line in text.lines() {
            let chars: Vec<char> = line.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                match chars[i] {
                    '/' if chars.get(i + 1) == Some(&'/') => break,
                    '\'' if chars.get(i + 2) == Some(&'\'') => i += 3,
                    '"' => {
                        let mut j = i + 1;
                        let mut s = String::new();
                        while j < chars.len() && chars[j] != '"' {
                            if chars[j] == '\\' {
                                j += 1;
                            }
                            if let Some(ch) = chars.get(j) {
                                s.push(*ch);
                            }
                            j += 1;
                        }
                        let word = !s.is_empty()
                            && s.chars()
                                .next()
                                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
                            && s.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
                        if word {
                            out.insert(s);
                        }
                        i = j + 1;
                    }
                    _ => i += 1,
                }
            }
        }
        out
    }

    fn parser_words() -> BTreeSet<String> {
        let mut w = literals(include_str!("parse.rs"));
        w.extend(literals(include_str!("lex.rs")));
        // (A form's word is read by `FormKind::of`.)
        let forms = KEYWORDS.iter().filter(|k| FormKind::of(k.word).is_some());
        w.extend(forms.map(|k| k.word.to_string()));
        w
    }

    #[test]
    fn every_word_the_parser_recognises_has_a_row_and_a_sentence() {
        let table: BTreeSet<&str> = KEYWORDS.iter().map(|k| k.word).collect();
        let missing: Vec<String> = parser_words()
            .into_iter()
            .filter(|w| !table.contains(w.as_str()) && !NOT_KEYWORDS.contains(&w.as_str()))
            .collect();
        assert!(missing.is_empty(), "words in parse.rs or lex.rs with no row in keywords.rs (add the keyword, or list it in NOT_KEYWORDS): {missing:?}");
    }

    #[test]
    fn every_row_names_a_word_the_parser_recognises() {
        let words = parser_words();
        let stale: Vec<&str> = KEYWORDS
            .iter()
            .map(|k| k.word)
            .filter(|w| !words.contains(*w))
            .collect();
        assert!(
            stale.is_empty(),
            "rows of keywords.rs the parser does not recognise: {stale:?}"
        );
        let listed: Vec<&&str> = NOT_KEYWORDS
            .iter()
            .filter(|w| KEYWORDS.iter().any(|k| k.word == **w))
            .collect();
        assert!(
            listed.is_empty(),
            "a word is both a keyword and in NOT_KEYWORDS: {listed:?}"
        );
    }

    #[test]
    fn the_table_has_one_row_per_word_and_a_sentence_for_each() {
        let mut seen = BTreeSet::new();
        for k in KEYWORDS {
            assert!(seen.insert(k.word), "`{}` appears twice", k.word);
            assert!(
                k.text.ends_with('.') && k.text.len() > 12,
                "`{}` needs one sentence",
                k.word
            );
            assert_eq!(
                k.text.replace("...", "").matches(". ").count(),
                0,
                "`{}`: one sentence only",
                k.word
            );
        }
        for g in Group::ALL {
            assert!(
                KEYWORDS.iter().any(|k| k.group == g),
                "no keyword in {}",
                g.name()
            );
        }
    }
}
