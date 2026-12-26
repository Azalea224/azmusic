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
    /// The user can follow a podcast and stop following it:
    /// [`Provider::set_subscribed`](crate::Provider::set_subscribed).
    /// The provider says of every podcast it lists whether it is
    /// followed (`Podcast::subscribed`).
    Subscriptions,
    /// The provider keeps how far into a track the listener got, so
    /// that it goes on from there the next time:
    /// [`Provider::resume_at`](crate::Provider::resume_at) and
    /// [`Provider::note_position`](crate::Provider::note_position).
    Positions,
    /// The provider follows the shows in a list another podcast program
    /// wrote (OPML):
    /// [`Provider::import_subscriptions`](crate::Provider::import_subscriptions).
    SubscriptionImport,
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
