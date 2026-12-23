// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The plugin host.
//!
//! A plugin is a folder holding a `plugin.toml` ([`Manifest`]) and a
//! WebAssembly component built against the API in `azmusic-plugin-api`.
//! [`PluginHost`] finds plugins in the directories it is given
//! ([`PluginDirs`]), tells the core about each one, and runs those the user
//! switched on, with wasmtime.
//!
//! The host is a client of [`azmusic_core::App`] and of nothing else. What
//! a plugin does to the application it does through commands, and what it
//! learns it learns from the App's queries and events, the same as the
//! interface or MPRIS.
//!
//! # What a plugin can and cannot do
//!
//! - It runs on a thread of its own, one call at a time. Each call gets a
//!   ration of fuel; a plugin that uses it up, crashes, or asks for more
//!   than 64 MiB of memory is stopped and listed with the reason. Nothing
//!   a plugin does stops another plugin or the application.
//! - Its WASI context is empty: no files, no environment, no arguments, no
//!   sockets. Clocks and random numbers work.
//! - `player.state` needs the `player` permission and the control
//!   functions `player_control`. The API gives those functions no way to
//!   fail, so without the permission `state` answers as if nothing were
//!   loaded and the controls do nothing; each is logged once.
//! - `http.fetch` reaches only the hosts under `network`, over HTTPS on
//!   the standard port and only where the name leads to a public address
//!   (not this computer or its network), follows no redirects, keeps no
//!   cookies, and gives up after ten seconds or four mebibytes.
//! - `storage` is a JSON file of its own under the state directory
//!   (`<state>/<id>/storage.json`), at most 256 KiB, replaced whole on
//!   every change.
//! - `ui.render` becomes [`azmusic_core::Command::SetPluginWidgets`], cut
//!   down to 64 widgets and bounded strings.
//!
//! # Which plugins run
//!
//! A plugin runs when its id is in `settings.plugins.enabled` and
//! `settings.plugins.granted` covers every permission its manifest asks
//! for now. One that has come to ask for more is listed with
//! `needs_approval` and stays stopped until the user switches it on again.
//! A folder whose name is not its manifest's id, a `provider` plugin and a
//! manifest that cannot be read are listed with an error and never run.
//! When a user's plugin has the id of a bundled one, the bundled one is
//! kept and the user's is ignored with a warning in the log.
//!
//! # What is not handled
//!
//! Fuel measures WebAssembly instructions, not time. A plugin that sleeps
//! through WASI's clock holds its own thread for as long as it sleeps: it
//! misses its calls (they do not pile up) and nothing else waits for it,
//! [`PluginHost::shutdown`] included.

mod discover;
mod host;
mod http;
mod manifest;
mod runtime;
mod storage;
#[cfg(test)]
mod tests;

pub use discover::PluginDirs;
pub use host::PluginHost;
pub use manifest::{Manifest, ManifestError, Permissions, PluginKind};
