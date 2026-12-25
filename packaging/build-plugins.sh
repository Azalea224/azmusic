#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds the plugins in plugins/ into folders azmusic can load: each a
# folder named after the plugin, holding plugin.toml and plugin.wasm.
#
#   packaging/build-plugins.sh [output-directory] [plugin-id ...]
#   packaging/build-plugins.sh --add-target
#
# The output directory defaults to target/plugins. With no ids every plugin
# is gathered, which is what a development build wants; a package names the
# ones it ships (`lyrics-overlay sleep-timer`: the example stays out, so
# that someone following the plugin guide does not meet a second plugin of
# that id).
#
# Needs Rust's WebAssembly target, for the Rust that builds: with rustup
# `rustup target add wasm32-wasip2`, or a distribution's package of it
# (rust-wasm on Arch Linux). `--add-target` only makes sure of that and
# builds nothing: with rustup it adds the target, which asks the network,
# so a package calls it where it fetches its sources and not where it
# builds.

set -euo pipefail

target=wasm32-wasip2

# Whether the Rust that is to build has the target. rustc names the folder
# whether or not anything is in it.
has_target() {
  local lib
  lib=$(rustc --print target-libdir --target "$target" 2>/dev/null) && [[ -d $lib ]]
}

# The name of the toolchain that is to build, when it is one of rustup's.
# Which one that is depends on where this runs and on RUSTUP_TOOLCHAIN (a
# package asks for `stable` whatever the default is), so `rustup target
# add` with no toolchain named may well add to another one.
rustup_toolchain() {
  local theirs
  command -v rustup >/dev/null || return 1
  theirs=$(rustup which rustc 2>/dev/null) || return 1
  [[ $theirs == "$(rustc --print sysroot 2>/dev/null)/bin/rustc" ]] || return 1
  basename "$(dirname "$(dirname "$theirs")")"
}

missing_target() {
  local toolchain
  echo "the $target target is not installed for the Rust that builds this ($(rustc --print sysroot 2>/dev/null || echo 'no rustc was found'))" >&2
  if toolchain=$(rustup_toolchain); then
    echo "run: rustup target add --toolchain $toolchain $target" >&2
  else
    echo "install your distribution's package of it (rust-wasm on Arch Linux)" >&2
  fi
  exit 1
}

if [[ ${1-} == --add-target ]]; then
  if ! has_target && toolchain=$(rustup_toolchain); then
    echo "adding the $target target to $toolchain"
    rustup target add --toolchain "$toolchain" "$target" || true
  fi
  has_target || missing_target
  exit 0
fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out=${1:-$root/target/plugins}
shift || true
mkdir -p "$out"
out=$(cd "$out" && pwd)
build=$root/target/plugins-build

has_target || missing_target

# A package is built with the flags of the machine it is for, and makepkg
# hands them over in RUSTFLAGS: `-C target-cpu=native` on some systems.
# WebAssembly has no such processor, and rustc says so once for every
# feature of it and every crate, thousands of lines that mean nothing.
# Those two flags are left out here; every other flag is passed on.
if [[ -n ${RUSTFLAGS-} ]]; then
  read -ra given <<<"$RUSTFLAGS"
  kept=()
  for ((i = 0; i < ${#given[@]}; i++)); do
    case ${given[i]} in
      -Ctarget-cpu=* | -Ctarget-feature=*) continue ;;
      -C)
        case ${given[i + 1]-} in
          target-cpu=* | target-feature=*)
            i=$((i + 1))
            continue
            ;;
        esac
        ;;
    esac
    kept+=("${given[i]}")
  done
  export RUSTFLAGS="${kept[*]}"
fi

cd "$root/plugins"
# The target directory is given outright so that a CARGO_TARGET_DIR in the
# environment, as makepkg sets up, does not move what is gathered below.
cargo build --release --locked --target "$target" --target-dir "$build"

if (($# == 0)); then
  set -- $(for manifest in */plugin.toml; do dirname "$manifest"; done)
fi
for id in "$@"; do
  built=$build/$target/release/azmusic_plugin_${id//-/_}.wasm
  install -Dm644 "$id/plugin.toml" "$out/$id/plugin.toml"
  install -Dm644 "$built" "$out/$id/plugin.wasm"
  echo "built $out/$id"
done
