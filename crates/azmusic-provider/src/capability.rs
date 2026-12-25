// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a provider can do.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// One optional feature of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Users can sign in to an account.
    Auth,
    /// A home page of recommendations.
    Home,
    /// A page of new releases and what is popular.
    Explore,
    /// Moods and genres: a list of them, and a page of playlists for each.
    Moods,
    /// Free-text search.
    Search,
    /// Search-as-you-type suggestions.
    SearchSuggestions,
    /// Album, artist and playlist pages.
    Catalog,
    /// Looking up one track by its id, which is what a link to a track
    /// needs.
    TrackInfo,
    /// The signed-in user's saved music.
    Library,
    /// Liking and disliking tracks.
    Rating,
    /// Creating, renaming, and editing playlists.
    PlaylistEditing,
    /// Lyrics from the service itself.
    Lyrics,
    /// An endless queue seeded from a track.
    Radio,
    /// Listening history.
    History,
    /// Telling the service that a track was played, so the account's
    /// history and the service's suggestions follow.
    PlayReporting,
    /// Reading what listeners wrote under a track.
    Comments,
    /// Podcasts: searching for shows and episodes, a show's page and,
    /// with a library, the shows the user saved.
    Podcasts,
    /// The music the user uploaded to the service, as a part of the
    /// library.
    Uploads,
    /// Tracks play in a player of the provider's own, not in azmusic's
    /// engine: [`Playback::Session`](crate::Playback::Session). Such a
    /// provider is asked to play a track only when it is the track's turn.
    OwnPlayer,
    /// A track's audio can be saved as a file, to play later with no
    /// network: [`Provider::save`](crate::Provider::save).
    Saving,
}

/// The set of optional features a provider supports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities(BTreeSet<Capability>);

impl Capabilities {
    /// No optional features: the provider can only resolve tracks to audio.
    pub fn none() -> Self {
        Self::default()
    }

    /// Adds a capability. Chainable.
    #[must_use]
    pub fn with(mut self, capability: Capability) -> Self {
        self.0.insert(capability);
        self
    }

    /// Whether the provider supports `capability`.
    pub fn has(&self, capability: Capability) -> bool {
        self.0.contains(&capability)
    }

    /// Iterates the supported capabilities in a stable order.
    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().copied()
    }
}

impl FromIterator<Capability> for Capabilities {
    fn from_iter<T: IntoIterator<Item = Capability>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}
