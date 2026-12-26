#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Makes the two Arch packages' files as a release carries them: each
# PKGBUILD in a folder of its own, packed, ready for `makepkg`.
#
#   packaging/arch/release-files.sh <version> <sum> <commit> <folder>
#
# <version> is the tag's, without the "v"; <sum> is the SHA-256 of the
# source archive GitHub makes for the tag, which is what the PKGBUILD
# downloads and which nobody knows before the tag is pushed; <commit>
# is the commit the tag is on; <folder> is where the two files go:
#
#   azmusic-<version>-archlinux.tar.gz      azmusic/PKGBUILD, with the sum
#   azmusic-git-<version>-archlinux.tar.gz  azmusic-git/PKGBUILD
#
# The release workflow runs it. Nothing here needs Arch or makepkg.
set -euo pipefail

if [ "$#" -ne 4 ]; then
  sed -n '5,17s/^# \{0,1\}//p' "$0" >&2
  exit 2
fi
version=$1 sum=$2 commit=$3 out=$4
here=$(cd "$(dirname "$0")" && pwd)

case "$version" in
  '' | *[!0-9A-Za-z.+-]*) echo "not a version: $version" >&2; exit 2 ;;
esac
case "$sum" in
  *[!0-9a-f]*) echo "not a SHA-256 sum: $sum" >&2; exit 2 ;;
esac
if [ "${#sum}" -ne 64 ]; then
  echo "not a SHA-256 sum: $sum" >&2
  exit 2
fi
case "$commit" in
  *[!0-9a-f]*) echo "not a commit: $commit" >&2; exit 2 ;;
esac
if [ "${#commit}" -lt 7 ]; then
  echo "not a commit: $commit" >&2
  exit 2
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/azmusic" "$work/azmusic-git"

# The tagged package: it must name the version it is released as, and
# gets the checksum of what it downloads.
tagged=$here/azmusic/PKGBUILD
if ! grep -qxF "_pkgver=$version" "$tagged"; then
  echo "$tagged does not say _pkgver=$version" >&2
  exit 1
fi
if [ "$(grep -cxF "sha256sums=('SKIP')" "$tagged")" -ne 1 ]; then
  echo "$tagged has no one line sha256sums=('SKIP') to replace" >&2
  exit 1
fi
sed "s/^sha256sums=('SKIP')\$/sha256sums=('$sum')/" "$tagged" > "$work/azmusic/PKGBUILD"
grep -qxF "sha256sums=('$sum')" "$work/azmusic/PKGBUILD"

# The development package builds whatever main is by then; its version
# line says the release it was handed out with, and makepkg writes the
# real one as it builds.
latest=$here/azmusic-git/PKGBUILD
if [ "$(grep -c '^pkgver=' "$latest")" -ne 1 ]; then
  echo "$latest has no one pkgver line to replace" >&2
  exit 1
fi
described=${version//-/.}.r0.g${commit:0:7}
sed "s/^pkgver=.*\$/pkgver=$described/" "$latest" > "$work/azmusic-git/PKGBUILD"
grep -qxF "pkgver=$described" "$work/azmusic-git/PKGBUILD"

# The same bytes for the same input, whoever packs it and when.
pack() {
  tar --create --directory "$work" --sort=name --mtime=@0 \
    --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX "$1" |
    gzip --no-name > "$out/$2"
}
pack azmusic "azmusic-$version-archlinux.tar.gz"
pack azmusic-git "azmusic-git-$version-archlinux.tar.gz"
