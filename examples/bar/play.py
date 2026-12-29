#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Play our Taclang AI against BARb, the AI built into Beyond All Reason (BAR), on your own machine.

Build the host first, then run the commands from the repository's root (on Windows write `py` for `python3`):

    cargo build --release --manifest-path examples/bar/host/Cargo.toml

    python3 examples/bar/play.py check [--ai DIR] [--full]
        Loads an AI's texts with the host and reports faults. Needs no game. The default AI is ai_barb;
        the small starter AI is `--ai host/v0`.

    python3 examples/bar/play.py setup --dir DIR
        Fetches the engine, the exact game version and two maps into DIR (about 2.3 GB) and installs the bridge
        there. A second call goes on where the first stopped. Your own BAR, if you have one, is not touched.

    python3 examples/bar/play.py match [--map red-comet|pinch-point] [--profile hard|hard_aggressive]
                [--side west|east] [--speed N] [--seed N] [--time-limit MIN] [--ai DIR] [--port N]
                [--log-inputs NAME[,NAME...]]
        One match without a window: the AI against BARb, both playing Armada. Prints who won and when, and where
        the replay and the trace lie. Ctrl+C stops it. --log-inputs writes into the trace what the named rules and
        goals read.

    python3 examples/bar/play.py watch [REPLAY] [--print]
        Opens the last match's replay (or REPLAY) in the game's own window. --print only shows the command.

Needed: 64-bit x86 Windows or Linux, Python 3.11, and for setup 7-Zip (Windows 11 can do with its own tar).
`--host-exe FILE` names a host that lies somewhere else than cargo's usual output.
"""

import sys

if sys.version_info < (3, 11):
    sys.exit("play.py needs Python 3.11 or newer; this is Python %d.%d." % sys.version_info[:2])

import argparse
import hashlib
import json
import os
import platform
import re
import shlex
import shutil
import signal
import socket
import subprocess
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
INGAME = HERE / "host" / "ingame"
REMEMBER = HERE / "play_dir.txt"  # the folder of the last setup
MARKER = "play-setup-folder.txt"  # marks a folder that setup made, so that it never writes into another one

ENGINE_VERSION = "2026.09.03"
ENGINE_URL = "https://github.com/beyond-all-reason/RecoilEngine/releases/download/" + ENGINE_VERSION + "/"
ENGINES = {
    "Windows": {
        "archive": "recoil_" + ENGINE_VERSION + "_amd64-windows.7z",
        "sha256": "168e793b5f336880502829d0954f33059de4b8cba707d540dedb72da963f9998",
        "bytes": 24253489,
        "headless": "spring-headless.exe",
        "window": "spring.exe",
        "downloader": "pr-downloader.exe",
    },
    "Linux": {
        "archive": "recoil_" + ENGINE_VERSION + "_amd64-linux.7z",
        "sha256": "f4323cce98b522047f38019974ac4d6ee57df4c8ed1ef3a406f7b8a99813a205",
        "bytes": 33025734,
        "headless": "spring-headless",
        "window": "spring",
        "downloader": "pr-downloader",
    },
}

GAME = "Beyond All Reason test-32368-452d1d6"  # the exact version the bridge was made for, never "the newest"
GAME_PACKAGE = "06fe12715583d9b4d0c4537b04ea46f3"  # its package index, data/packages/<this>.sdp
GAME_BYTES = 2_000_000_000
# `places` are the two start places of a 1-on-1. Red Comet's are the map's own first two (team 0 gets the first),
# Pinch Point's are chosen in the start script. West is the place with the smaller x.
MAPS = {
    "red-comet": {"name": "Red Comet Remake 1.8", "bytes": 36616210, "places": ((1048, 3536), (5064, 479)),
                  "set_places": False},
    "pinch-point": {"name": "Pinch Point 1.03", "bytes": 176829842, "places": ((1785, 1940), (14580, 8300)),
                    "set_places": True},
}
SERVERS = {  # the game's official download servers, as its own launcher names them
    "PRD_RAPID_REPO_MASTER": "https://repos-cdn.beyondallreason.dev/repos.gz",
    "PRD_HTTP_SEARCH_URL": "https://files-cdn.beyondallreason.dev/find",
    "PRD_RAPID_USE_STREAMER": "false",
}
PROFILES = ("hard", "hard_aggressive")
# What the texts of ai_barb are written for: an enemy stays remembered until its place is seen without it, and the
# game's widgets that give a player's units orders by themselves are off.
AI_OPTIONS = ["--building-memory", "until_seen_gone", "--unit-memory", "until_seen_gone", "--widgets-off", "all"]
FRAMES_PER_SECOND = 30
BUILD_COMMAND = "cargo build --release --manifest-path examples/bar/host/Cargo.toml"
PROGRESS_EVERY_S = 20
STALL_S = 900  # a game that sends nothing for this long is stopped


class Problem(Exception):
    """A message for the person at the keyboard."""


def say(text):
    print(text, flush=True)


def size_text(n):
    return "%.1f GB" % (n / 1e9) if n >= 1e9 else "%.0f MB" % (n / 1e6)


def clock(frame):
    seconds = int(frame) // FRAMES_PER_SECOND
    return "%d:%02d" % (seconds // 60, seconds % 60)


# --- the parts that have to be there ------------------------------------------------------------------------------


def engine_for(system=None, machine=None):
    system = system or platform.system()
    machine = machine or platform.machine()
    if system not in ENGINES or machine.lower() not in ("amd64", "x86_64", "x64"):
        raise Problem("only 64-bit x86 Windows and Linux are supported; this is %s on %s." % (system, machine))
    return ENGINES[system]


def engine_dir(root):
    return root / ("engine-" + ENGINE_VERSION)


def engine_command(root, program, *rest):
    """The command line of the engine `program` ("headless" or "window"), kept inside the setup folder."""
    return [str(engine_dir(root) / engine_for()[program]), "--isolation", "--isolation-dir", str(engine_dir(root)),
            "--write-dir", str(root / "data"), *map(str, rest)]


def engine_env():
    """The environment for the engine: a game folder named by the user's shell is not mixed in."""
    return {k: v for k, v in os.environ.items() if k not in ("SPRING_DATADIR", "SPRING_WRITEDIR")}


def map_file(root, key):
    return root / "data" / "maps" / (MAPS[key]["name"].lower().replace(" ", "_") + ".sd7")


def fetched_mark(root, thing):
    """The file that says a download ran to its end."""
    return root / "fetched" / (re.sub(r"[^A-Za-z0-9.-]+", "-", thing) + ".ok")


def engine_there(root):
    return (engine_dir(root) / engine_for()["headless"]).is_file()


def game_there(root):
    return (root / "data" / "packages" / (GAME_PACKAGE + ".sdp")).is_file() and fetched_mark(root, GAME).is_file()


def map_there(root, key):
    return map_file(root, key).is_file() and fetched_mark(root, MAPS[key]["name"]).is_file()


def read_modinfo(path):
    """Name, version and the game it depends on, from the bridge's modinfo.lua."""
    text = path.read_text(encoding="utf-8")
    name = re.search(r'^\s*name\s*=\s*"([^"]+)"', text, re.M)
    version = re.search(r'^\s*version\s*=\s*"([^"]+)"', text, re.M)
    depend = re.search(r'depend\s*=\s*\{\s*"([^"]+)"', text)
    if not (name and version and depend):
        raise Problem("%s is not a bridge description this script can read." % path)
    return name[1], version[1], depend[1]


def bridge():
    """(the game name the start script uses, the folder name inside data/games)."""
    info = INGAME / "modinfo.lua"
    if not info.is_file():
        raise Problem("the bridge is missing: %s" % INGAME)
    name, version, depend = read_modinfo(info)
    if depend != GAME:
        raise Problem("the bridge in %s is made for '%s', but this script fetches '%s'." % (INGAME, depend, GAME))
    return "%s %s" % (name, version), "%s_%s.sdd" % (name.lower().replace(" ", "_"), version)


def missing_parts(root, map_key):
    """What a match on this map lacks in the setup folder."""
    missing = []
    if not engine_there(root):
        missing.append("the engine")
    if not game_there(root):
        missing.append("the game")
    if not map_there(root, map_key):
        missing.append("the map %s" % MAPS[map_key]["name"])
    if not (root / "data" / "games" / bridge()[1] / "modinfo.lua").is_file():
        missing.append("the bridge")
    return missing


def setup_root(given):
    """The setup folder: the one named, else the one the last setup remembered."""
    if given:
        return Path(given).expanduser().resolve()
    if REMEMBER.is_file():
        return Path(REMEMBER.read_text(encoding="utf-8").strip())
    raise Problem("there is no setup yet. Run first:  play.py setup --dir FOLDER")


def find_host(given=None):
    name = "bar.exe" if os.name == "nt" else "bar"
    if given:
        places = [Path(given).expanduser()]
    else:
        target = os.environ.get("CARGO_TARGET_DIR")
        places = [Path(target) / "release" / name] if target else []
        places.append(HERE / "host" / "target" / "release" / name)
    for place in places:
        if place.is_file():
            return place.resolve()
    raise Problem("the host is not built (looked for %s).\nBuild it from the repository's root:  %s\n"
                  "or name it with --host-exe FILE." % (places[-1], BUILD_COMMAND))


def resolve_ai(given=None):
    """(folder, texts, params, full): `full` is true for an AI laid out as ai_barb (texts in texts/), which runs with
    AI_OPTIONS; the flat starter AI runs without them."""
    folder = Path(given).expanduser() if given else HERE / "ai_barb"
    if not folder.is_absolute() and not folder.is_dir():
        folder = HERE / folder
    folder = folder.resolve()
    full = (folder / "texts").is_dir()
    texts = folder / "texts" if full else folder
    params = folder / "params.toml"
    if not params.is_file() or not any(texts.glob("*.tacl")):
        raise Problem("%s holds no AI (it needs params.toml and .tacl texts, in it or in texts/)." % folder)
    return folder, texts, params, full


# --- setup --------------------------------------------------------------------------------------------------------


def unpackers():
    """The programs that can unpack a .7z file, as (name, command start, option for the target folder)."""
    found = []
    for name in ("7z", "7za", "7zz"):
        path = shutil.which(name)
        if not path and os.name == "nt":
            installed = Path(os.environ.get("ProgramFiles", "")) / "7-Zip" / (name + ".exe")
            path = str(installed) if installed.is_file() else None
        if path:
            found.append((name, [path, "x", "-y"], "-o{}"))
    if os.name == "nt":
        tar = Path(os.environ.get("SystemRoot", "")) / "System32" / "tar.exe"
        if tar.is_file():
            found.append(("tar", [str(tar), "-xf"], "-C"))
    elif shutil.which("bsdtar"):
        found.append(("bsdtar", [shutil.which("bsdtar"), "-xf"], "-C"))
    return found


NO_UNPACKER = ("nothing here can unpack the engine's .7z file. Install 7-Zip, then run setup again: on Windows from "
               "7-zip.org; on Debian or Ubuntu `sudo apt install 7zip` (or p7zip-full); on Fedora `sudo dnf install "
               "p7zip p7zip-plugins`.")


def unpack(archive, target):
    for name, command, into in unpackers():
        if target.exists():
            shutil.rmtree(target)
        target.mkdir(parents=True)
        where = [into.format(target)] if "{}" in into else [into, str(target)]
        done = subprocess.run(command + [str(archive)] + where, capture_output=True)
        if done.returncode == 0:
            say("  unpacked with %s" % name)
            return
        say("  %s could not unpack it" % name)
    raise Problem(NO_UNPACKER)


def download(url, target, sha256):
    """Fetches url into target and checks it; a file already there with the right checksum is kept."""
    if target.is_file() and hashlib.sha256(target.read_bytes()).hexdigest() == sha256:
        return
    target.parent.mkdir(parents=True, exist_ok=True)
    part = target.with_name(target.name + ".part")
    digest = hashlib.sha256()
    request = urllib.request.Request(url, headers={"User-Agent": "taclang-bar-play"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response, open(part, "wb") as out:
            for chunk in iter(lambda: response.read(1 << 20), b""):
                out.write(chunk)
                digest.update(chunk)
    except OSError as e:
        raise Problem("download failed: %s\n  from %s\nRun setup again; it goes on from here." % (e, url))
    if digest.hexdigest() != sha256:
        part.unlink()
        raise Problem("download failed: %s did not have the expected SHA-256; the file was removed." % url)
    part.replace(target)


def fetch_engine(root, engine):
    target = engine_dir(root)
    if engine_there(root):
        say("engine: already there")
        return
    if not unpackers():
        raise Problem(NO_UNPACKER)
    say("engine: downloading %s" % engine["archive"])
    archive = root / "downloads" / engine["archive"]
    download(ENGINE_URL + engine["archive"], archive, engine["sha256"])
    fresh = root / ("engine-" + ENGINE_VERSION + ".new")
    unpack(archive, fresh)
    for key in ("headless", "window", "downloader"):
        program = fresh / engine[key]
        if not program.is_file():
            raise Problem("the engine's archive lacks %s." % engine[key])
        if os.name != "nt":
            program.chmod(program.stat().st_mode | 0o755)
    if target.exists():
        shutil.rmtree(target)
    fresh.rename(target)
    archive.unlink()


def fetch_content(root, engine, kind, name):
    """Runs the engine's pr-downloader for one game or map by its exact name."""
    log_path = root / "logs" / ("download-%s.log" % re.sub(r"[^A-Za-z0-9.-]+", "-", name))
    log_path.parent.mkdir(parents=True, exist_ok=True)
    command = [str(engine_dir(root) / engine["downloader"]), "--filesystem-writepath", str(root / "data"),
               "--download-" + kind, name]
    env = dict(os.environ, **SERVERS)
    errors, pending, shown = [], b"", 0.0
    with open(log_path, "wb") as log:
        process = subprocess.Popen(command, cwd=str(root), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        try:
            for chunk in iter(lambda: process.stdout.read1(65536), b""):
                log.write(chunk)
                *lines, pending = re.split(rb"[\r\n]", pending + chunk)
                for raw in lines:
                    line = raw.decode("utf-8", "replace")
                    progress = re.search(r"\[Progress\]\s+(\d+)%.*?(\d+)/(\d+)", line)
                    if progress and int(progress[3]) > 10_000_000 and time.time() - shown >= 10:
                        shown = time.time()
                        say("  %s %%" % progress[1])
                    if line.startswith("[Error]"):
                        errors.append(line[:200])
            process.wait()
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    if process.returncode != 0:
        raise Problem("download failed: the game's server did not give '%s'.\n%s\nFull output: %s\n"
                      "Run setup again; it goes on from here." % (name, "\n".join(errors[-3:]), log_path))


def folder_bytes(folder):
    return sum(os.path.getsize(os.path.join(top, name)) for top, _folders, names in os.walk(folder) for name in names)


def install_bridge(root):
    game, folder = bridge()
    target = root / "data" / "games" / folder
    shutil.copytree(INGAME, target, dirs_exist_ok=True)
    say("bridge: %s installed" % game)


def setup(args):
    engine = engine_for()
    bridge()  # before anything is fetched: is the bridge there and made for this game?
    root = setup_root(args.dir)
    if root.is_dir() and any(root.iterdir()) and not (root / MARKER).is_file():
        raise Problem("%s is not empty and was not made by setup. Name a new or an empty folder." % root)
    root.mkdir(parents=True, exist_ok=True)
    (root / MARKER).write_text("This folder was made by play.py setup.\n", encoding="utf-8")

    wanted = [("engine %s from github.com/beyond-all-reason/RecoilEngine" % ENGINE_VERSION, engine["bytes"],
               130_000_000, engine_there(root)),
              ("game %s from the game's own server" % GAME, GAME_BYTES, GAME_BYTES, game_there(root))]
    wanted += [("map %s from the game's own server" % m["name"], m["bytes"], m["bytes"], map_there(root, key))
               for key, m in MAPS.items()]
    say("setup puts everything into %s and nothing anywhere else (a note of the folder stays beside this script):" % root)
    for what, fetch, _disk, there in wanted:
        say("  %-90s %s" % (what, "already there" if there else size_text(fetch)))
    fetch = sum(f for _w, f, _d, there in wanted if not there)
    free = shutil.disk_usage(root).free
    say("to download: %s; free on that disk: %s" % ("nothing" if not fetch else "at most about " + size_text(fetch),
                                                   size_text(free)))
    # what an earlier, stopped call left in the folder needs no room a second time
    disk = sum(d for _w, _f, d, _there in wanted) - folder_bytes(root)
    if fetch and disk > 0 and free < disk + 500_000_000:
        raise Problem("not enough free disk space: about %s are needed." % size_text(disk + 500_000_000))

    fetch_engine(root, engine)
    for kind, name, there in [("game", GAME, game_there(root))] + [
            ("map", m["name"], map_there(root, key)) for key, m in MAPS.items()]:
        if there:
            say("%s: %s already there" % (kind, name))
            continue
        say("%s: downloading %s" % (kind, name))
        mark = fetched_mark(root, name)
        fetch_content(root, engine, kind, name)
        mark.parent.mkdir(parents=True, exist_ok=True)
        mark.write_text("fetched\n", encoding="utf-8")
    if not all([game_there(root)] + [map_there(root, key) for key in MAPS]):
        raise Problem("download failed: the server answered, but not every file arrived. Logs: %s" % (root / "logs"))
    install_bridge(root)
    try:
        REMEMBER.write_text(str(root) + "\n", encoding="utf-8")
    except OSError as e:
        say("note: could not remember the folder (%s); give --dir %s to match and watch." % (e, root))
    say("setup is done. Next: play.py match")
    return 0


# --- match --------------------------------------------------------------------------------------------------------


def start_script(game, map_key, side, profile, speed, seed, port, time_limit=None):
    """The engine's start script, and the team number of our AI."""
    spec = MAPS[map_key]
    west = min((0, 1), key=lambda team: spec["places"][team][0])
    ours = west if side == "west" else 1 - west
    theirs = 1 - ours
    quit_frame = int(round(time_limit * 60 * FRAMES_PER_SECOND)) if time_limit else 0
    colours = {ours: "0.0 0.3 1.0", theirs: "1.0 0.1 0.0"}
    top = {"GameType": game, "MapName": spec["name"], "IsHost": 1, "HostIP": "127.0.0.1", "HostPort": 0,
           "OnlyLocal": 1, "MyPlayerName": "Taclang", "StartPosType": 3 if spec["set_places"] else 0,
           "FixedRNGSeed": seed, "NumPlayers": 1, "NumTeams": 2, "NumAllyTeams": 2}
    sections = {
        "MODOPTIONS": {"MinSpeed": speed, "MaxSpeed": speed, "deathmode": "com", "taclang_mode": "link",
                       "taclang_host": "127.0.0.1", "taclang_port": port, "taclang_every": 30, "taclang_lockstep": 1,
                       "taclang_wait_ms": 2000, "taclang_quit_frame": quit_frame},
        "PLAYER0": {"Name": "Taclang", "Spectator": 0, "Team": ours},
        "AI0": {"Name": "BARb", "ShortName": "BARb", "Version": "stable", "Team": theirs, "Host": 0,
                "Options": {"profile": profile}},
    }
    for team in (0, 1):
        sections["TEAM%d" % team] = {"TeamLeader": 0, "AllyTeam": team, "Side": "Armada", "RGBColor": colours[team]}
        if spec["set_places"]:
            x, z = spec["places"][team]
            sections["TEAM%d" % team].update(StartPosX=x, StartPosZ=z)
    sections["ALLYTEAM0"] = {"NumAllies": 0}
    sections["ALLYTEAM1"] = {"NumAllies": 0}

    def block(name, body, depth):
        tab = "\t" * depth
        lines = [tab + "[%s]" % name, tab + "{"]
        for key, value in body.items():
            if isinstance(value, dict):
                lines += block(key, value, depth + 1)
            else:
                lines.append("%s\t%s=%s;" % (tab, key, value))
        return lines + [tab + "}"]

    return "\n".join(block("GAME", {**top, **sections}, 0)) + "\n", ours


def host_command(host, ai, port, trace, seed, log_inputs=None):
    folder, texts, params, full = ai
    command = [str(host), "--port", str(port), "--texts", str(texts), "--params", str(params), "--trace", str(trace),
               "--seed", str(seed), "--name", folder.name, "--lockstep"]
    command += AI_OPTIONS if full else []
    return command + (["--log-inputs", log_inputs] if log_inputs is not None else [])


def choose_port(wanted=None):
    """The port `wanted`, which has to be free; without one, any free port."""
    with socket.socket() as s:
        if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
            s.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        try:
            s.bind(("127.0.0.1", wanted or 0))
        except (OSError, OverflowError):
            raise Problem("port %s is taken. Leave --port out and a free one is picked." % wanted)
        return s.getsockname()[1]


class Trace:
    """Reads the host's trace as it grows: the last think (for the progress line) and the end line."""

    def __init__(self, path):
        self.path = Path(path)
        self.offset = 0
        self.pending = b""
        self.think = None
        self.end = None

    def read(self):
        """Takes in what is new; true if anything was."""
        if not self.path.is_file():
            return False
        grew = False
        with open(self.path, "rb") as f:
            f.seek(self.offset)
            for chunk in iter(lambda: f.read(1 << 22), b""):
                grew = True
                self.offset += len(chunk)
                *lines, self.pending = (self.pending + chunk).split(b"\n")
                last_think = None
                for line in lines:
                    if b'"t":"think"' in line:
                        last_think = line
                    elif b'"t":"end"' in line:
                        self.end = self.end or json.loads(line)
                if last_think:
                    self.think = json.loads(last_think)
        return grew

    def progress(self):
        if not self.think:
            return None
        enemies = self.think.get("enemies", {})
        return "  game %s | our units %s | enemy units in sight %s, remembered %s" % (
            clock(self.think.get("frame", 0)), self.think.get("units", "?"), enemies.get("seen", "?"),
            enemies.get("remembered", "?"))


def result_text(end):
    """Who won, from the trace's end line."""
    if end is None:
        return "no result: the match did not finish"
    at = "at game time %s" % clock(end.get("frame", 0))
    reason = end.get("reason")
    if reason == "game_over":
        if end.get("won"):
            return "our AI won, %s" % at
        if end.get("winners"):
            return "BARb won, %s" % at
        return "stopped, no winner (a draw), %s" % at
    if reason == "quit_frame":
        return "stopped at the time limit, no winner, %s" % at
    return "stopped, no winner (%s), %s" % (reason, at)


def outcome(end, stopped):
    """(the result line, the exit code). A Ctrl+C ends the game from outside: the host then only sees the link close."""
    broke_off = end is None or end.get("reason") == "link_closed"
    if stopped and broke_off:
        return "stopped by you, no winner", 130
    return result_text(end), 130 if stopped else 1 if broke_off else 0


def tail(path, count=15):
    if not Path(path).is_file():
        return "(no %s)" % Path(path).name
    with open(path, "rb") as f:
        f.seek(max(0, os.path.getsize(path) - 20000))
        lines = f.read().decode("utf-8", "replace").splitlines()
    return "\n".join("    " + line[:200] for line in lines[-count:])


def spawn(command, cwd, log, env=None):
    """A child that Ctrl+C does not reach by itself: this script ends it, in order."""
    if os.name == "nt":
        extra = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
    else:
        extra = {"start_new_session": True}
    with open(log, "wb") as out:
        return subprocess.Popen(command, cwd=str(cwd), env=env, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=subprocess.STDOUT, **extra)


def stop(process, grace=15):
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=grace)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def wait_for_host(process, log, seconds=600):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if b"listening on" in Path(log).read_bytes():
            return
        if process.poll() is not None:
            break
        time.sleep(0.5)
    raise Problem("the host did not start. Its log, %s, ends with\n%s" % (log, tail(log)))


def watch_game(engine, host, trace, match_dir):
    """Waits for the match; prints a line now and then. Returns when the engine has ended."""
    printed = time.time()
    grown = time.time()
    ended = None
    while engine.poll() is None:
        time.sleep(1)
        now = time.time()
        if trace.read():
            grown = now
        if trace.end and ended is None:
            ended = now
            say("  the game is over, waiting for the engine to write the replay")
        if ended is None and host.poll() is not None:
            trace.read()
            if not trace.end:
                say("the host stopped during the game. The end of its log:\n" + tail(match_dir / "host.log"))
                return stop(engine)
        if ended and now - ended > 180:
            say("the engine did not end by itself; stopping it")
            return stop(engine)
        if ended is None and now - grown > STALL_S:
            say("nothing from the game for %d minutes; stopping it. See %s" % (STALL_S // 60,
                                                                              match_dir / "engine.log"))
            return stop(engine)
        if ended is None and now - printed >= PROGRESS_EVERY_S:
            printed = now
            say(trace.progress() or "  loading the game")


def keep_replay(data, match_dir, started):
    """Moves the replay this match wrote into its folder."""
    demos = [p for p in (data / "demos").glob("*.sdfz") if p.stat().st_mtime >= started - 2 and p.stat().st_size > 0]
    if not demos:
        return None
    replay = match_dir / "replay.sdfz"
    shutil.move(str(max(demos, key=lambda p: p.stat().st_mtime)), str(replay))
    return replay


def match(args):
    engine_for()  # an unsupported machine is told at once
    root = setup_root(args.dir)
    missing = missing_parts(root, args.map)
    if missing:
        raise Problem("the setup in %s lacks %s. Run:  play.py setup --dir %s" % (root, ", ".join(missing), root))
    host_exe = find_host(args.host_exe)
    ai = resolve_ai(args.ai)
    port = choose_port(args.port)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    name = "%s-%s-%s-%s-seed%d" % (stamp, args.map, args.profile, args.side, args.seed)
    match_dir = root / "matches" / name
    number = 2
    while match_dir.exists():
        match_dir = root / "matches" / ("%s-%d" % (name, number))
        number += 1
    match_dir.mkdir(parents=True)
    script, _ours = start_script(bridge()[0], args.map, args.side, args.profile, args.speed, args.seed, port,
                                 args.time_limit)
    (match_dir / "script.txt").write_text(script, encoding="utf-8")
    data = root / "data"
    command = engine_command(root, "headless", "--nocolor", match_dir / "script.txt")
    trace = Trace(match_dir / "trace.jsonl")

    say("match: %s against BARb %s on %s, our side %s, seed %d%s" % (
        ai[0].name, args.profile, MAPS[args.map]["name"], args.side, args.seed,
        ", time limit %g game minutes" % args.time_limit if args.time_limit else ""))
    say("folder: %s" % match_dir)
    host = engine = None
    stopped = False
    started = time.time()
    try:
        say("starting the host (it reads the AI's texts)")
        host = spawn(host_command(host_exe, ai, port, trace.path, args.seed, args.log_inputs), match_dir,
                     match_dir / "host.log")
        wait_for_host(host, match_dir / "host.log")
        say("starting the engine, without a window")
        engine = spawn(command, match_dir, match_dir / "engine.log", engine_env())
        watch_game(engine, host, trace, match_dir)
        try:
            host.wait(timeout=60)
        except subprocess.TimeoutExpired:
            stop(host)
    except KeyboardInterrupt:
        stopped = True
        say("\nstopping the engine and the host")
    finally:
        stop(engine)
        stop(host)
    trace.read()
    wall = int(time.time() - started)
    replay = keep_replay(data, match_dir, started) if engine else None
    result, code = outcome(trace.end, stopped)
    say("result: %s (wall time %d:%02d)" % (result, wall // 60, wall % 60))
    if trace.end is None and not stopped and engine:
        say("the end of the engine's log:\n" + tail(match_dir / "engine.log"))
    say("replay: %s" % (replay or "none was written"))
    say("trace:  %s" % (trace.path if trace.path.is_file() else "none was written"))
    (match_dir / "result.json").write_text(json.dumps(
        {"result": result, "end": trace.end, "wall_s": wall, "replay": str(replay) if replay else None}, indent=1),
        encoding="utf-8")
    if replay:
        (root / "matches" / "last.json").write_text(json.dumps({"replay": str(replay)}), encoding="utf-8")
        say("watch it with:  play.py watch")
    return code


# --- watch and check ----------------------------------------------------------------------------------------------


def watch(args):
    engine_for()  # an unsupported machine is told at once
    root = setup_root(args.dir)
    if args.replay:
        replay = Path(args.replay).expanduser().resolve()
    else:
        last = root / "matches" / "last.json"
        if not last.is_file():
            raise Problem("there is no finished match yet. Run first:  play.py match")
        replay = Path(json.loads(last.read_text(encoding="utf-8"))["replay"])
    if not replay.is_file():
        raise Problem("no replay at %s" % replay)
    command = engine_command(root, "window", replay)
    if not Path(command[0]).is_file():
        raise Problem("the engine is missing. Run:  play.py setup --dir %s" % root)
    if args.print:
        say(subprocess.list2cmdline(command) if os.name == "nt" else shlex.join(command))
        return 0
    say("opening the replay; close the game's window to end")
    return subprocess.run(command, cwd=str(root), env=engine_env()).returncode


def check(args):
    host = find_host(args.host_exe)
    folder, texts, params, full = resolve_ai(args.ai)
    command = [str(host), "--check", "--texts", str(texts), "--params", str(params)]
    say("check: %s" % folder)
    done = subprocess.run(command + (AI_OPTIONS if full else []), capture_output=True)
    lines = (done.stdout + done.stderr).decode("utf-8", "replace").splitlines()
    if args.full:
        say("\n".join(lines))
    warnings = [line for line in lines if line.startswith("[warn]")]
    if done.returncode != 0:
        errors = [line for line in lines if line.startswith(("[error]", "error"))] or lines
        say("\n".join(line[:240] for line in errors[-30:]))
        say("check FAILED (exit code %d)" % done.returncode)
        return 1
    for line in lines:
        if line.startswith("[info]") and "forms" in line:
            say(line)
    if warnings and not args.full:
        if len(warnings) <= 20:
            say("\n".join(warnings))
        else:
            say("%d warnings, mostly about the cost of a query; --full lists them" % len(warnings))
    say("check passed: the AI loads")
    return 0


def parse(argv=None):
    parser = argparse.ArgumentParser(prog="play.py", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("setup", help="fetch engine, game and maps, install the bridge")
    p.add_argument("--dir", help="a new or empty folder; later calls remember it")
    p = sub.add_parser("check", help="load an AI's texts with the host; needs no game")
    p.add_argument("--ai", help="the AI's folder (default: ai_barb; the starter AI: host/v0)")
    p.add_argument("--full", action="store_true", help="print everything the host says")
    p.add_argument("--host-exe")
    p = sub.add_parser("match", help="one match against BARb, without a window")
    p.add_argument("--map", choices=sorted(MAPS, reverse=True), default="red-comet")
    p.add_argument("--profile", choices=PROFILES, default="hard", help="BARb's level")
    p.add_argument("--side", choices=("west", "east"), default="west", help="where our AI starts")
    # not higher by default: far above this the orders reach the game many frames late, and the AI plays worse
    p.add_argument("--speed", type=int, default=10, help="upper limit of the game speed (default: 10 times real time)")
    p.add_argument("--seed", type=int, default=1, help="random seed of the engine and of our AI (BARb keeps its own)")
    p.add_argument("--time-limit", type=float, help="stop after this many game minutes, without a winner")
    p.add_argument("--ai", help="the AI's folder (default: ai_barb; the starter AI: host/v0)")
    p.add_argument("--port", type=int, help="local port between bridge and host (default: any free one)")
    p.add_argument("--log-inputs", metavar="NAME[,NAME...]", help="write into the trace what these rules and goals read")
    p.add_argument("--host-exe")
    p.add_argument("--dir", help="the setup folder, if not the remembered one")
    p = sub.add_parser("watch", help="show a replay in the game's window")
    p.add_argument("replay", nargs="?", help="a .sdfz file (default: the last match's)")
    p.add_argument("--print", action="store_true", help="only print the command")
    p.add_argument("--dir", help="the setup folder, if not the remembered one")
    args = parser.parse_args(argv)
    if args.command == "match" and (args.speed < 1 or (args.time_limit is not None and args.time_limit <= 0)):
        parser.error("--speed and --time-limit must be above 0")
    return args


def main(argv=None):
    args = parse(argv)
    try:
        return {"setup": setup, "check": check, "match": match, "watch": watch}[args.command](args)
    except Problem as problem:
        print("play.py: %s" % problem, file=sys.stderr, flush=True)
        return 1
    except KeyboardInterrupt:
        print("\nstopped", file=sys.stderr, flush=True)
        return 130


if __name__ == "__main__":
    if os.name != "nt":
        signal.signal(signal.SIGTERM, signal.default_int_handler)  # a plain kill ends engine and host too
    sys.exit(main())
