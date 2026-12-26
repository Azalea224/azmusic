// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A music source as a program of its own: both ends of the link.
//!
//! Decision record 14 has azmusic load a source that was installed after
//! it. Such an *add-on source* is a program in a folder of its own with a
//! `source.toml` beside it; azmusic starts it and speaks to it over its
//! standard input and output, in lines of JSON ([`wire`]).
//!
//! - **The add-on's end** is [`Link`]: a provider written for azmusic
//!   becomes an add-on with [`Link::serve`], and keeps its sign-in in
//!   azmusic's own store through [`Link::secrets`].
//! - **azmusic's end** is [`RemoteProvider`], which is a
//!   [`Provider`](azmusic_provider::Provider) like any other to the core,
//!   made from a [`Manifest`] that [`find`] read from one of
//!   [`folders_of_this_desktop`].
//!
//! Three things of the provider interface do not cross the link: a
//! player of the provider's own (`Playback::Session`), the browsers a
//! sign-in could be read out of (`sign_in_browsers`), and what record 14
//! does not offer an add-on at all (`plays_folders`, `application`).
//!
//! An add-on runs with all the user's rights. Nothing here confines it;
//! what this crate guards is azmusic: a line is read only as far as its
//! limit, an address an add-on names is checked before it is believed,
//! and nothing a message carries reaches a log.

mod answers;
mod guest;
mod host;
mod lines;
mod links;
mod manifest;
pub mod wire;

#[cfg(test)]
mod scratch;
#[cfg(test)]
mod tests;

pub use guest::{About, Link};
pub use host::RemoteProvider;
pub use manifest::{Manifest, ManifestError, SOURCE_FILE, find, folders_of_this_desktop};
pub use wire::{Description, LinkKind, LinkPattern, PROTOCOL, SECRET_LIMIT};
