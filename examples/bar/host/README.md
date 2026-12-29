# The Taclang host for Beyond All Reason

The host is a Rust program that plays one team of a game of Beyond All Reason (BAR, an open-source real-time strategy
game) with texts written in Taclang. It was made for the game version **test-32368-452d1d6** on the engine
**2026.09.03**. Another game version may rename, add or remove units, and then the tables in `data/` no longer fit.

## The parts

```text
  +----------------------+        JSON lines over a         +----------------------+        read at start
  | the game (engine)    |     local TCP connection         | the host (this       | <---- the texts (*.tacl)
  |                      | <------------------------------> |  folder, `bar`)      | <---- the parameters (*.toml)
  |  bridge widget       |   hello, state, micro, events    |                      |
  |  (ingame/)           |   orders, config, log            |  binding (bar.tacl)  | ----> the decision trace
  +----------------------+                                  +----------------------+
                                                                      |
                                                            the language (crate `taclang`)
```

- **The bridge** is a widget inside the game (`ingame/`). It sends what its player can see and gives the host's orders
  to the game. `PROTOCOL.md` describes every message.
- **The host** keeps a model of the game from those messages, runs the texts once per state message ("a think") and
  answers with orders.
- **The texts** are the AI: rules, goals, tactics and loops in Taclang, with a parameter file for every number in them.
  They are read when the host starts and are not built into the program. `v0/` is a small starter AI.

The host listens on `127.0.0.1:PORT`, takes one connection from the bridge and exits when the bridge closes it. In
lockstep the game waits for the orders of each think, otherwise it runs on. The game's start script decides which
(`taclang_lockstep`, see `PROTOCOL.md`).

## Build and test

Rust 1.85 or newer. From the repository's root:

```sh
cargo build --release --manifest-path examples/bar/host/Cargo.toml
cargo test --manifest-path examples/bar/host/Cargo.toml --bin bar
```

The program is named `bar`. The tests need no game: they run on recorded and hand-made bridge messages, and some compare
the bridge's source with the host.

The build leaves it at `examples/bar/host/target/release/bar` (on Windows `bar.exe`); the commands below write `bar` for it.

To check an AI's texts without the game:

```sh
bar --check --texts examples/bar/host/v0 --params examples/bar/host/v0/params.toml
```

To play, start the host and then the game with the bridge installed:

```sh
bar --port 7801 --texts examples/bar/host/v0 --params examples/bar/host/v0/params.toml --trace trace.jsonl --lockstep
```

`examples/bar/play.py` does both, and also fetches the engine, the game and a map.

## Command-line options

`--port`, `--texts` and `--params` are needed to play; `--check` needs `--texts` and `--params`.

| Option | Meaning |
| --- | --- |
| `--port P` | the local port the host listens on |
| `--texts DIR` | the folder of the AI's texts (`*.tacl`) |
| `--params FILE` | the parameter file (`*.toml`) |
| `--check` | read and check the texts, print the checker's findings and exit |
| `--trace FILE.jsonl` | write the decision trace |
| `--lockstep` | says that the game waits for each think's orders; the start script decides it, and the host warns where the two differ |
| `--name NAME` | the player's name, written into the trace's header and the game's log (default: the name of the texts' folder) |
| `--log-level error\|warn\|info\|debug` | how much the host prints (default `info`) |
| `--record FILE.jsonl` | write every message from the bridge as it came; a replay feeds them to a host again |
| `--counters FILE.toml` | a counter table that replaces `data/counters.toml` |
| `--trace-values NAME[,NAME...]` | the values of these defines and queries on every think's line |
| `--log-inputs all\|NAME[:fired][,NAME...]` | log what the named forms read (`:fired`: only when they fired) |
| `--log-inputs-max N`, `--log-inputs-depth D` | the limits of that log |
| `--building-memory until_seen_gone\|timed` | an enemy building once seen is forgotten when its place is seen without it, or `host.building_memory_s` after it was last seen (default `timed`) |
| `--unit-memory until_seen_gone\|timed` | the same for enemy units (`host.memory_s`; default `timed`) |
| `--widgets-off all\|NAME[,NAME...]` | game widgets the bridge turns off besides its own list |
| `--quiet-thinks N` | the first N full thinks decide nothing (for test cases) |
| `--seed N` | the seed of the texts' random draws (default: `host.seed`, else 0) |
| `--compat 0.21` | read texts written in the older 0.21 form |
| `--explain FILE.json` | in a replay, answer why a rule or goal did not act; goes with `--lockstep` |
| `--forms OUT`, `--forms-map MAP` | with `--check`: write the forms out as text, to compare two loads |
| `--decide-threads N` | threads that evaluate the decide phase (default 5; the decisions are the same) |
| `--serve`, `--serve-idle S` | stay running for tests: load the texts once, one session per connection; end after S seconds without one (default 600) |
| `--edit-live`, `--edit-log FILE`, `--edits FILE` | change the texts during a game (see below) |
| `--model ADDR` and the `--model-...` options | connect a language model that plays live (see below) |

## Which file does what

| File | What it does |
| --- | --- |
| `main.rs` | the program: the options, the connection, the loop over the messages, the trace file |
| `protocol.rs` | reads and writes the bridge's messages |
| `world.rs` | the host's model of the game, kept from message to message |
| `binding.rs` | answers the texts' queries from the world; the list of commands the texts may give |
| `runtime.rs` | loads and compiles the texts, runs the loops and one think per state |
| `owners.rs` | one owner per unit, one arbiter for all kinds of owners |
| `insts.rs` | loops that run one instance per element of a set |
| `board.rs` | requests and offers passed between loops |
| `tasks.rs` | the store of the running tasks |
| `tasks_alloc.rs` | gives tasks the units they want |
| `tasks_squads.rs` | squads that act as tasks |
| `squads.rs` | groups of units the texts keep |
| `counters.rs` | the counter table: which units answer which |
| `kinds.rs` | the names of unit kinds, groups, roles and capabilities |
| `water.rs` | facts about water for messages without them: which movement classes dive, how far each type's sonar reaches |
| `terrain.rs` | the map's cells: reach by movement class, lines of fire, the arc of a shell |
| `front.rs` | a grid that says which ground is ours |
| `deadzone.rs` | a grid of the ground under the enemy's long-range fire |
| `paths.rs` | the cheapest way between two points, with danger as cost |
| `shadow.rs` | the next step of a unit that must not be met, such as a spy |
| `planes.rs` | the places only a plane brings a constructor to |
| `seen.rs` | when each place was last seen |
| `focus.rs` | which of our units fire at which target |
| `model.rs` | the link to a language model |
| `edits.rs` | changes of the texts during a game |
| `explain.rs` | the answers to `--explain` |
| `tests.rs`, `*_tests.rs` | the tests, named after what they test |

Data and texts beside the code:

| File or folder | What it holds |
| --- | --- |
| `bar.tacl`, `kinds.tacl`, `taxonomy.tacl` | the binding and its unit names and classes (built in) |
| `spend.tacl`, `owners.tacl`, `handover.tacl`, `tasks.tacl` | further parts of the binding (built in) |
| `data/` | tables about units and water (built in) |
| `micro/`, `squad/` | rule sets for the control of single units and squads, with their parameters |
| `v0/` | the starter AI |
| `ingame/` | the bridge and the other parts that run inside the game |
| `testdata/` | what the tests read |

## The binding

A Taclang text cannot see the game by itself. The binding declares what it may see and do: the kinds of things, the
queries (`own(...)`, `enemies_near(...)`), the commands (`move_to`, `build`, `attack`) and the events. The words are
described where they are declared, in `bar.tacl`; unit names and classes are in `kinds.tacl` and `taxonomy.tacl`. The
code that answers them is `binding.rs`.

## The decision trace

`--trace` writes one JSON object per line. The field `t` says what a line is.

- `header` (first line): the host's and the language's version, the texts with their hash, the parameter file, the
  forms and loops, the checker's warnings, the counter table, the enum values and the options that were set.
- `think` (one per state): the frame and game time, resources, unit and enemy counts, the loops and events, what each form
  decided (`decisions`: its `outcome` is `fired`, `held` or `refused`, with the reason), the orders given (`orders`) and refused (`rejected`), the marks set; where present, the
  assessment, spending, task allocation and traced values, and the time the think took. An order names its command
  (`cmd`), its unit, its place or target, and the `rule` and `loop` that gave it. The commands `micro_note` and
  `micro_trade` are the host's own notes and never reach the game.
- `micro`: the thinks between two states together: their orders, their events and the time they took.
- `inputs`: what a logged form read (`--log-inputs`).
- `handover`: a unit passed from one owner to another, and why.
- `handoff`, `model`, `edit`: an event of a loop that runs per element; a model's turns and orders; an edit of the
  texts.
- `hello`, `config`, `terrain`, `end`, `stats` and others: single events of the run.

To find out why the AI did something, look up the think, then the order, then the decision of the same `rule`; the
values the form read stand in the trace only with `--log-inputs`. If the texts have no form of that name, it is a
twin: `com_X` is the copy of the form `X` that its clause `twin com(...)` makes for the commander.

## A language model that plays live

The host can let a language model steer the texts while a game runs: `--model ADDR` connects to a runner on a local
address, which gets a digest of what the player sees and may set parameters for a time (`model.rs`). `--model-live`
lets it also give orders to groups, and `--edit-live` lets it change the texts (`edits.rs`).

None of this runs unless its option is given, and the starter AI uses none of it.

## Licences

- The language and the host's own code: **MIT OR Apache-2.0**, at your choice.
- The tables made from the game's unit files (`kinds.tacl`, `taxonomy.tacl`, `data/kinds.toml`, `data/water.toml`,
  `data/nukes.toml`, `data/arcs.toml`, `data/counters.toml`): **GPL-2.0-or-later**. Each says so in its first lines.
- The parts that run inside the game (`ingame/`): **GPL-2.0-or-later**, with their own `COPYING`.

A program built from this folder contains files under the GPL and is therefore, as a whole, under the GPL. The
language's crate alone is not.
