#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Makes and checks the signature a release carries, which the AppImage's
# updater checks before it replaces itself (decision record 10, and
# crates/azmusic-integrations/src/updater/signature.rs).
#
#   packaging/release-signing.sh new-key <key.pem>
#       Makes a signing key, in a file only its owner can read, and prints
#       its public half as it goes into RELEASE_KEYS.
#   packaging/release-signing.sh public <key.pem>
#       Prints the public half of a key.
#   packaging/release-signing.sh sign <key.pem> <version> <SHA256SUMS> [SHA256SUMS.sig]
#       Signs the list of checksums of the release of <version> (1.2.3, no
#       "v"), once it has checked the list: see below. The signature is
#       written beside the list unless a fourth argument says where,
#       replacing one that is there.
#   packaging/release-signing.sh verify <public> <SHA256SUMS> <SHA256SUMS.sig>
#       Says whether the signature file holds the key's signature of the
#       list, read as azmusic reads it. <public> is the base64 `public`
#       prints, or a key file.
#
# The signature is Ed25519 over the whole of SHA256SUMS, its 64 bytes in
# base64 on one line. A signature file may hold several lines, one for
# each key: append a second `sign`'s output to sign with two. azmusic
# reads the first eight.
#
# A signature says who wrote a list, not what is in it, so `sign` refuses
# a list it would be a mistake to sign:
#   - every line must be exactly what sha256sum writes, and no file may be
#     named twice;
#   - every AppImage in it must be azmusic-<version>-<arch>.AppImage, and
#     there must be one: a line for another version's AppImage would let
#     this signature vouch for that file under that version's tag;
#   - every file it names must be beside it and match its sum, so download
#     all of the release's files, not only the list;
#   - <version> must be a full release. An azmusic with the key installs
#     no pre-release, signed or not.
# It does not check where the files came from. That is the attestation's
# job, and yours: see "Signing a release" in the maintainer handbook.
#
# Needs openssl 3 or newer and coreutils. It asks the network nothing and
# reads no file but the ones it is given and the ones the list names. Keep
# the key away from GitHub and from the machine that builds the release.

set -euo pipefail
export LC_ALL=C

usage() {
    sed -n '5,22p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

# What every Ed25519 public key's DER form starts with, in hex: twelve
# bytes, and the key's own thirty-two follow.
ed25519=302a300506032b6570032100

# The public half of the key in file $1, as base64 of its 32 bytes. A key
# of another kind is refused: its last 32 bytes would look like a key too.
public_of() {
    local der
    der=$(openssl pkey -in "$1" -pubout -outform DER 2>/dev/null | od -An -v -tx1 | tr -d ' \n') ||
        fail "$1 could not be read as a key"
    [ "${#der}" -eq 88 ] && [ "${der:0:24}" = "$ed25519" ] ||
        fail "$1 is not an Ed25519 key"
    local escaped
    escaped=$(printf '%s' "${der:24}" | sed 's/../\\x&/g')
    # shellcheck disable=SC2059 # the escapes are the point
    printf "$escaped" | base64 -w0
}

# Writes the public key whose base64 is $1 to the PEM file $2.
pem_from_base64() {
    local raw
    raw=$(printf '%s' "$1" | base64 -d 2>/dev/null | od -An -v -tx1 | tr -d ' \n') || raw=
    [ "${#raw}" -eq 64 ] || fail "that is not the base64 of a 32-byte key"
    local escaped
    escaped=$(printf '%s' "$ed25519$raw" | sed 's/../\\x&/g')
    # shellcheck disable=SC2059 # the escapes are the point
    printf "$escaped" >"$2.der"
    openssl pkey -pubin -inform DER -in "$2.der" -out "$2"
}

# Whether the signature file $3 holds the signature of $2 by the public
# key in the PEM file $1, read as azmusic reads one: the first eight lines
# that are not blank or a comment, each the base64 of 64 bytes with
# nothing inside it.
verifies() {
    local line scratch=$4 tried=0
    while IFS= read -r line || [ -n "$line" ]; do
        line=${line#"${line%%[![:space:]]*}"}
        line=${line%"${line##*[![:space:]]}"}
        case $line in '' | '#'*) continue ;; esac
        tried=$((tried + 1))
        [ "$tried" -le 8 ] || break
        case $line in *[!A-Za-z0-9+/=]*) continue ;; esac
        printf '%s' "$line" | base64 -d >"$scratch/signature" 2>/dev/null || continue
        [ "$(wc -c <"$scratch/signature")" -eq 64 ] || continue
        if openssl pkeyutl -verify -pubin -inkey "$1" -rawin -in "$2" \
            -sigfile "$scratch/signature" >/dev/null 2>&1; then
            return 0
        fi
    done <"$3"
    return 1
}

# Stops unless the list $2 is one to sign for the release of version $1,
# with the files it names in the folder $3. The rules are the ones azmusic
# reads a signed list by (`checksum_in_signed` in signature.rs), and then
# some.
check_list() {
    local version=$1 list=$2 folder=$3 line name stem number=0 appimages=0
    local -A seen=()
    case $version in
    '' | *[!0-9.]* | .* | *. | *..*) fail "$version is not a full release's version, such as 1.2.3" ;;
    esac
    [ -s "$list" ] || fail "the list is missing or empty"
    [ -z "$(tail -c 1 "$list")" ] || fail "the list does not end in a newline"
    while IFS= read -r line; do
        number=$((number + 1))
        [[ $line =~ ^[0-9a-f]{64}(\ \ |\ \*)([[:graph:]]+)$ ]] ||
            fail "line $number is not a line sha256sum writes"
        name=${BASH_REMATCH[2]}
        case $name in *\\* | */*) fail "line $number names a file oddly: $name" ;; esac
        [ -z "${seen[$name]:-}" ] || fail "the list names $name twice"
        seen[$name]=1
        case $name in
        *.AppImage)
            stem=${name%.AppImage}
            case $stem in
            "azmusic-$version-"*) ;;
            *) fail "the list names an AppImage that is not version $version's: $name" ;;
            esac
            stem=${stem#"azmusic-$version-"}
            case $stem in
            '' | *[!A-Za-z0-9_]*) fail "the list names an AppImage that is not version $version's: $name" ;;
            esac
            appimages=$((appimages + 1))
            ;;
        esac
    done <"$list"
    [ "$appimages" -ge 1 ] || fail "the list names no AppImage: is it the release's SHA256SUMS?"
    (cd -- "$folder" && sha256sum --check --strict --quiet -- "$list") ||
        fail "a file the list names is not beside it, or is not the file it names; nothing was signed"
}

[ $# -ge 1 ] || usage
command -v openssl >/dev/null || fail "openssl is not installed"

scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

case $1 in
new-key)
    [ $# -eq 2 ] || usage
    [ ! -e "$2" ] || fail "$2 is already there, and is left alone"
    (umask 077 && openssl genpkey -algorithm ed25519 -out "$2")
    printf 'The signing key is in %s. Keep it off GitHub, and keep a copy:\n' "$2"
    printf 'without it no AppImage that knows this key takes another update.\n\n'
    printf 'Its public half, for RELEASE_KEYS in\n'
    public=$(public_of "$2")
    printf 'crates/azmusic-integrations/src/updater/signature.rs:\n\n    "%s",\n' "$public"
    ;;
public)
    [ $# -eq 2 ] || usage
    public=$(public_of "$2")
    printf '%s\n' "$public"
    ;;
sign)
    [ $# -eq 4 ] || [ $# -eq 5 ] || usage
    key=$2 version=$3 list=$4 out=${5:-$4.sig}
    public=$(public_of "$key")
    [ -f "$list" ] || fail "$list is not there"
    # A copy, so that what is checked is what is signed.
    cp -- "$list" "$scratch/list"
    check_list "$version" "$scratch/list" "$(dirname -- "$list")"
    openssl pkeyutl -sign -inkey "$key" -rawin -in "$scratch/list" | base64 -w0 >"$scratch/line"
    printf '\n' >>"$scratch/line"
    openssl pkey -in "$key" -pubout -out "$scratch/public.pem"
    verifies "$scratch/public.pem" "$scratch/list" "$scratch/line" "$scratch" ||
        fail "the signature just made does not verify; nothing was written"
    cp -- "$scratch/line" "$out"
    printf 'Signed %s, the list of version %s, for the key %s\ninto %s\n' \
        "$list" "$version" "$public" "$out"
    ;;
verify)
    [ $# -eq 4 ] || usage
    if [ -f "$2" ]; then
        openssl pkey -in "$2" -pubout -out "$scratch/public.pem" 2>/dev/null ||
            openssl pkey -pubin -in "$2" -out "$scratch/public.pem"
    else
        pem_from_base64 "$2" "$scratch/public.pem"
    fi
    if verifies "$scratch/public.pem" "$3" "$4" "$scratch"; then
        printf 'Good: %s is signed by that key.\n' "$3"
    else
        fail "NOT signed by that key: $3"
    fi
    ;;
*)
    usage
    ;;
esac
