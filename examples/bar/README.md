# Taclang plays Beyond All Reason

[Beyond All Reason](https://www.beyondallreason.info/) (BAR) is an open-source real-time strategy game. This folder holds everything that lets
Taclang texts play it: the host, the bridge into the game, a small starter AI, and a full AI that plays against BARb, the AI that comes with the
game. No language model runs during a match: the texts decide, and afterwards every order can be traced back to the rule that gave it.

This is not a project of the Beyond All Reason team.

## What you need

- Windows 10/11 or Linux, 64 bit, on an Intel or AMD processor
- Rust 1.85 or newer with its linker (on Windows Visual Studio's C++ build tools, which Rust's installer offers; on Linux `gcc`), Python 3.11 or
  newer, git, and an internet connection
- for a match: 7-Zip to unpack the engine (Windows 11 can do without), about 4 GB of free disk and 6 GB of free memory
- to watch a match: a graphics card that runs the game

On Windows write `py` where the commands say `python3`.

## The first hour

**1. Build the host and check the texts.** This needs no game.

```sh
git clone https://github.com/taclang/taclang
cd taclang
cargo build --release --manifest-path examples/bar/host/Cargo.toml
python3 examples/bar/play.py check
```

It ends with `check passed`. The warnings before it are normal: they name rules that cost much computing time.

**2. Fetch the game** (about 2.3 GB, from the servers of the engine and the game). The bridge needs one exact version of the game, so this version
goes into a folder of its own. A BAR you have installed is neither used nor changed. If a download breaks off, run the command again; it goes on
where it stopped.

```sh
python3 examples/bar/play.py setup --dir ~/taclang-bar
```

The script remembers the folder; the commands below find it by themselves.

**3. Play a match**, our AI against BARb at its "hard" level (the BARb that BAR itself ships with this engine), without a window:

```sh
python3 examples/bar/play.py match
```

Every 20 seconds it prints a line, and at the end who won and when, and where the replay and the trace lie:

```text
match: ai_barb against BARb hard on Red Comet Remake 1.8, our side west, seed 1
  game 5:12 | our units 40 | enemy units in sight 0, remembered 3
  ...
result: our AI won, at game time 23:08 (wall time 7:00)
```

A match takes a few minutes, a long one half an hour; each leaves 150 to 250 MB in the folder. Ctrl+C stops it.

`--map red-comet|pinch-point`, `--profile hard|hard_aggressive`, `--side west|east` and `--seed N` choose another match. The same seed does not
repeat a match exactly, because BARb has a random seed of its own. The game runs at most 10 times as fast as normal: when it runs faster, our
AI's orders reach it late, and the AI plays worse than it can (`--speed N` changes the limit).

**4. Watch it** in the game's own window:

```sh
python3 examples/bar/play.py watch
```

**5. Ask why.** Beside the replay lies the match's trace, one line for each think. It names the rule behind every order, the best candidates a goal
had with their scores, and what was refused and why. [host/README.md](host/README.md) describes its fields.
To see the values a rule or goal read as well, name it: `python3 examples/bar/play.py match --log-inputs first_factory`
plays a new match and adds to its trace what the full AI's rule for the commander's first factory read (several names go with commas).

**6. Change something.** Begin with the starter AI: change a number in its parameters (for example `wave_size` in
`examples/bar/host/v0/params.toml`: how many units gather before an attack), check it and let it play.

```sh
python3 examples/bar/play.py check --ai examples/bar/host/v0
python3 examples/bar/play.py match --ai examples/bar/host/v0
```

[docs/GETTING_STARTED.md](../../docs/GETTING_STARTED.md) goes through its texts step by step.

## Play against it

You can also play against the full TACLANG AI yourself, 1 vs 1, on a server we run.

**Address `82.165.61.252`, port `8452`.** You join from the command line, not from BAR's lobby. BAR must be installed and started at least once. The
lines below fetch the exact version of the game the server runs, and its two maps, into your BAR; the last line starts the game and connects.

**The server has two slots: two matches at the same time, whatever the maps.** The port decides the map, and each port takes one match:

- `8452`, `8453`: Red Comet
- `8456`, `8457`: Pinch Point

**If you would rather not paste lines:** [play-taclang.cmd](play-taclang.cmd) for Windows and [play-taclang.sh](play-taclang.sh) for Linux do the same,
ask for the map, fetch only what you lack, and join the first room that is free, on your map if there is one. Open the file on GitHub, save it with the button "Download raw file", and start it: on
Windows with a double-click, on Linux with `sh play-taclang.sh`. Windows shows a warning before it starts a file from the internet; this one is plain text, so you can read it first.

By hand:

Windows: press the Windows key, type `cmd`, press Enter and paste:

```bat
cd /d "%LOCALAPPDATA%\Programs\Beyond-All-Reason\data"
set PRD_RAPID_USE_STREAMER=false
set PRD_RAPID_REPO_MASTER=https://repos-cdn.beyondallreason.dev/repos.gz
set PRD_HTTP_SEARCH_URL=https://files-cdn.beyondallreason.dev/find
engine\recoil_2026.09.03\pr-downloader.exe --filesystem-writepath . --download-game "Beyond All Reason test-32368-452d1d6" --download-map "Red Comet Remake 1.8" --download-map "Pinch Point 1.03"
engine\recoil_2026.09.03\spring.exe --isolation --write-dir "%CD%" spring://Guest:taclang_open@82.165.61.252:8452
```

Linux, in a terminal:

```sh
cd ~/.local/state/Beyond\ All\ Reason    # or ~/Documents/Beyond\ All\ Reason
export PRD_RAPID_USE_STREAMER=false PRD_RAPID_REPO_MASTER=https://repos-cdn.beyondallreason.dev/repos.gz PRD_HTTP_SEARCH_URL=https://files-cdn.beyondallreason.dev/find
engine/recoil_2026.09.03/pr-downloader --filesystem-writepath . --download-game "Beyond All Reason test-32368-452d1d6" --download-map "Red Comet Remake 1.8" --download-map "Pinch Point 1.03"
engine/recoil_2026.09.03/spring --isolation --write-dir "$PWD" spring://Guest:taclang_open@82.165.61.252:8452
```

- The number at the end of the last line is the port: change it for the other map.
- If BAR is installed elsewhere, put the path of its `data` folder into the first line.
- The next time the first and the last line are enough.
- The match starts by itself when both sides have loaded, at normal speed. You play Armada, from a fixed start position.
- A match cannot be paused.
- If BAR closes with "server requested quit or rejected connection", somebody else is playing on that port, or both slots are taken: try the map's
  other port once. If that one refuses you too, both slots are most likely taken: try again later.
- If the server does not answer at all, it is switched off or not reachable, or you have tried too often in a short time: then it ignores you for a
  minute. Trying every few seconds does not help, because a room opens when a match ends.
- If your connection breaks, wait 20 seconds and enter the last line again within 3 minutes, a second time if BAR closes. Your seat is kept for you.
- If BAR has no folder `engine/recoil_2026.09.03`, start BAR once so that it updates itself. If it is still missing, BAR has moved on to a newer
  engine and our server has not yet.
- The replay of your match is kept, to potentially improve the Taclang AI.
- Your IP address is not kept: it stands only in the server's memory and is gone within a day.

**This server is not guaranteed to work.** It will not run for ever, and it can be down at any time without notice. 

## How strong it is

It consistently beats BARb hard and hard_aggressive on Red Comet and Pinch Point.
It can play against Cortex and Legion but 99% of its games were against Armada.

**What it cannot do:**

- It was tuned on two maps, Red Comet and Pinch Point, always as Armada. It can play other maps than Red Comet and Pinch Point but it is not guaranteed to work properly there.
- It plays 1 vs 1. Other modes are not tested.
- It was improved by playing against BARb, so it knows BARb's habits better than a human player's.

## How it began

The full AI is not our own invention from the first line. It began as a conversion of BARb into Taclang; that copy was weaker than BARb itself. From
there it was improved in many steps, each by a language model that analysed games and changed the texts, with a person who watched games, said what
was wrong and decided what was kept. [ai_barb/README.md](ai_barb/README.md) tells more. The starter AI holds nothing of BARb.

## What lies where

| | What | Licence |
|---|---|---|
| [host/](host/) | the program that plays: it reads the texts, asks the game for its state and sends the orders | MIT OR Apache-2.0; tables made from the game's data: GPL-2.0-or-later |
| [host/ingame/](host/ingame/) | the bridge, a part that runs inside the game | GPL-2.0-or-later |
| [host/v0/](host/v0/) | the starter AI, about 450 lines, for reading and trying | MIT OR Apache-2.0 |
| [ai_barb/](ai_barb/) | the full AI | GPL-2.0-only |
| [play-taclang.cmd](play-taclang.cmd), [play-taclang.sh](play-taclang.sh) | start files for playing against our server, Windows and Linux | MIT OR Apache-2.0 |
| [play.py](play.py) | the script for check, setup, match and watch | MIT OR Apache-2.0 |

A host you build contains the tables made from the game's data and is therefore, as a whole, under the GPL. The language's crate alone is not.
We offer no built programs; you build them yourself.
