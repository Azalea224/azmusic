# Common tasks. Install `just` with `cargo install just`, then run `just`
# to list them.

default:
    @just --list

# Run the app.
run *args:
    cargo run -- {{args}}

# Everything CI checks, in the order that fails fastest.
check: fmt-check lint test qml-lint smoke

# Format Rust.
fmt:
    cargo fmt --all

# Fail if anything is unformatted.
fmt-check:
    cargo fmt --all --check

# Clippy with warnings as errors.
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Lint the QML files. Needs a build first, for the generated type
# information. Set QMLLINT if `qmllint` is not on your PATH, for example
# QMLLINT=/usr/lib/qt6/bin/qmllint on Debian and Ubuntu.
qml-lint:
    cargo build -p azmusic-ui-qt
    {{ env_var_or_default("QMLLINT", "qmllint") }} -I target/cxxqt/qml_modules crates/azmusic-ui-qt/qml/*.qml

# Check the interface starts and loads, without a display.
smoke:
    cargo build -p azmusic
    AZMUSIC_QUIT_AFTER_START=1 QT_QPA_PLATFORM=offscreen timeout 60 target/debug/azmusic
    AZMUSIC_QUIT_AFTER_START=1 QT_QPA_PLATFORM=offscreen timeout 60 target/debug/azmusic --demo

# All tests. The plugin host's tests build a plugin to run, which needs
# the WebAssembly target (rustup target add wasm32-wasip2); without it
# they are passed over, unless AZMUSIC_REQUIRE_PLUGINS=1 says to fail.
test:
    cargo test --workspace

# Tests for the crates that need neither Qt nor libmpv.
test-core:
    cargo test --workspace --exclude azmusic-ui-qt --exclude azmusic

# What a release build costs while a song of the made-up catalogue plays:
# memory, threads, processor time and wake-ups, on a display and a session
# bus of its own. `just measure --help` lists the options. Run `just
# plugins` first to have Lyrics Overlay in the figures.
measure *args:
    cargo build --release -p azmusic
    scripts/measure.sh {{args}} target/release/azmusic

# Search live YouTube Music and resolve the first result's audio.
probe text:
    cargo run -p azmusic-provider-ytmusic --example probe -- --resolve "{{ text }}"

# Licence, advisory and source checks on dependencies. Needs cargo-deny.
deny:
    cargo deny check

# Check every file has licence information. Needs the `reuse` tool.
reuse:
    reuse lint

# Build the documentation site into docs/book. Needs mdbook.
docs:
    mdbook build docs

# Serve the documentation site with live reload.
docs-serve:
    mdbook serve docs --open

# Build the first-party plugins into target/plugins/<id>/, each a folder
# with plugin.toml and plugin.wasm, as azmusic loads them. Needs the
# WebAssembly target: rustup target add wasm32-wasip2. To run a development
# build with them: AZMUSIC_PLUGINS=$PWD/target/plugins just run
plugins:
    packaging/build-plugins.sh

# Format, lint and test the plugins themselves. Needs the WebAssembly
# target, as `plugins` does.
check-plugins:
    cd plugins && cargo fmt --all --check
    cd plugins && cargo clippy --all-targets --locked -- -D warnings
    cd plugins && cargo test --locked --target {{ `rustc -vV | sed -n 's/host: //p'` }}
