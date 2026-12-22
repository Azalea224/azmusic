// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The plugin host.
//!
//! Today this crate reads and validates plugin manifests. The WebAssembly
//! runtime that runs plugins is added in milestone 5.

mod manifest;

pub use manifest::{Manifest, ManifestError, Permissions, PluginKind};
