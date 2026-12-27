// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tracks, albums, artists and playlists.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{AlbumId, ArtistId, PlaylistId, PodcastId, TrackId};

/// One size of a cover image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
    /// Where to download the image.
    pub url: String,
    /// Width in pixels, when the provider reports it.
    pub width: Option<u32>,
    /// Height in pixels, when the provider reports it.
    pub height: Option<u32>,
}

/// Cover art in whatever sizes the provider offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artwork(pub Vec<Thumbnail>);

impl Artwork {
    /// Picks the smallest image at least `min_px` wide, or the largest one
    /// available when none is big enough. Images with unknown width are
    /// treated as the smallest.
    pub fn best_for(&self, min_px: u32) -> Option<&Thumbnail> {
        let width = |t: &&Thumbnail| t.width.unwrap_or(0);
        self.0
            .iter()
            .filter(|t| width(t) >= min_px)
            .min_by_key(width)
            .or_else(|| self.0.iter().max_by_key(width))
    }
}

/// A mention of an artist. `id` is absent when the provider gives a name
/// with nothing to link to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
    /// The artist page to open, if there is one.
    pub id: Option<ArtistId>,
    /// Display name.
    pub name: String,
}

/// A mention of an album.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
    /// The album page to open, if there is one.
    pub id: Option<AlbumId>,
    /// Display title.
    pub title: String,
}

/// Whether the signed-in user has rated a track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LikeStatus {
    /// No rating.
    #[default]
    Indifferent,
    /// Liked.
    Liked,
    /// Disliked.
    Disliked,
}

/// A playable track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// Identifier.
    pub id: TrackId,
    /// Title.
    pub title: String,
    /// Credited artists, in display order.
    pub artists: Vec<ArtistRef>,
    /// The album the track appears on.
    pub album: Option<AlbumRef>,
    /// Length, when known before playback.
    pub duration: Option<Duration>,
    /// Cover art.
    pub artwork: Artwork,
    /// Marked explicit by the provider.
    pub explicit: bool,
    /// The user's rating.
    pub like: LikeStatus,
}

impl Track {
    /// All artist names joined for display, for example `A, B & C` becomes
    /// `A, B, C`.
    pub fn artist_line(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// An album, EP or single as shown in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    /// Identifier.
    pub id: AlbumId,
    /// Title.
    pub title: String,
    /// Credited artists.
    pub artists: Vec<ArtistRef>,
    /// Release year.
    pub year: Option<u16>,
    /// Cover art.
    pub artwork: Artwork,
}

/// An artist as shown in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    /// Identifier.
    pub id: ArtistId,
    /// Display name.
    pub name: String,
    /// Portrait or logo.
    pub artwork: Artwork,
}

/// A playlist as shown in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    /// Identifier.
    pub id: PlaylistId,
    /// Title.
    pub title: String,
    /// Who made it.
    pub owner: Option<String>,
    /// Number of tracks, when the provider reports it.
    pub track_count: Option<u32>,
    /// Cover art.
    pub artwork: Artwork,
    /// Whether the signed-in user may add and remove tracks.
    pub editable: bool,
}

/// A podcast: a show, as listed and at the top of its own page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Podcast {
    /// Identifier.
    pub id: PodcastId,
    /// Title.
    pub title: String,
    /// Who makes it, when the provider says.
    pub author: Option<String>,
    /// What the show says about itself. Only its own page has this.
    pub description: Option<String>,
    /// Cover art.
    pub artwork: Artwork,
    /// Whether the user follows the show, at a provider that keeps such
    /// a list. `false` everywhere else, and where the provider did not
    /// say.
    #[serde(default)]
    pub subscribed: bool,
}

/// One episode of a podcast.
///
/// An episode plays, queues and is rated as a track is, so it is a
/// [`Track`] with what a list of episodes shows besides. The track's
/// artist is whoever makes the show and its album is the show, by title
/// alone: a show is not an album and opens no album page.
///
/// An episode can run for hours, and a provider may only know its length
/// to the minute, or not at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    /// What plays.
    pub track: Track,
    /// When it came out, in the provider's own words: `Dec 13`, `2d ago`.
    pub published: Option<String>,
    /// What the episode is about.
    pub description: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumb(width: u32) -> Thumbnail {
        Thumbnail {
            url: format!("https://img.example/{width}"),
            width: Some(width),
            height: None,
        }
    }

    #[test]
    fn picks_smallest_image_that_is_big_enough() {
        let art = Artwork(vec![thumb(60), thumb(544), thumb(226)]);
        assert_eq!(art.best_for(200).and_then(|t| t.width), Some(226));
    }

    #[test]
    fn falls_back_to_largest_when_none_is_big_enough() {
        let art = Artwork(vec![thumb(60), thumb(120)]);
        assert_eq!(art.best_for(500).and_then(|t| t.width), Some(120));
        assert_eq!(Artwork::default().best_for(1), None);
    }
}
