// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A small store of text values, private to the plugin and kept between
//! runs. Needs no permission.
//!
//! It is meant for settings and a little state, not for caching replies.

use crate::bindings::azmusic::plugin::storage as host;

/// The value kept under `key`, if there is one.
pub fn get(key: &str) -> Option<String> {
    host::get(key)
}

/// Keeps `value` under `key`, replacing what was there.
pub fn set(key: &str, value: &str) {
    host::set(key, value);
}

/// Forgets what is kept under `key`.
pub fn remove(key: &str) {
    host::remove(key);
}

/// The switch kept under `key`, or `default` if it was never set.
pub fn get_flag(key: &str, default: bool) -> bool {
    match get(key).as_deref() {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    }
}

/// Keeps a switch under `key`, as `"true"` or `"false"`: the same text a
/// toggle passes to [`Plugin::action`](crate::Plugin::action).
pub fn set_flag(key: &str, on: bool) {
    set(key, if on { "true" } else { "false" });
}
