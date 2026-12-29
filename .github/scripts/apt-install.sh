#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Installs Ubuntu packages on one of GitHub's machines without waiting for
# a slow mirror.
#
#   .github/scripts/apt-install.sh package ...
#
# apt goes on to the next mirror when one stops sending, not when one is
# slow, and now and then a machine is given one that sends 60 kB a second:
# half a minute's work then takes ten to twenty
# (https://github.com/actions/runner-images/issues/14823). So what is
# fetched is given a time. When it runs out, the mirror apt asks first is
# struck off the machine's list and apt asks the next; what has arrived is
# kept. The last try may take as long as it needs, since a slow build is
# better than a failed one.
#
# The ARM machines have no such list, and Ubuntu has one set of servers for
# them: there a new try is only a new connection, often to another of them.

set -euo pipefail

mirrors=/etc/apt/apt-mirrors.txt

# In seconds. Usually it is 5 to 10 for the lists, and for the packages 5,
# or 35 on ARM.
lists_limit=60
packages_limit=90

if [ $# -eq 0 ]; then
  echo "usage: $0 package ..." >&2
  exit 2
fi

root=()
[ "$(id -u)" -eq 0 ] || root=(sudo)

# apt-get, ended after so many seconds; 0 is no limit.
apt_get() { # seconds, apt-get's arguments
  "${root[@]}" env DEBIAN_FRONTEND=noninteractive \
    timeout --kill-after=10 "$1" apt-get "${@:2}"
}

# Strikes the mirror apt asks first, which is the one with the lowest
# number, off the list, unless it is the only one.
next_mirror() {
  local first rest
  [ -s "$mirrors" ] || return 0
  first=$(awk '!/^[[:space:]]*(#|$)/ {
      number = match($0, /priority:[0-9]+/) ? substr($0, RSTART + 9, RLENGTH - 9) + 0 : 1e9
      if (!found++ || number < lowest) { lowest = number; first = $1 }
    } END { print first }' "$mirrors")
  rest=$(awk -v first="$first" '!/^[[:space:]]*(#|$)/ && $1 != first' "$mirrors")
  [ -n "$rest" ] || return 0
  printf '%s\n' "$rest" | "${root[@]}" tee "$mirrors" > /dev/null
  echo "::notice::Leaving the mirror $first for the next one"
}

# Fetches with apt-get: twice within the limit, then without one.
fetch() { # seconds, apt-get's arguments
  local status
  for _ in 1 2; do
    status=0
    apt_get "$@" || status=$?
    case $status in
      0) return 0 ;;
      124 | 137) echo "::warning::apt-get $2 was not done after $1 seconds" ;;
      *) echo "::warning::apt-get $2 failed ($status)" ;;
    esac
    next_mirror
  done
  apt_get 0 "${@:2}"
}

fetch "$lists_limit" update
fetch "$packages_limit" install --yes --no-install-recommends --download-only "$@"
# Everything is here: this asks no mirror, and is never ended half way.
apt_get 0 install --yes --no-install-recommends --no-download "$@"
