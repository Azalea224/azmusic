// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Songs saved to play with no network, and the playlists kept on this
//! computer alone.
//!
//! A song of any source that can save
//! ([`Capability::Saving`](azmusic_provider::Capability::Saving)) is
//! fetched once into a folder of azmusic's own and from then on plays
//! from that file: its service is asked for no stream. An offline
//! playlist lists songs of any source, files on this computer included,
//! and exists nowhere else.
//!
//! - [`store`] keeps the folder: an index of what was saved and of the
//!   playlists, and the files beside it.
//! - [`source`] shows what the store holds as one more music source,
//!   [`OFFLINE_SOURCE`], whose songs keep the ids of the sources that
//!   play them.
//! - [`names`] says what the files are called. Nothing a service says
//!   reaches a path but through it.
//!
//! The queue of saves is the [`App`](crate::App)'s (`app/saving.rs`).

pub(crate) mod names;
pub(crate) mod source;
pub(crate) mod store;
#[cfg(test)]
pub(crate) mod tests;

use azmusic_model::{ProviderId, Track};

/// The id of the source that lists what was saved and the offline
/// playlists. It has no tracks of its own: what it lists keeps the id of
/// the source that plays it.
pub const OFFLINE_SOURCE: &str = "offline";

/// How a track stands with being saved to play with no network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SaveState {
    /// It is not saved, and nobody asked for it to be.
    #[default]
    No,
    /// It is to be saved once the ones before it are, or once the user
    /// has agreed to what its source says about saving
    /// ([`SaveNotice`]).
    Waiting,
    /// It is being saved now.
    Saving,
    /// It is saved, and plays from its file.
    Saved,
    /// It could not be saved, and why, in words for the user. Asking
    /// again tries again.
    Failed(String),
}

/// A track that could not be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedSave {
    /// The track.
    pub track: Track,
    /// Why, in words for the user.
    pub reason: String,
}

/// How the saving of songs stands, for a line that says how far it has
/// got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saves {
    /// How many tracks wait to be saved, the ones held back by a
    /// [`SaveNotice`] included.
    pub waiting: usize,
    /// The track being saved now.
    pub current: Option<Track>,
    /// How many tracks were saved since the queue was last empty.
    pub done: usize,
    /// How many could not be saved since then, the ones that were not
    /// tried included.
    pub not_saved: usize,
    /// The tracks that could not be saved, in the order they failed.
    /// One stays here until it is asked for again or
    /// [`Command::RemoveSaved`](crate::Command::RemoveSaved) names it.
    pub failed: Vec<FailedSave>,
}

impl Saves {
    /// Whether anything is being saved or waits to be.
    pub fn busy(&self) -> bool {
        self.current.is_some() || self.waiting > 0
    }
}

/// What a source wants the user to know before it saves a song for the
/// first time ([`Provider::save_notice`](azmusic_provider::Provider::save_notice)),
/// while songs of it wait for the user's answer:
/// [`Command::AnswerSaveNotice`](crate::Command::AnswerSaveNotice).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveNotice {
    /// The source.
    pub provider: ProviderId,
    /// Its name, for showing.
    pub name: String,
    /// What it says, in a sentence or two.
    pub words: String,
    /// How many of its songs wait for the answer.
    pub waiting: usize,
}

/// How much is saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OfflineUsage {
    /// How many songs.
    pub songs: usize,
    /// How many bytes their files take, covers included.
    pub bytes: u64,
}
