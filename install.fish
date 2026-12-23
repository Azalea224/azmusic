#!/usr/bin/env fish
# SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds azmusic from this checkout and installs it for the current user on
# Arch Linux. Run it from anywhere:
#
#     ./install.fish
#
# It installs missing packages with pacman (which asks before it changes
# anything), builds a release executable, and copies it with its launcher
# entry and icon under ~/.local. Nothing outside the prefix is written.
# `./install.fish --uninstall` removes what it copied.

set -g app_id io.github.azalea224.azmusic
set -g repo (path resolve (status dirname))

# What the build and the app need, all from Arch's own repositories.
# azmusic links the system's Qt, mpv and OpenSSL. qt6-wayland lets it run
# natively on Wayland; deno is the JavaScript runtime yt-dlp needs for
# YouTube.
set -g packages base-devel openssl qt6-base qt6-declarative qt6-wayland \
    mpv yt-dlp deno

function say
    set_color --bold; echo "==> $argv"; set_color normal
end

function fail
    set_color red; echo "error: $argv" >&2; set_color normal
    exit 1
end

function usage
    echo "Usage: ./install.fish [options]

Builds azmusic and installs it for the current user (Arch Linux).

Options:
  --prefix DIR   Install under DIR instead of ~/.local
  --no-deps      Do not install packages with pacman
  --uninstall    Remove an installed azmusic from the prefix
  -h, --help     Show this help"
end

argparse h/help 'prefix=' no-deps uninstall -- $argv
or begin
    usage >&2
    exit 2
end

if set -q _flag_help
    usage
    exit 0
end

set -g prefix $HOME/.local
if set -q _flag_prefix
    set prefix (path resolve $_flag_prefix)
end

set -g bin $prefix/bin/azmusic
set -g desktop $prefix/share/applications/$app_id.desktop
set -g icon $prefix/share/icons/hicolor/scalable/apps/$app_id.svg
set -g metainfo $prefix/share/metainfo/$app_id.metainfo.xml
# The plugins that ship with azmusic; it looks for them beside itself.
set -g plugins $prefix/lib/azmusic/plugins

# Launchers and icon themes keep caches; refresh them where the tools exist.
function refresh_caches
    if command -q update-desktop-database
        update-desktop-database -q $prefix/share/applications 2>/dev/null
    end
    if command -q gtk-update-icon-cache
        gtk-update-icon-cache -q -t -f $prefix/share/icons/hicolor 2>/dev/null
    end
    return 0
end

if set -q _flag_uninstall
    say "Removing azmusic from $prefix"
    for file in $bin $desktop $icon $metainfo
        if test -e $file
            rm -- $file
            echo "removed $file"
        end
    end
    if test -d $plugins
        rm -r -- $plugins
        rmdir --ignore-fail-on-non-empty -- (path dirname $plugins)
        echo "removed $plugins"
    end
    refresh_caches
    echo "Settings and sign-in data, if any, are left in ~/.config/azmusic."
    exit 0
end

test -f $repo/Cargo.toml -a -d $repo/crates/azmusic
or fail "run this from an azmusic checkout; $repo does not look like one"

# --- packages --------------------------------------------------------------

if not set -q _flag_no_deps
    command -q pacman
    or fail "pacman was not found. This script is for Arch Linux; on another
       system install the packages listed in README.md and use --no-deps."

    set -l wanted $packages
    # Arch's own Rust is all the build needs. If rustup is already there,
    # it is used instead (the two packages cannot both be installed).
    if not command -q cargo
        set -a wanted rust
    end
    # The plugins are WebAssembly. Arch's Rust gets that target from a
    # package; rustup is asked for it further down.
    if not command -q rustup
        set -a wanted rust-wasm
    end

    set -l missing
    for package in $wanted
        # -Qq answers for a package or a group (base-devel is a group).
        if not pacman -Qq $package >/dev/null 2>&1
            and not pacman -Qqg $package >/dev/null 2>&1
            set -a missing $package
        end
    end

    if test (count $missing) -gt 0
        say "Installing packages: $missing"
        sudo pacman -S --needed $missing
        or fail "pacman did not finish"
    else
        say "All packages are already installed"
    end
end

command -q cargo
or fail "cargo was not found. Install the rust package, or run without --no-deps."

# A fresh rustup has no compiler yet; Arch's rust package always does.
pushd $repo
if not cargo --version >/dev/null 2>&1
    if command -q rustup
        say "Installing stable Rust with rustup"
        rustup toolchain install stable
        or fail "rustup could not install stable Rust"
    else
        fail "cargo is installed but does not run"
    end
end
popd

# --- build -----------------------------------------------------------------

# The build looks for Qt's qmake. Point it at Qt 6 unless already told.
if not set -q QMAKE
    for candidate in qmake6 qmake-qt6
        if command -q $candidate
            set -gx QMAKE (command -s $candidate)
            break
        end
    end
end

say "Building azmusic (the first build takes a few minutes)"
cargo build --release --locked --package azmusic --manifest-path $repo/Cargo.toml
or fail "the build failed"

# CARGO_TARGET_DIR moves the output; ask cargo rather than guess.
set -l target $repo/target
if set -q CARGO_TARGET_DIR
    set target $CARGO_TARGET_DIR
end
test -x $target/release/azmusic
or fail "the build finished but $target/release/azmusic is missing"

# The plugins that ship with azmusic. It runs without them, so a build
# that cannot make them is not a failed install.
set -l built_plugins $target/plugins-install
if command -q rustup
    and not test -d (rustc --print target-libdir --target wasm32-wasip2 2>/dev/null; or echo /nonexistent)
    say "Adding Rust's WebAssembly target with rustup"
    rustup target add wasm32-wasip2
end
say "Building the plugins"
rm -rf $built_plugins
if not $repo/packaging/build-plugins.sh $built_plugins lyrics-overlay sleep-timer
    echo "The plugins could not be built; azmusic is installed without them." >&2
    set built_plugins
end

# --- install ---------------------------------------------------------------

say "Installing to $prefix"
install -Dm755 $target/release/azmusic $bin
install -Dm644 $repo/packaging/linux/$app_id.svg $icon
install -Dm644 $repo/packaging/linux/$app_id.metainfo.xml $metainfo
rm -rf $plugins
for plugin in $built_plugins/*/
    set -l name (path basename $plugin)
    install -Dm644 -t $plugins/$name $plugin/plugin.toml $plugin/plugin.wasm
end
# The launcher must work even when the prefix's bin is not on PATH.
mkdir -p (path dirname $desktop)
sed "s|^Exec=azmusic|Exec=$bin|" $repo/packaging/linux/$app_id.desktop >$desktop
chmod 644 $desktop
refresh_caches

set -l installed ($bin --version 2>/dev/null)
or fail "$bin was installed but does not start"
say "Installed $installed"

if not contains -- $prefix/bin $PATH
    echo
    echo "$prefix/bin is not on your PATH. To add it:"
    echo "    fish_add_path $prefix/bin"
end
if not command -q yt-dlp
    echo
    echo "yt-dlp was not found. Search will work, but nothing will play."
end
