// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Browse pages and search.

use serde::{Deserialize, Serialize};

use crate::{Album, Artist, Episode, Playlist, Podcast, Track};

/// Anything that can appear in a shelf or a search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// A track.
    Track(Track),
    /// An album.
    Album(Album),
    /// An artist.
    Artist(Artist),
    /// A playlist.
    Playlist(Playlist),
    /// A podcast: a show.
    Podcast(Podcast),
    /// An episode of a podcast, which plays as a track does.
    Episode(Episode),
}

impl Item {
    /// What plays when the item is chosen: a track, or the track that an
    /// episode is. `None` for anything that opens a page instead.
    pub fn track(&self) -> Option<&Track> {
        match self {
            Self::Track(track) => Some(track),
            Self::Episode(episode) => Some(&episode.track),
            _ => None,
        }
    }

    /// The same, to change the track where it is.
    pub fn track_mut(&mut self) -> Option<&mut Track> {
        match self {
            Self::Track(track) => Some(track),
            Self::Episode(episode) => Some(&mut episode.track),
            _ => None,
        }
    }
}

/// A titled row of items, such as "Quick picks" on a home page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelf {
    /// Heading.
    pub title: String,
    /// Contents, in display order.
    pub items: Vec<Item>,
}

/// A browse page: home, explore, or a provider-specific landing page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Page heading.
    pub title: String,
    /// Shelves, top to bottom.
    pub shelves: Vec<Shelf>,
}

/// Restricts a search to one kind of result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilter {
    /// Tracks only.
    Tracks,
    /// Albums only.
    Albums,
    /// Artists only.
    Artists,
    /// Playlists only.
    Playlists,
    /// Podcasts only: the shows.
    Podcasts,
    /// Episodes of podcasts only.
    Episodes,
}

/// What the user typed, plus an optional filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Search text.
    pub text: String,
    /// `None` searches everything.
    pub filter: Option<SearchFilter>,
}

impl SearchQuery {
    /// An unfiltered search.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            filter: None,
        }
    }
}

/// Results of a search, grouped the way the provider grouped them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// The single best match, when the provider singles one out.
    pub top: Option<Item>,
    /// Result groups.
    pub shelves: Vec<Shelf>,
}

impl SearchResults {
    /// Every track in the results, in display order. An episode of a
    /// podcast counts: it plays as a track does.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.top
            .iter()
            .chain(self.shelves.iter().flat_map(|s| &s.items))
            .filter_map(Item::track)
    }
}
