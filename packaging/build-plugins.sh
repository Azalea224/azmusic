#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds the plugins in plugins/ into folders azmusic can load: each a
# folder named after the plugin, holding plugin.toml and plugin.wasm.
#
#   packaging/build-plugins.sh [output-directory] [plugin-id ...]
#
# The output directory defaults to target/plugins. With no ids every plugin
# is gathered, which is what a development build wants; a package names the
# ones it ships (`lyrics-overlay sleep-timer`: the example stays out, so
# that someone following the plugin guide does not meet a second plugin of
# that id).
#
# Needs Rust's WebAssembly target: `rustup target add wasm32-wasip2`, or a
# distribution's package of it (rust-wasm on Arch Linux).

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out=${1:-$root/target/plugins}
shift || true
mkdir -p "$out"
out=$(cd "$out" && pwd)
build=$root/target/plugins-build

if ! rustc --print target-libdir --target wasm32-wasip2 >/dev/null 2>&1 ||
  [[ ! -d $(rustc --print target-libdir --target wasm32-wasip2) ]]; then
  echo "the wasm32-wasip2 target is not installed; run: rustup target add wasm32-wasip2" >&2
  exit 1
fi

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
cargo build --release --locked --target wasm32-wasip2 --target-dir "$build"

if (($# == 0)); then
  set -- $(for manifest in */plugin.toml; do dirname "$manifest"; done)
fi
for id in "$@"; do
  built=$build/wasm32-wasip2/release/azmusic_plugin_${id//-/_}.wasm
  install -Dm644 "$id/plugin.toml" "$out/$id/plugin.toml"
  install -Dm644 "$built" "$out/$id/plugin.wasm"
  echo "built $out/$id"
done
