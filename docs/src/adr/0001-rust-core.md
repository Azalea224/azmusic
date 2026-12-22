# 1. A Rust core

**Status:** Accepted, December 2026.

## Context

The project owner asked for a native rewrite in "Rust or Qt, whichever is
better". The application's hard problems are not in the interface. They are:
talking to YouTube Music's unpublished interface, resolving audio streams,
running third-party plugins safely, and integrating with the Linux desktop.

For each of those, maintained libraries exist in Rust and not in C++:

- `ytmapi-rs` for YouTube Music's catalogue, search and library
- `wasmtime` for sandboxed plugins
- `mpris-server`, `ksni`, `ashpd` and `zbus` for desktop integration

A C++ core would mean writing and maintaining a YouTube Music client from
nothing, or embedding Python as KDE's AudioTube does.

## Decision

Everything except the interface is written in Rust, as a Cargo workspace of
small crates with one-way dependencies.

## Consequences

- The fragile, security-sensitive parts (parsing untrusted responses,
  running plugins, handling sign-in cookies) are in a memory-safe language.
- The core builds and tests with `cargo` alone, with no Qt installed.
- The interface toolkit is a separate decision ([record 2](0002-ui-toolkit.md)),
  and choosing Qt for it means a language boundary that has to be kept
  narrow.
- Contributors need Rust. That narrows the pool compared with a web stack,
  and widens it compared with C++/Qt alone.
