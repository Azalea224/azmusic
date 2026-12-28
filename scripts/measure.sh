#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# What a build of azmusic costs while a song plays: memory, threads,
# processor time and wake-ups, read from /proc. The build is started with
# its made-up catalogue (--demo) in a compositor nobody sees (a headless
# sway of its own), on a session bus, in folders and in a network of its
# own, so it meets neither the desktop, the internet nor an azmusic that
# is already open, and changes nothing of the user's.
#
#   scripts/measure.sh [options] <azmusic binary>
#
#   --label <text>   A name for this run, printed with the figures
#   --settle <secs>  How long the song plays before the reading (20)
#   --over <secs>    How long processor time and wake-ups are counted (10)
#   --card           Draw with the graphics card. Without it Qt Quick's
#                    software renderer draws, whose figures are the same on
#                    every computer
#   --tour           Open every page once before the reading
#   --floating <how> How the floating lyrics look, if the plugin shows
#                    them: off, line (as shipped) or scroll
#   --no-plugin      Lyrics Overlay switched off
#   --lyrics         Open the Lyrics page, so the lines are read and shown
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
#   --keep           Leave the scratch folder (the log is in it)
#
# Needs sway, wtype, systemd-run, unshare, dbus-run-session, gdbus and
# ffmpeg; --shot needs grim and --songs needs python3. The plugins in
# target/plugins are loaded when they are there (`just plugins`), Lyrics
# Overlay switched on. The window is worked with azmusic's own keys, never
# by where something is drawn.

set -euo pipefail

label="" settle=20 over=10 tour=0 card=0 keep=0 shot="" sets=() floating=line plugin=1 play=1 lyrics=0 song=1800 grow=0 songs=0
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
        --card) card=1; shift ;;
        --keep) keep=1; shift ;;
        -h | --help)  awk 'NR > 4 && !/^#/ {exit} NR > 4' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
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
unit="azmusic-measure-$$"
runtime=${XDG_RUNTIME_DIR:?measure.sh needs a user session}
finish() {
    XDG_RUNTIME_DIR=$runtime systemctl --user stop "$unit" 2> /dev/null || true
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
    # The run has a network of its own, so any port is free.
    audio="http://127.0.0.1:8000/song.opus"
fi

# The compositor. Started from a shell it is killed as it starts, so
# systemd starts it, with nothing of the desktop's display in its
# environment. "xwayland disable" keeps it from taking an X display.
cat > "$scratch/sway" << EOF
xwayland disable
output HEADLESS-1 resolution 1280x800 position 0 0
default_border none
EOF
renderer=pixman
[ "$card" = 0 ] || renderer=gles2
systemd-run --user --quiet --collect --unit "$unit" \
    -E WLR_BACKENDS=headless -E "WLR_RENDERER=$renderer" -E WLR_LIBINPUT_NO_DEVICES=1 \
    -p UnsetEnvironment="WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE" \
    sway -c "$scratch/sway"
for _ in $(seq 50); do
    main=$(systemctl --user show -p MainPID --value "$unit")
    socket="$runtime/sway-ipc.$(id -u).$main.sock"
    if [ -S "$socket" ]; then
        SWAYSOCK=$socket swaymsg -q exec "sh -c 'echo \$WAYLAND_DISPLAY > $scratch/display'" 2> /dev/null || true
    fi
    sleep 0.2
    [ ! -s "$scratch/display" ] || break
done
display=$(cat "$scratch/display" 2> /dev/null || true)
if [ -z "$display" ] || [ "$display" = "${WAYLAND_DISPLAY:-}" ]; then
    echo "measure.sh: the headless sway did not start" >&2
    exit 1
fi
# By its full path: azmusic gets a runtime folder of its own.
export WAYLAND_DISPLAY="$runtime/$display"

export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" \
    XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache" \
    XDG_STATE_HOME="$scratch/state" TMPDIR="$scratch/tmp" \
    TMP="$scratch/tmp" TEMP="$scratch/tmp"
export AZMUSIC_SECRETS=memory AZMUSIC_AUDIO_OUTPUT=null \
    AZMUSIC_DEMO_AUDIO="$audio" AZMUSIC_NO_UPDATE=1 \
    HTTPS_PROXY=http://127.0.0.1:9 QT_FORCE_STDERR_LOGGING=1
[ -d "$root/target/plugins" ] && export AZMUSIC_PLUGINS="$root/target/plugins"
unset QT_QPA_PLATFORMTHEME DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE
export XDG_RUNTIME_DIR="$scratch/run" QT_QPA_PLATFORM=wayland
[ "$card" = 1 ] || export QT_QUICK_BACKEND=software
for pair in "${sets[@]}"; do export "${pair?}"; done

export M_SCRATCH="$scratch" M_BINARY="$binary" M_LABEL="$label" \
    M_SETTLE="$settle" M_OVER="$over" M_TOUR="$tour" M_SHOT="$shot" M_PLAY="$play" M_LYRICS="$lyrics" M_GROW="$grow" M_SONGS="$songs"

# Everything from here runs in namespaces of its own: no network but this
# computer's, and what the private bus started on demand ends with it.
inside='
set -euo pipefail
# What the bus and the services on it say goes to a file beside the log.
exec 2>&3 3>&-
ip link set lo up
if [ "$M_SONGS" -gt 0 ]; then
    python3 -m http.server 8000 --bind 127.0.0.1 --directory "$M_SCRATCH/www" > /dev/null 2>&1 &
fi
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

# Keys, sent in one call: each call is a keyboard of its own, and the
# window loses the keyboard as it ends.
keys() { wtype -s 400 "$@" -s 400; }

if [ "$M_PLAY" = 1 ]; then
    # The second of the quick picks on Home: the made-up service has timed
    # lyrics for it.
    keys -M ctrl -k 1 -m ctrl -s 800 -k Down -s 100 -k Return
    for _ in $(seq 50); do
        case "$(mpris)" in *Playing*) break ;; esac
        sleep 0.2
    done
    case "$(mpris)" in
        *Playing*) ;;
        *) echo "the song did not start: $(mpris)" >&2; tail -20 "$M_SCRATCH/log" >&2; exit 1 ;;
    esac
fi

if [ "$M_TOUR" = 1 ]; then
    keys -M ctrl -k 2 -s 1500 -k 3 -s 1500 -k 4 -s 1500 -k 5 -s 1500 -k comma -s 1500 \
        -M shift -k d -m shift -s 1500 -k 1 -s 1500 -m ctrl
fi
if [ "$M_LYRICS" = 1 ]; then keys -M ctrl -k l -m ctrl; fi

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
if [ -n "$M_SHOT" ]; then grim "$M_SHOT"; fi

echo "== ${M_LABEL:-$M_BINARY}"
awk "
    /^Rss:/ {rss = \$2} /^Pss:/ {pss = \$2} /^Pss_Anon:/ {anon = \$2}
    /^AnonHugePages:/ {huge = \$2} /^SwapPss:/ {swapped = \$2} /^Private_Dirty:/ {dirty = \$2}
    END {
        printf \"resident         %7.1f MB\n\", rss / 1024
        printf \"proportional     %7.1f MB\n\", pss / 1024
        printf \"anonymous        %7.1f MB\n\", anon / 1024
        printf \"private dirty    %7.1f MB\n\", dirty / 1024
        printf \"in huge pages    %7.1f MB\n\", huge / 1024
        if (swapped > 0) printf \"swapped out      %7.1f MB: the computer is short of memory, and the figures above are too small\n\", swapped / 1024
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

# Anonymous memory in kilobytes, what is swapped out included: what grows
# would otherwise look as if it shrank on a busy computer.
held() { awk "/^(Pss_Anon|SwapPss):/ {sum += \$2} END {print sum}" /proc/"$pid"/smaps_rollup; }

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
    anon_before=$(held)
    sleep "$M_GROW"
    mapped > "$M_SCRATCH/maps-after"
    anon_after=$(held)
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
    anonymous() { held | awk "{printf \"%.1f\", \$1 / 1024}"; }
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

unshare --map-current-user --keep-caps -n -p -f --mount-proc --kill-child \
    dbus-run-session -- bash -c "$inside" 3>&2 2> "$scratch/bus"
