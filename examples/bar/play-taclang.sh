#!/bin/sh
# One against one against the Taclang AI, in your normal Beyond All Reason. Start it with:  sh play-taclang.sh
# A private hobby project, not part of the Beyond All Reason team. This file downloads the game build and the two maps
# with BAR's own downloader if you lack them, and starts your own BAR. It installs and changes nothing else.
ADDRESS=82.165.61.252
ENGINE=recoil_2026.09.03
GAME="Beyond All Reason test-32368-452d1d6"
BAR=${BAR_DATA:-}
if [ -z "$BAR" ]; then
    for d in "${XDG_STATE_HOME:-$HOME/.local/state}/Beyond All Reason" "$HOME/Documents/Beyond All Reason"; do
        if [ -d "$d/engine" ]; then BAR=$d; break; fi
    done
fi
E="$BAR/engine/$ENGINE"
PROGRAM=${BAR_PROGRAM:-spring}
LAST="${TMPDIR:-/tmp}/taclang_last_$(id -u).txt"

echo
echo "  One against one against the Taclang AI, in your normal Beyond All Reason."
echo "  Speed 1, no pausing."
echo "  The replay is kept to improve the AI. If you don't want that, please press Ctrl+C."
echo
if [ -z "$BAR" ] || [ ! -d "$BAR/engine" ]; then
    echo "  Beyond All Reason was not found. Please install it and start it once."
    echo "  If it lies elsewhere:  BAR_DATA=/path/to/its/data/folder sh play-taclang.sh"
    exit 1
fi
if [ ! -x "$E/$PROGRAM" ]; then
    echo "  Your BAR does not have the engine $ENGINE. Please start BAR once, so that it updates itself."
    echo "  If this stays so, BAR has moved on and our server not yet: please try again in a day or two."
    exit 1
fi
ASK=$(mktemp -d) || exit 1
trap 'rm -rf "$ASK"' EXIT
trap 'exit 1' INT TERM

# Which rooms are free? One small question to our server and its answer, a few lines of text; three tries.
QUESTION=$(printf '%-512s' taclang-rooms-1 | tr ' ' .)
ask() {
    for _ in 1 2 3; do
        bash -c 'exec 3<>"/dev/udp/$1/8460" || exit 9; printf %s "$2" >&3; timeout 2 dd bs=2048 count=1 <&3' \
            ask "$ADDRESS" "$QUESTION" >"$ASK/rooms" 2>/dev/null
        case $? in 9 | 127) python3 -c 'import socket, sys
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.settimeout(2)
s.connect((sys.argv[1], 8460))
s.send(sys.argv[2].encode())
print(s.recv(2048).decode())' "$ADDRESS" "$QUESTION" >"$ASK/rooms" 2>/dev/null ;; esac
        if grep -q "^taclang-rooms-1" "$ASK/rooms"; then return 0; fi
    done
}

# Which room? The one he was in less than 3 minutes ago, if the server keeps it for him, or a map.
BACK=
if [ -f "$LAST" ]; then
    read -r port when map name <"$LAST"
    age=$(($(date +%s) - when))
    if [ $age -le 180 ] && ask && grep -q "^kept $port" "$ASK/rooms"; then
        echo "  Your match in room $port, $name, is still running."
        if [ -z "${TACLANG_BACK:-}" ]; then
            printf '  Go back to it? Enter = yes, n = no: '
            read -r TACLANG_BACK || exit 1
        fi
        case "$TACLANG_BACK" in [nN]*) ;; *) BACK=$port BACK_NAME=$name TACLANG_MAP=$map ;; esac
    fi
fi
if [ -z "${TACLANG_MAP:-}" ]; then
    printf '  Which map? 1 = Red Comet, 2 = Pinch Point, 3 = whichever is free. Enter = 3: '
    read -r TACLANG_MAP || exit 1
fi
case "$TACLANG_MAP" in 1 | 2) ;; *) TACLANG_MAP=3 ;; esac

if [ -z "$BACK" ]; then
    export PRD_RAPID_USE_STREAMER=false PRD_RAPID_REPO_MASTER=https://repos-cdn.beyondallreason.dev/repos.gz PRD_HTTP_SEARCH_URL=https://files-cdn.beyondallreason.dev/find
    fetch() {
        "$E/pr-downloader" --filesystem-writepath "$BAR" "$@" >/dev/null 2>&1 && return
        echo "  The game build or a map could not be downloaded. Please check your internet connection and try again."
        exit 1
    }
    echo "  Looking for the game build and the maps (the first time this takes a few minutes) ..."
    fetch --download-game "$GAME"
    # a map that is there is not fetched again: the downloader would load all of it anew
    [ -f "$BAR/maps/red_comet_remake_1.8.sd7" ] || fetch --download-map "Red Comet Remake 1.8"
    [ -f "$BAR/maps/pinch_point_1.03.sd7" ] || fetch --download-map "Pinch Point 1.03"
elif [ $age -lt 20 ]; then
    # The server gives a seat back only after 15 seconds of silence.
    echo "  The server still holds your old connection. Waiting $((20 - age)) seconds ..."
    sleep $((20 - age))
fi

# The free rooms in random order, those of the map first; before all the room that is kept for him.
pick() {
    grep -q "^build 2026.09.03 06fe12715583" "$ASK/rooms" || return
    while read -r port map state name; do
        if [ -n "$BACK" ] && [ "$port $map" = "kept $BACK" ] && [ ! -e "$ASK/$BACK.refused" ]; then
            echo "/ $BACK $TACLANG_MAP $BACK_NAME"
        fi
        if [ "$state" != free ] || [ -e "$ASK/$port.refused" ]; then continue; fi
        key=${TACLANG_ORDER:+$port}
        key=${key:-$(od -An -N2 -tu2 /dev/urandom | tr -d ' ')}
        group=1
        if [ "$TACLANG_MAP" = 3 ] || [ "$TACLANG_MAP" = "$map" ]; then group=0; fi
        echo "$group$key $port $map $name"
    done <"$ASK/rooms" | LC_ALL=C sort | head -n 1
}

heard=
while :; do
    echo "  Looking for a free room ..."
    ask
    pick >"$ASK/one"
    if read -r _ port map name <"$ASK/one"; then
        if [ "$TACLANG_MAP" != 3 ] && [ "$TACLANG_MAP" != "$map" ]; then
            echo "  No room is free on your map. Taking one on the other map."
        fi
        echo "  Joining room $port, $name. BAR starts now; the AI loads at the same time."
        "$E/$PROGRAM" --isolation --write-dir "$BAR" "spring://Guest:taclang_open@$ADDRESS:$port" >/dev/null 2>&1
        # refused? Only if the log has no line of a running game: those begin with the game's frame, [f=0...
        if ! grep -qF "[f=0" "$BAR/infolog.txt" && grep -q -e "Connection rejected:" -e "Kicked from the battle" "$BAR/infolog.txt"; then
            : >"$ASK/$port.refused"
            if grep -q "fault on our side" "$BAR/infolog.txt"; then
                echo "  Room $port has a fault on our side. Looking for another one."
            else
                echo "  Somebody else was faster in room $port. Looking for another one."
            fi
            continue
        fi
        echo "$port $(date +%s) $map $name" >"$LAST"
        echo
        echo "  Thank you for playing. If your connection broke: start this file again within 3 minutes."
        echo "  Your seat is kept for you."
        exit 0
    fi
    if grep -q "^build 2026.09.03 06fe12715583" "$ASK/rooms"; then
        heard=1
        echo "  All server slots are busy. Please try again later."
        echo "  Trying again every few seconds does not help: a room opens when a game ends."
    elif grep -q "^taclang-rooms-1" "$ASK/rooms"; then
        echo "  The server plays another build of BAR now. Please download this file again."
    elif [ -n "$heard" ]; then
        echo "  You have probably tried too often in a short time: the server ignores you for 1 minute."
        echo "  Please wait 1 minute before you try again. If it is silent then too, it is switched off or not reachable."
    else
        echo "  The server does not answer. Either it is switched off or not reachable, or you have tried too often"
        echo "  in a short time: then it ignores you for 1 minute. Please wait 1 minute before you try again."
    fi
    rm -f "$ASK"/*.refused
    sleep 5
    echo "  Press Enter to try again, or Ctrl+C to stop."
    read -r _ || exit 1
done
