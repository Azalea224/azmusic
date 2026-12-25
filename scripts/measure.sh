#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# What a build of azmusic costs while a song plays: memory, threads,
# processor time and wake-ups, read from /proc. The build is started with
# its made-up catalogue (--demo) on a display nobody sees, on a session
# bus and in folders of its own, so it meets neither the network nor an
# azmusic that is already open, and changes nothing of the user's.
#
#   scripts/measure.sh [options] <azmusic binary>
#
#   --label <text>   A name for this run, printed with the figures
#   --settle <secs>  How long the song plays before the reading (20)
#   --over <secs>    How long processor time and wake-ups are counted (10)
#   --tour           Open every page once before the reading
#   --floating <how> The floating lyrics: off, line (as shipped) or scroll
#   --no-plugin      Lyrics Overlay switched off
#   --lyrics         Press the plugin's "Lyrics" switch, so the lines show
#   --no-play        Nothing is played: the window as it opens
#   --song <secs>    How long every song is (1800: none ends during a
#                    run). A short one makes the queue move on
#   --grow <secs>    Read memory once more that much later, and say which
#                    mappings grew: for finding what is never given back
#   --songs <n>      After the reading, play n songs of an ordinary size
#                    one after another, fetched over HTTP from this
#                    computer the way a service's stream is, and print the
#                    anonymous memory after each: for memory that grows
#                    with every song. The queue repeats, so the made-up
#                    service's radio is not asked
#   --set KEY=VALUE  An environment variable for azmusic (may be repeated)
#   --shot <file>    A picture of the window as the reading is taken
#   --here           Use the display this is run on instead of Xvfb: for a
#                    headless Wayland compositor, which is the only place
#                    the render loop behaves as it does on a desktop.
#                    MEASURE_CLICK must then name a command that clicks at
#                    the x and y it is given, counted from the window's
#                    corner; MEASURE_PLACE, if set, is run with azmusic's
#                    process id once its window is up, to put the window
#                    where those clicks land. No --tour, no --shot.
#   --keep           Leave the scratch folder (the log is in it)
#
# Needs xvfb-run, xdotool, dbus-run-session, gdbus and ffmpeg; --shot
# needs ImageMagick's import and --songs needs python3. The plugins in
# target/plugins are loaded when they are there (`just plugins`), Lyrics
# Overlay switched on.

set -euo pipefail

label="" settle=20 over=10 tour=0 here=0 keep=0 shot="" sets=() floating=line plugin=1 play=1 lyrics=0 song=1800 grow=0 songs=0
while [ $# -gt 0 ]; do
    case "$1" in
        --label) label=$2; shift 2 ;;
        --settle) settle=$2; shift 2 ;;
        --over) over=$2; shift 2 ;;
        --tour) tour=1; shift ;;
        --floating) floating=$2; shift 2 ;;
        --no-plugin) plugin=0; shift ;;
        --no-play) play=0; shift ;;
        --lyrics) lyrics=1; shift ;;
        --song) song=$2; shift 2 ;;
        --grow) grow=$2; shift 2 ;;
        --songs) songs=$2; shift 2 ;;
        --set) sets+=("$2"); shift 2 ;;
        --shot) shot=$(realpath -m "$2"); shift 2 ;;
        --here) here=1; shift ;;
        --keep) keep=1; shift ;;
        -h | --help) sed -n '5,46p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        --) shift; break ;;
        -*) echo "measure.sh: unknown option $1" >&2; exit 2 ;;
        *) break ;;
    esac
done
[ $# -eq 1 ] || { echo "measure.sh: which binary?" >&2; exit 2; }
binary=$(realpath "$1")
[ -x "$binary" ] || { echo "measure.sh: $binary is not a program" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)

# A short path: a Unix socket's may be 107 bytes.
scratch=$(mktemp -d /tmp/azm.XXXXXX)
served=""
finish() {
    [ -z "$served" ] || kill "$served" 2> /dev/null || true
    if [ "$keep" = 1 ]; then echo "scratch: $scratch"; else rm -rf "$scratch"; fi
}
trap finish EXIT

mkdir -p "$scratch"/{home,config/azmusic,data,cache,state,run,tmp}
chmod 700 "$scratch/run"
enabled='"lyrics-overlay"'
[ "$plugin" = 1 ] || enabled=""
cat > "$scratch/config/azmusic/settings.toml" << EOF
[appearance]
theme = "kanagawa"
floating_lyrics = "$floating"

[plugins]
enabled = [$enabled]
declined_offers = ["lyrics"]

[plugins.granted]
lyrics-overlay = ["player", "service_lyrics", "network:music.163.com", "network:lrclib.net"]
EOF

# Every song of the made-up catalogue plays this.
ffmpeg -v error -y -f lavfi -i "sine=frequency=220:duration=$song" \
    -c:a libopus -b:a 128k "$scratch/tone.opus"

# With --songs, noise instead, which does not compress: the size of a
# real song, and fetched as one is. mpv reads a stream ahead in full and
# a file hardly at all, and what it read ahead is the memory in question.
audio="$scratch/tone.opus"
if [ "$songs" -gt 0 ]; then
    mkdir "$scratch/www"
    ffmpeg -v error -y -f lavfi -i "anoisesrc=d=220:c=pink:a=0.3:r=48000" \
        -ac 2 -c:a libopus -b:a 160k -vbr off "$scratch/www/song.opus"
    port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    python3 -m http.server "$port" --bind 127.0.0.1 --directory "$scratch/www" > /dev/null 2>&1 &
    served=$!
    audio="http://127.0.0.1:$port/song.opus"
fi

export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" \
    XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache" \
    XDG_STATE_HOME="$scratch/state" TMPDIR="$scratch/tmp" \
    TMP="$scratch/tmp" TEMP="$scratch/tmp"
export AZMUSIC_SECRETS=memory AZMUSIC_AUDIO_OUTPUT=null \
    AZMUSIC_DEMO_AUDIO="$audio" AZMUSIC_NO_UPDATE=1 \
    HTTPS_PROXY=http://127.0.0.1:9 QT_FORCE_STDERR_LOGGING=1
[ -d "$root/target/plugins" ] && export AZMUSIC_PLUGINS="$root/target/plugins"
unset QT_QPA_PLATFORMTHEME
for pair in "${sets[@]}"; do export "${pair?}"; done

export M_SCRATCH="$scratch" M_BINARY="$binary" M_LABEL="$label" \
    M_SETTLE="$settle" M_OVER="$over" M_TOUR="$tour" M_HERE="$here" M_SHOT="$shot" M_PLAY="$play" M_LYRICS="$lyrics" M_GROW="$grow" M_SONGS="$songs"

# Everything from here runs on the private bus and display.
inside='
set -euo pipefail
"$M_BINARY" --demo > "$M_SCRATCH/log" 2>&1 &
pid=$!
ended() { kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; }
trap ended EXIT

mpris() {
    gdbus call --session --dest org.mpris.MediaPlayer2.azmusic \
        --object-path /org/mpris/MediaPlayer2 \
        --method org.freedesktop.DBus.Properties.Get \
        org.mpris.MediaPlayer2.Player PlaybackStatus 2> /dev/null || true
}
for _ in $(seq 150); do
    [ -n "$(mpris)" ] && break
    kill -0 "$pid" 2> /dev/null || { echo "azmusic ended as it started:" >&2; tail -20 "$M_SCRATCH/log" >&2; exit 1; }
    sleep 0.2
done
sleep 3

# The second of the quick picks: the made-up service has timed lyrics
# for it, so the captions follow the song.
press() {
    if [ "$M_HERE" = 1 ]; then
        $MEASURE_CLICK "$1" "$2"
    else
        xdotool mousemove "$1" "$2" click 1
    fi
}
click() {
    if [ "$M_HERE" = 1 ]; then
        $MEASURE_CLICK "$1" "$2"; sleep 0.08; $MEASURE_CLICK "$1" "$2"
    else
        xdotool mousemove "$1" "$2" click --repeat 2 --delay 80 1
    fi
}
if [ "$M_HERE" = 1 ]; then
    if [ -n "${MEASURE_PLACE:-}" ]; then $MEASURE_PLACE "$pid"; fi
else
    window=$(xdotool search --onlyvisible --pid "$pid" | head -1)
    xdotool windowmove "$window" 0 0 windowfocus "$window"
    sleep 0.5
fi
if [ "$M_PLAY" = 1 ]; then
    click 350 212
    for _ in $(seq 50); do
        case "$(mpris)" in *Playing*) break ;; esac
        sleep 0.2
    done
    case "$(mpris)" in
        *Playing*) ;;
        *) echo "the song did not start: $(mpris)" >&2; tail -20 "$M_SCRATCH/log" >&2; exit 1 ;;
    esac
    if [ "$M_LYRICS" = 1 ]; then
        sleep 1
        press 735 767
    fi
fi

if [ "$M_TOUR" = 1 ] && [ "$M_HERE" != 1 ]; then
    for keys in ctrl+2 ctrl+3 ctrl+4 ctrl+5 ctrl+comma ctrl+shift+d ctrl+m ctrl+m ctrl+1; do
        xdotool key "$keys"
        sleep 1.5
    done
fi
# The pointer off the window, so nothing is hovered.
[ "$M_HERE" = 1 ] || xdotool mousemove 1900 1150

sleep "$M_SETTLE"

# One line a thread: id, name, clock ticks used, times it gave up the
# processor of its own accord (a wake-up, near enough).
threads() {
    for task in /proc/"$pid"/task/*; do
        name=$(cat "$task/comm" 2> /dev/null) || continue
        ticks=$(sed -E "s/^[0-9]+ \(.*\) //" "$task/stat" 2> /dev/null | awk "{print \$12 + \$13}") || continue
        woke=$(awk "/^voluntary_ctxt_switches/ {print \$2}" "$task/status" 2> /dev/null) || continue
        printf "%s|%s|%s|%s\n" "${task##*/}" "$name" "${ticks:-0}" "${woke:-0}"
    done
}
threads | sort > "$M_SCRATCH/before"
sleep "$M_OVER"
threads | sort > "$M_SCRATCH/after"
if [ -n "$M_SHOT" ] && [ "$M_HERE" != 1 ]; then import -window root "$M_SHOT"; fi

echo "== ${M_LABEL:-$M_BINARY}"
awk "
    /^Rss:/ {rss = \$2} /^Pss:/ {pss = \$2} /^Pss_Anon:/ {anon = \$2}
    /^AnonHugePages:/ {huge = \$2} /^Private_Dirty:/ {dirty = \$2}
    END {
        printf \"resident         %7.1f MB\n\", rss / 1024
        printf \"proportional     %7.1f MB\n\", pss / 1024
        printf \"anonymous        %7.1f MB\n\", anon / 1024
        printf \"private dirty    %7.1f MB\n\", dirty / 1024
        printf \"in huge pages    %7.1f MB\n\", huge / 1024
    }" /proc/"$pid"/smaps_rollup
awk "/^VmHWM:/ {printf \"peak resident    %7.1f MB\n\", \$2 / 1024}
     /^Threads:/ {printf \"threads          %5d\n\", \$2}" /proc/"$pid"/status
# glibc lays a thread arena out on a 64 MiB boundary.
printf "malloc arenas    %5d\n" "$(grep -c -E "^7[0-9a-f]+[048c]000000-[0-9a-f]+ rw-p 00000000 00:00 0 *\$" /proc/"$pid"/maps || true)"
join -t "|" "$M_SCRATCH/before" "$M_SCRATCH/after" | awk -F "|" -v over="$M_OVER" "
    {
        name = \$2; sub(/[-:#\/]*[0-9]+\$/, \"\", name)
        cpu[name] += \$6 - \$3; woke[name] += \$7 - \$4; count[name]++
        all += \$6 - \$3
    }
    END {
        printf \"processor        %7.1f %% of one core\n\", all / over
        print \"\"
        print \"threads  % core  wake-ups/s  name\"
        for (name in count)
            printf \"%7d  %6.1f  %10.1f  %s\n\", count[name], cpu[name] / over, woke[name] / over, name
    }" | { sed -u 3q; sort -k1,1nr -k4; }

if [ "$M_GROW" -gt 0 ]; then
    # Resident kilobytes by mapping, named by what it is and where it
    # starts; an anonymous one that is moved as it grows changes its name.
    mapped() {
        awk "
            /^[0-9a-f]+-[0-9a-f]+ / { name = \$6; if (name == \"\") name = \"anonymous@\" substr(\$1, 1, index(\$1, \"-\") - 1) }
            /^Rss:/ { rss[name] += \$2 }
            END { for (name in rss) print name \"|\" rss[name] }" /proc/"$pid"/smaps | sort
    }
    mapped > "$M_SCRATCH/maps-before"
    anon_before=$(awk "/^Pss_Anon:/ {print \$2}" /proc/"$pid"/smaps_rollup)
    sleep "$M_GROW"
    mapped > "$M_SCRATCH/maps-after"
    anon_after=$(awk "/^Pss_Anon:/ {print \$2}" /proc/"$pid"/smaps_rollup)
    echo ""
    awk -v a="$anon_before" -v b="$anon_after" -v secs="$M_GROW" "BEGIN {
        printf \"anonymous %.1f MB, and %d s later %.1f MB (%+.1f MB)\n\", a / 1024, secs, b / 1024, (b - a) / 1024 }"
    echo "what grew, in MB (was, is):"
    join -t "|" -a 1 -a 2 -e 0 -o 0,1.2,2.2 "$M_SCRATCH/maps-before" "$M_SCRATCH/maps-after" \
        | awk -F "|" "{ d = \$3 - \$2; if (d > 512 || d < -512) printf \"%+8.1f  %7.1f %7.1f  %s\n\", d / 1024, \$2 / 1024, \$3 / 1024, \$1 }" \
        | sort -k1,1nr | head -14
fi

if [ "$M_SONGS" -gt 0 ]; then
    player() {
        gdbus call --session --dest org.mpris.MediaPlayer2.azmusic \
            --object-path /org/mpris/MediaPlayer2 --method "$@" > /dev/null
    }
    anonymous() { awk "/^Pss_Anon:/ {printf \"%.1f\", \$2 / 1024}" /proc/"$pid"/smaps_rollup; }
    # Round and round the few songs queued: at the end of a queue that
    # does not repeat, autoplay would ask the made-up service for radio.
    player org.freedesktop.DBus.Properties.Set org.mpris.MediaPlayer2.Player LoopStatus "<\"Playlist\">"
    echo ""
    printf "anonymous MB, then after each of %d songs: %s" "$M_SONGS" "$(anonymous)"
    for _ in $(seq "$M_SONGS"); do
        player org.mpris.MediaPlayer2.Player.Next
        sleep 15
        printf " %s" "$(anonymous)"
    done
    echo ""
fi
'

if [ "$here" = 1 ]; then
    : "${MEASURE_CLICK:?--here needs MEASURE_CLICK, a command that clicks at x y}"
    export XDG_RUNTIME_DIR_REAL="${XDG_RUNTIME_DIR:-}"
    # The compositor's socket is in the real runtime folder; azmusic gets
    # a folder of its own and the display by its full path.
    case "${WAYLAND_DISPLAY:?--here needs a display}" in
        /*) ;;
        *) export WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ;;
    esac
    export XDG_RUNTIME_DIR="$scratch/run" QT_QPA_PLATFORM=wayland
    dbus-run-session -- bash -c "$inside"
else
    export XDG_RUNTIME_DIR="$scratch/run" QT_QPA_PLATFORM=xcb
    env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1200x24" \
        dbus-run-session -- bash -c "$inside"
fi
