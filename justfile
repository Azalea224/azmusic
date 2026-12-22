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

# All tests.
test:
    cargo test --workspace

# Tests for the crates that need neither Qt nor libmpv.
test-core:
    cargo test --workspace --exclude azmusic-ui-qt --exclude azmusic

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
