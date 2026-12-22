// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Rust SDK for azmusic plugins.
//!
//! This crate is a placeholder until milestone 5. It will wrap the bindings
//! generated from the WIT file in `azmusic-plugin-api` in an idiomatic Rust
//! API, so a plugin author implements a trait instead of handling raw
//! component exports.
//!
//! Until then, the API itself is the thing to read: see [`WIT`].

pub use azmusic_plugin_api::{API_VERSION, WIT};
