// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The plugin API definition.
//!
//! The API is written in WIT, in `wit/azmusic-plugin.wit`. This crate carries
//! that file so the host, the SDK and the documentation generator all read
//! the same text.

/// The WIT source of the current API version.
pub const WIT: &str = include_str!("../wit/azmusic-plugin.wit");

/// The version of the API in [`WIT`]. A plugin's manifest states the versions
/// it works with, and the host refuses to load one that does not match.
pub const API_VERSION: &str = "0.1.0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_constant_matches_the_wit_package() {
        let declared = format!("package azmusic:plugin@{API_VERSION};");
        assert!(
            WIT.contains(&declared),
            "API_VERSION and the WIT package line disagree"
        );
    }
}
