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
#   packaging/release-signing.sh sign <key.pem> <SHA256SUMS> [SHA256SUMS.sig]
#       Signs the list of checksums. The signature is written beside it
#       unless a third argument says where, and is checked before the
#       command returns.
#   packaging/release-signing.sh verify <public> <SHA256SUMS> <SHA256SUMS.sig>
#       Says whether a line of the signature file is the key's signature of
#       the list. <public> is the base64 `public` prints, or a key file.
#
# The signature is Ed25519 over the whole of SHA256SUMS, its 64 bytes in
# base64 on one line. A signature file may hold several lines, one for
# each key: append a second `sign`'s output to sign with two.
#
# Needs openssl 3 or newer, and nothing else. It asks the network nothing
# and reads no file but the ones it is given. Keep the key away from
# GitHub and from the machine that builds the release.

set -euo pipefail

usage() {
    sed -n '5,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

# The public half of the key in file $1, as base64 of its 32 bytes. The
# DER form of an Ed25519 public key ends in exactly those bytes.
public_of() {
    openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | base64 -w0
}

# Writes the public key whose base64 is $1 to the PEM file $2. The twelve
# bytes in front are what every Ed25519 public key's DER form starts with.
pem_from_base64() {
    local raw
    raw=$(printf '%s' "$1" | base64 -d | od -An -v -tx1 | tr -d ' \n')
    [ "${#raw}" -eq 64 ] || fail "that is not the base64 of a 32-byte key"
    local escaped
    escaped=$(printf '%s' "302a300506032b6570032100$raw" | sed 's/../\\x&/g')
    # shellcheck disable=SC2059 # the escapes are the point
    printf "$escaped" >"$2.der"
    openssl pkey -pubin -inform DER -in "$2.der" -out "$2"
}

# Whether a line of the signature file $3 is the signature of $2 by the
# public key in the PEM file $1.
verifies() {
    local line scratch=$4
    while IFS= read -r line || [ -n "$line" ]; do
        line=${line//[[:space:]]/}
        case $line in '' | '#'*) continue ;; esac
        printf '%s' "$line" | base64 -d >"$scratch/signature" 2>/dev/null || continue
        if openssl pkeyutl -verify -pubin -inkey "$1" -rawin -in "$2" \
            -sigfile "$scratch/signature" >/dev/null 2>&1; then
            return 0
        fi
    done <"$3"
    return 1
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
    printf 'crates/azmusic-integrations/src/updater/signature.rs:\n\n    "%s",\n' "$(public_of "$2")"
    ;;
public)
    [ $# -eq 2 ] || usage
    printf '%s\n' "$(public_of "$2")"
    ;;
sign)
    [ $# -eq 3 ] || [ $# -eq 4 ] || usage
    key=$2 list=$3 out=${4:-$3.sig}
    [ -s "$list" ] || fail "$list is missing or empty"
    grep -Eq '^[0-9a-f]{64}  \*?azmusic-.*\.AppImage$' "$list" ||
        fail "$list names no AppImage: is it the release's SHA256SUMS?"
    openssl pkeyutl -sign -inkey "$key" -rawin -in "$list" | base64 -w0 >"$scratch/line"
    printf '\n' >>"$scratch/line"
    openssl pkey -in "$key" -pubout -out "$scratch/public.pem"
    verifies "$scratch/public.pem" "$list" "$scratch/line" "$scratch" ||
        fail "the signature just made does not verify; nothing was written"
    cp -- "$scratch/line" "$out"
    printf 'Signed %s for the key %s\ninto %s\n' "$list" "$(public_of "$key")" "$out"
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
