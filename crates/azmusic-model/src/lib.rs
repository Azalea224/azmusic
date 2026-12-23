// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Service-neutral music data types.
//!
//! Nothing in this crate knows about YouTube Music or any other service.
//! Providers translate their own responses into these types, and everything
//! above the provider layer (core, UI, plugins) only ever sees these.

mod comments;
mod id;
mod lyrics;
mod media;
mod page;

pub use comments::{Comment, Comments};
pub use id::{AlbumId, ArtistId, CategoryId, IdError, PlaylistId, PodcastId, ProviderId, TrackId};
pub use lyrics::{LyricLine, Lyrics, LyricsBody};
pub use media::{
    Album, AlbumRef, Artist, ArtistRef, Artwork, Episode, LikeStatus, Playlist, Podcast, Thumbnail,
    Track,
};
pub use page::{
    Category, Item, Page, SearchFilter, SearchQuery, SearchResults, SearchSuggestion, Shelf,
    SuggestionPart,
};
