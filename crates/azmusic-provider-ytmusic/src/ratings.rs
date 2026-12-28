// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ratings made in this session, remembered for a while.
//!
//! The service's lists lag behind a change: asked for the liked songs
//! just after a like is taken back, it may still list the song, and a row
//! may still carry the rating it had. So a rating the service has taken is
//! trusted over what its lists say for a few minutes afterwards.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use azmusic_model::{Item, LikeStatus, Track};
use azmusic_provider::LibrarySection;

/// How long a rating made here outweighs what the service lists.
const TRUSTED_FOR: Duration = Duration::from_secs(10 * 60);

/// Ratings the service took from this session, by the song's id.
#[derive(Debug, Default)]
pub(crate) struct RecentRatings {
    made: HashMap<String, (LikeStatus, Instant)>,
}

impl RecentRatings {
    /// Remembers a rating the service has just taken.
    pub(crate) fn remember(&mut self, video_id: &str, status: LikeStatus, now: Instant) {
        self.forget_old(now);
        self.made.insert(video_id.to_owned(), (status, now));
    }

    /// Forgets everything, as when another account signs in.
    pub(crate) fn clear(&mut self) {
        self.made.clear();
    }

    fn forget_old(&mut self, now: Instant) {
        self.made
            .retain(|_, (_, when)| now.saturating_duration_since(*when) < TRUSTED_FOR);
    }

    /// Puts the remembered ratings over a part of the library as the
    /// service listed it: each song shows the rating made here, and a song
    /// whose like was taken back is left out of the liked songs. Returns
    /// how many songs were left out, which is how many the service still
    /// listed that it should not have.
    pub(crate) fn settle(
        &mut self,
        section: LibrarySection,
        items: &mut Vec<Item>,
        now: Instant,
    ) -> usize {
        self.forget_old(now);
        if self.made.is_empty() {
            return 0;
        }
        let before = items.len();
        items.retain_mut(|item| {
            // An episode of a podcast is rated as a song is.
            item.track_mut()
                .is_none_or(|track| self.belongs(section == LibrarySection::Liked, track))
        });
        before - items.len()
    }

    /// The same for the tracks of a playlist, which may be the `liked`
    /// songs.
    pub(crate) fn settle_tracks(
        &mut self,
        liked: bool,
        tracks: &mut Vec<Track>,
        now: Instant,
    ) -> usize {
        self.forget_old(now);
        if self.made.is_empty() {
            return 0;
        }
        let before = tracks.len();
        tracks.retain_mut(|track| self.belongs(liked, track));
        before - tracks.len()
    }

    /// Gives a listed track the rating made here, if one was. Whether it
    /// still belongs on the list, which may be of the `liked` songs.
    fn belongs(&self, liked: bool, track: &mut Track) -> bool {
        let Some((status, _)) = self.made.get(track.id.raw()) else {
            return true;
        };
        track.like = *status;
        !liked || *status == LikeStatus::Liked
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{ProviderId, TrackId};

    use super::*;

    fn song(raw: &str, like: LikeStatus) -> Item {
        let provider = ProviderId::new("ytmusic").expect("a provider id");
        Item::Track(Track {
            id: TrackId::new(provider, raw).expect("a track id"),
            title: raw.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: azmusic_model::Artwork::default(),
            explicit: false,
            like,
        })
    }

    fn likes(items: &[Item]) -> Vec<(&str, LikeStatus)> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Track(track) => Some((track.id.raw(), track.like)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_like_taken_back_leaves_the_liked_songs_at_once() {
        let start = Instant::now();
        let mut recent = RecentRatings::default();
        recent.remember("aaaaaaaaaaa", LikeStatus::Indifferent, start);

        // The service still lists the song, and still as liked.
        let mut liked = vec![
            song("aaaaaaaaaaa", LikeStatus::Liked),
            song("bbbbbbbbbbb", LikeStatus::Liked),
        ];
        let left_out = recent.settle(LibrarySection::Liked, &mut liked, start);
        assert_eq!(left_out, 1);
        assert_eq!(likes(&liked), [("bbbbbbbbbbb", LikeStatus::Liked)]);

        // In another part of the library the song stays, with its heart
        // empty.
        let mut songs = vec![song("aaaaaaaaaaa", LikeStatus::Liked)];
        assert_eq!(recent.settle(LibrarySection::Tracks, &mut songs, start), 0);
        assert_eq!(likes(&songs), [("aaaaaaaaaaa", LikeStatus::Indifferent)]);
    }

    #[test]
    fn a_like_made_here_shows_on_a_row_the_service_has_not_caught_up_on() {
        let start = Instant::now();
        let mut recent = RecentRatings::default();
        recent.remember("aaaaaaaaaaa", LikeStatus::Indifferent, start);
        recent.remember("aaaaaaaaaaa", LikeStatus::Liked, start);
        let mut songs = vec![song("aaaaaaaaaaa", LikeStatus::Indifferent)];
        recent.settle(LibrarySection::Tracks, &mut songs, start);
        assert_eq!(likes(&songs), [("aaaaaaaaaaa", LikeStatus::Liked)]);
        // Liked again, so it belongs among the liked songs.
        let mut liked = vec![song("aaaaaaaaaaa", LikeStatus::Liked)];
        assert_eq!(recent.settle(LibrarySection::Liked, &mut liked, start), 0);
        assert_eq!(liked.len(), 1);
    }

    #[test]
    fn the_service_is_believed_again_after_a_while() {
        let start = Instant::now();
        let mut recent = RecentRatings::default();
        recent.remember("aaaaaaaaaaa", LikeStatus::Indifferent, start);
        let later = start + TRUSTED_FOR + Duration::from_secs(1);
        let mut liked = vec![song("aaaaaaaaaaa", LikeStatus::Liked)];
        assert_eq!(recent.settle(LibrarySection::Liked, &mut liked, later), 0);
        assert_eq!(liked.len(), 1);

        recent.remember("bbbbbbbbbbb", LikeStatus::Indifferent, later);
        recent.clear();
        let mut liked = vec![song("bbbbbbbbbbb", LikeStatus::Liked)];
        assert_eq!(recent.settle(LibrarySection::Liked, &mut liked, later), 0);
    }
}
