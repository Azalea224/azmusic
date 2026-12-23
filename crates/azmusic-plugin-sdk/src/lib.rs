// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Rust SDK for azmusic plugins.
//!
//! A plugin is a WebAssembly component that azmusic calls when something
//! happens: it was switched on, the player changed, playback moved on, the
//! user used one of its widgets. This crate wraps the bindings generated
//! from the plugin API (the WIT file in `azmusic-plugin-api`) so that a
//! plugin is one type implementing [`Plugin`], registered with [`export!`].
//!
//! ```no_run
//! use azmusic_plugin_sdk::{Plugin, PlayerState, export, ui};
//!
//! #[derive(Default)]
//! struct NowPlaying;
//!
//! impl Plugin for NowPlaying {
//!     fn player_changed(&mut self, state: &PlayerState) {
//!         let line = match &state.track {
//!             Some(track) => format!("Playing {}", track.title),
//!             None => "Nothing is playing".to_owned(),
//!         };
//!         ui::render(ui::Slot::Sidebar, vec![ui::text(line)]);
//!     }
//! }
//!
//! export!(NowPlaying);
//! # fn main() {}
//! ```
//!
//! # How a plugin runs
//!
//! - The plugin's value is made with [`Default`] the first time azmusic
//!   calls it, and kept until the plugin is switched off. Keep state in its
//!   fields.
//! - Every method is a call from azmusic that has to return. There are no
//!   threads, no timers and no sleeping: a plugin that wants to do something
//!   later does it in a later call, usually [`Plugin::position`], which
//!   arrives about twice a second while music plays. `std::time` works.
//! - A call that runs too long is stopped by the host and the plugin is
//!   switched off.
//! - What the host functions do depends on the permissions in the plugin's
//!   `plugin.toml`. Without `player` a plugin is not told about playback and
//!   [`player::state`] says nothing is playing; without `player_control` the
//!   control functions do nothing; [`http::fetch`] only reaches the hosts
//!   listed under `network`; [`lyrics::service`] answers only with
//!   `service_lyrics`.
//!
//! # Building
//!
//! A plugin is a `cdylib` crate built for the `wasm32-wasip2` target:
//!
//! ```text
//! cargo build --release --target wasm32-wasip2
//! ```
//!
//! # Testing
//!
//! The crate also compiles for the machine it is built on, so a plugin's
//! own logic can have ordinary unit tests. The host functions ([`player`],
//! [`http::fetch`], [`lyrics::service`], [`storage`], [`log`], [`ui::render`]) only exist inside
//! azmusic and panic anywhere else: keep what you want to test apart from
//! the code that calls them.

// The code `wit_bindgen::generate!` writes moves strings and lists across
// the WebAssembly boundary by raw pointer, and exports functions by symbol
// name. Both need `unsafe`. Nothing else in this crate does, and the
// allowance does not reach past this module.
#[doc(hidden)]
#[allow(unsafe_code, unreachable_pub, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../azmusic-plugin-api/wit",
        world: "background",
        pub_export_macro: true,
        default_bindings_module: "azmusic_plugin_sdk::bindings",
        additional_derives: [PartialEq],
    });
}

pub mod http;
pub mod log;
pub mod lyrics;
pub mod player;
mod plugin;
pub mod storage;
pub mod ui;

pub use azmusic_plugin_api::{API_VERSION, WIT};
pub use bindings::azmusic::plugin::types::{
    ArtistRef, ItemId, PlayerState, PlayerStatus, Thumbnail, Track,
};
pub use plugin::Plugin;

#[doc(hidden)]
pub use plugin::private as __private;
